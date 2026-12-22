use horizon_neoforge_compat::{
    codec::{CommonRegister, CommonVersion, Id, Phase},
    config_files::{
        self, ConfigFileHost, ConfigFileLimits, ConfigFilePayload, ConfigFileTask,
        ConnectionLocality as ConfigLocality, NeoForgeServerConfig,
        NeoForgeServerConfigCapabilities, NEOFORGE_SERVER_CONFIG,
    },
    data_maps::{
        self, BuiltinDataMapCapabilities, BuiltinDataMapKind, DataMapHost, DataMapKey,
        DataMapSyncLimits, DataMapTask, KnownRegistryDataMapsPayload,
        KnownRegistryDataMapsReplyPayload,
    },
    extensible_enums::{
        self, ConnectionLocality as EnumLocality, EnumEntry, ExtensibleEnumData,
        ExtensibleEnumHost, HostExtensibleEnumTask, NetworkCheck,
    },
    feature_flags::{
        self, EnabledFeatureSource, FeatureFlagData, HostFeatureFlagHost, HostFlagInventoryState,
        HostFlagOffer, HostFlagProfile, HostFlagTask, ImplementationLifetime,
    },
    modded::{
        ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel, FAILURE_CHANNEL,
        QUERY_CHANNEL, SETUP_CHANNEL,
    },
    negotiation::Direction,
    registry::Snapshot,
    registry_sync::{
        self, FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        RegistrySyncHost, SyncLimits,
    },
    split::{self, SplitGrant},
    task_order::{
        ConfigurationTaskBundle, ConfigurationTaskId, ConfigurationTaskRunner, TaskGraphPolicy,
        TaskOrderDeadlines, TaskOrderLifecycle, TaskRunnerState, MAX_EPOCH_LIFETIME_MS,
    },
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid identifier")
}

// ---------------------------------------------------------------------------
// Shared observable host state for verifying commits, rollbacks, and epoch
// teardown across reconnects.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct SharedHostLog {
    registry_commits: Vec<u64>,
    config_commits: Vec<(u64, BTreeSet<String>)>,
    config_clears: Vec<u64>,
    data_map_negotiated: Vec<(u64, BTreeSet<DataMapKey>)>,
    data_map_clears: Vec<u64>,
    enum_commits: Vec<u64>,
    enum_clears: Vec<u64>,
    flag_commits: Vec<(u64, BTreeSet<Id>)>,
    flag_clears: Vec<u64>,
    fail_registry_validate: bool,
    fail_config_commit: bool,
    panic_on_enum_commit: bool,
    panic_on_config_clear: bool,
    panic_on_flag_clear: bool,
    rotate_flag_lifetime: bool,
}

struct TestRegistryHost {
    supported: BTreeSet<Id>,
    log: Rc<RefCell<SharedHostLog>>,
}

impl RegistrySyncHost for TestRegistryHost {
    type Prepared = BTreeMap<Id, Snapshot>;
    fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
        Ok(&self.supported)
    }
    fn validate_content(
        &self,
        _epoch: u64,
        snapshots: &BTreeMap<Id, Snapshot>,
    ) -> Result<Self::Prepared> {
        if self.log.borrow().fail_registry_validate {
            return Err(Error::Handler("synthetic registry validation error".into()));
        }
        Ok(snapshots.clone())
    }
    fn commit_atomically(&mut self, epoch: u64, _prepared: Self::Prepared) -> Result<()> {
        self.log.borrow_mut().registry_commits.push(epoch);
        Ok(())
    }
}

struct TestConfigHost {
    known: BTreeSet<String>,
    caps: NeoForgeServerConfigCapabilities,
    log: Rc<RefCell<SharedHostLog>>,
}

impl ConfigFileHost for TestConfigHost {
    type Prepared = NeoForgeServerConfig;
    fn known_files(&self) -> Result<&BTreeSet<String>> {
        Ok(&self.known)
    }
    fn validate_config(
        &self,
        _epoch: u64,
        file_name: &str,
        contents: &[u8],
    ) -> Result<Self::Prepared> {
        if file_name != NEOFORGE_SERVER_CONFIG {
            return Err(Error::UnsupportedTask(file_name.into()));
        }
        let parsed = NeoForgeServerConfig::parse_toml(contents)?;
        parsed.enforce(self.caps)?;
        Ok(parsed)
    }
    fn commit_atomically(
        &mut self,
        epoch: u64,
        prepared: BTreeMap<String, Self::Prepared>,
    ) -> Result<()> {
        if self.log.borrow().fail_config_commit {
            return Err(Error::Handler("synthetic config commit failure".into()));
        }
        self.log
            .borrow_mut()
            .config_commits
            .push((epoch, prepared.into_keys().collect()));
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        self.log.borrow_mut().config_clears.push(epoch);
        if self.log.borrow().panic_on_config_clear {
            panic!("synthetic config clear_epoch panic");
        }
    }
}

struct TestDataMapHost {
    known: BTreeMap<DataMapKey, bool>,
    caps: BuiltinDataMapCapabilities,
    log: Rc<RefCell<SharedHostLog>>,
}

impl DataMapHost for TestDataMapHost {
    type Prepared = String;
    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>> {
        Ok(&self.known)
    }
    fn record_negotiated(&mut self, epoch: u64, negotiated: &BTreeSet<DataMapKey>) -> Result<()> {
        self.log
            .borrow_mut()
            .data_map_negotiated
            .push((epoch, negotiated.clone()));
        Ok(())
    }
    fn validate_entry(
        &self,
        _epoch: u64,
        _registry_key: &Id,
        _map_id: &Id,
        _entry_key: &Id,
        raw_json: &str,
    ) -> Result<Self::Prepared> {
        let _ = &self.caps;
        Ok(raw_json.to_string())
    }
    fn commit_registry_atomically(
        &mut self,
        _epoch: u64,
        _registry_key: Id,
        _prepared: BTreeMap<Id, BTreeMap<Id, Self::Prepared>>,
    ) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        self.log.borrow_mut().data_map_clears.push(epoch);
    }
}

struct TestEnumHost {
    inventory: BTreeMap<String, EnumEntry>,
    log: Rc<RefCell<SharedHostLog>>,
}

impl ExtensibleEnumHost for TestEnumHost {
    fn local_inventory(&self, _epoch: u64) -> Result<&BTreeMap<String, EnumEntry>> {
        Ok(&self.inventory)
    }
    fn commit_checked_epoch(&mut self, epoch: u64, _remote: &ExtensibleEnumData) -> Result<()> {
        if self.log.borrow().panic_on_enum_commit {
            panic!("synthetic enum host panic");
        }
        self.log.borrow_mut().enum_commits.push(epoch);
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        self.log.borrow_mut().enum_clears.push(epoch);
    }
}

struct TestFlagHost {
    profile: HostFlagProfile,
    rotated_lifetime: ImplementationLifetime,
    log: Rc<RefCell<SharedHostLog>>,
}

impl HostFeatureFlagHost for TestFlagHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        if self.log.borrow().rotate_flag_lifetime {
            Ok(self.rotated_lifetime.clone())
        } else {
            self.profile.implementation_lifetime()
        }
    }
    fn flag_inventory(&self) -> HostFlagInventoryState {
        self.profile.flag_inventory()
    }
    fn enforce_empty_restriction(&self, lifetime: &ImplementationLifetime) -> Result<()> {
        self.profile.enforce_empty_restriction(lifetime)
    }
    fn enforce_modded_flag(&self, lifetime: &ImplementationLifetime, flag: &Id) -> Result<()> {
        self.profile.enforce_modded_flag(lifetime, flag)
    }
    fn apply_verified_flags(
        &mut self,
        epoch: u64,
        lifetime: &ImplementationLifetime,
        flags: &BTreeSet<Id>,
    ) -> Result<()> {
        self.profile.apply_verified_flags(epoch, lifetime, flags)?;
        self.log
            .borrow_mut()
            .flag_commits
            .push((epoch, flags.clone()));
        Ok(())
    }
    fn clear_flag_epoch(&mut self, epoch: u64) {
        self.profile.clear_flag_epoch(epoch);
        self.log.borrow_mut().flag_clears.push(epoch);
        if self.log.borrow().panic_on_flag_clear {
            panic!("synthetic flag clear_flag_epoch panic");
        }
    }
}

fn sample_enum_inventory() -> BTreeMap<String, EnumEntry> {
    let mut map = BTreeMap::new();
    map.insert(
        "net.minecraft.world.item.Rarity".into(),
        EnumEntry {
            network_check: NetworkCheck::Bidirectional,
            data: None,
        },
    );
    map
}

fn sample_data_map_key() -> DataMapKey {
    BuiltinDataMapKind::Compostables.key().expect("valid key")
}

fn build_full_bundle(
    epoch: u64,
    log: &Rc<RefCell<SharedHostLog>>,
    include_split: bool,
) -> Result<ConfigurationTaskBundle> {
    let reg_host = TestRegistryHost {
        supported: BTreeSet::from([id("minecraft:block")]),
        log: Rc::clone(log),
    };
    let registry_sync = RegistrySync::new(epoch, reg_host, SyncLimits::default())?;

    let cfg_host = TestConfigHost {
        known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.into()]),
        caps: NeoForgeServerConfigCapabilities::default(),
        log: Rc::clone(log),
    };
    let config_files = ConfigFileTask::new(
        epoch,
        ConfigLocality::Remote,
        cfg_host,
        ConfigFileLimits::default(),
    )?;

    let caps = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::Compostables);
    let mut known = BTreeMap::new();
    known.insert(sample_data_map_key(), false);
    let dm_host = TestDataMapHost {
        known,
        caps,
        log: Rc::clone(log),
    };
    let data_maps = DataMapTask::new(epoch, dm_host, DataMapSyncLimits::default())?;

    let enum_host = TestEnumHost {
        inventory: sample_enum_inventory(),
        log: Rc::clone(log),
    };
    let extensible_enums = HostExtensibleEnumTask::new(epoch, EnumLocality::Remote, enum_host)?;

    let lifetime = ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "task-order", epoch)?;
    let rotated =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "task-order", epoch + 100)?;
    let profile = HostFlagProfile::restricted_empty(lifetime.clone());
    let flag_host = TestFlagHost {
        profile,
        rotated_lifetime: rotated,
        log: Rc::clone(log),
    };
    let HostFlagOffer::Active(feature_flags) = HostFlagTask::try_open(epoch, flag_host, lifetime)?
    else {
        panic!("expected active host flag task");
    };

    let mut bundle = ConfigurationTaskBundle::new()
        .with_registry_sync(registry_sync)
        .with_config_files(config_files)
        .with_data_maps(data_maps)
        .with_extensible_enums(extensible_enums)
        .with_feature_flags(feature_flags);
    if include_split {
        bundle = bundle.with_extra_registrations(vec![split::registration(
            Phase::Configuration,
            Direction::Bidirectional,
        )]);
    }
    Ok(bundle)
}

fn empty_query_bytes() -> Vec<u8> {
    ModdedQuery {
        phases: BTreeMap::new(),
    }
    .encode()
    .unwrap()
}

/// Build a server `neoforge:network` setup selecting every channel offered by
/// the client in its `neoforge:register` reply (optionally excluding `drop`).
fn setup_from_query_reply(query_reply: &[u8], drop_channels: &[&str]) -> Vec<u8> {
    let decoded = ModdedQuery::decode(query_reply).unwrap();
    let drop_set: BTreeSet<&str> = drop_channels.iter().copied().collect();
    let mut phases: BTreeMap<ConnectionProtocol, BTreeMap<Id, NetworkChannel>> = BTreeMap::new();
    for (proto, components) in decoded.phases {
        let mut selected = BTreeMap::new();
        for (channel_id, comp) in components {
            if drop_set.contains(channel_id.as_str()) {
                continue;
            }
            selected.insert(
                channel_id.clone(),
                NetworkChannel {
                    id: comp.id,
                    chosen_version: comp.version,
                },
            );
        }
        phases.insert(proto, selected);
    }
    ModdedSetup { phases }.encode().unwrap()
}

fn run_query_and_setup(
    runner: &mut ConfigurationTaskRunner,
    drop_channels: &[&str],
    t_query: u64,
    t_setup: u64,
) -> Result<(ModdedQuery, Vec<u8>)> {
    let q_out = runner.receive(QUERY_CHANNEL, &empty_query_bytes(), t_query)?;
    assert_eq!(q_out.len(), 1);
    assert_eq!(q_out[0].channel.as_str(), QUERY_CHANNEL);
    let offered = ModdedQuery::decode(&q_out[0].body)?;
    let setup_bytes = setup_from_query_reply(&q_out[0].body, drop_channels);
    let s_out = runner.receive(SETUP_CHANNEL, &setup_bytes, t_setup)?;
    assert_eq!(s_out.len(), 1);
    assert_eq!(s_out[0].channel.as_str(), "minecraft:register");
    Ok((offered, s_out[0].body.clone()))
}

fn sync_start_bytes() -> Vec<u8> {
    FrozenRegistrySyncStartPayload {
        to_access: vec![id("minecraft:block")],
    }
    .encode()
    .unwrap()
}

fn block_snapshot_bytes() -> Vec<u8> {
    Snapshot {
        registry: id("minecraft:block"),
        ids: BTreeMap::from([(1, id("minecraft:stone"))]),
        aliases: BTreeMap::new(),
    }
    .encode()
    .unwrap()
}

fn sync_completed_bytes() -> Vec<u8> {
    FrozenRegistrySyncCompletedPayload.encode()
}

fn common_version_bytes() -> Vec<u8> {
    CommonVersion { versions: vec![1] }.encode().unwrap()
}

fn common_register_bytes() -> Vec<u8> {
    CommonRegister {
        version: 1,
        phase: Phase::Play,
        channels: BTreeSet::new(),
    }
    .encode()
    .unwrap()
}

fn valid_config_file_bytes() -> Vec<u8> {
    ConfigFilePayload {
        file_name: NEOFORGE_SERVER_CONFIG.into(),
        contents: b"fullBoundingBoxLadders = false\nremoveErroringEntities = false\n".to_vec(),
    }
    .encode()
    .unwrap()
}

fn valid_data_maps_bytes() -> Vec<u8> {
    let key = sample_data_map_key();
    let mut inner = BTreeMap::new();
    inner.insert(key.id, false);
    let mut data_maps = BTreeMap::new();
    data_maps.insert(key.registry, inner);
    KnownRegistryDataMapsPayload { data_maps }.encode().unwrap()
}

fn valid_enums_bytes() -> Vec<u8> {
    ExtensibleEnumData {
        entries: sample_enum_inventory(),
    }
    .encode()
    .unwrap()
}

fn valid_flags_bytes() -> Vec<u8> {
    FeatureFlagData {
        modded_flags: BTreeSet::new(),
    }
    .encode()
    .unwrap()
}

fn run_all_seven_tasks(runner: &mut ConfigurationTaskRunner, base_t: u64) {
    // 1. SyncRegistries
    let out = runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), base_t)
        .unwrap();
    assert!(out.is_empty());
    let out = runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            base_t + 10,
        )
        .unwrap();
    assert!(out.is_empty());
    let out = runner
        .receive(
            registry_sync::COMPLETED_CHANNEL,
            &sync_completed_bytes(),
            base_t + 20,
        )
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), registry_sync::COMPLETED_CHANNEL);
    assert!(out[0].body.is_empty());

    // 2. CommonVersion
    let out = runner
        .receive("c:version", &common_version_bytes(), base_t + 30)
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), "c:version");

    // 3. CommonRegister
    let out = runner
        .receive("c:register", &common_register_bytes(), base_t + 40)
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), "c:register");

    // 4. SyncConfig (NO client ack)
    let out = runner
        .receive(
            config_files::CHANNEL,
            &valid_config_file_bytes(),
            base_t + 50,
        )
        .unwrap();
    assert!(out.is_empty());

    // 5. RegistryDataMapNegotiation (commits SyncConfig atomically first)
    let out = runner
        .receive(
            data_maps::KNOWN_CHANNEL,
            &valid_data_maps_bytes(),
            base_t + 60,
        )
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), data_maps::REPLY_CHANNEL);
    let decoded_reply = KnownRegistryDataMapsReplyPayload::decode(&out[0].body).unwrap();
    assert!(decoded_reply
        .data_maps
        .get(&id("minecraft:item"))
        .is_some_and(|s| s.contains(&id("neoforge:compostables"))));

    // 6. CheckExtensibleEnums
    let out = runner
        .receive(
            extensible_enums::DATA_CHANNEL,
            &valid_enums_bytes(),
            base_t + 70,
        )
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), extensible_enums::ACK_CHANNEL);
    assert!(out[0].body.is_empty());

    // 7. CheckFeatureFlags
    runner
        .observe_enabled_features(
            EnabledFeatureSource::PeerUpdateEnabledFeatures,
            &BTreeSet::from([id("minecraft:vanilla")]),
            base_t + 75,
        )
        .unwrap();
    let out = runner
        .receive(
            feature_flags::DATA_CHANNEL,
            &valid_flags_bytes(),
            base_t + 80,
        )
        .unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel.as_str(), feature_flags::ACK_CHANNEL);
    assert!(out[0].body.is_empty());
}

#[test]
fn full_baseline_task_graph_executes_in_pinned_order_and_production_finish_still_refuses() {
    // Verify BASELINE_ORDER matches provenance/stock-configuration-21.1.248.json.
    let provenance = std::fs::read_to_string("provenance/stock-configuration-21.1.248.json")
        .expect("pinned stock configuration provenance");
    let expected_names: Vec<&str> = ConfigurationTaskId::BASELINE_ORDER
        .iter()
        .map(|t| t.task_name())
        .collect();
    let mut last_pos = 0usize;
    for name in &expected_names {
        let needle = format!("\"task\": \"{name}\"");
        let pos = provenance
            .find(&needle)
            .unwrap_or_else(|| panic!("missing {name} in provenance"));
        assert!(pos > last_pos, "provenance order mismatch for {name}");
        last_pos = pos;
    }

    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let bundle = build_full_bundle(1, &log, true).unwrap();
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle,
        TaskGraphPolicy::default(),
        1_000,
    )
    .unwrap();

    let (offered, _) = run_query_and_setup(&mut runner, &[], 1_010, 1_020).unwrap();
    let config_offers = offered
        .phases
        .get(&ConnectionProtocol::Configuration)
        .unwrap();
    assert!(config_offers.contains_key(&id(registry_sync::START_CHANNEL)));
    assert!(config_offers.contains_key(&id(config_files::CHANNEL)));
    assert!(config_offers.contains_key(&id(data_maps::KNOWN_CHANNEL)));
    assert!(config_offers.contains_key(&id(extensible_enums::DATA_CHANNEL)));
    assert!(config_offers.contains_key(&id(feature_flags::DATA_CHANNEL)));
    assert_eq!(
        runner.split_grant(Phase::Configuration),
        SplitGrant::Bidirectional
    );

    run_all_seven_tasks(&mut runner, 1_030);

    let summary = runner.evaluate_task_graph(1_150).unwrap();
    assert_eq!(summary.epoch(), 1);
    assert_eq!(
        summary.completed_tasks(),
        &ConfigurationTaskId::BASELINE_ORDER
    );
    assert!(summary.skipped_optional_tasks().is_empty());
    assert!(summary
        .config_applied_files()
        .contains(NEOFORGE_SERVER_CONFIG));
    assert!(summary
        .negotiated_data_maps()
        .contains(&sample_data_map_key()));

    // Host commits happened in exact order.
    {
        let l = log.borrow();
        assert_eq!(l.registry_commits, vec![1]);
        assert_eq!(l.config_commits.len(), 1);
        assert_eq!(l.data_map_negotiated.len(), 1);
        assert_eq!(l.enum_commits, vec![1]);
        assert_eq!(l.flag_commits.len(), 1);
    }

    // Step 29 proven finish gate: succeeds ONLY after all 4 baseline stock
    // host modules are installed and the full task graph has completed cleanly.
    runner.finish_configuration(1_160).unwrap();
    assert_eq!(
        runner.loader().state(),
        horizon_neoforge_compat::negotiation::State::Play
    );
    // Closing the runner after Play revokes all host modules cleanly.
    runner.close();
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert_eq!(runner.split_grant(Phase::Configuration), SplitGrant::None);
    {
        let l = log.borrow();
        assert_eq!(l.config_clears, vec![1]);
        assert_eq!(l.data_map_clears, vec![1]);
        assert_eq!(l.enum_clears, vec![1]);
        assert_eq!(l.flag_clears, vec![1]);
    }
}

#[test]
fn common_tasks_may_be_omitted_together_but_half_done_common_tasks_fail_closed() {
    // Case A: both c:version and c:register omitted (pong won the race).
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let bundle = build_full_bundle(1, &log, false).unwrap();
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    // Run SyncRegistries -> skip c:version & c:register -> SyncConfig -> DataMaps -> Enums -> Flags
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            140,
        )
        .unwrap();
    runner
        .receive(
            registry_sync::COMPLETED_CHANNEL,
            &sync_completed_bytes(),
            150,
        )
        .unwrap();
    runner
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 160)
        .unwrap();
    runner
        .receive(data_maps::KNOWN_CHANNEL, &valid_data_maps_bytes(), 170)
        .unwrap();
    runner
        .receive(extensible_enums::DATA_CHANNEL, &valid_enums_bytes(), 180)
        .unwrap();
    runner
        .receive(feature_flags::DATA_CHANNEL, &valid_flags_bytes(), 190)
        .unwrap();

    let summary = runner.evaluate_task_graph(200).unwrap();
    assert_eq!(
        summary.skipped_optional_tasks(),
        &BTreeSet::from([
            ConfigurationTaskId::CommonVersion,
            ConfigurationTaskId::CommonRegister
        ])
    );

    // Case B: c:version done, then SyncConfig arrives without c:register -> fail closed.
    let log2 = Rc::new(RefCell::new(SharedHostLog::default()));
    let bundle2 = build_full_bundle(2, &log2, false).unwrap();
    let mut runner2 = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle2,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner2,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner2
        .receive("c:version", &common_version_bytes(), 130)
        .unwrap();
    let err = runner2
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 140)
        .unwrap_err();
    assert_eq!(
        err,
        Error::State("common register task skipped before later task")
    );
    assert_eq!(runner2.state(), TaskRunnerState::Failed);
    assert_eq!(log2.borrow().config_clears, vec![2]);

    // Case C: c:version done, then evaluate_task_graph without c:register -> fail closed.
    let log3 = Rc::new(RefCell::new(SharedHostLog::default()));
    let bundle3 = ConfigurationTaskBundle::new();
    let mut runner3 = ConfigurationTaskRunner::new(
        3,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle3,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner3, &[], 110, 120).unwrap();
    runner3
        .receive("c:version", &common_version_bytes(), 130)
        .unwrap();
    assert!(matches!(
        runner3.evaluate_task_graph(140),
        Err(Error::Missing(_))
    ));
    let _ = log3;
}

#[test]
fn out_of_order_and_interleaved_tasks_fail_closed_without_silent_ack() {
    // 1. Task before neoforge:network setup.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    assert!(matches!(
        runner.receive("c:version", &common_version_bytes(), 110),
        Err(Error::State(_))
    ));
    assert_eq!(runner.state(), TaskRunnerState::Failed);

    // 2. c:register before c:version.
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    assert_eq!(
        runner.receive("c:register", &common_register_bytes(), 130),
        Err(Error::State("common register before common version"))
    );

    // 3. Interleaved task during multi-packet SyncRegistries.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.receive("c:version", &common_version_bytes(), 140),
        Err(Error::State("interleaved task during SyncRegistries"))
    );
    assert!(log.borrow().registry_commits.is_empty());
    assert_eq!(log.borrow().config_clears, vec![1]);

    // 4. Skipping negotiated CheckExtensibleEnums and jumping straight to CheckFeatureFlags.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            config_files::CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    assert_eq!(
        runner.receive(feature_flags::DATA_CHANNEL, &valid_flags_bytes(), 130),
        Err(Error::State("earlier configuration task skipped"))
    );
    assert!(log.borrow().flag_commits.is_empty());
    assert_eq!(log.borrow().flag_clears, vec![1]);

    // 5. Backward jump: config_file arriving after DataMapNegotiation.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive(data_maps::KNOWN_CHANNEL, &valid_data_maps_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.receive(config_files::CHANNEL, &valid_config_file_bytes(), 140),
        Err(Error::State("duplicate configuration task"))
    );
}

#[test]
fn duplicate_tasks_and_bootstrap_fail_closed_without_silent_ack() {
    // Duplicate query.
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    runner
        .receive(QUERY_CHANNEL, &empty_query_bytes(), 110)
        .unwrap();
    assert_eq!(
        runner.receive(QUERY_CHANNEL, &empty_query_bytes(), 120),
        Err(Error::State("duplicate or out-of-order modded query"))
    );

    // Duplicate each task in the full baseline graph.
    for dup_channel in [
        registry_sync::START_CHANNEL,
        "c:version",
        "c:register",
        data_maps::KNOWN_CHANNEL,
        extensible_enums::DATA_CHANNEL,
        feature_flags::DATA_CHANNEL,
    ] {
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            build_full_bundle(1, &log, false).unwrap(),
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
        run_all_seven_tasks(&mut runner, 130);
        let payload = match dup_channel {
            registry_sync::START_CHANNEL => sync_start_bytes(),
            "c:version" => common_version_bytes(),
            "c:register" => common_register_bytes(),
            data_maps::KNOWN_CHANNEL => valid_data_maps_bytes(),
            extensible_enums::DATA_CHANNEL => valid_enums_bytes(),
            feature_flags::DATA_CHANNEL => valid_flags_bytes(),
            _ => unreachable!(),
        };
        let err = runner.receive(dup_channel, &payload, 300).unwrap_err();
        assert!(
            matches!(err, Error::State(_)),
            "expected State error for duplicate {dup_channel}, got {err:?}"
        );
        assert_eq!(runner.state(), TaskRunnerState::Failed);
        assert_eq!(log.borrow().flag_clears, vec![1]);
    }

    // Duplicate config filename during SyncConfig.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 130)
        .unwrap();
    assert!(matches!(
        runner.receive(config_files::CHANNEL, &valid_config_file_bytes(), 140),
        Err(Error::Duplicate(_))
    ));
    assert!(log.borrow().config_commits.is_empty());
    assert_eq!(log.borrow().config_clears, vec![1]);
}

#[test]
fn partial_channel_group_setup_and_missing_required_tasks_fail_closed() {
    for dropped in [
        registry_sync::COMPLETED_CHANNEL,
        data_maps::REPLY_CHANNEL,
        extensible_enums::ACK_CHANNEL,
        feature_flags::ACK_CHANNEL,
    ] {
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            build_full_bundle(1, &log, false).unwrap(),
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        let err = run_query_and_setup(&mut runner, &[dropped], 110, 120).unwrap_err();
        assert!(
            matches!(err, Error::Missing(_)),
            "expected Missing for partial group dropping {dropped}, got {err:?}"
        );
        assert_eq!(runner.state(), TaskRunnerState::Failed);
        assert_eq!(log.borrow().flag_clears, vec![1]);
    }

    // Required task missing an installed host fails at construction.
    let policy = TaskGraphPolicy {
        deadlines: TaskOrderDeadlines::default(),
        required_tasks: BTreeSet::from([ConfigurationTaskId::CheckExtensibleEnums]),
    };
    assert!(matches!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            ConfigurationTaskBundle::new(),
            policy.clone(),
            100,
        ),
        Err(Error::Missing(_))
    ));

    // Required task not negotiated by server fails setup atomically.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        policy,
        100,
    )
    .unwrap();
    let err = run_query_and_setup(
        &mut runner,
        &[
            extensible_enums::DATA_CHANNEL,
            extensible_enums::ACK_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap_err();
    assert!(matches!(err, Error::Missing(_)));
    assert_eq!(runner.state(), TaskRunnerState::Failed);
}

#[test]
fn required_handler_failures_and_panics_poison_epoch_and_revoke_all_tasks_without_ack() {
    // 1. RegistrySyncHost validation failure -> no ack, all hosts revoked.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    log.borrow_mut().fail_registry_validate = true;
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            140,
        )
        .unwrap();
    assert!(matches!(
        runner.receive(
            registry_sync::COMPLETED_CHANNEL,
            &sync_completed_bytes(),
            150
        ),
        Err(Error::Handler(_))
    ));
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert!(log.borrow().registry_commits.is_empty());
    assert_eq!(log.borrow().config_clears, vec![1]);
    assert_eq!(log.borrow().data_map_clears, vec![1]);
    assert_eq!(log.borrow().enum_clears, vec![1]);
    assert_eq!(log.borrow().flag_clears, vec![1]);

    // 2. ConfigFileHost commit failure when advancing to DataMaps -> no DataMap reply.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    log.borrow_mut().fail_config_commit = true;
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 130)
        .unwrap();
    assert!(matches!(
        runner.receive(data_maps::KNOWN_CHANNEL, &valid_data_maps_bytes(), 140),
        Err(Error::Handler(_))
    ));
    assert!(log.borrow().data_map_negotiated.is_empty());
    assert_eq!(log.borrow().config_clears, vec![2]);

    // 3. Unwinding panic in enum host commit -> RunnerPoisonGuard poisons & revokes all.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    log.borrow_mut().panic_on_enum_commit = true;
    let mut runner = ConfigurationTaskRunner::new(
        3,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(3, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            config_files::CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = runner.receive(extensible_enums::DATA_CHANNEL, &valid_enums_bytes(), 130);
    }));
    assert!(caught.is_err());
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(log.borrow().enum_clears, vec![3]);
    assert_eq!(log.borrow().flag_clears, vec![3]);
    // Poisoned epoch cannot retry.
    assert!(matches!(
        runner.receive(feature_flags::DATA_CHANNEL, &valid_flags_bytes(), 140),
        Err(Error::State(_))
    ));

    // 4. HostFlagTask post-check lifetime rotation fails evaluate_task_graph.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        4,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(4, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    run_all_seven_tasks(&mut runner, 130);
    log.borrow_mut().rotate_flag_lifetime = true;
    assert_eq!(
        runner.evaluate_task_graph(300),
        Err(Error::State(
            "feature flags no longer checked or host lifetime rotated"
        ))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
}

#[test]
fn uninstalled_and_unnegotiated_tasks_never_offer_and_fail_closed() {
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    let (offered, _) = run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    assert!(offered.phases.is_empty());

    // Dinnerbone announcement never grants task authority.
    let register_body = horizon_neoforge_compat::codec::encode_dinnerbone(&BTreeSet::from([id(
        extensible_enums::DATA_CHANNEL,
    )]))
    .unwrap();
    runner
        .receive("minecraft:register", &register_body, 125)
        .unwrap();

    // Uninstalled task payload is refused terminally.
    assert!(matches!(
        runner.receive(extensible_enums::DATA_CHANNEL, &valid_enums_bytes(), 130),
        Err(Error::UnsupportedTask(_))
    ));
    assert_eq!(runner.state(), TaskRunnerState::Failed);

    // Raw neoforge:split is always refused.
    let mut runner2 = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner2, &[], 110, 120).unwrap();
    assert!(matches!(
        runner2.receive(split::CHANNEL, &[0x01], 130),
        Err(Error::State(_))
    ));
}

#[test]
fn timeouts_epoch_lifetime_and_clock_rollback_fail_closed_and_control_packets_never_extend() {
    // Invalid deadlines fail closed at construction.
    assert!(TaskOrderDeadlines {
        epoch_lifetime_ms: 0,
        task_timeout_ms: 10,
    }
    .validate()
    .is_err());
    assert!(TaskOrderDeadlines {
        epoch_lifetime_ms: 100,
        task_timeout_ms: 200,
    }
    .validate()
    .is_err());
    assert!(TaskOrderDeadlines {
        epoch_lifetime_ms: MAX_EPOCH_LIFETIME_MS + 1,
        task_timeout_ms: 100,
    }
    .validate()
    .is_err());

    let policy = TaskGraphPolicy {
        deadlines: TaskOrderDeadlines {
            epoch_lifetime_ms: 1_000,
            task_timeout_ms: 300,
        },
        required_tasks: BTreeSet::new(),
    };

    // 1. Control packets (minecraft:register) never extend per-task timeout.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        policy.clone(),
        1_000,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 1_050, 1_100).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 1_150)
        .unwrap();
    let ctrl =
        horizon_neoforge_compat::codec::encode_dinnerbone(&BTreeSet::from([id("example:ctrl")]))
            .unwrap();
    runner.receive("minecraft:register", &ctrl, 1_350).unwrap();
    // 1_450 - 1_150 == 300 >= task_timeout_ms, despite minecraft:register at 1_350!
    assert_eq!(
        runner.poll_deadlines(1_450),
        Err(Error::State("configuration task timeout"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(log.borrow().flag_clears, vec![1]);

    // 2. Absolute epoch lifetime expires even with steady task progress.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        policy.clone(),
        1_000,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 1_200, 1_400).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 1_600)
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            1_800,
        )
        .unwrap();
    // 2_000 - 1_000 == 1_000 >= epoch_lifetime_ms, even though step delta is only 200 < 300!
    assert_eq!(
        runner.receive(
            registry_sync::COMPLETED_CHANNEL,
            &sync_completed_bytes(),
            2_000
        ),
        Err(Error::State("configuration epoch lifetime exceeded"))
    );
    assert!(log.borrow().registry_commits.is_empty());
    assert_eq!(log.borrow().config_clears, vec![2]);

    // 3. Clock rollback fails closed.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        3,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(3, &log, false).unwrap(),
        policy,
        1_000,
    )
    .unwrap();
    runner.poll_deadlines(1_100).unwrap();
    assert_eq!(
        runner.poll_deadlines(1_099),
        Err(Error::State("task order clock moved backwards"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(log.borrow().flag_clears, vec![3]);
}

#[test]
fn outbound_send_failure_and_setup_failure_revoke_all_tasks_and_grants() {
    // 1. Outbound send failure revokes all tasks and split grants.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, true).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    run_all_seven_tasks(&mut runner, 130);
    runner.on_outbound_send_failed();
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(runner.split_grant(Phase::Configuration), SplitGrant::None);
    assert!(runner.evaluate_task_graph(250).is_err());
    assert_eq!(log.borrow().flag_clears, vec![1]);
    assert_eq!(log.borrow().enum_clears, vec![1]);

    // 2. SetupFailure retains diagnostics until close(), then discards them.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    runner
        .receive(QUERY_CHANNEL, &empty_query_bytes(), 110)
        .unwrap();
    let failure_body = b"\x01\x08demo:bad\x08\x00\x03bad";
    assert_eq!(
        runner.receive(FAILURE_CHANNEL, failure_body, 120),
        Err(Error::SetupFailed)
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert!(runner.setup_failure().is_some());
    assert_eq!(log.borrow().flag_clears, vec![2]);
    runner.close();
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert!(runner.setup_failure().is_none());
    // Close is idempotent (clear_epoch called at most once).
    runner.close();
    assert_eq!(log.borrow().flag_clears, vec![2]);
}

#[test]
fn reconnect_and_reconfiguration_lifecycle_resets_epochs_cleanly_with_zero_leakage() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut lifecycle = TaskOrderLifecycle::new();

    // Epoch 1: fails mid-configuration on out-of-order task.
    let e1 = lifecycle
        .begin_epoch(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| build_full_bundle(epoch, &log, true),
            TaskGraphPolicy::default(),
            1_000,
        )
        .unwrap();
    assert_eq!(e1, 1);

    // Starting another epoch while epoch 1 is active must refuse.
    assert_eq!(
        lifecycle.begin_epoch(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| build_full_bundle(epoch, &log, true),
            TaskGraphPolicy::default(),
            1_010,
        ),
        Err(Error::State("previous configuration epoch still active"))
    );

    {
        let r1 = lifecycle.active_mut().unwrap();
        run_query_and_setup(r1, &[], 1_010, 1_020).unwrap();
        assert_eq!(
            r1.split_grant(Phase::Configuration),
            SplitGrant::Bidirectional
        );
        assert!(r1
            .receive(feature_flags::DATA_CHANNEL, &valid_flags_bytes(), 1_030)
            .is_err());
        assert_eq!(r1.state(), TaskRunnerState::Failed);
    }

    // Reconnect -> tears down Epoch 1, allocates Epoch 2 with zero leakage.
    let e2 = lifecycle
        .reconnect(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| build_full_bundle(epoch, &log, false),
            TaskGraphPolicy::default(),
            2_000,
        )
        .unwrap();
    assert_eq!(e2, 2);
    assert_eq!(lifecycle.closed_epochs(), 1);
    {
        let r2 = lifecycle.active_mut().unwrap();
        assert_eq!(r2.state(), TaskRunnerState::AwaitQuery);
        assert_eq!(r2.split_grant(Phase::Configuration), SplitGrant::None);
        assert!(r2.completed_tasks().is_empty());
        run_query_and_setup(r2, &[], 2_010, 2_020).unwrap();
        run_all_seven_tasks(r2, 2_030);
        let summary = r2.evaluate_task_graph(2_200).unwrap();
        assert_eq!(summary.epoch(), 2);
        assert_eq!(
            summary.completed_tasks(),
            &ConfigurationTaskId::BASELINE_ORDER
        );
    }

    // Reconfiguration -> tears down Epoch 2 cleanly, allocates Epoch 3.
    let e3 = lifecycle
        .reconnect(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| build_full_bundle(epoch, &log, true),
            TaskGraphPolicy::default(),
            3_000,
        )
        .unwrap();
    assert_eq!(e3, 3);
    assert_eq!(lifecycle.closed_epochs(), 2);
    assert_eq!(lifecycle.close_active_epoch(), Some(3));
    assert_eq!(lifecycle.closed_epochs(), 3);
    assert!(lifecycle.active().is_none());

    // Every single epoch (1, 2, 3) had clear_epoch called exactly once!
    let l = log.borrow();
    assert_eq!(l.config_clears, vec![1, 2, 3]);
    assert_eq!(l.data_map_clears, vec![1, 2, 3]);
    assert_eq!(l.enum_clears, vec![1, 2, 3]);
    assert_eq!(l.flag_clears, vec![1, 2, 3]);
}

#[test]
fn task_epoch_mismatch_refuses_before_constructing_runner() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    // Bundle built for epoch 99, runner constructed for epoch 1 -> refused.
    let bundle = build_full_bundle(99, &log, false).unwrap();
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .err(),
        Some(Error::State("registry sync task epoch mismatch"))
    );
}

#[test]
fn commit_pending_configs_enforces_stage_order_and_in_progress_checks() {
    // 1. Valid 0-file commit via commit_pending_configs, then duplicate commit refuses.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
            extensible_enums::DATA_CHANNEL,
            extensible_enums::ACK_CHANNEL,
            feature_flags::DATA_CHANNEL,
            feature_flags::ACK_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    let outcome = runner
        .commit_pending_configs(130)
        .unwrap()
        .expect("SyncConfig was negotiated");
    assert!(outcome.applied_files().is_empty());
    assert!(outcome.ack_channel().is_none());
    assert_eq!(log.borrow().config_commits.len(), 1);
    assert_eq!(runner.completed_tasks(), &[ConfigurationTaskId::SyncConfig]);
    // Late config_file after explicit commit fails closed.
    assert_eq!(
        runner.receive(config_files::CHANNEL, &valid_config_file_bytes(), 140),
        Err(Error::State("duplicate configuration task"))
    );

    // 2. Refuses commit_pending_configs while SyncRegistries is in progress.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.commit_pending_configs(140),
        Err(Error::State("interleaved task during SyncRegistries"))
    );
    assert!(log.borrow().config_commits.is_empty());
    assert_eq!(runner.state(), TaskRunnerState::Failed);

    // 3. Refuses commit_pending_configs while CommonRegister is pending.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        3,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(3, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive("c:version", &common_version_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.commit_pending_configs(140),
        Err(Error::State(
            "common register task skipped before later task"
        ))
    );
    assert!(log.borrow().config_commits.is_empty());

    // 4. Refuses commit_pending_configs when earlier negotiated SyncRegistries was skipped.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        4,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(4, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    assert_eq!(
        runner.commit_pending_configs(130),
        Err(Error::State("earlier configuration task skipped"))
    );
    assert!(log.borrow().config_commits.is_empty());
}

#[test]
fn premature_config_commit_prevented_on_skipped_tasks_and_failed_evaluation() {
    // 1. Skipping negotiated SyncRegistries straight to DataMaps must NOT commit SyncConfig.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    assert_eq!(
        runner.receive(data_maps::KNOWN_CHANNEL, &valid_data_maps_bytes(), 130),
        Err(Error::State("earlier configuration task skipped"))
    );
    assert!(
        log.borrow().config_commits.is_empty(),
        "ConfigFileHost::commit_atomically must not run on skipped-task error"
    );
    assert_eq!(log.borrow().config_clears, vec![1]);

    // 2. Failing evaluate_task_graph (later negotiated task missing) must NOT commit SyncConfig.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
            extensible_enums::DATA_CHANNEL,
            extensible_enums::ACK_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 130)
        .unwrap();
    // CheckFeatureFlags was negotiated but never completed.
    assert!(matches!(
        runner.evaluate_task_graph(140),
        Err(Error::Missing(_))
    ));
    assert!(
        log.borrow().config_commits.is_empty(),
        "ConfigFileHost::commit_atomically must not run when evaluate_task_graph fails"
    );
    assert_eq!(log.borrow().config_clears, vec![2]);
}

#[test]
fn closed_epoch_refuses_finish_and_ignores_outbound_send_failed_without_mutation() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, true).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner.close();
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert!(runner.failure().is_none());
    assert_eq!(log.borrow().flag_clears, vec![1]);

    // on_outbound_send_failed on Closed is a no-op.
    runner.on_outbound_send_failed();
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert!(runner.failure().is_none());
    assert_eq!(log.borrow().flag_clears, vec![1]);

    // finish_configuration on Closed refuses without mutating state, failure, or clock.
    let err = runner.finish_configuration(999_999).unwrap_err();
    assert!(matches!(err, Error::UnsupportedTask(_)));
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert!(runner.failure().is_none());
    assert_eq!(log.borrow().flag_clears, vec![1]);
    assert_eq!(
        runner.poll_deadlines(120),
        Err(Error::State("task runner epoch closed"))
    );
}

#[test]
fn constructor_rejects_loader_task_channels_in_extra_registrations_and_non_initial_tasks() {
    // 1. Reject loader-owned configuration task channels in extra_registrations.
    let bundle = ConfigurationTaskBundle::new()
        .with_extra_registrations(vec![config_files::registration().unwrap()]);
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .err(),
        Some(Error::Invalid(
            "loader-owned configuration task channel must be installed via task bundle"
        ))
    );

    // 2. Reject a pre-closed ConfigFileTask at construction.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut cfg_task = ConfigFileTask::new(
        1,
        ConfigLocality::Remote,
        TestConfigHost {
            known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.into()]),
            caps: NeoForgeServerConfigCapabilities::default(),
            log: Rc::clone(&log),
        },
        ConfigFileLimits::default(),
    )
    .unwrap();
    cfg_task.close();
    let bundle = ConfigurationTaskBundle::new().with_config_files(cfg_task);
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .err(),
        Some(Error::State("config file task not in initial state"))
    );

    // 3. Reject a pre-closed HostFlagTask at construction.
    let lifetime =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "task-order", 1).unwrap();
    let rotated =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "task-order", 101).unwrap();
    let flag_host = TestFlagHost {
        profile: HostFlagProfile::restricted_empty(lifetime.clone()),
        rotated_lifetime: rotated,
        log: Rc::clone(&log),
    };
    let HostFlagOffer::Active(mut flag_task) =
        HostFlagTask::try_open(1, flag_host, lifetime).unwrap()
    else {
        panic!("expected active flag task");
    };
    flag_task.close();
    let bundle = ConfigurationTaskBundle::new().with_feature_flags(flag_task);
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .err(),
        Some(Error::State("feature flag task not in initial state"))
    );
}

#[test]
fn duplicate_common_version_before_common_register_reports_duplicate_task() {
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive("c:version", &common_version_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.receive("c:version", &common_version_bytes(), 140),
        Err(Error::State("duplicate configuration task"))
    );
}

#[test]
fn evaluate_task_graph_advances_stage_when_committing_zero_file_sync_config() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
            extensible_enums::DATA_CHANNEL,
            extensible_enums::ACK_CHANNEL,
            feature_flags::DATA_CHANNEL,
            feature_flags::ACK_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();

    // Zero config files received, common tasks omitted -> evaluate_task_graph commits SyncConfig
    // and advances current_stage to SyncConfig.
    let summary = runner.evaluate_task_graph(130).unwrap();
    assert_eq!(
        summary.completed_tasks(),
        &[ConfigurationTaskId::SyncConfig]
    );

    // A subsequent c:version must be refused as out of order (never running after SyncConfig).
    assert_eq!(
        runner.receive("c:version", &common_version_bytes(), 140),
        Err(Error::State("configuration task out of order"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
}

#[test]
fn malformed_later_task_payload_does_not_commit_staged_config_files() {
    for bad_channel in [
        data_maps::KNOWN_CHANNEL,
        extensible_enums::DATA_CHANNEL,
        feature_flags::DATA_CHANNEL,
    ] {
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            build_full_bundle(1, &log, false).unwrap(),
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        let mut drop_channels = vec![
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ];
        if bad_channel != data_maps::KNOWN_CHANNEL {
            drop_channels.push(data_maps::KNOWN_CHANNEL);
            drop_channels.push(data_maps::REPLY_CHANNEL);
        }
        if bad_channel != extensible_enums::DATA_CHANNEL {
            drop_channels.push(extensible_enums::DATA_CHANNEL);
            drop_channels.push(extensible_enums::ACK_CHANNEL);
        }
        if bad_channel != feature_flags::DATA_CHANNEL {
            drop_channels.push(feature_flags::DATA_CHANNEL);
            drop_channels.push(feature_flags::ACK_CHANNEL);
        }
        run_query_and_setup(&mut runner, &drop_channels, 110, 120).unwrap();
        runner
            .receive(config_files::CHANNEL, &valid_config_file_bytes(), 130)
            .unwrap();

        // Send a truncated/malformed wire payload (single 0x80 varint continuation byte).
        assert!(
            runner.receive(bad_channel, &[0x80], 140).is_err(),
            "expected malformed payload on {bad_channel} to fail"
        );
        assert!(
            log.borrow().config_commits.is_empty(),
            "ConfigFileHost::commit_atomically must not run on malformed {bad_channel} frame"
        );
        assert_eq!(log.borrow().config_clears, vec![1]);
    }
}

#[test]
fn panicking_host_clear_epoch_still_transitions_state_and_revokes_remaining_tasks() {
    // 1. Panic in ConfigFileHost::clear_epoch during close() still transitions to Closed
    //    and revokes DataMap, ExtensibleEnum, and FeatureFlag hosts.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    log.borrow_mut().panic_on_config_clear = true;
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner.close();
    assert_eq!(runner.state(), TaskRunnerState::Closed);
    assert!(runner.negotiated_tasks().is_empty());
    {
        let l = log.borrow();
        assert_eq!(l.config_clears, vec![1]);
        assert_eq!(l.data_map_clears, vec![1]);
        assert_eq!(l.enum_clears, vec![1]);
        assert_eq!(l.flag_clears, vec![1]);
    }

    // 2. Panic in ConfigFileHost::clear_epoch while ALREADY unwinding from enum commit panic
    //    does not double-panic abort and still revokes all remaining tasks.
    let log2 = Rc::new(RefCell::new(SharedHostLog::default()));
    log2.borrow_mut().panic_on_enum_commit = true;
    log2.borrow_mut().panic_on_config_clear = true;
    let mut runner2 = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log2, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner2,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
            data_maps::KNOWN_CHANNEL,
            data_maps::REPLY_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = runner2.receive(extensible_enums::DATA_CHANNEL, &valid_enums_bytes(), 130);
    }));
    assert!(caught.is_err());
    assert_eq!(runner2.state(), TaskRunnerState::Failed);
    assert!(runner2.negotiated_tasks().is_empty());
    {
        let l = log2.borrow();
        assert_eq!(l.config_clears, vec![2]);
        assert_eq!(l.data_map_clears, vec![2]);
        assert_eq!(l.enum_clears, vec![2]);
        assert_eq!(l.flag_clears, vec![2]);
    }
}

#[test]
fn extra_registration_channel_cannot_interleave_during_active_task() {
    fn ok_handler(_bytes: &[u8]) -> Result<()> {
        Ok(())
    }
    let make_custom_reg = || horizon_neoforge_compat::negotiation::Registration {
        phase: Phase::Configuration,
        id: id("example:custom_cfg"),
        version: "1".into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: 64,
        receive: Some(ok_handler),
        validate_send: None,
    };

    // 1. Refused while SyncRegistries is mid-stream.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let bundle = build_full_bundle(1, &log, false)
        .unwrap()
        .with_extra_registrations(vec![make_custom_reg()]);
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner.receive("example:custom_cfg", &[1, 2, 3], 140),
        Err(Error::State("interleaved task during SyncRegistries"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);

    // 2. Refused while CommonRegister is pending after CommonVersion.
    let bundle2 = ConfigurationTaskBundle::new().with_extra_registrations(vec![make_custom_reg()]);
    let mut runner2 = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle2,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner2, &[], 110, 120).unwrap();
    runner2
        .receive("c:version", &common_version_bytes(), 130)
        .unwrap();
    assert_eq!(
        runner2.receive("example:custom_cfg", &[1, 2, 3], 140),
        Err(Error::State(
            "common register task skipped before later task"
        ))
    );
    assert_eq!(runner2.state(), TaskRunnerState::Failed);
}

#[test]
fn panicking_flag_clear_in_on_outbound_send_failed_still_poisons_and_revokes_all_tasks() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    log.borrow_mut().panic_on_flag_clear = true;
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, true).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();

    runner.on_outbound_send_failed();
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(runner.split_grant(Phase::Configuration), SplitGrant::None);
    assert!(runner.negotiated_tasks().is_empty());
    {
        let l = log.borrow();
        assert_eq!(l.flag_clears, vec![1]);
        assert_eq!(l.config_clears, vec![1]);
        assert_eq!(l.data_map_clears, vec![1]);
        assert_eq!(l.enum_clears, vec![1]);
    }
}

#[test]
fn dropping_runner_and_lifecycle_without_close_revokes_all_host_tasks() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    {
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            build_full_bundle(1, &log, false).unwrap(),
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
        // Dropped without calling runner.close().
    }
    {
        let l = log.borrow();
        assert_eq!(l.config_clears, vec![1]);
        assert_eq!(l.data_map_clears, vec![1]);
        assert_eq!(l.enum_clears, vec![1]);
        assert_eq!(l.flag_clears, vec![1]);
    }

    {
        let mut lifecycle = TaskOrderLifecycle::new();
        let e = lifecycle
            .begin_epoch(
                MINECRAFT,
                PROTOCOL,
                NEOFORGE,
                |epoch| build_full_bundle(epoch, &log, false),
                TaskGraphPolicy::default(),
                200,
            )
            .unwrap();
        assert_eq!(e, 1);
        // Lifecycle dropped without close_active_epoch().
    }
    {
        let l = log.borrow();
        assert_eq!(l.config_clears, vec![1, 1]);
        assert_eq!(l.data_map_clears, vec![1, 1]);
        assert_eq!(l.enum_clears, vec![1, 1]);
        assert_eq!(l.flag_clears, vec![1, 1]);
    }
}

#[test]
fn failed_begin_epoch_never_reuses_epoch_id_and_closes_bundle_tasks() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut lifecycle = TaskOrderLifecycle::new();

    // build_bundle(1) constructs real tasks for epoch 1, then ConfigurationTaskRunner::new
    // fails because extra_registrations includes a loader-owned task channel.
    let err = lifecycle
        .begin_epoch(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| {
                Ok(build_full_bundle(epoch, &log, false)?
                    .with_extra_registrations(vec![config_files::registration()?]))
            },
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
    assert!(lifecycle.active().is_none());
    // Tasks built for failed epoch 1 were closed on drop.
    {
        let l = log.borrow();
        assert_eq!(l.config_clears, vec![1]);
        assert_eq!(l.data_map_clears, vec![1]);
        assert_eq!(l.enum_clears, vec![1]);
        assert_eq!(l.flag_clears, vec![1]);
    }

    // Next begin_epoch must allocate epoch 2, never reusing epoch 1.
    let e2 = lifecycle
        .begin_epoch(
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            |epoch| build_full_bundle(epoch, &log, false),
            TaskGraphPolicy::default(),
            200,
        )
        .unwrap();
    assert_eq!(e2, 2);
}

#[test]
fn failed_runner_finish_configuration_is_immutable_and_duplicate_sync_start_fails_upfront() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();

    // Duplicate SyncRegistries start fails upfront before wire dispatch.
    assert_eq!(
        runner.receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 140),
        Err(Error::State("duplicate frozen registry sync start"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);

    // Calling finish_configuration on an already-Failed runner refuses without
    // mutating runner state or original failure.
    let err = runner.finish_configuration(999_999).unwrap_err();
    assert!(matches!(err, Error::UnsupportedTask(_)));
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(
        runner.failure(),
        Some(&Error::State("duplicate frozen registry sync start"))
    );
}

#[test]
fn repeated_on_outbound_send_failed_is_noop_and_bundle_replacement_closes_prior_task() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    // Replacing an installed task on a ConfigurationTaskBundle closes the replaced task.
    let make_cfg = |epoch| {
        ConfigFileTask::new(
            epoch,
            ConfigLocality::Remote,
            TestConfigHost {
                known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.into()]),
                caps: NeoForgeServerConfigCapabilities::default(),
                log: Rc::clone(&log),
            },
            ConfigFileLimits::default(),
        )
        .unwrap()
    };
    let bundle = ConfigurationTaskBundle::new()
        .with_config_files(make_cfg(1))
        .with_config_files(make_cfg(2));
    assert_eq!(log.borrow().config_clears, vec![1]);
    drop(bundle);
    assert_eq!(log.borrow().config_clears, vec![1, 2]);

    // Calling on_outbound_send_failed on an already-Failed runner is a no-op
    // and does not re-invoke clear_flag_epoch or mutate the original failure.
    let mut runner = ConfigurationTaskRunner::new(
        3,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(3, &log, true).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner.on_outbound_send_failed();
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    let clears_after_first = log.borrow().flag_clears.clone();
    assert_eq!(clears_after_first, vec![3]);

    // Second call while already Failed must be a no-op.
    runner.on_outbound_send_failed();
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert_eq!(log.borrow().flag_clears, vec![3]);
}

#[test]
fn constructor_rejects_config_file_task_with_pre_staged_files_and_closes_it() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut pre_staged = ConfigFileTask::new(
        1,
        ConfigLocality::Remote,
        TestConfigHost {
            known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.into()]),
            caps: NeoForgeServerConfigCapabilities::default(),
            log: Rc::clone(&log),
        },
        ConfigFileLimits::default(),
    )
    .unwrap();
    pre_staged.receive(&valid_config_file_bytes()).unwrap();
    assert_eq!(pre_staged.state(), config_files::ConfigFileState::Active);
    assert_eq!(pre_staged.staged_count(), 1);

    let err = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new().with_config_files(pre_staged),
        TaskGraphPolicy::default(),
        100,
    )
    .err();
    assert_eq!(
        err,
        Some(Error::State("config file task not in initial state"))
    );
    assert_eq!(log.borrow().config_clears, vec![1]);
}

#[test]
fn failure_and_close_revoke_completed_tasks_and_finish_configuration_error_is_consistent() {
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(1, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            140,
        )
        .unwrap();
    runner
        .receive(registry_sync::COMPLETED_CHANNEL, &[], 150)
        .unwrap();
    assert_eq!(
        runner.completed_tasks(),
        &[ConfigurationTaskId::SyncRegistries]
    );

    // Step 29 proven finish gate: incomplete task graph refuses, poisons, and revokes completed_tasks.
    let active_err = runner.finish_configuration(160).unwrap_err();
    assert!(
        matches!(active_err, Error::Missing(_) | Error::State(_)),
        "expected missing/state error for incomplete task graph, got {active_err:?}"
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert!(runner.completed_tasks().is_empty());
    assert!(runner.negotiated_tasks().is_empty());

    // Calling finish_configuration while Failed returns UnsupportedTask.
    assert_eq!(
        runner.finish_configuration(170),
        Err(Error::UnsupportedTask(
            "configuration completion/play".into()
        ))
    );

    // Closing also revokes completed_tasks on a healthy runner and returns UnsupportedTask.
    let mut runner2 = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        200,
    )
    .unwrap();
    run_query_and_setup(&mut runner2, &[], 210, 220).unwrap();
    runner2
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 230)
        .unwrap();
    runner2
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            240,
        )
        .unwrap();
    runner2
        .receive(registry_sync::COMPLETED_CHANNEL, &[], 250)
        .unwrap();
    assert_eq!(
        runner2.completed_tasks(),
        &[ConfigurationTaskId::SyncRegistries]
    );
    runner2.close();
    assert_eq!(runner2.state(), TaskRunnerState::Closed);
    assert!(runner2.completed_tasks().is_empty());
    assert!(runner2.negotiated_tasks().is_empty());
    assert_eq!(
        runner2.finish_configuration(260),
        Err(Error::UnsupportedTask(
            "configuration completion/play".into()
        ))
    );
}

#[test]
fn extra_registrations_reset_task_timeout_within_epoch_lifetime_and_common_policy_is_symmetric() {
    // Symmetric policy validation: CommonVersion without CommonRegister and
    // CommonRegister without CommonVersion are both rejected.
    let mut only_version = TaskGraphPolicy::default();
    only_version
        .required_tasks
        .insert(ConfigurationTaskId::CommonVersion);
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            ConfigurationTaskBundle::new(),
            only_version,
            100,
        )
        .err(),
        Some(Error::Invalid(
            "CommonVersion and CommonRegister must be required together"
        ))
    );

    let mut only_register = TaskGraphPolicy::default();
    only_register
        .required_tasks
        .insert(ConfigurationTaskId::CommonRegister);
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            ConfigurationTaskBundle::new(),
            only_register,
            100,
        )
        .err(),
        Some(Error::Invalid(
            "CommonVersion and CommonRegister must be required together"
        ))
    );

    // Valid negotiated extra_registrations traffic resets task_timeout_ms,
    // while epoch_lifetime_ms remains an absolute ceiling.
    fn accept_any(_: &[u8]) -> Result<()> {
        Ok(())
    }
    let custom_id = Id::parse("example:custom_cfg").unwrap();
    let custom_reg = horizon_neoforge_compat::negotiation::Registration {
        phase: Phase::Configuration,
        id: custom_id.clone(),
        version: "1".into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: 64,
        receive: Some(accept_any),
        validate_send: None,
    };
    let policy = TaskGraphPolicy {
        deadlines: TaskOrderDeadlines {
            epoch_lifetime_ms: 1_000,
            task_timeout_ms: 300,
        },
        required_tasks: BTreeSet::new(),
    };
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new().with_extra_registrations(vec![custom_reg]),
        policy,
        0,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 50, 100).unwrap();

    // Custom packets every 250ms keep the epoch alive past the 300ms task_timeout_ms.
    runner.receive("example:custom_cfg", b"pkt1", 350).unwrap();
    runner.receive("example:custom_cfg", b"pkt2", 600).unwrap();
    runner.receive("example:custom_cfg", b"pkt3", 850).unwrap();
    assert_eq!(runner.state(), TaskRunnerState::Configuring);

    // Absolute epoch_lifetime_ms (1000ms from started_ms=0) still terminates.
    assert_eq!(
        runner.receive("example:custom_cfg", b"pkt4", 1_000),
        Err(Error::State("configuration epoch lifetime exceeded"))
    );
    assert_eq!(runner.state(), TaskRunnerState::Failed);
}

#[test]
fn play_phase_loader_channel_rejected_and_later_host_error_revokes_committed_configs() {
    // 1. Registering a loader-owned task channel under Phase::Play in
    // extra_registrations is rejected at construction.
    fn accept_any(_: &[u8]) -> Result<()> {
        Ok(())
    }
    let play_cfg_reg = horizon_neoforge_compat::negotiation::Registration {
        phase: Phase::Play,
        id: Id::parse(config_files::CHANNEL).unwrap(),
        version: "1".into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: 64,
        receive: Some(accept_any),
        validate_send: None,
    };
    assert_eq!(
        ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            ConfigurationTaskBundle::new().with_extra_registrations(vec![play_cfg_reg]),
            TaskGraphPolicy::default(),
            100,
        )
        .err(),
        Some(Error::Invalid(
            "loader-owned configuration task channel must be installed via task bundle"
        ))
    );

    // 2. When SyncConfig has staged files and a syntactically valid later-stage
    // payload fails host validation (e.g. mandatory data map mismatch), stage 4
    // commits before stage 5 runs and clear_epoch revokes the epoch on failure.
    let log = Rc::new(RefCell::new(SharedHostLog::default()));
    let mut runner = ConfigurationTaskRunner::new(
        2,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        build_full_bundle(2, &log, false).unwrap(),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(
        &mut runner,
        &[
            registry_sync::START_CHANNEL,
            registry_sync::SNAPSHOT_CHANNEL,
            registry_sync::COMPLETED_CHANNEL,
        ],
        110,
        120,
    )
    .unwrap();
    runner
        .receive(config_files::CHANNEL, &valid_config_file_bytes(), 130)
        .unwrap();

    // Syntactically valid KnownRegistryDataMapsPayload with an unsupported mandatory map.
    let mut inner = BTreeMap::new();
    inner.insert(Id::parse("example:unsupported_mandatory").unwrap(), true);
    let mut data_maps = BTreeMap::new();
    data_maps.insert(Id::parse("minecraft:item").unwrap(), inner);
    let bad_dm_bytes = KnownRegistryDataMapsPayload { data_maps }.encode().unwrap();
    assert!(runner
        .receive(data_maps::KNOWN_CHANNEL, &bad_dm_bytes, 140)
        .is_err());
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    // Stage 4 committed before stage 5's host handler ran, and clear_epoch revoked it.
    assert_eq!(log.borrow().config_commits.len(), 1);
    assert_eq!(log.borrow().config_clears, vec![2]);
}

#[test]
fn panicking_validate_send_in_loader_revokes_grants_and_registry_sync_panic_marker_preserved() {
    // 1. Standalone Loader::validate_configuration_send unwind cleanup.
    fn panicking_send(_: &[u8]) -> Result<()> {
        panic!("synthetic validate_send panic");
    }
    let ch = Id::parse("example:panic_send").unwrap();
    let reg = horizon_neoforge_compat::negotiation::Registration {
        phase: Phase::Configuration,
        id: ch.clone(),
        version: "1".into(),
        direction: Direction::Serverbound,
        optional: true,
        max_body: 64,
        receive: None,
        validate_send: Some(panicking_send),
    };
    let mut loader =
        horizon_neoforge_compat::loader::Loader::new(MINECRAFT, PROTOCOL, NEOFORGE, vec![reg])
            .unwrap();
    let query_reply = loader
        .receive(QUERY_CHANNEL, &ModdedQuery::default().encode().unwrap())
        .unwrap();
    let offered = ModdedQuery::decode(&query_reply[0].body).unwrap();
    let mut setup_cfg = BTreeMap::new();
    if let Some(entries) = offered.phases.get(&ConnectionProtocol::Configuration) {
        for (id, c) in entries {
            setup_cfg.insert(
                id.clone(),
                NetworkChannel {
                    id: id.clone(),
                    chosen_version: c.version.clone(),
                },
            );
        }
    }
    let mut setup_map = BTreeMap::new();
    setup_map.insert(ConnectionProtocol::Configuration, setup_cfg);
    let setup_bytes = ModdedSetup { phases: setup_map }.encode().unwrap();
    loader.receive(SETUP_CHANNEL, &setup_bytes).unwrap();
    assert_eq!(
        loader.state(),
        horizon_neoforge_compat::negotiation::State::Configuring
    );
    assert!(!loader.accepted().is_empty());

    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _ = loader.validate_configuration_send(&ch, b"hi");
    }));
    assert!(caught.is_err());
    assert_eq!(
        loader.state(),
        horizon_neoforge_compat::negotiation::State::Failed
    );
    assert!(loader.accepted().is_empty());
    assert_eq!(loader.split_grant(Phase::Configuration), SplitGrant::None);
    assert!(loader.validate_configuration_send(&ch, b"hi").is_err());

    // 2. RegistrySync panic followed by ConfigurationTaskRunner teardown
    // preserves the panic marker (failure() remains None).
    struct PanickingRegistryHost {
        supported: BTreeSet<Id>,
    }
    impl RegistrySyncHost for PanickingRegistryHost {
        type Prepared = ();
        fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
            Ok(&self.supported)
        }
        fn validate_content(&self, _: u64, _: &BTreeMap<Id, Snapshot>) -> Result<Self::Prepared> {
            panic!("synthetic registry validate panic");
        }
        fn commit_atomically(&mut self, _: u64, _: Self::Prepared) -> Result<()> {
            Ok(())
        }
    }
    let reg_task = RegistrySync::new(
        1,
        PanickingRegistryHost {
            supported: BTreeSet::from([Id::parse("minecraft:block").unwrap()]),
        },
        SyncLimits::default(),
    )
    .unwrap();
    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new().with_registry_sync(reg_task),
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();
    run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
    runner
        .receive(registry_sync::START_CHANNEL, &sync_start_bytes(), 130)
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &block_snapshot_bytes(),
            140,
        )
        .unwrap();
    let caught_sync = catch_unwind(AssertUnwindSafe(|| {
        let _ = runner.receive(registry_sync::COMPLETED_CHANNEL, &[], 150);
    }));
    assert!(caught_sync.is_err());
    assert_eq!(runner.state(), TaskRunnerState::Failed);
    assert!(runner.failure().is_none());
}

#[cfg(feature = "test-profile")]
mod test_profile_plug_activation {
    use super::*;
    use horizon_neoforge_compat::plug::{
        Channel, ChannelHandle, ChannelHandler, Outbox, Plug, Routed,
    };

    struct TestEchoHandler;
    impl ChannelHandler for TestEchoHandler {
        fn receive(
            &mut self,
            channel: &ChannelHandle,
            body: &[u8],
            outbox: &mut Outbox<'_>,
        ) -> Result<()> {
            let (&counter, text) = body.split_first().ok_or(Error::Truncated)?;
            let text = std::str::from_utf8(text).map_err(|_| Error::Utf8)?;
            let mut reply = vec![counter + 1];
            reply.extend_from_slice(format!("pong:{text}").as_bytes());
            outbox.send(channel, reply)
        }
    }

    fn make_echo_plug(optional: bool) -> (Plug, ChannelHandle) {
        let mut plug = Plug::new();
        let handle = plug
            .register(
                Channel {
                    id: id("example_mod:echo"),
                    version: "1".into(),
                    direction: Direction::Bidirectional,
                    optional,
                    max_body: 256,
                },
                Some(Box::new(TestEchoHandler)),
            )
            .unwrap();
        (plug, handle)
    }

    #[test]
    fn test_profile_finish_activates_negotiated_plug_after_stock_tasks() {
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let (plug, handle) = make_echo_plug(true);
        let bundle = build_full_bundle(1, &log, false)
            .unwrap()
            .with_extra_registrations(plug.registrations());
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
        run_all_seven_tasks(&mut runner, 130);

        let (summary, mut active) = runner
            .finish_test_profile_and_activate_plug(plug, 300)
            .unwrap();
        assert_eq!(
            summary.completed_tasks(),
            &ConfigurationTaskId::BASELINE_ORDER
        );
        assert!(active.owns("example_mod:echo"));
        assert!(active.negotiated(&handle));

        let Routed::Delivered(replies) = active.receive("example_mod:echo", b"\x01ping").unwrap()
        else {
            panic!("expected delivered echo reply");
        };
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].channel.as_str(), "example_mod:echo");
        assert_eq!(replies[0].body, b"\x02pong:ping");

        let direct = active.send(&handle, b"\x02pong:ping".to_vec()).unwrap();
        assert_eq!(direct.channel.as_str(), "example_mod:echo");
        assert_eq!(direct.body, b"\x02pong:ping");
    }

    #[test]
    fn test_profile_finish_refuses_plug_activation_when_task_graph_incomplete_or_required_channel_missing(
    ) {
        // 1. Incomplete required task refuses before activating plug.
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let (plug, _handle) = make_echo_plug(true);
        let bundle = build_full_bundle(1, &log, false)
            .unwrap()
            .with_extra_registrations(plug.registrations());
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
        // No tasks run at all -> evaluate_task_graph fails.
        assert!(runner
            .finish_test_profile_and_activate_plug(plug, 300)
            .is_err());
        assert_eq!(runner.state(), TaskRunnerState::Failed);

        // 2. A required plug channel that was not selected by setup refuses and poisons runner.
        let log2 = Rc::new(RefCell::new(SharedHostLog::default()));
        let (plug_for_query, _handle_q) = make_echo_plug(true);
        let (plug_required, _handle_req) = make_echo_plug(false);
        let bundle2 = build_full_bundle(2, &log2, false)
            .unwrap()
            .with_extra_registrations(plug_for_query.registrations());
        let mut runner2 = ConfigurationTaskRunner::new(
            2,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle2,
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner2, &["example_mod:echo"], 110, 120).unwrap();
        run_all_seven_tasks(&mut runner2, 130);
        assert!(matches!(
            runner2.finish_test_profile_and_activate_plug(plug_required, 300),
            Err(Error::Missing(_))
        ));
        assert_eq!(runner2.state(), TaskRunnerState::Failed);
    }

    #[test]
    fn production_finish_activates_plug_with_full_task_graph_and_refuses_empty_bundle() {
        // 1. Complete 4-task bundle with plug succeeds in production.
        let log = Rc::new(RefCell::new(SharedHostLog::default()));
        let (plug, handle) = make_echo_plug(true);
        let bundle = build_full_bundle(1, &log, false)
            .unwrap()
            .with_extra_registrations(plug.registrations());
        let mut runner = ConfigurationTaskRunner::new(
            1,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            bundle,
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut runner, &[], 110, 120).unwrap();
        run_all_seven_tasks(&mut runner, 130);
        let (summary, active) = runner
            .finish_configuration_and_activate_plug(plug, 300)
            .unwrap();
        assert_eq!(
            summary.completed_tasks(),
            &ConfigurationTaskId::BASELINE_ORDER
        );
        assert!(active.negotiated(&handle));

        // 2. Empty bundle (missing baseline stock host modules) MUST refuse.
        let mut empty_runner = ConfigurationTaskRunner::new(
            2,
            MINECRAFT,
            PROTOCOL,
            NEOFORGE,
            ConfigurationTaskBundle::new(),
            TaskGraphPolicy::default(),
            100,
        )
        .unwrap();
        run_query_and_setup(&mut empty_runner, &[], 110, 120).unwrap();
        assert!(matches!(
            empty_runner.finish_configuration(300),
            Err(Error::UnsupportedTask(_))
        ));
        assert_eq!(empty_runner.state(), TaskRunnerState::Failed);

        // 3. Bare Loader::finish_configuration() ALWAYS refuses.
        let mut bare_loader =
            horizon_neoforge_compat::loader::Loader::new(MINECRAFT, PROTOCOL, NEOFORGE, Vec::new())
                .unwrap();
        assert!(matches!(
            bare_loader.finish_configuration(),
            Err(Error::UnsupportedTask(_))
        ));
    }
}
