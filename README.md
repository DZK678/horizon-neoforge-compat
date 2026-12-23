# horizon-neoforge-compat

A Rust compatibility layer and reusable mod-adapter API that lets a [Horizon](https://github.com/rdbtCVS/horizon) client connect to **Minecraft 1.21.1 / NeoForge 21.1.248** servers—without installing any helper mod on the server.

> **Status:** **Rewrite-ready (100/100 baseline complete).** Stock NeoForge 21.1.248 configuration, verified production play entry, custom payload routing, and lifecycle recovery are proven against an isolated NeoForge 21.1.248 server. Separate Rust mod-rewrite crates can now build against the `adapter` API (`ADAPTER_CONTRACT_VERSION = 1`).

## Pinned Target

This repository targets one exact, source-audited baseline and fails closed (`Error::UnsupportedBaseline`) on anything else:

| Component | Pinned Version |
| --- | --- |
| Minecraft | `1.21.1` (Java protocol `767`) |
| NeoForge | `21.1.248` (FML `4.0.43`, NeoForm `20240808.144430`) |
| Upstream Horizon | `ae632edf48f6cae3ba52a5c81523ec712488c9cc` |
| Core Crate | Rust `1.85+` (Edition 2021, `#![forbid(unsafe_code)]`, zero runtime dependencies) |

## What This Repository Provides

- **NeoForge handshake & transport (`src/codec.rs`, `src/modded.rs`, `src/negotiation.rs`, `src/split.rs`)** — Bounded wire codecs for `c:version`, `c:register`, `neoforge:register`, `neoforge:network`, and opt-in `neoforge:split` packet fragmentation/reassembly, cross-checked against official 1.21.1 classfiles.
- **Stock configuration tasks (`src/config_files.rs`, `src/data_maps.rs`, `src/extensible_enums.rs`, `src/feature_flags.rs`, `src/task_order.rs`)** — Ordered execution and verification for NeoForge's stock configuration tasks (`sync_config`, `data_maps`, `enums`, `feature_flags`) and frozen registry synchronization (`src/registry.rs`, `src/registry_sync.rs`).
- **Bidirectional content translation (`src/blocks.rs`, `src/items.rs`, `src/entities.rs`, `src/recipes_tags.rs`, `src/resource_semantics.rs`, `src/content_transaction.rs`)** — Atomic, epoch-scoped semantic translation for blocks, chunks/palettes, items/components, entities, recipes, tags, and datapack resources.
- **Reusable mod-adapter API (`src/adapter.rs`)** — A stable contract (`ADAPTER_CONTRACT_VERSION = 1`) for separate Rust mod-rewrite crates to register configuration and play channels, coordinate async completion barriers, and handle clean disconnects/reconfigurations without touching the connection layer.
- **Horizon engine integration (`integration/`)** — A source patch and companion bridge for the pinned Horizon client, with vanilla-safe opt-in profile selection (`src/launcher.rs`) and a verified production finish gate.

## What This Repository Is Not

- **Not a Java mod loader.** Horizon is a native Rust client; this crate does not run JVM bytecode, load `.jar` files, or execute Mixins.
- **Not a bundle of rewritten mods.** Individual mod rewrites (such as Create, Ponder, or Sable) belong in their own separate crates that depend on `horizon-neoforge-compat`.
- **Not a universal 1.21.x or 70-mod compatibility claim.** Passing the 100/100 readiness gate means the shared connection and content foundation is ready for per-mod rewrites—each mod still requires its own protocol/content implementation and license review.
- **Outside the plug:** Fabric networking via Sinytra Connector, Simple Voice Chat's UDP voice transport, custom `IConfigurationTask` handlers, and server-side helper mods are intentionally out of scope.

## Quick Start

### 1. Run offline tests and the minimal adapter example

Everything in the core crate runs offline with no Minecraft assets or server required:

```sh
cargo test --offline --locked
cargo run --offline --locked --example minimal_adapter
```

For the full offline verification suite (release tests, Clippy, rustdoc, fixtures, tracker, and checksums):

```sh
cargo fmt --check
cargo test --offline --locked --release
cargo clippy --offline --locked --all-targets -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --offline --locked --no-deps
python3 fixtures/generate.py --check
python3 progress/report.py --check
sha256sum --check SHA256SUMS
```

### 2. Verify the Horizon bridge & patched engine

- **Isolated bridge check (offline, no Horizon checkout needed):**
  ```sh
  python3 integration/check_bridge.py
  ```
- **Full patched Horizon build and isolated live NeoForge 21.1.248 server tests:**
  Follow the step-by-step clean-room instructions in [docs/RELEASE_REPRO.md](docs/RELEASE_REPRO.md) and [tests/loopback/OPERATOR.md](tests/loopback/OPERATOR.md).

### 3. Sunrise port

The same patch is ported to [Sunrise](https://github.com/sunrise-org/sunrise) beside the Horizon one. Its engine tests join an isolated NeoForge 21.1.248 server; the game window has not. Its licence question is open. See [docs/SUNRISE_INTEGRATION.md](docs/SUNRISE_INTEGRATION.md).

## Writing a Mod Adapter

If you are building a separate Rust mod rewrite that talks to an existing NeoForge 21.1.248 mod on the server:

1. Start with the runnable example in [examples/minimal_adapter.rs](examples/minimal_adapter.rs) and its walkthrough in [docs/FIXTURE_EXAMPLE.md](docs/FIXTURE_EXAMPLE.md).
2. Review the lifecycle, channel rules, and `ContentSurface` boundaries in [docs/ADAPTER_API.md](docs/ADAPTER_API.md).
3. Complete the per-mod source, version, and license review checklist in [docs/SCOPE_AND_READINESS_REVIEW.md](docs/SCOPE_AND_READINESS_REVIEW.md).

## Repository Layout

| Path | Contents |
| --- | --- |
| `src/` | Zero-dependency Rust core crate (`horizon-neoforge-compat`) |
| `examples/` | Runnable `minimal_adapter.rs` demonstrating config/play channels and registry translation |
| `tests/` | Unit, codec, adapter, reference, and isolated loopback server test harnesses |
| `integration/` | Horizon source patch, companion bridge, and integration test drivers (LGPL-3.0-or-later) |
| `integration/sunrise/` | The Sunrise port: patch, checks, provenance and licence notice |
| `docs/` | Architecture specs, wire layouts, adapter API docs, reproduction guide, and validation logs |
| `fixtures/` & `provenance/` | Deterministic protocol fixtures and pinned upstream checksums |
| `GOAL.md` & `COMPATIBILITY_PROGRESS.md` | Authoritative scope rules and the 100/100 acceptance checklist |

## Licensing

This repository separates licensing by component:

- **Core crate (`src/`, `tests/`, `examples/`, `progress/`)**: [MIT License](LICENSE).
- **Horizon integration patch & bridge (`integration/`)**: **LGPL-3.0-or-later** — see [integration/NOTICE.md](integration/NOTICE.md).
- **Sunrise port (`integration/sunrise/`)**: its scripts are MIT. The patch combines LGPL and PolyForm Shield code and needs a licence change before it can be built on — see [integration/sunrise/NOTICE.md](integration/sunrise/NOTICE.md).
- **Upstream references**: NeoForge source (`LGPL-2.1-only`) and Minecraft 1.21.1 classfiles were inspected for protocol layout and reference testing only; no upstream game binaries, assets, or proprietary source are redistributed. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
