# Archived NEXT_AGENT.md checkpoints

Historical only — archived verbatim from `NEXT_AGENT.md`. Read this file only
when auditing past milestones. Current status and the active step live in
[../../NEXT_AGENT.md](../../NEXT_AGENT.md) and [../../GOAL.md](../../GOAL.md).
Earlier chronological checkpoints remain in
[../continuation-history-2026-11-28.md](../continuation-history-2026-11-28.md).

--- Prior checkpoint follows ---

# Last validated milestone — Step 29 (`finish-proof`, 94/100 → 96/100)
- **Live isolated server run**: PASSED against NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with `network-compression-threshold=256` (base commit `e232a57669050cde6656ee22470c973ed64408d2`).
- **Retained evidence**: `integration/live-finish-proof-21.1.248.txt` and `docs/validation-finish-proof-live.md`.
- **Summary**: Replaced unconditional production finish refusal with proven 21.1.248 gating (`Negotiation::commit_play`, crate-private `Loader::commit_play_after_verified_task_graph`, 4-task + `evaluate_task_graph` gate in `ConfigurationTaskRunner::finish_configuration` / `finish_configuration_and_activate_plug`, production `PlugRoute` / `ProductionPlugRoute`, and explicit `Profile::with_verified_play_gate()`). Bare `Loader::finish_configuration()` and unverified profiles still unconditionally refuse (`modded_play_boundary_not_implemented`). Reran `live_step29_production_baseline_join_and_content` (`10.01s`, no `with_test_only_play`), `live_step29_production_fixture_join_echo_and_content` (`4.07s`, unmodified `echo_mod`, `ProductionPlugRoute`, `passthrough_echo=0`, `HORIZON_LOOPBACK_ECHO ok`), and all 5 `live_lifecycle_*` proofs (`1.29s`, `0.14s`, `0.10s`, `0.26s`, `0.26s`); `tests/task_order.rs` `33/33`, `check.py` `19/19`, `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (14 ignored), `launcher_runtime_tests` `7/7`, TCP matrix `4/4`, `java_after=0`.
- **Tracker impact**: `finish-proof` (2) moved to `complete` (`Isolated live interoperability and completion proof` 10/10 = 100.0%), unblocking `adapter-api` and `release-repro` to `not_started`.

--- Prior checkpoint follows ---

# Last validated milestone — Step 28 (`live-lifecycle`, 92/100 → 94/100)
- **Live isolated server run**: PASSED against stock NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with `network-compression-threshold=256` (base commit `4a85c7df709cd6962ec63f4d5a9300ae617a49f1`).
- **Retained evidence**: `integration/live-lifecycle-21.1.248.txt` and `docs/validation-live-lifecycle.md`.
- **Summary**: Added 5 ignored live lifecycle tests (`live_lifecycle_task_timeout_against_real_server` `1.43s`, `live_lifecycle_malformed_payload_against_real_server` `0.18s`, `live_lifecycle_unsupported_and_mismatch_against_real_server` `0.23s`, `live_lifecycle_mid_write_failure_against_real_server` `0.33s`, `live_lifecycle_clean_reconnect_with_compression_against_real_server` `0.28s`) plus loopback TCP proxy helpers in `integration/horizon-early-configuration.patch`. All 5 live proofs and all 4 TCP compression×encryption matrix tests passed; `check.py` `19/19`; clean teardown (`java_after=0`).
- **Tracker impact**: `live-lifecycle` (2) moved to `complete` (`Isolated live interoperability and completion proof` 8/10 = 80.0%), unblocking `finish-proof` (`GOAL.md` Step 29) to `not_started`.

--- Prior checkpoint follows ---

# Last validated milestone — Step 27 (`fixture-join`, 89/100 → 92/100)
- **Live isolated server run**: PASSED against NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with unmodified `tests/loopback/echo_mod` (`horizon-loopback-echo-0.0.0.jar`, SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc`, base commit `009683d47a37418c33b5292b72ca512796fc1f2a`).
- **Retained evidence**: `integration/live-fixture-join-21.1.248.txt` and `docs/validation-fixture-join-live.md`.
- **Summary**: Added `#[cfg(feature = "test-profile")] Loader::finish_test_profile_after_task_graph` / `ConfigurationTaskRunner::finish_test_profile_and_activate_plug`, `build_baseline_engine_profile_with_registrations`, `TestPlugRoute::send`, `example_mod::deferred_plug`, `BaselineFixtureLiveTestFactory`, and `build_baseline_fixture_live_test_profile`. Proof A (`0.23s`, production finish refusal after 4 stock tasks + `neoforge-server.toml` with `mod_seen=0`), Proof B (`0.25s`, `example_mod:echo` round trip, `passthrough_echo=0`, `HORIZON_LOOPBACK_ECHO ok`), and Proof C (`4.07s`, full `HORIZON_WORLD_EXPECT=content`, `/list`, outbound `SetCarriedItem { slot: 1 }`, deferred `Echo(2, "pong:ping")`, `0` decode errors, `0` unknown IDs, clean teardown) all passed. `tests/task_order.rs` `33/33`, `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (7 ignored), `launcher_runtime_tests` `7/7`, `check.py` `19/19`.
- **Tracker impact**: `fixture-join` (3) moved to `complete` (`Isolated live interoperability and completion proof` 6/10 = 60.0%); `live-lifecycle` remains `not_started` and `finish-proof` remains `blocked`.

--- Prior checkpoint follows ---

# Last validated milestone — Step 26 (`baseline-join`, 86/100 → 89/100)
- **Live isolated server run**: PASSED against stock NeoForge `21.1.248` / MC `1.21.1` / protocol `767` / FML `4.0.43` / Temurin JDK `21.0.13.1+2-LTS` / Rust `1.97.0` / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (base commit `b992e433af89a135047b4519c910f3b059d90c19`).
- **Retained evidence**: `integration/live-baseline-join-21.1.248.txt` and `docs/validation-baseline-join-live.md`.
- **Summary**: Added `BaselineStockFactory` / `BaselineStockBridge` (`ConfigurationTaskRunner` + real stock host modules) and bounded play-phase Dinnerbone `minecraft:register` / `minecraft:unregister` control handling (`ExplicitConnection::handle_play_channel_control` + `net.rs` arm, found live). Both Proof A (production finish refusal after all 4 stock tasks including `neoforge-server.toml`) and Proof B (`35.00s` stay, `9` chunks, pruned command tree, `/list`, full `HORIZON_WORLD_EXPECT=content`, `0` decode errors, clean teardown) passed. `neoforge_compat_bridge::tests::` `39/39`, `ordered_owner_tests` `73/73` (4 ignored), `check.py` `19/19`, Python integration `41/41`.
- **Tracker impact**: `baseline-join` (3) moved to `complete` (`Isolated live interoperability and completion proof` 3/10 = 30.0%), unblocking `fixture-join` and `live-lifecycle` to `not_started`.

--- Prior checkpoint follows ---

# Last validated milestone — Step 25 (`launcher`, 84/100 → 86/100)
- **Hosted run**: `50815126506` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50815126506`: `companion-preflight` 24s, `full-integration` 17m24s).
- **Exact tested SHA**: `24a8c444eeb23c92cd5c6e78b07d34b74177a1b0` (PR #41 `feat/step25-launcher`, tree `c6c6aee9304d61e9f593eec7d49c9e1f6cc80334`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:0705c1f311d573d8690446f4043a66e694e1a9390c67676dc9256e2ea14718ab`.
- **Retained evidence**: `integration/hosted-50815126506-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-launcher-hosted.md`.
- **Summary**: `43` isolated companion / `37` bridge / `17` early configuration / `73` ordered-owner (2 live ignored) / `7` launcher-runtime / `11` reconnect / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 19 patch structure tests; core debug/release (`src/lib.rs` 8/8, `tests/launcher.rs` 17/17, `tests/cli.rs` 4/4, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `launcher` (2) moved to `complete` (`Actual engine validation and usable integration` 8/8 = 100.0%), unblocking `baseline-join` (`GOAL.md` Step 26) to `not_started`.

--- Prior checkpoint follows ---

# Last validated milestone — Steps 23–24 (`recipes-tags`, `resource-semantics`, 78/100 → 84/100)
- **Hosted run**: `50767358683` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/50767358683`: `companion-preflight` 19s, `full-integration` 13m36s).
- **Exact tested SHA**: `50c6e7e91acd04410094e90898b140c5201a8e75` (PR #40 `feat/step24-resource-semantics`, tree `a1d888fed00c30ed23992a332415f00ecde2b98f`, containing Step 23 PR #34 `feat/step23-recipes-tags` merge `4bad208e5146c476fda92e786ddf5f28b23a99ec`, PR #35 `fix/audit-review-issues` merge `c6916407507b44cdf62046fd9312f98ba81cfd72`, and PR #39 `fix/step23-followup-issues-37-38` merge `621a1bf7efd8463afe93d8fe2d1012ae612e04bd`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:901e57ec2c1c384eb58201e2ebfad21145aba6acc83ee31ffb1ef44cf8468edd`.
- **Retained evidence**: `integration/hosted-50767358683-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-{recipes-tags,resource-semantics}-hosted.md`.
- **Summary**: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests; core debug/release (`src/lib.rs` 8/8, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `recipes-tags` (4) and `resource-semantics` (2) moved to `complete` (`Atomic bidirectional semantic content compatibility` 24/24 = 100.0%); `baseline-join` remains `blocked` pending `launcher`.

--- Prior checkpoint follows ---

# Last validated milestone — Steps 20–22 (`items`, `blocks`, `entities`, 66/100 → 78/100)
- **Hosted run**: `49053906774` PASSED (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49053906774`: `companion-preflight` 19s, `full-integration` 18m33s).
- **Exact tested SHA**: `7e676cd23fc2bc294aa306ae3a3ddce0b209d287` (PR #30 `feat/step21-blocks`, tree `302995f6bf2377ae2ec557e22eca40b49c10dbef`, containing PR #29 `feat/step20-items` `6077386ba7d6950c0185c9ac3d2b72b1e301139e` and PR #28 `feat/step22-entities` `67762de0bf95ab0e998bc57fba07afd69d1d090a`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`).
- **Artifact ZIP SHA-256**: `sha256:42a6e335feebf3eb30d9d10b5626b76beaa5afe1b54dab0a53ab0ef1f5180be4`.
- **Retained evidence**: `integration/hosted-49053906774-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-{items,blocks,entities}-hosted.md`.
- **Summary**: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests; core debug/release, strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed.
- **Tracker impact**: `items` (4), `blocks` (5), and `entities` (3) moved to `complete` (`Atomic bidirectional semantic content compatibility` 18/24 = 75.0%), unblocking `recipes-tags` to `not_started`.

--- Prior checkpoint follows ---

# GOAL.md step 19 complete — `content-transaction` closed on verified hosted run 49037604786 (62/100 → 66/100; CANNOT JOIN)

Exact tested Commit SHA `ee72094c8da1762b91f079d8128766d7a240c11d` (Merge pull request #27 from `horizon-rust-mod-rewrites/feat/step19-content-transaction`, tree `755054b6c0e98bebd7ab77063791037efd9e011f`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `49037604786` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/49037604786`: `companion-preflight` 16s, `full-integration` 14m05s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:b13427c2c2c8b69bf09ecfb3422a59c1dffdd7d0f9a6ac9b7142af7ff9e3dd9c`). Retained `integration/hosted-49037604786-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-content-transaction-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`20` `content_transaction`, `30` `task_order`, `14` `host_flags`, `12` `feature_flags`, `13` `feature_flags_loader`, `14` `config_files`, `11` `data_maps`, `48` `extensible_enums*`, `23` `registry_sync`, `14` `stock_configuration`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `content-transaction` (4 points) moves to `complete` (`Atomic bidirectional semantic content compatibility` 6/24 = 25.0%) and unblocks `items`, `blocks`, `entities`, and `resource-semantics` to `not_started`. Both production finish refusals and default split/flag/enum opt-outs remain intact; no Minecraft server was started or joined. **66/100; CANNOT JOIN.** Next: `GOAL.md` Steps 20–22 and 24 (`items`, `blocks`, `entities`, `resource-semantics`, parallel) and Step 25 (`launcher`, Alone).

--- Prior checkpoint follows ---

# GOAL.md step 18 complete — `task-order` closed on verified hosted run 48981374910 (60/100 → 62/100; CANNOT JOIN)

Exact tested Commit SHA `9a524a527a51e9299822db2df7a8ae376088206a` (Merge pull request #25 from `horizon-rust-mod-rewrites/feat/step18-task-order`, tree `019238d4c52a2b62492302b76690cad9253bb7ea`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48981374910` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48981374910`: `companion-preflight` 20s, `full-integration` 17m38s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:072012e70c8dbea70b3b263efa1192b80618209dbea7e1675db15da7bbfd12bb`). Retained `integration/hosted-48981374910-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-task-order-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`30` `task_order`, `14` `host_flags`, `12` `feature_flags`, `13` `feature_flags_loader`, `14` `config_files`, `11` `data_maps`, `48` `extensible_enums*`, `23` `registry_sync`, `14` `stock_configuration`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `task-order` (2 points) moves to `complete` (`Required configuration tasks and host behavior` 16/16 = 100.0%) and unblocks `launcher` to `not_started`. Both production finish refusals and default split/flag/enum opt-outs remain intact; no Minecraft server was started or joined. **62/100; CANNOT JOIN.** Next: `GOAL.md` Step 19 (`content-transaction`).

--- Prior checkpoint follows ---

# GOAL.md step 17 complete — `host-flags` closed on verified hosted run 48959252916 (57/100 → 60/100; CANNOT JOIN)

Exact tested Commit SHA `9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78` (Merge pull request #19 from `horizon-rust-mod-rewrites/feat/step17-host-flags`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48959252916` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48959252916`: `companion-preflight` 19s, `full-integration` 17m44s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:976f26871619ac7f3f280966736206c4c0f25e10d62338d76873e8a17c4dbb32`). Retained `integration/hosted-48959252916-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-host-flags-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`14` `host_flags`, `12` `feature_flags`, `13` `feature_flags_loader`, `14` `config_files`, `11` `data_maps`, `48` `extensible_enums*`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `host-flags` (3 points) moves to `complete` (`Required configuration tasks and host behavior` 14/16 = 87.5%) and unblocks `task-order` to `not_started`. Both production finish refusals and default split/flag/enum opt-outs remain intact; no Minecraft server was started or joined. **60/100; CANNOT JOIN.** Next: `GOAL.md` Step 18 (`task-order`).

--- Prior checkpoint follows ---

# GOAL.md step 16 complete — `enums` closed on verified hosted run 48959252916 (54/100 → 57/100; CANNOT JOIN)

Exact tested Commit SHA `9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78` (merge commit on `feat/neoforge-21.1.248-early-handshake` containing PR #20 `feat/step16-extensible-enums` merge `2ef6d4381f03de773093bc84d983dd7e828990c2`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48959252916` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48959252916`: `companion-preflight` 19s, `full-integration` 17m44s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:976f26871619ac7f3f280966736206c4c0f25e10d62338d76873e8a17c4dbb32`). Retained `integration/hosted-48959252916-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-extensible-enums-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`16` `extensible_enums_host`, `13` `extensible_enums`, `13` `extensible_enums_loader`, `6` `extensible_enums_inventory`, `14` `config_files`, `11` `data_maps`, `14` `host_flags`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `enums` (3 points) moves to `complete` (`Required configuration tasks and host behavior` 11/16 = 68.8%). Both production finish refusals and default split/flag/enum opt-outs remain intact; no Minecraft server was started or joined. **57/100; CANNOT JOIN.** Next: close `GOAL.md` Step 17 (`host-flags`), then proceed to Step 18 (`task-order`).

--- Prior checkpoint follows ---

# GOAL.md step 15 complete — `data-maps` closed on verified hosted run 48958436817 (51/100 → 54/100; CANNOT JOIN)

Exact tested Commit SHA `0937b8bec6b33eb6697fecd4716f3a33c7609cbf` (Merge pull request #18 from `feat/step15-data-maps`, tree `fa6bb15fb5c8a08474590b9c48d8bf36a3911fad`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48958436817` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48958436817`: `companion-preflight` 21s, `full-integration` 14m28s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:8efde497299a321b927d0f83121a373da13d4f1682842f3720f44a33c1c43d97`). Retained `integration/hosted-48958436817-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-data-maps-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`11` `data_maps`, `14` `config_files`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `data-maps` (3 points) moves to `complete` (`Required configuration tasks and host behavior` 8/16 = 50.0%). Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **54/100; CANNOT JOIN.** Next: close `GOAL.md` Steps 16–17 (`enums`, `host-flags`).

--- Prior checkpoint follows ---

# GOAL.md step 14 complete — `config-files` closed on verified hosted run 48906740172 (48/100 → 51/100; CANNOT JOIN)

Exact tested Commit SHA `93f4c1662bbdca7aef023b0feb35bd773fe47c1e` (branch `fix/step14-rustfmt-ci`, PR #17 — formatting `src/bin/split-reference.rs:76` on top of PR #16 merge `36f20d8c9a7b1b5b7f7322cdb8eebf313762a188`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48906740172` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48906740172`: `companion-preflight` 16s, `full-integration` 14m10s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:24c859bd79745fa4f9b9b2e067dff8c4d5326336fa6d82694fff3b06039d4bb8`). Retained `integration/hosted-48906740172-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-config-files-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`14` `config_files`, `40` `split`, `12` `negotiation`, `17` `loader`, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `config-files` (3 points) moves to `complete` (`Required configuration tasks and host behavior` 5/16 = 31.2%). Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **51/100; CANNOT JOIN.** Next: `GOAL.md` Steps 15–17 (`data-maps`, `enums`, `host-flags`, parallel).

--- Prior checkpoint follows ---

# GOAL.md step 13 complete — `java-split` closed on pinned Java 21 / MC 1.21.1 / NeoForge 21.1.248 reference (46/100 → 48/100; CANNOT JOIN)

Commit `4eab2df0edacc292c601e36ac950130c50f80387` added the pinned Java 21 / official Minecraft 1.21.1 / source-extracted NeoForge 21.1.248 split reference harness (`tests/reference/prepare_split.py`, `tests/reference/SplitReference.java`, `tests/reference/differential_split.py`), Rust driver (`src/bin/split-reference.rs`), documentation (`docs/java-split-reference.md`), and release-run evidence (`tests/reference/split-results.json`, `tests/reference/split-validation.txt`). The differential run passed 8 upstream `CompressionDecoder`/`determineMaxPayloadSize` threshold checks, 95 `SplitPacketPayload.STREAM_CODEC` round-trips, 2 independent literal wire anchors, 84 Rust `OutboundSplitter` → Java `GenericPacketSplitter` cases (58 multi-part reassemblies), 38 Java → Rust cases (26 multi-part, 24 exact part-for-part wire matches), consecutive back-to-back reassembly in both directions, 283 shared malformed/truncation rejections, 14 explicitly classified policy/allocator divergences, 13 Rust writer boundary refusals, and 256 smoke inputs. All Rust debug/release tests (including 2 `split-reference` unit tests), strict Clippy, warning-denied rustdoc, fixture check, 41 Python integration tests, 37 isolated bridge tests, and 28 progress tests passed. `java-split` (2 points) moves to `complete` (`Ordered production transport and split support` 20/20 = 100.0%). Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **48/100; CANNOT JOIN.** Next: `GOAL.md` Steps 14–17 starting with Step 14 (`config-files`).

--- Prior checkpoint follows ---

# GOAL.md step 12 complete — `transport-runtime` closed on verified hosted run 48773459781 (43/100 → 46/100; CANNOT JOIN)

Exact tested Commit SHA `9f38a483f7a71dc25b0c8ce8285b3c8b7625a373` (Merge pull request #13 from `feat/step12-transport-runtime`, tree `ce8d673b95ada2a9b69ed78c5bc16325eb0696fb`; Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `48773459781` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/48773459781`: `companion-preflight` 16s, `full-integration` 13m31s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:5e3c735ec2515d64d4d496f3c875cb101288a0a4f860b8b33d336bb53fe7d9e5`). Retained `integration/hosted-48773459781-{companion-isolated,core,full-check,full-driver,patch,scope}.txt` and `docs/validation-transport-runtime-hosted.md`: `37` isolated companion / `32` bridge / `13` early configuration / `73` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `25` protocol-framing / `8` command-tree / `4` attribute tests passed; 18 patch structure tests passed; core debug/release (`40` split, `12` negotiation, `12` loader, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `transport-runtime` (3 points) moves to `complete` (`Ordered production transport and split support` 18/20; `java-split` remains postponed per `docs/MODPACK_PROTOCOL_AUDIT.md`). Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **46/100; CANNOT JOIN.** Next: `GOAL.md` Steps 14–17 starting with Step 14 (`config-files`).

--- Prior checkpoint follows ---

# GOAL.md step 11 complete — `transport-budgets` closed on verified hosted run 47811163134 (40/100 → 43/100; CANNOT JOIN)

Exact tested Commit 1 SHA `bd64518e8237ffb5a71a046892df945f17e2c600` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `47811163134` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47811163134`: `companion-preflight` 13s, `full-integration` 13m46s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:eb7d71af4a84f372fd13956501ba1f81f902f023135d8534c8ab9cc27cf447c7`). Retained `integration/hosted-47811163134-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, `docs/validation-transport-budgets-hosted.md`, and 7 local negative mutations in `integration/local-negative-transport-budgets.txt`: `37` isolated companion / `32` bridge / `13` early configuration / `69` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `23` protocol-framing / `8` command-tree / `4` attribute tests passed; 17 patch structure tests passed; core debug/release (`40` split, `12` negotiation, `12` loader, etc.), strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `transport-budgets` (3 points) moves to `complete`, unblocking `transport-runtime` to `not_started`. Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **43/100; CANNOT JOIN.** Next: `GOAL.md` step 12 (`transport-runtime`).

--- Prior checkpoint follows ---

# GOAL.md step 10 complete — `split-authority` closed on verified hosted run 47733949661 (38/100 → 40/100; CANNOT JOIN)

Exact tested Commit 1 SHA `4e314d2903bff96b3590d400722ccac59388b33a` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `47733949661` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47733949661`: `companion-preflight` 21s, `full-integration` 13m51s). The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:a6c3838cb4c32a3d0244c39d65fc5f104e5620c45db5fdfb8d9600d2a7f087e7`). Retained `integration/hosted-47733949661-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, `docs/validation-split-authority-hosted.md`, and 6 local negative mutations in `integration/local-negative-split-authority-play.txt`: `36` isolated companion / `32` bridge / `12` early configuration / `64` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `23` protocol-framing / `8` command-tree / `4` attribute tests passed; 16 patch structure tests passed; core debug/release (`40` split, `12` negotiation, `12` loader, etc.), strict Clippy, warning-denied rustdoc, fmt, and Python tests passed. `split-authority` (2 points) moves to `complete`; `transport-runtime` stays `blocked` pending `transport-budgets`. Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **40/100; CANNOT JOIN.** Next: `GOAL.md` step 11 (`transport-budgets`).

--- Prior checkpoint follows ---

# Audit corrections kept on top of the closed owner row (documentation only; no points)

`docs/MODPACK_PROTOCOL_AUDIT.md` still applies. `neoforge:split` is not
optional. Do not start mod rewrites at join. Sinytra/Fabric payloads and
Simple Voice Chat UDP are outside this plug. Step 13 is postponed, not done.
Step 9 is already closed by hosted run 47715098048. Next code step is 10,
`split-authority`. **38/100; CANNOT JOIN.**

--- Prior checkpoint follows ---

# GOAL.md step 9 complete — `owner` closed on verified hosted run 47715098048 (34/100 → 38/100; CANNOT JOIN)

Exact tested Commit 1 SHA `732425a1b823cbb77cf732af766f08cfe32a8c16` (Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc`, clean `source-status.txt`) passed hosted `Pinned Horizon full integration` run `47715098048` (`https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/47715098048`: `companion-preflight` 18s, `full-integration` 15m14s) and `Compatibility progress metadata` run `47715104146`. The downloaded artifact ZIP SHA-256 matches GitHub's recorded digest (`sha256:7fc10ce6d1827d890488db86148c45a24d2807b7ad471814ac88b3c7d099016f`). Retained `integration/hosted-47715098048-{companion-isolated,core,full-check,full-driver,patch,scope}.txt`, `docs/validation-owner-hosted.md`, and 5 local negative mutations in `integration/local-negative-play-owner.txt`: `34` isolated companion / `30` bridge / `12` early configuration / `61` ordered-owner (2 live ignored) / `81` network-filter (3 ignored) / `23` protocol-framing / `8` command-tree / `4` attribute tests passed; 15 patch structure tests passed; core debug/release, strict Clippy, warning-denied rustdoc, fmt, and 41 Python integration tests passed. `owner` (4 points) moves to `complete`, unblocking `split-authority`, `transport-budgets`, `host-flags`, and `content-transaction` to `not_started`. Both production finish refusals and default split/flag opt-outs remain intact; no Minecraft server was started or joined. **38/100; CANNOT JOIN.** Next: `GOAL.md` step 10 (`split-authority`).
--- Prior checkpoint follows ---

# Target modpack scope — prioritize docs/MODPACK_PROTOCOL_AUDIT.md (documentation only; no points)

Work only on the protocols and compatibility features required by the target
128-mod pack (`docs/MODPACK_PROTOCOL_AUDIT.md`): play-phase
`CustomPacketPayload` transport/split routing (Steps 9–12), stock NeoForge
21.1.248 configuration tasks (Steps 14–18), bidirectional semantic content
compatibility (Steps 19–24), and the launcher/join/adapter API (Steps 25–30).
Start individual mod rewrites as separate projects once the plug/join path is
ready. Defer everything not required by these mods until after the user can play
on the server. Step 9 stays the current code step. **34/100; CANNOT JOIN.**

--- Prior checkpoint follows ---

# GOAL.md now says who may run a step (documentation only; no points)

Strong and alone: the connection steps, one agent. Parallel on other
branches: java-split and the config, data-map, enum, and flag tasks, in
new files only. A weaker model may add fixtures or draft step 30. It may
not close a row, edit the finish path, or claim a join. Step 9 stays the
current code step. **34/100; CANNOT JOIN.**

--- Prior checkpoint follows ---

# GOAL.md step 9: partial explicit play accounting (full validation pending)

Play wire ingress is now observed before adapter filtering, with no second debit
for bundle replay; engine replies use accounted, awaited writer batches. Added
actual-loop pipe/TCP matrix coverage; see docs/owner-play-accounting.md. Both
production finish refusals stay. **34/100; CANNOT JOIN.** Still implement play
split both ways, generic prepared jobs and remaining outbound ownership. No server.

--- Prior checkpoint follows ---

# GOAL.md step 9 started: sticky host failures (full validation pending)

The queued blocked-FIFO host-error issue is repaired. First terminal error or
abandonment is now independent of successful FIFO delivery. Local actual
companion/endpoint tests: 32 passed; removing the failure latch is detected;
41 Python integration tests passed. Added actual-owner TCP matrix regression,
not executed by the isolated checker. See docs/owner-sticky-host-failure.md.
Next: play split/accounting and generic prepared jobs under the same owner.
Both production finish safeguards remain. **34/100; CANNOT JOIN.** No server.

--- Prior checkpoint follows ---

# GOAL.md step 8 validated; step 9 is next (34/100; CANNOT JOIN)

Verified hosted run 47226488216 succeeded at exact source
60749037af53009c8fe5b6b1e8f3f40408860800, including both jobs and the full
engine/companion/TCP step. See docs/validation-routing-hosted.md and the honestly
labelled bounded job-log tail. The existing routing acceptance rule is met;
the routing row earns 2 points. Production finish safeguards are unchanged.
No Minecraft server was started. Continue GOAL.md step 9, including the queued
sticky host-error issue below, then play split/accounting/prepared work.

--- Prior checkpoint follows ---

# GOAL.md step 8 — complete inventory and fail-closed play routing (full validation pending)

Continues prerequisite repair 5afd729 on the same draft PR #1.
`docs/PAYLOAD_ROUTING.md` audits all seven bootstrap/common channels and all 18
registered phase/flow entries from the exact 21.1.248 sources (including both
split phases). Source derivation rechecked against publisher hashes. The TSV
vectors are checked against that manifest, and core tests prove every stock
channel refuses without selected handlers after announcements, both directions.

The actual explicit-profile play loop used to allow unimplemented loader-owned
payloads into generic game passthrough. It now refuses them with bounded
phase/channel context before generic routing, after the test-only plug handler.
The added scripted TCP test covers all eight stock play channels plus common,
bootstrap, wrong-phase and unknown loader traffic, asserting terminal failure,
no payload reply, no passthrough, and no subsequent keepalive response.
Vanilla/Horizon paths and the successful test-only mod plug remain unchanged.

Local core debug/release, strict Clippy, warning-denied docs, fmt, fixtures,
41 integration Python tests, progress checks and isolated companion 30/30 pass.
Patch apply/reverse/exact-pin restoration checks pass. Full pinned-engine build
is running on the isolated worker; no full-engine success is claimed yet.
No server was started. Tracker remains 32/100; CANNOT JOIN.

Protected Negotiation finish body unchanged; Loader production refusal and
engine production latch remain. Once this source's full/hosted evidence is
verified, finish step 8's evidence before proceeding to step 9. Reviewer issues
queued for the ordered work:
- step 9: completed/abandoned host ticket after blocked FIFO head can hide a
  known terminal error; successful replies should stay FIFO, errors sticky.
- step 11: source-traced unknown adapter wire ids can bypass ledger charging
  because accounting happens after recv filters them (not socket-reproduced).

--- Prior checkpoint follows ---

# Prerequisite safety repair before GOAL.md step 8

At inherited 1d1db3b, Loader set its failure bit and then delegated to the
selector's successful finish: the caller received Ok, Loader reported Failed,
and negotiated grants remained. The production companion factory therefore
also reported success. Local debug tests reproduced the retained-grant failure;
formatting and eight source checksums failed too.

GOAL.md step 7's protected Negotiation::finish_configuration body is unchanged.
Only its missing file-final newline is restored. The Loader layer now explicitly
fails the epoch, revokes grants/announcements/task evidence, and returns its
configuration-completion refusal. Selector tests separately preserve the tip's
Configuring -> Play behavior; production Loader tests require terminal refusal.
The existing companion production-factory/engine-opt-in regression passes.
No engine latch was changed. No Minecraft was started.

Local Rust 1.97.0 worker checks: debug and release core suites, strict Clippy,
warning-denied docs, formatting and isolated companion (30 tests) pass.
Default main baseline 5df5485 tests, formatting and strict Clippy pass.
Evidence: docs/validation-prerequisite-repair-local.txt.
This is not full-engine validation or a join. Tracker unchanged: 32/100.
Next: GOAL.md step 8 routing, then steps 9–25 in order without a server.

--- Prior checkpoint follows ---

# Goal steps expanded — 32/100 is not "one step left" (documentation only; no points)

GOAL.md steps 1–6 stay the local/test-profile path. They do not close the
tracker. Steps 8–25 are **No server**. Steps 26–29 are **Server** (isolated
21.1.248 only). Step 7 is not production finish. Next code work is step 8,
`routing`. **32/100; CANNOT JOIN.**

--- Prior checkpoint follows ---

# Loopback echo fixture — GOAL.md step 5 up to the EULA gate (local checks; no points)

Continues 43b44ab; the plug commits (9d85247, 9955865, 43b44ab) are unchanged.
A stock NeoForge server has no `example_mod`, so the isolated loopback test
server needs a throwaway server-side copy. It lives only under
`tests/loopback/`, is never shipped, and never goes on a real server.

- `tests/loopback/echo_mod/`: NeoForge 21.1.248 server copy of `example_mod`
  (play, bidirectional, version "1", optional). When the player joins it sends
  (1, "ping"), expects (2, "pong:ping"), then disconnects with
  `horizon loopback echo ok`. `build_echo_mod.sh` uses plain javac against the
  installer's libraries; the jar is reproducible (hash in
  `provenance/loopback-21.1.248.json`). The offline `CodecCheck` proves its
  bytes equal `example_mod::encode`.
- `prepare_server.sh` checks the installer hash, installs into a dir outside
  the repo, writes a loopback, offline, flat, empty-world `server.properties`
  and adds the mod. It never writes eula.txt. `run_server.sh` is
  operator-only and refuses without an operator-written eula.txt.
  `run_client.sh` runs the ignored live test. See `tests/loopback/OPERATOR.md`.
- Engine patch (cfg(test)): `client_join` split out of `peer_join`. There is a
  scripted twin of the echo mod, a non-loopback refusal test, and the
  `#[ignore]` live test `live_loopback_echo_mod_and_example_mod_exchange_one_channel`.
  The check_full minimum for ordered_owner is now 52.
- Preflight follow-up: `run_client.sh` builds the test binary first, then runs
  the live test under `bounded.sh` (GNU timeout on the process group,
  `HORIZON_LOOPBACK_TIMEOUT` default 120 s, KILL 5 s later, exit 124 with
  FAIL). `check_bounded.sh` proves this offline with fake commands. Against
  a silent local listener (accepts, never replies) the real run_client.sh
  exited 124 after 22 s with a 20 s limit, and no process was left behind.
  OPERATOR.md now lists the tested prerequisites, how to apply the bundle on
  top of PR 6 (6803cac), and the exact check_full command (`--scratch`).
- Not run: the live test against a NeoForge server. That waits on the owner
  personally accepting the Minecraft EULA in the test server's own dir. Viktor
  never accepts it. **32/100; CANNOT JOIN.** Commit footer:
  `AI-Assisted-By: Viktor`.

--- Prior checkpoint follows ---


# The plug — GOAL.md steps 4 and 5 on scripted peers (local checks; no points)

Continues 6803cac (steps 2+3, upstream draft PR #6, unmerged when this was
written; PR #6 itself sits on PR #5 f0762ee). Adds the minimal public API a
later Horizon mod uses to register one play channel and exchange its
payloads, plus a throwaway scripted proof pair. Production behaviour is
unchanged. See docs/MOD_CHANNEL.md.

- Core (9d85247): `src/plug.rs`, public and dependency-free. `Plug::register`
  / `registrations` / `activate` -> `ActivePlug::receive` / `send`.
  Activation needs `State::Play`, which only the test-profile finish
  produces, so a production build can never activate, send or deliver.
  `tests/mod_channel.rs` (9) is the throwaway `example_mod` against a
  scripted server whose negotiation is transcribed from NeoForge's
  `NetworkComponentNegotiator.negotiate`.
- Engine patch and companion (9955865), all `cfg(test)`: `PlugRoute`,
  `Bridge::play_committed`, one play-loop arm before the generic
  CustomPayload routing, `TestPlugFactory` / `TestPlugRoute` /
  `example_mod`. A scripted mod peer exchanges `example_mod:echo` with the
  test-only mod through the actual `run` entry point and play loop; the
  no-plug run of the same frame is asserted as passthrough framing only.
  Both production finish refusals (`finish_configuration` and the latch
  `modded_play_boundary_not_implemented`) are unchanged.
- Local evidence: docs/validation-mod-channel-local.txt. Rust 1.97.0 on a
  4-CPU/8 GB worker: fresh full `check_full.py` of the exact pin, check.py,
  check_bridge.py, Python unittests, core suite, four mutations each failing
  the new tests. No hosted run of this source yet.

Next: the isolated real-server gate for step 5 (GOAL.md: loopback 21.1.248,
empty world, EULA accepted only by the owner's decision inside that server's
own directory; a stock server has no `example_mod`, so it also needs a
throwaway server-side test mod). Rebase onto the current base reconciles the
`AI-Assisted-By: {AI_NAME}` footer guidance and SHA256SUMS. **32/100;
CANNOT JOIN.** Commit footer: `AI-Assisted-By: Viktor`.

--- Prior checkpoint follows ---


# Test-only play — GOAL.md step 3 (local checks; no points)

Continues aea7f91 (step 2, on top of PR #5 f0762ee, both unmerged when this
was written). Implements GOAL.md step 3 without touching production
behaviour. See docs/TEST_ONLY_PLAY.md.

- Core (e3652b5): `Loader::finish_test_profile_configuration` and
  `State::Play` exist only with the off-by-default `test-profile` feature,
  and only for the stock test-profile loader. Every stock task must be
  checked first. Production `finish_configuration` still always refuses.
- Engine patch and companion: `Profile::with_test_only_play`, the
  continue-to-play branch, `TestPlayFactory` and `stock_script` are all
  `cfg(test)`. The latch `modded_play_boundary_not_implemented` is
  byte-identical, and non-test builds hit `unreachable!` past a successful
  owner finish. `check_full.py` enables the core feature only through a
  client dev-dependency and checks `cargo tree` normal versus dev edges.
- A scripted stock 21.1.248 peer drives the actual `run` entry point over
  TCP through every supported stock task and into the actual play loop:
  `Joined`, a play keepalive answered, then the server's disconnect. Without
  the engine opt-in, or with the production factory, the same peer is
  refused before any acknowledgement.
- Local evidence: docs/validation-test-only-play-local.txt.
  - Rust 1.97.0 on a 4-CPU/8 GB worker.
  - A fresh full `check_full.py` run of the exact pin, plus check.py,
    check_bridge.py, Python unittests and the core suite.
  - Three mutations, each failing the new tests.
  - No hosted run of this source yet.

Next: GOAL.md step 4, the plug. **32/100; CANNOT JOIN.** Commit footer:
`AI-Assisted-By: Viktor`.

--- Prior checkpoint follows ---


# Stock configuration on the test profile — GOAL.md step 2 (local checks; no points)

Continues f0762ee (step 1, PR #5, unmerged when this was written). Implements
GOAL.md step 2 on the test profile without touching production behaviour.

- `provenance/derive_stock_configuration.py` (+ `--check`) derives the stock
  21.1.248 server task order, gates, channel table, modded feature flags (none),
  data maps (none mandatory) and server-config presence from four
  checksum-verified artifacts (sources, userdev, universal, FML loader 4.0.43).
  Record: `provenance/stock-configuration-21.1.248.json`.
- The userdev `ServerConfigurationPacketListenerImpl` patch resolves the
  audit's open ordering question. `checkPacket` is the gate that stops a
  client without the enum channel. Upstream, the common `c:` tasks depend on
  whether the client's `minecraft:register` arrives before pong(0).
- `feature_flags::test_profile::stock_modded_flags()` (sourced empty set) and
  `Loader::new_test_profile_stock_configuration` (enums + flags; config, frozen
  registries and data maps deliberately not offered). Both are behind the
  `test-profile` feature.
- `tests/stock_configuration.rs` (8 tests): a scripted stock server, checked
  against the provenance JSON. For both pong orders, the test profile completes
  every queued stock task in recorded order up to `JoinWorldTask`, where finish
  is still refused. Production stops at the enum `checkPacket`. Non-stock
  servers fail closed at the right task.

See docs/STOCK_CONFIGURATION.md for limits. Next: GOAL.md step 3, a
test-only finish against a scripted peer, still with production refusals in
place. **32/100; CANNOT JOIN.** Commit footer: `AI-Assisted-By: Viktor`.

--- Prior checkpoint follows ---

# Enum inventory for the test profile — GOAL.md step 1 (local checks; no points)

Continues 7a13417 (PR #4 merge). Implements GOAL.md step 1 without touching
production behaviour.

- `provenance/derive_enum_inventory.py` derives the stock 21.1.248 networked
  extensible-enum inventory from the pinned userdev jar's Minecraft patches
  (publisher-verified SHA-256 9278d081…e79a) and proves the NeoForge sources
  add none. Nine classes, all unextended; record, per-patch hashes and wire
  body hash in `provenance/extensible-enum-inventory-21.1.248.json`.
- `extensible_enums::test_profile::stock_inventory()` and
  `Loader::new_test_profile_stock_enums` answer `neoforge:extensible_enum_data`
  from that inventory only, behind the off-by-default `test-profile` feature
  (enabled for this crate's tests via a self dev-dependency). Production
  `Loader::new` still refuses the channel. Both finish refusals stay.
- New `tests/extensible_enums_inventory.rs` (6 tests): exact set and checks,
  provenance bytes/hashes, stock payload acked with empty body and finish still
  refused, server-extended Rarity refused without ack, server-only enum rule,
  baseline pinning and production refusal. Mutating one entry fails 2 tests.
- Local run on Rust 1.97.0 (the hosted toolchain): fmt, 214 tests debug and
  release (208 before), strict Clippy (with and without the feature), docs.
  Evidence: docs/validation-enum-inventory-local.txt. No hosted run of this
  source yet; the Horizon companion is unchanged and does not use the profile.

Next: GOAL.md step 2, the rest of stock configuration in the server order of
docs/configuration-task-audit.md on this test profile (feature flags need a
real inventory the same way), then wire the test profile into the companion
test harness. See docs/EXTENSIBLE_ENUMS.md for limits. **32/100; CANNOT JOIN.**
Commit footer: `AI-Assisted-By: Viktor`.

--- Prior checkpoint follows ---

# Product goal — Horizon client connection and mod plug (documentation only; no points)

Read GOAL.md before this file. It replaces the standing order to keep doing
no-point owner work and to never enter play, including in tests.

The product is a Horizon client that connects to Minecraft 1.21.1 / NeoForge
21.1.248, plus a stable plug later Horizon mods use to talk to the NeoForge
mods already on the server. No helper mod on that server. No Create, Ponder,
or Sable rewrite here. Tests may complete configuration and enter play.
The client a person would run keeps both production finish refusals until
GOAL.md's exit checklist is proven. Next code step is the test-profile enum
inventory from the pinned sources, not another empty opt-in and not another
owner regression. **32/100; CANNOT JOIN.** No merge, force push, or test
against the user's server.

--- Prior checkpoint follows ---

# Enum task — opt-in equality primitive (local checks; no points)

Continues the documentation audit at 7c72b29. Implements the safe next step
named there: `tasks/enums`, without a gate decision.

- `src/extensible_enums.rs` is a bounded `neoforge:extensible_enum_data` /
  `neoforge:extensible_enum_ack` codec and a one-shot equality task.
  Equality follows `CheckExtensibleEnums.handleClientboundPayload`: missing
  versus unextended is not a mismatch, network checks are ignored unless a
  side is extended, and added names are order-sensitive. See
  `docs/EXTENSIBLE_ENUMS.md` and `provenance/extensible-enums.json`.
- `Loader::new_with_extensible_enums` is the only opt-in. An empty map is an
  explicit host assertion, never the default. `Loader::new` still refuses the
  data channel. The companion does not attest an inventory; a new contract
  test refuses a peer setup that selects the pair. Feature-flag opt-in is not
  implied. Both finish refusals stay.
- This is source-audited and synthetic. It does **not** run the pinned Java
  differential harness (`tests/reference` is still query/setup only) and it
  does not earn the `enums` row: there is still no actual host enum scan.
  **32/100; CANNOT JOIN.** No mod rewrites, live tests, merge, force push,
  visibility or schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.

--- Prior checkpoint follows ---

# Configuration task audit (documentation only; no points)

docs/configuration-task-audit.md audits the exact NeoForge 21.1.248 configuration
task graph from the pinned sources artifact. It reconciles every owner
acceptance row with retained actual-route tests and negatives, listing the
undetected ones, and prepares the conditional-barrier milestone without acting
on it.

Key finding: CheckExtensibleEnums always sends `neoforge:extensible_enum_data`
to NEOFORGE-type connections, and this client refuses it as an unsupported task.
So even a loader-only configuration cannot complete. That stays true
independently of the finish gate. The safe next step needs no gate decision: the
`tasks/enums` row (bounded codec, Java differential, explicit-inventory equality
task, off by default). No code, gate, opt-out or tracker status changed.
**32/100; CANNOT JOIN.**

--- Prior checkpoint follows ---

# Owner increment — idle deadline is absolute on the actual route (hosted validation PASSED; no points)

Continues code de99bd3ae2b5d81fe8e8e33920bb763d8ad7da82 (hosted run
46332671196 PASSED) and evidence HEAD 99850ae. It covers the "Idle deadline"
row of the acceptance matrix in docs/ordered-connection-owner.md: a partial
split assembly expires with no further incoming packet, ordinary traffic and
further fragments cannot extend it, and a finished assembly's deadline is
replaced, never inherited, by the next one.

- The new regression is
  `owner_idle_deadline_is_absolute_and_replaced_per_assembly`. It runs the real
  `configure_with_profile` over the pipe and every TCP compression on/off ×
  encryption on/off cell, with five cases: `silent` (nothing after the first
  fragment), `ordinary_traffic` (an answered packet every 50 ms),
  `more_fragments` (middle fragments every 50 ms), `duplicate_first` (refused
  at once as `split fragment ordering`, never a restart) and `replaced` (a
  completed assembly dispatches `c:version` exactly once; the next partial
  assembly then expires a full deadline after ITS own first fragment).
- Timeout cases must end with `split assembly timeout`, never the 10 s
  configuration lifetime and never `required_tasks_pending`, between the
  deadline and the deadline plus 1.2 s (the 100 ms read-timeout wake). The
  bridge never sees a raw fragment.
- Caveat: the test wraps the production `Reassembler` (`src/split.rs`,
  `MAX_ASSEMBLY_MILLIS = 30_000`) in `ScaledReassembly`, which multiplies only
  the clock it is given by 100, so 30 s expire after 300 ms of wall time. The
  deadline arithmetic, marker ordering and poisoning are the production code;
  the 30 s wall-clock value itself is still covered by core tests only.
- No runtime source change was needed: the read-timeout wake
  (`configuration/idle:`), the loop-top poll (`configuration/deadline:`) and
  `OrderedOwner::receive`'s poll already existed. This increment proves them
  end to end.

check.py gained `test_idle_deadline_is_absolute_and_replaced_per_assembly`, for
13 structure tests. Driver minimum: ordered-owner 43 → 44. Negative checks on
the worker are in integration/local-negative-idle-deadline.txt.
- The test FAILS when neither the read-timeout wake nor the loop-top poll calls
  `poll_idle` (only the lifetime then ends the connection).
- It FAILS when the clock restarts on split traffic (the real reassembler
  refuses the non-monotonic clock, `split clock moved backwards`), which is a
  production guard rather than the timeout assertion itself.
- Recorded honestly as NOT detected: removing only `receive`'s `poll_idle`. On
  this route the loop-top poll runs before every receive, so it is redundant
  here.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. The remaining `owner` work is play-dependent and is blocked by the
finish gate, which stays in place without approval: split routing in play (both
directions), play-phase connection-wide accounting and generic prepared jobs
beyond configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46344680011 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46344680011) PASSED at exact source 4a2aa579992cb0854b2159b04a10ffad3da3966a (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 5007592b31f8d08593230b9f0dfadae5394a69b8be29e2dd3770f23f448de15d. Retained integration/hosted-46344680011-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 44 ordered-owner (including owner_idle_deadline_is_absolute_and_replaced_per_assembly ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 13 patch structure tests and full-driver passed. Progress metadata runs 46344680048 (push) and 46344686817 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — terminal cleanup matrix with externally owned sockets (hosted validation PASSED; no points)

Continues code 77ba6dee048cda775002eda515c6ab7c69ca2067 (hosted run
46322056564 PASSED) and evidence HEAD c0a1ab7. It covers the "Terminal cleanup"
row of the acceptance matrix in docs/ordered-connection-owner.md: malformed,
unsupported, admission/dispatch/write, timeout and phase failures revoke grants,
reset Loader/content and close the actual transport, including externally owned
detached sockets, with one terminal cause and no later success or
acknowledgement.

- `ordered_owner_tests::configured_pair_with_external` keeps an externally owned
  clone (`try_clone`) of the client's TCP socket. `run_scripted_case_over` now
  checks it after EVERY TCP case: once the engine fails, the external handle
  must drain at most what the kernel had already queued and then reach
  end-of-stream or an error (never a read timeout), and a write through it must
  be refused. Every existing TCP regression is therefore also an
  external-socket regression.
- The new regression is
  `owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause`. It
  runs the real `configure_with_profile` over every compression on/off ×
  encryption on/off cell for seven failure classes, each with its exact
  terminal cause: unsupported task (`unsupported_test_task`), malformed split
  marker (`split marker`), split under a serverbound-only grant
  (`split_not_negotiated`), reply admission (`reply_split_not_negotiated`),
  bridge-produced raw fragment on the write path (`raw_split_reply`), grant
  revoked mid-assembly (`split_grant_revoked_during_assembly`) and the
  absolute lifetime with a partial assembly (`configuration lifetime
  exceeded`). Each case must fail before the finish (never
  `required_tasks_pending`). The ordinary packet the server sends right after
  the failure must never be dispatched or answered. The bridge must be started
  and reset exactly once and must never see a raw fragment. The epoch must
  leave no Horizon acceptance, and the actual transport, the shared writer and
  the external socket must all be closed. All 28 cases fail promptly (about
  20 ms each; 1.7 s for the lifetime cases).
- Linux keeps a socket's receive queue across `shutdown(Both)`. An external
  clone can therefore still read bytes that were already queued before it sees
  end-of-stream. The harness drains them, bounded, instead of treating them as
  an open transport.

check.py gained `test_terminal_cleanup_matrix_closes_external_socket`, for 12
structure tests. Driver minimum: ordered-owner 42 → 43. Negative checks on the
worker are in integration/local-negative-terminal-cleanup.txt.
- The test FAILS when the transport guard is disabled, and when it shuts down
  only the reader borrow.
- Two mutations are recorded honestly as NOT detected:
  - Removing only the reader shutdown: the writer's `Shutdown::Both` closes the
    same TCP socket.
  - Making `terminate` reset the bridge lazily: `Drop` still resets it exactly
    once before the configure call returns.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. The remaining `owner` work is play-dependent and is blocked by the
finish gate, which stays in place without approval: split routing in play (both
directions), play-phase connection-wide accounting and generic prepared jobs
beyond configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46332671196 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46332671196) PASSED at exact source de99bd3ae2b5d81fe8e8e33920bb763d8ad7da82 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 85819e708889052bd19757942aa096ac86f02a6168667a5b292f215c4c1d19f4. Retained integration/hosted-46332671196-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 43 ordered-owner (including owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 12 patch structure tests and full-driver passed. Progress metadata runs 46332671189 (push) and 46332677019 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — split over TCP compression × encryption matrix (hosted validation PASSED; no points)

Continues code bc7d73d6f469474ffeb798fcdc4658ad274754f6 (hosted run
46317299144 PASSED) and evidence HEAD c6d094f. It covers the transport part of
the "Regression scope" row and the configuration part of the "Serialized
emission" row in the acceptance matrix in docs/ordered-connection-owner.md.
Until now the split regressions ran the real `configure_with_profile` only over
an in-process pipe. Compression, framing and encryption had not been exercised
together with split on the actual route.

- `ordered_owner_tests` now has a `Wire` transport choice (`Pipe` or `Tcp
  { compressed, encrypted }`) and `TCP_MATRIX`, which lists all four
  compression on/off × encryption on/off combinations. `configured_pair_over`
  sets up a real loopback TCP pair with the chosen transforms on both ends
  (compression threshold 8, so every fragment is compressed; AES/CFB8). The
  peer's reads are bounded from its first read, so a mismatch fails instead of
  hanging. `run_scripted_case_over` runs the real `configure_with_profile` over
  that transport. The existing pipe helpers delegate to these with `Wire::Pipe`,
  so the earlier regressions are unchanged.
- The new regression is
  `owner_split_both_directions_over_tcp_compression_encryption_matrix`. For
  every matrix cell, the server grants bidirectional split and sends a
  clientbound original as split fragments. The owner reassembles it and
  dispatches it exactly once. The server then triggers an oversized reply,
  which the owner splits once under the grant. The server reassembles that
  reply with the real compatibility reassembler and checks it is the pinned
  serverbound original, byte for byte. Next, an ordinary packet round-trip
  shows the stream is still in sync after the fragments (no interleaving or
  framing drift). The configuration finish still refuses
  (`required_tasks_pending`) and the transport is closed terminally. The
  bridge sees the originals in order `[neoforge:grant, c:version,
  neoforge:big, c:version]` and never sees a raw fragment.
- Over TCP the first write after the peer closes can still be accepted
  locally. The terminal-transport check therefore retries a bounded number of
  times until the reset refuses a write; it never accepts a mere read timeout.

check.py gained `test_split_runs_on_tcp_compression_encryption_matrix`, for
11 structure tests. Driver minimum: ordered-owner 41 → 42. Negative checks on
the worker (integration/local-negative-tcp-split-matrix.txt) break one thing at
a time: mismatched encryption keys, compression on one side only, and the
owner's split emission. The targeted test FAILS in every case, and the source
is restored afterwards.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: split routing in play (both directions),
play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46322056564 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46322056564) PASSED at exact source 77ba6dee048cda775002eda515c6ab7c69ca2067 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 12595739417c01cbd9cdc7256ad2b1c2db9ed3c1fd87e0f1ca857422994d2b88. Retained integration/hosted-46322056564-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 42 ordered-owner (including owner_split_both_directions_over_tcp_compression_encryption_matrix ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46322056519 (push) and 46322062131 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — negotiated serverbound split emission (hosted validation PASSED; no points)

Continues code 4ef7c006cf281ec31b49091c9297a8812e4eba55 (hosted run
46314215754 PASSED) and evidence HEAD 89a522e. It implements the outbound half
of the "Negotiated authority" row and the configuration part of the
"Exactly-once transforms" and "Atomic admission" rows of the acceptance matrix
in docs/ordered-connection-owner.md. Before this change any reply body over
the 32,767-byte serverbound custom-payload limit was refused, even when the
server had negotiated a serverbound `neoforge:split` channel.

- `early_configuration::Splitting` is a host-supplied serverbound encoder.
  `SplitHandler::splitter()` returns none by default, so inbound-only handlers
  and the default profile (no handler) never split. `SplitGrant::outbound()`
  covers the serverbound and bidirectional grants.
- Batch validation (`Endpoint::validate_batch`) admits an over-limit body only
  while the bridge reports an outbound grant AND the installed handler supplies
  a splitter. Otherwise it fails with `reply_split_not_negotiated`. A batch
  that needs split is bounded at 1 MiB (`MAX_SPLIT_REPLY_BYTES`). A bridge
  reply on `neoforge:split` itself is refused (`raw_split_reply`): only the
  owner produces fragments.
- `OrderedOwner::prepare_outbound` runs at all three runtime emission sites
  (immediate replies, a reassembled original's replies, and completed host
  work), after the epoch's admission fence and before the single awaited
  `emit_reply_batch`. It re-reads the grant, refuses a serverbound grant
  withdrawn earlier in the epoch (`split_grant_revoked`, never reused), and
  encodes each over-limit reply ONCE as the protocol-767 serverbound
  custom-payload original (pinned id from the adapter table, channel, raw
  body). It splits that original ONCE and verifies the fragments: 2..=256,
  each within the body limit, First/Middle/Last markers, and contents that
  concatenate to exactly the original (`invalid_split_encoding`). Any failure
  is terminal and nothing of the batch is written. The fragments are charged
  and written in the batch's order together with the other replies, under one
  fence, budget charge and awaited write.
- The companion (`integration/compat_bridge.rs`) adds `CompatSplitHandler`. It
  installs both directions from the crate's bounded `src/split.rs` codec
  (`Reassembler` and the serverbound `OutboundSplitter`) and is NOT installed
  by default. A serverbound-only registration grants only outbound split.

There are four new actual-runtime regressions in `ordered_owner_tests`. They
run the real `configure_with_profile` against a scripted TCP server; the
server reassembles with the real compatibility reassembler:
`owner_oversized_reply_is_split_once_under_a_negotiated_serverbound_grant`,
`owner_oversized_reply_without_serverbound_grant_refuses_before_any_write`,
`owner_verifies_split_encoding_and_admits_nothing_on_failure` and
`owner_raw_split_replies_and_revoked_serverbound_grant_refuse`. There are two
new companion contract tests:
`serverbound_split_registration_grants_only_outbound_split` and
`companion_split_handler_round_trips_serverbound_originals` (companion 17 →
19). check.py gained `test_outbound_split_is_negotiated_verified_and_atomic`,
for 10 structure tests. Driver minimums: companion 17 → 19, ordered-owner
37 → 41. Negative checks on the worker
(integration/local-negative-outbound-split.txt) undo each mechanism in turn:
the split itself, the grant check, fragment verification, the no-reuse rule
and the raw-reply refusal. The targeted tests FAIL in every case, and the
source is restored afterwards.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: split routing in play (both directions),
play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46317299144 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46317299144) PASSED at exact source bc7d73d6f469474ffeb798fcdc4658ad274754f6 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1f4316bafff79daf97bd18e3496946be82577e182b04d241ca2a55e18e4c4140. Retained integration/hosted-46317299144-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 19 companion / 10 early configuration / 41 ordered-owner (all serverbound split-emission tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 10 patch structure tests and full-driver passed. Progress metadata runs 46317299158 (push) and 46317305634 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — negotiated configuration split authority (hosted validation PASSED; no points)

Continues code e1a768b925ef84d1fb87b133aa32aecd5377638b (hosted run
46311667867 PASSED) and evidence HEAD e90802b. It implements the inbound
configuration part of the "Negotiated authority" row of the acceptance matrix in
docs/ordered-connection-owner.md. Before this change the owner reassembled
`neoforge:split` only when a reassembler was injected at construction. The grant
did not come from the negotiated setup, and nothing could revoke it.

- `early_configuration::SplitGrant` (default `None`) is the per-direction grant
  a bridge reports through `Bridge::split_grant()` (default: no grant).
  `Endpoint::split_grant()` reports no grant once the epoch has failed.
- `SplitHandler` is a real installed handler that produces a fresh
  `Reassembly`. The profile carries it only when the host opts in
  (`Profile::with_split_handler`). The default profile has none, so split stays
  opted out by default and production still builds `OrderedOwner::new(epoch,
  profile, None)`.
- The real owner (`ordered_owner.rs`) syncs the grant before every split
  fragment and after every bridge receive/dispatch. It installs the handler's
  reassembler only when the negotiated grant includes the inbound direction
  AND a handler is installed.
- A split fragment with no installed reassembler refuses before any bridge or
  host effect, with `split_not_negotiated`, `split_handler_not_installed` or
  `split_grant_revoked`.
- When the grant goes away the owner drops the reassembler and marks the
  authority revoked. If a partial assembly exists the epoch fails with
  `split_grant_revoked_during_assembly`. A revoked grant is never reinstalled
  within the epoch, and grants and partial assemblies never cross epochs.
- `poll_idle` returns Ok unless a partial assembly is actually pending, so an
  idle reassembler does not pre-empt the finish diagnostics.
- The companion bridge (`integration/compat_bridge.rs`) reports a grant only
  when the host registered a configuration `neoforge:split` channel AND the
  server's selected setup accepted it, using the registered direction. Default
  registrations give no grant.

There are four new actual-runtime regressions in `ordered_owner_tests`. They
run the real `configure_with_profile` against a scripted TCP server:
`owner_negotiated_split_grant_reassembles_on_the_actual_route`,
`owner_split_without_negotiated_inbound_grant_refuses_before_effects`,
`owner_revoked_split_grant_is_dropped_and_never_reused` and
`owner_split_grant_and_partial_assembly_never_cross_epochs`. One new companion
contract test is
`split_grant_follows_the_selected_setup_of_a_handler_backed_registration`
(isolated companion 18 → 19). check.py gained
`test_split_authority_is_negotiated_and_revocable`, for 9 structure tests.
Driver minimums: companion 16 → 17, ordered-owner 33 → 37. Negative checks on
the worker (integration/local-negative-split-authority.txt) undo each
mechanism in turn: installation from the grant, the direction check, the
pre-bridge refusal, revocation and no-reuse. The targeted tests FAIL in every
case, and the source is restored afterwards. The re-sync just before each
fragment is defence in depth: no test covers asynchronous revocation between
receives.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and earns
no points. Still missing for `owner`: play-phase split routing, the outbound
(serverbound) split grant and emission, play-phase connection-wide accounting
and generic prepared jobs beyond configuration. Profile-retaining reconnect
after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46314215754 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46314215754) PASSED at exact source 4ef7c006cf281ec31b49091c9297a8812e4eba55 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 4df98ea69a6ef6a576bd8a4c4469e4e9f94e58269cc03ac461852c9820f33240. Retained integration/hosted-46314215754-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 17 companion / 10 early configuration / 37 ordered-owner (all four split-authority tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 19; 9 patch structure tests and full-driver passed. Progress metadata runs 46314215815 (push) and 46314220292 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — awaited asynchronous host completion (hosted validation PASSED; no points)

Continues verified code fbe19c86437cf6650c37c074eb95cfd0f10df159 (hosted run
46296587945) and evidence HEAD 6ff6f1a882e337ba5cbc6b54d15dda20d86f8ae4. It
implements the "Awaited completion" row of the acceptance matrix in
docs/ordered-connection-owner.md for configuration epochs. Before this change a
bridge could only answer synchronously from `receive`. Work that needs the host
or main thread had no route: the bridge had to block the network thread or
invent an empty success.

- `early_configuration::HostCompletions` is one epoch's completion sink. The
  owner binds it to the epoch's bridge through `Bridge::bind_host` (default:
  ignore) before any payload. `begin()` returns a `HostTicket`; at most 16 are
  outstanding per epoch (`host_work_limit`), and `begin` after the epoch ended
  refuses with `stale_host_epoch`.
- `HostTicket::complete(Ok(replies))` queues one atomic reply batch.
  `complete(Err(..))` terminates the epoch. Dropping a ticket unsettled (a lost
  or panicking host task) reports `host_work_abandoned`, so the epoch never
  waits forever.
- The real `configure_with_profile` loop drains completed batches every
  iteration (after `poll_idle`, before the next read), in begin order, with no
  further server traffic. Each batch is validated like an immediate reply,
  then fenced (`admission_fence`), charged and written through the same
  awaited `emit_reply_batch` path. Any failure ends the connection with
  `configuration/host: …`. The early read timeout went from 500 ms to 100 ms
  so completions are noticed promptly.
- Immediate replies never overtake host work begun before them (or during the
  same `receive`): while any ticket is outstanding they are parked in the same
  ordered queue.
- FinishConfiguration with outstanding or undelivered host work refuses
  (`pending_host_work`) before `bridge.finish`. It does not wait at finish,
  because the adapter leaves the configuration incarnation when it translates
  the wire finish, so late replies could not be validly fenced.
- On every epoch exit the sink is closed before `bridge.reset`. Undelivered
  results are dropped and later completions return `stale_host_epoch`; nothing
  is replayed into a successor epoch.

Five new actual-runtime regressions are in `ordered_owner_tests`. Each runs the
real `configure_with_profile` against a scripted TCP server:
`owner_awaits_async_host_completion_without_further_traffic`,
`owner_immediate_replies_never_overtake_pending_host_work`,
`owner_finish_refuses_pending_host_work_and_late_completion_is_stale`,
`owner_failed_abandoned_or_invalid_host_work_terminates_before_effects` and
`owner_host_work_is_bounded_and_expires_with_the_epoch`. Negative checks on the
worker (integration/local-negative-host-completion.txt) undo each mechanism in
turn: the loop drain, parking, the `pending_host_work` finish refusal and
closing the sink on drop. The targeted tests FAIL in every case, and the source
is restored afterwards. Driver minimum: ordered-owner 28 → 33. check.py gained
`test_host_completion_is_epoch_owned_and_awaited`, for 8 structure tests.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and
earns no points. Still missing for `owner`: negotiated split grants and
routing, play-phase connection-wide accounting and generic prepared jobs beyond
configuration. Profile-retaining reconnect after transfer stays refused.
**32/100; CANNOT JOIN.** Both finish refusals and the default split/flag
opt-outs remain. No mod rewrites, live tests, merge, force push, visibility or
schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted run 46311667867 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46311667867) PASSED at exact source e1a768b925ef84d1fb87b133aa32aecd5377638b (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 1cf9f9115f650447c1695068d620f142e872cf2ee0bf90ff2a0a94aa02f7ffb2. Retained integration/hosted-46311667867-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 33 ordered-owner (all five host-completion tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); isolated companion 18; 8 patch structure tests and full-driver passed. Progress metadata runs 46311667927 (push) and 46311672745 (PR) also passed.
--- Prior checkpoint follows ---

# Owner increment — connection-wide explicit resource ledger (hosted validation PASSED; no points)

Continues verified code 4f7bfea05574e5d92f9c8676631f812b998f5367 (hosted run
46291405604) and evidence HEAD 54f3b79ec014605fe5286d17ac80cff501f15457. It
closes part of the "connection-wide login/play resource policy" gap in
docs/ordered-connection-owner.md. Before this change, every play
StartConfiguration minted a fresh `ConfigurationBudget`, so a server could reset
the explicit-profile limits by cycling play and configuration. Explicit login
ingress also had no bound.

- `Profile` now carries `ConnectionLimits`. The defaults are 8 configuration
  epochs, 65,536 packets, 256 MiB, 64 login packets and a 60 s login lifetime.
  These are conservative local policy, not negotiated NeoForge limits.
  `Profile::with_connection_limits` accepts only tightening; zero values and
  increases are rejected (`invalid_connection_limits`).
- `run` creates one `ordered_owner::ExplicitConnection { profile, ledger }`
  before the handshake. It is then passed to every `configure_with_profile`
  and `receive_play_with_profile` call for the connection.
- Login: each explicit login packet is charged (`len + 5`) to the ledger before
  it is decoded. The login read loop is bounded by an absolute login deadline,
  and an idle server ends the connection with `connection/login: login lifetime
  exceeded`. The deadline is cleared at LoginFinished.
- Configuration: every epoch (initial and re-entered) is admitted through
  `admit_configuration()` after the re-entry writer barrier and before
  ordering, the owner and the bridge. Its budget is
  `ConfigurationBudget::for_connection`, which debits the epoch and the
  connection ledger both-or-neither. Any refusal (epoch or connection) poisons
  the ledger permanently.
- Play packets are NOT charged by the ledger; they stay under the existing play
  ingress budget. Login egress is not charged separately.

Six new actual-runtime regressions are in `ordered_owner_tests`. They drive
the real `run` over TCP, or the real adapted play/configuration route:
`owner_connection_ledger_bounds_explicit_login_ingress`,
`owner_connection_ledger_login_lifetime_expires_without_traffic`,
`owner_connection_ledger_spans_login_and_configuration` (with a
default-allowance control),
`owner_reentered_epoch_charges_remaining_connection_allowance` (with a spent-0
control), `owner_connection_epoch_limit_refuses_reentry_before_any_bridge` and
`owner_connection_ledger_charges_atomically_with_the_epoch`. Negative checks
on the worker (integration/local-negative-connection-ledger.txt) undo each
mechanism in turn: login charge, epoch admission, a shared ledger (a fresh one
per epoch) and the login deadline. In every case the targeted tests FAIL, and
the source is restored afterwards. Driver minimum: ordered-owner 22 → 28.
check.py gained `test_connection_ledger_spans_login_and_every_epoch`, for 7
structure tests.

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection reaches play, so it is not a joining path and
earns no points. Still missing for `owner`: negotiated split grants and
routing, play-phase connection-wide accounting, awaited async host/main-thread
completion, and generic prepared jobs beyond configuration. Profile-retaining
reconnect after transfer stays refused. **32/100; CANNOT JOIN.** Both finish
refusals and the default split/flag opt-outs remain. No mod rewrites, live
tests, merge, force push, visibility or schedule changes. Commit footer:
`AI-Assisted-By: {AI_NAME)`.
Hosted run 46296587945 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46296587945) PASSED at exact source fbe19c86437cf6650c37c074eb95cfd0f10df159 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub recorded digest 3ec04949f53104abb4052c7ca48cd4b3bd7e60e6aea60184b157228c45249c9c. Retained integration/hosted-46296587945-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 28 ordered-owner (all six ledger tests ok) / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 7 patch structure tests and full-driver passed. Progress metadata runs 46296587938 (push) and 46296595152 (PR) also passed.

--- Prior checkpoint follows ---

# Owner increment — explicit profile survives play re-entry and transfer (hosted validation PASSED; no points)

Continues verified remote HEAD d6afe4e87940013ba555f31d382f6e899692177c (owner
epoch fence, hosted run 46281860634) without replacing newer work. It closes the
"Lifecycle/profile" gap recorded in docs/ordered-connection-owner.md: once a
connection was in play, the engine forgot the explicit NeoForge profile.

- Play `StartConfiguration` called the profile-less `configure(..., None)`
  wrapper and fell back to vanilla configuration behaviour. `run` now passes the
  connection's `early_profile` into `receive_play_with_profile`, and re-entry
  calls `configure_with_profile(..., early_profile)`. The re-entry therefore
  starts ONE fresh owner epoch/bridge, bound to the new adapter incarnation, and
  resets it exactly once on exit. Lifting the finish refusal is not part of this.
- Play `Transfer` used to publish `Event::Transfer`, and that reconnects through
  the ordinary profile-less entry. With an explicit profile it now fails with
  `play/transfer: explicit NeoForge profile must be reselected` before any event
  is published. This matches the configuration-phase transfer refusal. The
  profile-less route still hands the transfer off unchanged.
- `receive_play` survives only as a `#[cfg(test)]` wrapper (profile None) for
  the engine's own tests. The profile-less `configure` wrapper is also
  `#[cfg(test)]` now, since production has no caller left.

Two new actual-runtime regressions in `ordered_owner_tests` drive the real
adapted 1.21.1 play route (`Connection`, adapter, `QueuedWriter`):
`owner_play_reconfiguration_renegotiates_explicit_profile_with_fresh_epoch`
and `owner_play_transfer_requires_profile_reselection`, which also covers the
no-profile control. Negative check on the worker: with the old behaviour
temporarily restored (profile `None`, transfer guard disabled) the transfer test
FAILED and the reconfiguration test hung until the 420 s timeout, so both tests
discriminate. Driver minimum: ordered-owner 20 → 22. check.py gained the
structure test `test_explicit_profile_survives_play_reconfiguration_and_transfer`
(6 structure tests).

This change is defensive. While the configuration finish refusal stays, no
explicit-profile connection can actually reach play, so it is not a joining
path and earns no points. Still missing for `owner`: negotiated split grants
and routing, connection-wide login/play resource policy, awaited async
host/main-thread completion, and generic prepared jobs beyond configuration.
Profile-RETAINING reconnect after transfer is deliberately refused rather than
implemented. **32/100; CANNOT JOIN.** Both finish refusals and default
split/flag opt-outs remain. No mod rewrites, live tests, merge, force-push,
visibility or schedule changes. Commit footer: `AI-Assisted-By: {AI_NAME)`.
Hosted full run 46288014584 on f269c9f FAILED (21/22 ordered-owner; artifact digest sha256:3a24a39268d4be134ebc36c821c4f1876335c635c29f21bdb052e7678c38b909, log in integration/hosted-46288014584-full-check.txt): play StartConfiguration queues ConfigurationAcknowledged asynchronously, so ordering the re-entered epoch could observe the writer still in play. Fix (4f7bfea05574e5d92f9c8676631f812b998f5367): before ordering a re-entered (non-initial) epoch, the engine waits on a QueuedWriter FIFO barrier bounded by the epoch deadline. Local 1-CPU stress (integration/local-stress-play-reentry-barrier.txt): without the barrier 49/50 runs failed, with it 200/200 passed.
Hosted run 46291405604 ("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46291405604) PASSED at exact source 4f7bfea05574e5d92f9c8676631f812b998f5367 (Horizon pin ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded artifact ZIP SHA-256 equals GitHub's recorded digest d34f41827a9dff46a4bacff622f0eafe42732ef41aaa82a70e62899e451b1847. Retained integration/hosted-46291405604-{companion-isolated,core,full-check,full-driver,patch,scope}.txt: 16 companion / 10 early configuration / 22 ordered-owner / 23 protocol-framing / 81 network-filter passed (3 ignored); 35 driver tests; isolated companion 18; 6 patch structure tests and full-driver passed. Progress metadata runs 46291405582 (push) and 46291409499 (PR) also passed.

--- Prior checkpoint follows ---

# Owner increment — owner epoch bound to the adapter incarnation (hosted validation PASSED; no points)

Continues verified remote HEAD b809a6e1c732fbf26868c05de1c0775fa598a2c5 without
replacing newer work. Before this change the runtime owner's Loader epoch
(`ordered_owner::Epoch`, a process counter) and the adapter's phase-incarnation
fence were two separate notions. Reply batches captured a FRESH fence at
admission time, so a reply the old epoch produced would still have been admitted
after a real phase re-entry into a successor configuration of the same
connection. This change binds them together on the actual runtime path:

- `ConnReader::configuration_fence()` captures this exact physical adapter plus
  its current incarnation; `ConfigurationFence::is_current()` checks it under the
  adapter domain; `ConfigurationOrder::admit()` refuses wrong-connection, stale
  (including a re-entered successor) and closed fences before anything is queued.
- `configure_with_profile` binds the owner (`OrderedOwner::bind_adapter`) right
  after `order_configuration`, before any Loader work. `receive`/`dispatch`
  refuse terminally (resetting the bridge) once that incarnation ends, before
  the Loader observes a mixed phase/epoch. `poll_idle` refuses a stale partial
  assembly; with no reassembler it has nothing to expire and leaves the finish
  refusal diagnostic in place. The 1.21.1 adapter switches reading to Play
  when it TRANSLATES a wire finish, while generated packets queued ahead of that
  finish are still being read.
- Every early reply batch and engine keepalive goes through
  `QueuedWriter::send_epoch_batch` under the owner's `admission_fence()`, never a
  fresh capture. Execution still re-checks the same fence in
  `send_configuration_batch`.

Three new actual-runtime regressions in `ordered_owner_tests` use the real
`Connection`/adapter/`QueuedWriter` with REAL wire traffic for the re-entry
(finish read, pinned finish sent, play StartConfiguration read,
ConfigurationAcknowledged sent):
`owner_epoch_fence_refuses_loader_work_after_real_phase_reentry`,
`owner_epoch_reply_batch_cannot_escape_into_successor_incarnation`
(the stale batch emits zero packets; the successor's own fence emits) and
`owner_epoch_fence_refuses_wrong_connection_and_mixed_phase_before_effects`.
Driver minimum: ordered-owner 17 → 20. check.py gained a structure test
showing the bind happens before Loader work and that admission uses the epoch fence.

Local worker validation (exact patch, pinned Horizon ae632edf, Rust 1.97.0, full
`.github/workflows/horizon-full.yml` mirror): core, patch, fetch and full steps
all passed. 16 companion / 10 early configuration / 20 ordered-owner / 23
protocol-framing / 81 network-filter passed (3 ignored). Hosted run 46281860634
("Pinned Horizon full integration", https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46281860634)
PASSED at exact source 6990fa3f3311d60e579863981c17a6b95c75373b (Horizon pin
ae632edf48f6cae3ba52a5c81523ec712488c9cc, clean source status). The downloaded
artifact ZIP SHA-256 equals GitHub's recorded digest
19026baf83e6c72a935056fd49be2e6e9a2c8f621104ac3063e4c61f97d69157. Retained
integration/hosted-46281860634-{companion-isolated,core,full-check,full-driver,
patch,scope}.txt: 16 companion / 10 early configuration / 20 ordered-owner / 23
protocol-framing / 81 network-filter passed (3 ignored); 182 core tests EACH
debug AND release; 35 driver tests; isolated companion 18; patch structure
tests (5, including the owner-epoch ordering test) and full-driver passed.
Progress metadata run 46281860707 also passed.

This is NOT full owner completion and earns no points. Still missing: negotiated
split grants and routing, connection-wide login/play resource policy, awaited
async host/main-thread completion, generic prepared jobs beyond configuration,
and profile-safe reconnect/transfer. **32/100; CANNOT JOIN.** Both finish
refusals and default split/flag opt-outs remain. No mod rewrites, live tests,
merge, force-push, visibility or schedule changes. Commit footer policy is now
`AI-Assisted-By: {AI_NAME)`. Earlier commits keep their published footers; history
is not rewritten.

--- Prior checkpoint follows ---

# Diagnostics increment PASSED its own hosted run — `diagnostics` credited

Continues verified remote HEAD c45155f7f0cb0614be111191926bb6904ee9b5f3 without
replacing newer work. The bounded, non-rendering Component-semantics decoder for
setup-failure NBT plus the explicit phase/channel `DiagnosticContext` now has its
OWN exact-source hosted validation:

- Run 46210216727 ("Pinned Horizon full integration") PASSED at exact source
  c45155f7f0cb0614be111191926bb6904ee9b5f3 (Horizon pin
  ae632edf48f6cae3ba52a5c81523ec712488c9cc). Artifact ZIP SHA-256 equals GitHub's
  recorded digest b24d894477b3d6b48de37c9668645b0f3679f0e41af0aee78448f0888923031d.
  Retained integration/hosted-46210216727-{companion-isolated,core,full-check,
  full-driver,patch,scope}.txt.
- Counted results: 16 companion / 10 early configuration / 17 ordered-owner /
  23 protocol-framing / 81 network-filter passed (3 ignored); 182 core tests EACH
  debug AND release including the 10 new tests/component.rs regressions and 37
  split tests; isolated companion 18; strict Clippy/fmt/warning-denied docs,
  full-driver and patch/reverse stanzas passed.

On that basis the `diagnostics` rubric task moves to **complete** (weight 2):
30/100 → **32/100**. This is NOT full owner completion and removes NO finish gate.
Dispatch, generic prepared jobs/queues, negotiated split grants, connection-wide
resource policy, async host completion and profile-safe reconnect still need
proof. Both finish refusals and default split/flag opt-outs remain.
**32/100; CANNOT JOIN.** Next runtime gate is still `owner`
(docs/ordered-connection-owner.md). No mod rewrites, live tests, merge, force-push,
visibility or schedule changes.

--- Prior checkpoint follows ---

# Diagnostics increment — bounded Component semantics (local checks pass; hosted validation PENDING)

Continues verified remote HEAD 700a092c96ee9ff293833f7c2d21562263ad9b54 without
replacing newer work. Adds a bounded, non-rendering Component decoder for the
already-bounded setup-failure NBT plus an explicit phase/channel diagnostic
context. Nothing is rendered: click/hover events, unknown keys, selectors and
NBT paths stay opaque bounded data and are never executed, resolved or
interpolated.

- src/component.rs: strict local subset of the MC1.21.1 legacy Component
  grammar. Root is a bare string, a nonempty list (siblings) or a content
  compound with exactly one of text/translate/score/selector/keybind/nbt;
  translate keeps key/fallback/with; nbt requires exactly one of
  block/entity/storage; recognized style fields are typed, everything else is
  preserved opaquely. Local depth 64 / node 8192 bounds.
- setup_failure.rs: SetupFailure also carries a BTreeMap<Id, Component> for
  reasons that additionally decode as Components, alongside the retained raw
  NBT; a data-valid but non-Component reason never fails the whole decode.
  Adds DiagnosticContext { phase: Configuration, channel }.
- loader.rs: attaches the EXACT channel a failure arrived on.
- tests/component.rs: ten component/diagnostic regressions; existing
  setup_failure/loader suites retained.

Local: fmt, strict Clippy, warning-denied docs clean; core tests pass debug AND
release; six fixtures, the metadata report and 28 progress tests pass. This adds
NO rubric points: the tracker stays 30/100 and diagnostics remains in_progress
until this exact source (`f2f26a7df18d206847dddcd1e8ce0cf17fb0b36b`) has its OWN
successful hosted run. Do not substitute run46201054442 or any older evidence.
Both finish refusals and default split/flag opt-outs remain. **CANNOT JOIN.**

--- Prior checkpoint follows ---

# Active continuation — shared adapter domain and admission fences (hosted validation PASSED)

Continues verified remote HEAD458ce6fcc552086f9bebd0bfbfd2e58142448201 without replacing newer work.
The patch now gives both Session phase transitions, translation and generated-queue
access one shared transaction domain. Explicit NeoForge configure opts into keeping
that domain through each whole admitted reply batch and real socket write completion.
Queued batches capture physical-adapter + monotonic phase-incarnation fences at
admission, and refuse stale/wrong-connection/unfenced execution. New opaque prepared
originals retain that same fence and use direct framing, not a second translation.
Reconstructed-original phase checks and adaptation share a transaction as well.
Ordinary vanilla/Horizon emission does not acquire the new domain across socket I/O.
Cancellation retains its independent physical closer so blocked emission can unwind.

Five new actual-protocol regressions cover both transitions/queue drains blocked by
the same domain, emission/preparation ordering, re-entry/wrong-connection staleness,
zero-output stale/unfenced/finish batch refusal, and TCP compression/encryption matrix.
Existing policy/bootstrap entry tests now establish real protocol767 configuration
instead of using unadapted memory connections. Driver minima require all17 owner /
22 protocol-framing regressions (previous minima did not require all new a1 tests).
Local patch/reverse/restoration+endpoint9/table1 and Python driver35/metadata28 pass.

The new source's own standard hosted run is now COMPLETE and PASSED:
https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46201054442
at exact source 1b4f96183f2e2150d06af7e1811359039a2a0fa5. Artifact ZIP SHA-256
verified against GitHub's recorded digest:
6f0e2920f47524be097d48f7de0fd591d3d7c25b546edac870adfd3741759e4c. Retained
integration/hosted-46201054442-{companion-isolated,core,full-check,full-driver,
patch,scope}.txt. Counted engine results: 16 companion / 10 early configuration /
17 ordered-owner / 23 protocol-framing / 81 network-filter passed (3 ignored);
core debug+release, strict Clippy/fmt/warning-denied docs, 35 driver tests and
isolated companion passed. Companion-preflight job succeeded.

The first hosted attempt at 01c77f2 (run 46164068763) failed only
`ordered_owner_tests` (16 passed; 1 failed) because the policy peer sent pinned
(26.3) clientbound bytes over a connection adapted to protocol767; above id 9 the
numberings diverge (26.3 inserts post_effects), so the Transfer case mis-decoded
to update_enabled_features and surfaced disconnect.genericReason. The peer now
renumbers via ServerVersion::clientbound_id_down; ids below 10 are unchanged, so
only the Transfer case changed and no engine runtime behavior was modified.

This is substantive central serialization work, NOT full owner completion. Dispatch,
all generic prepared jobs/adapter-generated queues across epochs, negotiated split
grants and routing, connection-wide login/play resource policy, asynchronous host
completion and profile-safe reconnect still need completion/proof. Legacy Vec-returning
preparation/detached framing seams remain caller-serialized and grant no authority.
Both finish refusals and default split/flags opt-outs remain. **30/100; CANNOT JOIN.**
No partial credit, rubric changes, mod rewrites, live tests, merge, force-push,
visibility or schedule changes. Every published commit has required AI attribution.

--- Prior checkpoint follows ---

# Milestone attempt published — full-engine approval/evidence pending

Runtime source: `a1fdf5c83a36f3035b94a12a9477c4cef19d097f`. Local checks rerun at that EXACT SHA pass;
see docs/validation-owner-a1fdf5c-local.md. Full-engine inspection is blocked on
approval to read GitHub workflow runs filtered by that SHA. No hosted run ID or
success is inferred. Local engine build was safely refused by disk preflight.
Do not award points or substitute earlier hosted evidence. **30/100, CANNOT JOIN**.
The following implementation note describes this runtime source; the new commit
above it is documentation/evidence only, not an additional runtime change.

# Milestone attempt — detached cancellation / epoch resource policy (validation pending)

Remote HEAD verified as `74b357d4d17c4715083a1892aa2eb435756748d7` before edits.
Substantive continuation is in the actual Horizon patch, not a synthetic owner:

- Detached reader/writer halves retain a real physical shutdown capability from
  the writer handle already present at detach. Closers share terminal state;
  shutdown revokes buffered reads and new preparations/sends, including empty raw
  operations. `take` leaves an inert placeholder with no old-socket capability.
- Explicit-profile configuration now has a cumulative decoded-ingress + encoded-
  egress policy: 16,384 packets, 64MiB, absolute 120s lifetime, only tighten-able.
  Ordinary packets count; whole batches are charged before publication; write
  waits are capped by remaining lifetime and rechecked afterwards. Actual reader
  loops check the absolute deadline, including per-fill socket timeouts, so an
  incomplete frame/continuous trickle cannot refresh it indefinitely.
- Automatic Transfer on this early path refuses before publishing a profile-less
  reconnect event. The user must explicitly reselect a compatible profile; this
  is safe refusal, NOT implemented NeoForge transfer/reconnect support.
- Ten additional regressions: five actual owner/policy tests, four actual protocol
  tests (including detached TCP compression/encryption matrix), one endpoint
  policy-boundary test. Existing suites retained, no ignore added.

Local pin/patch/reverse/restoration + endpoint9/table1, isolated companion18 and
Python driver35, metadata28, core172 EACH debug/release, strict Clippy/fmt/docs
and six fixtures have passed. Full actual-engine compilation/tests are PENDING for
this new runtime source until its OWN standard hosted run completes. Previous
run46161098482 validates d0c0527 only; do NOT substitute it for this source.

**30/100, zero new criterion points; owner remains incomplete; CANNOT JOIN.**
Still needed: one serialization domain for BOTH adapter transitions and queues,
prepared-original and stale-work epoch fencing; genuine bidirectional negotiated
split grants/routing; connection-wide (including login/play/adapter output) budgets,
awaited asynchronous host effects, complete profile-safe lifecycle/reconnect, and
all remaining task/content/live prerequisites. Low-level infallible detached
framing APIs still require caller serialization; closing a socket is not a peer
acknowledgment. External detached pollers must bound their own external I/O.
A synchronous bridge callback is still a bounded-work contract, not forcibly
preemptible host execution. Both finish refusals and default split/flag opt-outs
remain. No production server tests, mod rewrites, merge, force push, visibility
change or schedules. Use the same draft PR and required AI commit footer.

--- Previous exact-SHA checkpoint follows ---

# Exact-SHA continuation checkpoint — awaited early writes PASSED

- Source commit: `d0c05270057bc69da8082a229dc265f5d4929bdf`.
- Full standard hosted validation: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46161098482 — **SUCCESS**.
- Artifact ZIP SHA-256 verified before reading:
  `6e3c62d48b20e55e6db1d2232665179674ec0a0e4b09ae7d94a29ef98b674060`.
- Retained `integration/hosted-46161098482-{core,full-check,full-driver,scope,patch,companion-isolated}.txt`.
- Actual full pinned patched client + companion typecheck/lock audit pass.
  **16 companion / 9 early configuration / 12 ordered-owner / 14 protocol
  framing / 81 network-filter passed, 3 ignored**. Selected suites only, NOT all
  engine tests; isolated endpoint/companion counts overlap and are not additive.
- Core **172 tests EACH debug/release**, strict Clippy/fmt/warning-denied docs,
  35 integration-driver tests and six synthetic fixtures passed. Metadata push
  run46161103360 passed with28 progress-validator tests + full checksums.
- Warning ledger: five existing upstream horizon-mod-wasm unused functions;
  patched client unnecessary `mut`, unused `at_payload`, epoch field/accessors; test-only unexpected
  `compat_isolated` cfg and unused epoch accessor. These were NOT hidden and do
  not constitute the missing synchronization/epoch implementation.

## Runtime changes earned (not checklist completion)

Preserved merged HEAD647f430 newer owner work after verifying remote HEAD, and
inspected its ACTUAL failed runs first. Fixed obsolete structural assertions and
three stale checksum entries; retained raw failed-job evidence. Full compilation
had never started in those failed runs; old7becb05 was not owner evidence.

The actual early configure route now awaits a bounded queued-worker write_all
completion receipt for Loader batches AND engine replies (keepalive/pong/etc.)
before advancing dispatch. Queue insertion is no longer treated as completion.
No shared writer lock is held while waiting. Timeout, dropped receipt or write
failure closes the physical transport and prevents subsequent queued jobs from
draining. Retirement refuses while an old receipt could still cancel its socket.
Whole-batch admission charges retained inner + outer capacities and overhead,
checks packet count/overflow, and exposes no packets on rejection. Early-path
RAII owns the reader borrow and closes both directions on every early exit,
including missing shared writer and bootstrap/factory failure. It also discards
buffered originals and refuses subsequent reads, even zero-length raw reads.
Bridge reset is immediate and exactly-once on terminate; ordinary traffic polls
the assembly deadline instead of indefinitely postponing an idle-only check.

Eight new adversarial tests exercise actual worker/entry paths, including blocked
pipe completion, timeout, drop cancellation, retirement, peer failure, bounded
admission, missing-writer/old-buffer invalidation, bootstrap closure and TCP compression on/off × encryption on/off.
Two inherited owner tests had inconsistent bridge inputs/reset expectations;
those are fixed, not silently skipped. No production split authority is granted.

### Independent follow-up review and validation ledger

First source `dabf9c5b86e1c92442b1019abbef3b6da51ff4cc` also PASSED full
run46159257282 (11 owner tests). Its own retained six transcripts remain separate;
ZIP SHA256 c94cfb0cdd34814351be40d3e0b36d2edacdaab41d3cc8ce24fdadc042397667.
Post-test review found an uncovered real teardown edge: the first guard could
return before construction if the shared writer was missing, and a closer alone
did not invalidate buffered old-epoch packets. Second source d0c0527 fixes both
with the borrowed-reader RAII/shutdown boundary and an extra actual-entry test.
The top run46161098482 validates that SECOND exact source; do not combine suites
or substitute the first run's result. Evidence-only commits following it change
no compiled source/patch/driver/workflow. The unused-mut warning remains recorded,
not suppressed; it is cosmetic and not a reason to claim phase ownership solved.

## Still incomplete: 30/100, CANNOT JOIN

The owner criterion is now **in_progress**, earns ZERO points, and weights and
acceptance criteria are unchanged. This is a real runtime prerequisite slice,
NOT the complete single ordered connection owner and NOT 50% completion.
Remaining owner work: one serialization domain across BOTH adapter transitions,
prepared originals, adapter-generated queues, stale work and real socket/epoch;
detached-socket closer ownership; profile-safe reconnect/reconfiguration/transfer;
connection-wide traffic/pending budgets and genuine negotiated split grants.
A write_all return is NOT peer receipt, flush or asynchronous host-task completion.
The stack guard intentionally closes even on a future accidental Ok: revisit only
with a separately proven conditional completion/play lifecycle milestone.

Both core/engine finish refusals and default split/flag opt-outs remain. No mod
rewrites, live/production testing, merge, force push, visibility or schedule change.
Next steps: finish the owner above, then split authority/budgets/emission, actual
host configuration tasks, atomic both-way semantic content, isolated exact-version
interop. Do not claim any of those from this successful selected-suite run.

## Local validation/resource reassessment

Exact Rust1.97.0 minimal components and audited upstream sparse HEAD were verified;
no C linker, so local checks use musl + shipped direct linker. All29 audited source
hashes, patch apply/reverse/restoration, four structural assertions, endpoint8 +
table1, isolated companion17 (overlaps endpoint), core172 each debug/release,
strict Clippy/fmt/docs, driver35, metadata28 and fixtures6 pass. A duplicate-copy
disk exhaustion was recovered before successful execution; no repo data was lost.
Full-engine execution is the hosted result above, not a local-build claim. Exact
source unchanged by this following evidence-only commit. Preserve this distinction.

--- Older handoff follows (historical where contradicted above) ---

# Completion tracking checkpoint — 2026-11-28

See [COMPATIBILITY_PROGRESS.md](COMPATIBILITY_PROGRESS.md): initial rubric v1
remains **30% evidence-backed checklist completion**, NOT effort/ETA/coverage or
mod support. Only fully completed weighted criteria earn points; partial work
earns zero. Readiness to begin separate mod rewrites remains **NO**. The fixes in
7becb05 add no compatibility points and do not change production protocol code.

Machine-readable source: `progress/compatibility.json`; regenerate/check with
`python3 progress/report.py` / `python3 progress/report.py --check`. The current
dependency-free metadata suite has **28 tests**. Its lightweight CI is separate
from full-engine CI and cannot prove protocol compatibility.

## Latest exact-SHA hosted validation — SUCCESS

- Full run: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46137932076
- Tested compatibility SHA: `7becb053b2d75f4a8978decbd8ecf94fb9d0dd95`.
- Verified downloaded artifact SHA-256: `51e780c2b15dedfe656528ea6995f067b205b816eccb3d8cc14584146b259f27`.
- Retained `integration/hosted-46137932076-{core,full-check,full-driver,scope}.txt`.
- Full pinned patched client and actual companion typechecks, lock audit and selected engine regressions passed. **16 companion / 9 early configuration / 14 protocol framing / 81 network-filter passed, 3 ignored**; selected tests only.
- **172 core tests EACH debug/release**, including **37 split tests**; strict Clippy, fmt, warning-denied docs, 35 integration-driver tests and six fixtures passed. Metadata push and PR runs also passed with 28 progress tests.
- This commit adds malformed metadata validation, exact-maximum inbound split coverage and portable scratch-path instructions; no production runtime routing changed.

Next substantive runtime work remains the ordered connection owner, specified
in [docs/ordered-connection-owner.md](docs/ordered-connection-owner.md). It covers
both phases/epoch, real ingress and queued output, idle expiry, atomic batch
admission, actual completion, real transport closure and profile-safe reconnect/
reconfiguration. Then prove split authority, task host effects, atomic both-way
semantic content and isolated live interoperability; do not skip to mod rewrites.

Keep default split/flags disabled and both finish refusals. The latest run does
NOT test a NeoForge join or semantic content application. **CANNOT JOIN.** The
previous exact-SHA checkpoint below is historical runtime evidence.

---

# Continue SAME draft PR #1 — outbound milestone fully hosted-tested

## Rules and exact baseline

- Existing PR: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/pull/1
- Branch: `feat/neoforge-21.1.248-early-handshake`. Verify ACTUAL remote HEAD before
  editing AND publishing; preserve newer work. Never merge or force push.
- EVERY new commit footer: `AI-Assisted-By: {AI_NAME)` (replaces the earlier QX footer; never rewrite published history).
- MC1.21.1 / protocol767 / NeoForge21.1.248 only. Horizon pin
  `ae632edf48f6cae3ba52a5c81523ec712488c9cc`. No auto-updated pack assumption.
- Public repository was authorized for standard hosted CI. No visibility changes,
  new schedules or cadence changes without consent. No credentials/game files/
  toolchains/build outputs in Git. No individual mod rewrites.
- Both core AND engine finish refusals MUST remain until genuinely complete and
  proven. Default split and feature-flag opt-ins remain DISABLED. CANNOT JOIN.

## Latest executed hosted evidence (authoritative)

SUCCESS: https://github.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/46087704109
Tested SHA: `fb0294b4976bd78d4ee4cbfce44a6f049e0a4307`.
Artifact SHA256: `357207d45ab75c4e2cf94485f31f661915498617bb9fc51db73e570ed3670f5f`.
Verified downloaded ZIP bytes against GitHub's artifact digest before extraction.
Retained integration/hosted-46087704109-{core,full-check,full-driver,scope}.txt.

- Full patched actual client compiles before/after actual companion wiring.
  Exact upstream graph retained; only dependency-free local core is added.
  Complete source pin: 12,354 blobs, zero missing; 29 audit hashes verified.
- **16 companion / 9 early configuration / 14 protocol / 81 network-filter
  passed, 3 ignored.** Selected suites, NOT all upstream tests. Ignored tests
  are not passes; isolated contracts overlap and must not be summed again.
- **171 core tests EACH debug/release**, including all36 split tests. Strict
  Clippy, fmt, warning-denied docs, 35 Python and six synthetic fixtures passed.
- Eight new actual protocol preparation tests passed, including unchanged queues/
  phases/counters/cipher, malformed bodies, pure finish refusal and detach.
- Both new actual companion TCP tests passed: real preparation -> core splitter ->
  actual envelope/socket framing -> actual serverbound codec -> reassembly in all
  four compression/encryption combinations; real Loader reply stays unsplit and
  finish still refuses. These synthetic sockets are NOT a NeoForge join.
- Five upstream horizon-mod-wasm unused-function warnings remain, not hidden.

This final checkpoint changes ONLY evidence/handoff/docs/checksums. It does NOT
change compiled source, test source, patch, driver or workflow from the tested SHA.
By explicit workflow path exclusions it should not trigger another expensive
full build. Keep the tested SHA distinct from newer documentation-only HEAD.

## Substantive implementation completed this run

1. Inspected actual prior runs first. Retained full SUCCESS46084373021 for SHA
   7d053a65902af967c053ab65c32c6d59c058d444 (14/9/6/81, core153 each).
2. Fixed actual outbound77e9cb5 run46085995030 rustfmt failures in isolated commit
   35649b888233a0a4713d9b6ffb434ddc3b6e2d8c, retaining failure text.
3. Added actual protocol ConnWriter::prepare_serverbound_configuration in the
   existing six-file patch. Uses actual codec + existing shared exact-version ID
   mapping for opaque payload/keepalive/pong/known-packs only; both config phases,
   real exact adapter and network transport required. Rejects finish/content,
   recursion and reserved channels. No Session/cipher/counters/queue/socket effect.
   This is a pure preparation boundary, NOT production split integration.
4. Added eight actual protocol and two actual companion TCP regressions, plus
   fallible inbound reassembly growth and five core boundary/lifecycle regressions.
   Independent static audit found no additional demonstrated code bug.
5. Real rustfmt diagnostics for new core tests were repaired in testedfb0294b.
   Fast preflight now catches formatting before native/full-source/build inputs.
   Hosted text/integration Markdown changes no longer start a whole full build;
   source/tests/patch/driver/workflow changes still do.

See docs/horizon-split-outbound-seam.md, docs/horizon-split-seam.md, docs/SPLIT.md.
The latter's earlier pending sections are historical; top exact-SHA block wins.

## Honest intermediate run ledger

- 46085995030 (77e9cb5): FAILED on two formatting differences; no outbound Rust
  execution inferred. Actual core failure text and scope retained.
- 46087222005 (35649b8): **CANCELLED intentionally** after core166 each/31split,
  strict checks, isolated/provenance passed, once the substantive SHA was queued.
  Avoided redundant full-engine compilation; partial full-check retained and NOT
  called passing engine evidence. Its own core/scope/driver text retained.
- 46087488085 (6acc9dc): FAILED fast fmt prerequisite on three new-test differences;
  full job SKIPPED before large inputs. Exact diagnostic excerpt retained.
- 46087704109 (fb0294b): completed full SUCCESS; authoritative counts above.

## Next substantive work, in dependency order

FIRST verify remote HEAD, read AGENTS.md and this checkpoint, inspect newest
actual Actions run/jobs/logs by tested SHA, and fix genuine failures with text
evidence. Never infer a new SHA's success from older runs. Preserve coherent
commits and refresh this handoff BEFORE long/expensive operations.

1. Establish one real ordered connection owner across BOTH adapter phases, socket
   ingress, prepared outbound originals and queued writes. Phase snapshots are
   not synchronization. Preparation can accept detached NETWORK writers but
   cannot attest a live socket or epoch; externally owned sockets need a closer.
2. Prove negotiated bidirectional split channel authority; do not treat a
   registration list, decoder/preparer success or transport threshold as authority.
   Add production ingress/outbound only under that owner and genuine authority.
3. Enforce assembly deadlines from an IDLE timer, whole-connection traffic and
   pending budgets, atomic whole-batch admission, serialized envelope output, and
   awaited real dispatch/write completion. Close/reset transport AND Loader on
   failures; no invented ack/finish. Existing QueuedWriter already has a16MiB
   ordinary byte-channel budget, but does NOT provide these split guarantees.
4. Complete remaining required configuration tasks with actual enforced host
   behavior. No placeholders/silent ignores. Read docs/horizon-host-inventory-audit.md:
   enabled names, peer/world flags, a pack hash or an invented empty set are NOT
   an implemented-feature inventory. Genuine host-owned capability/profile
   evidence tied to implementation lifetime is still absent; keep opt-in off.
5. Atomic BOTH-WAY SEMANTIC registry/content application across real packet paths,
   not numeric IDs alone. Reuse completed Java differential research; split Java
   codec/transport interoperability remains distinct from existing query/setup.
6. Only after prerequisites, isolated exact NeoForge21.1.248, then minimal fixture
   mod. No production-first tests. UI/live join still never tested.

## Resource and handoff discipline

Local disk was1GiB; no full upstream/compiler/dependency downloads attempted.
Reuse standard hosted full workflow; preserve disk reservations. Small source
retrievals must match exact-pin hashes. No local compiler is available. New
Rust execution in this run occurred on hosted CI, not the local Python checks.
Maintain SHA256SUMS for changed files. Keep branch fast-forward and reviewable.
Allocator-failure injection remains untested despite fallible split reservations.

Earlier detailed chronological checkpoints are archived at
[docs/continuation-history-2026-11-28.md](docs/continuation-history-2026-11-28.md); historical reference only, not required current truth.
AGENTS.md retains original policy/read-order and historical design material.
