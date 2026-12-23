# SPDX-License-Identifier: MIT
"""Driver safety and wiring checks with synthetic inputs, never a Sunrise build."""
import contextlib
import io
import json
from pathlib import Path
import re
import tempfile
import tomllib
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from sunrise import check, check_full
from sunrise.synthetic import SyntheticPin

GIB = 1024**3
MANIFEST = ('[package]\nname = "sunrise-client-lib"\nversion = "0.1.0"\n\n[dependencies]\nexisting = "1"\n\n'
            '[target.\'cfg(unix)\'.dependencies]\nunix = "1"\n\n[dev-dependencies]\ndev-existing = "1"\n')


class PreflightTests(SyntheticPin):
    def setUp(self):
        super().setUp()
        self.scratch = self.root / 'new-build'
        self.output = io.StringIO()
        self.enterContext(contextlib.redirect_stdout(self.output))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.disk = self.enterContext(patch.object(
            check_full.shutil, 'disk_usage', return_value=SimpleNamespace(free=8 * GIB)))
        self.enterContext(patch.object(check, 'load_pin', return_value=self.pin))
        self.enterContext(patch.object(check, 'PATCH', self.root / 'port.patch'))
        self.cargo = self.enterContext(patch.object(check_full, 'Cargo', side_effect=AssertionError('Cargo started')))

    def invoke(self, *arguments):
        with patch('sys.argv', ['check_full.py', '--scratch', str(self.scratch), *map(str, arguments)]):
            check_full.main()

    def refuses(self, message, *arguments):
        with self.assertRaisesRegex(RuntimeError, message):
            self.invoke(*arguments)
        self.cargo.assert_not_called()

    def test_disk_only_mode_claims_nothing_and_touches_nothing(self):
        self.invoke('--disk-preflight-only')
        self.assertIn('NO source, toolchain, dependency, compilation', self.output.getvalue())
        self.assertFalse(self.scratch.exists())
        self.disk.return_value.free = GIB
        self.refuses('NOT STARTED: insufficient disk', '--disk-preflight-only')

    def test_source_is_required(self):
        with self.assertRaises(SystemExit):
            self.invoke()

    def test_a_missing_patch_refuses_before_copying(self):
        self.refuses('missing patch', self.base)
        self.assertFalse(self.scratch.exists())

    def test_existing_or_overlapping_scratch_refuses(self):
        self.scratch.mkdir()
        self.refuses('scratch must not exist', self.base)
        self.scratch = self.base / 'inside'
        self.refuses('separate trees', self.base)
        self.assertFalse(self.scratch.exists())

    def test_an_incomplete_or_changed_checkout_refuses(self):
        (self.root / 'port.patch').write_text('diff --git a/x b/x\n')
        (self.base / 'README.md').unlink()
        self.refuses('incomplete source.*README.md', self.base)
        self.write(self.base, 'README.md', 'changed\n')
        self.refuses('differs from pinned tree: README.md', self.base)
        self.assertFalse(self.scratch.exists())


class WiringTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.scratch = Path(temporary.name)
        self.manifest = self.scratch / check_full.CLIENT_MANIFEST
        self.client = self.scratch / check_full.CLIENT_ROOT
        for path, text in ((self.manifest, MANIFEST), (self.client, 'pub mod net;\n')):
            path.parent.mkdir(parents=True)
            path.write_text(text)

    def test_shared_companion_is_wired_unchanged_and_only_in_scratch(self):
        check_full.wire_companion(self.scratch)
        core = {'path': str(check_full.horizon.COMPAT)}
        self.assertEqual(tomllib.loads(self.manifest.read_text()), {
            'package': {'name': 'sunrise-client-lib', 'version': '0.1.0'},
            'dependencies': {'existing': '1', 'horizon-neoforge-compat': core},
            'target': {'cfg(unix)': {'dependencies': {'unix': '1'}}},
            'dev-dependencies': {'dev-existing': '1',
                                 'horizon-neoforge-compat': {**core, 'features': ['test-profile']}}})
        wired, shared = self.scratch / '_neoforge_companion', check_full.HERE.parent
        self.assertEqual((wired / 'compat_bridge.rs').read_bytes(), (shared / 'compat_bridge.rs').read_bytes())
        before = (shared / 'bridge_contract_tests.rs').read_text().splitlines()
        after = (wired / 'bridge_contract_tests.rs').read_text().splitlines()
        self.assertEqual(len(before), len(after))
        self.assertEqual(sum(old != new for old, new in zip(before, after)), 13)
        client = self.client.read_text()
        self.assertTrue(client.startswith('pub mod net;\n'))
        self.assertIn(f'#[path = {json.dumps(str(self.scratch / "_neoforge_companion/compat_bridge.rs"))}]\n'
                      'pub mod neoforge_compat_bridge;\n', client)

    def test_a_horizon_call_nobody_adapted_refuses(self):
        text = (check_full.HERE.parent / 'bridge_contract_tests.rs').read_text()
        for changed in (text + '\nManagedSession::launch(x)\n', text.replace('managed.poll(', 'managed.drain(')):
            with self.assertRaisesRegex(RuntimeError, 'Horizon call sites'):
                check_full.adapt_horizon_calls(changed)

    def test_every_engine_crate_the_shared_tests_name_has_an_alias(self):
        check_full.wire_companion(self.scratch)
        client = self.client.read_text()
        used = set()
        for name in ['compat_bridge.rs', 'bridge_contract_tests.rs']:
            text = (check_full.HERE.parent / name).read_text()
            used |= {word for word in re.findall(r'\bhorizon_\w+(?=::)', text)
                     if word != 'horizon_neoforge_compat'}
        self.assertTrue(used)
        for crate in used:
            self.assertIn(f'#[cfg(test)]\nextern crate {crate.replace("horizon", "sunrise")} as {crate};', client)

    def test_unexpected_manifests_refuse_unchanged(self):
        for text in ('[package]\nname = "x"\n', MANIFEST.replace('[dev-dependencies]', '[other]'),
                     MANIFEST + '\n[dependencies]\n'):
            with self.subTest(text=text), tempfile.TemporaryDirectory() as temporary:
                scratch = Path(temporary)
                manifest = scratch / check_full.CLIENT_MANIFEST
                manifest.parent.mkdir(parents=True)
                manifest.write_text(text)
                with self.assertRaisesRegex(RuntimeError, 'unexpected pinned client manifest'):
                    check_full.wire_companion(scratch)
                self.assertEqual(manifest.read_text(), text)


class LockAuditTests(unittest.TestCase):
    def setUp(self):
        core = tomllib.loads((check_full.horizon.COMPAT / 'Cargo.toml').read_text())['package']
        dependency = {'name': 'dep', 'version': '1.0.0', 'source': 'registry+x', 'checksum': 'a'}
        self.before = {'version': 4, 'package': [
            {'name': 'sunrise-client-lib', 'version': '0.1.0', 'dependencies': ['dep']}, dependency]}
        self.after = {'version': 4, 'package': [
            {'name': 'sunrise-client-lib', 'version': '0.1.0', 'dependencies': ['dep', 'horizon-neoforge-compat']},
            dict(dependency), {'name': core['name'], 'version': core['version']}]}

    def test_only_the_local_core_may_be_added(self):
        check_full.check_lock(self.before, self.after)

    def test_any_other_change_refuses(self):
        def changed(index, **fields):
            return {**self.after, 'package': [{**package, **fields} if position == index else package
                                              for position, package in enumerate(self.after['package'])]}
        for after in (self.before, changed(0, dependencies=['dep']), changed(1, checksum='b'),
                      changed(2, source='registry+x'), changed(0, name='horizon-client-lib')):
            with self.subTest(after=after), self.assertRaises(RuntimeError):
                check_full.check_lock(self.before, after)


class SuiteTests(unittest.TestCase):
    def test_every_layer_of_the_port_has_a_suite_that_cannot_be_empty(self):
        self.assertEqual({package for package, _ in check_full.MINIMUM_PASSED},
                         {'sunrise-protocol', 'sunrise-sim', 'sunrise-mod-runtime', 'sunrise-hooks', 'sunrise-reconnect',
                          'sunrise-client-lib'})
        for (package, test_filter), minimum in check_full.MINIMUM_PASSED.items():
            with self.subTest(package=package, test_filter=test_filter):
                self.assertGreater(minimum, 0)

    def test_minimums_never_fall_below_the_horizon_ones(self):
        minimums = {test_filter: minimum for (_, test_filter), minimum in check_full.MINIMUM_PASSED.items()}
        for test_filter, horizon_minimum in {
                'neoforge_compat_bridge::tests::': 41, 'early_configuration': 17, 'ordered_owner_tests': 73,
                'launcher_runtime_tests': 7, 'neoforge_configuration_framing_tests': 25,
                'neoforge_command_tree_tests': 8, 'neoforge_attribute_tests': 4}.items():
            self.assertGreaterEqual(minimums[test_filter], horizon_minimum, test_filter)


class CargoTests(unittest.TestCase):
    def test_a_suite_runs_isolated_and_its_own_output_is_judged(self):
        with tempfile.TemporaryDirectory() as temporary, contextlib.redirect_stdout(io.StringIO()):
            scratch = Path(temporary)
            cargo = check_full.Cargo(scratch, ['wrapper', 'heavy'], 'triple')
            passed = ['9']

            def run(command, cwd, env, stdout, stderr, check):
                self.assertEqual(command[:5], ['wrapper', 'heavy', 'test', '--target', 'triple'])
                self.assertEqual((cwd, env['CARGO_TARGET_DIR']), (scratch, str(scratch / 'target')))
                self.assertTrue(env['SUNRISE_HOME'].startswith(str(scratch)))
                stdout.write(f'test result: ok. {passed[0]} passed; 0 failed; 0 ignored;\n')
                stdout.flush()
            with patch.object(check_full.subprocess, 'run', run):
                cargo.test('p', 'f', 9)
                # The first run's nine passes stay in the log but must not count again.
                passed[0] = '8'
                with self.assertRaisesRegex(RuntimeError, 'fewer passing tests.*p f'):
                    cargo.test('p', 'f', 9)
            self.assertEqual((scratch / 'full-check.log').read_text().count('+ wrapper heavy test'), 2)
