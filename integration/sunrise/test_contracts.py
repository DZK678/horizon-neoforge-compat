# SPDX-License-Identifier: MIT
"""The structure contracts accept the reference design and refuse a broken one.

No engine is needed: the sources are the code the Horizon patch adds, renamed, and where
Sunrise's own design differs a small sketch of the expected order."""
import io
from pathlib import Path
import tempfile
import unittest

from sunrise import contracts

HORIZON_PATCH = Path(__file__).resolve().parents[1] / 'horizon-early-configuration.patch'

# Only what Sunrise orders differently from Horizon (net.rs of the pin): it offers nothing first,
# finishes on the main thread, and hands a transfer to a queue.
SKETCH = '''
fn run(early_profile: Option<early_configuration::Profile>) {
    if early_profile.is_some() { c.adapt(sunrise_protocol::adapter::ServerVersion::V1_21_1); }
    let explicit = early_profile.map(ordered_owner::ExplicitConnection::new);
    c.reader.set_read_deadline(Some(explicit.ledger.login_deadline()));
    c.send(&handshake::Serverbound::Intention(x));
    let profile = loop {
        explicit.ledger.charge_login(bytes)?;
        login::Clientbound::decode(id, &payload)?;
    };
    if early_profile.is_none() { native_client_identity(&mut c)?; }
    let registries = configure_with_profile(true, early_profile);
    receive_play_with_profile(explicit.as_ref(),)
}
fn report_connection_end() {}
fn receive_play_with_profile() {
    match packet {
        play::Clientbound::StartConfiguration(_) => {
            send.send_wait(Event::Reconfiguring(Box::new(change)))?;
            configure_with_profile(false, explicit)?;
        }
        play::Clientbound::CookieRequest(q) => {}
        play::Clientbound::Transfer(p) => {
            if explicit.is_some() {
                return Err("play/transfer: explicit NeoForge profile must be reselected");
            }
            io.common.queue_transfer(send, p)?
        }
    }
}
fn configure_with_profile() {
    if let (false, Some(writer), Some(budget)) = (initial, w, b) { writer.barrier()?.wait(timeout)?; }
    ordered_owner::ConfigurationBudget::for_connection(x).admit_configuration()?;
    let epoch = reader.order_configuration()?;
    let owner = ordered_owner::OrderedOwner::new(epoch, profile, None)?;
    match packet {
        cfg::Clientbound::CustomPayload(p) if owner.is_some() => { owner.receive(p)?; }
        cfg::Clientbound::CustomPayload(p) if p.channel == sunrise_protocol::payload_negotiation::CHANNEL => {}
        cfg::Clientbound::CustomPayload(p) if p.channel == crate::content_identity::CHANNEL => {}
        cfg::Clientbound::CustomPayload(p) => { let Some(p) = receive_application(p)?; }
        cfg::Clientbound::FinishConfiguration(_) => {
            if let Err(error) = owner.finish() {
                return Err(Reason::plain(format!("configuration/finish: {error}")));
            }
            let play = if negotiation.accepted().is_some() { payloads.prepare_play() };
            send.send_wait(Event::FinishConfiguration(play))?;
            if early_transport.enabled { early_transport.enabled = false; }
        }
    }
}
'''
LEDGER = '''
pub struct ConnectionLimits; pub struct ConnectionLedger;
fn debit(&self, packets: usize, bytes: usize) { let next = Self::next(a, b)?; state.used = next; }
'''
OWNER = '''
pub(crate) use crate::raw_payloads::connection_ledger::{ConnectionLedger, ConnectionLimits};
fn charge(&self, packets: usize, bytes: usize) {
    if let Err(error) = ledger.debit(packets, bytes) { return Err(error); }
    self.used.set(next);
}
'''


def reference():
    """The Horizon patch's added code and its context, under the port's names."""
    patch = HORIZON_PATCH.read_text().replace('horizon', 'sunrise').replace('Horizon', 'Sunrise')
    files = {}
    for section in patch.split('diff --git a/')[1:]:
        lines = section.splitlines()
        files[lines[0].split(' ', 1)[0]] = '\n'.join(
            line[1:] for line in lines if line[:1] in ('+', ' ') and not line.startswith('+++'))
    net = 'crates/sunrise-client/src/net'
    sources = {name: files.get(path, '') for name, path in contracts.PATHS.items()}
    # The hunks leave out this function's unchanged first line.
    sources['writer'] = 'fn prepare_packet(' + files[f'{net}/queued_writer.rs']
    sources['reconnect_policy'] = files['crates/sunrise-client/src/reconnect.rs']
    return sources


def holds(test, sources):
    """Whether one contract accepts `sources`; the files it does not name are empty."""
    sources = {name: contracts.Source(name, contracts.squash(sources.get(name, ''))) for name in contracts.PATHS}
    case = type('One', (contracts.Structure,), {'sources': sources})
    result = unittest.TestResult()
    case('test_' + test).run(result)
    if result.errors:
        raise AssertionError(result.errors[0][1])
    return result.wasSuccessful()


class SquashTests(unittest.TestCase):
    def test_layout_and_comments_do_not_count(self):
        self.assertEqual(contracts.squash('f(\n    a, // first\n    /* b */ b,\n)'), contracts.squash('f(a, b)'))

    def test_literals_are_kept_whole(self):
        code = '''g("a // b", r#"c " d"#, '"', b' ') // gone'''
        self.assertEqual(contracts.squash(code), '''g("a // b",r#"c " d"#,'"',b' ')''')

    def test_lifetimes_are_not_literals(self):
        self.assertEqual(contracts.squash("fn f<'a, 'b>(x: &'a str) // '"), "fnf<'a,'b>(x:&'astr)")


class SourceTests(unittest.TestCase):
    source = contracts.Source('it', contracts.squash('one(); two(); // three();\n one(); say("a b");'))

    def test_missing_and_commented_code_refuse(self):
        self.source.has('one()', 'two()')
        for needle in ('three()', 'four()'):
            with self.subTest(needle=needle), self.assertRaisesRegex(AssertionError, 'it lacks'):
                self.source.has(needle)

    def test_order_uses_first_occurrences_and_refuses_ties(self):
        self.source.in_order('one()', 'two()')
        for needles in (('two()', 'one()'), ('one()', 'one()')):
            with self.subTest(needles=needles), self.assertRaisesRegex(AssertionError, 'out of order'):
                self.source.in_order(*needles)

    def test_lacks_and_says(self):
        self.source.lacks('three()')
        self.source.says('a b')
        with self.assertRaisesRegex(AssertionError, 'must not contain'):
            self.source.lacks('two ()')
        with self.assertRaisesRegex(AssertionError, 'never says'):
            self.source.says('ab')


class ReadTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name, path in contracts.PATHS.items():
            self.write(path, f'fn {name}() {{}}')

    def write(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text)

    def test_a_split_module_is_read_whole_and_only_once(self):
        self.write('crates/sunrise-protocol/src/connection/order.rs', 'fn order() {}')
        self.write('crates/sunrise-client/src/net/ordered_owner/split.rs', 'fn split() {}')
        self.write('crates/sunrise-client/src/net/emit.rs', 'fn emit() {}')
        sources = contracts.read(self.root)
        sources['connection'].has('fn connection()', 'fn order()')
        sources['owner'].has('fn owner()', 'fn split()')
        sources['net'].has('fn net()', 'fn emit()')
        sources['net'].lacks('fn split()', 'fn owner()', 'fn early()')

    def test_net_contracts_never_see_unit_tests(self):
        self.write(contracts.PATHS['net'], 'fn net() {}\n#[cfg(test)]\nmod tests { fn fake() {} }')
        self.write('crates/sunrise-client/src/net/bundle_tests.rs', 'fn fake() {}')
        contracts.read(self.root)['net'].lacks('fn fake()')

    def test_a_missing_file_refuses(self):
        (self.root / contracts.PATHS['ledger']).unlink()
        with self.assertRaisesRegex(RuntimeError, 'patched tree lacks.*connection_ledger'):
            contracts.read(self.root)


class ReferenceTests(unittest.TestCase):
    """Contracts on code the port carries over: they hold for it, and for no weakened form."""

    @classmethod
    def setUpClass(cls):
        cls.sources = reference()

    def refuses(self, test, name, old, new=''):
        text = self.sources[name]
        self.assertIn(old, text)
        self.assertFalse(holds(test, {**self.sources, name: text.replace(old, new)}), f'{test} missed {old!r}')

    def test_carried_over_contracts_hold(self):
        for test in ('owner_epoch_bound_to_adapter_incarnation_before_loader_work',
                     'play_split_both_ways_and_generic_prepared_jobs',
                     'transport_budgets_are_enforced_across_all_phases',
                     'host_completion_is_epoch_owned_and_awaited',
                     'split_authority_is_negotiated_and_revocable',
                     'split_authority_is_per_phase_handler_backed_and_never_inferred',
                     'outbound_split_is_negotiated_verified_and_atomic',
                     'split_runs_on_tcp_compression_encryption_matrix',
                     'idle_deadline_is_absolute_and_replaced_per_assembly',
                     'terminal_cleanup_matrix_closes_external_socket',
                     'plug_route_precedes_generic_play_routing',
                     'transport_runtime_direct_framing_and_awaited_write_failure_cleanup',
                     'launcher_runtime_preserves_profile_across_reconnect_transfer_and_reconfiguration'):
            with self.subTest(test=test):
                self.assertTrue(holds(test, self.sources))

    def test_weakened_code_refuses(self):
        for test, name, old, new in [
                ('split_authority_is_negotiated_and_revocable', 'early', 'split: None,', 'split: default_split(),'),
                ('outbound_split_is_negotiated_verified_and_atomic', 'owner', 'verify_fragments(&original, &fragments)', 'true'),
                ('split_runs_on_tcp_compression_encryption_matrix', 'owner_tests', 'encrypted: true,', 'encrypted: false,'),
                ('transport_budgets_are_enforced_across_all_phases', 'owner', 'usize = 256;', 'usize = 4096;'),
                ('launcher_runtime_preserves_profile_across_reconnect_transfer_and_reconfiguration', 'launcher',
                 'Session::connect_neoforge_lan(', 'Session::connect_lan('),
                ('terminal_cleanup_matrix_closes_external_socket', 'net', 'self.reader.shutdown();', '// self.reader.shutdown();'),
                ('host_completion_is_epoch_owned_and_awaited', 'early', 'self.host.close();', '')]:
            with self.subTest(test=test):
                self.refuses(test, name, old, new)

    def test_a_removed_or_disabled_test_refuses(self):
        name = 'owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause'
        self.refuses('terminal_cleanup_matrix_closes_external_socket', 'owner_tests',
                     f'#[test]\n    fn {name}()', f'#[test]\n    #[ignore]\n    fn {name}()')


class SunriseOrderTests(unittest.TestCase):
    """Contracts where Sunrise differs from Horizon."""

    def setUp(self):
        early = reference()['early']
        self.sources = {
            'net': SKETCH, 'ledger': LEDGER, 'owner': OWNER, 'early': early,
            'writer': 'WriteJob::Barrier(complete) => {}',
            'config_main': 'transition(&cfg::Serverbound::FinishConfiguration(Empty).encode())'}

    def refuses(self, test, name, *changes):
        self.assertTrue(holds(test, self.sources), test)
        text = self.sources[name]
        for old, new in changes:
            self.assertIn(old, text)
            text = text.replace(old, new)
        self.assertFalse(holds(test, {**self.sources, name: text}), f'{test} missed {changes}')

    def test_finish_gate_cannot_move_behind_the_vanilla_finish_or_disappear(self):
        test = 'finish_is_before_sunrise_accept_and_writer_transition'
        self.refuses(test, 'net', ('owner.finish()', 'later()'))
        self.refuses(test, 'net', ('if let Err(error) = owner.finish()', 'negotiation.accepted(); if let Err(error) = owner.finish()'))
        self.refuses(test, 'net', ('payloads.prepare_play()', 'x(cfg::Serverbound::FinishConfiguration(Empty), payloads.prepare_play())'))
        self.refuses(test, 'early', ('Err(Failure("modded_play_boundary_not_implemented"))', 'Ok(())'))
        self.refuses(test, 'early', ('            verified_play_gate: false,', '            verified_play_gate: true,'))

    def test_neoforge_stays_opt_in(self):
        test = 'opt_in_and_offer_suppression'
        self.refuses(test, 'net', ('if early_profile.is_none() {', '{'))
        self.refuses(test, 'net', ('fn report', 'fn other() { c.adapt(guess); } fn report'))
        self.refuses(test, 'net', ('owner.receive(p)?;', 'receive_application(p)?;'))

    def test_owner_route_comes_first(self):
        self.refuses('route_precedes_sunrise_special_cases_and_generic_dispatch', 'net',
                     ('CustomPayload(p) if owner.is_some()', 'Later(p)'),
                     ('CustomPayload(p) => {', 'CustomPayload(p) if owner.is_some() => {}\n CustomPayload(p) => {'))

    def test_ledger_is_one_and_lives_below_the_client(self):
        self.refuses('connection_ledger_lives_below_the_client', 'owner', ('pub(crate) use', 'struct ConnectionLedger; use'))
        self.refuses('connection_ledger_lives_below_the_client', 'ledger', ('pub struct ConnectionLimits;', 'pub struct ConnectionLimits; use sunrise_client::x;'))
        spans = 'connection_ledger_spans_login_and_every_epoch'
        self.refuses(spans, 'net', ('fn report', 'fn again() { ExplicitConnection::new(p) } fn report'))
        self.refuses(spans, 'owner', ('return Err(error);', ''))

    def test_profile_survives_reconfiguration_and_transfer(self):
        test = 'explicit_profile_survives_play_reconfiguration_and_transfer'
        self.refuses(test, 'net', ('configure_with_profile(false, explicit)', 'configure(false)'))
        self.refuses(test, 'net', ('if explicit.is_some() {', 'if false {'))
        self.refuses(test, 'net', ('writer.barrier()?.wait(timeout)?;', ''))

    def test_launcher_reaches_the_policy_only_through_the_hook(self):
        test = 'launcher_gets_the_retry_policy_through_the_hook'
        self.sources['hooks'] = 'pub struct ProfileTag; pub trait RetryPolicy {} enum Retry { NowExplicit(Server) }'
        self.sources['launcher'] = 'fn f() -> Option<Box<dyn RetryPolicy>> { sunrise_hooks::engine::retry_policy() }'
        self.refuses(test, 'launcher', ('sunrise_hooks::engine::retry_policy()', 'sunrise_reconnect::HOOKS.retry_policy()'))
        self.refuses(test, 'launcher', ('fn f()', 'use sunrise_reconnect::HOOKS; fn f()'))
        self.refuses(test, 'hooks', ('NowExplicit(Server)', 'Now(Server)'))

    def test_reconnect_never_sees_a_profile(self):
        test = 'reconnect_policy_knows_only_an_opaque_profile_tag'
        self.assertTrue(holds(test, {'reconnect': 'use hooks::connection::ProfileTag;'}))
        for name in ('hooks', 'reconnect', 'reconnect_policy'):
            self.assertFalse(holds(test, {name: 'use sunrise_client::net::early_configuration::Profile;'}))


class CheckTests(unittest.TestCase):
    def test_any_broken_contract_is_an_error(self):
        sources = {name: contracts.Source(name, '') for name in contracts.PATHS}
        with self.assertRaisesRegex(RuntimeError, 'break a structure contract'):
            contracts.check(sources, io.StringIO())

