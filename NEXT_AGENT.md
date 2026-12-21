# Next agent handoff

> **Status: 86/100; CANNOT JOIN.** Steps 12–25 are closed on hosted CI (`Actual engine validation and usable integration` 8/8 = 100.0%). Next: run **Step 26 (`baseline-join`)** (**Server. Strong. Alone.**).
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

## Last validated milestone — Step 25 (`launcher`, 84/100 → 86/100)
- **Hosted run**: `50815126506` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50815126506`: `companion-preflight` 24s, `full-integration` 17m24s).
- **Exact tested SHA**: `24a8c444eeb23c92cd5c6e78b07d34b74177a1b0` (PR #41 `feat/step25-launcher`, tree `c6c6aee9304d61e9f593eec7d49c9e1f6cc80334`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:0705c1f311d573d8690446f4043a66e694e1a9390c67676dc9256e2ea14718ab`.
- **Retained evidence**: `integration/hosted-50815126506-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-launcher-hosted.md`.
- **Summary**: `43` isolated companion / `37` bridge / `17` early configuration / `73` ordered-owner (2 live ignored) / `7` launcher-runtime / `11` reconnect / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 19 patch structure tests; core debug/release (`src/lib.rs` 8/8, `tests/launcher.rs` 17/17, `tests/cli.rs` 4/4, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `launcher` (2) moved to `complete` (`Actual engine validation and usable integration` 8/8 = 100.0%), unblocking `baseline-join` (`GOAL.md` Step 26) to `not_started`.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- No Minecraft server was started or joined.
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
