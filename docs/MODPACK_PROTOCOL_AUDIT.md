# Target Modpack Protocol Audit & Priority Order

This document records the protocol requirements of the target 128-mod NeoForge 1.21.1 (`21.1.248`) modpack (from `modrinth-side-audit (1).csv` and `mods.zip`) and the resulting implementation priority for `horizon-neoforge-compat`.

## Work Directive

1. **Prioritize only what this modpack requires** to reach a playable state on the server.
2. **Do not start mod rewrites from this audit.** They stay separate projects. A content mod (Create, Farmer's Delight, the blocks and items in section C) waits until steps 19–24 exist. A mod that only needs a play channel still waits until steps 9–12 have a recorded passing run, not just a patch. Joining is not enough.
3. **Defer what this pack does not need.** Custom `IConfigurationTask` handlers are in that group. `neoforge:split` is not. NeoForge splits large play payloads even when no mod names that channel.
4. **Step 13 (Java split comparison) is postponed, not done.** Skipping it does not prove split. Do it before calling steps 10–12 complete against Java.

---

## 1. Priority Order for `horizon-neoforge-compat`

Mapped to the steps in `GOAL.md` and `COMPATIBILITY_PROGRESS.md`:

1. **Play-phase `CustomPacketPayload` transport & split routing** (`GOAL.md` Steps 9–12: `owner` play half → `split-authority` → `transport-budgets` → `transport-runtime`)
   - Required by the networked mods below that speak NeoForge `CustomPacketPayload` in **play**. This includes split. No mod has to mention `neoforge:split`; the server still uses it for a payload that does not fit one packet.
2. **Stock NeoForge 21.1.248 configuration tasks** (`GOAL.md` Steps 14–18: `config-files`, `data-maps`, `enums`, `host-flags`, `task-order`)
   - Required to complete NeoForge configuration and enter play, and used by config/data-driven mods (e.g., Configurable, SuperMartijn642's Config Lib, TerraBlender, content mods).
3. **Bidirectional semantic content compatibility** (`GOAL.md` Steps 19–24: `content-transaction`, `items`, `blocks`, `entities`, `recipes-tags`, `resource-semantics`)
   - Required by the `Both required` content mods (Create, Farmer's Delight, Sophisticated Backpacks, Basic Weapons, Chisel Reborn, Double Slabs, End Remastered, Barched, Tide 2, etc.) for blocks, items, entities, recipes, and tags.
4. **Launcher, baseline/fixture join, and stable adapter API** (`GOAL.md` Steps 25–30)
   - Required to unlock the production finish gate. Separate mod projects plug in only after the rows they need are actually done (see the work directive). This step does not by itself start those projects.

### Not Required for This Modpack (Defer)
- **Mod-specific custom `IConfigurationTask` handlers.** None of the 128 mods in `mods.zip` referenced `IConfigurationTask`. Stock NeoForge configuration tasks are enough. This says nothing about `neoforge:split`. Mods do not name that channel; NeoForge still splits large packets. Steps 9–12 stay required.
- **Client-only (38) and Server-only (15) mods.** These 53 do not need their own server–client channel. Content they add is still step 19–24 if it is in the world.
- **Fabric-style networking through Sinytra Connector.** OmniCrossbow and TxniLib use `ClientPlayNetworking` / `ServerPlayNetworking`. This plug carries NeoForge play channels only. It does not carry those. Do not treat steps 9–12 as covering them.
- **Simple Voice Chat's voice transport.** It is UDP beside the game connection, not a normal play custom payload. A play-channel plug does not make voice work.

---

## 2. Modpack Breakdown (128 Mods)

### A. No Server–Client Protocol Needed (53 mods)
- **38 `Client only` mods** (e.g., Bobby, Controlling, Entity Culling, EMF/ETF, ImmediatelyFast, Flashback, Better ModList).
- **15 `Server only; also works in singleplayer` mods** (e.g., Armor Stand Editor, AudioPlayer, Axes Are Weapons, Deeper Oceans, Flat EXP Costs).

### B. Mods with Custom Network Payloads (34 mods)

1. **NeoForge `RegisterPayloadHandlersEvent` / `PayloadRegistrar` (`CustomPacketPayload` in Play)**
   - **Both required (15):** Farmer's Delight, Tax Free Levels, Architectury API, Reconnectible Chains, Crawl, Create: Enchantment Industry, Knight Lib, Server password without /login, Sophisticated Backpacks, Sophisticated Backpacks Create Integration, Sophisticated Core, Sophisticated Inventory Interactions, SuperMartijn642's Core Lib, Tide 2, Trade Cycling.
   - **Client or server; both preferred (7):** Platform, Puzzles Lib, AppleSkin, Configurable, Just Enough Items (JEI), ModernFix, SuperMartijn642's Config Lib.
   - **Not a play custom payload:** Simple Voice Chat. Listed here only so it is not counted as a plug channel. Its voice path is UDP.
   - **Client required; server optional (4):** Female Gender Mod, Emotecraft, Geckolib, Shulker Box Tooltip.
2. **Other `CustomPacketPayload` / Play-channel wrappers (7 mods)**
   - **Create** & **Vanilla Backport**: `CustomPacketPayload`.
   - **Sable**: `CustomPacketPayload` + `SimpleChannel`.
   - **OmniCrossbow** & **TxniLib**: Fabric-style `ClientPlayNetworking` / `ServerPlayNetworking` via Sinytra Connector. **Outside this plug.** Do not implement them as NeoForge channels.
   - **Balm** & **KleeSlabs** (`Server required; client optional`): `BalmNetworking` (`CustomPacketPayload`).

### C. Content / Registry / Library Mods Without Custom Packet Handlers Detected (41 mods)
- **Content mods (`Both required` / `Unknown`):** Additional Lanterns, Anvil Never Too Expensive, Barched, Barched Extra Spears, Basic Weapons, Chisel Reborn, Chunk Loaders, Clockwork, Create Aeronautics, Create: Dragons Plus, Create: Enchantable Machinery, Double Slabs, End Remastered, Macaw's Paintings, More Armor Trims, More Music Discs, Pottery, Scarecrows' Territory, Tool Trims, Too Many Paintings!, TerraBlender, Dungeons and Taverns.
- **Libraries / Config / Performance (`Both required` / `both preferred` / `same functionality on either` / `Client required; server optional` / `Server required; client optional`):** Cloth Config API, Cryonic Config, YACL, MidnightLib, Deimos, FerriteCore, Lithium, Kotlin for Forge, Sinytra Connector, Connector Extras, Forgified Fabric API, JamLib, Chunky, Neruina, spark, Elytra Trims, Xaero's Minimap, Xaero's World Map, Quad.
