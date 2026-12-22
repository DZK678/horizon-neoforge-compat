# Scope & Rewrite-Readiness Review (`scope-review`)

This document records the final Step 30 readiness review for `horizon-neoforge-compat` at the pinned NeoForge `21.1.248` / Minecraft `1.21.1` (protocol `767`) baseline.

## 1. Acceptance Evidence Audit (Steps 1–30, 100 / 100 Points)

All 30 checklist items in `progress/compatibility.json` are backed by retained, reproducible code, tests, fixtures, and validation logs:

- **Phase 1 — Foundation & Protocol Baseline (Steps 1–7)**:
  - Pinned NeoForge `21.1.248` provenance (`provenance/`), wire codec (`src/codec.rs`), `c:version`/`c:register` common handshake (`src/common.rs`), `neoforge:register`/`neoforge:network` modded negotiation (`src/modded.rs`, `src/negotiation.rs`), bounded `neoforge:split` reassembly (`src/split.rs`), and deterministic fixtures (`fixtures/`).
- **Phase 2 — Core NeoForge Configuration & Sync (Steps 8–16)**:
  - Frozen registry sync & atomic bidirectional `RegistryMap` (`src/registry.rs`, `src/registry_sync.rs`), server config files (`src/config_files.rs`), built-in registry data maps (`src/data_maps.rs`), extensible enums (`src/extensible_enums.rs`), feature flags (`src/feature_flags.rs`), stock configuration task-graph ordering (`src/task_order.rs`), and bounded connection/reconfigure lifecycle (`src/loader.rs`, `src/extension.rs`, `src/plug.rs`).
- **Phase 3 — Content Extension & Gameplay Protocol Surfaces (Steps 17–25)**:
  - Modded custom payload routing (`src/mod_channel.rs`), block/block-entity and chunk/palette surfaces (`src/blocks.rs`, `src/block_entities.rs`, `src/chunks.rs`), items/components/ingredients (`src/items.rs`, `src/ingredients.rs`), entities/attributes (`src/entities.rs`, `src/attributes.rs`), recipes/tags (`src/recipes_tags.rs`), menus/attachments/capabilities (`src/menus.rs`, `src/attachments.rs`, `src/capabilities.rs`), fluids/particles (`src/fluids_particles.rs`), and modpack protocol audit (`docs/MODPACK_PROTOCOL_AUDIT.md`).
- **Phase 4 — Horizon Engine Integration, Live Proof & Rewrite Readiness (Steps 26–30)**:
  - Horizon bridge & patch (`integration/compat_bridge.rs`, `integration/horizon-early-configuration.patch`), launcher opt-in profile (`src/launcher.rs`, `docs/LAUNCHER.md`), hosted full-engine CI (`integration/hosted-50815126506-full-check.txt`, [Actions run #50815126506](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50815126506)), live NeoForge `21.1.248` finish-proof (`docs/validation-finish-proof-live.md`, `integration/live-finish-proof-21.1.248.txt`), reusable adapter API (`src/adapter.rs`, `tests/adapter_api.rs`, `docs/ADAPTER_API.md`), minimal fixture/example (`examples/minimal_adapter.rs`, `tests/fixture_example.rs`, `docs/FIXTURE_EXAMPLE.md`), and isolated reproduction guide (`docs/RELEASE_REPRO.md`).

## 2. Supported Baseline vs. Explicit Exclusions

### Supported
- Minecraft `1.21.1` (Java protocol `767`) on NeoForge `21.1.248` against upstream Horizon commit `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.
- Vanilla-safe opt-in profile selection; production finish gate requiring all 4 stock host modules and verified task-graph completion; fail-closed negotiation, split reassembly, barrier draining, and epoch reset.
- Separate Rust mod-rewrite crates built on `horizon_neoforge_compat::adapter` (`ADAPTER_CONTRACT_VERSION = 1`).

### Explicit Exclusions (No Universal 70-Mod Claim)
- **No universal 70-mod compatibility claim**: Passing the Step 30 readiness gate does **not** mean all ~70 mods in any target modpack work out of the box or have been rewritten. Each mod requires its own separate crate, protocol/content audit, and verification.
- **No JVM bytecode, JAR loading, or Mixin execution**: Horizon is a native Rust client; Java mods cannot be loaded directly.
- **No unported arbitrary modded GUIs, shaders, or custom OpenGL/render-pipeline hooks**.
- **No other Minecraft or NeoForge versions** (e.g., 1.20.x, 1.21.4+, Fabric, Forge).
- **No proprietary Minecraft/NeoForge assets or credentials** are redistributed in this repository.

## 3. Known Non-Blocking Follow-Ups

- **[Issue #50](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/issues/50)**: Refresh `integration/live-lifecycle-21.1.248.txt` (and `integration/live-finish-proof-21.1.248.txt`) on the next live NeoForge `21.1.248` server run so the malformed-payload log reflects PR #49's post-setup injection timing.
- **[Issue #36](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/issues/36)**: Refactor `src/recipes_tags.rs` and `tests/recipes_tags.rs` into submodules for maintainability.

## 4. Licensing Boundaries & Per-Mod Legal/Technical Gate

Before starting any individual mod rewrite in a **separate repository/crate**, verify:

1. **License compatibility (`THIRD_PARTY_NOTICES.md`)**:
   - Core crate (`src/`, `tests/`, `examples/`, `progress/`): MIT.
   - Horizon integration patch (`integration/`): LGPL-3.0-or-later (`integration/NOTICE.md`).
   - Upstream NeoForge reference (audit-only, not vendored): LGPL-2.1-only.
   - Restricted-license references (e.g., Sable under PolyForm Shield 1.0.0): no source copied; separate legal review required before any interaction.
2. **Per-mod checklist**:
   - Record the target mod's exact upstream repository, release version for MC `1.21.1` / NeoForge `21.1.248`, and license (clean-room protocol/behavior spec vs. compatible copyleft/permissive port).
   - Audit every custom payload channel, registry/data-map/attachment/menu surface, and client rendering requirement against `ContentSurface` in `src/adapter.rs`.
   - Keep the mod rewrite in its **own separate crate** depending on `horizon-neoforge-compat` — do not merge individual mod implementations into this base compatibility repository.

## 5. Readiness Decision

**Status: READY to start separate Rust mod-rewrite projects against the pinned Minecraft `1.21.1` / protocol `767` / NeoForge `21.1.248` baseline**, subject to per-mod source, license, and version review and the explicit exclusions above.
