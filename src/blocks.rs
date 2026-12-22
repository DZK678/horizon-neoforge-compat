//! Semantic block, block-state, chunk-section, and paletted-container
//! translation in both directions (`GOAL.md` step 21, `blocks`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! This module plugs directly into Step 19's transactional content publication
//! coordinator ([`crate::content_transaction::ContentTransactionHost`] and
//! [`crate::content_transaction::ContentPacketPathConsumer`]):
//! - [`BlockProperty`], [`BlockDefinition`], and [`BlockCatalog`]: host-attested
//!   block and property schemas with deterministic non-zero semantic
//!   fingerprints and disjoint local block-state ID ranges.
//! - [`ServerStateLayout`] and [`BlockStateTable`]: compiled, immutable,
//!   epoch- and lifetime-bound bidirectional translation between server and
//!   local block IDs and global block-state IDs, including explicit property
//!   and value permutation support. Unknown server or local IDs always fail
//!   closed (never falling back to air or passing raw IDs through).
//! - [`PalettedContainer`]: exact MC 1.21.1 non-spanning bit-packed storage for
//!   both `SECTION_STATES` (4096 entries) and `SECTION_BIOMES` (64 entries),
//!   supporting `SingleValued`, `Indirect`, and `Direct` palettes in both
//!   directions with dynamic direct-palette bit-width retargeting.
//! - [`LevelChunkSection`], [`ChunkBlockEntity`], and [`ChunkSectionColumn`]:
//!   atomic multi-section chunk and block-entity translation in both
//!   directions.
//! - Real protocol 767 block packet codecs: [`BlockUpdatePacket`],
//!   [`SectionBlocksUpdatePacket`], [`BlockEventPacket`],
//!   [`BlockEntityDataPacket`], [`UseItemOnPacket`], and
//!   [`PlayerBlockActionPacket`].
//! - [`BlockPathConsumer`] and [`SharedBlockPathConsumer`]: concrete
//!   two-phase transactional [`ContentPacketPathConsumer`] implementations
//!   for [`ContentDomain::Block`] that compile and validate [`BlockStateTable`]
//!   during `stage`, swap atomically on `activate`, roll back without panicking
//!   on failure or unwind, and revoke cleanly on epoch teardown.
//!
//! This module does NOT alter either production finish refusal. The client
//! still CANNOT JOIN.

use crate::{
    codec::Id,
    content_transaction::{
        ContentDomain, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        PacketDirection, PacketPath, PublishedRegistryTable,
    },
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Number of block states in one 16x16x16 Minecraft chunk section.
pub const SECTION_VOLUME: usize = 4_096;
/// Number of biome entries in one 4x4x4 Minecraft chunk section.
pub const BIOME_VOLUME: usize = 64;
/// Minimum indirect bits-per-entry emitted for `SECTION_STATES` (vanilla 1.21.1).
pub const BLOCK_INDIRECT_MIN_BITS: u8 = 4;
/// Maximum indirect bits-per-entry for `SECTION_STATES` (vanilla 1.21.1).
pub const BLOCK_INDIRECT_MAX_BITS: u8 = 8;
/// Hard safety cap on direct bits-per-entry for `SECTION_STATES`.
pub const BLOCK_DIRECT_MAX_BITS: u8 = 24;
/// Minimum indirect bits-per-entry for `SECTION_BIOMES`.
pub const BIOME_INDIRECT_MIN_BITS: u8 = 1;
/// Maximum indirect bits-per-entry for `SECTION_BIOMES` (vanilla 1.21.1).
pub const BIOME_INDIRECT_MAX_BITS: u8 = 3;
/// Hard safety cap on direct bits-per-entry for `SECTION_BIOMES`.
pub const BIOME_DIRECT_MAX_BITS: u8 = 16;

/// Maximum number of block-state properties on a single block definition.
pub const MAX_PROPERTIES_PER_BLOCK: usize = 16;
/// Maximum number of allowed values on a single block-state property.
pub const MAX_VALUES_PER_PROPERTY: usize = 64;
/// Maximum number of Cartesian block states for a single block definition.
pub const MAX_STATES_PER_BLOCK: u32 = 4_096;
/// Maximum total local or server block states across one compiled table.
pub const MAX_TOTAL_BLOCK_STATES: usize = 262_144;
/// Maximum byte length of a block property name.
pub const MAX_PROPERTY_NAME_LEN: usize = 64;
/// Maximum byte length of a block property value.
pub const MAX_PROPERTY_VALUE_LEN: usize = 64;

/// Maximum number of vertical sections in a single chunk column.
pub const MAX_CHUNK_SECTIONS: usize = 64;
/// Maximum byte length of a decoded/encoded chunk section payload buffer.
pub const MAX_CHUNK_BYTES: usize = 2 * 1024 * 1024;
/// Maximum byte length of a single non-chunk block packet body.
pub const MAX_BLOCK_PACKET_BYTES: usize = 256 * 1024;
/// Maximum number of entries in a single [`SectionBlocksUpdatePacket`].
pub const MAX_SECTION_BLOCK_UPDATES: usize = SECTION_VOLUME;
/// Maximum number of block entities in a single chunk column.
pub const MAX_CHUNK_BLOCK_ENTITIES: usize = SECTION_VOLUME;
/// Maximum byte length of a single block entity NBT payload.
pub const MAX_BLOCK_ENTITY_NBT_BYTES: usize = 65_536;

/// Signed 26-bit minimum X/Z coordinate for packed [`BlockPos`].
pub const BLOCK_POS_XZ_MIN: i32 = -(1 << 25);
/// Signed 26-bit maximum X/Z coordinate for packed [`BlockPos`].
pub const BLOCK_POS_XZ_MAX: i32 = (1 << 25) - 1;
/// Signed 12-bit minimum Y coordinate for packed [`BlockPos`].
pub const BLOCK_POS_Y_MIN: i32 = -(1 << 11);
/// Signed 12-bit maximum Y coordinate for packed [`BlockPos`].
pub const BLOCK_POS_Y_MAX: i32 = (1 << 11) - 1;

/// Signed 22-bit minimum X/Z coordinate for packed [`SectionPos`].
pub const SECTION_POS_XZ_MIN: i32 = -(1 << 21);
/// Signed 22-bit maximum X/Z coordinate for packed [`SectionPos`].
pub const SECTION_POS_XZ_MAX: i32 = (1 << 21) - 1;
/// Signed 20-bit minimum Y coordinate for packed [`SectionPos`].
pub const SECTION_POS_Y_MIN: i32 = -(1 << 19);
/// Signed 20-bit maximum Y coordinate for packed [`SectionPos`].
pub const SECTION_POS_Y_MAX: i32 = (1 << 19) - 1;

fn validate_property_token(s: &str, max_len: usize, label: &'static str) -> Result<()> {
    if s.is_empty() {
        return Err(Error::Invalid(label));
    }
    if s.len() > max_len {
        return Err(Error::Limit(label));
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        return Err(Error::Invalid(label));
    }
    Ok(())
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

fn fnv1a_update_len_prefixed(hash: u64, bytes: &[u8]) -> u64 {
    let hash = fnv1a_update(hash, &(bytes.len() as u64).to_le_bytes());
    fnv1a_update(hash, bytes)
}

fn ceil_log2_u32(n: u32) -> u8 {
    if n <= 1 {
        return 0;
    }
    (32 - (n - 1).leading_zeros()) as u8
}

/// Bounded binary reader for Minecraft 1.21.1 (protocol 767) block/chunk wire payloads.
struct WireReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> WireReader<'a> {
    fn new(bytes: &'a [u8], max_bytes: usize, label: &'static str) -> Result<Self> {
        if bytes.len() > max_bytes {
            return Err(Error::Limit(label));
        }
        Ok(Self { bytes, pos: 0 })
    }

    fn u8(&mut self) -> Result<u8> {
        let b = *self.bytes.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn bool(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid("boolean wire byte")),
        }
    }

    fn i16_be(&mut self) -> Result<i16> {
        let end = self.pos.checked_add(2).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(i16::from_be_bytes([slice[0], slice[1]]))
    }

    fn f32_be(&mut self) -> Result<f32> {
        let end = self.pos.checked_add(4).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(f32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn i64_be(&mut self) -> Result<i64> {
        let end = self.pos.checked_add(8).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(i64::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    fn u64_be(&mut self) -> Result<u64> {
        Ok(self.i64_be()? as u64)
    }

    fn varint(&mut self) -> Result<i32> {
        let mut out = 0u32;
        for n in 0..5 {
            let b = self.u8()?;
            if n == 4 && b & 0xf0 != 0 {
                return Err(Error::VarInt);
            }
            out |= u32::from(b & 0x7f) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out as i32);
            }
        }
        Err(Error::VarInt)
    }

    fn varlong(&mut self) -> Result<u64> {
        let mut out = 0u64;
        for n in 0..10 {
            let b = self.u8()?;
            if n == 9 && b & 0xfe != 0 {
                return Err(Error::VarInt);
            }
            out |= u64::from(b & 0x7f) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(Error::VarInt)
    }

    fn count(&mut self, max: usize, label: &'static str) -> Result<usize> {
        let n = self.varint()?;
        if n < 0 || n as usize > max {
            return Err(Error::Limit(label));
        }
        Ok(n as usize)
    }

    fn remaining_bytes(&mut self, max: usize, label: &'static str) -> Result<Vec<u8>> {
        let rem = self.bytes.len().saturating_sub(self.pos);
        if rem > max {
            return Err(Error::Limit(label));
        }
        let out = self.bytes[self.pos..].to_vec();
        self.pos = self.bytes.len();
        Ok(out)
    }

    fn finish(self) -> Result<()> {
        if self.pos != self.bytes.len() {
            Err(Error::Trailing)
        } else {
            Ok(())
        }
    }
}

/// Bounded binary writer for Minecraft 1.21.1 (protocol 767) block/chunk wire payloads.
struct WireWriter {
    buf: Vec<u8>,
    max_bytes: usize,
    label: &'static str,
}

impl WireWriter {
    fn new(max_bytes: usize, label: &'static str) -> Self {
        Self {
            buf: Vec::new(),
            max_bytes,
            label,
        }
    }

    fn reserve_checked(&self, additional: usize) -> Result<()> {
        self.buf
            .len()
            .checked_add(additional)
            .filter(|n| *n <= self.max_bytes)
            .map(|_| ())
            .ok_or(Error::Limit(self.label))
    }

    fn u8(&mut self, b: u8) -> Result<()> {
        self.reserve_checked(1)?;
        self.buf.push(b);
        Ok(())
    }

    fn bool(&mut self, v: bool) -> Result<()> {
        self.u8(u8::from(v))
    }

    fn i16_be(&mut self, v: i16) -> Result<()> {
        self.bytes(&v.to_be_bytes())
    }

    fn f32_be(&mut self, v: f32) -> Result<()> {
        self.bytes(&v.to_be_bytes())
    }

    fn i64_be(&mut self, v: i64) -> Result<()> {
        self.bytes(&v.to_be_bytes())
    }

    fn u64_be(&mut self, v: u64) -> Result<()> {
        self.bytes(&v.to_be_bytes())
    }

    fn bytes(&mut self, slice: &[u8]) -> Result<()> {
        self.reserve_checked(slice.len())?;
        self.buf.extend_from_slice(slice);
        Ok(())
    }

    fn varint(&mut self, n: i32) -> Result<()> {
        let mut n = n as u32;
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            self.u8(if n == 0 { b } else { b | 0x80 })?;
            if n == 0 {
                return Ok(());
            }
        }
    }

    fn varlong(&mut self, mut n: u64) -> Result<()> {
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            self.u8(if n == 0 { b } else { b | 0x80 })?;
            if n == 0 {
                return Ok(());
            }
        }
    }

    fn count(&mut self, n: usize, max: usize, label: &'static str) -> Result<()> {
        if n > max || n > i32::MAX as usize {
            return Err(Error::Limit(label));
        }
        self.varint(n as i32)
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// One ordered block-state property (e.g. `facing=[north, south, east, west]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockProperty {
    name: String,
    values: Vec<String>,
}

impl BlockProperty {
    /// Construct a validated block-state property with non-empty distinct values.
    pub fn new(
        name: impl Into<String>,
        values: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self> {
        let name = name.into();
        validate_property_token(&name, MAX_PROPERTY_NAME_LEN, "block property name")?;
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for v in values {
            let v = v.into();
            validate_property_token(&v, MAX_PROPERTY_VALUE_LEN, "block property value")?;
            if out.len() >= MAX_VALUES_PER_PROPERTY {
                return Err(Error::Limit("block property values"));
            }
            if !seen.insert(v.clone()) {
                return Err(Error::Duplicate(format!("{name}={v}")));
            }
            out.push(v);
        }
        if out.is_empty() {
            return Err(Error::Invalid(
                "block property must have at least one value",
            ));
        }
        Ok(Self { name, values: out })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn values(&self) -> &[String] {
        &self.values
    }

    pub fn value_index(&self, value: &str) -> Option<usize> {
        self.values.iter().position(|v| v == value)
    }
}

/// Host-attested semantic definition of a single block and its block-state schema.
///
/// States are ordered in standard Minecraft Cartesian order where the last
/// property varies fastest (`offset = (((idx_0 * len_1) + idx_1) * len_2) + ...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDefinition {
    id: Id,
    local_block_id: u32,
    local_state_base: u32,
    properties: Vec<BlockProperty>,
    state_count: u32,
    is_air: bool,
    block_entity_type: Option<Id>,
}

impl BlockDefinition {
    /// Construct a validated block definition with optional properties and block entity type.
    pub fn new(
        id: &str,
        local_block_id: u32,
        local_state_base: u32,
        properties: Vec<BlockProperty>,
        is_air: bool,
        block_entity_type: Option<&str>,
    ) -> Result<Self> {
        let id = Id::parse(id)?;
        if properties.len() > MAX_PROPERTIES_PER_BLOCK {
            return Err(Error::Limit("block properties"));
        }
        let mut seen_names = BTreeSet::new();
        let mut state_count: u32 = 1;
        for prop in &properties {
            if !seen_names.insert(prop.name().to_owned()) {
                return Err(Error::Duplicate(format!("{id} property {}", prop.name())));
            }
            let len = u32::try_from(prop.values().len())
                .map_err(|_| Error::Limit("block state count"))?;
            state_count = state_count
                .checked_mul(len)
                .filter(|&n| n <= MAX_STATES_PER_BLOCK)
                .ok_or(Error::Limit("block states per block"))?;
        }
        // Ensure `[local_state_base, local_state_base + state_count)` fits within the
        // 24-bit direct-palette ceiling (`< 1 << BLOCK_DIRECT_MAX_BITS`, also `<= i32::MAX`)
        // so stage-time validation is fail-closed and never defers overflow to runtime.
        local_state_base
            .checked_add(state_count)
            .filter(|&end| end <= (1u32 << BLOCK_DIRECT_MAX_BITS))
            .ok_or(Error::Limit(
                "local block state id exceeds 24-bit direct palette ceiling",
            ))?;
        let block_entity_type = match block_entity_type {
            Some(s) => Some(Id::parse(s)?),
            None => None,
        };
        Ok(Self {
            id,
            local_block_id,
            local_state_base,
            properties,
            state_count,
            is_air,
            block_entity_type,
        })
    }

    /// Convenience constructor for a stateless (1-state) block without a block entity.
    pub fn simple(
        id: &str,
        local_block_id: u32,
        local_state_base: u32,
        is_air: bool,
    ) -> Result<Self> {
        Self::new(
            id,
            local_block_id,
            local_state_base,
            Vec::new(),
            is_air,
            None,
        )
    }

    pub fn id(&self) -> &Id {
        &self.id
    }

    pub fn local_block_id(&self) -> u32 {
        self.local_block_id
    }

    pub fn local_state_base(&self) -> u32 {
        self.local_state_base
    }

    pub fn state_count(&self) -> u32 {
        self.state_count
    }

    /// Inclusive start and exclusive end of this block's local state ID range.
    pub fn local_state_range(&self) -> (u32, u32) {
        (
            self.local_state_base,
            self.local_state_base + self.state_count,
        )
    }

    pub fn properties(&self) -> &[BlockProperty] {
        &self.properties
    }

    pub fn is_air(&self) -> bool {
        self.is_air
    }

    pub fn block_entity_type(&self) -> Option<&Id> {
        self.block_entity_type.as_ref()
    }

    /// Encode a complete set of `(property_name, value)` pairs into a Cartesian
    /// state offset in `0..self.state_count()`. Fails closed on missing, extra,
    /// duplicate, or invalid property values.
    pub fn encode_state_offset(&self, prop_values: &[(&str, &str)]) -> Result<u32> {
        encode_cartesian_offset(&self.properties, prop_values)
    }

    /// Decode a Cartesian state offset in `0..self.state_count()` into ordered
    /// `(property_name, value)` pairs.
    pub fn decode_state_offset(&self, offset: u32) -> Result<Vec<(&str, &str)>> {
        decode_cartesian_offset(&self.properties, self.state_count, offset)
    }

    /// Deterministic non-zero 64-bit semantic fingerprint binding block ID,
    /// air semantics, block entity association, and exact property schema.
    pub fn semantic_fingerprint(&self) -> u64 {
        const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h = fnv1a_update(OFFSET_BASIS, b"horizon-neoforge-compat:block:v1");
        h = fnv1a_update_len_prefixed(h, self.id.as_str().as_bytes());
        h = fnv1a_update(h, &[u8::from(self.is_air)]);
        match &self.block_entity_type {
            Some(be) => {
                h = fnv1a_update(h, &[1]);
                h = fnv1a_update_len_prefixed(h, be.as_str().as_bytes());
            }
            None => {
                h = fnv1a_update(h, &[0]);
            }
        }
        h = fnv1a_update(h, &(self.properties.len() as u64).to_le_bytes());
        for prop in &self.properties {
            h = fnv1a_update_len_prefixed(h, prop.name().as_bytes());
            h = fnv1a_update(h, &(prop.values().len() as u64).to_le_bytes());
            for val in prop.values() {
                h = fnv1a_update_len_prefixed(h, val.as_bytes());
            }
        }
        if h == 0 {
            1
        } else {
            h
        }
    }

    /// Build a matching Step 19 [`ContentEntrySpec`] attested for both directions.
    pub fn to_content_entry_spec(&self, audit_tag: &str) -> Result<ContentEntrySpec> {
        ContentEntrySpec::both_ways(
            self.id.as_str(),
            self.local_block_id,
            self.semantic_fingerprint(),
            audit_tag,
        )
    }
}

fn encode_cartesian_offset(
    properties: &[BlockProperty],
    prop_values: &[(&str, &str)],
) -> Result<u32> {
    if prop_values.len() != properties.len() {
        return Err(Error::Invalid("block state property count mismatch"));
    }
    let mut provided = BTreeMap::new();
    for &(k, v) in prop_values {
        if provided.insert(k, v).is_some() {
            return Err(Error::Duplicate(k.to_owned()));
        }
    }
    let mut offset: u32 = 0;
    for prop in properties {
        let val = provided
            .get(prop.name())
            .ok_or_else(|| Error::Missing(format!("block property {}", prop.name())))?;
        let idx = prop
            .value_index(val)
            .ok_or(Error::Invalid("unknown block property value"))?;
        let radix = prop.values().len() as u32;
        offset = offset
            .checked_mul(radix)
            .and_then(|n| n.checked_add(idx as u32))
            .ok_or(Error::Limit("block state offset overflow"))?;
    }
    Ok(offset)
}

fn decode_cartesian_offset(
    properties: &[BlockProperty],
    state_count: u32,
    mut offset: u32,
) -> Result<Vec<(&str, &str)>> {
    if offset >= state_count {
        return Err(Error::Invalid("block state offset out of range"));
    }
    let mut out = vec![("", ""); properties.len()];
    for i in (0..properties.len()).rev() {
        let prop = &properties[i];
        let radix = prop.values().len() as u32;
        let idx = (offset % radix) as usize;
        offset /= radix;
        out[i] = (prop.name(), prop.values()[idx].as_str());
    }
    Ok(out)
}

/// Host-attested catalog of supported [`BlockDefinition`]s.
///
/// Enforces unique block IDs, unique `local_block_id`s, non-overlapping local
/// block-state ID ranges, and the total state-table budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCatalog {
    blocks: Vec<BlockDefinition>,
    by_id: BTreeMap<Id, usize>,
    by_local_block: BTreeMap<u32, usize>,
    /// Keyed by `local_state_base`; ranges are verified strictly disjoint.
    by_local_state_base: BTreeMap<u32, usize>,
    total_states: usize,
}

impl BlockCatalog {
    /// Build a validated host block catalog. Rejects empty catalogs, duplicates,
    /// overlapping local state ranges, or total state counts over [`MAX_TOTAL_BLOCK_STATES`].
    pub fn new(blocks: Vec<BlockDefinition>) -> Result<Self> {
        if blocks.is_empty() {
            return Err(Error::Invalid("block catalog cannot be empty"));
        }
        let mut by_id = BTreeMap::new();
        let mut by_local_block = BTreeMap::new();
        let mut by_local_state_base = BTreeMap::new();
        let mut total_states: usize = 0;

        for (idx, def) in blocks.iter().enumerate() {
            if by_id.insert(def.id().clone(), idx).is_some() {
                return Err(Error::Duplicate(def.id().to_string()));
            }
            if by_local_block.insert(def.local_block_id(), idx).is_some() {
                return Err(Error::Duplicate(format!(
                    "local block id {}",
                    def.local_block_id()
                )));
            }
            if by_local_state_base
                .insert(def.local_state_base(), idx)
                .is_some()
            {
                return Err(Error::Duplicate(format!(
                    "local state base {}",
                    def.local_state_base()
                )));
            }
            total_states = total_states
                .checked_add(def.state_count() as usize)
                .filter(|&n| n <= MAX_TOTAL_BLOCK_STATES)
                .ok_or(Error::Limit("total catalog block states"))?;
        }

        // Verify local state ID ranges are strictly disjoint in ascending base order.
        let mut prev_end: Option<u32> = None;
        for (&base, &idx) in &by_local_state_base {
            let def = &blocks[idx];
            if let Some(end) = prev_end {
                if base < end {
                    return Err(Error::Invalid("overlapping local block state ID ranges"));
                }
            }
            prev_end = Some(base + def.state_count());
        }

        Ok(Self {
            blocks,
            by_id,
            by_local_block,
            by_local_state_base,
            total_states,
        })
    }

    pub fn blocks(&self) -> &[BlockDefinition] {
        &self.blocks
    }

    pub fn total_states(&self) -> usize {
        self.total_states
    }

    pub fn get_by_id(&self, id: &Id) -> Option<&BlockDefinition> {
        self.by_id.get(id).map(|&idx| &self.blocks[idx])
    }

    pub fn get_by_local_block_id(&self, local_block_id: u32) -> Option<&BlockDefinition> {
        self.by_local_block
            .get(&local_block_id)
            .map(|&idx| &self.blocks[idx])
    }

    /// Look up the block definition and state offset containing `local_state_id`.
    pub fn lookup_local_state(&self, local_state_id: u32) -> Option<(&BlockDefinition, u32)> {
        let (&base, &idx) = self
            .by_local_state_base
            .range(..=local_state_id)
            .next_back()?;
        let def = &self.blocks[idx];
        let offset = local_state_id - base;
        if offset < def.state_count() {
            Some((def, offset))
        } else {
            None
        }
    }
}

/// Explicit server-side state layout for a single block, allowing non-contiguous
/// server state bases and/or permuted property & value orderings relative to the
/// host's local [`BlockDefinition`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerBlockStateLayout {
    pub server_state_base: i32,
    /// Optional server-side property ordering. When `Some`, must contain the
    /// exact same set of property names and value sets as the host's
    /// [`BlockDefinition`]; otherwise compilation fails closed.
    pub server_properties: Option<Vec<BlockProperty>>,
}

impl ServerBlockStateLayout {
    pub fn contiguous_same_order(server_state_base: i32) -> Result<Self> {
        if server_state_base < 0 {
            return Err(Error::Invalid("server_state_base must be non-negative"));
        }
        Ok(Self {
            server_state_base,
            server_properties: None,
        })
    }

    pub fn with_server_properties(
        server_state_base: i32,
        server_properties: Vec<BlockProperty>,
    ) -> Result<Self> {
        if server_state_base < 0 {
            return Err(Error::Invalid("server_state_base must be non-negative"));
        }
        Ok(Self {
            server_state_base,
            server_properties: Some(server_properties),
        })
    }
}

/// How server global block-state IDs are laid out relative to the synchronized
/// `minecraft:block` registry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServerStateLayout {
    /// Standard MC 1.21.1 / NeoForge 21.1.248 rule: blocks are ordered by
    /// ascending synchronized `server_block_id` and assigned contiguous state
    /// ID ranges starting at `0`, using the canonical property Cartesian order.
    #[default]
    ContiguousByServerBlockId,
    /// Explicit per-block server state bases and optional server-side property
    /// permutations (every published block must appear in this map).
    Explicit(BTreeMap<Id, ServerBlockStateLayout>),
}

/// Verified bidirectional translation record for a single block (used by
/// `BlockEventPacket` and block-level lookups).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedBlock {
    pub block_id: Id,
    pub server_block_id: i32,
    pub local_block_id: u32,
    pub state_count: u32,
    pub is_air: bool,
    pub semantic_fingerprint: u64,
}

/// Verified bidirectional translation record for a single block state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedBlockState {
    pub block_id: Id,
    pub server_block_id: i32,
    pub local_block_id: u32,
    pub server_state_id: i32,
    pub local_state_id: u32,
    pub is_air: bool,
    pub semantic_fingerprint: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CompiledBlockEntry {
    def: BlockDefinition,
    server_block_id: i32,
    server_state_base: i32,
    /// When `Some`, maps `server_offset -> local_offset`.
    server_to_local_offset: Option<Vec<u32>>,
    /// When `Some`, maps `local_offset -> server_offset`.
    local_to_server_offset: Option<Vec<u32>>,
}

impl CompiledBlockEntry {
    fn map_server_offset(&self, server_offset: u32) -> Result<u32> {
        if server_offset >= self.def.state_count() {
            return Err(Error::Invalid("server block state offset out of range"));
        }
        match &self.server_to_local_offset {
            Some(perm) => Ok(perm[server_offset as usize]),
            None => Ok(server_offset),
        }
    }

    fn map_local_offset(&self, local_offset: u32) -> Result<u32> {
        if local_offset >= self.def.state_count() {
            return Err(Error::Invalid("local block state offset out of range"));
        }
        match &self.local_to_server_offset {
            Some(perm) => Ok(perm[local_offset as usize]),
            None => Ok(local_offset),
        }
    }
}

fn build_property_permutation(
    local_def: &BlockDefinition,
    server_props: &[BlockProperty],
) -> Result<(Vec<u32>, Vec<u32>)> {
    if server_props.len() != local_def.properties().len() {
        return Err(Error::Invalid("server block property count mismatch"));
    }
    let mut server_seen = BTreeSet::new();
    let mut server_state_count: u32 = 1;
    for sp in server_props {
        if !server_seen.insert(sp.name()) {
            return Err(Error::Duplicate(sp.name().to_owned()));
        }
        let local_prop = local_def
            .properties()
            .iter()
            .find(|lp| lp.name() == sp.name())
            .ok_or_else(|| {
                Error::Missing(format!("unknown server block property {}", sp.name()))
            })?;
        if local_prop.values().len() != sp.values().len() {
            return Err(Error::Invalid("server block property value count mismatch"));
        }
        for v in sp.values() {
            if local_prop.value_index(v).is_none() {
                return Err(Error::Invalid("server block property value mismatch"));
            }
        }
        server_state_count = server_state_count
            .checked_mul(sp.values().len() as u32)
            .ok_or(Error::Limit("server block state count"))?;
    }
    if server_state_count != local_def.state_count() {
        return Err(Error::Invalid("server block state count mismatch"));
    }

    let count = server_state_count as usize;
    let mut server_to_local = vec![0u32; count];
    let mut local_to_server = vec![u32::MAX; count];
    for server_offset in 0..server_state_count {
        let pairs = decode_cartesian_offset(server_props, server_state_count, server_offset)?;
        let local_offset = local_def.encode_state_offset(&pairs)?;
        server_to_local[server_offset as usize] = local_offset;
        if local_to_server[local_offset as usize] != u32::MAX {
            return Err(Error::State("block property permutation is not bijective"));
        }
        local_to_server[local_offset as usize] = server_offset;
    }
    if local_to_server.contains(&u32::MAX) {
        return Err(Error::State("block property permutation incomplete"));
    }
    Ok((server_to_local, local_to_server))
}

/// Compiled, immutable, epoch- and lifetime-bound bidirectional block and
/// block-state translation table.
///
/// Built from a Step 19 [`PublishedRegistryTable`] for [`ContentDomain::Block`]
/// plus a host-attested [`BlockCatalog`]. Every unknown server or local ID
/// fails closed.
#[derive(Debug, Clone)]
pub struct BlockStateTable {
    publication_id: u64,
    finalized: Arc<AtomicBool>,
    epoch: u64,
    lifetime: ContentLifetime,
    entries: Vec<CompiledBlockEntry>,
    by_server_block: BTreeMap<i32, usize>,
    by_local_block: BTreeMap<u32, usize>,
    by_server_state_base: BTreeMap<i32, usize>,
    by_local_state_base: BTreeMap<u32, usize>,
    max_server_state_id: i32,
    max_local_state_id: u32,
    total_states: usize,
}

impl PartialEq for BlockStateTable {
    fn eq(&self, other: &Self) -> bool {
        self.publication_id == other.publication_id
            && self.epoch == other.epoch
            && self.lifetime == other.lifetime
            && self.entries == other.entries
            && self.by_server_block == other.by_server_block
            && self.by_local_block == other.by_local_block
            && self.by_server_state_base == other.by_server_state_base
            && self.by_local_state_base == other.by_local_state_base
            && self.max_server_state_id == other.max_server_state_id
            && self.max_local_state_id == other.max_local_state_id
            && self.total_states == other.total_states
    }
}

impl Eq for BlockStateTable {}

impl BlockStateTable {
    /// Compile and validate a bidirectional block/state table from a published
    /// `minecraft:block` registry table and host [`BlockCatalog`].
    pub fn from_published(
        published: &PublishedRegistryTable,
        catalog: &BlockCatalog,
        server_layout: &ServerStateLayout,
    ) -> Result<Self> {
        if published.domain() != &ContentDomain::Block {
            return Err(Error::Invalid(
                "BlockStateTable requires ContentDomain::Block",
            ));
        }
        if published.is_empty() {
            return Err(Error::Invalid("published block registry table is empty"));
        }

        // Match catalog definitions against the published registry table.
        let mut matched: BTreeMap<i32, &BlockDefinition> = BTreeMap::new();
        for def in catalog.blocks() {
            match published.translate_outbound(def.local_block_id()) {
                Ok(tr) => {
                    if &tr.id != def.id() {
                        return Err(Error::Invalid(
                            "published block ID does not match catalog local_block_id",
                        ));
                    }
                    if tr.semantic_fingerprint != def.semantic_fingerprint() {
                        return Err(Error::Invalid(
                            "published block semantic_fingerprint does not match host BlockCatalog",
                        ));
                    }
                    let back = published.translate_inbound(tr.server_id)?;
                    if back.local_id != def.local_block_id() || back.id != tr.id {
                        return Err(Error::State(
                            "published block table failed round-trip invariant",
                        ));
                    }
                    if matched.insert(tr.server_id, def).is_some() {
                        return Err(Error::Duplicate(format!(
                            "duplicate server block id {}",
                            tr.server_id
                        )));
                    }
                }
                Err(Error::Missing(_)) => {
                    // Host supports additional blocks not sent by this server.
                }
                Err(e) => return Err(e),
            }
        }

        // Fail closed if the server synchronized any block missing from the host catalog.
        if matched.len() != published.len() {
            return Err(Error::Missing(
                "published block registry contains block absent from host BlockCatalog".into(),
            ));
        }

        let mut entries = Vec::with_capacity(matched.len());
        let mut by_server_block = BTreeMap::new();
        let mut by_local_block = BTreeMap::new();
        let mut by_server_state_base = BTreeMap::new();
        let mut by_local_state_base = BTreeMap::new();
        let mut total_states: usize = 0;
        let mut next_contiguous_server_state: i32 = 0;
        let mut max_server_state_id: i32 = 0;
        let mut max_local_state_id: u32 = 0;

        for (server_block_id, def) in matched {
            let (server_state_base, server_to_local_offset, local_to_server_offset) =
                match server_layout {
                    ServerStateLayout::ContiguousByServerBlockId => {
                        let base = next_contiguous_server_state;
                        let count = i32::try_from(def.state_count())
                            .map_err(|_| Error::Limit("server block state count"))?;
                        next_contiguous_server_state = base
                            .checked_add(count)
                            .filter(|&end| end <= (1i32 << BLOCK_DIRECT_MAX_BITS))
                            .ok_or(Error::Limit(
                                "server block state id exceeds 24-bit direct palette ceiling",
                            ))?;
                        (base, None, None)
                    }
                    ServerStateLayout::Explicit(map) => {
                        let layout = map.get(def.id()).ok_or_else(|| {
                            Error::Missing(format!(
                                "explicit server state layout missing block {}",
                                def.id()
                            ))
                        })?;
                        if layout.server_state_base < 0 {
                            return Err(Error::Invalid("negative server_state_base"));
                        }
                        let count = i32::try_from(def.state_count())
                            .map_err(|_| Error::Limit("server block state count"))?;
                        layout
                            .server_state_base
                            .checked_add(count)
                            .filter(|&end| end <= (1i32 << BLOCK_DIRECT_MAX_BITS))
                            .ok_or(Error::Limit(
                                "server block state id exceeds 24-bit direct palette ceiling",
                            ))?;
                        let perms = match &layout.server_properties {
                            Some(sp) => {
                                let (s2l, l2s) = build_property_permutation(def, sp)?;
                                (Some(s2l), Some(l2s))
                            }
                            None => (None, None),
                        };
                        (layout.server_state_base, perms.0, perms.1)
                    }
                };

            total_states = total_states
                .checked_add(def.state_count() as usize)
                .filter(|&n| n <= MAX_TOTAL_BLOCK_STATES)
                .ok_or(Error::Limit("total compiled block states"))?;

            let server_end_inclusive = server_state_base + (def.state_count() as i32) - 1;
            let local_end_inclusive = def.local_state_base() + def.state_count() - 1;
            if server_end_inclusive > max_server_state_id {
                max_server_state_id = server_end_inclusive;
            }
            if local_end_inclusive > max_local_state_id {
                max_local_state_id = local_end_inclusive;
            }

            let idx = entries.len();
            if by_server_block.insert(server_block_id, idx).is_some() {
                return Err(Error::Duplicate(format!(
                    "server block id {server_block_id}"
                )));
            }
            if by_local_block.insert(def.local_block_id(), idx).is_some() {
                return Err(Error::Duplicate(format!(
                    "local block id {}",
                    def.local_block_id()
                )));
            }
            if by_server_state_base
                .insert(server_state_base, idx)
                .is_some()
            {
                return Err(Error::Duplicate(format!(
                    "server state base {server_state_base}"
                )));
            }
            if by_local_state_base
                .insert(def.local_state_base(), idx)
                .is_some()
            {
                return Err(Error::Duplicate(format!(
                    "local state base {}",
                    def.local_state_base()
                )));
            }

            entries.push(CompiledBlockEntry {
                def: def.clone(),
                server_block_id,
                server_state_base,
                server_to_local_offset,
                local_to_server_offset,
            });
        }

        // Verify server state ranges are strictly disjoint.
        let mut prev_server_end: Option<i32> = None;
        for (&base, &idx) in &by_server_state_base {
            let entry = &entries[idx];
            if let Some(end) = prev_server_end {
                if base < end {
                    return Err(Error::Invalid("overlapping server block state ID ranges"));
                }
            }
            prev_server_end = Some(base + (entry.def.state_count() as i32));
        }

        Ok(Self {
            publication_id: published.publication_id(),
            finalized: published.finalization_flag(),
            epoch: published.epoch(),
            lifetime: published.lifetime().clone(),
            entries,
            by_server_block,
            by_local_block,
            by_server_state_base,
            by_local_state_base,
            max_server_state_id,
            max_local_state_id,
            total_states,
        })
    }

    pub(crate) fn publication_id(&self) -> u64 {
        self.publication_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub(crate) fn is_finalized(&self) -> bool {
        self.finalized.load(Ordering::Acquire)
    }

    pub fn is_valid_for(&self, epoch: u64, lifetime: &ContentLifetime) -> bool {
        self.is_finalized() && self.epoch == epoch && &self.lifetime == lifetime
    }

    pub fn block_count(&self) -> usize {
        self.entries.len()
    }

    pub fn total_states(&self) -> usize {
        self.total_states
    }

    /// Exact direct-palette bit width for server global block-state IDs
    /// (`>= BLOCK_INDIRECT_MAX_BITS + 1 = 9`, guaranteed `<= BLOCK_DIRECT_MAX_BITS = 24`
    /// because `from_published` enforces `< (1 << BLOCK_DIRECT_MAX_BITS)`).
    pub fn server_direct_bits(&self) -> u8 {
        let needed = ceil_log2_u32((self.max_server_state_id as u32).saturating_add(1));
        needed.max(BLOCK_INDIRECT_MAX_BITS + 1)
    }

    /// Exact direct-palette bit width for local global block-state IDs
    /// (`>= BLOCK_INDIRECT_MAX_BITS + 1 = 9`, guaranteed `<= BLOCK_DIRECT_MAX_BITS = 24`
    /// because `BlockDefinition::new` enforces `< (1 << BLOCK_DIRECT_MAX_BITS)`).
    pub fn local_direct_bits(&self) -> u8 {
        let needed = ceil_log2_u32(self.max_local_state_id.saturating_add(1));
        needed.max(BLOCK_INDIRECT_MAX_BITS + 1)
    }

    /// Translate an inbound (server -> local) block ID. Fails closed on unknown IDs.
    pub fn translate_block_inbound(&self, server_block_id: i32) -> Result<TranslatedBlock> {
        let &idx = self
            .by_server_block
            .get(&server_block_id)
            .ok_or_else(|| Error::Missing(format!("server block id {server_block_id}")))?;
        let e = &self.entries[idx];
        Ok(TranslatedBlock {
            block_id: e.def.id().clone(),
            server_block_id: e.server_block_id,
            local_block_id: e.def.local_block_id(),
            state_count: e.def.state_count(),
            is_air: e.def.is_air(),
            semantic_fingerprint: e.def.semantic_fingerprint(),
        })
    }

    /// Translate an outbound (local -> server) block ID. Fails closed on unknown IDs.
    pub fn translate_block_outbound(&self, local_block_id: u32) -> Result<TranslatedBlock> {
        let &idx = self
            .by_local_block
            .get(&local_block_id)
            .ok_or_else(|| Error::Missing(format!("local block id {local_block_id}")))?;
        let e = &self.entries[idx];
        Ok(TranslatedBlock {
            block_id: e.def.id().clone(),
            server_block_id: e.server_block_id,
            local_block_id: e.def.local_block_id(),
            state_count: e.def.state_count(),
            is_air: e.def.is_air(),
            semantic_fingerprint: e.def.semantic_fingerprint(),
        })
    }

    /// Translate an inbound (server -> local) global block-state ID. Fails closed
    /// on negative or unknown state IDs.
    pub fn translate_state_inbound(&self, server_state_id: i32) -> Result<TranslatedBlockState> {
        if server_state_id < 0 {
            return Err(Error::Invalid("negative server block state id"));
        }
        let (&base, &idx) = self
            .by_server_state_base
            .range(..=server_state_id)
            .next_back()
            .ok_or_else(|| Error::Missing(format!("server block state id {server_state_id}")))?;
        let e = &self.entries[idx];
        let server_offset = (server_state_id - base) as u32;
        if server_offset >= e.def.state_count() {
            return Err(Error::Missing(format!(
                "server block state id {server_state_id}"
            )));
        }
        let local_offset = e.map_server_offset(server_offset)?;
        let local_state_id = e.def.local_state_base() + local_offset;
        Ok(TranslatedBlockState {
            block_id: e.def.id().clone(),
            server_block_id: e.server_block_id,
            local_block_id: e.def.local_block_id(),
            server_state_id,
            local_state_id,
            is_air: e.def.is_air(),
            semantic_fingerprint: e.def.semantic_fingerprint(),
        })
    }

    /// Translate an outbound (local -> server) global block-state ID. Fails closed
    /// on unknown state IDs.
    pub fn translate_state_outbound(&self, local_state_id: u32) -> Result<TranslatedBlockState> {
        let (&base, &idx) = self
            .by_local_state_base
            .range(..=local_state_id)
            .next_back()
            .ok_or_else(|| Error::Missing(format!("local block state id {local_state_id}")))?;
        let e = &self.entries[idx];
        let local_offset = local_state_id - base;
        if local_offset >= e.def.state_count() {
            return Err(Error::Missing(format!(
                "local block state id {local_state_id}"
            )));
        }
        let server_offset = e.map_local_offset(local_offset)?;
        let server_state_id = e.server_state_base + (server_offset as i32);
        Ok(TranslatedBlockState {
            block_id: e.def.id().clone(),
            server_block_id: e.server_block_id,
            local_block_id: e.def.local_block_id(),
            server_state_id,
            local_state_id,
            is_air: e.def.is_air(),
            semantic_fingerprint: e.def.semantic_fingerprint(),
        })
    }

    /// Describe a server global block-state ID as `(block_id, [(prop, value), ...])`
    /// in canonical host property order.
    pub fn describe_server_state(
        &self,
        server_state_id: i32,
    ) -> Result<(Id, Vec<(String, String)>)> {
        let tr = self.translate_state_inbound(server_state_id)?;
        self.describe_local_state(tr.local_state_id)
    }

    /// Describe a local global block-state ID as `(block_id, [(prop, value), ...])`
    /// in canonical host property order.
    pub fn describe_local_state(&self, local_state_id: u32) -> Result<(Id, Vec<(String, String)>)> {
        let (&base, &idx) = self
            .by_local_state_base
            .range(..=local_state_id)
            .next_back()
            .ok_or_else(|| Error::Missing(format!("local block state id {local_state_id}")))?;
        let e = &self.entries[idx];
        let offset = local_state_id - base;
        if offset >= e.def.state_count() {
            return Err(Error::Missing(format!(
                "local block state id {local_state_id}"
            )));
        }
        let pairs = e
            .def
            .decode_state_offset(offset)?
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        Ok((e.def.id().clone(), pairs))
    }
}

/// Exact MC 1.21.1 packed 64-bit world block position (`BlockPos.asLong` / `BlockPos.of`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub fn new(x: i32, y: i32, z: i32) -> Result<Self> {
        let pos = Self { x, y, z };
        pos.validate()?;
        Ok(pos)
    }

    pub fn validate(self) -> Result<()> {
        if !(BLOCK_POS_XZ_MIN..=BLOCK_POS_XZ_MAX).contains(&self.x)
            || !(BLOCK_POS_XZ_MIN..=BLOCK_POS_XZ_MAX).contains(&self.z)
            || !(BLOCK_POS_Y_MIN..=BLOCK_POS_Y_MAX).contains(&self.y)
        {
            return Err(Error::Limit("block position out of packed 64-bit bounds"));
        }
        Ok(())
    }

    pub fn encode_packed(self) -> Result<i64> {
        self.validate()?;
        let x = (i64::from(self.x) & 0x03ff_ffff) << 38;
        let z = (i64::from(self.z) & 0x03ff_ffff) << 12;
        let y = i64::from(self.y) & 0x0fff;
        Ok(x | z | y)
    }

    pub fn decode_packed(packed: i64) -> Self {
        let x = (packed >> 38) as i32;
        let z = ((packed << 26) >> 38) as i32;
        let y = ((packed << 52) >> 52) as i32;
        Self { x, y, z }
    }
}

/// Exact MC 1.21.1 packed 64-bit chunk section position (`SectionPos.asLong` / `SectionPos.of`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SectionPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl SectionPos {
    pub fn new(x: i32, y: i32, z: i32) -> Result<Self> {
        let pos = Self { x, y, z };
        pos.validate()?;
        Ok(pos)
    }

    pub fn validate(self) -> Result<()> {
        if !(SECTION_POS_XZ_MIN..=SECTION_POS_XZ_MAX).contains(&self.x)
            || !(SECTION_POS_XZ_MIN..=SECTION_POS_XZ_MAX).contains(&self.z)
            || !(SECTION_POS_Y_MIN..=SECTION_POS_Y_MAX).contains(&self.y)
        {
            return Err(Error::Limit("section position out of packed 64-bit bounds"));
        }
        Ok(())
    }

    pub fn encode_packed(self) -> Result<i64> {
        self.validate()?;
        let x = (i64::from(self.x) & 0x003f_ffff) << 42;
        let z = (i64::from(self.z) & 0x003f_ffff) << 20;
        let y = i64::from(self.y) & 0x000f_ffff;
        Ok(x | z | y)
    }

    pub fn decode_packed(packed: i64) -> Self {
        let x = (packed >> 42) as i32;
        let z = ((packed << 22) >> 42) as i32;
        let y = ((packed << 44) >> 44) as i32;
        Self { x, y, z }
    }
}

/// Minecraft `Direction` enum wire ordinals (0..=5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BlockFace {
    Down = 0,
    Up = 1,
    North = 2,
    South = 3,
    West = 4,
    East = 5,
}

impl BlockFace {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Down),
            1 => Ok(Self::Up),
            2 => Ok(Self::North),
            3 => Ok(Self::South),
            4 => Ok(Self::West),
            5 => Ok(Self::East),
            _ => Err(Error::Invalid("invalid block face ordinal")),
        }
    }

    pub fn to_wire(self) -> u8 {
        self as u8
    }
}

/// Minecraft `InteractionHand` enum wire ordinals (0..=1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Hand {
    MainHand = 0,
    OffHand = 1,
}

impl Hand {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::MainHand),
            1 => Ok(Self::OffHand),
            _ => Err(Error::Invalid("invalid interaction hand ordinal")),
        }
    }

    pub fn to_wire(self) -> i32 {
        i32::from(self as u8)
    }
}

/// Minecraft `ServerboundPlayerActionPacket.Action` wire ordinals (0..=6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PlayerActionStatus {
    StartDestroyBlock = 0,
    AbortDestroyBlock = 1,
    StopDestroyBlock = 2,
    DropAllItems = 3,
    DropItem = 4,
    ReleaseUseItem = 5,
    SwapItemWithOffhand = 6,
}

impl PlayerActionStatus {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::StartDestroyBlock),
            1 => Ok(Self::AbortDestroyBlock),
            2 => Ok(Self::StopDestroyBlock),
            3 => Ok(Self::DropAllItems),
            4 => Ok(Self::DropItem),
            5 => Ok(Self::ReleaseUseItem),
            6 => Ok(Self::SwapItemWithOffhand),
            _ => Err(Error::Invalid("invalid player action status ordinal")),
        }
    }

    pub fn to_wire(self) -> i32 {
        i32::from(self as u8)
    }
}

/// Distinguishes `PalettedContainer.Strategy.SECTION_STATES` vs `SECTION_BIOMES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PalettedContainerKind {
    BlockStates,
    Biomes,
}

impl PalettedContainerKind {
    pub fn volume(self) -> usize {
        match self {
            Self::BlockStates => SECTION_VOLUME,
            Self::Biomes => BIOME_VOLUME,
        }
    }

    pub fn indirect_min_bits(self) -> u8 {
        match self {
            Self::BlockStates => BLOCK_INDIRECT_MIN_BITS,
            Self::Biomes => BIOME_INDIRECT_MIN_BITS,
        }
    }

    pub fn indirect_max_bits(self) -> u8 {
        match self {
            Self::BlockStates => BLOCK_INDIRECT_MAX_BITS,
            Self::Biomes => BIOME_INDIRECT_MAX_BITS,
        }
    }

    pub fn direct_max_bits(self) -> u8 {
        match self {
            Self::BlockStates => BLOCK_DIRECT_MAX_BITS,
            Self::Biomes => BIOME_DIRECT_MAX_BITS,
        }
    }
}

/// Wire palette representation inside a Minecraft 1.21.1 [`PalettedContainer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteMode {
    /// `bits_per_entry == 0`: every cell has `value`, data-longs length MUST be 0.
    SingleValued(i32),
    /// `1..=indirect_max_bits`: each packed cell indexes into `palette`.
    Indirect {
        bits_per_entry: u8,
        palette: Vec<i32>,
        data: Vec<u64>,
    },
    /// `indirect_max_bits + 1..=direct_max_bits`: each packed cell IS a direct global ID.
    Direct { bits_per_entry: u8, data: Vec<u64> },
}

fn expected_longs(volume: usize, bits_per_entry: u8) -> Result<usize> {
    if bits_per_entry == 0 || bits_per_entry > 31 {
        return Err(Error::Invalid("invalid paletted container bits_per_entry"));
    }
    let values_per_long = 64 / usize::from(bits_per_entry);
    Ok(volume.div_ceil(values_per_long))
}

fn pack_non_spanning(values: &[u32], bits_per_entry: u8) -> Result<Vec<u64>> {
    let expected = expected_longs(values.len(), bits_per_entry)?;
    let values_per_long = 64 / usize::from(bits_per_entry);
    let max_val = (1u64 << bits_per_entry) - 1;
    let mut longs = vec![0u64; expected];
    for (i, &val) in values.iter().enumerate() {
        if u64::from(val) > max_val {
            return Err(Error::Limit("packed value exceeds bits_per_entry"));
        }
        let long_idx = i / values_per_long;
        let bit_offset = (i % values_per_long) * usize::from(bits_per_entry);
        longs[long_idx] |= u64::from(val) << bit_offset;
    }
    Ok(longs)
}

fn unpack_non_spanning(data: &[u64], volume: usize, bits_per_entry: u8) -> Result<Vec<u32>> {
    let expected = expected_longs(volume, bits_per_entry)?;
    if data.len() != expected {
        return Err(Error::Invalid(
            "paletted container data-longs length mismatch",
        ));
    }
    let values_per_long = 64 / usize::from(bits_per_entry);
    let mask = (1u64 << bits_per_entry) - 1;
    let mut out = Vec::with_capacity(volume);
    for i in 0..volume {
        let long_idx = i / values_per_long;
        let bit_offset = (i % values_per_long) * usize::from(bits_per_entry);
        let raw = (data[long_idx] >> bit_offset) & mask;
        out.push(raw as u32);
    }
    Ok(out)
}

/// Exact Minecraft 1.21.1 `PalettedContainer` supporting `SingleValued`,
/// `Indirect`, and `Direct` modes for both block states and biomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PalettedContainer {
    kind: PalettedContainerKind,
    mode: PaletteMode,
}

impl PalettedContainer {
    /// Construct a `SingleValued` container filled with one non-negative ID.
    pub fn single(kind: PalettedContainerKind, value: i32) -> Result<Self> {
        if value < 0 {
            return Err(Error::Invalid("negative single-valued palette entry"));
        }
        Ok(Self {
            kind,
            mode: PaletteMode::SingleValued(value),
        })
    }

    /// Build a canonical MC 1.21.1 [`PalettedContainer`] from `kind.volume()` raw IDs.
    ///
    /// Automatically selects:
    /// - `SingleValued` if all entries are identical;
    /// - `Indirect` (clamped to `[kind.indirect_min_bits(), kind.indirect_max_bits()]`)
    ///   if distinct entries fit in `1 << kind.indirect_max_bits()`;
    /// - `Direct` with `direct_bits` otherwise.
    pub fn from_entries(
        kind: PalettedContainerKind,
        entries: &[i32],
        direct_bits: u8,
    ) -> Result<Self> {
        if entries.len() != kind.volume() {
            return Err(Error::Invalid("paletted container entry count mismatch"));
        }
        let mut palette: Vec<i32> = Vec::new();
        let mut index_of: BTreeMap<i32, u32> = BTreeMap::new();
        let max_indirect_entries = 1usize << kind.indirect_max_bits();
        let mut use_direct = false;

        for &val in entries {
            if val < 0 {
                return Err(Error::Invalid("negative entry in paletted container"));
            }
            if !use_direct && !index_of.contains_key(&val) {
                if palette.len() >= max_indirect_entries {
                    use_direct = true;
                } else {
                    let idx = palette.len() as u32;
                    palette.push(val);
                    index_of.insert(val, idx);
                }
            }
        }

        if !use_direct && palette.len() == 1 {
            return Ok(Self {
                kind,
                mode: PaletteMode::SingleValued(palette[0]),
            });
        }

        if !use_direct {
            let needed = ceil_log2_u32(palette.len() as u32);
            let bpe = needed.max(kind.indirect_min_bits());
            let indices: Vec<u32> = entries.iter().map(|v| index_of[v]).collect();
            let data = pack_non_spanning(&indices, bpe)?;
            return Ok(Self {
                kind,
                mode: PaletteMode::Indirect {
                    bits_per_entry: bpe,
                    palette,
                    data,
                },
            });
        }

        if direct_bits <= kind.indirect_max_bits() || direct_bits > kind.direct_max_bits() {
            return Err(Error::Invalid("invalid direct bits_per_entry"));
        }
        let raw_u32: Vec<u32> = entries.iter().map(|&v| v as u32).collect();
        let data = pack_non_spanning(&raw_u32, direct_bits)?;
        Ok(Self {
            kind,
            mode: PaletteMode::Direct {
                bits_per_entry: direct_bits,
                data,
            },
        })
    }

    pub fn kind(&self) -> PalettedContainerKind {
        self.kind
    }

    pub fn mode(&self) -> &PaletteMode {
        &self.mode
    }

    /// Decode a standalone [`PalettedContainer`] from wire bytes (rejecting trailing bytes).
    pub fn decode(bytes: &[u8], kind: PalettedContainerKind) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_CHUNK_BYTES, "paletted container")?;
        let container = Self::read_from(&mut r, kind)?;
        r.finish()?;
        Ok(container)
    }

    fn read_from(r: &mut WireReader<'_>, kind: PalettedContainerKind) -> Result<Self> {
        let bpe = r.u8()?;
        let volume = kind.volume();
        if bpe == 0 {
            let value = r.varint()?;
            if value < 0 {
                return Err(Error::Invalid("negative single-valued palette entry"));
            }
            let longs_len = r.count(0, "single-valued palette data length")?;
            if longs_len != 0 {
                return Err(Error::Invalid(
                    "single-valued palette must have 0 data longs",
                ));
            }
            return Ok(Self {
                kind,
                mode: PaletteMode::SingleValued(value),
            });
        }

        if bpe <= kind.indirect_max_bits() {
            if bpe < kind.indirect_min_bits() {
                return Err(Error::Invalid("indirect bits_per_entry below minimum"));
            }
            let max_palette = 1usize << bpe;
            let palette_len = r.count(max_palette, "indirect palette length")?;
            if palette_len == 0 {
                return Err(Error::Invalid("empty indirect palette"));
            }
            let mut palette = Vec::with_capacity(palette_len);
            for _ in 0..palette_len {
                let v = r.varint()?;
                if v < 0 {
                    return Err(Error::Invalid("negative indirect palette entry"));
                }
                palette.push(v);
            }
            let expected = expected_longs(volume, bpe)?;
            let longs_len = r.count(expected, "indirect palette data length")?;
            if longs_len != expected {
                return Err(Error::Invalid("indirect palette data length mismatch"));
            }
            let mut data = Vec::with_capacity(longs_len);
            for _ in 0..longs_len {
                data.push(r.u64_be()?);
            }
            // Validate every packed index is within `0..palette_len`.
            let indices = unpack_non_spanning(&data, volume, bpe)?;
            for idx in indices {
                if (idx as usize) >= palette_len {
                    return Err(Error::Invalid("palette index out of bounds"));
                }
            }
            return Ok(Self {
                kind,
                mode: PaletteMode::Indirect {
                    bits_per_entry: bpe,
                    palette,
                    data,
                },
            });
        }

        if bpe > kind.direct_max_bits() {
            return Err(Error::Limit(
                "direct palette bits_per_entry exceeds ceiling",
            ));
        }
        let expected = expected_longs(volume, bpe)?;
        let longs_len = r.count(expected, "direct palette data length")?;
        if longs_len != expected {
            return Err(Error::Invalid("direct palette data length mismatch"));
        }
        let mut data = Vec::with_capacity(longs_len);
        for _ in 0..longs_len {
            data.push(r.u64_be()?);
        }
        Ok(Self {
            kind,
            mode: PaletteMode::Direct {
                bits_per_entry: bpe,
                data,
            },
        })
    }

    /// Encode this [`PalettedContainer`] to MC 1.21.1 wire bytes.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = WireWriter::new(MAX_CHUNK_BYTES, "paletted container");
        self.write_to(&mut w)?;
        Ok(w.finish())
    }

    fn write_to(&self, w: &mut WireWriter) -> Result<()> {
        let volume = self.kind.volume();
        match &self.mode {
            PaletteMode::SingleValued(v) => {
                if *v < 0 {
                    return Err(Error::Invalid("negative single-valued palette entry"));
                }
                w.u8(0)?;
                w.varint(*v)?;
                w.varint(0)?;
                Ok(())
            }
            PaletteMode::Indirect {
                bits_per_entry,
                palette,
                data,
            } => {
                if *bits_per_entry < self.kind.indirect_min_bits()
                    || *bits_per_entry > self.kind.indirect_max_bits()
                {
                    return Err(Error::Invalid("invalid indirect bits_per_entry"));
                }
                let max_palette = 1usize << bits_per_entry;
                if palette.is_empty() || palette.len() > max_palette {
                    return Err(Error::Invalid("invalid indirect palette length"));
                }
                let expected = expected_longs(volume, *bits_per_entry)?;
                if data.len() != expected {
                    return Err(Error::Invalid("indirect palette data length mismatch"));
                }
                w.u8(*bits_per_entry)?;
                w.count(palette.len(), max_palette, "indirect palette length")?;
                for &v in palette {
                    if v < 0 {
                        return Err(Error::Invalid("negative indirect palette entry"));
                    }
                    w.varint(v)?;
                }
                w.count(data.len(), expected, "indirect palette data length")?;
                for &word in data {
                    w.u64_be(word)?;
                }
                Ok(())
            }
            PaletteMode::Direct {
                bits_per_entry,
                data,
            } => {
                if *bits_per_entry <= self.kind.indirect_max_bits()
                    || *bits_per_entry > self.kind.direct_max_bits()
                {
                    return Err(Error::Invalid("invalid direct bits_per_entry"));
                }
                let expected = expected_longs(volume, *bits_per_entry)?;
                if data.len() != expected {
                    return Err(Error::Invalid("direct palette data length mismatch"));
                }
                w.u8(*bits_per_entry)?;
                w.count(data.len(), expected, "direct palette data length")?;
                for &word in data {
                    w.u64_be(word)?;
                }
                Ok(())
            }
        }
    }

    /// Read a single cell value at `index` in `0..self.kind().volume()`.
    pub fn get(&self, index: usize) -> Result<i32> {
        let volume = self.kind.volume();
        if index >= volume {
            return Err(Error::Invalid(
                "paletted container cell index out of bounds",
            ));
        }
        match &self.mode {
            PaletteMode::SingleValued(v) => Ok(*v),
            PaletteMode::Indirect {
                bits_per_entry,
                palette,
                data,
            } => {
                let values_per_long = 64 / usize::from(*bits_per_entry);
                let long_idx = index / values_per_long;
                let bit_offset = (index % values_per_long) * usize::from(*bits_per_entry);
                let mask = (1u64 << bits_per_entry) - 1;
                let palette_idx = ((data[long_idx] >> bit_offset) & mask) as usize;
                palette
                    .get(palette_idx)
                    .copied()
                    .ok_or(Error::Invalid("palette index out of bounds"))
            }
            PaletteMode::Direct {
                bits_per_entry,
                data,
            } => {
                let values_per_long = 64 / usize::from(*bits_per_entry);
                let long_idx = index / values_per_long;
                let bit_offset = (index % values_per_long) * usize::from(*bits_per_entry);
                let mask = (1u64 << bits_per_entry) - 1;
                Ok(((data[long_idx] >> bit_offset) & mask) as i32)
            }
        }
    }

    /// Unpack all `self.kind().volume()` cell IDs into a flat vector.
    pub fn unpack_all(&self) -> Result<Vec<i32>> {
        let volume = self.kind.volume();
        match &self.mode {
            PaletteMode::SingleValued(v) => Ok(vec![*v; volume]),
            PaletteMode::Indirect {
                bits_per_entry,
                palette,
                data,
            } => {
                let indices = unpack_non_spanning(data, volume, *bits_per_entry)?;
                let mut out = Vec::with_capacity(volume);
                for idx in indices {
                    let val = *palette
                        .get(idx as usize)
                        .ok_or(Error::Invalid("palette index out of bounds"))?;
                    out.push(val);
                }
                Ok(out)
            }
            PaletteMode::Direct {
                bits_per_entry,
                data,
            } => {
                let raw = unpack_non_spanning(data, volume, *bits_per_entry)?;
                Ok(raw.into_iter().map(|v| v as i32).collect())
            }
        }
    }

    /// Atomically translate every ID in this container using `map_id`.
    ///
    /// - `SingleValued`: translates the single entry.
    /// - `Indirect`: validates all indices and translates every palette entry
    ///   while preserving the indirect layout.
    /// - `Direct`: unpacks all entries, translates every entry, and repacks
    ///   using `target_direct_bits` (so server/local bit-width differences are
    ///   handled seamlessly).
    ///
    /// If ANY entry fails to translate, returns that error with no partial result.
    pub fn translate<F>(&self, target_direct_bits: u8, mut map_id: F) -> Result<Self>
    where
        F: FnMut(i32) -> Result<i32>,
    {
        let volume = self.kind.volume();
        match &self.mode {
            PaletteMode::SingleValued(v) => {
                let mapped = map_id(*v)?;
                Self::single(self.kind, mapped)
            }
            PaletteMode::Indirect {
                bits_per_entry,
                palette,
                data,
            } => {
                if *bits_per_entry < self.kind.indirect_min_bits()
                    || *bits_per_entry > self.kind.indirect_max_bits()
                {
                    return Err(Error::Invalid("invalid indirect bits_per_entry"));
                }
                let indices = unpack_non_spanning(data, volume, *bits_per_entry)?;
                for idx in indices {
                    if (idx as usize) >= palette.len() {
                        return Err(Error::Invalid("palette index out of bounds"));
                    }
                }
                let mut mapped_palette = Vec::with_capacity(palette.len());
                for &v in palette {
                    let mv = map_id(v)?;
                    if mv < 0 {
                        return Err(Error::Invalid("negative translated palette entry"));
                    }
                    mapped_palette.push(mv);
                }
                Ok(Self {
                    kind: self.kind,
                    mode: PaletteMode::Indirect {
                        bits_per_entry: *bits_per_entry,
                        palette: mapped_palette,
                        data: data.clone(),
                    },
                })
            }
            PaletteMode::Direct {
                bits_per_entry,
                data,
            } => {
                if target_direct_bits <= self.kind.indirect_max_bits()
                    || target_direct_bits > self.kind.direct_max_bits()
                {
                    return Err(Error::Invalid("invalid target direct bits_per_entry"));
                }
                let raw = unpack_non_spanning(data, volume, *bits_per_entry)?;
                let mut mapped = Vec::with_capacity(volume);
                for v in raw {
                    let mv = map_id(v as i32)?;
                    if mv < 0 {
                        return Err(Error::Invalid("negative translated direct entry"));
                    }
                    mapped.push(mv as u32);
                }
                let repacked = pack_non_spanning(&mapped, target_direct_bits)?;
                Ok(Self {
                    kind: self.kind,
                    mode: PaletteMode::Direct {
                        bits_per_entry: target_direct_bits,
                        data: repacked,
                    },
                })
            }
        }
    }
}

/// Exact Minecraft 1.21.1 `LevelChunkSection` wire representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelChunkSection {
    pub non_empty_block_count: i16,
    pub block_states: PalettedContainer,
    pub biomes: PalettedContainer,
}

impl LevelChunkSection {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_CHUNK_BYTES, "chunk section")?;
        let section = Self::read_from(&mut r)?;
        r.finish()?;
        Ok(section)
    }

    fn read_from(r: &mut WireReader<'_>) -> Result<Self> {
        let non_empty_block_count = r.i16_be()?;
        if !(0..=SECTION_VOLUME as i16).contains(&non_empty_block_count) {
            return Err(Error::Invalid(
                "chunk section non_empty_block_count out of range",
            ));
        }
        let block_states = PalettedContainer::read_from(r, PalettedContainerKind::BlockStates)?;
        let biomes = PalettedContainer::read_from(r, PalettedContainerKind::Biomes)?;
        Ok(Self {
            non_empty_block_count,
            block_states,
            biomes,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = WireWriter::new(MAX_CHUNK_BYTES, "chunk section");
        self.write_to(&mut w)?;
        Ok(w.finish())
    }

    fn write_to(&self, w: &mut WireWriter) -> Result<()> {
        if !(0..=SECTION_VOLUME as i16).contains(&self.non_empty_block_count) {
            return Err(Error::Invalid(
                "chunk section non_empty_block_count out of range",
            ));
        }
        if self.block_states.kind() != PalettedContainerKind::BlockStates {
            return Err(Error::Invalid("chunk section block_states kind mismatch"));
        }
        if self.biomes.kind() != PalettedContainerKind::Biomes {
            return Err(Error::Invalid("chunk section biomes kind mismatch"));
        }
        w.i16_be(self.non_empty_block_count)?;
        self.block_states.write_to(w)?;
        self.biomes.write_to(w)?;
        Ok(())
    }

    /// Translate this chunk section inbound (server -> local).
    ///
    /// Translates all block states through `states` and recomputes
    /// `non_empty_block_count` from the translated states' `is_air` metadata in
    /// a single pass (failing closed if any state is unknown or unsupported).
    /// Biomes are translated or explicitly passed through according to `biomes`.
    pub fn translate_inbound(
        &self,
        states: &BlockStateTable,
        biomes: BiomeTranslation<'_>,
    ) -> Result<Self> {
        if self.block_states.kind() != PalettedContainerKind::BlockStates {
            return Err(Error::Invalid("chunk section block_states kind mismatch"));
        }
        if self.biomes.kind() != PalettedContainerKind::Biomes {
            return Err(Error::Invalid("chunk section biomes kind mismatch"));
        }
        if let BiomeTranslation::Table(bt) = biomes {
            validate_biome_table(bt, states.epoch(), states.lifetime())?;
        }
        let (mapped_states, non_empty) =
            translate_block_states_and_count(&self.block_states, states, true)?;
        let mapped_biomes = match biomes {
            BiomeTranslation::Table(bt) => translate_biome_container(&self.biomes, bt, true)?,
            BiomeTranslation::Passthrough => self.biomes.clone(),
        };
        Ok(Self {
            non_empty_block_count: non_empty,
            block_states: mapped_states,
            biomes: mapped_biomes,
        })
    }

    /// Translate this chunk section outbound (local -> server).
    ///
    /// Translates all block states through `states` and recomputes
    /// `non_empty_block_count` from the translated states' `is_air` metadata in
    /// a single pass (failing closed if any local state is unknown or
    /// unsupported). Biomes are translated or explicitly passed through
    /// according to `biomes`.
    pub fn translate_outbound(
        &self,
        states: &BlockStateTable,
        biomes: BiomeTranslation<'_>,
    ) -> Result<Self> {
        if self.block_states.kind() != PalettedContainerKind::BlockStates {
            return Err(Error::Invalid("chunk section block_states kind mismatch"));
        }
        if self.biomes.kind() != PalettedContainerKind::Biomes {
            return Err(Error::Invalid("chunk section biomes kind mismatch"));
        }
        if let BiomeTranslation::Table(bt) = biomes {
            validate_biome_table(bt, states.epoch(), states.lifetime())?;
        }
        let (mapped_states, non_empty) =
            translate_block_states_and_count(&self.block_states, states, false)?;
        let mapped_biomes = match biomes {
            BiomeTranslation::Table(bt) => translate_biome_container(&self.biomes, bt, false)?,
            BiomeTranslation::Passthrough => self.biomes.clone(),
        };
        Ok(Self {
            non_empty_block_count: non_empty,
            block_states: mapped_states,
            biomes: mapped_biomes,
        })
    }
}

/// Explicit biome translation policy for chunk sections and columns.
///
/// Forces callers to either pass a live `minecraft:worldgen/biome`
/// [`PublishedRegistryTable`] or explicitly opt into
/// [`BiomeTranslation::Passthrough`] instead of silently passing raw biome IDs
/// through when an `Option` is `None`.
#[derive(Debug, Clone, Copy)]
pub enum BiomeTranslation<'a> {
    /// Translate every biome entry through the live published
    /// `minecraft:worldgen/biome` table (validated for registry identity,
    /// epoch, and `ContentLifetime`).
    Table(&'a PublishedRegistryTable),
    /// Explicitly leave biome container entries untranslated.
    Passthrough,
}

fn validate_biome_table(
    biomes: &PublishedRegistryTable,
    expected_epoch: u64,
    expected_lifetime: &ContentLifetime,
) -> Result<()> {
    if biomes.registry().as_str() != "minecraft:worldgen/biome" {
        return Err(Error::Invalid(
            "biome table registry must be minecraft:worldgen/biome",
        ));
    }
    if !biomes.is_valid_for(expected_epoch, expected_lifetime) {
        return Err(Error::State("biome table epoch or lifetime mismatch"));
    }
    Ok(())
}

fn validate_block_entity_type_registry(types: &PublishedRegistryTable) -> Result<()> {
    if types.registry().as_str() != "minecraft:block_entity_type" {
        return Err(Error::Invalid(
            "block entity type table registry must be minecraft:block_entity_type",
        ));
    }
    Ok(())
}

fn validate_block_entity_type_table(
    types: &PublishedRegistryTable,
    expected_epoch: u64,
    expected_lifetime: &ContentLifetime,
) -> Result<()> {
    validate_block_entity_type_registry(types)?;
    if !types.is_valid_for(expected_epoch, expected_lifetime) {
        return Err(Error::State(
            "block entity type table epoch or lifetime mismatch",
        ));
    }
    Ok(())
}

/// Translate a block-state [`PalettedContainer`] and compute its
/// `non_empty_block_count` in a single pass without unpacking twice or
/// repeating `BTreeMap` lookups.
fn translate_block_states_and_count(
    container: &PalettedContainer,
    states: &BlockStateTable,
    inbound: bool,
) -> Result<(PalettedContainer, i16)> {
    let map_state = |raw: i32| -> Result<(i32, bool)> {
        if inbound {
            let tr = states.translate_state_inbound(raw)?;
            let mapped = i32::try_from(tr.local_state_id)
                .map_err(|_| Error::Limit("local block state id exceeds i32"))?;
            Ok((mapped, tr.is_air))
        } else {
            let lid = u32::try_from(raw).map_err(|_| Error::Invalid("negative local state id"))?;
            let tr = states.translate_state_outbound(lid)?;
            Ok((tr.server_state_id, tr.is_air))
        }
    };
    match container.mode() {
        PaletteMode::SingleValued(v) => {
            let (mapped, is_air) = map_state(*v)?;
            let non_empty = if is_air { 0 } else { SECTION_VOLUME as i16 };
            Ok((
                PalettedContainer::single(PalettedContainerKind::BlockStates, mapped)?,
                non_empty,
            ))
        }
        PaletteMode::Indirect {
            bits_per_entry,
            palette,
            data,
        } => {
            if *bits_per_entry < BLOCK_INDIRECT_MIN_BITS
                || *bits_per_entry > BLOCK_INDIRECT_MAX_BITS
            {
                return Err(Error::Invalid("invalid indirect bits_per_entry"));
            }
            let indices = unpack_non_spanning(data, SECTION_VOLUME, *bits_per_entry)?;
            let mut mapped_palette = Vec::with_capacity(palette.len());
            let mut non_empty_by_slot = Vec::with_capacity(palette.len());
            for &v in palette {
                let (mv, is_air) = map_state(v)?;
                if mv < 0 {
                    return Err(Error::Invalid("negative translated palette entry"));
                }
                mapped_palette.push(mv);
                non_empty_by_slot.push(!is_air);
            }
            let mut non_empty: i16 = 0;
            for idx in indices {
                let is_non_empty = *non_empty_by_slot
                    .get(idx as usize)
                    .ok_or(Error::Invalid("palette index out of bounds"))?;
                if is_non_empty {
                    non_empty += 1;
                }
            }
            Ok((
                PalettedContainer {
                    kind: PalettedContainerKind::BlockStates,
                    mode: PaletteMode::Indirect {
                        bits_per_entry: *bits_per_entry,
                        palette: mapped_palette,
                        data: data.clone(),
                    },
                },
                non_empty,
            ))
        }
        PaletteMode::Direct {
            bits_per_entry,
            data,
        } => {
            let target_direct_bits = if inbound {
                states.local_direct_bits()
            } else {
                states.server_direct_bits()
            };
            if target_direct_bits <= BLOCK_INDIRECT_MAX_BITS
                || target_direct_bits > BLOCK_DIRECT_MAX_BITS
            {
                return Err(Error::Invalid("invalid target direct bits_per_entry"));
            }
            let raw = unpack_non_spanning(data, SECTION_VOLUME, *bits_per_entry)?;
            let mut mapped = Vec::with_capacity(SECTION_VOLUME);
            let mut non_empty: i16 = 0;
            for v in raw {
                let (mv, is_air) = map_state(v as i32)?;
                if mv < 0 {
                    return Err(Error::Invalid("negative translated direct entry"));
                }
                mapped.push(mv as u32);
                if !is_air {
                    non_empty += 1;
                }
            }
            let repacked = pack_non_spanning(&mapped, target_direct_bits)?;
            Ok((
                PalettedContainer {
                    kind: PalettedContainerKind::BlockStates,
                    mode: PaletteMode::Direct {
                        bits_per_entry: target_direct_bits,
                        data: repacked,
                    },
                },
                non_empty,
            ))
        }
    }
}

/// Translate a biome [`PalettedContainer`] respecting MC 1.21.1 `SECTION_BIOMES`
/// direct bit-width rules:
/// - Outbound (`!inbound`): vanilla MC 1.21.1 ignores any wire `bpe > 3` and
///   always reads `Mth.ceillog2(biome_registry.size())` bits. When
///   `biomes.len() <= 8` (`by_len <= 3`), a `Direct` container is repacked into
///   `SingleValued` or `Indirect` (`1..=3` bits) so the wire layout is valid;
///   when `biomes.len() > 8`, any server biome ID requiring more than `by_len`
///   bits fails closed rather than emitting a mismatched direct bit width.
/// - Inbound (`inbound`): local direct bit width covers both `biomes.len()` and
///   shifted/sparse local biome IDs, clamped to `4..=16`.
fn translate_biome_container(
    container: &PalettedContainer,
    biomes: &PublishedRegistryTable,
    inbound: bool,
) -> Result<PalettedContainer> {
    if container.kind() != PalettedContainerKind::Biomes {
        return Err(Error::Invalid("chunk section biomes kind mismatch"));
    }
    let map_biome = |raw: i32| -> Result<i32> {
        if inbound {
            let tr = biomes.translate_inbound(raw)?;
            i32::try_from(tr.local_id).map_err(|_| Error::Limit("local biome id exceeds i32"))
        } else {
            let lid = u32::try_from(raw).map_err(|_| Error::Invalid("negative local biome id"))?;
            let tr = biomes.translate_outbound(lid)?;
            Ok(tr.server_id)
        }
    };
    match container.mode() {
        PaletteMode::SingleValued(_) | PaletteMode::Indirect { .. } => {
            container.translate(BIOME_INDIRECT_MAX_BITS + 1, map_biome)
        }
        PaletteMode::Direct {
            bits_per_entry,
            data,
        } => {
            let raw = unpack_non_spanning(data, BIOME_VOLUME, *bits_per_entry)?;
            let mut mapped_u32 = Vec::with_capacity(BIOME_VOLUME);
            let mut mapped_i32 = Vec::with_capacity(BIOME_VOLUME);
            let mut max_id: u32 = 0;
            for v in raw {
                let mv = map_biome(v as i32)?;
                if mv < 0 {
                    return Err(Error::Invalid("negative translated biome id"));
                }
                let mv_u32 = mv as u32;
                if mv_u32 > max_id {
                    max_id = mv_u32;
                }
                mapped_u32.push(mv_u32);
                mapped_i32.push(mv);
            }
            let by_len = ceil_log2_u32(
                u32::try_from(biomes.len()).map_err(|_| Error::Limit("biome registry size"))?,
            );
            let by_max = ceil_log2_u32(max_id.saturating_add(1));
            if !inbound {
                if biomes.len() <= (1usize << BIOME_INDIRECT_MAX_BITS) {
                    return PalettedContainer::from_entries(
                        PalettedContainerKind::Biomes,
                        &mapped_i32,
                        BIOME_INDIRECT_MAX_BITS + 1,
                    );
                }
                if by_len > BIOME_DIRECT_MAX_BITS {
                    return Err(Error::Limit("biome id exceeds direct palette bit width"));
                }
                if by_max > by_len {
                    return Err(Error::Invalid(
                        "server biome id exceeds MC 1.21.1 direct biome bit width for registry size",
                    ));
                }
                let repacked = pack_non_spanning(&mapped_u32, by_len)?;
                Ok(PalettedContainer {
                    kind: PalettedContainerKind::Biomes,
                    mode: PaletteMode::Direct {
                        bits_per_entry: by_len,
                        data: repacked,
                    },
                })
            } else {
                let needed = by_len.max(by_max);
                if needed > BIOME_DIRECT_MAX_BITS {
                    return Err(Error::Limit("biome id exceeds direct palette bit width"));
                }
                let target_bits = needed.max(BIOME_INDIRECT_MAX_BITS + 1);
                let repacked = pack_non_spanning(&mapped_u32, target_bits)?;
                Ok(PalettedContainer {
                    kind: PalettedContainerKind::Biomes,
                    mode: PaletteMode::Direct {
                        bits_per_entry: target_bits,
                        data: repacked,
                    },
                })
            }
        }
    }
}

const MAX_NBT_DEPTH: usize = 512;

struct NbtCursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> NbtCursor<'a> {
    fn read_u8(&mut self) -> Result<u8> {
        let b = *self.buf.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u16_be(&mut self) -> Result<u16> {
        let end = self.pos.checked_add(2).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        let v = u16::from_be_bytes([self.buf[self.pos], self.buf[self.pos + 1]]);
        self.pos = end;
        Ok(v)
    }

    fn read_i32_be(&mut self) -> Result<i32> {
        let end = self.pos.checked_add(4).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        let v = i32::from_be_bytes([
            self.buf[self.pos],
            self.buf[self.pos + 1],
            self.buf[self.pos + 2],
            self.buf[self.pos + 3],
        ]);
        self.pos = end;
        Ok(v)
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        self.pos = end;
        Ok(())
    }

    fn validate_compound(&mut self, depth: usize) -> Result<()> {
        if depth > MAX_NBT_DEPTH {
            return Err(Error::Limit("nbt nesting depth"));
        }
        loop {
            let tag_type = self.read_u8()?;
            if tag_type == 0x00 {
                return Ok(());
            }
            if !(1..=12).contains(&tag_type) {
                return Err(Error::Invalid("unknown nbt tag id"));
            }
            let name_len = usize::from(self.read_u16_be()?);
            self.skip(name_len)?;
            self.validate_payload(tag_type, depth + 1)?;
        }
    }

    fn validate_payload(&mut self, tag_type: u8, depth: usize) -> Result<()> {
        match tag_type {
            1 => self.skip(1),
            2 => self.skip(2),
            3 | 5 => self.skip(4),
            4 | 6 => self.skip(8),
            7 => {
                let len = self.read_i32_be()?;
                if len < 0 {
                    return Err(Error::Invalid("negative nbt byte array length"));
                }
                self.skip(len as usize)
            }
            8 => {
                let len = usize::from(self.read_u16_be()?);
                self.skip(len)
            }
            9 => {
                if depth > MAX_NBT_DEPTH {
                    return Err(Error::Limit("nbt nesting depth"));
                }
                let elem_type = self.read_u8()?;
                if elem_type > 12 {
                    return Err(Error::Invalid("unknown nbt list element tag id"));
                }
                let len = self.read_i32_be()?;
                if len < 0 {
                    return Err(Error::Invalid("negative nbt list length"));
                }
                if len > 0 && elem_type == 0 {
                    return Err(Error::Invalid("non-empty nbt list with TAG_End elements"));
                }
                for _ in 0..(len as usize) {
                    self.validate_payload(elem_type, depth + 1)?;
                }
                Ok(())
            }
            10 => self.validate_compound(depth),
            11 => {
                let len = self.read_i32_be()?;
                if len < 0 {
                    return Err(Error::Invalid("negative nbt int array length"));
                }
                let bytes = (len as usize)
                    .checked_mul(4)
                    .ok_or(Error::Limit("nbt int array length"))?;
                self.skip(bytes)
            }
            12 => {
                let len = self.read_i32_be()?;
                if len < 0 {
                    return Err(Error::Invalid("negative nbt long array length"));
                }
                let bytes = (len as usize)
                    .checked_mul(8)
                    .ok_or(Error::Limit("nbt long array length"))?;
                self.skip(bytes)
            }
            _ => Err(Error::Invalid("unknown nbt tag id")),
        }
    }
}

fn validate_nbt_payload(nbt: &[u8]) -> Result<()> {
    if nbt.is_empty() {
        return Err(Error::Truncated);
    }
    if nbt.len() > MAX_BLOCK_ENTITY_NBT_BYTES {
        return Err(Error::Limit("block entity nbt"));
    }
    // Network NBT (MC 1.20.2+ / 1.21.1) starts with TAG_End (0x00) or unnamed TAG_Compound (0x0A).
    match nbt[0] {
        0x00 if nbt.len() == 1 => Ok(()),
        0x00 => Err(Error::Trailing),
        0x0a => {
            if nbt.len() < 2 {
                return Err(Error::Truncated);
            }
            let mut cursor = NbtCursor { buf: nbt, pos: 1 };
            cursor.validate_compound(1)?;
            if cursor.pos != nbt.len() {
                return Err(Error::Trailing);
            }
            Ok(())
        }
        _ => Err(Error::Invalid(
            "block entity nbt root tag must be End or Compound",
        )),
    }
}

/// One block entity entry inside `ClientboundLevelChunkPacketData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkBlockEntity {
    pub packed_xz: u8,
    pub y: i16,
    pub block_entity_type: i32,
    pub nbt: Vec<u8>,
}

impl ChunkBlockEntity {
    pub fn new(
        local_x: u8,
        y: i16,
        local_z: u8,
        block_entity_type: i32,
        nbt: Vec<u8>,
    ) -> Result<Self> {
        if local_x > 15 || local_z > 15 {
            return Err(Error::Invalid("chunk block entity local xz out of 0..16"));
        }
        if block_entity_type < 0 {
            return Err(Error::Invalid("negative block entity type id"));
        }
        validate_nbt_payload(&nbt)?;
        Ok(Self {
            packed_xz: (local_x << 4) | local_z,
            y,
            block_entity_type,
            nbt,
        })
    }

    pub fn local_x(&self) -> u8 {
        self.packed_xz >> 4
    }

    pub fn local_z(&self) -> u8 {
        self.packed_xz & 0x0f
    }

    pub fn translate_inbound(&self, types: &PublishedRegistryTable) -> Result<Self> {
        validate_block_entity_type_registry(types)?;
        validate_nbt_payload(&self.nbt)?;
        let tr = types.translate_inbound(self.block_entity_type)?;
        let local_id = i32::try_from(tr.local_id)
            .map_err(|_| Error::Limit("local block entity type id exceeds i32"))?;
        Ok(Self {
            packed_xz: self.packed_xz,
            y: self.y,
            block_entity_type: local_id,
            nbt: self.nbt.clone(),
        })
    }

    pub fn translate_outbound(&self, types: &PublishedRegistryTable) -> Result<Self> {
        validate_block_entity_type_registry(types)?;
        validate_nbt_payload(&self.nbt)?;
        let lid = u32::try_from(self.block_entity_type)
            .map_err(|_| Error::Invalid("negative local block entity type id"))?;
        let tr = types.translate_outbound(lid)?;
        Ok(Self {
            packed_xz: self.packed_xz,
            y: self.y,
            block_entity_type: tr.server_id,
            nbt: self.nbt.clone(),
        })
    }
}

/// Multi-section chunk column payload (sections + block entities) matching
/// MC 1.21.1 `ClientboundLevelChunkPacketData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSectionColumn {
    pub chunk_x: i32,
    pub chunk_z: i32,
    pub sections: Vec<LevelChunkSection>,
    pub block_entities: Vec<ChunkBlockEntity>,
}

impl ChunkSectionColumn {
    /// Decode `section_count` consecutive [`LevelChunkSection`]s from the raw
    /// `data` byte buffer of `ClientboundLevelChunkPacketData`.
    pub fn decode_sections_bytes(
        chunk_x: i32,
        chunk_z: i32,
        section_bytes: &[u8],
        section_count: usize,
        block_entities: Vec<ChunkBlockEntity>,
    ) -> Result<Self> {
        if section_count == 0 || section_count > MAX_CHUNK_SECTIONS {
            return Err(Error::Limit("chunk section count"));
        }
        if block_entities.len() > MAX_CHUNK_BLOCK_ENTITIES {
            return Err(Error::Limit("chunk block entities"));
        }
        for be in &block_entities {
            if be.block_entity_type < 0 {
                return Err(Error::Invalid("negative block entity type id"));
            }
            validate_nbt_payload(&be.nbt)?;
        }
        let mut r = WireReader::new(section_bytes, MAX_CHUNK_BYTES, "chunk sections")?;
        let mut sections = Vec::with_capacity(section_count);
        for _ in 0..section_count {
            sections.push(LevelChunkSection::read_from(&mut r)?);
        }
        r.finish()?;
        Ok(Self {
            chunk_x,
            chunk_z,
            sections,
            block_entities,
        })
    }

    /// Encode all [`LevelChunkSection`]s into the packed MC 1.21.1 `data` byte buffer.
    pub fn encode_sections_bytes(&self) -> Result<Vec<u8>> {
        if self.sections.is_empty() || self.sections.len() > MAX_CHUNK_SECTIONS {
            return Err(Error::Limit("chunk section count"));
        }
        let mut w = WireWriter::new(MAX_CHUNK_BYTES, "chunk sections");
        for section in &self.sections {
            section.write_to(&mut w)?;
        }
        Ok(w.finish())
    }

    /// Atomically translate every section and block entity inbound (server -> local).
    ///
    /// Fails closed if any block state, biome (when `biomes` is provided), or
    /// block entity type is unknown, or if the chunk contains block entities
    /// without a published `block_entity_types` table.
    pub fn translate_inbound(
        &self,
        states: &BlockStateTable,
        biomes: BiomeTranslation<'_>,
        block_entity_types: Option<&PublishedRegistryTable>,
    ) -> Result<Self> {
        if self.sections.is_empty() || self.sections.len() > MAX_CHUNK_SECTIONS {
            return Err(Error::Limit("chunk section count"));
        }
        if self.block_entities.len() > MAX_CHUNK_BLOCK_ENTITIES {
            return Err(Error::Limit("chunk block entities"));
        }
        if let BiomeTranslation::Table(bt) = biomes {
            validate_biome_table(bt, states.epoch(), states.lifetime())?;
        }
        if let Some(types) = block_entity_types {
            validate_block_entity_type_table(types, states.epoch(), states.lifetime())?;
        }
        let mut sections = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            sections.push(section.translate_inbound(states, biomes)?);
        }
        let mut block_entities = Vec::with_capacity(self.block_entities.len());
        if !self.block_entities.is_empty() {
            let types = block_entity_types.ok_or_else(|| {
                Error::Missing(
                    "chunk contains block entities without block_entity_type table".into(),
                )
            })?;
            for be in &self.block_entities {
                block_entities.push(be.translate_inbound(types)?);
            }
        }
        Ok(Self {
            chunk_x: self.chunk_x,
            chunk_z: self.chunk_z,
            sections,
            block_entities,
        })
    }

    /// Atomically translate every section and block entity outbound (local -> server).
    pub fn translate_outbound(
        &self,
        states: &BlockStateTable,
        biomes: BiomeTranslation<'_>,
        block_entity_types: Option<&PublishedRegistryTable>,
    ) -> Result<Self> {
        if self.sections.is_empty() || self.sections.len() > MAX_CHUNK_SECTIONS {
            return Err(Error::Limit("chunk section count"));
        }
        if self.block_entities.len() > MAX_CHUNK_BLOCK_ENTITIES {
            return Err(Error::Limit("chunk block entities"));
        }
        if let BiomeTranslation::Table(bt) = biomes {
            validate_biome_table(bt, states.epoch(), states.lifetime())?;
        }
        if let Some(types) = block_entity_types {
            validate_block_entity_type_table(types, states.epoch(), states.lifetime())?;
        }
        let mut sections = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            sections.push(section.translate_outbound(states, biomes)?);
        }
        let mut block_entities = Vec::with_capacity(self.block_entities.len());
        if !self.block_entities.is_empty() {
            let types = block_entity_types.ok_or_else(|| {
                Error::Missing(
                    "chunk contains block entities without block_entity_type table".into(),
                )
            })?;
            for be in &self.block_entities {
                block_entities.push(be.translate_outbound(types)?);
            }
        }
        Ok(Self {
            chunk_x: self.chunk_x,
            chunk_z: self.chunk_z,
            sections,
            block_entities,
        })
    }
}

/// Exact MC 1.21.1 `ClientboundBlockUpdatePacket` body (`BlockPos` + `VarInt` state ID).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockUpdatePacket {
    pub pos: BlockPos,
    pub state_id: i32,
}

impl BlockUpdatePacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "block update packet")?;
        let pos = BlockPos::decode_packed(r.i64_be()?);
        let state_id = r.varint()?;
        if state_id < 0 {
            return Err(Error::Invalid("negative block state id"));
        }
        r.finish()?;
        Ok(Self { pos, state_id })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.state_id < 0 {
            return Err(Error::Invalid("negative block state id"));
        }
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "block update packet");
        w.i64_be(self.pos.encode_packed()?)?;
        w.varint(self.state_id)?;
        Ok(w.finish())
    }

    pub fn translate_inbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.pos.validate()?;
        let tr = states.translate_state_inbound(self.state_id)?;
        let local_id = i32::try_from(tr.local_state_id)
            .map_err(|_| Error::Limit("local block state id exceeds i32"))?;
        Ok(Self {
            pos: self.pos,
            state_id: local_id,
        })
    }

    pub fn translate_outbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.pos.validate()?;
        let lid =
            u32::try_from(self.state_id).map_err(|_| Error::Invalid("negative local state id"))?;
        let tr = states.translate_state_outbound(lid)?;
        Ok(Self {
            pos: self.pos,
            state_id: tr.server_state_id,
        })
    }
}

/// Single entry inside [`SectionBlocksUpdatePacket`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionBlockUpdate {
    pub local_x: u8,
    pub local_y: u8,
    pub local_z: u8,
    pub state_id: i32,
}

impl SectionBlockUpdate {
    pub fn new(local_x: u8, local_y: u8, local_z: u8, state_id: i32) -> Result<Self> {
        if local_x > 15 || local_y > 15 || local_z > 15 {
            return Err(Error::Invalid(
                "section block local coordinate out of 0..16",
            ));
        }
        if state_id < 0 {
            return Err(Error::Invalid("negative block state id"));
        }
        Ok(Self {
            local_x,
            local_y,
            local_z,
            state_id,
        })
    }
}

/// Exact MC 1.21.1 `ClientboundSectionBlocksUpdatePacket` body
/// (`SectionPos` + `VarInt` count + `VarLong((state_id << 12) | local_pos)` entries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionBlocksUpdatePacket {
    pub section_pos: SectionPos,
    pub updates: Vec<SectionBlockUpdate>,
}

impl SectionBlocksUpdatePacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "section blocks update")?;
        let section_pos = SectionPos::decode_packed(r.i64_be()?);
        let count = r.count(MAX_SECTION_BLOCK_UPDATES, "section block updates")?;
        let mut updates = Vec::with_capacity(count);
        for _ in 0..count {
            let raw = r.varlong()?;
            let local_pos = (raw & 0x0fff) as u16;
            let state_raw = raw >> 12;
            let state_id = i32::try_from(state_raw)
                .map_err(|_| Error::Limit("section block state id exceeds i32"))?;
            updates.push(SectionBlockUpdate {
                local_x: ((local_pos >> 8) & 0x0f) as u8,
                local_z: ((local_pos >> 4) & 0x0f) as u8,
                local_y: (local_pos & 0x0f) as u8,
                state_id,
            });
        }
        r.finish()?;
        Ok(Self {
            section_pos,
            updates,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "section blocks update");
        w.i64_be(self.section_pos.encode_packed()?)?;
        w.count(
            self.updates.len(),
            MAX_SECTION_BLOCK_UPDATES,
            "section block updates",
        )?;
        for u in &self.updates {
            if u.local_x > 15 || u.local_y > 15 || u.local_z > 15 {
                return Err(Error::Invalid(
                    "section block local coordinate out of 0..16",
                ));
            }
            if u.state_id < 0 {
                return Err(Error::Invalid("negative block state id"));
            }
            let local_pos =
                (u64::from(u.local_x) << 8) | (u64::from(u.local_z) << 4) | u64::from(u.local_y);
            let packed = ((u.state_id as u64) << 12) | local_pos;
            w.varlong(packed)?;
        }
        Ok(w.finish())
    }

    pub fn translate_inbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.section_pos.encode_packed()?;
        if self.updates.len() > MAX_SECTION_BLOCK_UPDATES {
            return Err(Error::Limit("section block updates"));
        }
        let mut updates = Vec::with_capacity(self.updates.len());
        for u in &self.updates {
            if u.local_x > 15 || u.local_y > 15 || u.local_z > 15 {
                return Err(Error::Invalid(
                    "section block local coordinate out of 0..16",
                ));
            }
            let tr = states.translate_state_inbound(u.state_id)?;
            let local_id = i32::try_from(tr.local_state_id)
                .map_err(|_| Error::Limit("local block state id exceeds i32"))?;
            updates.push(SectionBlockUpdate {
                local_x: u.local_x,
                local_y: u.local_y,
                local_z: u.local_z,
                state_id: local_id,
            });
        }
        Ok(Self {
            section_pos: self.section_pos,
            updates,
        })
    }

    pub fn translate_outbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.section_pos.encode_packed()?;
        if self.updates.len() > MAX_SECTION_BLOCK_UPDATES {
            return Err(Error::Limit("section block updates"));
        }
        let mut updates = Vec::with_capacity(self.updates.len());
        for u in &self.updates {
            if u.local_x > 15 || u.local_y > 15 || u.local_z > 15 {
                return Err(Error::Invalid(
                    "section block local coordinate out of 0..16",
                ));
            }
            let lid =
                u32::try_from(u.state_id).map_err(|_| Error::Invalid("negative local state id"))?;
            let tr = states.translate_state_outbound(lid)?;
            updates.push(SectionBlockUpdate {
                local_x: u.local_x,
                local_y: u.local_y,
                local_z: u.local_z,
                state_id: tr.server_state_id,
            });
        }
        Ok(Self {
            section_pos: self.section_pos,
            updates,
        })
    }
}

/// Exact MC 1.21.1 `ClientboundBlockEventPacket` body
/// (`BlockPos` + `action_id: u8` + `action_param: u8` + `VarInt` **`minecraft:block` ID**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockEventPacket {
    pub pos: BlockPos,
    pub action_id: u8,
    pub action_param: u8,
    pub block_id: i32,
}

impl BlockEventPacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "block event packet")?;
        let pos = BlockPos::decode_packed(r.i64_be()?);
        let action_id = r.u8()?;
        let action_param = r.u8()?;
        let block_id = r.varint()?;
        if block_id < 0 {
            return Err(Error::Invalid("negative block id"));
        }
        r.finish()?;
        Ok(Self {
            pos,
            action_id,
            action_param,
            block_id,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.block_id < 0 {
            return Err(Error::Invalid("negative block id"));
        }
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "block event packet");
        w.i64_be(self.pos.encode_packed()?)?;
        w.u8(self.action_id)?;
        w.u8(self.action_param)?;
        w.varint(self.block_id)?;
        Ok(w.finish())
    }

    pub fn translate_inbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.pos.validate()?;
        let tr = states.translate_block_inbound(self.block_id)?;
        let local_id = i32::try_from(tr.local_block_id)
            .map_err(|_| Error::Limit("local block id exceeds i32"))?;
        Ok(Self {
            pos: self.pos,
            action_id: self.action_id,
            action_param: self.action_param,
            block_id: local_id,
        })
    }

    pub fn translate_outbound(&self, states: &BlockStateTable) -> Result<Self> {
        self.pos.validate()?;
        let lid =
            u32::try_from(self.block_id).map_err(|_| Error::Invalid("negative local block id"))?;
        let tr = states.translate_block_outbound(lid)?;
        Ok(Self {
            pos: self.pos,
            action_id: self.action_id,
            action_param: self.action_param,
            block_id: tr.server_block_id,
        })
    }
}

/// Exact MC 1.21.1 `ClientboundBlockEntityDataPacket` body
/// (`BlockPos` + `VarInt` `minecraft:block_entity_type` ID + network NBT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntityDataPacket {
    pub pos: BlockPos,
    pub block_entity_type: i32,
    pub nbt: Vec<u8>,
}

impl BlockEntityDataPacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "block entity data packet")?;
        let pos = BlockPos::decode_packed(r.i64_be()?);
        let block_entity_type = r.varint()?;
        if block_entity_type < 0 {
            return Err(Error::Invalid("negative block entity type id"));
        }
        let nbt = r.remaining_bytes(MAX_BLOCK_ENTITY_NBT_BYTES, "block entity nbt")?;
        validate_nbt_payload(&nbt)?;
        r.finish()?;
        Ok(Self {
            pos,
            block_entity_type,
            nbt,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.block_entity_type < 0 {
            return Err(Error::Invalid("negative block entity type id"));
        }
        validate_nbt_payload(&self.nbt)?;
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "block entity data packet");
        w.i64_be(self.pos.encode_packed()?)?;
        w.varint(self.block_entity_type)?;
        w.bytes(&self.nbt)?;
        Ok(w.finish())
    }

    pub fn translate_inbound(&self, types: &PublishedRegistryTable) -> Result<Self> {
        self.pos.validate()?;
        validate_block_entity_type_registry(types)?;
        validate_nbt_payload(&self.nbt)?;
        let tr = types.translate_inbound(self.block_entity_type)?;
        let local_id = i32::try_from(tr.local_id)
            .map_err(|_| Error::Limit("local block entity type id exceeds i32"))?;
        Ok(Self {
            pos: self.pos,
            block_entity_type: local_id,
            nbt: self.nbt.clone(),
        })
    }

    pub fn translate_outbound(&self, types: &PublishedRegistryTable) -> Result<Self> {
        self.pos.validate()?;
        validate_block_entity_type_registry(types)?;
        validate_nbt_payload(&self.nbt)?;
        let lid = u32::try_from(self.block_entity_type)
            .map_err(|_| Error::Invalid("negative local block entity type id"))?;
        let tr = types.translate_outbound(lid)?;
        Ok(Self {
            pos: self.pos,
            block_entity_type: tr.server_id,
            nbt: self.nbt.clone(),
        })
    }
}

/// Exact MC 1.21.1 `ServerboundUseItemOnPacket` wire body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItemOnPacket {
    pub hand: Hand,
    pub pos: BlockPos,
    pub face: BlockFace,
    pub cursor_x: f32,
    pub cursor_y: f32,
    pub cursor_z: f32,
    pub inside: bool,
    pub sequence: i32,
}

impl UseItemOnPacket {
    fn validate_cursors(&self) -> Result<()> {
        for c in [self.cursor_x, self.cursor_y, self.cursor_z] {
            if !c.is_finite() || !(0.0..=1.0).contains(&c) {
                return Err(Error::Invalid("use_item_on cursor out of [0.0, 1.0]"));
            }
        }
        if self.sequence < 0 {
            return Err(Error::Invalid("negative block interaction sequence"));
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "use_item_on packet")?;
        let hand = Hand::from_wire(r.varint()?)?;
        let pos = BlockPos::decode_packed(r.i64_be()?);
        let face = BlockFace::from_wire(r.varint()?)?;
        let cursor_x = r.f32_be()?;
        let cursor_y = r.f32_be()?;
        let cursor_z = r.f32_be()?;
        let inside = r.bool()?;
        let sequence = r.varint()?;
        r.finish()?;
        let pkt = Self {
            hand,
            pos,
            face,
            cursor_x,
            cursor_y,
            cursor_z,
            inside,
            sequence,
        };
        pkt.validate_cursors()?;
        Ok(pkt)
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate_cursors()?;
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "use_item_on packet");
        w.varint(self.hand.to_wire())?;
        w.i64_be(self.pos.encode_packed()?)?;
        w.varint(i32::from(self.face.to_wire()))?;
        w.f32_be(self.cursor_x)?;
        w.f32_be(self.cursor_y)?;
        w.f32_be(self.cursor_z)?;
        w.bool(self.inside)?;
        w.varint(self.sequence)?;
        Ok(w.finish())
    }
}

/// Exact MC 1.21.1 `ServerboundPlayerActionPacket` wire body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerBlockActionPacket {
    pub status: PlayerActionStatus,
    pub pos: BlockPos,
    pub face: BlockFace,
    pub sequence: i32,
}

impl PlayerBlockActionPacket {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = WireReader::new(bytes, MAX_BLOCK_PACKET_BYTES, "player action packet")?;
        let status = PlayerActionStatus::from_wire(r.varint()?)?;
        let pos = BlockPos::decode_packed(r.i64_be()?);
        let face = BlockFace::from_wire(i32::from(r.u8()?))?;
        let sequence = r.varint()?;
        if sequence < 0 {
            return Err(Error::Invalid("negative player action sequence"));
        }
        r.finish()?;
        Ok(Self {
            status,
            pos,
            face,
            sequence,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.sequence < 0 {
            return Err(Error::Invalid("negative player action sequence"));
        }
        let mut w = WireWriter::new(MAX_BLOCK_PACKET_BYTES, "player action packet");
        w.varint(self.status.to_wire())?;
        w.i64_be(self.pos.encode_packed()?)?;
        w.u8(self.face.to_wire())?;
        w.varint(self.sequence)?;
        Ok(w.finish())
    }
}

/// Verified outbound block interaction (wire bytes + resolved server target/placed states).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedOutboundBlockAction {
    pub wire_bytes: Vec<u8>,
    pub target_state: TranslatedBlockState,
    pub placed_state: Option<TranslatedBlockState>,
}

/// Transactional [`ContentPacketPathConsumer`] for [`ContentDomain::Block`].
///
/// Compiles and validates [`BlockStateTable`] during `stage` (so any catalog
/// mismatch, missing block, or semantic fingerprint drift aborts the Step 19
/// transaction before activation), swaps atomically on `activate`, rolls back
/// cleanly without panicking, and enforces direction + epoch + lifetime on
/// every inbound and outbound block/state/palette/chunk operation.
type BlockBackup = (u64, u64, Arc<AtomicBool>, Option<BlockStateTable>);

#[derive(Debug, Clone)]
pub struct BlockPathConsumer {
    path: PacketPath,
    catalog: BlockCatalog,
    server_layout: ServerStateLayout,
    active: Option<BlockStateTable>,
    staged: Option<BlockStateTable>,
    rollback_backup: Option<BlockBackup>,
    finalized_rollback_backups: Vec<BlockBackup>,
}

impl BlockPathConsumer {
    /// Construct a new transactional block packet-path consumer bound to a
    /// [`ContentDomain::Block`] [`PacketPath`].
    pub fn new(
        path: PacketPath,
        catalog: BlockCatalog,
        server_layout: ServerStateLayout,
    ) -> Result<Self> {
        if path.domain != ContentDomain::Block {
            return Err(Error::Invalid(
                "BlockPathConsumer requires ContentDomain::Block",
            ));
        }
        Ok(Self {
            path,
            catalog,
            server_layout,
            active: None,
            staged: None,
            rollback_backup: None,
            finalized_rollback_backups: Vec::new(),
        })
    }

    pub fn active_table(&self) -> Option<&BlockStateTable> {
        self.active.as_ref().filter(|t| t.is_finalized())
    }

    pub(crate) fn prune_settled_backups(&mut self) {
        self.finalized_rollback_backups
            .retain(|(_, _, flag, _)| !flag.load(Ordering::Acquire));
    }

    #[cfg(test)]
    pub(crate) fn finalized_rollback_backups_len(&self) -> usize {
        self.finalized_rollback_backups.len()
    }

    fn splice_predecessor_publication(
        &mut self,
        epoch: u64,
        publication_id: u64,
        mut replacement: Option<BlockStateTable>,
    ) {
        if let Some((_, _, _, previous)) = self.rollback_backup.as_mut() {
            if previous
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                *previous = replacement.take();
                return;
            }
        }
        for (_, _, _, previous) in &mut self.finalized_rollback_backups {
            if previous
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                *previous = replacement.take();
                return;
            }
        }
    }

    fn require_table(
        &self,
        expected_dir: PacketDirection,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
    ) -> Result<&BlockStateTable> {
        if self.path.direction != expected_dir {
            return Err(Error::State("block packet path direction mismatch"));
        }
        let table = self
            .active
            .as_ref()
            .ok_or(Error::State("block packet path has no published content"))?;
        if !table.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State("block packet path epoch or lifetime mismatch"));
        }
        Ok(table)
    }

    pub fn translate_state_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        server_state_id: i32,
    ) -> Result<TranslatedBlockState> {
        self.require_table(PacketDirection::Inbound, epoch, lifetime)?
            .translate_state_inbound(server_state_id)
    }

    pub fn translate_state_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_state_id: u32,
    ) -> Result<TranslatedBlockState> {
        self.require_table(PacketDirection::Outbound, epoch, lifetime)?
            .translate_state_outbound(local_state_id)
    }

    pub fn translate_block_update_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire_bytes: &[u8],
    ) -> Result<BlockUpdatePacket> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        BlockUpdatePacket::decode(wire_bytes)?.translate_inbound(table)
    }

    pub fn translate_block_update_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_packet: &BlockUpdatePacket,
    ) -> Result<Vec<u8>> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        local_packet.translate_outbound(table)?.encode()
    }

    pub fn translate_section_blocks_update_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire_bytes: &[u8],
    ) -> Result<SectionBlocksUpdatePacket> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        SectionBlocksUpdatePacket::decode(wire_bytes)?.translate_inbound(table)
    }

    pub fn translate_section_blocks_update_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_packet: &SectionBlocksUpdatePacket,
    ) -> Result<Vec<u8>> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        local_packet.translate_outbound(table)?.encode()
    }

    pub fn translate_block_event_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire_bytes: &[u8],
    ) -> Result<BlockEventPacket> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        BlockEventPacket::decode(wire_bytes)?.translate_inbound(table)
    }

    pub fn translate_block_event_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_packet: &BlockEventPacket,
    ) -> Result<Vec<u8>> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        local_packet.translate_outbound(table)?.encode()
    }

    pub fn translate_block_entity_data_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire_bytes: &[u8],
        block_entity_types: &PublishedRegistryTable,
    ) -> Result<BlockEntityDataPacket> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        validate_block_entity_type_table(block_entity_types, table.epoch(), table.lifetime())?;
        BlockEntityDataPacket::decode(wire_bytes)?.translate_inbound(block_entity_types)
    }

    pub fn translate_block_entity_data_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_packet: &BlockEntityDataPacket,
        block_entity_types: &PublishedRegistryTable,
    ) -> Result<Vec<u8>> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        validate_block_entity_type_table(block_entity_types, table.epoch(), table.lifetime())?;
        local_packet
            .translate_outbound(block_entity_types)?
            .encode()
    }

    pub fn translate_chunk_section_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        wire_bytes: &[u8],
        biomes: BiomeTranslation<'_>,
    ) -> Result<LevelChunkSection> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        LevelChunkSection::decode(wire_bytes)?.translate_inbound(table, biomes)
    }

    pub fn translate_chunk_section_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_section: &LevelChunkSection,
        biomes: BiomeTranslation<'_>,
    ) -> Result<Vec<u8>> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        local_section.translate_outbound(table, biomes)?.encode()
    }

    pub fn translate_chunk_column_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        column: &ChunkSectionColumn,
        biomes: BiomeTranslation<'_>,
        block_entity_types: Option<&PublishedRegistryTable>,
    ) -> Result<ChunkSectionColumn> {
        let table = self.require_table(PacketDirection::Inbound, epoch, lifetime)?;
        column.translate_inbound(table, biomes, block_entity_types)
    }

    pub fn translate_chunk_column_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_column: &ChunkSectionColumn,
        biomes: BiomeTranslation<'_>,
        block_entity_types: Option<&PublishedRegistryTable>,
    ) -> Result<ChunkSectionColumn> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        local_column.translate_outbound(table, biomes, block_entity_types)
    }

    /// Semantically verify an outbound `ServerboundUseItemOnPacket` against the
    /// live published outbound block table before emitting wire bytes.
    pub fn verify_outbound_use_item_on(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &UseItemOnPacket,
        local_target_state_id: u32,
        local_placed_state_id: Option<u32>,
    ) -> Result<VerifiedOutboundBlockAction> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        let target_state = table.translate_state_outbound(local_target_state_id)?;
        let placed_state = match local_placed_state_id {
            Some(lid) => Some(table.translate_state_outbound(lid)?),
            None => None,
        };
        let wire_bytes = packet.encode()?;
        Ok(VerifiedOutboundBlockAction {
            wire_bytes,
            target_state,
            placed_state,
        })
    }

    /// Semantically verify an outbound `ServerboundPlayerActionPacket` against
    /// the live published outbound block table before emitting wire bytes.
    pub fn verify_outbound_player_action(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        packet: &PlayerBlockActionPacket,
        local_target_state_id: u32,
    ) -> Result<VerifiedOutboundBlockAction> {
        let table = self.require_table(PacketDirection::Outbound, epoch, lifetime)?;
        let target_state = table.translate_state_outbound(local_target_state_id)?;
        let wire_bytes = packet.encode()?;
        Ok(VerifiedOutboundBlockAction {
            wire_bytes,
            target_state,
            placed_state: None,
        })
    }
}

impl ContentPacketPathConsumer for BlockPathConsumer {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        if epoch == 0 || table.epoch() != epoch {
            return Err(Error::State("staged block table epoch mismatch"));
        }
        if table.domain() != &ContentDomain::Block {
            return Err(Error::Invalid("staged table domain is not Block"));
        }
        if !table.packet_paths().contains(&self.path) {
            return Err(Error::Invalid("block packet path not authorized by table"));
        }
        if self.staged.is_some() || self.rollback_backup.is_some() {
            return Err(Error::State("block packet path already has staged table"));
        }
        let compiled = BlockStateTable::from_published(table, &self.catalog, &self.server_layout)?;
        self.staged = Some(compiled);
        Ok(())
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        match self.staged.as_ref() {
            None => return Err(Error::State("no staged block table to activate")),
            Some(staged) if staged.epoch() != epoch => {
                return Err(Error::State("activate block table epoch mismatch"));
            }
            Some(_) => {}
        }
        let staged = self
            .staged
            .take()
            .ok_or(Error::State("no staged block table to activate"))?;
        let publication_id = staged.publication_id();
        let finalized_flag = Arc::clone(&staged.finalized);
        let previous = self.active.replace(staged);
        self.rollback_backup = Some((epoch, publication_id, finalized_flag, previous));
        Ok(())
    }

    fn rollback(&mut self, epoch: u64) {
        if self.staged.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.staged = None;
        }
        if let Some((backup_epoch, backup_pub, flag, previous)) = self.rollback_backup.take() {
            if backup_epoch == epoch {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|t| t.epoch() == epoch && t.publication_id() == backup_pub)
                {
                    self.active = previous;
                } else {
                    self.splice_predecessor_publication(epoch, backup_pub, previous);
                }
                return;
            }
            self.rollback_backup = Some((backup_epoch, backup_pub, flag, previous));
        }
        if let Some(pos) = self
            .finalized_rollback_backups
            .iter()
            .rposition(|(backup_epoch, _, _, _)| *backup_epoch == epoch)
        {
            let (_, backup_pub, _, previous) = self.finalized_rollback_backups.remove(pos);
            if self
                .active
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == backup_pub)
            {
                self.active = previous;
            } else {
                self.splice_predecessor_publication(epoch, backup_pub, previous);
            }
            return;
        }
        if self.active.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.active = None;
        }
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        if self
            .staged
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        if let Some((backup_epoch, backup_pub, flag, previous)) = self.rollback_backup.take() {
            if backup_epoch == epoch && backup_pub == publication_id {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
                {
                    self.active = previous;
                } else {
                    self.splice_predecessor_publication(epoch, publication_id, previous);
                }
                return;
            }
            self.rollback_backup = Some((backup_epoch, backup_pub, flag, previous));
        }
        if let Some(pos) =
            self.finalized_rollback_backups
                .iter()
                .rposition(|(backup_epoch, backup_pub, _, _)| {
                    *backup_epoch == epoch && *backup_pub == publication_id
                })
        {
            let (_, _, _, previous) = self.finalized_rollback_backups.remove(pos);
            if self
                .active
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                self.active = previous;
            } else {
                self.splice_predecessor_publication(epoch, publication_id, previous);
            }
            return;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.active = None;
        }
    }

    fn finalize_commit(&mut self, epoch: u64) {
        if self
            .rollback_backup
            .as_ref()
            .is_some_and(|(e, _, _, _)| *e == epoch)
        {
            self.prune_settled_backups();
            if let Some(backup) = self.rollback_backup.take() {
                self.finalized_rollback_backups.push(backup);
            }
        }
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        if self.staged.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.staged = None;
        }
        let mut spliced_pred: Option<BlockStateTable> = None;
        self.finalized_rollback_backups
            .retain_mut(|(backup_epoch, _, _, previous)| {
                if *backup_epoch == epoch {
                    let prev = previous.take();
                    if !prev.as_ref().is_some_and(|t| t.epoch() == epoch) {
                        spliced_pred = prev;
                    }
                    return false;
                }
                if previous.as_ref().is_some_and(|t| t.epoch() == epoch) {
                    *previous = spliced_pred.clone();
                }
                true
            });
        if let Some((backup_epoch, _, _, previous)) = self.rollback_backup.as_mut() {
            if *backup_epoch == epoch {
                self.rollback_backup = None;
            } else if previous.as_ref().is_some_and(|t| t.epoch() == epoch) {
                *previous = spliced_pred;
            }
        }
        if self.active.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.active = None;
        }
        if self.active.is_none() {
            self.prune_settled_backups();
        }
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        if self
            .staged
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        let matches_target =
            |t: &BlockStateTable| t.epoch() == epoch && t.publication_id() == publication_id;
        let mut spliced_pred: Option<BlockStateTable> = None;
        self.finalized_rollback_backups
            .retain_mut(|(backup_epoch, backup_pub, _, previous)| {
                if *backup_epoch == epoch && *backup_pub == publication_id {
                    let prev = previous.take();
                    if !prev.as_ref().is_some_and(matches_target) {
                        spliced_pred = prev;
                    }
                    return false;
                }
                if previous.as_ref().is_some_and(matches_target) {
                    *previous = spliced_pred.clone();
                }
                true
            });
        if let Some((backup_epoch, backup_pub, _, previous)) = self.rollback_backup.as_mut() {
            if *backup_epoch == epoch && *backup_pub == publication_id {
                self.rollback_backup = None;
            } else if previous.as_ref().is_some_and(matches_target) {
                *previous = spliced_pred;
            }
        }
        if self.active.as_ref().is_some_and(matches_target) {
            self.active = None;
        }
        if self.active.is_none() {
            self.prune_settled_backups();
        }
    }

    fn active_epoch(&self) -> Option<u64> {
        self.active.as_ref().map(BlockStateTable::epoch)
    }

    fn has_staged(&self) -> bool {
        self.staged.is_some()
    }

    fn verify_clean_state(&self) -> Result<()> {
        if self.active.is_some()
            || self.staged.is_some()
            || self.rollback_backup.is_some()
            || !self.finalized_rollback_backups.is_empty()
        {
            return Err(Error::State(
                "block path consumer already has active, staged, or residual rollback state",
            ));
        }
        Ok(())
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let active_matches = self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id);
        let foreign_backup = self
            .rollback_backup
            .as_ref()
            .is_some_and(|(e, p, _, _)| *e != epoch || *p != publication_id);
        if !active_matches || self.has_staged() || foreign_backup {
            return Err(Error::State("block path consumer did not activate cleanly"));
        }
        Ok(())
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let active_matches = self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id);
        if !active_matches || self.has_staged() || self.rollback_backup.is_some() {
            return Err(Error::State(
                "block path consumer did not complete finalize_commit cleanly",
            ));
        }
        Ok(())
    }

    fn is_builtin_endpoint(&self) -> bool {
        true
    }

    fn prune_settled_backups(&mut self) {
        BlockPathConsumer::prune_settled_backups(self);
    }

    #[cfg(test)]
    fn finalized_rollback_backups_len_for_test(&self) -> usize {
        self.finalized_rollback_backups.len()
    }
}

/// Thread-safe shared handle around [`BlockPathConsumer`] so one handle can be
/// boxed into [`crate::content_transaction::ContentTransactionHost`] while the
/// host packet loop retains a live handle for inbound/outbound block & chunk
/// translation.
#[derive(Debug, Clone)]
pub struct SharedBlockPathConsumer {
    path: PacketPath,
    inner: Arc<Mutex<BlockPathConsumer>>,
}

impl SharedBlockPathConsumer {
    pub fn new(consumer: BlockPathConsumer) -> Self {
        let path = consumer.path().clone();
        Self {
            path,
            inner: Arc::new(Mutex::new(consumer)),
        }
    }

    /// Execute a read-only operation against the live [`BlockPathConsumer`].
    /// Fails closed if the lock is poisoned.
    pub fn with_consumer<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&BlockPathConsumer) -> Result<T>,
    {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        f(&guard)
    }
}

impl ContentPacketPathConsumer for SharedBlockPathConsumer {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        guard.stage(epoch, table)
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        guard.activate(epoch)
    }

    fn rollback(&mut self, epoch: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.rollback(epoch);
        }
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.rollback_publication(epoch, publication_id);
        }
    }

    fn finalize_commit(&mut self, epoch: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.finalize_commit(epoch);
        }
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.revoke_epoch(epoch);
        }
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.revoke_publication(epoch, publication_id);
        }
    }

    fn active_epoch(&self) -> Option<u64> {
        self.inner.lock().ok().and_then(|g| g.active_epoch())
    }

    fn has_staged(&self) -> bool {
        self.inner.lock().map(|g| g.has_staged()).unwrap_or(false)
    }

    fn verify_clean_state(&self) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        if guard.active_epoch().is_none() && !guard.has_staged() {
            guard.prune_settled_backups();
        }
        guard.verify_clean_state()
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        guard.verify_activated(epoch, publication_id)
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("shared block consumer lock poisoned"))?;
        guard.verify_finalized(epoch, publication_id)
    }

    fn is_builtin_endpoint(&self) -> bool {
        true
    }

    fn builtin_publication_lock(
        &self,
    ) -> Option<crate::content_transaction::BuiltinPublicationLock<'_>> {
        Some(crate::content_transaction::BuiltinPublicationLock::block(
            self.inner.as_ref(),
        ))
    }

    fn prune_settled_backups(&mut self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.prune_settled_backups();
        }
    }

    #[cfg(test)]
    fn finalized_rollback_backups_len_for_test(&self) -> usize {
        self.inner
            .lock()
            .map(|g| g.finalized_rollback_backups_len())
            .unwrap_or(0)
    }
}
