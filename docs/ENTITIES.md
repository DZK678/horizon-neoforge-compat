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
    mismatches. `BuiltinSerializerKind` implements 15 vanilla MC 1.21.1
    primitive/structural serializers (`Byte`, `VarInt`, `VarLong`, `Float`,
    `String`, `Boolean`, `Rotations`, `BlockPos`, `OptionalBlockPos`,
    `Direction`, `OptionalUuid`, `Pose` 0..=17, `OptionalUnsignedInt`,
    `Vector3`, `Quaternion`) plus `horizon:entity_type_ref` (`EntityTypeRef`).
    `MAX_METADATA_STRING_BYTES` (`32_767`) is a conservative raw UTF-8 byte
    local safety cap (stricter than MC 1.21.1's 32,767 UTF-16 code-unit limit).
    Custom modded serializers plug in via `CustomEntitySerializerAdapter`, which
    reads directly from the remaining `RegistryFriendlyByteBuf` slice (returning
    `bytes_consumed`) and writes raw encoded bytes with **no** outer length
    prefix, matching MC 1.21.1 / NeoForge 21.1.248 `SynchedEntityData.DataValue`.
  - `AdvancedAddEntityPacket` (NeoForge `neoforge:advanced_add_entity` /
    `IEntityWithComplexSpawn`) and `EntityCustomPayload`: translated both ways
    through registered `EntityPayloadAdapter` instances with access to both
    published entity-type and serializer tables. `neoforge:advanced_add_entity`
    requires symmetric `supports_complex_spawn = true` registration and is
    strictly rejected on the generic `translate_entity_payload_*` path.
  - `InteractEntityPacket` (`ServerboundInteractPacket`): `Interact`, `Attack`,
    and `InteractAt` verified against the active published entity-type table
    for the exact `(epoch, lifetime)`.

## Scope and limits

- Core entity adapter module (`src/entities.rs`), integration tests
  (`tests/entities.rs`), `pub mod entities;` in `src/lib.rs`, and this document.
- Does **not** implement items/components, blocks/chunks/palettes, recipes/tags,
  or resource/datapack semantics (`GOAL.md` steps 20, 21, 23, 24). Accordingly,
  vanilla `EntityDataSerializers` that depend on those domains or rich NBT/chat
  codecs (`COMPONENT`/`OPTIONAL_COMPONENT`, `ITEM_STACK`,
  `BLOCK_STATE`/`OPTIONAL_BLOCK_STATE`, `PARTICLE`/`PARTICLES`,
  `VILLAGER_DATA`, `COMPOUND_TAG`, and registry-backed variant/state enums) are
  intentionally excluded from `BuiltinSerializerKind` and require either Steps
  20/21 or an explicit `CustomEntitySerializerAdapter`.
- **NeoForge 21.1.248 serializer ID-space note**: `EntitySemanticCatalog` is
  explicitly host-attested; when wiring live NeoForge 21.1.248 registry sync
  later, note that vanilla `EntityDataSerializers` occupy the separate vanilla
  ID map below `CommonHooks.VANILLA_SERIALIZER_LIMIT`, while
  `neoforge:entity_data_serializers` syncs modded serializer entries above that
  offset.
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `49047854430` (commit
  `67762de0bf95ab0e998bc57fba07afd69d1d090a`; see
  `docs/validation-entities-hosted.md`). Tracker moves to
  **69/100; CANNOT JOIN.**
