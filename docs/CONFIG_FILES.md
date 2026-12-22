# Config-file configuration task — exact baseline only (`GOAL.md` step 14)

Targets MC 1.21.1 / protocol 767 / NeoForge 21.1.248.
`provenance/config-files.json` pins exact source-file hashes in the verified
NeoForge source artifact (`b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`).
No upstream implementation is redistributed.

## Source audit

- **`ConfigFilePayload`** (`neoforge:config_file`): `ByteBufCodecs.STRING_UTF8`
  (`fileName`, VarInt byte length + UTF-8 bytes) followed by
  `NeoForgeStreamCodecs.UNBOUNDED_BYTE_ARRAY` (`contents`, VarInt byte length +
  raw bytes).
- **Registration (`NetworkInitialization`)**: `configurationToClient`, optional,
  version `"1"`. There is **no** serverbound acknowledgment channel.
- **Task (`ConfigurationInitialization` / `SyncConfig`)**: queued only when
  `listener.hasChannel(ConfigFilePayload.TYPE)` is true. `SyncConfig.run` sends
  one `ConfigFilePayload` per `ModConfig.Type.SERVER` config and immediately
  calls `listener().finishCurrentTask(type())`.
- **Client handling (`ClientPayloadHandler` / `ConfigSync`)**: applies synced
  bytes only when `!Minecraft.getInstance().isLocalServer()` and `fileName` is
  registered in `ModConfigs.getFileMap()`.
- **Stock server config (`NeoForgeConfig.Server`, `neoforge-server.toml`)**:
  five top-level keys (`removeErroringBlockEntities`, `removeErroringEntities`,
  `fullBoundingBoxLadders`, `permissionHandler`, `advertiseDedicatedServerToLan`).
  - `fullBoundingBoxLadders` changes client ladder collision behavior when `true`
    and is gated by `NeoForgeServerConfigCapabilities::supports_full_bounding_box_ladders`.
  - Upstream NeoForge's `Level.java.patch` (`guardEntityTick`) and
    `LevelChunk.java.patch` (`BoundTickingBlockEntity.tick`) also read
    `removeErroringEntities` and `removeErroringBlockEntities` in shared
    client/server tick code; Horizon intentionally treats those Java
    crash-recovery flags as non-blocking rather than gating connection on them.

## Local stricter safety policy (`src/config_files.rs`)

- **Bounded wire & epoch budgets**: single payload capped at `MAX_BODY` (32,767
  bytes, matching `src/codec.rs`), `file_name` capped at `MAX_FILE_NAME` (256
  bytes), epoch file count capped at `MAX_CONFIG_FILES` (64), and per-file,
  total wire, and total content bytes independently bounded by `ConfigFileLimits`
  (`max_total_wire_bytes` and `max_total_content_bytes` are trusted host policy,
  matching `SyncLimits`, with checked arithmetic everywhere). Truncation,
  trailing bytes, negative/overflow VarInts, and path traversal/control
  characters fail closed.
  - **Known limit for Step 18+ / modpacks**: `MAX_BODY` (32,767 bytes) is ample
    for stock `neoforge-server.toml` (~1.2 KB), but `neoforge:config_file` is
    clientbound (`ClientboundCustomPayloadPacket` allows 1 MiB, or up to 8 MiB
    via `neoforge:split`), and large modpack server configs (e.g., Create's
    `*-server.toml`) may exceed 32 KB. Raising this cap belongs with split-aware
    wiring in Step 18+.
- **Known names only**: unlike upstream's silent ignore of unknown filenames,
  any config file not explicitly declared in `ConfigFileHost::known_files`
  terminates and poisons the epoch.
- **Refuse unenforceable semantics**: `ConfigFileHost::validate_config` must
  parse and verify every setting before staging. `NeoForgeServerConfig::parse_toml`
  and `NeoForgeServerConfig::enforce` strip an optional leading UTF-8 BOM,
  accept both basic (`"..."`) and literal (`'...'`) TOML strings, bound/validate
  keys without reflecting untrusted keys in error messages, and reject unknown
  keys, duplicate keys, TOML sections, malformed values, and
  `fullBoundingBoxLadders = true` unless the host explicitly attests
  `supports_full_bounding_box_ladders = true`.
- **No client ack, atomic commit, and epoch cleanup**: `ConfigSyncOutcome::ack_channel()`
  is always `None`. Validated configs are staged and published atomically via
  `ConfigFileHost::commit_atomically`; any validation/commit error or unwinding
  panic poisons the task and discards staged configs without partial publication.
  `ConfigFileTask::close` is idempotent (calling `ConfigFileHost::clear_epoch`
  at most once) and leaves `Closed` terminal. `ConnectionLocality::LocalIntegrated`
  fails closed in both `receive` and `commit_for_epoch`.

## Scope and limits

- Standalone task module only (`src/config_files.rs`, `tests/config_files.rs`,
  `provenance/config-files.json`, `docs/CONFIG_FILES.md`, and `pub mod config_files;`
  in `src/lib.rs`). Does **not** modify `Loader`, the ordered owner, the Horizon
  patch, or either production finish refusal; wiring into the full task graph
  belongs to `GOAL.md` step 18 (`task-order`).
- Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `48906740172` (commit `93f4c1662bbdca7aef023b0feb35bd773fe47c1e`;
  see `docs/validation-config-files-hosted.md`). Tracker moves to **51/100;
  CANNOT JOIN.**
