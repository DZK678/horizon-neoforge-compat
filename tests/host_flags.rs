use horizon_neoforge_compat::{
    codec::{Id, Phase, MAX_BODY},
    feature_flags::{
        channel_registrations, is_vanilla_flag, validate_ack, EnabledFeatureSource,
        FeatureFlagData, HostFeatureFlagHost, HostFlagInventoryState, HostFlagOffer,
        HostFlagPolicy, HostFlagProfile, HostFlagSnapshot, HostFlagTask, ImplementationLifetime,
        ImplementedFlagEntry, InventoryUnavailableReason, State, ACK_CHANNEL, DATA_CHANNEL,
        MAX_AUDIT_TAG, MAX_FLAGS, MAX_PROFILE_ID, VERSION,
    },
    loader::Loader,
    modded::{ConnectionProtocol, ModdedSetup, NetworkChannel, QUERY_CHANNEL, SETUP_CHANNEL},
    negotiation::Direction,
    Error, Result,
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
};

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}

fn flag_set(names: &[&str]) -> BTreeSet<Id> {
    names.iter().map(|n| id(n)).collect()
}

fn wire_body(names: &[&str]) -> Vec<u8> {
    FeatureFlagData {
        modded_flags: flag_set(names),
    }
    .encode()
    .unwrap()
}

fn lifetime(profile: &str, generation: u64) -> ImplementationLifetime {
    ImplementationLifetime::new("1.21.1", 767, "21.1.248", profile, generation).unwrap()
}

fn audited(name: &str, tag: &str) -> ImplementedFlagEntry {
    ImplementedFlagEntry::new(id(name), tag).unwrap()
}

fn setup_channels(names: &[&str]) -> Vec<u8> {
    ModdedSetup {
        phases: BTreeMap::from([(
            ConnectionProtocol::Configuration,
            names
                .iter()
                .map(|n| {
                    (
                        id(n),
                        NetworkChannel {
                            id: id(n),
                            chosen_version: VERSION.into(),
                        },
                    )
                })
                .collect(),
        )]),
    }
    .encode()
    .unwrap()
}

#[test]
fn implementation_lifetime_enforces_exact_baseline_and_bounds() {
    assert!(ImplementationLifetime::new("1.21.2", 767, "21.1.248", "horizon-stock", 1).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 768, "21.1.248", "horizon-stock", 1).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 767, "21.1.249", "horizon-stock", 1).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 767, "21.1.248", "horizon-stock", 0).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 767, "21.1.248", "", 1).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 767, "21.1.248", "   ", 1).is_err());
    assert!(ImplementationLifetime::new("1.21.1", 767, "21.1.248", "bad\nid", 1).is_err());
    assert!(ImplementationLifetime::new(
        "1.21.1",
        767,
        "21.1.248",
        "a".repeat(MAX_PROFILE_ID + 1),
        1
    )
    .is_err());

    let lt = lifetime("horizon-stock-21.1.248", 7);
    assert_eq!(lt.profile_id(), "horizon-stock-21.1.248");
    assert_eq!(lt.generation(), 7);
}

#[test]
fn implemented_flag_entry_rejects_vanilla_namespace_and_bad_audit_tags() {
    assert!(is_vanilla_flag(&id("minecraft:vanilla")));
    assert!(is_vanilla_flag(&id("vanilla")));
    assert!(!is_vanilla_flag(&id("demo:flag")));

    // Synthesized `minecraft:vanilla` or shorthand `vanilla` must never enter modded inventory.
    assert!(ImplementedFlagEntry::new(id("minecraft:vanilla"), "audit-1").is_err());
    assert!(ImplementedFlagEntry::new(id("vanilla"), "audit-1").is_err());
    assert!(ImplementedFlagEntry::new(id("minecraft:update_1_21"), "audit-1").is_err());

    // Audit tag validation.
    assert!(ImplementedFlagEntry::new(id("demo:flag"), "").is_err());
    assert!(ImplementedFlagEntry::new(id("demo:flag"), "   ").is_err());
    assert!(ImplementedFlagEntry::new(id("demo:flag"), "tag\x00bad").is_err());
    assert!(ImplementedFlagEntry::new(id("demo:flag"), "x".repeat(MAX_AUDIT_TAG + 1)).is_err());

    let entry = audited("demo:feature_a", "audit/demo-feature-a-v1");
    assert_eq!(entry.id(), &id("demo:feature_a"));
    assert_eq!(entry.semantics_audit_tag(), "audit/demo-feature-a-v1");
}

#[test]
fn snapshot_rejects_empty_implemented_duplicates_and_overbudget_sets() {
    let lt = lifetime("horizon-modded", 1);
    assert!(HostFlagSnapshot::implemented(lt.clone(), vec![]).is_err());
    assert!(HostFlagSnapshot::implemented(
        lt.clone(),
        vec![audited("demo:a", "t1"), audited("demo:a", "t2")]
    )
    .is_err());

    let too_many = (0..=MAX_FLAGS)
        .map(|i| audited(&format!("demo:f{i}"), "audit-bulk"))
        .collect();
    assert!(HostFlagSnapshot::implemented(lt.clone(), too_many).is_err());

    let too_large = (0..200)
        .map(|i| audited(&format!("demo:f{i}_{}", "z".repeat(200)), "audit-wide"))
        .collect();
    assert!(HostFlagSnapshot::implemented(lt, too_large).is_err());
}

#[test]
fn unavailable_inventory_never_creates_an_offer() {
    let lt = lifetime("horizon-unverified", 1);
    for reason in [
        InventoryUnavailableReason::NoAuthoritativeInventory,
        InventoryUnavailableReason::ProfileNotLoaded,
        InventoryUnavailableReason::UnverifiedSemantics,
        InventoryUnavailableReason::LifetimeExpired,
    ] {
        let host = HostFlagProfile::unavailable(lt.clone(), reason);
        match HostFlagTask::try_open(1, host, lt.clone()).unwrap() {
            HostFlagOffer::Disabled {
                reason: got,
                host: returned,
            } => {
                assert_eq!(got, reason);
                assert_eq!(returned.active_verified_epoch(), None);
            }
            HostFlagOffer::Active(_) => {
                panic!("unavailable inventory must never create an active offer")
            }
        }
    }
}

#[test]
fn restricted_empty_profile_enforces_empty_only_and_acknowledges_zero_body() {
    let lt = lifetime("horizon-restricted-empty", 1);
    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(42, host, lt.clone()).unwrap()
    else {
        panic!("expected active restricted-empty task");
    };
    assert_eq!(task.policy(), HostFlagPolicy::RestrictedEmptyOnly);
    assert_eq!(task.state(), State::AwaitData);
    assert!(!task.is_checked());

    let regs = task.registrations().unwrap();
    assert_eq!(regs.len(), 2);
    assert_eq!(regs[0].phase, Phase::Configuration);
    assert_eq!(regs[0].id, id(DATA_CHANNEL));
    assert_eq!(regs[0].version, VERSION);
    assert_eq!(regs[0].direction, Direction::Clientbound);
    assert!(regs[0].optional);
    assert_eq!(regs[1].id, id(ACK_CHANNEL));
    assert_eq!(regs[1].direction, Direction::Serverbound);
    assert_eq!(regs[1].max_body, 0);
    let direct = channel_registrations().unwrap();
    assert_eq!(regs.len(), direct.len());
    for (a, b) in regs.iter().zip(direct.iter()) {
        assert_eq!(a.phase, b.phase);
        assert_eq!(a.id, b.id);
        assert_eq!(a.version, b.version);
        assert_eq!(a.direction, b.direction);
        assert_eq!(a.optional, b.optional);
        assert_eq!(a.max_body, b.max_body);
    }

    // Exact empty equality produces exact zero-byte ack.
    let outcome = task.receive(&[0]).unwrap();
    assert_eq!(outcome.epoch(), 42);
    assert_eq!(outcome.lifetime(), &lt);
    assert_eq!(outcome.ack_channel(), &id(ACK_CHANNEL));
    assert!(outcome.ack_body().is_empty());
    assert!(validate_ack(outcome.ack_body()).is_ok());
    assert!(outcome.verified_flags().is_empty());
    assert!(task.is_checked());
    assert_eq!(
        task.host().active_verified_epoch(),
        Some((42, &BTreeSet::new()))
    );
}

#[test]
fn restricted_empty_refuses_without_active_enforcement_or_on_nonempty_remote() {
    let lt = lifetime("horizon-restricted-empty", 1);
    let mut unenforced = HostFlagProfile::restricted_empty(lt.clone());
    unenforced.revoke_enforcement();
    assert!(HostFlagTask::try_open(1, unenforced, lt.clone()).is_err());

    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(2, host, lt).unwrap() else {
        panic!("expected active task");
    };
    assert!(task.receive(&wire_body(&["othermod:flag"])).is_err());
    assert_eq!(task.state(), State::Failed);
    assert!(!task.is_checked());
    assert_eq!(task.host().active_verified_epoch(), None);
    assert_eq!(task.host().clear_count(), 1);
    // Terminal: subsequent valid `[0]` is still refused.
    assert!(task.receive(&[0]).is_err());
}

#[test]
fn audited_modded_profile_matches_exact_set_regardless_of_wire_order() {
    let lt = lifetime("horizon-modded", 3);
    let host = HostFlagProfile::audited_modded(
        lt.clone(),
        vec![
            audited("demo:alpha", "audit-alpha-v1"),
            audited("demo:beta", "audit-beta-v1"),
        ],
    )
    .unwrap();
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(10, host, lt.clone()).unwrap()
    else {
        panic!("expected active audited task");
    };
    assert_eq!(task.policy(), HostFlagPolicy::ImplementedSet);

    // Wire bytes in reverse order still match exact set equality.
    let wire = [
        2, 9, b'd', b'e', b'm', b'o', b':', b'b', b'e', b't', b'a', 10, b'd', b'e', b'm', b'o',
        b':', b'a', b'l', b'p', b'h', b'a',
    ];
    let outcome = task.receive(&wire).unwrap();
    assert!(outcome.ack_body().is_empty());
    assert_eq!(
        outcome.verified_flags(),
        &flag_set(&["demo:alpha", "demo:beta"])
    );
    assert!(task.is_checked());
    assert_eq!(
        task.host().active_verified_epoch(),
        Some((10, &flag_set(&["demo:alpha", "demo:beta"])))
    );

    // Mismatch in either direction (subset or extra) fails terminally.
    for remote in [
        vec![],
        vec!["demo:alpha"],
        vec!["demo:alpha", "demo:beta", "demo:gamma"],
    ] {
        let h = HostFlagProfile::audited_modded(
            lt.clone(),
            vec![
                audited("demo:alpha", "audit-alpha-v1"),
                audited("demo:beta", "audit-beta-v1"),
            ],
        )
        .unwrap();
        let HostFlagOffer::Active(mut t) = HostFlagTask::try_open(11, h, lt.clone()).unwrap()
        else {
            panic!("expected active task");
        };
        assert!(t.receive(&wire_body(&remote)).is_err());
        assert_eq!(t.state(), State::Failed);
        assert!(!t.is_checked());
        assert_eq!(t.host().active_verified_epoch(), None);
    }
}

#[test]
fn enabled_peer_and_world_features_never_mutate_inventory_and_enforce_boundaries() {
    // 1. Restricted empty profile: vanilla enabled features are allowed and do not
    //    mutate the empty modded inventory; any modded enabled feature is refused.
    let lt = lifetime("horizon-restricted-empty", 1);
    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(1, host, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    let vanilla = flag_set(&["minecraft:vanilla", "minecraft:update_1_21"]);
    task.observe_enabled_features(EnabledFeatureSource::PeerUpdateEnabledFeatures, &vanilla)
        .unwrap();
    task.observe_enabled_features(EnabledFeatureSource::LocalWorldState, &vanilla)
        .unwrap();
    assert!(task.expected_flags().is_empty());
    assert_eq!(
        task.observed_enabled(EnabledFeatureSource::PeerUpdateEnabledFeatures),
        Some(&vanilla)
    );
    // Exact empty equality still succeeds after observing vanilla features.
    assert!(task.receive(&[0]).is_ok());

    // Observing an unimplemented modded flag on restricted-empty fails closed.
    let host2 = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task2) = HostFlagTask::try_open(2, host2, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    assert!(task2
        .observe_enabled_features(
            EnabledFeatureSource::PeerUpdateEnabledFeatures,
            &flag_set(&["minecraft:vanilla", "demo:unimplemented"]),
        )
        .is_err());
    assert_eq!(task2.state(), State::Failed);
    assert!(task2.receive(&[0]).is_err());

    // 2. Audited modded profile: enabling only a subset of implemented flags (or
    //    only vanilla) does NOT shrink the complete implemented inventory.
    let lt2 = lifetime("horizon-modded", 2);
    let host3 = HostFlagProfile::audited_modded(
        lt2.clone(),
        vec![
            audited("demo:alpha", "audit-alpha"),
            audited("demo:beta", "audit-beta"),
        ],
    )
    .unwrap();
    let HostFlagOffer::Active(mut task3) = HostFlagTask::try_open(3, host3, lt2).unwrap() else {
        panic!("expected active task");
    };
    task3
        .observe_enabled_features(
            EnabledFeatureSource::PeerUpdateEnabledFeatures,
            &flag_set(&["minecraft:vanilla", "demo:alpha"]),
        )
        .unwrap();
    assert_eq!(
        task3.expected_flags(),
        &flag_set(&["demo:alpha", "demo:beta"])
    );
    // Remote sending only the currently-enabled subset (`demo:alpha`) MUST fail.
    assert!(task3.receive(&wire_body(&["demo:alpha"])).is_err());
    assert_eq!(task3.state(), State::Failed);
}

#[test]
fn enabled_features_over_budget_fails_closed() {
    let lt = lifetime("horizon-restricted-empty", 1);
    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(1, host, lt).unwrap() else {
        panic!("expected active task");
    };
    let too_many: BTreeSet<Id> = (0..=MAX_FLAGS)
        .map(|i| id(&format!("minecraft:f{i}")))
        .collect();
    assert_eq!(
        task.observe_enabled_features(EnabledFeatureSource::PeerUpdateEnabledFeatures, &too_many),
        Err(Error::Limit("enabled feature flags"))
    );
    assert_eq!(task.state(), State::Failed);
}

struct ControlledHost {
    lifetime: Rc<RefCell<ImplementationLifetime>>,
    inventory: Rc<RefCell<HostFlagInventoryState>>,
    enforced: Rc<Cell<bool>>,
    fail_apply: Rc<Cell<bool>>,
    panic_apply: Rc<Cell<bool>>,
    cleared_epochs: Rc<RefCell<Vec<u64>>>,
}
impl HostFeatureFlagHost for ControlledHost {
    fn implementation_lifetime(&self) -> Result<ImplementationLifetime> {
        Ok(self.lifetime.borrow().clone())
    }
    fn flag_inventory(&self) -> HostFlagInventoryState {
        self.inventory.borrow().clone()
    }
    fn enforce_empty_restriction(&self, lifetime: &ImplementationLifetime) -> Result<()> {
        if *self.lifetime.borrow() != *lifetime {
            return Err(Error::State("lifetime mismatch"));
        }
        if !self.enforced.get() {
            return Err(Error::State("enforcement disabled"));
        }
        Ok(())
    }
    fn enforce_modded_flag(&self, lifetime: &ImplementationLifetime, flag: &Id) -> Result<()> {
        if *self.lifetime.borrow() != *lifetime {
            return Err(Error::State("lifetime mismatch"));
        }
        if !self.enforced.get() {
            return Err(Error::State("enforcement disabled"));
        }
        match &*self.inventory.borrow() {
            HostFlagInventoryState::Known(snap) if snap.entries().contains_key(flag) => Ok(()),
            _ => Err(Error::Invalid("unimplemented flag")),
        }
    }
    fn apply_verified_flags(
        &mut self,
        _epoch: u64,
        lifetime: &ImplementationLifetime,
        _verified: &BTreeSet<Id>,
    ) -> Result<()> {
        if self.panic_apply.get() {
            panic!("simulated host apply panic");
        }
        if *self.lifetime.borrow() != *lifetime {
            return Err(Error::State("lifetime mismatch"));
        }
        if self.fail_apply.get() {
            return Err(Error::Handler("host refused verified flags".into()));
        }
        Ok(())
    }
    fn clear_flag_epoch(&mut self, epoch: u64) {
        self.cleared_epochs.borrow_mut().push(epoch);
    }
}

struct ControlledHarness {
    host: ControlledHost,
    lifetime: Rc<RefCell<ImplementationLifetime>>,
    inventory: Rc<RefCell<HostFlagInventoryState>>,
    enforced: Rc<Cell<bool>>,
    fail_apply: Rc<Cell<bool>>,
    panic_apply: Rc<Cell<bool>>,
    cleared: Rc<RefCell<Vec<u64>>>,
}

fn controlled(
    lt: ImplementationLifetime,
    snapshot_lt: ImplementationLifetime,
) -> ControlledHarness {
    let lifetime = Rc::new(RefCell::new(lt));
    let inventory = Rc::new(RefCell::new(HostFlagInventoryState::Known(
        HostFlagSnapshot::restricted_empty(snapshot_lt),
    )));
    let enforced = Rc::new(Cell::new(true));
    let fail_apply = Rc::new(Cell::new(false));
    let panic_apply = Rc::new(Cell::new(false));
    let cleared = Rc::new(RefCell::new(Vec::new()));
    let host = ControlledHost {
        lifetime: Rc::clone(&lifetime),
        inventory: Rc::clone(&inventory),
        enforced: Rc::clone(&enforced),
        fail_apply: Rc::clone(&fail_apply),
        panic_apply: Rc::clone(&panic_apply),
        cleared_epochs: Rc::clone(&cleared),
    };
    ControlledHarness {
        host,
        lifetime,
        inventory,
        enforced,
        fail_apply,
        panic_apply,
        cleared,
    }
}

#[test]
fn stale_or_mismatched_lifetime_and_snapshot_refuse_before_offer_and_mid_epoch() {
    let lt1 = lifetime("horizon-stock", 1);
    let lt2 = lifetime("horizon-stock", 2);

    // Mismatched expected lifetime refuses before any offer.
    let host = HostFlagProfile::restricted_empty(lt1.clone());
    assert!(HostFlagTask::try_open(1, host, lt2.clone()).is_err());

    // Host active on lt2 returning a stale snapshot from lt1 refuses before offer.
    let stale = controlled(lt2.clone(), lt1.clone());
    assert!(HostFlagTask::try_open(2, stale.host, lt2.clone()).is_err());

    // Mid-epoch lifetime rotation fails closed on receive.
    let h1 = controlled(lt1.clone(), lt1.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(3, h1.host, lt1.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    *h1.lifetime.borrow_mut() = lt2.clone();
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), State::Failed);
    assert!(!task.is_checked());
    assert_eq!(*h1.cleared.borrow(), vec![3]);

    // Post-check lifetime rotation immediately invalidates `is_checked()`.
    let h2 = controlled(lt1.clone(), lt1.clone());
    let HostFlagOffer::Active(mut task2) = HostFlagTask::try_open(4, h2.host, lt1).unwrap() else {
        panic!("expected active task");
    };
    let _outcome = task2.receive(&[0]).unwrap();
    assert!(task2.is_checked());
    *h2.lifetime.borrow_mut() = lt2;
    assert!(!task2.is_checked());
}

#[test]
fn mid_epoch_inventory_drift_or_revoked_enforcement_fails_closed() {
    let lt = lifetime("horizon-stock", 1);

    // Inventory drifting to Unavailable mid-epoch fails closed.
    let h1 = controlled(lt.clone(), lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(10, h1.host, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    *h1.inventory.borrow_mut() =
        HostFlagInventoryState::Unavailable(InventoryUnavailableReason::LifetimeExpired);
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), State::Failed);
    assert_eq!(*h1.cleared.borrow(), vec![10]);

    // Enforcement revoked mid-epoch fails closed.
    let h2 = controlled(lt.clone(), lt.clone());
    let HostFlagOffer::Active(mut task2) = HostFlagTask::try_open(11, h2.host, lt).unwrap() else {
        panic!("expected active task");
    };
    h2.enforced.set(false);
    assert!(task2.receive(&[0]).is_err());
    assert_eq!(task2.state(), State::Failed);
    assert_eq!(*h2.cleared.borrow(), vec![11]);
}

#[test]
fn host_apply_failure_and_panic_poison_task_and_emit_no_ack() {
    let lt = lifetime("horizon-stock", 1);

    // Returned Err from apply_verified_flags.
    let h1 = controlled(lt.clone(), lt.clone());
    h1.fail_apply.set(true);
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(20, h1.host, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    assert!(task.receive(&[0]).is_err());
    assert_eq!(task.state(), State::Failed);
    assert!(!task.is_checked());
    assert_eq!(*h1.cleared.borrow(), vec![20]);

    // Unwinding panic in apply_verified_flags poisons via PoisonGuard.
    let h2 = controlled(lt.clone(), lt.clone());
    h2.panic_apply.set(true);
    let HostFlagOffer::Active(mut task2) = HostFlagTask::try_open(21, h2.host, lt).unwrap() else {
        panic!("expected active task");
    };
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = task2.receive(&[0]);
    }));
    assert!(panicked.is_err());
    assert_eq!(task2.state(), State::Failed);
    assert!(!task2.is_checked());
    assert_eq!(*h2.cleared.borrow(), vec![21]);
    assert!(task2.receive(&[0]).is_err());
}

#[test]
fn ack_transport_failure_duplicate_malformed_close_and_reconnect() {
    let lt = lifetime("horizon-stock", 1);

    // Failed ack transport resets epoch and revokes checked state.
    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task) = HostFlagTask::try_open(30, host, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    let _outcome = task.receive(&[0]).unwrap();
    assert!(task.is_checked());
    task.on_ack_send_failed();
    assert_eq!(task.state(), State::Failed);
    assert!(!task.is_checked());
    assert_eq!(task.host().active_verified_epoch(), None);
    assert_eq!(task.host().clear_count(), 1);
    // Closing after failure is idempotent on clear_flag_epoch.
    task.close();
    task.close();
    assert_eq!(task.state(), State::Closed);
    assert_eq!(task.host().clear_count(), 1);

    // Duplicate delivery after Checked poisons and clears epoch.
    let host2 = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut task2) = HostFlagTask::try_open(31, host2, lt.clone()).unwrap()
    else {
        panic!("expected active task");
    };
    let _ = task2.receive(&[0]).unwrap();
    assert!(task2.receive(&[0]).is_err());
    assert_eq!(task2.state(), State::Failed);
    assert!(!task2.is_checked());
    assert_eq!(task2.host().active_verified_epoch(), None);

    // Malformed wire payloads poison task.
    for bad in [
        vec![],
        vec![0, 0],
        vec![255, 255, 255, 255, 15],
        vec![0; MAX_BODY + 1],
    ] {
        let h = HostFlagProfile::restricted_empty(lt.clone());
        let HostFlagOffer::Active(mut t) = HostFlagTask::try_open(32, h, lt.clone()).unwrap()
        else {
            panic!("expected active task");
        };
        assert!(t.receive(&bad).is_err());
        assert_eq!(t.state(), State::Failed);
        assert!(t.receive(&[0]).is_err());
    }

    // Reconnect requires a fresh task on the host; invalidating lifetime forces Unavailable.
    let mut returned = task.into_host();
    let lt_next = lifetime("horizon-stock", 2);
    returned.invalidate_lifetime(lt_next.clone());
    match HostFlagTask::try_open(33, returned, lt_next).unwrap() {
        HostFlagOffer::Disabled { reason, .. } => {
            assert_eq!(reason, InventoryUnavailableReason::LifetimeExpired);
        }
        HostFlagOffer::Active(_) => panic!("invalidated lifetime must not open an active offer"),
    }
}

#[test]
fn host_flag_inventory_wires_to_loader_without_unlocking_finish() {
    let lt = lifetime("horizon-restricted-empty", 1);
    let host = HostFlagProfile::restricted_empty(lt.clone());
    let HostFlagOffer::Active(mut host_task) = HostFlagTask::try_open(1, host, lt).unwrap() else {
        panic!("expected active host task");
    };

    // Pass the verified, host-enforced inventory into the real Loader task.
    let mut loader = Loader::new_with_feature_flags(
        "1.21.1",
        767,
        "21.1.248",
        vec![],
        host_task.expected_flags().clone(),
    )
    .unwrap();
    loader.receive(QUERY_CHANNEL, &[0]).unwrap();
    loader
        .receive(SETUP_CHANNEL, &setup_channels(&[DATA_CHANNEL, ACK_CHANNEL]))
        .unwrap();

    let loader_out = loader.receive(DATA_CHANNEL, &[0]).unwrap();
    let host_out = host_task.receive(&[0]).unwrap();
    assert_eq!(loader_out.len(), 1);
    assert_eq!(&loader_out[0].channel, host_out.ack_channel());
    assert_eq!(loader_out[0].body.as_slice(), host_out.ack_body());
    assert!(loader.feature_flags_checked());
    assert!(host_task.is_checked());

    // Successful host-backed feature-flag equality MUST NOT unlock production finish.
    assert!(loader.finish_configuration().is_err());
    assert!(!loader.feature_flags_checked());
}
