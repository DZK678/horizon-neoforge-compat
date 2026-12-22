//! GOAL.md step 2: the stock NeoForge 21.1.248 configuration tasks on the
//! test profile, driven by a scripted stock server. The script is transcribed
//! from the pinned sources recorded in
//! provenance/stock-configuration-21.1.248.json (server channel table, task
//! order and each task's gate); it is NOT a server capture. Host-owned vanilla
//! steps are recorded in the trace but not driven through the Loader.
use horizon_neoforge_compat::{
    codec::{self, CommonRegister, CommonVersion, Id, Phase},
    extensible_enums::{self, test_profile::stock_inventory, ExtensibleEnumData},
    feature_flags::{self, test_profile::*, FeatureFlagData},
    loader::Loader,
    modded::*,
    negotiation::State,
};
use std::collections::{BTreeMap, BTreeSet};

const PROVENANCE: &str = include_str!("../provenance/stock-configuration-21.1.248.json");

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}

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
/// Server queue order (userdev ServerConfigurationPacketListenerImpl patch,
/// ConfigurationInitialization). Must equal provenance `task_order`.
const TASK_ORDER: &[&str] = &[
    "vanilla:brand",
    "vanilla:update_enabled_features",
    "neoforge:sync_registries",
    "minecraft:synchronize_registries",
    "minecraft:server_resource_pack",
    "neoforge:common_version",
    "neoforge:common_register",
    "neoforge:sync_config",
    "neoforge:registry_data_map_negotiation",
    "neoforge:check_extensible_enums",
    "neoforge:check_feature_flags",
    "minecraft:join_world",
];

/// What the scripted server's environment is. `stock()` is 21.1.248 as shipped.
#[derive(Clone)]
struct ServerEnv {
    modded_flags: BTreeSet<Id>,
    mandatory_data_map: bool,
    extended_enum: bool,
    /// Whether the client's `minecraft:register` (its reply to the setup)
    /// reaches the server before the pong(0) that starts configuration. The
    /// pinned sources do not fix this ordering (pong and setup reply race on
    /// the client), so both outcomes must complete.
    register_before_pong: bool,
}
impl ServerEnv {
    fn stock(register_before_pong: bool) -> Self {
        Self {
            modded_flags: BTreeSet::new(),
            mandatory_data_map: false,
            extended_enum: false,
            register_before_pong,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    /// JoinWorldTask reached and the client's finish attempt was refused.
    JoinWorldFinishRefused,
    /// JoinWorldTask reached and the test-profile finish entered play
    /// (GOAL.md step 3). Never produced by the production finish.
    Play,
    /// The server disconnected (or refused a send) during `task`.
    ServerStopped { task: String, why: String },
    /// The client refused a payload during `task`.
    ClientRefused { task: String },
}

struct Run {
    trace: Vec<String>,
    negotiated: BTreeSet<(ConnectionProtocol, Id)>,
    end: End,
    loader: Loader,
}

/// NetworkComponentNegotiator.negotiate for one protocol: optional entries
/// missing on the other side are dropped; leftovers fail; flows and versions
/// must match exactly.
fn negotiate(
    protocol: ConnectionProtocol,
    client: &BTreeMap<Id, QueryComponent>,
) -> Result<BTreeMap<Id, NetworkChannel>, String> {
    let server: BTreeMap<Id, Option<Flow>> = STOCK_CHANNELS
        .iter()
        .filter(|(p, _, _)| *p == protocol)
        .map(|(_, name, flow)| (id(name), *flow))
        .collect();
    let mut out = BTreeMap::new();
    for (cid, c) in client {
        match server.get(cid) {
            None if c.optional => {}
            None => return Err(format!("client-only required {cid}")),
            Some(flow) => {
                if *flow != c.flow || c.version != "1" {
                    return Err(format!("flow/version mismatch {cid}"));
                }
                out.insert(
                    cid.clone(),
                    NetworkChannel {
                        id: cid.clone(),
                        chosen_version: "1".into(),
                    },
                );
            }
        }
    }
    Ok(out)
}

fn single(out: Vec<horizon_neoforge_compat::session::Outbound>, channel: &str) -> Vec<u8> {
    assert_eq!(out.len(), 1, "exactly one reply on {channel}");
    assert_eq!(out[0].channel, id(channel));
    out.into_iter().next().unwrap().body
}

/// The client's finish at JoinWorldTask: production (always refused) or the
/// separately compiled test-profile finish.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Production,
    TestProfile,
}

fn run(loader: Loader, env: ServerEnv) -> Run {
    run_with(loader, env, Finish::Production)
}

fn run_with(mut loader: Loader, env: ServerEnv, finish: Finish) -> Run {
    let mut trace = Vec::new();
    let dinner =
        |names: &[&str]| codec::encode_dinnerbone(&names.iter().map(|n| id(n)).collect()).unwrap();
    // startConfiguration(): unregister, register, empty query, ping(0).
    loader
        .receive(
            "minecraft:unregister",
            &dinner(&[
                "minecraft:register",
                "minecraft:unregister",
                "neoforge:split",
            ]),
        )
        .unwrap();
    loader
        .receive("minecraft:register", &dinner(BUILTINS))
        .unwrap();
    let query = single(loader.receive(QUERY_CHANNEL, &[0]).unwrap(), QUERY_CHANNEL);
    trace.push("neoforge:negotiation".to_owned());
    // initializeNeoForgeConnection: the client is now NEOFORGE-type.
    let query = ModdedQuery::decode(&query).unwrap();
    let mut setup = ModdedSetup::default();
    let mut negotiated = BTreeSet::new();
    for protocol in [ConnectionProtocol::Configuration, ConnectionProtocol::Play] {
        let empty = BTreeMap::new();
        let chosen = negotiate(protocol, query.phases.get(&protocol).unwrap_or(&empty))
            .expect("stock negotiation succeeds");
        for cid in chosen.keys() {
            negotiated.insert((protocol, cid.clone()));
        }
        if !chosen.is_empty() {
            setup.phases.insert(protocol, chosen);
        }
    }
    let has = |name: &str| negotiated.contains(&(ConnectionProtocol::Configuration, id(name)));
    let listen = single(
        loader
            .receive(SETUP_CHANNEL, &setup.encode().unwrap())
            .unwrap(),
        "minecraft:register",
    );
    let mut server_listening: Vec<&str> = BUILTINS.to_vec();
    let config_ids: Vec<String> = negotiated
        .iter()
        .filter(|(p, _)| *p == ConnectionProtocol::Configuration)
        .map(|(_, i)| i.to_string())
        .collect();
    server_listening.extend(config_ids.iter().map(String::as_str));
    loader
        .receive("minecraft:register", &dinner(&server_listening))
        .unwrap();
    let client_adhoc = codec::decode_dinnerbone(&listen).unwrap();
    // hasChannel falls back to ad-hoc channels; they count only if the
    // client's register arrived before the pong runs configuration.
    let adhoc = |name: &str| env.register_before_pong && client_adhoc.contains(&id(name));

    // runConfiguration(): build the queue with each task's gate.
    let mut queue: Vec<&str> = vec!["vanilla:brand", "vanilla:update_enabled_features"];
    if has("neoforge:frozen_registry_sync_start")
        && has("neoforge:frozen_registry")
        && has("neoforge:frozen_registry_sync_completed")
    {
        queue.push("neoforge:sync_registries");
    }
    queue.push("minecraft:synchronize_registries");
    // Stock server.properties has no resource pack: no ServerResourcePackConfigurationTask.
    if adhoc("c:version") && adhoc("c:register") {
        queue.extend(["neoforge:common_version", "neoforge:common_register"]);
    }
    if has("neoforge:config_file") {
        queue.push("neoforge:sync_config");
    }
    queue.extend([
        "neoforge:registry_data_map_negotiation",
        "neoforge:check_extensible_enums",
        "neoforge:check_feature_flags",
        "minecraft:join_world",
    ]);

    let stop = |task: &str, why: &str| End::ServerStopped {
        task: task.into(),
        why: why.into(),
    };
    for task in queue {
        trace.push(task.to_owned());
        let result: Result<(), End> = match task {
            // Vanilla packets and tasks are the Horizon host's, not the Loader's.
            "vanilla:brand"
            | "vanilla:update_enabled_features"
            | "minecraft:synchronize_registries" => Ok(()),
            "neoforge:sync_registries" | "neoforge:sync_config" => {
                // Not reachable for the test profile (channels never offered).
                Err(stop(task, "unsupported by this host"))
            }
            "neoforge:common_version" => {
                let body = CommonVersion { versions: vec![1] }.encode().unwrap();
                match loader.receive("c:version", &body) {
                    Ok(out) => {
                        let reply = CommonVersion::decode(&single(out, "c:version")).unwrap();
                        assert!(reply.versions.contains(&1));
                        Ok(())
                    }
                    Err(_) => Err(End::ClientRefused { task: task.into() }),
                }
            }
            "neoforge:common_register" => {
                // getCommonPlayChannels(SERVERBOUND): optional play channels
                // whose flow is empty or serverbound, i.e. neoforge:split.
                let body = CommonRegister {
                    version: 1,
                    phase: Phase::Play,
                    channels: BTreeSet::from([id("neoforge:split")]),
                }
                .encode()
                .unwrap();
                match loader.receive("c:register", &body) {
                    Ok(out) => {
                        let reply = CommonRegister::decode(&single(out, "c:register")).unwrap();
                        assert_eq!((reply.version, reply.phase), (1, Phase::Play));
                        Ok(())
                    }
                    Err(_) => Err(End::ClientRefused { task: task.into() }),
                }
            }
            "neoforge:registry_data_map_negotiation" => {
                if has("neoforge:known_registry_data_maps") {
                    Err(stop(task, "unexpected data-map negotiation"))
                } else if env.mandatory_data_map {
                    Err(stop(task, "mandatory data map without channel"))
                } else {
                    Ok(())
                }
            }
            "neoforge:check_extensible_enums" => {
                // NEOFORGE-type: always sends; checkPacket refuses an
                // unnegotiated, non-builtin channel.
                if !has(extensible_enums::DATA_CHANNEL) {
                    Err(stop(
                        task,
                        "checkPacket: extensible_enum_data not negotiated",
                    ))
                } else {
                    let mut entries = stock_inventory();
                    if env.extended_enum {
                        entries
                            .get_mut("net.minecraft.world.item.Rarity")
                            .unwrap()
                            .data = Some(extensible_enums::ExtensionData {
                            vanilla_count: 4,
                            total_count: 5,
                            entries: vec!["EXAMPLE".into()],
                        });
                    }
                    let body = ExtensibleEnumData { entries }.encode().unwrap();
                    match loader.receive(extensible_enums::DATA_CHANNEL, &body) {
                        Ok(out) => {
                            assert!(single(out, extensible_enums::ACK_CHANNEL).is_empty());
                            Ok(())
                        }
                        Err(_) => Err(End::ClientRefused { task: task.into() }),
                    }
                }
            }
            "neoforge:check_feature_flags" => {
                if !has(feature_flags::DATA_CHANNEL) {
                    if env.modded_flags.is_empty() {
                        Ok(())
                    } else {
                        Err(stop(task, "custom FeatureFlags without channel"))
                    }
                } else {
                    let body = FeatureFlagData {
                        modded_flags: env.modded_flags.clone(),
                    }
                    .encode()
                    .unwrap();
                    match loader.receive(feature_flags::DATA_CHANNEL, &body) {
                        Ok(out) => {
                            assert!(single(out, feature_flags::ACK_CHANNEL).is_empty());
                            Ok(())
                        }
                        Err(_) => Err(End::ClientRefused { task: task.into() }),
                    }
                }
            }
            "minecraft:join_world" => match finish {
                // Production finish: refused on every profile.
                Finish::Production => {
                    assert!(loader.finish_configuration().is_err());
                    Err(End::JoinWorldFinishRefused)
                }
                // GOAL.md step 3: the test-only finish may enter play.
                Finish::TestProfile => match loader.finish_test_profile_configuration() {
                    Ok(()) => Err(End::Play),
                    Err(_) => Err(End::JoinWorldFinishRefused),
                },
            },
            other => panic!("unscripted task {other}"),
        };
        if let Err(end) = result {
            return Run {
                trace,
                negotiated,
                end,
                loader,
            };
        }
    }
    unreachable!("join_world always ends the run")
}

fn test_profile() -> Loader {
    Loader::new_test_profile_stock_configuration("1.21.1", 767, "21.1.248", vec![]).unwrap()
}
fn names(run: &Run) -> Vec<&str> {
    run.trace.iter().map(String::as_str).collect()
}

#[test]
fn scripted_order_matches_the_recorded_server_order() {
    let recorded: Vec<&str> = PROVENANCE
        .split("\"task\": \"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap())
        .collect();
    assert_eq!(recorded, TASK_ORDER);
    for (protocol, name, flow) in STOCK_CHANNELS {
        let phase = match protocol {
            ConnectionProtocol::Configuration => "configuration",
            _ => "play",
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
    assert!(PROVENANCE.contains("\"stock_modded_feature_flags\": []"));
    assert_eq!(PROVENANCE.matches("\"mandatory_sync\": false").count(), 10);
    assert!(!PROVENANCE.contains("\"mandatory_sync\": true"));
    assert!(PROVENANCE.contains(UNIVERSAL_SHA256));
    assert!(PROVENANCE.contains(FML_LOADER_SHA256));
    assert!(stock_modded_flags().is_empty());
}

#[test]
fn test_profile_completes_every_stock_task_up_to_join_world() {
    for register_before_pong in [true, false] {
        let run = run(test_profile(), ServerEnv::stock(register_before_pong));
        let mut expected = vec![
            "neoforge:negotiation",
            "vanilla:brand",
            "vanilla:update_enabled_features",
            "minecraft:synchronize_registries",
        ];
        if register_before_pong {
            expected.extend(["neoforge:common_version", "neoforge:common_register"]);
        }
        expected.extend([
            "neoforge:registry_data_map_negotiation",
            "neoforge:check_extensible_enums",
            "neoforge:check_feature_flags",
            "minecraft:join_world",
        ]);
        assert_eq!(
            names(&run),
            expected,
            "register_before_pong={register_before_pong}"
        );
        // The trace is the recorded order with gated-off tasks removed.
        let mut order = TASK_ORDER.iter();
        for step in &run.trace[1..] {
            assert!(order.any(|t| t == step), "{step} out of order");
        }
        assert_eq!(run.end, End::JoinWorldFinishRefused);
        let config: BTreeSet<String> = run
            .negotiated
            .iter()
            .filter(|(p, _)| *p == ConnectionProtocol::Configuration)
            .map(|(_, i)| i.to_string())
            .collect();
        assert_eq!(
            config,
            BTreeSet::from(
                [
                    "neoforge:extensible_enum_ack",
                    "neoforge:extensible_enum_data",
                    "neoforge:feature_flags",
                    "neoforge:feature_flags_ack",
                ]
                .map(String::from)
            )
        );
        assert!(!run
            .negotiated
            .iter()
            .any(|(p, _)| *p == ConnectionProtocol::Play));
        // Finish was attempted and refused, which ends the epoch.
        assert_eq!(run.loader.state(), State::Failed);
    }
}

#[test]
fn test_profile_acks_both_inventory_tasks_before_the_finish_refusal() {
    let mut l = test_profile();
    // Same as the scripted run, stopped before join_world, to observe task state.
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            [
                extensible_enums::DATA_CHANNEL,
                extensible_enums::ACK_CHANNEL,
                feature_flags::DATA_CHANNEL,
                feature_flags::ACK_CHANNEL,
            ]
            .iter()
            .map(|n| {
                (
                    id(n),
                    NetworkChannel {
                        id: id(n),
                        chosen_version: "1".into(),
                    },
                )
            })
            .collect(),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    let enums = ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    assert!(single(
        l.receive(extensible_enums::DATA_CHANNEL, &enums).unwrap(),
        extensible_enums::ACK_CHANNEL
    )
    .is_empty());
    let flags = FeatureFlagData {
        modded_flags: BTreeSet::new(),
    }
    .encode()
    .unwrap();
    assert_eq!(flags, [0]);
    assert!(single(
        l.receive(feature_flags::DATA_CHANNEL, &flags).unwrap(),
        feature_flags::ACK_CHANNEL
    )
    .is_empty());
    assert!(l.extensible_enums_checked() && l.feature_flags_checked());
    assert!(l.finish_configuration().is_err());
    assert!(!l.extensible_enums_checked() && !l.feature_flags_checked());
}

#[test]
fn test_profile_never_offers_tasks_this_host_cannot_perform() {
    let mut l = test_profile();
    let query = ModdedQuery::decode(&l.receive(QUERY_CHANNEL, &[0]).unwrap()[0].body).unwrap();
    let offered: BTreeSet<String> = query
        .phases
        .values()
        .flat_map(|m| m.keys().map(|i| i.to_string()))
        .collect();
    for refused in [
        "neoforge:config_file",
        "neoforge:frozen_registry",
        "neoforge:frozen_registry_sync_start",
        "neoforge:frozen_registry_sync_completed",
        "neoforge:known_registry_data_maps",
        "neoforge:known_registry_data_maps_reply",
    ] {
        assert!(!offered.contains(refused), "{refused} offered");
    }
    assert_eq!(offered.len(), 4);
    assert!(query
        .phases
        .values()
        .flat_map(|m| m.values())
        .all(|c| c.optional));
}

#[test]
fn stock_server_payloads_for_unoffered_tasks_are_refused_not_acknowledged() {
    for (channel, body) in [
        ("neoforge:config_file", vec![0u8]),
        ("neoforge:frozen_registry_sync_start", vec![0u8]),
        ("neoforge:known_registry_data_maps", vec![0u8]),
    ] {
        let mut l = test_profile();
        l.receive(QUERY_CHANNEL, &[0]).unwrap();
        l.receive(SETUP_CHANNEL, &[0]).unwrap();
        assert!(l.receive(channel, &body).is_err(), "{channel}");
        assert_eq!(l.state(), State::Failed);
    }
}

#[test]
fn production_and_enum_only_profiles_against_the_same_stock_server() {
    // Production: no enum channel, so the stock server's enum send is refused.
    let production = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    let run_p = run(production, ServerEnv::stock(true));
    assert_eq!(
        run_p.end,
        End::ServerStopped {
            task: "neoforge:check_extensible_enums".into(),
            why: "checkPacket: extensible_enum_data not negotiated".into(),
        }
    );
    // Step 1 profile: flags are not negotiated; the stock server has no
    // modded flags, so it finishes CheckFeatureFlags itself.
    let enum_only =
        Loader::new_test_profile_stock_enums("1.21.1", 767, "21.1.248", vec![]).unwrap();
    let run_e = run(enum_only, ServerEnv::stock(true));
    assert_eq!(run_e.end, End::JoinWorldFinishRefused);
    assert!(!run_e.negotiated.contains(&(
        ConnectionProtocol::Configuration,
        id(feature_flags::DATA_CHANNEL)
    )));
}

#[test]
fn non_stock_servers_fail_closed_at_the_right_task() {
    let mut flags = ServerEnv::stock(true);
    flags.modded_flags.insert(id("examplemod:experimental"));
    let r = run(test_profile(), flags.clone());
    assert_eq!(
        r.end,
        End::ClientRefused {
            task: "neoforge:check_feature_flags".into()
        }
    );
    assert!(!r.loader.feature_flags_checked());
    // The enum-only profile does not negotiate flags: the server refuses it.
    let enum_only =
        Loader::new_test_profile_stock_enums("1.21.1", 767, "21.1.248", vec![]).unwrap();
    assert_eq!(
        run(enum_only, flags).end,
        End::ServerStopped {
            task: "neoforge:check_feature_flags".into(),
            why: "custom FeatureFlags without channel".into(),
        }
    );

    let mut maps = ServerEnv::stock(false);
    maps.mandatory_data_map = true;
    assert_eq!(
        run(test_profile(), maps).end,
        End::ServerStopped {
            task: "neoforge:registry_data_map_negotiation".into(),
            why: "mandatory data map without channel".into(),
        }
    );

    let mut enums = ServerEnv::stock(true);
    enums.extended_enum = true;
    let r = run(test_profile(), enums);
    assert_eq!(
        r.end,
        End::ClientRefused {
            task: "neoforge:check_extensible_enums".into()
        }
    );
    assert!(names(&r).last() == Some(&"neoforge:check_extensible_enums"));
}

#[test]
fn test_profile_is_baseline_pinned() {
    for (mc, proto, neo) in [
        ("1.21.1", 767, "21.1.247"),
        ("1.21.1", 766, "21.1.248"),
        ("1.21", 767, "21.1.248"),
    ] {
        assert!(Loader::new_test_profile_stock_configuration(mc, proto, neo, vec![]).is_err());
    }
}

// ---- GOAL.md step 3: test-only play against the scripted stock server ----

/// Drive modded setup selecting the four inventory channels, as the scripted
/// stock server does, without running any task yet.
fn configured_test_profile() -> Loader {
    let mut l = test_profile();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            [
                extensible_enums::DATA_CHANNEL,
                extensible_enums::ACK_CHANNEL,
                feature_flags::DATA_CHANNEL,
                feature_flags::ACK_CHANNEL,
            ]
            .iter()
            .map(|n| {
                (
                    id(n),
                    NetworkChannel {
                        id: id(n),
                        chosen_version: "1".into(),
                    },
                )
            })
            .collect(),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    l
}
fn answer_enums(l: &mut Loader) {
    let body = ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    l.receive(extensible_enums::DATA_CHANNEL, &body).unwrap();
}
fn answer_flags(l: &mut Loader) {
    l.receive(feature_flags::DATA_CHANNEL, &[0]).unwrap();
}

#[test]
fn test_profile_enters_play_after_every_stock_task_for_both_pong_orders() {
    for register_before_pong in [true, false] {
        let run = run_with(
            test_profile(),
            ServerEnv::stock(register_before_pong),
            Finish::TestProfile,
        );
        assert_eq!(
            run.end,
            End::Play,
            "register_before_pong={register_before_pong}"
        );
        assert_eq!(names(&run).last(), Some(&"minecraft:join_world"));
        // Every queued stock task ran, in the recorded order, before play.
        let mut order = TASK_ORDER.iter();
        for step in &run.trace[1..] {
            assert!(order.any(|t| t == step), "{step} out of order");
        }
        let mut loader = run.loader;
        assert_eq!(loader.state(), State::Play);
        assert!(loader.extensible_enums_checked() && loader.feature_flags_checked());
        // Play is terminal for this configuration loader: no configuration
        // payload is accepted afterwards, and a second finish is refused.
        assert!(loader.receive("c:version", &[1, 1]).is_err());
        assert_eq!(loader.state(), State::Failed);
        assert!(loader.finish_test_profile_configuration().is_err());
    }
}

#[test]
fn production_finish_is_still_refused_on_a_completed_test_profile_epoch() {
    // Identical stock run; only the finish differs. Production refuses.
    for register_before_pong in [true, false] {
        let run = run(test_profile(), ServerEnv::stock(register_before_pong));
        assert_eq!(run.end, End::JoinWorldFinishRefused);
        assert_eq!(run.loader.state(), State::Failed);
    }
    // And a production loader never even reaches JoinWorldTask.
    let production = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    assert!(matches!(
        run_with(production, ServerEnv::stock(true), Finish::TestProfile).end,
        End::ServerStopped { .. }
    ));
}

#[test]
fn test_finish_refuses_every_endpoint_but_the_stock_configuration_profile() {
    // The step-1 enum-only profile reaches JoinWorldTask against a stock
    // server, but it is not the stock configuration profile.
    let enum_only =
        Loader::new_test_profile_stock_enums("1.21.1", 767, "21.1.248", vec![]).unwrap();
    let r = run_with(enum_only, ServerEnv::stock(true), Finish::TestProfile);
    assert_eq!(r.end, End::JoinWorldFinishRefused);
    assert_eq!(r.loader.state(), State::Failed);
    // Production `new` and caller-attested inventories cannot use it either,
    // even in a state where the production finish would be the only refusal.
    let mut production = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    production.receive(QUERY_CHANNEL, &[0]).unwrap();
    production.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(production.finish_test_profile_configuration().is_err());
    assert_eq!(production.state(), State::Failed);
    let mut caller =
        Loader::new_with_extensible_enums("1.21.1", 767, "21.1.248", vec![], stock_inventory())
            .unwrap();
    caller.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert!(caller.finish_test_profile_configuration().is_err());
}

#[test]
fn test_finish_refuses_until_each_stock_task_completed() {
    // Before the query / setup.
    let mut l = test_profile();
    assert!(l.finish_test_profile_configuration().is_err());
    let mut l = test_profile();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert!(l.finish_test_profile_configuration().is_err());
    // Setup done, no task answered.
    let mut l = configured_test_profile();
    assert!(l.finish_test_profile_configuration().is_err());
    assert_eq!(l.state(), State::Failed);
    // Only one of the two inventory tasks answered, either one.
    let mut l = configured_test_profile();
    answer_enums(&mut l);
    assert!(l.finish_test_profile_configuration().is_err());
    let mut l = configured_test_profile();
    answer_flags(&mut l);
    assert!(l.finish_test_profile_configuration().is_err());
    // c:version without its c:register.
    let mut l = configured_test_profile();
    l.receive(
        "c:version",
        &CommonVersion { versions: vec![1] }.encode().unwrap(),
    )
    .unwrap();
    answer_enums(&mut l);
    answer_flags(&mut l);
    assert!(l.finish_test_profile_configuration().is_err());
    // Both answered: play. After an earlier failure: never.
    let mut l = configured_test_profile();
    answer_enums(&mut l);
    answer_flags(&mut l);
    l.finish_test_profile_configuration().unwrap();
    assert_eq!(l.state(), State::Play);
    let mut l = configured_test_profile();
    answer_enums(&mut l);
    answer_flags(&mut l);
    assert!(l.finish_configuration().is_err());
    assert!(l.finish_test_profile_configuration().is_err());
}

#[test]
fn test_finish_refuses_a_setup_that_dropped_an_inventory_pair() {
    // A server that selects no flag channels (non-stock negotiation) leaves
    // CheckFeatureFlags unproven: no play.
    let mut l = test_profile();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            [
                extensible_enums::DATA_CHANNEL,
                extensible_enums::ACK_CHANNEL,
            ]
            .iter()
            .map(|n| {
                (
                    id(n),
                    NetworkChannel {
                        id: id(n),
                        chosen_version: "1".into(),
                    },
                )
            })
            .collect(),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    answer_enums(&mut l);
    assert!(l.finish_test_profile_configuration().is_err());
    assert_eq!(l.state(), State::Failed);
}

#[test]
fn non_stock_servers_never_reach_play_on_the_test_finish() {
    let mut flags = ServerEnv::stock(true);
    flags.modded_flags.insert(id("examplemod:experimental"));
    let mut maps = ServerEnv::stock(false);
    maps.mandatory_data_map = true;
    let mut enums = ServerEnv::stock(true);
    enums.extended_enum = true;
    for env in [flags, maps, enums] {
        let r = run_with(test_profile(), env, Finish::TestProfile);
        assert_ne!(r.end, End::Play);
        assert_ne!(r.loader.state(), State::Play);
    }
}
