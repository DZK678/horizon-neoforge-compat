# Hosted validation for `owner` (`GOAL.md` Step 9 — 34/100 → 38/100)

- Criterion closed: `owner` (`weight: 4`, `in_progress` → `complete`)
- Overall progress after closing `owner`: **38/100 (`CANNOT JOIN`)**
- Both production finish refusals (`loader.rs::finish_configuration` and `early_configuration.rs::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commits and runs

- Tested Commit 1 SHA: `732425a1b823cbb77cf732af766f08cfe32a8c16`
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 47715098048](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47715098048) (`success`)
  - `companion-preflight` (`146289400153`): `success` (18s)
  - `full-integration` (`146289517129`): `success` (15m14s)
- Hosted `Compatibility progress metadata` run on `732425a`:
  [run 47715104146](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47715104146) (`success`)

## Artifact verification

- Artifact name: `horizon-full-732425a1b823cbb77cf732af766f08cfe32a8c16-1` (ID `16015198648`, size `29,779` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:7fc10ce6d1827d890488db86148c45a24d2807b7ad471814ac88b3c7d099016f`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-47715098048-companion-isolated.txt` (`34 passed; 0 failed`)
  - `integration/hosted-47715098048-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, Python unittests, debug & release core suites including `tests/split.rs` 38/38, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-47715098048-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `30 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `12 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `61 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `23 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-47715098048-full-driver.txt` (full driver execution log)
  - `integration/hosted-47715098048-patch.txt` (15 structure tests + 11 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-47715098048-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)

## Negative mutation checks

- `integration/local-negative-play-owner.txt`: 5 targeted mutations against `/tmp/horizon-full-verify` (committed `play_split_grant` removal, pinned ID 22 instead of 1.21.1 wire ID 18, bypassing `decode_reassembled_play`, skipping `StartConfiguration` pending-split check, and skipping `ledger.charge_play` in `QueuedWriter::prepare_job`) each caused their targeted tests to fail (`exit_code=101`), and post-restore verification passed 6/6 play-owner tests (`0.91s`).
