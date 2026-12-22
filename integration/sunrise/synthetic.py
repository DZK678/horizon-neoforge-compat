# SPDX-License-Identifier: MIT
"""A tiny pinned repository for the driver tests: Git only, no engine, no network."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ENGINE = 'crates/sunrise-protocol/src/connection.rs'
OTHER = 'crates/sunrise-sim/src/raw_payloads.rs'
NEW = 'crates/sunrise-protocol/src/adapter.rs'
FILES = {
    ENGINE: 'fn a() {}\nfn b() {}\nfn c() {}\n',
    OTHER: 'mod queue;\n',
    'crates/tool/run.sh': '#!/bin/sh\n',
    'README.md': 'pin\n',
    '.gitignore': '/target/\n*.log\nhidden.rs\n',
}


def git(root, *arguments):
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
    return subprocess.run(['git', '-C', str(root), '-c', 'user.name=t', '-c', 'user.email=t@example.invalid',
                           *arguments], env=env, check=True, text=True, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT).stdout.strip()


class SyntheticPin(unittest.TestCase):
    """`base` is a clean pinned checkout, `edited` a plain copy of its files, `pin` its record."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.base, self.edited = self.root / 'base', self.root / 'edited'
        for name, text in FILES.items():
            self.write(self.base, name, text)
        (self.base / 'crates/tool/run.sh').chmod(0o755)
        shutil.copytree(self.base, self.edited)
        git(self.base, 'init', '-q')
        git(self.base, 'add', '--all')
        git(self.base, 'commit', '-q', '-m', 'pin')
        self.pin = {'commit': git(self.base, 'rev-parse', 'HEAD'), 'modified': False,
                    'read_files': {ENGINE: hashlib.sha256(FILES[ENGINE].encode()).hexdigest()}}

    @staticmethod
    def write(root, name, text):
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        (root / name).write_bytes(text.encode())

    def edit(self):
        """One edited and one new file, the shape of the real port."""
        self.write(self.edited, ENGINE, FILES[ENGINE].replace('fn b() {}', 'fn b() { fence(); }'))
        self.write(self.edited, NEW, 'pub mod v1_21_1;\n')

    @staticmethod
    def snapshot(root):
        """Every file below `root`, Git's own included."""
        return {str(path.relative_to(root)): path.read_bytes() for path in root.rglob('*') if path.is_file()}
