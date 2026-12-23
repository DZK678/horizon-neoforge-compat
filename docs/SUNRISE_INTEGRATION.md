# Sunrise integration

> **Status: ported, licence open.** The patched engine and the unchanged companion build and pass
> the engine suites, and the same tests join an isolated NeoForge 21.1.248 server (see "Live
> tests"). No Sunrise *window* has joined one. The tracker in this repository is about Horizon.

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
| `integration/sunrise/PROVENANCE.md`, `NOTICE.md` | Where the code comes from, and the licence question |
| `integration/sunrise/lint_report.py` | Judges Clippy on the patched crates: only files the patch changes count |
| `integration/sunrise/test_*.py` | Tests of these scripts, without an engine |
| `integration/compat_bridge.rs`, `integration/bridge_contract_tests.rs` | The companion and its tests, shared with Horizon and copied unchanged into the scratch tree |
| `.github/workflows/sunrise-full.yml` | The full check and Sunrise's own lint rules on GitHub's runners |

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

The shared contract tests use Horizon's names in eleven places. `check_full.py` adapts them in its
scratch copy: Sunrise's launcher takes its retry policy from outside, its host runs the phase changes,
`Writer` lives in `sunrise-core`, `Event::Reconfigured` has named fields, and 1.21.1 is the only
adapter. It refuses if the number of call sites changes.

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

## Known limits

- A mod's recipe serializer has no length on the wire, so one of them drops the whole recipe
  list. A mod's item as a villager's result drops that villager's offers. Both are reported to the
  game as skipped packets, not lost silently.
- A mod's dimension keeps its size and light but otherwise looks like the Overworld. Custom biome
  colours are lost, as in Horizon.
- A data pack that overrides a vanilla wolf variant or armour trim material loses that override.
- Horizon's item, block and sound id tables are used as they are. The live tests cover a few of
  their ids; nothing compares all of them with Sunrise's names.
- The window does not use `splash_sound` or `server_version()` yet, so a few client-side details
  follow 26.3. A host also has to handle `Retry::NowExplicit` to reconnect under a profile.

## Live tests

[integration/sunrise/live-21.1.248.txt](../integration/sunrise/live-21.1.248.txt) has the
evidence. The procedure is the one in [tests/loopback/OPERATOR.md](../tests/loopback/OPERATOR.md)
and section 4 of [RELEASE_REPRO.md](RELEASE_REPRO.md): the same servers, the same test names and
`HORIZON_*` variables, with `-p sunrise-client-lib --no-default-features --features
neoforge-companion --lib` in a tree made by `check_full.py`.

`live_lifecycle_malformed_payload_against_real_server` needed a fix in its test proxy. At the
documented compression threshold of 256 the proxy could not see channel names in compressed
frames, so it never injected its payload. The Horizon patch has the same proxy.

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
minimum test counts are in `MINIMUM_PASSED`. Never lower them to pass. A pass is not a server join.
