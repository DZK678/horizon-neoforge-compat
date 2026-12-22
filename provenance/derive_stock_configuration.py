#!/usr/bin/env python3
"""Derive the stock NeoForge 21.1.248 configuration-task facts the test profile relies on.

Reads only public, checksum-verified NeoForge artifacts, in memory:
  * neoforge-21.1.248-sources.jar   (NeoForge's own Java sources)
  * neoforge-21.1.248-userdev.jar   (Minecraft source patches)
  * neoforge-21.1.248-universal.jar (NeoForge's shipped META-INF/neoforge.mods.toml)
  * fancymodloader loader 4.0.43    (the FML build userdev's config.json pins;
                                     MinecraftModInfo builds the `minecraft` mod's config)
No Minecraft jar, mappings, Java toolchain or mod jar is fetched; nothing is executed.

What it derives, each by parsing the pinned text rather than by hand:
  * the server's configuration-phase task order and every task's gate
    (ServerConfigurationPacketListenerImpl patch + ConfigurationInitialization);
  * the stock server's negotiable channels (NetworkInitialization, GenericPacketSplitter);
  * the stock modded feature-flag set (empty: neither stock mod declares `featureFlags`);
  * the stock data maps and whether any is mandatory (none is);
  * that NeoForge registers a SERVER config (so `config_file` would carry data if offered).

    python3 provenance/derive_stock_configuration.py          # print derived JSON
    python3 provenance/derive_stock_configuration.py --check  # compare with committed JSON
"""
from pathlib import Path
import hashlib, io, json, re, sys, urllib.request, zipfile

HERE = Path(__file__).parent
OUT = HERE / 'stock-configuration-21.1.248.json'
NEO = 'https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.248/'
FML = 'https://maven.neoforged.net/releases/net/neoforged/fancymodloader/loader/4.0.43/loader-4.0.43.jar'
PINNED = {
    'sources': (NEO + 'neoforge-21.1.248-sources.jar',
                'b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f'),
    'userdev': (NEO + 'neoforge-21.1.248-userdev.jar',
                '9278d08154a82927391ed5257481f56d6d0fcb147822c6a79ec9b5129799e79a'),
    'universal': (NEO + 'neoforge-21.1.248-universal.jar',
                  '90a56f70425711b4e1a4b94ff0c2904ae9f6d74ca6478b3b2152ac794a07b8e5'),
    'fml_loader': (FML, 'ba406038d0ce8242391bb23b9974648748d217b67332c0db620fcabf50edbc37'),
}
N = 'net/neoforged/neoforge/'
SCPLI = 'patches/net/minecraft/server/network/ServerConfigurationPacketListenerImpl.java.patch'
READ = [
    N + 'network/ConfigurationInitialization.java',
    N + 'network/NetworkInitialization.java',
    N + 'network/filters/GenericPacketSplitter.java',
    N + 'network/registration/NetworkRegistry.java',
    N + 'network/negotiation/NetworkComponentNegotiator.java',
    N + 'network/configuration/CommonVersionTask.java',
    N + 'network/configuration/CommonRegisterTask.java',
    N + 'network/configuration/SyncRegistries.java',
    N + 'network/configuration/SyncConfig.java',
    N + 'network/configuration/RegistryDataMapNegotiation.java',
    N + 'network/configuration/CheckExtensibleEnums.java',
    N + 'network/configuration/CheckFeatureFlags.java',
    N + 'network/ConfigSync.java',
    N + 'common/util/flag/FeatureFlagLoader.java',
    N + 'common/NeoForgeMod.java',
    N + 'registries/datamaps/builtin/NeoForgeDataMaps.java',
]


def fetch(url, sha, limit=96 * 1024 * 1024):
    data = urllib.request.urlopen(url, timeout=180).read(limit + 1)
    assert len(data) <= limit, f'{url} larger than {limit} bytes'
    got = hashlib.sha256(data).hexdigest()
    assert got == sha, f'{url}: sha256 {got} != pinned {sha}'
    published = urllib.request.urlopen(url + '.sha256', timeout=60).read(256).decode().strip()
    assert published == sha, f'{url}: publisher .sha256 {published} != pinned {sha}'
    return zipfile.ZipFile(io.BytesIO(data))


def ordered(text, needles, label):
    """Assert each needle occurs, in this order, and return their offsets."""
    at, offsets = -1, []
    for needle in needles:
        i = text.find(needle, at + 1)
        assert i > at, f'{label}: {needle!r} missing or out of order'
        offsets.append(i)
        at = i
    return offsets


def payload_ids(src):
    """Payload class simple name -> TYPE/ID ResourceLocation, from the payload sources."""
    ids = {}
    pat = re.compile(r'ResourceLocation\.(?:fromNamespaceAndPath\((?:NeoForgeVersion\.MOD_ID|"(\w+)"),\s*"([\w/.-]+)"\)'
                     r'|withDefaultNamespace\("([\w/.-]+)"\))')
    for name in src.namelist():
        if not (name.startswith(N + 'network/payload/') and name.endswith('.java')):
            continue
        text = src.read(name).decode()
        m = pat.search(text)
        if m:
            ns = m.group(1) or ('neoforge' if m.group(2) else 'minecraft')
            ids[name.rsplit('/', 1)[1][:-5]] = f'{ns}:{m.group(2) or m.group(3)}'
    return ids


def server_channels(src, ids):
    out = []
    reg = re.compile(r'\.(configuration|play|common)(ToClient|ToServer|Bidirectional)\(\s*(\w+)\.TYPE')
    flows = {'ToClient': 'CLIENTBOUND', 'ToServer': 'SERVERBOUND', 'Bidirectional': None}
    for path in (N + 'network/NetworkInitialization.java', N + 'network/filters/GenericPacketSplitter.java'):
        text = src.read(path).decode()
        assert text.count('event.registrar("1")') == 1 and '.optional()' in text, path
        for phase, flow, cls in reg.findall(text):
            phases = ['configuration', 'play'] if phase == 'common' else [phase]
            for p in phases:
                out.append({'phase': p, 'id': ids[cls], 'version': '1',
                            'flow': flows[flow], 'optional': True})
    out.sort(key=lambda c: (c['phase'], c['id']))
    return out


def derive():
    z = {k: fetch(*v) for k, v in PINNED.items()}
    src, ud = z['sources'], z['userdev']
    files = {p: hashlib.sha256(src.read(p)).hexdigest() for p in READ}
    patch_raw = ud.read(SCPLI)
    files[SCPLI] = hashlib.sha256(patch_raw).hexdigest()
    patch = patch_raw.decode()
    t = lambda p: src.read(p).decode()

    # Vanilla+NeoForge ordering inside ServerConfigurationPacketListenerImpl (userdev patch).
    ordered(patch, [
        'MinecraftUnregisterPayload(', 'MinecraftRegisterPayload(', 'ModdedNetworkQueryPayload(java.util.Map.of())',
        'ClientboundPingPacket(0)', 'private void runConfiguration()', 'new BrandPayload(',
        'ClientboundUpdateEnabledFeaturesPacket(', 'ConfigurationInitialization.configureEarlyTasks(',
        'new SynchronizeRegistriesTask(', 'this.addOptionalTasks();', 'ServerResourcePackConfigurationTask(',
        'RegisterConfigurationTasksEvent(this)', 'ModdedNetworkQueryPayload moddedEnvironmentPayload',
        'initializeNeoForgeConnection(this, moddedEnvironmentPayload.queries())', 'handlePong(',
        'p_295142_.getId() == 0', 'this.runConfiguration();', 'handleConfigurationFinished(',
        'finishCurrentTask(JoinWorldTask.TYPE)'], SCPLI)
    assert 'JoinWorldTask()' not in patch  # its queue position is vanilla text, not in the patch

    ci = t(N + 'network/ConfigurationInitialization.java')
    ordered(ci, ['FrozenRegistrySyncStartPayload.TYPE) &&', 'FrozenRegistryPayload.TYPE) &&',
                 'FrozenRegistrySyncCompletedPayload.TYPE) &&', 'isMemoryConnection()', 'new SyncRegistries()',
                 'hasChannel(CommonVersionPayload.TYPE) && listener.hasChannel(CommonRegisterPayload.TYPE)',
                 'new CommonVersionTask()', 'new CommonRegisterTask()', 'hasChannel(ConfigFilePayload.TYPE)',
                 'new SyncConfig(listener)', 'new RegistryDataMapNegotiation(listener)',
                 'new CheckExtensibleEnums(listener)', 'new CheckFeatureFlags(listener)'], 'ConfigurationInitialization')
    nr = t(N + 'network/registration/NetworkRegistry.java')
    ordered(nr, ['BUILTIN_PAYLOADS = ImmutableMap.of(', 'CommonVersionPayload.ID', 'CommonRegisterPayload.ID'], 'builtins')
    ordered(nr, ['public static void checkPacket(Packet<?> packet, ServerCommonPacketListener listener)',
                 'BUILTIN_PAYLOADS.containsKey(id)', 'hasChannel(listener,', 'throw new UnsupportedOperationException'], 'checkPacket')
    ordered(nr, ['public static void onMinecraftRegister', 'getOrCreateAdHocChannels(connection).addAll'], 'ad-hoc')
    ordered(nr, ['return ChannelAttributes.getOrCreateAdHocChannels(connection).contains(payloadId);'], 'hasChannel')
    ordered(t(N + 'network/configuration/SyncConfig.java'),
            ['ConfigSync.syncConfigs().forEach(sender);', 'listener().finishCurrentTask(type());'], 'SyncConfig')
    ordered(t(N + 'network/configuration/RegistryDataMapNegotiation.java'),
            ['if (!listener.hasChannel(KnownRegistryDataMapsPayload.TYPE))', 'filter(DataMapType::mandatorySync)',
             'listener.disconnect(', 'listener.finishCurrentTask(TYPE);'], 'RegistryDataMapNegotiation')
    ff = t(N + 'network/configuration/CheckFeatureFlags.java')
    ordered(ff, ['isMemoryConnection()', 'isOther() || !listener.hasChannel(FeatureFlagDataPayload.TYPE)',
                 'if (!moddedFlags.isEmpty())', 'listener.disconnect(', 'listener.finishCurrentTask(TYPE);',
                 'new FeatureFlagDataPayload(moddedFlags)', 'localFlags.equals(remoteFlags)',
                 'FeatureFlagAcknowledgePayload.INSTANCE', 'context.finishCurrentTask(TYPE);',
                 'filter(e -> e.getValue().isModded())'], 'CheckFeatureFlags')
    ordered(t(N + 'common/util/flag/FeatureFlagLoader.java'),
            ['getConfigElement("featureFlags")', 'builder.create(flagLocation, true);'], 'FeatureFlagLoader')

    # Stock modded feature flags: the only mods on a stock server are `minecraft` and `neoforge`.
    toml = z['universal'].read('META-INF/neoforge.mods.toml').decode()
    assert re.findall(r'modId\s*=\s*"(\w+)"', toml) == ['neoforge'] and 'featureFlags' not in toml
    mc_info = z['fml_loader'].read('net/neoforged/fml/loading/moddiscovery/locators/MinecraftModInfo.class')
    assert b'modId' in mc_info and b'minecraft' in mc_info and b'featureFlags' not in mc_info
    loader_pin = json.loads(ud.read('config.json'))['libraries']
    assert 'net.neoforged.fancymodloader:loader:4.0.43' in loader_pin

    # Data maps: every builtin `.synced(codec, mandatory)`; none elsewhere in the sources.
    dm = t(N + 'registries/datamaps/builtin/NeoForgeDataMaps.java')
    maps = [{'id': f'neoforge:{i}', 'mandatory_sync': m == 'true'}
            for i, m in re.findall(r'id\("(\w+)"\),\s*Registries\.\w+,\s*\w+\.CODEC\)\.synced\(\w+\.\w+,\s*(true|false)\)', dm)]
    elsewhere = [n for n in src.namelist() if n.endswith('.java') and n != N + 'registries/datamaps/builtin/NeoForgeDataMaps.java'
                 and n != N + 'registries/datamaps/AdvancedDataMapType.java' and '.synced(' in src.read(n).decode()]
    assert len(maps) == 10 and not elsewhere, (maps, elsewhere)
    assert 'container.registerConfig(ModConfig.Type.SERVER, NeoForgeConfig.serverSpec);' in t(N + 'common/NeoForgeMod.java')

    return {
        'baseline': {'minecraft': '1.21.1', 'protocol': 767, 'neoforge': '21.1.248'},
        'artifacts': {k: {'url': v[0], 'sha256': v[1]} for k, v in PINNED.items()},
        'files_sha256': dict(sorted(files.items())),
        'server_channels': server_channels(src, payload_ids(src)),
        'builtin_payloads': sorted(['minecraft:register', 'minecraft:unregister', 'neoforge:register', 'neoforge:network',
                                    'neoforge:modded_network_setup_failed', 'c:version', 'c:register']),
        'task_order': [
            {'task': 'vanilla:brand', 'gate': 'always', 'owner': 'host'},
            {'task': 'vanilla:update_enabled_features', 'gate': 'always', 'owner': 'host'},
            {'task': 'neoforge:sync_registries', 'gate': 'frozen_registry_sync_start, frozen_registry and frozen_registry_sync_completed negotiated, not in-memory', 'owner': 'loader'},
            {'task': 'minecraft:synchronize_registries', 'gate': 'always', 'owner': 'host'},
            {'task': 'minecraft:server_resource_pack', 'gate': 'server resource pack configured (stock: none)', 'owner': 'host'},
            {'task': 'neoforge:common_version', 'gate': 'c:version and c:register both known when the pong(0) runs configuration', 'owner': 'loader'},
            {'task': 'neoforge:common_register', 'gate': 'same as common_version', 'owner': 'loader'},
            {'task': 'neoforge:sync_config', 'gate': 'config_file negotiated', 'owner': 'loader'},
            {'task': 'neoforge:registry_data_map_negotiation', 'gate': 'always; without known_registry_data_maps finishes unless a data map is mandatory', 'owner': 'loader'},
            {'task': 'neoforge:check_extensible_enums', 'gate': 'always for NEOFORGE connections; the send is refused by checkPacket unless extensible_enum_data is negotiated', 'owner': 'loader'},
            {'task': 'neoforge:check_feature_flags', 'gate': 'always; without feature_flags finishes unless the server has modded flags', 'owner': 'loader'},
            {'task': 'minecraft:join_world', 'gate': 'always last (vanilla text, not in the patch: unverified from pinned bytes)', 'owner': 'host'},
        ],
        'stock_modded_feature_flags': [],
        'stock_mods_checked_for_feature_flags': ['minecraft (FML 4.0.43 MinecraftModInfo)', 'neoforge (universal neoforge.mods.toml)'],
        'stock_data_maps': maps,
        'neoforge_registers_server_config': True,
        'test_profile_offers': ['neoforge:extensible_enum_ack', 'neoforge:extensible_enum_data',
                                'neoforge:feature_flags', 'neoforge:feature_flags_ack'],
        'test_profile_does_not_offer': {
            'neoforge:config_file': 'no host applies NeoForge server config; SyncConfig is not registered',
            'neoforge:frozen_registry*': 'no host applies frozen registry snapshots; SyncRegistries is not added',
            'neoforge:known_registry_data_maps*': 'no host applies data maps; no stock data map is mandatory, so the task finishes',
            'neoforge:split': 'transport, owned by the Horizon companion, not a configuration task',
        },
    }


def main():
    derived = json.dumps(derive(), indent=2) + '\n'
    if '--check' in sys.argv:
        if OUT.read_text() != derived:
            sys.exit(f'{OUT.name} differs from the pinned sources; rerun without --check')
        print(f'{OUT.name} matches the pinned 21.1.248 sources')
    else:
        print(derived, end='')


if __name__ == '__main__':
    main()
