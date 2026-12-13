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
  - `ItemSemanticTranslator` and `CustomComponentRegistry` are `Send + Sync`.
    Endpoint-backed translators support `rebind_epoch` across committed epochs
    and lifetimes (and any translator supports `rebind_snapshot`) while reusing
    registered custom codecs and limits without reconstruction.
  - `ItemSemanticTranslator::from_endpoints` requires symmetric `Inbound` and
    `Outbound` endpoints covering at least `minecraft:item` and
    `minecraft:data_component_type` (plus any bound cross-registry tables such
    as `minecraft:block`, `minecraft:enchantment`, `minecraft:potion`,
    `minecraft:mob_effect`, `minecraft:attribute`, `minecraft:trim_material`,
    `minecraft:trim_pattern`, `minecraft:armor_material`, `minecraft:instrument`,
    `minecraft:sound_event`, `minecraft:jukebox_song`, and
    `minecraft:banner_pattern`).
  - `ItemSemanticTranslator::from_snapshot` binds directly to an immutable
    `PublishedContentSnapshot` with exact `epoch` and `ContentLifetime` checks.
- **MC 1.21.1 wire codecs (`ItemStack.OPTIONAL_STREAM_CODEC`, `ItemStack.STREAM_CODEC`, `DataComponentPatch.STREAM_CODEC`)**:
  - Covers all **57** built-in MC 1.21.1 `BuiltInRegistries.DATA_COMPONENT_TYPE`
    components (`BUILTIN_DATA_COMPONENTS`): 51 `networkSynchronized` stream
    codecs (`is_network_synchronized_builtin_component`) plus the 6
    `persistent`-only NBT-backed codecs (`PERSISTENT_ONLY_DATA_COMPONENTS`:
    `minecraft:intangible_projectile` as an empty NBT compound `0x0a 0x00`,
    `minecraft:map_decorations`, `minecraft:debug_stick_state`,
    `minecraft:recipes`, `minecraft:lock`, and `minecraft:container_loot`).
    Because vanilla MC 1.21.1 does not register `.networkSynchronized(...)` on
    those 6 types, they are **rejected by default** on `DataComponentPatch`
    wire decode and encode (`ItemCodecLimits::allow_persistent_only_wire_components = false`)
    and require explicit opt-in.
  - Book text fields (`minecraft:writable_book_content` pages at 1,024 and
    `minecraft:written_book_content` titles at 32) enforce MC's UTF-16 code-unit
    limit (`read_mc_string` / `write_mc_string`, allowing up to `N * 3` UTF-8
    wire bytes) rather than raw UTF-8 byte length.
  - Empty stacks (`count == 0`) are accepted only in optional positions and
    rejected in non-empty positions (`bundle_contents`, `charged_projectiles`,
    `food.using_converts_to`, `decode_inbound_non_empty_item_stack`);
    `minecraft:air` with `count > 0` is rejected on both inbound decode and
    outbound encode to match `ItemStack.isEmpty()`.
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
    `minecraft:suspicious_stew_effects` (`minecraft:mob_effect`),
    `minecraft:food.effects` (`minecraft:mob_effect` with bounded recursive
    `hidden_effect`), `minecraft:attribute_modifiers` (`minecraft:attribute`),
    `minecraft:can_place_on` & `minecraft:can_break` (`HolderSet<Block>` via
    `minecraft:block`), `minecraft:tool` (`HolderSet<Block>` via
    `minecraft:block`, allowing finite `default_mining_speed >= 0.0` while
    enforcing positive `ToolRule.speed > 0.0`), `minecraft:trim`
    (`minecraft:trim_material`, `minecraft:trim_pattern`, `minecraft:item`,
    `minecraft:armor_material`), `minecraft:instrument` (`minecraft:instrument`,
    `minecraft:sound_event`), `minecraft:jukebox_playable`
    (`minecraft:jukebox_song`, `minecraft:sound_event`),
    `minecraft:banner_patterns` (`minecraft:banner_pattern`), and
    `minecraft:pot_decorations` (`minecraft:item`).
  - **Scalars, text components, and network NBT**: bounded lossless MC 1.21.1
    nameless-root network NBT (`ItemNbt`, `ItemNbtString`) with a shared
    per-operation `NbtBudget` across all NBT fields in an item or packet, Java
    modified-UTF-8 preservation, duplicate compound key rejection, and text
    component envelope validation for `minecraft:custom_name`,
    `minecraft:item_name`, `minecraft:lore`, `minecraft:written_book_content`,
    `minecraft:trim`, and `minecraft:jukebox_playable`.
  - **Item-bearing play packets**: clientbound `ContainerSetSlot` (signed `i8`
    `container_id`, supporting `-1` cursor and `-2` player inventory) and
    `ContainerSetContent` (unsigned `u8` `container_id`, `0..=255`), plus
    serverbound `SetCreativeModeSlot` and `ContainerClick` (signed `i8`
    `container_id`).
- **Fail-closed unsupported/modded components (`CustomComponentCodec`, `CustomComponentContext`, `CustomComponentRegistry`)**:
  - Any unknown or uncertified data component type (even if present in
    `minecraft:data_component_type` or in the `removed` list) fails closed with
    no raw-byte passthrough and no vanilla fallback.
  - Modded components require an explicitly registered `Send + Sync`
    bidirectional `CustomComponentCodec` that cannot shadow built-in
    `minecraft:*` components. `CustomComponentContext` exposes registry
    translation plus nested `ItemStack`, network NBT, and `HolderSet` helpers
    sharing the active nesting depth, `StackBudget`, and `NbtBudget`.
  - If a component references a secondary registry that is not bound/published
    for the active epoch and lifetime, translation fails closed.

## Scope and limits

- Item translation module (`src/items.rs`), integration tests (`tests/items.rs`),
  `pub mod items;` in `src/lib.rs`, and this document (`docs/ITEMS.md`).
- Wire vectors in `tests/items.rs` are offline synthetic MC 1.21.1 / protocol 767
  vectors (live packet-capture verification happens in later server-enabled
  steps).
- Does **not** implement block/chunk/palette translation, entity metadata
  serializers, recipe/tag/menu codecs, or resource/datapack semantics
  (`GOAL.md` steps 21–24).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `49053906774` (commit
  `7e676cd23fc2bc294aa306ae3a3ddce0b209d287`; see
  `docs/validation-items-hosted.md`). Tracker moves to **78/100; CANNOT JOIN.**
