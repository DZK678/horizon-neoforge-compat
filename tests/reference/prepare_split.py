#!/usr/bin/env python3
"""Prepare exact upstream NeoForge 21.1.248 split codecs outside the checkout.
No game/source redistribution. Requires Python 3.11+ and a Java 21 JDK.
See docs/java-split-reference.md.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import urllib.request
import zipfile

NF_URL = 'https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.248/neoforge-21.1.248-sources.jar'
NF_SHA256 = 'b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f'
SERVER_SHA1 = '59353fb40c36d304f2035d51e7d6e6baa98dc05c'
MAPPINGS_SHA1 = '03f8985492bda0afc0898465341eb0acef35f570'
INNER_JAR_SHA256 = 'c301de10f575027d13eac18c7f34409d60648cf56a35d566aa1f530ff617840a'
VERSION_JSON_SHA256S = {
    'c777c905e70200bf7320364d9478b6c069c5599c348cbb22498b9d79e7f2faab',
    'bb0a1413744530df54451e4f973bac81b1e27477999e79cfe7e66aaf6d4db6e6',
}
ROOT = Path(__file__).resolve().parents[2]


def fetch(url, dest, digest=None, algorithm='sha1'):
    if not dest.exists():
        temp = dest.with_suffix(dest.suffix + '.partial')
        urllib.request.urlretrieve(url, temp)
        temp.replace(dest)
    data = dest.read_bytes()
    if digest and hashlib.new(algorithm, data).hexdigest() != digest:
        raise ValueError(f'checksum mismatch: {dest.name}; remove corrupt cache and retry')
    return data


def block(text, start):
    """Extract one balanced brace block from pinned upstream source."""
    i = text.index(start)
    opening = text.index('{', i)
    level = 1
    end = opening + 1
    while level:
        level += (text[end] == '{') - (text[end] == '}')
        end += 1
    return text[i:end]


def statement(text, start):
    """Extract one semicolon-terminated field/method statement (balanced braces)."""
    i = text.index(start)
    level = 0
    end = i
    while end < len(text):
        ch = text[end]
        if ch == '{':
            level += 1
        elif ch == '}':
            level -= 1
        elif ch == ';' and level == 0:
            return text[i:end + 1]
        end += 1
    raise ValueError(f'unterminated statement: {start}')


def generate(scratch):
    manifest = json.loads((ROOT / 'provenance/split.json').read_text())
    replacements = {
        'FriendlyByteBuf': 'vw',
        'CompressionDecoder': 'vr',
        'StreamCodec': 'yx',
        'PacketFlow': 'zh',
        'temporaryBuf.writeResourceLocation(': 'temporaryBuf.a(',
        'ResourceLocation': 'akr',
        'CustomPacketPayload': 'aaj',
        'Packet<?>': 'SplitPacketPayload',
        'NeoForgeVersion.MOD_ID': '"neoforge"',
        'yx.composite': 'yx.a',
        'akr.fromNamespaceAndPath': 'akr.a',
        'SplitPacketPayload.TYPE.id()': 'SplitPacketPayload.TYPE.a()',
        'buf.readByteArray()': 'buf.b()',
        'buf.writeByteArray(data)': 'buf.a(data)',
        'temporaryBuf.writeByte(': 'temporaryBuf.k(',
        'temporaryBuf.writeVarInt(': 'temporaryBuf.c(',
        'temporaryBuf.writeInt(': 'temporaryBuf.p(',
        'vr.MAXIMUM_COMPRESSED_LENGTH': 'vr.a',
        'vr.MAXIMUM_UNCOMPRESSED_LENGTH': 'vr.b',
        'case SERVERBOUND': 'case a',
        'case CLIENTBOUND': 'case b',
    }
    generated = scratch / 'split-generated'
    generated.mkdir(exist_ok=True)
    report = {'baseline': manifest['baseline'], 'transformations': replacements, 'sources': {}}

    with zipfile.ZipFile(scratch / 'neoforge-sources.jar') as archive:
        sources = {}
        for path, expected in manifest['source_files'].items():
            data = archive.read(path)
            assert hashlib.sha256(data).hexdigest() == expected, path
            sources[Path(path).stem] = (path, expected, data.decode())

    # 1. NeoForgeStreamCodecs: exact UNBOUNDED_BYTE_ARRAY field
    path, expected, text = sources['NeoForgeStreamCodecs']
    header = text.split('package ', 1)[0]
    unbounded = statement(text, 'public static final StreamCodec<FriendlyByteBuf, byte[]> UNBOUNDED_BYTE_ARRAY =')
    selected = header + 'public final class NeoForgeStreamCodecs {\n    ' + unbounded + '\n}\n'
    for old, new in replacements.items():
        selected = selected.replace(old, new)
    selected = selected.replace('NeoForgeyxs', 'NeoForgeStreamCodecs')
    (generated / 'NeoForgeStreamCodecs.java').write_text(selected)
    report['sources'][path] = {
        'upstream_sha256': expected,
        'adapted_sha256': hashlib.sha256(selected.encode()).hexdigest(),
    }

    # 2. SplitPacketPayload: exact record, TYPE, STREAM_CODEC, type()
    path, expected, text = sources['SplitPacketPayload']
    header = text.split('package ', 1)[0]
    record_body = block(text, 'public record SplitPacketPayload(byte[] payload) implements CustomPacketPayload')
    record_body = record_body.replace('public static final Type<', 'public static final aaj.b<')
    record_body = record_body.replace('new Type<>(', 'new aaj.b<>(')
    record_body = record_body.replace('public Type<SplitPacketPayload> type()', 'public aaj.b<SplitPacketPayload> a()')
    selected = header + record_body + '\n'
    for old, new in replacements.items():
        selected = selected.replace(old, new)
    selected = selected.replace('NeoForgeyxs', 'NeoForgeStreamCodecs')
    (generated / 'SplitPacketPayload.java').write_text(selected)
    report['sources'][path] = {
        'upstream_sha256': expected,
        'adapted_sha256': hashlib.sha256(selected.encode()).hexdigest(),
    }

    # 3. GenericPacketSplitter: exact constants, SizeLimits, determineMaxPayloadSize,
    #    createPacket, encode splitting loop, and receivedPacket reassembly state machine.
    path, expected, text = sources['GenericPacketSplitter']
    header = text.split('package ', 1)[0]
    size_limits = block(text, 'private record SizeLimits(int packet, int part)')
    compressed = statement(text, 'private static final SizeLimits compressedSizeLimits =')
    uncompressed = statement(text, 'private static final SizeLimits uncompressedSizeLimits =')
    state_first = statement(text, 'private static final byte STATE_FIRST =')
    state_last = statement(text, 'private static final byte STATE_LAST =')
    create_packet = block(text, 'private static Packet<?> createPacket(PacketFlow flow, byte[] payload)')
    determine_max = block(text, 'public static int determineMaxPayloadSize(int maxPacketSize)')

    # Extract exact splitting loop body from encode(...)
    encode_src = block(text, 'protected void encode(ChannelHandlerContext ctx, Packet<?> packet, List<Object> out)')
    loop_start = encode_src.index('if (buf.readableBytes() <= sizeLimits.packet())')
    loop_end = encode_src.index('} finally {')
    split_loop = encode_src[loop_start:loop_end]
    # Parameterize flow and return list without altering the splitting arithmetic/copying.
    split_loop = split_loop.replace('out.add(packet);\n                return;', 'return null;')
    split_loop = split_loop.replace('encoder.getProtocolInfo().flow()', 'flow')

    # Extract exact receivedPacket body
    recv_src = block(text, 'private void receivedPacket(SplitPacketPayload payload, IPayloadContext context)')
    recv_body_start = recv_src.index('byte state = payload.payload()[0];')
    recv_decode_line = recv_src.index('Packet<?> packet = context.connection()')
    recv_prefix = recv_src[recv_body_start:recv_decode_line]
    recv_prefix = recv_prefix.replace('LOGGER.warn(', '// LOGGER.warn(')

    selected = (
        header
        + 'import io.netty.buffer.Unpooled;\n'
        + 'import java.util.ArrayList;\n'
        + 'import java.util.List;\n\n'
        + 'public final class GenericPacketSplitterCore {\n'
        + '    ' + size_limits.replace('private record SizeLimits', 'public record SizeLimits') + '\n\n'
        + '    ' + compressed.replace('private static final', 'public static final') + '\n'
        + '    ' + uncompressed.replace('private static final', 'public static final') + '\n'
        + '    ' + state_first.replace('private static final', 'public static final') + '\n'
        + '    ' + state_last.replace('private static final', 'public static final') + '\n\n'
        + '    public static List<SplitPacketPayload> encodeBytes(zh flow, int packetLimit, byte[] original, boolean useUnpooledHeap) {\n'
        + '        var sizeLimits = new SizeLimits(packetLimit);\n'
        + '        List<SplitPacketPayload> out = new ArrayList<>();\n'
        + '        FriendlyByteBuf buf = useUnpooledHeap ? new FriendlyByteBuf(Unpooled.buffer()) : new FriendlyByteBuf(Unpooled.wrappedBuffer(original));\n'
        + '        try {\n'
        + '            if (useUnpooledHeap) { buf.writeBytes(original); }\n'
        + '            ' + split_loop
        + '            return out;\n'
        + '        } finally {\n'
        + '            buf.release();\n'
        + '        }\n'
        + '    }\n\n'
        + '    private final List<byte[]> receivedBuffers = new ArrayList<>();\n\n'
        + '    public boolean isPending() { return !receivedBuffers.isEmpty(); }\n\n'
        + '    public byte[] receivedPacket(SplitPacketPayload payload) {\n'
        + '        ' + recv_prefix
        + '                byte[] result = new byte[full.readableBytes()];\n'
        + '                full.readBytes(result);\n'
        + '                return result;\n'
        + '            } finally {\n'
        + '                receivedBuffers.clear();\n'
        + '                full.release();\n'
        + '            }\n'
        + '        }\n'
        + '        return null;\n'
        + '    }\n\n'
        + '    ' + create_packet.replace('private static', 'public static').replace('new ServerboundCustomPayloadPacket(new SplitPacketPayload(payload))', 'new SplitPacketPayload(payload)').replace('new ClientboundCustomPayloadPacket(new SplitPacketPayload(payload))', 'new SplitPacketPayload(payload)') + '\n\n'
        + '    ' + determine_max + '\n'
        + '}\n'
    )
    for old, new in replacements.items():
        selected = selected.replace(old, new)
    (generated / 'GenericPacketSplitterCore.java').write_text(selected)
    report['sources'][path] = {
        'upstream_sha256': expected,
        'adapted_sha256': hashlib.sha256(selected.encode()).hexdigest(),
    }

    (scratch / 'split-source-adaptation.json').write_text(json.dumps(report, indent=2) + '\n')
    return generated


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--scratch', type=Path, required=True)
    parser.add_argument('--java-home', type=Path, required=True)
    args = parser.parse_args()
    scratch = args.scratch.resolve()
    if scratch == ROOT or ROOT in scratch.parents:
        parser.error('scratch must be outside the repository')
    scratch.mkdir(parents=True, exist_ok=True)

    fetch(NF_URL, scratch / 'neoforge-sources.jar', NF_SHA256, 'sha256')
    publisher = urllib.request.urlopen(NF_URL + '.sha256', timeout=90).read().decode().split()[0]
    assert publisher == NF_SHA256

    if not (scratch / 'version.json').exists():
        manifest = json.loads(fetch('https://piston-meta.mojang.com/mc/game/version_manifest_v2.json', scratch / 'manifest.json'))
        version = next(v for v in manifest['versions'] if v['id'] == '1.21.1')
        fetch(version['url'], scratch / 'version.json', version['sha1'])
    assert hashlib.sha256((scratch / 'version.json').read_bytes()).hexdigest() in VERSION_JSON_SHA256S
    metadata = json.loads((scratch / 'version.json').read_text())
    assert metadata['downloads']['server']['sha1'] == SERVER_SHA1
    assert metadata['downloads']['server_mappings']['sha1'] == MAPPINGS_SHA1
    fetch(metadata['downloads']['server_mappings']['url'], scratch / 'server_mappings.txt', MAPPINGS_SHA1)

    mapping_text = (scratch / 'server_mappings.txt').read_text()
    checks = {
        'net.minecraft.network.FriendlyByteBuf -> vw:': [
            'byte[] readByteArray() -> b',
            'net.minecraft.network.FriendlyByteBuf writeByteArray(byte[]) -> a',
            'net.minecraft.network.FriendlyByteBuf writeByte(int) -> k',
            'net.minecraft.network.FriendlyByteBuf writeVarInt(int) -> c',
            'net.minecraft.network.FriendlyByteBuf writeInt(int) -> p',
            'net.minecraft.network.FriendlyByteBuf writeResourceLocation(net.minecraft.resources.ResourceLocation) -> a',
        ],
        'net.minecraft.network.CompressionDecoder -> vr:': [
            'int MAXIMUM_COMPRESSED_LENGTH -> a',
            'int MAXIMUM_UNCOMPRESSED_LENGTH -> b',
        ],
        'net.minecraft.network.codec.StreamCodec -> yx:': [
            'composite(net.minecraft.network.codec.StreamCodec,java.util.function.Function,java.util.function.Function) -> a',
        ],
        'net.minecraft.resources.ResourceLocation -> akr:': [
            'fromNamespaceAndPath(java.lang.String,java.lang.String) -> a',
        ],
        'net.minecraft.network.protocol.PacketFlow -> zh:': [
            'net.minecraft.network.protocol.PacketFlow SERVERBOUND -> a',
            'net.minecraft.network.protocol.PacketFlow CLIENTBOUND -> b',
        ],
        'net.minecraft.network.protocol.common.custom.CustomPacketPayload -> aaj:': [
            'net.minecraft.network.protocol.common.custom.CustomPacketPayload$Type type() -> a',
        ],
        'net.minecraft.network.protocol.common.custom.CustomPacketPayload$Type -> aaj$b:': [
            'net.minecraft.resources.ResourceLocation id() -> a',
        ],
        'net.minecraft.network.protocol.common.ClientboundCustomPayloadPacket -> zn:': [
            'net.minecraft.network.protocol.common.custom.CustomPacketPayload payload() -> b',
        ],
        'net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket -> aab:': [
            'net.minecraft.network.protocol.common.custom.CustomPacketPayload payload() -> b',
        ],
    }
    for header, members in checks.items():
        section = mapping_text[mapping_text.index(header):].split('\nnet.', 1)[0]
        for member in members:
            assert member in section, (header, member)

    if not (scratch / 'inner.jar').exists():
        fetch(metadata['downloads']['server']['url'], scratch / 'server.jar', SERVER_SHA1)
        with zipfile.ZipFile(scratch / 'server.jar') as archive:
            index = archive.read('META-INF/versions.list').decode().strip().split('\t')
            data = archive.read('META-INF/versions/' + index[2])
            assert hashlib.sha256(data).hexdigest() == index[0]
            (scratch / 'inner.jar').write_bytes(data)
    assert hashlib.sha256((scratch / 'inner.jar').read_bytes()).hexdigest() == INNER_JAR_SHA256

    if not (scratch / 'runtime.jar').exists():
        with zipfile.ZipFile(scratch / 'inner.jar') as source, zipfile.ZipFile(scratch / 'runtime.jar', 'w', zipfile.ZIP_DEFLATED) as target:
            for entry in source.infolist():
                if entry.filename.upper().startswith('META-INF/') and entry.filename.upper().endswith(('.SF', '.RSA', '.DSA', '.EC')):
                    continue
                target.writestr(entry, source.read(entry.filename))

    libraries = scratch / 'libraries'
    libraries.mkdir(exist_ok=True)
    groups = {'com.google.code.gson', 'com.google.guava', 'com.mojang', 'io.netty', 'it.unimi.dsi', 'org.slf4j', 'org.apache.logging.log4j', 'org.apache.commons', 'org.joml'}
    for library in metadata['libraries']:
        if library['name'].split(':')[0] not in groups or 'native' in library['name']:
            continue
        artifact = library['downloads']['artifact']
        fetch(artifact['url'], libraries / Path(artifact['path']).name, artifact['sha1'])

    compiler_version = subprocess.run([str(args.java_home / 'bin/javac'), '-version'], capture_output=True, text=True, check=True)
    assert (compiler_version.stdout + compiler_version.stderr).startswith('javac 21.'), 'Java 21 JDK required'

    generated = generate(scratch)
    classes = scratch / 'split-classes'
    classes.mkdir(exist_ok=True)
    cp = f'{scratch / "runtime.jar"}:{libraries}/*'
    command = [str(args.java_home / 'bin/javac'), '-proc:none', '-encoding', 'UTF-8', '-cp', cp, '-d', str(classes)]
    subprocess.run(
        command + [str(p) for p in sorted(generated.glob('*.java'))] + [str(Path(__file__).resolve().with_name('SplitReference.java'))],
        check=True,
        cwd=scratch,
    )
    print('Compiled source-extracted NeoForge 21.1.248 split codecs against official MC 1.21.1.')
    print('Classpath:', f'{classes}:{cp}')


if __name__ == '__main__':
    main()
