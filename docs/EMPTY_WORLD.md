# Stock empty world (GOAL.md step 6): what is proven, and the command-tree fix

Scope: exact NeoForge 21.1.248 / Minecraft 1.21.1, **no mods** on the server,
an empty flat world with no structures, animals, monsters or NPCs, view distance 2,
bound to 127.0.0.1, offline. Horizon joins on the **test profile** (unit-test
build only). Both production finish refusals are unchanged: production still
cannot join.

## The observer

`live_stock_empty_world_stays_through_spawn` (ignored, operator-run, in
`test_only_play::tests` of `ordered_owner_tests.rs`) calls the actual `run` with
the test profile against `HORIZON_LOOPBACK_ADDR` (loopback only). It drains the
published events on a separate thread. After `HORIZON_WORLD_STAY_SECS` (default 40,
which is more than two server keepalive intervals) the client shuts its own writer down. It
prints one `HORIZON_WORLD` line per tally and passes only if:

- `Joined` was published;
- the session was still up at the deadline (the client closed it, not the server);
- at least one `LevelChunkWithLight` was decoded.

It also records `AddEntity`, `UpdateAttributes` (attribute ids as delivered after
the 1.21.1 adapter), `ContainerSetContent`, unknown packet ids and every
non-fatal `DecodeError`.

Run it with `HORIZON_LOOPBACK_PROFILE=stock` for `prepare_server.sh`,
`run_server.sh` and `run_client.sh` (see `tests/loopback/OPERATOR.md`).

## Result of the one bounded run (2026-12-02)

See `docs/validation-empty-world-local.txt` for the exact lines.

- PASS for the test: `Tester joined the game`. The session lasted 40.03 s and the client closed it
  (the server logged `lost connection: Disconnected`), so there was no timeout and no kick.
- 9 `LevelChunkWithLight` were decoded (first at 0,0), along with `ChunkBatchStart/Finished` and
  `SetChunkCacheCenter`, which matches view distance 2.
- 41 `SetTime` packets: NeoForge fell back to vanilla time packets because the
  test profile offers no NeoForge play channels.
- Entities and items: no `AddEntity` (none expected in this world; the
  player itself is never sent as AddEntity). One `SetEntityData`. One
  `UpdateAttributes` for player 1 with pinned ids `[13, 26, 8, 28]`. One
  `ContainerSetContent` with 46 slots, 0 filled (an empty survival inventory).
- No unknown packet ids.
- **One non-fatal DecodeError: `commands: Server sent an impossible command tree`.**

## First missing prerequisite: NeoForge command argument types

NeoForge 21.1.248 registers five argument types after vanilla's 54 (ids 0–53):
`uuid` is vanilla 53; then `neoforge:test_argument` (54), `neoforge:test_class` (55),
`neoforge:enum` (56; property: an enum class name string) and `neoforge:modid` (57).
`/config showfile <mod:modid> <type:enum ...>` has permission level 0, so every
player's `Commands` tree contains them. On a NeoForge-type connection
`VanillaConnectionNetworkFilter` (with its `CommandTreeCleaner`) is not installed,
because the server assumes the client knows these types.

In Horizon, the 1.21.1 adapter's `COMMANDS` redecode maps argument ids through the
inherited 1.21.4 table, which gives -1 for 54–57. By source reading, it then reads `neoforge:enum`'s
string property as if there were none and loses its place. `session.clientbound` logs a
warning and passes the untranslated 1.21.1 bytes on. The pinned decoder then
rejects them, and the play loop publishes the `DecodeError` and keeps going. The
result is that the player has **no command tree and no command suggestions** on stock
NeoForge. The connection itself survives.

This is a content failure, not a connection failure. The fix is a design choice:

1. strip the NeoForge argument nodes (and their subtrees) on the test-profile
   route, the way NeoForge's own `CommandTreeCleaner` does for vanilla clients; or
2. teach the 1.21.1 adapter the four NeoForge argument types (read
   `neoforge:enum`'s class name, and map `modid` and `enum` onto string-like Horizon
   parsers). This only fires for NeoForge servers, because vanilla 1.21.1 never sends ids above 53.

## What this does not prove

- It does not prove production join. The production finish refusals are still in place.
- It does not check what the content means. The attribute ids are as delivered and were not checked
  against names. NeoForge's own attributes (`swim_speed`, `nametag_distance`,
  `creative_flight`, raw 31–33) were **not sent in this run**, so the source
  finding that they would collide with pinned ids through `up(v).unwrap_or(v)` remains
  unexercised live.
- It shows no entity or item content beyond an empty world: no mobs, dropped items or
  blocks placed. It also covers no rendering and no client-side world-state assertions beyond decoding.

## The command-tree fix (test profile only) and its re-run

`crates/horizon-protocol/src/adapter/session/neoforge_commands.rs` (in the patch)
prunes NeoForge's argument nodes from the raw protocol 767 `Commands` payload
before the 1.21.1 adapter renumbers it. This is done in wire form, the way
`CommandTreeCleaner.cleanArgumentTypes` does it for vanilla clients:

- From the root it follows children but drops any argument node of raw type
  54–57. Whatever is reachable only through such a node goes with it.
- It follows every redirect as it is.
- Kept nodes keep their exact bytes. Only child lists, redirects and the root
  index are renumbered.

It runs only when `Session::configuration_is_ordered()` (set only by the explicit
early profile's `order_configuration`), on protocol 767, in play, for
`Commands`. Every other route is byte-for-byte unchanged.

A tree with no NeoForge type is left byte-identical. The tree is refused and goes on as
before (the old `DecodeError`), with nothing new emitted, if it has:

- an unknown argument type;
- an index outside the tree;
- a kept redirect into a NeoForge argument;
- a root that is a NeoForge argument;
- a truncated `neoforge:enum` property;
- trailing bytes.

Tests: `neoforge_command_tree_tests` (8, in check_full, minimum 8).

The re-run (see `docs/validation-empty-world-local.txt`) used the same exact
server with no mods and a fresh world:

- **No `DecodeError`.**
- `Commands` decoded with 39 nodes. The root has 12 children: the vanilla
  level-0 commands plus `neoforge` and `config`. `/config showfile` has no children, as
  for a vanilla client of the same server.
- `/list` was sent once as an ordinary `ChatCommand`, and the server answered with a
  `SystemChat` `commands.list.players` naming Tester.
- Join, 9 chunks, the 46-slot empty inventory and no unknown ids are as in the first run.

Still not shown:

- operator-level command trees (other NeoForge argument nodes could appear
  there; the prune handles any 54–57 node, but only the level-0 tree was observed);
- any command suggestion round trip (`ask_server`);
- NeoForge's own attributes;
- entities and items beyond an empty world;
- production join.

## Content checked by meaning (one bounded run)

After the join the operator's server console ran these commands. They use vanilla content only, with no helper mod:
`setblock 3 -60 3 minecraft:gold_block`, `summon minecraft:pig 5.5 -60 5.5 {NoAI:1b}`,
`give Tester minecraft:crafting_table 3`, `attribute Tester minecraft:player.sneaking_speed base set 0.45`,
plus NeoForge's `swim_speed 1.25`, `nametag_distance 33` and `creative_flight 1`.
With `HORIZON_WORLD_EXPECT=content` the observer compares what Horizon delivered
against known ids:

| What | Raw 1.21.1 (server's `--reports`) | Delivered (pinned) | Checked against |
|---|---|---|---|
| Chunk (0,0), section 0, all 256 columns | bedrock 79, dirt 10, dirt 10, grass_block[snowy=false] 9, air | 88, 10, 10, 9, 0×12 | adapter 1.21.1 table (no independent pinned block table here) |
| Block update at 3 -60 3 | gold_block 2091 | 3830 | adapter table |
| Inventory slot 36 | crafting_table 300, count 3 | item 405, count 3 | **Horizon's pinned `item::CRAFTING_TABLE` = 405** |
| AddEntity | pig 77 at 5.5 -60 5.5 | type 101 at [5.5, -60.0, 5.5] | **pinned `entity_type::PIG` = 101** |
| Player attribute | sneaking_speed 25 = 0.45 | 31 = 0.45 | adapter table |

`give` also briefly spawned a vanilla item entity (pinned 72, which is raw 58 `minecraft:item`) and removed it.

**Attribute collision, observed and fixed (test profile only).** Before the fix,
NeoForge's raw 31–33 arrived as pinned 31, 32 and 33. Those are the pinned ids of
`sneaking_speed`, `zombie.spawn_reinforcements` and `step_height`, so swim_speed 1.25 was
indistinguishable from sneaking speed.
`crates/horizon-protocol/src/adapter/session/neoforge_attributes.rs` now drops
attributes the 1.21.1 table does not map from `update_attributes`. It does this on the
explicit profile only, like NeoForge's own `VanillaConnectionNetworkFilter` does for vanilla
clients. Other routes are unchanged, and that includes the collision itself (a test pins this).
On the re-run the three NeoForge updates arrived empty and the vanilla
attribute stayed correct. Four tests are in `neoforge_attribute_tests` (check_full row).

What this does not show:

- block states and attributes checked by a source independent of the adapter (only items and entities were);
- block entities, item components, entity metadata meaning, or movement;
- other dimensions;
- production join.
