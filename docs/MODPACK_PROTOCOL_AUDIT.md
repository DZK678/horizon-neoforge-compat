# Target Modpack Protocol Audit & Priority Order

This document records the protocol requirements of the target 128-mod NeoForge 1.21.1 (`21.1.248`) modpack (from `modrinth-side-audit (1).csv` and `mods.zip`) and the resulting implementation priority for `horizon-neoforge-compat`.

## Work Directive

1. **Prioritize only what this modpack requires** to reach a playable state on the server.
2. **Start individual mod rewrites as separate projects** against the plug/adapter contract once the connection layer supports joining and play-phase custom payloads.
3. **Defer everything not required by these mods** until after the user can play on the server.

---

## 1. Priority Order for `horizon-neoforge-compat`

Mapped to the steps in `GOAL.md` and `COMPATIBILITY_PROGRESS.md`:

1. **Play-phase `CustomPacketPayload` transport & split routing** (`GOAL.md` Steps 9–12: `owner` play half → `split-authority` → `transport-budgets` → `transport-runtime`)
   - Required by all 34 networked mods in the pack (Create, Farmer's Delight, Sophisticated Core/Backpacks, JEI, Simple Voice Chat, Architectury, Balm, etc.), which exchange `CustomPacketPayload` messages in **play**.
2. **Stock NeoForge 21.1.248 configuration tasks** (`GOAL.md` Steps 14–18: `config-files`, `data-maps`, `enums`, `host-flags`, `task-order`)
   - Required to complete NeoForge configuration and enter play, and used by config/data-driven mods (e.g., Configurable, SuperMartijn642's Config Lib, TerraBlender, content mods).
3. **Bidirectional semantic content compatibility** (`GOAL.md` Steps 19–24: `content-transaction`, `items`, `blocks`, `entities`, `recipes-tags`, `resource-semantics`)
   - Required by the `Both required` content mods (Create, Farmer's Delight, Sophisticated Backpacks, Basic Weapons, Chisel Reborn, Double Slabs, End Remastered, Barched, Tide 2, etc.) for blocks, items, entities, recipes, and tags.
4. **Launcher, baseline/fixture join, and stable adapter API** (`GOAL.md` Steps 25–30)
   - Required to unlock the production finish gate and let separate mod-rewrite projects plug into the connection layer.

### Not Required for This Modpack (Defer)
- **Mod-specific custom `IConfigurationTask` handlers:** 0 of the 128 mods in `mods.zip` referenced `IConfigurationTask` or `neoforge:split` directly in their class files; stock NeoForge configuration tasks are sufficient.
- **Client-only (38) and Server-only (15) mods:** 53 of the 128 mods require no server–client protocol support.

---

## 2. Modpack Breakdown (128 Mods)

### A. No Server–Client Protocol Needed (53 mods)
- **38 `Client only` mods** (e.g., Bobby, Controlling, Entity Culling, EMF/ETF, ImmediatelyFast, Flashback, Better ModList).
- **15 `Server only; also works in singleplayer` mods** (e.g., Armor Stand Editor, AudioPlayer, Axes Are Weapons, Deeper Oceans, Flat EXP Costs).

### B. Mods with Custom Network Payloads (34 mods)

1. **NeoForge `RegisterPayloadHandlersEvent` / `PayloadRegistrar` (`CustomPacketPayload` in Play)**
   - **Both required (15):** Farmer's Delight, Tax Free Levels, Architectury API, Reconnectible Chains, Crawl, Create: Enchantment Industry, Knight Lib, Server password without /login, Sophisticated Backpacks, Sophisticated Backpacks Create Integration, Sophisticated Core, Sophisticated Inventory Interactions, SuperMartijn642's Core Lib, Tide 2, Trade Cycling.
   - **Client or server; both preferred (8):** Platform, Puzzles Lib, AppleSkin, Configurable, Just Enough Items (JEI), ModernFix, SuperMartijn642's Config Lib, Simple Voice Chat.
   - **Client required; server optional (4):** Female Gender Mod, Emotecraft, Geckolib, Shulker Box Tooltip.
2. **Other `CustomPacketPayload` / Play-channel wrappers (7 mods)**
   - **Create** & **Vanilla Backport**: `CustomPacketPayload`.
   - **Sable**: `CustomPacketPayload` + `SimpleChannel`.
   - **OmniCrossbow** & **TxniLib**: Fabric-style `ClientPlayNetworking` / `ServerPlayNetworking` (via Sinytra Connector / Forgified Fabric API).
   - **Balm** & **KleeSlabs** (`Server required; client optional`): `BalmNetworking` (`CustomPacketPayload`).

### C. Content / Registry / Library Mods Without Custom Packet Handlers Detected (41 mods)
- **Content mods (`Both required` / `Unknown`):** Additional Lanterns, Anvil Never Too Expensive, Barched, Barched Extra Spears, Basic Weapons, Chisel Reborn, Chunk Loaders, Clockwork, Create Aeronautics, Create: Dragons Plus, Create: Enchantable Machinery, Double Slabs, End Remastered, Macaw's Paintings, More Armor Trims, More Music Discs, Pottery, Scarecrows' Territory, Tool Trims, Too Many Paintings!, TerraBlender, Dungeons and Taverns.
- **Libraries / Config / Performance (`Both required` / `both preferred` / `same functionality on either` / `Client required; server optional` / `Server required; client optional`):** Cloth Config API, Cryonic Config, YACL, MidnightLib, Deimos, FerriteCore, Lithium, Kotlin for Forge, Sinytra Connector, Connector Extras, Forgified Fabric API, JamLib, Chunky, Neruina, spark, Elytra Trims, Xaero's Minimap, Xaero's World Map, Quad.
