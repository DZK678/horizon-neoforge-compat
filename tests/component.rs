use horizon_neoforge_compat::{
    codec::{Id, Phase},
    component::{
        Component, Content, NbtSource, TranslatableArg, MAX_COMPONENT_DEPTH, MAX_COMPONENT_NODES,
    },
    setup_failure::{DiagnosticContext, NbtData, NbtString, SetupFailure},
    Error,
};

fn vi(mut n: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (n & 127) as u8;
        n >>= 7;
        out.push(if n == 0 { b } else { b | 128 });
        if n == 0 {
            return out;
        }
    }
}
fn utf(raw: &[u8]) -> Vec<u8> {
    let mut out = (raw.len() as u16).to_be_bytes().to_vec();
    out.extend(raw);
    out
}
fn string(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![8];
    out.extend(utf(raw));
    out
}
fn byte(value: u8) -> Vec<u8> {
    vec![1, value]
}
fn named(name: &[u8], tag: &[u8]) -> Vec<u8> {
    let mut out = vec![tag[0]];
    out.extend(utf(name));
    out.extend(&tag[1..]);
    out
}
fn compound(entries: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![10];
    for (key, tag) in entries {
        out.extend(named(key, tag));
    }
    out.push(0);
    out
}
/// A list tag: element type byte, signed i32 count, then each element's payload
/// (without its own leading type byte, which the element type supplies once).
fn list(element_type: u8, payloads: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![9, element_type];
    out.extend((payloads.len() as i32).to_be_bytes());
    for payload in payloads {
        out.extend(payload);
    }
    out
}
fn body(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = vi(entries.len() as u32);
    for (id, tag) in entries {
        out.extend(vi(id.len() as u32));
        out.extend(id.as_bytes());
        out.extend(tag);
    }
    out
}
fn one(tag: Vec<u8>) -> Vec<u8> {
    body(&[("demo:bad", tag)])
}
fn raw(tag: Vec<u8>) -> NbtData {
    let failure = SetupFailure::decode(&one(tag)).unwrap();
    failure.reasons()[&Id::parse("demo:bad").unwrap()].clone()
}
fn component(tag: Vec<u8>) -> Component {
    let failure = SetupFailure::decode(&one(tag)).unwrap();
    failure
        .component(&Id::parse("demo:bad").unwrap())
        .expect("valid Component")
        .clone()
}

#[test]
fn literal_and_list_roots_decode() {
    match component(string(b"hello")) {
        Component::Literal(text) => assert_eq!(text.modified_utf8(), b"hello"),
        other => panic!("{other:?}"),
    }
    match component(list(8, &[utf(b"a"), utf(b"b")])) {
        Component::Siblings(siblings) => {
            assert_eq!(siblings.len(), 2);
            assert!(matches!(&siblings[0], Component::Literal(t) if t.modified_utf8() == b"a"));
            assert!(matches!(&siblings[1], Component::Literal(t) if t.modified_utf8() == b"b"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn translate_keeps_key_fallback_and_with_arguments() {
    let tag = compound(&[
        (b"translate", string(b"neoforge.network.negotiation.failed")),
        (b"fallback", string(b"fallback text")),
        (b"with", list(8, &[utf(b"one"), utf(b"two")])),
    ]);
    let Component::Object {
        content:
            Content::Translatable {
                key,
                fallback,
                with,
            },
        style,
        extra,
    } = component(tag)
    else {
        panic!("expected translatable");
    };
    assert_eq!(key.modified_utf8(), b"neoforge.network.negotiation.failed");
    assert_eq!(fallback.unwrap().modified_utf8(), b"fallback text");
    assert_eq!(with.len(), 2);
    assert!(matches!(
        &with[0],
        TranslatableArg::Component(Component::Literal(t)) if t.modified_utf8() == b"one"
    ));
    assert!(matches!(
        &with[1],
        TranslatableArg::Component(Component::Literal(t)) if t.modified_utf8() == b"two"
    ));
    assert_eq!(style, Default::default());
    assert!(extra.is_empty());
}

#[test]
fn score_selector_and_keybind_decode() {
    let score = compound(&[(
        b"score",
        compound(&[(b"name", string(b"@p")), (b"objective", string(b"obj"))]),
    )]);
    assert!(matches!(
        component(score),
        Component::Object {
            content: Content::Score { .. },
            ..
        }
    ));
    // A score without its objective is structurally incomplete.
    let missing = compound(&[(b"score", compound(&[(b"name", string(b"@p"))]))]);
    assert!(matches!(
        Component::decode(&raw(missing)),
        Err(Error::Missing(_))
    ));

    let selector = compound(&[
        (b"selector", string(b"@e[type=pig]")),
        (b"separator", string(b", ")),
    ]);
    match component(selector) {
        Component::Object {
            content: Content::Selector { pattern, separator },
            ..
        } => {
            assert_eq!(pattern.modified_utf8(), b"@e[type=pig]");
            assert!(matches!(separator.as_deref(), Some(Component::Literal(_))));
        }
        other => panic!("{other:?}"),
    }

    let keybind = compound(&[(b"keybind", string(b"key.jump"))]);
    assert!(matches!(
        component(keybind),
        Component::Object {
            content: Content::Keybind { .. },
            ..
        }
    ));
}

#[test]
fn nbt_content_requires_exactly_one_source() {
    let block = compound(&[
        (b"nbt", string(b"Items[0]")),
        (b"interpret", byte(1)),
        (b"block", string(b"0 64 0")),
    ]);
    match component(block) {
        Component::Object {
            content:
                Content::Nbt {
                    path,
                    interpret,
                    source,
                    ..
                },
            ..
        } => {
            assert_eq!(path.modified_utf8(), b"Items[0]");
            assert!(interpret);
            assert!(matches!(source, NbtSource::Block(_)));
        }
        other => panic!("{other:?}"),
    }

    let none = compound(&[(b"nbt", string(b"x"))]);
    assert!(matches!(
        Component::decode(&raw(none)),
        Err(Error::Invalid("component nbt source"))
    ));
    let many = compound(&[
        (b"nbt", string(b"x")),
        (b"block", string(b"0 0 0")),
        (b"storage", string(b"demo:store")),
    ]);
    assert!(matches!(
        Component::decode(&raw(many)),
        Err(Error::Invalid("component nbt source ambiguity"))
    ));
}

#[test]
fn recognized_style_is_typed_and_events_stay_opaque() {
    let tag = compound(&[
        (b"text", string(b"hi")),
        (b"color", string(b"#aabbcc")),
        (b"font", string(b"minecraft:default")),
        (b"bold", byte(1)),
        (b"italic", byte(0)),
        (b"insertion", string(b"ins")),
        (
            b"clickEvent",
            compound(&[
                (b"action", string(b"open_url")),
                (b"value", string(b"https://invalid.test/")),
            ]),
        ),
    ]);
    let Component::Object { style, .. } = component(tag) else {
        panic!("expected object");
    };
    assert_eq!(style.color.unwrap().modified_utf8(), b"#aabbcc");
    assert_eq!(style.font.unwrap().modified_utf8(), b"minecraft:default");
    assert_eq!(style.bold, Some(true));
    assert_eq!(style.italic, Some(false));
    assert_eq!(style.insertion.unwrap().modified_utf8(), b"ins");
    // The click event is preserved verbatim and never interpreted as an action.
    assert_eq!(style.opaque.len(), 1);
    assert!(matches!(style.opaque[0].1, NbtData::Compound(_)));
}

#[test]
fn extra_siblings_decode_recursively() {
    let tag = compound(&[
        (b"text", string(b"a")),
        (b"extra", list(8, &[utf(b"b"), utf(b"c")])),
    ]);
    let Component::Object { extra, .. } = component(tag) else {
        panic!("expected object");
    };
    assert_eq!(extra.len(), 2);
}

#[test]
fn ambiguous_or_absent_content_is_rejected() {
    let both = compound(&[(b"text", string(b"x")), (b"translate", string(b"y"))]);
    assert!(matches!(
        Component::decode(&raw(both)),
        Err(Error::Invalid("component content ambiguity"))
    ));
    // No content key: an empty or style-only compound is valid NBT data but not a
    // Component. Raw NBT is still retained by the failure decoder.
    for tag in [compound(&[]), compound(&[(b"bold", byte(1))])] {
        let failure = SetupFailure::decode(&one(tag)).unwrap();
        let id = Id::parse("demo:bad").unwrap();
        assert!(failure.component(&id).is_none());
        assert!(failure.reasons().contains_key(&id));
        assert!(failure.components().is_empty());
    }
}

#[test]
fn wrong_field_types_are_rejected() {
    // "text" must be a string, not an int.
    let bad_text = compound(&[(b"text", vec![3, 0, 0, 0, 1])]);
    assert!(matches!(
        Component::decode(&raw(bad_text)),
        Err(Error::Invalid("component string"))
    ));
    // A boolean style field must be a byte 0/1.
    let bad_bool = compound(&[(b"text", string(b"x")), (b"bold", string(b"yes"))]);
    assert!(matches!(
        Component::decode(&raw(bad_bool)),
        Err(Error::Invalid("component boolean"))
    ));
    // A bare integer root is not a component. This is checked directly because
    // the failure-envelope validator already rejects a non-string/list/compound
    // root before Component semantics are attempted.
    assert!(matches!(
        Component::decode(&NbtData::Int(1)),
        Err(Error::Invalid("component root kind"))
    ));
}

#[test]
fn nested_list_values_are_bounded() {
    let leaf = NbtData::String(match raw(string(b"leaf")) {
        NbtData::String(s) => s,
        _ => unreachable!(),
    });
    let mut node = leaf.clone();
    for _ in 0..(MAX_COMPONENT_DEPTH + 1) {
        node = NbtData::List {
            element_type: 9,
            values: vec![node],
        };
    }
    assert!(matches!(
        Component::decode(&node),
        Err(Error::Limit("component depth"))
    ));

    let flat = NbtData::List {
        element_type: 8,
        values: (0..MAX_COMPONENT_NODES).map(|_| leaf.clone()).collect(),
    };
    assert!(matches!(
        Component::decode(&flat),
        Err(Error::Limit("component nodes"))
    ));
}

#[test]
fn failure_context_is_configuration_failure_channel() {
    let failure = SetupFailure::decode(&one(string(b"bad"))).unwrap();
    assert_eq!(failure.context().phase(), Phase::Configuration);
    assert_eq!(
        failure.context().channel().as_str(),
        "neoforge:modded_network_setup_failed"
    );
    let explicit = DiagnosticContext::failure(Id::parse("version").unwrap());
    assert_eq!(explicit.channel().as_str(), "minecraft:version");
}

#[test]
fn empty_root_and_extra_lists_are_rejected() {
    let empty_root = NbtData::List {
        element_type: 0,
        values: Vec::new(),
    };
    assert!(matches!(
        Component::decode(&empty_root),
        Err(Error::Invalid("component empty list"))
    ));
    let empty_extra = compound(&[(b"text", string(b"hi")), (b"extra", list(0, &[]))]);
    assert!(matches!(
        Component::decode(&raw(empty_extra)),
        Err(Error::Invalid("component empty list"))
    ));
}

#[test]
fn nbtops_heterogeneous_list_wrapper_unwraps() {
    let wrapped_string = compound(&[(b"", string(b"foo"))]);
    let styled = compound(&[(b"text", string(b"bar")), (b"bold", byte(1))]);
    let heterogeneous = list(10, &[wrapped_string[1..].to_vec(), styled[1..].to_vec()]);
    let Component::Siblings(items) = component(heterogeneous) else {
        panic!("expected siblings");
    };
    assert_eq!(items.len(), 2);
    assert!(matches!(&items[0], Component::Literal(s) if s.modified_utf8() == b"foo"));
    assert!(matches!(
        &items[1],
        Component::Object {
            content: Content::Text(s),
            style,
            ..
        } if s.modified_utf8() == b"bar" && style.bold == Some(true)
    ));

    let extra_hetero = compound(&[
        (b"text", string(b"a")),
        (
            b"extra",
            list(
                10,
                &[
                    compound(&[(b"", string(b"b"))])[1..].to_vec(),
                    compound(&[(b"text", string(b"c")), (b"bold", byte(1))])[1..].to_vec(),
                ],
            ),
        ),
    ]);
    let Component::Object { extra, .. } = component(extra_hetero) else {
        panic!("expected object");
    };
    assert_eq!(extra.len(), 2);
    assert!(matches!(&extra[0], Component::Literal(s) if s.modified_utf8() == b"b"));
    assert!(matches!(
        &extra[1],
        Component::Object {
            content: Content::Text(s),
            style,
            ..
        } if s.modified_utf8() == b"c" && style.bold == Some(true)
    ));

    let root_wrapper = compound(&[(b"", string(b"foo"))]);
    assert!(matches!(
        Component::decode(&raw(root_wrapper)),
        Err(Error::Invalid("component without content"))
    ));

    let double_wrapped = list(
        10,
        &[compound(&[(b"", compound(&[(b"", string(b"foo"))]))])[1..].to_vec()],
    );
    assert!(matches!(
        Component::decode(&raw(double_wrapped)),
        Err(Error::Invalid("component without content"))
    ));
}

#[test]
fn translatable_with_accepts_primitives_and_empty_list() {
    let int_tag = |v: i32| {
        let mut out = vec![3];
        out.extend(v.to_be_bytes());
        out
    };
    let long_tag = |v: i64| {
        let mut out = vec![4];
        out.extend(v.to_be_bytes());
        out
    };
    let double_tag = |v: f64| {
        let mut out = vec![6];
        out.extend(v.to_be_bytes());
        out
    };
    let mixed = list(
        10,
        &[
            compound(&[(b"", byte(1))])[1..].to_vec(),
            compound(&[(b"", int_tag(42))])[1..].to_vec(),
            compound(&[(b"", long_tag(-7))])[1..].to_vec(),
            compound(&[(b"", double_tag(3.5))])[1..].to_vec(),
            compound(&[(b"", string(b"ok"))])[1..].to_vec(),
        ],
    );
    let tag = compound(&[(b"translate", string(b"demo.key")), (b"with", mixed)]);
    let Component::Object {
        content: Content::Translatable { with, .. },
        ..
    } = component(tag)
    else {
        panic!("expected translatable");
    };
    assert_eq!(with.len(), 5);
    assert_eq!(with[0], TranslatableArg::Byte(1));
    assert_eq!(with[1], TranslatableArg::Int(42));
    assert_eq!(with[2], TranslatableArg::Long(-7));
    assert_eq!(with[3], TranslatableArg::DoubleBits(3.5f64.to_bits()));
    assert!(matches!(
        &with[4],
        TranslatableArg::Component(Component::Literal(s)) if s.modified_utf8() == b"ok"
    ));

    let empty_with = compound(&[
        (b"translate", string(b"demo.empty")),
        (b"with", list(0, &[])),
    ]);
    let Component::Object {
        content: Content::Translatable { with, .. },
        ..
    } = component(empty_with)
    else {
        panic!("expected translatable");
    };
    assert!(with.is_empty());
}

#[test]
fn typed_discriminator_and_nbt_source_are_validated() {
    let typed = compound(&[(b"type", string(b"text")), (b"text", string(b"hello"))]);
    let Component::Object {
        content: Content::Text(s),
        style,
        ..
    } = component(typed)
    else {
        panic!("expected text");
    };
    assert_eq!(s.modified_utf8(), b"hello");
    assert!(style.opaque.is_empty());

    let mismatch = compound(&[(b"type", string(b"score")), (b"text", string(b"hello"))]);
    assert!(matches!(
        Component::decode(&raw(mismatch)),
        Err(Error::Invalid("component type mismatch"))
    ));

    let bad_type = compound(&[(b"type", byte(1)), (b"text", string(b"hello"))]);
    assert!(matches!(
        Component::decode(&raw(bad_type)),
        Err(Error::Invalid("component string"))
    ));

    let nbt_ok = compound(&[
        (b"type", string(b"nbt")),
        (b"source", string(b"block")),
        (b"nbt", string(b"Items[0]")),
        (b"block", string(b"0 64 0")),
    ]);
    let Component::Object {
        content: Content::Nbt { source, .. },
        style,
        ..
    } = component(nbt_ok)
    else {
        panic!("expected nbt");
    };
    assert!(matches!(source, NbtSource::Block(_)));
    assert!(style.opaque.is_empty());

    let nbt_mismatch = compound(&[
        (b"nbt", string(b"Items[0]")),
        (b"source", string(b"entity")),
        (b"block", string(b"0 64 0")),
    ]);
    assert!(matches!(
        Component::decode(&raw(nbt_mismatch)),
        Err(Error::Invalid("component nbt source mismatch"))
    ));

    let translatable_typed = compound(&[
        (b"type", string(b"translatable")),
        (b"translate", string(b"demo.key")),
    ]);
    let Component::Object {
        content: Content::Translatable { key, .. },
        style,
        ..
    } = component(translatable_typed)
    else {
        panic!("expected translatable");
    };
    assert_eq!(key.modified_utf8(), b"demo.key");
    assert!(style.opaque.is_empty());

    let translatable_bad_type = compound(&[
        (b"type", string(b"translate")),
        (b"translate", string(b"demo.key")),
    ]);
    assert!(matches!(
        Component::decode(&raw(translatable_bad_type)),
        Err(Error::Invalid("component type mismatch"))
    ));
}

#[test]
fn direct_api_rejects_duplicate_keys_and_unknown_score_fields() {
    let nbt_str = |b: &[u8]| -> NbtString {
        match raw(string(b)) {
            NbtData::String(s) => s,
            _ => unreachable!(),
        }
    };
    let dup = NbtData::Compound(vec![
        (nbt_str(b"text"), NbtData::String(nbt_str(b"a"))),
        (nbt_str(b"text"), NbtData::String(nbt_str(b"b"))),
    ]);
    assert!(matches!(
        Component::decode(&dup),
        Err(Error::Invalid("duplicate component key"))
    ));

    let bad_score = compound(&[(
        b"score",
        compound(&[
            (b"name", string(b"@p")),
            (b"objective", string(b"obj")),
            (b"extra_field", string(b"x")),
        ]),
    )]);
    assert!(matches!(
        Component::decode(&raw(bad_score)),
        Err(Error::Invalid("component score field"))
    ));
}

#[test]
fn executed_java_component_vectors_populate_components() {
    fn hex(s: &str) -> Vec<u8> {
        s.as_bytes()
            .chunks_exact(2)
            .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 16).unwrap())
            .collect()
    }
    let empty = SetupFailure::decode(&hex("00")).unwrap();
    assert!(empty.components().is_empty());

    let demo = Id::parse("demo:bad").unwrap();
    for encoded in [
        "010864656d6f3a626164080003626164",
        "010864656d6f3a6261640a08000474657874000362616400",
        "010864656d6f3a62616409080000000200036f6e65000374776f",
        "010864656d6f3a626164080002c080",
        "010864656d6f3a626164080003eda080",
    ] {
        let failure = SetupFailure::decode(&hex(encoded)).unwrap();
        assert!(
            failure.component(&demo).is_some(),
            "missing component for {encoded}"
        );
    }
}
