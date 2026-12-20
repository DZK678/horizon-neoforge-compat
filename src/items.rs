//! Bidirectional semantic translation and bounded wire codecs for Minecraft 1.21.1
//! (protocol 767) / NeoForge 21.1.248 items, data component patches, and nested
//! content (`GOAL.md` step 20, `items`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! This module implements:
//! - [`ItemEndpointHandle`]: thread-safe transactional [`ContentPacketPathConsumer`]
//!   wrapper around [`PacketPathEndpoint`] so live item/component/cross-registry
//!   packet paths participate directly in [`crate::content_transaction::ContentTransactionHost`]
//!   two-phase commit, panic-safe rollback, lifetime rotation, and epoch revocation.
//! - [`ItemSemanticTranslator`]: bidirectional (`Inbound` server -> local and
//!   `Outbound` local -> server) semantic translator for MC 1.21.1
//!   `ItemStack.OPTIONAL_STREAM_CODEC`, `ItemStack.STREAM_CODEC`,
//!   `DataComponentPatch.STREAM_CODEC`, nested item containers (`minecraft:container`,
//!   `minecraft:bundle_contents`, `minecraft:charged_projectiles`,
//!   `minecraft:food.using_converts_to`), cross-registry components
//!   (`minecraft:enchantments`, `minecraft:stored_enchantments`,
//!   `minecraft:potion_contents`, `minecraft:attribute_modifiers`,
//!   `minecraft:can_place_on`, `minecraft:can_break`, `minecraft:tool`,
//!   `minecraft:pot_decorations`, `minecraft:food.effects`), scalar/text/NBT
//!   components, and play-phase item-bearing packets (`ContainerSetSlot`,
//!   `ContainerSetContent`, `SetCreativeModeSlot`, `ContainerClick`).
//! - [`CustomComponentCodec`] and [`CustomComponentRegistry`]: explicit host-registered
//!   bidirectional semantic adapters for modded data component types. Unknown or
//!   unregistered component types always fail closed (no raw-byte passthrough and
//!   no vanilla fallback).
//!
//! This module does NOT implement block/chunk palettes, entity metadata serializers,
//! recipes/tags, or resource-pack semantics (`GOAL.md` steps 21–24), and does NOT
//! alter either production finish refusal. The client still CANNOT JOIN.

use crate::{
    codec::{Id, MAX_ID},
    content_transaction::{
        ContentLifetime, ContentPacketPathConsumer, PacketDirection, PacketPath,
        PacketPathEndpoint, PublishedContentSnapshot, PublishedRegistryTable, TranslatedEntry,
    },
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Canonical registry ID for items (`BuiltInRegistries.ITEM`).
pub const REGISTRY_ITEM: &str = "minecraft:item";
/// Canonical registry ID for data component types (`BuiltInRegistries.DATA_COMPONENT_TYPE`).
pub const REGISTRY_DATA_COMPONENT_TYPE: &str = "minecraft:data_component_type";
/// Canonical registry ID for blocks (`BuiltInRegistries.BLOCK`).
pub const REGISTRY_BLOCK: &str = "minecraft:block";
/// Canonical registry ID for enchantments (`Registries.ENCHANTMENT`).
pub const REGISTRY_ENCHANTMENT: &str = "minecraft:enchantment";
/// Canonical registry ID for potions (`BuiltInRegistries.POTION`).
pub const REGISTRY_POTION: &str = "minecraft:potion";
/// Canonical registry ID for mob effects (`BuiltInRegistries.MOB_EFFECT`).
pub const REGISTRY_MOB_EFFECT: &str = "minecraft:mob_effect";
/// Canonical registry ID for attributes (`BuiltInRegistries.ATTRIBUTE`).
pub const REGISTRY_ATTRIBUTE: &str = "minecraft:attribute";
/// Canonical registry ID for armor trim materials (`Registries.TRIM_MATERIAL`).
pub const REGISTRY_TRIM_MATERIAL: &str = "minecraft:trim_material";
/// Canonical registry ID for armor trim patterns (`Registries.TRIM_PATTERN`).
pub const REGISTRY_TRIM_PATTERN: &str = "minecraft:trim_pattern";
/// Canonical registry ID for armor materials (`BuiltInRegistries.ARMOR_MATERIAL`).
pub const REGISTRY_ARMOR_MATERIAL: &str = "minecraft:armor_material";
/// Canonical registry ID for goat horn instruments (`BuiltInRegistries.INSTRUMENT`).
pub const REGISTRY_INSTRUMENT: &str = "minecraft:instrument";
/// Canonical registry ID for sound events (`BuiltInRegistries.SOUND_EVENT`).
pub const REGISTRY_SOUND_EVENT: &str = "minecraft:sound_event";
/// Canonical registry ID for jukebox songs (`Registries.JUKEBOX_SONG`).
pub const REGISTRY_JUKEBOX_SONG: &str = "minecraft:jukebox_song";
/// Canonical registry ID for banner patterns (`Registries.BANNER_PATTERN`).
pub const REGISTRY_BANNER_PATTERN: &str = "minecraft:banner_pattern";

/// Hard ceiling on a single item or item-bearing packet wire buffer.
pub const MAX_ITEM_PACKET_BYTES: usize = 65_536;
/// Hard ceiling on an item stack count (MC 1.21.1 absolute max stack size is 99).
pub const MAX_STACK_COUNT: i32 = 99;
/// Hard ceiling on total added + removed entries in one `DataComponentPatch`.
pub const MAX_PATCH_COMPONENTS: usize = 128;
/// Hard ceiling on recursive `ItemStack` nesting depth (root counts as 1).
pub const MAX_NESTING_DEPTH: usize = 8;
/// Hard ceiling on total `ItemStack` nodes decoded or encoded in one operation.
pub const MAX_TOTAL_STACKS: usize = 512;
/// Hard ceiling on slots in `minecraft:container` or `ContainerSetContent`.
pub const MAX_CONTAINER_SLOTS: usize = 256;
/// Hard ceiling on `changed_slots` in `ServerboundContainerClickPacket`.
pub const MAX_CLICK_CHANGED_SLOTS: usize = 128;
/// Hard ceiling on lines in `minecraft:lore`.
pub const MAX_LORE_LINES: usize = 256;
/// Hard ceiling on pages in `minecraft:writable_book_content`.
pub const MAX_WRITABLE_BOOK_PAGES: usize = 100;
/// Hard ceiling on UTF-16 code units in a writable book page (`Utf8String`, up to 3,072 UTF-8 bytes).
pub const MAX_WRITABLE_BOOK_PAGE_CHARS: usize = 1_024;
/// Hard ceiling on UTF-16 code units in a written book title (`Utf8String`, up to 96 UTF-8 bytes).
pub const MAX_WRITTEN_BOOK_TITLE_CHARS: usize = 32;
/// Hard ceiling on bytes in a profile username.
pub const MAX_PROFILE_NAME_BYTES: usize = 16;
/// Hard ceiling on firework explosions in `minecraft:fireworks`.
pub const MAX_FIREWORK_EXPLOSIONS: usize = 256;
/// Hard ceiling on elements in component lists (enchantments, effects, rules, etc.).
pub const MAX_LIST_ELEMENTS: usize = 256;
/// Hard ceiling on `MobEffectInstance` hidden-effect recursion depth.
pub const MAX_HIDDEN_EFFECT_DEPTH: usize = 8;
/// Hard ceiling on UTF-8 byte length of plain component strings (property names/values).
pub const MAX_COMPONENT_STRING_BYTES: usize = 1_024;
/// Hard ceiling on a custom component opaque payload stored in [`CustomComponentValue`].
pub const MAX_CUSTOM_COMPONENT_BYTES: usize = 16_384;

/// Hard ceiling on network NBT recursion depth (root counts as 1).
pub const MAX_NBT_DEPTH: usize = 32;
/// Hard ceiling on total network NBT nodes in one NBT value.
pub const MAX_NBT_NODES: usize = 4_096;
/// Hard ceiling on elements in one network NBT list or primitive array.
pub const MAX_NBT_COLLECTION_LEN: usize = 4_096;
/// Hard ceiling on modified-UTF-8 bytes in one network NBT string.
pub const MAX_NBT_STRING_BYTES: usize = 8_192;
/// Hard ceiling on total modified-UTF-8 string bytes across one network NBT value.
pub const MAX_NBT_TOTAL_STRING_BYTES: usize = 16_384;

/// Local safety bounds for item stack and data component translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemCodecLimits {
    pub max_packet_bytes: usize,
    pub max_stack_count: i32,
    pub max_patch_components: usize,
    pub max_nesting_depth: usize,
    pub max_total_stacks: usize,
    pub max_container_slots: usize,
    pub max_list_elements: usize,
    /// Whether the 6 vanilla MC 1.21.1 `persistent`-only components
    /// ([`PERSISTENT_ONLY_DATA_COMPONENTS`]) are permitted on network wire
    /// `DataComponentPatch` codecs. Defaults to `false` (fail closed) because
    /// vanilla MC 1.21.1 does not register `.networkSynchronized(...)` on them.
    pub allow_persistent_only_wire_components: bool,
}

impl Default for ItemCodecLimits {
    fn default() -> Self {
        Self {
            max_packet_bytes: MAX_ITEM_PACKET_BYTES,
            max_stack_count: MAX_STACK_COUNT,
            max_patch_components: MAX_PATCH_COMPONENTS,
            max_nesting_depth: MAX_NESTING_DEPTH,
            max_total_stacks: MAX_TOTAL_STACKS,
            max_container_slots: MAX_CONTAINER_SLOTS,
            max_list_elements: MAX_LIST_ELEMENTS,
            allow_persistent_only_wire_components: false,
        }
    }
}

impl ItemCodecLimits {
    /// Validate that all configured limits are non-zero and within hard ceilings.
    pub fn validate(&self) -> Result<()> {
        if self.max_packet_bytes == 0 || self.max_packet_bytes > MAX_ITEM_PACKET_BYTES {
            return Err(Error::Limit("item max_packet_bytes out of bounds"));
        }
        if self.max_stack_count <= 0 || self.max_stack_count > MAX_STACK_COUNT {
            return Err(Error::Limit("item max_stack_count out of bounds"));
        }
        if self.max_patch_components == 0 || self.max_patch_components > MAX_PATCH_COMPONENTS {
            return Err(Error::Limit("item max_patch_components out of bounds"));
        }
        if self.max_nesting_depth == 0 || self.max_nesting_depth > MAX_NESTING_DEPTH {
            return Err(Error::Limit("item max_nesting_depth out of bounds"));
        }
        if self.max_total_stacks == 0 || self.max_total_stacks > MAX_TOTAL_STACKS {
            return Err(Error::Limit("item max_total_stacks out of bounds"));
        }
        if self.max_container_slots == 0 || self.max_container_slots > MAX_CONTAINER_SLOTS {
            return Err(Error::Limit("item max_container_slots out of bounds"));
        }
        if self.max_list_elements == 0 || self.max_list_elements > MAX_LIST_ELEMENTS {
            return Err(Error::Limit("item max_list_elements out of bounds"));
        }
        Ok(())
    }
}

/// Verified local registry entry reference produced by inbound translation and
/// consumed by outbound translation.
///
/// Carrying both `local_id` and canonical `id` prevents silent ID confusion:
/// outbound encoding resolves `local_id` through the active published outbound
/// table and verifies that the canonical identifier matches `id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalRegistryRef {
    pub local_id: u32,
    pub id: Id,
}

impl LocalRegistryRef {
    pub fn new(local_id: u32, id: Id) -> Self {
        Self { local_id, id }
    }

    pub fn parse(local_id: u32, id: &str) -> Result<Self> {
        Ok(Self {
            local_id,
            id: Id::parse(id)?,
        })
    }

    fn from_entry(entry: &TranslatedEntry) -> Self {
        Self {
            local_id: entry.local_id,
            id: entry.id.clone(),
        }
    }
}

/// Thread-safe handle wrapping [`PacketPathEndpoint`] that implements
/// [`ContentPacketPathConsumer`].
///
/// Register a clone of this handle with
/// [`crate::content_transaction::ContentTransactionHost`] and retain another
/// clone inside [`ItemSemanticTranslator`] so two-phase commits, rollbacks,
/// lifetime rotations, and epoch revocations atomically control live item
/// translation without stale copies.
#[derive(Debug, Clone)]
pub struct ItemEndpointHandle {
    path: PacketPath,
    inner: Arc<Mutex<PacketPathEndpoint>>,
}

impl ItemEndpointHandle {
    pub fn new(path: PacketPath) -> Self {
        let endpoint = PacketPathEndpoint::new(path.clone());
        Self {
            path,
            inner: Arc::new(Mutex::new(endpoint)),
        }
    }

    pub fn path(&self) -> &PacketPath {
        &self.path
    }

    /// Translate an inbound server numeric ID using the currently active table,
    /// failing closed on wrong direction, unpublished state, stale epoch,
    /// mismatched lifetime, or poisoned lock.
    pub fn translate_inbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<TranslatedEntry> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        guard
            .translate_inbound(expected_epoch, expected_lifetime, server_id)
            .cloned()
    }

    /// Translate an outbound local numeric ID using the currently active table,
    /// failing closed on wrong direction, unpublished state, stale epoch,
    /// mismatched lifetime, or poisoned lock.
    pub fn translate_outbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        local_id: u32,
    ) -> Result<TranslatedEntry> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        guard
            .translate_outbound(expected_epoch, expected_lifetime, local_id)
            .cloned()
    }

    pub(crate) fn translate_inbound_for_publication(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        expected_publication_id: u64,
        server_id: i32,
    ) -> Result<TranslatedEntry> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        let active = guard.raw_active_table().ok_or(Error::State(
            "item translator endpoint is not active or has been revoked",
        ))?;
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "item translator endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        if active.publication_id() != expected_publication_id {
            return Err(Error::State(
                "item translator endpoint publication changed mid-packet",
            ));
        }
        guard
            .translate_inbound(expected_epoch, expected_lifetime, server_id)
            .cloned()
    }

    pub(crate) fn translate_outbound_for_publication(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        expected_publication_id: u64,
        local_id: u32,
    ) -> Result<TranslatedEntry> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        let active = guard.raw_active_table().ok_or(Error::State(
            "item translator endpoint is not active or has been revoked",
        ))?;
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "item translator endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        if active.publication_id() != expected_publication_id {
            return Err(Error::State(
                "item translator endpoint publication changed mid-packet",
            ));
        }
        guard
            .translate_outbound(expected_epoch, expected_lifetime, local_id)
            .cloned()
    }

    pub(crate) fn active_publication_id(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
    ) -> Result<u64> {
        self.active_publication_id_if_active(expected_epoch, expected_lifetime)?
            .ok_or(Error::State(
                "item translator endpoint is not active or has been revoked",
            ))
    }

    pub(crate) fn active_publication_id_if_active(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
    ) -> Result<Option<u64>> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        let Some(active) = guard.raw_active_table() else {
            return Ok(None);
        };
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "item translator endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        Ok(Some(active.publication_id()))
    }

    pub fn active_epoch(&self) -> Option<u64> {
        self.inner
            .lock()
            .ok()
            .and_then(|guard| guard.active_epoch())
    }

    pub fn has_staged(&self) -> bool {
        self.inner
            .lock()
            .map(|guard| guard.has_staged())
            .unwrap_or(false)
    }
}

impl ContentPacketPathConsumer for ItemEndpointHandle {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        guard.stage(epoch, table)
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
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
        ItemEndpointHandle::active_epoch(self)
    }

    fn has_staged(&self) -> bool {
        ItemEndpointHandle::has_staged(self)
    }

    fn verify_clean_state(&self) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        if guard.active_epoch().is_none() && !guard.has_staged() {
            guard.prune_settled_backups();
        }
        guard.verify_clean_state()
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        guard.verify_activated(epoch, publication_id)
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("item endpoint lock poisoned"))?;
        guard.verify_finalized(epoch, publication_id)
    }

    fn is_builtin_endpoint(&self) -> bool {
        true
    }

    fn builtin_publication_lock(
        &self,
    ) -> Option<crate::content_transaction::BuiltinPublicationLock<'_>> {
        Some(crate::content_transaction::BuiltinPublicationLock::packet_path(self.inner.as_ref()))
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

/// Java modified-UTF-8 string carried inside network NBT.
///
/// Preserves exact wire bytes and decoded UTF-16 code units (including lone
/// surrogates and non-canonical modified-UTF-8 sequences accepted by Java) for
/// lossless round-trips without display-time lossy conversion.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemNbtString {
    modified_utf8: Vec<u8>,
    utf16: Vec<u16>,
}

impl ItemNbtString {
    /// Construct an NBT string from standard Rust UTF-8 text, encoding it as
    /// Java modified-UTF-8 (including supplementary planes as surrogate pairs
    /// and NUL as `0xC0 0x80`).
    pub fn from_utf8(s: &str) -> Result<Self> {
        let mut modified_utf8 = Vec::with_capacity(s.len());
        let mut utf16 = Vec::with_capacity(s.len());
        for unit in s.encode_utf16() {
            utf16.push(unit);
            if (0x0001..=0x007F).contains(&unit) {
                modified_utf8.push(unit as u8);
            } else if unit <= 0x07FF {
                modified_utf8.push(0xC0 | ((unit >> 6) as u8 & 0x1F));
                modified_utf8.push(0x80 | (unit as u8 & 0x3F));
            } else {
                modified_utf8.push(0xE0 | ((unit >> 12) as u8 & 0x0F));
                modified_utf8.push(0x80 | ((unit >> 6) as u8 & 0x3F));
                modified_utf8.push(0x80 | (unit as u8 & 0x3F));
            }
            if modified_utf8.len() > MAX_NBT_STRING_BYTES || modified_utf8.len() > u16::MAX as usize
            {
                return Err(Error::Limit("item NBT string"));
            }
        }
        Ok(Self {
            modified_utf8,
            utf16,
        })
    }

    /// Decode Java modified-UTF-8 bytes into an [`ItemNbtString`].
    pub fn from_modified_utf8(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_NBT_STRING_BYTES || bytes.len() > u16::MAX as usize {
            return Err(Error::Limit("item NBT string"));
        }
        let utf16 = decode_modified_utf8(&bytes)?;
        Ok(Self {
            modified_utf8: bytes,
            utf16,
        })
    }

    pub fn modified_utf8(&self) -> &[u8] {
        &self.modified_utf8
    }

    pub fn utf16(&self) -> &[u16] {
        &self.utf16
    }

    /// Return standard UTF-8 string if the UTF-16 units contain no lone surrogates.
    pub fn to_utf8_string(&self) -> Option<String> {
        String::from_utf16(&self.utf16).ok()
    }
}

/// Bounded lossless MC 1.21.1 network NBT value.
///
/// Preserves exact IEEE-754 float/double bit patterns and compound field order,
/// while rejecting duplicate UTF-16 compound keys and enforcing strict local
/// depth/node/string/collection bounds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ItemNbt {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    FloatBits(u32),
    DoubleBits(u64),
    ByteArray(Vec<i8>),
    String(ItemNbtString),
    List {
        element_type: u8,
        values: Vec<ItemNbt>,
    },
    Compound(Vec<(ItemNbtString, ItemNbt)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl ItemNbt {
    /// Return the wire NBT tag type byte (`1..=12`).
    pub fn tag_type(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::FloatBits(_) => 5,
            Self::DoubleBits(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List { .. } => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    /// Validate that this NBT value is a valid MC 1.21.1 text component envelope
    /// (`String`, `Compound`, or non-empty `List` of valid envelopes).
    pub fn validate_text_component_envelope(&self) -> Result<()> {
        validate_text_component_envelope_with(self, 1)
    }
}

fn validate_text_component_envelope_with(value: &ItemNbt, depth: usize) -> Result<()> {
    if depth > MAX_NBT_DEPTH {
        return Err(Error::Limit("item text component depth"));
    }
    match value {
        ItemNbt::String(_) | ItemNbt::Compound(_) => Ok(()),
        ItemNbt::List { values, .. } if !values.is_empty() => {
            for item in values {
                validate_text_component_envelope_with(item, depth + 1)?;
            }
            Ok(())
        }
        _ => Err(Error::Invalid("item text component NBT envelope")),
    }
}

/// Item rarity (`net.minecraft.world.item.Rarity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum ItemRarity {
    Common = 0,
    Uncommon = 1,
    Rare = 2,
    Epic = 3,
}

impl ItemRarity {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Common),
            1 => Ok(Self::Uncommon),
            2 => Ok(Self::Rare),
            3 => Ok(Self::Epic),
            _ => Err(Error::Invalid("item rarity ordinal")),
        }
    }
}

/// Attribute modifier operation (`AttributeModifier.Operation`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum AttributeOperation {
    AddValue = 0,
    AddMultipliedBase = 1,
    AddMultipliedTotal = 2,
}

impl AttributeOperation {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::AddValue),
            1 => Ok(Self::AddMultipliedBase),
            2 => Ok(Self::AddMultipliedTotal),
            _ => Err(Error::Invalid("attribute operation ordinal")),
        }
    }
}

/// Equipment slot group (`EquipmentSlotGroup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum EquipmentSlotGroup {
    Any = 0,
    MainHand = 1,
    OffHand = 2,
    Hand = 3,
    Feet = 4,
    Legs = 5,
    Chest = 6,
    Head = 7,
    Armor = 8,
    Body = 9,
}

impl EquipmentSlotGroup {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Any),
            1 => Ok(Self::MainHand),
            2 => Ok(Self::OffHand),
            3 => Ok(Self::Hand),
            4 => Ok(Self::Feet),
            5 => Ok(Self::Legs),
            6 => Ok(Self::Chest),
            7 => Ok(Self::Head),
            8 => Ok(Self::Armor),
            9 => Ok(Self::Body),
            _ => Err(Error::Invalid("equipment slot group ordinal")),
        }
    }
}

/// Registry-backed holder set (`HolderSet<T>` wire format in MC 1.21.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HolderSet {
    /// Wire `0` followed by tag `ResourceLocation`.
    Tag(Id),
    /// Wire `entries.len() + 1` followed by `entries.len()` registry IDs.
    Direct(Vec<LocalRegistryRef>),
}

/// Enchantment level map (`ItemEnchantments`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnchantmentMap {
    pub entries: Vec<(LocalRegistryRef, i32)>,
    pub show_in_tooltip: bool,
}

/// Mob effect detail record (`MobEffectInstance.Details`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MobEffectDetails {
    pub amplifier: i32,
    /// Duration in ticks, or `-1` for infinite duration.
    pub duration: i32,
    pub ambient: bool,
    pub show_particles: bool,
    pub show_icon: bool,
    pub hidden_effect: Option<Box<MobEffectDetails>>,
}

/// Mob effect instance (`MobEffectInstance`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MobEffectInstance {
    pub effect: LocalRegistryRef,
    pub details: MobEffectDetails,
}

/// Possible food effect (`FoodProperties.PossibleEffect`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PossibleEffect {
    pub effect: MobEffectInstance,
    /// IEEE-754 bits for finite probability in `0.0..=1.0`.
    pub probability_bits: u32,
}

/// Food component (`minecraft:food` / `FoodProperties`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FoodProperties {
    pub nutrition: i32,
    /// IEEE-754 bits for finite saturation float.
    pub saturation_bits: u32,
    pub can_always_eat: bool,
    /// IEEE-754 bits for finite non-negative eat duration in seconds.
    pub eat_seconds_bits: u32,
    /// Optional nested item stack returned after consuming (e.g., bowl/bottle).
    pub using_converts_to: Option<Box<NonEmptyItemStack>>,
    pub effects: Vec<PossibleEffect>,
}

/// Potion contents (`minecraft:potion_contents` / `PotionContents`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PotionContents {
    pub potion: Option<LocalRegistryRef>,
    pub custom_color: Option<i32>,
    pub custom_effects: Vec<MobEffectInstance>,
}

/// Single attribute modifier entry (`ItemAttributeModifiers.Entry`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AttributeModifierEntry {
    pub attribute: LocalRegistryRef,
    pub modifier_id: Id,
    /// IEEE-754 bits for finite f64 amount.
    pub amount_bits: u64,
    pub operation: AttributeOperation,
    pub slot_group: EquipmentSlotGroup,
}

/// Attribute modifiers component (`minecraft:attribute_modifiers`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ItemAttributeModifiers {
    pub modifiers: Vec<AttributeModifierEntry>,
    pub show_in_tooltip: bool,
}

/// Block state property matcher (`StatePropertiesPredicate.PropertyMatcher`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StatePropertyMatcher {
    Exact {
        name: String,
        value: String,
    },
    Ranged {
        name: String,
        min: Option<String>,
        max: Option<String>,
    },
}

/// Block predicate (`BlockPredicate`) used by `can_place_on` and `can_break`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockPredicate {
    pub blocks: Option<HolderSet>,
    pub properties: Option<Vec<StatePropertyMatcher>>,
    pub nbt: Option<Vec<(ItemNbtString, ItemNbt)>>,
}

/// Adventure mode predicate (`minecraft:can_place_on`, `minecraft:can_break`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AdventureModePredicate {
    pub predicates: Vec<BlockPredicate>,
    pub show_in_tooltip: bool,
}

/// Tool mining rule (`Tool.Rule`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ToolRule {
    pub blocks: HolderSet,
    /// IEEE-754 bits for optional finite positive speed.
    pub speed_bits: Option<u32>,
    pub correct_for_drops: Option<bool>,
}

/// Tool properties component (`minecraft:tool` / `Tool`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ToolProperties {
    pub rules: Vec<ToolRule>,
    /// IEEE-754 bits for finite default mining speed.
    pub default_mining_speed_bits: u32,
    pub damage_per_block: i32,
}

/// Map post-processing stage (`minecraft:map_post_processing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum MapPostProcessing {
    Lock = 0,
    Scale = 1,
}

impl MapPostProcessing {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Lock),
            1 => Ok(Self::Scale),
            _ => Err(Error::Invalid("map_post_processing ordinal")),
        }
    }
}

/// Dye color (`net.minecraft.world.item.DyeColor`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum DyeColor {
    White = 0,
    Orange = 1,
    Magenta = 2,
    LightBlue = 3,
    Yellow = 4,
    Lime = 5,
    Pink = 6,
    Gray = 7,
    LightGray = 8,
    Cyan = 9,
    Purple = 10,
    Blue = 11,
    Brown = 12,
    Green = 13,
    Red = 14,
    Black = 15,
}

impl DyeColor {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::White),
            1 => Ok(Self::Orange),
            2 => Ok(Self::Magenta),
            3 => Ok(Self::LightBlue),
            4 => Ok(Self::Yellow),
            5 => Ok(Self::Lime),
            6 => Ok(Self::Pink),
            7 => Ok(Self::Gray),
            8 => Ok(Self::LightGray),
            9 => Ok(Self::Cyan),
            10 => Ok(Self::Purple),
            11 => Ok(Self::Blue),
            12 => Ok(Self::Brown),
            13 => Ok(Self::Green),
            14 => Ok(Self::Red),
            15 => Ok(Self::Black),
            _ => Err(Error::Invalid("dye color ordinal")),
        }
    }
}

/// Firework explosion shape (`FireworkExplosion.Shape`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum FireworkShape {
    SmallBall = 0,
    LargeBall = 1,
    Star = 2,
    Creeper = 3,
    Burst = 4,
}

impl FireworkShape {
    fn from_ordinal(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::SmallBall),
            1 => Ok(Self::LargeBall),
            2 => Ok(Self::Star),
            3 => Ok(Self::Creeper),
            4 => Ok(Self::Burst),
            _ => Err(Error::Invalid("firework shape ordinal")),
        }
    }
}

/// Registry-backed holder (`ByteBufCodecs.holder`) carrying either an inline
/// definition (wire `0`) or a registry reference (wire `id + 1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HolderOrInline<T> {
    Reference(LocalRegistryRef),
    Inline(T),
}

/// MC 1.21.1 `EitherHolder<T>` (`bool` `true` -> direct holder, `false` -> key `Id`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EitherHolder<T> {
    Direct(HolderOrInline<T>),
    Key(Id),
}

/// Inline sound event (`SoundEvent.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineSoundEvent {
    pub location: Id,
    /// Optional fixed attenuation range (`f32` IEEE-754 bits).
    pub fixed_range_bits: Option<u32>,
}

/// Suspicious stew effect entry (`SuspiciousStewEffects.Entry`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SuspiciousStewEffect {
    pub effect: LocalRegistryRef,
    pub duration: i32,
}

/// Filterable plain text (`Filterable<String>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilterableText {
    pub raw: String,
    pub filtered: Option<String>,
}

/// Filterable text component (`Filterable<Component>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FilterableComponent {
    pub raw: ItemNbt,
    pub filtered: Option<ItemNbt>,
}

/// Writable book content (`minecraft:writable_book_content`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WritableBookContent {
    pub pages: Vec<FilterableText>,
}

/// Written book content (`minecraft:written_book_content`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WrittenBookContent {
    pub title: FilterableText,
    pub author: String,
    pub generation: i32,
    pub pages: Vec<FilterableComponent>,
    pub resolved: bool,
}

/// Inline armor trim material (`TrimMaterial.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineTrimMaterial {
    pub asset_name: String,
    pub ingredient: LocalRegistryRef,
    pub item_model_index_bits: u32,
    pub override_armor_materials: Vec<(LocalRegistryRef, String)>,
    pub description: ItemNbt,
}

/// Inline armor trim pattern (`TrimPattern.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineTrimPattern {
    pub asset_id: Id,
    pub template_item: LocalRegistryRef,
    pub description: ItemNbt,
    pub decal: bool,
}

/// Armor trim component (`minecraft:trim`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ArmorTrim {
    pub material: HolderOrInline<InlineTrimMaterial>,
    pub pattern: HolderOrInline<InlineTrimPattern>,
    pub show_in_tooltip: bool,
}

/// Inline goat horn instrument (`Instrument.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineInstrument {
    pub sound_event: HolderOrInline<InlineSoundEvent>,
    pub use_duration: i32,
    pub range_bits: u32,
}

/// Inline jukebox song (`JukeboxSong.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineJukeboxSong {
    pub sound_event: HolderOrInline<InlineSoundEvent>,
    pub description: ItemNbt,
    pub length_in_seconds_bits: u32,
    pub comparator_output: i32,
}

/// Jukebox playable component (`minecraft:jukebox_playable`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JukeboxPlayable {
    pub song: EitherHolder<InlineJukeboxSong>,
    pub show_in_tooltip: bool,
}

/// Global block position (`GlobalPos`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GlobalPos {
    pub dimension: Id,
    pub packed_pos: i64,
}

/// Lodestone tracker component (`minecraft:lodestone_tracker`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LodestoneTracker {
    pub target: Option<GlobalPos>,
    pub tracked: bool,
}

/// Firework explosion (`minecraft:firework_explosion` / `FireworkExplosion`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FireworkExplosion {
    pub shape: FireworkShape,
    pub colors: Vec<i32>,
    pub fade_colors: Vec<i32>,
    pub has_trail: bool,
    pub has_twinkle: bool,
}

/// Fireworks component (`minecraft:fireworks`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fireworks {
    pub flight_duration: i32,
    pub explosions: Vec<FireworkExplosion>,
}

/// Signed/unsigned profile property in `minecraft:profile`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProfileProperty {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

/// Resolvable player profile (`minecraft:profile`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResolvableProfile {
    pub name: Option<String>,
    pub id: Option<[u8; 16]>,
    pub properties: Vec<ProfileProperty>,
}

/// Inline banner pattern (`BannerPattern.DIRECT_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InlineBannerPattern {
    pub asset_id: Id,
    pub translation_key: String,
}

/// Banner pattern layer (`BannerPatternLayers.Layer`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BannerPatternLayer {
    pub pattern: HolderOrInline<InlineBannerPattern>,
    pub color: DyeColor,
}

/// Beehive occupant (`BeehiveBlockEntity.Occupant`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BeeOccupant {
    pub entity_data: Vec<(ItemNbtString, ItemNbt)>,
    pub ticks_in_hive: i32,
    pub min_ticks_in_hive: i32,
}

/// Host-registered custom (modded) data component payload.
///
/// Only constructed when a matching [`CustomComponentCodec`] is explicitly
/// registered on the translator; unknown components always fail closed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CustomComponentValue {
    /// Canonical component identifier (must match `DataComponentEntry::component_type.id`).
    pub component_id: Id,
    /// Local translated payload bytes owned by the registered semantic codec.
    pub local_payload: Vec<u8>,
    /// Nested item stacks translated under the active shared stack/depth budget.
    pub nested_stacks: Vec<ItemStack>,
    /// Lossless network NBT values decoded under the active shared NBT budget.
    pub nbt_payloads: Vec<ItemNbt>,
    /// Registry holder sets translated through the active epoch/lifetime tables.
    pub holder_sets: Vec<HolderSet>,
}

impl CustomComponentValue {
    /// Construct a custom component value carrying only `local_payload`.
    pub fn new(component_id: Id, local_payload: Vec<u8>) -> Self {
        Self {
            component_id,
            local_payload,
            nested_stacks: Vec::new(),
            nbt_payloads: Vec::new(),
            holder_sets: Vec::new(),
        }
    }
}

/// Typed semantic value of a MC 1.21.1 / NeoForge 21.1.248 item data component.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DataComponentValue {
    CustomData(Vec<(ItemNbtString, ItemNbt)>),
    MaxStackSize(i32),
    MaxDamage(i32),
    Damage(i32),
    Unbreakable { show_in_tooltip: bool },
    CustomName(ItemNbt),
    ItemName(ItemNbt),
    Lore(Vec<ItemNbt>),
    Rarity(ItemRarity),
    Enchantments(EnchantmentMap),
    StoredEnchantments(EnchantmentMap),
    CanPlaceOn(AdventureModePredicate),
    CanBreak(AdventureModePredicate),
    AttributeModifiers(ItemAttributeModifiers),
    CustomModelData(i32),
    HideAdditionalTooltip,
    HideTooltip,
    RepairCost(i32),
    CreativeSlotLock,
    EnchantmentGlintOverride(bool),
    IntangibleProjectile,
    Food(FoodProperties),
    FireResistant,
    Tool(ToolProperties),
    DyedColor { rgb: i32, show_in_tooltip: bool },
    MapColor(i32),
    MapId(i32),
    MapDecorations(Vec<(ItemNbtString, ItemNbt)>),
    MapPostProcessing(MapPostProcessing),
    ChargedProjectiles(Vec<NonEmptyItemStack>),
    BundleContents(Vec<NonEmptyItemStack>),
    PotionContents(PotionContents),
    SuspiciousStewEffects(Vec<SuspiciousStewEffect>),
    WritableBookContent(WritableBookContent),
    WrittenBookContent(WrittenBookContent),
    Trim(ArmorTrim),
    DebugStickState(Vec<(ItemNbtString, ItemNbt)>),
    EntityData(Vec<(ItemNbtString, ItemNbt)>),
    BucketEntityData(Vec<(ItemNbtString, ItemNbt)>),
    BlockEntityData(Vec<(ItemNbtString, ItemNbt)>),
    Instrument(HolderOrInline<InlineInstrument>),
    OminousBottleAmplifier(i32),
    JukeboxPlayable(JukeboxPlayable),
    Recipes(Vec<Id>),
    LodestoneTracker(LodestoneTracker),
    FireworkExplosion(FireworkExplosion),
    Fireworks(Fireworks),
    Profile(ResolvableProfile),
    NoteBlockSound(Id),
    BannerPatterns(Vec<BannerPatternLayer>),
    BaseColor(DyeColor),
    PotDecorations(Vec<LocalRegistryRef>),
    Container(Vec<ItemStack>),
    BlockState(Vec<(String, String)>),
    Bees(Vec<BeeOccupant>),
    Lock(ItemNbtString),
    ContainerLoot(Vec<(ItemNbtString, ItemNbt)>),
    Custom(CustomComponentValue),
}

impl DataComponentValue {
    /// Canonical component type ID expected for this value variant.
    pub fn expected_component_id(&self) -> &str {
        match self {
            Self::CustomData(_) => "minecraft:custom_data",
            Self::MaxStackSize(_) => "minecraft:max_stack_size",
            Self::MaxDamage(_) => "minecraft:max_damage",
            Self::Damage(_) => "minecraft:damage",
            Self::Unbreakable { .. } => "minecraft:unbreakable",
            Self::CustomName(_) => "minecraft:custom_name",
            Self::ItemName(_) => "minecraft:item_name",
            Self::Lore(_) => "minecraft:lore",
            Self::Rarity(_) => "minecraft:rarity",
            Self::Enchantments(_) => "minecraft:enchantments",
            Self::StoredEnchantments(_) => "minecraft:stored_enchantments",
            Self::CanPlaceOn(_) => "minecraft:can_place_on",
            Self::CanBreak(_) => "minecraft:can_break",
            Self::AttributeModifiers(_) => "minecraft:attribute_modifiers",
            Self::CustomModelData(_) => "minecraft:custom_model_data",
            Self::HideAdditionalTooltip => "minecraft:hide_additional_tooltip",
            Self::HideTooltip => "minecraft:hide_tooltip",
            Self::RepairCost(_) => "minecraft:repair_cost",
            Self::CreativeSlotLock => "minecraft:creative_slot_lock",
            Self::EnchantmentGlintOverride(_) => "minecraft:enchantment_glint_override",
            Self::IntangibleProjectile => "minecraft:intangible_projectile",
            Self::Food(_) => "minecraft:food",
            Self::FireResistant => "minecraft:fire_resistant",
            Self::Tool(_) => "minecraft:tool",
            Self::DyedColor { .. } => "minecraft:dyed_color",
            Self::MapColor(_) => "minecraft:map_color",
            Self::MapId(_) => "minecraft:map_id",
            Self::MapDecorations(_) => "minecraft:map_decorations",
            Self::MapPostProcessing(_) => "minecraft:map_post_processing",
            Self::ChargedProjectiles(_) => "minecraft:charged_projectiles",
            Self::BundleContents(_) => "minecraft:bundle_contents",
            Self::PotionContents(_) => "minecraft:potion_contents",
            Self::SuspiciousStewEffects(_) => "minecraft:suspicious_stew_effects",
            Self::WritableBookContent(_) => "minecraft:writable_book_content",
            Self::WrittenBookContent(_) => "minecraft:written_book_content",
            Self::Trim(_) => "minecraft:trim",
            Self::DebugStickState(_) => "minecraft:debug_stick_state",
            Self::EntityData(_) => "minecraft:entity_data",
            Self::BucketEntityData(_) => "minecraft:bucket_entity_data",
            Self::BlockEntityData(_) => "minecraft:block_entity_data",
            Self::Instrument(_) => "minecraft:instrument",
            Self::OminousBottleAmplifier(_) => "minecraft:ominous_bottle_amplifier",
            Self::JukeboxPlayable(_) => "minecraft:jukebox_playable",
            Self::Recipes(_) => "minecraft:recipes",
            Self::LodestoneTracker(_) => "minecraft:lodestone_tracker",
            Self::FireworkExplosion(_) => "minecraft:firework_explosion",
            Self::Fireworks(_) => "minecraft:fireworks",
            Self::Profile(_) => "minecraft:profile",
            Self::NoteBlockSound(_) => "minecraft:note_block_sound",
            Self::BannerPatterns(_) => "minecraft:banner_patterns",
            Self::BaseColor(_) => "minecraft:base_color",
            Self::PotDecorations(_) => "minecraft:pot_decorations",
            Self::Container(_) => "minecraft:container",
            Self::BlockState(_) => "minecraft:block_state",
            Self::Bees(_) => "minecraft:bees",
            Self::Lock(_) => "minecraft:lock",
            Self::ContainerLoot(_) => "minecraft:container_loot",
            Self::Custom(c) => c.component_id.as_str(),
        }
    }
}

/// All 57 built-in MC 1.21.1 `BuiltInRegistries.DATA_COMPONENT_TYPE` components
/// with bidirectional wire codecs (51 `networkSynchronized` stream codecs plus
/// the 6 `persistent`-only NBT-backed codecs via `fromCodecWithRegistries`).
pub const BUILTIN_DATA_COMPONENTS: &[&str] = &[
    "minecraft:custom_data",
    "minecraft:max_stack_size",
    "minecraft:max_damage",
    "minecraft:damage",
    "minecraft:unbreakable",
    "minecraft:custom_name",
    "minecraft:item_name",
    "minecraft:lore",
    "minecraft:rarity",
    "minecraft:enchantments",
    "minecraft:can_place_on",
    "minecraft:can_break",
    "minecraft:attribute_modifiers",
    "minecraft:custom_model_data",
    "minecraft:hide_additional_tooltip",
    "minecraft:hide_tooltip",
    "minecraft:repair_cost",
    "minecraft:creative_slot_lock",
    "minecraft:enchantment_glint_override",
    "minecraft:intangible_projectile",
    "minecraft:food",
    "minecraft:fire_resistant",
    "minecraft:tool",
    "minecraft:stored_enchantments",
    "minecraft:dyed_color",
    "minecraft:map_color",
    "minecraft:map_id",
    "minecraft:map_decorations",
    "minecraft:map_post_processing",
    "minecraft:charged_projectiles",
    "minecraft:bundle_contents",
    "minecraft:potion_contents",
    "minecraft:suspicious_stew_effects",
    "minecraft:writable_book_content",
    "minecraft:written_book_content",
    "minecraft:trim",
    "minecraft:debug_stick_state",
    "minecraft:entity_data",
    "minecraft:bucket_entity_data",
    "minecraft:block_entity_data",
    "minecraft:instrument",
    "minecraft:ominous_bottle_amplifier",
    "minecraft:jukebox_playable",
    "minecraft:recipes",
    "minecraft:lodestone_tracker",
    "minecraft:firework_explosion",
    "minecraft:fireworks",
    "minecraft:profile",
    "minecraft:note_block_sound",
    "minecraft:banner_patterns",
    "minecraft:base_color",
    "minecraft:pot_decorations",
    "minecraft:container",
    "minecraft:block_state",
    "minecraft:bees",
    "minecraft:lock",
    "minecraft:container_loot",
];

/// The 6 built-in MC 1.21.1 `DataComponentType` entries that are `persistent`-only
/// (do not register `.networkSynchronized(...)` in vanilla `DataComponents`).
///
/// By default ([`ItemCodecLimits::allow_persistent_only_wire_components`] == `false`),
/// these are rejected on `DataComponentPatch` wire decode and encode so live play
/// callers cannot emit components that vanilla MC 1.21.1 / NeoForge 21.1.248
/// cannot stream-decode.
pub const PERSISTENT_ONLY_DATA_COMPONENTS: &[&str] = &[
    "minecraft:intangible_projectile",
    "minecraft:map_decorations",
    "minecraft:debug_stick_state",
    "minecraft:recipes",
    "minecraft:lock",
    "minecraft:container_loot",
];

/// Returns `true` if `id` is one of the 6 vanilla MC 1.21.1 `persistent`-only
/// data component types.
pub fn is_persistent_only_data_component(id: &str) -> bool {
    PERSISTENT_ONLY_DATA_COMPONENTS.contains(&id)
}

/// Returns `true` if `id` is one of the 51 built-in MC 1.21.1 `networkSynchronized`
/// data component types.
pub fn is_network_synchronized_builtin_component(id: &str) -> bool {
    BUILTIN_DATA_COMPONENTS.contains(&id) && !is_persistent_only_data_component(id)
}

/// One added entry in a [`DataComponentPatch`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DataComponentEntry {
    pub component_type: LocalRegistryRef,
    pub value: DataComponentValue,
}

/// MC 1.21.1 `DataComponentPatch` (added components + removed component types).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct DataComponentPatch {
    pub added: Vec<DataComponentEntry>,
    pub removed: Vec<LocalRegistryRef>,
}

/// Non-empty MC 1.21.1 `ItemStack` (`count >= 1`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NonEmptyItemStack {
    pub count: i32,
    pub item: LocalRegistryRef,
    pub patch: DataComponentPatch,
}

/// Optional MC 1.21.1 `ItemStack` (`ItemStack.OPTIONAL_STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ItemStack {
    Empty,
    NonEmpty(NonEmptyItemStack),
}

impl ItemStack {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }
}

/// Clientbound `minecraft:container_set_slot` packet body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSetSlot {
    pub container_id: i8,
    pub state_id: i32,
    pub slot: i16,
    pub item: ItemStack,
}

/// Clientbound `minecraft:container_set_content` packet body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSetContent {
    pub container_id: u8,
    pub state_id: i32,
    pub items: Vec<ItemStack>,
    pub carried_item: ItemStack,
}

/// Serverbound `minecraft:set_creative_mode_slot` packet body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetCreativeModeSlot {
    pub slot: i16,
    pub item: ItemStack,
}

/// Click type for serverbound `minecraft:container_click` (`ClickType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum ContainerClickType {
    Pickup = 0,
    QuickMove = 1,
    Swap = 2,
    Clone = 3,
    Throw = 4,
    QuickCraft = 5,
    PickupAll = 6,
}

/// Serverbound `minecraft:container_click` packet body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerClick {
    pub container_id: i8,
    pub state_id: i32,
    pub slot_num: i16,
    pub button_num: i8,
    pub click_type: ContainerClickType,
    pub changed_slots: Vec<(i16, ItemStack)>,
    pub carried_item: ItemStack,
}

/// Registry lookup interface passed to [`CustomComponentCodec`] implementations
/// so modded data components can semantically translate nested registry IDs in
/// both directions.
pub trait ItemRegistryLookup {
    fn translate_inbound(&self, registry: &str, server_id: i32) -> Result<LocalRegistryRef>;
    fn translate_outbound(&self, registry: &str, local: &LocalRegistryRef) -> Result<i32>;
}

/// Bounded wire reader exposed to [`CustomComponentCodec::decode_inbound`].
pub struct ComponentWireReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ComponentWireReader<'a> {
    fn new(bytes: &'a [u8], limits: ItemCodecLimits) -> Result<Self> {
        Self::with_max_bytes(bytes, limits.max_packet_bytes)
    }

    pub(crate) fn with_max_bytes(bytes: &'a [u8], max_bytes: usize) -> Result<Self> {
        if bytes.len() > max_bytes {
            return Err(Error::Limit("item wire buffer"));
        }
        Ok(Self { bytes, pos: 0 })
    }

    pub fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    pub fn read_u8(&mut self) -> Result<u8> {
        let b = *self.bytes.get(self.pos).ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    pub fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    pub fn read_bool(&mut self) -> Result<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Invalid("item wire boolean")),
        }
    }

    pub fn read_exact<const N: usize>(&mut self) -> Result<[u8; N]> {
        let end = self.pos.checked_add(N).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        let mut out = [0u8; N];
        out.copy_from_slice(slice);
        self.pos = end;
        Ok(out)
    }

    pub fn read_i16(&mut self) -> Result<i16> {
        Ok(i16::from_be_bytes(self.read_exact::<2>()?))
    }

    pub fn read_i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.read_exact::<4>()?))
    }

    pub fn read_i64(&mut self) -> Result<i64> {
        Ok(i64::from_be_bytes(self.read_exact::<8>()?))
    }

    pub fn read_f32_finite(&mut self) -> Result<u32> {
        let bits = u32::from_be_bytes(self.read_exact::<4>()?);
        if !f32::from_bits(bits).is_finite() {
            return Err(Error::Invalid("non-finite f32 in item component"));
        }
        Ok(bits)
    }

    pub fn read_f64_finite(&mut self) -> Result<u64> {
        let bits = u64::from_be_bytes(self.read_exact::<8>()?);
        if !f64::from_bits(bits).is_finite() {
            return Err(Error::Invalid("non-finite f64 in item component"));
        }
        Ok(bits)
    }

    pub fn read_varint(&mut self) -> Result<i32> {
        let mut out = 0u32;
        for n in 0..5 {
            let b = self.read_u8()?;
            if n == 4 && b & 0xf0 != 0 {
                return Err(Error::VarInt);
            }
            out |= ((b & 0x7f) as u32) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out as i32);
            }
        }
        Err(Error::VarInt)
    }

    pub fn read_count(&mut self, max: usize) -> Result<usize> {
        let n = self.read_varint()?;
        if n < 0 || n as usize > max {
            return Err(Error::Limit("item wire count"));
        }
        Ok(n as usize)
    }

    pub fn read_bytes(&mut self, len: usize) -> Result<Vec<u8>> {
        let end = self.pos.checked_add(len).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(slice.to_vec())
    }

    pub fn read_string(&mut self, max_bytes: usize) -> Result<String> {
        let len = self.read_count(max_bytes)?;
        let end = self.pos.checked_add(len).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        let s = std::str::from_utf8(slice).map_err(|_| Error::Utf8)?;
        self.pos = end;
        Ok(s.to_owned())
    }

    /// Reads a Minecraft `Utf8String` bounded by `max_utf16_units` UTF-16 code
    /// units (allowing up to `max_utf16_units * 3` UTF-8 bytes on the wire).
    pub fn read_mc_string(&mut self, max_utf16_units: usize) -> Result<String> {
        let max_utf8_bytes = max_utf16_units
            .checked_mul(3)
            .ok_or(Error::Limit("item wire string"))?;
        let s = self.read_string(max_utf8_bytes)?;
        if s.encode_utf16().count() > max_utf16_units {
            return Err(Error::Limit("item wire string"));
        }
        Ok(s)
    }

    pub fn read_id(&mut self) -> Result<Id> {
        Id::parse(&self.read_string(MAX_ID)?)
    }

    pub(crate) fn finish(self) -> Result<()> {
        if self.pos != self.bytes.len() {
            Err(Error::Trailing)
        } else {
            Ok(())
        }
    }
}

/// Bounded wire writer exposed to [`CustomComponentCodec::encode_outbound`].
pub struct ComponentWireWriter {
    bytes: Vec<u8>,
    max_bytes: usize,
}

impl ComponentWireWriter {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_bytes,
        }
    }

    pub fn write_u8(&mut self, b: u8) -> Result<()> {
        if self.bytes.len() >= self.max_bytes {
            return Err(Error::Limit("item wire buffer"));
        }
        self.bytes.push(b);
        Ok(())
    }

    pub fn write_i8(&mut self, v: i8) -> Result<()> {
        self.write_u8(v as u8)
    }

    pub fn write_bool(&mut self, v: bool) -> Result<()> {
        self.write_u8(u8::from(v))
    }

    pub fn write_slice(&mut self, slice: &[u8]) -> Result<()> {
        let _ = self
            .bytes
            .len()
            .checked_add(slice.len())
            .filter(|n| *n <= self.max_bytes)
            .ok_or(Error::Limit("item wire buffer"))?;
        self.bytes.extend_from_slice(slice);
        Ok(())
    }

    pub fn write_i16(&mut self, v: i16) -> Result<()> {
        self.write_slice(&v.to_be_bytes())
    }

    pub fn write_i32(&mut self, v: i32) -> Result<()> {
        self.write_slice(&v.to_be_bytes())
    }

    pub fn write_i64(&mut self, v: i64) -> Result<()> {
        self.write_slice(&v.to_be_bytes())
    }

    pub fn write_f32_finite(&mut self, bits: u32) -> Result<()> {
        if !f32::from_bits(bits).is_finite() {
            return Err(Error::Invalid("non-finite f32 in item component"));
        }
        self.write_slice(&bits.to_be_bytes())
    }

    pub fn write_f64_finite(&mut self, bits: u64) -> Result<()> {
        if !f64::from_bits(bits).is_finite() {
            return Err(Error::Invalid("non-finite f64 in item component"));
        }
        self.write_slice(&bits.to_be_bytes())
    }

    pub fn write_varint(&mut self, v: i32) -> Result<()> {
        let mut n = v as u32;
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            self.write_u8(if n == 0 { b } else { b | 0x80 })?;
            if n == 0 {
                return Ok(());
            }
        }
    }

    pub fn write_count(&mut self, n: usize, max: usize) -> Result<()> {
        if n > max {
            return Err(Error::Limit("item wire count"));
        }
        let n_i32 = i32::try_from(n).map_err(|_| Error::Limit("item wire count"))?;
        self.write_varint(n_i32)
    }

    pub fn write_string(&mut self, s: &str, max_bytes: usize) -> Result<()> {
        if s.len() > max_bytes {
            return Err(Error::Limit("item wire string"));
        }
        self.write_count(s.len(), max_bytes)?;
        self.write_slice(s.as_bytes())
    }

    /// Writes a Minecraft `Utf8String` bounded by `max_utf16_units` UTF-16 code
    /// units (allowing up to `max_utf16_units * 3` UTF-8 bytes on the wire).
    pub fn write_mc_string(&mut self, s: &str, max_utf16_units: usize) -> Result<()> {
        let max_utf8_bytes = max_utf16_units
            .checked_mul(3)
            .ok_or(Error::Limit("item wire string"))?;
        if s.encode_utf16().count() > max_utf16_units || s.len() > max_utf8_bytes {
            return Err(Error::Limit("item wire string"));
        }
        self.write_count(s.len(), max_utf8_bytes)?;
        self.write_slice(s.as_bytes())
    }

    pub fn write_id(&mut self, id: &Id) -> Result<()> {
        self.write_string(id.as_str(), MAX_ID)
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Translation context passed to [`CustomComponentCodec`] implementations.
///
/// Exposes registry translation plus nested `ItemStack`, network NBT, and
/// `HolderSet` helpers that share the active nesting depth, stack budget, and
/// per-operation NBT budget so modded components cannot bypass safety ceilings.
pub struct CustomComponentContext<'a, 't> {
    translator: &'a ItemSemanticTranslator<'t>,
    depth: usize,
    stack_budget: &'a mut StackBudget,
    nbt_budget: &'a mut NbtBudget,
}

impl<'a, 't> CustomComponentContext<'a, 't> {
    pub fn limits(&self) -> ItemCodecLimits {
        self.translator.limits
    }

    /// Decode a nested optional `ItemStack` (`ItemStack.OPTIONAL_STREAM_CODEC`)
    /// under the active shared nesting depth and stack/NBT budgets.
    pub fn decode_optional_item_stack(
        &mut self,
        reader: &mut ComponentWireReader<'_>,
    ) -> Result<ItemStack> {
        self.translator.decode_optional_stack(
            reader,
            self.depth + 1,
            self.stack_budget,
            self.nbt_budget,
        )
    }

    /// Decode a nested non-empty `ItemStack` (`ItemStack.STREAM_CODEC`)
    /// under the active shared nesting depth and stack/NBT budgets.
    pub fn decode_non_empty_item_stack(
        &mut self,
        reader: &mut ComponentWireReader<'_>,
    ) -> Result<NonEmptyItemStack> {
        self.translator.decode_non_empty_stack(
            reader,
            self.depth + 1,
            self.stack_budget,
            self.nbt_budget,
        )
    }

    /// Encode a nested optional `ItemStack` (`ItemStack.OPTIONAL_STREAM_CODEC`)
    /// under the active shared nesting depth and stack/NBT budgets.
    pub fn encode_optional_item_stack(
        &mut self,
        stack: &ItemStack,
        writer: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.translator.encode_optional_stack(
            stack,
            writer,
            self.depth + 1,
            self.stack_budget,
            self.nbt_budget,
        )
    }

    /// Encode a nested non-empty `ItemStack` (`ItemStack.STREAM_CODEC`)
    /// under the active shared nesting depth and stack/NBT budgets.
    pub fn encode_non_empty_item_stack(
        &mut self,
        stack: &NonEmptyItemStack,
        writer: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.translator.encode_non_empty_stack(
            stack,
            writer,
            self.depth + 1,
            self.stack_budget,
            self.nbt_budget,
        )
    }

    /// Decode a nameless-root network NBT compound under the active shared NBT budget.
    pub fn decode_nbt_compound(
        &mut self,
        reader: &mut ComponentWireReader<'_>,
    ) -> Result<Vec<(ItemNbtString, ItemNbt)>> {
        decode_nbt_compound(reader, self.nbt_budget)
    }

    /// Encode a nameless-root network NBT compound under the active shared NBT budget.
    pub fn encode_nbt_compound(
        &mut self,
        entries: &[(ItemNbtString, ItemNbt)],
        writer: &mut ComponentWireWriter,
    ) -> Result<()> {
        encode_nbt_compound(entries, writer, self.nbt_budget)
    }

    /// Decode any nameless-root network NBT value under the active shared NBT budget.
    pub fn decode_nbt_value(&mut self, reader: &mut ComponentWireReader<'_>) -> Result<ItemNbt> {
        decode_nbt_value(reader, self.nbt_budget)
    }

    /// Encode any nameless-root network NBT value under the active shared NBT budget.
    pub fn encode_nbt_value(
        &mut self,
        value: &ItemNbt,
        writer: &mut ComponentWireWriter,
    ) -> Result<()> {
        encode_nbt_value(value, writer, self.nbt_budget)
    }

    /// Decode a registry-backed `HolderSet` for `registry`.
    pub fn decode_holder_set(
        &mut self,
        registry: &str,
        reader: &mut ComponentWireReader<'_>,
    ) -> Result<HolderSet> {
        self.translator.decode_holder_set(registry, reader)
    }

    /// Encode a registry-backed `HolderSet` for `registry`.
    pub fn encode_holder_set(
        &mut self,
        registry: &str,
        set: &HolderSet,
        writer: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.translator.encode_holder_set(registry, set, writer)
    }
}

impl ItemRegistryLookup for CustomComponentContext<'_, '_> {
    fn translate_inbound(&self, registry: &str, server_id: i32) -> Result<LocalRegistryRef> {
        self.translator.translate_inbound(registry, server_id)
    }

    fn translate_outbound(&self, registry: &str, local: &LocalRegistryRef) -> Result<i32> {
        self.translator.translate_outbound(registry, local)
    }
}

/// Host-registered bidirectional semantic codec for a custom/modded data component.
pub trait CustomComponentCodec: Send + Sync {
    fn component_id(&self) -> &Id;

    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut CustomComponentContext<'_, '_>,
    ) -> Result<CustomComponentValue>;

    fn encode_outbound(
        &self,
        value: &CustomComponentValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut CustomComponentContext<'_, '_>,
    ) -> Result<()>;
}

/// Explicit, thread-safe, cloneable registry of host-verified bidirectional
/// custom component codecs.
///
/// Refuses duplicate component IDs and refuses shadowing any built-in MC 1.21.1
/// data component ID.
#[derive(Clone, Default)]
pub struct CustomComponentRegistry {
    codecs: BTreeMap<Id, Arc<dyn CustomComponentCodec>>,
}

impl CustomComponentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, codec: Box<dyn CustomComponentCodec>) -> Result<()> {
        let id = codec.component_id().clone();
        if BUILTIN_DATA_COMPONENTS.contains(&id.as_str()) {
            return Err(Error::Invalid(
                "custom component codec shadows built-in data component",
            ));
        }
        if self.codecs.contains_key(&id) {
            return Err(Error::Duplicate(id.to_string()));
        }
        self.codecs.insert(id, Arc::from(codec));
        Ok(())
    }

    pub fn get(&self, id: &Id) -> Option<&dyn CustomComponentCodec> {
        self.codecs.get(id).map(Arc::as_ref)
    }

    pub fn len(&self) -> usize {
        self.codecs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codecs.is_empty()
    }
}

/// Backing source of published bidirectional registry tables for
/// [`ItemSemanticTranslator`].
enum TranslationBacking<'a> {
    Endpoints {
        inbound: Arc<BTreeMap<Id, ItemEndpointHandle>>,
        outbound: Arc<BTreeMap<Id, ItemEndpointHandle>>,
    },
    Snapshot(&'a PublishedContentSnapshot),
}

/// Bidirectional semantic translator for MC 1.21.1 / NeoForge 21.1.248 item
/// stacks, data component patches, nested content, and item-bearing packets.
///
/// Bound to an exact `epoch`, [`ContentLifetime`], and atomic `publication_id`.
/// Every inbound and outbound lookup verifies the active epoch, lifetime,
/// direction, and pinned publication before translating; unknown IDs,
/// unsupported components, revoked epochs, publication drift, and lifetime
/// mismatches always fail closed.
///
/// # Single-Publication Pinning & Migration Contract
/// All required endpoints (`minecraft:item` and `minecraft:data_component_type`
/// in both `Inbound` and `Outbound` directions) and any declared optional
/// auxiliary endpoints that are active MUST be committed together in a single
/// [`crate::content_transaction::ContentTransactionHost`] publication.
/// (Omitted optional auxiliary pairs may remain symmetrically inactive, while
/// any active mismatched or partially active declared auxiliary pair fails
/// closed.) A symmetric endpoint set split across independently committed
/// hosts—even when all hosts are finalized and share identical `epoch`,
/// `lifetime`, and mappings—is intentionally refused with [`Error::State`].
/// Embeddings using split bindings must publish the bindings together in one
/// commit and construct (or rebind) the translator against that unified
/// publication.
pub struct ItemSemanticTranslator<'a> {
    epoch: u64,
    lifetime: ContentLifetime,
    limits: ItemCodecLimits,
    backing: TranslationBacking<'a>,
    custom_codecs: Arc<CustomComponentRegistry>,
    pinned_publication_id: AtomicU64,
}

impl<'a> ItemSemanticTranslator<'a> {
    /// Construct a translator backed directly by live [`ItemEndpointHandle`]s
    /// bound to a single [`crate::content_transaction::ContentTransactionHost`].
    ///
    /// Requires at least `minecraft:item` and `minecraft:data_component_type`
    /// in BOTH `Inbound` and `Outbound` directions; additional cross-registry
    /// endpoints (`minecraft:block`, `minecraft:enchantment`, `minecraft:potion`,
    /// `minecraft:mob_effect`, `minecraft:attribute`, or modded registries) must
    /// also be symmetric (`Inbound` and `Outbound`) if provided.
    ///
    /// All required endpoints (and every active declared optional auxiliary
    /// pair) must be finalized under the same atomic publication
    /// (`publication_id`); endpoints split across independently committed hosts
    /// are rejected at pin/lookup time with [`Error::State`]. If any required
    /// endpoint is already active at construction time, live readiness and
    /// publication alignment across all required and declared auxiliary
    /// endpoints are checked eagerly, so embeddings preparing a successor
    /// translator for fresh labels should construct it while endpoints are
    /// cleanly idle after teardown or after the successor commits.
    pub fn from_endpoints(
        epoch: u64,
        lifetime: ContentLifetime,
        limits: ItemCodecLimits,
        endpoints: Vec<ItemEndpointHandle>,
        custom_codecs: CustomComponentRegistry,
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid("item translator epoch must be non-zero"));
        }
        limits.validate()?;

        let mut inbound = BTreeMap::new();
        let mut outbound = BTreeMap::new();
        for handle in endpoints {
            let reg_id = handle.path().registry_id()?;
            match handle.path().direction {
                PacketDirection::Inbound => {
                    if inbound.insert(reg_id.clone(), handle).is_some() {
                        return Err(Error::Duplicate(format!("inbound endpoint {reg_id}")));
                    }
                }
                PacketDirection::Outbound => {
                    if outbound.insert(reg_id.clone(), handle).is_some() {
                        return Err(Error::Duplicate(format!("outbound endpoint {reg_id}")));
                    }
                }
            }
        }

        let item_reg = Id::parse(REGISTRY_ITEM)?;
        let comp_reg = Id::parse(REGISTRY_DATA_COMPONENT_TYPE)?;
        if !inbound.contains_key(&item_reg) || !outbound.contains_key(&item_reg) {
            return Err(Error::Missing(
                "item translator requires both inbound and outbound minecraft:item endpoints"
                    .into(),
            ));
        }
        if !inbound.contains_key(&comp_reg) || !outbound.contains_key(&comp_reg) {
            return Err(Error::Missing(
                "item translator requires both inbound and outbound minecraft:data_component_type endpoints"
                    .into(),
            ));
        }

        let in_keys: BTreeSet<&Id> = inbound.keys().collect();
        let out_keys: BTreeSet<&Id> = outbound.keys().collect();
        if in_keys != out_keys {
            return Err(Error::Invalid(
                "item translator endpoints must cover identical registries in both directions",
            ));
        }

        let translator = Self {
            epoch,
            lifetime,
            limits,
            backing: TranslationBacking::Endpoints {
                inbound: Arc::new(inbound),
                outbound: Arc::new(outbound),
            },
            custom_codecs: Arc::new(custom_codecs),
            pinned_publication_id: AtomicU64::new(0),
        };
        if translator.any_required_endpoint_active() {
            let pub_id = translator.live_publication_id()?;
            translator
                .pinned_publication_id
                .store(pub_id, Ordering::Release);
        }
        Ok(translator)
    }

    /// Construct a translator backed by an immutable [`PublishedContentSnapshot`].
    ///
    /// Verifies exact `epoch` and `lifetime` match and requires `minecraft:item`
    /// and `minecraft:data_component_type` tables to be present.
    pub fn from_snapshot(
        epoch: u64,
        lifetime: ContentLifetime,
        limits: ItemCodecLimits,
        snapshot: &'a PublishedContentSnapshot,
        custom_codecs: CustomComponentRegistry,
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid("item translator epoch must be non-zero"));
        }
        limits.validate()?;
        if snapshot.is_revoked() {
            return Err(Error::State(
                "item translator snapshot publication has been revoked",
            ));
        }
        if snapshot.epoch() != epoch || snapshot.lifetime() != &lifetime {
            return Err(Error::State(
                "item translator snapshot epoch/lifetime mismatch",
            ));
        }
        let item_reg = Id::parse(REGISTRY_ITEM)?;
        let comp_reg = Id::parse(REGISTRY_DATA_COMPONENT_TYPE)?;
        snapshot.table(&item_reg)?;
        snapshot.table(&comp_reg)?;
        Ok(Self {
            epoch,
            lifetime,
            limits,
            backing: TranslationBacking::Snapshot(snapshot),
            custom_codecs: Arc::new(custom_codecs),
            pinned_publication_id: AtomicU64::new(snapshot.publication_id()),
        })
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn limits(&self) -> ItemCodecLimits {
        self.limits
    }

    /// Return a lightweight publication-pinned view of this translator.
    ///
    /// Every lookup performed through the returned translator (including inside
    /// [`CustomComponentContext`] callbacks, even if delegated to a scoped
    /// thread) verifies that the backing endpoint or snapshot still matches
    /// `expected_publication_id`, without affecting any other translator
    /// instance on the same thread.
    pub(crate) fn pinned_to_publication(&self, expected_publication_id: u64) -> Self {
        let backing = match &self.backing {
            TranslationBacking::Endpoints { inbound, outbound } => TranslationBacking::Endpoints {
                inbound: Arc::clone(inbound),
                outbound: Arc::clone(outbound),
            },
            TranslationBacking::Snapshot(snapshot) => TranslationBacking::Snapshot(snapshot),
        };
        Self {
            epoch: self.epoch,
            lifetime: self.lifetime.clone(),
            limits: self.limits,
            backing,
            custom_codecs: Arc::clone(&self.custom_codecs),
            pinned_publication_id: AtomicU64::new(expected_publication_id),
        }
    }

    /// Verify that this item translator is currently backed by a single active
    /// content publication matching `(self.epoch, &self.lifetime)` and return
    /// its opaque `publication_id`.
    ///
    /// Required registries (`minecraft:item` and `minecraft:data_component_type`)
    /// must be active on both inbound and outbound endpoints with the same
    /// `publication_id`. Optional auxiliary item registry pairs may remain
    /// symmetrically inactive when omitted by the server; one-sided active or
    /// mismatched auxiliary pairs are rejected.
    fn any_required_endpoint_active(&self) -> bool {
        match &self.backing {
            TranslationBacking::Endpoints { inbound, outbound } => {
                [REGISTRY_ITEM, REGISTRY_DATA_COMPONENT_TYPE]
                    .iter()
                    .any(|req| {
                        Id::parse(req).is_ok_and(|id| {
                            inbound.get(&id).is_some_and(|h| h.active_epoch().is_some())
                                || outbound
                                    .get(&id)
                                    .is_some_and(|h| h.active_epoch().is_some())
                        })
                    })
            }
            TranslationBacking::Snapshot(_) => true,
        }
    }

    pub(crate) fn live_publication_id(&self) -> Result<u64> {
        match &self.backing {
            TranslationBacking::Snapshot(snapshot) => {
                if snapshot.is_revoked() {
                    return Err(Error::State(
                        "item translator snapshot publication has been revoked",
                    ));
                }
                if snapshot.epoch() != self.epoch || snapshot.lifetime() != &self.lifetime {
                    return Err(Error::State(
                        "item translator snapshot epoch/lifetime mismatch",
                    ));
                }
                let pub_id = snapshot.publication_id();
                let pinned = self.pinned_publication_id.load(Ordering::Acquire);
                if pinned != 0 && pub_id != pinned {
                    return Err(Error::State(
                        "item translator active publication does not match pinned publication",
                    ));
                }
                Ok(pub_id)
            }
            TranslationBacking::Endpoints { inbound, outbound } => {
                let item_reg = Id::parse(REGISTRY_ITEM)?;
                let comp_reg = Id::parse(REGISTRY_DATA_COMPONENT_TYPE)?;
                let mut common_pub: Option<u64> = None;
                for req in [&item_reg, &comp_reg] {
                    let in_pub = inbound
                        .get(req)
                        .ok_or_else(|| Error::Missing(format!("inbound endpoint {req}")))?
                        .active_publication_id(self.epoch, &self.lifetime)?;
                    let out_pub = outbound
                        .get(req)
                        .ok_or_else(|| Error::Missing(format!("outbound endpoint {req}")))?
                        .active_publication_id(self.epoch, &self.lifetime)?;
                    if in_pub != out_pub {
                        return Err(Error::State(
                            "item translator endpoints do not belong to the same publication",
                        ));
                    }
                    if let Some(prev) = common_pub {
                        if prev != in_pub {
                            return Err(Error::State(
                                "item translator endpoints do not belong to the same publication",
                            ));
                        }
                    } else {
                        common_pub = Some(in_pub);
                    }
                }
                let expected =
                    common_pub.ok_or(Error::State("item translator has no required endpoints"))?;
                for (reg, in_handle) in inbound.iter() {
                    if reg == &item_reg || reg == &comp_reg {
                        continue;
                    }
                    let out_handle = outbound
                        .get(reg)
                        .ok_or_else(|| Error::Missing(format!("outbound endpoint {reg}")))?;
                    let in_pub =
                        in_handle.active_publication_id_if_active(self.epoch, &self.lifetime)?;
                    let out_pub =
                        out_handle.active_publication_id_if_active(self.epoch, &self.lifetime)?;
                    match (in_pub, out_pub) {
                        (None, None) => {}
                        (Some(a), Some(b)) if a == expected && b == expected => {}
                        (Some(_), Some(_)) => {
                            return Err(Error::State(
                                "item translator auxiliary endpoints do not belong to the same publication",
                            ));
                        }
                        _ => {
                            return Err(Error::State(
                                "item translator auxiliary endpoint pair is partially active",
                            ));
                        }
                    }
                }
                let pinned = self.pinned_publication_id.load(Ordering::Acquire);
                if pinned != 0 && expected != pinned {
                    return Err(Error::State(
                        "item translator active publication does not match pinned publication",
                    ));
                }
                Ok(expected)
            }
        }
    }

    fn resolve_pinned_publication(&self) -> Result<u64> {
        let pinned = self.pinned_publication_id.load(Ordering::Acquire);
        if pinned != 0 {
            return Ok(pinned);
        }
        let live = self.live_publication_id()?;
        match self.pinned_publication_id.compare_exchange(
            0,
            live,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Ok(live),
            Err(existing) if existing == live => Ok(existing),
            Err(_) => Err(Error::State(
                "item translator publication changed concurrently during initial pin",
            )),
        }
    }

    pub fn custom_codecs(&self) -> &CustomComponentRegistry {
        &self.custom_codecs
    }

    /// Rebind an endpoint-backed translator to a new committed `epoch` and
    /// [`ContentLifetime`], reusing the live endpoint handles, limits, and
    /// registered [`CustomComponentRegistry`] without reconstructing codecs.
    ///
    /// If any required endpoint is already active at rebind time, live readiness
    /// and single-publication alignment are checked eagerly; embeddings
    /// preparing a successor translator for fresh labels should rebind while
    /// endpoints are cleanly idle after teardown or after the successor commits.
    pub fn rebind_epoch(&self, epoch: u64, lifetime: ContentLifetime) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid("item translator epoch must be non-zero"));
        }
        let backing = match &self.backing {
            TranslationBacking::Endpoints { inbound, outbound } => TranslationBacking::Endpoints {
                inbound: inbound.clone(),
                outbound: outbound.clone(),
            },
            TranslationBacking::Snapshot(_) => {
                return Err(Error::State(
                    "snapshot-backed item translator must use rebind_snapshot",
                ));
            }
        };
        let translator = Self {
            epoch,
            lifetime,
            limits: self.limits,
            backing,
            custom_codecs: self.custom_codecs.clone(),
            pinned_publication_id: AtomicU64::new(0),
        };
        if translator.any_required_endpoint_active() {
            let pub_id = translator.live_publication_id()?;
            translator
                .pinned_publication_id
                .store(pub_id, Ordering::Release);
        }
        Ok(translator)
    }

    /// Rebind any translator to a new [`PublishedContentSnapshot`], reusing
    /// its limits and registered [`CustomComponentRegistry`].
    pub fn rebind_snapshot<'b>(
        &self,
        epoch: u64,
        lifetime: ContentLifetime,
        snapshot: &'b PublishedContentSnapshot,
    ) -> Result<ItemSemanticTranslator<'b>> {
        ItemSemanticTranslator::from_snapshot(
            epoch,
            lifetime,
            self.limits,
            snapshot,
            self.custom_codecs.as_ref().clone(),
        )
    }

    /// Decode an inbound `ItemStack.OPTIONAL_STREAM_CODEC` wire payload into a
    /// semantically translated local [`ItemStack`].
    pub fn decode_inbound_item_stack(&self, bytes: &[u8]) -> Result<ItemStack> {
        let mut r = ComponentWireReader::new(bytes, self.limits)?;
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        let stack = self.decode_optional_stack(&mut r, 1, &mut budget, &mut nbt_budget)?;
        r.finish()?;
        Ok(stack)
    }

    /// Decode an inbound `ItemStack.STREAM_CODEC` (non-empty) wire payload into
    /// a semantically translated local [`NonEmptyItemStack`].
    pub fn decode_inbound_non_empty_item_stack(&self, bytes: &[u8]) -> Result<NonEmptyItemStack> {
        let mut r = ComponentWireReader::new(bytes, self.limits)?;
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        let stack = self.decode_non_empty_stack(&mut r, 1, &mut budget, &mut nbt_budget)?;
        r.finish()?;
        Ok(stack)
    }

    /// Encode a local [`ItemStack`] into outbound `ItemStack.OPTIONAL_STREAM_CODEC`
    /// wire bytes using server numeric IDs.
    pub fn encode_outbound_item_stack(&self, stack: &ItemStack) -> Result<Vec<u8>> {
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        self.encode_optional_stack(stack, &mut w, 1, &mut budget, &mut nbt_budget)?;
        Ok(w.finish())
    }

    /// Encode a local [`NonEmptyItemStack`] into outbound `ItemStack.STREAM_CODEC`
    /// wire bytes using server numeric IDs.
    pub fn encode_outbound_non_empty_item_stack(
        &self,
        stack: &NonEmptyItemStack,
    ) -> Result<Vec<u8>> {
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        self.encode_non_empty_stack(stack, &mut w, 1, &mut budget, &mut nbt_budget)?;
        Ok(w.finish())
    }

    /// Decode a clientbound `minecraft:container_set_slot` packet body.
    pub fn decode_inbound_container_set_slot(&self, bytes: &[u8]) -> Result<ContainerSetSlot> {
        let mut r = ComponentWireReader::new(bytes, self.limits)?;
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        let container_id = r.read_i8()?;
        let state_id = r.read_varint()?;
        let slot = r.read_i16()?;
        let item = self.decode_optional_stack(&mut r, 1, &mut budget, &mut nbt_budget)?;
        r.finish()?;
        Ok(ContainerSetSlot {
            container_id,
            state_id,
            slot,
            item,
        })
    }

    /// Decode a clientbound `minecraft:container_set_content` packet body.
    pub fn decode_inbound_container_set_content(
        &self,
        bytes: &[u8],
    ) -> Result<ContainerSetContent> {
        let mut r = ComponentWireReader::new(bytes, self.limits)?;
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        let container_id = r.read_u8()?;
        let state_id = r.read_varint()?;
        let count = r.read_count(self.limits.max_container_slots)?;
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(self.decode_optional_stack(&mut r, 1, &mut budget, &mut nbt_budget)?);
        }
        let carried_item = self.decode_optional_stack(&mut r, 1, &mut budget, &mut nbt_budget)?;
        r.finish()?;
        Ok(ContainerSetContent {
            container_id,
            state_id,
            items,
            carried_item,
        })
    }

    /// Encode a serverbound `minecraft:set_creative_mode_slot` packet body.
    pub fn encode_outbound_set_creative_mode_slot(
        &self,
        pkt: &SetCreativeModeSlot,
    ) -> Result<Vec<u8>> {
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        w.write_i16(pkt.slot)?;
        self.encode_optional_stack(&pkt.item, &mut w, 1, &mut budget, &mut nbt_budget)?;
        Ok(w.finish())
    }

    /// Encode a serverbound `minecraft:container_click` packet body.
    pub fn encode_outbound_container_click(&self, pkt: &ContainerClick) -> Result<Vec<u8>> {
        let max_changed = self.limits.max_container_slots.min(MAX_CLICK_CHANGED_SLOTS);
        if pkt.changed_slots.len() > max_changed {
            return Err(Error::Limit("container click changed slots"));
        }
        let mut seen_slots = BTreeSet::new();
        for (slot, _) in &pkt.changed_slots {
            if !seen_slots.insert(*slot) {
                return Err(Error::Duplicate(format!("container click slot {slot}")));
            }
        }
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        let mut budget = StackBudget::new(self.limits);
        let mut nbt_budget = NbtBudget::default();
        w.write_i8(pkt.container_id)?;
        w.write_varint(pkt.state_id)?;
        w.write_i16(pkt.slot_num)?;
        w.write_i8(pkt.button_num)?;
        w.write_varint(pkt.click_type as i32)?;
        w.write_count(pkt.changed_slots.len(), max_changed)?;
        for (slot, item) in &pkt.changed_slots {
            w.write_i16(*slot)?;
            self.encode_optional_stack(item, &mut w, 1, &mut budget, &mut nbt_budget)?;
        }
        self.encode_optional_stack(&pkt.carried_item, &mut w, 1, &mut budget, &mut nbt_budget)?;
        Ok(w.finish())
    }

    fn decode_optional_stack(
        &self,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<ItemStack> {
        budget.stack(depth)?;
        let count = r.read_varint()?;
        if count == 0 {
            return Ok(ItemStack::Empty);
        }
        if count < 0 {
            return Err(Error::Invalid("negative item stack count"));
        }
        if count > self.limits.max_stack_count {
            return Err(Error::Limit("item stack count"));
        }
        let stack = self.decode_non_empty_after_count(count, r, depth, budget, nbt_budget)?;
        Ok(ItemStack::NonEmpty(stack))
    }

    pub(crate) fn decode_non_empty_stack(
        &self,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<NonEmptyItemStack> {
        budget.stack(depth)?;
        let count = r.read_varint()?;
        if count <= 0 {
            return Err(Error::Invalid(
                "non-empty item stack count must be positive",
            ));
        }
        if count > self.limits.max_stack_count {
            return Err(Error::Limit("item stack count"));
        }
        self.decode_non_empty_after_count(count, r, depth, budget, nbt_budget)
    }

    fn decode_non_empty_after_count(
        &self,
        count: i32,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<NonEmptyItemStack> {
        let server_item_id = r.read_varint()?;
        let item = self.translate_inbound(REGISTRY_ITEM, server_item_id)?;
        if item.id.as_str() == "minecraft:air" {
            return Err(Error::Invalid(
                "non-empty item stack cannot be minecraft:air",
            ));
        }
        let patch = self.decode_patch(r, depth, budget, nbt_budget)?;
        Ok(NonEmptyItemStack { count, item, patch })
    }

    fn encode_optional_stack(
        &self,
        stack: &ItemStack,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        budget.stack(depth)?;
        match stack {
            ItemStack::Empty => w.write_varint(0),
            ItemStack::NonEmpty(non_empty) => {
                self.encode_non_empty_body(non_empty, w, depth, budget, nbt_budget)
            }
        }
    }

    pub(crate) fn encode_non_empty_stack(
        &self,
        stack: &NonEmptyItemStack,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        budget.stack(depth)?;
        self.encode_non_empty_body(stack, w, depth, budget, nbt_budget)
    }

    fn encode_non_empty_body(
        &self,
        stack: &NonEmptyItemStack,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        if stack.count <= 0 {
            return Err(Error::Invalid(
                "non-empty item stack count must be positive",
            ));
        }
        if stack.count > self.limits.max_stack_count {
            return Err(Error::Limit("item stack count"));
        }
        if stack.item.id.as_str() == "minecraft:air" {
            return Err(Error::Invalid(
                "non-empty item stack cannot be minecraft:air",
            ));
        }
        let server_item_id = self.translate_outbound(REGISTRY_ITEM, &stack.item)?;
        w.write_varint(stack.count)?;
        w.write_varint(server_item_id)?;
        self.encode_patch(&stack.patch, w, depth, budget, nbt_budget)
    }

    fn decode_patch(
        &self,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<DataComponentPatch> {
        let added_count = r.read_count(self.limits.max_patch_components)?;
        let removed_count = r.read_count(self.limits.max_patch_components)?;
        let _ = added_count
            .checked_add(removed_count)
            .filter(|n| *n <= self.limits.max_patch_components)
            .ok_or(Error::Limit("data component patch entries"))?;

        let mut seen = BTreeSet::new();
        let mut added = Vec::with_capacity(added_count);
        for _ in 0..added_count {
            let server_type_id = r.read_varint()?;
            let component_type =
                self.translate_inbound(REGISTRY_DATA_COMPONENT_TYPE, server_type_id)?;
            if !seen.insert(component_type.id.clone()) {
                return Err(Error::Duplicate(component_type.id.to_string()));
            }
            self.ensure_wire_component_allowed(&component_type.id)?;
            let value =
                self.decode_component_value(&component_type.id, r, depth, budget, nbt_budget)?;
            added.push(DataComponentEntry {
                component_type,
                value,
            });
        }

        let mut removed = Vec::with_capacity(removed_count);
        for _ in 0..removed_count {
            let server_type_id = r.read_varint()?;
            let component_type =
                self.translate_inbound(REGISTRY_DATA_COMPONENT_TYPE, server_type_id)?;
            if !seen.insert(component_type.id.clone()) {
                return Err(Error::Duplicate(component_type.id.to_string()));
            }
            if !self.is_supported_component_id(&component_type.id) {
                return Err(Error::Invalid("unsupported data component type"));
            }
            self.ensure_wire_component_allowed(&component_type.id)?;
            removed.push(component_type);
        }

        Ok(DataComponentPatch { added, removed })
    }

    fn encode_patch(
        &self,
        patch: &DataComponentPatch,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        let _ = patch
            .added
            .len()
            .checked_add(patch.removed.len())
            .filter(|n| *n <= self.limits.max_patch_components)
            .ok_or(Error::Limit("data component patch entries"))?;

        let mut seen = BTreeSet::new();
        w.write_count(patch.added.len(), self.limits.max_patch_components)?;
        w.write_count(patch.removed.len(), self.limits.max_patch_components)?;

        for entry in &patch.added {
            if !seen.insert(entry.component_type.id.clone()) {
                return Err(Error::Duplicate(entry.component_type.id.to_string()));
            }
            if entry.value.expected_component_id() != entry.component_type.id.as_str() {
                return Err(Error::Invalid(
                    "data component value does not match component type id",
                ));
            }
            self.ensure_wire_component_allowed(&entry.component_type.id)?;
            let server_type_id =
                self.translate_outbound(REGISTRY_DATA_COMPONENT_TYPE, &entry.component_type)?;
            w.write_varint(server_type_id)?;
            self.encode_component_value(
                &entry.component_type.id,
                &entry.value,
                w,
                depth,
                budget,
                nbt_budget,
            )?;
        }

        for removed in &patch.removed {
            if !seen.insert(removed.id.clone()) {
                return Err(Error::Duplicate(removed.id.to_string()));
            }
            if !self.is_supported_component_id(&removed.id) {
                return Err(Error::Invalid("unsupported data component type"));
            }
            self.ensure_wire_component_allowed(&removed.id)?;
            let server_type_id = self.translate_outbound(REGISTRY_DATA_COMPONENT_TYPE, removed)?;
            w.write_varint(server_type_id)?;
        }

        Ok(())
    }

    fn is_supported_component_id(&self, id: &Id) -> bool {
        BUILTIN_DATA_COMPONENTS.contains(&id.as_str()) || self.custom_codecs.get(id).is_some()
    }

    pub(crate) fn ensure_wire_component_allowed(&self, id: &Id) -> Result<()> {
        if is_persistent_only_data_component(id.as_str())
            && !self.limits.allow_persistent_only_wire_components
        {
            return Err(Error::Invalid(
                "persistent-only data component is not network-synchronized",
            ));
        }
        Ok(())
    }

    pub(crate) fn decode_component_value(
        &self,
        component_id: &Id,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<DataComponentValue> {
        match component_id.as_str() {
            "minecraft:custom_data" => Ok(DataComponentValue::CustomData(decode_nbt_compound(
                r, nbt_budget,
            )?)),
            "minecraft:max_stack_size" => {
                let v = r.read_varint()?;
                if !(1..=MAX_STACK_COUNT).contains(&v) {
                    return Err(Error::Invalid("max_stack_size out of range"));
                }
                Ok(DataComponentValue::MaxStackSize(v))
            }
            "minecraft:max_damage" => {
                let v = r.read_varint()?;
                if v < 1 {
                    return Err(Error::Invalid("max_damage must be positive"));
                }
                Ok(DataComponentValue::MaxDamage(v))
            }
            "minecraft:damage" => {
                let v = r.read_varint()?;
                if v < 0 {
                    return Err(Error::Invalid("damage must be non-negative"));
                }
                Ok(DataComponentValue::Damage(v))
            }
            "minecraft:unbreakable" => Ok(DataComponentValue::Unbreakable {
                show_in_tooltip: r.read_bool()?,
            }),
            "minecraft:custom_name" => {
                let nbt = decode_nbt_value(r, nbt_budget)?;
                nbt.validate_text_component_envelope()?;
                Ok(DataComponentValue::CustomName(nbt))
            }
            "minecraft:item_name" => {
                let nbt = decode_nbt_value(r, nbt_budget)?;
                nbt.validate_text_component_envelope()?;
                Ok(DataComponentValue::ItemName(nbt))
            }
            "minecraft:lore" => {
                let count = r.read_count(MAX_LORE_LINES.min(self.limits.max_list_elements))?;
                let mut lines = Vec::with_capacity(count);
                for _ in 0..count {
                    let nbt = decode_nbt_value(r, nbt_budget)?;
                    nbt.validate_text_component_envelope()?;
                    lines.push(nbt);
                }
                Ok(DataComponentValue::Lore(lines))
            }
            "minecraft:rarity" => {
                let ord = r.read_varint()?;
                Ok(DataComponentValue::Rarity(ItemRarity::from_ordinal(ord)?))
            }
            "minecraft:enchantments" => Ok(DataComponentValue::Enchantments(
                self.decode_enchantments(r)?,
            )),
            "minecraft:stored_enchantments" => Ok(DataComponentValue::StoredEnchantments(
                self.decode_enchantments(r)?,
            )),
            "minecraft:can_place_on" => Ok(DataComponentValue::CanPlaceOn(
                self.decode_adventure_predicate(r, nbt_budget)?,
            )),
            "minecraft:can_break" => Ok(DataComponentValue::CanBreak(
                self.decode_adventure_predicate(r, nbt_budget)?,
            )),
            "minecraft:attribute_modifiers" => Ok(DataComponentValue::AttributeModifiers(
                self.decode_attribute_modifiers(r)?,
            )),
            "minecraft:custom_model_data" => {
                Ok(DataComponentValue::CustomModelData(r.read_varint()?))
            }
            "minecraft:hide_additional_tooltip" => Ok(DataComponentValue::HideAdditionalTooltip),
            "minecraft:hide_tooltip" => Ok(DataComponentValue::HideTooltip),
            "minecraft:repair_cost" => {
                let v = r.read_varint()?;
                if v < 0 {
                    return Err(Error::Invalid("repair_cost must be non-negative"));
                }
                Ok(DataComponentValue::RepairCost(v))
            }
            "minecraft:creative_slot_lock" => Ok(DataComponentValue::CreativeSlotLock),
            "minecraft:enchantment_glint_override" => {
                Ok(DataComponentValue::EnchantmentGlintOverride(r.read_bool()?))
            }
            "minecraft:intangible_projectile" => {
                let entries = decode_nbt_compound(r, nbt_budget)?;
                if !entries.is_empty() {
                    return Err(Error::Invalid(
                        "intangible_projectile must be an empty NBT compound",
                    ));
                }
                Ok(DataComponentValue::IntangibleProjectile)
            }
            "minecraft:food" => Ok(DataComponentValue::Food(
                self.decode_food(r, depth, budget, nbt_budget)?,
            )),
            "minecraft:fire_resistant" => Ok(DataComponentValue::FireResistant),
            "minecraft:tool" => Ok(DataComponentValue::Tool(self.decode_tool(r)?)),
            "minecraft:dyed_color" => {
                let rgb = r.read_i32()?;
                let show_in_tooltip = r.read_bool()?;
                Ok(DataComponentValue::DyedColor {
                    rgb,
                    show_in_tooltip,
                })
            }
            "minecraft:map_color" => Ok(DataComponentValue::MapColor(r.read_i32()?)),
            "minecraft:map_id" => Ok(DataComponentValue::MapId(r.read_varint()?)),
            "minecraft:map_decorations" => Ok(DataComponentValue::MapDecorations(
                decode_nbt_compound(r, nbt_budget)?,
            )),
            "minecraft:map_post_processing" => Ok(DataComponentValue::MapPostProcessing(
                MapPostProcessing::from_ordinal(r.read_varint()?)?,
            )),
            "minecraft:charged_projectiles" => {
                let count = r.read_count(self.limits.max_list_elements)?;
                let mut stacks = Vec::with_capacity(count);
                for _ in 0..count {
                    stacks.push(self.decode_non_empty_stack(r, depth + 1, budget, nbt_budget)?);
                }
                Ok(DataComponentValue::ChargedProjectiles(stacks))
            }
            "minecraft:bundle_contents" => {
                let count = r.read_count(self.limits.max_list_elements)?;
                let mut stacks = Vec::with_capacity(count);
                for _ in 0..count {
                    stacks.push(self.decode_non_empty_stack(r, depth + 1, budget, nbt_budget)?);
                }
                Ok(DataComponentValue::BundleContents(stacks))
            }
            "minecraft:potion_contents" => {
                Ok(DataComponentValue::PotionContents(self.decode_potion(r)?))
            }
            "minecraft:suspicious_stew_effects" => Ok(DataComponentValue::SuspiciousStewEffects(
                self.decode_suspicious_stew_effects(r)?,
            )),
            "minecraft:writable_book_content" => Ok(DataComponentValue::WritableBookContent(
                self.decode_writable_book_content(r)?,
            )),
            "minecraft:written_book_content" => Ok(DataComponentValue::WrittenBookContent(
                self.decode_written_book_content(r, nbt_budget)?,
            )),
            "minecraft:trim" => Ok(DataComponentValue::Trim(self.decode_trim(r, nbt_budget)?)),
            "minecraft:debug_stick_state" => Ok(DataComponentValue::DebugStickState(
                decode_nbt_compound(r, nbt_budget)?,
            )),
            "minecraft:entity_data" => Ok(DataComponentValue::EntityData(decode_nbt_compound(
                r, nbt_budget,
            )?)),
            "minecraft:bucket_entity_data" => Ok(DataComponentValue::BucketEntityData(
                decode_nbt_compound(r, nbt_budget)?,
            )),
            "minecraft:block_entity_data" => Ok(DataComponentValue::BlockEntityData(
                decode_nbt_compound(r, nbt_budget)?,
            )),
            "minecraft:instrument" => {
                Ok(DataComponentValue::Instrument(self.decode_instrument(r)?))
            }
            "minecraft:ominous_bottle_amplifier" => {
                let v = r.read_varint()?;
                if !(0..=4).contains(&v) {
                    return Err(Error::Invalid("ominous_bottle_amplifier out of range"));
                }
                Ok(DataComponentValue::OminousBottleAmplifier(v))
            }
            "minecraft:jukebox_playable" => Ok(DataComponentValue::JukeboxPlayable(
                self.decode_jukebox_playable(r, nbt_budget)?,
            )),
            "minecraft:recipes" => Ok(DataComponentValue::Recipes(
                self.decode_recipes(r, nbt_budget)?,
            )),
            "minecraft:lodestone_tracker" => Ok(DataComponentValue::LodestoneTracker(
                self.decode_lodestone_tracker(r)?,
            )),
            "minecraft:firework_explosion" => Ok(DataComponentValue::FireworkExplosion(
                self.decode_firework_explosion(r)?,
            )),
            "minecraft:fireworks" => Ok(DataComponentValue::Fireworks(self.decode_fireworks(r)?)),
            "minecraft:profile" => Ok(DataComponentValue::Profile(self.decode_profile(r)?)),
            "minecraft:note_block_sound" => Ok(DataComponentValue::NoteBlockSound(r.read_id()?)),
            "minecraft:banner_patterns" => Ok(DataComponentValue::BannerPatterns(
                self.decode_banner_patterns(r)?,
            )),
            "minecraft:base_color" => Ok(DataComponentValue::BaseColor(DyeColor::from_ordinal(
                r.read_varint()?,
            )?)),
            "minecraft:pot_decorations" => {
                let count = r.read_count(self.limits.max_list_elements)?;
                let mut items = Vec::with_capacity(count);
                for _ in 0..count {
                    let server_item_id = r.read_varint()?;
                    items.push(self.translate_inbound(REGISTRY_ITEM, server_item_id)?);
                }
                Ok(DataComponentValue::PotDecorations(items))
            }
            "minecraft:container" => {
                let count = r.read_count(self.limits.max_container_slots)?;
                let mut stacks = Vec::with_capacity(count);
                for _ in 0..count {
                    stacks.push(self.decode_optional_stack(r, depth + 1, budget, nbt_budget)?);
                }
                Ok(DataComponentValue::Container(stacks))
            }
            "minecraft:block_state" => {
                let count = r.read_count(self.limits.max_list_elements)?;
                let mut seen = BTreeSet::new();
                let mut entries = Vec::with_capacity(count);
                for _ in 0..count {
                    let k = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                    let v = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                    if !seen.insert(k.clone()) {
                        return Err(Error::Duplicate(format!("block_state property {k}")));
                    }
                    entries.push((k, v));
                }
                Ok(DataComponentValue::BlockState(entries))
            }
            "minecraft:bees" => Ok(DataComponentValue::Bees(self.decode_bees(r, nbt_budget)?)),
            "minecraft:lock" => match decode_nbt_value(r, nbt_budget)? {
                ItemNbt::String(s) => Ok(DataComponentValue::Lock(s)),
                _ => Err(Error::Invalid("lock component must be an NBT string")),
            },
            "minecraft:container_loot" => Ok(DataComponentValue::ContainerLoot(
                decode_nbt_compound(r, nbt_budget)?,
            )),
            _ => {
                let codec = self
                    .custom_codecs
                    .get(component_id)
                    .ok_or(Error::Invalid("unsupported data component type"))?;
                let mut ctx = CustomComponentContext {
                    translator: self,
                    depth,
                    stack_budget: budget,
                    nbt_budget,
                };
                let custom = codec.decode_inbound(r, &mut ctx)?;
                if &custom.component_id != component_id {
                    return Err(Error::Invalid(
                        "custom component codec returned mismatched component id",
                    ));
                }
                if custom.local_payload.len() > MAX_CUSTOM_COMPONENT_BYTES {
                    return Err(Error::Limit("custom component payload"));
                }
                Ok(DataComponentValue::Custom(custom))
            }
        }
    }

    pub(crate) fn encode_component_value(
        &self,
        component_id: &Id,
        value: &DataComponentValue,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        match value {
            DataComponentValue::CustomData(entries) => encode_nbt_compound(entries, w, nbt_budget),
            DataComponentValue::MaxStackSize(v) => {
                if !(1..=MAX_STACK_COUNT).contains(v) {
                    return Err(Error::Invalid("max_stack_size out of range"));
                }
                w.write_varint(*v)
            }
            DataComponentValue::MaxDamage(v) => {
                if *v < 1 {
                    return Err(Error::Invalid("max_damage must be positive"));
                }
                w.write_varint(*v)
            }
            DataComponentValue::Damage(v) => {
                if *v < 0 {
                    return Err(Error::Invalid("damage must be non-negative"));
                }
                w.write_varint(*v)
            }
            DataComponentValue::Unbreakable { show_in_tooltip } => w.write_bool(*show_in_tooltip),
            DataComponentValue::CustomName(nbt) | DataComponentValue::ItemName(nbt) => {
                nbt.validate_text_component_envelope()?;
                encode_nbt_value(nbt, w, nbt_budget)
            }
            DataComponentValue::Lore(lines) => {
                let max_lore = MAX_LORE_LINES.min(self.limits.max_list_elements);
                w.write_count(lines.len(), max_lore)?;
                for line in lines {
                    line.validate_text_component_envelope()?;
                    encode_nbt_value(line, w, nbt_budget)?;
                }
                Ok(())
            }
            DataComponentValue::Rarity(r) => w.write_varint(*r as i32),
            DataComponentValue::Enchantments(map) | DataComponentValue::StoredEnchantments(map) => {
                self.encode_enchantments(map, w)
            }
            DataComponentValue::CanPlaceOn(pred) | DataComponentValue::CanBreak(pred) => {
                self.encode_adventure_predicate(pred, w, nbt_budget)
            }
            DataComponentValue::AttributeModifiers(mods) => {
                self.encode_attribute_modifiers(mods, w)
            }
            DataComponentValue::CustomModelData(v) => w.write_varint(*v),
            DataComponentValue::HideAdditionalTooltip
            | DataComponentValue::HideTooltip
            | DataComponentValue::CreativeSlotLock
            | DataComponentValue::FireResistant => Ok(()),
            DataComponentValue::IntangibleProjectile => encode_nbt_compound(&[], w, nbt_budget),
            DataComponentValue::RepairCost(v) => {
                if *v < 0 {
                    return Err(Error::Invalid("repair_cost must be non-negative"));
                }
                w.write_varint(*v)
            }
            DataComponentValue::EnchantmentGlintOverride(v) => w.write_bool(*v),
            DataComponentValue::Food(food) => self.encode_food(food, w, depth, budget, nbt_budget),
            DataComponentValue::Tool(tool) => self.encode_tool(tool, w),
            DataComponentValue::DyedColor {
                rgb,
                show_in_tooltip,
            } => {
                w.write_i32(*rgb)?;
                w.write_bool(*show_in_tooltip)
            }
            DataComponentValue::MapColor(rgb) => w.write_i32(*rgb),
            DataComponentValue::MapId(id) => w.write_varint(*id),
            DataComponentValue::MapDecorations(entries) => {
                encode_nbt_compound(entries, w, nbt_budget)
            }
            DataComponentValue::MapPostProcessing(stage) => w.write_varint(*stage as i32),
            DataComponentValue::ChargedProjectiles(stacks)
            | DataComponentValue::BundleContents(stacks) => {
                w.write_count(stacks.len(), self.limits.max_list_elements)?;
                for stack in stacks {
                    self.encode_non_empty_stack(stack, w, depth + 1, budget, nbt_budget)?;
                }
                Ok(())
            }
            DataComponentValue::PotionContents(potion) => self.encode_potion(potion, w),
            DataComponentValue::SuspiciousStewEffects(effects) => {
                self.encode_suspicious_stew_effects(effects, w)
            }
            DataComponentValue::WritableBookContent(book) => {
                self.encode_writable_book_content(book, w)
            }
            DataComponentValue::WrittenBookContent(book) => {
                self.encode_written_book_content(book, w, nbt_budget)
            }
            DataComponentValue::Trim(trim) => self.encode_trim(trim, w, nbt_budget),
            DataComponentValue::DebugStickState(entries) => {
                encode_nbt_compound(entries, w, nbt_budget)
            }
            DataComponentValue::BlockEntityData(entries)
            | DataComponentValue::EntityData(entries)
            | DataComponentValue::BucketEntityData(entries)
            | DataComponentValue::ContainerLoot(entries) => {
                encode_nbt_compound(entries, w, nbt_budget)
            }
            DataComponentValue::Instrument(inst) => self.encode_instrument(inst, w),
            DataComponentValue::OminousBottleAmplifier(v) => {
                if !(0..=4).contains(v) {
                    return Err(Error::Invalid("ominous_bottle_amplifier out of range"));
                }
                w.write_varint(*v)
            }
            DataComponentValue::JukeboxPlayable(jb) => {
                self.encode_jukebox_playable(jb, w, nbt_budget)
            }
            DataComponentValue::Recipes(recipes) => self.encode_recipes(recipes, w, nbt_budget),
            DataComponentValue::LodestoneTracker(tracker) => {
                self.encode_lodestone_tracker(tracker, w)
            }
            DataComponentValue::FireworkExplosion(expl) => self.encode_firework_explosion(expl, w),
            DataComponentValue::Fireworks(fw) => self.encode_fireworks(fw, w),
            DataComponentValue::Profile(profile) => self.encode_profile(profile, w),
            DataComponentValue::NoteBlockSound(id) => w.write_id(id),
            DataComponentValue::BannerPatterns(layers) => self.encode_banner_patterns(layers, w),
            DataComponentValue::BaseColor(color) => w.write_varint(*color as i32),
            DataComponentValue::PotDecorations(items) => {
                w.write_count(items.len(), self.limits.max_list_elements)?;
                for item in items {
                    let server_item_id = self.translate_outbound(REGISTRY_ITEM, item)?;
                    w.write_varint(server_item_id)?;
                }
                Ok(())
            }
            DataComponentValue::Container(stacks) => {
                w.write_count(stacks.len(), self.limits.max_container_slots)?;
                for stack in stacks {
                    self.encode_optional_stack(stack, w, depth + 1, budget, nbt_budget)?;
                }
                Ok(())
            }
            DataComponentValue::BlockState(entries) => {
                w.write_count(entries.len(), self.limits.max_list_elements)?;
                let mut seen = BTreeSet::new();
                for (k, v) in entries {
                    if !seen.insert(k.as_str()) {
                        return Err(Error::Duplicate(format!("block_state property {k}")));
                    }
                    w.write_string(k, MAX_COMPONENT_STRING_BYTES)?;
                    w.write_string(v, MAX_COMPONENT_STRING_BYTES)?;
                }
                Ok(())
            }
            DataComponentValue::Bees(bees) => self.encode_bees(bees, w, nbt_budget),
            DataComponentValue::Lock(key) => {
                encode_nbt_value(&ItemNbt::String(key.clone()), w, nbt_budget)
            }
            DataComponentValue::Custom(custom) => {
                if &custom.component_id != component_id {
                    return Err(Error::Invalid("custom component id mismatch"));
                }
                if custom.local_payload.len() > MAX_CUSTOM_COMPONENT_BYTES {
                    return Err(Error::Limit("custom component payload"));
                }
                let codec = self
                    .custom_codecs
                    .get(component_id)
                    .ok_or(Error::Invalid("unsupported data component type"))?;
                let mut ctx = CustomComponentContext {
                    translator: self,
                    depth,
                    stack_budget: budget,
                    nbt_budget,
                };
                codec.encode_outbound(custom, w, &mut ctx)
            }
        }
    }

    fn decode_enchantments(&self, r: &mut ComponentWireReader<'_>) -> Result<EnchantmentMap> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut seen = BTreeSet::new();
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let server_id = r.read_varint()?;
            let ench = self.translate_inbound(REGISTRY_ENCHANTMENT, server_id)?;
            if !seen.insert(ench.id.clone()) {
                return Err(Error::Duplicate(ench.id.to_string()));
            }
            let level = r.read_varint()?;
            if !(0..=255).contains(&level) {
                return Err(Error::Invalid("enchantment level out of range"));
            }
            entries.push((ench, level));
        }
        let show_in_tooltip = r.read_bool()?;
        Ok(EnchantmentMap {
            entries,
            show_in_tooltip,
        })
    }

    fn encode_enchantments(&self, map: &EnchantmentMap, w: &mut ComponentWireWriter) -> Result<()> {
        w.write_count(map.entries.len(), self.limits.max_list_elements)?;
        let mut seen = BTreeSet::new();
        for (ench, level) in &map.entries {
            if !seen.insert(ench.id.clone()) {
                return Err(Error::Duplicate(ench.id.to_string()));
            }
            if !(0..=255).contains(level) {
                return Err(Error::Invalid("enchantment level out of range"));
            }
            let server_id = self.translate_outbound(REGISTRY_ENCHANTMENT, ench)?;
            w.write_varint(server_id)?;
            w.write_varint(*level)?;
        }
        w.write_bool(map.show_in_tooltip)
    }

    fn decode_mob_effect_details(
        &self,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
    ) -> Result<MobEffectDetails> {
        if depth > MAX_HIDDEN_EFFECT_DEPTH {
            return Err(Error::Limit("mob effect hidden_effect depth"));
        }
        let amplifier = r.read_varint()?;
        if !(0..=255).contains(&amplifier) {
            return Err(Error::Invalid("mob effect amplifier out of range"));
        }
        let duration = r.read_varint()?;
        if duration < -1 {
            return Err(Error::Invalid("mob effect duration invalid"));
        }
        let ambient = r.read_bool()?;
        let show_particles = r.read_bool()?;
        let show_icon = r.read_bool()?;
        let hidden_effect = if r.read_bool()? {
            Some(Box::new(self.decode_mob_effect_details(r, depth + 1)?))
        } else {
            None
        };
        Ok(MobEffectDetails {
            amplifier,
            duration,
            ambient,
            show_particles,
            show_icon,
            hidden_effect,
        })
    }

    fn encode_mob_effect_details(
        &self,
        details: &MobEffectDetails,
        w: &mut ComponentWireWriter,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_HIDDEN_EFFECT_DEPTH {
            return Err(Error::Limit("mob effect hidden_effect depth"));
        }
        if !(0..=255).contains(&details.amplifier) {
            return Err(Error::Invalid("mob effect amplifier out of range"));
        }
        if details.duration < -1 {
            return Err(Error::Invalid("mob effect duration invalid"));
        }
        w.write_varint(details.amplifier)?;
        w.write_varint(details.duration)?;
        w.write_bool(details.ambient)?;
        w.write_bool(details.show_particles)?;
        w.write_bool(details.show_icon)?;
        match &details.hidden_effect {
            Some(hidden) => {
                w.write_bool(true)?;
                self.encode_mob_effect_details(hidden, w, depth + 1)
            }
            None => w.write_bool(false),
        }
    }

    fn decode_mob_effect_instance(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<MobEffectInstance> {
        let server_effect_id = r.read_varint()?;
        let effect = self.translate_inbound(REGISTRY_MOB_EFFECT, server_effect_id)?;
        let details = self.decode_mob_effect_details(r, 1)?;
        Ok(MobEffectInstance { effect, details })
    }

    fn encode_mob_effect_instance(
        &self,
        inst: &MobEffectInstance,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        let server_effect_id = self.translate_outbound(REGISTRY_MOB_EFFECT, &inst.effect)?;
        w.write_varint(server_effect_id)?;
        self.encode_mob_effect_details(&inst.details, w, 1)
    }

    fn decode_food(
        &self,
        r: &mut ComponentWireReader<'_>,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<FoodProperties> {
        let nutrition = r.read_varint()?;
        if nutrition < 0 {
            return Err(Error::Invalid("food nutrition must be non-negative"));
        }
        let saturation_bits = r.read_f32_finite()?;
        let can_always_eat = r.read_bool()?;
        let eat_seconds_bits = r.read_f32_finite()?;
        if f32::from_bits(eat_seconds_bits) < 0.0 {
            return Err(Error::Invalid("food eat_seconds must be non-negative"));
        }
        let using_converts_to = if r.read_bool()? {
            Some(Box::new(self.decode_non_empty_stack(
                r,
                depth + 1,
                budget,
                nbt_budget,
            )?))
        } else {
            None
        };
        let effect_count = r.read_count(self.limits.max_list_elements)?;
        let mut effects = Vec::with_capacity(effect_count);
        for _ in 0..effect_count {
            let effect = self.decode_mob_effect_instance(r)?;
            let probability_bits = r.read_f32_finite()?;
            let prob = f32::from_bits(probability_bits);
            if !(0.0..=1.0).contains(&prob) {
                return Err(Error::Invalid("food effect probability out of range"));
            }
            effects.push(PossibleEffect {
                effect,
                probability_bits,
            });
        }
        Ok(FoodProperties {
            nutrition,
            saturation_bits,
            can_always_eat,
            eat_seconds_bits,
            using_converts_to,
            effects,
        })
    }

    fn encode_food(
        &self,
        food: &FoodProperties,
        w: &mut ComponentWireWriter,
        depth: usize,
        budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        if food.nutrition < 0 {
            return Err(Error::Invalid("food nutrition must be non-negative"));
        }
        if !f32::from_bits(food.eat_seconds_bits).is_finite()
            || f32::from_bits(food.eat_seconds_bits) < 0.0
        {
            return Err(Error::Invalid("food eat_seconds must be non-negative"));
        }
        w.write_varint(food.nutrition)?;
        w.write_f32_finite(food.saturation_bits)?;
        w.write_bool(food.can_always_eat)?;
        w.write_f32_finite(food.eat_seconds_bits)?;
        match &food.using_converts_to {
            Some(stack) => {
                w.write_bool(true)?;
                self.encode_non_empty_stack(stack, w, depth + 1, budget, nbt_budget)?;
            }
            None => w.write_bool(false)?,
        }
        w.write_count(food.effects.len(), self.limits.max_list_elements)?;
        for eff in &food.effects {
            let prob = f32::from_bits(eff.probability_bits);
            if !prob.is_finite() || !(0.0..=1.0).contains(&prob) {
                return Err(Error::Invalid("food effect probability out of range"));
            }
            self.encode_mob_effect_instance(&eff.effect, w)?;
            w.write_f32_finite(eff.probability_bits)?;
        }
        Ok(())
    }

    fn decode_potion(&self, r: &mut ComponentWireReader<'_>) -> Result<PotionContents> {
        let potion = if r.read_bool()? {
            let server_id = r.read_varint()?;
            Some(self.translate_inbound(REGISTRY_POTION, server_id)?)
        } else {
            None
        };
        let custom_color = if r.read_bool()? {
            Some(r.read_i32()?)
        } else {
            None
        };
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut custom_effects = Vec::with_capacity(count);
        for _ in 0..count {
            custom_effects.push(self.decode_mob_effect_instance(r)?);
        }
        Ok(PotionContents {
            potion,
            custom_color,
            custom_effects,
        })
    }

    fn encode_potion(&self, potion: &PotionContents, w: &mut ComponentWireWriter) -> Result<()> {
        match &potion.potion {
            Some(p) => {
                w.write_bool(true)?;
                let server_id = self.translate_outbound(REGISTRY_POTION, p)?;
                w.write_varint(server_id)?;
            }
            None => w.write_bool(false)?,
        }
        match potion.custom_color {
            Some(c) => {
                w.write_bool(true)?;
                w.write_i32(c)?;
            }
            None => w.write_bool(false)?,
        }
        w.write_count(potion.custom_effects.len(), self.limits.max_list_elements)?;
        for eff in &potion.custom_effects {
            self.encode_mob_effect_instance(eff, w)?;
        }
        Ok(())
    }

    fn decode_attribute_modifiers(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<ItemAttributeModifiers> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut modifiers = Vec::with_capacity(count);
        for _ in 0..count {
            let server_attr_id = r.read_varint()?;
            let attribute = self.translate_inbound(REGISTRY_ATTRIBUTE, server_attr_id)?;
            let modifier_id = r.read_id()?;
            let amount_bits = r.read_f64_finite()?;
            let operation = AttributeOperation::from_ordinal(r.read_varint()?)?;
            let slot_group = EquipmentSlotGroup::from_ordinal(r.read_varint()?)?;
            modifiers.push(AttributeModifierEntry {
                attribute,
                modifier_id,
                amount_bits,
                operation,
                slot_group,
            });
        }
        let show_in_tooltip = r.read_bool()?;
        Ok(ItemAttributeModifiers {
            modifiers,
            show_in_tooltip,
        })
    }

    fn encode_attribute_modifiers(
        &self,
        mods: &ItemAttributeModifiers,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        w.write_count(mods.modifiers.len(), self.limits.max_list_elements)?;
        for entry in &mods.modifiers {
            let server_attr_id = self.translate_outbound(REGISTRY_ATTRIBUTE, &entry.attribute)?;
            w.write_varint(server_attr_id)?;
            w.write_id(&entry.modifier_id)?;
            w.write_f64_finite(entry.amount_bits)?;
            w.write_varint(entry.operation as i32)?;
            w.write_varint(entry.slot_group as i32)?;
        }
        w.write_bool(mods.show_in_tooltip)
    }

    fn decode_holder_set(
        &self,
        registry: &str,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<HolderSet> {
        let tag_or_count = r.read_varint()?;
        if tag_or_count < 0 {
            return Err(Error::Invalid("negative holder set count"));
        }
        if tag_or_count == 0 {
            Ok(HolderSet::Tag(r.read_id()?))
        } else {
            let count = (tag_or_count - 1) as usize;
            if count > self.limits.max_list_elements {
                return Err(Error::Limit("holder set entries"));
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                let server_id = r.read_varint()?;
                entries.push(self.translate_inbound(registry, server_id)?);
            }
            Ok(HolderSet::Direct(entries))
        }
    }

    fn encode_holder_set(
        &self,
        registry: &str,
        set: &HolderSet,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        match set {
            HolderSet::Tag(tag) => {
                w.write_varint(0)?;
                w.write_id(tag)
            }
            HolderSet::Direct(entries) => {
                if entries.len() > self.limits.max_list_elements {
                    return Err(Error::Limit("holder set entries"));
                }
                let encoded_len = i32::try_from(entries.len() + 1)
                    .map_err(|_| Error::Limit("holder set entries"))?;
                w.write_varint(encoded_len)?;
                for entry in entries {
                    let server_id = self.translate_outbound(registry, entry)?;
                    w.write_varint(server_id)?;
                }
                Ok(())
            }
        }
    }

    fn decode_adventure_predicate(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<AdventureModePredicate> {
        let count = r.read_count(self.limits.max_list_elements)?;
        if count == 0 {
            return Err(Error::Invalid(
                "adventure mode predicate requires at least one block predicate",
            ));
        }
        let mut predicates = Vec::with_capacity(count);
        for _ in 0..count {
            let blocks = if r.read_bool()? {
                Some(self.decode_holder_set(REGISTRY_BLOCK, r)?)
            } else {
                None
            };
            let properties = if r.read_bool()? {
                let prop_count = r.read_count(self.limits.max_list_elements)?;
                let mut props = Vec::with_capacity(prop_count);
                for _ in 0..prop_count {
                    let name = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                    if r.read_bool()? {
                        let value = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                        props.push(StatePropertyMatcher::Exact { name, value });
                    } else {
                        let min = if r.read_bool()? {
                            Some(r.read_string(MAX_COMPONENT_STRING_BYTES)?)
                        } else {
                            None
                        };
                        let max = if r.read_bool()? {
                            Some(r.read_string(MAX_COMPONENT_STRING_BYTES)?)
                        } else {
                            None
                        };
                        props.push(StatePropertyMatcher::Ranged { name, min, max });
                    }
                }
                Some(props)
            } else {
                None
            };
            let nbt = if r.read_bool()? {
                Some(decode_nbt_compound(r, nbt_budget)?)
            } else {
                None
            };
            predicates.push(BlockPredicate {
                blocks,
                properties,
                nbt,
            });
        }
        let show_in_tooltip = r.read_bool()?;
        Ok(AdventureModePredicate {
            predicates,
            show_in_tooltip,
        })
    }

    fn encode_adventure_predicate(
        &self,
        pred: &AdventureModePredicate,
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        if pred.predicates.is_empty() {
            return Err(Error::Invalid(
                "adventure mode predicate requires at least one block predicate",
            ));
        }
        w.write_count(pred.predicates.len(), self.limits.max_list_elements)?;
        for bp in &pred.predicates {
            match &bp.blocks {
                Some(blocks) => {
                    w.write_bool(true)?;
                    self.encode_holder_set(REGISTRY_BLOCK, blocks, w)?;
                }
                None => w.write_bool(false)?,
            }
            match &bp.properties {
                Some(props) => {
                    w.write_bool(true)?;
                    w.write_count(props.len(), self.limits.max_list_elements)?;
                    for matcher in props {
                        match matcher {
                            StatePropertyMatcher::Exact { name, value } => {
                                w.write_string(name, MAX_COMPONENT_STRING_BYTES)?;
                                w.write_bool(true)?;
                                w.write_string(value, MAX_COMPONENT_STRING_BYTES)?;
                            }
                            StatePropertyMatcher::Ranged { name, min, max } => {
                                w.write_string(name, MAX_COMPONENT_STRING_BYTES)?;
                                w.write_bool(false)?;
                                match min {
                                    Some(m) => {
                                        w.write_bool(true)?;
                                        w.write_string(m, MAX_COMPONENT_STRING_BYTES)?;
                                    }
                                    None => w.write_bool(false)?,
                                }
                                match max {
                                    Some(m) => {
                                        w.write_bool(true)?;
                                        w.write_string(m, MAX_COMPONENT_STRING_BYTES)?;
                                    }
                                    None => w.write_bool(false)?,
                                }
                            }
                        }
                    }
                }
                None => w.write_bool(false)?,
            }
            match &bp.nbt {
                Some(entries) => {
                    w.write_bool(true)?;
                    encode_nbt_compound(entries, w, nbt_budget)?;
                }
                None => w.write_bool(false)?,
            }
        }
        w.write_bool(pred.show_in_tooltip)
    }

    fn decode_tool(&self, r: &mut ComponentWireReader<'_>) -> Result<ToolProperties> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut rules = Vec::with_capacity(count);
        for _ in 0..count {
            let blocks = self.decode_holder_set(REGISTRY_BLOCK, r)?;
            let speed_bits = if r.read_bool()? {
                let bits = r.read_f32_finite()?;
                if f32::from_bits(bits) <= 0.0 {
                    return Err(Error::Invalid("tool rule speed must be positive"));
                }
                Some(bits)
            } else {
                None
            };
            let correct_for_drops = if r.read_bool()? {
                Some(r.read_bool()?)
            } else {
                None
            };
            rules.push(ToolRule {
                blocks,
                speed_bits,
                correct_for_drops,
            });
        }
        let default_mining_speed_bits = r.read_f32_finite()?;
        if f32::from_bits(default_mining_speed_bits) < 0.0 {
            return Err(Error::Invalid(
                "tool default_mining_speed must be non-negative",
            ));
        }
        let damage_per_block = r.read_varint()?;
        if damage_per_block < 0 {
            return Err(Error::Invalid("tool damage_per_block must be non-negative"));
        }
        Ok(ToolProperties {
            rules,
            default_mining_speed_bits,
            damage_per_block,
        })
    }

    fn encode_tool(&self, tool: &ToolProperties, w: &mut ComponentWireWriter) -> Result<()> {
        if !f32::from_bits(tool.default_mining_speed_bits).is_finite()
            || f32::from_bits(tool.default_mining_speed_bits) < 0.0
        {
            return Err(Error::Invalid(
                "tool default_mining_speed must be non-negative",
            ));
        }
        if tool.damage_per_block < 0 {
            return Err(Error::Invalid("tool damage_per_block must be non-negative"));
        }
        w.write_count(tool.rules.len(), self.limits.max_list_elements)?;
        for rule in &tool.rules {
            self.encode_holder_set(REGISTRY_BLOCK, &rule.blocks, w)?;
            match rule.speed_bits {
                Some(bits) => {
                    if !f32::from_bits(bits).is_finite() || f32::from_bits(bits) <= 0.0 {
                        return Err(Error::Invalid("tool rule speed must be positive"));
                    }
                    w.write_bool(true)?;
                    w.write_f32_finite(bits)?;
                }
                None => w.write_bool(false)?,
            }
            match rule.correct_for_drops {
                Some(flag) => {
                    w.write_bool(true)?;
                    w.write_bool(flag)?;
                }
                None => w.write_bool(false)?,
            }
        }
        w.write_f32_finite(tool.default_mining_speed_bits)?;
        w.write_varint(tool.damage_per_block)
    }

    fn decode_holder_or_inline<T, F>(
        &self,
        registry: &str,
        r: &mut ComponentWireReader<'_>,
        decode_inline: F,
    ) -> Result<HolderOrInline<T>>
    where
        F: FnOnce(&mut ComponentWireReader<'_>) -> Result<T>,
    {
        let raw = r.read_varint()?;
        if raw < 0 {
            return Err(Error::Invalid("negative holder id"));
        }
        if raw == 0 {
            Ok(HolderOrInline::Inline(decode_inline(r)?))
        } else {
            Ok(HolderOrInline::Reference(
                self.translate_inbound(registry, raw - 1)?,
            ))
        }
    }

    fn encode_holder_or_inline<T, F>(
        &self,
        registry: &str,
        holder: &HolderOrInline<T>,
        w: &mut ComponentWireWriter,
        encode_inline: F,
    ) -> Result<()>
    where
        F: FnOnce(&T, &mut ComponentWireWriter) -> Result<()>,
    {
        match holder {
            HolderOrInline::Inline(val) => {
                w.write_varint(0)?;
                encode_inline(val, w)
            }
            HolderOrInline::Reference(local) => {
                let server_id = self.translate_outbound(registry, local)?;
                let encoded = server_id
                    .checked_add(1)
                    .ok_or(Error::Limit("holder id overflow"))?;
                w.write_varint(encoded)
            }
        }
    }

    fn decode_sound_event_holder(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<HolderOrInline<InlineSoundEvent>> {
        self.decode_holder_or_inline(REGISTRY_SOUND_EVENT, r, |r| {
            let location = r.read_id()?;
            let fixed_range_bits = if r.read_bool()? {
                Some(r.read_f32_finite()?)
            } else {
                None
            };
            Ok(InlineSoundEvent {
                location,
                fixed_range_bits,
            })
        })
    }

    fn encode_sound_event_holder(
        &self,
        holder: &HolderOrInline<InlineSoundEvent>,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.encode_holder_or_inline(REGISTRY_SOUND_EVENT, holder, w, |s, w| {
            w.write_id(&s.location)?;
            match s.fixed_range_bits {
                Some(bits) => {
                    w.write_bool(true)?;
                    w.write_f32_finite(bits)
                }
                None => w.write_bool(false),
            }
        })
    }

    fn decode_suspicious_stew_effects(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<Vec<SuspiciousStewEffect>> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let server_id = r.read_varint()?;
            let effect = self.translate_inbound(REGISTRY_MOB_EFFECT, server_id)?;
            let duration = r.read_varint()?;
            if duration < 0 {
                return Err(Error::Invalid("suspicious stew effect duration negative"));
            }
            out.push(SuspiciousStewEffect { effect, duration });
        }
        Ok(out)
    }

    fn encode_suspicious_stew_effects(
        &self,
        effects: &[SuspiciousStewEffect],
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        w.write_count(effects.len(), self.limits.max_list_elements)?;
        for entry in effects {
            if entry.duration < 0 {
                return Err(Error::Invalid("suspicious stew effect duration negative"));
            }
            let server_id = self.translate_outbound(REGISTRY_MOB_EFFECT, &entry.effect)?;
            w.write_varint(server_id)?;
            w.write_varint(entry.duration)?;
        }
        Ok(())
    }

    fn decode_filterable_text(
        &self,
        r: &mut ComponentWireReader<'_>,
        max_utf16_units: usize,
    ) -> Result<FilterableText> {
        let raw = r.read_mc_string(max_utf16_units)?;
        let filtered = if r.read_bool()? {
            Some(r.read_mc_string(max_utf16_units)?)
        } else {
            None
        };
        Ok(FilterableText { raw, filtered })
    }

    fn encode_filterable_text(
        &self,
        text: &FilterableText,
        w: &mut ComponentWireWriter,
        max_utf16_units: usize,
    ) -> Result<()> {
        w.write_mc_string(&text.raw, max_utf16_units)?;
        match &text.filtered {
            Some(f) => {
                w.write_bool(true)?;
                w.write_mc_string(f, max_utf16_units)
            }
            None => w.write_bool(false),
        }
    }

    fn decode_writable_book_content(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<WritableBookContent> {
        let max_pages = MAX_WRITABLE_BOOK_PAGES.min(self.limits.max_list_elements);
        let count = r.read_count(max_pages)?;
        let mut pages = Vec::with_capacity(count);
        for _ in 0..count {
            pages.push(self.decode_filterable_text(r, MAX_WRITABLE_BOOK_PAGE_CHARS)?);
        }
        Ok(WritableBookContent { pages })
    }

    fn encode_writable_book_content(
        &self,
        book: &WritableBookContent,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        let max_pages = MAX_WRITABLE_BOOK_PAGES.min(self.limits.max_list_elements);
        w.write_count(book.pages.len(), max_pages)?;
        for page in &book.pages {
            self.encode_filterable_text(page, w, MAX_WRITABLE_BOOK_PAGE_CHARS)?;
        }
        Ok(())
    }

    fn decode_written_book_content(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<WrittenBookContent> {
        let title = self.decode_filterable_text(r, MAX_WRITTEN_BOOK_TITLE_CHARS)?;
        let author = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
        let generation = r.read_varint()?;
        if !(0..=3).contains(&generation) {
            return Err(Error::Invalid("written book generation out of range"));
        }
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut pages = Vec::with_capacity(count);
        for _ in 0..count {
            let raw = decode_nbt_value(r, nbt_budget)?;
            raw.validate_text_component_envelope()?;
            let filtered = if r.read_bool()? {
                let f = decode_nbt_value(r, nbt_budget)?;
                f.validate_text_component_envelope()?;
                Some(f)
            } else {
                None
            };
            pages.push(FilterableComponent { raw, filtered });
        }
        let resolved = r.read_bool()?;
        Ok(WrittenBookContent {
            title,
            author,
            generation,
            pages,
            resolved,
        })
    }

    fn encode_written_book_content(
        &self,
        book: &WrittenBookContent,
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        if !(0..=3).contains(&book.generation) {
            return Err(Error::Invalid("written book generation out of range"));
        }
        self.encode_filterable_text(&book.title, w, MAX_WRITTEN_BOOK_TITLE_CHARS)?;
        w.write_string(&book.author, MAX_COMPONENT_STRING_BYTES)?;
        w.write_varint(book.generation)?;
        w.write_count(book.pages.len(), self.limits.max_list_elements)?;
        for page in &book.pages {
            page.raw.validate_text_component_envelope()?;
            encode_nbt_value(&page.raw, w, nbt_budget)?;
            match &page.filtered {
                Some(f) => {
                    f.validate_text_component_envelope()?;
                    w.write_bool(true)?;
                    encode_nbt_value(f, w, nbt_budget)?;
                }
                None => w.write_bool(false)?,
            }
        }
        w.write_bool(book.resolved)
    }

    fn decode_trim(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<ArmorTrim> {
        let material = self.decode_holder_or_inline(REGISTRY_TRIM_MATERIAL, r, |r| {
            let asset_name = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
            let ingredient = self.translate_inbound(REGISTRY_ITEM, r.read_varint()?)?;
            let item_model_index_bits = r.read_f32_finite()?;
            let override_count = r.read_count(self.limits.max_list_elements)?;
            let mut seen_armor_mats = BTreeSet::new();
            let mut override_armor_materials = Vec::with_capacity(override_count);
            for _ in 0..override_count {
                let armor_mat =
                    self.translate_inbound(REGISTRY_ARMOR_MATERIAL, r.read_varint()?)?;
                if !seen_armor_mats.insert(armor_mat.id.clone()) {
                    return Err(Error::Duplicate(armor_mat.id.to_string()));
                }
                let override_asset = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                override_armor_materials.push((armor_mat, override_asset));
            }
            let description = decode_nbt_value(r, nbt_budget)?;
            description.validate_text_component_envelope()?;
            Ok(InlineTrimMaterial {
                asset_name,
                ingredient,
                item_model_index_bits,
                override_armor_materials,
                description,
            })
        })?;
        let pattern = self.decode_holder_or_inline(REGISTRY_TRIM_PATTERN, r, |r| {
            let asset_id = r.read_id()?;
            let template_item = self.translate_inbound(REGISTRY_ITEM, r.read_varint()?)?;
            let description = decode_nbt_value(r, nbt_budget)?;
            description.validate_text_component_envelope()?;
            let decal = r.read_bool()?;
            Ok(InlineTrimPattern {
                asset_id,
                template_item,
                description,
                decal,
            })
        })?;
        let show_in_tooltip = r.read_bool()?;
        Ok(ArmorTrim {
            material,
            pattern,
            show_in_tooltip,
        })
    }

    fn encode_trim(
        &self,
        trim: &ArmorTrim,
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        self.encode_holder_or_inline(REGISTRY_TRIM_MATERIAL, &trim.material, w, |m, w| {
            w.write_string(&m.asset_name, MAX_COMPONENT_STRING_BYTES)?;
            let ing_id = self.translate_outbound(REGISTRY_ITEM, &m.ingredient)?;
            w.write_varint(ing_id)?;
            w.write_f32_finite(m.item_model_index_bits)?;
            w.write_count(
                m.override_armor_materials.len(),
                self.limits.max_list_elements,
            )?;
            let mut seen_armor_mats = BTreeSet::new();
            for (armor_mat, override_asset) in &m.override_armor_materials {
                if !seen_armor_mats.insert(armor_mat.id.clone()) {
                    return Err(Error::Duplicate(armor_mat.id.to_string()));
                }
                let am_id = self.translate_outbound(REGISTRY_ARMOR_MATERIAL, armor_mat)?;
                w.write_varint(am_id)?;
                w.write_string(override_asset, MAX_COMPONENT_STRING_BYTES)?;
            }
            m.description.validate_text_component_envelope()?;
            encode_nbt_value(&m.description, w, nbt_budget)
        })?;
        self.encode_holder_or_inline(REGISTRY_TRIM_PATTERN, &trim.pattern, w, |p, w| {
            w.write_id(&p.asset_id)?;
            let tpl_id = self.translate_outbound(REGISTRY_ITEM, &p.template_item)?;
            w.write_varint(tpl_id)?;
            p.description.validate_text_component_envelope()?;
            encode_nbt_value(&p.description, w, nbt_budget)?;
            w.write_bool(p.decal)
        })?;
        w.write_bool(trim.show_in_tooltip)
    }

    fn decode_instrument(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<HolderOrInline<InlineInstrument>> {
        self.decode_holder_or_inline(REGISTRY_INSTRUMENT, r, |r| {
            let sound_event = self.decode_sound_event_holder(r)?;
            let use_duration = r.read_varint()?;
            if use_duration <= 0 {
                return Err(Error::Invalid("instrument use_duration must be positive"));
            }
            let range_bits = r.read_f32_finite()?;
            if f32::from_bits(range_bits) <= 0.0 {
                return Err(Error::Invalid("instrument range must be positive"));
            }
            Ok(InlineInstrument {
                sound_event,
                use_duration,
                range_bits,
            })
        })
    }

    fn encode_instrument(
        &self,
        inst: &HolderOrInline<InlineInstrument>,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.encode_holder_or_inline(REGISTRY_INSTRUMENT, inst, w, |i, w| {
            if i.use_duration <= 0 {
                return Err(Error::Invalid("instrument use_duration must be positive"));
            }
            if !f32::from_bits(i.range_bits).is_finite() || f32::from_bits(i.range_bits) <= 0.0 {
                return Err(Error::Invalid("instrument range must be positive"));
            }
            self.encode_sound_event_holder(&i.sound_event, w)?;
            w.write_varint(i.use_duration)?;
            w.write_f32_finite(i.range_bits)
        })
    }

    fn decode_jukebox_playable(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<JukeboxPlayable> {
        let song = if r.read_bool()? {
            let holder = self.decode_holder_or_inline(REGISTRY_JUKEBOX_SONG, r, |r| {
                let sound_event = self.decode_sound_event_holder(r)?;
                let description = decode_nbt_value(r, nbt_budget)?;
                description.validate_text_component_envelope()?;
                let length_in_seconds_bits = r.read_f32_finite()?;
                if f32::from_bits(length_in_seconds_bits) <= 0.0 {
                    return Err(Error::Invalid("jukebox song length must be positive"));
                }
                let comparator_output = r.read_varint()?;
                if !(0..=15).contains(&comparator_output) {
                    return Err(Error::Invalid(
                        "jukebox song comparator_output out of range",
                    ));
                }
                Ok(InlineJukeboxSong {
                    sound_event,
                    description,
                    length_in_seconds_bits,
                    comparator_output,
                })
            })?;
            EitherHolder::Direct(holder)
        } else {
            EitherHolder::Key(r.read_id()?)
        };
        let show_in_tooltip = r.read_bool()?;
        Ok(JukeboxPlayable {
            song,
            show_in_tooltip,
        })
    }

    fn encode_jukebox_playable(
        &self,
        jb: &JukeboxPlayable,
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        match &jb.song {
            EitherHolder::Direct(holder) => {
                w.write_bool(true)?;
                self.encode_holder_or_inline(REGISTRY_JUKEBOX_SONG, holder, w, |s, w| {
                    if !f32::from_bits(s.length_in_seconds_bits).is_finite()
                        || f32::from_bits(s.length_in_seconds_bits) <= 0.0
                    {
                        return Err(Error::Invalid("jukebox song length must be positive"));
                    }
                    if !(0..=15).contains(&s.comparator_output) {
                        return Err(Error::Invalid(
                            "jukebox song comparator_output out of range",
                        ));
                    }
                    self.encode_sound_event_holder(&s.sound_event, w)?;
                    s.description.validate_text_component_envelope()?;
                    encode_nbt_value(&s.description, w, nbt_budget)?;
                    w.write_f32_finite(s.length_in_seconds_bits)?;
                    w.write_varint(s.comparator_output)
                })?;
            }
            EitherHolder::Key(id) => {
                w.write_bool(false)?;
                w.write_id(id)?;
            }
        }
        w.write_bool(jb.show_in_tooltip)
    }

    fn decode_recipes(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<Vec<Id>> {
        match decode_nbt_value(r, nbt_budget)? {
            ItemNbt::List {
                element_type,
                values,
            } => {
                if values.len() > self.limits.max_list_elements {
                    return Err(Error::Limit("recipes component length"));
                }
                if values.is_empty() && (element_type == 0 || element_type == 8) {
                    return Ok(Vec::new());
                }
                if element_type != 8 {
                    return Err(Error::Invalid("recipes component must be NBT string list"));
                }
                let mut ids = Vec::with_capacity(values.len());
                for v in values {
                    match v {
                        ItemNbt::String(s) => {
                            let utf8 = s.to_utf8_string().ok_or(Error::Utf8)?;
                            ids.push(Id::parse(&utf8)?);
                        }
                        _ => {
                            return Err(Error::Invalid(
                                "recipes component element must be NBT string",
                            ));
                        }
                    }
                }
                Ok(ids)
            }
            _ => Err(Error::Invalid("recipes component must be an NBT list")),
        }
    }

    fn encode_recipes(
        &self,
        recipes: &[Id],
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        if recipes.len() > self.limits.max_list_elements {
            return Err(Error::Limit("recipes component length"));
        }
        let nbt = if recipes.is_empty() {
            ItemNbt::List {
                element_type: 0,
                values: Vec::new(),
            }
        } else {
            let mut values = Vec::with_capacity(recipes.len());
            for id in recipes {
                values.push(ItemNbt::String(ItemNbtString::from_utf8(id.as_str())?));
            }
            ItemNbt::List {
                element_type: 8,
                values,
            }
        };
        encode_nbt_value(&nbt, w, nbt_budget)
    }

    fn decode_lodestone_tracker(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<LodestoneTracker> {
        let target = if r.read_bool()? {
            let dimension = r.read_id()?;
            let packed_pos = r.read_i64()?;
            Some(GlobalPos {
                dimension,
                packed_pos,
            })
        } else {
            None
        };
        let tracked = r.read_bool()?;
        Ok(LodestoneTracker { target, tracked })
    }

    fn encode_lodestone_tracker(
        &self,
        tracker: &LodestoneTracker,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        match &tracker.target {
            Some(pos) => {
                w.write_bool(true)?;
                w.write_id(&pos.dimension)?;
                w.write_i64(pos.packed_pos)?;
            }
            None => w.write_bool(false)?,
        }
        w.write_bool(tracker.tracked)
    }

    fn decode_firework_explosion(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<FireworkExplosion> {
        let shape = FireworkShape::from_ordinal(r.read_varint()?)?;
        let color_count = r.read_count(self.limits.max_list_elements)?;
        let mut colors = Vec::with_capacity(color_count);
        for _ in 0..color_count {
            colors.push(r.read_i32()?);
        }
        let fade_count = r.read_count(self.limits.max_list_elements)?;
        let mut fade_colors = Vec::with_capacity(fade_count);
        for _ in 0..fade_count {
            fade_colors.push(r.read_i32()?);
        }
        let has_trail = r.read_bool()?;
        let has_twinkle = r.read_bool()?;
        Ok(FireworkExplosion {
            shape,
            colors,
            fade_colors,
            has_trail,
            has_twinkle,
        })
    }

    fn encode_firework_explosion(
        &self,
        expl: &FireworkExplosion,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        w.write_varint(expl.shape as i32)?;
        w.write_count(expl.colors.len(), self.limits.max_list_elements)?;
        for c in &expl.colors {
            w.write_i32(*c)?;
        }
        w.write_count(expl.fade_colors.len(), self.limits.max_list_elements)?;
        for c in &expl.fade_colors {
            w.write_i32(*c)?;
        }
        w.write_bool(expl.has_trail)?;
        w.write_bool(expl.has_twinkle)
    }

    fn decode_fireworks(&self, r: &mut ComponentWireReader<'_>) -> Result<Fireworks> {
        let flight_duration = r.read_varint()?;
        if !(0..=255).contains(&flight_duration) {
            return Err(Error::Invalid("fireworks flight_duration out of range"));
        }
        let max_expl = MAX_FIREWORK_EXPLOSIONS.min(self.limits.max_list_elements);
        let count = r.read_count(max_expl)?;
        let mut explosions = Vec::with_capacity(count);
        for _ in 0..count {
            explosions.push(self.decode_firework_explosion(r)?);
        }
        Ok(Fireworks {
            flight_duration,
            explosions,
        })
    }

    fn encode_fireworks(&self, fw: &Fireworks, w: &mut ComponentWireWriter) -> Result<()> {
        if !(0..=255).contains(&fw.flight_duration) {
            return Err(Error::Invalid("fireworks flight_duration out of range"));
        }
        let max_expl = MAX_FIREWORK_EXPLOSIONS.min(self.limits.max_list_elements);
        w.write_varint(fw.flight_duration)?;
        w.write_count(fw.explosions.len(), max_expl)?;
        for expl in &fw.explosions {
            self.encode_firework_explosion(expl, w)?;
        }
        Ok(())
    }

    fn decode_profile(&self, r: &mut ComponentWireReader<'_>) -> Result<ResolvableProfile> {
        let name = if r.read_bool()? {
            Some(r.read_string(MAX_PROFILE_NAME_BYTES)?)
        } else {
            None
        };
        let id = if r.read_bool()? {
            Some(r.read_exact::<16>()?)
        } else {
            None
        };
        let prop_count = r.read_count(self.limits.max_list_elements)?;
        let mut properties = Vec::with_capacity(prop_count);
        for _ in 0..prop_count {
            let prop_name = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
            let value = r.read_string(MAX_NBT_STRING_BYTES)?;
            let signature = if r.read_bool()? {
                Some(r.read_string(MAX_NBT_STRING_BYTES)?)
            } else {
                None
            };
            properties.push(ProfileProperty {
                name: prop_name,
                value,
                signature,
            });
        }
        Ok(ResolvableProfile {
            name,
            id,
            properties,
        })
    }

    fn encode_profile(
        &self,
        profile: &ResolvableProfile,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        match &profile.name {
            Some(n) => {
                w.write_bool(true)?;
                w.write_string(n, MAX_PROFILE_NAME_BYTES)?;
            }
            None => w.write_bool(false)?,
        }
        match &profile.id {
            Some(uuid) => {
                w.write_bool(true)?;
                w.write_slice(uuid)?;
            }
            None => w.write_bool(false)?,
        }
        w.write_count(profile.properties.len(), self.limits.max_list_elements)?;
        for prop in &profile.properties {
            w.write_string(&prop.name, MAX_COMPONENT_STRING_BYTES)?;
            w.write_string(&prop.value, MAX_NBT_STRING_BYTES)?;
            match &prop.signature {
                Some(sig) => {
                    w.write_bool(true)?;
                    w.write_string(sig, MAX_NBT_STRING_BYTES)?;
                }
                None => w.write_bool(false)?,
            }
        }
        Ok(())
    }

    fn decode_banner_patterns(
        &self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<Vec<BannerPatternLayer>> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut layers = Vec::with_capacity(count);
        for _ in 0..count {
            let pattern = self.decode_holder_or_inline(REGISTRY_BANNER_PATTERN, r, |r| {
                let asset_id = r.read_id()?;
                let translation_key = r.read_string(MAX_COMPONENT_STRING_BYTES)?;
                Ok(InlineBannerPattern {
                    asset_id,
                    translation_key,
                })
            })?;
            let color = DyeColor::from_ordinal(r.read_varint()?)?;
            layers.push(BannerPatternLayer { pattern, color });
        }
        Ok(layers)
    }

    fn encode_banner_patterns(
        &self,
        layers: &[BannerPatternLayer],
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        w.write_count(layers.len(), self.limits.max_list_elements)?;
        for layer in layers {
            self.encode_holder_or_inline(REGISTRY_BANNER_PATTERN, &layer.pattern, w, |p, w| {
                w.write_id(&p.asset_id)?;
                w.write_string(&p.translation_key, MAX_COMPONENT_STRING_BYTES)
            })?;
            w.write_varint(layer.color as i32)?;
        }
        Ok(())
    }

    fn decode_bees(
        &self,
        r: &mut ComponentWireReader<'_>,
        nbt_budget: &mut NbtBudget,
    ) -> Result<Vec<BeeOccupant>> {
        let count = r.read_count(self.limits.max_list_elements)?;
        let mut bees = Vec::with_capacity(count);
        for _ in 0..count {
            let entity_data = decode_nbt_compound(r, nbt_budget)?;
            let ticks_in_hive = r.read_varint()?;
            let min_ticks_in_hive = r.read_varint()?;
            if ticks_in_hive < 0 || min_ticks_in_hive < 0 {
                return Err(Error::Invalid("bee hive tick counts must be non-negative"));
            }
            bees.push(BeeOccupant {
                entity_data,
                ticks_in_hive,
                min_ticks_in_hive,
            });
        }
        Ok(bees)
    }

    fn encode_bees(
        &self,
        bees: &[BeeOccupant],
        w: &mut ComponentWireWriter,
        nbt_budget: &mut NbtBudget,
    ) -> Result<()> {
        w.write_count(bees.len(), self.limits.max_list_elements)?;
        for bee in bees {
            if bee.ticks_in_hive < 0 || bee.min_ticks_in_hive < 0 {
                return Err(Error::Invalid("bee hive tick counts must be non-negative"));
            }
            encode_nbt_compound(&bee.entity_data, w, nbt_budget)?;
            w.write_varint(bee.ticks_in_hive)?;
            w.write_varint(bee.min_ticks_in_hive)?;
        }
        Ok(())
    }
}

impl ItemRegistryLookup for ItemSemanticTranslator<'_> {
    fn translate_inbound(&self, registry: &str, server_id: i32) -> Result<LocalRegistryRef> {
        let reg_id = Id::parse(registry)?;
        let expected_pub = self.resolve_pinned_publication()?;
        match &self.backing {
            TranslationBacking::Endpoints { inbound, .. } => {
                let handle = inbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("inbound endpoint {reg_id}")))?;
                let entry = handle.translate_inbound_for_publication(
                    self.epoch,
                    &self.lifetime,
                    expected_pub,
                    server_id,
                )?;
                Ok(LocalRegistryRef::from_entry(&entry))
            }
            TranslationBacking::Snapshot(snapshot) => {
                if snapshot.is_revoked() {
                    return Err(Error::State("snapshot publication has been revoked"));
                }
                if snapshot.epoch() != self.epoch || snapshot.lifetime() != &self.lifetime {
                    return Err(Error::State("snapshot epoch or lifetime mismatch"));
                }
                if snapshot.publication_id() != expected_pub {
                    return Err(Error::State(
                        "item translator snapshot publication mismatch",
                    ));
                }
                let entry = snapshot.translate_inbound(&reg_id, server_id)?;
                Ok(LocalRegistryRef::from_entry(entry))
            }
        }
    }

    fn translate_outbound(&self, registry: &str, local: &LocalRegistryRef) -> Result<i32> {
        let reg_id = Id::parse(registry)?;
        let expected_pub = self.resolve_pinned_publication()?;
        let entry = match &self.backing {
            TranslationBacking::Endpoints { outbound, .. } => {
                let handle = outbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("outbound endpoint {reg_id}")))?;
                handle.translate_outbound_for_publication(
                    self.epoch,
                    &self.lifetime,
                    expected_pub,
                    local.local_id,
                )?
            }
            TranslationBacking::Snapshot(snapshot) => {
                if snapshot.is_revoked() {
                    return Err(Error::State("snapshot publication has been revoked"));
                }
                if snapshot.epoch() != self.epoch || snapshot.lifetime() != &self.lifetime {
                    return Err(Error::State("snapshot epoch or lifetime mismatch"));
                }
                if snapshot.publication_id() != expected_pub {
                    return Err(Error::State(
                        "item translator snapshot publication mismatch",
                    ));
                }
                snapshot
                    .translate_outbound(&reg_id, local.local_id)?
                    .clone()
            }
        };
        if entry.id != local.id {
            return Err(Error::Invalid(
                "outbound local registry ref identifier does not match published local id",
            ));
        }
        Ok(entry.server_id)
    }
}

pub(crate) struct StackBudget {
    max_depth: usize,
    max_stacks: usize,
    stacks_seen: usize,
}

impl StackBudget {
    pub(crate) fn new(limits: ItemCodecLimits) -> Self {
        Self {
            max_depth: limits.max_nesting_depth,
            max_stacks: limits.max_total_stacks,
            stacks_seen: 0,
        }
    }

    pub(crate) fn with_max_stacks(max_depth: usize, max_stacks: usize) -> Self {
        Self {
            max_depth,
            max_stacks,
            stacks_seen: 0,
        }
    }

    fn stack(&mut self, depth: usize) -> Result<()> {
        if depth > self.max_depth {
            return Err(Error::Limit("item nesting depth"));
        }
        self.stacks_seen = self
            .stacks_seen
            .checked_add(1)
            .filter(|n| *n <= self.max_stacks)
            .ok_or(Error::Limit("item total stacks"))?;
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct NbtBudget {
    nodes: usize,
    string_bytes: usize,
}

impl NbtBudget {
    fn nodes(&mut self, n: usize) -> Result<()> {
        self.nodes = self
            .nodes
            .checked_add(n)
            .filter(|total| *total <= MAX_NBT_NODES)
            .ok_or(Error::Limit("item NBT nodes"))?;
        Ok(())
    }

    fn string_bytes(&mut self, len: usize) -> Result<()> {
        if len > MAX_NBT_STRING_BYTES || len > u16::MAX as usize {
            return Err(Error::Limit("item NBT string"));
        }
        self.string_bytes = self
            .string_bytes
            .checked_add(len)
            .filter(|total| *total <= MAX_NBT_TOTAL_STRING_BYTES)
            .ok_or(Error::Limit("item NBT string total"))?;
        Ok(())
    }
}

fn decode_nbt_compound(
    r: &mut ComponentWireReader<'_>,
    budget: &mut NbtBudget,
) -> Result<Vec<(ItemNbtString, ItemNbt)>> {
    let tag_type = r.read_u8()?;
    if tag_type != 10 {
        return Err(Error::Invalid("expected network NBT compound root"));
    }
    match decode_nbt_payload(r, 10, 1, budget)? {
        ItemNbt::Compound(entries) => Ok(entries),
        _ => Err(Error::Invalid("expected network NBT compound root")),
    }
}

fn encode_nbt_compound(
    entries: &[(ItemNbtString, ItemNbt)],
    w: &mut ComponentWireWriter,
    budget: &mut NbtBudget,
) -> Result<()> {
    w.write_u8(10)?;
    encode_nbt_compound_body(entries, w, 1, budget)
}

pub(crate) fn decode_nbt_value(
    r: &mut ComponentWireReader<'_>,
    budget: &mut NbtBudget,
) -> Result<ItemNbt> {
    let tag_type = r.read_u8()?;
    decode_nbt_payload(r, tag_type, 1, budget)
}

pub(crate) fn encode_nbt_value(
    value: &ItemNbt,
    w: &mut ComponentWireWriter,
    budget: &mut NbtBudget,
) -> Result<()> {
    w.write_u8(value.tag_type())?;
    encode_nbt_payload(value, w, 1, budget)
}

fn decode_nbt_string(
    r: &mut ComponentWireReader<'_>,
    budget: &mut NbtBudget,
) -> Result<ItemNbtString> {
    let len = u16::from_be_bytes(r.read_exact::<2>()?) as usize;
    budget.string_bytes(len)?;
    let bytes = r.read_bytes(len)?;
    ItemNbtString::from_modified_utf8(bytes)
}

fn encode_nbt_string(
    s: &ItemNbtString,
    w: &mut ComponentWireWriter,
    budget: &mut NbtBudget,
) -> Result<()> {
    budget.string_bytes(s.modified_utf8.len())?;
    let len_u16 =
        u16::try_from(s.modified_utf8.len()).map_err(|_| Error::Limit("item NBT string"))?;
    w.write_slice(&len_u16.to_be_bytes())?;
    w.write_slice(&s.modified_utf8)
}

fn decode_nbt_payload(
    r: &mut ComponentWireReader<'_>,
    tag_type: u8,
    depth: usize,
    budget: &mut NbtBudget,
) -> Result<ItemNbt> {
    if depth > MAX_NBT_DEPTH {
        return Err(Error::Limit("item NBT depth"));
    }
    budget.nodes(1)?;
    match tag_type {
        1 => Ok(ItemNbt::Byte(r.read_i8()?)),
        2 => Ok(ItemNbt::Short(r.read_i16()?)),
        3 => Ok(ItemNbt::Int(r.read_i32()?)),
        4 => Ok(ItemNbt::Long(r.read_i64()?)),
        5 => Ok(ItemNbt::FloatBits(u32::from_be_bytes(r.read_exact::<4>()?))),
        6 => Ok(ItemNbt::DoubleBits(u64::from_be_bytes(
            r.read_exact::<8>()?,
        ))),
        7 => {
            let len = decode_nbt_len(r)?;
            budget.nodes(len)?;
            let mut values = Vec::with_capacity(len.min(r.remaining()));
            for _ in 0..len {
                values.push(r.read_i8()?);
            }
            Ok(ItemNbt::ByteArray(values))
        }
        8 => Ok(ItemNbt::String(decode_nbt_string(r, budget)?)),
        9 => {
            let element_type = r.read_u8()?;
            let len = decode_nbt_len(r)?;
            if element_type > 12 {
                return Err(Error::Invalid("item NBT list element type"));
            }
            if element_type == 0 && len > 0 {
                return Err(Error::Invalid("non-empty TAG_End NBT list"));
            }
            let mut values = Vec::with_capacity(len.min(r.remaining()).min(64));
            for _ in 0..len {
                values.push(decode_nbt_payload(r, element_type, depth + 1, budget)?);
            }
            Ok(ItemNbt::List {
                element_type,
                values,
            })
        }
        10 => {
            let mut entries = Vec::new();
            let mut keys: BTreeSet<Vec<u16>> = BTreeSet::new();
            loop {
                let kind = r.read_u8()?;
                if kind == 0 {
                    return Ok(ItemNbt::Compound(entries));
                }
                if entries.len() >= MAX_NBT_COLLECTION_LEN {
                    return Err(Error::Limit("item NBT compound entries"));
                }
                let key = decode_nbt_string(r, budget)?;
                if !keys.insert(key.utf16.clone()) {
                    return Err(Error::Duplicate("item NBT compound key".into()));
                }
                let value = decode_nbt_payload(r, kind, depth + 1, budget)?;
                entries.push((key, value));
            }
        }
        11 => {
            let len = decode_nbt_len(r)?;
            budget.nodes(len)?;
            let mut values = Vec::with_capacity(len.min(r.remaining() / 4));
            for _ in 0..len {
                values.push(r.read_i32()?);
            }
            Ok(ItemNbt::IntArray(values))
        }
        12 => {
            let len = decode_nbt_len(r)?;
            budget.nodes(len)?;
            let mut values = Vec::with_capacity(len.min(r.remaining() / 8));
            for _ in 0..len {
                values.push(r.read_i64()?);
            }
            Ok(ItemNbt::LongArray(values))
        }
        _ => Err(Error::Invalid("item NBT tag type")),
    }
}

fn encode_nbt_compound_body(
    entries: &[(ItemNbtString, ItemNbt)],
    w: &mut ComponentWireWriter,
    depth: usize,
    budget: &mut NbtBudget,
) -> Result<()> {
    if depth > MAX_NBT_DEPTH {
        return Err(Error::Limit("item NBT depth"));
    }
    if entries.len() > MAX_NBT_COLLECTION_LEN {
        return Err(Error::Limit("item NBT compound entries"));
    }
    budget.nodes(1)?;
    let mut keys: BTreeSet<&[u16]> = BTreeSet::new();
    for (key, value) in entries {
        if !keys.insert(key.utf16.as_slice()) {
            return Err(Error::Duplicate("item NBT compound key".into()));
        }
        w.write_u8(value.tag_type())?;
        encode_nbt_string(key, w, budget)?;
        encode_nbt_payload(value, w, depth + 1, budget)?;
    }
    w.write_u8(0)
}

fn encode_nbt_payload(
    value: &ItemNbt,
    w: &mut ComponentWireWriter,
    depth: usize,
    budget: &mut NbtBudget,
) -> Result<()> {
    if depth > MAX_NBT_DEPTH {
        return Err(Error::Limit("item NBT depth"));
    }
    match value {
        ItemNbt::Byte(v) => {
            budget.nodes(1)?;
            w.write_i8(*v)
        }
        ItemNbt::Short(v) => {
            budget.nodes(1)?;
            w.write_i16(*v)
        }
        ItemNbt::Int(v) => {
            budget.nodes(1)?;
            w.write_i32(*v)
        }
        ItemNbt::Long(v) => {
            budget.nodes(1)?;
            w.write_i64(*v)
        }
        ItemNbt::FloatBits(bits) => {
            budget.nodes(1)?;
            w.write_slice(&bits.to_be_bytes())
        }
        ItemNbt::DoubleBits(bits) => {
            budget.nodes(1)?;
            w.write_slice(&bits.to_be_bytes())
        }
        ItemNbt::ByteArray(values) => {
            if values.len() > MAX_NBT_COLLECTION_LEN {
                return Err(Error::Limit("item NBT array length"));
            }
            budget.nodes(1 + values.len())?;
            let len =
                i32::try_from(values.len()).map_err(|_| Error::Limit("item NBT array length"))?;
            w.write_i32(len)?;
            for v in values {
                w.write_i8(*v)?;
            }
            Ok(())
        }
        ItemNbt::String(s) => {
            budget.nodes(1)?;
            encode_nbt_string(s, w, budget)
        }
        ItemNbt::List {
            element_type,
            values,
        } => {
            if *element_type > 12 {
                return Err(Error::Invalid("item NBT list element type"));
            }
            if *element_type == 0 && !values.is_empty() {
                return Err(Error::Invalid("non-empty TAG_End NBT list"));
            }
            if values.len() > MAX_NBT_COLLECTION_LEN {
                return Err(Error::Limit("item NBT list length"));
            }
            budget.nodes(1)?;
            w.write_u8(*element_type)?;
            let len =
                i32::try_from(values.len()).map_err(|_| Error::Limit("item NBT list length"))?;
            w.write_i32(len)?;
            for item in values {
                if item.tag_type() != *element_type {
                    return Err(Error::Invalid("item NBT list element type mismatch"));
                }
                encode_nbt_payload(item, w, depth + 1, budget)?;
            }
            Ok(())
        }
        ItemNbt::Compound(entries) => encode_nbt_compound_body(entries, w, depth, budget),
        ItemNbt::IntArray(values) => {
            if values.len() > MAX_NBT_COLLECTION_LEN {
                return Err(Error::Limit("item NBT array length"));
            }
            budget.nodes(1 + values.len())?;
            let len =
                i32::try_from(values.len()).map_err(|_| Error::Limit("item NBT array length"))?;
            w.write_i32(len)?;
            for v in values {
                w.write_i32(*v)?;
            }
            Ok(())
        }
        ItemNbt::LongArray(values) => {
            if values.len() > MAX_NBT_COLLECTION_LEN {
                return Err(Error::Limit("item NBT array length"));
            }
            budget.nodes(1 + values.len())?;
            let len =
                i32::try_from(values.len()).map_err(|_| Error::Limit("item NBT array length"))?;
            w.write_i32(len)?;
            for v in values {
                w.write_i64(*v)?;
            }
            Ok(())
        }
    }
}

fn decode_nbt_len(r: &mut ComponentWireReader<'_>) -> Result<usize> {
    let n = r.read_i32()?;
    if n < 0 || n as usize > MAX_NBT_COLLECTION_LEN {
        return Err(Error::Limit("item NBT collection length"));
    }
    Ok(n as usize)
}

fn decode_modified_utf8(bytes: &[u8]) -> Result<Vec<u16>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let a = bytes[i];
        match a >> 4 {
            0..=7 => {
                out.push(a as u16);
                i += 1;
            }
            12 | 13 => {
                let b = *bytes.get(i + 1).ok_or(Error::Utf8)?;
                if b & 0xC0 != 0x80 {
                    return Err(Error::Utf8);
                }
                out.push((((a & 0x1F) as u16) << 6) | ((b & 0x3F) as u16));
                i += 2;
            }
            14 => {
                let b = *bytes.get(i + 1).ok_or(Error::Utf8)?;
                let c = *bytes.get(i + 2).ok_or(Error::Utf8)?;
                if b & 0xC0 != 0x80 || c & 0xC0 != 0x80 {
                    return Err(Error::Utf8);
                }
                out.push(
                    (((a & 0x0F) as u16) << 12) | (((b & 0x3F) as u16) << 6) | ((c & 0x3F) as u16),
                );
                i += 3;
            }
            _ => return Err(Error::Utf8),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_transaction::{
        AliasPolicy, ContentDomain, ContentEntrySpec, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        SupportedContentInventory, SupportedRegistrySpec,
    };
    use crate::registry::Snapshot;
    use crate::registry_sync::RegistrySyncHost;

    #[test]
    fn snapshot_live_publication_id_enforces_pinned_publication() {
        let lifetime =
            ContentLifetime::new("1.21.1", 767, "21.1.248", 1, "snap-pin-live-pub").unwrap();
        let mut specs = Vec::new();
        let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
        let mut snapshots = BTreeMap::new();

        for (reg_name, domain, entry_name) in [
            (REGISTRY_ITEM, ContentDomain::Item, "minecraft:air"),
            (
                REGISTRY_DATA_COMPONENT_TYPE,
                ContentDomain::DataComponentType,
                "minecraft:custom_data",
            ),
        ] {
            let in_path = PacketPath::new(
                domain.clone(),
                PacketDirection::Inbound,
                &format!("horizon:in_{}", reg_name.replace(':', "_")),
            )
            .unwrap();
            let out_path = PacketPath::new(
                domain.clone(),
                PacketDirection::Outbound,
                &format!("horizon:out_{}", reg_name.replace(':', "_")),
            )
            .unwrap();
            consumers.push(Box::new(ItemEndpointHandle::new(in_path.clone())));
            consumers.push(Box::new(ItemEndpointHandle::new(out_path.clone())));
            specs.push(
                SupportedRegistrySpec::new(
                    domain,
                    true,
                    BTreeSet::from([in_path, out_path]),
                    vec![ContentEntrySpec::both_ways(entry_name, 0, 1, "items-v1").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
            let reg_id = Id::parse(reg_name).unwrap();
            snapshots.insert(
                reg_id.clone(),
                Snapshot {
                    registry: reg_id,
                    ids: BTreeMap::from([(0, Id::parse(entry_name).unwrap())]),
                    aliases: BTreeMap::new(),
                },
            );
        }

        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            specs,
        )
        .unwrap();
        let mut host = ContentTransactionHost::new(inventory, consumers).unwrap();
        let staged = host.validate_content(1, &snapshots).unwrap();
        host.commit_atomically(1, staged).unwrap();
        let snap = host.active_snapshot().unwrap();
        let real_pub = snap.publication_id();

        let tx_snap = ItemSemanticTranslator::from_snapshot(
            1,
            lifetime,
            ItemCodecLimits::default(),
            snap,
            CustomComponentRegistry::new(),
        )
        .unwrap();
        assert_eq!(tx_snap.live_publication_id().unwrap(), real_pub);

        let pinned_same = tx_snap.pinned_to_publication(real_pub);
        assert_eq!(pinned_same.live_publication_id().unwrap(), real_pub);

        let pinned_other = tx_snap.pinned_to_publication(real_pub.wrapping_add(1).max(1));
        assert!(matches!(
            pinned_other.live_publication_id(),
            Err(Error::State(_))
        ));
    }
}
