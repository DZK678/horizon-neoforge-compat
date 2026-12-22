# Reusable Mod-Adapter API (`adapter-api`)

`src/adapter.rs` defines the stable, reusable extension contract (`ADAPTER_CONTRACT_VERSION = 1`) for building separate Rust mod-rewrite crates against the pinned Horizon NeoForge compatibility layer without modifying core protocol code or weakening any production finish gate.

## Exact Supported Baseline and Content Constraints

`BaselineConstraints` enforces the pinned target at runtime (`BaselineConstraints::verify_target(MINECRAFT, PROTOCOL, NEOFORGE)`):

| Dimension | Supported / Pinned Value |
|---|---|
| Minecraft | `1.21.1` (`MINECRAFT`) |
| Java protocol | `767` (`PROTOCOL`) |
| NeoForge | `21.1.248` (`NEOFORGE`) |
| Upstream Horizon pin | `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (`HORIZON_PIN`) |
| Contract version | `1` (`ADAPTER_CONTRACT_VERSION`) |

Any other Minecraft version, protocol number, or NeoForge version fails closed with `Error::UnsupportedBaseline`.

### Supported vs. Rejected Content Surfaces (`ContentSurface`)

`BaselineConstraints::require_supported(surface)` explicitly distinguishes implemented surfaces from out-of-scope surfaces:

- **Supported (`is_supported() == true`)**:
  - `ContentSurface::NeoForgeCustomPayload` — negotiated NeoForge configuration and play `CustomPacketPayload` channels (`neoforge:register` / `neoforge:network`, `c:version` / `c:register`).
  - `ContentSurface::NeoForgeSplitOptIn` — optional `neoforge:split` transport when explicitly opted in and negotiated.
  - `ContentSurface::StockConfigurationTasks` — stock NeoForge 21.1.248 configuration tasks (`sync_config`, `data_maps`, `enums`, `feature_flags`).
  - `ContentSurface::ItemsAndComponents` — bidirectional semantic translation for items and data components.
  - `ContentSurface::BlocksStatesChunks` — bidirectional semantic translation for blocks, block states, chunks, and palettes.
  - `ContentSurface::EntitiesAndSerializers` — bidirectional semantic translation for entities and metadata serializers.
  - `ContentSurface::RecipesTagsMenus` — recipes, tags, menus, particles, and remaining audited content surfaces.
  - `ContentSurface::ResourceSemantics` — known-pack and datapack resource semantic parity.
- **Explicitly rejected (`is_supported() == false`, returns `Error::UnsupportedTask`)**:
  - `ContentSurface::FabricSinytraNetworking` — Fabric `ClientPlayNetworking` / `ServerPlayNetworking` via Sinytra Connector (outside the NeoForge plug).
  - `ContentSurface::SimpleVoiceChatUdp` — Simple Voice Chat UDP voice transport (outside the game custom-payload plug).
  - `ContentSurface::CustomConfigurationTasks` — custom mod `IConfigurationTask` handlers (deferred / outside the plug).
  - `ContentSurface::ServerSideHelperMod` — server-side helper mod installation (explicitly forbidden by `GOAL.md`).
  - `ContentSurface::OtherNeoForgeVersions` — non-21.1.248 NeoForge builds or wildcard `21.1.x` compatibility claims.
  - `ContentSurface::VanillaFallback` — silent fallback to vanilla protocol when a NeoForge profile fails.

## Core Types and Lifecycle

1. **Registration (`AdapterFactory`, `AdapterBuilder`, `AdapterChannel`)**:
   - `AdapterFactory::create_epoch(epoch)` constructs a fresh per-connection, per-epoch `AdapterRegistrationSet`.
   - `AdapterBuilder::register(AdapterChannel)` validates each channel:
     - Phase must be `Phase::Configuration` or `Phase::Play`.
     - Namespace must not collide with `RESERVED_NAMESPACES` (`minecraft`, `neoforge`, `c`, `horizon`).
     - Channel `version` must be non-empty; `max_body` must be in `1..=MAX_ADAPTER_BODY` (`MAX_BODY` = `32,767` bytes, vanilla serverbound custom-payload limit in `src/codec.rs`); duplicate `(phase, id)` entries are rejected; total channels per adapter are bounded by `MAX_ADAPTER_CHANNELS` (`64`).
   - Pass `reg_set.registrations()` into `ConfigurationTaskBundle::with_extra_registrations(...)` so the stock NeoForge handshake offers and negotiates the adapter's channels.
2. **Configuration Activation (`ActiveAdapterHost::activate_configuration`)**:
   - Requires `loader.state() == State::Configuring`, `epoch != 0`, non-zero `pack_sha256`, and that every non-optional configuration channel was selected by the server in `neoforge:network`.
   - Binds the host to the specific `Loader` instance (`loader.instance_id()`) and assigns a globally unique host instance ID.
   - Invokes `ModAdapter::on_configuration_ready(&EpochContext)`.
   - `EpochContext` carries `epoch`, `phase`, `pack_sha256: [u8; 32]`, and negotiated channel queries (`is_negotiated`, `negotiated_count`).
3. **Configuration Routing (`ActiveAdapterHost::receive_configuration`)**:
   - Requires `&mut ConfigurationTaskRunner` (matching the `Loader` instance bound at `activate_configuration`) and `now_ms`.
   - Non-adapter channels return `AdapterRouted::NotAdapter` without modifying or poisoning `runner`.
   - For adapter-owned channels, `ConfigurationTaskRunner` admits the payload first—enforcing active stock-task ordering (rejecting interleaving during `SyncRegistries` or `CommonRegister`), epoch/task deadlines, and `Loader`'s cumulative `MAX_EPOCH_MESSAGES` / `MAX_EPOCH_BODY_BYTES` budgets—before invoking the adapter callback.
   - Enforces negotiated channel membership, direction, per-channel `max_body`, `MAX_REPLIES_PER_DELIVERY` (`16`), and `MAX_PENDING_BARRIERS` (`64`). Any admission failure, adapter error, or adapter callback panic (even if caught by the caller) fails closed on both the adapter host and `runner`.
   - Returns `AdapterRouted::Delivered { replies, outcome }` where `outcome` is either `DeliveryOutcome::Complete` or `DeliveryOutcome::Pending(CompletionBarrierId)`.
4. **Async Completion Barriers (`AdapterOutbox::begin_barrier`, `complete_configuration_barrier`, `complete_play_barrier`)**:
   - An adapter that performs asynchronous/deferred configuration work calls `outbox.begin_barrier()` and returns `DeliveryOutcome::Pending(barrier_id)`.
   - Each `CompletionBarrierId` is scoped to the allocating `ActiveAdapterHost` instance so a stale completion from an earlier or sibling host is rejected (`Error::Missing`) without consuming or poisoning a replacement host's pending barriers.
   - `ActiveAdapterHost::complete_configuration_barrier(&mut runner, id, outcome)` requires the bound `ConfigurationTaskRunner` to still be in `Configuring` (refusing to emit configuration replies after `Loader` commits `Play`) and poisons both the adapter host and `runner` on any barrier failure or invalid deferred reply, invoking `ModAdapter::on_reset(ResetReason::BarrierFailed)`.
   - `ActiveAdapterHost::enter_play(loader)` refuses to transition to Play while any barrier remains pending (`pending_barriers() > 0`); play-phase barriers resolve through `complete_play_barrier(id, outcome)`.
5. **Verified Play Entry (`ActiveAdapterHost::enter_play`)**:
   - Does **not** bypass `ConfigurationTaskRunner::finish_configuration`. Requires the **same** `Loader` instance bound at `activate_configuration` AND a verified production `State::Play` transition (produced only by `ConfigurationTaskRunner::finish_configuration` / `Loader::commit_play_after_verified_task_graph`; bare `Loader::finish_configuration` and `test-profile` finishes cannot satisfy `enter_play`).
   - Verifies that all pending configuration barriers are drained and that every non-optional play channel was negotiated.
   - Invokes `ModAdapter::on_play_enter(&EpochContext)`.
6. **Play Routing and Proactive Sends (`receive_play`, `send_negotiated`)**:
   - `receive_play(channel, body)` enforces play phase, channel negotiation, `max_body`, and reply budgets.
   - `send_negotiated(handle, body)` checks active phase, channel negotiation, direction (`Serverbound` or `Bidirectional`), and `max_body`.
   - Sending on an unnegotiated optional channel returns `Err(Error::UnsupportedTask(...))` without poisoning the epoch; receiving a payload on an unnegotiated channel fails closed and poisons the epoch.
7. **Reset and Diagnostics (`reset`, `diagnostics`)**:
   - `reset(reason)` invokes `ModAdapter::on_reset(reason)` (`Reconfiguration`, `Disconnect`, `Timeout`, `ProtocolError`, `BarrierFailed`, `HostClosed`), clears all pending barriers and negotiated tables, and marks the host inactive so stale handles cannot fire.
   - `diagnostics()` returns a bounded log (`MAX_DIAGNOSTICS = 64`) of `AdapterDiagnostic` entries. `ActiveAdapterHost` strips ASCII/Unicode control characters and truncates `detail` to `MAX_DIAGNOSTIC_DETAIL_LEN = 256` bytes; adapters and external diagnostic exporters remain responsible for redacting secrets or peer-supplied payload text from error strings.

## Automated Verification

`tests/adapter_api.rs` exercises all contract surfaces:
- `baseline_and_content_surface_constraints_are_exact`
- `registration_validation_and_budgets_fail_closed`
- `bare_loader_cannot_enter_play_through_adapter_host`
- `end_to_end_config_and_play_routing_with_barrier_and_epoch_reset`
- `barrier_failure_and_handler_error_record_sanitized_diagnostics_and_reset`
- `unnegotiated_optional_channel_send_refuses_but_receive_poisons_epoch`
- `reply_and_barrier_budgets_are_enforced`
- `enter_play_rejects_different_loader_instance`
- `cross_host_barrier_id_cannot_consume_replacement_host_barrier`
- `configuration_routing_rejects_interleaving_during_active_stock_task`
- `configuration_routing_enforces_loader_cumulative_epoch_budget_and_runner_binding`
- `configuration_barrier_refuses_after_play_commit_and_unowned_channel_skips_runner_check`

Run locally with:

```bash
cargo test --offline --locked --test adapter_api
```
