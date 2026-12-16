use horizon_neoforge_compat::{
    codec::{CommonRegister, Id, Phase},
    content_transaction::{
        AliasPolicy, ContentDependency, ContentDomain, ContentEntrySpec, ContentInventoryState,
        ContentInventoryUnavailableReason, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    },
    modded::{
        ConnectionProtocol, ModdedQuery, ModdedSetup, NetworkChannel, QUERY_CHANNEL, SETUP_CHANNEL,
    },
    registry::Snapshot,
    registry_sync::{
        self, FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        RegistrySyncHost, SyncLimits, SyncState,
    },
    task_order::{
        ConfigurationTaskBundle, ConfigurationTaskId, ConfigurationTaskRunner, TaskGraphPolicy,
        TaskOrderDeadlines, TaskRunnerState,
    },
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid identifier")
}

fn path(domain: ContentDomain, direction: PacketDirection, path_id: &str) -> PacketPath {
    PacketPath::new(domain, direction, path_id).expect("valid packet path")
}

fn entry(name: &str, local_id: u32, fp: u64, tag: &str) -> ContentEntrySpec {
    ContentEntrySpec::both_ways(name, local_id, fp, tag).expect("valid content entry")
}

fn snapshot_bytes(reg: &str, entries: &[(i32, &str)], aliases: &[(&str, &str)]) -> Vec<u8> {
    let snap = Snapshot {
        registry: id(reg),
        ids: entries.iter().map(|(k, v)| (*k, id(v))).collect(),
        aliases: aliases.iter().map(|(f, t)| (id(f), id(t))).collect(),
    };
    snap.encode().expect("valid snapshot encode")
}

fn start_bytes(regs: &[&str]) -> Vec<u8> {
    FrozenRegistrySyncStartPayload {
        to_access: regs.iter().map(|r| id(r)).collect(),
    }
    .encode()
    .expect("valid start encode")
}

fn completed_bytes() -> Vec<u8> {
    FrozenRegistrySyncCompletedPayload.encode()
}

/// Shared observable wrapper around [`PacketPathEndpoint`] so tests can inspect
/// live inbound/outbound packet paths and inject stage/activate failures or panics.
#[derive(Clone)]
struct ObservableEndpoint {
    inner: Rc<RefCell<ObservableEndpointState>>,
    path: PacketPath,
}

struct ObservableEndpointState {
    endpoint: PacketPathEndpoint,
    stage_calls: usize,
    activate_calls: usize,
    rollback_calls: Vec<u64>,
    revoke_calls: Vec<u64>,
    fail_stage: bool,
    fail_activate: bool,
    panic_stage: bool,
    panic_activate: bool,
    event_log: Rc<RefCell<Vec<String>>>,
}

impl ObservableEndpoint {
    fn new(path: PacketPath, event_log: Rc<RefCell<Vec<String>>>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(ObservableEndpointState {
                endpoint: PacketPathEndpoint::new(path.clone()),
                stage_calls: 0,
                activate_calls: 0,
                rollback_calls: Vec::new(),
                revoke_calls: Vec::new(),
                fail_stage: false,
                fail_activate: false,
                panic_stage: false,
                panic_activate: false,
                event_log,
            })),
            path,
        }
    }

    fn set_fail_stage(&self) {
        self.inner.borrow_mut().fail_stage = true;
    }

    fn set_fail_activate(&self) {
        self.inner.borrow_mut().fail_activate = true;
    }

    fn set_panic_stage(&self) {
        self.inner.borrow_mut().panic_stage = true;
    }

    fn set_panic_activate(&self) {
        self.inner.borrow_mut().panic_activate = true;
    }

    fn active_epoch(&self) -> Option<u64> {
        self.inner.borrow().endpoint.active_epoch()
    }

    fn has_staged(&self) -> bool {
        self.inner.borrow().endpoint.has_staged()
    }

    fn stage_calls(&self) -> usize {
        self.inner.borrow().stage_calls
    }

    fn activate_calls(&self) -> usize {
        self.inner.borrow().activate_calls
    }

    fn rollback_calls(&self) -> Vec<u64> {
        self.inner.borrow().rollback_calls.clone()
    }

    fn revoke_calls(&self) -> Vec<u64> {
        self.inner.borrow().revoke_calls.clone()
    }

    fn translate_inbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<(Id, u32, u64)> {
        let borrow = self.inner.borrow();
        let e = borrow
            .endpoint
            .translate_inbound(epoch, lifetime, server_id)?;
        Ok((e.id.clone(), e.local_id, e.semantic_fingerprint))
    }

    fn translate_outbound(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        local_id: u32,
    ) -> Result<(Id, i32, u64)> {
        let borrow = self.inner.borrow();
        let e = borrow
            .endpoint
            .translate_outbound(epoch, lifetime, local_id)?;
        Ok((e.id.clone(), e.server_id, e.semantic_fingerprint))
    }
}

impl ContentPacketPathConsumer for ObservableEndpoint {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        let mut s = self.inner.borrow_mut();
        s.stage_calls += 1;
        s.event_log
            .borrow_mut()
            .push(format!("stage:{}", self.path.path_id));
        if s.panic_stage {
            panic!("synthetic stage panic on {}", self.path.path_id);
        }
        if s.fail_stage {
            return Err(Error::Handler(format!(
                "synthetic stage failure on {}",
                self.path.path_id
            )));
        }
        s.endpoint.stage(epoch, table)
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        let mut s = self.inner.borrow_mut();
        s.activate_calls += 1;
        s.event_log
            .borrow_mut()
            .push(format!("activate:{}", self.path.path_id));
        if s.panic_activate {
            panic!("synthetic activate panic on {}", self.path.path_id);
        }
        if s.fail_activate {
            return Err(Error::Handler(format!(
                "synthetic activate failure on {}",
                self.path.path_id
            )));
        }
        s.endpoint.activate(epoch)
    }

    fn rollback(&mut self, epoch: u64) {
        let mut s = self.inner.borrow_mut();
        s.rollback_calls.push(epoch);
        s.event_log
            .borrow_mut()
            .push(format!("rollback:{}", self.path.path_id));
        s.endpoint.rollback(epoch);
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        let mut s = self.inner.borrow_mut();
        s.rollback_calls.push(epoch);
        s.event_log
            .borrow_mut()
            .push(format!("rollback:{}", self.path.path_id));
        s.endpoint.rollback_publication(epoch, publication_id);
    }

    fn finalize_commit(&mut self, epoch: u64) {
        self.inner.borrow_mut().endpoint.finalize_commit(epoch);
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        let mut s = self.inner.borrow_mut();
        s.revoke_calls.push(epoch);
        s.event_log
            .borrow_mut()
            .push(format!("revoke:{}", self.path.path_id));
        s.endpoint.revoke_epoch(epoch);
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        let mut s = self.inner.borrow_mut();
        s.revoke_calls.push(epoch);
        s.event_log
            .borrow_mut()
            .push(format!("revoke:{}", self.path.path_id));
        s.endpoint.revoke_publication(epoch, publication_id);
    }

    fn active_epoch(&self) -> Option<u64> {
        self.inner.borrow().endpoint.active_epoch()
    }

    fn has_staged(&self) -> bool {
        self.inner.borrow().endpoint.has_staged()
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        self.inner
            .borrow()
            .endpoint
            .verify_finalized(epoch, publication_id)
    }
}

struct MultiRegistryFixture {
    lifetime: ContentLifetime,
    inventory: SupportedContentInventory,
    block_in: ObservableEndpoint,
    block_out: ObservableEndpoint,
    item_in: ObservableEndpoint,
    item_out: ObservableEndpoint,
    comp_in: ObservableEndpoint,
    comp_out: ObservableEndpoint,
    entity_in: ObservableEndpoint,
    entity_out: ObservableEndpoint,
    event_log: Rc<RefCell<Vec<String>>>,
}

impl MultiRegistryFixture {
    fn build(generation: u64, allow_block_alias: bool) -> Self {
        let lifetime = ContentLifetime::baseline(generation, "horizon-modpack-profile")
            .expect("valid baseline lifetime");
        let event_log = Rc::new(RefCell::new(Vec::new()));

        let block_in_path = path(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "minecraft:level_chunk_with_light",
        );
        let block_out_path = path(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "minecraft:use_item_on",
        );
        let item_in_path = path(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "minecraft:container_set_slot",
        );
        let item_out_path = path(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "minecraft:container_click",
        );
        let comp_in_path = path(
            ContentDomain::DataComponentType,
            PacketDirection::Inbound,
            "minecraft:item_component_decode",
        );
        let comp_out_path = path(
            ContentDomain::DataComponentType,
            PacketDirection::Outbound,
            "minecraft:item_component_encode",
        );
        let entity_in_path = path(
            ContentDomain::EntityType,
            PacketDirection::Inbound,
            "minecraft:add_entity",
        );
        let entity_out_path = path(
            ContentDomain::EntityType,
            PacketDirection::Outbound,
            "minecraft:interact",
        );

        let block_alias_policy = if allow_block_alias {
            let mut map = BTreeMap::new();
            map.insert(id("create:legacy_andesite"), id("create:andesite_casing"));
            AliasPolicy::ExplicitMap(map)
        } else {
            AliasPolicy::RejectAll
        };

        let comp_spec = SupportedRegistrySpec::new(
            ContentDomain::DataComponentType,
            true,
            [comp_in_path.clone(), comp_out_path.clone()],
            [entry(
                "minecraft:custom_name",
                10,
                0xC001,
                "comp-custom-name",
            )],
            AliasPolicy::RejectAll,
        )
        .expect("comp spec");

        let item_spec = SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            [item_in_path.clone(), item_out_path.clone()],
            [
                entry("minecraft:stone", 100, 0x1001, "item-stone"),
                entry("create:andesite_casing", 101, 0x1002, "item-andesite").with_dependency(
                    ContentDependency::parse(
                        "minecraft:data_component_type",
                        "minecraft:custom_name",
                    )
                    .expect("dep"),
                ),
            ],
            AliasPolicy::RejectAll,
        )
        .expect("item spec");

        let block_spec = SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [block_in_path.clone(), block_out_path.clone()],
            [
                entry("minecraft:stone", 200, 0x2001, "block-stone"),
                entry("create:andesite_casing", 201, 0x2002, "block-andesite").with_dependency(
                    ContentDependency::parse("minecraft:item", "create:andesite_casing")
                        .expect("dep"),
                ),
            ],
            block_alias_policy,
        )
        .expect("block spec");

        let entity_spec = SupportedRegistrySpec::new(
            ContentDomain::EntityType,
            false,
            [entity_in_path.clone(), entity_out_path.clone()],
            [entry("minecraft:pig", 300, 0x3001, "entity-pig")],
            AliasPolicy::RejectAll,
        )
        .expect("entity spec");

        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![comp_spec, item_spec, block_spec, entity_spec],
        )
        .expect("valid inventory");

        Self {
            lifetime,
            inventory,
            block_in: ObservableEndpoint::new(block_in_path, event_log.clone()),
            block_out: ObservableEndpoint::new(block_out_path, event_log.clone()),
            item_in: ObservableEndpoint::new(item_in_path, event_log.clone()),
            item_out: ObservableEndpoint::new(item_out_path, event_log.clone()),
            comp_in: ObservableEndpoint::new(comp_in_path, event_log.clone()),
            comp_out: ObservableEndpoint::new(comp_out_path, event_log.clone()),
            entity_in: ObservableEndpoint::new(entity_in_path, event_log.clone()),
            entity_out: ObservableEndpoint::new(entity_out_path, event_log.clone()),
            event_log,
        }
    }

    fn make_host(&self) -> ContentTransactionHost {
        let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
            Box::new(self.block_in.clone()),
            Box::new(self.block_out.clone()),
            Box::new(self.item_in.clone()),
            Box::new(self.item_out.clone()),
            Box::new(self.comp_in.clone()),
            Box::new(self.comp_out.clone()),
            Box::new(self.entity_in.clone()),
            Box::new(self.entity_out.clone()),
        ];
        ContentTransactionHost::new(self.inventory.clone(), consumers).expect("valid host")
    }

    fn all_endpoints(&self) -> [&ObservableEndpoint; 8] {
        [
            &self.block_in,
            &self.block_out,
            &self.item_in,
            &self.item_out,
            &self.comp_in,
            &self.comp_out,
            &self.entity_in,
            &self.entity_out,
        ]
    }
}

#[test]
fn content_lifetime_enforces_exact_baseline_and_profile_bounds() {
    assert!(ContentLifetime::baseline(1, "horizon-21.1.248").is_ok());

    assert!(matches!(
        ContentLifetime::new("1.21.2", PROTOCOL, NEOFORGE, 1, "p"),
        Err(Error::UnsupportedBaseline { .. })
    ));
    assert!(matches!(
        ContentLifetime::new(MINECRAFT, 768, NEOFORGE, 1, "p"),
        Err(Error::UnsupportedBaseline { .. })
    ));
    assert!(matches!(
        ContentLifetime::new(MINECRAFT, PROTOCOL, "21.1.249", 1, "p"),
        Err(Error::UnsupportedBaseline { .. })
    ));
    assert_eq!(
        ContentLifetime::baseline(0, "p"),
        Err(Error::Invalid(
            "content lifetime generation must be non-zero"
        ))
    );
    assert_eq!(
        ContentLifetime::baseline(1, ""),
        Err(Error::Invalid("content profile id"))
    );
    assert_eq!(
        ContentLifetime::baseline(1, "has space"),
        Err(Error::Invalid("content profile id"))
    );
    assert_eq!(
        ContentLifetime::baseline(1, "a".repeat(129)),
        Err(Error::Limit("content profile id"))
    );
}

#[test]
fn unavailable_host_refuses_even_empty_registry_sync() {
    let host =
        ContentTransactionHost::unavailable(ContentInventoryUnavailableReason::HostNotInitialized);
    assert_eq!(
        host.inventory_state(),
        &ContentInventoryState::Unavailable(ContentInventoryUnavailableReason::HostNotInitialized)
    );
    assert!(host.supported_registries().is_err());

    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).expect("sync");
    let err = sync.start(&start_bytes(&[])).expect_err("must refuse");
    assert_eq!(err, Error::State("host content inventory is unavailable"));
    assert_eq!(sync.state(), SyncState::Poisoned);
}

#[test]
fn inventory_rejects_implicit_empty_and_known_empty_accepts_only_empty_sync() {
    let lifetime = ContentLifetime::baseline(1, "empty-profile").expect("lifetime");
    assert!(matches!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![]
        ),
        Err(Error::Invalid(_))
    ));

    let empty_inv =
        SupportedContentInventory::known_empty(lifetime, ContentTransactionLimits::default())
            .expect("known empty");
    let host = ContentTransactionHost::new(empty_inv.clone(), vec![]).expect("empty host");
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).expect("sync");
    sync.start(&start_bytes(&[])).expect("empty start ok");
    let ack = sync
        .complete(&completed_bytes())
        .expect("empty complete ok");
    assert_eq!(ack.epoch(), 1);
    assert!(sync.host().is_published());

    // Non-empty start must be refused against known-empty inventory.
    let host2 = ContentTransactionHost::new(empty_inv, vec![]).expect("empty host 2");
    let mut sync2 = RegistrySync::new(2, host2, SyncLimits::default()).expect("sync2");
    assert!(matches!(
        sync2.start(&start_bytes(&["minecraft:block"])),
        Err(Error::UnsupportedTask(_))
    ));
}

#[test]
fn inbound_only_chunk_decoder_or_outbound_only_registry_is_refused() {
    let lifetime = ContentLifetime::baseline(1, "one-way-check").expect("lifetime");

    // "A decoded chunk is not this" — inbound block decode without outbound block path MUST fail.
    let inbound_only_blocks = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        [path(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "minecraft:level_chunk_with_light",
        )],
        [entry("minecraft:stone", 1, 0xA1, "block-stone")],
        AliasPolicy::RejectAll,
    )
    .expect("spec struct");
    assert_eq!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![inbound_only_blocks],
        ),
        Err(Error::Invalid(
            "registry must declare both inbound and outbound packet paths"
        ))
    );

    // Outbound-only must also fail.
    let outbound_only_items = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        [path(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "minecraft:container_click",
        )],
        [entry("minecraft:stone", 1, 0xA2, "item-stone")],
        AliasPolicy::RejectAll,
    )
    .expect("spec struct");
    assert_eq!(
        SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![outbound_only_items],
        ),
        Err(Error::Invalid(
            "registry must declare both inbound and outbound packet paths"
        ))
    );
}

#[test]
fn one_way_entry_zero_fingerprint_and_invalid_audit_tag_are_refused() {
    let lifetime = ContentLifetime::baseline(1, "entry-checks").expect("lifetime");
    let paths = [
        path(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "minecraft:container_set_slot",
        ),
        path(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "minecraft:container_click",
        ),
    ];

    let mut inbound_only_entry = entry("minecraft:stone", 1, 0x11, "tag");
    inbound_only_entry.outbound_supported = false;
    let spec = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        paths.clone(),
        [inbound_only_entry],
        AliasPolicy::RejectAll,
    )
    .expect("spec");
    assert_eq!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![spec],
        ),
        Err(Error::Invalid(
            "content entry must support both inbound and outbound translation"
        ))
    );

    assert_eq!(
        ContentEntrySpec::both_ways("minecraft:stone", 1, 0, "tag"),
        Err(Error::Invalid(
            "content entry semantic_fingerprint must be non-zero"
        ))
    );
    assert_eq!(
        ContentEntrySpec::both_ways("minecraft:stone", 1, 1, ""),
        Err(Error::Invalid("content audit tag"))
    );
    assert_eq!(
        ContentEntrySpec::both_ways("minecraft:stone", 1, 1, "bad tag"),
        Err(Error::Invalid("content audit tag"))
    );
}

#[test]
fn inventory_rejects_duplicate_local_ids_dangling_dependencies_and_limits() {
    let lifetime = ContentLifetime::baseline(1, "inv-checks").expect("lifetime");
    let paths = [
        path(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "minecraft:container_set_slot",
        ),
        path(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "minecraft:container_click",
        ),
    ];

    // Duplicate local_id
    let dup_local = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        paths.clone(),
        [
            entry("minecraft:stone", 5, 0x1, "a"),
            entry("minecraft:dirt", 5, 0x2, "b"),
        ],
        AliasPolicy::RejectAll,
    )
    .expect("spec");
    assert!(matches!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![dup_local],
        ),
        Err(Error::Duplicate(_))
    ));

    // Self-dependency
    let self_dep = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        paths.clone(),
        [entry("minecraft:stone", 5, 0x1, "a").with_dependency(
            ContentDependency::parse("minecraft:item", "minecraft:stone").unwrap(),
        )],
        AliasPolicy::RejectAll,
    )
    .expect("spec");
    assert_eq!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![self_dep],
        ),
        Err(Error::Invalid("content entry cannot depend on itself"))
    );

    // Dangling cross-registry dependency
    let dangling = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        paths.clone(),
        [entry("minecraft:stone", 5, 0x1, "a").with_dependency(
            ContentDependency::parse("minecraft:block", "minecraft:stone").unwrap(),
        )],
        AliasPolicy::RejectAll,
    )
    .expect("spec");
    assert!(matches!(
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![dangling],
        ),
        Err(Error::Missing(_))
    ));

    // Tight entry budget
    let over_budget = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        paths,
        [
            entry("minecraft:stone", 1, 0x1, "a"),
            entry("minecraft:dirt", 2, 0x2, "b"),
        ],
        AliasPolicy::RejectAll,
    )
    .expect("spec");
    let tight = ContentTransactionLimits {
        max_total_entries: 1,
        ..ContentTransactionLimits::default()
    };
    assert_eq!(
        SupportedContentInventory::new(lifetime, tight, vec![over_budget]),
        Err(Error::Limit("content total entries"))
    );
}

#[test]
fn host_constructor_enforces_exact_consumer_coverage() {
    let fixture = MultiRegistryFixture::build(1, false);

    // Missing one outbound consumer fails closed.
    let incomplete: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
        Box::new(fixture.block_in.clone()),
        // fixture.block_out omitted!
        Box::new(fixture.item_in.clone()),
        Box::new(fixture.item_out.clone()),
        Box::new(fixture.comp_in.clone()),
        Box::new(fixture.comp_out.clone()),
        Box::new(fixture.entity_in.clone()),
        Box::new(fixture.entity_out.clone()),
    ];
    assert!(matches!(
        ContentTransactionHost::new(fixture.inventory.clone(), incomplete),
        Err(Error::Missing(_))
    ));

    // Orphan consumer not declared in inventory fails closed.
    let orphan_path = path(
        ContentDomain::MenuType,
        PacketDirection::Inbound,
        "minecraft:open_screen",
    );
    let with_orphan: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
        Box::new(fixture.block_in.clone()),
        Box::new(fixture.block_out.clone()),
        Box::new(fixture.item_in.clone()),
        Box::new(fixture.item_out.clone()),
        Box::new(fixture.comp_in.clone()),
        Box::new(fixture.comp_out.clone()),
        Box::new(fixture.entity_in.clone()),
        Box::new(fixture.entity_out.clone()),
        Box::new(PacketPathEndpoint::new(orphan_path)),
    ];
    assert_eq!(
        ContentTransactionHost::new(fixture.inventory.clone(), with_orphan).err(),
        Some(Error::Invalid(
            "packet path consumer not declared in supported content inventory"
        ))
    );
}

#[test]
fn happy_path_multi_registry_both_way_publication_and_round_trip_translation() {
    let fixture = MultiRegistryFixture::build(1, true);
    let host = fixture.make_host();
    let mut sync = RegistrySync::new(7, host, SyncLimits::default()).expect("sync");

    sync.start(&start_bytes(&[
        "minecraft:data_component_type",
        "minecraft:item",
        "minecraft:block",
        "minecraft:entity_type",
    ]))
    .expect("start");

    sync.snapshot(&snapshot_bytes(
        "minecraft:data_component_type",
        &[(50, "minecraft:custom_name")],
        &[],
    ))
    .expect("comp snapshot");
    sync.snapshot(&snapshot_bytes(
        "minecraft:item",
        &[(12, "minecraft:stone"), (99, "create:andesite_casing")],
        &[],
    ))
    .expect("item snapshot");
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(400, "minecraft:stone"), (401, "create:andesite_casing")],
        &[("create:legacy_andesite", "create:andesite_casing")],
    ))
    .expect("block snapshot");
    sync.snapshot(&snapshot_bytes(
        "minecraft:entity_type",
        &[(77, "minecraft:pig")],
        &[],
    ))
    .expect("entity snapshot");

    // Before complete(), ZERO consumers have been staged or activated.
    for ep in fixture.all_endpoints() {
        assert_eq!(ep.active_epoch(), None);
        assert_eq!(ep.stage_calls(), 0);
        assert_eq!(ep.activate_calls(), 0);
    }

    let ack = sync.complete(&completed_bytes()).expect("atomic commit");
    assert_eq!(ack.epoch(), 7);
    assert!(sync.host().is_published());
    assert_eq!(sync.host().state(), ContentTransactionState::Published);

    // Every inbound and outbound consumer is now active for epoch 7.
    for ep in fixture.all_endpoints() {
        assert_eq!(ep.active_epoch(), Some(7));
        assert!(!ep.has_staged());
        assert_eq!(ep.stage_calls(), 1);
        assert_eq!(ep.activate_calls(), 1);
    }

    // Both-way round-trip translation on live endpoints.
    assert_eq!(
        fixture
            .block_in
            .translate_inbound(7, &fixture.lifetime, 401)
            .expect("inbound block"),
        (id("create:andesite_casing"), 201, 0x2002)
    );
    assert_eq!(
        fixture
            .block_out
            .translate_outbound(7, &fixture.lifetime, 201)
            .expect("outbound block"),
        (id("create:andesite_casing"), 401, 0x2002)
    );
    assert_eq!(
        fixture
            .item_in
            .translate_inbound(7, &fixture.lifetime, 99)
            .expect("inbound item"),
        (id("create:andesite_casing"), 101, 0x1002)
    );
    assert_eq!(
        fixture
            .item_out
            .translate_outbound(7, &fixture.lifetime, 101)
            .expect("outbound item"),
        (id("create:andesite_casing"), 99, 0x1002)
    );

    // Verified alias is exposed explicitly, not via silent fallback.
    let snap = sync.host().active_snapshot().expect("active snapshot");
    let block_table = snap.table(&id("minecraft:block")).expect("block table");
    assert_eq!(
        block_table.resolve_alias(&id("create:legacy_andesite")),
        Some(&id("create:andesite_casing"))
    );

    // Fail-closed: unknown server/local IDs, wrong direction, wrong epoch, wrong lifetime.
    assert!(matches!(
        fixture
            .block_in
            .translate_inbound(7, &fixture.lifetime, 999),
        Err(Error::Missing(_))
    ));
    assert!(matches!(
        fixture
            .block_out
            .translate_outbound(7, &fixture.lifetime, 999),
        Err(Error::Missing(_))
    ));
    assert_eq!(
        fixture
            .block_in
            .translate_outbound(7, &fixture.lifetime, 201),
        Err(Error::State("outbound translation called on inbound path"))
    );
    assert_eq!(
        fixture
            .block_out
            .translate_inbound(7, &fixture.lifetime, 401),
        Err(Error::State("inbound translation called on outbound path"))
    );
    assert_eq!(
        fixture
            .block_in
            .translate_inbound(8, &fixture.lifetime, 401),
        Err(Error::State("packet path epoch or lifetime mismatch"))
    );
    let other_lifetime = ContentLifetime::baseline(2, "horizon-modpack-profile").unwrap();
    assert_eq!(
        fixture.block_in.translate_inbound(7, &other_lifetime, 401),
        Err(Error::State("packet path epoch or lifetime mismatch"))
    );
}

#[test]
fn validation_refusals_never_touch_consumers() {
    // 1. Missing required registry (minecraft:item omitted while minecraft:block & comp present).
    {
        let fixture = MultiRegistryFixture::build(1, false);
        let mut sync =
            RegistrySync::new(1, fixture.make_host(), SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:block",
        ]))
        .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(1, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp");
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(1, "minecraft:stone")],
            &[],
        ))
        .expect("block");
        assert!(matches!(
            sync.complete(&completed_bytes()),
            Err(Error::Missing(_))
        ));
        for ep in fixture.all_endpoints() {
            assert_eq!(ep.stage_calls(), 0);
            assert_eq!(ep.activate_calls(), 0);
            assert!(ep.revoke_calls().is_empty());
            assert_eq!(ep.active_epoch(), None);
        }
    }

    // 2. Unapproved alias under AliasPolicy::RejectAll.
    {
        let fixture = MultiRegistryFixture::build(1, false);
        let mut sync =
            RegistrySync::new(2, fixture.make_host(), SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:item",
            "minecraft:block",
        ]))
        .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(1, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp");
        sync.snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(1, "minecraft:stone"), (2, "create:andesite_casing")],
            &[],
        ))
        .expect("item");
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(1, "create:andesite_casing")],
            &[("create:legacy_andesite", "create:andesite_casing")],
        ))
        .expect("block");
        assert!(matches!(
            sync.complete(&completed_bytes()),
            Err(Error::UnsupportedTask(_))
        ));
        for ep in fixture.all_endpoints() {
            assert_eq!(ep.stage_calls(), 0);
            assert_eq!(ep.activate_calls(), 0);
            assert!(ep.revoke_calls().is_empty());
            assert_eq!(ep.active_epoch(), None);
        }
    }

    // 3. Cross-registry dependency missing in server's synced snapshot:
    //    server sends block `create:andesite_casing` without syncing item `create:andesite_casing`.
    {
        let fixture = MultiRegistryFixture::build(1, false);
        let mut sync =
            RegistrySync::new(3, fixture.make_host(), SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:item",
            "minecraft:block",
        ]))
        .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(1, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp");
        sync.snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(1, "minecraft:stone")],
            &[],
        ))
        .expect("item");
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(1, "create:andesite_casing")],
            &[],
        ))
        .expect("block");
        assert!(matches!(
            sync.complete(&completed_bytes()),
            Err(Error::Missing(_))
        ));
        for ep in fixture.all_endpoints() {
            assert_eq!(ep.stage_calls(), 0);
            assert_eq!(ep.activate_calls(), 0);
            assert!(ep.revoke_calls().is_empty());
            assert_eq!(ep.active_epoch(), None);
        }
    }

    // 4. Unknown server entry not in host inventory.
    {
        let fixture = MultiRegistryFixture::build(1, false);
        let mut sync =
            RegistrySync::new(4, fixture.make_host(), SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:item",
            "minecraft:block",
        ]))
        .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(1, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp");
        sync.snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(1, "minecraft:stone"), (2, "unknown:magic_sword")],
            &[],
        ))
        .expect("item");
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(1, "minecraft:stone")],
            &[],
        ))
        .expect("block");
        assert!(matches!(
            sync.complete(&completed_bytes()),
            Err(Error::UnsupportedTask(_))
        ));
        for ep in fixture.all_endpoints() {
            assert_eq!(ep.stage_calls(), 0);
            assert_eq!(ep.activate_calls(), 0);
            assert!(ep.revoke_calls().is_empty());
            assert_eq!(ep.active_epoch(), None);
        }
    }
}

#[test]
fn stage_failure_rolls_back_all_previously_staged_consumers_and_emits_no_ack() {
    let fixture = MultiRegistryFixture::build(1, false);
    // Outbound block consumer fails during stage (after earlier consumers already staged).
    fixture.block_out.set_fail_stage();
    let mut sync = RegistrySync::new(11, fixture.make_host(), SyncLimits::default()).expect("sync");

    sync.start(&start_bytes(&[
        "minecraft:data_component_type",
        "minecraft:item",
        "minecraft:block",
    ]))
    .expect("start");
    sync.snapshot(&snapshot_bytes(
        "minecraft:data_component_type",
        &[(1, "minecraft:custom_name")],
        &[],
    ))
    .expect("comp");
    sync.snapshot(&snapshot_bytes(
        "minecraft:item",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("item");
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("block");

    let err = sync
        .complete(&completed_bytes())
        .expect_err("stage failure must refuse commit");
    assert!(matches!(err, Error::Handler(_)));
    assert_eq!(sync.state(), SyncState::Poisoned);
    assert_eq!(sync.host().state(), ContentTransactionState::Poisoned);
    assert!(!sync.host().is_published());

    for ep in fixture.all_endpoints() {
        assert_eq!(ep.active_epoch(), None);
        assert!(!ep.has_staged());
        assert_eq!(ep.activate_calls(), 0);
    }
    assert_eq!(fixture.block_in.rollback_calls(), vec![11]);
    assert_eq!(fixture.block_out.rollback_calls(), vec![11]);
}

#[test]
fn activate_failure_rolls_back_already_activated_and_staged_consumers_in_reverse_order() {
    let fixture = MultiRegistryFixture::build(1, false);
    // Outbound block consumer fails during activate (after earlier consumers already activated!).
    fixture.block_out.set_fail_activate();
    let mut sync = RegistrySync::new(12, fixture.make_host(), SyncLimits::default()).expect("sync");

    sync.start(&start_bytes(&[
        "minecraft:data_component_type",
        "minecraft:item",
        "minecraft:block",
    ]))
    .expect("start");
    sync.snapshot(&snapshot_bytes(
        "minecraft:data_component_type",
        &[(1, "minecraft:custom_name")],
        &[],
    ))
    .expect("comp");
    sync.snapshot(&snapshot_bytes(
        "minecraft:item",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("item");
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("block");

    let err = sync
        .complete(&completed_bytes())
        .expect_err("activate failure must roll back all consumers");
    assert!(matches!(err, Error::Handler(_)));
    assert_eq!(sync.state(), SyncState::Poisoned);
    assert_eq!(sync.host().state(), ContentTransactionState::Poisoned);
    assert!(!sync.host().is_published());

    // Every consumer across all 3 synced registries (6 paths) must be rolled back
    // and have zero active or staged state.
    for ep in [
        &fixture.block_in,
        &fixture.block_out,
        &fixture.item_in,
        &fixture.item_out,
        &fixture.comp_in,
        &fixture.comp_out,
    ] {
        assert_eq!(ep.active_epoch(), None);
        assert!(!ep.has_staged());
        assert_eq!(ep.rollback_calls(), vec![12]);
    }
    // Verify rollback ran in reverse order of staging.
    let log = fixture.event_log.borrow();
    let staged: Vec<&str> = log
        .iter()
        .filter_map(|e| e.strip_prefix("stage:"))
        .collect();
    let rolled_back: Vec<&str> = log
        .iter()
        .filter_map(|e| e.strip_prefix("rollback:"))
        .collect();
    let mut expected_rollback = staged;
    expected_rollback.reverse();
    assert_eq!(rolled_back, expected_rollback);
}

#[test]
fn panic_during_stage_or_activate_rolls_back_all_touched_consumers() {
    for panic_in_activate in [false, true] {
        let fixture = MultiRegistryFixture::build(1, false);
        if panic_in_activate {
            fixture.item_out.set_panic_activate();
        } else {
            fixture.item_out.set_panic_stage();
        }
        let mut sync =
            RegistrySync::new(20, fixture.make_host(), SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:item",
            "minecraft:block",
        ]))
        .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(1, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp");
        sync.snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(1, "minecraft:stone")],
            &[],
        ))
        .expect("item");
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(1, "minecraft:stone")],
            &[],
        ))
        .expect("block");

        let panic_res = catch_unwind(AssertUnwindSafe(|| {
            let _ = sync.complete(&completed_bytes());
        }));
        assert!(panic_res.is_err(), "expected synthetic panic");
        assert_eq!(sync.state(), SyncState::Poisoned);
        assert_eq!(sync.failure(), None);
        assert_eq!(sync.host().state(), ContentTransactionState::Poisoned);
        assert!(!sync.host().is_published());

        for ep in fixture.all_endpoints() {
            assert_eq!(ep.active_epoch(), None);
            assert!(!ep.has_staged());
        }
    }
}

#[test]
fn lifetime_rotation_and_close_immediately_revoke_published_consumers() {
    let fixture = MultiRegistryFixture::build(1, false);
    let mut sync = RegistrySync::new(30, fixture.make_host(), SyncLimits::default()).expect("sync");
    sync.start(&start_bytes(&[
        "minecraft:data_component_type",
        "minecraft:item",
        "minecraft:block",
    ]))
    .expect("start");
    sync.snapshot(&snapshot_bytes(
        "minecraft:data_component_type",
        &[(1, "minecraft:custom_name")],
        &[],
    ))
    .expect("comp");
    sync.snapshot(&snapshot_bytes(
        "minecraft:item",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("item");
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(1, "minecraft:stone")],
        &[],
    ))
    .expect("block");
    let _ack = sync.complete(&completed_bytes()).expect("commit");
    assert_eq!(fixture.block_in.active_epoch(), Some(30));

    let mut host = sync.into_host();
    let rotated = ContentLifetime::baseline(2, "horizon-modpack-profile").unwrap();
    host.rotate_lifetime(rotated);
    assert!(!host.is_published());
    assert_eq!(host.state(), ContentTransactionState::Poisoned);
    assert!(host.active_snapshot().is_none());
    for ep in fixture.all_endpoints() {
        assert_eq!(ep.active_epoch(), None);
    }

    // Subsequent close/drop does not double-revoke or panic.
    host.close();
    drop(host);
    assert_eq!(fixture.block_in.revoke_calls(), vec![30]);
}

#[test]
fn task_order_runner_commits_content_and_revokes_on_later_stage_failure_and_reconnect() {
    let run_sync =
        |epoch: u64, base_t: u64, fixture: &MultiRegistryFixture| -> ConfigurationTaskRunner {
            let sync =
                RegistrySync::new(epoch, fixture.make_host(), SyncLimits::default()).expect("sync");
            let bundle = ConfigurationTaskBundle::new().with_registry_sync(sync);
            let policy = TaskGraphPolicy {
                required_tasks: BTreeSet::from([ConfigurationTaskId::SyncRegistries]),
                deadlines: TaskOrderDeadlines::default(),
            };
            let mut runner = ConfigurationTaskRunner::new(
                epoch, MINECRAFT, PROTOCOL, NEOFORGE, bundle, policy, base_t,
            )
            .expect("runner");

            let query = ModdedQuery {
                phases: BTreeMap::new(),
            }
            .encode()
            .expect("query encode");
            let _query_reply = runner
                .receive(QUERY_CHANNEL, &query, base_t + 10)
                .expect("query reply");
            let setup = ModdedSetup {
                phases: BTreeMap::from([(
                    ConnectionProtocol::Configuration,
                    BTreeMap::from([
                        (
                            id(registry_sync::START_CHANNEL),
                            NetworkChannel {
                                id: id(registry_sync::START_CHANNEL),
                                chosen_version: registry_sync::VERSION.into(),
                            },
                        ),
                        (
                            id(registry_sync::SNAPSHOT_CHANNEL),
                            NetworkChannel {
                                id: id(registry_sync::SNAPSHOT_CHANNEL),
                                chosen_version: registry_sync::VERSION.into(),
                            },
                        ),
                        (
                            id(registry_sync::COMPLETED_CHANNEL),
                            NetworkChannel {
                                id: id(registry_sync::COMPLETED_CHANNEL),
                                chosen_version: registry_sync::VERSION.into(),
                            },
                        ),
                    ]),
                )]),
            }
            .encode()
            .expect("setup encode");
            runner
                .receive(SETUP_CHANNEL, &setup, base_t + 20)
                .expect("setup ok");

            runner
                .receive(
                    registry_sync::START_CHANNEL,
                    &start_bytes(&[
                        "minecraft:data_component_type",
                        "minecraft:item",
                        "minecraft:block",
                    ]),
                    base_t + 30,
                )
                .expect("start ok");
            runner
                .receive(
                    registry_sync::SNAPSHOT_CHANNEL,
                    &snapshot_bytes(
                        "minecraft:data_component_type",
                        &[(5, "minecraft:custom_name")],
                        &[],
                    ),
                    base_t + 40,
                )
                .expect("comp ok");
            runner
                .receive(
                    registry_sync::SNAPSHOT_CHANNEL,
                    &snapshot_bytes("minecraft:item", &[(6, "minecraft:stone")], &[]),
                    base_t + 50,
                )
                .expect("item ok");
            runner
                .receive(
                    registry_sync::SNAPSHOT_CHANNEL,
                    &snapshot_bytes("minecraft:block", &[(7, "minecraft:stone")], &[]),
                    base_t + 60,
                )
                .expect("block ok");
            let acks = runner
                .receive(
                    registry_sync::COMPLETED_CHANNEL,
                    &completed_bytes(),
                    base_t + 70,
                )
                .expect("completed ok");
            assert_eq!(acks.len(), 1);
            assert_eq!(acks[0].channel, id(registry_sync::COMPLETED_CHANNEL));
            assert!(acks[0].body.is_empty());
            runner
        };

    // --- Epoch 1: publish content, then fail on a later-stage c:register while still active ---
    let fixture1 = MultiRegistryFixture::build(1, false);
    let mut runner1 = run_sync(1, 1_000, &fixture1);

    assert_eq!(runner1.state(), TaskRunnerState::Configuring);
    assert_eq!(fixture1.block_in.active_epoch(), Some(1));
    assert_eq!(fixture1.block_out.active_epoch(), Some(1));
    assert_eq!(
        fixture1
            .block_in
            .translate_inbound(1, &fixture1.lifetime, 7)
            .expect("in"),
        (id("minecraft:stone"), 200, 0x2001)
    );
    assert_eq!(
        fixture1
            .block_out
            .translate_outbound(1, &fixture1.lifetime, 200)
            .expect("out"),
        (id("minecraft:stone"), 7, 0x2001)
    );

    // Trigger a later-stage failure (c:register without c:version) on the live runner ->
    // must poison runner1 AND automatically revoke published content via clear_epoch!
    let bad_common_register = CommonRegister {
        version: 1,
        phase: Phase::Play,
        channels: BTreeSet::from([id("minecraft:brand")]),
    }
    .encode()
    .expect("encode");
    assert!(runner1
        .receive("c:register", &bad_common_register, 1_080)
        .is_err());
    assert_eq!(runner1.state(), TaskRunnerState::Failed);

    for ep in fixture1.all_endpoints() {
        assert_eq!(ep.active_epoch(), None);
    }
    assert_eq!(fixture1.block_in.revoke_calls(), vec![1]);
    assert_eq!(fixture1.block_out.revoke_calls(), vec![1]);

    // Dropping runner1 does not double-revoke epoch 1.
    drop(runner1);
    assert_eq!(fixture1.block_in.revoke_calls(), vec![1]);

    // --- Epoch 2 reconnect: fresh host & runner publish cleanly, then finish_configuration refuses ---
    let fixture2 = MultiRegistryFixture::build(2, false);
    let mut runner2 = run_sync(2, 2_000, &fixture2);

    assert_eq!(runner2.state(), TaskRunnerState::Configuring);
    assert_eq!(fixture2.block_in.active_epoch(), Some(2));
    assert_eq!(fixture2.block_out.active_epoch(), Some(2));
    assert_eq!(
        fixture2
            .block_in
            .translate_inbound(2, &fixture2.lifetime, 7)
            .expect("in ep2"),
        (id("minecraft:stone"), 200, 0x2001)
    );

    // Production finish refusal MUST remain intact even after content publication,
    // and must revoke epoch 2 across all published endpoints.
    assert!(runner2.finish_configuration(2_075).is_err());
    assert_eq!(runner2.state(), TaskRunnerState::Failed);
    for ep in fixture2.all_endpoints() {
        assert_eq!(ep.active_epoch(), None);
    }
    assert_eq!(fixture2.block_in.revoke_calls(), vec![2]);
    assert_eq!(fixture2.block_out.revoke_calls(), vec![2]);
}

#[test]
fn custom_domain_shadowing_builtin_is_refused() {
    let shadowed = ContentDomain::Custom(Id::parse("minecraft:item").expect("id"));
    assert!(matches!(shadowed.validate(), Err(Error::Invalid(_))));
    assert!(matches!(
        PacketPath::new(
            shadowed.clone(),
            PacketDirection::Inbound,
            "horizon:item_in",
        ),
        Err(Error::Invalid(_))
    ));

    // Even if PacketPath is constructed as a struct literal bypassing PacketPath::new,
    // SupportedContentInventory::new still rejects the shadowed Custom domain.
    let spec = SupportedRegistrySpec::new(
        shadowed.clone(),
        true,
        [
            PacketPath {
                domain: shadowed.clone(),
                direction: PacketDirection::Inbound,
                path_id: Id::parse("horizon:item_in").expect("id"),
            },
            PacketPath {
                domain: shadowed,
                direction: PacketDirection::Outbound,
                path_id: Id::parse("horizon:item_out").expect("id"),
            },
        ],
        [ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1111, "item:stone").expect("entry")],
        AliasPolicy::RejectAll,
    )
    .expect("spec");

    let life = ContentLifetime::baseline(1, "shadow-check").expect("lifetime");
    let err = SupportedContentInventory::new(life, ContentTransactionLimits::default(), vec![spec])
        .expect_err("Custom domain shadowing built-in minecraft:item must fail");
    assert!(matches!(err, Error::Invalid(_)));

    // Genuine non-builtin custom domain remains valid.
    let genuine_custom = ContentDomain::Custom(Id::parse("create:contraption_type").expect("id"));
    assert!(genuine_custom.validate().is_ok());
}

#[test]
fn packet_path_endpoint_mismatched_activate_and_rollback_to_prior_epoch() {
    let life = ContentLifetime::baseline(1, "endpoint-rollback").expect("lifetime");
    let in_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "horizon:item_in",
    )
    .expect("path");
    let out_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:item_out",
    )
    .expect("path");

    let build_table = |epoch: u64, server_id: i32| {
        let spec = SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            [in_path.clone(), out_path.clone()],
            [
                ContentEntrySpec::both_ways("minecraft:stone", 10, 0xABCD, "item:stone")
                    .expect("entry"),
            ],
            AliasPolicy::RejectAll,
        )
        .expect("spec");
        let inv = SupportedContentInventory::new(
            life.clone(),
            ContentTransactionLimits::default(),
            vec![spec],
        )
        .expect("inv");
        let host = ContentTransactionHost::new(
            inv,
            vec![
                Box::new(PacketPathEndpoint::new(in_path.clone())),
                Box::new(PacketPathEndpoint::new(out_path.clone())),
            ],
        )
        .expect("host");
        let mut sync = RegistrySync::new(epoch, host, SyncLimits::default()).expect("sync");
        sync.start(&start_bytes(&["minecraft:item"]))
            .expect("start");
        sync.snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(server_id, "minecraft:stone")],
            &[],
        ))
        .expect("snap");
        let _ = sync.complete(&completed_bytes()).expect("complete");
        sync.host()
            .active_snapshot()
            .expect("published")
            .table(&Id::parse("minecraft:item").expect("id"))
            .expect("item table")
            .clone()
    };

    let table_e1 = build_table(1, 100);
    let table_e2 = build_table(2, 200);

    let mut ep = PacketPathEndpoint::new(in_path);

    // Stage epoch 1, then call activate with wrong epoch 999: must fail WITHOUT dropping staged.
    ep.stage(1, &table_e1).expect("stage e1");
    assert!(ep.has_staged());
    assert!(matches!(ep.activate(999), Err(Error::State(_))));
    assert!(
        ep.has_staged(),
        "mismatched activate must preserve staged table"
    );
    assert_eq!(ep.active_epoch(), None);

    // Now activate epoch 1 for real and finalize commit.
    ep.activate(1).expect("activate e1");
    assert!(!ep.has_staged());
    assert_eq!(ep.active_epoch(), Some(1));
    ep.finalize_commit(1);
    assert_eq!(
        ep.translate_inbound(1, &life, 100)
            .expect("e1 lookup")
            .local_id,
        10
    );

    // Stage and activate epoch 2 on top of epoch 1, then roll back epoch 2:
    // rollback must restore epoch 1 cleanly.
    ep.stage(2, &table_e2).expect("stage e2");
    ep.activate(2).expect("activate e2");
    assert_eq!(ep.active_epoch(), Some(2));
    assert_eq!(
        ep.translate_inbound(2, &life, 200)
            .expect("e2 lookup")
            .local_id,
        10
    );

    ep.rollback(2);
    assert!(!ep.has_staged());
    assert_eq!(ep.active_epoch(), Some(1));
    assert_eq!(
        ep.translate_inbound(1, &life, 100)
            .expect("restored e1 lookup")
            .local_id,
        10
    );
    assert!(ep.translate_inbound(2, &life, 200).is_err());
}

#[test]
fn revoke_unrelated_epoch_preserves_published_host_and_optional_consumers_stay_untouched() {
    let life = ContentLifetime::baseline(1, "revoke-isolation").expect("lifetime");
    let log = Rc::new(RefCell::new(Vec::new()));

    let item_in_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "horizon:item_in",
    )
    .expect("path");
    let item_out_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:item_out",
    )
    .expect("path");
    let opt_in_path = PacketPath::new(
        ContentDomain::MenuType,
        PacketDirection::Inbound,
        "horizon:menu_in",
    )
    .expect("path");
    let opt_out_path = PacketPath::new(
        ContentDomain::MenuType,
        PacketDirection::Outbound,
        "horizon:menu_out",
    )
    .expect("path");

    let item_spec = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        [item_in_path.clone(), item_out_path.clone()],
        [
            ContentEntrySpec::both_ways("minecraft:stone", 10, 0xABCD, "item:stone")
                .expect("entry"),
        ],
        AliasPolicy::RejectAll,
    )
    .expect("item spec");
    let opt_spec = SupportedRegistrySpec::new(
        ContentDomain::MenuType,
        false,
        [opt_in_path.clone(), opt_out_path.clone()],
        [
            ContentEntrySpec::both_ways("minecraft:generic_9x3", 20, 0xBEEF, "menu:9x3")
                .expect("entry"),
        ],
        AliasPolicy::RejectAll,
    )
    .expect("opt spec");

    let inv = SupportedContentInventory::new(
        life.clone(),
        ContentTransactionLimits::default(),
        vec![item_spec, opt_spec],
    )
    .expect("inv");

    let item_in = ObservableEndpoint::new(item_in_path, log.clone());
    let item_out = ObservableEndpoint::new(item_out_path, log.clone());
    let opt_in = ObservableEndpoint::new(opt_in_path, log.clone());
    let opt_out = ObservableEndpoint::new(opt_out_path, log.clone());

    let host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(item_in.clone()),
            Box::new(item_out.clone()),
            Box::new(opt_in.clone()),
            Box::new(opt_out.clone()),
        ],
    )
    .expect("host");

    // Sync ONLY minecraft:item; leave optional minecraft:menu unsynced.
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).expect("sync");
    sync.start(&start_bytes(&["minecraft:item"]))
        .expect("start");
    sync.snapshot(&snapshot_bytes(
        "minecraft:item",
        &[(100, "minecraft:stone")],
        &[],
    ))
    .expect("snap");
    let _ = sync.complete(&completed_bytes()).expect("complete");

    let mut host = sync.into_host();
    assert_eq!(host.state(), ContentTransactionState::Published);
    assert!(host.is_published());
    assert!(host.active_snapshot().is_some());

    // Revoking an unrelated epoch (2) MUST NOT desynchronize the published epoch (1)
    // or touch any consumer.
    host.revoke_epoch(2);
    assert_eq!(host.state(), ContentTransactionState::Published);
    assert!(host.is_published());
    assert!(host.active_snapshot().is_some());
    assert_eq!(item_in.active_epoch(), Some(1));
    assert_eq!(item_out.active_epoch(), Some(1));
    assert!(item_in.revoke_calls().is_empty());
    assert!(item_out.revoke_calls().is_empty());
    assert_eq!(
        item_in
            .translate_inbound(1, &life, 100)
            .expect("still live")
            .1,
        10
    );

    // Revoking the active epoch (1) revokes ONLY the synced bound consumers;
    // the optional unsynced registry's consumers are never touched.
    host.revoke_epoch(1);
    assert_eq!(host.state(), ContentTransactionState::Revoked);
    assert!(!host.is_published());
    assert!(host.active_snapshot().is_none());
    assert_eq!(item_in.revoke_calls(), vec![1]);
    assert_eq!(item_out.revoke_calls(), vec![1]);
    assert_eq!(item_in.active_epoch(), None);
    assert_eq!(item_out.active_epoch(), None);

    assert_eq!(opt_in.stage_calls(), 0);
    assert_eq!(opt_in.activate_calls(), 0);
    assert!(opt_in.revoke_calls().is_empty());
    assert_eq!(opt_out.stage_calls(), 0);
    assert_eq!(opt_out.activate_calls(), 0);
    assert!(opt_out.revoke_calls().is_empty());

    // rotate_lifetime on an Unavailable host poisons the host while keeping current_lifetime None.
    let mut unavailable =
        ContentTransactionHost::unavailable(ContentInventoryUnavailableReason::HostNotInitialized);
    unavailable.rotate_lifetime(ContentLifetime::baseline(2, "rotated").expect("life"));
    assert_eq!(unavailable.state(), ContentTransactionState::Poisoned);
    assert!(unavailable.current_lifetime().is_none());
}

#[test]
fn cross_host_prepared_batch_substitution_and_ready_revoke_semantics() {
    use horizon_neoforge_compat::registry::Snapshot;
    use horizon_neoforge_compat::registry_sync::RegistrySyncHost;
    use std::collections::BTreeMap;

    let life = ContentLifetime::baseline(1, "shared-profile").expect("lifetime");
    let log_a = Rc::new(RefCell::new(Vec::new()));
    let log_b = Rc::new(RefCell::new(Vec::new()));

    let in_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "horizon:item_in",
    )
    .expect("path");
    let out_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:item_out",
    )
    .expect("path");

    // Host A supports minecraft:stone; Host B has the same ContentLifetime and PacketPaths
    // but only supports minecraft:dirt.
    let inv_a = SupportedContentInventory::new(
        life.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            [in_path.clone(), out_path.clone()],
            [
                ContentEntrySpec::both_ways("minecraft:stone", 10, 0x1111, "item:stone")
                    .expect("entry"),
            ],
            AliasPolicy::RejectAll,
        )
        .expect("spec a")],
    )
    .expect("inv a");

    let inv_b = SupportedContentInventory::new(
        life.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            [in_path.clone(), out_path.clone()],
            [
                ContentEntrySpec::both_ways("minecraft:dirt", 20, 0x2222, "item:dirt")
                    .expect("entry"),
            ],
            AliasPolicy::RejectAll,
        )
        .expect("spec b")],
    )
    .expect("inv b");

    let ep_b_in = ObservableEndpoint::new(in_path.clone(), log_b.clone());
    let ep_b_out = ObservableEndpoint::new(out_path.clone(), log_b.clone());

    let mut host_a = ContentTransactionHost::new(
        inv_a,
        vec![
            Box::new(ObservableEndpoint::new(in_path.clone(), log_a.clone())),
            Box::new(ObservableEndpoint::new(out_path.clone(), log_a.clone())),
        ],
    )
    .expect("host a");

    let mut host_b = ContentTransactionHost::new(
        inv_b,
        vec![Box::new(ep_b_in.clone()), Box::new(ep_b_out.clone())],
    )
    .expect("host b");

    // 1. Revoking an unrelated epoch (99) while Ready must NOT brick host_a.
    host_a.revoke_epoch(99);
    assert_eq!(host_a.state(), ContentTransactionState::Ready);

    let snap = Snapshot::decode(&snapshot_bytes(
        "minecraft:item",
        &[(100, "minecraft:stone")],
        &[],
    ))
    .expect("decode snap");
    let mut staged = BTreeMap::new();
    staged.insert(Id::parse("minecraft:item").expect("id"), snap);

    // Prepare on host_a for epoch 1, then attempt to substitute into host_b.
    let prepared_a = host_a.validate_content(1, &staged).expect("validate on a");
    let err = host_b
        .commit_atomically(1, prepared_a)
        .expect_err("cross-host batch substitution must be refused");
    assert!(matches!(err, Error::State(_)));
    assert_eq!(host_b.state(), ContentTransactionState::Poisoned);
    assert_eq!(ep_b_in.stage_calls(), 0);
    assert_eq!(ep_b_out.stage_calls(), 0);
    assert_eq!(ep_b_in.active_epoch(), None);

    // 2. rotate_lifetime on already-poisoned host_b preserves the original root-cause failure.
    let original_err = host_b.failure().expect("original failure").clone();
    host_b.rotate_lifetime(ContentLifetime::baseline(2, "shared-profile").expect("life 2"));
    assert_eq!(host_b.state(), ContentTransactionState::Poisoned);
    assert_eq!(host_b.failure(), Some(&original_err));

    // 3. host_a can still commit epoch 1 cleanly after revoking unrelated epoch 99.
    let prepared_a2 = host_a.validate_content(1, &staged).expect("validate on a2");
    host_a
        .commit_atomically(1, prepared_a2)
        .expect("commit epoch 1 on host_a");
    assert_eq!(host_a.state(), ContentTransactionState::Published);
    assert!(host_a.is_published());
}

#[test]
fn panic_isolation_in_finalize_commit_rollback_and_revoke() {
    use horizon_neoforge_compat::registry::Snapshot;
    use horizon_neoforge_compat::registry_sync::RegistrySyncHost;
    use std::collections::BTreeMap;

    struct CustomPanicConsumer {
        inner: ObservableEndpoint,
        panic_on_stage: bool,
        panic_on_rollback: bool,
        panic_on_finalize: bool,
        panic_on_revoke: bool,
    }

    impl ContentPacketPathConsumer for CustomPanicConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            if self.panic_on_stage {
                panic!("simulated stage panic");
            }
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
            if self.panic_on_rollback {
                panic!("simulated rollback panic");
            }
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
            if self.panic_on_rollback {
                panic!("simulated rollback panic");
            }
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            if self.panic_on_finalize {
                panic!("simulated finalize_commit panic");
            }
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
            if self.panic_on_revoke {
                panic!("simulated revoke_epoch panic");
            }
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
            if self.panic_on_revoke {
                panic!("simulated revoke_epoch panic");
            }
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let make_inv = |gen_id: u64, paths: &[PacketPath]| {
        SupportedContentInventory::new(
            ContentLifetime::baseline(gen_id, "panic-iso").expect("life"),
            ContentTransactionLimits::default(),
            vec![SupportedRegistrySpec::new(
                ContentDomain::Item,
                true,
                paths.iter().cloned(),
                [
                    ContentEntrySpec::both_ways("minecraft:stone", 10, 0x1111, "item:stone")
                        .expect("entry"),
                ],
                AliasPolicy::RejectAll,
            )
            .expect("spec")],
        )
        .expect("inv")
    };

    let p_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "horizon:a_in",
    )
    .expect("path");
    let p_out_1 = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:b_out",
    )
    .expect("path");
    let p_out_2 = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:c_out",
    )
    .expect("path");
    let paths = [p_in.clone(), p_out_1.clone(), p_out_2.clone()];

    let snap = Snapshot::decode(&snapshot_bytes(
        "minecraft:item",
        &[(100, "minecraft:stone")],
        &[],
    ))
    .expect("snap");
    let mut staged = BTreeMap::new();
    staged.insert(Id::parse("minecraft:item").expect("id"), snap);

    // (a) Panic inside finalize_commit: caught, all bound consumers revoked, host poisoned (failure == None), unwinds cleanly.
    {
        let log = Rc::new(RefCell::new(Vec::new()));
        let ep1 = ObservableEndpoint::new(p_in.clone(), log.clone());
        let ep2 = ObservableEndpoint::new(p_out_1.clone(), log.clone());
        let ep3 = ObservableEndpoint::new(p_out_2.clone(), log.clone());
        let mut host = ContentTransactionHost::new(
            make_inv(1, &paths),
            vec![
                Box::new(ep1.clone()),
                Box::new(CustomPanicConsumer {
                    inner: ep2.clone(),
                    panic_on_stage: false,
                    panic_on_rollback: false,
                    panic_on_finalize: true,
                    panic_on_revoke: false,
                }),
                Box::new(ep3.clone()),
            ],
        )
        .expect("host");
        let prepared = host.validate_content(1, &staged).expect("validate");
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = host.commit_atomically(1, prepared);
        }));
        assert!(res.is_err(), "finalize_commit panic must unwind");
        assert_eq!(host.state(), ContentTransactionState::Poisoned);
        assert!(!host.is_published());
        assert_eq!(host.failure(), None);
        assert_eq!(ep1.active_epoch(), None);
        assert_eq!(ep2.active_epoch(), None);
        assert_eq!(ep3.active_epoch(), None);
    }

    // (b) Panic inside rollback during unwind does not abort or block rollback of earlier consumers.
    {
        let log = Rc::new(RefCell::new(Vec::new()));
        let ep1 = ObservableEndpoint::new(p_in.clone(), log.clone());
        let ep2 = ObservableEndpoint::new(p_out_1.clone(), log.clone());
        let ep3 = ObservableEndpoint::new(p_out_2.clone(), log.clone());
        let mut host = ContentTransactionHost::new(
            make_inv(2, &paths),
            vec![
                Box::new(ep1.clone()),
                Box::new(CustomPanicConsumer {
                    inner: ep2.clone(),
                    panic_on_stage: false,
                    panic_on_rollback: true,
                    panic_on_finalize: false,
                    panic_on_revoke: false,
                }),
                Box::new(CustomPanicConsumer {
                    inner: ep3.clone(),
                    panic_on_stage: true,
                    panic_on_rollback: false,
                    panic_on_finalize: false,
                    panic_on_revoke: false,
                }),
            ],
        )
        .expect("host");
        let prepared = host.validate_content(2, &staged).expect("validate");
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = host.commit_atomically(2, prepared);
        }));
        assert!(
            res.is_err(),
            "stage panic must unwind without double-panic abort"
        );
        assert_eq!(host.state(), ContentTransactionState::Poisoned);
        assert_eq!(ep1.rollback_calls(), vec![2]);
        assert_eq!(ep2.rollback_calls(), vec![2]);
        assert_eq!(ep1.active_epoch(), None);
    }

    // (c) Panic inside revoke_epoch during close() does not abort or block revoking remaining consumers.
    {
        let log = Rc::new(RefCell::new(Vec::new()));
        let ep1 = ObservableEndpoint::new(p_in.clone(), log.clone());
        let ep2 = ObservableEndpoint::new(p_out_1.clone(), log.clone());
        let ep3 = ObservableEndpoint::new(p_out_2.clone(), log.clone());
        let mut host = ContentTransactionHost::new(
            make_inv(3, &paths),
            vec![
                Box::new(ep1.clone()),
                Box::new(CustomPanicConsumer {
                    inner: ep2.clone(),
                    panic_on_stage: false,
                    panic_on_rollback: false,
                    panic_on_finalize: false,
                    panic_on_revoke: true,
                }),
                Box::new(ep3.clone()),
            ],
        )
        .expect("host");
        let prepared = host.validate_content(3, &staged).expect("validate");
        host.commit_atomically(3, prepared).expect("commit");
        host.close();
        assert_eq!(host.state(), ContentTransactionState::Revoked);
        assert_eq!(ep1.active_epoch(), None);
        assert_eq!(ep2.active_epoch(), None);
        assert_eq!(ep3.active_epoch(), None);
        assert_eq!(ep1.revoke_calls(), vec![3]);
        assert_eq!(ep3.revoke_calls(), vec![3]);
    }
}

#[test]
fn published_host_reuse_dirty_consumer_and_step_panic_teardown() {
    use horizon_neoforge_compat::registry::Snapshot;
    use horizon_neoforge_compat::registry_sync::{RegistrySyncHost, SyncState};
    use std::collections::BTreeMap;

    // 1. Passing a consumer with a pre-existing active epoch to ContentTransactionHost::new fails closed.
    let fixture = MultiRegistryFixture::build(1, false);
    let mut sync1 =
        RegistrySync::new(1, fixture.make_host(), SyncLimits::default()).expect("sync1");
    sync1
        .start(&start_bytes(&[
            "minecraft:data_component_type",
            "minecraft:item",
            "minecraft:block",
        ]))
        .expect("start1");
    sync1
        .snapshot(&snapshot_bytes(
            "minecraft:data_component_type",
            &[(5, "minecraft:custom_name")],
            &[],
        ))
        .expect("comp1");
    sync1
        .snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(6, "minecraft:stone")],
            &[],
        ))
        .expect("item1");
    sync1
        .snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(7, "minecraft:stone")],
            &[],
        ))
        .expect("block1");
    let _ack = sync1.complete(&completed_bytes()).expect("complete1");
    assert_eq!(fixture.block_in.active_epoch(), Some(1));

    // Attempting to construct a new host with those already-active consumers MUST fail closed.
    let dirty_err = ContentTransactionHost::new(
        fixture.inventory.clone(),
        vec![
            Box::new(fixture.comp_in.clone()),
            Box::new(fixture.comp_out.clone()),
            Box::new(fixture.item_in.clone()),
            Box::new(fixture.item_out.clone()),
            Box::new(fixture.block_in.clone()),
            Box::new(fixture.block_out.clone()),
        ],
    )
    .err()
    .expect("dirty consumer with active epoch must be refused");
    assert!(matches!(dirty_err, Error::State(_)));

    // 2. Reusing a Published host in a second RegistrySync fails immediately at start()
    //    without revoking or disturbing epoch 1's live published snapshot and consumers.
    let published_host = sync1.into_host();
    assert_eq!(published_host.state(), ContentTransactionState::Published);
    let mut sync2 = RegistrySync::new(2, published_host, SyncLimits::default()).expect("sync2");
    let reuse_err = sync2
        .start(&start_bytes(&["minecraft:item"]))
        .expect_err("reusing Published host must fail immediately on start");
    assert!(matches!(reuse_err, Error::State(_)));
    assert_eq!(sync2.state(), SyncState::Poisoned);

    let host_after = sync2.into_host();
    assert_eq!(host_after.state(), ContentTransactionState::Published);
    assert!(host_after.is_published());
    assert_eq!(fixture.block_in.active_epoch(), Some(1));
    assert_eq!(fixture.block_out.active_epoch(), Some(1));
    assert!(fixture.block_in.revoke_calls().is_empty());

    // Explicit close still revokes epoch 1 cleanly.
    let published_table = host_after
        .active_snapshot()
        .expect("published snap")
        .table(&id("minecraft:block"))
        .expect("block table")
        .clone();
    drop(host_after);
    assert_eq!(fixture.block_in.active_epoch(), None);
    assert_eq!(fixture.block_in.revoke_calls(), vec![1]);

    // A consumer carrying an uncommitted staged table (with active_epoch == None) is also rejected on construction.
    let mut staged_ep = PacketPathEndpoint::new(fixture.block_in.path().clone());
    staged_ep
        .stage(1, &published_table)
        .expect("stage uncommitted table");
    assert_eq!(staged_ep.active_epoch(), None);
    assert!(staged_ep.has_staged());
    let staged_err = ContentTransactionHost::new(
        fixture.inventory.clone(),
        vec![
            Box::new(fixture.comp_in.clone()),
            Box::new(fixture.comp_out.clone()),
            Box::new(fixture.item_in.clone()),
            Box::new(fixture.item_out.clone()),
            Box::new(staged_ep),
            Box::new(fixture.block_out.clone()),
        ],
    )
    .err()
    .expect("pre-staged consumer must be refused");
    assert!(matches!(staged_err, Error::State(_)));

    // 3. RegistrySync::step unwinds cleanly when a custom host panics in validate_content:
    //    staged snapshots are cleared, clear_epoch is called once, and failure() stays None.
    struct PanicValidateHost {
        supported: BTreeSet<Id>,
        cleared: Vec<u64>,
    }
    impl RegistrySyncHost for PanicValidateHost {
        type Prepared = ();
        fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
            Ok(&self.supported)
        }
        fn validate_content(&self, _epoch: u64, _snapshots: &BTreeMap<Id, Snapshot>) -> Result<()> {
            panic!("simulated validate_content panic");
        }
        fn commit_atomically(&mut self, _epoch: u64, _prepared: ()) -> Result<()> {
            Ok(())
        }
        fn clear_epoch(&mut self, epoch: u64) {
            self.cleared.push(epoch);
        }
    }

    let panic_host = PanicValidateHost {
        supported: BTreeSet::from([id("minecraft:item")]),
        cleared: Vec::new(),
    };
    let mut sync3 = RegistrySync::new(3, panic_host, SyncLimits::default()).expect("sync3");
    sync3
        .start(&start_bytes(&["minecraft:item"]))
        .expect("start3");
    sync3
        .snapshot(&snapshot_bytes(
            "minecraft:item",
            &[(10, "minecraft:stone")],
            &[],
        ))
        .expect("snap3");
    assert_eq!(sync3.staged_count(), 1);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = sync3.complete(&completed_bytes());
    }));
    assert!(unwound.is_err(), "validate_content panic must unwind");
    assert_eq!(sync3.state(), SyncState::Poisoned);
    assert_eq!(sync3.failure(), None);
    assert_eq!(sync3.staged_count(), 0);
    assert_eq!(sync3.host().cleared, vec![3]);
}
