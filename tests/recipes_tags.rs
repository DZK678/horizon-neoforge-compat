use horizon_neoforge_compat::{
    blocks::{BlockCatalog, BlockDefinition, BlockProperty, BlockStateTable, ServerStateLayout},
    codec::{Id, Phase},
    content_transaction::{
        AliasPolicy, ContentDomain, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PacketPathEndpoint, SupportedContentInventory, SupportedRegistrySpec,
    },
    items::{
        AttributeOperation, ComponentWireReader, ComponentWireWriter, CustomComponentRegistry,
        DataComponentEntry, DataComponentPatch, DataComponentValue, HolderOrInline,
        InlineSoundEvent, ItemCodecLimits, ItemEndpointHandle, ItemNbt, ItemNbtString,
        ItemSemanticTranslator, LocalRegistryRef, NonEmptyItemStack, REGISTRY_ATTRIBUTE,
        REGISTRY_BLOCK, REGISTRY_DATA_COMPONENT_TYPE, REGISTRY_ITEM, REGISTRY_MOB_EFFECT,
        REGISTRY_SOUND_EVENT,
    },
    loader::Loader,
    recipes_tags::{
        core_step23_registries, is_builtin_recipe_serializer,
        is_builtin_special_crafting_serializer, menu_type_inbound_path, menu_type_outbound_path,
        recipe_serializer_inbound_path, recipe_serializer_outbound_path, recipe_type_inbound_path,
        recipe_type_outbound_path, AttributeModifierSnapshot, AttributeSnapshot, AwardStatsPacket,
        ContainerButtonClickPacket, ContainerClosePacket, ContainerSetDataPacket,
        ContentSurfaceCategory, ContentSurfaceDisposition, ContentSurfaceGate, CookingBookCategory,
        CookingRecipeKind, CraftingBookCategory, CustomIngredientCodec, CustomIngredientValue,
        CustomMenuDataAdapter, CustomMenuDataValue, CustomParticleCodec, CustomParticleValue,
        CustomRecipeSerializerCodec, CustomRecipeValue, ExtendedOpenScreenPacket, Ingredient,
        ItemCost, LevelParticlesPacket, MerchantOffer, MerchantOffersPacket, OpenScreenPacket,
        ParticleOptions, PlaceGhostRecipePacket, PlaceRecipePacket, RecipeBody,
        RecipeBookCategoryState, RecipeBookSeenRecipePacket, RecipeBookSettings,
        RecipeBookUpdatePacket, RecipeHolder, RecipesTagsCustomCodecs, RecipesTagsCustomContext,
        RecipesTagsEndpointHandle, RecipesTagsEndpointReader, RecipesTagsLimits,
        RecipesTagsTranslator, RemoveMobEffectPacket, SoundPacket, SoundSource, StatEntry,
        SurfaceRequirement, TagEntry, TagIndex, TagRegistryEntries, UpdateAttributesPacket,
        UpdateMobEffectPacket, UpdateRecipesPacket, UpdateTagsPacket, BUILTIN_RECIPE_SERIALIZERS,
        MAX_RECIPES_TAGS_PACKET_BYTES, MAX_RECIPE_PACKET_STACKS, NEOFORGE_OPEN_SCREEN_CHANNEL,
        REGISTRY_CUSTOM_STAT, REGISTRY_ENTITY_TYPE, REGISTRY_FLUID, REGISTRY_INGREDIENT_SERIALIZER,
        REGISTRY_MENU, REGISTRY_PARTICLE_TYPE, REGISTRY_RECIPE_SERIALIZER, REGISTRY_RECIPE_TYPE,
        REGISTRY_STAT_TYPE,
    },
    registry::Snapshot,
    registry_sync::RegistrySyncHost,
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::BTreeMap;

fn id(s: &str) -> Id {
    Id::parse(s).expect("valid id")
}

fn lref(s: &str, local_id: u32) -> LocalRegistryRef {
    LocalRegistryRef {
        id: id(s),
        local_id,
    }
}

fn nbt_text(s: &str) -> ItemNbt {
    ItemNbt::String(ItemNbtString::from_utf8(s).expect("valid nbt string"))
}

fn entry_spec(name: &str, local_id: u32, fp: u64) -> ContentEntrySpec {
    ContentEntrySpec::both_ways(name, local_id, fp, "step23-test").expect("entry spec")
}

fn make_domain(reg: &str) -> ContentDomain {
    ContentDomain::from_registry_id(&id(reg))
}

struct FullHarness {
    lifetime: ContentLifetime,
    host: ContentTransactionHost,
    item_handles: Vec<ItemEndpointHandle>,
    rt_handles: Vec<RecipesTagsEndpointReader>,
    block_catalog: BlockCatalog,
    specs: Vec<SupportedRegistrySpec>,
}

/// Builds a complete Step 19 + 20 + 21 + 23 harness with non-trivial sparse/reordered
/// server IDs vs local IDs so every test proves genuine bidirectional ID translation.
fn build_harness(generation: u64) -> FullHarness {
    let lifetime = ContentLifetime::baseline(generation, "step23-profile").expect("lifetime");

    let block_catalog = BlockCatalog::new(vec![
        BlockDefinition::simple("minecraft:air", 0, 0, true).unwrap(),
        BlockDefinition::new(
            "minecraft:stone",
            1,
            10,
            vec![BlockProperty::new("variant", ["smooth", "rough"]).unwrap()],
            false,
            None,
        )
        .unwrap(),
        BlockDefinition::simple("minecraft:oak_planks", 2, 20, false).unwrap(),
    ])
    .expect("block catalog");

    let mut reg_specs = Vec::new();
    let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
    let mut item_handles = Vec::new();
    let mut rt_handles = Vec::new();

    // Helper to register a registry with symmetric inbound/outbound consumers.
    let mut add_reg =
        |reg: &str, entries: Vec<ContentEntrySpec>, bind_item: bool, bind_rt: bool| {
            let domain = make_domain(reg);
            let mut paths = Vec::new();
            if bind_item {
                let in_p = PacketPath::new(
                    domain.clone(),
                    PacketDirection::Inbound,
                    &format!("horizon:item_in_{}", reg.replace([':', '/'], "_")),
                )
                .unwrap();
                let out_p = PacketPath::new(
                    domain.clone(),
                    PacketDirection::Outbound,
                    &format!("horizon:item_out_{}", reg.replace([':', '/'], "_")),
                )
                .unwrap();
                let h_in = ItemEndpointHandle::new(in_p.clone());
                let h_out = ItemEndpointHandle::new(out_p.clone());
                paths.push(in_p);
                paths.push(out_p);
                consumers.push(Box::new(h_in.clone()));
                consumers.push(Box::new(h_out.clone()));
                item_handles.push(h_in);
                item_handles.push(h_out);
            }
            if bind_rt {
                let (in_p, out_p) = match reg {
                    REGISTRY_RECIPE_TYPE => (
                        recipe_type_inbound_path().unwrap(),
                        recipe_type_outbound_path().unwrap(),
                    ),
                    REGISTRY_RECIPE_SERIALIZER => (
                        recipe_serializer_inbound_path().unwrap(),
                        recipe_serializer_outbound_path().unwrap(),
                    ),
                    REGISTRY_MENU => (
                        menu_type_inbound_path().unwrap(),
                        menu_type_outbound_path().unwrap(),
                    ),
                    _ => (
                        PacketPath::new(
                            domain.clone(),
                            PacketDirection::Inbound,
                            &format!("horizon:rt_in_{}", reg.replace([':', '/'], "_")),
                        )
                        .unwrap(),
                        PacketPath::new(
                            domain.clone(),
                            PacketDirection::Outbound,
                            &format!("horizon:rt_out_{}", reg.replace([':', '/'], "_")),
                        )
                        .unwrap(),
                    ),
                };
                let h_in = RecipesTagsEndpointHandle::new(in_p.clone());
                let h_out = RecipesTagsEndpointHandle::new(out_p.clone());
                rt_handles.push(h_in.reader());
                rt_handles.push(h_out.reader());
                paths.push(in_p);
                paths.push(out_p);
                consumers.push(Box::new(h_in));
                consumers.push(Box::new(h_out));
            }
            reg_specs.push(
                SupportedRegistrySpec::new(domain, true, paths, entries, AliasPolicy::RejectAll)
                    .unwrap(),
            );
        };

    // Items (local IDs 10..15)
    add_reg(
        REGISTRY_ITEM,
        vec![
            entry_spec("minecraft:air", 10, 1001),
            entry_spec("minecraft:oak_planks", 11, 1002),
            entry_spec("minecraft:stick", 12, 1003),
            entry_spec("minecraft:iron_ingot", 13, 1004),
            entry_spec("minecraft:diamond_sword", 14, 1005),
            entry_spec("minecraft:emerald", 15, 1006),
            entry_spec("create:cogwheel", 16, 1007),
        ],
        true,
        true,
    );

    // Data component types
    add_reg(
        REGISTRY_DATA_COMPONENT_TYPE,
        vec![
            entry_spec("minecraft:damage", 20, 2001),
            entry_spec("minecraft:custom_name", 21, 2002),
            entry_spec("minecraft:lock", 22, 2003),
        ],
        true,
        false,
    );

    // Blocks (local IDs match BlockCatalog)
    add_reg(
        REGISTRY_BLOCK,
        block_catalog
            .blocks()
            .iter()
            .map(|b| b.to_content_entry_spec("step23-block").unwrap())
            .collect(),
        false,
        true,
    );

    // Entities
    add_reg(
        REGISTRY_ENTITY_TYPE,
        vec![
            entry_spec("minecraft:zombie", 30, 3001),
            entry_spec("minecraft:villager", 31, 3002),
        ],
        false,
        true,
    );

    // Fluids
    add_reg(
        REGISTRY_FLUID,
        vec![
            entry_spec("minecraft:water", 40, 4001),
            entry_spec("minecraft:lava", 41, 4002),
        ],
        false,
        true,
    );

    // Recipe types
    add_reg(
        REGISTRY_RECIPE_TYPE,
        vec![
            entry_spec("minecraft:crafting", 50, 5001),
            entry_spec("minecraft:smelting", 51, 5002),
            entry_spec("create:milling", 52, 5003),
        ],
        false,
        true,
    );

    // Recipe serializers (all 23 built-ins + 2 modded: 1 registered, 1 unregistered)
    let mut ser_entries: Vec<ContentEntrySpec> = BUILTIN_RECIPE_SERIALIZERS
        .iter()
        .enumerate()
        .map(|(i, s)| entry_spec(s, 100 + i as u32, 6000 + i as u64))
        .collect();
    ser_entries.push(entry_spec("create:milling", 200, 6200));
    ser_entries.push(entry_spec("unregistered:mystery_recipe", 201, 6201));
    add_reg(REGISTRY_RECIPE_SERIALIZER, ser_entries, false, true);

    // NeoForge custom ingredient serializers
    add_reg(
        REGISTRY_INGREDIENT_SERIALIZER,
        vec![
            entry_spec("neoforge:tag_intersection", 300, 7001),
            entry_spec("unregistered:bad_ingredient", 301, 7002),
        ],
        false,
        true,
    );

    // Menus
    add_reg(
        REGISTRY_MENU,
        vec![
            entry_spec("minecraft:crafting", 400, 8001),
            entry_spec("minecraft:merchant", 401, 8002),
            entry_spec("create:mechanical_crafter", 402, 8003),
            entry_spec("unregistered:mystery_menu", 403, 8004),
        ],
        false,
        true,
    );

    // Sound events
    add_reg(
        REGISTRY_SOUND_EVENT,
        vec![
            entry_spec("minecraft:entity.villager.yes", 500, 9001),
            entry_spec("create:cog_turn", 501, 9002),
        ],
        false,
        true,
    );

    // Mob effects
    add_reg(
        REGISTRY_MOB_EFFECT,
        vec![
            entry_spec("minecraft:speed", 600, 10001),
            entry_spec("minecraft:haste", 601, 10002),
        ],
        false,
        true,
    );

    // Attributes
    add_reg(
        REGISTRY_ATTRIBUTE,
        vec![
            entry_spec("minecraft:generic.max_health", 700, 11001),
            entry_spec("minecraft:generic.attack_damage", 701, 11002),
        ],
        false,
        true,
    );

    // Particle types
    add_reg(
        REGISTRY_PARTICLE_TYPE,
        vec![
            entry_spec("minecraft:flame", 800, 12001),
            entry_spec("minecraft:block", 801, 12002),
            entry_spec("minecraft:item", 802, 12003),
            entry_spec("minecraft:dust", 803, 12004),
            entry_spec("minecraft:vibration", 804, 12005),
            entry_spec("create:air_flow", 805, 12006),
            entry_spec("unregistered:sparkle", 806, 12007),
            entry_spec("minecraft:entity_effect", 807, 12008),
        ],
        false,
        true,
    );

    // Stat types & custom stats
    add_reg(
        REGISTRY_STAT_TYPE,
        vec![
            entry_spec("minecraft:mined", 900, 13001),
            entry_spec("minecraft:crafted", 901, 13002),
            entry_spec("minecraft:killed", 902, 13003),
            entry_spec("minecraft:custom", 903, 13004),
            entry_spec("unregistered:mod_stat", 904, 13005),
        ],
        false,
        true,
    );
    add_reg(
        REGISTRY_CUSTOM_STAT,
        vec![entry_spec("minecraft:jump", 950, 14001)],
        false,
        true,
    );

    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        reg_specs.clone(),
    )
    .expect("inventory");
    let host = ContentTransactionHost::new(inventory, consumers).expect("host");

    FullHarness {
        lifetime,
        host,
        item_handles,
        rt_handles,
        block_catalog,
        specs: reg_specs,
    }
}

/// Commits a realistic server snapshot where server numeric IDs are deliberately
/// sparse/offset from local IDs (e.g., server_id = 1000 + index * 3).
fn commit_epoch(harness: &mut FullHarness, epoch: u64, offset: i32) {
    let mut snapshots = BTreeMap::new();
    for spec in &harness.specs {
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(offset + (i as i32) * 3, e.id.clone());
        }
        snapshots.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let staged = harness.host.validate_content(epoch, &snapshots).unwrap();
    harness.host.commit_atomically(epoch, staged).unwrap();
}

// --- Custom Codecs for Testing ---

struct MillingRecipeCodec(Id);
impl CustomRecipeSerializerCodec for MillingRecipeCodec {
    fn serializer_id(&self) -> &Id {
        &self.0
    }
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomRecipeValue> {
        // Wire format: Ingredient + NonEmptyItemStack + VarInt processing_ticks
        let ing = ctx.decode_ingredient(reader)?;
        let out = ctx.decode_non_empty_item_stack(reader)?;
        let ticks = reader.read_varint()?;
        if ticks <= 0 {
            return Err(Error::Invalid("milling ticks must be positive"));
        }
        // Encode normalized local representation: item local_id (u32 BE) + ticks (i32 BE) + ing_len (u8)
        let mut buf = Vec::new();
        buf.extend_from_slice(&out.item.local_id.to_be_bytes());
        buf.extend_from_slice(&ticks.to_be_bytes());
        let ing_tag = match ing {
            Ingredient::Vanilla(v) => v.len() as u8,
            Ingredient::Custom { .. } => 0xFF,
        };
        buf.push(ing_tag);
        CustomRecipeValue::new(buf)
    }
    fn encode_outbound(
        &self,
        value: &CustomRecipeValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()> {
        let b = value.as_bytes();
        if b.len() != 9 {
            return Err(Error::Invalid("invalid milling payload"));
        }
        let local_item_id = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let ticks = i32::from_be_bytes([b[4], b[5], b[6], b[7]]);
        // Reconstruct a 1-item vanilla ingredient + result using local item ID
        let stack = NonEmptyItemStack {
            count: 1,
            item: lref("create:cogwheel", local_item_id),
            patch: DataComponentPatch::default(),
        };
        ctx.encode_ingredient(&Ingredient::Vanilla(vec![stack.clone()]), writer)?;
        ctx.encode_non_empty_item_stack(&stack, writer)?;
        writer.write_varint(ticks)
    }
}

struct TagIntersectionIngredientCodec(Id);
impl CustomIngredientCodec for TagIntersectionIngredientCodec {
    fn serializer_id(&self) -> &Id {
        &self.0
    }
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomIngredientValue> {
        let server_item = reader.read_varint()?;
        let local_item = ctx.translate_inbound(REGISTRY_ITEM, server_item)?;
        CustomIngredientValue::new(local_item.local_id.to_be_bytes().to_vec())
    }
    fn encode_outbound(
        &self,
        value: &CustomIngredientValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()> {
        let b = value.as_bytes();
        if b.len() != 4 {
            return Err(Error::Invalid("custom ingredient bytes"));
        }
        let local_id = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let server_id =
            ctx.translate_outbound(REGISTRY_ITEM, &lref("minecraft:iron_ingot", local_id))?;
        writer.write_varint(server_id)
    }
}

struct MechanicalCrafterMenuAdapter(Id);
impl CustomMenuDataAdapter for MechanicalCrafterMenuAdapter {
    fn menu_type_id(&self) -> &Id {
        &self.0
    }
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomMenuDataValue> {
        let server_block = reader.read_varint()?;
        let local_block = ctx.translate_inbound(REGISTRY_BLOCK, server_block)?;
        let grid_size = reader.read_u8()?;
        let mut out = local_block.local_id.to_be_bytes().to_vec();
        out.push(grid_size);
        CustomMenuDataValue::new(out)
    }
    fn encode_outbound(
        &self,
        value: &CustomMenuDataValue,
        writer: &mut ComponentWireWriter,
        ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()> {
        let b = value.as_bytes();
        if b.len() != 5 {
            return Err(Error::Invalid("custom menu data"));
        }
        let local_block_id = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let server_block = ctx.translate_outbound(
            REGISTRY_BLOCK,
            &lref("minecraft:oak_planks", local_block_id),
        )?;
        writer.write_varint(server_block)?;
        writer.write_u8(b[4])
    }
}

struct AirFlowParticleCodec(Id);
impl CustomParticleCodec for AirFlowParticleCodec {
    fn particle_type_id(&self) -> &Id {
        &self.0
    }
    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        _ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<CustomParticleValue> {
        let speed = reader.read_f32_finite()?;
        CustomParticleValue::new(speed.to_be_bytes().to_vec())
    }
    fn encode_outbound(
        &self,
        value: &CustomParticleValue,
        writer: &mut ComponentWireWriter,
        _ctx: &mut RecipesTagsCustomContext<'_, '_>,
    ) -> Result<()> {
        let b = value.as_bytes();
        if b.len() != 4 {
            return Err(Error::Invalid("custom particle data"));
        }
        writer.write_f32_finite(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

fn custom_codecs() -> RecipesTagsCustomCodecs {
    let mut c = RecipesTagsCustomCodecs::new();
    c.register_recipe(Box::new(MillingRecipeCodec(id("create:milling"))))
        .unwrap();
    c.register_ingredient(Box::new(TagIntersectionIngredientCodec(id(
        "neoforge:tag_intersection",
    ))))
    .unwrap();
    c.register_menu(Box::new(MechanicalCrafterMenuAdapter(id(
        "create:mechanical_crafter",
    ))))
    .unwrap();
    c.register_particle(Box::new(AirFlowParticleCodec(id("create:air_flow"))))
        .unwrap();
    c
}

#[test]
fn content_surface_audit_invariants_and_pre_finish_gate() {
    ContentSurfaceGate::verify_audit_invariants().expect("audit invariants hold");
    assert_eq!(core_step23_registries().len(), 11);
    assert_eq!(BUILTIN_RECIPE_SERIALIZERS.len(), 23);
    assert!(is_builtin_recipe_serializer("minecraft:crafting_shaped"));
    assert!(is_builtin_special_crafting_serializer(
        "minecraft:crafting_decorated_pot"
    ));
    assert!(!is_builtin_special_crafting_serializer(
        "minecraft:smelting"
    ));

    let mut gate = ContentSurfaceGate::new();

    // Implemented Steps 20-23 surface items pass before finish.
    let ok_reqs = vec![
        SurfaceRequirement::new(
            "minecraft:container_set_slot",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        )
        .unwrap(),
        SurfaceRequirement::new(
            "minecraft:level_chunk_with_light",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        )
        .unwrap(),
        SurfaceRequirement::new(
            "neoforge:advanced_add_entity",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::CustomPayload,
        )
        .unwrap(),
        SurfaceRequirement::new(
            "minecraft:update_tags",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        )
        .unwrap(),
        SurfaceRequirement::new(
            "minecraft:update_recipes",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        )
        .unwrap(),
        SurfaceRequirement::new(
            "minecraft:open_screen",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        )
        .unwrap(),
    ];
    gate.verify_before_finish(&ok_reqs)
        .expect("implemented Steps 20-23 items pass");

    // Step 24 resource & datapack surface items are now implemented and pass before finish.
    let step24_reqs = [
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
    ];
    for (id_str, phase, dir) in step24_reqs {
        let entry = ContentSurfaceGate::lookup(id_str, phase, dir, ContentSurfaceCategory::Packet)
            .expect("step 24 entry audited");
        assert_eq!(
            entry.disposition,
            ContentSurfaceDisposition::ImplementedInStep24,
            "unexpected disposition for {id_str}"
        );
        let req = vec![
            SurfaceRequirement::new(id_str, phase, dir, ContentSurfaceCategory::Packet).unwrap(),
        ];
        gate.verify_before_finish(&req)
            .expect("implemented Step 24 item passes");
    }
    assert_eq!(
        NEOFORGE_OPEN_SCREEN_CHANNEL,
        "neoforge:advanced_open_screen"
    );
    assert!(ContentSurfaceGate::lookup(
        NEOFORGE_OPEN_SCREEN_CHANNEL,
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::CustomPayload,
    )
    .is_some());

    // Explicitly rejected items fail closed and cannot be bypassed.
    for (rejected_id, phase, cat) in [
        (
            "minecraft:update_advancements",
            Phase::Play,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:commands",
            Phase::Play,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:level_event",
            Phase::Play,
            ContentSurfaceCategory::Packet,
        ),
        (
            "fabric:play_networking",
            Phase::Play,
            ContentSurfaceCategory::CustomPayload,
        ),
        (
            "voicechat:udp",
            Phase::Play,
            ContentSurfaceCategory::CustomPayload,
        ),
    ] {
        let req = vec![
            SurfaceRequirement::new(rejected_id, phase, PacketDirection::Inbound, cat).unwrap(),
        ];
        assert!(matches!(
            gate.verify_before_finish(&req),
            Err(Error::UnsupportedTask(_))
        ));
        assert!(matches!(
            gate.certify_custom(req[0].clone()),
            Err(Error::Invalid(_))
        ));
    }

    // Lookup confirms exact disposition.
    let adv = ContentSurfaceGate::lookup(
        "minecraft:update_advancements",
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::Packet,
    )
    .expect("audited");
    assert_eq!(
        adv.disposition,
        ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish
    );

    // Unaudited custom ID fails closed until explicitly certified.
    let custom_req = vec![SurfaceRequirement::new(
        "create:milling",
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::Serializer,
    )
    .unwrap()];
    assert!(matches!(
        gate.verify_before_finish(&custom_req),
        Err(Error::UnsupportedTask(_))
    ));
    gate.certify_custom(custom_req[0].clone()).unwrap();
    assert!(matches!(
        gate.certify_custom(custom_req[0].clone()),
        Err(Error::Duplicate(_))
    ));
    gate.verify_before_finish(&custom_req)
        .expect("certified custom surface passes");

    // Certifying create:milling as a Play Serializer must NOT waive a Configuration CustomPayload!
    let cross_phase_req = vec![SurfaceRequirement::new(
        "create:milling",
        Phase::Configuration,
        PacketDirection::Inbound,
        ContentSurfaceCategory::CustomPayload,
    )
    .unwrap()];
    assert!(matches!(
        gate.verify_before_finish(&cross_phase_req),
        Err(Error::UnsupportedTask(_))
    ));
}

#[test]
fn step19_transaction_lifecycle_commit_rebind_rotate_and_revoke() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 100);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        custom_codecs(),
    )
    .unwrap();

    // Active epoch 1 translates OpenScreenPacket cleanly.
    let open = OpenScreenPacket {
        container_id: 7,
        menu_type: lref("minecraft:crafting", 400),
        title: nbt_text("Crafting"),
    };
    let wire1 = rt_tx.encode_outbound_open_screen(&open).unwrap();
    let dec1 = rt_tx.decode_inbound_open_screen(&wire1).unwrap();
    assert_eq!(dec1, open);

    // Tear down epoch 1 cleanly, transfer single-owner consumers to host2 via into_consumers(),
    // and commit epoch 2 on a rotated lifetime with shifted server IDs.
    h.host.clear_epoch(1);
    assert!(rt_tx.encode_outbound_open_screen(&open).is_err());
    let next_lifetime = ContentLifetime::baseline(2, "step23-profile").unwrap();
    let consumers2 = h.host.into_consumers().expect("clean consumer handoff");
    let inv2 = SupportedContentInventory::new(
        next_lifetime.clone(),
        ContentTransactionLimits::default(),
        h.specs.clone(),
    )
    .unwrap();
    let mut host2 = ContentTransactionHost::new(inv2, consumers2).unwrap();
    let mut snaps2 = BTreeMap::new();
    for spec in &h.specs {
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(500 + (i as i32) * 3, e.id.clone());
        }
        snaps2.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let staged2 = host2.validate_content(2, &snaps2).unwrap();
    host2.commit_atomically(2, staged2).unwrap();

    // Stale epoch 1 translator now fails closed.
    assert!(rt_tx.encode_outbound_open_screen(&open).is_err());

    // Rebind to epoch 2 without reconstructing codecs.
    let item_tx2 = item_tx.rebind_epoch(2, next_lifetime.clone()).unwrap();
    let rt_tx2 = rt_tx
        .rebind_epoch(2, next_lifetime.clone(), &item_tx2, None)
        .unwrap();
    let wire2 = rt_tx2.encode_outbound_open_screen(&open).unwrap();
    assert_ne!(wire1, wire2, "shifted server IDs must change wire bytes");
    assert_eq!(rt_tx2.decode_inbound_open_screen(&wire2).unwrap(), open);

    // Snapshot rebind also works cleanly on epoch 2.
    let snap2 = host2.active_snapshot().unwrap();
    let item_snap2 = item_tx2
        .rebind_snapshot(2, next_lifetime.clone(), snap2)
        .unwrap();
    let rt_snap2 = rt_tx2
        .rebind_snapshot(2, next_lifetime, &item_snap2, None, snap2)
        .unwrap();
    assert_eq!(rt_snap2.decode_inbound_open_screen(&wire2).unwrap(), open);

    // Lifetime rotation immediately revokes published packet paths on host2.
    let rotated = ContentLifetime::baseline(3, "step23-profile").unwrap();
    host2.rotate_lifetime(rotated);
    assert!(rt_tx2.encode_outbound_open_screen(&open).is_err());
    assert!(rt_tx2.decode_inbound_open_screen(&wire2).is_err());
}

#[test]
fn endpoint_symmetry_and_epoch_mismatch_rejected() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 100);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();

    // Epoch 0 rejected.
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            0,
            h.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx,
            None,
            h.rt_handles.clone(),
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::Invalid(_))
    ));

    // Mismatched item_translator epoch rejected.
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            2,
            h.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx,
            None,
            h.rt_handles.clone(),
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::State(_))
    ));

    // Asymmetric endpoints (missing one outbound handle) rejected.
    let mut asymmetric = h.rt_handles.clone();
    asymmetric.pop();
    assert!(RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        asymmetric,
        RecipesTagsCustomCodecs::new(),
    )
    .is_err());

    // Missing required registry (e.g. minecraft:menu) rejected.
    let without_menu: Vec<_> = h
        .rt_handles
        .iter()
        .filter(|e| e.path().registry_id().unwrap().as_str() != REGISTRY_MENU)
        .cloned()
        .collect();
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            1,
            h.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx,
            None,
            without_menu,
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::Missing(_))
    ));
}

#[test]
fn update_tags_bidirectional_configuration_and_play_plus_tag_index() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 200);

    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    for phase in [Phase::Configuration, Phase::Play] {
        let pkt = UpdateTagsPacket {
            phase,
            registries: vec![
                TagRegistryEntries {
                    registry: id(REGISTRY_ITEM),
                    tags: vec![
                        TagEntry {
                            tag: id("minecraft:planks"),
                            entries: vec![lref("minecraft:oak_planks", 11)],
                        },
                        TagEntry {
                            tag: id("c:ingots/iron"),
                            entries: vec![lref("minecraft:iron_ingot", 13)],
                        },
                        TagEntry {
                            tag: id("minecraft:empty_tag"),
                            entries: vec![],
                        },
                    ],
                },
                TagRegistryEntries {
                    registry: id(REGISTRY_FLUID),
                    tags: vec![TagEntry {
                        tag: id("minecraft:water"),
                        entries: vec![lref("minecraft:water", 40)],
                    }],
                },
            ],
        };

        let wire = rt_tx.encode_outbound_update_tags(&pkt).unwrap();
        let decoded = rt_tx.decode_inbound_update_tags(phase, &wire).unwrap();
        assert_eq!(decoded, pkt);

        let index = TagIndex::from_packet(&decoded).unwrap();
        assert_eq!(index.tag_count(), 4);
        assert!(index.contains(&id(REGISTRY_ITEM), &id("minecraft:planks"), 11));
        assert!(!index.contains(&id(REGISTRY_ITEM), &id("minecraft:planks"), 13));
        assert!(index
            .tags_for(&id(REGISTRY_FLUID), 40)
            .contains(&id("minecraft:water")));
    }

    // Unbound registry with 0 tags STILL fails closed!
    let unbound_pkt = UpdateTagsPacket {
        phase: Phase::Configuration,
        registries: vec![TagRegistryEntries {
            registry: id("minecraft:painting_variant"),
            tags: vec![],
        }],
    };
    assert!(matches!(
        rt_tx.encode_outbound_update_tags(&unbound_pkt),
        Err(Error::Missing(_))
    ));

    // Duplicate tag registry rejected.
    let dup_reg = UpdateTagsPacket {
        phase: Phase::Play,
        registries: vec![
            TagRegistryEntries {
                registry: id(REGISTRY_FLUID),
                tags: vec![],
            },
            TagRegistryEntries {
                registry: id(REGISTRY_FLUID),
                tags: vec![],
            },
        ],
    };
    assert!(matches!(
        rt_tx.encode_outbound_update_tags(&dup_reg),
        Err(Error::Duplicate(_))
    ));

    // Duplicate entry inside a tag rejected.
    let dup_member = UpdateTagsPacket {
        phase: Phase::Play,
        registries: vec![TagRegistryEntries {
            registry: id(REGISTRY_FLUID),
            tags: vec![TagEntry {
                tag: id("minecraft:water"),
                entries: vec![lref("minecraft:water", 40), lref("minecraft:water", 40)],
            }],
        }],
    };
    assert!(matches!(
        rt_tx.encode_outbound_update_tags(&dup_member),
        Err(Error::Duplicate(_))
    ));

    // Trailing byte on inbound wire rejected.
    let mut bad_wire = rt_tx
        .encode_outbound_update_tags(&UpdateTagsPacket {
            phase: Phase::Play,
            registries: vec![],
        })
        .unwrap();
    bad_wire.push(0x00);
    assert!(matches!(
        rt_tx.decode_inbound_update_tags(Phase::Play, &bad_wire),
        Err(Error::Trailing)
    ));
}

#[test]
fn update_recipes_all_builtin_serializers_round_trip() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 300);
    let snap = h.host.active_snapshot().unwrap();

    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let planks = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:oak_planks", 11),
        patch: DataComponentPatch::default(),
    };
    let stick = NonEmptyItemStack {
        count: 4,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch::default(),
    };
    let ingot = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:iron_ingot", 13),
        patch: DataComponentPatch::default(),
    };
    let sword = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:diamond_sword", 14),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: lref("minecraft:damage", 20),
                value: DataComponentValue::Damage(5),
            }],
            removed: vec![],
        },
    };

    let ser_ref = |name: &str| {
        let idx = BUILTIN_RECIPE_SERIALIZERS
            .iter()
            .position(|s| *s == name)
            .unwrap();
        lref(name, 100 + idx as u32)
    };

    let mut recipes = vec![
        RecipeHolder {
            id: id("minecraft:stick"),
            serializer: ser_ref("minecraft:crafting_shaped"),
            body: RecipeBody::CraftingShaped {
                group: "sticks".into(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 2,
                ingredients: vec![
                    Ingredient::Vanilla(vec![planks.clone()]),
                    Ingredient::Vanilla(vec![]), // Empty grid cell
                ],
                result: stick.clone(),
                show_notification: true,
            },
        },
        RecipeHolder {
            id: id("minecraft:shapeless_demo"),
            serializer: ser_ref("minecraft:crafting_shapeless"),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Equipment,
                ingredients: vec![Ingredient::Vanilla(vec![ingot.clone(), planks.clone()])],
                result: sword.clone(),
            },
        },
        RecipeHolder {
            id: id("minecraft:smelt_iron"),
            serializer: ser_ref("minecraft:smelting"),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: "iron".into(),
                category: CookingBookCategory::Misc,
                ingredient: Ingredient::Vanilla(vec![planks.clone()]),
                result: ingot.clone(),
                experience_bits: 0.7f32.to_bits(),
                cooking_time: 200,
            },
        },
        RecipeHolder {
            id: id("minecraft:blast_iron"),
            serializer: ser_ref("minecraft:blasting"),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Blasting,
                group: String::new(),
                category: CookingBookCategory::Blocks,
                ingredient: Ingredient::Vanilla(vec![planks.clone()]),
                result: ingot.clone(),
                experience_bits: 0.7f32.to_bits(),
                cooking_time: 100,
            },
        },
        RecipeHolder {
            id: id("minecraft:smoke_demo"),
            serializer: ser_ref("minecraft:smoking"),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smoking,
                group: String::new(),
                category: CookingBookCategory::Food,
                ingredient: Ingredient::Vanilla(vec![planks.clone()]),
                result: stick.clone(),
                experience_bits: 0.35f32.to_bits(),
                cooking_time: 100,
            },
        },
        RecipeHolder {
            id: id("minecraft:campfire_demo"),
            serializer: ser_ref("minecraft:campfire_cooking"),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::CampfireCooking,
                group: String::new(),
                category: CookingBookCategory::Food,
                ingredient: Ingredient::Vanilla(vec![planks.clone()]),
                result: stick.clone(),
                experience_bits: 0.0f32.to_bits(),
                cooking_time: 600,
            },
        },
        RecipeHolder {
            id: id("minecraft:stonecut_demo"),
            serializer: ser_ref("minecraft:stonecutting"),
            body: RecipeBody::Stonecutting {
                group: String::new(),
                ingredient: Ingredient::Vanilla(vec![planks.clone()]),
                result: stick.clone(),
            },
        },
        RecipeHolder {
            id: id("minecraft:smith_transform_demo"),
            serializer: ser_ref("minecraft:smithing_transform"),
            body: RecipeBody::SmithingTransform {
                template: Ingredient::Vanilla(vec![planks.clone()]),
                base: Ingredient::Vanilla(vec![sword.clone()]),
                addition: Ingredient::Vanilla(vec![ingot.clone()]),
                result: sword.clone(),
            },
        },
        RecipeHolder {
            id: id("minecraft:smith_trim_demo"),
            serializer: ser_ref("minecraft:smithing_trim"),
            body: RecipeBody::SmithingTrim {
                template: Ingredient::Vanilla(vec![planks.clone()]),
                base: Ingredient::Vanilla(vec![sword.clone()]),
                addition: Ingredient::Vanilla(vec![ingot.clone()]),
            },
        },
    ];

    // Add all 14 special crafting serializers
    for (i, ser) in BUILTIN_RECIPE_SERIALIZERS
        .iter()
        .filter(|s| is_builtin_special_crafting_serializer(s))
        .enumerate()
    {
        recipes.push(RecipeHolder {
            id: id(&format!("minecraft:special_{i}")),
            serializer: ser_ref(ser),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Misc,
            },
        });
    }

    let pkt = UpdateRecipesPacket::new(recipes);
    let wire = rt_tx.encode_outbound_update_recipes(&pkt).unwrap();
    let decoded = rt_tx.decode_inbound_update_recipes(&wire).unwrap();
    assert_eq!(decoded, pkt);
    assert_eq!(decoded.recipes.len(), 23);
}

#[test]
fn update_recipes_custom_recipe_serializer_and_neoforge_custom_ingredient() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 400);
    let snap = h.host.active_snapshot().unwrap();

    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        custom_codecs(),
    )
    .unwrap();

    // Custom NeoForge ingredient inside a shaped recipe + custom Create milling recipe
    let mut milling_bytes = Vec::new();
    milling_bytes.extend_from_slice(&16u32.to_be_bytes()); // create:cogwheel local_id
    milling_bytes.extend_from_slice(&120i32.to_be_bytes()); // 120 ticks
    milling_bytes.push(1u8); // 1 vanilla ingredient item

    let pkt = UpdateRecipesPacket::new(vec![
        RecipeHolder {
            id: id("create:cogwheel_custom_ing"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: "create".into(),
                category: CraftingBookCategory::Redstone,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Custom {
                    serializer: lref("neoforge:tag_intersection", 300),
                    payload: CustomIngredientValue::new(13u32.to_be_bytes().to_vec()).unwrap(),
                }],
                result: NonEmptyItemStack {
                    count: 2,
                    item: lref("create:cogwheel", 16),
                    patch: DataComponentPatch::default(),
                },
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("create:mill_cogwheel"),
            serializer: lref("create:milling", 200),
            body: RecipeBody::Custom(CustomRecipeValue::new(milling_bytes).unwrap()),
        },
    ]);

    let wire = rt_tx.encode_outbound_update_recipes(&pkt).unwrap();
    let decoded = rt_tx.decode_inbound_update_recipes(&wire).unwrap();
    assert_eq!(decoded, pkt);

    // Unregistered custom recipe serializer fails closed!
    let unreg_recipe = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("unregistered:r1"),
        serializer: lref("unregistered:mystery_recipe", 201),
        body: RecipeBody::Custom(CustomRecipeValue::new(vec![1, 2, 3]).unwrap()),
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&unreg_recipe),
        Err(Error::UnsupportedTask(_))
    ));

    // Unregistered custom ingredient serializer fails closed!
    let unreg_ing = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("unregistered:r2"),
        serializer: lref("minecraft:crafting_shapeless", 101),
        body: RecipeBody::CraftingShapeless {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            ingredients: vec![Ingredient::Custom {
                serializer: lref("unregistered:bad_ingredient", 301),
                payload: CustomIngredientValue::new(vec![0]).unwrap(),
            }],
            result: NonEmptyItemStack {
                count: 1,
                item: lref("minecraft:stick", 12),
                patch: DataComponentPatch::default(),
            },
        },
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&unreg_ing),
        Err(Error::UnsupportedTask(_))
    ));

    // Shadowing a built-in minecraft serializer fails closed!
    let mut bad_codecs = RecipesTagsCustomCodecs::new();
    assert!(matches!(
        bad_codecs.register_recipe(Box::new(MillingRecipeCodec(id("minecraft:smelting")))),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn update_recipes_malformed_and_semantic_rejections() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 100);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let stick = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch::default(),
    };

    // Shaped grid mismatch (2x2 with 3 ingredients)
    let bad_grid = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:bad_grid"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 2,
            height: 2,
            ingredients: vec![Ingredient::Vanilla(vec![]); 3],
            result: stick.clone(),
            show_notification: true,
        },
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&bad_grid),
        Err(Error::Invalid(_))
    ));

    // Negative cooking experience rejected.
    let neg_exp = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:neg_exp"),
        serializer: lref("minecraft:smelting", 116),
        body: RecipeBody::Cooking {
            kind: CookingRecipeKind::Smelting,
            group: String::new(),
            category: CookingBookCategory::Misc,
            ingredient: Ingredient::Vanilla(vec![stick.clone()]),
            result: stick.clone(),
            experience_bits: (-1.0f32).to_bits(),
            cooking_time: 100,
        },
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&neg_exp),
        Err(Error::Invalid(_))
    ));

    // Negative cooking time rejected.
    let neg_time = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:neg_time"),
        serializer: lref("minecraft:smelting", 116),
        body: RecipeBody::Cooking {
            kind: CookingRecipeKind::Smelting,
            group: String::new(),
            category: CookingBookCategory::Misc,
            ingredient: Ingredient::Vanilla(vec![stick.clone()]),
            result: stick,
            experience_bits: 0.5f32.to_bits(),
            cooking_time: -5,
        },
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&neg_time),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn recipe_index_ghost_place_seen_and_recipe_book_packets() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 100);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let recipes_pkt = UpdateRecipesPacket::new(vec![
        RecipeHolder {
            id: id("minecraft:r_one"),
            serializer: lref("minecraft:crafting_special_armordye", 102),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Equipment,
            },
        },
        RecipeHolder {
            id: id("minecraft:r_two"),
            serializer: lref("minecraft:crafting_decorated_pot", 115),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Misc,
            },
        },
    ]);
    let index = rt_tx.build_local_recipe_index(&recipes_pkt).unwrap();
    assert_eq!(index.len(), 2);
    assert!(!index.is_empty());
    assert!(index.contains(&id("minecraft:r_one")));
    assert_eq!(
        index.serializer_of(&id("minecraft:r_two")).unwrap().id,
        id("minecraft:crafting_decorated_pot")
    );

    // PlaceGhostRecipe
    let ghost = PlaceGhostRecipePacket {
        container_id: 2,
        recipe_id: id("minecraft:r_one"),
    };
    let gw = rt_tx
        .encode_outbound_place_ghost_recipe(&ghost, &index)
        .unwrap();
    assert_eq!(
        rt_tx
            .decode_inbound_place_ghost_recipe(&gw, &index)
            .unwrap(),
        ghost
    );

    // PlaceRecipe
    let place = PlaceRecipePacket {
        container_id: 2,
        recipe_id: id("minecraft:r_two"),
        shift_down: true,
    };
    let pw = rt_tx.encode_outbound_place_recipe(&place, &index).unwrap();
    assert_eq!(
        rt_tx.decode_inbound_place_recipe(&pw, &index).unwrap(),
        place
    );

    // RecipeBookSeenRecipe
    let seen = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:r_one"),
    };
    let sw = rt_tx
        .encode_outbound_recipe_book_seen(&seen, &index)
        .unwrap();
    assert_eq!(
        rt_tx.decode_inbound_recipe_book_seen(&sw, &index).unwrap(),
        seen
    );

    // Unknown recipe fails closed
    let bad_place = PlaceRecipePacket {
        container_id: 2,
        recipe_id: id("minecraft:not_synced"),
        shift_down: false,
    };
    assert!(matches!(
        rt_tx.encode_outbound_place_recipe(&bad_place, &index),
        Err(Error::Missing(_))
    ));

    // RecipeBookUpdatePacket (Init, Add, Remove)
    let settings = RecipeBookSettings {
        crafting: RecipeBookCategoryState {
            open: true,
            filtering: false,
        },
        furnace: RecipeBookCategoryState {
            open: false,
            filtering: true,
        },
        blast_furnace: RecipeBookCategoryState::default(),
        smoker: RecipeBookCategoryState {
            open: true,
            filtering: true,
        },
    };
    for pkt in [
        RecipeBookUpdatePacket::Init {
            settings,
            recipes: vec![id("minecraft:r_one"), id("minecraft:r_two")],
            to_highlight: vec![id("minecraft:r_two")],
        },
        RecipeBookUpdatePacket::Add {
            settings,
            recipes: vec![id("minecraft:r_one")],
        },
        RecipeBookUpdatePacket::Remove {
            settings,
            recipes: vec![id("minecraft:r_two")],
        },
    ] {
        let w = rt_tx
            .encode_outbound_recipe_book_update(&pkt, &index)
            .unwrap();
        assert_eq!(
            rt_tx.decode_inbound_recipe_book_update(&w, &index).unwrap(),
            pkt
        );
    }

    // Duplicate recipe in RecipeBookUpdatePacket rejected
    let dup_book = RecipeBookUpdatePacket::Add {
        settings,
        recipes: vec![id("minecraft:r_one"), id("minecraft:r_one")],
    };
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_update(&dup_book, &index),
        Err(Error::Duplicate(_))
    ));
}

#[test]
fn open_screen_extended_open_screen_and_menu_controls() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 150);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        custom_codecs(),
    )
    .unwrap();

    // Standard OpenScreenPacket
    let open = OpenScreenPacket {
        container_id: 5,
        menu_type: lref("minecraft:merchant", 401),
        title: nbt_text("Villager"),
    };
    let wire = rt_tx.encode_outbound_open_screen(&open).unwrap();
    assert_eq!(rt_tx.decode_inbound_open_screen(&wire).unwrap(), open);

    // Invalid non-text-component NBT title rejected
    let bad_open = OpenScreenPacket {
        container_id: 5,
        menu_type: lref("minecraft:merchant", 401),
        title: ItemNbt::Int(42),
    };
    assert!(rt_tx.encode_outbound_open_screen(&bad_open).is_err());

    // NeoForge ExtendedOpenScreenPacket with registered adapter
    let mut extra = 2u32.to_be_bytes().to_vec(); // minecraft:oak_planks local_id = 2
    extra.push(3u8); // 3x3 crafter
    let ext = ExtendedOpenScreenPacket {
        container_id: 9,
        menu_type: lref("create:mechanical_crafter", 402),
        title: nbt_text("Mechanical Crafter"),
        extra_data: CustomMenuDataValue::new(extra).unwrap(),
    };
    let ext_wire = rt_tx.encode_outbound_extended_open_screen(&ext).unwrap();
    // Independent wire fixture for NeoForge 21.1.248 AdvancedOpenScreenPayload:
    // VarInt(container_id=9) | VarInt(menu_server_id=150) | NBT_String("Mechanical Crafter")
    // | VarInt(extra_len=3) | VarInt(oak_planks server_id=153) | u8(grid=3)
    let mut expected_ext_wire = Vec::new();
    expected_ext_wire.push(9u8); // container_id = 9
    expected_ext_wire.extend_from_slice(&[0x96, 0x01]); // VarInt(150)
    expected_ext_wire.push(8u8); // TAG_String
    expected_ext_wire.extend_from_slice(&(18u16).to_be_bytes());
    expected_ext_wire.extend_from_slice(b"Mechanical Crafter");
    expected_ext_wire.push(3u8); // VarInt(extra_bytes.len() = 3)
    expected_ext_wire.extend_from_slice(&[0x99, 0x01]); // VarInt(153)
    expected_ext_wire.push(3u8); // grid_size = 3
    assert_eq!(ext_wire, expected_ext_wire);
    assert_eq!(
        rt_tx
            .decode_inbound_extended_open_screen(&ext_wire)
            .unwrap(),
        ext
    );
    // Truncated length-prefixed extra data fails closed
    let mut truncated_ext = ext_wire.clone();
    truncated_ext.pop();
    assert!(rt_tx
        .decode_inbound_extended_open_screen(&truncated_ext)
        .is_err());
    // Trailing extra bytes inside the declared length slice fail closed
    let mut trailing_ext = expected_ext_wire.clone();
    let len_idx = trailing_ext.len() - 4;
    trailing_ext[len_idx] = 4; // declare 4 bytes instead of 3
    trailing_ext.push(0x99);
    assert!(rt_tx
        .decode_inbound_extended_open_screen(&trailing_ext)
        .is_err());

    // Unregistered extended menu fails closed
    let unreg_ext = ExtendedOpenScreenPacket {
        container_id: 9,
        menu_type: lref("unregistered:mystery_menu", 403),
        title: nbt_text("Mystery"),
        extra_data: CustomMenuDataValue::new(vec![1]).unwrap(),
    };
    assert!(matches!(
        rt_tx.encode_outbound_extended_open_screen(&unreg_ext),
        Err(Error::UnsupportedTask(_))
    ));

    // Menu controls (including multi-byte VarInt button_id = 128 -> [0x05, 0x80, 0x01])
    let btn = ContainerButtonClickPacket {
        container_id: 5,
        button_id: 128,
    };
    let bw = rt_tx.encode_outbound_container_button_click(&btn).unwrap();
    assert_eq!(bw, vec![0x05, 0x80, 0x01]);
    assert_eq!(
        rt_tx.decode_inbound_container_button_click(&bw).unwrap(),
        btn
    );

    let data = ContainerSetDataPacket {
        container_id: 5,
        property: 1,
        value: 200,
    };
    let dw = rt_tx.encode_outbound_container_set_data(&data).unwrap();
    assert_eq!(rt_tx.decode_inbound_container_set_data(&dw).unwrap(), data);

    let close = ContainerClosePacket { container_id: 5 };
    let cw = rt_tx.encode_outbound_container_close(&close).unwrap();
    assert_eq!(rt_tx.decode_inbound_container_close(&cw).unwrap(), close);
}

#[test]
fn merchant_offers_with_item_cost_data_component_predicate() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 250);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt = MerchantOffersPacket {
        container_id: 3,
        offers: vec![
            MerchantOffer {
                base_cost_a: ItemCost {
                    item: lref("minecraft:emerald", 15),
                    count: 12,
                    components: vec![],
                },
                result: NonEmptyItemStack {
                    count: 1,
                    item: lref("minecraft:diamond_sword", 14),
                    patch: DataComponentPatch {
                        added: vec![DataComponentEntry {
                            component_type: lref("minecraft:custom_name", 21),
                            value: DataComponentValue::CustomName(nbt_text("Blade")),
                        }],
                        removed: vec![],
                    },
                },
                cost_b: Some(ItemCost {
                    item: lref("minecraft:diamond_sword", 14),
                    count: 1,
                    components: vec![DataComponentEntry {
                        component_type: lref("minecraft:damage", 20),
                        value: DataComponentValue::Damage(0),
                    }],
                }),
                out_of_stock: false,
                uses: 1,
                max_uses: 16,
                xp: 5,
                special_price_diff: -2,
                price_multiplier_bits: 0.05f32.to_bits(),
                demand: 0,
            },
            MerchantOffer {
                base_cost_a: ItemCost {
                    item: lref("minecraft:iron_ingot", 13),
                    count: 4,
                    components: vec![],
                },
                result: NonEmptyItemStack {
                    count: 1,
                    item: lref("minecraft:emerald", 15),
                    patch: DataComponentPatch::default(),
                },
                cost_b: None,
                out_of_stock: true,
                uses: 12,
                max_uses: 12,
                xp: 2,
                special_price_diff: 0,
                price_multiplier_bits: 0.2f32.to_bits(),
                demand: 4,
            },
        ],
        villager_level: 3,
        villager_xp: 120,
        show_progress: true,
        can_restock: true,
    };

    let wire = rt_tx.encode_outbound_merchant_offers(&pkt).unwrap();
    let decoded = rt_tx.decode_inbound_merchant_offers(&wire).unwrap();
    assert_eq!(decoded, pkt);

    // minecraft:air in ItemCost rejected
    let mut bad_air = pkt.clone();
    bad_air.offers[0].base_cost_a.item = lref("minecraft:air", 10);
    assert!(matches!(
        rt_tx.encode_outbound_merchant_offers(&bad_air),
        Err(Error::Invalid(_))
    ));

    // Persistent-only component in ItemCost predicate rejected by default
    let mut bad_persistent = pkt;
    bad_persistent.offers[0].base_cost_a.components = vec![DataComponentEntry {
        component_type: lref("minecraft:lock", 22),
        value: DataComponentValue::Lock(ItemNbtString::from_utf8("key").unwrap()),
    }];
    assert!(matches!(
        rt_tx.encode_outbound_merchant_offers(&bad_persistent),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn sound_mob_effect_and_update_attributes_round_trip_and_rejections() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 350);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // SoundPacket (registry reference + inline)
    let sound_ref = SoundPacket {
        sound: HolderOrInline::Reference(lref("create:cog_turn", 501)),
        source: SoundSource::Blocks,
        x: 80,
        y: 512,
        z: -40,
        volume_bits: 1.0f32.to_bits(),
        pitch_bits: 1.25f32.to_bits(),
        seed: 987654321,
    };
    let w_ref = rt_tx.encode_outbound_sound(&sound_ref).unwrap();
    assert_eq!(rt_tx.decode_inbound_sound(&w_ref).unwrap(), sound_ref);

    let sound_inline = SoundPacket {
        sound: HolderOrInline::Inline(InlineSoundEvent {
            location: id("create:custom_whistle"),
            fixed_range_bits: Some(32.0f32.to_bits()),
        }),
        source: SoundSource::Ambient,
        x: 0,
        y: 64,
        z: 0,
        volume_bits: 0.5f32.to_bits(),
        pitch_bits: 0.8f32.to_bits(),
        seed: -1,
    };
    let w_in = rt_tx.encode_outbound_sound(&sound_inline).unwrap();
    assert_eq!(rt_tx.decode_inbound_sound(&w_in).unwrap(), sound_inline);

    // Negative volume rejected
    let mut bad_sound = sound_ref;
    bad_sound.volume_bits = (-0.1f32).to_bits();
    assert!(matches!(
        rt_tx.encode_outbound_sound(&bad_sound),
        Err(Error::Invalid(_))
    ));

    // Mob effects
    let eff = UpdateMobEffectPacket {
        entity_id: 42,
        effect: lref("minecraft:haste", 601),
        amplifier: 1,
        duration: 600,
        flags: 0x06,
    };
    let ew = rt_tx.encode_outbound_update_mob_effect(&eff).unwrap();
    assert_eq!(rt_tx.decode_inbound_update_mob_effect(&ew).unwrap(), eff);

    let rem = RemoveMobEffectPacket {
        entity_id: 42,
        effect: lref("minecraft:speed", 600),
    };
    let rw = rt_tx.encode_outbound_remove_mob_effect(&rem).unwrap();
    assert_eq!(rt_tx.decode_inbound_remove_mob_effect(&rw).unwrap(), rem);

    // Attributes
    let attrs = UpdateAttributesPacket {
        entity_id: 42,
        attributes: vec![
            AttributeSnapshot {
                attribute: lref("minecraft:generic.max_health", 700),
                base_bits: 20.0f64.to_bits(),
                modifiers: vec![
                    AttributeModifierSnapshot {
                        id: id("minecraft:armor.chest"),
                        amount_bits: 4.0f64.to_bits(),
                        operation: AttributeOperation::AddValue,
                    },
                    AttributeModifierSnapshot {
                        id: id("create:boost"),
                        amount_bits: 0.25f64.to_bits(),
                        operation: AttributeOperation::AddMultipliedTotal,
                    },
                ],
            },
            AttributeSnapshot {
                attribute: lref("minecraft:generic.attack_damage", 701),
                base_bits: 1.0f64.to_bits(),
                modifiers: vec![],
            },
        ],
    };
    let aw = rt_tx.encode_outbound_update_attributes(&attrs).unwrap();
    assert_eq!(rt_tx.decode_inbound_update_attributes(&aw).unwrap(), attrs);

    // Duplicate attribute rejected
    let dup_attr = UpdateAttributesPacket {
        entity_id: 42,
        attributes: vec![attrs.attributes[0].clone(), attrs.attributes[0].clone()],
    };
    assert!(matches!(
        rt_tx.encode_outbound_update_attributes(&dup_attr),
        Err(Error::Duplicate(_))
    ));
}

#[test]
fn level_particles_simple_block_state_item_dust_and_custom() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 10);
    let snap = h.host.active_snapshot().unwrap();
    let block_table = snap.table(&id(REGISTRY_BLOCK)).unwrap();
    let bs_table = BlockStateTable::from_published(
        block_table,
        &h.block_catalog,
        &ServerStateLayout::ContiguousByServerBlockId,
    )
    .unwrap();

    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        Some(&bs_table),
        snap,
        custom_codecs(),
    )
    .unwrap();

    let base = |particle: ParticleOptions| LevelParticlesPacket {
        override_limiter: true,
        x_bits: 10.5f64.to_bits(),
        y_bits: 64.0f64.to_bits(),
        z_bits: (-3.25f64).to_bits(),
        x_dist_bits: 0.1f32.to_bits(),
        y_dist_bits: 0.2f32.to_bits(),
        z_dist_bits: 0.3f32.to_bits(),
        max_speed_bits: 0.05f32.to_bits(),
        count: 8,
        particle,
    };

    // 1. Simple
    let p_simple = base(ParticleOptions::Simple {
        particle_type: lref("minecraft:flame", 800),
    });
    let w1 = rt_tx.encode_outbound_level_particles(&p_simple).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w1).unwrap(), p_simple);

    // 2. BlockState (local_state_id 11 = minecraft:stone[variant=rough], translated through BlockStateTable!)
    let p_block = base(ParticleOptions::BlockState {
        particle_type: lref("minecraft:block", 801),
        local_block_state_id: 11,
    });
    let w2 = rt_tx.encode_outbound_level_particles(&p_block).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w2).unwrap(), p_block);

    // 3. ItemStack
    let p_item = base(ParticleOptions::ItemStack {
        particle_type: lref("minecraft:item", 802),
        item: NonEmptyItemStack {
            count: 1,
            item: lref("create:cogwheel", 16),
            patch: DataComponentPatch::default(),
        },
    });
    let w3 = rt_tx.encode_outbound_level_particles(&p_item).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w3).unwrap(), p_item);

    // 4. Dust
    let p_dust = base(ParticleOptions::Dust {
        particle_type: lref("minecraft:dust", 803),
        r_bits: 1.0f32.to_bits(),
        g_bits: 0.2f32.to_bits(),
        b_bits: 0.0f32.to_bits(),
        scale_bits: 1.5f32.to_bits(),
    });
    let w4 = rt_tx.encode_outbound_level_particles(&p_dust).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w4).unwrap(), p_dust);

    // 4b. Color (`minecraft:entity_effect`, 4-byte ARGB i32)
    let p_color = base(ParticleOptions::Color {
        particle_type: lref("minecraft:entity_effect", 807),
        argb: 0x80_38_5D_C6_u32 as i32,
    });
    let w4b = rt_tx.encode_outbound_level_particles(&p_color).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w4b).unwrap(), p_color);
    let wrong_color = base(ParticleOptions::Color {
        particle_type: lref("minecraft:flame", 800),
        argb: -1,
    });
    assert!(matches!(
        rt_tx.encode_outbound_level_particles(&wrong_color),
        Err(Error::Invalid(_))
    ));

    // 5. Custom modded particle
    let p_custom = base(ParticleOptions::Custom {
        particle_type: lref("create:air_flow", 805),
        payload: CustomParticleValue::new(2.5f32.to_be_bytes().to_vec()).unwrap(),
    });
    let w5 = rt_tx.encode_outbound_level_particles(&p_custom).unwrap();
    assert_eq!(rt_tx.decode_inbound_level_particles(&w5).unwrap(), p_custom);

    // Unregistered complex built-in (minecraft:vibration) fails closed
    let p_vib = base(ParticleOptions::Custom {
        particle_type: lref("minecraft:vibration", 804),
        payload: CustomParticleValue::new(vec![1]).unwrap(),
    });
    assert!(matches!(
        rt_tx.encode_outbound_level_particles(&p_vib),
        Err(Error::UnsupportedTask(_))
    ));

    // Unregistered modded particle fails closed
    let p_unreg = base(ParticleOptions::Simple {
        particle_type: lref("unregistered:sparkle", 806),
    });
    assert!(matches!(
        rt_tx.encode_outbound_level_particles(&p_unreg),
        Err(Error::Invalid(_))
    ));

    // BlockState particle without bound BlockStateTable fails closed
    let rt_no_blocks = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        custom_codecs(),
    )
    .unwrap();
    assert!(matches!(
        rt_no_blocks.encode_outbound_level_particles(&p_block),
        Err(Error::Missing(_))
    ));
}

#[test]
fn award_stats_dispatch_across_all_sub_registries() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 50);
    let snap = h.host.active_snapshot().unwrap();
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt = AwardStatsPacket {
        stats: vec![
            StatEntry {
                stat_type: lref("minecraft:mined", 900),
                stat_value: lref("minecraft:stone", 1),
                value: 128,
            },
            StatEntry {
                stat_type: lref("minecraft:crafted", 901),
                stat_value: lref("create:cogwheel", 16),
                value: 16,
            },
            StatEntry {
                stat_type: lref("minecraft:killed", 902),
                stat_value: lref("minecraft:zombie", 30),
                value: 9,
            },
            StatEntry {
                stat_type: lref("minecraft:custom", 903),
                stat_value: lref("minecraft:jump", 950),
                value: 420,
            },
        ],
    };
    let wire = rt_tx.encode_outbound_award_stats(&pkt).unwrap();
    assert_eq!(rt_tx.decode_inbound_award_stats(&wire).unwrap(), pkt);

    // Unsupported stat_type fails closed
    let bad_stat = AwardStatsPacket {
        stats: vec![StatEntry {
            stat_type: lref("unregistered:mod_stat", 904),
            stat_value: lref("minecraft:jump", 950),
            value: 1,
        }],
    };
    assert!(matches!(
        rt_tx.encode_outbound_award_stats(&bad_stat),
        Err(Error::UnsupportedTask(_))
    ));

    // Duplicate (stat_type, stat_value) rejected
    let dup_stat = AwardStatsPacket {
        stats: vec![pkt.stats[0].clone(), pkt.stats[0].clone()],
    };
    assert!(matches!(
        rt_tx.encode_outbound_award_stats(&dup_stat),
        Err(Error::Duplicate(_))
    ));
}

#[test]
fn limits_validation_and_production_finish_gates_unchanged() {
    RecipesTagsLimits::default().validate().unwrap();

    let zero_lim = RecipesTagsLimits {
        max_recipes: 0,
        ..Default::default()
    };
    assert!(matches!(zero_lim.validate(), Err(Error::Invalid(_))));

    let over_lim = RecipesTagsLimits {
        max_packet_bytes: MAX_RECIPES_TAGS_PACKET_BYTES + 1,
        ..Default::default()
    };
    assert!(matches!(over_lim.validate(), Err(Error::Limit(_))));

    // Production finish refusal remains completely unchanged.
    let mut loader = Loader::new(MINECRAFT, PROTOCOL, NEOFORGE, vec![]).unwrap();
    assert!(loader.finish_configuration().is_err());
}

#[test]
fn zero_tag_update_tags_enforces_active_epoch_and_fails_when_uncommitted_or_revoked() {
    let mut h = build_harness(1);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // Zero-tag registry entry for a bound registry (`minecraft:item`)
    let zero_tag_pkt = UpdateTagsPacket {
        phase: Phase::Configuration,
        registries: vec![TagRegistryEntries {
            registry: id(REGISTRY_ITEM),
            tags: vec![],
        }],
    };
    // Wire bytes: count=1, id="minecraft:item", tag_count=0
    let mut zero_tag_wire = vec![1u8];
    zero_tag_wire.push(REGISTRY_ITEM.len() as u8);
    zero_tag_wire.extend_from_slice(REGISTRY_ITEM.as_bytes());
    zero_tag_wire.push(0u8);

    // Before commit: MUST fail closed!
    assert!(matches!(
        rt_tx.encode_outbound_update_tags(&zero_tag_pkt),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_update_tags(Phase::Configuration, &zero_tag_wire),
        Err(Error::State(_))
    ));

    // After commit: zero-tag registry succeeds!
    commit_epoch(&mut h, 1, 0);
    let encoded = rt_tx.encode_outbound_update_tags(&zero_tag_pkt).unwrap();
    assert_eq!(encoded, zero_tag_wire);
    assert_eq!(
        rt_tx
            .decode_inbound_update_tags(Phase::Configuration, &encoded)
            .unwrap(),
        zero_tag_pkt
    );

    // After revocation: MUST fail closed again!
    h.host.revoke_epoch(1);
    assert!(matches!(
        rt_tx.encode_outbound_update_tags(&zero_tag_pkt),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_update_tags(Phase::Configuration, &zero_tag_wire),
        Err(Error::State(_))
    ));
}

#[test]
fn recipe_index_rejects_stale_rebind_replacement_and_revocation() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:recipe_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let idx_a = rt_tx.build_local_recipe_index(&pkt_a).unwrap();
    let place_a = PlaceRecipePacket {
        container_id: 1,
        recipe_id: id("minecraft:recipe_a"),
        shift_down: false,
    };
    let ghost_a = PlaceGhostRecipePacket {
        container_id: 1,
        recipe_id: id("minecraft:recipe_a"),
    };
    let seen_a = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:recipe_a"),
    };
    let rb_a = RecipeBookUpdatePacket::Add {
        settings: RecipeBookSettings::default(),
        recipes: vec![id("minecraft:recipe_a")],
    };

    // Valid under active idx_a
    let place_wire = rt_tx
        .encode_outbound_place_recipe(&place_a, &idx_a)
        .unwrap();
    let ghost_wire = rt_tx
        .encode_outbound_place_ghost_recipe(&ghost_a, &idx_a)
        .unwrap();
    let seen_wire = rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .unwrap();
    let rb_wire = rt_tx
        .encode_outbound_recipe_book_update(&rb_a, &idx_a)
        .unwrap();

    // Decoding a new UpdateRecipesPacket invalidates idx_a immediately
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:recipe_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b_wire = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();
    let decoded_b = rt_tx.decode_inbound_update_recipes(&pkt_b_wire).unwrap();
    assert_eq!(decoded_b, pkt_b);

    // Stale idx_a is rejected on ALL follow-up recipe codecs
    assert!(matches!(
        rt_tx.encode_outbound_place_recipe(&place_a, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_place_recipe(&place_wire, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.encode_outbound_place_ghost_recipe(&ghost_a, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_place_ghost_recipe(&ghost_wire, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen_a, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_recipe_book_seen(&seen_wire, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_update(&rb_a, &idx_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_recipe_book_update(&rb_wire, &idx_a),
        Err(Error::State(_))
    ));

    // Building idx_b works for recipe_b, then rebinding to epoch 2 invalidates idx_b
    let idx_b = rt_tx.build_recipe_index(&decoded_b).unwrap();
    let seen_b = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:recipe_b"),
    };
    let seen_b_wire = rt_tx
        .encode_outbound_recipe_book_seen(&seen_b, &idx_b)
        .unwrap();

    let next_lifetime = ContentLifetime::baseline(2, "step23-profile").unwrap();
    let consumers2 = h.host.into_consumers().expect("clean consumer handoff");
    let inv2 = SupportedContentInventory::new(
        next_lifetime.clone(),
        ContentTransactionLimits::default(),
        h.specs.clone(),
    )
    .unwrap();
    let mut host2 = ContentTransactionHost::new(inv2, consumers2).unwrap();
    let mut snaps2 = BTreeMap::new();
    for spec in &h.specs {
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(250 + (i as i32) * 3, e.id.clone());
        }
        snaps2.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let staged2 = host2.validate_content(2, &snaps2).unwrap();
    host2.commit_atomically(2, staged2).unwrap();

    let item_tx2 = item_tx.rebind_epoch(2, next_lifetime.clone()).unwrap();
    let rt_tx2 = rt_tx
        .rebind_epoch(2, next_lifetime, &item_tx2, None)
        .unwrap();
    assert!(matches!(
        rt_tx2.decode_inbound_recipe_book_seen(&seen_b_wire, &idx_b),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx2.encode_outbound_recipe_book_seen(&seen_b, &idx_b),
        Err(Error::State(_))
    ));

    // Stale epoch-1 decoded packet cannot be indexed on epoch 2 via either path
    assert!(matches!(
        rt_tx2.build_recipe_index(&decoded_b),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx2.build_local_recipe_index(&decoded_b),
        Err(Error::State(_))
    ));

    // Decoding and indexing a fresh epoch-2 recipe set succeeds, then revoking epoch 2 invalidates it
    let pkt_b2_wire = rt_tx2.encode_outbound_update_recipes(&pkt_b).unwrap();
    let decoded_b2 = rt_tx2.decode_inbound_update_recipes(&pkt_b2_wire).unwrap();
    let idx_b2 = rt_tx2.build_recipe_index(&decoded_b2).unwrap();
    let _ = rt_tx2
        .encode_outbound_recipe_book_seen(&seen_b, &idx_b2)
        .unwrap();
    host2.revoke_epoch(2);
    assert!(matches!(
        rt_tx2.encode_outbound_recipe_book_seen(&seen_b, &idx_b2),
        Err(Error::State(_))
    ));
}

#[test]
fn stock_sized_1250_recipe_packet_succeeds_under_separate_recipe_stack_budget() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(), // max_total_stacks = 512!
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // 1,250 smelting recipes = 2,500 stacks (1,250 ingredient stacks + 1,250 result stacks),
    // far above ItemCodecLimits::default().max_total_stacks (512) and >= MC 1.21.1's 1,249 recipes.
    let mut recipes = Vec::with_capacity(1_250);
    for i in 0..1_250usize {
        recipes.push(RecipeHolder {
            id: id(&format!("minecraft:stock_smelt_{i:04}")),
            serializer: lref("minecraft:smelting", 116),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: String::new(),
                category: CookingBookCategory::Misc,
                ingredient: Ingredient::Vanilla(vec![NonEmptyItemStack {
                    item: lref("minecraft:iron_ingot", 13),
                    count: 1,
                    patch: Default::default(),
                }]),
                result: NonEmptyItemStack {
                    item: lref("minecraft:diamond_sword", 14),
                    count: 1,
                    patch: Default::default(),
                },
                experience_bits: 0.7f32.to_bits(),
                cooking_time: 200,
            },
        });
    }
    let big_pkt = UpdateRecipesPacket::new(recipes);
    let wire = rt_tx.encode_outbound_update_recipes(&big_pkt).unwrap();
    let decoded = rt_tx.decode_inbound_update_recipes(&wire).unwrap();
    assert_eq!(decoded.recipes.len(), 1_250);
    assert_eq!(decoded, big_pkt);

    // Tightening max_recipe_packet_stacks below 2,500 still enforces boundedness!
    let tight_limits = RecipesTagsLimits {
        max_recipe_packet_stacks: 1_000,
        ..RecipesTagsLimits::default()
    };
    let tight_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        tight_limits,
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    assert!(matches!(
        tight_tx.decode_inbound_update_recipes(&wire),
        Err(Error::Limit(_))
    ));
    assert!(matches!(
        tight_tx.encode_outbound_update_recipes(&big_pkt),
        Err(Error::Limit(_))
    ));

    // Hard ceiling check on max_recipe_packet_stacks
    let over_stacks = RecipesTagsLimits {
        max_recipe_packet_stacks: MAX_RECIPE_PACKET_STACKS + 1,
        ..RecipesTagsLimits::default()
    };
    assert!(matches!(over_stacks.validate(), Err(Error::Limit(_))));
}

#[test]
fn merchant_offer_rejects_mismatched_predicate_component_value_and_accepts_matching() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let bad_offer = MerchantOffersPacket {
        container_id: 1,
        offers: vec![MerchantOffer {
            base_cost_a: ItemCost {
                item: lref("minecraft:iron_ingot", 13),
                count: 1,
                components: vec![DataComponentEntry {
                    component_type: lref("minecraft:damage", 20),
                    value: DataComponentValue::RepairCost(1), // MISMATCH!
                }],
            },
            result: NonEmptyItemStack {
                item: lref("minecraft:diamond_sword", 14),
                count: 1,
                patch: Default::default(),
            },
            cost_b: None,
            out_of_stock: false,
            uses: 0,
            max_uses: 10,
            xp: 1,
            special_price_diff: 0,
            price_multiplier_bits: 0.05f32.to_bits(),
            demand: 0,
        }],
        villager_level: 1,
        villager_xp: 0,
        show_progress: true,
        can_restock: true,
    };
    assert!(matches!(
        rt_tx.encode_outbound_merchant_offers(&bad_offer),
        Err(Error::Invalid(_))
    ));

    let mut good_offer = bad_offer;
    good_offer.offers[0].base_cost_a.components[0].value = DataComponentValue::Damage(1);
    let wire = rt_tx.encode_outbound_merchant_offers(&good_offer).unwrap();
    assert_eq!(
        rt_tx.decode_inbound_merchant_offers(&wire).unwrap(),
        good_offer
    );
}

#[test]
fn custom_particle_codec_blocks_simple_encoding_for_same_particle_id() {
    struct FlameCustomParticleCodec(Id);
    impl CustomParticleCodec for FlameCustomParticleCodec {
        fn particle_type_id(&self) -> &Id {
            &self.0
        }
        fn decode_inbound(
            &self,
            r: &mut ComponentWireReader<'_>,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> horizon_neoforge_compat::Result<CustomParticleValue> {
            let b = r.read_u8()?;
            CustomParticleValue::new(vec![b])
        }
        fn encode_outbound(
            &self,
            value: &CustomParticleValue,
            w: &mut ComponentWireWriter,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> horizon_neoforge_compat::Result<()> {
            w.write_u8(value.as_bytes()[0])
        }
    }

    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();

    // Without custom codec: minecraft:flame encodes as ParticleOptions::Simple
    let stock_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    let simple_flame = LevelParticlesPacket {
        override_limiter: false,
        x_bits: 0.0f64.to_bits(),
        y_bits: 64.0f64.to_bits(),
        z_bits: 0.0f64.to_bits(),
        x_dist_bits: 0.0f32.to_bits(),
        y_dist_bits: 0.0f32.to_bits(),
        z_dist_bits: 0.0f32.to_bits(),
        max_speed_bits: 0.0f32.to_bits(),
        count: 1,
        particle: ParticleOptions::Simple {
            particle_type: lref("minecraft:flame", 800),
        },
    };
    let stock_wire = stock_tx
        .encode_outbound_level_particles(&simple_flame)
        .unwrap();
    assert_eq!(
        stock_tx
            .decode_inbound_level_particles(&stock_wire)
            .unwrap(),
        simple_flame
    );

    // With custom codec registered for minecraft:flame: Simple encoding MUST fail closed!
    let mut custom = RecipesTagsCustomCodecs::new();
    custom
        .register_particle(Box::new(FlameCustomParticleCodec(id("minecraft:flame"))))
        .unwrap();
    let custom_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        custom,
    )
    .unwrap();
    assert!(matches!(
        custom_tx.encode_outbound_level_particles(&simple_flame),
        Err(Error::Invalid(_))
    ));
    // Custom variant round-trips cleanly
    let custom_flame = LevelParticlesPacket {
        particle: ParticleOptions::Custom {
            particle_type: lref("minecraft:flame", 800),
            payload: CustomParticleValue::new(vec![0x42]).unwrap(),
        },
        ..simple_flame
    };
    let cw = custom_tx
        .encode_outbound_level_particles(&custom_flame)
        .unwrap();
    assert_eq!(
        custom_tx.decode_inbound_level_particles(&cw).unwrap(),
        custom_flame
    );
}

#[test]
fn cross_host_same_epoch_and_lifetime_publication_mismatch_fails_closed() {
    // Two independent hosts commit the EXACT same (epoch=1, lifetime) labels,
    // producing distinct publication_ids. Mixing components across them must fail closed!
    let mut h1 = build_harness(1);
    let mut h2 = build_harness(1);
    assert_eq!(h1.lifetime, h2.lifetime);
    commit_epoch(&mut h1, 1, 0);
    commit_epoch(&mut h2, 1, 0);

    let item_tx1 = ItemSemanticTranslator::from_endpoints(
        1,
        h1.lifetime.clone(),
        ItemCodecLimits::default(),
        h1.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let snap2 = h2.host.active_snapshot().unwrap();
    let bs_table2 = BlockStateTable::from_published(
        snap2.table(&id(REGISTRY_BLOCK)).unwrap(),
        &h2.block_catalog,
        &ServerStateLayout::ContiguousByServerBlockId,
    )
    .unwrap();

    // 1. Endpoint-backed RecipesTagsTranslator from h2 paired with ItemSemanticTranslator from h1
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            1,
            h1.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx1,
            None,
            h2.rt_handles.clone(),
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::State(_))
    ));

    // 2. Snapshot-backed RecipesTagsTranslator from h2 paired with ItemSemanticTranslator from h1
    assert!(matches!(
        RecipesTagsTranslator::from_snapshot(
            1,
            h1.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx1,
            None,
            snap2,
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::State(_))
    ));

    // 3. Matching h1 endpoints + h1 item_tx paired with h2 BlockStateTable
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            1,
            h1.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx1,
            Some(&bs_table2),
            h1.rt_handles.clone(),
            RecipesTagsCustomCodecs::new(),
        ),
        Err(Error::State(_))
    ));
}

fn make_test_reg_spec(reg: &str, required: bool, entries: &[(&str, u32)]) -> SupportedRegistrySpec {
    let domain = make_domain(reg);
    let in_p = PacketPath::new(
        domain.clone(),
        PacketDirection::Inbound,
        &format!("horizon:test_in_{}", reg.replace([':', '/'], "_")),
    )
    .unwrap();
    let out_p = PacketPath::new(
        domain.clone(),
        PacketDirection::Outbound,
        &format!("horizon:test_out_{}", reg.replace([':', '/'], "_")),
    )
    .unwrap();
    let specs: Vec<ContentEntrySpec> = entries
        .iter()
        .enumerate()
        .map(|(i, (name, lid))| entry_spec(name, *lid, 100 + i as u64))
        .collect();
    SupportedRegistrySpec::new(
        domain,
        required,
        vec![in_p, out_p],
        specs,
        AliasPolicy::RejectAll,
    )
    .unwrap()
}

#[test]
fn optional_unsynchronized_registry_allows_unrelated_packets_and_rejects_referenced_packets() {
    let lifetime = ContentLifetime::baseline(1, "step23-optional-reg").unwrap();
    let specs = vec![
        make_test_reg_spec(
            REGISTRY_ITEM,
            true,
            &[
                ("minecraft:iron_ingot", 13),
                ("minecraft:diamond_sword", 14),
            ],
        ),
        make_test_reg_spec(
            REGISTRY_DATA_COMPONENT_TYPE,
            true,
            &[("minecraft:custom_name", 20)],
        ),
        make_test_reg_spec(REGISTRY_RECIPE_TYPE, true, &[("minecraft:crafting", 100)]),
        make_test_reg_spec(
            REGISTRY_RECIPE_SERIALIZER,
            true,
            &[("minecraft:crafting_shapeless", 112)],
        ),
        // Optional registry omitted by server sync:
        make_test_reg_spec(
            REGISTRY_INGREDIENT_SERIALIZER,
            false,
            &[("neoforge:compound", 130)],
        ),
        make_test_reg_spec(REGISTRY_MENU, true, &[("minecraft:generic_9x3", 140)]),
    ];

    let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
    let mut item_handles = Vec::new();
    let mut rt_readers = Vec::new();
    for spec in &specs {
        for path in &spec.packet_paths {
            match spec.domain {
                ContentDomain::Item | ContentDomain::DataComponentType => {
                    let handle = ItemEndpointHandle::new(path.clone());
                    item_handles.push(handle.clone());
                    consumers.push(Box::new(handle));
                }
                _ => {
                    let handle = RecipesTagsEndpointHandle::new(path.clone());
                    rt_readers.push(handle.reader());
                    consumers.push(Box::new(handle));
                }
            }
        }
    }

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        specs.clone(),
    )
    .unwrap();
    let mut host = ContentTransactionHost::new(inv, consumers).unwrap();

    // Server syncs all required registries and OMITS optional `neoforge:ingredient_serializer`.
    let mut snaps = BTreeMap::new();
    for spec in &specs {
        if !spec.required {
            continue;
        }
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(10 + (i as i32) * 2, e.id.clone());
        }
        snaps.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let staged = host.validate_content(1, &snaps).unwrap();
    host.commit_atomically(1, staged).unwrap();

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime.clone(),
        ItemCodecLimits::default(),
        item_handles,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime,
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        rt_readers,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // Unrelated packet (`OpenScreenPacket` using `minecraft:menu`) MUST succeed.
    let open = OpenScreenPacket {
        container_id: 7,
        menu_type: lref("minecraft:generic_9x3", 140),
        title: nbt_text("Chest"),
    };
    let wire = rt_tx.encode_outbound_open_screen(&open).unwrap();
    let decoded = rt_tx.decode_inbound_open_screen(&wire).unwrap();
    assert_eq!(decoded, open);

    // Packet referencing the unsynchronized optional registry MUST fail closed.
    let mut bad_tag_wire = Vec::new();
    bad_tag_wire.push(1u8); // reg_count = 1
    let reg_bytes = REGISTRY_INGREDIENT_SERIALIZER.as_bytes();
    bad_tag_wire.push(reg_bytes.len() as u8);
    bad_tag_wire.extend_from_slice(reg_bytes);
    bad_tag_wire.push(0u8); // tag_count = 0
    assert!(matches!(
        rt_tx.decode_inbound_update_tags(Phase::Play, &bad_tag_wire),
        Err(Error::State(_))
    ));
}

#[test]
fn translator_pins_first_publication_and_rejects_same_epoch_replacement_host_without_rebind() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None, // No BlockStateTable; pinning must still protect the translator!
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let open = OpenScreenPacket {
        container_id: 3,
        menu_type: lref("minecraft:crafting", 400),
        title: nbt_text("Pub 1"),
    };
    let wire_pub1 = rt_tx.encode_outbound_open_screen(&open).unwrap();
    assert_eq!(rt_tx.decode_inbound_open_screen(&wire_pub1).unwrap(), open);

    // Transfer single-owner consumers to a replacement host committing DIFFERENT
    // server IDs under the EXACT SAME `(epoch = 1, lifetime = h.lifetime)`.
    let consumers2 = h.host.into_consumers().expect("clean handoff");
    let inv2 = SupportedContentInventory::new(
        h.lifetime.clone(),
        ContentTransactionLimits::default(),
        h.specs.clone(),
    )
    .unwrap();
    let mut host2 = ContentTransactionHost::new(inv2, consumers2).unwrap();
    let mut snaps2 = BTreeMap::new();
    for spec in &h.specs {
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(500 + (i as i32) * 5, e.id.clone());
        }
        snaps2.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let staged2 = host2.validate_content(1, &snaps2).unwrap();
    host2.commit_atomically(1, staged2).unwrap();

    // Old translator MUST fail closed because its pinned publication_id no longer matches!
    assert!(matches!(
        rt_tx.encode_outbound_open_screen(&open),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_open_screen(&wire_pub1),
        Err(Error::State(_))
    ));

    // Explicitly rebinding both item and recipes/tags translators creates fresh translators pinned to host2's publication.
    let item_tx2 = item_tx.rebind_epoch(1, h.lifetime.clone()).unwrap();
    let rt_tx2 = rt_tx
        .rebind_epoch(1, h.lifetime.clone(), &item_tx2, None)
        .unwrap();
    let wire_pub2 = rt_tx2.encode_outbound_open_screen(&open).unwrap();
    assert_ne!(wire_pub1, wire_pub2);
    assert_eq!(rt_tx2.decode_inbound_open_screen(&wire_pub2).unwrap(), open);
}

#[test]
fn merchant_offers_fail_closed_after_live_reader_revocation_even_with_snapshot_item_translator() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let snap = h.host.active_snapshot().unwrap().clone();

    // Snapshot-backed ItemSemanticTranslator paired with live endpoint-backed RecipesTagsTranslator
    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        &snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // Zero-offer packet succeeds while live readers are active.
    let empty_offers = MerchantOffersPacket {
        container_id: 9,
        offers: Vec::new(),
        villager_level: 1,
        villager_xp: 0,
        show_progress: true,
        can_restock: false,
    };
    let wire = rt_tx
        .encode_outbound_merchant_offers(&empty_offers)
        .unwrap();
    assert_eq!(
        rt_tx.decode_inbound_merchant_offers(&wire).unwrap(),
        empty_offers
    );

    // Revoking epoch 1 MUST fail both merchant offer codecs even though item_tx is snapshot-backed.
    h.host.revoke_epoch(1);
    assert!(matches!(
        rt_tx.encode_outbound_merchant_offers(&empty_offers),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.decode_inbound_merchant_offers(&wire),
        Err(Error::State(_))
    ));
}

#[test]
fn build_recipe_index_rejects_reindexing_older_decoded_recipe_packet() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:old_recipe_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:new_recipe_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let wire_a = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    let wire_b = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();

    let decoded_a = rt_tx.decode_inbound_update_recipes(&wire_a).unwrap();
    let _idx_a = rt_tx.build_recipe_index(&decoded_a).unwrap();

    // Decode newer recipe set B.
    let decoded_b = rt_tx.decode_inbound_update_recipes(&wire_b).unwrap();

    // Attempting to re-index stale decoded packet A MUST fail closed!
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_a),
        Err(Error::State(_))
    ));

    // Indexing the latest decoded packet B succeeds.
    let idx_b = rt_tx.build_recipe_index(&decoded_b).unwrap();
    assert!(idx_b.contains(&id("minecraft:new_recipe_b")));
    assert!(!idx_b.contains(&id("minecraft:old_recipe_a")));
}

#[test]
fn into_consumers_reports_error_when_consumer_panics_on_revoke_and_stays_active() {
    struct PanickingRevokeConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for PanickingRevokeConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(
            &mut self,
            epoch: u64,
            table: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> horizon_neoforge_compat::Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> horizon_neoforge_compat::Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, _epoch: u64) {
            panic!("simulated revoke panic leaving consumer active");
        }
        fn revoke_publication(&mut self, _epoch: u64, _publication_id: u64) {
            panic!("simulated revoke panic leaving consumer active");
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(
            &self,
            epoch: u64,
            publication_id: u64,
        ) -> horizon_neoforge_compat::Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "step23-panic-revoke").unwrap();
    let spec = make_test_reg_spec(REGISTRY_MENU, true, &[("minecraft:generic_9x3", 140)]);
    let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = spec
        .packet_paths
        .iter()
        .enumerate()
        .map(|(idx, path)| -> Box<dyn ContentPacketPathConsumer> {
            if idx == 0 {
                Box::new(PanickingRevokeConsumer {
                    inner: PacketPathEndpoint::new(path.clone()),
                })
            } else {
                Box::new(PacketPathEndpoint::new(path.clone()))
            }
        })
        .collect();
    let inv = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![spec.clone()],
    )
    .unwrap();
    let mut host = ContentTransactionHost::new(inv, consumers).unwrap();
    let mut snaps = BTreeMap::new();
    let reg_id = spec.domain.registry_id().unwrap();
    let mut ids = BTreeMap::new();
    ids.insert(42, id("minecraft:generic_9x3"));
    snaps.insert(
        reg_id.clone(),
        Snapshot {
            registry: reg_id,
            ids,
            aliases: BTreeMap::new(),
        },
    );
    let staged = host.validate_content(1, &snaps).unwrap();
    host.commit_atomically(1, staged).unwrap();

    // `into_consumers()` must fail closed instead of silently returning dirty consumers.
    assert!(matches!(host.into_consumers(), Err(Error::State(_))));
}

#[test]
fn unfinalized_publication_is_invisible_to_readers_during_finalize_commit() {
    use std::sync::{Arc, Mutex};

    struct FinalizeObserverConsumer {
        inner: PacketPathEndpoint,
        peer_reader: RecipesTagsEndpointReader,
        lifetime: ContentLifetime,
        saw_visible_during_finalize: Arc<Mutex<Option<bool>>>,
    }
    impl ContentPacketPathConsumer for FinalizeObserverConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(
            &mut self,
            epoch: u64,
            table: &horizon_neoforge_compat::content_transaction::PublishedRegistryTable,
        ) -> horizon_neoforge_compat::Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> horizon_neoforge_compat::Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            let visible = self
                .peer_reader
                .translate_inbound(epoch, &self.lifetime, 42)
                .is_ok();
            *self.saw_visible_during_finalize.lock().unwrap() = Some(visible);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(
            &self,
            epoch: u64,
            publication_id: u64,
        ) -> horizon_neoforge_compat::Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "step23-finalize-gate").unwrap();
    let spec = make_test_reg_spec(REGISTRY_MENU, true, &[("minecraft:generic_9x3", 140)]);
    let paths: Vec<PacketPath> = spec.packet_paths.iter().cloned().collect();
    let in_path = paths
        .iter()
        .find(|p| p.direction == PacketDirection::Inbound)
        .unwrap()
        .clone();
    let out_path = paths
        .iter()
        .find(|p| p.direction == PacketDirection::Outbound)
        .unwrap()
        .clone();

    let in_handle = RecipesTagsEndpointHandle::new(in_path);
    let in_reader = in_handle.reader();
    let saw_visible = Arc::new(Mutex::new(None));
    let observer = FinalizeObserverConsumer {
        inner: PacketPathEndpoint::new(out_path),
        peer_reader: in_reader.clone(),
        lifetime: lifetime.clone(),
        saw_visible_during_finalize: Arc::clone(&saw_visible),
    };

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![spec.clone()],
    )
    .unwrap();
    let mut host =
        ContentTransactionHost::new(inv, vec![Box::new(in_handle), Box::new(observer)]).unwrap();
    let mut snaps = BTreeMap::new();
    let reg_id = spec.domain.registry_id().unwrap();
    let mut ids = BTreeMap::new();
    ids.insert(42, id("minecraft:generic_9x3"));
    snaps.insert(
        reg_id.clone(),
        Snapshot {
            registry: reg_id,
            ids,
            aliases: BTreeMap::new(),
        },
    );
    let staged = host.validate_content(1, &snaps).unwrap();
    host.commit_atomically(1, staged).unwrap();

    // During `finalize_commit`, the activated peer table MUST NOT yet be readable.
    assert_eq!(*saw_visible.lock().unwrap(), Some(false));
    // Once `commit_atomically` returns, the finalized table IS immediately readable.
    let translated = in_reader.translate_inbound(1, &lifetime, 42).unwrap();
    assert_eq!(translated.id, id("minecraft:generic_9x3"));
    assert_eq!(translated.local_id, 140);
}

#[test]
fn revoke_epoch_panic_after_clearing_state_still_blocks_into_consumers_handoff() {
    use horizon_neoforge_compat::content_transaction::{
        PacketPathEndpoint, PublishedRegistryTable,
    };

    struct ClearThenPanicRevokeConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for ClearThenPanicRevokeConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
            panic!("simulated panic after clearing endpoint table");
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
            panic!("simulated panic after clearing endpoint table");
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "clear-then-panic-revoke").unwrap();
    let spec = make_test_reg_spec(REGISTRY_RECIPE_TYPE, true, &[("minecraft:crafting", 10)]);
    let paths: Vec<PacketPath> = spec.packet_paths.iter().cloned().collect();
    let in_path = paths
        .iter()
        .find(|p| p.direction == PacketDirection::Inbound)
        .unwrap()
        .clone();
    let out_path = paths
        .iter()
        .find(|p| p.direction == PacketDirection::Outbound)
        .unwrap()
        .clone();
    let inv = SupportedContentInventory::new(
        lifetime,
        ContentTransactionLimits::default(),
        vec![spec.clone()],
    )
    .unwrap();
    let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
        Box::new(ClearThenPanicRevokeConsumer {
            inner: PacketPathEndpoint::new(in_path),
        }),
        Box::new(PacketPathEndpoint::new(out_path)),
    ];
    let mut host = ContentTransactionHost::new(inv, consumers).unwrap();
    let mut snaps = BTreeMap::new();
    let mut ids = BTreeMap::new();
    ids.insert(5, id("minecraft:crafting"));
    snaps.insert(
        id(REGISTRY_RECIPE_TYPE),
        Snapshot {
            registry: id(REGISTRY_RECIPE_TYPE),
            ids,
            aliases: BTreeMap::new(),
        },
    );
    let batch = host.validate_content(1, &snaps).unwrap();
    host.commit_atomically(1, batch).unwrap();

    // revoke_epoch removes active_snapshot and catches the panic, but MUST remember the failure.
    host.revoke_epoch(1);
    assert!(matches!(host.into_consumers(), Err(Error::State(_))));
}

#[test]
fn block_state_table_live_reads_are_gated_on_publication_finality_and_poisoned_mutex_fails_closed()
{
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerStateLayout,
        SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionState, PacketPathEndpoint, PublishedRegistryTable,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    struct FinalizeBlockReadObserver {
        inner: PacketPathEndpoint,
        block_reader: SharedBlockPathConsumer,
        lifetime: ContentLifetime,
        saw_read_rejected: Arc<AtomicBool>,
        poison_block_lock: bool,
    }
    impl ContentPacketPathConsumer for FinalizeBlockReadObserver {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            let res = self
                .block_reader
                .with_consumer(|c| c.translate_state_inbound(epoch, &self.lifetime, 0));
            if matches!(res, Err(Error::State(_))) {
                self.saw_read_rejected.store(true, Ordering::SeqCst);
            }
            if self.poison_block_lock {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = self.block_reader.with_consumer(|_| -> Result<()> {
                        panic!("poison shared block consumer lock during finalize");
                    });
                }));
            }
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let make_block_setup = |obs_in_id: &str, poison_during_finalize: bool| {
        let lifetime = ContentLifetime::baseline(1, "block-finality").unwrap();
        let def = BlockDefinition::new("minecraft:stone", 1, 0, vec![], false, None).unwrap();
        let fp = def.semantic_fingerprint();
        let catalog = BlockCatalog::new(vec![def]).unwrap();
        let block_in = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "play:block_in",
        )
        .unwrap();
        let block_out = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "play:block_out",
        )
        .unwrap();
        let obs_in = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Inbound,
            obs_in_id,
        )
        .unwrap();
        let obs_out = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Outbound,
            "zzz:observer_out",
        )
        .unwrap();

        let block_spec = SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            vec![block_in.clone(), block_out.clone()],
            vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "block-test").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap();
        let rt_spec = SupportedRegistrySpec::new(
            ContentDomain::RecipeType,
            true,
            vec![obs_in.clone(), obs_out.clone()],
            vec![ContentEntrySpec::both_ways("minecraft:crafting", 10, 0x10, "rt-test").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap();
        let inv = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![block_spec, rt_spec],
        )
        .unwrap();

        let shared_block_in = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                block_in,
                catalog.clone(),
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let shared_block_out = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                block_out,
                catalog,
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        );
        let saw_read_rejected = Arc::new(AtomicBool::new(false));
        let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
            Box::new(shared_block_in.clone()),
            Box::new(shared_block_out),
            Box::new(FinalizeBlockReadObserver {
                inner: PacketPathEndpoint::new(obs_in),
                block_reader: shared_block_in.clone(),
                lifetime: lifetime.clone(),
                saw_read_rejected: Arc::clone(&saw_read_rejected),
                poison_block_lock: poison_during_finalize,
            }),
            Box::new(PacketPathEndpoint::new(obs_out)),
        ];
        let host = ContentTransactionHost::new(inv, consumers).unwrap();
        let mut snaps = BTreeMap::new();
        let mut b_ids = BTreeMap::new();
        b_ids.insert(0, id("minecraft:stone"));
        snaps.insert(
            id("minecraft:block"),
            Snapshot {
                registry: id("minecraft:block"),
                ids: b_ids,
                aliases: BTreeMap::new(),
            },
        );
        let mut r_ids = BTreeMap::new();
        r_ids.insert(0, id("minecraft:crafting"));
        snaps.insert(
            id(REGISTRY_RECIPE_TYPE),
            Snapshot {
                registry: id(REGISTRY_RECIPE_TYPE),
                ids: r_ids,
                aliases: BTreeMap::new(),
            },
        );
        let batch = host.validate_content(1, &snaps).unwrap();
        (host, batch, shared_block_in, lifetime, saw_read_rejected)
    };

    // Case 1: Normal commit rejects live block-state reads during finalize_commit, then allows them after commit.
    let (mut host, batch, block_reader, lifetime, saw_read_rejected) =
        make_block_setup("zzz:observer_in", false);
    host.commit_atomically(1, batch).unwrap();
    assert!(
        saw_read_rejected.load(Ordering::SeqCst),
        "live block-state read must fail closed before finalize_commit completes"
    );
    assert!(block_reader
        .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
        .is_ok());

    // Case 2: Poisoning the shared block mutex after commit must reject into_consumers handoff.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = block_reader.with_consumer(|_| -> Result<()> {
            panic!("poison block consumer mutex after commit");
        });
    }));
    assert!(matches!(host.into_consumers(), Err(Error::State(_))));

    // Case 3: Poisoning the shared block mutex after block finalize_commit fails commit_atomically cleanly.
    let (mut host3, batch3, _, _, _) = make_block_setup("aaa:observer_in", true);
    assert!(matches!(
        host3.commit_atomically(1, batch3),
        Err(Error::State(_))
    ));
    assert_eq!(host3.state(), ContentTransactionState::Poisoned);
    assert!(host3.active_snapshot().is_none());

    // Case 4: Poisoning the shared block mutex BEFORE block finalize_commit runs (same ContentDomain::Block,
    // path ID sorting before "block:in") ensures a skipped finalize_commit hook still fails closed.
    let lifetime4 = ContentLifetime::baseline(1, "block-finality-pre").unwrap();
    let obs_block_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:block_obs",
    )
    .unwrap();
    let block_in4 =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "block:in").unwrap();
    let block_out4 =
        PacketPath::new(ContentDomain::Block, PacketDirection::Outbound, "block:out").unwrap();
    let def4 = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp4 = def4.semantic_fingerprint();
    let catalog4 = BlockCatalog::new(vec![def4]).unwrap();
    let block_spec4 = SupportedRegistrySpec::new(
        ContentDomain::Block,
        true,
        vec![obs_block_in.clone(), block_in4.clone(), block_out4.clone()],
        vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp4, "stone").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let inv4 = SupportedContentInventory::new(
        lifetime4.clone(),
        ContentTransactionLimits::default(),
        vec![block_spec4],
    )
    .unwrap();
    let shared_block_in4 = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            block_in4,
            catalog4.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let shared_block_out4 = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            block_out4,
            catalog4,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let consumers4: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
        Box::new(FinalizeBlockReadObserver {
            inner: PacketPathEndpoint::new(obs_block_in),
            block_reader: shared_block_in4.clone(),
            lifetime: lifetime4.clone(),
            saw_read_rejected: Arc::new(AtomicBool::new(false)),
            poison_block_lock: true,
        }),
        Box::new(shared_block_in4),
        Box::new(shared_block_out4),
    ];
    let mut host4 = ContentTransactionHost::new(inv4, consumers4).unwrap();
    let mut snaps4 = BTreeMap::new();
    let mut b_ids4 = BTreeMap::new();
    b_ids4.insert(0, id("minecraft:stone"));
    snaps4.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: b_ids4,
            aliases: BTreeMap::new(),
        },
    );
    let batch4 = host4.validate_content(1, &snaps4).unwrap();
    assert!(matches!(
        host4.commit_atomically(1, batch4),
        Err(Error::State(_))
    ));
    assert_eq!(host4.state(), ContentTransactionState::Poisoned);
    assert!(host4.active_snapshot().is_none());
}

#[test]
fn optional_inactive_item_auxiliary_registry_allows_unrelated_step23_packets() {
    let lifetime = ContentLifetime::baseline(1, "opt-item-aux").unwrap();
    let mut specs = Vec::new();
    let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
    let mut item_endpoints = Vec::new();
    let mut rt_readers = Vec::new();

    // Required item registries
    for (domain, reg, in_id, out_id, entries) in [
        (
            ContentDomain::Item,
            REGISTRY_ITEM,
            "item:in_item",
            "item:out_item",
            vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1, "item").unwrap()],
        ),
        (
            ContentDomain::DataComponentType,
            REGISTRY_DATA_COMPONENT_TYPE,
            "item:in_comp",
            "item:out_comp",
            vec![ContentEntrySpec::both_ways("minecraft:enchantments", 2, 0x2, "comp").unwrap()],
        ),
    ] {
        let _ = reg;
        let in_p = PacketPath::new(domain.clone(), PacketDirection::Inbound, in_id).unwrap();
        let out_p = PacketPath::new(domain.clone(), PacketDirection::Outbound, out_id).unwrap();
        let in_h = ItemEndpointHandle::new(in_p.clone());
        let out_h = ItemEndpointHandle::new(out_p.clone());
        item_endpoints.push(in_h.clone());
        item_endpoints.push(out_h.clone());
        consumers.push(Box::new(in_h));
        consumers.push(Box::new(out_h));
        specs.push(
            SupportedRegistrySpec::new(
                domain,
                true,
                vec![in_p, out_p],
                entries,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        );
    }

    // Optional auxiliary item registry: minecraft:enchantment (declared optional, omitted by server)
    let ench_domain = ContentDomain::Custom(id("minecraft:enchantment"));
    let ench_in = PacketPath::new(
        ench_domain.clone(),
        PacketDirection::Inbound,
        "item:in_ench",
    )
    .unwrap();
    let ench_out = PacketPath::new(
        ench_domain.clone(),
        PacketDirection::Outbound,
        "item:out_ench",
    )
    .unwrap();
    let ench_in_h = ItemEndpointHandle::new(ench_in.clone());
    let ench_out_h = ItemEndpointHandle::new(ench_out.clone());
    item_endpoints.push(ench_in_h.clone());
    item_endpoints.push(ench_out_h.clone());
    consumers.push(Box::new(ench_in_h));
    consumers.push(Box::new(ench_out_h));
    specs.push(
        SupportedRegistrySpec::new(
            ench_domain,
            false,
            vec![ench_in, ench_out],
            vec![ContentEntrySpec::both_ways("minecraft:sharpness", 10, 0x10, "ench").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap(),
    );

    // Required Step 23 core registries
    for (domain, in_p, out_p, entries) in [
        (
            ContentDomain::RecipeType,
            recipe_type_inbound_path().unwrap(),
            recipe_type_outbound_path().unwrap(),
            vec![ContentEntrySpec::both_ways("minecraft:crafting", 20, 0x20, "rt").unwrap()],
        ),
        (
            ContentDomain::RecipeSerializer,
            recipe_serializer_inbound_path().unwrap(),
            recipe_serializer_outbound_path().unwrap(),
            vec![ContentEntrySpec::both_ways(
                "minecraft:crafting_special_armordye",
                21,
                0x21,
                "rs",
            )
            .unwrap()],
        ),
        (
            ContentDomain::MenuType,
            menu_type_inbound_path().unwrap(),
            menu_type_outbound_path().unwrap(),
            vec![ContentEntrySpec::both_ways("minecraft:generic_9x3", 22, 0x22, "menu").unwrap()],
        ),
    ] {
        let in_h = RecipesTagsEndpointHandle::new(in_p.clone());
        let out_h = RecipesTagsEndpointHandle::new(out_p.clone());
        rt_readers.push(in_h.reader());
        rt_readers.push(out_h.reader());
        consumers.push(Box::new(in_h));
        consumers.push(Box::new(out_h));
        specs.push(
            SupportedRegistrySpec::new(
                domain,
                true,
                vec![in_p, out_p],
                entries,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        );
    }

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        specs.clone(),
    )
    .unwrap();
    let mut host = ContentTransactionHost::new(inv, consumers).unwrap();

    // Commit WITHOUT minecraft:enchantment snapshot (server omits optional auxiliary registry)
    let mut snaps = BTreeMap::new();
    for spec in &specs {
        if !spec.required {
            continue;
        }
        let reg_id = spec.domain.registry_id().unwrap();
        let mut ids = BTreeMap::new();
        for (i, e) in spec.entries.values().enumerate() {
            ids.insert(i as i32, e.id.clone());
        }
        snaps.insert(
            reg_id.clone(),
            Snapshot {
                registry: reg_id,
                ids,
                aliases: BTreeMap::new(),
            },
        );
    }
    let batch = host.validate_content(1, &snaps).unwrap();
    host.commit_atomically(1, batch).unwrap();

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime.clone(),
        ItemCodecLimits::default(),
        item_endpoints,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime,
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        rt_readers,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // Unrelated Step 23 menu packet succeeds even though optional minecraft:enchantment is inactive
    let open = OpenScreenPacket {
        container_id: 1,
        menu_type: lref("minecraft:generic_9x3", 22),
        title: ItemNbt::String(ItemNbtString::from_utf8("Chest").unwrap()),
    };
    let wire = rt_tx.encode_outbound_open_screen(&open).unwrap();
    assert_eq!(rt_tx.decode_inbound_open_screen(&wire).unwrap(), open);
}

#[test]
fn local_recipe_index_works_after_inbound_decode_and_supersedes_prior_decoded_packet() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_in = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:inbound_only"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let wire_in = rt_tx.encode_outbound_update_recipes(&pkt_in).unwrap();
    let decoded_in = rt_tx.decode_inbound_update_recipes(&wire_in).unwrap();
    let _idx_in = rt_tx.build_recipe_index(&decoded_in).unwrap();

    // Relay authors a different local recipe set, encodes it, and indexes it explicitly via build_local_recipe_index
    let pkt_local = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:relay_authored"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let _wire_local = rt_tx.encode_outbound_update_recipes(&pkt_local).unwrap();
    let idx_local = rt_tx.build_local_recipe_index(&pkt_local).unwrap();
    let seen_local = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:relay_authored"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_local, &idx_local)
        .is_ok());
    // Earlier inbound decoded packet is now superseded and cannot be re-indexed
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_in),
        Err(Error::State(_))
    ));
}

#[test]
fn shared_endpoint_finalization_rejects_other_host_publication_and_preserves_it_on_revoke() {
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionLimits, ContentTransactionState, PreparedContentBatch,
        PublishedRegistryTable,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    type PendingHostB = Rc<RefCell<Option<(ContentTransactionHost, PreparedContentBatch)>>>;
    type CommittedHostB = Rc<RefCell<Option<ContentTransactionHost>>>;

    struct HostBCommitObserver {
        inner: PacketPathEndpoint,
        host_b: PendingHostB,
        committed_host_b: CommittedHostB,
    }
    impl ContentPacketPathConsumer for HostBCommitObserver {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            if let Some((mut host_b, batch_b)) = self.host_b.borrow_mut().take() {
                host_b.commit_atomically(1, batch_b).unwrap();
                *self.committed_host_b.borrow_mut() = Some(host_b);
            }
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "shared-ep-pub").unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "item:in").unwrap();
    let item_out =
        PacketPath::new(ContentDomain::Item, PacketDirection::Outbound, "item:out").unwrap();
    let obs_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "zzz:obs_in",
    )
    .unwrap();
    let obs_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "zzz:obs_out",
    )
    .unwrap();

    let shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());

    let item_spec = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        vec![item_in.clone(), item_out.clone()],
        vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1, "item").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let obs_spec = SupportedRegistrySpec::new(
        ContentDomain::RecipeType,
        true,
        vec![obs_in.clone(), obs_out.clone()],
        vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x2, "rt").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();

    // Host B shares the item endpoints and commits at the exact same epoch 1 + lifetime with a different server ID (42 vs 7).
    let inv_b = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![item_spec.clone()],
    )
    .unwrap();
    let host_b = ContentTransactionHost::new(
        inv_b,
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
        ],
    )
    .unwrap();
    let mut snaps_b = BTreeMap::new();
    let mut ids_b = BTreeMap::new();
    ids_b.insert(42, id("minecraft:stone"));
    snaps_b.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: ids_b,
            aliases: BTreeMap::new(),
        },
    );
    let batch_b = host_b.validate_content(1, &snaps_b).unwrap();

    // Host A registers the same shared item endpoints plus an observer that runs after Item finalize_commit.
    let inv_a = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![item_spec, obs_spec],
    )
    .unwrap();
    let host_b_slot = Rc::new(RefCell::new(Some((host_b, batch_b))));
    let committed_host_b = Rc::new(RefCell::new(None));
    let mut host_a = ContentTransactionHost::new(
        inv_a,
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(HostBCommitObserver {
                inner: PacketPathEndpoint::new(obs_in),
                host_b: Rc::clone(&host_b_slot),
                committed_host_b: Rc::clone(&committed_host_b),
            }),
            Box::new(PacketPathEndpoint::new(obs_out)),
        ],
    )
    .unwrap();
    let mut snaps_a = BTreeMap::new();
    let mut ids_a = BTreeMap::new();
    ids_a.insert(7, id("minecraft:stone"));
    snaps_a.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: ids_a,
            aliases: BTreeMap::new(),
        },
    );
    let mut rt_ids = BTreeMap::new();
    rt_ids.insert(0, id("minecraft:crafting"));
    snaps_a.insert(
        id(REGISTRY_RECIPE_TYPE),
        Snapshot {
            registry: id(REGISTRY_RECIPE_TYPE),
            ids: rt_ids,
            aliases: BTreeMap::new(),
        },
    );
    let batch_a = host_a.validate_content(1, &snaps_a).unwrap();

    // Host A's verify_finalized must reject Host B's replacement publication, poison Host A,
    // and Host A's publication-scoped revoke must NOT clear Host B's active table on the shared endpoint.
    assert!(matches!(
        host_a.commit_atomically(1, batch_a),
        Err(Error::State(_))
    ));
    assert_eq!(host_a.state(), ContentTransactionState::Poisoned);
    assert!(host_a.active_snapshot().is_none());
    let translated = shared_item_in
        .translate_inbound(1, &lifetime, 42)
        .expect("Host B's active publication must remain intact on shared endpoint");
    assert_eq!(translated.id, id("minecraft:stone"));
    drop(committed_host_b);
}

#[test]
fn rollback_panic_after_clearing_state_still_blocks_into_consumers_handoff() {
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionLimits, ContentTransactionState, PublishedRegistryTable,
    };

    struct ClearThenPanicRollbackConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for ClearThenPanicRollbackConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
            panic!("simulated rollback panic after clearing state");
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
            panic!("simulated rollback panic after clearing state");
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    struct FailingActivateConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for FailingActivateConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, _epoch: u64) -> Result<()> {
            Err(Error::State("forced activate failure"))
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "rollback-panic-handoff").unwrap();
    let p_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "aaa:in",
    )
    .unwrap();
    let p_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "zzz:out",
    )
    .unwrap();
    let spec = SupportedRegistrySpec::new(
        ContentDomain::RecipeType,
        true,
        vec![p_in.clone(), p_out.clone()],
        vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x1, "rt").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let inv =
        SupportedContentInventory::new(lifetime, ContentTransactionLimits::default(), vec![spec])
            .unwrap();
    let mut host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(ClearThenPanicRollbackConsumer {
                inner: PacketPathEndpoint::new(p_in),
            }),
            Box::new(FailingActivateConsumer {
                inner: PacketPathEndpoint::new(p_out),
            }),
        ],
    )
    .unwrap();
    let mut snaps = BTreeMap::new();
    let mut ids = BTreeMap::new();
    ids.insert(0, id("minecraft:crafting"));
    snaps.insert(
        id(REGISTRY_RECIPE_TYPE),
        Snapshot {
            registry: id(REGISTRY_RECIPE_TYPE),
            ids,
            aliases: BTreeMap::new(),
        },
    );
    let batch = host.validate_content(1, &snaps).unwrap();
    assert!(matches!(
        host.commit_atomically(1, batch),
        Err(Error::State(_))
    ));
    assert_eq!(host.state(), ContentTransactionState::Poisoned);
    // Even though ClearThenPanicRollbackConsumer cleared its table before panicking,
    // into_consumers must still fail closed.
    assert!(matches!(host.into_consumers(), Err(Error::State(_))));
}

#[test]
fn decoded_recipe_mutation_and_deferred_stale_local_index_are_rejected() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // 1. Mutating a decoded UpdateRecipesPacket::recipes must be rejected by build_recipe_index.
    let pkt_in = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:server_recipe"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let wire_in = rt_tx.encode_outbound_update_recipes(&pkt_in).unwrap();
    let mut decoded_in = rt_tx.decode_inbound_update_recipes(&wire_in).unwrap();
    decoded_in.recipes[0].id = id("minecraft:tampered_recipe");
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_in),
        Err(Error::State(_))
    ));

    // 2. Encoding local set A, then encoding & indexing B, then attempting deferred build_local_recipe_index(&A)
    // must be rejected while B's index stays active.
    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let _wire_a = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    let (_wire_b, idx_b) = rt_tx
        .encode_outbound_update_recipes_and_index(&pkt_b)
        .unwrap();
    assert!(matches!(
        rt_tx.build_local_recipe_index(&pkt_a),
        Err(Error::State(_))
    ));
    let seen_b = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:local_b"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_b, &idx_b)
        .is_ok());
}

#[test]
fn merchant_item_cost_lookups_stay_pinned_across_same_label_publication_swap() {
    use horizon_neoforge_compat::content_transaction::ContentTransactionLimits;
    use horizon_neoforge_compat::items::{
        ComponentWireReader, ComponentWireWriter, CustomComponentCodec, CustomComponentContext,
        CustomComponentValue, DataComponentEntry, DataComponentValue,
    };
    use std::sync::{Arc, Mutex};

    type SwapAction = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

    struct SwapOnResultComponentCodec {
        swap_action: SwapAction,
    }
    impl CustomComponentCodec for SwapOnResultComponentCodec {
        fn component_id(&self) -> &Id {
            static ID: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
            ID.get_or_init(|| id("mymod:swap_trigger"))
        }
        fn decode_inbound(
            &self,
            r: &mut ComponentWireReader<'_>,
            _ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<CustomComponentValue> {
            let b = r.read_u8()?;
            if let Some(f) = self.swap_action.lock().unwrap().take() {
                f();
            }
            Ok(CustomComponentValue {
                component_id: self.component_id().clone(),
                local_payload: vec![b],
                nested_stacks: Vec::new(),
                nbt_payloads: Vec::new(),
                holder_sets: Vec::new(),
            })
        }
        fn encode_outbound(
            &self,
            value: &CustomComponentValue,
            w: &mut ComponentWireWriter,
            _ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<()> {
            w.write_u8(*value.local_payload.first().unwrap_or(&0))?;
            if let Some(f) = self.swap_action.lock().unwrap().take() {
                f();
            }
            Ok(())
        }
    }

    let lifetime = ContentLifetime::baseline(1, "merchant-pin-swap").unwrap();
    let mut specs = Vec::new();
    let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
    let mut item_handles = Vec::new();
    let mut rt_handles = Vec::new();

    for (domain, in_id, out_id, entries, is_item) in [
        (
            ContentDomain::Item,
            "item:in",
            "item:out",
            vec![
                ContentEntrySpec::both_ways("minecraft:emerald", 1, 0x1, "item").unwrap(),
                ContentEntrySpec::both_ways("minecraft:diamond", 2, 0x2, "item").unwrap(),
                ContentEntrySpec::both_ways("minecraft:stick", 3, 0x3, "item").unwrap(),
            ],
            true,
        ),
        (
            ContentDomain::DataComponentType,
            "comp:in",
            "comp:out",
            vec![ContentEntrySpec::both_ways("mymod:swap_trigger", 10, 0x10, "comp").unwrap()],
            true,
        ),
        (
            ContentDomain::RecipeType,
            "rt:in",
            "rt:out",
            vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x20, "rt").unwrap()],
            false,
        ),
        (
            ContentDomain::RecipeSerializer,
            "rs:in",
            "rs:out",
            vec![
                ContentEntrySpec::both_ways("minecraft:crafting_special_armordye", 1, 0x21, "rs")
                    .unwrap(),
            ],
            false,
        ),
        (
            ContentDomain::MenuType,
            "menu:in",
            "menu:out",
            vec![ContentEntrySpec::both_ways("minecraft:merchant", 1, 0x22, "menu").unwrap()],
            false,
        ),
        (
            ContentDomain::Custom(id(REGISTRY_STAT_TYPE)),
            "stat:in",
            "stat:out",
            vec![ContentEntrySpec::both_ways("minecraft:custom", 1, 0x23, "stat").unwrap()],
            false,
        ),
        (
            ContentDomain::Custom(id(REGISTRY_PARTICLE_TYPE)),
            "part:in",
            "part:out",
            vec![ContentEntrySpec::both_ways("minecraft:flame", 1, 0x24, "part").unwrap()],
            false,
        ),
    ] {
        let p_in = PacketPath::new(domain.clone(), PacketDirection::Inbound, in_id).unwrap();
        let p_out = PacketPath::new(domain.clone(), PacketDirection::Outbound, out_id).unwrap();
        if is_item {
            let h_in = ItemEndpointHandle::new(p_in.clone());
            let h_out = ItemEndpointHandle::new(p_out.clone());
            item_handles.push(h_in.clone());
            item_handles.push(h_out.clone());
            consumers.push(Box::new(h_in));
            consumers.push(Box::new(h_out));
        } else {
            let h_in = RecipesTagsEndpointHandle::new(p_in.clone());
            let h_out = RecipesTagsEndpointHandle::new(p_out.clone());
            rt_handles.push(h_in.reader());
            rt_handles.push(h_out.reader());
            consumers.push(Box::new(h_in));
            consumers.push(Box::new(h_out));
        }
        specs.push(
            SupportedRegistrySpec::new(
                domain,
                true,
                vec![p_in, p_out],
                entries,
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        );
    }

    let make_snaps = |shift: i32| {
        let mut snaps = BTreeMap::new();
        let mut items = BTreeMap::new();
        items.insert(1 + shift, id("minecraft:emerald"));
        items.insert(2 + shift, id("minecraft:diamond"));
        items.insert(3 + shift, id("minecraft:stick"));
        snaps.insert(
            id("minecraft:item"),
            Snapshot {
                registry: id("minecraft:item"),
                ids: items,
                aliases: BTreeMap::new(),
            },
        );
        let mut comps = BTreeMap::new();
        comps.insert(10 + shift, id("mymod:swap_trigger"));
        snaps.insert(
            id("minecraft:data_component_type"),
            Snapshot {
                registry: id("minecraft:data_component_type"),
                ids: comps,
                aliases: BTreeMap::new(),
            },
        );
        for (reg, name) in [
            (REGISTRY_RECIPE_TYPE, "minecraft:crafting"),
            (
                REGISTRY_RECIPE_SERIALIZER,
                "minecraft:crafting_special_armordye",
            ),
            ("minecraft:menu", "minecraft:merchant"),
            (REGISTRY_STAT_TYPE, "minecraft:custom"),
            (REGISTRY_PARTICLE_TYPE, "minecraft:flame"),
        ] {
            let mut m = BTreeMap::new();
            m.insert(0, id(name));
            snaps.insert(
                id(reg),
                Snapshot {
                    registry: id(reg),
                    ids: m,
                    aliases: BTreeMap::new(),
                },
            );
        }
        snaps
    };

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        specs.clone(),
    )
    .unwrap();
    let mut host_a = ContentTransactionHost::new(inv, consumers).unwrap();
    let batch_a = host_a.validate_content(1, &make_snaps(0)).unwrap();
    host_a.commit_atomically(1, batch_a).unwrap();

    thread_local! {
        static MERCHANT_SWAP_HOST: std::cell::RefCell<Option<ContentTransactionHost>> =
            const { std::cell::RefCell::new(None) };
    }
    MERCHANT_SWAP_HOST.with(|cell| *cell.borrow_mut() = Some(host_a));
    let swap_action: SwapAction = Arc::new(Mutex::new(None));
    let mut codecs = CustomComponentRegistry::new();
    codecs
        .register(Box::new(SwapOnResultComponentCodec {
            swap_action: Arc::clone(&swap_action),
        }))
        .unwrap();

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime.clone(),
        ItemCodecLimits::default(),
        item_handles,
        codecs,
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let offer = MerchantOffer {
        base_cost_a: ItemCost {
            item: lref("minecraft:emerald", 1),
            count: 2,
            components: Vec::new(),
        },
        result: NonEmptyItemStack {
            count: 1,
            item: lref("minecraft:diamond", 2),
            patch: DataComponentPatch {
                added: vec![DataComponentEntry {
                    component_type: lref("mymod:swap_trigger", 10),
                    value: DataComponentValue::Custom(CustomComponentValue {
                        component_id: id("mymod:swap_trigger"),
                        local_payload: vec![7],
                        nested_stacks: Vec::new(),
                        nbt_payloads: Vec::new(),
                        holder_sets: Vec::new(),
                    }),
                }],
                removed: Vec::new(),
            },
        },
        cost_b: Some(ItemCost {
            item: lref("minecraft:stick", 3),
            count: 1,
            components: Vec::new(),
        }),
        out_of_stock: false,
        uses: 0,
        max_uses: 10,
        xp: 1,
        special_price_diff: 0,
        price_multiplier_bits: 0.05_f32.to_bits(),
        demand: 0,
    };
    let pkt = MerchantOffersPacket {
        container_id: 1,
        offers: vec![offer],
        villager_level: 1,
        villager_xp: 0,
        show_progress: true,
        can_restock: true,
    };

    // Baseline encode without swap succeeds
    let wire_a = rt_tx.encode_outbound_merchant_offers(&pkt).unwrap();

    // Arm swap during result stack encode so cost_b (with no predicate components) sees publication B
    let lifetime_c = lifetime.clone();
    let specs_c = specs.clone();
    let snaps_b = make_snaps(100);
    *swap_action.lock().unwrap() = Some(Box::new(move || {
        MERCHANT_SWAP_HOST.with(|cell| {
            let host_old = cell.borrow_mut().take().unwrap();
            let reused = host_old.into_consumers().unwrap();
            let inv_b = SupportedContentInventory::new(
                lifetime_c,
                ContentTransactionLimits::default(),
                specs_c,
            )
            .unwrap();
            let mut host_b = ContentTransactionHost::new(inv_b, reused).unwrap();
            let batch_b = host_b.validate_content(1, &snaps_b).unwrap();
            host_b.commit_atomically(1, batch_b).unwrap();
            *cell.borrow_mut() = Some(host_b);
        });
    }));
    assert!(
        matches!(
            rt_tx.encode_outbound_merchant_offers(&pkt),
            Err(Error::State(_))
        ),
        "outbound second ItemCost must reject a same-label publication swap triggered during result encoding"
    );

    // Bind fresh item + recipes/tags translators to publication B, encode under B, then arm a swap to C during inbound result decode
    let item_tx_b = item_tx.rebind_epoch(1, lifetime.clone()).unwrap();
    let rt_tx_b = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx_b,
        None,
        rt_handles,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    let wire_b = rt_tx_b.encode_outbound_merchant_offers(&pkt).unwrap();
    assert_ne!(wire_a, wire_b);
    let lifetime_c2 = lifetime.clone();
    let specs_c2 = specs;
    let snaps_c = make_snaps(200);
    *swap_action.lock().unwrap() = Some(Box::new(move || {
        MERCHANT_SWAP_HOST.with(|cell| {
            let host_old = cell.borrow_mut().take().unwrap();
            let reused = host_old.into_consumers().unwrap();
            let inv_c = SupportedContentInventory::new(
                lifetime_c2,
                ContentTransactionLimits::default(),
                specs_c2,
            )
            .unwrap();
            let mut host_c = ContentTransactionHost::new(inv_c, reused).unwrap();
            let batch_c = host_c.validate_content(1, &snaps_c).unwrap();
            host_c.commit_atomically(1, batch_c).unwrap();
            *cell.borrow_mut() = Some(host_c);
        });
    }));
    assert!(
        matches!(
            rt_tx_b.decode_inbound_merchant_offers(&wire_b),
            Err(Error::State(_))
        ),
        "inbound second ItemCost must reject a same-label publication swap triggered during result decoding"
    );
    MERCHANT_SWAP_HOST.with(|cell| {
        let _ = cell.borrow_mut().take();
    });
}

#[test]
fn post_activation_verification_failure_restores_incumbent_on_shared_endpoints() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionLimits, ContentTransactionState, PublishedRegistryTable,
    };

    struct FailingVerifyConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for FailingVerifyConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, _epoch: u64, _publication_id: u64) -> Result<()> {
            Err(Error::State(
                "simulated post-activation verification failure",
            ))
        }
    }

    let lifetime = ContentLifetime::baseline(1, "verify-fail-restore").unwrap();
    let def = BlockDefinition::new("minecraft:stone", 1, 0, vec![], false, None).unwrap();
    let fp = def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![def]).unwrap();
    let layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let blk_in =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "v:blk_in").unwrap();
    let blk_out =
        PacketPath::new(ContentDomain::Block, PacketDirection::Outbound, "v:blk_out").unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "v:item_in").unwrap();
    let item_out =
        PacketPath::new(ContentDomain::Item, PacketDirection::Outbound, "v:item_out").unwrap();
    let fail_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "v:fail_in",
    )
    .unwrap();
    let fail_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "v:fail_out",
    )
    .unwrap();

    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(layout.clone()),
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog,
            ServerStateLayout::Explicit(layout),
        )
        .unwrap(),
    );
    let shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());

    let make_inv = |with_fail: bool, item_local_id: u32| {
        let mut specs = vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                vec![blk_in.clone(), blk_out.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::Item,
                true,
                vec![item_in.clone(), item_out.clone()],
                vec![
                    ContentEntrySpec::both_ways("minecraft:stone", item_local_id, 0x1, "item")
                        .unwrap(),
                ],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ];
        if with_fail {
            specs.push(
                SupportedRegistrySpec::new(
                    ContentDomain::RecipeType,
                    true,
                    vec![fail_in.clone(), fail_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x2, "rt").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
        }
        SupportedContentInventory::new(lifetime.clone(), ContentTransactionLimits::default(), specs)
            .unwrap()
    };

    let mut snaps = BTreeMap::new();
    let stone_ids = BTreeMap::from([(0, id("minecraft:stone"))]);
    snaps.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: stone_ids.clone(),
            aliases: BTreeMap::new(),
        },
    );
    snaps.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: stone_ids,
            aliases: BTreeMap::new(),
        },
    );

    // Construct both hosts while shared endpoints are clean.
    let mut host_a = ContentTransactionHost::new(
        make_inv(false, 100),
        vec![
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
        ],
    )
    .unwrap();
    let mut host_b = ContentTransactionHost::new(
        make_inv(true, 200),
        vec![
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(FailingVerifyConsumer {
                inner: PacketPathEndpoint::new(fail_in),
            }),
            Box::new(PacketPathEndpoint::new(fail_out)),
        ],
    )
    .unwrap();

    // Host A commits incumbent tables on shared block and item endpoints.
    let batch_a = host_a.validate_content(1, &snaps).unwrap();
    host_a.commit_atomically(1, batch_a).unwrap();
    assert_eq!(host_a.state(), ContentTransactionState::Published);

    // Host B activates on the same shared endpoints + FailingVerifyConsumer.
    let mut snaps_b = snaps;
    snaps_b.insert(
        id(REGISTRY_RECIPE_TYPE),
        Snapshot {
            registry: id(REGISTRY_RECIPE_TYPE),
            ids: BTreeMap::from([(0, id("minecraft:crafting"))]),
            aliases: BTreeMap::new(),
        },
    );
    let batch_b = host_b.validate_content(1, &snaps_b).unwrap();
    let err = host_b.commit_atomically(1, batch_b).unwrap_err();
    assert!(matches!(err, Error::State(_)));
    assert_eq!(host_b.state(), ContentTransactionState::Poisoned);

    // Host A's incumbent tables must be restored on BOTH shared endpoints.
    assert_eq!(host_a.state(), ContentTransactionState::Published);
    assert_eq!(
        shared_item_in
            .translate_inbound(1, &lifetime, 0)
            .unwrap()
            .local_id,
        100
    );
    assert!(shared_blk_in
        .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
        .is_ok());
}

#[test]
fn competing_host_stage_rejection_preserves_other_hosts_pending_publication() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionLimits, ContentTransactionState, PreparedContentBatch,
        PublishedRegistryTable,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    type PendingHostA = Rc<RefCell<Option<(ContentTransactionHost, PreparedContentBatch)>>>;
    type HostAResult = Rc<RefCell<Option<Result<()>>>>;

    struct CompetingCommitObserver {
        inner: PacketPathEndpoint,
        host_a: PendingHostA,
        host_a_result: HostAResult,
    }
    impl ContentPacketPathConsumer for CompetingCommitObserver {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            if let Some((mut host_a, batch_a)) = self.host_a.borrow_mut().take() {
                let res = host_a.commit_atomically(1, batch_a);
                *self.host_a_result.borrow_mut() = Some(res);
            }
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "competing-stage").unwrap();
    let def = BlockDefinition::new("minecraft:stone", 1, 0, vec![], false, None).unwrap();
    let fp = def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![def]).unwrap();
    let layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    // Observer sorts BEFORE shared block and item paths so it runs during B's finalize
    // while B still holds rollback backups on the shared block & item endpoints.
    let obs_in =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "aaa:obs_in").unwrap();
    let obs_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:obs_out",
    )
    .unwrap();
    let blk_in =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "mmm:blk_in").unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "mmm:blk_out",
    )
    .unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "zzz:item_in").unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "zzz:item_out",
    )
    .unwrap();

    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(layout.clone()),
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(layout),
        )
        .unwrap(),
    );
    let shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());

    let make_inv = |extra_obs: bool, item_local_id: u32| {
        let mut blk_paths = vec![blk_in.clone(), blk_out.clone()];
        if extra_obs {
            blk_paths.push(obs_in.clone());
            blk_paths.push(obs_out.clone());
        }
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    blk_paths,
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways(
                        "minecraft:stone",
                        item_local_id,
                        0x1,
                        "item",
                    )
                    .unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    };

    let host_a = ContentTransactionHost::new(
        make_inv(false, 100),
        vec![
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
        ],
    )
    .unwrap();

    let mut snaps = BTreeMap::new();
    let mut stone_ids = BTreeMap::new();
    stone_ids.insert(0, id("minecraft:stone"));
    snaps.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: stone_ids.clone(),
            aliases: BTreeMap::new(),
        },
    );
    snaps.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: stone_ids,
            aliases: BTreeMap::new(),
        },
    );
    let batch_a = host_a.validate_content(1, &snaps).unwrap();
    let pending_a: PendingHostA = Rc::new(RefCell::new(Some((host_a, batch_a))));
    let host_a_res: HostAResult = Rc::new(RefCell::new(None));

    let mut host_b = ContentTransactionHost::new(
        make_inv(true, 200),
        vec![
            Box::new(CompetingCommitObserver {
                inner: PacketPathEndpoint::new(obs_in),
                host_a: Rc::clone(&pending_a),
                host_a_result: Rc::clone(&host_a_res),
            }),
            Box::new(PacketPathEndpoint::new(obs_out)),
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
        ],
    )
    .unwrap();
    let batch_b = host_b.validate_content(1, &snaps).unwrap();

    // Host B must commit cleanly even though Host A attempted to stage and rolled back.
    host_b.commit_atomically(1, batch_b).unwrap();
    assert_eq!(host_b.state(), ContentTransactionState::Published);
    assert!(matches!(
        host_a_res.borrow().as_ref(),
        Some(Err(Error::State(_)))
    ));
    assert_eq!(
        shared_item_in
            .translate_inbound(1, &lifetime, 0)
            .unwrap()
            .local_id,
        200
    );
    assert!(shared_blk_in
        .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
        .is_ok());
    // Block-only competing-stage variant: ensures Host A directly reaches the
    // shared block path (without failing on Item first) and exercises
    // SharedBlockPathConsumer::rollback_publication.
    let blk_only_life = ContentLifetime::baseline(1, "competing-stage-blk-only").unwrap();
    let blk_only_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);
    let bo_obs_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:bo_obs_in",
    )
    .unwrap();
    let bo_obs_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:bo_obs_out",
    )
    .unwrap();
    let bo_blk_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "zzz:bo_blk_in",
    )
    .unwrap();
    let bo_blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "zzz:bo_blk_out",
    )
    .unwrap();
    let bo_shared_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            bo_blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(blk_only_layout.clone()),
        )
        .unwrap(),
    );
    let bo_shared_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            bo_blk_out.clone(),
            catalog,
            ServerStateLayout::Explicit(blk_only_layout),
        )
        .unwrap(),
    );
    let make_blk_inv = |extra_obs: bool| {
        let mut paths = vec![bo_blk_in.clone(), bo_blk_out.clone()];
        if extra_obs {
            paths.push(bo_obs_in.clone());
            paths.push(bo_obs_out.clone());
        }
        SupportedContentInventory::new(
            blk_only_life.clone(),
            ContentTransactionLimits::default(),
            vec![SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                paths,
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap()],
        )
        .unwrap()
    };
    let blk_snaps = BTreeMap::from([(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: BTreeMap::from([(0, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    )]);
    let bo_host_a = ContentTransactionHost::new(
        make_blk_inv(false),
        vec![
            Box::new(bo_shared_in.clone()),
            Box::new(bo_shared_out.clone()),
        ],
    )
    .unwrap();
    let bo_batch_a = bo_host_a.validate_content(1, &blk_snaps).unwrap();
    let bo_pending_a: PendingHostA = Rc::new(RefCell::new(Some((bo_host_a, bo_batch_a))));
    let bo_res_a: HostAResult = Rc::new(RefCell::new(None));
    let mut bo_host_b = ContentTransactionHost::new(
        make_blk_inv(true),
        vec![
            Box::new(CompetingCommitObserver {
                inner: PacketPathEndpoint::new(bo_obs_in),
                host_a: Rc::clone(&bo_pending_a),
                host_a_result: Rc::clone(&bo_res_a),
            }),
            Box::new(PacketPathEndpoint::new(bo_obs_out)),
            Box::new(bo_shared_in.clone()),
            Box::new(bo_shared_out.clone()),
        ],
    )
    .unwrap();
    let bo_batch_b = bo_host_b.validate_content(1, &blk_snaps).unwrap();
    bo_host_b.commit_atomically(1, bo_batch_b).unwrap();
    assert_eq!(bo_host_b.state(), ContentTransactionState::Published);
    assert!(matches!(
        bo_res_a.borrow().as_ref(),
        Some(Err(Error::State(_)))
    ));
    assert!(bo_shared_in
        .with_consumer(|c| c.translate_state_inbound(1, &blk_only_life, 0))
        .is_ok());
}

#[test]
fn revoking_saved_publication_scrubs_other_hosts_rollback_backup() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionLimits, PublishedRegistryTable,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    struct CloseAAndFailActivate {
        inner: PacketPathEndpoint,
        host_a: Rc<RefCell<Option<ContentTransactionHost>>>,
        close_a: bool,
    }
    impl ContentPacketPathConsumer for CloseAAndFailActivate {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, _epoch: u64) -> Result<()> {
            if self.close_a {
                if let Some(mut a) = self.host_a.borrow_mut().take() {
                    a.close();
                }
            }
            Err(Error::State("forced activation failure on Host B"))
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let run_case = |close_a: bool| {
        let lifetime = ContentLifetime::baseline(1, "scrub-backup").unwrap();
        let def = BlockDefinition::new("minecraft:stone", 1, 0, vec![], false, None).unwrap();
        let fp = def.semantic_fingerprint();
        let catalog = BlockCatalog::new(vec![def]).unwrap();
        let layout = BTreeMap::from([(
            id("minecraft:stone"),
            ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
        )]);

        let blk_in =
            PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "aaa:blk_in").unwrap();
        let blk_out = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "aaa:blk_out",
        )
        .unwrap();
        let item_in =
            PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "bbb:item_in").unwrap();
        let item_out = PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "bbb:item_out",
        )
        .unwrap();
        let fail_in = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Inbound,
            "zzz:fail_in",
        )
        .unwrap();
        let fail_out = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Outbound,
            "zzz:fail_out",
        )
        .unwrap();

        let shared_blk_in = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_in.clone(),
                catalog.clone(),
                ServerStateLayout::Explicit(layout.clone()),
            )
            .unwrap(),
        );
        let shared_blk_out = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_out.clone(),
                catalog.clone(),
                ServerStateLayout::Explicit(layout),
            )
            .unwrap(),
        );
        let shared_item_in = ItemEndpointHandle::new(item_in.clone());
        let shared_item_out = ItemEndpointHandle::new(item_out.clone());

        let inv_a = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    vec![blk_in.clone(), blk_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 101, 0x1, "item").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap();
        let inv_b = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    vec![blk_in.clone(), blk_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 202, 0x1, "item").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::RecipeType,
                    true,
                    vec![fail_in.clone(), fail_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x2, "rt").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap();

        let mut host_a = ContentTransactionHost::new(
            inv_a,
            vec![
                Box::new(shared_blk_in.clone()),
                Box::new(shared_blk_out.clone()),
                Box::new(shared_item_in.clone()),
                Box::new(shared_item_out.clone()),
            ],
        )
        .unwrap();
        let host_a_cell = Rc::new(RefCell::new(None::<ContentTransactionHost>));

        let mut host_b = ContentTransactionHost::new(
            inv_b,
            vec![
                Box::new(shared_blk_in.clone()),
                Box::new(shared_blk_out.clone()),
                Box::new(shared_item_in.clone()),
                Box::new(shared_item_out.clone()),
                Box::new(CloseAAndFailActivate {
                    inner: PacketPathEndpoint::new(fail_in),
                    host_a: Rc::clone(&host_a_cell),
                    close_a,
                }),
                Box::new(PacketPathEndpoint::new(fail_out)),
            ],
        )
        .unwrap();

        let mut snaps_a = BTreeMap::new();
        let mut stone_ids = BTreeMap::new();
        stone_ids.insert(0, id("minecraft:stone"));
        snaps_a.insert(
            id("minecraft:block"),
            Snapshot {
                registry: id("minecraft:block"),
                ids: stone_ids.clone(),
                aliases: BTreeMap::new(),
            },
        );
        snaps_a.insert(
            id("minecraft:item"),
            Snapshot {
                registry: id("minecraft:item"),
                ids: stone_ids,
                aliases: BTreeMap::new(),
            },
        );
        let mut snaps_b = snaps_a.clone();
        let mut rt_ids = BTreeMap::new();
        rt_ids.insert(0, id("minecraft:crafting"));
        snaps_b.insert(
            id(REGISTRY_RECIPE_TYPE),
            Snapshot {
                registry: id(REGISTRY_RECIPE_TYPE),
                ids: rt_ids,
                aliases: BTreeMap::new(),
            },
        );

        let batch_a = host_a.validate_content(1, &snaps_a).unwrap();
        host_a.commit_atomically(1, batch_a).unwrap();
        *host_a_cell.borrow_mut() = Some(host_a);

        let batch_b = host_b.validate_content(1, &snaps_b).unwrap();
        assert!(matches!(
            host_b.commit_atomically(1, batch_b),
            Err(Error::State(_))
        ));

        let item_readable = shared_item_in.translate_inbound(1, &lifetime, 0).is_ok();
        let blk_readable = shared_blk_in
            .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
            .is_ok();
        (item_readable, blk_readable)
    };

    // Case 1: Host A closed during B's commit -> rolling back B must NOT resurrect A.
    assert_eq!(run_case(true), (false, false));
    // Case 2: Host A stayed open -> rolling back B still restores A.
    assert_eq!(run_case(false), (true, true));
}

#[test]
fn decoded_serializer_local_id_mutation_and_outbound_generation_invalidation() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    // 1. Mutating only serializer.local_id on a decoded UpdateRecipesPacket is rejected.
    let pkt_in = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:server_recipe"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let wire_in = rt_tx.encode_outbound_update_recipes(&pkt_in).unwrap();
    let mut decoded_in = rt_tx.decode_inbound_update_recipes(&wire_in).unwrap();
    decoded_in.recipes[0].serializer.local_id = 999_999;
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_in),
        Err(Error::State(_))
    ));
    // Restoring exact decoded local_id succeeds.
    decoded_in.recipes[0].serializer.local_id = 102;
    let idx_in = rt_tx.build_recipe_index(&decoded_in).unwrap();
    assert_eq!(
        idx_in
            .serializer_of(&id("minecraft:server_recipe"))
            .unwrap()
            .local_id,
        102
    );

    // 2. Encoding a new disjoint outbound recipe set B invalidates retained index A immediately.
    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let (_wire_a, idx_a) = rt_tx
        .encode_outbound_update_recipes_and_index(&pkt_a)
        .unwrap();
    let seen_a = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:local_a"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .is_ok());

    // Re-encoding the identical set A preserves active_generation.
    let _wire_a_again = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .is_ok());

    // A failing outbound encode leaves active_generation untouched.
    let bad_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:bad"),
        serializer: lref("minecraft:nonexistent_serializer", 999),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    assert!(rt_tx.encode_outbound_update_recipes(&bad_pkt).is_err());
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .is_ok());

    // Encoding disjoint set B clears active_generation so retained idx_a is rejected.
    let _wire_b = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen_a, &idx_a),
        Err(Error::State(_))
    ));

    // 3. After inbound decode supersedes outbound A, a pending build_local_recipe_index(&pkt_a)
    // cannot overwrite the newer inbound index.
    let _wire_a = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    let wire_b_for_in = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();
    let decoded_b = rt_tx.decode_inbound_update_recipes(&wire_b_for_in).unwrap();
    let idx_b = rt_tx.build_recipe_index(&decoded_b).unwrap();
    assert!(matches!(
        rt_tx.build_local_recipe_index(&pkt_a),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.build_local_recipe_index(&pkt_b),
        Err(Error::State(_))
    ));
    let seen_b = RecipeBookSeenRecipePacket {
        recipe_id: id("minecraft:local_b"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_b, &idx_b)
        .is_ok());
}

#[test]
fn local_index_rebuilds_without_outbound_encode_and_relay_forwarding_preserves_index() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let make_pkt = |recipe_name: &str| {
        UpdateRecipesPacket::new(vec![RecipeHolder {
            id: id(recipe_name),
            serializer: lref("minecraft:crafting_special_armordye", 102),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Misc,
            },
        }])
    };

    let set_a = make_pkt("minecraft:recipe_a");
    let set_b = make_pkt("minecraft:recipe_b");

    // On a fresh translator (no outbound encode yet), build_local_recipe_index(A)
    // does NOT record LatestRecipeUpdate::Outbound(A), so a subsequent local build
    // for a different valid set B succeeds and supersedes index A.
    let local_idx_a = rt_tx.build_local_recipe_index(&set_a).unwrap();
    let local_idx_b = rt_tx.build_local_recipe_index(&set_b).unwrap();
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:recipe_a"),
            },
            &local_idx_a,
        )
        .is_err());
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:recipe_b"),
            },
            &local_idx_b,
        )
        .is_ok());

    // After a real outbound encode of set A, a conflicting local build for B is rejected.
    let wire_a = rt_tx.encode_outbound_update_recipes(&set_a).unwrap();
    assert!(matches!(
        rt_tx.build_local_recipe_index(&set_b),
        Err(Error::State(_))
    ));
    assert!(rt_tx.build_local_recipe_index(&set_a).is_ok());

    // Relay scenario: decode inbound set A, index it, and forward the exact same
    // decoded packet outbound. Both the active index and decoded origin stay valid.
    let decoded_a = rt_tx.decode_inbound_update_recipes(&wire_a).unwrap();
    let relay_idx_a = rt_tx.build_recipe_index(&decoded_a).unwrap();
    let forwarded_wire = rt_tx.encode_outbound_update_recipes(&decoded_a).unwrap();
    assert_eq!(forwarded_wire, wire_a);
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:recipe_a"),
            },
            &relay_idx_a,
        )
        .is_ok());
    let rebuilt_idx_a = rt_tx.build_recipe_index(&decoded_a).unwrap();
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:recipe_a"),
            },
            &rebuilt_idx_a,
        )
        .is_ok());

    // Forwarding a different set B still invalidates the preserved index and decoded origin.
    let _wire_b = rt_tx.encode_outbound_update_recipes(&set_b).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:recipe_a"),
            },
            &rebuilt_idx_a,
        ),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_a),
        Err(Error::State(_))
    ));
}

#[test]
fn custom_callback_publication_revocation_fails_closed_in_packet_codec() {
    use horizon_neoforge_compat::items::{
        CustomComponentCodec, CustomComponentContext, CustomComponentValue, DataComponentEntry,
        DataComponentPatch, DataComponentValue,
    };
    use std::sync::{Arc, Mutex};

    struct RevokeDuringComponentCodec {
        comp_id: Id,
        handles: Arc<Mutex<Vec<ItemEndpointHandle>>>,
    }
    impl CustomComponentCodec for RevokeDuringComponentCodec {
        fn component_id(&self) -> &Id {
            &self.comp_id
        }
        fn decode_inbound(
            &self,
            r: &mut ComponentWireReader<'_>,
            _ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<CustomComponentValue> {
            let b = r.read_u8()?;
            for h in self.handles.lock().unwrap().iter_mut() {
                h.revoke_epoch(1);
            }
            Ok(CustomComponentValue {
                component_id: self.comp_id.clone(),
                local_payload: vec![b],
                nested_stacks: Vec::new(),
                nbt_payloads: Vec::new(),
                holder_sets: Vec::new(),
            })
        }
        fn encode_outbound(
            &self,
            val: &CustomComponentValue,
            w: &mut ComponentWireWriter,
            _ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<()> {
            w.write_u8(*val.local_payload.first().unwrap_or(&0))?;
            for h in self.handles.lock().unwrap().iter_mut() {
                h.revoke_epoch(1);
            }
            Ok(())
        }
    }

    let build_custom_merchant_fixture = |label: &str, revoke: bool| {
        let lifetime = ContentLifetime::baseline(1, label).unwrap();
        let mut specs = Vec::new();
        let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
        let mut item_handles = Vec::new();
        let mut rt_readers = Vec::new();
        for (domain, in_id, out_id, entries, is_item) in [
            (
                ContentDomain::Item,
                "c:item_in",
                "c:item_out",
                vec![
                    ContentEntrySpec::both_ways("minecraft:emerald", 1, 0x11, "i").unwrap(),
                    ContentEntrySpec::both_ways("minecraft:stick", 2, 0x12, "i").unwrap(),
                ],
                true,
            ),
            (
                ContentDomain::DataComponentType,
                "c:comp_in",
                "c:comp_out",
                vec![ContentEntrySpec::both_ways("mymod:revoke_comp", 10, 0x21, "c").unwrap()],
                true,
            ),
            (
                ContentDomain::RecipeType,
                "c:rt_in",
                "c:rt_out",
                vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x31, "rt").unwrap()],
                false,
            ),
            (
                ContentDomain::RecipeSerializer,
                "c:rs_in",
                "c:rs_out",
                vec![ContentEntrySpec::both_ways(
                    "minecraft:crafting_special_armordye",
                    1,
                    0x32,
                    "rs",
                )
                .unwrap()],
                false,
            ),
            (
                ContentDomain::from_registry_id(&id(REGISTRY_MENU)),
                "c:menu_in",
                "c:menu_out",
                vec![ContentEntrySpec::both_ways("minecraft:merchant", 1, 0x33, "m").unwrap()],
                false,
            ),
        ] {
            let p_in = PacketPath::new(domain.clone(), PacketDirection::Inbound, in_id).unwrap();
            let p_out = PacketPath::new(domain.clone(), PacketDirection::Outbound, out_id).unwrap();
            if is_item {
                let h_in = ItemEndpointHandle::new(p_in.clone());
                let h_out = ItemEndpointHandle::new(p_out.clone());
                item_handles.push(h_in.clone());
                item_handles.push(h_out.clone());
                consumers.push(Box::new(h_in));
                consumers.push(Box::new(h_out));
            } else {
                let h_in = RecipesTagsEndpointHandle::new(p_in.clone());
                let h_out = RecipesTagsEndpointHandle::new(p_out.clone());
                rt_readers.push(h_in.reader());
                rt_readers.push(h_out.reader());
                consumers.push(Box::new(h_in));
                consumers.push(Box::new(h_out));
            }
            specs.push(
                SupportedRegistrySpec::new(
                    domain,
                    true,
                    vec![p_in, p_out],
                    entries,
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
        }
        let inv = SupportedContentInventory::new(
            lifetime.clone(),
            horizon_neoforge_compat::content_transaction::ContentTransactionLimits::default(),
            specs,
        )
        .unwrap();
        let mut host = ContentTransactionHost::new(inv, consumers).unwrap();
        let mut snaps = BTreeMap::new();
        snaps.insert(
            id(REGISTRY_ITEM),
            Snapshot {
                registry: id(REGISTRY_ITEM),
                ids: BTreeMap::from([(0, id("minecraft:emerald")), (1, id("minecraft:stick"))]),
                aliases: BTreeMap::new(),
            },
        );
        snaps.insert(
            id(REGISTRY_DATA_COMPONENT_TYPE),
            Snapshot {
                registry: id(REGISTRY_DATA_COMPONENT_TYPE),
                ids: BTreeMap::from([(0, id("mymod:revoke_comp"))]),
                aliases: BTreeMap::new(),
            },
        );
        snaps.insert(
            id(REGISTRY_RECIPE_TYPE),
            Snapshot {
                registry: id(REGISTRY_RECIPE_TYPE),
                ids: BTreeMap::from([(0, id("minecraft:crafting"))]),
                aliases: BTreeMap::new(),
            },
        );
        snaps.insert(
            id(REGISTRY_RECIPE_SERIALIZER),
            Snapshot {
                registry: id(REGISTRY_RECIPE_SERIALIZER),
                ids: BTreeMap::from([(0, id("minecraft:crafting_special_armordye"))]),
                aliases: BTreeMap::new(),
            },
        );
        snaps.insert(
            id(REGISTRY_MENU),
            Snapshot {
                registry: id(REGISTRY_MENU),
                ids: BTreeMap::from([(0, id("minecraft:merchant"))]),
                aliases: BTreeMap::new(),
            },
        );
        let prepared = host.validate_content(1, &snaps).unwrap();
        host.commit_atomically(1, prepared).unwrap();

        let mut item_codecs = CustomComponentRegistry::new();
        item_codecs
            .register(Box::new(RevokeDuringComponentCodec {
                comp_id: id("mymod:revoke_comp"),
                handles: Arc::new(Mutex::new(if revoke {
                    item_handles.clone()
                } else {
                    Vec::new()
                })),
            }))
            .unwrap();
        (lifetime, host, item_handles, rt_readers, item_codecs)
    };

    let mut patch = DataComponentPatch::default();
    patch.added.push(DataComponentEntry {
        component_type: lref("mymod:revoke_comp", 10),
        value: DataComponentValue::Custom(CustomComponentValue {
            component_id: id("mymod:revoke_comp"),
            local_payload: vec![7],
            nested_stacks: Vec::new(),
            nbt_payloads: Vec::new(),
            holder_sets: Vec::new(),
        }),
    });
    let result_stack = NonEmptyItemStack {
        item: lref("minecraft:stick", 2),
        count: 1,
        patch,
    };
    let pkt = MerchantOffersPacket {
        container_id: 1,
        offers: vec![MerchantOffer {
            base_cost_a: ItemCost {
                item: lref("minecraft:emerald", 1),
                count: 1,
                components: vec![],
            },
            result: result_stack,
            cost_b: None,
            out_of_stock: false,
            uses: 0,
            max_uses: 8,
            xp: 1,
            special_price_diff: 0,
            price_multiplier_bits: 0.0f32.to_bits(),
            demand: 0,
        }],
        villager_level: 1,
        villager_xp: 0,
        show_progress: true,
        can_restock: true,
    };

    // 1. Outbound merchant offer with cost_b == None: callback revokes publication
    //    and has no trailing item lookup afterwards; must still fail closed.
    let (life_out, _host_out, item_out, rt_out, codecs_out) =
        build_custom_merchant_fixture("cb-revoke-out", true);
    let item_tx_out = ItemSemanticTranslator::from_endpoints(
        1,
        life_out.clone(),
        ItemCodecLimits::default(),
        item_out,
        codecs_out,
    )
    .unwrap();
    let rt_tx_out = RecipesTagsTranslator::from_endpoints(
        1,
        life_out,
        RecipesTagsLimits::default(),
        &item_tx_out,
        None,
        rt_out,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    assert!(matches!(
        rt_tx_out.encode_outbound_merchant_offers(&pkt),
        Err(Error::State(_))
    ));

    // 2. Inbound merchant offer with cost_b == None: encode cleanly, then decode with
    //    callback revoking publication; must fail closed.
    let (life_enc, _host_enc, item_enc, rt_enc, codecs_enc) =
        build_custom_merchant_fixture("cb-revoke-in-enc", false);
    let item_tx_enc = ItemSemanticTranslator::from_endpoints(
        1,
        life_enc.clone(),
        ItemCodecLimits::default(),
        item_enc,
        codecs_enc,
    )
    .unwrap();
    let rt_tx_enc = RecipesTagsTranslator::from_endpoints(
        1,
        life_enc,
        RecipesTagsLimits::default(),
        &item_tx_enc,
        None,
        rt_enc,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    let wire = rt_tx_enc.encode_outbound_merchant_offers(&pkt).unwrap();

    let (life_dec, _host_dec, item_dec, rt_dec, codecs_dec) =
        build_custom_merchant_fixture("cb-revoke-in-dec", true);
    let item_tx_dec = ItemSemanticTranslator::from_endpoints(
        1,
        life_dec.clone(),
        ItemCodecLimits::default(),
        item_dec,
        codecs_dec,
    )
    .unwrap();
    let rt_tx_dec = RecipesTagsTranslator::from_endpoints(
        1,
        life_dec,
        RecipesTagsLimits::default(),
        &item_tx_dec,
        None,
        rt_dec,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();
    assert!(matches!(
        rt_tx_dec.decode_inbound_merchant_offers(&wire),
        Err(Error::State(_))
    ));
}

#[test]
fn finalize_flag_consumer_passes_while_omitted_finalize_restores_shared_incumbents() {
    use horizon_neoforge_compat::blocks::{
        BlockPathConsumer, ServerBlockStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        ContentTransactionState, PublishedRegistryTable,
    };

    // Part A: Custom consumer that reads `table.publication_id()` in `stage`,
    // sets a completion flag in `finalize_commit`, and checks that flag in
    // `verify_finalized` must pass commit_atomically (verify_activated runs
    // before finalize_commit; verify_finalized runs after).
    struct FinalizeFlagConsumer {
        inner: PacketPathEndpoint,
        staged_pub: Option<u64>,
        finalized_pub: Option<u64>,
    }
    impl ContentPacketPathConsumer for FinalizeFlagConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            let pub_id = table.publication_id();
            self.inner.stage(epoch, table)?;
            self.staged_pub = Some(pub_id);
            Ok(())
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
            self.staged_pub = None;
            self.finalized_pub = None;
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
            if self.staged_pub == Some(publication_id) {
                self.staged_pub = None;
            }
            if self.finalized_pub == Some(publication_id) {
                self.finalized_pub = None;
            }
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
            self.finalized_pub = self.staged_pub;
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
            self.staged_pub = None;
            self.finalized_pub = None;
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
            if self.staged_pub == Some(publication_id) {
                self.staged_pub = None;
            }
            if self.finalized_pub == Some(publication_id) {
                self.finalized_pub = None;
            }
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_clean_state(&self) -> Result<()> {
            self.inner.verify_clean_state()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            if self.finalized_pub != Some(publication_id) {
                return Err(Error::State("finalize_commit flag not set"));
            }
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime_ok = ContentLifetime::baseline(1, "finalize-flag-ok").unwrap();
    let p_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "flag:item_in",
    )
    .unwrap();
    let p_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "flag:item_out",
    )
    .unwrap();
    let inv_ok = SupportedContentInventory::new(
        lifetime_ok.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            vec![p_in.clone(), p_out.clone()],
            vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1111, "i").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let mut host_ok = ContentTransactionHost::new(
        inv_ok,
        vec![
            Box::new(FinalizeFlagConsumer {
                inner: PacketPathEndpoint::new(p_in),
                staged_pub: None,
                finalized_pub: None,
            }),
            Box::new(PacketPathEndpoint::new(p_out)),
        ],
    )
    .unwrap();
    let mut snaps_ok = BTreeMap::new();
    snaps_ok.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: BTreeMap::from([(10, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    let batch_ok = host_ok.validate_content(1, &snaps_ok).unwrap();
    host_ok.commit_atomically(1, batch_ok).unwrap();
    assert_eq!(host_ok.state(), ContentTransactionState::Published);

    // Part B: A wrapper that omits `finalize_commit` (default no-op) while
    // delegating `verify_finalized` to `PacketPathEndpoint` fails post-finalize
    // verification, AND shared item & block endpoints that already executed
    // `finalize_commit` restore Host A's incumbent tables cleanly.
    struct OmittedFinalizeWrapper {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for OmittedFinalizeWrapper {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        // Deliberately implement finalize_commit as a no-op without forwarding to self.inner.
        fn finalize_commit(&mut self, _epoch: u64) {}
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_clean_state(&self) -> Result<()> {
            self.inner.verify_clean_state()
        }
        fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_activated(epoch, publication_id)
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let lifetime = ContentLifetime::baseline(1, "omitted-finalize-shared").unwrap();
    let def = BlockDefinition::new("minecraft:stone", 1, 0, vec![], false, None).unwrap();
    let fp = def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![def]).unwrap();
    let layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let item_in_path =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "a:item_in").unwrap();
    let item_out_path =
        PacketPath::new(ContentDomain::Item, PacketDirection::Outbound, "a:item_out").unwrap();
    let block_in_path =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "b:blk_in").unwrap();
    let block_out_path =
        PacketPath::new(ContentDomain::Block, PacketDirection::Outbound, "b:blk_out").unwrap();
    let extra_in_path = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "z:omitted_in",
    )
    .unwrap();
    let extra_out_path = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "z:omitted_out",
    )
    .unwrap();

    let shared_item_in = ItemEndpointHandle::new(item_in_path.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out_path.clone());
    let shared_block_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            block_in_path.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(layout.clone()),
        )
        .unwrap(),
    );
    let shared_block_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            block_out_path.clone(),
            catalog,
            ServerStateLayout::Explicit(layout),
        )
        .unwrap(),
    );

    let make_inv = |include_extra: bool| {
        let mut specs = vec![
            SupportedRegistrySpec::new(
                ContentDomain::Item,
                true,
                vec![item_in_path.clone(), item_out_path.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1111, "i").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                vec![block_in_path.clone(), block_out_path.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "b").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ];
        if include_extra {
            specs.push(
                SupportedRegistrySpec::new(
                    ContentDomain::RecipeType,
                    true,
                    vec![extra_in_path.clone(), extra_out_path.clone()],
                    vec![
                        ContentEntrySpec::both_ways("minecraft:crafting", 1, 0x2222, "r").unwrap(),
                    ],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
        }
        SupportedContentInventory::new(lifetime.clone(), ContentTransactionLimits::default(), specs)
            .unwrap()
    };

    let mut host_a = ContentTransactionHost::new(
        make_inv(false),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_block_in.clone()),
            Box::new(shared_block_out.clone()),
        ],
    )
    .unwrap();
    let mut host_b = ContentTransactionHost::new(
        make_inv(true),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_block_in.clone()),
            Box::new(shared_block_out.clone()),
            Box::new(OmittedFinalizeWrapper {
                inner: PacketPathEndpoint::new(extra_in_path.clone()),
            }),
            Box::new(PacketPathEndpoint::new(extra_out_path.clone())),
        ],
    )
    .unwrap();

    let mut snaps_a = BTreeMap::new();
    snaps_a.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: BTreeMap::from([(100, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    snaps_a.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: BTreeMap::from([(0, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    let batch_a = host_a.validate_content(1, &snaps_a).unwrap();
    host_a.commit_atomically(1, batch_a).unwrap();
    assert_eq!(host_a.state(), ContentTransactionState::Published);

    let mut snaps_b = BTreeMap::new();
    snaps_b.insert(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: BTreeMap::from([(200, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    snaps_b.insert(
        id("minecraft:block"),
        Snapshot {
            registry: id("minecraft:block"),
            ids: BTreeMap::from([(0, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    );
    snaps_b.insert(
        id("minecraft:recipe_type"),
        Snapshot {
            registry: id("minecraft:recipe_type"),
            ids: BTreeMap::from([(5, id("minecraft:crafting"))]),
            aliases: BTreeMap::new(),
        },
    );
    let batch_b = host_b.validate_content(2, &snaps_b).unwrap();
    assert_eq!(
        host_b.commit_atomically(2, batch_b),
        Err(Error::State(
            "packet path endpoint did not complete finalize_commit cleanly"
        ))
    );
    assert_eq!(host_b.state(), ContentTransactionState::Poisoned);

    // Host A remains Published AND both shared item and block endpoints MUST
    // have restored Host A's epoch-1 incumbent tables (not cleared to None).
    assert_eq!(host_a.state(), ContentTransactionState::Published);
    assert_eq!(shared_item_in.active_epoch(), Some(1));
    assert_eq!(shared_item_out.active_epoch(), Some(1));
    assert_eq!(
        shared_item_in
            .translate_inbound(1, &lifetime, 100)
            .unwrap()
            .id,
        id("minecraft:stone")
    );
    assert_eq!(
        shared_block_in
            .with_consumer(|c| Ok(c.active_epoch()))
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        shared_block_out
            .with_consumer(|c| Ok(c.active_epoch()))
            .unwrap(),
        Some(1)
    );
}

#[test]
fn combined_encode_and_index_authored_same_membership_and_first_local_encode_preserves_index() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_a1 = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:same_id"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_a2_edited = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:same_id"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Equipment,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:other_id"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);

    // 1. Fresh translator: build_local_recipe_index(A) then encode_outbound_update_recipes(A)
    //    MUST preserve the active index A; encoding disjoint B MUST invalidate index A.
    let idx_a = rt_tx.build_local_recipe_index(&pkt_a1).unwrap();
    let wire_a = rt_tx.encode_outbound_update_recipes(&pkt_a1).unwrap();
    let seen_a = RecipeBookSeenRecipePacket {
        recipe_id: id("example:same_id"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .is_ok());

    let _wire_b = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen_a, &idx_a),
        Err(Error::State(_))
    ));

    // 2. After decoding inbound A, authoring a local packet with the same recipe ID
    //    and serializer (edited body) and calling encode_outbound_update_recipes_and_index
    //    MUST succeed and return both bytes and a working RecipeIndex.
    let decoded_a = rt_tx.decode_inbound_update_recipes(&wire_a).unwrap();
    let (wire_edited, idx_edited) = rt_tx
        .encode_outbound_update_recipes_and_index(&pkt_a2_edited)
        .unwrap();
    assert!(!wire_edited.is_empty());
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_edited)
        .is_ok());
    // Prior decoded inbound packet is now superseded by the authored outbound update.
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded_a),
        Err(Error::State(_))
    ));

    // 3. Plain encode_outbound_update_recipes with a changed recipe body under the same
    //    recipe ID and serializer MUST retire the prior active index (idx_edited),
    //    reject re-indexing the stale definition, and allow indexing the new definition.
    let _wire_a1_plain = rt_tx.encode_outbound_update_recipes(&pkt_a1).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen_a, &idx_edited),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.build_local_recipe_index(&pkt_a2_edited),
        Err(Error::State(_))
    ));
    let idx_a1_new = rt_tx.build_local_recipe_index(&pkt_a1).unwrap();
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a1_new)
        .is_ok());

    // 4. After indexing an inbound UpdateRecipesPacket, plain encode_outbound_update_recipes
    //    with an authored packet MUST retire the inbound index even when IDs/bodies match.
    let decoded_a2 = rt_tx.decode_inbound_update_recipes(&wire_a).unwrap();
    let idx_in = rt_tx.build_recipe_index(&decoded_a2).unwrap();
    let _wire_authored_over_in = rt_tx.encode_outbound_update_recipes(&pkt_a1).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen_a, &idx_in),
        Err(Error::State(_))
    ));
}

#[test]
fn rejected_recipe_codec_preserves_last_accepted_recipe_index() {
    use horizon_neoforge_compat::content_transaction::PublishedRegistryTable;
    use std::sync::{Arc, Mutex};

    let mut h1 = build_harness(1);
    commit_epoch(&mut h1, 1, 0);

    let armed = Arc::new(Mutex::new(false));
    let item_in_handle = h1
        .item_handles
        .iter()
        .find(|e| {
            e.path().direction == PacketDirection::Inbound && e.path().domain == ContentDomain::Item
        })
        .unwrap()
        .clone();
    let item_out_handle = h1
        .item_handles
        .iter()
        .find(|e| {
            e.path().direction == PacketDirection::Outbound
                && e.path().domain == ContentDomain::Item
        })
        .unwrap()
        .clone();

    struct StageUnfinalizedCallback {
        serializer_id: Id,
        item_in: ItemEndpointHandle,
        item_out: ItemEndpointHandle,
        lifetime: ContentLifetime,
        armed: Arc<Mutex<bool>>,
        pending_rollback: Arc<Mutex<Option<(ItemEndpointHandle, u64)>>>,
    }
    impl CustomRecipeSerializerCodec for StageUnfinalizedCallback {
        fn serializer_id(&self) -> &Id {
            &self.serializer_id
        }
        fn decode_inbound(
            &self,
            r: &mut ComponentWireReader<'_>,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<CustomRecipeValue> {
            let b = r.read_u8()?;
            CustomRecipeValue::new(vec![b])
        }
        fn encode_outbound(
            &self,
            value: &CustomRecipeValue,
            w: &mut ComponentWireWriter,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<()> {
            w.write_u8(*value.as_bytes().first().unwrap_or(&0))?;
            if *self.armed.lock().unwrap() {
                struct CaptureTableConsumer {
                    inner: ItemEndpointHandle,
                    captured: Arc<Mutex<Option<PublishedRegistryTable>>>,
                }
                impl ContentPacketPathConsumer for CaptureTableConsumer {
                    fn path(&self) -> &PacketPath {
                        self.inner.path()
                    }
                    fn stage(&mut self, _epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
                        *self.captured.lock().unwrap() = Some(table.clone());
                        Err(Error::State("stop after capture"))
                    }
                    fn activate(&mut self, _epoch: u64) -> Result<()> {
                        unreachable!()
                    }
                    fn rollback(&mut self, _epoch: u64) {}
                    fn rollback_publication(&mut self, _epoch: u64, _publication_id: u64) {}
                    fn finalize_commit(&mut self, _epoch: u64) {}
                    fn revoke_epoch(&mut self, _epoch: u64) {}
                    fn revoke_publication(&mut self, _epoch: u64, _publication_id: u64) {}
                    fn active_epoch(&self) -> Option<u64> {
                        None
                    }
                    fn verify_clean_state(&self) -> Result<()> {
                        Ok(())
                    }
                    fn verify_finalized(&self, _epoch: u64, _publication_id: u64) -> Result<()> {
                        Ok(())
                    }
                }
                let inv = SupportedContentInventory::new(
                    self.lifetime.clone(),
                    ContentTransactionLimits::default(),
                    vec![SupportedRegistrySpec::new(
                        ContentDomain::Item,
                        true,
                        vec![self.item_in.path().clone(), self.item_out.path().clone()],
                        vec![
                            ContentEntrySpec::both_ways("minecraft:stone", 1, 0x1111, "i").unwrap(),
                        ],
                        AliasPolicy::RejectAll,
                    )
                    .unwrap()],
                )
                .unwrap();
                let captured = Arc::new(Mutex::new(None));
                let mut cap_host = ContentTransactionHost::new(
                    inv,
                    vec![
                        Box::new(CaptureTableConsumer {
                            inner: self.item_in.clone(),
                            captured: Arc::clone(&captured),
                        }),
                        Box::new(PacketPathEndpoint::new(self.item_out.path().clone())),
                    ],
                )
                .unwrap();
                let mut snaps = BTreeMap::new();
                snaps.insert(
                    id("minecraft:item"),
                    Snapshot {
                        registry: id("minecraft:item"),
                        ids: BTreeMap::from([(1, id("minecraft:stone"))]),
                        aliases: BTreeMap::new(),
                    },
                );
                let batch = cap_host.validate_content(2, &snaps).unwrap();
                let _ = cap_host.commit_atomically(2, batch);
                let unfinalized_table = captured.lock().unwrap().take().unwrap();
                let mut ep = self.item_in.clone();
                ep.stage(2, &unfinalized_table).unwrap();
                ep.activate(2).unwrap();
                *self.pending_rollback.lock().unwrap() = Some((ep, 2));
            }
            Ok(())
        }
    }

    let pending_rollback = Arc::new(Mutex::new(None));
    let mut custom_codecs = RecipesTagsCustomCodecs::new();
    custom_codecs
        .register_recipe(Box::new(StageUnfinalizedCallback {
            serializer_id: id("create:milling"),
            item_in: item_in_handle,
            item_out: item_out_handle,
            lifetime: h1.lifetime.clone(),
            armed: Arc::clone(&armed),
            pending_rollback: Arc::clone(&pending_rollback),
        }))
        .unwrap();

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h1.lifetime.clone(),
        ItemCodecLimits::default(),
        h1.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h1.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h1.rt_handles.clone(),
        custom_codecs,
    )
    .unwrap();

    // Establish accepted recipe set A and active RecipeIndex A.
    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:set_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let (_wire_a, idx_a) = rt_tx
        .encode_outbound_update_recipes_and_index(&pkt_a)
        .unwrap();

    // Arm the callback so encoding disjoint set B triggers an unfinalized
    // competing activation right before the outer publication check fails.
    *armed.lock().unwrap() = true;
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:set_b"),
        serializer: lref("create:milling", 200),
        body: RecipeBody::Custom(CustomRecipeValue::new(vec![7]).unwrap()),
    }]);
    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&pkt_b),
        Err(Error::State(_))
    ));

    // Roll back the competing unfinalized activation, restoring incumbent epoch 1.
    let (mut ep, ep_num) = pending_rollback
        .lock()
        .unwrap()
        .take()
        .expect("competing activation must have run inside custom recipe codec");
    ep.rollback(ep_num);

    // The previously accepted RecipeIndex A MUST still be valid!
    let seen_a = RecipeBookSeenRecipePacket {
        recipe_id: id("example:set_a"),
    };
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_a, &idx_a)
        .is_ok());
}

#[test]
fn snapshot_backed_recipe_index_invalidates_on_host_revocation() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let snap = h.host.active_snapshot().unwrap().clone();

    let item_tx = ItemSemanticTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        &snap,
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_snapshot(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        &snap,
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:snap_recipe"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let (_wire, idx) = rt_tx
        .encode_outbound_update_recipes_and_index(&pkt)
        .unwrap();
    let seen = RecipeBookSeenRecipePacket {
        recipe_id: id("example:snap_recipe"),
    };
    assert!(rt_tx.encode_outbound_recipe_book_seen(&seen, &idx).is_ok());

    // Revoking epoch 1 on the host MUST invalidate the retained snapshot and
    // reject subsequent RecipeIndex validation and translator construction.
    h.host.revoke_epoch(1);
    assert!(snap.is_revoked());
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(&seen, &idx),
        Err(Error::State(_))
    ));
    assert!(matches!(
        ItemSemanticTranslator::from_snapshot(
            1,
            h.lifetime.clone(),
            ItemCodecLimits::default(),
            &snap,
            CustomComponentRegistry::new(),
        ),
        Err(Error::State(_))
    ));
}

#[test]
fn competing_stage_during_verify_finalized_preserves_incumbent_backups() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::items::ItemEndpointHandle;
    use horizon_neoforge_compat::registry::Snapshot;
    use std::cell::RefCell;
    use std::rc::Rc;

    let lifetime = ContentLifetime::baseline(1, "competing-stage-verify-finalized").unwrap();
    let stone_def = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp = stone_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![stone_def]).unwrap();
    let server_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "aaa:item_in").unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "aaa:item_out",
    )
    .unwrap();
    let blk_in =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "aaa:blk_in").unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:blk_out",
    )
    .unwrap();
    let gate_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "zzz:gate_in",
    )
    .unwrap();
    let gate_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "zzz:gate_out",
    )
    .unwrap();

    let shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());
    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(server_layout.clone()),
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog,
            ServerStateLayout::Explicit(server_layout),
        )
        .unwrap(),
    );

    let make_inv = |with_gate: bool| {
        let mut specs = vec![
            SupportedRegistrySpec::new(
                ContentDomain::Item,
                true,
                vec![item_in.clone(), item_out.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "item").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                vec![blk_in.clone(), blk_out.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ];
        if with_gate {
            specs.push(
                SupportedRegistrySpec::new(
                    ContentDomain::RecipeType,
                    true,
                    vec![gate_in.clone(), gate_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, fp, "rt").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
        }
        SupportedContentInventory::new(lifetime.clone(), ContentTransactionLimits::default(), specs)
            .unwrap()
    };

    let make_snaps = |item_wire_id: i32, with_gate: bool| {
        let mut m = BTreeMap::from([
            (
                id("minecraft:item"),
                Snapshot {
                    registry: id("minecraft:item"),
                    ids: BTreeMap::from([(item_wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:block"),
                Snapshot {
                    registry: id("minecraft:block"),
                    ids: BTreeMap::from([(0, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
        ]);
        if with_gate {
            m.insert(
                id(REGISTRY_RECIPE_TYPE),
                Snapshot {
                    registry: id(REGISTRY_RECIPE_TYPE),
                    ids: BTreeMap::from([(0, id("minecraft:crafting"))]),
                    aliases: BTreeMap::new(),
                },
            );
        }
        m
    };

    // 1. Host A publishes epoch 1 on the shared Item + Block endpoints.
    let mut host_a = ContentTransactionHost::new(
        make_inv(false),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
        ],
    )
    .unwrap();
    let batch_a = host_a.validate_content(1, &make_snaps(10, false)).unwrap();

    // 2. Host C is prepared to stage on the same shared Item + Block endpoints,
    //    then fail staging on its later `zzz:gate_in` path (rolling back C).
    struct FailOnStageConsumer {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for FailOnStageConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, _epoch: u64, _table: &PublishedRegistryTable) -> Result<()> {
            Err(Error::State("simulated Host C stage failure"))
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let host_c = ContentTransactionHost::new(
        make_inv(true),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(FailOnStageConsumer {
                inner: PacketPathEndpoint::new(gate_in.clone()),
            }),
            Box::new(PacketPathEndpoint::new(gate_out.clone())),
        ],
    )
    .unwrap();
    let batch_c = host_c.validate_content(3, &make_snaps(30, true)).unwrap();

    // 3. Host B stages, activates, and finalizes on the shared endpoints, then
    //    inside `verify_finalized` on `zzz:gate_in`, runs Host C (which stages
    //    on shared Item + Block endpoints and rolls back before activation) and
    //    then fails Host B's own `verify_finalized`.
    struct HostBVerifyFailObserver {
        inner: PacketPathEndpoint,
        host_c: Rc<
            RefCell<
                Option<(
                    ContentTransactionHost,
                    horizon_neoforge_compat::content_transaction::PreparedContentBatch,
                )>,
            >,
        >,
    }
    impl ContentPacketPathConsumer for HostBVerifyFailObserver {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, _epoch: u64, _publication_id: u64) -> Result<()> {
            let (mut hc, bc) = self
                .host_c
                .borrow_mut()
                .take()
                .expect("Host C must run during Host B verify_finalized");
            assert_eq!(
                hc.commit_atomically(3, bc),
                Err(Error::State("simulated Host C stage failure"))
            );
            Err(Error::State("simulated Host B verify_finalized failure"))
        }
    }

    let host_c_slot = Rc::new(RefCell::new(Some((host_c, batch_c))));
    let mut host_b = ContentTransactionHost::new(
        make_inv(true),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
            Box::new(HostBVerifyFailObserver {
                inner: PacketPathEndpoint::new(gate_in),
                host_c: Rc::clone(&host_c_slot),
            }),
            Box::new(PacketPathEndpoint::new(gate_out)),
        ],
    )
    .unwrap();
    let batch_b = host_b.validate_content(2, &make_snaps(20, true)).unwrap();
    host_a.commit_atomically(1, batch_a).unwrap();
    assert_eq!(host_a.state(), ContentTransactionState::Published);
    assert_eq!(
        host_b.commit_atomically(2, batch_b),
        Err(Error::State("simulated Host B verify_finalized failure"))
    );
    assert!(host_c_slot.borrow().is_none(), "Host C must have executed");

    // 4. Host B's rollback MUST have restored Host A's incumbent epoch 1 tables
    //    on BOTH the shared PacketPathEndpoint and the shared BlockPathConsumer.
    assert_eq!(
        shared_item_in
            .translate_inbound(1, &lifetime, 10)
            .expect("incumbent Host A item table must be restored")
            .id,
        id("minecraft:stone")
    );
    assert!(shared_blk_in
        .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
        .is_ok());
}

#[test]
fn overlapping_replacements_out_of_order_rollback_restores_incumbent_item_and_block() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::items::ItemEndpointHandle;
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "out-of-order-rollback").unwrap();
    let stone_def = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp = stone_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![stone_def]).unwrap();
    let server_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let item_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "aaa:ooo_item_in",
    )
    .unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "aaa:ooo_item_out",
    )
    .unwrap();
    let blk_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:ooo_blk_in",
    )
    .unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:ooo_blk_out",
    )
    .unwrap();

    let mut shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());
    let mut shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(server_layout.clone()),
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog,
            ServerStateLayout::Explicit(server_layout),
        )
        .unwrap(),
    );

    let make_inv = || {
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "item").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    vec![blk_in.clone(), blk_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    };

    let make_snaps = |item_wire_id: i32| {
        BTreeMap::from([
            (
                id("minecraft:item"),
                Snapshot {
                    registry: id("minecraft:item"),
                    ids: BTreeMap::from([(item_wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:block"),
                Snapshot {
                    registry: id("minecraft:block"),
                    ids: BTreeMap::from([(0, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
        ])
    };

    // Host A publishes epoch 1 on shared Item + Block endpoints.
    let mut host_a = ContentTransactionHost::new(
        make_inv(),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out.clone()),
        ],
    )
    .unwrap();
    let batch_a = host_a.validate_content(1, &make_snaps(10)).unwrap();

    // Commit Host A so epoch 1 is Published and finalized.
    host_a.commit_atomically(1, batch_a).unwrap();
    assert_eq!(host_a.state(), ContentTransactionState::Published);

    // Directly build unfinalized tables B (epoch 2, pub 200) and C (epoch 3, pub 300)
    // via real hosts B and C committing to scratch endpoints that clone the staged tables.
    let cap_item_b = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cap_blk_b = std::sync::Arc::new(std::sync::Mutex::new(None));
    struct CloneOnStage {
        inner: PacketPathEndpoint,
        slot: std::sync::Arc<std::sync::Mutex<Option<PublishedRegistryTable>>>,
    }
    impl ContentPacketPathConsumer for CloneOnStage {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            *self.slot.lock().unwrap() = Some(table.clone());
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, _epoch: u64, _publication_id: u64) -> Result<()> {
            Err(Error::State("keep unfinalized"))
        }
    }

    let mut grab_b = ContentTransactionHost::new(
        make_inv(),
        vec![
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(item_in.clone()),
                slot: std::sync::Arc::clone(&cap_item_b),
            }),
            Box::new(PacketPathEndpoint::new(item_out.clone())),
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(blk_in.clone()),
                slot: std::sync::Arc::clone(&cap_blk_b),
            }),
            Box::new(PacketPathEndpoint::new(blk_out.clone())),
        ],
    )
    .unwrap();
    let bb = grab_b.validate_content(2, &make_snaps(20)).unwrap();
    assert!(grab_b.commit_atomically(2, bb).is_err());
    let tbl_item_b = cap_item_b.lock().unwrap().take().unwrap();
    let tbl_blk_b = cap_blk_b.lock().unwrap().take().unwrap();

    let cap_item_c = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cap_blk_c = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut grab_c = ContentTransactionHost::new(
        make_inv(),
        vec![
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(item_in.clone()),
                slot: std::sync::Arc::clone(&cap_item_c),
            }),
            Box::new(PacketPathEndpoint::new(item_out.clone())),
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(blk_in.clone()),
                slot: std::sync::Arc::clone(&cap_blk_c),
            }),
            Box::new(PacketPathEndpoint::new(blk_out.clone())),
        ],
    )
    .unwrap();
    let bc = grab_c.validate_content(3, &make_snaps(30)).unwrap();
    assert!(grab_c.commit_atomically(3, bc).is_err());
    let tbl_item_c = cap_item_c.lock().unwrap().take().unwrap();
    let tbl_blk_c = cap_blk_c.lock().unwrap().take().unwrap();

    let mut grab_c_same_epoch = ContentTransactionHost::new(
        make_inv(),
        vec![
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(item_in),
                slot: std::sync::Arc::clone(&cap_item_c),
            }),
            Box::new(PacketPathEndpoint::new(item_out)),
            Box::new(CloneOnStage {
                inner: PacketPathEndpoint::new(blk_in),
                slot: std::sync::Arc::clone(&cap_blk_c),
            }),
            Box::new(PacketPathEndpoint::new(blk_out)),
        ],
    )
    .unwrap();
    let bc_same = grab_c_same_epoch
        .validate_content(2, &make_snaps(30))
        .unwrap();
    assert!(grab_c_same_epoch.commit_atomically(2, bc_same).is_err());
    let tbl_item_c_same_epoch = cap_item_c.lock().unwrap().take().unwrap();
    let tbl_blk_c_same_epoch = cap_blk_c.lock().unwrap().take().unwrap();
    assert_ne!(
        tbl_item_b.publication_id(),
        tbl_item_c_same_epoch.publication_id()
    );
    assert_ne!(
        tbl_blk_b.publication_id(),
        tbl_blk_c_same_epoch.publication_id()
    );

    // Exercise BOTH states for C:
    //   (a) finalize_c = false: C is only activated (backup in `rollback_backup`)
    //   (b) finalize_c = true:  C has also run `finalize_commit(...)` (backup in `finalized_rollback_backups`)
    for finalize_c in [false, true] {
        // 1. B stages, activates, and finalizes on shared Item + Block endpoints (still unfinalized).
        shared_item_in.stage(2, &tbl_item_b).unwrap();
        shared_item_in.activate(2).unwrap();
        shared_item_in.finalize_commit(2);
        shared_blk_in.stage(2, &tbl_blk_b).unwrap();
        shared_blk_in.activate(2).unwrap();
        shared_blk_in.finalize_commit(2);

        // 2. While B is still unfinalized, C stages and activates on top of B.
        shared_item_in.stage(3, &tbl_item_c).unwrap();
        shared_item_in.activate(3).unwrap();
        shared_blk_in.stage(3, &tbl_blk_c).unwrap();
        shared_blk_in.activate(3).unwrap();
        if finalize_c {
            shared_item_in.finalize_commit(3);
            shared_blk_in.finalize_commit(3);
        }

        // 3. B rolls back FIRST while C is active (must leave C active and splice A into C's backup).
        shared_item_in.rollback_publication(2, tbl_item_b.publication_id());
        shared_blk_in.rollback_publication(2, tbl_blk_b.publication_id());
        assert_eq!(shared_item_in.active_epoch(), Some(3));
        assert_eq!(shared_blk_in.active_epoch(), Some(3));

        // 4. C rolls back SECOND (must restore incumbent A, NOT unfinalized B!).
        shared_item_in.rollback_publication(3, tbl_item_c.publication_id());
        shared_blk_in.rollback_publication(3, tbl_blk_c.publication_id());

        assert_eq!(
            shared_item_in
                .translate_inbound(1, &lifetime, 10)
                .expect("incumbent Host A item table must be restored after out-of-order rollback")
                .id,
            id("minecraft:stone")
        );
        assert!(shared_blk_in
            .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
            .is_ok());

        // 5. Same A -> B -> C chain when middle publication B is REVOKED
        //    before C rolls back:
        //    - `revoke_publication` arm stages B and C under the SAME epoch (2)
        //      with distinct publication IDs so delegating `revoke_publication`
        //      to `revoke_epoch` would wipe C and fail.
        //    - `revoke_epoch` arm uses distinct epochs (B=2, C=3).
        //    In both arms, B's unrevoked predecessor A must be spliced into C's
        //    backup so C's rollback restores A rather than dropping `active` to `None`.
        for use_revoke_epoch in [false, true] {
            shared_item_in.stage(2, &tbl_item_b).unwrap();
            shared_item_in.activate(2).unwrap();
            shared_item_in.finalize_commit(2);
            shared_blk_in.stage(2, &tbl_blk_b).unwrap();
            shared_blk_in.activate(2).unwrap();
            shared_blk_in.finalize_commit(2);

            let (c_epoch, c_item, c_blk) = if use_revoke_epoch {
                (3, &tbl_item_c, &tbl_blk_c)
            } else {
                (2, &tbl_item_c_same_epoch, &tbl_blk_c_same_epoch)
            };

            shared_item_in.stage(c_epoch, c_item).unwrap();
            shared_item_in.activate(c_epoch).unwrap();
            shared_blk_in.stage(c_epoch, c_blk).unwrap();
            shared_blk_in.activate(c_epoch).unwrap();
            if finalize_c {
                shared_item_in.finalize_commit(c_epoch);
                shared_blk_in.finalize_commit(c_epoch);
            }

            if use_revoke_epoch {
                shared_item_in.revoke_epoch(2);
                shared_blk_in.revoke_epoch(2);
            } else {
                shared_item_in.revoke_publication(2, tbl_item_b.publication_id());
                shared_blk_in.revoke_publication(2, tbl_blk_b.publication_id());
            }
            assert_eq!(shared_item_in.active_epoch(), Some(c_epoch));
            assert_eq!(shared_blk_in.active_epoch(), Some(c_epoch));

            shared_item_in.rollback_publication(c_epoch, c_item.publication_id());
            shared_blk_in.rollback_publication(c_epoch, c_blk.publication_id());

            assert_eq!(
                shared_item_in
                    .translate_inbound(1, &lifetime, 10)
                    .expect("incumbent Host A item table must be restored after middle revocation + C rollback")
                    .id,
                id("minecraft:stone")
            );
            assert!(shared_blk_in
                .with_consumer(|c| c.translate_state_inbound(1, &lifetime, 0))
                .is_ok());
        }
    }
}

#[test]
fn custom_verify_finalized_poisoning_shared_block_lock_fails_commit() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "verify-finalized-poison-block").unwrap();
    let stone_def = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp = stone_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![stone_def]).unwrap();
    let server_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let blk_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:poison_blk_in",
    )
    .unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:poison_blk_out",
    )
    .unwrap();
    // RecipeType sorts AFTER Block in BTreeSet<PacketPath>.
    let gate_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "zzz:poison_gate_in",
    )
    .unwrap();
    let gate_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "zzz:poison_gate_out",
    )
    .unwrap();

    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::Explicit(server_layout.clone()),
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out.clone(),
            catalog,
            ServerStateLayout::Explicit(server_layout),
        )
        .unwrap(),
    );

    struct PoisonBlockOnVerifyFinalized {
        inner: PacketPathEndpoint,
        target: SharedBlockPathConsumer,
    }
    impl ContentPacketPathConsumer for PoisonBlockOnVerifyFinalized {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            // Catch a panic inside SharedBlockPathConsumer::with_consumer so the
            // mutex becomes poisoned while this custom callback still returns Ok(()).
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = self.target.with_consumer(|_| -> Result<()> {
                    panic!("deliberately poison shared block consumer lock");
                });
            }));
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                vec![blk_in, blk_out],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::RecipeType,
                true,
                vec![gate_in.clone(), gate_out.clone()],
                vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, fp, "rt").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();

    let mut host = ContentTransactionHost::new(
        inv,
        vec![
            Box::new(shared_blk_in.clone()),
            Box::new(shared_blk_out),
            Box::new(PoisonBlockOnVerifyFinalized {
                inner: PacketPathEndpoint::new(gate_in),
                target: shared_blk_in.clone(),
            }),
            Box::new(PacketPathEndpoint::new(gate_out)),
        ],
    )
    .unwrap();

    let snaps = BTreeMap::from([
        (
            id("minecraft:block"),
            Snapshot {
                registry: id("minecraft:block"),
                ids: BTreeMap::from([(0, id("minecraft:stone"))]),
                aliases: BTreeMap::new(),
            },
        ),
        (
            id("minecraft:recipe_type"),
            Snapshot {
                registry: id("minecraft:recipe_type"),
                ids: BTreeMap::from([(0, id("minecraft:crafting"))]),
                aliases: BTreeMap::new(),
            },
        ),
    ]);
    let batch = host.validate_content(1, &snaps).unwrap();
    let err = host.commit_atomically(1, batch).expect_err(
        "commit must reject publication when custom verify_finalized poisons a built-in endpoint",
    );
    assert_eq!(err, Error::State("shared block consumer lock poisoned"));
    assert_eq!(host.state(), ContentTransactionState::Poisoned);
}

#[test]
fn stale_decoded_update_recipes_cannot_be_forwarded_outbound() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:recipe_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:recipe_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);

    let wire_a = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    let wire_b = rt_tx.encode_outbound_update_recipes(&pkt_b).unwrap();

    let decoded_a = rt_tx.decode_inbound_update_recipes(&wire_a).unwrap();
    let decoded_b = rt_tx.decode_inbound_update_recipes(&wire_b).unwrap();
    let idx_b = rt_tx.build_recipe_index(&decoded_b).unwrap();

    // Attempting to forward the superseded decoded packet A must fail closed
    // without overwriting inbound tracking or invalidating index B.
    let err = rt_tx
        .encode_outbound_update_recipes(&decoded_a)
        .expect_err("stale decoded UpdateRecipesPacket must be rejected");
    assert!(matches!(err, Error::State(_)));

    // Index B remains valid and usable, and forwarding the latest decoded_b still succeeds.
    assert!(rt_tx.encode_outbound_update_recipes(&decoded_b).is_ok());
    let place = PlaceRecipePacket {
        container_id: 1,
        recipe_id: id("minecraft:recipe_b"),
        shift_down: false,
    };
    let wire = rt_tx.encode_outbound_place_recipe(&place, &idx_b).unwrap();
    let rt_place = rt_tx.decode_inbound_place_recipe(&wire, &idx_b).unwrap();
    assert_eq!(rt_place, place);
}

#[test]
fn standalone_item_translator_pins_publication_across_same_epoch_handoff() {
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentTransactionHost,
        ContentTransactionLimits, PacketDirection, PacketPath, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::items::{
        CustomComponentRegistry, ItemCodecLimits, ItemEndpointHandle, ItemRegistryLookup,
        ItemSemanticTranslator,
    };
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "standalone-item-pin").unwrap();
    let item_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "item_pin:item_in",
    )
    .unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "item_pin:item_out",
    )
    .unwrap();
    let comp_in = PacketPath::new(
        ContentDomain::DataComponentType,
        PacketDirection::Inbound,
        "item_pin:comp_in",
    )
    .unwrap();
    let comp_out = PacketPath::new(
        ContentDomain::DataComponentType,
        PacketDirection::Outbound,
        "item_pin:comp_out",
    )
    .unwrap();

    let h_item_in = ItemEndpointHandle::new(item_in.clone());
    let h_item_out = ItemEndpointHandle::new(item_out.clone());
    let h_comp_in = ItemEndpointHandle::new(comp_in.clone());
    let h_comp_out = ItemEndpointHandle::new(comp_out.clone());

    let make_inv = || {
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![
                        ContentEntrySpec::both_ways("minecraft:stone", 1, 101, "item").unwrap(),
                        ContentEntrySpec::both_ways("minecraft:dirt", 2, 102, "item").unwrap(),
                    ],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::DataComponentType,
                    true,
                    vec![comp_in.clone(), comp_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:damage", 1, 201, "comp").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    };

    let mut host1 = ContentTransactionHost::new(
        make_inv(),
        vec![
            Box::new(h_item_in.clone()),
            Box::new(h_item_out.clone()),
            Box::new(h_comp_in.clone()),
            Box::new(h_comp_out.clone()),
        ],
    )
    .unwrap();
    let snaps1 = BTreeMap::from([
        (
            id("minecraft:item"),
            Snapshot {
                registry: id("minecraft:item"),
                ids: BTreeMap::from([(10, id("minecraft:stone")), (20, id("minecraft:dirt"))]),
                aliases: BTreeMap::new(),
            },
        ),
        (
            id("minecraft:data_component_type"),
            Snapshot {
                registry: id("minecraft:data_component_type"),
                ids: BTreeMap::from([(1, id("minecraft:damage"))]),
                aliases: BTreeMap::new(),
            },
        ),
    ]);
    let b1 = host1.validate_content(1, &snaps1).unwrap();
    host1.commit_atomically(1, b1).unwrap();

    // Standalone ItemSemanticTranslator pinned to Host 1's publication at (epoch 1, lifetime).
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime.clone(),
        ItemCodecLimits::default(),
        vec![h_item_in, h_item_out, h_comp_in, h_comp_out],
        CustomComponentRegistry::new(),
    )
    .unwrap();
    assert_eq!(
        item_tx.translate_inbound("minecraft:item", 10).unwrap().id,
        id("minecraft:stone")
    );

    // Close Host 1 and hand off consumers to Host 2 under the SAME (epoch 1, lifetime)
    // with swapped wire IDs (10 -> minecraft:dirt).
    let consumers = host1.into_consumers().unwrap();
    let mut host2 = ContentTransactionHost::new(make_inv(), consumers).unwrap();
    let snaps2 = BTreeMap::from([
        (
            id("minecraft:item"),
            Snapshot {
                registry: id("minecraft:item"),
                ids: BTreeMap::from([(10, id("minecraft:dirt")), (20, id("minecraft:stone"))]),
                aliases: BTreeMap::new(),
            },
        ),
        (
            id("minecraft:data_component_type"),
            Snapshot {
                registry: id("minecraft:data_component_type"),
                ids: BTreeMap::from([(1, id("minecraft:damage"))]),
                aliases: BTreeMap::new(),
            },
        ),
    ]);
    let b2 = host2.validate_content(1, &snaps2).unwrap();
    host2.commit_atomically(1, b2).unwrap();

    // Retained standalone ItemSemanticTranslator MUST fail closed instead of
    // silently reading Host 2's remapped wire ID 10 -> minecraft:dirt.
    assert!(matches!(
        item_tx.translate_inbound("minecraft:item", 10),
        Err(Error::State(_))
    ));

    // Explicit rebind_epoch adopts Host 2's publication cleanly.
    let item_tx2 = item_tx.rebind_epoch(1, lifetime).unwrap();
    assert_eq!(
        item_tx2.translate_inbound("minecraft:item", 10).unwrap().id,
        id("minecraft:dirt")
    );
}

#[test]
fn decoded_recipe_body_mutation_rejected_by_relay_and_index() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:armor_dye"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let wire = rt_tx.encode_outbound_update_recipes(&pkt).unwrap();
    let mut decoded = rt_tx.decode_inbound_update_recipes(&wire).unwrap();

    // Mutate only the recipe body while keeping id and serializer unchanged.
    decoded.recipes[0].body = RecipeBody::SpecialCrafting {
        category: CraftingBookCategory::Building,
    };

    assert!(matches!(
        rt_tx.encode_outbound_update_recipes(&decoded),
        Err(Error::State(_))
    ));
    assert!(matches!(
        rt_tx.build_recipe_index(&decoded),
        Err(Error::State(_))
    ));
}

#[test]
fn panicking_or_flipping_is_builtin_endpoint_preserves_rollback_and_verify_once() {
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, ContentTransactionState, PacketDirection,
        PacketPath, PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::items::ItemEndpointHandle;
    use horizon_neoforge_compat::registry::Snapshot;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let lifetime = ContentLifetime::baseline(1, "classifier-panic-and-flip").unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "cls:item_in").unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "cls:item_out",
    )
    .unwrap();
    let gate_in = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Inbound,
        "cls:gate_in",
    )
    .unwrap();
    let gate_out = PacketPath::new(
        ContentDomain::RecipeType,
        PacketDirection::Outbound,
        "cls:gate_out",
    )
    .unwrap();

    let shared_item_in = ItemEndpointHandle::new(item_in.clone());
    let shared_item_out = ItemEndpointHandle::new(item_out.clone());

    let make_inv = |with_gate: bool| {
        let mut specs = vec![SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            vec![item_in.clone(), item_out.clone()],
            vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 101, "item").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap()];
        if with_gate {
            specs.push(
                SupportedRegistrySpec::new(
                    ContentDomain::RecipeType,
                    true,
                    vec![gate_in.clone(), gate_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:crafting", 1, 202, "rt").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            );
        }
        SupportedContentInventory::new(lifetime.clone(), ContentTransactionLimits::default(), specs)
            .unwrap()
    };

    let make_snaps = |item_wire: i32, with_gate: bool| {
        let mut m = BTreeMap::from([(
            id("minecraft:item"),
            Snapshot {
                registry: id("minecraft:item"),
                ids: BTreeMap::from([(item_wire, id("minecraft:stone"))]),
                aliases: BTreeMap::new(),
            },
        )]);
        if with_gate {
            m.insert(
                id("minecraft:recipe_type"),
                Snapshot {
                    registry: id("minecraft:recipe_type"),
                    ids: BTreeMap::from([(0, id("minecraft:crafting"))]),
                    aliases: BTreeMap::new(),
                },
            );
        }
        m
    };

    // Host A establishes incumbent epoch 1.
    let mut host_a = ContentTransactionHost::new(
        make_inv(false),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
        ],
    )
    .unwrap();
    let batch_a = host_a.validate_content(1, &make_snaps(10, false)).unwrap();

    // Part 1: A custom consumer whose `is_builtin_endpoint()` panics MUST roll
    // back Host B, restore Host A's incumbent epoch 1, and poison Host B.
    struct PanicClassifier {
        inner: PacketPathEndpoint,
    }
    impl ContentPacketPathConsumer for PanicClassifier {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
        fn is_builtin_endpoint(&self) -> bool {
            panic!("simulated classifier panic");
        }
    }

    let mut host_b = ContentTransactionHost::new(
        make_inv(true),
        vec![
            Box::new(shared_item_in.clone()),
            Box::new(shared_item_out.clone()),
            Box::new(PanicClassifier {
                inner: PacketPathEndpoint::new(gate_in.clone()),
            }),
            Box::new(PacketPathEndpoint::new(gate_out.clone())),
        ],
    )
    .unwrap();
    let batch_b = host_b.validate_content(2, &make_snaps(20, true)).unwrap();
    host_a.commit_atomically(1, batch_a).unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = host_b.commit_atomically(2, batch_b);
    }));
    assert!(panicked.is_err());
    assert_eq!(host_b.state(), ContentTransactionState::Poisoned);
    assert_eq!(
        shared_item_in
            .translate_inbound(1, &lifetime, 10)
            .expect("incumbent Host A must be restored after classifier panic")
            .id,
        id("minecraft:stone")
    );

    // Part 2: A non-deterministic `is_builtin_endpoint()` that flips every call
    // MUST still have `verify_finalized` invoked exactly once.
    let classifier_calls = std::sync::Arc::new(AtomicUsize::new(0));
    let verify_calls = std::sync::Arc::new(AtomicUsize::new(0));
    struct FlippingClassifier {
        inner: PacketPathEndpoint,
        flip: AtomicBool,
        classifier_calls: std::sync::Arc<AtomicUsize>,
        verify_calls: std::sync::Arc<AtomicUsize>,
    }
    impl ContentPacketPathConsumer for FlippingClassifier {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.verify_calls.fetch_add(1, Ordering::SeqCst);
            self.inner.verify_finalized(epoch, publication_id)
        }
        fn is_builtin_endpoint(&self) -> bool {
            self.classifier_calls.fetch_add(1, Ordering::SeqCst);
            !self.flip.fetch_xor(true, Ordering::SeqCst)
        }
    }

    let mut host_c = ContentTransactionHost::new(
        make_inv(true),
        vec![
            Box::new(PacketPathEndpoint::new(item_in)),
            Box::new(PacketPathEndpoint::new(item_out)),
            Box::new(FlippingClassifier {
                inner: PacketPathEndpoint::new(gate_in),
                flip: AtomicBool::new(false),
                classifier_calls: std::sync::Arc::clone(&classifier_calls),
                verify_calls: std::sync::Arc::clone(&verify_calls),
            }),
            Box::new(PacketPathEndpoint::new(gate_out)),
        ],
    )
    .unwrap();
    let batch_c = host_c.validate_content(3, &make_snaps(30, true)).unwrap();
    host_c.commit_atomically(3, batch_c).unwrap();
    assert_eq!(classifier_calls.load(Ordering::SeqCst), 1);
    assert_eq!(verify_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn edited_decoded_update_recipes_rejected_before_custom_codec_runs() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct CountingCustomCodec {
        serializer_id: Id,
        encode_calls: Arc<AtomicUsize>,
    }

    impl CustomRecipeSerializerCodec for CountingCustomCodec {
        fn serializer_id(&self) -> &Id {
            &self.serializer_id
        }

        fn decode_inbound(
            &self,
            r: &mut ComponentWireReader<'_>,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<CustomRecipeValue> {
            let len = r.read_varint()? as usize;
            let bytes = r.read_bytes(len)?.to_vec();
            CustomRecipeValue::new(bytes)
        }

        fn encode_outbound(
            &self,
            value: &CustomRecipeValue,
            w: &mut ComponentWireWriter,
            _ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<()> {
            self.encode_calls.fetch_add(1, Ordering::SeqCst);
            w.write_varint(value.as_bytes().len() as i32)?;
            for &b in value.as_bytes() {
                w.write_u8(b)?;
            }
            Ok(())
        }
    }

    let encode_calls = Arc::new(AtomicUsize::new(0));
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let mut codecs = RecipesTagsCustomCodecs::new();
    codecs
        .register_recipe(Box::new(CountingCustomCodec {
            serializer_id: id("create:milling"),
            encode_calls: Arc::clone(&encode_calls),
        }))
        .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        codecs,
    )
    .unwrap();

    let authored = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("create:milling_test"),
        serializer: lref("create:milling", 200),
        body: RecipeBody::Custom(CustomRecipeValue::new(vec![1, 2, 3]).unwrap()),
    }]);
    let wire = rt_tx.encode_outbound_update_recipes(&authored).unwrap();
    assert_eq!(encode_calls.load(Ordering::SeqCst), 1);

    let mut decoded = rt_tx.decode_inbound_update_recipes(&wire).unwrap();
    decoded.recipes[0].body = RecipeBody::Custom(CustomRecipeValue::new(vec![9, 9, 9]).unwrap());

    let err = rt_tx.encode_outbound_update_recipes(&decoded).unwrap_err();
    assert!(
        matches!(err, Error::State(_)),
        "expected State error rejecting edited decoded packet, got {err:?}"
    );
    assert_eq!(
        encode_calls.load(Ordering::SeqCst),
        1,
        "custom recipe codec must not run when rejecting an edited decoded packet"
    );
}

#[test]
fn block_with_consumer_callback_can_revoke_disjoint_item_while_block_host_mutates() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerStateLayout,
        SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        SupportedContentInventory, SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::items::ItemEndpointHandle;
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "disjoint-lock-order-test").unwrap();
    let blk_in_path =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "dl:blk_in").unwrap();
    let blk_out_path = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "dl:blk_out",
    )
    .unwrap();
    let item_in_path =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "dl:item_in").unwrap();
    let item_out_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "dl:item_out",
    )
    .unwrap();

    let air_def = BlockDefinition::new("minecraft:air", 0, 0, vec![], true, None).unwrap();
    let air_fp = air_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![air_def]).unwrap();
    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in_path.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out_path.clone(),
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let disjoint_item_in = ItemEndpointHandle::new(item_in_path.clone());
    let disjoint_item_out = ItemEndpointHandle::new(item_out_path.clone());

    let blk_inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            vec![blk_in_path, blk_out_path],
            vec![ContentEntrySpec::both_ways("minecraft:air", 0, air_fp, "blk").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    use horizon_neoforge_compat::content_transaction::PublishedRegistryTable;
    use std::sync::mpsc;
    use std::time::Duration;

    struct RevokeSignalConsumer {
        inner: SharedBlockPathConsumer,
        on_revoke_enter: mpsc::SyncSender<()>,
    }

    impl ContentPacketPathConsumer for RevokeSignalConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            let _ = self.on_revoke_enter.send(());
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            let _ = self.on_revoke_enter.send(());
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_clean_state(&self) -> Result<()> {
            self.inner.verify_clean_state()
        }
        fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_activated(epoch, publication_id)
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)
        }
    }

    let (revoke_enter_tx, revoke_enter_rx) = mpsc::sync_channel::<()>(1);
    let (blk_committed_tx, blk_committed_rx) = mpsc::sync_channel::<()>(1);
    let (reader_locked_tx, reader_locked_rx) = mpsc::sync_channel::<()>(1);
    let (done_tx, done_rx) = mpsc::sync_channel::<&'static str>(2);
    let done_r = done_tx.clone();

    let item_inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            vec![item_in_path, item_out_path],
            vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 22, "item").unwrap()],
            AliasPolicy::RejectAll,
        )
        .unwrap()],
    )
    .unwrap();
    let mut item_host = ContentTransactionHost::new(
        item_inv,
        vec![
            Box::new(disjoint_item_in.clone()),
            Box::new(disjoint_item_out.clone()),
        ],
    )
    .unwrap();
    let item_snaps = BTreeMap::from([(
        id("minecraft:item"),
        Snapshot {
            registry: id("minecraft:item"),
            ids: BTreeMap::from([(0, id("minecraft:stone"))]),
            aliases: BTreeMap::new(),
        },
    )]);
    let item_batch = item_host.validate_content(1, &item_snaps).unwrap();
    item_host.commit_atomically(1, item_batch).unwrap();

    let writer_blk_in = shared_blk_in.clone();
    let writer_blk_out = shared_blk_out.clone();
    let writer = std::thread::spawn(move || {
        let mut blk_host = ContentTransactionHost::new(
            blk_inv,
            vec![
                Box::new(RevokeSignalConsumer {
                    inner: writer_blk_in,
                    on_revoke_enter: revoke_enter_tx,
                }),
                Box::new(writer_blk_out),
            ],
        )
        .unwrap();
        let blk_snaps = BTreeMap::from([(
            id("minecraft:block"),
            Snapshot {
                registry: id("minecraft:block"),
                ids: BTreeMap::from([(0, id("minecraft:air"))]),
                aliases: BTreeMap::new(),
            },
        )]);
        let blk_batch = blk_host.validate_content(1, &blk_snaps).unwrap();
        blk_host.commit_atomically(1, blk_batch).unwrap();
        blk_committed_tx.send(()).unwrap();
        reader_locked_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("reader should acquire block mutex");
        blk_host.revoke_epoch(1);
        done_tx.send("writer").unwrap();
    });

    blk_committed_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("writer should commit block host");

    // Thread R holds `shared_blk_in`'s mutex in `with_consumer`, waits for the
    // deterministic hook signaling Thread W has entered `revoke_epoch` on the
    // block endpoint, and then revokes `disjoint_item_in`. Bounded completion
    // checks ensure any deadlock fails the test instead of hanging.
    let reader_blk = shared_blk_in.clone();
    let mut reader_item = disjoint_item_in.clone();
    let reader = std::thread::spawn(move || {
        reader_blk
            .with_consumer(|c| {
                assert_eq!(c.active_epoch(), Some(1));
                reader_locked_tx.send(()).unwrap();
                revoke_enter_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("writer should enter block revoke_epoch");
                reader_item.revoke_epoch(1);
                Ok(())
            })
            .unwrap();
        done_r.send("reader").unwrap();
    });

    for _ in 0..2 {
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("disjoint revoke and with_consumer must not deadlock");
    }
    reader.join().unwrap();
    writer.join().unwrap();
    assert_eq!(shared_blk_in.active_epoch(), None);
    assert_eq!(disjoint_item_in.active_epoch(), None);
}

#[test]
fn mixed_item_block_commit_does_not_deadlock_with_block_with_consumer_item_read_and_hides_unfinalized_block_table(
) {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerStateLayout,
        SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::PublishedRegistryTable;
    use horizon_neoforge_compat::items::ItemEndpointHandle;
    use horizon_neoforge_compat::registry::Snapshot;
    use std::sync::mpsc;
    use std::time::Duration;

    struct PrePass2HookConsumer {
        inner: PacketPathEndpoint,
        start_reader_tx: mpsc::SyncSender<()>,
        reader_holding_block_rx: mpsc::Receiver<()>,
    }

    impl ContentPacketPathConsumer for PrePass2HookConsumer {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_clean_state(&self) -> Result<()> {
            self.inner.verify_clean_state()
        }
        fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_activated(epoch, publication_id)
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            self.inner.verify_finalized(epoch, publication_id)?;
            self.start_reader_tx.send(()).unwrap();
            self.reader_holding_block_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("reader should acquire block mutex before Pass 2");
            Ok(())
        }
    }

    let lifetime = ContentLifetime::baseline(11, "mixed-item-block-lock-test").unwrap();
    let blk_in_path =
        PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "mix:blk_in").unwrap();
    let blk_out_path = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "mix:blk_out",
    )
    .unwrap();
    let item_in_path =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "mix:item_in").unwrap();
    let item_out_path = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "mix:item_out",
    )
    .unwrap();
    let ent_in_path = PacketPath::new(
        ContentDomain::EntityType,
        PacketDirection::Inbound,
        "mix:ent_in",
    )
    .unwrap();
    let ent_out_path = PacketPath::new(
        ContentDomain::EntityType,
        PacketDirection::Outbound,
        "mix:ent_out",
    )
    .unwrap();

    let air_def = BlockDefinition::new("minecraft:air", 0, 0, vec![], true, None).unwrap();
    let air_fp = air_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![air_def]).unwrap();
    let shared_blk_in = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_in_path.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let shared_blk_out = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(
            blk_out_path.clone(),
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap(),
    );
    let item_in = ItemEndpointHandle::new(item_in_path.clone());
    let item_out = ItemEndpointHandle::new(item_out_path.clone());
    let (start_reader_tx, start_reader_rx) = mpsc::sync_channel::<()>(1);
    let (reader_holding_tx, reader_holding_rx) = mpsc::sync_channel::<()>(1);
    let hook_in = PrePass2HookConsumer {
        inner: PacketPathEndpoint::new(ent_in_path.clone()),
        start_reader_tx,
        reader_holding_block_rx: reader_holding_rx,
    };
    let ent_out = PacketPathEndpoint::new(ent_out_path.clone());

    let inv = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                ContentDomain::Block,
                true,
                vec![blk_in_path, blk_out_path],
                vec![ContentEntrySpec::both_ways("minecraft:air", 0, air_fp, "blk").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::Item,
                true,
                vec![item_in_path, item_out_path],
                vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 22, "item").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                ContentDomain::EntityType,
                true,
                vec![ent_in_path, ent_out_path],
                vec![ContentEntrySpec::both_ways("minecraft:pig", 0, 33, "ent").unwrap()],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();

    let (done_tx, done_rx) = mpsc::sync_channel::<&'static str>(2);
    let done_r = done_tx.clone();
    let reader_blk = shared_blk_in.clone();
    let reader_item = item_in.clone();
    let reader_lifetime = lifetime.clone();
    let reader = std::thread::spawn(move || {
        start_reader_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("commit should reach Pass 1 hook");
        reader_blk
            .with_consumer(|c| {
                // Before Pass 2 flips `finalized`, raw `active_table()` must
                // fail closed (`None`) rather than exposing the candidate table.
                assert!(
                    c.active_table().is_none(),
                    "unfinalized block table must not be exposed via active_table()"
                );
                reader_holding_tx.send(()).unwrap();
                std::thread::yield_now();
                let res = reader_item.translate_inbound(1, &reader_lifetime, 0);
                assert!(
                    res.is_err(),
                    "unfinalized item endpoint must reject inbound translation"
                );
                Ok(())
            })
            .unwrap();
        done_r.send("reader").unwrap();
    });

    let commit_blk_in = shared_blk_in.clone();
    let commit_blk_in_check = shared_blk_in.clone();
    let committer = std::thread::spawn(move || {
        let mut host = ContentTransactionHost::new(
            inv,
            vec![
                Box::new(item_in),
                Box::new(item_out),
                Box::new(commit_blk_in),
                Box::new(shared_blk_out),
                Box::new(hook_in),
                Box::new(ent_out),
            ],
        )
        .unwrap();
        let snaps = BTreeMap::from([
            (
                id("minecraft:block"),
                Snapshot {
                    registry: id("minecraft:block"),
                    ids: BTreeMap::from([(0, id("minecraft:air"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:item"),
                Snapshot {
                    registry: id("minecraft:item"),
                    ids: BTreeMap::from([(0, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:entity_type"),
                Snapshot {
                    registry: id("minecraft:entity_type"),
                    ids: BTreeMap::from([(0, id("minecraft:pig"))]),
                    aliases: BTreeMap::new(),
                },
            ),
        ]);
        let batch = host.validate_content(1, &snaps).unwrap();
        host.commit_atomically(1, batch).unwrap();
        assert!(
            commit_blk_in_check
                .with_consumer(|c| Ok(c.active_table().is_some()))
                .unwrap(),
            "finalized block table must be visible after commit_atomically succeeds"
        );
        done_tx.send("committer").unwrap();
    });

    for _ in 0..2 {
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("mixed item+block commit and with_consumer item read must not deadlock");
    }
    reader.join().unwrap();
    committer.join().unwrap();
}

#[test]
fn review_followups_button_varint_audit_local_index_eager_item_pin_and_particle_allowlist() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);
    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::default(),
    )
    .unwrap();

    // 1. ContainerButtonClickPacket.container_id uses VarInt (i32) in MC 1.21.1 (protocol 767):
    //    container_id >= 128 and negative VarInt round-trip cleanly without corrupting button_id.
    let btn_large = ContainerButtonClickPacket {
        container_id: 200,
        button_id: 3,
    };
    let wire_large = rt_tx
        .encode_outbound_container_button_click(&btn_large)
        .unwrap();
    assert_eq!(wire_large, vec![0xc8, 0x01, 0x03]);
    assert_eq!(
        rt_tx
            .decode_inbound_container_button_click(&wire_large)
            .unwrap(),
        btn_large
    );
    let btn_neg = ContainerButtonClickPacket {
        container_id: -1,
        button_id: 7,
    };
    let wire_neg = rt_tx
        .encode_outbound_container_button_click(&btn_neg)
        .unwrap();
    assert_eq!(wire_neg, vec![0xff, 0xff, 0xff, 0xff, 0x0f, 0x07]);
    assert_eq!(
        rt_tx
            .decode_inbound_container_button_click(&wire_neg)
            .unwrap(),
        btn_neg
    );

    // 2. CONTENT_SURFACE_AUDIT includes minecraft:container_close (Play/Inbound)
    //    and neoforge:advanced_container_set_data (Play/Inbound, ExplicitlyRejectedBeforeFinish).
    let close_in = ContentSurfaceGate::lookup(
        "minecraft:container_close",
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::Packet,
    )
    .expect("minecraft:container_close Inbound must be audited");
    assert_eq!(
        close_in.disposition,
        ContentSurfaceDisposition::ImplementedInStep23
    );
    let adv_data = ContentSurfaceGate::lookup(
        "neoforge:advanced_container_set_data",
        Phase::Play,
        PacketDirection::Inbound,
        ContentSurfaceCategory::CustomPayload,
    )
    .expect("neoforge:advanced_container_set_data must be audited");
    assert_eq!(
        adv_data.disposition,
        ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish
    );
    let mut gate = ContentSurfaceGate::new();
    let adv_req = SurfaceRequirement {
        id: id("neoforge:advanced_container_set_data"),
        phase: Phase::Play,
        direction: PacketDirection::Inbound,
        category: ContentSurfaceCategory::CustomPayload,
    };
    assert!(gate.certify_custom(adv_req.clone()).is_err());
    assert!(gate.verify_before_finish(&[adv_req]).is_err());

    // 3. build_local_recipe_index enforces max_recipes and RecipeBody/serializer matching.
    let tight_limits = RecipesTagsLimits {
        max_recipes: 1,
        ..Default::default()
    };
    let tight_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        tight_limits,
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::default(),
    )
    .unwrap();
    let two_recipes = UpdateRecipesPacket::new(vec![
        RecipeHolder {
            id: id("example:r1"),
            serializer: lref("minecraft:crafting_special_armordye", 102),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Misc,
            },
        },
        RecipeHolder {
            id: id("example:r2"),
            serializer: lref("minecraft:crafting_special_armordye", 102),
            body: RecipeBody::SpecialCrafting {
                category: CraftingBookCategory::Misc,
            },
        },
    ]);
    assert!(matches!(
        tight_tx.build_local_recipe_index(&two_recipes),
        Err(Error::Limit(_))
    ));
    let mismatched_body = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("example:bad_match"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    assert!(matches!(
        rt_tx.build_local_recipe_index(&mismatched_body),
        Err(Error::Invalid(_))
    ));

    // 4. ItemSemanticTranslator::from_endpoints fails eagerly when required endpoints
    //    are already active under split hosts (mismatched publications).
    let mut h_split_a = build_harness(1);
    commit_epoch(&mut h_split_a, 1, 0);
    let mut h_split_b = build_harness(1);
    commit_epoch(&mut h_split_b, 1, 0);
    let mut mixed_endpoints: Vec<ItemEndpointHandle> = h_split_a
        .item_handles
        .iter()
        .filter(|ep| ep.path().registry_id().unwrap().as_str() == "minecraft:item")
        .cloned()
        .collect();
    mixed_endpoints.extend(
        h_split_b
            .item_handles
            .iter()
            .filter(|ep| {
                ep.path().registry_id().unwrap().as_str() == "minecraft:data_component_type"
            })
            .cloned(),
    );
    assert!(matches!(
        ItemSemanticTranslator::from_endpoints(
            1,
            h_split_a.lifetime.clone(),
            ItemCodecLimits::default(),
            mixed_endpoints,
            CustomComponentRegistry::new(),
        ),
        Err(Error::State(_))
    ));

    // 5. Unknown minecraft:* particle IDs do not fall through to ParticleDispatch::Simple.
    let bogus_mc_particle = LevelParticlesPacket {
        override_limiter: false,
        x_bits: 0.0f64.to_bits(),
        y_bits: 64.0f64.to_bits(),
        z_bits: 0.0f64.to_bits(),
        x_dist_bits: 0.0f32.to_bits(),
        y_dist_bits: 0.0f32.to_bits(),
        z_dist_bits: 0.0f32.to_bits(),
        max_speed_bits: 0.0f32.to_bits(),
        count: 1,
        particle: ParticleOptions::Simple {
            particle_type: lref("minecraft:not_a_real_particle", 899),
        },
    };
    assert!(matches!(
        rt_tx.encode_outbound_level_particles(&bogus_mc_particle),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn custom_ingredient_nesting_depth_enforced_on_decode_and_encode() {
    struct RecursiveWrapperIngredientCodec(Id);
    impl CustomIngredientCodec for RecursiveWrapperIngredientCodec {
        fn serializer_id(&self) -> &Id {
            &self.0
        }
        fn decode_inbound(
            &self,
            reader: &mut ComponentWireReader<'_>,
            ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<CustomIngredientValue> {
            let inner = ctx.decode_ingredient(reader)?;
            let depth_marker = match inner {
                Ingredient::Vanilla(_) => 0u8,
                Ingredient::Custom { payload, .. } => payload.as_bytes()[0].saturating_add(1),
            };
            CustomIngredientValue::new(vec![depth_marker])
        }
        fn encode_outbound(
            &self,
            value: &CustomIngredientValue,
            writer: &mut ComponentWireWriter,
            ctx: &mut RecipesTagsCustomContext<'_, '_>,
        ) -> Result<()> {
            let remaining = value.as_bytes()[0];
            let inner = if remaining == 0 {
                Ingredient::Vanilla(vec![NonEmptyItemStack {
                    count: 1,
                    item: lref("minecraft:oak_planks", 11),
                    patch: DataComponentPatch::default(),
                }])
            } else {
                Ingredient::Custom {
                    serializer: lref("neoforge:tag_intersection", 300),
                    payload: CustomIngredientValue::new(vec![remaining - 1])?,
                }
            };
            ctx.encode_ingredient(&inner, writer)
        }
    }

    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let make_codecs = || {
        let mut codecs = RecipesTagsCustomCodecs::new();
        codecs
            .register_ingredient(Box::new(RecursiveWrapperIngredientCodec(id(
                "neoforge:tag_intersection",
            ))))
            .unwrap();
        codecs
    };

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();

    let limits_3 = RecipesTagsLimits {
        max_ingredient_depth: 3,
        ..Default::default()
    };
    let rt_tx_3 = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        limits_3,
        &item_tx,
        None,
        h.rt_handles.clone(),
        make_codecs(),
    )
    .unwrap();

    let limits_4 = RecipesTagsLimits {
        max_ingredient_depth: 4,
        ..Default::default()
    };
    let rt_tx_4 = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        limits_4,
        &item_tx,
        None,
        h.rt_handles.clone(),
        make_codecs(),
    )
    .unwrap();

    let make_pkt = |extra_wrappers: u8| {
        UpdateRecipesPacket::new(vec![RecipeHolder {
            id: id("example:nested"),
            serializer: lref("minecraft:crafting_shapeless", 101),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                result: NonEmptyItemStack {
                    count: 1,
                    item: lref("minecraft:oak_planks", 11),
                    patch: DataComponentPatch::default(),
                },
                ingredients: vec![Ingredient::Custom {
                    serializer: lref("neoforge:tag_intersection", 300),
                    payload: CustomIngredientValue::new(vec![extra_wrappers]).unwrap(),
                }],
            },
        }])
    };

    // Depth 3 (2 custom wrappers + 1 vanilla leaf => extra_wrappers = 1) succeeds at limit 3.
    let depth3_pkt = make_pkt(1);
    let depth3_wire = rt_tx_3
        .encode_outbound_update_recipes(&depth3_pkt)
        .expect("depth 3 should encode at max_ingredient_depth = 3");
    let decoded3 = rt_tx_3
        .decode_inbound_update_recipes(&depth3_wire)
        .expect("depth 3 should decode at max_ingredient_depth = 3");
    assert_eq!(decoded3, depth3_pkt);

    // Depth 4 (3 custom wrappers + 1 vanilla leaf => extra_wrappers = 2) succeeds at limit 4,
    // but fails closed on BOTH encode and decode at limit 3.
    let depth4_pkt = make_pkt(2);
    let depth4_wire = rt_tx_4
        .encode_outbound_update_recipes(&depth4_pkt)
        .expect("depth 4 should encode at max_ingredient_depth = 4");
    assert!(matches!(
        rt_tx_3.decode_inbound_update_recipes(&depth4_wire),
        Err(Error::Limit("ingredient nesting depth"))
    ));
    assert!(matches!(
        rt_tx_3.encode_outbound_update_recipes(&depth4_pkt),
        Err(Error::Limit("ingredient nesting depth"))
    ));
}

#[test]
fn interleaved_same_epoch_rollback_splices_exact_publication_predecessor() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "interleaved-rollback-splice").unwrap();
    let stone_def = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp = stone_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![stone_def]).unwrap();
    let server_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let item_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "aaa:interleaved_item_in",
    )
    .unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "aaa:interleaved_item_out",
    )
    .unwrap();
    let blk_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:interleaved_blk_in",
    )
    .unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:interleaved_blk_out",
    )
    .unwrap();

    let make_inv = || {
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "item").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    vec![blk_in.clone(), blk_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    };

    let make_snaps = |wire_id: i32| {
        BTreeMap::from([
            (
                id("minecraft:item"),
                Snapshot {
                    registry: id("minecraft:item"),
                    ids: BTreeMap::from([(wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:block"),
                Snapshot {
                    registry: id("minecraft:block"),
                    ids: BTreeMap::from([(wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
        ])
    };

    struct CaptureTable {
        inner: PacketPathEndpoint,
        slot: std::sync::Arc<std::sync::Mutex<Option<PublishedRegistryTable>>>,
        allow_finalize: bool,
    }
    impl ContentPacketPathConsumer for CaptureTable {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            *self.slot.lock().unwrap() = Some(table.clone());
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            if self.allow_finalize {
                self.inner.verify_finalized(epoch, publication_id)
            } else {
                Err(Error::State("keep unfinalized in backup chain"))
            }
        }
    }

    let mint_tables = |epoch: u64, wire_id: i32, allow_finalize: bool| {
        let cap_item = std::sync::Arc::new(std::sync::Mutex::new(None));
        let cap_blk = std::sync::Arc::new(std::sync::Mutex::new(None));
        let mut host = ContentTransactionHost::new(
            make_inv(),
            vec![
                Box::new(CaptureTable {
                    inner: PacketPathEndpoint::new(item_in.clone()),
                    slot: std::sync::Arc::clone(&cap_item),
                    allow_finalize,
                }),
                Box::new(PacketPathEndpoint::new(item_out.clone())),
                Box::new(CaptureTable {
                    inner: PacketPathEndpoint::new(blk_in.clone()),
                    slot: std::sync::Arc::clone(&cap_blk),
                    allow_finalize,
                }),
                Box::new(PacketPathEndpoint::new(blk_out.clone())),
            ],
        )
        .unwrap();
        let batch = host.validate_content(epoch, &make_snaps(wire_id)).unwrap();
        let res = host.commit_atomically(epoch, batch);
        assert_eq!(res.is_ok(), allow_finalize);
        let item_tbl = cap_item.lock().unwrap().take().unwrap();
        let blk_tbl = cap_blk.lock().unwrap().take().unwrap();
        (host, item_tbl, blk_tbl)
    };

    // Host 10 is the finalized incumbent; concurrent tables 20, 30, 21, 40 stay
    // unfinalized so `finalize_commit`'s settled-backup pruning retains all of
    // them in `finalized_rollback_backups`.
    let (_h10, tbl_item_10, tbl_blk_10) = mint_tables(1, 10, true);
    let (_h20, tbl_item_20, tbl_blk_20) = mint_tables(2, 20, false);
    let (_h30, tbl_item_30, tbl_blk_30) = mint_tables(3, 30, false);
    let (_h21, tbl_item_21, tbl_blk_21) = mint_tables(2, 21, false);
    let (_h40, tbl_item_40, tbl_blk_40) = mint_tables(4, 40, false);

    // Exercise both:
    //  - finalize_40 = true:  (4, 40) sits in `finalized_rollback_backups`
    //  - finalize_40 = false: (4, 40) sits in `rollback_backup`
    for finalize_40 in [true, false] {
        let mut item_ep = PacketPathEndpoint::new(item_in.clone());
        let mut blk_ep = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_in.clone(),
                catalog.clone(),
                ServerStateLayout::Explicit(server_layout.clone()),
            )
            .unwrap(),
        );

        let chain_item = [
            (1u64, &tbl_item_10, true),
            (2u64, &tbl_item_20, true),
            (3u64, &tbl_item_30, true),
            (2u64, &tbl_item_21, true),
            (4u64, &tbl_item_40, finalize_40),
        ];
        let chain_blk = [
            (1u64, &tbl_blk_10, true),
            (2u64, &tbl_blk_20, true),
            (3u64, &tbl_blk_30, true),
            (2u64, &tbl_blk_21, true),
            (4u64, &tbl_blk_40, finalize_40),
        ];
        for (ep_num, tbl, do_fin) in chain_item {
            item_ep.stage(ep_num, tbl).unwrap();
            item_ep.activate(ep_num).unwrap();
            if do_fin {
                item_ep.finalize_commit(ep_num);
            }
        }
        for (ep_num, tbl, do_fin) in chain_blk {
            blk_ep.stage(ep_num, tbl).unwrap();
            blk_ep.activate(ep_num).unwrap();
            if do_fin {
                blk_ep.finalize_commit(ep_num);
            }
        }

        let active_block_identity = |ep: &SharedBlockPathConsumer| -> (u64, i32) {
            ep.with_consumer(|c| {
                let t = c
                    .active_table()
                    .ok_or(Error::State("missing active block table"))?;
                Ok((t.epoch(), t.translate_block_outbound(1)?.server_block_id))
            })
            .unwrap()
        };

        // Roll back epoch 2 (removes newer (2, pub_21) while epoch 4 is active).
        // Must splice (3, pub_30) into (4, pub_40)'s predecessor — NOT overwrite (3, pub_30)'s
        // predecessor with itself or leave (4, pub_40) pointing at rolled-back pub_21.
        item_ep.rollback(2);
        blk_ep.rollback(2);

        assert!(item_ep.active_table().is_none());
        if finalize_40 {
            assert!(item_ep
                .verify_finalized(4, tbl_item_40.publication_id())
                .is_ok());
        } else {
            assert!(item_ep
                .verify_activated(4, tbl_item_40.publication_id())
                .is_ok());
        }
        assert_eq!(blk_ep.active_epoch(), Some(4));

        // Rolling back epoch 4 must restore (3, pub_30), never rolled-back (2, pub_21).
        item_ep.rollback(4);
        blk_ep.rollback(4);
        assert!(item_ep.active_table().is_none());
        assert!(item_ep
            .verify_finalized(3, tbl_item_30.publication_id())
            .is_ok());
        assert_eq!(blk_ep.active_epoch(), Some(3));

        // Rolling back epoch 3 must restore earlier (2, pub_20), not self-loop to (3, pub_30).
        item_ep.rollback(3);
        blk_ep.rollback(3);
        assert!(item_ep.active_table().is_none());
        assert!(item_ep
            .verify_finalized(2, tbl_item_20.publication_id())
            .is_ok());
        assert_eq!(blk_ep.active_epoch(), Some(2));

        // Rolling back remaining epoch 2 must restore finalized incumbent (1, pub_10).
        item_ep.rollback(2);
        blk_ep.rollback(2);
        assert_eq!(
            item_ep.active_table().unwrap().publication_id(),
            tbl_item_10.publication_id()
        );
        assert!(item_ep.translate_inbound(1, &lifetime, 10).is_ok());
        assert_eq!(active_block_identity(&blk_ep), (1, 10));
    }
}

#[test]
fn same_epoch_older_publication_rollback_preserves_active_publication() {
    use horizon_neoforge_compat::blocks::{
        BlockCatalog, BlockDefinition, BlockPathConsumer, ServerBlockStateLayout,
        ServerStateLayout, SharedBlockPathConsumer,
    };
    use horizon_neoforge_compat::content_transaction::{
        AliasPolicy, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PacketPathEndpoint, PublishedRegistryTable, SupportedContentInventory,
        SupportedRegistrySpec,
    };
    use horizon_neoforge_compat::registry::Snapshot;

    let lifetime = ContentLifetime::baseline(1, "same-epoch-active-pub-preservation").unwrap();
    let stone_def = BlockDefinition::simple("minecraft:stone", 1, 0, false).unwrap();
    let fp = stone_def.semantic_fingerprint();
    let catalog = BlockCatalog::new(vec![stone_def]).unwrap();
    let server_layout = BTreeMap::from([(
        id("minecraft:stone"),
        ServerBlockStateLayout::contiguous_same_order(0).unwrap(),
    )]);

    let item_in = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Inbound,
        "aaa:same_epoch_item_in",
    )
    .unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "aaa:same_epoch_item_out",
    )
    .unwrap();
    let blk_in = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Inbound,
        "aaa:same_epoch_blk_in",
    )
    .unwrap();
    let blk_out = PacketPath::new(
        ContentDomain::Block,
        PacketDirection::Outbound,
        "aaa:same_epoch_blk_out",
    )
    .unwrap();

    let make_inv = || {
        SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![
                SupportedRegistrySpec::new(
                    ContentDomain::Item,
                    true,
                    vec![item_in.clone(), item_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "item").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
                SupportedRegistrySpec::new(
                    ContentDomain::Block,
                    true,
                    vec![blk_in.clone(), blk_out.clone()],
                    vec![ContentEntrySpec::both_ways("minecraft:stone", 1, fp, "blk").unwrap()],
                    AliasPolicy::RejectAll,
                )
                .unwrap(),
            ],
        )
        .unwrap()
    };

    let make_snaps = |wire_id: i32| {
        BTreeMap::from([
            (
                id("minecraft:item"),
                Snapshot {
                    registry: id("minecraft:item"),
                    ids: BTreeMap::from([(wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
            (
                id("minecraft:block"),
                Snapshot {
                    registry: id("minecraft:block"),
                    ids: BTreeMap::from([(wire_id, id("minecraft:stone"))]),
                    aliases: BTreeMap::new(),
                },
            ),
        ])
    };

    struct CaptureTable {
        inner: PacketPathEndpoint,
        slot: std::sync::Arc<std::sync::Mutex<Option<PublishedRegistryTable>>>,
        allow_finalize: bool,
    }
    impl ContentPacketPathConsumer for CaptureTable {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            *self.slot.lock().unwrap() = Some(table.clone());
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            if self.allow_finalize {
                self.inner.verify_finalized(epoch, publication_id)
            } else {
                Err(Error::State("keep unfinalized in backup chain"))
            }
        }
    }

    let mint_tables = |epoch: u64, wire_id: i32, allow_finalize: bool| {
        let cap_item = std::sync::Arc::new(std::sync::Mutex::new(None));
        let cap_blk = std::sync::Arc::new(std::sync::Mutex::new(None));
        let mut host = ContentTransactionHost::new(
            make_inv(),
            vec![
                Box::new(CaptureTable {
                    inner: PacketPathEndpoint::new(item_in.clone()),
                    slot: std::sync::Arc::clone(&cap_item),
                    allow_finalize,
                }),
                Box::new(PacketPathEndpoint::new(item_out.clone())),
                Box::new(CaptureTable {
                    inner: PacketPathEndpoint::new(blk_in.clone()),
                    slot: std::sync::Arc::clone(&cap_blk),
                    allow_finalize,
                }),
                Box::new(PacketPathEndpoint::new(blk_out.clone())),
            ],
        )
        .unwrap();
        let batch = host.validate_content(epoch, &make_snaps(wire_id)).unwrap();
        let res = host.commit_atomically(epoch, batch);
        assert_eq!(res.is_ok(), allow_finalize);
        let item_tbl = cap_item.lock().unwrap().take().unwrap();
        let blk_tbl = cap_blk.lock().unwrap().take().unwrap();
        (host, item_tbl, blk_tbl)
    };

    let active_block_identity = |ep: &SharedBlockPathConsumer| -> (u64, i32) {
        ep.with_consumer(|c| {
            let t = c
                .active_table()
                .ok_or(Error::State("missing active block table"))?;
            Ok((t.epoch(), t.translate_block_outbound(1)?.server_block_id))
        })
        .unwrap()
    };

    // Part A: `rollback_publication(2, pub_20)` while a different publication
    // `(2, pub_21)` of the same epoch is active (both in `rollback_backup`
    // and in `finalized_rollback_backups`).
    let (_h10, tbl_item_10, tbl_blk_10) = mint_tables(1, 10, true);
    let (_h20, tbl_item_20, tbl_blk_20) = mint_tables(2, 20, false);
    let (_h21_unfin, tbl_item_21_unfin, tbl_blk_21_unfin) = mint_tables(2, 21, false);
    let (_h21_fin, tbl_item_21_fin, tbl_blk_21_fin) = mint_tables(2, 21, true);
    let (_h30, tbl_item_30, tbl_blk_30) = mint_tables(3, 30, true);

    for finalize_21 in [false, true] {
        let mut item_ep = PacketPathEndpoint::new(item_in.clone());
        let mut blk_ep = SharedBlockPathConsumer::new(
            BlockPathConsumer::new(
                blk_in.clone(),
                catalog.clone(),
                ServerStateLayout::Explicit(server_layout.clone()),
            )
            .unwrap(),
        );

        let (tbl_item_21, tbl_blk_21) = if finalize_21 {
            (&tbl_item_21_fin, &tbl_blk_21_fin)
        } else {
            (&tbl_item_21_unfin, &tbl_blk_21_unfin)
        };

        for (ep_num, tbl, do_fin) in [
            (1u64, &tbl_item_10, true),
            (2u64, &tbl_item_20, true),
            (2u64, tbl_item_21, finalize_21),
        ] {
            item_ep.stage(ep_num, tbl).unwrap();
            item_ep.activate(ep_num).unwrap();
            if do_fin {
                item_ep.finalize_commit(ep_num);
            }
        }
        for (ep_num, tbl, do_fin) in [
            (1u64, &tbl_blk_10, true),
            (2u64, &tbl_blk_20, true),
            (2u64, tbl_blk_21, finalize_21),
        ] {
            blk_ep.stage(ep_num, tbl).unwrap();
            blk_ep.activate(ep_num).unwrap();
            if do_fin {
                blk_ep.finalize_commit(ep_num);
            }
        }

        // Rolling back the older epoch-2 publication `(2, pub_20)` while `(2, pub_21)` is
        // active MUST NOT match `active` by epoch alone; `(2, pub_21)` must stay installed.
        item_ep.rollback_publication(2, tbl_item_20.publication_id());
        blk_ep.rollback_publication(2, tbl_blk_20.publication_id());
        assert!(item_ep
            .verify_activated(2, tbl_item_21.publication_id())
            .is_ok());
        assert!(blk_ep
            .verify_activated(2, tbl_blk_21.publication_id())
            .is_ok());
        if finalize_21 {
            assert_eq!(
                item_ep.active_table().unwrap().publication_id(),
                tbl_item_21.publication_id()
            );
            assert!(item_ep.translate_inbound(2, &lifetime, 21).is_ok());
            assert_eq!(active_block_identity(&blk_ep), (2, 21));
            assert!(blk_ep
                .with_consumer(|c| c.translate_state_inbound(2, &lifetime, 0))
                .is_ok());
        } else {
            assert!(item_ep.active_table().is_none());
            assert!(blk_ep
                .with_consumer(|c| Ok(c.active_table().is_none()))
                .unwrap());
        }

        // Rolling back `(2, pub_21)` next must restore spliced incumbent `(1, pub_10)`.
        item_ep.rollback_publication(2, tbl_item_21.publication_id());
        blk_ep.rollback_publication(2, tbl_blk_21.publication_id());
        assert_eq!(
            item_ep.active_table().unwrap().publication_id(),
            tbl_item_10.publication_id()
        );
        assert!(item_ep.translate_inbound(1, &lifetime, 10).is_ok());
        assert_eq!(active_block_identity(&blk_ep), (1, 10));
    }

    // Part B: `rollback(2)` itself when an older unfinalized `(2, pub_20)` backup
    // remains after `(2, pub_21)` was settled/pruned under `(3, pub_30)` and epoch 3
    // then rolled back leaving `(2, pub_21)` active.
    let mut item_ep = PacketPathEndpoint::new(item_in);
    let mut blk_ep = SharedBlockPathConsumer::new(
        BlockPathConsumer::new(blk_in, catalog, ServerStateLayout::Explicit(server_layout))
            .unwrap(),
    );

    for (ep_num, tbl) in [
        (1u64, &tbl_item_10),
        (2u64, &tbl_item_20),
        (2u64, &tbl_item_21_fin),
        (3u64, &tbl_item_30),
    ] {
        item_ep.stage(ep_num, tbl).unwrap();
        item_ep.activate(ep_num).unwrap();
        item_ep.finalize_commit(ep_num);
    }
    for (ep_num, tbl) in [
        (1u64, &tbl_blk_10),
        (2u64, &tbl_blk_20),
        (2u64, &tbl_blk_21_fin),
        (3u64, &tbl_blk_30),
    ] {
        blk_ep.stage(ep_num, tbl).unwrap();
        blk_ep.activate(ep_num).unwrap();
        blk_ep.finalize_commit(ep_num);
    }

    // Roll back epoch 3 to re-install `(2, pub_21)` (whose own settled backup was pruned).
    item_ep.rollback(3);
    blk_ep.rollback(3);
    assert_eq!(
        item_ep.active_table().unwrap().publication_id(),
        tbl_item_21_fin.publication_id()
    );
    assert_eq!(active_block_identity(&blk_ep), (2, 21));

    // Now `rollback(2)` pops the remaining unfinalized `(2, pub_20)` backup while
    // `(2, pub_21)` is active. Comparing `(epoch, publication_id)` preserves `(2, pub_21)`.
    item_ep.rollback(2);
    blk_ep.rollback(2);
    assert_eq!(
        item_ep.active_table().unwrap().publication_id(),
        tbl_item_21_fin.publication_id()
    );
    assert!(item_ep.translate_inbound(2, &lifetime, 21).is_ok());
    assert_eq!(active_block_identity(&blk_ep), (2, 21));
    assert!(blk_ep
        .with_consumer(|c| c.translate_state_inbound(2, &lifetime, 0))
        .is_ok());

    // Calling `rollback(2)` again must now hit the epoch fallback and clear `(2, pub_21)`,
    // proving the first `rollback(2)` actually removed the older `(2, pub_20)` backup.
    item_ep.rollback(2);
    blk_ep.rollback(2);
    assert_eq!(item_ep.active_epoch(), None);
    assert_eq!(blk_ep.active_epoch(), None);
    assert!(item_ep.verify_clean_state().is_ok());
    assert!(blk_ep.verify_clean_state().is_ok());
}

#[test]
fn review_regressions_active_table_gating_partial_core_and_local_recipe_body_invariants() {
    use horizon_neoforge_compat::content_transaction::PublishedRegistryTable;

    // Helper consumer allowing controlled unfinalized vs finalized table capture.
    struct HoldFinalization {
        inner: PacketPathEndpoint,
        captured: std::sync::Arc<std::sync::Mutex<Option<PublishedRegistryTable>>>,
        allow_finalize: bool,
    }
    impl ContentPacketPathConsumer for HoldFinalization {
        fn path(&self) -> &PacketPath {
            self.inner.path()
        }
        fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
            *self.captured.lock().unwrap() = Some(table.clone());
            self.inner.stage(epoch, table)
        }
        fn activate(&mut self, epoch: u64) -> Result<()> {
            self.inner.activate(epoch)
        }
        fn rollback(&mut self, epoch: u64) {
            self.inner.rollback(epoch);
        }
        fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.rollback_publication(epoch, publication_id);
        }
        fn finalize_commit(&mut self, epoch: u64) {
            self.inner.finalize_commit(epoch);
        }
        fn revoke_epoch(&mut self, epoch: u64) {
            self.inner.revoke_epoch(epoch);
        }
        fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
            self.inner.revoke_publication(epoch, publication_id);
        }
        fn active_epoch(&self) -> Option<u64> {
            self.inner.active_epoch()
        }
        fn has_staged(&self) -> bool {
            self.inner.has_staged()
        }
        fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
            if self.allow_finalize {
                self.inner.verify_finalized(epoch, publication_id)
            } else {
                Err(Error::State("withheld finalization for test"))
            }
        }
    }

    // --- 1. PacketPathEndpoint::active_table() hides unfinalized tables and
    //        active_publication_id_if_active rejects unfinalized auxiliary endpoints ---
    let mut h_main = build_harness(1);
    commit_epoch(&mut h_main, 1, 100);
    let lifetime = h_main.lifetime.clone();

    let aux_blk_in = PacketPath::new(
        make_domain(REGISTRY_BLOCK),
        PacketDirection::Inbound,
        "horizon:aux_unfin_blk_in",
    )
    .unwrap();
    let aux_blk_out = PacketPath::new(
        make_domain(REGISTRY_BLOCK),
        PacketDirection::Outbound,
        "horizon:aux_unfin_blk_out",
    )
    .unwrap();
    let aux_snd_in = PacketPath::new(
        make_domain(REGISTRY_SOUND_EVENT),
        PacketDirection::Inbound,
        "horizon:aux_unfin_snd_in",
    )
    .unwrap();
    let aux_snd_out = PacketPath::new(
        make_domain(REGISTRY_SOUND_EVENT),
        PacketDirection::Outbound,
        "horizon:aux_unfin_snd_out",
    )
    .unwrap();

    let inv_aux = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![
            SupportedRegistrySpec::new(
                make_domain(REGISTRY_BLOCK),
                true,
                vec![aux_blk_in.clone(), aux_blk_out.clone()],
                vec![entry_spec("minecraft:stone", 1, 11)],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
            SupportedRegistrySpec::new(
                make_domain(REGISTRY_SOUND_EVENT),
                true,
                vec![aux_snd_in.clone(), aux_snd_out.clone()],
                vec![entry_spec("minecraft:entity.villager.yes", 500, 22)],
                AliasPolicy::RejectAll,
            )
            .unwrap(),
        ],
    )
    .unwrap();
    let cap_blk = std::sync::Arc::new(std::sync::Mutex::new(None));
    let cap_snd = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut mint_host = ContentTransactionHost::new(
        inv_aux,
        vec![
            Box::new(HoldFinalization {
                inner: PacketPathEndpoint::new(aux_blk_in.clone()),
                captured: std::sync::Arc::clone(&cap_blk),
                allow_finalize: false,
            }),
            Box::new(PacketPathEndpoint::new(aux_blk_out.clone())),
            Box::new(HoldFinalization {
                inner: PacketPathEndpoint::new(aux_snd_in.clone()),
                captured: std::sync::Arc::clone(&cap_snd),
                allow_finalize: false,
            }),
            Box::new(PacketPathEndpoint::new(aux_snd_out.clone())),
        ],
    )
    .unwrap();
    let aux_snaps = BTreeMap::from([
        (
            id(REGISTRY_BLOCK),
            Snapshot {
                registry: id(REGISTRY_BLOCK),
                ids: BTreeMap::from([(10, id("minecraft:stone"))]),
                aliases: BTreeMap::new(),
            },
        ),
        (
            id(REGISTRY_SOUND_EVENT),
            Snapshot {
                registry: id(REGISTRY_SOUND_EVENT),
                ids: BTreeMap::from([(50, id("minecraft:entity.villager.yes"))]),
                aliases: BTreeMap::new(),
            },
        ),
    ]);
    let batch = mint_host.validate_content(1, &aux_snaps).unwrap();
    assert!(mint_host.commit_atomically(1, batch).is_err());
    let unfin_blk_tbl = cap_blk.lock().unwrap().take().unwrap();
    let unfin_snd_tbl = cap_snd.lock().unwrap().take().unwrap();

    let mut unfin_blk_ep = PacketPathEndpoint::new(aux_blk_in.clone());
    unfin_blk_ep.stage(1, &unfin_blk_tbl).unwrap();
    unfin_blk_ep.activate(1).unwrap();
    assert!(unfin_blk_ep.active_table().is_none());
    assert!(unfin_blk_ep
        .verify_activated(1, unfin_blk_tbl.publication_id())
        .is_ok());

    let unfin_blk_handle = ItemEndpointHandle::new(aux_blk_in.clone());
    {
        let mut boxed: Box<dyn ContentPacketPathConsumer> = Box::new(unfin_blk_handle.clone());
        boxed.stage(1, &unfin_blk_tbl).unwrap();
        boxed.activate(1).unwrap();
    }
    let mut item_handles_with_unfin_aux = h_main.item_handles.clone();
    item_handles_with_unfin_aux.push(unfin_blk_handle);
    item_handles_with_unfin_aux.push(ItemEndpointHandle::new(aux_blk_out));
    assert!(matches!(
        ItemSemanticTranslator::from_endpoints(
            1,
            lifetime.clone(),
            ItemCodecLimits::default(),
            item_handles_with_unfin_aux,
            CustomComponentRegistry::new(),
        ),
        Err(Error::State(_))
    ));

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime.clone(),
        ItemCodecLimits::default(),
        h_main.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();

    let unfin_snd_handle = RecipesTagsEndpointHandle::new(aux_snd_in);
    let unfin_snd_reader = unfin_snd_handle.reader();
    {
        let mut boxed: Box<dyn ContentPacketPathConsumer> = Box::new(unfin_snd_handle);
        boxed.stage(1, &unfin_snd_tbl).unwrap();
        boxed.activate(1).unwrap();
    }
    let mut rt_with_unfin_aux: Vec<RecipesTagsEndpointReader> = h_main
        .rt_handles
        .iter()
        .filter(|r| {
            matches!(
                r.path().registry_id().unwrap().as_str(),
                REGISTRY_RECIPE_TYPE | REGISTRY_RECIPE_SERIALIZER | REGISTRY_MENU
            )
        })
        .cloned()
        .collect();
    rt_with_unfin_aux.push(unfin_snd_reader);
    rt_with_unfin_aux.push(RecipesTagsEndpointHandle::new(aux_snd_out).reader());
    assert!(matches!(
        RecipesTagsTranslator::from_endpoints(
            1,
            lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_tx,
            None,
            rt_with_unfin_aux,
            RecipesTagsCustomCodecs::default(),
        ),
        Err(Error::State(_))
    ));

    // --- 2. RecipesTagsTranslator::core_endpoints_active() uses .any() / || so
    //        partially active core endpoints (inbound-only OR outbound-only) fail fast
    //        on from_endpoints & rebind_epoch ---
    let mut h_idle = build_harness(2);
    let h_partial_core = build_harness(2);
    let item_idle_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h_idle.lifetime.clone(),
        ItemCodecLimits::default(),
        h_idle.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_rebind_src = RecipesTagsTranslator::from_endpoints(
        1,
        h_idle.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_idle_tx,
        None,
        h_idle.rt_handles.clone(),
        RecipesTagsCustomCodecs::default(),
    )
    .unwrap();

    commit_epoch(&mut h_idle, 1, 100);
    assert!(rt_rebind_src
        .rebind_epoch(2, h_idle.lifetime.clone(), &item_idle_tx, None)
        .is_err()); // different epoch while all 6 h_idle core endpoints are committed at epoch 1

    let core_paths = [
        recipe_type_inbound_path().unwrap(),
        recipe_type_outbound_path().unwrap(),
        recipe_serializer_inbound_path().unwrap(),
        recipe_serializer_outbound_path().unwrap(),
        menu_type_inbound_path().unwrap(),
        menu_type_outbound_path().unwrap(),
    ];

    for active_idx in 0..core_paths.len() {
        // Construction: mix 1 active core endpoint (`active_idx` across every
        // inbound/outbound core reader) with 5 cleanly idle core endpoints.
        let partial_core_only: Vec<RecipesTagsEndpointReader> = core_paths
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                let src = if idx == active_idx {
                    &h_main.rt_handles
                } else {
                    &h_partial_core.rt_handles
                };
                src.iter().find(|r| r.path() == p).unwrap().clone()
            })
            .collect();
        assert!(matches!(
            RecipesTagsTranslator::from_endpoints(
                1,
                lifetime.clone(),
                RecipesTagsLimits::default(),
                &item_tx,
                None,
                partial_core_only,
                RecipesTagsCustomCodecs::default(),
            ),
            Err(Error::State(
                "recipes/tags endpoint is not active or has been revoked"
            ))
        ));

        // Rebind: construct while all 6 core endpoints are idle, then commit a
        // single harness so `item_rebind_ready` and ONLY core endpoint
        // `active_idx` share the exact same finalized publication at epoch 1
        // while the other 5 core readers stay cleanly idle.
        let mut h_rebind = build_harness(10 + active_idx as u64);
        let h_rebind_idle = build_harness(20 + active_idx as u64);
        let item_rebind_tx = ItemSemanticTranslator::from_endpoints(
            1,
            h_rebind.lifetime.clone(),
            ItemCodecLimits::default(),
            h_rebind.item_handles.clone(),
            CustomComponentRegistry::new(),
        )
        .unwrap();
        let rebind_core_handles: Vec<RecipesTagsEndpointReader> = core_paths
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                let src = if idx == active_idx {
                    &h_rebind.rt_handles
                } else {
                    &h_rebind_idle.rt_handles
                };
                src.iter().find(|r| r.path() == p).unwrap().clone()
            })
            .collect();
        let rebindable = RecipesTagsTranslator::from_endpoints(
            1,
            h_rebind.lifetime.clone(),
            RecipesTagsLimits::default(),
            &item_rebind_tx,
            None,
            rebind_core_handles,
            RecipesTagsCustomCodecs::default(),
        )
        .unwrap();

        commit_epoch(&mut h_rebind, 1, 0);
        let item_rebind_ready = item_rebind_tx
            .rebind_epoch(1, h_rebind.lifetime.clone())
            .unwrap();
        assert!(matches!(
            rebindable.rebind_epoch(1, h_rebind.lifetime.clone(), &item_rebind_ready, None),
            Err(Error::State(
                "recipes/tags endpoint is not active or has been revoked"
            ))
        ));
    }

    // --- 3. build_local_recipe_index() enforces recipe body, custom ingredient
    //        LocalRegistryRef, and NonEmptyItemStack invariants before retiring
    //        the active RecipeIndex ---
    let tight_limits = RecipesTagsLimits {
        max_crafting_grid_dim: 2,
        max_shapeless_ingredients: 2,
        max_ingredient_items: 1,
        max_recipe_string_bytes: 4,
        ..Default::default()
    };
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime.clone(),
        tight_limits,
        &item_tx,
        None,
        h_main.rt_handles.clone(),
        custom_codecs(),
    )
    .unwrap();
    let baseline_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:ok_special"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Equipment,
        },
    }]);
    let baseline_idx = rt_tx.build_local_recipe_index(&baseline_pkt).unwrap();
    let seen_baseline = RecipeBookSeenRecipePacket {
        recipe_id: id("test:ok_special"),
    };

    let stick = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch::default(),
    };
    let zero_count_stack = NonEmptyItemStack {
        count: 0,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch::default(),
    };
    let air_stack = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:air", 10),
        patch: DataComponentPatch::default(),
    };
    let mismatched_item_stack = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:stick", 11),
        patch: DataComponentPatch::default(),
    };
    let missing_item_stack = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:stick", 999),
        patch: DataComponentPatch::default(),
    };
    let over_count_stack = NonEmptyItemStack {
        count: i32::MAX,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch::default(),
    };
    let valid_ing = Ingredient::Vanilla(vec![stick.clone()]);

    let invalid_cases = vec![
        RecipeHolder {
            id: id("test:zero_width"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 0,
                height: 1,
                ingredients: vec![],
                result: stick.clone(),
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:grid_mismatch"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 2,
                height: 2,
                ingredients: vec![valid_ing.clone(); 3],
                result: stick.clone(),
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:grid_over_max"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 3,
                height: 1,
                ingredients: vec![valid_ing.clone(); 3],
                result: stick.clone(),
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:empty_shapeless"),
            serializer: lref("minecraft:crafting_shapeless", 101),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                ingredients: vec![],
                result: stick.clone(),
            },
        },
        RecipeHolder {
            id: id("test:neg_exp"),
            serializer: lref("minecraft:smelting", 116),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: String::new(),
                category: CookingBookCategory::Misc,
                ingredient: valid_ing.clone(),
                result: stick.clone(),
                experience_bits: (-0.5f32).to_bits(),
                cooking_time: 100,
            },
        },
        RecipeHolder {
            id: id("test:nan_exp"),
            serializer: lref("minecraft:smelting", 116),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: String::new(),
                category: CookingBookCategory::Misc,
                ingredient: valid_ing.clone(),
                result: stick.clone(),
                experience_bits: f32::NAN.to_bits(),
                cooking_time: 100,
            },
        },
        RecipeHolder {
            id: id("test:neg_cook_time"),
            serializer: lref("minecraft:smelting", 116),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: String::new(),
                category: CookingBookCategory::Misc,
                ingredient: valid_ing.clone(),
                result: stick.clone(),
                experience_bits: 0.5f32.to_bits(),
                cooking_time: -1,
            },
        },
        RecipeHolder {
            id: id("test:custom_ing_mismatched_local_id"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Custom {
                    serializer: lref("neoforge:tag_intersection", 301),
                    payload: CustomIngredientValue::new(13u32.to_be_bytes().to_vec()).unwrap(),
                }],
                result: stick.clone(),
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:shaped_zero_result"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![valid_ing.clone()],
                result: zero_count_stack,
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:shapeless_air_result"),
            serializer: lref("minecraft:crafting_shapeless", 101),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                ingredients: vec![valid_ing.clone()],
                result: air_stack.clone(),
            },
        },
        RecipeHolder {
            id: id("test:cooking_bad_local_result"),
            serializer: lref("minecraft:smelting", 116),
            body: RecipeBody::Cooking {
                kind: CookingRecipeKind::Smelting,
                group: String::new(),
                category: CookingBookCategory::Misc,
                ingredient: valid_ing.clone(),
                result: mismatched_item_stack.clone(),
                experience_bits: 0.5f32.to_bits(),
                cooking_time: 100,
            },
        },
        RecipeHolder {
            id: id("test:stonecutting_air_result"),
            serializer: lref("minecraft:stonecutting", 120),
            body: RecipeBody::Stonecutting {
                group: String::new(),
                ingredient: valid_ing.clone(),
                result: air_stack,
            },
        },
        RecipeHolder {
            id: id("test:smithing_bad_local_result"),
            serializer: lref("minecraft:smithing_transform", 121),
            body: RecipeBody::SmithingTransform {
                template: valid_ing.clone(),
                base: valid_ing.clone(),
                addition: valid_ing.clone(),
                result: mismatched_item_stack.clone(),
            },
        },
        RecipeHolder {
            id: id("test:vanilla_ing_bad_local_item"),
            serializer: lref("minecraft:crafting_shapeless", 101),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                ingredients: vec![Ingredient::Vanilla(vec![mismatched_item_stack])],
                result: stick.clone(),
            },
        },
    ];
    for holder in invalid_cases {
        let pkt = UpdateRecipesPacket::new(vec![holder]);
        assert!(matches!(
            rt_tx.build_local_recipe_index(&pkt),
            Err(Error::Invalid(_))
        ));
    }

    let missing_item_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:missing_item_id"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 1,
            height: 1,
            ingredients: vec![valid_ing.clone()],
            result: missing_item_stack,
            show_notification: false,
        },
    }]);
    assert!(matches!(
        rt_tx.build_local_recipe_index(&missing_item_pkt),
        Err(Error::Missing(_))
    ));

    let limit_cases = vec![
        RecipeHolder {
            id: id("test:shapeless_over_limit"),
            serializer: lref("minecraft:crafting_shapeless", 101),
            body: RecipeBody::CraftingShapeless {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                ingredients: vec![valid_ing.clone(); 3],
                result: stick.clone(),
            },
        },
        RecipeHolder {
            id: id("test:group_over_limit"),
            serializer: lref("minecraft:stonecutting", 120),
            body: RecipeBody::Stonecutting {
                group: "toolong".into(),
                ingredient: valid_ing,
                result: stick.clone(),
            },
        },
        RecipeHolder {
            id: id("test:ing_items_over_limit"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Vanilla(vec![stick.clone(), stick.clone()])],
                result: stick.clone(),
                show_notification: false,
            },
        },
        RecipeHolder {
            id: id("test:result_over_max_stack_count"),
            serializer: lref("minecraft:crafting_shaped", 100),
            body: RecipeBody::CraftingShaped {
                group: String::new(),
                category: CraftingBookCategory::Misc,
                width: 1,
                height: 1,
                ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
                result: over_count_stack,
                show_notification: false,
            },
        },
    ];
    for holder in limit_cases {
        let pkt = UpdateRecipesPacket::new(vec![holder]);
        assert!(matches!(
            rt_tx.build_local_recipe_index(&pkt),
            Err(Error::Limit(_))
        ));
    }

    let unreg_custom_ing_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:unreg_ing"),
        serializer: lref("minecraft:crafting_shapeless", 101),
        body: RecipeBody::CraftingShapeless {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            ingredients: vec![Ingredient::Custom {
                serializer: lref("unregistered:bad_ingredient", 301),
                payload: CustomIngredientValue::new(vec![0]).unwrap(),
            }],
            result: stick.clone(),
        },
    }]);
    assert!(matches!(
        rt_tx.build_local_recipe_index(&unreg_custom_ing_pkt),
        Err(Error::UnsupportedTask(_))
    ));

    let mut deep_nbt_list = ItemNbt::List {
        element_type: 1,
        values: vec![ItemNbt::Byte(1)],
    };
    for _ in 0..(horizon_neoforge_compat::items::MAX_NBT_DEPTH + 10) {
        deep_nbt_list = ItemNbt::List {
            element_type: 9,
            values: vec![deep_nbt_list],
        };
    }
    let deep_nbt_stick = NonEmptyItemStack {
        count: 1,
        item: lref("minecraft:stick", 12),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: lref("minecraft:custom_name", 21),
                value: DataComponentValue::CustomName(ItemNbt::Compound(vec![(
                    ItemNbtString::from_utf8("extra").unwrap(),
                    deep_nbt_list,
                )])),
            }],
            removed: vec![],
        },
    };
    let bad_dim_deep_nbt_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:bad_dim_deep_nbt"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 0,
            height: 1,
            ingredients: vec![],
            result: deep_nbt_stick.clone(),
            show_notification: false,
        },
    }]);
    assert!(matches!(
        rt_tx.build_local_recipe_index(&bad_dim_deep_nbt_pkt),
        Err(Error::Invalid("shaped recipe grid dimensions"))
    ));
    let valid_dim_deep_nbt_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:valid_dim_deep_nbt"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 1,
            height: 1,
            ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
            result: deep_nbt_stick,
            show_notification: false,
        },
    }]);
    assert!(matches!(
        rt_tx.build_local_recipe_index(&valid_dim_deep_nbt_pkt),
        Err(Error::Limit("item NBT depth"))
    ));

    // Rejected builds above MUST leave `baseline_idx` active and usable.
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(&seen_baseline, &baseline_idx)
        .is_ok());

    // Registered custom ingredient serializer also fails if optional
    // `neoforge:ingredient_serializer` endpoint is omitted from translator.
    let rt_core_only = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime.clone(),
        tight_limits,
        &item_tx,
        None,
        h_main
            .rt_handles
            .iter()
            .filter(|r| {
                matches!(
                    r.path().registry_id().unwrap().as_str(),
                    REGISTRY_RECIPE_TYPE | REGISTRY_RECIPE_SERIALIZER | REGISTRY_MENU
                )
            })
            .cloned()
            .collect(),
        custom_codecs(),
    )
    .unwrap();
    let valid_custom_ing_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:ok_shaped"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: "ok".into(),
            category: CraftingBookCategory::Misc,
            width: 1,
            height: 1,
            ingredients: vec![Ingredient::Custom {
                serializer: lref("neoforge:tag_intersection", 300),
                payload: CustomIngredientValue::new(13u32.to_be_bytes().to_vec()).unwrap(),
            }],
            result: stick.clone(),
            show_notification: true,
        },
    }]);
    assert!(matches!(
        rt_core_only.build_local_recipe_index(&valid_custom_ing_pkt),
        Err(Error::Missing(_))
    ));
    assert!(rt_tx
        .build_local_recipe_index(&valid_custom_ing_pkt)
        .is_ok());
    assert!(rt_tx
        .encode_outbound_update_recipes(&valid_custom_ing_pkt)
        .is_ok());

    // Aggregate `max_recipe_packet_stacks` budget is also enforced when
    // building a local recipe index, leaving any active RecipeIndex intact.
    let stack_budget_limits = RecipesTagsLimits {
        max_recipe_packet_stacks: 1,
        ..Default::default()
    };
    let rt_stack_budget = RecipesTagsTranslator::from_endpoints(
        1,
        lifetime,
        stack_budget_limits,
        &item_tx,
        None,
        h_main.rt_handles,
        custom_codecs(),
    )
    .unwrap();
    let stack_budget_baseline_idx = rt_stack_budget
        .build_local_recipe_index(&baseline_pkt)
        .unwrap();
    let two_stack_pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("test:two_stacks_over_packet_budget"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 1,
            height: 1,
            ingredients: vec![Ingredient::Vanilla(vec![stick.clone()])],
            result: stick,
            show_notification: false,
        },
    }]);
    assert!(matches!(
        rt_stack_budget.build_local_recipe_index(&two_stack_pkt),
        Err(Error::Limit(_))
    ));
    assert!(rt_stack_budget
        .encode_outbound_recipe_book_seen(&seen_baseline, &stack_budget_baseline_idx)
        .is_ok());
}

#[test]
fn issue38_audit_surface_completeness_and_outbound_rejection() {
    ContentSurfaceGate::verify_audit_invariants().expect("audit invariants hold");
    let mut gate = ContentSurfaceGate::new();

    // Newly audited Step 20 auxiliary registries must pass as ImplementedInStep20.
    let step20_aux = [
        "minecraft:enchantment",
        "minecraft:potion",
        "minecraft:trim_material",
        "minecraft:trim_pattern",
        "minecraft:armor_material",
        "minecraft:instrument",
        "minecraft:jukebox_song",
        "minecraft:banner_pattern",
    ];
    for reg_id in step20_aux {
        let entry = ContentSurfaceGate::lookup(
            reg_id,
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        )
        .unwrap_or_else(|| panic!("missing Step 20 auxiliary registry {reg_id}"));
        assert_eq!(
            entry.disposition,
            ContentSurfaceDisposition::ImplementedInStep20
        );
        let req = [SurfaceRequirement::new(
            reg_id,
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        )
        .unwrap()];
        gate.verify_before_finish(&req)
            .unwrap_or_else(|e| panic!("expected {reg_id} to pass gate: {e:?}"));
    }

    // All 7 Issue #38 surfaces plus additional MC 1.21.1 / NeoForge 21.1.248
    // unimplemented synced registries and registry-bearing Play packets must
    // be ExplicitlyRejectedBeforeFinish and unbypassable via certify_custom.
    let rejected_surfaces = [
        // Issue #38 explicit surfaces
        (
            "neoforge:sync_attachments",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::CustomPayload,
        ),
        (
            "minecraft:sound_entity",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:set_equipment",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:cooldown",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:damage_event",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:explode",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:set_beacon",
            Phase::Play,
            PacketDirection::Outbound,
            ContentSurfaceCategory::Packet,
        ),
        // Additional NeoForge 21.1.248 synced registries
        (
            "neoforge:synced_attachment_types",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "neoforge:fluid_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "neoforge:holder_set_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "neoforge:fluid_ingredient_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        // Additional MC 1.21.1 synced/dynamic registries
        (
            "minecraft:cat_variant",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:frog_variant",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:wolf_variant",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:painting_variant",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:map_decoration_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:number_format_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:position_source_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:damage_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:dimension_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        (
            "minecraft:chat_type",
            Phase::Configuration,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Registry,
        ),
        // Additional MC 1.21.1 registry-bearing Play packets
        (
            "minecraft:chunks_biomes",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:map_item_data",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:login",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:respawn",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:player_chat",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:disguised_chat",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:set_objective",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
        (
            "minecraft:set_score",
            Phase::Play,
            PacketDirection::Inbound,
            ContentSurfaceCategory::Packet,
        ),
    ];

    for (surface_id, phase, dir, cat) in rejected_surfaces {
        let entry = ContentSurfaceGate::lookup(surface_id, phase, dir, cat)
            .unwrap_or_else(|| panic!("missing audit entry for {surface_id}"));
        assert_eq!(
            entry.disposition,
            ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish,
            "unexpected disposition for {surface_id}"
        );
        let req = SurfaceRequirement::new(surface_id, phase, dir, cat).unwrap();
        assert!(matches!(
            gate.verify_before_finish(std::slice::from_ref(&req)),
            Err(Error::UnsupportedTask(_))
        ));
        assert!(matches!(gate.certify_custom(req), Err(Error::Invalid(_))));
    }

    for entry in horizon_neoforge_compat::recipes_tags::CONTENT_SURFACE_AUDIT {
        if entry.disposition == ContentSurfaceDisposition::ExplicitlyRejectedBeforeFinish {
            let lower = entry.rationale.to_ascii_lowercase();
            assert!(
                !lower.contains("unless custom adapter attested")
                    && !lower.contains("require explicit host certification"),
                "misleading rationale implies certifiable exception for {}: {}",
                entry.id,
                entry.rationale
            );
        }
    }
}

#[test]
fn issue38_build_local_recipe_index_retires_generation_without_advancing_latest_update() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt_a = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_cand_a"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);
    let pkt_b = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:local_cand_b"),
        serializer: lref("minecraft:crafting_special_armordye", 102),
        body: RecipeBody::SpecialCrafting {
            category: CraftingBookCategory::Misc,
        },
    }]);

    // Building local index A then local index B before any outbound encode succeeds
    // (because latest_update is not falsely advanced to Outbound{A}), while retiring idx_a.
    let idx_a = rt_tx.build_local_recipe_index(&pkt_a).unwrap();
    let idx_b = rt_tx.build_local_recipe_index(&pkt_b).unwrap();
    assert!(matches!(
        rt_tx.encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:local_cand_a"),
            },
            &idx_a,
        ),
        Err(Error::State(_))
    ));
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:local_cand_b"),
            },
            &idx_b,
        )
        .is_ok());

    // After an inbound decode, build_local_recipe_index refuses to supersede it without
    // encoding a new outbound recipe set.
    let wire_in = rt_tx.encode_outbound_update_recipes(&pkt_a).unwrap();
    let decoded_in = rt_tx.decode_inbound_update_recipes(&wire_in).unwrap();
    assert!(matches!(
        rt_tx.build_local_recipe_index(&pkt_b),
        Err(Error::State(_))
    ));
    // And decoded_in can still be indexed because latest_update remains Inbound.
    let idx_in = rt_tx.build_recipe_index(&decoded_in).unwrap();
    assert!(rt_tx
        .encode_outbound_recipe_book_seen(
            &RecipeBookSeenRecipePacket {
                recipe_id: id("minecraft:local_cand_a"),
            },
            &idx_in,
        )
        .is_ok());
}

#[test]
fn issue38_tag_index_nested_lookups_and_zero_tag_registry_equality_hash() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let reg_items = id("minecraft:item");
    let reg_empty = id("minecraft:fluid");
    let tag_logs = id("minecraft:logs");
    let tag_missing = id("minecraft:missing");

    let pkt_with_empty = UpdateTagsPacket {
        phase: Phase::Play,
        registries: vec![
            TagRegistryEntries {
                registry: reg_items.clone(),
                tags: vec![TagEntry {
                    tag: tag_logs.clone(),
                    entries: vec![
                        lref("minecraft:oak_log", 10),
                        lref("minecraft:spruce_log", 11),
                    ],
                }],
            },
            TagRegistryEntries {
                registry: reg_empty,
                tags: vec![],
            },
        ],
    };
    let pkt_without_empty = UpdateTagsPacket {
        phase: Phase::Play,
        registries: vec![TagRegistryEntries {
            registry: reg_items.clone(),
            tags: vec![TagEntry {
                tag: tag_logs.clone(),
                entries: vec![
                    lref("minecraft:oak_log", 10),
                    lref("minecraft:spruce_log", 11),
                ],
            }],
        }],
    };

    let idx_with_empty = TagIndex::from_packet(&pkt_with_empty).unwrap();
    let idx_without_empty = TagIndex::from_packet(&pkt_without_empty).unwrap();

    // Zero-tag registries must not insert empty inner maps or alter Eq/Hash.
    assert_eq!(idx_with_empty, idx_without_empty);
    let hash_of = |v: &TagIndex| {
        let mut h = DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    };
    assert_eq!(hash_of(&idx_with_empty), hash_of(&idx_without_empty));

    assert_eq!(idx_with_empty.tag_count(), 1);
    assert!(idx_with_empty.contains(&reg_items, &tag_logs, 10));
    assert!(idx_with_empty.contains(&reg_items, &tag_logs, 11));
    assert!(!idx_with_empty.contains(&reg_items, &tag_logs, 12));
    assert!(!idx_with_empty.contains(&reg_items, &tag_missing, 10));
    assert!(!idx_with_empty.contains(&id("minecraft:fluid"), &tag_logs, 10));
    assert_eq!(
        idx_with_empty.tags_for(&reg_items, 10),
        std::collections::BTreeSet::from([tag_logs])
    );
    assert!(idx_with_empty.tags_for(&reg_items, 99).is_empty());
    assert!(idx_with_empty
        .tags_for(&id("minecraft:fluid"), 10)
        .is_empty());
}

#[test]
fn issue38_ingredient_preflight_precedence_preserved_over_item_stack_error() {
    let mut h = build_harness(1);
    commit_epoch(&mut h, 1, 0);

    let item_tx = ItemSemanticTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        ItemCodecLimits::default(),
        h.item_handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let rt_tx = RecipesTagsTranslator::from_endpoints(
        1,
        h.lifetime.clone(),
        RecipesTagsLimits::default(),
        &item_tx,
        None,
        h.rt_handles.clone(),
        RecipesTagsCustomCodecs::new(),
    )
    .unwrap();

    let pkt = UpdateRecipesPacket::new(vec![RecipeHolder {
        id: id("minecraft:preflight_precedence"),
        serializer: lref("minecraft:crafting_shaped", 100),
        body: RecipeBody::CraftingShaped {
            group: String::new(),
            category: CraftingBookCategory::Misc,
            width: 2,
            height: 1,
            ingredients: vec![
                Ingredient::Vanilla(vec![NonEmptyItemStack {
                    count: 0,
                    item: lref("minecraft:oak_planks", 11),
                    patch: DataComponentPatch::default(),
                }]),
                Ingredient::Custom {
                    serializer: lref("unregistered:bad_ingredient", 301),
                    payload: CustomIngredientValue::new(vec![0]).unwrap(),
                },
            ],
            result: NonEmptyItemStack {
                count: 1,
                item: lref("minecraft:stick", 12),
                patch: DataComponentPatch::default(),
            },
            show_notification: true,
        },
    }]);

    match rt_tx.encode_outbound_update_recipes(&pkt) {
        Err(Error::UnsupportedTask(msg)) => {
            assert!(msg.contains("unregistered:bad_ingredient"), "got: {msg}");
        }
        other => panic!("expected UnsupportedTask for outbound encode, got: {other:?}"),
    }
    match rt_tx.build_local_recipe_index(&pkt) {
        Err(Error::UnsupportedTask(msg)) => {
            assert!(msg.contains("unregistered:bad_ingredient"), "got: {msg}");
        }
        other => panic!("expected UnsupportedTask for build_local_recipe_index, got: {other:?}"),
    }
}
