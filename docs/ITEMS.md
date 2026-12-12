# Bidirectional items and data components (`GOAL.md` step 20, `items`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/items.rs`)

Implements bounded, bidirectional semantic translation for Minecraft 1.21.1
(protocol 767) / NeoForge 21.1.248 item stacks, `DataComponentPatch` entries,
nested item/registry content, and item-bearing play packets, wired directly
into `ContentTransactionHost` (`src/content_transaction.rs`):

- **Live transactional packet-path binding (`ItemEndpointHandle`, `ItemSemanticTranslator`)**:
  - `ItemEndpointHandle` wraps `PacketPathEndpoint` behind a thread-safe
    `ContentPacketPathConsumer` handle so `ContentTransactionHost` two-phase
    commit (`stage` -> `activate`), panic-safe rollback, lifetime rotation, and
    epoch revocation atomically control live item translation.
  - `ItemSemanticTranslator::from_endpoints` requires symmetric `Inbound` and
    `Outbound` endpoints covering at least `minecraft:item` and
    `minecraft:data_component_type` (plus any bound cross-registry tables such
    as `minecraft:block`, `minecraft:enchantment`, `minecraft:potion`,
    `minecraft:mob_effect`, `minecraft:attribute`).
  - `ItemSemanticTranslator::from_snapshot` binds directly to an immutable
    `PublishedContentSnapshot` with exact `epoch` and `ContentLifetime` checks.
- **MC 1.21.1 wire codecs (`ItemStack.OPTIONAL_STREAM_CODEC`, `ItemStack.STREAM_CODEC`, `DataComponentPatch.STREAM_CODEC`)**:
  - Empty stacks (`count == 0`) are accepted only in optional positions and
    rejected in non-empty positions (`bundle_contents`, `charged_projectiles`,
    `food.using_converts_to`, `decode_inbound_non_empty_item_stack`).
  - Negative counts and counts above `ItemCodecLimits::max_stack_count` (hard
    ceiling `99`) fail closed.
  - Duplicate component types within `added`, within `removed`, or across both
    fail closed.
- **Bidirectional nested content and cross-registry translation**:
  - **Nested item stacks**: `minecraft:container`, `minecraft:bundle_contents`,
    `minecraft:charged_projectiles`, and `minecraft:food.using_converts_to`
    recursively translate all nested stacks and components under strict
    `max_nesting_depth` and `max_total_stacks` budgets.
  - **Cross-registry references**: `minecraft:enchantments` &
    `minecraft:stored_enchantments` (`minecraft:enchantment`),
    `minecraft:potion_contents` (`minecraft:potion`, `minecraft:mob_effect`),
    `minecraft:food.effects` (`minecraft:mob_effect` with bounded recursive
    `hidden_effect`), `minecraft:attribute_modifiers` (`minecraft:attribute`),
    `minecraft:can_place_on` & `minecraft:can_break` (`HolderSet<Block>` via
    `minecraft:block`), `minecraft:tool` (`HolderSet<Block>` via
    `minecraft:block`), and `minecraft:pot_decorations` (`minecraft:item`).
  - **Scalars, text components, and network NBT**: bounded lossless MC 1.21.1
    nameless-root network NBT (`ItemNbt`, `ItemNbtString`) with Java
    modified-UTF-8 preservation, duplicate compound key rejection, and text
    component envelope validation for `minecraft:custom_name`,
    `minecraft:item_name`, and `minecraft:lore`.
  - **Item-bearing play packets**: clientbound `ContainerSetSlot` and
    `ContainerSetContent`, plus serverbound `SetCreativeModeSlot` and
    `ContainerClick`.
- **Fail-closed unsupported/modded components (`CustomComponentCodec`, `CustomComponentRegistry`)**:
  - Any unknown or uncertified data component type (even if present in
    `minecraft:data_component_type` or in the `removed` list) fails closed with
    no raw-byte passthrough and no vanilla fallback.
  - Modded components require an explicitly registered bidirectional
    `CustomComponentCodec` that cannot shadow built-in `minecraft:*`
    components.
  - If a component references a secondary registry (e.g., `minecraft:block` or
    `minecraft:enchantment`) that is not bound/published for the active epoch
    and lifetime, translation fails closed.

## Scope and limits

- Item translation module (`src/items.rs`), integration tests (`tests/items.rs`),
  `pub mod items;` in `src/lib.rs`, and this document (`docs/ITEMS.md`).
- Does **not** implement block/chunk/palette translation, entity metadata
  serializers, recipe/tag/menu codecs, or resource/datapack semantics
  (`GOAL.md` steps 21–24).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline
  synthetic tests only; no Minecraft server was started. **CANNOT JOIN.**
