# Agent policy and read order

Read [GOAL.md](GOAL.md) first. Where anything disagrees with `GOAL.md`, `GOAL.md` wins.

## Read order
1. [GOAL.md](GOAL.md) — product goal, ordered steps, who-may-run rules, and exit checklist.
2. [NEXT_AGENT.md](NEXT_AGENT.md) — current status, active step, and last validated milestone.
3. [COMPATIBILITY_PROGRESS.md](COMPATIBILITY_PROGRESS.md) — tracker rubric and point rules.
4. Read task-specific docs only as needed (see index below). Do not load historical archives unless auditing past milestones.

## Product scope & baseline
- Build a Horizon Rust client connection to **Minecraft 1.21.1 / Java protocol 767 / NeoForge 21.1.248** only, plus a stable plug so later Horizon mods can talk to the NeoForge mods already on the server.
- Prioritize only protocols and features required by the target 128-mod pack ([docs/MODPACK_PROTOCOL_AUDIT.md](docs/MODPACK_PROTOCOL_AUDIT.md)).
- Pinned upstream Horizon source: `https://github.com/rdbtCVS/horizon` at `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.
- Do **not** claim other 21.1.x builds work, do **not** add a helper mod on the server, and do **not** rewrite individual mods (Create, Ponder, Sable, etc.) in this repository.

## Mandatory safety & engineering rules
- **Finish gates & defaults**: Keep **both production finish refusals** and the default split/feature-flag opt-outs until `GOAL.md`'s exit checklist is proven on 21.1.248. Tests may enter play only through test-only profiles that cannot be selected accidentally by the production client.
- **Fail closed**: Never silently acknowledge unsupported tasks, register placeholder handlers, spoof full mod support, invent a host inventory, or ignore required payloads. Use bounded inputs, explicit phase/channel/registry diagnostics, and reset all connection-specific state on disconnect/reconnect.
- **Server rule**: Never test against the user's auto-updating server. Only start an isolated NeoForge 21.1.248 server for steps explicitly marked **Server** in `GOAL.md` (empty world, EULA accepted only in that server's own directory, nothing committed).
- **Git & PR rules**: Work on branch `feat/neoforge-21.1.248-early-handshake` (same draft PR #1). Verify remote HEAD before editing and publishing; preserve newer work. Never merge, force-push, rewrite published history, or change repository visibility/schedules without explicit consent.

## Commit & tracking policy
- **Mandatory commit footer** on every assistant commit (including merge/squash commits):
  `AI-Assisted-By: {AI_NAME}`
  Do not invent a co-author account or email.
- **Progress tracking**: Maintain [COMPATIBILITY_PROGRESS.md](COMPATIBILITY_PROGRESS.md) from `progress/compatibility.json`. Run `python3 progress/report.py --check` and progress unit tests when updating it. Credit only evidenced complete criteria; partial work earns zero points.
- **Checksums**: Keep `SHA256SUMS` updated (LF-normalized SHA-256) for any tracked file listed there that you modify.
- **Repository hygiene**: Exclude `target/`, downloaded compilers, upstream source archives, credentials/tokens, Minecraft jars/assets, server worlds, and logs containing personal data.

## Handoff maintenance rule
- **Do NOT prepend checkpoints to `AGENTS.md`.** Keep this file policy-only.
- **Keep `NEXT_AGENT.md` concise** (current status, active step, and last validated milestone). Move superseded checkpoints verbatim into [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md).

## On-demand docs index
- **Active planning**: [GOAL.md](GOAL.md), [NEXT_AGENT.md](NEXT_AGENT.md), [docs/MODPACK_PROTOCOL_AUDIT.md](docs/MODPACK_PROTOCOL_AUDIT.md), [COMPATIBILITY_PROGRESS.md](COMPATIBILITY_PROGRESS.md)
- **Architecture & specs**: [docs/ordered-connection-owner.md](docs/ordered-connection-owner.md), [docs/PAYLOAD_ROUTING.md](docs/PAYLOAD_ROUTING.md), [docs/WIRE.md](docs/WIRE.md), [docs/HORIZON_INTEGRATION.md](docs/HORIZON_INTEGRATION.md), [docs/SUNRISE_INTEGRATION.md](docs/SUNRISE_INTEGRATION.md) (port in progress), [docs/HANDOFF.md](docs/HANDOFF.md), [docs/SPLIT.md](docs/SPLIT.md), [docs/MOD_CHANNEL.md](docs/MOD_CHANNEL.md)
- **Validation & provenance**: [docs/VALIDATION.md](docs/VALIDATION.md), `provenance/neoforge-21.1.248.json`, [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)
- **Historical archives (read only when needed)**:
  - [docs/history/agents-checkpoints.md](docs/history/agents-checkpoints.md) — archived `AGENTS.md` checkpoints
  - [docs/history/next-agent-checkpoints.md](docs/history/next-agent-checkpoints.md) — archived `NEXT_AGENT.md` checkpoints
  - [docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md) — earlier chronological checkpoints
