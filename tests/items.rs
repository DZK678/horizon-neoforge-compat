use horizon_neoforge_compat::{
    codec::Id,
    content_transaction::{
        AliasPolicy, ContentDomain, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PublishedRegistryTable, SupportedContentInventory, SupportedRegistrySpec,
    },
    items::{
        is_network_synchronized_builtin_component, is_persistent_only_data_component,
        AdventureModePredicate, ArmorTrim, AttributeModifierEntry, AttributeOperation,
        BannerPatternLayer, BeeOccupant, BlockPredicate, ComponentWireReader, ComponentWireWriter,
        ContainerClick, ContainerClickType, ContainerSetContent, CustomComponentCodec,
        CustomComponentContext, CustomComponentRegistry, CustomComponentValue, DataComponentEntry,
        DataComponentPatch, DataComponentValue, DyeColor, EitherHolder, EnchantmentMap,
        EquipmentSlotGroup, FilterableComponent, FilterableText, FireworkExplosion, FireworkShape,
        Fireworks, FoodProperties, GlobalPos, HolderOrInline, HolderSet, InlineBannerPattern,
        InlineInstrument, InlineJukeboxSong, InlineSoundEvent, InlineTrimMaterial,
        InlineTrimPattern, ItemAttributeModifiers, ItemCodecLimits, ItemEndpointHandle, ItemNbt,
        ItemNbtString, ItemRarity, ItemRegistryLookup, ItemSemanticTranslator, ItemStack,
        JukeboxPlayable, LocalRegistryRef, LodestoneTracker, MapPostProcessing, MobEffectDetails,
        MobEffectInstance, NonEmptyItemStack, PossibleEffect, PotionContents, ProfileProperty,
        ResolvableProfile, SetCreativeModeSlot, StatePropertyMatcher, SuspiciousStewEffect,
        ToolProperties, ToolRule, WritableBookContent, WrittenBookContent, BUILTIN_DATA_COMPONENTS,
        PERSISTENT_ONLY_DATA_COMPONENTS, REGISTRY_ARMOR_MATERIAL, REGISTRY_ATTRIBUTE,
        REGISTRY_BANNER_PATTERN, REGISTRY_BLOCK, REGISTRY_DATA_COMPONENT_TYPE,
        REGISTRY_ENCHANTMENT, REGISTRY_INSTRUMENT, REGISTRY_ITEM, REGISTRY_JUKEBOX_SONG,
        REGISTRY_MOB_EFFECT, REGISTRY_POTION, REGISTRY_SOUND_EVENT, REGISTRY_TRIM_MATERIAL,
        REGISTRY_TRIM_PATTERN,
    },
    registry::Snapshot,
    registry_sync::RegistrySyncHost,
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

/// Independent raw wire builder for constructing MC 1.21.1 (protocol 767)
/// item and packet wire vectors without calling any encoder in `src/items.rs`.
#[derive(Default)]
struct RawWire {
    buf: Vec<u8>,
}

impl RawWire {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    fn i8(&mut self, v: i8) -> &mut Self {
        self.buf.push(v as u8);
        self
    }

    fn bool(&mut self, v: bool) -> &mut Self {
        self.buf.push(u8::from(v));
        self
    }

    fn i16(&mut self, v: i16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_be_bytes());
        self
    }

    fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_be_bytes());
        self
    }

    fn f32(&mut self, v: f32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_bits().to_be_bytes());
        self
    }

    fn f64(&mut self, v: f64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_bits().to_be_bytes());
        self
    }

    fn varint(&mut self, v: i32) -> &mut Self {
        let mut n = v as u32;
        loop {
            let b = (n & 0x7f) as u8;
            n >>= 7;
            self.buf.push(if n == 0 { b } else { b | 0x80 });
            if n == 0 {
                break;
            }
        }
        self
    }

    fn string(&mut self, s: &str) -> &mut Self {
        self.varint(s.len() as i32);
        self.buf.extend_from_slice(s.as_bytes());
        self
    }

    fn nbt_string_raw(&mut self, s: &str) -> &mut Self {
        self.buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
        self.buf.extend_from_slice(s.as_bytes());
        self
    }

    fn nbt_text_string(&mut self, s: &str) -> &mut Self {
        self.u8(8).nbt_string_raw(s)
    }

    fn into_vec(self) -> Vec<u8> {
        self.buf
    }
}

struct PublishedFixture {
    lifetime: ContentLifetime,
    host: ContentTransactionHost,
    handles: Vec<ItemEndpointHandle>,
    server_ids: BTreeMap<(&'static str, &'static str), i32>,
    local_ids: BTreeMap<(&'static str, &'static str), u32>,
    specs: Vec<SupportedRegistrySpec>,
    snapshots: BTreeMap<Id, Snapshot>,
}

impl PublishedFixture {
    fn build(include_secondary: bool, extra_components: &[&'static str]) -> Self {
        let lifetime = ContentLifetime::baseline(1, "horizon-items-test").expect("lifetime");

        let items: &[(&'static str, u32, i32)] = &[
            ("minecraft:air", 0, 0),
            ("minecraft:stone", 10, 101),
            ("minecraft:diamond_sword", 11, 202),
            ("minecraft:shulker_box", 12, 303),
            ("minecraft:bundle", 13, 404),
            ("minecraft:crossbow", 14, 505),
            ("minecraft:arrow", 15, 606),
            ("minecraft:mushroom_stew", 16, 707),
            ("minecraft:bowl", 17, 808),
            ("minecraft:diamond_pickaxe", 18, 909),
            ("minecraft:potion", 19, 1010),
            ("minecraft:decorated_pot", 20, 1111),
            ("minecraft:brick", 21, 1212),
            ("create:brass_hand", 22, 1313),
        ];

        let mut comp_entries: Vec<(&'static str, u32, i32)> = BUILTIN_DATA_COMPONENTS
            .iter()
            .enumerate()
            .map(|(idx, &name)| (name, 100 + idx as u32, 500 + (idx as i32) * 3))
            .collect();
        for (i, &extra) in extra_components.iter().enumerate() {
            comp_entries.push((extra, 900 + i as u32, 9000 + i as i32));
        }

        let blocks: &[(&'static str, u32, i32)] = &[
            ("minecraft:stone", 30, 3001),
            ("minecraft:obsidian", 31, 3002),
            ("create:brass_casing", 32, 3003),
        ];
        let enchantments: &[(&'static str, u32, i32)] = &[
            ("minecraft:sharpness", 40, 4001),
            ("minecraft:unbreaking", 41, 4002),
        ];
        let potions: &[(&'static str, u32, i32)] = &[
            ("minecraft:healing", 50, 5001),
            ("minecraft:swiftness", 51, 5002),
        ];
        let mob_effects: &[(&'static str, u32, i32)] = &[
            ("minecraft:regeneration", 60, 6001),
            ("minecraft:speed", 61, 6002),
        ];
        let attributes: &[(&'static str, u32, i32)] = &[
            ("minecraft:generic.attack_damage", 70, 7001),
            ("minecraft:generic.movement_speed", 71, 7002),
        ];

        let mut specs = Vec::new();
        let mut consumers: Vec<Box<dyn ContentPacketPathConsumer>> = Vec::new();
        let mut handles = Vec::new();
        let mut snapshots = BTreeMap::new();
        let mut server_ids = BTreeMap::new();
        let mut local_ids = BTreeMap::new();

        let mut add_reg =
            |reg_name: &'static str, domain: ContentDomain, rows: &[(&'static str, u32, i32)]| {
                let in_path = PacketPath::new(
                    domain.clone(),
                    PacketDirection::Inbound,
                    &format!("horizon:in_{}", reg_name.replace(':', "_")),
                )
                .expect("in path");
                let out_path = PacketPath::new(
                    domain.clone(),
                    PacketDirection::Outbound,
                    &format!("horizon:out_{}", reg_name.replace(':', "_")),
                )
                .expect("out path");

                let in_handle = ItemEndpointHandle::new(in_path.clone());
                let out_handle = ItemEndpointHandle::new(out_path.clone());
                handles.push(in_handle.clone());
                handles.push(out_handle.clone());
                consumers.push(Box::new(in_handle));
                consumers.push(Box::new(out_handle));

                let mut entry_specs = Vec::new();
                let mut snap_ids = BTreeMap::new();
                for &(name, local, server) in rows {
                    let id = Id::parse(name).expect("entry id");
                    entry_specs.push(
                        ContentEntrySpec::both_ways(name, local, (local as u64) + 1, "items-v1")
                            .expect("entry spec"),
                    );
                    snap_ids.insert(server, id);
                    server_ids.insert((reg_name, name), server);
                    local_ids.insert((reg_name, name), local);
                }
                let spec = SupportedRegistrySpec::new(
                    domain,
                    true,
                    BTreeSet::from([in_path, out_path]),
                    entry_specs,
                    AliasPolicy::RejectAll,
                )
                .expect("reg spec");
                specs.push(spec);
                let reg_id = Id::parse(reg_name).expect("reg id");
                snapshots.insert(
                    reg_id.clone(),
                    Snapshot {
                        registry: reg_id,
                        ids: snap_ids,
                        aliases: BTreeMap::new(),
                    },
                );
            };

        add_reg(REGISTRY_ITEM, ContentDomain::Item, items);
        add_reg(
            REGISTRY_DATA_COMPONENT_TYPE,
            ContentDomain::DataComponentType,
            &comp_entries,
        );
        if include_secondary {
            add_reg(REGISTRY_BLOCK, ContentDomain::Block, blocks);
            add_reg(
                REGISTRY_ENCHANTMENT,
                ContentDomain::Custom(Id::parse(REGISTRY_ENCHANTMENT).unwrap()),
                enchantments,
            );
            add_reg(
                REGISTRY_POTION,
                ContentDomain::Custom(Id::parse(REGISTRY_POTION).unwrap()),
                potions,
            );
            add_reg(
                REGISTRY_MOB_EFFECT,
                ContentDomain::Custom(Id::parse(REGISTRY_MOB_EFFECT).unwrap()),
                mob_effects,
            );
            add_reg(
                REGISTRY_ATTRIBUTE,
                ContentDomain::Custom(Id::parse(REGISTRY_ATTRIBUTE).unwrap()),
                attributes,
            );
            add_reg(
                REGISTRY_TRIM_MATERIAL,
                ContentDomain::Custom(Id::parse(REGISTRY_TRIM_MATERIAL).unwrap()),
                &[
                    ("minecraft:amethyst", 80, 8001),
                    ("minecraft:gold", 81, 8002),
                ],
            );
            add_reg(
                REGISTRY_TRIM_PATTERN,
                ContentDomain::Custom(Id::parse(REGISTRY_TRIM_PATTERN).unwrap()),
                &[("minecraft:spire", 82, 8101), ("minecraft:ward", 83, 8102)],
            );
            add_reg(
                REGISTRY_ARMOR_MATERIAL,
                ContentDomain::Custom(Id::parse(REGISTRY_ARMOR_MATERIAL).unwrap()),
                &[
                    ("minecraft:diamond", 84, 8201),
                    ("minecraft:netherite", 85, 8202),
                ],
            );
            add_reg(
                REGISTRY_INSTRUMENT,
                ContentDomain::Custom(Id::parse(REGISTRY_INSTRUMENT).unwrap()),
                &[("minecraft:ponder_goat_horn", 86, 8301)],
            );
            add_reg(
                REGISTRY_SOUND_EVENT,
                ContentDomain::Custom(Id::parse(REGISTRY_SOUND_EVENT).unwrap()),
                &[
                    ("minecraft:item.goat_horn.sound.0", 87, 8401),
                    ("minecraft:music_disc.13", 88, 8402),
                ],
            );
            add_reg(
                REGISTRY_JUKEBOX_SONG,
                ContentDomain::Custom(Id::parse(REGISTRY_JUKEBOX_SONG).unwrap()),
                &[("minecraft:13", 89, 8501)],
            );
            add_reg(
                REGISTRY_BANNER_PATTERN,
                ContentDomain::Custom(Id::parse(REGISTRY_BANNER_PATTERN).unwrap()),
                &[
                    ("minecraft:creeper", 90, 8601),
                    ("minecraft:skull", 91, 8602),
                ],
            );
        }

        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            specs.clone(),
        )
        .expect("inventory");

        let mut host = ContentTransactionHost::new(inventory, consumers).expect("host");
        let staged = host.validate_content(1, &snapshots).expect("validate");
        host.commit_atomically(1, staged).expect("commit");

        Self {
            lifetime,
            host,
            handles,
            server_ids,
            local_ids,
            specs,
            snapshots,
        }
    }

    fn server_id(&self, reg: &'static str, name: &'static str) -> i32 {
        *self
            .server_ids
            .get(&(reg, name))
            .unwrap_or_else(|| panic!("missing server id {reg}::{name}"))
    }

    fn local_ref(&self, reg: &'static str, name: &'static str) -> LocalRegistryRef {
        let local_id = *self
            .local_ids
            .get(&(reg, name))
            .unwrap_or_else(|| panic!("missing local id {reg}::{name}"));
        LocalRegistryRef::parse(local_id, name).expect("local ref")
    }

    fn translator(&self, custom: CustomComponentRegistry) -> ItemSemanticTranslator<'static> {
        ItemSemanticTranslator::from_endpoints(
            1,
            self.lifetime.clone(),
            ItemCodecLimits::default(),
            self.handles.clone(),
            custom,
        )
        .expect("translator")
    }
}

/// Modded bidirectional component codec (`create:filter_spec`) carrying a
/// translated `minecraft:item` ID, a translated `minecraft:block` ID, and a
/// boolean flag.
struct CreateFilterSpecCodec {
    id: Id,
}

impl CreateFilterSpecCodec {
    fn new() -> Self {
        Self {
            id: Id::parse("create:filter_spec").unwrap(),
        }
    }
}

impl CustomComponentCodec for CreateFilterSpecCodec {
    fn component_id(&self) -> &Id {
        &self.id
    }

    fn decode_inbound(
        &self,
        reader: &mut ComponentWireReader<'_>,
        lookup: &mut CustomComponentContext<'_, '_>,
    ) -> Result<CustomComponentValue> {
        let server_item = reader.read_varint()?;
        let server_block = reader.read_varint()?;
        let match_nbt = reader.read_bool()?;

        let local_item = lookup.translate_inbound(REGISTRY_ITEM, server_item)?;
        let local_block = lookup.translate_inbound(REGISTRY_BLOCK, server_block)?;

        let mut payload = Vec::new();
        payload.extend_from_slice(&local_item.local_id.to_be_bytes());
        payload.extend_from_slice(&local_block.local_id.to_be_bytes());
        payload.push(u8::from(match_nbt));
        Ok(CustomComponentValue::new(self.id.clone(), payload))
    }

    fn encode_outbound(
        &self,
        value: &CustomComponentValue,
        writer: &mut ComponentWireWriter,
        lookup: &mut CustomComponentContext<'_, '_>,
    ) -> Result<()> {
        if value.local_payload.len() != 9 {
            return Err(Error::Invalid("create:filter_spec payload length"));
        }
        let item_local = u32::from_be_bytes(value.local_payload[0..4].try_into().unwrap());
        let block_local = u32::from_be_bytes(value.local_payload[4..8].try_into().unwrap());
        let match_nbt = match value.local_payload[8] {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid("create:filter_spec flag")),
        };
        let item_ref = LocalRegistryRef::parse(item_local, "create:brass_hand")?;
        let block_ref = LocalRegistryRef::parse(block_local, "create:brass_casing")?;
        let server_item = lookup.translate_outbound(REGISTRY_ITEM, &item_ref)?;
        let server_block = lookup.translate_outbound(REGISTRY_BLOCK, &block_ref)?;

        writer.write_varint(server_item)?;
        writer.write_varint(server_block)?;
        writer.write_bool(match_nbt)
    }
}

#[test]
fn independent_wire_vector_empty_and_simple_item_stack_round_trip() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let empty = tr.decode_inbound_item_stack(&[0x00]).expect("empty stack");
    assert_eq!(empty, ItemStack::Empty);
    assert_eq!(tr.encode_outbound_item_stack(&empty).unwrap(), vec![0x00]);

    let mut raw = RawWire::default();
    raw.varint(16)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:diamond_sword"))
        .varint(3)
        .varint(1)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:damage"))
        .varint(42)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:unbreakable"))
        .bool(true)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_name"))
        .nbt_text_string("Blade")
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:repair_cost"));
    let wire = raw.into_vec();

    let decoded = tr.decode_inbound_item_stack(&wire).expect("decode");
    let ItemStack::NonEmpty(stack) = &decoded else {
        panic!("expected non-empty stack");
    };
    assert_eq!(stack.count, 16);
    assert_eq!(
        stack.item,
        fx.local_ref(REGISTRY_ITEM, "minecraft:diamond_sword")
    );
    assert_eq!(stack.patch.added.len(), 3);
    assert_eq!(stack.patch.added[0].value, DataComponentValue::Damage(42));
    assert_eq!(
        stack.patch.added[1].value,
        DataComponentValue::Unbreakable {
            show_in_tooltip: true
        }
    );
    assert_eq!(
        stack.patch.added[2].value,
        DataComponentValue::CustomName(ItemNbt::String(ItemNbtString::from_utf8("Blade").unwrap()))
    );
    assert_eq!(
        stack.patch.removed,
        vec![fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:repair_cost")]
    );

    let reencoded = tr.encode_outbound_item_stack(&decoded).expect("encode");
    assert_eq!(reencoded, wire);
}

#[test]
fn deep_nested_container_bundle_crossbow_food_and_cross_registry_round_trip() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let arrow = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:arrow"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(
                    REGISTRY_DATA_COMPONENT_TYPE,
                    "minecraft:enchantment_glint_override",
                ),
                value: DataComponentValue::EnchantmentGlintOverride(true),
            }],
            removed: vec![],
        },
    };

    let crossbow = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:crossbow"),
        patch: DataComponentPatch {
            added: vec![
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:charged_projectiles",
                    ),
                    value: DataComponentValue::ChargedProjectiles(vec![arrow]),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:enchantments"),
                    value: DataComponentValue::Enchantments(EnchantmentMap {
                        entries: vec![
                            (fx.local_ref(REGISTRY_ENCHANTMENT, "minecraft:sharpness"), 5),
                            (
                                fx.local_ref(REGISTRY_ENCHANTMENT, "minecraft:unbreaking"),
                                3,
                            ),
                        ],
                        show_in_tooltip: true,
                    }),
                },
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:attribute_modifiers",
                    ),
                    value: DataComponentValue::AttributeModifiers(ItemAttributeModifiers {
                        modifiers: vec![AttributeModifierEntry {
                            attribute: fx
                                .local_ref(REGISTRY_ATTRIBUTE, "minecraft:generic.attack_damage"),
                            modifier_id: Id::parse("create:brass_bonus").unwrap(),
                            amount_bits: 7.5_f64.to_bits(),
                            operation: AttributeOperation::AddValue,
                            slot_group: EquipmentSlotGroup::MainHand,
                        }],
                        show_in_tooltip: true,
                    }),
                },
            ],
            removed: vec![],
        },
    };

    let bowl = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:bowl"),
        patch: DataComponentPatch::default(),
    };

    let stew = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:mushroom_stew"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:food"),
                value: DataComponentValue::Food(FoodProperties {
                    nutrition: 6,
                    saturation_bits: 7.2_f32.to_bits(),
                    can_always_eat: true,
                    eat_seconds_bits: 1.6_f32.to_bits(),
                    using_converts_to: Some(Box::new(bowl)),
                    effects: vec![PossibleEffect {
                        effect: MobEffectInstance {
                            effect: fx.local_ref(REGISTRY_MOB_EFFECT, "minecraft:regeneration"),
                            details: MobEffectDetails {
                                amplifier: 1,
                                duration: 200,
                                ambient: false,
                                show_particles: true,
                                show_icon: true,
                                hidden_effect: Some(Box::new(MobEffectDetails {
                                    amplifier: 0,
                                    duration: -1,
                                    ambient: true,
                                    show_particles: false,
                                    show_icon: false,
                                    hidden_effect: None,
                                })),
                            },
                        },
                        probability_bits: 0.75_f32.to_bits(),
                    }],
                }),
            }],
            removed: vec![],
        },
    };

    let pickaxe = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:diamond_pickaxe"),
        patch: DataComponentPatch {
            added: vec![
                DataComponentEntry {
                    component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:tool"),
                    value: DataComponentValue::Tool(ToolProperties {
                        rules: vec![
                            ToolRule {
                                blocks: HolderSet::Direct(vec![
                                    fx.local_ref(REGISTRY_BLOCK, "minecraft:obsidian"),
                                    fx.local_ref(REGISTRY_BLOCK, "create:brass_casing"),
                                ]),
                                speed_bits: Some(8.0_f32.to_bits()),
                                correct_for_drops: Some(true),
                            },
                            ToolRule {
                                blocks: HolderSet::Tag(
                                    Id::parse("minecraft:mineable/pickaxe").unwrap(),
                                ),
                                speed_bits: None,
                                correct_for_drops: Some(true),
                            },
                        ],
                        default_mining_speed_bits: 1.0_f32.to_bits(),
                        damage_per_block: 1,
                    }),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:can_break"),
                    value: DataComponentValue::CanBreak(AdventureModePredicate {
                        predicates: vec![BlockPredicate {
                            blocks: Some(HolderSet::Direct(vec![
                                fx.local_ref(REGISTRY_BLOCK, "minecraft:stone")
                            ])),
                            properties: Some(vec![
                                StatePropertyMatcher::Exact {
                                    name: "axis".into(),
                                    value: "y".into(),
                                },
                                StatePropertyMatcher::Ranged {
                                    name: "age".into(),
                                    min: Some("1".into()),
                                    max: Some("7".into()),
                                },
                            ]),
                            nbt: Some(vec![(
                                ItemNbtString::from_utf8("CustomTag").unwrap(),
                                ItemNbt::Int(99),
                            )]),
                        }],
                        show_in_tooltip: false,
                    }),
                },
            ],
            removed: vec![],
        },
    };

    let potion = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:potion"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx
                    .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:potion_contents"),
                value: DataComponentValue::PotionContents(PotionContents {
                    potion: Some(fx.local_ref(REGISTRY_POTION, "minecraft:healing")),
                    custom_color: Some(0x385DC6),
                    custom_effects: vec![MobEffectInstance {
                        effect: fx.local_ref(REGISTRY_MOB_EFFECT, "minecraft:speed"),
                        details: MobEffectDetails {
                            amplifier: 2,
                            duration: 600,
                            ambient: false,
                            show_particles: true,
                            show_icon: true,
                            hidden_effect: None,
                        },
                    }],
                }),
            }],
            removed: vec![],
        },
    };

    let pot = NonEmptyItemStack {
        count: 2,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:decorated_pot"),
        patch: DataComponentPatch {
            added: vec![
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:pot_decorations"),
                    value: DataComponentValue::PotDecorations(vec![
                        fx.local_ref(REGISTRY_ITEM, "minecraft:brick"),
                        fx.local_ref(REGISTRY_ITEM, "create:brass_hand"),
                    ]),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:block_state"),
                    value: DataComponentValue::BlockState(vec![
                        ("facing".into(), "north".into()),
                        ("waterlogged".into(), "false".into()),
                    ]),
                },
                DataComponentEntry {
                    component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:lore"),
                    value: DataComponentValue::Lore(vec![
                        ItemNbt::String(ItemNbtString::from_utf8("Line 1").unwrap()),
                        ItemNbt::Compound(vec![(
                            ItemNbtString::from_utf8("text").unwrap(),
                            ItemNbt::String(ItemNbtString::from_utf8("Line 2").unwrap()),
                        )]),
                    ]),
                },
                DataComponentEntry {
                    component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:rarity"),
                    value: DataComponentValue::Rarity(ItemRarity::Epic),
                },
            ],
            removed: vec![],
        },
    };

    let bundle = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:bundle"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx
                    .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:bundle_contents"),
                value: DataComponentValue::BundleContents(vec![
                    crossbow, stew, pickaxe, potion, pot,
                ]),
            }],
            removed: vec![],
        },
    };

    let shulker = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:shulker_box"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:container"),
                value: DataComponentValue::Container(vec![
                    ItemStack::Empty,
                    ItemStack::NonEmpty(bundle),
                ]),
            }],
            removed: vec![],
        },
    });

    let wire = tr
        .encode_outbound_item_stack(&shulker)
        .expect("encode shulker");
    let round_tripped = tr.decode_inbound_item_stack(&wire).expect("decode shulker");
    assert_eq!(round_tripped, shulker);

    let snap = fx.host.active_snapshot().expect("snapshot");
    let snap_tr = ItemSemanticTranslator::from_snapshot(
        1,
        fx.lifetime.clone(),
        ItemCodecLimits::default(),
        snap,
        CustomComponentRegistry::new(),
    )
    .expect("snapshot translator");
    assert_eq!(snap_tr.decode_inbound_item_stack(&wire).unwrap(), shulker);
    assert_eq!(snap_tr.encode_outbound_item_stack(&shulker).unwrap(), wire);
}

#[test]
fn play_packets_container_set_slot_content_creative_and_click_round_trip() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let mut raw_slot = RawWire::default();
    raw_slot
        .u8(2)
        .varint(7)
        .i16(14)
        .varint(5)
        .varint(fx.server_id(REGISTRY_ITEM, "create:brass_hand"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_model_data"))
        .varint(777);
    let set_slot = tr
        .decode_inbound_container_set_slot(&raw_slot.into_vec())
        .expect("decode set_slot");
    assert_eq!(set_slot.container_id, 2);
    assert_eq!(set_slot.state_id, 7);
    assert_eq!(set_slot.slot, 14);
    let ItemStack::NonEmpty(ref s) = set_slot.item else {
        panic!("expected non-empty item");
    };
    assert_eq!(s.item, fx.local_ref(REGISTRY_ITEM, "create:brass_hand"));
    assert_eq!(
        s.patch.added[0].value,
        DataComponentValue::CustomModelData(777)
    );

    let mut raw_content = RawWire::default();
    raw_content
        .u8(1)
        .varint(9)
        .varint(2)
        .varint(0)
        .varint(3)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(0)
        .varint(0)
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:bowl"))
        .varint(0)
        .varint(0);
    let content = tr
        .decode_inbound_container_set_content(&raw_content.into_vec())
        .expect("decode set_content");
    assert_eq!(
        content,
        ContainerSetContent {
            container_id: 1,
            state_id: 9,
            items: vec![
                ItemStack::Empty,
                ItemStack::NonEmpty(NonEmptyItemStack {
                    count: 3,
                    item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
                    patch: DataComponentPatch::default(),
                }),
            ],
            carried_item: ItemStack::NonEmpty(NonEmptyItemStack {
                count: 1,
                item: fx.local_ref(REGISTRY_ITEM, "minecraft:bowl"),
                patch: DataComponentPatch::default(),
            }),
        }
    );

    let creative = SetCreativeModeSlot {
        slot: 36,
        item: set_slot.item.clone(),
    };
    let creative_bytes = tr
        .encode_outbound_set_creative_mode_slot(&creative)
        .expect("encode creative");
    let mut expected_creative = RawWire::default();
    expected_creative
        .i16(36)
        .varint(5)
        .varint(fx.server_id(REGISTRY_ITEM, "create:brass_hand"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_model_data"))
        .varint(777);
    assert_eq!(creative_bytes, expected_creative.into_vec());

    let click = ContainerClick {
        container_id: 1,
        state_id: 10,
        slot_num: 14,
        button_num: 0,
        click_type: ContainerClickType::Pickup,
        changed_slots: vec![
            (14, ItemStack::Empty),
            (
                15,
                ItemStack::NonEmpty(NonEmptyItemStack {
                    count: 2,
                    item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
                    patch: DataComponentPatch::default(),
                }),
            ),
        ],
        carried_item: set_slot.item,
    };
    let click_bytes = tr
        .encode_outbound_container_click(&click)
        .expect("encode click");
    let mut expected_click = RawWire::default();
    expected_click
        .u8(1)
        .varint(10)
        .i16(14)
        .i8(0)
        .varint(0)
        .varint(2)
        .i16(14)
        .varint(0)
        .i16(15)
        .varint(2)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(0)
        .varint(0)
        .varint(5)
        .varint(fx.server_id(REGISTRY_ITEM, "create:brass_hand"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_model_data"))
        .varint(777);
    assert_eq!(click_bytes, expected_click.into_vec());

    let bad_click = ContainerClick {
        changed_slots: vec![(14, ItemStack::Empty), (14, ItemStack::Empty)],
        ..click
    };
    assert!(matches!(
        tr.encode_outbound_container_click(&bad_click),
        Err(Error::Duplicate(_))
    ));
}

#[test]
fn custom_modded_component_codec_round_trips_and_unregistered_fails_closed() {
    let fx = PublishedFixture::build(true, &["create:filter_spec", "modx:unknown_blob"]);

    let mut registry = CustomComponentRegistry::new();
    registry
        .register(Box::new(CreateFilterSpecCodec::new()))
        .expect("register");
    let tr = fx.translator(registry);

    let mut raw = RawWire::default();
    raw.varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "create:brass_hand"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "create:filter_spec"))
        .varint(fx.server_id(REGISTRY_ITEM, "create:brass_hand"))
        .varint(fx.server_id(REGISTRY_BLOCK, "create:brass_casing"))
        .bool(true);
    let wire = raw.into_vec();

    let decoded = tr.decode_inbound_item_stack(&wire).expect("decode custom");
    let reencoded = tr
        .encode_outbound_item_stack(&decoded)
        .expect("encode custom");
    assert_eq!(reencoded, wire);

    let mut raw_unknown_added = RawWire::default();
    raw_unknown_added
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "modx:unknown_blob"))
        .u8(0xAA);
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw_unknown_added.into_vec()),
        Err(Error::Invalid("unsupported data component type"))
    ));

    let mut raw_unknown_removed = RawWire::default();
    raw_unknown_removed
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(0)
        .varint(1)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "modx:unknown_blob"));
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw_unknown_removed.into_vec()),
        Err(Error::Invalid("unsupported data component type"))
    ));

    struct ShadowCodec(Id);
    impl CustomComponentCodec for ShadowCodec {
        fn component_id(&self) -> &Id {
            &self.0
        }
        fn decode_inbound(
            &self,
            _: &mut ComponentWireReader<'_>,
            _: &mut CustomComponentContext<'_, '_>,
        ) -> Result<CustomComponentValue> {
            unreachable!()
        }
        fn encode_outbound(
            &self,
            _: &CustomComponentValue,
            _: &mut ComponentWireWriter,
            _: &mut CustomComponentContext<'_, '_>,
        ) -> Result<()> {
            unreachable!()
        }
    }
    let mut reg2 = CustomComponentRegistry::new();
    assert!(matches!(
        reg2.register(Box::new(ShadowCodec(
            Id::parse("minecraft:damage").unwrap()
        ))),
        Err(Error::Invalid(_))
    ));
    reg2.register(Box::new(CreateFilterSpecCodec::new()))
        .unwrap();
    assert!(matches!(
        reg2.register(Box::new(CreateFilterSpecCodec::new())),
        Err(Error::Duplicate(_))
    ));
}

#[test]
fn lifecycle_revocation_and_lifetime_rotation_immediately_fail_closed() {
    let mut fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let stack = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch::default(),
    });
    let wire = tr
        .encode_outbound_item_stack(&stack)
        .expect("active encode");
    assert_eq!(
        tr.decode_inbound_item_stack(&wire).expect("active decode"),
        stack
    );

    fx.host.clear_epoch(1);
    assert!(matches!(
        tr.decode_inbound_item_stack(&wire),
        Err(Error::State(_))
    ));
    assert!(matches!(
        tr.encode_outbound_item_stack(&stack),
        Err(Error::State(_))
    ));

    let mut fx2 = PublishedFixture::build(true, &[]);
    let tr2 = fx2.translator(CustomComponentRegistry::new());
    let wire2 = tr2
        .encode_outbound_item_stack(&stack)
        .expect("active encode");
    let next_lifetime = ContentLifetime::baseline(2, "horizon-items-test").unwrap();
    fx2.host.rotate_lifetime(next_lifetime);
    assert!(matches!(
        tr2.decode_inbound_item_stack(&wire2),
        Err(Error::State(_))
    ));
    assert!(matches!(
        tr2.encode_outbound_item_stack(&stack),
        Err(Error::State(_))
    ));
}

#[test]
fn missing_secondary_registry_and_unknown_ids_fail_closed() {
    let fx = PublishedFixture::build(false, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let mut raw_ench = RawWire::default();
    raw_ench
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:diamond_sword"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:enchantments"))
        .varint(1)
        .varint(4001)
        .varint(3)
        .bool(true);
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw_ench.into_vec()),
        Err(Error::Missing(_))
    ));

    let mut raw_bad_item = RawWire::default();
    raw_bad_item.varint(1).varint(999_999).varint(0).varint(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw_bad_item.into_vec()),
        Err(Error::Missing(_))
    ));

    let forged_ref = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: LocalRegistryRef::parse(10, "minecraft:diamond_sword").unwrap(),
        patch: DataComponentPatch::default(),
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&forged_ref),
        Err(Error::Invalid(_))
    ));

    let mismatched_comp = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:damage"),
                value: DataComponentValue::MaxStackSize(16),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&mismatched_comp),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn malformed_wire_duplicate_components_limits_and_nesting_fail_closed() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let mut neg = RawWire::default();
    neg.varint(-1);
    assert!(matches!(
        tr.decode_inbound_item_stack(&neg.into_vec()),
        Err(Error::Invalid(_))
    ));

    assert!(matches!(
        tr.decode_inbound_non_empty_item_stack(&[0x00]),
        Err(Error::Invalid(_))
    ));

    let mut over = RawWire::default();
    over.varint(100)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(0)
        .varint(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&over.into_vec()),
        Err(Error::Limit(_))
    ));

    let mut overlap = RawWire::default();
    overlap
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(1)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:damage"))
        .varint(5)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:damage"));
    assert!(matches!(
        tr.decode_inbound_item_stack(&overlap.into_vec()),
        Err(Error::Duplicate(_))
    ));

    let mut bad_bool = RawWire::default();
    bad_bool
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:unbreakable"))
        .u8(2);
    assert!(matches!(
        tr.decode_inbound_item_stack(&bad_bool.into_vec()),
        Err(Error::Invalid(_))
    ));

    let mut nan_food = RawWire::default();
    nan_food
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:mushroom_stew"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:food"))
        .varint(4)
        .f32(f32::NAN)
        .bool(false)
        .f32(1.6)
        .bool(false)
        .varint(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&nan_food.into_vec()),
        Err(Error::Invalid(_))
    ));

    let mut trailing = RawWire::default();
    trailing.varint(0).u8(0xFF);
    assert!(matches!(
        tr.decode_inbound_item_stack(&trailing.into_vec()),
        Err(Error::Trailing)
    ));

    let mut trunc = RawWire::default();
    trunc
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"));
    assert!(matches!(
        tr.decode_inbound_item_stack(&trunc.into_vec()),
        Err(Error::Truncated)
    ));

    let strict_limits = ItemCodecLimits {
        max_nesting_depth: 3,
        ..ItemCodecLimits::default()
    };
    let strict_tr = ItemSemanticTranslator::from_endpoints(
        1,
        fx.lifetime.clone(),
        strict_limits,
        fx.handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let mut nested = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch::default(),
    };
    for _ in 0..3 {
        nested = NonEmptyItemStack {
            count: 1,
            item: fx.local_ref(REGISTRY_ITEM, "minecraft:bundle"),
            patch: DataComponentPatch {
                added: vec![DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:bundle_contents"),
                    value: DataComponentValue::BundleContents(vec![nested]),
                }],
                removed: vec![],
            },
        };
    }
    assert!(matches!(
        strict_tr.encode_outbound_non_empty_item_stack(&nested),
        Err(Error::Limit("item nesting depth"))
    ));

    let mut bad_name = RawWire::default();
    bad_name
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_name"))
        .u8(3)
        .i32(42);
    assert!(matches!(
        tr.decode_inbound_item_stack(&bad_name.into_vec()),
        Err(Error::Invalid(_))
    ));

    let mut dup_nbt = RawWire::default();
    dup_nbt
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_data"))
        .u8(10)
        .u8(1)
        .nbt_string_raw("k")
        .i8(1)
        .u8(1)
        .nbt_string_raw("k")
        .i8(2)
        .u8(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&dup_nbt.into_vec()),
        Err(Error::Duplicate(_))
    ));

    let special_str = ItemNbtString::from_utf8("hello\0🔥world").expect("modified utf8");
    let custom_data_stack = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_data"),
                value: DataComponentValue::CustomData(vec![(
                    ItemNbtString::from_utf8("msg").unwrap(),
                    ItemNbt::String(special_str.clone()),
                )]),
            }],
            removed: vec![],
        },
    });
    let cd_wire = tr.encode_outbound_item_stack(&custom_data_stack).unwrap();
    let cd_back = tr.decode_inbound_item_stack(&cd_wire).unwrap();
    assert_eq!(cd_back, custom_data_stack);
    assert_eq!(
        special_str.to_utf8_string().as_deref(),
        Some("hello\0🔥world")
    );
}

#[test]
fn endpoint_constructor_enforces_both_ways_symmetry_and_required_registries() {
    let lifetime = ContentLifetime::baseline(1, "symmetry-test").unwrap();
    let item_in = ItemEndpointHandle::new(
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "horizon:in").unwrap(),
    );
    let item_out = ItemEndpointHandle::new(
        PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "horizon:out",
        )
        .unwrap(),
    );
    let comp_in = ItemEndpointHandle::new(
        PacketPath::new(
            ContentDomain::DataComponentType,
            PacketDirection::Inbound,
            "horizon:cin",
        )
        .unwrap(),
    );
    let comp_out = ItemEndpointHandle::new(
        PacketPath::new(
            ContentDomain::DataComponentType,
            PacketDirection::Outbound,
            "horizon:cout",
        )
        .unwrap(),
    );
    let block_in_only = ItemEndpointHandle::new(
        PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "horizon:bin",
        )
        .unwrap(),
    );

    assert!(matches!(
        ItemSemanticTranslator::from_endpoints(
            0,
            lifetime.clone(),
            ItemCodecLimits::default(),
            vec![
                item_in.clone(),
                item_out.clone(),
                comp_in.clone(),
                comp_out.clone()
            ],
            CustomComponentRegistry::new(),
        ),
        Err(Error::Invalid(_))
    ));

    assert!(matches!(
        ItemSemanticTranslator::from_endpoints(
            1,
            lifetime.clone(),
            ItemCodecLimits::default(),
            vec![item_in.clone(), comp_in.clone(), comp_out.clone()],
            CustomComponentRegistry::new(),
        ),
        Err(Error::Missing(_))
    ));

    assert!(matches!(
        ItemSemanticTranslator::from_endpoints(
            1,
            lifetime,
            ItemCodecLimits::default(),
            vec![item_in, item_out, comp_in, comp_out, block_in_only],
            CustomComponentRegistry::new(),
        ),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn independent_wire_vectors_for_attribute_modifiers_tool_potion_and_remaining_builtins() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let mut raw = RawWire::default();
    raw.varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:diamond_pickaxe"))
        .varint(6)
        .varint(0)
        .varint(fx.server_id(
            REGISTRY_DATA_COMPONENT_TYPE,
            "minecraft:attribute_modifiers",
        ))
        .varint(1)
        .varint(fx.server_id(REGISTRY_ATTRIBUTE, "minecraft:generic.movement_speed"))
        .string("create:brass_speed")
        .f64(0.125)
        .varint(1)
        .varint(4)
        .bool(false)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:tool"))
        .varint(2)
        .varint(2)
        .varint(fx.server_id(REGISTRY_BLOCK, "minecraft:obsidian"))
        .bool(true)
        .f32(12.0)
        .bool(true)
        .bool(true)
        .varint(0)
        .string("minecraft:mineable/pickaxe")
        .bool(false)
        .bool(false)
        .f32(1.5)
        .varint(2)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:potion_contents"))
        .bool(true)
        .varint(fx.server_id(REGISTRY_POTION, "minecraft:swiftness"))
        .bool(true)
        .i32(0x112233)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:dyed_color"))
        .i32(0xFF8800)
        .bool(true)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:map_color"))
        .i32(0x445566)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:map_id"))
        .varint(42);
    let wire = raw.into_vec();

    let decoded = tr.decode_inbound_item_stack(&wire).expect("decode vector");
    let reencoded = tr.encode_outbound_item_stack(&decoded).expect("reencode");
    assert_eq!(reencoded, wire);

    let remaining_stack = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 3,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:max_stack_size"),
                    value: DataComponentValue::MaxStackSize(64),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:max_damage"),
                    value: DataComponentValue::MaxDamage(1561),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:item_name"),
                    value: DataComponentValue::ItemName(ItemNbt::String(
                        ItemNbtString::from_utf8("Special Stone").unwrap(),
                    )),
                },
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:stored_enchantments",
                    ),
                    value: DataComponentValue::StoredEnchantments(EnchantmentMap {
                        entries: vec![(
                            fx.local_ref(REGISTRY_ENCHANTMENT, "minecraft:sharpness"),
                            4,
                        )],
                        show_in_tooltip: true,
                    }),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:can_place_on"),
                    value: DataComponentValue::CanPlaceOn(AdventureModePredicate {
                        predicates: vec![BlockPredicate {
                            blocks: Some(HolderSet::Tag(Id::parse("minecraft:planks").unwrap())),
                            properties: None,
                            nbt: None,
                        }],
                        show_in_tooltip: true,
                    }),
                },
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:hide_additional_tooltip",
                    ),
                    value: DataComponentValue::HideAdditionalTooltip,
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:hide_tooltip"),
                    value: DataComponentValue::HideTooltip,
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:repair_cost"),
                    value: DataComponentValue::RepairCost(7),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:creative_slot_lock"),
                    value: DataComponentValue::CreativeSlotLock,
                },
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:enchantment_glint_override",
                    ),
                    value: DataComponentValue::EnchantmentGlintOverride(true),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:fire_resistant"),
                    value: DataComponentValue::FireResistant,
                },
                DataComponentEntry {
                    component_type: fx.local_ref(
                        REGISTRY_DATA_COMPONENT_TYPE,
                        "minecraft:ominous_bottle_amplifier",
                    ),
                    value: DataComponentValue::OminousBottleAmplifier(4),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:block_entity_data"),
                    value: DataComponentValue::BlockEntityData(vec![(
                        ItemNbtString::from_utf8("id").unwrap(),
                        ItemNbt::String(ItemNbtString::from_utf8("minecraft:chest").unwrap()),
                    )]),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:entity_data"),
                    value: DataComponentValue::EntityData(vec![(
                        ItemNbtString::from_utf8("NoAI").unwrap(),
                        ItemNbt::Byte(1),
                    )]),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:bucket_entity_data"),
                    value: DataComponentValue::BucketEntityData(vec![(
                        ItemNbtString::from_utf8("Age").unwrap(),
                        ItemNbt::Int(120),
                    )]),
                },
            ],
            removed: vec![],
        },
    });
    let rem_wire = tr
        .encode_outbound_item_stack(&remaining_stack)
        .expect("encode remaining");
    assert_eq!(
        tr.decode_inbound_item_stack(&rem_wire)
            .expect("decode remaining"),
        remaining_stack
    );
}

#[test]
fn failed_atomic_commit_rolls_back_item_endpoints_and_refuses_translation() {
    struct FailingActivateConsumer {
        path: PacketPath,
        staged: bool,
    }
    impl ContentPacketPathConsumer for FailingActivateConsumer {
        fn path(&self) -> &PacketPath {
            &self.path
        }
        fn stage(&mut self, _epoch: u64, _table: &PublishedRegistryTable) -> Result<()> {
            self.staged = true;
            Ok(())
        }
        fn activate(&mut self, _epoch: u64) -> Result<()> {
            Err(Error::State("simulated activate failure"))
        }
        fn rollback(&mut self, _epoch: u64) {
            self.staged = false;
        }
        fn rollback_publication(&mut self, _epoch: u64, _publication_id: u64) {
            self.staged = false;
        }
        fn finalize_commit(&mut self, _epoch: u64) {}
        fn revoke_epoch(&mut self, _epoch: u64) {
            self.staged = false;
        }
        fn revoke_publication(&mut self, _epoch: u64, _publication_id: u64) {
            self.staged = false;
        }
        fn active_epoch(&self) -> Option<u64> {
            None
        }
        fn has_staged(&self) -> bool {
            self.staged
        }
        fn verify_finalized(&self, _epoch: u64, _publication_id: u64) -> Result<()> {
            Err(Error::State("FailingActivateConsumer never activates"))
        }
    }

    let lifetime = ContentLifetime::baseline(1, "rollback-items").unwrap();
    let item_in =
        PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "horizon:in").unwrap();
    let item_out = PacketPath::new(
        ContentDomain::Item,
        PacketDirection::Outbound,
        "horizon:out",
    )
    .unwrap();
    let comp_in = PacketPath::new(
        ContentDomain::DataComponentType,
        PacketDirection::Inbound,
        "horizon:cin",
    )
    .unwrap();
    let comp_out = PacketPath::new(
        ContentDomain::DataComponentType,
        PacketDirection::Outbound,
        "horizon:cout",
    )
    .unwrap();

    let item_in_h = ItemEndpointHandle::new(item_in.clone());
    let item_out_h = ItemEndpointHandle::new(item_out.clone());
    let comp_in_h = ItemEndpointHandle::new(comp_in.clone());
    let comp_out_h = ItemEndpointHandle::new(comp_out.clone());

    let item_spec = SupportedRegistrySpec::new(
        ContentDomain::Item,
        true,
        BTreeSet::from([item_in, item_out]),
        vec![ContentEntrySpec::both_ways("minecraft:stone", 1, 10, "v1").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();
    let comp_spec = SupportedRegistrySpec::new(
        ContentDomain::DataComponentType,
        true,
        BTreeSet::from([comp_in, comp_out.clone()]),
        vec![ContentEntrySpec::both_ways("minecraft:damage", 1, 20, "v1").unwrap()],
        AliasPolicy::RejectAll,
    )
    .unwrap();

    let inventory = SupportedContentInventory::new(
        lifetime.clone(),
        ContentTransactionLimits::default(),
        vec![item_spec, comp_spec],
    )
    .unwrap();

    let consumers: Vec<Box<dyn ContentPacketPathConsumer>> = vec![
        Box::new(item_in_h.clone()),
        Box::new(item_out_h.clone()),
        Box::new(comp_in_h.clone()),
        Box::new(FailingActivateConsumer {
            path: comp_out,
            staged: false,
        }),
    ];

    let mut host = ContentTransactionHost::new(inventory, consumers).unwrap();
    let mut snapshots = BTreeMap::new();
    snapshots.insert(
        Id::parse(REGISTRY_ITEM).unwrap(),
        Snapshot {
            registry: Id::parse(REGISTRY_ITEM).unwrap(),
            ids: BTreeMap::from([(77, Id::parse("minecraft:stone").unwrap())]),
            aliases: BTreeMap::new(),
        },
    );
    snapshots.insert(
        Id::parse(REGISTRY_DATA_COMPONENT_TYPE).unwrap(),
        Snapshot {
            registry: Id::parse(REGISTRY_DATA_COMPONENT_TYPE).unwrap(),
            ids: BTreeMap::from([(88, Id::parse("minecraft:damage").unwrap())]),
            aliases: BTreeMap::new(),
        },
    );

    let batch = host.validate_content(1, &snapshots).unwrap();
    assert!(host.commit_atomically(1, batch).is_err());

    assert_eq!(item_in_h.active_epoch(), None);
    assert_eq!(item_out_h.active_epoch(), None);
    assert_eq!(comp_in_h.active_epoch(), None);
    assert!(!item_in_h.has_staged());
    assert!(!item_out_h.has_staged());
    assert!(!comp_in_h.has_staged());

    let tr = ItemSemanticTranslator::from_endpoints(
        1,
        lifetime,
        ItemCodecLimits::default(),
        vec![item_in_h, item_out_h, comp_in_h, comp_out_h],
        CustomComponentRegistry::new(),
    )
    .unwrap();
    let mut raw = RawWire::default();
    raw.varint(1).varint(77).varint(0).varint(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw.into_vec()),
        Err(Error::State(_))
    ));
}

#[test]
fn total_stack_budget_prevents_wide_container_amplification() {
    let fx = PublishedFixture::build(true, &[]);
    let strict_limits = ItemCodecLimits {
        max_total_stacks: 4,
        ..ItemCodecLimits::default()
    };
    let tr = ItemSemanticTranslator::from_endpoints(
        1,
        fx.lifetime.clone(),
        strict_limits,
        fx.handles.clone(),
        CustomComponentRegistry::new(),
    )
    .unwrap();

    let wide = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:shulker_box"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:container"),
                value: DataComponentValue::Container(vec![
                    ItemStack::Empty,
                    ItemStack::Empty,
                    ItemStack::Empty,
                    ItemStack::Empty,
                ]),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&wide),
        Err(Error::Limit("item total stacks"))
    ));
}

#[test]
fn all_57_mc_1_21_1_builtin_components_round_trip_including_newly_added_and_intangible_nbt() {
    assert_eq!(BUILTIN_DATA_COMPONENTS.len(), 57);
    assert_eq!(PERSISTENT_ONLY_DATA_COMPONENTS.len(), 6);
    assert_eq!(
        BUILTIN_DATA_COMPONENTS
            .iter()
            .filter(|id| is_network_synchronized_builtin_component(id))
            .count(),
        51
    );
    for id in PERSISTENT_ONLY_DATA_COMPONENTS {
        assert!(is_persistent_only_data_component(id));
        assert!(!is_network_synchronized_builtin_component(id));
    }

    let fx = PublishedFixture::build(true, &[]);
    let default_tr = fx.translator(CustomComponentRegistry::new());

    // Default limits fail closed on all 6 persistent-only components (added & removed)
    for id in PERSISTENT_ONLY_DATA_COMPONENTS {
        let removed_stack = ItemStack::NonEmpty(NonEmptyItemStack {
            count: 1,
            item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
            patch: DataComponentPatch {
                added: vec![],
                removed: vec![fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, id)],
            },
        });
        assert!(matches!(
            default_tr.encode_outbound_item_stack(&removed_stack),
            Err(Error::Invalid(
                "persistent-only data component is not network-synchronized"
            ))
        ));
        let mut raw_removed = RawWire::default();
        raw_removed
            .varint(1)
            .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
            .varint(0)
            .varint(1)
            .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, id));
        assert!(matches!(
            default_tr.decode_inbound_item_stack(&raw_removed.into_vec()),
            Err(Error::Invalid(
                "persistent-only data component is not network-synchronized"
            ))
        ));
    }

    // Opt-in translator permits persistent-only wire codecs explicitly
    let opt_in_limits = ItemCodecLimits {
        allow_persistent_only_wire_components: true,
        ..ItemCodecLimits::default()
    };
    let tr = ItemSemanticTranslator::from_endpoints(
        1,
        fx.lifetime.clone(),
        opt_in_limits,
        fx.handles.clone(),
        CustomComponentRegistry::new(),
    )
    .expect("opt-in translator");

    // Verify minecraft:intangible_projectile encodes as empty NBT compound (0x0a 0x00)
    let mut raw_intangible = RawWire::default();
    raw_intangible
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:arrow"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(
            REGISTRY_DATA_COMPONENT_TYPE,
            "minecraft:intangible_projectile",
        ))
        .u8(10)
        .u8(0);
    let intangible_wire = raw_intangible.into_vec();
    let decoded_intangible = tr
        .decode_inbound_item_stack(&intangible_wire)
        .expect("decode intangible_projectile");
    assert_eq!(
        tr.encode_outbound_item_stack(&decoded_intangible).unwrap(),
        intangible_wire
    );

    // Non-empty NBT compound for intangible_projectile must fail closed
    let mut bad_intangible = RawWire::default();
    bad_intangible
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:arrow"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(
            REGISTRY_DATA_COMPONENT_TYPE,
            "minecraft:intangible_projectile",
        ))
        .u8(10)
        .u8(1)
        .nbt_string_raw("x")
        .u8(1)
        .u8(0);
    assert!(matches!(
        tr.decode_inbound_item_stack(&bad_intangible.into_vec()),
        Err(Error::Invalid(_))
    ));

    // Round-trip all 20 newly added vanilla MC 1.21.1 components (refs + inline variants)
    let new_components: Vec<(&str, DataComponentValue)> = vec![
        (
            "minecraft:map_decorations",
            DataComponentValue::MapDecorations(vec![(
                ItemNbtString::from_utf8("marker").unwrap(),
                ItemNbt::Compound(vec![(
                    ItemNbtString::from_utf8("type").unwrap(),
                    ItemNbt::String(ItemNbtString::from_utf8("minecraft:mansion").unwrap()),
                )]),
            )]),
        ),
        (
            "minecraft:map_post_processing",
            DataComponentValue::MapPostProcessing(MapPostProcessing::Scale),
        ),
        (
            "minecraft:suspicious_stew_effects",
            DataComponentValue::SuspiciousStewEffects(vec![SuspiciousStewEffect {
                effect: fx.local_ref(REGISTRY_MOB_EFFECT, "minecraft:regeneration"),
                duration: 160,
            }]),
        ),
        (
            "minecraft:writable_book_content",
            DataComponentValue::WritableBookContent(WritableBookContent {
                pages: vec![FilterableText {
                    raw: "Page 1".into(),
                    filtered: Some("Page 1".into()),
                }],
            }),
        ),
        (
            "minecraft:written_book_content",
            DataComponentValue::WrittenBookContent(WrittenBookContent {
                title: FilterableText {
                    raw: "Guide".into(),
                    filtered: None,
                },
                author: "Alex".into(),
                generation: 1,
                pages: vec![FilterableComponent {
                    raw: ItemNbt::String(ItemNbtString::from_utf8("Hello").unwrap()),
                    filtered: Some(ItemNbt::String(ItemNbtString::from_utf8("Hello").unwrap())),
                }],
                resolved: true,
            }),
        ),
        (
            "minecraft:trim",
            DataComponentValue::Trim(ArmorTrim {
                material: HolderOrInline::Reference(
                    fx.local_ref(REGISTRY_TRIM_MATERIAL, "minecraft:amethyst"),
                ),
                pattern: HolderOrInline::Inline(InlineTrimPattern {
                    asset_id: Id::parse("minecraft:spire").unwrap(),
                    template_item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
                    description: ItemNbt::String(ItemNbtString::from_utf8("Spire").unwrap()),
                    decal: false,
                }),
                show_in_tooltip: true,
            }),
        ),
        (
            "minecraft:debug_stick_state",
            DataComponentValue::DebugStickState(vec![(
                ItemNbtString::from_utf8("minecraft:stone").unwrap(),
                ItemNbt::String(ItemNbtString::from_utf8("facing").unwrap()),
            )]),
        ),
        (
            "minecraft:instrument",
            DataComponentValue::Instrument(HolderOrInline::Inline(InlineInstrument {
                sound_event: HolderOrInline::Reference(
                    fx.local_ref(REGISTRY_SOUND_EVENT, "minecraft:item.goat_horn.sound.0"),
                ),
                use_duration: 140,
                range_bits: 256.0_f32.to_bits(),
            })),
        ),
        (
            "minecraft:jukebox_playable",
            DataComponentValue::JukeboxPlayable(JukeboxPlayable {
                song: EitherHolder::Direct(HolderOrInline::Inline(InlineJukeboxSong {
                    sound_event: HolderOrInline::Inline(InlineSoundEvent {
                        location: Id::parse("minecraft:music_disc.13").unwrap(),
                        fixed_range_bits: Some(64.0_f32.to_bits()),
                    }),
                    description: ItemNbt::String(ItemNbtString::from_utf8("13").unwrap()),
                    length_in_seconds_bits: 178.0_f32.to_bits(),
                    comparator_output: 1,
                })),
                show_in_tooltip: true,
            }),
        ),
        (
            "minecraft:recipes",
            DataComponentValue::Recipes(vec![
                Id::parse("minecraft:oak_planks").unwrap(),
                Id::parse("create:brass_casing").unwrap(),
            ]),
        ),
        (
            "minecraft:lodestone_tracker",
            DataComponentValue::LodestoneTracker(LodestoneTracker {
                target: Some(GlobalPos {
                    dimension: Id::parse("minecraft:overworld").unwrap(),
                    packed_pos: 0x0123_4567_89ab_cdef_u64 as i64,
                }),
                tracked: true,
            }),
        ),
        (
            "minecraft:firework_explosion",
            DataComponentValue::FireworkExplosion(FireworkExplosion {
                shape: FireworkShape::Star,
                colors: vec![0xff0000, 0x00ff00],
                fade_colors: vec![0x0000ff],
                has_trail: true,
                has_twinkle: false,
            }),
        ),
        (
            "minecraft:fireworks",
            DataComponentValue::Fireworks(Fireworks {
                flight_duration: 2,
                explosions: vec![FireworkExplosion {
                    shape: FireworkShape::Burst,
                    colors: vec![0xffffff],
                    fade_colors: vec![],
                    has_trail: false,
                    has_twinkle: true,
                }],
            }),
        ),
        (
            "minecraft:profile",
            DataComponentValue::Profile(ResolvableProfile {
                name: Some("Steve".into()),
                id: Some([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
                properties: vec![ProfileProperty {
                    name: "textures".into(),
                    value: "e30=".into(),
                    signature: Some("sig".into()),
                }],
            }),
        ),
        (
            "minecraft:note_block_sound",
            DataComponentValue::NoteBlockSound(
                Id::parse("minecraft:entity.creeper.primed").unwrap(),
            ),
        ),
        (
            "minecraft:banner_patterns",
            DataComponentValue::BannerPatterns(vec![
                BannerPatternLayer {
                    pattern: HolderOrInline::Reference(
                        fx.local_ref(REGISTRY_BANNER_PATTERN, "minecraft:creeper"),
                    ),
                    color: DyeColor::Lime,
                },
                BannerPatternLayer {
                    pattern: HolderOrInline::Inline(InlineBannerPattern {
                        asset_id: Id::parse("minecraft:skull").unwrap(),
                        translation_key: "block.minecraft.banner.skull".into(),
                    }),
                    color: DyeColor::Black,
                },
            ]),
        ),
        (
            "minecraft:base_color",
            DataComponentValue::BaseColor(DyeColor::Cyan),
        ),
        (
            "minecraft:bees",
            DataComponentValue::Bees(vec![BeeOccupant {
                entity_data: vec![(
                    ItemNbtString::from_utf8("id").unwrap(),
                    ItemNbt::String(ItemNbtString::from_utf8("minecraft:bee").unwrap()),
                )],
                ticks_in_hive: 120,
                min_ticks_in_hive: 2400,
            }]),
        ),
        (
            "minecraft:lock",
            DataComponentValue::Lock(ItemNbtString::from_utf8("secret-key").unwrap()),
        ),
        (
            "minecraft:container_loot",
            DataComponentValue::ContainerLoot(vec![(
                ItemNbtString::from_utf8("loot_table").unwrap(),
                ItemNbt::String(
                    ItemNbtString::from_utf8("minecraft:chests/simple_dungeon").unwrap(),
                ),
            )]),
        ),
    ];

    let stack = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: new_components
                .into_iter()
                .map(|(cid, value)| DataComponentEntry {
                    component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, cid),
                    value,
                })
                .collect(),
            removed: vec![],
        },
    });
    let wire = tr
        .encode_outbound_item_stack(&stack)
        .expect("encode all 20 new components");
    let decoded = tr
        .decode_inbound_item_stack(&wire)
        .expect("decode all 20 new components");
    assert_eq!(decoded, stack);

    // Also test inline TrimMaterial + Key JukeboxPlayable + ref Instrument
    let stack2 = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![
                DataComponentEntry {
                    component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:trim"),
                    value: DataComponentValue::Trim(ArmorTrim {
                        material: HolderOrInline::Inline(InlineTrimMaterial {
                            asset_name: "gold".into(),
                            ingredient: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
                            item_model_index_bits: 0.6_f32.to_bits(),
                            override_armor_materials: vec![(
                                fx.local_ref(REGISTRY_ARMOR_MATERIAL, "minecraft:diamond"),
                                "gold_darker".into(),
                            )],
                            description: ItemNbt::String(ItemNbtString::from_utf8("Gold").unwrap()),
                        }),
                        pattern: HolderOrInline::Reference(
                            fx.local_ref(REGISTRY_TRIM_PATTERN, "minecraft:ward"),
                        ),
                        show_in_tooltip: false,
                    }),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:jukebox_playable"),
                    value: DataComponentValue::JukeboxPlayable(JukeboxPlayable {
                        song: EitherHolder::Key(Id::parse("minecraft:13").unwrap()),
                        show_in_tooltip: false,
                    }),
                },
                DataComponentEntry {
                    component_type: fx
                        .local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:instrument"),
                    value: DataComponentValue::Instrument(HolderOrInline::Reference(
                        fx.local_ref(REGISTRY_INSTRUMENT, "minecraft:ponder_goat_horn"),
                    )),
                },
            ],
            removed: vec![],
        },
    });
    let w2 = tr.encode_outbound_item_stack(&stack2).unwrap();
    assert_eq!(tr.decode_inbound_item_stack(&w2).unwrap(), stack2);
}

#[test]
fn tool_allows_zero_default_mining_speed_but_rejects_negative_and_zero_rule_speed() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    let zero_default_tool = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:diamond_sword"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:tool"),
                value: DataComponentValue::Tool(ToolProperties {
                    rules: vec![ToolRule {
                        blocks: HolderSet::Direct(vec![
                            fx.local_ref(REGISTRY_BLOCK, "minecraft:stone")
                        ]),
                        speed_bits: Some(4.0_f32.to_bits()),
                        correct_for_drops: Some(true),
                    }],
                    default_mining_speed_bits: 0.0_f32.to_bits(),
                    damage_per_block: 1,
                }),
            }],
            removed: vec![],
        },
    });
    let wire = tr
        .encode_outbound_item_stack(&zero_default_tool)
        .expect("default_mining_speed == 0.0 must encode");
    assert_eq!(
        tr.decode_inbound_item_stack(&wire)
            .expect("default_mining_speed == 0.0 must decode"),
        zero_default_tool
    );

    // Negative default_mining_speed must still fail closed
    let neg_default_tool = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:diamond_sword"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:tool"),
                value: DataComponentValue::Tool(ToolProperties {
                    rules: vec![],
                    default_mining_speed_bits: (-0.5_f32).to_bits(),
                    damage_per_block: 1,
                }),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&neg_default_tool),
        Err(Error::Invalid(_))
    ));

    // Zero rule speed (POSITIVE_FLOAT) must still fail closed
    let zero_rule_tool = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:diamond_sword"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:tool"),
                value: DataComponentValue::Tool(ToolProperties {
                    rules: vec![ToolRule {
                        blocks: HolderSet::Tag(Id::parse("minecraft:mineable/pickaxe").unwrap()),
                        speed_bits: Some(0.0_f32.to_bits()),
                        correct_for_drops: None,
                    }],
                    default_mining_speed_bits: 0.0_f32.to_bits(),
                    damage_per_block: 1,
                }),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&zero_rule_tool),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn custom_component_codec_supports_nested_stacks_nbt_holdersets_and_enforces_shared_budgets() {
    struct CreateToolboxCodec {
        id: Id,
    }
    impl CustomComponentCodec for CreateToolboxCodec {
        fn component_id(&self) -> &Id {
            &self.id
        }
        fn decode_inbound(
            &self,
            reader: &mut ComponentWireReader<'_>,
            ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<CustomComponentValue> {
            let nested = ctx.decode_optional_item_stack(reader)?;
            let tag = ctx.decode_nbt_compound(reader)?;
            let blocks = ctx.decode_holder_set(REGISTRY_BLOCK, reader)?;
            Ok(CustomComponentValue {
                component_id: self.id.clone(),
                local_payload: vec![],
                nested_stacks: vec![nested],
                nbt_payloads: vec![ItemNbt::Compound(tag)],
                holder_sets: vec![blocks],
            })
        }
        fn encode_outbound(
            &self,
            value: &CustomComponentValue,
            writer: &mut ComponentWireWriter,
            ctx: &mut CustomComponentContext<'_, '_>,
        ) -> Result<()> {
            if value.nested_stacks.len() != 1
                || value.nbt_payloads.len() != 1
                || value.holder_sets.len() != 1
            {
                return Err(Error::Invalid("toolbox custom value shape"));
            }
            ctx.encode_optional_item_stack(&value.nested_stacks[0], writer)?;
            let ItemNbt::Compound(entries) = &value.nbt_payloads[0] else {
                return Err(Error::Invalid("toolbox nbt must be compound"));
            };
            ctx.encode_nbt_compound(entries, writer)?;
            ctx.encode_holder_set(REGISTRY_BLOCK, &value.holder_sets[0], writer)
        }
    }

    let fx = PublishedFixture::build(true, &["create:toolbox_data"]);
    let mut reg = CustomComponentRegistry::new();
    reg.register(Box::new(CreateToolboxCodec {
        id: Id::parse("create:toolbox_data").unwrap(),
    }))
    .unwrap();
    let tr = fx.translator(reg.clone());

    let inner = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 4,
        item: fx.local_ref(REGISTRY_ITEM, "create:brass_hand"),
        patch: DataComponentPatch::default(),
    });
    let outer = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "create:toolbox_data"),
                value: DataComponentValue::Custom(CustomComponentValue {
                    component_id: Id::parse("create:toolbox_data").unwrap(),
                    local_payload: vec![],
                    nested_stacks: vec![inner],
                    nbt_payloads: vec![ItemNbt::Compound(vec![(
                        ItemNbtString::from_utf8("slot").unwrap(),
                        ItemNbt::Int(3),
                    )])],
                    holder_sets: vec![HolderSet::Direct(vec![
                        fx.local_ref(REGISTRY_BLOCK, "create:brass_casing")
                    ])],
                }),
            }],
            removed: vec![],
        },
    });

    let wire = tr
        .encode_outbound_item_stack(&outer)
        .expect("encode toolbox");
    let decoded = tr.decode_inbound_item_stack(&wire).expect("decode toolbox");
    assert_eq!(decoded, outer);

    // Custom component nested stack MUST obey shared max_nesting_depth (cannot bypass budget)
    let strict_limits = ItemCodecLimits {
        max_nesting_depth: 1,
        ..ItemCodecLimits::default()
    };
    let strict_tr = ItemSemanticTranslator::from_endpoints(
        1,
        fx.lifetime.clone(),
        strict_limits,
        fx.handles.clone(),
        reg,
    )
    .unwrap();
    assert!(matches!(
        strict_tr.decode_inbound_item_stack(&wire),
        Err(Error::Limit("item nesting depth"))
    ));
}

#[test]
fn translator_is_send_sync_and_rebinds_epochs_with_negative_container_ids() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<CustomComponentRegistry>();
    assert_send_sync::<ItemSemanticTranslator<'_>>();

    let mut fx = PublishedFixture::build(true, &["create:filter_spec"]);
    let mut reg = CustomComponentRegistry::new();
    reg.register(Box::new(CreateFilterSpecCodec::new()))
        .unwrap();
    let tr_v1 = fx.translator(reg);

    // Negative container_id (-1 cursor, -2 player inventory) in ContainerSetSlot & ContainerClick
    let mut raw_cursor = RawWire::default();
    raw_cursor
        .u8((-1_i8) as u8)
        .varint(5)
        .i16(-1)
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(0)
        .varint(0);
    let slot_pkt = tr_v1
        .decode_inbound_container_set_slot(&raw_cursor.into_vec())
        .expect("decode container_id -1");
    assert_eq!(slot_pkt.container_id, -1);

    let click_wire = tr_v1
        .encode_outbound_container_click(&ContainerClick {
            container_id: -2,
            state_id: 7,
            slot_num: 0,
            button_num: 0,
            click_type: ContainerClickType::Pickup,
            changed_slots: vec![],
            carried_item: ItemStack::Empty,
        })
        .expect("encode container_id -2");
    assert_eq!(click_wire[0] as i8, -2);

    // Rotate to epoch 2 / lifetime 2 on the same live ItemEndpointHandles, then rebind translator without rebuilding CustomComponentRegistry
    let next_lifetime = ContentLifetime::baseline(2, "horizon-items-test").unwrap();
    fx.host.rotate_lifetime(next_lifetime.clone());
    let inv2 = SupportedContentInventory::new(
        next_lifetime.clone(),
        ContentTransactionLimits::default(),
        fx.specs.clone(),
    )
    .expect("inv2");
    let consumers2: Vec<Box<dyn ContentPacketPathConsumer>> = fx
        .handles
        .iter()
        .cloned()
        .map(|h| Box::new(h) as Box<dyn ContentPacketPathConsumer>)
        .collect();
    let mut host2 = ContentTransactionHost::new(inv2, consumers2).expect("host2");
    let staged_v2 = host2
        .validate_content(2, &fx.snapshots)
        .expect("validate v2");
    host2.commit_atomically(2, staged_v2).expect("commit v2");

    let stone = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch::default(),
    });
    assert!(tr_v1.encode_outbound_item_stack(&stone).is_err());

    let tr_v2 = tr_v1
        .rebind_epoch(2, next_lifetime.clone())
        .expect("rebind endpoint translator");
    assert_eq!(tr_v2.custom_codecs().len(), 1);
    let wire_v2 = tr_v2
        .encode_outbound_item_stack(&stone)
        .expect("encode on rebound epoch");
    assert_eq!(tr_v2.decode_inbound_item_stack(&wire_v2).unwrap(), stone);

    // Snapshot rebind also preserves registered custom codecs without reconstruction
    let snap2 = host2.active_snapshot().expect("published snapshot 2");
    let tr_snap2 = tr_v2
        .rebind_snapshot(2, next_lifetime, snap2)
        .expect("rebind snapshot");
    assert_eq!(tr_snap2.custom_codecs().len(), 1);
    assert_eq!(tr_snap2.decode_inbound_item_stack(&wire_v2).unwrap(), stone);
}

#[test]
fn shared_nbt_budget_caps_cumulative_strings_across_lore_lines() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    // 3 lore lines of 6,000 bytes each = 18,000 bytes > MAX_NBT_TOTAL_STRING_BYTES (16,384),
    // even though each individual line is under MAX_NBT_STRING_BYTES (8,192).
    let line = ItemNbt::String(ItemNbtString::from_utf8(&"a".repeat(6_000)).unwrap());
    let stack = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:lore"),
                value: DataComponentValue::Lore(vec![line.clone(), line.clone(), line]),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&stack),
        Err(Error::Limit("item NBT string total"))
    ));
}

#[test]
fn non_empty_air_rejected_and_container_set_content_uses_u8_id() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    // Non-empty minecraft:air must fail closed on both inbound decode and outbound encode.
    let mut raw_air = RawWire::default();
    raw_air
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:air"))
        .varint(0)
        .varint(0);
    let air_bytes = raw_air.into_vec();
    assert!(matches!(
        tr.decode_inbound_item_stack(&air_bytes),
        Err(Error::Invalid(
            "non-empty item stack cannot be minecraft:air"
        ))
    ));
    assert!(matches!(
        tr.decode_inbound_non_empty_item_stack(&air_bytes),
        Err(Error::Invalid(
            "non-empty item stack cannot be minecraft:air"
        ))
    ));

    let air_stack = NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:air"),
        patch: DataComponentPatch::default(),
    };
    assert!(matches!(
        tr.encode_outbound_item_stack(&ItemStack::NonEmpty(air_stack.clone())),
        Err(Error::Invalid(
            "non-empty item stack cannot be minecraft:air"
        ))
    ));
    assert!(matches!(
        tr.encode_outbound_non_empty_item_stack(&air_stack),
        Err(Error::Invalid(
            "non-empty item stack cannot be minecraft:air"
        ))
    ));

    // ContainerSetContent uses unsigned u8 container_id (0..=255), so modded IDs >= 128 stay positive.
    let mut raw_content = RawWire::default();
    raw_content.u8(200).varint(3).varint(0).varint(0);
    let content_pkt = tr
        .decode_inbound_container_set_content(&raw_content.into_vec())
        .expect("decode ContainerSetContent with container_id 200");
    assert_eq!(content_pkt.container_id, 200_u8);
}

#[test]
fn utf16_book_limits_trim_duplicate_armor_overrides_and_truncated_nbt_arrays() {
    let fx = PublishedFixture::build(true, &[]);
    let tr = fx.translator(CustomComponentRegistry::new());

    // 1. Written book title: 32 Cyrillic chars (64 UTF-8 bytes) and 32 CJK chars (96 UTF-8 bytes) are valid in MC 1.21.1.
    let cjk_title = "本".repeat(32);
    assert_eq!(cjk_title.len(), 96);
    assert_eq!(cjk_title.encode_utf16().count(), 32);
    let cyrillic_filtered = "К".repeat(32);
    assert_eq!(cyrillic_filtered.len(), 64);
    let valid_written = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(
                    REGISTRY_DATA_COMPONENT_TYPE,
                    "minecraft:written_book_content",
                ),
                value: DataComponentValue::WrittenBookContent(WrittenBookContent {
                    title: FilterableText {
                        raw: cjk_title,
                        filtered: Some(cyrillic_filtered),
                    },
                    author: "Автор".into(),
                    generation: 0,
                    pages: vec![],
                    resolved: true,
                }),
            }],
            removed: vec![],
        },
    });
    let written_wire = tr
        .encode_outbound_item_stack(&valid_written)
        .expect("32 CJK UTF-16 code units title should encode");
    assert_eq!(
        tr.decode_inbound_item_stack(&written_wire).unwrap(),
        valid_written
    );

    // 17 emoji = 34 UTF-16 code units (> 32), even though 68 UTF-8 bytes <= 96: must fail closed.
    let too_many_utf16_emoji = "😀".repeat(17);
    assert_eq!(too_many_utf16_emoji.encode_utf16().count(), 34);
    let bad_written = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(
                    REGISTRY_DATA_COMPONENT_TYPE,
                    "minecraft:written_book_content",
                ),
                value: DataComponentValue::WrittenBookContent(WrittenBookContent {
                    title: FilterableText {
                        raw: too_many_utf16_emoji,
                        filtered: None,
                    },
                    author: "author".into(),
                    generation: 0,
                    pages: vec![],
                    resolved: false,
                }),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&bad_written),
        Err(Error::Limit("item wire string"))
    ));

    // Writable book page: 1,024 Cyrillic chars (2,048 UTF-8 bytes) passes; 1,025 fails closed.
    let valid_page = "Б".repeat(1_024);
    assert_eq!(valid_page.len(), 2_048);
    let valid_writable = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(
                    REGISTRY_DATA_COMPONENT_TYPE,
                    "minecraft:writable_book_content",
                ),
                value: DataComponentValue::WritableBookContent(WritableBookContent {
                    pages: vec![FilterableText {
                        raw: valid_page,
                        filtered: None,
                    }],
                }),
            }],
            removed: vec![],
        },
    });
    let writable_wire = tr
        .encode_outbound_item_stack(&valid_writable)
        .expect("1024 Cyrillic UTF-16 code units page should encode");
    assert_eq!(
        tr.decode_inbound_item_stack(&writable_wire).unwrap(),
        valid_writable
    );

    let oversized_page = "Б".repeat(1_025);
    let bad_writable = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(
                    REGISTRY_DATA_COMPONENT_TYPE,
                    "minecraft:writable_book_content",
                ),
                value: DataComponentValue::WritableBookContent(WritableBookContent {
                    pages: vec![FilterableText {
                        raw: oversized_page,
                        filtered: None,
                    }],
                }),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&bad_writable),
        Err(Error::Limit("item wire string"))
    ));

    // 2. Duplicate override_armor_materials keys in minecraft:trim must fail closed on encode and decode.
    let iron = fx.local_ref(REGISTRY_ARMOR_MATERIAL, "minecraft:diamond");
    let dup_trim = ItemStack::NonEmpty(NonEmptyItemStack {
        count: 1,
        item: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
        patch: DataComponentPatch {
            added: vec![DataComponentEntry {
                component_type: fx.local_ref(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:trim"),
                value: DataComponentValue::Trim(ArmorTrim {
                    material: HolderOrInline::Inline(InlineTrimMaterial {
                        asset_name: "gold".into(),
                        ingredient: fx.local_ref(REGISTRY_ITEM, "minecraft:stone"),
                        item_model_index_bits: 0.6_f32.to_bits(),
                        override_armor_materials: vec![
                            (iron.clone(), "gold_darker".into()),
                            (iron, "gold_alt".into()),
                        ],
                        description: ItemNbt::String(ItemNbtString::from_utf8("Gold").unwrap()),
                    }),
                    pattern: HolderOrInline::Reference(
                        fx.local_ref(REGISTRY_TRIM_PATTERN, "minecraft:spire"),
                    ),
                    show_in_tooltip: true,
                }),
            }],
            removed: vec![],
        },
    });
    assert!(matches!(
        tr.encode_outbound_item_stack(&dup_trim),
        Err(Error::Duplicate(_))
    ));

    let mut raw_dup_trim = RawWire::default();
    raw_dup_trim
        .varint(1)
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .varint(1)
        .varint(0)
        .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:trim"))
        .varint(0) // inline material
        .string("gold")
        .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
        .f32(0.6)
        .varint(2)
        .varint(fx.server_id(REGISTRY_ARMOR_MATERIAL, "minecraft:diamond"))
        .string("gold_darker")
        .varint(fx.server_id(REGISTRY_ARMOR_MATERIAL, "minecraft:diamond"))
        .string("gold_alt")
        .u8(8)
        .nbt_string_raw("Gold")
        .varint(fx.server_id(REGISTRY_TRIM_PATTERN, "minecraft:spire") + 1)
        .bool(true);
    assert!(matches!(
        tr.decode_inbound_item_stack(&raw_dup_trim.into_vec()),
        Err(Error::Duplicate(_))
    ));

    // 3. Truncated NBT ByteArray / List / IntArray / LongArray claiming 4,096 elements fail cleanly with Truncated.
    for (tag_type, extra_byte) in [
        (7_u8, None),
        (9_u8, Some(1_u8)),
        (11_u8, None),
        (12_u8, None),
    ] {
        let mut raw = RawWire::default();
        raw.varint(1)
            .varint(fx.server_id(REGISTRY_ITEM, "minecraft:stone"))
            .varint(1)
            .varint(0)
            .varint(fx.server_id(REGISTRY_DATA_COMPONENT_TYPE, "minecraft:custom_data"))
            .u8(10) // root compound
            .u8(tag_type)
            .nbt_string_raw("arr");
        if let Some(elem_type) = extra_byte {
            raw.u8(elem_type);
        }
        raw.i32(4_000); // claims 4,000 elements with 0 remaining bytes
        assert!(matches!(
            tr.decode_inbound_item_stack(&raw.into_vec()),
            Err(Error::Truncated)
        ));
    }
}
