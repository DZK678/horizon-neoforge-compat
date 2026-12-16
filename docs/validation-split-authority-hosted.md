# Hosted validation for `split-authority` (`GOAL.md` Step 10 — 38/100 → 40/100)

- Criterion closed: `split-authority` (`weight: 2`, `not_started` → `complete`)
- Overall progress after closing `split-authority`: **40/100 (`CANNOT JOIN`)**
- `transport-runtime` remains `blocked` pending `transport-budgets` (`GOAL.md` Step 11).
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commits and runs

- Tested Commit 1 SHA: `4e314d2903bff96b3590d400722ccac59388b33a`
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 47733949661](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47733949661) (`success`)
  - `companion-preflight` (`146349497982`): `success` (21s)
  - `full-integration` (`146349642136`): `success` (13m51s)

## Artifact verification

- Artifact name: `horizon-full-4e314d2903bff96b3590d400722ccac59388b33a-1` (ID `16023198600`, size `30,106` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:a6c3838cb4c32a3d0244c39d65fc5f104e5620c45db5fdfb8d9600d2a7f087e7`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-47733949661-companion-isolated.txt` (`36 passed; 0 failed`)
  - `integration/hosted-47733949661-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, Python unittests, debug & release core suites including `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 12/12, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-47733949661-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `12 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `64 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `23 passed; 0 failed`
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-47733949661-full-driver.txt` (full driver execution log)
  - `integration/hosted-47733949661-patch.txt` (16 structure tests + 11 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-47733949661-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)

## Negative mutation checks

- `integration/local-negative-split-authority-play.txt`: 6 targeted mutations against `src/loader.rs` and `/home/antigravity/work/full-step10` (`Loader::split_grant` ignoring selected setup, `Loader` skipping `minecraft:unregister` revocation, `PlaySplitGuard::new` falling back to config `handler.reassembler()`, skipping `incomplete_split_at_finish`, skipping sticky `play_inbound_revoked`/`play_outbound_revoked` masking, and skipping post-finish `committed_play_split_grant()` intersection) each caused their targeted tests to fail (`exit_code=101`), followed by byte-for-byte restoration and clean passing post-restore runs (`1/1` loader test and `3/3` `owner_split_authority_*` full-engine tests).
