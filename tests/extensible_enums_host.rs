//! Step 16 host-backed extensible-enum semantics, equality diagnostics, and
//! epoch-scoped `HostExtensibleEnumTask` tests.
use horizon_neoforge_compat::{
    codec::{Id, Phase, MAX_BODY},
    extensible_enums::*,
    negotiation::Direction,
    Error, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
};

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
        entries: names.iter().map(|n| (*n).to_owned()).collect(),
    }
}

fn encode_map(items: &[(&str, EnumEntry)]) -> Vec<u8> {
    ExtensibleEnumData {
        entries: items
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    }
    .encode()
    .unwrap()
}

struct MockEnumHost {
    inventory: BTreeMap<String, EnumEntry>,
    unavailable: bool,
    panic_on_inventory: bool,
    fail_commit: bool,
    panic_on_commit: bool,
    committed_epochs: Vec<(u64, ExtensibleEnumData)>,
    cleared_epochs: Vec<u64>,
}

impl MockEnumHost {
    fn from_registry(registry: &HostEnumRegistry) -> Self {
        Self {
            inventory: registry.wire_inventory().clone(),
            unavailable: false,
            panic_on_inventory: false,
            fail_commit: false,
            panic_on_commit: false,
            committed_epochs: Vec::new(),
            cleared_epochs: Vec::new(),
        }
    }
    fn from_map(inventory: BTreeMap<String, EnumEntry>) -> Self {
        Self {
            inventory,
            unavailable: false,
            panic_on_inventory: false,
            fail_commit: false,
            panic_on_commit: false,
            committed_epochs: Vec::new(),
            cleared_epochs: Vec::new(),
        }
    }
}

impl ExtensibleEnumHost for MockEnumHost {
    fn local_inventory(&self, _epoch: u64) -> Result<&BTreeMap<String, EnumEntry>> {
        if self.panic_on_inventory {
            panic!("simulated inventory panic");
        }
        if self.unavailable {
            return Err(Error::State("host enum inventory unavailable"));
        }
        Ok(&self.inventory)
    }
    fn commit_checked_epoch(&mut self, epoch: u64, remote: &ExtensibleEnumData) -> Result<()> {
        if self.panic_on_commit {
            panic!("simulated commit panic");
        }
        if self.fail_commit {
            return Err(Error::State("host enum commit rejected"));
        }
        self.committed_epochs.push((epoch, remote.clone()));
        Ok(())
    }
    fn clear_epoch(&mut self, epoch: u64) {
        self.cleared_epochs.push(epoch);
    }
}

fn sample_registry() -> HostEnumRegistry {
    let mut reg = HostEnumRegistry::new();
    reg.register(
        RegisteredEnum::new(
            "net.minecraft.world.item.Rarity",
            NetworkCheck::Bidirectional,
            ["COMMON", "UNCOMMON", "RARE", "EPIC"],
            ["MYTHIC", "RELIC"],
        )
        .unwrap(),
    )
    .unwrap();
    reg.register(
        RegisteredEnum::new(
            "net.minecraft.world.entity.vehicle.Boat$Type",
            NetworkCheck::Clientbound,
            ["OAK", "SPRUCE", "BIRCH", "JUNGLE"],
            Vec::<&str>::new(),
        )
        .unwrap(),
    )
    .unwrap();
    reg
}

#[test]
fn channel_registrations_match_baseline_and_validate_wire() {
    let regs = registrations().unwrap();
    assert_eq!(regs.len(), 2);

    let data = &regs[0];
    assert_eq!(data.phase, Phase::Configuration);
    assert_eq!(data.id, Id::parse(DATA_CHANNEL).unwrap());
    assert_eq!(data.version, VERSION);
    assert_eq!(data.direction, Direction::Clientbound);
    assert!(data.optional);
    assert_eq!(data.max_body, MAX_BODY);
    assert!(data.validate_send.is_none());
    let validate_data = data.receive.expect("data receive validator");
    assert!(validate_data(&[0]).is_ok());
    assert!(validate_data(&[]).is_err());
    assert!(validate_data(&[0, 0]).is_err());

    let ack = &regs[1];
    assert_eq!(ack.phase, Phase::Configuration);
    assert_eq!(ack.id, Id::parse(ACK_CHANNEL).unwrap());
    assert_eq!(ack.version, VERSION);
    assert_eq!(ack.direction, Direction::Serverbound);
    assert!(ack.optional);
    assert_eq!(ack.max_body, 0);
    assert!(ack.receive.is_none());
    let validate_ack_fn = ack.validate_send.expect("ack send validator");
    assert!(validate_ack_fn(&[]).is_ok());
    assert!(validate_ack_fn(&[0]).is_err());
}

#[test]
fn registered_enum_semantics_and_ordinal_mapping() {
    let rarity = RegisteredEnum::new(
        "net.minecraft.world.item.Rarity",
        NetworkCheck::Bidirectional,
        ["COMMON", "UNCOMMON", "RARE", "EPIC"],
        ["MYTHIC", "RELIC"],
    )
    .unwrap();
    assert_eq!(rarity.class_name(), "net.minecraft.world.item.Rarity");
    assert_eq!(rarity.network_check(), NetworkCheck::Bidirectional);
    assert_eq!(rarity.vanilla_count(), 4);
    assert_eq!(rarity.total_count(), 6);
    assert!(rarity.is_extended());
    assert_eq!(
        rarity.vanilla_constants(),
        &["COMMON", "UNCOMMON", "RARE", "EPIC"]
    );
    assert_eq!(rarity.extended_constants(), &["MYTHIC", "RELIC"]);

    assert_eq!(rarity.constant_by_ordinal(0), Some("COMMON"));
    assert_eq!(rarity.constant_by_ordinal(3), Some("EPIC"));
    assert_eq!(rarity.constant_by_ordinal(4), Some("MYTHIC"));
    assert_eq!(rarity.constant_by_ordinal(5), Some("RELIC"));
    assert_eq!(rarity.constant_by_ordinal(6), None);

    assert_eq!(rarity.ordinal_by_constant("COMMON"), Some(0));
    assert_eq!(rarity.ordinal_by_constant("MYTHIC"), Some(4));
    assert_eq!(rarity.ordinal_by_constant("RELIC"), Some(5));
    assert_eq!(rarity.ordinal_by_constant("UNKNOWN"), None);

    assert!(!rarity.is_extended_ordinal(0));
    assert!(!rarity.is_extended_ordinal(3));
    assert!(rarity.is_extended_ordinal(4));
    assert!(rarity.is_extended_ordinal(5));
    assert!(!rarity.is_extended_ordinal(6));

    assert_eq!(
        rarity.to_enum_entry(),
        entry(
            NetworkCheck::Bidirectional,
            Some(ext(4, 6, &["MYTHIC", "RELIC"])),
        )
    );

    let unextended = RegisteredEnum::new(
        "net.minecraft.world.damagesource.DamageEffects",
        NetworkCheck::Clientbound,
        ["HURT", "THORNS"],
        Vec::<&str>::new(),
    )
    .unwrap();
    assert!(!unextended.is_extended());
    assert_eq!(unextended.vanilla_count(), 2);
    assert_eq!(unextended.total_count(), 2);
    assert!(!unextended.is_extended_ordinal(0));
    assert!(!unextended.is_extended_ordinal(1));
    assert_eq!(
        unextended.to_enum_entry(),
        entry(NetworkCheck::Clientbound, None)
    );
}

#[test]
fn registered_enum_rejects_invalid_and_duplicate_constants() {
    // Empty vanilla list
    assert!(RegisteredEnum::new(
        "a.B",
        NetworkCheck::Clientbound,
        Vec::<&str>::new(),
        ["EXTRA"],
    )
    .is_err());
    // Invalid class name
    assert!(RegisteredEnum::new(
        "a..B",
        NetworkCheck::Clientbound,
        ["ONE"],
        Vec::<&str>::new()
    )
    .is_err());
    // Invalid constant name
    assert!(RegisteredEnum::new(
        "a.B",
        NetworkCheck::Clientbound,
        ["1BAD"],
        Vec::<&str>::new()
    )
    .is_err());
    // Duplicate within vanilla
    assert!(RegisteredEnum::new(
        "a.B",
        NetworkCheck::Clientbound,
        ["ONE", "ONE"],
        Vec::<&str>::new(),
    )
    .is_err());
    // Duplicate within extended
    assert!(RegisteredEnum::new(
        "a.B",
        NetworkCheck::Clientbound,
        ["ONE"],
        ["EXTRA", "EXTRA"],
    )
    .is_err());
    // Overlap between vanilla and extended
    assert!(
        RegisteredEnum::new("a.B", NetworkCheck::Clientbound, ["ONE", "TWO"], ["TWO"]).is_err()
    );
    // Over MAX_ADDED extended constants
    let too_many_ext: Vec<String> = (0..=MAX_ADDED).map(|i| format!("EXT_{i}")).collect();
    assert!(RegisteredEnum::new("a.B", NetworkCheck::Clientbound, ["ONE"], too_many_ext).is_err());
    // Total exceeds MAX_ENUM_CONSTANTS
    let max_vanilla: Vec<String> = (0..MAX_ENUM_CONSTANTS as usize)
        .map(|i| format!("V_{i}"))
        .collect();
    assert!(RegisteredEnum::new("a.B", NetworkCheck::Clientbound, max_vanilla, ["OVER"]).is_err());
}

#[test]
fn host_enum_registry_starts_empty_and_enforces_bounds() {
    let mut reg = HostEnumRegistry::new();
    assert!(reg.is_empty());
    assert_eq!(reg.len(), 0);
    assert_eq!(reg.encode_wire_payload().unwrap(), [0]);

    let rarity = RegisteredEnum::new(
        "net.minecraft.world.item.Rarity",
        NetworkCheck::Bidirectional,
        ["COMMON", "UNCOMMON"],
        ["MYTHIC"],
    )
    .unwrap();
    reg.register(rarity.clone()).unwrap();
    assert_eq!(reg.len(), 1);
    assert_eq!(
        reg.resolve_ordinal("net.minecraft.world.item.Rarity", 2),
        Some("MYTHIC")
    );
    assert_eq!(
        reg.resolve_name("net.minecraft.world.item.Rarity", "MYTHIC"),
        Some(2)
    );
    assert_eq!(reg.resolve_ordinal("missing.Class", 0), None);
    // Duplicate class refused
    assert!(reg.register(rarity).is_err());
    assert_eq!(reg.len(), 1);

    // MAX_ENUMS cap enforced
    let mut full = HostEnumRegistry::new();
    for i in 0..MAX_ENUMS {
        full.register(
            RegisteredEnum::new(
                format!("p.E{i}"),
                NetworkCheck::Clientbound,
                ["A"],
                Vec::<&str>::new(),
            )
            .unwrap(),
        )
        .unwrap();
    }
    assert_eq!(full.len(), MAX_ENUMS);
    assert!(full
        .register(
            RegisteredEnum::new(
                "p.Overflow",
                NetworkCheck::Clientbound,
                ["A"],
                Vec::<&str>::new(),
            )
            .unwrap()
        )
        .is_err());
    assert_eq!(full.len(), MAX_ENUMS);

    // MAX_BODY cap enforced without mutating existing registry
    let mut large = HostEnumRegistry::new();
    let long_const = "A".repeat(200);
    let many_consts: Vec<String> = (0..160).map(|i| format!("{long_const}_{i}")).collect();
    let err = large.register(
        RegisteredEnum::new("p.Huge", NetworkCheck::Clientbound, ["V"], many_consts).unwrap(),
    );
    assert!(err.is_err());
    assert!(large.is_empty());
}

#[test]
fn compare_inventories_reports_every_mismatch_reason_and_matches_agrees() {
    let map = |items: &[(&str, EnumEntry)]| -> BTreeMap<String, EnumEntry> {
        items
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    };

    // Unextended agreement cases
    let local_unext = map(&[("a.B", entry(NetworkCheck::Clientbound, None))]);
    let remote_unext_diff_check = map(&[
        ("a.B", entry(NetworkCheck::Serverbound, None)),
        ("z.OnlyRemote", entry(NetworkCheck::Bidirectional, None)),
    ]);
    assert!(compare_inventories(&local_unext, &remote_unext_diff_check).is_ok());
    assert!(agrees(&local_unext, &remote_unext_diff_check));

    // MissingLocalClass
    let remote_ext = map(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 2, &["X"]))),
    )]);
    assert_eq!(
        compare_inventories(&BTreeMap::new(), &remote_ext),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::MissingLocalClass,
        })
    );
    assert!(!agrees(&BTreeMap::new(), &remote_ext));

    // MissingRemoteClass
    assert_eq!(
        compare_inventories(&remote_ext, &BTreeMap::new()),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::MissingRemoteClass,
        })
    );
    assert!(!agrees(&remote_ext, &BTreeMap::new()));

    // LocalNotExtended
    assert_eq!(
        compare_inventories(&local_unext, &remote_ext),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::LocalNotExtended,
        })
    );
    assert!(!agrees(&local_unext, &remote_ext));

    // RemoteNotExtended
    assert_eq!(
        compare_inventories(&remote_ext, &local_unext),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::RemoteNotExtended,
        })
    );
    assert!(!agrees(&remote_ext, &local_unext));

    // NetworkCheck mismatch
    let remote_other_check = map(&[(
        "a.B",
        entry(NetworkCheck::Bidirectional, Some(ext(1, 2, &["X"]))),
    )]);
    assert_eq!(
        compare_inventories(&remote_ext, &remote_other_check),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::NetworkCheck {
                local: NetworkCheck::Clientbound,
                remote: NetworkCheck::Bidirectional,
            },
        })
    );
    assert!(!agrees(&remote_ext, &remote_other_check));

    // VanillaCount mismatch
    let remote_diff_vanilla = map(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(2, 3, &["X"]))),
    )]);
    assert_eq!(
        compare_inventories(&remote_ext, &remote_diff_vanilla),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::VanillaCount {
                local: 1,
                remote: 2,
            },
        })
    );
    assert!(!agrees(&remote_ext, &remote_diff_vanilla));

    // TotalCount mismatch
    let remote_diff_total = map(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 3, &["X", "Y"]))),
    )]);
    assert_eq!(
        compare_inventories(&remote_ext, &remote_diff_total),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::TotalCount {
                local: 2,
                remote: 3,
            },
        })
    );
    assert!(!agrees(&remote_ext, &remote_diff_total));

    // AddedConstants mismatch (swapped order & different name)
    let local_two = map(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 3, &["X", "Y"]))),
    )]);
    let remote_swapped = map(&[(
        "a.B",
        entry(NetworkCheck::Clientbound, Some(ext(1, 3, &["Y", "X"]))),
    )]);
    assert_eq!(
        compare_inventories(&local_two, &remote_swapped),
        Err(EnumMismatch {
            class_name: "a.B".into(),
            reason: MismatchReason::AddedConstants,
        })
    );
    assert!(!agrees(&local_two, &remote_swapped));
}

#[test]
fn host_task_refuses_unavailable_or_invalid_inventory_at_construction() {
    let mut unavailable = MockEnumHost::from_map(BTreeMap::new());
    unavailable.unavailable = true;
    assert!(HostExtensibleEnumTask::new(1, ConnectionLocality::Remote, unavailable).is_err());

    let invalid_map = BTreeMap::from([(
        "bad class".to_owned(),
        entry(NetworkCheck::Clientbound, None),
    )]);
    let invalid = MockEnumHost::from_map(invalid_map);
    assert!(HostExtensibleEnumTask::new(1, ConnectionLocality::Remote, invalid).is_err());
}

#[test]
fn host_task_commits_and_returns_exact_empty_ack_outcome() {
    let reg = sample_registry();
    let host = MockEnumHost::from_registry(&reg);
    let mut task = HostExtensibleEnumTask::new(7, ConnectionLocality::Remote, host).unwrap();
    assert_eq!(task.epoch(), 7);
    assert_eq!(task.locality(), ConnectionLocality::Remote);
    assert_eq!(task.state(), HostTaskState::AwaitData);
    assert!(task.failure().is_none());
    assert!(task.last_mismatch().is_none());

    let remote_body = encode_map(&[
        (
            "net.minecraft.world.item.Rarity",
            entry(
                NetworkCheck::Bidirectional,
                Some(ext(4, 6, &["MYTHIC", "RELIC"])),
            ),
        ),
        (
            "net.minecraft.world.damagesource.DamageEffects",
            entry(NetworkCheck::Clientbound, None),
        ),
    ]);
    let outcome = task.receive(&remote_body).unwrap();
    assert_eq!(task.state(), HostTaskState::Checked);
    assert_eq!(outcome.epoch(), 7);
    assert_eq!(outcome.ack_channel(), ACK_CHANNEL);
    assert!(outcome.ack_body().is_empty());
    assert!(validate_ack(outcome.ack_body()).is_ok());
    assert_eq!(outcome.remote_class_count(), 2);
    assert_eq!(
        outcome.agreed_extended_classes(),
        &BTreeSet::from(["net.minecraft.world.item.Rarity".to_owned()])
    );
    assert_eq!(task.host().committed_epochs.len(), 1);
    assert_eq!(task.host().committed_epochs[0].0, 7);
    assert_eq!(task.host().committed_epochs[0].1.entries.len(), 2);
}

#[test]
fn host_task_refuses_local_memory_connection_without_commit() {
    let reg = sample_registry();
    let host = MockEnumHost::from_registry(&reg);
    let mut task = HostExtensibleEnumTask::new(2, ConnectionLocality::LocalMemory, host).unwrap();
    let body = reg.encode_wire_payload().unwrap();
    assert!(task.receive(&body).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert!(task.host().committed_epochs.is_empty());
    assert!(task.failure().is_some());
}

#[test]
fn host_task_detects_mid_epoch_inventory_drift_and_unavailability() {
    struct DriftingHost {
        inventory: BTreeMap<String, EnumEntry>,
        drift_after_first: bool,
        unavail_after_first: bool,
        calls: std::cell::Cell<usize>,
        committed: usize,
        cleared: usize,
    }
    impl ExtensibleEnumHost for DriftingHost {
        fn local_inventory(&self, _epoch: u64) -> Result<&BTreeMap<String, EnumEntry>> {
            let n = self.calls.get();
            self.calls.set(n + 1);
            if n > 0 && self.unavail_after_first {
                return Err(Error::State("inventory vanished"));
            }
            if n > 0 && self.drift_after_first {
                // Return a static drifted map
                return Ok(Box::leak(Box::new(BTreeMap::from([(
                    "a.Drifted".to_owned(),
                    entry(NetworkCheck::Clientbound, None),
                )]))));
            }
            Ok(&self.inventory)
        }
        fn commit_checked_epoch(
            &mut self,
            _epoch: u64,
            _remote: &ExtensibleEnumData,
        ) -> Result<()> {
            self.committed += 1;
            Ok(())
        }
        fn clear_epoch(&mut self, _epoch: u64) {
            self.cleared += 1;
        }
    }

    // Drift case
    let host = DriftingHost {
        inventory: BTreeMap::new(),
        drift_after_first: true,
        unavail_after_first: false,
        calls: std::cell::Cell::new(0),
        committed: 0,
        cleared: 0,
    };
    let mut task = HostExtensibleEnumTask::new(1, ConnectionLocality::Remote, host).unwrap();
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert_eq!(task.host().committed, 0);

    // Unavailability after construction
    let host = DriftingHost {
        inventory: BTreeMap::new(),
        drift_after_first: false,
        unavail_after_first: true,
        calls: std::cell::Cell::new(0),
        committed: 0,
        cleared: 0,
    };
    let mut task = HostExtensibleEnumTask::new(1, ConnectionLocality::Remote, host).unwrap();
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert_eq!(task.host().committed, 0);
}

#[test]
fn host_task_mismatch_records_diagnostic_and_skips_commit() {
    let reg = sample_registry();
    let host = MockEnumHost::from_registry(&reg);
    let mut task = HostExtensibleEnumTask::new(3, ConnectionLocality::Remote, host).unwrap();
    let bad_remote = encode_map(&[(
        "net.minecraft.world.item.Rarity",
        entry(
            NetworkCheck::Bidirectional,
            Some(ext(4, 6, &["RELIC", "MYTHIC"])),
        ),
    )]);
    assert!(task.receive(&bad_remote).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert_eq!(
        task.last_mismatch(),
        Some(&EnumMismatch {
            class_name: "net.minecraft.world.item.Rarity".into(),
            reason: MismatchReason::AddedConstants,
        })
    );
    assert!(task.host().committed_epochs.is_empty());

    // Retrying with a valid payload stays poisoned
    let good_remote = reg.encode_wire_payload().unwrap();
    assert!(task.receive(&good_remote).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert!(task.host().committed_epochs.is_empty());
}

#[test]
fn host_task_malformed_wire_poisons_without_commit() {
    let reg = sample_registry();
    for bad in [vec![], vec![0, 0], vec![1], vec![255, 255, 255, 255, 15]] {
        let host = MockEnumHost::from_registry(&reg);
        let mut task = HostExtensibleEnumTask::new(4, ConnectionLocality::Remote, host).unwrap();
        assert!(task.receive(&bad).is_err());
        assert_eq!(task.state(), HostTaskState::Poisoned);
        assert!(task.last_mismatch().is_none());
        assert!(task.host().committed_epochs.is_empty());
    }
}

#[test]
fn host_task_commit_failure_poisons_without_ack() {
    let reg = sample_registry();
    let mut host = MockEnumHost::from_registry(&reg);
    host.fail_commit = true;
    let mut task = HostExtensibleEnumTask::new(5, ConnectionLocality::Remote, host).unwrap();
    let body = reg.encode_wire_payload().unwrap();
    assert!(task.receive(&body).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert!(task.failure().is_some());
    assert!(task.host().committed_epochs.is_empty());
    assert!(task.receive(&body).is_err());
}

#[test]
fn host_task_panic_during_commit_leaves_poisoned_and_unretryable() {
    let reg = sample_registry();
    let mut host = MockEnumHost::from_registry(&reg);
    host.panic_on_commit = true;
    let mut task = HostExtensibleEnumTask::new(6, ConnectionLocality::Remote, host).unwrap();
    let body = reg.encode_wire_payload().unwrap();

    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = task.receive(&body);
    }));
    assert!(panicked.is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert!(task.failure().is_none());
    assert!(task.receive(&body).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
}

#[test]
fn host_task_duplicate_delivery_revokes_checked_and_poisons() {
    let reg = sample_registry();
    let host = MockEnumHost::from_registry(&reg);
    let mut task = HostExtensibleEnumTask::new(8, ConnectionLocality::Remote, host).unwrap();
    let body = reg.encode_wire_payload().unwrap();
    let _outcome = task.receive(&body).unwrap();
    assert_eq!(task.state(), HostTaskState::Checked);
    assert_eq!(task.host().committed_epochs.len(), 1);

    assert!(task.receive(&body).is_err());
    assert_eq!(task.state(), HostTaskState::Poisoned);
    assert_eq!(task.host().committed_epochs.len(), 1);
}

#[test]
fn host_task_close_is_idempotent_and_terminal_across_all_states() {
    let reg = sample_registry();
    let body = reg.encode_wire_payload().unwrap();

    // Close from AwaitData
    let mut t1 = HostExtensibleEnumTask::new(
        10,
        ConnectionLocality::Remote,
        MockEnumHost::from_registry(&reg),
    )
    .unwrap();
    t1.close();
    t1.close();
    assert_eq!(t1.state(), HostTaskState::Closed);
    assert_eq!(t1.host().cleared_epochs, vec![10]);
    assert!(t1.receive(&body).is_err());
    assert_eq!(t1.state(), HostTaskState::Closed);

    // Close from Checked
    let mut t2 = HostExtensibleEnumTask::new(
        11,
        ConnectionLocality::Remote,
        MockEnumHost::from_registry(&reg),
    )
    .unwrap();
    let _ = t2.receive(&body).unwrap();
    t2.close();
    t2.close();
    assert_eq!(t2.state(), HostTaskState::Closed);
    assert_eq!(t2.host().cleared_epochs, vec![11]);
    assert!(t2.receive(&body).is_err());
    assert_eq!(t2.state(), HostTaskState::Closed);

    // Close from Poisoned
    let mut t3 = HostExtensibleEnumTask::new(
        12,
        ConnectionLocality::Remote,
        MockEnumHost::from_registry(&reg),
    )
    .unwrap();
    assert!(t3.receive(&[]).is_err());
    assert_eq!(t3.state(), HostTaskState::Poisoned);
    t3.close();
    t3.close();
    assert_eq!(t3.state(), HostTaskState::Closed);
    assert_eq!(t3.host().cleared_epochs, vec![12]);
    assert!(t3.receive(&body).is_err());
    assert_eq!(t3.state(), HostTaskState::Closed);
}

#[test]
fn host_task_multi_epoch_isolation() {
    let reg = sample_registry();
    let body = reg.encode_wire_payload().unwrap();
    let host = MockEnumHost::from_registry(&reg);

    let mut epoch1 = HostExtensibleEnumTask::new(1, ConnectionLocality::Remote, host).unwrap();
    let outcome1 = epoch1.receive(&body).unwrap();
    assert_eq!(outcome1.epoch(), 1);
    epoch1.close();
    let host = epoch1.into_host();
    assert_eq!(host.committed_epochs.len(), 1);
    assert_eq!(host.cleared_epochs, vec![1]);

    let mut epoch2 = HostExtensibleEnumTask::new(2, ConnectionLocality::Remote, host).unwrap();
    assert_eq!(epoch2.state(), HostTaskState::AwaitData);
    let outcome2 = epoch2.receive(&body).unwrap();
    assert_eq!(outcome2.epoch(), 2);
    epoch2.close();
    let host = epoch2.into_host();
    assert_eq!(host.committed_epochs.len(), 2);
    assert_eq!(host.cleared_epochs, vec![1, 2]);
}
