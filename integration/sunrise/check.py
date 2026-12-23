#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Verify the Sunrise pin, apply the Sunrise patch in isolation and check its structure.

The Sunrise counterpart of ../check.py. Never writes the supplied checkout. A missing
patch is an error, never a skip. Full engine tests are a separate step (check_full.py).
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
# `check` and `check_full` must mean the shared Horizon helpers, also when this file is a script.
if sys.path[0] != str(HERE.parent):
    sys.path.insert(0, str(HERE.parent))

from check import run
from sunrise import contracts

REPO = HERE.parents[1]
PATCH = HERE / 'sunrise-neoforge.patch'
PROVENANCE = REPO / 'provenance/sunrise.json'
# net/launcher_runtime_tests.rs needs the real retry policy. crates/sunrise-client/src/net.rs is compiled by
# the package sunrise-client-lib, so its manifest takes the dependency, not sunrise-client's.
PATCH_DEV_DEPENDENCY = ('sunrise-client-lib', 'sunrise-reconnect')
# Unit tests that need the companion are compiled only with this feature, which check_full.py turns
# on after wiring it, so that a plain `cargo test` works in a patched tree.
COMPANION_FEATURE = 'neoforge-companion'


def load_pin(path=PROVENANCE):
    pin = json.loads(path.read_text())
    if not re.fullmatch(r'[0-9a-f]{40}', pin['commit']) or pin['modified'] is not False or not pin['read_files']:
        raise RuntimeError(f'unusable pin record: {path}')
    return pin


def verify(source, pin=None):
    """The checkout is at the pinned commit and every recorded file has its recorded bytes."""
    pin = pin or load_pin()
    head = run(['git', '-C', source, 'rev-parse', 'HEAD']).stdout.strip()
    if head != pin['commit']:
        raise RuntimeError(f'source HEAD {head} is not the pin {pin["commit"]}')
    for name, expected in pin['read_files'].items():
        path = source / name
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != expected:
            raise RuntimeError(f'pinned source differs from its provenance record: {name}')
    print(f'PASS: HEAD {head}, {len(pin["read_files"])} provenance hashes')


def patch_files(patch):
    """Every path the patch touches, in patch order."""
    if not patch.is_file():
        raise RuntimeError(f'missing patch: {patch} (generate it with make_patch.py)')
    headers = [line for line in patch.read_text().splitlines() if line.startswith('diff --git ')]
    names = []
    for header in headers:
        match = re.fullmatch(r'diff --git a/(.+) b/\1', header)
        if not match:
            raise RuntimeError(f'unsupported patch entry: {header}')
        names.append(match[1])
    if not names or len(set(names)) != len(names):
        raise RuntimeError('the patch is empty or names a file twice')
    return names


def git_apply(root, patch, *options, success=True):
    """`git apply` that never treats `root` as a subdirectory of a surrounding repository,
    where Git silently skips paths instead of refusing."""
    env = {key: value for key, value in os.environ.items() if not key.startswith('GIT_')}
    env['GIT_CEILING_DIRECTORIES'] = str(root.resolve().parent)
    result = subprocess.run(['git', 'apply', *options, str(patch.resolve())], cwd=root, env=env,
                            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if success and result.returncode:
        raise RuntimeError(f'git apply {" ".join(options)}:\n{result.stdout}')
    return result


def apply_in_isolation(source, root, patch, pin, context=()):
    """Copy only the files the patch needs, and `context`, to `root`, apply it there and prove
    that it is reversible and cannot be applied twice. Returns the touched paths."""
    names = patch_files(patch)
    existing = [name for name in names if (source / name).exists()]
    unrecorded = sorted(set(existing) - set(pin['read_files']))
    if unrecorded:
        raise RuntimeError(f'patched files without a provenance hash: {unrecorded}')
    for name in {*existing, *(name for name in context if (source / name).exists())}:
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source / name, root / name)
    git_apply(root, patch, '--check')
    git_apply(root, patch)
    if git_apply(root, patch, '--check', success=False).returncode == 0:
        raise RuntimeError('the patch applies twice')
    git_apply(root, patch, '--reverse', '--check')
    print(f'PASS: clean application of {len(names)} files, reverse check, duplicate application refused')
    return names


def restore(source, root, patch, names):
    """Reverse the patch and require the exact pinned files back, and nothing left over."""
    git_apply(root, patch, '--reverse')
    for name in names:
        original, restored = source / name, root / name
        if original.exists() != restored.exists() \
                or (original.exists() and original.read_bytes() != restored.read_bytes()):
            raise RuntimeError(f'reverse application did not restore {name}')
    print('PASS: exact restoration after reverse application')


def read_toml(path):
    return tomllib.loads(path.read_text())


def check_dependencies(source, root, names):
    """The patch may change the locked graph in one way only: PATCH_DEV_DEPENDENCY, for the
    launcher's unit tests. The same manifest declares the empty COMPANION_FEATURE. `names` are the patched files, `root` the patched tree."""
    package, dependency = PATCH_DEV_DEPENDENCY
    manifest = f'crates/{package}/Cargo.toml'
    changed = {name for name in names if Path(name).name in ('Cargo.toml', 'Cargo.lock')}
    if changed != {manifest, 'Cargo.lock'}:
        raise RuntimeError(f'the patch must change {manifest} and Cargo.lock and no other manifest: {sorted(changed)}')
    expected = read_toml(source / manifest)
    if dependency in expected['dev-dependencies']:
        raise RuntimeError(f'the pin already has the dev-dependency {dependency}')
    expected['dev-dependencies'][dependency] = {'path': f'../{dependency}'}
    expected['features'][COMPANION_FEATURE] = []
    if read_toml(root / manifest) != expected:
        raise RuntimeError(f'{manifest} may only gain the dev-dependency {dependency} and the empty feature {COMPANION_FEATURE}')
    expected = read_toml(source / 'Cargo.lock')
    entries = [entry for entry in expected['package'] if entry['name'] == package]
    if len(entries) != 1:
        raise RuntimeError(f'unexpected pinned lock entries for {package}')
    entries[0]['dependencies'] = sorted([*entries[0]['dependencies'], dependency])
    if read_toml(root / 'Cargo.lock') != expected:
        raise RuntimeError(f'Cargo.lock may only gain {package} -> {dependency}')
    print(f'PASS: dependency audit, only the dev-dependency {package} -> {dependency} added')


def endpoint_harness(root):
    """A crate root for the ACTUAL endpoint and the ledger below it, at the paths the engine gives
    them. Only the protocol crate's error type is a stand-in."""
    modules = [('raw_payloads', 'connection_ledger', 'ledger'), ('net', 'early_configuration', 'early')]
    return '''#![allow(dead_code, unused_imports)]
extern crate self as sunrise_protocol;
#[derive(Debug)]
pub struct Error(String);
impl Error {
    pub fn new(message: impl Into<String>) -> Self { Self(message.into()) }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}
pub type Result<T> = std::result::Result<T, Error>;
''' + ''.join(f'pub mod {parent} {{ #[path = {json.dumps(str(root / contracts.PATHS[name]))}] pub mod {module}; }}\n'
              for parent, module, name in modules)


def run_dependency_free_tests(root, rustc, flags):
    """The endpoint's and the ledger's own tests, and the ACTUAL 1.21.1 packet table, with rustc alone."""
    print(run([rustc, '--version']).stdout.strip())
    executable = root / 'endpoint-tests'
    compile_test = [rustc, '--edition', '2024', '--test', *flags, '-o', executable]
    endpoint_test = root / 'endpoint_test.rs'
    endpoint_test.write_text(endpoint_harness(root))
    run([*compile_test, endpoint_test])
    print(run([executable]).stdout)
    table_test = root / 'table_test.rs'
    table_test.write_text('''#[derive(Clone, Copy)]
pub enum State { Handshake, Status, Login, Configuration, Play }
#[allow(dead_code)]
#[path = "crates/sunrise-protocol/src/adapter/v1_21_1.rs"] mod table;
#[test] fn directions_767() {
    assert_eq!(table::PROTOCOL, 767);
    assert_eq!(table::NAME, "1.21.1");
    assert_eq!(table::clientbound(State::Configuration)[1], Some(1));
    assert_eq!(table::serverbound(State::Configuration)[2], Some(2));
    assert_eq!(table::clientbound(State::Configuration)[14], Some(15));
    assert_eq!(table::serverbound(State::Configuration)[7], Some(7));
}
''')
    run([*compile_test, table_test])
    print(run([executable]).stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, help='clean checkout of the pinned Sunrise commit')
    parser.add_argument('--patch', type=Path, default=PATCH)
    parser.add_argument('--rustc', default=shutil.which('rustc'))
    parser.add_argument('--target')
    parser.add_argument('--linker')
    args = parser.parse_args()
    source, pin = args.source.resolve(), load_pin()
    verify(source, pin)
    if not args.rustc:
        raise RuntimeError('supply --rustc or install Rust')
    flags = (['--target', args.target] if args.target else []) \
        + (['-C', 'linker=' + args.linker] if args.linker else [])
    with tempfile.TemporaryDirectory(prefix='sunrise-integration-') as directory:
        root = Path(directory)
        names = apply_in_isolation(source, root, args.patch, pin, contracts.PATHS.values())
        check_dependencies(source, root, names)
        contracts.check(contracts.read(root))
        run_dependency_free_tests(root, args.rustc, flags)
        print('NOT EXECUTED here: full Sunrise configure/queued-writer and TCP framing tests; '
              'see check_full.py.')
        restore(source, root, args.patch, names)
    verify(source, pin)


if __name__ == '__main__':
    try:
        main()
    except RuntimeError as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
