# Step 9 increment: explicit play ingress and engine replies

This is partial implementation, not completion of the `owner` row.
**34/100; CANNOT JOIN.** Both production finish refusals remain unchanged.
No Minecraft server was started.

The explicit-profile play loop now charges its existing connection ledger for
wire ingress before adapter translation/filtering, decoding and bundle retention.
The new opt-in `ConnReader::recv_observed` observes every decoded wire packet,
including unknown ids that the adapter discards. Adapter-generated packets and
replayed bundle entries are not additional wire ingress. Byte accounting uses
the payload length plus a conservative five-byte packet-id allowance.

Engine replies and test-only plug reply batches are charged atomically and
submitted through one awaited writer batch. A refused batch writes nothing.
The play-to-configuration acknowledgement is charged before the phase change.
An explicit play exit closes both transport halves, including when the shared
writer slot has been removed. Vanilla/Horizon connections keep the old route.

`owner_play_accounting_precedes_filtering_bundling_and_replies` exercises the
actual play loop over the pipe and all four TCP compression/encryption cells.
It covers exhausted ingress, rejected replies, one admitted exchange, bundled
replay, adapter-discarded ids and byte-limit refusal. The existing re-entry test
now reserves two additional packet debits for play ingress/acknowledgement.
The full driver minimum is raised to 55 ordered-owner tests.

Validation at this checkpoint: 41 integration Python tests, 28 progress tests,
the core suite on the native GNU target and 32 isolated companion/endpoint tests
passed. The isolated companion checker does not compile the play loop or run this regression; full
engine validation must be checked on the exact pushed SHA before claiming it.
The first default-target core attempts exceeded the command time limit; the
explicit native-target run with local build artifacts passed. Formatting was applied with Rust 1.97.0, skipping missing child modules
in the partial scratch checkout.

Still missing: play split routing in both directions, generic prepared host jobs
beyond configuration, game-thread outbound coverage and full phase-wide policy.
The earlier unknown-id accounting gap is closed only for this play receive path;
login/configuration still need their own accounting review in step 11. This does
not award tracker points or authorize any production join.
