# SPDX-License-Identifier: MIT
"""Patch generation from synthetic trees."""
import contextlib
import io
import json
import os
import shutil
from unittest.mock import patch

from sunrise import check, make_patch
from sunrise.synthetic import ENGINE, FILES, NEW, OTHER, SyntheticPin, git


class GenerateTests(SyntheticPin):
    def generate(self):
        return make_patch.generate(self.base, self.edited, self.pin)

    def test_edited_and_new_files_are_found_without_a_list(self):
        self.edit()
        data, changes = self.generate()
        self.assertEqual(changes, [('A', NEW), ('M', ENGINE)])
        self.assertIn(b'new file mode 100644', data)
        self.assertIn(b'+fn b() { fence(); }', data)
        self.assertNotIn(b'README', data)

    def test_neither_tree_is_written(self):
        self.edit()
        before = self.snapshot(self.base), self.snapshot(self.edited)
        self.generate()
        self.assertEqual((self.snapshot(self.base), self.snapshot(self.edited)), before)

    def test_output_is_deterministic(self):
        self.edit()
        expected = self.generate()
        config = self.root / 'gitconfig'
        config.write_text('[diff]\n noprefix = true\n context = 9\n algorithm = histogram\n mnemonicPrefix = true\n'
                          '[core]\n autocrlf = true\n abbrev = 5\n[color]\n ui = always\n')
        with patch.dict(os.environ, GIT_CONFIG_GLOBAL=str(config), GIT_DIFF_OPTS='-u1', LC_ALL='C.UTF-8'):
            self.assertEqual(self.generate(), expected)
        # A worktree with the same edits, committed or not, gives the same patch as a plain copy.
        worktree = self.root / 'worktree'
        git(self.base, 'worktree', 'add', '-q', '--detach', str(worktree))
        for name in (ENGINE, NEW):
            self.write(worktree, name, (self.edited / name).read_text())
        self.assertEqual(make_patch.generate(self.base, worktree, self.pin), expected)
        git(worktree, 'add', '--all')
        git(worktree, 'commit', '-q', '-m', 'port')
        self.assertEqual(make_patch.generate(self.base, worktree, self.pin), expected)
        # Nor does the pinned checkout's own configuration matter.
        for key, value in {'diff.noprefix': 'true', 'diff.context': '9', 'diff.algorithm': 'patience',
                           'diff.interHunkContext': '9', 'core.autocrlf': 'true'}.items():
            git(self.base, 'config', key, value)
        self.assertEqual(self.generate(), expected)

    def test_a_missing_final_newline_is_reproduced(self):
        self.write(self.edited, OTHER, 'mod queue;')
        self.write(self.edited, NEW, 'pub mod v1_21_1;')
        self.assertEqual(self.generate()[0].count(b'\\ No newline at end of file'), 2)

    def test_no_difference_refuses(self):
        with self.assertRaisesRegex(RuntimeError, 'does not differ'):
            self.generate()

    def test_what_a_source_patch_must_not_carry_refuses(self):
        def delete(name):
            (self.edited / name).unlink()

        def link(name):
            (self.edited / name).unlink()
            (self.edited / name).symlink_to('elsewhere')
        for message, change in {
                "outside the port's scope: README.md": lambda: self.write(self.edited, 'README.md', 'changed\n'),
                "new files outside the port's scope: .'notes.md'": lambda: self.write(self.edited, 'notes.md', 'x\n'),
                f'regular files are supported: D {OTHER}': lambda: delete(OTHER),
                f'regular files are supported: T {OTHER}': lambda: link(OTHER),
                f'regular files are supported: M {OTHER}': lambda: (self.edited / OTHER).chmod(0o755),
                f'not LF text: {OTHER}': lambda: self.write(self.edited, OTHER, 'mod queue;\r\n'),
                f'not LF text: {NEW}': lambda: self.write(self.edited, NEW, 'a\0b'),
                'hidden by .gitignore': lambda: (self.edit(), self.write(self.edited, 'crates/x/hidden.rs', ''))}.items():
            with self.subTest(message=message):
                shutil.rmtree(self.edited)
                shutil.copytree(self.base, self.edited, ignore=shutil.ignore_patterns('.git'))
                change()
                with self.assertRaisesRegex(RuntimeError, message):
                    self.generate()

    def test_build_output_is_ignored(self):
        self.edit()
        expected = self.generate()
        self.write(self.edited, 'target/debug/junk.rs', 'x')
        self.write(self.edited, 'check.log', 'x')
        self.assertEqual(self.generate(), expected)
        self.write(self.edited, 'scratch/target/junk.rs', 'x')
        with self.assertRaisesRegex(RuntimeError, r"new files outside the port's scope: \['scratch/'\]"):
            self.generate()


class CommandTests(SyntheticPin):
    def setUp(self):
        super().setUp()
        self.patch_path, self.record = self.root / 'sunrise-neoforge.patch', self.root / 'sunrise.json'
        self.record.write_text(json.dumps(self.pin))
        self.enterContext(patch.object(check, 'PATCH', self.patch_path))
        self.enterContext(patch.object(check, 'PROVENANCE', self.record))
        self.enterContext(patch.object(check, 'load_pin', lambda: json.loads(self.record.read_text())))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.edit()

    def invoke(self, *arguments):
        with patch('sys.argv', ['make_patch.py', str(self.base), str(self.edited), *arguments]):
            make_patch.main()

    def test_the_patch_and_missing_provenance_are_written(self):
        self.write(self.edited, OTHER, 'mod queue;\nmod ledger;\n')
        self.invoke()
        self.assertEqual(check.patch_files(self.patch_path), [NEW, ENGINE, OTHER])
        recorded = json.loads(self.record.read_text())['read_files']
        self.assertEqual(set(recorded), {ENGINE, OTHER})
        self.assertEqual(recorded[ENGINE], self.pin['read_files'][ENGINE])
        check.verify(self.base, json.loads(self.record.read_text()))

    def test_check_mode_writes_nothing_and_refuses_a_missing_or_stale_patch(self):
        with self.assertRaisesRegex(RuntimeError, 'missing or differs'):
            self.invoke('--check')
        self.assertFalse(self.patch_path.exists())
        self.invoke()
        self.invoke('--check')
        self.write(self.edited, NEW, 'pub mod other;\n')
        with self.assertRaisesRegex(RuntimeError, 'missing or differs'):
            self.invoke('--check')

    def test_a_changed_pin_refuses_before_writing(self):
        self.write(self.base, ENGINE, FILES[ENGINE] + '// local\n')
        with self.assertRaisesRegex(RuntimeError, 'differs from its provenance record'):
            self.invoke()
        self.assertFalse(self.patch_path.exists())
