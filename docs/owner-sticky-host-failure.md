# GOAL.md step 9 prerequisite: terminal host errors bypass FIFO

The previous `HostCompletions` delivered every result in ticket-begin order.
That is correct for successful replies, but a later error or dropped ticket
could stay hidden behind an unfinished head until the configuration timeout.

The endpoint now latches the first reported failure independently of the
successful-result queue. A failure makes the owner poll ready immediately,
discards undelivered successes, refuses new work and late successful
completions, and is checked before/after bridge receive and before finish.
Successful results still deliver in begin order. Closing the epoch still
overrides completion with `stale_host_epoch`; no successor can receive it.

Behavioral tests cover explicit errors and abandonment behind an unfinished
head and a completed-but-blocked success, across poll, receive and finish.
They assert the original failure, no reply, no bridge receive/finish, sticky
late completion, one reset and stale completion after close. An independent
test preserves reverse-completed successful FIFO order.

The added actual-owner regression repeats both error types over the four TCP
compression/encryption combinations with an unfinished head and a parked
immediate reply. It requires prompt terminal failure, no reply, closed external
socket and stale late completion. Its execution requires the full engine;
the isolated checker cannot execute it. The full-driver owner minimum is 54.

Local execution (Rust 1.97.0, GNU Linux): 32 isolated actual-core/companion/
patched-endpoint tests passed, and 41 integration Python tests passed.
Mutation: removing sticky-error capture makes the new behavioral test fail;
the source was restored and the 32 tests rerun successfully. Transcripts:
`integration/local-sticky-host-{check,mutation}.txt`.

This is not full-engine validation or completion of step 9. Play split,
play-phase accounting and generic prepared jobs remain. Both production finish
refusals are unchanged. No Minecraft was started. **34/100; CANNOT JOIN.**
