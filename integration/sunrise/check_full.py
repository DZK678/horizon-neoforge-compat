#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Full pinned Sunrise + real companion check in a NEW disposable scratch tree.

The Sunrise counterpart of ../check_full.py, whose safety helpers it uses. It needs the
complete public source, native build dependencies and several GiB of free disk. Never
edits the supplied Sunrise or compatibility sources. Keeps its scratch outputs/logs on
failure; never calls git commit/push or starts a game/server.
"""
import argparse
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
if sys.path[0] != str(HERE.parent):
    sys.path.insert(0, str(HERE.parent))

import check_full as horizon
from sunrise import check

# The client library is `sunrise-client-lib`; its sources, unit tests included, are the
# `client_lib.rs` tree of crates/sunrise-client. Its dev-dependencies turn on every test
# feature its unit tests need, so `--no-default-features` (no sound) takes no other flag.
CLIENT = 'sunrise-client-lib'
CLIENT_MANIFEST = 'crates/sunrise-client-lib/Cargo.toml'
CLIENT_ROOT = 'crates/sunrise-client/src/client_lib.rs'
WHOLE_CLIENT = ['-p', 'sunrise-client', '--no-default-features', '--features', 'client']

# Library test suites, cheapest build first, and how many tests must pass in each: what the
# integrated port has. An ignored or missing test does not count. Never lower one to pass.
MINIMUM_PASSED = {
    ('sunrise-hooks', 'connection::'): 1,
    ('sunrise-reconnect', 'tests::'): 19,
    ('sunrise-mod-runtime', 'byte_channel::'): 16,
    ('sunrise-protocol', 'neoforge_configuration_framing_tests'): 25,
    ('sunrise-protocol', 'neoforge_command_tree_tests'): 8,
    ('sunrise-protocol', 'neoforge_attribute_tests'): 5,
    ('sunrise-protocol', 'adapter::'): 107,
    ('sunrise-protocol', 'connection::adapted_tests::'): 13,
    ('sunrise-protocol', 'item::v1_21_'): 9,
    ('sunrise-sim', 'raw_payloads::queued_writer::'): 32,
    ('sunrise-sim', 'raw_payloads::connection_ledger'): 6,
    (CLIENT, 'neoforge_compat_bridge::tests::'): 42,
    (CLIENT, 'early_configuration'): 17,
    (CLIENT, 'ordered_owner_tests'): 74,
    (CLIENT, 'launcher_runtime_tests'): 7,
    (CLIENT, 'explicit_bundle_tests'): 11,
    (CLIENT, 'net::tests::'): 43,
    (CLIENT, 'net::bundle_tests::'): 7,
    (CLIENT, 'net::mod_packet_tests::'): 6,
}


# The contracts are written against Horizon's names. Sunrise gives the retry policy to the launcher
# instead of building it in, leaves phase changes to the host's main thread, keeps `Writer` in its
# core crate, has no other adapter than 1.21.1's and decodes the login end that Horizon skips. Each call site is adapted in the scratch
# copy; another number of them refuses.
HORIZON_CALLS = [
    ('ManagedSession::launch(', 'crate::neoforge_contract_host::launch(', 4),
    ('for ev in managed.poll(Instant::now()) {',
     'for ev in managed.poll(Instant::now()).into_iter().filter_map(ManagedEvent::run_task) {', 1),
    ('horizon_protocol::buf::Writer', 'sunrise_core::vanilla_bytes::Writer', 4),
    # Sunrise decodes login_finished whole: uuid 0, name "P", no properties, strict errors.
    ('server.send(&[2]).unwrap();',
     'server.send(&[&[2; 1][..], &[0; 16], &[1, b\'P\', 0, 1]].concat()).unwrap();', 2),
    ('ServerVersion::V1_21_4', 'ServerVersion::Current', 1),
    ('Event::Reconfigured(_)', 'Event::Reconfigured { .. }', 1),
]
CONTRACT_HOST = '''
#[cfg(test)]
mod neoforge_contract_host {
    use crate::net::launcher_runtime::{LaunchConfig, ManagedSession};
    use sunrise_hooks::Hooks as _;
    pub(crate) fn launch(config: LaunchConfig) -> Result<ManagedSession, &'static str> {
        ManagedSession::launch_with_retries(config, sunrise_reconnect::HOOKS.retry_policy())
    }
}
'''


def adapt_horizon_calls(text):
    for horizon_call, sunrise_call, count in HORIZON_CALLS:
        if text.count(horizon_call) != count:
            raise RuntimeError(f'expected {count} Horizon call sites, found {text.count(horizon_call)}: {horizon_call}')
        text = text.replace(horizon_call, sunrise_call)
    return text


def wire_companion(scratch):
    """Compile the actual, unchanged companion as a module inside sunrise-client-lib. Its contract
    tests come along with their Horizon calls adapted."""
    companion = scratch / '_neoforge_companion'
    companion.mkdir()
    shutil.copyfile(horizon.HERE / 'compat_bridge.rs', companion / 'compat_bridge.rs')
    tests = adapt_horizon_calls((horizon.HERE / 'bridge_contract_tests.rs').read_text())
    (companion / 'bridge_contract_tests.rs').write_text(tests)
    manifest = scratch / CLIENT_MANIFEST
    text = manifest.read_text()
    core = 'horizon-neoforge-compat = { path = ' + json.dumps(str(horizon.COMPAT))
    # The core's test-only stock profile reaches the unit-test build ONLY through a
    # dev-dependency (resolver 2 keeps dev features out of normal builds).
    for section, dependency in [('[dependencies]\n', core + ' }\n'),
                                ('[dev-dependencies]\n', core + ', features = ["test-profile"] }\n')]:
        if text.count('\n' + section) != 1:
            raise RuntimeError(f'unexpected pinned client manifest: {section.strip()}')
        text = text.replace('\n' + section, '\n' + section + dependency)
    manifest.write_text(text)
    with (scratch / CLIENT_ROOT).open('a') as out:
        # The shared contract tests name the engine crates as Horizon does.
        out.write('\n#[cfg(test)]\nextern crate sunrise_protocol as horizon_protocol;\n'
                  '#[cfg(test)]\nextern crate sunrise_world as horizon_world;\n'
                  '#[path = ' + json.dumps(str(companion / 'compat_bridge.rs'))
                  + ']\npub mod neoforge_compat_bridge;\n' + CONTRACT_HOST)


def check_lock(before, after):
    """The Horizon lock audit, with Sunrise's client library in the client's place."""
    def renamed(lock):
        if any(package['name'] == 'horizon-client-lib' for package in lock['package']):
            raise RuntimeError('unexpected Horizon client in the Sunrise lock')
        return {**lock, 'package': [{**package, 'name': 'horizon-client-lib'} if package['name'] == CLIENT
                                    else package for package in lock['package']]}
    horizon.check_lock(renamed(before), renamed(after))


def copy_sources(source, scratch, files):
    scratch.mkdir()
    for name, mode, _ in files:
        original, copy = source / name, scratch / name
        copy.parent.mkdir(parents=True, exist_ok=True)
        if mode == '120000':
            copy.symlink_to(os.readlink(original))
        else:
            shutil.copy2(original, copy)


def isolated_environment(scratch):
    env = os.environ.copy()
    for key in ['SUNRISE_HOME', 'SUNRISE_LAUNCHER_HOME', 'XDG_DATA_HOME', 'XDG_CONFIG_HOME',
                'SUNRISE_LAUNCHER_TRASH', 'SUNRISE_LAUNCHER_CLIPBOARD', 'SUNRISE_LAUNCHER_DESKTOP', 'TMPDIR']:
        path = scratch / '_runtime' / key.lower()
        path.mkdir(parents=True, exist_ok=True)
        env[key] = str(path)
    env.update(SUNRISE_LAUNCHER_NO_SELF_UPDATE='1', SUNRISE_NO_AUDIO='1', SUNRISE_TELEMETRY_URL='off',
               CARGO_TARGET_DIR=str(scratch / 'target'), CARGO_INCREMENTAL='0',
               CARGO_PROFILE_DEV_DEBUG='0', CARGO_PROFILE_TEST_DEBUG='0')
    env.setdefault('CARGO_HOME', str(scratch / '_cargo_home'))
    return env


class Cargo:
    """Cargo in the scratch tree, logging everything it prints to full-check.log."""

    def __init__(self, scratch, command, target):
        self.scratch, self.command = scratch, command
        self.target = ['--target', target] if target else []
        self.env = isolated_environment(scratch)

    def _line(self, arguments):
        command = self.command + arguments[:1] + self.target + arguments[1:]
        print('+ ' + ' '.join(command), flush=True)
        return command

    def execute(self, arguments):
        command = self._line(arguments)
        with (self.scratch / 'full-check.log').open('a+') as log:
            log.write('+ ' + ' '.join(command) + '\n')
            log.flush()
            start = log.tell()
            subprocess.run(command, cwd=self.scratch, env=self.env, stdout=log,
                           stderr=subprocess.STDOUT, check=True)
            log.seek(start)
            return log.read()

    def test(self, package, test_filter, minimum):
        features = ['--features', check.COMPANION_FEATURE] if package == CLIENT else []
        output = self.execute(['test', '--locked', '--offline', '-p', package, '--no-default-features',
                               *features, '--lib', test_filter])
        horizon.verify_test_summary(output, f'{package} {test_filter}', minimum)

    def tree(self, selection, edges):
        command = self._line(['tree', '--offline', '--locked', *selection, '-e', edges,
                              '-i', 'horizon-neoforge-compat', '-f', '{p} [{f}]'])
        return subprocess.run(command, cwd=self.scratch, env=self.env, check=True, text=True,
                              stdout=subprocess.PIPE).stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path, nargs='?',
                        help='complete clean pinned checkout; required except for disk-only preflight')
    parser.add_argument('--scratch', type=Path, required=True, help='new directory; retained, not cleaned')
    parser.add_argument('--target', help='optional Cargo target; host toolchain still required')
    parser.add_argument('--cargo', default='cargo', help='the Cargo command, for example a wrapper that throttles it')
    parser.add_argument('--minimum-build-free-gib', type=float, default=3,
                        help='disk reservation after source copy, not a measured build-size promise')
    parser.add_argument('--disk-preflight-only', action='store_true',
                        help='check scratch filesystem before downloading inputs; no source/build validation')
    args = parser.parse_args()
    if args.source is None and not args.disk_preflight_only:
        parser.error('source is required unless --disk-preflight-only is used')
    scratch = args.scratch.resolve()
    if scratch.exists() or not scratch.parent.is_dir():
        raise RuntimeError('scratch must not exist; its parent must already exist')
    horizon.disk_preflight(scratch.parent, args.minimum_build_free_gib)
    if args.disk_preflight_only:
        print('Disk-only preflight passed lower bound. NO source, toolchain, dependency, '
              'compilation, engine/TCP or join checks executed; build fit is NOT guaranteed.')
        return
    source = args.source.resolve()
    if source == scratch or source in scratch.parents or scratch in source.parents:
        raise RuntimeError('scratch and source must be separate trees')
    pin = check.load_pin()
    check.verify(source, pin)
    names = check.patch_files(check.PATCH)
    files, missing = horizon.tracked_sources(source)
    size = sum(size for _, _, size in files)
    print(f'Preflight: {len(files)} verified source blobs, {len(missing)} missing; '
          f'{size:,} materialized source bytes', flush=True)
    if missing:
        raise RuntimeError('full build NOT STARTED: incomplete source; '
                           f'first missing paths: {missing[:3]}')
    horizon.disk_preflight(scratch.parent, args.minimum_build_free_gib, size)
    copy_sources(source, scratch, files)
    check.git_apply(scratch, check.PATCH, '--check')
    check.git_apply(scratch, check.PATCH)
    check.check_dependencies(source, scratch, names)
    cargo = Cargo(scratch, shlex.split(args.cargo), args.target)

    # Establish the locked graph with the patch, in the library and in the whole client that
    # uses it, before adding glue.
    library = ['-p', CLIENT, '--no-default-features']
    cargo.execute(['check', '--locked', *library])
    cargo.execute(['check', '--locked', *WHOLE_CLIENT])
    before = tomllib.loads((scratch / 'Cargo.lock').read_text())
    wire_companion(scratch)
    # Deliberate lock update ONLY for the new dependency-free local package.
    # Offline resolution prevents opportunistic updates; then audit every entry.
    cargo.execute(['check', '--offline', *library])
    check_lock(before, tomllib.loads((scratch / 'Cargo.lock').read_text()))
    tests = cargo.tree(library, 'normal,dev')
    for selection in (library, WHOLE_CLIENT):
        horizon.check_feature_isolation(cargo.tree(selection, 'normal'), tests)
    failed = []
    for (package, test_filter), minimum in MINIMUM_PASSED.items():
        try:
            cargo.test(package, test_filter, minimum)
        except (RuntimeError, subprocess.CalledProcessError) as error:
            print(f'FAILED: {error}', flush=True)
            failed.append(f'{package} {test_filter}')
    if failed:
        raise RuntimeError(f'{len(failed)} suites failed: ' + ', '.join(failed))
    check.verify(source, pin)
    print('PASS: full patched Sunrise client + actual companion typecheck, engine/TCP/vanilla-Sunrise tests, '
          'test-profile isolated to the unit-test build. NOT a NeoForge server join or semantic content validation.')


if __name__ == '__main__':
    try:
        main()
    except (RuntimeError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
