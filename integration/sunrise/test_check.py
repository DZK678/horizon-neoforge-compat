# SPDX-License-Identifier: MIT
"""Pin verification and isolated application over synthetic trees."""
import contextlib
import io
import json
from pathlib import Path
import re
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from sunrise import check, make_patch
from sunrise.synthetic import ENGINE, FILES, NEW, OTHER, SyntheticPin, git


class PinTests(SyntheticPin):
    def setUp(self):
        super().setUp()
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def test_the_pinned_checkout_passes(self):
        check.verify(self.base, self.pin)

    def test_another_commit_refuses(self):
        git(self.base, 'commit', '-q', '--allow-empty', '-m', 'later')
        with self.assertRaisesRegex(RuntimeError, 'is not the pin'):
            check.verify(self.base, self.pin)

    def test_changed_or_missing_files_refuse(self):
        self.write(self.base, ENGINE, 'changed')
        with self.assertRaisesRegex(RuntimeError, re.escape(ENGINE)):
            check.verify(self.base, self.pin)
        (self.base / ENGINE).unlink()
        with self.assertRaisesRegex(RuntimeError, re.escape(ENGINE)):
            check.verify(self.base, self.pin)

    def test_unusable_records_refuse(self):
        path = self.root / 'pin.json'
        for change in ({'commit': 'main'}, {'modified': True}, {'read_files': {}}):
            with self.subTest(change=change), self.assertRaisesRegex(RuntimeError, 'unusable pin record'):
                path.write_text(json.dumps({**self.pin, **change}))
                check.load_pin(path)

    def test_the_committed_record_is_complete(self):
        pin = check.load_pin()
        self.assertEqual(pin['repository'], 'https://github.com/sunrise-org/sunrise')
        horizon = json.loads((check.REPO / 'provenance/horizon.json').read_text())
        source = pin['adapter_source']
        self.assertEqual((source['repository'], source['commit']), (horizon['repository'], horizon['commit']))
        # Both records describe one Horizon commit, so a file named by both has one hash.
        shared = set(source['read_files']) & set(horizon['read_files'])
        self.assertTrue(shared)
        for name in shared:
            self.assertEqual(source['read_files'][name], horizon['read_files'][name], name)
        workflow = (check.REPO / '.github/workflows/sunrise-full.yml').read_text()
        self.assertEqual(set(re.findall(r'\b[0-9a-f]{40}\b(?! # v)', workflow)), {pin['commit']})


class ApplicationTests(SyntheticPin):
    def setUp(self):
        super().setUp()
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.edit()
        self.patch = self.root / 'port.patch'
        self.patch.write_bytes(make_patch.generate(self.base, self.edited, self.pin)[0])
        self.tree = self.root / 'tree'
        self.tree.mkdir()

    def apply(self, **options):
        return check.apply_in_isolation(self.base, self.tree, self.patch, self.pin, **options)

    def test_application_reversal_and_restoration(self):
        before = self.snapshot(self.base)
        names = self.apply(context=[OTHER, 'crates/absent.rs'])
        self.assertEqual(names, [NEW, ENGINE])
        self.assertEqual((self.tree / ENGINE).read_bytes(), (self.edited / ENGINE).read_bytes())
        self.assertEqual((self.tree / OTHER).read_text(), FILES[OTHER])
        check.restore(self.base, self.tree, self.patch, names)
        self.assertFalse((self.tree / NEW).exists())
        self.assertEqual((self.tree / ENGINE).read_text(), FILES[ENGINE])
        self.assertEqual(self.snapshot(self.base), before)

    def test_a_missing_or_empty_patch_is_an_error_never_a_skip(self):
        self.patch.write_text('')
        with self.assertRaisesRegex(RuntimeError, 'patch is empty'):
            self.apply()
        self.patch.unlink()
        with self.assertRaisesRegex(RuntimeError, 'missing patch'):
            self.apply()

    def test_a_patch_for_other_sources_refuses(self):
        self.patch.write_text(self.patch.read_text().replace('-fn b() {}', '-fn z() {}'))
        with self.assertRaisesRegex(RuntimeError, 'git apply --check'):
            self.apply()

    def test_a_repeatable_patch_refuses(self):
        with patch.object(check, 'git_apply', return_value=SimpleNamespace(returncode=0)), \
                self.assertRaisesRegex(RuntimeError, 'applies twice'):
            self.apply()

    def test_an_edited_file_without_provenance_refuses(self):
        self.pin['read_files'] = {OTHER: ''}
        with self.assertRaisesRegex(RuntimeError, f'without a provenance hash.*{re.escape(ENGINE)}'):
            self.apply()

    def test_an_incomplete_restoration_refuses(self):
        names = self.apply()
        self.write(self.base, ENGINE, 'other')
        with self.assertRaisesRegex(RuntimeError, 'did not restore'):
            check.restore(self.base, self.tree, self.patch, names)

    def test_a_leftover_new_file_refuses(self):
        names = self.apply()
        self.write(self.tree, 'crates/leftover.rs', '')
        with self.assertRaisesRegex(RuntimeError, 'did not restore crates/leftover.rs'):
            check.restore(self.base, self.tree, self.patch, [*names, 'crates/leftover.rs'])

    def test_a_surrounding_repository_cannot_hide_a_failure(self):
        # Inside a repository `git apply` skips paths outside the current folder and succeeds.
        git(self.root, 'init', '-q')
        (self.tree / ENGINE).parent.mkdir(parents=True)
        with self.assertRaisesRegex(RuntimeError, 'git apply'):
            check.git_apply(self.tree, self.patch)

    def test_renames_and_repeated_files_refuse(self):
        text = self.patch.read_text()
        for broken, message in ((text.replace(f'b/{NEW}', 'b/crates/x.rs'), 'unsupported patch entry'),
                                (text + text, 'names a file twice')):
            with self.subTest(message=message), self.assertRaisesRegex(RuntimeError, message):
                self.patch.write_text(broken)
                check.patch_files(self.patch)


class EndpointHarnessTests(unittest.TestCase):
    def test_harness_compiles_the_applied_files_and_no_copies(self):
        harness = check.endpoint_harness(Path('/scratch tree'))
        for parent, module, name in (('raw_payloads', 'connection_ledger', 'ledger'),
                                     ('net', 'early_configuration', 'early')):
            path = f'/scratch tree/{check.contracts.PATHS[name]}'
            self.assertIn(f'pub mod {parent} {{ #[path = "{path}"] pub mod {module}; }}', harness)
        self.assertEqual(harness.count('#[path = '), 2)


class DependencyAuditTests(unittest.TestCase):
    MANIFEST = '[package]\nname = "sunrise-client-lib"\n\n[dependencies]\na = "1"\n\n[features]\n\n[dev-dependencies]\nb = "1"\n'
    ADDED = 'sunrise-reconnect = { path = "../sunrise-reconnect" }\n'
    LOCK = ('version = 4\n\n[[package]]\nname = "a"\nversion = "1.0.0"\n\n'
            '[[package]]\nname = "sunrise-client-lib"\nversion = "0.1.0"\ndependencies = ["a", "b"%s]\n')
    NAMES = ['crates/sunrise-client-lib/Cargo.toml', 'Cargo.lock', ENGINE]

    def audit(self, manifest, lock, names=NAMES):
        with tempfile.TemporaryDirectory() as temporary, contextlib.redirect_stdout(io.StringIO()):
            pin, tree = Path(temporary, 'pin'), Path(temporary, 'tree')
            for root, texts in ((pin, (self.MANIFEST, self.LOCK % '')), (tree, (manifest, lock))):
                for name, text in zip(self.NAMES, texts):
                    SyntheticPin.write(root, name, text)
            check.check_dependencies(pin, tree, names)

    def test_only_the_named_dev_dependency_may_be_added(self):
        featured = self.MANIFEST.replace('[features]\n', '[features]\nneoforge-companion = []\n')
        manifest, lock = featured + self.ADDED, self.LOCK % ', "sunrise-reconnect"'
        self.audit(manifest, lock)
        shipped = featured.replace('[dependencies]\n', '[dependencies]\n' + self.ADDED)
        for broken, message in [
                ((featured, lock), 'may only gain the dev-dependency'),
                ((self.MANIFEST + self.ADDED, lock), 'may only gain the dev-dependency'),
                ((manifest.replace('companion = []', 'companion = ["x"]'), lock), 'may only gain the dev-dependency'),
                ((shipped, lock), 'may only gain the dev-dependency'),
                ((manifest.replace('a = "1"', 'a = "2"'), lock), 'may only gain the dev-dependency'),
                ((manifest, self.LOCK % ''), 'Cargo.lock may only gain'),
                ((manifest, self.LOCK % ', "c", "sunrise-reconnect"'), 'Cargo.lock may only gain'),
                ((manifest, lock.replace('1.0.0', '1.0.1')), 'Cargo.lock may only gain'),
                ((manifest, lock, self.NAMES[1:]), 'no other manifest'),
                ((manifest, lock, [*self.NAMES, 'crates/sunrise-client/Cargo.toml']), 'no other manifest')]:
            with self.subTest(message=message, broken=broken), self.assertRaisesRegex(RuntimeError, message):
                self.audit(*broken)
