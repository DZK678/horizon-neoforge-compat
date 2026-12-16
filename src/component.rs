//! Bounded, non-rendering **Component semantics** decoded from the already-bounded
//! setup-failure NBT. This is a strict local subset of MC 1.21.1's typed
//! `ComponentSerialization` NBT grammar. Decoding NEVER renders text, executes
//! click/hover events, resolves selectors or NBT paths, fetches URLs or
//! interpolates into markup/logs. Fields this subset does not certify (notably
//! `clickEvent`/`hoverEvent` and any unrecognized key) are preserved as bounded,
//! opaque NBT and are never interpreted. Raw strings keep their exact Java
//! modified-UTF-8 bytes and UTF-16 units ([`NbtString`]); callers MUST apply
//! their own escaping before any display.
use crate::{
    setup_failure::{NbtData, NbtString},
    Error, Result,
};
use std::collections::BTreeSet;

/// Local recursion bound for the decoded Component tree; the root counts as one.
pub const MAX_COMPONENT_DEPTH: usize = 64;
/// Local node bound for one decoded Component tree, counting every component.
pub const MAX_COMPONENT_NODES: usize = 8_192;

/// The six legacy content keys. Exactly one must be present in a content
/// compound; zero or multiple is ambiguous and rejected.
const CONTENT_KEYS: [&str; 6] = ["text", "translate", "score", "selector", "keybind", "nbt"];

/// A structurally decoded Component. Content variants are the MC 1.21.1
/// `ComponentSerialization` shapes; unknown/uncertified style data is retained
/// opaquely, never executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Component {
    /// A bare string (a literal text component with an empty style).
    Literal(NbtString),
    /// A top-level list: sibling components, not a content variant.
    Siblings(Vec<Component>),
    /// A content compound with its style and `extra` siblings.
    Object {
        content: Content,
        style: Box<Style>,
        extra: Vec<Component>,
    },
}

/// An argument in a `translatable` component's `with` list.
/// MC 1.21.1 `TranslatableContents.ARG_CODEC` permits primitive numbers/booleans
/// as well as nested Components.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslatableArg {
    Component(Component),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    FloatBits(u32),
    DoubleBits(u64),
}

/// The single recognized content variant of a compound component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// `{"text": <string>}`
    Text(NbtString),
    /// `{"translate": <key>, "fallback"?, "with"?}`
    Translatable {
        key: NbtString,
        fallback: Option<NbtString>,
        with: Vec<TranslatableArg>,
    },
    /// `{"score": {"name": <string>, "objective": <string>}}`
    Score {
        name: NbtString,
        objective: NbtString,
    },
    /// `{"selector": <pattern>, "separator"?}`
    Selector {
        pattern: NbtString,
        separator: Option<Box<Component>>,
    },
    /// `{"keybind": <key>}`
    Keybind { key: NbtString },
    /// `{"nbt": <path>, "interpret"?, "separator"?, "block"|"entity"|"storage"}`
    Nbt {
        path: NbtString,
        interpret: bool,
        separator: Option<Box<Component>>,
        source: NbtSource,
    },
}

/// The single data source of an NBT content component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NbtSource {
    Block(NbtString),
    Entity(NbtString),
    Storage(NbtString),
}

/// Recognized style fields plus uncertified-but-preserved opaque entries. A decode
/// only validates the shape/type of recognized keys; `opaque` is never executed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    pub color: Option<NbtString>,
    pub font: Option<NbtString>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
    pub insertion: Option<NbtString>,
    /// Entries not in the recognized style set, including click/hover events.
    /// Preserved for forensics as bounded NBT; never interpreted or executed.
    pub opaque: Vec<(NbtString, NbtData)>,
}

impl Component {
    /// Decode one reason value into Component semantics. Rejects structurally
    /// invalid or ambiguous shapes and enforces local depth/node bounds. This is
    /// NOT full Java Component parity: it does not validate style/event internals.
    pub fn decode(value: &NbtData) -> Result<Self> {
        let mut budget = Budget::default();
        Self::decode_with(value, 1, &mut budget)
    }

    fn decode_with(value: &NbtData, depth: usize, budget: &mut Budget) -> Result<Self> {
        if depth > MAX_COMPONENT_DEPTH {
            return Err(Error::Limit("component depth"));
        }
        budget.node()?;
        match value {
            NbtData::String(text) => Ok(Component::Literal(text.clone())),
            NbtData::List {
                element_type,
                values,
            } => {
                if values.is_empty() {
                    return Err(Error::Invalid("component empty list"));
                }
                let mut siblings = Vec::new();
                for value in values {
                    let (inner, inner_depth) =
                        unwrap_list_element(*element_type, value, depth + 1, budget)?;
                    siblings.push(Self::decode_with(inner, inner_depth, budget)?);
                }
                Ok(Component::Siblings(siblings))
            }
            NbtData::Compound(entries) => Self::object(entries, depth, budget),
            _ => Err(Error::Invalid("component root kind")),
        }
    }

    fn object(entries: &[(NbtString, NbtData)], depth: usize, budget: &mut Budget) -> Result<Self> {
        let mut seen_keys = BTreeSet::new();
        let mut content_name: Option<&'static str> = None;
        for (key, _) in entries {
            if !seen_keys.insert(key.utf16()) {
                return Err(Error::Invalid("duplicate component key"));
            }
            for name in CONTENT_KEYS {
                if key_is(key, name) {
                    if content_name.is_some() {
                        return Err(Error::Invalid("component content ambiguity"));
                    }
                    content_name = Some(name);
                }
            }
        }
        let Some(content_name) = content_name else {
            return Err(Error::Invalid("component without content"));
        };
        if let Some(kind) = find_opt(entries, "type") {
            if !key_is(string(kind)?, expected_type_name(content_name)) {
                return Err(Error::Invalid("component type mismatch"));
            }
        }
        let consumed = consumed_keys(content_name);
        // The content fields live beside the style/extra fields on the same
        // compound, so decode content once from the whole entry slice.
        let content = Content::decode(content_name, entries, depth, budget)?;
        let mut style = Style::default();
        let mut extra = Vec::new();
        for (key, value) in entries {
            if consumed.iter().any(|name| key_is(key, name)) {
                continue;
            }
            if key_is(key, "extra") {
                extra = decode_children(value, depth, budget)?;
            } else {
                style.field(key, value)?;
            }
        }
        Ok(Component::Object {
            content,
            style: Box::new(style),
            extra,
        })
    }
}

impl Content {
    fn decode(
        name: &'static str,
        entries: &[(NbtString, NbtData)],
        depth: usize,
        budget: &mut Budget,
    ) -> Result<Self> {
        match name {
            "text" => Ok(Content::Text(string(find(entries, "text")?)?.clone())),
            "translate" => {
                let key = string(find(entries, "translate")?)?.clone();
                let fallback = match find_opt(entries, "fallback") {
                    Some(value) => Some(string(value)?.clone()),
                    None => None,
                };
                let with = match find_opt(entries, "with") {
                    Some(value) => decode_translatable_args(value, depth, budget)?,
                    None => Vec::new(),
                };
                Ok(Content::Translatable {
                    key,
                    fallback,
                    with,
                })
            }
            "score" => {
                let NbtData::Compound(score) = find(entries, "score")? else {
                    return Err(Error::Invalid("component score object"));
                };
                let mut seen = BTreeSet::new();
                for (key, _) in score {
                    if !seen.insert(key.utf16()) {
                        return Err(Error::Invalid("duplicate component key"));
                    }
                    if !key_is(key, "name") && !key_is(key, "objective") {
                        return Err(Error::Invalid("component score field"));
                    }
                }
                Ok(Content::Score {
                    name: string(find(score, "name")?)?.clone(),
                    objective: string(find(score, "objective")?)?.clone(),
                })
            }
            "selector" => {
                let pattern = string(find(entries, "selector")?)?.clone();
                let separator = decode_separator(entries, depth, budget)?;
                Ok(Content::Selector { pattern, separator })
            }
            "keybind" => Ok(Content::Keybind {
                key: string(find(entries, "keybind")?)?.clone(),
            }),
            "nbt" => {
                let path = string(find(entries, "nbt")?)?.clone();
                let interpret = match find_opt(entries, "interpret") {
                    Some(value) => boolean(value)?,
                    None => false,
                };
                let separator = decode_separator(entries, depth, budget)?;
                let mut source: Option<(&'static str, NbtSource)> = None;
                for (key, build) in [
                    ("block", NbtSource::Block as fn(NbtString) -> NbtSource),
                    ("entity", NbtSource::Entity),
                    ("storage", NbtSource::Storage),
                ] {
                    if let Some(value) = find_opt(entries, key) {
                        if source.is_some() {
                            return Err(Error::Invalid("component nbt source ambiguity"));
                        }
                        source = Some((key, build(string(value)?.clone())));
                    }
                }
                let Some((source_key, source)) = source else {
                    return Err(Error::Invalid("component nbt source"));
                };
                if let Some(declared_source) = find_opt(entries, "source") {
                    if !key_is(string(declared_source)?, source_key) {
                        return Err(Error::Invalid("component nbt source mismatch"));
                    }
                }
                Ok(Content::Nbt {
                    path,
                    interpret,
                    separator,
                    source,
                })
            }
            _ => Err(Error::Invalid("component content kind")),
        }
    }
}

impl Style {
    fn field(&mut self, key: &NbtString, value: &NbtData) -> Result<()> {
        if key_is(key, "color") {
            self.color = Some(string(value)?.clone());
        } else if key_is(key, "font") {
            self.font = Some(string(value)?.clone());
        } else if key_is(key, "bold") {
            self.bold = Some(boolean(value)?);
        } else if key_is(key, "italic") {
            self.italic = Some(boolean(value)?);
        } else if key_is(key, "underlined") {
            self.underlined = Some(boolean(value)?);
        } else if key_is(key, "strikethrough") {
            self.strikethrough = Some(boolean(value)?);
        } else if key_is(key, "obfuscated") {
            self.obfuscated = Some(boolean(value)?);
        } else if key_is(key, "insertion") {
            self.insertion = Some(string(value)?.clone());
        } else {
            // Uncertified (e.g. clickEvent/hoverEvent): bounded, opaque, never run.
            self.opaque.push((key.clone(), value.clone()));
        }
        Ok(())
    }
}

/// A `separator` is documented as a single component, not a list.
fn decode_separator(
    entries: &[(NbtString, NbtData)],
    depth: usize,
    budget: &mut Budget,
) -> Result<Option<Box<Component>>> {
    match find_opt(entries, "separator") {
        Some(value) => Ok(Some(Box::new(Component::decode_with(
            value,
            depth + 1,
            budget,
        )?))),
        None => Ok(None),
    }
}

/// Decode a non-empty `extra` list of child components.
fn decode_children(value: &NbtData, depth: usize, budget: &mut Budget) -> Result<Vec<Component>> {
    let NbtData::List {
        element_type,
        values,
    } = value
    else {
        return Err(Error::Invalid("component child list"));
    };
    if values.is_empty() {
        return Err(Error::Invalid("component empty list"));
    }
    let mut children = Vec::new();
    for value in values {
        let (inner, inner_depth) = unwrap_list_element(*element_type, value, depth + 1, budget)?;
        children.push(Component::decode_with(inner, inner_depth, budget)?);
    }
    Ok(children)
}

/// Decode a `translatable` `with` list; may be empty and may mix primitives
/// (booleans/numbers) with nested Components.
fn decode_translatable_args(
    value: &NbtData,
    depth: usize,
    budget: &mut Budget,
) -> Result<Vec<TranslatableArg>> {
    let NbtData::List {
        element_type,
        values,
    } = value
    else {
        return Err(Error::Invalid("component child list"));
    };
    let mut args = Vec::new();
    for value in values {
        let (inner, inner_depth) = unwrap_list_element(*element_type, value, depth + 1, budget)?;
        args.push(decode_translatable_arg(inner, inner_depth, budget)?);
    }
    Ok(args)
}

fn decode_translatable_arg(
    value: &NbtData,
    depth: usize,
    budget: &mut Budget,
) -> Result<TranslatableArg> {
    if depth > MAX_COMPONENT_DEPTH {
        return Err(Error::Limit("component depth"));
    }
    match value {
        NbtData::Byte(v) => {
            budget.node()?;
            Ok(TranslatableArg::Byte(*v))
        }
        NbtData::Short(v) => {
            budget.node()?;
            Ok(TranslatableArg::Short(*v))
        }
        NbtData::Int(v) => {
            budget.node()?;
            Ok(TranslatableArg::Int(*v))
        }
        NbtData::Long(v) => {
            budget.node()?;
            Ok(TranslatableArg::Long(*v))
        }
        NbtData::FloatBits(v) => {
            budget.node()?;
            Ok(TranslatableArg::FloatBits(*v))
        }
        NbtData::DoubleBits(v) => {
            budget.node()?;
            Ok(TranslatableArg::DoubleBits(*v))
        }
        _ => Ok(TranslatableArg::Component(Component::decode_with(
            value, depth, budget,
        )?)),
    }
}

/// Unwrap one layer of `NbtOps` heterogeneous-list compound wrapping (`{"": <value>}`)
/// for elements inside a `TAG_List` of `TAG_Compound` (`element_type == 10`).
fn unwrap_list_element<'a>(
    element_type: u8,
    value: &'a NbtData,
    depth: usize,
    budget: &mut Budget,
) -> Result<(&'a NbtData, usize)> {
    if element_type == 10 {
        if let NbtData::Compound(entries) = value {
            if is_nbt_ops_wrapper(entries) {
                if depth > MAX_COMPONENT_DEPTH {
                    return Err(Error::Limit("component depth"));
                }
                budget.node()?;
                return Ok((&entries[0].1, depth + 1));
            }
        }
    }
    Ok((value, depth))
}

fn is_nbt_ops_wrapper(entries: &[(NbtString, NbtData)]) -> bool {
    entries.len() == 1 && entries[0].0.modified_utf8().is_empty()
}

fn expected_type_name(content_name: &'static str) -> &'static str {
    match content_name {
        "translate" => "translatable",
        other => other,
    }
}

/// The keys consumed by each content variant; everything else on a compound is
/// either `extra` or a style/opaque field.
fn consumed_keys(name: &str) -> &'static [&'static str] {
    match name {
        "text" => &["type", "text"],
        "translate" => &["type", "translate", "fallback", "with"],
        "score" => &["type", "score"],
        "selector" => &["type", "selector", "separator"],
        "keybind" => &["type", "keybind"],
        "nbt" => &[
            "type",
            "nbt",
            "interpret",
            "separator",
            "source",
            "block",
            "entity",
            "storage",
        ],
        _ => &[],
    }
}

fn find<'a>(entries: &'a [(NbtString, NbtData)], name: &str) -> Result<&'a NbtData> {
    find_opt(entries, name).ok_or(Error::Missing(format!("component {name}")))
}
fn find_opt<'a>(entries: &'a [(NbtString, NbtData)], name: &str) -> Option<&'a NbtData> {
    entries
        .iter()
        .find(|(key, _)| key_is(key, name))
        .map(|(_, value)| value)
}
fn key_is(key: &NbtString, name: &str) -> bool {
    // Recognized keys are ASCII, so their modified-UTF-8 bytes equal ASCII bytes.
    key.modified_utf8() == name.as_bytes()
}
fn string(value: &NbtData) -> Result<&NbtString> {
    match value {
        NbtData::String(text) => Ok(text),
        _ => Err(Error::Invalid("component string")),
    }
}
fn boolean(value: &NbtData) -> Result<bool> {
    match value {
        NbtData::Byte(0) => Ok(false),
        NbtData::Byte(1) => Ok(true),
        _ => Err(Error::Invalid("component boolean")),
    }
}

#[derive(Default)]
struct Budget {
    nodes: usize,
}
impl Budget {
    fn node(&mut self) -> Result<()> {
        self.nodes = self
            .nodes
            .checked_add(1)
            .filter(|n| *n <= MAX_COMPONENT_NODES)
            .ok_or(Error::Limit("component nodes"))?;
        Ok(())
    }
}
