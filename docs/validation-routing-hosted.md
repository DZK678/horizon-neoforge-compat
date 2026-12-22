# GOAL.md step 8: exact-source hosted routing validation

Verified on 2026-12-04 through the GitHub connection:

- Compatibility source: `60749037af53009c8fe5b6b1e8f3f40408860800`.
- Run: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47226488216
- Attempt 1, completed successfully at 2026-12-03T23:41:25Z.
- Both `companion-preflight` and `full-integration` succeeded. In particular,
  the full patched-engine/actual-companion/TCP regression step succeeded.
- The retained job-log tail ends with the driver's explicit PASS, including
  full patched client + actual companion typechecking, engine/TCP/vanilla-Horizon
  tests, and isolation of the test-only profile to the unit-test build.
- The log also confirms exact upstream pin
  `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, 14 provenance + 15 integration
  hashes, patch reversal/restoration, and 30 isolated companion tests.

`integration/hosted-47226488216-job-tail.txt` is the GitHub API's bounded
64,000-character job-log tail, not the complete artifact or complete log.
The API explicitly reported truncation. No artifact download or artifact
digest verification is claimed. Test totals absent from this tail are not
inferred. The run and all named job steps were independently checked for
successful completion.

Together with `docs/PAYLOAD_ROUTING.md`, `fixtures/routing.tsv`, core routing
tests and the actual scripted play refusal regression in that source, this
meets the existing `routing` row's acceptance rule: exhaustive pinned payload
inventory in both directions, registration is not authority, and unsupported
required behavior terminates. That row earns its existing 2 points: **34/100**.
It does not implement the refused payload semantics or complete the owner row.

Local rechecks on 2026-12-04: core debug suite passed using Rust 1.97.0,
41 integration Python tests passed, and all six synthetic fixtures verified.
No Minecraft server was started. Both production finish refusals remain.
**CANNOT JOIN.** Next work is GOAL.md step 9, the play half of the owner.
