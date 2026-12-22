# Baseline configuration task ordering and reconnect lifecycle — exact baseline only (`GOAL.md` step 18)

Targets MC 1.21.1 / protocol 767 / NeoForge 21.1.248.
`provenance/stock-configuration-21.1.248.json` pins the exact server task order
and source-file hashes in the verified NeoForge 21.1.248 artifacts. No upstream
implementation is redistributed.

## Pinned baseline task graph (`ConfigurationTaskId::BASELINE_ORDER`)

After the modded query/setup exchange (`neoforge:register` → `neoforge:network`)
completes and establishes `ConnectionType.NEOFORGE`, the server executes
loader-owned configuration tasks in this exact monotonic order:

1. **`neoforge:sync_registries`** (`SyncRegistries`): gated on all three
   frozen-registry channels (`neoforge:frozen_registry_sync_start`,
   `neoforge:frozen_registry`, `neoforge:frozen_registry_sync_completed`).
   Multi-packet (`start` → `0..N` snapshots → `completed` unit ack).
2. **`neoforge:common_version`** (`CommonVersionTask`): builtin `c:version`
   (version 1 reply).
3. **`neoforge:common_register`** (`CommonRegisterTask`): builtin `c:register`
   (v1/play reply; requires `CommonVersionTask` first).
4. **`neoforge:sync_config`** (`SyncConfig`): gated on `neoforge:config_file`.
   `0..N` config payloads; **no client acknowledgment channel**.
5. **`neoforge:registry_data_map_negotiation`** (`RegistryDataMapNegotiation`):
   gated on `neoforge:known_registry_data_maps` / `neoforge:known_registry_data_maps_reply`.
6. **`neoforge:check_extensible_enums`** (`CheckExtensibleEnums`): gated on
   `neoforge:extensible_enum_data` / `neoforge:extensible_enum_ack`.
7. **`neoforge:check_feature_flags`** (`CheckFeatureFlags`): gated on
   `neoforge:feature_flags` / `neoforge:feature_flags_ack`.

## Local stricter safety policy (`src/task_order.rs`)

- **No default or invented host inventories**: `ConfigurationTaskBundle::new()`
  starts empty and offers zero task channels. Only explicitly installed
  host-backed tasks (`RegistrySync`, `ConfigFileTask`, `DataMapTask`,
  `HostExtensibleEnumTask`, `HostFlagTask`) register their exact channels.
  Uninstalled or unnegotiated task payloads fail closed without acknowledgment.
- **Atomic channel-group setup**: multi-channel tasks (`SyncRegistries` trio,
  `DataMap` pair, `ExtensibleEnum` pair, `FeatureFlag` pair) must be selected
  together or omitted together in `neoforge:network`. Half-selected groups fail
  setup atomically. Tasks marked required in `TaskGraphPolicy::required_tasks`
  must be installed and negotiated.
- **Strict monotonic ordering & no interleaving**:
  - Tasks arriving before `neoforge:network`, backward stage jumps, duplicate
    deliveries, tasks interleaved during an in-progress `SyncRegistries`,
    half-done common tasks (`c:version` without `c:register`), and skipped
    earlier negotiated tasks all fail closed and poison the epoch.
  - Because `SyncConfig` has no end-of-task sentinel or client ack, staged
    config files commit atomically after wire validation of a later stage
    succeeds and intentionally *before* that later stage's host handler
    executes (or on `commit_pending_configs` / `evaluate_task_graph`), so a
    failed `SyncConfig` commit never invokes later-stage hosts and any
    subsequent later-stage host failure/panic revokes the epoch via
    `ConfigFileHost::clear_epoch`. Late `config_file` deliveries after commit
    are rejected.
  - Both common tasks (`c:version` and `c:register`) may be omitted together
    when `ping(0)` beats `minecraft:register` unless marked required by policy.
  - Custom `extra_registrations` configuration channels are blocked while an
    active multi-packet or paired loader task (`SyncRegistries`,
    `CommonRegister`) is in progress, advance `task_timeout_ms` within
    `epoch_lifetime_ms`, and are otherwise unconstrained relative to baseline
    task stages (and never implicitly commit `SyncConfig`).
- **Deterministic deadlines & clock monotonicity (`TaskOrderDeadlines`)**:
  - `epoch_lifetime_ms` (default 30 s, hard ceiling 300 s) is an absolute
    deadline from epoch start; steady task progress and control packets
    (`minecraft:register`, `minecraft:unregister`) never extend it.
  - `task_timeout_ms` (default 15 s, `<= epoch_lifetime_ms`) bounds inactivity
    waiting for the next protocol step or completion of an active multi-packet
    task; control packets never reset it.
  - Idle `poll_deadlines(now_ms)` enforces both deadlines without needing an
    incoming packet; clock rollback (`now_ms < last_now_ms`) fails closed.
- **Panic-safe atomic teardown & zero silent acks**:
  - Every error, timeout, setup failure, host callback panic, or transport
    `on_outbound_send_failed()` poisons the epoch, closes/revokes every
    installed host-backed task (`clear_epoch` / `clear_flag_epoch` at most
    once for `ConfigFileTask`, `DataMapTask`, `HostExtensibleEnumTask`, and
    `HostFlagTask`), poisons `RegistrySync` to drop any uncommitted staged
    snapshots (note: `RegistrySyncHost` has no `clear_epoch` hook, matching
    `src/registry_sync.rs`, so any already-committed registry host state is
    owned by the host), revokes `Loader` channel and split grants, and emits
    zero outbound acknowledgments.
- **Monotonic reconnect & reconfiguration lifecycle (`TaskOrderLifecycle`)**:
  - Allocates strictly monotonic non-zero epoch IDs (`1, 2, 3, ...`), refuses
    overlapping active epochs, and guarantees `reconnect()` closes and revokes
    the previous epoch before constructing a fresh epoch with zero leaked
    state, grants, or diagnostics. Every installed task's epoch must match the
    runner's epoch.

## Scope and limits

- Core orchestration module (`src/task_order.rs`, `tests/task_order.rs`,
  `docs/TASK_ORDER.md`), additive helpers in `src/loader.rs` and
  `src/registry_sync.rs`, and `pub mod task_order;` in `src/lib.rs`.
- Both production finish refusals (`Loader::finish_configuration` and
  `ConfigurationTaskRunner::finish_configuration`, plus the Horizon engine
  latch) and all default opt-outs (`Loader::new`, companion factory) remain
  completely unchanged. `evaluate_task_graph` returns task-local evidence only,
  never permission to enter play.
- Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `48981374910` (commit `9a524a527a51e9299822db2df7a8ae376088206a`;
  see `docs/validation-task-order-hosted.md`). Tracker moves to **62/100;
  CANNOT JOIN.**
