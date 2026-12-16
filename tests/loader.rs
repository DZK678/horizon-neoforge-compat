use horizon_neoforge_compat::{
    codec::{self, Id, Phase},
    loader::Loader,
    modded::*,
    negotiation::{Direction, Registration, State},
    Error, Result,
};
use std::collections::BTreeMap;
fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}
fn loader() -> Loader {
    Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap()
}
fn empty(b: &[u8]) -> Result<()> {
    if b.is_empty() {
        Ok(())
    } else {
        Err(Error::Invalid("empty"))
    }
}
fn configure(l: &mut Loader) {
    assert_eq!(l.receive(QUERY_CHANNEL, &[0]).unwrap()[0].body, [0]);
    let out = l.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert_eq!(out[0].channel, id("minecraft:register"));
    let ids = codec::decode_dinnerbone(&out[0].body).unwrap();
    assert!(ids.contains(&id(QUERY_CHANNEL)));
    assert!(!ids.iter().any(|id| id.as_str().starts_with("horizon:")));
}
#[test]
fn empty_setup_can_negotiate_but_never_join() {
    let mut l = loader();
    configure(&mut l);
    assert_eq!(l.state(), State::Configuring);
    assert_eq!(l.receive("c:version", &[1, 1]).unwrap()[0].body, [1, 1]);
    l.receive("c:register", &[1, 4, b'p', b'l', b'a', b'y', 0])
        .unwrap();
    assert!(l.finish_configuration().is_err());
    assert_eq!(l.state(), State::Failed);
}
#[test]
fn no_setup_without_query() {
    let mut l = loader();
    assert!(l.receive(SETUP_CHANNEL, &[0]).is_err());
    assert!(l.receive(QUERY_CHANNEL, &[0]).is_err());
}
#[test]
fn nonempty_server_query_refused() {
    let mut l = loader();
    assert!(l.receive(QUERY_CHANNEL, &[1, 4, 0]).is_err());
    assert_eq!(l.state(), State::Failed);
}
#[test]
fn dinnerbone_cannot_grant_authority() {
    let mut l = loader();
    l.receive("minecraft:register", b"demo:task\0").unwrap();
    configure(&mut l);
    assert!(l.receive("demo:task", &[]).is_err());
    assert!(l.peer_dinnerbone().is_empty());
}
#[test]
fn setup_failure_and_unknown_tasks_terminal() {
    for channel in [
        FAILURE_CHANNEL,
        "neoforge:extensible_enum_data",
        "demo:unknown",
    ] {
        let mut l = loader();
        configure(&mut l);
        assert!(l.receive(channel, &[0]).is_err());
        assert_eq!(l.state(), State::Failed);
    }
}
#[test]
fn wire_offer_direction_version_and_callback_are_real() {
    let registration = Registration {
        phase: Phase::Configuration,
        id: id("demo:task"),
        version: "7".into(),
        direction: Direction::Clientbound,
        optional: false,
        max_body: 0,
        receive: Some(empty),
        validate_send: None,
    };
    let mut l = Loader::new("1.21.1", 767, "21.1.248", vec![registration]).unwrap();
    let out = l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let query = ModdedQuery::decode(&out[0].body).unwrap();
    let component = &query.phases[&ConnectionProtocol::Configuration][&id("demo:task")];
    assert_eq!(component.flow, Some(Flow::Clientbound));
    assert_eq!(component.version, "7");
    assert!(!component.optional);
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            BTreeMap::from([(
                id("demo:task"),
                NetworkChannel {
                    id: id("demo:task"),
                    chosen_version: "7".into(),
                },
            )]),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    assert!(l.receive("demo:task", &[]).unwrap().is_empty());
    assert!(l.receive("demo:task", &[0]).is_err());
    assert!(l.accepted().is_empty());
}
#[test]
fn invalid_phase_setup_is_not_silently_ignored() {
    let mut l = loader();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert!(l.receive(SETUP_CHANNEL, &[1, 2, 0]).is_err());
}
#[test]
fn repeated_and_malformed_messages_poison() {
    for bytes in [&[][..], &[0, 0], &[1, 4]] {
        let mut l = loader();
        assert!(l.receive(QUERY_CHANNEL, bytes).is_err());
        assert_eq!(l.state(), State::Failed);
    }
    let mut l = loader();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert!(l.receive(QUERY_CHANNEL, &[0]).is_err());
}
#[test]
fn epoch_budget_limits_repeated_announcements() {
    let mut l = loader();
    for _ in 0..8192 {
        l.receive("minecraft:register", &[]).unwrap();
    }
    assert!(l.receive("minecraft:register", &[]).is_err());
}
#[test]
fn baseline_and_close_are_strict() {
    assert!(Loader::new("1.21.1", 767, "21.1.249", vec![]).is_err());
    let mut l = loader();
    configure(&mut l);
    l.close();
    assert!(l.receive(QUERY_CHANNEL, &[0]).is_err());
}

#[test]
fn decoded_setup_failure_is_terminal_and_retains_only_untrusted_data() {
    // Literal independently specified map + unnamed network NBT string.
    let bytes = b"\x01\x08demo:bad\x08\x00\x03bad";
    for after_setup in [false, true] {
        let mut l = loader();
        if after_setup {
            configure(&mut l);
            l.receive("minecraft:register", b"demo:announced\0")
                .unwrap();
        }
        assert_eq!(l.receive(FAILURE_CHANNEL, bytes), Err(Error::SetupFailed));
        assert_eq!(l.state(), State::Failed);
        assert!(l.accepted().is_empty());
        assert!(l.peer_dinnerbone().is_empty());
        assert!(l.peer_common().is_empty());
        let diagnostic = l.setup_failure().unwrap();
        assert_eq!(diagnostic.original_body(), bytes);
        assert!(diagnostic.reasons().contains_key(&id("demo:bad")));
        assert!(l.receive(QUERY_CHANNEL, &[0]).is_err());
        assert!(l.receive(SETUP_CHANNEL, &[0]).is_err());
        assert!(l.finish_configuration().is_err());
        assert!(l.setup_failure().is_some());
        l.close();
        assert!(l.setup_failure().is_none());
        assert!(loader().setup_failure().is_none());
    }
    let mut l = loader();
    assert_eq!(l.receive(FAILURE_CHANNEL, &[0]), Err(Error::SetupFailed));
    assert!(l.setup_failure().unwrap().reasons().is_empty());
    assert_eq!(l.state(), State::Failed);
}

#[test]
fn malformed_failure_never_exposes_partial_reasons_or_retries() {
    let valid = b"\x01\x08demo:bad\x08\x00\x03bad";
    for end in 0..valid.len() {
        let mut l = loader();
        configure(&mut l);
        assert!(l.receive(FAILURE_CHANNEL, &valid[..end]).is_err());
        assert!(l.setup_failure().is_none());
        assert_eq!(l.state(), State::Failed);
        assert!(l.receive(FAILURE_CHANNEL, valid).is_err());
        assert!(l.setup_failure().is_none());
    }
    let mut partial = valid.to_vec();
    partial[0] = 2;
    // Complete first reason followed by truncated second ID.
    partial.extend([3, b'x']);
    let mut l = loader();
    assert!(l.receive(FAILURE_CHANNEL, &partial).is_err());
    assert!(l.setup_failure().is_none());
    assert_eq!(l.state(), State::Failed);
}

#[test]
fn setup_failure_revokes_previously_accepted_handler_grants() {
    let mut l = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![Registration {
            phase: Phase::Configuration,
            id: id("demo:task"),
            version: "1".into(),
            direction: Direction::Clientbound,
            optional: false,
            max_body: 0,
            receive: Some(empty),
            validate_send: None,
        }],
    )
    .unwrap();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            BTreeMap::from([(
                id("demo:task"),
                NetworkChannel {
                    id: id("demo:task"),
                    chosen_version: "1".into(),
                },
            )]),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    assert_eq!(l.accepted().len(), 1);
    assert_eq!(l.receive(FAILURE_CHANNEL, &[0]), Err(Error::SetupFailed));
    assert!(l.accepted().is_empty());
    assert!(l.receive("demo:task", &[]).is_err());
}

#[test]
fn production_finish_revokes_grants_and_announcements_before_returning_error() {
    let mut l = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![Registration {
            phase: Phase::Configuration,
            id: id("demo:task"),
            version: "1".into(),
            direction: Direction::Clientbound,
            optional: false,
            max_body: 0,
            receive: Some(empty),
            validate_send: None,
        }],
    )
    .unwrap();
    l.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            BTreeMap::from([(
                id("demo:task"),
                NetworkChannel {
                    id: id("demo:task"),
                    chosen_version: "1".into(),
                },
            )]),
        )]),
    };
    l.receive(SETUP_CHANNEL, &setup.encode().unwrap()).unwrap();
    l.receive("minecraft:register", b"demo:announced\0")
        .unwrap();
    l.receive("c:version", &[1, 1]).unwrap();
    l.receive("c:register", &[1, 4, b'p', b'l', b'a', b'y', 0])
        .unwrap();
    assert_eq!(l.accepted().len(), 1);
    assert!(!l.peer_dinnerbone().is_empty());
    for _ in 0..2 {
        assert_eq!(
            l.finish_configuration(),
            Err(Error::UnsupportedTask(
                "configuration completion/play".into()
            ))
        );
        assert_eq!(l.state(), State::Failed);
        assert!(l.accepted().is_empty());
        assert!(l.peer_dinnerbone().is_empty());
        assert!(l.peer_common().is_empty());
        assert!(l.receive("demo:task", &[]).is_err());
        assert!(l.receive(QUERY_CHANNEL, &[0]).is_err());
    }
}

#[test]
fn split_grant_comes_only_from_selected_setup_per_phase_and_direction() {
    use horizon_neoforge_compat::{
        codec::CommonRegister,
        split::{self, SplitGrant},
    };
    use std::collections::BTreeSet;

    let split_id = id(split::CHANNEL);
    let dinner =
        |names: &[&str]| codec::encode_dinnerbone(&names.iter().map(|n| id(n)).collect()).unwrap();
    let make_setup = |cfg: bool, play: bool| {
        let mut phases = BTreeMap::new();
        if cfg {
            phases.insert(
                ConnectionProtocol::Configuration,
                BTreeMap::from([(
                    split_id.clone(),
                    NetworkChannel {
                        id: split_id.clone(),
                        chosen_version: "1".into(),
                    },
                )]),
            );
        }
        if play {
            phases.insert(
                ConnectionProtocol::Play,
                BTreeMap::from([(
                    split_id.clone(),
                    NetworkChannel {
                        id: split_id.clone(),
                        chosen_version: "1".into(),
                    },
                )]),
            );
        }
        ModdedSetup { phases }.encode().unwrap()
    };

    // Default empty loader grants nothing in either phase.
    let mut empty_loader = loader();
    assert_eq!(
        empty_loader.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(empty_loader.split_grant(Phase::Play), SplitGrant::None);
    configure(&mut empty_loader);
    assert_eq!(
        empty_loader.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(empty_loader.split_grant(Phase::Play), SplitGrant::None);

    // Offered in both phases, unselected in setup: announcements alone grant nothing.
    let mut unselected = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Bidirectional),
            split::registration(Phase::Play, Direction::Bidirectional),
        ],
    )
    .unwrap();
    assert_eq!(
        unselected.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(unselected.split_grant(Phase::Play), SplitGrant::None);
    unselected
        .receive("minecraft:register", &dinner(&[split::CHANNEL]))
        .unwrap();
    unselected.receive(QUERY_CHANNEL, &[0]).unwrap();
    assert_eq!(
        unselected.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(unselected.split_grant(Phase::Play), SplitGrant::None);
    unselected
        .receive(SETUP_CHANNEL, &make_setup(false, false))
        .unwrap();
    unselected.receive("c:version", &[1, 1]).unwrap();
    unselected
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
    assert_eq!(
        unselected.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(unselected.split_grant(Phase::Play), SplitGrant::None);

    // Opening unregister before query does not block subsequent setup;
    // asymmetric directions stay strictly isolated by phase.
    let mut asymmetric = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Clientbound),
            split::registration(Phase::Play, Direction::Serverbound),
        ],
    )
    .unwrap();
    asymmetric
        .receive("minecraft:unregister", &dinner(&[split::CHANNEL]))
        .unwrap();
    asymmetric.receive(QUERY_CHANNEL, &[0]).unwrap();
    asymmetric
        .receive(SETUP_CHANNEL, &make_setup(true, false))
        .unwrap();
    assert_eq!(
        asymmetric.split_grant(Phase::Configuration),
        SplitGrant::Clientbound
    );
    assert_eq!(asymmetric.split_grant(Phase::Play), SplitGrant::None);

    // Play-only selection grants only Play, never Configuration.
    let mut play_only = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Bidirectional),
            split::registration(Phase::Play, Direction::Serverbound),
        ],
    )
    .unwrap();
    play_only.receive(QUERY_CHANNEL, &[0]).unwrap();
    play_only
        .receive(SETUP_CHANNEL, &make_setup(false, true))
        .unwrap();
    assert_eq!(
        play_only.split_grant(Phase::Configuration),
        SplitGrant::None
    );
    assert_eq!(play_only.split_grant(Phase::Play), SplitGrant::Serverbound);

    // Post-setup minecraft:unregister revokes configuration split, and a later
    // minecraft:register never revives it; play grant remains separate until failure/close.
    let mut both = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Clientbound),
            split::registration(Phase::Play, Direction::Serverbound),
        ],
    )
    .unwrap();
    both.receive(QUERY_CHANNEL, &[0]).unwrap();
    both.receive(SETUP_CHANNEL, &make_setup(true, true))
        .unwrap();
    assert_eq!(
        both.split_grant(Phase::Configuration),
        SplitGrant::Clientbound
    );
    assert_eq!(both.split_grant(Phase::Play), SplitGrant::Serverbound);
    both.receive("minecraft:unregister", &dinner(&[split::CHANNEL]))
        .unwrap();
    assert_eq!(both.split_grant(Phase::Configuration), SplitGrant::None);
    assert_eq!(both.split_grant(Phase::Play), SplitGrant::Serverbound);
    both.receive("minecraft:register", &dinner(&[split::CHANNEL]))
        .unwrap();
    assert_eq!(both.split_grant(Phase::Configuration), SplitGrant::None);

    // Setup failure, receive error, production finish refusal, and close all clear grants.
    for terminal in ["setup_failed", "receive_err", "finish", "close"] {
        let mut l = Loader::new(
            "1.21.1",
            767,
            "21.1.248",
            vec![
                split::registration(Phase::Configuration, Direction::Bidirectional),
                split::registration(Phase::Play, Direction::Bidirectional),
            ],
        )
        .unwrap();
        l.receive(QUERY_CHANNEL, &[0]).unwrap();
        l.receive(SETUP_CHANNEL, &make_setup(true, true)).unwrap();
        assert_eq!(
            l.split_grant(Phase::Configuration),
            SplitGrant::Bidirectional
        );
        assert_eq!(l.split_grant(Phase::Play), SplitGrant::Bidirectional);
        match terminal {
            "setup_failed" => {
                assert_eq!(l.receive(FAILURE_CHANNEL, &[0]), Err(Error::SetupFailed));
            }
            "receive_err" => {
                assert!(l.receive("demo:unknown", &[]).is_err());
            }
            "finish" => {
                assert!(l.finish_configuration().is_err());
            }
            _ => l.close(),
        }
        assert_eq!(l.split_grant(Phase::Configuration), SplitGrant::None);
        assert_eq!(l.split_grant(Phase::Play), SplitGrant::None);
    }
}

#[test]
fn loader_refuses_raw_split_payload_even_when_negotiated() {
    use horizon_neoforge_compat::split::{self, SplitGrant};

    let split_id = id(split::CHANNEL);
    let mut loader = Loader::new(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Bidirectional),
            split::registration(Phase::Play, Direction::Bidirectional),
        ],
    )
    .unwrap();
    loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([
            (
                ConnectionProtocol::Configuration,
                BTreeMap::from([(
                    split_id.clone(),
                    NetworkChannel {
                        id: split_id.clone(),
                        chosen_version: "1".into(),
                    },
                )]),
            ),
            (
                ConnectionProtocol::Play,
                BTreeMap::from([(
                    split_id.clone(),
                    NetworkChannel {
                        id: split_id,
                        chosen_version: "1".into(),
                    },
                )]),
            ),
        ]),
    };
    loader
        .receive(SETUP_CHANNEL, &setup.encode().unwrap())
        .unwrap();
    assert_eq!(
        loader.split_grant(Phase::Configuration),
        SplitGrant::Bidirectional
    );
    assert_eq!(loader.split_grant(Phase::Play), SplitGrant::Bidirectional);
    assert_eq!(
        loader.receive(split::CHANNEL, &[2, 1, 7]),
        Err(Error::State(
            "raw neoforge:split payload belongs to the transport owner, not loader dispatch",
        ))
    );
    assert_eq!(loader.state(), State::Failed);
    assert_eq!(loader.split_grant(Phase::Configuration), SplitGrant::None);
    assert_eq!(loader.split_grant(Phase::Play), SplitGrant::None);
}

#[cfg(feature = "test-profile")]
#[test]
fn test_profile_finish_expires_configuration_split_grant_and_retains_play_grant() {
    use horizon_neoforge_compat::{
        codec::CommonVersion,
        extensible_enums::{self, test_profile::stock_inventory, ExtensibleEnumData},
        feature_flags::{self, test_profile::stock_modded_flags, FeatureFlagData},
        split::{self, SplitGrant},
    };

    let split_id = id(split::CHANNEL);
    let mut loader = Loader::new_test_profile_stock_configuration(
        "1.21.1",
        767,
        "21.1.248",
        vec![
            split::registration(Phase::Configuration, Direction::Bidirectional),
            split::registration(Phase::Play, Direction::Clientbound),
        ],
    )
    .unwrap();
    loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    let mut cfg_channels = BTreeMap::new();
    for name in [
        split::CHANNEL,
        extensible_enums::DATA_CHANNEL,
        extensible_enums::ACK_CHANNEL,
        feature_flags::DATA_CHANNEL,
        feature_flags::ACK_CHANNEL,
    ] {
        let cid = id(name);
        cfg_channels.insert(
            cid.clone(),
            NetworkChannel {
                id: cid,
                chosen_version: "1".into(),
            },
        );
    }
    let setup = ModdedSetup {
        phases: BTreeMap::from([
            (ConnectionProtocol::Configuration, cfg_channels),
            (
                ConnectionProtocol::Play,
                BTreeMap::from([(
                    split_id.clone(),
                    NetworkChannel {
                        id: split_id,
                        chosen_version: "1".into(),
                    },
                )]),
            ),
        ]),
    };
    loader
        .receive(SETUP_CHANNEL, &setup.encode().unwrap())
        .unwrap();
    loader
        .receive(
            "c:version",
            &CommonVersion { versions: vec![1] }.encode().unwrap(),
        )
        .unwrap();
    loader
        .receive(
            "c:register",
            &codec::CommonRegister {
                version: 1,
                phase: Phase::Play,
                channels: Default::default(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    loader
        .receive(
            extensible_enums::DATA_CHANNEL,
            &ExtensibleEnumData {
                entries: stock_inventory(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    loader
        .receive(
            feature_flags::DATA_CHANNEL,
            &FeatureFlagData {
                modded_flags: stock_modded_flags(),
            }
            .encode()
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        loader.split_grant(Phase::Configuration),
        SplitGrant::Bidirectional
    );
    assert_eq!(loader.split_grant(Phase::Play), SplitGrant::Clientbound);
    loader.finish_test_profile_configuration().unwrap();
    assert_eq!(loader.state(), State::Play);
    assert_eq!(loader.split_grant(Phase::Configuration), SplitGrant::None);
    assert_eq!(loader.split_grant(Phase::Play), SplitGrant::Clientbound);
}
