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

1. **Verify the pinned Horizon patch and workspace build** (mirrors `.github/workflows/horizon-full.yml`):
   ```bash
   python3 integration/check_bridge.py --target x86_64-unknown-linux-gnu
   ```
2. **Launcher profile selection (`docs/LAUNCHER.md`)**:
   - The Horizon launcher selects the NeoForge `21.1.248` profile via `NeoForgeProfile` / `ProfileConfig` (`src/launcher.rs`).
   - Production defaults remain **vanilla-safe**: NeoForge compatibility is opt-in per profile, and bare `Loader::finish_configuration` remains an unconditional refusal.
   - Modded play entry requires the proven `ConfigurationTaskRunner::finish_configuration` gate (all 4 stock host modules installed + task graph verified).
   - Never store Microsoft/Mojang auth tokens, `.minecraft` accounts, or proprietary game JARs inside the repository.

## 4. Isolated Live NeoForge `21.1.248` Test Procedure

Full operator steps are in `tests/loopback/OPERATOR.md` and `docs/validation-finish-proof-live.md`. Summary:

1. **Install an isolated NeoForge `21.1.248` dedicated server** in a throwaway directory outside the repository using Eclipse Temurin JDK 21 (`neoforge-21.1.248-installer.jar --installServer`).
2. **Configure `server.properties`** for isolated local testing:
   - `online-mode=false`
   - `server-ip=127.0.0.1`
   - `server-port=25565` (or another free loopback port)
   - Accept `eula.txt` locally (never commit `eula.txt` or server files).
3. **Build the unmodified loopback echo fixture** (`tests/loopback/echo_mod/`) and copy `horizon-loopback-echo-0.0.0.jar` into the server's `mods/` directory when running the echo-fixture play test.
4. **Run the ignored live tests against the patched Horizon workspace**:
   ```bash
   HORIZON_NEOFORGE_LIVE_ADDR=127.0.0.1:25565 \
     cargo test --manifest-path /path/to/patched-horizon/Cargo.toml \
     -p horizon_network --test ordered_owner_tests -- --ignored --nocapture
   ```
   - `live_vanilla_regression_against_real_server` — verifies vanilla-safe behavior with NeoForge disabled.
   - `live_finish_proof_against_real_server` — completes all 7 stock configuration tasks, crosses the production finish gate, enters Play, and completes the `horizon_test:echo` round-trip.
   - `live_lifecycle_reconfigure_and_reconnect_against_real_server` — proves clean epoch reset on reconfiguration/reconnect.
   - `live_lifecycle_malformed_payload_against_real_server` — proves fail-closed abort on malformed `neoforge:extensible_enum_data`.

> **Retained-log caveat (tracked in [Issue #50](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/issues/50)):** PR #49 (`17f244f`) updated `spawn_malformed_inject_proxy` in `integration/horizon-early-configuration.patch` (`ordered_owner_tests.rs`) so `live_lifecycle_malformed_payload_against_real_server` injects `[0x80]` on `neoforge:extensible_enum_data` *after* modded setup completes rather than before. Because Step 30 does not require a live server run (`GOAL.md`), the retained logs `integration/live-lifecycle-21.1.248.txt` and `integration/live-finish-proof-21.1.248.txt` still contain the pre-PR-#49 `State("configuration task before modded setup")` line until the next live server run refreshes them.

## 5. Failure Triage

| Symptom / Error | Likely Cause | Action |
|---|---|---|
| `Error::Baseline(_)` | Server or profile is not MC `1.21.1` / protocol `767` / NeoForge `21.1.248`. | Confirm server installer version (`21.1.248`) and profile pin; do not relax `MINECRAFT`/`PROTOCOL`/`NEOFORGE`. |
| `Error::UnsupportedTask("configuration completion/play")` | Bare `Loader::finish_configuration` called, or one of the 4 stock host modules (`config_files`, `data_maps`, `extensible_enums`, `feature_flags`) is missing, or runner is already closed/failed. | Route finish through `ConfigurationTaskRunner::finish_configuration` with all 4 stock host modules installed. |
| `Error::State("cannot enter play while adapter completion barriers are pending")` | An adapter opened a `CompletionBarrierId` during configuration and did not call `complete_barrier` before `enter_play`. | Drain all adapter barriers before calling `ActiveAdapterHost::enter_play`. |
| `Error::UnsupportedTask` on custom channel | Channel was not offered in `with_extra_registrations` or not selected by the server in `neoforge:network`, or namespace is reserved (`minecraft`, `neoforge`, `c`, `horizon`). | Verify channel ID/version/phase matches the server and uses a non-reserved namespace. |
| `sha256sum --check SHA256SUMS` fails | Tracked file modified without refreshing `SHA256SUMS` or CRLF line endings introduced. | Normalize LF endings and regenerate `SHA256SUMS` before committing. |
| `python3 progress/report.py --check` fails | `progress/compatibility.json` or `progress/report.py` edited without regenerating `COMPATIBILITY_PROGRESS.md`. | Run `python3 progress/report.py` and commit the updated `COMPATIBILITY_PROGRESS.md`. |
| `No space left on device` during `cargo test` | Default `target/` directory on a constrained filesystem. | Set `CARGO_TARGET_DIR=/tmp/cargo-target` (and `CARGO_INCREMENTAL=0`) outside the repo tree. |
