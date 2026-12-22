//! Exact-baseline NeoForge 21.1.248 extensible-enum equality task and host
//! contract (`GOAL.md` step 16).
//!
//! Audited against the official NeoForge 21.1.248 sources artifact (SHA-256
//! `b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`) and
//! FancyModLoader `4.0.43` sources (SHA-256
//! `e40201588b63cd475fe044894ab17fd0e9673bd4a9854eb19dc64678966f1dd3`). Source
//! file hashes are pinned in `provenance/extensible-enums.json`.
//!
//! Wire layout is the NeoForge 21.1.248 `ExtensibleEnumDataPayload` collection of
//! `CheckExtensibleEnums.EnumEntry`: class name `S`, `NetworkCheck` name `S`,
//! optional `ExtensionData` (`V` vanilla, `V` total, list of added constant `S`).
//! The ack (`ExtensibleEnumAcknowledgePayload`) is a unit codec (zero bytes).
//!
//! Local stricter safety policy:
//! * The local inventory must come from the actual host via [`ExtensibleEnumHost`]
//!   (backed by [`HostEnumRegistry`] or an equivalent host-owned catalog), never
//!   copied from the peer and never fabricated as a silent empty default.
//! * Bounds and malformed shapes are stricter than Java; rejecting input never
//!   skips the task.
//! * [`HostExtensibleEnumTask`] pins the host's validated inventory at epoch
//!   construction, rejects mid-epoch inventory drift or unavailability, fails
//!   closed on [`ConnectionLocality::LocalMemory`], poisons before decoding or
//!   host callbacks so an unwinding panic cannot leave the task retryable,
//!   commits atomically via [`ExtensibleEnumHost::commit_checked_epoch`] before
//!   returning an [`ExtensibleEnumOutcome`], and invokes
//!   [`ExtensibleEnumHost::clear_epoch`] at most once on [`HostExtensibleEnumTask::close`].
//! * Completing this task permits only the empty `neoforge:extensible_enum_ack`
//!   reply and never grants permission to finish configuration or join.
use crate::{
    codec::{Id, Phase, Reader, Writer, MAX_BODY, MAX_STRING},
    negotiation::{Direction, Registration},
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

pub const DATA_CHANNEL: &str = "neoforge:extensible_enum_data";
pub const ACK_CHANNEL: &str = "neoforge:extensible_enum_ack";
pub const VERSION: &str = "1";
/// Local cap on classes in one payload. Not a NeoForge limit.
pub const MAX_ENUMS: usize = 256;
/// Local cap on added constants of one class. Not a NeoForge limit.
pub const MAX_ADDED: usize = 256;
/// Local cap on each of `vanillaCount` and `totalCount`.
pub const MAX_ENUM_CONSTANTS: i32 = 4_096;

/// `NetworkedEnum.NetworkCheck` names, encoded with `STRING_UTF8` then `valueOf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkCheck {
    Clientbound,
    Serverbound,
    Bidirectional,
}
impl NetworkCheck {
    fn as_str(self) -> &'static str {
        match self {
            Self::Clientbound => "CLIENTBOUND",
            Self::Serverbound => "SERVERBOUND",
            Self::Bidirectional => "BIDIRECTIONAL",
        }
    }
    fn parse(name: &str) -> Result<Self> {
        match name {
            "CLIENTBOUND" => Ok(Self::Clientbound),
            "SERVERBOUND" => Ok(Self::Serverbound),
            "BIDIRECTIONAL" => Ok(Self::Bidirectional),
            _ => Err(Error::Invalid("extensible enum network check")),
        }
    }
}

/// Added constants only, in declaration order. Length is `total - vanilla`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionData {
    pub vanilla_count: u32,
    pub total_count: u32,
    pub entries: Vec<String>,
}

/// One networked enum class. Absence of `data` is Java's not-extended entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumEntry {
    pub network_check: NetworkCheck,
    pub data: Option<ExtensionData>,
}

/// Class-name keyed inventory. Wire order is not significant; encoding is sorted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensibleEnumData {
    pub entries: BTreeMap<String, EnumEntry>,
}
impl ExtensibleEnumData {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let count = r.count(MAX_ENUMS)?;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let class_name = parse_class_name(r.string(MAX_STRING)?)?;
            let network_check = NetworkCheck::parse(&r.string(MAX_STRING)?)?;
            let data = match r.byte()? {
                0 => None,
                1 => Some(decode_extension(&mut r)?),
                _ => return Err(Error::Invalid("extensible enum optional")),
            };
            if entries
                .insert(
                    class_name.clone(),
                    EnumEntry {
                        network_check,
                        data,
                    },
                )
                .is_some()
            {
                return Err(Error::Duplicate(class_name));
            }
        }
        r.finish()?;
        Ok(Self { entries })
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new();
        w.count(self.entries.len(), MAX_ENUMS)?;
        for (class_name, entry) in &self.entries {
            parse_class_name(class_name.clone())?;
            w.string(class_name, MAX_STRING)?;
            w.string(entry.network_check.as_str(), MAX_STRING)?;
            match &entry.data {
                None => w.byte(0)?,
                Some(data) => {
                    validate_extension(data)?;
                    w.byte(1)?;
                    w.varint(data.vanilla_count as i32)?;
                    w.varint(data.total_count as i32)?;
                    w.count(data.entries.len(), MAX_ADDED)?;
                    for name in &data.entries {
                        parse_constant(name)?;
                        w.string(name, MAX_STRING)?;
                    }
                }
            }
        }
        Ok(w.finish())
    }
}

/// Validates that a local inventory map satisfies all wire bounds, identifier
/// rules, and `MAX_BODY` encoding limits.
pub fn validate_inventory(entries: &BTreeMap<String, EnumEntry>) -> Result<()> {
    ExtensibleEnumData {
        entries: entries.clone(),
    }
    .encode()
    .map(|_| ())
}

/// Exact reason why `CheckExtensibleEnums.handleClientboundPayload` rejected an
/// enum class during equality verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MismatchReason {
    /// Server extended a class that is absent from the local host inventory.
    MissingLocalClass,
    /// Local host extended a class that is absent from the server inventory.
    MissingRemoteClass,
    /// Server extended a class that the local host has only as unextended.
    LocalNotExtended,
    /// Local host extended a class that the server has only as unextended.
    RemoteNotExtended,
    /// Both sides extended the class, but their `@NetworkedEnum` checks differ.
    NetworkCheck {
        local: NetworkCheck,
        remote: NetworkCheck,
    },
    /// Both sides extended the class, but `vanilla_count` differs.
    VanillaCount { local: u32, remote: u32 },
    /// Both sides extended the class, but `total_count` differs.
    TotalCount { local: u32, remote: u32 },
    /// Both sides extended the class with matching counts, but added constant
    /// names or declaration order differ.
    AddedConstants,
}

/// Structured diagnostic for the first mismatching enum class in sorted class
/// order. `class_name` is already validated as an ASCII Java binary class name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumMismatch {
    pub class_name: String,
    pub reason: MismatchReason,
}

/// Compares `local` and `remote` inventories using exact NeoForge 21.1.248
/// `CheckExtensibleEnums.handleClientboundPayload` rules, returning the first
/// mismatch in sorted class-name order.
///
/// Unextended classes may be missing on either side and do not compare
/// `network_check`. Once either side is extended, both sides must carry the
/// class, both must be extended, and `network_check`, `vanilla_count`,
/// `total_count`, and added constant names (order-sensitive) must all match.
pub fn compare_inventories(
    local: &BTreeMap<String, EnumEntry>,
    remote: &BTreeMap<String, EnumEntry>,
) -> std::result::Result<(), EnumMismatch> {
    let mut names = BTreeSet::new();
    names.extend(local.keys().cloned());
    names.extend(remote.keys().cloned());
    for class_name in names {
        let local_entry = local.get(&class_name);
        let remote_entry = remote.get(&class_name);
        match (local_entry, remote_entry) {
            (None, Some(remote_entry)) => {
                if remote_entry.data.is_some() {
                    return Err(EnumMismatch {
                        class_name,
                        reason: MismatchReason::MissingLocalClass,
                    });
                }
            }
            (Some(local_entry), None) => {
                if local_entry.data.is_some() {
                    return Err(EnumMismatch {
                        class_name,
                        reason: MismatchReason::MissingRemoteClass,
                    });
                }
            }
            (Some(local_entry), Some(remote_entry)) => {
                match (&local_entry.data, &remote_entry.data) {
                    (None, None) => {}
                    (None, Some(_)) => {
                        return Err(EnumMismatch {
                            class_name,
                            reason: MismatchReason::LocalNotExtended,
                        });
                    }
                    (Some(_), None) => {
                        return Err(EnumMismatch {
                            class_name,
                            reason: MismatchReason::RemoteNotExtended,
                        });
                    }
                    (Some(local_data), Some(remote_data)) => {
                        if local_entry.network_check != remote_entry.network_check {
                            return Err(EnumMismatch {
                                class_name,
                                reason: MismatchReason::NetworkCheck {
                                    local: local_entry.network_check,
                                    remote: remote_entry.network_check,
                                },
                            });
                        }
                        if local_data.vanilla_count != remote_data.vanilla_count {
                            return Err(EnumMismatch {
                                class_name,
                                reason: MismatchReason::VanillaCount {
                                    local: local_data.vanilla_count,
                                    remote: remote_data.vanilla_count,
                                },
                            });
                        }
                        if local_data.total_count != remote_data.total_count {
                            return Err(EnumMismatch {
                                class_name,
                                reason: MismatchReason::TotalCount {
                                    local: local_data.total_count,
                                    remote: remote_data.total_count,
                                },
                            });
                        }
                        if local_data.entries != remote_data.entries {
                            return Err(EnumMismatch {
                                class_name,
                                reason: MismatchReason::AddedConstants,
                            });
                        }
                    }
                }
            }
            (None, None) => {}
        }
    }
    Ok(())
}

/// Java `CheckExtensibleEnums.handleClientboundPayload`, as a boolean.
/// Unextended classes may be missing on either side. Network checks are compared
/// only once at least one side is extended. Added names are order-sensitive.
/// This is not permission to finish configuration.
pub fn agrees(local: &BTreeMap<String, EnumEntry>, remote: &BTreeMap<String, EnumEntry>) -> bool {
    compare_inventories(local, remote).is_ok()
}

/// Unit codec under strict complete-payload framing. Not an acknowledgment sender.
pub fn validate_ack(bytes: &[u8]) -> Result<()> {
    Reader::new(bytes)?.finish()
}

/// Host-owned semantic definition of one `@NetworkedEnum` class implemented by
/// the host: exact vanilla constants (`0..vanilla_count`) followed by any
/// host-implemented extended constants (`vanilla_count..total_count`).
///
/// Deriving wire [`EnumEntry`] values from [`RegisteredEnum`] guarantees that
/// `vanilla_count`, `total_count`, declaration order, and constant uniqueness
/// match the host's actual ordinal/name semantics by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredEnum {
    class_name: String,
    network_check: NetworkCheck,
    vanilla_constants: Vec<String>,
    extended_constants: Vec<String>,
}
impl RegisteredEnum {
    pub fn new<V, E>(
        class_name: impl Into<String>,
        network_check: NetworkCheck,
        vanilla_constants: V,
        extended_constants: E,
    ) -> Result<Self>
    where
        V: IntoIterator,
        V::Item: AsRef<str>,
        E: IntoIterator,
        E::Item: AsRef<str>,
    {
        let class_name = parse_class_name(class_name.into())?;
        let mut seen = BTreeSet::new();
        let mut vanilla = Vec::new();
        for item in vanilla_constants {
            let name = parse_constant(item.as_ref())?;
            if vanilla.len() >= MAX_ENUM_CONSTANTS as usize {
                return Err(Error::Limit("enum constants"));
            }
            if !seen.insert(name.clone()) {
                return Err(Error::Duplicate(name));
            }
            vanilla.push(name);
        }
        if vanilla.is_empty() {
            return Err(Error::Invalid("extensible enum vanilla constants empty"));
        }
        let mut extended = Vec::new();
        for item in extended_constants {
            let name = parse_constant(item.as_ref())?;
            if extended.len() >= MAX_ADDED {
                return Err(Error::Limit("enum constants"));
            }
            let next_total = vanilla
                .len()
                .checked_add(extended.len())
                .and_then(|n| n.checked_add(1))
                .ok_or(Error::Limit("enum constants"))?;
            if next_total > MAX_ENUM_CONSTANTS as usize {
                return Err(Error::Limit("enum constants"));
            }
            if !seen.insert(name.clone()) {
                return Err(Error::Duplicate(name));
            }
            extended.push(name);
        }
        Ok(Self {
            class_name,
            network_check,
            vanilla_constants: vanilla,
            extended_constants: extended,
        })
    }

    pub fn class_name(&self) -> &str {
        &self.class_name
    }
    pub fn network_check(&self) -> NetworkCheck {
        self.network_check
    }
    pub fn vanilla_constants(&self) -> &[String] {
        &self.vanilla_constants
    }
    pub fn extended_constants(&self) -> &[String] {
        &self.extended_constants
    }
    pub fn vanilla_count(&self) -> u32 {
        self.vanilla_constants.len() as u32
    }
    pub fn total_count(&self) -> u32 {
        (self.vanilla_constants.len() + self.extended_constants.len()) as u32
    }
    pub fn is_extended(&self) -> bool {
        !self.extended_constants.is_empty()
    }
    /// Resolves a zero-based enum ordinal (`0..total_count`) to its constant
    /// name across vanilla and extended constants.
    pub fn constant_by_ordinal(&self, ordinal: usize) -> Option<&str> {
        if ordinal < self.vanilla_constants.len() {
            Some(&self.vanilla_constants[ordinal])
        } else {
            self.extended_constants
                .get(ordinal - self.vanilla_constants.len())
                .map(String::as_str)
        }
    }
    /// Resolves an enum constant name to its zero-based ordinal.
    pub fn ordinal_by_constant(&self, name: &str) -> Option<usize> {
        if let Some(index) = self.vanilla_constants.iter().position(|c| c == name) {
            return Some(index);
        }
        self.extended_constants
            .iter()
            .position(|c| c == name)
            .map(|offset| self.vanilla_constants.len() + offset)
    }
    /// Returns `true` if `ordinal` refers to a mod-added extended constant.
    pub fn is_extended_ordinal(&self, ordinal: usize) -> bool {
        ordinal >= self.vanilla_constants.len()
            && ordinal < self.vanilla_constants.len() + self.extended_constants.len()
    }
    /// Derives the exact NeoForge 21.1.248 wire [`EnumEntry`] for this class.
    pub fn to_enum_entry(&self) -> EnumEntry {
        let data = if self.extended_constants.is_empty() {
            None
        } else {
            Some(ExtensionData {
                vanilla_count: self.vanilla_count(),
                total_count: self.total_count(),
                entries: self.extended_constants.clone(),
            })
        };
        EnumEntry {
            network_check: self.network_check,
            data,
        }
    }
}

/// Host-owned registry of implemented `@NetworkedEnum` classes.
///
/// Starts empty and never fabricates stock or modded entries on behalf of the
/// host. Every registration is validated against [`MAX_ENUMS`] and [`MAX_BODY`]
/// so [`HostEnumRegistry::wire_inventory`] is always wire-encodable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostEnumRegistry {
    enums: BTreeMap<String, RegisteredEnum>,
    wire_inventory: BTreeMap<String, EnumEntry>,
}
impl HostEnumRegistry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(&mut self, entry: RegisteredEnum) -> Result<()> {
        if self.enums.contains_key(&entry.class_name) {
            return Err(Error::Duplicate(entry.class_name));
        }
        if self.enums.len() >= MAX_ENUMS {
            return Err(Error::Limit("enum classes"));
        }
        let mut next_wire = self.wire_inventory.clone();
        next_wire.insert(entry.class_name.clone(), entry.to_enum_entry());
        validate_inventory(&next_wire)?;
        self.wire_inventory = next_wire;
        self.enums.insert(entry.class_name.clone(), entry);
        Ok(())
    }
    pub fn get(&self, class_name: &str) -> Option<&RegisteredEnum> {
        self.enums.get(class_name)
    }
    pub fn len(&self) -> usize {
        self.enums.len()
    }
    pub fn is_empty(&self) -> bool {
        self.enums.is_empty()
    }
    pub fn resolve_ordinal(&self, class_name: &str, ordinal: usize) -> Option<&str> {
        self.enums.get(class_name)?.constant_by_ordinal(ordinal)
    }
    pub fn resolve_name(&self, class_name: &str, constant: &str) -> Option<usize> {
        self.enums.get(class_name)?.ordinal_by_constant(constant)
    }
    /// Derived wire inventory matching the registered host enums.
    pub fn wire_inventory(&self) -> &BTreeMap<String, EnumEntry> {
        &self.wire_inventory
    }
    pub fn encode_wire_payload(&self) -> Result<Vec<u8>> {
        ExtensibleEnumData {
            entries: self.wire_inventory.clone(),
        }
        .encode()
    }
}

/// Whether the connection is a remote TCP connection or a local in-memory
/// connection. Upstream `CheckExtensibleEnums.start` skips in-memory
/// connections (`!listener.getConnection().isMemoryConnection()`); this task
/// fails closed on `LocalMemory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionLocality {
    Remote,
    LocalMemory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostTaskState {
    AwaitData,
    Checked,
    Poisoned,
    Closed,
}

/// Host contract for providing the real local networked-enum inventory and
/// atomically committing epoch-scoped agreement. There is deliberately no
/// blanket or default implementation.
///
/// CONTRACT (enforced by the implementor):
/// * `local_inventory` returns the host's complete, verified networked-enum
///   inventory for `epoch`. It MUST return `Err` if the host inventory is
///   unavailable or uninitialized — never fabricate an empty map as a fallback.
///   The inventory must remain stable across `epoch`.
/// * `commit_checked_epoch` is invoked only after wire decoding AND exact
///   NeoForge equality succeed. Returning `Err` aborts the task without
///   emitting `neoforge:extensible_enum_ack` and must leave visible host state
///   unchanged.
/// * `clear_epoch` revokes any epoch-local verification state on disconnect or
///   reconfiguration. [`HostExtensibleEnumTask::close`] invokes `clear_epoch`
///   at most once per task instance.
pub trait ExtensibleEnumHost {
    fn local_inventory(&self, epoch: u64) -> Result<&BTreeMap<String, EnumEntry>>;
    fn commit_checked_epoch(&mut self, epoch: u64, remote: &ExtensibleEnumData) -> Result<()>;
    fn clear_epoch(&mut self, epoch: u64);
}

/// Evidence that `neoforge:extensible_enum_data` passed exact equality and was
/// atomically committed on the host for `epoch`, permitting only the zero-byte
/// `neoforge:extensible_enum_ack` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "send neoforge:extensible_enum_ack (zero bytes) only after recording this outcome"]
pub struct ExtensibleEnumOutcome {
    epoch: u64,
    remote_class_count: usize,
    agreed_extended_classes: BTreeSet<String>,
}
impl ExtensibleEnumOutcome {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn ack_channel(&self) -> &'static str {
        ACK_CHANNEL
    }
    pub fn ack_body(&self) -> &'static [u8] {
        &[]
    }
    pub fn remote_class_count(&self) -> usize {
        self.remote_class_count
    }
    pub fn agreed_extended_classes(&self) -> &BTreeSet<String> {
        &self.agreed_extended_classes
    }
}

/// Epoch-scoped `CheckExtensibleEnums` task owning its [`ExtensibleEnumHost`]
/// so callers cannot swap hosts between inventory pinning and epoch commit.
///
/// Every error or unwinding panic transitions the task to
/// [`HostTaskState::Poisoned`] and refuses further deliveries in this epoch.
/// Calling [`Self::close`] transitions any state (including `Poisoned`) to
/// [`HostTaskState::Closed`] and revokes epoch-local host state at most once;
/// `Closed` remains terminal.
pub struct HostExtensibleEnumTask<H: ExtensibleEnumHost> {
    epoch: u64,
    locality: ConnectionLocality,
    host: H,
    pinned_inventory: BTreeMap<String, EnumEntry>,
    state: HostTaskState,
    failure: Option<Error>,
    last_mismatch: Option<EnumMismatch>,
}
impl<H: ExtensibleEnumHost> HostExtensibleEnumTask<H> {
    pub fn new(epoch: u64, locality: ConnectionLocality, host: H) -> Result<Self> {
        let inventory = host.local_inventory(epoch)?;
        validate_inventory(inventory)?;
        let pinned_inventory = inventory.clone();
        Ok(Self {
            epoch,
            locality,
            host,
            pinned_inventory,
            state: HostTaskState::AwaitData,
            failure: None,
            last_mismatch: None,
        })
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn locality(&self) -> ConnectionLocality {
        self.locality
    }
    pub fn state(&self) -> HostTaskState {
        self.state
    }
    /// First returned processing error; `None` if poisoned by an unwinding panic.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    /// Structured mismatch diagnostic if the epoch failed due to enum inequality.
    pub fn last_mismatch(&self) -> Option<&EnumMismatch> {
        self.last_mismatch.as_ref()
    }
    pub fn host(&self) -> &H {
        &self.host
    }
    pub fn into_host(self) -> H {
        self.host
    }

    /// Receive one complete, negotiated `neoforge:extensible_enum_data` payload
    /// body. Duplicate delivery is terminal and revokes [`HostTaskState::Checked`].
    pub fn receive(&mut self, body: &[u8]) -> Result<ExtensibleEnumOutcome> {
        self.step(HostTaskState::AwaitData, HostTaskState::Checked, |this| {
            if this.locality != ConnectionLocality::Remote {
                return Err(Error::State(
                    "extensible enum check refused on local memory connection",
                ));
            }
            let current = this.host.local_inventory(this.epoch)?;
            if current != &this.pinned_inventory {
                return Err(Error::State(
                    "extensible enum host inventory changed mid-epoch",
                ));
            }
            let remote = ExtensibleEnumData::decode(body)?;
            if let Err(mismatch) = compare_inventories(&this.pinned_inventory, &remote.entries) {
                this.last_mismatch = Some(mismatch);
                return Err(Error::Invalid("extensible enum inventory mismatch"));
            }
            let agreed_extended_classes = this
                .pinned_inventory
                .iter()
                .filter_map(|(name, entry)| entry.data.as_ref().map(|_| name.clone()))
                .collect();
            let remote_class_count = remote.entries.len();
            this.host.commit_checked_epoch(this.epoch, &remote)?;
            validate_ack(&[])?;
            Ok(ExtensibleEnumOutcome {
                epoch: this.epoch,
                remote_class_count,
                agreed_extended_classes,
            })
        })
    }

    /// Close this epoch on disconnect or reconfiguration, discarding pinned
    /// state and revoking epoch-local host state at most once.
    pub fn close(&mut self) {
        if self.state == HostTaskState::Closed {
            return;
        }
        self.pinned_inventory.clear();
        self.host.clear_epoch(self.epoch);
        self.state = HostTaskState::Closed;
    }

    fn step<T>(
        &mut self,
        required: HostTaskState,
        next: HostTaskState,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.state == HostTaskState::Closed {
            return Err(Error::State("extensible enum task closed"));
        }
        if self.state == HostTaskState::Poisoned {
            self.pinned_inventory.clear();
            return Err(self
                .failure
                .clone()
                .unwrap_or(Error::State("extensible enum task poisoned by panic")));
        }
        let correct = self.state == required;
        // Poison BEFORE decoding or host callbacks so an unwinding panic cannot retry.
        self.state = HostTaskState::Poisoned;
        let result = if correct {
            f(self)
        } else {
            Err(Error::State("extensible enum task ordering"))
        };
        match result {
            Ok(value) => {
                self.state = next;
                Ok(value)
            }
            Err(error) => {
                self.pinned_inventory.clear();
                self.failure = Some(error.clone());
                Err(error)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    AwaitData,
    Checked,
    Failed,
    Closed,
}

/// A successful comparison permits only this task's empty acknowledgment.
/// The host attests that `local` is its complete networked-enum inventory.
/// An empty map is an explicit host assertion, never an inferred fallback.
/// Discard the task on epoch end and on failed ack transport.
pub struct ExtensibleEnumTask {
    local: BTreeMap<String, EnumEntry>,
    state: State,
}
impl ExtensibleEnumTask {
    pub fn new(local: BTreeMap<String, EnumEntry>) -> Result<Self> {
        validate_inventory(&local)?;
        Ok(Self {
            local,
            state: State::AwaitData,
        })
    }
    pub fn state(&self) -> State {
        self.state
    }
    /// Called only after server-selected inbound and outbound channels are active.
    /// Duplicate delivery is refused. Errors are terminal and clear the inventory.
    pub fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>> {
        if self.state != State::AwaitData {
            self.fail();
            return Err(Error::State("extensible enum task ordering"));
        }
        self.state = State::Failed;
        match ExtensibleEnumData::decode(body) {
            Ok(remote) if agrees(&self.local, &remote.entries) => {
                self.state = State::Checked;
                Ok(Vec::new())
            }
            Ok(_) => {
                self.fail();
                Err(Error::Invalid("extensible enum inventory mismatch"))
            }
            Err(error) => {
                self.fail();
                Err(error)
            }
        }
    }
    pub fn fail(&mut self) {
        self.local.clear();
        self.state = State::Failed;
    }
    pub fn close(&mut self) {
        self.local.clear();
        self.state = State::Closed;
    }
}

/// Real wire validators for `neoforge:extensible_enum_data` (configuration,
/// clientbound, optional, version `"1"`) and `neoforge:extensible_enum_ack`
/// (configuration, serverbound, optional, version `"1"`, zero bytes).
pub fn registrations() -> Result<Vec<Registration>> {
    fn validate_data(body: &[u8]) -> Result<()> {
        ExtensibleEnumData::decode(body).map(|_| ())
    }
    Ok(vec![
        Registration {
            phase: Phase::Configuration,
            id: Id::parse(DATA_CHANNEL)?,
            version: VERSION.into(),
            direction: Direction::Clientbound,
            optional: true,
            max_body: MAX_BODY,
            receive: Some(validate_data),
            validate_send: None,
        },
        Registration {
            phase: Phase::Configuration,
            id: Id::parse(ACK_CHANNEL)?,
            version: VERSION.into(),
            direction: Direction::Serverbound,
            optional: true,
            max_body: 0,
            receive: None,
            validate_send: Some(validate_ack),
        },
    ])
}

fn decode_extension(r: &mut Reader<'_>) -> Result<ExtensionData> {
    let vanilla = bounded_count(r.varint()?)?;
    let total = bounded_count(r.varint()?)?;
    if total < vanilla {
        return Err(Error::Invalid("extensible enum counts"));
    }
    let added = (total - vanilla) as usize;
    if added > MAX_ADDED {
        return Err(Error::Limit("enum constants"));
    }
    let count = r.count(added)?;
    if count != added {
        return Err(Error::Invalid("extensible enum entry length"));
    }
    let mut entries = Vec::with_capacity(count);
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        let name = parse_constant(&r.string(MAX_STRING)?)?;
        if !seen.insert(name.clone()) {
            return Err(Error::Duplicate(name));
        }
        entries.push(name);
    }
    Ok(ExtensionData {
        vanilla_count: vanilla,
        total_count: total,
        entries,
    })
}

fn validate_extension(data: &ExtensionData) -> Result<()> {
    if data.vanilla_count > MAX_ENUM_CONSTANTS as u32
        || data.total_count > MAX_ENUM_CONSTANTS as u32
        || data.total_count < data.vanilla_count
    {
        return Err(Error::Invalid("extensible enum counts"));
    }
    let added = (data.total_count - data.vanilla_count) as usize;
    if added > MAX_ADDED || data.entries.len() != added {
        return Err(Error::Invalid("extensible enum entry length"));
    }
    let mut seen = BTreeSet::new();
    for name in &data.entries {
        parse_constant(name)?;
        if !seen.insert(name.clone()) {
            return Err(Error::Duplicate(name.clone()));
        }
    }
    Ok(())
}

fn bounded_count(value: i32) -> Result<u32> {
    if !(0..=MAX_ENUM_CONSTANTS).contains(&value) {
        Err(Error::Limit("enum constants"))
    } else {
        Ok(value as u32)
    }
}

fn parse_class_name(name: String) -> Result<String> {
    if name.is_empty() || name.len() > MAX_STRING {
        return Err(Error::Limit("enum class"));
    }
    if name.split('.').all(valid_segment) {
        Ok(name)
    } else {
        Err(Error::Invalid("extensible enum class name"))
    }
}

fn parse_constant(name: &str) -> Result<String> {
    if name.is_empty() || name.len() > MAX_STRING || !valid_segment(name) {
        return Err(Error::Invalid("extensible enum constant"));
    }
    Ok(name.to_owned())
}

fn valid_segment(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' || bytes[0] == b'$')
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$')
}

/// Test profile ONLY: the networked extensible-enum inventory of a stock
/// NeoForge 21.1.248 client (minecraft + neoforge mod files, nothing extended).
///
/// Derived from the pinned public artifacts by
/// `provenance/derive_enum_inventory.py`; the record, artifact and patch hashes
/// and the exact wire body are in
/// `provenance/extensible-enum-inventory-21.1.248.json`. It is compiled only
/// with the off-by-default `test-profile` Cargo feature, so a production build
/// cannot select it. It is not a scan of a Horizon host, and it does not load,
/// extend or give meaning to any enum.
#[cfg(feature = "test-profile")]
pub mod test_profile {
    use super::{EnumEntry, NetworkCheck};
    use std::collections::BTreeMap;

    /// SHA-256 of `neoforge-21.1.248-userdev.jar` (matches the publisher's `.sha256`).
    pub const USERDEV_SHA256: &str =
        "9278d08154a82927391ed5257481f56d6d0fcb147822c6a79ec9b5129799e79a";
    /// SHA-256 of the encoded `ExtensibleEnumDataPayload` body of this inventory.
    pub const WIRE_BODY_SHA256: &str =
        "cdc55759ccf8c6a76b3d53e386d522a1ce60192245e8f47cc98f6b7405507515";

    /// `Class.getName()` and `@NetworkedEnum` check of every `IExtensibleEnum`
    /// the userdev patches annotate, sorted by class name. NeoForge's own
    /// sources annotate none; nothing here comes from the peer.
    pub const STOCK_NETWORKED_ENUMS: &[(&str, NetworkCheck)] = &[
        (
            "net.minecraft.world.damagesource.DamageEffects",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.damagesource.DamageScaling",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.damagesource.DeathMessageType",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.entity.vehicle.Boat$Type",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.inventory.RecipeBookType",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.item.ItemDisplayContext",
            NetworkCheck::Clientbound,
        ),
        (
            "net.minecraft.world.item.Rarity",
            NetworkCheck::Bidirectional,
        ),
        (
            "net.minecraft.world.item.component.FireworkExplosion$Shape",
            NetworkCheck::Bidirectional,
        ),
        (
            "net.minecraft.world.level.biome.BiomeSpecialEffects$GrassColorModifier",
            NetworkCheck::Clientbound,
        ),
    ];

    /// The stock inventory as the task's local map: every class unextended.
    pub fn stock_inventory() -> BTreeMap<String, EnumEntry> {
        STOCK_NETWORKED_ENUMS
            .iter()
            .map(|(class_name, network_check)| {
                (
                    (*class_name).to_owned(),
                    EnumEntry {
                        network_check: *network_check,
                        data: None,
                    },
                )
            })
            .collect()
    }
}
