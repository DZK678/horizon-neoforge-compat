use horizon_neoforge_compat::{
    codec::{self, Id, Phase},
    extensible_enums::*,
    loader::Loader,
    modded::*,
    negotiation::{Direction, State},
};
use std::collections::BTreeMap;

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}
fn entry(check: NetworkCheck, data: Option<ExtensionData>) -> EnumEntry {
    EnumEntry {
        network_check: check,
        data,
    }
}
fn ext(vanilla: u32, total: u32, names: &[&str]) -> ExtensionData {
    ExtensionData {
        vanilla_count: vanilla,
        total_count: total,
        entries: names.iter().map(|name| (*name).to_owned()).collect(),
    }
}
fn inventory(items: &[(&str, EnumEntry)]) -> BTreeMap<String, EnumEntry> {
    items
        .iter()
        .map(|(name, entry)| ((*name).to_owned(), entry.clone()))
        .collect()
}
fn loader() -> Loader {
    Loader::new_with_extensible_enums("1.21.1", 767, "21.1.248", vec![], BTreeMap::new()).unwrap()
}
fn setup(names: &[&str]) -> Vec<u8> {
    ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            names
                .iter()
                .map(|name| {
                    (
                        id(name),
                        NetworkChannel {
                            id: id(name),
                            chosen_version: "1".into(),
                        },
                    )
                })
                .collect(),
        )]),
    }
    .encode()
    .unwrap()
}
fn configure(endpoint: &mut Loader) {
    endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    endpoint
        .receive(SETUP_CHANNEL, &setup(&[DATA_CHANNEL, ACK_CHANNEL]))
        .unwrap();
}

#[test]
fn opt_in_offers_exact_real_handler_directions() {
    let mut endpoint = loader();
    let out = endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    let query = ModdedQuery::decode(&out[0].body).unwrap();
    let channels = &query.phases[&ConnectionProtocol::Configuration];
    assert_eq!(channels.len(), 2);
    for (name, flow) in [
        (DATA_CHANNEL, Flow::Clientbound),
        (ACK_CHANNEL, Flow::Serverbound),
    ] {
        assert_eq!(channels[&id(name)].flow, Some(flow));
        assert_eq!(channels[&id(name)].version, "1");
        assert!(channels[&id(name)].optional);
    }
}

#[test]
fn no_default_inventory_or_advertisement() {
    let mut endpoint = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    assert_eq!(endpoint.receive(QUERY_CHANNEL, &[0]).unwrap()[0].body, [0]);
    endpoint.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
    assert!(!endpoint.extensible_enums_checked());
    assert!(!endpoint.feature_flags_checked());
}

#[test]
fn only_selected_inbound_is_announced() {
    let mut endpoint = loader();
    endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    let out = endpoint
        .receive(SETUP_CHANNEL, &setup(&[DATA_CHANNEL, ACK_CHANNEL]))
        .unwrap();
    let announced = codec::decode_dinnerbone(&out[0].body).unwrap();
    assert!(announced.contains(&id(DATA_CHANNEL)));
    assert!(!announced.contains(&id(ACK_CHANNEL)));
}

#[test]
fn sends_exact_empty_ack_after_real_equality_but_no_finish() {
    let mut endpoint = loader();
    configure(&mut endpoint);
    assert!(!endpoint.extensible_enums_checked());
    let remote = body(&[("a.B", entry(NetworkCheck::Clientbound, None))]);
    let out = endpoint.receive(DATA_CHANNEL, &remote).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel, id(ACK_CHANNEL));
    assert!(out[0].body.is_empty());
    assert!(endpoint.extensible_enums_checked());
    assert!(!endpoint.feature_flags_checked());
    assert!(endpoint.finish_configuration().is_err());
    assert!(!endpoint.extensible_enums_checked());
    assert!(endpoint.accepted().is_empty());
}

#[test]
fn explicit_extension_must_match_and_unknown_is_not_installed() {
    let local = inventory(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["EXTRA"]))),
    )]);
    let payload = ExtensibleEnumData {
        entries: local.clone(),
    }
    .encode()
    .unwrap();
    let mut endpoint =
        Loader::new_with_extensible_enums("1.21.1", 767, "21.1.248", vec![], local).unwrap();
    configure(&mut endpoint);
    assert!(endpoint.receive(DATA_CHANNEL, &payload).unwrap()[0]
        .body
        .is_empty());
    let mut plain = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    plain.receive(QUERY_CHANNEL, &[0]).unwrap();
    plain.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(plain.receive(DATA_CHANNEL, &payload).is_err());
}

#[test]
fn mismatch_or_malformed_revokes_grants_and_never_retries() {
    for payload in [
        body(&[(
            "a.B",
            entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["EXTRA"]))),
        )]),
        vec![],
        vec![0, 0],
    ] {
        let mut endpoint = loader();
        configure(&mut endpoint);
        assert!(endpoint.receive(DATA_CHANNEL, &payload).is_err());
        assert!(!endpoint.extensible_enums_checked());
        assert!(endpoint.accepted().is_empty());
        assert!(endpoint.peer_dinnerbone().is_empty());
        assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
        assert!(endpoint.finish_configuration().is_err());
    }
}

#[test]
fn half_selected_pair_is_refused_atomically() {
    for names in [vec![DATA_CHANNEL], vec![ACK_CHANNEL]] {
        let mut endpoint = loader();
        endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
        assert!(endpoint.receive(SETUP_CHANNEL, &setup(&names)).is_err());
        assert!(endpoint.accepted().is_empty());
        assert_eq!(endpoint.state(), State::Failed);
    }
}

#[test]
fn optional_absence_does_not_enable_dispatch() {
    let mut endpoint = loader();
    endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    endpoint.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(!endpoint.extensible_enums_checked());
    assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
}

#[test]
fn no_pre_setup_or_wrong_direction() {
    for channel in [DATA_CHANNEL, ACK_CHANNEL] {
        let mut endpoint = loader();
        assert!(endpoint.receive(channel, &[0]).is_err());
    }
    let mut endpoint = loader();
    configure(&mut endpoint);
    assert!(endpoint.receive(ACK_CHANNEL, &[]).is_err());
}

#[test]
fn duplicate_and_close_revoke_check() {
    let mut endpoint = loader();
    configure(&mut endpoint);
    endpoint.receive(DATA_CHANNEL, &[0]).unwrap();
    assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
    assert!(!endpoint.extensible_enums_checked());
    let mut endpoint = loader();
    configure(&mut endpoint);
    endpoint.receive(DATA_CHANNEL, &[0]).unwrap();
    endpoint.close();
    assert!(!endpoint.extensible_enums_checked());
    assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
    let mut fresh = loader();
    configure(&mut fresh);
    assert!(!fresh.extensible_enums_checked());
}

#[test]
fn announced_channels_do_not_grant_task_pair() {
    let mut endpoint = loader();
    endpoint
        .receive(
            "minecraft:register",
            format!("{DATA_CHANNEL}\0{ACK_CHANNEL}\0").as_bytes(),
        )
        .unwrap();
    endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    endpoint.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(endpoint.receive(DATA_CHANNEL, &[0]).is_err());
}

#[test]
fn caller_cannot_replace_builtin_handlers() {
    let registration = horizon_neoforge_compat::negotiation::Registration {
        phase: Phase::Configuration,
        id: id(DATA_CHANNEL),
        version: "1".into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: 0,
        receive: Some(validate_ack),
        validate_send: None,
    };
    assert!(Loader::new_with_extensible_enums(
        "1.21.1",
        767,
        "21.1.248",
        vec![registration],
        BTreeMap::new()
    )
    .is_err());
}

#[test]
fn opt_in_does_not_invent_a_feature_flag_inventory() {
    let mut endpoint = loader();
    let out = endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    let query = ModdedQuery::decode(&out[0].body).unwrap();
    let channels = &query.phases[&ConnectionProtocol::Configuration];
    assert!(!channels.contains_key(&id("neoforge:feature_flags")));
    assert_eq!(channels.len(), 2);
}

fn body(items: &[(&str, EnumEntry)]) -> Vec<u8> {
    ExtensibleEnumData {
        entries: inventory(items),
    }
    .encode()
    .unwrap()
}
