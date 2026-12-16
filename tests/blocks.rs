use horizon_neoforge_compat::{
    blocks::{
        BiomeTranslation, BlockCatalog, BlockDefinition, BlockEntityDataPacket, BlockEventPacket,
        BlockFace, BlockPathConsumer, BlockPos, BlockProperty, BlockStateTable, BlockUpdatePacket,
        ChunkBlockEntity, ChunkSectionColumn, Hand, LevelChunkSection, PaletteMode,
        PalettedContainer, PalettedContainerKind, PlayerActionStatus, PlayerBlockActionPacket,
        SectionBlockUpdate, SectionBlocksUpdatePacket, SectionPos, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer, UseItemOnPacket, BIOME_VOLUME,
        BLOCK_DIRECT_MAX_BITS, BLOCK_POS_XZ_MAX, BLOCK_POS_XZ_MIN, BLOCK_POS_Y_MAX,
        BLOCK_POS_Y_MIN, MAX_SECTION_BLOCK_UPDATES, SECTION_POS_XZ_MAX, SECTION_POS_XZ_MIN,
        SECTION_POS_Y_MAX, SECTION_POS_Y_MIN, SECTION_VOLUME,
    },
    codec::Id,
    content_transaction::{
        AliasPolicy, ContentDomain, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, SupportedContentInventory, SupportedRegistrySpec,
    },
    registry::Snapshot,
    registry_sync::{
        FrozenRegistrySyncCompletedPayload, FrozenRegistrySyncStartPayload, RegistrySync,
        SyncLimits, SyncState,
    },
    Error,
};
use std::collections::BTreeMap;

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid identifier")
}

fn path(domain: ContentDomain, direction: PacketDirection, path_id: &str) -> PacketPath {
    PacketPath::new(domain, direction, path_id).expect("valid packet path")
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

/// Build a small host block catalog with air, stone, stateful stairs, and a modded stateful block.
fn sample_catalog() -> BlockCatalog {
    let air = BlockDefinition::simple("minecraft:air", 10, 100, true).unwrap();
    let stone = BlockDefinition::simple("minecraft:stone", 20, 200, false).unwrap();
    let stairs = BlockDefinition::new(
        "minecraft:oak_stairs",
        30,
        300,
        vec![
            BlockProperty::new("facing", ["north", "south", "east", "west"]).unwrap(),
            BlockProperty::new("half", ["top", "bottom"]).unwrap(),
            BlockProperty::new("waterlogged", ["false", "true"]).unwrap(),
        ],
        false,
        None,
    )
    .unwrap();
    let valve = BlockDefinition::new(
        "modid:brass_valve",
        40,
        400,
        vec![
            BlockProperty::new("facing", ["north", "south", "east", "west"]).unwrap(),
            BlockProperty::new("open", ["false", "true"]).unwrap(),
        ],
        false,
        Some("modid:brass_valve_be"),
    )
    .unwrap();
    BlockCatalog::new(vec![air, stone, stairs, valve]).unwrap()
}

/// Publish a `minecraft:block` (and optional biome / block_entity_type) snapshot via Step 19.
struct PublishedFixture {
    lifetime: ContentLifetime,
    sync: RegistrySync<ContentTransactionHost>,
    inbound: SharedBlockPathConsumer,
    outbound: SharedBlockPathConsumer,
}

fn publish_sample_blocks(
    server_entries: &[(i32, &str)],
    server_layout: ServerStateLayout,
) -> PublishedFixture {
    let lifetime = ContentLifetime::baseline(1, "step21-blocks-test").unwrap();
    let catalog = sample_catalog();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );

    let entries: Vec<ContentEntrySpec> = catalog
        .blocks()
        .iter()
        .map(|d| d.to_content_entry_spec("step21-audit").unwrap())
        .collect();

    let block_spec = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        [in_path.clone(), out_path.clone()],
        entries,
        AliasPolicy::RejectAll,
    )
    .unwrap();

    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![block_spec],
    )
    .unwrap();

    let inbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(in_path, catalog.clone(), server_layout.clone()).unwrap(),
    );
    let outbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(out_path, catalog, server_layout).unwrap(),
    );

    let host = ContentTransactionHost::new(
        inventory,
        vec![Box::new(inbound.clone()), Box::new(outbound.clone())],
    )
    .unwrap();

    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync.snapshot(&snapshot_bytes("minecraft:block", server_entries, &[]))
        .unwrap();
    let ack = sync.complete(&completed_bytes()).unwrap();
    assert_eq!(ack.epoch(), 1);
    assert_eq!(sync.state(), SyncState::Committed);
    assert_eq!(sync.host().state(), ContentTransactionState::Published);

    PublishedFixture {
        lifetime,
        sync,
        inbound,
        outbound,
    }
}

#[test]
fn block_property_and_definition_validation_and_cartesian_round_trip() {
    // Reject invalid property names/values and duplicates.
    assert!(matches!(
        BlockProperty::new("", ["a"]),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        BlockProperty::new("BadCase", ["a"]),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        BlockProperty::new("facing", Vec::<&str>::new()),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        BlockProperty::new("facing", ["north", "north"]),
        Err(Error::Duplicate(_))
    ));

    let def = BlockDefinition::new(
        "modid:conduit",
        7,
        50,
        vec![
            BlockProperty::new("axis", ["x", "y", "z"]).unwrap(),
            BlockProperty::new("powered", ["false", "true"]).unwrap(),
        ],
        false,
        None,
    )
    .unwrap();
    assert_eq!(def.state_count(), 6);
    assert_eq!(def.local_state_range(), (50, 56));
    assert_ne!(def.semantic_fingerprint(), 0);

    // Every offset round-trips through decode -> encode.
    for offset in 0..def.state_count() {
        let pairs = def.decode_state_offset(offset).unwrap();
        let re_encoded = def.encode_state_offset(&pairs).unwrap();
        assert_eq!(re_encoded, offset);
    }
    // Order of provided pairs does not matter for encode_state_offset.
    let swapped = def
        .encode_state_offset(&[("powered", "true"), ("axis", "z")])
        .unwrap();
    assert_eq!(swapped, 5);

    // Out-of-range offset and invalid/missing property pairs fail closed.
    assert!(matches!(def.decode_state_offset(6), Err(Error::Invalid(_))));
    assert!(matches!(
        def.encode_state_offset(&[("axis", "x")]),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        def.encode_state_offset(&[("axis", "w"), ("powered", "false")]),
        Err(Error::Invalid(_))
    ));

    // Semantic fingerprint changes when any semantic field changes.
    let def_air = BlockDefinition::new(
        "modid:conduit",
        7,
        50,
        vec![
            BlockProperty::new("axis", ["x", "y", "z"]).unwrap(),
            BlockProperty::new("powered", ["false", "true"]).unwrap(),
        ],
        true,
        None,
    )
    .unwrap();
    assert_ne!(def.semantic_fingerprint(), def_air.semantic_fingerprint());
}

#[test]
fn block_catalog_rejects_empty_duplicates_and_overlapping_state_ranges() {
    assert!(matches!(BlockCatalog::new(vec![]), Err(Error::Invalid(_))));

    let a = BlockDefinition::new(
        "minecraft:a",
        1,
        10,
        vec![BlockProperty::new("p", ["0", "1", "2"]).unwrap()],
        false,
        None,
    )
    .unwrap();
    // Range [10, 13) overlaps [12, 13).
    let b_overlap = BlockDefinition::simple("minecraft:b", 2, 12, false).unwrap();
    assert!(matches!(
        BlockCatalog::new(vec![a.clone(), b_overlap]),
        Err(Error::Invalid(_))
    ));

    // Duplicate local_block_id rejected.
    let b_dup_id = BlockDefinition::simple("minecraft:b", 1, 20, false).unwrap();
    assert!(matches!(
        BlockCatalog::new(vec![a.clone(), b_dup_id]),
        Err(Error::Duplicate(_))
    ));

    // Adjacent non-overlapping [10, 13) and [13, 14) accepted.
    let b_ok = BlockDefinition::simple("minecraft:b", 2, 13, false).unwrap();
    let cat = BlockCatalog::new(vec![a, b_ok]).unwrap();
    assert_eq!(cat.total_states(), 4);
    assert_eq!(cat.lookup_local_state(12).unwrap().1, 2);
    assert_eq!(
        cat.lookup_local_state(13).unwrap().0.id().as_str(),
        "minecraft:b"
    );
    assert!(cat.lookup_local_state(14).is_none());
}

#[test]
fn block_pos_and_section_pos_packed_round_trips_and_bounds() {
    // Exact MC 1.21.1 coordinates including negative Y (-60 from EMPTY_WORLD.md).
    let cases = [
        (0, 0, 0),
        (3, -60, 3),
        (-1, -64, -1),
        (123_456, 319, -987_654),
        (BLOCK_POS_XZ_MIN, BLOCK_POS_Y_MIN, BLOCK_POS_XZ_MAX),
        (BLOCK_POS_XZ_MAX, BLOCK_POS_Y_MAX, BLOCK_POS_XZ_MIN),
    ];
    for (x, y, z) in cases {
        let pos = BlockPos::new(x, y, z).unwrap();
        let packed = pos.encode_packed().unwrap();
        assert_eq!(BlockPos::decode_packed(packed), pos);
    }
    // Out-of-bounds rejected.
    assert!(matches!(
        BlockPos::new(BLOCK_POS_XZ_MAX + 1, 0, 0),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        BlockPos::new(0, BLOCK_POS_Y_MIN - 1, 0),
        Err(Error::Limit(_))
    ));

    let sec_cases = [
        (0, 0, 0),
        (-1, -4, 7),
        (SECTION_POS_XZ_MIN, SECTION_POS_Y_MIN, SECTION_POS_XZ_MAX),
        (SECTION_POS_XZ_MAX, SECTION_POS_Y_MAX, SECTION_POS_XZ_MIN),
    ];
    for (x, y, z) in sec_cases {
        let sp = SectionPos::new(x, y, z).unwrap();
        let packed = sp.encode_packed().unwrap();
        assert_eq!(SectionPos::decode_packed(packed), sp);
    }
    assert!(matches!(
        SectionPos::new(SECTION_POS_XZ_MIN - 1, 0, 0),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        SectionPos::new(0, SECTION_POS_Y_MAX + 1, 0),
        Err(Error::Limit(_))
    ));
}

#[test]
fn contiguous_state_translation_handles_modded_id_shift_both_ways() {
    // Server inserts modid:brass_valve at server block ID 1, shifting stone and oak_stairs!
    // Server order by block ID:
    //   0: minecraft:air (1 state -> server state 0; local 100)
    //   1: modid:brass_valve (8 states -> server states 1..9; local 400..408)
    //   2: minecraft:stone (1 state -> server state 9; local 200)
    //   3: minecraft:oak_stairs (16 states -> server states 10..26; local 300..316)
    let f = publish_sample_blocks(
        &[
            (0, "minecraft:air"),
            (1, "modid:brass_valve"),
            (2, "minecraft:stone"),
            (3, "minecraft:oak_stairs"),
        ],
        ServerStateLayout::ContiguousByServerBlockId,
    );

    let epoch = f.sync.epoch();
    // Verify every single server state 0..26 round-trips cleanly both ways.
    for server_state in 0..26 {
        let in_tr = f
            .inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, server_state))
            .unwrap();
        let out_tr = f
            .outbound
            .with_consumer(|c| c.translate_state_outbound(epoch, &f.lifetime, in_tr.local_state_id))
            .unwrap();
        assert_eq!(out_tr.server_state_id, server_state);
        assert_eq!(out_tr.local_state_id, in_tr.local_state_id);
        assert_eq!(out_tr.block_id, in_tr.block_id);
    }

    // Spot check shifted stone (server 9 <-> local 200) and valve (server 5 <-> local 404).
    let stone = f
        .inbound
        .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 9))
        .unwrap();
    assert_eq!(stone.block_id.as_str(), "minecraft:stone");
    assert_eq!(stone.local_state_id, 200);
    assert!(!stone.is_air);

    // Unknown server state 26, negative server state -1, and unknown local state 999 fail closed.
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 26)),
        Err(Error::Missing(_))
    ));
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, -1)),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        f.outbound
            .with_consumer(|c| c.translate_state_outbound(epoch, &f.lifetime, 999)),
        Err(Error::Missing(_))
    ));

    // Direction enforcement: inbound consumer refuses outbound calls and vice versa.
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_state_outbound(epoch, &f.lifetime, 100)),
        Err(Error::State(_))
    ));
    assert!(matches!(
        f.outbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 0)),
        Err(Error::State(_))
    ));
}

#[test]
fn explicit_server_layout_translates_permuted_properties_and_values_semantically() {
    // Local modid:brass_valve has [facing=(north,south,east,west), open=(false,true)] at local 400..408.
    // Server has REVERSED property order AND reversed value orders at server base 1000..1008:
    //   [open=(true,false), facing=(west,east,south,north)]
    let mut explicit = BTreeMap::new();
    explicit.insert(
        id("minecraft:air"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    );
    explicit.insert(
        id("modid:brass_valve"),
        ServerBlockStateLayout::with_server_properties(
            1000,
            vec![
                BlockProperty::new("open", ["true", "false"]).unwrap(),
                BlockProperty::new("facing", ["west", "east", "south", "north"]).unwrap(),
            ],
        )
        .unwrap(),
    );

    let f = publish_sample_blocks(
        &[(0, "minecraft:air"), (5, "modid:brass_valve")],
        ServerStateLayout::Explicit(explicit),
    );
    let epoch = f.sync.epoch();

    // On server: offset 0 is (open=true, facing=west).
    // On local: facing=west (idx 3), open=true (idx 1) => local offset = 3*2 + 1 = 7 => local state 407!
    let tr = f
        .inbound
        .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 1000))
        .unwrap();
    assert_eq!(tr.local_state_id, 407);

    // Check semantic description matches (facing=west, open=true).
    let (blk, props) = f
        .inbound
        .with_consumer(|c| c.active_table().unwrap().describe_server_state(1000))
        .unwrap();
    assert_eq!(blk.as_str(), "modid:brass_valve");
    assert_eq!(
        props,
        vec![
            ("facing".to_owned(), "west".to_owned()),
            ("open".to_owned(), "true".to_owned()),
        ]
    );

    // Round-trip all 8 states of brass_valve both ways.
    for server_state in 1000..1008 {
        let in_tr = f
            .inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, server_state))
            .unwrap();
        let out_tr = f
            .outbound
            .with_consumer(|c| c.translate_state_outbound(epoch, &f.lifetime, in_tr.local_state_id))
            .unwrap();
        assert_eq!(out_tr.server_state_id, server_state);
    }

    // Gap between air (0) and brass_valve (1000) fails closed.
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 500)),
        Err(Error::Missing(_))
    ));
}

#[test]
fn paletted_container_single_indirect_and_direct_round_trip_and_reject_malformed() {
    // 1) SingleValued
    let single = PalettedContainer::single(PalettedContainerKind::BlockStates, 9).unwrap();
    let wire = single.encode().unwrap();
    assert_eq!(wire, vec![0, 9, 0]); // bpe=0, value=9, data_len=0
    let decoded = PalettedContainer::decode(&wire, PalettedContainerKind::BlockStates).unwrap();
    assert_eq!(decoded, single);
    assert_eq!(decoded.get(0).unwrap(), 9);
    assert_eq!(decoded.get(4095).unwrap(), 9);

    // Reject SingleValued with non-zero data length.
    let bad_single = vec![0, 9, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(matches!(
        PalettedContainer::decode(&bad_single, PalettedContainerKind::BlockStates),
        Err(Error::Limit(_))
    ));

    // 2) Indirect (5-bit non-spanning packing: 20 distinct values -> 5 bits -> 12 values/long -> 342 longs)
    let mut entries = vec![0i32; SECTION_VOLUME];
    for (i, slot) in entries.iter_mut().enumerate() {
        *slot = (i % 20) as i32;
    }
    let indirect =
        PalettedContainer::from_entries(PalettedContainerKind::BlockStates, &entries, 15).unwrap();
    match indirect.mode() {
        PaletteMode::Indirect {
            bits_per_entry,
            palette,
            data,
        } => {
            assert_eq!(*bits_per_entry, 5);
            assert_eq!(palette.len(), 20);
            assert_eq!(data.len(), SECTION_VOLUME.div_ceil(12));
        }
        other => panic!("expected Indirect, got {other:?}"),
    }
    let wire = indirect.encode().unwrap();
    let decoded = PalettedContainer::decode(&wire, PalettedContainerKind::BlockStates).unwrap();
    assert_eq!(decoded.unpack_all().unwrap(), entries);

    // Reject Indirect with out-of-bounds palette index.
    let mut bad_indirect = wire.clone();
    // Flip high bits of the last data long so an unpacked index exceeds palette len (20).
    let len = bad_indirect.len();
    bad_indirect[len - 1] = 0xff;
    assert!(matches!(
        PalettedContainer::decode(&bad_indirect, PalettedContainerKind::BlockStates),
        Err(Error::Invalid(_))
    ));

    // 3) Direct (>256 distinct values forces GlobalPalette)
    let mut direct_entries = vec![0i32; SECTION_VOLUME];
    for (i, slot) in direct_entries.iter_mut().enumerate() {
        *slot = (i % 300) as i32;
    }
    let direct =
        PalettedContainer::from_entries(PalettedContainerKind::BlockStates, &direct_entries, 9)
            .unwrap();
    match direct.mode() {
        PaletteMode::Direct {
            bits_per_entry,
            data,
        } => {
            assert_eq!(*bits_per_entry, 9);
            assert_eq!(data.len(), SECTION_VOLUME.div_ceil(7));
        }
        other => panic!("expected Direct, got {other:?}"),
    }
    let wire = direct.encode().unwrap();
    let decoded = PalettedContainer::decode(&wire, PalettedContainerKind::BlockStates).unwrap();
    assert_eq!(decoded.unpack_all().unwrap(), direct_entries);

    // Reject trailing bytes.
    let mut with_trailing = wire;
    with_trailing.push(0x00);
    assert!(matches!(
        PalettedContainer::decode(&with_trailing, PalettedContainerKind::BlockStates),
        Err(Error::Trailing)
    ));
}

#[test]
fn direct_palette_retargets_bit_width_between_server_and_local_state_ranges() {
    // Build a catalog with 300 simple blocks whose server states are 0..300 (fits in 9 bits)
    // and whose local states are 4000..4300 (requires 13 bits!).
    let mut defs = Vec::new();
    let mut server_entries = Vec::new();
    let mut names = Vec::new();
    for i in 0..300u32 {
        names.push(format!("modid:blk_{i}"));
    }
    for (i, name) in names.iter().enumerate() {
        defs.push(BlockDefinition::simple(name, 1000 + i as u32, 4000 + i as u32, i == 0).unwrap());
        server_entries.push((i as i32, name.as_str()));
    }
    let catalog = BlockCatalog::new(defs).unwrap();
    let lifetime = ContentLifetime::baseline(1, "direct-retarget").unwrap();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let specs: Vec<ContentEntrySpec> = catalog
        .blocks()
        .iter()
        .map(|d| d.to_content_entry_spec("direct-audit").unwrap())
        .collect();
    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [in_path.clone(), out_path.clone()],
            specs,
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let inbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            in_path,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let outbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            out_path,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host = ContentTransactionHost::new(
        inventory,
        vec![Box::new(inbound.clone()), Box::new(outbound.clone())],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync.snapshot(&snapshot_bytes("minecraft:block", &server_entries, &[]))
        .unwrap();
    let ack = sync.complete(&completed_bytes()).unwrap();
    assert_eq!(ack.epoch(), 1);
    let epoch = sync.epoch();

    // Server sends a 9-bit Direct section with all 300 states.
    let mut server_cells = vec![0i32; SECTION_VOLUME];
    for (i, slot) in server_cells.iter_mut().enumerate() {
        *slot = (i % 300) as i32;
    }
    let server_section = LevelChunkSection {
        non_empty_block_count: 0, // intentionally wrong; inbound recomputes authoritatively
        block_states: PalettedContainer::from_entries(
            PalettedContainerKind::BlockStates,
            &server_cells,
            9,
        )
        .unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
    };
    let server_wire = server_section.encode().unwrap();

    // Inbound translates 9-bit server Direct -> 13-bit local Direct.
    let local_section = inbound
        .with_consumer(|c| {
            c.translate_chunk_section_inbound(
                epoch,
                &lifetime,
                &server_wire,
                BiomeTranslation::Passthrough,
            )
        })
        .unwrap();
    match local_section.block_states.mode() {
        PaletteMode::Direct { bits_per_entry, .. } => assert_eq!(*bits_per_entry, 13),
        other => panic!("expected Direct, got {other:?}"),
    }
    let local_cells = local_section.block_states.unpack_all().unwrap();
    for (i, &lid) in local_cells.iter().enumerate() {
        assert_eq!(lid, 4000 + (i % 300) as i32);
    }
    // Air is server state 0 (local 4000); occurs at i % 300 == 0 => 14 times in 0..4096.
    assert_eq!(local_section.non_empty_block_count, (4096 - 14) as i16);

    // Outbound translates 13-bit local Direct -> 9-bit server Direct and round-trips every cell!
    let roundtrip_wire = outbound
        .with_consumer(|c| {
            c.translate_chunk_section_outbound(
                epoch,
                &lifetime,
                &local_section,
                BiomeTranslation::Passthrough,
            )
        })
        .unwrap();
    let roundtrip_section = LevelChunkSection::decode(&roundtrip_wire).unwrap();
    match roundtrip_section.block_states.mode() {
        PaletteMode::Direct { bits_per_entry, .. } => assert_eq!(*bits_per_entry, 9),
        other => panic!("expected Direct, got {other:?}"),
    }
    assert_eq!(
        roundtrip_section.block_states.unpack_all().unwrap(),
        server_cells
    );
    assert_eq!(roundtrip_section.non_empty_block_count, (4096 - 14) as i16);

    // Inject ONE unsupported server state (300) at cell 4095 -> must fail closed!
    let mut bad_cells = server_cells;
    bad_cells[4095] = 300;
    let bad_section = LevelChunkSection {
        non_empty_block_count: 4000,
        block_states: PalettedContainer::from_entries(
            PalettedContainerKind::BlockStates,
            &bad_cells,
            9,
        )
        .unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
    };
    let bad_wire = bad_section.encode().unwrap();
    assert!(matches!(
        inbound.with_consumer(|c| c.translate_chunk_section_inbound(
            epoch,
            &lifetime,
            &bad_wire,
            BiomeTranslation::Passthrough,
        )),
        Err(Error::Missing(_))
    ));
}

#[test]
fn chunk_column_biomes_and_block_entities_translate_both_ways_and_fail_closed() {
    let lifetime = ContentLifetime::baseline(1, "chunk-column-full").unwrap();
    let catalog = sample_catalog();

    let blk_in = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let blk_out = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let be_domain = ContentDomain::Custom(id("minecraft:block_entity_type"));
    let be_in = path(be_domain.clone(), PacketDirection::Inbound, "be:in");
    let be_out = path(be_domain.clone(), PacketDirection::Outbound, "be:out");
    let biome_domain = ContentDomain::Custom(id("minecraft:worldgen/biome"));
    let biome_in = path(biome_domain.clone(), PacketDirection::Inbound, "biome:in");
    let biome_out = path(biome_domain.clone(), PacketDirection::Outbound, "biome:out");

    let block_spec = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        [blk_in.clone(), blk_out.clone()],
        catalog
            .blocks()
            .iter()
            .map(|d| d.to_content_entry_spec("blk-audit").unwrap()),
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let be_spec = SupportedRegistrySpec::new(
        be_domain,
        true,
        [be_in.clone(), be_out.clone()],
        [ContentEntrySpec::both_ways("modid:brass_valve_be", 77, 0xbeef, "be-audit").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let biome_spec = SupportedRegistrySpec::new(
        biome_domain,
        true,
        [biome_in.clone(), biome_out.clone()],
        [
            ContentEntrySpec::both_ways("minecraft:plains", 11, 0x1111, "biome-audit").unwrap(),
            ContentEntrySpec::both_ways("modid:brass_valley", 22, 0x2222, "biome-audit").unwrap(),
        ],
        AliasPolicy::RejectAll,
    )
    .unwrap();

    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![block_spec, be_spec, biome_spec],
    )
    .unwrap();

    let inbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let outbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host = ContentTransactionHost::new(
        inventory,
        vec![
            Box::new(inbound.clone()),
            Box::new(outbound.clone()),
            Box::new(PacketPathEndpoint::new(be_in)),
            Box::new(PacketPathEndpoint::new(be_out)),
            Box::new(PacketPathEndpoint::new(biome_in)),
            Box::new(PacketPathEndpoint::new(biome_out)),
        ],
    )
    .unwrap();

    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&[
        "minecraft:block",
        "minecraft:block_entity_type",
        "minecraft:worldgen/biome",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[
            (0, "minecraft:air"),
            (1, "minecraft:stone"),
            (2, "modid:brass_valve"),
        ],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block_entity_type",
        &[(5, "modid:brass_valve_be")],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:worldgen/biome",
        &[(0, "minecraft:plains"), (3, "modid:brass_valley")],
        &[],
    ))
    .unwrap();
    let ack = sync.complete(&completed_bytes()).unwrap();
    assert_eq!(ack.epoch(), 1);
    let epoch = sync.epoch();
    let snap = sync.host().active_snapshot().unwrap();
    let biome_table = snap.table(&id("minecraft:worldgen/biome")).unwrap();
    let be_table = snap.table(&id("minecraft:block_entity_type")).unwrap();

    // Section 0: all air (SingleValued) + mixed biomes (Indirect)
    let mut biome_cells = vec![0i32; BIOME_VOLUME];
    biome_cells[63] = 3;
    let sec0 = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 0).unwrap(),
        biomes: PalettedContainer::from_entries(PalettedContainerKind::Biomes, &biome_cells, 6)
            .unwrap(),
    };
    // Section 1: stone (server 1) + brass_valve offset 3 (server 5) + air (server 0)
    let mut sec1_cells = vec![0i32; SECTION_VOLUME];
    sec1_cells[0] = 1; // stone
    sec1_cells[10] = 5; // brass_valve offset 3 -> local 403
    let sec1 = LevelChunkSection {
        non_empty_block_count: 2,
        block_states: PalettedContainer::from_entries(
            PalettedContainerKind::BlockStates,
            &sec1_cells,
            15,
        )
        .unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 3).unwrap(),
    };
    let be = ChunkBlockEntity::new(10, 16, 0, 5, vec![0x0a, 0x00]).unwrap();
    let server_col = ChunkSectionColumn {
        chunk_x: -3,
        chunk_z: 7,
        sections: vec![sec0, sec1],
        block_entities: vec![be],
    };

    // Wire encode -> decode sections bytes
    let raw_sections = server_col.encode_sections_bytes().unwrap();
    let decoded_col = ChunkSectionColumn::decode_sections_bytes(
        -3,
        7,
        &raw_sections,
        2,
        server_col.block_entities.clone(),
    )
    .unwrap();
    assert_eq!(decoded_col, server_col);

    // Inbound translation
    let local_col = inbound
        .with_consumer(|c| {
            c.translate_chunk_column_inbound(
                epoch,
                &lifetime,
                &decoded_col,
                BiomeTranslation::Table(biome_table),
                Some(be_table),
            )
        })
        .unwrap();
    assert_eq!(local_col.sections[0].non_empty_block_count, 0);
    assert_eq!(local_col.sections[0].block_states.get(0).unwrap(), 100);
    assert_eq!(local_col.sections[0].biomes.get(0).unwrap(), 11);
    assert_eq!(local_col.sections[0].biomes.get(63).unwrap(), 22);
    assert_eq!(local_col.sections[1].non_empty_block_count, 2);
    assert_eq!(local_col.sections[1].block_states.get(0).unwrap(), 200);
    assert_eq!(local_col.sections[1].block_states.get(10).unwrap(), 403);
    assert_eq!(local_col.sections[1].biomes.get(0).unwrap(), 22);
    assert_eq!(local_col.block_entities[0].block_entity_type, 77);

    // Outbound translation round-trips back to exact server column!
    let roundtrip_col = outbound
        .with_consumer(|c| {
            c.translate_chunk_column_outbound(
                epoch,
                &lifetime,
                &local_col,
                BiomeTranslation::Table(biome_table),
                Some(be_table),
            )
        })
        .unwrap();
    assert_eq!(roundtrip_col, server_col);

    // Missing block_entity_type table when chunk contains block entities fails closed!
    assert!(matches!(
        inbound.with_consumer(|c| {
            c.translate_chunk_column_inbound(
                epoch,
                &lifetime,
                &decoded_col,
                BiomeTranslation::Table(biome_table),
                None,
            )
        }),
        Err(Error::Missing(_))
    ));
}

#[test]
fn block_update_section_update_block_event_and_block_entity_packets_round_trip() {
    let f = publish_sample_blocks(
        &[
            (0, "minecraft:air"),
            (1, "modid:brass_valve"),
            (2, "minecraft:stone"),
            (3, "minecraft:oak_stairs"),
        ],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let epoch = f.sync.epoch();

    // 1) BlockUpdatePacket: oak_stairs offset 5 = server 15 <-> local 305.
    let server_bu = BlockUpdatePacket {
        pos: BlockPos::new(3, -60, 3).unwrap(),
        state_id: 15,
    };
    let wire = server_bu.encode().unwrap();
    let local_bu = f
        .inbound
        .with_consumer(|c| c.translate_block_update_inbound(epoch, &f.lifetime, &wire))
        .unwrap();
    assert_eq!(local_bu.pos, server_bu.pos);
    assert_eq!(local_bu.state_id, 305);
    let out_wire = f
        .outbound
        .with_consumer(|c| c.translate_block_update_outbound(epoch, &f.lifetime, &local_bu))
        .unwrap();
    assert_eq!(out_wire, wire);

    // Unsupported state ID fails closed.
    let bad_bu = BlockUpdatePacket {
        pos: server_bu.pos,
        state_id: 99,
    }
    .encode()
    .unwrap();
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_block_update_inbound(epoch, &f.lifetime, &bad_bu)),
        Err(Error::Missing(_))
    ));

    // 2) SectionBlocksUpdatePacket
    let server_sbu = SectionBlocksUpdatePacket {
        section_pos: SectionPos::new(-2, -4, 5).unwrap(),
        updates: vec![
            SectionBlockUpdate::new(0, 0, 0, 0).unwrap(), // air -> 100
            SectionBlockUpdate::new(15, 12, 7, 9).unwrap(), // stone -> 200
            SectionBlockUpdate::new(3, 15, 14, 4).unwrap(), // brass_valve[3] -> 403
        ],
    };
    let wire = server_sbu.encode().unwrap();
    let local_sbu = f
        .inbound
        .with_consumer(|c| c.translate_section_blocks_update_inbound(epoch, &f.lifetime, &wire))
        .unwrap();
    assert_eq!(local_sbu.section_pos, server_sbu.section_pos);
    assert_eq!(local_sbu.updates[0].state_id, 100);
    assert_eq!(local_sbu.updates[1].state_id, 200);
    assert_eq!(local_sbu.updates[2].state_id, 403);
    let out_wire = f
        .outbound
        .with_consumer(|c| {
            c.translate_section_blocks_update_outbound(epoch, &f.lifetime, &local_sbu)
        })
        .unwrap();
    assert_eq!(out_wire, wire);

    // 3) BlockEventPacket (translates block IDs, NOT state IDs!)
    // server block ID 1 = modid:brass_valve <-> local block ID 40.
    let server_ev = BlockEventPacket {
        pos: BlockPos::new(10, 64, -10).unwrap(),
        action_id: 1,
        action_param: 2,
        block_id: 1,
    };
    let wire = server_ev.encode().unwrap();
    let local_ev = f
        .inbound
        .with_consumer(|c| c.translate_block_event_inbound(epoch, &f.lifetime, &wire))
        .unwrap();
    assert_eq!(local_ev.block_id, 40);
    let out_wire = f
        .outbound
        .with_consumer(|c| c.translate_block_event_outbound(epoch, &f.lifetime, &local_ev))
        .unwrap();
    assert_eq!(out_wire, wire);

    // 4) BlockEntityDataPacket NBT validation (TAG_End 0x00 and TAG_Compound 0x0A accepted; others rejected).
    let be_pkt = BlockEntityDataPacket {
        pos: BlockPos::new(1, 2, 3).unwrap(),
        block_entity_type: 5,
        nbt: vec![0x00],
    };
    let be_wire = be_pkt.encode().unwrap();
    assert_eq!(BlockEntityDataPacket::decode(&be_wire).unwrap(), be_pkt);
    let bad_nbt = BlockEntityDataPacket {
        pos: BlockPos::new(1, 2, 3).unwrap(),
        block_entity_type: 5,
        nbt: vec![0x08, 0x00], // TAG_String root invalid for network NBT
    };
    assert!(matches!(bad_nbt.encode(), Err(Error::Invalid(_))));
}

#[test]
fn outbound_use_item_on_and_player_action_verify_block_semantics() {
    let f = publish_sample_blocks(
        &[
            (0, "minecraft:air"),
            (1, "modid:brass_valve"),
            (2, "minecraft:stone"),
        ],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let epoch = f.sync.epoch();

    let use_pkt = UseItemOnPacket {
        hand: Hand::MainHand,
        pos: BlockPos::new(12, 70, -4).unwrap(),
        face: BlockFace::North,
        cursor_x: 0.5,
        cursor_y: 0.25,
        cursor_z: 0.0,
        inside: false,
        sequence: 42,
    };
    let verified = f
        .outbound
        .with_consumer(|c| {
            c.verify_outbound_use_item_on(epoch, &f.lifetime, &use_pkt, 200, Some(403))
        })
        .unwrap();
    assert_eq!(verified.target_state.server_state_id, 9); // stone
    assert_eq!(verified.placed_state.unwrap().server_state_id, 4); // brass_valve[3]
    assert_eq!(
        UseItemOnPacket::decode(&verified.wire_bytes).unwrap(),
        use_pkt
    );

    // Refuses placing an unsupported local block state (e.g. oak_stairs 300 was not synced by server!).
    assert!(matches!(
        f.outbound.with_consumer(|c| {
            c.verify_outbound_use_item_on(epoch, &f.lifetime, &use_pkt, 200, Some(300))
        }),
        Err(Error::Missing(_))
    ));

    // Refuses out-of-range or NaN cursor coordinates.
    let bad_cursor = UseItemOnPacket {
        cursor_x: f32::NAN,
        ..use_pkt
    };
    assert!(matches!(
        f.outbound.with_consumer(|c| {
            c.verify_outbound_use_item_on(epoch, &f.lifetime, &bad_cursor, 200, None)
        }),
        Err(Error::Invalid(_))
    ));

    // PlayerBlockActionPacket verification.
    let action_pkt = PlayerBlockActionPacket {
        status: PlayerActionStatus::StartDestroyBlock,
        pos: BlockPos::new(12, 70, -4).unwrap(),
        face: BlockFace::Up,
        sequence: 43,
    };
    let verified_action = f
        .outbound
        .with_consumer(|c| c.verify_outbound_player_action(epoch, &f.lifetime, &action_pkt, 405))
        .unwrap();
    assert_eq!(verified_action.target_state.server_state_id, 6);
    assert_eq!(
        PlayerBlockActionPacket::decode(&verified_action.wire_bytes).unwrap(),
        action_pkt
    );

    // Refuses breaking an unmapped local state.
    assert!(matches!(
        f.outbound.with_consumer(|c| {
            c.verify_outbound_player_action(epoch, &f.lifetime, &action_pkt, 9999)
        }),
        Err(Error::Missing(_))
    ));
}

#[test]
fn step19_stage_failure_rolls_back_and_lifetime_rotation_revokes_live_block_paths() {
    // 1) Fingerprint mismatch between Step 19 inventory and BlockCatalog aborts stage + prevents ack!
    let lifetime = ContentLifetime::baseline(1, "stage-abort-test").unwrap();
    let catalog = sample_catalog();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    // Deliberately supply a forged fingerprint (0xdead_beef) that disagrees with BlockCatalog.
    let bad_spec = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        [in_path.clone(), out_path.clone()],
        [ContentEntrySpec::both_ways("minecraft:air", 10, 0xdead_beef, "forged").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![bad_spec],
    )
    .unwrap();
    let inbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            in_path,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let outbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            out_path,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host = ContentTransactionHost::new(
        inventory,
        vec![Box::new(inbound.clone()), Box::new(outbound.clone())],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(0, "minecraft:air")],
        &[],
    ))
    .unwrap();
    assert!(matches!(
        sync.complete(&completed_bytes()),
        Err(Error::Invalid(_))
    ));
    assert_eq!(sync.state(), SyncState::Poisoned);
    assert_eq!(inbound.active_epoch(), None);
    assert_eq!(outbound.active_epoch(), None);
    assert!(!inbound.has_staged());
    assert!(!outbound.has_staged());

    // 2) Live published block paths revoke immediately when lifetime rotates.
    let f = publish_sample_blocks(
        &[(0, "minecraft:air"), (1, "minecraft:stone")],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let epoch = f.sync.epoch();
    assert!(f
        .inbound
        .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 1))
        .is_ok());

    let rotated = ContentLifetime::baseline(2, "step21-blocks-test").unwrap();
    let mut host = f.sync.into_host();
    host.rotate_lifetime(rotated);
    assert_eq!(f.inbound.active_epoch(), None);
    assert_eq!(f.outbound.active_epoch(), None);
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_state_inbound(epoch, &f.lifetime, 1)),
        Err(Error::State(_))
    ));
    assert!(matches!(
        f.outbound
            .with_consumer(|c| c.translate_state_outbound(epoch, &f.lifetime, 200)),
        Err(Error::State(_))
    ));
}

#[test]
fn pre_commit_stale_epoch_mismatched_lifetime_and_sync_close_fail_closed() {
    let lifetime = ContentLifetime::baseline(1, "lifecycle-blocks").unwrap();
    let catalog = sample_catalog();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let specs: Vec<ContentEntrySpec> = catalog
        .blocks()
        .iter()
        .map(|d| d.to_content_entry_spec("lifecycle-audit").unwrap())
        .collect();
    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [in_path.clone(), out_path.clone()],
            specs,
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let inbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            in_path,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let outbound = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            out_path,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );

    // Pre-commit: both consumers fail closed.
    assert!(matches!(
        inbound.with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0)),
        Err(Error::State(_))
    ));
    assert!(matches!(
        outbound.with_consumer(|c| c.translate_state_outbound(1, &lifetime, 100)),
        Err(Error::State(_))
    ));

    let host = ContentTransactionHost::new(
        inventory,
        vec![Box::new(inbound.clone()), Box::new(outbound.clone())],
    )
    .unwrap();
    let mut sync = RegistrySync::new(7, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(0, "minecraft:air"), (1, "minecraft:stone")],
        &[],
    ))
    .unwrap();
    let ack = sync.complete(&completed_bytes()).unwrap();
    assert_eq!(ack.epoch(), 7);

    // Wrong epoch or wrong lifetime fails closed.
    assert!(matches!(
        inbound.with_consumer(|c| c.translate_state_inbound(6, &lifetime, 0)),
        Err(Error::State(_))
    ));
    let other_lifetime = ContentLifetime::baseline(2, "lifecycle-blocks").unwrap();
    assert!(matches!(
        outbound.with_consumer(|c| c.translate_state_outbound(7, &other_lifetime, 100)),
        Err(Error::State(_))
    ));

    // Exact epoch + lifetime works.
    assert_eq!(
        inbound
            .with_consumer(|c| c.translate_state_inbound(7, &lifetime, 1))
            .unwrap()
            .local_state_id,
        200
    );

    // RegistrySync::close() revokes epoch 7 on both live consumers.
    sync.close();
    assert_eq!(inbound.active_epoch(), None);
    assert_eq!(outbound.active_epoch(), None);
    assert!(matches!(
        inbound.with_consumer(|c| c.translate_state_inbound(7, &lifetime, 1)),
        Err(Error::State(_))
    ));
    assert!(matches!(
        outbound.with_consumer(|c| c.translate_state_outbound(7, &lifetime, 200)),
        Err(Error::State(_))
    ));
}

#[test]
fn unreferenced_unsupported_palette_entry_and_partial_chunk_failure_fail_closed() {
    let f = publish_sample_blocks(
        &[(0, "minecraft:air"), (1, "minecraft:stone")],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let epoch = f.sync.epoch();

    // Craft an Indirect palette with 2 entries: [0 (air), 999 (unsupported)], where all 4096 cells use index 0.
    // Even though 999 is unreferenced by cells, inbound translation must fail closed!
    let mut wire = Vec::new();
    wire.extend_from_slice(&0i16.to_be_bytes()); // non_empty_block_count
    wire.push(4u8); // bpe = 4
    wire.push(2u8); // palette len = 2
    wire.push(0u8); // palette[0] = 0 (air)
                    // palette[1] = 999 as VarInt (0xe7, 0x07)
    wire.push(0xe7);
    wire.push(0x07);
    // data_longs_len = 256 as VarInt (0x80, 0x02)
    wire.push(0x80);
    wire.push(0x02);
    wire.extend(std::iter::repeat_n(0u8, 256 * 8)); // all indices = 0
                                                    // biomes: SingleValued(0)
    wire.extend_from_slice(&[0u8, 0u8, 0u8]);

    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_chunk_section_inbound(
                epoch,
                &f.lifetime,
                &wire,
                BiomeTranslation::Passthrough
            )),
        Err(Error::Missing(_))
    ));

    // Atomic chunk column: section 0 valid, section 1 contains unsupported state 42 -> entire column fails.
    let valid_sec = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 0).unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
    };
    let bad_sec = LevelChunkSection {
        non_empty_block_count: SECTION_VOLUME as i16,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 42).unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
    };
    let col = ChunkSectionColumn {
        chunk_x: 0,
        chunk_z: 0,
        sections: vec![valid_sec, bad_sec],
        block_entities: vec![],
    };
    assert!(matches!(
        f.inbound
            .with_consumer(|c| c.translate_chunk_column_inbound(
                epoch,
                &f.lifetime,
                &col,
                BiomeTranslation::Passthrough,
                None,
            )),
        Err(Error::Missing(_))
    ));
}

#[test]
fn explicit_server_layout_rejects_mismatched_properties_and_overlapping_server_ranges() {
    let lifetime = ContentLifetime::baseline(1, "bad-explicit-layout").unwrap();
    let catalog = sample_catalog();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let specs: Vec<ContentEntrySpec> = catalog
        .blocks()
        .iter()
        .map(|d| d.to_content_entry_spec("explicit-audit").unwrap())
        .collect();

    // Case A: Server declares wrong property value ("maybe" instead of "true") for brass_valve.
    let mut bad_props = BTreeMap::new();
    bad_props.insert(
        id("modid:brass_valve"),
        ServerBlockStateLayout::with_server_properties(
            0,
            vec![
                BlockProperty::new("facing", ["north", "south", "east", "west"]).unwrap(),
                BlockProperty::new("open", ["false", "maybe"]).unwrap(),
            ],
        )
        .unwrap(),
    );
    let inv_a = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [in_path.clone(), out_path.clone()],
            specs.clone(),
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let host_a = ContentTransactionHost::new(
        inv_a,
        vec![
            Box::new(
                BlockPathConsumer::new(
                    in_path.clone(),
                    catalog.clone(),
                    ServerStateLayout::Explicit(bad_props.clone()),
                )
                .unwrap(),
            ),
            Box::new(
                BlockPathConsumer::new(
                    out_path.clone(),
                    catalog.clone(),
                    ServerStateLayout::Explicit(bad_props),
                )
                .unwrap(),
            ),
        ],
    )
    .unwrap();
    let mut sync_a = RegistrySync::new(1, host_a, SyncLimits::default()).unwrap();
    sync_a.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync_a
        .snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(0, "modid:brass_valve")],
            &[],
        ))
        .unwrap();
    assert!(matches!(
        sync_a.complete(&completed_bytes()),
        Err(Error::Invalid(_))
    ));

    // Case B: Overlapping server state bases (brass_valve [0..8) overlaps stone [4..5)).
    let mut overlap = BTreeMap::new();
    overlap.insert(
        id("modid:brass_valve"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    );
    overlap.insert(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(4).unwrap(),
    );
    let inv_b = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [in_path.clone(), out_path.clone()],
            specs,
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let host_b = ContentTransactionHost::new(
        inv_b,
        vec![
            Box::new(
                BlockPathConsumer::new(
                    in_path,
                    catalog.clone(),
                    ServerStateLayout::Explicit(overlap.clone()),
                )
                .unwrap(),
            ),
            Box::new(
                BlockPathConsumer::new(out_path, catalog, ServerStateLayout::Explicit(overlap))
                    .unwrap(),
            ),
        ],
    )
    .unwrap();
    let mut sync_b = RegistrySync::new(1, host_b, SyncLimits::default()).unwrap();
    sync_b.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync_b
        .snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(0, "modid:brass_valve"), (1, "minecraft:stone")],
            &[],
        ))
        .unwrap();
    assert!(matches!(
        sync_b.complete(&completed_bytes()),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn direct_biome_palette_computes_exact_bit_width() {
    let catalog = BlockCatalog::new(vec![
        BlockDefinition::simple("minecraft:air", 0, 0, true).unwrap(),
        BlockDefinition::simple("minecraft:stone", 1, 1, false).unwrap(),
    ])
    .unwrap();

    let blk_in = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let blk_out = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let biome_domain = ContentDomain::Custom(id("minecraft:worldgen/biome"));
    let biome_in = path(biome_domain.clone(), PacketDirection::Inbound, "biome:in");
    let biome_out = path(biome_domain.clone(), PacketDirection::Outbound, "biome:out");

    // 1) Vanilla-sized 64-biome registry (dense 0..64 -> ceil_log2(64) = 6 bits / 6 longs).
    let mut biome_specs_dense = Vec::with_capacity(64);
    let mut biome_server_entries = Vec::with_capacity(64);
    for i in 0..64u32 {
        let name = format!("minecraft:biome_{i}");
        biome_specs_dense.push(
            ContentEntrySpec::both_ways(&name, 63 - i, 1000 + u64::from(i), "biome").unwrap(),
        );
        biome_server_entries.push((i as i32, name));
    }
    let biome_server_refs: Vec<(i32, &str)> = biome_server_entries
        .iter()
        .map(|(sid, s)| (*sid, s.as_str()))
        .collect();

    let lifetime = ContentLifetime::baseline(1, "server-biome-dense").unwrap();
    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                [blk_in.clone(), blk_out.clone()],
                catalog
                    .blocks()
                    .iter()
                    .map(|d| d.to_content_entry_spec("blocks").unwrap())
                    .collect::<Vec<_>>(),
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                biome_domain.clone(),
                true,
                [biome_in.clone(), biome_out.clone()],
                biome_specs_dense,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let in_c = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let out_c = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(in_c.clone()),
            Box::new(out_c.clone()),
            Box::new(PacketPathEndpoint::new(biome_in.clone())),
            Box::new(PacketPathEndpoint::new(biome_out.clone())),
        ],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&[
        "minecraft:block",
        "minecraft:worldgen/biome",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(0, "minecraft:air"), (1, "minecraft:stone")],
        &[],
    ))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:worldgen/biome",
        &biome_server_refs,
        &[],
    ))
    .unwrap();
    let _ = sync.complete(&completed_bytes()).unwrap();

    let snap = sync.host().active_snapshot().unwrap();
    let epoch = snap.epoch();
    let biome_table = snap.table(&id("minecraft:worldgen/biome")).unwrap();

    // 16 distinct biomes (>8) forces Direct biome container at 6 bits (6 longs).
    let server_biome_cells: Vec<i32> = (0..BIOME_VOLUME).map(|i| (i % 64) as i32).collect();
    let server_biomes =
        PalettedContainer::from_entries(PalettedContainerKind::Biomes, &server_biome_cells, 6)
            .unwrap();
    let server_sec = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 0).unwrap(),
        biomes: server_biomes,
    };

    let wire_in = server_sec.encode().unwrap();
    let local_sec = in_c
        .with_consumer(|c| {
            c.translate_chunk_section_inbound(
                epoch,
                &lifetime,
                &wire_in,
                BiomeTranslation::Table(biome_table),
            )
        })
        .unwrap();
    match local_sec.biomes.mode() {
        PaletteMode::Direct {
            bits_per_entry,
            data,
        } => {
            assert_eq!(
                *bits_per_entry, 6,
                "64 biomes must emit 6-bit direct palette"
            );
            assert_eq!(data.len(), 7, "64 entries at 6 bits = 10/long -> 7 longs");
        }
        other => panic!("expected Direct biome palette, got {other:?}"),
    }
    for i in 0..BIOME_VOLUME {
        assert_eq!(local_sec.biomes.get(i).unwrap(), 63 - (i as i32));
    }

    let wire_out = out_c
        .with_consumer(|c| {
            c.translate_chunk_section_outbound(
                epoch,
                &lifetime,
                &local_sec,
                BiomeTranslation::Table(biome_table),
            )
        })
        .unwrap();
    let roundtrip = LevelChunkSection::decode(&wire_out).unwrap();
    assert_eq!(roundtrip, server_sec);

    // 2) Shifted local biome IDs (100..164 -> max 163 -> ceil_log2(164) = 8 bits inbound,
    //    and 6 bits outbound back to server 0..64).
    let mut biome_specs_shifted = Vec::with_capacity(64);
    for i in 0..64u32 {
        let name = format!("minecraft:biome_{i}");
        biome_specs_shifted.push(
            ContentEntrySpec::both_ways(&name, 100 + i, 2000 + u64::from(i), "biome").unwrap(),
        );
    }
    let lifetime2 = ContentLifetime::baseline(2, "server-biome-shift").unwrap();
    let inv2 = SupportedContentInventory::new(
        lifetime2.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                [blk_in.clone(), blk_out.clone()],
                catalog
                    .blocks()
                    .iter()
                    .map(|d| d.to_content_entry_spec("blocks").unwrap())
                    .collect::<Vec<_>>(),
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                biome_domain,
                true,
                [biome_in.clone(), biome_out.clone()],
                biome_specs_shifted,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let in_c2 = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let out_c2 = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host2 = ContentTransactionHost::new(
        inv2,
        vec![
            Box::new(in_c2.clone()),
            Box::new(out_c2.clone()),
            Box::new(PacketPathEndpoint::new(biome_in)),
            Box::new(PacketPathEndpoint::new(biome_out)),
        ],
    )
    .unwrap();
    let mut sync2 = RegistrySync::new(1, host2, SyncLimits::default()).unwrap();
    sync2
        .start(&start_bytes(&[
            "minecraft:block",
            "minecraft:worldgen/biome",
        ]))
        .unwrap();
    sync2
        .snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(0, "minecraft:air"), (1, "minecraft:stone")],
            &[],
        ))
        .unwrap();
    sync2
        .snapshot(&snapshot_bytes(
            "minecraft:worldgen/biome",
            &biome_server_refs,
            &[],
        ))
        .unwrap();
    let _ = sync2.complete(&completed_bytes()).unwrap();
    let snap2 = sync2.host().active_snapshot().unwrap();
    let epoch2 = snap2.epoch();
    let biome_table2 = snap2.table(&id("minecraft:worldgen/biome")).unwrap();

    let local_sec2 = in_c2
        .with_consumer(|c| {
            c.translate_chunk_section_inbound(
                epoch2,
                &lifetime2,
                &wire_in,
                BiomeTranslation::Table(biome_table2),
            )
        })
        .unwrap();
    match local_sec2.biomes.mode() {
        PaletteMode::Direct { bits_per_entry, .. } => assert_eq!(*bits_per_entry, 8),
        other => panic!("expected Direct biome palette, got {other:?}"),
    }
    let wire_out2 = out_c2
        .with_consumer(|c| {
            c.translate_chunk_section_outbound(
                epoch2,
                &lifetime2,
                &local_sec2,
                BiomeTranslation::Table(biome_table2),
            )
        })
        .unwrap();
    let roundtrip2 = LevelChunkSection::decode(&wire_out2).unwrap();
    match roundtrip2.biomes.mode() {
        PaletteMode::Direct { bits_per_entry, .. } => assert_eq!(*bits_per_entry, 6),
        other => panic!("expected Direct biome palette, got {other:?}"),
    }
    assert_eq!(roundtrip2, server_sec);
}

#[test]
fn auxiliary_biome_and_block_entity_tables_enforce_registry_epoch_and_lifetime() {
    let catalog = BlockCatalog::new(vec![
        BlockDefinition::simple("minecraft:air", 0, 0, true).unwrap(),
        BlockDefinition::simple("minecraft:stone", 1, 1, false).unwrap(),
    ])
    .unwrap();

    let make_sync = |epoch: u64, lifetime: ContentLifetime| {
        let blk_in = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
        let blk_out = path(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "blocks:out",
        );
        let be_domain = ContentDomain::Custom(id("minecraft:block_entity_type"));
        let be_in = path(be_domain.clone(), PacketDirection::Inbound, "be:in");
        let be_out = path(be_domain.clone(), PacketDirection::Outbound, "be:out");
        let biome_domain = ContentDomain::Custom(id("minecraft:worldgen/biome"));
        let biome_in = path(biome_domain.clone(), PacketDirection::Inbound, "biome:in");
        let biome_out = path(biome_domain.clone(), PacketDirection::Outbound, "biome:out");

        let inv = SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    [blk_in.clone(), blk_out.clone()],
                    catalog
                        .blocks()
                        .iter()
                        .map(|d| d.to_content_entry_spec("blocks").unwrap())
                        .collect::<Vec<_>>(),
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    be_domain,
                    true,
                    [be_in.clone(), be_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:chest", 0, 501, "be").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    biome_domain,
                    true,
                    [biome_in.clone(), biome_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:plains", 0, 601, "biome").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap();
        let in_c = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_in,
                catalog.clone(),
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let out_c = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_out,
                catalog.clone(),
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let host = ContentTransactionHost::new(
            inv,
            vec![
                Box::new(in_c.clone()),
                Box::new(out_c.clone()),
                Box::new(PacketPathEndpoint::new(be_in)),
                Box::new(PacketPathEndpoint::new(be_out)),
                Box::new(PacketPathEndpoint::new(biome_in)),
                Box::new(PacketPathEndpoint::new(biome_out)),
            ],
        )
        .unwrap();
        let sync = RegistrySync::new(epoch, host, SyncLimits::default()).unwrap();
        (sync, in_c, out_c)
    };

    let publish_once = |sync: &mut RegistrySync<ContentTransactionHost>| {
        sync.start(&start_bytes(&[
            "minecraft:block",
            "minecraft:block_entity_type",
            "minecraft:worldgen/biome",
        ]))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[(0, "minecraft:air"), (1, "minecraft:stone")],
            &[],
        ))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:block_entity_type",
            &[(0, "minecraft:chest")],
            &[],
        ))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:worldgen/biome",
            &[(0, "minecraft:plains")],
            &[],
        ))
        .unwrap();
        let _ = sync.complete(&completed_bytes()).unwrap();
    };

    let lifetime_a = ContentLifetime::baseline(1, "server-a").unwrap();
    let (mut sync_a1, _, _) = make_sync(1, lifetime_a.clone());
    publish_once(&mut sync_a1);
    let snap_a1 = sync_a1.host().active_snapshot().unwrap().clone();
    let biome_a1 = snap_a1.table(&id("minecraft:worldgen/biome")).unwrap();
    let be_a1 = snap_a1.table(&id("minecraft:block_entity_type")).unwrap();

    // Live epoch 2 on the same lifetime so snap_a1 tables are stale-epoch.
    let (mut sync_a2, in_a, out_a) = make_sync(2, lifetime_a.clone());
    publish_once(&mut sync_a2);
    let snap_a2 = sync_a2.host().active_snapshot().unwrap().clone();
    let epoch_a2 = snap_a2.epoch();
    assert_eq!(epoch_a2, 2);
    let biome_a2 = snap_a2.table(&id("minecraft:worldgen/biome")).unwrap();
    let be_a2 = snap_a2.table(&id("minecraft:block_entity_type")).unwrap();

    // Separate lifetime server-b at epoch 2.
    let lifetime_b = ContentLifetime::baseline(2, "server-b").unwrap();
    let (mut sync_b, _, _) = make_sync(2, lifetime_b);
    publish_once(&mut sync_b);
    let snap_b2 = sync_b.host().active_snapshot().unwrap().clone();
    let biome_b2 = snap_b2.table(&id("minecraft:worldgen/biome")).unwrap();
    let be_b2 = snap_b2.table(&id("minecraft:block_entity_type")).unwrap();

    let sec = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 0).unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
    };
    let wire_sec = sec.encode().unwrap();
    let be = ChunkBlockEntity::new(1, 10, 2, 0, vec![0x0a, 0x00]).unwrap();
    let col = ChunkSectionColumn {
        chunk_x: 0,
        chunk_z: 0,
        sections: vec![sec.clone()],
        block_entities: vec![be.clone()],
    };
    let col_empty_be = ChunkSectionColumn {
        chunk_x: 0,
        chunk_z: 0,
        sections: vec![sec.clone()],
        block_entities: vec![],
    };

    // 1) Swapped registry identity fails closed everywhere (even with overlapping ID 0!).
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_section_inbound(
            epoch_a2,
            &lifetime_a,
            &wire_sec,
            BiomeTranslation::Table(be_a2),
        )),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        out_a.with_consumer(|c| c.translate_chunk_section_outbound(
            epoch_a2,
            &lifetime_a,
            &sec,
            BiomeTranslation::Table(be_a2),
        )),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_column_inbound(
            epoch_a2,
            &lifetime_a,
            &col,
            BiomeTranslation::Table(biome_a2),
            Some(biome_a2),
        )),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        be.translate_inbound(biome_a2),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        be.translate_outbound(biome_a2),
        Err(Error::Invalid(_))
    ));
    let be_pkt = BlockEntityDataPacket {
        pos: BlockPos::new(0, 0, 0).unwrap(),
        block_entity_type: 0,
        nbt: vec![0x0a, 0x00],
    };
    assert!(matches!(
        be_pkt.translate_inbound(biome_a2),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        be_pkt.translate_outbound(biome_a2),
        Err(Error::Invalid(_))
    ));

    // 2) Stale-epoch auxiliary biome or block_entity_type tables fail closed with Error::State.
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_section_inbound(
            epoch_a2,
            &lifetime_a,
            &wire_sec,
            BiomeTranslation::Table(biome_a1),
        )),
        Err(Error::State(_))
    ));
    assert!(matches!(
        out_a.with_consumer(|c| c.translate_chunk_section_outbound(
            epoch_a2,
            &lifetime_a,
            &sec,
            BiomeTranslation::Table(biome_a1),
        )),
        Err(Error::State(_))
    ));
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_column_inbound(
            epoch_a2,
            &lifetime_a,
            &col,
            BiomeTranslation::Table(biome_a2),
            Some(be_a1),
        )),
        Err(Error::State(_))
    ));
    // Even when the chunk has 0 block entities, a stale block_entity_types table is refused.
    assert!(matches!(
        out_a.with_consumer(|c| c.translate_chunk_column_outbound(
            epoch_a2,
            &lifetime_a,
            &col_empty_be,
            BiomeTranslation::Table(biome_a2),
            Some(be_a1),
        )),
        Err(Error::State(_))
    ));

    // 3) Wrong-lifetime auxiliary tables (same epoch 2, different lifetime) fail closed with Error::State.
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_section_inbound(
            epoch_a2,
            &lifetime_a,
            &wire_sec,
            BiomeTranslation::Table(biome_b2),
        )),
        Err(Error::State(_))
    ));
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_chunk_column_inbound(
            epoch_a2,
            &lifetime_a,
            &col,
            BiomeTranslation::Table(biome_a2),
            Some(be_b2),
        )),
        Err(Error::State(_))
    ));

    // 4) Matching epoch + lifetime + registry succeeds in both directions.
    assert!(in_a
        .with_consumer(|c| c.translate_chunk_column_inbound(
            epoch_a2,
            &lifetime_a,
            &col,
            BiomeTranslation::Table(biome_a2),
            Some(be_a2),
        ))
        .is_ok());
    assert!(out_a
        .with_consumer(|c| c.translate_chunk_column_outbound(
            epoch_a2,
            &lifetime_a,
            &col,
            BiomeTranslation::Table(biome_a2),
            Some(be_a2),
        ))
        .is_ok());
}

#[test]
fn state_id_24bit_direct_ceiling_enforced_at_catalog_and_stage_time() {
    let ceiling: u32 = 1u32 << BLOCK_DIRECT_MAX_BITS;

    // Local state ID at or crossing 1 << 24 is rejected at BlockDefinition construction.
    assert!(matches!(
        BlockDefinition::simple("minecraft:stone", 1, ceiling, false),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        BlockDefinition::new(
            "minecraft:lever",
            2,
            ceiling - 1,
            vec![BlockProperty::new("powered", ["false", "true"]).unwrap()],
            false,
            None,
        ),
        Err(Error::Limit(_))
    ));
    // Highest valid single state ID = (1 << 24) - 1 succeeds.
    assert!(BlockDefinition::simple("minecraft:bedrock", 3, ceiling - 1, false).is_ok());

    // ServerStateLayout::Explicit placing a server state >= (1 << 24) fails closed at stage time!
    let catalog = BlockCatalog::new(vec![
        BlockDefinition::simple("minecraft:air", 0, 0, true).unwrap(),
        BlockDefinition::simple("minecraft:stone", 1, 1, false).unwrap(),
    ])
    .unwrap();
    let mut bad_layout = BTreeMap::new();
    bad_layout.insert(
        id("minecraft:air"),
        ServerBlockStateLayout {
            server_state_base: 0,
            server_properties: None,
        },
    );
    bad_layout.insert(
        id("minecraft:stone"),
        ServerBlockStateLayout {
            server_state_base: ceiling as i32,
            server_properties: None,
        },
    );

    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
    let out_path = path(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "blocks:out",
    );
    let lifetime = ContentLifetime::baseline(1, "server-ceiling").unwrap();
    let inv = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            [in_path.clone(), out_path.clone()],
            catalog
                .blocks()
                .iter()
                .map(|d| d.to_content_entry_spec("blocks").unwrap())
                .collect::<Vec<_>>(),
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(
                BlockPathConsumer::new(
                    in_path,
                    catalog.clone(),
                    ServerStateLayout::Explicit(bad_layout.clone()),
                )
                .unwrap(),
            ),
            Box::new(
                BlockPathConsumer::new(out_path, catalog, ServerStateLayout::Explicit(bad_layout))
                    .unwrap(),
            ),
        ],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block"])).unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[(0, "minecraft:air"), (1, "minecraft:stone")],
        &[],
    ))
    .unwrap();
    assert!(matches!(
        sync.complete(&completed_bytes()),
        Err(Error::Limit(_))
    ));
    assert!(sync.host().active_snapshot().is_none());
}

#[test]
fn network_nbt_structural_validation_indirect_block_min_bits_and_section_kind_guards() {
    // 1) Network NBT structural validation.
    assert!(ChunkBlockEntity::new(0, 0, 0, 0, vec![0x00]).is_ok());
    assert!(ChunkBlockEntity::new(0, 0, 0, 0, vec![0x0a, 0x00]).is_ok());

    // Valid nested compound: { "id": "modid:tank", "lvl": 42i, "xs": [1b, 2b] }
    let mut valid_nbt = vec![0x0a];
    // TAG_String "id" = "modid:tank"
    valid_nbt.push(0x08);
    valid_nbt.extend_from_slice(&2u16.to_be_bytes());
    valid_nbt.extend_from_slice(b"id");
    valid_nbt.extend_from_slice(&10u16.to_be_bytes());
    valid_nbt.extend_from_slice(b"modid:tank");
    // TAG_Int "lvl" = 42
    valid_nbt.push(0x03);
    valid_nbt.extend_from_slice(&3u16.to_be_bytes());
    valid_nbt.extend_from_slice(b"lvl");
    valid_nbt.extend_from_slice(&42i32.to_be_bytes());
    // TAG_List "xs" of 2 TAG_Byte
    valid_nbt.push(0x09);
    valid_nbt.extend_from_slice(&2u16.to_be_bytes());
    valid_nbt.extend_from_slice(b"xs");
    valid_nbt.push(0x01); // TAG_Byte
    valid_nbt.extend_from_slice(&2i32.to_be_bytes());
    valid_nbt.extend_from_slice(&[1, 2]);
    // TAG_End
    valid_nbt.push(0x00);
    assert!(ChunkBlockEntity::new(0, 0, 0, 0, valid_nbt.clone()).is_ok());

    // Truncated 1-byte TAG_Compound (missing TAG_End) -> Truncated.
    assert!(matches!(
        ChunkBlockEntity::new(0, 0, 0, 0, vec![0x0a]),
        Err(Error::Truncated)
    ));
    // Trailing garbage after TAG_End -> Trailing.
    assert!(matches!(
        ChunkBlockEntity::new(0, 0, 0, 0, vec![0x0a, 0x00, 0x01]),
        Err(Error::Trailing)
    ));
    // Unknown tag ID inside compound -> Invalid.
    assert!(matches!(
        ChunkBlockEntity::new(0, 0, 0, 0, vec![0x0a, 0x7f, 0x00]),
        Err(Error::Invalid(_))
    ));
    // Truncated string payload -> Truncated.
    assert!(matches!(
        ChunkBlockEntity::new(
            0,
            0,
            0,
            0,
            vec![0x0a, 0x08, 0x00, 0x01, b'k', 0x00, 0x05, b'a']
        ),
        Err(Error::Truncated)
    ));

    // 2) BlockStates Indirect rejects 1..=3 bits per entry in decode, encode, and translate.
    for bpe in 1u8..=3 {
        let longs_needed = 4096usize.div_ceil(64 / usize::from(bpe));
        let mut bad_wire = Vec::new();
        bad_wire.push(bpe);
        bad_wire.push(1); // palette len = 1
        bad_wire.push(0); // state 0
                          // VarInt longs_needed (always < 256: 64, 128, 196)
        let mut v = longs_needed as u32;
        loop {
            let mut byte = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                byte |= 0x80;
            }
            bad_wire.push(byte);
            if v == 0 {
                break;
            }
        }
        bad_wire.resize(bad_wire.len() + longs_needed * 8, 0);
        assert!(matches!(
            PalettedContainer::decode(&bad_wire, PalettedContainerKind::BlockStates),
            Err(Error::Invalid(_))
        ));
    }
    // Biomes Indirect at 1, 2, 3 bits still succeeds cleanly.
    for distinct in [2i32, 4, 8] {
        let cells: Vec<i32> = (0..BIOME_VOLUME).map(|i| (i as i32) % distinct).collect();
        let bc = PalettedContainer::from_entries(PalettedContainerKind::Biomes, &cells, 6).unwrap();
        let wire = bc.encode().unwrap();
        let dec = PalettedContainer::decode(&wire, PalettedContainerKind::Biomes).unwrap();
        assert_eq!(dec, bc);
    }

    // 3) LevelChunkSection::translate_* rejects mismatched PalettedContainerKind.
    let fx = publish_sample_blocks(
        &[
            (0, "minecraft:air"),
            (1, "minecraft:stone"),
            (2, "minecraft:oak_stairs"),
            (3, "modid:brass_valve"),
        ],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let snap = fx.sync.host().active_snapshot().unwrap();
    let table = BlockStateTable::from_published(
        snap.table(&id("minecraft:block")).unwrap(),
        &sample_catalog(),
        &ServerStateLayout::ContiguousByServerBlockId,
    )
    .unwrap();

    let swapped_kinds = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::Biomes, 0).unwrap(),
        biomes: PalettedContainer::single(PalettedContainerKind::BlockStates, 0).unwrap(),
    };
    assert!(matches!(
        swapped_kinds.translate_inbound(&table, BiomeTranslation::Passthrough),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        swapped_kinds.translate_outbound(&table, BiomeTranslation::Passthrough),
        Err(Error::Invalid(_))
    ));
}

// ============================================================================
// 19. Empty TAG_List rejects invalid element tag IDs
// ============================================================================

#[test]
fn nbt_empty_list_rejects_invalid_element_tag_id() {
    // Compound { "x": TAG_List(elem_type=0xff, len=0) }
    let bad_empty_list = vec![
        0x0a, // TAG_Compound
        0x09, // TAG_List
        0x00, 0x01, b'x', // name "x"
        0xff, // invalid element tag ID
        0x00, 0x00, 0x00, 0x00, // len = 0
        0x00, // TAG_End
    ];
    assert!(matches!(
        ChunkBlockEntity::new(0, 0, 0, 0, bad_empty_list),
        Err(Error::Invalid(_))
    ));

    // Compound { "x": TAG_List(elem_type=13, len=0) }
    let bad_tag_13 = vec![
        0x0a, 0x09, 0x00, 0x01, b'x', 13, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    assert!(matches!(
        ChunkBlockEntity::new(0, 0, 0, 0, bad_tag_13),
        Err(Error::Invalid(_))
    ));

    // Empty TAG_List with TAG_End (0) or TAG_String (8) is valid.
    for valid_elem in [0u8, 8u8] {
        let valid_empty_list = vec![
            0x0a, 0x09, 0x00, 0x01, b'x', valid_elem, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        assert!(ChunkBlockEntity::new(0, 0, 0, 0, valid_empty_list).is_ok());
    }
}

// ============================================================================
// 20. Outbound Direct biome palette: <= 8 biomes repacks; sparse > 8 fails closed
// ============================================================================

#[test]
fn outbound_direct_biome_palette_handles_small_registry_repack_and_sparse_id_fail_closed() {
    let catalog = sample_catalog();
    let biome_domain = ContentDomain::Custom(id("minecraft:worldgen/biome"));

    // Case A: 6 biomes (<= 8) -> outbound Direct repacks to Indirect (<= 3 bits).
    let lt = ContentLifetime::baseline(1, "small-biomes").unwrap();
    let in_path = path(ContentDomain::Block, PacketDirection::Inbound, "play/in");
    let out_path = path(ContentDomain::Block, PacketDirection::Outbound, "play/out");
    let b_in = path(biome_domain.clone(), PacketDirection::Inbound, "biome/in");
    let b_out = path(biome_domain.clone(), PacketDirection::Outbound, "biome/out");

    let mut biome_entries = Vec::new();
    let mut server_biomes = Vec::new();
    for i in 0..6u32 {
        let name = format!("minecraft:small_biome_{i}");
        biome_entries.push(
            ContentEntrySpec::both_ways(&name, 100 + i, 500 + u64::from(i), "biome").unwrap(),
        );
        server_biomes.push((i as i32, name));
    }
    let inv = SupportedContentInventory::new(
        lt.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                [in_path.clone(), out_path.clone()],
                catalog
                    .blocks()
                    .iter()
                    .map(|d| d.to_content_entry_spec("blocks").unwrap())
                    .collect::<Vec<_>>(),
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                biome_domain.clone(),
                true,
                [b_in.clone(), b_out.clone()],
                biome_entries,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let in_c = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            in_path,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let out_c = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            out_path,
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(in_c.clone()),
            Box::new(out_c.clone()),
            Box::new(PacketPathEndpoint::new(b_in)),
            Box::new(PacketPathEndpoint::new(b_out)),
        ],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&[
        "minecraft:block",
        "minecraft:worldgen/biome",
    ]))
    .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block",
        &[
            (0, "minecraft:air"),
            (1, "minecraft:stone"),
            (2, "minecraft:oak_stairs"),
            (3, "modid:brass_valve"),
        ],
        &[],
    ))
    .unwrap();
    let server_biome_refs: Vec<(i32, &str)> = server_biomes
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect();
    sync.snapshot(&snapshot_bytes(
        "minecraft:worldgen/biome",
        &server_biome_refs,
        &[],
    ))
    .unwrap();
    let _ = sync.complete(&completed_bytes()).unwrap();
    let epoch = sync.host().active_snapshot().unwrap().epoch();
    let biome_table = sync
        .host()
        .active_snapshot()
        .unwrap()
        .table(&id("minecraft:worldgen/biome"))
        .unwrap();

    // Construct a local section with a Direct 7-bit biome container holding local IDs 100..106.
    let local_biome_cells: Vec<i32> = (0..BIOME_VOLUME).map(|i| 100 + (i as i32 % 6)).collect();
    let direct_local_biomes = {
        let mut data = vec![0u64; BIOME_VOLUME.div_ceil(64 / 7)];
        let vpl = 64 / 7;
        for (i, &val) in local_biome_cells.iter().enumerate() {
            data[i / vpl] |= (val as u64) << ((i % vpl) * 7);
        }
        let mut wire = vec![7u8, data.len() as u8];
        for word in data {
            wire.extend_from_slice(&word.to_be_bytes());
        }
        PalettedContainer::decode(&wire, PalettedContainerKind::Biomes).unwrap()
    };
    let local_sec = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 100).unwrap(),
        biomes: direct_local_biomes,
    };
    let wire_out = out_c
        .with_consumer(|c| {
            c.translate_chunk_section_outbound(
                epoch,
                &lt,
                &local_sec,
                BiomeTranslation::Table(biome_table),
            )
        })
        .unwrap();
    let dec_out = LevelChunkSection::decode(&wire_out).unwrap();
    match dec_out.biomes.mode() {
        PaletteMode::Indirect { bits_per_entry, .. } => {
            assert!((1..=3).contains(bits_per_entry));
        }
        other => panic!("expected Indirect repacking for <= 8 biomes, got {other:?}"),
    }
    let expected_server_biomes: Vec<i32> = (0..BIOME_VOLUME).map(|i| (i as i32) % 6).collect();
    assert_eq!(dec_out.biomes.unpack_all().unwrap(), expected_server_biomes);
    // Round-trip back inbound.
    let back_local = in_c
        .with_consumer(|c| {
            c.translate_chunk_section_inbound(
                epoch,
                &lt,
                &wire_out,
                BiomeTranslation::Table(biome_table),
            )
        })
        .unwrap();
    assert_eq!(back_local.biomes.unpack_all().unwrap(), local_biome_cells);

    // Case B: 12 biomes (> 8, ceillog2(12) = 4) with sparse server ID 20 (needs 5 bits > 4)
    // must fail closed on outbound Direct biome translation.
    let lt2 = ContentLifetime::baseline(2, "sparse-biomes").unwrap();
    let in_path2 = path(ContentDomain::Block, PacketDirection::Inbound, "play/in2");
    let b_in2 = path(biome_domain.clone(), PacketDirection::Inbound, "biome/in2");
    let out_path2 = path(ContentDomain::Block, PacketDirection::Outbound, "play/out2");
    let b_out2 = path(
        biome_domain.clone(),
        PacketDirection::Outbound,
        "biome/out2",
    );
    let mut sparse_entries = Vec::new();
    let mut sparse_server_biomes = Vec::new();
    for i in 0..12u32 {
        let name = format!("minecraft:sparse_biome_{i}");
        sparse_entries.push(
            ContentEntrySpec::both_ways(&name, 200 + i, 600 + u64::from(i), "biome").unwrap(),
        );
        let sid = if i == 11 { 20 } else { i as i32 };
        sparse_server_biomes.push((sid, name));
    }
    let inv2 = SupportedContentInventory::new(
        lt2.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                [in_path2.clone(), out_path2.clone()],
                catalog
                    .blocks()
                    .iter()
                    .map(|d| d.to_content_entry_spec("blocks").unwrap())
                    .collect::<Vec<_>>(),
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                biome_domain,
                true,
                [b_in2.clone(), b_out2.clone()],
                sparse_entries,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let out_c2 = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            out_path2,
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let host2 = ContentTransactionHost::new(
        inv2,
        vec![
            Box::new(PacketPathEndpoint::new(in_path2)),
            Box::new(out_c2.clone()),
            Box::new(PacketPathEndpoint::new(b_in2)),
            Box::new(PacketPathEndpoint::new(b_out2)),
        ],
    )
    .unwrap();
    let mut sync2 = RegistrySync::new(2, host2, SyncLimits::default()).unwrap();
    sync2
        .start(&start_bytes(&[
            "minecraft:block",
            "minecraft:worldgen/biome",
        ]))
        .unwrap();
    sync2
        .snapshot(&snapshot_bytes(
            "minecraft:block",
            &[
                (0, "minecraft:air"),
                (1, "minecraft:stone"),
                (2, "minecraft:oak_stairs"),
                (3, "modid:brass_valve"),
            ],
            &[],
        ))
        .unwrap();
    let sparse_refs: Vec<(i32, &str)> = sparse_server_biomes
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect();
    sync2
        .snapshot(&snapshot_bytes(
            "minecraft:worldgen/biome",
            &sparse_refs,
            &[],
        ))
        .unwrap();
    let _ = sync2.complete(&completed_bytes()).unwrap();
    let snap2 = sync2.host().active_snapshot().unwrap();
    let sparse_biome_table = snap2.table(&id("minecraft:worldgen/biome")).unwrap();

    let local_sparse_cells: Vec<i32> = (0..BIOME_VOLUME).map(|i| 200 + (i as i32 % 12)).collect();
    let direct_sparse = {
        let mut data = vec![0u64; BIOME_VOLUME.div_ceil(64 / 8)];
        let vpl = 64 / 8;
        for (i, &val) in local_sparse_cells.iter().enumerate() {
            data[i / vpl] |= (val as u64) << ((i % vpl) * 8);
        }
        let mut wire = vec![8u8, data.len() as u8];
        for word in data {
            wire.extend_from_slice(&word.to_be_bytes());
        }
        PalettedContainer::decode(&wire, PalettedContainerKind::Biomes).unwrap()
    };
    let local_sec2 = LevelChunkSection {
        non_empty_block_count: 0,
        block_states: PalettedContainer::single(PalettedContainerKind::BlockStates, 100).unwrap(),
        biomes: direct_sparse,
    };
    assert!(matches!(
        out_c2.with_consumer(|c| {
            c.translate_chunk_section_outbound(
                snap2.epoch(),
                &lt2,
                &local_sec2,
                BiomeTranslation::Table(sparse_biome_table),
            )
        }),
        Err(Error::Invalid(_))
    ));
}

// ============================================================================
// 21. BlockPathConsumer::translate_block_entity_data_{inbound,outbound}
// ============================================================================

#[test]
fn block_path_consumer_block_entity_data_enforces_direction_epoch_lifetime_and_registry() {
    let catalog = sample_catalog();
    let make_sync = |epoch: u64, lifetime: ContentLifetime| {
        let blk_in = path(ContentDomain::Block, PacketDirection::Inbound, "blocks:in");
        let blk_out = path(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "blocks:out",
        );
        let be_domain = ContentDomain::Custom(id("minecraft:block_entity_type"));
        let be_in = path(be_domain.clone(), PacketDirection::Inbound, "be:in");
        let be_out = path(be_domain.clone(), PacketDirection::Outbound, "be:out");
        let biome_domain = ContentDomain::Custom(id("minecraft:worldgen/biome"));
        let biome_in = path(biome_domain.clone(), PacketDirection::Inbound, "biome:in");
        let biome_out = path(biome_domain.clone(), PacketDirection::Outbound, "biome:out");

        let inv = SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    [blk_in.clone(), blk_out.clone()],
                    catalog
                        .blocks()
                        .iter()
                        .map(|d| d.to_content_entry_spec("blocks").unwrap())
                        .collect::<Vec<_>>(),
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    be_domain,
                    true,
                    [be_in.clone(), be_out.clone()],
                    vec![
                        ContentEntrySpec::both_ways("modid:brass_valve_be", 77, 902, "be").unwrap(),
                    ],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    biome_domain,
                    true,
                    [biome_in.clone(), biome_out.clone()],
                    vec![
                        ContentEntrySpec::both_ways("minecraft:plains", 10, 901, "biome").unwrap(),
                    ],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap();
        let in_c = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_in,
                catalog.clone(),
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let out_c = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_out,
                catalog.clone(),
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let host = ContentTransactionHost::new(
            inv,
            vec![
                Box::new(in_c.clone()),
                Box::new(out_c.clone()),
                Box::new(PacketPathEndpoint::new(be_in)),
                Box::new(PacketPathEndpoint::new(be_out)),
                Box::new(PacketPathEndpoint::new(biome_in)),
                Box::new(PacketPathEndpoint::new(biome_out)),
            ],
        )
        .unwrap();
        let sync = RegistrySync::new(epoch, host, SyncLimits::default()).unwrap();
        (sync, in_c, out_c)
    };

    let publish_once = |sync: &mut RegistrySync<ContentTransactionHost>| {
        sync.start(&start_bytes(&[
            "minecraft:block",
            "minecraft:block_entity_type",
            "minecraft:worldgen/biome",
        ]))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:block",
            &[
                (0, "minecraft:air"),
                (1, "minecraft:stone"),
                (2, "minecraft:oak_stairs"),
                (3, "modid:brass_valve"),
            ],
            &[],
        ))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:block_entity_type",
            &[(5, "modid:brass_valve_be")],
            &[],
        ))
        .unwrap();
        sync.snapshot(&snapshot_bytes(
            "minecraft:worldgen/biome",
            &[(0, "minecraft:plains")],
            &[],
        ))
        .unwrap();
        let _ = sync.complete(&completed_bytes()).unwrap();
    };

    let lt_a = ContentLifetime::baseline(1, "be-a").unwrap();
    let (mut sync_a, in_a, out_a) = make_sync(1, lt_a.clone());
    publish_once(&mut sync_a);
    let stale_be = sync_a
        .host()
        .active_snapshot()
        .unwrap()
        .table(&id("minecraft:block_entity_type"))
        .unwrap()
        .clone();

    // Advance to epoch 2 on the same lifetime A.
    let (mut sync_a2, in_a2, out_a2) = make_sync(2, lt_a.clone());
    publish_once(&mut sync_a2);
    let snap2 = sync_a2.host().active_snapshot().unwrap();
    let ep2 = snap2.epoch();
    let live_be = snap2.table(&id("minecraft:block_entity_type")).unwrap();
    let wrong_reg = snap2.table(&id("minecraft:worldgen/biome")).unwrap();

    // Separate lifetime B at the same epoch 2.
    let lt_b = ContentLifetime::baseline(2, "be-b").unwrap();
    let (mut sync_b, _, _) = make_sync(2, lt_b);
    publish_once(&mut sync_b);
    let wrong_lt_be = sync_b
        .host()
        .active_snapshot()
        .unwrap()
        .table(&id("minecraft:block_entity_type"))
        .unwrap()
        .clone();

    let server_pkt = BlockEntityDataPacket {
        pos: BlockPos::new(10, 64, -5).unwrap(),
        block_entity_type: 5,
        nbt: vec![0x0a, 0x00],
    };
    let server_wire = server_pkt.encode().unwrap();

    // Valid inbound & outbound round-trip.
    let local_pkt = in_a2
        .with_consumer(|c| c.translate_block_entity_data_inbound(ep2, &lt_a, &server_wire, live_be))
        .unwrap();
    assert_eq!(local_pkt.block_entity_type, 77);
    let out_wire = out_a2
        .with_consumer(|c| c.translate_block_entity_data_outbound(ep2, &lt_a, &local_pkt, live_be))
        .unwrap();
    assert_eq!(out_wire, server_wire);

    // Direction mismatch fails closed.
    assert!(matches!(
        out_a2.with_consumer(|c| {
            c.translate_block_entity_data_inbound(ep2, &lt_a, &server_wire, live_be)
        }),
        Err(Error::State(_))
    ));
    assert!(matches!(
        in_a2.with_consumer(|c| {
            c.translate_block_entity_data_outbound(ep2, &lt_a, &local_pkt, live_be)
        }),
        Err(Error::State(_))
    ));

    // Stale epoch table fails closed.
    assert!(matches!(
        in_a2.with_consumer(|c| {
            c.translate_block_entity_data_inbound(ep2, &lt_a, &server_wire, &stale_be)
        }),
        Err(Error::State(_))
    ));
    assert!(matches!(
        out_a2.with_consumer(|c| {
            c.translate_block_entity_data_outbound(ep2, &lt_a, &local_pkt, &stale_be)
        }),
        Err(Error::State(_))
    ));
    // Also verify epoch 1 consumers reject epoch 2 table.
    assert!(matches!(
        in_a.with_consumer(|c| c.translate_block_entity_data_inbound(
            1,
            &lt_a,
            &server_wire,
            live_be
        )),
        Err(Error::State(_))
    ));
    assert!(matches!(
        out_a.with_consumer(
            |c| c.translate_block_entity_data_outbound(1, &lt_a, &local_pkt, live_be)
        ),
        Err(Error::State(_))
    ));

    // Wrong lifetime table fails closed.
    assert!(matches!(
        in_a2.with_consumer(|c| {
            c.translate_block_entity_data_inbound(ep2, &lt_a, &server_wire, &wrong_lt_be)
        }),
        Err(Error::State(_))
    ));

    // Wrong registry table fails closed.
    assert!(matches!(
        in_a2.with_consumer(|c| {
            c.translate_block_entity_data_inbound(ep2, &lt_a, &server_wire, wrong_reg)
        }),
        Err(Error::Invalid(_))
    ));
}

// ============================================================================
// 22. describe_local_state gap returns Missing + direct packet translate bounds
// ============================================================================

#[test]
fn describe_local_state_gap_returns_missing_and_direct_packet_translate_checks_bounds() {
    let fx = publish_sample_blocks(
        &[
            (0, "minecraft:air"),
            (1, "minecraft:stone"),
            (2, "minecraft:oak_stairs"),
            (3, "modid:brass_valve"),
        ],
        ServerStateLayout::ContiguousByServerBlockId,
    );
    let snap = fx.sync.host().active_snapshot().unwrap();
    let table = BlockStateTable::from_published(
        snap.table(&id("minecraft:block")).unwrap(),
        &sample_catalog(),
        &ServerStateLayout::ContiguousByServerBlockId,
    )
    .unwrap();

    // Local state 150 falls in the gap between air (100..101) and stone (200..201).
    assert!(matches!(
        table.translate_state_outbound(150),
        Err(Error::Missing(_))
    ));
    assert!(matches!(
        table.describe_local_state(150),
        Err(Error::Missing(_))
    ));

    let bad_pos = BlockPos {
        x: BLOCK_POS_XZ_MAX + 1,
        y: 0,
        z: 0,
    };
    let bad_update_in = BlockUpdatePacket {
        pos: bad_pos,
        state_id: 0,
    };
    let bad_update_out = BlockUpdatePacket {
        pos: bad_pos,
        state_id: 100,
    };
    assert!(matches!(
        bad_update_in.translate_inbound(&table),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        bad_update_out.translate_outbound(&table),
        Err(Error::Limit(_))
    ));

    let bad_event_in = BlockEventPacket {
        pos: bad_pos,
        action_id: 1,
        action_param: 0,
        block_id: 1,
    };
    let bad_event_out = BlockEventPacket {
        pos: bad_pos,
        action_id: 1,
        action_param: 0,
        block_id: 20,
    };
    assert!(matches!(
        bad_event_in.translate_inbound(&table),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        bad_event_out.translate_outbound(&table),
        Err(Error::Limit(_))
    ));

    let bad_sec_pos = SectionPos {
        x: SECTION_POS_XZ_MAX + 1,
        y: 0,
        z: 0,
    };
    let bad_sec_pos_pkt = SectionBlocksUpdatePacket {
        section_pos: bad_sec_pos,
        updates: vec![SectionBlockUpdate {
            local_x: 0,
            local_y: 0,
            local_z: 0,
            state_id: 0,
        }],
    };
    assert!(matches!(
        bad_sec_pos_pkt.translate_inbound(&table),
        Err(Error::Limit(_))
    ));

    let bad_local_xyz = SectionBlocksUpdatePacket {
        section_pos: SectionPos::new(0, 0, 0).unwrap(),
        updates: vec![SectionBlockUpdate {
            local_x: 16,
            local_y: 0,
            local_z: 0,
            state_id: 0,
        }],
    };
    assert!(matches!(
        bad_local_xyz.translate_inbound(&table),
        Err(Error::Invalid(_))
    ));
    let bad_local_xyz_out = SectionBlocksUpdatePacket {
        section_pos: SectionPos::new(0, 0, 0).unwrap(),
        updates: vec![SectionBlockUpdate {
            local_x: 0,
            local_y: 16,
            local_z: 0,
            state_id: 100,
        }],
    };
    assert!(matches!(
        bad_local_xyz_out.translate_outbound(&table),
        Err(Error::Invalid(_))
    ));

    let too_many_updates = SectionBlocksUpdatePacket {
        section_pos: SectionPos::new(0, 0, 0).unwrap(),
        updates: vec![
            SectionBlockUpdate {
                local_x: 0,
                local_y: 0,
                local_z: 0,
                state_id: 0,
            };
            MAX_SECTION_BLOCK_UPDATES + 1
        ],
    };
    assert!(matches!(
        too_many_updates.translate_inbound(&table),
        Err(Error::Limit(_))
    ));

    // BlockEntityDataPacket direct translate rejects out-of-range BlockPos.
    let be_domain = ContentDomain::Custom(id("minecraft:block_entity_type"));
    let be_in = path(be_domain.clone(), PacketDirection::Inbound, "be:in");
    let be_out = path(be_domain.clone(), PacketDirection::Outbound, "be:out");
    let inv = SupportedContentInventory::new(
        ContentLifetime::baseline(1, "be-bounds").unwrap(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            be_domain,
            true,
            [be_in.clone(), be_out.clone()],
            vec![ContentEntrySpec::both_ways("minecraft:chest", 5, 101, "be").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(PacketPathEndpoint::new(be_in)),
            Box::new(PacketPathEndpoint::new(be_out)),
        ],
    )
    .unwrap();
    let mut sync = RegistrySync::new(1, host, SyncLimits::default()).unwrap();
    sync.start(&start_bytes(&["minecraft:block_entity_type"]))
        .unwrap();
    sync.snapshot(&snapshot_bytes(
        "minecraft:block_entity_type",
        &[(0, "minecraft:chest")],
        &[],
    ))
    .unwrap();
    let _ = sync.complete(&completed_bytes()).unwrap();
    let be_table = sync
        .host()
        .active_snapshot()
        .unwrap()
        .table(&id("minecraft:block_entity_type"))
        .unwrap();
    let bad_be_pkt = BlockEntityDataPacket {
        pos: bad_pos,
        block_entity_type: 0,
        nbt: vec![0x0a, 0x00],
    };
    assert!(matches!(
        bad_be_pkt.translate_inbound(be_table),
        Err(Error::Limit(_))
    ));
    let bad_be_pkt_out = BlockEntityDataPacket {
        pos: bad_pos,
        block_entity_type: 5,
        nbt: vec![0x0a, 0x00],
    };
    assert!(matches!(
        bad_be_pkt_out.translate_outbound(be_table),
        Err(Error::Limit(_))
    ));
}
