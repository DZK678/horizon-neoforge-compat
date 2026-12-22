//! Host-owned supported content inventory and transactional both-way semantic
//! publication across host packet paths (`GOAL.md` step 19, `content-transaction`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! This module defines:
//! - [`ContentLifetime`] and [`ContentInventoryState`] (`Unavailable` vs `Known`):
//!   there is no default, empty-by-accident, or pass-through host inventory.
//! - [`SupportedContentInventory`], [`SupportedRegistrySpec`], [`ContentEntrySpec`],
//!   [`ContentDomain`], [`PacketDirection`], [`PacketPath`], [`ContentDependency`],
//!   and [`AliasPolicy`]: every claimed registry and entry must declare verified
//!   **both-way** (`Inbound` and `Outbound`) semantic support. Read-only inbound
//!   decoders (such as an inbound chunk decoder without outbound block translation)
//!   are rejected up front and before publication.
//! - [`PublishedRegistryTable`] and [`PublishedContentSnapshot`]: immutable,
//!   epoch- and lifetime-bound bidirectional translation tables backed by
//!   [`crate::registry::RegistryMap`] with fail-closed lookup (no vanilla fallback).
//! - [`ContentPacketPathConsumer`] and [`PacketPathEndpoint`]: transactional
//!   two-phase (`stage` -> `activate`, with `rollback` and `revoke_epoch`) packet
//!   path consumers.
//! - [`ContentTransactionHost`]: implements [`crate::registry_sync::RegistrySyncHost`]
//!   so `RegistrySync` (and `ConfigurationTaskRunner`) validate every entry, alias,
//!   and cross-registry dependency before mutating any consumer, then publish
//!   atomically across all bound inbound and outbound consumers with panic-safe
//!   rollback on any stage/activate error or unwind, and full epoch revocation on
//!   disconnect, reconfigure, lifetime rotation, or later-stage task failure.
//!
//! This module does NOT implement item, block/chunk, entity, recipe/tag, or
//! resource-pack codecs (those are `GOAL.md` steps 20-24) and does NOT alter
//! either production finish refusal. The client still CANNOT JOIN.

use crate::{
    check_baseline,
    codec::Id,
    registry::{RegistryMap, Snapshot, MAX_ALIASES, MAX_REGISTRY_ENTRIES},
    registry_sync::{RegistrySyncHost, MAX_SYNC_REGISTRIES},
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

static NEXT_HOST_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_PUBLICATION_ID: AtomicU64 = AtomicU64::new(1);

/// Maximum byte length of a host content profile identifier.
pub const MAX_PROFILE_ID_BYTES: usize = 128;
/// Maximum byte length of a semantic audit tag on a supported content entry.
pub const MAX_AUDIT_TAG_BYTES: usize = 128;
/// Hard ceiling on supported registries in a single content inventory.
pub const MAX_CONTENT_REGISTRIES: usize = MAX_SYNC_REGISTRIES;
/// Hard ceiling on entries per supported registry.
pub const MAX_CONTENT_ENTRIES_PER_REGISTRY: usize = MAX_REGISTRY_ENTRIES;
/// Hard ceiling on total entries across all registries in one inventory.
pub const MAX_CONTENT_TOTAL_ENTRIES: usize = 16_384;
/// Hard ceiling on packet paths bound to a content transaction host.
pub const MAX_CONTENT_PACKET_PATHS: usize = 256;
/// Hard ceiling on cross-registry dependencies declared on a single entry.
pub const MAX_DEPENDENCIES_PER_ENTRY: usize = 64;
/// Hard ceiling on total cross-registry dependencies across one inventory.
pub const MAX_TOTAL_DEPENDENCIES: usize = 32_768;
/// Hard ceiling on explicit allowed aliases per registry.
pub const MAX_EXPLICIT_ALIASES_PER_REGISTRY: usize = MAX_ALIASES;

fn validate_ascii_token(value: &str, max_bytes: usize, label: &'static str) -> Result<()> {
    if value.is_empty() {
        return Err(Error::Invalid(label));
    }
    if value.len() > max_bytes {
        return Err(Error::Limit(label));
    }
    if !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Invalid(label));
    }
    Ok(())
}

fn bounded_add(current: usize, added: usize, max: usize, label: &'static str) -> Result<usize> {
    current
        .checked_add(added)
        .filter(|n| *n <= max)
        .ok_or(Error::Limit(label))
}

/// Exact host implementation/profile lifetime binding.
///
/// Mirrors the exact baseline (`1.21.1` / `767` / `21.1.248`), requires a
/// non-zero generation (conventionally monotonic across host reloads), and
/// binds to a bounded host profile ID. Rotating the lifetime to any distinct
/// value invalidates stale inventories and revokes any active published
/// content snapshot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentLifetime {
    minecraft: String,
    protocol: i32,
    loader: String,
    generation: u64,
    profile_id: String,
}

impl ContentLifetime {
    /// Construct a lifetime binding after checking the exact baseline,
    /// non-zero generation, and bounded ASCII profile identifier.
    pub fn new(
        minecraft: impl Into<String>,
        protocol: i32,
        loader: impl Into<String>,
        generation: u64,
        profile_id: impl Into<String>,
    ) -> Result<Self> {
        let minecraft = minecraft.into();
        let loader = loader.into();
        let profile_id = profile_id.into();
        check_baseline(&minecraft, protocol, &loader)?;
        if generation == 0 {
            return Err(Error::Invalid(
                "content lifetime generation must be non-zero",
            ));
        }
        validate_ascii_token(&profile_id, MAX_PROFILE_ID_BYTES, "content profile id")?;
        Ok(Self {
            minecraft,
            protocol,
            loader,
            generation,
            profile_id,
        })
    }

    /// Convenience constructor pinned to the exact supported baseline constants.
    pub fn baseline(generation: u64, profile_id: impl Into<String>) -> Result<Self> {
        Self::new(MINECRAFT, PROTOCOL, NEOFORGE, generation, profile_id)
    }

    pub fn minecraft(&self) -> &str {
        &self.minecraft
    }

    pub fn protocol(&self) -> i32 {
        self.protocol
    }

    pub fn loader(&self) -> &str {
        &self.loader
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }
}

/// Content domain corresponding to a NeoForge / Minecraft synchronized registry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentDomain {
    Item,
    DataComponentType,
    Block,
    EntityType,
    EntityDataSerializer,
    RecipeType,
    RecipeSerializer,
    MenuType,
    Custom(Id),
}

impl ContentDomain {
    /// Canonical registry identifier for this domain.
    pub fn registry_id(&self) -> Result<Id> {
        match self {
            Self::Item => Id::parse("minecraft:item"),
            Self::DataComponentType => Id::parse("minecraft:data_component_type"),
            Self::Block => Id::parse("minecraft:block"),
            Self::EntityType => Id::parse("minecraft:entity_type"),
            Self::EntityDataSerializer => Id::parse("neoforge:entity_data_serializers"),
            Self::RecipeType => Id::parse("minecraft:recipe_type"),
            Self::RecipeSerializer => Id::parse("minecraft:recipe_serializer"),
            Self::MenuType => Id::parse("minecraft:menu"),
            Self::Custom(id) => Ok(id.clone()),
        }
    }

    /// Map a canonical registry identifier back to its typed domain.
    pub fn from_registry_id(id: &Id) -> Self {
        match id.as_str() {
            "minecraft:item" => Self::Item,
            "minecraft:data_component_type" => Self::DataComponentType,
            "minecraft:block" => Self::Block,
            "minecraft:entity_type" => Self::EntityType,
            "neoforge:entity_data_serializers" => Self::EntityDataSerializer,
            "minecraft:recipe_type" => Self::RecipeType,
            "minecraft:recipe_serializer" => Self::RecipeSerializer,
            "minecraft:menu" => Self::MenuType,
            _ => Self::Custom(id.clone()),
        }
    }

    /// Reject `Custom(id)` domains that shadow a built-in domain variant so
    /// `ContentDomain::from_registry_id(&domain.registry_id()?) == domain` always holds.
    pub fn validate(&self) -> Result<()> {
        if let Self::Custom(id) = self {
            if !matches!(Self::from_registry_id(id), Self::Custom(_)) {
                return Err(Error::Invalid(
                    "custom content domain shadows built-in domain",
                ));
            }
        }
        Ok(())
    }
}

/// Wire direction of a host packet path that consumes published content mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PacketDirection {
    /// Server -> Client (clientbound packet decoding / world & state ingestion).
    Inbound,
    /// Client -> Server (serverbound packet encoding / player actions & slots).
    Outbound,
}

/// Identifies a concrete host packet path consuming a registry's published table.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PacketPath {
    pub domain: ContentDomain,
    pub direction: PacketDirection,
    pub path_id: Id,
}

impl PacketPath {
    pub fn new(domain: ContentDomain, direction: PacketDirection, path_id: &str) -> Result<Self> {
        domain.validate()?;
        let path_id = Id::parse(path_id)?;
        Ok(Self {
            domain,
            direction,
            path_id,
        })
    }

    pub fn registry_id(&self) -> Result<Id> {
        self.domain.registry_id()
    }
}

/// Explicit cross-registry semantic dependency required by a content entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ContentDependency {
    pub registry: Id,
    pub entry: Id,
}

impl ContentDependency {
    pub fn new(registry: Id, entry: Id) -> Self {
        Self { registry, entry }
    }

    pub fn parse(registry: &str, entry: &str) -> Result<Self> {
        Ok(Self {
            registry: Id::parse(registry)?,
            entry: Id::parse(entry)?,
        })
    }
}

/// Explicit host policy for registry aliases carried in `FrozenRegistryPayload`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AliasPolicy {
    /// Strictest default: reject every server-supplied alias.
    #[default]
    RejectAll,
    /// Accept only single-hop aliases whose `(from -> to)` pair appears
    /// verbatim in this host-audited table and whose target `to` is a direct
    /// canonical entry in `SupportedRegistrySpec::entries` (multi-hop alias
    /// chains are rejected fail-closed even though `Snapshot::validate` allows
    /// them).
    ExplicitMap(BTreeMap<Id, Id>),
}

/// Local safety limits bounding a content inventory and transaction batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentTransactionLimits {
    pub max_registries: usize,
    pub max_entries_per_registry: usize,
    pub max_total_entries: usize,
    pub max_packet_paths: usize,
    pub max_dependencies_per_entry: usize,
    pub max_total_dependencies: usize,
}

impl Default for ContentTransactionLimits {
    fn default() -> Self {
        Self {
            max_registries: MAX_CONTENT_REGISTRIES,
            max_entries_per_registry: MAX_CONTENT_ENTRIES_PER_REGISTRY,
            max_total_entries: MAX_CONTENT_TOTAL_ENTRIES,
            max_packet_paths: MAX_CONTENT_PACKET_PATHS,
            max_dependencies_per_entry: MAX_DEPENDENCIES_PER_ENTRY,
            max_total_dependencies: MAX_TOTAL_DEPENDENCIES,
        }
    }
}

impl ContentTransactionLimits {
    pub fn validate(&self) -> Result<()> {
        if self.max_registries > MAX_CONTENT_REGISTRIES {
            return Err(Error::Limit("content max_registries exceeds hard ceiling"));
        }
        if self.max_entries_per_registry > MAX_CONTENT_ENTRIES_PER_REGISTRY {
            return Err(Error::Limit(
                "content max_entries_per_registry exceeds hard ceiling",
            ));
        }
        if self.max_total_entries > MAX_CONTENT_TOTAL_ENTRIES {
            return Err(Error::Limit(
                "content max_total_entries exceeds hard ceiling",
            ));
        }
        if self.max_packet_paths > MAX_CONTENT_PACKET_PATHS {
            return Err(Error::Limit(
                "content max_packet_paths exceeds hard ceiling",
            ));
        }
        if self.max_dependencies_per_entry > MAX_DEPENDENCIES_PER_ENTRY {
            return Err(Error::Limit(
                "content max_dependencies_per_entry exceeds hard ceiling",
            ));
        }
        if self.max_total_dependencies > MAX_TOTAL_DEPENDENCIES {
            return Err(Error::Limit(
                "content max_total_dependencies exceeds hard ceiling",
            ));
        }
        Ok(())
    }
}

/// Host-attested semantic specification for one supported registry entry.
///
/// Both `inbound_supported` and `outbound_supported` MUST be `true`: a
/// one-way entry is rejected during inventory validation and before publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentEntrySpec {
    pub id: Id,
    pub local_id: u32,
    pub semantic_fingerprint: u64,
    pub audit_tag: String,
    pub inbound_supported: bool,
    pub outbound_supported: bool,
    pub dependencies: BTreeSet<ContentDependency>,
}

impl ContentEntrySpec {
    /// Construct a validated both-way content entry specification.
    pub fn both_ways(
        id: &str,
        local_id: u32,
        semantic_fingerprint: u64,
        audit_tag: impl Into<String>,
    ) -> Result<Self> {
        let id = Id::parse(id)?;
        let spec = Self {
            id,
            local_id,
            semantic_fingerprint,
            audit_tag: audit_tag.into(),
            inbound_supported: true,
            outbound_supported: true,
            dependencies: BTreeSet::new(),
        };
        spec.validate_basic()?;
        Ok(spec)
    }

    pub fn with_dependency(mut self, dep: ContentDependency) -> Self {
        self.dependencies.insert(dep);
        self
    }

    fn validate_basic(&self) -> Result<()> {
        if !self.inbound_supported || !self.outbound_supported {
            return Err(Error::Invalid(
                "content entry must support both inbound and outbound translation",
            ));
        }
        if self.semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "content entry semantic_fingerprint must be non-zero",
            ));
        }
        validate_ascii_token(&self.audit_tag, MAX_AUDIT_TAG_BYTES, "content audit tag")?;
        Ok(())
    }
}

/// Host-attested specification for one synchronized content registry.
///
/// Enforces that the registry declares at least one `Inbound` packet path AND
/// at least one `Outbound` packet path for its own domain ("both ways or
/// refused").
///
/// An empty `entries` map is intentionally permitted for a declared registry
/// that currently supports zero modded entries (any server entry on that
/// registry is then refused during validation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportedRegistrySpec {
    pub domain: ContentDomain,
    pub required: bool,
    pub packet_paths: BTreeSet<PacketPath>,
    pub entries: BTreeMap<Id, ContentEntrySpec>,
    pub alias_policy: AliasPolicy,
}

impl SupportedRegistrySpec {
    pub fn new(
        domain: ContentDomain,
        required: bool,
        packet_paths: impl IntoIterator<Item = PacketPath>,
        entries: impl IntoIterator<Item = ContentEntrySpec>,
        alias_policy: AliasPolicy,
    ) -> Result<Self> {
        let mut path_set = BTreeSet::new();
        for path in packet_paths {
            if !path_set.insert(path.clone()) {
                return Err(Error::Duplicate(format!(
                    "duplicate packet path {}",
                    path.path_id
                )));
            }
        }
        let mut entry_map = BTreeMap::new();
        for entry in entries {
            let key = entry.id.clone();
            if entry_map.insert(key.clone(), entry).is_some() {
                return Err(Error::Duplicate(key.to_string()));
            }
        }
        Ok(Self {
            domain,
            required,
            packet_paths: path_set,
            entries: entry_map,
            alias_policy,
        })
    }

    pub fn registry_id(&self) -> Result<Id> {
        self.domain.registry_id()
    }

    fn validate(&self, limits: &ContentTransactionLimits) -> Result<usize> {
        self.domain.validate()?;
        let reg_id = self.registry_id()?;
        if self.entries.len() > limits.max_entries_per_registry {
            return Err(Error::Limit("content entries per registry"));
        }
        let mut has_inbound = false;
        let mut has_outbound = false;
        for path in &self.packet_paths {
            if path.domain != self.domain {
                return Err(Error::Invalid(
                    "packet path domain does not match registry domain",
                ));
            }
            match path.direction {
                PacketDirection::Inbound => has_inbound = true,
                PacketDirection::Outbound => has_outbound = true,
            }
        }
        if !has_inbound || !has_outbound {
            return Err(Error::Invalid(
                "registry must declare both inbound and outbound packet paths",
            ));
        }

        let mut local_ids = BTreeSet::new();
        let mut dep_count: usize = 0;
        for (key, entry) in &self.entries {
            if key != &entry.id {
                return Err(Error::Invalid("content entry key mismatch"));
            }
            entry.validate_basic()?;
            if !local_ids.insert(entry.local_id) {
                return Err(Error::Duplicate(format!(
                    "{reg_id} local ID {}",
                    entry.local_id
                )));
            }
            if entry.dependencies.len() > limits.max_dependencies_per_entry {
                return Err(Error::Limit("content dependencies per entry"));
            }
            for dep in &entry.dependencies {
                if dep.registry == reg_id && dep.entry == entry.id {
                    return Err(Error::Invalid("content entry cannot depend on itself"));
                }
            }
            dep_count = bounded_add(
                dep_count,
                entry.dependencies.len(),
                limits.max_total_dependencies,
                "content total dependencies",
            )?;
        }

        if let AliasPolicy::ExplicitMap(map) = &self.alias_policy {
            if map.len() > MAX_EXPLICIT_ALIASES_PER_REGISTRY {
                return Err(Error::Limit("content explicit aliases"));
            }
            for (from, to) in map {
                if from == to {
                    return Err(Error::Invalid("content alias self-loop"));
                }
                if self.entries.contains_key(from) {
                    return Err(Error::Duplicate(from.to_string()));
                }
                if !self.entries.contains_key(to) {
                    return Err(Error::Missing(format!(
                        "{reg_id} alias target {to} not in supported entries"
                    )));
                }
            }
        }

        Ok(dep_count)
    }
}

/// Reason a host cannot attest a known supported content inventory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentInventoryUnavailableReason {
    HostNotInitialized,
    ProfileUnverified,
    LifetimeRotated,
    IncompletePacketPathCoverage,
    UnsupportedDomain,
}

/// Explicit host inventory state. Never defaults to an empty or pass-through set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContentInventoryState {
    Unavailable(ContentInventoryUnavailableReason),
    Known(Box<SupportedContentInventory>),
}

/// Immutable, validated, host-owned supported content inventory bound to a
/// [`ContentLifetime`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupportedContentInventory {
    lifetime: ContentLifetime,
    limits: ContentTransactionLimits,
    registries: BTreeMap<Id, SupportedRegistrySpec>,
    registry_ids: BTreeSet<Id>,
    packet_paths: BTreeSet<PacketPath>,
}

impl SupportedContentInventory {
    /// Construct a non-empty supported content inventory. Rejects empty specs
    /// (use [`Self::known_empty`] for an explicit empty-only host assertion),
    /// duplicate registries, one-way registries/entries, limit violations, and
    /// dangling cross-registry dependencies.
    pub fn new(
        lifetime: ContentLifetime,
        limits: ContentTransactionLimits,
        specs: Vec<SupportedRegistrySpec>,
    ) -> Result<Self> {
        limits.validate()?;
        if specs.is_empty() {
            return Err(Error::Invalid(
                "content inventory cannot be implicitly empty; use known_empty explicitly",
            ));
        }
        if specs.len() > limits.max_registries {
            return Err(Error::Limit("content inventory registries"));
        }

        let mut registries = BTreeMap::new();
        let mut registry_ids = BTreeSet::new();
        let mut packet_paths = BTreeSet::new();
        let mut total_entries: usize = 0;
        let mut total_deps: usize = 0;

        for spec in specs {
            let dep_count = spec.validate(&limits)?;
            let reg_id = spec.registry_id()?;
            total_entries = bounded_add(
                total_entries,
                spec.entries.len(),
                limits.max_total_entries,
                "content total entries",
            )?;
            total_deps = bounded_add(
                total_deps,
                dep_count,
                limits.max_total_dependencies,
                "content total dependencies",
            )?;
            for path in &spec.packet_paths {
                if !packet_paths.insert(path.clone()) {
                    return Err(Error::Duplicate(format!(
                        "packet path {} bound to multiple registries",
                        path.path_id
                    )));
                }
            }
            if packet_paths.len() > limits.max_packet_paths {
                return Err(Error::Limit("content total packet paths"));
            }
            if registries.insert(reg_id.clone(), spec).is_some() {
                return Err(Error::Duplicate(reg_id.to_string()));
            }
            registry_ids.insert(reg_id);
        }

        // Verify cross-registry dependency closure across the declared inventory.
        for spec in registries.values() {
            for entry in spec.entries.values() {
                for dep in &entry.dependencies {
                    let target_reg = registries.get(&dep.registry).ok_or_else(|| {
                        Error::Missing(format!(
                            "content dependency registry {} not in inventory",
                            dep.registry
                        ))
                    })?;
                    if !target_reg.entries.contains_key(&dep.entry) {
                        return Err(Error::Missing(format!(
                            "content dependency {}::{} not in inventory",
                            dep.registry, dep.entry
                        )));
                    }
                }
            }
        }

        Ok(Self {
            lifetime,
            limits,
            registries,
            registry_ids,
            packet_paths,
        })
    }

    /// Explicitly construct a known-empty inventory that accepts ONLY an empty
    /// registry sync (`to_access = []`) and refuses any synchronized registry.
    pub fn known_empty(
        lifetime: ContentLifetime,
        limits: ContentTransactionLimits,
    ) -> Result<Self> {
        limits.validate()?;
        Ok(Self {
            lifetime,
            limits,
            registries: BTreeMap::new(),
            registry_ids: BTreeSet::new(),
            packet_paths: BTreeSet::new(),
        })
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn limits(&self) -> ContentTransactionLimits {
        self.limits
    }

    pub fn registry_ids(&self) -> &BTreeSet<Id> {
        &self.registry_ids
    }

    pub fn registry(&self, id: &Id) -> Option<&SupportedRegistrySpec> {
        self.registries.get(id)
    }

    pub fn packet_paths(&self) -> &BTreeSet<PacketPath> {
        &self.packet_paths
    }
}

/// Verified bidirectional translation record for a single registry entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedEntry {
    pub id: Id,
    pub server_id: i32,
    pub local_id: u32,
    pub semantic_fingerprint: u64,
}

/// Immutable, epoch- and lifetime-bound bidirectional translation table for
/// one synchronized registry.
///
/// Backed by [`RegistryMap`] for numeric bijection and augmented with canonical
/// entry identifiers, verified aliases, semantic fingerprints, and bound packet
/// paths. Unknown server or local IDs always fail closed (no vanilla fallback).
#[derive(Debug, Clone)]
pub struct PublishedRegistryTable {
    publication_id: u64,
    finalized: Arc<AtomicBool>,
    epoch: u64,
    lifetime: ContentLifetime,
    domain: ContentDomain,
    registry: Id,
    map: RegistryMap,
    by_local: BTreeMap<u32, TranslatedEntry>,
    by_name: BTreeMap<Id, u32>,
    aliases: BTreeMap<Id, Id>,
    packet_paths: BTreeSet<PacketPath>,
}

impl PartialEq for PublishedRegistryTable {
    fn eq(&self, other: &Self) -> bool {
        self.publication_id == other.publication_id
            && self.epoch == other.epoch
            && self.lifetime == other.lifetime
            && self.domain == other.domain
            && self.registry == other.registry
            && self.map == other.map
            && self.by_local == other.by_local
            && self.by_name == other.by_name
            && self.aliases == other.aliases
            && self.packet_paths == other.packet_paths
    }
}

impl Eq for PublishedRegistryTable {}

impl PublishedRegistryTable {
    /// Translate an inbound (server -> client) numeric ID into the verified
    /// local entry. Fails closed on unknown IDs.
    pub fn translate_inbound(&self, server_id: i32) -> Result<&TranslatedEntry> {
        let local_id = self.map.to_local(server_id)?;
        let entry = self
            .by_local
            .get(&local_id)
            .ok_or_else(|| Error::Missing(format!("{} local ID {local_id}", self.registry)))?;
        if entry.server_id != server_id {
            return Err(Error::State("bidirectional table invariant violated"));
        }
        Ok(entry)
    }

    /// Translate an outbound (client -> server) numeric ID into the verified
    /// server entry. Fails closed on unknown IDs.
    pub fn translate_outbound(&self, local_id: u32) -> Result<&TranslatedEntry> {
        let server_id = self.map.to_server(local_id)?;
        let entry = self
            .by_local
            .get(&local_id)
            .ok_or_else(|| Error::Missing(format!("{} local ID {local_id}", self.registry)))?;
        if entry.server_id != server_id {
            return Err(Error::State("bidirectional table invariant violated"));
        }
        Ok(entry)
    }

    /// Exact canonical name lookup (does not silently apply aliases).
    pub fn lookup_by_name(&self, name: &Id) -> Result<&TranslatedEntry> {
        let local_id = *self
            .by_name
            .get(name)
            .ok_or_else(|| Error::Missing(format!("{} entry {name}", self.registry)))?;
        self.by_local
            .get(&local_id)
            .ok_or_else(|| Error::Missing(format!("{} local ID {local_id}", self.registry)))
    }

    /// Resolve a verified server alias to its canonical target name, if present.
    pub fn resolve_alias(&self, alias: &Id) -> Option<&Id> {
        self.aliases.get(alias)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn domain(&self) -> &ContentDomain {
        &self.domain
    }

    pub fn registry(&self) -> &Id {
        &self.registry
    }

    pub fn len(&self) -> usize {
        self.by_local.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_local.is_empty()
    }

    pub fn packet_paths(&self) -> &BTreeSet<PacketPath> {
        &self.packet_paths
    }

    pub fn is_valid_for(&self, epoch: u64, lifetime: &ContentLifetime) -> bool {
        self.epoch == epoch && &self.lifetime == lifetime && self.is_finalized()
    }

    pub(crate) fn is_finalized(&self) -> bool {
        self.finalized.load(Ordering::Acquire)
    }

    pub(crate) fn finalization_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.finalized)
    }

    /// Opaque monotonic identifier for the atomic content publication that
    /// produced this table.
    ///
    /// Shared [`ContentPacketPathConsumer`] implementations can inspect this
    /// identifier during [`ContentPacketPathConsumer::stage`] and match it in
    /// [`ContentPacketPathConsumer::rollback_publication`],
    /// [`ContentPacketPathConsumer::revoke_publication`],
    /// [`ContentPacketPathConsumer::verify_activated`], and
    /// [`ContentPacketPathConsumer::verify_finalized`].
    pub fn publication_id(&self) -> u64 {
        self.publication_id
    }
}

/// Complete atomically published multi-registry content view for one epoch.
#[derive(Debug, Clone)]
pub struct PublishedContentSnapshot {
    publication_id: u64,
    revoked: Arc<AtomicBool>,
    epoch: u64,
    lifetime: ContentLifetime,
    tables: BTreeMap<Id, PublishedRegistryTable>,
    bound_paths: BTreeSet<PacketPath>,
}

impl PartialEq for PublishedContentSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.publication_id == other.publication_id
            && self.epoch == other.epoch
            && self.lifetime == other.lifetime
            && self.tables == other.tables
            && self.bound_paths == other.bound_paths
    }
}

impl Eq for PublishedContentSnapshot {}

impl PublishedContentSnapshot {
    /// Opaque monotonic identifier for the atomic content publication that
    /// produced this snapshot.
    pub fn publication_id(&self) -> u64 {
        self.publication_id
    }

    /// Returns `true` once the originating [`ContentTransactionHost`] has
    /// revoked this epoch, rotated its content lifetime, superseded this
    /// publication, or closed.
    pub fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    pub(crate) fn mark_revoked(&self) {
        self.revoked.store(true, Ordering::Release);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn table(&self, registry: &Id) -> Result<&PublishedRegistryTable> {
        self.tables
            .get(registry)
            .ok_or_else(|| Error::Missing(format!("unpublished registry {registry}")))
    }

    pub fn translate_inbound(&self, registry: &Id, server_id: i32) -> Result<&TranslatedEntry> {
        self.table(registry)?.translate_inbound(server_id)
    }

    pub fn translate_outbound(&self, registry: &Id, local_id: u32) -> Result<&TranslatedEntry> {
        self.table(registry)?.translate_outbound(local_id)
    }

    pub fn registries(&self) -> impl Iterator<Item = &Id> {
        self.tables.keys()
    }

    pub fn bound_paths(&self) -> &BTreeSet<PacketPath> {
        &self.bound_paths
    }
}

/// Crate-owned handle to a shared built-in endpoint mutex used during atomic
/// finalization verification and publication visibility.
#[doc(hidden)]
pub struct BuiltinPublicationLock<'a>(BuiltinPublicationLockInner<'a>);

enum BuiltinPublicationLockInner<'a> {
    PacketPath(&'a std::sync::Mutex<PacketPathEndpoint>),
    Block(&'a std::sync::Mutex<crate::blocks::BlockPathConsumer>),
}

enum BuiltinPublicationGuard<'a> {
    PacketPath(std::sync::MutexGuard<'a, PacketPathEndpoint>),
    Block(std::sync::MutexGuard<'a, crate::blocks::BlockPathConsumer>),
}

impl<'a> BuiltinPublicationLock<'a> {
    pub(crate) fn packet_path(mutex: &'a std::sync::Mutex<PacketPathEndpoint>) -> Self {
        Self(BuiltinPublicationLockInner::PacketPath(mutex))
    }

    pub(crate) fn block(mutex: &'a std::sync::Mutex<crate::blocks::BlockPathConsumer>) -> Self {
        Self(BuiltinPublicationLockInner::Block(mutex))
    }

    fn mutex_addr(&self) -> usize {
        match self.0 {
            BuiltinPublicationLockInner::PacketPath(m) => std::ptr::from_ref(m) as usize,
            BuiltinPublicationLockInner::Block(m) => std::ptr::from_ref(m) as usize,
        }
    }

    fn poisoned_error(&self) -> Error {
        match self.0 {
            BuiltinPublicationLockInner::PacketPath(_) => {
                Error::State("packet path endpoint lock poisoned")
            }
            BuiltinPublicationLockInner::Block(_) => {
                Error::State("shared block consumer lock poisoned")
            }
        }
    }

    fn lock(&self) -> Result<BuiltinPublicationGuard<'a>> {
        match self.0 {
            BuiltinPublicationLockInner::PacketPath(m) => m
                .lock()
                .map(BuiltinPublicationGuard::PacketPath)
                .map_err(|_| self.poisoned_error()),
            BuiltinPublicationLockInner::Block(m) => m
                .lock()
                .map(BuiltinPublicationGuard::Block)
                .map_err(|_| self.poisoned_error()),
        }
    }

    fn try_lock(
        &self,
    ) -> std::result::Result<BuiltinPublicationGuard<'a>, std::sync::TryLockError<()>> {
        match self.0 {
            BuiltinPublicationLockInner::PacketPath(m) => match m.try_lock() {
                Ok(g) => Ok(BuiltinPublicationGuard::PacketPath(g)),
                Err(std::sync::TryLockError::WouldBlock) => {
                    Err(std::sync::TryLockError::WouldBlock)
                }
                Err(std::sync::TryLockError::Poisoned(_)) => Err(
                    std::sync::TryLockError::Poisoned(std::sync::PoisonError::new(())),
                ),
            },
            BuiltinPublicationLockInner::Block(m) => match m.try_lock() {
                Ok(g) => Ok(BuiltinPublicationGuard::Block(g)),
                Err(std::sync::TryLockError::WouldBlock) => {
                    Err(std::sync::TryLockError::WouldBlock)
                }
                Err(std::sync::TryLockError::Poisoned(_)) => Err(
                    std::sync::TryLockError::Poisoned(std::sync::PoisonError::new(())),
                ),
            },
        }
    }
}

impl BuiltinPublicationGuard<'_> {
    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        match self {
            BuiltinPublicationGuard::PacketPath(g) => g.verify_finalized(epoch, publication_id),
            BuiltinPublicationGuard::Block(g) => g.verify_finalized(epoch, publication_id),
        }
    }

    fn prune_settled_backups(&mut self) {
        match self {
            BuiltinPublicationGuard::PacketPath(g) => g.prune_settled_backups(),
            BuiltinPublicationGuard::Block(g) => g.prune_settled_backups(),
        }
    }
}

fn acquire_all_builtin_publication_locks<'a>(
    locks: &[BuiltinPublicationLock<'a>],
) -> Result<Vec<BuiltinPublicationGuard<'a>>> {
    acquire_all_builtin_publication_locks_with_hook(locks, |_| {})
}

fn acquire_all_builtin_publication_locks_with_hook<'a, F: FnMut(usize)>(
    locks: &[BuiltinPublicationLock<'a>],
    mut on_try_lock: F,
) -> Result<Vec<BuiltinPublicationGuard<'a>>> {
    if locks.is_empty() {
        return Ok(Vec::new());
    }
    if locks.len() == 1 {
        return Ok(vec![locks[0].lock()?]);
    }
    let mut first_idx = 0usize;
    loop {
        let mut guards = Vec::with_capacity(locks.len());
        // Block on `first_idx` only while holding ZERO other endpoint guards so
        // this commit can never wait on a lock while retaining a partial set.
        guards.push(locks[first_idx].lock()?);
        let mut contended_idx = None;
        for (idx, lock) in locks.iter().enumerate() {
            if idx == first_idx {
                continue;
            }
            on_try_lock(idx);
            match lock.try_lock() {
                Ok(g) => guards.push(g),
                Err(std::sync::TryLockError::WouldBlock) => {
                    contended_idx = Some(idx);
                    break;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(lock.poisoned_error());
                }
            }
        }
        if let Some(idx) = contended_idx {
            drop(guards);
            std::thread::yield_now();
            first_idx = idx;
            continue;
        }
        return Ok(guards);
    }
}

/// Transactional host packet-path consumer participating in atomic content
/// publication.
///
/// Consumers participate in two-phase commit:
/// 1. [`Self::stage`]: validate/store the incoming table for `epoch` without
///    mutating externally visible live packet translation state.
/// 2. [`Self::activate`]: atomically switch live translation state to the
///    staged table for `epoch`.
/// 3. [`Self::rollback`] / [`Self::rollback_publication`]: if any consumer
///    fails or panics during `stage`, `activate`, or finalization verification,
///    restore the exact pre-transaction state for that publication.
/// 4. [`Self::finalize_commit`] + [`Self::verify_finalized`]: record commit
///    finalization for `epoch` once all bound consumers have activated while
///    retaining incumbent rollback backups through post-finalization
///    verification.
/// 5. [`Self::revoke_epoch`] / [`Self::revoke_publication`]: on disconnect,
///    reconfigure, lifetime rotation, or later-stage task failure, tear down
///    published state for that epoch or publication.
///
/// # Migration & Isolation Contract
/// [`Self::rollback_publication`], [`Self::finalize_commit`],
/// [`Self::revoke_publication`], and [`Self::verify_finalized`] are
/// intentionally required methods (with no default body) so every implementor
/// explicitly chooses its isolation and commit-finalization semantics:
/// - **Exclusive consumers** (owned by a single [`ContentTransactionHost`]) may
///   delegate `rollback_publication` / `revoke_publication` to `rollback` /
///   `revoke_epoch`.
/// - **Shared consumers** (whose backing handle can be observed or replaced
///   across hosts) MUST track exact `(epoch, publication_id)` identity and
///   retain predecessor backups across post-finalization verification rather
///   than falling back to epoch-only teardown.
///
/// # Non-panicking teardown contract
/// Implementations MUST NOT panic inside [`Self::rollback`],
/// [`Self::rollback_publication`], [`Self::finalize_commit`],
/// [`Self::revoke_epoch`], or [`Self::revoke_publication`] (especially rollback
/// methods, which run inside [`Drop`] during unwind). Consumers should also
/// ignore teardown or finalization calls for unknown epochs/publications.
pub trait ContentPacketPathConsumer {
    fn path(&self) -> &PacketPath;
    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()>;
    fn activate(&mut self, epoch: u64) -> Result<()>;
    fn rollback(&mut self, epoch: u64);
    /// Roll back only the specific `(epoch, publication_id)` that failed during
    /// staging or activation, leaving any unrelated publication on a shared
    /// consumer untouched.
    ///
    /// Consumers with exclusive ownership may explicitly delegate to
    /// [`Self::rollback`]; shared consumers must check publication identity.
    fn rollback_publication(&mut self, epoch: u64, publication_id: u64);
    /// Record commit finalization for `epoch` while keeping incumbent rollback
    /// protection active until post-finalization verification completes across
    /// all bound consumers.
    ///
    /// This hook does not make the publication visible to live readers: the
    /// host still runs post-finalization verification and can roll back the
    /// batch, releasing the shared visibility flag only once publication
    /// succeeds. Custom consumers must keep live packet-path reads gated until
    /// publication succeeds and that shared visibility flag is released.
    fn finalize_commit(&mut self, epoch: u64);
    fn revoke_epoch(&mut self, epoch: u64);
    /// Revoke only the specific `(epoch, publication_id)` installed by a batch,
    /// leaving any unrelated publication on a shared consumer untouched.
    ///
    /// Consumers with exclusive ownership may explicitly delegate to
    /// [`Self::revoke_epoch`]; shared consumers must check publication identity.
    fn revoke_publication(&mut self, epoch: u64, publication_id: u64);
    fn active_epoch(&self) -> Option<u64>;
    fn has_staged(&self) -> bool {
        false
    }
    /// Verify that this consumer's internal state is inspectable and cleanly
    /// idle (no active epoch, no staged table, and no residual rollback state)
    /// before registration or handoff.
    fn verify_clean_state(&self) -> Result<()> {
        if self.active_epoch().is_some() || self.has_staged() {
            return Err(Error::State(
                "packet path consumer already has active or staged state",
            ));
        }
        Ok(())
    }
    /// Verify that this consumer activated cleanly for `(epoch, publication_id)`
    /// while rollback backups are still intact (prior to [`Self::finalize_commit`]).
    ///
    /// Returning an error here triggers full rollback of all bound consumers,
    /// restoring incumbent tables on shared endpoints.
    fn verify_activated(&self, epoch: u64, _publication_id: u64) -> Result<()> {
        if self.active_epoch() != Some(epoch) || self.has_staged() {
            return Err(Error::State(
                "packet path consumer did not activate cleanly",
            ));
        }
        Ok(())
    }
    /// Verify that this consumer completed [`Self::finalize_commit`] cleanly
    /// for `(epoch, publication_id)` (for example, `finalize_commit` recorded
    /// completion, no staged table or unfinalized pre-commit rollback backup
    /// remains, its internal lock was not poisoned, and no other host replaced
    /// its active publication).
    ///
    /// Custom consumers must retain any incumbent rollback backup until all
    /// bound consumers pass `verify_finalized`, and discard settled backups
    /// only once a subsequent commit finalizes or the publication is revoked.
    ///
    /// Runs after [`Self::finalize_commit`]. Required so custom consumers
    /// cannot silently compile without implementing an explicit verification
    /// contract.
    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()>;

    /// Internal marker distinguishing crate-provided host endpoints from custom
    /// consumer wrappers so [`ContentTransactionHost::commit_atomically`] can
    /// run all custom `verify_finalized` callbacks before performing final
    /// built-in endpoint health checks immediately prior to publication.
    #[doc(hidden)]
    fn is_builtin_endpoint(&self) -> bool {
        false
    }

    #[doc(hidden)]
    fn builtin_publication_lock(&self) -> Option<BuiltinPublicationLock<'_>> {
        None
    }

    #[doc(hidden)]
    fn prune_settled_backups(&mut self) {}

    #[cfg(test)]
    fn finalized_rollback_backups_len_for_test(&self) -> usize {
        0
    }
}

/// Concrete transactional in-memory packet-path endpoint implementing
/// [`ContentPacketPathConsumer`].
///
/// Enforces direction (`Inbound` vs `Outbound`), exact epoch and lifetime match,
/// two-phase staging/activation, exact rollback to prior state, and fail-closed
/// translation when unpublished or revoked.
type EndpointBackup = (u64, u64, Arc<AtomicBool>, Option<PublishedRegistryTable>);

#[derive(Debug, Clone)]
pub struct PacketPathEndpoint {
    path: PacketPath,
    active: Option<PublishedRegistryTable>,
    staged: Option<PublishedRegistryTable>,
    rollback_backup: Option<EndpointBackup>,
    finalized_rollback_backups: Vec<EndpointBackup>,
}

impl PacketPathEndpoint {
    pub fn new(path: PacketPath) -> Self {
        Self {
            path,
            active: None,
            staged: None,
            rollback_backup: None,
            finalized_rollback_backups: Vec::new(),
        }
    }

    /// Return the currently active registry table once its owning publication
    /// has been finalized.
    pub fn active_table(&self) -> Option<&PublishedRegistryTable> {
        self.active.as_ref().filter(|t| t.is_finalized())
    }

    pub(crate) fn raw_active_table(&self) -> Option<&PublishedRegistryTable> {
        self.active.as_ref()
    }

    pub fn has_staged(&self) -> bool {
        self.staged.is_some()
    }

    pub(crate) fn prune_settled_backups(&mut self) {
        self.finalized_rollback_backups
            .retain(|(_, _, flag, _)| !flag.load(Ordering::Acquire));
    }

    pub(crate) fn has_settled_rollback_backups(&self) -> bool {
        self.finalized_rollback_backups
            .iter()
            .any(|(_, _, flag, _)| flag.load(Ordering::Acquire))
    }

    #[cfg(test)]
    pub(crate) fn finalized_rollback_backups_len(&self) -> usize {
        self.finalized_rollback_backups.len()
    }

    fn splice_predecessor_publication(
        &mut self,
        epoch: u64,
        publication_id: u64,
        mut replacement: Option<PublishedRegistryTable>,
    ) {
        if let Some((_, _, _, previous)) = self.rollback_backup.as_mut() {
            if previous
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                *previous = replacement.take();
                return;
            }
        }
        for (_, _, _, previous) in &mut self.finalized_rollback_backups {
            if previous
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                *previous = replacement.take();
                return;
            }
        }
    }

    /// Translate an inbound server numeric ID on an `Inbound` endpoint for the
    /// exact active epoch and lifetime.
    pub fn translate_inbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        server_id: i32,
    ) -> Result<&TranslatedEntry> {
        if self.path.direction != PacketDirection::Inbound {
            return Err(Error::State("inbound translation called on outbound path"));
        }
        let table = self
            .active
            .as_ref()
            .ok_or(Error::State("packet path has no published content"))?;
        if !table.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State("packet path epoch or lifetime mismatch"));
        }
        table.translate_inbound(server_id)
    }

    /// Translate an outbound local numeric ID on an `Outbound` endpoint for the
    /// exact active epoch and lifetime.
    pub fn translate_outbound(
        &self,
        expected_epoch: u64,
        expected_lifetime: &ContentLifetime,
        local_id: u32,
    ) -> Result<&TranslatedEntry> {
        if self.path.direction != PacketDirection::Outbound {
            return Err(Error::State("outbound translation called on inbound path"));
        }
        let table = self
            .active
            .as_ref()
            .ok_or(Error::State("packet path has no published content"))?;
        if !table.is_valid_for(expected_epoch, expected_lifetime) {
            return Err(Error::State("packet path epoch or lifetime mismatch"));
        }
        table.translate_outbound(local_id)
    }
}

impl ContentPacketPathConsumer for PacketPathEndpoint {
    fn path(&self) -> &PacketPath {
        &self.path
    }

    fn stage(&mut self, epoch: u64, table: &PublishedRegistryTable) -> Result<()> {
        if epoch == 0 || table.epoch() != epoch {
            return Err(Error::State("staged table epoch mismatch"));
        }
        if table.domain() != &self.path.domain {
            return Err(Error::Invalid("staged table domain mismatch"));
        }
        if !table.packet_paths().contains(&self.path) {
            return Err(Error::Invalid("packet path not authorized by table"));
        }
        if self.staged.is_some() || self.rollback_backup.is_some() {
            return Err(Error::State("packet path already has staged transaction"));
        }
        self.staged = Some(table.clone());
        Ok(())
    }

    fn activate(&mut self, epoch: u64) -> Result<()> {
        match self.staged.as_ref() {
            None => return Err(Error::State("no staged table to activate")),
            Some(staged) if staged.epoch() != epoch => {
                return Err(Error::State("activate epoch mismatch"));
            }
            Some(_) => {}
        }
        let staged = self
            .staged
            .take()
            .ok_or(Error::State("no staged table to activate"))?;
        let publication_id = staged.publication_id();
        let finalized_flag = staged.finalization_flag();
        let previous = self.active.replace(staged);
        self.rollback_backup = Some((epoch, publication_id, finalized_flag, previous));
        Ok(())
    }

    fn rollback(&mut self, epoch: u64) {
        if self.staged.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.staged = None;
        }
        if let Some((backup_epoch, backup_pub, flag, previous)) = self.rollback_backup.take() {
            if backup_epoch == epoch {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|t| t.epoch() == epoch && t.publication_id() == backup_pub)
                {
                    self.active = previous;
                } else {
                    self.splice_predecessor_publication(epoch, backup_pub, previous);
                }
                return;
            }
            // Preserve unrelated backup if epoch does not match.
            self.rollback_backup = Some((backup_epoch, backup_pub, flag, previous));
        }
        if let Some(pos) = self
            .finalized_rollback_backups
            .iter()
            .rposition(|(backup_epoch, _, _, _)| *backup_epoch == epoch)
        {
            let (_, backup_pub, _, previous) = self.finalized_rollback_backups.remove(pos);
            if self
                .active
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == backup_pub)
            {
                self.active = previous;
            } else {
                self.splice_predecessor_publication(epoch, backup_pub, previous);
            }
            return;
        }
        if self.active.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.active = None;
        }
    }

    fn rollback_publication(&mut self, epoch: u64, publication_id: u64) {
        if self
            .staged
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        if let Some((backup_epoch, backup_pub, flag, previous)) = self.rollback_backup.take() {
            if backup_epoch == epoch && backup_pub == publication_id {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
                {
                    self.active = previous;
                } else {
                    self.splice_predecessor_publication(epoch, publication_id, previous);
                }
                return;
            }
            // Preserve unrelated backup if epoch or publication_id does not match.
            self.rollback_backup = Some((backup_epoch, backup_pub, flag, previous));
        }
        if let Some(pos) =
            self.finalized_rollback_backups
                .iter()
                .rposition(|(backup_epoch, backup_pub, _, _)| {
                    *backup_epoch == epoch && *backup_pub == publication_id
                })
        {
            let (_, _, _, previous) = self.finalized_rollback_backups.remove(pos);
            if self
                .active
                .as_ref()
                .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
            {
                self.active = previous;
            } else {
                self.splice_predecessor_publication(epoch, publication_id, previous);
            }
            return;
        }
        if self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.active = None;
        }
    }

    fn finalize_commit(&mut self, epoch: u64) {
        if self
            .rollback_backup
            .as_ref()
            .is_some_and(|(e, _, _, _)| *e == epoch)
        {
            // Prune settled backups from earlier commits that already published,
            // while retaining any still-unsettled backups for concurrent hosts.
            self.prune_settled_backups();
            if let Some(backup) = self.rollback_backup.take() {
                self.finalized_rollback_backups.push(backup);
            }
        }
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        if self.staged.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.staged = None;
        }
        // Walk backups in chronological order (oldest finalized -> newest
        // finalized -> active rollback_backup) so revoking a middle epoch
        // splices its unrevoked predecessor into any newer backup that
        // referenced the revoked epoch.
        let mut spliced_pred: Option<PublishedRegistryTable> = None;
        self.finalized_rollback_backups
            .retain_mut(|(backup_epoch, _, _, previous)| {
                if *backup_epoch == epoch {
                    let prev = previous.take();
                    if !prev.as_ref().is_some_and(|t| t.epoch() == epoch) {
                        spliced_pred = prev;
                    }
                    return false;
                }
                if previous.as_ref().is_some_and(|t| t.epoch() == epoch) {
                    *previous = spliced_pred.clone();
                }
                true
            });
        if let Some((backup_epoch, _, _, previous)) = self.rollback_backup.as_mut() {
            if *backup_epoch == epoch {
                self.rollback_backup = None;
            } else if previous.as_ref().is_some_and(|t| t.epoch() == epoch) {
                *previous = spliced_pred;
            }
        }
        if self.active.as_ref().is_some_and(|t| t.epoch() == epoch) {
            self.active = None;
        }
        if self.active.is_none() {
            self.prune_settled_backups();
        }
    }

    fn revoke_publication(&mut self, epoch: u64, publication_id: u64) {
        if self
            .staged
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id)
        {
            self.staged = None;
        }
        let matches_target =
            |t: &PublishedRegistryTable| t.epoch() == epoch && t.publication_id() == publication_id;
        let mut spliced_pred: Option<PublishedRegistryTable> = None;
        self.finalized_rollback_backups
            .retain_mut(|(backup_epoch, backup_pub, _, previous)| {
                if *backup_epoch == epoch && *backup_pub == publication_id {
                    let prev = previous.take();
                    if !prev.as_ref().is_some_and(matches_target) {
                        spliced_pred = prev;
                    }
                    return false;
                }
                if previous.as_ref().is_some_and(matches_target) {
                    *previous = spliced_pred.clone();
                }
                true
            });
        if let Some((backup_epoch, backup_pub, _, previous)) = self.rollback_backup.as_mut() {
            if *backup_epoch == epoch && *backup_pub == publication_id {
                self.rollback_backup = None;
            } else if previous.as_ref().is_some_and(matches_target) {
                *previous = spliced_pred;
            }
        }
        if self.active.as_ref().is_some_and(matches_target) {
            self.active = None;
        }
        if self.active.is_none() {
            self.prune_settled_backups();
        }
    }

    fn active_epoch(&self) -> Option<u64> {
        self.active.as_ref().map(PublishedRegistryTable::epoch)
    }

    fn has_staged(&self) -> bool {
        self.staged.is_some()
    }

    fn verify_clean_state(&self) -> Result<()> {
        if self.active.is_some()
            || self.staged.is_some()
            || self.rollback_backup.is_some()
            || !self.finalized_rollback_backups.is_empty()
        {
            return Err(Error::State(
                "packet path endpoint already has active, staged, or residual rollback state",
            ));
        }
        Ok(())
    }

    fn verify_activated(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let active_matches = self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id);
        let foreign_backup = self
            .rollback_backup
            .as_ref()
            .is_some_and(|(e, p, _, _)| *e != epoch || *p != publication_id);
        if !active_matches || self.has_staged() || foreign_backup {
            return Err(Error::State(
                "packet path endpoint did not activate cleanly",
            ));
        }
        Ok(())
    }

    fn verify_finalized(&self, epoch: u64, publication_id: u64) -> Result<()> {
        let active_matches = self
            .active
            .as_ref()
            .is_some_and(|t| t.epoch() == epoch && t.publication_id() == publication_id);
        if !active_matches || self.has_staged() || self.rollback_backup.is_some() {
            return Err(Error::State(
                "packet path endpoint did not complete finalize_commit cleanly",
            ));
        }
        Ok(())
    }

    fn is_builtin_endpoint(&self) -> bool {
        true
    }

    fn prune_settled_backups(&mut self) {
        PacketPathEndpoint::prune_settled_backups(self);
    }

    #[cfg(test)]
    fn finalized_rollback_backups_len_for_test(&self) -> usize {
        self.finalized_rollback_backups.len()
    }
}

/// Lifecycle state of [`ContentTransactionHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentTransactionState {
    Ready,
    Published,
    Revoked,
    Poisoned,
}

/// Validated, immutable batch prepared by [`ContentTransactionHost::validate_content`]
/// and atomically published by [`ContentTransactionHost::commit_atomically`].
#[derive(Debug)]
#[must_use = "commit through ContentTransactionHost::commit_atomically or drop cleanly"]
pub struct PreparedContentBatch {
    host_id: u64,
    publication_id: u64,
    finalized: Arc<AtomicBool>,
    epoch: u64,
    lifetime: ContentLifetime,
    tables: BTreeMap<Id, PublishedRegistryTable>,
    bindings: Vec<(PacketPath, Id)>,
}

impl PreparedContentBatch {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn registry_count(&self) -> usize {
        self.tables.len()
    }

    pub fn binding_count(&self) -> usize {
        self.bindings.len()
    }
}

/// Drop guard guaranteeing deterministic reverse-order rollback across all
/// touched packet-path consumers on error or unwinding panic.
struct CommitRollbackGuard<'a> {
    host: &'a mut ContentTransactionHost,
    epoch: u64,
    publication_id: u64,
    touched: Vec<PacketPath>,
    committed: bool,
}

impl<'a> CommitRollbackGuard<'a> {
    fn new(host: &'a mut ContentTransactionHost, epoch: u64, publication_id: u64) -> Self {
        Self {
            host,
            epoch,
            publication_id,
            touched: Vec::new(),
            committed: false,
        }
    }

    fn record_touched(&mut self, path: PacketPath) {
        if !self.touched.contains(&path) {
            self.touched.push(path);
        }
    }

    fn disarm(mut self) {
        self.committed = true;
    }
}

impl Drop for CommitRollbackGuard<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for path in self.touched.iter().rev() {
            if let Some(consumer) = self.host.consumers.get_mut(path) {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    consumer.rollback_publication(self.epoch, self.publication_id);
                }))
                .is_err()
                {
                    self.host.revocation_failed = true;
                }
            }
        }
        if let Some(snap) = self.host.active_snapshot.take() {
            snap.mark_revoked();
        }
        self.host.revoked_epochs.insert(self.epoch);
        self.host.state = ContentTransactionState::Poisoned;
    }
}

/// Real host-owned content transaction coordinator implementing
/// [`RegistrySyncHost`].
///
/// There is deliberately no `Default` implementation. Callers must construct
/// either [`ContentTransactionHost::unavailable`] (which always fails closed)
/// or [`ContentTransactionHost::new`] with a validated
/// [`SupportedContentInventory`] and exact 1-to-1 live
/// [`ContentPacketPathConsumer`] bindings for every declared inbound and
/// outbound packet path.
pub struct ContentTransactionHost {
    host_id: u64,
    inventory_state: ContentInventoryState,
    current_lifetime: Option<ContentLifetime>,
    consumers: BTreeMap<PacketPath, Box<dyn ContentPacketPathConsumer>>,
    state: ContentTransactionState,
    failure: Option<Error>,
    active_snapshot: Option<PublishedContentSnapshot>,
    revoked_epochs: BTreeSet<u64>,
    revocation_failed: bool,
}

impl ContentTransactionHost {
    /// Construct an explicitly unavailable host. Refuses all registry sync
    /// offers, validation, and commits (even for empty tasks).
    pub fn unavailable(reason: ContentInventoryUnavailableReason) -> Self {
        Self {
            host_id: NEXT_HOST_ID.fetch_add(1, Ordering::Relaxed),
            inventory_state: ContentInventoryState::Unavailable(reason),
            current_lifetime: None,
            consumers: BTreeMap::new(),
            state: ContentTransactionState::Ready,
            failure: None,
            active_snapshot: None,
            revoked_epochs: BTreeSet::new(),
            revocation_failed: false,
        }
    }

    /// Construct a host backed by a validated [`SupportedContentInventory`] and
    /// exact 1-to-1 live [`ContentPacketPathConsumer`] instances for every
    /// declared packet path.
    ///
    /// # Shared-endpoint ownership
    /// Publication locks protect each host's atomic commit decision, not an
    /// incumbent session's ongoing reads against a concurrently activating
    /// second host bound to the same shared endpoints. Embeddings that bind
    /// shared handles (`ItemEndpointHandle`, `SharedBlockPathConsumer`,
    /// `RecipesTagsEndpointHandle`) must maintain exclusive ownership through
    /// the active session or perform an explicit cutover that stops incumbent
    /// traffic before a replacement host activates.
    pub fn new(
        inventory: SupportedContentInventory,
        consumers: Vec<Box<dyn ContentPacketPathConsumer>>,
    ) -> Result<Self> {
        let mut consumer_map = BTreeMap::new();
        for consumer in consumers {
            consumer.verify_clean_state()?;
            let path = consumer.path().clone();
            if !inventory.packet_paths().contains(&path) {
                return Err(Error::Invalid(
                    "packet path consumer not declared in supported content inventory",
                ));
            }
            if consumer_map.insert(path.clone(), consumer).is_some() {
                return Err(Error::Duplicate(format!(
                    "duplicate packet path consumer {}",
                    path.path_id
                )));
            }
        }
        for declared in inventory.packet_paths() {
            if !consumer_map.contains_key(declared) {
                return Err(Error::Missing(format!(
                    "missing packet path consumer for {}",
                    declared.path_id
                )));
            }
        }
        let lifetime = inventory.lifetime().clone();
        Ok(Self {
            host_id: NEXT_HOST_ID.fetch_add(1, Ordering::Relaxed),
            inventory_state: ContentInventoryState::Known(Box::new(inventory)),
            current_lifetime: Some(lifetime),
            consumers: consumer_map,
            state: ContentTransactionState::Ready,
            failure: None,
            active_snapshot: None,
            revoked_epochs: BTreeSet::new(),
            revocation_failed: false,
        })
    }

    pub fn inventory_state(&self) -> &ContentInventoryState {
        &self.inventory_state
    }

    pub fn state(&self) -> ContentTransactionState {
        self.state
    }

    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }

    pub fn current_lifetime(&self) -> Option<&ContentLifetime> {
        self.current_lifetime.as_ref()
    }

    /// Returns true ONLY when the host is in [`ContentTransactionState::Published`]
    /// and its active snapshot matches the current live [`ContentLifetime`].
    pub fn is_published(&self) -> bool {
        self.state == ContentTransactionState::Published
            && self.active_snapshot.as_ref().is_some_and(|snap| {
                self.current_lifetime
                    .as_ref()
                    .is_some_and(|live| live == snap.lifetime())
            })
    }

    /// Active published snapshot, if currently published and lifetime-valid.
    pub fn active_snapshot(&self) -> Option<&PublishedContentSnapshot> {
        if self.is_published() {
            self.active_snapshot.as_ref()
        } else {
            None
        }
    }

    /// Inspect a bound packet-path consumer by path.
    pub fn consumer(&self, path: &PacketPath) -> Option<&dyn ContentPacketPathConsumer> {
        self.consumers.get(path).map(AsRef::as_ref)
    }

    /// Rotate the host's live [`ContentLifetime`]. Any change to the lifetime
    /// (generation, profile ID, or baseline) immediately revokes any active
    /// consumers and poisons this host so stale mappings cannot survive a
    /// profile reload.
    pub fn rotate_lifetime(&mut self, new_lifetime: ContentLifetime) {
        if matches!(self.inventory_state, ContentInventoryState::Unavailable(_)) {
            self.state = ContentTransactionState::Poisoned;
            self.failure
                .get_or_insert(Error::State("content lifetime rotated"));
            return;
        }
        let changed = self
            .current_lifetime
            .as_ref()
            .is_none_or(|live| live != &new_lifetime);
        self.current_lifetime = Some(new_lifetime);
        if changed {
            if let Some(snap) = self.active_snapshot.take() {
                snap.mark_revoked();
                let epoch = snap.epoch();
                let publication_id = snap.publication_id();
                self.revoke_consumers_for_publication(epoch, publication_id, snap.bound_paths());
                self.revoked_epochs.insert(epoch);
            }
            self.state = ContentTransactionState::Poisoned;
            self.failure
                .get_or_insert(Error::State("content lifetime rotated"));
        }
    }

    /// Cleanly revoke any active epoch across all bound consumers and prevent
    /// reuse of this host instance.
    pub fn close(&mut self) {
        let _ = self.close_checked();
    }

    fn close_checked(&mut self) -> bool {
        let mut revoked_cleanly = true;
        if let Some(snap) = self.active_snapshot.take() {
            snap.mark_revoked();
            let epoch = snap.epoch();
            let publication_id = snap.publication_id();
            revoked_cleanly =
                self.revoke_consumers_for_publication(epoch, publication_id, snap.bound_paths());
            self.revoked_epochs.insert(epoch);
        }
        if self.state != ContentTransactionState::Poisoned {
            self.state = ContentTransactionState::Revoked;
        }
        revoked_cleanly
    }

    /// Close this host (revoking any active epoch across all bound consumers)
    /// and transfer single-owner control of the bound consumers to the caller
    /// for reuse in a subsequent configuration transaction.
    ///
    /// Fails closed if any consumer panicked during revocation or retains
    /// active/staged state after teardown.
    ///
    /// Callers transferring consumers that remain reachable from retained live
    /// readers—including [`crate::items::ItemEndpointHandle`],
    /// [`crate::items::ItemSemanticTranslator`],
    /// [`crate::blocks::SharedBlockPathConsumer`],
    /// [`crate::entities::EntityRuntime`],
    /// [`crate::recipes_tags::RecipesTagsEndpointHandle`], and
    /// [`crate::recipes_tags::RecipesTagsTranslator`]—must either advance
    /// `(epoch, lifetime)` or retire all retained readers and their queued work
    /// before committing the successor host. The only exception is a reader
    /// whose lookups are already scoped to the prior publication (for example,
    /// `*_for_publication` lookups or a translator that has already pinned the
    /// prior host's publication before the successor commits; an unpinned
    /// translator would otherwise pin the successor publication on its first
    /// lookup and apply it to queued work).
    pub fn into_consumers(mut self) -> Result<Vec<Box<dyn ContentPacketPathConsumer>>> {
        let revoked_cleanly = self.close_checked();
        let consumers: Vec<Box<dyn ContentPacketPathConsumer>> =
            std::mem::take(&mut self.consumers).into_values().collect();
        if self.revocation_failed
            || !revoked_cleanly
            || consumers.iter().any(|c| c.verify_clean_state().is_err())
        {
            return Err(Error::State(
                "consumer cleanup failed during host handoff; consumers retain active, staged, or uninspectable state",
            ));
        }
        Ok(consumers)
    }

    /// Revoke a specific epoch at most once across consumers bound for that epoch.
    ///
    /// - Epochs that were never staged or activated (for example, pre-commit
    ///   validation refusals) are marked revoked on the host without fanning out
    ///   `revoke_epoch` to untouched consumers.
    /// - Revoking an unrelated epoch while another epoch is currently `Published`
    ///   marks the unrelated epoch revoked without desynchronizing or tearing
    ///   down the active published epoch.
    pub fn revoke_epoch(&mut self, epoch: u64) {
        let active_snap = if self
            .active_snapshot
            .as_ref()
            .is_some_and(|snap| snap.epoch() == epoch)
        {
            self.active_snapshot.take()
        } else {
            None
        };
        let was_active = active_snap.is_some();
        if let Some(snap) = active_snap.as_ref() {
            snap.mark_revoked();
        }
        if self.revoked_epochs.insert(epoch) {
            if let Some(snap) = active_snap {
                if !snap.bound_paths.is_empty() {
                    self.revoke_consumers_for_publication(
                        epoch,
                        snap.publication_id,
                        &snap.bound_paths,
                    );
                }
            }
        }
        if was_active && self.state != ContentTransactionState::Poisoned {
            self.state = ContentTransactionState::Revoked;
        }
    }

    fn revoke_consumers_for_publication(
        &mut self,
        epoch: u64,
        publication_id: u64,
        paths: &BTreeSet<PacketPath>,
    ) -> bool {
        let mut all_clean = true;
        for path in paths {
            if let Some(consumer) = self.consumers.get_mut(path) {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    consumer.revoke_publication(epoch, publication_id);
                }))
                .is_err()
                {
                    all_clean = false;
                }
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    consumer.verify_clean_state()
                })) {
                    Ok(Ok(())) => {}
                    _ => {
                        all_clean = false;
                    }
                }
            }
        }
        if !all_clean {
            self.revocation_failed = true;
        }
        all_clean
    }

    fn rollback_consumers_for_publication(
        &mut self,
        epoch: u64,
        publication_id: u64,
        paths: &BTreeSet<PacketPath>,
    ) -> bool {
        let mut all_ok = true;
        for path in paths.iter().rev() {
            if let Some(consumer) = self.consumers.get_mut(path) {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    consumer.rollback_publication(epoch, publication_id);
                }))
                .is_err()
                {
                    self.revocation_failed = true;
                    all_ok = false;
                }
            }
        }
        all_ok
    }

    fn known_inventory_checked(&self) -> Result<&SupportedContentInventory> {
        match &self.inventory_state {
            ContentInventoryState::Unavailable(_) => {
                Err(Error::State("host content inventory is unavailable"))
            }
            ContentInventoryState::Known(inventory) => {
                if self.current_lifetime.as_ref() != Some(inventory.lifetime()) {
                    return Err(Error::State("host content lifetime rotated or mismatched"));
                }
                Ok(inventory)
            }
        }
    }
}

impl Drop for ContentTransactionHost {
    fn drop(&mut self) {
        self.close();
    }
}

impl RegistrySyncHost for ContentTransactionHost {
    type Prepared = PreparedContentBatch;

    fn supported_registries(&self) -> Result<&BTreeSet<Id>> {
        if self.state != ContentTransactionState::Ready {
            return Err(Error::State("content transaction host is not ready"));
        }
        let inventory = self.known_inventory_checked()?;
        Ok(inventory.registry_ids())
    }

    fn validate_content(
        &self,
        epoch: u64,
        snapshots: &BTreeMap<Id, Snapshot>,
    ) -> Result<Self::Prepared> {
        if self.state != ContentTransactionState::Ready {
            return Err(Error::State("content transaction host is not ready"));
        }
        if epoch == 0 {
            return Err(Error::Invalid("content transaction epoch must be non-zero"));
        }
        if self.revoked_epochs.contains(&epoch) {
            return Err(Error::State("content transaction epoch already revoked"));
        }
        let inventory = self.known_inventory_checked()?;
        let limits = inventory.limits();
        if snapshots.len() > limits.max_registries {
            return Err(Error::Limit("content transaction registries"));
        }

        // 1. Every required registry declared by the host must be present.
        for (reg_id, spec) in &inventory.registries {
            if spec.required && !snapshots.contains_key(reg_id) {
                return Err(Error::Missing(format!(
                    "required content registry {reg_id} missing from sync"
                )));
            }
        }

        // 2. Collect synced canonical entry sets per registry for cross-registry
        //    dependency closure validation.
        let mut synced_entries: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
        let publication_id = NEXT_PUBLICATION_ID.fetch_add(1, Ordering::Relaxed);
        let finalized = Arc::new(AtomicBool::new(false));
        let mut tables = BTreeMap::new();
        let mut bindings = Vec::new();
        let mut total_entries: usize = 0;

        for (reg_key, snapshot) in snapshots {
            if reg_key != &snapshot.registry {
                return Err(Error::Invalid("snapshot registry key mismatch"));
            }
            let spec = inventory.registry(reg_key).ok_or_else(|| {
                Error::UnsupportedTask(format!("unsupported content registry {reg_key}"))
            })?;
            total_entries = bounded_add(
                total_entries,
                snapshot.ids.len(),
                limits.max_total_entries,
                "content transaction total entries",
            )?;

            // Enforce both-way live consumer coverage for this registry.
            let mut has_inbound_consumer = false;
            let mut has_outbound_consumer = false;
            for path in &spec.packet_paths {
                if !self.consumers.contains_key(path) {
                    return Err(Error::Missing(format!(
                        "missing live consumer for packet path {}",
                        path.path_id
                    )));
                }
                match path.direction {
                    PacketDirection::Inbound => has_inbound_consumer = true,
                    PacketDirection::Outbound => has_outbound_consumer = true,
                }
                bindings.push((path.clone(), reg_key.clone()));
            }
            if !has_inbound_consumer || !has_outbound_consumer {
                return Err(Error::Invalid(
                    "registry lacks both inbound and outbound live consumers",
                ));
            }

            // Validate every server entry against host semantic inventory.
            let mut local_ids = BTreeMap::new();
            let mut entry_names = BTreeSet::new();
            for name in snapshot.ids.values() {
                let entry_spec = spec.entries.get(name).ok_or_else(|| {
                    Error::UnsupportedTask(format!("unsupported content entry {reg_key}::{name}"))
                })?;
                if !entry_spec.inbound_supported || !entry_spec.outbound_supported {
                    return Err(Error::UnsupportedTask(format!(
                        "one-way content entry refused: {reg_key}::{name}"
                    )));
                }
                local_ids.insert(name.clone(), entry_spec.local_id);
                entry_names.insert(name.clone());
            }

            // Validate aliases strictly against AliasPolicy.
            match &spec.alias_policy {
                AliasPolicy::RejectAll => {
                    if !snapshot.aliases.is_empty() {
                        return Err(Error::UnsupportedTask(format!(
                            "unapproved registry aliases in {reg_key}"
                        )));
                    }
                }
                AliasPolicy::ExplicitMap(allowed) => {
                    for (from, to) in &snapshot.aliases {
                        let expected_target = allowed.get(from).ok_or_else(|| {
                            Error::UnsupportedTask(format!("unapproved alias {from} in {reg_key}"))
                        })?;
                        if expected_target != to {
                            return Err(Error::Invalid("alias target does not match host policy"));
                        }
                        if !entry_names.contains(to) {
                            return Err(Error::Missing(format!(
                                "alias target {to} missing from synced {reg_key}"
                            )));
                        }
                    }
                }
            }

            // Build atomic bidirectional numeric map and verify full bijection.
            let map = RegistryMap::build(snapshot, &local_ids)?;
            let mut by_local = BTreeMap::new();
            let mut by_name = BTreeMap::new();
            for (&server_id, name) in &snapshot.ids {
                let entry_spec = &spec.entries[name];
                let local_id = map.to_local(server_id)?;
                if local_id != entry_spec.local_id || map.to_server(local_id)? != server_id {
                    return Err(Error::State("bidirectional map verification failed"));
                }
                by_local.insert(
                    local_id,
                    TranslatedEntry {
                        id: name.clone(),
                        server_id,
                        local_id,
                        semantic_fingerprint: entry_spec.semantic_fingerprint,
                    },
                );
                by_name.insert(name.clone(), local_id);
            }

            synced_entries.insert(reg_key.clone(), entry_names);
            tables.insert(
                reg_key.clone(),
                PublishedRegistryTable {
                    publication_id,
                    finalized: Arc::clone(&finalized),
                    epoch,
                    lifetime: inventory.lifetime().clone(),
                    domain: spec.domain.clone(),
                    registry: reg_key.clone(),
                    map,
                    by_local,
                    by_name,
                    aliases: snapshot.aliases.clone(),
                    packet_paths: spec.packet_paths.clone(),
                },
            );
        }

        // 3. Validate cross-registry semantic dependency closure against the
        //    actual synced server snapshots.
        for (reg_key, entry_names) in &synced_entries {
            let spec = &inventory.registries[reg_key];
            for name in entry_names {
                let entry_spec = &spec.entries[name];
                for dep in &entry_spec.dependencies {
                    let dep_entries = synced_entries.get(&dep.registry).ok_or_else(|| {
                        Error::Missing(format!(
                            "synced {reg_key}::{name} requires unsynced registry {}",
                            dep.registry
                        ))
                    })?;
                    if !dep_entries.contains(&dep.entry) {
                        return Err(Error::Missing(format!(
                            "synced {reg_key}::{name} requires missing entry {}::{}",
                            dep.registry, dep.entry
                        )));
                    }
                }
            }
        }

        bindings.sort();
        Ok(PreparedContentBatch {
            host_id: self.host_id,
            publication_id,
            finalized,
            epoch,
            lifetime: inventory.lifetime().clone(),
            tables,
            bindings,
        })
    }

    fn commit_atomically(&mut self, epoch: u64, prepared: Self::Prepared) -> Result<()> {
        if self.state != ContentTransactionState::Ready {
            return Err(Error::State("content transaction host is not ready"));
        }
        if prepared.host_id != self.host_id {
            self.state = ContentTransactionState::Poisoned;
            let err = Error::State("prepared content batch belongs to a different host");
            self.failure.get_or_insert(err.clone());
            return Err(err);
        }
        if epoch == 0 || prepared.epoch != epoch {
            self.state = ContentTransactionState::Poisoned;
            let err = Error::State("prepared content batch epoch mismatch");
            self.failure.get_or_insert(err.clone());
            return Err(err);
        }
        if self.revoked_epochs.contains(&epoch) {
            self.state = ContentTransactionState::Poisoned;
            let err = Error::State("content transaction epoch already revoked");
            self.failure.get_or_insert(err.clone());
            return Err(err);
        }
        if self.current_lifetime.as_ref() != Some(&prepared.lifetime) {
            self.state = ContentTransactionState::Poisoned;
            let err = Error::State("content lifetime rotated before commit");
            self.failure.get_or_insert(err.clone());
            return Err(err);
        }

        let PreparedContentBatch {
            host_id: _,
            publication_id,
            finalized,
            epoch: batch_epoch,
            lifetime,
            tables,
            bindings,
        } = prepared;

        let mut guard = CommitRollbackGuard::new(self, batch_epoch, publication_id);

        // Phase 1: stage every bound inbound and outbound consumer.
        for (path, reg_id) in &bindings {
            let table = match tables.get(reg_id) {
                Some(table) => table,
                None => {
                    let err = Error::State("prepared table missing during stage");
                    guard.host.failure.get_or_insert(err.clone());
                    return Err(err);
                }
            };
            if guard.host.consumers.contains_key(path) {
                guard.record_touched(path.clone());
            }
            let result = match guard.host.consumers.get_mut(path) {
                Some(consumer) => consumer.stage(batch_epoch, table),
                None => Err(Error::Missing(format!(
                    "consumer missing during stage for {}",
                    path.path_id
                ))),
            };
            if let Err(err) = result {
                guard.host.failure.get_or_insert(err.clone());
                return Err(err);
            }
        }

        // Phase 2: activate every staged consumer atomically.
        for (path, _) in &bindings {
            let result = match guard.host.consumers.get_mut(path) {
                Some(consumer) => consumer.activate(batch_epoch),
                None => Err(Error::Missing(format!(
                    "consumer missing during activate for {}",
                    path.path_id
                ))),
            };
            if let Err(err) = result {
                guard.host.failure.get_or_insert(err.clone());
                return Err(err);
            }
        }

        // Phase 3: verify activated state across all bound consumers while
        // rollback backups are still intact under `guard`. Any error or panic
        // here rolls back in reverse order and restores incumbent tables on
        // shared endpoints.
        for (path, _) in &bindings {
            let result = match guard.host.consumers.get(path) {
                Some(consumer) => consumer.verify_activated(batch_epoch, publication_id),
                None => Err(Error::Missing(format!(
                    "consumer missing during verify_activated for {}",
                    path.path_id
                ))),
            };
            if let Err(err) = result {
                guard.host.failure.get_or_insert(err.clone());
                return Err(err);
            }
        }

        // Classify each bound consumer ONCE while `guard` is still armed so:
        // (1) any panic in a custom `is_builtin_endpoint()` override triggers
        //     full rollback, revocation, and poisoning via `guard`'s Drop;
        // (2) every consumer is dispatched to `verify_finalized` exactly once
        //     (custom consumers first, built-in host endpoints last) even if a
        //     custom override would otherwise be non-deterministic.
        let mut custom_verify_paths = Vec::new();
        let mut builtin_verify_paths = Vec::new();
        for (path, _) in &bindings {
            if let Some(consumer) = guard.host.consumers.get(path) {
                if consumer.is_builtin_endpoint() {
                    builtin_verify_paths.push(path.clone());
                } else {
                    custom_verify_paths.push(path.clone());
                }
            }
        }
        let bound_paths: BTreeSet<PacketPath> =
            bindings.into_iter().map(|(path, _)| path).collect();
        let finalize_paths = bound_paths.clone();
        guard.disarm();
        let mut finalize_panic: Option<Box<dyn std::any::Any + Send>> = None;
        let mut finalize_err: Option<Error> = None;
        for path in &finalize_paths {
            if let Some(consumer) = self.consumers.get_mut(path) {
                if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    consumer.finalize_commit(batch_epoch);
                })) {
                    finalize_panic = Some(payload);
                    break;
                }
            }
        }
        // Pass 1: verify custom consumers before acquiring the built-in
        // publication gate so custom callbacks cannot deadlock re-entrant hosts.
        if finalize_panic.is_none() {
            for path in &custom_verify_paths {
                if let Some(consumer) = self.consumers.get(path) {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        consumer.verify_finalized(batch_epoch, publication_id)
                    })) {
                        Ok(Ok(())) => {}
                        Ok(Err(err)) => {
                            finalize_err = Some(err);
                            break;
                        }
                        Err(payload) => {
                            finalize_panic = Some(payload);
                            break;
                        }
                    }
                }
            }
        }
        // Pass 2: first run every built-in-classified consumer's own
        // `verify_finalized` (holding zero locks) so no downstream wrapper can
        // bypass its own verifier by forwarding an inner built-in lock. Then
        // collect crate-owned shared endpoint mutexes (under `catch_unwind`),
        // acquire the full lock set atomically without ever blocking while
        // holding a partial lock set, re-verify every crate-owned shared
        // endpoint under its held `MutexGuard`, publish `finalized`, and
        // install the host snapshot before releasing the stdlib `MutexGuard`s.
        if finalize_panic.is_none() && finalize_err.is_none() {
            for path in &builtin_verify_paths {
                if let Some(consumer) = self.consumers.get(path) {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        consumer.verify_finalized(batch_epoch, publication_id)
                    })) {
                        Ok(Ok(())) => {}
                        Ok(Err(err)) => {
                            finalize_err = Some(err);
                            break;
                        }
                        Err(payload) => {
                            finalize_panic = Some(payload);
                            break;
                        }
                    }
                }
            }
            let mut shared_locks: Vec<(usize, BuiltinPublicationLock<'_>)> = Vec::new();
            let mut locked_paths: BTreeSet<PacketPath> = BTreeSet::new();
            let mut seen_mutex_addrs: BTreeSet<usize> = BTreeSet::new();
            if finalize_panic.is_none() && finalize_err.is_none() {
                for path in &builtin_verify_paths {
                    if let Some(consumer) = self.consumers.get(path) {
                        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            consumer.builtin_publication_lock()
                        })) {
                            Ok(Some(lock)) => {
                                let addr = lock.mutex_addr();
                                if !seen_mutex_addrs.insert(addr) {
                                    finalize_err = Some(Error::State(
                                        "duplicate built-in publication lock identity",
                                    ));
                                    break;
                                }
                                locked_paths.insert(path.clone());
                                shared_locks.push((addr, lock));
                            }
                            Ok(None) => {}
                            Err(payload) => {
                                finalize_panic = Some(payload);
                                break;
                            }
                        }
                    }
                }
            }
            let mut committed = false;
            if finalize_panic.is_none() && finalize_err.is_none() {
                shared_locks.sort_by_key(|(addr, _)| *addr);
                let ordered_locks: Vec<BuiltinPublicationLock<'_>> =
                    shared_locks.into_iter().map(|(_, lock)| lock).collect();
                match acquire_all_builtin_publication_locks(&ordered_locks) {
                    Ok(mut held_guards) => {
                        for guard in &held_guards {
                            if let Err(err) = guard.verify_finalized(batch_epoch, publication_id) {
                                finalize_err = Some(err);
                                break;
                            }
                        }
                        if finalize_err.is_none() {
                            // Only expose the committed tables to concurrent
                            // readers once every consumer has completed
                            // `finalize_commit` and `verify_finalized` cleanly,
                            // and install the host snapshot before releasing
                            // the crate-owned stdlib `MutexGuard`s.
                            finalized.store(true, Ordering::Release);
                            for guard in &mut held_guards {
                                guard.prune_settled_backups();
                            }
                            if let Some(old) =
                                self.active_snapshot.replace(PublishedContentSnapshot {
                                    publication_id,
                                    revoked: Arc::new(AtomicBool::new(false)),
                                    epoch: batch_epoch,
                                    lifetime,
                                    tables,
                                    bound_paths,
                                })
                            {
                                old.mark_revoked();
                            }
                            self.state = ContentTransactionState::Published;
                            committed = true;
                        }
                        drop(held_guards);
                    }
                    Err(err) => {
                        finalize_err = Some(err);
                    }
                }
            }
            if committed {
                for path in &finalize_paths {
                    if locked_paths.contains(path) {
                        continue;
                    }
                    if let Some(consumer) = self.consumers.get_mut(path) {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            consumer.prune_settled_backups();
                        }));
                    }
                }
                return Ok(());
            }
        }
        if let Some(payload) = finalize_panic {
            if let Some(old) = self.active_snapshot.take() {
                old.mark_revoked();
            }
            let _ = self.rollback_consumers_for_publication(
                batch_epoch,
                publication_id,
                &finalize_paths,
            );
            self.revoked_epochs.insert(batch_epoch);
            self.state = ContentTransactionState::Poisoned;
            std::panic::resume_unwind(payload);
        }
        let err = finalize_err.unwrap_or(Error::State("commit finalization failed"));
        if let Some(old) = self.active_snapshot.take() {
            old.mark_revoked();
        }
        let _ =
            self.rollback_consumers_for_publication(batch_epoch, publication_id, &finalize_paths);
        self.revoked_epochs.insert(batch_epoch);
        self.state = ContentTransactionState::Poisoned;
        self.failure.get_or_insert(err.clone());
        Err(err)
    }

    fn clear_epoch(&mut self, epoch: u64) {
        self.revoke_epoch(epoch);
        if self.state != ContentTransactionState::Published {
            self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{BlockCatalog, BlockDefinition, BlockPathConsumer, ServerStateLayout};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn acquire_all_builtin_publication_locks_drops_item_lock_on_fixed_item_before_block_contention()
    {
        let item_path =
            PacketPath::new(ContentDomain::Item, PacketDirection::Inbound, "ut:item").unwrap();
        let blk_path =
            PacketPath::new(ContentDomain::Block, PacketDirection::Inbound, "ut:blk").unwrap();
        let air_def = BlockDefinition::new("minecraft:air", 0, 0, vec![], true, None).unwrap();
        let catalog = BlockCatalog::new(vec![air_def]).unwrap();

        let item_mutex = Arc::new(Mutex::new(PacketPathEndpoint::new(item_path)));
        let blk_mutex = Arc::new(Mutex::new(
            BlockPathConsumer::new(
                blk_path,
                catalog,
                ServerStateLayout::ContiguousByServerBlockId,
            )
            .unwrap(),
        ));

        let (reader_holding_block_tx, reader_holding_block_rx) = mpsc::sync_channel::<()>(1);
        let (attempting_block_tx, attempting_block_rx) = mpsc::sync_channel::<()>(1);
        let (done_tx, done_rx) = mpsc::sync_channel::<&'static str>(2);
        let done_r = done_tx.clone();

        let reader_item = Arc::clone(&item_mutex);
        let reader_blk = Arc::clone(&blk_mutex);
        let reader = std::thread::spawn(move || {
            let _blk_guard = reader_blk.lock().unwrap();
            reader_holding_block_tx.send(()).unwrap();
            // Wait deterministically until the committer holds `item_mutex` and
            // is attempting to acquire `blk_mutex` (index 1 in fixed order).
            attempting_block_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("committer should reach block lock attempt while holding item lock");
            // Would deterministically deadlock if committer blocked on
            // `blk_mutex` while retaining `item_mutex`.
            let _item_guard = reader_item.lock().unwrap();
            drop(_item_guard);
            drop(_blk_guard);
            done_r.send("reader").unwrap();
        });

        let commit_item = Arc::clone(&item_mutex);
        let commit_blk = Arc::clone(&blk_mutex);
        let committer = std::thread::spawn(move || {
            reader_holding_block_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("reader should hold block mutex first");
            // Fixed item-before-block order regardless of heap addresses.
            let locks = [
                BuiltinPublicationLock::packet_path(commit_item.as_ref()),
                BuiltinPublicationLock::block(commit_blk.as_ref()),
            ];
            let mut signaled = false;
            let guards = acquire_all_builtin_publication_locks_with_hook(&locks, |idx| {
                if idx == 1 && !signaled {
                    signaled = true;
                    attempting_block_tx.send(()).unwrap();
                }
            })
            .unwrap();
            assert_eq!(guards.len(), 2);
            drop(guards);
            done_tx.send("committer").unwrap();
        });

        for _ in 0..2 {
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("fixed item-before-block contention must not deadlock");
        }
        reader.join().unwrap();
        committer.join().unwrap();
    }

    fn test_item_and_block_specs(
        item_in: PacketPath,
        item_out: PacketPath,
        blk_in: PacketPath,
        blk_out: PacketPath,
    ) -> (SupportedRegistrySpec, SupportedRegistrySpec, BlockCatalog) {
        let item_entry =
            ContentEntrySpec::both_ways("minecraft:stone", 1, 1001, "item-v1").unwrap();
        let item_spec = SupportedRegistrySpec::new(
            ContentDomain::Item,
            true,
            vec![item_in, item_out],
            vec![item_entry],
            AliasPolicy::RejectAll,
        )
        .unwrap();
        let air_def = BlockDefinition::new("minecraft:air", 0, 0, vec![], true, None).unwrap();
        let blk_fp = air_def.semantic_fingerprint();
        let catalog = BlockCatalog::new(vec![air_def]).unwrap();
        let blk_entry = ContentEntrySpec::both_ways("minecraft:air", 0, blk_fp, "blk-v1").unwrap();
        let blk_spec = SupportedRegistrySpec::new(
            ContentDomain::Block,
            true,
            vec![blk_in, blk_out],
            vec![blk_entry],
            AliasPolicy::RejectAll,
        )
        .unwrap();
        (item_spec, blk_spec, catalog)
    }

    fn test_item_and_block_snapshots() -> BTreeMap<Id, Snapshot> {
        let mut snaps = BTreeMap::new();
        let item_reg = Id::parse("minecraft:item").unwrap();
        snaps.insert(
            item_reg.clone(),
            Snapshot {
                registry: item_reg,
                ids: BTreeMap::from([(1, Id::parse("minecraft:stone").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );
        let blk_reg = Id::parse("minecraft:block").unwrap();
        snaps.insert(
            blk_reg.clone(),
            Snapshot {
                registry: blk_reg,
                ids: BTreeMap::from([(0, Id::parse("minecraft:air").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );
        snaps
    }

    #[test]
    fn non_locked_builtin_endpoints_prune_settled_backups_at_commit_time() {
        let item_in = PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "ut:nl_item_in",
        )
        .unwrap();
        let item_out = PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "ut:nl_item_out",
        )
        .unwrap();
        let blk_in = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "ut:nl_blk_in",
        )
        .unwrap();
        let blk_out = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "ut:nl_blk_out",
        )
        .unwrap();
        let (item_spec, blk_spec, catalog) = test_item_and_block_specs(
            item_in.clone(),
            item_out.clone(),
            blk_in.clone(),
            blk_out.clone(),
        );
        let lifetime = ContentLifetime::new("1.21.1", 767, "21.1.248", 1, "nl-prune").unwrap();
        let inventory = SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![item_spec, blk_spec],
        )
        .unwrap();

        // Plain PacketPathEndpoint and BlockPathConsumer are built-in endpoints
        // with `builtin_publication_lock() == None`.
        let item_in_ep = PacketPathEndpoint::new(item_in.clone());
        let item_out_ep = PacketPathEndpoint::new(item_out.clone());
        let blk_in_ep = BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap();
        let blk_out_ep = BlockPathConsumer::new(
            blk_out.clone(),
            catalog,
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap();
        assert!(item_in_ep.is_builtin_endpoint());
        assert!(item_in_ep.builtin_publication_lock().is_none());
        assert!(blk_in_ep.is_builtin_endpoint());
        assert!(blk_in_ep.builtin_publication_lock().is_none());

        let mut host = ContentTransactionHost::new(
            inventory.clone(),
            vec![
                Box::new(item_in_ep),
                Box::new(item_out_ep),
                Box::new(blk_in_ep),
                Box::new(blk_out_ep),
            ],
        )
        .unwrap();
        let snaps = test_item_and_block_snapshots();

        // Even after a single commit, `finalize_commit` pushed the active
        // publication's backup into `finalized_rollback_backups` before
        // `finalized.store(true)`. Without post-commit pruning of non-locked
        // built-in endpoints, length would remain 1 here.
        let staged = host.validate_content(1, &snaps).unwrap();
        host.commit_atomically(1, staged).unwrap();
        for path in [&item_in, &item_out, &blk_in, &blk_out] {
            assert_eq!(
                host.consumer(path)
                    .unwrap()
                    .finalized_rollback_backups_len_for_test(),
                0,
                "non-locked built-in endpoint {path:?} retained settled backup after commit"
            );
        }

        // Reusing handed-off consumers across a second commit also leaves zero
        // settled backups retained.
        let consumers = host.into_consumers().unwrap();
        let mut host2 = ContentTransactionHost::new(inventory, consumers).unwrap();
        let staged2 = host2.validate_content(2, &snaps).unwrap();
        host2.commit_atomically(2, staged2).unwrap();
        for path in [&item_in, &item_out, &blk_in, &blk_out] {
            assert_eq!(
                host2
                    .consumer(path)
                    .unwrap()
                    .finalized_rollback_backups_len_for_test(),
                0,
                "non-locked built-in endpoint {path:?} retained settled backup after commit 2"
            );
        }
    }

    #[test]
    fn verify_clean_state_rejects_idle_consumer_with_residual_rollback_backups() {
        use crate::blocks::SharedBlockPathConsumer;
        use crate::items::ItemEndpointHandle;
        use crate::recipes_tags::RecipesTagsEndpointHandle;

        let item_in = PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "ut:res_item_in",
        )
        .unwrap();
        let item_out = PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Outbound,
            "ut:res_item_out",
        )
        .unwrap();
        let blk_in = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Inbound,
            "ut:res_blk_in",
        )
        .unwrap();
        let blk_out = PacketPath::new(
            ContentDomain::Block,
            PacketDirection::Outbound,
            "ut:res_blk_out",
        )
        .unwrap();
        let rec_in = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Inbound,
            "ut:res_rec_in",
        )
        .unwrap();
        let rec_out = PacketPath::new(
            ContentDomain::RecipeType,
            PacketDirection::Outbound,
            "ut:res_rec_out",
        )
        .unwrap();
        let (item_spec, blk_spec, catalog) = test_item_and_block_specs(
            item_in.clone(),
            item_out.clone(),
            blk_in.clone(),
            blk_out.clone(),
        );
        let rec_entry =
            ContentEntrySpec::both_ways("minecraft:crafting", 1, 3001, "rec-v1").unwrap();
        let rec_spec = SupportedRegistrySpec::new(
            ContentDomain::RecipeType,
            true,
            vec![rec_in.clone(), rec_out.clone()],
            vec![rec_entry],
            AliasPolicy::RejectAll,
        )
        .unwrap();
        let lifetime = ContentLifetime::new("1.21.1", 767, "21.1.248", 1, "res-clean").unwrap();
        let inventory = SupportedContentInventory::new(
            lifetime.clone(),
            ContentTransactionLimits::default(),
            vec![item_spec.clone(), blk_spec, rec_spec],
        )
        .unwrap();

        let mut snaps = test_item_and_block_snapshots();
        let rec_reg = Id::parse("minecraft:recipe_type").unwrap();
        snaps.insert(
            rec_reg.clone(),
            Snapshot {
                registry: rec_reg,
                ids: BTreeMap::from([(1, Id::parse("minecraft:crafting").unwrap())]),
                aliases: BTreeMap::new(),
            },
        );

        let mint_tables = |epoch: u64| {
            let dummy_inv = inventory.clone();
            let mut h = ContentTransactionHost::new(
                dummy_inv,
                vec![
                    Box::new(PacketPathEndpoint::new(item_in.clone())),
                    Box::new(PacketPathEndpoint::new(item_out.clone())),
                    Box::new(
                        BlockPathConsumer::new(
                            blk_in.clone(),
                            catalog.clone(),
                            ServerStateLayout::ContiguousByServerBlockId,
                        )
                        .unwrap(),
                    ),
                    Box::new(
                        BlockPathConsumer::new(
                            blk_out.clone(),
                            catalog.clone(),
                            ServerStateLayout::ContiguousByServerBlockId,
                        )
                        .unwrap(),
                    ),
                    Box::new(PacketPathEndpoint::new(rec_in.clone())),
                    Box::new(PacketPathEndpoint::new(rec_out.clone())),
                ],
            )
            .unwrap();
            let staged = h.validate_content(epoch, &snaps).unwrap();
            h.commit_atomically(epoch, staged).unwrap();
            let snap = h.active_snapshot().unwrap();
            let mut t_item = snap
                .table(&Id::parse("minecraft:item").unwrap())
                .unwrap()
                .clone();
            let mut t_blk = snap
                .table(&Id::parse("minecraft:block").unwrap())
                .unwrap()
                .clone();
            let mut t_rec = snap
                .table(&Id::parse("minecraft:recipe_type").unwrap())
                .unwrap()
                .clone();
            let flag_item = Arc::new(AtomicBool::new(false));
            let flag_blk = Arc::new(AtomicBool::new(false));
            let flag_rec = Arc::new(AtomicBool::new(false));
            t_item.finalized = Arc::clone(&flag_item);
            t_blk.finalized = Arc::clone(&flag_blk);
            t_rec.finalized = Arc::clone(&flag_rec);
            ((t_item, flag_item), (t_blk, flag_blk), (t_rec, flag_rec))
        };

        let ((item1, item1_flag), (blk1, blk1_flag), (rec1, rec1_flag)) = mint_tables(1);
        let ((item2, item2_flag), (blk2, blk2_flag), (rec2, rec2_flag)) = mint_tables(2);

        let make_residual_idle = |c: &mut dyn ContentPacketPathConsumer,
                                  t1: &PublishedRegistryTable,
                                  t2: &PublishedRegistryTable| {
            c.stage(1, t1).unwrap();
            c.activate(1).unwrap();
            c.finalize_commit(1);
            c.stage(2, t2).unwrap();
            c.activate(2).unwrap();
            c.revoke_publication(2, t2.publication_id());
            assert_eq!(c.active_epoch(), None);
            assert!(!c.has_staged());
            assert_eq!(c.finalized_rollback_backups_len_for_test(), 1);
            assert!(matches!(c.verify_clean_state(), Err(Error::State(_))));
        };

        // 1. Plain PacketPathEndpoint (rejects until explicitly pruned/revoked)
        let mut plain_item = PacketPathEndpoint::new(item_in);
        make_residual_idle(&mut plain_item, &item1, &item2);
        let inv_item = SupportedContentInventory::new(
            lifetime,
            ContentTransactionLimits::default(),
            vec![item_spec],
        )
        .unwrap();
        assert!(matches!(
            ContentTransactionHost::new(
                inv_item,
                vec![
                    Box::new(plain_item.clone()),
                    Box::new(PacketPathEndpoint::new(item_out)),
                ],
            ),
            Err(Error::State(_))
        ));
        item1_flag.store(true, Ordering::Release);
        assert!(matches!(
            plain_item.verify_clean_state(),
            Err(Error::State(_))
        ));
        plain_item.prune_settled_backups();
        assert!(plain_item.verify_clean_state().is_ok());

        // Residual rollback_backup with active == None must also fail verify_clean_state.
        plain_item.rollback_backup =
            Some((1, item1.publication_id(), Arc::clone(&item1_flag), None));
        assert!(matches!(
            plain_item.verify_clean_state(),
            Err(Error::State(_))
        ));
        plain_item.rollback_backup = None;
        assert!(plain_item.verify_clean_state().is_ok());

        // 2. Plain BlockPathConsumer
        let mut plain_blk = BlockPathConsumer::new(
            blk_in.clone(),
            catalog.clone(),
            ServerStateLayout::ContiguousByServerBlockId,
        )
        .unwrap();
        make_residual_idle(&mut plain_blk, &blk1, &blk2);
        blk1_flag.store(true, Ordering::Release);
        assert!(matches!(
            plain_blk.verify_clean_state(),
            Err(Error::State(_))
        ));
        plain_blk.prune_settled_backups();
        assert!(plain_blk.verify_clean_state().is_ok());

        // 3. Shared handles prune settled backups inside verify_clean_state() ONLY when idle.
        let check_shared_idle_gate =
            |make_handle: &dyn Fn() -> Box<dyn ContentPacketPathConsumer>,
             t1: &PublishedRegistryTable,
             f1: &AtomicBool,
             t2: &PublishedRegistryTable,
             f2: &AtomicBool| {
                // (a) Active handle with two settled finalized_rollback_backups must NOT prune.
                f1.store(false, Ordering::Release);
                f2.store(false, Ordering::Release);
                let mut active_h = make_handle();
                active_h.stage(1, t1).unwrap();
                active_h.activate(1).unwrap();
                active_h.finalize_commit(1);
                active_h.stage(2, t2).unwrap();
                active_h.activate(2).unwrap();
                active_h.finalize_commit(2);
                f1.store(true, Ordering::Release);
                f2.store(true, Ordering::Release);
                assert!(active_h.active_epoch().is_some());
                assert_eq!(active_h.finalized_rollback_backups_len_for_test(), 2);
                assert!(matches!(
                    active_h.verify_clean_state(),
                    Err(Error::State(_))
                ));
                assert_eq!(active_h.finalized_rollback_backups_len_for_test(), 2);

                // (b) Idle handle with 1 settled backup and a staged table must NOT prune
                // until rollback(2) clears the staged table.
                f1.store(false, Ordering::Release);
                f2.store(false, Ordering::Release);
                let mut staged_h = make_handle();
                make_residual_idle(staged_h.as_mut(), t1, t2);
                f1.store(true, Ordering::Release);
                staged_h.stage(2, t2).unwrap();
                assert_eq!(staged_h.active_epoch(), None);
                assert!(staged_h.has_staged());
                assert!(matches!(
                    staged_h.verify_clean_state(),
                    Err(Error::State(_))
                ));
                assert_eq!(staged_h.finalized_rollback_backups_len_for_test(), 1);
                staged_h.rollback(2);
                assert!(!staged_h.has_staged());
                assert!(staged_h.verify_clean_state().is_ok());
                assert_eq!(staged_h.finalized_rollback_backups_len_for_test(), 0);
            };

        check_shared_idle_gate(
            &|| Box::new(ItemEndpointHandle::new(item_in_path_for_test())),
            &item1,
            &item1_flag,
            &item2,
            &item2_flag,
        );
        check_shared_idle_gate(
            &|| {
                Box::new(SharedBlockPathConsumer::new(
                    BlockPathConsumer::new(
                        blk_in.clone(),
                        catalog.clone(),
                        ServerStateLayout::ContiguousByServerBlockId,
                    )
                    .unwrap(),
                ))
            },
            &blk1,
            &blk1_flag,
            &blk2,
            &blk2_flag,
        );
        check_shared_idle_gate(
            &|| Box::new(RecipesTagsEndpointHandle::new(rec_in.clone())),
            &rec1,
            &rec1_flag,
            &rec2,
            &rec2_flag,
        );
    }

    fn item_in_path_for_test() -> PacketPath {
        PacketPath::new(
            ContentDomain::Item,
            PacketDirection::Inbound,
            "ut:res_item_in",
        )
        .unwrap()
    }
}
