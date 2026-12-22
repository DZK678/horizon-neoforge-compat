# Live validation for `live-lifecycle` (`GOAL.md` Step 28 — 92/100 → 94/100)

- Criterion closed: `live-lifecycle` (`weight: 2`, `not_started` → `complete`)
- Overall progress after closing Step 28: **94/100 (`CANNOT JOIN`)**
- `Isolated live interoperability and completion proof` moves to **8/10 (80.0%)**.
- `finish-proof` (`GOAL.md` Step 29) unblocks from `blocked` → `not_started`.
- **Both production finish refusals remain intact** (`Loader::finish_configuration` / `ConfigurationTaskRunner::finish_configuration` and `Endpoint::finish` `modded_play_boundary_not_implemented`); production finish removal is strictly Step 29.

## Exact versions and environment

- Minecraft: `1.21.1` (Java protocol `767`)
- NeoForge: `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`, ModLauncher `11.0.5+main.901c6ea8`)
- Server JDK: Eclipse Temurin `21.0.13.1+2-LTS`
- Rust toolchain: `rustc 1.97.0 (2d8144b78 2026-07-07)`
- Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`
- Base repo commit: `4a85c7d` (Step 27 `fixture-join`)
- Server isolation: stock NeoForge `21.1.248` (`mods/` empty), `127.0.0.1:25565`, offline mode, `network-compression-threshold=256`, fresh superflat world, EULA accepted only inside the isolated server directory (nothing committed).

## What changed

- **`integration/horizon-early-configuration.patch`**: Added 5 ignored live lifecycle tests inside `crates/horizon-client/src/net/ordered_owner_tests.rs` (`test_only_play::tests`) plus minimal loopback TCP proxy helpers:
  - `live_lifecycle_task_timeout_against_real_server`
  - `live_lifecycle_malformed_payload_against_real_server`
  - `live_lifecycle_unsupported_and_mismatch_against_real_server`
  - `live_lifecycle_mid_write_failure_against_real_server`
  - `live_lifecycle_clean_reconnect_with_compression_against_real_server`

## Live proofs & compression×encryption matrix (retained in [integration/live-lifecycle-21.1.248.txt](../integration/live-lifecycle-21.1.248.txt))

- **Patch structure**: `integration/check.py` passed (`19/19`, exact restoration after reverse application).
- **4-way TCP `{uncompressed, compressed} × {unencrypted, encrypted}` matrix**: all 4 tests in `horizon-client-lib` passed (`owner_split_both_directions_over_tcp_compression_encryption_matrix` `0.11s`, `owner_batch_tcp_completion_compression_encryption_matrix` `0.01s`, `owner_play_split_both_directions_cross_tcp_compression_encryption_matrix` `0.07s`, `outbound_actual_preparation_split_tcp_compression_encryption_and_reassembly` `0.01s`).
1. **Proof 1 (`live_lifecycle_task_timeout_against_real_server`, `1.43s`, PASS)**:
   - Stalled server→client bytes mid-configuration after 600 bytes with `task_timeout_ms=1000`, `reconnect_max_attempts=0`.
   - Terminated cleanly at `1254 ms`: `ended=Some("configuration/idle: configuration_task_timeout")`, `joined=false`, `reconnecting=false`.
   - Immediate fresh direct connection recovered cleanly (`joined=true`, `decode_errors=0`, `task_graph_ok=true`, all 4 stock tasks + `neoforge-server.toml`).
2. **Proof 2 (`live_lifecycle_malformed_payload_against_real_server`, `0.18s`, PASS)**:
   - Injected a malformed/pre-setup compressed-under-threshold `neoforge:extensible_enum_data` frame (`[0x80]`) right after `"neoforge:network"` appeared in the server's `minecraft:register` listing.
   - Failed closed with `joined=false`, `reconnecting=false`, `task_graph_ok=false`, `ended=Some("configuration/neoforge:extensible_enum_data: \"compatibility_payload_rejected\"")` (`State("configuration task before modded setup")`).
3. **Proof 3 (`live_lifecycle_unsupported_and_mismatch_against_real_server`, `0.23s`, PASS)**:
   - **(a) Enum inventory mismatch** (locally extended entry vs unextended stock NeoForge 21.1.248): failed closed with `joined=false`, `reconnecting=false`, `task_graph_ok=false`, `ended=Some("configuration/neoforge:extensible_enum_data: \"compatibility_payload_rejected\"")` (`Invalid("extensible enum inventory mismatch")`).
   - **(b) Unsupported required mod channel** (`fixture_mismatch:required_v99`): real NeoForge `NetworkComponentNegotiator` rejected it and the client failed closed with `joined=false`, `reconnecting=false`, `ended=Some("configuration/neoforge:modded_network_setup_failed: \"compatibility_payload_rejected\"")`.
4. **Proof 4 (`live_lifecycle_mid_write_failure_against_real_server`, `0.33s`, PASS)**:
   - Abruptly dropped both TCP halves of the proxy after `Joined` + first chunk while sending outbound `ChatCommand("list")` and `SetCarriedItem { slot: 1 }`.
   - Terminated cleanly with no hang or panic (`ended=Some("Connection closed by the server")`).
5. **Proof 5 (`live_lifecycle_clean_reconnect_with_compression_against_real_server`, `0.28s`, PASS)**:
   - Live server with `network-compression-threshold=256`.
   - Epoch 1: `epoch=1`, `joined=true`, `9` chunks, `/list` reply, `0` unknown IDs, `0` decode errors, `neoforge-server.toml` applied.
   - `managed.reconnect_now()` preserving the exact profile → Epoch 2: `epoch=2`, `serial=3`, `joined=true`, `9` chunks, `/list` reply, `0` unknown IDs, `0` decode errors, `neoforge-server.toml` applied.
6. **Teardown**: `java_after=0`, `listeners_after=`, `mods_after=0`.
