# Next agent handoff

> **Status: 92/100; CANNOT JOIN.** Steps 12–27 are closed (`fixture-join` proven live on isolated NeoForge 21.1.248). Next: run **Step 28 (`live-lifecycle`)** (**Server. Strong. Alone.**).
> [GOAL.md](GOAL.md) is authoritative where anything conflicts. See [AGENTS.md](AGENTS.md) for policy and rules.

## Scope priority
Work only on the protocols and compatibility features required by the target 128-mod pack ([docs/MODPACK_PROTOCOL_AUDIT.md](docs/MODPACK_PROTOCOL_AUDIT.md)):
- `neoforge:split` is not optional.
- Do not start mod rewrites at join; start them as separate projects once the plug/join path is ready.
- Sinytra/Fabric payloads and Simple Voice Chat UDP are outside this plug.

## Who may run a step
- **Strong & Alone**: connection steps (9–12, 18, 25, 26–29) — one agent; do not run beside another Alone step.
- **Parallel (separate branches, new files only)**: independent task/content steps as specified in `GOAL.md`.
- **Weaker models**: fixtures or Step 30 drafts only. May not close a row, edit the finish path, change points, or claim a join.

## Last validated milestone — Step 27 (`fixture-join`, 89/100 → 92/100)
- **Live isolated server run**: PASSED against NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with unmodified `tests/loopback/echo_mod` (`horizon-loopback-echo-0.0.0.jar`, SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc`, base commit `009683d47a37418c33b5292b72ca512796fc1f2a`).
- **Retained evidence**: `integration/live-fixture-join-21.1.248.txt` and `docs/validation-fixture-join-live.md`.
- **Summary**: Added `#[cfg(feature = "test-profile")] Loader::finish_test_profile_after_task_graph` / `ConfigurationTaskRunner::finish_test_profile_and_activate_plug`, `build_baseline_engine_profile_with_registrations`, `TestPlugRoute::send`, `example_mod::deferred_plug`, `BaselineFixtureLiveTestFactory`, and `build_baseline_fixture_live_test_profile`. Proof A (`0.23s`, production finish refusal after 4 stock tasks + `neoforge-server.toml` with `mod_seen=0`), Proof B (`0.25s`, `example_mod:echo` round trip, `passthrough_echo=0`, `HORIZON_LOOPBACK_ECHO ok`), and Proof C (`4.07s`, full `HORIZON_WORLD_EXPECT=content`, `/list`, outbound `SetCarriedItem { slot: 1 }`, deferred `Echo(2, "pong:ping")`, `0` decode errors, `0` unknown IDs, clean teardown) all passed. `tests/task_order.rs` `33/33`, `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (7 ignored), `launcher_runtime_tests` `7/7`, `check.py` `19/19`.
- **Tracker impact**: `fixture-join` (3) moved to `complete` (`Isolated live interoperability and completion proof` 6/10 = 60.0%); `live-lifecycle` remains `not_started` and `finish-proof` remains `blocked`.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- Isolated NeoForge 21.1.248 server was used only for Step 27 live proofs and stopped cleanly (`java_after=0`, no committed EULA/world/logs/tokens).
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
