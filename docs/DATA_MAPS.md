# Registry data-map configuration and sync tasks — exact baseline only (`GOAL.md` step 15)

Targets MC 1.21.1 / protocol 767 / NeoForge 21.1.248.
`provenance/data-maps.json` pins exact source-file hashes in the verified
NeoForge source artifact (`b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`).
No upstream implementation is redistributed.

## Source audit

- **`KnownRegistryDataMapsPayload`** (`neoforge:known_registry_data_maps`):
  `configurationToClient`, optional, version `"1"`. Wire codec:
  `Map<ResourceKey<? extends Registry<?>>, List<KnownDataMap>>`, where each
  `KnownDataMap` is `(id: ResourceLocation, mandatory: bool)`.
- **`KnownRegistryDataMapsReplyPayload`** (`neoforge:known_registry_data_maps_reply`):
  `configurationToServer`, optional, version `"1"`. Wire codec:
  `Map<ResourceKey<? extends Registry<?>>, Collection<ResourceLocation>>`.
- **`RegistryDataMapSyncPayload`** (`neoforge:registry_data_map_sync`):
  `playToClient`, optional, version `"1"`. Wire codec:
  `registryKey: ResourceLocation`, followed by
  `Map<ResourceLocation, Map<ResourceKey<T>, String>>` where each value is UTF-8
  JSON produced by `dataMap.networkCodec()`.
- **Task (`ConfigurationInitialization` / `RegistryDataMapNegotiation`)**:
  always registered. If the client did not negotiate `neoforge:known_registry_data_maps`,
  the server disconnects if any data map has `mandatorySync == true`, otherwise
  finishes. When negotiated, the server sends every data map with
  `networkCodec() != null` and waits for `KnownRegistryDataMapsReplyPayload`
  (`RegistryManager.handleKnownDataMapsReply`).
- **Client handling (`ClientRegistryManager`)**:
  - `handleKnownDataMaps` computes the symmetric difference between local and
    remote mandatory `(registry, id)` sets. Any difference disconnects without
    replying. On exact mandatory equality, it replies with the client's known
    data map IDs grouped by registry.
  - `handleDataMapSync` replaces the registry's data maps on client sync and
    disconnects on failure.
- **Play-phase sync (`NeoForgeEventHandler.onDpSync`)**:
  sends `RegistryDataMapSyncPayload` during play only for registries and data
  maps declared in the client's `KnownRegistryDataMapsReplyPayload` that also
  have a `networkCodec()` on the server.
- **Stock NeoForge 21.1.248 built-in data maps (`NeoForgeDataMaps.java`)**:
  all 10 use `.synced(..., false)` (optional sync) with compact scalar
  `networkCodec`s:
  1. `minecraft:item` / `neoforge:compostables` — JSON float in `[0.0, 1.0]`
  2. `minecraft:item` / `neoforge:furnace_fuels` — JSON positive `i32` (`>= 1`)
  3. `minecraft:entity_type` / `neoforge:monster_room_mobs` — JSON non-negative `i32` (`>= 0`)
  4. `minecraft:block` / `neoforge:oxidizables` — JSON `ResourceLocation` string
  5. `minecraft:entity_type` / `neoforge:parrot_imitations` — JSON `ResourceLocation` string
  6. `minecraft:villager_profession` / `neoforge:raid_hero_gifts` — JSON `ResourceLocation` string
  7. `minecraft:block` / `neoforge:strippables` — JSON `ResourceLocation` string
  8. `minecraft:game_event` / `neoforge:vibration_frequencies` — JSON integer in `1..=15`
  9. `minecraft:worldgen/biome` / `neoforge:villager_types` — JSON `ResourceLocation` string
  10. `minecraft:block` / `neoforge:waxables` — JSON `ResourceLocation` string

## Local stricter safety policy (`src/data_maps.rs`)

- **`"None mandatory on stock"` does not close this task**: there is no default
  or empty host inventory. `BuiltinDataMapCapabilities::new()` defaults to
  empty (enforces none), and a host must explicitly attest every data map it
  semantically implements before advertising it.
- **Bounded wire & epoch budgets**: single payload capped at `MAX_BODY` (32,767
  bytes, matching `src/codec.rs`), with explicit caps on registries
  (`MAX_REGISTRIES = 64`), maps per registry (`MAX_DATA_MAPS_PER_REGISTRY = 128`),
  total known/reply maps (`MAX_TOTAL_DATA_MAPS = 512`), synced entries per map
  (`MAX_SYNC_ENTRIES_PER_MAP = 1,024`), total synced entries per payload
  (`MAX_SYNC_TOTAL_ENTRIES = 2,048`), JSON value length (`MAX_JSON_VALUE_BYTES = 4,096`),
  and per-epoch aggregate sync limits (`DataMapSyncLimits`) using checked arithmetic.
  - **Known limit for Step 18+ / modpacks**: `MAX_BODY` (32,767 bytes) fits small
    negotiation and sync payloads, whereas play-phase `neoforge:registry_data_map_sync`
    for large registries (e.g., all `compostables` or modpack items) can exceed
    32 KB via `neoforge:split`. Raising this cap belongs with split-aware wiring
    in Step 18+.
- **Strict wire validation**: non-canonical booleans (anything other than `0` or
  `1`), duplicate registry keys, duplicate data-map IDs, duplicate synced entry
  keys, empty JSON values, truncation, and trailing bytes fail closed.
- **Negotiation & atomic play-phase sync**:
  - `DataMapTask::receive_known` runs once in `AwaitKnown`, checks exact
    symmetric mandatory equality (`our_mandatory == their_mandatory`), records
    the negotiated `(registry, id)` intersection via `DataMapHost::record_negotiated`,
    and emits the exact `KnownRegistryDataMapsReplyPayload` body only on success.
  - `DataMapTask::receive_sync` runs only in `Negotiated`, rejects any
    unnegotiated registry or data map (including an empty sync payload targeting
    an unnegotiated registry), validates every entry via
    `DataMapHost::validate_entry` before calling
    `DataMapHost::commit_registry_atomically`, and poisons the task without
    partial publication on any error or unwinding panic.
  - `DataMapTask::close` is idempotent (calling `DataMapHost::clear_epoch` at
    most once) and leaves `Closed` terminal.

## Scope and limits

- Standalone task module only (`src/data_maps.rs`, `tests/data_maps.rs`,
  `provenance/data-maps.json`, `docs/DATA_MAPS.md`, and `pub mod data_maps;` in
  `src/lib.rs`). Does **not** modify `Loader`, the ordered owner, the Horizon
  patch, or either production finish refusal; wiring into the full task graph
  belongs to `GOAL.md` step 18 (`task-order`).
- Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `48958436817` (commit `0937b8bec6b33eb6697fecd4716f3a33c7609cbf`;
  see `docs/validation-data-maps-hosted.md`). Tracker moves to **54/100;
  CANNOT JOIN.**
