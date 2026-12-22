//! Early, transport-independent NeoForge query/setup endpoint. No production
//! finish path exists until host task execution and semantic content integration
//! are implemented (only the `test-profile` feature compiles a test finish). This does not replace the legacy common-only Session API.
use crate::{
    check_baseline,
    codec::{self, CommonRegister, CommonVersion, Id, Phase},
    extensible_enums::{self, EnumEntry, ExtensibleEnumTask},
    feature_flags::{self, FeatureFlagTask},
    modded::{self, Flow, ModdedQuery, ModdedSetup, QueryComponent},
    negotiation::{Direction, Negotiation, Offer, Registration, Selection, State},
    session::Outbound,
    setup_failure::{DiagnosticContext, SetupFailure},
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_LOADER_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

const MAX_EPOCH_MESSAGES: usize = 8_192;
const MAX_EPOCH_BODY_BYTES: usize = 4 * 1_048_576;

pub struct Loader {
    instance_id: u64,
    verified_production_play: bool,
    negotiation: Negotiation,
    offers: Vec<Offer>,
    failed: bool,
    setup_failure: Option<SetupFailure>,
    feature_flags: Option<FeatureFlagTask>,
    extensible_enums: Option<ExtensibleEnumTask>,
    common_version: bool,
    common_registered: bool,
    peer_common: BTreeSet<Id>,
    peer_dinnerbone: BTreeSet<Id>,
    messages: usize,
    bytes: usize,
    /// Set only by `new_test_profile_stock_configuration`. The field and the
    /// finish that reads it do not exist without the `test-profile` feature.
    #[cfg(feature = "test-profile")]
    test_profile_finish: bool,
}
impl Loader {
    pub fn new(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        registrations: Vec<Registration>,
    ) -> Result<Self> {
        check_baseline(minecraft, protocol, loader)?;
        Ok(Self {
            instance_id: NEXT_LOADER_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            verified_production_play: false,
            negotiation: Negotiation::new(registrations)?,
            offers: Vec::new(),
            failed: false,
            setup_failure: None,
            feature_flags: None,
            extensible_enums: None,
            common_version: false,
            common_registered: false,
            peer_common: BTreeSet::new(),
            peer_dinnerbone: BTreeSet::new(),
            messages: 0,
            bytes: 0,
            #[cfg(feature = "test-profile")]
            test_profile_finish: false,
        })
    }
    /// Explicit host-attested complete inventory of ACTUALLY implemented modded
    /// flags, not names learned from the server. An empty inventory is not a
    /// default or inference. Existing `new` stays unchanged and advertises none.
    /// No Horizon host inventory or flag-controlled game semantics are supplied.
    pub fn new_with_feature_flags(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        mut registrations: Vec<Registration>,
        local_modded_flags: BTreeSet<Id>,
    ) -> Result<Self> {
        let task = FeatureFlagTask::new(local_modded_flags)?;
        registrations.extend(feature_flags::registrations()?);
        let mut endpoint = Self::new(minecraft, protocol, loader, registrations)?;
        endpoint.feature_flags = Some(task);
        Ok(endpoint)
    }
    /// Explicit host-attested complete inventory of networked extensible enums.
    /// An empty map is an assertion that the host has none, not a default and
    /// not "unknown". The default constructor advertises neither channel.
    /// This does not also opt into feature flags, and it does not extend enums.
    pub fn new_with_extensible_enums(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        mut registrations: Vec<Registration>,
        local_enums: BTreeMap<String, EnumEntry>,
    ) -> Result<Self> {
        let task = ExtensibleEnumTask::new(local_enums)?;
        registrations.extend(extensible_enums::registrations()?);
        let mut endpoint = Self::new(minecraft, protocol, loader, registrations)?;
        endpoint.extensible_enums = Some(task);
        Ok(endpoint)
    }
    /// Test profile ONLY (`test-profile` Cargo feature, off by default).
    /// Installs the stock NeoForge 21.1.248 networked-enum inventory derived
    /// from the pinned sources and answers `neoforge:extensible_enum_data`
    /// from it alone. Production `new` keeps refusing that channel, and
    /// configuration finish stays refused here too.
    #[cfg(feature = "test-profile")]
    pub fn new_test_profile_stock_enums(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        registrations: Vec<Registration>,
    ) -> Result<Self> {
        Self::new_with_extensible_enums(
            minecraft,
            protocol,
            loader,
            registrations,
            extensible_enums::test_profile::stock_inventory(),
        )
    }
    /// Test profile ONLY (`test-profile` Cargo feature, off by default): the
    /// stock NeoForge 21.1.248 configuration answers this crate can honestly
    /// give (GOAL.md step 2). Offers exactly the two inventory-backed tasks a
    /// stock server can send: the extensible-enum check (step 1 inventory) and
    /// the feature-flag check (stock modded set, sourced as empty). It does
    /// NOT offer `config_file`, the frozen-registry trio or the data-map pair,
    /// because no host here applies them; a stock server then skips SyncConfig
    /// and SyncRegistries and finishes RegistryDataMapNegotiation itself (no
    /// stock data map is mandatory). See docs/STOCK_CONFIGURATION.md. Finish
    /// stays refused; production `new` is unchanged.
    #[cfg(feature = "test-profile")]
    pub fn new_test_profile_stock_configuration(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        mut registrations: Vec<Registration>,
    ) -> Result<Self> {
        let flags = FeatureFlagTask::new(feature_flags::test_profile::stock_modded_flags())?;
        let enums = ExtensibleEnumTask::new(extensible_enums::test_profile::stock_inventory())?;
        registrations.extend(feature_flags::registrations()?);
        registrations.extend(extensible_enums::registrations()?);
        let mut endpoint = Self::new(minecraft, protocol, loader, registrations)?;
        endpoint.feature_flags = Some(flags);
        endpoint.extensible_enums = Some(enums);
        endpoint.test_profile_finish = true;
        Ok(endpoint)
    }
    /// Test profile ONLY (`test-profile` Cargo feature, off by default; GOAL.md
    /// step 3). Finishes configuration and enters [`State::Play`] for an
    /// endpoint built by [`Loader::new_test_profile_stock_configuration`],
    /// and only once every stock 21.1.248 task that profile can be sent has
    /// completed in this epoch:
    ///
    /// - modded setup selected both inventory pairs (enum data/ack and
    ///   feature-flag data/ack);
    /// - `CheckExtensibleEnums` and `CheckFeatureFlags` were answered from the
    ///   sourced inventories;
    /// - the common tasks are not half done (`c:version` without `c:register`).
    ///
    /// Any other endpoint (production `new`, the step-1 enum-only profile,
    /// caller inventories) and any unmet condition refuses and fails the
    /// epoch. Production [`Loader::finish_configuration`] is unchanged and
    /// still always refuses, on every profile.
    #[cfg(feature = "test-profile")]
    pub fn finish_test_profile_configuration(&mut self) -> Result<()> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        self.failed = true;
        let result = self.test_profile_finish_inner();
        if result.is_ok() {
            self.failed = false;
        } else {
            self.fail_epoch();
        }
        result
    }
    #[cfg(feature = "test-profile")]
    fn test_profile_finish_inner(&mut self) -> Result<()> {
        if !self.test_profile_finish {
            return Err(Error::UnsupportedTask(
                "test-profile finish requires the stock configuration profile".into(),
            ));
        }
        if self.negotiation.state() != State::Configuring {
            return Err(Error::State("test-profile finish before modded setup"));
        }
        let selected = |name: &str| -> Result<bool> {
            Ok(self
                .negotiation
                .accepted()
                .contains(&(Phase::Configuration, Id::parse(name)?)))
        };
        for (data, ack, label) in [
            (
                extensible_enums::DATA_CHANNEL,
                extensible_enums::ACK_CHANNEL,
                "stock enum task channels",
            ),
            (
                feature_flags::DATA_CHANNEL,
                feature_flags::ACK_CHANNEL,
                "stock feature-flag task channels",
            ),
        ] {
            if !selected(data)? || !selected(ack)? {
                return Err(Error::Missing(label.into()));
            }
        }
        if !self
            .extensible_enums
            .as_ref()
            .is_some_and(|task| task.state() == extensible_enums::State::Checked)
        {
            return Err(Error::Missing("CheckExtensibleEnums not completed".into()));
        }
        if !self
            .feature_flags
            .as_ref()
            .is_some_and(|task| task.state() == feature_flags::State::Checked)
        {
            return Err(Error::Missing("CheckFeatureFlags not completed".into()));
        }
        if self.common_version != self.common_registered {
            return Err(Error::Missing("common register task incomplete".into()));
        }
        self.negotiation.finish_test_profile()
    }
    /// Task-local evidence only, never permission to enter play. Terminal
    /// errors/disconnects revoke this observation along with channel grants.
    pub fn feature_flags_checked(&self) -> bool {
        !self.failed
            && self
                .feature_flags
                .as_ref()
                .is_some_and(|task| task.state() == feature_flags::State::Checked)
    }
    /// Task-local evidence only, never permission to enter play. Terminal
    /// errors and disconnects revoke this along with channel grants.
    pub fn extensible_enums_checked(&self) -> bool {
        !self.failed
            && self
                .extensible_enums
                .as_ref()
                .is_some_and(|task| task.state() == extensible_enums::State::Checked)
    }
    pub fn state(&self) -> State {
        if self.failed {
            State::Failed
        } else {
            self.negotiation.state()
        }
    }
    /// Untrusted, lossless NBT diagnostics from a completely decoded terminal
    /// setup failure. Not rendered or semantically validated Components. Retained
    /// after failure for inspection; close/new epoch discards them. Malformed
    /// payloads expose no partial data. This never confers channel authority.
    pub fn setup_failure(&self) -> Option<&SetupFailure> {
        self.setup_failure.as_ref()
    }
    pub fn accepted(&self) -> &BTreeSet<(Phase, Id)> {
        self.negotiation.accepted()
    }
    /// Negotiated `neoforge:split` grant for `phase` in this live epoch.
    /// `Phase::Configuration` is valid only while configuring; `Phase::Play`
    /// is valid after setup through active play. Failures, revocation, and
    /// closing always return `SplitGrant::None`.
    pub fn split_grant(&self, phase: Phase) -> crate::split::SplitGrant {
        if self.failed {
            return crate::split::SplitGrant::None;
        }
        let phase_live = match phase {
            Phase::Configuration => self.negotiation.state() == State::Configuring,
            Phase::Play => matches!(self.negotiation.state(), State::Configuring | State::Play),
        };
        if !phase_live {
            return crate::split::SplitGrant::None;
        }
        let Ok(id) = Id::parse(crate::split::CHANNEL) else {
            return crate::split::SplitGrant::None;
        };
        self.negotiation.accepted_direction(phase, &id).map_or(
            crate::split::SplitGrant::None,
            crate::split::SplitGrant::from_direction,
        )
    }
    pub fn peer_common(&self) -> &BTreeSet<Id> {
        &self.peer_common
    }
    pub fn peer_dinnerbone(&self) -> &BTreeSet<Id> {
        &self.peer_dinnerbone
    }
    pub fn common_version_done(&self) -> bool {
        !self.failed && self.common_version
    }
    pub fn common_register_done(&self) -> bool {
        !self.failed && self.common_registered
    }
    /// Validate an outbound configuration payload against this epoch's
    /// server-selected serverbound/bidirectional authority. Any failure
    /// poisons the epoch and revokes grants.
    pub fn validate_configuration_send(&mut self, channel: &Id, body: &[u8]) -> Result<()> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        struct FailEpochGuard<'a> {
            loader: &'a mut Loader,
            disarmed: bool,
        }
        impl Drop for FailEpochGuard<'_> {
            fn drop(&mut self) {
                if !self.disarmed {
                    self.loader.fail_epoch();
                }
            }
        }
        self.failed = true;
        let mut guard = FailEpochGuard {
            loader: self,
            disarmed: false,
        };
        let result = guard
            .loader
            .negotiation
            .validate_configuration_send(channel, body);
        if result.is_ok() {
            guard.loader.failed = false;
            guard.disarmed = true;
        }
        result
    }
    pub(crate) fn poison(&mut self) {
        self.failed = true;
        self.fail_epoch();
    }
    /// Charge one adapter-routed configuration payload against the same epoch
    /// message and byte limits enforced by [`Loader::receive`]. Fails closed
    /// and poisons the epoch on any violation.
    pub(crate) fn admit_adapter_configuration_traffic(&mut self, body_len: usize) -> Result<()> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        self.failed = true;
        let result = (|| {
            if self.negotiation.state() != State::Configuring {
                return Err(Error::State(
                    "adapter configuration outside Configuring state",
                ));
            }
            if body_len > codec::MAX_BODY {
                return Err(Error::Limit("body"));
            }
            self.messages = self
                .messages
                .checked_add(1)
                .filter(|n| *n <= MAX_EPOCH_MESSAGES)
                .ok_or(Error::Limit("epoch messages"))?;
            self.bytes = self
                .bytes
                .checked_add(body_len)
                .filter(|n| *n <= MAX_EPOCH_BODY_BYTES)
                .ok_or(Error::Limit("epoch bytes"))?;
            Ok(())
        })();
        if result.is_ok() {
            self.failed = false;
        } else {
            self.fail_epoch();
        }
        result
    }
    /// Whole payload body only. Every error is terminal. Outputs are a validated
    /// bounded batch; the host must disconnect if any queued send subsequently fails.
    pub fn receive(&mut self, channel: &str, bytes: &[u8]) -> Result<Vec<Outbound>> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        // Set before any adapter callback; a caught unwinding panic cannot retry.
        self.failed = true;
        let result = self.receive_inner(channel, bytes);
        if result.is_ok() {
            self.failed = false;
        } else {
            self.fail_epoch();
        }
        result
    }
    fn fail_epoch(&mut self) {
        self.negotiation.fail();
        if let Some(task) = &mut self.feature_flags {
            task.fail();
        }
        if let Some(task) = &mut self.extensible_enums {
            task.fail();
        }
        self.offers.clear();
        self.peer_common.clear();
        self.peer_dinnerbone.clear();
    }
    fn receive_inner(&mut self, channel: &str, bytes: &[u8]) -> Result<Vec<Outbound>> {
        if self.negotiation.state() == State::Play {
            // Only the test-profile finish reaches Play. This loader carries
            // no play channels, so nothing after finish is routed here.
            return Err(Error::State("configuration already finished"));
        }
        if bytes.len() > codec::MAX_BODY {
            return Err(Error::Limit("body"));
        }
        self.messages = self
            .messages
            .checked_add(1)
            .filter(|n| *n <= MAX_EPOCH_MESSAGES)
            .ok_or(Error::Limit("epoch messages"))?;
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .filter(|n| *n <= MAX_EPOCH_BODY_BYTES)
            .ok_or(Error::Limit("epoch bytes"))?;
        let channel = Id::parse(channel)?;
        match channel.as_str() {
            modded::QUERY_CHANNEL => {
                let query = ModdedQuery::decode(bytes)?;
                // All exact-baseline server queries are empty. Refuse other
                // shapes instead of accidentally treating them as server offers.
                if !query.phases.is_empty() {
                    return Err(Error::Invalid("nonempty baseline server query"));
                }
                self.offers = self.negotiation.on_query()?;
                let mut phases = BTreeMap::new();
                for offer in &self.offers {
                    let flow = match offer.direction {
                        Direction::Clientbound => Some(Flow::Clientbound),
                        Direction::Serverbound => Some(Flow::Serverbound),
                        Direction::Bidirectional => None,
                    };
                    phases
                        .entry(offer.phase.into())
                        .or_insert_with(BTreeMap::new)
                        .insert(
                            offer.id.clone(),
                            QueryComponent {
                                id: offer.id.clone(),
                                version: offer.version.clone(),
                                flow,
                                optional: offer.optional,
                            },
                        );
                }
                reply(channel, ModdedQuery { phases }.encode()?)
            }
            modded::SETUP_CHANNEL => {
                let setup = ModdedSetup::decode(bytes)?;
                let mut selected = Vec::new();
                for (phase, channels) in setup.phases {
                    let phase = Phase::try_from(phase)?;
                    for (key, ch) in channels {
                        selected.push(Selection {
                            phase,
                            key,
                            id: ch.id,
                            version: ch.chosen_version,
                        });
                    }
                }
                self.negotiation.on_setup(selected)?;
                // Optional absent task is allowed, but an active task requires
                // both incoming data and outgoing acknowledgment authority.
                if self.feature_flags.is_some() {
                    self.require_optional_pair(
                        feature_flags::DATA_CHANNEL,
                        feature_flags::ACK_CHANNEL,
                        "feature flag data/ack channel pair",
                    )?;
                }
                if self.extensible_enums.is_some() {
                    self.require_optional_pair(
                        extensible_enums::DATA_CHANNEL,
                        extensible_enums::ACK_CHANNEL,
                        "extensible enum data/ack channel pair",
                    )?;
                }
                // Declaration does not confer channel authority. Advertise only
                // builtins actually handled here, plus accepted incoming config.
                let mut listening = BTreeSet::new();
                for name in [
                    modded::QUERY_CHANNEL,
                    modded::SETUP_CHANNEL,
                    modded::FAILURE_CHANNEL,
                    "c:version",
                    "c:register",
                    "minecraft:register",
                    "minecraft:unregister",
                ] {
                    listening.insert(Id::parse(name)?);
                }
                for offer in &self.offers {
                    if offer.phase == Phase::Configuration
                        && offer.direction != Direction::Serverbound
                        && self
                            .negotiation
                            .accepted()
                            .contains(&(offer.phase, offer.id.clone()))
                    {
                        listening.insert(offer.id.clone());
                    }
                }
                reply(
                    Id::parse("minecraft:register")?,
                    codec::encode_dinnerbone(&listening)?,
                )
            }
            modded::FAILURE_CHANNEL => {
                let failure = SetupFailure::decode(bytes)?;
                self.setup_failure =
                    Some(failure.with_context(DiagnosticContext::failure(channel)));
                Err(Error::SetupFailed)
            }
            feature_flags::DATA_CHANNEL if self.feature_flags.is_some() => {
                self.negotiation.receive_configuration(&channel, bytes)?;
                let body = self
                    .feature_flags
                    .as_mut()
                    .expect("guarded task")
                    .receive(bytes)?;
                let ack = Id::parse(feature_flags::ACK_CHANNEL)?;
                self.negotiation.validate_configuration_send(&ack, &body)?;
                reply(ack, body)
            }
            extensible_enums::DATA_CHANNEL if self.extensible_enums.is_some() => {
                self.negotiation.receive_configuration(&channel, bytes)?;
                let body = self
                    .extensible_enums
                    .as_mut()
                    .expect("guarded task")
                    .receive(bytes)?;
                let ack = Id::parse(extensible_enums::ACK_CHANNEL)?;
                self.negotiation.validate_configuration_send(&ack, &body)?;
                reply(ack, body)
            }
            "minecraft:register" => {
                let incoming = codec::decode_dinnerbone(bytes)?;
                let mut next = self.peer_dinnerbone.clone();
                next.extend(incoming);
                if next.len() > codec::MAX_CHANNELS {
                    return Err(Error::Limit("peer channels"));
                }
                self.peer_dinnerbone = next;
                Ok(vec![])
            }
            "minecraft:unregister" => {
                for id in codec::decode_dinnerbone(bytes)? {
                    self.peer_dinnerbone.remove(&id);
                    if self.negotiation.state() == State::Configuring
                        && id.as_str() == crate::split::CHANNEL
                    {
                        self.negotiation.revoke(Phase::Configuration, &id);
                    }
                }
                Ok(vec![])
            }
            "c:version" => {
                self.require_configuring()?;
                if self.common_version {
                    return Err(Error::State("repeated common version"));
                }
                if !CommonVersion::decode(bytes)?.versions.contains(&1) {
                    return Err(Error::Invalid("no common networking version 1"));
                }
                self.common_version = true;
                reply(channel, CommonVersion { versions: vec![1] }.encode()?)
            }
            "c:register" => {
                self.require_configuring()?;
                if !self.common_version || self.common_registered {
                    return Err(Error::State("common register ordering"));
                }
                let registration = CommonRegister::decode(bytes)?;
                if registration.version != 1 || registration.phase != Phase::Play {
                    return Err(Error::Invalid("common register v1/play required"));
                }
                let channels = self
                    .offers
                    .iter()
                    .filter(|o| {
                        o.phase == Phase::Play
                            && o.optional
                            && o.direction != Direction::Serverbound
                    })
                    .map(|o| o.id.clone())
                    .collect();
                self.peer_common = registration.channels;
                self.common_registered = true;
                reply(
                    channel,
                    CommonRegister {
                        version: 1,
                        phase: Phase::Play,
                        channels,
                    }
                    .encode()?,
                )
            }
            crate::split::CHANNEL => Err(Error::State(
                "raw neoforge:split payload belongs to the transport owner, not loader dispatch",
            )),
            _ => {
                self.negotiation.receive_configuration(&channel, bytes)?;
                Ok(vec![])
            }
        }
    }
    fn require_optional_pair(&self, data: &str, ack: &str, label: &str) -> Result<()> {
        let selected = |name: &str| -> Result<bool> {
            Ok(self
                .negotiation
                .accepted()
                .contains(&(Phase::Configuration, Id::parse(name)?)))
        };
        if selected(data)? != selected(ack)? {
            Err(Error::Missing(label.into()))
        } else {
            Ok(())
        }
    }
    fn require_configuring(&self) -> Result<()> {
        if self.negotiation.state() == State::Configuring {
            Ok(())
        } else {
            Err(Error::State("common task before modded setup"))
        }
    }
    /// Registry/task barriers and all play-semantic boundaries remain missing.
    /// Neither an empty setup nor successful optional callbacks can bypass this.
    /// Production refusal on every profile, the test profile included; only the
    /// separately compiled `finish_test_profile_configuration` can enter play.
    pub fn finish_configuration(&mut self) -> Result<()> {
        self.failed = true;
        self.fail_epoch();
        Err(Error::UnsupportedTask(
            "configuration completion/play".into(),
        ))
    }
    /// Test profile ONLY (`test-profile` Cargo feature, off by default):
    /// finishes configuration into [`State::Play`] after
    /// `ConfigurationTaskRunner` has already evaluated the full task graph.
    /// Production [`Loader::finish_configuration`] is unchanged and always refuses.
    /// Production transition into [`State::Play`] after
    /// `ConfigurationTaskRunner` has verified all 4 baseline stock host modules
    /// and evaluated the full task graph (`GOAL.md` Step 29). Crate-private so
    /// external callers cannot bypass `ConfigurationTaskRunner`. Bare
    /// [`Loader::finish_configuration`] remains an unconditional refusal.
    pub(crate) fn commit_play_after_verified_task_graph(&mut self) -> Result<()> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        if self.negotiation.state() != State::Configuring {
            return Err(Error::State("finish before modded setup"));
        }
        self.failed = true;
        let result = self.negotiation.commit_play();
        if result.is_ok() {
            self.failed = false;
            self.verified_production_play = true;
        } else {
            self.fail_epoch();
        }
        result
    }
    pub(crate) fn instance_id(&self) -> u64 {
        self.instance_id
    }
    pub(crate) fn is_verified_production_play(&self) -> bool {
        self.verified_production_play
    }
    #[cfg(feature = "test-profile")]
    pub(crate) fn finish_test_profile_after_task_graph(&mut self) -> Result<()> {
        if self.failed {
            return Err(Error::State("loader epoch failed"));
        }
        if self.negotiation.state() != State::Configuring {
            return Err(Error::State("test-profile finish before modded setup"));
        }
        self.failed = true;
        let result = self.negotiation.finish_test_profile();
        if result.is_ok() {
            self.failed = false;
        } else {
            self.fail_epoch();
        }
        result
    }
    pub fn close(&mut self) {
        self.failed = true;
        self.verified_production_play = false;
        self.setup_failure = None;
        if let Some(mut task) = self.feature_flags.take() {
            task.close();
        }
        if let Some(mut task) = self.extensible_enums.take() {
            task.close();
        }
        self.negotiation.close();
        self.offers.clear();
        self.peer_common.clear();
        self.peer_dinnerbone.clear();
    }
}
fn reply(channel: Id, body: Vec<u8>) -> Result<Vec<Outbound>> {
    Ok(vec![Outbound { channel, body }])
}
