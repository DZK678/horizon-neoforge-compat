// SPDX-License-Identifier: MIT
//! Companion glue for a patched Horizon client. Add the compatibility crate as
//! an explicit path/git dependency, then include this module in horizon-client.
//! This is NOT wired into the launcher or a loadable mod. Full engine compilation
//! remains required. check_bridge.py exercises this actual glue against the
//! actual patched endpoint and compatibility library without Horizon dependencies.
//! check_full.py additionally compiles it inside the real patched client library.
use crate::net::early_configuration::{
    Bridge, Factory, Failure, MAX_BODY, Reassembly, Reply, Result, SplitGrant, SplitHandler,
    Splitting,
};
use horizon_neoforge_compat::{
    codec::{Id, Phase},
    loader::Loader,
    modded::{ConnectionProtocol, Flow},
    negotiation::{Direction, Registration},
    split::{OutboundPacket, OutboundSplitter, Reassembler},
};
#[cfg(test)]
use crate::net::early_configuration::PlugRoute;
#[cfg(test)]
use horizon_neoforge_compat::plug::{ActivePlug, Plug, Routed};
#[cfg(test)]
use std::sync::Arc;

const SPLIT_CHANNEL: &str = "neoforge:split";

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
        let (config_split, play_split) = split_directions(&registrations);
        let loader = Loader::new("1.21.1", 767, "21.1.248", registrations)
            .map_err(|_| Failure("invalid_compatibility_registrations"))?;
        Ok(Box::new(CompatBridge {
            loader: Some(loader),
            config_split,
            play_split,
        }))
    }
}
fn split_directions(registrations: &[Registration]) -> (Option<Direction>, Option<Direction>) {
    let find = |phase| {
        registrations
            .iter()
            .find(|r| r.phase == phase && r.id.as_str() == SPLIT_CHANNEL)
            .map(|r| r.direction)
    };
    (find(Phase::Configuration), find(Phase::Play))
}
struct CompatBridge {
    loader: Option<Loader>,
    config_split: Option<Direction>,
    play_split: Option<Direction>,
}
impl CompatBridge {
    fn phase_split_grant(&self, phase: Phase, direction: Option<Direction>) -> SplitGrant {
        let (Some(loader), Some(direction)) = (self.loader.as_ref(), direction) else {
            return SplitGrant::None;
        };
        let Ok(id) = Id::parse(SPLIT_CHANNEL) else {
            return SplitGrant::None;
        };
        if !loader.accepted().contains(&(phase, id)) {
            return SplitGrant::None;
        }
        match direction {
            Direction::Clientbound => SplitGrant::Clientbound,
            Direction::Serverbound => SplitGrant::Serverbound,
            Direction::Bidirectional => SplitGrant::Bidirectional,
        }
    }
}
impl Bridge for CompatBridge {
    /// Granted only while the server's selected setup accepted the host's own
    /// handler-backed configuration split registration in this live epoch.
    /// Failure, close and reset clear the loader's accepted set.
    fn split_grant(&self) -> SplitGrant {
        self.phase_split_grant(Phase::Configuration, self.config_split)
    }
    /// Granted only while the server's selected setup accepted the host's own
    /// handler-backed play split registration in this live epoch.
    fn play_split_grant(&self) -> SplitGrant {
        self.phase_split_grant(Phase::Play, self.play_split)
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
}
#[cfg(test)]
impl Factory for TestPlayFactory {
    fn create(&self, inventory: [u8; 32]) -> Result<Box<dyn Bridge>> {
        if self.pack_sha256 == [0; 32] || inventory != self.pack_sha256 {
            return Err(Failure("inventory_mismatch"));
        }
        let split = self.split_direction;
        let registrations = split.map_or_else(Vec::new, |direction| {
            let receive = (direction != Direction::Serverbound)
                .then_some(validate_split_body as fn(&[u8]) -> horizon_neoforge_compat::Result<()>);
            let validate_send = (direction != Direction::Clientbound)
                .then_some(validate_split_body as fn(&[u8]) -> horizon_neoforge_compat::Result<()>);
            [Phase::Configuration, Phase::Play]
                .into_iter()
                .map(|phase| Registration {
                    phase,
                    id: Id::parse(SPLIT_CHANNEL).expect("constant split id"),
                    version: "1".into(),
                    direction,
                    optional: true,
                    max_body: MAX_BODY,
                    receive,
                    validate_send,
                })
                .collect()
        });
        let loader =
            Loader::new_test_profile_stock_configuration("1.21.1", 767, "21.1.248", registrations)
                .map_err(|_| Failure("invalid_compatibility_registrations"))?;
        Ok(Box::new(TestPlayBridge {
            inner: CompatBridge {
                loader: Some(loader),
                config_split: split,
                play_split: split,
            },
            plug: None,
            activated: None,
        }))
    }
}
#[cfg(test)]
fn validate_split_body(_: &[u8]) -> horizon_neoforge_compat::Result<()> {
    Ok(())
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
            route.install(active);
        }
    }
    fn reset(&mut self) {
        // A committed epoch's plug lives on the route until the next epoch's
        // `create`; an uncommitted activation is dropped here.
        self.plug = None;
        self.activated = None;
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
                config_split: None,
                play_split: None,
            },
            plug: Some((plug, self.route.clone())),
            activated: None,
        }))
    }
}

/// The engine's [`PlugRoute`] over one activated [`ActivePlug`]. Owns nothing
/// until a finished epoch installs a plug; any delivery error is terminal.
#[cfg(test)]
#[derive(Default)]
pub struct TestPlugRoute(std::sync::Mutex<Option<ActivePlug>>);
#[cfg(test)]
impl TestPlugRoute {
    fn install(&self, active: ActivePlug) {
        *self.0.lock().unwrap() = Some(active);
    }
    fn clear(&self) {
        *self.0.lock().unwrap() = None;
    }
    /// Whether a finished epoch's plug is installed.
    pub fn active(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }
}
#[cfg(test)]
impl PlugRoute for TestPlugRoute {
    fn owns(&self, channel: &str) -> bool {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|active| active.owns(channel))
    }
    fn deliver(&self, channel: &str, body: &[u8]) -> Result<Vec<Reply>> {
        let mut active = self.0.lock().unwrap();
        let active = active.as_mut().ok_or(Failure("plug_not_active"))?;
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
}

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
    fn reassembler(&self) -> Box<dyn Reassembly> {
        Box::new(CompatReassembly(Reassembler::new()))
    }
    fn splitter(&self) -> Option<Box<dyn Splitting>> {
        Some(Box::new(CompatSplitter))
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

#[cfg(test)]
#[path = "bridge_contract_tests.rs"]
mod tests;
