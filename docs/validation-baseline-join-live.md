# Live validation for `baseline-join` (`GOAL.md` Step 26 — 86/100 → 89/100)

- Criterion closed: `baseline-join` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing Step 26: **89/100 (`CANNOT JOIN`)**
- `Isolated live interoperability and completion proof` moves to **3/10 (30.0%)**.
- `fixture-join` (`GOAL.md` Step 27) and `live-lifecycle` (`GOAL.md` Step 28) unblock from `blocked` → `not_started`.
- **Both production finish refusals remain intact** (`Loader::finish_configuration` / `ConfigurationTaskRunner::finish_configuration` and `Endpoint::finish` `modded_play_boundary_not_implemented`); production finish removal is strictly Step 29.

## Exact versions and environment

- Minecraft: `1.21.1` (Java protocol `767`)
- NeoForge: `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`, ModLauncher `11.0.5+main.901c6ea8`)
- Server JDK: Eclipse Temurin `21.0.13.1+2-LTS`
- Rust toolchain: `rustc 1.97.0 (2d8144b78 2026-07-07)`
- Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`
- Base repo commit: `b992e433af89a135047b4519c910f3b059d90c19`
- Server isolation: fresh empty `mods/` directory, `127.0.0.1:25565`, offline mode, fresh superflat world, EULA accepted only inside the isolated server directory (nothing committed).

## What changed

- **`integration/compat_bridge.rs`**: Added `BaselineObservation`, `BaselineObserver`, honest stock hosts (`BaselineStockConfigHost`, `BaselineStockDataMapHost`, `BaselineStockEnumHost`), safe actor-wrapped `BaselineStockFactory` / `BaselineStockBridge`, production `build_baseline_engine_profile` (retaining both finish refusals), and `#[cfg(test)]` `BaselineLiveTestFactory` / `build_baseline_live_test_profile` (same `ConfigurationTaskRunner` + stock host bundle, gated only by `#[cfg(test)]` `Profile::with_test_only_play`).
- **`integration/bridge_contract_tests.rs`**: Added `baseline_stock_factory_completes_real_tasks_and_keeps_production_finish_refusal` and `baseline_stock_factory_refuses_unenforced_config_setting` (`39/39` passed).
- **`integration/check_full.py`**: Raised `neoforge_compat_bridge::tests::` minimum from `37` to `39`.
- **`integration/horizon-early-configuration.patch`**:
  - Added bounded play-phase Dinnerbone channel-control handler `ExplicitConnection::handle_play_channel_control` (`ordered_owner.rs`) and routed play `minecraft:register` / `minecraft:unregister` before `unsupported_loader_payload` (`net.rs`), matching `docs/PAYLOAD_ROUTING.md` (found live when NeoForge 21.1.248 sent `minecraft:unregister` 34 ms after entering Play). `minecraft:unregister` of `neoforge:split` revokes play split; malformed identifiers fail closed; nothing leaks to vanilla passthrough or grants authority.
  - Added unit test `play_channel_control_validates_dinnerbone_and_revokes_split_without_passthrough` and removed `minecraft:register`/`minecraft:unregister` from the `unsupported_loader_payload` channel list (all 7 `neoforge:*`/`c:*` channels stay pinned).
  - Added ignored live tests `live_baseline_production_configuration_and_finish_refusal` and `live_baseline_join_full_config_and_representative_play`.

## Live proofs (retained in [integration/live-baseline-join-21.1.248.txt](../integration/live-baseline-join-21.1.248.txt))

1. **Proof A (`live_baseline_production_configuration_and_finish_refusal`, `0.18s`, PASS)**:
   - Production `build_baseline_engine_profile` via `ManagedSession` + `LaunchProfile` (no `with_test_only_play`).
   - Completed all 4 negotiated real stock tasks: `neoforge:sync_config` (applied `neoforge-server.toml`), `neoforge:registry_data_map_negotiation`, `neoforge:check_extensible_enums`, `neoforge:check_feature_flags`. `task_graph_ok: true`, `error: None`.
   - Production finish refusal triggered cleanly: `ended=Some("configuration/finish: \"compatibility_tasks_or_content_incomplete\"")`, `joined=false`, `reconnecting=false`.
2. **Proof B (`live_baseline_join_full_config_and_representative_play`, `35.00s`, PASS)**:
   - Same real `ConfigurationTaskRunner` + stock host bundle + `CompatSplitHandler` via `ManagedSession` + `LaunchProfile`, gated only by `#[cfg(test)]` `Profile::with_test_only_play`.
   - Completed all 4 negotiated real stock tasks (`config_applied_files: ["neoforge-server.toml"]`, `task_graph_ok: true`).
   - Stayed connected for `35001 ms` (>2 keepalives), closed cleanly by client, `0` decode errors, `0` unknown IDs.
   - Decoded `9` `LevelChunkWithLight`, `36` `SetTime`, pruned `Commands` tree (`39` nodes, `12` root children, `showfile_children=Some([])`), and `/list` reply (`commands.list.players`, `Tester`).
   - Representative play content verified (`HORIZON_WORLD_EXPECT=content`): superflat column `[88, 10, 10, 9, 0×12]`, `gold_block` (`3830`) at `[3, -60, 3]`, `3× crafting_table` (`405`) in slot `36`, `pig` (`101`) at `[5.5, -60.0, 5.5]`, `player.sneaking_speed` (`31`) = `0.45`, NeoForge attributes filtered cleanly without collision.
3. **Teardown**: `java_after=0`, `listeners_after=`, `mods_after=0`.
