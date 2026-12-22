# Test-only play — GOAL.md step 3

A scripted stock NeoForge 21.1.248 peer drives the patched Horizon client's
actual `run` entry point over real TCP: handshake, login, explicit-profile
configuration, every stock configuration task the test profile supports,
the configuration finish, `Event::Joined`, and the actual play loop, which
answers a play keepalive until the peer disconnects. This happens only in
unit-test builds. **Both production finish refusals are unchanged. 32/100.
CANNOT JOIN.**

## Two independent gates, both compile-time

| Layer | Test-only path | Production path (unchanged) |
|---|---|---|
| Core crate | `Loader::finish_test_profile_configuration`, only with the off-by-default `test-profile` Cargo feature, and only on a loader built by `new_test_profile_stock_configuration`. | `Loader::finish_configuration` always refuses. |
| Engine patch | `Profile::with_test_only_play` and the branch that reads it exist only under `cfg(test)`. | `Endpoint::finish` ends in `Err(Failure("modded_play_boundary_not_implemented"))`; in `net.rs`, every non-test build hits `unreachable!` after a successful owner finish. |

The client reaches play only when both gates are open: a unit-test build, a
profile that opted in, and a bridge whose own test-profile finish succeeded.
Opening either gate alone is not enough. Tests cover each case:

- No engine opt-in: the latch refuses before any acknowledgement.
- Production `CompatFactory` with the opt-in: the bridge refuses.
- Each stock task missing in turn: the finish is refused.

### What "test-only" means here

It does not mean a production feature that someone opted out of.

- The core's `test-profile` feature reaches the client only through the
  client's `[dev-dependencies]`. `check_full.py` wires it there.
- Resolver 2 keeps dev-dependency features out of normal builds.
  `check_full.py` runs `cargo tree -e normal` and `-e normal,dev` and fails
  if the feature appears on a normal edge, or is missing from the dev one.
- The engine and companion test code is `#[cfg(test)]`. A shipped client
  binary contains neither the opt-in nor the test factory.
- The `check.py` structure tests pin each `cfg(test)` site, the single latch
  line, and the `cfg(not(test))` `unreachable!`.

## Files

- `src/negotiation.rs`, `src/loader.rs`: `State::Play`, reachable only
  through the feature-gated test finish. It checks four things: the stock
  profile, enum and flag data and ack both selected, both tasks checked, and
  the common version and register tasks both run or both skipped. Anything
  else fails the epoch.
- `integration/horizon-early-configuration.patch`: the engine changes above.
  `ordered_owner_tests.rs` gains `test_only_play::tests` (3 tests).
- `integration/compat_bridge.rs`: `TestPlayFactory`/`TestPlayBridge` and
  `stock_script`, all `cfg(test)`. `stock_script` holds the stock server's
  bodies: opening, negotiation against the stock channel table, and the
  `c:version`, `c:register`, enum and flag tasks. They are transcribed from
  `provenance/stock-configuration-21.1.248.json`, as
  `tests/stock_configuration.rs` does.
- `integration/bridge_contract_tests.rs`: 5 endpoint tests. They run both in
  the isolated `check_bridge.py` build and in the full build.
- `tests/stock_configuration.rs`: 6 core tests. They cover:
  - play for both pong orders;
  - production finish still refused;
  - other endpoints refused;
  - refusal until each task completes;
  - a dropped flag pair refused;
  - non-stock servers never reaching play.

## Limits

- Scripted peer, not a server. It sends no vanilla registry data, known
  packs, tags or world content. Play is checked only for a keepalive
  exchange and the server's disconnect. Spawn and chunks are step 6.
- Frozen registries, server config and data maps are still not offered by
  the test profile. A stock server sends none of them to this client
  (step 2 provenance).
- The production client still cannot finish configuration. Removing that
  refusal is step 7, after steps 4–6 pass on exact 21.1.248.
