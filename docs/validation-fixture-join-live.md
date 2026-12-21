# Live validation for `fixture-join` (`GOAL.md` Step 27 — 89/100 → 92/100)

- Criterion closed: `fixture-join` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing Step 27: **92/100 (`CANNOT JOIN`)**
- `Isolated live interoperability and completion proof` moves to **6/10 (60.0%)**.
- `live-lifecycle` (`GOAL.md` Step 28) remains `not_started`; `finish-proof` (`GOAL.md` Step 29) remains `blocked` pending `live-lifecycle`.
- **Both production finish refusals remain intact** (`Loader::finish_configuration` / `ConfigurationTaskRunner::finish_configuration` and `Endpoint::finish` `modded_play_boundary_not_implemented`); production finish removal is strictly Step 29.

## Exact versions and environment

- Minecraft: `1.21.1` (Java protocol `767`)
- NeoForge: `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`, ModLauncher `11.0.5+main.901c6ea8`)
- Server JDK: Eclipse Temurin `21.0.13.1+2-LTS`
- Rust toolchain: `rustc 1.97.0 (2d8144b78 2026-07-07)`
- Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`
- Base repo commit: `009683d47a37418c33b5292b72ca512796fc1f2a`
- Fixture mod: `tests/loopback/echo_mod` (`horizon-loopback-echo-0.0.0.jar`, unmodified, reproducible SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc`, offline codec check passed). No helper mod.
- Server isolation: `127.0.0.1:25565`, offline mode, fresh superflat world, EULA accepted only inside the isolated server directory (nothing committed).

## What changed

- **`src/loader.rs`**: Added `#[cfg(feature = "test-profile")] pub(crate) fn finish_test_profile_after_task_graph(&mut self) -> Result<()>`. Both `finish_configuration` and `finish_test_profile_configuration` are unchanged.
- **`src/task_order.rs`**: Added `#[cfg(feature = "test-profile")] pub fn finish_test_profile_and_activate_plug(&mut self, plug: Plug, now_ms: u64) -> Result<(TaskGraphSummary, ActivePlug)>` which evaluates the full task graph, transitions via the test-profile gate, and activates the plug (poisoning on failure). `ConfigurationTaskRunner::finish_configuration` is unchanged.
- **`tests/task_order.rs`**: Added 3 unit tests covering negotiated plug activation after stock tasks, refusal when the task graph is incomplete or a required plug channel was not selected, and production finish refusal with completed tasks + plug registrations (`33/33` passed).
- **`integration/compat_bridge.rs`**:
  - Added `clone_registration`, `extra_registrations` on `BaselineStockFactory` / `BaselineStockBridge::spawn` / `build_baseline_runner`, and production `build_baseline_engine_profile_with_registrations` (retaining both finish refusals).
  - Added `TestPlugRoute::send`, `example_mod::deferred_plug`, `#[cfg(test)] BaselineFixtureLiveTestFactory`, and `#[cfg(test)] build_baseline_fixture_live_test_profile` (activating the plug only after `finish_test_profile_and_activate_plug` and `Bridge::play_committed`).
- **`integration/bridge_contract_tests.rs`**: Added `baseline_fixture_production_profile_offers_mod_channel_and_keeps_finish_refusal` and `baseline_fixture_live_test_profile_completes_real_tasks_and_activates_plug_on_commit` (`41/41` passed).
- **`integration/check_full.py`**: Raised `neoforge_compat_bridge::tests::` minimum from `39` to `41`.
- **`integration/horizon-early-configuration.patch`**: Added ignored live tests `live_fixture_production_configuration_and_finish_refusal`, `live_fixture_join_full_config_and_echo_round_trip`, and `live_fixture_bidirectional_content_round_trip_with_mod_loaded`.

## Selected suites & live proofs (retained in [integration/live-fixture-join-21.1.248.txt](../integration/live-fixture-join-21.1.248.txt))

- Core crate: `cargo test --all-targets` and `cargo test --features test-profile --all-targets` passed (including `tests/task_order.rs` `33/33`).
- Patch structure: `integration/check.py` passed (`19/19`, clean apply/reverse/duplicate refusal).
- Engine suites: `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (`7` ignored), `launcher_runtime_tests` `7/7`.
1. **Proof A (`live_fixture_production_configuration_and_finish_refusal`, `0.23s`, PASS)**:
   - Production `build_baseline_engine_profile_with_registrations` (no `with_test_only_play`), offering `example_mod:echo`.
   - Completed all 4 stock tasks (`neoforge:sync_config`, `neoforge:registry_data_map_negotiation`, `neoforge:check_extensible_enums`, `neoforge:check_feature_flags`), applied `neoforge-server.toml`, `task_graph_ok: true`.
   - Production finish refused cleanly: `ended=Some("configuration/finish: \"compatibility_tasks_or_content_incomplete\"")`, `joined=false`, `reconnecting=false`, `mod_seen=0`.
2. **Proof B (`live_fixture_join_full_config_and_echo_round_trip`, `0.25s`, PASS)**:
   - `build_baseline_fixture_live_test_profile` (`ConfigurationTaskRunner` + real stock host bundle + `CompatSplitHandler` + `example_mod::plug` + `TestPlugRoute`).
   - Completed all 4 stock tasks (`config_applied_files: ["neoforge-server.toml"]`), entered play (`joined=true`, `route_active=true`), delivered `Echo(1, "ping")` strictly via the plug (`passthrough_echo=0`, `decode_errors=0`), and received server disconnect `"horizon loopback echo ok"` after validating `Echo(2, "pong:ping")`.
3. **Proof C (`live_fixture_bidirectional_content_round_trip_with_mod_loaded`, `4.07s`, PASS)**:
   - Deferred `example_mod::deferred_plug` with `HORIZON_WORLD_EXPECT=content` on a fresh superflat world while `example_mod` remained loaded.
   - Completed all 4 stock tasks (`neoforge-server.toml` applied), decoded `9` `LevelChunkWithLight` chunks (superflat column `[88, 10, 10, 9, 0×12]`), `gold_block` (`3830`) at `[3, -60, 3]`, `3× crafting_table` (`405`) in slot `36`, `pig` (`101`) at `[5.5, -60.0, 5.5]`, `player.sneaking_speed` (`31`) = `0.45`, pruned `Commands` tree (`39` nodes, `12` root children), `/list` reply naming `Tester`, `0` decode errors, `0` unknown IDs.
   - Sent outbound `play::Serverbound::SetCarriedItem { slot: 1 }` and deferred `Echo(2, "pong:ping")` via `TestPlugRoute::send`; server logged `HORIZON_LOOPBACK_ECHO ok counter=2 text=pong:ping` and disconnected cleanly with `"horizon loopback echo ok"`.
4. **Teardown**: `java_after=0`, `listeners_after=`, `mods_after=1`.
