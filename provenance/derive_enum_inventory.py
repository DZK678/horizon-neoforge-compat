#!/usr/bin/env python3
"""Derive the test-profile networked extensible-enum inventory from pinned sources.

Reads only public NeoForge 21.1.248 artifacts, in memory: the userdev jar's
Minecraft source patches (where the `@NetworkedEnum` annotations are added) and
the NeoForge sources jar (to prove NeoForge itself annotates no further enum).
No Java, Minecraft jar, mappings bundle, proprietary asset or mod jar is fetched.

`CheckExtensibleEnums.collectNetworkedEnumClasses` keeps classes that carry
`@NetworkedEnum`, are enums and implement `IExtensibleEnum`; the stock client
extends none of them, so every entry is unextended (no `ExtensionData`).

    python3 provenance/derive_enum_inventory.py          # print derived JSON
    python3 provenance/derive_enum_inventory.py --check  # compare with committed JSON
"""
from pathlib import Path
import hashlib, io, json, re, sys, urllib.request, zipfile

HERE = Path(__file__).parent
OUT = HERE / 'extensible-enum-inventory-21.1.248.json'
BASE = 'https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.248/'
USERDEV = BASE + 'neoforge-21.1.248-userdev.jar'
SOURCES = BASE + 'neoforge-21.1.248-sources.jar'
SOURCES_SHA256 = 'b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f'
ANNOTATION = re.compile(
    r'^\+\s*@net\.neoforged\.fml\.common\.asm\.enumextension\.NetworkedEnum\('
    r'net\.neoforged\.fml\.common\.asm\.enumextension\.NetworkedEnum\.NetworkCheck\.'
    r'(CLIENTBOUND|SERVERBOUND|BIDIRECTIONAL)\)\s*$')
DECLARATION = re.compile(r'^\+(\s*)(?:public\s+)?(?:static\s+)?enum\s+(\w+)\s+implements\s+([^{]*)\{')
EXTENSIBLE = 'net.neoforged.fml.common.asm.enumextension.IExtensibleEnum'


def fetch(url, limit):
    data = urllib.request.urlopen(url, timeout=120).read(limit + 1)
    assert len(data) <= limit, f'{url} larger than {limit} bytes'
    return data


def encode(entries):
    """ExtensibleEnumDataPayload body: VarInt count, then per class (sorted, as
    the Rust encoder does) STRING_UTF8 name, STRING_UTF8 check, optional=0."""
    def varint(n):
        out = bytearray()
        while True:
            b = n & 0x7F
            n >>= 7
            out.append(b | (0x80 if n else 0))
            if not n:
                return bytes(out)
    def string(s):
        raw = s.encode('utf-8')
        return varint(len(raw)) + raw
    body = varint(len(entries))
    for e in sorted(entries, key=lambda e: e['class']):
        body += string(e['class']) + string(e['network_check']) + b'\x00'
    return body


def derive():
    userdev = fetch(USERDEV, 64 * 1024 * 1024)
    userdev_sha = hashlib.sha256(userdev).hexdigest()
    official = fetch(USERDEV + '.sha256', 256).decode().strip()
    assert official == userdev_sha, 'userdev publisher checksum mismatch'
    sources = fetch(SOURCES, 16 * 1024 * 1024)
    assert hashlib.sha256(sources).hexdigest() == SOURCES_SHA256, 'sources hash mismatch'

    entries, patch_hashes = [], {}
    with zipfile.ZipFile(io.BytesIO(userdev)) as z:
        for name in sorted(z.namelist()):
            if not (name.startswith('patches/') and name.endswith('.java.patch')):
                continue
            raw = z.read(name)
            text = raw.decode('utf-8')
            if 'NetworkedEnum' not in text:
                continue
            patch_hashes[name] = hashlib.sha256(raw).hexdigest()
            lines = text.splitlines()
            found = 0
            for i, line in enumerate(lines):
                m = ANNOTATION.match(line)
                if not m:
                    assert '@net.neoforged.fml.common.asm.enumextension.NetworkedEnum' not in line \
                        or not line.startswith('+'), f'unparsed annotation in {name}: {line}'
                    continue
                decl = next(l for l in lines[i + 1:] if not re.match(r'^\+\s*@', l))
                d = DECLARATION.match(decl)
                assert d, f'no enum declaration after annotation in {name}: {decl}'
                assert EXTENSIBLE in d.group(3), f'{name}: annotated enum not IExtensibleEnum'
                path = name[len('patches/'):-len('.java.patch')]
                package, outer = path.rsplit('/', 1)
                simple = d.group(2)
                # Top-level enum: file stem; nested enum: one level inside it
                # (indented declaration), Class.getName() uses '$'.
                if simple == outer:
                    assert d.group(1) == '', f'{name}: top-level enum indented'
                    binary = f"{package.replace('/', '.')}.{simple}"
                else:
                    assert d.group(1) == '    ', f'{name}: unsupported nesting depth'
                    binary = f"{package.replace('/', '.')}.{outer}${simple}"
                entries.append({'class': binary, 'network_check': m.group(1), 'extended': False})
                found += 1
            assert found, f'{name}: mentions NetworkedEnum but adds no annotation'
    with zipfile.ZipFile(io.BytesIO(sources)) as z:
        neoforge_users = sorted(
            n for n in z.namelist() if n.endswith('.java') and b'NetworkedEnum' in z.read(n))
    assert neoforge_users == ['net/neoforged/neoforge/network/configuration/CheckExtensibleEnums.java'], \
        f'NeoForge sources reference NetworkedEnum elsewhere: {neoforge_users}'
    entries.sort(key=lambda e: e['class'])
    assert len({e['class'] for e in entries}) == len(entries), 'duplicate class'
    body = encode(entries)
    return {
        'baseline': 'NeoForge 21.1.248 / Minecraft 1.21.1 / protocol 767',
        'scope': 'Test profile only. Stock client: minecraft + neoforge mod files, no enum extensions. '
                 'Not a Horizon host scan; production Loader::new still refuses the channel.',
        'userdev_artifact': USERDEV,
        'userdev_sha256': userdev_sha,
        'sources_artifact': SOURCES,
        'sources_sha256': SOURCES_SHA256,
        'neoforge_sources_networked_enum_references': neoforge_users,
        'annotated_patch_sha256': patch_hashes,
        'entries': entries,
        'wire_body_hex': body.hex(),
        'wire_body_sha256': hashlib.sha256(body).hexdigest(),
    }


def main():
    derived = json.dumps(derive(), indent=2) + '\n'
    if '--check' in sys.argv:
        assert OUT.read_text() == derived, f'{OUT.name} differs from the pinned sources'
        print(f'Verified {OUT.name} against pinned NeoForge 21.1.248 userdev and sources artifacts')
    else:
        sys.stdout.write(derived)


if __name__ == '__main__':
    main()
