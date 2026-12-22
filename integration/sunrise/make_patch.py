#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Regenerate sunrise-neoforge.patch from the pristine pin and an edited tree.

The file list comes from Git's comparison of the edited tree with the pinned commit, new
files included, so nothing has to be listed by hand. Neither tree is written: the index
and any new objects live in a temporary directory. The result does not depend on the
user's Git configuration, and it is applied to the pinned files and compared with the
edited tree before it replaces the old patch.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
if sys.path[0] != str(HERE.parent):
    sys.path.insert(0, str(HERE.parent))

from sunrise import check

# What the port may touch: engine crates, their lock entry, and Sunrise's records of imported code.
ALLOWED = ('crates/', 'LICENSES/', 'THIRD_PARTY_NOTICES.md', 'Cargo.lock')
DIFF = ['diff', '--cached', '--no-color', '--no-ext-diff', '--no-textconv', '--no-renames',
        '--full-index', '--unified=3', '--inter-hunk-context=0', '--diff-algorithm=myers',
        '--indent-heuristic', '--src-prefix=a/', '--dst-prefix=b/', '-O/dev/null']


class Comparison:
    """Git over the pristine repository's objects with the edited tree as its work tree."""

    def __init__(self, base, edited, commit, scratch):
        def locate(what):
            return subprocess.check_output(
                ['git', '-C', str(base), 'rev-parse', '--path-format=absolute', *what], text=True).strip()
        self.commit = commit
        self.edited = edited
        objects = scratch / 'objects'
        objects.mkdir()
        self.env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
        self.env.update(GIT_DIR=locate(['--git-dir']), GIT_WORK_TREE=str(edited),
                        GIT_INDEX_FILE=str(scratch / 'index'), GIT_OBJECT_DIRECTORY=str(objects),
                        GIT_ALTERNATE_OBJECT_DIRECTORIES=locate(['--git-path', 'objects']),
                        GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull, LC_ALL='C')
        self.git('read-tree', commit)
        # Only the port's own paths: a build folder elsewhere is refused below, not hashed.
        self.git('add', '--all', '--', *(name for name in ALLOWED if (edited / name).exists()))

    def git(self, *arguments):
        options = ['-c', 'core.autocrlf=false', '-c', 'core.safecrlf=false', '-c', 'core.fileMode=true',
                   '-c', 'core.quotePath=false', '-c', 'core.excludesFile=' + os.devnull,
                   '-c', 'core.attributesFile=' + os.devnull, '-c', 'diff.suppressBlankEmpty=false']
        result = subprocess.run(['git', *options, *arguments], cwd=self.edited, env=self.env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        if result.returncode:
            raise RuntimeError(f'git {arguments[0]}: {result.stderr.decode(errors="replace")}')
        return result.stdout

    def changes(self):
        """(status, path) for every difference, refusing what a source patch must not carry."""
        def names(*arguments):
            return self.git(*arguments, '-z').decode().split('\0')[:-1]
        stray = [name for name in names('ls-files', '--others', '--exclude-standard', '--directory')
                 if not name.startswith(ALLOWED)]
        if stray:
            raise RuntimeError(f'new files outside the port\'s scope: {stray[:3]}')
        ignored = [name for name in names('ls-files', '--others', '--ignored', '--exclude-standard')
                   if name.startswith('crates/') and name.endswith(('.rs', '.toml'))]
        if ignored:
            raise RuntimeError(f'sources hidden by .gitignore would be lost: {ignored[:3]}')
        fields = names('diff', '--raw', '--no-renames', '--no-abbrev', self.commit)
        found = []
        for meta, name in zip(fields[::2], fields[1::2]):
            old_mode, new_mode, _, _, status = meta.lstrip(':').split()
            if not name.startswith(ALLOWED):
                raise RuntimeError(f'change outside the port\'s scope: {name}')
            if status not in ('A', 'M') or new_mode != '100644' or (status == 'M' and old_mode != new_mode):
                raise RuntimeError(f'only new and edited regular files are supported: {status} {name}')
            found.append((status, name))
        if not found:
            raise RuntimeError('the edited tree does not differ from the pin')
        return found

    def patch(self, changes):
        for _, name in changes:
            content = (self.edited / name).read_bytes()
            if b'\0' in content or b'\r' in content:
                raise RuntimeError(f'not LF text: {name}')
            content.decode()
        return self.git(*DIFF, self.commit)


def generate(base, edited, pin):
    """The patch bytes and its changes, proven to turn the pinned files into the edited ones."""
    with tempfile.TemporaryDirectory(prefix='sunrise-patch-') as directory:
        scratch = Path(directory)
        comparison = Comparison(base, edited, pin['commit'], scratch)
        changes = comparison.changes()
        data = comparison.patch(changes)
        patch, root = scratch / 'candidate.patch', scratch / 'tree'
        patch.write_bytes(data)
        for status, name in changes:
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            if status == 'M':
                (root / name).write_bytes((base / name).read_bytes())
        check.git_apply(root, patch)
        for _, name in changes:
            if (root / name).read_bytes() != (edited / name).read_bytes():
                raise RuntimeError(f'the generated patch does not reproduce {name}')
        if check.patch_files(patch) != [name for _, name in changes]:
            raise RuntimeError('the generated patch and the comparison disagree on the files')
    return data, changes


def record(base, changes, pin, path):
    """Add the pinned hash of every edited file that has none yet."""
    missing = [name for status, name in changes if status == 'M' and name not in pin['read_files']]
    for name in missing:
        pin['read_files'][name] = hashlib.sha256((base / name).read_bytes()).hexdigest()
    pin['read_files'] = dict(sorted(pin['read_files'].items()))
    path.write_text(json.dumps(pin, indent=2, ensure_ascii=False) + '\n')
    return missing


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('base', type=Path, help='pristine checkout of the pinned Sunrise commit')
    parser.add_argument('edited', type=Path, help='edited tree: a worktree, a clone or a plain copy')
    parser.add_argument('--check', action='store_true',
                        help='write nothing; fail unless the committed patch is what would be generated')
    args = parser.parse_args()
    base, edited, pin = args.base.resolve(), args.edited.resolve(), check.load_pin()
    if base == edited:
        raise RuntimeError('the pristine and the edited tree must be separate')
    check.verify(base, pin)
    data, changes = generate(base, edited, pin)
    for status, name in changes:
        print(status, name)
    if args.check:
        if not check.PATCH.is_file() or check.PATCH.read_bytes() != data:
            raise RuntimeError(f'{check.PATCH.name} is missing or differs from the edited tree')
        print('PASS: the committed patch matches the edited tree')
        return
    check.PATCH.write_bytes(data)
    added = record(base, changes, pin, check.PROVENANCE)
    print(f'Wrote {check.PATCH} ({len(changes)} files); {len(added)} new provenance hashes. '
          'Refresh SHA256SUMS.')


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
