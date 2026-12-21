# Resource and datapack semantic parity (`GOAL.md` step 24, `resource-semantics`)

Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.

## Overview (`src/resource_semantics.rs`)

Implements host-attested, fail-closed semantic verification, wire codecs, and
transactional epoch lifecycle for known packs, dynamic registry data, and
configuration/play resource packs on top of
[`src/content_transaction.rs`](../src/content_transaction.rs),
[`src/items.rs`](../src/items.rs), and [`src/recipes_tags.rs`](../src/recipes_tags.rs):

- **Core invariant — a matching hash or pack name is never enough**:
  - `HostResourceSemanticsInventory` has no `Default`. Implicitly empty
    inventories are refused; an empty-only host must call
    `HostResourceSemanticsInventory::known_empty` explicitly.
  - `ResourceSemanticsSession::unavailable` explicitly represents an unverified
    or hash-only host and fails closed on every known-pack claim and
    resource-pack push.
- **Exact MC 1.21.1 / protocol 767 wire codecs**:
  - `SelectKnownPacksPacket` (`minecraft:select_known_packs`, configuration,
    inbound & outbound) with `KnownPack` namespace/path/version validation and
    duplicate rejection.
  - `RegistryDataPacket` (`minecraft:registry_data`, configuration, inbound)
    with optional nameless-root `ItemNbt` payloads bounded by `NbtBudget`.
  - `ResourcePackPushPacket` (`minecraft:resource_pack_push`, configuration &
    play, inbound) with strict UUID, URL, SHA-1 hex, canonical boolean, and
    text-component prompt-envelope validation.
  - `ResourcePackPopPacket` (`minecraft:resource_pack_pop`, configuration &
    play, inbound) for selective (`Some(id)`) and clear-all (`None`) removal.
  - `ResourcePackResponsePacket` (`minecraft:resource_pack`, configuration &
    play, outbound) with exact MC 1.21.1 `Action` ordinals `0..=7`.
- **Cryptographic digests (pure Rust FIPS 180-4, `#![forbid(unsafe_code)]`)**:
  - `Sha256Digest` reuses `crate::recipes_tags::Sha256Hasher`.
  - `Sha1Digest` uses an internal FIPS 180-4 `Sha1Hasher` for
    `resource_pack_push.hash`.
  - Empty SHA-1 hashes are refused by default
    (`allow_unhashed_resource_packs = false`, emitting `Declined` with
    `UnhashedPackRefused`); non-empty hashes must be exact 40-character
    hexadecimal strings (otherwise emitting `FailedDownload` with
    `MalformedHash`).
- **URL hygiene and pack metadata**:
  - `validate_resource_pack_url` enforces `https://` (`http://` only with
    explicit `allow_http_resource_pack_urls = true`), valid DNS/IPv4/bracketed
    IPv6 hosts, valid ports `1..=65535`, no `@` credentials in authority, no
    backslashes, and per-segment percent-decoding checks rejecting `.`, `..`,
    mixed percent-encoded dot segments (such as `.%2e`, `%2e.`, `%2E%2e`),
    encoded slashes/backslashes (`%2f`, `%5c`), null bytes (`%00`), and
    malformed percent escapes.
  - `PackMetadata` enforces MC 1.21.1 `pack_format` `48` (datapacks) and `34`
    (resource packs), `supported_formats` containment, unique non-traversal
    overlay directories, and active vs. inactive overlay filtering. Both
    `CertifiedKnownPack::semantic_digest` and
    `ResourcePackArchive::semantic_digest` bind the complete `PackMetadata`
    (`kind`, `pack_format`, `supported_formats`, and every overlay's directory,
    format range, and `is_neoforge_overlay` flag).
- **Anti-forgery datapack & known-pack attestation (`CertifiedKnownPack`)**:
  - Every claimed known pack must carry a non-zero `archive_sha256`, non-empty
    `contained_domains`, full host attestation for all root domains AND all
    format-48-active `overlay_domains`, valid `local_registry_entries`
    compounds, and satisfied Step 19 `content_dependencies`.
  - `handle_select_known_packs` claims only the certified subset of
    server-offered packs (never invents packs).
  - `handle_registry_data` resolves omitted (`data: None`) entries strictly from
    claimed certified known packs in reverse claim order (later claimed packs
    override earlier ones, matching datapack stack order), preserves exact MC
    1.21.1 / NeoForge 21.1.248 wire order via `ResolvedDynamicRegistry::ordered_ids`
    and 0-based `ResolvedDynamicRegistryEntry::wire_id` (matching
    `RegistryDataLoader` / `MappedRegistry` numeric IDs), exposes
    `resolve_by_wire_id`, `iter_wire_order`, and
    `ResourceSemanticsEndpoint::resolve_datapack_entry_by_wire_id`, hashes
    entries in wire order inside `semantic_digest`, validates inline entries as
    NBT compounds, runs optional `DatapackEntrySemanticValidator` under
    `catch_unwind` with a post-validation snapshot-revocation check, and poisons
    the epoch on any missing, unclaimed, unsupported, out-of-order, panicking,
    or duplicate registry/entry.
- **Anti-forgery resource-pack verification (`ResourcePackArchive`)**:
  - Every `ResourceSemanticsSession` receives a unique process-monotonic
    `session_id` (`u64`, starting at `1`). Accepted `handle_resource_pack_push`
    decisions issue a `ResourcePackOfferToken` (`session_id`, `epoch`, `id`,
    `offer_seq`). `verify_and_apply_resource_pack`,
    `report_resource_pack_download_failed`, and `decline_optional_resource_pack`
    require that offer token so late async completions for offers previously
    canceled by `minecraft:resource_pack_pop` or originating from an earlier
    session (`0 < offer.session_id() < self.session_id()`, even across
    non-monotonic reconnect caller epochs such as `epoch 99 -> epoch 1`) return
    `StaleOffer` / `Ok(None)` without poisoning the session or clobbering a
    replacement offer or successor session's state. Zero `session_id`/epoch,
    future-session, mismatched-epoch, and unknown/replayed same-session tokens
    fail closed and poison.
  - `verify_and_apply_resource_pack` validates archive emptiness,
    `max_resource_pack_archive_bytes`, and the aggregate active archive byte
    budget `max_active_resource_pack_total_bytes` (default
    `MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES = 64 MiB`, freed on
    `minecraft:resource_pack_pop` and revoke) **before** computing
    SHA-1/SHA-256, then checks digests, format `34`, `PackOverlays` capability
    whenever format-34 overlays exist, every root and active-overlay asset
    domain (including `NeoForgeCustomModelLoader` IDs and
    `BUILTIN_NEOFORGE_MODEL_LOADERS`), every `content_references` entry against
    the live unrevoked Step 19 `PublishedContentSnapshot`, and optional
    `ResourcePackSemanticValidator` under `catch_unwind` (any validator panic
    poisons the epoch and revokes the consumer so required packs are never
    skipped).
  - Matching SHA-1 + SHA-256 + `pack_format == 34` still emits `Downloaded` +
    `FailedReload` (never `SuccessfullyLoaded`) on any semantic or apply
    failure. Hash mismatches emit `FailedDownload`.
  - Required pack failures (or optional semantic rejections when
    `fail_epoch_on_optional_pack_semantic_rejection = true`, snapshot
    revocation during validation/commit including before returning an optional
    validator error, or a panicking consumer rollback) poison and revoke the
    entire epoch; optional rejections otherwise preserve previously active
    packs.
- **Monotonic phase, pop budgeting, and transactional consumer**:
  - `ResourceSemanticsSession` enforces monotonic `Configuration -> Play` phase
    progression (rejecting and poisoning any configuration operation or packet
    after `Phase::Play` is observed), requires any `bind_content_snapshot` call
    to happen before datapack or resource-pack processing begins (optional when
    `required_content_registries` is empty and no pack depends on Step 19
    content; required before processing whenever `required_content_registries`
    is non-empty, matching NeoForge 21.1.248 `neoforge:sync_registries`
    ordering), rejects double `bind_content_snapshot` per epoch, and counts both
    `push` and `pop` packets against `max_resource_pack_events_per_epoch`.
  - `ResourceSemanticsConsumer::stage_resource_pack(epoch, pack, archive)` hands
    the exact verified `ResourcePackArchive` to the consumer so live hosts can
    load and activate that exact payload before returning `Ok(())` and sending
    `SuccessfullyLoaded` (no refetch/TOCTOU gap). `ResourceSemanticsEndpoint`
    has no `Default`: bare `ResourceSemanticsEndpoint::new()` is datapack-only
    and refuses resource-pack staging/activation with `Error::UnsupportedTask`
    so `SuccessfullyLoaded` can never be acknowledged without a real asset
    mounter. Hosts attach a `ResourcePackAssetMounter` via
    `ResourceSemanticsEndpoint::with_asset_mounter(...)` and may tighten the
    aggregate staged+active archive byte cap via
    `set_max_total_archive_bytes(...)` / `with_max_total_archive_bytes(...)`
    (default `64 MiB`; lowering below currently retained staged+active bytes is
    refused, `with_max_total_archive_bytes` returns
    `Result<Self, (Error, Box<Self>)>` so rejected updates preserve the endpoint
    and live mounts untouched, and activation rechecks the cap). On stage it
    verifies archive SHA-1/SHA-256/`semantic_digest` (including full
    `PackMetadata`) and enforces the aggregate byte budget; on activate it hands
    a `Send + Sync` `MountedPackLease` to `mount_verified_pack` before exposing
    the pack as active (`lease.is_live()` stays `false` throughout
    `mount_verified_pack` and transitions to `true` only once activation
    commits) so independent asset backends gate reads on `lease.is_live()` /
    `lease.is_live_for(...)` (immediately invalidating on Step 19 snapshot
    revocation as well as Step 24 unmount, rollback, or `Drop`); on
    rollback/pop/revoke it revokes the lease, calls
    `unmount_pack(...) -> Result<()>`, checks
    `verify_pack_unmounted(epoch, pack_id)` for selective unmounts and
    `verify_epoch_unmounted(epoch)` for every epoch-wide
    `pop_resource_pack(epoch, None)` / `retry_unmount_epoch(epoch)` (even when
    other epochs remain pending or active), and calls
    `verify_clean_state()` when no staged or active packs remain (and no other
    epochs have pending unmounts). Any failure is
    recorded on the endpoint (`pending_unmount_epochs` / `last_unmount_error`)
    and blocks further staging, activation (both datapack and resource pack),
    and clean handoff (even if the
    mounter's own `verify_clean_state()` passes) until explicit recovery
    succeeds (`retry_unmount_epoch(...)` for unconfirmed epochs, or
    `confirm_clean_state_recovery()` for targetless sticky clean-state failures).
    `pending_unmount_epochs()` exposes
    epochs with unconfirmed teardowns; when multiple epochs failed teardown or
    other state remains active, `retry_unmount_epoch(epoch)` removes each
    cleaned epoch only after `verify_epoch_unmounted(epoch)` passes (without
    reinserting it) and clears `last_unmount_error` only once all pending epochs
    and local staged/active state are empty and `mounter.verify_clean_state()`
    passes. `ResourceSemanticsConsumer::pop_resource_pack`
    and `rollback_resource_pack` return `Result<()>`, so any unmount or
    clean-state failure during live pop or rollback immediately poisons the
    session, blocks further pack admission, and preserves the endpoint inside
    `ConsumerHandoffError`. Custom `ResourceSemanticsConsumer` implementations
    needing confirmed teardown must record non-panicking `revoke_epoch`
    failures internally and surface them from `verify_clean_state()`.
    `ResourceSemanticsEndpoint::drop` revokes leases and
    attempts best-effort unmounts (including epochs with recorded failed
    unmounts), but does **not** call `verify_clean_state()` and discards unmount
    errors; hosts requiring confirmed cleanup must use explicit handoff
    (`into_consumer()` / `retry_unmount_epoch(...)`). It retains each verified
    archive alongside its descriptor and exposes `active_resource_pack_archive`.
  - `ResourceSemanticsSession::poll_snapshot_liveness()` eagerly poisons and
    unmounts/revokes the consumer when a bound Step 19 snapshot or content
    lifetime is revoked, and `ResourceSemanticsEndpoint::prune_revoked_mounts()`
    returns `Result<usize>` after attempting unmount and `verify_pack_unmounted`
    for every revoked pack, propagating any recorded or new unmount failure, and
    checking `verify_clean_state()` whenever both pack maps are empty (even
    when no new revoked records were found), retaining any global
    `verify_clean_state()` failure in `last_unmount_error` (and any pruned
    epochs in `pending_unmount_epochs`). When no pending epochs or local state
    remain, `confirm_clean_state_recovery()` re-verifies clean state without
    calling `unmount_pack` and clears the sticky error once recovered (refusing
    if any pending epoch or local state remains).
  - `ResourceSemanticsConsumer` and `ResourceSemanticsEndpoint` perform
    two-phase `stage` -> `activate` commits under `Drop` rollback guards that
    validate registry wire-order integrity, reject already-revoked snapshots,
    recheck Step 19 snapshot revocation after `activate_*` before disarming
    rollback, catch panics on rollback, mark the session `Failed`, and revoke
    the full epoch if `stage`, `activate`, or `pop_resource_pack` unwinds.
  - Live reads on `ResourceSemanticsEndpoint` automatically fail closed once a
    bound Step 19 `PublishedContentSnapshot::is_revoked()` becomes `true`.
  - `ResourceSemanticsSession::new`, `ResourceSemanticsSession::unavailable`,
    and `into_consumer()` all return `Result<..., ConsumerHandoffError<C>>`
    (with no lossy `From<ConsumerHandoffError<C>> for Error` conversion) so
    sole-owner hosts retain their consumer handle on admission failure,
    teardown failure, or dirty clean-state verification and can call
    `ResourceSemanticsEndpoint::retry_unmount_epoch(...)`,
    `confirm_clean_state_recovery()`, borrow via `asset_mounter()` /
    `asset_mounter_mut()`, extract the mounter together with its full cleanup
    scope (`epochs_needing_cleanup`, `last_unmount_error`) via
    `into_asset_mounter_with_recovery()` (`ExtractedAssetMounter`) for transfer
    to another recovery owner, or use `into_asset_mounter()` for quarantine.
- **Content surface audit alignment (`src/recipes_tags.rs`)**:
  - Replaces `ContentSurfaceDisposition::DeferredToStep24` with
    `ImplementedInStep24` and promotes all 9 Step 24 wire packets
    (`minecraft:select_known_packs` in/out, `minecraft:registry_data` in,
    `minecraft:resource_pack_push` config/play in, `minecraft:resource_pack_pop`
    config/play in, `minecraft:resource_pack` config/play out).

## Scope and limits

- Exact target baseline: Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248
  only.
- Modified/added files: `src/resource_semantics.rs`, `src/lib.rs`,
  `src/recipes_tags.rs`, `tests/resource_semantics.rs`, `tests/recipes_tags.rs`,
  `docs/RESOURCE_SEMANTICS.md`, `docs/RECIPES_TAGS.md`, and `SHA256SUMS`.
- Does **not** modify `Cargo.toml`/`Cargo.lock`, `GOAL.md`,
  `COMPATIBILITY_PROGRESS.md`, `progress/compatibility.json`, `NEXT_AGENT.md`,
  `src/loader.rs`, `src/negotiation.rs`, `src/task_order.rs`,
  `src/content_transaction.rs`, `src/items.rs`, or
  `integration/horizon-early-configuration.patch`.
- Both production finish refusals (`Loader::finish_configuration`,
  `Negotiation::finish_configuration`,
  `ConfigurationTaskRunner::finish_configuration`, and the Horizon engine
  latch) and all default opt-outs remain intact. Offline deterministic tests
  only; no Minecraft server was started. **CANNOT JOIN.** Closed on verified
  hosted run `50767358683` (commit `50c6e7e91acd04410094e90898b140c5201a8e75`;
  see `docs/validation-resource-semantics-hosted.md`). Tracker moves to
  **84/100; CANNOT JOIN.**
