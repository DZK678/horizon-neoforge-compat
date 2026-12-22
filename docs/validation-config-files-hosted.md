# Hosted validation for `config-files` (`GOAL.md` Step 14 — 48/100 → 51/100)

- Criterion closed: `config-files` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `config-files`: **51/100 (`CANNOT JOIN`)**
- `Required configuration tasks and host behavior` moves to **5/16 (31.2%)** (`data-maps`, `enums`, `host-flags`, and `task-order` remain open).
- `task-order` remains `blocked` pending `data-maps`, `enums`, and `host-flags` (`GOAL.md` Steps 15–17); `launcher` remains `blocked` pending `task-order`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `93f4c1662bbdca7aef023b0feb35bd773fe47c1e` (branch `fix/step14-rustfmt-ci`, PR #17 — formatting `src/bin/split-reference.rs:76` on top of PR #16 merge `36f20d8c9a7b1b5b7f7322cdb8eebf313762a188`, tree `edb93b99e0e1d432e2169cbbf5666468658fa3c3`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 48906740172](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48906740172) (`success`)
  - `companion-preflight` (`150411506482`): `success` (16s)
  - `full-integration` (`150411634420`): `success` (14m10s)

## Artifact verification

- Artifact name: `horizon-full-93f4c1662bbdca7aef023b0feb35bd773fe47c1e-1` (ID `16587501653`, size `31,268` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:24c859bd79745fa4f9b9b2e067dff8c4d5326336fa6d82694fff3b06039d4bb8`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-48906740172-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-48906740172-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/config_files.rs` `14 passed; 0 failed` in both debug and release, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-48906740172-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-48906740172-full-driver.txt` (full driver execution log)
  - `integration/hosted-48906740172-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-48906740172-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
