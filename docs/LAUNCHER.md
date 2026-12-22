# Opt-in launcher and runtime wiring (`GOAL.md` Step 25, `launcher`)

Scope: **Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248** only, against pinned Horizon `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.

This step adds opt-in launcher/runtime profile validation and lifecycle coordination so an explicit NeoForge connection preserves its exact profile across **reconnect**, **attested transfer**, and **reconfiguration** with **no vanilla fallback**.

## Preserved safeguards

- Both production finish refusals remain intact:
  - `src/loader.rs::Loader::finish_configuration` and `src/task_order.rs::ConfigurationTaskRunner::finish_configuration` always refuse.
  - `early_configuration.rs::Endpoint::finish` keeps `Err(Failure("modded_play_boundary_not_implemented"))`.
  - `net.rs` keeps `#[cfg(not(test))] unreachable!("owner retains the modded-play safety latch");`.
- Default opt-outs remain disabled: `LaunchProfile::new` and `Profile::neoforge` default to `TransferPolicy::Refuse` and `split_opt_in = false` / `split: None`.
- `CompatFactory` keeps `Loader::new` (no invented flags, enums, or split grants).
- The `test-profile` Cargo feature remains isolated to `[dev-dependencies]` / `#[cfg(test)]`.
- No Minecraft server was started or joined; tracker remains at **84/100 (`CANNOT JOIN`)** until hosted CI validates the merged SHA.

## Core module (`src/launcher.rs`)

- **`ServerTarget`**: strict canonicalizer/parser for `host`, `host:port`, `[ipv6]`, `[ipv6]:port`, and wire `(host, port)`. Rejects empty/overlong hosts, non-ASCII/control characters, URI delimiters (`/`, `\`, `@`, `?`, `#`), `friend:` invites, stray brackets, unbracketed IPv6, and ports outside `1..=65535`.
- **`TransferPolicy`**: defaults to `Refuse`. `RetainExactProfile { allowed_targets, max_hops }` requires 1..=64 unique attested targets and `max_hops` in `1..=8`.
- **`ReconnectPolicy`**: bounded `max_attempts` (default `5`, max `16`). Preserving the exact profile across retries is an unconfigurable invariant.
- **`LaunchProfile`**: exact baseline (`1.21.1`, `767`, `21.1.248`), non-zero 32-byte `pack_sha256`, bounded unique non-reserved adapters (max `1_024`), redacted `Debug`/`summary()`, deterministic strict `key=value` format (`parse_kv`/`to_kv`, max `65_536` bytes and `2_048` lines, with canonical serialized size/line bounds enforced in constructors, mutators, `validate()`, and `parse_kv()` so `parse_kv -> to_kv` round-trips never exceed `MAX_PROFILE_TEXT_BYTES`), and strict `--neoforge-profile <path>` parser (`parse_cli_profile_path`) rejecting `--test-profile`, `--skip-finish-refusal`, and `--allow-vanilla-fallback`.
- **`classify_disconnect`**: fails closed on every NeoForge/loader/finish/transfer/policy error prefix, `disconnect.transfer`, `neoforge.network.*`, `"unsupported common network version"`, and unknown server reasons; permits retry only for transient transport failures and server availability disconnects.
- **`LauncherRuntime`**: owns `TaskOrderLifecycle`, enforces profile deadline ceilings, bounds cookies (`64` keys, `5_120` bytes each), keeps cookies/connection ID across reconfiguration with a fresh monotonic epoch, carries cookies only across attested transfers (with monotonic connection ID, fresh epoch, and hop count), wipes cookies and hops on disconnects/refused transfers/reconnects/close, and poisons further operations after `close()`.
- **Offline CLI (`compat-inspect launcher-profile FILE`)**: validates a profile file with bounded reads, prints a redacted summary plus `NOT joined; production finish refusals remain`, and exits `2` on invalid input.

## Horizon engine patch (`integration/horizon-early-configuration.patch`)

- **`net/early_configuration.rs`**: adds `TransferTarget`, `TransferPolicy` (default `Refuse`), `PendingTransfer`, `ConfigurationLimits::task_timeout` (validated `<= epoch_lifetime`), `Profile::with_task_timeout`, `Profile::with_reconnect_max_attempts` (default `5`, max `16`, included in `matches_identity`), `Profile::with_transfer_targets`, `Profile::allows_transfer`, and read-only profile identity accessors.
- **`net/ordered_owner.rs`**: adds `OrderedOwner::has_pending_split()`, carries `transfer_hops` plus the `PendingTransfer` slot on `ExplicitConnection`, and enforces `configuration_task_timeout` on idle polls and `finish()` (only non-control traffic or host completions refresh task progress; `minecraft:register`/`minecraft:unregister` never extend it).
- **`net.rs`**: adds `Session::connect_neoforge_lan`, `Session::connect_neoforge_transferred`, `neoforge_profile`, `is_explicit_neoforge`, `transfer_hops`, and `take_neoforge_transfer`; rejects `friend:` invites and unattested/`transfer_hops == 0`/LAN transfers before opening any socket; bounds `StoreCookie` (`64` keys, `5_120` bytes, valid identifier) on explicit connections; checks `incomplete_split_at_transfer` and `allows_transfer` in both configuration and play `Transfer` arms, recording `PendingTransfer` without ever publishing `Event::Transfer`; clears pending transfers on `Session::disconnect`.
- **`reconnect.rs`**: adds `"disconnect.transfer"`, `"neoforge.network."`, `"unsupported common network version"`, and explicit NeoForge refusal codes to non-retryable lists; enforces `reconnect_max_attempts` (honoring `0` as no automatic retries and clamping backoff delays beyond `DELAYS` to 60 seconds via `Retry::max_attempts`); tracks `Option<TrackedNeoforgeProfile>` across retries (preserving identity, resetting attempts on address/LAN/profile changes or manual `reset()`).
- **`net/launcher_runtime.rs`**: adds `LaunchConfig` (defaulting `auto_reconnect` to `profile.reconnect_max_attempts() > 0`), `ManagedEvent`, and `ManagedSession` driving `Session::connect_neoforge`, `Session::connect_neoforge_lan`, and `Session::connect_neoforge_transferred` exclusively (zero calls to vanilla `Session::connect`, `Session::connect_lan`, or `Session::connect_transferred`). Enforces `profile.reconnect_max_attempts() > 0` before scheduling retries even if `with_auto_reconnect(true)` was set, carries cookies only across approved transfers, refuses profile-less `Event::Transfer`, verifies profile identity on every transfer/reconnect retry, wipes cookies on disconnect, and closes/resets cleanly on `disconnect()` / `close()` / `Drop`.

## Companion wiring (`integration/compat_bridge.rs`)

- Adds `build_engine_profile(launch, registrations, split_handler)` validating `LaunchProfile`, enforcing exact consistency between `split_opt_in` and `split_handler`, propagating `TransferPolicy`, `task_timeout_ms`, and `reconnect_policy.max_attempts`, checking `epoch_lifetime_ms <= 120_000`, and constructing a production `CompatFactory` profile.
- Adds `#[cfg(test)] build_test_play_engine_profile(...)` strictly inside unit-test builds with the same `task_timeout_ms` and `reconnect_policy.max_attempts` propagation so `test-profile` isolation remains enforced by `check_full.py`.

## Limits

- Offline unit tests, patch/bridge checks, and scripted TCP tests only; **no live NeoForge 21.1.248 server was run**.
- Production client still cannot join; steps 26–29 (`baseline-join`, `fixture-join`, `live-lifecycle`, `finish-proof`) remain ahead. Closed on verified hosted run `50815126506` (commit `24a8c444eeb23c92cd5c6e78b07d34b74177a1b0`; see `docs/validation-launcher-hosted.md`). Tracker moves to **86/100; CANNOT JOIN.**
