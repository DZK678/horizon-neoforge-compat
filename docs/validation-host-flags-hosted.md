# Hosted validation for `host-flags` (`GOAL.md` Step 17 — 57/100 → 60/100)

- Criterion closed: `host-flags` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `host-flags`: **60/100 (`CANNOT JOIN`)**
- `Required configuration tasks and host behavior` moves to **14/16 (87.5%)** (`task-order` remains open).
- `task-order` unblocks from `blocked` to `not_started`; `launcher` remains `blocked` pending `task-order`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commit and run

- Tested Commit SHA: `9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78` (Merge pull request #19 from `horizon-rust-mod-rewrites/feat/step17-host-flags`, tree `2959ef82e9b1052290a63f494decb58bd322358f`)
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 48959252916](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48959252916) (`success`)
  - `companion-preflight` (`150586108688`): `success` (19s)
  - `full-integration` (`150586205998`): `success` (17m44s)

## Artifact verification

- Artifact name: `horizon-full-9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78-1` (ID `16611106965`, size `32,266` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:976f26871619ac7f3f280966736206c4c0f25e10d62338d76873e8a17c4dbb32`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-48959252916-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-48959252916-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/host_flags.rs` `14 passed; 0 failed` in both debug and release, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-48959252916-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-48959252916-full-driver.txt` (full driver execution log)
  - `integration/hosted-48959252916-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-48959252916-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
