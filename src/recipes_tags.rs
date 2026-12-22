//! Bidirectional semantic translation, wire codecs, and complete content-bearing
//! packet/registry surface audit for Minecraft 1.21.1 (protocol 767) /
//! NeoForge 21.1.248 recipes, tags, menus, and remaining content-bearing paths
//! (`GOAL.md` step 23, `recipes-tags`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! This module implements:
//! - **Complete content-bearing surface audit & pre-finish enforcement gate**:
//!   [`CONTENT_SURFACE_AUDIT`], [`ContentSurfaceEntry`], [`ContentSurfaceDisposition`],
//!   and [`ContentSurfaceGate::verify_before_finish`] classify the complete MC 1.21.1
//!   / NeoForge 21.1.248 content-bearing packet, registry, and serializer surface across
//!   Configuration and Play phases, ensuring every relevant ID/semantic path is either
//!   implemented across Steps 20–23 or explicitly rejected fail-closed before finish.
//! - **Transactional Step 19 packet-path integration**:
//!   [`RecipesTagsEndpointHandle`] wraps [`PacketPathEndpoint`] as a single-owner
//!   [`ContentPacketPathConsumer`] participating in [`crate::content_transaction::ContentTransactionHost`]
//!   two-phase commit (`stage` -> `activate`), panic-safe rollback, lifetime rotation,
//!   and epoch revocation, exposing read-only [`RecipesTagsEndpointReader`] handles
//!   via [`RecipesTagsEndpointHandle::reader`]. [`RecipesTagsTranslator`] binds
//!   symmetrically to live endpoint readers or an immutable [`PublishedContentSnapshot`]
//!   alongside Step 20's [`ItemSemanticTranslator`] (and optionally Step 21's
//!   [`BlockStateTable`]), enforcing a single common content publication identity.
//! - **Tags (`ClientboundUpdateTagsPacket` / `TagNetworkSerialization`)**:
//!   Bidirectional wire codecs for both `Phase::Configuration` and `Phase::Play`
//!   translating every numeric entry ID through the active published registry table
//!   for that registry (rejecting unbound registries, duplicates, negative IDs, or
//!   unknown entries with zero passthrough), plus [`TagIndex`] for membership lookups.
//! - **Recipes (`ClientboundUpdateRecipesPacket`, recipe book & ghost/place packets)**:
//!   All 23 built-in MC 1.21.1 `RecipeSerializer` types, vanilla and NeoForge 21.1.248
//!   custom [`Ingredient`] wire codecs ([`CustomIngredientCodec`] in [`RecipesTagsCustomCodecs`],
//!   with recursive nesting bounded by `max_ingredient_depth`),
//!   explicitly registered modded recipe serializers ([`CustomRecipeSerializerCodec`] in
//!   [`RecipesTagsCustomCodecs`]), publication-bound [`RecipeIndex`], and verified bidirectional
//!   codecs for `PlaceGhostRecipePacket`, `PlaceRecipePacket`, `RecipeBookSeenRecipePacket`, and
//!   `RecipeBookUpdatePacket`.
//! - **Menus & merchant offers**:
//!   `OpenScreenPacket`, NeoForge extended `ExtendedOpenScreenPacket` (`neoforge:advanced_open_screen`
//!   / `IMenuTypeExtension` via [`CustomMenuDataAdapter`] in [`RecipesTagsCustomCodecs`]),
//!   `ContainerButtonClickPacket`,
//!   `ContainerSetDataPacket`, `ContainerClosePacket`, and `MerchantOffersPacket`
//!   (including exact MC 1.21.1 `ItemCost` with `DataComponentExactPredicate`).
//! - **Remaining content-bearing play paths**:
//!   `SoundPacket` (`minecraft:sound_event`), `UpdateMobEffectPacket` /
//!   `RemoveMobEffectPacket` (`minecraft:mob_effect`), `UpdateAttributesPacket`
//!   (`minecraft:attribute`), `LevelParticlesPacket` (`minecraft:particle_type` with
//!   simple, block-state, item-stack, dust, color/entity_effect, and custom particle adapters), and
//!   `AwardStatsPacket` (`minecraft:stat_type` dispatching into `minecraft:block`,
//!   `minecraft:item`, `minecraft:entity_type`, and `minecraft:custom_stat`).
//!
//! This module does NOT alter either production finish refusal (`Loader::finish_configuration`,
//! `ConfigurationTaskRunner::finish_configuration`, or the Horizon engine latch) and does
//! NOT enable any default opt-out. The client still CANNOT JOIN.

use crate::{
    blocks::BlockStateTable,
    codec::{Id, Phase},
    content_transaction::{
        ContentDomain, ContentLifetime, ContentPacketPathConsumer, PacketDirection, PacketPath,
        PacketPathEndpoint, PublishedContentSnapshot, PublishedRegistryTable,
    },
    items::{
        decode_nbt_value, encode_nbt_value, AttributeOperation, ComponentWireReader,
        ComponentWireWriter, DataComponentEntry, HolderOrInline, InlineSoundEvent, ItemNbt,
        ItemRegistryLookup, ItemSemanticTranslator, LocalRegistryRef, NbtBudget, NonEmptyItemStack,
        StackBudget, REGISTRY_ATTRIBUTE, REGISTRY_BLOCK, REGISTRY_DATA_COMPONENT_TYPE,
        REGISTRY_ITEM, REGISTRY_MOB_EFFECT, REGISTRY_SOUND_EVENT,
    },
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_TRANSLATOR_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_RECIPE_SET_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Canonical registry ID for recipe types (`BuiltInRegistries.RECIPE_TYPE`).
pub const REGISTRY_RECIPE_TYPE: &str = "minecraft:recipe_type";
/// Canonical registry ID for recipe serializers (`BuiltInRegistries.RECIPE_SERIALIZER`).
pub const REGISTRY_RECIPE_SERIALIZER: &str = "minecraft:recipe_serializer";
/// Canonical registry ID for menu/screen types (`BuiltInRegistries.MENU`).
pub const REGISTRY_MENU: &str = "minecraft:menu";
/// Canonical registry ID for entity types (`BuiltInRegistries.ENTITY_TYPE`).
pub const REGISTRY_ENTITY_TYPE: &str = "minecraft:entity_type";
/// Canonical registry ID for fluids (`BuiltInRegistries.FLUID`).
pub const REGISTRY_FLUID: &str = "minecraft:fluid";
/// Canonical registry ID for particle types (`BuiltInRegistries.PARTICLE_TYPE`).
pub const REGISTRY_PARTICLE_TYPE: &str = "minecraft:particle_type";
/// Canonical registry ID for statistic types (`BuiltInRegistries.STAT_TYPE`).
pub const REGISTRY_STAT_TYPE: &str = "minecraft:stat_type";
/// Canonical registry ID for custom statistics (`BuiltInRegistries.CUSTOM_STAT`).
pub const REGISTRY_CUSTOM_STAT: &str = "minecraft:custom_stat";
/// Canonical NeoForge 21.1.248 registry ID for custom ingredient serializers.
pub const REGISTRY_INGREDIENT_SERIALIZER: &str = "neoforge:ingredient_serializer";

/// NeoForge 21.1.248 extended open-screen payload channel (`IMenuTypeExtension`).
pub const NEOFORGE_OPEN_SCREEN_CHANNEL: &str = "neoforge:advanced_open_screen";

/// Canonical packet path ID for inbound recipe-type translation.
pub const RECIPE_TYPE_INBOUND_PATH_ID: &str = "horizon:recipe_type_inbound";
/// Canonical packet path ID for outbound recipe-type translation.
pub const RECIPE_TYPE_OUTBOUND_PATH_ID: &str = "horizon:recipe_type_outbound";
/// Canonical packet path ID for inbound recipe-serializer translation.
pub const RECIPE_SERIALIZER_INBOUND_PATH_ID: &str = "horizon:recipe_serializer_inbound";
/// Canonical packet path ID for outbound recipe-serializer translation.
pub const RECIPE_SERIALIZER_OUTBOUND_PATH_ID: &str = "horizon:recipe_serializer_outbound";
/// Canonical packet path ID for inbound menu-type translation.
pub const MENU_TYPE_INBOUND_PATH_ID: &str = "horizon:menu_type_inbound";
/// Canonical packet path ID for outbound menu-type translation.
pub const MENU_TYPE_OUTBOUND_PATH_ID: &str = "horizon:menu_type_outbound";

/// Hard ceiling on a single recipe/tag/menu/content packet wire buffer (1 MiB,
/// sufficient for full MC 1.21.1 stock `ClientboundUpdateRecipesPacket` payloads).
pub const MAX_RECIPES_TAGS_PACKET_BYTES: usize = 1_048_576;
/// Hard ceiling on total item stacks decoded/encoded within a single
/// `ClientboundUpdateRecipesPacket` (separate from per-item-packet `ItemCodecLimits`).
pub const MAX_RECIPE_PACKET_STACKS: usize = 32_768;
/// Default bounded item-stack budget for a single `ClientboundUpdateRecipesPacket`,
/// sized comfortably above stock MC 1.21.1 (~1,249 recipes with result + ingredient stacks).
pub const DEFAULT_RECIPE_PACKET_STACKS: usize = 16_384;
/// Hard ceiling on registries carried in one `UpdateTagsPacket`.
pub const MAX_TAG_REGISTRIES: usize = 128;
/// Hard ceiling on tags within one registry in `UpdateTagsPacket`.
pub const MAX_TAGS_PER_REGISTRY: usize = 2_048;
/// Hard ceiling on numeric entry IDs in a single tag.
pub const MAX_ENTRIES_PER_TAG: usize = 4_096;
/// Hard ceiling on total numeric entry IDs across an entire `UpdateTagsPacket`.
pub const MAX_TOTAL_TAG_ENTRIES: usize = 65_536;
/// Hard ceiling on recipes carried in one `UpdateRecipesPacket`.
pub const MAX_RECIPES: usize = 4_096;
/// Hard ceiling on shaped crafting grid width or height (supports modded grids up to 9x9).
pub const MAX_CRAFTING_GRID_DIM: usize = 9;
/// Hard ceiling on ingredients in a shapeless crafting recipe.
pub const MAX_SHAPELESS_INGREDIENTS: usize = 64;
/// Hard ceiling on `ItemStack` alternatives in one vanilla `Ingredient`.
pub const MAX_INGREDIENT_ITEMS: usize = 256;
/// Hard ceiling on recursive custom ingredient nesting depth
/// (e.g. NeoForge `CompoundIngredient` / `IntersectionIngredient` / `DifferenceIngredient`).
pub const MAX_INGREDIENT_DEPTH: usize = 32;
/// Hard ceiling on recipe IDs in one `RecipeBookUpdatePacket` list.
pub const MAX_RECIPE_BOOK_ENTRIES: usize = 4_096;
/// Hard ceiling on offers in one `MerchantOffersPacket`.
pub const MAX_MERCHANT_OFFERS: usize = 128;
/// Hard ceiling on predicate components in one `ItemCost`.
pub const MAX_MERCHANT_PREDICATE_COMPONENTS: usize = 64;
/// Hard ceiling on UTF-8 bytes in a recipe group string.
pub const MAX_RECIPE_STRING_BYTES: usize = 1_024;
/// Hard ceiling on opaque custom recipe payload bytes.
pub const MAX_CUSTOM_RECIPE_BYTES: usize = 32_767;
/// Hard ceiling on opaque custom ingredient payload bytes.
pub const MAX_CUSTOM_INGREDIENT_BYTES: usize = 16_384;
/// Hard ceiling on opaque NeoForge extended menu data bytes.
pub const MAX_EXTENDED_MENU_DATA_BYTES: usize = 32_767;
/// Hard ceiling on opaque custom particle payload bytes.
pub const MAX_CUSTOM_PARTICLE_BYTES: usize = 4_096;
/// Hard ceiling on attributes in one `UpdateAttributesPacket`.
pub const MAX_UPDATE_ATTRIBUTES: usize = 128;
/// Hard ceiling on modifiers per attribute in `UpdateAttributesPacket`.
pub const MAX_ATTRIBUTE_MODIFIERS: usize = 128;
/// Hard ceiling on stat entries in one `AwardStatsPacket`.
pub const MAX_AWARD_STATS: usize = 1_024;

/// All 23 built-in Minecraft 1.21.1 `BuiltInRegistries.RECIPE_SERIALIZER` identifiers.
pub const BUILTIN_RECIPE_SERIALIZERS: &[&str] = &[
    "minecraft:crafting_shaped",
    "minecraft:crafting_shapeless",
    "minecraft:crafting_special_armordye",
    "minecraft:crafting_special_bookcloning",
    "minecraft:crafting_special_mapcloning",
    "minecraft:crafting_special_mapextending",
    "minecraft:crafting_special_firework_rocket",
    "minecraft:crafting_special_firework_star",
    "minecraft:crafting_special_firework_star_fade",
    "minecraft:crafting_special_tippedarrow",
    "minecraft:crafting_special_bannerduplicate",
    "minecraft:crafting_special_shielddecoration",
    "minecraft:crafting_special_shulkerboxcoloring",
    "minecraft:crafting_special_suspiciousstew",
    "minecraft:crafting_special_repairitem",
    "minecraft:crafting_decorated_pot",
    "minecraft:smelting",
    "minecraft:blasting",
    "minecraft:smoking",
    "minecraft:campfire_cooking",
    "minecraft:stonecutting",
    "minecraft:smithing_transform",
    "minecraft:smithing_trim",
];

/// Built-in MC 1.21.1 `ParticleType` identifiers that carry a `BlockState` VarInt payload.
pub const BLOCK_STATE_PARTICLE_TYPES: &[&str] = &[
    "minecraft:block",
    "minecraft:block_marker",
    "minecraft:falling_dust",
    "minecraft:dust_pillar",
];

/// Built-in MC 1.21.1 `ParticleType` identifiers that carry complex non-simple payloads
/// not implemented by built-in decoders (must use [`CustomParticleCodec`] or fail closed).
pub const COMPLEX_UNSUPPORTED_BUILTIN_PARTICLES: &[&str] = &[
    "minecraft:dust_color_transition",
    "minecraft:sculk_charge",
    "minecraft:shriek",
    "minecraft:vibration",
];

/// Complete allowlist of MC 1.21.1 (`protocol 767`) built-in `SimpleParticleType`
/// identifiers (zero extra payload bytes on the wire).
pub const BUILTIN_SIMPLE_PARTICLE_TYPES: &[&str] = &[
    "minecraft:angry_villager",
    "minecraft:ash",
    "minecraft:bubble",
    "minecraft:bubble_column_up",
    "minecraft:bubble_pop",
    "minecraft:campfire_cosy_smoke",
    "minecraft:campfire_signal_smoke",
    "minecraft:cherry_leaves",
    "minecraft:cloud",
    "minecraft:composter",
    "minecraft:crimson_spore",
    "minecraft:crit",
    "minecraft:current_down",
    "minecraft:damage_indicator",
    "minecraft:dolphin",
    "minecraft:dragon_breath",
    "minecraft:dripping_dripstone_lava",
    "minecraft:dripping_dripstone_water",
    "minecraft:dripping_honey",
    "minecraft:dripping_lava",
    "minecraft:dripping_obsidian_tear",
    "minecraft:dripping_water",
    "minecraft:dust_plume",
    "minecraft:effect",
    "minecraft:egg_crack",
    "minecraft:elder_guardian",
    "minecraft:electric_spark",
    "minecraft:enchant",
    "minecraft:enchanted_hit",
    "minecraft:end_rod",
    "minecraft:explosion",
    "minecraft:explosion_emitter",
    "minecraft:falling_dripstone_lava",
    "minecraft:falling_dripstone_water",
    "minecraft:falling_honey",
    "minecraft:falling_lava",
    "minecraft:falling_nectar",
    "minecraft:falling_obsidian_tear",
    "minecraft:falling_spore_blossom",
    "minecraft:falling_water",
    "minecraft:firework",
    "minecraft:fishing",
    "minecraft:flame",
    "minecraft:flash",
    "minecraft:glow",
    "minecraft:glow_squid_ink",
    "minecraft:gust",
    "minecraft:gust_emitter_large",
    "minecraft:gust_emitter_small",
    "minecraft:happy_villager",
    "minecraft:heart",
    "minecraft:infested",
    "minecraft:instant_effect",
    "minecraft:item_cobweb",
    "minecraft:item_slime",
    "minecraft:item_snowball",
    "minecraft:landing_honey",
    "minecraft:landing_lava",
    "minecraft:landing_obsidian_tear",
    "minecraft:large_smoke",
    "minecraft:lava",
    "minecraft:mycelium",
    "minecraft:nautilus",
    "minecraft:note",
    "minecraft:ominous_spawning",
    "minecraft:poof",
    "minecraft:portal",
    "minecraft:raid_omen",
    "minecraft:rain",
    "minecraft:reverse_portal",
    "minecraft:scrape",
    "minecraft:sculk_charge_pop",
    "minecraft:sculk_soul",
    "minecraft:small_flame",
    "minecraft:small_gust",
    "minecraft:smoke",
    "minecraft:sneeze",
    "minecraft:snowflake",
    "minecraft:sonic_boom",
    "minecraft:soul",
    "minecraft:soul_fire_flame",
    "minecraft:spit",
    "minecraft:splash",
    "minecraft:spore_blossom_air",
    "minecraft:squid_ink",
    "minecraft:sweep_attack",
    "minecraft:totem_of_undying",
    "minecraft:trial_omen",
    "minecraft:trial_spawner_detection",
    "minecraft:trial_spawner_detection_ominous",
    "minecraft:underwater",
    "minecraft:vault_connection",
    "minecraft:warped_spore",
    "minecraft:wax_off",
    "minecraft:wax_on",
    "minecraft:white_ash",
    "minecraft:white_smoke",
    "minecraft:witch",
];

/// Returns `true` if `id` is one of the 23 built-in MC 1.21.1 recipe serializers.
pub fn is_builtin_recipe_serializer(id: &str) -> bool {
    BUILTIN_RECIPE_SERIALIZERS.contains(&id)
}

/// Returns `true` if `id` is one of the 14 built-in MC 1.21.1 `SimpleCraftingRecipeSerializer`s.
pub fn is_builtin_special_crafting_serializer(id: &str) -> bool {
    matches!(
        id,
        "minecraft:crafting_special_armordye"
            | "minecraft:crafting_special_bookcloning"
            | "minecraft:crafting_special_mapcloning"
            | "minecraft:crafting_special_mapextending"
            | "minecraft:crafting_special_firework_rocket"
            | "minecraft:crafting_special_firework_star"
            | "minecraft:crafting_special_firework_star_fade"
            | "minecraft:crafting_special_tippedarrow"
            | "minecraft:crafting_special_bannerduplicate"
            | "minecraft:crafting_special_shielddecoration"
            | "minecraft:crafting_special_shulkerboxcoloring"
            | "minecraft:crafting_special_suspiciousstew"
            | "minecraft:crafting_special_repairitem"
            | "minecraft:crafting_decorated_pot"
    )
}

/// Local safety bounds for Step 23 recipe, tag, menu, and remaining content codecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecipesTagsLimits {
    pub max_packet_bytes: usize,
    pub max_tag_registries: usize,
    pub max_tags_per_registry: usize,
    pub max_entries_per_tag: usize,
    pub max_total_tag_entries: usize,
    pub max_recipes: usize,
    pub max_recipe_packet_stacks: usize,
    pub max_crafting_grid_dim: usize,
    pub max_shapeless_ingredients: usize,
    pub max_ingredient_items: usize,
    pub max_ingredient_depth: usize,
    pub max_recipe_book_entries: usize,
    pub max_merchant_offers: usize,
    pub max_merchant_predicate_components: usize,
    pub max_recipe_string_bytes: usize,
    pub max_custom_recipe_bytes: usize,
    pub max_custom_ingredient_bytes: usize,
    pub max_extended_menu_data_bytes: usize,
    pub max_custom_particle_bytes: usize,
    pub max_update_attributes: usize,
    pub max_attribute_modifiers: usize,
    pub max_award_stats: usize,
}

impl Default for RecipesTagsLimits {
    fn default() -> Self {
        Self {
            max_packet_bytes: MAX_RECIPES_TAGS_PACKET_BYTES,
            max_tag_registries: MAX_TAG_REGISTRIES,
            max_tags_per_registry: MAX_TAGS_PER_REGISTRY,
            max_entries_per_tag: MAX_ENTRIES_PER_TAG,
            max_total_tag_entries: MAX_TOTAL_TAG_ENTRIES,
            max_recipes: MAX_RECIPES,
            max_recipe_packet_stacks: DEFAULT_RECIPE_PACKET_STACKS,
            max_crafting_grid_dim: MAX_CRAFTING_GRID_DIM,
            max_shapeless_ingredients: MAX_SHAPELESS_INGREDIENTS,
            max_ingredient_items: MAX_INGREDIENT_ITEMS,
            max_ingredient_depth: MAX_INGREDIENT_DEPTH,
            max_recipe_book_entries: MAX_RECIPE_BOOK_ENTRIES,
            max_merchant_offers: MAX_MERCHANT_OFFERS,
            max_merchant_predicate_components: MAX_MERCHANT_PREDICATE_COMPONENTS,
            max_recipe_string_bytes: MAX_RECIPE_STRING_BYTES,
            max_custom_recipe_bytes: MAX_CUSTOM_RECIPE_BYTES,
            max_custom_ingredient_bytes: MAX_CUSTOM_INGREDIENT_BYTES,
            max_extended_menu_data_bytes: MAX_EXTENDED_MENU_DATA_BYTES,
            max_custom_particle_bytes: MAX_CUSTOM_PARTICLE_BYTES,
            max_update_attributes: MAX_UPDATE_ATTRIBUTES,
            max_attribute_modifiers: MAX_ATTRIBUTE_MODIFIERS,
            max_award_stats: MAX_AWARD_STATS,
        }
    }
}

impl RecipesTagsLimits {
    /// Validate that every configured limit is non-zero and within its hard ceiling.
    pub fn validate(&self) -> Result<()> {
        let checks = [
            (
                self.max_packet_bytes,
                MAX_RECIPES_TAGS_PACKET_BYTES,
                "max_packet_bytes",
            ),
            (
                self.max_tag_registries,
                MAX_TAG_REGISTRIES,
                "max_tag_registries",
            ),
            (
                self.max_tags_per_registry,
                MAX_TAGS_PER_REGISTRY,
                "max_tags_per_registry",
            ),
            (
                self.max_entries_per_tag,
                MAX_ENTRIES_PER_TAG,
                "max_entries_per_tag",
            ),
            (
                self.max_total_tag_entries,
                MAX_TOTAL_TAG_ENTRIES,
                "max_total_tag_entries",
            ),
            (self.max_recipes, MAX_RECIPES, "max_recipes"),
            (
                self.max_recipe_packet_stacks,
                MAX_RECIPE_PACKET_STACKS,
                "max_recipe_packet_stacks",
            ),
            (
                self.max_crafting_grid_dim,
                MAX_CRAFTING_GRID_DIM,
                "max_crafting_grid_dim",
            ),
            (
                self.max_shapeless_ingredients,
                MAX_SHAPELESS_INGREDIENTS,
                "max_shapeless_ingredients",
            ),
            (
                self.max_ingredient_items,
                MAX_INGREDIENT_ITEMS,
                "max_ingredient_items",
            ),
            (
                self.max_ingredient_depth,
                MAX_INGREDIENT_DEPTH,
                "max_ingredient_depth",
            ),
            (
                self.max_recipe_book_entries,
                MAX_RECIPE_BOOK_ENTRIES,
                "max_recipe_book_entries",
            ),
            (
                self.max_merchant_offers,
                MAX_MERCHANT_OFFERS,
                "max_merchant_offers",
            ),
            (
                self.max_merchant_predicate_components,
                MAX_MERCHANT_PREDICATE_COMPONENTS,
                "max_merchant_predicate_components",
            ),
            (
                self.max_recipe_string_bytes,
                MAX_RECIPE_STRING_BYTES,
                "max_recipe_string_bytes",
            ),
            (
                self.max_custom_recipe_bytes,
                MAX_CUSTOM_RECIPE_BYTES,
                "max_custom_recipe_bytes",
            ),
            (
                self.max_custom_ingredient_bytes,
                MAX_CUSTOM_INGREDIENT_BYTES,
                "max_custom_ingredient_bytes",
            ),
            (
                self.max_extended_menu_data_bytes,
                MAX_EXTENDED_MENU_DATA_BYTES,
                "max_extended_menu_data_bytes",
            ),
            (
                self.max_custom_particle_bytes,
                MAX_CUSTOM_PARTICLE_BYTES,
                "max_custom_particle_bytes",
            ),
            (
                self.max_update_attributes,
                MAX_UPDATE_ATTRIBUTES,
                "max_update_attributes",
            ),
            (
                self.max_attribute_modifiers,
                MAX_ATTRIBUTE_MODIFIERS,
                "max_attribute_modifiers",
            ),
            (self.max_award_stats, MAX_AWARD_STATS, "max_award_stats"),
        ];
        for (value, ceiling, label) in checks {
            if value == 0 {
                return Err(Error::Invalid(label));
            }
            if value > ceiling {
                return Err(Error::Limit(label));
            }
        }
        Ok(())
    }
}

// ============================================================================
// Complete MC 1.21.1 / NeoForge 21.1.248 content-bearing surface audit & gate
// ============================================================================

/// Category of an audited content-bearing protocol element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentSurfaceCategory {
    Packet,
    Registry,
    Serializer,
    CustomPayload,
}

/// Disposition of an audited content-bearing protocol element on MC 1.21.1 /
/// protocol 767 / NeoForge 21.1.248.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentSurfaceDisposition {
    /// Implemented bidirectionally in Step 20 (`src/items.rs`).
    ImplementedInStep20,
    /// Implemented bidirectionally in Step 21 (`src/blocks.rs`).
    ImplementedInStep21,
    /// Implemented bidirectionally in Step 22 (`src/entities.rs`).
    ImplementedInStep22,
    /// Implemented bidirectionally in Step 23 (`src/recipes_tags.rs`).
    ImplementedInStep23,
    /// Implemented in Step 24 (`src/resource_semantics.rs`).
    ImplementedInStep24,
    /// Explicitly rejected fail-closed before finish; cannot be overridden via
    /// [`ContentSurfaceGate::certify_custom`] (no raw passthrough and no vanilla fallback).
    ExplicitlyRejectedBeforeFinish,
}

impl ContentSurfaceDisposition {
    /// Returns `true` if this disposition represents an implemented content path
    /// across Steps 20–24.
    pub const fn is_implemented(self) -> bool {
        matches!(
            self,
            Self::ImplementedInStep20
                | Self::ImplementedInStep21
                | Self::ImplementedInStep22
                | Self::ImplementedInStep23
                | Self::ImplementedInStep24
        )
    }
}

/// One row in the audited MC 1.21.1 / NeoForge 21.1.248 content-bearing surface table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentSurfaceEntry {
    pub id: &'static str,
    pub phase: Phase,
    pub direction: PacketDirection,
    pub category: ContentSurfaceCategory,
    pub disposition: ContentSurfaceDisposition,
    pub rationale: &'static str,
}

/// Complete audited MC 1.21.1 (protocol 767) / NeoForge 21.1.248 content-bearing
/// packet, registry, serializer, and custom-payload surface.
pub const CONTENT_SURFACE_AUDIT: &[ContentSurfaceEntry] = &[
    // --- Step 20: Items & Data Components ---
    ContentSurfaceEntry {
        id: "minecraft:item",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Bidirectional item registry translation via ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:data_component_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "All 57 built-in MC 1.21.1 components (51 net-synced + 6 gated persistent-only) plus CustomComponentCodec",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_set_slot",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Decoded and translated via ItemSemanticTranslator::decode_inbound_container_set_slot",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_set_content",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Decoded and translated via ItemSemanticTranslator::decode_inbound_container_set_content",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_creative_mode_slot",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Encoded via ItemSemanticTranslator::encode_outbound_set_creative_mode_slot",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_click",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Encoded via ItemSemanticTranslator::encode_outbound_container_click",
    },
    ContentSurfaceEntry {
        id: "minecraft:enchantment",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary item data-component registry translated by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:potion",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:potion_contents by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:trim_material",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:trim by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:trim_pattern",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:trim by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:armor_material",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:trim by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:instrument",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:instrument by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:jukebox_song",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:jukebox_playable by ItemSemanticTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:banner_pattern",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep20,
        rationale: "Auxiliary registry translated in minecraft:banner_patterns by ItemSemanticTranslator",
    },
    // --- Step 21: Blocks, States, Chunks & Palettes ---
    ContentSurfaceEntry {
        id: "minecraft:block",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional block and block-state table translation via BlockStateTable",
    },
    ContentSurfaceEntry {
        id: "minecraft:block_entity_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional block-entity type translation in chunks and BlockEntityDataPacket",
    },
    ContentSurfaceEntry {
        id: "minecraft:worldgen/biome",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional biome palette translation in LevelChunkSection",
    },
    ContentSurfaceEntry {
        id: "minecraft:level_chunk_with_light",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "PalettedContainer (SingleValued/Indirect/Direct) and ChunkBlockEntity translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:block_update",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional BlockUpdatePacket state translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:section_blocks_update",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional SectionBlocksUpdatePacket VarLong entry translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:block_event",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional BlockEventPacket block ID translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:block_entity_data",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Bidirectional BlockEntityDataPacket type translation and bounded NBT validation",
    },
    ContentSurfaceEntry {
        id: "minecraft:use_item_on",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Outbound UseItemOnPacket codec and finite cursor bounds",
    },
    ContentSurfaceEntry {
        id: "minecraft:player_action",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep21,
        rationale: "Outbound PlayerBlockActionPacket codec",
    },
    // --- Step 22: Entities & Serializers ---
    ContentSurfaceEntry {
        id: "minecraft:entity_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Bidirectional entity-type catalog and EntityRuntime",
    },
    ContentSurfaceEntry {
        id: "neoforge:entity_data_serializers",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Built-in primitive/structural serializers plus CustomEntitySerializerAdapter",
    },
    ContentSurfaceEntry {
        id: "minecraft:add_entity",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Bidirectional AddEntityPacket codec",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_entity_data",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Bidirectional SetEntityDataPacket codec",
    },
    ContentSurfaceEntry {
        id: "neoforge:advanced_add_entity",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Bidirectional IEntityWithComplexSpawn payload adapter",
    },
    ContentSurfaceEntry {
        id: "minecraft:interact",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep22,
        rationale: "Outbound InteractEntityPacket codec",
    },
    // --- Step 23: Recipes, Tags, Menus & Remaining Content-Bearing Paths ---
    ContentSurfaceEntry {
        id: "minecraft:recipe_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bound symmetrically in RecipesTagsTranslator",
    },
    ContentSurfaceEntry {
        id: "minecraft:recipe_serializer",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "All 23 built-in MC 1.21.1 serializers plus CustomRecipeSerializerCodec",
    },
    ContentSurfaceEntry {
        id: "neoforge:ingredient_serializer",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "NeoForge 21.1.248 custom ingredient serializer dispatch via CustomIngredientCodec",
    },
    ContentSurfaceEntry {
        id: "minecraft:menu",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional menu-type translation in OpenScreenPacket and ExtendedOpenScreenPacket",
    },
    ContentSurfaceEntry {
        id: "minecraft:fluid",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Supported as a bound tag registry in UpdateTagsPacket",
    },
    ContentSurfaceEntry {
        id: "minecraft:sound_event",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional SoundPacket HolderOrInline<InlineSoundEvent> translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:mob_effect",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional UpdateMobEffectPacket and RemoveMobEffectPacket translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:attribute",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional UpdateAttributesPacket translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:particle_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional LevelParticlesPacket (simple, block-state, item-stack, dust, color/entity_effect, custom)",
    },
    ContentSurfaceEntry {
        id: "minecraft:stat_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional AwardStatsPacket dispatch across block/item/entity/custom sub-registries",
    },
    ContentSurfaceEntry {
        id: "minecraft:custom_stat",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional custom-stat ID translation in AwardStatsPacket",
    },
    ContentSurfaceEntry {
        id: "minecraft:update_tags",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Configuration-phase UpdateTagsPacket with fail-closed numeric ID translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:update_tags",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Play-phase UpdateTagsPacket with fail-closed numeric ID translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:update_recipes",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Full built-in + custom recipe serializer and ingredient translation",
    },
    ContentSurfaceEntry {
        id: "minecraft:place_ghost_recipe",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Verified against active RecipeIndex",
    },
    ContentSurfaceEntry {
        id: "minecraft:place_recipe",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Verified against active RecipeIndex",
    },
    ContentSurfaceEntry {
        id: "minecraft:recipe_book_seen_recipe",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Verified against active RecipeIndex",
    },
    ContentSurfaceEntry {
        id: "minecraft:recipe",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "RecipeBookUpdatePacket (Init/Add/Remove) verified against active RecipeIndex",
    },
    ContentSurfaceEntry {
        id: "minecraft:open_screen",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional OpenScreenPacket translating minecraft:menu and validating NBT title",
    },
    ContentSurfaceEntry {
        id: "neoforge:advanced_open_screen",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "NeoForge IMenuTypeExtension extended open-screen payload via CustomMenuDataAdapter",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_button_click",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Outbound menu button click codec",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_set_data",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Inbound menu property/data update codec",
    },
    ContentSurfaceEntry {
        id: "neoforge:advanced_container_set_data",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1 AdvancedContainerSetDataPayload (32-bit container data slots) not yet implemented; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_close",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Inbound menu close codec (ClientboundContainerClosePacket)",
    },
    ContentSurfaceEntry {
        id: "minecraft:container_close",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Outbound menu close codec (ServerboundContainerClosePacket)",
    },
    ContentSurfaceEntry {
        id: "minecraft:merchant_offers",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional MerchantOffersPacket including ItemCost + DataComponentExactPredicate",
    },
    ContentSurfaceEntry {
        id: "minecraft:sound",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional SoundPacket translating minecraft:sound_event",
    },
    ContentSurfaceEntry {
        id: "minecraft:update_mob_effect",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional UpdateMobEffectPacket translating minecraft:mob_effect",
    },
    ContentSurfaceEntry {
        id: "minecraft:remove_mob_effect",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional RemoveMobEffectPacket translating minecraft:mob_effect",
    },
    ContentSurfaceEntry {
        id: "minecraft:update_attributes",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional UpdateAttributesPacket translating minecraft:attribute",
    },
    ContentSurfaceEntry {
        id: "minecraft:level_particles",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional LevelParticlesPacket translating minecraft:particle_type and nested state/item",
    },
    ContentSurfaceEntry {
        id: "minecraft:award_stats",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep23,
        rationale: "Bidirectional AwardStatsPacket translating minecraft:stat_type and sub-registry IDs",
    },
    // --- Step 24: Resource & Datapack Semantic Parity ---
    ContentSurfaceEntry {
        id: "minecraft:select_known_packs",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Inbound SelectKnownPacksPacket validated against host-certified semantic inventory",
    },
    ContentSurfaceEntry {
        id: "minecraft:select_known_packs",
        phase: Phase::Configuration,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Outbound SelectKnownPacksPacket claims only host-certified subset with satisfied dependencies",
    },
    ContentSurfaceEntry {
        id: "minecraft:registry_data",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Inbound RegistryDataPacket resolves omitted entries strictly from claimed certified known packs",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack_push",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Configuration ResourcePackPushPacket enforces URL/hash hygiene and full semantic verification",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack_push",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Play ResourcePackPushPacket enforces URL/hash hygiene and full semantic verification",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack_pop",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Configuration ResourcePackPopPacket removes pending/active packs with Discarded responses",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack_pop",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Play ResourcePackPopPacket removes pending/active packs with Discarded responses",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack",
        phase: Phase::Configuration,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Configuration ResourcePackResponsePacket emits accurate terminal and progress actions",
    },
    ContentSurfaceEntry {
        id: "minecraft:resource_pack",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ImplementedInStep24,
        rationale: "Play ResourcePackResponsePacket emits accurate terminal and progress actions",
    },
    // --- Explicitly Rejected Before Finish ---
    ContentSurfaceEntry {
        id: "minecraft:update_advancements",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Carries ItemStack display icons and recipe/loot rewards without certified advancement semantics",
    },
    ContentSurfaceEntry {
        id: "minecraft:commands",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Carries minecraft:command_argument_type numeric IDs not certified in host content inventory",
    },
    ContentSurfaceEntry {
        id: "minecraft:command_argument_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Modded Brigadier argument serializers are not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:level_event",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Data field carries context-dependent BlockState/Item IDs (e.g. event 2001); reject until typed",
    },
    ContentSurfaceEntry {
        id: "minecraft:villager_profession",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "VillagerData entity metadata serializer is outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:villager_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "VillagerData entity metadata serializer is outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:cat_variant",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "CatVariant entity metadata serializer is outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:frog_variant",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "FrogVariant entity metadata serializer is outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:wolf_variant",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "WolfVariant dynamic registry and entity metadata serializer are outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:painting_variant",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "PaintingVariant dynamic registry and entity metadata serializer are outside Step 22 built-ins; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:map_decoration_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MapDecorationType synced registry backing minecraft:map_item_data is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:number_format_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NumberFormatTypes synced registry backing scoreboard packets is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:position_source_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "PositionSource synced registry backing minecraft:vibration particle is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:damage_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Dynamic damage_type registry backing minecraft:damage_event is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:dimension_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Dynamic dimension_type registry backing CommonPlayerSpawnInfo in minecraft:login and minecraft:respawn is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:chat_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Dynamic chat_type registry backing ChatType.Bound in minecraft:player_chat and minecraft:disguised_chat is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "neoforge:synced_attachment_types",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1.248 AttachmentSync.SYNCED_ATTACHMENT_TYPES backing neoforge:sync_attachments is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "neoforge:fluid_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1.248 synced FluidType registry is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "neoforge:holder_set_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1.248 synced HolderSetType registry is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "neoforge:fluid_ingredient_type",
        phase: Phase::Configuration,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Registry,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1.248 synced FluidIngredientType registry is not yet wired; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "neoforge:sync_attachments",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "NeoForge 21.1.248 SyncAttachmentsPayload carries neoforge:synced_attachment_types IDs and arbitrary mod attachment bytes; explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:sound_entity",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundSoundEntityPacket carries Holder<SoundEvent> (minecraft:sound_event); not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_equipment",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundSetEquipmentPacket carries EquipmentSlot -> ItemStack slots; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:cooldown",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundCooldownPacket carries minecraft:item registry ID; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:damage_event",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundDamageEventPacket carries Holder<DamageType> (minecraft:damage_type); not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:explode",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundExplodePacket carries two ParticleOptions (small/large) and Holder<SoundEvent>; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_beacon",
        phase: Phase::Play,
        direction: PacketDirection::Outbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ServerboundSetBeaconPacket carries optional primary/secondary Holder<MobEffect> IDs; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:chunks_biomes",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundChunksBiomesPacket carries paletted minecraft:worldgen/biome sections; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:map_item_data",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundMapItemDataPacket carries Holder<MapDecorationType> (minecraft:map_decoration_type); not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:login",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundLoginPacket CommonPlayerSpawnInfo carries Holder<DimensionType>; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:respawn",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundRespawnPacket CommonPlayerSpawnInfo carries Holder<DimensionType>; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:player_chat",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundPlayerChatPacket ChatType.Bound carries Holder<ChatType>; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:disguised_chat",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundDisguisedChatPacket ChatType.Bound carries Holder<ChatType>; not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_objective",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundSetObjectivePacket carries optional NumberFormat (minecraft:number_format_type); not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "minecraft:set_score",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::Packet,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "MC 1.21.1 ClientboundSetScorePacket carries optional NumberFormat (minecraft:number_format_type); not yet wired, explicitly rejected before finish",
    },
    ContentSurfaceEntry {
        id: "fabric:play_networking",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Fabric/Sinytra payloads are explicitly outside the NeoForge plug (GOAL.md)",
    },
    ContentSurfaceEntry {
        id: "voicechat:udp",
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
        disposition: ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
        rationale: "Simple Voice Chat UDP transport is explicitly outside the NeoForge plug (GOAL.md)",
    },
];

/// A required content-bearing surface item asserted by a server or host profile
/// prior to configuration finish.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SurfaceRequirement {
    pub id: Id,
    pub phase: Phase,
    pub direction: PacketDirection,
    pub category: ContentSurfaceCategory,
}

impl SurfaceRequirement {
    pub fn new(
        id: &str,
        phase: Phase,
        direction: PacketDirection,
        category: ContentSurfaceCategory,
    ) -> Result<Self> {
        Ok(Self {
            id: Id::parse(id)?,
            phase,
            direction,
            category,
        })
    }
}

/// Machine-checked pre-finish audit gate over [`CONTENT_SURFACE_AUDIT`].
///
/// Ensures that no unaudited or explicitly rejected content-bearing
/// packet, registry, serializer, or custom payload can slip past configuration finish.
#[derive(Debug, Default, Clone)]
pub struct ContentSurfaceGate {
    certified_custom: BTreeSet<SurfaceRequirement>,
}

impl ContentSurfaceGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Certify an explicitly host-implemented custom surface requirement scoped to its
    /// exact `(id, phase, direction, category)` tuple.
    ///
    /// Rejects any attempt to shadow an `ExplicitlyRejectedBeforeFinish` built-in
    /// entry. Certifying a custom ID for one phase/direction/category (e.g., Play
    /// `RecipeSerializer`) never waives another surface (e.g., Configuration
    /// `CustomPayload`) with the same ID.
    pub fn certify_custom(&mut self, req: SurfaceRequirement) -> Result<()> {
        if let Some(entry) = Self::lookup(req.id.as_str(), req.phase, req.direction, req.category) {
            if !entry.disposition.is_implemented() {
                return Err(Error::Invalid(
                    "cannot certify an explicitly rejected built-in surface entry",
                ));
            }
        }
        if !self.certified_custom.insert(req.clone()) {
            return Err(Error::Duplicate(format!(
                "certified custom surface {} ({:?}/{:?}/{:?})",
                req.id, req.phase, req.direction, req.category
            )));
        }
        Ok(())
    }

    /// Verify internal invariants of [`CONTENT_SURFACE_AUDIT`]: no duplicate keys,
    /// valid identifiers, non-empty rationales, and representation of all content steps.
    pub fn verify_audit_invariants() -> Result<()> {
        let mut seen = BTreeSet::new();
        let mut has_step20 = false;
        let mut has_step21 = false;
        let mut has_step22 = false;
        let mut has_step23 = false;
        let mut has_step24 = false;
        let mut has_rejected = false;
        for entry in CONTENT_SURFACE_AUDIT {
            let parsed = Id::parse(entry.id)?;
            if parsed.as_str() != entry.id {
                return Err(Error::Invalid("audit entry id must be canonical"));
            }
            if entry.rationale.trim().is_empty() {
                return Err(Error::Invalid("audit entry rationale must be non-empty"));
            }
            let key = (entry.id, entry.phase, entry.direction, entry.category);
            if !seen.insert(key) {
                return Err(Error::Duplicate(format!("audit entry {}", entry.id)));
            }
            match entry.disposition {
                ContentSurfaceDisposition::ImplementedInStep20 => has_step20 = true,
                ContentSurfaceDisposition::ImplementedInStep21 => has_step21 = true,
                ContentSurfaceDisposition::ImplementedInStep22 => has_step22 = true,
                ContentSurfaceDisposition::ImplementedInStep23 => has_step23 = true,
                ContentSurfaceDisposition::ImplementedInStep24 => has_step24 = true,
                ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish => has_rejected = true,
            }
        }
        if !(has_step20 && has_step21 && has_step22 && has_step23 && has_step24 && has_rejected) {
            return Err(Error::Invalid("incomplete content surface audit coverage"));
        }
        Ok(())
    }

    /// Look up an exact entry in [`CONTENT_SURFACE_AUDIT`].
    pub fn lookup(
        id: &str,
        phase: Phase,
        direction: PacketDirection,
        category: ContentSurfaceCategory,
    ) -> Option<&'static ContentSurfaceEntry> {
        CONTENT_SURFACE_AUDIT.iter().find(|entry| {
            entry.id == id
                && entry.phase == phase
                && entry.direction == direction
                && entry.category == category
        })
    }

    /// Enforce fail-closed pre-finish checks over every requested content-bearing
    /// surface item. Rejects any unaudited, deferred, or explicitly rejected item.
    pub fn verify_before_finish(&self, requirements: &[SurfaceRequirement]) -> Result<()> {
        Self::verify_audit_invariants()?;
        for req in requirements {
            if let Some(entry) =
                Self::lookup(req.id.as_str(), req.phase, req.direction, req.category)
            {
                if !entry.disposition.is_implemented() {
                    return Err(Error::UnsupportedTask(format!(
                        "content surface {} ({:?}/{:?}) is {:?}",
                        entry.id, entry.phase, entry.direction, entry.disposition
                    )));
                }
            } else if !self.certified_custom.contains(req) {
                return Err(Error::UnsupportedTask(format!(
                    "unaudited content surface {} ({:?}/{:?}/{:?})",
                    req.id, req.phase, req.direction, req.category
                )));
            }
        }
        Ok(())
    }
}

// ============================================================================
// Step 19 transactional packet-path consumer handle
// ============================================================================

/// Thread-safe transactional [`ContentPacketPathConsumer`] handle wrapping
/// [`PacketPathEndpoint`] for Step 23 registries (`minecraft:recipe_type`,
/// `minecraft:recipe_serializer`, `minecraft:menu`, `minecraft:fluid`,
/// `minecraft:sound_event`, `minecraft:mob_effect`, `minecraft:attribute`,
/// `minecraft:particle_type`, `minecraft:stat_type`, `minecraft:custom_stat`,
/// `neoforge:ingredient_serializer`, etc.).
/// Single-owner transactional [`ContentPacketPathConsumer`] handle wrapping
/// [`PacketPathEndpoint`].
///
/// Intentionally does not implement `Clone` so an endpoint can be registered with
/// at most one [`crate::content_transaction::ContentTransactionHost`]. Call
/// [`RecipesTagsEndpointHandle::reader`] to obtain cloneable read-only
/// [`RecipesTagsEndpointReader`] handles for [`RecipesTagsTranslator::from_endpoints`].
#[derive(Debug)]
pub struct RecipesTagsEndpointHandle {
    path: PacketPath,
    inner: Arc<Mutex<PacketPathEndpoint>>,
}

/// Cloneable read-only view over a [`RecipesTagsEndpointHandle`] with no
/// transactional lifecycle mutation methods (`stage`/`activate`/`rollback`/`revoke`).
#[derive(Debug, Clone)]
pub struct RecipesTagsEndpointReader {
    path: PacketPath,
    inner: Arc<Mutex<PacketPathEndpoint>>,
}

impl RecipesTagsEndpointHandle {
    pub fn new(path: PacketPath) -> Self {
        let inner = PacketPathEndpoint::new(path.clone());
        Self {
            path,
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    /// Create a cloneable read-only [`RecipesTagsEndpointReader`] bound to this endpoint.
    pub fn reader(&self) -> RecipesTagsEndpointReader {
        RecipesTagsEndpointReader {
            path: self.path.clone(),
            inner: Arc::clone(&self.inner),
        }
    }

    pub fn path(&self) -> &PacketPath {
        &self.path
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

    pub fn translate_inbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<LocalRegistryRef> {
        self.reader()
            .translate_inbound(expected_epoch, expected_lifetime, server_id)
    }

    pub fn translate_outbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        local: &LocalRegistryRef,
    ) -> Result<i32> {
        self.reader()
            .translate_outbound(expected_epoch, expected_lifetime, local)
    }
}

impl RecipesTagsEndpointReader {
    pub fn path(&self) -> &PacketPath {
        &self.path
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

    pub(crate) fn active_publication_id(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
    ) -> Result<u64> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let active = guard.raw_active_table().ok_or(Error::State(
            "recipes/tags endpoint is not active or has been revoked",
        ))?;
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "recipes/tags endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        Ok(active.publication_id())
    }

    /// Return `Ok(Some(pub_id))` when this endpoint has an active, finalized
    /// table matching `(expected_epoch, expected_lifetime)`, `Ok(None)` when
    /// no table is active (e.g. an optional registry omitted by the server),
    /// and `Err` if the endpoint holds an active table that does not match or
    /// is not yet finalized.
    pub(crate) fn active_publication_id_if_active(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
    ) -> Result<Option<u64>> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let Some(active) = guard.raw_active_table() else {
            return Ok(None);
        };
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "recipes/tags endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        Ok(Some(active.publication_id()))
    }

    pub(crate) fn translate_inbound_for_publication(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        expected_publication_id: u64,
        server_id: i32,
    ) -> Result<LocalRegistryRef> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let active = guard.raw_active_table().ok_or(Error::State(
            "recipes/tags endpoint is not active or has been revoked",
        ))?;
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "recipes/tags endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        if active.publication_id() != expected_publication_id {
            return Err(Error::State(
                "recipes/tags endpoint publication changed mid-packet",
            ));
        }
        let translated = guard.translate_inbound(expected_epoch, expected_lifetime, server_id)?;
        Ok(LocalRegistryRef {
            id: translated.id.clone(),
            local_id: translated.local_id,
        })
    }

    pub(crate) fn translate_outbound_for_publication(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        expected_publication_id: u64,
        local: &LocalRegistryRef,
    ) -> Result<i32> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let active = guard.raw_active_table().ok_or(Error::State(
            "recipes/tags endpoint is not active or has been revoked",
        ))?;
        if !active.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State(
                "recipes/tags endpoint epoch/lifetime mismatch or unfinalized",
            ));
        }
        if active.publication_id() != expected_publication_id {
            return Err(Error::State(
                "recipes/tags endpoint publication changed mid-packet",
            ));
        }
        let translated =
            guard.translate_outbound(expected_epoch, expected_lifetime, local.local_id)?;
        if translated.id != local.id {
            return Err(Error::Invalid(
                "local registry ref id does not match published local_id",
            ));
        }
        Ok(translated.server_id)
    }

    pub fn translate_inbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<LocalRegistryRef> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let translated = guard.translate_inbound(expected_epoch, expected_lifetime, server_id)?;
        Ok(LocalRegistryRef {
            id: translated.id.clone(),
            local_id: translated.local_id,
        })
    }

    pub fn translate_outbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        local: &LocalRegistryRef,
    ) -> Result<i32> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        let translated =
            guard.translate_outbound(expected_epoch, expected_lifetime, local.local_id)?;
        if translated.id != local.id {
            return Err(Error::Invalid(
                "local registry ref id does not match published local_id",
            ));
        }
        Ok(translated.server_id)
    }
}

impl ContentPacketPathConsumer for RecipesTagsEndpointHandle {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        guard.stage(epoch, table)
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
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
        RecipesTagsEndpointHandle::active_epoch(self)
    }

    fn has_staged(&self) -> bool {
        RecipesTagsEndpointHandle::has_staged(self)
    }

    fn verify_clean_state(&self) -> Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        if guard.active_epoch().is_none() && !guard.has_staged() {
            guard.prune_settled_backups();
        }
        guard.verify_clean_state()
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
        guard.verify_activated(epoch, publication_id)
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| Error::State("recipes/tags endpoint mutex poisoned"))?;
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

/// Canonical [`PacketPath`] helpers for Step 23 core domains.
pub fn recipe_type_inbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        RECIPE_TYPE_INBOUND_PATH_ID,
    )
}

pub fn recipe_type_outbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        RECIPE_TYPE_OUTBOUND_PATH_ID,
    )
}

pub fn recipe_serializer_inbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::RecipeSerializer,
        PacketDirection::Inbound,
        RECIPE_SERIALIZER_INBOUND_PATH_ID,
    )
}

pub fn recipe_serializer_outbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::RecipeSerializer,
        PacketDirection::Outbound,
        RECIPE_SERIALIZER_OUTBOUND_PATH_ID,
    )
}

pub fn menu_type_inbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::MenuType,
        PacketDirection::Inbound,
        MENU_TYPE_INBOUND_PATH_ID,
    )
}

pub fn menu_type_outbound_path() -> Result<PacketPath> {
    PacketPath::new(
        ContentDomain::MenuType,
        PacketDirection::Outbound,
        MENU_TYPE_OUTBOUND_PATH_ID,
    )
}

// ============================================================================
// Tags (`ClientboundUpdateTagsPacket` / `TagNetworkSerialization`)
// ============================================================================

/// A single translated tag entry (`tag_id` -> translated local registry references).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagEntry {
    pub tag: Id,
    pub entries: Vec<LocalRegistryRef>,
}

/// All tags synchronized for one registry in [`UpdateTagsPacket`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TagRegistryEntries {
    pub registry: Id,
    pub tags: Vec<TagEntry>,
}

/// Bidirectional MC 1.21.1 `ClientboundUpdateTagsPacket` (`minecraft:update_tags`),
/// valid in both `Phase::Configuration` and `Phase::Play`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTagsPacket {
    pub phase: Phase,
    pub registries: Vec<TagRegistryEntries>,
}

/// Indexed local tag lookup built from a validated [`UpdateTagsPacket`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct TagIndex {
    /// `registry_id -> tag_id -> set of local_ids`
    by_tag: BTreeMap<Id, BTreeMap<Id, BTreeSet<u32>>>,
    /// `registry_id -> local_id -> set of tag_ids`
    by_entry: BTreeMap<Id, BTreeMap<u32, BTreeSet<Id>>>,
}

impl TagIndex {
    /// Build an indexed lookup from a validated [`UpdateTagsPacket`].
    pub fn from_packet(pkt: &UpdateTagsPacket) -> Result<Self> {
        let mut index = Self::default();
        let mut seen_registries = BTreeSet::new();
        for reg in &pkt.registries {
            if !seen_registries.insert(reg.registry.clone()) {
                return Err(Error::Duplicate(format!("tag registry {}", reg.registry)));
            }
            let mut seen_tags = BTreeSet::new();
            for tag_entry in &reg.tags {
                if !seen_tags.insert(tag_entry.tag.clone()) {
                    return Err(Error::Duplicate(format!(
                        "tag {} in {}",
                        tag_entry.tag, reg.registry
                    )));
                }
                let mut ids = BTreeSet::new();
                for member in &tag_entry.entries {
                    if !ids.insert(member.local_id) {
                        return Err(Error::Duplicate(format!(
                            "tag member {} in {}#{}",
                            member.local_id, reg.registry, tag_entry.tag
                        )));
                    }
                    index
                        .by_entry
                        .entry(reg.registry.clone())
                        .or_default()
                        .entry(member.local_id)
                        .or_default()
                        .insert(tag_entry.tag.clone());
                }
                index
                    .by_tag
                    .entry(reg.registry.clone())
                    .or_default()
                    .insert(tag_entry.tag.clone(), ids);
            }
        }
        Ok(index)
    }

    /// Returns `true` if `local_id` belongs to `tag` in `registry`.
    pub fn contains(&self, registry: &Id, tag: &Id, local_id: u32) -> bool {
        self.by_tag
            .get(registry)
            .and_then(|tags| tags.get(tag))
            .is_some_and(|set| set.contains(&local_id))
    }

    /// Returns all tag IDs containing `local_id` in `registry`.
    pub fn tags_for(&self, registry: &Id, local_id: u32) -> BTreeSet<Id> {
        self.by_entry
            .get(registry)
            .and_then(|entries| entries.get(&local_id))
            .cloned()
            .unwrap_or_default()
    }

    /// Total number of `(registry, tag)` pairs indexed.
    pub fn tag_count(&self) -> usize {
        self.by_tag.values().map(BTreeMap::len).sum()
    }
}

// ============================================================================
// Recipes, Ingredients, Custom Serializers, and Recipe Book Packets
// ============================================================================

/// MC 1.21.1 `CraftingBookCategory` (`VarInt` 0..=3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CraftingBookCategory {
    Building = 0,
    Redstone = 1,
    Equipment = 2,
    Misc = 3,
}

impl CraftingBookCategory {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Building),
            1 => Ok(Self::Redstone),
            2 => Ok(Self::Equipment),
            3 => Ok(Self::Misc),
            _ => Err(Error::Invalid("crafting book category")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// MC 1.21.1 `CookingBookCategory` (`VarInt` 0..=2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CookingBookCategory {
    Food = 0,
    Blocks = 1,
    Misc = 2,
}

impl CookingBookCategory {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Food),
            1 => Ok(Self::Blocks),
            2 => Ok(Self::Misc),
            _ => Err(Error::Invalid("cooking book category")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// Which vanilla `SimpleCookingSerializer` produced a cooking recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CookingRecipeKind {
    Smelting,
    Blasting,
    Smoking,
    CampfireCooking,
}

impl CookingRecipeKind {
    pub fn serializer_id(self) -> &'static str {
        match self {
            Self::Smelting => "minecraft:smelting",
            Self::Blasting => "minecraft:blasting",
            Self::Smoking => "minecraft:smoking",
            Self::CampfireCooking => "minecraft:campfire_cooking",
        }
    }

    pub fn from_serializer_id(id: &str) -> Option<Self> {
        match id {
            "minecraft:smelting" => Some(Self::Smelting),
            "minecraft:blasting" => Some(Self::Blasting),
            "minecraft:smoking" => Some(Self::Smoking),
            "minecraft:campfire_cooking" => Some(Self::CampfireCooking),
            _ => None,
        }
    }
}

/// Host-translated opaque payload for a custom NeoForge 21.1.248 ingredient.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CustomIngredientValue {
    bytes: Vec<u8>,
}

impl CustomIngredientValue {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_CUSTOM_INGREDIENT_BYTES {
            return Err(Error::Limit("custom ingredient payload"));
        }
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Bidirectional MC 1.21.1 / NeoForge 21.1.248 `Ingredient`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ingredient {
    /// Vanilla `Ingredient.CONTENTS_STREAM_CODEC`: non-negative `VarInt` count + `NonEmptyItemStack`s.
    Vanilla(Vec<NonEmptyItemStack>),
    /// NeoForge 21.1.248 `ICustomIngredient`: `-1` sentinel + `neoforge:ingredient_serializer` ID + payload.
    Custom {
        serializer: LocalRegistryRef,
        payload: CustomIngredientValue,
    },
}

/// Host-translated opaque payload for a custom modded `RecipeSerializer`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CustomRecipeValue {
    bytes: Vec<u8>,
}

impl CustomRecipeValue {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_CUSTOM_RECIPE_BYTES {
            return Err(Error::Limit("custom recipe payload"));
        }
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Decoded semantic body of a recipe in `ClientboundUpdateRecipesPacket`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RecipeBody {
    CraftingShaped {
        group: String,
        category: CraftingBookCategory,
        width: usize,
        height: usize,
        ingredients: Vec<Ingredient>,
        result: NonEmptyItemStack,
        show_notification: bool,
    },
    CraftingShapeless {
        group: String,
        category: CraftingBookCategory,
        ingredients: Vec<Ingredient>,
        result: NonEmptyItemStack,
    },
    Cooking {
        kind: CookingRecipeKind,
        group: String,
        category: CookingBookCategory,
        ingredient: Ingredient,
        result: NonEmptyItemStack,
        experience_bits: u32,
        cooking_time: i32,
    },
    Stonecutting {
        group: String,
        ingredient: Ingredient,
        result: NonEmptyItemStack,
    },
    SmithingTransform {
        template: Ingredient,
        base: Ingredient,
        addition: Ingredient,
        result: NonEmptyItemStack,
    },
    SmithingTrim {
        template: Ingredient,
        base: Ingredient,
        addition: Ingredient,
    },
    SpecialCrafting {
        category: CraftingBookCategory,
    },
    Custom(CustomRecipeValue),
}

/// A single `RecipeHolder<?>` carried by `ClientboundUpdateRecipesPacket`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecipeHolder {
    pub id: Id,
    pub serializer: LocalRegistryRef,
    pub body: RecipeBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DecodedRecipeOrigin {
    translator_id: u64,
    publication_id: u64,
    update_seq: u64,
    decoded_digest: [u8; 32],
}

/// Minimal FIPS 180-4 SHA-256 `Hasher` used to fingerprint `RecipeHolder` slices
/// without holding duplicate `Vec<RecipeHolder>` clones in memory.
#[derive(Clone)]
pub(crate) struct Sha256Hasher {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256Hasher {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for (i, &wi) in w.iter().enumerate() {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(Self::K[i])
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    pub(crate) fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("64-byte slice");
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub(crate) fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            let rem = 64 - self.buf_len;
            self.update(&pad[..rem]);
        }
        let pad = [0u8; 56];
        let rem = 56 - self.buf_len;
        self.update(&pad[..rem]);
        self.update(&bit_len.to_be_bytes());
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

impl std::hash::Hasher for Sha256Hasher {
    /// Finalizes a clone so buffered trailing bytes and FIPS 180-4 padding are
    /// included if `Hasher::finish` is ever called directly (callers in this
    /// module use [`Self::finalize`] for the full 256-bit digest).
    fn finish(&self) -> u64 {
        let digest = self.clone().finalize();
        u64::from_be_bytes([
            digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
        ])
    }

    fn write(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

/// Cap initial `Vec::with_capacity` pre-allocation on untrusted wire counts so
/// truncated or malformed packets cannot trigger speculative allocation spikes.
const MAX_INITIAL_WIRE_CAPACITY: usize = 256;

fn bounded_wire_capacity(count: usize, remaining_bytes: usize) -> usize {
    count.min(remaining_bytes).min(MAX_INITIAL_WIRE_CAPACITY)
}

#[cfg(test)]
std::thread_local! {
    static RECIPE_SET_SHA256_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn recipe_set_sha256(recipes: &[RecipeHolder]) -> [u8; 32] {
    #[cfg(test)]
    RECIPE_SET_SHA256_CALLS.with(|c| c.set(c.get() + 1));
    use std::hash::Hash as _;
    let mut hasher = Sha256Hasher::new();
    recipes.hash(&mut hasher);
    hasher.finalize()
}

/// MC 1.21.1 `ClientboundUpdateRecipesPacket` (`minecraft:update_recipes`).
#[derive(Debug, Clone)]
pub struct UpdateRecipesPacket {
    pub recipes: Vec<RecipeHolder>,
    decoded_origin: Option<DecodedRecipeOrigin>,
}

impl UpdateRecipesPacket {
    /// Construct a locally authored [`UpdateRecipesPacket`] for outbound
    /// encoding or explicit local indexing via
    /// [`RecipesTagsTranslator::build_local_recipe_index`].
    pub fn new(recipes: Vec<RecipeHolder>) -> Self {
        Self {
            recipes,
            decoded_origin: None,
        }
    }
}

impl PartialEq for UpdateRecipesPacket {
    fn eq(&self, other: &Self) -> bool {
        self.recipes == other.recipes
    }
}

impl Eq for UpdateRecipesPacket {}

/// Indexed active recipe set bound to a specific [`RecipesTagsTranslator`]
/// instance, content publication (`epoch`, [`ContentLifetime`], `publication_id`),
/// and recipe-set generation.
///
/// Construct via [`RecipesTagsTranslator::build_recipe_index`]. Any rebind,
/// revocation, or newer recipe-set publication invalidates previously issued
/// indexes so stale recipe IDs fail closed on follow-up recipe packets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeIndex {
    translator_id: u64,
    publication_id: u64,
    epoch: u64,
    lifetime: ContentLifetime,
    generation: u64,
    recipes: BTreeMap<Id, LocalRegistryRef>,
}

impl RecipeIndex {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn contains(&self, id: &Id) -> bool {
        self.recipes.contains_key(id)
    }

    pub fn serializer_of(&self, id: &Id) -> Option<&LocalRegistryRef> {
        self.recipes.get(id)
    }

    pub fn len(&self) -> usize {
        self.recipes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.recipes.is_empty()
    }
}

/// Clientbound `minecraft:place_ghost_recipe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceGhostRecipePacket {
    pub container_id: i8,
    pub recipe_id: Id,
}

/// Serverbound `minecraft:place_recipe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceRecipePacket {
    pub container_id: i8,
    pub recipe_id: Id,
    pub shift_down: bool,
}

/// Serverbound `minecraft:recipe_book_seen_recipe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeBookSeenRecipePacket {
    pub recipe_id: Id,
}

/// Per-category open/filtering flags in `ClientboundRecipePacket`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecipeBookCategoryState {
    pub open: bool,
    pub filtering: bool,
}

/// All 4 MC 1.21.1 `RecipeBookType` categories (`Crafting`, `Furnace`, `BlastFurnace`, `Smoker`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecipeBookSettings {
    pub crafting: RecipeBookCategoryState,
    pub furnace: RecipeBookCategoryState,
    pub blast_furnace: RecipeBookCategoryState,
    pub smoker: RecipeBookCategoryState,
}

/// MC 1.21.1 `ClientboundRecipePacket` (`minecraft:recipe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeBookUpdatePacket {
    Init {
        settings: RecipeBookSettings,
        recipes: Vec<Id>,
        to_highlight: Vec<Id>,
    },
    Add {
        settings: RecipeBookSettings,
        recipes: Vec<Id>,
    },
    Remove {
        settings: RecipeBookSettings,
        recipes: Vec<Id>,
    },
}

// ============================================================================
// Menus / Screens & Merchant Offers
// ============================================================================

/// MC 1.21.1 `ClientboundOpenScreenPacket` (`minecraft:open_screen`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenScreenPacket {
    pub container_id: i32,
    pub menu_type: LocalRegistryRef,
    pub title: ItemNbt,
}

/// Host-translated opaque extra data for NeoForge `IMenuTypeExtension` (`neoforge:advanced_open_screen`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomMenuDataValue {
    bytes: Vec<u8>,
}

impl CustomMenuDataValue {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_EXTENDED_MENU_DATA_BYTES {
            return Err(Error::Limit("extended menu data"));
        }
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// NeoForge 21.1.248 extended open-screen packet (`neoforge:advanced_open_screen` / `IMenuTypeExtension`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendedOpenScreenPacket {
    pub container_id: i32,
    pub menu_type: LocalRegistryRef,
    pub title: ItemNbt,
    pub extra_data: CustomMenuDataValue,
}

/// Serverbound `minecraft:container_button_click`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerButtonClickPacket {
    pub container_id: i32,
    pub button_id: i32,
}

/// Clientbound `minecraft:container_set_data`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerSetDataPacket {
    pub container_id: u8,
    pub property: i16,
    pub value: i16,
}

/// MC 1.21.1 (protocol 767) `minecraft:container_close` (`ClientboundContainerClosePacket`
/// and `ServerboundContainerClosePacket` share the same `u8` layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerClosePacket {
    pub container_id: u8,
}

/// MC 1.21.1 `ItemCost` (`ItemCost.STREAM_CODEC`: `Holder<Item>`, positive `VarInt` count,
/// `DataComponentPredicate` exact component list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCost {
    pub item: LocalRegistryRef,
    pub count: i32,
    pub components: Vec<DataComponentEntry>,
}

/// MC 1.21.1 `MerchantOffer` (`MerchantOffer.STREAM_CODEC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerchantOffer {
    pub base_cost_a: ItemCost,
    pub result: NonEmptyItemStack,
    pub cost_b: Option<ItemCost>,
    pub out_of_stock: bool,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price_diff: i32,
    pub price_multiplier_bits: u32,
    pub demand: i32,
}

/// MC 1.21.1 `ClientboundMerchantOffersPacket` (`minecraft:merchant_offers`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerchantOffersPacket {
    pub container_id: i32,
    pub offers: Vec<MerchantOffer>,
    pub villager_level: i32,
    pub villager_xp: i32,
    pub show_progress: bool,
    pub can_restock: bool,
}

// ============================================================================
// Remaining Content-Bearing Packets (Sound, MobEffect, Attributes, Particles, Stats)
// ============================================================================

/// MC 1.21.1 `SoundSource` (`VarInt` 0..=9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SoundSource {
    Master = 0,
    Music = 1,
    Records = 2,
    Weather = 3,
    Blocks = 4,
    Hostile = 5,
    Neutral = 6,
    Players = 7,
    Ambient = 8,
    Voice = 9,
}

impl SoundSource {
    pub fn from_wire(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Master),
            1 => Ok(Self::Music),
            2 => Ok(Self::Records),
            3 => Ok(Self::Weather),
            4 => Ok(Self::Blocks),
            5 => Ok(Self::Hostile),
            6 => Ok(Self::Neutral),
            7 => Ok(Self::Players),
            8 => Ok(Self::Ambient),
            9 => Ok(Self::Voice),
            _ => Err(Error::Invalid("sound source")),
        }
    }

    pub fn to_wire(self) -> i32 {
        self as i32
    }
}

/// MC 1.21.1 `ClientboundSoundPacket` (`minecraft:sound`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundPacket {
    pub sound: HolderOrInline<InlineSoundEvent>,
    pub source: SoundSource,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub volume_bits: u32,
    pub pitch_bits: u32,
    pub seed: i64,
}

/// MC 1.21.1 `ClientboundUpdateMobEffectPacket` (`minecraft:update_mob_effect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateMobEffectPacket {
    pub entity_id: i32,
    pub effect: LocalRegistryRef,
    pub amplifier: i32,
    pub duration: i32,
    pub flags: u8,
}

/// MC 1.21.1 `ClientboundRemoveMobEffectPacket` (`minecraft:remove_mob_effect`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveMobEffectPacket {
    pub entity_id: i32,
    pub effect: LocalRegistryRef,
}

/// One modifier inside `ClientboundUpdateAttributesPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeModifierSnapshot {
    pub id: Id,
    pub amount_bits: u64,
    pub operation: AttributeOperation,
}

/// One attribute entry inside `ClientboundUpdateAttributesPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeSnapshot {
    pub attribute: LocalRegistryRef,
    pub base_bits: u64,
    pub modifiers: Vec<AttributeModifierSnapshot>,
}

/// MC 1.21.1 `ClientboundUpdateAttributesPacket` (`minecraft:update_attributes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateAttributesPacket {
    pub entity_id: i32,
    pub attributes: Vec<AttributeSnapshot>,
}

/// Host-translated opaque payload for a custom or complex particle type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomParticleValue {
    bytes: Vec<u8>,
}

impl CustomParticleValue {
    pub fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_CUSTOM_PARTICLE_BYTES {
            return Err(Error::Limit("custom particle payload"));
        }
        Ok(Self { bytes })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Typed MC 1.21.1 `ParticleOptions` carried by `ClientboundLevelParticlesPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParticleOptions {
    /// Simple particle with zero extra bytes.
    Simple { particle_type: LocalRegistryRef },
    /// Block-state particle (`minecraft:block`, `minecraft:block_marker`, `minecraft:falling_dust`, `minecraft:dust_pillar`).
    BlockState {
        particle_type: LocalRegistryRef,
        local_block_state_id: u32,
    },
    /// Item-stack particle (`minecraft:item`).
    ItemStack {
        particle_type: LocalRegistryRef,
        item: NonEmptyItemStack,
    },
    /// Dust particle (`minecraft:dust`: finite RGB floats + finite scale float).
    Dust {
        particle_type: LocalRegistryRef,
        r_bits: u32,
        g_bits: u32,
        b_bits: u32,
        scale_bits: u32,
    },
    /// Color particle (`minecraft:entity_effect`: 4-byte ARGB `i32` per MC 1.21.1 `ColorParticleOption`).
    Color {
        particle_type: LocalRegistryRef,
        argb: i32,
    },
    /// Explicitly registered custom/complex particle codec.
    Custom {
        particle_type: LocalRegistryRef,
        payload: CustomParticleValue,
    },
}

/// MC 1.21.1 `ClientboundLevelParticlesPacket` (`minecraft:level_particles`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelParticlesPacket {
    pub override_limiter: bool,
    pub x_bits: u64,
    pub y_bits: u64,
    pub z_bits: u64,
    pub x_dist_bits: u32,
    pub y_dist_bits: u32,
    pub z_dist_bits: u32,
    pub max_speed_bits: u32,
    pub count: i32,
    pub particle: ParticleOptions,
}

/// One statistic entry inside `ClientboundAwardStatsPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatEntry {
    pub stat_type: LocalRegistryRef,
    pub stat_value: LocalRegistryRef,
    pub value: i32,
}

/// MC 1.21.1 `ClientboundAwardStatsPacket` (`minecraft:award_stats`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwardStatsPacket {
    pub stats: Vec<StatEntry>,
}

// ============================================================================
// Custom Extension Codec Traits & Registries (Send + Sync, Fail-Closed)
// ============================================================================

/// Shared translation context exposed to custom recipe, ingredient, menu, and
/// particle codecs, sharing the active item/NBT budgets and registry tables.
pub struct RecipesTagsCustomContext<'a, 't> {
    translator: &'a RecipesTagsTranslator<'t>,
    item_translator: &'a ItemSemanticTranslator<'t>,
    publication_id: u64,
    stack_budget: &'a mut StackBudget,
    nbt_budget: &'a mut NbtBudget,
    ingredient_depth: usize,
}

impl<'a, 't> RecipesTagsCustomContext<'a, 't> {
    pub fn limits(&self) -> RecipesTagsLimits {
        self.translator.limits
    }

    pub fn translate_inbound(&self, registry: &str, server_id: i32) -> Result<LocalRegistryRef> {
        self.translator
            .translate_inbound(registry, server_id, self.publication_id)
    }

    pub fn translate_outbound(&self, registry: &str, local: &LocalRegistryRef) -> Result<i32> {
        self.translator
            .translate_outbound(registry, local, self.publication_id)
    }

    pub fn decode_non_empty_item_stack(
        &mut self,
        r: &mut ComponentWireReader<'_>,
    ) -> Result<NonEmptyItemStack> {
        self.item_translator
            .decode_non_empty_stack(r, 1, self.stack_budget, self.nbt_budget)
    }

    pub fn encode_non_empty_item_stack(
        &mut self,
        stack: &NonEmptyItemStack,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.item_translator
            .encode_non_empty_stack(stack, w, 1, self.stack_budget, self.nbt_budget)
    }

    pub fn decode_ingredient(&mut self, r: &mut ComponentWireReader<'_>) -> Result<Ingredient> {
        self.translator.decode_ingredient(
            r,
            self.stack_budget,
            self.nbt_budget,
            self.publication_id,
            self.item_translator,
            self.ingredient_depth.saturating_add(1),
        )
    }

    pub fn encode_ingredient(
        &mut self,
        ingredient: &Ingredient,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        self.translator.encode_ingredient(
            ingredient,
            w,
            self.stack_budget,
            self.nbt_budget,
            self.publication_id,
            self.item_translator,
            self.ingredient_depth.saturating_add(1),
        )
    }

    pub fn decode_nbt_value(&mut self, r: &mut ComponentWireReader<'_>) -> Result<ItemNbt> {
        decode_nbt_value(r, self.nbt_budget)
    }

    pub fn encode_nbt_value(&mut self, nbt: &ItemNbt, w: &mut ComponentWireWriter) -> Result<()> {
        encode_nbt_value(nbt, w, self.nbt_budget)
    }
}

/// Host-registered bidirectional semantic codec for a modded `RecipeSerializer`.
pub trait CustomRecipeSerializerCodec: Send + Sync {
    fn serializer_id(&self) -> &Id;
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomRecipeValue>;
    fn encode_outbound(
        &self,
        value: &CustomRecipeValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()>;
}

/// Host-registered bidirectional semantic codec for a NeoForge 21.1.248 `ICustomIngredient`.
pub trait CustomIngredientCodec: Send + Sync {
    fn serializer_id(&self) -> &Id;
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomIngredientValue>;
    fn encode_outbound(
        &self,
        value: &CustomIngredientValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()>;
}

/// Host-registered bidirectional semantic adapter for NeoForge `IMenuTypeExtension` extra data.
pub trait CustomMenuDataAdapter: Send + Sync {
    fn menu_type_id(&self) -> &Id;
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomMenuDataValue>;
    fn encode_outbound(
        &self,
        value: &CustomMenuDataValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()>;
}

/// Host-registered bidirectional semantic codec for a custom or complex `ParticleType`.
pub trait CustomParticleCodec: Send + Sync {
    fn particle_type_id(&self) -> &Id;
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomParticleValue>;
    fn encode_outbound(
        &self,
        value: &CustomParticleValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()>;
}

/// Bundle of explicitly registered Step 23 custom codecs.
///
/// Every modded recipe serializer, custom ingredient serializer, extended menu
/// data payload, and complex/modded particle type MUST be registered here;
/// anything unregistered fails closed.
#[derive(Default)]
pub struct RecipesTagsCustomCodecs {
    recipes: BTreeMap<Id, Arc<dyn CustomRecipeSerializerCodec>>,
    ingredients: BTreeMap<Id, Arc<dyn CustomIngredientCodec>>,
    menus: BTreeMap<Id, Arc<dyn CustomMenuDataAdapter>>,
    particles: BTreeMap<Id, Arc<dyn CustomParticleCodec>>,
}

impl std::fmt::Debug for RecipesTagsCustomCodecs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecipesTagsCustomCodecs")
            .field("recipes", &self.recipes.keys().collect::<Vec<_>>())
            .field("ingredients", &self.ingredients.keys().collect::<Vec<_>>())
            .field("menus", &self.menus.keys().collect::<Vec<_>>())
            .field("particles", &self.particles.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Clone for RecipesTagsCustomCodecs {
    fn clone(&self) -> Self {
        Self {
            recipes: self.recipes.clone(),
            ingredients: self.ingredients.clone(),
            menus: self.menus.clone(),
            particles: self.particles.clone(),
        }
    }
}

impl RecipesTagsCustomCodecs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_recipe(&mut self, codec: Box<dyn CustomRecipeSerializerCodec>) -> Result<()> {
        let id = codec.serializer_id().clone();
        if is_builtin_recipe_serializer(id.as_str()) {
            return Err(Error::Invalid(
                "custom recipe serializer cannot shadow built-in minecraft serializer",
            ));
        }
        if self.recipes.contains_key(&id) {
            return Err(Error::Duplicate(format!("custom recipe serializer {id}")));
        }
        self.recipes.insert(id, Arc::from(codec));
        Ok(())
    }

    pub fn register_ingredient(&mut self, codec: Box<dyn CustomIngredientCodec>) -> Result<()> {
        let id = codec.serializer_id().clone();
        if self.ingredients.contains_key(&id) {
            return Err(Error::Duplicate(format!(
                "custom ingredient serializer {id}"
            )));
        }
        self.ingredients.insert(id, Arc::from(codec));
        Ok(())
    }

    pub fn register_menu(&mut self, adapter: Box<dyn CustomMenuDataAdapter>) -> Result<()> {
        let id = adapter.menu_type_id().clone();
        if self.menus.contains_key(&id) {
            return Err(Error::Duplicate(format!("custom menu adapter {id}")));
        }
        self.menus.insert(id, Arc::from(adapter));
        Ok(())
    }

    pub fn register_particle(&mut self, codec: Box<dyn CustomParticleCodec>) -> Result<()> {
        let id = codec.particle_type_id().clone();
        if BLOCK_STATE_PARTICLE_TYPES.contains(&id.as_str())
            || id.as_str() == "minecraft:item"
            || id.as_str() == "minecraft:dust"
            || id.as_str() == "minecraft:entity_effect"
        {
            return Err(Error::Invalid(
                "custom particle codec cannot shadow built-in typed particle",
            ));
        }
        if self.particles.contains_key(&id) {
            return Err(Error::Duplicate(format!("custom particle codec {id}")));
        }
        self.particles.insert(id, Arc::from(codec));
        Ok(())
    }
}

// ============================================================================
// RecipesTagsTranslator (Bidirectional, Epoch/Lifetime-Bound, Fail-Closed)
// ============================================================================

enum TranslatorBacking<'a> {
    Endpoints {
        inbound: BTreeMap<Id, RecipesTagsEndpointReader>,
        outbound: BTreeMap<Id, RecipesTagsEndpointReader>,
    },
    Snapshot(&'a PublishedContentSnapshot),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParticleDispatch {
    BlockState,
    ItemStack,
    Dust,
    Color,
    Custom,
    Simple,
    Unsupported,
}

/// Bidirectional semantic translator for Step 23 (`recipes-tags`) wired into
/// Step 19's [`crate::content_transaction::ContentTransactionHost`], Step 20's
/// [`ItemSemanticTranslator`], and optionally Step 21's [`BlockStateTable`].
const CORE_REQUIRED_REGISTRIES: [&str; 3] = [
    REGISTRY_RECIPE_TYPE,
    REGISTRY_RECIPE_SERIALIZER,
    REGISTRY_MENU,
];

static NEXT_RECIPE_UPDATE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
enum LatestRecipeUpdate {
    Inbound {
        seq: u64,
        publication_id: u64,
        decoded_digest: [u8; 32],
    },
    Outbound {
        publication_id: u64,
        recipes_digest: [u8; 32],
    },
}

#[derive(Debug, Default)]
struct RecipeIndexState {
    active_generation: Option<u64>,
    active_local_digest: Option<(u64, [u8; 32])>,
    latest_update: Option<LatestRecipeUpdate>,
}

/// Bidirectional semantic translator for Step 23 recipes, tags, menus,
/// merchants, particles, stats, sounds, mob effects, and attributes.
///
/// # Recipe-Set Peer Cutover & In-Flight Drop Policy
/// Because Minecraft 1.21.1 (`protocol 767`) has no explicit acknowledgment
/// packet for `minecraft:update_recipes` and dependent wire packets carry only
/// a recipe `ResourceLocation` (not a recipe-set generation tag), this
/// translator enforces a strict single-active-[`RecipeIndex`] cutover:
/// - Accepting a new inbound `UpdateRecipesPacket` via
///   [`Self::decode_inbound_update_recipes`] immediately retires the prior
///   active [`RecipeIndex`] generation before downstream delivery completes.
/// - Encoding an authored outbound `UpdateRecipesPacket` via
///   [`Self::encode_outbound_update_recipes`] or
///   [`Self::encode_outbound_update_recipes_and_index`] likewise advances local
///   recipe-set tracking at encode time before network transmission completes.
/// - Any dependent recipe call (`PlaceRecipePacket`, `PlaceGhostRecipePacket`,
///   `RecipeBookSeenRecipePacket`, `RecipeBookUpdatePacket`) invoked with a
///   retired [`RecipeIndex`] (or revoked publication) is **explicitly refused** with
///   [`Error::State`]; calls invoked with the newly active [`RecipeIndex`]
///   whose wire packet references a recipe ID absent from that index are
///   refused with [`Error::Missing`]. Relays handling cutover drops should
///   treat both `Error::State` (retired index) and `Error::Missing` (absent
///   recipe ID in the current index) on dependent recipe packets as cutover
///   refusals.
/// - **Reused recipe-ID caveat:** because wire requests carry no generation
///   identifier, once the caller installs the new active [`RecipeIndex`], a
///   delayed wire request from a peer still on the old set will pass membership
///   validation if the new set reuses the same recipe ID (resolving against the
///   successor recipe definition), even when codec and send calls are
///   serialized.
/// - Callers relaying `UpdateRecipes` must serialize codec and send ordering
///   with dependent recipe traffic; embeddings that modify recipe definitions
///   under reused recipe IDs and cannot tolerate cutover ambiguity **must
///   fence or drain peer traffic** around `UpdateRecipes` rather than relying
///   on index-based cutover drops alone.
pub struct RecipesTagsTranslator<'a> {
    translator_id: u64,
    epoch: u64,
    lifetime: ContentLifetime,
    limits: RecipesTagsLimits,
    item_translator: &'a ItemSemanticTranslator<'a>,
    block_states: Option<&'a BlockStateTable>,
    backing: TranslatorBacking<'a>,
    custom_codecs: RecipesTagsCustomCodecs,
    bound_publication_id: Mutex<Option<u64>>,
    recipe_index_state: Mutex<RecipeIndexState>,
}

impl<'a> RecipesTagsTranslator<'a> {
    /// Construct a translator backed by live read-only [`RecipesTagsEndpointReader`]s.
    ///
    /// Requires symmetric `Inbound` and `Outbound` endpoints covering at least
    /// `minecraft:recipe_type`, `minecraft:recipe_serializer`, and `minecraft:menu`
    /// (plus any additional bound registries such as `minecraft:item`,
    /// `minecraft:block`, `minecraft:entity_type`, `minecraft:fluid`,
    /// `minecraft:sound_event`, `minecraft:mob_effect`, `minecraft:attribute`,
    /// `minecraft:particle_type`, `minecraft:stat_type`, `minecraft:custom_stat`,
    /// or `neoforge:ingredient_serializer`).
    pub fn from_endpoints(
        epoch: u64,
        lifetime: ContentLifetime,
        limits: RecipesTagsLimits,
        item_translator: &'a ItemSemanticTranslator<'a>,
        block_states: Option<&'a BlockStateTable>,
        endpoints: Vec<RecipesTagsEndpointReader>,
        custom_codecs: RecipesTagsCustomCodecs,
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid(
                "recipes/tags translator epoch must be non-zero",
            ));
        }
        limits.validate()?;
        if item_translator.epoch() != epoch || item_translator.lifetime() != &lifetime {
            return Err(Error::State(
                "item translator epoch/lifetime does not match recipes/tags translator",
            ));
        }
        if let Some(bs) = block_states {
            if !bs.is_valid_for(epoch, &lifetime) {
                return Err(Error::State(
                    "block state table epoch/lifetime does not match recipes/tags translator",
                ));
            }
        }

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

        for required in [
            REGISTRY_RECIPE_TYPE,
            REGISTRY_RECIPE_SERIALIZER,
            REGISTRY_MENU,
        ] {
            let reg = Id::parse(required)?;
            if !inbound.contains_key(&reg) || !outbound.contains_key(&reg) {
                return Err(Error::Missing(format!(
                    "recipes/tags translator requires symmetric inbound/outbound endpoints for {required}"
                )));
            }
        }

        let in_keys: BTreeSet<&Id> = inbound.keys().collect();
        let out_keys: BTreeSet<&Id> = outbound.keys().collect();
        if in_keys != out_keys {
            return Err(Error::Invalid(
                "recipes/tags translator endpoints must cover identical registries in both directions",
            ));
        }

        let translator = Self {
            translator_id: NEXT_TRANSLATOR_ID.fetch_add(1, Ordering::Relaxed),
            epoch,
            lifetime,
            limits,
            item_translator,
            block_states,
            backing: TranslatorBacking::Endpoints { inbound, outbound },
            custom_codecs,
            bound_publication_id: Mutex::new(None),
            recipe_index_state: Mutex::new(RecipeIndexState::default()),
        };
        if translator.core_endpoints_active() {
            translator.verify_active_publication()?;
        }
        Ok(translator)
    }

    /// Construct a translator backed by an immutable [`PublishedContentSnapshot`].
    pub fn from_snapshot(
        epoch: u64,
        lifetime: ContentLifetime,
        limits: RecipesTagsLimits,
        item_translator: &'a ItemSemanticTranslator<'a>,
        block_states: Option<&'a BlockStateTable>,
        snapshot: &'a PublishedContentSnapshot,
        custom_codecs: RecipesTagsCustomCodecs,
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid(
                "recipes/tags translator epoch must be non-zero",
            ));
        }
        limits.validate()?;
        if snapshot.is_revoked() {
            return Err(Error::State(
                "recipes/tags snapshot publication has been revoked",
            ));
        }
        if snapshot.epoch() != epoch || snapshot.lifetime() != &lifetime {
            return Err(Error::State(
                "recipes/tags snapshot epoch/lifetime mismatch",
            ));
        }
        if item_translator.epoch() != epoch || item_translator.lifetime() != &lifetime {
            return Err(Error::State(
                "item translator epoch/lifetime does not match recipes/tags translator",
            ));
        }
        if let Some(bs) = block_states {
            if !bs.is_valid_for(epoch, &lifetime) {
                return Err(Error::State(
                    "block state table epoch/lifetime does not match recipes/tags translator",
                ));
            }
        }
        for required in [
            REGISTRY_RECIPE_TYPE,
            REGISTRY_RECIPE_SERIALIZER,
            REGISTRY_MENU,
        ] {
            let reg = Id::parse(required)?;
            snapshot.table(&reg)?;
        }

        let translator = Self {
            translator_id: NEXT_TRANSLATOR_ID.fetch_add(1, Ordering::Relaxed),
            epoch,
            lifetime,
            limits,
            item_translator,
            block_states,
            backing: TranslatorBacking::Snapshot(snapshot),
            custom_codecs,
            bound_publication_id: Mutex::new(None),
            recipe_index_state: Mutex::new(RecipeIndexState::default()),
        };
        translator.verify_active_publication()?;
        Ok(translator)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn limits(&self) -> RecipesTagsLimits {
        self.limits
    }

    /// Rebind an endpoint-backed translator to a new committed `epoch` and
    /// [`ContentLifetime`], reusing the live endpoint handles and custom codecs.
    pub fn rebind_epoch<'b>(
        &self,
        epoch: u64,
        lifetime: ContentLifetime,
        item_translator: &'b ItemSemanticTranslator<'b>,
        block_states: Option<&'b BlockStateTable>,
    ) -> Result<RecipesTagsTranslator<'b>> {
        if epoch == 0 {
            return Err(Error::Invalid(
                "recipes/tags translator epoch must be non-zero",
            ));
        }
        if item_translator.epoch() != epoch || item_translator.lifetime() != &lifetime {
            return Err(Error::State(
                "item translator epoch/lifetime does not match rebound epoch",
            ));
        }
        if let Some(bs) = block_states {
            if !bs.is_valid_for(epoch, &lifetime) {
                return Err(Error::State(
                    "block state table epoch/lifetime does not match rebound epoch",
                ));
            }
        }
        match &self.backing {
            TranslatorBacking::Endpoints { inbound, outbound } => {
                let translator = RecipesTagsTranslator {
                    translator_id: NEXT_TRANSLATOR_ID.fetch_add(1, Ordering::Relaxed),
                    epoch,
                    lifetime,
                    limits: self.limits,
                    item_translator,
                    block_states,
                    backing: TranslatorBacking::Endpoints {
                        inbound: inbound.clone(),
                        outbound: outbound.clone(),
                    },
                    custom_codecs: self.custom_codecs.clone(),
                    bound_publication_id: Mutex::new(None),
                    recipe_index_state: Mutex::new(RecipeIndexState::default()),
                };
                if translator.core_endpoints_active() {
                    translator.verify_active_publication()?;
                }
                Ok(translator)
            }
            TranslatorBacking::Snapshot(_) => Err(Error::State(
                "cannot rebind_epoch on snapshot-backed translator; use rebind_snapshot",
            )),
        }
    }

    /// Rebind to a new [`PublishedContentSnapshot`].
    pub fn rebind_snapshot<'b>(
        &self,
        epoch: u64,
        lifetime: ContentLifetime,
        item_translator: &'b ItemSemanticTranslator<'b>,
        block_states: Option<&'b BlockStateTable>,
        snapshot: &'b PublishedContentSnapshot,
    ) -> Result<RecipesTagsTranslator<'b>> {
        RecipesTagsTranslator::from_snapshot(
            epoch,
            lifetime,
            self.limits,
            item_translator,
            block_states,
            snapshot,
            self.custom_codecs.clone(),
        )
    }

    fn core_endpoints_active(&self) -> bool {
        match &self.backing {
            TranslatorBacking::Endpoints { inbound, outbound } => {
                CORE_REQUIRED_REGISTRIES.iter().any(|req| {
                    Id::parse(req).is_ok_and(|id| {
                        inbound.get(&id).is_some_and(|r| r.active_epoch().is_some())
                            || outbound
                                .get(&id)
                                .is_some_and(|r| r.active_epoch().is_some())
                    })
                })
            }
            TranslatorBacking::Snapshot(_) => true,
        }
    }

    /// Verify that this translator, its `ItemSemanticTranslator`, its optional
    /// `BlockStateTable`, all required core endpoints, and any active optional
    /// endpoints (or snapshot) currently share a single finalized content
    /// publication matching `(self.epoch, &self.lifetime)`, and pin this
    /// translator instance to its first observed `publication_id` so a
    /// replacement host reusing `(epoch, lifetime)` still requires an explicit
    /// rebind.
    fn verify_active_publication(&self) -> Result<u64> {
        let item_pub = self.item_translator.live_publication_id()?;
        if let Some(bs) = self.block_states {
            if !bs.is_valid_for(self.epoch, &self.lifetime) {
                return Err(Error::State(
                    "block state table epoch/lifetime does not match recipes/tags translator",
                ));
            }
            if bs.publication_id() != item_pub {
                return Err(Error::State(
                    "block state table publication does not match item translator publication",
                ));
            }
        }
        match &self.backing {
            TranslatorBacking::Endpoints { inbound, outbound } => {
                for (reg_id, in_reader) in inbound {
                    let out_reader = outbound.get(reg_id).ok_or_else(|| {
                        Error::Missing(format!("unbound outbound registry {reg_id}"))
                    })?;
                    let is_core = CORE_REQUIRED_REGISTRIES.contains(&reg_id.as_str());
                    if is_core {
                        let in_pub = in_reader.active_publication_id(self.epoch, &self.lifetime)?;
                        let out_pub =
                            out_reader.active_publication_id(self.epoch, &self.lifetime)?;
                        if in_pub != item_pub || out_pub != item_pub {
                            return Err(Error::State(
                                "recipes/tags core endpoint publication does not match item translator publication",
                            ));
                        }
                    } else {
                        let in_pub = in_reader
                            .active_publication_id_if_active(self.epoch, &self.lifetime)?;
                        let out_pub = out_reader
                            .active_publication_id_if_active(self.epoch, &self.lifetime)?;
                        match (in_pub, out_pub) {
                            (Some(ip), Some(op)) => {
                                if ip != item_pub || op != item_pub {
                                    return Err(Error::State(
                                        "recipes/tags optional endpoint publication does not match item translator publication",
                                    ));
                                }
                            }
                            (None, None) => {
                                // Optional registry omitted by server sync: allowed for unrelated
                                // packets, while any packet referencing this registry still fails closed.
                            }
                            _ => {
                                return Err(Error::State(
                                    "recipes/tags optional endpoint is active in only one direction",
                                ));
                            }
                        }
                    }
                }
            }
            TranslatorBacking::Snapshot(snapshot) => {
                if snapshot.is_revoked() {
                    return Err(Error::State(
                        "recipes/tags snapshot publication has been revoked",
                    ));
                }
                if snapshot.epoch() != self.epoch || snapshot.lifetime() != &self.lifetime {
                    return Err(Error::State(
                        "recipes/tags snapshot epoch/lifetime mismatch",
                    ));
                }
                if snapshot.publication_id() != item_pub {
                    return Err(Error::State(
                        "recipes/tags snapshot publication does not match item translator publication",
                    ));
                }
            }
        }
        let mut bound = self
            .bound_publication_id
            .lock()
            .map_err(|_| Error::State("bound publication mutex poisoned"))?;
        match *bound {
            Some(pinned) if pinned != item_pub => {
                return Err(Error::State(
                    "recipes/tags translator is pinned to a different content publication; rebind required",
                ));
            }
            None => {
                *bound = Some(item_pub);
            }
            Some(_) => {}
        }
        Ok(item_pub)
    }

    fn with_packet_publication<T>(
        &self,
        f: impl FnOnce(u64, &ItemSemanticTranslator<'a>) -> Result<T>,
    ) -> Result<T> {
        let pub_id = self.verify_active_publication()?;
        let pinned_item = self.item_translator.pinned_to_publication(pub_id);
        let result = f(pub_id, &pinned_item)?;
        if self.verify_active_publication()? != pub_id {
            return Err(Error::State(
                "recipes/tags publication changed during packet codec",
            ));
        }
        Ok(result)
    }

    fn ensure_registry_bound(&self, registry: &str, expected_pub_id: u64) -> Result<()> {
        let reg_id = Id::parse(registry)?;
        match &self.backing {
            TranslatorBacking::Endpoints { inbound, outbound } => {
                let in_reader = inbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("unbound registry {reg_id}")))?;
                let out_reader = outbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("unbound registry {reg_id}")))?;
                let in_pub = in_reader.active_publication_id(self.epoch, &self.lifetime)?;
                let out_pub = out_reader.active_publication_id(self.epoch, &self.lifetime)?;
                if in_pub != expected_pub_id || out_pub != expected_pub_id {
                    return Err(Error::State(
                        "registry endpoint publication does not match packet publication",
                    ));
                }
                Ok(())
            }
            TranslatorBacking::Snapshot(snapshot) => {
                if snapshot.publication_id() != expected_pub_id {
                    return Err(Error::State("recipes/tags snapshot publication mismatch"));
                }
                snapshot.table(&reg_id)?;
                Ok(())
            }
        }
    }

    fn translate_inbound(
        &self,
        registry: &str,
        server_id: i32,
        expected_pub_id: u64,
    ) -> Result<LocalRegistryRef> {
        let reg_id = Id::parse(registry)?;
        match &self.backing {
            TranslatorBacking::Endpoints { inbound, .. } => {
                let handle = inbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("unbound inbound registry {reg_id}")))?;
                handle.translate_inbound_for_publication(
                    self.epoch,
                    &self.lifetime,
                    expected_pub_id,
                    server_id,
                )
            }
            TranslatorBacking::Snapshot(snapshot) => {
                if snapshot.publication_id() != expected_pub_id {
                    return Err(Error::State("recipes/tags snapshot publication mismatch"));
                }
                let table = snapshot.table(&reg_id)?;
                let entry = table.translate_inbound(server_id)?;
                Ok(LocalRegistryRef {
                    id: entry.id.clone(),
                    local_id: entry.local_id,
                })
            }
        }
    }

    fn translate_outbound(
        &self,
        registry: &str,
        local: &LocalRegistryRef,
        expected_pub_id: u64,
    ) -> Result<i32> {
        let reg_id = Id::parse(registry)?;
        match &self.backing {
            TranslatorBacking::Endpoints { outbound, .. } => {
                let handle = outbound
                    .get(&reg_id)
                    .ok_or_else(|| Error::Missing(format!("unbound outbound registry {reg_id}")))?;
                handle.translate_outbound_for_publication(
                    self.epoch,
                    &self.lifetime,
                    expected_pub_id,
                    local,
                )
            }
            TranslatorBacking::Snapshot(snapshot) => {
                if snapshot.publication_id() != expected_pub_id {
                    return Err(Error::State("recipes/tags snapshot publication mismatch"));
                }
                let table = snapshot.table(&reg_id)?;
                let entry = table.translate_outbound(local.local_id)?;
                if entry.id != local.id {
                    return Err(Error::Invalid(
                        "local registry ref id does not match published local_id",
                    ));
                }
                Ok(entry.server_id)
            }
        }
    }

    /// Build a publication-bound [`RecipeIndex`] for a decoded inbound
    /// [`UpdateRecipesPacket`] and record it as this translator's active
    /// recipe-set generation, superseding any earlier index.
    ///
    /// Only an [`UpdateRecipesPacket`] decoded by this translator under its
    /// current active publication and matching the latest recipe update may be
    /// indexed here. To index a locally authored recipe set, call
    /// [`Self::build_local_recipe_index`].
    pub fn build_recipe_index(&self, pkt: &UpdateRecipesPacket) -> Result<RecipeIndex> {
        let publication_id = self.verify_active_publication()?;
        let origin = pkt.decoded_origin.as_ref().ok_or(Error::State(
            "locally authored UpdateRecipesPacket must be indexed via build_local_recipe_index",
        ))?;
        if origin.translator_id != self.translator_id || origin.publication_id != publication_id {
            return Err(Error::State(
                "decoded UpdateRecipesPacket does not belong to this active translator publication",
            ));
        }
        let mut recipes = BTreeMap::new();
        for holder in &pkt.recipes {
            if recipes
                .insert(holder.id.clone(), holder.serializer.clone())
                .is_some()
            {
                return Err(Error::Duplicate(format!("recipe {}", holder.id)));
            }
        }
        if recipe_set_sha256(&pkt.recipes) != origin.decoded_digest {
            return Err(Error::State(
                "decoded UpdateRecipesPacket was modified after decode; use build_local_recipe_index for locally edited recipe sets",
            ));
        }
        let mut state = self
            .recipe_index_state
            .lock()
            .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
        let matches_latest_inbound = matches!(
            &state.latest_update,
            Some(LatestRecipeUpdate::Inbound {
                seq,
                publication_id: rec_pub,
                decoded_digest,
            }) if *seq == origin.update_seq
                && *rec_pub == publication_id
                && *decoded_digest == origin.decoded_digest
        );
        if !matches_latest_inbound {
            return Err(Error::State(
                "decoded UpdateRecipesPacket has been superseded by a newer recipe update",
            ));
        }
        let generation = NEXT_RECIPE_SET_GENERATION.fetch_add(1, Ordering::Relaxed);
        state.active_generation = Some(generation);
        state.active_local_digest = None;
        Ok(RecipeIndex {
            translator_id: self.translator_id,
            publication_id,
            epoch: self.epoch,
            lifetime: self.lifetime.clone(),
            generation,
            recipes,
        })
    }

    /// Preflight-validate top-level recipe ingredients before encoding any
    /// item stack or invoking custom codecs. Intentionally retained alongside
    /// `encode_ingredient`'s own checks (needed for nested custom ingredients)
    /// so ingredient limit, codec-registration, and serializer-translation
    /// errors take precedence over earlier ingredients' item-stack errors in
    /// both outbound encoding and `build_local_recipe_index`.
    fn validate_ingredient_invariants(
        &self,
        ingredient: &Ingredient,
        publication_id: u64,
    ) -> Result<()> {
        match ingredient {
            Ingredient::Vanilla(items) => {
                if items.len() > self.limits.max_ingredient_items {
                    return Err(Error::Limit("item wire count"));
                }
                Ok(())
            }
            Ingredient::Custom {
                serializer,
                payload,
            } => {
                if payload.as_bytes().len() > self.limits.max_custom_ingredient_bytes {
                    return Err(Error::Limit("custom ingredient payload"));
                }
                if !self.custom_codecs.ingredients.contains_key(&serializer.id) {
                    return Err(Error::UnsupportedTask(format!(
                        "unregistered custom ingredient serializer {}",
                        serializer.id
                    )));
                }
                let _ = self.translate_outbound(
                    REGISTRY_INGREDIENT_SERIALIZER,
                    serializer,
                    publication_id,
                )?;
                Ok(())
            }
        }
    }

    fn validate_recipe_holder_body(
        &self,
        holder: &RecipeHolder,
        publication_id: u64,
    ) -> Result<()> {
        let ser = holder.serializer.id.as_str();
        match &holder.body {
            RecipeBody::CraftingShaped {
                group,
                width,
                height,
                ingredients,
                ..
            } => {
                if ser != "minecraft:crafting_shaped" {
                    return Err(Error::Invalid("serializer mismatch for CraftingShaped"));
                }
                if *width == 0
                    || *height == 0
                    || *width > self.limits.max_crafting_grid_dim
                    || *height > self.limits.max_crafting_grid_dim
                {
                    return Err(Error::Invalid("shaped recipe grid dimensions"));
                }
                if width.checked_mul(*height) != Some(ingredients.len()) {
                    return Err(Error::Invalid(
                        "shaped recipe ingredient count must equal width * height",
                    ));
                }
                if group.len() > self.limits.max_recipe_string_bytes {
                    return Err(Error::Limit("item wire string"));
                }
                for ing in ingredients {
                    self.validate_ingredient_invariants(ing, publication_id)?;
                }
                Ok(())
            }
            RecipeBody::CraftingShapeless {
                group, ingredients, ..
            } => {
                if ser != "minecraft:crafting_shapeless" {
                    return Err(Error::Invalid("serializer mismatch for CraftingShapeless"));
                }
                if ingredients.is_empty() {
                    return Err(Error::Invalid(
                        "shapeless recipe must have at least one ingredient",
                    ));
                }
                if ingredients.len() > self.limits.max_shapeless_ingredients {
                    return Err(Error::Limit("item wire count"));
                }
                if group.len() > self.limits.max_recipe_string_bytes {
                    return Err(Error::Limit("item wire string"));
                }
                for ing in ingredients {
                    self.validate_ingredient_invariants(ing, publication_id)?;
                }
                Ok(())
            }
            RecipeBody::Cooking {
                kind,
                group,
                ingredient,
                experience_bits,
                cooking_time,
                ..
            } => {
                if ser != kind.serializer_id() {
                    return Err(Error::Invalid(
                        "cooking recipe kind does not match recipe serializer",
                    ));
                }
                let exp = f32::from_bits(*experience_bits);
                if !exp.is_finite() || exp < 0.0 {
                    return Err(Error::Invalid("cooking experience must be finite >= 0"));
                }
                if *cooking_time < 0 {
                    return Err(Error::Invalid("negative cooking time"));
                }
                if group.len() > self.limits.max_recipe_string_bytes {
                    return Err(Error::Limit("item wire string"));
                }
                self.validate_ingredient_invariants(ingredient, publication_id)?;
                Ok(())
            }
            RecipeBody::Stonecutting {
                group, ingredient, ..
            } => {
                if ser != "minecraft:stonecutting" {
                    return Err(Error::Invalid("serializer mismatch for Stonecutting"));
                }
                if group.len() > self.limits.max_recipe_string_bytes {
                    return Err(Error::Limit("item wire string"));
                }
                self.validate_ingredient_invariants(ingredient, publication_id)?;
                Ok(())
            }
            RecipeBody::SmithingTransform {
                template,
                base,
                addition,
                ..
            } => {
                if ser != "minecraft:smithing_transform" {
                    return Err(Error::Invalid("serializer mismatch for SmithingTransform"));
                }
                self.validate_ingredient_invariants(template, publication_id)?;
                self.validate_ingredient_invariants(base, publication_id)?;
                self.validate_ingredient_invariants(addition, publication_id)?;
                Ok(())
            }
            RecipeBody::SmithingTrim {
                template,
                base,
                addition,
            } => {
                if ser != "minecraft:smithing_trim" {
                    return Err(Error::Invalid("serializer mismatch for SmithingTrim"));
                }
                self.validate_ingredient_invariants(template, publication_id)?;
                self.validate_ingredient_invariants(base, publication_id)?;
                self.validate_ingredient_invariants(addition, publication_id)
            }
            RecipeBody::SpecialCrafting { .. } => {
                if !is_builtin_special_crafting_serializer(ser) {
                    return Err(Error::Invalid("serializer mismatch for SpecialCrafting"));
                }
                Ok(())
            }
            RecipeBody::Custom(payload) => {
                if is_builtin_recipe_serializer(ser) {
                    return Err(Error::Invalid(
                        "built-in recipe serializer cannot use RecipeBody::Custom",
                    ));
                }
                if payload.as_bytes().len() > self.limits.max_custom_recipe_bytes {
                    return Err(Error::Limit("custom recipe payload"));
                }
                if !self
                    .custom_codecs
                    .recipes
                    .contains_key(&holder.serializer.id)
                {
                    return Err(Error::UnsupportedTask(format!(
                        "unregistered custom recipe serializer {}",
                        holder.serializer.id
                    )));
                }
                Ok(())
            }
        }
    }

    /// Build a publication-bound [`RecipeIndex`] for a locally authored
    /// [`UpdateRecipesPacket`] (constructed via [`UpdateRecipesPacket::new`])
    /// on the current active publication.
    ///
    /// Validates full outbound encodability against the current publication
    /// (every recipe serializer, body invariant, item stack, ingredient, custom
    /// codec, nesting/stack/NBT budget, and packet size limit), rejects packets
    /// decoded from inbound wire traffic (which must use
    /// [`Self::build_recipe_index`]), refuses to supersede a newer inbound
    /// update (`LatestRecipeUpdate::Inbound`) without encoding a new outbound
    /// recipe set, rejects stale local sets that do not match the latest
    /// outbound-encoded recipe set on this publication, and advances the
    /// translator's active [`RecipeIndex`] generation (and active local digest)
    /// so earlier [`RecipeIndex`] instances cannot be reused. It does **not**
    /// advance `latest_update` as if an outbound packet had been encoded.
    ///
    /// Because validation runs the outbound encoder (invoking any registered
    /// custom recipe, ingredient, and data-component codecs) and discards the
    /// resulting wire bytes, separately calling
    /// [`Self::encode_outbound_update_recipes`] on the same packet invokes
    /// those codecs again. Callers that need both the encoded wire bytes and
    /// the active [`RecipeIndex`] should use
    /// [`Self::encode_outbound_update_recipes_and_index`].
    pub fn build_local_recipe_index(&self, pkt: &UpdateRecipesPacket) -> Result<RecipeIndex> {
        let _active_pub = self.verify_active_publication()?;
        if pkt.decoded_origin.is_some() {
            return Err(Error::State(
                "decoded UpdateRecipesPacket must be indexed via build_recipe_index on its originating publication",
            ));
        }
        if pkt.recipes.len() > self.limits.max_recipes {
            return Err(Error::Limit("recipes"));
        }
        {
            let state = self
                .recipe_index_state
                .lock()
                .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
            if matches!(
                &state.latest_update,
                Some(LatestRecipeUpdate::Inbound { .. })
            ) {
                return Err(Error::State(
                    "local UpdateRecipesPacket cannot supersede a newer inbound recipe update without encoding a new outbound recipe set",
                ));
            }
        }
        let (publication_id, _wire) = self.encode_outbound_update_recipes_inner(pkt)?;
        let local_digest = recipe_set_sha256(&pkt.recipes);
        let recipes: BTreeMap<Id, LocalRegistryRef> = pkt
            .recipes
            .iter()
            .map(|holder| (holder.id.clone(), holder.serializer.clone()))
            .collect();
        let mut state = self
            .recipe_index_state
            .lock()
            .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
        Self::check_local_recipe_update_state(&state, publication_id, local_digest)?;
        let generation = NEXT_RECIPE_SET_GENERATION.fetch_add(1, Ordering::Relaxed);
        state.active_generation = Some(generation);
        state.active_local_digest = Some((publication_id, local_digest));
        Ok(RecipeIndex {
            translator_id: self.translator_id,
            publication_id,
            epoch: self.epoch,
            lifetime: self.lifetime.clone(),
            generation,
            recipes,
        })
    }

    fn check_local_recipe_update_state(
        state: &RecipeIndexState,
        publication_id: u64,
        local_digest: [u8; 32],
    ) -> Result<()> {
        match &state.latest_update {
            Some(LatestRecipeUpdate::Inbound { .. }) => Err(Error::State(
                "local UpdateRecipesPacket cannot supersede a newer inbound recipe update without encoding a new outbound recipe set",
            )),
            Some(LatestRecipeUpdate::Outbound {
                publication_id: recorded_pub,
                recipes_digest: latest_outbound_digest,
            }) if *recorded_pub == publication_id && *latest_outbound_digest != local_digest => {
                Err(Error::State(
                    "local UpdateRecipesPacket does not match the latest outbound-encoded recipe set for this publication",
                ))
            }
            _ => Ok(()),
        }
    }

    /// Atomically encode a locally authored [`UpdateRecipesPacket`] into
    /// outbound wire bytes and activate its [`RecipeIndex`] under the same
    /// active publication.
    ///
    /// Explicitly records and indexes the authored update as an outbound
    /// publication even if its recipe IDs and serializers match a prior inbound
    /// update.
    ///
    /// # Peer cutover & delivery ordering policy
    /// Local recipe-set tracking advances once wire encoding succeeds, prior to
    /// network transmission. Calls using a retired [`RecipeIndex`] are refused
    /// with `Error::State` and calls using the new index for a recipe ID absent
    /// from it are refused with `Error::Missing`; however, because wire
    /// requests carry no generation tag, a delayed
    /// peer request for a recipe ID reused by the new set can match the
    /// successor definition unless the embedding fences or drains peer traffic
    /// around the update. If outbound delivery fails or is interrupted, the
    /// caller must halt dependent recipe traffic and re-establish a known
    /// common recipe set (or restart the session).
    pub fn encode_outbound_update_recipes_and_index(
        &self,
        pkt: &UpdateRecipesPacket,
    ) -> Result<(Vec<u8>, RecipeIndex)> {
        if pkt.decoded_origin.is_some() {
            return Err(Error::State(
                "decoded UpdateRecipesPacket must be indexed via build_recipe_index on its originating publication",
            ));
        }
        let (pub_id, wire) = self.encode_outbound_update_recipes_inner(pkt)?;
        let outbound_membership: BTreeMap<Id, LocalRegistryRef> = pkt
            .recipes
            .iter()
            .map(|h| (h.id.clone(), h.serializer.clone()))
            .collect();
        let local_digest = recipe_set_sha256(&pkt.recipes);
        let mut state = self
            .recipe_index_state
            .lock()
            .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
        let generation = NEXT_RECIPE_SET_GENERATION.fetch_add(1, Ordering::Relaxed);
        state.active_generation = Some(generation);
        state.active_local_digest = Some((pub_id, local_digest));
        state.latest_update = Some(LatestRecipeUpdate::Outbound {
            publication_id: pub_id,
            recipes_digest: local_digest,
        });
        Ok((
            wire,
            RecipeIndex {
                translator_id: self.translator_id,
                publication_id: pub_id,
                epoch: self.epoch,
                lifetime: self.lifetime.clone(),
                generation,
                recipes: outbound_membership,
            },
        ))
    }

    fn verify_recipe_index(&self, index: &RecipeIndex) -> Result<()> {
        let live_pub = self.verify_active_publication()?;
        if index.translator_id != self.translator_id
            || index.publication_id != live_pub
            || index.epoch != self.epoch
            || index.lifetime != self.lifetime
        {
            return Err(Error::State(
                "recipe index does not belong to this active translator publication",
            ));
        }
        let state = self
            .recipe_index_state
            .lock()
            .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
        if state.active_generation != Some(index.generation) {
            return Err(Error::State(
                "recipe index has been superseded by a newer recipe publication",
            ));
        }
        Ok(())
    }

    fn classify_particle(&self, id: &Id) -> ParticleDispatch {
        let s = id.as_str();
        if BLOCK_STATE_PARTICLE_TYPES.contains(&s) {
            ParticleDispatch::BlockState
        } else if s == "minecraft:item" {
            ParticleDispatch::ItemStack
        } else if s == "minecraft:dust" {
            ParticleDispatch::Dust
        } else if s == "minecraft:entity_effect" {
            ParticleDispatch::Color
        } else if self.custom_codecs.particles.contains_key(id) {
            ParticleDispatch::Custom
        } else if BUILTIN_SIMPLE_PARTICLE_TYPES.contains(&s) {
            ParticleDispatch::Simple
        } else {
            ParticleDispatch::Unsupported
        }
    }

    // ------------------------------------------------------------------------
    // Tags (`ClientboundUpdateTagsPacket`)
    // ------------------------------------------------------------------------

    /// Decode and semantically translate an inbound `ClientboundUpdateTagsPacket`
    /// (`minecraft:update_tags`) for `Phase::Configuration` or `Phase::Play`.
    pub fn decode_inbound_update_tags(
        &self,
        phase: Phase,
        bytes: &[u8],
    ) -> Result<UpdateTagsPacket> {
        if !matches!(phase, Phase::Configuration | Phase::Play) {
            return Err(Error::Invalid(
                "update_tags packet is only valid in Configuration or Play phase",
            ));
        }
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let reg_count = r.read_count(self.limits.max_tag_registries)?;
            let mut registries =
                Vec::with_capacity(bounded_wire_capacity(reg_count, r.remaining()));
            let mut seen_registries = BTreeSet::new();
            let mut total_entries = 0usize;

            for _ in 0..reg_count {
                let registry = r.read_id()?;
                if !seen_registries.insert(registry.clone()) {
                    return Err(Error::Duplicate(format!("tag registry {registry}")));
                }
                self.ensure_registry_bound(registry.as_str(), pub_id)?;
                let tag_count = r.read_count(self.limits.max_tags_per_registry)?;
                let mut tags = Vec::with_capacity(bounded_wire_capacity(tag_count, r.remaining()));
                let mut seen_tags = BTreeSet::new();

                for _ in 0..tag_count {
                    let tag = r.read_id()?;
                    if !seen_tags.insert(tag.clone()) {
                        return Err(Error::Duplicate(format!("tag {tag} in {registry}")));
                    }
                    let entry_count = r.read_count(self.limits.max_entries_per_tag)?;
                    total_entries = total_entries
                        .checked_add(entry_count)
                        .filter(|n| *n <= self.limits.max_total_tag_entries)
                        .ok_or(Error::Limit("total tag entries"))?;
                    let mut entries =
                        Vec::with_capacity(bounded_wire_capacity(entry_count, r.remaining()));
                    let mut seen_ids = BTreeSet::new();
                    for _ in 0..entry_count {
                        let server_id = r.read_varint()?;
                        if server_id < 0 {
                            return Err(Error::Invalid("negative tag numeric id"));
                        }
                        if !seen_ids.insert(server_id) {
                            return Err(Error::Duplicate(format!(
                                "tag entry {server_id} in {registry}#{tag}"
                            )));
                        }
                        let local = self.translate_inbound(registry.as_str(), server_id, pub_id)?;
                        entries.push(local);
                    }
                    tags.push(TagEntry { tag, entries });
                }
                registries.push(TagRegistryEntries { registry, tags });
            }
            r.finish()?;
            Ok(UpdateTagsPacket { phase, registries })
        })
    }

    /// Encode a local [`UpdateTagsPacket`] into outbound wire bytes using server numeric IDs.
    pub fn encode_outbound_update_tags(&self, pkt: &UpdateTagsPacket) -> Result<Vec<u8>> {
        if !matches!(pkt.phase, Phase::Configuration | Phase::Play) {
            return Err(Error::Invalid(
                "update_tags packet is only valid in Configuration or Play phase",
            ));
        }
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            w.write_count(pkt.registries.len(), self.limits.max_tag_registries)?;
            let mut seen_registries = BTreeSet::new();
            let mut total_entries = 0usize;

            for reg in &pkt.registries {
                if !seen_registries.insert(reg.registry.clone()) {
                    return Err(Error::Duplicate(format!("tag registry {}", reg.registry)));
                }
                self.ensure_registry_bound(reg.registry.as_str(), pub_id)?;
                w.write_id(&reg.registry)?;
                w.write_count(reg.tags.len(), self.limits.max_tags_per_registry)?;
                let mut seen_tags = BTreeSet::new();
                for tag_entry in &reg.tags {
                    if !seen_tags.insert(tag_entry.tag.clone()) {
                        return Err(Error::Duplicate(format!(
                            "tag {} in {}",
                            tag_entry.tag, reg.registry
                        )));
                    }
                    w.write_id(&tag_entry.tag)?;
                    w.write_count(tag_entry.entries.len(), self.limits.max_entries_per_tag)?;
                    total_entries = total_entries
                        .checked_add(tag_entry.entries.len())
                        .filter(|n| *n <= self.limits.max_total_tag_entries)
                        .ok_or(Error::Limit("total tag entries"))?;
                    let mut seen_local = BTreeSet::new();
                    for local in &tag_entry.entries {
                        if !seen_local.insert(local.local_id) {
                            return Err(Error::Duplicate(format!(
                                "tag entry {} in {}#{}",
                                local.local_id, reg.registry, tag_entry.tag
                            )));
                        }
                        let server_id =
                            self.translate_outbound(reg.registry.as_str(), local, pub_id)?;
                        w.write_varint(server_id)?;
                    }
                }
            }
            Ok(w.finish())
        })
    }

    // ------------------------------------------------------------------------
    // Ingredients & Recipes (`ClientboundUpdateRecipesPacket` + follow-ups)
    // ------------------------------------------------------------------------

    fn decode_ingredient(
        &self,
        r: &mut ComponentWireReader<'_>,
        stack_budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
        pub_id: u64,
        item_tx: &ItemSemanticTranslator<'a>,
        depth: usize,
    ) -> Result<Ingredient> {
        if depth > self.limits.max_ingredient_depth {
            return Err(Error::Limit("ingredient nesting depth"));
        }
        let marker = r.read_varint()?;
        if marker == -1 {
            // NeoForge 21.1.248 custom ingredient wire format:
            // VarInt(-1) + VarInt(neoforge:ingredient_serializer id) + custom payload
            let serializer_server_id = r.read_varint()?;
            let serializer = self.translate_inbound(
                REGISTRY_INGREDIENT_SERIALIZER,
                serializer_server_id,
                pub_id,
            )?;
            let codec = self
                .custom_codecs
                .ingredients
                .get(&serializer.id)
                .ok_or_else(|| {
                    Error::UnsupportedTask(format!(
                        "unregistered custom ingredient serializer {}",
                        serializer.id
                    ))
                })?;
            let mut ctx = RecipesTagsCustomContext {
                translator: self,
                item_translator: item_tx,
                publication_id: pub_id,
                stack_budget,
                nbt_budget,
                ingredient_depth: depth,
            };
            let payload = codec.decode_inbound(r, &mut ctx)?;
            if payload.as_bytes().len() > self.limits.max_custom_ingredient_bytes {
                return Err(Error::Limit("custom ingredient payload"));
            }
            return Ok(Ingredient::Custom {
                serializer,
                payload,
            });
        }
        if marker < 0 {
            return Err(Error::Invalid("invalid negative ingredient count"));
        }
        let count = marker as usize;
        if count > self.limits.max_ingredient_items {
            return Err(Error::Limit("ingredient items"));
        }
        let mut items = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
        for _ in 0..count {
            let stack = item_tx.decode_non_empty_stack(r, 1, stack_budget, nbt_budget)?;
            items.push(stack);
        }
        Ok(Ingredient::Vanilla(items))
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_ingredient(
        &self,
        ingredient: &Ingredient,
        w: &mut ComponentWireWriter,
        stack_budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
        pub_id: u64,
        item_tx: &ItemSemanticTranslator<'a>,
        depth: usize,
    ) -> Result<()> {
        if depth > self.limits.max_ingredient_depth {
            return Err(Error::Limit("ingredient nesting depth"));
        }
        match ingredient {
            Ingredient::Vanilla(items) => {
                w.write_count(items.len(), self.limits.max_ingredient_items)?;
                for stack in items {
                    item_tx.encode_non_empty_stack(stack, w, 1, stack_budget, nbt_budget)?;
                }
                Ok(())
            }
            Ingredient::Custom {
                serializer,
                payload,
            } => {
                if payload.as_bytes().len() > self.limits.max_custom_ingredient_bytes {
                    return Err(Error::Limit("custom ingredient payload"));
                }
                let codec = self
                    .custom_codecs
                    .ingredients
                    .get(&serializer.id)
                    .ok_or_else(|| {
                        Error::UnsupportedTask(format!(
                            "unregistered custom ingredient serializer {}",
                            serializer.id
                        ))
                    })?;
                let server_id =
                    self.translate_outbound(REGISTRY_INGREDIENT_SERIALIZER, serializer, pub_id)?;
                w.write_varint(-1)?;
                w.write_varint(server_id)?;
                let mut ctx = RecipesTagsCustomContext {
                    translator: self,
                    item_translator: item_tx,
                    publication_id: pub_id,
                    stack_budget,
                    nbt_budget,
                    ingredient_depth: depth,
                };
                codec.encode_outbound(payload, w, &mut ctx)
            }
        }
    }

    /// Decode and semantically translate an inbound `ClientboundUpdateRecipesPacket`
    /// (`minecraft:update_recipes`).
    ///
    /// # Peer cutover policy
    /// On success, any previously active [`RecipeIndex`] generation is retired
    /// immediately before downstream delivery completes. Calls using a retired
    /// [`RecipeIndex`] are refused with `Error::State` and calls using the
    /// newly installed index for a recipe ID absent from it are refused with
    /// `Error::Missing`; once the new index is
    /// installed via [`Self::build_recipe_index`], delayed wire requests from a
    /// peer still on the old set can match a reused recipe ID under the
    /// successor definition unless the embedding fences or drains peer traffic.
    pub fn decode_inbound_update_recipes(&self, bytes: &[u8]) -> Result<UpdateRecipesPacket> {
        self.with_packet_publication(|pub_id, item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let mut stack_budget = StackBudget::with_max_stacks(
                item_tx.limits().max_nesting_depth,
                self.limits.max_recipe_packet_stacks,
            );
            let mut nbt_budget = NbtBudget::default();

            let count = r.read_count(self.limits.max_recipes)?;
            let mut recipes = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
            let mut seen_ids = BTreeSet::new();

            for _ in 0..count {
                let id = r.read_id()?;
                if !seen_ids.insert(id.clone()) {
                    return Err(Error::Duplicate(format!("recipe {id}")));
                }
                let serializer_server_id = r.read_varint()?;
                let serializer = self.translate_inbound(
                    REGISTRY_RECIPE_SERIALIZER,
                    serializer_server_id,
                    pub_id,
                )?;

                let body = match serializer.id.as_str() {
                    "minecraft:crafting_shaped" => {
                        let group = r.read_string(self.limits.max_recipe_string_bytes)?;
                        let category = CraftingBookCategory::from_wire(r.read_varint()?)?;
                        let width = r.read_count(self.limits.max_crafting_grid_dim)?;
                        let height = r.read_count(self.limits.max_crafting_grid_dim)?;
                        if width == 0 || height == 0 {
                            return Err(Error::Invalid("shaped recipe dimension must be positive"));
                        }
                        let total = width
                            .checked_mul(height)
                            .ok_or(Error::Limit("shaped recipe grid"))?;
                        let mut ingredients =
                            Vec::with_capacity(bounded_wire_capacity(total, r.remaining()));
                        for _ in 0..total {
                            ingredients.push(self.decode_ingredient(
                                &mut r,
                                &mut stack_budget,
                                &mut nbt_budget,
                                pub_id,
                                item_tx,
                                1,
                            )?);
                        }
                        let result = item_tx.decode_non_empty_stack(
                            &mut r,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        let show_notification = r.read_bool()?;
                        RecipeBody::CraftingShaped {
                            group,
                            category,
                            width,
                            height,
                            ingredients,
                            result,
                            show_notification,
                        }
                    }
                    "minecraft:crafting_shapeless" => {
                        let group = r.read_string(self.limits.max_recipe_string_bytes)?;
                        let category = CraftingBookCategory::from_wire(r.read_varint()?)?;
                        let ing_count = r.read_count(self.limits.max_shapeless_ingredients)?;
                        if ing_count == 0 {
                            return Err(Error::Invalid(
                                "shapeless recipe must have at least one ingredient",
                            ));
                        }
                        let mut ingredients =
                            Vec::with_capacity(bounded_wire_capacity(ing_count, r.remaining()));
                        for _ in 0..ing_count {
                            ingredients.push(self.decode_ingredient(
                                &mut r,
                                &mut stack_budget,
                                &mut nbt_budget,
                                pub_id,
                                item_tx,
                                1,
                            )?);
                        }
                        let result = item_tx.decode_non_empty_stack(
                            &mut r,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        RecipeBody::CraftingShapeless {
                            group,
                            category,
                            ingredients,
                            result,
                        }
                    }
                    s if CookingRecipeKind::from_serializer_id(s).is_some() => {
                        let kind = CookingRecipeKind::from_serializer_id(s)
                            .ok_or(Error::Invalid("cooking serializer"))?;
                        let group = r.read_string(self.limits.max_recipe_string_bytes)?;
                        let category = CookingBookCategory::from_wire(r.read_varint()?)?;
                        let ingredient = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let result = item_tx.decode_non_empty_stack(
                            &mut r,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        let experience_bits = r.read_f32_finite()?;
                        if f32::from_bits(experience_bits) < 0.0 {
                            return Err(Error::Invalid("negative cooking experience"));
                        }
                        let cooking_time = r.read_varint()?;
                        if cooking_time < 0 {
                            return Err(Error::Invalid("negative cooking time"));
                        }
                        RecipeBody::Cooking {
                            kind,
                            group,
                            category,
                            ingredient,
                            result,
                            experience_bits,
                            cooking_time,
                        }
                    }
                    "minecraft:stonecutting" => {
                        let group = r.read_string(self.limits.max_recipe_string_bytes)?;
                        let ingredient = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let result = item_tx.decode_non_empty_stack(
                            &mut r,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        RecipeBody::Stonecutting {
                            group,
                            ingredient,
                            result,
                        }
                    }
                    "minecraft:smithing_transform" => {
                        let template = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let base = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let addition = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let result = item_tx.decode_non_empty_stack(
                            &mut r,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        RecipeBody::SmithingTransform {
                            template,
                            base,
                            addition,
                            result,
                        }
                    }
                    "minecraft:smithing_trim" => {
                        let template = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let base = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        let addition = self.decode_ingredient(
                            &mut r,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        RecipeBody::SmithingTrim {
                            template,
                            base,
                            addition,
                        }
                    }
                    s if is_builtin_special_crafting_serializer(s) => {
                        let category = CraftingBookCategory::from_wire(r.read_varint()?)?;
                        RecipeBody::SpecialCrafting { category }
                    }
                    _ => {
                        let codec =
                            self.custom_codecs
                                .recipes
                                .get(&serializer.id)
                                .ok_or_else(|| {
                                    Error::UnsupportedTask(format!(
                                        "unregistered recipe serializer {}",
                                        serializer.id
                                    ))
                                })?;
                        let mut ctx = RecipesTagsCustomContext {
                            translator: self,
                            item_translator: item_tx,
                            publication_id: pub_id,
                            stack_budget: &mut stack_budget,
                            nbt_budget: &mut nbt_budget,
                            ingredient_depth: 0,
                        };
                        let val = codec.decode_inbound(&mut r, &mut ctx)?;
                        if val.as_bytes().len() > self.limits.max_custom_recipe_bytes {
                            return Err(Error::Limit("custom recipe payload"));
                        }
                        RecipeBody::Custom(val)
                    }
                };

                recipes.push(RecipeHolder {
                    id,
                    serializer,
                    body,
                });
            }

            r.finish()?;
            let decoded_digest = recipe_set_sha256(&recipes);
            Ok((pub_id, recipes, decoded_digest))
        })
        .and_then(|(pub_id, recipes, decoded_digest)| {
            // Apply state only after `with_packet_publication` has passed its
            // final active-publication verification; no fallible checks follow
            // the state write.
            let mut state = self
                .recipe_index_state
                .lock()
                .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
            let update_seq = NEXT_RECIPE_UPDATE_SEQ.fetch_add(1, Ordering::Relaxed);
            state.active_generation = None;
            state.active_local_digest = None;
            state.latest_update = Some(LatestRecipeUpdate::Inbound {
                seq: update_seq,
                publication_id: pub_id,
                decoded_digest,
            });
            Ok(UpdateRecipesPacket {
                recipes,
                decoded_origin: Some(DecodedRecipeOrigin {
                    translator_id: self.translator_id,
                    publication_id: pub_id,
                    update_seq,
                    decoded_digest,
                }),
            })
        })
    }

    /// Encode a local [`UpdateRecipesPacket`] into outbound wire bytes.
    ///
    /// # Peer cutover & delivery ordering policy
    /// Local recipe-set tracking advances once wire encoding succeeds, prior to
    /// network transmission. Calls using a retired [`RecipeIndex`] are refused
    /// with `Error::State` and calls using the new index for a recipe ID absent
    /// from it are refused with `Error::Missing`; however, because wire
    /// requests carry no generation tag, a delayed
    /// peer request for a recipe ID reused by the new set can match the
    /// successor definition unless the embedding fences or drains peer traffic
    /// around the update. If outbound delivery fails or is interrupted, the
    /// caller must halt dependent recipe traffic and re-establish a known
    /// common recipe set (or restart the session).
    pub fn encode_outbound_update_recipes(&self, pkt: &UpdateRecipesPacket) -> Result<Vec<u8>> {
        if let Some(origin) = &pkt.decoded_origin {
            let active_pub = self.verify_active_publication()?;
            if origin.translator_id != self.translator_id || origin.publication_id != active_pub {
                return Err(Error::State(
                    "decoded UpdateRecipesPacket does not belong to this active translator publication",
                ));
            }
            {
                let state = self
                    .recipe_index_state
                    .lock()
                    .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
                let matches_latest_inbound = matches!(
                    &state.latest_update,
                    Some(LatestRecipeUpdate::Inbound {
                        seq,
                        publication_id,
                        decoded_digest,
                    }) if *seq == origin.update_seq
                        && *publication_id == active_pub
                        && *decoded_digest == origin.decoded_digest
                );
                if !matches_latest_inbound {
                    return Err(Error::State(
                        "decoded UpdateRecipesPacket has been superseded by a newer recipe update",
                    ));
                }
            }
            if recipe_set_sha256(&pkt.recipes) != origin.decoded_digest {
                return Err(Error::State(
                    "decoded UpdateRecipesPacket was modified after decode; construct a new UpdateRecipesPacket to author an outbound recipe set",
                ));
            }
        }
        let (pub_id, wire) = self.encode_outbound_update_recipes_inner(pkt)?;
        let local_digest = if pkt.decoded_origin.is_none() {
            Some(recipe_set_sha256(&pkt.recipes))
        } else {
            None
        };
        let mut state = self
            .recipe_index_state
            .lock()
            .map_err(|_| Error::State("recipe generation mutex poisoned"))?;
        if let Some(origin) = &pkt.decoded_origin {
            if origin.translator_id != self.translator_id || origin.publication_id != pub_id {
                return Err(Error::State(
                    "decoded UpdateRecipesPacket does not belong to this active translator publication",
                ));
            }
            let matches_latest_inbound = matches!(
                &state.latest_update,
                Some(LatestRecipeUpdate::Inbound {
                    seq,
                    publication_id,
                    decoded_digest,
                }) if *seq == origin.update_seq
                    && *publication_id == pub_id
                    && *decoded_digest == origin.decoded_digest
            );
            if !matches_latest_inbound {
                return Err(Error::State(
                    "decoded UpdateRecipesPacket has been superseded by a newer recipe update",
                ));
            }
            return Ok(wire);
        }
        let local_digest = local_digest.unwrap_or_else(|| recipe_set_sha256(&pkt.recipes));
        let matches_active_local =
            state
                .active_local_digest
                .is_some_and(|(active_pub, active_digest)| {
                    active_pub == pub_id && active_digest == local_digest
                });
        if !matches_active_local {
            state.active_generation = None;
            state.active_local_digest = None;
        }
        state.latest_update = Some(LatestRecipeUpdate::Outbound {
            publication_id: pub_id,
            recipes_digest: local_digest,
        });
        Ok(wire)
    }

    fn encode_outbound_update_recipes_inner(
        &self,
        pkt: &UpdateRecipesPacket,
    ) -> Result<(u64, Vec<u8>)> {
        self.with_packet_publication(|pub_id, item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let mut stack_budget = StackBudget::with_max_stacks(
                item_tx.limits().max_nesting_depth,
                self.limits.max_recipe_packet_stacks,
            );
            let mut nbt_budget = NbtBudget::default();

            w.write_count(pkt.recipes.len(), self.limits.max_recipes)?;
            let mut seen_ids = BTreeSet::new();

            for holder in &pkt.recipes {
                if !seen_ids.insert(&holder.id) {
                    return Err(Error::Duplicate(format!("recipe {}", holder.id)));
                }
                let serializer_server_id = self.translate_outbound(
                    REGISTRY_RECIPE_SERIALIZER,
                    &holder.serializer,
                    pub_id,
                )?;
                self.validate_recipe_holder_body(holder, pub_id)?;
                w.write_id(&holder.id)?;
                w.write_varint(serializer_server_id)?;

                match &holder.body {
                    RecipeBody::CraftingShaped {
                        group,
                        category,
                        width,
                        height,
                        ingredients,
                        result,
                        show_notification,
                    } => {
                        w.write_string(group, self.limits.max_recipe_string_bytes)?;
                        w.write_varint(category.to_wire())?;
                        w.write_count(*width, self.limits.max_crafting_grid_dim)?;
                        w.write_count(*height, self.limits.max_crafting_grid_dim)?;
                        for ing in ingredients {
                            self.encode_ingredient(
                                ing,
                                &mut w,
                                &mut stack_budget,
                                &mut nbt_budget,
                                pub_id,
                                item_tx,
                                1,
                            )?;
                        }
                        item_tx.encode_non_empty_stack(
                            result,
                            &mut w,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        w.write_bool(*show_notification)?;
                    }
                    RecipeBody::CraftingShapeless {
                        group,
                        category,
                        ingredients,
                        result,
                    } => {
                        w.write_string(group, self.limits.max_recipe_string_bytes)?;
                        w.write_varint(category.to_wire())?;
                        w.write_count(ingredients.len(), self.limits.max_shapeless_ingredients)?;
                        for ing in ingredients {
                            self.encode_ingredient(
                                ing,
                                &mut w,
                                &mut stack_budget,
                                &mut nbt_budget,
                                pub_id,
                                item_tx,
                                1,
                            )?;
                        }
                        item_tx.encode_non_empty_stack(
                            result,
                            &mut w,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                    }
                    RecipeBody::Cooking {
                        kind: _,
                        group,
                        category,
                        ingredient,
                        result,
                        experience_bits,
                        cooking_time,
                    } => {
                        w.write_string(group, self.limits.max_recipe_string_bytes)?;
                        w.write_varint(category.to_wire())?;
                        self.encode_ingredient(
                            ingredient,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        item_tx.encode_non_empty_stack(
                            result,
                            &mut w,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                        w.write_f32_finite(*experience_bits)?;
                        w.write_varint(*cooking_time)?;
                    }
                    RecipeBody::Stonecutting {
                        group,
                        ingredient,
                        result,
                    } => {
                        w.write_string(group, self.limits.max_recipe_string_bytes)?;
                        self.encode_ingredient(
                            ingredient,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        item_tx.encode_non_empty_stack(
                            result,
                            &mut w,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                    }
                    RecipeBody::SmithingTransform {
                        template,
                        base,
                        addition,
                        result,
                    } => {
                        self.encode_ingredient(
                            template,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        self.encode_ingredient(
                            base,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        self.encode_ingredient(
                            addition,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        item_tx.encode_non_empty_stack(
                            result,
                            &mut w,
                            1,
                            &mut stack_budget,
                            &mut nbt_budget,
                        )?;
                    }
                    RecipeBody::SmithingTrim {
                        template,
                        base,
                        addition,
                    } => {
                        self.encode_ingredient(
                            template,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        self.encode_ingredient(
                            base,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                        self.encode_ingredient(
                            addition,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            pub_id,
                            item_tx,
                            1,
                        )?;
                    }
                    RecipeBody::SpecialCrafting { category } => {
                        w.write_varint(category.to_wire())?;
                    }
                    RecipeBody::Custom(val) => {
                        let codec = self
                            .custom_codecs
                            .recipes
                            .get(&holder.serializer.id)
                            .ok_or_else(|| {
                                Error::UnsupportedTask(format!(
                                    "unregistered recipe serializer {}",
                                    holder.serializer.id
                                ))
                            })?;
                        let mut ctx = RecipesTagsCustomContext {
                            translator: self,
                            item_translator: item_tx,
                            publication_id: pub_id,
                            stack_budget: &mut stack_budget,
                            nbt_budget: &mut nbt_budget,
                            ingredient_depth: 0,
                        };
                        codec.encode_outbound(val, &mut w, &mut ctx)?;
                    }
                }
            }
            let wire = w.finish();
            Ok((pub_id, wire))
        })
    }

    /// Decode `ClientboundPlaceGhostRecipePacket` and verify `recipe_id` exists in `index`.
    pub fn decode_inbound_place_ghost_recipe(
        &self,
        bytes: &[u8],
        index: &RecipeIndex,
    ) -> Result<PlaceGhostRecipePacket> {
        self.verify_recipe_index(index)?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let container_id = r.read_i8()?;
        let recipe_id = r.read_id()?;
        r.finish()?;
        if !index.contains(&recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {recipe_id}")));
        }
        self.verify_recipe_index(index)?;
        Ok(PlaceGhostRecipePacket {
            container_id,
            recipe_id,
        })
    }

    /// Encode `ClientboundPlaceGhostRecipePacket` after verifying `recipe_id` exists in `index`.
    pub fn encode_outbound_place_ghost_recipe(
        &self,
        pkt: &PlaceGhostRecipePacket,
        index: &RecipeIndex,
    ) -> Result<Vec<u8>> {
        self.verify_recipe_index(index)?;
        if !index.contains(&pkt.recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {}", pkt.recipe_id)));
        }
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_i8(pkt.container_id)?;
        w.write_id(&pkt.recipe_id)?;
        self.verify_recipe_index(index)?;
        Ok(w.finish())
    }

    /// Encode `ServerboundPlaceRecipePacket` after verifying `recipe_id` exists in `index`.
    pub fn encode_outbound_place_recipe(
        &self,
        pkt: &PlaceRecipePacket,
        index: &RecipeIndex,
    ) -> Result<Vec<u8>> {
        self.verify_recipe_index(index)?;
        if !index.contains(&pkt.recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {}", pkt.recipe_id)));
        }
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_i8(pkt.container_id)?;
        w.write_id(&pkt.recipe_id)?;
        w.write_bool(pkt.shift_down)?;
        self.verify_recipe_index(index)?;
        Ok(w.finish())
    }

    /// Decode `ServerboundPlaceRecipePacket` and verify `recipe_id` exists in `index`.
    pub fn decode_inbound_place_recipe(
        &self,
        bytes: &[u8],
        index: &RecipeIndex,
    ) -> Result<PlaceRecipePacket> {
        self.verify_recipe_index(index)?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let container_id = r.read_i8()?;
        let recipe_id = r.read_id()?;
        let shift_down = r.read_bool()?;
        r.finish()?;
        if !index.contains(&recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {recipe_id}")));
        }
        self.verify_recipe_index(index)?;
        Ok(PlaceRecipePacket {
            container_id,
            recipe_id,
            shift_down,
        })
    }

    /// Encode `ServerboundRecipeBookSeenRecipePacket` after verifying `recipe_id` in `index`.
    pub fn encode_outbound_recipe_book_seen(
        &self,
        pkt: &RecipeBookSeenRecipePacket,
        index: &RecipeIndex,
    ) -> Result<Vec<u8>> {
        self.verify_recipe_index(index)?;
        if !index.contains(&pkt.recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {}", pkt.recipe_id)));
        }
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_id(&pkt.recipe_id)?;
        self.verify_recipe_index(index)?;
        Ok(w.finish())
    }

    /// Decode `ServerboundRecipeBookSeenRecipePacket` and verify `recipe_id` in `index`.
    pub fn decode_inbound_recipe_book_seen(
        &self,
        bytes: &[u8],
        index: &RecipeIndex,
    ) -> Result<RecipeBookSeenRecipePacket> {
        self.verify_recipe_index(index)?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let recipe_id = r.read_id()?;
        r.finish()?;
        if !index.contains(&recipe_id) {
            return Err(Error::Missing(format!("unknown recipe {recipe_id}")));
        }
        self.verify_recipe_index(index)?;
        Ok(RecipeBookSeenRecipePacket { recipe_id })
    }

    fn read_recipe_book_settings(r: &mut ComponentWireReader<'_>) -> Result<RecipeBookSettings> {
        Ok(RecipeBookSettings {
            crafting: RecipeBookCategoryState {
                open: r.read_bool()?,
                filtering: r.read_bool()?,
            },
            furnace: RecipeBookCategoryState {
                open: r.read_bool()?,
                filtering: r.read_bool()?,
            },
            blast_furnace: RecipeBookCategoryState {
                open: r.read_bool()?,
                filtering: r.read_bool()?,
            },
            smoker: RecipeBookCategoryState {
                open: r.read_bool()?,
                filtering: r.read_bool()?,
            },
        })
    }

    fn write_recipe_book_settings(
        settings: &RecipeBookSettings,
        w: &mut ComponentWireWriter,
    ) -> Result<()> {
        for cat in [
            settings.crafting,
            settings.furnace,
            settings.blast_furnace,
            settings.smoker,
        ] {
            w.write_bool(cat.open)?;
            w.write_bool(cat.filtering)?;
        }
        Ok(())
    }

    fn read_verified_recipe_list(
        &self,
        r: &mut ComponentWireReader<'_>,
        index: &RecipeIndex,
    ) -> Result<Vec<Id>> {
        let count = r.read_count(self.limits.max_recipe_book_entries)?;
        let mut out = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
        let mut seen = BTreeSet::new();
        for _ in 0..count {
            let id = r.read_id()?;
            if !seen.insert(id.clone()) {
                return Err(Error::Duplicate(format!("recipe book entry {id}")));
            }
            if !index.contains(&id) {
                return Err(Error::Missing(format!("unknown recipe {id}")));
            }
            out.push(id);
        }
        Ok(out)
    }

    fn write_verified_recipe_list(
        &self,
        list: &[Id],
        w: &mut ComponentWireWriter,
        index: &RecipeIndex,
    ) -> Result<()> {
        w.write_count(list.len(), self.limits.max_recipe_book_entries)?;
        let mut seen = BTreeSet::new();
        for id in list {
            if !seen.insert(id.clone()) {
                return Err(Error::Duplicate(format!("recipe book entry {id}")));
            }
            if !index.contains(id) {
                return Err(Error::Missing(format!("unknown recipe {id}")));
            }
            w.write_id(id)?;
        }
        Ok(())
    }

    /// Decode `ClientboundRecipePacket` (`minecraft:recipe`) verified against `index`.
    pub fn decode_inbound_recipe_book_update(
        &self,
        bytes: &[u8],
        index: &RecipeIndex,
    ) -> Result<RecipeBookUpdatePacket> {
        self.verify_recipe_index(index)?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let state = r.read_varint()?;
        let settings = Self::read_recipe_book_settings(&mut r)?;
        let recipes = self.read_verified_recipe_list(&mut r, index)?;
        let pkt = match state {
            0 => {
                let to_highlight = self.read_verified_recipe_list(&mut r, index)?;
                RecipeBookUpdatePacket::Init {
                    settings,
                    recipes,
                    to_highlight,
                }
            }
            1 => RecipeBookUpdatePacket::Add { settings, recipes },
            2 => RecipeBookUpdatePacket::Remove { settings, recipes },
            _ => return Err(Error::Invalid("recipe book action state")),
        };
        r.finish()?;
        self.verify_recipe_index(index)?;
        Ok(pkt)
    }

    /// Encode `ClientboundRecipePacket` (`minecraft:recipe`) verified against `index`.
    pub fn encode_outbound_recipe_book_update(
        &self,
        pkt: &RecipeBookUpdatePacket,
        index: &RecipeIndex,
    ) -> Result<Vec<u8>> {
        self.verify_recipe_index(index)?;
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        match pkt {
            RecipeBookUpdatePacket::Init {
                settings,
                recipes,
                to_highlight,
            } => {
                w.write_varint(0)?;
                Self::write_recipe_book_settings(settings, &mut w)?;
                self.write_verified_recipe_list(recipes, &mut w, index)?;
                self.write_verified_recipe_list(to_highlight, &mut w, index)?;
            }
            RecipeBookUpdatePacket::Add { settings, recipes } => {
                w.write_varint(1)?;
                Self::write_recipe_book_settings(settings, &mut w)?;
                self.write_verified_recipe_list(recipes, &mut w, index)?;
            }
            RecipeBookUpdatePacket::Remove { settings, recipes } => {
                w.write_varint(2)?;
                Self::write_recipe_book_settings(settings, &mut w)?;
                self.write_verified_recipe_list(recipes, &mut w, index)?;
            }
        }
        self.verify_recipe_index(index)?;
        Ok(w.finish())
    }

    // ------------------------------------------------------------------------
    // Menus / Screens & Merchant Offers
    // ------------------------------------------------------------------------

    /// Decode `ClientboundOpenScreenPacket` (`minecraft:open_screen`).
    pub fn decode_inbound_open_screen(&self, bytes: &[u8]) -> Result<OpenScreenPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let mut nbt_budget = NbtBudget::default();
            let container_id = r.read_varint()?;
            let menu_server_id = r.read_varint()?;
            let menu_type = self.translate_inbound(REGISTRY_MENU, menu_server_id, pub_id)?;
            let title = decode_nbt_value(&mut r, &mut nbt_budget)?;
            title.validate_text_component_envelope()?;
            r.finish()?;
            Ok(OpenScreenPacket {
                container_id,
                menu_type,
                title,
            })
        })
    }

    /// Encode `ClientboundOpenScreenPacket` (`minecraft:open_screen`).
    pub fn encode_outbound_open_screen(&self, pkt: &OpenScreenPacket) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            pkt.title.validate_text_component_envelope()?;
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let mut nbt_budget = NbtBudget::default();
            let menu_server_id = self.translate_outbound(REGISTRY_MENU, &pkt.menu_type, pub_id)?;
            w.write_varint(pkt.container_id)?;
            w.write_varint(menu_server_id)?;
            encode_nbt_value(&pkt.title, &mut w, &mut nbt_budget)?;
            Ok(w.finish())
        })
    }

    /// Decode NeoForge 21.1.248 extended open-screen payload (`neoforge:advanced_open_screen`).
    pub fn decode_inbound_extended_open_screen(
        &self,
        bytes: &[u8],
    ) -> Result<ExtendedOpenScreenPacket> {
        self.with_packet_publication(|pub_id, item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();
            let container_id = r.read_varint()?;
            let menu_server_id = r.read_varint()?;
            let menu_type = self.translate_inbound(REGISTRY_MENU, menu_server_id, pub_id)?;
            let title = decode_nbt_value(&mut r, &mut nbt_budget)?;
            title.validate_text_component_envelope()?;
            let adapter = self.custom_codecs.menus.get(&menu_type.id).ok_or_else(|| {
                Error::UnsupportedTask(format!("unregistered extended menu type {}", menu_type.id))
            })?;
            let extra_len = r.read_count(self.limits.max_extended_menu_data_bytes)?;
            let extra_bytes = r.read_bytes(extra_len)?;
            let mut sub_r = ComponentWireReader::with_max_bytes(
                &extra_bytes,
                self.limits.max_extended_menu_data_bytes,
            )?;
            let mut ctx = RecipesTagsCustomContext {
                translator: self,
                item_translator: item_tx,
                publication_id: pub_id,
                stack_budget: &mut stack_budget,
                nbt_budget: &mut nbt_budget,
                ingredient_depth: 0,
            };
            let extra_data = adapter.decode_inbound(&mut sub_r, &mut ctx)?;
            sub_r.finish()?;
            if extra_data.as_bytes().len() > self.limits.max_extended_menu_data_bytes {
                return Err(Error::Limit("extended menu data"));
            }
            r.finish()?;
            Ok(ExtendedOpenScreenPacket {
                container_id,
                menu_type,
                title,
                extra_data,
            })
        })
    }

    /// Encode NeoForge 21.1.248 extended open-screen payload (`neoforge:advanced_open_screen`).
    pub fn encode_outbound_extended_open_screen(
        &self,
        pkt: &ExtendedOpenScreenPacket,
    ) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, item_tx| {
            pkt.title.validate_text_component_envelope()?;
            if pkt.extra_data.as_bytes().len() > self.limits.max_extended_menu_data_bytes {
                return Err(Error::Limit("extended menu data"));
            }
            let adapter = self
                .custom_codecs
                .menus
                .get(&pkt.menu_type.id)
                .ok_or_else(|| {
                    Error::UnsupportedTask(format!(
                        "unregistered extended menu type {}",
                        pkt.menu_type.id
                    ))
                })?;
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();
            let menu_server_id = self.translate_outbound(REGISTRY_MENU, &pkt.menu_type, pub_id)?;
            w.write_varint(pkt.container_id)?;
            w.write_varint(menu_server_id)?;
            encode_nbt_value(&pkt.title, &mut w, &mut nbt_budget)?;
            let mut sub_w = ComponentWireWriter::new(self.limits.max_extended_menu_data_bytes);
            let mut ctx = RecipesTagsCustomContext {
                translator: self,
                item_translator: item_tx,
                publication_id: pub_id,
                stack_budget: &mut stack_budget,
                nbt_budget: &mut nbt_budget,
                ingredient_depth: 0,
            };
            adapter.encode_outbound(&pkt.extra_data, &mut sub_w, &mut ctx)?;
            let extra_bytes = sub_w.finish();
            w.write_count(extra_bytes.len(), self.limits.max_extended_menu_data_bytes)?;
            w.write_slice(&extra_bytes)?;
            Ok(w.finish())
        })
    }

    /// Encode `ServerboundContainerButtonClickPacket`.
    pub fn encode_outbound_container_button_click(
        &self,
        pkt: &ContainerButtonClickPacket,
    ) -> Result<Vec<u8>> {
        self.verify_active_publication()?;
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_varint(pkt.container_id)?;
        w.write_varint(pkt.button_id)?;
        Ok(w.finish())
    }

    /// Decode `ServerboundContainerButtonClickPacket`.
    pub fn decode_inbound_container_button_click(
        &self,
        bytes: &[u8],
    ) -> Result<ContainerButtonClickPacket> {
        self.verify_active_publication()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let container_id = r.read_varint()?;
        let button_id = r.read_varint()?;
        r.finish()?;
        Ok(ContainerButtonClickPacket {
            container_id,
            button_id,
        })
    }

    /// Decode `ClientboundContainerSetDataPacket`.
    pub fn decode_inbound_container_set_data(
        &self,
        bytes: &[u8],
    ) -> Result<ContainerSetDataPacket> {
        self.verify_active_publication()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let container_id = r.read_u8()?;
        let property = r.read_i16()?;
        let value = r.read_i16()?;
        r.finish()?;
        Ok(ContainerSetDataPacket {
            container_id,
            property,
            value,
        })
    }

    /// Encode `ClientboundContainerSetDataPacket`.
    pub fn encode_outbound_container_set_data(
        &self,
        pkt: &ContainerSetDataPacket,
    ) -> Result<Vec<u8>> {
        self.verify_active_publication()?;
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_u8(pkt.container_id)?;
        w.write_i16(pkt.property)?;
        w.write_i16(pkt.value)?;
        Ok(w.finish())
    }

    /// Encode `ServerboundContainerClosePacket` (`minecraft:container_close`, outbound).
    pub fn encode_outbound_container_close(&self, pkt: &ContainerClosePacket) -> Result<Vec<u8>> {
        self.verify_active_publication()?;
        let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
        w.write_u8(pkt.container_id)?;
        Ok(w.finish())
    }

    /// Decode `ClientboundContainerClosePacket` (`minecraft:container_close`, inbound;
    /// shares the identical `u8` wire layout with `ServerboundContainerClosePacket` in protocol 767).
    pub fn decode_inbound_container_close(&self, bytes: &[u8]) -> Result<ContainerClosePacket> {
        self.verify_active_publication()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
        let container_id = r.read_u8()?;
        r.finish()?;
        Ok(ContainerClosePacket { container_id })
    }

    fn decode_item_cost(
        &self,
        r: &mut ComponentWireReader<'_>,
        stack_budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
        item_tx: &ItemSemanticTranslator<'a>,
    ) -> Result<ItemCost> {
        let item_server_id = r.read_varint()?;
        let item = item_tx.translate_inbound(REGISTRY_ITEM, item_server_id)?;
        if item.id.as_str() == "minecraft:air" {
            return Err(Error::Invalid("merchant ItemCost cannot be minecraft:air"));
        }
        let count = r.read_varint()?;
        if count <= 0 {
            return Err(Error::Invalid("merchant ItemCost count must be positive"));
        }
        if count > item_tx.limits().max_stack_count {
            return Err(Error::Limit("merchant ItemCost count"));
        }
        let comp_count = r.read_count(self.limits.max_merchant_predicate_components)?;
        let mut components = Vec::with_capacity(bounded_wire_capacity(comp_count, r.remaining()));
        let mut seen = BTreeSet::new();
        for _ in 0..comp_count {
            let comp_server_id = r.read_varint()?;
            let component_type =
                item_tx.translate_inbound(REGISTRY_DATA_COMPONENT_TYPE, comp_server_id)?;
            if !seen.insert(component_type.id.clone()) {
                return Err(Error::Duplicate(format!(
                    "merchant predicate component {}",
                    component_type.id
                )));
            }
            item_tx.ensure_wire_component_allowed(&component_type.id)?;
            let value = item_tx.decode_component_value(
                &component_type.id,
                r,
                2,
                stack_budget,
                nbt_budget,
            )?;
            components.push(DataComponentEntry {
                component_type,
                value,
            });
        }
        Ok(ItemCost {
            item,
            count,
            components,
        })
    }

    fn encode_item_cost(
        &self,
        cost: &ItemCost,
        w: &mut ComponentWireWriter,
        stack_budget: &mut StackBudget,
        nbt_budget: &mut NbtBudget,
        item_tx: &ItemSemanticTranslator<'a>,
    ) -> Result<()> {
        if cost.item.id.as_str() == "minecraft:air" {
            return Err(Error::Invalid("merchant ItemCost cannot be minecraft:air"));
        }
        if cost.count <= 0 {
            return Err(Error::Invalid("merchant ItemCost count must be positive"));
        }
        if cost.count > item_tx.limits().max_stack_count {
            return Err(Error::Limit("merchant ItemCost count"));
        }
        let item_server_id = item_tx.translate_outbound(REGISTRY_ITEM, &cost.item)?;
        w.write_varint(item_server_id)?;
        w.write_varint(cost.count)?;
        w.write_count(
            cost.components.len(),
            self.limits.max_merchant_predicate_components,
        )?;
        let mut seen = BTreeSet::new();
        for entry in &cost.components {
            if !seen.insert(entry.component_type.id.clone()) {
                return Err(Error::Duplicate(format!(
                    "merchant predicate component {}",
                    entry.component_type.id
                )));
            }
            item_tx.ensure_wire_component_allowed(&entry.component_type.id)?;
            if entry.value.expected_component_id() != entry.component_type.id.as_str() {
                return Err(Error::Invalid(
                    "merchant predicate component value does not match component_type",
                ));
            }
            let comp_server_id =
                item_tx.translate_outbound(REGISTRY_DATA_COMPONENT_TYPE, &entry.component_type)?;
            w.write_varint(comp_server_id)?;
            item_tx.encode_component_value(
                &entry.component_type.id,
                &entry.value,
                w,
                2,
                stack_budget,
                nbt_budget,
            )?;
        }
        Ok(())
    }

    /// Decode `ClientboundMerchantOffersPacket` (`minecraft:merchant_offers`).
    pub fn decode_inbound_merchant_offers(&self, bytes: &[u8]) -> Result<MerchantOffersPacket> {
        self.with_packet_publication(|_pub_id, item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();

            let container_id = r.read_varint()?;
            let offer_count = r.read_count(self.limits.max_merchant_offers)?;
            let mut offers = Vec::with_capacity(bounded_wire_capacity(offer_count, r.remaining()));
            for _ in 0..offer_count {
                let base_cost_a =
                    self.decode_item_cost(&mut r, &mut stack_budget, &mut nbt_budget, item_tx)?;
                let result = item_tx.decode_non_empty_stack(
                    &mut r,
                    1,
                    &mut stack_budget,
                    &mut nbt_budget,
                )?;
                let cost_b = if r.read_bool()? {
                    Some(self.decode_item_cost(
                        &mut r,
                        &mut stack_budget,
                        &mut nbt_budget,
                        item_tx,
                    )?)
                } else {
                    None
                };
                let out_of_stock = r.read_bool()?;
                let uses = r.read_i32()?;
                let max_uses = r.read_i32()?;
                let xp = r.read_i32()?;
                let special_price_diff = r.read_i32()?;
                let price_multiplier_bits = r.read_f32_finite()?;
                let demand = r.read_i32()?;
                offers.push(MerchantOffer {
                    base_cost_a,
                    result,
                    cost_b,
                    out_of_stock,
                    uses,
                    max_uses,
                    xp,
                    special_price_diff,
                    price_multiplier_bits,
                    demand,
                });
            }
            let villager_level = r.read_varint()?;
            let villager_xp = r.read_varint()?;
            let show_progress = r.read_bool()?;
            let can_restock = r.read_bool()?;
            r.finish()?;
            Ok(MerchantOffersPacket {
                container_id,
                offers,
                villager_level,
                villager_xp,
                show_progress,
                can_restock,
            })
        })
    }

    /// Encode `ClientboundMerchantOffersPacket` (`minecraft:merchant_offers`).
    pub fn encode_outbound_merchant_offers(&self, pkt: &MerchantOffersPacket) -> Result<Vec<u8>> {
        self.with_packet_publication(|_pub_id, item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();

            w.write_varint(pkt.container_id)?;
            w.write_count(pkt.offers.len(), self.limits.max_merchant_offers)?;
            for offer in &pkt.offers {
                self.encode_item_cost(
                    &offer.base_cost_a,
                    &mut w,
                    &mut stack_budget,
                    &mut nbt_budget,
                    item_tx,
                )?;
                item_tx.encode_non_empty_stack(
                    &offer.result,
                    &mut w,
                    1,
                    &mut stack_budget,
                    &mut nbt_budget,
                )?;
                match &offer.cost_b {
                    Some(cost_b) => {
                        w.write_bool(true)?;
                        self.encode_item_cost(
                            cost_b,
                            &mut w,
                            &mut stack_budget,
                            &mut nbt_budget,
                            item_tx,
                        )?;
                    }
                    None => w.write_bool(false)?,
                }
                w.write_bool(offer.out_of_stock)?;
                w.write_i32(offer.uses)?;
                w.write_i32(offer.max_uses)?;
                w.write_i32(offer.xp)?;
                w.write_i32(offer.special_price_diff)?;
                w.write_f32_finite(offer.price_multiplier_bits)?;
                w.write_i32(offer.demand)?;
            }
            w.write_varint(pkt.villager_level)?;
            w.write_varint(pkt.villager_xp)?;
            w.write_bool(pkt.show_progress)?;
            w.write_bool(pkt.can_restock)?;
            Ok(w.finish())
        })
    }

    // ------------------------------------------------------------------------
    // Remaining Content-Bearing Packets
    // ------------------------------------------------------------------------

    /// Decode `ClientboundSoundPacket` (`minecraft:sound`).
    pub fn decode_inbound_sound(&self, bytes: &[u8]) -> Result<SoundPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let sound_raw = r.read_varint()?;
            let sound = if sound_raw == 0 {
                let location = r.read_id()?;
                let fixed_range_bits = if r.read_bool()? {
                    Some(r.read_f32_finite()?)
                } else {
                    None
                };
                HolderOrInline::Inline(InlineSoundEvent {
                    location,
                    fixed_range_bits,
                })
            } else if sound_raw > 0 {
                let local = self.translate_inbound(REGISTRY_SOUND_EVENT, sound_raw - 1, pub_id)?;
                HolderOrInline::Reference(local)
            } else {
                return Err(Error::Invalid("negative sound event holder id"));
            };
            let source = SoundSource::from_wire(r.read_varint()?)?;
            let x = r.read_i32()?;
            let y = r.read_i32()?;
            let z = r.read_i32()?;
            let volume_bits = r.read_f32_finite()?;
            let pitch_bits = r.read_f32_finite()?;
            if f32::from_bits(volume_bits) < 0.0 || f32::from_bits(pitch_bits) < 0.0 {
                return Err(Error::Invalid("sound volume and pitch must be >= 0"));
            }
            let seed = r.read_i64()?;
            r.finish()?;
            Ok(SoundPacket {
                sound,
                source,
                x,
                y,
                z,
                volume_bits,
                pitch_bits,
                seed,
            })
        })
    }

    /// Encode `ClientboundSoundPacket` (`minecraft:sound`).
    pub fn encode_outbound_sound(&self, pkt: &SoundPacket) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let vol = f32::from_bits(pkt.volume_bits);
            let pitch = f32::from_bits(pkt.pitch_bits);
            if !vol.is_finite() || vol < 0.0 || !pitch.is_finite() || pitch < 0.0 {
                return Err(Error::Invalid("sound volume and pitch must be finite >= 0"));
            }
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            match &pkt.sound {
                HolderOrInline::Inline(inline) => {
                    w.write_varint(0)?;
                    w.write_id(&inline.location)?;
                    match inline.fixed_range_bits {
                        Some(bits) => {
                            w.write_bool(true)?;
                            w.write_f32_finite(bits)?;
                        }
                        None => w.write_bool(false)?,
                    }
                }
                HolderOrInline::Reference(local) => {
                    let server_id = self.translate_outbound(REGISTRY_SOUND_EVENT, local, pub_id)?;
                    let wire_id = server_id
                        .checked_add(1)
                        .ok_or(Error::Limit("sound event holder id"))?;
                    w.write_varint(wire_id)?;
                }
            }
            w.write_varint(pkt.source.to_wire())?;
            w.write_i32(pkt.x)?;
            w.write_i32(pkt.y)?;
            w.write_i32(pkt.z)?;
            w.write_f32_finite(pkt.volume_bits)?;
            w.write_f32_finite(pkt.pitch_bits)?;
            w.write_i64(pkt.seed)?;
            Ok(w.finish())
        })
    }

    /// Decode `ClientboundUpdateMobEffectPacket` (`minecraft:update_mob_effect`).
    pub fn decode_inbound_update_mob_effect(&self, bytes: &[u8]) -> Result<UpdateMobEffectPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let entity_id = r.read_varint()?;
            let effect_server_id = r.read_varint()?;
            let effect = self.translate_inbound(REGISTRY_MOB_EFFECT, effect_server_id, pub_id)?;
            let amplifier = r.read_varint()?;
            let duration = r.read_varint()?;
            let flags = r.read_u8()?;
            r.finish()?;
            Ok(UpdateMobEffectPacket {
                entity_id,
                effect,
                amplifier,
                duration,
                flags,
            })
        })
    }

    /// Encode `ClientboundUpdateMobEffectPacket` (`minecraft:update_mob_effect`).
    pub fn encode_outbound_update_mob_effect(
        &self,
        pkt: &UpdateMobEffectPacket,
    ) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let effect_server_id =
                self.translate_outbound(REGISTRY_MOB_EFFECT, &pkt.effect, pub_id)?;
            w.write_varint(pkt.entity_id)?;
            w.write_varint(effect_server_id)?;
            w.write_varint(pkt.amplifier)?;
            w.write_varint(pkt.duration)?;
            w.write_u8(pkt.flags)?;
            Ok(w.finish())
        })
    }

    /// Decode `ClientboundRemoveMobEffectPacket` (`minecraft:remove_mob_effect`).
    pub fn decode_inbound_remove_mob_effect(&self, bytes: &[u8]) -> Result<RemoveMobEffectPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let entity_id = r.read_varint()?;
            let effect_server_id = r.read_varint()?;
            let effect = self.translate_inbound(REGISTRY_MOB_EFFECT, effect_server_id, pub_id)?;
            r.finish()?;
            Ok(RemoveMobEffectPacket { entity_id, effect })
        })
    }

    /// Encode `ClientboundRemoveMobEffectPacket` (`minecraft:remove_mob_effect`).
    pub fn encode_outbound_remove_mob_effect(
        &self,
        pkt: &RemoveMobEffectPacket,
    ) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let effect_server_id =
                self.translate_outbound(REGISTRY_MOB_EFFECT, &pkt.effect, pub_id)?;
            w.write_varint(pkt.entity_id)?;
            w.write_varint(effect_server_id)?;
            Ok(w.finish())
        })
    }

    /// Decode `ClientboundUpdateAttributesPacket` (`minecraft:update_attributes`).
    pub fn decode_inbound_update_attributes(&self, bytes: &[u8]) -> Result<UpdateAttributesPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let entity_id = r.read_varint()?;
            let attr_count = r.read_count(self.limits.max_update_attributes)?;
            let mut attributes =
                Vec::with_capacity(bounded_wire_capacity(attr_count, r.remaining()));
            let mut seen_attrs = BTreeSet::new();

            for _ in 0..attr_count {
                let attr_server_id = r.read_varint()?;
                let attribute =
                    self.translate_inbound(REGISTRY_ATTRIBUTE, attr_server_id, pub_id)?;
                if !seen_attrs.insert(attribute.id.clone()) {
                    return Err(Error::Duplicate(format!("attribute {}", attribute.id)));
                }
                let base_bits = r.read_f64_finite()?;
                let mod_count = r.read_count(self.limits.max_attribute_modifiers)?;
                let mut modifiers =
                    Vec::with_capacity(bounded_wire_capacity(mod_count, r.remaining()));
                let mut seen_mods = BTreeSet::new();
                for _ in 0..mod_count {
                    let id = r.read_id()?;
                    if !seen_mods.insert(id.clone()) {
                        return Err(Error::Duplicate(format!("attribute modifier {id}")));
                    }
                    let amount_bits = r.read_f64_finite()?;
                    let operation = match r.read_varint()? {
                        0 => AttributeOperation::AddValue,
                        1 => AttributeOperation::AddMultipliedBase,
                        2 => AttributeOperation::AddMultipliedTotal,
                        _ => return Err(Error::Invalid("attribute modifier operation")),
                    };
                    modifiers.push(AttributeModifierSnapshot {
                        id,
                        amount_bits,
                        operation,
                    });
                }
                attributes.push(AttributeSnapshot {
                    attribute,
                    base_bits,
                    modifiers,
                });
            }
            r.finish()?;
            Ok(UpdateAttributesPacket {
                entity_id,
                attributes,
            })
        })
    }

    /// Encode `ClientboundUpdateAttributesPacket` (`minecraft:update_attributes`).
    pub fn encode_outbound_update_attributes(
        &self,
        pkt: &UpdateAttributesPacket,
    ) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            w.write_varint(pkt.entity_id)?;
            w.write_count(pkt.attributes.len(), self.limits.max_update_attributes)?;
            let mut seen_attrs = BTreeSet::new();

            for snap in &pkt.attributes {
                if !seen_attrs.insert(snap.attribute.id.clone()) {
                    return Err(Error::Duplicate(format!("attribute {}", snap.attribute.id)));
                }
                let attr_server_id =
                    self.translate_outbound(REGISTRY_ATTRIBUTE, &snap.attribute, pub_id)?;
                w.write_varint(attr_server_id)?;
                w.write_f64_finite(snap.base_bits)?;
                w.write_count(snap.modifiers.len(), self.limits.max_attribute_modifiers)?;
                let mut seen_mods = BTreeSet::new();
                for modifier in &snap.modifiers {
                    if !seen_mods.insert(modifier.id.clone()) {
                        return Err(Error::Duplicate(format!(
                            "attribute modifier {}",
                            modifier.id
                        )));
                    }
                    w.write_id(&modifier.id)?;
                    w.write_f64_finite(modifier.amount_bits)?;
                    let op_id = match modifier.operation {
                        AttributeOperation::AddValue => 0i32,
                        AttributeOperation::AddMultipliedBase => 1i32,
                        AttributeOperation::AddMultipliedTotal => 2i32,
                    };
                    w.write_varint(op_id)?;
                }
            }
            Ok(w.finish())
        })
    }

    /// Decode `ClientboundLevelParticlesPacket` (`minecraft:level_particles`).
    pub fn decode_inbound_level_particles(&self, bytes: &[u8]) -> Result<LevelParticlesPacket> {
        self.with_packet_publication(|pub_id, item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();

            let override_limiter = r.read_bool()?;
            let x_bits = r.read_f64_finite()?;
            let y_bits = r.read_f64_finite()?;
            let z_bits = r.read_f64_finite()?;
            let x_dist_bits = r.read_f32_finite()?;
            let y_dist_bits = r.read_f32_finite()?;
            let z_dist_bits = r.read_f32_finite()?;
            let max_speed_bits = r.read_f32_finite()?;
            let count = r.read_i32()?;
            if count < 0 {
                return Err(Error::Invalid("negative particle count"));
            }

            let particle_server_id = r.read_varint()?;
            let particle_type =
                self.translate_inbound(REGISTRY_PARTICLE_TYPE, particle_server_id, pub_id)?;
            let particle = match self.classify_particle(&particle_type.id) {
                ParticleDispatch::BlockState => {
                    let bs = self.block_states.ok_or_else(|| {
                        Error::Missing("block-state particle requires bound BlockStateTable".into())
                    })?;
                    let server_state_id = r.read_varint()?;
                    let translated = bs.translate_state_inbound(server_state_id)?;
                    ParticleOptions::BlockState {
                        particle_type,
                        local_block_state_id: translated.local_state_id,
                    }
                }
                ParticleDispatch::ItemStack => {
                    let item = item_tx.decode_non_empty_stack(
                        &mut r,
                        1,
                        &mut stack_budget,
                        &mut nbt_budget,
                    )?;
                    ParticleOptions::ItemStack {
                        particle_type,
                        item,
                    }
                }
                ParticleDispatch::Dust => {
                    let r_bits = r.read_f32_finite()?;
                    let g_bits = r.read_f32_finite()?;
                    let b_bits = r.read_f32_finite()?;
                    let scale_bits = r.read_f32_finite()?;
                    ParticleOptions::Dust {
                        particle_type,
                        r_bits,
                        g_bits,
                        b_bits,
                        scale_bits,
                    }
                }
                ParticleDispatch::Color => {
                    let argb = r.read_i32()?;
                    ParticleOptions::Color {
                        particle_type,
                        argb,
                    }
                }
                ParticleDispatch::Custom => {
                    let codec = self
                        .custom_codecs
                        .particles
                        .get(&particle_type.id)
                        .ok_or_else(|| {
                            Error::UnsupportedTask(format!(
                                "unregistered custom particle type {}",
                                particle_type.id
                            ))
                        })?;
                    let mut ctx = RecipesTagsCustomContext {
                        translator: self,
                        item_translator: item_tx,
                        publication_id: pub_id,
                        stack_budget: &mut stack_budget,
                        nbt_budget: &mut nbt_budget,
                        ingredient_depth: 0,
                    };
                    let payload = codec.decode_inbound(&mut r, &mut ctx)?;
                    if payload.as_bytes().len() > self.limits.max_custom_particle_bytes {
                        return Err(Error::Limit("custom particle payload"));
                    }
                    ParticleOptions::Custom {
                        particle_type,
                        payload,
                    }
                }
                ParticleDispatch::Unsupported => {
                    return Err(Error::UnsupportedTask(format!(
                        "unregistered complex/modded particle type {}",
                        particle_type.id
                    )));
                }
                ParticleDispatch::Simple => ParticleOptions::Simple { particle_type },
            };

            r.finish()?;
            Ok(LevelParticlesPacket {
                override_limiter,
                x_bits,
                y_bits,
                z_bits,
                x_dist_bits,
                y_dist_bits,
                z_dist_bits,
                max_speed_bits,
                count,
                particle,
            })
        })
    }

    /// Encode `ClientboundLevelParticlesPacket` (`minecraft:level_particles`).
    pub fn encode_outbound_level_particles(&self, pkt: &LevelParticlesPacket) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, item_tx| {
            if pkt.count < 0 {
                return Err(Error::Invalid("negative particle count"));
            }
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            let mut stack_budget = StackBudget::new(item_tx.limits());
            let mut nbt_budget = NbtBudget::default();

            w.write_bool(pkt.override_limiter)?;
            w.write_f64_finite(pkt.x_bits)?;
            w.write_f64_finite(pkt.y_bits)?;
            w.write_f64_finite(pkt.z_bits)?;
            w.write_f32_finite(pkt.x_dist_bits)?;
            w.write_f32_finite(pkt.y_dist_bits)?;
            w.write_f32_finite(pkt.z_dist_bits)?;
            w.write_f32_finite(pkt.max_speed_bits)?;
            w.write_i32(pkt.count)?;

            match &pkt.particle {
                ParticleOptions::Simple { particle_type } => {
                    if self.classify_particle(&particle_type.id) != ParticleDispatch::Simple {
                        return Err(Error::Invalid(
                            "non-simple or custom-registered particle type cannot use ParticleOptions::Simple",
                        ));
                    }
                    let server_id = self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                }
                ParticleOptions::BlockState {
                    particle_type,
                    local_block_state_id,
                } => {
                    if !BLOCK_STATE_PARTICLE_TYPES.contains(&particle_type.id.as_str()) {
                        return Err(Error::Invalid(
                            "particle type is not a block-state particle",
                        ));
                    }
                    let bs = self.block_states.ok_or_else(|| {
                        Error::Missing("block-state particle requires bound BlockStateTable".into())
                    })?;
                    let translated = bs.translate_state_outbound(*local_block_state_id)?;
                    let server_id = self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                    w.write_varint(translated.server_state_id)?;
                }
                ParticleOptions::ItemStack {
                    particle_type,
                    item,
                } => {
                    if particle_type.id.as_str() != "minecraft:item" {
                        return Err(Error::Invalid("particle type must be minecraft:item"));
                    }
                    let server_id = self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                    item_tx.encode_non_empty_stack(
                        item,
                        &mut w,
                        1,
                        &mut stack_budget,
                        &mut nbt_budget,
                    )?;
                }
                ParticleOptions::Dust {
                    particle_type,
                    r_bits,
                    g_bits,
                    b_bits,
                    scale_bits,
                } => {
                    if particle_type.id.as_str() != "minecraft:dust" {
                        return Err(Error::Invalid("particle type must be minecraft:dust"));
                    }
                    let server_id = self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                    w.write_f32_finite(*r_bits)?;
                    w.write_f32_finite(*g_bits)?;
                    w.write_f32_finite(*b_bits)?;
                    w.write_f32_finite(*scale_bits)?;
                }
                ParticleOptions::Color {
                    particle_type,
                    argb,
                } => {
                    if particle_type.id.as_str() != "minecraft:entity_effect" {
                        return Err(Error::Invalid(
                            "particle type must be minecraft:entity_effect",
                        ));
                    }
                    let server_id =
                        self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                    w.write_i32(*argb)?;
                }
                ParticleOptions::Custom {
                    particle_type,
                    payload,
                } => {
                    if payload.as_bytes().len() > self.limits.max_custom_particle_bytes {
                        return Err(Error::Limit("custom particle payload"));
                    }
                    let codec = self
                        .custom_codecs
                        .particles
                        .get(&particle_type.id)
                        .ok_or_else(|| {
                            Error::UnsupportedTask(format!(
                                "unregistered custom particle type {}",
                                particle_type.id
                            ))
                        })?;
                    let server_id = self.translate_outbound(REGISTRY_PARTICLE_TYPE, particle_type, pub_id)?;
                    w.write_varint(server_id)?;
                    let mut ctx = RecipesTagsCustomContext {
                        translator: self,
                        item_translator: item_tx,
                        publication_id: pub_id,
                        stack_budget: &mut stack_budget,
                        nbt_budget: &mut nbt_budget,
                        ingredient_depth: 0,
                    };
                    codec.encode_outbound(payload, &mut w, &mut ctx)?;
                }
            }
            Ok(w.finish())
        })
    }

    fn stat_sub_registry(stat_type_id: &str) -> Result<&'static str> {
        match stat_type_id {
            "minecraft:mined" => Ok(REGISTRY_BLOCK),
            "minecraft:crafted"
            | "minecraft:used"
            | "minecraft:broken"
            | "minecraft:picked_up"
            | "minecraft:dropped" => Ok(REGISTRY_ITEM),
            "minecraft:killed" | "minecraft:killed_by" => Ok(REGISTRY_ENTITY_TYPE),
            "minecraft:custom" => Ok(REGISTRY_CUSTOM_STAT),
            _ => Err(Error::UnsupportedTask(format!(
                "unsupported stat_type {stat_type_id}"
            ))),
        }
    }

    /// Decode `ClientboundAwardStatsPacket` (`minecraft:award_stats`).
    pub fn decode_inbound_award_stats(&self, bytes: &[u8]) -> Result<AwardStatsPacket> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut r = ComponentWireReader::with_max_bytes(bytes, self.limits.max_packet_bytes)?;
            let count = r.read_count(self.limits.max_award_stats)?;
            let mut stats = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
            let mut seen = BTreeSet::new();

            for _ in 0..count {
                let stat_type_server_id = r.read_varint()?;
                let stat_type =
                    self.translate_inbound(REGISTRY_STAT_TYPE, stat_type_server_id, pub_id)?;
                let sub_reg = Self::stat_sub_registry(stat_type.id.as_str())?;
                let stat_val_server_id = r.read_varint()?;
                let stat_value = self.translate_inbound(sub_reg, stat_val_server_id, pub_id)?;
                if !seen.insert((stat_type.id.clone(), stat_value.id.clone())) {
                    return Err(Error::Duplicate(format!(
                        "stat {}:{}",
                        stat_type.id, stat_value.id
                    )));
                }
                let value = r.read_varint()?;
                stats.push(StatEntry {
                    stat_type,
                    stat_value,
                    value,
                });
            }
            r.finish()?;
            Ok(AwardStatsPacket { stats })
        })
    }

    /// Encode `ClientboundAwardStatsPacket` (`minecraft:award_stats`).
    pub fn encode_outbound_award_stats(&self, pkt: &AwardStatsPacket) -> Result<Vec<u8>> {
        self.with_packet_publication(|pub_id, _item_tx| {
            let mut w = ComponentWireWriter::new(self.limits.max_packet_bytes);
            w.write_count(pkt.stats.len(), self.limits.max_award_stats)?;
            let mut seen = BTreeSet::new();

            for entry in &pkt.stats {
                if !seen.insert((entry.stat_type.id.clone(), entry.stat_value.id.clone())) {
                    return Err(Error::Duplicate(format!(
                        "stat {}:{}",
                        entry.stat_type.id, entry.stat_value.id
                    )));
                }
                let sub_reg = Self::stat_sub_registry(entry.stat_type.id.as_str())?;
                let stat_type_server_id =
                    self.translate_outbound(REGISTRY_STAT_TYPE, &entry.stat_type, pub_id)?;
                let stat_val_server_id =
                    self.translate_outbound(sub_reg, &entry.stat_value, pub_id)?;
                w.write_varint(stat_type_server_id)?;
                w.write_varint(stat_val_server_id)?;
                w.write_varint(entry.value)?;
            }
            Ok(w.finish())
        })
    }
}

/// Helper to check whether `REGISTRY_SOUND_EVENT` is referenced in this module's public exports.
pub fn core_step23_registries() -> [&'static str; 11] {
    [
        REGISTRY_RECIPE_TYPE,
        REGISTRY_RECIPE_SERIALIZER,
        REGISTRY_INGREDIENT_SERIALIZER,
        REGISTRY_MENU,
        REGISTRY_FLUID,
        REGISTRY_SOUND_EVENT,
        REGISTRY_MOB_EFFECT,
        REGISTRY_ATTRIBUTE,
        REGISTRY_PARTICLE_TYPE,
        REGISTRY_STAT_TYPE,
        REGISTRY_CUSTOM_STAT,
    ]
}

#[cfg(test)]
mod tests {
    use super::Sha256Hasher;
    use std::hash::Hasher as _;

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut h = Sha256Hasher::new();
        h.update(bytes);
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    }

    #[test]
    fn sha256_hasher_matches_fips_180_4_vectors_and_block_boundaries() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 55]),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 56]),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 63]),
            "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34"
        );
        assert_eq!(
            sha256_hex(&[b'a'; 64]),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
        let bytes_128: Vec<u8> = (0u8..128u8).collect();
        assert_eq!(
            sha256_hex(&bytes_128),
            "471fb943aa23c511f6f72f8d1652d9c880cfa392ad80503120547703e56a2be5"
        );

        // Incremental writes and mid-stream `Hasher::finish(&self)` must match
        // single-shot digesting without mutating buffered state.
        let mut inc = Sha256Hasher::new();
        inc.write(&bytes_128[..13]);
        assert_eq!(inc.finish(), 0x86eb_a947_d50c_2c01u64);
        inc.write(&bytes_128[13..64]);
        assert_eq!(inc.finish(), 0xfdea_b9ac_f371_0362u64);
        inc.write(&bytes_128[64..120]);
        inc.write(&bytes_128[120..]);
        assert_eq!(inc.finish(), 0x471f_b943_aa23_c511u64);
        assert_eq!(
            inc.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            "471fb943aa23c511f6f72f8d1652d9c880cfa392ad80503120547703e56a2be5"
        );
    }

    #[test]
    fn build_local_recipe_index_skips_digest_for_rejected_recipes() {
        use super::*;
        use crate::content_transaction::{
            AliasPolicy, ContentDomain, ContentEntrySpec, ContentLifetime, ContentTransactionHost,
            ContentTransactionLimits, SupportedContentInventory, SupportedRegistrySpec,
        };
        use crate::items::{
            CustomComponentRegistry, DataComponentEntry, DataComponentPatch, DataComponentValue,
            ItemCodecLimits, ItemNbt, ItemNbtString, ItemSemanticTranslator, MAX_NBT_DEPTH,
        };
        use crate::registry::Snapshot;
        use crate::registry_sync::RegistrySyncHost;

        let reset_digest_calls = || RECIPE_SET_SHA256_CALLS.with(|c| c.set(0));
        let digest_calls = || RECIPE_SET_SHA256_CALLS.with(|c| c.get());

        let lifetime = ContentLifetime::baseline(1, "digest-guard-unit").unwrap();
        let specs = [
            (
                REGISTRY_ITEM,
                vec![("minecraft:stick", 12u32, 1003i32, 10u64)],
            ),
            (
                REGISTRY_DATA_COMPONENT_TYPE,
                vec![("minecraft:custom_name", 21u32, 2002i32, 20u64)],
            ),
            (
                REGISTRY_RECIPE_TYPE,
                vec![("minecraft:crafting", 50u32, 5001i32, 30u64)],
            ),
            (
                REGISTRY_RECIPE_SERIALIZER,
                vec![
                    ("minecraft:crafting_shaped", 100u32, 6000i32, 40u64),
                    (
                        "minecraft:crafting_special_armordye",
                        102u32,
                        6002i32,
                        41u64,
                    ),
                ],
            ),
            (
                REGISTRY_MENU,
                vec![("minecraft:crafting", 60u32, 8001i32, 50u64)],
            ),
        ];

        let mut reg_specs = Vec::new();
        let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
        let mut snapshots = BTreeMap::new();
        for (reg, entries) in specs {
            let reg_id = Id::parse(reg).unwrap();
            let domain = ContentDomain::from_registry_id(&reg_id);
            let slug = reg.replace([':', '/'], "_");
            let in_path = PacketPath::new(
                domain.clone(),
                PacketDirection::Inbound,
                &format!("horizon:unit_in_{slug}"),
            )
            .unwrap();
            let out_path = PacketPath::new(
                domain.clone(),
                PacketDirection::Outbound,
                &format!("horizon:unit_out_{slug}"),
            )
            .unwrap();
            consumers.push(Box::new(RecipesTagsEndpointHandle::new(in_path.clone())));
            consumers.push(Box::new(RecipesTagsEndpointHandle::new(out_path.clone())));
            let mut spec_entries = Vec::new();
            let mut ids = BTreeMap::new();
            for (name, local_id, server_id, fp) in entries {
                spec_entries.push(
                    ContentEntrySpec::both_ways(name, local_id, fp, "digest-guard-unit").unwrap(),
                );
                ids.insert(server_id, Id::parse(name).unwrap());
            }
            reg_specs.push(
                SupportedRegistrySpec::new(
                    domain,
                    true,
                    vec![in_path, out_path],
                    spec_entries,
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
            snapshots.insert(
                reg_id.clone(),
                Snapshot {
                    registry: reg_id,
                    ids,
                    aliases: BTreeMap::new(),
                },
            );
        }

        let inv = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            reg_specs,
        )
        .unwrap();
        let mut host = ContentTransactionHost::new(inv, consumers).unwrap();
        let staged = host.validate_content(1, &snapshots).unwrap();
        host.commit_atomically(1, staged).unwrap();

        let snap = host.active_snapshot().unwrap();
        let item_tx = ItemSemanticTranslator::from_snapshot(
            1,
            lifetime.clone(),
            ItemCodecLimits::default(),
            snap,
            CustomComponentRegistry::new(),
        )
        .unwrap();
        let rt_tx = RecipesTagsTranslator::from_snapshot(
            1,
            lifetime,
            RecipesTagsLimits {
                max_recipes: 2,
                ..Default::default()
            },
            &item_tx,
            None,
            snap,
            RecipesTagsCustomCodecs::default(),
        )
        .unwrap();

        let lref = |name: &str, local_id: u32| LocalRegistryRef {
            id: Id::parse(name).unwrap(),
            local_id,
        };
        let stick = NonEmptyItemStack {
            count: 1,
            item: lref("minecraft:stick", 12),
            patch: DataComponentPatch::default(),
        };
        let zero_count_stick = NonEmptyItemStack {
            count: 0,
            item: lref("minecraft:stick", 12),
            patch: DataComponentPatch::default(),
        };
        let mut deep_nbt_list = ItemNbt::List {
            element_type: 1,
            values: vec![ItemNbt::Byte(1)],
        };
        for _ in 0..(MAX_NBT_DEPTH + 10) {
            deep_nbt_list = ItemNbt::List {
                element_type: 9,
                values: vec![deep_nbt_list],
            };
        }
        let deep_nbt_stick = NonEmptyItemStack {
            count: 1,
            item: lref("minecraft:stick", 12),
            patch: DataComponentPatch {
                added: vec![DataComponentEntry {
                    component_type: lref("minecraft:custom_name", 21),
                    value: DataComponentValue::CustomName(ItemNbt::Compound(vec![(
                        ItemNbtString::from_utf8("extra").unwrap(),
                        deep_nbt_list,
                    )])),
                }],
                removed: vec![],
            },
        };

        // 1. Valid baseline special crafting packet digests once.
        let baseline_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
            id: Id::parse("test:baseline").unwrap(),
            serializer: lref("minecraft:crafting_special_armordye", 102),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Equipment,
            },
        }]);
        reset_digest_calls();
        let baseline_idx = rt_tx.build_local_recipe_index(&baseline_pkt).unwrap();
        assert_eq!(digest_calls(), 1);

        // 2. Rejected invalid dimensions with deep NBT skips hashing.
        let bad_dim_deep_nbt_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
            id: Id::parse("test:bad_dim_deep_nbt").unwrap(),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 0,
                height: 1,
                ingredients: vec![],
                result: deep_nbt_stick.clone(),
                show_notification: false,
            },
        }]);
        reset_digest_calls();
        assert!(matches!(
            rt_tx.build_local_recipe_index(&bad_dim_deep_nbt_pkt),
            Err(Error::Invalid("shaped recipe grid dimensions"))
        ));
        assert_eq!(digest_calls(), 0);

        // 3. Rejected over-depth NBT stack skips hashing.
        let valid_dim_deep_nbt_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
            id: Id::parse("test:valid_dim_deep_nbt").unwrap(),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
                result: deep_nbt_stick,
                show_notification: false,
            },
        }]);
        reset_digest_calls();
        assert!(matches!(
            rt_tx.build_local_recipe_index(&valid_dim_deep_nbt_pkt),
            Err(Error::Limit("item NBT depth"))
        ));
        assert_eq!(digest_calls(), 0);

        // 4. Rejected zero-count result stack skips hashing.
        let zero_count_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
            id: Id::parse("test:zero_count").unwrap(),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
                result: zero_count_stick,
                show_notification: false,
            },
        }]);
        reset_digest_calls();
        assert!(matches!(
            rt_tx.build_local_recipe_index(&zero_count_pkt),
            Err(Error::Invalid(_))
        ));
        assert_eq!(digest_calls(), 0);

        // 5. Rejected over-max_recipes packet skips hashing.
        let over_limit_pkt = UpdateRecipesPacket::new(vec![
            RecipeHolder {
                id: Id::parse("test:over_1").unwrap(),
                serializer: lref("minecraft:crafting_special_armordye", 102),
                body: RecipeBody::SpecialCrafting {
                    category: CraftingBookCategory::Equipment,
                },
            },
            RecipeHolder {
                id: Id::parse("test:over_2").unwrap(),
                serializer: lref("minecraft:crafting_special_armordye", 102),
                body: RecipeBody::SpecialCrafting {
                    category: CraftingBookCategory::Equipment,
                },
            },
            RecipeHolder {
                id: Id::parse("test:over_3").unwrap(),
                serializer: lref("minecraft:crafting_special_armordye", 102),
                body: RecipeBody::SpecialCrafting {
                    category: CraftingBookCategory::Equipment,
                },
            },
        ]);
        reset_digest_calls();
        assert!(matches!(
            rt_tx.build_local_recipe_index(&over_limit_pkt),
            Err(Error::Limit("recipes"))
        ));
        assert_eq!(digest_calls(), 0);

        // 6. Baseline index remains intact and usable.
        let seen_baseline = RecipeBookSeenRecipePacket {
            recipe_id: Id::parse("test:baseline").unwrap(),
        };
        assert!(rt_tx
            .encode_outbound_recipe_book_seen(&seen_baseline, &baseline_idx)
            .is_ok());

        // 7. Valid 1x1 shaped recipe digests exactly once.
        let valid_shaped_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
            id: Id::parse("test:valid_shaped").unwrap(),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
                result: stick,
                show_notification: false,
            },
        }]);
        reset_digest_calls();
        assert!(rt_tx.build_local_recipe_index(&valid_shaped_pkt).is_ok());
        assert_eq!(digest_calls(), 1);
    }
}
