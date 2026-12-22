//! Bidirectional semantic adapters for Minecraft 1.21.1 / NeoForge 21.1.248
//! entity types, entity data serializers, and entity payload paths
//! (`GOAL.md` step 22, `entities`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! This module plugs directly into [`crate::content_transaction::ContentTransactionHost`]
//! and [`crate::registry_sync::RegistrySync`] / [`crate::task_order::ConfigurationTaskRunner`]:
//! - Declares verified **both-way** (`Inbound` and `Outbound`) packet paths for
//!   [`ContentDomain::EntityType`] (`minecraft:entity_type`) and
//!   [`ContentDomain::EntityDataSerializer`] (`neoforge:entity_data_serializers`).
//! - Requires every entity type, metadata serializer (built-in or custom), and
//!   complex-spawn / entity-scoped payload path to be backed by an explicit,
//!   host-attested both-way semantic adapter. One-way adapters, unknown server
//!   or local IDs, mismatched semantic fingerprints, and unpublished/revoked
//!   epochs always fail closed (no vanilla fallback).
//! - Implements exact MC 1.21.1 (protocol 767) and NeoForge 21.1.248 wire codecs
//!   with strict local safety bounds for:
//!   - `ClientboundAddEntityPacket` (`AddEntityPacket`)
//!   - `ClientboundSetEntityDataPacket` (`SetEntityDataPacket`) across 15 core
//!     MC 1.21.1 primitive/structural `EntityDataSerializers`, `horizon:entity_type_ref`,
//!     and custom modded serializers (encoded directly on the buffer without any outer
//!     length prefix, matching MC 1.21.1 / NeoForge 21.1.248 `SynchedEntityData.DataValue`)
//!   - NeoForge `neoforge:advanced_add_entity` (`AdvancedAddEntityPacket` /
//!     `IEntityWithComplexSpawn`)
//!   - `ServerboundInteractPacket` (`InteractEntityPacket`)
//!   - Bidirectional entity-scoped custom payloads (`EntityCustomPayload`)
//!
//! This module does NOT alter either production finish refusal. The client
//! still CANNOT JOIN.

use crate::{
    codec::Id,
    content_transaction::{
        AliasPolicy, ContentDependency, ContentDomain, ContentEntrySpec, ContentLifetime,
        ContentPacketPathConsumer, PacketDirection, PacketPath, PacketPathEndpoint,
        PublishedRegistryTable, SupportedRegistrySpec, MAX_AUDIT_TAG_BYTES,
    },
    Error, Result,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// NeoForge 21.1.248 complex entity spawn channel (`IEntityWithComplexSpawn`).
pub const ADVANCED_ADD_ENTITY_CHANNEL: &str = "neoforge:advanced_add_entity";
/// Canonical packet path ID for inbound (`Server -> Client`) entity type translation.
pub const ENTITY_TYPE_INBOUND_PATH_ID: &str = "horizon:entity_type_inbound";
/// Canonical packet path ID for outbound (`Client -> Server`) entity type translation.
pub const ENTITY_TYPE_OUTBOUND_PATH_ID: &str = "horizon:entity_type_outbound";
/// Canonical packet path ID for inbound (`Server -> Client`) entity metadata serializer translation.
pub const ENTITY_SERIALIZER_INBOUND_PATH_ID: &str = "horizon:entity_serializer_inbound";
/// Canonical packet path ID for outbound (`Client -> Server`) entity metadata serializer translation.
pub const ENTITY_SERIALIZER_OUTBOUND_PATH_ID: &str = "horizon:entity_serializer_outbound";

/// Wire terminator byte for MC 1.21.1 `ClientboundSetEntityDataPacket` entries.
pub const METADATA_TERMINATOR: u8 = 0xFF;
/// Maximum metadata entries per `SetEntityDataPacket` (indices `0..=254`).
pub const MAX_METADATA_ENTRIES: usize = 255;
/// Local safety ceiling for a single entity packet wire buffer (64 KiB).
pub const MAX_ENTITY_PACKET_BYTES: usize = 65_536;
/// Local safety ceiling for a string inside an entity metadata entry.
pub const MAX_METADATA_STRING_BYTES: usize = 32_767;
/// Local safety ceiling for a complex-spawn or entity-scoped custom payload.
pub const MAX_ENTITY_CUSTOM_PAYLOAD_BYTES: usize = 32_767;
/// Local safety ceiling for a single custom entity data serializer payload.
pub const MAX_CUSTOM_SERIALIZER_BYTES: usize = 16_384;
/// Maximum entity type adapters registered in one [`EntitySemanticCatalog`].
pub const MAX_ENTITY_ADAPTERS: usize = 4_096;
/// Maximum entity data serializer adapters registered in one [`EntitySemanticCatalog`].
pub const MAX_SERIALIZER_ADAPTERS: usize = 4_096;
/// Maximum complex-spawn / entity-scoped payload adapters registered in one catalog.
pub const MAX_ENTITY_PAYLOAD_ADAPTERS: usize = 4_096;

/// Signed 26-bit minimum for MC 1.21.1 packed `BlockPos` X/Z coordinates.
pub const BLOCK_POS_XZ_MIN: i32 = -(1 << 25);
/// Signed 26-bit maximum for MC 1.21.1 packed `BlockPos` X/Z coordinates.
pub const BLOCK_POS_XZ_MAX: i32 = (1 << 25) - 1;
/// Signed 12-bit minimum for MC 1.21.1 packed `BlockPos` Y coordinate.
pub const BLOCK_POS_Y_MIN: i32 = -(1 << 11);
/// Signed 12-bit maximum for MC 1.21.1 packed `BlockPos` Y coordinate.
pub const BLOCK_POS_Y_MAX: i32 = (1 << 11) - 1;

fn validate_audit_tag(tag: &str) -> Result<()> {
    if tag.is_empty() {
        return Err(Error::Invalid("entity audit tag"));
    }
    if tag.len() > MAX_AUDIT_TAG_BYTES {
        return Err(Error::Limit("entity audit tag"));
    }
    if !tag.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Invalid("entity audit tag"));
    }
    Ok(())
}

fn validate_f32(value: f32) -> Result<f32> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::Invalid("non-finite entity f32"))
    }
}

fn validate_f64(value: f64) -> Result<f64> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::Invalid("non-finite entity f64"))
    }
}

/// Canonical [`PacketPath`] for inbound entity-type translation.
pub fn entity_type_inbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::EntityType,
        PacketDirection::Inbound,
        ENTITY_TYPE_INBOUND_PATH_ID,
    )
}

/// Canonical [`PacketPath`] for outbound entity-type translation.
pub fn entity_type_outbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::EntityType,
        PacketDirection::Outbound,
        ENTITY_TYPE_OUTBOUND_PATH_ID,
    )
}

/// Canonical [`PacketPath`] for inbound entity-data-serializer translation.
pub fn entity_serializer_inbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::EntityDataSerializer,
        PacketDirection::Inbound,
        ENTITY_SERIALIZER_INBOUND_PATH_ID,
    )
}

/// Canonical [`PacketPath`] for outbound entity-data-serializer translation.
pub fn entity_serializer_outbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::EntityDataSerializer,
        PacketDirection::Outbound,
        ENTITY_SERIALIZER_OUTBOUND_PATH_ID,
    )
}

/// Finite 3D single-precision vector used by entity rotations, translations,
/// and `InteractAt` hit targets.
#[derive(Debug, Clone, Copy)]
pub struct Vec3f {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3f {
    pub fn new(x: f32, y: f32, z: f32) -> Result<Self> {
        Ok(Self {
            x: validate_f32(x)?,
            y: validate_f32(y)?,
            z: validate_f32(z)?,
        })
    }

    pub fn validate(&self) -> Result<()> {
        validate_f32(self.x)?;
        validate_f32(self.y)?;
        validate_f32(self.z)?;
        Ok(())
    }
}

impl PartialEq for Vec3f {
    fn eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.z.to_bits() == other.z.to_bits()
    }
}

impl Eq for Vec3f {}

/// Finite 3D double-precision position used by `AddEntityPacket`.
#[derive(Debug, Clone, Copy)]
pub struct Vec3d {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3d {
    pub fn new(x: f64, y: f64, z: f64) -> Result<Self> {
        Ok(Self {
            x: validate_f64(x)?,
            y: validate_f64(y)?,
            z: validate_f64(z)?,
        })
    }

    pub fn validate(&self) -> Result<()> {
        validate_f64(self.x)?;
        validate_f64(self.y)?;
        validate_f64(self.z)?;
        Ok(())
    }
}

impl PartialEq for Vec3d {
    fn eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.z.to_bits() == other.z.to_bits()
    }
}

impl Eq for Vec3d {}

/// Finite 4D single-precision quaternion used by MC 1.21.1 display entities.
#[derive(Debug, Clone, Copy)]
pub struct Quaternionf {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Quaternionf {
    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Result<Self> {
        Ok(Self {
            x: validate_f32(x)?,
            y: validate_f32(y)?,
            z: validate_f32(z)?,
            w: validate_f32(w)?,
        })
    }

    pub fn validate(&self) -> Result<()> {
        validate_f32(self.x)?;
        validate_f32(self.y)?;
        validate_f32(self.z)?;
        validate_f32(self.w)?;
        Ok(())
    }
}

impl PartialEq for Quaternionf {
    fn eq(&self, other: &Self) -> bool {
        self.x.to_bits() == other.x.to_bits()
            && self.y.to_bits() == other.y.to_bits()
            && self.z.to_bits() == other.z.to_bits()
            && self.w.to_bits() == other.w.to_bits()
    }
}

impl Eq for Quaternionf {}

/// MC 1.21.1 packed 64-bit `BlockPos` (`26-bit X | 26-bit Z | 12-bit Y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntityBlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl EntityBlockPos {
    pub fn new(x: i32, y: i32, z: i32) -> Result<Self> {
        let pos = Self { x, y, z };
        pos.validate()?;
        Ok(pos)
    }

    pub fn validate(&self) -> Result<()> {
        if !(BLOCK_POS_XZ_MIN..=BLOCK_POS_XZ_MAX).contains(&self.x)
            || !(BLOCK_POS_XZ_MIN..=BLOCK_POS_XZ_MAX).contains(&self.z)
            || !(BLOCK_POS_Y_MIN..=BLOCK_POS_Y_MAX).contains(&self.y)
        {
            return Err(Error::Limit("entity block pos out of 26/12/26-bit range"));
        }
        Ok(())
    }

    /// Pack into MC 1.21.1 `BlockPos.asLong(x, y, z)` bit layout.
    pub fn pack(&self) -> Result<i64> {
        self.validate()?;
        let x = (i64::from(self.x) & 0x3FF_FFFF) << 38;
        let z = (i64::from(self.z) & 0x3FF_FFFF) << 12;
        let y = i64::from(self.y) & 0xFFF;
        Ok(x | z | y)
    }

    /// Unpack from MC 1.21.1 `BlockPos.of(long)` bit layout with exact sign extension.
    pub fn unpack(packed: i64) -> Self {
        let x = (packed >> 38) as i32;
        let z = ((packed << 26) >> 38) as i32;
        let y = ((packed << 52) >> 52) as i32;
        Self { x, y, z }
    }
}

/// MC 1.21.1 `net.minecraft.core.Direction` wire ordinals (`0..=5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityDirection {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl EntityDirection {
    pub fn from_wire(value: i32) -> Result<Self> {
        match value {
            0 => Ok(Self::Down),
            1 => Ok(Self::Up),
            2 => Ok(Self::North),
            3 => Ok(Self::South),
            4 => Ok(Self::West),
            5 => Ok(Self::East),
            _ => Err(Error::Invalid("entity direction ordinal")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// MC 1.21.1 `net.minecraft.world.entity.Pose` wire ordinals (`0..=17`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityPose {
    Standing = 0,
    FallFlying = 1,
    Sleeping = 2,
    Swimming = 3,
    SpinAttack = 4,
    Crouching = 5,
    LongJumping = 6,
    Dying = 7,
    Croaking = 8,
    UsingTongue = 9,
    Sitting = 10,
    Roaring = 11,
    Sniffing = 12,
    Emerging = 13,
    Digging = 14,
    Sliding = 15,
    Shooting = 16,
    Inhaling = 17,
}

impl EntityPose {
    pub fn from_wire(value: i32) -> Result<Self> {
        match value {
            0 => Ok(Self::Standing),
            1 => Ok(Self::FallFlying),
            2 => Ok(Self::Sleeping),
            3 => Ok(Self::Swimming),
            4 => Ok(Self::SpinAttack),
            5 => Ok(Self::Crouching),
            6 => Ok(Self::LongJumping),
            7 => Ok(Self::Dying),
            8 => Ok(Self::Croaking),
            9 => Ok(Self::UsingTongue),
            10 => Ok(Self::Sitting),
            11 => Ok(Self::Roaring),
            12 => Ok(Self::Sniffing),
            13 => Ok(Self::Emerging),
            14 => Ok(Self::Digging),
            15 => Ok(Self::Sliding),
            16 => Ok(Self::Shooting),
            17 => Ok(Self::Inhaling),
            _ => Err(Error::Invalid("entity pose ordinal")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// MC 1.21.1 `net.minecraft.world.InteractionHand` wire ordinals (`0..=1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionHand {
    MainHand = 0,
    OffHand = 1,
}

impl InteractionHand {
    pub fn from_wire(value: i32) -> Result<Self> {
        match value {
            0 => Ok(Self::MainHand),
            1 => Ok(Self::OffHand),
            _ => Err(Error::Invalid("interaction hand ordinal")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// Verified built-in entity data serializer wire kinds for MC 1.21.1 (protocol 767).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuiltinSerializerKind {
    Byte,
    VarInt,
    VarLong,
    Float,
    String,
    Boolean,
    Rotations,
    BlockPos,
    OptionalBlockPos,
    Direction,
    OptionalUuid,
    Pose,
    OptionalUnsignedInt,
    Vector3,
    Quaternion,
    /// Nested entity-type numeric ID translated both ways through
    /// `ContentDomain::EntityType`.
    EntityTypeRef,
}

impl BuiltinSerializerKind {
    /// Default canonical registry ID associated with this built-in serializer kind.
    pub fn default_id(self) -> Result<Id> {
        let name = match self {
            Self::Byte => "minecraft:byte",
            Self::VarInt => "minecraft:int",
            Self::VarLong => "minecraft:long",
            Self::Float => "minecraft:float",
            Self::String => "minecraft:string",
            Self::Boolean => "minecraft:boolean",
            Self::Rotations => "minecraft:rotations",
            Self::BlockPos => "minecraft:block_pos",
            Self::OptionalBlockPos => "minecraft:optional_block_pos",
            Self::Direction => "minecraft:direction",
            Self::OptionalUuid => "minecraft:optional_uuid",
            Self::Pose => "minecraft:pose",
            Self::OptionalUnsignedInt => "minecraft:optional_unsigned_int",
            Self::Vector3 => "minecraft:vector3",
            Self::Quaternion => "minecraft:quaternion",
            Self::EntityTypeRef => "horizon:entity_type_ref",
        };
        Id::parse(name)
    }

    /// Deterministic non-zero semantic fingerprint for this built-in serializer kind.
    pub fn semantic_fingerprint(self) -> u64 {
        match self {
            Self::Byte => 0xE121_0001,
            Self::VarInt => 0xE121_0002,
            Self::VarLong => 0xE121_0003,
            Self::Float => 0xE121_0004,
            Self::String => 0xE121_0005,
            Self::Boolean => 0xE121_0006,
            Self::Rotations => 0xE121_0007,
            Self::BlockPos => 0xE121_0008,
            Self::OptionalBlockPos => 0xE121_0009,
            Self::Direction => 0xE121_000A,
            Self::OptionalUuid => 0xE121_000B,
            Self::Pose => 0xE121_000C,
            Self::OptionalUnsignedInt => 0xE121_000D,
            Self::Vector3 => 0xE121_000E,
            Self::Quaternion => 0xE121_000F,
            Self::EntityTypeRef => 0xE121_0010,
        }
    }
}

/// Decoded / semantic entity metadata value carried inside [`EntityMetadataEntry`].
#[derive(Debug, Clone)]
pub enum EntityMetadataValue {
    Byte(i8),
    VarInt(i32),
    VarLong(i64),
    Float(f32),
    String(String),
    Boolean(bool),
    Rotations(Vec3f),
    BlockPos(EntityBlockPos),
    OptionalBlockPos(Option<EntityBlockPos>),
    Direction(EntityDirection),
    OptionalUuid(Option<[u8; 16]>),
    Pose(EntityPose),
    OptionalUnsignedInt(Option<u32>),
    Vector3(Vec3f),
    Quaternion(Quaternionf),
    /// Translated local entity-type reference (never raw unmapped server wire ID).
    EntityTypeRef {
        local_type_id: u32,
        type_id: Id,
    },
    /// Semantic payload decoded/encoded through an explicitly registered
    /// [`CustomEntitySerializerAdapter`].
    Custom {
        serializer_id: Id,
        data: Vec<u8>,
    },
}

impl PartialEq for EntityMetadataValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Byte(a), Self::Byte(b)) => a == b,
            (Self::VarInt(a), Self::VarInt(b)) => a == b,
            (Self::VarLong(a), Self::VarLong(b)) => a == b,
            (Self::Float(a), Self::Float(b)) => a.to_bits() == b.to_bits(),
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::Rotations(a), Self::Rotations(b)) => a == b,
            (Self::BlockPos(a), Self::BlockPos(b)) => a == b,
            (Self::OptionalBlockPos(a), Self::OptionalBlockPos(b)) => a == b,
            (Self::Direction(a), Self::Direction(b)) => a == b,
            (Self::OptionalUuid(a), Self::OptionalUuid(b)) => a == b,
            (Self::Pose(a), Self::Pose(b)) => a == b,
            (Self::OptionalUnsignedInt(a), Self::OptionalUnsignedInt(b)) => a == b,
            (Self::Vector3(a), Self::Vector3(b)) => a == b,
            (Self::Quaternion(a), Self::Quaternion(b)) => a == b,
            (
                Self::EntityTypeRef {
                    local_type_id: a_id,
                    type_id: a_name,
                },
                Self::EntityTypeRef {
                    local_type_id: b_id,
                    type_id: b_name,
                },
            ) => a_id == b_id && a_name == b_name,
            (
                Self::Custom {
                    serializer_id: a_id,
                    data: a_data,
                },
                Self::Custom {
                    serializer_id: b_id,
                    data: b_data,
                },
            ) => a_id == b_id && a_data == b_data,
            _ => false,
        }
    }
}

impl Eq for EntityMetadataValue {}

/// Host-attested bidirectional semantic adapter for a custom NeoForge
/// `neoforge:entity_data_serializers` entry.
///
/// Both [`Self::supports_inbound`] and [`Self::supports_outbound`] MUST return
/// `true`; one-way adapters are rejected at registration.
pub trait CustomEntitySerializerAdapter {
    fn serializer_id(&self) -> &Id;
    fn semantic_fingerprint(&self) -> u64;
    fn audit_tag(&self) -> &str;
    fn supports_inbound(&self) -> bool {
        true
    }
    fn supports_outbound(&self) -> bool {
        true
    }
    /// Decode wire bytes directly from the remaining `RegistryFriendlyByteBuf`
    /// slice (with **no** outer length prefix, matching MC 1.21.1 / NeoForge
    /// 21.1.248 `SynchedEntityData.DataValue`) into `(semantic_bytes, bytes_consumed)`.
    ///
    /// The caller validates `bytes_consumed <= wire_remaining.len()` and
    /// `bytes_consumed <= MAX_CUSTOM_SERIALIZER_BYTES`, then advances the packet
    /// cursor by `bytes_consumed`. Receives the active published
    /// `minecraft:entity_type` table so custom serializers can translate nested
    /// entity-type IDs fail-closed.
    fn decode_inbound(
        &self,
        wire_remaining: &[u8],
        entity_types: &PublishedRegistryTable,
    ) -> Result<(Vec<u8>, usize)>;
    /// Encode host semantic bytes into raw wire bytes written directly onto
    /// `RegistryFriendlyByteBuf` (with **no** outer length prefix). Receives
    /// the active published `minecraft:entity_type` table so custom serializers
    /// can translate nested entity-type IDs fail-closed.
    fn encode_outbound(
        &self,
        local: &[u8],
        entity_types: &PublishedRegistryTable,
    ) -> Result<Vec<u8>>;
}

/// Host-attested bidirectional semantic adapter for NeoForge
/// `neoforge:advanced_add_entity` (`IEntityWithComplexSpawn`) or an
/// entity-scoped custom mod payload channel.
///
/// Both [`Self::supports_inbound`] and [`Self::supports_outbound`] MUST return
/// `true`; one-way adapters are rejected at registration.
pub trait EntityPayloadAdapter {
    fn entity_type_id(&self) -> &Id;
    fn channel_id(&self) -> &Id;
    fn semantic_fingerprint(&self) -> u64;
    fn audit_tag(&self) -> &str;
    fn supports_inbound(&self) -> bool {
        true
    }
    fn supports_outbound(&self) -> bool {
        true
    }
    fn decode_inbound(
        &self,
        wire: &[u8],
        entity_types: &PublishedRegistryTable,
        serializers: &PublishedRegistryTable,
    ) -> Result<Vec<u8>>;
    fn encode_outbound(
        &self,
        local: &[u8],
        entity_types: &PublishedRegistryTable,
        serializers: &PublishedRegistryTable,
    ) -> Result<Vec<u8>>;
}

/// Host-attested entity type registration in [`EntitySemanticCatalog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityTypeRegistration {
    pub id: Id,
    pub local_id: u32,
    pub semantic_fingerprint: u64,
    pub audit_tag: String,
    /// Serializers in `neoforge:entity_data_serializers` required by this
    /// entity type. Emitted as cross-registry [`ContentDependency`] entries so
    /// [`crate::content_transaction::ContentTransactionHost`] enforces closure.
    pub required_serializers: BTreeSet<Id>,
    /// Whether this entity type supports NeoForge `neoforge:advanced_add_entity`
    /// (`IEntityWithComplexSpawn`). If `true`, a matching [`EntityPayloadAdapter`]
    /// for `neoforge:advanced_add_entity` must be registered before building specs.
    pub supports_complex_spawn: bool,
}

impl EntityTypeRegistration {
    pub fn new(
        id: &str,
        local_id: u32,
        semantic_fingerprint: u64,
        audit_tag: impl Into<String>,
    ) -> Result<Self> {
        let id = Id::parse(id)?;
        let audit_tag = audit_tag.into();
        if semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "entity type semantic_fingerprint must be non-zero",
            ));
        }
        validate_audit_tag(&audit_tag)?;
        Ok(Self {
            id,
            local_id,
            semantic_fingerprint,
            audit_tag,
            required_serializers: BTreeSet::new(),
            supports_complex_spawn: false,
        })
    }

    pub fn with_required_serializer(mut self, serializer_id: &str) -> Result<Self> {
        self.required_serializers.insert(Id::parse(serializer_id)?);
        Ok(self)
    }

    pub fn with_complex_spawn(mut self, enabled: bool) -> Self {
        self.supports_complex_spawn = enabled;
        self
    }
}

enum SerializerAdapterImpl {
    Builtin(BuiltinSerializerKind),
    Custom(Rc<dyn CustomEntitySerializerAdapter>),
}

struct RegisteredSerializer {
    id: Id,
    local_id: u32,
    semantic_fingerprint: u64,
    audit_tag: String,
    adapter: SerializerAdapterImpl,
}

/// Host-owned catalog of verified both-way entity types, entity data
/// serializers, and entity payload adapters.
///
/// There is no implicit built-in inventory: callers explicitly register every
/// entity type, serializer, and complex-spawn/payload adapter the host supports.
pub struct EntitySemanticCatalog {
    entity_types: BTreeMap<Id, EntityTypeRegistration>,
    entity_type_local_ids: BTreeSet<u32>,
    serializers: BTreeMap<Id, RegisteredSerializer>,
    serializer_local_ids: BTreeSet<u32>,
    payload_adapters: BTreeMap<(Id, Id), Rc<dyn EntityPayloadAdapter>>,
}

impl EntitySemanticCatalog {
    pub fn new() -> Self {
        Self {
            entity_types: BTreeMap::new(),
            entity_type_local_ids: BTreeSet::new(),
            serializers: BTreeMap::new(),
            serializer_local_ids: BTreeSet::new(),
            payload_adapters: BTreeMap::new(),
        }
    }

    pub fn register_entity_type(&mut self, reg: EntityTypeRegistration) -> Result<&mut Self> {
        if self.entity_types.len() >= MAX_ENTITY_ADAPTERS {
            return Err(Error::Limit("entity type adapters"));
        }
        if reg.semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "entity type semantic_fingerprint must be non-zero",
            ));
        }
        validate_audit_tag(&reg.audit_tag)?;
        if self.entity_types.contains_key(&reg.id) {
            return Err(Error::Duplicate(reg.id.to_string()));
        }
        if !self.entity_type_local_ids.insert(reg.local_id) {
            return Err(Error::Duplicate(format!(
                "entity type local ID {}",
                reg.local_id
            )));
        }
        self.entity_types.insert(reg.id.clone(), reg);
        Ok(self)
    }

    pub fn register_builtin_serializer(
        &mut self,
        id: &str,
        local_id: u32,
        kind: BuiltinSerializerKind,
        audit_tag: impl Into<String>,
    ) -> Result<&mut Self> {
        self.register_builtin_serializer_with_fingerprint(
            id,
            local_id,
            kind,
            kind.semantic_fingerprint(),
            audit_tag,
        )
    }

    pub fn register_builtin_serializer_with_fingerprint(
        &mut self,
        id: &str,
        local_id: u32,
        kind: BuiltinSerializerKind,
        semantic_fingerprint: u64,
        audit_tag: impl Into<String>,
    ) -> Result<&mut Self> {
        if self.serializers.len() >= MAX_SERIALIZER_ADAPTERS {
            return Err(Error::Limit("entity serializer adapters"));
        }
        if semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "entity serializer semantic_fingerprint must be non-zero",
            ));
        }
        let audit_tag = audit_tag.into();
        validate_audit_tag(&audit_tag)?;
        let id = Id::parse(id)?;
        if self.serializers.contains_key(&id) {
            return Err(Error::Duplicate(id.to_string()));
        }
        if !self.serializer_local_ids.insert(local_id) {
            return Err(Error::Duplicate(format!(
                "entity serializer local ID {local_id}"
            )));
        }
        self.serializers.insert(
            id.clone(),
            RegisteredSerializer {
                id,
                local_id,
                semantic_fingerprint,
                audit_tag,
                adapter: SerializerAdapterImpl::Builtin(kind),
            },
        );
        Ok(self)
    }

    pub fn register_custom_serializer(
        &mut self,
        local_id: u32,
        adapter: Box<dyn CustomEntitySerializerAdapter>,
    ) -> Result<&mut Self> {
        if self.serializers.len() >= MAX_SERIALIZER_ADAPTERS {
            return Err(Error::Limit("entity serializer adapters"));
        }
        if !adapter.supports_inbound() || !adapter.supports_outbound() {
            return Err(Error::Invalid(
                "custom entity serializer adapter must support both inbound and outbound",
            ));
        }
        let semantic_fingerprint = adapter.semantic_fingerprint();
        if semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "custom entity serializer semantic_fingerprint must be non-zero",
            ));
        }
        let audit_tag = adapter.audit_tag().to_owned();
        validate_audit_tag(&audit_tag)?;
        let id = adapter.serializer_id().clone();
        if self.serializers.contains_key(&id) {
            return Err(Error::Duplicate(id.to_string()));
        }
        if !self.serializer_local_ids.insert(local_id) {
            return Err(Error::Duplicate(format!(
                "entity serializer local ID {local_id}"
            )));
        }
        self.serializers.insert(
            id.clone(),
            RegisteredSerializer {
                id,
                local_id,
                semantic_fingerprint,
                audit_tag,
                adapter: SerializerAdapterImpl::Custom(Rc::from(adapter)),
            },
        );
        Ok(self)
    }

    pub fn register_payload_adapter(
        &mut self,
        adapter: Box<dyn EntityPayloadAdapter>,
    ) -> Result<&mut Self> {
        if self.payload_adapters.len() >= MAX_ENTITY_PAYLOAD_ADAPTERS {
            return Err(Error::Limit("entity payload adapters"));
        }
        if !adapter.supports_inbound() || !adapter.supports_outbound() {
            return Err(Error::Invalid(
                "entity payload adapter must support both inbound and outbound",
            ));
        }
        if adapter.semantic_fingerprint() == 0 {
            return Err(Error::Invalid(
                "entity payload adapter semantic_fingerprint must be non-zero",
            ));
        }
        validate_audit_tag(adapter.audit_tag())?;
        let key = (
            adapter.entity_type_id().clone(),
            adapter.channel_id().clone(),
        );
        if self.payload_adapters.contains_key(&key) {
            return Err(Error::Duplicate(format!("{}::{}", key.0, key.1)));
        }
        self.payload_adapters.insert(key, Rc::from(adapter));
        Ok(self)
    }

    fn validate_internal_closure(&self) -> Result<()> {
        let advanced_channel = Id::parse(ADVANCED_ADD_ENTITY_CHANNEL)?;
        for reg in self.entity_types.values() {
            for req_ser in &reg.required_serializers {
                if !self.serializers.contains_key(req_ser) {
                    return Err(Error::Missing(format!(
                        "entity type {} requires unregistered serializer {req_ser}",
                        reg.id
                    )));
                }
            }
            if reg.supports_complex_spawn
                && !self
                    .payload_adapters
                    .contains_key(&(reg.id.clone(), advanced_channel.clone()))
            {
                return Err(Error::Missing(format!(
                    "entity type {} declares complex spawn without {} adapter",
                    reg.id, advanced_channel
                )));
            }
        }
        for (entity_type_id, channel_id) in self.payload_adapters.keys() {
            let reg = self.entity_types.get(entity_type_id).ok_or_else(|| {
                Error::Missing(format!(
                    "entity payload adapter for {entity_type_id}::{channel_id} references unregistered entity type"
                ))
            })?;
            if channel_id == &advanced_channel && !reg.supports_complex_spawn {
                return Err(Error::Invalid(
                    "neoforge:advanced_add_entity adapter requires entity type with supports_complex_spawn = true",
                ));
            }
        }
        Ok(())
    }

    /// Build validated [`SupportedRegistrySpec`] pairs for
    /// `ContentDomain::EntityType` and `ContentDomain::EntityDataSerializer`
    /// suitable for [`crate::content_transaction::SupportedContentInventory::new`].
    pub fn build_registry_specs(
        &self,
        entity_type_alias_policy: AliasPolicy,
        serializer_alias_policy: AliasPolicy,
        required: bool,
    ) -> Result<(SupportedRegistrySpec, SupportedRegistrySpec)> {
        self.validate_internal_closure()?;
        let serializer_reg_id = ContentDomain::EntityDataSerializer.registry_id()?;

        let mut entity_entries = Vec::with_capacity(self.entity_types.len());
        for reg in self.entity_types.values() {
            let mut spec = ContentEntrySpec::both_ways(
                reg.id.as_str(),
                reg.local_id,
                reg.semantic_fingerprint,
                reg.audit_tag.clone(),
            )?;
            for req_ser in &reg.required_serializers {
                spec = spec.with_dependency(ContentDependency::new(
                    serializer_reg_id.clone(),
                    req_ser.clone(),
                ));
            }
            entity_entries.push(spec);
        }

        let mut serializer_entries = Vec::with_capacity(self.serializers.len());
        for ser in self.serializers.values() {
            let spec = ContentEntrySpec::both_ways(
                ser.id.as_str(),
                ser.local_id,
                ser.semantic_fingerprint,
                ser.audit_tag.clone(),
            )?;
            serializer_entries.push(spec);
        }

        let entity_type_spec = SupportedRegistrySpec::new(
            ContentDomain::EntityType,
            required,
            [entity_type_inbound_path()?, entity_type_outbound_path()?],
            entity_entries,
            entity_type_alias_policy,
        )?;
        let serializer_spec = SupportedRegistrySpec::new(
            ContentDomain::EntityDataSerializer,
            required,
            [
                entity_serializer_inbound_path()?,
                entity_serializer_outbound_path()?,
            ],
            serializer_entries,
            serializer_alias_policy,
        )?;
        Ok((entity_type_spec, serializer_spec))
    }

    /// Consume this catalog to produce an [`EntityRuntime`] and the four
    /// transactional [`ContentPacketPathConsumer`] endpoints ready to pass into
    /// a single [`crate::content_transaction::ContentTransactionHost::new`].
    ///
    /// All four endpoints must be published together in a single host commit;
    /// splitting `EntityType` and `EntityDataSerializer` endpoints across
    /// independently committed hosts fails paired entity translation and leaves
    /// [`EntityRuntime::active_epoch`] returning `None`.
    pub fn build_runtime(self) -> Result<(EntityRuntime, Vec<Box<dyn ContentPacketPathConsumer>>)> {
        self.validate_internal_closure()?;
        let type_in_path = entity_type_inbound_path()?;
        let type_out_path = entity_type_outbound_path()?;
        let ser_in_path = entity_serializer_inbound_path()?;
        let ser_out_path = entity_serializer_outbound_path()?;

        let shared = Rc::new(RefCell::new(EntityRuntimeState {
            catalog: self,
            entity_type_inbound: CachedEndpoint::new(type_in_path.clone()),
            entity_type_outbound: CachedEndpoint::new(type_out_path.clone()),
            serializer_inbound: CachedEndpoint::new(ser_in_path.clone()),
            serializer_outbound: CachedEndpoint::new(ser_out_path.clone()),
        }));

        let poisoned = Rc::new(std::cell::Cell::new(false));
        let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
            Box::new(EntityConsumerHandle {
                shared: Rc::clone(&shared),
                poisoned: Rc::clone(&poisoned),
                slot: EndpointSlot::EntityTypeInbound,
                path: type_in_path,
            }),
            Box::new(EntityConsumerHandle {
                shared: Rc::clone(&shared),
                poisoned: Rc::clone(&poisoned),
                slot: EndpointSlot::EntityTypeOutbound,
                path: type_out_path,
            }),
            Box::new(EntityConsumerHandle {
                shared: Rc::clone(&shared),
                poisoned: Rc::clone(&poisoned),
                slot: EndpointSlot::SerializerInbound,
                path: ser_in_path,
            }),
            Box::new(EntityConsumerHandle {
                shared: Rc::clone(&shared),
                poisoned: Rc::clone(&poisoned),
                slot: EndpointSlot::SerializerOutbound,
                path: ser_out_path,
            }),
        ];

        Ok((EntityRuntime { shared, poisoned }, consumers))
    }
}

impl Default for EntitySemanticCatalog {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndpointSlot {
    EntityTypeInbound,
    EntityTypeOutbound,
    SerializerInbound,
    SerializerOutbound,
}

/// Wraps a [`PacketPathEndpoint`] with an `Rc`-cached active
/// [`PublishedRegistryTable`] so hot packet translation paths can drop the
/// `RefCell` borrow before external adapter callbacks in O(1) without
/// deep-cloning the registry table per packet.
struct CachedEndpoint {
    endpoint: PacketPathEndpoint,
    staged: Option<(u64, Rc<PublishedRegistryTable>)>,
    active: Option<Rc<PublishedRegistryTable>>,
}

impl CachedEndpoint {
    fn new(path: PacketPath) -> Self {
        Self {
            endpoint: PacketPathEndpoint::new(path),
            staged: None,
            active: None,
        }
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        self.endpoint.stage(epoch, table)?;
        self.staged = Some((epoch, Rc::new(table.clone())));
        Ok(())
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        self.endpoint.activate(epoch)?;
        self.active = match self.staged.take() {
            Some((staged_epoch, table)) if staged_epoch == epoch => Some(table),
            _ => self.endpoint.raw_active_table().cloned().map(Rc::new),
        };
        Ok(())
    }

    fn rollback(&mut self, epoch: u64) {
        self.endpoint.rollback(epoch);
        if self.staged.as_ref().is_some_and(|(e, _)| *e == epoch) {
            self.staged = None;
        }
        self.active = self.endpoint.raw_active_table().cloned().map(Rc::new);
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        self.endpoint.rollback_publication(epoch, publication_id);
        if self
            .staged
            .as_ref()
            .is_some_and(|(e, t)| *e == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        self.active = self.endpoint.raw_active_table().cloned().map(Rc::new);
    }

    fn finalize_commit(&mut self, epoch: u64) {
        self.endpoint.finalize_commit(epoch);
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        self.endpoint.revoke_epoch(epoch);
        if !self.endpoint.has_staged() || self.staged.as_ref().is_some_and(|(e, _)| *e == epoch) {
            self.staged = None;
        }
        if self.endpoint.raw_active_table().is_none() {
            self.active = None;
        } else if self.active.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.active = self.endpoint.raw_active_table().cloned().map(Rc::new);
        }
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        self.endpoint.revoke_publication(epoch, publication_id);
        if !self.endpoint.has_staged()
            || self
                .staged
                .as_ref()
                .is_some_and(|(e, t)| *e == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        if self.endpoint.raw_active_table().is_none() {
            self.active = None;
        } else if self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.active = self.endpoint.raw_active_table().cloned().map(Rc::new);
        }
    }

    fn active_epoch(&self) -> Option<u64> {
        self.endpoint.active_epoch()
    }

    fn has_staged(&self) -> bool {
        self.endpoint.has_staged()
    }

    fn verify_clean_state(&self) -> Result<()> {
        self.endpoint.verify_clean_state()
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        self.endpoint.verify_activated(epoch, publication_id)
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        self.endpoint.verify_finalized(epoch, publication_id)
    }

    fn require_table_rc(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
    ) -> Result<Rc<PublishedRegistryTable>> {
        let table = self
            .active
            .as_ref()
            .ok_or(Error::State("entity packet path has no published content"))?;
        if !table.is_valid_for(epoch, lifetime) {
            return Err(Error::State(
                "entity packet path epoch or lifetime mismatch",
            ));
        }
        Ok(Rc::clone(table))
    }

    fn finalized_active_identity(&self) -> Option<(u64, u64)> {
        let table = self.active.as_deref()?;
        if !table.is_finalized() {
            return None;
        }
        Some((table.epoch(), table.publication_id()))
    }

    fn translate_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<&crate::content_transaction::TranslatedEntry> {
        self.endpoint.translate_inbound(epoch, lifetime, server_id)
    }

    fn translate_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_id: u32,
    ) -> Result<&crate::content_transaction::TranslatedEntry> {
        self.endpoint.translate_outbound(epoch, lifetime, local_id)
    }
}

struct EntityRuntimeState {
    catalog: EntitySemanticCatalog,
    entity_type_inbound: CachedEndpoint,
    entity_type_outbound: CachedEndpoint,
    serializer_inbound: CachedEndpoint,
    serializer_outbound: CachedEndpoint,
}

impl EntityRuntimeState {
    fn endpoint(&self, slot: EndpointSlot) -> &CachedEndpoint {
        match slot {
            EndpointSlot::EntityTypeInbound => &self.entity_type_inbound,
            EndpointSlot::EntityTypeOutbound => &self.entity_type_outbound,
            EndpointSlot::SerializerInbound => &self.serializer_inbound,
            EndpointSlot::SerializerOutbound => &self.serializer_outbound,
        }
    }

    fn endpoint_mut(&mut self, slot: EndpointSlot) -> &mut CachedEndpoint {
        match slot {
            EndpointSlot::EntityTypeInbound => &mut self.entity_type_inbound,
            EndpointSlot::EntityTypeOutbound => &mut self.entity_type_outbound,
            EndpointSlot::SerializerInbound => &mut self.serializer_inbound,
            EndpointSlot::SerializerOutbound => &mut self.serializer_outbound,
        }
    }

    /// Verify that EVERY entry in the incoming [`PublishedRegistryTable`] is
    /// backed by a verified adapter in [`EntitySemanticCatalog`] with exact
    /// canonical ID, local ID, and semantic fingerprint.
    fn verify_table_against_catalog(
        &self,
        slot: EndpointSlot,
        table: &PublishedRegistryTable,
    ) -> Result<()> {
        match slot {
            EndpointSlot::EntityTypeInbound | EndpointSlot::EntityTypeOutbound => {
                if table.domain() != &ContentDomain::EntityType {
                    return Err(Error::Invalid("entity type endpoint domain mismatch"));
                }
                let mut matched = 0usize;
                for reg in self.catalog.entity_types.values() {
                    if let Ok(entry) = table.translate_outbound(reg.local_id) {
                        if entry.id != reg.id
                            || entry.semantic_fingerprint != reg.semantic_fingerprint
                        {
                            return Err(Error::Invalid(
                                "published entity type entry mismatches catalog adapter",
                            ));
                        }
                        matched += 1;
                    }
                }
                if matched != table.len() {
                    return Err(Error::Missing(
                        "published entity type table contains entry without verified adapter"
                            .into(),
                    ));
                }
            }
            EndpointSlot::SerializerInbound | EndpointSlot::SerializerOutbound => {
                if table.domain() != &ContentDomain::EntityDataSerializer {
                    return Err(Error::Invalid("entity serializer endpoint domain mismatch"));
                }
                let mut matched = 0usize;
                for ser in self.catalog.serializers.values() {
                    if let Ok(entry) = table.translate_outbound(ser.local_id) {
                        if entry.id != ser.id
                            || entry.semantic_fingerprint != ser.semantic_fingerprint
                        {
                            return Err(Error::Invalid(
                                "published entity serializer entry mismatches catalog adapter",
                            ));
                        }
                        matched += 1;
                    }
                }
                if matched != table.len() {
                    return Err(Error::Missing(
                        "published entity serializer table contains entry without verified adapter"
                            .into(),
                    ));
                }
            }
        }
        Ok(())
    }
}

struct EntityConsumerHandle {
    shared: Rc<RefCell<EntityRuntimeState>>,
    poisoned: Rc<std::cell::Cell<bool>>,
    slot: EndpointSlot,
    path: PacketPath,
}

impl EntityConsumerHandle {
    fn ensure_unpoisoned(&self) -> Result<()> {
        if self.poisoned.get() {
            return Err(Error::State(
                "entity runtime poisoned by re-entrant borrow conflict during teardown",
            ));
        }
        Ok(())
    }
}

impl ContentPacketPathConsumer for EntityConsumerHandle {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        self.ensure_unpoisoned()?;
        let mut state = self
            .shared
            .try_borrow_mut()
            .map_err(|_| Error::State("entity runtime borrow conflict during stage"))?;
        state.verify_table_against_catalog(self.slot, table)?;
        state.endpoint_mut(self.slot).stage(epoch, table)
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        self.ensure_unpoisoned()?;
        let mut state = self
            .shared
            .try_borrow_mut()
            .map_err(|_| Error::State("entity runtime borrow conflict during activate"))?;
        state.endpoint_mut(self.slot).activate(epoch)
    }

    fn rollback(&mut self, epoch: u64) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state.endpoint_mut(self.slot).rollback(epoch);
        } else {
            self.poisoned.set(true);
        }
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state
                .endpoint_mut(self.slot)
                .rollback_publication(epoch, publication_id);
        } else {
            self.poisoned.set(true);
        }
    }

    fn finalize_commit(&mut self, epoch: u64) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state.endpoint_mut(self.slot).finalize_commit(epoch);
        } else {
            self.poisoned.set(true);
        }
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state.endpoint_mut(self.slot).revoke_epoch(epoch);
        } else {
            self.poisoned.set(true);
        }
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state
                .endpoint_mut(self.slot)
                .revoke_publication(epoch, publication_id);
        } else {
            self.poisoned.set(true);
        }
    }

    fn active_epoch(&self) -> Option<u64> {
        if self.poisoned.get() {
            return None;
        }
        self.shared
            .try_borrow()
            .ok()
            .and_then(|s| s.endpoint(self.slot).active_epoch())
    }

    fn has_staged(&self) -> bool {
        if self.poisoned.get() {
            return false;
        }
        self.shared
            .try_borrow()
            .map(|s| s.endpoint(self.slot).has_staged())
            .unwrap_or(false)
    }

    fn verify_clean_state(&self) -> Result<()> {
        self.ensure_unpoisoned()?;
        {
            let state = self.shared.try_borrow().map_err(|_| {
                Error::State("entity runtime borrow conflict during state inspection")
            })?;
            let ep = state.endpoint(self.slot);
            if ep.active_epoch().is_some()
                || ep.has_staged()
                || !ep.endpoint.has_settled_rollback_backups()
            {
                return ep.verify_clean_state();
            }
        }
        let mut state = self
            .shared
            .try_borrow_mut()
            .map_err(|_| Error::State("entity runtime borrow conflict during state inspection"))?;
        let ep = state.endpoint_mut(self.slot);
        if ep.active_epoch().is_none() && !ep.has_staged() {
            ep.endpoint.prune_settled_backups();
        }
        state.endpoint(self.slot).verify_clean_state()
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        self.ensure_unpoisoned()?;
        let state = self.shared.try_borrow().map_err(|_| {
            Error::State("entity runtime borrow conflict during activate verification")
        })?;
        state
            .endpoint(self.slot)
            .verify_activated(epoch, publication_id)
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        self.ensure_unpoisoned()?;
        let state = self.shared.try_borrow().map_err(|_| {
            Error::State("entity runtime borrow conflict during finalize verification")
        })?;
        state
            .endpoint(self.slot)
            .verify_finalized(epoch, publication_id)
    }

    fn is_builtin_endpoint(&self) -> bool {
        // `EntityConsumerHandle` opts into Pass 2 built-in verification while
        // relying on the default `builtin_publication_lock() -> None`: its
        // backing `Rc<RefCell<EntityRuntimeState>>` is `!Send`, so concurrent
        // cross-thread commits cannot share it. If `EntityRuntime` is ever
        // made `Send + Sync`, it must also implement `builtin_publication_lock`.
        true
    }

    fn prune_settled_backups(&mut self) {
        if let Ok(mut state) = self.shared.try_borrow_mut() {
            state
                .endpoint_mut(self.slot)
                .endpoint
                .prune_settled_backups();
        } else {
            self.poisoned.set(true);
        }
    }

    #[cfg(test)]
    fn finalized_rollback_backups_len_for_test(&self) -> usize {
        if self.poisoned.get() {
            return 0;
        }
        self.shared
            .try_borrow()
            .map(|s| {
                s.endpoint(self.slot)
                    .endpoint
                    .finalized_rollback_backups_len()
            })
            .unwrap_or(0)
    }
}

/// Decoded / semantic representation of MC 1.21.1 `ClientboundAddEntityPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddEntityPacket {
    pub entity_id: i32,
    pub uuid: [u8; 16],
    pub local_type_id: u32,
    pub type_id: Id,
    pub position: Vec3d,
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
    pub data: i32,
    pub velocity: [i16; 3],
}

/// One metadata entry in MC 1.21.1 `ClientboundSetEntityDataPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityMetadataEntry {
    pub index: u8,
    pub local_serializer_id: u32,
    pub serializer_id: Id,
    pub value: EntityMetadataValue,
}

/// Decoded / semantic representation of MC 1.21.1 `ClientboundSetEntityDataPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetEntityDataPacket {
    pub entity_id: i32,
    pub entries: Vec<EntityMetadataEntry>,
}

/// Decoded / semantic representation of NeoForge 21.1.248
/// `neoforge:advanced_add_entity` (`IEntityWithComplexSpawn`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdvancedAddEntityPacket {
    pub entity_id: i32,
    pub local_type_id: u32,
    pub type_id: Id,
    pub semantic_payload: Vec<u8>,
}

/// Action variant of MC 1.21.1 `ServerboundInteractPacket`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractAction {
    Interact(InteractionHand),
    Attack,
    InteractAt {
        target: Vec3f,
        hand: InteractionHand,
    },
}

/// Decoded / semantic representation of MC 1.21.1 `ServerboundInteractPacket`,
/// bound to the target entity's verified local/canonical entity type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractEntityPacket {
    pub entity_id: i32,
    pub local_type_id: u32,
    pub type_id: Id,
    pub action: InteractAction,
    pub sneaking: bool,
}

/// Bidirectional entity-scoped custom mod payload carrying a translated entity
/// type and adapter-verified semantic payload bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityCustomPayload {
    pub entity_id: i32,
    pub local_type_id: u32,
    pub type_id: Id,
    pub channel: Id,
    pub semantic_payload: Vec<u8>,
}

/// Bounded wire reader for MC 1.21.1 entity packets.
struct EntityWireReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> EntityWireReader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() > MAX_ENTITY_PACKET_BYTES {
            return Err(Error::Limit("entity packet body"));
        }
        Ok(Self { bytes, pos: 0 })
    }

    fn u8(&mut self) -> Result<u8> {
        let b = *self.bytes.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    fn bool_strict(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid("entity boolean byte")),
        }
    }

    fn slice(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(Error::Limit("entity slice"))?;
        let out = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(out)
    }

    fn uuid(&mut self) -> Result<[u8; 16]> {
        let s = self.slice(16)?;
        let mut out = [0u8; 16];
        out.copy_from_slice(s);
        Ok(out)
    }

    fn i16_be(&mut self) -> Result<i16> {
        let s = self.slice(2)?;
        Ok(i16::from_be_bytes([s[0], s[1]]))
    }

    fn i64_be(&mut self) -> Result<i64> {
        let s = self.slice(8)?;
        Ok(i64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    fn f32_be(&mut self) -> Result<f32> {
        let s = self.slice(4)?;
        validate_f32(f32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn f64_be(&mut self) -> Result<f64> {
        let s = self.slice(8)?;
        validate_f64(f64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    fn varint(&mut self) -> Result<i32> {
        let mut out = 0u32;
        for n in 0..5 {
            let b = self.u8()?;
            if n == 4 && b & 0xF0 != 0 {
                return Err(Error::VarInt);
            }
            out |= u32::from(b & 0x7F) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out as i32);
            }
        }
        Err(Error::VarInt)
    }

    fn varlong(&mut self) -> Result<i64> {
        let mut out = 0u64;
        for n in 0..10 {
            let b = self.u8()?;
            if n == 9 && b & 0xFE != 0 {
                return Err(Error::VarInt);
            }
            out |= u64::from(b & 0x7F) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out as i64);
            }
        }
        Err(Error::VarInt)
    }

    fn count(&mut self, max: usize, label: &'static str) -> Result<usize> {
        let n = self.varint()?;
        if n < 0 || (n as usize) > max {
            return Err(Error::Limit(label));
        }
        Ok(n as usize)
    }

    fn bytes_prefixed(&mut self, max: usize, label: &'static str) -> Result<&'a [u8]> {
        let len = self.count(max, label)?;
        self.slice(len)
    }

    fn string(&mut self, max: usize) -> Result<String> {
        let bytes = self.bytes_prefixed(max, "entity metadata string")?;
        let s = std::str::from_utf8(bytes).map_err(|_| Error::Utf8)?;
        Ok(s.to_owned())
    }

    fn remaining(&self) -> &'a [u8] {
        &self.bytes[self.pos..]
    }

    fn finish(self) -> Result<()> {
        if self.pos != self.bytes.len() {
            Err(Error::Trailing)
        } else {
            Ok(())
        }
    }
}

/// Bounded wire writer for MC 1.21.1 entity packets.
struct EntityWireWriter(Vec<u8>);

impl EntityWireWriter {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn ensure_cap(&self, extra: usize) -> Result<()> {
        let next = self
            .0
            .len()
            .checked_add(extra)
            .ok_or(Error::Limit("entity packet body"))?;
        if next > MAX_ENTITY_PACKET_BYTES {
            return Err(Error::Limit("entity packet body"));
        }
        Ok(())
    }

    fn u8(&mut self, b: u8) -> Result<()> {
        self.ensure_cap(1)?;
        self.0.push(b);
        Ok(())
    }

    fn i8(&mut self, v: i8) -> Result<()> {
        self.u8(v as u8)
    }

    fn bool(&mut self, v: bool) -> Result<()> {
        self.u8(u8::from(v))
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.ensure_cap(bytes.len())?;
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn i16_be(&mut self, v: i16) -> Result<()> {
        self.raw(&v.to_be_bytes())
    }

    fn i64_be(&mut self, v: i64) -> Result<()> {
        self.raw(&v.to_be_bytes())
    }

    fn f32_be(&mut self, v: f32) -> Result<()> {
        let v = validate_f32(v)?;
        self.raw(&v.to_be_bytes())
    }

    fn f64_be(&mut self, v: f64) -> Result<()> {
        let v = validate_f64(v)?;
        self.raw(&v.to_be_bytes())
    }

    fn varint(&mut self, n: i32) -> Result<()> {
        let mut n = n as u32;
        loop {
            let b = (n & 0x7F) as u8;
            n >>= 7;
            self.u8(if n == 0 { b } else { b | 0x80 })?;
            if n == 0 {
                return Ok(());
            }
        }
    }

    fn varlong(&mut self, n: i64) -> Result<()> {
        let mut n = n as u64;
        loop {
            let b = (n & 0x7F) as u8;
            n >>= 7;
            self.u8(if n == 0 { b } else { b | 0x80 })?;
            if n == 0 {
                return Ok(());
            }
        }
    }

    fn bytes_prefixed(&mut self, bytes: &[u8], max: usize, label: &'static str) -> Result<()> {
        if bytes.len() > max {
            return Err(Error::Limit(label));
        }
        self.varint(bytes.len() as i32)?;
        self.raw(bytes)
    }

    fn string(&mut self, s: &str, max: usize) -> Result<()> {
        self.bytes_prefixed(s.as_bytes(), max, "entity metadata string")
    }

    fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// Live bidirectional entity translation runtime backed by the four
/// transactional [`PacketPathEndpoint`]s bound to a single
/// [`crate::content_transaction::ContentTransactionHost`].
///
/// Every translation method enforces:
/// 1. Exact finalized active `epoch`, `publication_id` (shared across all
///    paired endpoints), and [`ContentLifetime`] on the required endpoint(s).
/// 2. Direction match (`Inbound` vs `Outbound`).
/// 3. Verified both-way adapter presence and fail-closed numeric translation.
#[derive(Clone)]
pub struct EntityRuntime {
    shared: Rc<RefCell<EntityRuntimeState>>,
    poisoned: Rc<std::cell::Cell<bool>>,
}

impl EntityRuntime {
    fn borrow_state(&self) -> Result<std::cell::Ref<'_, EntityRuntimeState>> {
        if self.poisoned.get() {
            return Err(Error::State(
                "entity runtime poisoned by re-entrant borrow conflict during teardown",
            ));
        }
        self.shared
            .try_borrow()
            .map_err(|_| Error::State("entity runtime borrow conflict"))
    }

    /// Returns the active published epoch only if all four entity endpoints
    /// (`EntityType` Inbound/Outbound and `EntityDataSerializer` Inbound/Outbound)
    /// are finalized and simultaneously published under the exact same `epoch`
    /// and `publication_id` (returning `None` if unfinalized or split across
    /// independently committed publications).
    pub fn active_epoch(&self) -> Option<u64> {
        if self.poisoned.get() {
            return None;
        }
        let state = self.shared.try_borrow().ok()?;
        let id1 = state.entity_type_inbound.finalized_active_identity()?;
        let id2 = state.entity_type_outbound.finalized_active_identity()?;
        let id3 = state.serializer_inbound.finalized_active_identity()?;
        let id4 = state.serializer_outbound.finalized_active_identity()?;
        if id1 == id2 && id2 == id3 && id3 == id4 {
            Some(id1.0)
        } else {
            None
        }
    }

    fn require_table(
        endpoint: &CachedEndpoint,
        epoch: u64,
        lifetime: &ContentLifetime,
    ) -> Result<Rc<PublishedRegistryTable>> {
        endpoint.require_table_rc(epoch, lifetime)
    }

    fn require_paired_tables(
        entity_endpoint: &CachedEndpoint,
        serializer_endpoint: &CachedEndpoint,
        epoch: u64,
        lifetime: &ContentLifetime,
    ) -> Result<(Rc<PublishedRegistryTable>, Rc<PublishedRegistryTable>, u64)> {
        let entity_types = Self::require_table(entity_endpoint, epoch, lifetime)?;
        let serializers = Self::require_table(serializer_endpoint, epoch, lifetime)?;
        let pub_id = entity_types.publication_id();
        if serializers.publication_id() != pub_id {
            return Err(Error::State(
                "entity runtime endpoints do not belong to the same publication",
            ));
        }
        Ok((entity_types, serializers, pub_id))
    }

    fn require_same_publication(
        endpoint: &CachedEndpoint,
        epoch: u64,
        lifetime: &ContentLifetime,
        expected_publication_id: u64,
    ) -> Result<Rc<PublishedRegistryTable>> {
        let table = endpoint.require_table_rc(epoch, lifetime)?;
        if table.publication_id() != expected_publication_id {
            return Err(Error::State(
                "entity content publication changed during packet translation",
            ));
        }
        Ok(table)
    }

    /// Decode and semantically translate an inbound (`Server -> Client`)
    /// MC 1.21.1 `ClientboundAddEntityPacket`.
    pub fn translate_add_entity_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire: &[u8],
    ) -> Result<AddEntityPacket> {
        let state = self.borrow_state()?;
        let _ = Self::require_table(&state.entity_type_inbound, epoch, lifetime)?;
        let mut r = EntityWireReader::new(wire)?;
        let entity_id = r.varint()?;
        let uuid = r.uuid()?;
        let server_type_id = r.varint()?;
        let translated =
            state
                .entity_type_inbound
                .translate_inbound(epoch, lifetime, server_type_id)?;
        let x = r.f64_be()?;
        let y = r.f64_be()?;
        let z = r.f64_be()?;
        let pitch = r.u8()?;
        let yaw = r.u8()?;
        let head_yaw = r.u8()?;
        let data = r.varint()?;
        let vx = r.i16_be()?;
        let vy = r.i16_be()?;
        let vz = r.i16_be()?;
        r.finish()?;
        Ok(AddEntityPacket {
            entity_id,
            uuid,
            local_type_id: translated.local_id,
            type_id: translated.id.clone(),
            position: Vec3d { x, y, z },
            pitch,
            yaw,
            head_yaw,
            data,
            velocity: [vx, vy, vz],
        })
    }

    /// Semantically translate and encode an outbound (`Client -> Server` /
    /// peer) MC 1.21.1 `AddEntityPacket`.
    pub fn translate_add_entity_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &AddEntityPacket,
    ) -> Result<Vec<u8>> {
        packet.position.validate()?;
        let state = self.borrow_state()?;
        let translated =
            state
                .entity_type_outbound
                .translate_outbound(epoch, lifetime, packet.local_type_id)?;
        if translated.id != packet.type_id {
            return Err(Error::Invalid(
                "add entity packet type_id mismatches local_type_id",
            ));
        }
        let mut w = EntityWireWriter::new();
        w.varint(packet.entity_id)?;
        w.raw(&packet.uuid)?;
        w.varint(translated.server_id)?;
        w.f64_be(packet.position.x)?;
        w.f64_be(packet.position.y)?;
        w.f64_be(packet.position.z)?;
        w.u8(packet.pitch)?;
        w.u8(packet.yaw)?;
        w.u8(packet.head_yaw)?;
        w.varint(packet.data)?;
        w.i16_be(packet.velocity[0])?;
        w.i16_be(packet.velocity[1])?;
        w.i16_be(packet.velocity[2])?;
        Ok(w.finish())
    }

    /// Decode and semantically translate an inbound (`Server -> Client`)
    /// MC 1.21.1 `ClientboundSetEntityDataPacket`.
    pub fn translate_set_entity_data_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire: &[u8],
    ) -> Result<SetEntityDataPacket> {
        let (entity_types, entity_pub, serializer_pub) = {
            let state = self.borrow_state()?;
            let (entity_types, _serializers, pub_id) = Self::require_paired_tables(
                &state.entity_type_inbound,
                &state.serializer_inbound,
                epoch,
                lifetime,
            )?;
            (entity_types, pub_id, pub_id)
        };

        let mut r = EntityWireReader::new(wire)?;
        let entity_id = r.varint()?;
        let mut entries = Vec::new();
        let mut seen_indices = BTreeSet::new();

        loop {
            let index = r.u8()?;
            if index == METADATA_TERMINATOR {
                break;
            }
            if entries.len() >= MAX_METADATA_ENTRIES {
                return Err(Error::Limit("entity metadata entries"));
            }
            if !seen_indices.insert(index) {
                return Err(Error::Duplicate(format!("entity metadata index {index}")));
            }
            let server_serializer_id = r.varint()?;

            enum ResolvedSerializer {
                Builtin(BuiltinSerializerKind),
                Custom(Rc<dyn CustomEntitySerializerAdapter>),
            }

            let (local_serializer_id, serializer_id, resolved) = {
                let state = self.borrow_state()?;
                let _ = Self::require_same_publication(
                    &state.entity_type_inbound,
                    epoch,
                    lifetime,
                    entity_pub,
                )?;
                let _ = Self::require_same_publication(
                    &state.serializer_inbound,
                    epoch,
                    lifetime,
                    serializer_pub,
                )?;
                let translated = state.serializer_inbound.translate_inbound(
                    epoch,
                    lifetime,
                    server_serializer_id,
                )?;
                let registered =
                    state
                        .catalog
                        .serializers
                        .get(&translated.id)
                        .ok_or_else(|| {
                            Error::Missing(format!("entity serializer adapter {}", translated.id))
                        })?;
                let resolved = match &registered.adapter {
                    SerializerAdapterImpl::Builtin(kind) => ResolvedSerializer::Builtin(*kind),
                    SerializerAdapterImpl::Custom(adapter) => {
                        ResolvedSerializer::Custom(Rc::clone(adapter))
                    }
                };
                (translated.local_id, translated.id.clone(), resolved)
            };

            let value = match resolved {
                ResolvedSerializer::Builtin(kind) => {
                    decode_builtin_value(kind, &mut r, &entity_types)?
                }
                ResolvedSerializer::Custom(adapter) => {
                    let remaining = r.remaining();
                    let window = &remaining[..remaining.len().min(MAX_CUSTOM_SERIALIZER_BYTES)];
                    let (semantic, consumed) = adapter.decode_inbound(window, &entity_types)?;
                    if consumed > window.len() {
                        return Err(Error::Invalid(
                            "custom entity serializer consumed beyond available wire bytes",
                        ));
                    }
                    if semantic.len() > MAX_CUSTOM_SERIALIZER_BYTES {
                        return Err(Error::Limit("custom entity serializer"));
                    }
                    let _ = r.slice(consumed)?;
                    // Re-verify active epoch/lifetime and publication identity in case the
                    // external adapter triggered a re-entrant disconnect, revocation, or swap.
                    let state = self.borrow_state()?;
                    let _ = Self::require_same_publication(
                        &state.entity_type_inbound,
                        epoch,
                        lifetime,
                        entity_pub,
                    )?;
                    let _ = Self::require_same_publication(
                        &state.serializer_inbound,
                        epoch,
                        lifetime,
                        serializer_pub,
                    )?;
                    EntityMetadataValue::Custom {
                        serializer_id: serializer_id.clone(),
                        data: semantic,
                    }
                }
            };

            entries.push(EntityMetadataEntry {
                index,
                local_serializer_id,
                serializer_id,
                value,
            });
        }
        r.finish()?;
        Ok(SetEntityDataPacket { entity_id, entries })
    }

    /// Semantically translate and encode an outbound (`Client -> Server` /
    /// peer) MC 1.21.1 `SetEntityDataPacket`.
    pub fn translate_set_entity_data_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &SetEntityDataPacket,
    ) -> Result<Vec<u8>> {
        if packet.entries.len() > MAX_METADATA_ENTRIES {
            return Err(Error::Limit("entity metadata entries"));
        }
        let (entity_types, entity_pub, serializer_pub) = {
            let state = self.borrow_state()?;
            let (entity_types, _serializers, pub_id) = Self::require_paired_tables(
                &state.entity_type_outbound,
                &state.serializer_outbound,
                epoch,
                lifetime,
            )?;
            (entity_types, pub_id, pub_id)
        };

        let mut w = EntityWireWriter::new();
        w.varint(packet.entity_id)?;
        let mut seen_indices = BTreeSet::new();

        for entry in &packet.entries {
            if entry.index == METADATA_TERMINATOR {
                return Err(Error::Invalid("entity metadata index 0xFF is reserved"));
            }
            if !seen_indices.insert(entry.index) {
                return Err(Error::Duplicate(format!(
                    "entity metadata index {}",
                    entry.index
                )));
            }

            enum ResolvedSerializer {
                Builtin(BuiltinSerializerKind),
                Custom(Rc<dyn CustomEntitySerializerAdapter>),
            }

            let (server_serializer_id, serializer_id, resolved) = {
                let state = self.borrow_state()?;
                let _ = Self::require_same_publication(
                    &state.entity_type_outbound,
                    epoch,
                    lifetime,
                    entity_pub,
                )?;
                let _ = Self::require_same_publication(
                    &state.serializer_outbound,
                    epoch,
                    lifetime,
                    serializer_pub,
                )?;
                let translated = state.serializer_outbound.translate_outbound(
                    epoch,
                    lifetime,
                    entry.local_serializer_id,
                )?;
                if translated.id != entry.serializer_id {
                    return Err(Error::Invalid(
                        "entity metadata serializer_id mismatches local_serializer_id",
                    ));
                }
                let registered =
                    state
                        .catalog
                        .serializers
                        .get(&translated.id)
                        .ok_or_else(|| {
                            Error::Missing(format!("entity serializer adapter {}", translated.id))
                        })?;
                let resolved = match &registered.adapter {
                    SerializerAdapterImpl::Builtin(kind) => ResolvedSerializer::Builtin(*kind),
                    SerializerAdapterImpl::Custom(adapter) => {
                        ResolvedSerializer::Custom(Rc::clone(adapter))
                    }
                };
                (translated.server_id, translated.id.clone(), resolved)
            };

            w.u8(entry.index)?;
            w.varint(server_serializer_id)?;
            match resolved {
                ResolvedSerializer::Builtin(kind) => {
                    encode_builtin_value(kind, &entry.value, &mut w, &entity_types)?;
                }
                ResolvedSerializer::Custom(adapter) => match &entry.value {
                    EntityMetadataValue::Custom {
                        serializer_id: value_ser_id,
                        data,
                    } => {
                        if value_ser_id != &serializer_id {
                            return Err(Error::Invalid(
                                "custom metadata value serializer_id mismatch",
                            ));
                        }
                        if data.len() > MAX_CUSTOM_SERIALIZER_BYTES {
                            return Err(Error::Limit("custom entity serializer"));
                        }
                        let wire_bytes = adapter.encode_outbound(data, &entity_types)?;
                        if wire_bytes.len() > MAX_CUSTOM_SERIALIZER_BYTES {
                            return Err(Error::Limit("custom entity serializer"));
                        }
                        // Re-verify active epoch/lifetime and publication identity after external callback.
                        let state = self.borrow_state()?;
                        let _ = Self::require_same_publication(
                            &state.entity_type_outbound,
                            epoch,
                            lifetime,
                            entity_pub,
                        )?;
                        let _ = Self::require_same_publication(
                            &state.serializer_outbound,
                            epoch,
                            lifetime,
                            serializer_pub,
                        )?;
                        w.raw(&wire_bytes)?;
                    }
                    _ => {
                        return Err(Error::Invalid(
                            "custom entity serializer requires Custom metadata value",
                        ));
                    }
                },
            }
        }

        w.u8(METADATA_TERMINATOR)?;
        Ok(w.finish())
    }

    /// Decode and semantically translate an inbound (`Server -> Client`)
    /// NeoForge `neoforge:advanced_add_entity` (`IEntityWithComplexSpawn`) payload.
    pub fn translate_advanced_add_entity_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        expected_local_type_id: u32,
        wire: &[u8],
    ) -> Result<AdvancedAddEntityPacket> {
        let (entity_types, serializers, local_type_id, type_id, adapter) = {
            let state = self.borrow_state()?;
            let (entity_types, serializers, _) = Self::require_paired_tables(
                &state.entity_type_inbound,
                &state.serializer_inbound,
                epoch,
                lifetime,
            )?;
            let (local_type_id, type_id) = {
                let translated = entity_types.translate_outbound(expected_local_type_id)?;
                (translated.local_id, translated.id.clone())
            };
            let reg = state
                .catalog
                .entity_types
                .get(&type_id)
                .ok_or_else(|| Error::Missing(format!("entity type {type_id}")))?;
            if !reg.supports_complex_spawn {
                return Err(Error::Invalid(
                    "entity type does not support neoforge:advanced_add_entity",
                ));
            }
            let channel = Id::parse(ADVANCED_ADD_ENTITY_CHANNEL)?;
            let adapter = state
                .catalog
                .payload_adapters
                .get(&(type_id.clone(), channel))
                .ok_or_else(|| Error::Missing(format!("complex spawn adapter for {type_id}")))?;
            (
                entity_types,
                serializers,
                local_type_id,
                type_id,
                Rc::clone(adapter),
            )
        };

        let mut r = EntityWireReader::new(wire)?;
        let entity_id = r.varint()?;
        let custom_wire = r.bytes_prefixed(
            MAX_ENTITY_CUSTOM_PAYLOAD_BYTES,
            "advanced add entity payload",
        )?;
        r.finish()?;
        let semantic_payload = adapter.decode_inbound(custom_wire, &entity_types, &serializers)?;
        if semantic_payload.len() > MAX_ENTITY_CUSTOM_PAYLOAD_BYTES {
            return Err(Error::Limit("advanced add entity payload"));
        }

        // Re-verify active epoch/lifetime and publication identity after external callback.
        {
            let state = self.borrow_state()?;
            let _ = Self::require_same_publication(
                &state.entity_type_inbound,
                epoch,
                lifetime,
                entity_types.publication_id(),
            )?;
            let _ = Self::require_same_publication(
                &state.serializer_inbound,
                epoch,
                lifetime,
                serializers.publication_id(),
            )?;
        }

        Ok(AdvancedAddEntityPacket {
            entity_id,
            local_type_id,
            type_id,
            semantic_payload,
        })
    }

    /// Semantically translate and encode an outbound (`Client -> Server` /
    /// peer) NeoForge `neoforge:advanced_add_entity` payload.
    pub fn translate_advanced_add_entity_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &AdvancedAddEntityPacket,
    ) -> Result<Vec<u8>> {
        if packet.semantic_payload.len() > MAX_ENTITY_CUSTOM_PAYLOAD_BYTES {
            return Err(Error::Limit("advanced add entity payload"));
        }
        let (entity_types, serializers, adapter) = {
            let state = self.borrow_state()?;
            let (entity_types, serializers, _) = Self::require_paired_tables(
                &state.entity_type_outbound,
                &state.serializer_outbound,
                epoch,
                lifetime,
            )?;
            let translated = state.entity_type_outbound.translate_outbound(
                epoch,
                lifetime,
                packet.local_type_id,
            )?;
            if translated.id != packet.type_id {
                return Err(Error::Invalid(
                    "advanced add entity type_id mismatches local_type_id",
                ));
            }
            let reg = state
                .catalog
                .entity_types
                .get(&translated.id)
                .ok_or_else(|| Error::Missing(format!("entity type {}", translated.id)))?;
            if !reg.supports_complex_spawn {
                return Err(Error::Invalid(
                    "entity type does not support neoforge:advanced_add_entity",
                ));
            }
            let channel = Id::parse(ADVANCED_ADD_ENTITY_CHANNEL)?;
            let adapter = state
                .catalog
                .payload_adapters
                .get(&(translated.id.clone(), channel))
                .ok_or_else(|| {
                    Error::Missing(format!("complex spawn adapter for {}", translated.id))
                })?;
            (entity_types, serializers, Rc::clone(adapter))
        };

        let wire_payload =
            adapter.encode_outbound(&packet.semantic_payload, &entity_types, &serializers)?;

        // Re-verify active epoch/lifetime and publication identity after external callback.
        {
            let state = self.borrow_state()?;
            let _ = Self::require_same_publication(
                &state.entity_type_outbound,
                epoch,
                lifetime,
                entity_types.publication_id(),
            )?;
            let _ = Self::require_same_publication(
                &state.serializer_outbound,
                epoch,
                lifetime,
                serializers.publication_id(),
            )?;
        }

        let mut w = EntityWireWriter::new();
        w.varint(packet.entity_id)?;
        w.bytes_prefixed(
            &wire_payload,
            MAX_ENTITY_CUSTOM_PAYLOAD_BYTES,
            "advanced add entity payload",
        )?;
        Ok(w.finish())
    }

    /// Semantically verify and encode an outbound (`Client -> Server`)
    /// MC 1.21.1 `ServerboundInteractPacket`.
    ///
    /// Refuses interaction if the target entity's type is not published on the
    /// active `(epoch, lifetime)` outbound entity-type path.
    pub fn translate_interact_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &InteractEntityPacket,
    ) -> Result<Vec<u8>> {
        let state = self.borrow_state()?;
        let translated =
            state
                .entity_type_outbound
                .translate_outbound(epoch, lifetime, packet.local_type_id)?;
        if translated.id != packet.type_id {
            return Err(Error::Invalid(
                "interact entity type_id mismatches local_type_id",
            ));
        }
        let mut w = EntityWireWriter::new();
        w.varint(packet.entity_id)?;
        match packet.action {
            InteractAction::Interact(hand) => {
                w.varint(0)?;
                w.varint(hand.to_wire())?;
            }
            InteractAction::Attack => {
                w.varint(1)?;
            }
            InteractAction::InteractAt { target, hand } => {
                target.validate()?;
                w.varint(2)?;
                w.f32_be(target.x)?;
                w.f32_be(target.y)?;
                w.f32_be(target.z)?;
                w.varint(hand.to_wire())?;
            }
        }
        w.bool(packet.sneaking)?;
        Ok(w.finish())
    }

    /// Decode and semantically verify an inbound (`ServerboundInteractPacket`
    /// wire bytes) against the published inbound entity-type path.
    pub fn translate_interact_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        server_type_id: i32,
        wire: &[u8],
    ) -> Result<InteractEntityPacket> {
        let state = self.borrow_state()?;
        let translated =
            state
                .entity_type_inbound
                .translate_inbound(epoch, lifetime, server_type_id)?;
        let mut r = EntityWireReader::new(wire)?;
        let entity_id = r.varint()?;
        let action = match r.varint()? {
            0 => InteractAction::Interact(InteractionHand::from_wire(r.varint()?)?),
            1 => InteractAction::Attack,
            2 => {
                let x = r.f32_be()?;
                let y = r.f32_be()?;
                let z = r.f32_be()?;
                let hand = InteractionHand::from_wire(r.varint()?)?;
                InteractAction::InteractAt {
                    target: Vec3f { x, y, z },
                    hand,
                }
            }
            _ => return Err(Error::Invalid("interact entity action kind")),
        };
        let sneaking = r.bool_strict()?;
        r.finish()?;
        Ok(InteractEntityPacket {
            entity_id,
            local_type_id: translated.local_id,
            type_id: translated.id.clone(),
            action,
            sneaking,
        })
    }

    /// Decode and semantically translate an inbound (`Server -> Client`)
    /// entity-scoped custom mod payload.
    ///
    /// Rejects `neoforge:advanced_add_entity`; callers must use
    /// [`Self::translate_advanced_add_entity_inbound`] for complex spawn payloads.
    pub fn translate_entity_payload_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        channel: &Id,
        wire: &[u8],
    ) -> Result<EntityCustomPayload> {
        if channel.as_str() == ADVANCED_ADD_ENTITY_CHANNEL {
            return Err(Error::Invalid(
                "neoforge:advanced_add_entity must use translate_advanced_add_entity_inbound",
            ));
        }

        let (entity_types, serializers) = {
            let state = self.borrow_state()?;
            let (entity_types, serializers, _) = Self::require_paired_tables(
                &state.entity_type_inbound,
                &state.serializer_inbound,
                epoch,
                lifetime,
            )?;
            (entity_types, serializers)
        };

        let mut r = EntityWireReader::new(wire)?;
        let entity_id = r.varint()?;
        let server_type_id = r.varint()?;
        let raw_payload =
            r.bytes_prefixed(MAX_ENTITY_CUSTOM_PAYLOAD_BYTES, "entity custom payload")?;
        r.finish()?;

        let (local_type_id, type_id, adapter) = {
            let state = self.borrow_state()?;
            let _ = Self::require_same_publication(
                &state.entity_type_inbound,
                epoch,
                lifetime,
                entity_types.publication_id(),
            )?;
            let _ = Self::require_same_publication(
                &state.serializer_inbound,
                epoch,
                lifetime,
                serializers.publication_id(),
            )?;
            let translated =
                state
                    .entity_type_inbound
                    .translate_inbound(epoch, lifetime, server_type_id)?;
            let adapter = state
                .catalog
                .payload_adapters
                .get(&(translated.id.clone(), channel.clone()))
                .ok_or_else(|| {
                    Error::Missing(format!(
                        "entity payload adapter for {}::{channel}",
                        translated.id
                    ))
                })?;
            (
                translated.local_id,
                translated.id.clone(),
                Rc::clone(adapter),
            )
        };

        let semantic_payload = adapter.decode_inbound(raw_payload, &entity_types, &serializers)?;
        if semantic_payload.len() > MAX_ENTITY_CUSTOM_PAYLOAD_BYTES {
            return Err(Error::Limit("entity custom payload"));
        }

        // Re-verify active epoch/lifetime and publication identity after external callback.
        {
            let state = self.borrow_state()?;
            let _ = Self::require_same_publication(
                &state.entity_type_inbound,
                epoch,
                lifetime,
                entity_types.publication_id(),
            )?;
            let _ = Self::require_same_publication(
                &state.serializer_inbound,
                epoch,
                lifetime,
                serializers.publication_id(),
            )?;
        }

        Ok(EntityCustomPayload {
            entity_id,
            local_type_id,
            type_id,
            channel: channel.clone(),
            semantic_payload,
        })
    }

    /// Semantically translate and encode an outbound (`Client -> Server`)
    /// entity-scoped custom mod payload.
    ///
    /// Rejects `neoforge:advanced_add_entity`; callers must use
    /// [`Self::translate_advanced_add_entity_outbound`] for complex spawn payloads.
    pub fn translate_entity_payload_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        payload: &EntityCustomPayload,
    ) -> Result<Vec<u8>> {
        if payload.channel.as_str() == ADVANCED_ADD_ENTITY_CHANNEL {
            return Err(Error::Invalid(
                "neoforge:advanced_add_entity must use translate_advanced_add_entity_outbound",
            ));
        }
        if payload.semantic_payload.len() > MAX_ENTITY_CUSTOM_PAYLOAD_BYTES {
            return Err(Error::Limit("entity custom payload"));
        }
        let (entity_types, serializers, server_type_id, adapter) = {
            let state = self.borrow_state()?;
            let (entity_types, serializers, _) = Self::require_paired_tables(
                &state.entity_type_outbound,
                &state.serializer_outbound,
                epoch,
                lifetime,
            )?;
            let translated = state.entity_type_outbound.translate_outbound(
                epoch,
                lifetime,
                payload.local_type_id,
            )?;
            if translated.id != payload.type_id {
                return Err(Error::Invalid(
                    "entity custom payload type_id mismatches local_type_id",
                ));
            }
            let adapter = state
                .catalog
                .payload_adapters
                .get(&(translated.id.clone(), payload.channel.clone()))
                .ok_or_else(|| {
                    Error::Missing(format!(
                        "entity payload adapter for {}::{}",
                        translated.id, payload.channel
                    ))
                })?;
            (
                entity_types,
                serializers,
                translated.server_id,
                Rc::clone(adapter),
            )
        };

        let wire_payload =
            adapter.encode_outbound(&payload.semantic_payload, &entity_types, &serializers)?;

        // Re-verify active epoch/lifetime and publication identity after external callback.
        {
            let state = self.borrow_state()?;
            let _ = Self::require_same_publication(
                &state.entity_type_outbound,
                epoch,
                lifetime,
                entity_types.publication_id(),
            )?;
            let _ = Self::require_same_publication(
                &state.serializer_outbound,
                epoch,
                lifetime,
                serializers.publication_id(),
            )?;
        }

        let mut w = EntityWireWriter::new();
        w.varint(payload.entity_id)?;
        w.varint(server_type_id)?;
        w.bytes_prefixed(
            &wire_payload,
            MAX_ENTITY_CUSTOM_PAYLOAD_BYTES,
            "entity custom payload",
        )?;
        Ok(w.finish())
    }
}

fn decode_builtin_value(
    kind: BuiltinSerializerKind,
    r: &mut EntityWireReader<'_>,
    entity_types: &PublishedRegistryTable,
) -> Result<EntityMetadataValue> {
    match kind {
        BuiltinSerializerKind::Byte => Ok(EntityMetadataValue::Byte(r.i8()?)),
        BuiltinSerializerKind::VarInt => Ok(EntityMetadataValue::VarInt(r.varint()?)),
        BuiltinSerializerKind::VarLong => Ok(EntityMetadataValue::VarLong(r.varlong()?)),
        BuiltinSerializerKind::Float => Ok(EntityMetadataValue::Float(r.f32_be()?)),
        BuiltinSerializerKind::String => Ok(EntityMetadataValue::String(
            r.string(MAX_METADATA_STRING_BYTES)?,
        )),
        BuiltinSerializerKind::Boolean => Ok(EntityMetadataValue::Boolean(r.bool_strict()?)),
        BuiltinSerializerKind::Rotations => {
            let x = r.f32_be()?;
            let y = r.f32_be()?;
            let z = r.f32_be()?;
            Ok(EntityMetadataValue::Rotations(Vec3f { x, y, z }))
        }
        BuiltinSerializerKind::BlockPos => Ok(EntityMetadataValue::BlockPos(
            EntityBlockPos::unpack(r.i64_be()?),
        )),
        BuiltinSerializerKind::OptionalBlockPos => {
            if r.bool_strict()? {
                Ok(EntityMetadataValue::OptionalBlockPos(Some(
                    EntityBlockPos::unpack(r.i64_be()?),
                )))
            } else {
                Ok(EntityMetadataValue::OptionalBlockPos(None))
            }
        }
        BuiltinSerializerKind::Direction => Ok(EntityMetadataValue::Direction(
            EntityDirection::from_wire(r.varint()?)?,
        )),
        BuiltinSerializerKind::OptionalUuid => {
            if r.bool_strict()? {
                Ok(EntityMetadataValue::OptionalUuid(Some(r.uuid()?)))
            } else {
                Ok(EntityMetadataValue::OptionalUuid(None))
            }
        }
        BuiltinSerializerKind::Pose => Ok(EntityMetadataValue::Pose(EntityPose::from_wire(
            r.varint()?,
        )?)),
        BuiltinSerializerKind::OptionalUnsignedInt => {
            let raw = r.varint()?;
            if raw < 0 {
                return Err(Error::Invalid("negative optional unsigned int"));
            }
            if raw == 0 {
                Ok(EntityMetadataValue::OptionalUnsignedInt(None))
            } else {
                Ok(EntityMetadataValue::OptionalUnsignedInt(Some(
                    (raw - 1) as u32,
                )))
            }
        }
        BuiltinSerializerKind::Vector3 => {
            let x = r.f32_be()?;
            let y = r.f32_be()?;
            let z = r.f32_be()?;
            Ok(EntityMetadataValue::Vector3(Vec3f { x, y, z }))
        }
        BuiltinSerializerKind::Quaternion => {
            let x = r.f32_be()?;
            let y = r.f32_be()?;
            let z = r.f32_be()?;
            let w = r.f32_be()?;
            Ok(EntityMetadataValue::Quaternion(Quaternionf { x, y, z, w }))
        }
        BuiltinSerializerKind::EntityTypeRef => {
            let server_type_id = r.varint()?;
            let translated = entity_types.translate_inbound(server_type_id)?;
            Ok(EntityMetadataValue::EntityTypeRef {
                local_type_id: translated.local_id,
                type_id: translated.id.clone(),
            })
        }
    }
}

fn encode_builtin_value(
    kind: BuiltinSerializerKind,
    value: &EntityMetadataValue,
    w: &mut EntityWireWriter,
    entity_types: &PublishedRegistryTable,
) -> Result<()> {
    match (kind, value) {
        (BuiltinSerializerKind::Byte, EntityMetadataValue::Byte(v)) => w.i8(*v),
        (BuiltinSerializerKind::VarInt, EntityMetadataValue::VarInt(v)) => w.varint(*v),
        (BuiltinSerializerKind::VarLong, EntityMetadataValue::VarLong(v)) => w.varlong(*v),
        (BuiltinSerializerKind::Float, EntityMetadataValue::Float(v)) => w.f32_be(*v),
        (BuiltinSerializerKind::String, EntityMetadataValue::String(s)) => {
            w.string(s, MAX_METADATA_STRING_BYTES)
        }
        (BuiltinSerializerKind::Boolean, EntityMetadataValue::Boolean(v)) => w.bool(*v),
        (BuiltinSerializerKind::Rotations, EntityMetadataValue::Rotations(v)) => {
            v.validate()?;
            w.f32_be(v.x)?;
            w.f32_be(v.y)?;
            w.f32_be(v.z)
        }
        (BuiltinSerializerKind::BlockPos, EntityMetadataValue::BlockPos(p)) => w.i64_be(p.pack()?),
        (BuiltinSerializerKind::OptionalBlockPos, EntityMetadataValue::OptionalBlockPos(opt)) => {
            match opt {
                Some(p) => {
                    w.bool(true)?;
                    w.i64_be(p.pack()?)
                }
                None => w.bool(false),
            }
        }
        (BuiltinSerializerKind::Direction, EntityMetadataValue::Direction(d)) => {
            w.varint(d.to_wire())
        }
        (BuiltinSerializerKind::OptionalUuid, EntityMetadataValue::OptionalUuid(opt)) => {
            match opt {
                Some(uuid) => {
                    w.bool(true)?;
                    w.raw(uuid)
                }
                None => w.bool(false),
            }
        }
        (BuiltinSerializerKind::Pose, EntityMetadataValue::Pose(p)) => w.varint(p.to_wire()),
        (
            BuiltinSerializerKind::OptionalUnsignedInt,
            EntityMetadataValue::OptionalUnsignedInt(opt),
        ) => match opt {
            None => w.varint(0),
            Some(v) => {
                if *v >= i32::MAX as u32 {
                    return Err(Error::Limit("optional unsigned int"));
                }
                w.varint((*v + 1) as i32)
            }
        },
        (BuiltinSerializerKind::Vector3, EntityMetadataValue::Vector3(v)) => {
            v.validate()?;
            w.f32_be(v.x)?;
            w.f32_be(v.y)?;
            w.f32_be(v.z)
        }
        (BuiltinSerializerKind::Quaternion, EntityMetadataValue::Quaternion(q)) => {
            q.validate()?;
            w.f32_be(q.x)?;
            w.f32_be(q.y)?;
            w.f32_be(q.z)?;
            w.f32_be(q.w)
        }
        (
            BuiltinSerializerKind::EntityTypeRef,
            EntityMetadataValue::EntityTypeRef {
                local_type_id,
                type_id,
            },
        ) => {
            let translated = entity_types.translate_outbound(*local_type_id)?;
            if &translated.id != type_id {
                return Err(Error::Invalid(
                    "entity metadata EntityTypeRef type_id mismatches local_type_id",
                ));
            }
            w.varint(translated.server_id)
        }
        _ => Err(Error::Invalid(
            "entity metadata value kind mismatches serializer kind",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_transaction::{
        AliasPolicy, ContentTransactionHost, ContentTransactionLimits, SupportedContentInventory,
    };
    use crate::registry::Snapshot;
    use crate::registry_sync::RegistrySyncHost;

    fn make_entity_host(profile: &str) -> (ContentLifetime, ContentTransactionHost, EntityRuntime) {
        let lifetime = ContentLifetime::new("1.21.1", 767, "21.1.248", 1, profile).unwrap();
        let mut catalog = EntitySemanticCatalog::new();
        catalog
            .register_builtin_serializer("minecraft:byte", 0, BuiltinSerializerKind::Byte, "ser-v1")
            .unwrap();
        catalog
            .register_entity_type(
                EntityTypeRegistration::new("minecraft:pig", 1, 101, "entity-v1").unwrap(),
            )
            .unwrap();
        let (entity_spec, serializer_spec) = catalog
            .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
            .unwrap();
        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![entity_spec, serializer_spec],
        )
        .unwrap();
        let (runtime, consumers) = catalog.build_runtime().unwrap();
        let mut host = ContentTransactionHost::new(inventory, consumers).unwrap();
        let mut snapshots = BTreeMap::new();
        let et_reg = Id::parse("minecraft:entity_type").unwrap();
        snapshots.insert(
            et_reg.clone(),
            Snapshot {
                registry: et_reg,
                ids: BTreeMap::from([(10, Id::parse("minecraft:pig").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );
        let ser_reg = Id::parse("neoforge:entity_data_serializers").unwrap();
        snapshots.insert(
            ser_reg.clone(),
            Snapshot {
                registry: ser_reg,
                ids: BTreeMap::from([(0, Id::parse("minecraft:byte").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );
        let staged = host.validate_content(1, &snapshots).unwrap();
        host.commit_atomically(1, staged).unwrap();
        (lifetime, host, runtime)
    }

    #[test]
    fn entity_runtime_rejects_mismatched_endpoint_publications_and_clears_staged_on_revoke() {
        let (lifetime, host_a, rt_a) = make_entity_host("ent-pub-shared");
        let (_lifetime_b, host_b, _rt_b) = make_entity_host("ent-pub-shared");
        assert_eq!(rt_a.active_epoch(), Some(1));

        let snap_b = host_b.active_snapshot().unwrap();
        let ser_table_b = snap_b
            .table(&Id::parse("neoforge:entity_data_serializers").unwrap())
            .unwrap()
            .clone();

        // Test CachedEndpoint::revoke_publication clears staged cache.
        {
            let mut state = rt_a.shared.borrow_mut();
            state.serializer_inbound.stage(1, &ser_table_b).unwrap();
            assert!(state.serializer_inbound.staged.is_some());
            state
                .serializer_inbound
                .revoke_publication(1, ser_table_b.publication_id());
            assert!(state.serializer_inbound.staged.is_none());
        }

        // Inject a different publication on serializer_inbound while entity_type_inbound stays on host_a.
        {
            let mut state = rt_a.shared.borrow_mut();
            state.serializer_inbound.stage(1, &ser_table_b).unwrap();
            state.serializer_inbound.activate(1).unwrap();
            state.serializer_inbound.finalize_commit(1);
        }
        assert!(rt_a.active_epoch().is_none());
        assert!(matches!(
            rt_a.translate_set_entity_data_inbound(1, &lifetime, &[0x01, 0xFF]),
            Err(Error::State(_))
        ));

        // Non-panicking teardown on active borrow conflict poisons the runtime fail-closed.
        let mut handle = EntityConsumerHandle {
            shared: Rc::clone(&rt_a.shared),
            poisoned: Rc::clone(&rt_a.poisoned),
            slot: EndpointSlot::EntityTypeInbound,
            path: PacketPath::new(
                ContentDomain::EntityType,
                PacketDirection::Inbound,
                "horizon:test_entity_teardown",
            )
            .unwrap(),
        };
        {
            let _borrow_guard = rt_a.shared.borrow();
            handle.rollback_publication(1, host_a.active_snapshot().unwrap().publication_id());
            handle.revoke_publication(1, host_a.active_snapshot().unwrap().publication_id());
        }
        assert!(rt_a.active_epoch().is_none());
        assert!(matches!(
            rt_a.translate_set_entity_data_inbound(1, &lifetime, &[0x01, 0xFF]),
            Err(Error::State(_))
        ));
        assert!(matches!(handle.verify_clean_state(), Err(Error::State(_))));
    }

    #[test]
    fn entity_consumer_handle_prunes_settled_backups_and_checks_clean_state() {
        let make_catalog = || {
            let mut catalog = EntitySemanticCatalog::new();
            catalog
                .register_builtin_serializer(
                    "minecraft:byte",
                    0,
                    BuiltinSerializerKind::Byte,
                    "ser-v1",
                )
                .unwrap();
            catalog
                .register_entity_type(
                    EntityTypeRegistration::new("minecraft:pig", 1, 101, "entity-v1").unwrap(),
                )
                .unwrap();
            catalog
        };
        let (entity_spec, serializer_spec) = make_catalog()
            .build_registry_specs(AliasPolicy::RejectAll, AliasPolicy::RejectAll, true)
            .unwrap();
        let lifetime = ContentLifetime::new("1.21.1", 767, "21.1.248", 1, "ent-prune").unwrap();
        let inventory = SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![entity_spec, serializer_spec],
        )
        .unwrap();
        let (_runtime, consumers) = make_catalog().build_runtime().unwrap();
        let paths: Vec<PacketPath> = consumers.iter().map(|c| c.path().clone()).collect();
        let mut host = ContentTransactionHost::new(inventory.clone(), consumers).unwrap();

        let mut snapshots = BTreeMap::new();
        let et_reg = Id::parse("minecraft:entity_type").unwrap();
        snapshots.insert(
            et_reg.clone(),
            Snapshot {
                registry: et_reg.clone(),
                ids: BTreeMap::from([(10, Id::parse("minecraft:pig").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );
        let ser_reg = Id::parse("neoforge:entity_data_serializers").unwrap();
        snapshots.insert(
            ser_reg.clone(),
            Snapshot {
                registry: ser_reg,
                ids: BTreeMap::from([(0, Id::parse("minecraft:byte").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );

        let staged1 = host.validate_content(1, &snapshots).unwrap();
        host.commit_atomically(1, staged1).unwrap();
        for path in &paths {
            assert_eq!(
                host.consumer(path)
                    .unwrap()
                    .finalized_rollback_backups_len_for_test(),
                0,
                "entity consumer {path:?} retained settled backup after epoch 1"
            );
        }
        let consumers2 = host.into_consumers().unwrap();
        let mut host2 = ContentTransactionHost::new(inventory.clone(), consumers2).unwrap();
        let staged2 = host2.validate_content(2, &snapshots).unwrap();
        host2.commit_atomically(2, staged2).unwrap();
        for path in &paths {
            assert_eq!(
                host2
                    .consumer(path)
                    .unwrap()
                    .finalized_rollback_backups_len_for_test(),
                0,
                "entity consumer {path:?} retained settled backup after epoch 2"
            );
        }

        // Verify EntityConsumerHandle::verify_clean_state rejects residual unsettled
        // backup and prunes settled backup once finalized flag becomes true.
        struct CaptureUnfinalized {
            inner: Box<dyn ContentPacketPathConsumer>,
            captured: std::rc::Rc<std::cell::RefCell<Option<PublishedRegistryTable>>>,
        }
        impl ContentPacketPathConsumer for CaptureUnfinalized {
            fn path(&self) -> &PacketPath {
                self.inner.path()
            }
            fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
                *self.captured.borrow_mut() = Some(table.clone());
                self.inner.stage(epoch, table)
            }
            fn activate(&mut self, _epoch: u64) -> Result<()> {
                Err(Error::State("abort before finalize"))
            }
            fn rollback(&mut self, epoch: u64) {
                self.inner.rollback(epoch);
            }
            fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
                self.inner.rollback_publication(epoch, publication_id);
            }
            fn finalize_commit(&mut self, epoch: u64) {
                self.inner.finalize_commit(epoch);
            }
            fn revoke_epoch(&mut self, epoch: u64) {
                self.inner.revoke_epoch(epoch);
            }
            fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
                self.inner.revoke_publication(epoch, publication_id);
            }
            fn active_epoch(&self) -> Option<u64> {
                self.inner.active_epoch()
            }
            fn has_staged(&self) -> bool {
                self.inner.has_staged()
            }
            fn verify_clean_state(&self) -> Result<()> {
                self.inner.verify_clean_state()
            }
            fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
                self.inner.verify_activated(epoch, publication_id)
            }
            fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
                self.inner.verify_finalized(epoch, publication_id)
            }
        }

        let target_path = entity_type_inbound_path().unwrap();
        let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (_rt_cap, mut consumers_cap) = make_catalog().build_runtime().unwrap();
        let cap_idx = consumers_cap
            .iter()
            .position(|c| c.path() == &target_path)
            .unwrap();
        let inner = std::mem::replace(
            &mut consumers_cap[cap_idx],
            Box::new(PacketPathEndpoint::new(target_path.clone())),
        );
        consumers_cap[cap_idx] = Box::new(CaptureUnfinalized {
            inner,
            captured: std::rc::Rc::clone(&captured),
        });
        let mut host_a = ContentTransactionHost::new(inventory.clone(), consumers_cap).unwrap();
        let s1 = host_a.validate_content(1, &snapshots).unwrap();
        assert!(host_a.commit_atomically(1, s1).is_err());
        let tbl1 = captured.borrow().clone().unwrap();
        assert!(!tbl1.is_finalized());

        let mut host_b =
            ContentTransactionHost::new(inventory, make_catalog().build_runtime().unwrap().1)
                .unwrap();
        let s2 = host_b.validate_content(2, &snapshots).unwrap();
        host_b.commit_atomically(2, s2).unwrap();
        let tbl2 = host_b
            .active_snapshot()
            .unwrap()
            .table(&et_reg)
            .unwrap()
            .clone();

        let (rt_c, mut consumers_c) = make_catalog().build_runtime().unwrap();
        let idx = consumers_c
            .iter()
            .position(|c| c.path() == &target_path)
            .unwrap();
        let handle = &mut consumers_c[idx];

        // 1. Cleanly idle handle succeeds even while an EntityRuntime read borrow is active.
        {
            let _read_guard = rt_c.borrow_state().unwrap();
            assert!(handle.verify_clean_state().is_ok());
        }

        // 2. Active handle with settled backups returns endpoint state error (not borrow
        // conflict) while read borrow is held and does NOT prune backups.
        handle.stage(1, &tbl1).unwrap();
        handle.activate(1).unwrap();
        handle.finalize_commit(1);
        let tbl2_unsettled_flag = tbl2.finalization_flag();
        tbl2_unsettled_flag.store(false, std::sync::atomic::Ordering::Release);
        handle.stage(2, &tbl2).unwrap();
        handle.activate(2).unwrap();
        handle.finalize_commit(2);
        tbl1.finalization_flag()
            .store(true, std::sync::atomic::Ordering::Release);
        tbl2_unsettled_flag.store(true, std::sync::atomic::Ordering::Release);
        {
            let _read_guard = rt_c.borrow_state().unwrap();
            match handle.verify_clean_state() {
                Err(Error::State(msg)) => assert!(
                    msg.contains("already has active, staged, or residual rollback state"),
                    "unexpected error while active under read borrow: {msg}"
                ),
                other => panic!("expected endpoint state error, got: {other:?}"),
            }
        }
        assert_eq!(handle.finalized_rollback_backups_len_for_test(), 2);

        // Reset handle cleanly for idle tests.
        handle.revoke_epoch(1);
        handle.revoke_epoch(2);
        assert!(handle.verify_clean_state().is_ok());

        // 3. Idle handle with 1 unsettled backup returns endpoint state error (not borrow
        // conflict) while read borrow is held.
        tbl1.finalization_flag()
            .store(false, std::sync::atomic::Ordering::Release);
        handle.stage(1, &tbl1).unwrap();
        handle.activate(1).unwrap();
        handle.finalize_commit(1);
        handle.stage(2, &tbl2).unwrap();
        handle.activate(2).unwrap();
        handle.revoke_publication(2, tbl2.publication_id());
        assert_eq!(handle.active_epoch(), None);
        assert!(!handle.has_staged());
        assert_eq!(handle.finalized_rollback_backups_len_for_test(), 1);
        {
            let _read_guard = rt_c.borrow_state().unwrap();
            match handle.verify_clean_state() {
                Err(Error::State(msg)) => assert!(
                    msg.contains("already has active, staged, or residual rollback state"),
                    "unexpected error with unsettled backup under read borrow: {msg}"
                ),
                other => panic!("expected endpoint state error, got: {other:?}"),
            }
        }

        // 4. Idle handle with 1 settled backup AND a staged table returns endpoint state
        // error (with and without read borrow) and does NOT prune.
        tbl1.finalization_flag()
            .store(true, std::sync::atomic::Ordering::Release);
        handle.stage(2, &tbl2).unwrap();
        assert_eq!(handle.active_epoch(), None);
        assert!(handle.has_staged());
        {
            let _read_guard = rt_c.borrow_state().unwrap();
            match handle.verify_clean_state() {
                Err(Error::State(msg)) => assert!(
                    msg.contains("already has active, staged, or residual rollback state"),
                    "unexpected error while staged under read borrow: {msg}"
                ),
                other => panic!("expected endpoint state error, got: {other:?}"),
            }
        }
        assert!(matches!(handle.verify_clean_state(), Err(Error::State(_))));
        assert_eq!(handle.finalized_rollback_backups_len_for_test(), 1);
        handle.rollback(2);
        assert!(!handle.has_staged());

        // 5. Idle handle with 1 settled backup and NO staged table reports borrow conflict
        // while read borrow is held (without poisoning), then prunes and succeeds once dropped.
        {
            let _read_guard = rt_c.borrow_state().unwrap();
            match handle.verify_clean_state() {
                Err(Error::State(msg)) => assert!(
                    msg.contains("borrow conflict"),
                    "expected borrow conflict when pruning needed, got: {msg}"
                ),
                other => panic!("expected borrow conflict error, got: {other:?}"),
            }
        }
        assert!(handle.verify_clean_state().is_ok());
        assert_eq!(handle.finalized_rollback_backups_len_for_test(), 0);
    }
}
