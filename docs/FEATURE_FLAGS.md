# Feature-flag equality task — exact baseline only

Targets MC 1.21.1 / protocol 767 / NeoForge 21.1.248.
`provenance/feature-flags.json` pins exact source-file hashes in the verified
NeoForge source artifact. No upstream implementation is redistributed.

Source audit: FeatureFlagDataPayload uses a ResourceLocation set collection
codec: VarInt count, then that many identifiers. FeatureFlagAcknowledgePayload
uses a unit codec (zero bytes, not `00`). NetworkInitialization registers both
configuration channels as optional, version `1`, data clientbound and ack
serverbound. CheckFeatureFlags compares the COMPLETE modded flag sets for exact
equality before replying. It does not ask the client to adopt server flag names.

`feature_flags` supplies bounded codecs and a terminal one-shot equality task.
The host supplies an immutable, complete inventory of actually implemented modded
flags. An empty set is an explicit host assertion, never an implicit default.
This does not allocate flag IDs, implement flag-controlled content, substitute
for vanilla enabled-feature handling or validate a host's honesty. Equality is
only this task's condition, never permission to finish configuration/play.

Local stricter policy: 1024 flags, existing 256-byte identifier/32767-byte body
ceilings, duplicate normalized IDs fail instead of Java HashSet deduplication,
trailing bytes fail and repeated task data poisons the epoch. Constructor checks
aggregate encoding limits before an offer can be made. Mismatch/malformed data
produces no acknowledgment. Host must disconnect on failed acknowledgment send,
invalidate on reconfigure/disconnect and construct a fresh task next epoch.

## Loader integration checkpoint

`Loader::new_with_feature_flags` explicitly opts into real data/ack registration
(version 1, optional, configuration, clientbound/serverbound respectively).
Caller registrations cannot override the same configuration channel. The default
constructor and Horizon companion remain unchanged; neither invents an inventory.

The server must select both task directions or neither. Half-selected setups
fail atomically. Both absent remains an optional disabled task, never dispatchable.
Dinnerbone announcements never grant authority. Incoming task data must pass
negotiated direction/body validation, then the stateful inventory comparison;
outgoing ack must pass negotiated serverbound authorization and exact unit codec
validation before being returned. Only selected incoming data is announced as a
listener. Errors revoke all grants and task-local checked status. Repeated data
is terminal. Close discards the inventory; reconnect needs a new endpoint.
`feature_flags_checked()` never grants configuration completion and returns false
once the loader fails/closes. Actual transport must disconnect on send failure.

12 codec/task tests + 13 Loader integration tests passed debug and release;
complete suite now 153 main/driver tests in each profile. Strict Clippy, rustfmt,
warning-denied docs and 12 existing companion/endpoint contract tests pass.
Evidence: `docs/validation-feature-flags.txt`. Flags tests are synthetic and
source-audited, NOT genuine Java differential feature-flag tests or server captures.
No actual Horizon host inventory/semantics, full-engine compile or live join.
No individual mods or finish refusals changed. The client STILL CANNOT JOIN.

## Host-owned implemented-feature inventory (`GOAL.md` step 17, `host-flags`)

Implements the host-owned capability/profile boundary audited in
`docs/horizon-host-inventory-audit.md` (Horizon pin
`ae632edf48f6cae3ba52a5c81523ec712488c9cc`) inside `src/feature_flags.rs`:

- **Explicit `Unavailable` vs `Known` state (`HostFlagInventoryState`)**:
  `Unavailable(InventoryUnavailableReason)` returns `HostFlagOffer::Disabled`
  and never creates `neoforge:feature_flags` / `neoforge:feature_flags_ack`
  offers. There is no default empty inventory.
- **Implementation lifetime binding (`ImplementationLifetime`)**:
  Enforces the exact `1.21.1` / `767` / `21.1.248` baseline, a non-zero
  generation, and a bounded profile ID. Stale or mismatched lifetimes/snapshots
  refuse before any offer and fail closed mid-epoch; post-check lifetime rotation
  immediately revokes `HostFlagTask::is_checked()`.
- **Active host enforcement (`HostFeatureFlagHost`, `HostFlagProfile`)**:
  `HostFlagPolicy::RestrictedEmptyOnly` requires active host enforcement via
  `enforce_empty_restriction` and refuses any modded feature flag.
  `HostFlagPolicy::ImplementedSet` requires non-empty `ImplementedFlagEntry`
  items outside the vanilla `minecraft:` namespace with bounded audit tags and
  per-flag `enforce_modded_flag` verification before offers and on delivery.
- **Enabled-feature isolation (`EnabledFeatureSource`)**:
  Runtime enabled feature names from `UpdateEnabledFeatures` or local world state
  are observed via `HostFlagTask::observe_enabled_features` and never mutate the
  implemented modded-flag inventory. Vanilla `minecraft:*` flags are isolated
  from modded flags; any unimplemented modded enabled flag fails closed.
- **Real flag task wiring & terminal cleanup (`HostFlagTask<H>`)**:
  Owns its host and delegates wire decode and exact bidirectional set equality
  to `FeatureFlagTask`, validates the zero-byte ack, commits atomically via
  `apply_verified_flags` under a panic-safe `PoisonGuard`, and revokes
  epoch-local host state at most once on error, failed ack transport
  (`on_ack_send_failed`), or terminal `close()`.

### Scope and limits

- Flag files only (`src/feature_flags.rs`, `tests/host_flags.rs`,
  `docs/FEATURE_FLAGS.md`, and `SHA256SUMS`). Does **not** modify `Loader`,
  the ordered connection owner, the Horizon patch, or either production finish
  refusal; full task-graph wiring belongs to `GOAL.md` step 18 (`task-order`).
- Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `48959252916` (commit `9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78`;
  see `docs/validation-host-flags-hosted.md`). Tracker moves to **60/100;
  CANNOT JOIN.**
