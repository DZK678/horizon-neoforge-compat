# Exact 21.1.248 payload routing audit (GOAL.md step 8)

This inventory is not a list of supported game semantics. All registrations in
the stock source's `NetworkInitialization` and `GenericPacketSplitter` are
optional, version `"1"`; once a required behavior is encountered, optional
registration never permits silently ignoring it.

Source: `provenance/stock-configuration-21.1.248.json`, independently rederived
with `python3 provenance/derive_stock_configuration.py --check`. It checks the
publisher-verified exact sources/userdev/universal/FML artifacts and source
hashes. `fixtures/routing.tsv` lists every registered phase/id/flow, including
both split phases. `integration/test_payload_routing.py` checks that the test
vectors match that source-derived inventory exactly.

## Bootstrap and common traffic

| Channel | Direction relative to server | Configuration route |
|---|---|---|
| `neoforge:register` | clientbound request / serverbound offers | Loader decodes empty query, emits actual handler-backed offers; duplicate/nonempty baseline query fails |
| `neoforge:network` | clientbound selected setup | Loader atomically checks exact phase/id/version/required set; emits actual listening announcement |
| `neoforge:modded_network_setup_failed` | clientbound failure | Terminal bounded NBT/Component diagnostic, never successful setup |
| `minecraft:register` | both | Bounded union of peer announcements; emitted listening set does not grant authority |
| `minecraft:unregister` | both | Bounded removal; never revives or selects a modded channel |
| `c:version` | both | One supported version check/reply in configuration |
| `c:register` | both | Version 1/play channel metadata after common version; reply lists optional play receivers, never selects a modded channel |

The common/Dinnerbone codecs can exist in play upstream; this compatibility
profile has no implemented play common-task owner yet and now explicitly
refuses these channels there. It does not feed them into generic game events.
Likewise, query/setup/failure arriving in play are wrong-phase and terminal.
Brand, keepalive, ping, cookies, vanilla registries, known packs and resource
pack packets stay engine-owned; a pack hash does not establish resource
semantics (GOAL step 24).

## Registered payloads

`CB` = clientbound; `SB` = serverbound; `both` = both directions.
The following table is exhaustively reconciled with the fixture.

| Phase | Channel | Flow | Actual route / unsupported behavior |
|---|---|---|---|
| configuration | `neoforge:config_file` | CLIENTBOUND | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:extensible_enum_ack` | SERVERBOUND | Only task-produced, send-validated reply; incoming wrong direction terminates |
| configuration | `neoforge:extensible_enum_data` | CLIENTBOUND | Opt-in inventory equality task under selected data/ack pair; otherwise terminal |
| configuration | `neoforge:feature_flags` | CLIENTBOUND | Opt-in inventory equality task under selected data/ack pair; otherwise terminal |
| configuration | `neoforge:feature_flags_ack` | SERVERBOUND | Only task-produced, send-validated reply; incoming wrong direction terminates |
| configuration | `neoforge:frozen_registry` | CLIENTBOUND | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:frozen_registry_sync_completed` | both | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:frozen_registry_sync_start` | CLIENTBOUND | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:known_registry_data_maps` | CLIENTBOUND | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:known_registry_data_maps_reply` | SERVERBOUND | No Loader semantic host; not offered by default; unsupported receive terminates without ack |
| configuration | `neoforge:split` | both | Ordered transport: selected grant + installed reassembler/splitter, otherwise terminal |
| play | `neoforge:advanced_add_entity` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:advanced_container_set_data` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:advanced_open_screen` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:auxiliary_light_data` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:custom_time_packet` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:registry_data_map_sync` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:split` | both | Explicit-profile play refuses before generic passthrough (no semantic handler) |
| play | `neoforge:sync_attachments` | CLIENTBOUND | Explicit-profile play refuses before generic passthrough (no semantic handler) |

The core's default profile offers no inventory tasks. Explicit enum/flag
profiles validate data AND outgoing acknowledgements under a selected channel
pair. Registry staging/codecs in the independent `registry_sync` module do not
mean Loader has an actual semantic host. No config/data-map/registry behavior
is acknowledged by default. The engine transport handles split only under its
selected handler-backed grant in configuration; play split stays refused until
the following owner/split-authority steps.

## Authority and terminal behavior

`tests/routing.rs` covers every stock registered channel after Dinnerbone and
common announcements: no selected handler means no delivery and no outgoing
authority, with a failed epoch, empty grants and no later ack/finish. Existing
selection/task/plug regressions cover actual handler direction, callbacks,
selected-pair replies, optional absence and wrong-phase refusal.

The patched actual play loop previously let unimplemented loader-owned
payloads reach ordinary application passthrough. It now uses the existing
profile ownership predicate to terminate before generic routing, after the
test-only handler-backed plug arm. Its diagnostic bounds/escapes the channel.
The new scripted TCP regression sends all eight stock play registrations plus
bootstrap, wrong-phase, common and unknown loader channels; each must fail with
no game passthrough, payload reply or subsequent keepalive response. Vanilla /
Horizon without an explicit profile retain ordinary behavior.

No server was started. Production Loader finish remains terminal; the protected
selector finish edit and the engine production latch are unchanged.
Full-engine validation passed on exact source 60749037af53009c8fe5b6b1e8f3f40408860800,
hosted run 47226488216. See `validation-routing-hosted.md` for inspected evidence
and its limits. The existing routing evidence rule is satisfied: **34/100;
CANNOT JOIN**. No refused payload semantics or owner completion is implied.
