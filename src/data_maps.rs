//! Exact-baseline NeoForge 21.1.248 registry data-map negotiation and sync tasks (`GOAL.md` step 15).
//!
//! Audited against the official NeoForge 21.1.248 sources artifact (SHA-256
//! `b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`),
//! verified against its official Maven publisher checksum. Source file hashes
//! are pinned in `provenance/data-maps.json`. Paths below are under
//! `net/neoforged/neoforge/`:
//!
//! * `network/payload/KnownRegistryDataMapsPayload.java`: channel
//!   `neoforge:known_registry_data_maps`, `configurationToClient`, optional, version `"1"`.
//!   Wire format: `Map<ResourceKey<? extends Registry<?>>, List<KnownDataMap>>`, where each
//!   `KnownDataMap` is `(id: ResourceLocation, mandatory: bool)`.
//! * `network/payload/KnownRegistryDataMapsReplyPayload.java`: channel
//!   `neoforge:known_registry_data_maps_reply`, `configurationToServer`, optional, version `"1"`.
//!   Wire format: `Map<ResourceKey<? extends Registry<?>>, Collection<ResourceLocation>>`.
//! * `network/payload/RegistryDataMapSyncPayload.java`: channel
//!   `neoforge:registry_data_map_sync`, `playToClient`, optional, version `"1"`.
//!   Wire format: `registryKey: ResourceLocation`, followed by
//!   `Map<ResourceLocation, Map<ResourceKey<T>, String>>` where each value is UTF-8 JSON
//!   encoded via `dataMap.networkCodec()`.
//! * `network/configuration/RegistryDataMapNegotiation.java`: always registered in
//!   `ConfigurationInitialization`. If `neoforge:known_registry_data_maps` is absent, the
//!   server disconnects if any data map has `mandatorySync`, else finishes. When present,
//!   the server sends every data map with `networkCodec() != null` and waits for
//!   `KnownRegistryDataMapsReplyPayload` (`RegistryManager.handleKnownDataMapsReply`).
//! * `registries/ClientRegistryManager.java`: `handleKnownDataMaps` requires exact symmetric
//!   equality between local and remote mandatory `(registry, id)` sets; on any difference it
//!   disconnects without replying. On equality it replies with the client's known data map IDs
//!   grouped by registry. `handleDataMapSync` replaces the registry's data maps on client sync.
//! * `common/NeoForgeEventHandler.java`: `onDpSync` sends `RegistryDataMapSyncPayload` during
//!   play only for registries/maps the client declared in `KnownRegistryDataMapsReplyPayload`.
//! * `registries/datamaps/builtin/NeoForgeDataMaps.java`: defines the 10 stock NeoForge
//!   21.1.248 built-in data maps (all synced with `mandatorySync = false`).
//!
//! Local stricter safety policy:
//! * `"None mandatory on stock"` does NOT close this task. A host must never fabricate an
//!   empty inventory or echo server-advertised maps it cannot semantically decode and enforce.
//! * Per-payload wire body is bounded by `MAX_BODY` (32,767 bytes); registries, data maps,
//!   synced entries, JSON value byte length, and aggregate per-epoch sync traffic are all
//!   bounded with checked arithmetic.
//! * Non-canonical booleans (anything other than `0x00` / `0x01`), duplicate registry keys,
//!   duplicate data map IDs, duplicate synced entry keys, empty JSON values, truncation, and
//!   trailing bytes fail CLOSED.
//! * Play-phase `neoforge:registry_data_map_sync` accepts ONLY `(registry, data_map_id)` pairs
//!   negotiated in the same epoch and still present in [`DataMapHost::known_data_maps`]. Even
//!   an empty sync payload for an unnegotiated registry is refused so an unnegotiated registry
//!   cannot be cleared.
//! * Every entry in a sync payload is validated before [`DataMapHost::commit_registry_atomically`]
//!   runs, so validation or commit failure (or an unwinding panic) poisons the epoch without
//!   partial publication. [`DataMapTask::close`] is idempotent and leaves `Closed` terminal.
//! * There is deliberately no default host and no automatic Loader/owner/patch wiring.
//!   Completing this task never grants permission to finish configuration or join.

use crate::{
    codec::{Id, Phase, Reader, Writer, MAX_BODY},
    negotiation::{Direction, Registration},
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

pub const KNOWN_CHANNEL: &str = "neoforge:known_registry_data_maps";
pub const REPLY_CHANNEL: &str = "neoforge:known_registry_data_maps_reply";
pub const SYNC_CHANNEL: &str = "neoforge:registry_data_map_sync";
pub const VERSION: &str = "1";

/// Hard local cap on distinct registries in a single payload or host inventory.
pub const MAX_REGISTRIES: usize = 64;
/// Hard local cap on data maps per registry in a single payload or host inventory.
pub const MAX_DATA_MAPS_PER_REGISTRY: usize = 128;
/// Hard local cap on total `(registry, data_map)` entries in a known/reply payload or inventory.
pub const MAX_TOTAL_DATA_MAPS: usize = 512;
/// Hard local cap on registry entries per data map in a single play sync payload.
pub const MAX_SYNC_ENTRIES_PER_MAP: usize = 1_024;
/// Hard local cap on total synced entries across all maps in a single play sync payload.
pub const MAX_SYNC_TOTAL_ENTRIES: usize = 2_048;
/// Hard local cap on a single JSON value string inside `neoforge:registry_data_map_sync`.
pub const MAX_JSON_VALUE_BYTES: usize = 4_096;
/// Default cap on `neoforge:registry_data_map_sync` payloads accepted in one epoch.
pub const DEFAULT_MAX_SYNC_PAYLOADS: usize = 64;
/// Default cap on aggregate sync payload wire bytes in one epoch.
pub const DEFAULT_MAX_SYNC_WIRE_BYTES: usize = 262_144;
/// Default cap on aggregate synced entries across all sync payloads in one epoch.
pub const DEFAULT_MAX_SYNC_ENTRIES: usize = 4_096;

/// Composite identifier for a registry data map: `(registry_key, data_map_id)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataMapKey {
    pub registry: Id,
    pub id: Id,
}
impl DataMapKey {
    pub fn new(registry: Id, id: Id) -> Self {
        Self { registry, id }
    }
    pub fn parse(registry: &str, id: &str) -> Result<Self> {
        Ok(Self {
            registry: Id::parse(registry)?,
            id: Id::parse(id)?,
        })
    }
}

fn read_bool(r: &mut Reader<'_>) -> Result<bool> {
    match r.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Invalid("noncanonical boolean")),
    }
}

fn bounded_add(current: usize, add: usize, max: usize, what: &'static str) -> Result<usize> {
    let next = current.checked_add(add).ok_or(Error::Limit(what))?;
    if next > max {
        return Err(Error::Limit(what));
    }
    Ok(next)
}

/// Exact NeoForge 21.1.248 `KnownRegistryDataMapsPayload` wire structure
/// (`neoforge:known_registry_data_maps`, configuration, clientbound).
///
/// Empty inner maps for a registry are valid (upstream sends an empty list when a
/// registry has data maps registered without a `networkCodec`). Duplicate registry
/// keys or duplicate data-map IDs within a registry fail closed on decode.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnownRegistryDataMapsPayload {
    pub data_maps: BTreeMap<Id, BTreeMap<Id, bool>>,
}
impl KnownRegistryDataMapsPayload {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let reg_count = r.count(MAX_REGISTRIES)?;
        let mut data_maps = BTreeMap::new();
        let mut total_maps = 0usize;
        for _ in 0..reg_count {
            let registry = r.id()?;
            if data_maps.contains_key(&registry) {
                return Err(Error::Duplicate(registry.to_string()));
            }
            let entry_count = r.count(MAX_DATA_MAPS_PER_REGISTRY)?;
            total_maps = bounded_add(
                total_maps,
                entry_count,
                MAX_TOTAL_DATA_MAPS,
                "total known data maps",
            )?;
            let mut entries = BTreeMap::new();
            for _ in 0..entry_count {
                let id = r.id()?;
                let mandatory = read_bool(&mut r)?;
                if entries.insert(id.clone(), mandatory).is_some() {
                    return Err(Error::Duplicate(format!("{registry}/{id}")));
                }
            }
            data_maps.insert(registry, entries);
        }
        r.finish()?;
        Ok(Self { data_maps })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.data_maps.len() > MAX_REGISTRIES {
            return Err(Error::Limit("known data map registries"));
        }
        let mut w = Writer::new();
        w.count(self.data_maps.len(), MAX_REGISTRIES)?;
        let mut total_maps = 0usize;
        for (registry, entries) in &self.data_maps {
            if entries.len() > MAX_DATA_MAPS_PER_REGISTRY {
                return Err(Error::Limit("known data maps per registry"));
            }
            total_maps = bounded_add(
                total_maps,
                entries.len(),
                MAX_TOTAL_DATA_MAPS,
                "total known data maps",
            )?;
            w.id(registry)?;
            w.count(entries.len(), MAX_DATA_MAPS_PER_REGISTRY)?;
            for (id, &mandatory) in entries {
                w.id(id)?;
                w.byte(u8::from(mandatory))?;
            }
        }
        Ok(w.finish())
    }

    /// All `(registry, id)` pairs marked `mandatory == true`.
    pub fn mandatory_keys(&self) -> BTreeSet<DataMapKey> {
        let mut out = BTreeSet::new();
        for (registry, entries) in &self.data_maps {
            for (id, &mandatory) in entries {
                if mandatory {
                    out.insert(DataMapKey::new(registry.clone(), id.clone()));
                }
            }
        }
        out
    }

    /// All `(registry, id)` pairs advertised in this payload (mandatory and optional).
    pub fn all_keys(&self) -> BTreeSet<DataMapKey> {
        let mut out = BTreeSet::new();
        for (registry, entries) in &self.data_maps {
            for id in entries.keys() {
                out.insert(DataMapKey::new(registry.clone(), id.clone()));
            }
        }
        out
    }
}

/// Exact NeoForge 21.1.248 `KnownRegistryDataMapsReplyPayload` wire structure
/// (`neoforge:known_registry_data_maps_reply`, configuration, serverbound).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnownRegistryDataMapsReplyPayload {
    pub data_maps: BTreeMap<Id, BTreeSet<Id>>,
}
impl KnownRegistryDataMapsReplyPayload {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let reg_count = r.count(MAX_REGISTRIES)?;
        let mut data_maps = BTreeMap::new();
        let mut total_maps = 0usize;
        for _ in 0..reg_count {
            let registry = r.id()?;
            if data_maps.contains_key(&registry) {
                return Err(Error::Duplicate(registry.to_string()));
            }
            let entry_count = r.count(MAX_DATA_MAPS_PER_REGISTRY)?;
            total_maps = bounded_add(
                total_maps,
                entry_count,
                MAX_TOTAL_DATA_MAPS,
                "total known data map replies",
            )?;
            let mut ids = BTreeSet::new();
            for _ in 0..entry_count {
                let id = r.id()?;
                if !ids.insert(id.clone()) {
                    return Err(Error::Duplicate(format!("{registry}/{id}")));
                }
            }
            data_maps.insert(registry, ids);
        }
        r.finish()?;
        Ok(Self { data_maps })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.data_maps.len() > MAX_REGISTRIES {
            return Err(Error::Limit("known data map reply registries"));
        }
        let mut w = Writer::new();
        w.count(self.data_maps.len(), MAX_REGISTRIES)?;
        let mut total_maps = 0usize;
        for (registry, ids) in &self.data_maps {
            if ids.len() > MAX_DATA_MAPS_PER_REGISTRY {
                return Err(Error::Limit("known data map replies per registry"));
            }
            total_maps = bounded_add(
                total_maps,
                ids.len(),
                MAX_TOTAL_DATA_MAPS,
                "total known data map replies",
            )?;
            w.id(registry)?;
            w.count(ids.len(), MAX_DATA_MAPS_PER_REGISTRY)?;
            for id in ids {
                w.id(id)?;
            }
        }
        Ok(w.finish())
    }

    /// Build a reply payload from a validated host inventory map.
    pub fn from_inventory(inventory: &BTreeMap<DataMapKey, bool>) -> Result<Self> {
        let mut data_maps: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
        for key in inventory.keys() {
            data_maps
                .entry(key.registry.clone())
                .or_default()
                .insert(key.id.clone());
        }
        validate_reply_bounds(&data_maps)?;
        Ok(Self { data_maps })
    }
}

fn validate_reply_bounds(data_maps: &BTreeMap<Id, BTreeSet<Id>>) -> Result<()> {
    if data_maps.len() > MAX_REGISTRIES {
        return Err(Error::Limit("known data map registries"));
    }
    let mut total = 0usize;
    for ids in data_maps.values() {
        if ids.len() > MAX_DATA_MAPS_PER_REGISTRY {
            return Err(Error::Limit("known data maps per registry"));
        }
        total = bounded_add(
            total,
            ids.len(),
            MAX_TOTAL_DATA_MAPS,
            "total known data maps",
        )?;
    }
    Ok(())
}

/// Exact NeoForge 21.1.248 `RegistryDataMapSyncPayload` wire structure
/// (`neoforge:registry_data_map_sync`, play, clientbound).
///
/// Each entry value is the raw UTF-8 JSON string produced by `dataMap.networkCodec()`.
/// Semantic JSON parsing and enforcement happen in [`DataMapHost::validate_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDataMapSyncPayload {
    pub registry_key: Id,
    pub data_maps: BTreeMap<Id, BTreeMap<Id, String>>,
}
impl RegistryDataMapSyncPayload {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let registry_key = r.id()?;
        let map_count = r.count(MAX_DATA_MAPS_PER_REGISTRY)?;
        let mut data_maps = BTreeMap::new();
        let mut total_entries = 0usize;
        for _ in 0..map_count {
            let map_id = r.id()?;
            if data_maps.contains_key(&map_id) {
                return Err(Error::Duplicate(format!("{registry_key}/{map_id}")));
            }
            let entry_count = r.count(MAX_SYNC_ENTRIES_PER_MAP)?;
            total_entries = bounded_add(
                total_entries,
                entry_count,
                MAX_SYNC_TOTAL_ENTRIES,
                "data map sync entries",
            )?;
            let mut entries = BTreeMap::new();
            for _ in 0..entry_count {
                let entry_key = r.id()?;
                let raw_json = r.string(MAX_JSON_VALUE_BYTES)?;
                if raw_json.trim().is_empty() {
                    return Err(Error::Invalid("empty data map json value"));
                }
                if entries.insert(entry_key.clone(), raw_json).is_some() {
                    return Err(Error::Duplicate(format!(
                        "{registry_key}/{map_id}/{entry_key}"
                    )));
                }
            }
            data_maps.insert(map_id, entries);
        }
        r.finish()?;
        Ok(Self {
            registry_key,
            data_maps,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.data_maps.len() > MAX_DATA_MAPS_PER_REGISTRY {
            return Err(Error::Limit("data maps per sync payload"));
        }
        let mut w = Writer::new();
        w.id(&self.registry_key)?;
        w.count(self.data_maps.len(), MAX_DATA_MAPS_PER_REGISTRY)?;
        let mut total_entries = 0usize;
        for (map_id, entries) in &self.data_maps {
            if entries.len() > MAX_SYNC_ENTRIES_PER_MAP {
                return Err(Error::Limit("entries per synced data map"));
            }
            total_entries = bounded_add(
                total_entries,
                entries.len(),
                MAX_SYNC_TOTAL_ENTRIES,
                "data map sync entries",
            )?;
            w.id(map_id)?;
            w.count(entries.len(), MAX_SYNC_ENTRIES_PER_MAP)?;
            for (entry_key, raw_json) in entries {
                if raw_json.trim().is_empty() {
                    return Err(Error::Invalid("empty data map json value"));
                }
                w.id(entry_key)?;
                w.string(raw_json, MAX_JSON_VALUE_BYTES)?;
            }
        }
        Ok(w.finish())
    }
}

/// Real wire validator registrations for the configuration data-map negotiation pair:
/// `neoforge:known_registry_data_maps` (CB) and `neoforge:known_registry_data_maps_reply` (SB).
pub fn configuration_registrations() -> Result<Vec<Registration>> {
    fn validate_known(body: &[u8]) -> Result<()> {
        KnownRegistryDataMapsPayload::decode(body).map(|_| ())
    }
    fn validate_reply(body: &[u8]) -> Result<()> {
        KnownRegistryDataMapsReplyPayload::decode(body).map(|_| ())
    }
    Ok(vec![
        Registration {
            phase: Phase::Configuration,
            id: Id::parse(KNOWN_CHANNEL)?,
            version: VERSION.into(),
            direction: Direction::Clientbound,
            optional: true,
            max_body: MAX_BODY,
            receive: Some(validate_known),
            validate_send: None,
        },
        Registration {
            phase: Phase::Configuration,
            id: Id::parse(REPLY_CHANNEL)?,
            version: VERSION.into(),
            direction: Direction::Serverbound,
            optional: true,
            max_body: MAX_BODY,
            receive: None,
            validate_send: Some(validate_reply),
        },
    ])
}

/// Real wire validator registration for the play-phase data-map sync channel:
/// `neoforge:registry_data_map_sync` (play, CB, optional, version `"1"`).
pub fn play_sync_registration() -> Result<Registration> {
    fn validate_sync(body: &[u8]) -> Result<()> {
        RegistryDataMapSyncPayload::decode(body).map(|_| ())
    }
    Ok(Registration {
        phase: Phase::Play,
        id: Id::parse(SYNC_CHANNEL)?,
        version: VERSION.into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: MAX_BODY,
        receive: Some(validate_sync),
        validate_send: None,
    })
}

/// Aggregate budgets for play-phase `neoforge:registry_data_map_sync` deliveries in one epoch.
/// `max_total_wire_bytes` and `max_total_entries` are trusted host policy; all accounting
/// uses checked arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataMapSyncLimits {
    pub max_payloads: usize,
    pub max_total_wire_bytes: usize,
    pub max_total_entries: usize,
}
impl Default for DataMapSyncLimits {
    fn default() -> Self {
        Self {
            max_payloads: DEFAULT_MAX_SYNC_PAYLOADS,
            max_total_wire_bytes: DEFAULT_MAX_SYNC_WIRE_BYTES,
            max_total_entries: DEFAULT_MAX_SYNC_ENTRIES,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DataMapSyncUsage {
    pub payloads: usize,
    pub wire_bytes: usize,
    pub entries: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataMapTaskState {
    AwaitKnown,
    Negotiated,
    Poisoned,
    Closed,
}

/// Host contract for declaring genuinely implemented registry data maps, recording
/// negotiated maps, validating synced entries, and atomically applying per-registry updates.
/// There is deliberately no blanket or default implementation.
///
/// CONTRACT (enforced by the implementor):
/// * `known_data_maps` returns the exact set of `(registry, data_map_id) -> mandatory_sync`
///   that the host actually implements and can semantically enforce. Never copy from the peer
///   or fabricate an inventory. Must remain stable across the epoch; an unavailable host returns `Err`.
/// * `record_negotiated` records the negotiated `(registry, data_map_id)` intersection for
///   `epoch`. Returning `Err` aborts negotiation before any wire reply is emitted.
/// * `validate_entry` parses and validates `raw_json` for `(registry, data_map_id, entry_key)`
///   without mutating visible host state. Any malformed JSON, out-of-range value, or
///   unenforceable semantic MUST return `Err`.
/// * `commit_registry_atomically` atomically replaces all synced data maps for `registry` in
///   `epoch`. Returning `Err` MUST leave all visible host state unchanged.
/// * `clear_epoch` revokes all connection-local negotiated and synced data-map state for
///   `epoch` on disconnect or reconfiguration. `DataMapTask::close` invokes `clear_epoch`
///   at most once per task instance.
pub trait DataMapHost {
    type Prepared;

    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>>;

    fn record_negotiated(&mut self, epoch: u64, negotiated: &BTreeSet<DataMapKey>) -> Result<()>;

    fn validate_entry(
        &self,
        epoch: u64,
        registry: &Id,
        data_map_id: &Id,
        entry_key: &Id,
        raw_json: &str,
    ) -> Result<Self::Prepared>;

    fn commit_registry_atomically(
        &mut self,
        epoch: u64,
        registry: Id,
        prepared: BTreeMap<Id, BTreeMap<Id, Self::Prepared>>,
    ) -> Result<()>;

    fn clear_epoch(&mut self, epoch: u64);
}

/// Outcome of a completed `neoforge:known_registry_data_maps` negotiation step.
/// Contains the exact wire body to send on `neoforge:known_registry_data_maps_reply`.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "send reply_body on neoforge:known_registry_data_maps_reply"]
pub struct DataMapNegotiationOutcome {
    epoch: u64,
    reply_body: Vec<u8>,
    negotiated: BTreeSet<DataMapKey>,
}
impl DataMapNegotiationOutcome {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn reply_channel(&self) -> &'static str {
        REPLY_CHANNEL
    }
    pub fn reply_body(&self) -> &[u8] {
        &self.reply_body
    }
    pub fn into_reply_body(self) -> Vec<u8> {
        self.reply_body
    }
    /// Intersection of server-advertised synced data maps and local host known data maps.
    pub fn negotiated(&self) -> &BTreeSet<DataMapKey> {
        &self.negotiated
    }
}

/// Outcome of an atomically committed play-phase `neoforge:registry_data_map_sync` payload.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "record per-registry data map sync completion"]
pub struct DataMapSyncOutcome {
    epoch: u64,
    registry_key: Id,
    applied_maps: BTreeSet<Id>,
    applied_entries: usize,
}
impl DataMapSyncOutcome {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn registry_key(&self) -> &Id {
        &self.registry_key
    }
    pub fn applied_maps(&self) -> &BTreeSet<Id> {
        &self.applied_maps
    }
    pub fn applied_entries(&self) -> usize {
        self.applied_entries
    }
}

/// Epoch-scoped registry data-map task owning its host so callers cannot swap hosts
/// between negotiation, entry validation, and atomic registry commit.
///
/// Every error or unwinding panic transitions the task to `Poisoned` and refuses further
/// operations in this epoch. Calling `close` transitions any state (including `Poisoned`)
/// to `Closed` and revokes epoch-local host state at most once; `Closed` remains terminal.
pub struct DataMapTask<H: DataMapHost> {
    epoch: u64,
    host: H,
    limits: DataMapSyncLimits,
    state: DataMapTaskState,
    failure: Option<Error>,
    negotiated: BTreeSet<DataMapKey>,
    usage: DataMapSyncUsage,
}
impl<H: DataMapHost> DataMapTask<H> {
    pub fn new(epoch: u64, host: H, limits: DataMapSyncLimits) -> Result<Self> {
        let inventory = host.known_data_maps()?;
        // Preflight inventory bounds and reply encoding before offering channels.
        let reply = KnownRegistryDataMapsReplyPayload::from_inventory(inventory)?;
        reply.encode()?;
        Ok(Self {
            epoch,
            host,
            limits,
            state: DataMapTaskState::AwaitKnown,
            failure: None,
            negotiated: BTreeSet::new(),
            usage: DataMapSyncUsage::default(),
        })
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn state(&self) -> DataMapTaskState {
        self.state
    }
    /// First returned processing error; `None` if poisoned by an unwinding panic.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    pub fn negotiated(&self) -> &BTreeSet<DataMapKey> {
        &self.negotiated
    }
    pub fn usage(&self) -> DataMapSyncUsage {
        self.usage
    }
    pub fn host(&self) -> &H {
        &self.host
    }
    pub fn into_host(self) -> H {
        self.host
    }

    /// Handle the single configuration-phase `neoforge:known_registry_data_maps` payload.
    ///
    /// Enforces exact symmetric equality of mandatory `(registry, id)` sets (matching
    /// `ClientRegistryManager.handleKnownDataMaps`), records the negotiated intersection
    /// on the host, and returns the wire-ready `neoforge:known_registry_data_maps_reply` body.
    /// Any mismatch, malformed payload, duplicate delivery, or host failure poisons the epoch
    /// and emits NO reply.
    pub fn receive_known(&mut self, body: &[u8]) -> Result<DataMapNegotiationOutcome> {
        self.step(
            DataMapTaskState::AwaitKnown,
            DataMapTaskState::Negotiated,
            |this| {
                let remote = KnownRegistryDataMapsPayload::decode(body)?;
                let inventory = this.host.known_data_maps()?;
                let reply = KnownRegistryDataMapsReplyPayload::from_inventory(inventory)?;
                let reply_body = reply.encode()?;

                let our_mandatory: BTreeSet<DataMapKey> = inventory
                    .iter()
                    .filter(|&(_, &mandatory)| mandatory)
                    .map(|(k, _)| k.clone())
                    .collect();
                let their_mandatory = remote.mandatory_keys();
                let missing_our = our_mandatory.difference(&their_mandatory).next().is_some();
                let missing_their = their_mandatory.difference(&our_mandatory).next().is_some();
                match (missing_our, missing_their) {
                    (true, true) => {
                        return Err(Error::Invalid(
                            "bidirectional mandatory registry data map mismatch",
                        ));
                    }
                    (true, false) => {
                        return Err(Error::Invalid(
                            "server missing client mandatory registry data maps",
                        ));
                    }
                    (false, true) => {
                        return Err(Error::Invalid(
                            "client missing server mandatory registry data maps",
                        ));
                    }
                    (false, false) => {}
                }

                let remote_all = remote.all_keys();
                let negotiated: BTreeSet<DataMapKey> = inventory
                    .keys()
                    .filter(|k| remote_all.contains(*k))
                    .cloned()
                    .collect();

                this.host.record_negotiated(this.epoch, &negotiated)?;
                this.negotiated = negotiated.clone();

                Ok(DataMapNegotiationOutcome {
                    epoch: this.epoch,
                    reply_body,
                    negotiated,
                })
            },
        )
    }

    /// Handle a play-phase `neoforge:registry_data_map_sync` payload after negotiation.
    ///
    /// Rejects any registry or data map not negotiated in this epoch (or no longer present
    /// in `host.known_data_maps()`), validates every entry before touching visible host state,
    /// and commits the registry's data maps atomically.
    pub fn receive_sync(&mut self, body: &[u8]) -> Result<DataMapSyncOutcome> {
        self.step(
            DataMapTaskState::Negotiated,
            DataMapTaskState::Negotiated,
            |this| {
                let next_payloads = bounded_add(
                    this.usage.payloads,
                    1,
                    this.limits.max_payloads,
                    "data map sync payload count",
                )?;
                let next_wire_bytes = bounded_add(
                    this.usage.wire_bytes,
                    body.len(),
                    this.limits.max_total_wire_bytes,
                    "data map sync total wire bytes",
                )?;

                let payload = RegistryDataMapSyncPayload::decode(body)?;

                // Refuse any sync targeting a registry with zero negotiated data maps,
                // even if `payload.data_maps` is empty, so unnegotiated registries cannot
                // be cleared.
                let registry_negotiated = this
                    .negotiated
                    .iter()
                    .any(|k| k.registry == payload.registry_key);
                if !registry_negotiated {
                    return Err(Error::UnsupportedTask(format!(
                        "{SYNC_CHANNEL}: unnegotiated registry {}",
                        payload.registry_key
                    )));
                }

                let inventory = this.host.known_data_maps()?;
                let mut batch_entries = 0usize;
                for (map_id, entries) in &payload.data_maps {
                    let key = DataMapKey::new(payload.registry_key.clone(), map_id.clone());
                    if !this.negotiated.contains(&key) {
                        return Err(Error::UnsupportedTask(format!(
                            "{SYNC_CHANNEL}: unnegotiated data map {}/{}",
                            key.registry, key.id
                        )));
                    }
                    if !inventory.contains_key(&key) {
                        return Err(Error::UnsupportedTask(format!(
                            "{SYNC_CHANNEL}: data map no longer known {}/{}",
                            key.registry, key.id
                        )));
                    }
                    batch_entries = bounded_add(
                        batch_entries,
                        entries.len(),
                        MAX_SYNC_TOTAL_ENTRIES,
                        "data map sync batch entries",
                    )?;
                }
                let next_entries = bounded_add(
                    this.usage.entries,
                    batch_entries,
                    this.limits.max_total_entries,
                    "data map sync total entries",
                )?;

                let mut prepared: BTreeMap<Id, BTreeMap<Id, H::Prepared>> = BTreeMap::new();
                for (map_id, entries) in &payload.data_maps {
                    let mut prepared_entries = BTreeMap::new();
                    for (entry_key, raw_json) in entries {
                        let value = this.host.validate_entry(
                            this.epoch,
                            &payload.registry_key,
                            map_id,
                            entry_key,
                            raw_json,
                        )?;
                        prepared_entries.insert(entry_key.clone(), value);
                    }
                    prepared.insert(map_id.clone(), prepared_entries);
                }

                let applied_maps: BTreeSet<Id> = prepared.keys().cloned().collect();
                this.host.commit_registry_atomically(
                    this.epoch,
                    payload.registry_key.clone(),
                    prepared,
                )?;

                this.usage.payloads = next_payloads;
                this.usage.wire_bytes = next_wire_bytes;
                this.usage.entries = next_entries;

                Ok(DataMapSyncOutcome {
                    epoch: this.epoch,
                    registry_key: payload.registry_key,
                    applied_maps,
                    applied_entries: batch_entries,
                })
            },
        )
    }

    /// Close this epoch on disconnect or reconfiguration, clearing negotiated state and
    /// revoking epoch-local host state at most once. `Closed` is terminal.
    pub fn close(&mut self) {
        if self.state == DataMapTaskState::Closed {
            return;
        }
        self.negotiated.clear();
        self.host.clear_epoch(self.epoch);
        self.state = DataMapTaskState::Closed;
    }

    fn step<T>(
        &mut self,
        required: DataMapTaskState,
        next: DataMapTaskState,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.state == DataMapTaskState::Closed {
            return Err(Error::State("data map task closed"));
        }
        if self.state == DataMapTaskState::Poisoned {
            self.negotiated.clear();
            return Err(self
                .failure
                .clone()
                .unwrap_or(Error::State("data map task poisoned by panic")));
        }
        let correct = self.state == required;
        // Poison BEFORE parsing or host callbacks so an unwinding panic cannot retry.
        self.state = DataMapTaskState::Poisoned;
        let result = if correct {
            f(self)
        } else {
            Err(Error::State("data map task ordering"))
        };
        match result {
            Ok(value) => {
                self.state = next;
                Ok(value)
            }
            Err(err) => {
                self.negotiated.clear();
                self.failure = Some(err.clone());
                Err(err)
            }
        }
    }
}

/// Exact inventory of all 10 stock NeoForge 21.1.248 built-in data maps
/// (`NeoForgeDataMaps.java`, SHA-256
/// `595f7159b113ab59de4c77b8cae524a3bc32647c3fd1c0e8b8aa3abeb49c2ec9`).
///
/// All 10 use `.synced(..., false)` (optional sync). Listing them here documents the
/// exact baseline inventory; a real host must ONLY advertise built-ins that it actually
/// enforces semantically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuiltinDataMapKind {
    Compostables,
    FurnaceFuels,
    MonsterRoomMobs,
    Oxidizables,
    ParrotImitations,
    RaidHeroGifts,
    Strippables,
    VibrationFrequencies,
    VillagerTypes,
    Waxables,
}
impl BuiltinDataMapKind {
    pub const ALL: [Self; 10] = [
        Self::Compostables,
        Self::FurnaceFuels,
        Self::MonsterRoomMobs,
        Self::Oxidizables,
        Self::ParrotImitations,
        Self::RaidHeroGifts,
        Self::Strippables,
        Self::VibrationFrequencies,
        Self::VillagerTypes,
        Self::Waxables,
    ];

    pub const fn registry_str(self) -> &'static str {
        match self {
            Self::Compostables | Self::FurnaceFuels => "minecraft:item",
            Self::MonsterRoomMobs | Self::ParrotImitations => "minecraft:entity_type",
            Self::Oxidizables | Self::Strippables | Self::Waxables => "minecraft:block",
            Self::RaidHeroGifts => "minecraft:villager_profession",
            Self::VibrationFrequencies => "minecraft:game_event",
            Self::VillagerTypes => "minecraft:worldgen/biome",
        }
    }

    pub const fn id_str(self) -> &'static str {
        match self {
            Self::Compostables => "neoforge:compostables",
            Self::FurnaceFuels => "neoforge:furnace_fuels",
            Self::MonsterRoomMobs => "neoforge:monster_room_mobs",
            Self::Oxidizables => "neoforge:oxidizables",
            Self::ParrotImitations => "neoforge:parrot_imitations",
            Self::RaidHeroGifts => "neoforge:raid_hero_gifts",
            Self::Strippables => "neoforge:strippables",
            Self::VibrationFrequencies => "neoforge:vibration_frequencies",
            Self::VillagerTypes => "neoforge:villager_types",
            Self::Waxables => "neoforge:waxables",
        }
    }

    /// Stock NeoForge 21.1.248 registers every built-in data map with `mandatory = false`.
    pub const fn mandatory_sync(self) -> bool {
        false
    }

    pub fn key(self) -> Result<DataMapKey> {
        DataMapKey::parse(self.registry_str(), self.id_str())
    }

    pub fn from_key(registry: &Id, id: &Id) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.registry_str() == registry.as_str() && kind.id_str() == id.as_str())
    }

    /// Returns the exact 10-entry stock NeoForge 21.1.248 built-in descriptor map.
    /// Hosts must filter this down to the subset they actually enforce semantically.
    pub fn stock_inventory() -> Result<BTreeMap<DataMapKey, bool>> {
        let mut map = BTreeMap::new();
        for kind in Self::ALL {
            map.insert(kind.key()?, kind.mandatory_sync());
        }
        Ok(map)
    }
}

/// Decoded wire value for any of the 10 stock NeoForge 21.1.248 built-in data maps,
/// matching each map's exact `networkCodec` in `NeoForgeDataMaps.java`.
#[derive(Debug, Clone, PartialEq)]
pub enum BuiltinDataMapValue {
    /// `neoforge:compostables` (`Compostable.CHANCE_CODEC`): finite float in `[0.0, 1.0]`.
    CompostableChance(f32),
    /// `neoforge:furnace_fuels` (`FurnaceFuel.BURN_TIME_CODEC`): positive `i32` (`>= 1`).
    FurnaceFuelBurnTime(i32),
    /// `neoforge:monster_room_mobs` (`MonsterRoomMob.WEIGHT_CODEC`): non-negative `i32` (`>= 0`).
    MonsterRoomMobWeight(i32),
    /// `neoforge:oxidizables` (`Oxidizable.OXIDIZABLE_CODEC`): next block ID.
    OxidizableNextStage(Id),
    /// `neoforge:parrot_imitations` (`ParrotImitation.SOUND_CODEC`): sound event ID.
    ParrotImitationSound(Id),
    /// `neoforge:raid_hero_gifts` (`RaidHeroGift.LOOT_TABLE_CODEC`): loot table ID.
    RaidHeroGiftLootTable(Id),
    /// `neoforge:strippables` (`Strippable.STRIPPED_BLOCK_CODEC`): stripped block ID.
    StrippableBlock(Id),
    /// `neoforge:vibration_frequencies` (`VibrationFrequency.FREQUENCY_CODEC`): `1..=15`.
    VibrationFrequency(u8),
    /// `neoforge:villager_types` (`BiomeVillagerType.TYPE_CODEC`): villager type ID.
    BiomeVillagerType(Id),
    /// `neoforge:waxables` (`Waxable.WAXABLE_CODEC`): waxed block ID.
    WaxableBlock(Id),
}
impl BuiltinDataMapValue {
    pub fn kind(&self) -> BuiltinDataMapKind {
        match self {
            Self::CompostableChance(_) => BuiltinDataMapKind::Compostables,
            Self::FurnaceFuelBurnTime(_) => BuiltinDataMapKind::FurnaceFuels,
            Self::MonsterRoomMobWeight(_) => BuiltinDataMapKind::MonsterRoomMobs,
            Self::OxidizableNextStage(_) => BuiltinDataMapKind::Oxidizables,
            Self::ParrotImitationSound(_) => BuiltinDataMapKind::ParrotImitations,
            Self::RaidHeroGiftLootTable(_) => BuiltinDataMapKind::RaidHeroGifts,
            Self::StrippableBlock(_) => BuiltinDataMapKind::Strippables,
            Self::VibrationFrequency(_) => BuiltinDataMapKind::VibrationFrequencies,
            Self::BiomeVillagerType(_) => BuiltinDataMapKind::VillagerTypes,
            Self::WaxableBlock(_) => BuiltinDataMapKind::Waxables,
        }
    }

    /// Strict RFC 8259 scalar JSON parser matching each built-in's exact `networkCodec`.
    pub fn parse_network_json(kind: BuiltinDataMapKind, raw_json: &str) -> Result<Self> {
        if raw_json.len() > MAX_JSON_VALUE_BYTES {
            return Err(Error::Limit("data map json value"));
        }
        let s = trim_json_ws(raw_json);
        if s.is_empty() {
            return Err(Error::Invalid("empty data map json value"));
        }
        match kind {
            BuiltinDataMapKind::Compostables => {
                let v = parse_json_f32(s)?;
                if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                    return Err(Error::Invalid("compostable chance out of range"));
                }
                let normalized = if v == 0.0 { 0.0 } else { v };
                Ok(Self::CompostableChance(normalized))
            }
            BuiltinDataMapKind::FurnaceFuels => {
                let v = parse_json_i32(s)?;
                if v < 1 {
                    return Err(Error::Invalid("furnace fuel burn_time must be positive"));
                }
                Ok(Self::FurnaceFuelBurnTime(v))
            }
            BuiltinDataMapKind::MonsterRoomMobs => {
                let v = parse_json_i32(s)?;
                if v < 0 {
                    return Err(Error::Invalid(
                        "monster room mob weight must be non-negative",
                    ));
                }
                Ok(Self::MonsterRoomMobWeight(v))
            }
            BuiltinDataMapKind::Oxidizables => Ok(Self::OxidizableNextStage(parse_json_id(s)?)),
            BuiltinDataMapKind::ParrotImitations => {
                Ok(Self::ParrotImitationSound(parse_json_id(s)?))
            }
            BuiltinDataMapKind::RaidHeroGifts => Ok(Self::RaidHeroGiftLootTable(parse_json_id(s)?)),
            BuiltinDataMapKind::Strippables => Ok(Self::StrippableBlock(parse_json_id(s)?)),
            BuiltinDataMapKind::VibrationFrequencies => {
                let v = parse_json_i32(s)?;
                if !(1..=15).contains(&v) {
                    return Err(Error::Invalid("vibration frequency out of range"));
                }
                Ok(Self::VibrationFrequency(v as u8))
            }
            BuiltinDataMapKind::VillagerTypes => Ok(Self::BiomeVillagerType(parse_json_id(s)?)),
            BuiltinDataMapKind::Waxables => Ok(Self::WaxableBlock(parse_json_id(s)?)),
        }
    }

    /// Encode this built-in value to its canonical `networkCodec` JSON representation.
    pub fn encode_network_json(&self) -> Result<String> {
        match self {
            Self::CompostableChance(v) => {
                if !v.is_finite() || !(0.0..=1.0).contains(v) {
                    return Err(Error::Invalid("compostable chance out of range"));
                }
                let normalized = if *v == 0.0 { 0.0 } else { *v };
                Ok(format!("{normalized}"))
            }
            Self::FurnaceFuelBurnTime(v) => {
                if *v < 1 {
                    return Err(Error::Invalid("furnace fuel burn_time must be positive"));
                }
                Ok(v.to_string())
            }
            Self::MonsterRoomMobWeight(v) => {
                if *v < 0 {
                    return Err(Error::Invalid(
                        "monster room mob weight must be non-negative",
                    ));
                }
                Ok(v.to_string())
            }
            Self::VibrationFrequency(v) => {
                if !(1..=15).contains(v) {
                    return Err(Error::Invalid("vibration frequency out of range"));
                }
                Ok(v.to_string())
            }
            Self::OxidizableNextStage(id)
            | Self::ParrotImitationSound(id)
            | Self::RaidHeroGiftLootTable(id)
            | Self::StrippableBlock(id)
            | Self::BiomeVillagerType(id)
            | Self::WaxableBlock(id) => Ok(format!("\"{}\"", id.as_str())),
        }
    }
}

/// Explicit host capability set for stock NeoForge built-in data maps.
/// Defaults to empty (supports none) so a host must opt into every built-in it
/// genuinely enforces at runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuiltinDataMapCapabilities {
    supported: BTreeSet<BuiltinDataMapKind>,
}
impl BuiltinDataMapCapabilities {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_supported(mut self, kind: BuiltinDataMapKind) -> Self {
        self.supported.insert(kind);
        self
    }

    pub fn supports(&self, kind: BuiltinDataMapKind) -> bool {
        self.supported.contains(&kind)
    }

    /// Build the exact host inventory map corresponding to the declared supported built-ins.
    pub fn inventory(&self) -> Result<BTreeMap<DataMapKey, bool>> {
        let mut map = BTreeMap::new();
        for &kind in &self.supported {
            map.insert(kind.key()?, kind.mandatory_sync());
        }
        Ok(map)
    }

    /// Decode and enforce a synced entry against the host's declared built-in capabilities.
    /// Refuses unknown maps and built-ins the host has not explicitly attested it enforces.
    pub fn decode_enforced(
        &self,
        registry: &Id,
        data_map_id: &Id,
        raw_json: &str,
    ) -> Result<BuiltinDataMapValue> {
        let kind = BuiltinDataMapKind::from_key(registry, data_map_id).ok_or_else(|| {
            Error::UnsupportedTask(format!(
                "{SYNC_CHANNEL}: unknown built-in data map {registry}/{data_map_id}"
            ))
        })?;
        if !self.supports(kind) {
            return Err(Error::UnsupportedTask(format!(
                "{SYNC_CHANNEL}: unenforceable built-in data map {registry}/{data_map_id}"
            )));
        }
        BuiltinDataMapValue::parse_network_json(kind, raw_json)
    }
}

fn trim_json_ws(s: &str) -> &str {
    s.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
}

fn parse_json_i32(s: &str) -> Result<i32> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return Err(Error::Invalid("invalid json integer"));
    }
    let digits = if bytes[0] == b'-' { &bytes[1..] } else { bytes };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return Err(Error::Invalid("invalid json integer"));
    }
    if digits.len() > 1 && digits[0] == b'0' {
        return Err(Error::Invalid("invalid json integer leading zero"));
    }
    s.parse::<i32>()
        .map_err(|_| Error::Invalid("json integer out of range"))
}

fn parse_json_f32(s: &str) -> Result<f32> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return Err(Error::Invalid("invalid json number"));
    }
    let mut i = 0usize;
    if bytes[i] == b'-' {
        i += 1;
        if i == bytes.len() {
            return Err(Error::Invalid("invalid json number"));
        }
    }
    if bytes[i] == b'0' {
        i += 1;
        if i < bytes.len() && bytes[i].is_ascii_digit() {
            return Err(Error::Invalid("invalid json number leading zero"));
        }
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return Err(Error::Invalid("invalid json number"));
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac_start {
            return Err(Error::Invalid("invalid json number fraction"));
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            return Err(Error::Invalid("invalid json number exponent"));
        }
    }
    if i != bytes.len() {
        return Err(Error::Invalid("invalid json number"));
    }
    s.parse::<f32>()
        .map_err(|_| Error::Invalid("invalid json number"))
}

fn parse_json_id(s: &str) -> Result<Id> {
    let inner = s
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or(Error::Invalid("expected json string"))?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if (ch as u32) < 0x20 {
            return Err(Error::Invalid("unescaped control char in json string"));
        }
        if ch == '"' {
            return Err(Error::Invalid("unescaped quote in json string"));
        }
        if ch == '\\' {
            let esc = chars
                .next()
                .ok_or(Error::Invalid("truncated json escape"))?;
            match esc {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(
                            chars
                                .next()
                                .ok_or(Error::Invalid("truncated json unicode escape"))?,
                        );
                    }
                    let code = u32::from_str_radix(&hex, 16)
                        .map_err(|_| Error::Invalid("invalid json unicode escape"))?;
                    // ResourceLocations are strictly lowercase ASCII; reject non-ASCII or control escapes.
                    if !(0x20..=0x7e).contains(&code) {
                        return Err(Error::Invalid("disallowed json unicode escape"));
                    }
                    out.push(char::from_u32(code).ok_or(Error::Invalid("invalid unicode scalar"))?);
                }
                _ => return Err(Error::Invalid("unsupported json escape")),
            }
        } else {
            out.push(ch);
        }
    }
    Id::parse(&out)
}
