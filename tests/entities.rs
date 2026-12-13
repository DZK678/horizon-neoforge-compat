use horizon_neoforge_compat::{
    codec::Id,
    content_transaction::{
        AliasPolicy, ContentDomain, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, SupportedContentInventory,
    },
    entities::{
        entity_serializer_inbound_path, entity_serializer_outbound_path, entity_type_inbound_path,
        entity_type_outbound_path, AdvancedAddEntityPacket, BuiltinSerializerKind,
        CustomEntitySerializerAdapter, EntityBlockPos, EntityCustomPayload, EntityDirection,
        EntityMetadataEntry, EntityMetadataValue, EntityPayloadAdapter, EntityPose, EntityRuntime,
        EntitySemanticCatalog, EntityTypeRegistration, InteractAction, InteractEntityPacket,
        InteractionHand, Quaternionf, SetEntityDataPacket, Vec3d, Vec3f,
        ADVANCED_ADD_ENTITY_CHANNEL, BLOCK_POS_XZ_MAX, BLOCK_POS_XZ_MIN, BLOCK_POS_Y_MAX,
        BLOCK_POS_Y_MIN, MAX_CUSTOM_SERIALIZER_BYTES, MAX_ENTITY_CUSTOM_PAYLOAD_BYTES,
        METADATA_TERMINATOR,
    },
    modded::{
        ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel, QUERY_CHANNEL, SETUP_CHANNEL,
    },
    registry::Snapshot,
    registry_sync::{
        self, FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        SyncLimits, SyncState,
    },
    task_order::{
        ConfigurationTaskBundle, ConfigurationTaskId, ConfigurationTaskRunner, TaskGraphPolicy,
        TaskOrderDeadlines,
    },
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::{BTreeMap, BTreeSet};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid id")
}

fn encode_varint(n: i32, out: &mut Vec<u8>) {
    let mut u = n as u32;
    loop {
        let b = (u & 0x7F) as u8;
        u >>= 7;
        if u == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
}

fn snapshot_bytes(reg: &str, entries: &[(i32, &str)], aliases: &[(&str, &str)]) -> Vec<u8> {
    Snapshot {
        registry: id(reg),
        ids: entries.iter().map(|(k, v)| (*k, id(v))).collect(),
        aliases: aliases.iter().map(|(f, t)| (id(f), id(t))).collect(),
    }
    .encode()
    .expect("valid snapshot")
}

fn start_bytes(regs: &[&str]) -> Vec<u8> {
    FrozenRegistrySyncStartPayload {
        to_access: regs.iter().map(|r| id(r)).collect(),
    }
    .encode()
    .expect("valid start")
}

/// Custom NeoForge entity data serializer that carries a nested entity-type ID
/// plus a 2-byte tag, translating the entity-type ID through `entity_types` both ways.
struct ModContraptionLinkSerializer {
    id: Id,
    fingerprint: u64,
    inbound: bool,
    outbound: bool,
}

impl ModContraptionLinkSerializer {
    fn both_ways() -> Self {
        Self {
            id: id("create:contraption_link"),
            fingerprint: 0xC001_5E01,
            inbound: true,
            outbound: true,
        }
    }
}

impl CustomEntitySerializerAdapter for ModContraptionLinkSerializer {
    fn serializer_id(&self) -> &Id {
        &self.id
    }

    fn semantic_fingerprint(&self) -> u64 {
        self.fingerprint
    }

    fn audit_tag(&self) -> &str {
        "create:contraption-link-v1"
    }

    fn supports_inbound(&self) -> bool {
        self.inbound
    }

    fn supports_outbound(&self) -> bool {
        self.outbound
    }

    fn decode_inbound(
        &self,
        wire_remaining: &[u8],
        entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
    ) -> Result<(Vec<u8>, usize)> {
        if wire_remaining.len() < 6 {
            return Err(Error::Truncated);
        }
        let server_type = i32::from_be_bytes([
            wire_remaining[0],
            wire_remaining[1],
            wire_remaining[2],
            wire_remaining[3],
        ]);
        let entry = entity_types.translate_inbound(server_type)?;
        let mut out = Vec::with_capacity(6);
        out.extend_from_slice(&entry.local_id.to_be_bytes());
        out.extend_from_slice(&wire_remaining[4..6]);
        Ok((out, 6))
    }

    fn encode_outbound(
        &self,
        local: &[u8],
        entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
    ) -> Result<Vec<u8>> {
        if local.len() != 6 {
            return Err(Error::Invalid("contraption link local length"));
        }
        let local_type = u32::from_be_bytes([local[0], local[1], local[2], local[3]]);
        let entry = entity_types.translate_outbound(local_type)?;
        let mut out = Vec::with_capacity(6);
        out.extend_from_slice(&entry.server_id.to_be_bytes());
        out.extend_from_slice(&local[4..6]);
        Ok(out)
    }
}

/// Custom bidirectional adapter for NeoForge `neoforge:advanced_add_entity` or
/// entity-scoped mod payloads. Translates both a nested entity type ID and a
/// nested serializer ID inside its 8-byte payload.
struct ComplexEntityAdapter {
    entity_type: Id,
    channel: Id,
    fingerprint: u64,
    inbound: bool,
    outbound: bool,
}

impl ComplexEntityAdapter {
    fn both_ways(entity_type: &str, channel: &str, fingerprint: u64) -> Self {
        Self {
            entity_type: id(entity_type),
            channel: id(channel),
            fingerprint,
            inbound: true,
            outbound: true,
        }
    }
}

impl EntityPayloadAdapter for ComplexEntityAdapter {
    fn entity_type_id(&self) -> &Id {
        &self.entity_type
    }

    fn channel_id(&self) -> &Id {
        &self.channel
    }

    fn semantic_fingerprint(&self) -> u64 {
        self.fingerprint
    }

    fn audit_tag(&self) -> &str {
        "create:complex-spawn-v1"
    }

    fn supports_inbound(&self) -> bool {
        self.inbound
    }

    fn supports_outbound(&self) -> bool {
        self.outbound
    }

    fn decode_inbound(
        &self,
        wire: &[u8],
        entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        serializers: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
    ) -> Result<Vec<u8>> {
        if wire.len() != 8 {
            return Err(Error::Invalid("complex spawn wire length"));
        }
        let server_type = i32::from_be_bytes([wire[0], wire[1], wire[2], wire[3]]);
        let server_ser = i32::from_be_bytes([wire[4], wire[5], wire[6], wire[7]]);
        let local_type = entity_types.translate_inbound(server_type)?.local_id;
        let local_ser = serializers.translate_inbound(server_ser)?.local_id;
        let mut out = Vec::with_capacity(8);
        out.extend_from_slice(&local_type.to_be_bytes());
        out.extend_from_slice(&local_ser.to_be_bytes());
        Ok(out)
    }

    fn encode_outbound(
        &self,
        local: &[u8],
        entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        serializers: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
    ) -> Result<Vec<u8>> {
        if local.len() != 8 {
            return Err(Error::Invalid("complex spawn local length"));
        }
        let local_type = u32::from_be_bytes([local[0], local[1], local[2], local[3]]);
        let local_ser = u32::from_be_bytes([local[4], local[5], local[6], local[7]]);
        let server_type = entity_types.translate_outbound(local_type)?.server_id;
        let server_ser = serializers.translate_outbound(local_ser)?.server_id;
        let mut out = Vec::with_capacity(8);
        out.extend_from_slice(&server_type.to_be_bytes());
        out.extend_from_slice(&server_ser.to_be_bytes());
        Ok(out)
    }
}

/// Build a full catalog with all 16 built-in serializer kinds, 1 custom
/// serializer, 3 entity types (including one with complex spawn + custom mod
/// channel), and publish it atomically through `ContentTransactionHost` +
/// `RegistrySync`.
fn build_and_publish_full_runtime(
    lifetime: &ContentLifetime,
    entity_alias_policy: AliasPolicy,
    entity_aliases: &[(&str, &str)],
) -> (EntityRuntime, RegistrySync<ContentTransactionHost>, u64) {
    let mut catalog = EntitySemanticCatalog::new();

    let builtins = [
        ("minecraft:byte", 1000, BuiltinSerializerKind::Byte),
        ("minecraft:int", 1001, BuiltinSerializerKind::VarInt),
        ("minecraft:long", 1002, BuiltinSerializerKind::VarLong),
        ("minecraft:float", 1003, BuiltinSerializerKind::Float),
        ("minecraft:string", 1004, BuiltinSerializerKind::String),
        ("minecraft:boolean", 1005, BuiltinSerializerKind::Boolean),
        (
            "minecraft:rotations",
            1006,
            BuiltinSerializerKind::Rotations,
        ),
        ("minecraft:block_pos", 1007, BuiltinSerializerKind::BlockPos),
        (
            "minecraft:optional_block_pos",
            1008,
            BuiltinSerializerKind::OptionalBlockPos,
        ),
        (
            "minecraft:direction",
            1009,
            BuiltinSerializerKind::Direction,
        ),
        (
            "minecraft:optional_uuid",
            1010,
            BuiltinSerializerKind::OptionalUuid,
        ),
        ("minecraft:pose", 1011, BuiltinSerializerKind::Pose),
        (
            "minecraft:optional_unsigned_int",
            1012,
            BuiltinSerializerKind::OptionalUnsignedInt,
        ),
        ("minecraft:vector3", 1013, BuiltinSerializerKind::Vector3),
        (
            "minecraft:quaternion",
            1014,
            BuiltinSerializerKind::Quaternion,
        ),
        (
            "horizon:entity_type_ref",
            1015,
            BuiltinSerializerKind::EntityTypeRef,
        ),
    ];
    for (name, local_id, kind) in builtins {
        catalog
            .register_builtin_serializer(name, local_id, kind, "mc-1.21.1-entity-ser")
            .expect("register builtin serializer");
    }
    catalog
        .register_custom_serializer(2000, Box::new(ModContraptionLinkSerializer::both_ways()))
        .expect("register custom serializer");

    catalog
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0xE771_0001, "mc:pig-v1")
                .unwrap()
                .with_required_serializer("minecraft:byte")
                .unwrap()
                .with_required_serializer("minecraft:int")
                .unwrap(),
        )
        .unwrap();
    catalog
        .register_entity_type(
            EntityTypeRegistration::new(
                "minecraft:armor_stand",
                50,
                0xE771_0002,
                "mc:armor-stand-v1",
            )
            .unwrap()
            .with_required_serializer("minecraft:rotations")
            .unwrap(),
        )
        .unwrap();
    catalog
        .register_entity_type(
            EntityTypeRegistration::new(
                "create:contraption",
                2001,
                0xE771_0003,
                "create:contraption-v1",
            )
            .unwrap()
            .with_required_serializer("create:contraption_link")
            .unwrap()
            .with_complex_spawn(true),
        )
        .unwrap();

    catalog
        .register_payload_adapter(Box::new(ComplexEntityAdapter::both_ways(
            "create:contraption",
            ADVANCED_ADD_ENTITY_CHANNEL,
            0xA001_0001,
        )))
        .unwrap();
    catalog
        .register_payload_adapter(Box::new(ComplexEntityAdapter::both_ways(
            "create:contraption",
            "create:contraption_sync",
            0xA001_0002,
        )))
        .unwrap();

    let (entity_spec, serializer_spec) = catalog
        .build_registry_specs(entity_alias_policy, AliasPolicy::RejectAll, true)
        .expect("build registry specs");
    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![entity_spec, serializer_spec],
    )
    .expect("build inventory");

    let (runtime, consumers) = catalog.build_runtime().expect("build runtime");
    let host = ContentTransactionHost::new(inventory, consumers).expect("build host");
    let mut sync = RegistrySync::new(7, host, SyncLimits::default()).expect("build registry sync");

    // Deliberately non-identity, sparse server IDs to prove real mapping both ways.
    let entity_snapshot = snapshot_bytes(
        "minecraft:entity_type",
        &[
            (77, "minecraft:pig"),
            (19, "minecraft:armor_stand"),
            (401, "create:contraption"),
        ],
        entity_aliases,
    );
    let serializer_snapshot = snapshot_bytes(
        "neoforge:entity_data_serializers",
        &[
            (0, "minecraft:byte"),
            (1, "minecraft:int"),
            (2, "minecraft:long"),
            (3, "minecraft:float"),
            (4, "minecraft:string"),
            (8, "minecraft:boolean"),
            (9, "minecraft:rotations"),
            (10, "minecraft:block_pos"),
            (11, "minecraft:optional_block_pos"),
            (12, "minecraft:direction"),
            (13, "minecraft:optional_uuid"),
            (20, "minecraft:pose"),
            (23, "minecraft:optional_unsigned_int"),
            (27, "minecraft:vector3"),
            (28, "minecraft:quaternion"),
            (300, "horizon:entity_type_ref"),
            (301, "create:contraption_link"),
        ],
        &[],
    );

    // Unpublished runtime fails closed before commit.
    assert_eq!(runtime.active_epoch(), None);

    sync.start(&start_bytes(&[
        "minecraft:entity_type",
        "neoforge:entity_data_serializers",
    ]))
    .expect("start");
    sync.snapshot(&entity_snapshot).expect("entity snapshot");
    sync.snapshot(&serializer_snapshot)
        .expect("serializer snapshot");
    let _ack = sync
        .complete(&FrozenRegistrySyncCompletedPayload.encode())
        .expect("completed");
    assert_eq!(sync.state(), SyncState::Committed);
    let epoch = runtime.active_epoch().expect("published epoch");
    assert_eq!(epoch, 7);
    (runtime, sync, epoch)
}

#[test]
fn add_entity_exact_wire_bytes_and_bidirectional_round_trip() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-test").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    // Independently construct exact MC 1.21.1 ClientboundAddEntityPacket wire bytes:
    // pig at server type ID 77 -> local type ID 101, position (5.5, -60.0, 5.5)
    let uuid = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF,
        0x01,
    ];
    let mut wire = Vec::new();
    encode_varint(42, &mut wire); // entity_id
    wire.extend_from_slice(&uuid);
    encode_varint(77, &mut wire); // server entity_type ID for minecraft:pig
    wire.extend_from_slice(&5.5f64.to_be_bytes());
    wire.extend_from_slice(&(-60.0f64).to_be_bytes());
    wire.extend_from_slice(&5.5f64.to_be_bytes());
    wire.push(12); // pitch
    wire.push(64); // yaw
    wire.push(70); // head_yaw
    encode_varint(3, &mut wire); // data
    wire.extend_from_slice(&120i16.to_be_bytes());
    wire.extend_from_slice(&(-40i16).to_be_bytes());
    wire.extend_from_slice(&0i16.to_be_bytes());

    let decoded = runtime
        .translate_add_entity_inbound(epoch, &lifetime, &wire)
        .expect("inbound add entity");
    assert_eq!(decoded.entity_id, 42);
    assert_eq!(decoded.uuid, uuid);
    assert_eq!(decoded.local_type_id, 101);
    assert_eq!(decoded.type_id, id("minecraft:pig"));
    assert_eq!(decoded.position, Vec3d::new(5.5, -60.0, 5.5).unwrap());
    assert_eq!((decoded.pitch, decoded.yaw, decoded.head_yaw), (12, 64, 70));
    assert_eq!(decoded.data, 3);
    assert_eq!(decoded.velocity, [120, -40, 0]);

    let reencoded = runtime
        .translate_add_entity_outbound(epoch, &lifetime, &decoded)
        .expect("outbound add entity");
    assert_eq!(reencoded, wire);

    // Unknown server entity type fails closed (no vanilla fallback).
    let mut bad_wire = Vec::new();
    encode_varint(42, &mut bad_wire);
    bad_wire.extend_from_slice(&uuid);
    encode_varint(999, &mut bad_wire);
    bad_wire.extend_from_slice(&0.0f64.to_be_bytes());
    bad_wire.extend_from_slice(&0.0f64.to_be_bytes());
    bad_wire.extend_from_slice(&0.0f64.to_be_bytes());
    bad_wire.extend_from_slice(&[0, 0, 0]);
    encode_varint(0, &mut bad_wire);
    bad_wire.extend_from_slice(&[0; 6]);
    assert!(matches!(
        runtime.translate_add_entity_inbound(epoch, &lifetime, &bad_wire),
        Err(Error::Missing(_))
    ));

    // Non-finite f64 coordinate rejected inbound and outbound.
    let mut nan_wire = wire.clone();
    nan_wire[18..26].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        runtime.translate_add_entity_inbound(epoch, &lifetime, &nan_wire),
        Err(Error::Invalid("non-finite entity f64"))
    );

    let mut bad_out = decoded.clone();
    bad_out.position = Vec3d {
        x: f64::INFINITY,
        y: 0.0,
        z: 0.0,
    };
    assert_eq!(
        runtime.translate_add_entity_outbound(epoch, &lifetime, &bad_out),
        Err(Error::Invalid("non-finite entity f64"))
    );

    // Mismatched type_id vs local_type_id rejected outbound.
    let mut mismatch = decoded.clone();
    mismatch.type_id = id("minecraft:armor_stand");
    assert_eq!(
        runtime.translate_add_entity_outbound(epoch, &lifetime, &mismatch),
        Err(Error::Invalid(
            "add entity packet type_id mismatches local_type_id"
        ))
    );

    // Truncated and trailing bytes rejected.
    assert_eq!(
        runtime.translate_add_entity_inbound(epoch, &lifetime, &wire[..wire.len() - 1]),
        Err(Error::Truncated)
    );
    let mut trailing = wire.clone();
    trailing.push(0x00);
    assert_eq!(
        runtime.translate_add_entity_inbound(epoch, &lifetime, &trailing),
        Err(Error::Trailing)
    );
}

#[test]
fn set_entity_data_all_builtin_and_custom_serializers_round_trip() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-meta").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    let sample_uuid = [0xAB; 16];
    let mut custom_local = Vec::new();
    custom_local.extend_from_slice(&2001u32.to_be_bytes()); // local create:contraption
    custom_local.extend_from_slice(&[0xDE, 0xAD]);

    let packet = SetEntityDataPacket {
        entity_id: 9001,
        entries: vec![
            EntityMetadataEntry {
                index: 0,
                local_serializer_id: 1000,
                serializer_id: id("minecraft:byte"),
                value: EntityMetadataValue::Byte(-42),
            },
            EntityMetadataEntry {
                index: 1,
                local_serializer_id: 1001,
                serializer_id: id("minecraft:int"),
                value: EntityMetadataValue::VarInt(-123_456),
            },
            EntityMetadataEntry {
                index: 2,
                local_serializer_id: 1002,
                serializer_id: id("minecraft:long"),
                value: EntityMetadataValue::VarLong(i64::MIN),
            },
            EntityMetadataEntry {
                index: 3,
                local_serializer_id: 1003,
                serializer_id: id("minecraft:float"),
                value: EntityMetadataValue::Float(19.5),
            },
            EntityMetadataEntry {
                index: 4,
                local_serializer_id: 1004,
                serializer_id: id("minecraft:string"),
                value: EntityMetadataValue::String("NeoForge 21.1.248".into()),
            },
            EntityMetadataEntry {
                index: 5,
                local_serializer_id: 1005,
                serializer_id: id("minecraft:boolean"),
                value: EntityMetadataValue::Boolean(true),
            },
            EntityMetadataEntry {
                index: 6,
                local_serializer_id: 1006,
                serializer_id: id("minecraft:rotations"),
                value: EntityMetadataValue::Rotations(Vec3f::new(1.5, -45.0, 90.25).unwrap()),
            },
            EntityMetadataEntry {
                index: 7,
                local_serializer_id: 1007,
                serializer_id: id("minecraft:block_pos"),
                value: EntityMetadataValue::BlockPos(
                    EntityBlockPos::new(-12345, -60, 67890).unwrap(),
                ),
            },
            EntityMetadataEntry {
                index: 8,
                local_serializer_id: 1008,
                serializer_id: id("minecraft:optional_block_pos"),
                value: EntityMetadataValue::OptionalBlockPos(Some(
                    EntityBlockPos::new(BLOCK_POS_XZ_MAX, BLOCK_POS_Y_MIN, BLOCK_POS_XZ_MIN)
                        .unwrap(),
                )),
            },
            EntityMetadataEntry {
                index: 9,
                local_serializer_id: 1008,
                serializer_id: id("minecraft:optional_block_pos"),
                value: EntityMetadataValue::OptionalBlockPos(None),
            },
            EntityMetadataEntry {
                index: 10,
                local_serializer_id: 1009,
                serializer_id: id("minecraft:direction"),
                value: EntityMetadataValue::Direction(EntityDirection::West),
            },
            EntityMetadataEntry {
                index: 11,
                local_serializer_id: 1010,
                serializer_id: id("minecraft:optional_uuid"),
                value: EntityMetadataValue::OptionalUuid(Some(sample_uuid)),
            },
            EntityMetadataEntry {
                index: 12,
                local_serializer_id: 1010,
                serializer_id: id("minecraft:optional_uuid"),
                value: EntityMetadataValue::OptionalUuid(None),
            },
            EntityMetadataEntry {
                index: 13,
                local_serializer_id: 1011,
                serializer_id: id("minecraft:pose"),
                value: EntityMetadataValue::Pose(EntityPose::Inhaling),
            },
            EntityMetadataEntry {
                index: 14,
                local_serializer_id: 1012,
                serializer_id: id("minecraft:optional_unsigned_int"),
                value: EntityMetadataValue::OptionalUnsignedInt(Some(0)),
            },
            EntityMetadataEntry {
                index: 15,
                local_serializer_id: 1012,
                serializer_id: id("minecraft:optional_unsigned_int"),
                value: EntityMetadataValue::OptionalUnsignedInt(None),
            },
            EntityMetadataEntry {
                index: 16,
                local_serializer_id: 1013,
                serializer_id: id("minecraft:vector3"),
                value: EntityMetadataValue::Vector3(Vec3f::new(-0.5, 2.0, 3.25).unwrap()),
            },
            EntityMetadataEntry {
                index: 17,
                local_serializer_id: 1014,
                serializer_id: id("minecraft:quaternion"),
                value: EntityMetadataValue::Quaternion(
                    Quaternionf::new(
                        0.0,
                        std::f32::consts::FRAC_1_SQRT_2,
                        0.0,
                        std::f32::consts::FRAC_1_SQRT_2,
                    )
                    .unwrap(),
                ),
            },
            EntityMetadataEntry {
                index: 18,
                local_serializer_id: 1015,
                serializer_id: id("horizon:entity_type_ref"),
                value: EntityMetadataValue::EntityTypeRef {
                    local_type_id: 101,
                    type_id: id("minecraft:pig"),
                },
            },
            EntityMetadataEntry {
                index: 19,
                local_serializer_id: 2000,
                serializer_id: id("create:contraption_link"),
                value: EntityMetadataValue::Custom {
                    serializer_id: id("create:contraption_link"),
                    data: custom_local,
                },
            },
        ],
    };

    let wire = runtime
        .translate_set_entity_data_outbound(epoch, &lifetime, &packet)
        .expect("outbound set entity data");
    assert_eq!(*wire.last().unwrap(), METADATA_TERMINATOR);

    let decoded = runtime
        .translate_set_entity_data_inbound(epoch, &lifetime, &wire)
        .expect("inbound set entity data");
    assert_eq!(decoded, packet);
}

#[test]
fn set_entity_data_refuses_malformed_unknown_duplicate_and_out_of_range_inputs() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-neg").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    // Missing 0xFF terminator -> Truncated
    let mut no_term = Vec::new();
    encode_varint(1, &mut no_term);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &no_term),
        Err(Error::Truncated)
    );

    // Trailing byte after 0xFF -> Trailing
    let mut trailing = Vec::new();
    encode_varint(1, &mut trailing);
    trailing.push(METADATA_TERMINATOR);
    trailing.push(0x01);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &trailing),
        Err(Error::Trailing)
    );

    // Duplicate metadata index on inbound -> Duplicate
    let mut dup = Vec::new();
    encode_varint(1, &mut dup);
    dup.push(0); // index 0
    encode_varint(0, &mut dup); // server serializer 0 (byte)
    dup.push(1);
    dup.push(0); // duplicate index 0
    encode_varint(0, &mut dup);
    dup.push(2);
    dup.push(METADATA_TERMINATOR);
    assert!(matches!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &dup),
        Err(Error::Duplicate(_))
    ));

    // Unknown server serializer ID -> Missing
    let mut unknown_ser = Vec::new();
    encode_varint(1, &mut unknown_ser);
    unknown_ser.push(0);
    encode_varint(9999, &mut unknown_ser);
    unknown_ser.push(0);
    unknown_ser.push(METADATA_TERMINATOR);
    assert!(matches!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &unknown_ser),
        Err(Error::Missing(_))
    ));

    // Invalid boolean byte 0x02 -> Invalid
    let mut bad_bool = Vec::new();
    encode_varint(1, &mut bad_bool);
    bad_bool.push(0);
    encode_varint(8, &mut bad_bool); // server serializer 8 (boolean)
    bad_bool.push(2);
    bad_bool.push(METADATA_TERMINATOR);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &bad_bool),
        Err(Error::Invalid("entity boolean byte"))
    );

    // Invalid direction ordinal 6 -> Invalid
    let mut bad_dir = Vec::new();
    encode_varint(1, &mut bad_dir);
    bad_dir.push(0);
    encode_varint(12, &mut bad_dir); // server serializer 12 (direction)
    encode_varint(6, &mut bad_dir);
    bad_dir.push(METADATA_TERMINATOR);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &bad_dir),
        Err(Error::Invalid("entity direction ordinal"))
    );

    // Invalid pose ordinal 18 -> Invalid
    let mut bad_pose = Vec::new();
    encode_varint(1, &mut bad_pose);
    bad_pose.push(0);
    encode_varint(20, &mut bad_pose); // server serializer 20 (pose)
    encode_varint(18, &mut bad_pose);
    bad_pose.push(METADATA_TERMINATOR);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &bad_pose),
        Err(Error::Invalid("entity pose ordinal"))
    );

    // Negative optional unsigned int -> Invalid
    let mut bad_opt_uint = Vec::new();
    encode_varint(1, &mut bad_opt_uint);
    bad_opt_uint.push(0);
    encode_varint(23, &mut bad_opt_uint); // server serializer 23 (optional_unsigned_int)
    encode_varint(-1, &mut bad_opt_uint);
    bad_opt_uint.push(METADATA_TERMINATOR);
    assert_eq!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &bad_opt_uint),
        Err(Error::Invalid("negative optional unsigned int"))
    );

    // Outbound value variant mismatch -> Invalid
    let mismatched = SetEntityDataPacket {
        entity_id: 1,
        entries: vec![EntityMetadataEntry {
            index: 0,
            local_serializer_id: 1000,
            serializer_id: id("minecraft:byte"),
            value: EntityMetadataValue::Boolean(true),
        }],
    };
    assert_eq!(
        runtime.translate_set_entity_data_outbound(epoch, &lifetime, &mismatched),
        Err(Error::Invalid(
            "entity metadata value kind mismatches serializer kind"
        ))
    );

    // Outbound reserved index 0xFF -> Invalid
    let reserved_idx = SetEntityDataPacket {
        entity_id: 1,
        entries: vec![EntityMetadataEntry {
            index: METADATA_TERMINATOR,
            local_serializer_id: 1000,
            serializer_id: id("minecraft:byte"),
            value: EntityMetadataValue::Byte(1),
        }],
    };
    assert_eq!(
        runtime.translate_set_entity_data_outbound(epoch, &lifetime, &reserved_idx),
        Err(Error::Invalid("entity metadata index 0xFF is reserved"))
    );

    // Outbound custom serializer over size cap -> Limit
    let oversized_custom = SetEntityDataPacket {
        entity_id: 1,
        entries: vec![EntityMetadataEntry {
            index: 0,
            local_serializer_id: 2000,
            serializer_id: id("create:contraption_link"),
            value: EntityMetadataValue::Custom {
                serializer_id: id("create:contraption_link"),
                data: vec![0u8; MAX_CUSTOM_SERIALIZER_BYTES + 1],
            },
        }],
    };
    assert_eq!(
        runtime.translate_set_entity_data_outbound(epoch, &lifetime, &oversized_custom),
        Err(Error::Limit("custom entity serializer"))
    );
}

#[test]
fn advanced_add_entity_and_entity_custom_payload_bidirectional() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-complex").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    // Local semantic payload: local_type = 101 (pig), local_serializer = 2000 (create:contraption_link)
    let mut local_payload = Vec::new();
    local_payload.extend_from_slice(&101u32.to_be_bytes());
    local_payload.extend_from_slice(&2000u32.to_be_bytes());

    let adv = AdvancedAddEntityPacket {
        entity_id: 555,
        local_type_id: 2001,
        type_id: id("create:contraption"),
        semantic_payload: local_payload.clone(),
    };
    let wire = runtime
        .translate_advanced_add_entity_outbound(epoch, &lifetime, &adv)
        .expect("outbound advanced add entity");

    // Verify wire bytes independently: entity_id (555) + len(8) + server_type(77) + server_ser(301)
    let mut expected_wire = Vec::new();
    encode_varint(555, &mut expected_wire);
    encode_varint(8, &mut expected_wire);
    expected_wire.extend_from_slice(&77i32.to_be_bytes());
    expected_wire.extend_from_slice(&301i32.to_be_bytes());
    assert_eq!(wire, expected_wire);

    let decoded = runtime
        .translate_advanced_add_entity_inbound(epoch, &lifetime, 2001, &wire)
        .expect("inbound advanced add entity");
    assert_eq!(decoded, adv);

    // Entity type without supports_complex_spawn (minecraft:pig = 101) fails closed.
    assert_eq!(
        runtime.translate_advanced_add_entity_inbound(epoch, &lifetime, 101, &wire),
        Err(Error::Invalid(
            "entity type does not support neoforge:advanced_add_entity"
        ))
    );

    // Entity-scoped custom payload on create:contraption_sync
    let custom = EntityCustomPayload {
        entity_id: 555,
        local_type_id: 2001,
        type_id: id("create:contraption"),
        channel: id("create:contraption_sync"),
        semantic_payload: local_payload,
    };
    let custom_wire = runtime
        .translate_entity_payload_outbound(epoch, &lifetime, &custom)
        .expect("outbound entity custom payload");
    let custom_decoded = runtime
        .translate_entity_payload_inbound(
            epoch,
            &lifetime,
            &id("create:contraption_sync"),
            &custom_wire,
        )
        .expect("inbound entity custom payload");
    assert_eq!(custom_decoded, custom);

    // Unregistered channel fails closed.
    assert!(matches!(
        runtime.translate_entity_payload_inbound(
            epoch,
            &lifetime,
            &id("create:unknown_channel"),
            &custom_wire
        ),
        Err(Error::Missing(_))
    ));

    // Over-limit payload fails closed.
    let mut huge = custom.clone();
    huge.semantic_payload = vec![0u8; MAX_ENTITY_CUSTOM_PAYLOAD_BYTES + 1];
    assert_eq!(
        runtime.translate_entity_payload_outbound(epoch, &lifetime, &huge),
        Err(Error::Limit("entity custom payload"))
    );
}

#[test]
fn interact_entity_packet_all_actions_and_refusals() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-interact").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    let cases = [
        InteractEntityPacket {
            entity_id: 7,
            local_type_id: 101,
            type_id: id("minecraft:pig"),
            action: InteractAction::Interact(InteractionHand::MainHand),
            sneaking: false,
        },
        InteractEntityPacket {
            entity_id: 8,
            local_type_id: 50,
            type_id: id("minecraft:armor_stand"),
            action: InteractAction::Attack,
            sneaking: true,
        },
        InteractEntityPacket {
            entity_id: 9,
            local_type_id: 2001,
            type_id: id("create:contraption"),
            action: InteractAction::InteractAt {
                target: Vec3f::new(0.25, 1.5, -0.75).unwrap(),
                hand: InteractionHand::OffHand,
            },
            sneaking: true,
        },
    ];
    let server_types = [77, 19, 401];

    for (pkt, server_type) in cases.iter().zip(server_types) {
        let wire = runtime
            .translate_interact_outbound(epoch, &lifetime, pkt)
            .expect("outbound interact");
        let decoded = runtime
            .translate_interact_inbound(epoch, &lifetime, server_type, &wire)
            .expect("inbound interact");
        assert_eq!(&decoded, pkt);
    }

    // Invalid action discriminant 3 rejected.
    let mut bad_action = Vec::new();
    encode_varint(7, &mut bad_action);
    encode_varint(3, &mut bad_action);
    bad_action.push(0);
    assert_eq!(
        runtime.translate_interact_inbound(epoch, &lifetime, 77, &bad_action),
        Err(Error::Invalid("interact entity action kind"))
    );

    // Invalid hand ordinal 2 rejected.
    let mut bad_hand = Vec::new();
    encode_varint(7, &mut bad_hand);
    encode_varint(0, &mut bad_hand);
    encode_varint(2, &mut bad_hand);
    bad_hand.push(0);
    assert_eq!(
        runtime.translate_interact_inbound(epoch, &lifetime, 77, &bad_hand),
        Err(Error::Invalid("interaction hand ordinal"))
    );

    // Unmapped local entity type rejected on outbound.
    let unmapped = InteractEntityPacket {
        entity_id: 7,
        local_type_id: 9999,
        type_id: id("minecraft:pig"),
        action: InteractAction::Attack,
        sneaking: false,
    };
    assert!(matches!(
        runtime.translate_interact_outbound(epoch, &lifetime, &unmapped),
        Err(Error::Missing(_))
    ));
}

#[test]
fn block_pos_packing_and_bounds() {
    let corners = [
        EntityBlockPos::new(0, 0, 0).unwrap(),
        EntityBlockPos::new(-1, -60, -1).unwrap(),
        EntityBlockPos::new(BLOCK_POS_XZ_MAX, BLOCK_POS_Y_MAX, BLOCK_POS_XZ_MAX).unwrap(),
        EntityBlockPos::new(BLOCK_POS_XZ_MIN, BLOCK_POS_Y_MIN, BLOCK_POS_XZ_MIN).unwrap(),
    ];
    for pos in corners {
        let packed = pos.pack().unwrap();
        assert_eq!(EntityBlockPos::unpack(packed), pos);
    }
    assert!(EntityBlockPos::new(BLOCK_POS_XZ_MAX + 1, 0, 0).is_err());
    assert!(EntityBlockPos::new(0, BLOCK_POS_Y_MAX + 1, 0).is_err());
    assert!(EntityBlockPos::new(0, BLOCK_POS_Y_MIN - 1, 0).is_err());
    assert!(EntityBlockPos::new(0, 0, BLOCK_POS_XZ_MIN - 1).is_err());
}

#[test]
fn catalog_refuses_one_way_adapters_and_dangling_dependencies() {
    let mut catalog = EntitySemanticCatalog::new();

    // One-way custom serializer (inbound only) refused.
    let one_way_ser = ModContraptionLinkSerializer {
        id: id("mod:read_only_ser"),
        fingerprint: 1,
        inbound: true,
        outbound: false,
    };
    assert_eq!(
        catalog
            .register_custom_serializer(1, Box::new(one_way_ser))
            .err(),
        Some(Error::Invalid(
            "custom entity serializer adapter must support both inbound and outbound"
        ))
    );

    // One-way payload adapter (outbound only) refused.
    let one_way_payload = ComplexEntityAdapter {
        entity_type: id("minecraft:pig"),
        channel: id(ADVANCED_ADD_ENTITY_CHANNEL),
        fingerprint: 1,
        inbound: false,
        outbound: true,
    };
    assert_eq!(
        catalog
            .register_payload_adapter(Box::new(one_way_payload))
            .err(),
        Some(Error::Invalid(
            "entity payload adapter must support both inbound and outbound"
        ))
    );

    // Entity type with unregistered required serializer fails closure.
    catalog
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 1, "mc:pig")
                .unwrap()
                .with_required_serializer("minecraft:byte")
                .unwrap(),
        )
        .unwrap();
    assert!(matches!(
        catalog.build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true),
        Err(Error::Missing(_))
    ));

    // Register serializer, then declare complex spawn without adapter -> fails closure.
    catalog
        .register_builtin_serializer("minecraft:byte", 1000, BuiltinSerializerKind::Byte, "mc:b")
        .unwrap();
    catalog
        .register_entity_type(
            EntityTypeRegistration::new("create:contraption", 2001, 2, "create:c")
                .unwrap()
                .with_complex_spawn(true),
        )
        .unwrap();
    assert!(matches!(
        catalog.build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true),
        Err(Error::Missing(_))
    ));
}

#[test]
fn revocation_lifetime_rotation_and_task_runner_teardown_fail_closed() {
    let lifetime1 = ContentLifetime::baseline(1, "horizon-entities-life").unwrap();
    let (runtime, sync, epoch) =
        build_and_publish_full_runtime(&lifetime1, AliasPolicy::RejectAll, &[]);

    let interact = InteractEntityPacket {
        entity_id: 1,
        local_type_id: 101,
        type_id: id("minecraft:pig"),
        action: InteractAction::Attack,
        sneaking: false,
    };
    assert!(runtime
        .translate_interact_outbound(epoch, &lifetime1, &interact)
        .is_ok());

    // Wrong epoch fails closed.
    assert_eq!(
        runtime.translate_interact_outbound(epoch + 1, &lifetime1, &interact),
        Err(Error::State("packet path epoch or lifetime mismatch"))
    );

    // Wrong lifetime fails closed.
    let lifetime2 = ContentLifetime::baseline(2, "horizon-entities-life").unwrap();
    assert_eq!(
        runtime.translate_interact_outbound(epoch, &lifetime2, &interact),
        Err(Error::State("packet path epoch or lifetime mismatch"))
    );

    // Rotating lifetime on ContentTransactionHost immediately revokes all 4 entity endpoints.
    let mut host = sync.into_host();
    host.rotate_lifetime(lifetime2);
    assert_eq!(runtime.active_epoch(), None);
    assert_eq!(
        runtime.translate_interact_outbound(epoch, &lifetime1, &interact),
        Err(Error::State("packet path has no published content"))
    );
    // Active-table check precedes wire parsing on translate_entity_payload_inbound too.
    assert_eq!(
        runtime.translate_entity_payload_inbound(
            epoch,
            &lifetime1,
            &id("create:contraption_sync"),
            &[],
        ),
        Err(Error::State("entity packet path has no published content"))
    );
}

#[test]
fn configuration_task_runner_disconnect_revokes_published_entity_runtime() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-runner").unwrap();
    let mut catalog = EntitySemanticCatalog::new();
    catalog
        .register_builtin_serializer("minecraft:byte", 1000, BuiltinSerializerKind::Byte, "mc:b")
        .unwrap();
    catalog
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0xE771_0001, "mc:pig")
                .unwrap()
                .with_required_serializer("minecraft:byte")
                .unwrap(),
        )
        .unwrap();

    let (entity_spec, ser_spec) = catalog
        .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
        .unwrap();
    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![entity_spec, ser_spec],
    )
    .unwrap();
    let (runtime, consumers) = catalog.build_runtime().unwrap();
    let host = ContentTransactionHost::new(inventory, consumers).unwrap();
    let epoch = 15;
    let sync = RegistrySync::new(epoch, host, SyncLimits::default()).unwrap();

    let bundle = ConfigurationTaskBundle::new().with_registry_sync(sync);
    let policy = TaskGraphPolicy {
        required_tasks: BTreeSet::from([ConfigurationTaskId::SyncRegistries]),
        deadlines: TaskOrderDeadlines::default(),
    };
    let mut runner =
        ConfigurationTaskRunner::new(epoch, MINECRAFT, PROTOCOL, NEOFORGE, bundle, policy, 0)
            .unwrap();

    let query = ModdedQuery {
        phases: BTreeMap::new(),
    }
    .encode()
    .unwrap();
    runner.receive(QUERY_CHANNEL, &query, 10).unwrap();

    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            BTreeMap::from([
                (
                    id(registry_sync::START_CHANNEL),
                    NetworkChannel {
                        id: id(registry_sync::START_CHANNEL),
                        chosen_version: registry_sync::VERSION.into(),
                    },
                ),
                (
                    id(registry_sync::SNAPSHOT_CHANNEL),
                    NetworkChannel {
                        id: id(registry_sync::SNAPSHOT_CHANNEL),
                        chosen_version: registry_sync::VERSION.into(),
                    },
                ),
                (
                    id(registry_sync::COMPLETED_CHANNEL),
                    NetworkChannel {
                        id: id(registry_sync::COMPLETED_CHANNEL),
                        chosen_version: registry_sync::VERSION.into(),
                    },
                ),
            ]),
        )]),
    }
    .encode()
    .unwrap();
    runner.receive(SETUP_CHANNEL, &setup, 20).unwrap();

    runner
        .receive(
            registry_sync::START_CHANNEL,
            &start_bytes(&["minecraft:entity_type", "neoforge:entity_data_serializers"]),
            30,
        )
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &snapshot_bytes("minecraft:entity_type", &[(77, "minecraft:pig")], &[]),
            40,
        )
        .unwrap();
    runner
        .receive(
            registry_sync::SNAPSHOT_CHANNEL,
            &snapshot_bytes(
                "neoforge:entity_data_serializers",
                &[(0, "minecraft:byte")],
                &[],
            ),
            50,
        )
        .unwrap();
    let acks = runner
        .receive(
            registry_sync::COMPLETED_CHANNEL,
            &FrozenRegistrySyncCompletedPayload.encode(),
            60,
        )
        .unwrap();
    assert_eq!(acks.len(), 1);
    assert_eq!(runtime.active_epoch(), Some(epoch));

    let pkt = InteractEntityPacket {
        entity_id: 1,
        local_type_id: 101,
        type_id: id("minecraft:pig"),
        action: InteractAction::Attack,
        sneaking: false,
    };
    assert!(runtime
        .translate_interact_outbound(epoch, &lifetime, &pkt)
        .is_ok());

    // Any later unknown channel/task in ConfigurationTaskRunner poisons the
    // runner and automatically tears down all 4 entity endpoints via clear_epoch.
    let err = runner.receive("unknown:unhandled_task", &[], 70);
    assert!(err.is_err());
    assert_eq!(runtime.active_epoch(), None);
    assert_eq!(
        runtime.translate_interact_outbound(epoch, &lifetime, &pkt),
        Err(Error::State("packet path has no published content"))
    );
}

#[test]
fn alias_policy_and_cross_registry_dependency_closure() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-alias").unwrap();

    // ExplicitMap accepts audited alias old:hog -> minecraft:pig.
    let mut allowed = BTreeMap::new();
    allowed.insert(id("old:hog"), id("minecraft:pig"));
    let (runtime, _sync, epoch) = build_and_publish_full_runtime(
        &lifetime,
        AliasPolicy::ExplicitMap(allowed),
        &[("old:hog", "minecraft:pig")],
    );
    assert_eq!(runtime.active_epoch(), Some(epoch));

    // Cross-registry dependency closure: syncing minecraft:pig without its
    // required minecraft:byte serializer fails validation and leaves runtime unpublished.
    let mut catalog = EntitySemanticCatalog::new();
    catalog
        .register_builtin_serializer("minecraft:byte", 1000, BuiltinSerializerKind::Byte, "mc:b")
        .unwrap();
    catalog
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0xE771_0001, "mc:pig")
                .unwrap()
                .with_required_serializer("minecraft:byte")
                .unwrap(),
        )
        .unwrap();
    let (entity_spec, ser_spec) = catalog
        .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, false)
        .unwrap();
    let inventory = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![entity_spec, ser_spec],
    )
    .unwrap();
    let (runtime2, consumers2) = catalog.build_runtime().unwrap();
    let host2 = ContentTransactionHost::new(inventory, consumers2).unwrap();
    let mut sync2 = RegistrySync::new(2, host2, SyncLimits::default()).unwrap();

    sync2
        .start(&start_bytes(&["minecraft:entity_type"]))
        .unwrap();
    sync2
        .snapshot(&snapshot_bytes(
            "minecraft:entity_type",
            &[(77, "minecraft:pig")],
            &[],
        ))
        .unwrap();
    assert!(sync2
        .complete(&FrozenRegistrySyncCompletedPayload.encode())
        .is_err());
    assert_eq!(runtime2.active_epoch(), None);
}

#[test]
fn canonical_entity_packet_paths_match_domains_and_directions() {
    let p1 = entity_type_inbound_path().unwrap();
    let p2 = entity_type_outbound_path().unwrap();
    let p3 = entity_serializer_inbound_path().unwrap();
    let p4 = entity_serializer_outbound_path().unwrap();

    assert_eq!(p1.domain, ContentDomain::EntityType);
    assert_eq!(p2.domain, ContentDomain::EntityType);
    assert_eq!(p3.domain, ContentDomain::EntityDataSerializer);
    assert_eq!(p4.domain, ContentDomain::EntityDataSerializer);
    assert_ne!(p1.direction, p2.direction);
    assert_ne!(p3.direction, p4.direction);
}

#[test]
fn consumer_stage_rejects_mismatched_fingerprint_table() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-stage").unwrap();

    // Build catalog A with fingerprint 0x1111, but inventory B with fingerprint 0x2222.
    let mut cat_a = EntitySemanticCatalog::new();
    cat_a
        .register_builtin_serializer("minecraft:byte", 1000, BuiltinSerializerKind::Byte, "mc:b")
        .unwrap();
    cat_a
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0x1111, "mc:pig").unwrap(),
        )
        .unwrap();

    let mut cat_b = EntitySemanticCatalog::new();
    cat_b
        .register_builtin_serializer("minecraft:byte", 1000, BuiltinSerializerKind::Byte, "mc:b")
        .unwrap();
    cat_b
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0x2222, "mc:pig").unwrap(),
        )
        .unwrap();

    let (entity_spec_b, ser_spec_b) = cat_b
        .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
        .unwrap();
    let inventory_b = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![entity_spec_b, ser_spec_b],
    )
    .unwrap();

    let (runtime_a, consumers_a): (EntityRuntime, Vec<Box<dyn ContentPacketPathConsumer>>) =
        cat_a.build_runtime().unwrap();
    let host = ContentTransactionHost::new(inventory_b, consumers_a).unwrap();
    let mut sync = RegistrySync::new(9, host, SyncLimits::default()).unwrap();

    sync.start(&start_bytes(&[
        "minecraft:entity_type",
        "neoforge:entity_data_serializers",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:entity_type",
        &[(77, "minecraft:pig")],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "neoforge:entity_data_serializers",
        &[(0, "minecraft:byte")],
        &[],
    ))
    .unwrap();

    // Commit MUST fail during stage because the staged table's fingerprint
    // disagrees with the catalog adapter's verified fingerprint, rolling back all consumers.
    assert_eq!(
        sync.complete(&FrozenRegistrySyncCompletedPayload.encode()),
        Err(Error::Invalid(
            "published entity type entry mismatches catalog adapter"
        ))
    );
    assert_eq!(runtime_a.active_epoch(), None);
}

#[test]
fn custom_serializer_uses_raw_buffer_framing_and_enforces_consumed_bounds() {
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-raw-framing").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);

    // Custom serializer entry (index 5, local serializer 2000 -> server serializer 301)
    // followed immediately by a vanilla Byte entry (index 6, local serializer 1000 -> server 0).
    // Local payload: local_type 101 (minecraft:pig -> server_id 77) + tag [0xAB, 0xCD].
    let mut custom_local = Vec::new();
    custom_local.extend_from_slice(&101u32.to_be_bytes());
    custom_local.extend_from_slice(&[0xAB, 0xCD]);

    let packet = SetEntityDataPacket {
        entity_id: 7,
        entries: vec![
            EntityMetadataEntry {
                index: 5,
                local_serializer_id: 2000,
                serializer_id: id("create:contraption_link"),
                value: EntityMetadataValue::Custom {
                    serializer_id: id("create:contraption_link"),
                    data: custom_local,
                },
            },
            EntityMetadataEntry {
                index: 6,
                local_serializer_id: 1000,
                serializer_id: id("minecraft:byte"),
                value: EntityMetadataValue::Byte(42),
            },
        ],
    };

    let wire = runtime
        .translate_set_entity_data_outbound(epoch, &lifetime, &packet)
        .expect("outbound raw custom serializer");

    // Verify exact MC 1.21.1 / NeoForge 21.1.248 SynchedEntityData.DataValue layout:
    // NO outer VarInt length prefix before the 6-byte custom serializer value.
    let mut expected_wire = Vec::new();
    encode_varint(7, &mut expected_wire); // entity_id
    expected_wire.push(5); // index 5
    encode_varint(301, &mut expected_wire); // server serializer ID for create:contraption_link
    expected_wire.extend_from_slice(&77i32.to_be_bytes()); // raw 4-byte server entity_type ID
    expected_wire.extend_from_slice(&[0xAB, 0xCD]); // raw 2-byte tag
    expected_wire.push(6); // index 6
    encode_varint(0, &mut expected_wire); // server serializer ID for minecraft:byte
    expected_wire.push(42); // byte value
    expected_wire.push(METADATA_TERMINATOR); // 0xFF
    assert_eq!(wire, expected_wire);

    let decoded = runtime
        .translate_set_entity_data_inbound(epoch, &lifetime, &wire)
        .expect("inbound raw custom serializer");
    assert_eq!(decoded, packet);

    // An adapter that reports consuming more bytes than remain must fail closed.
    struct OverconsumingSerializer {
        id: Id,
    }
    impl CustomEntitySerializerAdapter for OverconsumingSerializer {
        fn serializer_id(&self) -> &Id {
            &self.id
        }
        fn semantic_fingerprint(&self) -> u64 {
            0x0BAD_C0DE
        }
        fn audit_tag(&self) -> &str {
            "test:overconsume-v1"
        }
        fn decode_inbound(
            &self,
            wire_remaining: &[u8],
            _entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> Result<(Vec<u8>, usize)> {
            Ok((vec![1], wire_remaining.len() + 1))
        }
        fn encode_outbound(
            &self,
            local: &[u8],
            _entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> Result<Vec<u8>> {
            Ok(local.to_vec())
        }
    }

    let mut bad_cat = EntitySemanticCatalog::new();
    bad_cat
        .register_custom_serializer(
            3000,
            Box::new(OverconsumingSerializer {
                id: id("modtest:overconsume"),
            }),
        )
        .unwrap();
    bad_cat
        .register_entity_type(
            EntityTypeRegistration::new("minecraft:pig", 101, 0xE001, "mc:pig")
                .unwrap()
                .with_required_serializer("modtest:overconsume")
                .unwrap(),
        )
        .unwrap();
    let (e_spec, s_spec) = bad_cat
        .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
        .unwrap();
    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![e_spec, s_spec],
    )
    .unwrap();
    let (bad_runtime, consumers) = bad_cat.build_runtime().unwrap();
    let host = ContentTransactionHost::new(inv, consumers).unwrap();
    let mut sync = RegistrySync::new(11, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&[
        "minecraft:entity_type",
        "neoforge:entity_data_serializers",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:entity_type",
        &[(77, "minecraft:pig")],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "neoforge:entity_data_serializers",
        &[(50, "modtest:overconsume")],
        &[],
    ))
    .unwrap();
    let _ = sync
        .complete(&FrozenRegistrySyncCompletedPayload.encode())
        .unwrap();
    let bad_epoch = bad_runtime.active_epoch().unwrap();

    let mut bad_wire = Vec::new();
    encode_varint(1, &mut bad_wire);
    bad_wire.push(0);
    encode_varint(50, &mut bad_wire);
    bad_wire.push(0x99);
    bad_wire.push(METADATA_TERMINATOR);
    assert!(matches!(
        bad_runtime.translate_set_entity_data_inbound(bad_epoch, &lifetime, &bad_wire),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn advanced_add_entity_symmetry_and_generic_payload_refusal() {
    // 1. Catalog symmetry: registering neoforge:advanced_add_entity adapter on an
    // entity type with supports_complex_spawn == false must be refused.
    let mut cat = EntitySemanticCatalog::new();
    cat.register_entity_type(
        EntityTypeRegistration::new("minecraft:pig", 101, 0xE001, "mc:pig")
            .unwrap()
            .with_complex_spawn(false),
    )
    .unwrap();
    cat.register_payload_adapter(Box::new(ComplexEntityAdapter::both_ways(
        "minecraft:pig",
        ADVANCED_ADD_ENTITY_CHANNEL,
        0xCAFE_1234,
    )))
    .unwrap();
    assert!(matches!(
        cat.build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true),
        Err(Error::Invalid(_))
    ));

    // 2. Generic entity payload path must refuse neoforge:advanced_add_entity both ways.
    let lifetime = ContentLifetime::baseline(1, "horizon-entities-adv-refuse").unwrap();
    let (runtime, _sync, epoch) =
        build_and_publish_full_runtime(&lifetime, AliasPolicy::RejectAll, &[]);
    let adv_channel = id(ADVANCED_ADD_ENTITY_CHANNEL);

    assert!(matches!(
        runtime.translate_entity_payload_inbound(epoch, &lifetime, &adv_channel, &[0, 0, 0]),
        Err(Error::Invalid(_))
    ));
    let bogus_payload = EntityCustomPayload {
        entity_id: 99,
        local_type_id: 102,
        type_id: id("create:contraption"),
        channel: adv_channel,
        semantic_payload: vec![0; 8],
    };
    assert!(matches!(
        runtime.translate_entity_payload_outbound(epoch, &lifetime, &bogus_payload),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn reentrant_revocation_during_custom_adapter_callback_fails_closed() {
    use std::cell::RefCell;
    use std::rc::Rc;

    type RevokeCallback = Rc<RefCell<Option<Box<dyn FnMut()>>>>;

    struct RevokingSerializer {
        id: Id,
        revoke_cb: RevokeCallback,
    }
    impl CustomEntitySerializerAdapter for RevokingSerializer {
        fn serializer_id(&self) -> &Id {
            &self.id
        }
        fn semantic_fingerprint(&self) -> u64 {
            0xD15C_0AEC
        }
        fn audit_tag(&self) -> &str {
            "test:reentrant-revoke-v1"
        }
        fn decode_inbound(
            &self,
            wire_remaining: &[u8],
            _entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> Result<(Vec<u8>, usize)> {
            if wire_remaining.is_empty() {
                return Err(Error::Truncated);
            }
            if let Some(cb) = self.revoke_cb.borrow_mut().as_mut() {
                cb();
            }
            Ok((vec![wire_remaining[0]], 1))
        }
        fn encode_outbound(
            &self,
            local: &[u8],
            _entity_types: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> Result<Vec<u8>> {
            Ok(local.to_vec())
        }
    }

    let lifetime = ContentLifetime::baseline(1, "horizon-entities-reentrant").unwrap();
    let revoke_cb: RevokeCallback = Rc::new(RefCell::new(None));

    let mut cat = EntitySemanticCatalog::new();
    cat.register_custom_serializer(
        4000,
        Box::new(RevokingSerializer {
            id: id("modtest:revoking"),
            revoke_cb: Rc::clone(&revoke_cb),
        }),
    )
    .unwrap();
    cat.register_entity_type(
        EntityTypeRegistration::new("minecraft:pig", 101, 0xE001, "mc:pig")
            .unwrap()
            .with_required_serializer("modtest:revoking")
            .unwrap(),
    )
    .unwrap();
    let (e_spec, s_spec) = cat
        .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
        .unwrap();
    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![e_spec, s_spec],
    )
    .unwrap();
    let (runtime, consumers) = cat.build_runtime().unwrap();
    let host = ContentTransactionHost::new(inv, consumers).unwrap();
    let mut sync = RegistrySync::new(12, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&[
        "minecraft:entity_type",
        "neoforge:entity_data_serializers",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:entity_type",
        &[(77, "minecraft:pig")],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "neoforge:entity_data_serializers",
        &[(88, "modtest:revoking")],
        &[],
    ))
    .unwrap();
    let _ = sync
        .complete(&FrozenRegistrySyncCompletedPayload.encode())
        .unwrap();
    let host = Rc::new(RefCell::new(sync.into_host()));
    let epoch = runtime.active_epoch().expect("published");

    // Arm the callback to revoke the active lifetime mid-decode.
    let host_for_cb = Rc::clone(&host);
    *revoke_cb.borrow_mut() = Some(Box::new(move || {
        let next_lifetime = ContentLifetime::baseline(2, "horizon-entities-reentrant-2").unwrap();
        host_for_cb.borrow_mut().rotate_lifetime(next_lifetime);
    }));

    let mut wire = Vec::new();
    encode_varint(10, &mut wire);
    wire.push(0); // index 0
    encode_varint(88, &mut wire); // server serializer 88
    wire.push(0x42); // 1 raw byte
    wire.push(METADATA_TERMINATOR);

    // Re-entrant rotation must NOT panic and must NOT be silently dropped:
    // the epoch is revoked and the in-flight translation fails closed with Error::State.
    assert!(matches!(
        runtime.translate_set_entity_data_inbound(epoch, &lifetime, &wire),
        Err(Error::State(_))
    ));
    assert_eq!(runtime.active_epoch(), None);
}
