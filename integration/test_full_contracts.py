#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Synthetic lock/wiring safety checks, never full Cargo or engine evidence."""
import copy
from pathlib import Path
import tempfile
import tomllib
import unittest

import check_full


class LockAuditTests(unittest.TestCase):
    def setUp(self):
        # Deliberately tiny synthetic lock graph, not a substitute for the actual pin.
        self.before = {'version': 4, 'package': [
            {'name': 'horizon-client-lib', 'version': '0.1.0', 'dependencies': ['dep']},
            {'name': 'dep', 'version': '1.0.0', 'source': 'registry+https://example.invalid',
             'checksum': 'a' * 64},
        ]}
        self.after = copy.deepcopy(self.before)
        self.after['package'][0]['dependencies'] = ['dep', 'horizon-neoforge-compat']
        core = tomllib.loads((check_full.COMPAT / 'Cargo.toml').read_text())['package']
        self.after['package'].append({'name': core['name'], 'version': core['version']})

    def audit(self):
        check_full.check_lock(self.before, self.after)

    def test_only_local_core_addition_passes(self):
        self.audit()

    def test_existing_version_change_refuses(self):
        self.after['package'][1]['version'] = '1.0.1'
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_existing_checksum_change_refuses(self):
        self.after['package'][1]['checksum'] = 'b' * 64
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_existing_source_change_refuses(self):
        self.after['package'][1]['source'] = 'registry+https://different.invalid'
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_removed_existing_package_refuses(self):
        del self.after['package'][1]
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_extra_unexpected_package_refuses(self):
        self.after['package'].append({'name': 'unexpected', 'version': '1.0.0'})
        with self.assertRaisesRegex(RuntimeError, 'unexpected added lock entries'):
            self.audit()

    def test_core_from_registry_refuses(self):
        self.after['package'][-1]['source'] = 'registry+https://example.invalid'
        with self.assertRaisesRegex(RuntimeError, 'unexpected added lock entries'):
            self.audit()

    def test_new_transitive_dependency_on_core_refuses(self):
        self.after['package'][-1]['dependencies'] = ['dep']
        with self.assertRaisesRegex(RuntimeError, 'unexpected added lock entries'):
            self.audit()

    def test_core_not_added_refuses(self):
        self.after['package'].pop()
        with self.assertRaisesRegex(RuntimeError, 'unexpected added lock entries'):
            self.audit()

    def test_client_did_not_link_core_refuses(self):
        self.after['package'][0]['dependencies'] = ['dep']
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_unexpected_client_dependency_refuses(self):
        self.after['package'][0]['dependencies'].append('unexpected')
        with self.assertRaisesRegex(RuntimeError, 'existing pinned lock entry'):
            self.audit()

    def test_duplicate_lock_identities_refuse_in_either_graph(self):
        for graph in [self.before, self.after]:
            with self.subTest(graph=graph):
                graph['package'].append(copy.deepcopy(graph['package'][1]))
                with self.assertRaisesRegex(RuntimeError, 'duplicate pinned lock identity'):
                    self.audit()
                graph['package'].pop()

    def test_lock_metadata_changes_refuse(self):
        for key, value in [('version', 3), ('metadata', {'injected': 'value'})]:
            with self.subTest(key=key):
                changed = copy.deepcopy(self.after)
                changed[key] = value
                with self.assertRaisesRegex(RuntimeError, 'pinned lock metadata'):
                    check_full.check_lock(self.before, changed)



class WiringTests(unittest.TestCase):
    def test_actual_glue_bytes_and_explicit_dependency_are_wired_only_in_scratch(self):
        with tempfile.TemporaryDirectory() as temporary:
            scratch = Path(temporary)
            manifest = scratch / 'crates/horizon-client-lib/Cargo.toml'
            root = scratch / 'crates/horizon-client/src/client_lib.rs'
            manifest.parent.mkdir(parents=True)
            root.parent.mkdir(parents=True)
            manifest.write_text('[package]\nname = "horizon-client-lib"\nversion = "0.1.0"\n'
                                '[dependencies]\nexisting = "1"\n'
                                '[dev-dependencies]\ndev-existing = "1"\n')
            original = '// synthetic client root\npub mod net;\n'
            root.write_text(original)
            check_full.wire_companion(scratch)
            parsed = tomllib.loads(manifest.read_text())
            self.assertEqual(parsed['dependencies']['existing'], '1')
            self.assertEqual(parsed['dependencies']['horizon-neoforge-compat'],
                             {'path': str(check_full.COMPAT)})
            # GOAL.md step 3: test-profile ONLY through the dev-dependency.
            self.assertEqual(parsed['dev-dependencies']['dev-existing'], '1')
            self.assertEqual(parsed['dev-dependencies']['horizon-neoforge-compat'],
                             {'path': str(check_full.COMPAT), 'features': ['test-profile']})
            for name in ['compat_bridge.rs', 'bridge_contract_tests.rs']:
                self.assertEqual((scratch / '_neoforge_companion' / name).read_bytes(),
                                 (check_full.HERE / name).read_bytes())
            self.assertTrue(root.read_text().startswith(original))
            self.assertIn('pub mod neoforge_compat_bridge;', root.read_text())
            self.assertIn(str(scratch / '_neoforge_companion/compat_bridge.rs'), root.read_text())

    def test_unexpected_manifest_shape_refuses(self):
        with tempfile.TemporaryDirectory() as temporary:
            scratch = Path(temporary)
            manifest = scratch / 'crates/horizon-client-lib/Cargo.toml'
            manifest.parent.mkdir(parents=True)
            original = '[package]\nname = "unexpected"\n'
            manifest.write_text(original)
            with self.assertRaisesRegex(RuntimeError, 'unexpected pinned client manifest'):
                check_full.wire_companion(scratch)
            self.assertEqual(manifest.read_text(), original)

    def test_manifest_without_one_dev_dependencies_section_refuses(self):
        for extra in ['', '[dev-dependencies]\na = "1"\n[dev-dependencies]\nb = "1"\n']:
            with tempfile.TemporaryDirectory() as temporary, self.subTest(extra=extra):
                scratch = Path(temporary)
                manifest = scratch / 'crates/horizon-client-lib/Cargo.toml'
                manifest.parent.mkdir(parents=True)
                original = '[package]\nname = "horizon-client-lib"\n[dependencies]\nx = "1"\n' + extra
                manifest.write_text(original)
                with self.assertRaisesRegex(RuntimeError, 'dev-dependencies'):
                    check_full.wire_companion(scratch)
                self.assertEqual(manifest.read_text(), original)


NORMAL_TREE = ('horizon-neoforge-compat v0.1.0 (/c) []\n'
               '└── horizon-client-lib v0.1.0 (/s/crates/horizon-client-lib) []\n')
DEV_TREE = ('horizon-neoforge-compat v0.1.0 (/c) [test-profile]\n'
            '└── horizon-client-lib v0.1.0 (/s/crates/horizon-client-lib) []\n'
            '[dev-dependencies]\n'
            '└── horizon-client-lib v0.1.0 (/s/crates/horizon-client-lib) []\n')


class FeatureIsolationTests(unittest.TestCase):
    """Synthetic `cargo tree` outputs; the real ones are checked by check_full.py."""

    def test_isolated_trees_pass(self):
        check_full.check_feature_isolation(NORMAL_TREE, DEV_TREE)

    def test_feature_in_normal_build_refuses(self):
        with self.assertRaisesRegex(RuntimeError, 'leaked into the normal client build'):
            check_full.check_feature_isolation(DEV_TREE, DEV_TREE)

    def test_missing_dev_feature_refuses(self):
        with self.assertRaisesRegex(RuntimeError, 'lacks the test-profile dev-dependency'):
            check_full.check_feature_isolation(NORMAL_TREE, NORMAL_TREE)

    def test_unexpected_tree_refuses(self):
        for output in ['', NORMAL_TREE + NORMAL_TREE]:
            with self.subTest(output=output), \
                    self.assertRaisesRegex(RuntimeError, 'unexpected compat dependency tree'):
                check_full.check_feature_isolation(output, DEV_TREE)


class TestSummaryTests(unittest.TestCase):
    def test_exact_minimum_passes(self):
        check_full.verify_test_summary('test result: ok. 9 passed; 0 failed; 0 ignored;', 'companion', 9)

    def test_ignored_tests_do_not_count_as_passes(self):
        with self.assertRaises(RuntimeError):
            check_full.verify_test_summary('test result: ok. 4 passed; 0 failed; 5 ignored;', 'companion', 9)

    def test_empty_or_shrunken_or_failed_suite_refuses(self):
        for text in ['', 'test result: ok. 0 passed; 0 failed; 0 ignored;',
                     'test result: ok. 8 passed; 0 failed; 0 ignored;',
                     'test result: ok. 9 passed; 1 failed; 0 ignored;',
                     'test result: FAILED. 9 passed; 1 failed; 0 ignored;']:
            with self.subTest(text=text), self.assertRaises(RuntimeError):
                check_full.verify_test_summary(text, 'companion', 9)

    def test_pinned_network_suite_with_known_ignored_tests_passes(self):
        check_full.verify_test_summary('test result: ok. 81 passed; 0 failed; 3 ignored;', 'net', 81)

    def test_retained_hosted_transcript_satisfies_historical_minima(self):
        output = (check_full.HERE / 'hosted-success-full-check.txt').read_text()
        self.assertIn('test result: ok. 4 passed;', output)
        for minimum in [9, 1, 81]:
            self.assertIn(f'test result: ok. {minimum} passed;', output)


if __name__ == '__main__':
    unittest.main(verbosity=2)
