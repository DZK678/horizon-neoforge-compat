# Extensible-enum equality task — exact baseline only (`GOAL.md` step 16)

Targets MC 1.21.1 / protocol 767 / NeoForge 21.1.248.
`provenance/extensible-enums.json` pins the source files this codec was read
from. No upstream implementation is redistributed. This is a source audit plus
synthetic Rust tests. It is **not** an execution of Minecraft's `StreamCodec`
against the official runtime, and it is **not** the query/setup Java
differential in `tests/reference`.

## Audited layout

`ExtensibleEnumDataPayload` is a collection of `CheckExtensibleEnums.EnumEntry`,
not a map codec. Each entry is:

1. class name, `ByteBufCodecs.STRING_UTF8` (`Class.getName()`, not a `ResourceLocation`)
2. `NetworkedEnum.NetworkCheck.name()`, also `STRING_UTF8`
   (`CLIENTBOUND`, `SERVERBOUND`, `BIDIRECTIONAL`)
3. `ByteBufCodecs.optional(ExtensionData.STREAM_CODEC)`

`ExtensionData` is `VAR_INT` vanilla count, `VAR_INT` total count, then a
collection of the added constant names (`totalCount - vanillaCount` names,
declaration order, vanilla prefix omitted). `ExtensibleEnumAcknowledgePayload`
is `StreamCodec.unit` (zero bytes, not `00`).

`NetworkInitialization` registers both on the version-`1` optional registrar:
data `configurationToClient`, ack `configurationToServer`.
`CheckExtensibleEnums.start` sends the data payload to every non-memory
`NEOFORGE` connection, whether or not a mod negotiated the channel. This
client's explicit profile answers the modded query, so its connections are
that type. Handling the payload still requires the server to accept the
channel. Which of "payload arrives" or "unnegotiated send is refused" happens
on a real server was not re-checked here; see `docs/configuration-task-audit.md`.

## Equality

`compare_inventories` and `agrees` follow `handleClientboundPayload`:

- A class missing on one side is a mismatch only when the other side is extended
  (`MismatchReason::MissingLocalClass` / `MismatchReason::MissingRemoteClass`).
- If neither side is extended, the class matches and the network check is not compared.
- If only one side is extended, it is a mismatch
  (`MismatchReason::LocalNotExtended` / `MismatchReason::RemoteNotExtended`).
- Otherwise the network check, both counts, and the added names (order-sensitive)
  must be equal (`MismatchReason::NetworkCheck`, `VanillaCount`, `TotalCount`,
  `AddedConstants`).
- A mismatch or a malformed body produces no acknowledgment and fails the epoch.

An empty map is an **explicit** host assertion that it has no networked
extensible enums. It is not a default, and it still disagrees with any extended
remote class. The default `Loader::new` does not install the task, does not
advertise the channels, and still refuses `neoforge:extensible_enum_data`.
`Loader::new_with_extensible_enums` is the only legacy `Loader` opt-in. It does
not opt into feature flags, does not load classes, and does not add enum
constants. `extensible_enums_checked()` is task-local and is cleared by failure,
close, and `finish_configuration`. Finish stays refused.

The Horizon companion is unchanged aside from a contract test that a peer
cannot select these channels when the host never attested an inventory.

## Host semantics and epoch-scoped task (`GOAL.md` step 16)

`src/extensible_enums.rs` provides the standalone host-backed task layer without
modifying `Loader`, the ordered owner, or the Horizon patch (full task-graph
wiring belongs to `GOAL.md` step 18, `task-order`):

- **`RegisteredEnum` and `HostEnumRegistry`**: bind each host-implemented
  `@NetworkedEnum` class to its exact `NetworkCheck`, vanilla constant names
  (`0..vanilla_count`), and mod-added constant names
  (`vanilla_count..total_count`). Rejects empty vanilla lists, invalid Java
  class/constant identifiers, duplicates within or across vanilla and extended
  constants, and counts/wire sizes exceeding `MAX_ENUMS`, `MAX_ADDED`,
  `MAX_ENUM_CONSTANTS`, or `MAX_BODY`. Provides ordinal/constant lookup
  (`resolve_ordinal`, `resolve_name`, `is_extended_ordinal`) and derives the
  exact wire inventory (`wire_inventory`, `encode_wire_payload`). Starts empty
  and never fabricates stock or modded entries.
- **`ExtensibleEnumHost` trait** (no blanket or default implementation):
  - `local_inventory(epoch)` returns the host's verified inventory for `epoch`
    and must return `Err` when unavailable (never fabricating an empty map).
  - `commit_checked_epoch(epoch, remote)` atomically commits the verified
    agreement on the host; returning `Err` aborts without emitting an ack.
  - `clear_epoch(epoch)` revokes epoch-local state on teardown.
- **`HostExtensibleEnumTask<H: ExtensibleEnumHost>`**:
  - Owns `H` so callers cannot swap hosts between inventory pinning and commit.
  - Validates and pins `host.local_inventory(epoch)` at construction, and
    re-checks it on `receive()` to fail closed on mid-epoch drift or
    unavailability.
  - Fails closed on `ConnectionLocality::LocalMemory` (matching upstream's
    `!isMemoryConnection()` boundary) without committing or acknowledging.
  - Poisons before decoding or host callbacks so an unwinding panic cannot
    leave the task retryable; duplicate delivery revokes `Checked` and poisons.
  - Emits `ExtensibleEnumOutcome` (`#[must_use]`, `ack_channel() == ACK_CHANNEL`,
    `ack_body() == &[]`) only after equality succeeds and `commit_checked_epoch`
    returns `Ok(())`.
  - `close()` is idempotent (calling `clear_epoch` at most once) and leaves
    `HostTaskState::Closed` terminal.
- **Public channel registrations**: `extensible_enums::registrations()` exposes
  the exact configuration-phase optional version-`"1"` channel pair
  (`neoforge:extensible_enum_data` clientbound + `neoforge:extensible_enum_ack`
  serverbound zero-byte).

## Local policy, stricter than the audited Java

- At most 256 classes, 256 added names, and counts up to 4096. Bodies stay within the crate's 32767-byte cap.
- Class and constant names are non-empty ASCII Java identifier segments (class names may contain `.`). Longer-than-1024 and general UTF-8 strings fail.
- The optional flag must be the byte `0` or `1`.
- Duplicate class names and duplicate added names fail. Java's `toMap` also fails closed on a duplicate class; duplicate constant names are a local refusal.
- The added-name list length must equal `totalCount - vanillaCount`. A short list throws in Java; a longer list is only partly compared. Both fail here.
- Trailing bytes fail. Encoding sorts by class name. Decoding accepts any order, which is what the server's map collector does.

## Scope and limits

- Standalone enum task files only (`src/extensible_enums.rs`,
  `tests/extensible_enums_host.rs`, `docs/EXTENSIBLE_ENUMS.md`, `SHA256SUMS`).
  Does **not** modify `Loader`, the ordered owner, the Horizon patch, or either
  production finish refusal.
- Offline synthetic tests only; no Minecraft server was started. Closed on
  verified hosted run `48959252916` (commit `9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78`;
  see `docs/validation-extensible-enums-hosted.md`). Tracker moves to **57/100;
  CANNOT JOIN.** Both finish refusals and the default split/flag/enum opt-outs
  remain.

## Test-profile stock inventory (GOAL.md step 1)

`provenance/derive_enum_inventory.py` derives the networked-enum inventory of a
stock 21.1.248 client from pinned public artifacts, in memory:

- `neoforge-21.1.248-userdev.jar`, SHA-256
  `9278d08154a82927391ed5257481f56d6d0fcb147822c6a79ec9b5129799e79a` (equals the
  publisher's `.sha256`). Its `patches/` are the Minecraft source patches that add
  `@NetworkedEnum` and `IExtensibleEnum`; the NeoForge sources jar alone does not
  contain these classes.
- `neoforge-21.1.248-sources.jar` (hash already pinned above), only to prove that
  NeoForge's own sources annotate no further enum (the only reference is
  `CheckExtensibleEnums.java`).

`collectNetworkedEnumClasses` keeps annotated classes that are enums and
implement `IExtensibleEnum`; the script asserts both for every hit and records
each annotated patch's SHA-256. Result, `Class.getName()` form, all unextended:

| Class | NetworkCheck |
| --- | --- |
| `net.minecraft.world.damagesource.DamageEffects` | CLIENTBOUND |
| `net.minecraft.world.damagesource.DamageScaling` | CLIENTBOUND |
| `net.minecraft.world.damagesource.DeathMessageType` | CLIENTBOUND |
| `net.minecraft.world.entity.vehicle.Boat$Type` | CLIENTBOUND |
| `net.minecraft.world.inventory.RecipeBookType` | CLIENTBOUND |
| `net.minecraft.world.item.ItemDisplayContext` | CLIENTBOUND |
| `net.minecraft.world.item.Rarity` | BIDIRECTIONAL |
| `net.minecraft.world.item.component.FireworkExplosion$Shape` | BIDIRECTIONAL |
| `net.minecraft.world.level.biome.BiomeSpecialEffects$GrassColorModifier` | CLIENTBOUND |

The record is `provenance/extensible-enum-inventory-21.1.248.json`, with the
encoded `ExtensibleEnumDataPayload` body and its SHA-256
`cdc55759ccf8c6a76b3d53e386d522a1ce60192245e8f47cc98f6b7405507515`.
`python3 provenance/derive_enum_inventory.py --check` re-derives it from the
network and fails on any difference; `tests/extensible_enums_inventory.rs`
checks offline that the Rust constant encodes to exactly the recorded bytes.

Selection: `extensible_enums::test_profile` and
`Loader::new_test_profile_stock_enums` exist only with the `test-profile` Cargo
feature, off by default. The crate's own tests enable it through a self
dev-dependency; a crate that depends on this one (the Horizon companion) does
not resolve that dev-dependency, so its build cannot name the test profile
(checked with a scratch consumer crate: `E0599`, and its lock entry stays
dependency-free). Production `Loader::new` still refuses
`neoforge:extensible_enum_data`, and finish stays refused on both.

Limits, stated plainly:

- A stock client is assumed to load only the `minecraft` and `neoforge` mod
  files and to extend nothing. A Horizon client with mods that extend enums is
  a different inventory; this is not a host scan.
- Against Java's equality rule, unextended entries never cause a mismatch, so
  against an unextended server the result is the same as the explicit empty
  map. The inventory changes outcomes only once some side is extended (both
  versions refuse a server-extended stock enum; the reason differs). Its value
  is that the test profile now answers from a sourced list, not an invented one.
- Vanilla constant counts are not recorded: unextended entries carry no
  `ExtensionData`, and the patches do not list whole enums.
- Not executed against Java or a real 21.1.248 server. This test-profile
  inventory alone did not close the `enums` row; `enums` was closed by the
  host-backed semantics above on verified hosted run `48959252916`.
