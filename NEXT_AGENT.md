# Next agent handoff

> **Status: 100/100; PROVEN 21.1.248 GATE & REWRITE-READY.** Steps 1–30 are closed (`adapter-api`, `fixture-example`, `release-repro`, `scope-review` complete). Separate Rust mod-rewrite crates may now begin against the pinned Minecraft `1.21.1` / protocol `767` / NeoForge `21.1.248` contract (`src/adapter.rs`, `docs/ADAPTER_API.md`, `docs/SCOPE_AND_READINESS_REVIEW.md`).
> [GOAL.md](GOAL.md) is authoritative where anything conflicts. See [AGENTS.md](AGENTS.md) for policy and rules.

## Scope priority
- Individual mod rewrites live in **separate repositories/crates** depending on `horizon-neoforge-compat`; do not merge individual mod implementations into this base compatibility repository.
- Per-mod source, license, and version review is mandatory before starting any mod rewrite (`docs/SCOPE_AND_READINESS_REVIEW.md`, `THIRD_PARTY_NOTICES.md`).
- Sinytra/Fabric payloads and Simple Voice Chat UDP remain outside this plug.

## Last validated milestone — Step 30 (`adapter-api`, `fixture-example`, `release-repro`, `scope-review`, 96/100 → 100/100)
- **Mode**: **No server** (per `GOAL.md`; drafted and verified offline from code and retained Step 28/29 logs; base checkpoint `17f244f2953855f9926aba1868ed3faaafeeef82`).
- **Retained evidence**: `src/adapter.rs`, `tests/adapter_api.rs`, `docs/ADAPTER_API.md`, `examples/minimal_adapter.rs`, `tests/fixture_example.rs`, `docs/FIXTURE_EXAMPLE.md`, `docs/RELEASE_REPRO.md`, `docs/SCOPE_AND_READINESS_REVIEW.md`.
- **Summary**: Added stable reusable adapter contract (`ADAPTER_CONTRACT_VERSION = 1`, `BaselineConstraints`, `ContentSurface`, `ModAdapter`, `AdapterFactory`, `AdapterBuilder`, `ActiveAdapterHost`, config+play routing, async `CompletionBarrierId` draining, budgets, sanitized diagnostics, fail-closed `ResetReason` hooks), runnable offline example `examples/minimal_adapter.rs`, regression suites (`tests/adapter_api.rs` `7/7`, `tests/fixture_example.rs` `2/2` in debug & release), and all 4 Step 30 docs. Recorded explicit readiness to begin separate mod-rewrite crates with no universal 70-mod claim.
- **Open non-blocking follow-ups**:
  - Issue #50: Refresh `integration/live-lifecycle-21.1.248.txt` (and `integration/live-finish-proof-21.1.248.txt`) on the next live 21.1.248 server run to reflect PR #49's post-setup malformed-payload injection timing.
  - Issue #36: Refactor `src/recipes_tags.rs` and `tests/recipes_tags.rs` into submodules.
- **Tracker impact**: `adapter-api` (1), `fixture-example` (1), `release-repro` (1), and `scope-review` (1) moved to `complete` (`Readiness to BEGIN separate mod rewrites` 4/4 = 100.0%). **96% → 100% complete.**

## Active safeguards
- Proven 21.1.248 finish gate requires all 4 stock host modules, passing `evaluate_task_graph`, and explicit `Profile::with_verified_play_gate()`; bare `Loader::finish_configuration()` and unverified profiles still refuse unconditionally (`modded_play_boundary_not_implemented`).
- Default split, feature-flag, and enum opt-outs remain disabled.
- No Minecraft server was started for Step 30 (`GOAL.md`: No server).
- Commit footer on every assistant commit: `AI-Assisted-By: {AI_NAME}`.

## Archived checkpoints (read only when needed)
- [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — superseded checkpoints from `NEXT_AGENT.md` (Steps 1–29, owner/transport/routing milestones, prerequisite repair).
- [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints.
- [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` historical checkpoints.
