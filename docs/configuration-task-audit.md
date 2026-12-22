# Configuration task audit and owner evidence reconciliation (documentation only; no points)

Baseline: MC 1.21.1 / protocol 767 / NeoForge 21.1.248, Horizon pin
`ae632edf48f6cae3ba52a5c81523ec712488c9cc`. This audit covers follow-on
boundary 1 of docs/ordered-connection-owner.md and the source-audit part of the
tracker's `negotiation/routing` row. It also reconciles the owner acceptance matrix
against retained actual-route evidence, and prepares, without acting on, the
dedicated conditional-barrier milestone.

It changes no code, finish refusal, default opt-out or tracker status. **Still
32/100; CANNOT JOIN.** It is a read-only source audit, not a server capture.
Statements marked *unverified* need the patched Minecraft sources or an isolated
server, neither of which was used.

> GOAL.md step 2 update: the vanilla/NeoForge interleaving and the `checkPacket`
> call site marked *unverified* below are resolved from the userdev patch and
> NetworkRegistry in docs/STOCK_CONFIGURATION.md. JoinWorldTask placement is
> still vanilla text not in the pinned bytes.

## Sources read

The NeoForge sources artifact
`https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.248/neoforge-21.1.248-sources.jar`
was downloaded outside the repository. Its SHA-256 is
`b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`, the same
value already pinned in docs/java-reference.md. The files read, with their SHA-256
values (paths relative to `net/neoforged/neoforge/`):

| File | SHA-256 |
|---|---|
| network/ConfigurationInitialization.java | 1a6c6c85af5e234035e003cd87d621c7dc238813d26254bd9112391658611f03 |
| network/NetworkInitialization.java | b321425176641f7c90864055e3895919364f2397bf0284e00b9a13909750d570 |
| network/registration/NetworkRegistry.java | 9bd813102262dfad3efa26436f200d34c824d0eb14f6321dec798ad2f0b35e29 |
| network/configuration/CheckExtensibleEnums.java | 40061dc46499dce92eb9aed2f94f36a075251295d29e8a7d3124f7a0d55ce559 |
| network/configuration/CheckFeatureFlags.java | 072f2fb927488e2b473dbe070457cb4dd5bfaa315b623324c9d4598008482fdd |
| network/configuration/CommonRegisterTask.java | 308535d7d37c2a61d4fbd1daf7bf9722ba3321ae8c72fa78ba97be00354f6d96 |
| network/configuration/CommonVersionTask.java | 22f7f2269b8361c9e8a8b89d72c2dbaaec100752962673543b69aa65dad56ea3 |
| network/configuration/RegistryDataMapNegotiation.java | 63f43277e95e61edacb200cb745404ec5e5e04e3777b09458f63ef126954ee75 |
| network/configuration/SyncConfig.java | 605c3de2dc0c6843ee913a5afe3cdc9acb97bd777add08a956e9711b3b233a65 |
| network/configuration/SyncRegistries.java | 3474ae1804eedf820ffd66fe8d34c3ac30d6659bb983472aa7f7c3589a3f9dce |
| registries/datamaps/builtin/NeoForgeDataMaps.java | 595f7159b113ab59de4c77b8cae524a3bc32647c3fd1c0e8b8aa3abeb49c2ec9 |

Also read, without retaining hashes: the payload records under `network/payload/`,
`network/ConfigSync.java`, `network/handlers/{Client,Server}PayloadHandler.java`,
`network/filters/GenericPacketSplitter.java`, `network/connection/ConnectionType.java`,
and `registries/{RegistryManager,ClientRegistryManager}.java`.

The artifact contains no patched Minecraft sources. Two things therefore stay
*unverified*: where vanilla tasks sit relative to NeoForge's event-registered tasks
(`ServerConfigurationPacketListenerImpl`), and where `NetworkRegistry.checkPacket` is
called. The same applies to the list of `@NetworkedEnum` classes, which live in the
patched Minecraft classes.

## Exact-baseline task graph (server side)

The modded query/setup exchange (`neoforge:register` / `neoforge:network`) runs
before any task. A client that answers the query becomes `ConnectionType.NEOFORGE`
(NetworkRegistry.java around line 667). This project's explicit profile answers the
query, so **its connections are NEOFORGE-type**.

`configureEarlyTasks` (which runs before vanilla's `SynchronizeRegistriesTask`)
adds SyncRegistries only when the connection is not in-memory and all three
frozen-registry channels are negotiated. `RegisterConfigurationTasksEvent` then
registers the following, in this order: CommonVersionTask and CommonRegisterTask
(both only if both common channels are present), SyncConfig (only if
`neoforge:config_file` is present), and then RegistryDataMapNegotiation,
CheckExtensibleEnums and CheckFeatureFlags (always registered; each decides
internally).

| Task | Runs when | Server sends | What finishes it | This project now | Loader-only outcome for this client |
|---|---|---|---|---|---|
| CommonVersionTask | both `c:` channels | `c:version` (V list) | client `c:version` reply, then `finishCurrentTask` | Implemented, ordered and bounded (tests/loader.rs, companion contract) | Completes |
| CommonRegisterTask | both `c:` channels | `c:register` v1/play | client `c:register` reply | Implemented: v1/play only, after version, once | Completes |
| SyncRegistries | all three `neoforge:frozen_registry*` channels negotiated and not in-memory | sync_start (list of R), frozen_registry snapshots, sync_completed (unit) | client echoes `frozen_registry_sync_completed` | Bounded codecs and staging exist (src/registry_sync.rs); the companion does not offer the channels | Skipped. The effect on play semantics of not syncing NeoForge's own registry IDs is *unverified* (content rows) |
| SyncConfig | `neoforge:config_file` negotiated | one `config_file` per SERVER config (S name, byte[] contents) | finishes right after sending; there is **no client ack** | Not offered; refused as an unsupported task if received | Skipped. Server config values are not mirrored (play semantics only) |
| RegistryDataMapNegotiation | always | without `known_registry_data_maps`: disconnect if any data map is `mandatorySync`, otherwise finish. With it: `known_registry_data_maps` | client `known_registry_data_maps_reply` | Not offered; refused if received | Finishes without a channel: all ten NeoForge built-in data maps use `.synced(..., false)` (NeoForgeDataMaps.java), so none is mandatory |
| CheckExtensibleEnums | always (skipped only in memory) | NEOFORGE-type: **always** `extensible_enum_data` (list of EnumEntry: class S, NetworkCheck S, optional ExtensionData(V vanilla, V total, list of S)), **regardless of channel negotiation**. OTHER: finish, or disconnect if a clientbound enum is extended | client `extensible_enum_ack` (unit, zero bytes) after an equality check | **Not implemented.** Any receipt is a terminal `UnsupportedTask` (tests/core.rs, tests/loader.rs, bridge_contract_tests.rs) | **Blocks configuration even loader-only.** Either the client receives this payload and must answer, or the server's `checkPacket` refuses the send for an unnegotiated channel. Which one happens is *unverified* (call site not in this artifact), but neither lets this client complete |
| CheckFeatureFlags | always (skipped only in memory) | if NEOFORGE and `neoforge:feature_flags` is negotiated: `feature_flags` (set of R). Otherwise: finish if the server has no modded flags, else disconnect | client `feature_flags_ack` (unit) | Codec and equality task implemented; off by default because there is no genuine host inventory (docs/FEATURE_FLAGS.md) | Finishes without the channel if the server has no modded flags. Whether NeoForge itself adds any modded flag is *unverified* (needs the FeatureFlags registry at runtime) |
| (filter) neoforge:split | splitter installed on the connection | `neoforge:split` fragments | none; transport only | Configuration direction is owned by the actual route (owner rows below). Play is gated | Not a task |

Upstream client semantics that a correct Horizon host would need, for each task
with a semantic host:

- **Enums:** compare by class name. An entry is a mismatch only where either side
  is extended. Then check NetworkCheck, vanilla/total counts and the names of the
  added values. Ack only on full agreement; otherwise disconnect without an ack.
- **Data maps:** compare the mandatory sets in both directions. Reply with the
  known data maps; disconnect on missing mandatory maps.
- **Config files:** apply only on a non-local server, and only to known file names.
  There is no ack.
- **Frozen registries:** apply the snapshots atomically and echo `completed`.

## Owner acceptance matrix, reconciled against retained evidence

Evidence is the latest hosted run, 46344680011 at 4a2aa57 (44 ordered-owner tests),
plus the retained `integration/local-negative-*.txt` files. "Configuration" means
the explicit-profile `configure_with_profile` route. No row is proved for play.

| Row | Actual-route tests (configuration) | Retained negatives | Unproved, or negatives that were not detected |
|---|---|---|---|
| Phase/epoch ordering | owner_epoch_fence_refuses_wrong_connection_and_mixed_phase_before_effects, owner_epoch_fence_refuses_loader_work_after_real_phase_reentry, owner_epoch_reply_batch_cannot_escape_into_successor_incarnation, owner_split_grant_and_partial_assembly_never_cross_epochs, owner_immediate_replies_never_overtake_pending_host_work | host-completion (overtake mutation detected) | The configuration→play transition never runs, because finish is refused, so "both adapter transitions" is only proved for play→configuration re-entry. There is no deterministic-barrier test that interleaves outbound preparation with disconnect beyond the cases listed. The epoch-fence rows have no retained negative file |
| Negotiated authority | owner_negotiated_split_grant_reassembles_on_the_actual_route, owner_split_without_negotiated_inbound_grant_refuses_before_effects, owner_without_authority_never_reassembles_split, owner_revoked_split_grant_is_dropped_and_never_reused, owner_oversized_reply_without_serverbound_grant_refuses_before_any_write, owner_raw_split_replies_and_revoked_serverbound_grant_refuse | split-authority, outbound-split | Not discriminated by any test: re-syncing the grant immediately before the first fragment or before emission (an asynchronous revocation race; kept as defence in depth). Play grants: gated |
| Exactly-once transforms | owner_reassembles_split_then_dispatches_exactly_once, owner_oversized_reply_is_split_once_under_a_negotiated_serverbound_grant, owner_verifies_split_encoding_and_admits_nothing_on_failure | outbound-split (unsplit, verify) | Adapter-queue order is only preserved for configuration. Prepared play originals do not exist (gated) |
| Atomic admission | owner_batch_admission_counts_packet_count_outer_and_inner_capacity, owner_configuration_byte_budget_refuses_reply_before_any_admission, owner_configuration_cumulative_budget_counts_ordinary_ingress_and_egress, owner_cumulative_batch_charge_is_checked_atomic_sticky_and_epoch_local, owner_connection_ledger_* (4), owner_host_work_is_bounded_and_expires_with_the_epoch | connection-ledger | Connection-wide accounting in play: gated |
| Serialized emission | owner_batch_completion_waits_for_real_pipe_write_and_preserves_order, owner_batch_tcp_completion_compression_encryption_matrix, owner_split_both_directions_over_tcp_compression_encryption_matrix | tcp-split-matrix (cipher desync, one-sided compression, unsplit: all detected) | Play: gated |
| Awaited completion | owner_awaits_async_host_completion_without_further_traffic, owner_finish_refuses_pending_host_work_and_late_completion_is_stale, owner_failed_abandoned_or_invalid_host_work_terminates_before_effects, owner_batch_dropped_receipt_cancels_without_waiting_or_replay, owner_batch_peer_failure_is_not_reported_as_queue_success, owner_batch_timeout_closes_blocked_transport_and_cancels_later_jobs | host-completion | In local-negative-host-completion.txt, owner_failed_abandoned_or_invalid_host_work_terminates_before_effects stays green under every mutation. It is therefore not the discriminating test; others are. Semantic host/main-thread completion uses a synthetic host, because there is no real content host |
| Idle deadline | owner_idle_deadline_is_absolute_and_replaced_per_assembly, owner_configuration_lifetime_expires_without_another_incoming_packet, owner_connection_ledger_login_lifetime_expires_without_traffic, owner_idle_poll_is_terminal_after_teardown | idle-deadline | Removing `receive`'s `poll_idle` was NOT detected: the loop-top poll makes it redundant on this route. The 30 s value is only covered by core tests, because the route test scales the clock ×100 |
| Terminal cleanup | owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause (7 failure classes × the TCP matrix), owner_bootstrap_failure_closes_transport_without_loader_or_ack, owner_missing_shared_writer_still_closes_reader_and_discards_old_epoch | terminal-cleanup | Two mutations were NOT detected. Removing the reader shutdown is redundant on TCP, since QueuedWriter closes with Shutdown::Both. Removing the eager bridge reset in `terminate` is invisible because `Drop` still resets exactly once |
| Lifecycle/profile | owner_configuration_transfer_requires_profile_reselection_in_both_entries, owner_play_transfer_requires_profile_reselection, owner_play_reconfiguration_renegotiates_explicit_profile_with_fresh_epoch, owner_reentered_epoch_charges_remaining_connection_allowance, owner_connection_epoch_limit_refuses_reentry_before_any_bridge | connection-ledger (epoch limit, re-entry charge) | Profile-retaining reconnect after a transfer is refused by design and not implemented. Live reconnect: not run (no live tests) |
| Regression scope | owner_drives_real_configure_with_batch_reply_refusal_and_reset; 23 protocol-framing and 81 network-filter tests (3 ignored) for vanilla/Horizon routes | — | The 3 ignored network-filter tests are not run. Play: gated |

Summary: every row has configuration-phase actual-route coverage. Every row's
play-phase part is unproved, and the configuration finish refusal is what blocks
it. Five negative mutations were recorded as not detected or not discriminated
(listed above). None of them hides a missing runtime behaviour: each is backed by
a redundant guard that the same tests do exercise.

## Preparing the dedicated conditional-barrier milestone (no action taken)

### Where it sits in the tracker

In progress/compatibility.json, `live/finish-proof` is the last dependency on the
path to joining. It depends on fixture-join and live-lifecycle, which depend on
baseline-join, which depends on task-order, java-split, diagnostics, items,
blocks, entities, recipes-tags, resource-semantics and launcher. Unlocking the
production finish now would be premature by the project's own graph.

There is also a circularity. The play-phase `owner` work needs a play phase to
test, but production play is only reachable after finish-proof.

### Approval scopes that would break the circularity, from narrowest to widest

**P1, test-only play entry (no production change).**
- Permit a `#[cfg(test)]` harness inside the patched engine. A scripted in-process
  server completes configuration, and a test-only barrier lets the actual net.rs
  play loop run on the same owner/epoch.
- Both production refusals (core `finish_configuration` and the engine latch
  `modded_play_boundary_not_implemented`) stay byte-identical. check.py would add a
  structure test asserting both.
- This needs Capy's explicit approval, because it deliberately routes around the
  latch in test builds.
- It enables the play rows of the owner matrix (split routing in both directions,
  play accounting, generic prepared jobs) under hosted CI.
- No server, no paid resources, no live test.

**P2, conditional production barrier.** Replace the hard refusals with reviewed
conditions: every required task completed and acknowledged, no pending host work,
a content transaction committed. Per the tracker, this is only meaningful after
task-order and the content rows. It needs approval and P3.

**P3, isolated exact-version server (live tests).** Required for baseline-join,
fixture-join, live-lifecycle and finish-proof. Prerequisites:

- **Server software:**
  - NeoForge 21.1.248 installer from maven.neoforged.net, with its publisher
    .sha256 checked.
  - The official 1.21.1 server, SHA-1 `59353fb40c36d304f2035d51e7d6e6baa98dc05c`
    (already pinned).
  - A Java 21 JDK (Azul 21.0.13.1 is already pinned in docs/java-reference.md).
    The retained worker has no Java installed.
- **Legal:** the Minecraft EULA must be accepted (`eula=true`). That is Capy's
  acceptance to give, not the agent's.
- **Network and auth:** run on loopback only with `online-mode=false`, so no Mojang
  account, credentials or public exposure. Use a fresh, empty world; never the
  production pack.
- **Fixture:** loader-only first. A small licensed fixture mod comes later.
- **Resources:**
  - The retained worker (4 cores, 7 GB RAM, about 445 GB free disk, swapfile)
    should be enough for a loader-only server. That is an inference, not a measured
    result.
  - Hosted CI is an alternative. Neither option needs paid resources beyond those
    already in use.
- **Approval scope to request:**
  - Lift "no live-server tests" for this isolated server only.
  - Capy accepts the EULA.
  - Agree what counts as passing: sanitized logs retained, exact versions recorded.
  - Finish refusals stay in place until P2 is reviewed. The first live runs would
    then document how far configuration gets. With the enum task missing, the
    expected result is a terminal stop at `extensible_enum_data` (see the task
    graph above). That is useful diagnosis, not a join.

## Meaningful safe work that needs no gate decision

1. **`tasks/enums` (tracker not_started, no dependencies).**
   - Bounded `extensible_enum_data` / `extensible_enum_ack` codecs with the
     pinned-Java differential harness that already exists (tests/reference).
   - A one-shot equality task that is off by default and needs an explicit host
     inventory. "Unknown" must never become "known-empty".
   - Wire it into Loader and the companion contract tests, mirroring the
     feature-flag task.
   - This is the concrete loader-only configuration blocker that this audit found.
2. **`transport/java-split` (not_started, no dependencies).** A pinned Java
   GenericPacketSplitter reference against the Rust splitter, covering both
   directions and malformed, limit and threshold cases.
3. **`tasks/data-maps` and `tasks/config-files` (not_started).** Codecs plus
   explicit refusal policy. Loader-only skips both, so they rank lower.

None of these touches a finish refusal or an opt-out, and none earns points by
itself.
