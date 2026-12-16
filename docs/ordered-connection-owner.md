# Transport runtime complete — fenced direct framing and awaited write failure cleanup verified (hosted validation PASSED; 3 points, 43/100 → 46/100)

Commit `9f38a483f7a71dc25b0c8ce8285b3c8b7625a373` (Merge pull request #13 from `feat/step12-transport-runtime`, Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`) closes the `transport-runtime` criterion on hosted run [`48773459781`](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48773459781) (`companion-preflight` 16s + `full-integration` 13m31s; verified artifact ZIP SHA-256 `sha256:5e3c735ec2515d64d4d496f3c875cb101288a0a4f860b8b33d336bb53fe7d9e5`). See [docs/validation-transport-runtime-hosted.md](validation-transport-runtime-hosted.md) and `integration/hosted-48773459781-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`.

Key production transport-runtime guarantees completed:
- Fenced direct framing route in `horizon-protocol`: `ConnWriter::send_configuration_direct_batch` and `ConnWriter::send_play_direct_batch` emit pre-mapped protocol-767 wire bodies directly under verified adapter identity, ordered mode, and non-transition phase fences without re-entering adapter translation, refusing empty batches and phase-change wire IDs before emitting any packet and shutting down the transport on mid-batch failure.
- Authority-gated outbound routing: `OrderedOwner::prepare_outbound` and `ExplicitConnection::prepare_play_outbound` return `PreparedOutbound::{Ordinary, Direct}`, routing oversized split/prepared batches to `Direct` only when outbound split authority and the host splitter are verified.
- Fenced writer admission and awaited write failure cleanup: `QueuedWriter::prepare_direct_epoch_batch` / `prepare_direct_play_batch` refuse unfenced or cross-writer direct batches; the writer shares `ConnectionLedger` so any write error marks the ledger failed alongside transport shutdown; `emit_direct_early_bodies` and `emit_direct_play_bodies` preserve permit-before-debit admission and await `WriteReceipt::wait(...)` completion, closing the socket and resetting the loader / revoking play split with no ack on failure.

**46/100; CANNOT JOIN.** Both production finish refusals and default split/flag opt-outs remain; `Ordered production transport and split support` reaches 18/20 (`java-split` postponed). Next: `GOAL.md` Steps 14–17 starting with Step 14 (`config-files`).

--- Prior checkpoint follows ---

# Transport budgets complete — connection-wide budgets, partial-frame polling, and atomic batch admission verified (hosted validation PASSED; 3 points, 40/100 → 43/100)

Commit `bd64518e8237ffb5a71a046892df945f17e2c600` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`) closes the `transport-budgets` criterion on hosted run [`47811163134`](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47811163134) (`companion-preflight` 13s + `full-integration` 13m46s; verified artifact ZIP SHA-256 `sha256:eb7d71af4a84f372fd13956501ba1f81f902f023135d8534c8ab9cc27cf447c7`). See [docs/validation-transport-budgets-hosted.md](validation-transport-budgets-hosted.md), `integration/hosted-47811163134-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, and `integration/local-negative-transport-budgets.txt`.

Key connection-wide transport-budget and serialization guarantees completed:
- Whole-traffic ingress accounting and partial-frame deadline polling: `ConnReader::recv_observed_polling` polls deadlines/idle expiries at the top of every read iteration (including partial-frame slow-drip continuations) and charges both decoded packets (`payload.len() + 5`) and empty compressed frames (`5`) before adapter filtering across login, configuration, and play loops in `net.rs`.
- Pending host-completion byte budget: `early_configuration` enforces `MAX_HOST_PENDING_BYTES` (2 MiB) in `settle()`, latching `host_pending_budget_exceeded` and clearing queued output so out-of-order excess completions bypass blocked FIFO heads.
- Fallible envelope cap: `ordered_owner` enforces `MAX_BATCH_ENVELOPES` (256) with `try_reserve` allocation in both `OrderedOwner::prepare_outbound` and `ExplicitConnection::prepare_play_outbound`, exposing zero fragments on failure.
- Atomic permit-before-debit admission and serialized play output: `QueuedWriter` reserves queue permits in `prepare_epoch_batch`/`prepare_play_batch` before `emit_early_bodies`/`emit_play_bodies` debit budgets, dropping permits and shutting down the writer on budget refusal, and emits multi-fragment play batches atomically without interleaving concurrent game writes.

**43/100; CANNOT JOIN.** Both production finish refusals and default split/flag opt-outs remain; `transport-runtime` is now unblocked (`not_started`). Next runtime gate: `GOAL.md` Step 12 (`transport-runtime`).

--- Prior checkpoint follows ---

# Split authority complete — per-phase, per-direction handler-backed authority verified (hosted validation PASSED; 2 points, 38/100 → 40/100)

Commit `4e314d2903bff96b3590d400722ccac59388b33a` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`) closes the `split-authority` criterion on hosted run [`47733949661`](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47733949661) (`companion-preflight` 21s + `full-integration` 13m51s; verified artifact ZIP SHA-256 `sha256:a6c3838cb4c32a3d0244c39d65fc5f104e5620c45db5fdfb8d9600d2a7f087e7`). See [docs/validation-split-authority-hosted.md](validation-split-authority-hosted.md), `integration/hosted-47733949661-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, and `integration/local-negative-split-authority-play.txt`.

Key per-phase/per-direction split-authority guarantees completed:
- Core & companion: `src/split.rs::registration` enforces optional `PROTOCOL_VERSION = "1"`, `Negotiation::new` rejects non-`"1"` `neoforge:split` registrations, `Loader::split_grant(Phase)` delegates strictly to `Negotiation::accepted_direction` per live phase, `Loader` refuses raw `neoforge:split` payloads even when negotiated and revokes `Phase::Configuration` grant on configuring-state `minecraft:unregister`, and `compat_bridge::split_registrations_for` derives split offers exclusively from installed host `SplitHandler` hooks.
- Engine/owner: All four `SplitHandler` methods (`reassembler`, `splitter`, `play_reassembler`, `play_splitter`) return explicit `Option` defaulting to `None` with no phase or direction inference; `OrderedOwner::finish` refuses `incomplete_split_at_finish`, intersects `pre_finish` with `Endpoint::committed_play_split_grant()`, and applies sticky `play_inbound_revoked` / `play_outbound_revoked` masking; `PlayGrantDropGuard` clears `ExplicitConnection::play_split_grant` on every `receive_play_with_profile` exit; `ExplicitConnection::prepare_play_outbound` validates whole batches (`reply_count_limit`, `raw_split_reply`, `invalid_reply_batch`, `reply_split_size_limit`, handler/grant checks).

**40/100; CANNOT JOIN.** Both production finish refusals and default split/flag opt-outs remain; `transport-runtime` remains `blocked` until `transport-budgets` (`GOAL.md` Step 11). Next runtime gate: `GOAL.md` Step 11 (`transport-budgets`).

--- Prior checkpoint follows ---

# Owner complete — play-phase split, fences, accounting and generic prepared jobs verified (hosted validation PASSED; 4 points, 34/100 → 38/100)

Commit `732425a1b823cbb77cf732af766f08cfe32a8c16` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`) closes the `owner` criterion on hosted run [`47715098048`](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47715098048) (`companion-preflight` 18s + `full-integration` 15m14s; verified artifact ZIP SHA-256 `sha256:7fc10ce6d1827d890488db86148c45a24d2807b7ad471814ac88b3c7d099016f`). See [docs/validation-owner-hosted.md](validation-owner-hosted.md) and `integration/hosted-47715098048-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, plus `integration/local-negative-play-owner.txt`.

Key play-phase guarantees completed alongside configuration ownership:
- `OutboundSplitter::new` accepts `ConnectionProtocol::Configuration | ConnectionProtocol::Play`; `CompatBridge` and `OrderedOwner` separate configuration vs play split grants (`Bridge::play_split_grant`, captured before `Endpoint::finish()` poisons the epoch).
- `ConfigurationFence::finish_configuration` + `capture_configuration_transition` fence `FinishConfiguration`, and both `FinishConfiguration` and `ConfigurationAcknowledged` await `QueuedWriter::barrier()` before phase-switching.
- Inbound play `neoforge:split` decodes via `ConnReader::decode_reassembled_play` (protocol-767 play adapter translation once; rejects `StartConfiguration`, `BundleDelimiter`, and recursive `neoforge:split` before adaptation), with RAII `PlaySplitGuard` close, 100 ms split idle wakes only while pending, `StartConfiguration` incomplete-split refusal (`incomplete_split_at_reconfiguration`), and reconfiguration grant reset.
- Outbound play split encodes wire ID 18 via `ServerVersion::V1_21_1.serverbound_id(State::Play, CUSTOM_PAYLOAD)`, verifies fragments, and charges/queues atomically; writer failures latch `ConnectionLedger::fail()`.

**38/100; CANNOT JOIN.** Both production finish refusals and default split/flag opt-outs remain; next runtime gate is `GOAL.md` Step 10 (`split-authority`), with `split-authority`, `transport-budgets`, `host-flags`, and `content-transaction` now unblocked (`not_started`).

--- Prior checkpoint follows ---

# Owner increment — idle deadline is absolute on the actual route (hosted validation PASSED; no points)

Continues code de99bd3ae2b5d81fe8e8e33920bb763d8ad7da82 (hosted run
46332671196 PASSED) and evidence HEAD 99850ae. It covers the "Idle deadline"
row of the acceptance matrix in docs/ordered-connection-owner.md: a partial
split assembly expires with no further incoming packet, ordinary traffic and
further fragments cannot extend it, and a finished assembly's deadline is
replaced, never inherited, by the next one.

- The new regression is
  `owner_idle_deadline_is_absolute_and_replaced_per_assembly`. It runs the real
  `configure_with_profile` over the pipe and every TCP compression on/off ×
  encryption on/off cell, with five cases: `silent` (nothing after the first
  fragment), `ordinary_traffic` (an answered packet every 50 ms),
  `more_fragments` (middle fragments every 50 ms), `duplicate_first` (refused
  at once as `split fragment ordering`, never a restart) and `replaced` (a
  completed assembly dispatches `c:version` exactly once; the next partial
  assembly then expires a full deadline after ITS own first fragment).
- Timeout cases must end with `split assembly timeout`, never the 10 s
  configuration lifetime and never `required_tasks_pending`, between the
  deadline and the deadline plus 1.2 s (the 100 ms read-timeout wake). The
  bridge never sees a raw fragment.
- Caveat: the test wraps the production `Reassembler` (`src/split.rs`,
  `MAX_ASSEMBLY_MILLIS = 30_000`) in `ScaledReassembly`, which multiplies only
  the clock it is given by 100, so 30 s expire after 300 ms of wall time. The
  deadline arithmetic, marker ordering and poisoning are the production code;
  the 30 s wall-clock value itself is still covered by core tests only.
- No runtime source change was needed: the read-timeout wake
  (`configuration/idle:`), the loop-top poll (`configuration/deadline:`) and
  `OrderedOwner::receive`'s poll already existed. This increment proves them
  end to end.

check.py gained `test_idle_deadline_is_absolute_and_replaced_per_assembly`, for
13 structure tests. Driver minimum: ordered-owner 43 → 44. Negative checks on
the worker are in integration/local-negative-idle-deadline.txt.
- The test FAILS when neither the read-timeout wake nor the loop-top poll calls
  `poll_idle` (only the lifetime then ends the connection).
- It FAILS when the clock restarts on split traffic (the real reassembler
  refuses the non-monotonic clock, `split clock moved backwards`), which is a
  production guard rather than the timeout assertion itself.
- Recorded honestly as NOT detected: removing only `receive`'s `poll_idle`. On
  this route the loop-top poll runs before every receive, so it is redundant
  here.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. The remaining `owner` work is play-dependent and is blocked by the
finish gate, which stays in place without approval: split routing in play (both
directions), play-phase connection-wide accounting and generic prepared jobs
beyond configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46344680011 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46344680011) PASSED at exact source 4a2aa579992cb0854b2159b04a10ffad3da3966a (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 5007592b31f8d08593230b9f0dfadae5394a69b8be29e2dd3770f23f448de15d. Retained integration/hosted-46344680011-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 44 ordered-owner (including owner_idle_deadline_is_absolute_and_replaced_per_assembly ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 13 patch structure tests and full-driver passed. Progress metadata runs 46344680048 (push) and 46344686817 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — terminal cleanup matrix with externally owned sockets (hosted validation PASSED; no points)

Continues code 77ba6dee048cda775002eda515c6ab7c69ca2067 (hosted run
46322056564 PASSED) and evidence HEAD c0a1ab7. It covers the "Terminal cleanup"
row of the acceptance matrix in docs/ordered-connection-owner.md: malformed,
unsupported, admission/dispatch/write, timeout and phase failures revoke grants,
reset Loader/content and close the actual transport, including externally owned
detached sockets, with one terminal cause and no later success or
acknowledgement.

- `ordered_owner_tests::configured_pair_with_external` keeps an externally owned
  clone (`try_clone`) of the client's TCP socket. `run_scripted_case_over` now
  checks it after EVERY TCP case: once the engine fails, the external handle
  must drain at most what the kernel had already queued and then reach
  end-of-stream or an error (never a read timeout), and a write through it must
  be refused. Every existing TCP regression is therefore also an
  external-socket regression.
- The new regression is
  `owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause`. It
  runs the real `configure_with_profile` over every compression on/off ×
  encryption on/off cell for seven failure classes, each with its exact
  terminal cause: unsupported task (`unsupported_test_task`), malformed split
  marker (`split marker`), split under a serverbound-only grant
  (`split_not_negotiated`), reply admission (`reply_split_not_negotiated`),
  bridge-produced raw fragment on the write path (`raw_split_reply`), grant
  revoked mid-assembly (`split_grant_revoked_during_assembly`) and the
  absolute lifetime with a partial assembly (`configuration lifetime
  exceeded`). Each case must fail before the finish (never
  `required_tasks_pending`). The ordinary packet the server sends right after
  the failure must never be dispatched or answered. The bridge must be started
  and reset exactly once and must never see a raw fragment. The epoch must
  leave no Horizon acceptance, and the actual transport, the shared writer and
  the external socket must all be closed. All 28 cases fail promptly (about
  20 ms each; 1.7 s for the lifetime cases).
- Linux keeps a socket's receive queue across `shutdown(Both)`. An external
  clone can therefore still read bytes that were already queued before it sees
  end-of-stream. The harness drains them, bounded, instead of treating them as
  an open transport.

check.py gained `test_terminal_cleanup_matrix_closes_external_socket`, for 12
structure tests. Driver minimum: ordered-owner 42 → 43. Negative checks on the
worker are in integration/local-negative-terminal-cleanup.txt.
- The test FAILS when the transport guard is disabled, and when it shuts down
  only the reader borrow.
- Two mutations are recorded honestly as NOT detected:
  - Removing only the reader shutdown: the writer's `Shutdown::Both` closes the
    same TCP socket.
  - Making `terminate` reset the bridge lazily: `Drop` still resets it exactly
    once before the configure call returns.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. The remaining `owner` work is play-dependent and is blocked by the
finish gate, which stays in place without approval: split routing in play (both
directions), play-phase connection-wide accounting and generic prepared jobs
beyond configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46332671196 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46332671196) PASSED at exact source de99bd3ae2b5d81fe8e8e33920bb763d8ad7da82 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 85819e708889052bd19757942aa096ac86f02a6168667a5b292f215c4c1d19f4. Retained integration/hosted-46332671196-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 43 ordered-owner (including owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 12 patch structure tests and full-driver passed. Progress metadata runs 46332671189 (push) and 46332677019 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — split over TCP compression × encryption matrix (hosted validation PASSED; no points)

Continues code bc7d73d6f469474ffeb798fcdc4658ad274754f6 (hosted run
46317299144 PASSED) and evidence HEAD c6d094f. It covers the transport part of
the "Regression scope" row and the configuration part of the "Serialized
emission" row in the acceptance matrix in docs/ordered-connection-owner.md.
Until now the split regressions ran the real `configure_with_profile` only over
an in-process pipe. Compression, framing and encryption had not been exercised
together with split on the actual route.

- `ordered_owner_tests` now has a `Wire` transport choice (`Pipe` or `Tcp
  { compressed, encrypted }`) and `TCP_MATRIX`, which lists all four
  compression on/off × encryption on/off combinations. `configured_pair_over`
  sets up a real loopback TCP pair with the chosen transforms on both ends
  (compression threshold 8, so every fragment is compressed; AES/CFB8). The
  peer's reads are bounded from its first read, so a mismatch fails instead of
  hanging. `run_scripted_case_over` runs the real `configure_with_profile` over
  that transport. The existing pipe helpers delegate to these with `Wire::Pipe`,
  so the earlier regressions are unchanged.
- The new regression is
  `owner_split_both_directions_over_tcp_compression_encryption_matrix`. For
  every matrix cell, the server grants bidirectional split and sends a
  clientbound original as split fragments. The owner reassembles it and
  dispatches it exactly once. The server then triggers an oversized reply,
  which the owner splits once under the grant. The server reassembles that
  reply with the real compatibility reassembler and checks it is the pinned
  serverbound original, byte for byte. Next, an ordinary packet round-trip
  shows the stream is still in sync after the fragments (no interleaving or
  framing drift). The configuration finish still refuses
  (`required_tasks_pending`) and the transport is closed terminally. The
  bridge sees the originals in order `[neoforge:grant, c:version,
  neoforge:big, c:version]` and never sees a raw fragment.
- Over TCP the first write after the peer closes can still be accepted
  locally. The terminal-transport check therefore retries a bounded number of
  times until the reset refuses a write; it never accepts a mere read timeout.

check.py gained `test_split_runs_on_tcp_compression_encryption_matrix`, for
11 structure tests. Driver minimum: ordered-owner 41 → 42. Negative checks on
the worker (integration/local-negative-tcp-split-matrix.txt) break one thing at
a time: mismatched encryption keys, compression on one side only, and the
owner's split emission. The targeted test FAILS in every case, and the source
is restored afterwards.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: split routing in play (both directions),
play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46322056564 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46322056564) PASSED at exact source 77ba6dee048cda775002eda515c6ab7c69ca2067 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 12595739417c01cbd9cdc7256ad2b1c2db9ed3c1fd87e0f1ca857422994d2b88. Retained integration/hosted-46322056564-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 42 ordered-owner (including owner_split_both_directions_over_tcp_compression_encryption_matrix ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46322056519 (push) and 46322062131 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — negotiated serverbound split emission (hosted validation PASSED; no points)

Continues code 4ef7c006cf281ec31b49091c9297a8812e4eba55 (hosted run
46314215754 PASSED) and evidence HEAD 89a522e. It implements the outbound half
of the "Negotiated authority" row and the configuration part of the
"Exactly-once transforms" and "Atomic admission" rows of the acceptance matrix
in docs/ordered-connection-owner.md. Before this change any reply body over
the 32,767-byte serverbound custom-payload limit was refused, even when the
server had negotiated a serverbound `neoforge:split` channel.

- `early_configuration::Splitting` is a host-supplied serverbound encoder.
  `SplitHandler::splitter()` returns none by default, so inbound-only handlers
  and the default profile (no handler) never split. `SplitGrant::outbound()`
  covers the serverbound and bidirectional grants.
- Batch validation (`Endpoint::validate_batch`) admits an over-limit body only
  while the bridge reports an outbound grant AND the installed handler supplies
  a splitter. Otherwise it fails with `reply_split_not_negotiated`. A batch
  that needs split is bounded at 1 MiB (`MAX_SPLIT_REPLY_BYTES`). A bridge
  reply on `neoforge:split` itself is refused (`raw_split_reply`): only the
  owner produces fragments.
- `OrderedOwner::prepare_outbound` runs at all three runtime emission sites
  (immediate replies, a reassembled original's replies, and completed host
  work), after the epoch's admission fence and before the single awaited
  `emit_reply_batch`. It re-reads the grant, refuses a serverbound grant
  withdrawn earlier in the epoch (`split_grant_revoked`, never reused), and
  encodes each over-limit reply ONCE as the protocol-767 serverbound
  custom-payload original (pinned id from the adapter table, channel, raw
  body). It splits that original ONCE and verifies the fragments: 2..=256,
  each within the body limit, First/Middle/Last markers, and contents that
  concatenate to exactly the original (`invalid_split_encoding`). Any failure
  is terminal and nothing of the batch is written. The fragments are charged
  and written in the batch's order together with the other replies, under one
  fence, budget charge and awaited write.
- The companion (`integration/compat_bridge.rs`) adds `CompatSplitHandler`. It
  installs both directions from the crate's bounded `src/split.rs` codec
  (`Reassembler` and the serverbound `OutboundSplitter`) and is NOT installed
  by default. A serverbound-only registration grants only outbound split.

There are four new actual-runtime regressions in `ordered_owner_tests`. They
run the real `configure_with_profile` against a scripted TCP server; the
server reassembles with the real compatibility reassembler:
`owner_oversized_reply_is_split_once_under_a_negotiated_serverbound_grant`,
`owner_oversized_reply_without_serverbound_grant_refuses_before_any_write`,
`owner_verifies_split_encoding_and_admits_nothing_on_failure` and
`owner_raw_split_replies_and_revoked_serverbound_grant_refuse`. There are two
new companion contract tests:
`serverbound_split_registration_grants_only_outbound_split` and
`companion_split_handler_round_trips_serverbound_originals` (companion 17 →
19). check.py gained `test_outbound_split_is_negotiated_verified_and_atomic`,
for 10 structure tests. Driver minimums: companion 17 → 19, ordered-owner
37 → 41. Negative checks on the worker
(integration/local-negative-outbound-split.txt) undo each mechanism in turn:
the split itself, the grant check, fragment verification, the no-reuse rule
and the raw-reply refusal. The targeted tests FAIL in every case, and the
source is restored afterwards.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: split routing in play (both directions),
play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46317299144 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46317299144) PASSED at exact source bc7d73d6f469474ffeb798fcdc4658ad274754f6 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1f4316bafff79daf97bd18e3496946be82577e182b04d241ca2a55e18e4c4140. Retained integration/hosted-46317299144-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 41 ordered-owner (all serverbound split-emission tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46317299158 (push) and 46317305634 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — negotiated configuration split authority (hosted validation PASSED; no points)

Continues code e1a768b925ef84d1fb87b133aa32aecd5377638b (hosted run
46311667867 PASSED) and evidence HEAD e90802b. It implements the inbound
configuration part of the "Negotiated authority" row of the acceptance matrix in
docs/ordered-connection-owner.md. Before this change the owner reassembled
`neoforge:split` only when a reassembler was injected at construction. The grant
did not come from the negotiated setup, and nothing could revoke it.

- `early_configuration::SplitGrant` (default `None`) is the per-direction grant
  a bridge reports through `Bridge::split_grant()` (default: no grant).
  `Endpoint::split_grant()` reports no grant once the epoch has failed.
- `SplitHandler` is a real installed handler that produces a fresh
  `Reassembly`. The profile carries it only when the host opts in
  (`Profile::with_split_handler`). The default profile has none, so split stays
  opted out by default and production still builds `OrderedOwner::new(epoch,
  profile, None)`.
- The real owner (`ordered_owner.rs`) syncs the grant before every split
  fragment and after every bridge receive/dispatch. It installs the handler's
  reassembler only when the negotiated grant includes the inbound direction
  AND a handler is installed.
- A split fragment with no installed reassembler refuses before any bridge or
  host effect, with `split_not_negotiated`, `split_handler_not_installed` or
  `split_grant_revoked`.
- When the grant goes away the owner drops the reassembler and marks the
  authority revoked. If a partial assembly exists the epoch fails with
  `split_grant_revoked_during_assembly`. A revoked grant is never reinstalled
  within the epoch, and grants and partial assemblies never cross epochs.
- `poll_idle` returns Ok unless a partial assembly is actually pending, so an
  idle reassembler does not pre-empt the finish diagnostics.
- The companion bridge (`integration/compat_bridge.rs`) reports a grant only
  when the host registered a configuration `neoforge:split` channel AND the
  server's selected setup accepted it, using the registered direction. Default
  registrations give no grant.

There are four new actual-runtime regressions in `ordered_owner_tests`. They
run the real `configure_with_profile` against a scripted TCP server:
`owner_negotiated_split_grant_reassembles_on_the_actual_route`,
`owner_split_without_negotiated_inbound_grant_refuses_before_effects`,
`owner_revoked_split_grant_is_dropped_and_never_reused` and
`owner_split_grant_and_partial_assembly_never_cross_epochs`. One new companion
contract test is
`split_grant_follows_the_selected_setup_of_a_handler_backed_registration`
(isolated companion 18 → 19). check.py gained
`test_split_authority_is_negotiated_and_revocable`, for 9 structure tests.
Driver minimums: companion 16 → 17, ordered-owner 33 → 37. Negative checks on
the worker (integration/local-negative-split-authority.txt) undo each
mechanism in turn: installation from the grant, the direction check, the
pre-bridge refusal, revocation and no-reuse. The targeted tests FAIL in every
case, and the source is restored afterwards. The re-sync just before each
fragment is defence in depth: no test covers asynchronous revocation between
receives.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: play-phase split routing, the outbound
(serverbound) split grant and emission, play-phase connection-wide accounting
and generic prepared jobs beyond configuration. Profile-retaining reconnect
after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46314215754 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46314215754) PASSED at exact source 4ef7c006cf281ec31b49091c9297a8812e4eba55 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 4df98ea69a6ef6a576bd8a4c4469e4e9f94e58269cc03ac461852c9820f33240. Retained integration/hosted-46314215754-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 17 companion / 10 early configuration / 37 ordered-owner (all four split-authority tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 19; 9 patch structure tests and full-driver passed. Progress metadata runs 46314215815 (push) and 46314220292 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — awaited asynchronous host completion (hosted validation PASSED; no points)

Continues verified code fbe19c86437cf6650c37c074eb95cfd0f10df159 (hosted run
46296587945) and evidence HEAD 6ff6f1a882e337ba5cbc6b54d15dda20d86f8ae4. It
implements the "Awaited completion" row of the acceptance matrix in
docs/ordered-connection-owner.md for configuration epochs. Before this change a
bridge could only answer synchronously from `receive`. Work that needs the host
or main thread had no route: the bridge had to block the network thread or
invent an empty success.

- `early_configuration::HostCompletions` is one epoch's completion sink. The
  owner binds it to the epoch's bridge through `Bridge::bind_host` (default:
  ignore) before any payload. `begin()` returns a `HostTicket`; at most 16 are
  outstanding per epoch (`host_work_limit`), and `begin` after the epoch ended
  refuses with `stale_host_epoch`.
- `HostTicket::complete(Ok(replies))` queues one atomic reply batch.
  `complete(Err(..))` terminates the epoch. Dropping a ticket unsettled (a lost
  or panicking host task) reports `host_work_abandoned`, so the epoch never
  waits forever.
- The real `configure_with_profile` loop drains completed batches every
  iteration (after `poll_idle`, before the next read), in begin order, with no
  further server traffic. Each batch is validated like an immediate reply,
  then fenced (`admission_fence`), charged and written through the same
  awaited `emit_reply_batch` path. Any failure ends the connection with
  `configuration/host: …`. The early read timeout went from 500 ms to 100 ms
  so completions are noticed promptly.
- Immediate replies never overtake host work begun before them (or during the
  same `receive`): while any ticket is outstanding they are parked in the same
  ordered queue.
- FinishConfiguration with outstanding or undelivered host work refuses
  (`pending_host_work`) before `bridge.finish`. It does not wait at finish,
  because the adapter leaves the configuration incarnation when it translates
  the wire finish, so late replies could not be validly fenced.
- On every epoch exit the sink is closed before `bridge.reset`. Undelivered
  results are dropped and later completions return `stale_host_epoch`; nothing
  is replayed into a successor epoch.

Five new actual-runtime regressions are in `ordered_owner_tests`. Each runs the
real `configure_with_profile` against a scripted TCP server:
`owner_awaits_async_host_completion_without_further_traffic`,
`owner_immediate_replies_never_overtake_pending_host_work`,
`owner_finish_refuses_pending_host_work_and_late_completion_is_stale`,
`owner_failed_abandoned_or_invalid_host_work_terminates_before_effects` and
`owner_host_work_is_bounded_and_expires_with_the_epoch`. Negative checks on the
worker (integration/local-negative-host-completion.txt) undo each mechanism in
turn: the loop drain, parking, the `pending_host_work` finish refusal and
closing the sink on drop. The targeted tests FAIL in every case, and the source
is restored afterwards. Driver minimum: ordered-owner 28 → 33. check.py gained
`test_host_completion_is_epoch_owned_and_awaited`, for 8 structure tests.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and
earns no points. Still missing for `owner`: negotiated split grants and
routing, play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted run 46311667867 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46311667867) PASSED at exact source e1a768b925ef84d1fb87b133aa32aecd5377638b (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1cf9f9115f650447c1695068d620f142e872cf2ee0bf90ff2a0a94aa02f7ffb2. Retained integration/hosted-46311667867-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 33 ordered-owner (all five host-completion tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 18; 8 patch structure tests and full-driver passed. Progress metadata runs 46311667927 (push) and 46311672745 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — connection-wide explicit resource ledger (hosted validation PASSED; no points)

Continues verified code 4f7bfea05574e5d92f9c8676631f812b998f5367 (hosted run
46291405604) and evidence HEAD 54f3b79ec014605fe5286d17ac80cff501f15457. It
closes part of the "connection-wide login/play resource policy" gap in
docs/ordered-connection-owner.md. Before this change, every play
StartConfiguration minted a fresh `ConfigurationBudget`, so a server could reset
the explicit-profile limits by cycling play and configuration. Explicit login
ingress also had no bound.

- `Profile` now carries `ConnectionLimits`. The defaults are 8 configuration
  epochs, 65,536 packets, 256 MiB, 64 login packets and a 60 s login lifetime.
  These are conservative local policy, not negotiated NeoForge limits.
  `Profile::with_connection_limits` accepts only tightening; zero values and
  increases are rejected (`invalid_connection_limits`).
- `run` creates one `ordered_owner::ExplicitConnection { profile, ledger }`
  before the handshake. It is then passed to every `configure_with_profile`
  and `receive_play_with_profile` call for the connection.
- Login: each explicit login packet is charged (`len + 5`) to the ledger before
  it is decoded. The login read loop is bounded by an absolute login deadline,
  and an idle server ends the connection with `connection/login: login lifetime
  exceeded`. The deadline is cleared at LoginFinished.
- Configuration: every epoch (initial and re-entered) is admitted through
  `admit_configuration()` after the re-entry writer barrier and before
  ordering, the owner and the bridge. Its budget is
  `ConfigurationBudget::for_connection`, which debits the epoch and the
  connection ledger both-or-neither. Any refusal (epoch or connection) poisons
  the ledger permanently.
- Play packets are NOT charged by the ledger; they stay under the existing play
  ingress budget. Login egress is not charged separately.

Six new actual-runtime regressions are in `ordered_owner_tests`. They drive
the real `run` over TCP, or the real adapted play/configuration route:
`owner_connection_ledger_bounds_explicit_login_ingress`,
`owner_connection_ledger_login_lifetime_expires_without_traffic`,
`owner_connection_ledger_spans_login_and_configuration` (with a
default-allowance control),
`owner_reentered_epoch_charges_remaining_connection_allowance` (with a spent-0
control), `owner_connection_epoch_limit_refuses_reentry_before_any_bridge` and
`owner_connection_ledger_charges_atomically_with_the_epoch`. Negative checks
on the worker (integration/local-negative-connection-ledger.txt) undo each
mechanism in turn: login charge, epoch admission, a shared ledger (a fresh one
per epoch) and the login deadline. In every case the targeted tests FAIL, and
the source is restored afterwards. Driver minimum: ordered-owner 22 → 28.
check.py gained `test_connection_ledger_spans_login_and_every_epoch`, for 7
structure tests.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and
earns no points. Still missing for `owner`: negotiated split grants and
routing, play-phase connection-wide accounting, awaited async host/main-thread
completion, and generic prepared jobs beyond configuration. Profile-retaining
reconnect after transfer stays refused. **32/100; CANNOT JOIN.** Both finish
refusals and the default split/flag opt-outs remain. No mod rewrites, live
tests, merge, force push, visibility or schedule changes. Commit footer:
`AI-Assisted-By: Viktor`.
Hosted run 46296587945 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46296587945) PASSED at exact source fbe19c86437cf6650c37c074eb95cfd0f10df159 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 3ec04949f53104abb4052c7ca48cd4b3bd7e60e6aea60184b157228c45249c9c. Retained integration/hosted-46296587945-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 28 ordered-owner (all six ledger tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 7 patch structure tests and full-driver passed. Progress metadata runs 46296587938 (push) and 46296595152 (PR) also passed.

--- Prior checkpoint follows ---

# Owner increment — explicit profile survives play re-entry and transfer (hosted validation PASSED; no points)

Continues verified remote HEAD d6afe4e87940013ba555f31d382f6e899692177c (owner
epoch fence, hosted run 46281860634) without replacing newer work. It closes the
"Lifecycle/profile" gap recorded in docs/ordered-connection-owner.md: once a
connection was in play, the engine forgot the explicit NeoForge profile.

- Play `StartConfiguration` called the profile-less `configure(..., None)`
  wrapper and fell back to vanilla configuration behaviour. `run` now passes the
  connection's `early_profile` into `receive_play_with_profile`, and re-entry
  calls `configure_with_profile(..., early_profile)`. The re-entry therefore
  starts ONE fresh owner epoch/bridge, bound to the new adapter incarnation, and
  resets it exactly once on exit. Lifting the finish refusal is not part of this.
- Play `Transfer` used to publish `Event::Transfer`, and that reconnects through
  the ordinary profile-less entry. With an explicit profile it now fails with
  `play/transfer: explicit NeoForge profile must be reselected` before any event
  is published. This matches the configuration-phase transfer refusal. The
  profile-less route still hands the transfer off unchanged.
- `receive_play` survives only as a `#[cfg(test)]` wrapper (profile None) for
  the engine's own tests. The profile-less `configure` wrapper is also
  `#[cfg(test)]` now, since production has no caller left.

Two new actual-runtime regressions in `ordered_owner_tests` drive the real
adapted 1.21.1 play route (`Connection`, adapter, `QueuedWriter`):
`owner_play_reconfiguration_renegotiates_explicit_profile_with_fresh_epoch`
and `owner_play_transfer_requires_profile_reselection`, which also covers the
no-profile control. Negative check on the worker: with the old behaviour
temporarily restored (profile `None`, transfer guard disabled) the transfer test
FAILED and the reconfiguration test hung until the 420 s timeout, so both tests
discriminate. Driver minimum: ordered-owner 20 → 22. check.py gained the
structure test `test_explicit_profile_survives_play_reconfiguration_and_transfer`
(6 structure tests).

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection can actually reach play, so it is not a joining
path and earns no points. Still missing for `owner`: negotiated split grants
and routing, connection-wide login/play resource policy, awaited async
host/main-thread completion, and generic prepared jobs beyond configuration.
Profile-RETAINING reconnect after transfer is deliberately refused rather than
implemented. **32/100; CANNOT JOIN.** Both finish refusals and default
split/flag opt-outs remain. No mod rewrites, live tests, merge, force-push,
visibility or schedule changes. Commit footer: `AI-Assisted-By: Viktor`.
Hosted full run 46288014584 on f269c9f FAILED (21/22 ordered-owner; artifact digest sha256:3a24a39268d4be134ebc36c821c4f1876335c635c29f21bdb052e7678c38b909, log in integration/hosted-46288014584-full-check.txt): play StartConfiguration queues ConfigurationAcknowledged asynchronously, so ordering the re-entered epoch could observe the writer still in play. Fix (4f7bfea05574e5d92f9c8676631f812b998f5367): before ordering a re-entered (non-initial) epoch, the engine waits on a QueuedWriter FIFO barrier bounded by the epoch deadline. Local 1-CPU stress (integration/local-stress-play-reentry-barrier.txt): without the barrier 49/50 runs failed, with it 200/200 passed.
Hosted run 46291405604 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46291405604) PASSED at exact source 4f7bfea05574e5d92f9c8676631f812b998f5367 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub's recorded digest d34f41827a9dff46a4bacff622f0eafe42732ef41aaa82a70e62899e451b1847. Retained integration/hosted-46291405604-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 22 ordered-owner / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 6 patch structure tests and full-driver passed. Progress metadata runs 46291405582 (push) and 46291409499 (PR) also passed.

--- Prior checkpoint follows ---

# Owner increment — owner epoch bound to the adapter incarnation (hosted validation PASSED; no points)

Continues verified remote HEAD b809a6e1c732fbf26868c05de1c0775fa598a2c5 without
replacing newer work. Before this change the runtime owner's Loader epoch
(`ordered_owner::Epoch`, a process counter) and the adapter's phase-incarnation
fence were two separate notions. Reply batches captured a FRESH fence at
admission time, so a reply the old epoch produced would still have been admitted
after a real phase re-entry into a successor configuration of the same
connection. This change binds them together on the actual runtime path:

- `ConnReader::configuration_fence()` captures this exact physical adapter plus
  its current incarnation; `ConfigurationFence::is_current()` checks it under the
  adapter domain; `ConfigurationOrder::admit()` refuses wrong-connection, stale
  (including a re-entered successor) and closed fences before anything is queued.
- `configure_with_profile` binds the owner (`OrderedOwner::bind_adapter`) right
  after `order_configuration`, before any Loader work. `receive`/`dispatch`
  refuse terminally (resetting the bridge) once that incarnation ends, before
  the Loader observes a mixed phase/epoch. `poll_idle` refuses a stale partial
  assembly; with no reassembler it has nothing to expire and leaves the finish
  refusal diagnostic in place. The 1.21.1 adapter switches reading to Play
  when it TRANSLATES a wire finish, while generated packets queued ahead of that
  finish are still being read.
- Every early reply batch and engine keepalive goes through
  `QueuedWriter::send_epoch_batch` under the owner's `admission_fence()`, never a
  fresh capture. Execution still re-checks the same fence in
  `send_configuration_batch`.

Three new actual-runtime regressions in `ordered_owner_tests` use the real
`Connection`/adapter/`QueuedWriter` with REAL wire traffic for the re-entry
(finish read, pinned finish sent, play StartConfiguration read,
ConfigurationAcknowledged sent):
`owner_epoch_fence_refuses_loader_work_after_real_phase_reentry`,
`owner_epoch_reply_batch_cannot_escape_into_successor_incarnation`
(the stale batch emits zero packets; the successor's own fence emits) and
`owner_epoch_fence_refuses_wrong_connection_and_mixed_phase_before_effects`.
Driver minimum: ordered-owner 17 → 20. check.py gained a structure test
showing the bind happens before Loader work and that admission uses the epoch fence.

Local worker validation (exact patch, pinned Horizon ae632edf, Rust 1.97.0, full
`.github/workflows/horizon-full.yml` mirror): core, patch, fetch and full steps
all passed. 16 companion / 10 early configuration / 20 ordered-owner / 23
protocol-framing / 81 network-filter passed (3 ignored). Hosted run 46281860634
("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46281860634)
PASSED at exact source 6990fa3f3311d60e579863981c17a6b95c75373b (Horizon pin
ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded
artifact ZIP SHA-256 equals GitHub's recorded digest
19026baf83e6c72a935056fd49be2e6e9a2c8f621104ac3063e4c61f97d69157. Retained
integration/hosted-46281860634-{companion-isolated,core,full-check,full-driver,
patch,scope}.txt: 16 companion / 10 early configuration / 20 ordered-owner / 23
protocol-framing / 81 network-filter passed (3 ignored); 182 core tests EACH
debug AND release; 35 driver tests; isolated companion 18; patch structure
tests (5, including the owner-epoch ordering test) and full-driver passed.
Progress metadata run 46281860707 also passed.

This is NOT full owner completion and earns no points. Still missing: negotiated
split grants and routing, connection-wide login/play resource policy, awaited
async host/main-thread completion, generic prepared jobs beyond configuration,
and profile-safe reconnect/transfer. **32/100; CANNOT JOIN.** Both finish
refusals and default split/flag opt-outs remain. No mod rewrites, live tests,
merge, force-push, visibility or schedule changes. Commit footer policy is now
`AI-Assisted-By: Viktor`. Earlier commits keep their published footers; history
is not rewritten.

--- Prior checkpoint follows ---

# Active continuation — shared adapter domain and admission fences (hosted validation pending)

Continues verified remote HEAD458ce6fcc552086f9bebd0bfbfd2e58142448201 without replacing newer work.
The patch now gives both Session phase transitions, translation and generated-queue
access one shared transaction domain. Explicit NeoForge configure opts into keeping
that domain through each whole admitted reply batch and real socket write completion.
Queued batches capture physical-adapter + monotonic phase-incarnation fences at
admission, and refuse stale/wrong-connection/unfenced execution. New opaque prepared
originals retain that same fence and use direct framing, not a second translation.
Reconstructed-original phase checks and adaptation share a transaction as well.
Ordinary vanilla/Horizon emission does not acquire the new domain across socket I/O.
Cancellation retains its independent physical closer so blocked emission can unwind.

Five new actual-protocol regressions cover both transitions/queue drains blocked by
the same domain, emission/preparation ordering, re-entry/wrong-connection staleness,
zero-output stale/unfenced/finish batch refusal, and TCP compression/encryption matrix.
Existing policy/bootstrap entry tests now establish real protocol767 configuration
instead of using unadapted memory connections. Driver minima require all17 owner /
22 protocol-framing regressions (previous minima did not require all new a1 tests).
Local patch/reverse/restoration+endpoint9/table1 and Python driver35/metadata28 pass.
Full actual-client typecheck and these new socket/owner tests are PENDING until this
new source's own standard hosted workflow finishes; do NOT infer they ran locally.

Early inspection is no longer approval-blocked: prior a1fdf5c full run46163205119
was observed IN_PROGRESS in its full engine step, not successful. Its metadata runs
46163205043/46163209959 succeeded. Retain its exact-SHA artifact on completion.

This is substantive central serialization work, NOT full owner completion. Dispatch,
all generic prepared jobs/adapter-generated queues across epochs, negotiated split
grants and routing, connection-wide login/play resource policy, asynchronous host
completion and profile-safe reconnect still need completion/proof. Legacy Vec-returning
preparation/detached framing seams remain caller-serialized and grant no authority.
Both finish refusals and default split/flags opt-outs remain. **30/100; CANNOT JOIN.**
No partial credit, rubric changes, mod rewrites, live tests, merge, force-push,
visibility or schedule changes. Every published commit has required AI attribution.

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

# Current milestone attempt (full validation pending)

The new actual-path patch adds physical detached cancellation + shared terminal
invalidation, an explicit-profile epoch cumulative/deadline policy, and automatic
Transfer refusal instead of profile-less fallback. See NEXT_AGENT.md for policy,
regressions and limitations. This is NOT full connection ownership: adapter phase
and queue serialization, real bidirectional split authority, connection-wide
budgets and complete profile lifecycle remain missing. No criterion awarded;
**30/100, CANNOT JOIN**, all finish/default opt-out gates retained. Older exact-SHA
validation below applies only to that recorded source until a new run succeeds.

# Next production milestone: one ordered connection owner

Status: **partial runtime prerequisite implemented; full owner NOT complete**.
At source `d0c05270057bc69da8082a229dc265f5d4929bdf`, actual early configure
uses the merged per-configuration bridge owner plus awaited, capacity-charged
batch writes, cancellation, terminal physical closure, old-reader invalidation
even without a shared writer, and immediate bridge reset.
Selected actual-engine validation [run46161098482](https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46161098482)
passes12 owner tests (plus other retained suites in NEXT_AGENT.md). This does NOT
serialize both adapter transitions, prepared originals, adapter queues or stale
callbacks under one connection owner. Production split remains disabled. The
acceptance matrix below remains the gate, not a claim already satisfied.
`owner` is in_progress and earns zero of its4 points; overall remains30/100.

Write receipts establish worker write_all completion only, never peer receipt,
flush, semantic host completion or negotiated split authority. The early stack
guard closes on every exit because finish/play remain deliberately unsupported.
This continues NEXT_AGENT.md's first dependency, not a new handshake claim.
Target remains MC1.21.1 / protocol767 / NeoForge21.1.248, pinned Horizon
`ae632edf48f6cae3ba52a5c81523ec712488c9cc`.

## Why the existing seams are not enough

The actual inbound decoder, pure outbound preparer and synthetic TCP matrix pass
at `fb0294b4976bd78d4ee4cbfce44a6f049e0a4307`; see
[horizon-split-seam.md](horizon-split-seam.md),
[horizon-split-outbound-seam.md](horizon-split-outbound-seam.md) and retained
`integration/hosted-46087704109-full-check.txt`. Those tests assemble boundaries
manually. They do not install production routing or provide shared ownership.

Reading both adapter phases is not synchronization. Detached NETWORK preparation
cannot attest a live socket/epoch. Existing QueuedWriter's ordinary 16MiB budget
is not atomic fragmented-batch admission, idle expiry or awaited completion.
No runtime caller may infer split authority from a registration list, packet
threshold, successful decoding or preparation.

## Ownership contract to implement in the actual client

Choose an owner architecture only after inspecting the actual connection and
adapter code at the pin. An event-loop/actor is a possible approach, not an
implemented API or mandate. Its serialization domain MUST encompass:

- Both adapter phase transitions and the exact connection/configuration epoch.
- Socket ingress, reconstructed-original decoding and actual host dispatch.
- Negotiated authority, Loader state, staging and revocable host inventory.
- Outbound original preparation, adapter-generated inbound/outbound queues,
  whole-batch reservation, serialized framing and queued/socket write completion.
- Idle timers, cancellation, detached-socket closer and terminal teardown.

Tag pending work and grants with an epoch. Reject stale callbacks, timer events,
prepared originals and batches after disconnect/reconnect or reconfiguration.
Async work completion must report to that owner; a new mutex around only the
split assembler does not serialize the connection. Do not hold an engine/main
thread lock across awaits or let cyclic wait dependencies deadlock teardown.

## Actual production-path acceptance matrix

| Area | Required assertions |
| --- | --- |
| Phase/epoch ordering | Deterministic barriers interleave ingress, outbound preparation, BOTH adapter transitions, queued replies and disconnect. No original observes a mixed phase/epoch; stale work has no effects on its successor. |
| Negotiated authority | Exact selected setup and real installed handlers provide each direction's grant. Missing, wrong-direction, wrong-phase and stale grants refuse before effects. Unregister/revoke cannot leave usable cached grants. |
| Exactly-once transforms | Prepare an original once, split once, map each envelope once. Unsplit prepared originals enter direct framing, never ordinary adapter translation again. Preserve both adapter-queue orders. |
| Atomic admission | Reserve the whole batch under the owner. Budget/allocation/backpressure failure exposes zero fragments. Bound original count, envelope count, pending bytes, connection traffic and deadlines including ordinary traffic. Never introduce an unbounded queue. |
| Serialized emission | No other original or phase transition interleaves within an admitted fragment batch. Compression/framing/encryption/counters occur at actual emission, not pure preparation. |
| Awaited completion | A queue insertion is not dispatch/write success. Required task progress waits for actual host/main-thread and transport completion. Cancellation or failure after partial output terminates; no ambiguous replay or invented acknowledgment. |
| Idle deadline | Partial assembly expires without any subsequent incoming packet. Ordinary traffic or duplicate fragments cannot extend its absolute lifetime. Timer cancellation/replacement is epoch-safe. |
| Terminal cleanup | Malformed, unsupported, admission/dispatch/write, timeout and phase failures revoke grants, reset Loader/content and close the actual transport, including externally owned detached sockets. One terminal cause, no later success/ack. |
| Lifecycle/profile | Exercise reconnect, transfer and configuration re-entry. Retain or deliberately renegotiate the explicit NeoForge profile; never accidentally fall through the ordinary `configure(..., None)` wrapper to vanilla behavior. |
| Regression scope | Actual runtime entry points, not a second synthetic owner façade. Exercise split/unsplit cases and TCP across compression on/off × encryption on/off; preserve vanilla/Horizon routes. |

Record exact tested source SHA, tests run, ignored tests, failure diagnostics and
retained output. Update the tracker only for criteria actually satisfied. Do not
call the owner complete on phase snapshots or standalone splitter tests alone.

## Follow-on boundaries (not solved by the owner)

1. Audit a full exact-version required/conditional configuration task matrix:
   registration/negotiation, frozen registries, config files, data maps, extensible
   enums, feature flags and split. For every task record authority, ordering,
   bounds, real host effects, async barriers, timeout and failure/ack behavior.
2. Host feature evidence must describe real enforced implementations, distinguish
   unavailable from genuinely known-empty, bind to implementation lifetime and
   revoke stale profiles. Peer/world flags and pack hashes are not evidence.
3. Publish real both-way semantic content atomically: items/components, block
   states/chunks/palettes, entities/serializers, recipes/tags/menus and remaining
   content-bearing paths. Numeric maps alone do not supply those semantics.
4. Define a usable extension contract: per-connection state, negotiated sends and
   replies, configuration AND play routing, lifecycle/reset hooks, asynchronous
   completion and bounded diagnostics. Current stateless callbacks are not this.
5. Prove isolated exact loader-only and minimal fixture-mod interoperability with
   meaningful bidirectional world interaction and reconnect/failure coverage.
   Conditional tasks need controlled fixtures even if loader-only omits them.

Both core and engine finish refusals remain during owner/task/content work. Once
all prerequisites genuinely exist, replace hard refusals with reviewed conditional
completion barriers in a dedicated milestone, and validate those barriers with
live tests before claiming completion. Never remove the refusals unconditionally
or forge finish simply to obtain a join log. Use isolated exact-version servers,
not the auto-updating production pack. No individual mod rewrite belongs here.
