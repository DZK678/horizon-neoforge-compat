//! Integration tests for the stable reusable mod-adapter contract (`GOAL.md` Step 30, `adapter-api`).
use horizon_neoforge_compat::{
    adapter::{
        ActiveAdapterHost, AdapterBuilder, AdapterChannel, AdapterChannelHandle, AdapterFactory,
        AdapterOutbox, AdapterRegistrationSet, AdapterRouted, BaselineConstraints,
        CompletionBarrierId, ContentSurface, DeliveryOutcome, EpochContext, ModAdapter,
        ResetReason, ADAPTER_CONTRACT_VERSION, HORIZON_PIN, MAX_ADAPTER_BODY, MAX_ADAPTER_CHANNELS,
        MAX_DIAGNOSTICS, MAX_DIAGNOSTIC_DETAIL_LEN, MAX_PENDING_BARRIERS, MAX_REPLIES_PER_DELIVERY,
    },
    codec::{CommonRegister, CommonVersion, Id, Phase},
    config_files::{
        self, ConfigFileHost, ConfigFileLimits, ConfigFilePayload, ConfigFileTask,
        ConnectionLocality as ConfigLocality, NeoForgeServerConfig,
        NeoForgeServerConfigCapabilities, NEOFORGE_SERVER_CONFIG,
    },
    data_maps::{
        self, BuiltinDataMapKind, DataMapHost, DataMapKey, DataMapSyncLimits, DataMapTask,
        KnownRegistryDataMapsPayload,
    },
    extensible_enums::{
        self, ConnectionLocality as EnumLocality, EnumEntry, ExtensibleEnumData,
        ExtensibleEnumHost, HostExtensibleEnumTask, NetworkCheck,
    },
    feature_flags::{
        self, EnabledFeatureSource, FeatureFlagData, HostFeatureFlagHost, HostFlagInventoryState,
        HostFlagOffer, HostFlagProfile, HostFlagTask, ImplementationLifetime,
    },
    loader::Loader,
    modded::{
        ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel, QUERY_CHANNEL, SETUP_CHANNEL,
    },
    negotiation::Direction,
    registry::Snapshot,
    registry_sync::{
        self, FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        RegistrySyncHost, SyncLimits,
    },
    task_order::{ConfigurationTaskBundle, ConfigurationTaskRunner, TaskGraphPolicy},
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid id")
}

// ---------------------------------------------------------------------------
// Minimal stock-configuration host stubs (same 4 required stock modules used
// by Step 29's proven finish gate) so tests exercise real State::Configuring
// -> State::Play transitions without bypassing finish_configuration.
// ---------------------------------------------------------------------------

struct StubRegistryHost {
    supported: BTreeSet<Id>,
}
impl RegistrySyncHost for StubRegistryHost {
    type Prepared = BTreeMap<Id, Snapshot>;
    fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
        Ok(&self.supported)
    }
    fn validate_content(
        &self,
        _epoch: u64,
        snapshots: &BTreeMap<Id, Snapshot>,
    ) -> Result<Self::Prepared> {
        Ok(snapshots.clone())
    }
    fn commit_atomically(&mut self, _epoch: u64, _prepared: Self::Prepared) -> Result<()> {
        Ok(())
    }
}

struct StubConfigHost {
    known: BTreeSet<String>,
    caps: NeoForgeServerConfigCapabilities,
}
impl ConfigFileHost for StubConfigHost {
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
        _epoch: u64,
        _prepared: BTreeMap<String, Self::Prepared>,
    ) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _epoch: u64) {}
}

struct StubDataMapHost {
    known: BTreeMap<DataMapKey, bool>,
}
impl DataMapHost for StubDataMapHost {
    type Prepared = String;
    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>> {
        Ok(&self.known)
    }
    fn record_negotiated(&mut self, _epoch: u64, _m: &BTreeSet<DataMapKey>) -> Result<()> {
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
    fn clear_epoch(&mut self, _epoch: u64) {}
}

struct StubEnumHost {
    inv: BTreeMap<String, EnumEntry>,
}
impl ExtensibleEnumHost for StubEnumHost {
    fn local_inventory(&self, _epoch: u64) -> Result<&BTreeMap<String, EnumEntry>> {
        Ok(&self.inv)
    }
    fn commit_checked_epoch(&mut self, _epoch: u64, _remote: &ExtensibleEnumData) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _epoch: u64) {}
}

struct StubFlagHost {
    profile: HostFlagProfile,
}
impl HostFeatureFlagHost for StubFlagHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        self.profile.implementation_lifetime()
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
        self.profile.apply_verified_flags(epoch, lifetime, flags)
    }
    fn clear_flag_epoch(&mut self, epoch: u64) {
        self.profile.clear_flag_epoch(epoch);
    }
}

fn sample_enum_inv() -> BTreeMap<String, EnumEntry> {
    BTreeMap::from([(
        "net.minecraft.world.item.Rarity".to_string(),
        EnumEntry {
            network_check: NetworkCheck::Bidirectional,
            data: None,
        },
    )])
}

fn build_verified_runner(
    epoch: u64,
    extra_regs: Vec<horizon_neoforge_compat::negotiation::Registration>,
    server_config_channels: &[&str],
    server_play_channels: &[&str],
) -> ConfigurationTaskRunner {
    let reg_sync = RegistrySync::new(
        epoch,
        StubRegistryHost {
            supported: BTreeSet::from([id("minecraft:item")]),
        },
        SyncLimits::default(),
    )
    .unwrap();

    let cfg_task = ConfigFileTask::new(
        epoch,
        ConfigLocality::Remote,
        StubConfigHost {
            known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.to_string()]),
            caps: NeoForgeServerConfigCapabilities::default(),
        },
        ConfigFileLimits::default(),
    )
    .unwrap();

    let dm_key = BuiltinDataMapKind::Compostables.key().unwrap();
    let dm_task = DataMapTask::new(
        epoch,
        StubDataMapHost {
            known: BTreeMap::from([(dm_key, false)]),
        },
        DataMapSyncLimits::default(),
    )
    .unwrap();

    let enum_task = HostExtensibleEnumTask::new(
        epoch,
        EnumLocality::Remote,
        StubEnumHost {
            inv: sample_enum_inv(),
        },
    )
    .unwrap();

    let lifetime =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "adapter-api-test", epoch)
            .unwrap();
    let profile = HostFlagProfile::restricted_empty(lifetime.clone());
    let HostFlagOffer::Active(flag_task) =
        HostFlagTask::try_open(epoch, StubFlagHost { profile }, lifetime).unwrap()
    else {
        panic!("expected active host flag task");
    };

    let bundle = ConfigurationTaskBundle::new()
        .with_registry_sync(reg_sync)
        .with_config_files(cfg_task)
        .with_data_maps(dm_task)
        .with_extensible_enums(enum_task)
        .with_feature_flags(flag_task)
        .with_extra_registrations(extra_regs);

    let mut runner = ConfigurationTaskRunner::new(
        epoch,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        bundle,
        TaskGraphPolicy::default(),
        100,
    )
    .unwrap();

    let q_out = runner
        .receive(
            QUERY_CHANNEL,
            &ModdedQuery {
                phases: BTreeMap::new(),
            }
            .encode()
            .unwrap(),
            110,
        )
        .unwrap();
    let decoded = ModdedQuery::decode(&q_out[0].body).unwrap();
    let allow_cfg: BTreeSet<&str> = server_config_channels.iter().copied().collect();
    let allow_play: BTreeSet<&str> = server_play_channels.iter().copied().collect();
    let mut phases: BTreeMap<ConnectionProtocol, BTreeMap<Id, NetworkChannel>> = BTreeMap::new();
    for (proto, components) in decoded.phases {
        let mut selected = BTreeMap::new();
        for (channel_id, comp) in components {
            let is_stock = channel_id.as_str().starts_with("neoforge:");
            let keep = match proto {
                ConnectionProtocol::Configuration => {
                    is_stock || allow_cfg.contains(channel_id.as_str())
                }
                ConnectionProtocol::Play => is_stock || allow_play.contains(channel_id.as_str()),
                _ => false,
            };
            if keep {
                selected.insert(
                    channel_id,
                    NetworkChannel {
                        id: comp.id,
                        chosen_version: comp.version,
                    },
                );
            }
        }
        phases.insert(proto, selected);
    }
    runner
        .receive(
            SETUP_CHANNEL,
            &ModdedSetup { phases }.encode().unwrap(),
            120,
        )
        .unwrap();
    runner
}

fn complete_all_stock_tasks(runner: &mut ConfigurationTaskRunner) {
    runner
        .receive(
            registry_sync::START_CHANNEL,
            &FrozenRegistrySyncStartPayload {
                to_access: vec![id("minecraft:item")],
            }
            .encode()
            .unwrap(),
            130,
        )
        .unwrap();
    let snap = Snapshot {
        registry: id("minecraft:item"),
        ids: BTreeMap::from([(0, id("minecraft:air"))]),
        aliases: BTreeMap::new(),
    };
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &snap.encode().unwrap(),
            140,
        )
        .unwrap();
    runner
        .receive(
            registry_sync::COMPLETED_CHANNEL,
            &FrozenRegistrySyncCompletedPayload.encode(),
            150,
        )
        .unwrap();
    runner
        .receive(
            "c:version",
            &CommonVersion { versions: vec![1] }.encode().unwrap(),
            160,
        )
        .unwrap();
    runner
        .receive(
            "c:register",
            &CommonRegister {
                version: 1,
                phase: Phase::Play,
                channels: BTreeSet::new(),
            }
            .encode()
            .unwrap(),
            170,
        )
        .unwrap();
    runner
        .receive(
            config_files::CHANNEL,
            &ConfigFilePayload {
                file_name: NEOFORGE_SERVER_CONFIG.into(),
                contents: b"fullBoundingBoxLadders = false
removeErroringEntities = false
"
                .to_vec(),
            }
            .encode()
            .unwrap(),
            180,
        )
        .unwrap();
    let dm_key = BuiltinDataMapKind::Compostables.key().unwrap();
    let mut dm_inner = BTreeMap::new();
    dm_inner.insert(dm_key.id, false);
    let mut dm_map = BTreeMap::new();
    dm_map.insert(dm_key.registry, dm_inner);
    runner
        .receive(
            data_maps::KNOWN_CHANNEL,
            &KnownRegistryDataMapsPayload { data_maps: dm_map }
                .encode()
                .unwrap(),
            190,
        )
        .unwrap();
    runner
        .receive(
            extensible_enums::DATA_CHANNEL,
            &ExtensibleEnumData {
                entries: sample_enum_inv(),
            }
            .encode()
            .unwrap(),
            200,
        )
        .unwrap();
    runner
        .observe_enabled_features(
            EnabledFeatureSource::PeerUpdateEnabledFeatures,
            &BTreeSet::from([id("minecraft:vanilla")]),
            205,
        )
        .unwrap();
    runner
        .receive(
            feature_flags::DATA_CHANNEL,
            &FeatureFlagData {
                modded_flags: BTreeSet::new(),
            }
            .encode()
            .unwrap(),
            210,
        )
        .unwrap();
}

// ---------------------------------------------------------------------------
// Test adapter with per-connection state, config + play routing, and barriers
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Trace {
    config_ready_epochs: Vec<u64>,
    play_enter_epochs: Vec<u64>,
    resets: Vec<(u64, ResetReason)>,
    config_bodies: Vec<Vec<u8>>,
    play_bodies: Vec<Vec<u8>>,
    last_barrier: Option<CompletionBarrierId>,
}

struct DemoAdapter {
    epoch: u64,
    trace: Arc<Mutex<Trace>>,
    cfg_ch: AdapterChannelHandle,
    play_ch: AdapterChannelHandle,
    defer_config: bool,
    fail_on_play_body: bool,
    spam_replies: bool,
}

impl ModAdapter for DemoAdapter {
    fn on_configuration_ready(&mut self, ctx: &EpochContext) -> Result<()> {
        assert_eq!(ctx.epoch, self.epoch);
        self.trace
            .lock()
            .unwrap()
            .config_ready_epochs
            .push(ctx.epoch);
        Ok(())
    }

    fn on_configuration_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        body: &[u8],
        outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        self.trace.lock().unwrap().config_bodies.push(body.to_vec());
        if self.defer_config {
            let barrier = outbox.begin_barrier()?;
            self.trace.lock().unwrap().last_barrier = Some(barrier);
            return Ok(DeliveryOutcome::Pending(barrier));
        }
        outbox.send(channel, b"cfg-ack".to_vec())?;
        Ok(DeliveryOutcome::Complete)
    }

    fn on_play_enter(&mut self, ctx: &EpochContext) -> Result<()> {
        assert_eq!(ctx.epoch, self.epoch);
        self.trace.lock().unwrap().play_enter_epochs.push(ctx.epoch);
        Ok(())
    }

    fn on_play_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        body: &[u8],
        outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        self.trace.lock().unwrap().play_bodies.push(body.to_vec());
        if self.fail_on_play_body {
            return Err(Error::Handler(
                "intentional play error\nwith control\tchars".into(),
            ));
        }
        if self.spam_replies {
            for _ in 0..=MAX_REPLIES_PER_DELIVERY {
                outbox.send(channel, b"x".to_vec())?;
            }
        } else {
            let mut reply = b"play:".to_vec();
            reply.extend_from_slice(body);
            outbox.send(&self.play_ch, reply)?;
        }
        let _ = &self.cfg_ch;
        Ok(DeliveryOutcome::Complete)
    }

    fn on_reset(&mut self, reason: ResetReason) {
        self.trace.lock().unwrap().resets.push((self.epoch, reason));
    }
}

struct DemoFactory {
    trace: Arc<Mutex<Trace>>,
    defer_config: bool,
    fail_on_play_body: bool,
    spam_replies: bool,
    optional_play: bool,
}

impl AdapterFactory for DemoFactory {
    fn create_epoch(&self, epoch: u64) -> Result<AdapterRegistrationSet> {
        let mut builder = AdapterBuilder::new();
        let cfg_ch = builder.register(AdapterChannel {
            phase: Phase::Configuration,
            id: id("demo_ext:cfg"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 256,
        })?;
        let play_ch = builder.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo_ext:play"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: self.optional_play,
            max_body: 256,
        })?;
        Ok(builder.build(Box::new(DemoAdapter {
            epoch,
            trace: self.trace.clone(),
            cfg_ch,
            play_ch,
            defer_config: self.defer_config,
            fail_on_play_body: self.fail_on_play_body,
            spam_replies: self.spam_replies,
        })))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn baseline_and_content_surface_constraints_are_exact() {
    let pin = BaselineConstraints::pinned();
    assert_eq!(pin.contract_version, ADAPTER_CONTRACT_VERSION);
    assert_eq!(pin.minecraft, MINECRAFT);
    assert_eq!(pin.protocol, PROTOCOL);
    assert_eq!(pin.neoforge, NEOFORGE);
    assert_eq!(pin.horizon_pin, HORIZON_PIN);

    BaselineConstraints::verify_target("1.21.1", 767, "21.1.248").unwrap();
    assert!(matches!(
        BaselineConstraints::verify_target("1.21.1", 767, "21.1.249"),
        Err(Error::UnsupportedBaseline { .. })
    ));

    for supported in [
        ContentSurface::NeoForgeCustomPayload,
        ContentSurface::NeoForgeSplitOptIn,
        ContentSurface::StockConfigurationTasks,
        ContentSurface::ItemsAndComponents,
        ContentSurface::BlocksStatesChunks,
        ContentSurface::EntitiesAndSerializers,
        ContentSurface::RecipesTagsMenus,
        ContentSurface::ResourceSemantics,
    ] {
        assert!(supported.is_supported());
        assert!(supported.rejection_reason().is_none());
        BaselineConstraints::require_supported(supported).unwrap();
    }

    for rejected in [
        ContentSurface::FabricSinytraNetworking,
        ContentSurface::SimpleVoiceChatUdp,
        ContentSurface::CustomConfigurationTasks,
        ContentSurface::ServerSideHelperMod,
        ContentSurface::OtherNeoForgeVersions,
        ContentSurface::VanillaFallback,
    ] {
        assert!(!rejected.is_supported());
        assert!(rejected.rejection_reason().is_some());
        assert!(matches!(
            BaselineConstraints::require_supported(rejected),
            Err(Error::UnsupportedTask(_))
        ));
    }
}

#[test]
fn registration_validation_and_budgets_fail_closed() {
    let mut b = AdapterBuilder::new();
    for reserved in ["minecraft:x", "neoforge:x", "c:x", "horizon:x"] {
        assert!(matches!(
            b.register(AdapterChannel {
                phase: Phase::Play,
                id: id(reserved),
                version: "1".into(),
                direction: Direction::Bidirectional,
                optional: true,
                max_body: 64,
            }),
            Err(Error::Invalid(_))
        ));
    }
    // Untrimmed or empty version rejected.
    assert!(matches!(
        b.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo:v"),
            version: " 1 ".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 64,
        }),
        Err(Error::Invalid(_))
    ));
    // Zero or oversized body rejected.
    assert!(matches!(
        b.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo:z"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 0,
        }),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        b.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo:big"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: MAX_ADAPTER_BODY + 1,
        }),
        Err(Error::Limit(_))
    ));

    // Same id allowed across Configuration and Play, duplicate in same phase refused.
    b.register(AdapterChannel {
        phase: Phase::Configuration,
        id: id("demo:shared"),
        version: "1".into(),
        direction: Direction::Bidirectional,
        optional: true,
        max_body: 64,
    })
    .unwrap();
    b.register(AdapterChannel {
        phase: Phase::Play,
        id: id("demo:shared"),
        version: "1".into(),
        direction: Direction::Bidirectional,
        optional: true,
        max_body: 64,
    })
    .unwrap();
    assert!(matches!(
        b.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo:shared"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 64,
        }),
        Err(Error::Duplicate(_))
    ));

    // Channel count budget enforced.
    let mut full = AdapterBuilder::new();
    for i in 0..MAX_ADAPTER_CHANNELS {
        full.register(AdapterChannel {
            phase: Phase::Play,
            id: id(&format!("demo:ch{i}")),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 64,
        })
        .unwrap();
    }
    assert!(matches!(
        full.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo:overflow"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 64,
        }),
        Err(Error::Limit(_))
    ));
}

#[test]
fn end_to_end_config_and_play_routing_with_barrier_and_epoch_reset() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace: trace.clone(),
        defer_config: true,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: false,
    };

    let reg_set = factory.create_epoch(1).unwrap();
    let mut runner = build_verified_runner(
        1,
        reg_set.registrations(),
        &["demo_ext:cfg"],
        &["demo_ext:play"],
    );

    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), 1, [0x42; 32]).unwrap();
    assert_eq!(host.epoch(), 1);
    assert!(host.is_active());
    assert!(!host.is_in_play());

    // Unowned channel is left to host routing.
    assert_eq!(
        host.receive_configuration(&mut runner, "other_mod:msg", b"hi", 122)
            .unwrap(),
        AdapterRouted::NotAdapter
    );

    // Owned configuration channel defers via async completion barrier.
    let routed = host
        .receive_configuration(&mut runner, "demo_ext:cfg", b"hello-cfg", 125)
        .unwrap();
    let barrier = match routed {
        AdapterRouted::Delivered {
            replies,
            outcome: DeliveryOutcome::Pending(barrier),
        } => {
            assert!(replies.is_empty());
            barrier
        }
        other => panic!("expected pending barrier, got {other:?}"),
    };
    assert_eq!(host.pending_barriers(), 1);

    // Complete all 4 stock tasks, then resolve the configuration barrier BEFORE
    // committing Play on the runner.
    complete_all_stock_tasks(&mut runner);

    let mut b_tmp = AdapterBuilder::new();
    let cfg_handle = b_tmp
        .register(AdapterChannel {
            phase: Phase::Configuration,
            id: id("demo_ext:cfg"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 256,
        })
        .unwrap();
    let play_handle = b_tmp
        .register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo_ext:play"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 256,
        })
        .unwrap();

    let deferred = host
        .complete_configuration_barrier(
            &mut runner,
            barrier,
            Ok(vec![(cfg_handle.clone(), b"cfg-done".to_vec())]),
        )
        .unwrap();
    assert_eq!(deferred.len(), 1);
    assert_eq!(deferred[0].channel, id("demo_ext:cfg"));
    assert_eq!(deferred[0].body, b"cfg-done");
    assert_eq!(host.pending_barriers(), 0);

    // Verified production finish gate transitions Loader to Play, then enter_play succeeds.
    runner.finish_configuration(250).unwrap();
    host.enter_play(runner.loader()).unwrap();
    assert!(host.is_in_play());
    assert!(host.negotiated(&play_handle));

    // Play payload delivers synchronously with reply.
    let play_routed = host.receive_play("demo_ext:play", b"ping").unwrap();
    match play_routed {
        AdapterRouted::Delivered { replies, outcome } => {
            assert_eq!(outcome, DeliveryOutcome::Complete);
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].body, b"play:ping");
        }
        other => panic!("expected delivered play payload, got {other:?}"),
    }

    // Mod-initiated play send works; wrong-phase handle is refused without poisoning.
    let out = host
        .send_play(&play_handle, b"client-msg".to_vec())
        .unwrap();
    assert_eq!(out.body, b"client-msg");
    assert!(matches!(
        host.send_play(&cfg_handle, b"wrong".to_vec()),
        Err(Error::State(_))
    ));
    assert!(host.is_active());

    // Reconfiguration resets epoch cleanly and wipes negotiated grants.
    host.reset(ResetReason::Reconfiguration);
    assert!(!host.is_active());
    assert!(!host.negotiated(&play_handle));
    assert!(matches!(
        host.receive_play("demo_ext:play", b"stale"),
        Err(Error::State(_))
    ));

    let t = trace.lock().unwrap();
    assert_eq!(t.config_ready_epochs, vec![1]);
    assert_eq!(t.play_enter_epochs, vec![1]);
    assert_eq!(t.resets, vec![(1, ResetReason::Reconfiguration)]);
}

#[test]
fn unnegotiated_optional_channel_send_refuses_but_receive_poisons_epoch() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace: trace.clone(),
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };
    let reg_set = factory.create_epoch(2).unwrap();
    // Server selects config channel only, omitting optional play channel.
    let mut runner = build_verified_runner(2, reg_set.registrations(), &["demo_ext:cfg"], &[]);
    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), 2, [0x42; 32]).unwrap();
    complete_all_stock_tasks(&mut runner);
    runner.finish_configuration(250).unwrap();
    host.enter_play(runner.loader()).unwrap();

    let mut b_tmp = AdapterBuilder::new();
    let play_handle = b_tmp
        .register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo_ext:play"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: true,
            max_body: 256,
        })
        .unwrap();

    // Send on unnegotiated optional channel refuses without poisoning epoch.
    assert!(matches!(
        host.send_play(&play_handle, b"nope".to_vec()),
        Err(Error::UnsupportedTask(_))
    ));
    assert!(host.is_active());

    // Receiving on an unnegotiated registered channel fails closed and poisons epoch.
    assert!(matches!(
        host.receive_play("demo_ext:play", b"unexpected"),
        Err(Error::UnsupportedTask(_))
    ));
    assert!(!host.is_active());
    assert_eq!(
        trace.lock().unwrap().resets,
        vec![(2, ResetReason::ProtocolError)]
    );
}

#[test]
fn barrier_failure_and_handler_error_record_sanitized_diagnostics_and_reset() {
    // 1. Barrier failure triggers ResetReason::BarrierFailed.
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace: trace.clone(),
        defer_config: true,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };
    let reg_set = factory.create_epoch(3).unwrap();
    let mut runner = build_verified_runner(3, reg_set.registrations(), &["demo_ext:cfg"], &[]);
    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), 3, [0x42; 32]).unwrap();
    let barrier = match host
        .receive_configuration(&mut runner, "demo_ext:cfg", b"x", 125)
        .unwrap()
    {
        AdapterRouted::Delivered {
            outcome: DeliveryOutcome::Pending(b),
            ..
        } => b,
        _ => panic!("expected pending"),
    };
    assert!(host
        .complete_configuration_barrier(
            &mut runner,
            barrier,
            Err(Error::Missing("async item mapping".into())),
        )
        .is_err());
    assert!(!host.is_active());
    assert_eq!(
        runner.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Failed
    );
    assert_eq!(host.pending_barriers(), 0);
    assert_eq!(
        trace.lock().unwrap().resets,
        vec![(3, ResetReason::BarrierFailed)]
    );

    // 2. Handler error sanitizes control characters in diagnostics and resets.
    let trace2 = Arc::new(Mutex::new(Trace::default()));
    let factory2 = DemoFactory {
        trace: trace2.clone(),
        defer_config: false,
        fail_on_play_body: true,
        spam_replies: false,
        optional_play: false,
    };
    let reg_set2 = factory2.create_epoch(4).unwrap();
    let mut runner2 = build_verified_runner(
        4,
        reg_set2.registrations(),
        &["demo_ext:cfg"],
        &["demo_ext:play"],
    );
    let mut host2 =
        ActiveAdapterHost::activate_configuration(reg_set2, runner2.loader(), 4, [0x42; 32])
            .unwrap();
    complete_all_stock_tasks(&mut runner2);
    runner2.finish_configuration(250).unwrap();
    host2.enter_play(runner2.loader()).unwrap();

    assert!(host2.receive_play("demo_ext:play", b"boom").is_err());
    assert!(!host2.is_active());
    let diag = host2
        .diagnostics()
        .iter()
        .find(|d| d.code == "handler_error")
        .expect("handler_error diagnostic recorded");
    assert_eq!(diag.phase, Phase::Play);
    assert_eq!(diag.channel, Some(id("demo_ext:play")));
    assert!(!diag.detail.chars().any(|c| c.is_control()));
    assert!(diag.detail.len() <= MAX_DIAGNOSTIC_DETAIL_LEN);
    assert!(host2.diagnostics().len() <= MAX_DIAGNOSTICS);
}

#[test]
fn reply_and_barrier_budgets_are_enforced() {
    // 1. MAX_REPLIES_PER_DELIVERY enforced.
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace,
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: true,
        optional_play: false,
    };
    let reg_set = factory.create_epoch(5).unwrap();
    let mut runner = build_verified_runner(
        5,
        reg_set.registrations(),
        &["demo_ext:cfg"],
        &["demo_ext:play"],
    );
    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), 5, [0x42; 32]).unwrap();
    complete_all_stock_tasks(&mut runner);
    runner.finish_configuration(250).unwrap();
    host.enter_play(runner.loader()).unwrap();
    assert!(matches!(
        host.receive_play("demo_ext:play", b"spam"),
        Err(Error::Limit(_))
    ));
    assert!(!host.is_active());

    // 2. MAX_PENDING_BARRIERS enforced.
    let trace2 = Arc::new(Mutex::new(Trace::default()));
    let factory2 = DemoFactory {
        trace: trace2,
        defer_config: true,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };
    let reg_set2 = factory2.create_epoch(6).unwrap();
    let mut runner2 = build_verified_runner(6, reg_set2.registrations(), &["demo_ext:cfg"], &[]);
    let mut host2 =
        ActiveAdapterHost::activate_configuration(reg_set2, runner2.loader(), 6, [0x42; 32])
            .unwrap();
    for i in 0..MAX_PENDING_BARRIERS {
        host2
            .receive_configuration(&mut runner2, "demo_ext:cfg", b"b", 125 + i as u64)
            .unwrap();
    }
    assert_eq!(host2.pending_barriers(), MAX_PENDING_BARRIERS);
    assert!(matches!(
        host2.receive_configuration(&mut runner2, "demo_ext:cfg", b"overflow", 200),
        Err(Error::Limit(_))
    ));
    assert!(!host2.is_active());
    assert_eq!(host2.pending_barriers(), 0);
}

#[test]
fn bare_loader_cannot_enter_play_through_adapter_host() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace,
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };
    let reg_set = factory.create_epoch(7).unwrap();
    let bare = Loader::new(MINECRAFT, PROTOCOL, NEOFORGE, reg_set.registrations()).unwrap();
    assert!(matches!(
        ActiveAdapterHost::activate_configuration(reg_set, &bare, 7, [0x42; 32]),
        Err(Error::State(_))
    ));
}

#[test]
fn enter_play_rejects_different_loader_instance() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace,
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: false,
    };

    let reg_set1 = factory.create_epoch(10).unwrap();
    let mut runner1 = build_verified_runner(
        10,
        reg_set1.registrations(),
        &["demo_ext:cfg"],
        &["demo_ext:play"],
    );
    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set1, runner1.loader(), 10, [0x42; 32])
            .unwrap();

    // Build and finish a separate Loader/runner with identical channels.
    let reg_set2 = factory.create_epoch(11).unwrap();
    let mut runner2 = build_verified_runner(
        11,
        reg_set2.registrations(),
        &["demo_ext:cfg"],
        &["demo_ext:play"],
    );
    complete_all_stock_tasks(&mut runner2);
    runner2.finish_configuration(250).unwrap();

    // Passing the other Loader instance must be refused.
    assert!(matches!(
        host.enter_play(runner2.loader()),
        Err(Error::State(_))
    ));
    assert!(!host.is_in_play());

    // Finishing the bound runner1 allows enter_play to succeed.
    complete_all_stock_tasks(&mut runner1);
    runner1.finish_configuration(250).unwrap();
    host.enter_play(runner1.loader()).unwrap();
    assert!(host.is_in_play());
}

#[test]
fn cross_host_barrier_id_cannot_consume_replacement_host_barrier() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace,
        defer_config: true,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };

    let reg1 = factory.create_epoch(20).unwrap();
    let mut runner1 = build_verified_runner(20, reg1.registrations(), &["demo_ext:cfg"], &[]);
    let mut host1 =
        ActiveAdapterHost::activate_configuration(reg1, runner1.loader(), 20, [0x42; 32]).unwrap();
    let b1 = match host1
        .receive_configuration(&mut runner1, "demo_ext:cfg", b"one", 125)
        .unwrap()
    {
        AdapterRouted::Delivered {
            outcome: DeliveryOutcome::Pending(id),
            ..
        } => id,
        other => panic!("expected pending barrier, got {other:?}"),
    };
    host1.reset(ResetReason::Reconfiguration);

    // Replacement host also starts its per-host sequence at 1.
    let reg2 = factory.create_epoch(21).unwrap();
    let mut runner2 = build_verified_runner(21, reg2.registrations(), &["demo_ext:cfg"], &[]);
    let mut host2 =
        ActiveAdapterHost::activate_configuration(reg2, runner2.loader(), 21, [0x42; 32]).unwrap();
    let b2 = match host2
        .receive_configuration(&mut runner2, "demo_ext:cfg", b"two", 125)
        .unwrap()
    {
        AdapterRouted::Delivered {
            outcome: DeliveryOutcome::Pending(id),
            ..
        } => id,
        other => panic!("expected pending barrier, got {other:?}"),
    };
    assert_eq!(b1.raw(), 1);
    assert_eq!(b2.raw(), 1);
    assert_ne!(b1, b2);

    // Stale barrier from host1 must be rejected without consuming or poisoning host2.
    assert!(matches!(
        host2.complete_configuration_barrier(&mut runner2, b1, Ok(Vec::new())),
        Err(Error::Missing(_))
    ));
    assert!(host2.is_active());
    assert_eq!(host2.pending_barriers(), 1);

    // host2's own barrier still resolves cleanly.
    host2
        .complete_configuration_barrier(&mut runner2, b2, Ok(Vec::new()))
        .unwrap();
    assert_eq!(host2.pending_barriers(), 0);
}

#[test]
fn configuration_routing_rejects_interleaving_during_active_stock_task() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let factory = DemoFactory {
        trace: Arc::clone(&trace),
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };
    let reg_set = factory.create_epoch(30).unwrap();
    let mut runner = build_verified_runner(30, reg_set.registrations(), &["demo_ext:cfg"], &[]);
    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), 30, [0x42; 32])
            .unwrap();

    // Start multi-packet SyncRegistries stock task so runner.in_progress is active.
    runner
        .receive(
            registry_sync::START_CHANNEL,
            &FrozenRegistrySyncStartPayload {
                to_access: vec![id("minecraft:item")],
            }
            .encode()
            .unwrap(),
            130,
        )
        .unwrap();

    // Adapter configuration payload must be rejected before invoking the adapter callback.
    let err = host
        .receive_configuration(&mut runner, "demo_ext:cfg", b"interleaved", 135)
        .unwrap_err();
    assert!(
        matches!(err, Error::State(_)),
        "expected State error, got {err:?}"
    );
    assert!(!host.is_active());
    assert_eq!(
        runner.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Failed
    );
    assert!(
        trace.lock().unwrap().config_bodies.is_empty(),
        "adapter callback must not run when runner admission rejects payload"
    );
    assert!(host
        .diagnostics()
        .iter()
        .any(|d| d.code == "runner_admission_rejected"));
}

#[test]
fn configuration_routing_enforces_loader_cumulative_epoch_budget_and_runner_binding() {
    let factory = DemoFactory {
        trace: Arc::new(Mutex::new(Trace::default())),
        defer_config: false,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };

    // 1. Wrong runner (different Loader instance) is rejected fail-closed.
    let reg_a = factory.create_epoch(31).unwrap();
    let runner_a = build_verified_runner(31, reg_a.registrations(), &["demo_ext:cfg"], &[]);
    let mut host_a =
        ActiveAdapterHost::activate_configuration(reg_a, runner_a.loader(), 31, [0x42; 32])
            .unwrap();

    let reg_b = factory.create_epoch(32).unwrap();
    let mut runner_b = build_verified_runner(32, reg_b.registrations(), &["demo_ext:cfg"], &[]);
    assert!(matches!(
        host_a.receive_configuration(&mut runner_b, "demo_ext:cfg", b"wrong-runner", 130),
        Err(Error::State(_))
    ));
    assert!(!host_a.is_active());

    // 2. Cumulative Loader epoch message limit is enforced across adapter configuration traffic.
    let reg_c = factory.create_epoch(33).unwrap();
    let mut runner_c = build_verified_runner(33, reg_c.registrations(), &["demo_ext:cfg"], &[]);
    let mut host_c =
        ActiveAdapterHost::activate_configuration(reg_c, runner_c.loader(), 33, [0x42; 32])
            .unwrap();
    let mut hit_limit = false;
    for _ in 0..8_200u64 {
        match host_c.receive_configuration(&mut runner_c, "demo_ext:cfg", b"ok", 130) {
            Ok(_) => {}
            Err(Error::Limit(_)) => {
                hit_limit = true;
                break;
            }
            Err(other) => panic!("expected Limit error, got {other:?}"),
        }
    }
    assert!(
        hit_limit,
        "expected Loader cumulative epoch message budget to trigger"
    );
    assert!(!host_c.is_active());
    assert_eq!(
        runner_c.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Failed
    );
}

#[test]
fn configuration_barrier_refuses_after_play_commit_and_unowned_channel_skips_runner_check() {
    let factory = DemoFactory {
        trace: Arc::new(Mutex::new(Trace::default())),
        defer_config: true,
        fail_on_play_body: false,
        spam_replies: false,
        optional_play: true,
    };

    // 1. Unowned channel returns NotAdapter even if a different runner is passed,
    //    without resetting the host or poisoning either runner.
    let reg1 = factory.create_epoch(40).unwrap();
    let mut runner1 = build_verified_runner(40, reg1.registrations(), &["demo_ext:cfg"], &[]);
    let mut host1 =
        ActiveAdapterHost::activate_configuration(reg1, runner1.loader(), 40, [0x42; 32]).unwrap();

    let reg2 = factory.create_epoch(41).unwrap();
    let mut runner2 = build_verified_runner(41, reg2.registrations(), &["demo_ext:cfg"], &[]);
    assert_eq!(
        host1
            .receive_configuration(&mut runner2, "other_mod:msg", b"hi", 122)
            .unwrap(),
        AdapterRouted::NotAdapter
    );
    assert!(host1.is_active());
    assert_eq!(
        runner1.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Configuring
    );
    assert_eq!(
        runner2.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Configuring
    );

    // 2. If runner finishes Play while a configuration barrier is still pending:
    //    - enter_play refuses because a barrier is pending, AND
    //    - complete_configuration_barrier refuses to emit configuration replies
    //      after Loader has already committed Play.
    let barrier = match host1
        .receive_configuration(&mut runner1, "demo_ext:cfg", b"defer", 125)
        .unwrap()
    {
        AdapterRouted::Delivered {
            outcome: DeliveryOutcome::Pending(id),
            ..
        } => id,
        other => panic!("expected pending barrier, got {other:?}"),
    };
    complete_all_stock_tasks(&mut runner1);
    runner1.finish_configuration(250).unwrap();

    assert!(matches!(
        host1.enter_play(runner1.loader()),
        Err(Error::State(_))
    ));
    assert!(!host1.is_in_play());

    assert!(matches!(
        host1.complete_configuration_barrier(&mut runner1, barrier, Ok(Vec::new())),
        Err(Error::State(_))
    ));
    assert!(!host1.is_active());
}
