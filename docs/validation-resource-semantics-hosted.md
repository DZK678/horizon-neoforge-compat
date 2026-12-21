# Hosted validation for `resource-semantics` (`GOAL.md` Step 24 — closed with Steps 23–24: 78/100 → 84/100)

- Criterion closed: `resource-semantics` (`weight: 2`, `not_started` → `complete`; `tests/resource_semantics.rs`: `40 passed; 0 failed` in both debug and release)
- Overall progress after closing Steps 23–24 (`recipes-tags`, `resource-semantics`): **84/100 (`CANNOT JOIN`)**
- `Atomic bidirectional semantic content compatibility` moves to **24/24 (100.0%)** (`numeric-maps` 2, `content-transaction` 4, `items` 4, `blocks` 5, `entities` 3, `recipes-tags` 4, `resource-semantics` 2).
- `baseline-join` remains `blocked` pending `launcher` (`GOAL.md` Step 25).
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag/enum opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `50c6e7e91acd04410094e90898b140c5201a8e75` (Merge pull request #40 from `horizon-rust-mod-rewrites/feat/step24-resource-semantics`, tree `a1d888fed00c30ed23992a332415f00ecde2b98f`; also contains Step 23 PR #34 `feat/step23-recipes-tags` merge `4bad208e5146c476fda92e786ddf5f28b23a99ec`, PR #35 `fix/audit-review-issues` merge `c6916407507b44cdf62046fd9312f98ba81cfd72`, and PR #39 `fix/step23-followup-issues-37-38` merge `621a1bf7efd8463afe93d8fe2d1012ae612e04bd`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 50767358683](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50767358683) (`success`)
  - `companion-preflight` (`156661275638`): `success` (19s)
  - `full-integration` (`156661470792`): `success` (13m36s)

## Artifact verification

- Artifact name: `horizon-full-50c6e7e91acd04410094e90898b140c5201a8e75-1` (ID `17424571864`, size `46,765` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:901e57ec2c1c384eb58201e2ebfad21145aba6acc83ee31ffb1ef44cf8468edd`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-50767358683-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-50767358683-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `src/lib.rs` `8/8`, `tests/recipes_tags.rs` `63 passed; 0 failed`, `tests/resource_semantics.rs` `40 passed; 0 failed`, `tests/items.rs` `18/18`, `tests/blocks.rs` `22/22`, `tests/entities.rs` `15/15`, `tests/content_transaction.rs` `20/20`, `tests/task_order.rs` `30/30`, `tests/host_flags.rs` `14/14`, `tests/feature_flags.rs` `12/12`, `tests/feature_flags_loader.rs` `13/13`, `tests/config_files.rs` `14/14`, `tests/data_maps.rs` `11/11`, `tests/extensible_enums*.rs` `48/48`, `tests/registry_sync.rs` `23/23`, `tests/stock_configuration.rs` `14/14`, `tests/split.rs` `40/40`, `tests/negotiation.rs` `12/12`, and `tests/loader.rs` `17/17` in both debug and release, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-50767358683-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-50767358683-full-driver.txt` (full driver execution log)
  - `integration/hosted-50767358683-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-50767358683-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
