//! GOAL.md step 5, core half: a THROWAWAY proof pair for the plug.
//!
//! - `example_mod` is a made-up later Horizon mod. It only calls the public
//!   plug API (`horizon_neoforge_compat::plug`): it registers one channel,
//!   `example_mod:echo`, receives that channel's bodies and sends its own.
//! - `ModdedServer` is a scripted peer standing in for a stock NeoForge
//!   21.1.248 server that also runs the NeoForge copy of `example_mod`. Its
//!   negotiation is a transcription of `NetworkComponentNegotiator.negotiate`
//!   (pinned sources b4b91245...); its stock tasks are the step-2 ones.
//!
//! Nothing here is shipped or put on a real server. The engine half (the same
//! pair over real TCP on Horizon's actual play route) lives in the companion's
//! unit tests. 32/100; CANNOT JOIN.
use horizon_neoforge_compat::{
    codec::{self, CommonRegister, CommonVersion, Id, Phase},
    extensible_enums::{self, test_profile::stock_inventory, ExtensibleEnumData},
    feature_flags,
    loader::Loader,
    modded::*,
    negotiation::{Direction, State},
    plug::*,
    Error,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

const PROVENANCE: &str = include_str!("../provenance/stock-configuration-21.1.248.json");

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}

// ---------------------------------------------------------------- the mod --

/// The made-up later Horizon mod. Its whole networking surface is the plug.
mod example_mod {
    use super::*;

    pub const ECHO: &str = "example_mod:echo";

    /// `example_mod:echo` body: VarInt counter, then a UTF-8 tail. Made up;
    /// the NeoForge copy of the mod would define the same layout with its
    /// payload's StreamCodec.
    pub fn encode(counter: u8, text: &str) -> Vec<u8> {
        assert!(counter < 0x80);
        let mut body = vec![counter];
        body.extend_from_slice(text.as_bytes());
        body
    }
    pub fn decode(body: &[u8]) -> (u8, String) {
        (body[0], String::from_utf8(body[1..].to_vec()).unwrap())
    }

    /// What the mod saw, shared with the test.
    pub type Seen = Arc<Mutex<Vec<Vec<u8>>>>;

    struct Echo {
        seen: Seen,
    }
    impl ChannelHandler for Echo {
        fn receive(
            &mut self,
            channel: &ChannelHandle,
            body: &[u8],
            outbox: &mut Outbox<'_>,
        ) -> horizon_neoforge_compat::Result<()> {
            self.seen.lock().unwrap().push(body.to_vec());
            let (counter, text) = decode(body);
            if text == "fail" {
                return Err(Error::Handler("example_mod refused".into()));
            }
            outbox.send(channel, encode(counter + 1, &format!("pong:{text}")))
        }
    }

    pub fn channel(optional: bool) -> Channel {
        Channel {
            id: id(ECHO),
            version: "1".into(),
            direction: Direction::Bidirectional,
            optional,
            max_body: 256,
        }
    }

    /// One connection's registrations.
    pub fn plug(optional: bool, seen: &Seen) -> (Plug, ChannelHandle) {
        let mut plug = Plug::new();
        let handle = plug
            .register(
                channel(optional),
                Some(Box::new(Echo { seen: seen.clone() })),
            )
            .unwrap();
        (plug, handle)
    }
}

// --------------------------------------------------------------- the peer --

/// Stock 21.1.248 channel table (NetworkInitialization + GenericPacketSplitter;
/// all optional, version "1"; `None` flow = bidirectional), checked against
/// provenance below.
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

/// One server-side registration (`PayloadRegistrar`): flow, version, optional.
#[derive(Clone)]
struct ServerChannel {
    flow: Option<Flow>,
    version: String,
    optional: bool,
}

/// The NeoForge copy of `example_mod` on the server, or its absence.
#[derive(Clone)]
enum ServerMod {
    Absent,
    /// `PayloadRegistrar.playBidirectional(echo)` with this version/optional.
    Echo {
        version: &'static str,
        optional: bool,
    },
}

/// Scripted stock 21.1.248 server plus (optionally) the server copy of the mod.
struct ModdedServer {
    channels: BTreeMap<(ConnectionProtocol, Id), ServerChannel>,
    /// What the server-side mod handler received in play.
    received: Vec<Vec<u8>>,
    negotiated: BTreeSet<(ConnectionProtocol, Id)>,
}
impl ModdedServer {
    fn new(server_mod: ServerMod) -> Self {
        let mut channels = BTreeMap::new();
        for (protocol, name, flow) in STOCK_CHANNELS {
            channels.insert(
                (*protocol, id(name)),
                ServerChannel {
                    flow: *flow,
                    version: "1".into(),
                    optional: true,
                },
            );
        }
        if let ServerMod::Echo { version, optional } = server_mod {
            channels.insert(
                (ConnectionProtocol::Play, id(example_mod::ECHO)),
                ServerChannel {
                    flow: None,
                    version: version.into(),
                    optional,
                },
            );
        }
        Self {
            channels,
            received: Vec::new(),
            negotiated: BTreeSet::new(),
        }
    }

    /// NetworkComponentNegotiator.negotiate, per protocol: drop optional
    /// entries the other side lacks (client first, then server), fail on any
    /// leftover, then flows (when either side sets one) and versions must
    /// match exactly; the server's version is chosen.
    fn negotiate(&mut self, query: &ModdedQuery) -> Result<ModdedSetup, String> {
        let mut setup = ModdedSetup::default();
        for protocol in [ConnectionProtocol::Configuration, ConnectionProtocol::Play] {
            let client = query.phases.get(&protocol).cloned().unwrap_or_default();
            let server: BTreeMap<Id, ServerChannel> = self
                .channels
                .iter()
                .filter(|((p, _), _)| *p == protocol)
                .map(|((_, cid), c)| (cid.clone(), c.clone()))
                .collect();
            let client: BTreeMap<_, _> = client
                .into_iter()
                .filter(|(cid, c)| !(c.optional && !server.contains_key(cid)))
                .collect();
            let server: BTreeMap<_, _> = server
                .into_iter()
                .filter(|(cid, c)| !(c.optional && !client.contains_key(cid)))
                .collect();
            if let Some(cid) = client.keys().find(|cid| !server.contains_key(*cid)) {
                return Err(format!("missing.client.server {cid}"));
            }
            if let Some(cid) = server.keys().find(|cid| !client.contains_key(*cid)) {
                return Err(format!("missing.server.client {cid}"));
            }
            let mut chosen = BTreeMap::new();
            for (cid, s) in &server {
                let c = &client[cid];
                let flow_ok =
                    |left: Option<Flow>, right: Option<Flow>| left.is_none() || left == right;
                if !flow_ok(s.flow, c.flow) || !flow_ok(c.flow, s.flow) {
                    return Err(format!("flow mismatch {cid}"));
                }
                if s.version != c.version {
                    return Err(format!("version.mismatch {cid}"));
                }
                chosen.insert(
                    cid.clone(),
                    NetworkChannel {
                        id: cid.clone(),
                        chosen_version: s.version.clone(),
                    },
                );
                self.negotiated.insert((protocol, cid.clone()));
            }
            if !chosen.is_empty() {
                setup.phases.insert(protocol, chosen);
            }
        }
        Ok(setup)
    }

    /// The whole configuration phase against `loader`, then the test-profile
    /// finish. Returns the negotiation failure if the server refused.
    fn configure(&mut self, loader: &mut Loader) -> Result<(), String> {
        let query = single(loader.receive(QUERY_CHANNEL, &[0]).unwrap(), QUERY_CHANNEL);
        let setup = self.negotiate(&ModdedQuery::decode(&query).unwrap())?;
        single(
            loader
                .receive(SETUP_CHANNEL, &setup.encode().unwrap())
                .unwrap(),
            "minecraft:register",
        );
        single(
            loader
                .receive(
                    "c:version",
                    &CommonVersion { versions: vec![1] }.encode().unwrap(),
                )
                .unwrap(),
            "c:version",
        );
        let register = CommonRegister {
            version: 1,
            phase: Phase::Play,
            channels: BTreeSet::from([id("neoforge:split")]),
        };
        single(
            loader
                .receive("c:register", &register.encode().unwrap())
                .unwrap(),
            "c:register",
        );
        let enums = ExtensibleEnumData {
            entries: stock_inventory(),
        }
        .encode()
        .unwrap();
        single(
            loader
                .receive(extensible_enums::DATA_CHANNEL, &enums)
                .unwrap(),
            extensible_enums::ACK_CHANNEL,
        );
        single(
            loader.receive(feature_flags::DATA_CHANNEL, &[0]).unwrap(),
            feature_flags::ACK_CHANNEL,
        );
        loader.finish_test_profile_configuration().unwrap();
        Ok(())
    }

    /// `PacketDistributor.sendToPlayer(echo)`: NetworkRegistry.checkPacket
    /// throws unless the channel is in the connection's setup.
    fn clientbound(&self, channel: &str, body: Vec<u8>) -> (String, Vec<u8>) {
        assert!(
            self.negotiated
                .contains(&(ConnectionProtocol::Play, id(channel))),
            "Payload {channel} may not be sent to the client!"
        );
        (channel.to_owned(), body)
    }

    /// NetworkRegistry.handleModdedPayload (server): disconnect unless the
    /// play channel was negotiated; else the mod's handler gets the body.
    fn serverbound(
        &mut self,
        out: &horizon_neoforge_compat::session::Outbound,
    ) -> Result<(), String> {
        if !self
            .negotiated
            .contains(&(ConnectionProtocol::Play, out.channel.clone()))
        {
            return Err(format!("No Channel for {}", out.channel));
        }
        self.received.push(out.body.clone());
        Ok(())
    }
}

fn single(out: Vec<horizon_neoforge_compat::session::Outbound>, channel: &str) -> Vec<u8> {
    assert_eq!(out.len(), 1, "exactly one reply on {channel}");
    assert_eq!(out[0].channel, id(channel));
    out.into_iter().next().unwrap().body
}

fn test_profile(plug: &Plug) -> Loader {
    Loader::new_test_profile_stock_configuration("1.21.1", 767, "21.1.248", plug.registrations())
        .unwrap()
}

/// Mod plug + loader + server, configured into play, plug activated.
fn joined(
    server_mod: ServerMod,
    optional: bool,
) -> (ActivePlug, ChannelHandle, ModdedServer, example_mod::Seen) {
    let seen = example_mod::Seen::default();
    let (plug, handle) = example_mod::plug(optional, &seen);
    let mut loader = test_profile(&plug);
    let mut server = ModdedServer::new(server_mod);
    server.configure(&mut loader).expect("negotiation");
    assert_eq!(loader.state(), State::Play);
    let active = plug.activate(&loader).expect("plug activation in play");
    (active, handle, server, seen)
}

// ------------------------------------------------------------------ tests --

#[test]
fn stock_table_matches_the_pinned_provenance() {
    for (protocol, name, flow) in STOCK_CHANNELS {
        let phase = if *protocol == ConnectionProtocol::Configuration {
            "configuration"
        } else {
            "play"
        };
        let flow = match flow {
            Some(Flow::Clientbound) => "\"CLIENTBOUND\"",
            Some(Flow::Serverbound) => "\"SERVERBOUND\"",
            None => "null",
        };
        assert!(PROVENANCE.contains(&format!(
            "\"phase\": \"{phase}\",\n      \"id\": \"{name}\",\n      \"version\": \"1\",\n      \"flow\": {flow},\n      \"optional\": true"
        )), "{phase} {name}");
    }
    assert_eq!(
        PROVENANCE.matches("\"phase\": ").count(),
        STOCK_CHANNELS.len()
    );
}

#[test]
fn the_mod_and_its_server_copy_exchange_one_channel_in_play() {
    let (mut active, handle, mut server, seen) = joined(
        ServerMod::Echo {
            version: "1",
            optional: true,
        },
        true,
    );
    assert!(active.negotiated(&handle));
    // Server mod -> Horizon mod: delivered to the registered handler, whose
    // reply is a validated serverbound payload on the same channel.
    let (channel, body) = server.clientbound(example_mod::ECHO, example_mod::encode(1, "ping"));
    let Routed::Delivered(replies) = active.receive(&channel, &body).unwrap() else {
        panic!("echo must be delivered, not passed through");
    };
    assert_eq!(*seen.lock().unwrap(), vec![example_mod::encode(1, "ping")]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].channel, id(example_mod::ECHO));
    server.serverbound(&replies[0]).unwrap();
    // Horizon mod -> server mod, unprompted.
    let hello = active
        .send(&handle, example_mod::encode(9, "hello"))
        .unwrap();
    server.serverbound(&hello).unwrap();
    assert_eq!(
        server
            .received
            .iter()
            .map(|b| example_mod::decode(b))
            .collect::<Vec<_>>(),
        [(2, "pong:ping".to_owned()), (9, "hello".to_owned())]
    );
}

#[test]
fn other_channels_are_never_delivered_to_the_mod() {
    let (mut active, _, _, seen) = joined(
        ServerMod::Echo {
            version: "1",
            optional: true,
        },
        true,
    );
    for channel in [
        "other_mod:echo",
        "minecraft:brand",
        "neoforge:sync_attachments",
        "brand",
        "Not A Channel",
    ] {
        assert_eq!(
            active.receive(channel, b"x").unwrap(),
            Routed::NotPlug,
            "{channel}"
        );
    }
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_server_without_the_mod_leaves_the_optional_channel_inactive() {
    let (mut active, handle, server, seen) = joined(ServerMod::Absent, true);
    assert!(!server
        .negotiated
        .iter()
        .any(|(_, c)| c.as_str() == example_mod::ECHO));
    assert!(!active.negotiated(&handle));
    assert!(matches!(
        active.send(&handle, example_mod::encode(1, "hi")),
        Err(Error::UnsupportedTask(_))
    ));
    // A peer sending on it anyway is refused, not delivered, and ends the epoch.
    assert!(matches!(
        active.receive(example_mod::ECHO, &example_mod::encode(1, "x")),
        Err(Error::UnsupportedTask(_))
    ));
    assert!(seen.lock().unwrap().is_empty());
    assert!(
        active.receive("other_mod:x", b"").is_err(),
        "failed epoch stays failed"
    );
    assert!(server.received.is_empty());
}

#[test]
fn negotiation_failures_are_the_servers_and_never_reach_play() {
    let seen = example_mod::Seen::default();
    for (server_mod, optional, why) in [
        (ServerMod::Absent, false, "missing.client.server"),
        (
            ServerMod::Echo {
                version: "2",
                optional: true,
            },
            true,
            "version.mismatch",
        ),
        (
            ServerMod::Echo {
                version: "1",
                optional: false,
            },
            true,
            "",
        ),
    ] {
        let (plug, handle) = example_mod::plug(optional, &seen);
        let mut loader = test_profile(&plug);
        let mut server = ModdedServer::new(server_mod);
        match server.configure(&mut loader) {
            Err(error) => assert!(error.contains(why), "{error}"),
            // A required server channel the client offers optionally: both
            // present, so it negotiates.
            Ok(()) => {
                assert!(why.is_empty());
                assert!(plug.activate(&loader).unwrap().negotiated(&handle));
                continue;
            }
        }
        assert_ne!(loader.state(), State::Play);
        assert!(plug.activate(&loader).is_err());
    }
    // A setup that omits a REQUIRED plug channel is refused by the loader itself.
    let (plug, _) = example_mod::plug(false, &seen);
    let mut loader = test_profile(&plug);
    loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert!(loader
        .receive(SETUP_CHANNEL, &ModdedSetup::default().encode().unwrap())
        .is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn the_plug_is_offered_in_the_query_but_never_active_outside_play() {
    let seen = example_mod::Seen::default();
    // Production loader: the channel is offered (bidirectional = no flow, v1)...
    let (plug, _) = example_mod::plug(true, &seen);
    let mut production = Loader::new("1.21.1", 767, "21.1.248", plug.registrations()).unwrap();
    let query = ModdedQuery::decode(&single(
        production.receive(QUERY_CHANNEL, &[0]).unwrap(),
        QUERY_CHANNEL,
    ))
    .unwrap();
    let offered = &query.phases[&ConnectionProtocol::Play][&id(example_mod::ECHO)];
    assert_eq!(
        (offered.version.as_str(), offered.flow, offered.optional),
        ("1", None, true)
    );
    // ...but production refuses the stock enum task and both finishes stay refused.
    let mut server = ModdedServer::new(ServerMod::Echo {
        version: "1",
        optional: true,
    });
    let setup = server.negotiate(&query).unwrap();
    production
        .receive(SETUP_CHANNEL, &setup.encode().unwrap())
        .unwrap();
    let enums = ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    assert!(production
        .receive(extensible_enums::DATA_CHANNEL, &enums)
        .is_err());
    assert!(production.finish_configuration().is_err());
    assert!(plug.activate(&production).is_err(), "no play, no plug");
    // Test profile before its finish: still configuring, still refused.
    let (plug, _) = example_mod::plug(true, &seen);
    let mut loader = test_profile(&plug);
    loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert_eq!(loader.state(), State::AwaitSetup);
    assert!(plug.activate(&loader).is_err());
    // A production finish on a fully configured test-profile epoch: refused.
    let (plug, _) = example_mod::plug(true, &seen);
    let mut loader = test_profile(&plug);
    let query = loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedServer::new(ServerMod::Echo {
        version: "1",
        optional: true,
    })
    .negotiate(&ModdedQuery::decode(&query[0].body).unwrap())
    .unwrap();
    loader
        .receive(SETUP_CHANNEL, &setup.encode().unwrap())
        .unwrap();
    assert!(loader.finish_configuration().is_err());
    assert!(plug.activate(&loader).is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn registration_is_validated() {
    struct Nop;
    impl ChannelHandler for Nop {
        fn receive(
            &mut self,
            _: &ChannelHandle,
            _: &[u8],
            _: &mut Outbox<'_>,
        ) -> horizon_neoforge_compat::Result<()> {
            Ok(())
        }
    }
    let handler = || Some(Box::new(Nop) as Box<dyn ChannelHandler>);
    let base = example_mod::channel(true);
    let mut plug = Plug::new();
    for name in ["minecraft:x", "neoforge:x", "c:x", "horizon:x", "brand"] {
        let channel = Channel {
            id: id(name),
            ..base.clone()
        };
        assert!(plug.register(channel, handler()).is_err(), "{name}");
    }
    for version in ["", " 1"] {
        let channel = Channel {
            version: version.into(),
            ..base.clone()
        };
        assert!(plug.register(channel, handler()).is_err(), "{version:?}");
    }
    for max_body in [0, MAX_PLUG_BODY + 1] {
        let channel = Channel {
            max_body,
            ..base.clone()
        };
        assert!(plug.register(channel, handler()).is_err());
    }
    // Handler coverage follows the direction exactly.
    assert!(plug.register(base.clone(), None).is_err());
    let send_only = Channel {
        id: id("example_mod:send_only"),
        direction: Direction::Serverbound,
        ..base.clone()
    };
    assert!(plug.register(send_only.clone(), handler()).is_err());
    plug.register(send_only, None).unwrap();
    plug.register(base.clone(), handler()).unwrap();
    assert!(matches!(
        plug.register(base, handler()),
        Err(Error::Duplicate(_))
    ));
    assert!(plug.owns(example_mod::ECHO) && !plug.owns("other_mod:echo"));
    let registrations = plug.registrations();
    assert_eq!(registrations.len(), 2);
    assert!(registrations.iter().all(|r| r.phase == Phase::Play));
    // Bounded registration count.
    let mut many = Plug::new();
    for n in 0..MAX_PLUG_CHANNELS {
        let channel = Channel {
            id: id(&format!("example_mod:c{n}")),
            ..example_mod::channel(true)
        };
        many.register(channel, handler()).unwrap();
    }
    let channel = Channel {
        id: id("example_mod:one_more"),
        ..example_mod::channel(true)
    };
    assert!(matches!(
        many.register(channel, handler()),
        Err(Error::Limit(_))
    ));
}

#[test]
fn bodies_directions_and_handler_failures_fail_closed() {
    // Oversized clientbound body: refused before the handler, epoch ends.
    let (mut active, handle, _, seen) = joined(
        ServerMod::Echo {
            version: "1",
            optional: true,
        },
        true,
    );
    assert!(active.send(&handle, vec![0; 257]).is_err(), "send bound");
    assert!(
        active.negotiated(&handle),
        "a refused send is the caller's error"
    );
    assert!(active.receive(example_mod::ECHO, &[0; 257]).is_err());
    assert!(seen.lock().unwrap().is_empty());
    assert!(!active.negotiated(&handle));
    assert!(active
        .receive(example_mod::ECHO, &example_mod::encode(1, "x"))
        .is_err());
    assert!(active.send(&handle, vec![1]).is_err());
    // A handler error ends the epoch too; its queued replies are dropped.
    let (mut active, handle, _, seen) = joined(
        ServerMod::Echo {
            version: "1",
            optional: true,
        },
        true,
    );
    assert!(active
        .receive(example_mod::ECHO, &example_mod::encode(1, "fail"))
        .is_err());
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(active.send(&handle, vec![1]).is_err());
    // A clientbound-only channel cannot be sent on; a channel another plug
    // registered is not this plug's.
    struct Nop;
    impl ChannelHandler for Nop {
        fn receive(
            &mut self,
            _: &ChannelHandle,
            _: &[u8],
            _: &mut Outbox<'_>,
        ) -> horizon_neoforge_compat::Result<()> {
            Ok(())
        }
    }
    let mut plug = Plug::new();
    let clientbound = plug
        .register(
            Channel {
                direction: Direction::Clientbound,
                ..example_mod::channel(true)
            },
            Some(Box::new(Nop)),
        )
        .unwrap();
    let mut loader = test_profile(&plug);
    let mut server = ModdedServer::new(ServerMod::Absent);
    server.channels.insert(
        (ConnectionProtocol::Play, id(example_mod::ECHO)),
        ServerChannel {
            flow: Some(Flow::Clientbound),
            version: "1".into(),
            optional: true,
        },
    );
    server.configure(&mut loader).unwrap();
    let active = plug.activate(&loader).unwrap();
    assert!(active.negotiated(&clientbound));
    assert!(matches!(
        active.send(&clientbound, vec![1]),
        Err(Error::Invalid(_))
    ));
    let foreign = {
        let mut p = Plug::new();
        p.register(
            Channel {
                id: id("other_mod:x"),
                ..example_mod::channel(true)
            },
            Some(Box::new(Nop)),
        )
        .unwrap()
    };
    assert!(matches!(
        active.send(&foreign, vec![1]),
        Err(Error::Missing(_))
    ));
}

#[test]
fn the_loader_never_routes_plug_channels_during_configuration() {
    let seen = example_mod::Seen::default();
    let (plug, _) = example_mod::plug(true, &seen);
    let mut loader = test_profile(&plug);
    let query = loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedServer::new(ServerMod::Echo {
        version: "1",
        optional: true,
    })
    .negotiate(&ModdedQuery::decode(&query[0].body).unwrap())
    .unwrap();
    let listening = single(
        loader
            .receive(SETUP_CHANNEL, &setup.encode().unwrap())
            .unwrap(),
        "minecraft:register",
    );
    // Play channels are not configuration listeners...
    assert!(!codec::decode_dinnerbone(&listening)
        .unwrap()
        .contains(&id(example_mod::ECHO)));
    // ...and a configuration payload on the play channel is refused.
    assert!(loader
        .receive(example_mod::ECHO, &example_mod::encode(1, "x"))
        .is_err());
    assert!(seen.lock().unwrap().is_empty());
}
