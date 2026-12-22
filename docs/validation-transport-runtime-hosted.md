# Hosted validation for `transport-runtime` (`GOAL.md` Step 12 — 43/100 → 46/100)

- Criterion closed: `transport-runtime` (`weight: 3`, `not_started` → `complete`)
- Overall progress after closing `transport-runtime`: **46/100 (`CANNOT JOIN`)**
- `Ordered production transport and split support` moves to **18/20 (90.0%)** (`java-split` remains postponed per `docs/MODPACK_PROTOCOL_AUDIT.md`).
- `task-order` remains `blocked` pending `config-files`, `data-maps`, `enums`, and `host-flags` (`GOAL.md` Steps 14–17); `launcher` remains `blocked` pending `task-order`.
- Both production finish refusals (`src/loader.rs::finish_configuration` and `early_configuration.rs::Endpoint::finish`) and default split/flag opt-outs remain in place; no Minecraft server was started or joined.

## Exact tested commits and runs

- Tested Commit SHA: `9f38a483f7a71dc25b0c8ce8285b3c8b7625a373` (Merge pull request #13 from `feat/step12-transport-runtime`, tree `ce8d673b95ada2a9b69ed78c5bc16325eb0696fb`; pre-merge branch tip `3420bf0402006b1f5c7f04619cb631dc8ac944f6` with identical tree also passed [run 48752998019](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48752998019))
- Pinned Horizon SHA: `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (clean `source-status.txt`, 0 bytes)
- Toolchain (`toolchain.txt`): `rustc 1.97.0 (2d8144b78 2026-07-07)`, `cargo 1.97.0 (c980f4866 2026-06-30)`
- Hosted `Pinned Horizon full integration` run:
  [run 48773459781](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48773459781) (`success`)
  - `companion-preflight` (`149943240562`): `success` (16s)
  - `full-integration` (`149943396547`): `success` (13m31s)

## Artifact verification

- Artifact name: `horizon-full-9f38a483f7a71dc25b0c8ce8285b3c8b7625a373-1` (ID `16518835872`, size `30,706` bytes)
- GitHub recorded digest & verified downloaded ZIP `sha256sum`:
  `sha256:5e3c735ec2515d64d4d496f3c875cb101288a0a4f860b8b33d336bb53fe7d9e5`
- Retained transcripts extracted from this verified archive:
  - `integration/hosted-48773459781-companion-isolated.txt` (`37 passed; 0 failed`)
  - `integration/hosted-48773459781-core.txt` (`cargo fmt`, `fixtures/generate.py --check`, 41 Python integration unittests, debug & release core suites including `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 12/12, strict Clippy, warning-denied `cargo doc`)
  - `integration/hosted-48773459781-full-check.txt`:
    - `horizon-client-lib` `neoforge_compat_bridge::tests::`: `32 passed; 0 failed`
    - `horizon-client-lib` `early_configuration`: `13 passed; 0 failed`
    - `horizon-client-lib` `ordered_owner_tests`: `73 passed; 0 failed; 2 ignored` (2 live loopback tests explicitly skipped; includes `owner_direct_framing_route_requires_authority_and_never_double_translates`, `owner_direct_batch_admission_refuses_unfenced_stale_and_wrong_writer_batches`, `owner_awaited_write_failure_in_configuration_closes_socket_and_resets_loader_without_ack`, and `owner_awaited_write_failure_in_play_closes_socket_and_revokes_play_split_without_ack`)
    - `horizon-client-lib` `net::tests::`: `81 passed; 0 failed; 3 ignored`
    - `horizon-protocol` `neoforge_configuration_framing_tests`: `25 passed; 0 failed` (includes `direct_configuration_and_play_batches_frame_without_second_translation_and_refuse_phase_changes` and `direct_batch_mid_write_failure_closes_transport_and_blocks_later_writes`)
    - `horizon-protocol` `neoforge_command_tree_tests`: `8 passed; 0 failed`
    - `horizon-protocol` `neoforge_attribute_tests`: `4 passed; 0 failed`
  - `integration/hosted-48773459781-full-driver.txt` (full driver execution log)
  - `integration/hosted-48773459781-patch.txt` (18 structure tests + 12 `early_configuration` + `directions_767` + clean reverse patch check)
  - `integration/hosted-48773459781-scope.txt` (`This job does not test a NeoForge server join or semantic content application.`)
