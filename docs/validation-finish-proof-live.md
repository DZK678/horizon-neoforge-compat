# Live validation for `finish-proof` (`GOAL.md` Step 29 — 94/100 → 96/100)

- Criterion closed: `finish-proof` (`weight: 2`, `not_started` → `complete`)
- Overall progress after closing Step 29: **96/100** (`Ready to begin individual mod rewrites: NO` until Step 30 completes).
- `Isolated live interoperability and completion proof` reaches **10/10 (100.0%)**.
- `adapter-api` and `release-repro` (`GOAL.md` Step 30) unblock from `blocked` → `not_started`.
- **No unconditional unlock**: play entry is gated strictly behind all 4 installed baseline stock host modules (`config_files`, `data_maps`, `extensible_enums`, `feature_flags`), a passing `evaluate_task_graph`, and explicit `Profile::with_verified_play_gate()` (non-zero `pack_sha256`, exact `1.21.1` / `767` / `21.1.248`). Bare `Loader::finish_configuration()` and unverified `Profile::neoforge` still unconditionally refuse (`modded_play_boundary_not_implemented`).

## Exact versions and environment

- Minecraft: `1.21.1` (Java protocol `767`)
- NeoForge: `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`, ModLauncher `11.0.5+main.901c6ea8`)
- Server JDK: Eclipse Temurin `21.0.13.1+2-LTS`
- Rust toolchain: `rustc 1.97.0 (2d8144b78 2026-07-07)`
- Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`
- Base repo commit: `e232a57` (Step 28 `live-lifecycle`)
- Server isolation: `127.0.0.1:25565`, offline mode, `network-compression-threshold=256`, fresh superflat world, EULA accepted only inside the isolated server directory (nothing committed).

## Proven finish gating changes

- **Core crate** ([src/negotiation.rs](../src/negotiation.rs), [src/loader.rs](../src/loader.rs), [src/task_order.rs](../src/task_order.rs), [tests/task_order.rs](../tests/task_order.rs)):
  - Added `Negotiation::commit_play()` and crate-private `Loader::commit_play_after_verified_task_graph()`.
  - Bare `Loader::finish_configuration()` remains an unconditional refusal.
  - Replaced `ConfigurationTaskRunner::finish_configuration` refusal with proven gating (`finish_verified_inner`: requires active runner, all 4 stock host modules installed, `evaluate_task_graph` passing, and `commit_play_after_verified_task_graph`).
  - Added production `ConfigurationTaskRunner::finish_configuration_and_activate_plug`.
- **Horizon engine patch** ([integration/horizon-early-configuration.patch](../integration/horizon-early-configuration.patch), [integration/check.py](../integration/check.py)):
  - Promoted `PlugRoute`, `Profile::plug_route`, `Profile::with_plug_route`, and `Bridge::play_committed` from `#[cfg(test)]` to production.
  - Added `Profile::verified_play_gate` and `Profile::with_verified_play_gate()` (requires non-zero `pack_sha256` on the pinned `1.21.1`/`767`/`21.1.248` baseline). Unverified profiles still hit `Err(Failure("modded_play_boundary_not_implemented"))`.
  - Removed the non-test `unreachable!` and `#[cfg(test)]` guards in `net.rs` so verified production profiles transition into play and route negotiated mod channels via `PlugRoute` before generic passthrough.
  - Updated `integration/check.py` structural pins (`19/19` passed).
- **Companion bridge** ([integration/compat_bridge.rs](../integration/compat_bridge.rs), [integration/bridge_contract_tests.rs](../integration/bridge_contract_tests.rs)):
  - Added production `ProductionPlugRoute` (`TestPlugRoute` alias), per-epoch `Plug` support on `BaselineStockFactory` / `BaselineStockBridge`, and production `build_baseline_plug_engine_profile`.
  - Wired `.with_verified_play_gate()?` on `build_baseline_engine_profile` and `build_baseline_engine_profile_with_registrations`.

## Full verification on exact Step 29 source (retained in [integration/live-finish-proof-21.1.248.txt](../integration/live-finish-proof-21.1.248.txt))

- **Core crate**: `tests/task_order.rs` `33/33` (both default and `--features test-profile`).
- **Patch structure**: `integration/check.py` `19/19` (exact restoration after reverse application).
- **Engine suites**: `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (`14` ignored), `launcher_runtime_tests` `7/7`.
- **4-way TCP compression×encryption matrix**: `4/4` passed (`0.11s`, `0.01s`, `0.06s`, `0.01s`).
- **Stock NeoForge 21.1.248 (`mods/` empty, `network-compression-threshold=256`)**:
  - `live_step29_production_baseline_join_and_content` (`10.01s`, PASS): **production** `build_baseline_engine_profile` (no `with_test_only_play`), `HORIZON_WORLD_EXPECT=content`, `joined=true`, `chunks=9`, `unknown=0`, `decode_errors=0`, `task_ok=true`, `config=["neoforge-server.toml"]`.
  - All 5 Step 28 `live_lifecycle_*` proofs passed (`1.29s`, `0.14s`, `0.10s`, `0.26s`, `0.26s`).
  - Teardown: `java_after=0`, `listeners_after=`, `mods_after=0`.
- **Fixture NeoForge 21.1.248 (`horizon-loopback-echo-0.0.0.jar`, `d7f4bb8a...a2dc`, `network-compression-threshold=256`)**:
  - `live_step29_production_fixture_join_echo_and_content` (`4.07s`, PASS): **production** `build_baseline_plug_engine_profile` + `ProductionPlugRoute` (no `with_test_only_play`), `HORIZON_WORLD_EXPECT=content`, `joined=true`, `route_active=true`, `carried_sent=true`, `echo_sent=true`, `passthrough_echo=0`, `chunks=9`, `unknown=0`, `decode_errors=0`, server logged `HORIZON_LOOPBACK_ECHO ok counter=2 text=pong:ping` and disconnected with `"horizon loopback echo ok"`.
  - Teardown: `java_after=0`, `listeners_after=`, `mods_after=1`.
