#!/usr/bin/env python3
"""Bounded actual-Java/Rust NeoForge 21.1.248 split differential tests.
Never a server join test. See docs/java-split-reference.md.
"""
import argparse
import hashlib
import json
from pathlib import Path
import random
import subprocess
import zipfile

SEED = 211248
ROOT = Path(__file__).resolve().parents[2]
INNER_JAR_SHA256 = 'c301de10f575027d13eac18c7f34409d60648cf56a35d566aa1f530ff617840a'
MAX_PART_BYTES = 1_048_576
MAX_PACKET_BYTES = 8 * 1_048_576
MAX_PARTS = 256
SERVERBOUND_MAX_CONTENT = 32_763
CLIENTBOUND_MAX_CONTENT = 1_048_572
MAX_COMPRESSED_LENGTH = 2_097_152
MAX_UNCOMPRESSED_LENGTH = 8_388_608


def make_bytes(seed, length, first_byte=0x01):
    """Deterministic binary payload with valid 1-byte VarInt packet ID by default."""
    if length == 0:
        return b''
    out = bytearray(length)
    out[0] = first_byte
    x = (seed ^ 0x9E3779B97F4A7C15) & 0xFFFFFFFFFFFFFFFF
    for i in range(1, length):
        x = (x * 6364136223846793005 + 1442695040888963407) & 0xFFFFFFFFFFFFFFFF
        out[i] = (x >> 33) & 0xFF
    return bytes(out)


def encode_varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)


def frame_split_body(marker, content):
    return encode_varint(len(content) + 1) + bytes([marker]) + content


def batch(command, requests, cwd, timeout=120):
    payload = ''.join('\t'.join(r) + '\n' for r in requests)
    result = subprocess.run(
        command,
        input=payload,
        capture_output=True,
        text=True,
        encoding='utf-8',
        timeout=timeout,
        cwd=cwd,
    )
    if result.returncode:
        raise AssertionError(f'process failed {result.returncode}: {result.stderr[-3000:]}')
    lines = [line.split('\t', 2)[1:] for line in result.stdout.splitlines() if line.startswith('REF\t')]
    assert len(lines) == len(requests), (len(lines), len(requests), result.stderr[-3000:])
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--scratch', type=Path, required=True)
    parser.add_argument('--java-home', type=Path, required=True)
    parser.add_argument('--rust-bin', type=Path, required=True)
    parser.add_argument('--report', type=Path, help='optional JSON result file')
    args = parser.parse_args()
    scratch = args.scratch.resolve()
    assert ROOT not in scratch.parents and scratch != ROOT

    # Verify runtime.jar has exact unchanged official MC 1.21.1 classfiles.
    assert hashlib.sha256((scratch / 'inner.jar').read_bytes()).hexdigest() == INNER_JAR_SHA256
    with zipfile.ZipFile(scratch / 'inner.jar') as official, zipfile.ZipFile(scratch / 'runtime.jar') as runtime:
        official_classes = {
            name: hashlib.sha256(official.read(name)).hexdigest()
            for name in official.namelist()
            if name.endswith('.class')
        }
        assert set(official_classes) == {name for name in runtime.namelist() if name.endswith('.class')}
        assert all(hashlib.sha256(runtime.read(name)).hexdigest() == digest for name, digest in official_classes.items())

    java = [
        str(args.java_home.resolve() / 'bin/java'),
        '-Xmx256m',
        '-cp',
        f'{scratch}/split-classes:{scratch}/runtime.jar:{scratch}/libraries/*',
        'SplitReference',
    ]
    rust = [str(args.rust_bin.resolve())]

    # 1. Upstream CompressionDecoder constants and determineMaxPayloadSize
    limit_inputs = [27, 28, 100, 32_767, 65_536, 1_048_602, MAX_COMPRESSED_LENGTH, MAX_UNCOMPRESSED_LENGTH]
    limit_res = batch(java, [('limits', str(n)) for n in limit_inputs], scratch)
    for n, (status, body) in zip(limit_inputs, limit_res):
        assert status == 'OK', (n, status, body)
        max_payload, max_comp, max_uncomp = (int(x) for x in body.split('\t'))
        assert max_comp == MAX_COMPRESSED_LENGTH, max_comp
        assert max_uncomp == MAX_UNCOMPRESSED_LENGTH, max_uncomp
        assert max_payload == n - 26, (n, max_payload)
    print(f'PASS {len(limit_inputs)} upstream CompressionDecoder/determineMaxPayloadSize threshold checks')

    # 2. Single-part SplitPacketPayload.STREAM_CODEC <-> Rust Part::decode
    rng = random.Random(SEED)
    part_cases = []
    for marker in (1, 0, 2):
        for length in (1, 2, 126, 127, 128, 129, 16_382, 16_383, 16_384, SERVERBOUND_MAX_CONTENT):
            part_cases.append((marker, make_bytes(SEED + marker * 1000 + length, length)))
    part_cases.append((1, make_bytes(SEED + 99999, MAX_PART_BYTES)))
    for i in range(64):
        marker = rng.choice((1, 0, 2))
        length = rng.randint(1, 512)
        part_cases.append((marker, bytes(rng.randrange(256) for _ in range(length))))

    j_part_enc = batch(java, [('part_encode', str(m), c.hex()) for m, c in part_cases], scratch)
    assert all(s == 'OK' for s, _ in j_part_enc)
    decode_reqs = [('part_decode', body) for _, body in j_part_enc]
    j_part_dec = batch(java, decode_reqs, scratch)
    r_part_dec = batch(rust, decode_reqs, scratch)
    for i, (m, c) in enumerate(part_cases):
        expected = f'{m}:{c.hex()}'
        assert j_part_dec[i] == ['OK', expected], ('java part_decode', i, j_part_dec[i])
        assert r_part_dec[i] == ['OK', expected], ('rust part_decode', i, r_part_dec[i])
    print(f'PASS {len(part_cases)} SplitPacketPayload codec round-trips (Java encode -> Java & Rust decode)')

    # 3. Independent literal wire anchors in both Java and Rust encoders
    # 28 bytes at threshold 27 -> part_content 1 -> 28 parts (First=020101, 26x Middle=0200aa, Last=0202bb)
    anchor_orig_small = bytes([0x01]) + bytes([0xaa] * 26) + bytes([0xbb])
    anchor_expected_parts = ['020101'] + ['0200aa'] * 26 + ['0202bb']
    j_anchor = batch(java, [('split', 'serverbound', 'configuration', '27', anchor_orig_small.hex())], scratch)[0]
    r_anchor = batch(rust, [('split', 'serverbound', 'configuration', '27', anchor_orig_small.hex())], scratch)[0]
    assert j_anchor == ['OK', 'S\t' + ';'.join(anchor_expected_parts)], j_anchor
    assert r_anchor == ['OK', 'S\t' + ';'.join(anchor_expected_parts)], r_anchor

    # 2-byte VarInt array length anchor: at limit=153 (part_content=127), 154 bytes split into
    # 127 bytes (array length 128 -> VarInt 0x80 0x01) and 27 bytes (array length 28 -> 0x1c).
    anchor_154 = bytes([0x01]) + bytes([0x42] * 153)
    expected_p0 = '800101' + anchor_154[:127].hex()
    expected_p1 = '1c02' + anchor_154[127:].hex()
    j_anchor2 = batch(java, [('split', 'clientbound', 'play', '153', anchor_154.hex())], scratch)[0]
    r_anchor2 = batch(rust, [('split', 'clientbound', 'play', '153', anchor_154.hex())], scratch)[0]
    assert j_anchor2 == ['OK', f'S\t{expected_p0};{expected_p1}'], j_anchor2
    assert r_anchor2 == ['OK', f'S\t{expected_p0};{expected_p1}'], r_anchor2
    print('PASS 2 independent literal wire anchors in both Java and Rust encoders')

    # 4. Bidirectional multi-part transport round-trips
    # 4a. Rust OutboundSplitter -> Java SplitPacketPayload.STREAM_CODEC + GenericPacketSplitter.receivedPacket
    rust_to_java_cases = []
    # Exact threshold (unsplit), threshold+1 (2 parts), multi-part, 1-byte tail, both flows & protocols
    for flow in ('serverbound', 'clientbound'):
        for protocol in ('configuration', 'play'):
            for limit, length in (
                (27, 1),
                (27, 27),
                (27, 28),
                (27, 256),  # max 256 parts of 1 byte
                (28, 29),
                (30, 31),
                (50, 50),
                (50, 51),
                (50, 121),  # 1-byte final fragment (24*5 + 1)
                (100, 100),
                (100, 101),
                (100, 500),
                (256, 1000),
                (1024, 4096),
                (32_767, 32_767),
                (32_767, 32_768),
                (65_536, 100_000),
                (1_048_602, 1_048_602),
                (1_048_602, 1_048_603),
            ):
                rust_to_java_cases.append((flow, protocol, limit, make_bytes(SEED + limit * 13 + length, length)))
    # Multi-byte packet-ID VarInt (5-byte ID) crossing fragment boundary at limit=27 (part_content=1)
    five_byte_id = bytes([0x81, 0x82, 0x83, 0x84, 0x07]) + make_bytes(SEED + 555, 40)
    for flow in ('serverbound', 'clientbound'):
        rust_to_java_cases.append((flow, 'configuration', 27, five_byte_id))
        rust_to_java_cases.append((flow, 'play', 29, five_byte_id))
    # Upstream CompressionDecoder.MAXIMUM_COMPRESSED_LENGTH (2 MiB) & MAXIMUM_UNCOMPRESSED_LENGTH (8 MiB)
    big_2m_plus_1 = make_bytes(SEED + 2_097_153, MAX_COMPRESSED_LENGTH + 1)
    for flow in ('serverbound', 'clientbound'):
        rust_to_java_cases.append((flow, 'configuration', MAX_COMPRESSED_LENGTH, big_2m_plus_1))
        rust_to_java_cases.append((flow, 'play', MAX_UNCOMPRESSED_LENGTH, make_bytes(SEED + 888, 100)))

    r_split_reqs = [('split', f, p, str(l), orig.hex()) for f, p, l, orig in rust_to_java_cases]
    r_split_res = batch(rust, r_split_reqs, scratch)
    j_reassemble_reqs = []
    j_reassemble_expected = []
    rust_split_bodies_sample = []
    for (flow, protocol, limit, orig), (status, body) in zip(rust_to_java_cases, r_split_res):
        assert status == 'OK', (flow, protocol, limit, len(orig), status, body)
        kind, payload = body.split('\t', 1)
        if len(orig) <= limit:
            assert kind == 'U' and payload == orig.hex()
        else:
            assert kind == 'S'
            parts = payload.split(';')
            assert 2 <= len(parts) <= MAX_PARTS
            if len(rust_split_bodies_sample) < 12 and len(parts[0]) <= 240:
                rust_split_bodies_sample.extend(parts[:3])
            j_reassemble_reqs.append(('reassemble', payload))
            j_reassemble_expected.append(orig.hex())

    j_reassembled = batch(java, j_reassemble_reqs, scratch)
    for i, ((status, body), expected_hex) in enumerate(zip(j_reassembled, j_reassemble_expected)):
        assert status == 'OK' and body == f'0\t{expected_hex}', ('rust->java reassemble', i, status, body[:80])
    print(f'PASS {len(rust_to_java_cases)} Rust OutboundSplitter -> Java GenericPacketSplitter cases ({len(j_reassemble_reqs)} multi-part reassemblies)')

    # 4b. Java GenericPacketSplitter (exact capacity) -> Rust Reassembler
    java_to_rust_cases = []
    for flow in ('serverbound', 'clientbound'):
        for limit, length in (
            (27, 1),
            (27, 27),
            (27, 28),
            (27, 256),
            (28, 29),
            (30, 31),
            (50, 50),
            (50, 51),
            (50, 121),
            (100, 100),
            (100, 101),
            (100, 500),
            (256, 1000),
            (1024, 4096),
            (32_767, 32_767),
            (32_767, 32_768),
            (1_048_602, 1_048_602),
            (1_048_602, 1_048_603),  # exact MAX_PART_BYTES=1,048,576 first part!
        ):
            java_to_rust_cases.append((flow, 'configuration', limit, make_bytes(SEED + 77 + limit * 7 + length, length)))
    java_to_rust_cases.append(('clientbound', 'play', 27, five_byte_id))
    java_to_rust_cases.append(('serverbound', 'play', 29, five_byte_id))

    j_split_reqs = [('split', f, p, str(l), orig.hex()) for f, p, l, orig in java_to_rust_cases]
    j_split_res = batch(java, j_split_reqs, scratch)
    r_reassemble_reqs = []
    r_reassemble_expected = []
    java_split_bodies_sample = []
    exact_wire_matches = 0
    for (flow, protocol, limit, orig), (status, body) in zip(java_to_rust_cases, j_split_res):
        assert status == 'OK', (flow, limit, len(orig), status, body)
        kind, payload = body.split('\t', 1)
        if len(orig) <= limit:
            assert kind == 'U' and payload == orig.hex()
        else:
            assert kind == 'S'
            parts = payload.split(';')
            assert 2 <= len(parts) <= MAX_PARTS
            if len(java_split_bodies_sample) < 12 and len(parts[0]) <= 240:
                java_split_bodies_sample.extend(parts[:3])
            r_reassemble_reqs.append(('reassemble', payload))
            r_reassemble_expected.append(orig.hex())
            # When Rust's directional cap does not tighten below limit-26, wire parts match identically!
            if (flow == 'serverbound' and limit <= 32_767) or (flow == 'clientbound' and limit <= 1_048_576):
                r_same = batch(rust, [('split', flow, protocol, str(limit), orig.hex())], scratch)[0]
                assert r_same == ['OK', body], ('exact wire parity', flow, limit, len(orig))
                exact_wire_matches += 1

    r_reassembled = batch(rust, r_reassemble_reqs, scratch)
    for i, ((status, body), expected_hex) in enumerate(zip(r_reassembled, r_reassemble_expected)):
        assert status == 'OK' and body == f'0\t{expected_hex}', ('java->rust reassemble', i, status, body[:80])
    print(f'PASS {len(java_to_rust_cases)} Java GenericPacketSplitter -> Rust Reassembler cases ({len(r_reassemble_reqs)} multi-part, {exact_wire_matches} exact part-for-part wire matches)')

    # 4c. Consecutive back-to-back split packets in both reassemblers
    p_a = batch(rust, [('split', 'serverbound', 'configuration', '27', make_bytes(10, 30).hex())], scratch)[0][1].split('\t', 1)[1]
    p_b = batch(java, [('split', 'clientbound', 'configuration', '27', make_bytes(20, 32).hex())], scratch)[0][1].split('\t', 1)[1]
    combined = p_a + ';' + p_b
    expected_consec = f'0\t{make_bytes(10, 30).hex()};{make_bytes(20, 32).hex()}'
    assert batch(java, [('reassemble', combined)], scratch)[0] == ['OK', expected_consec]
    assert batch(rust, [('reassemble', combined)], scratch)[0] == ['OK', expected_consec]
    print('PASS consecutive back-to-back split reassembly in both Java and Rust')

    # 5. Shared malformed & truncation cases rejected by BOTH Java and Rust
    malformed = {
        '',
        '00',            # zero-length byte[]: Java throws AIOOBE on payload[0], Rust rejects empty split fragment
        '80',            # truncated VarInt
        '8080',          # truncated VarInt
        '808080808000',  # >5-byte VarInt
        'ffffffff0f',    # negative VarInt (-1)
        '8080808010',    # overflowing 5-byte VarInt
        '0201aa00',      # trailing byte after valid array
        '0302aabbff',    # trailing byte after valid array
    }
    # Include 2-byte VarInt length bodies (128 content bytes -> 129 array length) in prefix truncation sweep.
    two_byte_varint_bodies = [
        batch(java, [('part_encode', '1', make_bytes(SEED + 201, 128).hex())], scratch)[0][1],
        batch(rust, [('split', 'serverbound', 'configuration', '154', make_bytes(SEED + 202, 160).hex())], scratch)[0][1].split('\t', 1)[1].split(';')[0],
    ]
    for body in (rust_split_bodies_sample[:10] + java_split_bodies_sample[:10] + two_byte_varint_bodies):
        for end in range(0, len(body), 2):
            malformed.add(body[:end])
    malformed_reqs = [('part_decode', b) for b in sorted(malformed)]
    for name, cmd in (('Java', java), ('Rust', rust)):
        res = batch(cmd, malformed_reqs, scratch)
        bad = [(malformed_reqs[i], res[i]) for i in range(len(res)) if res[i][0] != 'ERR']
        assert not bad, (name, bad[:3])
    print(f'PASS {len(malformed_reqs)} shared malformed/truncation cases rejected by both')

    # 6. Explicitly classified upstream-accepts / Rust-rejects policy divergences
    divergences_part = [
        ('marker_only_first', '0101'),
        ('marker_only_middle', '0100'),
        ('marker_only_last', '0102'),
        ('unknown_marker_3', '0203aa'),
        ('unknown_marker_4', '0204aa'),
        ('unknown_marker_255', '02ffaa'),
        ('oversized_part_1mib_plus_1', frame_split_body(1, bytes([0x5a]) * (MAX_PART_BYTES + 1)).hex()),
        ('java_2mib_threshold_part', frame_split_body(1, bytes([0x5b]) * (MAX_COMPRESSED_LENGTH - 26)).hex()),
    ]
    div_part_reqs = [('part_decode', h) for _, h in divergences_part]
    assert all(s == 'OK' for s, _ in batch(java, div_part_reqs, scratch))
    assert all(s == 'ERR' for s, _ in batch(rust, div_part_reqs, scratch))

    # Reassembly divergences: duplicate first, orphan middle, orphan last, >256 parts, >8 MiB aggregate
    f1 = frame_split_body(1, b'\x01\xaa').hex()
    f1b = frame_split_body(1, b'\x02\xbb').hex()
    fm = frame_split_body(0, b'\x03\xcc').hex()
    fl = frame_split_body(2, b'\x04\xdd').hex()
    parts_257 = ';'.join([f1] + [fm] * 255 + [fl])
    big_part_1m = frame_split_body(0, bytes([0x11]) * MAX_PART_BYTES).hex()
    big_first_1m = frame_split_body(1, bytes([0x01]) + bytes([0x11]) * (MAX_PART_BYTES - 1)).hex()
    big_last_1 = frame_split_body(2, b'\x99').hex()
    over_8mib = ';'.join([big_first_1m] + [big_part_1m] * 7 + [big_last_1])  # 8 MiB + 1 byte

    divergences_reassemble = [
        ('duplicate_first_restarts', f'{f1};{f1b};{fl}'),
        ('orphan_middle_buffered', fm),
        ('orphan_last_single_part', fl),
        ('over_256_parts', parts_257),
        ('over_8mib_aggregate', over_8mib),
    ]
    div_re_reqs = [('reassemble', seq) for _, seq in divergences_reassemble]
    j_div_re = batch(java, div_re_reqs, scratch)
    r_div_re = batch(rust, div_re_reqs, scratch)
    assert all(s == 'OK' for s, _ in j_div_re), j_div_re
    assert all(s == 'ERR' for s, _ in r_div_re), r_div_re
    # Verify exact upstream duplicate-first behavior (clears first, returns second+last)
    assert j_div_re[0][1] == '0\t02bb04dd'
    # Verify exact upstream orphan-middle behavior (stays pending)
    assert j_div_re[1][1] == '1\t'
    # Verify exact upstream orphan-last behavior (emits single part)
    assert j_div_re[2][1] == '0\t04dd'

    # Upstream Unpooled.buffer() backing-array over-copy divergence:
    # 29-byte packet at limit=28 (part_content=2, 14*2 + 1) pads the final 1-byte slice to 2 bytes.
    orig_29 = make_bytes(SEED + 29, 29)
    j_heap29 = batch(java, [('split_heap', 'serverbound', 'configuration', '28', orig_29.hex())], scratch)[0]
    r_exact29 = batch(rust, [('split', 'serverbound', 'configuration', '28', orig_29.hex())], scratch)[0]
    assert j_heap29[0] == 'OK' and r_exact29[0] == 'OK'
    j_heap_re = batch(java, [('reassemble', j_heap29[1].split('\t', 1)[1])], scratch)[0]
    r_exact_re = batch(rust, [('reassemble', r_exact29[1].split('\t', 1)[1])], scratch)[0]
    assert j_heap_re[0] == 'OK' and r_exact_re[0] == 'OK'
    # Java's Unpooled.buffer() padded the 1-byte final slice to 2 bytes (trailing 0x00 from backing array)!
    assert j_heap_re[1] == f'0\t{orig_29.hex()}00', j_heap_re
    assert r_exact_re[1] == f'0\t{orig_29.hex()}', r_exact_re

    total_divergences = len(divergences_part) + len(divergences_reassemble) + 1
    print(f'PASS {total_divergences} explicitly classified upstream-accepts/Rust-rejects & allocator divergences')

    # 7. Rust writer threshold / protocol / limit / invalid-original boundary refusals
    rust_writer_refusals = [
        ('split', 'serverbound', 'configuration', '0', '01'),
        ('split', 'serverbound', 'configuration', '1', '01'),
        ('split', 'serverbound', 'configuration', '26', '01'),
        ('split', 'serverbound', 'configuration', str(MAX_PACKET_BYTES + 1), '01'),
        ('split', 'serverbound', 'handshaking', '27', '01'),
        ('split', 'serverbound', 'status', '27', '01'),
        ('split', 'serverbound', 'login', '27', '01'),
        ('split', 'serverbound', 'configuration', '27', ''),
        ('split', 'serverbound', 'configuration', '27', '80'),
        ('split', 'serverbound', 'configuration', '27', '8080808008'),
        ('split', 'serverbound', 'configuration', '27', '8080808080'),
        ('split', 'serverbound', 'configuration', str(MAX_COMPRESSED_LENGTH), make_bytes(1, SERVERBOUND_MAX_CONTENT * MAX_PARTS + 1).hex()),
        ('split', 'clientbound', 'configuration', str(MAX_UNCOMPRESSED_LENGTH), make_bytes(2, MAX_PACKET_BYTES + 1).hex()),
    ]
    r_ref_res = batch(rust, rust_writer_refusals, scratch)
    assert all(s == 'ERR' for s, _ in r_ref_res), r_ref_res
    print(f'PASS {len(rust_writer_refusals)} Rust OutboundSplitter threshold/protocol/limit/ID boundary refusals')

    # 8. Bounded deterministic malformed smoke corpus
    smoke_rng = random.Random(SEED + 13)
    smoke_reqs = []
    for _ in range(256):
        n = smoke_rng.randrange(0, 32)
        raw = bytes(smoke_rng.randrange(256) for _ in range(n))
        smoke_reqs.append(('part_decode', raw.hex()))
    j_smoke = batch(java, smoke_reqs, scratch)
    r_smoke = batch(rust, smoke_reqs, scratch)
    smoke_shared_accept = 0
    for req, j, r in zip(smoke_reqs, j_smoke, r_smoke):
        if r[0] == 'OK':
            assert j == r, (req, j, r)
            smoke_shared_accept += 1
    print(f'PASS {len(smoke_reqs)} bounded smoke inputs: every Rust acceptance agrees ({smoke_shared_accept} acceptances)')

    report = {
        'baseline': {'minecraft': '1.21.1', 'protocol': 767, 'neoforge': '21.1.248'},
        'seed': SEED,
        'threshold_checks': len(limit_inputs),
        'codec_part_roundtrips': len(part_cases),
        'literal_anchors': 2,
        'rust_to_java_transport_cases': len(rust_to_java_cases),
        'rust_to_java_multipart_reassemblies': len(j_reassemble_reqs),
        'java_to_rust_transport_cases': len(java_to_rust_cases),
        'java_to_rust_multipart_reassemblies': len(r_reassemble_reqs),
        'exact_wire_parity_cases': exact_wire_matches,
        'consecutive_reassembly_checks': 2,
        'shared_malformed': len(malformed_reqs),
        'classified_policy_divergences': total_divergences,
        'rust_writer_boundary_refusals': len(rust_writer_refusals),
        'bounded_smoke_inputs': len(smoke_reqs),
        'smoke_shared_acceptances': smoke_shared_accept,
        'java_version': subprocess.run(java[:1] + ['-version'], capture_output=True, text=True, check=True).stderr.strip(),
        'rust_driver_sha256': hashlib.sha256(args.rust_bin.read_bytes()).hexdigest(),
        'source_adaptation': json.loads((scratch / 'split-source-adaptation.json').read_text()),
        'runtime_jar_sha256': hashlib.sha256((scratch / 'runtime.jar').read_bytes()).hexdigest(),
        'unchanged_official_classfiles': len(official_classes),
        'official_split_class_sha256': {
            name: official_classes[name]
            for name in ('vw.class', 'vr.class', 'yx.class', 'akr.class', 'zh.class', 'aaj.class', 'aaj$b.class')
        },
        'test_driver_sha256': {
            str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in (
                Path(__file__).resolve(),
                Path(__file__).resolve().with_name('prepare_split.py'),
                Path(__file__).resolve().with_name('SplitReference.java'),
                ROOT / 'src/bin/split-reference.rs',
            )
        },
        'limitations': [
            'Source-extracted NeoForge SplitPacketPayload, NeoForgeStreamCodecs.UNBOUNDED_BYTE_ARRAY, and GenericPacketSplitter core logic, not a full NeoForge server installation.',
            'No live Minecraft server connection, socket framing/compression/encryption, or world join tested here (those are covered separately by the Horizon integration suite).',
            'Known stricter Rust safety policies (empty/marker-only/unknown markers, duplicate/orphan ordering, 1 MiB part / 8 MiB packet / 256 part caps, exact-slice no-padding) are retained and explicitly classified rather than relaxed.',
            'Bounded deterministic suite, not exhaustive or coverage-guided fuzzing.',
        ],
    }
    if args.report:
        args.report.write_text(json.dumps(report, indent=2) + '\n')
    print('PASS actual Java 21 / official MC 1.21.1 / source-extracted NeoForge 21.1.248 split differential suite')


if __name__ == '__main__':
    main()
