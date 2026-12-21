# Next agent handoff

> **Status: 78/100; CANNOT JOIN.** Steps 12–22 are closed on hosted CI. Next: close hosted validation for merged Steps 23 (`recipes-tags`) and 24 (`resource-semantics`), and implement **Step 25 (`launcher`)** (**No server. Strong. Alone.**).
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

## Last validated milestone — Steps 20–22 (`items`, `blocks`, `entities`, 66/100 → 78/100)
- **Hosted run**: `49053906774` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49053906774`: `companion-preflight` 19s, `full-integration` 18m33s).
- **Exact tested SHA**: `7e676cd23fc2bc294aa306ae3a3ddce0b209d287` (PR #30 `feat/step21-blocks`, tree `302995f6bf2377ae2ec557e22eca40b49c10dbef`, containing PR #29 `feat/step20-items` `6077386ba7d6950c0185c9ac3d2b72b1e301139e` and PR #28 `feat/step22-entities` `67762de0bf95ab0e998bc57fba07afd69d1d090a`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:42a6e335feebf3eb30d9d10b5626b76beaa5afe1b54dab0a53ab0ef1f5180be4`.
- **Retained evidence**: `integration/hosted-49053906774-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-{items,blocks,entities}-hosted.md`.
- **Summary**: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests; core debug/release, strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `items` (4), `blocks` (5), and `entities` (3) moved to `complete` (`Atomic bidirectional semantic content compatibility` 18/24 = 75.0%), unblocking `recipes-tags` to `not_started`.

## Recent merged code awaiting hosted closure
- **Step 23 (`recipes-tags`)**: PR #39 (`fix/step23-followup-issues-37-38`, merged `621a1bf`) is merged on this branch; tracker row awaits hosted validation/closure.
- **Step 24 (`resource-semantics`)**: PR #40 (`feat/step24-resource-semantics`, merged `50c6e7e`) is merged on this branch; tracker row awaits hosted validation/closure.

## Active safeguards
- Both production finish refusals (`finish_configuration` and `modded_play_boundary_not_implemented`) remain intact.
- Default split, feature-flag, and enum opt-outs remain disabled.
- No Minecraft server was started or joined.
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–19, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
