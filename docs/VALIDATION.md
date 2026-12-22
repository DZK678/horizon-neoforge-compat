# Owner increment — idle deadline is absolute on the actual route (hosted validation PASSED; no points)

On the actual configure route (pipe and every TCP compression × encryption
cell), a partial split assembly now provably expires at the real reassembler's
absolute deadline with no further packet. Ordinary traffic, more fragments and
duplicate first fragments cannot extend it, and each new assembly gets its own
deadline. The clock is scaled ×100 in the test; the arithmetic is production.
44 ordered-owner tests. See NEXT_AGENT.md.
Hosted run 46344680011 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46344680011) PASSED at exact source 4a2aa579992cb0854b2159b04a10ffad3da3966a (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 5007592b31f8d08593230b9f0dfadae5394a69b8be29e2dd3770f23f448de15d. Retained integration/hosted-46344680011-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 44 ordered-owner (including owner_idle_deadline_is_absolute_and_replaced_per_assembly ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 13 patch structure tests and full-driver passed. Progress metadata runs 46344680048 (push) and 46344686817 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — terminal cleanup matrix with externally owned sockets (hosted validation PASSED; no points)

Every failure class (unsupported, malformed, unnegotiated, admission, raw write,
revocation, lifetime) now runs on the actual configure route over real TCP for
every compression × encryption cell. Each ends in one exact terminal cause, with
nothing dispatched or answered afterwards and one bridge reset. The transport,
the shared writer and an externally owned clone of the socket are all closed.
43 ordered-owner tests. See NEXT_AGENT.md.
Hosted run 46332671196 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46332671196) PASSED at exact source de99bd3ae2b5d81fe8e8e33920bb763d8ad7da82 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 85819e708889052bd19757942aa096ac86f02a6168667a5b292f215c4c1d19f4. Retained integration/hosted-46332671196-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 43 ordered-owner (including owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 12 patch structure tests and full-driver passed. Progress metadata runs 46332671189 (push) and 46332677019 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — split over TCP compression × encryption matrix (hosted validation PASSED; no points)

Both split directions now run on the actual configure route over real TCP for
every compression on/off × encryption on/off combination. Inbound fragments are
reassembled and dispatched once, the oversized reply is split once and rebuilds
the exact original, and the stream stays in sync afterwards. 42 ordered-owner
tests. See NEXT_AGENT.md.
Hosted run 46322056564 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46322056564) PASSED at exact source 77ba6dee048cda775002eda515c6ab7c69ca2067 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 12595739417c01cbd9cdc7256ad2b1c2db9ed3c1fd87e0f1ca857422994d2b88. Retained integration/hosted-46322056564-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 42 ordered-owner (including owner_split_both_directions_over_tcp_compression_encryption_matrix ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46322056519 (push) and 46322062131 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — negotiated serverbound split emission (hosted validation PASSED; no points)

Configuration replies over the 32,767-byte serverbound limit are now split
only under a negotiated serverbound `neoforge:split` grant with an installed
host splitter. They are encoded and split once, verified to rebuild the
original exactly, and written atomically with their batch. Otherwise they are
refused before anything is written. Bridges cannot emit raw fragments, and a
revoked grant is never reused. Split stays opted out by default. 41
ordered-owner tests. See NEXT_AGENT.md.
Hosted run 46317299144 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46317299144) PASSED at exact source bc7d73d6f469474ffeb798fcdc4658ad274754f6 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1f4316bafff79daf97bd18e3496946be82577e182b04d241ca2a55e18e4c4140. Retained integration/hosted-46317299144-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 41 ordered-owner (all serverbound split-emission tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46317299158 (push) and 46317305634 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — negotiated configuration split authority (hosted validation PASSED; no points)

The owner now installs configuration split reassembly only from a negotiated,
revocable grant (the selected setup accepted a handler-backed inbound
`neoforge:split` registration) together with an installed host handler.
Ungranted, wrong-direction and revoked splits refuse before effects, and
grants never cross epochs. Split stays opted out by default. 37 ordered-owner
tests. See NEXT_AGENT.md.
Hosted run 46314215754 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46314215754) PASSED at exact source 4ef7c006cf281ec31b49091c9297a8812e4eba55 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 4df98ea69a6ef6a576bd8a4c4469e4e9f94e58269cc03ac461852c9820f33240. Retained integration/hosted-46314215754-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 17 companion / 10 early configuration / 37 ordered-owner (all four split-authority tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 19; 9 patch structure tests and full-driver passed. Progress metadata runs 46314215815 (push) and 46314220292 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — awaited asynchronous host completion (hosted validation PASSED; no points)

Configuration bridges can now hand work to the host/main thread through an
epoch-bound completion ticket. The real owner loop awaits completed work
without further server traffic and emits it fenced, charged and in order.
Immediate replies never overtake it, finish refuses while it is pending, and
it goes stale when the epoch ends. 33 ordered-owner tests. See NEXT_AGENT.md.
Hosted run 46311667867 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46311667867) PASSED at exact source e1a768b925ef84d1fb87b133aa32aecd5377638b (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1cf9f9115f650447c1695068d620f142e872cf2ee0bf90ff2a0a94aa02f7ffb2. Retained integration/hosted-46311667867-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 33 ordered-owner (all five host-completion tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 18; 8 patch structure tests and full-driver passed. Progress metadata runs 46311667927 (push) and 46311672745 (PR) also passed. NOT full owner completion. **32/100; CANNOT JOIN.** All
finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — connection-wide explicit resource ledger (hosted validation PASSED; no points)

Explicit NeoForge connections now share one connection-wide resource ledger.
Login ingress is charged and bounded by a 60 s lifetime. Every configuration
epoch, including play re-entries, is admitted against an 8-epoch cap and
charged both-or-neither with its epoch budget, so the limits no longer reset
when a server cycles play and configuration. Play traffic is not covered.
28 ordered-owner tests. See NEXT_AGENT.md. Hosted run 46296587945 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46296587945) PASSED at exact source fbe19c86437cf6650c37c074eb95cfd0f10df159 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 3ec04949f53104abb4052c7ca48cd4b3bd7e60e6aea60184b157228c45249c9c. Retained integration/hosted-46296587945-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 28 ordered-owner (all six ledger tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 7 patch structure tests and full-driver passed. Progress metadata runs 46296587938 (push) and 46296595152 (PR) also passed. NOT full owner
completion. **32/100; CANNOT JOIN.** All finish gates and default opt-outs
remain.

--- Prior checkpoint follows ---

# Owner increment — explicit profile survives play re-entry and transfer (hosted validation PASSED; no points)

Explicit NeoForge connections now keep their profile in play: a play
StartConfiguration renegotiates with the profile (fresh owner epoch), and a play
Transfer is refused instead of silently reconnecting as vanilla. This is
defensive while the finish refusal keeps play unreachable. 22 ordered-owner
tests. See NEXT_AGENT.md. Hosted full run 46288014584 on f269c9f FAILED (21/22 ordered-owner; artifact digest sha256:3a24a39268d4be134ebc36c821c4f1876335c635c29f21bdb052e7678c38b909, log in integration/hosted-46288014584-full-check.txt): play StartConfiguration queues ConfigurationAcknowledged asynchronously, so ordering the re-entered epoch could observe the writer still in play. Fix (4f7bfea05574e5d92f9c8676631f812b998f5367): before ordering a re-entered (non-initial) epoch, the engine waits on a QueuedWriter FIFO barrier bounded by the epoch deadline. Local 1-CPU stress (integration/local-stress-play-reentry-barrier.txt): without the barrier 49/50 runs failed, with it 200/200 passed.
Hosted run 46291405604 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46291405604) PASSED at exact source 4f7bfea05574e5d92f9c8676631f812b998f5367 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub's recorded digest d34f41827a9dff46a4bacff622f0eafe42732ef41aaa82a70e62899e451b1847. Retained integration/hosted-46291405604-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 22 ordered-owner / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 6 patch structure tests and full-driver passed. Progress metadata runs 46291405582 (push) and 46291409499 (PR) also passed. NOT full owner completion.
**32/100; CANNOT JOIN.** All finish gates and default opt-outs remain.

--- Prior checkpoint follows ---

# Owner increment — owner epoch bound to the adapter incarnation (hosted validation PASSED; no points)

The runtime owner's Loader epoch is now bound to the exact physical adapter and
phase incarnation it began in. Loader work and reply/keepalive admission refuse
once that incarnation ends, including after a real re-entry. See NEXT_AGENT.md
for details and local evidence (20 ordered-owner tests pass in the full
worker mirror). Hosted run 46281860634 PASSED at exact source 6990fa3 (artifact digest verified;
20 ordered-owner tests; transcripts in integration/hosted-46281860634-*.txt). NOT full owner
completion. **32/100; CANNOT JOIN.** All finish gates and default opt-outs
remain.

--- Prior checkpoint follows ---

# Current milestone attempt — full owner not yet complete

Published runtime [`a1fdf5c`](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/commit/a1fdf5c83a36f3035b94a12a9477c4cef19d097f)
adds detached cancellation, bounded absolute configuration policy and safe
explicit-profile Transfer refusal. Local checks pass; actual full-engine hosted
results await authorized inspection. See NEXT_AGENT.md and
`docs/validation-owner-a1fdf5c-local.md` for exact evidence and blockers.
**30/100, zero newly completed criteria; CANNOT JOIN.** Both finish refusals and
default split/flag opt-outs remain. Earlier successful runs validate their own
recorded source, not this new runtime patch.

# Current continuation validation — 46161098482 PASSED

Exact source `d0c05270057bc69da8082a229dc265f5d4929bdf`. See NEXT_AGENT.md and retained
`integration/hosted-46161098482-*.txt` for artifact digest, exact suite counts,
warning ledger and limitations. New runtime slice: bounded awaited early batch
writes and terminal physical closure/reset; full owner remains incomplete and no
additional checklist points are awarded. **30/100, CANNOT JOIN**, both finish
refusals/default split and flag opt-outs remain. Older checkpoints below do not
supersede this exact-SHA result.

--- Historical validation records ---

# Latest exact-SHA hosted validation: focused fixes PASSED

Run: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46137932076
Tested compatibility SHA: `7becb053b2d75f4a8978decbd8ecf94fb9d0dd95`.
Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.
Downloaded artifact SHA-256 verified: `51e780c2b15dedfe656528ea6995f067b205b816eccb3d8cc14584146b259f27`.
Retained `integration/hosted-46137932076-{core,full-check,full-driver,scope}.txt`.

- Full actual patched client + companion typechecks, pinned lock audit and selected engine regressions passed.
- **16 actual companion**, **9 early configuration**, **14 protocol framing**,
  **81 network-filter passed / 3 ignored**. Selected suites only, not all upstream tests.
- **172 core tests EACH debug and release**, including **37 split tests**;
  strict Clippy, fmt, warning-denied docs, 35 integration-driver tests and six fixtures passed.
- Progress-metadata push/PR workflows passed with 28 validator tests. New focused
  additions cover malformed metadata shapes and the exact inbound split-part limit.

Default split/feature-flag opt-ins remain disabled. Both finish refusals remain.
**The client STILL CANNOT JOIN.** Production split routing, complete loader tasks,
semantic content application, UI and live join remain unproven. See NEXT_AGENT.md
for current continuation priorities. Older checkpoint sections below are historical.

---

# Full hosted validation PASSED — 2026-11-27

Run: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46079113415
Tested compatibility commit: `7d4e934327ff833ec8d57707e6d8f25962c07c61`.
Upstream Horizon: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.
Rust/Cargo 1.97.0, GNU x86_64, Ubuntu 24.04, no default client features.
Downloaded artifact SHA256 verified:
`2d89b8910bdcb7c04bb8413338b1601ac4150222ec5be9dd70a130df3f4b8770`.

Retained transcript `integration/hosted-success-full-driver.txt` ends in PASS
after source re-verification. `integration/hosted-success-full-check.txt` proves:

- Complete pin: 12,354 blobs, zero missing; 27 provenance/integration hashes.
- Full patched client typechecks before/after ACTUAL companion wiring, with
  audited local-only core dependency addition; upstream locked graph unchanged.
- Linked full client test binary: **4 actual companion contract tests pass**.
- **9 early-configuration tests pass**, including real configure/queued-writer
  integration and engine hard finish refusal without forged epoch/ack.
- **1 protocol-767 bidirectional TCP payload-framing test passes**.
- Network filter: **81 passed, 3 ignored, 0 failed**: 52 direct net tests pass,
  3 direct net daily tests ignored, plus 29 datapack/LOD/perf tests pass.
  The filter matches module substrings; not all 81 are direct net tests.
- Core: **153 tests in EACH debug and release**, strict Clippy, fmt/docs pass.
- 28 Python driver tests, six fixtures, patch/reverse/source-restoration and
  isolated companion checks pass. Isolated endpoint tests overlap the above:
  do not add them to full-engine counts as independent coverage.

This is selected full-engine test execution, NOT all 4,624 client-library or all
593 protocol tests. Five upstream horizon-mod-wasm unused-function warnings
remain; upstream was not changed to hide them. No runtime UI, production server,
full task completion, semantic registry/content conversion, split host wiring
or NeoForge join is validated. **The client STILL CANNOT JOIN. Both finish gates
remain.** Newer commits after the tested SHA are documentation/evidence only.

Next: genuine host-owned capability/profile evidence before flag inventory
opt-in (see `docs/horizon-host-inventory-audit.md`), remaining configuration tasks,
split transport and atomic bidirectional semantic content application. Exact
NeoForge 21.1.248 isolated server then fixture mod only after prerequisites;
no production-first testing or individual mod rewrites. See NEXT_AGENT.md first.
Older contradictory status below is historical. Same draft PR; attributed
commits only, verify remote HEAD, never merge/force-push. The owner authorized
public visibility for standard hosted CI; no further visibility change implied.

---
# Continuation evidence (2026-11-27)

Continues existing draft PR #1 from verified remote head
`3331751dc938ba2fdd430dd28ead49d343f612b2`, without rewriting individual mods.
**Still cannot complete configuration or join.**

- Loader now retains bounded, lossless setup-failure **NBT data**, never a
  successful setup or safe-to-render Component. See `provenance/setup-failure.md`.
  Component semantics/rendering remain incomplete; every failure is terminal.
- Genuine source-extracted NeoForge query/setup codecs executed against actual
  official MC 1.21.1 classfiles: 256 models, 1,024 cross-language semantic checks,
  1,711 shared invalid/truncation cases, 9 classified policy differences and 6
  writer-limit cases. See `docs/java-reference.md` and `tests/reference/results.json`.
- Bounded split reassembly primitive, 18 tests; not yet advertised or wired to
  Horizon packet decoding. See `docs/SPLIT.md`.
- Horizon integration boundary hardening, executed endpoint/bridge tests and a
  reproducible full-build driver; full-engine build/runtime remains unexecuted.
  See `integration/README.md` and `docs/horizon-continuation.md`.
- Main crate **128 tests pass debug and release** with Rust 1.95.0 / x86_64 musl.
  Formatting, warning-denied docs, six fixtures and source verification pass.
  Strict Clippy also passes in this run.
  Current run: `docs/validation-continuation.txt`. Full engine, real content publication, remaining
  task execution, split host integration and live joins remain outstanding.

Earlier status below is historical where it conflicts with this continuation.
No finish latch was removed and no full-handshake completion is claimed.

---
# Current development validation (2026-11-27)

Supersedes the historical 0.1 status below. Main crate: **90 tests passed in
both debug and release**, Rust 1.85.1 / x86_64 musl. Strict Clippy, formatting,
API docs, fixture checks and upstream verification passed. Recorded current
commands/output: `validation-current.txt`. New coverage: 14 modded-codec tests,
10 selection tests, 10 integrated loader tests and 23 registry lifecycle tests,
in addition to the original 33. Synthetic fixtures are not real transcripts.

Horizon patch checker: 4 structural checks, 6 Rust endpoint tests, 1 actual
protocol-table test, patch application/reversal and provenance checks passed.
Companion compilation: 9 tests (the same 6 endpoint tests plus 3 cross-component
checks) passed. Do not sum these as independent endpoint tests.
See `../integration/validation.txt` and `../integration/bridge-validation.txt`.
Exact MC enum classfile audit passed; no genuine Java codec execution occurred.

**Not validated:** full Horizon compilation/typecheck (offline missing dependency;
pinned workspace also needs Rust 1.95), included full-engine/TCP tests, live
NeoForge server join, real semantic registry application. Setup-failure NBT
Component decoding and required loader tasks remain missing. All finish paths
still refuse; this is not a completed handshake or a joining client.

---
# Historical milestone 0.1 record

# Validation and reproducibility

## Actually executed

- Rust **1.85.1 (4eb161250 2025-03-15)**; Cargo 1.85.1; Linux x86_64 musl target.
- Public official Rust distribution downloaded and checksum-verified. Components
  were extracted without executing a repository or tooling install script.
- Rust's bundled `rust-lld` used; no native system C compiler was available.
- Debug and release test suites: **33 passed, 0 failed** in each final run.
- `cargo clippy --all-targets -- -D warnings`: passed on that target.
- `cargo fmt --check`: passed. Rust API docs built successfully.
- Fixture generator `--check`: six literal synthetic fixtures matched.
- Public official NeoForge source artifact and 18 source-file hashes reverified
  against `provenance/neoforge-21.1.248.json` and publisher checksum.
- An initial native-link attempt failed (`cc` unavailable); it is not counted
  as a passing platform. Source and final tests were validated via musl instead.

The final transcript is `validation.txt` (absolute project paths normalized to `<project>`). No test result was inferred from
code inspection. Ordinary GNU/native toolchains, other operating systems and
other Rust versions were not executed here.

## Reproduce with a normal musl-capable Rust installation

Install Rust 1.85.1 and its x86_64-unknown-linux-musl standard library using your
trusted normal toolchain manager. Supply a suitable linker; if using bundled
rust-lld explicitly, point `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER` at its
installed executable. Do not copy host-specific paths from another machine.

```sh
cargo fmt --check
cargo test --offline --locked --target x86_64-unknown-linux-musl
cargo test --offline --locked --release --target x86_64-unknown-linux-musl
cargo clippy --offline --target x86_64-unknown-linux-musl --all-targets -- -D warnings
cargo doc --offline --no-deps --target x86_64-unknown-linux-musl
python3 fixtures/generate.py --check
python3 provenance/verify_upstream.py
cargo run --offline --target x86_64-unknown-linux-musl --bin compat-inspect -- common-demo
```

The package has no third-party Rust dependencies. Cargo.lock is included. A
source-only archive is shipped: no compiler, prebuilt native code, target cache,
upstream Java code, server/client jar or game assets. Generated API documentation
can be reproduced locally; the archive contains human-written handoff docs.

## Test interpretation and limits

Core tests cover golden bytes, sparse ID 300 VarInt, signed -1 VarInt, invalid
length/count/UTF-8/identifier/VarInt inputs, trailing bytes, every truncation of
registration and snapshot examples, duplicate metadata, alias cycles/dangling
aliases, body/writer budgets, state ordering, failed-epoch retention, unsupported
loader tasks, exact build gating, optional receiver registration and atomic map
construction. CLI tests exercise offline inspection, no-join output and usage
errors. The deterministic xorshift corpus uses 4,096 byte strings across four
decoders; it is a smoke corpus, **not** coverage-guided fuzzing, a proof of memory
safety, or a substitute for adversarial protocol review.

Synthetic fixtures were specified independently as literal hex in Python, then
compared against Rust codecs. There has been **no Java differential execution**,
real packet capture comparison, Horizon compilation, socket/transport integration,
mod loading, registry application in a world, or live-server test.

The source artifact includes NeoForge's wire-codec compositions. Minecraft's
primitive-codec implementation was not downloaded or executed. The Rust
primitive subset follows standard Minecraft VarInt/string/ResourceLocation
conventions and uses explicitly documented stricter byte/grammar limits; broader
primitive equivalence still needs the future differential harness.

## Official tooling hashes (not redistributed)

Rust 1.85.1 x86_64-unknown-linux-gnu distribution:
`https://static.rust-lang.org/dist/2025-03-18/rust-1.85.1-x86_64-unknown-linux-gnu.tar.xz`
SHA-256 `912c76f602f5f630138fca2388b2688c2c1aabcf823d71890b2b9155f743792e`.

Musl std component:
`https://static.rust-lang.org/dist/2025-03-18/rust-std-1.85.1-x86_64-unknown-linux-musl.tar.xz`
SHA-256 `a2a99b60e86214a836e53396f3a0716a48724902b9dd8c69f146897efc76691e`.
