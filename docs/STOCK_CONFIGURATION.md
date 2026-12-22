# Stock configuration on the test profile — GOAL.md step 2 (local checks; no points)

Baseline: MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only. Test profile only
(`test-profile` Cargo feature, off by default). Both production finish refusals
stay. **32/100; CANNOT JOIN.** This is a source-derived, scripted result, not a
server capture: no server was run.

## Sources

`provenance/derive_stock_configuration.py` (`--check` compares) reads four
checksum-verified public artifacts and writes
`provenance/stock-configuration-21.1.248.json`, with a SHA-256 for every file
it reads:

| Artifact | SHA-256 |
|---|---|
| neoforge-21.1.248-sources.jar | b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f |
| neoforge-21.1.248-userdev.jar | 9278d08154a82927391ed5257481f56d6d0fcb147822c6a79ec9b5129799e79a |
| neoforge-21.1.248-universal.jar | 90a56f70425711b4e1a4b94ff0c2904ae9f6d74ca6478b3b2152ac794a07b8e5 |
| fancymodloader loader-4.0.43.jar (pinned by userdev config.json) | ba406038d0ce8242391bb23b9974648748d217b67332c0db620fcabf50edbc37 |

Each NeoForge artifact also matches its publisher `.sha256`. Overlapping file
hashes equal those in docs/configuration-task-audit.md.

## Server order, now resolved from the userdev patch

docs/configuration-task-audit.md left the vanilla/NeoForge interleaving
*unverified*. The userdev `ServerConfigurationPacketListenerImpl` patch fixes it:

1. `startConfiguration`: `minecraft:unregister`, `minecraft:register`, an empty
   `neoforge:register` query, then `ping(0)`.
2. The client's query reply makes the connection NEOFORGE-type and the server
   answers with `neoforge:network` and `minecraft:register`.
3. The pong to `ping(0)` runs `runConfiguration`: brand, server links (if
   any), enabled features, then the queue:
   `SyncRegistries` (if all three frozen-registry channels are negotiated) →
   vanilla `SynchronizeRegistriesTask` → `ServerResourcePackConfigurationTask`
   (only with a configured pack; stock has none) → the
   `RegisterConfigurationTasksEvent` tasks: CommonVersion, CommonRegister,
   SyncConfig, RegistryDataMapNegotiation, CheckExtensibleEnums,
   CheckFeatureFlags → vanilla `JoinWorldTask`.

`JoinWorldTask`'s place at the end is vanilla text, which is not in the patch.
It is consistent with `handleConfigurationFinished` finishing it, but it is
not re-read from pinned bytes.

Two facts found on the way:

- **`checkPacket` is the enum gate.** `CheckExtensibleEnums` always sends to a
  NEOFORGE-type client, and `NetworkRegistry.checkPacket` throws for an
  unnegotiated non-builtin channel. A client that answers the query but does not
  offer `extensible_enum_data` cannot finish. That is why production `Loader::new`
  stops there.
- **The common tasks depend on arrival order.** `c:version` and `c:register`
  are builtins, so `hasChannel` sees them only through ad-hoc channels. Those
  come from the client's `minecraft:register`, which a NeoForge client sends
  only after `neoforge:network` arrives. The pinned sources do not order that
  register against the client's pong(0) (vanilla ping/pong threading is not in
  the patch), so we infer that either may reach the server first. If the pong
  wins, neither common task is queued. The scripted test runs both outcomes.

## What a stock server has

- **Channels:** 11 configuration + 8 play, all optional, version `1`
  (NetworkInitialization plus `neoforge:split`). An optional channel the client
  does not offer is dropped without failing negotiation.
- **Modded feature flags: none.** `FeatureFlagLoader` creates modded flags only
  from a mod's `featureFlags` config element. NeoForge's shipped
  `neoforge.mods.toml` has none, and FML's in-memory `minecraft` mod config
  (`MinecraftModInfo`) has no such key. This is the "real inventory" GOAL.md asks
  for: `feature_flags::test_profile::stock_modded_flags()` is the sourced empty set.
- **Data maps:** the ten NeoForge built-ins, all `.synced(…, false)`. Nothing
  else in the sources calls `.synced`, so none is mandatory.
- **Server config:** NeoForge registers a SERVER config, so `config_file` would
  carry data if it were negotiated.

## The test profile

`Loader::new_test_profile_stock_configuration` offers exactly the two
inventory-backed tasks: the extensible-enum pair (step 1 inventory) and the
feature-flag pair (empty stock set). It deliberately does **not** offer:

| Channel(s) | Why not | Stock server then |
|---|---|---|
| `config_file` | no host applies NeoForge server config | does not register SyncConfig |
| frozen-registry trio | no host applies registry snapshots across Horizon decoders | does not add SyncRegistries |
| `known_registry_data_maps` pair | no host applies data maps | finishes RegistryDataMapNegotiation (no mandatory map) |
| `neoforge:split` | transport, owned by the Horizon companion | — |

So no task is acknowledged that the host cannot perform, and the stock server
still finishes every task. The payloads for those tasks, if they arrived anyway,
are refused (terminal), never acknowledged.

## Proof (tests/stock_configuration.rs)

A scripted stock server transcribes the server side above: the channel table,
`NetworkComponentNegotiator`, the queue gates, `checkPacket`, and each task's
completion rule. Its order and channel table are asserted equal to the
provenance JSON.

- For both pong orders, the test profile negotiates exactly the four channels and
  completes every queued task in recorded order. It then reaches `JoinWorldTask`,
  where `finish_configuration` is still refused.
- Against the same server, production `Loader::new` stops at the
  `checkPacket` enum refusal. The step-1 enum-only profile completes, because the
  server finishes CheckFeatureFlags itself when there are no modded flags.
- Non-stock servers fail closed at the right task:
  - a modded flag: the client refuses without an ack, or the enum-only profile is
    disconnected by the server;
  - a mandatory data map: the server disconnects;
  - an extended enum: the client refuses.

## Limits

- No real server, no Java differential, no hosted run. The scripted server is a
  transcription; a wrong transcription would be wrong in both.
- Skipping SyncRegistries and SyncConfig is allowed by the stock server, but it
  has play-time consequences that are out of scope here:
  - NeoForge-added registry entries and server-config values are not mirrored;
  - those consequences belong to GOAL.md step 6 (empty-world content).
- Vanilla configuration (brand, known packs, registry data, tags, finish) is the
  Horizon host's and is not driven here.
- The step-3 harness (test-only finish against a scripted peer) is not built yet.
- The `tasks/*` tracker rows are unchanged.
