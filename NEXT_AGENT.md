# Next agent handoff

> **Status: 94/100; CANNOT JOIN.** Steps 12–28 are closed (`live-lifecycle` proven live on isolated NeoForge 21.1.248). Next: run **Step 29 (`finish-proof`)** (**Server. Strong. Alone.**).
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

## Last validated milestone — Step 28 (`live-lifecycle`, 92/100 → 94/100)
- **Live isolated server run**: PASSED against stock NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with `network-compression-threshold=256` (base commit `4a85c7df709cd6962ec63f4d5a9300ae617a49f1`).
- **Retained evidence**: `integration/live-lifecycle-21.1.248.txt` and `docs/validation-live-lifecycle.md`.
- **Summary**: Added 5 ignored live lifecycle tests (`live_lifecycle_task_timeout_against_real_server` `1.43s`, `live_lifecycle_malformed_payload_against_real_server` `0.18s`, `live_lifecycle_unsupported_and_mismatch_against_real_server` `0.23s`, `live_lifecycle_mid_write_failure_against_real_server` `0.33s`, `live_lifecycle_clean_reconnect_with_compression_against_real_server` `0.28s`) plus loopback TCP proxy helpers in `integration/horizon-early-configuration.patch`. All 5 live proofs and all 4 TCP compression×encryption matrix tests passed; `check.py` `19/19`; clean teardown (`java_after=0`).
- **Tracker impact**: `live-lifecycle` (2) moved to `complete` (`Isolated live interoperability and completion proof` 8/10 = 80.0%), unblocking `finish-proof` (`GOAL.md` Step 29) to `not_started`.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- Isolated NeoForge 21.1.248 server was used only for Step 28 live proofs and stopped cleanly (`java_after=0`, no committed EULA/world/logs/tokens).
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
