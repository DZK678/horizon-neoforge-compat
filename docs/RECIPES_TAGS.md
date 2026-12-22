# Recipes, tags, menus, and remaining content-bearing paths (`GOAL.md` step 23, `recipes-tags`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/recipes_tags.rs`)

Completes the content-bearing protocol surface audit and implements bounded,
fail-closed bidirectional semantic translation and wire codecs for recipes,
tags, menus, and remaining content-bearing play packets on top of
[`src/content_transaction.rs`](../src/content_transaction.rs),
[`src/items.rs`](../src/items.rs), [`src/blocks.rs`](../src/blocks.rs), and
[`src/entities.rs`](../src/entities.rs):

- **Complete packet/content surface audit & pre-finish gate (`CONTENT_SURFACE_AUDIT`, `ContentSurfaceGate`)**:
  - Classifies the MC 1.21.1 (protocol 767) / NeoForge 21.1.248 content-bearing
    packet, registry, serializer, and custom-payload surface across
    `Phase::Configuration` and `Phase::Play` into explicit dispositions:
    `ImplementedInStep20`, `ImplementedInStep21`, `ImplementedInStep22`,
    `ImplementedInStep23`, `ImplementedInStep24`, and
    `ExplicitlyRejectedBeforeFinish`.
  - Covers Step 20 auxiliary registries (`minecraft:enchantment`,
    `minecraft:potion`, `minecraft:trim_material`, `minecraft:trim_pattern`,
    `minecraft:armor_material`, `minecraft:instrument`,
    `minecraft:jukebox_song`, `minecraft:banner_pattern`), both
    `Play / Inbound` and `Play / Outbound` `minecraft:container_close`,
    `neoforge:advanced_open_screen` (`ImplementedInStep23`), and explicitly marks
    `neoforge:advanced_container_set_data` (`Play / Inbound`, `CustomPayload`),
    `neoforge:sync_attachments` (`Play / Inbound`, `CustomPayload`),
    NeoForge 21.1.248 synced registries (`neoforge:synced_attachment_types`,
    `neoforge:fluid_type`, `neoforge:holder_set_type`,
    `neoforge:fluid_ingredient_type`), remaining vanilla synced/dynamic
    registries (`minecraft:cat_variant`, `minecraft:frog_variant`,
    `minecraft:wolf_variant`, `minecraft:painting_variant`,
    `minecraft:map_decoration_type`, `minecraft:number_format_type`,
    `minecraft:position_source_type`, `minecraft:damage_type`,
    `minecraft:dimension_type`, `minecraft:chat_type`), and remaining
    registry-bearing Play packets (`minecraft:sound_entity`,
    `minecraft:set_equipment`, `minecraft:cooldown`, `minecraft:damage_event`,
    `minecraft:explode`, `minecraft:set_beacon` [`Play / Outbound`],
    `minecraft:chunks_biomes`, `minecraft:map_item_data`, `minecraft:login`,
    `minecraft:respawn`, `minecraft:player_chat`, `minecraft:disguised_chat`,
    `minecraft:set_objective`, `minecraft:set_score`) as
    `ExplicitlyRejectedBeforeFinish`.
  - `ContentSurfaceGate::verify_before_finish` enforces fail-closed refusal
    against any unaudited or explicitly rejected surface item
    (`minecraft:update_advancements`, `minecraft:commands`,
    `minecraft:command_argument_type`, `minecraft:level_event`,
    `minecraft:villager_profession`, `minecraft:villager_type`,
    `neoforge:advanced_container_set_data`, `neoforge:sync_attachments`,
    `fabric:play_networking`, `voicechat:udp`, and the remaining audited
    unimplemented registries/packets listed above). Rejected and deferred
    built-in entries cannot be bypassed via `certify_custom(SurfaceRequirement)`,
    and custom certifications are strictly scoped to their
    `(id, phase, direction, category)` tuple.
- **Transactional Step 19 integration (`RecipesTagsEndpointHandle`, `RecipesTagsEndpointReader`, `RecipesTagsTranslator`)**:
  - `RecipesTagsEndpointHandle` is a single-owner (non-`Clone`) `ContentPacketPathConsumer` wrapping `PacketPathEndpoint`, exposing cloneable read-only `RecipesTagsEndpointReader` handles via `.reader()` (with `ContentTransactionHost::into_consumers` transferring single-owner control cleanly across configuration re-entry).
  - `RecipesTagsTranslator` verifies a single common finalized `publication_id` across its endpoints/snapshot, `ItemSemanticTranslator`, and optional `BlockStateTable` before every live translation (including zero-tag registry entries). Internally it guards `PacketPathEndpoint` behind a thread-safe `ContentPacketPathConsumer` handle participating in `ContentTransactionHost` two-phase commit (`stage` -> `activate` -> `finalize_commit` -> `verify_finalized`), panic-safe publication-scoped rollback, lifetime rotation, and `revoke_publication` / `revoke_epoch` teardown.
  - `RecipesTagsTranslator` binds symmetrically (`Inbound` and `Outbound`) to
    live endpoints or an immutable `PublishedContentSnapshot` covering at least
    `minecraft:recipe_type`, `minecraft:recipe_serializer`, and
    `minecraft:menu`, plus any bound auxiliary registries (`minecraft:item`,
    `minecraft:block`, `minecraft:entity_type`, `minecraft:fluid`,
    `minecraft:sound_event`, `minecraft:mob_effect`, `minecraft:attribute`,
    `minecraft:particle_type`, `minecraft:stat_type`, `minecraft:custom_stat`,
    `neoforge:ingredient_serializer`), enforcing exact `(epoch, lifetime, publication_id)`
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
    `neoforge:ingredient_serializer` ID + `CustomIngredientCodec`, with
    recursive nesting bounded by `RecipesTagsLimits::max_ingredient_depth`,
    default/ceiling `32`).
  - Modded recipe serializers plug in via `Send + Sync`
    `CustomRecipeSerializerCodec` (cannot shadow built-in `minecraft:*`
    serializers; unregistered serializers fail closed).
  - `PlaceGhostRecipePacket`, `PlaceRecipePacket`,
    `RecipeBookSeenRecipePacket`, and `RecipeBookUpdatePacket` (`Init`/`Add`/`Remove`)
    verify every recipe ID against a publication-bound `RecipeIndex` minted by
    `RecipesTagsTranslator::build_recipe_index`, `build_local_recipe_index`, or
    `encode_outbound_update_recipes_and_index`. Recipe-set mutation and cutover
    tracking use deterministic SHA-256 content digests (avoiding duplicate
    `Vec<RecipeHolder>` clones). `UpdateRecipesPacket` uses its own bounded
    `RecipesTagsLimits::max_recipe_packet_stacks` budget (default `16_384`,
    ceiling `32_768`, packet cap `1 MiB`) separate from per-item-packet
    `ItemCodecLimits::max_total_stacks`.
- **Menus & merchant offers**:
  - `OpenScreenPacket` (`minecraft:open_screen`) translates `minecraft:menu`
    bidirectionally and validates the MC 1.21.1 network NBT text component
    title.
  - `ExtendedOpenScreenPacket` (`neoforge:advanced_open_screen` / `IMenuTypeExtension`, framing adapter bytes with the NeoForge 21.1.248 VarInt byte-array length prefix)
    translates extra menu data via an explicitly registered `Send + Sync`
    `CustomMenuDataAdapter` (unregistered menu types fail closed).
  - `ContainerButtonClickPacket` (`VarInt container_id`, `VarInt button_id` per
    MC 1.20.5+ / 1.21.1), `ContainerSetDataPacket` (`u8 container_id`, `i16`, `i16`),
    `ContainerClosePacket` (`u8 container_id`, bidirectional), and
    `MerchantOffersPacket` (including exact MC 1.21.1 `ItemCost` with
    `DataComponentExactPredicate` reusing Step 20's component codecs and
    rejecting `minecraft:air` and persistent-only wire components by default).
- **Remaining content-bearing play paths**:
  - `SoundPacket` (`minecraft:sound` / `HolderOrInline<InlineSoundEvent>` via
    `minecraft:sound_event`).
  - `UpdateMobEffectPacket` and `RemoveMobEffectPacket` (`minecraft:mob_effect`).
  - `UpdateAttributesPacket` (`minecraft:attribute`, `VarInt`
    `AttributeModifier.Operation` per MC 1.21.1 `ByteBufCodecs.idMapper`, finite
    base/amounts, duplicate attribute/modifier rejection).
  - `LevelParticlesPacket` (`minecraft:particle_type`: explicit 98-entry MC
    1.21.1 `BUILTIN_SIMPLE_PARTICLE_TYPES` allowlist, block-state particles via
    Step 21 `BlockStateTable`, `minecraft:item` via Step 20
    `ItemSemanticTranslator`, `minecraft:dust`, `minecraft:entity_effect`
    (`ParticleOptions::Color`, 4-byte ARGB `i32` per MC 1.21.1
    `ColorParticleOption`), and `CustomParticleCodec` for complex/modded
    particles; unregistered complex built-ins like `minecraft:vibration`,
    unknown `minecraft:*` IDs, and unregistered modded particles fail closed).
  - `AwardStatsPacket` (`minecraft:stat_type` dispatching into
    `minecraft:block`, `minecraft:item`, `minecraft:entity_type`, and
    `minecraft:custom_stat`).

## Transactional Hardening & Migration Contracts

In addition to `src/recipes_tags.rs`, this step hardens publication atomicity
and cross-registry isolation across the shared content-transaction substrate:

- **`src/content_transaction.rs`**:
  - Adds unique monotonic `publication_id` and `is_finalized()` gating to
    `PublishedRegistryTable`, `PublishedContentSnapshot`, and
    `PacketPathEndpoint::active_table()` (unfinalized tables remain invisible to
    live packet-path lookups until post-activation verification completes).
  - **Breaking trait contract (`ContentPacketPathConsumer`)**: adds required
    `rollback_publication`, `finalize_commit`, `revoke_publication`, and
    `verify_finalized` methods with no default body so exclusive vs. shared
    consumers explicitly implement publication-scoped isolation, commit
    finalization, and predecessor-chain rollback.
  - Prunes settled rollback backups after publication (including non-locked
    built-in endpoints via `ContentPacketPathConsumer::prune_settled_backups`
    after `held_guards` are released), when revocation leaves an endpoint idle,
    and during idle shared-handle `verify_clean_state()`. Rejects residual
    `rollback_backup` or `finalized_rollback_backups` entries in
    `verify_clean_state()`, and splices predecessor chains across both
    out-of-order rollbacks and middle-publication revocations (`revoke_epoch` /
    `revoke_publication`).
  - Adds crate-sealed `BuiltinPublicationLock` all-or-nothing lock acquisition
    across shared built-in endpoints (`PacketPath` and `Block`) and
    `ContentTransactionHost::into_consumers` handoff verification.
- **`src/items.rs`**:
  - Enforces single-publication pinning on `ItemSemanticTranslator` (eagerly
    validated in `from_endpoints` / `rebind_epoch` when required endpoints are
    already active; split-host bindings fail closed with `Error::State`).
  - Exposes `pub(crate)` wire codec helpers and additive `Hash` derives on item
    data types (plus `Id` in `src/codec.rs`) for zero-clone recipe-set hashing.
- **`src/blocks.rs` & `src/entities.rs`**:
  - Gates `BlockStateTable` and `BlockPathConsumer::active_table()` on
    `is_finalized()`, adds publication-scoped rollback/revocation, settled
    backup pruning, and predecessor-chain splicing on `SharedBlockPathConsumer`
    across both out-of-order rollbacks and middle-publication revocations
    (`revoke_epoch` / `revoke_publication`), and enforces publication alignment
    and non-panicking teardown poisoning in `EntityRuntime`.

## Scope and limits

- Exact target baseline: Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
- Modified/added files: `src/recipes_tags.rs`, `src/content_transaction.rs`,
  `src/items.rs`, `src/blocks.rs`, `src/entities.rs`, `src/codec.rs`,
  `src/lib.rs`, `tests/recipes_tags.rs`, `tests/content_transaction.rs`,
  `tests/items.rs`, `docs/RECIPES_TAGS.md`, and `SHA256SUMS`.
- Resource/datapack semantic parity (`GOAL.md` step 24, `resource-semantics`) is
  implemented separately in [`src/resource_semantics.rs`](../src/resource_semantics.rs)
  (and documented in [`docs/RESOURCE_SEMANTICS.md`](RESOURCE_SEMANTICS.md));
  this module does **not** implement launcher/join work (`GOAL.md` steps 25–30).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline
  synthetic tests only; no Minecraft server was started. **CANNOT JOIN.** Closed
  on verified hosted run `50767358683` (commit
  `50c6e7e91acd04410094e90898b140c5201a8e75`; see
  `docs/validation-recipes-tags-hosted.md`). Tracker moves to **84/100; CANNOT JOIN.**
