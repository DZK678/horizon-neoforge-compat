# Minimal Extension Fixture & Example (`fixture-example`)

This repository ships two complementary, non-mod fixtures that demonstrate real protocol and content extensions without claiming any real third-party mod has been rewritten:

1. **In-crate reusable adapter example (`examples/minimal_adapter.rs` + `tests/fixture_example.rs`)** — MIT-licensed, zero external dependencies, runnable completely offline.
2. **Real NeoForge 21.1.248 loopback echo fixture (`tests/loopback/echo_mod/`)** — LGPL/MIT synthetic NeoForge mod used in Step 28/29 live server proof (`docs/validation-finish-proof-live.md`).

> **Scope note:** Neither fixture is a rewrite of any real mod. Both exist strictly to prove that the reusable adapter API (`src/adapter.rs`) and live NeoForge 21.1.248 transport/finish gate work end-to-end.

## 1. Runnable Rust Adapter Example (`examples/minimal_adapter.rs`)

`examples/minimal_adapter.rs` implements `DemoExtensionAdapter` and `DemoExtensionFactory` solely on the public `horizon_neoforge_compat` API:

- **Baseline & surface check**: calls `BaselineConstraints::verify_target(MINECRAFT, PROTOCOL, NEOFORGE)` and `BaselineConstraints::require_supported(...)` for `NeoForgeCustomPayload` and `ItemsAndComponents`.
- **Custom channels**:
  - `demo_ext:item_table` (`Phase::Configuration`, version `"1"`, `Direction::Bidirectional`, required, `max_body = 4096`)
  - `demo_ext:ping_item` (`Phase::Play`, version `"1"`, `Direction::Bidirectional`, required, `max_body = 64`)
- **Configuration + barrier**: decodes a `Snapshot` for `minecraft:item` assigning server ID `777` to `demo_ext:widget`, builds an atomic bidirectional `RegistryMap` against the local item table (`demo_ext:widget -> 500`), opens a `CompletionBarrierId`, and drains the barrier before crossing `ConfigurationTaskRunner::finish_configuration`.
- **Verified Play round-trip**: enters Play via `ActiveAdapterHost::enter_play(runner.loader())`, translates server ID `777 -> local 500 -> server 777` on `demo_ext:ping_item`, and resets cleanly on `ResetReason::Disconnect`.

Run the example and its regression tests:

```bash
cargo run --offline --locked --example minimal_adapter
cargo test --offline --locked --test fixture_example
```

Expected output from `minimal_adapter`:

```text
PASS: minimal_adapter example (MC 1.21.1 / protocol 767 / NeoForge 21.1.248, demo_ext:widget server_id=777 -> local_id=500 -> reply=777)
```

`tests/fixture_example.rs` additionally verifies fail-closed negative paths:
- `minimal_content_extension_round_trips_mapped_item_and_rejects_unknown_id`: unknown server item ID `999` in Play returns `Err(Error::Missing(_))` and poisons the epoch.
- `minimal_content_extension_refuses_unmapped_server_item_during_configuration`: an unmapped server item `demo_ext:unknown_item` in Configuration fails closed with `Err(Error::Missing(_))` and poisons the epoch.

## 2. Live NeoForge 21.1.248 Echo Mod Fixture (`tests/loopback/echo_mod/`)

For live-server verification against a real NeoForge `21.1.248` dedicated server, `tests/loopback/echo_mod/` provides a synthetic NeoForge mod (`horizon-loopback-echo-0.0.0.jar`, SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc`) registering a single bidirectional play payload channel (`horizon_test:echo`).

- Live proof evidence: `docs/validation-finish-proof-live.md` and `integration/live-finish-proof-21.1.248.txt` (Step 29 `finish-proof`, base commit `e232a57669050cde6656ee22470c973ed64408d2`).
- Operator build & server setup instructions: `tests/loopback/OPERATOR.md` and `docs/RELEASE_REPRO.md`.
