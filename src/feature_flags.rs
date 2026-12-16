//! Exact-baseline feature-flag equality task (`flag-primitive`) and host-owned
//! implemented-feature inventory & enforcement (`GOAL.md` step 17, `host-flags`).
//!
//! Audited against the official NeoForge 21.1.248 sources artifact (SHA-256
//! `b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`), pinned in
//! `provenance/feature-flags.json`, and Horizon pin
//! `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (`docs/horizon-host-inventory-audit.md`).
//!
//! Safety invariants:
//! * Local inventory must come from the actual host implementation, never copied
//!   from peer `UpdateEnabledFeatures` or local world enabled-feature state.
//! * `HostFlagInventoryState::Unavailable` is explicit and never creates a channel
//!   offer; an empty set is only permitted through a host-enforced
//!   `HostFlagPolicy::RestrictedEmptyOnly` profile bound to an
//!   `ImplementationLifetime`.
//! * Non-empty modded flags require audited concrete entries (`ImplementedFlagEntry`)
//!   outside the `minecraft:` vanilla namespace and active host enforcement.
//! * No global defaults, play permission, configuration finish permission,
//!   feature-ID allocation, or game semantics are granted by this module.
use crate::{
    check_baseline,
    codec::{Id, Reader, Writer, MAX_CHANNELS},
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

pub const DATA_CHANNEL: &str = "neoforge:feature_flags";
pub const ACK_CHANNEL: &str = "neoforge:feature_flags_ack";
pub const VERSION: &str = "1";
pub const MAX_FLAGS: usize = MAX_CHANNELS;
/// Local cap on an implementation profile identifier in UTF-8 bytes.
pub const MAX_PROFILE_ID: usize = 128;
/// Local cap on an audited flag semantics tag in UTF-8 bytes.
pub const MAX_AUDIT_TAG: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureFlagData {
    pub modded_flags: BTreeSet<Id>,
}
impl FeatureFlagData {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let count = r.count(MAX_FLAGS)?;
        let mut modded_flags = BTreeSet::new();
        for _ in 0..count {
            let id = r.id()?;
            if !modded_flags.insert(id.clone()) {
                return Err(Error::Duplicate(id.to_string()));
            }
        }
        r.finish()?;
        Ok(Self { modded_flags })
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = Writer::new();
        w.count(self.modded_flags.len(), MAX_FLAGS)?;
        for id in &self.modded_flags {
            w.id(id)?;
        }
        Ok(w.finish())
    }
}
/// Unit codec under strict complete-payload framing. Not an acknowledgment sender.
pub fn validate_ack(bytes: &[u8]) -> Result<()> {
    Reader::new(bytes)?.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    AwaitData,
    Checked,
    Failed,
    Closed,
}
/// A successful equality comparison permits only this task's empty acknowledgment.
/// The host attests that its complete modded flag inventory is semantically real.
/// Names alone do not implement flags; an empty set is an EXPLICIT host assertion,
/// not an inferred fallback. Discard task on epoch end and on failed ack transport.
pub struct FeatureFlagTask {
    local: BTreeSet<Id>,
    state: State,
}
impl FeatureFlagTask {
    pub fn new(local_modded_flags: BTreeSet<Id>) -> Result<Self> {
        // Preflight both count and aggregate body bounds before any offer.
        FeatureFlagData {
            modded_flags: local_modded_flags.clone(),
        }
        .encode()?;
        Ok(Self {
            local: local_modded_flags,
            state: State::AwaitData,
        })
    }
    pub fn state(&self) -> State {
        self.state
    }
    /// Called ONLY after server-selected inbound and outbound channels are active.
    /// Checks equality in both directions; a remote subset is not sufficient.
    /// Errors are terminal and clear inventory. Duplicate delivery is refused.
    pub fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>> {
        if self.state != State::AwaitData {
            self.fail();
            return Err(Error::State("feature flag task ordering"));
        }
        self.state = State::Failed;
        match FeatureFlagData::decode(body) {
            Ok(remote) if remote.modded_flags == self.local => {
                self.state = State::Checked;
                Ok(Vec::new())
            }
            Ok(_) => {
                self.fail();
                Err(Error::Invalid("modded feature flag inventory mismatch"))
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

/// Real wire validators for `neoforge:feature_flags` (configuration, clientbound,
/// optional, version `"1"`) and `neoforge:feature_flags_ack` (configuration,
/// serverbound, optional, version `"1"`). Semantic comparison runs in
/// [`FeatureFlagTask`] / [`HostFlagTask`] after negotiated ingress validation.
pub fn channel_registrations() -> Result<Vec<crate::negotiation::Registration>> {
    registrations()
}

/// Real wire validators for Loader's private task-backed offers. Semantic
/// comparison runs in FeatureFlagTask after negotiated ingress validation.
pub(crate) fn registrations() -> Result<Vec<crate::negotiation::Registration>> {
    use crate::{
        codec::{Phase, MAX_BODY},
        negotiation::{Direction, Registration},
    };
    fn validate_data(body: &[u8]) -> Result<()> {
        FeatureFlagData::decode(body).map(|_| ())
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

/// Returns `true` if `id` is in the vanilla `minecraft:` namespace.
/// Vanilla feature flags (such as `minecraft:vanilla` synthesized by Horizon's
/// `FeatureFlags::iter()`) are handled by vanilla `UpdateEnabledFeatures` and
/// are never modded NeoForge feature flags.
pub fn is_vanilla_flag(id: &Id) -> bool {
    id.as_str().starts_with("minecraft:")
}

fn validate_label(value: &str, max_len: usize, limit_label: &'static str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(Error::Invalid(limit_label));
    }
    if value.len() > max_len {
        return Err(Error::Limit(limit_label));
    }
    if value
        .bytes()
        .any(|b| b.is_ascii_control() || !(b.is_ascii_graphic() || b == b' '))
    {
        return Err(Error::Invalid(limit_label));
    }
    Ok(())
}

/// Exact-baseline implementation/profile lifetime identity.
///
/// Binds a host-owned feature-flag inventory snapshot to the loaded client
/// implementation lifetime rather than peer-provided enabled features, world
/// state, namespaces, or a pack hash alone. There is deliberately no `Default`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ImplementationLifetime {
    profile_id: String,
    generation: u64,
}
impl ImplementationLifetime {
    /// Construct a lifetime token for the exact supported baseline
    /// (`1.21.1` / protocol `767` / NeoForge `21.1.248`).
    /// Rejects non-baseline versions, zero generations, and invalid profile IDs.
    pub fn new(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        profile_id: impl Into<String>,
        generation: u64,
    ) -> Result<Self> {
        check_baseline(minecraft, protocol, loader)?;
        if generation == 0 {
            return Err(Error::Invalid("implementation lifetime generation"));
        }
        let profile_id = profile_id.into();
        validate_label(&profile_id, MAX_PROFILE_ID, "implementation profile id")?;
        Ok(Self {
            profile_id,
            generation,
        })
    }
    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

/// Explicit reason why the host cannot attest a complete implemented modded
/// feature-flag inventory. Any `Unavailable` state prevents offering the
/// `neoforge:feature_flags` / `neoforge:feature_flags_ack` channel pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryUnavailableReason {
    /// The host only exposes enabled feature names, not a complete registry of
    /// implemented modded flags.
    NoAuthoritativeInventory,
    /// No client implementation profile is currently loaded.
    ProfileNotLoaded,
    /// One or more modded flags lack separately audited concrete semantics.
    UnverifiedSemantics,
    /// The prior implementation lifetime was invalidated or reloaded.
    LifetimeExpired,
}

/// Policy classification for a known, host-owned modded feature-flag inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFlagPolicy {
    /// The host explicitly establishes and enforces that zero modded feature
    /// flags are implemented or may be enabled.
    RestrictedEmptyOnly,
    /// The host implements a concrete, non-empty set of separately audited
    /// modded feature flags.
    ImplementedSet,
}

/// One concrete modded feature flag backed by separately audited host behavior.
/// Rejects `minecraft:` vanilla namespace flags so synthesized `minecraft:vanilla`
/// or vanilla enabled flags can never leak into the modded inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplementedFlagEntry {
    id: Id,
    semantics_audit_tag: String,
}
impl ImplementedFlagEntry {
    pub fn new(id: Id, semantics_audit_tag: impl Into<String>) -> Result<Self> {
        if is_vanilla_flag(&id) {
            return Err(Error::Invalid(
                "vanilla namespace flag is not a modded feature flag",
            ));
        }
        let semantics_audit_tag = semantics_audit_tag.into();
        validate_label(
            &semantics_audit_tag,
            MAX_AUDIT_TAG,
            "feature flag semantics audit tag",
        )?;
        Ok(Self {
            id,
            semantics_audit_tag,
        })
    }
    pub fn id(&self) -> &Id {
        &self.id
    }
    pub fn semantics_audit_tag(&self) -> &str {
        &self.semantics_audit_tag
    }
}

/// Immutable, lifetime-bound snapshot of the host's complete implemented modded
/// feature-flag inventory. Preflights wire count and byte limits at creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFlagSnapshot {
    lifetime: ImplementationLifetime,
    policy: HostFlagPolicy,
    entries: BTreeMap<Id, ImplementedFlagEntry>,
    modded_flags: BTreeSet<Id>,
}
impl HostFlagSnapshot {
    /// Explicit empty-only restricted profile snapshot bound to `lifetime`.
    /// This alone does NOT authorize offers: [`HostFlagTask::try_open`] still
    /// requires the host to pass [`HostFeatureFlagHost::enforce_empty_restriction`].
    pub fn restricted_empty(lifetime: ImplementationLifetime) -> Self {
        Self {
            lifetime,
            policy: HostFlagPolicy::RestrictedEmptyOnly,
            entries: BTreeMap::new(),
            modded_flags: BTreeSet::new(),
        }
    }
    /// Non-empty audited modded flag inventory bound to `lifetime`.
    /// Rejects empty lists (use [`Self::restricted_empty`]), duplicate flag IDs,
    /// vanilla `minecraft:` flags, and inventories exceeding wire bounds.
    pub fn implemented(
        lifetime: ImplementationLifetime,
        entries: Vec<ImplementedFlagEntry>,
    ) -> Result<Self> {
        if entries.is_empty() {
            return Err(Error::Invalid(
                "implemented flag snapshot requires at least one entry",
            ));
        }
        let mut entry_map = BTreeMap::new();
        let mut modded_flags = BTreeSet::new();
        for entry in entries {
            if is_vanilla_flag(&entry.id) {
                return Err(Error::Invalid(
                    "vanilla namespace flag is not a modded feature flag",
                ));
            }
            if !modded_flags.insert(entry.id.clone()) {
                return Err(Error::Duplicate(entry.id.to_string()));
            }
            entry_map.insert(entry.id.clone(), entry);
        }
        // Preflight count and aggregate wire byte bounds before any offer.
        FeatureFlagData {
            modded_flags: modded_flags.clone(),
        }
        .encode()?;
        Ok(Self {
            lifetime,
            policy: HostFlagPolicy::ImplementedSet,
            entries: entry_map,
            modded_flags,
        })
    }
    pub fn lifetime(&self) -> &ImplementationLifetime {
        &self.lifetime
    }
    pub fn policy(&self) -> HostFlagPolicy {
        self.policy
    }
    pub fn entries(&self) -> &BTreeMap<Id, ImplementedFlagEntry> {
        &self.entries
    }
    pub fn modded_flags(&self) -> &BTreeSet<Id> {
        &self.modded_flags
    }
}

/// Explicit host capability state: either `Unavailable` (no channel offer
/// permitted) or `Known` (tied to an `ImplementationLifetime` and subject to
/// active host enforcement). Deliberately has no `Default`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFlagInventoryState {
    Unavailable(InventoryUnavailableReason),
    Known(HostFlagSnapshot),
}

/// Source of runtime enabled-feature names (never implementation evidence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EnabledFeatureSource {
    /// Server-sent `UpdateEnabledFeatures` (`Event::Features` / `remote.features`).
    PeerUpdateEnabledFeatures,
    /// Local world / load-condition enabled feature set (`enabled_feature_ids`).
    LocalWorldState,
}

/// Host contract binding the modded feature-flag inventory to implementation
/// lifetime and real host enforcement. There is deliberately no blanket or
/// default implementation.
///
/// CONTRACT:
/// * `implementation_lifetime` returns the currently active loaded profile
///   lifetime, or `Err` if no profile is active.
/// * `flag_inventory` returns `Unavailable` when the host cannot attest a
///   complete implemented modded-flag inventory, or `Known(snapshot)` bound to
///   its active lifetime.
/// * `enforce_empty_restriction` verifies that a `RestrictedEmptyOnly` host
///   actively enforces zero modded flags (not a passive/unverified empty set).
/// * `enforce_modded_flag` verifies that the host actively implements and
///   enforces `flag` under `lifetime`, and MUST refuse any unimplemented flag
///   (and ALL flags on a `RestrictedEmptyOnly` host).
/// * `apply_verified_flags` atomically records epoch-local verified flags after
///   exact equality succeeds, refusing on lifetime mismatch or enforcement failure.
/// * `clear_flag_epoch` revokes epoch-local verified state on failure, failed
///   ack transport, disconnect, or reconfigure.
pub trait HostFeatureFlagHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime>;
    fn flag_inventory(&self) -> HostFlagInventoryState;
    fn enforce_empty_restriction(&self, lifetime: &ImplementationLifetime) -> Result<()>;
    fn enforce_modded_flag(&self, lifetime: &ImplementationLifetime, flag: &Id) -> Result<()>;
    fn apply_verified_flags(
        &mut self,
        epoch: u64,
        lifetime: &ImplementationLifetime,
        verified: &BTreeSet<Id>,
    ) -> Result<()>;
    fn clear_flag_epoch(&mut self, epoch: u64);
}

/// Result of attempting to open a host-backed feature-flag task for an epoch.
pub enum HostFlagOffer<H: HostFeatureFlagHost> {
    /// Host inventory is `Unavailable`; do NOT offer `neoforge:feature_flags`
    /// or `neoforge:feature_flags_ack`.
    Disabled {
        host: H,
        reason: InventoryUnavailableReason,
    },
    /// Host inventory is `Known`, lifetime-bound, and actively enforced; the
    /// caller may offer [`HostFlagTask::registrations`].
    Active(HostFlagTask<H>),
}

/// Evidence that `neoforge:feature_flags` matched the host's complete
/// implemented modded-flag inventory and the host accepted epoch application.
/// Permits ONLY sending the empty `neoforge:feature_flags_ack` payload — NEVER
/// configuration finish or play entry.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "send neoforge:feature_flags_ack or fail the epoch via on_ack_send_failed"]
pub struct HostFlagOutcome {
    epoch: u64,
    lifetime: ImplementationLifetime,
    ack_channel: Id,
    ack_body: Vec<u8>,
    verified_flags: BTreeSet<Id>,
}
impl HostFlagOutcome {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn lifetime(&self) -> &ImplementationLifetime {
        &self.lifetime
    }
    pub fn ack_channel(&self) -> &Id {
        &self.ack_channel
    }
    pub fn ack_body(&self) -> &[u8] {
        &self.ack_body
    }
    pub fn verified_flags(&self) -> &BTreeSet<Id> {
        &self.verified_flags
    }
}

/// Epoch-scoped, host-backed feature-flag task wired directly to the real
/// [`FeatureFlagTask`]. Owns its host so callers cannot swap hosts between
/// offer preflight, delivery, and epoch cleanup.
pub struct HostFlagTask<H: HostFeatureFlagHost> {
    epoch: u64,
    lifetime: ImplementationLifetime,
    policy: HostFlagPolicy,
    expected_flags: BTreeSet<Id>,
    inner: FeatureFlagTask,
    host: H,
    state: State,
    failure: Option<Error>,
    epoch_cleared: bool,
    enabled_observations: BTreeMap<EnabledFeatureSource, BTreeSet<Id>>,
}

struct PoisonGuard<'a, H: HostFeatureFlagHost> {
    task: &'a mut HostFlagTask<H>,
    disarmed: bool,
}
impl<H: HostFeatureFlagHost> Drop for PoisonGuard<'_, H> {
    fn drop(&mut self) {
        if !self.disarmed {
            self.task.poison_internal(None);
        }
    }
}

impl<H: HostFeatureFlagHost> HostFlagTask<H> {
    /// Preflight host lifetime, inventory availability, and active host
    /// enforcement before creating any channel offer.
    ///
    /// * Returns `Ok(HostFlagOffer::Disabled { .. })` when the host reports
    ///   `HostFlagInventoryState::Unavailable` (no offer may be created).
    /// * Returns `Err(..)` when the host lifetime is stale/mismatched, the
    ///   snapshot is bound to a different lifetime, or host enforcement fails.
    /// * Returns `Ok(HostFlagOffer::Active(task))` only when the host's
    ///   inventory is `Known`, matches `expected_lifetime`, passes active host
    ///   enforcement, and constructs a valid [`FeatureFlagTask`].
    pub fn try_open(
        epoch: u64,
        host: H,
        expected_lifetime: ImplementationLifetime,
    ) -> Result<HostFlagOffer<H>> {
        let active_lifetime = host.implementation_lifetime()?;
        if active_lifetime != expected_lifetime {
            return Err(Error::State("host implementation lifetime mismatch"));
        }
        let snapshot = match host.flag_inventory() {
            HostFlagInventoryState::Unavailable(reason) => {
                return Ok(HostFlagOffer::Disabled { host, reason });
            }
            HostFlagInventoryState::Known(snapshot) => snapshot,
        };
        if snapshot.lifetime() != &expected_lifetime {
            return Err(Error::State("stale feature flag inventory snapshot"));
        }
        verify_host_enforcement(&host, &expected_lifetime, &snapshot)?;
        let expected_flags = snapshot.modded_flags().clone();
        let inner = FeatureFlagTask::new(expected_flags.clone())?;
        Ok(HostFlagOffer::Active(Self {
            epoch,
            lifetime: expected_lifetime,
            policy: snapshot.policy(),
            expected_flags,
            inner,
            host,
            state: State::AwaitData,
            failure: None,
            epoch_cleared: false,
            enabled_observations: BTreeMap::new(),
        }))
    }

    /// Exact channel registrations (`neoforge:feature_flags` clientbound and
    /// `neoforge:feature_flags_ack` serverbound, configuration, optional, v1).
    pub fn registrations(&self) -> Result<Vec<crate::negotiation::Registration>> {
        if self.state != State::AwaitData {
            return Err(Error::State("feature flag task not open for offers"));
        }
        channel_registrations()
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn lifetime(&self) -> &ImplementationLifetime {
        &self.lifetime
    }
    pub fn policy(&self) -> HostFlagPolicy {
        self.policy
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    pub fn host(&self) -> &H {
        &self.host
    }
    pub fn into_host(self) -> H {
        self.host
    }
    pub fn expected_flags(&self) -> &BTreeSet<Id> {
        &self.expected_flags
    }
    pub fn observed_enabled(&self, source: EnabledFeatureSource) -> Option<&BTreeSet<Id>> {
        self.enabled_observations.get(&source)
    }

    /// Returns `true` ONLY while this task AND the underlying [`FeatureFlagTask`]
    /// are `State::Checked` and the host remains on the exact same
    /// [`ImplementationLifetime`]. Never grants configuration finish or play.
    pub fn is_checked(&self) -> bool {
        self.state == State::Checked
            && self.inner.state() == State::Checked
            && self
                .host
                .implementation_lifetime()
                .ok()
                .is_some_and(|current| current == self.lifetime)
    }

    /// Observe runtime enabled feature names from `UpdateEnabledFeatures` or
    /// local world state.
    ///
    /// Enabled feature names NEVER mutate the host's implemented-flag inventory
    /// or the underlying [`FeatureFlagTask`]. Vanilla `minecraft:*` flags are
    /// recorded strictly as enabled state; any non-vanilla modded flag MUST be
    /// in the implemented inventory and actively enforced by the host, otherwise
    /// the epoch fails closed.
    pub fn observe_enabled_features(
        &mut self,
        source: EnabledFeatureSource,
        enabled: &BTreeSet<Id>,
    ) -> Result<()> {
        if !matches!(self.state, State::AwaitData | State::Checked) {
            self.poison_internal(Some(Error::State(
                "feature flag task cannot observe enabled features",
            )));
            return Err(Error::State(
                "feature flag task cannot observe enabled features",
            ));
        }
        if enabled.len() > MAX_FLAGS {
            let err = Error::Limit("enabled feature flags");
            self.poison_internal(Some(err.clone()));
            return Err(err);
        }
        let mut guard = PoisonGuard {
            task: self,
            disarmed: false,
        };
        let result = (|| -> Result<()> {
            let active_lifetime = guard.task.host.implementation_lifetime()?;
            if active_lifetime != guard.task.lifetime {
                return Err(Error::State("host implementation lifetime changed"));
            }
            for flag in enabled {
                if is_vanilla_flag(flag) {
                    continue;
                }
                if !guard.task.expected_flags.contains(flag) {
                    return Err(Error::Invalid(
                        "enabled modded feature flag not implemented by host",
                    ));
                }
                guard
                    .task
                    .host
                    .enforce_modded_flag(&guard.task.lifetime, flag)?;
            }
            guard
                .task
                .enabled_observations
                .insert(source, enabled.clone());
            Ok(())
        })();
        match result {
            Ok(()) => {
                guard.disarmed = true;
                Ok(())
            }
            Err(err) => {
                guard.disarmed = true;
                guard.task.poison_internal(Some(err.clone()));
                Err(err)
            }
        }
    }

    /// Receive one complete, negotiated `neoforge:feature_flags` payload body.
    ///
    /// Re-verifies host lifetime, inventory stability, and host enforcement,
    /// delegates exact bidirectional set equality to the real [`FeatureFlagTask`],
    /// validates the empty ack, and commits epoch-local state via
    /// [`HostFeatureFlagHost::apply_verified_flags`]. Any error or unwinding
    /// panic poisons the task, revokes epoch state, and emits NO ack.
    pub fn receive(&mut self, body: &[u8]) -> Result<HostFlagOutcome> {
        if self.state != State::AwaitData {
            let err = Error::State("feature flag task ordering");
            self.poison_internal(Some(err.clone()));
            return Err(err);
        }
        let mut guard = PoisonGuard {
            task: self,
            disarmed: false,
        };
        let result = (|| -> Result<HostFlagOutcome> {
            let active_lifetime = guard.task.host.implementation_lifetime()?;
            if active_lifetime != guard.task.lifetime {
                return Err(Error::State("host implementation lifetime changed"));
            }
            let current_snapshot = match guard.task.host.flag_inventory() {
                HostFlagInventoryState::Unavailable(_) => {
                    return Err(Error::State(
                        "host feature flag inventory became unavailable",
                    ));
                }
                HostFlagInventoryState::Known(snapshot) => snapshot,
            };
            if current_snapshot.lifetime() != &guard.task.lifetime
                || current_snapshot.policy() != guard.task.policy
                || current_snapshot.modded_flags() != &guard.task.expected_flags
            {
                return Err(Error::State(
                    "host feature flag inventory drifted mid-epoch",
                ));
            }
            verify_host_enforcement(&guard.task.host, &guard.task.lifetime, &current_snapshot)?;

            let ack_body = guard.task.inner.receive(body)?;
            validate_ack(&ack_body)?;
            let ack_channel = Id::parse(ACK_CHANNEL)?;
            guard.task.host.apply_verified_flags(
                guard.task.epoch,
                &guard.task.lifetime,
                &guard.task.expected_flags,
            )?;
            guard.task.state = State::Checked;
            Ok(HostFlagOutcome {
                epoch: guard.task.epoch,
                lifetime: guard.task.lifetime.clone(),
                ack_channel,
                ack_body,
                verified_flags: guard.task.expected_flags.clone(),
            })
        })();
        match result {
            Ok(outcome) => {
                guard.disarmed = true;
                Ok(outcome)
            }
            Err(err) => {
                guard.disarmed = true;
                guard.task.poison_internal(Some(err.clone()));
                Err(err)
            }
        }
    }

    /// Notify the task that transporting `neoforge:feature_flags_ack` failed.
    /// Terminally poisons the task and revokes epoch-local host state.
    pub fn on_ack_send_failed(&mut self) {
        self.poison_internal(Some(Error::State("feature flag ack transport failed")));
    }

    /// Terminally close this task and revoke epoch-local host state at most once.
    /// Safe to call repeatedly and after failure; reconnect requires a fresh task.
    pub fn close(&mut self) {
        self.inner.close();
        self.expected_flags.clear();
        self.enabled_observations.clear();
        self.state = State::Closed;
        self.clear_epoch_once();
    }

    fn poison_internal(&mut self, error: Option<Error>) {
        self.inner.fail();
        self.expected_flags.clear();
        self.enabled_observations.clear();
        if self.failure.is_none() {
            self.failure = error;
        }
        if self.state != State::Closed {
            self.state = State::Failed;
        }
        self.clear_epoch_once();
    }

    fn clear_epoch_once(&mut self) {
        if !self.epoch_cleared {
            self.epoch_cleared = true;
            self.host.clear_flag_epoch(self.epoch);
        }
    }
}

fn verify_host_enforcement<H: HostFeatureFlagHost>(
    host: &H,
    lifetime: &ImplementationLifetime,
    snapshot: &HostFlagSnapshot,
) -> Result<()> {
    match snapshot.policy() {
        HostFlagPolicy::RestrictedEmptyOnly => {
            if !snapshot.modded_flags().is_empty() {
                return Err(Error::Invalid(
                    "restricted empty policy cannot contain modded flags",
                ));
            }
            host.enforce_empty_restriction(lifetime)
        }
        HostFlagPolicy::ImplementedSet => {
            if snapshot.modded_flags().is_empty() {
                return Err(Error::Invalid(
                    "implemented flag policy requires at least one modded flag",
                ));
            }
            for flag in snapshot.modded_flags() {
                host.enforce_modded_flag(lifetime, flag)?;
            }
            Ok(())
        }
    }
}

/// Concrete host-owned feature-flag profile implementing [`HostFeatureFlagHost`].
///
/// Explicitly separates `Unavailable` (no offer permitted),
/// `RestrictedEmptyOnly` (enforced zero modded flags), and `ImplementedSet`
/// (audited non-empty modded flags), all bound to an [`ImplementationLifetime`].
#[derive(Debug, Clone)]
pub struct HostFlagProfile {
    lifetime: ImplementationLifetime,
    inventory: HostFlagInventoryState,
    enforcement_active: bool,
    verified_epoch: Option<(u64, BTreeSet<Id>)>,
    clear_count: usize,
}
impl HostFlagProfile {
    /// Construct an explicitly unavailable profile (never creates an offer).
    pub fn unavailable(
        lifetime: ImplementationLifetime,
        reason: InventoryUnavailableReason,
    ) -> Self {
        Self {
            lifetime,
            inventory: HostFlagInventoryState::Unavailable(reason),
            enforcement_active: false,
            verified_epoch: None,
            clear_count: 0,
        }
    }

    /// Construct a host-enforced empty-only restricted profile bound to `lifetime`.
    /// Actively refuses any modded feature flag enforcement or enablement.
    pub fn restricted_empty(lifetime: ImplementationLifetime) -> Self {
        let snapshot = HostFlagSnapshot::restricted_empty(lifetime.clone());
        Self {
            lifetime,
            inventory: HostFlagInventoryState::Known(snapshot),
            enforcement_active: true,
            verified_epoch: None,
            clear_count: 0,
        }
    }

    /// Construct a host-enforced profile for a concrete, audited set of modded
    /// feature flags bound to `lifetime`.
    pub fn audited_modded(
        lifetime: ImplementationLifetime,
        entries: Vec<ImplementedFlagEntry>,
    ) -> Result<Self> {
        let snapshot = HostFlagSnapshot::implemented(lifetime.clone(), entries)?;
        Ok(Self {
            lifetime,
            inventory: HostFlagInventoryState::Known(snapshot),
            enforcement_active: true,
            verified_epoch: None,
            clear_count: 0,
        })
    }

    /// Rotate the host to a new implementation lifetime (e.g., profile reload),
    /// invalidating any prior lifetime-bound snapshots/tasks and clearing any
    /// epoch-local verified state. Transitions inventory to `Unavailable(LifetimeExpired)`
    /// until explicitly re-established for the new lifetime.
    pub fn invalidate_lifetime(&mut self, next_lifetime: ImplementationLifetime) {
        self.lifetime = next_lifetime;
        self.inventory =
            HostFlagInventoryState::Unavailable(InventoryUnavailableReason::LifetimeExpired);
        self.enforcement_active = false;
        self.verified_epoch = None;
    }

    /// Disable active host enforcement (fail-closed guard).
    pub fn revoke_enforcement(&mut self) {
        self.enforcement_active = false;
    }

    pub fn active_verified_epoch(&self) -> Option<(u64, &BTreeSet<Id>)> {
        self.verified_epoch
            .as_ref()
            .map(|(epoch, flags)| (*epoch, flags))
    }

    pub fn clear_count(&self) -> usize {
        self.clear_count
    }
}
impl HostFeatureFlagHost for HostFlagProfile {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        Ok(self.lifetime.clone())
    }
    fn flag_inventory(&self) -> HostFlagInventoryState {
        self.inventory.clone()
    }
    fn enforce_empty_restriction(&self, lifetime: &ImplementationLifetime) -> Result<()> {
        if &self.lifetime != lifetime {
            return Err(Error::State("host implementation lifetime mismatch"));
        }
        if !self.enforcement_active {
            return Err(Error::State(
                "host empty-only flag restriction not enforced",
            ));
        }
        match &self.inventory {
            HostFlagInventoryState::Known(snapshot)
                if snapshot.policy() == HostFlagPolicy::RestrictedEmptyOnly
                    && snapshot.modded_flags().is_empty()
                    && snapshot.lifetime() == lifetime =>
            {
                Ok(())
            }
            _ => Err(Error::State("host is not in restricted empty-only mode")),
        }
    }
    fn enforce_modded_flag(&self, lifetime: &ImplementationLifetime, flag: &Id) -> Result<()> {
        if &self.lifetime != lifetime {
            return Err(Error::State("host implementation lifetime mismatch"));
        }
        if !self.enforcement_active {
            return Err(Error::State(
                "host modded feature flag enforcement inactive",
            ));
        }
        if is_vanilla_flag(flag) {
            return Err(Error::Invalid(
                "vanilla namespace flag is not a modded feature flag",
            ));
        }
        match &self.inventory {
            HostFlagInventoryState::Known(snapshot)
                if snapshot.policy() == HostFlagPolicy::ImplementedSet
                    && snapshot.lifetime() == lifetime
                    && snapshot.entries().contains_key(flag) =>
            {
                Ok(())
            }
            HostFlagInventoryState::Known(snapshot)
                if snapshot.policy() == HostFlagPolicy::RestrictedEmptyOnly =>
            {
                Err(Error::Invalid(
                    "modded feature flag refused by restricted empty-only profile",
                ))
            }
            _ => Err(Error::Invalid(
                "modded feature flag not implemented by host",
            )),
        }
    }
    fn apply_verified_flags(
        &mut self,
        epoch: u64,
        lifetime: &ImplementationLifetime,
        verified: &BTreeSet<Id>,
    ) -> Result<()> {
        if &self.lifetime != lifetime {
            return Err(Error::State("host implementation lifetime mismatch"));
        }
        if !self.enforcement_active {
            return Err(Error::State("host feature flag enforcement inactive"));
        }
        match &self.inventory {
            HostFlagInventoryState::Known(snapshot)
                if snapshot.lifetime() == lifetime && snapshot.modded_flags() == verified =>
            {
                self.verified_epoch = Some((epoch, verified.clone()));
                Ok(())
            }
            _ => Err(Error::State("verified flags do not match host inventory")),
        }
    }
    fn clear_flag_epoch(&mut self, epoch: u64) {
        self.clear_count = self.clear_count.saturating_add(1);
        if self
            .verified_epoch
            .as_ref()
            .is_some_and(|(active_epoch, _)| *active_epoch == epoch)
        {
            self.verified_epoch = None;
        }
    }
}

/// Test-profile ONLY (`test-profile` Cargo feature, off by default): the stock
/// NeoForge 21.1.248 modded feature-flag inventory, derived by
/// `provenance/derive_stock_configuration.py` (record in
/// `provenance/stock-configuration-21.1.248.json`). `FeatureFlagLoader` creates
/// modded flags only from a mod's `featureFlags` config element. The two mods
/// of a stock server declare none: NeoForge's shipped `neoforge.mods.toml` and
/// FML 4.0.43's in-memory `minecraft` mod config have no such key. The stock
/// set is therefore empty because the sources say so, not as a default.
#[cfg(feature = "test-profile")]
pub mod test_profile {
    use crate::codec::Id;
    use std::collections::BTreeSet;

    /// SHA-256 of `neoforge-21.1.248-universal.jar` (matches the publisher's `.sha256`).
    pub const UNIVERSAL_SHA256: &str =
        "90a56f70425711b4e1a4b94ff0c2904ae9f6d74ca6478b3b2152ac794a07b8e5";
    /// SHA-256 of FML `loader-4.0.43.jar`, the build pinned by userdev's config.json.
    pub const FML_LOADER_SHA256: &str =
        "ba406038d0ce8242391bb23b9974648748d217b67332c0db620fcabf50edbc37";

    /// Every modded flag a stock 21.1.248 server registers: none.
    pub fn stock_modded_flags() -> BTreeSet<Id> {
        BTreeSet::new()
    }
}
