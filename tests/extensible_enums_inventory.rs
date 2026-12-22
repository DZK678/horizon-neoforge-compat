//! Test-profile stock enum inventory (GOAL.md step 1). Requires the
//! `test-profile` feature, which the self dev-dependency enables for tests only.
use horizon_neoforge_compat::{
    codec::Id,
    extensible_enums::{test_profile::*, *},
    loader::Loader,
    modded::*,
    negotiation::State,
};
use std::collections::BTreeMap;

const PROVENANCE: &str = include_str!("../provenance/extensible-enum-inventory-21.1.248.json");

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        out.push_str(&format!("{b:02x}"));
        out
    })
}
fn stock_body() -> Vec<u8> {
    ExtensibleEnumData {
        entries: stock_inventory(),
    }
    .encode()
    .unwrap()
}
fn configured() -> Loader {
    let mut endpoint =
        Loader::new_test_profile_stock_enums("1.21.1", 767, "21.1.248", vec![]).unwrap();
    endpoint.receive(QUERY_CHANNEL, &[0]).unwrap();
    let setup = ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            [DATA_CHANNEL, ACK_CHANNEL]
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
    .unwrap();
    endpoint.receive(SETUP_CHANNEL, &setup).unwrap();
    endpoint
}

#[test]
fn inventory_is_the_pinned_stock_set_and_unextended() {
    let inventory = stock_inventory();
    assert_eq!(inventory.len(), 9);
    assert!(inventory.values().all(|entry| entry.data.is_none()));
    let bidirectional: Vec<_> = inventory
        .iter()
        .filter(|(_, entry)| entry.network_check == NetworkCheck::Bidirectional)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        bidirectional,
        [
            "net.minecraft.world.item.Rarity",
            "net.minecraft.world.item.component.FireworkExplosion$Shape",
        ]
    );
    assert!(!inventory
        .values()
        .any(|entry| entry.network_check == NetworkCheck::Serverbound));
}

#[test]
fn inventory_matches_recorded_provenance_bytes_and_hashes() {
    let body = stock_body();
    assert!(PROVENANCE.contains(&format!("\"wire_body_hex\": \"{}\"", hex(&body))));
    assert!(PROVENANCE.contains(&format!("\"wire_body_sha256\": \"{WIRE_BODY_SHA256}\"")));
    assert!(PROVENANCE.contains(&format!("\"userdev_sha256\": \"{USERDEV_SHA256}\"")));
    for (class_name, check) in STOCK_NETWORKED_ENUMS {
        let name = match check {
            NetworkCheck::Clientbound => "CLIENTBOUND",
            NetworkCheck::Serverbound => "SERVERBOUND",
            NetworkCheck::Bidirectional => "BIDIRECTIONAL",
        };
        assert!(PROVENANCE.contains(&format!(
            "\"class\": \"{class_name}\",\n      \"network_check\": \"{name}\",\n      \"extended\": false"
        )));
    }
    assert_eq!(
        ExtensibleEnumData::decode(&body).unwrap().entries,
        stock_inventory()
    );
}

#[test]
fn stock_server_payload_gets_exact_empty_ack_but_no_finish() {
    let mut endpoint = configured();
    let out = endpoint.receive(DATA_CHANNEL, &stock_body()).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].channel, id(ACK_CHANNEL));
    assert!(out[0].body.is_empty());
    assert!(endpoint.extensible_enums_checked());
    assert!(!endpoint.feature_flags_checked());
    assert!(endpoint.finish_configuration().is_err());
    assert!(!endpoint.extensible_enums_checked());
}

#[test]
fn server_extension_of_a_stock_enum_is_refused_without_ack() {
    let mut remote = stock_inventory();
    remote
        .get_mut("net.minecraft.world.item.Rarity")
        .unwrap()
        .data = Some(ExtensionData {
        vanilla_count: 4,
        total_count: 5,
        entries: vec!["EXAMPLEMOD_LEGENDARY".into()],
    });
    let body = ExtensibleEnumData { entries: remote }.encode().unwrap();
    let mut endpoint = configured();
    assert!(endpoint.receive(DATA_CHANNEL, &body).is_err());
    assert_eq!(endpoint.state(), State::Failed);
    assert!(!endpoint.extensible_enums_checked());
    assert!(endpoint.accepted().is_empty());
}

#[test]
fn server_only_enums_follow_java_extensibility_rule() {
    let mut unextended = stock_inventory();
    unextended.insert(
        "com.example.ServerOnly".into(),
        EnumEntry {
            network_check: NetworkCheck::Serverbound,
            data: None,
        },
    );
    let mut endpoint = configured();
    let body = ExtensibleEnumData {
        entries: unextended.clone(),
    }
    .encode()
    .unwrap();
    assert!(endpoint.receive(DATA_CHANNEL, &body).unwrap()[0]
        .body
        .is_empty());

    let mut extended = unextended;
    extended.get_mut("com.example.ServerOnly").unwrap().data = Some(ExtensionData {
        vanilla_count: 1,
        total_count: 2,
        entries: vec!["EXTRA".into()],
    });
    let body = ExtensibleEnumData { entries: extended }.encode().unwrap();
    let mut endpoint = configured();
    assert!(endpoint.receive(DATA_CHANNEL, &body).is_err());
}

#[test]
fn test_profile_is_baseline_pinned_and_production_still_refuses() {
    assert!(Loader::new_test_profile_stock_enums("1.21.1", 767, "21.1.247", vec![]).is_err());
    assert!(Loader::new_test_profile_stock_enums("1.21.1", 766, "21.1.248", vec![]).is_err());
    let mut production = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
    assert_eq!(
        production.receive(QUERY_CHANNEL, &[0]).unwrap()[0].body,
        [0]
    );
    production.receive(SETUP_CHANNEL, &[0]).unwrap();
    assert!(production.receive(DATA_CHANNEL, &stock_body()).is_err());
    assert!(!production.extensible_enums_checked());
}
