# Next agent handoff

> **Status: 89/100; CANNOT JOIN.** Steps 12–26 are closed (`baseline-join` proven live on isolated NeoForge 21.1.248). Next: run **Step 27 (`fixture-join`)** (**Server. Strong. Alone.**), then **Step 28 (`live-lifecycle`)** (**Server. Strong. Alone.**).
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

## Last validated milestone — Step 26 (`baseline-join`, 86/100 → 89/100)
- **Live isolated server run**: PASSED against stock NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (base commit `b992e433af89a135047b4519c910f3b059d90c19`).
- **Retained evidence**: `integration/live-baseline-join-21.1.248.txt` and `docs/validation-baseline-join-live.md`.
- **Summary**: Added `BaselineStockFactory` / `BaselineStockBridge` (`ConfigurationTaskRunner` + real stock host modules) and bounded play-phase Dinnerbone `minecraft:register` / `minecraft:unregister` control handling (`ExplicitConnection::handle_play_channel_control` + `net.rs` arm, found live). Both Proof A (production finish refusal after all 4 stock tasks including `neoforge-server.toml`) and Proof B (`35.00s` stay, `9` chunks, pruned command tree, `/list`, full `HORIZON_WORLD_EXPECT=content`, `0` decode errors, clean teardown) passed. `neoforge_compat_bridge::tests::` `39/39`, `ordered_owner_tests` `73/73` (4 ignored), `check.py` `19/19`, Python integration `41/41`.
- **Tracker impact**: `baseline-join` (3) moved to `complete` (`Isolated live interoperability and completion proof` 3/10 = 30.0%), unblocking `fixture-join` and `live-lifecycle` to `not_started`.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- Isolated NeoForge 21.1.248 server was used only for Step 26 live proofs and stopped cleanly (`java_after=0`, no committed EULA/world/logs).
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
