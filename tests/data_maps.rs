use horizon_neoforge_compat::{
    codec::{Id, Phase, MAX_BODY},
    data_maps::{
        configuration_registrations, play_sync_registration, BuiltinDataMapCapabilities,
        BuiltinDataMapKind, BuiltinDataMapValue, DataMapHost, DataMapKey, DataMapSyncLimits,
        DataMapTask, DataMapTaskState, KnownRegistryDataMapsPayload,
        KnownRegistryDataMapsReplyPayload, RegistryDataMapSyncPayload, KNOWN_CHANNEL,
        MAX_DATA_MAPS_PER_REGISTRY, MAX_JSON_VALUE_BYTES, MAX_REGISTRIES, REPLY_CHANNEL,
        SYNC_CHANNEL, VERSION,
    },
    negotiation::Direction,
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}

fn key(reg: &str, dm: &str) -> DataMapKey {
    DataMapKey::parse(reg, dm).unwrap()
}

fn push_varint(out: &mut Vec<u8>, mut n: u32) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        out.push(if n == 0 { b } else { b | 0x80 });
        if n == 0 {
            break;
        }
    }
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_varint(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

struct RecordingHost {
    inventory: BTreeMap<DataMapKey, bool>,
    caps: BuiltinDataMapCapabilities,
    unavailable: bool,
    fail_record_negotiated: bool,
    fail_commit: bool,
    panic_on_validate: bool,
    panic_on_commit: bool,
    negotiated_by_epoch: BTreeMap<u64, BTreeSet<DataMapKey>>,
    committed: BTreeMap<Id, BTreeMap<Id, BTreeMap<Id, BuiltinDataMapValue>>>,
    cleared_epochs: Vec<u64>,
}

impl RecordingHost {
    fn from_caps(caps: BuiltinDataMapCapabilities) -> Self {
        let inventory = caps.inventory().unwrap();
        Self {
            inventory,
            caps,
            unavailable: false,
            fail_record_negotiated: false,
            fail_commit: false,
            panic_on_validate: false,
            panic_on_commit: false,
            negotiated_by_epoch: BTreeMap::new(),
            committed: BTreeMap::new(),
            cleared_epochs: Vec::new(),
        }
    }

    fn with_custom_inventory(inventory: BTreeMap<DataMapKey, bool>) -> Self {
        Self {
            inventory,
            caps: BuiltinDataMapCapabilities::new(),
            unavailable: false,
            fail_record_negotiated: false,
            fail_commit: false,
            panic_on_validate: false,
            panic_on_commit: false,
            negotiated_by_epoch: BTreeMap::new(),
            committed: BTreeMap::new(),
            cleared_epochs: Vec::new(),
        }
    }
}

impl DataMapHost for RecordingHost {
    type Prepared = BuiltinDataMapValue;

    fn known_data_maps(&self) -> Result<&BTreeMap<DataMapKey, bool>> {
        if self.unavailable {
            return Err(Error::State("host unavailable"));
        }
        Ok(&self.inventory)
    }

    fn record_negotiated(&mut self, epoch: u64, negotiated: &BTreeSet<DataMapKey>) -> Result<()> {
        if self.fail_record_negotiated {
            return Err(Error::Handler("refused negotiated data maps".into()));
        }
        self.negotiated_by_epoch.insert(epoch, negotiated.clone());
        Ok(())
    }

    fn validate_entry(
        &self,
        _epoch: u64,
        registry: &Id,
        data_map_id: &Id,
        _entry_key: &Id,
        raw_json: &str,
    ) -> Result<Self::Prepared> {
        if self.panic_on_validate {
            panic!("synthetic validate_entry panic");
        }
        self.caps.decode_enforced(registry, data_map_id, raw_json)
    }

    fn commit_registry_atomically(
        &mut self,
        _epoch: u64,
        registry: Id,
        prepared: BTreeMap<Id, BTreeMap<Id, Self::Prepared>>,
    ) -> Result<()> {
        if self.panic_on_commit {
            panic!("synthetic commit_registry_atomically panic");
        }
        if self.fail_commit {
            return Err(Error::Handler("commit failed".into()));
        }
        self.committed.insert(registry, prepared);
        Ok(())
    }

    fn clear_epoch(&mut self, epoch: u64) {
        self.negotiated_by_epoch.remove(&epoch);
        self.committed.clear();
        self.cleared_epochs.push(epoch);
    }
}

#[test]
fn known_and_reply_wire_roundtrip_and_literal_anchors() {
    // Literal wire layout of KnownRegistryDataMapsPayload:
    // map_count=2,
    //   reg="minecraft:block", list_count=0 (valid: non-synced maps only),
    //   reg="minecraft:item", list_count=2,
    //     ("neoforge:compostables", false), ("neoforge:furnace_fuels", true)
    let mut expected = Vec::new();
    push_varint(&mut expected, 2);
    push_str(&mut expected, "minecraft:block");
    push_varint(&mut expected, 0);
    push_str(&mut expected, "minecraft:item");
    push_varint(&mut expected, 2);
    push_str(&mut expected, "neoforge:compostables");
    expected.push(0);
    push_str(&mut expected, "neoforge:furnace_fuels");
    expected.push(1);

    let decoded = KnownRegistryDataMapsPayload::decode(&expected).unwrap();
    assert_eq!(decoded.data_maps.len(), 2);
    assert!(decoded.data_maps[&id("minecraft:block")].is_empty());
    assert_eq!(
        decoded.mandatory_keys(),
        BTreeSet::from([key("minecraft:item", "neoforge:furnace_fuels")])
    );
    assert_eq!(decoded.encode().unwrap(), expected);

    // Literal wire layout of KnownRegistryDataMapsReplyPayload:
    let mut reply_expected = Vec::new();
    push_varint(&mut reply_expected, 1);
    push_str(&mut reply_expected, "minecraft:item");
    push_varint(&mut reply_expected, 2);
    push_str(&mut reply_expected, "neoforge:compostables");
    push_str(&mut reply_expected, "neoforge:furnace_fuels");

    let reply = KnownRegistryDataMapsReplyPayload::decode(&reply_expected).unwrap();
    assert_eq!(reply.encode().unwrap(), reply_expected);
}

#[test]
fn known_and_reply_reject_malformed_duplicates_and_limits() {
    // Truncated & trailing
    assert_eq!(
        KnownRegistryDataMapsPayload::decode(&[]),
        Err(Error::Truncated)
    );
    assert_eq!(
        KnownRegistryDataMapsPayload::decode(&[0, 0]),
        Err(Error::Trailing)
    );
    assert_eq!(
        KnownRegistryDataMapsReplyPayload::decode(&[0, 1]),
        Err(Error::Trailing)
    );

    // Non-canonical boolean (0x02)
    let mut bad_bool = Vec::new();
    push_varint(&mut bad_bool, 1);
    push_str(&mut bad_bool, "minecraft:item");
    push_varint(&mut bad_bool, 1);
    push_str(&mut bad_bool, "neoforge:compostables");
    bad_bool.push(2);
    assert_eq!(
        KnownRegistryDataMapsPayload::decode(&bad_bool),
        Err(Error::Invalid("noncanonical boolean"))
    );

    // Duplicate registry key
    let mut dup_reg = Vec::new();
    push_varint(&mut dup_reg, 2);
    push_str(&mut dup_reg, "minecraft:item");
    push_varint(&mut dup_reg, 0);
    push_str(&mut dup_reg, "minecraft:item");
    push_varint(&mut dup_reg, 0);
    assert!(matches!(
        KnownRegistryDataMapsPayload::decode(&dup_reg),
        Err(Error::Duplicate(_))
    ));
    assert!(matches!(
        KnownRegistryDataMapsReplyPayload::decode(&dup_reg),
        Err(Error::Duplicate(_))
    ));

    // Duplicate data-map ID within registry
    let mut dup_dm = Vec::new();
    push_varint(&mut dup_dm, 1);
    push_str(&mut dup_dm, "minecraft:item");
    push_varint(&mut dup_dm, 2);
    push_str(&mut dup_dm, "neoforge:compostables");
    dup_dm.push(0);
    push_str(&mut dup_dm, "neoforge:compostables");
    dup_dm.push(1);
    assert!(matches!(
        KnownRegistryDataMapsPayload::decode(&dup_dm),
        Err(Error::Duplicate(_))
    ));

    // Registry count cap
    let mut too_many_regs = Vec::new();
    push_varint(&mut too_many_regs, (MAX_REGISTRIES + 1) as u32);
    assert!(matches!(
        KnownRegistryDataMapsPayload::decode(&too_many_regs),
        Err(Error::Limit(_))
    ));

    // Per-registry map count cap
    let mut too_many_maps = Vec::new();
    push_varint(&mut too_many_maps, 1);
    push_str(&mut too_many_maps, "minecraft:item");
    push_varint(&mut too_many_maps, (MAX_DATA_MAPS_PER_REGISTRY + 1) as u32);
    assert!(matches!(
        KnownRegistryDataMapsPayload::decode(&too_many_maps),
        Err(Error::Limit(_))
    ));

    // Body cap
    let huge = vec![0u8; MAX_BODY + 1];
    assert_eq!(
        KnownRegistryDataMapsPayload::decode(&huge),
        Err(Error::Limit("body"))
    );
}

#[test]
fn sync_payload_wire_roundtrip_and_rejections() {
    let mut entries = BTreeMap::new();
    entries.insert(id("minecraft:coal"), "1600".into());
    entries.insert(id("minecraft:oak_planks"), "300".into());
    let mut data_maps = BTreeMap::new();
    data_maps.insert(id("neoforge:furnace_fuels"), entries);
    let payload = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps,
    };

    let wire = payload.encode().unwrap();
    let decoded = RegistryDataMapSyncPayload::decode(&wire).unwrap();
    assert_eq!(decoded, payload);

    // Trailing byte
    let mut trailing = wire.clone();
    trailing.push(0);
    assert_eq!(
        RegistryDataMapSyncPayload::decode(&trailing),
        Err(Error::Trailing)
    );

    // Empty JSON value rejected
    let mut empty_val = Vec::new();
    push_str(&mut empty_val, "minecraft:item");
    push_varint(&mut empty_val, 1);
    push_str(&mut empty_val, "neoforge:furnace_fuels");
    push_varint(&mut empty_val, 1);
    push_str(&mut empty_val, "minecraft:coal");
    push_str(&mut empty_val, "   ");
    assert_eq!(
        RegistryDataMapSyncPayload::decode(&empty_val),
        Err(Error::Invalid("empty data map json value"))
    );

    // Duplicate entry key rejected
    let mut dup_entry = Vec::new();
    push_str(&mut dup_entry, "minecraft:item");
    push_varint(&mut dup_entry, 1);
    push_str(&mut dup_entry, "neoforge:furnace_fuels");
    push_varint(&mut dup_entry, 2);
    push_str(&mut dup_entry, "minecraft:coal");
    push_str(&mut dup_entry, "1600");
    push_str(&mut dup_entry, "minecraft:coal");
    push_str(&mut dup_entry, "800");
    assert!(matches!(
        RegistryDataMapSyncPayload::decode(&dup_entry),
        Err(Error::Duplicate(_))
    ));

    // Overlong JSON value rejected
    let mut big_val = Vec::new();
    push_str(&mut big_val, "minecraft:item");
    push_varint(&mut big_val, 1);
    push_str(&mut big_val, "neoforge:furnace_fuels");
    push_varint(&mut big_val, 1);
    push_str(&mut big_val, "minecraft:coal");
    push_varint(&mut big_val, (MAX_JSON_VALUE_BYTES + 1) as u32);
    assert!(matches!(
        RegistryDataMapSyncPayload::decode(&big_val),
        Err(Error::Limit(_))
    ));
}

#[test]
fn stock_neoforge_builtin_inventory_and_network_codecs() {
    let stock = BuiltinDataMapKind::stock_inventory().unwrap();
    assert_eq!(stock.len(), 10);
    assert!(stock.values().all(|&mandatory| !mandatory));

    let cases: &[(BuiltinDataMapKind, &str, BuiltinDataMapValue)] = &[
        (
            BuiltinDataMapKind::Compostables,
            "0.65",
            BuiltinDataMapValue::CompostableChance(0.65),
        ),
        (
            BuiltinDataMapKind::FurnaceFuels,
            "1600",
            BuiltinDataMapValue::FurnaceFuelBurnTime(1600),
        ),
        (
            BuiltinDataMapKind::MonsterRoomMobs,
            "200",
            BuiltinDataMapValue::MonsterRoomMobWeight(200),
        ),
        (
            BuiltinDataMapKind::Oxidizables,
            "\"minecraft:exposed_copper\"",
            BuiltinDataMapValue::OxidizableNextStage(id("minecraft:exposed_copper")),
        ),
        (
            BuiltinDataMapKind::ParrotImitations,
            "\"minecraft:entity.parrot.imitate.creeper\"",
            BuiltinDataMapValue::ParrotImitationSound(id(
                "minecraft:entity.parrot.imitate.creeper",
            )),
        ),
        (
            BuiltinDataMapKind::RaidHeroGifts,
            "\"minecraft:gameplay/hero_of_the_village/armorer_gift\"",
            BuiltinDataMapValue::RaidHeroGiftLootTable(id(
                "minecraft:gameplay/hero_of_the_village/armorer_gift",
            )),
        ),
        (
            BuiltinDataMapKind::Strippables,
            "\"minecraft:stripped_oak_log\"",
            BuiltinDataMapValue::StrippableBlock(id("minecraft:stripped_oak_log")),
        ),
        (
            BuiltinDataMapKind::VibrationFrequencies,
            "15",
            BuiltinDataMapValue::VibrationFrequency(15),
        ),
        (
            BuiltinDataMapKind::VillagerTypes,
            "\"minecraft:plains\"",
            BuiltinDataMapValue::BiomeVillagerType(id("minecraft:plains")),
        ),
        (
            BuiltinDataMapKind::Waxables,
            "\"minecraft:waxed_copper_block\"",
            BuiltinDataMapValue::WaxableBlock(id("minecraft:waxed_copper_block")),
        ),
    ];

    for (kind, raw, expected) in cases {
        let parsed = BuiltinDataMapValue::parse_network_json(*kind, raw).unwrap();
        assert_eq!(&parsed, expected);
        assert_eq!(parsed.kind(), *kind);
        let reencoded = parsed.encode_network_json().unwrap();
        assert_eq!(
            BuiltinDataMapValue::parse_network_json(*kind, &reencoded).unwrap(),
            *expected
        );
    }

    // Boundary & invalid cases for built-in networkCodecs:
    assert_eq!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Compostables, "-0.0").unwrap(),
        BuiltinDataMapValue::CompostableChance(0.0)
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Compostables, "-0.01").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Compostables, "1.01").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Compostables, "NaN").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Compostables, "01.0").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::FurnaceFuels, "0").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::FurnaceFuels, "-5").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::FurnaceFuels, "1.5").is_err()
    );
    assert_eq!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::MonsterRoomMobs, "0").unwrap(),
        BuiltinDataMapValue::MonsterRoomMobWeight(0)
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::MonsterRoomMobs, "-1").is_err()
    );
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::VibrationFrequencies, "0")
            .is_err()
    );
    assert!(BuiltinDataMapValue::parse_network_json(
        BuiltinDataMapKind::VibrationFrequencies,
        "16"
    )
    .is_err());
    assert!(BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Waxables, "123").is_err());
    assert!(
        BuiltinDataMapValue::parse_network_json(BuiltinDataMapKind::Waxables, "\"BAD_UPPER\"")
            .is_err()
    );
}

#[test]
fn capabilities_default_empty_and_refuse_unenforced_builtins() {
    let caps = BuiltinDataMapCapabilities::new();
    assert!(caps.inventory().unwrap().is_empty());
    assert!(matches!(
        caps.decode_enforced(&id("minecraft:item"), &id("neoforge:furnace_fuels"), "1600"),
        Err(Error::UnsupportedTask(_))
    ));
}

#[test]
fn negotiation_happy_path_and_play_sync_atomic_apply() {
    let caps = BuiltinDataMapCapabilities::new()
        .with_supported(BuiltinDataMapKind::FurnaceFuels)
        .with_supported(BuiltinDataMapKind::Waxables);
    let host = RecordingHost::from_caps(caps);
    let mut task = DataMapTask::new(7, host, DataMapSyncLimits::default()).unwrap();
    assert_eq!(task.state(), DataMapTaskState::AwaitKnown);

    // Server advertises FurnaceFuels + Compostables (optional); client only implements FurnaceFuels + Waxables.
    let server_known = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([
                (id("neoforge:compostables"), false),
                (id("neoforge:furnace_fuels"), false),
            ]),
        )]),
    };
    let outcome = task.receive_known(&server_known.encode().unwrap()).unwrap();
    assert_eq!(task.state(), DataMapTaskState::Negotiated);
    assert_eq!(outcome.epoch(), 7);
    assert_eq!(outcome.reply_channel(), REPLY_CHANNEL);

    // Negotiated set is the exact intersection (FurnaceFuels only).
    assert_eq!(
        outcome.negotiated(),
        &BTreeSet::from([key("minecraft:item", "neoforge:furnace_fuels")])
    );

    // Reply advertises the host's full known inventory (FurnaceFuels + Waxables), matching upstream.
    let reply = KnownRegistryDataMapsReplyPayload::decode(outcome.reply_body()).unwrap();
    assert_eq!(
        reply.data_maps,
        BTreeMap::from([
            (
                id("minecraft:block"),
                BTreeSet::from([id("neoforge:waxables")])
            ),
            (
                id("minecraft:item"),
                BTreeSet::from([id("neoforge:furnace_fuels")]),
            ),
        ])
    );

    // Duplicate KnownRegistryDataMapsPayload is refused (checked below on a separate task).
    // Play-phase sync for negotiated FurnaceFuels succeeds atomically:
    let sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::from([(
            id("neoforge:furnace_fuels"),
            BTreeMap::from([(id("minecraft:coal"), "1600".into())]),
        )]),
    };
    let sync_outcome = task.receive_sync(&sync.encode().unwrap()).unwrap();
    assert_eq!(sync_outcome.epoch(), 7);
    assert_eq!(sync_outcome.registry_key(), &id("minecraft:item"));
    assert_eq!(
        sync_outcome.applied_maps(),
        &BTreeSet::from([id("neoforge:furnace_fuels")])
    );
    assert_eq!(sync_outcome.applied_entries(), 1);
    assert_eq!(task.usage().payloads, 1);
    assert_eq!(task.usage().entries, 1);
    assert_eq!(
        task.host().committed[&id("minecraft:item")][&id("neoforge:furnace_fuels")]
            [&id("minecraft:coal")],
        BuiltinDataMapValue::FurnaceFuelBurnTime(1600)
    );

    // Teardown revokes epoch state at most once and Closed is terminal.
    task.close();
    task.close();
    assert_eq!(task.state(), DataMapTaskState::Closed);
    assert_eq!(task.host().cleared_epochs, vec![7]);
    assert!(task.host().committed.is_empty());
    assert_eq!(
        task.receive_sync(&sync.encode().unwrap()),
        Err(Error::State("data map task closed"))
    );
}

#[test]
fn mandatory_mismatch_in_either_direction_or_flag_disagreement_refuses_without_reply() {
    // 1. Server has mandatory map client lacks
    let host = RecordingHost::with_custom_inventory(BTreeMap::new());
    let mut task = DataMapTask::new(1, host, DataMapSyncLimits::default()).unwrap();
    let server_mandatory = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([(id("modid:required_map"), true)]),
        )]),
    };
    assert_eq!(
        task.receive_known(&server_mandatory.encode().unwrap()),
        Err(Error::Invalid(
            "client missing server mandatory registry data maps"
        ))
    );
    assert_eq!(task.state(), DataMapTaskState::Poisoned);
    assert!(task.host().negotiated_by_epoch.is_empty());

    // 2. Client has mandatory map server marks optional (mandatory_sync disagreement)
    let host2 = RecordingHost::with_custom_inventory(BTreeMap::from([(
        key("minecraft:item", "modid:client_req"),
        true,
    )]));
    let mut task2 = DataMapTask::new(2, host2, DataMapSyncLimits::default()).unwrap();
    let server_opt = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([(id("modid:client_req"), false)]),
        )]),
    };
    assert_eq!(
        task2.receive_known(&server_opt.encode().unwrap()),
        Err(Error::Invalid(
            "server missing client mandatory registry data maps"
        ))
    );
    assert_eq!(task2.state(), DataMapTaskState::Poisoned);

    // 3. Bidirectional mismatch
    let host3 = RecordingHost::with_custom_inventory(BTreeMap::from([(
        key("minecraft:item", "modid:client_only"),
        true,
    )]));
    let mut task3 = DataMapTask::new(3, host3, DataMapSyncLimits::default()).unwrap();
    assert_eq!(
        task3.receive_known(&server_mandatory.encode().unwrap()),
        Err(Error::Invalid(
            "bidirectional mandatory registry data map mismatch"
        ))
    );
    assert_eq!(task3.state(), DataMapTaskState::Poisoned);
}

#[test]
fn sync_refuses_before_negotiation_unnegotiated_maps_empty_unnegotiated_registry_and_duplicate_known(
) {
    let caps = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task = DataMapTask::new(
        10,
        RecordingHost::from_caps(caps),
        DataMapSyncLimits::default(),
    )
    .unwrap();

    // Sync before negotiation fails closed and poisons
    let sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::new(),
    };
    assert_eq!(
        task.receive_sync(&sync.encode().unwrap()),
        Err(Error::State("data map task ordering"))
    );
    assert_eq!(task.state(), DataMapTaskState::Poisoned);

    // Fresh task: negotiate FurnaceFuels only
    let caps2 = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task2 = DataMapTask::new(
        11,
        RecordingHost::from_caps(caps2),
        DataMapSyncLimits::default(),
    )
    .unwrap();
    let known = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([(id("neoforge:furnace_fuels"), false)]),
        )]),
    };
    let _ = task2.receive_known(&known.encode().unwrap()).unwrap();

    // Duplicate known payload in Negotiated state poisons
    assert_eq!(
        task2.receive_known(&known.encode().unwrap()),
        Err(Error::State("data map task ordering"))
    );
    assert_eq!(task2.state(), DataMapTaskState::Poisoned);

    // Empty sync targeting an unnegotiated registry is refused (cannot wipe registry)
    let caps3 = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task3 = DataMapTask::new(
        12,
        RecordingHost::from_caps(caps3),
        DataMapSyncLimits::default(),
    )
    .unwrap();
    let _ = task3.receive_known(&known.encode().unwrap()).unwrap();
    let empty_block_sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:block"),
        data_maps: BTreeMap::new(),
    };
    assert!(matches!(
        task3.receive_sync(&empty_block_sync.encode().unwrap()),
        Err(Error::UnsupportedTask(_))
    ));
    assert_eq!(task3.state(), DataMapTaskState::Poisoned);

    // Unnegotiated data map inside a negotiated registry is refused
    let caps4 = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task4 = DataMapTask::new(
        13,
        RecordingHost::from_caps(caps4),
        DataMapSyncLimits::default(),
    )
    .unwrap();
    let _ = task4.receive_known(&known.encode().unwrap()).unwrap();
    let unnegotiated_map_sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::from([(
            id("neoforge:compostables"),
            BTreeMap::from([(id("minecraft:apple"), "0.65".into())]),
        )]),
    };
    assert!(matches!(
        task4.receive_sync(&unnegotiated_map_sync.encode().unwrap()),
        Err(Error::UnsupportedTask(_))
    ));
    assert_eq!(task4.state(), DataMapTaskState::Poisoned);
}

#[test]
fn mid_batch_validation_commit_failure_and_panic_leave_visible_state_unchanged() {
    // 1. Mid-batch validation error leaves previously committed state intact
    let caps = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task = DataMapTask::new(
        20,
        RecordingHost::from_caps(caps),
        DataMapSyncLimits::default(),
    )
    .unwrap();
    let known = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([(id("neoforge:furnace_fuels"), false)]),
        )]),
    };
    let _ = task.receive_known(&known.encode().unwrap()).unwrap();

    let good_sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::from([(
            id("neoforge:furnace_fuels"),
            BTreeMap::from([(id("minecraft:coal"), "1600".into())]),
        )]),
    };
    let _ = task.receive_sync(&good_sync.encode().unwrap()).unwrap();

    let bad_sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::from([(
            id("neoforge:furnace_fuels"),
            BTreeMap::from([
                (id("minecraft:stick"), "100".into()),
                (id("minecraft:broken"), "0".into()), // invalid: burn_time must be >= 1
            ]),
        )]),
    };
    assert_eq!(
        task.receive_sync(&bad_sync.encode().unwrap()),
        Err(Error::Invalid("furnace fuel burn_time must be positive"))
    );
    assert_eq!(task.state(), DataMapTaskState::Poisoned);
    // Previously committed coal entry is untouched
    assert_eq!(
        task.host().committed[&id("minecraft:item")][&id("neoforge:furnace_fuels")]
            [&id("minecraft:coal")],
        BuiltinDataMapValue::FurnaceFuelBurnTime(1600)
    );
    assert!(
        !task.host().committed[&id("minecraft:item")][&id("neoforge:furnace_fuels")]
            .contains_key(&id("minecraft:stick"))
    );
    // Closing after Poisoned still clears epoch once
    task.close();
    assert_eq!(task.state(), DataMapTaskState::Closed);
    assert_eq!(task.host().cleared_epochs, vec![20]);

    // 2. Unwinding panic during validate_entry leaves task permanently Poisoned
    let caps_p = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut host_p = RecordingHost::from_caps(caps_p);
    host_p.panic_on_validate = true;
    let mut task_p = DataMapTask::new(21, host_p, DataMapSyncLimits::default()).unwrap();
    let _ = task_p.receive_known(&known.encode().unwrap()).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = task_p.receive_sync(&good_sync.encode().unwrap());
    }));
    assert!(panicked.is_err());
    assert_eq!(task_p.state(), DataMapTaskState::Poisoned);
    assert_eq!(task_p.failure(), None);
    assert_eq!(
        task_p.receive_sync(&good_sync.encode().unwrap()),
        Err(Error::State("data map task poisoned by panic"))
    );

    // 3. Commit error leaves visible state unchanged and poisons
    let caps_c = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut host_c = RecordingHost::from_caps(caps_c);
    host_c.fail_commit = true;
    let mut task_c = DataMapTask::new(22, host_c, DataMapSyncLimits::default()).unwrap();
    let _ = task_c.receive_known(&known.encode().unwrap()).unwrap();
    assert!(matches!(
        task_c.receive_sync(&good_sync.encode().unwrap()),
        Err(Error::Handler(_))
    ));
    assert_eq!(task_c.state(), DataMapTaskState::Poisoned);
    assert!(task_c.host().committed.is_empty());
}

#[test]
fn sync_epoch_budgets_and_host_refusal_on_negotiate() {
    // Host refusal during record_negotiated aborts without emitting a reply
    let caps = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut host = RecordingHost::from_caps(caps);
    host.fail_record_negotiated = true;
    let mut task = DataMapTask::new(30, host, DataMapSyncLimits::default()).unwrap();
    let known = KnownRegistryDataMapsPayload {
        data_maps: BTreeMap::from([(
            id("minecraft:item"),
            BTreeMap::from([(id("neoforge:furnace_fuels"), false)]),
        )]),
    };
    assert!(matches!(
        task.receive_known(&known.encode().unwrap()),
        Err(Error::Handler(_))
    ));
    assert_eq!(task.state(), DataMapTaskState::Poisoned);

    // Tight epoch sync budgets (payload count and entry count)
    let caps2 = BuiltinDataMapCapabilities::new().with_supported(BuiltinDataMapKind::FurnaceFuels);
    let mut task2 = DataMapTask::new(
        31,
        RecordingHost::from_caps(caps2),
        DataMapSyncLimits {
            max_payloads: 1,
            max_total_wire_bytes: 1024,
            max_total_entries: 1,
        },
    )
    .unwrap();
    let _ = task2.receive_known(&known.encode().unwrap()).unwrap();

    let one_entry = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::from([(
            id("neoforge:furnace_fuels"),
            BTreeMap::from([(id("minecraft:coal"), "1600".into())]),
        )]),
    };
    let wire = one_entry.encode().unwrap();
    let _ = task2.receive_sync(&wire).unwrap();
    assert_eq!(
        task2.receive_sync(&wire),
        Err(Error::Limit("data map sync payload count"))
    );
    assert_eq!(task2.state(), DataMapTaskState::Poisoned);
}

#[test]
fn registrations_match_exact_neoforge_21_1_248_metadata_and_validate_wire() {
    let cfg = configuration_registrations().unwrap();
    assert_eq!(cfg.len(), 2);
    assert_eq!(cfg[0].phase, Phase::Configuration);
    assert_eq!(cfg[0].id.as_str(), KNOWN_CHANNEL);
    assert_eq!(cfg[0].version, VERSION);
    assert_eq!(cfg[0].direction, Direction::Clientbound);
    assert!(cfg[0].optional);
    assert!((cfg[0].receive.unwrap())(&[0]).is_ok());
    assert!((cfg[0].receive.unwrap())(&[0, 1]).is_err());

    assert_eq!(cfg[1].phase, Phase::Configuration);
    assert_eq!(cfg[1].id.as_str(), REPLY_CHANNEL);
    assert_eq!(cfg[1].version, VERSION);
    assert_eq!(cfg[1].direction, Direction::Serverbound);
    assert!(cfg[1].optional);
    assert!((cfg[1].validate_send.unwrap())(&[0]).is_ok());
    assert!((cfg[1].validate_send.unwrap())(&[]).is_err());

    let play = play_sync_registration().unwrap();
    assert_eq!(play.phase, Phase::Play);
    assert_eq!(play.id.as_str(), SYNC_CHANNEL);
    assert_eq!(play.version, VERSION);
    assert_eq!(play.direction, Direction::Clientbound);
    assert!(play.optional);
    let valid_sync = RegistryDataMapSyncPayload {
        registry_key: id("minecraft:item"),
        data_maps: BTreeMap::new(),
    }
    .encode()
    .unwrap();
    assert!((play.receive.unwrap())(&valid_sync).is_ok());
    assert!((play.receive.unwrap())(&[]).is_err());
}
