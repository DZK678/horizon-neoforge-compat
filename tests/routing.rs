//! Stock channel list is checked against the independently derived pinned-source
//! manifest by integration/test_payload_routing.py. No row confers authority.
use horizon_neoforge_compat::{
    codec::{self, CommonRegister, Id, Phase},
    loader::Loader,
    modded::{ModdedSetup, QUERY_CHANNEL, SETUP_CHANNEL},
    negotiation::{Negotiation, State},
};
use std::collections::BTreeSet;

fn channels() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    include_str!("../fixtures/routing.tsv").lines().map(|line| {
        let mut columns = line.split('\t');
        (
            columns.next().unwrap(),
            columns.next().unwrap(),
            columns.next().unwrap(),
        )
    })
}

#[test]
fn every_stock_channel_requires_selected_handlers_not_dinnerbone_or_common_registration() {
    for (phase, channel, flow) in channels() {
        for common in [false, true] {
            let mut loader = Loader::new("1.21.1", 767, "21.1.248", vec![]).unwrap();
            let ids = BTreeSet::from([Id::parse(channel).unwrap()]);
            loader
                .receive(
                    "minecraft:register",
                    &codec::encode_dinnerbone(&ids).unwrap(),
                )
                .unwrap();
            loader.receive(QUERY_CHANNEL, &[0]).unwrap();
            loader
                .receive(SETUP_CHANNEL, &ModdedSetup::default().encode().unwrap())
                .unwrap();
            if common {
                loader.receive("c:version", &[1, 1]).unwrap();
                loader
                    .receive(
                        "c:register",
                        &CommonRegister {
                            version: 1,
                            phase: Phase::Play,
                            channels: ids,
                        }
                        .encode()
                        .unwrap(),
                    )
                    .unwrap();
            }
            assert!(loader.accepted().is_empty());
            assert!(
                loader.receive(channel, &[]).is_err(),
                "{phase}/{channel}/{flow}: no implicit inbound authority"
            );
            assert_eq!(loader.state(), State::Failed);
            assert!(loader.accepted().is_empty());
            assert!(loader.peer_common().is_empty());
            assert!(loader.peer_dinnerbone().is_empty());
            assert!(loader.receive("c:version", &[1, 1]).is_err());
            assert!(loader.finish_configuration().is_err());
        }
        // Both directions are checked even for single-flow channels: a peer
        // sending a serverbound-only body is still a terminal protocol failure.
        let mut selection = Negotiation::new(vec![]).unwrap();
        selection.on_query().unwrap();
        selection.on_setup(vec![]).unwrap();
        assert!(
            selection
                .validate_configuration_send(&Id::parse(channel).unwrap(), &[])
                .is_err(),
            "{phase}/{channel}/{flow}: no implicit outbound authority"
        );
        assert_eq!(selection.state(), State::Failed);
    }
}
