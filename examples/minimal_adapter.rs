//! Minimal reusable extension example (`GOAL.md` Step 30, `fixture-example`).
//!
//! Demonstrates a small, self-contained, MIT-licensed mod adapter built solely
//! on the public `horizon_neoforge_compat` API:
//! - Declares exact pinned baseline constraints (MC 1.21.1 / protocol 767 / NeoForge 21.1.248);
//! - Registers one configuration channel (`demo_ext:item_table`) and one play
//!   channel (`demo_ext:ping_item`);
//! - Builds an atomic bidirectional `RegistryMap` during configuration behind an
//!   async completion barrier, drains the barrier before verified play entry,
//!   translates a server item ID to a local item ID and back during play, and
//!   resets cleanly on reconfiguration/disconnect.
//!
//! This is a minimal reusable example fixture, NOT a rewrite of any real mod.

use horizon_neoforge_compat::{
    adapter::{
        ActiveAdapterHost, AdapterBuilder, AdapterChannel, AdapterChannelHandle, AdapterFactory,
        AdapterOutbox, AdapterRegistrationSet, AdapterRouted, BaselineConstraints, ContentSurface,
        DeliveryOutcome, EpochContext, ModAdapter, ResetReason,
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
    Id::parse(s).expect("valid identifier")
}

// ---------------------------------------------------------------------------
// Minimal reusable extension: translates demo_ext:widget server<->local IDs
// ---------------------------------------------------------------------------

struct DemoExtensionAdapter {
    cfg_ch: AdapterChannelHandle,
    play_ch: AdapterChannelHandle,
    local_items: BTreeMap<Id, u32>,
    item_map: Option<RegistryMap>,
    pending_snapshot: Option<Snapshot>,
}

impl ModAdapter for DemoExtensionAdapter {
    fn on_configuration_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        body: &[u8],
        outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        if channel != &self.cfg_ch {
            return Err(Error::UnsupportedTask(channel.id().to_string()));
        }
        // Decode server item snapshot and validate/publish atomically against local inventory.
        let snapshot = Snapshot::decode(body)?;
        let map = RegistryMap::build(&snapshot, &self.local_items)?;
        self.pending_snapshot = Some(snapshot);
        self.item_map = Some(map);
        let barrier = outbox.begin_barrier()?;
        Ok(DeliveryOutcome::Pending(barrier))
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
            return Err(Error::Invalid("demo_ext:ping_item expects 4-byte i32"));
        }
        let server_item_id = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let map = self
            .item_map
            .as_ref()
            .ok_or(Error::State("item map not committed"))?;
        let local_id = map.to_local(server_item_id)?;
        let round_tripped_server_id = map.to_server(local_id)?;
        outbox.send(channel, round_tripped_server_id.to_be_bytes().to_vec())?;
        Ok(DeliveryOutcome::Complete)
    }

    fn on_reset(&mut self, _reason: ResetReason) {
        self.item_map = None;
        self.pending_snapshot = None;
    }
}

struct DemoExtensionFactory;

impl AdapterFactory for DemoExtensionFactory {
    fn create_epoch(&self, _epoch: u64) -> Result<AdapterRegistrationSet> {
        let mut builder = AdapterBuilder::new();
        let cfg_ch = builder.register(AdapterChannel {
            phase: Phase::Configuration,
            id: id("demo_ext:item_table"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 4096,
        })?;
        let play_ch = builder.register(AdapterChannel {
            phase: Phase::Play,
            id: id("demo_ext:ping_item"),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional: false,
            max_body: 64,
        })?;
        let mut local_items = BTreeMap::new();
        local_items.insert(id("minecraft:air"), 0);
        local_items.insert(id("demo_ext:widget"), 500);
        Ok(builder.build(Box::new(DemoExtensionAdapter {
            cfg_ch,
            play_ch,
            local_items,
            item_map: None,
            pending_snapshot: None,
        })))
    }
}

// ---------------------------------------------------------------------------
// Minimal in-memory stock configuration host bundle for the runnable demo
// ---------------------------------------------------------------------------

struct ExampleRegistryHost(BTreeSet<Id>);
impl RegistrySyncHost for ExampleRegistryHost {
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

struct ExampleConfigHost(BTreeSet<String>);
impl ConfigFileHost for ExampleConfigHost {
    type Prepared = NeoForgeServerConfig;
    fn known_files(&self) -> Result<&BTreeSet<String>> {
        Ok(&self.0)
    }
    fn validate_config(&self, _: u64, name: &str, bytes: &[u8]) -> Result<Self::Prepared> {
        if name != NEOFORGE_SERVER_CONFIG {
            return Err(Error::UnsupportedTask(name.into()));
        }
        let parsed = NeoForgeServerConfig::parse_toml(bytes)?;
        parsed.enforce(NeoForgeServerConfigCapabilities::default())?;
        Ok(parsed)
    }
    fn commit_atomically(&mut self, _: u64, _: BTreeMap<String, Self::Prepared>) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _: u64) {}
}

struct ExampleDataMapHost(BTreeMap<DataMapKey, bool>);
impl DataMapHost for ExampleDataMapHost {
    type Prepared = String;
    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>> {
        Ok(&self.0)
    }
    fn record_negotiated(&mut self, _: u64, _: &BTreeSet<DataMapKey>) -> Result<()> {
        Ok(())
    }
    fn validate_entry(
        &self,
        _: u64,
        _: &Id,
        _: &Id,
        _: &Id,
        raw_json: &str,
    ) -> Result<Self::Prepared> {
        Ok(raw_json.to_string())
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

struct ExampleEnumHost(BTreeMap<String, EnumEntry>);
impl ExtensibleEnumHost for ExampleEnumHost {
    fn local_inventory(&self, _: u64) -> Result<&BTreeMap<String, EnumEntry>> {
        Ok(&self.0)
    }
    fn commit_checked_epoch(&mut self, _: u64, _: &ExtensibleEnumData) -> Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, _: u64) {}
}

struct ExampleFlagHost(HostFlagProfile);
impl HostFeatureFlagHost for ExampleFlagHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        self.0.implementation_lifetime()
    }
    fn flag_inventory(&self) -> HostFlagInventoryState {
        self.0.flag_inventory()
    }
    fn enforce_empty_restriction(&self, lifetime: &ImplementationLifetime) -> Result<()> {
        self.0.enforce_empty_restriction(lifetime)
    }
    fn enforce_modded_flag(&self, lifetime: &ImplementationLifetime, flag: &Id) -> Result<()> {
        self.0.enforce_modded_flag(lifetime, flag)
    }
    fn apply_verified_flags(
        &mut self,
        epoch: u64,
        lifetime: &ImplementationLifetime,
        flags: &BTreeSet<Id>,
    ) -> Result<()> {
        self.0.apply_verified_flags(epoch, lifetime, flags)
    }
    fn clear_flag_epoch(&mut self, epoch: u64) {
        self.0.clear_flag_epoch(epoch);
    }
}

fn setup_from_query_reply(query_reply: &[u8]) -> Result<Vec<u8>> {
    let decoded = ModdedQuery::decode(query_reply)?;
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
    ModdedSetup { phases }.encode()
}

fn main() -> Result<()> {
    BaselineConstraints::verify_target(MINECRAFT, PROTOCOL, NEOFORGE)?;
    BaselineConstraints::require_supported(ContentSurface::NeoForgeCustomPayload)?;
    BaselineConstraints::require_supported(ContentSurface::ItemsAndComponents)?;

    let epoch = 1;
    let reg_set = DemoExtensionFactory.create_epoch(epoch)?;

    let supported_regs = BTreeSet::from([id("minecraft:item")]);
    let known_cfg = BTreeSet::from([NEOFORGE_SERVER_CONFIG.to_string()]);
    let dm_key = BuiltinDataMapKind::Compostables.key()?;
    let known_dm = BTreeMap::from([(dm_key.clone(), false)]);
    let enum_inv = BTreeMap::from([(
        "net.minecraft.world.item.Rarity".to_string(),
        EnumEntry {
            network_check: NetworkCheck::Bidirectional,
            data: None,
        },
    )]);
    let lifetime =
        ImplementationLifetime::new(MINECRAFT, PROTOCOL, NEOFORGE, "minimal-example", epoch)?;
    let profile = HostFlagProfile::restricted_empty(lifetime.clone());
    let HostFlagOffer::Active(flag_task) =
        HostFlagTask::try_open(epoch, ExampleFlagHost(profile), lifetime)?
    else {
        return Err(Error::State("expected active host flag task"));
    };

    let bundle = ConfigurationTaskBundle::new()
        .with_registry_sync(RegistrySync::new(
            epoch,
            ExampleRegistryHost(supported_regs),
            SyncLimits::default(),
        )?)
        .with_config_files(ConfigFileTask::new(
            epoch,
            ConfigLocality::Remote,
            ExampleConfigHost(known_cfg),
            ConfigFileLimits::default(),
        )?)
        .with_data_maps(DataMapTask::new(
            epoch,
            ExampleDataMapHost(known_dm),
            DataMapSyncLimits::default(),
        )?)
        .with_extensible_enums(HostExtensibleEnumTask::new(
            epoch,
            EnumLocality::Remote,
            ExampleEnumHost(enum_inv.clone()),
        )?)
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
    )?;

    // Negotiate modded query + setup selecting all client-offered channels (stock + demo_ext).
    let q_out = runner.receive(
        QUERY_CHANNEL,
        &ModdedQuery {
            phases: BTreeMap::new(),
        }
        .encode()?,
        110,
    )?;
    let setup_bytes = setup_from_query_reply(&q_out[0].body)?;
    runner.receive(SETUP_CHANNEL, &setup_bytes, 120)?;

    let mut host =
        ActiveAdapterHost::activate_configuration(reg_set, runner.loader(), epoch, [0x33; 32])?;

    // Deliver demo_ext:item_table in configuration (server assigns demo_ext:widget = 777).
    let snap = Snapshot {
        registry: id("minecraft:item"),
        ids: BTreeMap::from([(0, id("minecraft:air")), (777, id("demo_ext:widget"))]),
        aliases: BTreeMap::new(),
    };
    let barrier = match host.receive_configuration(
        &mut runner,
        "demo_ext:item_table",
        &snap.encode()?,
        125,
    )? {
        AdapterRouted::Delivered {
            outcome: DeliveryOutcome::Pending(b),
            ..
        } => b,
        _ => return Err(Error::State("expected pending barrier")),
    };
    let _ = host.complete_configuration_barrier(&mut runner, barrier, Ok(Vec::new()))?;

    // Complete all 7 baseline stock configuration tasks in pinned order.
    runner.receive(
        registry_sync::START_CHANNEL,
        &FrozenRegistrySyncStartPayload {
            to_access: vec![id("minecraft:item")],
        }
        .encode()?,
        130,
    )?;
    runner.receive(registry_sync::SNAPSHOT_CHANNEL, &snap.encode()?, 140)?;
    runner.receive(
        registry_sync::COMPLETED_CHANNEL,
        &FrozenRegistrySyncCompletedPayload.encode(),
        150,
    )?;
    runner.receive(
        "c:version",
        &CommonVersion { versions: vec![1] }.encode()?,
        160,
    )?;
    runner.receive(
        "c:register",
        &CommonRegister {
            version: 1,
            phase: Phase::Play,
            channels: BTreeSet::new(),
        }
        .encode()?,
        170,
    )?;
    runner.receive(
        config_files::CHANNEL,
        &ConfigFilePayload {
            file_name: NEOFORGE_SERVER_CONFIG.into(),
            contents: b"fullBoundingBoxLadders = false\nremoveErroringEntities = false\n".to_vec(),
        }
        .encode()?,
        180,
    )?;
    let mut dm_inner = BTreeMap::new();
    dm_inner.insert(dm_key.id, false);
    let mut dm_map = BTreeMap::new();
    dm_map.insert(dm_key.registry, dm_inner);
    runner.receive(
        data_maps::KNOWN_CHANNEL,
        &KnownRegistryDataMapsPayload { data_maps: dm_map }.encode()?,
        190,
    )?;
    runner.receive(
        extensible_enums::DATA_CHANNEL,
        &ExtensibleEnumData { entries: enum_inv }.encode()?,
        200,
    )?;
    runner.observe_enabled_features(
        EnabledFeatureSource::PeerUpdateEnabledFeatures,
        &BTreeSet::from([id("minecraft:vanilla")]),
        205,
    )?;
    runner.receive(
        feature_flags::DATA_CHANNEL,
        &FeatureFlagData {
            modded_flags: BTreeSet::new(),
        }
        .encode()?,
        210,
    )?;

    // Cross the verified production finish gate into Play.
    runner.finish_configuration(250)?;
    host.enter_play(runner.loader())?;

    // Round-trip server item ID 777 -> local 500 -> server 777 in play.
    let routed = host.receive_play("demo_ext:ping_item", &777i32.to_be_bytes())?;
    let AdapterRouted::Delivered { replies, .. } = routed else {
        return Err(Error::State("expected play delivery"));
    };
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].body, 777i32.to_be_bytes());

    host.reset(ResetReason::Disconnect);
    println!(
        "PASS: minimal_adapter example (MC {MINECRAFT} / protocol {PROTOCOL} / NeoForge {NEOFORGE}, demo_ext:widget server_id=777 -> local_id=500 -> reply=777)"
    );
    Ok(())
}
