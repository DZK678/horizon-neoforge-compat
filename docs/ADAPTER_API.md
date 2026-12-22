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

Any other Minecraft version, protocol number, or NeoForge version fails closed with `Error::Baseline`.

### Supported vs. Rejected Content Surfaces (`ContentSurface`)

`BaselineConstraints::require_supported(surface)` explicitly distinguishes implemented surfaces from out-of-scope surfaces:

- **Supported (`is_supported() == true`)**:
  - `ContentSurface::NeoForgeCustomPayload` — negotiated NeoForge configuration and play custom payloads (`neoforge:register` / `neoforge:network`, `c:version` / `c:register`, bounded `neoforge:split` reassembly).
  - `ContentSurface::BlocksAndBlockEntities` — block state, palette/chunk, and block-entity registry/protocol adapters.
  - `ContentSurface::ItemsAndComponents` — item IDs, component patches, ingredients, and data-component codecs.
  - `ContentSurface::EntitiesAndAttributes` — entity types, metadata/entity data, and attribute/modifier codecs.
  - `ContentSurface::RecipesTagsAndDataMaps` — recipe serializers, tag sync, and built-in registry data maps.
  - `ContentSurface::MenusAttachmentsAndCapabilities` — menu open/screen-data, data attachments, and capability contracts.
  - `ContentSurface::FluidsAndParticles` — fluid types/stacks and particle options.
- **Explicitly rejected (`is_supported() == false`, returns `Error::UnsupportedTask`)**:
  - `ContentSurface::JavaBytecodeOrMixins` — arbitrary Java `.jar` execution, JVM bytecode loading, or Mixin weaving.
  - `ContentSurface::ArbitraryModdedGuiOrRendering` — unported client GUI layouts, custom OpenGL/render-pipeline hooks, or shaders.
  - `ContentSurface::UnsupportedMinecraftVersion` — any version other than `1.21.1` / protocol `767` / NeoForge `21.1.248`.
  - `ContentSurface::DynamicRuntimeClassloading` — dynamic mod discovery or runtime classloading.

## Core Types and Lifecycle

1. **Registration (`AdapterFactory`, `AdapterBuilder`, `AdapterChannel`)**:
   - `AdapterFactory::create_epoch(epoch)` constructs a fresh per-connection, per-epoch `AdapterRegistrationSet`.
   - `AdapterBuilder::register(AdapterChannel)` validates each channel:
     - Phase must be `Phase::Configuration` or `Phase::Play`.
     - Namespace must not collide with `RESERVED_NAMESPACES` (`minecraft`, `neoforge`, `c`, `horizon`).
     - Channel `version` must be non-empty; `max_body` must be in `1..=MAX_ADAPTER_BODY` (`1 MiB`); duplicate `(phase, id)` entries are rejected; total channels per adapter are bounded by `MAX_ADAPTER_CHANNELS` (`64`).
   - Pass `reg_set.registrations()` into `ConfigurationTaskBundle::with_extra_registrations(...)` so the stock NeoForge handshake offers and negotiates the adapter's channels.
2. **Configuration Activation (`ActiveAdapterHost::activate_configuration`)**:
   - Requires `loader.state() == State::Configuring`, `epoch != 0`, and that every non-optional configuration channel was selected by the server in `neoforge:network`.
   - Invokes `ModAdapter::on_configuration_ready(&EpochContext)`.
   - `EpochContext` carries `epoch`, `connection_digest: [u8; 32]`, and the current `Phase`.
3. **Configuration Routing (`ActiveAdapterHost::receive_configuration`)**:
   - Routes only negotiated configuration channels; unnegotiated or unknown channels fail closed and poison the epoch (`Error::UnsupportedTask` / `Error::State`).
   - Enforces per-channel `max_body`, `MAX_REPLIES_PER_DELIVERY` (`16`), and `MAX_PENDING_BARRIERS` (`64`).
   - Returns `AdapterRouted::Delivered { replies, outcome }` where `outcome` is either `DeliveryOutcome::Complete` or `DeliveryOutcome::Pending(CompletionBarrierId)`.
4. **Async Completion Barriers (`AdapterOutbox::begin_barrier`, `ActiveAdapterHost::complete_barrier`)**:
   - An adapter that performs asynchronous/deferred configuration work calls `outbox.begin_barrier()` and returns `DeliveryOutcome::Pending(barrier_id)`.
   - `ActiveAdapterHost::enter_play(loader)` refuses to transition to Play while any barrier remains pending (`has_pending_barriers() == true`).
   - Calling `complete_barrier(id, Ok(replies))` resolves the barrier and validates/returns any deferred replies; `complete_barrier(id, Err(err))` records a sanitized diagnostic, poisons the epoch, and invokes `ModAdapter::on_reset(ResetReason::ProtocolError)`.
5. **Verified Play Entry (`ActiveAdapterHost::enter_play`)**:
   - Does **not** bypass `ConfigurationTaskRunner::finish_configuration`. Requires `loader.state() == State::Play` (which can only be reached through the proven Step 29 finish gate; bare `Loader::finish_configuration` remains an unconditional refusal).
   - Verifies that all pending configuration barriers are drained and that every non-optional play channel was negotiated.
   - Invokes `ModAdapter::on_play_enter(&EpochContext)`.
6. **Play Routing and Proactive Sends (`receive_play`, `send_negotiated`)**:
   - `receive_play(channel, body)` enforces play phase, channel negotiation, `max_body`, and reply budgets.
   - `send_negotiated(handle, body)` checks active phase, channel negotiation, direction (`ClientToServer` or `Bidirectional`), and `max_body`.
   - Sending on an unnegotiated optional channel returns `Err(Error::UnsupportedTask(...))` without poisoning the epoch; receiving a payload on an unnegotiated channel fails closed and poisons the epoch.
7. **Reset and Diagnostics (`reset`, `diagnostics`)**:
   - `reset(reason)` invokes `ModAdapter::on_reset(reason)` (`Reconfiguration`, `Disconnect`, `ProtocolError`, `Closed`), clears all pending barriers and negotiated tables, and marks the host inactive so stale handles cannot fire.
   - `diagnostics()` returns a bounded ring (`MAX_DIAGNOSTICS = 64`) of sanitized `AdapterDiagnostic` entries (detail truncated to `MAX_DIAGNOSTIC_DETAIL_LEN = 256` with control characters stripped — no secret or raw payload dumps).

## Automated Verification

`tests/adapter_api.rs` exercises all 7 contract surfaces:
- `baseline_and_content_surface_constraints_are_exact`
- `registration_validation_and_budgets_fail_closed`
- `bare_loader_cannot_enter_play_through_adapter_host`
- `end_to_end_config_and_play_routing_with_barrier_and_epoch_reset`
- `barrier_failure_and_handler_error_record_sanitized_diagnostics_and_reset`
- `unnegotiated_optional_channel_send_refuses_but_receive_poisons_epoch`
- `reply_and_barrier_budgets_are_enforced`

Run locally with:

```bash
cargo test --offline --locked --test adapter_api
```
