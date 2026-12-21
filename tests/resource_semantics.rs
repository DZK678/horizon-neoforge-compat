use horizon_neoforge_compat::{
    codec::{Id, Phase},
    content_transaction::{
        AliasPolicy, ContentDependency, ContentDomain, ContentEntrySpec, ContentLifetime,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PacketPathEndpoint, PublishedContentSnapshot, SupportedContentInventory,
        SupportedRegistrySpec,
    },
    items::{ItemNbt, ItemNbtString},
    loader::Loader,
    negotiation::Negotiation,
    recipes_tags::{
        ContentSurfaceCategory, ContentSurfaceDisposition, ContentSurfaceGate, SurfaceRequirement,
    },
    registry::Snapshot,
    registry_sync::RegistrySyncHost,
    resource_semantics::{
        validate_resource_pack_url, CertifiedKnownPack, ConsumerHandoffError,
        DatapackEntrySemanticValidator, DatapackSemanticDomain, HostResourceSemanticsInventory,
        ImplementedDomainProof, KnownPack, LocalPackRegistryEntry, MountedPackLease,
        PackFormatRange, PackKind, PackMetadata, PackOverlaySpec, PublishedDatapackState,
        ResolvedDatapackEntrySource, ResourceAssetDomain, ResourcePackAction,
        ResourcePackApplyOutcome, ResourcePackArchive, ResourcePackAsset, ResourcePackAssetMounter,
        ResourcePackHash, ResourcePackOfferToken, ResourcePackPopPacket, ResourcePackPushDecision,
        ResourcePackPushPacket, ResourcePackRejectionReason, ResourcePackResponsePacket,
        ResourcePackSemanticValidator, ResourceSemanticsConsumer, ResourceSemanticsEndpoint,
        ResourceSemanticsLimits, ResourceSemanticsSession, ResourceSemanticsUnavailableReason,
        ResourceSessionState, SelectKnownPacksPacket, Sha1Digest, Sha256Digest,
        VerifiedResourcePack, DATA_PACK_FORMAT_1_21_1, MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES,
        RESOURCE_PACK_FORMAT_1_21_1,
    },
    task_order::{ConfigurationTaskBundle, ConfigurationTaskRunner, TaskGraphPolicy},
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
    sync::Arc,
};

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid id")
}

fn nbt_compound(entries: &[(&str, &str)]) -> ItemNbt {
    ItemNbt::Compound(
        entries
            .iter()
            .map(|(k, v)| {
                (
                    ItemNbtString::from_utf8(k).unwrap(),
                    ItemNbt::String(ItemNbtString::from_utf8(v).unwrap()),
                )
            })
            .collect(),
    )
}

fn nbt_str(s: &str) -> ItemNbt {
    ItemNbt::String(ItemNbtString::from_utf8(s).unwrap())
}

fn lifetime(gen: u64) -> ContentLifetime {
    ContentLifetime::baseline(gen, "step24-test-profile").unwrap()
}

fn proof(fp: u64) -> ImplementedDomainProof {
    ImplementedDomainProof::new(fp, "step24-audit").unwrap()
}

fn datapack_meta(overlays: Vec<PackOverlaySpec>) -> PackMetadata {
    PackMetadata {
        kind: PackKind::DataPack,
        pack_format: DATA_PACK_FORMAT_1_21_1,
        supported_formats: Some(PackFormatRange {
            min_inclusive: 45,
            max_inclusive: 48,
        }),
        overlays,
    }
}

fn resource_meta(overlays: Vec<PackOverlaySpec>) -> PackMetadata {
    PackMetadata {
        kind: PackKind::ResourcePack,
        pack_format: RESOURCE_PACK_FORMAT_1_21_1,
        supported_formats: Some(PackFormatRange {
            min_inclusive: 32,
            max_inclusive: 34,
        }),
        overlays,
    }
}

fn pack_uuid(seed: u8) -> [u8; 16] {
    let mut out = [seed; 16];
    out[0] = 0x55;
    out[15] = seed;
    out
}

fn push_wire(
    id: [u8; 16],
    url: &str,
    hash: &str,
    required: bool,
    prompt: Option<ItemNbt>,
) -> Vec<u8> {
    ResourcePackPushPacket {
        id,
        url: url.to_owned(),
        hash: hash.to_owned(),
        required,
        prompt,
    }
    .encode(ResourceSemanticsLimits::default())
    .expect("valid push wire")
}

fn pop_wire(id: Option<[u8; 16]>) -> Vec<u8> {
    ResourcePackPopPacket { id }
        .encode(ResourceSemanticsLimits::default())
        .expect("valid pop wire")
}

fn sample_asset(
    path: &str,
    overlay_dir: Option<&str>,
    domain: ResourceAssetDomain,
    deps: Vec<(&str, &str)>,
) -> ResourcePackAsset {
    ResourcePackAsset {
        path: path.to_owned(),
        overlay_dir: overlay_dir.map(str::to_owned),
        domain,
        content_sha256: Sha256Digest::compute(path.as_bytes()),
        content_references: deps
            .into_iter()
            .map(|(r, e)| ContentDependency::parse(r, e).unwrap())
            .collect(),
        semantic_fingerprint: 7,
    }
}

fn sample_archive(
    bytes: &[u8],
    metadata: PackMetadata,
    assets: Vec<ResourcePackAsset>,
) -> ResourcePackArchive {
    ResourcePackArchive {
        raw_archive_bytes: bytes.to_vec(),
        metadata,
        assets,
    }
}

fn certified_pack(
    kp: KnownPack,
    seed: &[u8],
    domains: Vec<DatapackSemanticDomain>,
    overlays: Vec<PackOverlaySpec>,
    overlay_domains: BTreeMap<String, BTreeSet<DatapackSemanticDomain>>,
    local_entries: Vec<(&str, &str, ItemNbt, u64)>,
    deps: Vec<(&str, &str)>,
) -> CertifiedKnownPack {
    let mut local_registry_entries: BTreeMap<Id, BTreeMap<Id, LocalPackRegistryEntry>> =
        BTreeMap::new();
    for (reg, entry_id, data, fp) in local_entries {
        let reg_id = id(reg);
        let ent_id = id(entry_id);
        let entry =
            LocalPackRegistryEntry::new(reg_id.clone(), ent_id.clone(), data, fp, "local-entry")
                .unwrap();
        local_registry_entries
            .entry(reg_id)
            .or_default()
            .insert(ent_id, entry);
    }
    CertifiedKnownPack {
        known_pack: kp,
        metadata: datapack_meta(overlays),
        archive_sha256: Sha256Digest::compute(seed),
        contained_domains: domains.into_iter().collect(),
        overlay_domains,
        local_registry_entries,
        content_dependencies: deps
            .into_iter()
            .map(|(r, e)| ContentDependency::parse(r, e).unwrap())
            .collect(),
    }
}

fn commit_step19_snapshot(
    epoch: u64,
    lt: ContentLifetime,
) -> (ContentTransactionHost, PublishedContentSnapshot) {
    let block_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "rs:block_in",
    )
    .unwrap();
    let block_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "rs:block_out",
    )
    .unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "rs:item_in").unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "rs:item_out",
    )
    .unwrap();

    let block_spec = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        [block_in.clone(), block_out.clone()],
        [ContentEntrySpec::both_ways("minecraft:stone", 1, 11, "block-stone").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let item_spec = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        [item_in.clone(), item_out.clone()],
        [ContentEntrySpec::both_ways("minecraft:stick", 2, 22, "item-stick").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();

    let inv = SupportedContentInventory::new(
        lt,
        ContentTransactionLimits::default(),
        vec![block_spec, item_spec],
    )
    .unwrap();
    let mut host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(PacketPathEndpoint::new(block_in)),
            Box::new(PacketPathEndpoint::new(block_out)),
            Box::new(PacketPathEndpoint::new(item_in)),
            Box::new(PacketPathEndpoint::new(item_out)),
        ],
    )
    .unwrap();

    let mut snapshots = BTreeMap::new();
    snapshots.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: BTreeMap::from([(10, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    snapshots.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: BTreeMap::from([(20, id("minecraft:stick"))]),
            aliases: BTreeMap::new(),
        },
    );
    let batch = host.validate_content(epoch, &snapshots).unwrap();
    host.commit_atomically(epoch, batch).unwrap();
    let snap = host.active_snapshot().unwrap().clone();
    (host, snap)
}

fn default_resource_inventory(
    lt: ContentLifetime,
    limits: ResourceSemanticsLimits,
) -> HostResourceSemanticsInventory {
    let mut dp = BTreeMap::new();
    dp.insert(
        DatapackSemanticDomain::Tags(id("minecraft:block")),
        proof(1),
    );
    dp.insert(
        DatapackSemanticDomain::SyncedRegistryData(id("minecraft:damage_type")),
        proof(2),
    );
    let mut rp = BTreeMap::new();
    rp.insert(ResourceAssetDomain::Textures, proof(3));
    rp.insert(ResourceAssetDomain::Models, proof(4));
    rp.insert(ResourceAssetDomain::PackOverlays, proof(5));
    rp.insert(
        ResourceAssetDomain::NeoForgeCustomModelLoader(id("neoforge:obj")),
        proof(6),
    );
    let dyn_regs = BTreeSet::from([id("minecraft:damage_type")]);
    let req_content = BTreeSet::from([id("minecraft:block")]);
    HostResourceSemanticsInventory::new(lt, limits, dp, rp, dyn_regs, req_content, Vec::new())
        .unwrap()
}

struct RejectingDatapackValidator;
impl DatapackEntrySemanticValidator for RejectingDatapackValidator {
    fn validate_entry(
        &self,
        _registry: &Id,
        entry_id: &Id,
        _data: &ItemNbt,
        _source: &ResolvedDatapackEntrySource,
    ) -> Result<()> {
        if entry_id.as_str() == "minecraft:forbidden" {
            return Err(Error::Invalid("forbidden datapack entry"));
        }
        Ok(())
    }
}

struct RejectingPackValidator;
impl ResourcePackSemanticValidator for RejectingPackValidator {
    fn validate_pack(
        &self,
        _pack_id: [u8; 16],
        archive: &ResourcePackArchive,
        _snapshot: Option<&PublishedContentSnapshot>,
    ) -> Result<()> {
        if archive.assets.iter().any(|a| a.path.contains("bad")) {
            return Err(Error::Invalid("custom validator rejected asset"));
        }
        Ok(())
    }
}

#[derive(Default)]
struct FaultFlags {
    fail_dp_stage: bool,
    fail_dp_activate: bool,
    panic_dp_stage: bool,
    panic_dp_activate: bool,
    fail_rp_stage: bool,
    fail_rp_activate: bool,
    panic_rp_stage: bool,
    panic_rp_activate: bool,
    panic_rp_rollback: bool,
    panic_rp_pop: bool,
    rotate_on_dp_activate: Option<(Rc<RefCell<ContentTransactionHost>>, ContentLifetime)>,
    rotate_on_rp_activate: Option<(Rc<RefCell<ContentTransactionHost>>, ContentLifetime)>,
    leave_dirty_on_revoke: bool,
    dp_rollbacks: Vec<u64>,
    rp_rollbacks: Vec<(u64, [u8; 16])>,
    revokes: Vec<u64>,
}

#[derive(Default)]
struct MounterState {
    fail_mount: bool,
    fail_unmount: bool,
    leave_dirty_on_unmount: bool,
    fail_verify_clean: bool,
    unmount_calls: usize,
    mounted: BTreeMap<[u8; 16], (u64, Sha256Digest, MountedPackLease)>,
}

impl MounterState {
    fn can_serve(&self, pack_id: [u8; 16], epoch: u64, lt: &ContentLifetime) -> bool {
        self.mounted
            .get(&pack_id)
            .is_some_and(|(_, _, lease)| lease.is_live_for(epoch, lt))
    }
}

struct RecordingAssetMounter {
    state: Rc<RefCell<MounterState>>,
}

impl ResourcePackAssetMounter for RecordingAssetMounter {
    fn mount_verified_pack(
        &mut self,
        epoch: u64,
        pack: &VerifiedResourcePack,
        _archive: &ResourcePackArchive,
        lease: MountedPackLease,
    ) -> Result<()> {
        let mut st = self.state.borrow_mut();
        if st.fail_mount {
            return Err(Error::State("injected mount failure"));
        }
        st.mounted
            .insert(pack.id, (epoch, pack.semantic_digest, lease));
        Ok(())
    }

    fn unmount_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
        let mut st = self.state.borrow_mut();
        st.unmount_calls += 1;
        if st.fail_unmount {
            return Err(Error::State("recording asset mounter failed unmount"));
        }
        if st.leave_dirty_on_unmount {
            return Ok(());
        }
        match pack_id {
            Some(id) => {
                if st.mounted.get(&id).map(|(e, _, _)| *e) == Some(epoch) {
                    st.mounted.remove(&id);
                }
            }
            None => st.mounted.retain(|_, (e, _, _)| *e != epoch),
        }
        Ok(())
    }

    fn verify_pack_unmounted(&self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        if self
            .state
            .borrow()
            .mounted
            .get(&pack_id)
            .is_some_and(|(e, _, _)| *e == epoch)
        {
            Err(Error::State("recording asset mounter pack still mounted"))
        } else {
            Ok(())
        }
    }

    fn verify_epoch_unmounted(&self, epoch: u64) -> Result<()> {
        if self
            .state
            .borrow()
            .mounted
            .values()
            .any(|(e, _, _)| *e == epoch)
        {
            Err(Error::State("recording asset mounter epoch still mounted"))
        } else {
            Ok(())
        }
    }

    fn verify_clean_state(&self) -> Result<()> {
        let st = self.state.borrow();
        if st.fail_verify_clean {
            return Err(Error::State(
                "recording asset mounter injected clean-state failure",
            ));
        }
        if st.mounted.is_empty() {
            Ok(())
        } else {
            Err(Error::State("recording asset mounter left dirty"))
        }
    }
}

fn mounted_endpoint() -> ResourceSemanticsEndpoint {
    ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: Rc::new(RefCell::new(MounterState::default())),
    }))
}

struct FaultConsumer {
    inner: ResourceSemanticsEndpoint,
    flags: Rc<RefCell<FaultFlags>>,
}

impl FaultConsumer {
    fn new(flags: Rc<RefCell<FaultFlags>>) -> Self {
        Self {
            inner: mounted_endpoint(),
            flags,
        }
    }
}

impl ResourceSemanticsConsumer for FaultConsumer {
    fn stage_datapack_state(&mut self, epoch: u64, state: &PublishedDatapackState) -> Result<()> {
        let f = self.flags.borrow();
        if f.panic_dp_stage {
            panic!("injected dp stage panic");
        }
        if f.fail_dp_stage {
            return Err(Error::State("injected dp stage error"));
        }
        drop(f);
        self.inner.stage_datapack_state(epoch, state)
    }

    fn activate_datapack_state(&mut self, epoch: u64) -> Result<()> {
        let rotate = {
            let mut f = self.flags.borrow_mut();
            if f.panic_dp_activate {
                panic!("injected dp activate panic");
            }
            if f.fail_dp_activate {
                return Err(Error::State("injected dp activate error"));
            }
            f.rotate_on_dp_activate.take()
        };
        let res = self.inner.activate_datapack_state(epoch);
        if let Some((host, next_lt)) = rotate {
            host.borrow_mut().rotate_lifetime(next_lt);
        }
        res
    }

    fn rollback_datapack_state(&mut self, epoch: u64) {
        self.flags.borrow_mut().dp_rollbacks.push(epoch);
        self.inner.rollback_datapack_state(epoch);
    }

    fn stage_resource_pack(
        &mut self,
        epoch: u64,
        pack: &VerifiedResourcePack,
        archive: &ResourcePackArchive,
    ) -> Result<()> {
        let f = self.flags.borrow();
        if f.panic_rp_stage {
            panic!("injected rp stage panic");
        }
        if f.fail_rp_stage {
            return Err(Error::State("injected rp stage error"));
        }
        drop(f);
        self.inner.stage_resource_pack(epoch, pack, archive)
    }

    fn activate_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        let rotate = {
            let mut f = self.flags.borrow_mut();
            if f.panic_rp_activate {
                panic!("injected rp activate panic");
            }
            if f.fail_rp_activate {
                return Err(Error::State("injected rp activate error"));
            }
            f.rotate_on_rp_activate.take()
        };
        let res = self.inner.activate_resource_pack(epoch, pack_id);
        if let Some((host, next_lt)) = rotate {
            host.borrow_mut().rotate_lifetime(next_lt);
        }
        res
    }

    fn rollback_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        let should_panic = {
            let mut f = self.flags.borrow_mut();
            f.rp_rollbacks.push((epoch, pack_id));
            f.panic_rp_rollback
        };
        if should_panic {
            panic!("injected rp rollback panic");
        }
        self.inner.rollback_resource_pack(epoch, pack_id)
    }

    fn pop_resource_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
        if self.flags.borrow().panic_rp_pop {
            panic!("injected rp pop panic");
        }
        self.inner.pop_resource_pack(epoch, pack_id)
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        let dirty = {
            let mut f = self.flags.borrow_mut();
            f.revokes.push(epoch);
            f.leave_dirty_on_revoke
        };
        if !dirty {
            self.inner.revoke_epoch(epoch);
        }
    }

    fn verify_clean_state(&self) -> Result<()> {
        if self.flags.borrow().leave_dirty_on_revoke {
            return Err(Error::State("consumer left dirty on revoke"));
        }
        self.inner.verify_clean_state()
    }
}

fn accept_push<C: ResourceSemanticsConsumer>(
    sess: &mut ResourceSemanticsSession<C>,
    phase: Phase,
    wire: &[u8],
) -> ResourcePackOfferToken {
    match sess.handle_resource_pack_push(phase, wire).unwrap() {
        ResourcePackPushDecision::Accepted { offer, .. } => offer,
        other => panic!("expected Accepted resource pack push, got {other:?}"),
    }
}

#[test]
fn sha1_and_sha256_match_fips_180_4_vectors_and_boundary_lengths() {
    assert_eq!(
        Sha1Digest::compute(b"").to_hex(),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
    assert_eq!(
        Sha1Digest::compute(b"abc").to_hex(),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        Sha1Digest::compute(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq").to_hex(),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
    let million_a = vec![b'a'; 1_000_000];
    assert_eq!(
        Sha1Digest::compute(&million_a).to_hex(),
        "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
    );

    assert_eq!(
        Sha256Digest::compute(b"").to_hex(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        Sha256Digest::compute(b"abc").to_hex(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        Sha256Digest::compute(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq").to_hex(),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        Sha256Digest::compute(&million_a).to_hex(),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );

    // Block-boundary lengths (55, 56, 63, 64, 65) produce distinct non-zero digests.
    let mut s1 = BTreeSet::new();
    let mut s256 = BTreeSet::new();
    for len in [55usize, 56, 63, 64, 65] {
        let data = vec![0x42u8; len];
        let d1 = Sha1Digest::compute(&data);
        let d2 = Sha256Digest::compute(&data);
        assert!(!d1.is_zero() && !d2.is_zero());
        assert_eq!(Sha1Digest::parse_hex(&d1.to_hex()).unwrap(), d1);
        assert_eq!(Sha256Digest::parse_hex(&d2.to_hex()).unwrap(), d2);
        assert!(s1.insert(d1));
        assert!(s256.insert(d2));
    }

    assert!(Sha1Digest::parse_hex("abcd").is_err());
    assert!(Sha1Digest::parse_hex(&"z".repeat(40)).is_err());
    assert!(Sha256Digest::parse_hex("abcd").is_err());
    assert!(Sha256Digest::parse_hex(&"g".repeat(64)).is_err());
}

#[test]
fn known_pack_validation_and_select_known_packs_wire_roundtrip_and_rejections() {
    let limits = ResourceSemanticsLimits::default();
    let vanilla = KnownPack::vanilla_core_1_21_1();
    assert!(vanilla.is_vanilla_core_1_21_1());
    assert!(KnownPack::new("BadNS", "core", "1.21.1").is_err());
    assert!(KnownPack::new("minecraft", "../escape", "1.21.1").is_err());
    assert!(KnownPack::new("minecraft", "pack\\win", "1.21.1").is_err());
    assert!(KnownPack::new("minecraft", "core", "1.21 1").is_err());
    assert!(KnownPack::new("minecraft", "", "1.21.1").is_err());

    let pkt = SelectKnownPacksPacket {
        known_packs: vec![
            vanilla.clone(),
            KnownPack::new("example", "sub/pack_a", "2.0.0").unwrap(),
        ],
    };
    let wire = pkt.encode(limits).unwrap();
    assert_eq!(SelectKnownPacksPacket::decode(&wire, limits).unwrap(), pkt);

    // Duplicate pack rejected.
    let dup = SelectKnownPacksPacket {
        known_packs: vec![vanilla.clone(), vanilla],
    };
    assert!(matches!(dup.encode(limits), Err(Error::Duplicate(_))));

    // Trailing byte rejected.
    let mut trailing = wire.clone();
    trailing.push(0);
    assert!(matches!(
        SelectKnownPacksPacket::decode(&trailing, limits),
        Err(Error::Trailing)
    ));

    // Truncated packet rejected.
    assert!(matches!(
        SelectKnownPacksPacket::decode(&wire[..wire.len() - 1], limits),
        Err(Error::Truncated)
    ));

    // Oversized count rejected before allocation.
    let bad_count = [0xff, 0x03]; // VarInt 511 > MAX_KNOWN_PACKS (256)
    assert!(matches!(
        SelectKnownPacksPacket::decode(&bad_count, limits),
        Err(Error::Limit(_))
    ));
}

#[test]
fn registry_data_wire_roundtrip_and_rejections() {
    let limits = ResourceSemanticsLimits::default();
    let pkt = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:fall"),
                data: None,
            },
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:custom_burn"),
                data: Some(nbt_compound(&[("message_id", "burn")])),
            },
        ],
    };
    let wire = pkt.encode(limits).unwrap();
    assert_eq!(
        horizon_neoforge_compat::resource_semantics::RegistryDataPacket::decode(&wire, limits)
            .unwrap(),
        pkt
    );

    // Trailing byte rejected.
    let mut trailing = wire.clone();
    trailing.push(0x01);
    assert!(matches!(
        horizon_neoforge_compat::resource_semantics::RegistryDataPacket::decode(&trailing, limits),
        Err(Error::Trailing)
    ));

    // Truncated rejected.
    assert!(matches!(
        horizon_neoforge_compat::resource_semantics::RegistryDataPacket::decode(
            &wire[..wire.len() - 1],
            limits
        ),
        Err(Error::Truncated)
    ));

    // Duplicate entry rejected.
    let dup = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![pkt.entries[0].clone(), pkt.entries[0].clone()],
    };
    assert!(matches!(dup.encode(limits), Err(Error::Duplicate(_))));

    // Non-canonical boolean rejected.
    let mut non_canon = wire.clone();
    // Flip first entry's present bool (after registry id + count + entry id).
    let reg_len = 1 + "minecraft:damage_type".len();
    let entry_len = 1 + "minecraft:fall".len();
    non_canon[reg_len + 1 + entry_len] = 2;
    assert!(matches!(
        horizon_neoforge_compat::resource_semantics::RegistryDataPacket::decode(&non_canon, limits),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn resource_pack_push_pop_and_response_wire_roundtrips_and_rejections() {
    let limits = ResourceSemanticsLimits::default();
    let hash = Sha1Digest::compute(b"pack-data").to_hex();
    let pid = pack_uuid(1);

    let push = ResourcePackPushPacket {
        id: pid,
        url: "https://cdn.example.org/pack.zip".into(),
        hash,
        required: true,
        prompt: Some(nbt_str("Please load pack")),
    };
    let wire = push.encode(limits).unwrap();
    assert_eq!(ResourcePackPushPacket::decode(&wire, limits).unwrap(), push);

    // Invalid text-component prompt envelope (bare int) rejected.
    let bad_prompt = ResourcePackPushPacket {
        id: pid,
        url: "https://cdn.example.org/pack.zip".into(),
        hash: "".into(),
        required: false,
        prompt: Some(ItemNbt::Int(7)),
    };
    assert!(bad_prompt.encode(limits).is_err());

    // Pop Some and None.
    for pop_id in [Some(pid), None] {
        let pop = ResourcePackPopPacket { id: pop_id };
        let pw = pop.encode(limits).unwrap();
        assert_eq!(ResourcePackPopPacket::decode(&pw, limits).unwrap(), pop);
        let mut t = pw.clone();
        t.push(0);
        assert!(matches!(
            ResourcePackPopPacket::decode(&t, limits),
            Err(Error::Trailing)
        ));
    }

    // All 8 exact MC 1.21.1 action ordinals.
    let actions = [
        (0, ResourcePackAction::SuccessfullyLoaded, true),
        (1, ResourcePackAction::Declined, true),
        (2, ResourcePackAction::FailedDownload, true),
        (3, ResourcePackAction::Accepted, false),
        (4, ResourcePackAction::Downloaded, false),
        (5, ResourcePackAction::InvalidUrl, true),
        (6, ResourcePackAction::FailedReload, true),
        (7, ResourcePackAction::Discarded, true),
    ];
    for (ord, act, term) in actions {
        assert_eq!(ResourcePackAction::from_ordinal(ord).unwrap(), act);
        assert_eq!(act.is_terminal(), term);
        let resp = ResourcePackResponsePacket {
            id: pid,
            action: act,
        };
        let rw = resp.encode(limits).unwrap();
        assert_eq!(
            ResourcePackResponsePacket::decode(&rw, limits).unwrap(),
            resp
        );
    }
    assert!(ResourcePackAction::from_ordinal(8).is_err());
    assert!(ResourcePackAction::from_ordinal(-1).is_err());
}

#[test]
fn pack_metadata_validates_mc_1_21_1_formats_and_overlays() {
    let limits = ResourceSemanticsLimits::default();
    let dm = datapack_meta(vec![
        PackOverlaySpec {
            directory: "ov_121".into(),
            formats: PackFormatRange::single(48).unwrap(),
            is_neoforge_overlay: true,
        },
        PackOverlaySpec {
            directory: "ov_old".into(),
            formats: PackFormatRange::single(41).unwrap(),
            is_neoforge_overlay: false,
        },
    ]);
    dm.validate_for_1_21_1(&limits).unwrap();
    assert_eq!(
        dm.active_overlay_dirs_for_1_21_1(),
        BTreeSet::from(["ov_121"])
    );

    let rm = resource_meta(vec![]);
    rm.validate_for_1_21_1(&limits).unwrap();

    // Wrong format without supported_formats rejected.
    let wrong_fmt = PackMetadata {
        kind: PackKind::ResourcePack,
        pack_format: 32,
        supported_formats: None,
        overlays: vec![],
    };
    assert!(wrong_fmt.validate_for_1_21_1(&limits).is_err());

    // supported_formats excluding 34 rejected.
    let excluded = PackMetadata {
        kind: PackKind::ResourcePack,
        pack_format: 32,
        supported_formats: Some(PackFormatRange {
            min_inclusive: 30,
            max_inclusive: 33,
        }),
        overlays: vec![],
    };
    assert!(excluded.validate_for_1_21_1(&limits).is_err());

    // Duplicate overlay rejected.
    let dup_ov = resource_meta(vec![
        PackOverlaySpec {
            directory: "same".into(),
            formats: PackFormatRange::single(34).unwrap(),
            is_neoforge_overlay: false,
        },
        PackOverlaySpec {
            directory: "same".into(),
            formats: PackFormatRange::single(34).unwrap(),
            is_neoforge_overlay: false,
        },
    ]);
    assert!(matches!(
        dup_ov.validate_for_1_21_1(&limits),
        Err(Error::Duplicate(_))
    ));

    // Traversal overlay dir rejected.
    let trav_ov = resource_meta(vec![PackOverlaySpec {
        directory: "../bad".into(),
        formats: PackFormatRange::single(34).unwrap(),
        is_neoforge_overlay: false,
    }]);
    assert!(trav_ov.validate_for_1_21_1(&limits).is_err());
}

#[test]
fn resource_pack_url_hygiene_and_hash_policy() {
    assert!(validate_resource_pack_url("https://cdn.example.org/p.zip", false, 2048).is_ok());
    assert!(
        validate_resource_pack_url("https://cdn.example.org/my%20pack%2B1.zip", false, 2048)
            .is_ok()
    );
    assert!(validate_resource_pack_url("https://127.0.0.1:8443/p.zip", false, 2048).is_ok());
    assert!(validate_resource_pack_url("https://[::1]:8443/p.zip", false, 2048).is_ok());
    assert!(validate_resource_pack_url("http://cdn.example.org/p.zip", false, 2048).is_err());
    assert!(validate_resource_pack_url("http://cdn.example.org/p.zip", true, 2048).is_ok());
    for bad in [
        "",
        "file:///etc/passwd",
        "ftp://example.org/p.zip",
        "https://user:pass@example.org/p.zip",
        "https://example.org/../secret.zip",
        "https://example.org/./secret.zip",
        "https://example.org/%2e/secret.zip",
        "https://example.org/%2e%2e/secret.zip",
        "https://example.org/.%2e/secret.zip",
        "https://example.org/%2e./secret.zip",
        "https://example.org/%2E%2e/secret.zip",
        "https://example.org/a%2fb.zip",
        "https://example.org/a%5Cb.zip",
        "https://example.org/a%00b.zip",
        "https://example.org/a%2",
        "https://example.org/a%zz",
        "https://example.org/a\\b.zip",
        "https://example.org:0/p.zip",
        "https://example.org:99999/p.zip",
        "https://example.org:abc/p.zip",
        "https://999.999.999.999/p.zip",
        "https://example.org/has space.zip",
    ] {
        assert!(
            validate_resource_pack_url(bad, true, 2048).is_err(),
            "expected URL refusal for {bad}"
        );
    }

    assert!(ResourcePackHash::parse("", false).is_err());
    assert_eq!(
        ResourcePackHash::parse("", true).unwrap(),
        ResourcePackHash::None
    );
    let h = Sha1Digest::compute(b"ok").to_hex();
    assert_eq!(
        ResourcePackHash::parse(&h, false).unwrap(),
        ResourcePackHash::Sha1(Sha1Digest::compute(b"ok"))
    );
    assert!(ResourcePackHash::parse("deadbeef", false).is_err());
}

#[test]
fn inventory_refuses_implicit_empty_zero_hash_and_unimplemented_domains() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();

    // Implicitly empty refused.
    assert!(HostResourceSemanticsInventory::new(
        lt.clone(),
        limits,
        BTreeMap::new(),
        BTreeMap::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        Vec::new(),
    )
    .is_err());

    // Explicit known_empty allowed and claims nothing.
    let empty_inv = HostResourceSemanticsInventory::known_empty(lt.clone(), limits).unwrap();
    let mut sess =
        ResourceSemanticsSession::new(1, empty_inv, ResourceSemanticsEndpoint::new()).unwrap();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![KnownPack::vanilla_core_1_21_1()],
    }
    .encode(limits)
    .unwrap();
    let out = sess.handle_select_known_packs(&offer).unwrap();
    assert!(out.claimed.is_empty());
    assert_eq!(out.skipped_uncertified.len(), 1);

    // Matching name/version + SHA-256 with unimplemented root domain refused.
    let mut dp = BTreeMap::new();
    dp.insert(DatapackSemanticDomain::Recipes, proof(1));
    let unimpl_root = certified_pack(
        KnownPack::vanilla_core_1_21_1(),
        b"zip-bytes",
        vec![DatapackSemanticDomain::Advancements],
        vec![],
        BTreeMap::new(),
        vec![],
        vec![],
    );
    assert!(matches!(
        HostResourceSemanticsInventory::new(
            lt.clone(),
            limits,
            dp.clone(),
            BTreeMap::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            vec![unimpl_root],
        ),
        Err(Error::UnsupportedTask(_))
    ));

    // Active format-48 overlay with unimplemented domain refused.
    let mut ov_domains = BTreeMap::new();
    ov_domains.insert(
        "ov_121".into(),
        BTreeSet::from([DatapackSemanticDomain::Functions]),
    );
    let unimpl_ov = certified_pack(
        KnownPack::vanilla_core_1_21_1(),
        b"zip-bytes",
        vec![DatapackSemanticDomain::Recipes],
        vec![PackOverlaySpec {
            directory: "ov_121".into(),
            formats: PackFormatRange::single(48).unwrap(),
            is_neoforge_overlay: false,
        }],
        ov_domains,
        vec![],
        vec![],
    );
    assert!(matches!(
        HostResourceSemanticsInventory::new(
            lt.clone(),
            limits,
            dp.clone(),
            BTreeMap::new(),
            BTreeSet::new(),
            BTreeSet::new(),
            vec![unimpl_ov],
        ),
        Err(Error::UnsupportedTask(_))
    ));

    // Inactive format-47 overlay with unimplemented domain is accepted.
    let mut old_ov_domains = BTreeMap::new();
    old_ov_domains.insert(
        "ov_47".into(),
        BTreeSet::from([DatapackSemanticDomain::Functions]),
    );
    let inactive_ov = certified_pack(
        KnownPack::vanilla_core_1_21_1(),
        b"zip-bytes",
        vec![DatapackSemanticDomain::Recipes],
        vec![PackOverlaySpec {
            directory: "ov_47".into(),
            formats: PackFormatRange::single(47).unwrap(),
            is_neoforge_overlay: false,
        }],
        old_ov_domains,
        vec![],
        vec![],
    );
    assert!(HostResourceSemanticsInventory::new(
        lt.clone(),
        limits,
        dp.clone(),
        BTreeMap::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        vec![inactive_ov],
    )
    .is_ok());

    // Zero archive SHA-256 refused.
    let mut zero_hash = certified_pack(
        KnownPack::vanilla_core_1_21_1(),
        b"zip-bytes",
        vec![DatapackSemanticDomain::Recipes],
        vec![],
        BTreeMap::new(),
        vec![],
        vec![],
    );
    zero_hash.archive_sha256 = Sha256Digest::from_bytes([0u8; 32]);
    assert!(HostResourceSemanticsInventory::new(
        lt,
        limits,
        dp,
        BTreeMap::new(),
        BTreeSet::new(),
        BTreeSet::new(),
        vec![zero_hash],
    )
    .is_err());

    // Unavailable session refuses select_known_packs.
    let mut unavail = ResourceSemanticsSession::unavailable(
        1,
        ResourceSemanticsUnavailableReason::HashOnlyWithoutSemanticAudit,
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    assert!(unavail.handle_select_known_packs(&offer).is_err());
    assert_eq!(unavail.state(), ResourceSessionState::Failed);
}

#[test]
fn select_known_packs_claims_only_certified_subset_with_satisfied_dependencies() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());

    let p_ok = KnownPack::vanilla_core_1_21_1();
    let p_missing_dep = KnownPack::new("mod", "needs_missing", "1.0").unwrap();
    let p_uncertified = KnownPack::new("other", "unknown", "1.0").unwrap();

    let mut dp = BTreeMap::new();
    dp.insert(DatapackSemanticDomain::Recipes, proof(1));
    let inv = HostResourceSemanticsInventory::new(
        lt,
        limits,
        dp,
        BTreeMap::new(),
        BTreeSet::new(),
        BTreeSet::from([id("minecraft:block")]),
        vec![
            certified_pack(
                p_ok.clone(),
                b"ok",
                vec![DatapackSemanticDomain::Recipes],
                vec![],
                BTreeMap::new(),
                vec![],
                vec![("minecraft:block", "minecraft:stone")],
            ),
            certified_pack(
                p_missing_dep.clone(),
                b"missing",
                vec![DatapackSemanticDomain::Recipes],
                vec![],
                BTreeMap::new(),
                vec![],
                vec![("minecraft:block", "mod:not_published")],
            ),
        ],
    )
    .unwrap();

    let mut sess = ResourceSemanticsSession::new(1, inv, ResourceSemanticsEndpoint::new()).unwrap();
    sess.bind_content_snapshot(snap).unwrap();

    let offer = SelectKnownPacksPacket {
        known_packs: vec![p_ok.clone(), p_missing_dep.clone(), p_uncertified.clone()],
    }
    .encode(limits)
    .unwrap();
    let outcome = sess.handle_select_known_packs(&offer).unwrap();
    assert_eq!(outcome.claimed, vec![p_ok]);
    assert_eq!(
        outcome.skipped_uncertified,
        vec![p_missing_dep, p_uncertified]
    );
    assert_eq!(
        SelectKnownPacksPacket::decode(&outcome.response_wire, limits).unwrap(),
        outcome.response
    );

    // Duplicate select_known_packs poisons epoch.
    assert!(sess.handle_select_known_packs(&offer).is_err());
    assert_eq!(sess.state(), ResourceSessionState::Failed);
}

#[test]
fn registry_data_resolves_omitted_entries_with_stack_precedence_and_validates() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let kp_base = KnownPack::vanilla_core_1_21_1();
    let kp_overlay = KnownPack::new("example", "override_pack", "1.0.0").unwrap();

    let mut dp = BTreeMap::new();
    dp.insert(
        DatapackSemanticDomain::SyncedRegistryData(id("minecraft:damage_type")),
        proof(1),
    );
    let inv = HostResourceSemanticsInventory::new(
        lt.clone(),
        limits,
        dp,
        BTreeMap::new(),
        BTreeSet::from([id("minecraft:damage_type")]),
        BTreeSet::new(),
        vec![
            certified_pack(
                kp_base.clone(),
                b"base",
                vec![DatapackSemanticDomain::SyncedRegistryData(id(
                    "minecraft:damage_type",
                ))],
                vec![],
                BTreeMap::new(),
                vec![(
                    "minecraft:damage_type",
                    "minecraft:generic",
                    nbt_compound(&[("source", "base")]),
                    10,
                )],
                vec![],
            ),
            certified_pack(
                kp_overlay.clone(),
                b"overlay",
                vec![DatapackSemanticDomain::SyncedRegistryData(id(
                    "minecraft:damage_type",
                ))],
                vec![],
                BTreeMap::new(),
                vec![(
                    "minecraft:damage_type",
                    "minecraft:generic",
                    nbt_compound(&[("source", "overlay")]),
                    20,
                )],
                vec![],
            ),
        ],
    )
    .unwrap();

    let mut sess = ResourceSemanticsSession::new(1, inv, ResourceSemanticsEndpoint::new()).unwrap();
    sess.set_datapack_validator(Arc::new(RejectingDatapackValidator));
    let offer = SelectKnownPacksPacket {
        known_packs: vec![kp_base, kp_overlay.clone()],
    }
    .encode(limits)
    .unwrap();
    sess.handle_select_known_packs(&offer).unwrap();

    let rd = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:generic"),
                data: None,
            },
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:inline_custom"),
                data: Some(nbt_compound(&[("source", "wire")])),
            },
        ],
    }
    .encode(limits)
    .unwrap();
    let summary = sess.handle_registry_data(&rd).unwrap();
    assert_eq!(summary.total_entries, 2);
    assert_eq!(summary.resolved_from_known_packs, 1);
    assert_eq!(summary.inline_entries, 1);

    let published = sess.commit_datapack_state().unwrap();
    assert_eq!(published.registries.len(), 1);
    let ep = sess.consumer().unwrap();
    let resolved = ep
        .resolve_datapack_entry(
            1,
            &lt,
            &id("minecraft:damage_type"),
            &id("minecraft:generic"),
        )
        .unwrap();
    assert_eq!(resolved.data, nbt_compound(&[("source", "overlay")]));
    assert!(matches!(
        &resolved.source,
        ResolvedDatapackEntrySource::KnownPack {
            known_pack,
            semantic_fingerprint: 20,
            ..
        } if known_pack == &kp_overlay
    ));
}

#[test]
fn registry_data_fail_closed_on_unclaimed_missing_unsupported_order_and_duplicate() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let mk_session = || {
        let inv = default_resource_inventory(lt.clone(), limits);
        let mut s =
            ResourceSemanticsSession::new(1, inv, ResourceSemanticsEndpoint::new()).unwrap();
        s.bind_content_snapshot(snap.clone()).unwrap();
        s
    };

    let rd_omitted = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:generic"),
                data: None,
            },
        ],
    }
    .encode(limits)
    .unwrap();

    // Before select_known_packs.
    let mut s1 = mk_session();
    assert!(s1.handle_registry_data(&rd_omitted).is_err());
    assert_eq!(s1.state(), ResourceSessionState::Failed);

    // Zero claimed packs + omitted entry.
    let mut s2 = mk_session();
    let empty_offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    s2.handle_select_known_packs(&empty_offer).unwrap();
    assert!(matches!(
        s2.handle_registry_data(&rd_omitted),
        Err(Error::Missing(_))
    ));
    assert_eq!(s2.state(), ResourceSessionState::Failed);

    // Unsupported dynamic registry.
    let mut s3 = mk_session();
    s3.handle_select_known_packs(&empty_offer).unwrap();
    let unsup = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:biome"),
        entries: vec![],
    }
    .encode(limits)
    .unwrap();
    assert!(matches!(
        s3.handle_registry_data(&unsup),
        Err(Error::UnsupportedTask(_))
    ));

    // Duplicate registry packet & custom validator rejection.
    let mut s4 = mk_session();
    s4.set_datapack_validator(Arc::new(RejectingDatapackValidator));
    s4.handle_select_known_packs(&empty_offer).unwrap();
    let inline = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:ok"),
                data: Some(nbt_compound(&[("a", "b")])),
            },
        ],
    }
    .encode(limits)
    .unwrap();
    s4.handle_registry_data(&inline).unwrap();
    assert!(matches!(
        s4.handle_registry_data(&inline),
        Err(Error::Duplicate(_))
    ));

    let mut s5 = mk_session();
    s5.set_datapack_validator(Arc::new(RejectingDatapackValidator));
    s5.handle_select_known_packs(&empty_offer).unwrap();
    let forbidden = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:forbidden"),
                data: Some(nbt_compound(&[("a", "b")])),
            },
        ],
    }
    .encode(limits)
    .unwrap();
    assert!(s5.handle_registry_data(&forbidden).is_err());

    // Non-compound inline entry rejected.
    let mut s6 = mk_session();
    s6.handle_select_known_packs(&empty_offer).unwrap();
    let non_comp = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:bad"),
                data: Some(nbt_str("not-a-compound")),
            },
        ],
    }
    .encode(limits)
    .unwrap();
    assert!(matches!(
        s6.handle_registry_data(&non_comp),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn resource_pack_matching_hash_and_format_still_fails_reload_on_unimplemented_domain() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"matching-archive-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();

    // Case 1: unimplemented root domain (CoreShaders).
    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();
    let p1 = pack_uuid(1);
    let t1 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/p1.zip", &sha1, false, None),
    );
    let arch1 = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/shaders/core/foo.json",
            None,
            ResourceAssetDomain::CoreShaders,
            vec![],
        )],
    );
    match sess.verify_and_apply_resource_pack(t1, &arch1).unwrap() {
        ResourcePackApplyOutcome::Rejected {
            reason,
            responses,
            epoch_poisoned,
            ..
        } => {
            assert_eq!(
                reason,
                ResourcePackRejectionReason::UnsupportedResourceDomain(
                    ResourceAssetDomain::CoreShaders
                )
            );
            assert_eq!(
                responses.iter().map(|r| r.action).collect::<Vec<_>>(),
                vec![
                    ResourcePackAction::Downloaded,
                    ResourcePackAction::FailedReload
                ]
            );
            assert!(!epoch_poisoned);
        }
        ResourcePackApplyOutcome::Applied { .. } | ResourcePackApplyOutcome::StaleOffer { .. } => {
            panic!("must not forge pack support")
        }
    }

    // Case 2: unimplemented NeoForge custom model loader.
    let p2 = pack_uuid(2);
    let t2 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p2, "https://cdn.example.org/p2.zip", &sha1, false, None),
    );
    let arch2 = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/mod/models/item/x.json",
            None,
            ResourceAssetDomain::NeoForgeCustomModelLoader(id("mod:custom_loader")),
            vec![],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t2, &arch2).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::UnsupportedResourceDomain(
                ResourceAssetDomain::NeoForgeCustomModelLoader(_)
            ),
            ..
        }
    ));

    // Case 3: active format-34 overlay with unimplemented domain (Fonts).
    let p3 = pack_uuid(3);
    let t3 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p3, "https://cdn.example.org/p3.zip", &sha1, false, None),
    );
    let arch3 = sample_archive(
        raw,
        resource_meta(vec![PackOverlaySpec {
            directory: "ov_34".into(),
            formats: PackFormatRange::single(34).unwrap(),
            is_neoforge_overlay: true,
        }]),
        vec![sample_asset(
            "assets/minecraft/font/default.json",
            Some("ov_34"),
            ResourceAssetDomain::Fonts,
            vec![],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t3, &arch3).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::UnsupportedResourceDomain(
                ResourceAssetDomain::Fonts
            ),
            ..
        }
    ));

    // Case 4: active overlay when PackOverlays attestation is missing.
    let mut rp = BTreeMap::new();
    rp.insert(ResourceAssetDomain::Textures, proof(1));
    let no_ov_inv = HostResourceSemanticsInventory::new(
        lt,
        limits,
        BTreeMap::new(),
        rp,
        BTreeSet::new(),
        BTreeSet::new(),
        vec![],
    )
    .unwrap();
    let mut s_no_ov = ResourceSemanticsSession::new(1, no_ov_inv, mounted_endpoint()).unwrap();
    let p4 = pack_uuid(4);
    let t4 = accept_push(
        &mut s_no_ov,
        Phase::Configuration,
        &push_wire(p4, "https://cdn.example.org/p4.zip", &sha1, true, None),
    );
    let arch4 = sample_archive(
        raw,
        resource_meta(vec![PackOverlaySpec {
            directory: "ov_34".into(),
            formats: PackFormatRange::single(34).unwrap(),
            is_neoforge_overlay: false,
        }]),
        vec![sample_asset(
            "assets/minecraft/textures/block/stone.png",
            Some("ov_34"),
            ResourceAssetDomain::Textures,
            vec![],
        )],
    );
    match s_no_ov.verify_and_apply_resource_pack(t4, &arch4).unwrap() {
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::UnsupportedOverlay,
            epoch_poisoned: true,
            ..
        } => {}
        _ => panic!("expected UnsupportedOverlay poison"),
    }
    assert_eq!(s_no_ov.state(), ResourceSessionState::Failed);
}

#[test]
fn resource_pack_inactive_overlay_ignored_and_builtin_neoforge_loader_supported() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"valid-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    let pid = pack_uuid(10);
    let tok = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(pid, "https://cdn.example.org/good.zip", &sha1, true, None),
    );

    let arch = sample_archive(
        raw,
        resource_meta(vec![PackOverlaySpec {
            directory: "ov_32".into(),
            formats: PackFormatRange::single(32).unwrap(),
            is_neoforge_overlay: false,
        }]),
        vec![
            sample_asset(
                "assets/minecraft/models/item/obj_item.json",
                None,
                ResourceAssetDomain::NeoForgeCustomModelLoader(id("neoforge:obj")),
                vec![("minecraft:block", "minecraft:stone")],
            ),
            // Inactive format-32 overlay with unimplemented domain is ignored.
            sample_asset(
                "assets/minecraft/shaders/core/old.json",
                Some("ov_32"),
                ResourceAssetDomain::CoreShaders,
                vec![],
            ),
        ],
    );
    match sess.verify_and_apply_resource_pack(tok, &arch).unwrap() {
        ResourcePackApplyOutcome::Applied { pack, responses } => {
            assert_eq!(pack.sha1, Sha1Digest::compute(raw));
            assert_eq!(pack.sha256, Sha256Digest::compute(raw));
            assert_eq!(
                responses.iter().map(|r| r.action).collect::<Vec<_>>(),
                vec![
                    ResourcePackAction::Downloaded,
                    ResourcePackAction::SuccessfullyLoaded
                ]
            );
        }
        ResourcePackApplyOutcome::Rejected { reason, .. } => {
            panic!("unexpected rejection: {reason:?}")
        }
        ResourcePackApplyOutcome::StaleOffer { offer } => {
            panic!("unexpected stale offer: {offer:?}")
        }
    }
}

#[test]
fn resource_pack_content_references_validator_and_hash_mismatch() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"pack-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    sess.set_resource_pack_validator(Arc::new(RejectingPackValidator));

    // Missing content reference.
    let p1 = pack_uuid(1);
    let t1 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/p1.zip", &sha1, false, None),
    );
    let arch_missing = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/textures/block/missing.png",
            None,
            ResourceAssetDomain::Textures,
            vec![("minecraft:block", "mod:unknown_block")],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t1, &arch_missing)
            .unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::MissingContentReference(_),
            ..
        }
    ));

    // Custom validator rejection.
    let p2 = pack_uuid(2);
    let t2 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p2, "https://cdn.example.org/p2.zip", &sha1, false, None),
    );
    let arch_bad = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/textures/block/bad.png",
            None,
            ResourceAssetDomain::Textures,
            vec![],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t2, &arch_bad).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::CustomSemanticValidationFailed(_),
            ..
        }
    ));

    // Download SHA-1 mismatch emits FailedDownload only.
    let p3 = pack_uuid(3);
    let t3 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p3, "https://cdn.example.org/p3.zip", &sha1, false, None),
    );
    let arch_tampered = sample_archive(b"tampered", resource_meta(vec![]), vec![]);
    match sess
        .verify_and_apply_resource_pack(t3, &arch_tampered)
        .unwrap()
    {
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::DownloadHashMismatch,
            responses,
            epoch_poisoned: false,
            ..
        } => {
            assert_eq!(
                responses.iter().map(|r| r.action).collect::<Vec<_>>(),
                vec![ResourcePackAction::FailedDownload]
            );
        }
        _ => panic!("expected hash mismatch rejection"),
    }

    // Empty archive maps to HostApplyFailed.
    let p4 = pack_uuid(4);
    let empty_sha1 = Sha1Digest::compute(b"").to_hex();
    let t4 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(
            p4,
            "https://cdn.example.org/p4.zip",
            &empty_sha1,
            false,
            None,
        ),
    );
    let arch_empty = sample_archive(b"", resource_meta(vec![]), vec![]);
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t4, &arch_empty)
            .unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            ..
        }
    ));
}

#[test]
fn resource_pack_required_vs_optional_failure_policy_and_decline() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"ok-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    sess.handle_select_known_packs(&offer).unwrap();
    sess.commit_datapack_state().unwrap();

    // Apply one good pack first.
    let p_good = pack_uuid(1);
    let t_good = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p_good, "https://cdn.example.org/g.zip", &sha1, false, None),
    );
    let good_arch = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/textures/block/stone.png",
            None,
            ResourceAssetDomain::Textures,
            vec![],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t_good, &good_arch)
            .unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));

    // Optional pack with invalid URL rejected without disturbing good pack.
    let p_bad_url = pack_uuid(2);
    match sess
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(
                p_bad_url,
                "http://insecure.example/x.zip",
                &sha1,
                false,
                None,
            ),
        )
        .unwrap()
    {
        ResourcePackPushDecision::Rejected {
            reason: ResourcePackRejectionReason::InvalidUrl,
            response,
            epoch_poisoned: false,
            ..
        } => assert_eq!(response.action, ResourcePackAction::InvalidUrl),
        _ => panic!("expected InvalidUrl"),
    }
    assert_eq!(
        sess.consumer().unwrap().active_resource_packs(1, &lt).len(),
        1
    );

    // Optional decline & download failure keep session active.
    let p_opt = pack_uuid(3);
    let t_opt = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p_opt, "https://cdn.example.org/o.zip", &sha1, false, None),
    );
    assert_eq!(
        sess.decline_optional_resource_pack(t_opt)
            .unwrap()
            .unwrap()
            .action,
        ResourcePackAction::Declined
    );
    let p_dl = pack_uuid(4);
    let t_dl = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p_dl, "https://cdn.example.org/d.zip", &sha1, false, None),
    );
    assert_eq!(
        sess.report_resource_pack_download_failed(t_dl)
            .unwrap()
            .unwrap()
            .action,
        ResourcePackAction::FailedDownload
    );

    // Pending required pack blocks verify_ready_for_play_evidence.
    let p_req = pack_uuid(5);
    let t_req = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p_req, "https://cdn.example.org/r.zip", &sha1, true, None),
    );
    assert!(sess.verify_ready_for_play_evidence().is_err());

    // Declining required pack poisons epoch and revokes consumer.
    assert!(sess.decline_optional_resource_pack(t_req).is_err());
    assert_eq!(sess.state(), ResourceSessionState::Failed);
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_packs(1, &lt)
        .is_empty());

    // fail_epoch_on_optional_pack_semantic_rejection poisons even on optional pack.
    let strict_limits = ResourceSemanticsLimits {
        fail_epoch_on_optional_pack_semantic_rejection: true,
        ..Default::default()
    };
    let mut s_strict = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, strict_limits),
        mounted_endpoint(),
    )
    .unwrap();
    s_strict.bind_content_snapshot(snap).unwrap();
    let p_s = pack_uuid(6);
    let t_s = accept_push(
        &mut s_strict,
        Phase::Configuration,
        &push_wire(p_s, "https://cdn.example.org/s.zip", &sha1, false, None),
    );
    let bad_arch = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/font/f.json",
            None,
            ResourceAssetDomain::Fonts,
            vec![],
        )],
    );
    assert!(matches!(
        s_strict
            .verify_and_apply_resource_pack(t_s, &bad_arch)
            .unwrap(),
        ResourcePackApplyOutcome::Rejected {
            epoch_poisoned: true,
            ..
        }
    ));
    assert_eq!(s_strict.state(), ResourceSessionState::Failed);
}

#[test]
fn resource_pack_configuration_and_play_push_apply_pop_lifecycle() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits {
        max_resource_pack_events_per_epoch: 6,
        ..Default::default()
    };
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"play-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/textures/block/stone.png",
            None,
            ResourceAssetDomain::Textures,
            vec![],
        )],
    );

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();

    let p1 = pack_uuid(1);
    let p2 = pack_uuid(2);
    let p3 = pack_uuid(3);
    let t1 = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/1.zip", &sha1, false, None),
    );
    sess.verify_and_apply_resource_pack(t1, &arch).unwrap();

    let t2 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p2, "https://cdn.example.org/2.zip", &sha1, false, None),
    );
    sess.verify_and_apply_resource_pack(t2, &arch).unwrap();

    sess.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p3, "https://cdn.example.org/3.zip", &sha1, false, None),
    )
    .unwrap();

    // Pop specific active pack p1.
    let pop1 = sess
        .handle_resource_pack_pop(Phase::Play, &pop_wire(Some(p1)))
        .unwrap();
    assert_eq!(pop1.popped_active, vec![p1]);
    assert!(pop1.discarded_pending.is_empty());
    assert_eq!(
        sess.consumer().unwrap().active_resource_packs(1, &lt).len(),
        1
    );

    // Pop None discards pending p3 and clears active p2.
    let pop_all = sess
        .handle_resource_pack_pop(Phase::Play, &pop_wire(None))
        .unwrap();
    assert_eq!(pop_all.discarded_pending, vec![p3]);
    assert_eq!(pop_all.popped_active, vec![p2]);
    assert_eq!(pop_all.responses[0].action, ResourcePackAction::Discarded);
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_packs(1, &lt)
        .is_empty());

    // Re-pushing popped UUID p1 succeeds (6th event: 3 pushes + 2 pops + 1 push); 7th hits limit.
    sess.handle_resource_pack_push(
        Phase::Play,
        &push_wire(
            p1,
            "https://cdn.example.org/1-again.zip",
            &sha1,
            false,
            None,
        ),
    )
    .unwrap();
    assert!(matches!(
        sess.handle_resource_pack_push(
            Phase::Play,
            &push_wire(
                pack_uuid(5),
                "https://cdn.example.org/5.zip",
                &sha1,
                false,
                None
            )
        ),
        Err(Error::Limit(_))
    ));
}

#[test]
fn full_step19_integration_and_revocation_cascades_immediately() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (mut host, snap) = commit_step19_snapshot(1, lt.clone());
    let pub_id = snap.publication_id();

    let mut dp = BTreeMap::new();
    dp.insert(
        DatapackSemanticDomain::SyncedRegistryData(id("minecraft:damage_type")),
        proof(1),
    );
    let mut rp = BTreeMap::new();
    rp.insert(ResourceAssetDomain::Textures, proof(2));
    let kp = KnownPack::vanilla_core_1_21_1();
    let inv = HostResourceSemanticsInventory::new(
        lt.clone(),
        limits,
        dp,
        rp,
        BTreeSet::from([id("minecraft:damage_type")]),
        BTreeSet::from([id("minecraft:block"), id("minecraft:item")]),
        vec![certified_pack(
            kp.clone(),
            b"core-1.21.1",
            vec![DatapackSemanticDomain::SyncedRegistryData(id(
                "minecraft:damage_type",
            ))],
            vec![],
            BTreeMap::new(),
            vec![(
                "minecraft:damage_type",
                "minecraft:generic",
                nbt_compound(&[("msg", "generic")]),
                1,
            )],
            vec![
                ("minecraft:block", "minecraft:stone"),
                ("minecraft:item", "minecraft:stick"),
            ],
        )],
    )
    .unwrap();

    let mut sess = ResourceSemanticsSession::new(1, inv, mounted_endpoint()).unwrap();
    sess.bind_content_snapshot(snap).unwrap();

    let offer = SelectKnownPacksPacket {
        known_packs: vec![kp],
    }
    .encode(limits)
    .unwrap();
    sess.handle_select_known_packs(&offer).unwrap();
    let rd = horizon_neoforge_compat::resource_semantics::RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![
            horizon_neoforge_compat::resource_semantics::RegistryDataEntry {
                id: id("minecraft:generic"),
                data: None,
            },
        ],
    }
    .encode(limits)
    .unwrap();
    sess.handle_registry_data(&rd).unwrap();
    sess.commit_datapack_state().unwrap();

    let raw = b"step19-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let pid = pack_uuid(9);
    let tok = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(pid, "https://cdn.example.org/s19.zip", &sha1, true, None),
    );
    let arch = sample_archive(
        raw,
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/textures/item/stick.png",
            None,
            ResourceAssetDomain::Textures,
            vec![("minecraft:item", "minecraft:stick")],
        )],
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));

    let ev = sess.verify_ready_for_play_evidence().unwrap();
    assert_eq!(ev.content_publication_id, Some(pub_id));
    assert_eq!(ev.active_resource_pack_ids, vec![pid]);
    assert!(sess
        .consumer()
        .unwrap()
        .resolve_datapack_entry(
            1,
            &lt,
            &id("minecraft:damage_type"),
            &id("minecraft:generic")
        )
        .is_ok());

    // Rotating the Step 19 host lifetime immediately invalidates live reads and poisons session.
    host.rotate_lifetime(lifetime(2));
    assert!(sess
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt)
        .is_none());
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_packs(1, &lt)
        .is_empty());
    assert!(sess.verify_ready_for_play_evidence().is_err());
    assert!(sess
        .handle_resource_pack_pop(Phase::Play, &pop_wire(None))
        .is_err());
    assert_eq!(sess.state(), ResourceSessionState::Failed);
}

#[test]
fn transactional_error_and_panic_rollback_for_datapacks_and_resource_packs() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    let raw = b"rb-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // 1. Datapack stage error rolls back & poisons.
    let f1 = Rc::new(RefCell::new(FaultFlags {
        fail_dp_stage: true,
        ..Default::default()
    }));
    let mut s1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f1.clone()),
    )
    .unwrap();
    s1.bind_content_snapshot(snap.clone()).unwrap();
    s1.handle_select_known_packs(&offer).unwrap();
    assert!(s1.commit_datapack_state().is_err());
    assert_eq!(s1.state(), ResourceSessionState::Failed);
    assert_eq!(f1.borrow().dp_rollbacks, vec![1]);

    // 2. Datapack activate panic triggers Drop guard rollback and marks session Failed.
    let f2 = Rc::new(RefCell::new(FaultFlags {
        panic_dp_activate: true,
        ..Default::default()
    }));
    let mut s2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f2.clone()),
    )
    .unwrap();
    s2.bind_content_snapshot(snap.clone()).unwrap();
    s2.handle_select_known_packs(&offer).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| s2.commit_datapack_state())).is_err());
    assert_eq!(s2.state(), ResourceSessionState::Failed);
    assert_eq!(f2.borrow().dp_rollbacks, vec![1]);

    // 3. Optional resource pack activate error rolls back without killing prior pack.
    let f3 = Rc::new(RefCell::new(FaultFlags::default()));
    let mut s3 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f3.clone()),
    )
    .unwrap();
    s3.bind_content_snapshot(snap.clone()).unwrap();
    let p_keep = pack_uuid(1);
    let t_keep = accept_push(
        &mut s3,
        Phase::Play,
        &push_wire(p_keep, "https://cdn.example.org/k.zip", &sha1, false, None),
    );
    assert!(matches!(
        s3.verify_and_apply_resource_pack(t_keep, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    f3.borrow_mut().fail_rp_activate = true;
    let p_fail = pack_uuid(2);
    let t_fail = accept_push(
        &mut s3,
        Phase::Play,
        &push_wire(p_fail, "https://cdn.example.org/f.zip", &sha1, false, None),
    );
    match s3.verify_and_apply_resource_pack(t_fail, &arch).unwrap() {
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            responses,
            epoch_poisoned: false,
            ..
        } => {
            assert_eq!(
                responses.iter().map(|r| r.action).collect::<Vec<_>>(),
                vec![
                    ResourcePackAction::Downloaded,
                    ResourcePackAction::FailedReload
                ]
            );
        }
        _ => panic!("expected HostApplyFailed"),
    }
    assert_eq!(s3.state(), ResourceSessionState::Active);
    assert_eq!(f3.borrow().rp_rollbacks, vec![(1, p_fail)]);
    assert_eq!(
        s3.consumer()
            .unwrap()
            .inner
            .active_resource_packs(1, &lt)
            .len(),
        1
    );

    // 4. Resource pack panic revokes previously active pack and dirty consumer refuses into_consumer.
    let f4 = Rc::new(RefCell::new(FaultFlags::default()));
    let mut s4 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f4.clone()),
    )
    .unwrap();
    s4.bind_content_snapshot(snap.clone()).unwrap();
    let p_prev = pack_uuid(10);
    let t_prev = accept_push(
        &mut s4,
        Phase::Play,
        &push_wire(
            p_prev,
            "https://cdn.example.org/prev.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        s4.verify_and_apply_resource_pack(t_prev, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    assert_eq!(
        s4.consumer()
            .unwrap()
            .inner
            .active_resource_packs(1, &lt)
            .len(),
        1
    );
    f4.borrow_mut().panic_rp_stage = true;
    f4.borrow_mut().leave_dirty_on_revoke = true;
    let p_pan = pack_uuid(3);
    let t_pan = accept_push(
        &mut s4,
        Phase::Play,
        &push_wire(p_pan, "https://cdn.example.org/p.zip", &sha1, false, None),
    );
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let _ = s4.verify_and_apply_resource_pack(t_pan, &arch);
    }))
    .is_err());
    assert_eq!(s4.state(), ResourceSessionState::Failed);
    assert_eq!(f4.borrow().revokes, vec![1]);
    assert!(s4.into_consumer().is_err());

    // 5. Unwind panic followed by panicking rollback avoids double-panic, revokes active pack, and refuses handoff.
    let f5 = Rc::new(RefCell::new(FaultFlags::default()));
    let mut s5 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f5.clone()),
    )
    .unwrap();
    s5.bind_content_snapshot(snap).unwrap();
    let p_prev5 = pack_uuid(11);
    let t_prev5 = accept_push(
        &mut s5,
        Phase::Play,
        &push_wire(
            p_prev5,
            "https://cdn.example.org/prev5.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        s5.verify_and_apply_resource_pack(t_prev5, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    f5.borrow_mut().panic_rp_stage = true;
    f5.borrow_mut().panic_rp_rollback = true;
    let p_pan5 = pack_uuid(12);
    let t_pan5 = accept_push(
        &mut s5,
        Phase::Play,
        &push_wire(p_pan5, "https://cdn.example.org/p5.zip", &sha1, false, None),
    );
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let _ = s5.verify_and_apply_resource_pack(t_pan5, &arch);
    }))
    .is_err());
    assert_eq!(s5.state(), ResourceSessionState::Failed);
    assert!(s5
        .consumer()
        .unwrap()
        .inner
        .active_resource_packs(1, &lt)
        .is_empty());
    assert_eq!(f5.borrow().rp_rollbacks, vec![(1, p_pan5)]);
    assert_eq!(f5.borrow().revokes, vec![1]);
    assert!(s5.into_consumer().is_err());
}

#[test]
fn clean_reconnect_handoff_via_into_consumer_isolates_epochs() {
    let limits = ResourceSemanticsLimits::default();
    let lt1 = lifetime(1);
    let (_h1, s1_snap) = commit_step19_snapshot(1, lt1.clone());
    let mut sess1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt1.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess1.bind_content_snapshot(s1_snap).unwrap();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    sess1.handle_select_known_packs(&offer).unwrap();
    sess1.commit_datapack_state().unwrap();
    let raw = b"ep1-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let p1 = pack_uuid(1);
    let t1 = accept_push(
        &mut sess1,
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/e1.zip", &sha1, false, None),
    );
    sess1
        .verify_and_apply_resource_pack(t1, &sample_archive(raw, resource_meta(vec![]), vec![]))
        .unwrap();

    let ep = sess1.into_consumer().expect("clean handoff");
    assert!(ep.active_datapack_state(1, &lt1).is_none());
    assert!(ep.active_resource_packs(1, &lt1).is_empty());

    let lt2 = lifetime(2);
    let (_h2, s2_snap) = commit_step19_snapshot(2, lt2.clone());
    let mut sess2 =
        ResourceSemanticsSession::new(2, default_resource_inventory(lt2.clone(), limits), ep)
            .unwrap();
    sess2.bind_content_snapshot(s2_snap).unwrap();
    sess2.handle_select_known_packs(&offer).unwrap();
    sess2.commit_datapack_state().unwrap();
    assert!(sess2
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt1)
        .is_none());
    assert!(sess2
        .consumer()
        .unwrap()
        .active_datapack_state(2, &lt2)
        .is_some());
    assert!(sess2
        .consumer()
        .unwrap()
        .active_resource_packs(2, &lt2)
        .is_empty());
}

#[test]
fn content_surface_gate_step24_alignment_and_production_finish_refusals_preserved() {
    ContentSurfaceGate::verify_audit_invariants().expect("audit invariants hold");
    let gate = ContentSurfaceGate::new();

    for (surface_id, phase, dir) in [
        (
            "minecraft:select_known_packs",
            Phase::Configuration,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:select_known_packs",
            Phase::Configuration,
            PacketDirection::Outbound,
        ),
        (
            "minecraft:registry_data",
            Phase::Configuration,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:resource_pack_push",
            Phase::Configuration,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:resource_pack_push",
            Phase::Play,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:resource_pack_pop",
            Phase::Configuration,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:resource_pack_pop",
            Phase::Play,
            PacketDirection::Inbound,
        ),
        (
            "minecraft:resource_pack",
            Phase::Configuration,
            PacketDirection::Outbound,
        ),
        (
            "minecraft:resource_pack",
            Phase::Play,
            PacketDirection::Outbound,
        ),
    ] {
        let entry =
            ContentSurfaceGate::lookup(surface_id, phase, dir, ContentSurfaceCategory::Packet)
                .unwrap();
        assert_eq!(
            entry.disposition,
            ContentSurfaceDisposition::ImplementedInStep24
        );
        let req = SurfaceRequirement::new(surface_id, phase, dir, ContentSurfaceCategory::Packet)
            .unwrap();
        gate.verify_before_finish(&[req]).unwrap();
    }

    // Explicitly rejected items stay refused.
    let adv = SurfaceRequirement::new(
        "minecraft:update_advancements",
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::Packet,
    )
    .unwrap();
    assert!(matches!(
        gate.verify_before_finish(&[adv]),
        Err(Error::UnsupportedTask(_))
    ));

    // All three core production finish refusals remain intact.
    let mut neg = Negotiation::new(vec![]).unwrap();
    assert!(neg.finish_configuration().is_err());

    let mut loader = Loader::new(MINECRAFT, PROTOCOL, NEOFORGE, vec![]).unwrap();
    assert!(loader.finish_configuration().is_err());

    let mut runner = ConfigurationTaskRunner::new(
        1,
        MINECRAFT,
        PROTOCOL,
        NEOFORGE,
        ConfigurationTaskBundle::new(),
        TaskGraphPolicy::default(),
        0,
    )
    .unwrap();
    assert!(runner.finish_configuration(0).is_err());
}

#[test]
fn unhashed_and_malformed_hash_resource_pack_policies() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();

    // Optional unhashed pack refused with Declined without poisoning epoch.
    let p_opt = pack_uuid(1);
    match sess
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(p_opt, "https://cdn.example.org/u.zip", "", false, None),
        )
        .unwrap()
    {
        ResourcePackPushDecision::Rejected {
            reason: ResourcePackRejectionReason::UnhashedPackRefused,
            response,
            epoch_poisoned: false,
            ..
        } => assert_eq!(response.action, ResourcePackAction::Declined),
        _ => panic!("expected UnhashedPackRefused Declined"),
    }

    // Malformed non-empty hash refused with FailedDownload.
    let p_mal = pack_uuid(2);
    match sess
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(
                p_mal,
                "https://cdn.example.org/m.zip",
                "not-a-sha1",
                false,
                None,
            ),
        )
        .unwrap()
    {
        ResourcePackPushDecision::Rejected {
            reason: ResourcePackRejectionReason::MalformedHash,
            response,
            epoch_poisoned: false,
            ..
        } => assert_eq!(response.action, ResourcePackAction::FailedDownload),
        _ => panic!("expected MalformedHash FailedDownload"),
    }

    // Required unhashed pack emits Declined and poisons epoch.
    let p_req = pack_uuid(3);
    match sess
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(p_req, "https://cdn.example.org/ru.zip", "", true, None),
        )
        .unwrap()
    {
        ResourcePackPushDecision::Rejected {
            reason: ResourcePackRejectionReason::UnhashedPackRefused,
            response,
            epoch_poisoned: true,
            ..
        } => assert_eq!(response.action, ResourcePackAction::Declined),
        _ => panic!("expected required UnhashedPackRefused poison"),
    }
    assert_eq!(sess.state(), ResourceSessionState::Failed);

    // Opt-in allow_unhashed_resource_packs still enforces semantic parity.
    let opt_in = ResourceSemanticsLimits {
        allow_unhashed_resource_packs: true,
        ..Default::default()
    };
    let mut s2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, opt_in),
        mounted_endpoint(),
    )
    .unwrap();
    s2.bind_content_snapshot(snap).unwrap();
    let p_unh = pack_uuid(4);
    let t_unh = match s2
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(p_unh, "https://cdn.example.org/ok.zip", "", false, None),
        )
        .unwrap()
    {
        ResourcePackPushDecision::Accepted {
            offer,
            expected_sha1: ResourcePackHash::None,
            ..
        } => offer,
        other => panic!("expected Accepted unhashing pack, got {other:?}"),
    };
    let unimpl_arch = sample_archive(
        b"unhashed-but-unimplemented",
        resource_meta(vec![]),
        vec![sample_asset(
            "assets/minecraft/shaders/core/x.json",
            None,
            ResourceAssetDomain::CoreShaders,
            vec![],
        )],
    );
    assert!(matches!(
        s2.verify_and_apply_resource_pack(t_unh, &unimpl_arch)
            .unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::UnsupportedResourceDomain(
                ResourceAssetDomain::CoreShaders
            ),
            ..
        }
    ));
}

#[test]
fn direct_session_rotate_lifetime_revokes_consumer_and_poisons() {
    let lt1 = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt1.clone());
    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt1.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    sess.handle_select_known_packs(&offer).unwrap();
    sess.commit_datapack_state().unwrap();
    let raw = b"lt-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let p1 = pack_uuid(1);
    let t1 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/lt.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(
            t1,
            &sample_archive(raw, resource_meta(vec![]), vec![])
        )
        .unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));

    // Same lifetime is a no-op.
    sess.rotate_lifetime(lt1.clone());
    assert_eq!(sess.state(), ResourceSessionState::Active);

    // Rotating to a new lifetime immediately revokes consumer and poisons session.
    sess.rotate_lifetime(lifetime(2));
    assert_eq!(sess.state(), ResourceSessionState::Failed);
    assert!(sess
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt1)
        .is_none());
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_packs(1, &lt1)
        .is_empty());
}

#[test]
fn double_bind_backward_phase_and_oversized_archive_refuse() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits {
        max_resource_pack_archive_bytes: 16,
        ..Default::default()
    };
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"0123456789abcdef"; // exactly 16 bytes
    let sha1 = Sha1Digest::compute(raw).to_hex();

    // 1. Double bind_content_snapshot refuses and poisons.
    let mut s1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    s1.bind_content_snapshot(snap.clone()).unwrap();
    assert!(matches!(
        s1.bind_content_snapshot(snap.clone()),
        Err(Error::State(_))
    ));
    assert_eq!(s1.state(), ResourceSessionState::Failed);

    // 2. Oversized archive (> max_resource_pack_archive_bytes) rejected before hashing.
    let mut s2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    s2.bind_content_snapshot(snap.clone()).unwrap();
    let p_big = pack_uuid(1);
    let t_big = accept_push(
        &mut s2,
        Phase::Configuration,
        &push_wire(p_big, "https://cdn.example.org/big.zip", &sha1, false, None),
    );
    let big_arch = sample_archive(b"0123456789abcdefX", resource_meta(vec![]), vec![]);
    assert!(matches!(
        s2.verify_and_apply_resource_pack(t_big, &big_arch).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            responses,
            epoch_poisoned: false,
            ..
        } if responses.iter().map(|r| r.action).collect::<Vec<_>>()
            == vec![ResourcePackAction::Downloaded, ResourcePackAction::FailedReload]
    ));

    // 3. Backward Play -> Configuration phase regression refuses and poisons for both pack & datapack ops.
    let mut s3 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    s3.bind_content_snapshot(snap.clone()).unwrap();
    let p_play = pack_uuid(2);
    s3.handle_resource_pack_push(
        Phase::Play,
        &push_wire(
            p_play,
            "https://cdn.example.org/play.zip",
            &sha1,
            false,
            None,
        ),
    )
    .unwrap();
    assert!(matches!(
        s3.handle_resource_pack_pop(Phase::Configuration, &pop_wire(Some(p_play))),
        Err(Error::State(_))
    ));
    assert_eq!(s3.state(), ResourceSessionState::Failed);

    let mut s4 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        mounted_endpoint(),
    )
    .unwrap();
    s4.bind_content_snapshot(snap).unwrap();
    s4.handle_resource_pack_push(
        Phase::Play,
        &push_wire(
            pack_uuid(3),
            "https://cdn.example.org/p3.zip",
            &sha1,
            false,
            None,
        ),
    )
    .unwrap();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    assert!(matches!(
        s4.handle_select_known_packs(&offer),
        Err(Error::State(_))
    ));
    assert_eq!(s4.state(), ResourceSessionState::Failed);
}

#[test]
fn registry_data_preserves_wire_order_numeric_ids_and_digest_sensitivity() {
    use horizon_neoforge_compat::resource_semantics::{RegistryDataEntry, RegistryDataPacket};

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let empty_offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();

    let mk_inventory = || {
        let mut dp = BTreeMap::new();
        dp.insert(
            DatapackSemanticDomain::SyncedRegistryData(id("minecraft:damage_type")),
            proof(1),
        );
        HostResourceSemanticsInventory::new(
            lt.clone(),
            limits,
            dp,
            BTreeMap::new(),
            BTreeSet::from([id("minecraft:damage_type")]),
            BTreeSet::new(),
            vec![],
        )
        .unwrap()
    };

    let entry_z = RegistryDataEntry {
        id: id("test:z"),
        data: Some(nbt_compound(&[("msg", "z")])),
    };
    let entry_a = RegistryDataEntry {
        id: id("test:a"),
        data: Some(nbt_compound(&[("msg", "a")])),
    };

    let rd_za = RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![entry_z.clone(), entry_a.clone()],
    }
    .encode(limits)
    .unwrap();
    let rd_az = RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![entry_a, entry_z],
    }
    .encode(limits)
    .unwrap();

    let mut s_za =
        ResourceSemanticsSession::new(1, mk_inventory(), ResourceSemanticsEndpoint::new()).unwrap();
    s_za.handle_select_known_packs(&empty_offer).unwrap();
    s_za.handle_registry_data(&rd_za).unwrap();
    let pub_za = s_za.commit_datapack_state().unwrap();

    let reg_za = pub_za.registries.get(&id("minecraft:damage_type")).unwrap();
    assert_eq!(reg_za.ordered_ids, vec![id("test:z"), id("test:a")]);
    assert_eq!(reg_za.resolve_by_wire_id(0).unwrap().id, id("test:z"));
    assert_eq!(reg_za.resolve_by_wire_id(0).unwrap().wire_id, 0);
    assert_eq!(reg_za.resolve_by_wire_id(1).unwrap().id, id("test:a"));
    assert_eq!(reg_za.resolve_by_wire_id(1).unwrap().wire_id, 1);
    assert!(reg_za.resolve_by_wire_id(2).is_none());
    let wire_iter_ids: Vec<&Id> = reg_za.iter_wire_order().map(|e| &e.id).collect();
    assert_eq!(wire_iter_ids, vec![&id("test:z"), &id("test:a")]);

    let ep = s_za.consumer().unwrap();
    assert_eq!(
        ep.resolve_datapack_entry_by_wire_id(1, &lt, &id("minecraft:damage_type"), 0)
            .unwrap()
            .id,
        id("test:z")
    );
    assert_eq!(
        ep.resolve_datapack_entry_by_wire_id(1, &lt, &id("minecraft:damage_type"), 1)
            .unwrap()
            .id,
        id("test:a")
    );
    assert!(ep
        .resolve_datapack_entry_by_wire_id(1, &lt, &id("minecraft:damage_type"), 2)
        .is_err());
    assert!(ep
        .resolve_datapack_entry_by_wire_id(2, &lt, &id("minecraft:damage_type"), 0)
        .is_err());
    assert!(ep
        .resolve_datapack_entry_by_wire_id(1, &lifetime(2), &id("minecraft:damage_type"), 0)
        .is_err());

    let mut s_az =
        ResourceSemanticsSession::new(1, mk_inventory(), ResourceSemanticsEndpoint::new()).unwrap();
    s_az.handle_select_known_packs(&empty_offer).unwrap();
    s_az.handle_registry_data(&rd_az).unwrap();
    let pub_az = s_az.commit_datapack_state().unwrap();

    let reg_az = pub_az.registries.get(&id("minecraft:damage_type")).unwrap();
    assert_eq!(reg_az.ordered_ids, vec![id("test:a"), id("test:z")]);
    assert_eq!(reg_az.resolve_by_wire_id(0).unwrap().id, id("test:a"));
    assert_eq!(reg_az.resolve_by_wire_id(1).unwrap().id, id("test:z"));
    assert_ne!(pub_za.semantic_digest, pub_az.semantic_digest);

    // Endpoint rejects tampered wire_id / ordered_ids during stage_datapack_state.
    let mut bad_state = pub_za.clone();
    bad_state
        .registries
        .get_mut(&id("minecraft:damage_type"))
        .unwrap()
        .ordered_ids
        .swap(0, 1);
    let mut clean_ep = ResourceSemanticsEndpoint::new();
    assert!(matches!(
        clean_ep.stage_datapack_state(1, &bad_state),
        Err(Error::State(_))
    ));
}

#[test]
fn stale_canceled_resource_pack_offer_does_not_clobber_same_uuid_replacement() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw1 = b"first-offer-bytes";
    let sha1_1 = Sha1Digest::compute(raw1).to_hex();
    let raw2 = b"replacement-offer-bytes";
    let sha1_2 = Sha1Digest::compute(raw2).to_hex();
    let shared_uuid = pack_uuid(42);

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();

    // Push -> Pop -> Re-Push with the exact same protocol UUID.
    let tok1 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(
            shared_uuid,
            "https://cdn.example.org/v1.zip",
            &sha1_1,
            true,
            None,
        ),
    );
    let pop = sess
        .handle_resource_pack_pop(Phase::Play, &pop_wire(Some(shared_uuid)))
        .unwrap();
    assert_eq!(pop.discarded_pending, vec![shared_uuid]);
    assert_eq!(pop.discarded_offers, vec![tok1]);

    let tok2 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(
            shared_uuid,
            "https://cdn.example.org/v2.zip",
            &sha1_2,
            true,
            None,
        ),
    );
    assert_ne!(tok1, tok2);
    assert_eq!(tok1.id(), tok2.id());
    assert!(tok2.offer_seq() > tok1.offer_seq());

    // Late apply, download failure, and decline for canceled tok1 are ignored without poisoning
    // and without touching replacement tok2.
    let arch1 = sample_archive(raw1, resource_meta(vec![]), vec![]);
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok1, &arch1).unwrap(),
        ResourcePackApplyOutcome::StaleOffer { offer } if offer == tok1
    ));
    assert_eq!(
        sess.report_resource_pack_download_failed(tok1).unwrap(),
        None
    );
    assert_eq!(sess.decline_optional_resource_pack(tok1).unwrap(), None);
    assert_eq!(sess.state(), ResourceSessionState::Active);

    // Replacement tok2 remains pending and applies cleanly.
    let arch2 = sample_archive(raw2, resource_meta(vec![]), vec![]);
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok2, &arch2).unwrap(),
        ResourcePackApplyOutcome::Applied { pack, .. } if pack.id == shared_uuid && pack.sha1 == Sha1Digest::compute(raw2)
    ));
    assert_eq!(
        sess.consumer().unwrap().active_resource_packs(1, &lt).len(),
        1
    );

    // Replaying already-applied tok2 fails closed and poisons.
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok2, &arch2),
        Err(Error::Missing(_))
    ));
    assert_eq!(sess.state(), ResourceSessionState::Failed);

    // Stale prior-session offer token (even when the prior session used a higher caller epoch 99
    // and the successor reconnect resets to epoch 1) is safely ignored without disturbing the
    // successor's published datapack or active resource pack.
    let (_h99, snap99) = commit_step19_snapshot(99, lt.clone());
    let mut sess_hi = ResourceSemanticsSession::new(
        99,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess_hi.bind_content_snapshot(snap99).unwrap();
    let tok_ep99 = accept_push(
        &mut sess_hi,
        Phase::Play,
        &push_wire(
            pack_uuid(76),
            "https://cdn.example.org/ep99.zip",
            &sha1_1,
            false,
            None,
        ),
    );
    assert_eq!(tok_ep99.epoch(), 99);
    assert_eq!(tok_ep99.session_id(), sess_hi.session_id());

    let (_h_lo, snap_lo) = commit_step19_snapshot(1, lt.clone());
    let mut sess_lo = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    assert!(tok_ep99.session_id() < sess_lo.session_id());
    sess_lo.bind_content_snapshot(snap_lo).unwrap();
    let empty_offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    sess_lo.handle_select_known_packs(&empty_offer).unwrap();
    sess_lo.commit_datapack_state().unwrap();
    let tok_lo = accept_push(
        &mut sess_lo,
        Phase::Play,
        &push_wire(
            pack_uuid(77),
            "https://cdn.example.org/ep1-reconnect.zip",
            &sha1_2,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess_lo
            .verify_and_apply_resource_pack(tok_lo, &arch2)
            .unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));

    for stale_tok in [tok1, tok_ep99] {
        assert!(matches!(
            sess_lo
                .verify_and_apply_resource_pack(stale_tok, &arch1)
                .unwrap(),
            ResourcePackApplyOutcome::StaleOffer { offer } if offer == stale_tok
        ));
        assert_eq!(
            sess_lo
                .report_resource_pack_download_failed(stale_tok)
                .unwrap(),
            None
        );
        assert_eq!(
            sess_lo.decline_optional_resource_pack(stale_tok).unwrap(),
            None
        );
    }
    assert_eq!(sess_lo.state(), ResourceSessionState::Active);
    assert!(sess_lo
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt)
        .is_some());
    assert_eq!(
        sess_lo
            .consumer()
            .unwrap()
            .active_resource_packs(1, &lt)
            .len(),
        1
    );

    // Future-session offer token (session_id > target.session_id) delivered backwards to an earlier
    // live session fails closed and poisons.
    assert!(tok_lo.session_id() > sess_hi.session_id());
    assert!(matches!(
        sess_hi.verify_and_apply_resource_pack(tok_lo, &arch2),
        Err(Error::State(_))
    ));
    assert_eq!(sess_hi.state(), ResourceSessionState::Failed);
}

#[test]
fn late_bind_content_snapshot_after_selection_or_push_refuses_and_poisons() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"late-bind-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();

    let mk_no_req_inv = || {
        let mut rp = BTreeMap::new();
        rp.insert(ResourceAssetDomain::Textures, proof(1));
        HostResourceSemanticsInventory::new(
            lt.clone(),
            limits,
            BTreeMap::new(),
            rp,
            BTreeSet::new(),
            BTreeSet::new(),
            vec![],
        )
        .unwrap()
    };

    // After select_known_packs + commit_datapack_state.
    let mut s1 = ResourceSemanticsSession::new(1, mk_no_req_inv(), mounted_endpoint()).unwrap();
    s1.handle_select_known_packs(&offer).unwrap();
    s1.commit_datapack_state().unwrap();
    assert!(matches!(
        s1.bind_content_snapshot(snap.clone()),
        Err(Error::State(_))
    ));
    assert_eq!(s1.state(), ResourceSessionState::Failed);
    assert!(s1
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt)
        .is_none());

    // After handle_resource_pack_push (pending).
    let mut s2 = ResourceSemanticsSession::new(1, mk_no_req_inv(), mounted_endpoint()).unwrap();
    accept_push(
        &mut s2,
        Phase::Configuration,
        &push_wire(
            pack_uuid(1),
            "https://cdn.example.org/p.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        s2.bind_content_snapshot(snap.clone()),
        Err(Error::State(_))
    ));
    assert_eq!(s2.state(), ResourceSessionState::Failed);

    // After verify_and_apply_resource_pack (active).
    let mut s3 = ResourceSemanticsSession::new(1, mk_no_req_inv(), mounted_endpoint()).unwrap();
    let tok = accept_push(
        &mut s3,
        Phase::Configuration,
        &push_wire(
            pack_uuid(2),
            "https://cdn.example.org/p2.zip",
            &sha1,
            false,
            None,
        ),
    );
    s3.verify_and_apply_resource_pack(tok, &sample_archive(raw, resource_meta(vec![]), vec![]))
        .unwrap();
    assert!(matches!(
        s3.bind_content_snapshot(snap),
        Err(Error::State(_))
    ));
    assert_eq!(s3.state(), ResourceSessionState::Failed);
    assert!(s3
        .consumer()
        .unwrap()
        .active_resource_packs(1, &lt)
        .is_empty());
}

#[test]
fn panicking_validators_poison_session_and_block_readiness() {
    use horizon_neoforge_compat::resource_semantics::{RegistryDataEntry, RegistryDataPacket};

    struct PanickingPackValidator;
    impl ResourcePackSemanticValidator for PanickingPackValidator {
        fn validate_pack(
            &self,
            _pack_id: [u8; 16],
            _archive: &ResourcePackArchive,
            _snapshot: Option<&PublishedContentSnapshot>,
        ) -> Result<()> {
            panic!("pack validator boom");
        }
    }

    struct PanickingDatapackValidator;
    impl DatapackEntrySemanticValidator for PanickingDatapackValidator {
        fn validate_entry(
            &self,
            _registry: &Id,
            _entry_id: &Id,
            _data: &ItemNbt,
            _source: &ResolvedDatapackEntrySource,
        ) -> Result<()> {
            panic!("datapack validator boom");
        }
    }

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    let raw = b"panic-validator-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // Required pack validator panic poisons and blocks verify_ready_for_play_evidence.
    let mut s_req = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    s_req.bind_content_snapshot(snap.clone()).unwrap();
    s_req.handle_select_known_packs(&offer).unwrap();
    s_req.commit_datapack_state().unwrap();
    s_req.set_resource_pack_validator(Arc::new(PanickingPackValidator));
    let tok_req = accept_push(
        &mut s_req,
        Phase::Configuration,
        &push_wire(
            pack_uuid(1),
            "https://cdn.example.org/r.zip",
            &sha1,
            true,
            None,
        ),
    );
    assert!(matches!(
        s_req.verify_and_apply_resource_pack(tok_req, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(s_req.state(), ResourceSessionState::Failed);
    assert!(s_req.verify_ready_for_play_evidence().is_err());
    assert!(s_req
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt)
        .is_none());

    // Optional pack validator panic also poisons and revokes consumer.
    let mut s_opt = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    s_opt.bind_content_snapshot(snap.clone()).unwrap();
    s_opt.handle_select_known_packs(&offer).unwrap();
    s_opt.commit_datapack_state().unwrap();
    s_opt.set_resource_pack_validator(Arc::new(PanickingPackValidator));
    let tok_opt = accept_push(
        &mut s_opt,
        Phase::Configuration,
        &push_wire(
            pack_uuid(2),
            "https://cdn.example.org/o.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        s_opt.verify_and_apply_resource_pack(tok_opt, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(s_opt.state(), ResourceSessionState::Failed);
    assert!(s_opt.verify_ready_for_play_evidence().is_err());

    // Datapack validator panic poisons and revokes consumer.
    let mut s_dp = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        mounted_endpoint(),
    )
    .unwrap();
    s_dp.bind_content_snapshot(snap).unwrap();
    s_dp.set_datapack_validator(Arc::new(PanickingDatapackValidator));
    s_dp.handle_select_known_packs(&offer).unwrap();
    let rd = RegistryDataPacket {
        registry: id("minecraft:damage_type"),
        entries: vec![RegistryDataEntry {
            id: id("minecraft:generic"),
            data: Some(nbt_compound(&[("msg", "boom")])),
        }],
    }
    .encode(limits)
    .unwrap();
    assert!(matches!(
        s_dp.handle_registry_data(&rd),
        Err(Error::State(_))
    ));
    assert_eq!(s_dp.state(), ResourceSessionState::Failed);
}

#[test]
fn snapshot_revocation_during_commit_callbacks_rolls_back_and_poisons() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    let raw = b"revoke-during-commit";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // 1. Revoking Step 19 snapshot inside activate_datapack_state rolls back and poisons.
    let (h1, snap1) = commit_step19_snapshot(1, lt.clone());
    let h1_rc = Rc::new(RefCell::new(h1));
    let f1 = Rc::new(RefCell::new(FaultFlags {
        rotate_on_dp_activate: Some((h1_rc.clone(), lifetime(2))),
        ..Default::default()
    }));
    let mut s1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f1.clone()),
    )
    .unwrap();
    s1.bind_content_snapshot(snap1.clone()).unwrap();
    s1.handle_select_known_packs(&offer).unwrap();
    assert!(matches!(s1.commit_datapack_state(), Err(Error::State(_))));
    assert_eq!(s1.state(), ResourceSessionState::Failed);
    assert_eq!(f1.borrow().dp_rollbacks, vec![1]);
    assert_eq!(f1.borrow().revokes, vec![1]);
    assert!(s1.consumer().unwrap().inner.verify_clean_state().is_ok());

    // 2. Revoking Step 19 snapshot inside activate_resource_pack (even for optional pack)
    // rolls back, poisons, and never reports SuccessfullyLoaded.
    let (h2, snap2) = commit_step19_snapshot(1, lt.clone());
    let h2_rc = Rc::new(RefCell::new(h2));
    let f2 = Rc::new(RefCell::new(FaultFlags {
        rotate_on_rp_activate: Some((h2_rc, lifetime(2))),
        ..Default::default()
    }));
    let mut s2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        FaultConsumer::new(f2.clone()),
    )
    .unwrap();
    s2.bind_content_snapshot(snap2).unwrap();
    let p_opt = pack_uuid(7);
    let tok = accept_push(
        &mut s2,
        Phase::Play,
        &push_wire(p_opt, "https://cdn.example.org/opt.zip", &sha1, false, None),
    );
    assert!(matches!(
        s2.verify_and_apply_resource_pack(tok, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(s2.state(), ResourceSessionState::Failed);
    assert_eq!(f2.borrow().rp_rollbacks, vec![(1, p_opt)]);
    assert_eq!(f2.borrow().revokes, vec![1]);
    assert!(s2.consumer().unwrap().inner.verify_clean_state().is_ok());

    // 3. ResourceSemanticsEndpoint directly rejects already-revoked snapshots on stage_*.
    let revoked_dp = PublishedDatapackState {
        epoch: 1,
        lifetime: lt.clone(),
        claimed_known_packs: vec![],
        registries: BTreeMap::new(),
        semantic_digest: Sha256Digest::compute(b"revoked-dp"),
        content_snapshot: Some(snap1.clone()),
    };
    let revoked_rp = VerifiedResourcePack {
        id: pack_uuid(8),
        url: "https://cdn.example.org/rev.zip".into(),
        sha1: Sha1Digest::compute(raw),
        sha256: Sha256Digest::compute(raw),
        semantic_digest: Sha256Digest::compute(b"revoked-rp"),
        applied_domains: BTreeSet::new(),
        required: false,
        epoch: 1,
        lifetime: lt,
        content_publication_id: Some(snap1.publication_id()),
        content_snapshot: Some(snap1),
    };
    let mut ep = mounted_endpoint();
    assert!(matches!(
        ep.stage_datapack_state(1, &revoked_dp),
        Err(Error::State(_))
    ));
    assert!(matches!(
        ep.stage_resource_pack(1, &revoked_rp, &arch),
        Err(Error::State(_))
    ));
}

#[test]
fn panicking_pop_resource_pack_poisons_and_revokes_consumer() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"pop-panic-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    for (pop_target, leave_dirty) in [(Some(pack_uuid(1)), false), (None, true)] {
        let flags = Rc::new(RefCell::new(FaultFlags::default()));
        let mut sess = ResourceSemanticsSession::new(
            1,
            default_resource_inventory(lt.clone(), limits),
            FaultConsumer::new(flags.clone()),
        )
        .unwrap();
        sess.bind_content_snapshot(snap.clone()).unwrap();
        let offer = SelectKnownPacksPacket {
            known_packs: vec![],
        }
        .encode(limits)
        .unwrap();
        sess.handle_select_known_packs(&offer).unwrap();
        sess.commit_datapack_state().unwrap();

        let p1 = pack_uuid(1);
        let tok = accept_push(
            &mut sess,
            Phase::Play,
            &push_wire(p1, "https://cdn.example.org/p1.zip", &sha1, false, None),
        );
        assert!(matches!(
            sess.verify_and_apply_resource_pack(tok, &arch).unwrap(),
            ResourcePackApplyOutcome::Applied { .. }
        ));

        flags.borrow_mut().panic_rp_pop = true;
        flags.borrow_mut().leave_dirty_on_revoke = leave_dirty;
        assert!(catch_unwind(AssertUnwindSafe(|| {
            let _ = sess.handle_resource_pack_pop(Phase::Play, &pop_wire(pop_target));
        }))
        .is_err());
        assert_eq!(sess.state(), ResourceSessionState::Failed);
        assert_eq!(flags.borrow().revokes, vec![1]);
        assert!(sess.verify_ready_for_play_evidence().is_err());
        if leave_dirty {
            assert!(sess.into_consumer().is_err());
        } else {
            assert!(sess
                .consumer()
                .unwrap()
                .inner
                .active_resource_packs(1, &lt)
                .is_empty());
            assert!(sess.into_consumer().is_ok());
        }
    }
}

#[test]
fn optional_pack_rollback_panic_on_activate_error_poisons_session() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"rollback-panic-opt";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    let flags = Rc::new(RefCell::new(FaultFlags {
        fail_rp_activate: true,
        panic_rp_rollback: true,
        ..Default::default()
    }));
    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        FaultConsumer::new(flags.clone()),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    let p = pack_uuid(91);
    let tok = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p, "https://cdn.example.org/opt-rb.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(sess.state(), ResourceSessionState::Failed);
    assert!(sess.failure().is_some());
    assert_eq!(flags.borrow().rp_rollbacks, vec![(1, p)]);
    assert_eq!(flags.borrow().revokes, vec![1]);
    assert!(sess.into_consumer().is_err());
}

#[test]
fn optional_pack_validator_err_after_snapshot_revocation_poisons_immediately() {
    thread_local! {
        static REVOKING_HOST: RefCell<Option<ContentTransactionHost>> = const { RefCell::new(None) };
    }
    struct RevokingErrPackValidator {
        next_lt: ContentLifetime,
    }
    impl ResourcePackSemanticValidator for RevokingErrPackValidator {
        fn validate_pack(
            &self,
            _pack_id: [u8; 16],
            _archive: &ResourcePackArchive,
            _snapshot: Option<&PublishedContentSnapshot>,
        ) -> Result<()> {
            REVOKING_HOST.with(|slot| {
                if let Some(host) = slot.borrow_mut().as_mut() {
                    host.rotate_lifetime(self.next_lt.clone());
                }
            });
            Err(Error::Invalid("validator rejected after revocation"))
        }
    }

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (host, snap) = commit_step19_snapshot(1, lt.clone());
    REVOKING_HOST.with(|slot| {
        *slot.borrow_mut() = Some(host);
    });
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();
    let raw = b"val-err-revoked";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    sess.handle_select_known_packs(&offer).unwrap();
    sess.commit_datapack_state().unwrap();
    sess.set_resource_pack_validator(Arc::new(RevokingErrPackValidator {
        next_lt: lifetime(2),
    }));

    let tok = accept_push(
        &mut sess,
        Phase::Configuration,
        &push_wire(
            pack_uuid(92),
            "https://cdn.example.org/val-rev.zip",
            &sha1,
            false,
            None,
        ),
    );
    let res = sess.verify_and_apply_resource_pack(tok, &arch);
    REVOKING_HOST.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
    assert!(matches!(res, Err(Error::State(_))));
    assert_eq!(sess.state(), ResourceSessionState::Failed);
    assert!(sess
        .consumer()
        .unwrap()
        .active_datapack_state(1, &lt)
        .is_none());
    assert!(sess.verify_ready_for_play_evidence().is_err());
}

#[test]
fn endpoint_retains_verified_archive_and_rejects_mismatched_stage_archive() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (mut host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"exact-verified-archive-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let pid = pack_uuid(93);
    let arch = sample_archive(
        raw,
        resource_meta(vec![PackOverlaySpec {
            directory: "ov_34".into(),
            formats: PackFormatRange::single(34).unwrap(),
            is_neoforge_overlay: false,
        }]),
        vec![sample_asset(
            "assets/minecraft/textures/block/stone.png",
            None,
            ResourceAssetDomain::Textures,
            vec![("minecraft:block", "minecraft:stone")],
        )],
    );

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();
    let tok = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(pid, "https://cdn.example.org/exact.zip", &sha1, true, None),
    );
    let applied_pack = match sess.verify_and_apply_resource_pack(tok, &arch).unwrap() {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied pack, got {other:?}"),
    };

    let ep = sess.consumer().unwrap();
    assert_eq!(ep.active_resource_pack_archive(1, &lt, pid), Some(&arch));
    assert!(ep.active_resource_pack_archive(2, &lt, pid).is_none());
    assert!(ep
        .active_resource_pack_archive(1, &lifetime(2), pid)
        .is_none());

    // Tampered archive bytes, assets, and metadata (kind, supported_formats, overlays) are all
    // rejected directly by ResourceSemanticsEndpoint::stage_resource_pack.
    let mut standalone = mounted_endpoint();
    let tampered = sample_archive(
        b"different-archive-bytes",
        arch.metadata.clone(),
        arch.assets.clone(),
    );
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &tampered),
        Err(Error::State(_))
    ));
    let tampered_assets = sample_archive(raw, arch.metadata.clone(), vec![]);
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &tampered_assets),
        Err(Error::State(_))
    ));
    let mut wrong_kind = arch.clone();
    wrong_kind.metadata.kind = PackKind::DataPack;
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &wrong_kind),
        Err(Error::State(_))
    ));
    let mut wrong_supported = arch.clone();
    wrong_supported.metadata.supported_formats = Some(PackFormatRange {
        min_inclusive: 33,
        max_inclusive: 34,
    });
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &wrong_supported),
        Err(Error::State(_))
    ));
    let mut wrong_overlay_range = arch.clone();
    wrong_overlay_range.metadata.overlays[0].formats = PackFormatRange {
        min_inclusive: 33,
        max_inclusive: 34,
    };
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &wrong_overlay_range),
        Err(Error::State(_))
    ));
    let mut wrong_overlay_flag = arch.clone();
    wrong_overlay_flag.metadata.overlays[0].is_neoforge_overlay = true;
    assert!(matches!(
        standalone.stage_resource_pack(1, &applied_pack, &wrong_overlay_flag),
        Err(Error::State(_))
    ));

    // Popping removes retained archive; snapshot revocation also hides it immediately.
    sess.handle_resource_pack_pop(Phase::Play, &pop_wire(Some(pid)))
        .unwrap();
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_pack_archive(1, &lt, pid)
        .is_none());

    let pid2 = pack_uuid(94);
    let tok2 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(pid2, "https://cdn.example.org/rev2.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(tok2, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    assert_eq!(
        sess.consumer()
            .unwrap()
            .active_resource_pack_archive(1, &lt, pid2),
        Some(&arch)
    );
    host.rotate_lifetime(lifetime(2));
    assert!(sess
        .consumer()
        .unwrap()
        .active_resource_pack_archive(1, &lt, pid2)
        .is_none());
}

#[test]
fn unmounted_endpoint_refuses_resource_pack_activation_and_mounter_controls_lifecycle() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"mount-gated-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);
    let offer = SelectKnownPacksPacket {
        known_packs: vec![],
    }
    .encode(limits)
    .unwrap();

    // 1. Bare ResourceSemanticsEndpoint::new() (no mounter) refuses pack apply and never emits
    // SuccessfullyLoaded.
    let mut s_unmounted = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    s_unmounted.bind_content_snapshot(snap.clone()).unwrap();
    s_unmounted.handle_select_known_packs(&offer).unwrap();
    s_unmounted.commit_datapack_state().unwrap();
    let tok_u = accept_push(
        &mut s_unmounted,
        Phase::Configuration,
        &push_wire(
            pack_uuid(1),
            "https://cdn.example.org/unmounted.zip",
            &sha1,
            true,
            None,
        ),
    );
    match s_unmounted
        .verify_and_apply_resource_pack(tok_u, &arch)
        .unwrap()
    {
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            responses,
            epoch_poisoned: true,
            ..
        } => {
            assert_eq!(
                responses.iter().map(|r| r.action).collect::<Vec<_>>(),
                vec![
                    ResourcePackAction::Downloaded,
                    ResourcePackAction::FailedReload
                ]
            );
        }
        other => panic!("expected unmounted refusal, got {other:?}"),
    }
    assert_eq!(s_unmounted.state(), ResourceSessionState::Failed);
    assert!(s_unmounted.verify_ready_for_play_evidence().is_err());

    // 2. Failing mount_verified_pack rolls back, calls unmount_pack, and emits FailedReload.
    let m_fail = Rc::new(RefCell::new(MounterState {
        fail_mount: true,
        ..Default::default()
    }));
    let mut s_fail = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m_fail.clone(),
        })),
    )
    .unwrap();
    s_fail.bind_content_snapshot(snap.clone()).unwrap();
    let tok_f = accept_push(
        &mut s_fail,
        Phase::Play,
        &push_wire(
            pack_uuid(2),
            "https://cdn.example.org/mount-fail.zip",
            &sha1,
            true,
            None,
        ),
    );
    assert!(matches!(
        s_fail.verify_and_apply_resource_pack(tok_f, &arch).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            responses,
            epoch_poisoned: true,
            ..
        } if responses.iter().map(|r| r.action).collect::<Vec<_>>()
            == vec![ResourcePackAction::Downloaded, ResourcePackAction::FailedReload]
    ));
    assert_eq!(m_fail.borrow().mounted.len(), 0);
    assert!(m_fail.borrow().unmount_calls >= 1);

    // 3. Mounter leaving dirty state on unmount fails into_consumer().
    let m_dirty = Rc::new(RefCell::new(MounterState {
        leave_dirty_on_unmount: true,
        ..Default::default()
    }));
    let mut s_dirty = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m_dirty,
        })),
    )
    .unwrap();
    s_dirty.bind_content_snapshot(snap).unwrap();
    let tok_d = accept_push(
        &mut s_dirty,
        Phase::Play,
        &push_wire(
            pack_uuid(3),
            "https://cdn.example.org/dirty-mount.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        s_dirty
            .verify_and_apply_resource_pack(tok_d, &arch)
            .unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    assert!(s_dirty.into_consumer().is_err());
}

#[test]
fn aggregate_active_resource_pack_byte_budget_enforced_and_freed_on_pop() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits {
        max_resource_pack_archive_bytes: 20,
        max_active_resource_pack_total_bytes: 32,
        ..Default::default()
    };
    assert!(limits.max_active_resource_pack_total_bytes <= MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES);
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = vec![0x5a_u8; 20];
    let sha1 = Sha1Digest::compute(&raw).to_hex();
    let arch = sample_archive(&raw, resource_meta(vec![]), vec![]);

    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint().with_max_total_archive_bytes(32).unwrap(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();

    // First 20-byte pack fits within 32-byte budget.
    let p1 = pack_uuid(1);
    let t1 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/b1.zip", &sha1, false, None),
    );
    let applied1 = match sess.verify_and_apply_resource_pack(t1, &arch).unwrap() {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected first pack applied, got {other:?}"),
    };

    // Second 20-byte pack exceeds 32-byte aggregate budget (20 + 20 = 40 > 32).
    let p2 = pack_uuid(2);
    let t2 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p2, "https://cdn.example.org/b2.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t2, &arch).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::HostApplyFailed(_),
            responses,
            epoch_poisoned: false,
            ..
        } if responses.iter().map(|r| r.action).collect::<Vec<_>>()
            == vec![ResourcePackAction::Downloaded, ResourcePackAction::FailedReload]
    ));
    assert_eq!(sess.state(), ResourceSessionState::Active);
    assert_eq!(
        sess.consumer().unwrap().active_resource_packs(1, &lt).len(),
        1
    );

    // Popping pack 1 frees 20 bytes so pack 3 succeeds.
    sess.handle_resource_pack_pop(Phase::Play, &pop_wire(Some(p1)))
        .unwrap();
    let p3 = pack_uuid(3);
    let t3 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p3, "https://cdn.example.org/b3.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess.verify_and_apply_resource_pack(t3, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));

    // Endpoint directly enforces its configured aggregate byte budget across staged + active packs.
    let m_ep = Rc::new(RefCell::new(MounterState::default()));
    let mut ep = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m_ep.clone(),
    }))
    .with_max_total_archive_bytes(32)
    .unwrap();
    let mut pack_a = applied1.clone();
    pack_a.id = pack_uuid(10);
    let mut pack_b = applied1;
    pack_b.id = pack_uuid(11);
    ep.stage_resource_pack(1, &pack_a, &arch).unwrap();
    assert!(matches!(
        ep.stage_resource_pack(1, &pack_b, &arch),
        Err(Error::Limit(_))
    ));

    // Lowering the byte cap below currently staged bytes refuses without losing the staged pack.
    assert!(matches!(
        ep.set_max_total_archive_bytes(16),
        Err(Error::Limit(_))
    ));
    ep.set_max_total_archive_bytes(20).unwrap();
    ep.activate_resource_pack(1, pack_a.id).unwrap();
    let lease_a = m_ep.borrow().mounted.get(&pack_a.id).unwrap().2.clone();
    assert!(lease_a.is_live());

    // Lowering the byte cap below currently active bytes refuses without dropping, revoking, or
    // unmounting the endpoint in both mutating and consuming builder variants.
    assert!(matches!(
        ep.set_max_total_archive_bytes(16),
        Err(Error::Limit(_))
    ));
    let (cap_err, ep_back) = ep
        .with_max_total_archive_bytes(16)
        .expect_err("consuming builder must preserve endpoint on cap rejection");
    assert!(matches!(cap_err, Error::Limit(_)));
    assert_eq!(ep_back.active_resource_packs(1, &lt).len(), 1);
    assert!(lease_a.is_live());
    assert_eq!(m_ep.borrow().unmount_calls, 0);
}

#[test]
fn mounted_pack_lease_revokes_immediately_on_step19_revocation_and_prunes() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MountedPackLease>();

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (mut host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"lease-bound-pack-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // 1. Step 19 snapshot rotation immediately invalidates MountedPackLease before any Step 24 call.
    let m_state = Rc::new(RefCell::new(MounterState::default()));
    let mut sess = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m_state.clone(),
        })),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();
    let p1 = pack_uuid(41);
    let t1 = accept_push(
        &mut sess,
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/lease1.zip", &sha1, false, None),
    );
    let applied = match sess.verify_and_apply_resource_pack(t1, &arch).unwrap() {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied, got {other:?}"),
    };
    let lease = m_state.borrow().mounted.get(&p1).unwrap().2.clone();
    assert_eq!(lease.epoch(), 1);
    assert_eq!(lease.pack_id(), p1);
    assert_eq!(lease.lifetime(), &lt);
    assert_eq!(lease.semantic_digest(), applied.semantic_digest);
    assert_eq!(lease.content_publication_id(), Some(snap.publication_id()));
    assert!(lease.is_live());
    assert!(lease.is_live_for(1, &lt));
    assert!(m_state.borrow().can_serve(p1, 1, &lt));

    // Rotate Step 19 host without calling any Step 24 method.
    host.rotate_lifetime(lifetime(2));
    assert!(!lease.is_live());
    assert!(!lease.is_live_for(1, &lt));
    assert!(!m_state.borrow().can_serve(p1, 1, &lt));

    // poll_snapshot_liveness eagerly poisons the session and unmounts the backend.
    assert!(matches!(
        sess.poll_snapshot_liveness(),
        Err(Error::State(_))
    ));
    assert_eq!(sess.state(), ResourceSessionState::Failed);
    assert!(m_state.borrow().mounted.is_empty());
    assert!(m_state.borrow().unmount_calls >= 1);

    // 2. Direct endpoint prune_revoked_mounts removes & unmounts packs bound to revoked snapshots.
    let (mut host2, snap2) = commit_step19_snapshot(1, lt.clone());
    let m2 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep2 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m2.clone(),
    }));
    let mut pack2 = applied.clone();
    pack2.id = pack_uuid(42);
    pack2.content_publication_id = Some(snap2.publication_id());
    pack2.content_snapshot = Some(snap2);
    ep2.stage_resource_pack(1, &pack2, &arch).unwrap();
    ep2.activate_resource_pack(1, pack2.id).unwrap();
    let lease2 = m2.borrow().mounted.get(&pack2.id).unwrap().2.clone();
    assert!(lease2.is_live());
    host2.rotate_lifetime(lifetime(2));
    assert!(!lease2.is_live());
    assert_eq!(ep2.prune_revoked_mounts().unwrap(), 1);
    assert!(m2.borrow().mounted.is_empty());
    assert!(ep2.verify_clean_state().is_ok());

    // 3. Dropping an endpoint without explicit revoke flips its lease dead and invokes unmount_pack.
    let (_host3, snap3) = commit_step19_snapshot(1, lt.clone());
    let m3 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep3 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m3.clone(),
    }));
    let mut pack3 = applied;
    pack3.id = pack_uuid(43);
    pack3.content_publication_id = Some(snap3.publication_id());
    pack3.content_snapshot = Some(snap3);
    ep3.stage_resource_pack(1, &pack3, &arch).unwrap();
    ep3.activate_resource_pack(1, pack3.id).unwrap();
    let lease3 = m3.borrow().mounted.get(&pack3.id).unwrap().2.clone();
    assert!(lease3.is_live());
    drop(ep3);
    assert!(!lease3.is_live());
    assert!(m3.borrow().mounted.is_empty());
    assert!(m3.borrow().unmount_calls >= 1);
}

#[test]
fn failed_into_consumer_handoff_preserves_sole_owner_endpoint_for_retry_and_quarantine() {
    struct SoleOwnerRetryMounter {
        mounted: BTreeMap<[u8; 16], (u64, MountedPackLease)>,
        fail_unmounts_remaining: usize,
        observed_lease_tx: std::sync::mpsc::Sender<MountedPackLease>,
    }

    impl ResourcePackAssetMounter for SoleOwnerRetryMounter {
        fn mount_verified_pack(
            &mut self,
            epoch: u64,
            pack: &VerifiedResourcePack,
            _archive: &ResourcePackArchive,
            lease: MountedPackLease,
        ) -> Result<()> {
            let _ = self.observed_lease_tx.send(lease.clone());
            self.mounted.insert(pack.id, (epoch, lease));
            Ok(())
        }

        fn unmount_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
            if self.fail_unmounts_remaining > 0 {
                self.fail_unmounts_remaining -= 1;
                return Err(Error::State("sole-owner mounter failed unmount"));
            }
            match pack_id {
                Some(id) => {
                    if self.mounted.get(&id).map(|(e, _)| *e) == Some(epoch) {
                        self.mounted.remove(&id);
                    }
                }
                None => self.mounted.retain(|_, (e, _)| *e != epoch),
            }
            Ok(())
        }

        fn verify_pack_unmounted(&self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
            if self.mounted.get(&pack_id).is_some_and(|(e, _)| *e == epoch) {
                Err(Error::State("sole-owner mounter pack still mounted"))
            } else {
                Ok(())
            }
        }

        fn verify_epoch_unmounted(&self, epoch: u64) -> Result<()> {
            if self.mounted.values().any(|(e, _)| *e == epoch) {
                Err(Error::State("sole-owner mounter epoch still mounted"))
            } else {
                Ok(())
            }
        }

        fn verify_clean_state(&self) -> Result<()> {
            if self.mounted.is_empty() {
                Ok(())
            } else {
                Err(Error::State("sole-owner mounter left dirty"))
            }
        }
    }

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let (_host, snap) = commit_step19_snapshot(1, lt.clone());
    let raw = b"sole-owner-handoff-bytes";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // Case A: transient unmount failure returns dirty endpoint via ConsumerHandoffError;
    // retrying unmount cleans it so epoch 2 can reuse it safely.
    let (tx_a, rx_a) = std::sync::mpsc::channel();
    let ep_a = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(SoleOwnerRetryMounter {
        mounted: BTreeMap::new(),
        fail_unmounts_remaining: 1,
        observed_lease_tx: tx_a,
    }));
    let mut sess1 =
        ResourceSemanticsSession::new(1, default_resource_inventory(lt.clone(), limits), ep_a)
            .unwrap();
    sess1.bind_content_snapshot(snap).unwrap();
    let tok1 = accept_push(
        &mut sess1,
        Phase::Play,
        &push_wire(
            pack_uuid(51),
            "https://cdn.example.org/so1.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess1.verify_and_apply_resource_pack(tok1, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let lease_a = rx_a.try_recv().unwrap();
    assert!(lease_a.is_live());

    let handoff_err: ConsumerHandoffError<ResourceSemanticsEndpoint> = sess1
        .into_consumer()
        .expect_err("dirty mounter must fail handoff");
    assert!(matches!(handoff_err.error(), Error::State(_)));
    assert!(!lease_a.is_live());
    let dirty_ep = handoff_err
        .into_consumer()
        .expect("sole-owner endpoint preserved on failed handoff");
    assert!(dirty_ep.verify_clean_state().is_err());

    // Refused session construction (epoch == 0, dirty new, dirty unavailable) preserves the
    // sole-owner endpoint inside ConsumerHandoffError without dropping it.
    let lt2 = lifetime(2);
    let err_zero = match ResourceSemanticsSession::new(
        0,
        default_resource_inventory(lt2.clone(), limits),
        dirty_ep,
    ) {
        Err(err) => err,
        Ok(_) => panic!("epoch 0 must fail admission"),
    };
    assert!(matches!(err_zero.error(), Error::Invalid(_)));
    let dirty_ep = err_zero
        .into_consumer()
        .expect("epoch 0 refusal preserves consumer");

    let err_new = match ResourceSemanticsSession::new(
        2,
        default_resource_inventory(lt2.clone(), limits),
        dirty_ep,
    ) {
        Err(err) => err,
        Ok(_) => panic!("dirty consumer must fail Session::new"),
    };
    assert!(matches!(err_new.error(), Error::State(_)));
    let dirty_ep = err_new
        .into_consumer()
        .expect("Session::new refusal preserves consumer");

    let err_unavail = match ResourceSemanticsSession::unavailable(
        2,
        ResourceSemanticsUnavailableReason::HostNotInitialized,
        dirty_ep,
    ) {
        Err(err) => err,
        Ok(_) => panic!("dirty consumer must fail Session::unavailable"),
    };
    assert!(matches!(err_unavail.error(), Error::State(_)));
    let mut dirty_ep = err_unavail
        .into_consumer()
        .expect("Session::unavailable refusal preserves consumer");

    // Retry cleanup on the recovered endpoint, then reuse in epoch 2.
    dirty_ep.retry_unmount_epoch(1).unwrap();
    assert!(dirty_ep.verify_clean_state().is_ok());

    let (_host2, snap2) = commit_step19_snapshot(2, lt2.clone());
    let mut sess2 =
        ResourceSemanticsSession::new(2, default_resource_inventory(lt2, limits), dirty_ep)
            .unwrap();
    sess2.bind_content_snapshot(snap2).unwrap();
    let tok2 = accept_push(
        &mut sess2,
        Phase::Play,
        &push_wire(
            pack_uuid(52),
            "https://cdn.example.org/so2.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess2.verify_and_apply_resource_pack(tok2, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let recovered_clean = sess2.into_consumer().expect("clean retry handoff");
    assert!(recovered_clean.verify_clean_state().is_ok());

    // Case B: permanently stuck mounter can still be extracted for quarantine via into_asset_mounter.
    let (tx_b, rx_b) = std::sync::mpsc::channel();
    let ep_b = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(SoleOwnerRetryMounter {
        mounted: BTreeMap::new(),
        fail_unmounts_remaining: usize::MAX,
        observed_lease_tx: tx_b,
    }));
    let (_host_b, snap_b) = commit_step19_snapshot(1, lt.clone());
    let mut sess_b =
        ResourceSemanticsSession::new(1, default_resource_inventory(lt, limits), ep_b).unwrap();
    sess_b.bind_content_snapshot(snap_b).unwrap();
    let tok_b = accept_push(
        &mut sess_b,
        Phase::Play,
        &push_wire(
            pack_uuid(53),
            "https://cdn.example.org/so3.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess_b.verify_and_apply_resource_pack(tok_b, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let lease_b = rx_b.try_recv().unwrap();
    let err_b = sess_b
        .into_consumer()
        .expect_err("stuck mounter must fail handoff");
    let mut stuck_ep = err_b
        .into_consumer()
        .expect("sole-owner endpoint preserved for quarantine");
    assert!(stuck_ep.asset_mounter().is_some());
    assert!(stuck_ep.asset_mounter_mut().is_some());
    let mounter = stuck_ep
        .into_asset_mounter()
        .expect("sole-owner mounter extracted");
    assert!(!lease_b.is_live());
    assert!(mounter.verify_clean_state().is_err());
}

#[test]
fn mounted_pack_lease_stays_non_live_until_mount_commits() {
    struct CallbackObservingMounter {
        fail_mount: bool,
        revoke_during_mount: Option<(Rc<RefCell<ContentTransactionHost>>, ContentLifetime)>,
        live_during_callback: Vec<bool>,
        captured_leases: Vec<MountedPackLease>,
        mounted: BTreeMap<[u8; 16], (u64, MountedPackLease)>,
    }

    impl ResourcePackAssetMounter for CallbackObservingMounter {
        fn mount_verified_pack(
            &mut self,
            epoch: u64,
            pack: &VerifiedResourcePack,
            _archive: &ResourcePackArchive,
            lease: MountedPackLease,
        ) -> Result<()> {
            self.live_during_callback.push(lease.is_live());
            self.captured_leases.push(lease.clone());
            if let Some((host, next_lt)) = self.revoke_during_mount.take() {
                host.borrow_mut().rotate_lifetime(next_lt);
            }
            if self.fail_mount {
                return Err(Error::State("mount failed in callback"));
            }
            self.mounted.insert(pack.id, (epoch, lease));
            Ok(())
        }

        fn unmount_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
            match pack_id {
                Some(id) => {
                    if self.mounted.get(&id).map(|(e, _)| *e) == Some(epoch) {
                        self.mounted.remove(&id);
                    }
                }
                None => self.mounted.retain(|_, (e, _)| *e != epoch),
            }
            Ok(())
        }

        fn verify_pack_unmounted(&self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
            if self.mounted.get(&pack_id).is_some_and(|(e, _)| *e == epoch) {
                Err(Error::State("observing mounter pack still mounted"))
            } else {
                Ok(())
            }
        }

        fn verify_epoch_unmounted(&self, epoch: u64) -> Result<()> {
            if self.mounted.values().any(|(e, _)| *e == epoch) {
                Err(Error::State("observing mounter epoch still mounted"))
            } else {
                Ok(())
            }
        }

        fn verify_clean_state(&self) -> Result<()> {
            if self.mounted.is_empty() {
                Ok(())
            } else {
                Err(Error::State("observing mounter dirty"))
            }
        }
    }

    struct SharedObservingMounter(Rc<RefCell<CallbackObservingMounter>>);
    impl ResourcePackAssetMounter for SharedObservingMounter {
        fn mount_verified_pack(
            &mut self,
            epoch: u64,
            pack: &VerifiedResourcePack,
            archive: &ResourcePackArchive,
            lease: MountedPackLease,
        ) -> Result<()> {
            self.0
                .borrow_mut()
                .mount_verified_pack(epoch, pack, archive, lease)
        }
        fn unmount_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
            self.0.borrow_mut().unmount_pack(epoch, pack_id)
        }
        fn verify_pack_unmounted(&self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
            self.0.borrow().verify_pack_unmounted(epoch, pack_id)
        }
        fn verify_epoch_unmounted(&self, epoch: u64) -> Result<()> {
            self.0.borrow().verify_epoch_unmounted(epoch)
        }
        fn verify_clean_state(&self) -> Result<()> {
            self.0.borrow().verify_clean_state()
        }
    }

    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let raw = b"two-phase-lease-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // 1. Failing mount_verified_pack: lease is non-live during callback and stays non-live.
    let (_h1, s1) = commit_step19_snapshot(1, lt.clone());
    let obs1 = Rc::new(RefCell::new(CallbackObservingMounter {
        fail_mount: true,
        revoke_during_mount: None,
        live_during_callback: vec![],
        captured_leases: vec![],
        mounted: BTreeMap::new(),
    }));
    let mut sess1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(SharedObservingMounter(
            obs1.clone(),
        ))),
    )
    .unwrap();
    sess1.bind_content_snapshot(s1).unwrap();
    let t1 = accept_push(
        &mut sess1,
        Phase::Play,
        &push_wire(
            pack_uuid(61),
            "https://cdn.example.org/l1.zip",
            &sha1,
            true,
            None,
        ),
    );
    assert!(matches!(
        sess1.verify_and_apply_resource_pack(t1, &arch).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            epoch_poisoned: true,
            ..
        }
    ));
    assert_eq!(obs1.borrow().live_during_callback, vec![false]);
    assert!(!obs1.borrow().captured_leases[0].is_live());

    // 2. Snapshot revoked inside mount_verified_pack returning Ok: lease never becomes live.
    let (h2, s2) = commit_step19_snapshot(1, lt.clone());
    let h2_rc = Rc::new(RefCell::new(h2));
    let obs2 = Rc::new(RefCell::new(CallbackObservingMounter {
        fail_mount: false,
        revoke_during_mount: Some((h2_rc, lifetime(2))),
        live_during_callback: vec![],
        captured_leases: vec![],
        mounted: BTreeMap::new(),
    }));
    let mut sess2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(SharedObservingMounter(
            obs2.clone(),
        ))),
    )
    .unwrap();
    sess2.bind_content_snapshot(s2).unwrap();
    let t2 = accept_push(
        &mut sess2,
        Phase::Play,
        &push_wire(
            pack_uuid(62),
            "https://cdn.example.org/l2.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess2.verify_and_apply_resource_pack(t2, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(obs2.borrow().live_during_callback, vec![false]);
    assert!(!obs2.borrow().captured_leases[0].is_live());
    assert!(obs2.borrow().mounted.is_empty());

    // 3. Succeeding mount: lease is non-live during callback and live only after commit.
    let (_h3, s3) = commit_step19_snapshot(1, lt.clone());
    let obs3 = Rc::new(RefCell::new(CallbackObservingMounter {
        fail_mount: false,
        revoke_during_mount: None,
        live_during_callback: vec![],
        captured_leases: vec![],
        mounted: BTreeMap::new(),
    }));
    let mut sess3 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(SharedObservingMounter(
            obs3.clone(),
        ))),
    )
    .unwrap();
    sess3.bind_content_snapshot(s3).unwrap();
    let t3 = accept_push(
        &mut sess3,
        Phase::Play,
        &push_wire(
            pack_uuid(63),
            "https://cdn.example.org/l3.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess3.verify_and_apply_resource_pack(t3, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    assert_eq!(obs3.borrow().live_during_callback, vec![false]);
    assert!(obs3.borrow().captured_leases[0].is_live());
}

#[test]
fn failed_unmount_during_pop_or_rollback_poisons_live_session() {
    let lt = lifetime(1);
    let limits = ResourceSemanticsLimits::default();
    let raw = b"unmount-ack-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    // 1. Explicit unmount_pack Err during selective pop while another pack remains active
    //    poisons the session immediately, blocks further pushes, revokes the popped lease,
    //    and preserves the dirty endpoint inside ConsumerHandoffError.
    let (_h1, s1) = commit_step19_snapshot(1, lt.clone());
    let m1 = Rc::new(RefCell::new(MounterState::default()));
    let mut sess1 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m1.clone(),
        })),
    )
    .unwrap();
    sess1.bind_content_snapshot(s1).unwrap();
    let p1 = pack_uuid(71);
    let p2 = pack_uuid(72);
    let t1 = accept_push(
        &mut sess1,
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/u1.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess1.verify_and_apply_resource_pack(t1, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let t2 = accept_push(
        &mut sess1,
        Phase::Play,
        &push_wire(p2, "https://cdn.example.org/u2.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess1.verify_and_apply_resource_pack(t2, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let lease_p1 = m1.borrow().mounted.get(&p1).unwrap().2.clone();
    assert!(lease_p1.is_live());

    m1.borrow_mut().fail_unmount = true;
    assert!(matches!(
        sess1.handle_resource_pack_pop(Phase::Play, &pop_wire(Some(p1))),
        Err(Error::State(_))
    ));
    assert_eq!(sess1.state(), ResourceSessionState::Failed);
    assert!(!lease_p1.is_live());
    assert!(sess1.verify_ready_for_play_evidence().is_err());
    assert!(sess1
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(
                pack_uuid(73),
                "https://cdn.example.org/u3.zip",
                &sha1,
                false,
                None,
            ),
        )
        .is_err());
    let handoff1 = sess1
        .into_consumer()
        .expect_err("failed unmount must fail handoff");
    assert!(handoff1.into_consumer().is_some());

    // 2. Buggy mounter returning Ok(()) while still retaining the only mount is caught by
    //    verify_clean_state() during pop, poisoning the session and blocking further pushes.
    let (_h2, s2) = commit_step19_snapshot(1, lt.clone());
    let m2 = Rc::new(RefCell::new(MounterState::default()));
    let mut sess2 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m2.clone(),
        })),
    )
    .unwrap();
    sess2.bind_content_snapshot(s2).unwrap();
    let p_silent = pack_uuid(74);
    let t_silent = accept_push(
        &mut sess2,
        Phase::Play,
        &push_wire(
            p_silent,
            "https://cdn.example.org/u-silent.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess2
            .verify_and_apply_resource_pack(t_silent, &arch)
            .unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    m2.borrow_mut().leave_dirty_on_unmount = true;
    assert!(matches!(
        sess2.handle_resource_pack_pop(Phase::Play, &pop_wire(Some(p_silent))),
        Err(Error::State(_))
    ));
    assert_eq!(sess2.state(), ResourceSessionState::Failed);
    assert!(sess2
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(
                pack_uuid(75),
                "https://cdn.example.org/u-after.zip",
                &sha1,
                false,
                None,
            ),
        )
        .is_err());
    let handoff2 = sess2
        .into_consumer()
        .expect_err("silent dirty unmount must fail handoff");
    assert!(handoff2.into_consumer().is_some());

    // 3. Failed unmount during optional-pack mount rollback poisons the session immediately
    //    instead of returning a recoverable optional rejection.
    let (_h3, s3) = commit_step19_snapshot(1, lt.clone());
    let m3 = Rc::new(RefCell::new(MounterState {
        fail_mount: true,
        fail_unmount: true,
        ..Default::default()
    }));
    let mut sess3 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m3,
        })),
    )
    .unwrap();
    sess3.bind_content_snapshot(s3).unwrap();
    let t_rb = accept_push(
        &mut sess3,
        Phase::Play,
        &push_wire(
            pack_uuid(76),
            "https://cdn.example.org/u-rb.zip",
            &sha1,
            false,
            None,
        ),
    );
    assert!(matches!(
        sess3.verify_and_apply_resource_pack(t_rb, &arch),
        Err(Error::State(_))
    ));
    assert_eq!(sess3.state(), ResourceSessionState::Failed);
    assert!(sess3
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(
                pack_uuid(77),
                "https://cdn.example.org/u-rb2.zip",
                &sha1,
                false,
                None,
            ),
        )
        .is_err());
    let handoff3 = sess3
        .into_consumer()
        .expect_err("failed rollback unmount must fail handoff");
    assert!(handoff3.into_consumer().is_some());

    // 4. Direct endpoint prune_revoked_mounts propagates unmount errors and retry recovers.
    let (mut h4, s4) = commit_step19_snapshot(1, lt.clone());
    let m4 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep4 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m4.clone(),
    }));
    let mut sess_seed = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess_seed.bind_content_snapshot(s4.clone()).unwrap();
    let t_seed = accept_push(
        &mut sess_seed,
        Phase::Play,
        &push_wire(
            pack_uuid(78),
            "https://cdn.example.org/u-seed.zip",
            &sha1,
            false,
            None,
        ),
    );
    let mut pack4 = match sess_seed
        .verify_and_apply_resource_pack(t_seed, &arch)
        .unwrap()
    {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied, got {other:?}"),
    };
    pack4.id = pack_uuid(79);
    pack4.content_publication_id = Some(s4.publication_id());
    pack4.content_snapshot = Some(s4);
    ep4.stage_resource_pack(1, &pack4, &arch).unwrap();
    ep4.activate_resource_pack(1, pack4.id).unwrap();
    h4.rotate_lifetime(lifetime(2));
    m4.borrow_mut().fail_unmount = true;
    assert!(matches!(ep4.prune_revoked_mounts(), Err(Error::State(_))));
    // Second prune_revoked_mounts() with empty to_unmount must STILL fail (never return Ok(0)).
    assert!(matches!(ep4.prune_revoked_mounts(), Err(Error::State(_))));
    m4.borrow_mut().fail_unmount = false;
    assert!(ep4.retry_unmount_epoch(1).is_ok());
    assert_eq!(ep4.prune_revoked_mounts().unwrap(), 0);

    // 5. Selective pop false-success (mounter returns Ok(()) without releasing p1 while p2 stays
    //    mounted) is caught immediately by verify_pack_unmounted, poisoning the session.
    let (_h5, s5) = commit_step19_snapshot(1, lt.clone());
    let m5 = Rc::new(RefCell::new(MounterState::default()));
    let mut sess5 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m5.clone(),
        })),
    )
    .unwrap();
    sess5.bind_content_snapshot(s5).unwrap();
    let p5a = pack_uuid(81);
    let p5b = pack_uuid(82);
    let t5a = accept_push(
        &mut sess5,
        Phase::Play,
        &push_wire(p5a, "https://cdn.example.org/u5a.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess5.verify_and_apply_resource_pack(t5a, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    let t5b = accept_push(
        &mut sess5,
        Phase::Play,
        &push_wire(p5b, "https://cdn.example.org/u5b.zip", &sha1, false, None),
    );
    assert!(matches!(
        sess5.verify_and_apply_resource_pack(t5b, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    m5.borrow_mut().leave_dirty_on_unmount = true;
    assert!(matches!(
        sess5.handle_resource_pack_pop(Phase::Play, &pop_wire(Some(p5a))),
        Err(Error::State(_))
    ));
    assert_eq!(sess5.state(), ResourceSessionState::Failed);
    assert!(sess5
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(
                pack_uuid(83),
                "https://cdn.example.org/u5c.zip",
                &sha1,
                false,
                None,
            ),
        )
        .is_err());
    assert!(sess5.into_consumer().is_err());

    // 6. Teardown unmount error is preserved through into_consumer() even when mounter reports
    //    clean, blocks reuse until retry_unmount_epoch(1) succeeds, and clears cleanly afterward.
    let m6 = Rc::new(RefCell::new(MounterState {
        fail_unmount: true,
        ..Default::default()
    }));
    let sess6 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt.clone(), limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m6.clone(),
        })),
    )
    .unwrap();
    let handoff6 = sess6
        .into_consumer()
        .expect_err("teardown error must fail into_consumer even with empty mount map");
    let ep6 = handoff6.into_consumer().expect("endpoint preserved");
    let err_reuse = match ResourceSemanticsSession::new(
        2,
        default_resource_inventory(lifetime(2), limits),
        ep6,
    ) {
        Err(err) => err,
        Ok(_) => panic!("endpoint with unconfirmed unmount must not be admitted"),
    };
    let mut ep6 = err_reuse.into_consumer().expect("endpoint preserved");
    m6.borrow_mut().fail_unmount = false;
    ep6.retry_unmount_epoch(1).unwrap();
    assert!(ep6.verify_clean_state().is_ok());
    let sess6_next =
        ResourceSemanticsSession::new(2, default_resource_inventory(lifetime(2), limits), ep6)
            .unwrap();
    assert!(sess6_next.into_consumer().is_ok());

    // 7. Dropping a session whose epoch teardown fails records pending_unmount_epochs so
    //    ResourceSemanticsEndpoint::drop performs a best-effort retry.
    let m7 = Rc::new(RefCell::new(MounterState {
        fail_unmount: true,
        ..Default::default()
    }));
    let sess7 = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt, limits),
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m7.clone(),
        })),
    )
    .unwrap();
    drop(sess7);
    assert!(m7.borrow().unmount_calls >= 2);
}

#[test]
fn retry_unmount_epoch_recovers_multiple_pending_epochs_without_reinserting_cleaned_epoch() {
    let limits = ResourceSemanticsLimits::default();
    let lt1 = lifetime(1);
    let lt2 = lifetime(2);
    let lt3 = lifetime(3);
    let raw = b"multi-epoch-retry-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    let (_h1, s1) = commit_step19_snapshot(1, lt1.clone());
    let mut sess_seed = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt1.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess_seed.bind_content_snapshot(s1.clone()).unwrap();
    let t_seed = accept_push(
        &mut sess_seed,
        Phase::Play,
        &push_wire(
            pack_uuid(90),
            "https://cdn.example.org/me-seed.zip",
            &sha1,
            false,
            None,
        ),
    );
    let template = match sess_seed
        .verify_and_apply_resource_pack(t_seed, &arch)
        .unwrap()
    {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied, got {other:?}"),
    };

    let make_pack =
        |id_byte: u8, epoch: u64, lt: &ContentLifetime, snap: &PublishedContentSnapshot| {
            let mut p = template.clone();
            p.id = pack_uuid(id_byte);
            p.epoch = epoch;
            p.lifetime = lt.clone();
            p.content_publication_id = Some(snap.publication_id());
            p.content_snapshot = Some(snap.clone());
            p
        };

    let (_h2, s2) = commit_step19_snapshot(2, lt2.clone());
    let (_h3, s3) = commit_step19_snapshot(3, lt3.clone());
    let pack1 = make_pack(91, 1, &lt1, &s1);
    let pack2 = make_pack(92, 2, &lt2, &s2);
    let pack3 = make_pack(93, 3, &lt3, &s3);
    let dp3 = PublishedDatapackState {
        epoch: 3,
        lifetime: lt3.clone(),
        claimed_known_packs: vec![],
        registries: BTreeMap::new(),
        semantic_digest: Sha256Digest::compute(b"dp3-retry"),
        content_snapshot: None,
    };

    // Part 1: Epochs 1 and 2 both fail unmount; retrying epoch 1 unmounts epoch 1 without
    // reinserting it while epoch 2 stays pending, and retrying epoch 2 then recovers cleanly.
    let m1 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep1 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m1.clone(),
    }));
    ep1.stage_resource_pack(1, &pack1, &arch).unwrap();
    ep1.activate_resource_pack(1, pack1.id).unwrap();
    ep1.stage_resource_pack(2, &pack2, &arch).unwrap();
    ep1.activate_resource_pack(2, pack2.id).unwrap();

    m1.borrow_mut().fail_unmount = true;
    assert!(matches!(
        ep1.pop_resource_pack(1, None),
        Err(Error::State(_))
    ));
    assert!(matches!(
        ep1.pop_resource_pack(2, None),
        Err(Error::State(_))
    ));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1, 2]));
    assert_eq!(m1.borrow().mounted.len(), 2);

    m1.borrow_mut().fail_unmount = false;
    assert!(matches!(ep1.retry_unmount_epoch(1), Err(Error::State(_))));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([2]));
    assert!(!m1.borrow().mounted.contains_key(&pack1.id));
    assert!(m1.borrow().mounted.contains_key(&pack2.id));
    assert!(ep1.verify_clean_state().is_err());
    assert!(ep1.stage_resource_pack(1, &pack1, &arch).is_err());
    assert!(ep1.stage_datapack_state(3, &dp3).is_err());

    ep1.retry_unmount_epoch(2).unwrap();
    assert!(ep1.pending_unmount_epochs().is_empty());
    assert!(m1.borrow().mounted.is_empty());
    assert!(ep1.verify_clean_state().is_ok());

    let sess_next =
        ResourceSemanticsSession::new(3, default_resource_inventory(lt3.clone(), limits), ep1)
            .unwrap();
    assert!(sess_next.into_consumer().is_ok());

    // Part 2: Retrying pending epoch 2 while epoch 1 remains active removes epoch 2 without
    // reinserting it, yet retains last_unmount_error until epoch 1 is also cleaned.
    let m2 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep2 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m2.clone(),
    }));
    ep2.stage_resource_pack(1, &pack1, &arch).unwrap();
    ep2.activate_resource_pack(1, pack1.id).unwrap();
    ep2.stage_resource_pack(2, &pack2, &arch).unwrap();
    ep2.activate_resource_pack(2, pack2.id).unwrap();

    m2.borrow_mut().fail_unmount = true;
    assert!(matches!(
        ep2.pop_resource_pack(2, None),
        Err(Error::State(_))
    ));
    assert_eq!(ep2.pending_unmount_epochs(), &BTreeSet::from([2]));

    m2.borrow_mut().fail_unmount = false;
    assert!(matches!(ep2.retry_unmount_epoch(2), Err(Error::State(_))));
    assert!(ep2.pending_unmount_epochs().is_empty());
    assert!(!m2.borrow().mounted.contains_key(&pack2.id));
    assert!(m2.borrow().mounted.contains_key(&pack1.id));
    assert!(ep2.stage_resource_pack(3, &pack3, &arch).is_err());

    ep2.retry_unmount_epoch(1).unwrap();
    assert!(m2.borrow().mounted.is_empty());
    assert!(ep2.verify_clean_state().is_ok());
    ep2.stage_resource_pack(3, &pack3, &arch).unwrap();
}

#[test]
fn prune_revoked_mounts_retains_global_verify_clean_state_failure_until_retry() {
    let limits = ResourceSemanticsLimits::default();
    let lt1 = lifetime(1);
    let lt2 = lifetime(2);
    let lt3 = lifetime(3);
    let raw = b"prune-clean-state-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    let (mut h1, s1) = commit_step19_snapshot(1, lt1.clone());
    let (mut h2, s2) = commit_step19_snapshot(2, lt2.clone());
    let (_h3, s3) = commit_step19_snapshot(3, lt3.clone());
    let mut sess_seed = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt1.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess_seed.bind_content_snapshot(s1.clone()).unwrap();
    let t_seed = accept_push(
        &mut sess_seed,
        Phase::Play,
        &push_wire(
            pack_uuid(94),
            "https://cdn.example.org/pr-seed.zip",
            &sha1,
            false,
            None,
        ),
    );
    let template = match sess_seed
        .verify_and_apply_resource_pack(t_seed, &arch)
        .unwrap()
    {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied, got {other:?}"),
    };

    let make_pack =
        |id_byte: u8, epoch: u64, lt: &ContentLifetime, snap: &PublishedContentSnapshot| {
            let mut p = template.clone();
            p.id = pack_uuid(id_byte);
            p.epoch = epoch;
            p.lifetime = lt.clone();
            p.content_publication_id = Some(snap.publication_id());
            p.content_snapshot = Some(snap.clone());
            p
        };

    let pack1 = make_pack(95, 1, &lt1, &s1);
    let pack2 = make_pack(96, 2, &lt2, &s2);
    let pack3 = make_pack(97, 3, &lt3, &s3);
    let dp3 = PublishedDatapackState {
        epoch: 3,
        lifetime: lt3.clone(),
        claimed_known_packs: vec![],
        registries: BTreeMap::new(),
        semantic_digest: Sha256Digest::compute(b"dp3-prune"),
        content_snapshot: None,
    };

    // Part 1: Non-empty to_unmount where unmount_pack/verify_pack_unmounted succeed but global
    // verify_clean_state() fails must poison endpoint state until explicit retry cleans both.
    let m1 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep1 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m1.clone(),
    }));
    ep1.stage_resource_pack(1, &pack1, &arch).unwrap();
    ep1.activate_resource_pack(1, pack1.id).unwrap();
    ep1.stage_resource_pack(2, &pack2, &arch).unwrap();
    ep1.activate_resource_pack(2, pack2.id).unwrap();

    h1.rotate_lifetime(lifetime(10));
    h2.rotate_lifetime(lifetime(20));
    m1.borrow_mut().fail_verify_clean = true;
    assert!(matches!(ep1.prune_revoked_mounts(), Err(Error::State(_))));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1, 2]));

    m1.borrow_mut().fail_verify_clean = false;
    assert!(matches!(ep1.prune_revoked_mounts(), Err(Error::State(_))));
    assert!(matches!(
        ep1.confirm_clean_state_recovery(),
        Err(Error::State(_))
    ));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1, 2]));
    assert!(ep1.verify_clean_state().is_err());
    assert!(ep1.stage_resource_pack(3, &pack3, &arch).is_err());
    assert!(ep1.stage_datapack_state(3, &dp3).is_err());

    assert!(matches!(ep1.retry_unmount_epoch(1), Err(Error::State(_))));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([2]));
    ep1.retry_unmount_epoch(2).unwrap();
    assert!(ep1.verify_clean_state().is_ok());
    assert_eq!(ep1.prune_revoked_mounts().unwrap(), 0);
    ep1.stage_resource_pack(3, &pack3, &arch).unwrap();

    // Part 2: Empty to_unmount where global verify_clean_state() fails must still record
    // last_unmount_error so subsequent prune/stage fail closed until verification-only recovery
    // (confirm_clean_state_recovery) succeeds without issuing spurious unmount_pack calls.
    let m2 = Rc::new(RefCell::new(MounterState {
        fail_verify_clean: true,
        ..Default::default()
    }));
    let mut ep_empty =
        ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
            state: m2.clone(),
        }));
    assert!(matches!(
        ep_empty.prune_revoked_mounts(),
        Err(Error::State(_))
    ));
    assert!(matches!(
        ep_empty.confirm_clean_state_recovery(),
        Err(Error::State(_))
    ));
    assert!(ep_empty.pending_unmount_epochs().is_empty());

    m2.borrow_mut().fail_verify_clean = false;
    assert!(matches!(
        ep_empty.prune_revoked_mounts(),
        Err(Error::State(_))
    ));
    assert!(ep_empty.verify_clean_state().is_err());
    assert!(ep_empty.stage_resource_pack(3, &pack3, &arch).is_err());

    ep_empty.confirm_clean_state_recovery().unwrap();
    assert_eq!(m2.borrow().unmount_calls, 0);
    assert!(ep_empty.verify_clean_state().is_ok());
    assert_eq!(ep_empty.prune_revoked_mounts().unwrap(), 0);
    ep_empty.stage_resource_pack(3, &pack3, &arch).unwrap();
}

#[test]
fn retry_unmount_epoch_verifies_epoch_release_before_clearing_pending_and_transfers_recovery_scope()
{
    let limits = ResourceSemanticsLimits::default();
    let lt1 = lifetime(1);
    let lt2 = lifetime(2);
    let raw = b"verify-epoch-unmount-pack";
    let sha1 = Sha1Digest::compute(raw).to_hex();
    let arch = sample_archive(raw, resource_meta(vec![]), vec![]);

    let (_h1, s1) = commit_step19_snapshot(1, lt1.clone());
    let (_h2, s2) = commit_step19_snapshot(2, lt2.clone());
    let mut sess_seed = ResourceSemanticsSession::new(
        1,
        default_resource_inventory(lt1.clone(), limits),
        mounted_endpoint(),
    )
    .unwrap();
    sess_seed.bind_content_snapshot(s1.clone()).unwrap();
    let t_seed = accept_push(
        &mut sess_seed,
        Phase::Play,
        &push_wire(
            pack_uuid(98),
            "https://cdn.example.org/veu-seed.zip",
            &sha1,
            false,
            None,
        ),
    );
    let template = match sess_seed
        .verify_and_apply_resource_pack(t_seed, &arch)
        .unwrap()
    {
        ResourcePackApplyOutcome::Applied { pack, .. } => *pack,
        other => panic!("expected Applied, got {other:?}"),
    };

    let make_pack =
        |id_byte: u8, epoch: u64, lt: &ContentLifetime, snap: &PublishedContentSnapshot| {
            let mut p = template.clone();
            p.id = pack_uuid(id_byte);
            p.epoch = epoch;
            p.lifetime = lt.clone();
            p.content_publication_id = Some(snap.publication_id());
            p.content_snapshot = Some(snap.clone());
            p
        };

    let pack1 = make_pack(99, 1, &lt1, &s1);
    let pack2 = make_pack(100, 2, &lt2, &s2);

    // Part 1: CodeRabbit 4998716630 exact fault scenario — silent dirty unmount returning Ok(())
    // while another epoch is pending must NOT remove the epoch's pending marker.
    let m1 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep1 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m1.clone(),
    }));
    ep1.stage_resource_pack(1, &pack1, &arch).unwrap();
    ep1.activate_resource_pack(1, pack1.id).unwrap();
    ep1.stage_resource_pack(2, &pack2, &arch).unwrap();
    ep1.activate_resource_pack(2, pack2.id).unwrap();

    m1.borrow_mut().fail_unmount = true;
    assert!(matches!(
        ep1.pop_resource_pack(1, None),
        Err(Error::State(_))
    ));
    assert!(matches!(
        ep1.pop_resource_pack(2, None),
        Err(Error::State(_))
    ));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1, 2]));
    assert_eq!(m1.borrow().mounted.len(), 2);

    m1.borrow_mut().fail_unmount = false;
    m1.borrow_mut().leave_dirty_on_unmount = true;
    assert!(matches!(ep1.retry_unmount_epoch(1), Err(Error::State(_))));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1, 2]));
    assert!(m1.borrow().mounted.contains_key(&pack1.id));
    assert!(m1.borrow().mounted.contains_key(&pack2.id));

    m1.borrow_mut().leave_dirty_on_unmount = false;
    assert!(matches!(ep1.retry_unmount_epoch(2), Err(Error::State(_))));
    assert_eq!(ep1.pending_unmount_epochs(), &BTreeSet::from([1]));
    assert!(!m1.borrow().mounted.contains_key(&pack2.id));
    assert!(m1.borrow().mounted.contains_key(&pack1.id));

    ep1.retry_unmount_epoch(1).unwrap();
    assert!(ep1.pending_unmount_epochs().is_empty());
    assert!(m1.borrow().mounted.is_empty());
    assert!(ep1.verify_clean_state().is_ok());

    // Part 2: Active epoch 1 + pending epoch 2 with leave_dirty_on_unmount keeps epoch 2 pending
    // and rejects confirm_clean_state_recovery().
    let m2 = Rc::new(RefCell::new(MounterState::default()));
    let mut ep2 = ResourceSemanticsEndpoint::with_asset_mounter(Box::new(RecordingAssetMounter {
        state: m2.clone(),
    }));
    ep2.stage_resource_pack(1, &pack1, &arch).unwrap();
    ep2.activate_resource_pack(1, pack1.id).unwrap();
    let lease1 = m2.borrow().mounted.get(&pack1.id).unwrap().2.clone();
    assert!(lease1.is_live());
    ep2.stage_resource_pack(2, &pack2, &arch).unwrap();
    ep2.activate_resource_pack(2, pack2.id).unwrap();

    m2.borrow_mut().fail_unmount = true;
    assert!(matches!(
        ep2.pop_resource_pack(2, None),
        Err(Error::State(_))
    ));
    assert_eq!(ep2.pending_unmount_epochs(), &BTreeSet::from([2]));

    m2.borrow_mut().fail_unmount = false;
    m2.borrow_mut().leave_dirty_on_unmount = true;
    assert!(matches!(ep2.retry_unmount_epoch(2), Err(Error::State(_))));
    assert_eq!(ep2.pending_unmount_epochs(), &BTreeSet::from([2]));
    assert!(matches!(
        ep2.confirm_clean_state_recovery(),
        Err(Error::State(_))
    ));

    // Part 3: into_asset_mounter_with_recovery revokes active leases and transfers the complete
    // cleanup epoch set and sticky error so another recovery owner can clean and verify it.
    let mut extracted = ep2.into_asset_mounter_with_recovery().unwrap();
    assert!(!lease1.is_live());
    assert_eq!(extracted.epochs_needing_cleanup, BTreeSet::from([1, 2]));
    assert!(extracted.last_unmount_error.is_some());

    m2.borrow_mut().leave_dirty_on_unmount = false;
    for &epoch in &extracted.epochs_needing_cleanup {
        extracted.mounter.unmount_pack(epoch, None).unwrap();
        extracted.mounter.verify_epoch_unmounted(epoch).unwrap();
    }
    extracted.mounter.verify_clean_state().unwrap();
    assert!(m2.borrow().mounted.is_empty());
}
