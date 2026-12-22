// SPDX-License-Identifier: MIT
//! Same actual-core/companion/endpoint tests in the isolated and full-engine runs.
//! Synthetic bodies; not a Java oracle, captured transcript or live join.
use super::CompatFactory;
use crate::net::early_configuration::*;
use std::sync::Arc;

fn profile() -> Profile {
    Profile::neoforge(
        "1.21.1",
        767,
        "21.1.248",
        [7; 32],
        vec![],
        Arc::new(CompatFactory {
            pack_sha256: [7; 32],
            registrations: Vec::new,
        }),
    )
    .unwrap()
}

#[test]
fn actual_wire_query_setup_common_then_finish_refusal() {
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    let query = endpoint.receive("neoforge:register", &[0]).unwrap();
    assert_eq!(query.len(), 1);
    assert_eq!(query[0].body, [0]);
    let setup = endpoint.receive("neoforge:network", &[0]).unwrap();
    assert_eq!(setup[0].channel, "minecraft:register");
    assert_eq!(
        endpoint.receive("c:version", &[1, 1]).unwrap()[0].body,
        [1, 1]
    );
    assert!(endpoint.finish().is_err());
    assert!(endpoint.receive("c:version", &[1, 1]).is_err());
}

#[test]
fn unknown_required_task_and_reconnect_cleanup() {
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    endpoint.receive("neoforge:register", &[0]).unwrap();
    endpoint.receive("neoforge:network", &[0]).unwrap();
    assert!(endpoint
        .receive("neoforge:extensible_enum_data", &[0])
        .is_err());
    drop(endpoint);
    let mut fresh = profile.begin().unwrap();
    assert!(fresh.receive("neoforge:network", &[0]).is_err());
}

#[test]
fn failure_payload_never_becomes_success() {
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    assert!(endpoint
        .receive("neoforge:modded_network_setup_failed", &[0])
        .is_err());
}

#[test]
fn inventory_mismatch_never_constructs_loader_state() {
    let factory = CompatFactory {
        pack_sha256: [7; 32],
        registrations: Vec::new,
    };
    assert_eq!(
        factory.create([8; 32]).err(),
        Some(Failure("inventory_mismatch"))
    );
    let zero = CompatFactory {
        pack_sha256: [0; 32],
        registrations: Vec::new,
    };
    assert_eq!(
        zero.create([0; 32]).err(),
        Some(Failure("inventory_mismatch"))
    );
}

#[test]
fn unavailable_host_inventory_never_offers_feature_or_split_support() {
    use horizon_neoforge_compat::modded::ModdedQuery;
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    let replies = endpoint.receive("neoforge:register", &[0]).unwrap();
    let query = ModdedQuery::decode(&replies[0].body).unwrap();
    // No host implementation snapshot exists. Neither enabled peer flags nor
    // the checked pack fingerprint establish an implemented inventory.
    assert!(query.phases.is_empty());
    assert_eq!(replies[0].body, [0]);
}

#[test]
fn peer_announcements_cannot_enable_unimplemented_required_tasks() {
    for channel in [
        "neoforge:feature_flags",
        "neoforge:feature_flags_ack",
        "neoforge:split",
        "neoforge:extensible_enum_data",
        "neoforge:extensible_enum_ack",
        "neoforge:registry_data_map_sync",
    ] {
        let profile = profile();
        let mut endpoint = profile.begin().unwrap();
        endpoint
            .receive("minecraft:register", channel.as_bytes())
            .unwrap();
        assert_eq!(endpoint.receive("neoforge:register", &[0]).unwrap()[0].body, [0]);
        endpoint.receive("neoforge:network", &[0]).unwrap();
        assert!(endpoint.receive(channel, &[0]).is_err(), "{channel}");
        assert!(endpoint.receive("c:version", &[1, 1]).is_err());
        assert!(endpoint.finish().is_err());
    }
}

#[test]
fn peer_setup_cannot_select_a_feature_inventory_the_host_never_attested() {
    use horizon_neoforge_compat::{
        codec::Id,
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
    };
    use std::collections::BTreeMap;
    let channels = ["neoforge:feature_flags", "neoforge:feature_flags_ack"]
        .into_iter()
        .map(|name| {
            let id = Id::parse(name).unwrap();
            (id.clone(), NetworkChannel { id, chosen_version: "1".into() })
        })
        .collect();
    let body = ModdedSetup {
        phases: BTreeMap::from([(ConnectionProtocol::Configuration, channels)]),
    }.encode().unwrap();
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    endpoint.receive("neoforge:register", &[0]).unwrap();
    assert!(endpoint.receive("neoforge:network", &body).is_err());
    assert!(endpoint.receive("neoforge:network", &[0]).is_err());
    assert!(endpoint.finish().is_err());
}

#[test]
fn peer_setup_cannot_select_enum_channels_the_host_never_attested() {
    use horizon_neoforge_compat::{
        codec::Id,
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
    };
    use std::collections::BTreeMap;
    let channels = ["neoforge:extensible_enum_data", "neoforge:extensible_enum_ack"]
        .into_iter()
        .map(|name| {
            let id = Id::parse(name).unwrap();
            (
                id.clone(),
                NetworkChannel {
                    id,
                    chosen_version: "1".into(),
                },
            )
        })
        .collect();
    let body = ModdedSetup {
        phases: BTreeMap::from([(ConnectionProtocol::Configuration, channels)]),
    }
    .encode()
    .unwrap();
    let profile = profile();
    let mut endpoint = profile.begin().unwrap();
    endpoint.receive("neoforge:register", &[0]).unwrap();
    assert!(endpoint.receive("neoforge:network", &body).is_err());
    assert!(endpoint.receive("neoforge:network", &[0]).is_err());
    assert!(endpoint.finish().is_err());
}

#[test]
fn actual_bridge_reset_is_terminal_and_new_factory_epoch_is_independent() {
    let factory = CompatFactory {
        pack_sha256: [7; 32],
        registrations: Vec::new,
    };
    let mut first = factory.create([7; 32]).unwrap();
    first.receive("neoforge:register", &[0]).unwrap();
    first.reset();
    first.reset(); // cleanup must remain safe on repeated exit paths
    assert!(first.receive("neoforge:network", &[0]).is_err());
    assert!(first.finish().is_err());
    let mut fresh = factory.create([7; 32]).unwrap();
    assert_eq!(fresh.receive("neoforge:register", &[0]).unwrap()[0].body, [0]);
    fresh.receive("neoforge:network", &[0]).unwrap();
    assert!(fresh.finish().is_err());
}

#[test]
fn inventory_is_checked_before_registration_provider_runs() {
    fn must_not_run() -> Vec<horizon_neoforge_compat::negotiation::Registration> {
        panic!("registration provider must not run for an invalid inventory")
    }
    let factory = CompatFactory {
        pack_sha256: [7; 32],
        registrations: must_not_run,
    };
    assert_eq!(factory.create([8; 32]).err(), Some(Failure("inventory_mismatch")));
    let zero = CompatFactory { pack_sha256: [0; 32], registrations: must_not_run };
    assert_eq!(zero.create([0; 32]).err(), Some(Failure("inventory_mismatch")));
}

fn split_registration() -> Vec<horizon_neoforge_compat::negotiation::Registration> {
    use horizon_neoforge_compat::{codec::{Id, Phase}, negotiation::{Direction, Registration}};
    fn accept(_: &[u8]) -> horizon_neoforge_compat::Result<()> {
        Ok(())
    }
    vec![Registration {
        phase: Phase::Configuration,
        id: Id::parse("neoforge:split").unwrap(),
        version: "1".into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: 32_767,
        receive: Some(accept),
        validate_send: None,
    }]
}

fn split_setup_body() -> Vec<u8> {
    use horizon_neoforge_compat::{
        codec::Id,
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
    };
    use std::collections::BTreeMap;
    let id = Id::parse("neoforge:split").unwrap();
    let channels = BTreeMap::from([(id.clone(), NetworkChannel { id, chosen_version: "1".into() })]);
    ModdedSetup {
        phases: BTreeMap::from([(ConnectionProtocol::Configuration, channels)]),
    }
    .encode()
    .unwrap()
}

#[test]
fn split_grant_follows_the_selected_setup_of_a_handler_backed_registration() {
    // Default registrations never grant split, even if a setup names it.
    let plain = CompatFactory { pack_sha256: [7; 32], registrations: Vec::new };
    let mut bridge = plain.create([7; 32]).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    bridge.receive("neoforge:register", &[0]).unwrap();
    assert!(bridge.receive("neoforge:network", &split_setup_body()).is_err());
    assert_eq!(bridge.split_grant(), SplitGrant::None);

    let factory = CompatFactory { pack_sha256: [7; 32], registrations: split_registration };
    // Registered but not (yet) selected: no grant.
    let mut bridge = factory.create([7; 32]).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    bridge.receive("neoforge:register", &[0]).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    bridge.receive("neoforge:network", &split_setup_body()).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::Clientbound);
    // Reset revokes it; a fresh epoch starts ungranted.
    bridge.reset();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    let mut fresh = factory.create([7; 32]).unwrap();
    assert_eq!(fresh.split_grant(), SplitGrant::None);
    fresh.receive("neoforge:register", &[0]).unwrap();
    // The optional channel left out of the setup stays disabled.
    fresh.receive("neoforge:network", &[0]).unwrap();
    assert_eq!(fresh.split_grant(), SplitGrant::None);
}

fn serverbound_split_registration() -> Vec<horizon_neoforge_compat::negotiation::Registration> {
    // Exact handler coverage: a serverbound channel has a send validator only.
    let mut registrations = split_registration();
    let receive = registrations[0].receive.take();
    registrations[0].direction = horizon_neoforge_compat::negotiation::Direction::Serverbound;
    registrations[0].validate_send = receive;
    registrations
}

#[test]
fn serverbound_split_registration_grants_only_outbound_split() {
    let factory = CompatFactory { pack_sha256: [7; 32], registrations: serverbound_split_registration };
    let mut bridge = factory.create([7; 32]).unwrap();
    bridge.receive("neoforge:register", &[0]).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    bridge.receive("neoforge:network", &split_setup_body()).unwrap();
    let grant = bridge.split_grant();
    assert_eq!(grant, SplitGrant::Serverbound);
    assert!(grant.outbound() && !grant.inbound());
    bridge.reset();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
}

#[test]
fn companion_split_handler_round_trips_serverbound_originals() {
    let handler = super::CompatSplitHandler;
    let splitter = handler.splitter().expect("serverbound splitter installed");
    let mut original = vec![2u8];
    original.extend((0..40_000u32).map(|i| (i % 251) as u8));
    let parts = splitter.encode(&original).unwrap();
    assert!(parts.len() >= 2);
    assert!(parts.iter().all(|part| part.len() <= MAX_BODY));
    let mut reassembler = handler.reassembler().expect("config reassembler installed");
    let mut restored = None;
    for part in &parts {
        assert!(restored.is_none(), "completes only on the last fragment");
        restored = reassembler.receive(part, 0).unwrap();
    }
    assert_eq!(restored, Some(original));
    assert!(!reassembler.pending());
    assert!(splitter.encode(&[2, 0]).is_err(), "an original that fits is never split");
}

#[test]
fn play_split_grant_requires_selected_play_channel_and_not_configuration_alone() {
    use horizon_neoforge_compat::{
        codec::{Id, Phase},
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
        negotiation::{Direction, Registration},
        split,
    };
    use std::collections::BTreeMap;

    fn config_only() -> Vec<Registration> {
        vec![split::registration(
            Phase::Configuration,
            Direction::Bidirectional,
        )]
    }
    let config_factory = CompatFactory {
        pack_sha256: [7; 32],
        registrations: config_only,
    };
    let mut bridge = config_factory.create([7; 32]).unwrap();
    bridge.receive("neoforge:register", &[0]).unwrap();
    bridge.receive("neoforge:network", &split_setup_body()).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::Bidirectional);
    assert_eq!(bridge.play_split_grant(), SplitGrant::None);

    fn play_only_clientbound() -> Vec<Registration> {
        vec![split::registration(Phase::Play, Direction::Clientbound)]
    }
    fn play_only_serverbound() -> Vec<Registration> {
        vec![split::registration(Phase::Play, Direction::Serverbound)]
    }
    fn play_only_bidirectional() -> Vec<Registration> {
        vec![split::registration(Phase::Play, Direction::Bidirectional)]
    }
    let id = Id::parse("neoforge:split").unwrap();
    let channels = BTreeMap::from([(
        id.clone(),
        NetworkChannel {
            id,
            chosen_version: "1".into(),
        },
    )]);
    let play_setup = ModdedSetup {
        phases: BTreeMap::from([(ConnectionProtocol::Play, channels)]),
    }
    .encode()
    .unwrap();

    for (registrations, expected) in [
        (play_only_clientbound as fn() -> Vec<Registration>, SplitGrant::Clientbound),
        (play_only_serverbound as fn() -> Vec<Registration>, SplitGrant::Serverbound),
        (play_only_bidirectional as fn() -> Vec<Registration>, SplitGrant::Bidirectional),
    ] {
        let factory = CompatFactory {
            pack_sha256: [7; 32],
            registrations,
        };
        let mut bridge = factory.create([7; 32]).unwrap();
        assert_eq!(bridge.play_split_grant(), SplitGrant::None);
        bridge.receive("neoforge:register", &[0]).unwrap();
        assert_eq!(bridge.play_split_grant(), SplitGrant::None);
        bridge.receive("neoforge:network", &play_setup).unwrap();
        assert_eq!(bridge.split_grant(), SplitGrant::None);
        assert_eq!(bridge.play_split_grant(), expected);
        bridge.reset();
        assert_eq!(bridge.play_split_grant(), SplitGrant::None);

        let mut unselected = factory.create([7; 32]).unwrap();
        unselected.receive("neoforge:register", &[0]).unwrap();
        unselected.receive("neoforge:network", &[0]).unwrap();
        assert_eq!(unselected.play_split_grant(), SplitGrant::None);
    }
}

#[test]
fn companion_split_handler_round_trips_serverbound_play_originals() {
    let handler = super::CompatSplitHandler;
    let splitter = handler
        .play_splitter()
        .expect("serverbound play splitter installed");
    let mut original = vec![18u8];
    original.extend((0..40_000u32).map(|i| (i % 251) as u8));
    let parts = splitter.encode(&original).unwrap();
    assert!(parts.len() >= 2);
    assert!(parts.iter().all(|part| part.len() <= MAX_BODY));
    let mut reassembler = handler
        .play_reassembler()
        .expect("play reassembler installed");
    let mut restored = None;
    for part in &parts {
        assert!(restored.is_none(), "completes only on the last fragment");
        restored = reassembler.receive(part, 0).unwrap();
    }
    assert_eq!(restored, Some(original));
    assert!(!reassembler.pending());
    assert!(
        splitter.encode(&[18, 0]).is_err(),
        "an original that fits is never split"
    );
}

#[test]
fn split_registrations_for_matches_exact_installed_host_handlers() {
    use super::split_registrations_for;
    use horizon_neoforge_compat::{codec::Phase, negotiation::Direction, split};

    struct CustomHandler {
        cfg_in: bool,
        cfg_out: bool,
        play_in: bool,
        play_out: bool,
    }
    impl SplitHandler for CustomHandler {
        fn reassembler(&self) -> Option<Box<dyn Reassembly>> {
            self.cfg_in
                .then(|| super::CompatSplitHandler.reassembler().unwrap())
        }
        fn splitter(&self) -> Option<Box<dyn Splitting>> {
            self.cfg_out
                .then(|| super::CompatSplitHandler.splitter().unwrap())
        }
        fn play_reassembler(&self) -> Option<Box<dyn Reassembly>> {
            self.play_in
                .then(|| super::CompatSplitHandler.play_reassembler().unwrap())
        }
        fn play_splitter(&self) -> Option<Box<dyn Splitting>> {
            self.play_out
                .then(|| super::CompatSplitHandler.play_splitter().unwrap())
        }
    }

    let empty = CustomHandler {
        cfg_in: false,
        cfg_out: false,
        play_in: false,
        play_out: false,
    };
    assert!(split_registrations_for(&empty).is_empty());

    let cases = [
        (true, false, false, false, vec![(Phase::Configuration, Direction::Clientbound)]),
        (false, true, false, false, vec![(Phase::Configuration, Direction::Serverbound)]),
        (true, true, false, false, vec![(Phase::Configuration, Direction::Bidirectional)]),
        (false, false, true, false, vec![(Phase::Play, Direction::Clientbound)]),
        (false, false, false, true, vec![(Phase::Play, Direction::Serverbound)]),
        (false, false, true, true, vec![(Phase::Play, Direction::Bidirectional)]),
        (
            true,
            false,
            false,
            true,
            vec![
                (Phase::Configuration, Direction::Clientbound),
                (Phase::Play, Direction::Serverbound),
            ],
        ),
    ];
    for (cfg_in, cfg_out, play_in, play_out, expected) in cases {
        let handler = CustomHandler {
            cfg_in,
            cfg_out,
            play_in,
            play_out,
        };
        let regs = split_registrations_for(&handler);
        let actual: Vec<(Phase, Direction)> =
            regs.iter().map(|r| (r.phase, r.direction)).collect();
        assert_eq!(actual, expected);
        assert!(regs.iter().all(|r| {
            r.id.as_str() == split::CHANNEL && r.version == split::PROTOCOL_VERSION && r.optional
        }));
    }

    let full = split_registrations_for(&super::CompatSplitHandler);
    assert_eq!(
        full.iter().map(|r| (r.phase, r.direction)).collect::<Vec<_>>(),
        vec![
            (Phase::Configuration, Direction::Bidirectional),
            (Phase::Play, Direction::Bidirectional),
        ]
    );
}

#[test]
fn compat_bridge_split_grants_follow_loader_unregister_failure_and_announcements() {
    use horizon_neoforge_compat::{
        codec::{self, CommonRegister, CommonVersion, Id, Phase},
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
        negotiation::Registration,
    };
    use std::collections::{BTreeMap, BTreeSet};

    fn full_split_regs() -> Vec<Registration> {
        super::split_registrations_for(&super::CompatSplitHandler)
    }

    let split_id = Id::parse("neoforge:split").unwrap();
    let cfg_only_setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            BTreeMap::from([(
                split_id.clone(),
                NetworkChannel {
                    id: split_id.clone(),
                    chosen_version: "1".into(),
                },
            )]),
        )]),
    }
    .encode()
    .unwrap();

    let factory = CompatFactory {
        pack_sha256: [7; 32],
        registrations: full_split_regs,
    };
    let mut bridge = factory.create([7; 32]).unwrap();
    // Opening unregister before query does not prevent setup.
    bridge
        .receive(
            "minecraft:unregister",
            &codec::encode_dinnerbone(&BTreeSet::from([split_id.clone()])).unwrap(),
        )
        .unwrap();
    bridge
        .receive(
            "minecraft:register",
            &codec::encode_dinnerbone(&BTreeSet::from([split_id.clone()])).unwrap(),
        )
        .unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    assert_eq!(bridge.play_split_grant(), SplitGrant::None);
    bridge.receive("neoforge:register", &[0]).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    assert_eq!(bridge.play_split_grant(), SplitGrant::None);
    bridge.receive("neoforge:network", &cfg_only_setup).unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::Bidirectional);
    assert_eq!(bridge.play_split_grant(), SplitGrant::None);

    // c:register announcing play neoforge:split does not grant play split.
    bridge
        .receive("c:version", &CommonVersion { versions: vec![1] }.encode().unwrap())
        .unwrap();
    bridge
        .receive(
            "c:register",
            &CommonRegister {
                version: 1,
                phase: Phase::Play,
                channels: BTreeSet::from([split_id.clone()]),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    assert_eq!(bridge.play_split_grant(), SplitGrant::None);

    // Post-setup minecraft:unregister revokes config split and minecraft:register cannot revive it.
    bridge
        .receive(
            "minecraft:unregister",
            &codec::encode_dinnerbone(&BTreeSet::from([split_id.clone()])).unwrap(),
        )
        .unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);
    bridge
        .receive(
            "minecraft:register",
            &codec::encode_dinnerbone(&BTreeSet::from([split_id.clone()])).unwrap(),
        )
        .unwrap();
    assert_eq!(bridge.split_grant(), SplitGrant::None);

    // Raw neoforge:split into bridge.receive fails terminally.
    let mut raw_bridge = factory.create([7; 32]).unwrap();
    raw_bridge.receive("neoforge:register", &[0]).unwrap();
    raw_bridge.receive("neoforge:network", &cfg_only_setup).unwrap();
    assert_eq!(raw_bridge.split_grant(), SplitGrant::Bidirectional);
    assert!(raw_bridge.receive("neoforge:split", &[2, 1, 7]).is_err());
    assert_eq!(raw_bridge.split_grant(), SplitGrant::None);
    assert_eq!(raw_bridge.play_split_grant(), SplitGrant::None);

    // Production finish refusal clears all grants.
    let mut finish_bridge = factory.create([7; 32]).unwrap();
    finish_bridge.receive("neoforge:register", &[0]).unwrap();
    finish_bridge.receive("neoforge:network", &cfg_only_setup).unwrap();
    assert_eq!(finish_bridge.split_grant(), SplitGrant::Bidirectional);
    assert!(finish_bridge.finish().is_err());
    assert_eq!(finish_bridge.split_grant(), SplitGrant::None);
    assert_eq!(finish_bridge.play_split_grant(), SplitGrant::None);
}

/// GOAL.md step 3: a profile on the companion's test-play factory, with or
/// without the engine's unit-test-only play opt-in.
fn test_play_profile(play: bool) -> Profile {
    let profile = Profile::neoforge(
        "1.21.1",
        767,
        "21.1.248",
        [7; 32],
        vec![],
        Arc::new(super::TestPlayFactory {
            pack_sha256: [7; 32],
            split_direction: None,
            play_split_direction: None,
        }),
    )
    .unwrap();
    if play {
        profile.with_test_only_play()
    } else {
        profile
    }
}

/// Drive one epoch through the stock opening, negotiation and the first
/// `tasks` stock tasks, asserting each reply channel.
fn stock_epoch(endpoint: &mut Endpoint<'_>, count: usize) {
    stock_epoch_with(endpoint, count, &[]);
}
/// [`stock_epoch`] against a stock server that also registers `extra`.
fn stock_epoch_with(
    endpoint: &mut Endpoint<'_>,
    count: usize,
    extra: &[(
        horizon_neoforge_compat::modded::ConnectionProtocol,
        &str,
        Option<horizon_neoforge_compat::modded::Flow>,
    )],
) {
    use super::stock_script::*;
    let mut query = None;
    for (channel, body) in opening() {
        let replies = endpoint.receive(channel, &body).unwrap();
        if channel == QUERY {
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].channel, QUERY);
            query = Some(replies[0].body.clone());
        } else {
            assert!(replies.is_empty(), "{channel}");
        }
    }
    let (setup, listening) = setup_with(&query.unwrap(), extra).unwrap();
    let replies = endpoint.receive(SETUP, &setup).unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].channel, "minecraft:register");
    assert!(
        endpoint
            .receive("minecraft:register", &listening)
            .unwrap()
            .is_empty()
    );
    for (channel, body, reply) in tasks_list().into_iter().take(count) {
        let replies = endpoint.receive(channel, &body).unwrap();
        assert_eq!(replies.len(), 1, "{channel}");
        assert_eq!(replies[0].channel, reply, "{channel}");
    }
}
fn tasks_list() -> Vec<(&'static str, Vec<u8>, &'static str)> {
    super::stock_script::tasks()
}

#[test]
fn test_play_endpoint_finishes_after_every_stock_task() {
    let profile = test_play_profile(true);
    let mut endpoint = profile.begin().unwrap();
    stock_epoch(&mut endpoint, 4);
    assert_eq!(endpoint.finish(), Ok(()));
    // The finished epoch is spent: nothing more is received or finished on it.
    assert_eq!(endpoint.finish(), Err(Failure("failed_epoch")));
    assert!(endpoint.receive("c:version", &[1, 1]).is_err());
}

#[test]
fn test_play_bridge_without_the_engine_opt_in_keeps_the_latch() {
    let profile = test_play_profile(false);
    let mut endpoint = profile.begin().unwrap();
    stock_epoch(&mut endpoint, 4);
    assert_eq!(
        endpoint.finish(),
        Err(Failure("modded_play_boundary_not_implemented"))
    );
}

#[test]
fn test_play_refuses_until_every_stock_task_completed() {
    for done in 0..4 {
        let profile = test_play_profile(true);
        let mut endpoint = profile.begin().unwrap();
        stock_epoch(&mut endpoint, done);
        assert_eq!(
            endpoint.finish(),
            Err(Failure("compatibility_tasks_or_content_incomplete")),
            "after {done} tasks"
        );
    }
    // Before any negotiation, too.
    let profile = test_play_profile(true);
    let mut endpoint = profile.begin().unwrap();
    assert!(endpoint.finish().is_err());
}

#[test]
fn production_factory_never_finishes_even_with_the_engine_opt_in() {
    let profile = Profile::neoforge(
        "1.21.1",
        767,
        "21.1.248",
        [7; 32],
        vec![],
        Arc::new(CompatFactory {
            pack_sha256: [7; 32],
            registrations: Vec::new,
        }),
    )
    .unwrap()
    .with_test_only_play();
    let mut endpoint = profile.begin().unwrap();
    endpoint.receive("neoforge:register", &[0]).unwrap();
    endpoint.receive("neoforge:network", &[0]).unwrap();
    endpoint.receive("c:version", &[1, 1]).unwrap();
    assert_eq!(
        endpoint.finish(),
        Err(Failure("compatibility_tasks_or_content_incomplete"))
    );
    let bridge = CompatFactory {
        pack_sha256: [7; 32],
        registrations: Vec::new,
    }
    .create([7; 32]);
    assert!(bridge.unwrap().finish().is_err());
}

#[test]
fn test_play_factory_checks_inventory_and_starts_fresh_epochs() {
    let factory = super::TestPlayFactory {
        pack_sha256: [7; 32],
        split_direction: None,
        play_split_direction: None,
    };
    assert_eq!(
        factory.create([8; 32]).err(),
        Some(Failure("inventory_mismatch"))
    );
    let zero = super::TestPlayFactory {
        pack_sha256: [0; 32],
        split_direction: None,
        play_split_direction: None,
    };
    assert_eq!(
        zero.create([0; 32]).err(),
        Some(Failure("inventory_mismatch"))
    );
    let mut first = factory.create([7; 32]).unwrap();
    first.receive("neoforge:register", &[0]).unwrap();
    first.reset();
    assert!(first.finish().is_err());
    assert!(first.receive("neoforge:network", &[0]).is_err());
}

/// GOAL.md steps 4-5: a test-play profile on the companion's plug factory for
/// the throwaway `example_mod`, with its route and the mod's observations.
fn plug_profile(
    play: bool,
) -> (
    Profile,
    Arc<super::TestPlugRoute>,
    super::example_mod::Seen,
) {
    let route = Arc::new(super::TestPlugRoute::default());
    let seen = super::example_mod::Seen::default();
    let mod_seen = seen.clone();
    let profile = Profile::neoforge(
        "1.21.1",
        767,
        "21.1.248",
        [7; 32],
        vec![],
        Arc::new(super::TestPlugFactory {
            pack_sha256: [7; 32],
            plug: Box::new(move || super::example_mod::plug(&mod_seen)),
            route: route.clone(),
        }),
    )
    .unwrap();
    let profile = if play {
        profile.with_test_only_play()
    } else {
        profile
    };
    (profile.with_plug_route(route.clone()), route, seen)
}
const ECHO_ON_SERVER: &[(
    horizon_neoforge_compat::modded::ConnectionProtocol,
    &str,
    Option<horizon_neoforge_compat::modded::Flow>,
)] = &[(
    horizon_neoforge_compat::modded::ConnectionProtocol::Play,
    super::example_mod::ECHO,
    None,
)];

#[test]
fn plug_activates_only_after_the_test_finish_and_delivers_its_channel() {
    use super::example_mod::{ECHO, encode};
    let (profile, route, seen) = plug_profile(true);
    let mut endpoint = profile.begin().unwrap();
    stock_epoch_with(&mut endpoint, 4, ECHO_ON_SERVER);
    // Negotiated, but nothing is active (or owned) before the finish.
    assert!(!route.active() && !route.owns(ECHO));
    assert_eq!(endpoint.finish(), Ok(()));
    drop(endpoint); // Endpoint drop resets the bridge; the activation stays.
    assert!(route.active() && route.owns(ECHO));
    assert!(!route.owns("other_mod:echo") && !route.owns("minecraft:brand"));
    let replies = route.deliver(ECHO, &encode(1, "ping")).unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].channel, ECHO);
    assert_eq!(replies[0].body, encode(2, "pong:ping"));
    assert_eq!(*seen.lock().unwrap(), vec![encode(1, "ping")]);
    // A fresh epoch (reconfiguration) revokes the previous grants at once.
    let _next = profile.begin().unwrap();
    assert!(!route.active() && !route.owns(ECHO));
}

#[test]
fn plug_channel_the_server_did_not_select_is_refused_not_delivered() {
    use super::example_mod::{ECHO, encode};
    let (profile, route, seen) = plug_profile(true);
    let mut endpoint = profile.begin().unwrap();
    stock_epoch(&mut endpoint, 4); // stock server: no example_mod
    assert_eq!(endpoint.finish(), Ok(()));
    assert!(route.owns(ECHO), "registered, so never passed through");
    assert_eq!(
        route.deliver(ECHO, &encode(1, "ping")).err(),
        Some(Failure("plug_payload_refused"))
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn plug_never_activates_without_the_engine_opt_in_or_every_stock_task() {
    let (profile, route, _) = plug_profile(false);
    let mut endpoint = profile.begin().unwrap();
    stock_epoch_with(&mut endpoint, 4, ECHO_ON_SERVER);
    assert_eq!(
        endpoint.finish(),
        Err(Failure("modded_play_boundary_not_implemented"))
    );
    drop(endpoint);
    assert!(!route.active());
    for done in 0..4 {
        let (profile, route, _) = plug_profile(true);
        let mut endpoint = profile.begin().unwrap();
        stock_epoch_with(&mut endpoint, done, ECHO_ON_SERVER);
        assert!(endpoint.finish().is_err());
        drop(endpoint);
        assert!(!route.active(), "after {done} tasks");
    }
}

// Full-engine-only tests use actual Horizon dependencies. The standalone checker
// sets compat_isolated; no fake Horizon API is supplied in that test mode.
#[allow(unexpected_cfgs)]
mod actual_engine_transport {
    #[cfg(not(compat_isolated))]
    mod tests {
        use horizon_protocol::{
            PROTOCOL_VERSION,
            connection::Connection,
            packets::{Empty, configuration as cfg, handshake, login},
        };
        use crate::net::early_configuration::Profile;
        use std::sync::Arc;

        // Concrete split transport/actual decoder seam tests. These require the actual
        // companion dependency wired by check_full.py, not a substitute protocol model.
        fn split_test_configuration_pair() -> (Connection, Connection) {
            let (client, server) = horizon_protocol::connection::Pipe::pair();
            let mut client = Connection::local(client);
            let mut server = Connection::local(server);
            client.adapt(horizon_protocol::adapter::ServerVersion::V1_21_1);
            client.send(&handshake::Serverbound::Intention(handshake::Intention {
                protocol: PROTOCOL_VERSION,
                host: "localhost".into(),
                port: 25565,
                intent: handshake::LOGIN,
            }).encode()).unwrap();
            server.recv().unwrap();
            server.send(&[2]).unwrap();
            client.recv().unwrap();
            client.send(&login::Serverbound::LoginAcknowledged(Empty).encode()).unwrap();
            server.recv().unwrap();
            (client, server)
        }

        fn split_fragment(marker: u8, content: &[u8]) -> Vec<u8> {
            let mut w = horizon_protocol::buf::Writer::new();
            w.varint((content.len() + 1) as i32);
            w.bytes(&[marker]);
            w.bytes(content);
            w.data
        }

        fn reassemble_test_packet(packet: &[u8]) -> Vec<u8> {
            let mut transport = horizon_neoforge_compat::split::Reassembler::new();
            // Even the packet ID is incomplete until later fragments when multibyte.
            assert!(transport.receive(&split_fragment(1, &packet[..1]), 0).unwrap().is_none());
            transport.receive(&split_fragment(2, &packet[1..]), 1).unwrap().unwrap()
        }

        #[test]
        fn split_real_core_to_actual_decoder_and_loader() {
            use crate::neoforge_compat_bridge::CompatFactory;
            let (mut client, mut server) = split_test_configuration_pair();
            // Original protocol-767 packet: wire id + channel + query body. No frame.
            let packet = cfg::Clientbound::CustomPayload(cfg::CustomPayload {
                channel: "neoforge:register".into(),
                data: vec![0],
            }).encode();
            let original = reassemble_test_packet(&packet);
            // A queued socket packet MUST NOT be consumed while decoding the original.
            server.send(&[14, 0]).unwrap();
            let (id, body) = client.reader.decode_reassembled_configuration(original).unwrap();
            let cfg::Clientbound::CustomPayload(payload) = cfg::Clientbound::decode(id, &body).unwrap() else {
                panic!("expected reconstructed custom payload");
            };
            let profile = Profile::neoforge("1.21.1", 767, "21.1.248", [7; 32], vec![],
                Arc::new(CompatFactory { pack_sha256: [7; 32], registrations: Vec::new })).unwrap();
            let mut endpoint = profile.begin().unwrap();
            let replies = endpoint.receive(&payload.channel, &payload.data).unwrap();
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].channel, "neoforge:register");
            assert_eq!(replies[0].body, [0]); // still no split/flag inventory offer
            assert_eq!(client.recv().unwrap(), (15, vec![0]));
            assert!(endpoint.finish().is_err());
        }

        #[test]
        fn split_nonidentity_id_is_adapted_exactly_once() {
            let (mut client, _server) = split_test_configuration_pair();
            // Wire 14 is SelectKnownPacks; pinned 15 is SelectKnownPacks. Interpreting
            // the original with the pinned decoder, or adapting twice, gets this wrong.
            let packet = reassemble_test_packet(&[14, 0]);
            let (id, body) = client.reader.decode_reassembled_configuration(packet).unwrap();
            assert_eq!(id, 15);
            assert_eq!(cfg::Clientbound::decode(id, &body).unwrap(),
                cfg::Clientbound::SelectKnownPacks(cfg::SelectKnownPacks { packs: vec![] }));
        }

        #[test]
        fn split_bad_originals_terminally_close_reader() {
            let recursive = cfg::Clientbound::CustomPayload(cfg::CustomPayload {
                channel: "neoforge:split".into(), data: vec![2, 1, 1],
            }).encode();
            for original in [
                vec![], vec![0x80], vec![0xff, 0xff, 0xff, 0xff, 0x0f],
                vec![0x80, 0x02, 0], // unknown multibyte wire ID, not a native ID
                vec![4], // truncated KeepAlive
                vec![3], // FinishConfiguration must not advance the adapter
                recursive,
                vec![0; horizon_neoforge_compat::split::MAX_PACKET_BYTES + 1],
            ] {
                let (mut client, mut server) = split_test_configuration_pair();
                server.send(&[14, 0]).unwrap();
                assert!(client.reader.decode_reassembled_configuration(original).is_err());
                assert!(client.reader.decode_reassembled_configuration(vec![14, 0]).is_err());
                assert!(client.reader.buffered().is_err());
                assert!(client.recv().is_err(), "queued socket input cannot revive rejected epoch");
            }
            // A fresh connection is independent of all the rejected epochs.
            let (mut client, _server) = split_test_configuration_pair();
            assert!(client.reader.decode_reassembled_configuration(vec![14, 0]).is_ok());
        }

        #[test]
        fn split_requires_exact_adapter_and_both_config_phases() {
            use horizon_protocol::adapter::ServerVersion;
            for version in [None, Some(ServerVersion::V1_21_4), Some(ServerVersion::V1_21_1)] {
                let (pipe, _peer) = horizon_protocol::connection::Pipe::pair();
                let mut client = Connection::local(pipe);
                if let Some(version) = version { client.adapt(version); }
                // No handshake/login/config transition yet, even for the correct pin.
                assert!(client.reader.decode_reassembled_configuration(vec![14, 0]).is_err());
            }
            let (mut client, mut server) = split_test_configuration_pair();
            // Ordinary socket FinishConfiguration has already advanced the read phase.
            server.send(&[3]).unwrap();
            client.recv().unwrap();
            assert!(client.reader.decode_reassembled_configuration(vec![14, 0]).is_err());
            let (mut client, _server) = split_test_configuration_pair();
            // A write-side transition alone also invalidates the seam.
            client.send(&cfg::Serverbound::FinishConfiguration(Empty).encode()).unwrap();
            assert!(client.reader.decode_reassembled_configuration(vec![14, 0]).is_err());
        }

        #[test]
        fn split_partial_timeout_never_reaches_decoder() {
            use horizon_neoforge_compat::split::{Reassembler, MAX_ASSEMBLY_MILLIS};
            let (mut client, mut server) = split_test_configuration_pair();
            let mut transport = Reassembler::new();
            assert!(transport.receive(&split_fragment(1, &[14]), 0).unwrap().is_none());
            assert!(transport.check_deadline(MAX_ASSEMBLY_MILLIS).is_err());
            assert!(transport.receive(&split_fragment(2, &[0]), MAX_ASSEMBLY_MILLIS).is_err());
            // No original escaped: real socket decoder remains independent. Future host
            // wiring must disconnect/reset on transport failure, not continue like this.
            server.send(&[14, 0]).unwrap();
            assert_eq!(client.recv().unwrap(), (15, vec![0]));
        }
    }
}

// Real TCP/framing tests for the prepared outbound wire boundary. They deliberately
// bypass Loader split routing: that production route is still unavailable.
#[allow(unexpected_cfgs)]
mod actual_engine_outbound_transport {
    #[cfg(not(compat_isolated))]
    mod tests {
        use horizon_neoforge_compat::{
            modded::{ConnectionProtocol, Flow},
            split::{OutboundPacket, OutboundSplitter, Reassembler},
        };
        use horizon_protocol::{
            PROTOCOL_VERSION,
            connection::Connection,
            packets::{Empty, configuration as cfg, handshake, login},
        };
        use std::{net::{TcpListener, TcpStream}, time::Duration};

        fn configured_tcp() -> (Connection, Connection) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (peer, _) = listener.accept().unwrap();
            let mut client = Connection::from_stream(stream).unwrap();
            let mut server = Connection::from_stream(peer).unwrap();
            client.reader.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            server.reader.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            client.adapt(horizon_protocol::adapter::ServerVersion::V1_21_1);
            client.send(&handshake::Serverbound::Intention(handshake::Intention {
                protocol: PROTOCOL_VERSION,
                host: "localhost".into(),
                port: 25565,
                intent: handshake::LOGIN,
            }).encode()).unwrap();
            server.recv().unwrap();
            server.send(&[2]).unwrap();
            client.recv().unwrap();
            client.send(&login::Serverbound::LoginAcknowledged(Empty).encode()).unwrap();
            server.recv().unwrap();
            (client, server)
        }

        #[test]
        fn outbound_actual_preparation_split_tcp_compression_encryption_and_reassembly() {
            for compressed in [false, true] {
                for encrypted in [false, true] {
                    let (mut client, mut server) = configured_tcp();
                    if compressed {
                        client.set_compression(64);
                        server.set_compression(64);
                    }
                    if encrypted {
                        client.enable_encryption(&[19; 16]);
                        server.enable_encryption(&[19; 16]);
                    }
                    let packet = cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                        channel: "fixture:opaque".into(),
                        data: (0..2_000).map(|i| (i % 251) as u8).collect(),
                    });
                    let pinned = packet.try_encode().unwrap();
                    let wire = client.writer.prepare_serverbound_configuration(&pinned).unwrap();
                    assert_eq!(wire, pinned); // actual protocol-767 custom payload id is 2
                    let splitter = OutboundSplitter::new(
                        Flow::Serverbound, ConnectionProtocol::Configuration, 128).unwrap();
                    let OutboundPacket::Split(bodies) = splitter.encode(&wire).unwrap() else {
                        panic!("fixture must exercise actual fragmentation");
                    };
                    let count = bodies.len();
                    assert!(count > 2);
                    for body in bodies {
                        // The registered split envelope uses the actual directional codec.
                        // At the exact pin custom_payload is wire id 2, unchanged from pinned.
                        // Frame prepared wire bytes DIRECTLY, never through send()/Session again.
                        let envelope = cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                            channel: "neoforge:split".into(), data: body,
                        }).try_encode().unwrap();
                        assert_eq!(envelope[0], 2);
                        let contents = client.writer.contents(&envelope).unwrap();
                        client.writer.send_contents(&contents).unwrap();
                    }
                    let mut receiver = Reassembler::new();
                    let mut original = None;
                    for index in 0..count {
                        let (id, body) = server.recv().unwrap();
                        let cfg::Serverbound::CustomPayload(payload) =
                            cfg::Serverbound::decode(id, &body).unwrap() else {
                                panic!("expected the actual split envelope");
                            };
                        assert_eq!(payload.channel, "neoforge:split");
                        let result = receiver.receive(&payload.data, index as u64).unwrap();
                        if index + 1 == count { original = result; }
                        else { assert!(result.is_none()); }
                    }
                    let original = original.unwrap();
                    assert_eq!(original, wire);
                    assert_eq!(cfg::Serverbound::decode(2, &original[1..]).unwrap(), packet);
                    // A subsequent ordinary original still crosses the adapter exactly once.
                    let keepalive = cfg::Serverbound::KeepAlive(cfg::KeepAlive { id: 41 });
                    client.send(&keepalive.try_encode().unwrap()).unwrap();
                    let (id, body) = server.recv().unwrap();
                    assert_eq!(cfg::Serverbound::decode(id, &body).unwrap(), keepalive);
                }
            }
        }

        #[test]
        fn outbound_actual_loader_reply_unsplit_tcp_and_finish_still_refuses() {
            let (mut client, mut server) = configured_tcp();
            let profile = super::super::profile();
            let mut endpoint = profile.begin().unwrap();
            let replies = endpoint.receive("neoforge:register", &[0]).unwrap();
            assert_eq!(replies.len(), 1);
            assert_eq!(replies[0].body, [0]); // no invented split or flag authority
            let splitter = OutboundSplitter::new(
                Flow::Serverbound, ConnectionProtocol::Configuration, 128).unwrap();
            for reply in replies {
                let packet = cfg::Serverbound::CustomPayload(cfg::CustomPayload {
                    channel: reply.channel, data: reply.body,
                });
                let pinned = packet.try_encode().unwrap();
                let wire = client.writer.prepare_serverbound_configuration(&pinned).unwrap();
                let OutboundPacket::Unsplit(original) = splitter.encode(&wire).unwrap() else {
                    panic!("small actual loader reply must not acquire a split marker");
                };
                assert_eq!(original.as_ptr(), wire.as_ptr());
                let contents = client.writer.contents(original).unwrap();
                client.writer.send_contents(&contents).unwrap();
                let (id, body) = server.recv().unwrap();
                assert_eq!(cfg::Serverbound::decode(id, &body).unwrap(), packet);
            }
            assert!(endpoint.finish().is_err());
            assert!(endpoint.receive("neoforge:network", &[0]).is_err());
        }
    }
}

#[test]
fn launcher_profile_bridge_builds_production_profile_preserving_finish_refusal_and_transfer_policy() {
    use horizon_neoforge_compat::{
        codec::Id,
        launcher::{LaunchProfile, ReconnectPolicy, ServerTarget, TransferPolicy},
        task_order::TaskOrderDeadlines,
    };
    let launch = LaunchProfile::new(
        "1.21.1",
        767,
        "21.1.248",
        [0x33; 32],
        vec![Id::parse("demo:sync").unwrap()],
    )
    .unwrap();
    // Default opt-outs: split disabled, transfer refused.
    assert_eq!(
        super::build_engine_profile(&launch, Vec::new, Some(Arc::new(super::CompatSplitHandler)))
            .err(),
        Some(Failure("split_opt_in_mismatch"))
    );
    let engine = super::build_engine_profile(&launch, Vec::new, None).unwrap();
    assert_eq!(engine.pack_sha256(), [0x33; 32]);
    assert!(engine.adapters().contains("demo:sync"));
    assert_eq!(
        engine.task_timeout(),
        Some(std::time::Duration::from_millis(15_000))
    );
    assert_eq!(engine.reconnect_max_attempts(), 5);
    assert_eq!(
        engine.allows_transfer("hub.example", 25566, 0),
        Err(Failure("transfer_profile_reselection_required"))
    );
    let mut endpoint = engine.begin().unwrap();
    endpoint.receive("neoforge:register", &[0]).unwrap();
    endpoint.receive("neoforge:network", &[0]).unwrap();
    assert_eq!(
        endpoint.finish(),
        Err(Failure("compatibility_tasks_or_content_incomplete"))
    );

    // Custom task timeout and zero-retry reconnect policy propagate cleanly.
    let custom = launch
        .clone()
        .with_deadlines(TaskOrderDeadlines {
            epoch_lifetime_ms: 10_000,
            task_timeout_ms: 2_000,
        })
        .unwrap()
        .with_reconnect_policy(ReconnectPolicy::new(0).unwrap())
        .unwrap();
    let engine_custom = super::build_engine_profile(&custom, Vec::new, None).unwrap();
    assert_eq!(
        engine_custom.task_timeout(),
        Some(std::time::Duration::from_millis(2_000))
    );
    assert_eq!(engine_custom.reconnect_max_attempts(), 0);

    // Explicit allowlist and hop cap propagate cleanly.
    let hub = ServerTarget::new("hub.example", 25566).unwrap();
    let with_transfer = launch
        .with_transfer_policy(TransferPolicy::RetainExactProfile {
            allowed_targets: std::collections::BTreeSet::from([hub]),
            max_hops: 2,
        })
        .unwrap();
    let engine_t = super::build_engine_profile(&with_transfer, Vec::new, None).unwrap();
    assert!(engine_t.allows_transfer("HUB.EXAMPLE", 25566, 0).is_ok());
    assert_eq!(
        engine_t.allows_transfer("other.example", 25566, 0),
        Err(Failure("unattested_transfer_target"))
    );
    assert_eq!(
        engine_t.allows_transfer("hub.example", 25566, 2),
        Err(Failure("transfer_hop_limit"))
    );
}

#[test]
fn launcher_profile_bridge_test_play_profile_finishes_stock_epoch_and_enforces_transfer_policy() {
    use horizon_neoforge_compat::{
        launcher::{LaunchProfile, ReconnectPolicy, ServerTarget, TransferPolicy},
        task_order::TaskOrderDeadlines,
    };
    let hub = ServerTarget::new("hub.example", 25566).unwrap();
    let launch = LaunchProfile::new("1.21.1", 767, "21.1.248", [0x55; 32], vec![])
        .unwrap()
        .with_transfer_policy(TransferPolicy::RetainExactProfile {
            allowed_targets: std::collections::BTreeSet::from([hub]),
            max_hops: 2,
        })
        .unwrap()
        .with_split_opt_in(true);
    assert_eq!(
        super::build_test_play_engine_profile(&launch, None).err(),
        Some(Failure("split_opt_in_mismatch"))
    );
    let profile =
        super::build_test_play_engine_profile(&launch, Some(Arc::new(super::CompatSplitHandler)))
            .unwrap();
    assert_eq!(
        profile.task_timeout(),
        Some(std::time::Duration::from_millis(15_000))
    );
    assert_eq!(profile.reconnect_max_attempts(), 5);
    assert!(profile.allows_transfer("hub.example", 25566, 0).is_ok());
    assert_eq!(
        profile.allows_transfer("hub.example", 25566, 2),
        Err(Failure("transfer_hop_limit"))
    );
    assert_eq!(
        profile.allows_transfer("evil.example", 25566, 0),
        Err(Failure("unattested_transfer_target"))
    );
    let mut endpoint = profile.begin().unwrap();
    stock_epoch(&mut endpoint, 4);
    assert_eq!(endpoint.finish(), Ok(()));

    let custom = launch
        .with_deadlines(TaskOrderDeadlines {
            epoch_lifetime_ms: 10_000,
            task_timeout_ms: 2_500,
        })
        .unwrap()
        .with_reconnect_policy(ReconnectPolicy::new(0).unwrap())
        .unwrap();
    let custom_profile =
        super::build_test_play_engine_profile(&custom, Some(Arc::new(super::CompatSplitHandler)))
            .unwrap();
    assert_eq!(
        custom_profile.task_timeout(),
        Some(std::time::Duration::from_millis(2_500))
    );
    assert_eq!(custom_profile.reconnect_max_attempts(), 0);
}

#[allow(unexpected_cfgs)]
mod actual_engine_launcher {
    #[cfg(not(compat_isolated))]
    mod tests {
        use crate::net::{
            Event,
            launcher_runtime::{LaunchConfig, ManagedEvent, ManagedSession},
        };
        use horizon_neoforge_compat::launcher::LaunchProfile;
        use horizon_protocol::{
            connection::Connection,
            packets::{Empty, configuration as cfg, handshake, login, play},
            text::Language,
        };
        use std::{
            net::TcpListener,
            path::PathBuf,
            sync::Arc,
            time::{Duration, Instant},
        };

        struct TempRes {
            root: PathBuf,
            data: Arc<horizon_world::item_defaults::ItemData>,
        }
        impl TempRes {
            fn new(tag: &str) -> Self {
                use horizon_world::native_load_context::DataLoadOrigin;
                let root = std::env::temp_dir()
                    .join(format!("horizon-bridge-launcher-{tag}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&root);
                std::fs::create_dir_all(&root).unwrap();
                std::fs::write(root.join("items.json"), "{}").unwrap();
                let data =
                    crate::test_resources::item_data(&root, DataLoadOrigin::ClientPreload).unwrap();
                Self { root, data }
            }
        }
        impl Drop for TempRes {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }

        fn wire_login_finished_v1_21_1(uuid: u128, name: &str) -> Vec<u8> {
            let mut w = horizon_protocol::buf::Writer::new();
            w.varint(horizon_protocol::ids::login::clientbound::LOGIN_FINISHED);
            w.uuid(uuid);
            w.string(name);
            w.varint(0);
            w.bool(false);
            w.data
        }

        fn wire_cfg(packet: &cfg::Clientbound) -> Vec<u8> {
            let body = packet.encode();
            let mut r = horizon_protocol::buf::Reader::new(&body);
            let id = r.varint().unwrap();
            let mapped = horizon_protocol::adapter::ServerVersion::V1_21_1
                .clientbound_id_down(horizon_protocol::State::Configuration, id)
                .unwrap();
            let mut w = horizon_protocol::buf::Writer::new();
            w.varint(mapped);
            w.bytes(r.rest());
            w.data
        }

        fn wire_play(packet: &play::Clientbound) -> Vec<u8> {
            let body = packet.encode();
            let mut r = horizon_protocol::buf::Reader::new(&body);
            let id = r.varint().unwrap();
            let mapped = horizon_protocol::adapter::ServerVersion::V1_21_1
                .clientbound_id_down(horizon_protocol::State::Play, id)
                .unwrap();
            let mut w = horizon_protocol::buf::Writer::new();
            w.varint(mapped);
            w.bytes(r.rest());
            w.data
        }

        fn accept(listener: &TcpListener) -> Connection {
            let (stream, _) = listener.accept().unwrap();
            let conn = Connection::from_stream(stream).unwrap();
            conn.reader
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            conn
        }

        fn do_login(
            peer: &mut Connection,
            expected_intent: i32,
            cookie_key: Option<&str>,
        ) -> Option<Vec<u8>> {
            let (id, bytes) = peer.recv().unwrap();
            let handshake::Serverbound::Intention(intent) =
                handshake::Serverbound::decode(id, &bytes).unwrap()
            else {
                panic!("expected handshake intention");
            };
            assert_eq!(intent.protocol, 767);
            assert_eq!(intent.intent, expected_intent);
            let (id, bytes) = peer.recv().unwrap();
            assert!(matches!(
                login::Serverbound::decode(id, &bytes).unwrap(),
                login::Serverbound::Hello(_)
            ));
            let mut cookie = None;
            if let Some(key) = cookie_key {
                peer.send(
                    &login::Clientbound::CookieRequest(login::CookieRequest { key: key.into() })
                        .encode(),
                )
                .unwrap();
                let (id, bytes) = peer.recv().unwrap();
                let login::Serverbound::CookieResponse(resp) =
                    login::Serverbound::decode(id, &bytes).unwrap()
                else {
                    panic!("expected cookie response");
                };
                assert_eq!(resp.key, key);
                cookie = resp.payload;
            }
            peer.send(&wire_login_finished_v1_21_1(7, "BridgeTest"))
                .unwrap();
            let (id, bytes) = peer.recv().unwrap();
            assert!(matches!(
                login::Serverbound::decode(id, &bytes).unwrap(),
                login::Serverbound::LoginAcknowledged(_)
            ));
            let (id, bytes) = peer.recv().unwrap();
            assert_eq!(
                id,
                horizon_protocol::ids::configuration::serverbound::CLIENT_INFORMATION
            );
            assert!(!bytes.is_empty());
            cookie
        }

        fn run_stock_configuration(peer: &mut Connection) {
            use super::super::super::stock_script::*;
            for (channel, body) in opening() {
                peer.send(&wire_cfg(&cfg::Clientbound::CustomPayload(
                    cfg::CustomPayload {
                        channel: channel.into(),
                        data: body,
                    },
                )))
                .unwrap();
            }
            let (id, bytes) = peer.recv().unwrap();
            let cfg::Serverbound::CustomPayload(query) =
                cfg::Serverbound::decode(id, &bytes).unwrap()
            else {
                panic!("expected neoforge:register query");
            };
            assert_eq!(query.channel, QUERY);
            let (setup, listening) = setup_with(&query.data, &[]).unwrap();
            peer.send(&wire_cfg(&cfg::Clientbound::CustomPayload(
                cfg::CustomPayload {
                    channel: SETUP.into(),
                    data: setup,
                },
            )))
            .unwrap();
            let (id, bytes) = peer.recv().unwrap();
            let cfg::Serverbound::CustomPayload(reg) =
                cfg::Serverbound::decode(id, &bytes).unwrap()
            else {
                panic!("expected minecraft:register reply");
            };
            assert_eq!(reg.channel, "minecraft:register");
            peer.send(&wire_cfg(&cfg::Clientbound::CustomPayload(
                cfg::CustomPayload {
                    channel: "minecraft:register".into(),
                    data: listening,
                },
            )))
            .unwrap();
            for (channel, body, reply_channel) in tasks() {
                peer.send(&wire_cfg(&cfg::Clientbound::CustomPayload(
                    cfg::CustomPayload {
                        channel: channel.into(),
                        data: body,
                    },
                )))
                .unwrap();
                let (id, bytes) = peer.recv().unwrap();
                let cfg::Serverbound::CustomPayload(reply) =
                    cfg::Serverbound::decode(id, &bytes).unwrap()
                else {
                    panic!("expected task reply on {reply_channel}");
                };
                assert_eq!(reply.channel, reply_channel);
            }
            peer.send(&wire_cfg(&cfg::Clientbound::FinishConfiguration(Empty)))
                .unwrap();
            let (id, bytes) = peer.recv().unwrap();
            assert!(matches!(
                cfg::Serverbound::decode(id, &bytes).unwrap(),
                cfg::Serverbound::FinishConfiguration(_)
            ));
        }

        fn poll_until<F>(managed: &mut ManagedSession, mut pred: F) -> Vec<ManagedEvent>
        where
            F: FnMut(&ManagedEvent) -> bool,
        {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut out = Vec::new();
            while Instant::now() < deadline {
                for ev in managed.poll(Instant::now()) {
                    let hit = pred(&ev);
                    out.push(ev);
                    if hit {
                        return out;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("timed out waiting for ManagedEvent");
        }

        #[test]
        fn launcher_bridge_kv_production_profile_refuses_finish_without_play_or_retry() {
            let res = TempRes::new("prod");
            let kv = concat!(
                "minecraft=1.21.1\n",
                "protocol=767\n",
                "neoforge=21.1.248\n",
                "pack_sha256=3333333333333333333333333333333333333333333333333333333333333333\n",
                "transfer_policy=refuse\n",
                "split_opt_in=false\n",
            );
            let launch = LaunchProfile::parse_kv(kv).unwrap();
            let profile =
                super::super::super::build_engine_profile(&launch, Vec::new, None).unwrap();
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let mut peer = accept(&listener);
                do_login(&mut peer, handshake::LOGIN, None);
                peer.send(&wire_cfg(&cfg::Clientbound::CustomPayload(
                    cfg::CustomPayload {
                        channel: "neoforge:register".into(),
                        data: vec![0],
                    },
                )))
                .unwrap();
                let (id, bytes) = peer.recv().unwrap();
                let cfg::Serverbound::CustomPayload(reply) =
                    cfg::Serverbound::decode(id, &bytes).unwrap()
                else {
                    panic!("expected register reply");
                };
                assert_eq!(reply.channel, "neoforge:register");
                peer.send(&wire_cfg(&cfg::Clientbound::FinishConfiguration(Empty)))
                    .unwrap();
                assert!(peer.recv().is_err(), "production profile must not ack finish");
            });
            let mut managed = ManagedSession::launch(
                LaunchConfig::new(
                    format!("127.0.0.1:{port}"),
                    "BridgeTest",
                    cfg::ClientInformation::new(8),
                    Arc::new(Language::new()),
                    res.data.clone(),
                    profile,
                )
                .unwrap(),
            )
            .unwrap();
            let events = poll_until(&mut managed, |ev| matches!(ev, ManagedEvent::Ended { .. }));
            assert!(!events.iter().any(|ev| matches!(
                ev,
                ManagedEvent::SessionEvent(Event::Joined { .. })
            )));
            assert!(events.iter().any(|ev| matches!(
                ev,
                ManagedEvent::Ended { reason, .. }
                    if reason.contains("compatibility_tasks_or_content_incomplete")
            )));
            assert!(managed.pending_retry().is_none());
            managed.close();
            server.join().unwrap();
        }

        #[test]
        fn launcher_bridge_kv_test_play_profile_survives_reconfiguration_transfer_and_reconnect() {
            let res = TempRes::new("test-play");
            let listener_a = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port_a = listener_a.local_addr().unwrap().port();
            let listener_b = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port_b = listener_b.local_addr().unwrap().port();
            let kv = format!(
                "minecraft=1.21.1\n\
                 protocol=767\n\
                 neoforge=21.1.248\n\
                 pack_sha256=5555555555555555555555555555555555555555555555555555555555555555\n\
                 transfer_policy=retain\n\
                 transfer_max_hops=2\n\
                 transfer_target=127.0.0.1:{port_b}\n\
                 split_opt_in=true\n"
            );
            let launch = LaunchProfile::parse_kv(&kv).unwrap();
            let profile = super::super::super::build_test_play_engine_profile(
                &launch,
                Some(Arc::new(super::super::super::CompatSplitHandler)),
            )
            .unwrap();

            let server_a = std::thread::spawn(move || {
                let mut peer = accept(&listener_a);
                do_login(&mut peer, handshake::LOGIN, None);
                run_stock_configuration(&mut peer);
                // Reconfigure once.
                peer.send(&wire_play(&play::Clientbound::StartConfiguration(Empty)))
                    .unwrap();
                let (id, bytes) = peer.recv().unwrap();
                let ack_wire_id = horizon_protocol::adapter::ServerVersion::V1_21_1
                    .serverbound_id(
                        horizon_protocol::State::Play,
                        horizon_protocol::ids::play::serverbound::CONFIGURATION_ACKNOWLEDGED,
                    )
                    .unwrap();
                assert_eq!(id, ack_wire_id);
                assert!(bytes.is_empty());
                run_stock_configuration(&mut peer);
                // Store cookie and transfer to allowlisted server B.
                peer.send(&wire_play(&play::Clientbound::StoreCookie(
                    cfg::StoreCookie {
                        key: "proxy:state".into(),
                        payload: vec![1, 3, 5, 7],
                    },
                )))
                .unwrap();
                peer.send(&wire_play(&play::Clientbound::Transfer(cfg::Transfer {
                    host: "127.0.0.1".into(),
                    port: i32::from(port_b),
                })))
                .unwrap();
                std::thread::sleep(Duration::from_millis(50));
            });

            let server_b = std::thread::spawn(move || {
                // Accept transfer with cookie.
                let mut peer = accept(&listener_b);
                let cookie = do_login(&mut peer, handshake::TRANSFER, Some("proxy:state"));
                assert_eq!(cookie, Some(vec![1, 3, 5, 7]));
                run_stock_configuration(&mut peer);
                peer.send(&wire_play(&play::Clientbound::Disconnect(
                    cfg::Disconnect {
                        reason: horizon_protocol::text::translatable(
                            "multiplayer.disconnect.server_shutdown",
                            &[],
                        ),
                    },
                )))
                .unwrap();
                drop(peer);
                // Accept reconnect with LOGIN and wiped cookies.
                let mut peer = accept(&listener_b);
                let cookie = do_login(&mut peer, handshake::LOGIN, Some("proxy:state"));
                assert_eq!(cookie, None);
                run_stock_configuration(&mut peer);
                std::thread::sleep(Duration::from_millis(50));
            });

            let mut managed = ManagedSession::launch(
                LaunchConfig::new(
                    format!("127.0.0.1:{port_a}"),
                    "BridgeTest",
                    cfg::ClientInformation::new(8),
                    Arc::new(Language::new()),
                    res.data.clone(),
                    profile.clone(),
                )
                .unwrap(),
            )
            .unwrap();
            let ev1 = poll_until(&mut managed, |ev| {
                matches!(ev, ManagedEvent::Transferred { .. })
            });
            assert!(ev1.iter().any(|ev| matches!(
                ev,
                ManagedEvent::SessionEvent(Event::Reconfigured(_))
            )));
            let ev2 = poll_until(&mut managed, |ev| {
                matches!(ev, ManagedEvent::Reconnecting { .. })
            });
            let retry_at = ev2
                .iter()
                .find_map(|ev| match ev {
                    ManagedEvent::Reconnecting { attempt: 1, at, .. } => Some(*at),
                    _ => None,
                })
                .unwrap();
            assert!(matches!(
                managed.poll_reconnect(retry_at),
                Some(ManagedEvent::Reconnected { attempt: 1, .. })
            ));
            poll_until(&mut managed, |ev| {
                matches!(ev, ManagedEvent::SessionEvent(Event::Joined { .. }))
            });
            assert!(managed.profile().matches_identity(&profile));
            managed.close();
            server_a.join().unwrap();
            server_b.join().unwrap();
        }

        #[test]
        fn launcher_bridge_kv_enforces_task_timeout_and_zero_reconnect_budget() {
            // Sub-case A: task_timeout_ms fires well before epoch_lifetime_ms on a
            // stalled configuration epoch parsed from KV text.
            let res_a = TempRes::new("task-timeout");
            let kv_a = concat!(
                "minecraft=1.21.1\n",
                "protocol=767\n",
                "neoforge=21.1.248\n",
                "pack_sha256=3333333333333333333333333333333333333333333333333333333333333333\n",
                "transfer_policy=refuse\n",
                "reconnect_max_attempts=5\n",
                "epoch_lifetime_ms=5000\n",
                "task_timeout_ms=200\n",
                "split_opt_in=false\n",
            );
            let launch_a = LaunchProfile::parse_kv(kv_a).unwrap();
            let profile_a =
                super::super::super::build_engine_profile(&launch_a, Vec::new, None).unwrap();
            let listener_a = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port_a = listener_a.local_addr().unwrap().port();
            let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
            let server_a = std::thread::spawn(move || {
                let mut peer = accept(&listener_a);
                do_login(&mut peer, handshake::LOGIN, None);
                let _ = done_rx.recv_timeout(Duration::from_secs(3));
            });
            let mut managed_a = ManagedSession::launch(
                LaunchConfig::new(
                    format!("127.0.0.1:{port_a}"),
                    "BridgeTest",
                    cfg::ClientInformation::new(8),
                    Arc::new(Language::new()),
                    res_a.data.clone(),
                    profile_a,
                )
                .unwrap(),
            )
            .unwrap();
            let events_a = poll_until(&mut managed_a, |ev| matches!(ev, ManagedEvent::Ended { .. }));
            assert!(events_a.iter().any(|ev| matches!(
                ev,
                ManagedEvent::Ended { reason, .. }
                    if reason.contains("configuration_task_timeout")
            )));
            assert!(managed_a.pending_retry().is_none());
            managed_a.close();
            let _ = done_tx.send(());
            server_a.join().unwrap();

            // Sub-case B: reconnect_max_attempts=0 suppresses automatic retries
            // even if a caller sets with_auto_reconnect(true).
            let res_b = TempRes::new("zero-reconnect");
            let kv_b = concat!(
                "minecraft=1.21.1\n",
                "protocol=767\n",
                "neoforge=21.1.248\n",
                "pack_sha256=5555555555555555555555555555555555555555555555555555555555555555\n",
                "transfer_policy=refuse\n",
                "reconnect_max_attempts=0\n",
                "split_opt_in=true\n",
            );
            let launch_b = LaunchProfile::parse_kv(kv_b).unwrap();
            let profile_b = super::super::super::build_test_play_engine_profile(
                &launch_b,
                Some(Arc::new(super::super::super::CompatSplitHandler)),
            )
            .unwrap();
            let listener_b = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port_b = listener_b.local_addr().unwrap().port();
            let server_b = std::thread::spawn(move || {
                let mut peer = accept(&listener_b);
                do_login(&mut peer, handshake::LOGIN, None);
                run_stock_configuration(&mut peer);
                peer.send(&wire_play(&play::Clientbound::Disconnect(
                    cfg::Disconnect {
                        reason: horizon_protocol::text::translatable(
                            "multiplayer.disconnect.server_shutdown",
                            &[],
                        ),
                    },
                )))
                .unwrap();
                std::thread::sleep(Duration::from_millis(50));
            });
            let cfg_b = LaunchConfig::new(
                format!("127.0.0.1:{port_b}"),
                "BridgeTest",
                cfg::ClientInformation::new(8),
                Arc::new(Language::new()),
                res_b.data.clone(),
                profile_b,
            )
            .unwrap();
            assert!(!cfg_b.auto_reconnect);
            let mut managed_b = ManagedSession::launch(cfg_b.with_auto_reconnect(true)).unwrap();
            let events_b = poll_until(&mut managed_b, |ev| matches!(ev, ManagedEvent::Ended { .. }));
            assert!(!events_b
                .iter()
                .any(|ev| matches!(ev, ManagedEvent::Reconnecting { .. })));
            assert!(managed_b.pending_retry().is_none());
            managed_b.close();
            server_b.join().unwrap();
        }
    }
}

#[test]
fn baseline_stock_factory_completes_real_tasks_and_keeps_production_finish_refusal() {
    use super::{
        BaselineObservation, BaselineObserver, BaselineStockFactory, stock_script,
    };
    use horizon_neoforge_compat::{
        codec::{CommonRegister, CommonVersion, Id, Phase},
        config_files::{ConfigFilePayload, NEOFORGE_SERVER_CONFIG, NeoForgeServerConfigCapabilities},
        data_maps::{BuiltinDataMapCapabilities, KnownRegistryDataMapsPayload},
        extensible_enums::test_profile::stock_inventory,
        feature_flags::FeatureFlagData,
        modded::{ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel},
        task_order::TaskOrderDeadlines,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;

    let observer: BaselineObserver = Arc::new(Mutex::new(None));
    let pack = [0x42; 32];
    let factory = Arc::new(BaselineStockFactory::new(
        pack,
        stock_inventory(),
        NeoForgeServerConfigCapabilities::default(),
        BuiltinDataMapCapabilities::new(),
        "horizon-neoforge-21.1.248-baseline",
        TaskOrderDeadlines::default(),
        BTreeSet::new(),
        (None, None),
        observer.clone(),
    ));
    let profile = Profile::neoforge("1.21.1", 767, "21.1.248", pack, vec![], factory).unwrap();
    let mut endpoint = profile.begin().unwrap();

    let query_replies = endpoint.receive(stock_script::QUERY, &[0]).unwrap();
    assert_eq!(query_replies.len(), 1);
    let _client_query = ModdedQuery::decode(&query_replies[0].body).unwrap();

    let mut cfg_channels = BTreeMap::new();
    for name in [
        "neoforge:config_file",
        "neoforge:known_registry_data_maps",
        "neoforge:known_registry_data_maps_reply",
        "neoforge:extensible_enum_data",
        "neoforge:extensible_enum_ack",
        "neoforge:feature_flags",
        "neoforge:feature_flags_ack",
    ] {
        let id = Id::parse(name).unwrap();
        cfg_channels.insert(
            id.clone(),
            NetworkChannel {
                id,
                chosen_version: "1".into(),
            },
        );
    }
    let mut phases = BTreeMap::new();
    phases.insert(ConnectionProtocol::Configuration, cfg_channels);
    let setup = ModdedSetup { phases }.encode().unwrap();
    let _ = endpoint.receive(stock_script::SETUP, &setup).unwrap();

    let v_reply = endpoint
        .receive("c:version", &CommonVersion { versions: vec![1] }.encode().unwrap())
        .unwrap();
    assert_eq!(v_reply[0].channel, "c:version");

    let r_reply = endpoint
        .receive(
            "c:register",
            &CommonRegister {
                version: 1,
                phase: Phase::Play,
                channels: BTreeSet::new(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    assert_eq!(r_reply[0].channel, "c:register");

    let cfg_body = ConfigFilePayload {
        file_name: NEOFORGE_SERVER_CONFIG.into(),
        contents: b"fullBoundingBoxLadders = false\nremoveErroringEntities = false\n".to_vec(),
    }
    .encode()
    .unwrap();
    assert!(endpoint.receive("neoforge:config_file", &cfg_body).unwrap().is_empty());

    let mut dm = KnownRegistryDataMapsPayload::default();
    dm.data_maps
        .entry(Id::parse("minecraft:item").unwrap())
        .or_default()
        .insert(Id::parse("neoforge:compostables").unwrap(), false);
    let dm_reply = endpoint
        .receive("neoforge:known_registry_data_maps", &dm.encode().unwrap())
        .unwrap();
    assert_eq!(dm_reply[0].channel, "neoforge:known_registry_data_maps_reply");

    let enum_body = horizon_neoforge_compat::extensible_enums::ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    let enum_reply = endpoint.receive(stock_script::ENUM_DATA, &enum_body).unwrap();
    assert_eq!(enum_reply[0].channel, stock_script::ENUM_ACK);

    let flag_body = FeatureFlagData {
        modded_flags: BTreeSet::new(),
    }
    .encode()
    .unwrap();
    let flag_reply = endpoint.receive(stock_script::FLAG_DATA, &flag_body).unwrap();
    assert_eq!(flag_reply[0].channel, stock_script::FLAG_ACK);

    // Production finish refusal MUST stay intact even after all stock tasks complete.
    assert!(endpoint.finish().is_err());

    let obs: BaselineObservation = observer.lock().unwrap().clone().expect("observation recorded");
    assert!(obs.task_graph_ok);
    assert_eq!(obs.config_applied_files, vec![NEOFORGE_SERVER_CONFIG.to_owned()]);
    assert_eq!(obs.completed_tasks.len(), 6);
    assert!(obs.error.is_none());
}

#[test]
fn baseline_stock_factory_refuses_unenforced_config_setting() {
    use super::{BaselineObserver, BaselineStockFactory, stock_script};
    use horizon_neoforge_compat::{
        codec::Id,
        config_files::{ConfigFilePayload, NEOFORGE_SERVER_CONFIG, NeoForgeServerConfigCapabilities},
        data_maps::BuiltinDataMapCapabilities,
        extensible_enums::test_profile::stock_inventory,
        modded::{ConnectionProtocol, ModdedSetup, NetworkChannel},
        task_order::TaskOrderDeadlines,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;

    let observer: BaselineObserver = Arc::new(Mutex::new(None));
    let pack = [0x43; 32];
    let factory = Arc::new(BaselineStockFactory::new(
        pack,
        stock_inventory(),
        NeoForgeServerConfigCapabilities::default(),
        BuiltinDataMapCapabilities::new(),
        "horizon-neoforge-21.1.248-baseline",
        TaskOrderDeadlines::default(),
        BTreeSet::new(),
        (None, None),
        observer.clone(),
    ));
    let profile = Profile::neoforge("1.21.1", 767, "21.1.248", pack, vec![], factory).unwrap();
    let mut endpoint = profile.begin().unwrap();
    endpoint.receive(stock_script::QUERY, &[0]).unwrap();
    let mut phases = BTreeMap::new();
    let mut cfg_map = BTreeMap::new();
    let cfg_id = Id::parse("neoforge:config_file").unwrap();
    cfg_map.insert(
        cfg_id.clone(),
        NetworkChannel {
            id: cfg_id,
            chosen_version: "1".into(),
        },
    );
    phases.insert(ConnectionProtocol::Configuration, cfg_map);
    endpoint
        .receive(stock_script::SETUP, &ModdedSetup { phases }.encode().unwrap())
        .unwrap();
    let bad_cfg = ConfigFilePayload {
        file_name: NEOFORGE_SERVER_CONFIG.into(),
        contents: b"fullBoundingBoxLadders = true\n".to_vec(),
    }
    .encode()
    .unwrap();
    assert!(endpoint.receive("neoforge:config_file", &bad_cfg).is_err());
    let obs = observer.lock().unwrap().clone().expect("observation recorded");
    assert!(!obs.task_graph_ok);
    assert!(obs.error.is_some());
}

#[test]
fn baseline_fixture_production_profile_offers_mod_channel_and_keeps_finish_refusal() {
    use super::{
        BaselineObservation, BaselineObserver, build_baseline_engine_profile_with_registrations,
        example_mod, stock_script,
    };
    use horizon_neoforge_compat::{
        config_files::{ConfigFilePayload, NEOFORGE_SERVER_CONFIG, NeoForgeServerConfigCapabilities},
        data_maps::{BuiltinDataMapCapabilities, KnownRegistryDataMapsPayload},
        extensible_enums::test_profile::stock_inventory,
        feature_flags::FeatureFlagData,
        launcher::LaunchProfile,
        modded::ModdedQuery,
    };
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    let seen: example_mod::Seen = Arc::new(Mutex::new(Vec::new()));
    let observer: BaselineObserver = Arc::new(Mutex::new(None));
    let launch = LaunchProfile::parse_kv(concat!(
        "minecraft=1.21.1\n",
        "protocol=767\n",
        "neoforge=21.1.248\n",
        "pack_sha256=4444444444444444444444444444444444444444444444444444444444444444\n",
        "transfer_policy=refuse\n",
        "split_opt_in=false\n",
    ))
    .unwrap();
    let profile = build_baseline_engine_profile_with_registrations(
        &launch,
        stock_inventory(),
        NeoForgeServerConfigCapabilities::default(),
        BuiltinDataMapCapabilities::new(),
        "horizon-neoforge-21.1.248-baseline",
        BTreeSet::new(),
        example_mod::plug(&seen).registrations(),
        None,
        observer.clone(),
    )
    .unwrap();
    let mut endpoint = profile.begin().unwrap();
    let q = endpoint.receive(stock_script::QUERY, &[0]).unwrap();
    let offered = ModdedQuery::decode(&q[0].body).unwrap();
    let play_channels = offered
        .phases
        .get(&horizon_neoforge_compat::modded::ConnectionProtocol::Play)
        .expect("play channels offered");
    assert!(
        play_channels.contains_key(&horizon_neoforge_compat::codec::Id::parse(example_mod::ECHO).unwrap()),
        "production fixture profile offers example_mod:echo"
    );

    let (setup, _) = stock_script::setup_with(&q[0].body, ECHO_ON_SERVER).unwrap();
    endpoint.receive(stock_script::SETUP, &setup).unwrap();
    let cfg_body = ConfigFilePayload {
        file_name: NEOFORGE_SERVER_CONFIG.into(),
        contents: b"removeErroringBlockEntities = false\n".to_vec(),
    }
    .encode()
    .unwrap();
    endpoint.receive("neoforge:config_file", &cfg_body).unwrap();
    let mut dm = KnownRegistryDataMapsPayload::default();
    dm.data_maps
        .entry(horizon_neoforge_compat::codec::Id::parse("minecraft:item").unwrap())
        .or_default()
        .insert(
            horizon_neoforge_compat::codec::Id::parse("neoforge:compostables").unwrap(),
            false,
        );
    endpoint
        .receive("neoforge:known_registry_data_maps", &dm.encode().unwrap())
        .unwrap();
    let enum_body = horizon_neoforge_compat::extensible_enums::ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    endpoint.receive(stock_script::ENUM_DATA, &enum_body).unwrap();
    let flag_body = FeatureFlagData {
        modded_flags: BTreeSet::new(),
    }
    .encode()
    .unwrap();
    endpoint.receive(stock_script::FLAG_DATA, &flag_body).unwrap();

    // Step 29 proven finish gate: build_baseline_engine_profile_with_registrations
    // opts into verified_play_gate, so completing all 4 stock tasks succeeds.
    assert_eq!(endpoint.finish(), Ok(()));
    let obs: BaselineObservation = observer.lock().unwrap().clone().expect("observation recorded");
    assert!(obs.task_graph_ok);
    assert_eq!(obs.config_applied_files, vec![NEOFORGE_SERVER_CONFIG.to_owned()]);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn baseline_fixture_live_test_profile_completes_real_tasks_and_activates_plug_on_commit() {
    use super::{
        BaselineObservation, BaselineObserver, TestPlugRoute,
        build_baseline_fixture_live_test_profile, example_mod, stock_script,
    };
    use horizon_neoforge_compat::{
        config_files::{ConfigFilePayload, NEOFORGE_SERVER_CONFIG},
        data_maps::KnownRegistryDataMapsPayload,
        extensible_enums::test_profile::stock_inventory,
        feature_flags::FeatureFlagData,
        launcher::LaunchProfile,
    };
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    let seen: example_mod::Seen = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = seen.clone();
    let route = Arc::new(TestPlugRoute::default());
    let observer: BaselineObserver = Arc::new(Mutex::new(None));
    let launch = LaunchProfile::parse_kv(concat!(
        "minecraft=1.21.1\n",
        "protocol=767\n",
        "neoforge=21.1.248\n",
        "pack_sha256=4545454545454545454545454545454545454545454545454545454545454545\n",
        "transfer_policy=refuse\n",
        "split_opt_in=false\n",
    ))
    .unwrap();
    let profile = build_baseline_fixture_live_test_profile(
        &launch,
        None,
        Box::new(move || example_mod::plug(&seen_cb)),
        route.clone(),
        observer.clone(),
    )
    .unwrap();
    let mut endpoint = profile.begin().unwrap();
    let q = endpoint.receive(stock_script::QUERY, &[0]).unwrap();
    let (setup, _) = stock_script::setup_with(&q[0].body, ECHO_ON_SERVER).unwrap();
    endpoint.receive(stock_script::SETUP, &setup).unwrap();
    let cfg_body = ConfigFilePayload {
        file_name: NEOFORGE_SERVER_CONFIG.into(),
        contents: b"removeErroringBlockEntities = false\n".to_vec(),
    }
    .encode()
    .unwrap();
    endpoint.receive("neoforge:config_file", &cfg_body).unwrap();
    let mut dm = KnownRegistryDataMapsPayload::default();
    dm.data_maps
        .entry(horizon_neoforge_compat::codec::Id::parse("minecraft:item").unwrap())
        .or_default()
        .insert(
            horizon_neoforge_compat::codec::Id::parse("neoforge:compostables").unwrap(),
            false,
        );
    endpoint
        .receive("neoforge:known_registry_data_maps", &dm.encode().unwrap())
        .unwrap();
    let enum_body = horizon_neoforge_compat::extensible_enums::ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap();
    endpoint.receive(stock_script::ENUM_DATA, &enum_body).unwrap();
    let flag_body = FeatureFlagData {
        modded_flags: BTreeSet::new(),
    }
    .encode()
    .unwrap();
    endpoint.receive(stock_script::FLAG_DATA, &flag_body).unwrap();

    assert!(!route.active());
    assert_eq!(endpoint.finish(), Ok(()));
    drop(endpoint);
    assert!(route.active() && route.owns(example_mod::ECHO));
    let replies = route
        .deliver(example_mod::ECHO, &example_mod::encode(1, "ping"))
        .unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].channel, example_mod::ECHO);
    assert_eq!(replies[0].body, example_mod::encode(2, "pong:ping"));
    assert_eq!(*seen.lock().unwrap(), vec![example_mod::encode(1, "ping")]);

    let obs: BaselineObservation = observer.lock().unwrap().clone().expect("observation recorded");
    assert!(obs.task_graph_ok);
    assert_eq!(obs.config_applied_files, vec![NEOFORGE_SERVER_CONFIG.to_owned()]);
    assert_eq!(obs.completed_tasks.len(), 4);

    // Next epoch revokes prior activation immediately.
    let _next = profile.begin().unwrap();
    assert!(!route.active());
    assert_eq!(route.activations(), 1);
}

#[test]
fn plug_route_clear_if_token_only_revokes_matching_activation() {
    let (profile, route, _seen) = plug_profile(true);
    assert_eq!(route.activations(), 0);

    let mut ep1 = profile.begin().unwrap();
    stock_epoch_with(&mut ep1, 4, ECHO_ON_SERVER);
    assert_eq!(ep1.finish(), Ok(()));
    let tok1 = ep1.committed_plug_token().expect("epoch 1 token");
    drop(ep1);
    assert!(route.active());
    assert_eq!(route.activations(), 1);

    let mut ep2 = profile.begin().unwrap();
    assert!(!route.active());
    stock_epoch_with(&mut ep2, 4, ECHO_ON_SERVER);
    assert_eq!(ep2.finish(), Ok(()));
    let tok2 = ep2.committed_plug_token().expect("epoch 2 token");
    drop(ep2);
    assert_ne!(tok1, tok2);
    assert!(route.active());
    assert_eq!(route.activations(), 2);

    // A stale teardown from epoch 1 must not clear epoch 2's active plug.
    PlugRoute::clear_if_token(route.as_ref(), tok1);
    assert!(route.active() && route.owns(super::example_mod::ECHO));

    // Matching teardown for epoch 2 clears the route while keeping activations.
    PlugRoute::clear_if_token(route.as_ref(), tok2);
    assert!(!route.active());
    assert_eq!(route.activations(), 2);
}
