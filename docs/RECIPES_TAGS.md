# Recipes, tags, menus, and remaining content-bearing paths (`GOAL.md` step 23, `recipes-tags`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/recipes_tags.rs`)

Completes the content-bearing protocol surface audit and implements bounded,
fail-closed bidirectional semantic translation and wire codecs for recipes,
tags, menus, and remaining content-bearing play packets on top of
[`src/content_transaction.rs`](../src/content_transaction.rs),
[`src/items.rs`](../src/items.rs), and [`src/blocks.rs`](../src/blocks.rs):

- **Complete packet/content surface audit & pre-finish gate (`CONTENT_SURFACE_AUDIT`, `ContentSurfaceGate`)**:
  - Classifies the MC 1.21.1 (protocol 767) / NeoForge 21.1.248 content-bearing
    packet, registry, serializer, and custom-payload surface across
    `Phase::Configuration` and `Phase::Play` into explicit dispositions:
    `ImplementedInStep20`, `ImplementedInStep21`, `ImplementedInStep22`,
    `ImplementedInStep23`, `DeferredToStep24`, and
    `ExplicitlyRejectedBeforeFinish`.
  - `ContentSurfaceGate::verify_before_finish` enforces fail-closed refusal
    against any unaudited, Step-24-deferred (`minecraft:select_known_packs`,
    `minecraft:resource_pack_push`), or explicitly rejected surface item
    (`minecraft:update_advancements`, `minecraft:commands`,
    `minecraft:command_argument_type`, `minecraft:level_event`,
    `minecraft:villager_profession`, `minecraft:villager_type`,
    `fabric:play_networking`, `voicechat:udp`). Rejected and deferred built-in
    entries cannot be bypassed via `certify_custom(SurfaceRequirement)`, and custom certifications are strictly scoped to their `(id, phase, direction, category)` tuple.
- **Transactional Step 19 integration (`RecipesTagsEndpointHandle`, `RecipesTagsEndpointReader`, `RecipesTagsTranslator`)**:
  - `RecipesTagsEndpointHandle` is a single-owner (non-`Clone`) `ContentPacketPathConsumer` wrapping `PacketPathEndpoint`, exposing cloneable read-only `RecipesTagsEndpointReader` handles via `.reader()` (with `ContentTransactionHost::into_consumers` transferring single-owner control cleanly across configuration re-entry). `RecipesTagsTranslator` verifies a single common active `publication_id` across its endpoints/snapshot, `ItemSemanticTranslator`, and optional `BlockStateTable` before every live translation (including zero-tag registry entries). Internally it guards `PacketPathEndpoint` behind a thread-safe
    `ContentPacketPathConsumer` handle participating in
    `ContentTransactionHost` two-phase commit (`stage` -> `activate`),
    panic-safe rollback, lifetime rotation, and `clear_epoch` revocation.
  - `RecipesTagsTranslator` binds symmetrically (`Inbound` and `Outbound`) to
    live endpoints or an immutable `PublishedContentSnapshot` covering at least
    `minecraft:recipe_type`, `minecraft:recipe_serializer`, and
    `minecraft:menu`, plus any bound auxiliary registries (`minecraft:item`,
    `minecraft:block`, `minecraft:entity_type`, `minecraft:fluid`,
    `minecraft:sound_event`, `minecraft:mob_effect`, `minecraft:attribute`,
    `minecraft:particle_type`, `minecraft:stat_type`, `minecraft:custom_stat`,
    `neoforge:ingredient_serializer`), enforcing exact `(epoch, lifetime)`
    alignment with Step 20's `ItemSemanticTranslator` and optional Step 21
    `BlockStateTable`.
- **Tags (`UpdateTagsPacket`, `TagIndex`)**:
  - Bidirectional MC 1.21.1 `ClientboundUpdateTagsPacket`
    (`TagNetworkSerialization`) for both `Phase::Configuration` and
    `Phase::Play`.
  - Requires every synchronized registry to be explicitly bound in the active
    host tables (even when a registry carries zero tags), translates every
    numeric ID bidirectionally with zero passthrough, rejects duplicates,
    negative IDs, unknown entries, and trailing bytes, and indexes memberships
    in `TagIndex`.
- **Recipes & ingredients (`UpdateRecipesPacket`, `RecipeIndex`, recipe book & ghost/place packets)**:
  - Covers all **23** built-in MC 1.21.1 `BuiltInRegistries.RECIPE_SERIALIZER`
    types: `minecraft:crafting_shaped`, `minecraft:crafting_shapeless`,
    `minecraft:smelting`, `minecraft:blasting`, `minecraft:smoking`,
    `minecraft:campfire_cooking`, `minecraft:stonecutting`,
    `minecraft:smithing_transform`, `minecraft:smithing_trim`, and all 14
    `SimpleCraftingRecipeSerializer` special crafting types.
  - Supports both vanilla `Ingredient` (`VarInt` count >= 0 + `NonEmptyItemStack`
    list) and NeoForge 21.1.248 custom ingredients (`VarInt(-1)` sentinel +
    `neoforge:ingredient_serializer` ID + `CustomIngredientCodec`).
  - Modded recipe serializers plug in via `Send + Sync`
    `CustomRecipeSerializerCodec` (cannot shadow built-in `minecraft:*`
    serializers; unregistered serializers fail closed).
  - `PlaceGhostRecipePacket`, `PlaceRecipePacket`,
    `RecipeBookSeenRecipePacket`, and `RecipeBookUpdatePacket` (`Init`/`Add`/`Remove`)
    verify every recipe ID against a publication-bound `RecipeIndex` minted by `RecipesTagsTranslator::build_recipe_index` (automatically invalidated on rebind, epoch revocation, or newer recipe-set decode). `UpdateRecipesPacket` uses its own bounded `RecipesTagsLimits::max_recipe_packet_stacks` budget (default `16_384`, ceiling `32_768`, packet cap `1 MiB`) separate from per-item-packet `ItemCodecLimits::max_total_stacks`.
- **Menus & merchant offers**:
  - `OpenScreenPacket` (`minecraft:open_screen`) translates `minecraft:menu`
    bidirectionally and validates the MC 1.21.1 network NBT text component
    title.
  - `ExtendedOpenScreenPacket` (`neoforge:advanced_open_screen` / `IMenuTypeExtension`, framing adapter bytes with the NeoForge 21.1.248 VarInt byte-array length prefix)
    translates extra menu data via an explicitly registered `Send + Sync`
    `CustomMenuDataAdapter` (unregistered menu types fail closed).
  - `ContainerButtonClickPacket`, `ContainerSetDataPacket`,
    `ContainerClosePacket`, and `MerchantOffersPacket` (including exact MC
    1.21.1 `ItemCost` with `DataComponentExactPredicate` reusing Step 20's
    component codecs and rejecting `minecraft:air` and persistent-only wire
    components by default).
- **Remaining content-bearing play paths**:
  - `SoundPacket` (`minecraft:sound` / `HolderOrInline<InlineSoundEvent>` via
    `minecraft:sound_event`).
  - `UpdateMobEffectPacket` and `RemoveMobEffectPacket` (`minecraft:mob_effect`).
  - `UpdateAttributesPacket` (`minecraft:attribute`, finite base/amounts,
    duplicate attribute/modifier rejection).
  - `LevelParticlesPacket` (`minecraft:particle_type`: simple built-ins,
    block-state particles via Step 21 `BlockStateTable`, `minecraft:item` via
    Step 20 `ItemSemanticTranslator`, `minecraft:dust`, and `CustomParticleCodec`
    for complex/modded particles; unregistered complex built-ins like
    `minecraft:vibration` and unregistered modded particles fail closed).
  - `AwardStatsPacket` (`minecraft:stat_type` dispatching into
    `minecraft:block`, `minecraft:item`, `minecraft:entity_type`, and
    `minecraft:custom_stat`).

## Scope and limits

- Exact target baseline: Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
- Core recipes/tags/menus/audit module (`src/recipes_tags.rs`), crate-internal
  wire helper visibility bridge in `src/items.rs`, `pub mod recipes_tags;` in
  `src/lib.rs`, integration tests (`tests/recipes_tags.rs`), and this document
  (`docs/RECIPES_TAGS.md`).
- Does **not** implement resource/datapack semantic parity (`GOAL.md` step 24,
  `resource-semantics`) or launcher/join work (`GOAL.md` steps 25–30).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline
  synthetic tests only; no Minecraft server was started. **CANNOT JOIN.**
