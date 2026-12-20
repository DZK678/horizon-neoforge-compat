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
        validate_resource_pack_url, CertifiedKnownPack, DatapackEntrySemanticValidator,
        DatapackSemanticDomain, HostResourceSemanticsInventory, ImplementedDomainProof, KnownPack,
        LocalPackRegistryEntry, PackFormatRange, PackKind, PackMetadata, PackOverlaySpec,
        PublishedDatapackState, ResolvedDatapackEntrySource, ResourceAssetDomain,
        ResourcePackAction, ResourcePackApplyOutcome, ResourcePackArchive, ResourcePackAsset,
        ResourcePackHash, ResourcePackPopPacket, ResourcePackPushDecision, ResourcePackPushPacket,
        ResourcePackRejectionReason, ResourcePackResponsePacket, ResourcePackSemanticValidator,
        ResourceSemanticsConsumer, ResourceSemanticsEndpoint, ResourceSemanticsLimits,
        ResourceSemanticsSession, ResourceSemanticsUnavailableReason, ResourceSessionState,
        SelectKnownPacksPacket, Sha1Digest, Sha256Digest, VerifiedResourcePack,
        DATA_PACK_FORMAT_1_21_1, RESOURCE_PACK_FORMAT_1_21_1,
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

#[derive(Clone, Default)]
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
    leave_dirty_on_revoke: bool,
    dp_rollbacks: Vec<u64>,
    rp_rollbacks: Vec<(u64, [u8; 16])>,
    revokes: Vec<u64>,
}

struct FaultConsumer {
    inner: ResourceSemanticsEndpoint,
    flags: Rc<RefCell<FaultFlags>>,
}

impl FaultConsumer {
    fn new(flags: Rc<RefCell<FaultFlags>>) -> Self {
        Self {
            inner: ResourceSemanticsEndpoint::new(),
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
        let f = self.flags.borrow();
        if f.panic_dp_activate {
            panic!("injected dp activate panic");
        }
        if f.fail_dp_activate {
            return Err(Error::State("injected dp activate error"));
        }
        drop(f);
        self.inner.activate_datapack_state(epoch)
    }

    fn rollback_datapack_state(&mut self, epoch: u64) {
        self.flags.borrow_mut().dp_rollbacks.push(epoch);
        self.inner.rollback_datapack_state(epoch);
    }

    fn stage_resource_pack(&mut self, epoch: u64, pack: &VerifiedResourcePack) -> Result<()> {
        let f = self.flags.borrow();
        if f.panic_rp_stage {
            panic!("injected rp stage panic");
        }
        if f.fail_rp_stage {
            return Err(Error::State("injected rp stage error"));
        }
        drop(f);
        self.inner.stage_resource_pack(epoch, pack)
    }

    fn activate_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        let f = self.flags.borrow();
        if f.panic_rp_activate {
            panic!("injected rp activate panic");
        }
        if f.fail_rp_activate {
            return Err(Error::State("injected rp activate error"));
        }
        drop(f);
        self.inner.activate_resource_pack(epoch, pack_id)
    }

    fn rollback_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) {
        let should_panic = {
            let mut f = self.flags.borrow_mut();
            f.rp_rollbacks.push((epoch, pack_id));
            f.panic_rp_rollback
        };
        if should_panic {
            panic!("injected rp rollback panic");
        }
        self.inner.rollback_resource_pack(epoch, pack_id);
    }

    fn pop_resource_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) {
        self.inner.pop_resource_pack(epoch, pack_id);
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
        "https://example.org/%2e%2e/secret.zip",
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap.clone()).unwrap();
    let p1 = pack_uuid(1);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/p1.zip", &sha1, false, None),
    )
    .unwrap();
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
    match sess.verify_and_apply_resource_pack(p1, &arch1).unwrap() {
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
        ResourcePackApplyOutcome::Applied { .. } => panic!("must not forge pack support"),
    }

    // Case 2: unimplemented NeoForge custom model loader.
    let p2 = pack_uuid(2);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p2, "https://cdn.example.org/p2.zip", &sha1, false, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(p2, &arch2).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::UnsupportedResourceDomain(
                ResourceAssetDomain::NeoForgeCustomModelLoader(_)
            ),
            ..
        }
    ));

    // Case 3: active format-34 overlay with unimplemented domain (Fonts).
    let p3 = pack_uuid(3);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p3, "https://cdn.example.org/p3.zip", &sha1, false, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(p3, &arch3).unwrap(),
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
    let mut s_no_ov =
        ResourceSemanticsSession::new(1, no_ov_inv, ResourceSemanticsEndpoint::new()).unwrap();
    let p4 = pack_uuid(4);
    s_no_ov
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(p4, "https://cdn.example.org/p4.zip", &sha1, true, None),
        )
        .unwrap();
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
    match s_no_ov.verify_and_apply_resource_pack(p4, &arch4).unwrap() {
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    let pid = pack_uuid(10);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(pid, "https://cdn.example.org/good.zip", &sha1, true, None),
    )
    .unwrap();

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
    match sess.verify_and_apply_resource_pack(pid, &arch).unwrap() {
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();
    sess.set_resource_pack_validator(Arc::new(RejectingPackValidator));

    // Missing content reference.
    let p1 = pack_uuid(1);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/p1.zip", &sha1, false, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(p1, &arch_missing)
            .unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::MissingContentReference(_),
            ..
        }
    ));

    // Custom validator rejection.
    let p2 = pack_uuid(2);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p2, "https://cdn.example.org/p2.zip", &sha1, false, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(p2, &arch_bad).unwrap(),
        ResourcePackApplyOutcome::Rejected {
            reason: ResourcePackRejectionReason::CustomSemanticValidationFailed(_),
            ..
        }
    ));

    // Download SHA-1 mismatch emits FailedDownload only.
    let p3 = pack_uuid(3);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p3, "https://cdn.example.org/p3.zip", &sha1, false, None),
    )
    .unwrap();
    let arch_tampered = sample_archive(b"tampered", resource_meta(vec![]), vec![]);
    match sess
        .verify_and_apply_resource_pack(p3, &arch_tampered)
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
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(
            p4,
            "https://cdn.example.org/p4.zip",
            &empty_sha1,
            false,
            None,
        ),
    )
    .unwrap();
    let arch_empty = sample_archive(b"", resource_meta(vec![]), vec![]);
    assert!(matches!(
        sess.verify_and_apply_resource_pack(p4, &arch_empty)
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
        ResourceSemanticsEndpoint::new(),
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
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p_good, "https://cdn.example.org/g.zip", &sha1, false, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(p_good, &good_arch)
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
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p_opt, "https://cdn.example.org/o.zip", &sha1, false, None),
    )
    .unwrap();
    assert_eq!(
        sess.decline_optional_resource_pack(p_opt).unwrap().action,
        ResourcePackAction::Declined
    );
    let p_dl = pack_uuid(4);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p_dl, "https://cdn.example.org/d.zip", &sha1, false, None),
    )
    .unwrap();
    assert_eq!(
        sess.report_resource_pack_download_failed(p_dl)
            .unwrap()
            .action,
        ResourcePackAction::FailedDownload
    );

    // Pending required pack blocks verify_ready_for_play_evidence.
    let p_req = pack_uuid(5);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p_req, "https://cdn.example.org/r.zip", &sha1, true, None),
    )
    .unwrap();
    assert!(sess.verify_ready_for_play_evidence().is_err());

    // Declining required pack poisons epoch and revokes consumer.
    assert!(sess.decline_optional_resource_pack(p_req).is_err());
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    s_strict.bind_content_snapshot(snap).unwrap();
    let p_s = pack_uuid(6);
    s_strict
        .handle_resource_pack_push(
            Phase::Configuration,
            &push_wire(p_s, "https://cdn.example.org/s.zip", &sha1, false, None),
        )
        .unwrap();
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
            .verify_and_apply_resource_pack(p_s, &bad_arch)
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    sess.bind_content_snapshot(snap).unwrap();

    let p1 = pack_uuid(1);
    let p2 = pack_uuid(2);
    let p3 = pack_uuid(3);
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p1, "https://cdn.example.org/1.zip", &sha1, false, None),
    )
    .unwrap();
    sess.verify_and_apply_resource_pack(p1, &arch).unwrap();

    sess.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p2, "https://cdn.example.org/2.zip", &sha1, false, None),
    )
    .unwrap();
    sess.verify_and_apply_resource_pack(p2, &arch).unwrap();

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

    let mut sess = ResourceSemanticsSession::new(1, inv, ResourceSemanticsEndpoint::new()).unwrap();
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
    sess.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(pid, "https://cdn.example.org/s19.zip", &sha1, true, None),
    )
    .unwrap();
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
        sess.verify_and_apply_resource_pack(pid, &arch).unwrap(),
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
    s3.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p_keep, "https://cdn.example.org/k.zip", &sha1, false, None),
    )
    .unwrap();
    assert!(matches!(
        s3.verify_and_apply_resource_pack(p_keep, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    f3.borrow_mut().fail_rp_activate = true;
    let p_fail = pack_uuid(2);
    s3.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p_fail, "https://cdn.example.org/f.zip", &sha1, false, None),
    )
    .unwrap();
    match s3.verify_and_apply_resource_pack(p_fail, &arch).unwrap() {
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
    s4.handle_resource_pack_push(
        Phase::Play,
        &push_wire(
            p_prev,
            "https://cdn.example.org/prev.zip",
            &sha1,
            false,
            None,
        ),
    )
    .unwrap();
    assert!(matches!(
        s4.verify_and_apply_resource_pack(p_prev, &arch).unwrap(),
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
    s4.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p_pan, "https://cdn.example.org/p.zip", &sha1, false, None),
    )
    .unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let _ = s4.verify_and_apply_resource_pack(p_pan, &arch);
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
    s5.handle_resource_pack_push(
        Phase::Play,
        &push_wire(
            p_prev5,
            "https://cdn.example.org/prev5.zip",
            &sha1,
            false,
            None,
        ),
    )
    .unwrap();
    assert!(matches!(
        s5.verify_and_apply_resource_pack(p_prev5, &arch).unwrap(),
        ResourcePackApplyOutcome::Applied { .. }
    ));
    f5.borrow_mut().panic_rp_stage = true;
    f5.borrow_mut().panic_rp_rollback = true;
    let p_pan5 = pack_uuid(12);
    s5.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p_pan5, "https://cdn.example.org/p5.zip", &sha1, false, None),
    )
    .unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| {
        let _ = s5.verify_and_apply_resource_pack(p_pan5, &arch);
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
        ResourceSemanticsEndpoint::new(),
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
    sess1
        .handle_resource_pack_push(
            Phase::Play,
            &push_wire(p1, "https://cdn.example.org/e1.zip", &sha1, false, None),
        )
        .unwrap();
    sess1
        .verify_and_apply_resource_pack(p1, &sample_archive(raw, resource_meta(vec![]), vec![]))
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
        ResourceSemanticsEndpoint::new(),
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    s2.bind_content_snapshot(snap).unwrap();
    let p_unh = pack_uuid(4);
    assert!(matches!(
        s2.handle_resource_pack_push(
            Phase::Play,
            &push_wire(p_unh, "https://cdn.example.org/ok.zip", "", false, None)
        )
        .unwrap(),
        ResourcePackPushDecision::Accepted {
            expected_sha1: ResourcePackHash::None,
            ..
        }
    ));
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
        s2.verify_and_apply_resource_pack(p_unh, &unimpl_arch)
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
        ResourceSemanticsEndpoint::new(),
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
    sess.handle_resource_pack_push(
        Phase::Play,
        &push_wire(p1, "https://cdn.example.org/lt.zip", &sha1, false, None),
    )
    .unwrap();
    assert!(matches!(
        sess.verify_and_apply_resource_pack(
            p1,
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
        ResourceSemanticsEndpoint::new(),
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
        ResourceSemanticsEndpoint::new(),
    )
    .unwrap();
    s2.bind_content_snapshot(snap.clone()).unwrap();
    let p_big = pack_uuid(1);
    s2.handle_resource_pack_push(
        Phase::Configuration,
        &push_wire(p_big, "https://cdn.example.org/big.zip", &sha1, false, None),
    )
    .unwrap();
    let big_arch = sample_archive(b"0123456789abcdefX", resource_meta(vec![]), vec![]);
    assert!(matches!(
        s2.verify_and_apply_resource_pack(p_big, &big_arch).unwrap(),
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
        ResourceSemanticsEndpoint::new(),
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
        ResourceSemanticsEndpoint::new(),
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
