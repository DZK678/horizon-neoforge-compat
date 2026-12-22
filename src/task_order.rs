//! Baseline NeoForge 21.1.248 configuration task-graph ordering, deadline
//! enforcement, and reconnect epoch lifecycle (`GOAL.md` step 18, `task-order`).
//!
//! Wires the real [`Loader`] together with the real host-backed task modules
//! (`RegistrySync`, `ConfigFileTask`, `DataMapTask`, `HostExtensibleEnumTask`,
//! `HostFlagTask`) and common tasks (`c:version`, `c:register`) in the exact
//! server execution order pinned in `provenance/stock-configuration-21.1.248.json`:
//!
//! 1. `neoforge:sync_registries` (`SyncRegistries`, gated on all 3 frozen-registry channels)
//! 2. `neoforge:common_version` (`c:version`, builtin)
//! 3. `neoforge:common_register` (`c:register`, builtin; requires `CommonVersion` first)
//! 4. `neoforge:sync_config` (`neoforge:config_file`, no client ack)
//! 5. `neoforge:registry_data_map_negotiation` (`neoforge:known_registry_data_maps` / `_reply`)
//! 6. `neoforge:check_extensible_enums` (`neoforge:extensible_enum_data` / `_ack`)
//! 7. `neoforge:check_feature_flags` (`neoforge:feature_flags` / `_ack`)
//!
//! Local stricter safety policy:
//! - No default or invented host inventories: only explicitly installed
//!   host-backed tasks register channels. Uninstalled tasks never advertise
//!   channels and fail closed if their payloads arrive.
//! - Atomic channel-group setup: multi-channel tasks (`SyncRegistries` trio,
//!   `DataMap` pair, `ExtensibleEnum` pair, `FeatureFlag` pair) must be selected
//!   together or not at all; partial setup fails closed.
//! - Strict monotonic ordering: backward jumps, duplicates, interleaved tasks
//!   during multi-packet `SyncRegistries`, half-completed common tasks
//!   (`c:version` without `c:register`), and skipped negotiated reply tasks
//!   all terminate and poison the epoch without emitting any acknowledgment.
//! - Deterministic deadlines: absolute epoch lifetime and per-step inactivity
//!   timeout are checked on idle polls and every incoming delivery; control
//!   packets (`minecraft:register`/`minecraft:unregister`) never extend
//!   deadlines, and clock rollbacks fail closed.
//! - Atomic teardown & reconnect isolation: any error, panic, timeout, setup
//!   failure, or outbound ack send failure poisons the epoch, closes/revokes
//!   every installed task and the underlying `Loader`, and requires a fresh
//!   monotonic epoch on reconnect.
//! - Production finish refusal stays intact: [`ConfigurationTaskRunner::finish_configuration`]
//!   ALWAYS refuses via [`Loader::finish_configuration`]. Evaluating the task
//!   graph returns task-local evidence only, never permission to enter play.

use crate::{
    check_baseline,
    codec::{Id, Phase},
    config_files::{self, ConfigFileHost, ConfigFileState, ConfigFileTask, ConfigSyncOutcome},
    data_maps::{self, DataMapHost, DataMapKey, DataMapTask, DataMapTaskState},
    extensible_enums::{self, ExtensibleEnumHost, HostExtensibleEnumTask, HostTaskState},
    feature_flags::{
        self, EnabledFeatureSource, HostFeatureFlagHost, HostFlagTask, State as FlagTaskState,
    },
    loader::Loader,
    modded,
    negotiation::{Registration, State as NegotiationState},
    registry_sync::{self, RegistrySync, RegistrySyncHost, SyncState},
    session::Outbound,
    setup_failure::SetupFailure,
    split::SplitGrant,
    Error, Result,
};
use std::collections::BTreeSet;

/// Default absolute configuration epoch lifetime in milliseconds.
pub const DEFAULT_EPOCH_LIFETIME_MS: u64 = 30_000;
/// Default per-step / in-progress task inactivity timeout in milliseconds.
pub const DEFAULT_TASK_TIMEOUT_MS: u64 = 15_000;
/// Hard ceiling on configured epoch lifetime in milliseconds (5 minutes).
pub const MAX_EPOCH_LIFETIME_MS: u64 = 300_000;

const LOADER_TASK_CHANNELS: [&str; 10] = [
    registry_sync::START_CHANNEL,
    registry_sync::SNAPSHOT_CHANNEL,
    registry_sync::COMPLETED_CHANNEL,
    config_files::CHANNEL,
    data_maps::KNOWN_CHANNEL,
    data_maps::REPLY_CHANNEL,
    extensible_enums::DATA_CHANNEL,
    extensible_enums::ACK_CHANNEL,
    feature_flags::DATA_CHANNEL,
    feature_flags::ACK_CHANNEL,
];

/// Loader-owned configuration tasks in the exact pinned NeoForge 21.1.248
/// server execution order (`provenance/stock-configuration-21.1.248.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConfigurationTaskId {
    SyncRegistries,
    CommonVersion,
    CommonRegister,
    SyncConfig,
    RegistryDataMapNegotiation,
    CheckExtensibleEnums,
    CheckFeatureFlags,
}

impl ConfigurationTaskId {
    /// Exact pinned execution order of loader-owned NeoForge 21.1.248
    /// configuration tasks.
    pub const BASELINE_ORDER: [Self; 7] = [
        Self::SyncRegistries,
        Self::CommonVersion,
        Self::CommonRegister,
        Self::SyncConfig,
        Self::RegistryDataMapNegotiation,
        Self::CheckExtensibleEnums,
        Self::CheckFeatureFlags,
    ];

    /// Canonical task identifier matching `provenance/stock-configuration-21.1.248.json`.
    pub fn task_name(self) -> &'static str {
        match self {
            Self::SyncRegistries => "neoforge:sync_registries",
            Self::CommonVersion => "neoforge:common_version",
            Self::CommonRegister => "neoforge:common_register",
            Self::SyncConfig => "neoforge:sync_config",
            Self::RegistryDataMapNegotiation => "neoforge:registry_data_map_negotiation",
            Self::CheckExtensibleEnums => "neoforge:check_extensible_enums",
            Self::CheckFeatureFlags => "neoforge:check_feature_flags",
        }
    }
}

/// Deterministic millisecond deadlines for a single configuration epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskOrderDeadlines {
    /// Absolute lifetime of the entire configuration epoch from `started_ms`.
    /// Never extended by incoming traffic or control messages.
    pub epoch_lifetime_ms: u64,
    /// Maximum inactivity interval waiting for the next expected protocol step
    /// or completion of an active multi-packet task.
    pub task_timeout_ms: u64,
}

impl Default for TaskOrderDeadlines {
    fn default() -> Self {
        Self {
            epoch_lifetime_ms: DEFAULT_EPOCH_LIFETIME_MS,
            task_timeout_ms: DEFAULT_TASK_TIMEOUT_MS,
        }
    }
}

impl TaskOrderDeadlines {
    pub fn validate(&self) -> Result<()> {
        if self.epoch_lifetime_ms == 0 || self.task_timeout_ms == 0 {
            return Err(Error::Invalid("task order deadline must be positive"));
        }
        if self.epoch_lifetime_ms > MAX_EPOCH_LIFETIME_MS {
            return Err(Error::Limit("task order epoch lifetime"));
        }
        if self.task_timeout_ms > self.epoch_lifetime_ms {
            return Err(Error::Invalid(
                "task timeout must not exceed epoch lifetime",
            ));
        }
        Ok(())
    }
}

/// Policy for a single configuration epoch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskGraphPolicy {
    pub deadlines: TaskOrderDeadlines,
    /// Tasks that the caller requires to be negotiated (for channel-gated
    /// tasks) and completed in this epoch. Missing any required task fails
    /// closed on setup or task-graph evaluation without silent acknowledgment.
    pub required_tasks: BTreeSet<ConfigurationTaskId>,
}

/// Lifecycle state of [`ConfigurationTaskRunner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskRunnerState {
    AwaitQuery,
    AwaitSetup,
    Configuring,
    Failed,
    Closed,
}

/// Task-graph completion evidence for an epoch.
///
/// This is **task-local evidence only**, never permission to enter play.
/// Production [`ConfigurationTaskRunner::finish_configuration`] always refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGraphSummary {
    epoch: u64,
    completed_tasks: Vec<ConfigurationTaskId>,
    negotiated_tasks: BTreeSet<ConfigurationTaskId>,
    skipped_optional_tasks: BTreeSet<ConfigurationTaskId>,
    config_applied_files: BTreeSet<String>,
    negotiated_data_maps: BTreeSet<DataMapKey>,
}

impl TaskGraphSummary {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn completed_tasks(&self) -> &[ConfigurationTaskId] {
        &self.completed_tasks
    }
    pub fn negotiated_tasks(&self) -> &BTreeSet<ConfigurationTaskId> {
        &self.negotiated_tasks
    }
    pub fn skipped_optional_tasks(&self) -> &BTreeSet<ConfigurationTaskId> {
        &self.skipped_optional_tasks
    }
    pub fn config_applied_files(&self) -> &BTreeSet<String> {
        &self.config_applied_files
    }
    pub fn negotiated_data_maps(&self) -> &BTreeSet<DataMapKey> {
        &self.negotiated_data_maps
    }
}

// ---------------------------------------------------------------------------
// Object-safe adapters over the real host-backed task modules (Steps 14–17 +
// frozen-registry staging) so callers install any exact subset without
// placeholder hosts.
// ---------------------------------------------------------------------------

trait SyncRegistriesAdapter {
    fn epoch(&self) -> u64;
    fn sync_state(&self) -> SyncState;
    fn start(&mut self, bytes: &[u8]) -> Result<()>;
    fn snapshot(&mut self, bytes: &[u8]) -> Result<()>;
    fn complete(&mut self, bytes: &[u8]) -> Result<Vec<u8>>;
    fn poison_on_close(&mut self);
}

impl<H: RegistrySyncHost> SyncRegistriesAdapter for RegistrySync<H> {
    fn epoch(&self) -> u64 {
        RegistrySync::epoch(self)
    }
    fn sync_state(&self) -> SyncState {
        RegistrySync::state(self)
    }
    fn start(&mut self, bytes: &[u8]) -> Result<()> {
        RegistrySync::start(self, bytes)
    }
    fn snapshot(&mut self, bytes: &[u8]) -> Result<()> {
        RegistrySync::snapshot(self, bytes)
    }
    fn complete(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        let ack = RegistrySync::complete(self, bytes)?;
        Ok(ack.body().to_vec())
    }
    fn poison_on_close(&mut self) {
        // Explicit poison invokes RegistrySyncHost::clear_epoch, drops
        // staged/expected state, and prevents reuse after teardown.
        RegistrySync::poison(self);
    }
}

trait ConfigFilesAdapter {
    fn epoch(&self) -> u64;
    fn config_state(&self) -> ConfigFileState;
    fn staged_count(&self) -> usize;
    fn receive(&mut self, body: &[u8]) -> Result<()>;
    fn commit_for_epoch(&mut self) -> Result<ConfigSyncOutcome>;
    fn close(&mut self);
}

impl<H: ConfigFileHost> ConfigFilesAdapter for ConfigFileTask<H> {
    fn epoch(&self) -> u64 {
        ConfigFileTask::epoch(self)
    }
    fn config_state(&self) -> ConfigFileState {
        ConfigFileTask::state(self)
    }
    fn staged_count(&self) -> usize {
        ConfigFileTask::staged_count(self)
    }
    fn receive(&mut self, body: &[u8]) -> Result<()> {
        ConfigFileTask::receive(self, body)
    }
    fn commit_for_epoch(&mut self) -> Result<ConfigSyncOutcome> {
        ConfigFileTask::commit_for_epoch(self)
    }
    fn close(&mut self) {
        ConfigFileTask::close(self)
    }
}

trait DataMapsAdapter {
    fn epoch(&self) -> u64;
    fn data_map_state(&self) -> DataMapTaskState;
    fn receive_known(&mut self, body: &[u8]) -> Result<(Vec<u8>, BTreeSet<DataMapKey>)>;
    fn close(&mut self);
}

impl<H: DataMapHost> DataMapsAdapter for DataMapTask<H> {
    fn epoch(&self) -> u64 {
        DataMapTask::epoch(self)
    }
    fn data_map_state(&self) -> DataMapTaskState {
        DataMapTask::state(self)
    }
    fn receive_known(&mut self, body: &[u8]) -> Result<(Vec<u8>, BTreeSet<DataMapKey>)> {
        let outcome = DataMapTask::receive_known(self, body)?;
        let negotiated = outcome.negotiated().clone();
        Ok((outcome.into_reply_body(), negotiated))
    }
    fn close(&mut self) {
        DataMapTask::close(self)
    }
}

trait ExtensibleEnumsAdapter {
    fn epoch(&self) -> u64;
    fn enum_state(&self) -> HostTaskState;
    fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>>;
    fn close(&mut self);
}

impl<H: ExtensibleEnumHost> ExtensibleEnumsAdapter for HostExtensibleEnumTask<H> {
    fn epoch(&self) -> u64 {
        HostExtensibleEnumTask::epoch(self)
    }
    fn enum_state(&self) -> HostTaskState {
        HostExtensibleEnumTask::state(self)
    }
    fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>> {
        let outcome = HostExtensibleEnumTask::receive(self, body)?;
        Ok(outcome.ack_body().to_vec())
    }
    fn close(&mut self) {
        HostExtensibleEnumTask::close(self)
    }
}

trait FeatureFlagsAdapter {
    fn epoch(&self) -> u64;
    fn flag_state(&self) -> FlagTaskState;
    fn is_checked(&self) -> bool;
    fn registrations(&self) -> Result<Vec<Registration>>;
    fn observe_enabled_features(
        &mut self,
        source: EnabledFeatureSource,
        flags: &BTreeSet<Id>,
    ) -> Result<()>;
    fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>>;
    fn on_ack_send_failed(&mut self);
    fn close(&mut self);
}

impl<H: HostFeatureFlagHost> FeatureFlagsAdapter for HostFlagTask<H> {
    fn epoch(&self) -> u64 {
        HostFlagTask::epoch(self)
    }
    fn flag_state(&self) -> FlagTaskState {
        HostFlagTask::state(self)
    }
    fn is_checked(&self) -> bool {
        HostFlagTask::is_checked(self)
    }
    fn registrations(&self) -> Result<Vec<Registration>> {
        HostFlagTask::registrations(self)
    }
    fn observe_enabled_features(
        &mut self,
        source: EnabledFeatureSource,
        flags: &BTreeSet<Id>,
    ) -> Result<()> {
        HostFlagTask::observe_enabled_features(self, source, flags)
    }
    fn receive(&mut self, body: &[u8]) -> Result<Vec<u8>> {
        let outcome = HostFlagTask::receive(self, body)?;
        Ok(outcome.ack_body().to_vec())
    }
    fn on_ack_send_failed(&mut self) {
        HostFlagTask::on_ack_send_failed(self)
    }
    fn close(&mut self) {
        HostFlagTask::close(self)
    }
}

/// Explicit per-epoch set of host-backed configuration tasks.
///
/// Defaults to empty (no tasks installed, no task channels offered). Callers
/// opt in explicitly to each task for which they supply a real host.
#[derive(Default)]
pub struct ConfigurationTaskBundle {
    registry_sync: Option<Box<dyn SyncRegistriesAdapter>>,
    config_files: Option<Box<dyn ConfigFilesAdapter>>,
    data_maps: Option<Box<dyn DataMapsAdapter>>,
    extensible_enums: Option<Box<dyn ExtensibleEnumsAdapter>>,
    feature_flags: Option<Box<dyn FeatureFlagsAdapter>>,
    extra_registrations: Vec<Registration>,
}

impl ConfigurationTaskBundle {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_registry_sync<H: RegistrySyncHost + 'static>(
        mut self,
        task: RegistrySync<H>,
    ) -> Self {
        if let Some(mut prev) = self.registry_sync.replace(Box::new(task)) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prev.poison_on_close();
            }));
        }
        self
    }
    pub fn with_config_files<H: ConfigFileHost + 'static>(
        mut self,
        task: ConfigFileTask<H>,
    ) -> Self {
        if let Some(mut prev) = self.config_files.replace(Box::new(task)) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prev.close();
            }));
        }
        self
    }
    pub fn with_data_maps<H: DataMapHost + 'static>(mut self, task: DataMapTask<H>) -> Self {
        if let Some(mut prev) = self.data_maps.replace(Box::new(task)) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prev.close();
            }));
        }
        self
    }
    pub fn with_extensible_enums<H: ExtensibleEnumHost + 'static>(
        mut self,
        task: HostExtensibleEnumTask<H>,
    ) -> Self {
        if let Some(mut prev) = self.extensible_enums.replace(Box::new(task)) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prev.close();
            }));
        }
        self
    }
    pub fn with_feature_flags<H: HostFeatureFlagHost + 'static>(
        mut self,
        task: HostFlagTask<H>,
    ) -> Self {
        if let Some(mut prev) = self.feature_flags.replace(Box::new(task)) {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prev.close();
            }));
        }
        self
    }
    pub fn with_extra_registrations(mut self, registrations: Vec<Registration>) -> Self {
        self.extra_registrations.extend(registrations);
        self
    }

    fn has_task(&self, id: ConfigurationTaskId) -> bool {
        match id {
            ConfigurationTaskId::SyncRegistries => self.registry_sync.is_some(),
            ConfigurationTaskId::CommonVersion | ConfigurationTaskId::CommonRegister => true,
            ConfigurationTaskId::SyncConfig => self.config_files.is_some(),
            ConfigurationTaskId::RegistryDataMapNegotiation => self.data_maps.is_some(),
            ConfigurationTaskId::CheckExtensibleEnums => self.extensible_enums.is_some(),
            ConfigurationTaskId::CheckFeatureFlags => self.feature_flags.is_some(),
        }
    }
}

impl Drop for ConfigurationTaskBundle {
    fn drop(&mut self) {
        // Close any tasks still owned by the bundle (e.g., if runner
        // construction failed before moving them into ConfigurationTaskRunner).
        if let Some(t) = &mut self.registry_sync {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.poison_on_close();
            }));
        }
        if let Some(t) = &mut self.config_files {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.data_maps {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.extensible_enums {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.feature_flags {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
    }
}

/// Epoch-scoped, deadline-enforced NeoForge 21.1.248 configuration task-graph
/// runner owning both [`Loader`] and every installed host-backed task.
///
/// Any error, timeout, clock rollback, panic, or outbound send failure poisons
/// the epoch and revokes every installed task without emitting an ack.
pub struct ConfigurationTaskRunner {
    epoch: u64,
    loader: Loader,
    policy: TaskGraphPolicy,
    registry_sync: Option<Box<dyn SyncRegistriesAdapter>>,
    config_files: Option<Box<dyn ConfigFilesAdapter>>,
    data_maps: Option<Box<dyn DataMapsAdapter>>,
    extensible_enums: Option<Box<dyn ExtensibleEnumsAdapter>>,
    feature_flags: Option<Box<dyn FeatureFlagsAdapter>>,
    negotiated_tasks: BTreeSet<ConfigurationTaskId>,
    completed_tasks: Vec<ConfigurationTaskId>,
    completed_set: BTreeSet<ConfigurationTaskId>,
    current_stage: Option<ConfigurationTaskId>,
    in_progress: Option<ConfigurationTaskId>,
    config_applied_files: BTreeSet<String>,
    config_committed: bool,
    negotiated_data_maps: BTreeSet<DataMapKey>,
    epoch_started_ms: u64,
    step_started_ms: u64,
    last_now_ms: u64,
    state: TaskRunnerState,
    failure: Option<Error>,
    tasks_closed: bool,
}

struct RunnerPoisonGuard<'a> {
    runner: &'a mut ConfigurationTaskRunner,
    disarmed: bool,
}

impl Drop for RunnerPoisonGuard<'_> {
    fn drop(&mut self) {
        if !self.disarmed {
            self.runner.poison_internal(None);
        }
    }
}

impl ConfigurationTaskRunner {
    /// Construct a fresh configuration epoch bound to `epoch` (must be > 0)
    /// and `started_ms`.
    pub fn new(
        epoch: u64,
        minecraft: &str,
        protocol: i32,
        loader_version: &str,
        bundle: ConfigurationTaskBundle,
        policy: TaskGraphPolicy,
        started_ms: u64,
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid("configuration epoch must be non-zero"));
        }
        check_baseline(minecraft, protocol, loader_version)?;
        policy.deadlines.validate()?;

        for required in &policy.required_tasks {
            if !bundle.has_task(*required) {
                return Err(Error::Missing(format!(
                    "required task {} has no installed host",
                    required.task_name()
                )));
            }
        }
        if policy
            .required_tasks
            .contains(&ConfigurationTaskId::CommonVersion)
            != policy
                .required_tasks
                .contains(&ConfigurationTaskId::CommonRegister)
        {
            return Err(Error::Invalid(
                "CommonVersion and CommonRegister must be required together",
            ));
        }

        // Verify every installed host-backed task matches this epoch and is in
        // its clean initial state (not pre-poisoned, committed, or closed).
        if let Some(t) = &bundle.registry_sync {
            if t.epoch() != epoch {
                return Err(Error::State("registry sync task epoch mismatch"));
            }
            if t.sync_state() != SyncState::AwaitStart {
                return Err(Error::State("registry sync task not in initial state"));
            }
        }
        if let Some(t) = &bundle.config_files {
            if t.epoch() != epoch {
                return Err(Error::State("config file task epoch mismatch"));
            }
            if t.config_state() != ConfigFileState::Active || t.staged_count() != 0 {
                return Err(Error::State("config file task not in initial state"));
            }
        }
        if let Some(t) = &bundle.data_maps {
            if t.epoch() != epoch {
                return Err(Error::State("data map task epoch mismatch"));
            }
            if t.data_map_state() != DataMapTaskState::AwaitKnown {
                return Err(Error::State("data map task not in initial state"));
            }
        }
        if let Some(t) = &bundle.extensible_enums {
            if t.epoch() != epoch {
                return Err(Error::State("extensible enum task epoch mismatch"));
            }
            if t.enum_state() != HostTaskState::AwaitData {
                return Err(Error::State("extensible enum task not in initial state"));
            }
        }
        if let Some(t) = &bundle.feature_flags {
            if t.epoch() != epoch {
                return Err(Error::State("feature flag task epoch mismatch"));
            }
            if t.flag_state() != FlagTaskState::AwaitData {
                return Err(Error::State("feature flag task not in initial state"));
            }
        }

        // Reject loader-owned configuration task channels in extra_registrations
        // so uninstalled tasks can never advertise their channels.
        for reg in &bundle.extra_registrations {
            if LOADER_TASK_CHANNELS.contains(&reg.id.as_str()) {
                return Err(Error::Invalid(
                    "loader-owned configuration task channel must be installed via task bundle",
                ));
            }
        }

        // Derive exact channel registrations strictly from installed tasks.
        let mut bundle = bundle;
        let mut registrations = std::mem::take(&mut bundle.extra_registrations);
        if bundle.registry_sync.is_some() {
            registrations.extend(registry_sync::registrations()?);
        }
        if bundle.config_files.is_some() {
            registrations.push(config_files::registration()?);
        }
        if bundle.data_maps.is_some() {
            registrations.extend(data_maps::configuration_registrations()?);
        }
        if bundle.extensible_enums.is_some() {
            registrations.extend(extensible_enums::registrations()?);
        }
        if let Some(flags) = &bundle.feature_flags {
            registrations.extend(flags.registrations()?);
        }

        let loader = Loader::new(minecraft, protocol, loader_version, registrations)?;

        Ok(Self {
            epoch,
            loader,
            policy,
            registry_sync: bundle.registry_sync.take(),
            config_files: bundle.config_files.take(),
            data_maps: bundle.data_maps.take(),
            extensible_enums: bundle.extensible_enums.take(),
            feature_flags: bundle.feature_flags.take(),
            negotiated_tasks: BTreeSet::new(),
            completed_tasks: Vec::new(),
            completed_set: BTreeSet::new(),
            current_stage: None,
            in_progress: None,
            config_applied_files: BTreeSet::new(),
            config_committed: false,
            negotiated_data_maps: BTreeSet::new(),
            epoch_started_ms: started_ms,
            step_started_ms: started_ms,
            last_now_ms: started_ms,
            state: TaskRunnerState::AwaitQuery,
            failure: None,
            tasks_closed: false,
        })
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn state(&self) -> TaskRunnerState {
        self.state
    }
    /// First returned processing error; `None` if poisoned by an unwinding panic.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    /// Decoded terminal `neoforge:modded_network_setup_failed` diagnostics,
    /// retained after failure until [`Self::close`].
    pub fn setup_failure(&self) -> Option<&SetupFailure> {
        self.loader.setup_failure()
    }
    pub fn loader(&self) -> &Loader {
        &self.loader
    }
    pub fn completed_tasks(&self) -> &[ConfigurationTaskId] {
        &self.completed_tasks
    }
    pub fn negotiated_tasks(&self) -> &BTreeSet<ConfigurationTaskId> {
        &self.negotiated_tasks
    }
    pub fn split_grant(&self, phase: Phase) -> SplitGrant {
        if matches!(
            self.state,
            TaskRunnerState::Failed | TaskRunnerState::Closed
        ) {
            return SplitGrant::None;
        }
        self.loader.split_grant(phase)
    }

    /// Poll absolute epoch lifetime and per-step inactivity timeout without
    /// needing an incoming packet. Fails closed on timeout or clock rollback.
    pub fn poll_deadlines(&mut self, now_ms: u64) -> Result<()> {
        self.run_guarded(|this| this.check_deadlines(now_ms))
    }

    /// Forward observed vanilla/world enabled features (`UpdateEnabledFeatures`)
    /// to the installed `HostFlagTask` without modifying the implemented modded
    /// feature-flag inventory.
    pub fn observe_enabled_features(
        &mut self,
        source: EnabledFeatureSource,
        flags: &BTreeSet<Id>,
        now_ms: u64,
    ) -> Result<()> {
        self.run_guarded(|this| {
            this.check_deadlines(now_ms)?;
            if let Some(task) = &mut this.feature_flags {
                task.observe_enabled_features(source, flags)?;
            }
            Ok(())
        })
    }

    /// Process one complete incoming configuration custom-payload body at
    /// monotonic timestamp `now_ms`.
    ///
    /// Every error poisons the epoch, closes/revokes all installed tasks, and
    /// emits zero outbound messages (never a silent acknowledgment).
    pub fn receive(&mut self, channel: &str, bytes: &[u8], now_ms: u64) -> Result<Vec<Outbound>> {
        self.run_guarded(|this| {
            this.check_deadlines(now_ms)?;
            let id = Id::parse(channel)?;
            match id.as_str() {
                modded::QUERY_CHANNEL => {
                    if this.state != TaskRunnerState::AwaitQuery {
                        return Err(Error::State("duplicate or out-of-order modded query"));
                    }
                    let out = this.loader.receive(channel, bytes)?;
                    this.state = TaskRunnerState::AwaitSetup;
                    this.step_started_ms = now_ms;
                    Ok(out)
                }
                modded::SETUP_CHANNEL => {
                    if this.state != TaskRunnerState::AwaitSetup {
                        return Err(Error::State("duplicate or out-of-order modded setup"));
                    }
                    let out = this.loader.receive(channel, bytes)?;
                    this.finalize_setup_task_groups()?;
                    this.state = TaskRunnerState::Configuring;
                    this.step_started_ms = now_ms;
                    Ok(out)
                }
                modded::FAILURE_CHANNEL => {
                    // Delegates to Loader to decode and retain SetupFailure,
                    // then returns Err(Error::SetupFailed) which poisons and
                    // revokes all tasks.
                    this.loader.receive(channel, bytes)
                }
                "minecraft:register" | "minecraft:unregister" => {
                    // Control channels do NOT advance the task stage and do NOT
                    // reset epoch lifetime or per-task inactivity timeouts.
                    this.loader.receive(channel, bytes)
                }
                registry_sync::START_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_sync_registries_start(channel, bytes, now_ms)
                }
                registry_sync::SNAPSHOT_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_sync_registries_snapshot(channel, bytes, now_ms)
                }
                registry_sync::COMPLETED_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_sync_registries_completed(channel, bytes, now_ms)
                }
                "c:version" => {
                    this.require_configuring()?;
                    this.validate_task_stage(ConfigurationTaskId::CommonVersion)?;
                    let out = this.loader.receive(channel, bytes)?;
                    this.commit_stage_transition(ConfigurationTaskId::CommonVersion)?;
                    this.mark_completed(ConfigurationTaskId::CommonVersion);
                    this.in_progress = Some(ConfigurationTaskId::CommonRegister);
                    this.step_started_ms = now_ms;
                    Ok(out)
                }
                "c:register" => {
                    this.require_configuring()?;
                    if !this
                        .completed_set
                        .contains(&ConfigurationTaskId::CommonVersion)
                    {
                        return Err(Error::State("common register before common version"));
                    }
                    this.validate_task_stage(ConfigurationTaskId::CommonRegister)?;
                    let out = this.loader.receive(channel, bytes)?;
                    this.commit_stage_transition(ConfigurationTaskId::CommonRegister)?;
                    this.in_progress = None;
                    this.mark_completed(ConfigurationTaskId::CommonRegister);
                    this.step_started_ms = now_ms;
                    Ok(out)
                }
                config_files::CHANNEL => {
                    this.require_configuring()?;
                    this.handle_config_file(channel, bytes, now_ms)
                }
                data_maps::KNOWN_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_data_maps(channel, bytes, now_ms)
                }
                extensible_enums::DATA_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_extensible_enums(channel, bytes, now_ms)
                }
                feature_flags::DATA_CHANNEL => {
                    this.require_configuring()?;
                    this.handle_feature_flags(channel, bytes, now_ms)
                }
                _ => {
                    // Custom extra_registrations configuration channels must not
                    // interleave during an active multi-packet or paired task.
                    if let Some(active) = this.in_progress {
                        return Err(Error::State(match active {
                            ConfigurationTaskId::SyncRegistries => {
                                "interleaved task during SyncRegistries"
                            }
                            ConfigurationTaskId::CommonRegister => {
                                "common register task skipped before later task"
                            }
                            _ => "interleaved configuration task",
                        }));
                    }
                    // Raw neoforge:split, unnegotiated channels, and any other
                    // channels delegate to Loader (which fails closed on
                    // unnegotiated or raw split payloads). Valid negotiated
                    // custom configuration traffic advances the per-step
                    // inactivity clock while epoch_lifetime_ms stays absolute.
                    let out = this.loader.receive(channel, bytes)?;
                    this.step_started_ms = now_ms;
                    Ok(out)
                }
            }
        })
    }

    /// Admit one adapter-owned configuration payload through the runner's
    /// active-task ordering, deadline, and `Loader` cumulative traffic limits.
    pub(crate) fn admit_adapter_configuration(
        &mut self,
        body_len: usize,
        now_ms: u64,
    ) -> Result<()> {
        self.run_guarded(|this| {
            this.check_deadlines(now_ms)?;
            this.require_configuring()?;
            if let Some(active) = this.in_progress {
                return Err(Error::State(match active {
                    ConfigurationTaskId::SyncRegistries => "interleaved task during SyncRegistries",
                    ConfigurationTaskId::CommonRegister => {
                        "common register task skipped before later task"
                    }
                    _ => "interleaved configuration task",
                }));
            }
            this.loader.admit_adapter_configuration_traffic(body_len)?;
            this.step_started_ms = now_ms;
            Ok(())
        })
    }

    /// Terminally poison the configuration epoch after an adapter failure.
    pub(crate) fn poison_from_adapter(&mut self) {
        if matches!(
            self.state,
            TaskRunnerState::Closed | TaskRunnerState::Failed
        ) {
            return;
        }
        self.poison_internal(Some(Error::State("adapter configuration failure")));
    }

    /// Explicitly commit staged `SyncConfig` files if `neoforge:config_file`
    /// was negotiated and has not yet committed. Returns `Ok(None)` if
    /// `SyncConfig` was not negotiated.
    pub fn commit_pending_configs(&mut self, now_ms: u64) -> Result<Option<ConfigSyncOutcome>> {
        self.run_guarded(|this| {
            this.check_deadlines(now_ms)?;
            this.require_configuring()?;
            if !this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::SyncConfig)
            {
                return Ok(None);
            }
            if this.config_committed {
                return Err(Error::State("config files already committed for epoch"));
            }
            this.validate_task_stage(ConfigurationTaskId::SyncConfig)?;
            let outcome = this.commit_config_task_inner()?;
            this.step_started_ms = now_ms;
            Ok(Some(outcome))
        })
    }

    /// Evaluate whether the full baseline task graph for this epoch has
    /// completed cleanly without skipped required/negotiated tasks or stale
    /// host lifetimes.
    ///
    /// Commits any pending `SyncConfig` batch atomically. Returns task-local
    /// evidence ONLY — this NEVER enters play or lifts the production finish
    /// refusal.
    pub fn evaluate_task_graph(&mut self, now_ms: u64) -> Result<TaskGraphSummary> {
        self.run_guarded(|this| {
            this.check_deadlines(now_ms)?;
            this.require_configuring()?;

            if let Some(active) = this.in_progress {
                return Err(Error::Missing(format!(
                    "incomplete configuration task {}",
                    active.task_name()
                )));
            }
            if this.loader.common_version_done() != this.loader.common_register_done() {
                return Err(Error::Missing("common register task incomplete".into()));
            }
            // Validate all non-SyncConfig negotiated and required tasks and
            // their live states BEFORE committing staged SyncConfig files so a
            // failing evaluation never publishes configs to the host.
            for task_id in &this.negotiated_tasks {
                if *task_id != ConfigurationTaskId::SyncConfig
                    && !this.completed_set.contains(task_id)
                {
                    return Err(Error::Missing(format!(
                        "negotiated task {} not completed",
                        task_id.task_name()
                    )));
                }
            }
            for required in &this.policy.required_tasks {
                if *required != ConfigurationTaskId::SyncConfig
                    && !this.completed_set.contains(required)
                {
                    return Err(Error::Missing(format!(
                        "required task {} not completed",
                        required.task_name()
                    )));
                }
            }
            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::SyncRegistries)
                && !this
                    .registry_sync
                    .as_ref()
                    .is_some_and(|t| t.sync_state() == SyncState::Committed)
            {
                return Err(Error::State("registry sync no longer committed"));
            }
            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::RegistryDataMapNegotiation)
                && !this
                    .data_maps
                    .as_ref()
                    .is_some_and(|t| t.data_map_state() == DataMapTaskState::Negotiated)
            {
                return Err(Error::State("data maps no longer negotiated"));
            }
            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::CheckExtensibleEnums)
                && !this
                    .extensible_enums
                    .as_ref()
                    .is_some_and(|t| t.enum_state() == HostTaskState::Checked)
            {
                return Err(Error::State("extensible enums no longer checked"));
            }
            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::CheckFeatureFlags)
                && !this.feature_flags.as_ref().is_some_and(|t| t.is_checked())
            {
                return Err(Error::State(
                    "feature flags no longer checked or host lifetime rotated",
                ));
            }

            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::SyncConfig)
                && !this.config_committed
            {
                let outcome = this.commit_config_task_inner()?;
                debug_assert!(outcome.ack_channel().is_none());
            }
            if this
                .policy
                .required_tasks
                .contains(&ConfigurationTaskId::SyncConfig)
                && !this
                    .completed_set
                    .contains(&ConfigurationTaskId::SyncConfig)
            {
                return Err(Error::Missing(format!(
                    "required task {} not completed",
                    ConfigurationTaskId::SyncConfig.task_name()
                )));
            }
            if this
                .negotiated_tasks
                .contains(&ConfigurationTaskId::SyncConfig)
                && !this
                    .config_files
                    .as_ref()
                    .is_some_and(|t| t.config_state() == ConfigFileState::Committed)
            {
                return Err(Error::State("config files no longer committed"));
            }

            let skipped_optional_tasks = ConfigurationTaskId::BASELINE_ORDER
                .into_iter()
                .filter(|id| !this.completed_set.contains(id))
                .collect();

            Ok(TaskGraphSummary {
                epoch: this.epoch,
                completed_tasks: this.completed_tasks.clone(),
                negotiated_tasks: this.negotiated_tasks.clone(),
                skipped_optional_tasks,
                config_applied_files: this.config_applied_files.clone(),
                negotiated_data_maps: this.negotiated_data_maps.clone(),
            })
        })
    }

    /// Record that the transport failed to send an emitted reply/ack.
    /// Terminally poisons the epoch and revokes all host-backed tasks and
    /// channel grants without allowing any further step.
    pub fn on_outbound_send_failed(&mut self) {
        if matches!(
            self.state,
            TaskRunnerState::Closed | TaskRunnerState::Failed
        ) {
            return;
        }
        if let Some(flags) = &mut self.feature_flags {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                flags.on_ack_send_failed();
            }));
        }
        self.poison_internal(Some(Error::State("outbound ack send failed")));
    }

    /// Production configuration finish gate (`GOAL.md` Step 29).
    ///
    /// Transitions the loader into `State::Play` ONLY when:
    /// 1. The runner is still active (not `Closed` or `Failed`);
    /// 2. All 4 baseline stock host modules are installed (`config_files`,
    ///    `data_maps`, `extensible_enums`, `feature_flags`);
    /// 3. [`Self::evaluate_task_graph`] passes (deadlines, task order, atomic
    ///    config commit, data-map negotiation, enum match, feature-flag match,
    ///    and any required tasks); and
    /// 4. `Loader::commit_play_after_verified_task_graph` succeeds.
    ///
    /// Any unmet condition fails closed and poisons/revokes the epoch.
    /// Bare [`Loader::finish_configuration`] remains an unconditional refusal.
    pub fn finish_configuration(&mut self, now_ms: u64) -> Result<()> {
        self.finish_verified_inner(now_ms).map(|_| ())
    }

    /// Production configuration finish gate with plug activation (`GOAL.md`
    /// Step 29): enforces the exact same proven gate as
    /// [`Self::finish_configuration`], then activates `plug` against the
    /// negotiated play channels. Any unmet condition or required plug channel
    /// mismatch fails closed and poisons/revokes the epoch.
    pub fn finish_configuration_and_activate_plug(
        &mut self,
        plug: crate::plug::Plug,
        now_ms: u64,
    ) -> Result<(TaskGraphSummary, crate::plug::ActivePlug)> {
        let summary = self.finish_verified_inner(now_ms)?;
        let active = match plug.activate(&self.loader) {
            Ok(active) => active,
            Err(err) => {
                self.poison_internal(Some(err.clone()));
                return Err(err);
            }
        };
        Ok((summary, active))
    }

    fn finish_verified_inner(&mut self, now_ms: u64) -> Result<TaskGraphSummary> {
        if matches!(
            self.state,
            TaskRunnerState::Closed | TaskRunnerState::Failed
        ) {
            return Err(Error::UnsupportedTask(
                "configuration completion/play".into(),
            ));
        }
        if self.config_files.is_none()
            || self.data_maps.is_none()
            || self.extensible_enums.is_none()
            || self.feature_flags.is_none()
        {
            let err = Error::UnsupportedTask(
                "configuration tasks incomplete: all baseline stock host modules required".into(),
            );
            self.poison_internal(Some(err.clone()));
            return Err(err);
        }
        let summary = self.evaluate_task_graph(now_ms)?;
        if let Err(err) = self.loader.commit_play_after_verified_task_graph() {
            self.poison_internal(Some(err.clone()));
            return Err(err);
        }
        Ok(summary)
    }

    /// Test profile ONLY (`test-profile` Cargo feature, off by default;
    /// `GOAL.md` Step 27): evaluate the full configuration task graph,
    /// transition the loader into [`State::Play`] via the test-profile gate,
    /// and activate `plug` against the negotiated play channels. Production
    /// [`Self::finish_configuration`] is unchanged and always refuses.
    #[cfg(feature = "test-profile")]
    pub fn finish_test_profile_and_activate_plug(
        &mut self,
        plug: crate::plug::Plug,
        now_ms: u64,
    ) -> Result<(TaskGraphSummary, crate::plug::ActivePlug)> {
        let summary = self.evaluate_task_graph(now_ms)?;
        if let Err(err) = self.loader.finish_test_profile_after_task_graph() {
            self.poison_internal(Some(err.clone()));
            return Err(err);
        }
        let active = match plug.activate(&self.loader) {
            Ok(active) => active,
            Err(err) => {
                self.poison_internal(Some(err.clone()));
                return Err(err);
            }
        };
        Ok((summary, active))
    }

    /// Close this epoch on disconnect or reconfiguration, revoking every
    /// installed host-backed task and discarding `Loader` state at most once.
    /// `Closed` is terminal; reconnects must construct a new epoch.
    pub fn close(&mut self) {
        if self.state == TaskRunnerState::Closed {
            return;
        }
        self.state = TaskRunnerState::Closed;
        self.revoke_epoch_evidence();
        self.loader.close();
        self.close_tasks_once();
    }

    // -----------------------------------------------------------------------
    // Internal helpers
    // -----------------------------------------------------------------------

    fn run_guarded<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        match self.state {
            TaskRunnerState::Closed => return Err(Error::State("task runner epoch closed")),
            TaskRunnerState::Failed => {
                return Err(self
                    .failure
                    .clone()
                    .unwrap_or(Error::State("task runner epoch poisoned by panic")));
            }
            TaskRunnerState::AwaitQuery
            | TaskRunnerState::AwaitSetup
            | TaskRunnerState::Configuring => {}
        }
        let mut guard = RunnerPoisonGuard {
            runner: self,
            disarmed: false,
        };
        let result = f(guard.runner);
        match result {
            Ok(value) => {
                guard.disarmed = true;
                Ok(value)
            }
            Err(err) => {
                guard.disarmed = true;
                guard.runner.poison_internal(Some(err.clone()));
                Err(err)
            }
        }
    }

    fn poison_internal(&mut self, err: Option<Error>) {
        if self.state == TaskRunnerState::Closed {
            return;
        }
        if self.failure.is_none() {
            self.failure = err;
        }
        self.state = TaskRunnerState::Failed;
        self.revoke_epoch_evidence();
        self.loader.poison();
        self.close_tasks_once();
    }

    fn revoke_epoch_evidence(&mut self) {
        self.negotiated_tasks.clear();
        self.completed_tasks.clear();
        self.completed_set.clear();
        self.current_stage = None;
        self.in_progress = None;
        self.config_applied_files.clear();
        self.config_committed = false;
        self.negotiated_data_maps.clear();
    }

    fn close_tasks_once(&mut self) {
        if self.tasks_closed {
            return;
        }
        self.tasks_closed = true;
        // Isolate each host cleanup callback so a panicking clear_epoch cannot
        // skip revoking remaining tasks or double-panic abort during unwind.
        if let Some(t) = &mut self.registry_sync {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.poison_on_close();
            }));
        }
        if let Some(t) = &mut self.config_files {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.data_maps {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.extensible_enums {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
        if let Some(t) = &mut self.feature_flags {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                t.close();
            }));
        }
    }

    fn check_deadlines(&mut self, now_ms: u64) -> Result<()> {
        if now_ms < self.last_now_ms {
            return Err(Error::State("task order clock moved backwards"));
        }
        self.last_now_ms = now_ms;
        if now_ms.saturating_sub(self.epoch_started_ms) >= self.policy.deadlines.epoch_lifetime_ms {
            return Err(Error::State("configuration epoch lifetime exceeded"));
        }
        if now_ms.saturating_sub(self.step_started_ms) >= self.policy.deadlines.task_timeout_ms {
            return Err(Error::State("configuration task timeout"));
        }
        Ok(())
    }

    fn require_configuring(&self) -> Result<()> {
        if self.state == TaskRunnerState::Configuring
            && self.loader.state() == NegotiationState::Configuring
        {
            Ok(())
        } else {
            Err(Error::State("configuration task before modded setup"))
        }
    }

    fn is_channel_accepted(&self, name: &str) -> Result<bool> {
        Ok(self
            .loader
            .accepted()
            .contains(&(Phase::Configuration, Id::parse(name)?)))
    }

    fn finalize_setup_task_groups(&mut self) -> Result<()> {
        // SyncRegistries: all 3 channels or none.
        if self.registry_sync.is_some() {
            let s = self.is_channel_accepted(registry_sync::START_CHANNEL)?;
            let f = self.is_channel_accepted(registry_sync::SNAPSHOT_CHANNEL)?;
            let c = self.is_channel_accepted(registry_sync::COMPLETED_CHANNEL)?;
            match (s, f, c) {
                (true, true, true) => {
                    self.negotiated_tasks
                        .insert(ConfigurationTaskId::SyncRegistries);
                }
                (false, false, false) => {}
                _ => return Err(Error::Missing("frozen registry sync channel trio".into())),
            }
        }
        // SyncConfig: single clientbound channel (no ack).
        if self.config_files.is_some() && self.is_channel_accepted(config_files::CHANNEL)? {
            self.negotiated_tasks
                .insert(ConfigurationTaskId::SyncConfig);
        }
        // RegistryDataMapNegotiation: data + reply pair or neither.
        if self.data_maps.is_some() {
            let d = self.is_channel_accepted(data_maps::KNOWN_CHANNEL)?;
            let r = self.is_channel_accepted(data_maps::REPLY_CHANNEL)?;
            if d != r {
                return Err(Error::Missing("data map known/reply channel pair".into()));
            }
            if d {
                self.negotiated_tasks
                    .insert(ConfigurationTaskId::RegistryDataMapNegotiation);
            }
        }
        // CheckExtensibleEnums: data + ack pair or neither.
        if self.extensible_enums.is_some() {
            let d = self.is_channel_accepted(extensible_enums::DATA_CHANNEL)?;
            let a = self.is_channel_accepted(extensible_enums::ACK_CHANNEL)?;
            if d != a {
                return Err(Error::Missing(
                    "extensible enum data/ack channel pair".into(),
                ));
            }
            if d {
                self.negotiated_tasks
                    .insert(ConfigurationTaskId::CheckExtensibleEnums);
            }
        }
        // CheckFeatureFlags: data + ack pair or neither.
        if self.feature_flags.is_some() {
            let d = self.is_channel_accepted(feature_flags::DATA_CHANNEL)?;
            let a = self.is_channel_accepted(feature_flags::ACK_CHANNEL)?;
            if d != a {
                return Err(Error::Missing("feature flag data/ack channel pair".into()));
            }
            if d {
                self.negotiated_tasks
                    .insert(ConfigurationTaskId::CheckFeatureFlags);
            }
        }

        // Any channel-gated task marked required by policy MUST have been
        // negotiated in neoforge:network.
        for required in &self.policy.required_tasks {
            if !matches!(
                required,
                ConfigurationTaskId::CommonVersion | ConfigurationTaskId::CommonRegister
            ) && !self.negotiated_tasks.contains(required)
            {
                return Err(Error::Missing(format!(
                    "required task {} not negotiated by server",
                    required.task_name()
                )));
            }
        }
        Ok(())
    }

    fn validate_task_stage(&self, next: ConfigurationTaskId) -> Result<()> {
        // Duplicate completed task (checked before in_progress so a duplicate
        // c:version while awaiting c:register reports a duplicate error).
        if self.completed_set.contains(&next) {
            return Err(Error::State("duplicate configuration task"));
        }

        // No task may interleave with an active multi-packet SyncRegistries or
        // bypass a pending CommonRegister.
        if let Some(active) = self.in_progress {
            if active != next {
                return Err(Error::State(match active {
                    ConfigurationTaskId::SyncRegistries => "interleaved task during SyncRegistries",
                    ConfigurationTaskId::CommonRegister => {
                        "common register task skipped before later task"
                    }
                    _ => "interleaved configuration task",
                }));
            }
        }

        // Backward out-of-order task.
        if let Some(stage) = self.current_stage {
            if next < stage {
                return Err(Error::State("configuration task out of order"));
            }
        }

        // Check that no earlier negotiated reply-bearing task (or required
        // task) was skipped BEFORE committing any staged SyncConfig files.
        for earlier in ConfigurationTaskId::BASELINE_ORDER {
            if earlier >= next {
                break;
            }
            if earlier == ConfigurationTaskId::SyncConfig {
                continue;
            }
            let must_have_run = self.negotiated_tasks.contains(&earlier)
                || self.policy.required_tasks.contains(&earlier);
            if must_have_run && !self.completed_set.contains(&earlier) {
                return Err(Error::State("earlier configuration task skipped"));
            }
        }

        Ok(())
    }

    fn commit_stage_transition(&mut self, next: ConfigurationTaskId) -> Result<()> {
        // If advancing past SyncConfig and SyncConfig was negotiated and not
        // yet committed, commit staged configs atomically after wire validation
        // (`loader.receive`) of the incoming later-stage frame has succeeded
        // and BEFORE executing the later stage's host handler. This enforces
        // strict stage-4-before-stage-5 semantics (a failing SyncConfig commit
        // never runs later-stage hosts, while any later-stage host error/panic
        // revokes the epoch via `ConfigFileHost::clear_epoch`).
        if next > ConfigurationTaskId::SyncConfig
            && self
                .negotiated_tasks
                .contains(&ConfigurationTaskId::SyncConfig)
            && !self.config_committed
        {
            let outcome = self.commit_config_task_inner()?;
            debug_assert!(outcome.ack_channel().is_none());
        }

        self.current_stage = Some(next);
        Ok(())
    }

    fn mark_completed(&mut self, id: ConfigurationTaskId) {
        if self.completed_set.insert(id) {
            self.completed_tasks.push(id);
        }
    }

    fn commit_config_task_inner(&mut self) -> Result<ConfigSyncOutcome> {
        let task = self
            .config_files
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(config_files::CHANNEL.into()))?;
        let outcome = task.commit_for_epoch()?;
        self.config_applied_files = outcome.applied_files().clone();
        self.config_committed = true;
        self.current_stage = Some(
            self.current_stage
                .map_or(ConfigurationTaskId::SyncConfig, |s| {
                    s.max(ConfigurationTaskId::SyncConfig)
                }),
        );
        self.mark_completed(ConfigurationTaskId::SyncConfig);
        Ok(outcome)
    }

    fn handle_sync_registries_start(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::SyncRegistries)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        if self.in_progress == Some(ConfigurationTaskId::SyncRegistries) {
            return Err(Error::State("duplicate frozen registry sync start"));
        }
        self.validate_task_stage(ConfigurationTaskId::SyncRegistries)?;
        // Validate negotiated clientbound authority & epoch budgets in Loader.
        self.loader.receive(channel, bytes)?;
        self.commit_stage_transition(ConfigurationTaskId::SyncRegistries)?;
        let task = self
            .registry_sync
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        task.start(bytes)?;
        self.in_progress = Some(ConfigurationTaskId::SyncRegistries);
        self.step_started_ms = now_ms;
        Ok(vec![])
    }

    fn handle_sync_registries_snapshot(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::SyncRegistries)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        if self.in_progress != Some(ConfigurationTaskId::SyncRegistries) {
            return Err(Error::State(
                "frozen registry snapshot outside SyncRegistries",
            ));
        }
        self.loader.receive(channel, bytes)?;
        let task = self
            .registry_sync
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        task.snapshot(bytes)?;
        self.step_started_ms = now_ms;
        Ok(vec![])
    }

    fn handle_sync_registries_completed(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::SyncRegistries)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        if self.in_progress != Some(ConfigurationTaskId::SyncRegistries) {
            return Err(Error::State(
                "frozen registry completed outside SyncRegistries",
            ));
        }
        self.loader.receive(channel, bytes)?;
        let task = self
            .registry_sync
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        let ack_body = task.complete(bytes)?;
        let ack_id = Id::parse(registry_sync::COMPLETED_CHANNEL)?;
        self.loader
            .validate_configuration_send(&ack_id, &ack_body)?;
        self.in_progress = None;
        self.mark_completed(ConfigurationTaskId::SyncRegistries);
        self.step_started_ms = now_ms;
        Ok(vec![Outbound {
            channel: ack_id,
            body: ack_body,
        }])
    }

    fn handle_config_file(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::SyncConfig)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        self.validate_task_stage(ConfigurationTaskId::SyncConfig)?;
        self.loader.receive(channel, bytes)?;
        self.commit_stage_transition(ConfigurationTaskId::SyncConfig)?;
        let task = self
            .config_files
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        task.receive(bytes)?;
        self.step_started_ms = now_ms;
        // SyncConfig has NO client acknowledgment channel.
        Ok(vec![])
    }

    fn handle_data_maps(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::RegistryDataMapNegotiation)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        self.validate_task_stage(ConfigurationTaskId::RegistryDataMapNegotiation)?;
        self.loader.receive(channel, bytes)?;
        self.commit_stage_transition(ConfigurationTaskId::RegistryDataMapNegotiation)?;
        let task = self
            .data_maps
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        let (reply_body, negotiated) = task.receive_known(bytes)?;
        let reply_id = Id::parse(data_maps::REPLY_CHANNEL)?;
        self.loader
            .validate_configuration_send(&reply_id, &reply_body)?;
        self.negotiated_data_maps = negotiated;
        self.mark_completed(ConfigurationTaskId::RegistryDataMapNegotiation);
        self.step_started_ms = now_ms;
        Ok(vec![Outbound {
            channel: reply_id,
            body: reply_body,
        }])
    }

    fn handle_extensible_enums(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::CheckExtensibleEnums)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        self.validate_task_stage(ConfigurationTaskId::CheckExtensibleEnums)?;
        self.loader.receive(channel, bytes)?;
        self.commit_stage_transition(ConfigurationTaskId::CheckExtensibleEnums)?;
        let task = self
            .extensible_enums
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        let ack_body = task.receive(bytes)?;
        let ack_id = Id::parse(extensible_enums::ACK_CHANNEL)?;
        self.loader
            .validate_configuration_send(&ack_id, &ack_body)?;
        self.mark_completed(ConfigurationTaskId::CheckExtensibleEnums);
        self.step_started_ms = now_ms;
        Ok(vec![Outbound {
            channel: ack_id,
            body: ack_body,
        }])
    }

    fn handle_feature_flags(
        &mut self,
        channel: &str,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<Vec<Outbound>> {
        if !self
            .negotiated_tasks
            .contains(&ConfigurationTaskId::CheckFeatureFlags)
        {
            return Err(Error::UnsupportedTask(channel.into()));
        }
        self.validate_task_stage(ConfigurationTaskId::CheckFeatureFlags)?;
        self.loader.receive(channel, bytes)?;
        self.commit_stage_transition(ConfigurationTaskId::CheckFeatureFlags)?;
        let task = self
            .feature_flags
            .as_mut()
            .ok_or_else(|| Error::UnsupportedTask(channel.into()))?;
        let ack_body = task.receive(bytes)?;
        let ack_id = Id::parse(feature_flags::ACK_CHANNEL)?;
        self.loader
            .validate_configuration_send(&ack_id, &ack_body)?;
        self.mark_completed(ConfigurationTaskId::CheckFeatureFlags);
        self.step_started_ms = now_ms;
        Ok(vec![Outbound {
            channel: ack_id,
            body: ack_body,
        }])
    }
}

impl Drop for ConfigurationTaskRunner {
    fn drop(&mut self) {
        self.close();
    }
}

/// Monotonic epoch allocator and reconnect/reconfiguration lifecycle manager.
///
/// Guarantees that every reconnect or reconfiguration closes and revokes the
/// previous epoch's [`Loader`] and host-backed tasks before constructing a
/// fresh, strictly monotonic epoch.
pub struct TaskOrderLifecycle {
    next_epoch: u64,
    active: Option<ConfigurationTaskRunner>,
    closed_epochs: u64,
}

impl Default for TaskOrderLifecycle {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskOrderLifecycle {
    pub fn new() -> Self {
        Self {
            next_epoch: 1,
            active: None,
            closed_epochs: 0,
        }
    }

    pub fn active(&self) -> Option<&ConfigurationTaskRunner> {
        self.active.as_ref()
    }

    pub fn active_mut(&mut self) -> Option<&mut ConfigurationTaskRunner> {
        self.active.as_mut()
    }

    pub fn current_epoch(&self) -> Option<u64> {
        self.active.as_ref().map(ConfigurationTaskRunner::epoch)
    }

    pub fn closed_epochs(&self) -> u64 {
        self.closed_epochs
    }

    /// Start a new epoch only when no active epoch is open. Call
    /// [`Self::close_active_epoch`] or [`Self::reconnect`] to tear down an
    /// existing epoch first.
    pub fn begin_epoch<F>(
        &mut self,
        minecraft: &str,
        protocol: i32,
        loader_version: &str,
        build_bundle: F,
        policy: TaskGraphPolicy,
        started_ms: u64,
    ) -> Result<u64>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        if self.active.is_some() {
            return Err(Error::State("previous configuration epoch still active"));
        }
        check_baseline(minecraft, protocol, loader_version)?;
        policy.deadlines.validate()?;
        let epoch = self.next_epoch;
        let next = epoch
            .checked_add(1)
            .ok_or(Error::Limit("configuration epoch counter"))?;
        // Advance before handing `epoch` to `build_bundle` so a failed
        // construction can never reuse an epoch ID already observed by a host.
        self.next_epoch = next;
        let bundle = build_bundle(epoch)?;
        let runner = ConfigurationTaskRunner::new(
            epoch,
            minecraft,
            protocol,
            loader_version,
            bundle,
            policy,
            started_ms,
        )?;
        self.active = Some(runner);
        Ok(epoch)
    }

    /// Close and revoke the active epoch, returning its epoch ID if one was open.
    pub fn close_active_epoch(&mut self) -> Option<u64> {
        let mut runner = self.active.take()?;
        let epoch = runner.epoch();
        runner.close();
        self.closed_epochs = self.closed_epochs.saturating_add(1);
        Some(epoch)
    }

    /// Explicitly tear down any active epoch (revoking its `Loader` and all
    /// host-backed tasks) and start a brand-new monotonic epoch for reconnect
    /// or reconfiguration.
    pub fn reconnect<F>(
        &mut self,
        minecraft: &str,
        protocol: i32,
        loader_version: &str,
        build_bundle: F,
        policy: TaskGraphPolicy,
        started_ms: u64,
    ) -> Result<u64>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        self.close_active_epoch();
        self.begin_epoch(
            minecraft,
            protocol,
            loader_version,
            build_bundle,
            policy,
            started_ms,
        )
    }
}
