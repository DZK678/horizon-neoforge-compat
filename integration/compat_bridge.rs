// SPDX-License-Identifier: MIT
//! Companion glue for a patched Horizon client. Add the compatibility crate as
//! an explicit path/git dependency, then include this module in horizon-client.
//! This is NOT wired into the launcher or a loadable mod. Full engine compilation
//! remains required. check_bridge.py exercises this actual glue against the
//! actual patched endpoint and compatibility library without Horizon dependencies.
//! check_full.py additionally compiles it inside the real patched client library.
use crate::net::early_configuration::{
    Bridge, Factory, Failure, MAX_BODY, Profile, Reassembly, Reply, Result, SplitGrant,
    SplitHandler, Splitting, TransferTarget,
};
use horizon_neoforge_compat::{
    codec::{Id, Phase},
    config_files::{
        self, ConfigFileHost, ConfigFileLimits, ConfigFileTask,
        ConnectionLocality as ConfigLocality, NEOFORGE_SERVER_CONFIG, NeoForgeServerConfig,
        NeoForgeServerConfigCapabilities,
    },
    data_maps::{
        BuiltinDataMapCapabilities, BuiltinDataMapValue, DataMapHost, DataMapKey,
        DataMapSyncLimits, DataMapTask,
    },
    extensible_enums::{
        ConnectionLocality as EnumLocality, EnumEntry, ExtensibleEnumData, ExtensibleEnumHost,
        HostExtensibleEnumTask,
    },
    feature_flags::{HostFlagOffer, HostFlagProfile, HostFlagTask, ImplementationLifetime},
    launcher::{LaunchProfile, TransferPolicy as LaunchTransferPolicy},
    loader::Loader,
    modded::{ConnectionProtocol, Flow},
    negotiation::{Direction, Registration},
    split::{self, OutboundPacket, OutboundSplitter, Reassembler, SplitGrant as CompatSplitGrant},
    task_order::{
        ConfigurationTaskBundle, ConfigurationTaskId, ConfigurationTaskRunner, TaskGraphPolicy,
        TaskOrderDeadlines,
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;
use crate::net::early_configuration::PlugRoute;
use horizon_neoforge_compat::plug::{ActivePlug, Plug, Routed};

fn to_engine_grant(grant: CompatSplitGrant) -> SplitGrant {
    match grant {
        CompatSplitGrant::None => SplitGrant::None,
        CompatSplitGrant::Clientbound => SplitGrant::Clientbound,
        CompatSplitGrant::Serverbound => SplitGrant::Serverbound,
        CompatSplitGrant::Bidirectional => SplitGrant::Bidirectional,
    }
}

/// Derive exact `neoforge:split` offers strictly from the host handlers
/// actually installed on `handler`, per phase and per direction. Offering this
/// still grants nothing without the server's selected setup in that phase.
pub fn split_registrations_for(handler: &dyn SplitHandler) -> Vec<Registration> {
    let mut registrations = Vec::new();
    for (phase, inbound, outbound) in [
        (
            Phase::Configuration,
            handler.reassembler().is_some(),
            handler.splitter().is_some(),
        ),
        (
            Phase::Play,
            handler.play_reassembler().is_some(),
            handler.play_splitter().is_some(),
        ),
    ] {
        let direction = match (inbound, outbound) {
            (false, false) => continue,
            (true, false) => Direction::Clientbound,
            (false, true) => Direction::Serverbound,
            (true, true) => Direction::Bidirectional,
        };
        registrations.push(split::registration(phase, direction));
    }
    registrations
}

/// Constructs fresh handler state for each connection. This version only accepts
/// stateless body callbacks; no stateful required mod/task adapters are supplied.
pub struct CompatFactory {
    pub pack_sha256: [u8; 32],
    pub registrations: fn() -> Vec<Registration>,
}
impl Factory for CompatFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        let registrations = (self.registrations)();
        let loader = Loader::new("1.21.1", 767, "21.1.248", registrations)
            .map_err(|_| Failure("invalid_compatibility_registrations"))?;
        Ok(Box::new(CompatBridge {
            loader: Some(loader),
        }))
    }
}
struct CompatBridge {
    loader: Option<Loader>,
}
impl Bridge for CompatBridge {
    /// Granted only while the server's selected setup accepted the host's own
    /// handler-backed configuration split registration in this live epoch.
    /// Failure, close, unregister, and reset clear the loader's accepted set.
    fn split_grant(&self) -> SplitGrant {
        self.loader.as_ref().map_or(SplitGrant::None, |loader| {
            to_engine_grant(loader.split_grant(Phase::Configuration))
        })
    }
    /// Granted only while the server's selected setup accepted the host's own
    /// handler-backed play split registration in this live epoch. Never
    /// inferred from a configuration grant or registration list.
    fn play_split_grant(&self) -> SplitGrant {
        self.loader.as_ref().map_or(SplitGrant::None, |loader| {
            to_engine_grant(loader.split_grant(Phase::Play))
        })
    }
    fn receive(&mut self, channel: &str, body: &[u8]) -> Result<Vec<Reply>> {
        let loader = self
            .loader
            .as_mut()
            .ok_or(Failure("closed_compatibility_epoch"))?;
        loader
            .receive(channel, body)
            .map(|out| {
                out.into_iter()
                    .map(|reply| Reply {
                        channel: reply.channel.to_string(),
                        body: reply.body,
                    })
                    .collect()
            })
            .map_err(|_| Failure("compatibility_payload_rejected"))
    }
    fn finish(&mut self) -> Result<()> {
        self.loader
            .as_mut()
            .ok_or(Failure("closed_compatibility_epoch"))?
            .finish_configuration()
            .map_err(|_| Failure("compatibility_tasks_or_content_incomplete"))
    }
    fn reset(&mut self) {
        if let Some(mut loader) = self.loader.take() {
            loader.close();
        }
    }
}

/// GOAL.md step 3, unit-test builds ONLY: a fresh stock NeoForge 21.1.248
/// test-profile loader per connection (`Loader::new_test_profile_stock_configuration`,
/// which exists only with the core's `test-profile` feature, enabled through the
/// client's dev-dependency). Its finish is the core's separately compiled
/// `finish_test_profile_configuration`; the production [`CompatFactory`] keeps
/// the always-refusing production finish. Scripted peers only.
#[cfg(test)]
pub struct TestPlayFactory {
    pub pack_sha256: [u8; 32],
    pub split_direction: Option<Direction>,
    pub play_split_direction: Option<Direction>,
}
#[cfg(test)]
impl Factory for TestPlayFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        let mut registrations = Vec::new();
        if let Some(direction) = self.split_direction {
            registrations.push(split::registration(Phase::Configuration, direction));
        }
        if let Some(direction) = self.play_split_direction {
            registrations.push(split::registration(Phase::Play, direction));
        }
        let loader =
            Loader::new_test_profile_stock_configuration("1.21.1", 767, "21.1.248", registrations)
                .map_err(|_| Failure("invalid_compatibility_registrations"))?;
        Ok(Box::new(TestPlayBridge {
            inner: CompatBridge {
                loader: Some(loader),
            },
            plug: None,
            activated: None,
            committed_token: None,
        }))
    }
}
/// Delegates everything to [`CompatBridge`] except the finish. With a plug
/// (GOAL.md steps 4-5), a successful finish also activates the mod's plug
/// against the epoch's negotiated play set; it is installed on the route only
/// once the engine commits to play (never after the engine's latch).
#[cfg(test)]
struct TestPlayBridge {
    inner: CompatBridge,
    plug: Option<(Plug, Arc<TestPlugRoute>)>,
    activated: Option<(ActivePlug, Arc<TestPlugRoute>)>,
    committed_token: Option<u64>,
}
#[cfg(test)]
impl Bridge for TestPlayBridge {
    fn split_grant(&self) -> SplitGrant {
        self.inner.split_grant()
    }
    fn play_split_grant(&self) -> SplitGrant {
        self.inner.play_split_grant()
    }
    fn receive(&mut self, channel: &str, body: &[u8]) -> Result<Vec<Reply>> {
        self.inner.receive(channel, body)
    }
    fn finish(&mut self) -> Result<()> {
        let loader = self
            .inner
            .loader
            .as_mut()
            .ok_or(Failure("closed_compatibility_epoch"))?;
        loader
            .finish_test_profile_configuration()
            .map_err(|_| Failure("compatibility_tasks_or_content_incomplete"))?;
        if let Some((plug, route)) = self.plug.take() {
            let active = plug
                .activate(loader)
                .map_err(|_| Failure("plug_activation_refused"))?;
            self.activated = Some((active, route));
        }
        Ok(())
    }
    fn play_committed(&mut self) {
        if let Some((active, route)) = self.activated.take() {
            self.committed_token = Some(route.install(active));
        }
    }
    fn play_route_token(&self) -> Option<u64> {
        self.committed_token
    }
    fn reset(&mut self) {
        // A committed epoch's plug lives on the route until play disconnects
        // (`ExplicitConnection::drop`) or the next epoch's `create`; an
        // uncommitted activation is dropped here.
        self.plug = None;
        self.activated = None;
        self.committed_token = None;
        self.inner.reset();
    }
}

/// GOAL.md steps 4-5, unit-test builds ONLY: the test-play factory plus a
/// later Horizon mod's plug. Each epoch builds a fresh [`Plug`] from `plug`,
/// offers its registrations through the stock test-profile loader and, once
/// that loader's own test-profile finish succeeded, activates it on `route`.
/// One connection at a time per factory; scripted peers only.
#[cfg(test)]
pub struct TestPlugFactory {
    pub pack_sha256: [u8; 32],
    pub plug: Box<dyn Fn() -> Plug + Send + Sync>,
    pub route: Arc<TestPlugRoute>,
}
#[cfg(test)]
impl Factory for TestPlugFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        // A new configuration epoch revokes the previous epoch's play grants.
        self.route.clear();
        let plug = (self.plug)();
        let loader = Loader::new_test_profile_stock_configuration(
            "1.21.1",
            767,
            "21.1.248",
            plug.registrations(),
        )
        .map_err(|_| Failure("invalid_compatibility_registrations"))?;
        Ok(Box::new(TestPlayBridge {
            inner: CompatBridge {
                loader: Some(loader),
            },
            plug: Some((plug, self.route.clone())),
            activated: None,
            committed_token: None,
        }))
    }
}

#[derive(Default)]
struct PlugRouteState {
    active: Option<ActivePlug>,
    generation: u64,
}

/// Production [`PlugRoute`] over one activated [`ActivePlug`] (`GOAL.md`
/// Step 29). Owns nothing until a verified finished epoch installs a plug; any
/// delivery error is terminal for that epoch.
#[derive(Default)]
pub struct ProductionPlugRoute(std::sync::Mutex<PlugRouteState>);
impl ProductionPlugRoute {
    fn install(&self, active: ActivePlug) -> u64 {
        let mut state = self.0.lock().unwrap();
        state.generation = state.generation.wrapping_add(1);
        if state.generation == 0 {
            state.generation = 1;
        }
        state.active = Some(active);
        state.generation
    }
    fn clear(&self) {
        self.0.lock().unwrap().active = None;
    }
    fn clear_if_token(&self, token: u64) {
        let mut state = self.0.lock().unwrap();
        if state.generation == token {
            state.active = None;
        }
    }
    /// Whether a verified finished epoch's plug is installed.
    pub fn active(&self) -> bool {
        self.0.lock().unwrap().active.is_some()
    }
    /// Monotonic count of verified finished epochs that have installed a plug
    /// on this route (never reset by `clear`).
    pub fn activations(&self) -> u64 {
        self.0.lock().unwrap().generation
    }
    /// Validate and encode a mod-initiated serverbound payload on an active
    /// negotiated plug channel.
    pub fn send(
        &self,
        channel: &horizon_neoforge_compat::plug::ChannelHandle,
        body: Vec<u8>,
    ) -> Result<Reply> {
        let state = self.0.lock().unwrap();
        let active = state.active.as_ref().ok_or(Failure("plug_not_active"))?;
        let out = active
            .send(channel, body)
            .map_err(|_| Failure("plug_send_refused"))?;
        Ok(Reply {
            channel: out.channel.to_string(),
            body: out.body,
        })
    }
}
impl PlugRoute for ProductionPlugRoute {
    fn owns(&self, channel: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .active
            .as_ref()
            .is_some_and(|active| active.owns(channel))
    }
    fn deliver(&self, channel: &str, body: &[u8]) -> Result<Vec<Reply>> {
        let mut state = self.0.lock().unwrap();
        let active = state.active.as_mut().ok_or(Failure("plug_not_active"))?;
        match active.receive(channel, body) {
            Ok(Routed::Delivered(out)) => Ok(out
                .into_iter()
                .map(|reply| Reply {
                    channel: reply.channel.to_string(),
                    body: reply.body,
                })
                .collect()),
            Ok(Routed::NotPlug) => Err(Failure("plug_route_mismatch")),
            Err(_) => Err(Failure("plug_payload_refused")),
        }
    }
    fn clear(&self) {
        ProductionPlugRoute::clear(self);
    }
    fn clear_if_token(&self, token: u64) {
        ProductionPlugRoute::clear_if_token(self, token);
    }
}

/// Test-module alias for [`ProductionPlugRoute`].
#[cfg(test)]
pub type TestPlugRoute = ProductionPlugRoute;

/// GOAL.md step 5, unit-test builds ONLY: the Horizon-side half of the
/// throwaway proof pair, a made-up later Horizon mod whose whole networking
/// surface is the public plug API. Not shipped; the server half is the
/// scripted peer in the engine's `test_only_play` tests.
#[cfg(test)]
pub(crate) mod example_mod {
    use horizon_neoforge_compat::{
        codec::Id,
        negotiation::Direction,
        plug::{Channel, ChannelHandle, ChannelHandler, Outbox, Plug},
    };
    use std::sync::{Arc, Mutex};

    pub(crate) const ECHO: &str = "example_mod:echo";

    /// Made-up body: one counter byte (< 0x80), then UTF-8 text.
    pub(crate) fn encode(counter: u8, text: &str) -> Vec<u8> {
        assert!(counter < 0x80);
        let mut body = vec![counter];
        body.extend_from_slice(text.as_bytes());
        body
    }

    /// Every body the mod's handler received.
    pub(crate) type Seen = Arc<Mutex<Vec<Vec<u8>>>>;

    struct Echo(Seen);
    impl ChannelHandler for Echo {
        fn receive(
            &mut self,
            channel: &ChannelHandle,
            body: &[u8],
            outbox: &mut Outbox<'_>,
        ) -> horizon_neoforge_compat::Result<()> {
            self.0.lock().unwrap().push(body.to_vec());
            let (&counter, text) = body
                .split_first()
                .ok_or(horizon_neoforge_compat::Error::Truncated)?;
            let text = std::str::from_utf8(text)
                .map_err(|_| horizon_neoforge_compat::Error::Utf8)?;
            outbox.send(channel, encode(counter + 1, &format!("pong:{text}")))
        }
    }

    /// One connection's registrations: `example_mod:echo`, bidirectional,
    /// version "1", optional, bodies up to 256 bytes.
    pub(crate) fn plug(seen: &Seen) -> Plug {
        let mut plug = Plug::new();
        plug.register(
            Channel {
                id: Id::parse(ECHO).expect("mod channel id"),
                version: "1".into(),
                direction: Direction::Bidirectional,
                optional: true,
                max_body: 256,
            },
            Some(Box::new(Echo(seen.clone()))),
        )
        .expect("mod registration");
        plug
    }

    struct DeferredEcho(Seen);
    impl ChannelHandler for DeferredEcho {
        fn receive(
            &mut self,
            _channel: &ChannelHandle,
            body: &[u8],
            _outbox: &mut Outbox<'_>,
        ) -> horizon_neoforge_compat::Result<()> {
            self.0.lock().unwrap().push(body.to_vec());
            Ok(())
        }
    }

    /// Deferred variant for Step 27 live content proof: records incoming
    /// bodies without immediately queuing an outbox reply, returning the
    /// handle so the caller can verify world content and then send via
    /// [`super::TestPlugRoute::send`].
    pub(crate) fn deferred_plug(seen: &Seen) -> (Plug, ChannelHandle) {
        let mut plug = Plug::new();
        let handle = plug
            .register(
                Channel {
                    id: Id::parse(ECHO).expect("mod channel id"),
                    version: "1".into(),
                    direction: Direction::Bidirectional,
                    optional: true,
                    max_body: 256,
                },
                Some(Box::new(DeferredEcho(seen.clone()))),
            )
            .expect("mod registration");
        (plug, handle)
    }
}

/// GOAL.md step 3, unit-test builds ONLY: the stock NeoForge 21.1.248 server's
/// configuration bodies, transcribed from the core's pinned provenance
/// (provenance/stock-configuration-21.1.248.json) as the core's own scripted
/// stock server does. Shared by the endpoint contract tests and the engine's
/// scripted TCP peer. NOT a server capture or a live server.
#[cfg(test)]
pub(crate) mod stock_script {
    use horizon_neoforge_compat::{
        codec::{self, CommonRegister, CommonVersion, Id, Phase},
        extensible_enums::{self, ExtensibleEnumData, test_profile::stock_inventory},
        feature_flags::{self, FeatureFlagData},
        modded::{ConnectionProtocol, Flow, ModdedQuery, ModdedSetup, NetworkChannel},
    };
    use std::collections::{BTreeMap, BTreeSet};

    pub(crate) const QUERY: &str = horizon_neoforge_compat::modded::QUERY_CHANNEL;
    pub(crate) const SETUP: &str = horizon_neoforge_compat::modded::SETUP_CHANNEL;
    pub(crate) const ENUM_DATA: &str = extensible_enums::DATA_CHANNEL;
    pub(crate) const ENUM_ACK: &str = extensible_enums::ACK_CHANNEL;
    pub(crate) const FLAG_DATA: &str = feature_flags::DATA_CHANNEL;
    pub(crate) const FLAG_ACK: &str = feature_flags::ACK_CHANNEL;

    /// NetworkInitialization + GenericPacketSplitter: every stock channel, all
    /// optional, version "1". `None` flow = bidirectional.
    const STOCK_CHANNELS: &[(ConnectionProtocol, &str, Option<Flow>)] = &[
        (
            ConnectionProtocol::Configuration,
            "neoforge:config_file",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:extensible_enum_ack",
            Some(Flow::Serverbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:extensible_enum_data",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:feature_flags",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:feature_flags_ack",
            Some(Flow::Serverbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:frozen_registry",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:frozen_registry_sync_completed",
            None,
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:frozen_registry_sync_start",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:known_registry_data_maps",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Configuration,
            "neoforge:known_registry_data_maps_reply",
            Some(Flow::Serverbound),
        ),
        (ConnectionProtocol::Configuration, "neoforge:split", None),
        (
            ConnectionProtocol::Play,
            "neoforge:advanced_add_entity",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Play,
            "neoforge:advanced_container_set_data",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Play,
            "neoforge:advanced_open_screen",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Play,
            "neoforge:auxiliary_light_data",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Play,
            "neoforge:custom_time_packet",
            Some(Flow::Clientbound),
        ),
        (
            ConnectionProtocol::Play,
            "neoforge:registry_data_map_sync",
            Some(Flow::Clientbound),
        ),
        (ConnectionProtocol::Play, "neoforge:split", None),
        (
            ConnectionProtocol::Play,
            "neoforge:sync_attachments",
            Some(Flow::Clientbound),
        ),
    ];
    const BUILTINS: &[&str] = &[
        "c:register",
        "c:version",
        "minecraft:register",
        "minecraft:unregister",
        "neoforge:modded_network_setup_failed",
        "neoforge:network",
        "neoforge:register",
    ];

    fn id(name: &str) -> Id {
        Id::parse(name).expect("stock channel id")
    }
    fn dinner(names: &[&str]) -> Vec<u8> {
        codec::encode_dinnerbone(&names.iter().map(|name| id(name)).collect())
            .expect("stock channel list")
    }

    /// startConfiguration(): unregister, register, then the empty query. The
    /// vanilla ping(0) that follows is the host's, not a payload.
    pub(crate) fn opening() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (
                "minecraft:unregister",
                dinner(&[
                    "minecraft:register",
                    "minecraft:unregister",
                    "neoforge:split",
                ]),
            ),
            ("minecraft:register", dinner(BUILTINS)),
            (QUERY, vec![0]),
        ]
    }

    /// NetworkComponentNegotiator.negotiate against the stock table: optional
    /// client entries the server lacks are dropped; everything else must match
    /// flow and version exactly. Returns the setup body and the server's
    /// `minecraft:register` listing (builtins + negotiated configuration ids).
    ///
    /// `extra`: further server-side registrations (optional, version "1",
    /// like the stock table) for a stock server that also runs mods; GOAL.md
    /// step 5 passes the server copy of the throwaway `example_mod`. Empty
    /// for a stock server.
    pub(crate) fn setup_with(
        query: &[u8],
        extra: &[(ConnectionProtocol, &str, Option<Flow>)],
    ) -> Result<(Vec<u8>, Vec<u8>), String> {
        let query = ModdedQuery::decode(query).map_err(|e| e.to_string())?;
        let mut setup = ModdedSetup::default();
        let mut listening: BTreeSet<Id> = BUILTINS.iter().map(|name| id(name)).collect();
        for protocol in [ConnectionProtocol::Configuration, ConnectionProtocol::Play] {
            let server: BTreeMap<Id, Option<Flow>> = STOCK_CHANNELS
                .iter()
                .chain(extra)
                .filter(|(p, _, _)| *p == protocol)
                .map(|(_, name, flow)| (id(name), *flow))
                .collect();
            let mut chosen = BTreeMap::new();
            for (cid, component) in query.phases.get(&protocol).into_iter().flatten() {
                match server.get(cid) {
                    None if component.optional => {}
                    None => return Err(format!("client-only required {cid}")),
                    Some(flow) if *flow != component.flow || component.version != "1" => {
                        return Err(format!("flow/version mismatch {cid}"));
                    }
                    Some(_) => {
                        if protocol == ConnectionProtocol::Configuration {
                            listening.insert(cid.clone());
                        }
                        chosen.insert(
                            cid.clone(),
                            NetworkChannel {
                                id: cid.clone(),
                                chosen_version: "1".into(),
                            },
                        );
                    }
                }
            }
            if !chosen.is_empty() {
                setup.phases.insert(protocol, chosen);
            }
        }
        let setup = setup.encode().map_err(|e| e.to_string())?;
        let listening = codec::encode_dinnerbone(&listening).map_err(|e| e.to_string())?;
        Ok((setup, listening))
    }

    /// CommonVersionTask, CommonRegisterTask (getCommonPlayChannels(SERVERBOUND):
    /// `neoforge:split`), CheckExtensibleEnums (the stock inventory, unextended)
    /// and CheckFeatureFlags (stock: no modded flags), each with the channel
    /// the client must answer on. Brand and the vanilla tasks are the host's.
    pub(crate) fn tasks() -> Vec<(&'static str, Vec<u8>, &'static str)> {
        vec![
            (
                "c:version",
                CommonVersion { versions: vec![1] }.encode().unwrap(),
                "c:version",
            ),
            (
                "c:register",
                CommonRegister {
                    version: 1,
                    phase: Phase::Play,
                    channels: BTreeSet::from([id("neoforge:split")]),
                }
                .encode()
                .unwrap(),
                "c:register",
            ),
            (
                ENUM_DATA,
                ExtensibleEnumData {
                    entries: stock_inventory(),
                }
                .encode()
                .unwrap(),
                ENUM_ACK,
            ),
            (
                FLAG_DATA,
                FeatureFlagData {
                    modded_flags: BTreeSet::new(),
                }
                .encode()
                .unwrap(),
                FLAG_ACK,
            ),
        ]
    }
}

/// The host's installed split handler, backed by the compatibility crate's
/// bounded split codec in both directions. Installing it on a profile
/// authorises nothing by itself: the engine uses it only while the epoch's
/// negotiated grant covers the direction. Not installed by default.
pub struct CompatSplitHandler;
impl SplitHandler for CompatSplitHandler {
    fn reassembler(&self) -> Option<Box<dyn Reassembly>> {
        Some(Box::new(CompatReassembly(Reassembler::new())))
    }
    fn splitter(&self) -> Option<Box<dyn Splitting>> {
        Some(Box::new(CompatSplitter))
    }
    fn play_reassembler(&self) -> Option<Box<dyn Reassembly>> {
        Some(Box::new(CompatReassembly(Reassembler::new())))
    }
    fn play_splitter(&self) -> Option<Box<dyn Splitting>> {
        Some(Box::new(CompatPlaySplitter))
    }
}
struct CompatReassembly(Reassembler);
impl Reassembly for CompatReassembly {
    fn receive(
        &mut self,
        body: &[u8],
        now_ms: u64,
    ) -> std::result::Result<Option<Vec<u8>>, String> {
        self.0.receive(body, now_ms).map_err(|e| e.to_string())
    }
    fn check_deadline(&mut self, now_ms: u64) -> std::result::Result<(), String> {
        self.0.check_deadline(now_ms).map_err(|e| e.to_string())
    }
    fn close(&mut self) {
        self.0.close();
    }
    fn pending(&self) -> bool {
        self.0.pending()
    }
}
struct CompatSplitter;
impl Splitting for CompatSplitter {
    /// Serverbound configuration originals only, split at the serverbound
    /// payload-body limit. An original that fits is never split here.
    fn encode(&self, original: &[u8]) -> std::result::Result<Vec<Vec<u8>>, String> {
        let splitter =
            OutboundSplitter::new(Flow::Serverbound, ConnectionProtocol::Configuration, MAX_BODY)
                .map_err(|e| e.to_string())?;
        match splitter.encode(original).map_err(|e| e.to_string())? {
            OutboundPacket::Split(parts) => Ok(parts),
            OutboundPacket::Unsplit(_) => Err("original_fits_unsplit".into()),
        }
    }
}
struct CompatPlaySplitter;
impl Splitting for CompatPlaySplitter {
    fn encode(&self, original: &[u8]) -> std::result::Result<Vec<Vec<u8>>, String> {
        let splitter =
            OutboundSplitter::new(Flow::Serverbound, ConnectionProtocol::Play, MAX_BODY)
                .map_err(|e| e.to_string())?;
        match splitter.encode(original).map_err(|e| e.to_string())? {
            OutboundPacket::Split(parts) => Ok(parts),
            OutboundPacket::Unsplit(_) => Err("original_fits_unsplit".into()),
        }
    }
}

/// Convert a validated [`LaunchProfile`] into a production engine [`Profile`].
///
/// Always uses [`CompatFactory`] so both production finish refusals remain
/// intact. Fails closed if `launch` is invalid, if `split_opt_in` disagrees
/// with `split_handler.is_some()`, or if any limit exceeds engine ceilings.
pub fn build_engine_profile(
    launch: &LaunchProfile,
    registrations: fn() -> Vec<Registration>,
    split_handler: Option<Arc<dyn SplitHandler>>,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    let epoch_ms = launch.deadlines().epoch_lifetime_ms;
    if epoch_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let mut profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(CompatFactory {
            pack_sha256: launch.pack_sha256(),
            registrations,
        }),
    )?;
    profile = profile.with_configuration_limits(
        16_384,
        64 * 1_048_576,
        std::time::Duration::from_millis(epoch_ms),
    )?;
    profile = profile.with_task_timeout(std::time::Duration::from_millis(
        launch.deadlines().task_timeout_ms,
    ))?;
    profile = profile.with_reconnect_max_attempts(launch.reconnect_policy().max_attempts)?;
    if let LaunchTransferPolicy::RetainExactProfile {
        allowed_targets,
        max_hops,
    } = launch.transfer_policy()
    {
        let mut targets = Vec::with_capacity(allowed_targets.len());
        for target in allowed_targets {
            targets.push(TransferTarget::new(
                target.host(),
                i32::from(target.port()),
            )?);
        }
        profile = profile.with_transfer_targets(targets, *max_hops)?;
    }
    if let Some(handler) = split_handler {
        profile = profile.with_split_handler(handler);
    }
    Ok(profile)
}

#[cfg(test)]
fn direction_for_handler(inbound: bool, outbound: bool) -> Option<Direction> {
    match (inbound, outbound) {
        (false, false) => None,
        (true, false) => Some(Direction::Clientbound),
        (false, true) => Some(Direction::Serverbound),
        (true, true) => Some(Direction::Bidirectional),
    }
}

/// Unit-test builds ONLY: convert a validated [`LaunchProfile`] into a
/// test-only-play engine [`Profile`] backed by [`TestPlayFactory`].
#[cfg(test)]
pub fn build_test_play_engine_profile(
    launch: &LaunchProfile,
    split_handler: Option<Arc<dyn SplitHandler>>,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    let epoch_ms = launch.deadlines().epoch_lifetime_ms;
    if epoch_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let (split_direction, play_split_direction) = match split_handler.as_ref() {
        Some(handler) => (
            direction_for_handler(handler.reassembler().is_some(), handler.splitter().is_some()),
            direction_for_handler(
                handler.play_reassembler().is_some(),
                handler.play_splitter().is_some(),
            ),
        ),
        None => (None, None),
    };
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let mut profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(TestPlayFactory {
            pack_sha256: launch.pack_sha256(),
            split_direction,
            play_split_direction,
        }),
    )?;
    profile = profile.with_configuration_limits(
        16_384,
        64 * 1_048_576,
        std::time::Duration::from_millis(epoch_ms),
    )?;
    profile = profile.with_task_timeout(std::time::Duration::from_millis(
        launch.deadlines().task_timeout_ms,
    ))?;
    profile = profile.with_reconnect_max_attempts(launch.reconnect_policy().max_attempts)?;
    if let LaunchTransferPolicy::RetainExactProfile {
        allowed_targets,
        max_hops,
    } = launch.transfer_policy()
    {
        let mut targets = Vec::with_capacity(allowed_targets.len());
        for target in allowed_targets {
            targets.push(TransferTarget::new(
                target.host(),
                i32::from(target.port()),
            )?);
        }
        profile = profile.with_transfer_targets(targets, *max_hops)?;
    }
    if let Some(handler) = split_handler {
        profile = profile.with_split_handler(handler);
    }
    Ok(profile.with_test_only_play())
}

/// Read-only snapshot of a `ConfigurationTaskRunner`-backed baseline epoch.
/// Recorded on `finish()` (before production refusal or test-only play commit)
/// and on terminal errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineObservation {
    pub epoch: u64,
    pub negotiated_tasks: Vec<String>,
    pub completed_tasks: Vec<String>,
    pub skipped_optional_tasks: Vec<String>,
    pub config_applied_files: Vec<String>,
    pub negotiated_data_maps: Vec<String>,
    pub task_graph_ok: bool,
    pub error: Option<String>,
}

/// Shared observer slot filled by [`BaselineStockFactory`] and
/// [`BaselineLiveTestFactory`].
pub type BaselineObserver = Arc<Mutex<Option<BaselineObservation>>>;

/// Honest host for `neoforge:config_file` (`neoforge-server.toml`).
/// Refuses unknown files, unknown keys, syntax errors, and unenforceable
/// settings (such as `fullBoundingBoxLadders = true` when unsupported).
pub struct BaselineStockConfigHost {
    known: BTreeSet<String>,
    capabilities: NeoForgeServerConfigCapabilities,
    committed: Option<(u64, BTreeMap<String, NeoForgeServerConfig>)>,
}
impl BaselineStockConfigHost {
    pub fn new(capabilities: NeoForgeServerConfigCapabilities) -> Self {
        let mut known = BTreeSet::new();
        known.insert(NEOFORGE_SERVER_CONFIG.to_owned());
        Self {
            known,
            capabilities,
            committed: None,
        }
    }
}
impl ConfigFileHost for BaselineStockConfigHost {
    type Prepared = NeoForgeServerConfig;
    fn known_files(&self) -> horizon_neoforge_compat::Result<&BTreeSet<String>> {
        Ok(&self.known)
    }
    fn validate_config(
        &self,
        _epoch: u64,
        file_name: &str,
        contents: &[u8],
    ) -> horizon_neoforge_compat::Result<Self::Prepared> {
        if file_name != NEOFORGE_SERVER_CONFIG {
            return Err(horizon_neoforge_compat::Error::UnsupportedTask(format!(
                "{}: unknown config file {file_name}",
                config_files::CHANNEL
            )));
        }
        let parsed = NeoForgeServerConfig::parse_toml(contents)?;
        parsed.enforce(self.capabilities)?;
        Ok(parsed)
    }
    fn commit_atomically(
        &mut self,
        epoch: u64,
        prepared: BTreeMap<String, Self::Prepared>,
    ) -> horizon_neoforge_compat::Result<()> {
        self.committed = Some((epoch, prepared));
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        if self
            .committed
            .as_ref()
            .is_some_and(|(active, _)| *active == epoch)
        {
            self.committed = None;
        }
    }
}

/// Honest host for `neoforge:known_registry_data_maps` / `_reply`.
/// Declares only the built-in data maps attested by `capabilities` (default empty).
pub struct BaselineStockDataMapHost {
    capabilities: BuiltinDataMapCapabilities,
    inventory: BTreeMap<DataMapKey, bool>,
    negotiated: Option<(u64, BTreeSet<DataMapKey>)>,
}
impl BaselineStockDataMapHost {
    pub fn new(
        capabilities: BuiltinDataMapCapabilities,
    ) -> horizon_neoforge_compat::Result<Self> {
        let inventory = capabilities.inventory()?;
        Ok(Self {
            capabilities,
            inventory,
            negotiated: None,
        })
    }
}
impl DataMapHost for BaselineStockDataMapHost {
    type Prepared = BuiltinDataMapValue;
    fn known_data_maps(&self) -> horizon_neoforge_compat::Result<&BTreeMap<DataMapKey, bool>> {
        Ok(&self.inventory)
    }
    fn record_negotiated(
        &mut self,
        epoch: u64,
        negotiated: &BTreeSet<DataMapKey>,
    ) -> horizon_neoforge_compat::Result<()> {
        self.negotiated = Some((epoch, negotiated.clone()));
        Ok(())
    }
    fn validate_entry(
        &self,
        _epoch: u64,
        registry: &Id,
        data_map_id: &Id,
        _entry_key: &Id,
        raw_json: &str,
    ) -> horizon_neoforge_compat::Result<Self::Prepared> {
        self.capabilities
            .decode_enforced(registry, data_map_id, raw_json)
    }
    fn commit_registry_atomically(
        &mut self,
        _epoch: u64,
        _registry: Id,
        _prepared: BTreeMap<Id, BTreeMap<Id, Self::Prepared>>,
    ) -> horizon_neoforge_compat::Result<()> {
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        if self
            .negotiated
            .as_ref()
            .is_some_and(|(active, _)| *active == epoch)
        {
            self.negotiated = None;
        }
    }
}

/// Honest host for `neoforge:extensible_enum_data` / `_ack`.
/// Uses only the caller-supplied inventory (no invented empty fallback).
pub struct BaselineStockEnumHost {
    inventory: BTreeMap<String, EnumEntry>,
    checked_epoch: Option<u64>,
}
impl BaselineStockEnumHost {
    pub fn new(inventory: BTreeMap<String, EnumEntry>) -> Self {
        Self {
            inventory,
            checked_epoch: None,
        }
    }
}
impl ExtensibleEnumHost for BaselineStockEnumHost {
    fn local_inventory(
        &self,
        _epoch: u64,
    ) -> horizon_neoforge_compat::Result<&BTreeMap<String, EnumEntry>> {
        Ok(&self.inventory)
    }
    fn commit_checked_epoch(
        &mut self,
        epoch: u64,
        _remote: &ExtensibleEnumData,
    ) -> horizon_neoforge_compat::Result<()> {
        self.checked_epoch = Some(epoch);
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        if self.checked_epoch == Some(epoch) {
            self.checked_epoch = None;
        }
    }
}

fn clone_registration(r: &Registration) -> Registration {
    Registration {
        phase: r.phase,
        id: r.id.clone(),
        version: r.version.clone(),
        direction: r.direction,
        optional: r.optional,
        max_body: r.max_body,
        receive: r.receive,
        validate_send: r.validate_send,
    }
}

fn build_split_registrations(
    cfg_dir: Option<Direction>,
    play_dir: Option<Direction>,
) -> Vec<Registration> {
    let mut regs = Vec::new();
    if let Some(direction) = cfg_dir {
        regs.push(split::registration(Phase::Configuration, direction));
    }
    if let Some(direction) = play_dir {
        regs.push(split::registration(Phase::Play, direction));
    }
    regs
}

fn split_directions_for(handler: Option<&dyn SplitHandler>) -> (Option<Direction>, Option<Direction>) {
    let Some(handler) = handler else {
        return (None, None);
    };
    let dir = |inbound: bool, outbound: bool| match (inbound, outbound) {
        (false, false) => None,
        (true, false) => Some(Direction::Clientbound),
        (false, true) => Some(Direction::Serverbound),
        (true, true) => Some(Direction::Bidirectional),
    };
    (
        dir(handler.reassembler().is_some(), handler.splitter().is_some()),
        dir(
            handler.play_reassembler().is_some(),
            handler.play_splitter().is_some(),
        ),
    )
}

fn build_baseline_runner(
    epoch: u64,
    enum_inventory: BTreeMap<String, EnumEntry>,
    config_capabilities: NeoForgeServerConfigCapabilities,
    data_map_capabilities: BuiltinDataMapCapabilities,
    flag_profile_id: &str,
    deadlines: TaskOrderDeadlines,
    required_tasks: BTreeSet<ConfigurationTaskId>,
    extra_split: (Option<Direction>, Option<Direction>),
    extra_registrations: Vec<Registration>,
) -> Result<ConfigurationTaskRunner> {
    let config_task = ConfigFileTask::new(
        epoch,
        ConfigLocality::Remote,
        BaselineStockConfigHost::new(config_capabilities),
        ConfigFileLimits::default(),
    )
    .map_err(|_| Failure("invalid_config_file_host"))?;
    let data_map_host = BaselineStockDataMapHost::new(data_map_capabilities)
        .map_err(|_| Failure("invalid_data_map_host"))?;
    let data_map_task = DataMapTask::new(epoch, data_map_host, DataMapSyncLimits::default())
        .map_err(|_| Failure("invalid_data_map_host"))?;
    let enum_task = HostExtensibleEnumTask::new(
        epoch,
        EnumLocality::Remote,
        BaselineStockEnumHost::new(enum_inventory),
    )
    .map_err(|_| Failure("invalid_enum_host"))?;
    let lifetime =
        ImplementationLifetime::new("1.21.1", 767, "21.1.248", flag_profile_id, epoch)
            .map_err(|_| Failure("invalid_flag_lifetime"))?;
    let flag_task = match HostFlagTask::try_open(
        epoch,
        HostFlagProfile::restricted_empty(lifetime.clone()),
        lifetime,
    )
    .map_err(|_| Failure("invalid_flag_host"))?
    {
        HostFlagOffer::Active(task) => task,
        HostFlagOffer::Disabled { .. } => return Err(Failure("invalid_flag_host")),
    };
    let mut all_extra = build_split_registrations(extra_split.0, extra_split.1);
    all_extra.extend(extra_registrations);
    let bundle = ConfigurationTaskBundle::new()
        .with_config_files(config_task)
        .with_data_maps(data_map_task)
        .with_extensible_enums(enum_task)
        .with_feature_flags(flag_task)
        .with_extra_registrations(all_extra);
    let policy = TaskGraphPolicy {
        deadlines,
        required_tasks,
    };
    ConfigurationTaskRunner::new(epoch, "1.21.1", 767, "21.1.248", bundle, policy, 0)
        .map_err(|_| Failure("invalid_baseline_task_runner"))
}

fn record_observation(
    observer: &BaselineObserver,
    epoch: u64,
    runner: &mut ConfigurationTaskRunner,
    now_ms: u64,
) -> std::result::Result<(), Failure> {
    match runner.evaluate_task_graph(now_ms) {
        Ok(summary) => {
            *observer.lock().unwrap() = Some(BaselineObservation {
                epoch: summary.epoch(),
                negotiated_tasks: summary
                    .negotiated_tasks()
                    .iter()
                    .map(|t| t.task_name().to_owned())
                    .collect(),
                completed_tasks: summary
                    .completed_tasks()
                    .iter()
                    .map(|t| t.task_name().to_owned())
                    .collect(),
                skipped_optional_tasks: summary
                    .skipped_optional_tasks()
                    .iter()
                    .map(|t| t.task_name().to_owned())
                    .collect(),
                config_applied_files: summary.config_applied_files().iter().cloned().collect(),
                negotiated_data_maps: summary
                    .negotiated_data_maps()
                    .iter()
                    .map(|k| format!("{}/{}", k.registry, k.id))
                    .collect(),
                task_graph_ok: true,
                error: None,
            });
            Ok(())
        }
        Err(err) => {
            *observer.lock().unwrap() = Some(BaselineObservation {
                epoch,
                negotiated_tasks: runner
                    .negotiated_tasks()
                    .iter()
                    .map(|t| t.task_name().to_owned())
                    .collect(),
                completed_tasks: runner
                    .completed_tasks()
                    .iter()
                    .map(|t| t.task_name().to_owned())
                    .collect(),
                skipped_optional_tasks: Vec::new(),
                config_applied_files: Vec::new(),
                negotiated_data_maps: Vec::new(),
                task_graph_ok: false,
                error: Some(err.to_string()),
            });
            Err(Failure("compatibility_tasks_or_content_incomplete"))
        }
    }
}

/// Production baseline configuration factory backed by [`ConfigurationTaskRunner`]
/// and genuine host task modules (`ConfigFileTask`, `DataMapTask`,
/// `HostExtensibleEnumTask`, `HostFlagTask`).
///
/// Both production finish refusals remain strictly intact: `finish()` evaluates
/// and records the task graph, then ALWAYS calls `runner.finish_configuration`
/// (which refuses via `Loader::finish_configuration`), and `Endpoint::finish`
/// retains `modded_play_boundary_not_implemented`.
pub struct BaselineStockFactory {
    pub pack_sha256: [u8; 32],
    pub enum_inventory: BTreeMap<String, EnumEntry>,
    pub config_capabilities: NeoForgeServerConfigCapabilities,
    pub data_map_capabilities: BuiltinDataMapCapabilities,
    pub flag_profile_id: String,
    pub deadlines: TaskOrderDeadlines,
    pub required_tasks: BTreeSet<ConfigurationTaskId>,
    pub extra_split: (Option<Direction>, Option<Direction>),
    pub extra_registrations: Vec<Registration>,
    pub plug: Option<(Box<dyn Fn() -> Plug + Send + Sync>, Arc<ProductionPlugRoute>)>,
    pub observer: BaselineObserver,
    next_epoch: AtomicU64,
}
impl BaselineStockFactory {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pack_sha256: [u8; 32],
        enum_inventory: BTreeMap<String, EnumEntry>,
        config_capabilities: NeoForgeServerConfigCapabilities,
        data_map_capabilities: BuiltinDataMapCapabilities,
        flag_profile_id: impl Into<String>,
        deadlines: TaskOrderDeadlines,
        required_tasks: BTreeSet<ConfigurationTaskId>,
        extra_split: (Option<Direction>, Option<Direction>),
        observer: BaselineObserver,
    ) -> Self {
        Self {
            pack_sha256,
            enum_inventory,
            config_capabilities,
            data_map_capabilities,
            flag_profile_id: flag_profile_id.into(),
            deadlines,
            required_tasks,
            extra_split,
            extra_registrations: Vec::new(),
            plug: None,
            observer,
            next_epoch: AtomicU64::new(1),
        }
    }
    pub fn with_extra_registrations(mut self, extra_registrations: Vec<Registration>) -> Self {
        self.extra_registrations = extra_registrations;
        self
    }
    pub fn with_plug(
        mut self,
        plug: Box<dyn Fn() -> Plug + Send + Sync>,
        route: Arc<ProductionPlugRoute>,
    ) -> Self {
        self.plug = Some((plug, route));
        self
    }
}
impl Factory for BaselineStockFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        let mut extra_registrations: Vec<Registration> = self
            .extra_registrations
            .iter()
            .map(clone_registration)
            .collect();
        let attached_plug = if let Some((build_plug, route)) = self.plug.as_ref() {
            // A new configuration epoch revokes the previous epoch's play grants.
            route.clear();
            let plug = build_plug();
            extra_registrations.extend(plug.registrations());
            Some((plug, route.clone()))
        } else {
            None
        };
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        BaselineStockBridge::spawn(
            epoch,
            self.enum_inventory.clone(),
            self.config_capabilities,
            self.data_map_capabilities.clone(),
            self.flag_profile_id.clone(),
            self.deadlines,
            self.required_tasks.clone(),
            self.extra_split,
            extra_registrations,
            self.observer.clone(),
            false,
            attached_plug,
        )
        .map(|b| Box::new(b) as Box<dyn Bridge>)
    }
}

enum FinishReply {
    Refused(Failure),
    VerifiedPlayOk(Option<ActivePlug>),
}

enum RunnerCmd {
    SplitGrants {
        reply: std::sync::mpsc::Sender<(SplitGrant, SplitGrant)>,
    },
    Receive {
        channel: String,
        body: Vec<u8>,
        reply: std::sync::mpsc::Sender<Result<Vec<Reply>>>,
    },
    Finish {
        reply: std::sync::mpsc::Sender<FinishReply>,
    },
    Close,
}

struct BaselineStockBridge {
    tx: Option<std::sync::mpsc::Sender<RunnerCmd>>,
    handle: Option<std::thread::JoinHandle<()>>,
    route: Option<Arc<ProductionPlugRoute>>,
    activated: Option<(ActivePlug, Arc<ProductionPlugRoute>)>,
    committed_token: Option<u64>,
}
impl BaselineStockBridge {
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        epoch: u64,
        enum_inventory: BTreeMap<String, EnumEntry>,
        config_capabilities: NeoForgeServerConfigCapabilities,
        data_map_capabilities: BuiltinDataMapCapabilities,
        flag_profile_id: String,
        deadlines: TaskOrderDeadlines,
        required_tasks: BTreeSet<ConfigurationTaskId>,
        extra_split: (Option<Direction>, Option<Direction>),
        extra_registrations: Vec<Registration>,
        observer: BaselineObserver,
        _allow_test_play_finish: bool,
        plug: Option<(Plug, Arc<ProductionPlugRoute>)>,
    ) -> Result<Self> {
        let (mut pending_plug, route) = match plug {
            Some((p, r)) => (Some(p), Some(r)),
            None => (None, None),
        };
        let (init_tx, init_rx) = std::sync::mpsc::channel::<Result<()>>();
        let (tx, rx) = std::sync::mpsc::channel::<RunnerCmd>();
        let handle = std::thread::Builder::new()
            .name(format!("neoforge-baseline-epoch-{epoch}"))
            .spawn(move || {
                let mut runner = match build_baseline_runner(
                    epoch,
                    enum_inventory,
                    config_capabilities,
                    data_map_capabilities,
                    &flag_profile_id,
                    deadlines,
                    required_tasks,
                    extra_split,
                    extra_registrations,
                ) {
                    Ok(runner) => {
                        let _ = init_tx.send(Ok(()));
                        runner
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err));
                        return;
                    }
                };
                let started = Instant::now();
                let now_ms = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        RunnerCmd::SplitGrants { reply } => {
                            let cfg = to_engine_grant(runner.split_grant(Phase::Configuration));
                            let play = to_engine_grant(runner.split_grant(Phase::Play));
                            let _ = reply.send((cfg, play));
                        }
                        RunnerCmd::Receive {
                            channel,
                            body,
                            reply,
                        } => {
                            let res = runner
                                .receive(&channel, &body, now_ms())
                                .map(|out| {
                                    out.into_iter()
                                        .map(|r| Reply {
                                            channel: r.channel.to_string(),
                                            body: r.body,
                                        })
                                        .collect()
                                })
                                .map_err(|err| {
                                    *observer.lock().unwrap() = Some(BaselineObservation {
                                        epoch,
                                        negotiated_tasks: runner
                                            .negotiated_tasks()
                                            .iter()
                                            .map(|t| t.task_name().to_owned())
                                            .collect(),
                                        completed_tasks: runner
                                            .completed_tasks()
                                            .iter()
                                            .map(|t| t.task_name().to_owned())
                                            .collect(),
                                        skipped_optional_tasks: Vec::new(),
                                        config_applied_files: Vec::new(),
                                        negotiated_data_maps: Vec::new(),
                                        task_graph_ok: false,
                                        error: Some(err.to_string()),
                                    });
                                    Failure("compatibility_payload_rejected")
                                });
                            let _ = reply.send(res);
                        }
                        RunnerCmd::Finish { reply } => {
                            let t = now_ms();
                            if let Some(plug) = pending_plug.take() {
                                match runner.finish_configuration_and_activate_plug(plug, t) {
                                    Ok((summary, active)) => {
                                        *observer.lock().unwrap() = Some(BaselineObservation {
                                            epoch: summary.epoch(),
                                            negotiated_tasks: summary
                                                .negotiated_tasks()
                                                .iter()
                                                .map(|task| task.task_name().to_owned())
                                                .collect(),
                                            completed_tasks: summary
                                                .completed_tasks()
                                                .iter()
                                                .map(|task| task.task_name().to_owned())
                                                .collect(),
                                            skipped_optional_tasks: summary
                                                .skipped_optional_tasks()
                                                .iter()
                                                .map(|task| task.task_name().to_owned())
                                                .collect(),
                                            config_applied_files: summary
                                                .config_applied_files()
                                                .iter()
                                                .cloned()
                                                .collect(),
                                            negotiated_data_maps: summary
                                                .negotiated_data_maps()
                                                .iter()
                                                .map(|k| format!("{}/{}", k.registry, k.id))
                                                .collect(),
                                            task_graph_ok: true,
                                            error: None,
                                        });
                                        let _ = reply.send(FinishReply::VerifiedPlayOk(Some(active)));
                                    }
                                    Err(err) => {
                                        *observer.lock().unwrap() = Some(BaselineObservation {
                                            epoch,
                                            negotiated_tasks: runner
                                                .negotiated_tasks()
                                                .iter()
                                                .map(|task| task.task_name().to_owned())
                                                .collect(),
                                            completed_tasks: runner
                                                .completed_tasks()
                                                .iter()
                                                .map(|task| task.task_name().to_owned())
                                                .collect(),
                                            skipped_optional_tasks: Vec::new(),
                                            config_applied_files: Vec::new(),
                                            negotiated_data_maps: Vec::new(),
                                            task_graph_ok: false,
                                            error: Some(err.to_string()),
                                        });
                                        let _ = reply.send(FinishReply::Refused(Failure(
                                            "compatibility_tasks_or_content_incomplete",
                                        )));
                                    }
                                }
                                continue;
                            }
                            let res = record_observation(&observer, epoch, &mut runner, t).and_then(
                                |()| {
                                    runner
                                        .finish_configuration(t)
                                        .map_err(|_| Failure("compatibility_tasks_or_content_incomplete"))
                                },
                            );
                            let out = match res {
                                Ok(()) => FinishReply::VerifiedPlayOk(None),
                                Err(err) => FinishReply::Refused(err),
                            };
                            let _ = reply.send(out);
                        }
                        RunnerCmd::Close => break,
                    }
                }
                runner.close();
            })
            .map_err(|_| Failure("invalid_baseline_task_runner"))?;
        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx: Some(tx),
                handle: Some(handle),
                route,
                activated: None,
                committed_token: None,
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err(Failure("invalid_baseline_task_runner"))
            }
        }
    }
    fn split_grants(&self) -> (SplitGrant, SplitGrant) {
        let Some(tx) = self.tx.as_ref() else {
            return (SplitGrant::None, SplitGrant::None);
        };
        let (reply, rx) = std::sync::mpsc::channel();
        if tx.send(RunnerCmd::SplitGrants { reply }).is_err() {
            return (SplitGrant::None, SplitGrant::None);
        }
        rx.recv().unwrap_or((SplitGrant::None, SplitGrant::None))
    }
}
impl Drop for BaselineStockBridge {
    fn drop(&mut self) {
        self.reset();
    }
}
impl Bridge for BaselineStockBridge {
    fn split_grant(&self) -> SplitGrant {
        self.split_grants().0
    }
    fn play_split_grant(&self) -> SplitGrant {
        self.split_grants().1
    }
    fn receive(&mut self, channel: &str, body: &[u8]) -> Result<Vec<Reply>> {
        let tx = self
            .tx
            .as_ref()
            .ok_or(Failure("closed_compatibility_epoch"))?;
        let (reply, rx) = std::sync::mpsc::channel();
        tx.send(RunnerCmd::Receive {
            channel: channel.to_owned(),
            body: body.to_vec(),
            reply,
        })
        .map_err(|_| Failure("closed_compatibility_epoch"))?;
        rx.recv()
            .map_err(|_| Failure("closed_compatibility_epoch"))?
    }
    fn finish(&mut self) -> Result<()> {
        let tx = self
            .tx
            .as_ref()
            .ok_or(Failure("closed_compatibility_epoch"))?;
        let (reply, rx) = std::sync::mpsc::channel();
        tx.send(RunnerCmd::Finish { reply })
            .map_err(|_| Failure("closed_compatibility_epoch"))?;
        match rx
            .recv()
            .map_err(|_| Failure("closed_compatibility_epoch"))?
        {
            FinishReply::Refused(err) => Err(err),
            FinishReply::VerifiedPlayOk(active) => {
                if let (Some(active), Some(route)) = (active, self.route.clone()) {
                    self.activated = Some((active, route));
                }
                Ok(())
            }
        }
    }
    fn play_committed(&mut self) {
        if let Some((active, route)) = self.activated.take() {
            self.committed_token = Some(route.install(active));
        }
    }
    fn play_route_token(&self) -> Option<u64> {
        self.committed_token
    }
    fn reset(&mut self) {
        // A committed epoch's plug lives on the route until play disconnects
        // (`ExplicitConnection::drop`) or the next epoch's `create`; any
        // uncommitted activation is dropped here.
        self.activated = None;
        self.committed_token = None;
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(RunnerCmd::Close);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn apply_launch_settings(mut profile: Profile, launch: &LaunchProfile, split_handler: Option<Arc<dyn SplitHandler>>) -> Result<Profile> {
    let epoch_ms = launch.deadlines().epoch_lifetime_ms;
    profile = profile.with_configuration_limits(
        16_384,
        64 * 1_048_576,
        std::time::Duration::from_millis(epoch_ms),
    )?;
    profile = profile.with_task_timeout(std::time::Duration::from_millis(
        launch.deadlines().task_timeout_ms,
    ))?;
    profile = profile.with_reconnect_max_attempts(launch.reconnect_policy().max_attempts)?;
    if let LaunchTransferPolicy::RetainExactProfile {
        allowed_targets,
        max_hops,
    } = launch.transfer_policy()
    {
        let mut targets = Vec::with_capacity(allowed_targets.len());
        for target in allowed_targets {
            targets.push(TransferTarget::new(
                target.host(),
                i32::from(target.port()),
            )?);
        }
        profile = profile.with_transfer_targets(targets, *max_hops)?;
    }
    if let Some(handler) = split_handler {
        profile = profile.with_split_handler(handler);
    }
    Ok(profile)
}

/// Convert a validated [`LaunchProfile`] and caller-supplied stock host
/// configuration into a production engine [`Profile`] backed by
/// [`BaselineStockFactory`] and the Step 29 verified play gate
/// (`with_verified_play_gate`, requiring all 4 stock configuration tasks to
/// complete cleanly before entering play).
#[allow(clippy::too_many_arguments)]
pub fn build_baseline_engine_profile(
    launch: &LaunchProfile,
    enum_inventory: BTreeMap<String, EnumEntry>,
    config_capabilities: NeoForgeServerConfigCapabilities,
    data_map_capabilities: BuiltinDataMapCapabilities,
    flag_profile_id: &str,
    required_tasks: BTreeSet<ConfigurationTaskId>,
    split_handler: Option<Arc<dyn SplitHandler>>,
    observer: BaselineObserver,
) -> Result<Profile> {
    build_baseline_engine_profile_with_registrations(
        launch,
        enum_inventory,
        config_capabilities,
        data_map_capabilities,
        flag_profile_id,
        required_tasks,
        Vec::new(),
        split_handler,
        observer,
    )
}

/// Same production [`BaselineStockFactory`] profile as
/// [`build_baseline_engine_profile`] (with the Step 29 verified play gate),
/// additionally offering caller-supplied play/mod `extra_registrations` in the
/// NeoForge query.
#[allow(clippy::too_many_arguments)]
pub fn build_baseline_engine_profile_with_registrations(
    launch: &LaunchProfile,
    enum_inventory: BTreeMap<String, EnumEntry>,
    config_capabilities: NeoForgeServerConfigCapabilities,
    data_map_capabilities: BuiltinDataMapCapabilities,
    flag_profile_id: &str,
    required_tasks: BTreeSet<ConfigurationTaskId>,
    extra_registrations: Vec<Registration>,
    split_handler: Option<Arc<dyn SplitHandler>>,
    observer: BaselineObserver,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    if launch.deadlines().epoch_lifetime_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let extra_split = split_directions_for(split_handler.as_deref());
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(
            BaselineStockFactory::new(
                launch.pack_sha256(),
                enum_inventory,
                config_capabilities,
                data_map_capabilities,
                flag_profile_id,
                launch.deadlines(),
                required_tasks,
                extra_split,
                observer,
            )
            .with_extra_registrations(extra_registrations),
        ),
    )?;
    apply_launch_settings(profile, launch, split_handler)?.with_verified_play_gate()
}

/// Production profile (`GOAL.md` Step 29): exact baseline 21.1.248
/// `ConfigurationTaskRunner` + real stock host modules + a per-epoch [`Plug`]
/// activated on [`ProductionPlugRoute`] ONLY after the proven finish gate and
/// `Bridge::play_committed` succeed.
#[allow(clippy::too_many_arguments)]
pub fn build_baseline_plug_engine_profile(
    launch: &LaunchProfile,
    enum_inventory: BTreeMap<String, EnumEntry>,
    config_capabilities: NeoForgeServerConfigCapabilities,
    data_map_capabilities: BuiltinDataMapCapabilities,
    flag_profile_id: &str,
    required_tasks: BTreeSet<ConfigurationTaskId>,
    split_handler: Option<Arc<dyn SplitHandler>>,
    plug: Box<dyn Fn() -> Plug + Send + Sync>,
    route: Arc<ProductionPlugRoute>,
    observer: BaselineObserver,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    if launch.deadlines().epoch_lifetime_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let extra_split = split_directions_for(split_handler.as_deref());
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(
            BaselineStockFactory::new(
                launch.pack_sha256(),
                enum_inventory,
                config_capabilities,
                data_map_capabilities,
                flag_profile_id,
                launch.deadlines(),
                required_tasks,
                extra_split,
                observer,
            )
            .with_plug(plug, route.clone()),
        ),
    )?;
    apply_launch_settings(profile, launch, split_handler)?
        .with_verified_play_gate()
        .map(|p| p.with_plug_route(route))
}

/// Unit-test builds ONLY (`GOAL.md` Step 26): factory backed by the exact same
/// [`ConfigurationTaskRunner`] and real stock host modules as
/// [`BaselineStockFactory`], differing only in the `#[cfg(test)]` play gate
/// (`Profile::with_test_only_play`). Production finish refusals stay intact.
#[cfg(test)]
pub struct BaselineLiveTestFactory {
    pub pack_sha256: [u8; 32],
    pub config_capabilities: NeoForgeServerConfigCapabilities,
    pub data_map_capabilities: BuiltinDataMapCapabilities,
    pub deadlines: TaskOrderDeadlines,
    pub required_tasks: BTreeSet<ConfigurationTaskId>,
    pub extra_split: (Option<Direction>, Option<Direction>),
    pub observer: BaselineObserver,
    next_epoch: AtomicU64,
}
#[cfg(test)]
impl Factory for BaselineLiveTestFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        BaselineStockBridge::spawn(
            epoch,
            horizon_neoforge_compat::extensible_enums::test_profile::stock_inventory(),
            self.config_capabilities,
            self.data_map_capabilities.clone(),
            "horizon-neoforge-21.1.248-baseline".to_owned(),
            self.deadlines,
            self.required_tasks.clone(),
            self.extra_split,
            Vec::new(),
            self.observer.clone(),
            true,
            None,
        )
        .map(|b| Box::new(b) as Box<dyn Bridge>)
    }
}

/// Unit-test builds ONLY (`GOAL.md` Step 27): factory backed by the exact same
/// [`ConfigurationTaskRunner`] and real stock host modules as
/// [`BaselineStockFactory`], offering a fresh [`Plug`] per epoch and activating
/// it on `route` only after `finish_test_profile_and_activate_plug` succeeds
/// AND `Bridge::play_committed` runs.
#[cfg(test)]
pub struct BaselineFixtureLiveTestFactory {
    pub pack_sha256: [u8; 32],
    pub config_capabilities: NeoForgeServerConfigCapabilities,
    pub data_map_capabilities: BuiltinDataMapCapabilities,
    pub deadlines: TaskOrderDeadlines,
    pub required_tasks: BTreeSet<ConfigurationTaskId>,
    pub extra_split: (Option<Direction>, Option<Direction>),
    pub plug: Box<dyn Fn() -> Plug + Send + Sync>,
    pub route: Arc<TestPlugRoute>,
    pub observer: BaselineObserver,
    next_epoch: AtomicU64,
}
#[cfg(test)]
impl Factory for BaselineFixtureLiveTestFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        // A new configuration epoch revokes the previous epoch's play grants.
        self.route.clear();
        let plug = (self.plug)();
        let extra_registrations = plug.registrations();
        let epoch = self.next_epoch.fetch_add(1, Ordering::Relaxed);
        BaselineStockBridge::spawn(
            epoch,
            horizon_neoforge_compat::extensible_enums::test_profile::stock_inventory(),
            self.config_capabilities,
            self.data_map_capabilities.clone(),
            "horizon-neoforge-21.1.248-baseline".to_owned(),
            self.deadlines,
            self.required_tasks.clone(),
            self.extra_split,
            extra_registrations,
            self.observer.clone(),
            true,
            Some((plug, self.route.clone())),
        )
        .map(|b| Box::new(b) as Box<dyn Bridge>)
    }
}

/// Unit-test builds ONLY (`GOAL.md` Step 27): build a [`Profile`] backed by
/// [`BaselineFixtureLiveTestFactory`] + `Profile::with_test_only_play()` +
/// `Profile::with_plug_route(route)`.
#[cfg(test)]
pub fn build_baseline_fixture_live_test_profile(
    launch: &LaunchProfile,
    split_handler: Option<Arc<dyn SplitHandler>>,
    plug: Box<dyn Fn() -> Plug + Send + Sync>,
    route: Arc<TestPlugRoute>,
    observer: BaselineObserver,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    if launch.deadlines().epoch_lifetime_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let extra_split = split_directions_for(split_handler.as_deref());
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(BaselineFixtureLiveTestFactory {
            pack_sha256: launch.pack_sha256(),
            config_capabilities: NeoForgeServerConfigCapabilities::default(),
            data_map_capabilities: BuiltinDataMapCapabilities::new(),
            deadlines: launch.deadlines(),
            required_tasks: BTreeSet::new(),
            extra_split,
            plug,
            route: route.clone(),
            observer,
            next_epoch: AtomicU64::new(1),
        }),
    )?;
    Ok(apply_launch_settings(profile, launch, split_handler)?
        .with_test_only_play()
        .with_plug_route(route))
}

/// Unit-test builds ONLY (`GOAL.md` Step 26): build a [`Profile`] backed by
/// [`BaselineLiveTestFactory`] + `Profile::with_test_only_play()`.
#[cfg(test)]
pub fn build_baseline_live_test_profile(
    launch: &LaunchProfile,
    split_handler: Option<Arc<dyn SplitHandler>>,
    observer: BaselineObserver,
) -> Result<Profile> {
    launch
        .validate()
        .map_err(|_| Failure("invalid_launch_profile"))?;
    if launch.split_opt_in() != split_handler.is_some() {
        return Err(Failure("split_opt_in_mismatch"));
    }
    if launch.deadlines().epoch_lifetime_ms > 120_000 {
        return Err(Failure("invalid_configuration_limits"));
    }
    let extra_split = split_directions_for(split_handler.as_deref());
    let adapters = launch.adapters().iter().map(|id| id.to_string()).collect();
    let profile = Profile::neoforge(
        launch.minecraft(),
        launch.protocol(),
        launch.loader(),
        launch.pack_sha256(),
        adapters,
        Arc::new(BaselineLiveTestFactory {
            pack_sha256: launch.pack_sha256(),
            config_capabilities: NeoForgeServerConfigCapabilities::default(),
            data_map_capabilities: BuiltinDataMapCapabilities::new(),
            deadlines: launch.deadlines(),
            required_tasks: BTreeSet::new(),
            extra_split,
            observer,
            next_epoch: AtomicU64::new(1),
        }),
    )?;
    Ok(apply_launch_settings(profile, launch, split_handler)?.with_test_only_play())
}

#[cfg(test)]
#[path = "bridge_contract_tests.rs"]
mod tests;
