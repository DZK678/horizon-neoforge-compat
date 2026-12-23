# Sunrise integration

> **Status: in progress.** The pin, the patch tooling, its tests and the workflow exist. The
> patch itself, `integration/sunrise/sunrise-neoforge.patch`, is not in the repository until the
> port is finished, and `check.py` and `check_full.py` fail without it. No Sunrise build has
> joined a NeoForge server. The tracker and the proofs in this repository are about Horizon.

[Issue #52](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/issues/52)
ports the NeoForge patch from Horizon to [Sunrise](https://github.com/sunrise-org/sunrise). The
target stays Minecraft 1.21.1, protocol 767, NeoForge 21.1.248. The Horizon integration stays
as it is, and `src/` does not change: both engines use the same core crate and the same
companion.

Sunrise is patched at `dca5dfb078b2274d7c4fbae886736a347d5dfae9`. Like the pinned Horizon it
implements Minecraft 26.3, protocol 777, but it has no adapter for older servers. The 1.21.1
adapter is therefore ported from Horizon `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, without its
server side and without the versions a 1.21.1 join does not need.

Read [integration/sunrise/NOTICE.md](../integration/sunrise/NOTICE.md) before distributing
anything: the licences involved do not fit together until the LGPL parts are also offered under MIT.

## Files

| Path | Purpose |
| --- | --- |
| `provenance/sunrise.json` | The Sunrise pin, SHA-256 of the files the port reads or changes, and the same for the adapter's Horizon source |
| `integration/sunrise/make_patch.py` | Generates the patch from the pinned checkout and an edited tree |
| `integration/sunrise/check.py` | Verifies the pin, applies and reverses the patch in isolation, runs the structure contracts and the tests that need only `rustc` |
| `integration/sunrise/contracts.py` | The structure and ordering contracts |
| `integration/sunrise/check_full.py` | Builds the patched engine with the companion and runs the selected engine suites |
| `integration/sunrise/test_*.py` | Tests of these scripts, without an engine |
| `integration/compat_bridge.rs`, `integration/bridge_contract_tests.rs` | The companion and its tests, shared with Horizon and copied unchanged into the scratch tree |
| `.github/workflows/sunrise-full.yml` | The full check on GitHub's runners |

The scripts import the Horizon helpers from `integration/check.py` and
`integration/check_full.py`.

## Where the code went

| Horizon | Sunrise |
| --- | --- |
| `horizon-protocol/src/connection.rs` | `sunrise-protocol/src/connection.rs` and `connection/` |
| `horizon-protocol/src/adapter.rs`, `adapter/` | `sunrise-protocol/src/adapter.rs`, `adapter/` |
| `horizon-client/src/net/queued_writer.rs` | `sunrise-sim/src/raw_payloads/queued_writer.rs` |
| `ConnectionLedger` in `horizon-client/src/net/ordered_owner.rs` | `sunrise-sim/src/raw_payloads/connection_ledger.rs` |
| `horizon-client/src/reconnect.rs` | `sunrise-reconnect/src/policy.rs`, `lib.rs`; `ProfileTag` and the `RetryPolicy` trait in `sunrise-hooks/src/connection.rs` |
| `horizon-client/src/net.rs` | `sunrise-client/src/net.rs`, `net/configuration.rs` |
| `horizon-client/src/net/{early_configuration,ordered_owner,launcher_runtime}.rs` | the same names under `sunrise-client/src/net/` |

`sunrise-client-lib` is the package that compiles `net.rs`: its manifest points at
`crates/sunrise-client/src/client_lib.rs`. The network unit tests, the companion and its tests
therefore run with `-p sunrise-client-lib`, not `-p sunrise-client`. They need no feature flag
besides `--no-default-features`, which leaves out sound, and `neoforge-companion`, explained below: the package's dev-dependencies on itself
and on the lower crates turn on the test features. Tests moved with their code: the writer's and the
ledger's run in `sunrise-sim`, the reconnect policy's in `sunrise-reconnect`.

## The two crate inversions

In Horizon the writer and the reconnect policy were part of the client and could use its types.
In Sunrise they are in crates below it, and dependencies only point down.

- **Traffic ledger.** The queued writer charges every play packet to the connection's ledger, so
  `ConnectionLedger` and `ConnectionLimits` live beside the writer in `sunrise-sim`. The client
  re-exports them. There is still one ledger per explicit connection.
- **Reconnect profile.** `sunrise-reconnect` decides whether to try again but cannot know
  `early_configuration::Profile`. It keeps an opaque tag, a 32-byte fingerprint with the profile's
  attempt limit. The client maps the tag back to its profile, and refuses when it cannot.
  `launcher_runtime.rs` may not use `sunrise-reconnect` either, so it gets the policy through the
  `RetryPolicy` hook of `sunrise-hooks`.

`contracts.py` checks both directions.

The launcher's unit tests use the real policy, so the patch adds one dev-dependency,
`sunrise-client-lib` -> `sunrise-reconnect`, to that manifest and to `Cargo.lock`. `check.py` and
`check_full.py` refuse any other change to a manifest or the lock, apart from the empty feature
`neoforge-companion`. It compiles the unit tests that need the companion. `check_full.py` turns it on
after wiring the companion; without it a plain `cargo test` works in a patched tree.

The shared contract tests call Horizon's launcher in five places. `check_full.py` adapts those calls in
its scratch copy, because Sunrise's launcher takes its retry policy from outside and its host runs the
phase changes. It refuses if the number of call sites changes.

## Differences from Horizon

- Sunrise acknowledges a phase change on the main thread, Horizon on the network thread. Between
  reading StartConfiguration and that acknowledgement, a play send on an explicit connection is
  refused without being charged and without closing the connection. The writer skips a single play
  packet that became stale; a stale batch somebody waits for still ends the connection.
- Payloads framed ahead of time and droppable payloads are refused on explicit connections: they
  would bypass the adapter, the phase check and the ledger.
- Only an explicit profile selects the 1.21.1 adapter. There is no status ping to find out a
  server's version, and the server list still shows such a server as incompatible.
- As in Horizon, a host name on port 25565 follows its `_minecraft._tcp` SRV record. An allowed
  transfer target such as `example.org:25565` can therefore lead to another address.

These are the design decisions for the port, not test results.

## Regenerate the patch

`PIN` is a clean checkout of the pinned commit, `EDITED` a worktree, clone or plain copy with the
port applied.

```sh
python3 integration/sunrise/make_patch.py PIN EDITED
```

The file list comes from Git's comparison of `EDITED` with the pin, new files included. The script
writes neither tree and refuses deletions, mode changes, binary files and changes outside the
engine crates and Sunrise's import records. It adds missing hashes of edited files to
`provenance/sunrise.json`. Refresh `SHA256SUMS` afterwards. `--check` writes nothing and fails
unless the committed patch is exactly what `EDITED` generates.

## Check it

```sh
python3 -m unittest discover -s integration -p 'test_*.py' -v   # both engines' script tests
python3 integration/sunrise/check.py PIN
python3 integration/sunrise/check_full.py PIN --scratch NEW_DIRECTORY
```

`check_full.py` keeps its scratch directory with `full-check.log`. It needs the dependencies in
`CARGO_HOME` (`cargo fetch --locked` in `PIN`) and the native packages the workflow installs. Its
minimum test counts are in `MINIMUM_PASSED`. They are provisional until the port is integrated; never
lower them to pass. A pass is not a server join.
