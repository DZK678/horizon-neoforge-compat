use horizon_neoforge_compat::extensible_enums::*;
use std::collections::BTreeMap;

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
fn body(items: &[(&str, EnumEntry)]) -> Vec<u8> {
    ExtensibleEnumData {
        entries: inventory(items),
    }
    .encode()
    .unwrap()
}
fn push_str(out: &mut Vec<u8>, text: &str) {
    out.push(text.len() as u8);
    out.extend(text.bytes());
}

#[test]
fn literal_anchor_empty_and_unextended() {
    assert_eq!(body(&[]), [0]);
    let encoded = body(&[("a.B", entry(NetworkCheck::Clientbound, None))]);
    let mut expect = vec![1];
    push_str(&mut expect, "a.B");
    push_str(&mut expect, "CLIENTBOUND");
    expect.push(0);
    assert_eq!(encoded, expect);
    assert_eq!(
        ExtensibleEnumData::decode(&encoded).unwrap().entries,
        inventory(&[("a.B", entry(NetworkCheck::Clientbound, None))])
    );
}

#[test]
fn extended_round_trip_sorts_class_names() {
    let items = [
        (
            "z.A",
            entry(
                NetworkCheck::Bidirectional,
                Some(ext(2, 4, &["ZED", "YAK"])),
            ),
        ),
        ("a.B", entry(NetworkCheck::Serverbound, None)),
    ];
    let decoded = ExtensibleEnumData::decode(&body(&items)).unwrap();
    assert_eq!(decoded.entries, inventory(&items));
    let again = ExtensibleEnumData::decode(&decoded.encode().unwrap()).unwrap();
    assert_eq!(again, decoded);
}

#[test]
fn wire_order_does_not_change_the_map() {
    let mut first = vec![2];
    push_str(&mut first, "a.B");
    push_str(&mut first, "CLIENTBOUND");
    first.push(0);
    push_str(&mut first, "z.A");
    push_str(&mut first, "SERVERBOUND");
    first.push(0);
    let mut second = vec![2];
    push_str(&mut second, "z.A");
    push_str(&mut second, "SERVERBOUND");
    second.push(0);
    push_str(&mut second, "a.B");
    push_str(&mut second, "CLIENTBOUND");
    second.push(0);
    assert_eq!(
        ExtensibleEnumData::decode(&first).unwrap(),
        ExtensibleEnumData::decode(&second).unwrap()
    );
}

#[test]
fn empty_inventory_matches_only_unextended_remote_entries() {
    let mut task = ExtensibleEnumTask::new(BTreeMap::new()).unwrap();
    let remote = body(&[(
        "net.minecraft.world.item.Rarity",
        entry(NetworkCheck::Clientbound, None),
    )]);
    assert!(task.receive(&remote).unwrap().is_empty());
    assert_eq!(task.state(), State::Checked);
    assert!(validate_ack(&[]).is_ok());
    assert!(validate_ack(&[0]).is_err());
}

#[test]
fn extended_remote_missing_locally_is_not_an_empty_match() {
    let mut task = ExtensibleEnumTask::new(BTreeMap::new()).unwrap();
    let remote = body(&[(
        "net.minecraft.world.item.Rarity",
        entry(NetworkCheck::Clientbound, Some(ext(3, 4, &["EXTRA"]))),
    )]);
    assert!(task.receive(&remote).is_err());
    assert_eq!(task.state(), State::Failed);
}

#[test]
fn java_equality_ignores_unextended_network_checks_and_missing_sides() {
    let local = inventory(&[("a.B", entry(NetworkCheck::Clientbound, None))]);
    let remote = inventory(&[("a.B", entry(NetworkCheck::Serverbound, None))]);
    assert!(agrees(&local, &remote));
    let remote_only = inventory(&[("z.Other", entry(NetworkCheck::Bidirectional, None))]);
    assert!(agrees(&local, &remote_only));
    assert!(agrees(&local, &BTreeMap::new()));
}

#[test]
fn extended_equality_is_exact_in_names_order_counts_and_check() {
    let local = inventory(&[(
        "a.B",
        entry(
            NetworkCheck::Bidirectional,
            Some(ext(2, 4, &["ONE", "TWO"])),
        ),
    )]);
    assert!(agrees(&local, &local));
    let swapped = inventory(&[(
        "a.B",
        entry(
            NetworkCheck::Bidirectional,
            Some(ext(2, 4, &["TWO", "ONE"])),
        ),
    )]);
    assert!(!agrees(&local, &swapped));
    let other_check = inventory(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(2, 4, &["ONE", "TWO"]))),
    )]);
    assert!(!agrees(&local, &other_check));
    let unextended = inventory(&[("a.B", entry(NetworkCheck::Bidirectional, None))]);
    assert!(!agrees(&local, &unextended));
    let missing = BTreeMap::new();
    assert!(!agrees(&local, &missing));
}

#[test]
fn populated_task_acks_only_agreement() {
    let local = inventory(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["EXTRA"]))),
    )]);
    let mut task = ExtensibleEnumTask::new(local.clone()).unwrap();
    assert!(task
        .receive(&body(&[
            (
                "a.B",
                entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["EXTRA"])))
            ),
            ("z.Plain", entry(NetworkCheck::Serverbound, None)),
        ]))
        .unwrap()
        .is_empty());
    assert_eq!(task.state(), State::Checked);
    let mut task = ExtensibleEnumTask::new(local).unwrap();
    assert!(task
        .receive(&body(&[(
            "a.B",
            entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["OTHER"])))
        )]))
        .is_err());
    assert_eq!(task.state(), State::Failed);
    assert!(task.receive(&[0]).is_err());
}

#[test]
fn duplicate_delivery_is_terminal() {
    let mut task = ExtensibleEnumTask::new(BTreeMap::new()).unwrap();
    task.receive(&[0]).unwrap();
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), State::Failed);
}

#[test]
fn duplicate_class_or_constant_refused() {
    let mut dup_class = vec![2];
    push_str(&mut dup_class, "a.B");
    push_str(&mut dup_class, "CLIENTBOUND");
    dup_class.push(0);
    push_str(&mut dup_class, "a.B");
    push_str(&mut dup_class, "CLIENTBOUND");
    dup_class.push(0);
    assert!(ExtensibleEnumData::decode(&dup_class).is_err());
    let mut dup_const = vec![1];
    push_str(&mut dup_const, "a.B");
    push_str(&mut dup_const, "BIDIRECTIONAL");
    dup_const.push(1);
    dup_const.extend([0, 2, 2]);
    push_str(&mut dup_const, "EXTRA");
    push_str(&mut dup_const, "EXTRA");
    assert!(ExtensibleEnumData::decode(&dup_const).is_err());
}

#[test]
fn malformed_shapes_refused() {
    let good = body(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["EXTRA"]))),
    )]);
    for n in 0..good.len() {
        assert!(ExtensibleEnumData::decode(&good[..n]).is_err());
    }
    let mut trailing = good.clone();
    trailing.push(0);
    assert!(ExtensibleEnumData::decode(&trailing).is_err());
    let mut bad_bool = vec![1];
    push_str(&mut bad_bool, "a.B");
    push_str(&mut bad_bool, "CLIENTBOUND");
    bad_bool.push(2);
    assert!(ExtensibleEnumData::decode(&bad_bool).is_err());
    let mut bad_check = vec![1];
    push_str(&mut bad_check, "a.B");
    push_str(&mut bad_check, "NONE");
    bad_check.push(0);
    assert!(ExtensibleEnumData::decode(&bad_check).is_err());
    let mut short = vec![1];
    push_str(&mut short, "a.B");
    push_str(&mut short, "CLIENTBOUND");
    short.push(1);
    short.extend([1, 3, 1]);
    push_str(&mut short, "ONLY");
    assert!(ExtensibleEnumData::decode(&short).is_err());
    assert!(ExtensibleEnumData::decode(&[255, 255, 255, 255, 15]).is_err());
    assert!(body(&[]).len() < horizon_neoforge_compat::codec::MAX_BODY);
}

#[test]
fn constructor_rejects_inconsistent_or_over_limit_inventory() {
    assert!(ExtensibleEnumTask::new(inventory(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(3, 2, &[])))
    )]))
    .is_err());
    assert!(ExtensibleEnumTask::new(inventory(&[(
        "not a class",
        entry(NetworkCheck::Clientbound, None)
    )]))
    .is_err());
    let mut too_many = BTreeMap::new();
    for i in 0..=MAX_ENUMS {
        too_many.insert(format!("a.E{i}"), entry(NetworkCheck::Clientbound, None));
    }
    assert!(ExtensibleEnumTask::new(too_many).is_err());
}

#[test]
fn close_and_fresh_epoch() {
    let mut task = ExtensibleEnumTask::new(BTreeMap::new()).unwrap();
    task.close();
    assert_eq!(task.state(), State::Closed);
    assert!(task.receive(&[0]).is_err());
    let mut fresh = ExtensibleEnumTask::new(BTreeMap::new()).unwrap();
    assert!(fresh.receive(&[0]).is_ok());
}
