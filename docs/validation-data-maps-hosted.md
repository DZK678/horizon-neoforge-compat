# Hosted validation for `data-maps` (`GOAL.md` Step 15 — 51/100 → 54/100)

- Criterion closed: `data-maps` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `data-maps`: **54/100 (`CANNOT JOIN`)**
- `Required configuration tasks and host behavior` moves to **8/16 (50.0%)** (`enums`, `host-flags`, and `task-order` remain open).
- `task-order` remains `blocked` pending `enums` and `host-flags` (`GOAL.md` Steps 16–17); `launcher` remains `blocked` pending `task-order`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `0937b8bec6b33eb6697fecd4716f3a33c7609cbf` (Merge pull request #18 from `feat/step15-data-maps`, tree `fa6bb15fb5c8a08474590b9c48d8bf36a3911fad`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 48958436817](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48958436817) (`success`)
  - `companion-preflight` (`150581795916`): `success` (21s)
  - `full-integration` (`150581913722`): `success` (14m28s)

## Artifact verification

- Artifact name: `horizon-full-0937b8bec6b33eb6697fecd4716f3a33c7609cbf-1` (ID `16610771426`, size `31,532` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:8efde497299a321b927d0f83121a373da13d4f1682842f3720f44a33c1c43d97`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-48958436817-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-48958436817-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/data_maps.rs` `11 passed; 0 failed` in both debug and release, `tests/config_files.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-48958436817-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-48958436817-full-driver.txt` (full driver execution log)
  - `integration/hosted-48958436817-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-48958436817-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
