# Next agent handoff

> **Status: 96/100; PROVEN 21.1.248 GATE.** Steps 12–29 are closed (`finish-proof` proven live on isolated NeoForge 21.1.248 with production profiles). Next: **Step 30 (rewrite readiness: `adapter-api`, `fixture-example`, `release-repro`, `scope-review`)**.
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

## Last validated milestone — Step 29 (`finish-proof`, 94/100 → 96/100)
- **Live isolated server run**: PASSED against NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with `network-compression-threshold=256` (base commit `e232a57669050cde6656ee22470c973ed64408d2`).
- **Retained evidence**: `integration/live-finish-proof-21.1.248.txt` and `docs/validation-finish-proof-live.md`.
- **Summary**: Replaced unconditional production finish refusal with proven 21.1.248 gating (`Negotiation::commit_play`, crate-private `Loader::commit_play_after_verified_task_graph`, 4-task + `evaluate_task_graph` gate in `ConfigurationTaskRunner::finish_configuration` / `finish_configuration_and_activate_plug`, production `PlugRoute` / `ProductionPlugRoute`, and explicit `Profile::with_verified_play_gate()`). Bare `Loader::finish_configuration()` and unverified profiles still unconditionally refuse (`modded_play_boundary_not_implemented`). Reran `live_step29_production_baseline_join_and_content` (`10.01s`, no `with_test_only_play`), `live_step29_production_fixture_join_echo_and_content` (`4.07s`, unmodified `echo_mod`, `ProductionPlugRoute`, `passthrough_echo=0`, `HORIZON_LOOPBACK_ECHO ok`), and all 5 `live_lifecycle_*` proofs (`1.29s`, `0.14s`, `0.10s`, `0.26s`, `0.26s`); `tests/task_order.rs` `33/33`, `check.py` `19/19`, `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (14 ignored), `launcher_runtime_tests` `7/7`, TCP matrix `4/4`, `java_after=0`.
- **Tracker impact**: `finish-proof` (2) moved to `complete` (`Isolated live interoperability and completion proof` 10/10 = 100.0%), unblocking `adapter-api` and `release-repro` to `not_started`.

## Active safeguards
- Proven 21.1.248 finish gate requires all 4 stock host modules, passing `evaluate_task_graph`, and explicit `Profile::with_verified_play_gate()`; bare `Loader::finish_configuration()` and unverified profiles still refuse unconditionally (`modded_play_boundary_not_implemented`).
- Default split, feature-flag, and enum opt-outs remain disabled.
- Isolated NeoForge 21.1.248 server was used only for Step 29 live proofs and stopped cleanly (`java_after=0`, no committed EULA/world/logs/tokens).
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
