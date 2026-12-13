# Hosted validation for `entities` (`GOAL.md` Step 22 — 66/100 → 69/100)

- Criterion closed: `entities` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `entities`: **69/100 (`CANNOT JOIN`)**
- `Atomic bidirectional semantic content compatibility` moves to **9/24 (37.5%)** (`staging` 1, `numeric-maps` 1, `content-transaction` 4, `entities` 3).
- `recipes-tags` remains `blocked` pending `items` and `blocks`; `baseline-join` remains `blocked` pending remaining semantic content rows and `launcher`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag/enum opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `67762de0bf95ab0e998bc57fba07afd69d1d090a` (Merge pull request #28 from `horizon-rust-mod-rewrites/feat/step22-entities`, tree `823bbf4bd8ca35eaa06b21894b3537ce6f07c6fd`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 49047854430](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49047854430) (`success`)
  - `companion-preflight` (`150869501157`): `success` (18s)
  - `full-integration` (`150869595735`): `success` (17m42s)

## Artifact verification

- Artifact name: `horizon-full-67762de0bf95ab0e998bc57fba07afd69d1d090a-1` (ID `16648761253`, size `34,092` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:60ec796e41df3a31b313a8ce902f6d9e610ca234a9538c6206d615b7918e35de`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-49047854430-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-49047854430-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/entities.rs` `15 passed; 0 failed` in both debug and release, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `tests/stock_configuration.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-49047854430-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-49047854430-full-driver.txt` (full driver execution log)
  - `integration/hosted-49047854430-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-49047854430-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
