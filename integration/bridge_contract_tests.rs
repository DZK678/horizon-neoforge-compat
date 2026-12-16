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
