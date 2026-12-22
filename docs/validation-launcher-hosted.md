# Hosted validation for `launcher` (`GOAL.md` Step 25 — 84/100 → 86/100)

- Criterion closed: `launcher` (`weight: 2`, `not_started` → `complete`; `tests/launcher.rs`: `17 passed; 0 failed` in both debug and release, `tests/cli.rs`: `4 passed; 0 failed`, `launcher_runtime_tests`: `7 passed; 0 failed`, `reconnect::tests::`: `11 passed; 0 failed`, `neoforge_compat_bridge::tests::`: `37 passed; 0 failed`, `early_configuration`: `17 passed; 0 failed`)
- Overall progress after closing Step 25 (`launcher`): **86/100 (`CANNOT JOIN`)**
- `Actual engine validation and usable integration` moves to **8/8 (100.0%)** (`engine-build` 3, `engine-tests` 3, `launcher` 2).
- `baseline-join` (`GOAL.md` Step 26) unblocks from `blocked` → `not_started` (all 9 prerequisites are now `complete`).
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag/enum/transfer opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `24a8c444eeb23c92cd5c6e78b07d34b74177a1b0` (Merge pull request #41 from `horizon-rust-mod-rewrites/feat/step25-launcher`, tree `c6c6aee9304d61e9f593eec7d49c9e1f6cc80334`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 50815126506](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50815126506) (`success`)
  - `companion-preflight` (`156823014459`): `success` (24s)
  - `full-integration` (`156823300853`): `success` (17m24s)

## Artifact verification

- Artifact name: `horizon-full-24a8c444eeb23c92cd5c6e78b07d34b74177a1b0-1` (ID `17445730573`, size `48,732` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:0705c1f311d573d8690446f4043a66e694e1a9390c67676dc9256e2ea14718ab`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-50815126506-companion-isolated.txt` (`43 passed; 0 failed`)
  - `integration/hosted-50815126506-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `src/lib.rs` `8/8`, `tests/launcher.rs` `17 passed; 0 failed`, `tests/cli.rs` `4/4`, `tests/recipes_tags.rs` `63/63`, `tests/resource_semantics.rs` `40/40`, `tests/items.rs` `18/18`, `tests/blocks.rs` `22/22`, `tests/entities.rs` `15/15`, `tests/content_transaction.rs` `20/20`, `tests/task_order.rs` `30/30`, `tests/host_flags.rs` `14/14`, `tests/feature_flags.rs` `12/12`, `tests/feature_flags_loader.rs` `13/13`, `tests/config_files.rs` `14/14`, `tests/data_maps.rs` `11/11`, `tests/extensible_enums*.rs` `48/48`, `tests/registry_sync.rs` `23/23`, `tests/stock_configuration.rs` `14/14`, `tests/split.rs` `40/40`, `tests/negotiation.rs` `12/12`, and `tests/loader.rs` `17/17` in both debug and release, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-50815126506-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `37 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `17 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `launcher_runtime_tests`: `7 passed; 0 failed`
    - `horizon-client-lib` `reconnect::tests::`: `11 passed; 0 failed`
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-50815126506-full-driver.txt` (full driver execution log: 14 provenance hashes + 16 integration hashes)
  - `integration/hosted-50815126506-patch.txt` (19 structure tests + 16 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-50815126506-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
