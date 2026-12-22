# Release & Isolated Reproduction Guide (`release-repro`)

This document is the clean-room procedure to build, verify, and run the pinned Horizon NeoForge `1.21.1` compatibility layer without committing user credentials, Microsoft accounts, or proprietary Minecraft/NeoForge game assets.

## 1. Pinned Baseline & Tested Checkpoints

| Component | Pinned Value |
|---|---|
| Minecraft | `1.21.1` (Java protocol `767`) |
| NeoForge | `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`, ModLauncher `11.0.5+main.901c6ea8`) |
| Upstream Horizon pin | `https://github.com/rdbtCVS/horizon` at `ae632edf48f6cae3ba52a5c81523ec712488c9cc` |
| Hosted CI toolchain | Rust `1.97.0` (`rustc 1.97.0 (2d8144b78 2026-07-07)`), Eclipse Temurin JDK `21.0.13.1+2-LTS` |
| Latest hosted full-engine CI run | [Actions run #50815126506](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50815126506) (tested SHA `24a8c444eeb23c92cd5c6e78b07d34b74177a1b0`, log `integration/hosted-50815126506-full-check.txt`) |
| Step 29 live finish-proof checkpoint | Base SHA `e232a57669050cde6656ee22470c973ed64408d2` (`docs/validation-finish-proof-live.md`, `integration/live-finish-proof-21.1.248.txt`) |
| Step 30 readiness base SHA | `17f244f2953855f9926aba1868ed3faaafeeef82` (PR #49 on `feat/neoforge-21.1.248-early-handshake`) |
| Loopback echo fixture JAR | `horizon-loopback-echo-0.0.0.jar`, SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc` (built from `tests/loopback/echo_mod/`, never committed) |

## 2. Offline Crate, Fixture, and Progress Verification (No Server Required)

Every crate test, example, bridge self-test, fixture generator check, and tracker check runs offline with zero Minecraft assets:

```bash
cargo fmt --check
cargo test --offline --locked
cargo test --offline --locked --release
cargo run --offline --locked --example minimal_adapter
cargo clippy --offline --locked --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --offline --locked --no-deps
python3 -m unittest discover -s progress -p 'test_*.py' -v
python3 -m unittest discover -s integration -p 'test_*.py' -v
python3 fixtures/generate.py --check
python3 progress/report.py --check
sha256sum --check SHA256SUMS
```

## 3. Patched Horizon Engine Build & Profile Selection

The compatibility bridge and Horizon patch live under `integration/` (LGPL-3.0-or-later; see `integration/NOTICE.md` and `THIRD_PARTY_NOTICES.md`).

1. **Isolated bridge harness vs. full patched Horizon workspace**:
   - **Isolated bridge verification (offline, no Horizon clone or sockets)**:
     ```bash
     python3 integration/check_bridge.py
     ```
     Builds and tests `integration/compat_bridge.rs` + `integration/bridge_contract_tests.rs` in an isolated temporary Cargo harness; does **not** build the full Horizon engine.
   - **Full patched Horizon workspace build & selected engine suites** (mirrors `.github/workflows/horizon-full.yml`; `check_full.py` never clones upstream Horizon itself and requires an existing pinned source checkout plus a separate, non-existent `--scratch` directory):
     ```bash
     # 1. Share one explicit CARGO_HOME across fetch, full verification, and live runs:
     export CARGO_HOME=/path/to/neoforge-cargo

     # 2. Obtain the exact pinned Horizon source checkout and locked dependencies:
     git init /path/to/horizon-pin
     git -C /path/to/horizon-pin remote add origin https://github.com/rdbtCVS/horizon.git
     git -C /path/to/horizon-pin fetch --depth 1 origin ae632edf48f6cae3ba52a5c81523ec712488c9cc
     git -C /path/to/horizon-pin checkout --detach FETCH_HEAD
     cargo fetch --manifest-path /path/to/horizon-pin/Cargo.toml --locked

     # 3. Build and verify in a NEW, separate scratch directory (retained after the run):
     python3 integration/check_full.py /path/to/horizon-pin --scratch /path/to/patched-horizon
     ```
     Copies and patches the pinned Horizon workspace into `/path/to/patched-horizon`, wires `neoforge_compat_bridge`, and runs the selected engine suites (`neoforge_compat_bridge::tests::`, `early_configuration`, `ordered_owner_tests`, `launcher_runtime_tests`, and the 4-way TCP compression×encryption matrix). Optional: run with `--disk-preflight-only` before cloning to check free space on the scratch filesystem.
2. **Launcher profile selection (`docs/LAUNCHER.md`)**:
   - The Horizon launcher selects the NeoForge `21.1.248` profile via `NeoForgeProfile` / `ProfileConfig` (`src/launcher.rs`).
   - Production defaults remain **vanilla-safe**: NeoForge compatibility is opt-in per profile, and bare `Loader::finish_configuration` remains an unconditional refusal.
   - Modded play entry requires the proven `ConfigurationTaskRunner::finish_configuration` gate (all 4 stock host modules installed + task graph verified) and explicit `Profile::with_verified_play_gate()`.
   - Never store Microsoft/Mojang auth tokens, `.minecraft` accounts, or proprietary game JARs inside the repository.

## 4. Isolated Live NeoForge `21.1.248` Test Procedure

Full operator steps are in `tests/loopback/OPERATOR.md`, `tests/loopback/run_client.sh`, and `docs/validation-finish-proof-live.md`. Summary:

1. **Install an isolated NeoForge `21.1.248` dedicated server** in a throwaway directory outside the repository using Eclipse Temurin JDK 21 via the verified setup script (`tests/loopback/prepare_server.sh <server-dir> <jdk-home>`), which verifies the pinned SHA-256 digest from `provenance/loopback-21.1.248.json` before executing `neoforge-21.1.248-installer.jar`. If running the installer manually, verify its SHA-256 digest with `sha256sum -c` before running `java -jar`.
2. **Configure `server.properties`** for isolated local testing:
   - `online-mode=false`
   - `server-ip=127.0.0.1`
   - `server-port=25565` (or another free loopback port)
   - `network-compression-threshold=256`
   - Accept `eula.txt` locally (never commit `eula.txt` or server files).
3. **Run stock-server live tests (`mods/` empty)** against the prepared patched Horizon workspace (`horizon-client-lib --no-default-features --lib`) with the same `CARGO_HOME` and `--offline --locked` (note: `HORIZON_WORLD_EXPECT=content` requires preparing the test world and running the timed server console commands documented in `tests/loopback/OPERATOR.md`):
   ```bash
   # Step 29 production baseline join + content decode proof (no with_test_only_play):
   HORIZON_LOOPBACK_ADDR=127.0.0.1:25565 HORIZON_WORLD_EXPECT=content \
     cargo test --offline --locked --manifest-path /path/to/patched-horizon/Cargo.toml \
     -p horizon-client-lib --no-default-features --lib \
     live_step29_production_baseline_join_and_content -- --ignored --nocapture

   # Step 28 lifecycle & error-handling proofs (5 tests against stock server):
   HORIZON_LOOPBACK_ADDR=127.0.0.1:25565 \
     cargo test --offline --locked --manifest-path /path/to/patched-horizon/Cargo.toml \
     -p horizon-client-lib --no-default-features --lib \
     live_lifecycle_ -- --ignored --nocapture --test-threads=1
   ```
   The 5 stock-server `live_lifecycle_*` tests are `live_lifecycle_task_timeout_against_real_server`, `live_lifecycle_malformed_payload_against_real_server`, `live_lifecycle_unsupported_and_mismatch_against_real_server`, `live_lifecycle_mid_write_failure_against_real_server`, and `live_lifecycle_clean_reconnect_with_compression_against_real_server`.
4. **Run echo-fixture live test (`horizon-loopback-echo-0.0.0.jar` in `mods/`)**:
   Build the unmodified loopback echo fixture (`tests/loopback/echo_mod/`), copy `horizon-loopback-echo-0.0.0.jar` into the isolated server's `mods/` directory, restart the server (with the `HORIZON_WORLD_EXPECT=content` world setup and console actions from `tests/loopback/OPERATOR.md`), and run:
   ```bash
   HORIZON_LOOPBACK_ADDR=127.0.0.1:25565 HORIZON_WORLD_EXPECT=content \
     cargo test --offline --locked --manifest-path /path/to/patched-horizon/Cargo.toml \
     -p horizon-client-lib --no-default-features --lib \
     live_step29_production_fixture_join_echo_and_content -- --ignored --nocapture
   ```
   This crosses the production finish gate, enters Play via `ProductionPlugRoute`, and exchanges `example_mod:echo` (`passthrough_echo=0`, server logs `HORIZON_LOOPBACK_ECHO ok`). For the baseline loopback runner script, see `tests/loopback/run_client.sh` (`HORIZON_LOOPBACK_PROFILE=stock|echo`).

> **Retained-log caveat (tracked in [Issue #50](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/issues/50)):** PR #49 (`17f244f`) updated `spawn_malformed_inject_proxy` in `integration/horizon-early-configuration.patch` (`ordered_owner_tests.rs`) so `live_lifecycle_malformed_payload_against_real_server` injects `[0x80]` on `neoforge:extensible_enum_data` *after* modded setup completes rather than before. Because Step 30 does not require a live server run (`GOAL.md`), the retained logs `integration/live-lifecycle-21.1.248.txt` and `integration/live-finish-proof-21.1.248.txt` still contain the pre-PR-#49 `State("configuration task before modded setup")` line until the next live server run refreshes them.

## 5. Failure Triage

| Symptom / Error | Likely Cause | Action |
|---|---|---|
| `Error::UnsupportedBaseline` | Server or profile is not MC `1.21.1` / protocol `767` / NeoForge `21.1.248`. | Confirm server installer version (`21.1.248`) and profile pin; do not relax `MINECRAFT`/`PROTOCOL`/`NEOFORGE`. |
| `Error::UnsupportedTask("configuration completion/play")` | Bare `Loader::finish_configuration` called, or one of the 4 stock host modules (`config_files`, `data_maps`, `extensible_enums`, `feature_flags`) is missing, or runner is already closed/failed. | Route finish through `ConfigurationTaskRunner::finish_configuration` with all 4 stock host modules installed. |
| `Error::State("cannot enter play while configuration barriers are pending")` | An adapter opened a `CompletionBarrierId` during configuration and did not call `complete_configuration_barrier` before `finish_configuration` / `enter_play`. | Drain all configuration barriers via `complete_configuration_barrier` before finishing configuration and calling `ActiveAdapterHost::enter_play`. |
| `Error::UnsupportedTask` on custom channel | Channel was not offered in `with_extra_registrations` or not selected by the server in `neoforge:network`, or namespace is reserved (`minecraft`, `neoforge`, `c`, `horizon`). | Verify channel ID/version/phase matches the server and uses a non-reserved namespace. |
| `sha256sum --check SHA256SUMS` fails | Tracked file modified without refreshing `SHA256SUMS` or CRLF line endings introduced. | Normalize LF endings and regenerate `SHA256SUMS` before committing. |
| `python3 progress/report.py --check` fails | `progress/compatibility.json` or `progress/report.py` edited without regenerating `COMPATIBILITY_PROGRESS.md`. | Run `python3 progress/report.py` and commit the updated `COMPATIBILITY_PROGRESS.md`. |
| `No space left on device` during `cargo test` | Default `target/` directory on a constrained filesystem. | Set `CARGO_TARGET_DIR=/tmp/cargo-target` (and `CARGO_INCREMENTAL=0`) outside the repo tree. |
