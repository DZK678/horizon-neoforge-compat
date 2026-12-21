# Next agent handoff

> **Status: 84/100; CANNOT JOIN.** Steps 12–24 are closed on hosted CI (`Atomic bidirectional semantic content compatibility` 24/24 = 100.0%). Next: implement **Step 25 (`launcher`)** (**No server. Strong. Alone.**).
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

## Last validated milestone — Steps 23–24 (`recipes-tags`, `resource-semantics`, 78/100 → 84/100)
- **Hosted run**: `50767358683` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50767358683`: `companion-preflight` 19s, `full-integration` 13m36s).
- **Exact tested SHA**: `50c6e7e91acd04410094e90898b140c5201a8e75` (PR #40 `feat/step24-resource-semantics`, tree `a1d888fed00c30ed23992a332415f00ecde2b98f`, containing Step 23 PR #34 `feat/step23-recipes-tags` merge `4bad208e5146c476fda92e786ddf5f28b23a99ec`, PR #35 `fix/audit-review-issues` merge `c6916407507b44cdf62046fd9312f98ba81cfd72`, and PR #39 `fix/step23-followup-issues-37-38` merge `621a1bf7efd8463afe93d8fe2d1012ae612e04bd`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:901e57ec2c1c384eb58201e2ebfad21145aba6acc83ee31ffb1ef44cf8468edd`.
- **Retained evidence**: `integration/hosted-50767358683-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-{recipes-tags,resource-semantics}-hosted.md`.
- **Summary**: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests; core debug/release (`src/lib.rs` 8/8, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `recipes-tags` (4) and `resource-semantics` (2) moved to `complete` (`Atomic bidirectional semantic content compatibility` 24/24 = 100.0%); `baseline-join` remains `blocked` pending `launcher`.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- No Minecraft server was started or joined.
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
