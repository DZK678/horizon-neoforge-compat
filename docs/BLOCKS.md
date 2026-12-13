# Bidirectional semantic block, state, chunk, and palette translation (`GOAL.md` step 21, `blocks`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/blocks.rs`)

Implements host-attested, fail-closed bidirectional block, block-state,
paletted-container, chunk-section, and block-packet translation plugged directly
into Step 19's transactional content publication coordinator
(`ContentTransactionHost` and `ContentPacketPathConsumer` in
`src/content_transaction.rs`):

- **Block and property schemas (`BlockProperty`, `BlockDefinition`, `BlockCatalog`)**:
  - Validates property names and distinct ordered values, enforces Cartesian
    state-count ceilings (`MAX_STATES_PER_BLOCK`, `MAX_TOTAL_BLOCK_STATES`),
    disjoint local state ID ranges strictly within the 24-bit direct-palette
    ceiling (`< 1 << 24`), and unique block IDs.
  - Computes a deterministic non-zero 64-bit `semantic_fingerprint` binding the
    block ID, air semantics, optional block entity type, and exact property
    schema, and converts directly into Step 19 `ContentEntrySpec::both_ways`.
- **Bidirectional compiled state tables (`ServerStateLayout`, `BlockStateTable`)**:
  - Supports both standard MC 1.21.1 / NeoForge 21.1.248 contiguous state
    allocation ordered by synchronized `server_block_id`
    (`ServerStateLayout::ContiguousByServerBlockId`) and explicit per-block
    server state bases with optional property/value permutations
    (`ServerStateLayout::Explicit`).
  - Compiles and validates every published block against `BlockCatalog`, its
    attested `semantic_fingerprint`, and the 24-bit direct-palette state ID
    ceiling at stage time; fails closed on unknown server/local block or state
    IDs, gaps, negative IDs, out-of-range IDs, or property/value mismatches
    (never falling back to air or passing raw IDs through).
- **Minecraft 1.21.1 `PalettedContainer` (`SingleValued`, `Indirect`, `Direct`)**:
  - Exact non-spanning 64-bit bit-packed storage for both `SECTION_STATES`
    (4096 entries) and `SECTION_BIOMES` (64 entries).
  - Translates `SingleValued`, `Indirect` (`4..=8` bits for blocks matching
    MC 1.21.1 `SECTION_STATES`, `1..=3` for biomes, validating every packed
    index against palette length and every palette entry against the table), and
    `Direct` (`9..=24` bits for blocks and `4..=16` bits for biomes) in both
    directions. Outbound direct biome containers match MC 1.21.1
    `SECTION_BIOMES` (`Mth.ceillog2(biome_registry.size())`), repacking into
    `SingleValued`/`Indirect` when `biome_registry.len() <= 8` and failing
    closed if a sparse server biome ID exceeds `ceil_log2(biome_registry.len())`.
- **Chunk sections, chunk columns, and block entities (`LevelChunkSection`, `BiomeTranslation`, `ChunkBlockEntity`, `ChunkSectionColumn`)**:
  - Atomically translates multi-section chunks in a single pass, validating
    container kinds (`BlockStates` vs `Biomes`), recomputing
    `non_empty_block_count` from translated `is_air` semantics, requiring an
    explicit `BiomeTranslation::Table(&PublishedRegistryTable)` or
    `BiomeTranslation::Passthrough` choice, and translating `ChunkBlockEntity`
    type IDs with bounded MC 1.21.1 network NBT structural validation (root
    `TAG_End` or unnamed `TAG_Compound`, valid `TAG_List` element tag IDs even
    for empty lists, nesting depth `<= 512`, zero trailing bytes).
  - Validates auxiliary `biomes` (`minecraft:worldgen/biome`) and
    `block_entity_types` (`minecraft:block_entity_type`) tables for exact
    registry identity, epoch, and `ContentLifetime` matching the live
    `BlockStateTable`. Any single unsupported state, biome, or block entity
    fails the entire chunk translation closed.
- **Protocol 767 block packets (both directions)**:
  - `BlockPos` and `SectionPos` exact signed 64-bit packed codecs.
  - `BlockUpdatePacket`, `SectionBlocksUpdatePacket` (`VarLong` entries),
    `BlockEventPacket` (`minecraft:block` IDs), `BlockEntityDataPacket` (with
    `minecraft:block_entity_type` registry verification and network NBT
    validation), `UseItemOnPacket` (with finite `[0.0, 1.0]` cursor validation),
    and `PlayerBlockActionPacket`.
- **Transactional Step 19 packet-path consumers (`BlockPathConsumer`, `SharedBlockPathConsumer`)**:
  - Compiles `BlockStateTable` during `stage` so any catalog, fingerprint, or
    state-ID-ceiling mismatch aborts the Step 19 transaction and rolls back all
    consumers before `CompletionAcknowledgment` is emitted.
  - Enforces `PacketDirection` (`Inbound` vs `Outbound`), exact epoch, and
    exact `ContentLifetime` across every block, chunk, and
    `BlockEntityDataPacket` wrapper, and revokes immediately on
    `rotate_lifetime` or epoch teardown.

## Scope and limits

- Core block/state/chunk/palette module (`src/blocks.rs`), integration tests
  (`tests/blocks.rs`), and `pub mod blocks;` in `src/lib.rs`.
- Does **not** touch item/component, entity/serializer, recipe/tag/menu, or
  resource-pack modules (Steps 20, 22–24).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline deterministic tests only; no Minecraft server was started. Closed on
  verified hosted run `49053906774` (commit
  `7e676cd23fc2bc294aa306ae3a3ddce0b209d287`; see
  `docs/validation-blocks-hosted.md`). Tracker moves to **78/100; CANNOT JOIN.**
