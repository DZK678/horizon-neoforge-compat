# Hosted validation for `transport-budgets` (`GOAL.md` Step 11 — 40/100 → 43/100)

- Criterion closed: `transport-budgets` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `transport-budgets`: **43/100 (`CANNOT JOIN`)**
- `transport-runtime` (`weight: 3`) unblocks from `blocked` to `not_started` (`GOAL.md` Step 12).
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commits and runs

- Tested Commit 1 SHA: `bd64518e8237ffb5a71a046892df945f17e2c600`
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 47811163134](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47811163134) (`success`)
  - `companion-preflight` (`146601605702`): `success` (13s)
  - `full-integration` (`146601748604`): `success` (13m46s)

## Artifact verification

- Artifact name: `horizon-full-bd64518e8237ffb5a71a046892df945f17e2c600-1` (ID `16056182513`, size `30,393` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:eb7d71af4a84f372fd13956501ba1f81f902f023135d8534c8ab9cc27cf447c7`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-47811163134-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-47811163134-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 12/12, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-47811163134-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed` (including `host_completions_enforce_pending_byte_budget_and_bypass_blocked_head`)
    - `horizon-client-lib` `ordered_owner_tests`: `69 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped; includes `owner_unknown_wire_ids_and_empty_frames_charge_login_configuration_and_play`, `owner_play_split_idle_deadline_matrix_covers_slow_drip_fragments_and_replacement`, `owner_whole_batch_atomic_admission_under_backpressure_and_budget_limits`, `owner_batch_envelope_limit_and_fallible_admission_expose_zero_fragments`, and `owner_play_serialized_split_emission_never_interleaves_concurrent_game_writes`)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `23 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-47811163134-full-driver.txt` (full driver execution log)
  - `integration/hosted-47811163134-patch.txt` (17 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-47811163134-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)

## Negative mutation checks

- `integration/local-negative-transport-budgets.txt`: 7 targeted mutations against `/home/antigravity/work/full-step11` (disabling per-iteration `poll()` in `ConnReader::recv_observed_polling`, skipping `observe(5)` on `Next::Empty`, reverting explicit login/configuration loops in `net.rs` to `recv()` + post-recv charging, disabling `MAX_HOST_PENDING_BYTES` enforcement in `early_configuration::settle`, disabling `MAX_BATCH_ENVELOPES` enforcement in `ordered_owner::prepare_outbound`/`prepare_play_outbound`, debiting `ConnectionLedger` before reserving the queue permit in `net.rs::emit_play_bodies`, and emitting play replies individually via `writer.send(&body)` instead of an atomic batch) each caused their targeted runtime test assertions to fail (`exit_code=101`), followed by byte-for-byte SHA-256 restoration and clean passing post-restore runs (`exit_code=0`).
