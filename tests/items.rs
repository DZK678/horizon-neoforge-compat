use horizon_neoforge_compat::{
    codec::Id,
    content_transaction::{
        AliasPolicy, ContentDomain, ContentEntrySpec, ContentLifetime, ContentPacketPathConsumer,
        ContentTransactionHost, ContentTransactionLimits, PacketDirection, PacketPath,
        PublishedRegistryTable, SupportedContentInventory, SupportedRegistrySpec,
    },
    items::{
        AdventureModePredicate, AttributeModifierEntry, AttributeOperation, BlockPredicate,
        ComponentWireReader, ComponentWireWriter, ContainerClick, ContainerClickType,
        ContainerSetContent, CustomComponentCodec, CustomComponentRegistry, CustomComponentValue,
        DataComponentEntry, DataComponentPatch, DataComponentValue, EnchantmentMap,
        EquipmentSlotGroup, FoodProperties, HolderSet, ItemAttributeModifiers, ItemCodecLimits,
        ItemEndpointHandle, ItemNbt, ItemNbtString, ItemRarity, ItemRegistryLookup,
        ItemSemanticTranslator, ItemStack, LocalRegistryRef, MobEffectDetails, MobEffectInstance,
        NonEmptyItemStack, PossibleEffect, PotionContents, SetCreativeModeSlot,
        StatePropertyMatcher, ToolProperties, ToolRule, BUILTIN_DATA_COMPONENTS,
        REGISTRY_ATTRIBUTE, REGISTRY_BLOCK, REGISTRY_DATA_COMPONENT_TYPE, REGISTRY_ENCHANTMENT,
        REGISTRY_ITEM, REGISTRY_MOB_EFFECT, REGISTRY_POTION,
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
}

impl PublishedFixture {
    fn build(include_secondary: bool, extra_components: &[&'static str]) -> Self {
        let lifetime = ContentLifetime::baseline(1, "horizon-items-test").expect("lifetime");

        let items: &[(&'static str, u32, i32)] = &[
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
        }

        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            specs,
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
        lookup: &dyn ItemRegistryLookup,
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
        Ok(CustomComponentValue {
            component_id: self.id.clone(),
            local_payload: payload,
        })
    }

    fn encode_outbound(
        &self,
        value: &CustomComponentValue,
        writer: &mut ComponentWireWriter,
        lookup: &dyn ItemRegistryLookup,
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
                    "minecraft:intangible_projectile",
                ),
                value: DataComponentValue::IntangibleProjectile,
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
            _: &dyn ItemRegistryLookup,
        ) -> Result<CustomComponentValue> {
            unreachable!()
        }
        fn encode_outbound(
            &self,
            _: &CustomComponentValue,
            _: &mut ComponentWireWriter,
            _: &dyn ItemRegistryLookup,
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
        fn revoke_epoch(&mut self, _epoch: u64) {
            self.staged = false;
        }
        fn active_epoch(&self) -> Option<u64> {
            None
        }
        fn has_staged(&self) -> bool {
            self.staged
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
