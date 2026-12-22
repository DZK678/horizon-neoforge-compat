#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Verify the pin, apply in isolation, check structure, run dependency-free Rust tests.
Never writes the supplied source checkout. Full engine tests are a separate step.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
PATCH = HERE / 'horizon-early-configuration.patch'
NET = 'crates/horizon-client/src/net.rs'
EARLY = 'crates/horizon-client/src/net/early_configuration.rs'
TABLE = 'crates/horizon-protocol/src/adapter/v1_21_1.rs'


def run(args, cwd=None, success=True):
    result = subprocess.run(list(map(str, args)), cwd=cwd, text=True,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if success and result.returncode:
        raise RuntimeError(f'{args}:\n{result.stdout}')
    return result


def verify(source):
    pin = json.loads((REPO / 'provenance/horizon.json').read_text())
    assert run(['git', '-C', source, 'rev-parse', 'HEAD']).stdout.strip() == pin['commit']
    for name, expected in pin['read_files'].items():
        assert hashlib.sha256((source / name).read_bytes()).hexdigest() == expected, name
    # Files used by this patch beyond the previous audit's manifest.
    extra = json.loads((HERE / 'source-hashes.json').read_text())
    for name, expected in extra.items():
        assert hashlib.sha256((source / name).read_bytes()).hexdigest() == expected, name
    print(f'PASS: HEAD {pin["commit"]}, {len(pin["read_files"])} provenance hashes + {len(extra)} integration hashes')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('--rustc', default=shutil.which('rustc'))
    parser.add_argument('--target')
    parser.add_argument('--linker')
    args = parser.parse_args()
    source = args.source.resolve()
    verify(source)
    assert args.rustc, 'supply --rustc or install Rust'
    with tempfile.TemporaryDirectory(prefix='horizon-integration-') as directory:
        root = Path(directory)
        # Only existing files required for application/testing, not a modified shared tree.
        patch_files = [line.split(' b/', 1)[1] for line in PATCH.read_text().splitlines()
                       if line.startswith('diff --git ')]
        for name in set(patch_files + [TABLE]):
            if (source / name).exists():
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source / name, root / name)
        run(['git', 'apply', '--check', PATCH], root)
        run(['git', 'apply', PATCH], root)
        assert run(['git', 'apply', '--check', PATCH], root, False).returncode != 0
        run(['git', 'apply', '--reverse', '--check', PATCH], root)
        print('PASS: clean application, reverse check, duplicate application refused')
        net = (root / NET).read_text()
        early = (root / EARLY).read_text()
        early_tests = (root / 'crates/horizon-client/src/net/early_configuration_tests.rs').read_text()
        conn_src = (root / 'crates/horizon-protocol/src/connection.rs').read_text()
        writer_src = (root / 'crates/horizon-client/src/net/queued_writer.rs').read_text()
        owner_src = (root / 'crates/horizon-client/src/net/ordered_owner.rs').read_text()
        owner_tests = (root / 'crates/horizon-client/src/net/ordered_owner_tests.rs').read_text()
        launcher_rt = (root / 'crates/horizon-client/src/net/launcher_runtime.rs').read_text()
        launcher_tests = (root / 'crates/horizon-client/src/net/launcher_runtime_tests.rs').read_text()
        reconnect_src = (root / 'crates/horizon-client/src/reconnect.rs').read_text()
        class Structure(unittest.TestCase):
            # These are deliberately external patch/ordering contract checks, not
            # substitutes for the included (full-dependency) engine runtime tests.
            def test_route_precedes_horizon_special_cases_and_generic_dispatch(self):
                body = net[net.index('fn configure_with_profile('):]
                positions = [body.index(x) for x in [
                    'ordered_owner::OrderedOwner::new(epoch, profile, None)',
                    'negotiation.initial()',
                    'cfg::Clientbound::CustomPayload(p) if owner.is_some()',
                    'p.channel == crate::build_mismatch::CHANNEL',
                    'let Some(p) = receive_application(']]
                self.assertEqual(positions, sorted(positions))
            def test_owner_epoch_bound_to_adapter_incarnation_before_loader_work(self):
                body = net[net.index('fn configure_with_profile('):]
                positions = [body.index(x) for x in [
                    'reader\n            .order_configuration()',
                    'ordered_owner::OrderedOwner::new(epoch, profile, None)',
                    '.configuration_fence()',
                    '.bind_adapter(fence)',
                    'negotiation.initial()',
                    'cfg::Clientbound::CustomPayload(p) if owner.is_some()']]
                self.assertEqual(positions, sorted(positions))
                # Early replies and keepalives admit under the epoch fence, never a
                # fresh capture; the fresh-capture route is only the fence-less case.
                self.assertIn('Some(fence) => writer.prepare_epoch_batch(bodies, fence)', net)
                self.assertIn('.send_prepared_batch(prepared)', net)
                self.assertEqual(body.count('.admission_fence()'), 4)
                self.assertIn('owner_fence.as_ref()', body)
            def test_explicit_profile_survives_play_reconfiguration_and_transfer(self):
                # Production play keeps the connection's explicit profile; the
                # profile-less play wrapper exists only for the engine's own tests.
                run_body = net[net.index('let registries = configure_with_profile('):net.index('/// One still-open bundle packet')]
                self.assertIn('receive_play_with_profile(', run_body)
                self.assertIn('explicit.as_ref(),\n    )\n}', run_body)
                self.assertIn('#[cfg(test)]\nfn receive_play(', net)
                play = net[net.index('fn receive_play_with_profile('):net.index('fn configure(')]
                start = play.split('play::Clientbound::StartConfiguration(_) => {', 1)[1].split('play::Clientbound::CookieRequest', 1)[0]
                self.assertIn('configure_with_profile(', start)
                self.assertNotIn('configure(\n', start.replace('configure_with_profile(', ''))
                self.assertIn('false,\n                    explicit,\n                )?', start)
                transfer = play.split('play::Clientbound::Transfer(p) => {', 1)[1]
                self.assertLess(transfer.index('if explicit.is_some()'), transfer.index('Event::Transfer {'))
                self.assertIn('play/transfer: explicit NeoForge profile must be reselected', transfer)
                # Re-entry must await the writer's FIFO barrier (the queued
                # acknowledgement's adapter transition) before ordering.
                cfg_body = net[net.index('fn configure_with_profile('):]
                self.assertLess(cfg_body.index('writer.barrier()?.wait(timeout)'), cfg_body.index('.order_configuration()'))
                self.assertIn('if let (false, Some(writer), Some(budget))', cfg_body)
                self.assertIn('WriteJob::Barrier(complete) => {', writer_src)
            def test_connection_ledger_spans_login_and_every_epoch(self):
                # ONE ledger per explicit connection, created before the handshake,
                # charged by login ingress before decoding and by every epoch.
                run_fn = net[net.index('fn run('):net.index('/// One still-open bundle packet')]
                self.assertLess(run_fn.index('ordered_owner::ExplicitConnection::new'), run_fn.index('handshake::Serverbound::Intention'))
                self.assertLess(run_fn.index('.set_read_deadline(Some(explicit.ledger.login_deadline()))'), run_fn.index('let profile = loop {'))
                login = run_fn.split('let profile = loop {', 1)[1]
                self.assertLess(login.index('.charge_login('), login.index('login::Clientbound::decode(id, &payload)'))
                self.assertEqual(net.count('ExplicitConnection::new'), 1)
                cfg_body = net[net.index('fn configure_with_profile('):]
                self.assertIn('ordered_owner::ConfigurationBudget::for_connection(', cfg_body)
                self.assertNotIn('ConfigurationBudget::new(', net)
                positions = [cfg_body.index(x) for x in [
                    'writer.barrier()?.wait(timeout)',
                    '.admit_configuration()',
                    '.order_configuration()',
                    'ordered_owner::OrderedOwner::new(epoch, profile, None)']]
                self.assertEqual(positions, sorted(positions))
                # Both-or-neither debit of epoch window and connection ledger.
                charge = owner_src[owner_src.index('pub(crate) fn charge(&self, packets: usize, bytes: usize)'):]
                debit = charge.index('ledger.debit(packets, bytes)')
                local_commit = charge.index('self.used.set(next)')
                self.assertLess(debit, local_commit)
                self.assertLess(charge.index('return Err(error);', debit), local_commit)
                ledger_debit = owner_src[owner_src.index('fn debit(&self, packets: usize, bytes: usize)'):]
                self.assertLess(ledger_debit.index('Self::next('), ledger_debit.index('state.used = next;'))
            def test_play_split_both_ways_and_generic_prepared_jobs(self):
                # This row must enter the configured play route on the full TCP
                # transform matrix and cover Horizon's prepared-packet queue too.
                for name in (
                    'owner_reassembles_negotiated_clientbound_play_split_once',
                    'owner_splits_negotiated_serverbound_play_reply_as_one_batch',
                    'owner_play_split_both_directions_cross_tcp_compression_encryption_matrix',
                    'owner_generic_play_jobs_are_phase_fenced_and_accounted_on_tcp_matrix',
                    'owner_play_split_refuses_wrong_phase_direction_recursive_and_phase_change',
                    'owner_play_split_idle_deadline_and_reconfiguration_reset',
                ):
                    self.assertIn(f'fn {name}()', owner_tests)
                self.assertIn('fn play_splitter(&self)', early)
                self.assertIn('fn play_split_grant(&self)', early)
                self.assertIn('prepare_play_outbound', owner_src)
                self.assertIn('serverbound_id(State::Play, sb::CUSTOM_PAYLOAD)', owner_src)
                self.assertIn('verify_fragments(&original, &fragments)', owner_src)
                self.assertIn('decode_reassembled_play', net)
                self.assertIn('incomplete_split_at_reconfiguration', net)
                self.assertIn('.prepare_play_batch(bodies, fence)', net)
                self.assertIn('.send_prepared_batch(prepared)', net)
                self.assertIn('pub(crate) fn prepare_packet(', writer_src)
                self.assertIn('capture_configuration_transition', writer_src)
                self.assertIn('configuration_order.capture_play()', writer_src)
                self.assertIn('preframed contents bypass ordered adapter routing', writer_src)
                self.assertIn('ledger.charge_play(1, bytes)', writer_src)
                self.assertIn('for wire in TCP_MATRIX', owner_tests)
            def test_transport_budgets_are_enforced_across_all_phases(self):
                # GOAL.md step 11: raw-wire observation + idle polling in
                # login/config/play (including unknown wire ids and empty
                # compressed frames), host pending byte ceiling bypassing blocked
                # heads, fallible envelope caps, and permit reservation before
                # ledger/budget debits.
                self.assertIn('pub fn recv_observed_polling(', conn_src)
                self.assertIn('Next::Empty => {', conn_src)
                self.assertIn('MAX_HOST_PENDING_BYTES', early)
                self.assertIn('Failure("host_pending_budget_exceeded")', early)
                self.assertIn(
                    'host_completions_enforce_pending_byte_budget_and_bypass_blocked_head',
                    early_tests,
                )
                self.assertIn('pub(crate) const MAX_BATCH_ENVELOPES: usize = 256;', owner_src)
                self.assertIn('"reply_envelope_limit"', owner_src)
                for needle in (
                    'pub(crate) fn prepare_epoch_batch(',
                    'fn reserve_bytes(',
                    'fn publish_batch(',
                    '"prepared batch from another writer"',
                ):
                    self.assertIn(needle, writer_src)
                emit_play = net[net.index('fn emit_play_bodies('):net.index('fn emit_early_bodies(')]
                self.assertLess(
                    emit_play.index('.prepare_play_batch(bodies, fence)'),
                    emit_play.index('ledger.charge_play('),
                )
                emit_early = net[net.index('fn emit_early_bodies('):net.index('fn emit_reply_batch(')]
                self.assertLess(
                    emit_early.index('prepare_epoch_batch(bodies, fence)'),
                    emit_early.index('budget.outbound('),
                )
                for name in (
                    'owner_unknown_wire_ids_and_empty_frames_charge_login_configuration_and_play',
                    'owner_play_split_idle_deadline_matrix_covers_slow_drip_fragments_and_replacement',
                    'owner_whole_batch_atomic_admission_under_backpressure_and_budget_limits',
                    'owner_batch_envelope_limit_and_fallible_admission_expose_zero_fragments',
                    'owner_play_serialized_split_emission_never_interleaves_concurrent_game_writes',
                ):
                    self.assertIn(f'fn {name}()', owner_tests)
            def test_host_completion_is_epoch_owned_and_awaited(self):
                # Asynchronous host work is begun through the epoch's own sink,
                # drained (fenced and charged) every loop iteration without further
                # server traffic, never overtaken by immediate replies, refused at
                # finish while pending, and closed (stale) before bridge reset.
                cfg_body = net[net.index('fn configure_with_profile('):]
                drain = cfg_body[cfg_body.index('.poll_idle()'):]
                self.assertLess(drain.index('.host_completions()'), drain.index('.admission_fence()'))
                self.assertLess(drain.index('.admission_fence()'), drain.index('emit_reply_batch('))
                self.assertIn('configuration/host: ', cfg_body)
                self.assertIn('self.host.park(replies)?', early)
                self.assertIn('Failure("pending_host_work")', early)
                finish = early[early.index('if self.host.outstanding() > 0 {\n            return Err(Failure("pending_host_work"));'):]
                self.assertLess(0, finish.index('self.bridge.finish()?'))
                drop = early[early.index("impl Drop for Endpoint<'_>"):]
                self.assertLess(drop.index('self.host.close()'), drop.index('self.bridge.reset()'))
                self.assertIn('fn bind_host(&mut self, host: HostCompletions)', early)
                self.assertIn('pub(crate) fn host_completions(', owner_src)
            def test_split_authority_is_negotiated_and_revocable(self):
                # A reassembler exists only from the bridge's negotiated inbound
                # grant plus the profile's installed handler (none by default);
                # the grant is re-read before every fragment and after every
                # bridge call, and fragments without it refuse before the bridge.
                self.assertIn('ordered_owner::OrderedOwner::new(epoch, profile, None)', net)
                self.assertIn('fn split_grant(&self) -> SplitGrant {\n        SplitGrant::None', early)
                self.assertIn('split: None,', early)
                receive = owner_src[owner_src.index('pub(crate) fn receive('):owner_src.index('pub(crate) fn dispatch(')]
                self.assertLess(receive.index('self.sync_split_grant()?'), receive.index('reassembler.receive(body, now)'))
                self.assertLess(receive.index('"split_not_negotiated"'), receive.index('.receive(channel, body)'))
                self.assertLess(receive.index('.receive(channel, body)'), receive.rindex('self.sync_split_grant()?'))
                sync = owner_src[owner_src.index('fn sync_split_grant('):]
                self.assertIn('(SplitAuthority::Ungranted, true)', sync)
                self.assertIn('if let Some(handler) = &self.split', sync)
                self.assertIn('split_grant_revoked_during_assembly', sync)
            def test_split_authority_is_per_phase_handler_backed_and_never_inferred(self):
                # GOAL.md step 10: every phase/direction split handler defaults to
                # None, play exit clears the committed grant, incomplete config
                # split refuses at finish, sticky play revocations and post-finish
                # grant re-reads hold, prepare_play_outbound validates batches,
                # and the three phase/direction/inference tests are present.
                for needle in (
                    'fn reassembler(&self) -> Option<Box<dyn Reassembly>>',
                    'fn play_reassembler(&self) -> Option<Box<dyn Reassembly>>',
                    'fn play_splitter(&self) -> Option<Box<dyn Splitting>>',
                    'pub(crate) fn committed_play_split_grant(&self) -> SplitGrant',
                ):
                    self.assertIn(needle, early)
                for needle in (
                    '.and_then(|handler| handler.play_reassembler())',
                    'play_split_handler_not_installed',
                    'struct PlayGrantDropGuard',
                ):
                    self.assertIn(needle, net)
                for needle in (
                    'incomplete_split_at_finish',
                    'play_inbound_revoked',
                    'play_outbound_revoked',
                    'committed_play_split_grant()',
                    'reply_count_limit',
                    'reply_split_size_limit',
                    'valid_id(&reply.channel)',
                ):
                    self.assertIn(needle, owner_src)
                for name in (
                    'owner_split_authority_requires_matching_phase_and_direction_host_handlers',
                    'owner_split_authority_never_infers_from_registration_common_or_threshold',
                    'owner_split_authority_refuses_incomplete_config_split_at_finish_and_sticky_play_revocation',
                ):
                    self.assertIn(f'fn {name}()', owner_tests)
            def test_outbound_split_is_negotiated_verified_and_atomic(self):
                # Over-limit replies need the negotiated serverbound grant AND an
                # installed splitter (none by default); bridges never emit raw
                # split replies; every runtime emission site prepares the batch
                # (encode once, split once, verify) before its single admission.
                self.assertIn('fn splitter(&self) -> Option<Box<dyn Splitting>> {\n        None', early)
                validate = early[early.index('fn validate_batch('):early.index('pub(crate) fn outbound_split_ready(')]
                self.assertLess(validate.index('"raw_split_reply"'), validate.index('"reply_split_not_negotiated"'))
                self.assertIn('self.outbound_split_granted()', validate)
                prepare = owner_src[owner_src.index('pub(crate) fn prepare_outbound('):owner_src.index('pub(crate) fn dispatch(')]
                self.assertIn('self.sync_split_grant()?', prepare)
                self.assertLess(prepare.index('self.outbound_revoked'), prepare.index('splitter\n                .encode('))
                self.assertLess(prepare.index('.encode(&original)'), prepare.index('verify_fragments(&original, &fragments)'))
                self.assertEqual(net.count('.prepare_outbound(replies)'), 3)
                self.assertEqual(net.count('emit_reply_batch(\n'), 4)
                self.assertIn('fn verify_fragments(', owner_src)
            def test_split_runs_on_tcp_compression_encryption_matrix(self):
                # Both split directions run on the actual configure route over
                # real TCP for every compression x encryption combination.
                self.assertIn('fn owner_split_both_directions_over_tcp_compression_encryption_matrix()', owner_tests)
                matrix = owner_tests[owner_tests.index('const TCP_MATRIX'):owner_tests.index('fn configured_pair_over(')]
                for c in ('false', 'true'):
                    for e in ('false', 'true'):
                        self.assertIn(f'compressed: {c},\n        encrypted: {e},', matrix)
                case = owner_tests[owner_tests.index('fn owner_split_both_directions_over_tcp'):]
                self.assertIn('for wire in TCP_MATRIX', case)
                self.assertIn('run_scripted_case_over(', case)
                # The harness builds every TCP pair through configured_pair_over's
                # transport setup (with an external socket clone kept alongside).
                self.assertIn('configured_pair_with_external(wire)', owner_tests)
                self.assertIn('let (client, peer, _external) = configured_pair_with_external(wire);', owner_tests)
            def test_idle_deadline_is_absolute_and_replaced_per_assembly(self):
                # Idle deadline row: the real reassembler's absolute assembly
                # deadline fires on the actual configure route with no further
                # packet, ordinary traffic/fragments cannot extend it, and the
                # read-timeout wake drives it.
                self.assertIn('fn owner_idle_deadline_is_absolute_and_replaced_per_assembly()', owner_tests)
                case = owner_tests[owner_tests.index('fn owner_idle_deadline_is_absolute'):]
                case = case[:case.index('/// Terminal cleanup row')]
                for name in ('silent', 'ordinary_traffic', 'more_fragments', 'duplicate_first', 'replaced'):
                    self.assertIn(f'"{name}",', case)
                self.assertIn('std::iter::once(Wire::Pipe).chain(TCP_MATRIX)', case)
                self.assertIn('"split assembly timeout"', case)
                self.assertIn('Box::new(ScaledReassembly(Reassembler::new()))', owner_tests)
                self.assertIn('MAX_ASSEMBLY_MILLIS', owner_tests)
                self.assertIn('.set_read_timeout(Some(Duration::from_millis(100)))', net)
                self.assertIn('format!("configuration/idle: {error}")', net)
                self.assertIn('// Ordinary traffic cannot postpone the absolute assembly deadline.\n        self.poll_idle()?;', owner_src)
            def test_terminal_cleanup_matrix_closes_external_socket(self):
                # Terminal cleanup row: every failure class over the TCP matrix
                # ends in one cause, and the shared harness proves an externally
                # owned clone of the socket is closed, not just the engine's own.
                self.assertIn('fn owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause()', owner_tests)
                case = owner_tests[owner_tests.index('fn owner_terminal_cleanup_matrix_closes'):]
                case = case[:case.index('\n    }\n}\n')]
                for name in ('unsupported', 'malformed', 'unnegotiated', 'admission', 'raw_write', 'revoked', 'timeout'):
                    self.assertIn(f'"{name}",', case)
                self.assertIn('for wire in TCP_MATRIX', case)
                self.assertIn('assert_external_socket_closed(external, wire)', owner_tests)
                self.assertIn('fn configured_pair_with_external(', owner_tests)
                self.assertIn('self.reader.shutdown();', net)
                self.assertIn('enabled: early_profile.is_some(),', net)
            def test_opt_in_and_offer_suppression(self):
                self.assertIn('if early_profile.is_none()\n        && payloads.local.has_mod_declarations()', net)
                self.assertIn('early_profile: Option<early_configuration::Profile>', net)
                self.assertIn('c.adapt(horizon_protocol::adapter::ServerVersion::V1_21_1)', net)
                branch = net.split('if owner.is_some() => {', 1)[1].split('p.channel == crate::build_mismatch::CHANNEL')[0]
                self.assertNotIn('send_control(', branch)
                self.assertNotIn('receive_application(', branch)
            def test_finish_is_before_horizon_accept_and_writer_transition(self):
                body = net.split('cfg::Clientbound::FinishConfiguration(_) => {', 1)[1]
                self.assertLess(body.index('owner.finish()'), body.index('negotiation.finish_allowing_silent_peer()'))
                self.assertLess(body.index('owner.finish()'), body.index('w.transition_protocol('))
                # The owner's refusal returns before any vanilla finish. Past it,
                # GOAL.md step 29 allows play only for an explicit verified-baseline
                # profile whose bridge finished all 4 stock tasks cleanly (or unit-test
                # test_play). Unverified profiles still hit the fallback latch.
                self.assertIn('if let Err(error) = owner.finish() {\n'
                              '                        return Err(Reason::plain(format!("configuration/finish: {error}")));\n'
                              '                    }', body)
                self.assertIn('if early_transport.enabled {', body)
                self.assertEqual(net.count('early_transport.enabled = false'), 1)
                self.assertIn('modded_play_boundary_not_implemented', early)
                self.assertEqual(early.count('Err(Failure("modded_play_boundary_not_implemented"))'), 1)
                for needle in ['verified_play_gate: bool,',
                               'verified_play_gate: false,',
                               'pub fn with_verified_play_gate(mut self) -> Result<Self> {',
                               'if self.profile.verified_play_gate {\n            self.bridge.play_committed();\n            return Ok(());\n        }',
                               '#[cfg(test)]\n    test_play: bool,',
                               '#[cfg(test)]\n            test_play: false,',
                               '#[cfg(test)]\n    pub(crate) fn with_test_only_play(mut self) -> Self {',
                               '#[cfg(test)]\n        if self.profile.test_play {\n            self.bridge.play_committed();\n            return Ok(());\n        }']:
                    self.assertIn(needle, early)
                self.assertEqual(early.count('test_play'), 4)
                self.assertIn('self.bridge.reset()', early)
            def test_plug_route_is_test_only_and_precedes_generic_play_routing(self):
                # GOAL.md steps 4-5 & 29: PlugRoute is consulted before Horizon's
                # generic application routing and passthrough event, and commits
                # only after the bridge's own verified finish succeeded.
                play = net[net.index('fn receive_play_with_profile('):net.index('/// Hands the game an event it must not lose')]
                arm = 'play::Clientbound::CustomPayload(p)\n                if explicit\n                    .and_then(|e| e.profile.plug_route())'
                self.assertEqual(net.count(arm), 1)
                self.assertLess(play.index(arm), play.index('play::Clientbound::CustomPayload(payload) => {'))
                self.assertLess(play.index('p.channel == crate::lod_net::CHANNEL'), play.index(arm))
                self.assertEqual(net.count('plug_route()'), 2)
                for needle in ['pub trait PlugRoute: Send + Sync {',
                               'fn clear(&self) {}',
                               'fn clear_if_token(&self, token: u64)',
                               'plug_route: Option<Arc<dyn PlugRoute>>,',
                               'plug_route: None,',
                               'pub fn with_plug_route(',
                               'pub fn plug_route(&self)',
                               'fn play_committed(&mut self) {}',
                               'fn play_route_token(&self) -> Option<u64>']:
                    self.assertIn(needle, early)
                self.assertIn("impl Drop for ExplicitConnection<'_>", owner_src)
                self.assertIn('self.clear_play_plug();', owner_src)
                self.assertIn('route.clear_if_token(token);', owner_src)
                self.assertEqual(early.count('plug_route'), 6)
                self.assertEqual(early.count('play_committed'), 3)
                finish = early[early.index('pub(crate) fn finish(&mut self) -> Result<()> {'):]
                self.assertLess(finish.index('self.bridge.finish()?;'), finish.index('self.bridge.play_committed();'))
                self.assertLess(finish.index('self.bridge.play_committed();'), finish.index('Err(Failure("modded_play_boundary_not_implemented"))'))
            def test_default_reconfiguration_still_uses_original_path(self):
                # Reconfiguration passes the connection's own profile: None for every
                # default connection, so it is the same profile-less configure path.
                body = net.split('play::Clientbound::StartConfiguration(_) => {', 1)[1]
                self.assertIn('let registries = configure_with_profile(', body)
                self.assertIn('if early_profile.is_none()\n        && payloads.local.has_mod_declarations()', net)
                self.assertIn('resources,\n        payloads,\n        initial,\n        None,', net)
            def test_transport_runtime_direct_framing_and_awaited_write_failure_cleanup(self):
                # GOAL.md step 12 (transport-runtime): pre-mapped split/prepared
                # batches enter direct framing ONLY with authority and a phase
                # fence (never ordinary adapter translation twice), writes are
                # awaited, and worker/write failures fail the ledger and close
                # the socket without ack.
                for needle in [
                    'pub fn send_configuration_direct_batch(',
                    'pub fn send_play_direct_batch(',
                    'direct configuration batch cannot finish',
                    'direct play batch cannot change phase',
                    'direct_configuration_and_play_batches_frame_without_second_translation_and_refuse_phase_changes',
                    'direct_batch_mid_write_failure_closes_transport_and_blocks_later_writes',
                ]:
                    self.assertIn(needle, conn_src)
                for needle in [
                    'pub(crate) fn prepare_direct_epoch_batch(',
                    'pub(crate) fn prepare_direct_play_batch(',
                    'writer.send_configuration_direct_batch(&bodies, fence)',
                    'writer.send_play_direct_batch(&bodies, fence)',
                    'unfenced direct batch',
                    'ledger.fail();',
                ]:
                    self.assertIn(needle, writer_src)
                for needle in [
                    'pub(crate) enum PreparedOutbound {',
                    'encode_wire_configuration_custom_payload(',
                    'encode_wire_play_custom_payload(',
                    'Ok(PreparedOutbound::Direct(out))',
                    'Ok(PreparedOutbound::Direct(output))',
                ]:
                    self.assertIn(needle, owner_src)
                for needle in [
                    'fn emit_direct_early_bodies(',
                    'fn emit_direct_play_bodies(',
                    'ordered_owner::PreparedOutbound::Direct(bodies)',
                ]:
                    self.assertIn(needle, net)
                direct_early = net[net.index('fn emit_direct_early_bodies('):net.index('fn emit_reply_batch(')]
                self.assertLess(
                    direct_early.index('prepare_direct_epoch_batch('),
                    direct_early.index('budget.outbound('),
                )
                self.assertLess(
                    direct_early.index('budget.outbound('),
                    direct_early.index('send_prepared_batch('),
                )
                self.assertIn('receipt.wait(timeout)', direct_early)
                direct_play = net[net.index('fn emit_direct_play_bodies('):net.index('fn emit_direct_early_bodies(')]
                self.assertLess(
                    direct_play.index('prepare_direct_play_batch('),
                    direct_play.index('ledger.charge_play('),
                )
                self.assertLess(
                    direct_play.index('ledger.charge_play('),
                    direct_play.index('send_prepared_batch('),
                )
                self.assertIn('receipt.wait(EARLY_WRITE_TIMEOUT)', direct_play)
                for test_name in [
                    'owner_direct_framing_route_requires_authority_and_never_double_translates',
                    'owner_awaited_write_failure_in_configuration_closes_socket_and_resets_loader_without_ack',
                    'owner_awaited_write_failure_in_play_closes_socket_and_revokes_play_split_without_ack',
                    'owner_direct_batch_admission_refuses_unfenced_stale_and_wrong_writer_batches',
                ]:
                    self.assertIn(f'fn {test_name}()', owner_tests)
            def test_launcher_runtime_preserves_profile_across_reconnect_transfer_and_reconfiguration(self):
                # GOAL.md step 25 (launcher): explicit profiles survive
                # reconnect, allowlisted transfer, and reconfiguration without
                # falling back to profile-less Session helpers.
                for needle in [
                    'pub const MAX_TRANSFER_HOPS: u8 = 8;',
                    'pub struct TransferTarget',
                    'pub enum TransferPolicy',
                    'pub struct PendingTransfer',
                    'pub fn with_transfer_targets(',
                    'pub fn allows_transfer(',
                    'pub fn matches_identity(',
                    'with_task_timeout(',
                    'with_reconnect_max_attempts(',
                    'task_timeout(',
                    'reconnect_max_attempts(',
                ]:
                    self.assertIn(needle, early)
                self.assertIn('configuration_task_timeout', owner_src)
                for needle in [
                    'pub mod launcher_runtime;',
                    'pub fn connect_neoforge_lan(',
                    'pub fn connect_neoforge_transferred(',
                    'pub fn take_neoforge_transfer(',
                    'fn run_with_transfer(',
                    'fn store_explicit_cookie(',
                    'incomplete_split_at_transfer',
                ]:
                    self.assertIn(needle, net)
                for needle in [
                    '"disconnect.transfer"',
                    '"neoforge.network."',
                    '"unsupported common network version"',
                    'pub fn max_attempts(',
                    'pub fn connecting_neoforge(',
                    'pub fn neoforge_profile(',
                ]:
                    self.assertIn(needle, reconnect_src)
                for needle in [
                    'Session::connect_neoforge(',
                    'Session::connect_neoforge_lan(',
                    'Session::connect_neoforge_transferred(',
                ]:
                    self.assertIn(needle, launcher_rt)
                for forbidden in [
                    'Session::connect(',
                    'Session::connect_lan(',
                    'Session::connect_transferred(',
                ]:
                    self.assertNotIn(forbidden, launcher_rt)
                for test_name in [
                    'launcher_full_lifecycle_reconfig_transfer_cookies_and_reconnect_preserve_profile',
                    'launcher_configuration_transfer_preserves_profile_and_cookies',
                    'launcher_transfer_hop_limit_and_unattested_target_refuse_without_vanilla_fallback',
                    'launcher_default_refuse_transfer_and_partial_split_transfer_refuse',
                    'launcher_production_finish_refusal_never_enters_play_or_auto_reconnects',
                    'launcher_lan_reconnect_manual_reconnect_and_drop_cleanup',
                    'launcher_enforces_task_timeout_and_reconnect_max_attempts_budget',
                ]:
                    self.assertIn(f'fn {test_name}()', launcher_tests)
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(Structure)
        assert unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful()
        flags = []
        if args.target:
            flags += ['--target', args.target]
        if args.linker:
            flags += ['-C', 'linker=' + args.linker]
        print(run([args.rustc, '--version']).stdout.strip())
        executable = root / 'endpoint-tests'
        run([args.rustc, '--edition', '2021', '--test', root / EARLY, *flags, '-o', executable])
        print(run([executable]).stdout)
        # Compile the ACTUAL pinned generated packet table, not a Python model.
        table_test = root / 'table_test.rs'
        table_test.write_text('''#[derive(Clone, Copy)]
pub enum State { Handshake, Status, Login, Configuration, Play }
#[path = "crates/horizon-protocol/src/adapter/v1_21_1.rs"] mod table;
#[test] fn directions_767() {
    assert_eq!(table::PROTOCOL, 767);
    assert_eq!(table::NAME, "1.21.1");
    assert_eq!(table::clientbound(State::Configuration)[1], Some(1));
    assert_eq!(table::serverbound(State::Configuration)[2], Some(2));
    assert_eq!(table::clientbound(State::Configuration)[14], Some(15));
    assert_eq!(table::serverbound(State::Configuration)[7], Some(7));
}
''')
        run([args.rustc, '--edition', '2021', '--test', table_test, *flags, '-o', executable])
        print(run([executable]).stdout)
        print('NOT EXECUTED here: full Horizon configure/queued-writer and TCP framing tests; see README.')
        run(['git', 'apply', '--reverse', PATCH], root)
        for name in patch_files:
            if (source / name).exists():
                assert (source / name).read_bytes() == (root / name).read_bytes(), name
        print('PASS: exact restoration after reverse application')
    verify(source)


if __name__ == '__main__':
    main()
