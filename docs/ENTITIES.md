# Entities and serializers (`GOAL.md` step 22, `entities`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/entities.rs`)

Implements bidirectional semantic adapters and exact MC 1.21.1 / NeoForge
21.1.248 wire codecs for entity types, entity data serializers, and entity
payload paths on top of [`src/content_transaction.rs`](../src/content_transaction.rs):

- **Host-attested catalog (`EntitySemanticCatalog`, `EntityTypeRegistration`)**:
  No implicit built-in inventory. Callers explicitly register every supported
  `minecraft:entity_type` entry, `neoforge:entity_data_serializers` entry
  (built-in or custom), and complex-spawn / entity-scoped payload adapter.
  One-way adapters (`!supports_inbound || !supports_outbound`), zero semantic
  fingerprints, invalid audit tags, duplicate IDs/local IDs, and dangling
  cross-registry serializer or complex-spawn dependencies are refused fail-closed.
- **Transactional Step 19 integration (`EntityRuntime`, `ContentPacketPathConsumer`)**:
  `EntitySemanticCatalog::build_registry_specs` emits validated
  `SupportedRegistrySpec` pairs for `ContentDomain::EntityType`
  (`minecraft:entity_type`) and `ContentDomain::EntityDataSerializer`
  (`neoforge:entity_data_serializers`) with both `Inbound` and `Outbound` packet
  paths and cross-registry serializer dependencies.
  `EntitySemanticCatalog::build_runtime` produces `EntityRuntime` and four
  transactional `ContentPacketPathConsumer` handles ready for
  `ContentTransactionHost::new` and `ConfigurationTaskRunner`. Every staged
  `PublishedRegistryTable` is verified entry-for-entry against the catalog's
  `local_id` and `semantic_fingerprint` during `stage`, rolling back atomically
  on any mismatch, and automatically revoking on lifetime rotation, disconnect,
  or later-stage configuration failure.
- **Bidirectional wire paths (strict local safety bounds, no vanilla fallback)**:
  - `AddEntityPacket` (`ClientboundAddEntityPacket`): exact VarInt entity ID,
    UUID, mapped entity-type ID, finite `f64` position, angle bytes, VarInt
    data, and `i16` velocity components.
  - `SetEntityDataPacket` (`ClientboundSetEntityDataPacket`): bounded entries
    terminated by `0xFF`, rejecting duplicate indices, reserved `0xFF` index,
    missing terminator, trailing bytes, unknown serializer IDs, and value-kind
    mismatches. Supports 16 built-in MC 1.21.1 serializer kinds (`Byte`,
    `VarInt`, `VarLong`, `Float`, `String`, `Boolean`, `Rotations`, `BlockPos`,
    `OptionalBlockPos`, `Direction`, `OptionalUuid`, `Pose` 0..=17,
    `OptionalUnsignedInt`, `Vector3`, `Quaternion`, and nested `EntityTypeRef`)
    plus custom modded serializers via `CustomEntitySerializerAdapter`.
  - `AdvancedAddEntityPacket` (NeoForge `neoforge:advanced_add_entity` /
    `IEntityWithComplexSpawn`) and `EntityCustomPayload`: translated both ways
    through registered `EntityPayloadAdapter` instances with access to both
    published entity-type and serializer tables.
  - `InteractEntityPacket` (`ServerboundInteractPacket`): `Interact`, `Attack`,
    and `InteractAt` verified against the active published entity-type table
    for the exact `(epoch, lifetime)`.

## Scope and limits

- Core entity adapter module (`src/entities.rs`), integration tests
  (`tests/entities.rs`), `pub mod entities;` in `src/lib.rs`, and this document.
- Does **not** implement items/components, blocks/chunks/palettes, recipes/tags,
  or resource/datapack semantics (`GOAL.md` steps 20, 21, 23, 24).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline
  synthetic tests only; no Minecraft server was started. **CANNOT JOIN.**
