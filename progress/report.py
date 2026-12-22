#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Validate an evidence-backed rubric and deterministically render its report.

Offline metadata checks only: does not verify test truth, execute protocol code,
fetch a CI result, grant runtime authority or authorize configuration completion.
"""
import argparse
from datetime import date
import json
from pathlib import Path, PurePosixPath
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / 'progress/compatibility.json'
REPORT = ROOT / 'COMPATIBILITY_PROGRESS.md'
STATUSES = {'complete', 'in_progress', 'blocked', 'not_started'}
BASELINE = {'minecraft': '1.21.1', 'protocol': 767, 'neoforge': '21.1.248',
            'horizon': 'ae632edf48f6cae3ba52a5c81523ec712488c9cc'}
REQUIRED_GATES = {'owner', 'split-authority', 'transport-runtime', 'task-order',
                  'content-transaction', 'baseline-join', 'fixture-join',
                  'live-lifecycle', 'finish-proof', 'scope-review'}
SHA = re.compile(r'[0-9a-f]{40}\Z')
IDENTIFIER = re.compile(r'[a-z][a-z0-9-]*\Z')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def nonempty(value):
    return isinstance(value, str) and bool(value.strip()) and '\n' not in value


def evidence_path(value, root):
    require(nonempty(value), 'evidence path must be a nonempty single line')
    p = PurePosixPath(value)
    require(not p.is_absolute() and '..' not in p.parts and '\\' not in value,
            'evidence path must be repository-relative')
    resolved = (root / value).resolve()
    require(resolved.is_relative_to(root.resolve()) and resolved.is_file(),
            f'missing or escaping evidence: {value}')


def validate(data, root=ROOT):
    require(isinstance(data, dict), 'metadata root must be an object')
    require(type(data.get('schema_version')) is int and data['schema_version'] == 1,
            'unsupported schema_version')
    require(type(data.get('rubric_version')) is int and data['rubric_version'] >= 1,
            'rubric_version must be positive')
    require(data.get('baseline') == BASELINE, 'baseline must match exact pinned target')
    require(nonempty(data.get('updated')), 'updated date required')
    date.fromisoformat(data['updated'])
    run = data.get('last_engine_validation', {})
    require(isinstance(run, dict), 'last_engine_validation must be an object')
    require(bool(SHA.fullmatch(str(run.get('tested_sha', '')))), 'invalid tested SHA')
    require(bool(re.fullmatch(
        r'https://github\.com/horizon-rust-mod-rewrites/horizon-neoforge-compat/actions/runs/[0-9]+',
        str(run.get('run_url', '')))), 'invalid exact-engine run URL')
    evidence_path(run.get('retained_evidence'), root)
    sections = data.get('sections')
    require(isinstance(sections, list) and sections, 'sections must be nonempty')
    tasks = {}
    section_ids = set()
    for section in sections:
        require(isinstance(section, dict), 'section must be an object')
        sid = section.get('id', '')
        require(isinstance(sid, str) and bool(IDENTIFIER.fullmatch(sid)) and sid not in section_ids,
                'duplicate or invalid section ID')
        section_ids.add(sid)
        require(nonempty(section.get('title')), 'section title required')
        require(isinstance(section.get('tasks'), list) and section['tasks'], 'empty section')
        for task in section['tasks']:
            require(isinstance(task, dict), 'task must be an object')
            tid = task.get('id', '')
            require(isinstance(tid, str) and bool(IDENTIFIER.fullmatch(tid)) and tid not in tasks,
                    'duplicate or invalid task ID')
            tasks[tid] = task
            require(nonempty(task.get('title')) and nonempty(task.get('acceptance')),
                    f'{tid}: title and acceptance required')
            require(type(task.get('weight')) is int and 0 < task['weight'] <= 100,
                    f'{tid}: weight must be positive integer')
            require(task.get('status') in STATUSES, f'{tid}: invalid status')
            deps = task.get('depends_on')
            require(isinstance(deps, list) and all(isinstance(x, str) for x in deps)
                    and len(set(deps)) == len(deps), f'{tid}: invalid dependencies')
            evidence = task.get('evidence')
            require(isinstance(evidence, list), f'{tid}: evidence list required')
            require(task['status'] != 'complete' or bool(evidence),
                    f'{tid}: complete task requires retained evidence')
            for item in evidence:
                require(isinstance(item, dict), f'{tid}: evidence entry must be an object')
                evidence_path(item.get('path'), root)
                require(bool(SHA.fullmatch(str(item.get('checkpoint_sha', '')))),
                        f'{tid}: invalid evidence checkpoint SHA')
    require(sum(t['weight'] for t in tasks.values()) == 100, 'weights must total exactly 100')
    require(REQUIRED_GATES <= tasks.keys(), 'missing mandatory readiness gates')
    for tid, task in tasks.items():
        for dep in task['depends_on']:
            require(dep in tasks and dep != tid, f'{tid}: unknown/self dependency')
            require(task['status'] != 'complete' or tasks[dep]['status'] == 'complete',
                    f'{tid}: completed task has incomplete prerequisite {dep}')
    visiting, visited = set(), set()

    def visit(tid):
        require(tid not in visiting, 'dependency cycle')
        if tid in visited:
            return
        visiting.add(tid)
        for dep in tasks[tid]['depends_on']:
            visit(dep)
        visiting.remove(tid)
        visited.add(tid)

    for tid in tasks:
        visit(tid)
    return tasks


def score(tasks):
    return sum(t['weight'] for t in tasks.values() if t['status'] == 'complete')


def render(data, root=ROOT):
    tasks = validate(data, root)
    earned = score(tasks)
    ready = all(t['status'] == 'complete' for t in tasks.values())
    run = data['last_engine_validation']
    lines = [
        '# Compatibility layer completion tracker', '',
        f'**Evidence-backed checklist completion: {earned}% ({earned}/100 points).**', '',
        f'**Ready to begin individual mod rewrites: {"YES — subject to evidence review" if ready else "NO"}.**', '',
        f'Updated: {data["updated"]}. Rubric: v{data["rubric_version"]}.', '',
        '## What this percentage means', '',
        '- A conservative, human-weighted acceptance checklist, NOT measured engineering effort, elapsed time, ETA, test coverage or percentage of mods supported.',
        '- Only fully evidenced **complete** rows earn their fixed points. Partial/in-progress/blocked rows earn zero. Tracker/documentation work itself earns no points.',
        '- The denominator is the full reusable baseline layer, including semantic content and isolated live proof, not just negotiation. Scope: MC **1.21.1**, protocol **767**, NeoForge **21.1.248** only.',
        '- 100% means ready to BEGIN separate mod rewrites against the documented supported contract; it does not implement or guarantee support for roughly 70 mods or every NeoForge API.',
        '- New requirements must be added, not hidden as exclusions to reach 100%. Rebalance weights to 100 with a rubric-version bump and explain the change in the ledger; percentages across rubric versions are not directly comparable.',
        '- A green metadata check validates arithmetic, evidence-file presence and prerequisite consistency only. Humans must review evidence truth, scope and freshness; older passing SHAs do not validate newer code.', '',
        '## Latest executed engine checkpoint', '',
        f'- Tested source SHA: `{run["tested_sha"]}`; distinct from newer tracking/docs commits.',
        f'- [Successful hosted run]({run["run_url"]}); [retained selected-engine evidence]({run["retained_evidence"]}).',
        '- See the exact checkpoint evidence for executed suites and counts. Retained bounded log tails are labelled as such, not complete artifacts. Selected engine suites are not all upstream tests; overlapping isolated tests are not additional coverage.',
        (f'- **Current runtime: {"PROVEN 21.1.248 GATE & REWRITE-READY" if ready else "PROVEN 21.1.248 GATE — NOT REWRITE-READY"} ({earned}/100).** '
         'Production play entry is gated strictly behind all 4 baseline stock host modules, `evaluate_task_graph`, and explicit `Profile::with_verified_play_gate()`; bare `Loader::finish_configuration()` and unverified profiles still unconditionally refuse (`modded_play_boundary_not_implemented`). Default split/feature-flag opt-ins remain disabled. '
         + ('Step 30 complete: reusable adapter contract (`src/adapter.rs`), minimal example (`examples/minimal_adapter.rs`), release reproduction guide (`docs/RELEASE_REPRO.md`), and readiness review (`docs/SCOPE_AND_READINESS_REVIEW.md`) are complete (non-blocking Issue #50 retained-log refresh caveat noted).'
            if ready else
            'Rewrite-readiness checklist is incomplete; do not begin separate mod rewrites until all 100/100 rows are complete and reviewed.')), '',
        '## Milestone percentages', '',
        '| Milestone | Earned / allocated points | Completion |',
        '| --- | ---: | ---: |',
    ]
    for section in data['sections']:
        total = sum(t['weight'] for t in section['tasks'])
        done = score({t['id']: t for t in section['tasks']})
        lines.append(f'| {section["title"]} | {done} / {total} | {done / total * 100:.1f}% |')
    lines += ['', '## Acceptance checklist', '',
              'Evidence checkpoint SHAs identify where the referenced record/source was reviewed, not necessarily the original execution SHA. Read each retained transcript for what actually ran. Source/test files support inspection but do not by themselves prove execution.', '']
    def cell(text):
        return text.replace('|', '&#124;')
    for section in data['sections']:
        lines += [f'### {section["title"]}', '',
                  '| ID / deliverable | Points | Status | Acceptance / retained evidence |',
                  '| --- | ---: | --- | --- |']
        for t in section['tasks']:
            refs = '; '.join(f'[{e["path"]}]({e["path"]}) (checkpoint `{e["checkpoint_sha"][:7]}`)' for e in t['evidence'])
            dep = ' Prerequisites: ' + ', '.join(f'`{d}`' for d in t['depends_on']) + '.' if t['depends_on'] else ''
            lines.append(f'| `{t["id"]}` — {cell(t["title"])} | {t["weight"]} | {t["status"].replace("_", " ")} | {cell(t["acceptance"])}{dep}' + (f' Evidence: {refs}' if refs else ' No completion evidence yet.') + ' |')
        lines.append('')
    lines += [
        '## Immediate next implementation gate', '',
        ('All 30 checklist steps are complete (**100/100**). Separate Rust mod-rewrite crates may now begin against the pinned Minecraft **1.21.1** / protocol **767** / NeoForge **21.1.248** contract (`src/adapter.rs`, `docs/ADAPTER_API.md`, `docs/SCOPE_AND_READINESS_REVIEW.md`), subject to per-mod source, license, and version review. Do not merge individual mod rewrites into this base repository, and do not weaken the production finish gate or default opt-outs.' if ready else 'Read [GOAL.md](GOAL.md) first. It replaces "implement `owner` next" and the older instruction not to enter play in tests. The product is a Horizon client connection to NeoForge 21.1.248 plus a stable plug for later Horizon mods. Do not start another no-point owner increment. Production finish refusals stay until that file\'s exit checklist is proven. Tests may enter play. **Current runtime: CANNOT JOIN.**'), '',
        '## Updating this tracker', '',
        '1. Edit `progress/compatibility.json`; attach retained repository-relative evidence and its reviewed checkpoint SHA. Complete prerequisites first. Regressions must downgrade affected rows and any dependent completed rows.',
        '2. Record the exact tested source SHA in every new execution record. Keep implementation, tests, CI results and live-server proof distinct. Update `last_engine_validation` only after inspecting that exact run.',
        '3. Run `python3 progress/report.py` then `python3 progress/report.py --check` and `python3 -m unittest discover -s progress -p "test_*.py" -v`.',
        '4. Update the change ledger and NEXT_AGENT.md; refresh SHA256SUMS. Use the same draft PR with the required AI attribution footer.',
        '5. Before reporting 100%, review ALL acceptance criteria and final exact-source runtime/live evidence. This file never grants Loader authority or toggles a finish gate.', '',
        '## Change ledger', '',
        '- 2026-12-22, rubric v1: `adapter-api` (1), `fixture-example` (1), `release-repro` (1), and `scope-review` (1) move to complete (GOAL Step 30, No server; base checkpoint `17f244f2953855f9926aba1868ed3faaafeeef82`). Added `src/adapter.rs` (`ADAPTER_CONTRACT_VERSION = 1`, `BaselineConstraints`, `ContentSurface`, `ModAdapter`, `AdapterFactory`, `AdapterBuilder`, `ActiveAdapterHost`, configuration + play routing, async `CompletionBarrierId` draining before verified `enter_play`, per-channel/reply/barrier/diagnostic budgets, sanitized diagnostics, and fail-closed `ResetReason` hooks), `tests/adapter_api.rs` (`7/7` debug & release), `examples/minimal_adapter.rs` + `tests/fixture_example.rs` (`2/2` debug & release, runnable offline minimal item-table + play round-trip fixture without claiming any real mod rewritten), and Step 30 docs (`docs/ADAPTER_API.md`, `docs/FIXTURE_EXAMPLE.md`, `docs/RELEASE_REPRO.md`, `docs/SCOPE_AND_READINESS_REVIEW.md`, explicitly noting non-blocking Issue #50 retained-log caveat and Issue #36 refactor). `Readiness to BEGIN separate mod rewrites` reaches 4/4 (100.0%). **96% → 100% complete.** Ready to begin individual mod rewrites: **YES — subject to evidence review** (no universal 70-mod claim; separate crates with per-mod source/license/version review; production finish gate and default opt-outs intact).', '',
        '- 2026-12-21, rubric v1: `finish-proof` (2) moves to complete after replacing unconditional production finish refusal with proven 21.1.248 gating (`Negotiation::commit_play`, crate-private `Loader::commit_play_after_verified_task_graph`, 4-task + `evaluate_task_graph` check in `ConfigurationTaskRunner::finish_configuration` / `finish_configuration_and_activate_plug`, production `PlugRoute` / `ProductionPlugRoute`, and explicit `Profile::with_verified_play_gate()` with non-zero `pack_sha256`; bare `Loader::finish_configuration()` and unverified `Profile::neoforge` still refuse unconditionally) and rerunning all selected suites, TCP matrix, and live proofs on the exact Step 29 source (base commit `e232a57669050cde6656ee22470c973ed64408d2`; retained evidence: `docs/validation-finish-proof-live.md`, `integration/live-finish-proof-21.1.248.txt`). `live_step29_production_baseline_join_and_content` (10.01s, stock NeoForge 21.1.248, `network-compression-threshold=256`, `HORIZON_WORLD_EXPECT=content`, no `with_test_only_play`), `live_step29_production_fixture_join_echo_and_content` (4.07s, unmodified `tests/loopback/echo_mod`, `ProductionPlugRoute`, `passthrough_echo=0`, `HORIZON_LOOPBACK_ECHO ok`), and all 5 Step 28 `live_lifecycle_*` proofs passed (`java_after=0`). `tests/task_order.rs` `33/33`, `check.py` `19/19`, `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (14 ignored), `launcher_runtime_tests` `7/7`, TCP compression×encryption matrix `4/4`. `Isolated live interoperability and completion proof` reaches 10/10 (100.0%) and unblocks `adapter-api` and `release-repro` to `not_started`. **94% → 96% complete.** Ready to begin individual mod rewrites remains **NO** until Step 30 completes. Next: GOAL Step 30 (rewrite readiness).', '',
        '- 2026-12-21, rubric v1: `live-lifecycle` (2) moves to complete after passing all five isolated live lifecycle proofs against exact stock NeoForge 21.1.248 / MC 1.21.1 / protocol 767 / FML 4.0.43 / Temurin JDK 21.0.13.1+2-LTS / Rust 1.97.0 / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with `network-compression-threshold=256` (base commit `4a85c7df709cd6962ec63f4d5a9300ae617a49f1`; retained evidence: `docs/validation-live-lifecycle.md`, `integration/live-lifecycle-21.1.248.txt`). Proof 1 (`live_lifecycle_task_timeout_against_real_server`, 1.43s) stalled server→client bytes and confirmed clean `configuration_task_timeout` at 1254 ms followed by clean direct recovery (`joined=true`, `decode_errors=0`). Proof 2 (`live_lifecycle_malformed_payload_against_real_server`, 0.18s) injected a malformed pre-setup compressed-under-threshold `neoforge:extensible_enum_data` frame (`[0x80]`) and confirmed fail-closed termination (`compatibility_payload_rejected`). Proof 3 (`live_lifecycle_unsupported_and_mismatch_against_real_server`, 0.23s) confirmed fail-closed rejection on both a locally extended enum inventory mismatch and an unsupported required mod channel (`neoforge:modded_network_setup_failed`). Proof 4 (`live_lifecycle_mid_write_failure_against_real_server`, 0.33s) dropped both TCP halves while sending outbound play packets and confirmed prompt cleanup. Proof 5 (`live_lifecycle_clean_reconnect_with_compression_against_real_server`, 0.28s) verified `epoch=1` → `reconnect_now()` → `epoch=2` with `network-compression-threshold=256`, 9 chunks, `/list`, 0 unknown IDs, and 0 decode errors. All 4 TCP compression×encryption matrix tests in `horizon-client-lib` and `check.py` `19/19` passed; clean teardown (`java_after=0`). `Isolated live interoperability and completion proof` reaches 8/10 (80.0%) and unblocks `finish-proof` to `not_started`. **92% → 94% complete.** Both production finish refusals and default opt-outs remain intact. Next: GOAL Step 29 (`finish-proof`, Server. Strong. Alone.).', '',
        '- 2026-12-21, rubric v1: `fixture-join` (3) moves to complete after passing all three isolated live proofs against exact NeoForge 21.1.248 / MC 1.21.1 / protocol 767 / FML 4.0.43 / Temurin JDK 21.0.13.1+2-LTS / Rust 1.97.0 / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` with unmodified `tests/loopback/echo_mod` (`horizon-loopback-echo-0.0.0.jar`, reproducible SHA-256 `d7f4bb8a558c1a8ee1ea2c47ac66702e530eb95851689e60b93ddebab00aa2dc`; base commit `009683d47a37418c33b5292b72ca512796fc1f2a`; retained evidence: `docs/validation-fixture-join-live.md`, `integration/live-fixture-join-21.1.248.txt`). Proof A (`live_fixture_production_configuration_and_finish_refusal`, 0.23s) completed all 4 real stock configuration tasks (`neoforge-server.toml` applied) while offering `example_mod:echo` and verified production finish refusal (`joined=false`, `reconnecting=false`, `mod_seen=0`). Proof B (`live_fixture_join_full_config_and_echo_round_trip`, 0.25s) activated `example_mod::plug` only after `finish_test_profile_and_activate_plug` and `Bridge::play_committed`, delivered `Echo(1, "ping")` strictly via the plug (`passthrough_echo=0`, `decode_errors=0`), and received server disconnect `"horizon loopback echo ok"` after validating `Echo(2, "pong:ping")`. Proof C (`live_fixture_bidirectional_content_round_trip_with_mod_loaded`, 4.07s) verified full `HORIZON_WORLD_EXPECT=content` (9 chunks, superflat column, `gold_block`, `pig`, `3× crafting_table`, `player.sneaking_speed=0.45`, pruned command tree, `/list`, 0 decode errors, 0 unknown IDs), sent outbound `SetCarriedItem { slot: 1 }`, and sent deferred `Echo(2, "pong:ping")` via `TestPlugRoute::send` (`HORIZON_LOOPBACK_ECHO ok counter=2 text=pong:ping`). `neoforge_compat_bridge::tests::` `41/41`, `early_configuration` `17/17`, `ordered_owner_tests` `74/74` (7 ignored), `launcher_runtime_tests` `7/7`, `tests/task_order.rs` `33/33`, `check.py` `19/19`. `Isolated live interoperability and completion proof` reaches 6/10 (60.0%); `live-lifecycle` remains `not_started` and `finish-proof` remains `blocked`. **89% → 92% complete.** Both production finish refusals and default opt-outs remain intact. Next: GOAL Step 28 (`live-lifecycle`, Server. Strong. Alone.).', '',
        '- 2026-12-21, rubric v1: `baseline-join` (3) moves to complete after passing both isolated live proofs against exact stock NeoForge 21.1.248 / MC 1.21.1 / protocol 767 / FML 4.0.43 / Temurin JDK 21.0.13.1+2-LTS / Rust 1.97.0 / Horizon pin `ae632edf48f6cae3ba52a5c81523ec712488c9cc` (base commit `b992e433af89a135047b4519c910f3b059d90c19`; retained evidence: `docs/validation-baseline-join-live.md`, `integration/live-baseline-join-21.1.248.txt`). Proof A (`live_baseline_production_configuration_and_finish_refusal`, 0.18s) completed all 4 real stock configuration tasks (`neoforge:sync_config` applying `neoforge-server.toml`, `neoforge:registry_data_map_negotiation`, `neoforge:check_extensible_enums`, `neoforge:check_feature_flags`) via `BaselineStockFactory`/`ConfigurationTaskRunner` and verified production finish refusal (`joined=false`, `reconnecting=false`). Proof B (`live_baseline_join_full_config_and_representative_play`, 35.00s) stayed connected past 2 keepalives with 0 decode errors, 0 unknown IDs, 9 chunks, pruned command tree, `/list`, and full `HORIZON_WORLD_EXPECT=content` verification. Found and fixed live play-phase Dinnerbone `minecraft:register`/`minecraft:unregister` control handling (`ExplicitConnection::handle_play_channel_control` + `net.rs` arm, revoking play split on `minecraft:unregister neoforge:split`). `neoforge_compat_bridge::tests::` `39/39`, `ordered_owner_tests` `73/73` (4 ignored), `check.py` `19/19`, Python integration `41/41`. `Isolated live interoperability and completion proof` reaches 3/10 (30.0%) and unblocks `fixture-join` and `live-lifecycle` to `not_started`. **86% → 89% complete.** Both production finish refusals and default opt-outs remain intact. Next: GOAL Step 27 (`fixture-join`, Server. Strong. Alone.), then Step 28 (`live-lifecycle`, Server. Strong. Alone.).', '',
        '- 2026-12-21, rubric v1: `launcher` (2) moves to complete after verifying successful exact-source hosted run 50815126506 (`24a8c444eeb23c92cd5c6e78b07d34b74177a1b0`, PR #41 merge of `feat/step25-launcher`, artifact digest verified against GitHub: `sha256:0705c1f311d573d8690446f4043a66e694e1a9390c67676dc9256e2ea14718ab`). Both jobs (`companion-preflight` 24s, `full-integration` 17m24s) and all core/full-integration suites passed (`src/lib.rs` 8/8, `tests/launcher.rs` 17/17, `tests/cli.rs` 4/4, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `tests/stock_configuration.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17 in both debug and release; `43` isolated companion / `37` bridge / `17` early-config / `73` ordered-owner [2 live ignored] / `7` launcher-runtime / `11` reconnect / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `19` patch structure tests; 41 Python integration tests). `Actual engine validation and usable integration` reaches 8/8 (100.0%) and unblocks `baseline-join` to `not_started`. **84% → 86% complete.** No production finish gate removed, default split/flag/enum/transfer opt-outs remain disabled, and no Minecraft server started. Next: GOAL Step 26 (`baseline-join`, Server. Strong. Alone.).', '',
        '- 2026-12-21, rubric v1: `recipes-tags` (4) and `resource-semantics` (2) move to complete after verifying successful exact-source hosted run 50767358683 (`50c6e7e91acd04410094e90898b140c5201a8e75`, PR #40 merge of `feat/step24-resource-semantics`, containing Step 23 PR #34 `feat/step23-recipes-tags` merge `4bad208e`, PR #35 `fix/audit-review-issues` merge `c6916407`, and PR #39 `fix/step23-followup-issues-37-38` merge `621a1bf7`, artifact digest verified against GitHub: `sha256:901e57ec2c1c384eb58201e2ebfad21145aba6acc83ee31ffb1ef44cf8468edd`). Both jobs (`companion-preflight` 19s, `full-integration` 13m36s) and all core/full-integration suites passed (`src/lib.rs` 8/8, `tests/recipes_tags.rs` 63/63, `tests/resource_semantics.rs` 40/40, `tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `tests/stock_configuration.rs` 14/14, `tests/split.rs` 40/40, `tests/negotiation.rs` 12/12, and `tests/loader.rs` 17/17 in both debug and release; `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests; 41 Python integration tests). `Atomic bidirectional semantic content compatibility` reaches 24/24 (100.0%); `baseline-join` remains `blocked` pending `launcher`. **78% → 84% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: GOAL Step 25 (`launcher`, Alone).', '',
        '- 2026-12-13, rubric v1: `items` (4), `blocks` (5), and `entities` (3) move to complete after verifying successful exact-source hosted run 49053906774 (`7e676cd23fc2bc294aa306ae3a3ddce0b209d287`, PR #30 merge of `feat/step21-blocks` containing PR #29 `feat/step20-items` merge `6077386b` and PR #28 `feat/step22-entities` merge `67762de0`, artifact digest verified against GitHub: `sha256:42a6e335feebf3eb30d9d10b5626b76beaa5afe1b54dab0a53ab0ef1f5180be4`). Both jobs (`companion-preflight` 19s, `full-integration` 18m33s) and all core/full-integration suites passed (`tests/items.rs` 18/18, `tests/blocks.rs` 22/22, `tests/entities.rs` 15/15, `tests/content_transaction.rs` 20/20, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23 in both debug and release; `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Atomic bidirectional semantic content compatibility` reaches 18/24 (75.0%) and unblocks `recipes-tags` to `not_started`. **66% → 78% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: GOAL Step 23 (`recipes-tags`, Alone), Step 24 (`resource-semantics`, parallel), and Step 25 (`launcher`, Alone).', '',
        '- 2026-12-13, rubric v1: `content-transaction` moves to complete after verifying successful exact-source hosted run 49037604786 (`ee72094c8da1762b91f079d8128766d7a240c11d`, PR #27 merge of `feat/step19-content-transaction`, artifact digest verified against GitHub: `sha256:b13427c2c2c8b69bf09ecfb3422a59c1dffdd7d0f9a6ac9b7142af7ff9e3dd9c`). Both jobs (`companion-preflight` 16s, `full-integration` 14m05s) and all core/full-integration suites passed (`tests/content_transaction.rs` 20/20 in both debug and release, `tests/task_order.rs` 30/30, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `tests/registry_sync.rs` 23/23, `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Atomic bidirectional semantic content compatibility` reaches 6/24 (25.0%) and unblocks `items`, `blocks`, `entities`, and `resource-semantics` to `not_started`. **62% → 66% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: GOAL Steps 20–22 and 24 (`items`, `blocks`, `entities`, `resource-semantics`, parallel) and Step 25 (`launcher`, Alone).', '',
        '- 2026-12-12, rubric v1: `task-order` moves to complete after verifying successful exact-source hosted run 48981374910 (`9a524a527a51e9299822db2df7a8ae376088206a`, PR #25 merge of `feat/step18-task-order`, artifact digest verified against GitHub: `sha256:072012e70c8dbea70b3b263efa1192b80618209dbea7e1675db15da7bbfd12bb`). Both jobs (`companion-preflight` 20s, `full-integration` 17m38s) and all core/full-integration suites passed (`tests/task_order.rs` 30/30 in both debug and release, `tests/host_flags.rs` 14/14, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `tests/config_files.rs` 14/14, `tests/data_maps.rs` 11/11, `tests/extensible_enums*.rs` 48/48, `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Required configuration tasks and host behavior` reaches 16/16 (100.0%) and unblocks `launcher` to `not_started`. **60% → 62% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: GOAL Step 19 (`content-transaction`).', '',
        '- 2026-12-12, rubric v1: `host-flags` moves to complete after verifying successful exact-source hosted run 48959252916 (`9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78`, PR #19 merge of `feat/step17-host-flags`, artifact digest verified against GitHub: `sha256:976f26871619ac7f3f280966736206c4c0f25e10d62338d76873e8a17c4dbb32`). Both jobs (`companion-preflight` 19s, `full-integration` 17m44s) and all core/full-integration suites passed (`tests/host_flags.rs` 14/14 in both debug and release, `tests/feature_flags.rs` 12/12, `tests/feature_flags_loader.rs` 13/13, `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Required configuration tasks and host behavior` reaches 14/16 (87.5%) and unblocks `task-order` to `not_started`. **57% → 60% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: GOAL Step 18 (`task-order`).', '',
        '- 2026-12-12, rubric v1: `enums` moves to complete after verifying successful exact-source hosted run 48959252916 (`9a4f22d92c1b546bbc59d5ce6dcb0ae1fc501f78`, containing PR #20 `feat/step16-extensible-enums` merge `2ef6d438`, artifact digest verified against GitHub: `sha256:976f26871619ac7f3f280966736206c4c0f25e10d62338d76873e8a17c4dbb32`). Both jobs (`companion-preflight` 19s, `full-integration` 17m44s) and all core/full-integration suites passed (`tests/extensible_enums_host.rs` 16/16, `tests/extensible_enums.rs` 13/13, `tests/extensible_enums_loader.rs` 13/13, `tests/extensible_enums_inventory.rs` 6/6 in both debug and release; `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Required configuration tasks and host behavior` reaches 11/16 (68.8%). **54% → 57% complete.** No production finish gate removed, default split/flag/enum opt-outs remain disabled, and no Minecraft server started. Next: close GOAL Step 17 (`host-flags`), then proceed to Step 18 (`task-order`).', '',
        '- 2026-12-12, rubric v1: `data-maps` moves to complete after verifying successful exact-source hosted run 48958436817 (`0937b8bec6b33eb6697fecd4716f3a33c7609cbf`, PR #18 merge from `feat/step15-data-maps`, artifact digest verified against GitHub: `sha256:8efde497299a321b927d0f83121a373da13d4f1682842f3720f44a33c1c43d97`). Both jobs (`companion-preflight` 21s, `full-integration` 14m28s) and all core/full-integration suites passed (`tests/data_maps.rs` 11/11 in both debug and release, `tests/config_files.rs` 14/14, `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Required configuration tasks and host behavior` reaches 8/16 (50.0%). **51% → 54% complete.** No production finish gate removed, default split/flag opt-outs remain disabled, and no Minecraft server started. Next: close GOAL Steps 16–17 (`enums`, `host-flags`).', '',
        '- 2026-12-12, rubric v1: `config-files` moves to complete after verifying successful exact-source hosted run 48906740172 (`93f4c1662bbdca7aef023b0feb35bd773fe47c1e`, PR #17 formatting `src/bin/split-reference.rs:76` on top of PR #16 merge `36f20d8c`, artifact digest verified against GitHub: `sha256:24c859bd79745fa4f9b9b2e067dff8c4d5326336fa6d82694fff3b06039d4bb8`). Both jobs (`companion-preflight` 16s, `full-integration` 14m10s) and all core/full-integration suites passed (`tests/config_files.rs` 14/14 in both debug and release, `37` isolated companion / `32` bridge / `13` early-config / `73` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `25` protocol-framing / `8` command-tree / `4` attribute tests; `18` patch structure tests). `Required configuration tasks and host behavior` reaches 5/16 (31.2%). **48% → 51% complete.** No production finish gate removed, default split/flag opt-outs remain disabled, and no Minecraft server started. Next: GOAL Steps 15–17 (`data-maps`, `enums`, `host-flags`, parallel).', '',
        '- 2026-12-11, rubric v1: `java-split` moves to complete after executing the pinned Java 21 / official Minecraft 1.21.1 / source-extracted NeoForge 21.1.248 split differential suite against the release `split-reference` binary (`4eab2df0edacc292c601e36ac950130c50f80387`). Passed 8 upstream `CompressionDecoder`/`determineMaxPayloadSize` threshold checks, 95 `SplitPacketPayload.STREAM_CODEC` round-trips, 2 literal wire anchors, 84 Rust-to-Java cases (58 multi-part), 38 Java-to-Rust cases (26 multi-part, 24 exact part-for-part wire matches), consecutive back-to-back reassembly in both directions, 283 shared malformed/truncation rejections, 14 explicitly classified policy/allocator divergences, 13 Rust writer boundary refusals, and 256 smoke inputs. `Ordered production transport and split support` reaches 20/20 (100.0%). **46% → 48% complete.** No production finish gate removed, default split/flag opt-outs remain disabled, and no Minecraft server started. Next: GOAL Steps 14–17 starting with Step 14 (`config-files`).', '',
        '- 2026-12-07, rubric v1: `split-authority` moves to complete after verifying successful exact-source hosted run 47733949661 (`4e314d2903bff96b3590d400722ccac59388b33a`, artifact digest verified against GitHub: `sha256:a6c3838cb4c32a3d0244c39d65fc5f104e5620c45db5fdfb8d9600d2a7f087e7`). Both jobs and all full-integration suites passed (`36` isolated companion / `32` bridge / `12` early-config / `64` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `23` protocol-framing / `8` command-tree / `4` attribute tests; `16` patch structure tests), plus 6 local negative mutations. `transport-runtime` remains blocked pending `transport-budgets`. **38% → 40% complete.** No production finish gate removed, default split/flag opt-outs remain disabled, and no Minecraft server started. Next: GOAL step 11 (`transport-budgets`).', '',
        '- 2026-12-06, rubric v1: `owner` moves to complete after verifying successful exact-source hosted run 47715098048 (`732425a1b823cbb77cf732af766f08cfe32a8c16`, artifact digest verified against GitHub: `sha256:7fc10ce6d1827d890488db86148c45a24d2807b7ad471814ac88b3c7d099016f`). Both jobs and all full-integration suites passed (`30` bridge / `12` early-config / `61` ordered-owner [2 live ignored] / `81` network-filter [3 ignored] / `23` protocol-framing / `8` command-tree / `4` attribute tests), plus 5 local negative mutations. Unblocks `split-authority`, `transport-budgets`, `host-flags`, and `content-transaction` to `not_started`. **34% → 38% complete.** No production finish gate removed and no Minecraft server started. Next: GOAL step 10 (`split-authority`).', '',
        '- 2026-12-04, rubric v1: `routing` moves to complete after inspecting successful exact-source hosted run 47226488216 (`60749037af53009c8fe5b6b1e8f3f40408860800`), both jobs and the full engine/TCP step. Retained evidence is an explicitly truncated API log tail, not a verified artifact ZIP. Pinned phase/flow inventory and fail-closed unsupported routing meet the existing row rule. **32% → 34% complete.** No weight/prerequisite change, no production finish unlock and no Minecraft server started. Next: GOAL step 9.', '',
        '- 2026-12-02, rubric v1: product goal recorded in GOAL.md (Horizon client connection to NeoForge 21.1.248, plus a stable plug for later mods). No row, weight, or point change. Production finish refusals stay. Runtime still CANNOT JOIN.', '',
        '- 2026-11-29, rubric v1: `diagnostics` moves to complete on its own exact-source hosted run 46210216727 (`c45155f7f0cb0614be111191926bb6904ee9b5f3`, artifact digest verified against GitHub): a bounded, non-rendering Component decoder for the already-bounded setup-failure NBT plus an explicit phase/channel diagnostic context, with 10 regressions passing in debug AND release. **30% → 32% complete.** No scope, weight or prerequisite change and no finish gate removed; runtime still CANNOT JOIN. Do not substitute run46201054442 or older evidence.', '',
        '- 2026-11-28, rubric v1: initial 100-point baseline, **30% complete**. Credits existing exact-version codec/infrastructure and selected hosted engine evidence only. New tracker/owner plan adds **0 compatibility points**. No new protocol implementation or live execution is claimed.', '',
        '<!-- Generated by progress/report.py; edit JSON and renderer, then regenerate. -->', '',
    ]
    return '\n'.join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='refuse stale generated report without writing')
    args = parser.parse_args()
    try:
        text = render(json.loads(DATA.read_text()))
        if args.check:
            require(REPORT.is_file() and REPORT.read_text() == text,
                    'stale COMPATIBILITY_PROGRESS.md; run python3 progress/report.py')
        else:
            REPORT.write_text(text)
        print('PASS: progress metadata/report consistent (not runtime validation)')
    except (ValueError, KeyError, TypeError, OSError) as error:
        print(f'FAIL: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
