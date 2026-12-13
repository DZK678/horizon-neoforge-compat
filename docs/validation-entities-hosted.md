# Hosted validation for `entities` (`GOAL.md` Step 22 — closed with Steps 20–22: 66/100 → 78/100)

- Criterion closed: `entities` (`weight: 3`, `not_started` → `complete`; `tests/entities.rs`: `15 passed; 0 failed` in both debug and release)
- Overall progress after closing Steps 20–22 (`items`, `blocks`, `entities`): **78/100 (`CANNOT JOIN`)**
- `Atomic bidirectional semantic content compatibility` moves to **18/24 (75.0%)** (`staging` 1, `numeric-maps` 1, `content-transaction` 4, `items` 4, `blocks` 5, `entities` 3).
- `recipes-tags` unblocks from `blocked` to `not_started` now that `content-transaction`, `items`, `blocks`, and `entities` are all complete; `baseline-join` remains `blocked` pending remaining semantic content rows and `launcher`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag/enum opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `7e676cd23fc2bc294aa306ae3a3ddce0b209d287` (Merge pull request #30 from `horizon-rust-mod-rewrites/feat/step21-blocks`, tree `302995f6bf2377ae2ec557e22eca40b49c10dbef`; also contains PR #29 `feat/step20-items` merge `6077386ba7d6950c0185c9ac3d2b72b1e301139e` and PR #28 `feat/step22-entities` merge `67762de0bf95ab0e998bc57fba07afd69d1d090a`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 49053906774](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49053906774) (`success`)
  - `companion-preflight` (`150891750791`): `success` (19s)
  - `full-integration` (`150891858070`): `success` (18m33s)

## Artifact verification

- Artifact name: `horizon-full-7e676cd23fc2bc294aa306ae3a3ddce0b209d287-1` (ID `16650844591`, size `41,264` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:42a6e335feebf3eb30d9d10b5626b76beaa5afe1b54dab0a53ab0ef1f5180be4`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-49053906774-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-49053906774-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/items.rs` `18 passed; 0 failed`, `tests/blocks.rs` `22 passed; 0 failed`, `tests/entities.rs` `15 passed; 0 failed`, `tests/content_transaction.rs` `20 passed; 0 failed`, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `tests/stock_configuration.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17 in both debug and release, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-49053906774-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-49053906774-full-driver.txt` (full driver execution log)
  - `integration/hosted-49053906774-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-49053906774-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
