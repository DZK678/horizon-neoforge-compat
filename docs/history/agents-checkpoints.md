# Archived AGENTS.md checkpoints

Historical only — archived verbatim from `AGENTS.md`. Read this file only when
auditing past milestones. Authoritative rules, product goal, and current status
live in [../../AGENTS.md](../../AGENTS.md), [../../GOAL.md](../../GOAL.md), and
[../../NEXT_AGENT.md](../../NEXT_AGENT.md).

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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
`AI-Assisted-By: {AI_NAME)`.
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
visibility or schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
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
`AI-Assisted-By: {AI_NAME)`. Earlier commits keep their published footers; history
is not rewritten.

--- Prior checkpoint follows ---

# Diagnostics increment PASSED its own hosted run — `diagnostics` credited

Continues verified remote HEAD c45155f7f0cb0614be111191926bb6904ee9b5f3 without
replacing newer work. Run 46210216727 ("Pinned Horizon full integration") PASSED
at exact source c45155f7f0cb0614be111191926bb6904ee9b5f3 (Horizon pin
ae632edf48f6cae3ba52a5c81523ec712488c9cc); the artifact ZIP SHA-256 equals
GitHub's recorded digest
b24d894477b3d6b48de37c9668645b0f3679f0e41af0aee78448f0888923031d. Retained
integration/hosted-46210216727-{companion-isolated,core,full-check,full-driver,
patch,scope}.txt: 16 companion / 10 early configuration / 17 ordered-owner / 23
protocol-framing / 81 network-filter passed (3 ignored); 182 core tests EACH
debug AND release (including the 10 tests/component.rs regressions); isolated
companion 18; strict Clippy/fmt/warning-denied docs and full-driver/patch passed.

The bounded, non-rendering Component decoder for setup-failure NBT plus the
explicit phase/channel `DiagnosticContext` therefore credits the `diagnostics`
rubric task (weight 2): **30/100 → 32/100.** This is NOT full owner completion
and removes NO finish gate. Dispatch, generic prepared jobs/queues, negotiated
split grants, connection-wide resource policy, async host completion and
profile-safe reconnect still need proof. Both finish refusals and default
split/flag opt-outs remain. **32/100; CANNOT JOIN.** Next runtime gate remains
`owner` (docs/ordered-connection-owner.md). No mod rewrites, live tests, merge,
force-push, visibility or schedule changes. Every published commit has the
required AI attribution.

--- Prior checkpoint follows ---

# Diagnostics increment — bounded Component semantics (local checks pass; hosted validation PENDING)

Continues verified remote HEAD 700a092c96ee9ff293833f7c2d21562263ad9b54 without
replacing newer work. Adds a bounded, non-rendering Component decoder for the
already-bounded setup-failure NBT plus an explicit phase/channel diagnostic
context. Nothing is rendered: click/hover events, unknown keys, selectors and
NBT paths stay opaque bounded data and are never executed, resolved or
interpolated. Source `f2f26a7df18d206847dddcd1e8ce0cf17fb0b36b`.

- src/component.rs: strict local subset of the MC1.21.1 legacy Component
  grammar (bare string / sibling list / single-content compound; typed style;
  opaque uncertified keys; depth 64 / node 8192 bounds).
- setup_failure.rs + loader.rs: retain raw NBT AND add a bounded
  BTreeMap<Id, Component> plus DiagnosticContext { phase, exact channel }.
- tests/component.rs: ten component/diagnostic regressions.

Local only: fmt/strict Clippy/warning-denied docs clean, core tests debug+release,
six fixtures and 28 progress tests pass. **No rubric points; tracker stays
30/100; diagnostics stays in_progress until this exact source's own hosted run
passes.** Do not substitute run46201054442 or older evidence. Both finish
refusals and default split/flag opt-outs remain. **CANNOT JOIN.**

--- Prior checkpoint follows ---

# Active continuation — shared adapter domain and admission fences (hosted validation PASSED)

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

Full standard hosted run 46201054442 PASSED at exact source
1b4f96183f2e2150d06af7e1811359039a2a0fa5 (Horizon pin
ae632edf48f6cae3ba52a5c81523ec712488c9cc). Artifact ZIP SHA-256 equals GitHub's
recorded digest 6f0e2920f47524be097d48f7de0fd591d3d7c25b546edac870adfd3741759e4c.
Retained integration/hosted-46201054442-{companion-isolated,core,full-check,
full-driver,patch,scope}.txt. Counted results: 16 companion / 10 early
configuration / 17 ordered-owner / 23 protocol-framing / 81 network-filter passed
(3 ignored); core debug+release, strict Clippy/fmt/warning-denied docs, 35 driver
tests and isolated companion passed. The previously failing filter's peer sent
pinned (26.3) clientbound bytes over a protocol767-adapted connection; above id 9
the numberings diverge, so its Transfer case mis-decoded. The peer now renumbers
via ServerVersion::clientbound_id_down; no engine runtime behavior changed.

This is substantive central serialization work, NOT full owner completion. Dispatch,
all generic prepared jobs/adapter-generated queues across epochs, negotiated split
grants and routing, connection-wide login/play resource policy, asynchronous host
completion and profile-safe reconnect still need completion/proof. Legacy Vec-returning
preparation/detached framing seams remain caller-serialized and grant no authority.
Both finish refusals and default split/flags opt-outs remain. **30/100; CANNOT JOIN.**
No partial credit, rubric changes, mod rewrites, live tests, merge, force-push,
visibility or schedule changes. Every published commit has required AI attribution.

--- Prior checkpoint follows ---

# Milestone attempt published — full-engine approval/evidence pending

Runtime source: `a1fdf5c83a36f3035b94a12a9477c4cef19d097f`. Local checks rerun at that EXACT SHA pass;
see docs/validation-owner-a1fdf5c-local.md. Full-engine inspection is blocked on
approval to read GitHub workflow runs filtered by that SHA. No hosted run ID or
success is inferred. Local engine build was safely refused by disk preflight.
Do not award points or substitute earlier hosted evidence. **30/100, CANNOT JOIN**.
The following implementation note describes this runtime source; the new commit
above it is documentation/evidence only, not an additional runtime change.

# Latest milestone attempt — new runtime source awaiting its own hosted validation

Read NEXT_AGENT.md first. Detached cancellation, shared terminal state, bounded
absolute configuration lifetime/cumulative traffic, and fail-closed explicit-
profile Transfer are implemented with ten new regressions. Local isolated checks
pass; full-engine evidence for this new source is PENDING. Do not substitute old
run46161098482. Owner still incomplete: **30/100; CANNOT JOIN**; no points/gates,
split/flag defaults, scope/weights, visibility or schedules changed.

--- Previous checkpoints follow ---

# Latest exact-SHA validation — awaited early writes PASSED

See NEXT_AGENT.md first. Run 46161098482, source `d0c05270057bc69da8082a229dc265f5d4929bdf`:
16 companion / 9 early configuration / 12 ordered-owner / 14 protocol framing /
81 network-filter passed, 3 ignored; core172 EACH debug/release; strict core
checks and full actual pinned client/companion typechecks/lock audit passed.
Retained verified hosted evidence is in integration/hosted-46161098482-*.txt.
Actual early reply batches now await write_all completion with bounded waits,
whole-batch capacity admission, cancellation/terminal physical closure and immediate
bridge reset. The inherited owner remains INCOMPLETE across adapter phases,
prepared originals/queues, detached sockets, lifecycle and real split grants.
No criterion awarded for partial work: **30/100; CANNOT JOIN; both finish gates
and default split/flag opt-outs remain**. This is selected synthetic engine/TCP
validation, NOT all upstream tests, host semantics, Java split interop or live join.
Newer source supersedes prior documented7becb05; preserve exact-SHA distinctions.

--- Earlier checkpoints below are historical ---

# Completion tracking (read alongside NEXT_AGENT.md)

Maintain `COMPATIBILITY_PROGRESS.md` from `progress/compatibility.json`. Run `python3 progress/report.py --check` and progress unittest discovery when updating it. Credit only evidenced complete criteria; changes in scope require a rubric-version change, not hidden exclusions. Tracker arithmetic never authorizes finish or mod rewrites. See `docs/ordered-connection-owner.md` for the next runtime gate.

---

# Latest exact-SHA hosted validation: focused fixes PASSED

Run: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46137932076
Tested compatibility SHA: `7becb053b2d75f4a8978decbd8ecf94fb9d0dd95`.
Horizon pin: `ae632edf48f6cae3ba52a5c81523ec712488c9cc`.
Downloaded artifact SHA-256 verified: `51e780c2b15dedfe656528ea6995f067b205b816eccb3d8cc14584146b259f27`.
Retained `integration/hosted-46137932076-{core,full-check,full-driver,scope}.txt`.

- Full actual patched client + companion typechecks, pinned lock audit and selected engine regressions passed.
- **16 actual companion**, **9 early configuration**, **14 protocol framing**,
  **81 network-filter passed / 3 ignored**. Selected suites, NOT all upstream tests.
- **172 core tests EACH debug and release**, including **37 split tests**;
  strict Clippy, fmt, warning-denied docs, 35 integration-driver tests and six fixtures passed.
- Progress-metadata push/PR workflows passed with 28 validator tests. This checkpoint
  adds malformed-metadata validation and exact-maximum split-boundary test coverage;
  no production runtime routing changed.

Default split/feature-flag opt-ins remain disabled. Both finish refusals remain.
**The client STILL CANNOT JOIN.** No production split route, complete loader tasks,
semantic content application, UI or live join is proven. See NEXT_AGENT.md for
precise continuation priorities; historical counts below do not supersede this run.

---

# Current continuation checkpoint — NEXT_AGENT.md is authoritative

Run 46137932076 validated exact SHA 7becb05 and supersedes the previously pending
outbound validation note. It did not remove a finish gate or prove a server join.
For source runtime priorities and the exact evidence interpretation, read
NEXT_AGENT.md and docs/ordered-connection-owner.md first.

--- Historical checkpoints below ---

# Latest continuation truth — read NEXT_AGENT.md first

Run 46084373021 PASSED at exact SHA 7d053a65902af967c053ab65c32c6d59c058d444:
14 actual companion / 9 early configuration / 6 protocol framing / 81 network
filter passed, 3 ignored; core 153 each debug/release, strict Clippy/fmt/docs.
Retained own-SHA text is in integration/hosted-46084373021-*.txt. Selected suites,
NOT all upstream tests, UI or live join. Newer outbound SHA 77e9cb5 FAILED its
own run 46085995030 on two formatting differences; fix is recorded in NEXT_AGENT.
That outbound work remains unvalidated until its own newer successful run.
Both finish refusals remain. Default split/flags remain disabled. CANNOT JOIN.

--- Historical checkpoints follow; newest NEXT_AGENT entry takes precedence ---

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
# Latest checkpoint: opt-in feature-flag task

See `NEXT_AGENT.md` first for credit-conscious continuation priorities.
Bounded feature-flag equality now has explicit opt-in Loader routing, negotiated
data/ack pair authority and terminal mismatch/ordering cleanup. No default host
inventory, flag-controlled game semantics or Horizon companion wiring is invented.
**153 main/driver tests pass debug/release**, strict Clippy and isolated companion
regressions pass. See `docs/FEATURE_FLAGS.md` and its validation transcript.
Still cannot join; full-engine build, real content mapping and other tasks remain.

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
# Current continuation status (supersedes milestone 0.1 truth below)

Read `docs/PROGRESS.md` and updated README along with the read order below.
This branch adds modded query/setup codecs, an early Loader controller,
handler-backed server selection validation, bounded registry task staging with
mandatory semantic-host commit barrier, and an applicable Horizon early endpoint
patch + companion. Main crate: 90 tests pass debug/release. Patch and companion
contract tests pass in isolation. **Still cannot join.** Full Horizon typecheck,
Java differential codecs, setup-failure NBT Component decoding, actual Horizon
content application, remaining required loader tasks and live joins are missing.
Both core and engine retain hard finish refusal. No individual mod rewrites.
Exact baseline and mandatory AI commit footer policy below remain unchanged.

---
# Development handoff: read before changing this repository

## Goal and user decisions
Build a reusable Horizon Rust client compatibility layer for Minecraft 1.21.1 NeoForge servers so roughly 70 future mod rewrites share loader negotiation, routing, registry translation, and diagnostics. Do NOT rewrite Create, Ponder, Sable, or other mods in this phase. Future mod rewrites will be developed in separate chats.

Intended GitHub destination: organization `horizon-rust-mod-rewrites`, repository `horizon-neoforge-compat`. Keep the repository private unless the owner explicitly requests otherwise. The private repository was created for this handoff. Verify the remote branch and commit before starting work; do not assume an upload succeeded merely because files exist locally.

User's Java client uses NeoForge 21.1.248. The server auto-updates; its actual running build is unknown. Target baseline MC 1.21.1, Java protocol 767, NeoForge 21.1.248. Do not claim all 21.1.x builds compatible.

## Commit policy: mandatory
Every assistant-created commit must disclose AI involvement. Include this footer in EVERY commit, including initial commits and any merge/squash commits you create:

    AI-Assisted-By: {AI_NAME)

(Supersedes the earlier `AI-Assisted-By: QX AI assistant` footer on new commits; earlier published commits keep their footers.)

Do not invent a co-author account or email. Use truthful authorized attribution. Prefer feature branches and reviewable pull requests after initial repository setup; do not force-push or overwrite existing work.

## Read in this order
1. README.md: actual scope and limitations.
2. docs/VALIDATION.md: recorded checks, commands, and limitations.
3. docs/WIRE.md: supported codecs and local policy.
4. docs/HORIZON_INTEGRATION.md: inspected engine integration points and blockers.
5. docs/HANDOFF.md: implementation order, exact-version inputs, adapter boundaries.
6. provenance/neoforge-21.1.248.json and THIRD_PARTY_NOTICES.md.
7. Source and tests themselves. Documentation is not proof of end-to-end functionality.

## Current truth
This is an independent, dependency-free Rust core, NOT a loadable Horizon mod. It CANNOT JOIN a NeoForge server. Full `neoforge:register` / `neoforge:network` negotiation is not implemented. Configuration completion intentionally errors. No Horizon patch has been applied. ID maps exist as infrastructure but are not applied across Horizon's packet/content decoders.

Implemented subset: bounded common negotiation/registration codecs, fail-closed common-task submachine, optional handler-backed extensions, frozen-registry snapshot decoding and explicit atomic registry maps, offline diagnostic CLI and synthetic fixtures.

Prior milestone recorded 33 passing tests in both debug and release with Rust 1.85.1, Linux x86_64 musl, plus formatting, strict Clippy, docs, fixture and source checksums. Re-run checks in your environment. There has been NO live-server join validation or Java/Rust differential reference harness. Synthetic fixtures are not server-captured evidence.

Inspected Horizon source: https://github.com/rdbtCVS/horizon at ae632edf48f6cae3ba52a5c81523ec712488c9cc. This project is not that repository, and the full checkout is not bundled here. Retrieve the pinned public source as needed. Do not rely on previous chat-local directories or downloaded tooling remaining available.

## Next implementation milestone
1. Audit the exact loader source pin and trace complete negotiation/task ordering; add bounded codecs and independent reference equivalence tests for modded registration, setup, and failures.
2. Implement the early Horizon connection bootstrap using the documented integration seams. Check the 1.21.1 version adapter in both directions. Apply the smallest justified core patch if native-mod hooks are insufficient; do not promise a standalone mod without proving that surface exists.
3. Connect actual registry synchronization atomically to a narrowly supported content set. Applying an item map does not establish correct block states, components, chunks, entity serializers or recipes.
4. Validate against an isolated baseline NeoForge server, then a minimal fixture mod. Do not test first against the user's auto-updating production server.
5. Only allow configuration completion/play once required handlers, tasks and mappings are genuinely implemented. Record actual logs and distinguish codec tests, integration tests, and live joins.

Never silently acknowledge unsupported tasks, register placeholder handlers, spoof full mod support, or ignore required payloads. Use bounded inputs and explicit diagnostics with phase/channel/registry context. Reset all connection-specific state on disconnect/reconnect.

The exact production server build and jar versions/hashes will be needed for pack testing, but are not a reason to block implementing/testing the pinned loader baseline.

## Later projects, not current scope
- https://github.com/Creators-of-Create/Create
- https://github.com/Creators-of-Create/Ponder
- https://github.com/ryanhcode/sable

These links identify projects, not exact deployed versions. No implementations or assets from those mods were copied. Sable identifies a PolyForm Shield license: review licensing before copying/translating implementation or distributing a replacement. Do not assume private visibility removes obligations.

## Repository hygiene
Exclude target/, downloaded compilers, upstream source archives, credentials, Minecraft jars/assets, server worlds and logs containing personal data. Keep Cargo.lock, source, tests, synthetic fixtures, provenance metadata, docs and reproduction scripts. Never commit authentication tokens. Maintain truthful milestone status as features are completed.
