# Host content inventory and atomic both-way publication (`GOAL.md` step 19, `content-transaction`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/content_transaction.rs`)

Defines the host-owned supported content inventory and transactional both-way
semantic validation/publication coordinator that plugs directly into
`RegistrySync<H>` (`src/registry_sync.rs`) and `ConfigurationTaskRunner`
(`src/task_order.rs`):

- **Explicit `Unavailable` vs `Known` inventory (`ContentInventoryState`)**:
  `ContentTransactionHost` has no `Default` implementation. An unavailable host
  (`ContentTransactionHost::unavailable`) fails closed on every registry sync
  request, including an empty start. `SupportedContentInventory::new` refuses
  empty lists; an empty-only host assertion requires an explicit
  `SupportedContentInventory::known_empty`.
- **Exact baseline & profile lifetime binding (`ContentLifetime`)**:
  Enforces exact `1.21.1` / `767` / `21.1.248` baseline, a non-zero generation,
  and a bounded printable ASCII profile identifier. Rotating the live lifetime
  (`ContentTransactionHost::rotate_lifetime`) refuses pre-commit batches and
  immediately revokes all published packet paths post-commit.
- **Both ways or refused (`ContentDomain`, `PacketDirection`, `PacketPath`, `ContentEntrySpec`)**:
  Every declared registry must bind at least one `Inbound` and at least one
  `Outbound` packet path, with exact 1-to-1 live `ContentPacketPathConsumer`
  coverage (no missing or orphan consumers). Every `ContentEntrySpec` must
  attest `inbound_supported && outbound_supported`, a non-zero
  `semantic_fingerprint`, and a bounded `audit_tag`. A read-only inbound decoder
  (such as an inbound chunk decoder without outbound block translation) is
  refused at inventory construction and before publication.
- **Cross-registry dependency closure & strict alias policy (`ContentDependency`, `AliasPolicy`)**:
  Cross-registry dependencies are validated both within the host inventory and
  against the actual server-synced snapshots during `validate_content`. Aliases
  default to `AliasPolicy::RejectAll` and otherwise require exact `(from -> to)`
  membership in `AliasPolicy::ExplicitMap`.
- **Two-phase atomic publication with panic-safe rollback (`ContentPacketPathConsumer`, `PacketPathEndpoint`, `CommitRollbackGuard`)**:
  - `validate_content` builds immutable `PublishedRegistryTable`s backed by
    `RegistryMap` without touching any consumer.
  - `commit_atomically` stages all bound inbound and outbound consumers first,
    then activates them atomically under a `Drop`-backed `CommitRollbackGuard`.
  - Any `stage` or `activate` error or unwinding panic rolls back every touched
    consumer in reverse order, restores prior state, poisons the host, and
    prevents `CompletionAcknowledgment` from being emitted.
  - `PublishedRegistryTable` and `PacketPathEndpoint` fail closed on unknown
    server/local IDs (no vanilla fallback), wrong direction, stale epoch, or
    mismatched lifetime.
- **Automatic epoch teardown (`RegistrySyncHost::clear_epoch`)**:
  `RegistrySync::poison` / `close` invokes `RegistrySyncHost::clear_epoch` at
  most once, so any later-stage configuration failure, timeout, send failure,
  or reconnect in `ConfigurationTaskRunner` automatically revokes all published
  packet paths.

## Scope and limits

- Core content transaction module (`src/content_transaction.rs`), integration
  tests (`tests/content_transaction.rs`), additive defaulted `clear_epoch` hook
  on `RegistrySyncHost` (`src/registry_sync.rs`), and `pub mod content_transaction;`
  in `src/lib.rs`.
- Does **not** implement item/component, block/chunk/palette, entity/serializer,
  recipe/tag/menu, or resource/datapack codecs (those are `GOAL.md` steps
  20–24).
- Both production finish refusals (`Loader::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain completely unchanged. Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `49037604786` (commit
  `ee72094c8da1762b91f079d8128766d7a240c11d`; see
  `docs/validation-content-transaction-hosted.md`). Tracker moves to
  **66/100; CANNOT JOIN.**
