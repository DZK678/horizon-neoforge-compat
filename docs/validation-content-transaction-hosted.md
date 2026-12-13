# Hosted validation for `content-transaction` (`GOAL.md` Step 19 — 62/100 → 66/100)

- Criterion closed: `content-transaction` (`weight: 4`, `not_started` → `complete`)
- Overall progress after closing `content-transaction`: **66/100 (`CANNOT JOIN`)**
- `Atomic bidirectional semantic content compatibility` moves to **6/24 (25.0%)** (`staging` 1, `numeric-maps` 1, `content-transaction` 4).
- `items`, `blocks`, `entities`, and `resource-semantics` unblock from `blocked` to `not_started`; `recipes-tags` remains `blocked` pending `items`, `blocks`, and `entities`; `baseline-join` remains `blocked` pending semantic content rows and `launcher`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag/enum opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `ee72094c8da1762b91f079d8128766d7a240c11d` (Merge pull request #27 from `horizon-rust-mod-rewrites/feat/step19-content-transaction`, tree `755054b6c0e98bebd7ab77063791037efd9e011f`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 49037604786](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49037604786) (`success`)
  - `companion-preflight` (`150836096133`): `success` (16s)
  - `full-integration` (`150836199833`): `success` (14m05s)

## Artifact verification

- Artifact name: `horizon-full-ee72094c8da1762b91f079d8128766d7a240c11d-1` (ID `16643498468`, size `33,673` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:b13427c2c2c8b69bf09ecfb3422a59c1dffdd7d0f9a6ac9b7142af7ff9e3dd9c`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-49037604786-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-49037604786-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/content_transaction.rs` `20 passed; 0 failed` in both debug and release, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `tests/stock_configuration.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-49037604786-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-49037604786-full-driver.txt` (full driver execution log)
  - `integration/hosted-49037604786-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-49037604786-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
