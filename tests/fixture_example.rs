//! Regression test exercising the minimal reusable extension example
//! (`GOAL.md` Step 30, `fixture-example`), including negative fail-closed cases.
use horizon_neoforge_compat::{
    adapter::{
        ActiveAdapterHost, AdapterBuilder, AdapterChannel, AdapterChannelHandle, AdapterOutbox,
        AdapterRouted, DeliveryOutcome, EpochContext, ModAdapter, ResetReason,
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
    modded::{
        ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel, QUERY_CHANNEL, SETUP_CHANNEL,
    },
    negotiation::Direction,
    registry::{RegistryMap, Snapshot},
    registry_sync::{
        self, FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        RegistrySyncHost, SyncLimits,
    },
    task_order::{ConfigurationTaskBundle, ConfigurationTaskRunner, TaskGraphPolicy},
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::{BTreeMap, BTreeSet};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid id")
}

struct ContentFixtureAdapter {
    cfg_ch: AdapterChannelHandle,
    play_ch: AdapterChannelHandle,
    local_items: BTreeMap<Id, u32>,
    item_map: Option<RegistryMap>,
}

impl ModAdapter for ContentFixtureAdapter {
    fn on_configuration_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        body: &[u8],
        _outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        if channel != &self.cfg_ch {
            return Err(Error::UnsupportedTask(channel.id().to_string()));
        }
        let snapshot = Snapshot::decode(body)?;
        self.item_map = Some(RegistryMap::build(&snapshot, &self.local_items)?);
        Ok(DeliveryOutcome::Complete)
    }

    fn on_play_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        body: &[u8],
        outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        if channel != &self.play_ch {
            return Err(Error::UnsupportedTask(channel.id().to_string()));
        }
        if body.len() != 4 {
            return Err(Error::Invalid("expected 4-byte i32"));
        }
        let server_id = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let map = self
            .item_map
            .as_ref()
            .ok_or(Error::State("item map not committed"))?;
        let local_id = map.to_local(server_id)?;
        let echoed = map.to_server(local_id)?;
        outbox.send(channel, echoed.to_be_bytes().to_vec())?;
        Ok(DeliveryOutcome::Complete)
    }

    fn on_reset(&mut self, _reason: ResetReason) {
        self.item_map = None;
    }
}

struct RHost(BTreeSet<Id>);
impl RegistrySyncHost for RHost {
    type Prepared = BTreeMap<Id, Snapshot>;
    fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
        Ok(&self.0)
    }
    fn validate_content(&self, _: u64, s: &BTreeMap<Id, Snapshot>) -> Result<Self::Prepared> {
        Ok(s.clone())
    }
    fn commit_atomically(&mut self, _: u64, _: Self::Prepared) -> Result<()> {
        Ok(())
    }
}

struct CHost(BTreeSet<String>);
impl ConfigFileHost for CHost {
    type Prepared = NeoForgeServerConfig;
    fn known_files(&self) -> Result<&BTreeSet<String>> {
        Ok(&self.0)
    }
    fn validate_config(&self, _: u64, n: &str, b: &[u8]) -> Result<Self::Prepared> {
        if n != NEOFORGE_SERVER_CONFIG {
            return Err(Error::UnsupportedTask(n.into()));
        }
        let p = NeoForgeServerConfig::parse_toml(b)?;
        p.enforce(NeoForgeServerConfigCapabilities::default())?;
        Ok(p)
    }
    fn commit_atomically(&mut self, _: u64, _: BTreeMap<String, Self::Prepared>) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _: u64) {}
}

struct DHost(BTreeMap<DataMapKey, bool>);
impl DataMapHost for DHost {
    type Prepared = String;
    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>> {
        Ok(&self.0)
    }
    fn record_negotiated(&mut self, _: u64, _: &BTreeSet<DataMapKey>) -> Result<()> {
        Ok(())
    }
    fn validate_entry(&self, _: u64, _: &Id, _: &Id, _: &Id, j: &str) -> Result<Self::Prepared> {
        Ok(j.to_string())
    }
    fn commit_registry_atomically(
        &mut self,
        _: u64,
        _: Id,
        _: BTreeMap<Id, BTreeMap<Id, Self::Prepared>>,
    ) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _: u64) {}
}

struct EHost(BTreeMap<String, EnumEntry>);
impl ExtensibleEnumHost for EHost {
    fn local_inventory(&self, _: u64) -> Result<&BTreeMap<String, EnumEntry>> {
        Ok(&self.0)
    }
    fn commit_checked_epoch(&mut self, _: u64, _: &ExtensibleEnumData) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _: u64) {}
}

struct FHost(HostFlagProfile);
impl HostFeatureFlagHost for FHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        self.0.implementation_lifetime()
    }
    fn flag_inventory(&self) -> HostFlagInventoryState {
        self.0.flag_inventory()
    }
    fn enforce_empty_restriction(&self, l: &ImplementationLifetime) -> Result<()> {
        self.0.enforce_empty_restriction(l)
    }
    fn enforce_modded_flag(&self, l: &ImplementationLifetime, f: &Id) -> Result<()> {
        self.0.enforce_modded_flag(l, f)
    }
    fn apply_verified_flags(
        &mut self,
        e: u64,
        l: &ImplementationLifetime,
        f: &BTreeSet<Id>,
    ) -> Result<()> {
        self.0.apply_verified_flags(e, l, f)
    }
    fn clear_flag_epoch(&mut self, e: u64) {
        self.0.clear_flag_epoch(e);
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

fn setup_from_query_reply(query_reply: &[u8]) -> Vec<u8> {
    let decoded = ModdedQuery::decode(query_reply).unwrap();
    let mut phases: BTreeMap<ConnectionProtocol, BTreeMap<Id, NetworkChannel>> = BTreeMap::new();
    for (proto, components) in decoded.phases {
        let mut selected = BTreeMap::new();
        for (channel_id, comp) in components {
            selected.insert(
                channel_id,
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

fn setup_fixture_epoch(epoch: u64) -> (ConfigurationTaskRunner, ActiveAdapterHost) {
    let mut b = AdapterBuilder::new();
    let cfg_ch = b
        .register(AdapterChannel {
            phase: Phase::Configuration,
            id: id("demo_ext:item_table"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 4096,
        })
        .unwrap();
    let play_ch = b
        .register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo_ext:ping_item"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 64,
        })
        .unwrap();
    let local_items = BTreeMap::from([(id("minecraft:air"), 0), (id("demo_ext:widget"), 500)]);
    let reg_set = b.build(Box::new(ContentFixtureAdapter {
        cfg_ch,
        play_ch,
        local_items,
        item_map: None,
    }));

    let supported_regs = BTreeSet::from([id("minecraft:item")]);
    let known_cfg = BTreeSet::from([NEOFORGE_SERVER_CONFIG.to_string()]);
    let dm_key = BuiltinDataMapKind::Compostables.key().unwrap();
    let known_dm = BTreeMap::from([(dm_key, false)]);
    let lifetime =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "fixture-example", epoch)
            .unwrap();
    let profile = HostFlagProfile::restricted_empty(lifetime.clone());
    let HostFlagOffer::Active(flag_task) =
        HostFlagTask::try_open(epoch, FHost(profile), lifetime).unwrap()
    else {
        panic!("expected active host flag task");
    };

    let bundle = ConfigurationTaskBundle::new()
        .with_registry_sync(
            RegistrySync::new(epoch, RHost(supported_regs), SyncLimits::default()).unwrap(),
        )
        .with_config_files(
            ConfigFileTask::new(
                epoch,
                ConfigLocality::Remote,
                CHost(known_cfg),
                ConfigFileLimits::default(),
            )
            .unwrap(),
        )
        .with_data_maps(
            DataMapTask::new(epoch, DHost(known_dm), DataMapSyncLimits::default()).unwrap(),
        )
        .with_extensible_enums(
            HostExtensibleEnumTask::new(epoch, EnumLocality::Remote, EHost(sample_enum_inv()))
                .unwrap(),
        )
        .with_feature_flags(flag_task)
        .with_extra_registrations(reg_set.registrations());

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
    let setup_bytes = setup_from_query_reply(&q_out[0].body);
    runner.receive(SETUP_CHANNEL, &setup_bytes, 120).unwrap();

    let host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), epoch, [0x77; 32])
            .unwrap();
    (runner, host)
}

fn finish_stock_tasks(runner: &mut ConfigurationTaskRunner, snap: &Snapshot) {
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
                contents: b"fullBoundingBoxLadders = false\nremoveErroringEntities = false\n"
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
    runner.finish_configuration(250).unwrap();
}

#[test]
fn minimal_content_extension_round_trips_mapped_item_and_rejects_unknown_id() {
    let (mut runner, mut host) = setup_fixture_epoch(1);
    let snap = Snapshot {
        registry: id("minecraft:item"),
        ids: BTreeMap::from([(0, id("minecraft:air")), (777, id("demo_ext:widget"))]),
        aliases: BTreeMap::new(),
    };

    host.receive_configuration(
        &mut runner,
        "demo_ext:item_table",
        &snap.encode().unwrap(),
        125,
    )
    .unwrap();
    finish_stock_tasks(&mut runner, &snap);
    host.enter_play(runner.loader()).unwrap();

    // Known mapped item ID round-trips cleanly.
    let routed = host
        .receive_play("demo_ext:ping_item", &777i32.to_be_bytes())
        .unwrap();
    match routed {
        AdapterRouted::Delivered { replies, outcome } => {
            assert_eq!(outcome, DeliveryOutcome::Complete);
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].body, 777i32.to_be_bytes());
        }
        other => panic!("expected Delivered, got {other:?}"),
    }

    // Unknown server item ID fails closed and poisons the epoch.
    assert!(matches!(
        host.receive_play("demo_ext:ping_item", &999i32.to_be_bytes()),
        Err(Error::Missing(_))
    ));
    assert!(!host.is_active());
}

#[test]
fn minimal_content_extension_refuses_unmapped_server_item_during_configuration() {
    let (mut runner, mut host) = setup_fixture_epoch(2);
    let snap = Snapshot {
        registry: id("minecraft:item"),
        ids: BTreeMap::from([(0, id("minecraft:air")), (777, id("demo_ext:unknown_item"))]),
        aliases: BTreeMap::new(),
    };

    assert!(matches!(
        host.receive_configuration(
            &mut runner,
            "demo_ext:item_table",
            &snap.encode().unwrap(),
            125
        ),
        Err(Error::Missing(_))
    ));
    assert!(!host.is_active());
    assert_eq!(
        runner.state(),
        horizon_neoforge_compat::task_order::TaskRunnerState::Failed
    );
}
