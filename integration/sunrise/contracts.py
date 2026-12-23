# SPDX-License-Identifier: MIT
"""Structure and ordering contracts of the patched Sunrise sources.

The Sunrise counterpart of the `Structure` checks in ../check.py, following the code to the
crates it now lives in. They are external patch checks, not substitutes for the engine
tests check_full.py runs. Comments and formatting do not count: neither rustfmt nor a
commented-out line can change a result.
"""
import re
import unittest

CLIENT = 'crates/sunrise-client/src/net'
PROTOCOL = 'crates/sunrise-protocol/src'
PAYLOADS = 'crates/sunrise-sim/src/raw_payloads'
PATHS = {
    'net': f'{CLIENT}.rs',
    'config_main': f'{CLIENT}/configuration.rs',
    'early': f'{CLIENT}/early_configuration.rs',
    'early_tests': f'{CLIENT}/early_configuration_tests.rs',
    'owner': f'{CLIENT}/ordered_owner.rs',
    'owner_tests': f'{CLIENT}/ordered_owner_tests.rs',
    'launcher': f'{CLIENT}/launcher_runtime.rs',
    'launcher_tests': f'{CLIENT}/launcher_runtime_tests.rs',
    'connection': f'{PROTOCOL}/connection.rs',
    'writer': f'{PAYLOADS}/queued_writer.rs',
    'ledger': f'{PAYLOADS}/connection_ledger.rs',
    'hooks': 'crates/sunrise-hooks/src/connection.rs',
    'reconnect': 'crates/sunrise-reconnect/src/lib.rs',
    'reconnect_policy': 'crates/sunrise-reconnect/src/policy.rs',
}

_TOKEN = re.compile(r'''(?P<keep>\br(?P<hashes>\#*)".*?"(?P=hashes) | "(?:\\.|[^"\\])*" | '(?:\\.|[^'\\])')
                        | //[^\n]* | /\*.*?\*/ | \s+''', re.S | re.X)


def squash(code):
    """Rust without comments, whitespace and rustfmt's trailing commas; literals are kept."""
    code = _TOKEN.sub(lambda token: token['keep'] or '', code)
    return re.sub(r',(?=[)\]}])', '', code)


class Source:
    """One source file, or a part of one, searched by code instead of by layout."""

    def __init__(self, name, code):
        self.name, self.code = name, code

    def at(self, needle, start=0):
        # A fragment may end where rustfmt would or would not put a trailing comma.
        found = self.code.find(squash(needle).rstrip(','), start)
        if found < 0:
            raise AssertionError(f'{self.name} lacks: {needle}')
        return found

    def after(self, needle):
        return Source(f'{self.name} after `{needle}`', self.code[self.at(needle):])

    def until(self, needle):
        """Up to the next `needle`, not counting one this part starts with."""
        return Source(f'{self.name} before `{needle}`', self.code[:self.at(needle, 1)])

    def between(self, first, last):
        return self.after(first).until(last)

    def count(self, needle):
        return self.code.count(squash(needle))

    def has(self, *needles):
        for needle in needles:
            self.at(needle)

    def says(self, *texts):
        """Text inside a string literal, where spaces count."""
        for text in texts:
            if text not in self.code:
                raise AssertionError(f'{self.name} never says: {text}')

    def lacks(self, *needles):
        for needle in needles:
            if squash(needle) in self.code:
                raise AssertionError(f'{self.name} must not contain: {needle}')

    def in_order(self, *needles):
        """The first occurrences of `needles` come in this order."""
        positions = [self.at(needle) for needle in needles]
        if positions != sorted(positions) or len(set(positions)) != len(positions):
            raise AssertionError(f'{self.name}: out of order: {needles}')

    def has_tests(self, *names):
        for name in names:
            self.at(f'#[test] fn {name}()')


def shipped(code):
    """net.rs keeps its unit tests inline; its contracts are about the code that ships."""
    return code.split(squash('#[cfg(test)] mod tests {'), 1)[0]


def read(root):
    """Each module of PATHS with its submodules, except those PATHS names on their own.

    Splitting a module into smaller files must not hide code from a contract."""
    missing = [path for path in PATHS.values() if not (root / path).is_file()]
    if missing:
        raise RuntimeError(f'the patched tree lacks: {missing}')
    names = {path.removesuffix('.rs'): name for name, path in PATHS.items()}
    parts = {name: [squash((root / path).read_text())] for name, path in PATHS.items()}
    for module, name in names.items():
        for file in sorted((root / module).rglob('*.rs')):
            path = file.relative_to(root).as_posix()
            nearest = max((other for other in names if path == other + '.rs' or path.startswith(other + '/')),
                          key=len)
            if nearest == module and not (name == 'net' and path.endswith('tests.rs')):
                parts[name].append(squash(file.read_text()))
    parts['net'] = [shipped(code) for code in parts['net']]
    return {name: Source(name, '\n'.join(codes)) for name, codes in parts.items()}


class Structure(unittest.TestCase):
    sources = None

    def setUp(self):
        for name, source in self.sources.items():
            setattr(self, name, source)

    def configure(self):
        return self.net.after('fn configure_with_profile(')

    def play(self):
        return self.net.between('fn receive_play_with_profile(', 'fn configure_with_profile(')

    def test_route_precedes_sunrise_special_cases_and_generic_dispatch(self):
        self.configure().in_order(
            'ordered_owner::OrderedOwner::new(epoch, profile, None)',
            'cfg::Clientbound::CustomPayload(p) if owner.is_some()',
            'p.channel == sunrise_protocol::payload_negotiation::CHANNEL',
            'p.channel == crate::content_identity::CHANNEL',
            'let Some(p) = receive_application(')

    def test_owner_epoch_bound_to_adapter_incarnation_before_loader_work(self):
        body = self.configure()
        body.in_order('.order_configuration()',
                      'ordered_owner::OrderedOwner::new(epoch, profile, None)',
                      '.configuration_fence()',
                      '.bind_adapter(fence)',
                      'cfg::Clientbound::CustomPayload(p) if owner.is_some()')
        # Early replies and keepalives admit under the epoch fence, never a
        # fresh capture; the fresh-capture route is only the fence-less case.
        self.net.has('Some(fence) => writer.prepare_epoch_batch(bodies, fence)',
                     '.send_prepared_batch(prepared)')
        self.assertEqual(body.count('.admission_fence()'), 4)
        body.has('owner_fence.as_ref()')

    def test_explicit_profile_survives_play_reconfiguration_and_transfer(self):
        # Production play keeps the connection's explicit profile; the
        # profile-less play wrapper exists only for the engine's own tests.
        self.net.between('fn run(', 'fn report_connection_end(').in_order(
            'configure_with_profile(', 'receive_play_with_profile(')
        if self.net.count('fn receive_play('):
            self.net.has('#[cfg(test)] fn receive_play(')
        play = self.play()
        start = play.between('play::Clientbound::StartConfiguration(_) => {', 'play::Clientbound::CookieRequest')
        start.has('configure_with_profile(', 'explicit')
        # The writer switches phase on the main task before the reader reconfigures.
        start.in_order('Event::Reconfiguring(', 'configure_with_profile(')
        play.says('play/transfer: explicit NeoForge profile must be reselected')
        play.after('play::Clientbound::Transfer(p)').in_order(
            'if explicit.is_some()', '.queue_transfer(send, p)')
        # Re-entry must await the writer's FIFO barrier (the queued
        # acknowledgement's adapter transition) before ordering.
        self.configure().in_order('writer.barrier()?.wait(timeout)', '.order_configuration()')
        self.configure().has('if let (false, Some(writer), Some(budget))')
        self.writer.has('WriteJob::Barrier(complete) => {')

    def test_connection_ledger_spans_login_and_every_epoch(self):
        # ONE ledger per explicit connection, created before the handshake,
        # charged by login ingress before decoding and by every epoch.
        run = self.net.between('fn run(', 'fn report_connection_end(')
        run.in_order('ordered_owner::ExplicitConnection::new', 'handshake::Serverbound::Intention')
        run.in_order('.set_read_deadline(Some(explicit.ledger.login_deadline()))', 'let profile = loop {')
        run.after('let profile = loop {').in_order('.charge_login(', 'login::Clientbound::decode(id, &payload)')
        self.assertEqual(self.net.count('ExplicitConnection::new'), 1)
        body = self.configure()
        body.has('ordered_owner::ConfigurationBudget::for_connection(')
        self.net.lacks('ConfigurationBudget::new(')
        body.in_order('writer.barrier()?.wait(timeout)', '.admit_configuration()',
                      '.order_configuration()', 'ordered_owner::OrderedOwner::new(epoch, profile, None)')
        # Both-or-neither debit of epoch window and connection ledger.
        self.owner.after('fn charge(&self, packets: usize, bytes: usize)').in_order(
            'ledger.debit(packets, bytes)', 'return Err(error);', 'self.used.set(next)')
        self.ledger.after('fn debit(&self, packets: usize, bytes: usize)').in_order(
            'Self::next(', 'state.used = next;')

    def test_connection_ledger_lives_below_the_client(self):
        # The crate inversion: the writer's crate owns the one ledger, the client re-exports it.
        self.ledger.has('pub struct ConnectionLedger', 'pub struct ConnectionLimits')
        self.owner.lacks('struct ConnectionLedger', 'struct ConnectionLimits')
        self.owner.has('connection_ledger::')
        for source in (self.ledger, self.writer):
            source.lacks('sunrise_client', 'ordered_owner', 'early_configuration')

    def test_reconnect_policy_knows_only_an_opaque_profile_tag(self):
        for source in (self.hooks, self.reconnect, self.reconnect_policy):
            source.lacks('early_configuration', 'sunrise_client', 'horizon_neoforge_compat')

    def test_launcher_gets_the_retry_policy_through_the_hook(self):
        # Sunrise's layers do not let the client use sunrise-reconnect; only its unit tests may.
        self.hooks.has('pub trait RetryPolicy', 'pub struct ProfileTag', 'NowExplicit(Server)')
        self.launcher.has('dyn RetryPolicy', 'sunrise_hooks::engine::retry_policy()')
        self.launcher.lacks('sunrise_reconnect')

    def test_play_split_both_ways_and_generic_prepared_jobs(self):
        # The configured play route runs on the full TCP transform matrix and
        # covers Sunrise's prepared-packet queue too.
        self.owner_tests.has_tests(
            'owner_reassembles_negotiated_clientbound_play_split_once',
            'owner_splits_negotiated_serverbound_play_reply_as_one_batch',
            'owner_play_split_both_directions_cross_tcp_compression_encryption_matrix',
            'owner_generic_play_jobs_are_phase_fenced_and_accounted_on_tcp_matrix',
            'owner_play_split_refuses_wrong_phase_direction_recursive_and_phase_change',
            'owner_play_split_idle_deadline_and_reconfiguration_reset')
        self.early.has('fn play_splitter(&self)', 'fn play_split_grant(&self)')
        self.owner.has('prepare_play_outbound', 'serverbound_id(State::Play, sb::CUSTOM_PAYLOAD)',
                       'verify_fragments(&original, &fragments)')
        self.net.has('decode_reassembled_play', 'incomplete_split_at_reconfiguration',
                     '.prepare_play_batch(bodies, fence)', '.send_prepared_batch(prepared)')
        self.writer.has('fn prepare_packet(', 'capture_configuration_transition',
                        'configuration_order.capture_play()',
                        'ledger.charge_play(1, bytes)')
        self.writer.says('preframed contents bypass ordered adapter routing')
        self.owner_tests.has('for wire in TCP_MATRIX')

    def test_transport_budgets_are_enforced_across_all_phases(self):
        # Raw-wire observation and idle polling in login, configuration and play
        # (unknown wire ids and empty compressed frames included), the host pending
        # byte ceiling, envelope caps, and permit reservation before any debit.
        self.connection.has('pub fn recv_observed_polling(', 'Next::Empty => {')
        self.early.has('MAX_HOST_PENDING_BYTES', 'Failure("host_pending_budget_exceeded")')
        self.early_tests.has_tests('host_completions_enforce_pending_byte_budget_and_bypass_blocked_head')
        self.owner.has('const MAX_BATCH_ENVELOPES: usize = 256;', '"reply_envelope_limit"')
        self.writer.has('fn prepare_epoch_batch(', 'fn reserve_bytes(', 'fn publish_batch(',
                        '"prepared batch from another writer"')
        self.net.after('fn emit_play_bodies(').in_order('.prepare_play_batch(bodies, fence)', 'ledger.charge_play(')
        self.net.after('fn emit_early_bodies(').in_order(
            'prepare_epoch_batch(bodies, fence)', 'budget.outbound(')
        self.owner_tests.has_tests(
            'owner_unknown_wire_ids_and_empty_frames_charge_login_configuration_and_play',
            'owner_play_split_idle_deadline_matrix_covers_slow_drip_fragments_and_replacement',
            'owner_whole_batch_atomic_admission_under_backpressure_and_budget_limits',
            'owner_batch_envelope_limit_and_fallible_admission_expose_zero_fragments',
            'owner_play_serialized_split_emission_never_interleaves_concurrent_game_writes')

    def test_host_completion_is_epoch_owned_and_awaited(self):
        # Asynchronous host work is begun through the epoch's own sink, drained
        # (fenced and charged) every loop iteration without further server traffic,
        # never overtaken by immediate replies, refused at finish while pending,
        # and closed (stale) before bridge reset.
        body = self.configure()
        body.after('.poll_idle()').in_order('.host_completions()', '.admission_fence()', 'emit_reply_batch(')
        body.says('configuration/host: ')
        self.early.has('self.host.park(replies)?', 'Failure("pending_host_work")',
                       'fn bind_host(&mut self, host: HostCompletions)')
        self.early.after('if self.host.outstanding() > 0 { return Err(Failure("pending_host_work")); }').has(
            'self.bridge.finish()?')
        self.early.after("impl Drop for Endpoint<'_>").in_order('self.host.close()', 'self.bridge.reset()')
        self.owner.has('fn host_completions(')

    def test_split_authority_is_negotiated_and_revocable(self):
        # A reassembler exists only from the bridge's negotiated inbound grant plus
        # the profile's installed handler (none by default); the grant is re-read
        # before every fragment and after every bridge call, and fragments without
        # it refuse before the bridge.
        self.net.has('ordered_owner::OrderedOwner::new(epoch, profile, None)')
        self.early.has('fn split_grant(&self) -> SplitGrant { SplitGrant::None', 'split: None,')
        receive = self.owner.between('fn receive(', 'fn dispatch(')
        receive.in_order('self.sync_split_grant()?', 'reassembler.receive(body, now)')
        receive.in_order('"split_not_negotiated"', '.receive(channel, body)')
        receive.after('.receive(channel, body)').has('self.sync_split_grant()?')
        self.owner.after('fn sync_split_grant(').has(
            '(SplitAuthority::Ungranted, true)', 'if let Some(handler) = &self.split',
            'split_grant_revoked_during_assembly')

    def test_split_authority_is_per_phase_handler_backed_and_never_inferred(self):
        # Every phase/direction split handler defaults to None, play exit clears the
        # committed grant, an incomplete configuration split refuses at finish, and
        # play revocations are sticky.
        self.early.has('fn reassembler(&self) -> Option<Box<dyn Reassembly>>',
                       'fn play_reassembler(&self) -> Option<Box<dyn Reassembly>>',
                       'fn play_splitter(&self) -> Option<Box<dyn Splitting>>',
                       'fn committed_play_split_grant(&self) -> SplitGrant')
        self.net.has('.and_then(|handler| handler.play_reassembler())',
                     'play_split_handler_not_installed', 'struct PlayGrantDropGuard')
        self.owner.has('incomplete_split_at_finish', 'play_inbound_revoked', 'play_outbound_revoked',
                       'committed_play_split_grant()', 'reply_count_limit', 'reply_split_size_limit',
                       'valid_id(&reply.channel)')
        self.owner_tests.has_tests(
            'owner_split_authority_requires_matching_phase_and_direction_host_handlers',
            'owner_split_authority_never_infers_from_registration_common_or_threshold',
            'owner_split_authority_refuses_incomplete_config_split_at_finish_and_sticky_play_revocation')

    def test_outbound_split_is_negotiated_verified_and_atomic(self):
        # Over-limit replies need the negotiated serverbound grant AND an installed
        # splitter (none by default); bridges never emit raw split replies; every
        # emission site prepares the batch before its single admission.
        self.early.has('fn splitter(&self) -> Option<Box<dyn Splitting>> { None')
        validate = self.early.between('fn validate_batch(', 'fn outbound_split_ready(')
        validate.in_order('"raw_split_reply"', '"reply_split_not_negotiated"')
        validate.has('self.outbound_split_granted()')
        prepare = self.owner.between('fn prepare_outbound(', 'fn dispatch(')
        prepare.has('self.sync_split_grant()?')
        prepare.in_order('self.outbound_revoked', 'splitter.encode(&original)',
                         'verify_fragments(&original, &fragments)')
        self.assertEqual(self.net.count('.prepare_outbound(replies)'), 3)
        self.assertEqual(self.net.count('emit_reply_batch('), 4)  # its definition and three sites
        self.owner.has('fn verify_fragments(')

    def test_split_runs_on_tcp_compression_encryption_matrix(self):
        # Both split directions run on the actual configure route over real TCP for
        # every compression x encryption combination.
        self.owner_tests.has_tests('owner_split_both_directions_over_tcp_compression_encryption_matrix')
        matrix = self.owner_tests.between('const TCP_MATRIX', 'fn configured_pair_over(')
        for compressed in ('false', 'true'):
            for encrypted in ('false', 'true'):
                matrix.has(f'compressed: {compressed}, encrypted: {encrypted},')
        self.owner_tests.after('fn owner_split_both_directions_over_tcp').in_order(
            'for wire in TCP_MATRIX', 'run_scripted_case_over(')
        self.owner_tests.has('let (client, peer, _external) = configured_pair_with_external(wire);')

    def test_idle_deadline_is_absolute_and_replaced_per_assembly(self):
        # The real reassembler's absolute assembly deadline fires on the actual
        # configure route with no further packet, ordinary traffic and fragments
        # cannot extend it, and the read-timeout wake drives it.
        name = 'owner_idle_deadline_is_absolute_and_replaced_per_assembly'
        self.owner_tests.has_tests(name)
        case = self.owner_tests.between(f'fn {name}()', '#[test]')
        case.has(*(f'"{row}",' for row in
                   ('silent', 'ordinary_traffic', 'more_fragments', 'duplicate_first', 'replaced')))
        case.has('std::iter::once(Wire::Pipe).chain(TCP_MATRIX)', '"split assembly timeout"')
        self.owner_tests.has('Box::new(ScaledReassembly(Reassembler::new()))', 'MAX_ASSEMBLY_MILLIS')
        self.net.has('.set_read_timeout(Some(Duration::from_millis(100)))',
                     'format!("configuration/idle: {error}")')
        # Ordinary traffic polls the deadline before it is handled.
        self.owner.between('fn receive(', 'fn dispatch(').in_order(
            'self.poll_idle()?;', '.receive(channel, body)')

    def test_terminal_cleanup_matrix_closes_external_socket(self):
        # Every failure class over the TCP matrix ends in one cause, and an externally
        # owned clone of the socket is closed, not just the engine's own.
        name = 'owner_terminal_cleanup_matrix_closes_external_socket_with_one_cause'
        self.owner_tests.has_tests(name)
        case = self.owner_tests.after(f'fn {name}()')
        case.has(*(f'"{row}",' for row in ('unsupported', 'malformed', 'unnegotiated', 'admission',
                                           'raw_write', 'revoked', 'timeout')))
        case.has('for wire in TCP_MATRIX')
        self.owner_tests.has('assert_external_socket_closed(external, wire)', 'fn configured_pair_with_external(')
        self.net.has('self.reader.shutdown();', 'enabled: early_profile.is_some(),')

    def test_opt_in_and_offer_suppression(self):
        # NeoForge is opt-in: only an explicit profile selects the 1.21.1 adapter. Sunrise
        # speaks first to nobody, and an explicit connection never reaches its offers.
        self.net.has('early_profile: Option<early_configuration::Profile>',
                     '.adapt(sunrise_protocol::adapter::ServerVersion::V1_21_1)')
        self.assertEqual(self.net.count('.adapt('), 1)
        self.net.lacks('negotiation.initial()')
        branch = self.net.between('if owner.is_some() => {', 'p.channel == sunrise_protocol::payload_negotiation::CHANNEL')
        branch.lacks('negotiation.require_protocol()', 'receive_application(', 'mod_list::', 'datapack_net::offer(')
        self.net.between('fn run(', 'fn report_connection_end(').has('if early_profile.is_none()')

    def test_finish_is_before_sunrise_accept_and_writer_transition(self):
        body = self.configure().after('cfg::Clientbound::FinishConfiguration(_) => {')
        body.in_order('owner.finish()', 'negotiation.accepted()', 'payloads.prepare_play()',
                      'Event::FinishConfiguration(')
        # Only the main task's action, which follows that event, acknowledges the finish.
        self.net.lacks('cfg::Serverbound::FinishConfiguration(Empty)')
        self.config_main.has('cfg::Serverbound::FinishConfiguration(Empty)')
        # The owner's refusal returns before any vanilla finish. Past it, play is only for an
        # explicit verified-baseline profile whose bridge finished all stock tasks cleanly
        # (or the unit-test profile). Unverified profiles still hit the fallback latch.
        body.has('if let Err(error) = owner.finish() {'
                 ' return Err(Reason::plain(format!("configuration/finish: {error}"))); }',
                 'if early_transport.enabled {')
        self.assertEqual(self.net.count('early_transport.enabled = false'), 1)
        self.assertEqual(self.early.count('Err(Failure("modded_play_boundary_not_implemented"))'), 1)
        self.early.has(
            'verified_play_gate: bool,', 'verified_play_gate: false,',
            'pub fn with_verified_play_gate(mut self) -> Result<Self> {',
            'if self.profile.verified_play_gate { self.bridge.play_committed(); return Ok(()); }',
            '#[cfg(test)] test_play: bool,', '#[cfg(test)] test_play: false,',
            '#[cfg(test)] pub(crate) fn with_test_only_play(mut self) -> Self {',
            '#[cfg(test)] if self.profile.test_play { self.bridge.play_committed(); return Ok(()); }',
            'self.bridge.reset()')
        self.assertEqual(self.early.count('test_play'), 4)

    def test_plug_route_precedes_generic_play_routing(self):
        # PlugRoute is consulted before Sunrise's generic application routing and
        # passthrough event, and commits only after the bridge's own verified finish.
        play = self.play()
        arm = 'play::Clientbound::CustomPayload(p) if explicit.and_then(|e| e.profile.plug_route())'
        self.assertEqual(self.net.count(arm), 1)
        play.in_order(arm, 'play::Clientbound::CustomPayload(payload) => {')
        self.assertEqual(self.net.count('plug_route()'), 2)
        self.early.has('pub trait PlugRoute: Send + Sync {', 'fn clear(&self) {}',
                       'fn clear_if_token(&self, token: u64)', 'plug_route: Option<Arc<dyn PlugRoute>>,',
                       'plug_route: None,', 'pub fn with_plug_route(', 'pub fn plug_route(&self)',
                       'fn play_committed(&mut self) {}', 'fn play_route_token(&self) -> Option<u64>')
        self.owner.has("impl Drop for ExplicitConnection<'_>", 'self.clear_play_plug();',
                       'route.clear_if_token(token);')
        self.assertEqual(self.early.count('plug_route'), 6)
        self.assertEqual(self.early.count('play_committed'), 3)
        self.early.after('pub(crate) fn finish(&mut self) -> Result<()> {').in_order(
            'self.bridge.finish()?;', 'self.bridge.play_committed();',
            'Err(Failure("modded_play_boundary_not_implemented"))')

    def test_transport_runtime_direct_framing_and_awaited_write_failure_cleanup(self):
        # Pre-mapped split/prepared batches enter direct framing ONLY with authority and a
        # phase fence (never ordinary adapter translation twice), writes are awaited, and
        # worker/write failures fail the ledger and close the socket without ack.
        self.connection.has(
            'pub fn send_configuration_direct_batch(', 'pub fn send_play_direct_batch(')
        self.connection.says('direct configuration batch cannot finish', 'direct play batch cannot change phase')
        self.connection.has_tests(
            'direct_configuration_and_play_batches_frame_without_second_translation_and_refuse_phase_changes',
            'direct_batch_mid_write_failure_closes_transport_and_blocks_later_writes')
        self.writer.has(
            'fn prepare_direct_epoch_batch(', 'fn prepare_direct_play_batch(',
            'writer.send_configuration_direct_batch(&bodies, fence)',
            'writer.send_play_direct_batch(&bodies, fence)', 'ledger.fail();')
        self.writer.says('unfenced direct batch')
        self.owner.has(
            'enum PreparedOutbound {', 'encode_wire_configuration_custom_payload(',
            'encode_wire_play_custom_payload(', 'Ok(PreparedOutbound::Direct(out))',
            'Ok(PreparedOutbound::Direct(output))')
        self.net.has('ordered_owner::PreparedOutbound::Direct(bodies)')
        early = self.net.after('fn emit_direct_early_bodies(')
        early.in_order('prepare_direct_epoch_batch(', 'budget.outbound(', 'send_prepared_batch(',
                       'receipt.wait(timeout)')
        play = self.net.after('fn emit_direct_play_bodies(')
        play.in_order('prepare_direct_play_batch(', 'ledger.charge_play(', 'send_prepared_batch(',
                      'receipt.wait(EARLY_WRITE_TIMEOUT)')
        self.owner_tests.has_tests(
            'owner_direct_framing_route_requires_authority_and_never_double_translates',
            'owner_awaited_write_failure_in_configuration_closes_socket_and_resets_loader_without_ack',
            'owner_awaited_write_failure_in_play_closes_socket_and_revokes_play_split_without_ack',
            'owner_direct_batch_admission_refuses_unfenced_stale_and_wrong_writer_batches')

    def test_launcher_runtime_preserves_profile_across_reconnect_transfer_and_reconfiguration(self):
        # Explicit profiles survive reconnect, allowlisted transfer and reconfiguration
        # without falling back to profile-less Session helpers.
        self.early.has(
            'pub const MAX_TRANSFER_HOPS: u8 = 8;', 'pub struct TransferTarget', 'pub enum TransferPolicy',
            'pub struct PendingTransfer', 'pub fn with_transfer_targets(', 'pub fn allows_transfer(',
            'pub fn matches_identity(', 'with_task_timeout(', 'with_reconnect_max_attempts(',
            'task_timeout(', 'reconnect_max_attempts(')
        self.owner.has('configuration_task_timeout')
        self.net.has('pub mod launcher_runtime;', 'pub fn connect_neoforge_lan(',
                     'pub fn connect_neoforge_transferred(', 'pub fn take_neoforge_transfer(',
                     'fn store_explicit_cookie(', 'incomplete_split_at_transfer')
        self.reconnect_policy.has('"disconnect.transfer"', '"neoforge.network."',
                                  '"unsupported common network version"')
        self.launcher.has('Session::connect_neoforge(', 'Session::connect_neoforge_lan(',
                          'Session::connect_neoforge_transferred(')
        self.launcher.lacks('Session::connect(', 'Session::connect_lan(', 'Session::connect_transferred(')
        self.launcher_tests.has_tests(
            'launcher_full_lifecycle_reconfig_transfer_cookies_and_reconnect_preserve_profile',
            'launcher_configuration_transfer_preserves_profile_and_cookies',
            'launcher_transfer_hop_limit_and_unattested_target_refuse_without_vanilla_fallback',
            'launcher_default_refuse_transfer_and_partial_split_transfer_refuse',
            'launcher_production_finish_refusal_never_enters_play_or_auto_reconnects',
            'launcher_lan_reconnect_manual_reconnect_and_drop_cleanup',
            'launcher_enforces_task_timeout_and_reconnect_max_attempts_budget')


def check(sources, stream=None):
    """Run every contract over `sources`; anything but complete success is an error."""
    case = type('Structure', (Structure,), {'sources': sources})
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(case)
    result = unittest.TextTestRunner(stream=stream, verbosity=2).run(suite)
    if not result.wasSuccessful() or not result.testsRun or result.skipped:
        raise RuntimeError('the patched sources break a structure contract')
    return result.testsRun
