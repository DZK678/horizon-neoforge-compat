//! Resource and datapack semantic parity (`GOAL.md` step 24, `resource-semantics`).
//!
//! Targets exact baseline MC 1.21.1 / protocol 767 / NeoForge 21.1.248 only.
//!
//! Core safety principle: **a matching hash or pack name is never enough**.
//! - Known packs (`minecraft:select_known_packs`) may only be claimed when the
//!   host holds an explicit, lifetime-bound [`HostResourceSemanticsInventory`]
//!   certifying every semantic domain in the pack (both root domains and any
//!   format-48-active overlays), plus non-zero SHA-256 archive provenance and
//!   satisfied Step 19 content dependencies.
//! - Omitted entries (`data: None`) in `minecraft:registry_data` resolve
//!   strictly from claimed certified known packs in deterministic stack order
//!   (later claimed packs override earlier ones). Unclaimed, missing, or
//!   unvalidated entries fail closed and poison the epoch.
//! - Resource packs (`minecraft:resource_pack_push` / `_pop` / response in
//!   both `Configuration` and `Play`) enforce URL hygiene, SHA-1/SHA-256
//!   verification, MC 1.21.1 pack format `34` and overlay semantics, full
//!   asset-domain attestation, live non-revoked Step 19 content-reference
//!   checks, and optional custom semantic validation before emitting
//!   `SuccessfullyLoaded`. Any semantic or apply failure emits `FailedReload`
//!   (never `SuccessfullyLoaded`); required pack failures poison and revoke
//!   the entire epoch.
//! - Production finish refusals remain untouched. This module produces
//!   task-local evidence only and never authorizes entering play.

use crate::{
    codec::{Id, Phase},
    content_transaction::{ContentDependency, ContentLifetime, PublishedContentSnapshot},
    items::{
        decode_nbt_value, encode_nbt_value, ComponentWireReader, ComponentWireWriter, ItemNbt,
        NbtBudget,
    },
    recipes_tags::Sha256Hasher,
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

// ============================================================================
// Baseline constants and hard local ceilings
// ============================================================================

/// Exact Minecraft 1.21.1 resource-pack `pack_format`.
pub const RESOURCE_PACK_FORMAT_1_21_1: u32 = 34;
/// Exact Minecraft 1.21.1 data-pack `pack_format`.
pub const DATA_PACK_FORMAT_1_21_1: u32 = 48;

/// Vanilla 1.21.1 core known-pack namespace.
pub const VANILLA_CORE_PACK_NAMESPACE: &str = "minecraft";
/// Vanilla 1.21.1 core known-pack identifier.
pub const VANILLA_CORE_PACK_ID: &str = "core";
/// Vanilla 1.21.1 core known-pack version.
pub const VANILLA_CORE_PACK_VERSION: &str = "1.21.1";

/// Hard ceiling on known packs in one wire packet or host inventory.
pub const MAX_KNOWN_PACKS: usize = 256;
/// Hard ceiling on byte length of each known-pack string field.
pub const MAX_KNOWN_PACK_FIELD_BYTES: usize = 256;
/// Hard ceiling on semantic domain claims per inventory or pack.
pub const MAX_PACK_DOMAIN_CLAIMS: usize = 128;
/// Hard ceiling on local dynamic registries provided by one certified known pack.
pub const MAX_PACK_LOCAL_REGISTRIES: usize = 64;
/// Hard ceiling on local entries per registry inside one certified known pack.
pub const MAX_PACK_LOCAL_ENTRIES_PER_REGISTRY: usize = 4_096;
/// Hard ceiling on total local entries across all registries in one certified known pack.
pub const MAX_PACK_TOTAL_LOCAL_ENTRIES: usize = 16_384;
/// Hard ceiling on `minecraft:registry_data` packets accepted in one epoch.
pub const MAX_REGISTRY_DATA_PACKETS_PER_EPOCH: usize = 64;
/// Hard ceiling on entries in one `minecraft:registry_data` packet.
pub const MAX_REGISTRY_DATA_ENTRIES_PER_PACKET: usize = 4_096;
/// Hard ceiling on aggregate `minecraft:registry_data` entries in one epoch.
pub const MAX_REGISTRY_DATA_TOTAL_ENTRIES: usize = 16_384;
/// Hard ceiling on resource-pack URL length in UTF-8 bytes.
pub const MAX_RESOURCE_PACK_URL_BYTES: usize = 2_048;
/// Exact MC 1.21.1 SHA-1 hex digest length for `resource_pack_push.hash`.
pub const MAX_RESOURCE_PACK_HASH_LEN: usize = 40;
/// Hard ceiling on simultaneously tracked (pending + active) resource packs.
pub const MAX_ACTIVE_RESOURCE_PACKS: usize = 64;
/// Hard ceiling on `minecraft:resource_pack_push` events accepted in one epoch.
pub const MAX_RESOURCE_PACK_EVENTS_PER_EPOCH: usize = 128;
/// Hard ceiling on asset entries in one resource-pack archive descriptor.
pub const MAX_RESOURCE_PACK_ASSETS: usize = 4_096;
/// Hard ceiling on overlays declared in one pack's metadata.
pub const MAX_RESOURCE_PACK_OVERLAYS: usize = 32;
/// Hard ceiling on raw resource-pack archive bytes verified in memory (16 MiB).
pub const MAX_RESOURCE_PACK_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
/// Hard ceiling on aggregate active resource-pack archive bytes retained in one epoch (64 MiB).
pub const MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES: usize = 64 * 1024 * 1024;
/// Hard ceiling on decoded/encoded Step 24 wire packet bytes (1 MiB).
pub const MAX_PACKET_BYTES: usize = 1_048_576;
/// Hard ceiling on byte length of host audit tags.
pub const MAX_AUDIT_TAG_BYTES: usize = 128;
/// Hard ceiling on relative asset path length in bytes.
pub const MAX_ASSET_PATH_BYTES: usize = 256;
/// Hard ceiling on overlay directory name length in bytes.
pub const MAX_OVERLAY_DIR_BYTES: usize = 128;

/// Cap initial `Vec::with_capacity` allocations on untrusted wire counts.
const MAX_INITIAL_WIRE_CAPACITY: usize = 256;

/// Built-in NeoForge 21.1.248 custom model loader IDs.
pub const BUILTIN_NEOFORGE_MODEL_LOADERS: &[&str] = &[
    "neoforge:elements",
    "neoforge:obj",
    "neoforge:composite",
    "neoforge:fluid_container",
    "neoforge:separate_transforms",
    "neoforge:item_layers",
    "neoforge:empty",
];

fn bounded_wire_capacity(count: usize, remaining_bytes: usize) -> usize {
    count.min(remaining_bytes).min(MAX_INITIAL_WIRE_CAPACITY)
}

fn bounded_add(current: usize, added: usize, max: usize, label: &'static str) -> Result<usize> {
    current
        .checked_add(added)
        .filter(|n| *n <= max)
        .ok_or(Error::Limit(label))
}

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

fn validate_namespace(value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(Error::Invalid("known pack namespace"));
    }
    if value.len() > MAX_KNOWN_PACK_FIELD_BYTES {
        return Err(Error::Limit("known pack namespace"));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
    {
        return Err(Error::Invalid("known pack namespace"));
    }
    Ok(())
}

fn validate_safe_relative_path(path: &str, max_bytes: usize, label: &'static str) -> Result<()> {
    if path.is_empty() {
        return Err(Error::Invalid(label));
    }
    if path.len() > max_bytes {
        return Err(Error::Limit(label));
    }
    if path
        .bytes()
        .any(|b| !b.is_ascii_graphic() || b == b'\\' || b == b':')
    {
        return Err(Error::Invalid(label));
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(Error::Invalid(label));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Error::Invalid(label));
        }
    }
    Ok(())
}

fn validate_overlay_dir(dir: &str) -> Result<()> {
    validate_safe_relative_path(dir, MAX_OVERLAY_DIR_BYTES, "pack overlay directory")
}

/// Local safety limits and fail-closed policy toggles for Step 24.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceSemanticsLimits {
    pub max_known_packs: usize,
    pub max_domain_claims: usize,
    pub max_pack_local_registries: usize,
    pub max_pack_local_entries_per_registry: usize,
    pub max_pack_total_local_entries: usize,
    pub max_registry_data_packets_per_epoch: usize,
    pub max_registry_data_entries_per_packet: usize,
    pub max_registry_data_total_entries: usize,
    pub max_resource_pack_url_bytes: usize,
    pub max_active_resource_packs: usize,
    pub max_resource_pack_events_per_epoch: usize,
    pub max_resource_pack_assets: usize,
    pub max_resource_pack_overlays: usize,
    pub max_resource_pack_archive_bytes: usize,
    pub max_active_resource_pack_total_bytes: usize,
    pub max_packet_bytes: usize,
    /// Fail closed by default: empty SHA-1 hash is refused unless explicitly opted in.
    pub allow_unhashed_resource_packs: bool,
    /// Fail closed by default: only `https://` URLs are allowed unless explicitly opted in.
    pub allow_http_resource_pack_urls: bool,
    /// When `true`, semantic rejection of an optional resource pack poisons the epoch too.
    pub fail_epoch_on_optional_pack_semantic_rejection: bool,
}

impl Default for ResourceSemanticsLimits {
    fn default() -> Self {
        Self {
            max_known_packs: MAX_KNOWN_PACKS,
            max_domain_claims: MAX_PACK_DOMAIN_CLAIMS,
            max_pack_local_registries: MAX_PACK_LOCAL_REGISTRIES,
            max_pack_local_entries_per_registry: MAX_PACK_LOCAL_ENTRIES_PER_REGISTRY,
            max_pack_total_local_entries: MAX_PACK_TOTAL_LOCAL_ENTRIES,
            max_registry_data_packets_per_epoch: MAX_REGISTRY_DATA_PACKETS_PER_EPOCH,
            max_registry_data_entries_per_packet: MAX_REGISTRY_DATA_ENTRIES_PER_PACKET,
            max_registry_data_total_entries: MAX_REGISTRY_DATA_TOTAL_ENTRIES,
            max_resource_pack_url_bytes: MAX_RESOURCE_PACK_URL_BYTES,
            max_active_resource_packs: MAX_ACTIVE_RESOURCE_PACKS,
            max_resource_pack_events_per_epoch: MAX_RESOURCE_PACK_EVENTS_PER_EPOCH,
            max_resource_pack_assets: MAX_RESOURCE_PACK_ASSETS,
            max_resource_pack_overlays: MAX_RESOURCE_PACK_OVERLAYS,
            max_resource_pack_archive_bytes: MAX_RESOURCE_PACK_ARCHIVE_BYTES,
            max_active_resource_pack_total_bytes: MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES,
            max_packet_bytes: MAX_PACKET_BYTES,
            allow_unhashed_resource_packs: false,
            allow_http_resource_pack_urls: false,
            fail_epoch_on_optional_pack_semantic_rejection: false,
        }
    }
}

impl ResourceSemanticsLimits {
    pub fn validate(&self) -> Result<()> {
        let checks = [
            (self.max_known_packs, MAX_KNOWN_PACKS, "max_known_packs"),
            (
                self.max_domain_claims,
                MAX_PACK_DOMAIN_CLAIMS,
                "max_domain_claims",
            ),
            (
                self.max_pack_local_registries,
                MAX_PACK_LOCAL_REGISTRIES,
                "max_pack_local_registries",
            ),
            (
                self.max_pack_local_entries_per_registry,
                MAX_PACK_LOCAL_ENTRIES_PER_REGISTRY,
                "max_pack_local_entries_per_registry",
            ),
            (
                self.max_pack_total_local_entries,
                MAX_PACK_TOTAL_LOCAL_ENTRIES,
                "max_pack_total_local_entries",
            ),
            (
                self.max_registry_data_packets_per_epoch,
                MAX_REGISTRY_DATA_PACKETS_PER_EPOCH,
                "max_registry_data_packets_per_epoch",
            ),
            (
                self.max_registry_data_entries_per_packet,
                MAX_REGISTRY_DATA_ENTRIES_PER_PACKET,
                "max_registry_data_entries_per_packet",
            ),
            (
                self.max_registry_data_total_entries,
                MAX_REGISTRY_DATA_TOTAL_ENTRIES,
                "max_registry_data_total_entries",
            ),
            (
                self.max_resource_pack_url_bytes,
                MAX_RESOURCE_PACK_URL_BYTES,
                "max_resource_pack_url_bytes",
            ),
            (
                self.max_active_resource_packs,
                MAX_ACTIVE_RESOURCE_PACKS,
                "max_active_resource_packs",
            ),
            (
                self.max_resource_pack_events_per_epoch,
                MAX_RESOURCE_PACK_EVENTS_PER_EPOCH,
                "max_resource_pack_events_per_epoch",
            ),
            (
                self.max_resource_pack_assets,
                MAX_RESOURCE_PACK_ASSETS,
                "max_resource_pack_assets",
            ),
            (
                self.max_resource_pack_overlays,
                MAX_RESOURCE_PACK_OVERLAYS,
                "max_resource_pack_overlays",
            ),
            (
                self.max_resource_pack_archive_bytes,
                MAX_RESOURCE_PACK_ARCHIVE_BYTES,
                "max_resource_pack_archive_bytes",
            ),
            (
                self.max_active_resource_pack_total_bytes,
                MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES,
                "max_active_resource_pack_total_bytes",
            ),
            (self.max_packet_bytes, MAX_PACKET_BYTES, "max_packet_bytes"),
        ];
        for (value, ceiling, label) in checks {
            if value == 0 {
                return Err(Error::Invalid(label));
            }
            if value > ceiling {
                return Err(Error::Limit(label));
            }
        }
        Ok(())
    }
}

// ============================================================================
// Pure-Rust FIPS 180-4 SHA-256 and SHA-1 digests
// ============================================================================

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(Error::Invalid("digest hex character")),
    }
}

fn parse_hex_array<const N: usize>(raw: &str, label: &'static str) -> Result<[u8; N]> {
    let bytes = raw.as_bytes();
    if bytes.len() != N * 2 {
        return Err(Error::Invalid(label));
    }
    let mut out = [0u8; N];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = decode_hex_nibble(bytes[i * 2])?;
        let lo = decode_hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

/// FIPS 180-4 SHA-256 digest backed by `Sha256Hasher`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256Digest([u8; 32]);

impl Sha256Digest {
    pub fn compute(bytes: &[u8]) -> Self {
        let mut h = Sha256Hasher::new();
        h.update(bytes);
        Self(h.finalize())
    }

    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn parse_hex(raw: &str) -> Result<Self> {
        Ok(Self(parse_hex_array::<32>(raw, "sha256 hex length")?))
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        encode_hex(&self.0)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 32]
    }
}

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Pure-Rust FIPS 180-4 SHA-1 hasher for MC 1.21.1 `resource_pack_push.hash` verification.
#[derive(Clone)]
struct Sha1Hasher {
    state: [u32; 5],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha1Hasher {
    fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a827999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1bbcdcu32),
                _ => (b ^ c ^ d, 0xca62c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("64-byte slice");
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 20] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            let rem = 64 - self.buf_len;
            self.update(&pad[..rem]);
        }
        let pad = [0u8; 56];
        let rem = 56 - self.buf_len;
        self.update(&pad[..rem]);
        self.update(&bit_len.to_be_bytes());
        let mut out = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// FIPS 180-4 SHA-1 digest used by MC 1.21.1 `ClientboundResourcePackPushPacket`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha1Digest([u8; 20]);

impl Sha1Digest {
    pub fn compute(bytes: &[u8]) -> Self {
        let mut h = Sha1Hasher::new();
        h.update(bytes);
        Self(h.finalize())
    }

    pub const fn from_bytes(bytes: [u8; 20]) -> Self {
        Self(bytes)
    }

    pub fn parse_hex(raw: &str) -> Result<Self> {
        Ok(Self(parse_hex_array::<20>(raw, "sha1 hex length")?))
    }

    pub const fn as_bytes(&self) -> &[u8; 20] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        encode_hex(&self.0)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 20]
    }
}

impl fmt::Display for Sha1Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Parsed SHA-1 hash field from `ClientboundResourcePackPushPacket`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourcePackHash {
    None,
    Sha1(Sha1Digest),
}

impl ResourcePackHash {
    /// Parse a wire hash string. Empty strings are refused unless
    /// `allow_unhashed` is `true`; non-empty strings must be exact 40-char hex.
    pub fn parse(raw: &str, allow_unhashed: bool) -> Result<Self> {
        if raw.is_empty() {
            if allow_unhashed {
                return Ok(Self::None);
            }
            return Err(Error::Invalid("unhashed resource pack refused"));
        }
        Ok(Self::Sha1(Sha1Digest::parse_hex(raw)?))
    }
}

// ============================================================================
// Exact MC 1.21.1 / protocol 767 wire codecs
// ============================================================================

/// MC 1.21.1 `KnownPack` (`namespace`, `id`, `version`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KnownPack {
    pub namespace: String,
    pub id: String,
    pub version: String,
}

impl KnownPack {
    pub fn new(
        namespace: impl Into<String>,
        id: impl Into<String>,
        version: impl Into<String>,
    ) -> Result<Self> {
        let pack = Self {
            namespace: namespace.into(),
            id: id.into(),
            version: version.into(),
        };
        pack.validate()?;
        Ok(pack)
    }

    pub fn vanilla_core_1_21_1() -> Self {
        Self {
            namespace: VANILLA_CORE_PACK_NAMESPACE.to_owned(),
            id: VANILLA_CORE_PACK_ID.to_owned(),
            version: VANILLA_CORE_PACK_VERSION.to_owned(),
        }
    }

    pub fn is_vanilla_core_1_21_1(&self) -> bool {
        self.namespace == VANILLA_CORE_PACK_NAMESPACE
            && self.id == VANILLA_CORE_PACK_ID
            && self.version == VANILLA_CORE_PACK_VERSION
    }

    pub fn validate(&self) -> Result<()> {
        validate_namespace(&self.namespace)?;
        validate_safe_relative_path(&self.id, MAX_KNOWN_PACK_FIELD_BYTES, "known pack id")?;
        validate_ascii_token(
            &self.version,
            MAX_KNOWN_PACK_FIELD_BYTES,
            "known pack version",
        )?;
        Ok(())
    }
}

impl fmt::Display for KnownPack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}@{}", self.namespace, self.id, self.version)
    }
}

/// MC 1.21.1 `ClientboundSelectKnownPacks` / `ServerboundSelectKnownPacks`
/// (`minecraft:select_known_packs`, configuration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectKnownPacksPacket {
    pub known_packs: Vec<KnownPack>,
}

impl SelectKnownPacksPacket {
    pub fn decode(bytes: &[u8], limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, limits.max_packet_bytes)?;
        let count = r.read_count(limits.max_known_packs)?;
        let mut known_packs = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
        let mut seen = BTreeSet::new();
        for _ in 0..count {
            let namespace = r.read_string(MAX_KNOWN_PACK_FIELD_BYTES)?;
            let id = r.read_string(MAX_KNOWN_PACK_FIELD_BYTES)?;
            let version = r.read_string(MAX_KNOWN_PACK_FIELD_BYTES)?;
            let pack = KnownPack::new(namespace, id, version)?;
            if !seen.insert(pack.clone()) {
                return Err(Error::Duplicate(format!("known pack {pack}")));
            }
            known_packs.push(pack);
        }
        r.finish()?;
        Ok(Self { known_packs })
    }

    pub fn encode(&self, limits: ResourceSemanticsLimits) -> Result<Vec<u8>> {
        limits.validate()?;
        if self.known_packs.len() > limits.max_known_packs {
            return Err(Error::Limit("select known packs count"));
        }
        let mut w = ComponentWireWriter::new(limits.max_packet_bytes);
        w.write_count(self.known_packs.len(), limits.max_known_packs)?;
        let mut seen = BTreeSet::new();
        for pack in &self.known_packs {
            pack.validate()?;
            if !seen.insert(pack) {
                return Err(Error::Duplicate(format!("known pack {pack}")));
            }
            w.write_string(&pack.namespace, MAX_KNOWN_PACK_FIELD_BYTES)?;
            w.write_string(&pack.id, MAX_KNOWN_PACK_FIELD_BYTES)?;
            w.write_string(&pack.version, MAX_KNOWN_PACK_FIELD_BYTES)?;
        }
        Ok(w.finish())
    }
}

/// One entry in MC 1.21.1 `ClientboundRegistryDataPacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDataEntry {
    pub id: Id,
    pub data: Option<ItemNbt>,
}

/// MC 1.21.1 `ClientboundRegistryDataPacket` (`minecraft:registry_data`, configuration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryDataPacket {
    pub registry: Id,
    pub entries: Vec<RegistryDataEntry>,
}

impl RegistryDataPacket {
    pub fn decode(bytes: &[u8], limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, limits.max_packet_bytes)?;
        let registry = r.read_id()?;
        let count = r.read_count(limits.max_registry_data_entries_per_packet)?;
        let mut entries = Vec::with_capacity(bounded_wire_capacity(count, r.remaining()));
        let mut seen = BTreeSet::new();
        for _ in 0..count {
            let id = r.read_id()?;
            if !seen.insert(id.clone()) {
                return Err(Error::Duplicate(format!(
                    "registry_data entry {registry}::{id}"
                )));
            }
            let present = r.read_bool()?;
            let data = if present {
                let mut budget = NbtBudget::default();
                Some(decode_nbt_value(&mut r, &mut budget)?)
            } else {
                None
            };
            entries.push(RegistryDataEntry { id, data });
        }
        r.finish()?;
        Ok(Self { registry, entries })
    }

    pub fn encode(&self, limits: ResourceSemanticsLimits) -> Result<Vec<u8>> {
        limits.validate()?;
        if self.entries.len() > limits.max_registry_data_entries_per_packet {
            return Err(Error::Limit("registry_data entries"));
        }
        let mut w = ComponentWireWriter::new(limits.max_packet_bytes);
        w.write_id(&self.registry)?;
        w.write_count(
            self.entries.len(),
            limits.max_registry_data_entries_per_packet,
        )?;
        let mut seen = BTreeSet::new();
        for entry in &self.entries {
            if !seen.insert(&entry.id) {
                return Err(Error::Duplicate(format!(
                    "registry_data entry {}::{}",
                    self.registry, entry.id
                )));
            }
            w.write_id(&entry.id)?;
            match &entry.data {
                Some(nbt) => {
                    w.write_bool(true)?;
                    let mut budget = NbtBudget::default();
                    encode_nbt_value(nbt, &mut w, &mut budget)?;
                }
                None => {
                    w.write_bool(false)?;
                }
            }
        }
        Ok(w.finish())
    }
}

fn validate_port(port_str: &str) -> Result<()> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid("resource pack URL port"));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| Error::Invalid("resource pack URL port"))?;
    if port == 0 {
        return Err(Error::Invalid("resource pack URL port"));
    }
    Ok(())
}

fn validate_host_label(host: &str) -> Result<()> {
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') {
        return Err(Error::Invalid("resource pack URL host"));
    }
    if Ipv4Addr::from_str(host).is_ok() {
        return Ok(());
    }
    if host
        .split('.')
        .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(Error::Invalid("resource pack URL IPv4 host"));
    }
    for label in host.split('.') {
        if label.is_empty() || label.starts_with('-') || label.ends_with('-') {
            return Err(Error::Invalid("resource pack URL host"));
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::Invalid("resource pack URL host"));
        }
    }
    Ok(())
}

/// Strict URL hygiene check for `ClientboundResourcePackPushPacket::url`.
///
/// Enforces bounded printable ASCII, `https://` scheme (`http://` only when
/// `allow_http` is `true`), valid host (domain, IPv4, or bracketed IPv6),
/// optional valid port `1..=65535`, no `@` credentials in authority, and no
/// backslash or `..` traversal in path.
pub fn validate_resource_pack_url(url: &str, allow_http: bool, max_bytes: usize) -> Result<()> {
    if url.is_empty() {
        return Err(Error::Invalid("empty resource pack URL"));
    }
    if url.len() > max_bytes || url.len() > MAX_RESOURCE_PACK_URL_BYTES {
        return Err(Error::Limit("resource pack URL"));
    }
    if !url.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::Invalid("resource pack URL characters"));
    }
    let rest = if let Some(after) = url.strip_prefix("https://") {
        after
    } else if let Some(after) = url.strip_prefix("http://") {
        if !allow_http {
            return Err(Error::Invalid("http resource pack URL refused"));
        }
        after
    } else {
        return Err(Error::Invalid("unsupported resource pack URL scheme"));
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(Error::Invalid("resource pack URL authority"));
    }

    if let Some(after_bracket) = authority.strip_prefix('[') {
        let close = after_bracket
            .find(']')
            .ok_or(Error::Invalid("resource pack URL IPv6 host"))?;
        let ipv6_str = &after_bracket[..close];
        Ipv6Addr::from_str(ipv6_str).map_err(|_| Error::Invalid("resource pack URL IPv6 host"))?;
        let after_close = &after_bracket[close + 1..];
        if !after_close.is_empty() {
            let port_str = after_close
                .strip_prefix(':')
                .ok_or(Error::Invalid("resource pack URL authority"))?;
            validate_port(port_str)?;
        }
    } else if let Some((host, port_str)) = authority.split_once(':') {
        if port_str.contains(':') {
            return Err(Error::Invalid("resource pack URL authority"));
        }
        validate_host_label(host)?;
        validate_port(port_str)?;
    } else {
        validate_host_label(authority)?;
    }

    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    let path = &tail[..path_end];
    if path.contains('\\') {
        return Err(Error::Invalid("resource pack URL path backslash"));
    }
    let decode_hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    for segment in path.split('/') {
        let bytes = segment.as_bytes();
        let mut decoded = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let b = if bytes[i] == b'%' {
                if i + 2 >= bytes.len() {
                    return Err(Error::Invalid("resource pack URL invalid percent encoding"));
                }
                let hi = decode_hex(bytes[i + 1])
                    .ok_or(Error::Invalid("resource pack URL invalid percent encoding"))?;
                let lo = decode_hex(bytes[i + 2])
                    .ok_or(Error::Invalid("resource pack URL invalid percent encoding"))?;
                i += 3;
                (hi << 4) | lo
            } else {
                let raw = bytes[i];
                i += 1;
                raw
            };
            if b == 0x00 {
                return Err(Error::Invalid("resource pack URL null byte"));
            }
            if b == b'/' || b == b'\\' {
                return Err(Error::Invalid("resource pack URL path traversal"));
            }
            decoded.push(b);
        }
        if decoded == b"." || decoded == b".." {
            return Err(Error::Invalid("resource pack URL path traversal"));
        }
    }
    Ok(())
}

/// MC 1.21.1 `ClientboundResourcePackPushPacket` (`minecraft:resource_pack_push`,
/// configuration and play).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackPushPacket {
    pub id: [u8; 16],
    pub url: String,
    pub hash: String,
    pub required: bool,
    pub prompt: Option<ItemNbt>,
}

impl ResourcePackPushPacket {
    pub fn decode(bytes: &[u8], limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, limits.max_packet_bytes)?;
        let id = r.read_exact::<16>()?;
        let url = r.read_string(limits.max_resource_pack_url_bytes)?;
        let hash = r.read_string(MAX_RESOURCE_PACK_HASH_LEN)?;
        let required = r.read_bool()?;
        let has_prompt = r.read_bool()?;
        let prompt = if has_prompt {
            let mut budget = NbtBudget::default();
            let value = decode_nbt_value(&mut r, &mut budget)?;
            value.validate_text_component_envelope()?;
            Some(value)
        } else {
            None
        };
        r.finish()?;
        Ok(Self {
            id,
            url,
            hash,
            required,
            prompt,
        })
    }

    pub fn encode(&self, limits: ResourceSemanticsLimits) -> Result<Vec<u8>> {
        limits.validate()?;
        if self.hash.len() > MAX_RESOURCE_PACK_HASH_LEN {
            return Err(Error::Limit("resource pack hash"));
        }
        let mut w = ComponentWireWriter::new(limits.max_packet_bytes);
        w.write_slice(&self.id)?;
        w.write_string(&self.url, limits.max_resource_pack_url_bytes)?;
        w.write_string(&self.hash, MAX_RESOURCE_PACK_HASH_LEN)?;
        w.write_bool(self.required)?;
        match &self.prompt {
            Some(value) => {
                value.validate_text_component_envelope()?;
                w.write_bool(true)?;
                let mut budget = NbtBudget::default();
                encode_nbt_value(value, &mut w, &mut budget)?;
            }
            None => {
                w.write_bool(false)?;
            }
        }
        Ok(w.finish())
    }
}

/// MC 1.21.1 `ClientboundResourcePackPopPacket` (`minecraft:resource_pack_pop`,
/// configuration and play).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackPopPacket {
    pub id: Option<[u8; 16]>,
}

impl ResourcePackPopPacket {
    pub fn decode(bytes: &[u8], limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, limits.max_packet_bytes)?;
        let present = r.read_bool()?;
        let id = if present {
            Some(r.read_exact::<16>()?)
        } else {
            None
        };
        r.finish()?;
        Ok(Self { id })
    }

    pub fn encode(&self, limits: ResourceSemanticsLimits) -> Result<Vec<u8>> {
        limits.validate()?;
        let mut w = ComponentWireWriter::new(limits.max_packet_bytes);
        match self.id {
            Some(id) => {
                w.write_bool(true)?;
                w.write_slice(&id)?;
            }
            None => {
                w.write_bool(false)?;
            }
        }
        Ok(w.finish())
    }
}

/// Exact MC 1.21.1 `ServerboundResourcePackPacket.Action` ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum ResourcePackAction {
    SuccessfullyLoaded = 0,
    Declined = 1,
    FailedDownload = 2,
    Accepted = 3,
    Downloaded = 4,
    InvalidUrl = 5,
    FailedReload = 6,
    Discarded = 7,
}

impl ResourcePackAction {
    pub fn from_ordinal(ordinal: i32) -> Result<Self> {
        match ordinal {
            0 => Ok(Self::SuccessfullyLoaded),
            1 => Ok(Self::Declined),
            2 => Ok(Self::FailedDownload),
            3 => Ok(Self::Accepted),
            4 => Ok(Self::Downloaded),
            5 => Ok(Self::InvalidUrl),
            6 => Ok(Self::FailedReload),
            7 => Ok(Self::Discarded),
            _ => Err(Error::Invalid("resource pack action ordinal")),
        }
    }

    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Accepted | Self::Downloaded)
    }
}

/// MC 1.21.1 `ServerboundResourcePackPacket` (`minecraft:resource_pack`,
/// configuration and play).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourcePackResponsePacket {
    pub id: [u8; 16],
    pub action: ResourcePackAction,
}

impl ResourcePackResponsePacket {
    pub fn decode(bytes: &[u8], limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        let mut r = ComponentWireReader::with_max_bytes(bytes, limits.max_packet_bytes)?;
        let id = r.read_exact::<16>()?;
        let action = ResourcePackAction::from_ordinal(r.read_varint()?)?;
        r.finish()?;
        Ok(Self { id, action })
    }

    pub fn encode(&self, limits: ResourceSemanticsLimits) -> Result<Vec<u8>> {
        limits.validate()?;
        let mut w = ComponentWireWriter::new(limits.max_packet_bytes);
        w.write_slice(&self.id)?;
        w.write_varint(self.action as i32)?;
        Ok(w.finish())
    }
}

// ============================================================================
// Pack format and overlay metadata
// ============================================================================

/// Kind of Minecraft pack (`pack.mcmeta`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PackKind {
    DataPack,
    ResourcePack,
}

impl PackKind {
    pub const fn expected_format_1_21_1(self) -> u32 {
        match self {
            Self::DataPack => DATA_PACK_FORMAT_1_21_1,
            Self::ResourcePack => RESOURCE_PACK_FORMAT_1_21_1,
        }
    }
}

/// Inclusive pack format compatibility range (`supported_formats` / overlay `formats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackFormatRange {
    pub min_inclusive: u32,
    pub max_inclusive: u32,
}

impl PackFormatRange {
    pub fn single(format: u32) -> Result<Self> {
        let range = Self {
            min_inclusive: format,
            max_inclusive: format,
        };
        range.validate()?;
        Ok(range)
    }

    pub fn validate(&self) -> Result<()> {
        if self.min_inclusive == 0 || self.max_inclusive == 0 {
            return Err(Error::Invalid("pack format must be positive"));
        }
        if self.min_inclusive > self.max_inclusive {
            return Err(Error::Invalid("pack format range inverted"));
        }
        Ok(())
    }

    pub const fn contains(&self, format: u32) -> bool {
        format >= self.min_inclusive && format <= self.max_inclusive
    }
}

/// One overlay entry in `pack.mcmeta`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackOverlaySpec {
    pub directory: String,
    pub formats: PackFormatRange,
    pub is_neoforge_overlay: bool,
}

impl PackOverlaySpec {
    pub fn validate(&self) -> Result<()> {
        validate_overlay_dir(&self.directory)?;
        self.formats.validate()
    }

    pub fn is_active_for_1_21_1(&self, kind: PackKind) -> bool {
        self.formats.contains(kind.expected_format_1_21_1())
    }
}

/// Structured `pack.mcmeta` descriptor validated for MC 1.21.1 (`48` / `34`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMetadata {
    pub kind: PackKind,
    pub pack_format: u32,
    pub supported_formats: Option<PackFormatRange>,
    pub overlays: Vec<PackOverlaySpec>,
}

impl PackMetadata {
    /// Validate syntax, overlay invariants, and MC 1.21.1 format compatibility.
    pub fn validate_for_1_21_1(&self, limits: &ResourceSemanticsLimits) -> Result<()> {
        if self.pack_format == 0 {
            return Err(Error::Invalid("pack_format must be positive"));
        }
        if self.overlays.len() > limits.max_resource_pack_overlays {
            return Err(Error::Limit("pack overlays"));
        }
        let expected = self.kind.expected_format_1_21_1();
        if let Some(range) = self.supported_formats {
            range.validate()?;
            if !range.contains(self.pack_format) {
                return Err(Error::Invalid(
                    "pack_format outside declared supported_formats",
                ));
            }
            if !range.contains(expected) {
                return Err(Error::Invalid(
                    "pack supported_formats excludes MC 1.21.1 format",
                ));
            }
        } else if self.pack_format != expected {
            return Err(Error::Invalid("pack_format does not match MC 1.21.1"));
        }

        let mut seen_dirs = BTreeSet::new();
        for overlay in &self.overlays {
            overlay.validate()?;
            if !seen_dirs.insert(overlay.directory.as_str()) {
                return Err(Error::Duplicate(format!(
                    "pack overlay {}",
                    overlay.directory
                )));
            }
        }
        Ok(())
    }

    pub fn active_overlay_dirs_for_1_21_1(&self) -> BTreeSet<&str> {
        self.overlays
            .iter()
            .filter(|o| o.is_active_for_1_21_1(self.kind))
            .map(|o| o.directory.as_str())
            .collect()
    }
}

// ============================================================================
// Semantic domains, host attestation, and anti-forgery inventory
// ============================================================================

/// Semantic domain inside a datapack (`data/<namespace>/...`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DatapackSemanticDomain {
    SyncedRegistryData(Id),
    Tags(Id),
    Recipes,
    NeoForgeDataMaps(Id),
    NeoForgeLoadConditions,
    LootTables,
    Advancements,
    LootModifiersAndPredicates,
    Worldgen,
    Functions,
    NeoForgeBiomeModifiers,
    NeoForgeStructureModifiers,
    Custom(Id),
}

impl DatapackSemanticDomain {
    fn tag(&self) -> u8 {
        match self {
            Self::SyncedRegistryData(_) => 1,
            Self::Tags(_) => 2,
            Self::Recipes => 3,
            Self::NeoForgeDataMaps(_) => 4,
            Self::NeoForgeLoadConditions => 5,
            Self::LootTables => 6,
            Self::Advancements => 7,
            Self::LootModifiersAndPredicates => 8,
            Self::Worldgen => 9,
            Self::Functions => 10,
            Self::NeoForgeBiomeModifiers => 11,
            Self::NeoForgeStructureModifiers => 12,
            Self::Custom(_) => 13,
        }
    }

    fn id_str(&self) -> &str {
        match self {
            Self::SyncedRegistryData(id)
            | Self::Tags(id)
            | Self::NeoForgeDataMaps(id)
            | Self::Custom(id) => id.as_str(),
            _ => "",
        }
    }
}

/// Semantic domain inside a resource pack (`assets/<namespace>/...`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResourceAssetDomain {
    Textures,
    BlockstateDefinitions,
    Models,
    LanguageFiles,
    Sounds,
    Atlases,
    Fonts,
    CoreShaders,
    PostEffectShaders,
    Particles,
    Texts,
    PackOverlays,
    NeoForgeCustomModelLoader(Id),
    Custom(Id),
}

impl ResourceAssetDomain {
    fn tag(&self) -> u8 {
        match self {
            Self::Textures => 1,
            Self::BlockstateDefinitions => 2,
            Self::Models => 3,
            Self::LanguageFiles => 4,
            Self::Sounds => 5,
            Self::Atlases => 6,
            Self::Fonts => 7,
            Self::CoreShaders => 8,
            Self::PostEffectShaders => 9,
            Self::Particles => 10,
            Self::Texts => 11,
            Self::PackOverlays => 12,
            Self::NeoForgeCustomModelLoader(_) => 13,
            Self::Custom(_) => 14,
        }
    }

    fn id_str(&self) -> &str {
        match self {
            Self::NeoForgeCustomModelLoader(id) | Self::Custom(id) => id.as_str(),
            _ => "",
        }
    }
}

/// Host attestation proving a semantic domain is genuinely implemented.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplementedDomainProof {
    pub semantic_fingerprint: u64,
    pub audit_tag: String,
}

impl ImplementedDomainProof {
    pub fn new(semantic_fingerprint: u64, audit_tag: impl Into<String>) -> Result<Self> {
        let audit_tag = audit_tag.into();
        if semantic_fingerprint == 0 {
            return Err(Error::Invalid("domain proof semantic_fingerprint is zero"));
        }
        validate_ascii_token(&audit_tag, MAX_AUDIT_TAG_BYTES, "domain proof audit tag")?;
        Ok(Self {
            semantic_fingerprint,
            audit_tag,
        })
    }

    fn validate(&self) -> Result<()> {
        if self.semantic_fingerprint == 0 {
            return Err(Error::Invalid("domain proof semantic_fingerprint is zero"));
        }
        validate_ascii_token(
            &self.audit_tag,
            MAX_AUDIT_TAG_BYTES,
            "domain proof audit tag",
        )
    }
}

/// One local registry entry supplied by a host-certified known pack to resolve
/// omitted (`data: None`) entries in `minecraft:registry_data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalPackRegistryEntry {
    pub registry: Id,
    pub entry_id: Id,
    pub data: ItemNbt,
    pub semantic_fingerprint: u64,
    pub audit_tag: String,
}

impl LocalPackRegistryEntry {
    pub fn new(
        registry: Id,
        entry_id: Id,
        data: ItemNbt,
        semantic_fingerprint: u64,
        audit_tag: impl Into<String>,
    ) -> Result<Self> {
        let entry = Self {
            registry,
            entry_id,
            data,
            semantic_fingerprint,
            audit_tag: audit_tag.into(),
        };
        entry.validate()?;
        Ok(entry)
    }

    fn validate(&self) -> Result<()> {
        if !matches!(self.data, ItemNbt::Compound(_)) {
            return Err(Error::Invalid(
                "local pack registry entry must be an NBT compound",
            ));
        }
        if self.semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "local pack registry entry semantic_fingerprint is zero",
            ));
        }
        validate_ascii_token(
            &self.audit_tag,
            MAX_AUDIT_TAG_BYTES,
            "local pack registry entry audit tag",
        )?;
        Ok(())
    }
}

fn hash_bytes_len_prefixed(hasher: &mut Sha256Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_be_bytes());
    hasher.update(bytes);
}

fn hash_datapack_domain(hasher: &mut Sha256Hasher, domain: &DatapackSemanticDomain) {
    hasher.update(&[domain.tag()]);
    hash_bytes_len_prefixed(hasher, domain.id_str().as_bytes());
}

fn hash_resource_domain(hasher: &mut Sha256Hasher, domain: &ResourceAssetDomain) {
    hasher.update(&[domain.tag()]);
    hash_bytes_len_prefixed(hasher, domain.id_str().as_bytes());
}

fn hash_item_nbt(hasher: &mut Sha256Hasher, nbt: &ItemNbt) {
    hasher.update(&[nbt.tag_type()]);
    match nbt {
        ItemNbt::Byte(v) => hasher.update(&[*v as u8]),
        ItemNbt::Short(v) => hasher.update(&v.to_be_bytes()),
        ItemNbt::Int(v) => hasher.update(&v.to_be_bytes()),
        ItemNbt::Long(v) => hasher.update(&v.to_be_bytes()),
        ItemNbt::FloatBits(v) => hasher.update(&v.to_be_bytes()),
        ItemNbt::DoubleBits(v) => hasher.update(&v.to_be_bytes()),
        ItemNbt::ByteArray(vals) => {
            hasher.update(&(vals.len() as u64).to_be_bytes());
            for &v in vals {
                hasher.update(&[v as u8]);
            }
        }
        ItemNbt::String(s) => hash_bytes_len_prefixed(hasher, s.modified_utf8()),
        ItemNbt::List {
            element_type,
            values,
        } => {
            hasher.update(&[*element_type]);
            hasher.update(&(values.len() as u64).to_be_bytes());
            for v in values {
                hash_item_nbt(hasher, v);
            }
        }
        ItemNbt::Compound(entries) => {
            hasher.update(&(entries.len() as u64).to_be_bytes());
            for (k, v) in entries {
                hash_bytes_len_prefixed(hasher, k.modified_utf8());
                hash_item_nbt(hasher, v);
            }
        }
        ItemNbt::IntArray(vals) => {
            hasher.update(&(vals.len() as u64).to_be_bytes());
            for &v in vals {
                hasher.update(&v.to_be_bytes());
            }
        }
        ItemNbt::LongArray(vals) => {
            hasher.update(&(vals.len() as u64).to_be_bytes());
            for &v in vals {
                hasher.update(&v.to_be_bytes());
            }
        }
    }
}

fn hash_pack_metadata(h: &mut Sha256Hasher, metadata: &PackMetadata) {
    match metadata.kind {
        PackKind::DataPack => h.update(&[0]),
        PackKind::ResourcePack => h.update(&[1]),
    }
    h.update(&metadata.pack_format.to_be_bytes());
    match metadata.supported_formats {
        Some(r) => {
            h.update(&[1]);
            h.update(&r.min_inclusive.to_be_bytes());
            h.update(&r.max_inclusive.to_be_bytes());
        }
        None => h.update(&[0]),
    }
    h.update(&(metadata.overlays.len() as u64).to_be_bytes());
    for ov in &metadata.overlays {
        hash_bytes_len_prefixed(h, ov.directory.as_bytes());
        h.update(&ov.formats.min_inclusive.to_be_bytes());
        h.update(&ov.formats.max_inclusive.to_be_bytes());
        h.update(&[u8::from(ov.is_neoforge_overlay)]);
    }
}

/// Host-certified known datapack backed by explicit semantic domains and
/// non-zero archive digest provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertifiedKnownPack {
    pub known_pack: KnownPack,
    pub metadata: PackMetadata,
    pub archive_sha256: Sha256Digest,
    pub contained_domains: BTreeSet<DatapackSemanticDomain>,
    pub overlay_domains: BTreeMap<String, BTreeSet<DatapackSemanticDomain>>,
    pub local_registry_entries: BTreeMap<Id, BTreeMap<Id, LocalPackRegistryEntry>>,
    pub content_dependencies: BTreeSet<ContentDependency>,
}

impl CertifiedKnownPack {
    /// Deterministic SHA-256 digest binding pack identity, metadata, archive
    /// digest, semantic domains, overlay domains, content dependencies, and
    /// local registry entries.
    pub fn semantic_digest(&self) -> Sha256Digest {
        let mut h = Sha256Hasher::new();
        hash_bytes_len_prefixed(&mut h, b"horizon:certified_known_pack:v1");
        hash_bytes_len_prefixed(&mut h, self.known_pack.namespace.as_bytes());
        hash_bytes_len_prefixed(&mut h, self.known_pack.id.as_bytes());
        hash_bytes_len_prefixed(&mut h, self.known_pack.version.as_bytes());
        hash_pack_metadata(&mut h, &self.metadata);
        h.update(self.archive_sha256.as_bytes());
        h.update(&(self.contained_domains.len() as u64).to_be_bytes());
        for domain in &self.contained_domains {
            hash_datapack_domain(&mut h, domain);
        }
        h.update(&(self.overlay_domains.len() as u64).to_be_bytes());
        for (dir, domains) in &self.overlay_domains {
            hash_bytes_len_prefixed(&mut h, dir.as_bytes());
            h.update(&(domains.len() as u64).to_be_bytes());
            for domain in domains {
                hash_datapack_domain(&mut h, domain);
            }
        }
        h.update(&(self.content_dependencies.len() as u64).to_be_bytes());
        for dep in &self.content_dependencies {
            hash_bytes_len_prefixed(&mut h, dep.registry.as_str().as_bytes());
            hash_bytes_len_prefixed(&mut h, dep.entry.as_str().as_bytes());
        }
        h.update(&(self.local_registry_entries.len() as u64).to_be_bytes());
        for (reg, entries) in &self.local_registry_entries {
            hash_bytes_len_prefixed(&mut h, reg.as_str().as_bytes());
            h.update(&(entries.len() as u64).to_be_bytes());
            for (entry_id, entry) in entries {
                hash_bytes_len_prefixed(&mut h, entry_id.as_str().as_bytes());
                h.update(&entry.semantic_fingerprint.to_be_bytes());
                hash_bytes_len_prefixed(&mut h, entry.audit_tag.as_bytes());
                hash_item_nbt(&mut h, &entry.data);
            }
        }
        Sha256Digest::from_bytes(h.finalize())
    }
}

/// Explicit reason a host cannot attest resource/datapack semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceSemanticsUnavailableReason {
    HostNotInitialized,
    ProfileUnverified,
    LifetimeRotated,
    HashOnlyWithoutSemanticAudit,
    MissingContentTransactionBinding,
}

/// Explicit host inventory state. Never defaults to empty or pass-through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceSemanticsInventoryState {
    Unavailable(ResourceSemanticsUnavailableReason),
    Known(Box<HostResourceSemanticsInventory>),
}

/// Host-owned, lifetime-bound semantic inventory for known packs, dynamic
/// registries, and resource packs. Deliberately has no `Default`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostResourceSemanticsInventory {
    lifetime: ContentLifetime,
    limits: ResourceSemanticsLimits,
    implemented_datapack_domains: BTreeMap<DatapackSemanticDomain, ImplementedDomainProof>,
    implemented_resource_domains: BTreeMap<ResourceAssetDomain, ImplementedDomainProof>,
    supported_dynamic_registries: BTreeSet<Id>,
    required_content_registries: BTreeSet<Id>,
    certified_known_packs: BTreeMap<KnownPack, CertifiedKnownPack>,
}

impl HostResourceSemanticsInventory {
    /// Construct a non-empty semantic inventory. Rejects implicitly empty
    /// inventories (use [`Self::known_empty`] explicitly), zero hashes,
    /// unimplemented root or active-overlay domains, and mismatched local
    /// registry entries.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        lifetime: ContentLifetime,
        limits: ResourceSemanticsLimits,
        implemented_datapack_domains: BTreeMap<DatapackSemanticDomain, ImplementedDomainProof>,
        implemented_resource_domains: BTreeMap<ResourceAssetDomain, ImplementedDomainProof>,
        supported_dynamic_registries: BTreeSet<Id>,
        required_content_registries: BTreeSet<Id>,
        certified_known_packs: Vec<CertifiedKnownPack>,
    ) -> Result<Self> {
        limits.validate()?;
        if implemented_datapack_domains.is_empty()
            && implemented_resource_domains.is_empty()
            && supported_dynamic_registries.is_empty()
            && required_content_registries.is_empty()
            && certified_known_packs.is_empty()
        {
            return Err(Error::Invalid(
                "resource semantics inventory cannot be implicitly empty; use known_empty explicitly",
            ));
        }
        if implemented_datapack_domains.len() > limits.max_domain_claims
            || implemented_resource_domains.len() > limits.max_domain_claims
        {
            return Err(Error::Limit("resource semantics domain claims"));
        }
        if supported_dynamic_registries.len() > limits.max_pack_local_registries {
            return Err(Error::Limit("supported dynamic registries"));
        }
        if certified_known_packs.len() > limits.max_known_packs {
            return Err(Error::Limit("certified known packs"));
        }

        for proof in implemented_datapack_domains.values() {
            proof.validate()?;
        }
        for proof in implemented_resource_domains.values() {
            proof.validate()?;
        }

        for reg in &supported_dynamic_registries {
            if !implemented_datapack_domains
                .contains_key(&DatapackSemanticDomain::SyncedRegistryData(reg.clone()))
            {
                return Err(Error::Missing(format!(
                    "dynamic registry {reg} lacks SyncedRegistryData domain attestation"
                )));
            }
        }

        let mut packs = BTreeMap::new();
        for pack in certified_known_packs {
            pack.known_pack.validate()?;
            if pack.metadata.kind != PackKind::DataPack {
                return Err(Error::Invalid("certified known pack must be a DataPack"));
            }
            pack.metadata.validate_for_1_21_1(&limits)?;
            if pack.archive_sha256.is_zero() {
                return Err(Error::Invalid(
                    "certified known pack archive_sha256 must be non-zero",
                ));
            }
            if pack.contained_domains.is_empty() {
                return Err(Error::Invalid(
                    "certified known pack must declare at least one semantic domain",
                ));
            }
            if pack.contained_domains.len() > limits.max_domain_claims {
                return Err(Error::Limit("known pack contained domains"));
            }
            for domain in &pack.contained_domains {
                if !implemented_datapack_domains.contains_key(domain) {
                    return Err(Error::UnsupportedTask(format!(
                        "known pack {} requires unimplemented domain {:?}",
                        pack.known_pack, domain
                    )));
                }
            }
            let declared_overlays: BTreeSet<&str> = pack
                .metadata
                .overlays
                .iter()
                .map(|o| o.directory.as_str())
                .collect();
            let active_overlays = pack.metadata.active_overlay_dirs_for_1_21_1();
            for (dir, domains) in &pack.overlay_domains {
                if !declared_overlays.contains(dir.as_str()) {
                    return Err(Error::Invalid(
                        "known pack overlay_domains references undeclared overlay",
                    ));
                }
                if domains.len() > limits.max_domain_claims {
                    return Err(Error::Limit("known pack overlay domains"));
                }
                if active_overlays.contains(dir.as_str()) {
                    for domain in domains {
                        if !implemented_datapack_domains.contains_key(domain) {
                            return Err(Error::UnsupportedTask(format!(
                                "known pack {} active overlay {dir} requires unimplemented domain {:?}",
                                pack.known_pack, domain
                            )));
                        }
                    }
                }
            }

            if pack.local_registry_entries.len() > limits.max_pack_local_registries {
                return Err(Error::Limit("known pack local registries"));
            }
            let mut total_entries = 0usize;
            for (reg, entries) in &pack.local_registry_entries {
                if !supported_dynamic_registries.contains(reg) {
                    return Err(Error::Invalid(
                        "known pack local registry is not in supported_dynamic_registries",
                    ));
                }
                if !pack
                    .contained_domains
                    .contains(&DatapackSemanticDomain::SyncedRegistryData(reg.clone()))
                {
                    return Err(Error::Invalid(
                        "known pack local registry missing from contained_domains",
                    ));
                }
                if entries.len() > limits.max_pack_local_entries_per_registry {
                    return Err(Error::Limit("known pack local entries per registry"));
                }
                total_entries = bounded_add(
                    total_entries,
                    entries.len(),
                    limits.max_pack_total_local_entries,
                    "known pack total local entries",
                )?;
                for (entry_key, entry) in entries {
                    if &entry.registry != reg || &entry.entry_id != entry_key {
                        return Err(Error::Invalid("known pack local entry key mismatch"));
                    }
                    entry.validate()?;
                }
            }

            let key = pack.known_pack.clone();
            if packs.insert(key.clone(), pack).is_some() {
                return Err(Error::Duplicate(format!("certified known pack {key}")));
            }
        }

        Ok(Self {
            lifetime,
            limits,
            implemented_datapack_domains,
            implemented_resource_domains,
            supported_dynamic_registries,
            required_content_registries,
            certified_known_packs: packs,
        })
    }

    /// Explicitly construct a known-empty inventory claiming zero known packs,
    /// zero dynamic registries, and zero resource-pack asset domains.
    pub fn known_empty(lifetime: ContentLifetime, limits: ResourceSemanticsLimits) -> Result<Self> {
        limits.validate()?;
        Ok(Self {
            lifetime,
            limits,
            implemented_datapack_domains: BTreeMap::new(),
            implemented_resource_domains: BTreeMap::new(),
            supported_dynamic_registries: BTreeSet::new(),
            required_content_registries: BTreeSet::new(),
            certified_known_packs: BTreeMap::new(),
        })
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn limits(&self) -> ResourceSemanticsLimits {
        self.limits
    }

    pub fn implemented_datapack_domains(
        &self,
    ) -> &BTreeMap<DatapackSemanticDomain, ImplementedDomainProof> {
        &self.implemented_datapack_domains
    }

    pub fn implemented_resource_domains(
        &self,
    ) -> &BTreeMap<ResourceAssetDomain, ImplementedDomainProof> {
        &self.implemented_resource_domains
    }

    pub fn supported_dynamic_registries(&self) -> &BTreeSet<Id> {
        &self.supported_dynamic_registries
    }

    pub fn required_content_registries(&self) -> &BTreeSet<Id> {
        &self.required_content_registries
    }

    pub fn certified_known_packs(&self) -> &BTreeMap<KnownPack, CertifiedKnownPack> {
        &self.certified_known_packs
    }
}

// ============================================================================
// Resource-pack archive descriptor and semantic validators
// ============================================================================

/// One asset entry inside a downloaded resource-pack archive descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackAsset {
    pub path: String,
    pub overlay_dir: Option<String>,
    pub domain: ResourceAssetDomain,
    pub content_sha256: Sha256Digest,
    pub content_references: BTreeSet<ContentDependency>,
    pub semantic_fingerprint: u64,
}

impl ResourcePackAsset {
    pub fn validate(&self) -> Result<()> {
        validate_safe_relative_path(&self.path, MAX_ASSET_PATH_BYTES, "resource pack asset path")?;
        if let Some(dir) = &self.overlay_dir {
            validate_overlay_dir(dir)?;
        }
        if self.content_sha256.is_zero() {
            return Err(Error::Invalid("resource pack asset sha256 is zero"));
        }
        if self.semantic_fingerprint == 0 {
            return Err(Error::Invalid(
                "resource pack asset semantic_fingerprint is zero",
            ));
        }
        Ok(())
    }
}

/// Verified/downloaded resource-pack archive descriptor passed into semantic verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackArchive {
    pub raw_archive_bytes: Vec<u8>,
    pub metadata: PackMetadata,
    pub assets: Vec<ResourcePackAsset>,
}

impl ResourcePackArchive {
    pub fn validate_shape(&self, limits: &ResourceSemanticsLimits) -> Result<()> {
        if self.raw_archive_bytes.is_empty() {
            return Err(Error::Invalid("empty resource pack archive"));
        }
        if self.raw_archive_bytes.len() > limits.max_resource_pack_archive_bytes {
            return Err(Error::Limit("resource pack archive bytes"));
        }
        if self.assets.len() > limits.max_resource_pack_assets {
            return Err(Error::Limit("resource pack assets"));
        }
        if self.metadata.kind != PackKind::ResourcePack {
            return Err(Error::Invalid("archive metadata must be ResourcePack"));
        }
        self.metadata.validate_for_1_21_1(limits)?;

        let declared_overlays: BTreeSet<&str> = self
            .metadata
            .overlays
            .iter()
            .map(|o| o.directory.as_str())
            .collect();
        let mut seen = BTreeSet::new();
        for asset in &self.assets {
            asset.validate()?;
            if let Some(dir) = &asset.overlay_dir {
                if !declared_overlays.contains(dir.as_str()) {
                    return Err(Error::Invalid(
                        "resource pack asset references undeclared overlay",
                    ));
                }
            }
            let key = (asset.overlay_dir.as_deref(), asset.path.as_str());
            if !seen.insert(key) {
                return Err(Error::Duplicate(format!(
                    "resource pack asset {}",
                    asset.path
                )));
            }
        }
        Ok(())
    }

    pub fn semantic_digest(&self, sha1: Sha1Digest, sha256: Sha256Digest) -> Sha256Digest {
        let mut h = Sha256Hasher::new();
        hash_bytes_len_prefixed(&mut h, b"horizon:verified_resource_pack:v1");
        h.update(sha1.as_bytes());
        h.update(sha256.as_bytes());
        hash_pack_metadata(&mut h, &self.metadata);
        let mut sorted_assets: Vec<&ResourcePackAsset> = self.assets.iter().collect();
        sorted_assets.sort_by(|a, b| {
            (a.overlay_dir.as_deref(), a.path.as_str())
                .cmp(&(b.overlay_dir.as_deref(), b.path.as_str()))
        });
        h.update(&(sorted_assets.len() as u64).to_be_bytes());
        for asset in sorted_assets {
            match asset.overlay_dir.as_deref() {
                Some(dir) => {
                    h.update(&[1]);
                    hash_bytes_len_prefixed(&mut h, dir.as_bytes());
                }
                None => h.update(&[0]),
            }
            hash_bytes_len_prefixed(&mut h, asset.path.as_bytes());
            hash_resource_domain(&mut h, &asset.domain);
            h.update(asset.content_sha256.as_bytes());
            h.update(&asset.semantic_fingerprint.to_be_bytes());
            h.update(&(asset.content_references.len() as u64).to_be_bytes());
            for dep in &asset.content_references {
                hash_bytes_len_prefixed(&mut h, dep.registry.as_str().as_bytes());
                hash_bytes_len_prefixed(&mut h, dep.entry.as_str().as_bytes());
            }
        }
        Sha256Digest::from_bytes(h.finalize())
    }
}

/// Origin of a resolved dynamic registry entry inside `minecraft:registry_data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedDatapackEntrySource {
    NetworkInline,
    KnownPack {
        known_pack: KnownPack,
        archive_sha256: Sha256Digest,
        semantic_fingerprint: u64,
    },
}

/// Optional host-supplied semantic validator for `minecraft:registry_data` entries.
pub trait DatapackEntrySemanticValidator: Send + Sync {
    fn validate_entry(
        &self,
        registry: &Id,
        entry_id: &Id,
        data: &ItemNbt,
        source: &ResolvedDatapackEntrySource,
    ) -> Result<()>;
}

/// Optional host-supplied semantic validator for downloaded resource packs.
pub trait ResourcePackSemanticValidator: Send + Sync {
    fn validate_pack(
        &self,
        pack_id: [u8; 16],
        archive: &ResourcePackArchive,
        snapshot: Option<&PublishedContentSnapshot>,
    ) -> Result<()>;
}

/// Specific reason a resource pack was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourcePackRejectionReason {
    InventoryUnavailable,
    InvalidUrl,
    MalformedHash,
    UnhashedPackRefused,
    DownloadHashMismatch,
    UnsupportedPackFormat,
    UnsupportedOverlay,
    UnsupportedResourceDomain(ResourceAssetDomain),
    MissingContentReference(ContentDependency),
    CustomSemanticValidationFailed(String),
    HostApplyFailed(String),
}

// ============================================================================
// Published state, transactional consumer trait, and concrete endpoint
// ============================================================================

/// One resolved dynamic registry entry ready for publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDynamicRegistryEntry {
    /// Zero-based sequential numeric ID assigned from `minecraft:registry_data`
    /// wire order (MC 1.21.1 / NeoForge 21.1.248).
    pub wire_id: u32,
    pub id: Id,
    pub data: ItemNbt,
    pub source: ResolvedDatapackEntrySource,
}

/// One resolved dynamic registry from `minecraft:registry_data`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDynamicRegistry {
    pub registry: Id,
    /// Entry IDs in exact `minecraft:registry_data` wire order such that
    /// `ordered_ids[wire_id as usize]` identifies the entry with that `wire_id`.
    pub ordered_ids: Vec<Id>,
    pub entries: BTreeMap<Id, ResolvedDynamicRegistryEntry>,
}

impl ResolvedDynamicRegistry {
    /// Resolve an entry by its 0-based `minecraft:registry_data` wire numeric ID.
    pub fn resolve_by_wire_id(&self, wire_id: u32) -> Option<&ResolvedDynamicRegistryEntry> {
        let idx = usize::try_from(wire_id).ok()?;
        let id = self.ordered_ids.get(idx)?;
        self.entries
            .get(id)
            .filter(|entry| entry.wire_id == wire_id)
    }

    /// Iterate resolved entries in exact `minecraft:registry_data` wire order.
    pub fn iter_wire_order(&self) -> impl Iterator<Item = &ResolvedDynamicRegistryEntry> {
        self.ordered_ids
            .iter()
            .filter_map(|id| self.entries.get(id))
    }
}

/// Atomically published datapack & dynamic registry state for one epoch.
#[derive(Debug, Clone)]
pub struct PublishedDatapackState {
    pub epoch: u64,
    pub lifetime: ContentLifetime,
    pub claimed_known_packs: Vec<KnownPack>,
    pub registries: BTreeMap<Id, ResolvedDynamicRegistry>,
    pub semantic_digest: Sha256Digest,
    pub content_snapshot: Option<PublishedContentSnapshot>,
}

impl PublishedDatapackState {
    pub fn is_valid_for(&self, epoch: u64, lifetime: &ContentLifetime) -> bool {
        self.epoch == epoch
            && &self.lifetime == lifetime
            && self
                .content_snapshot
                .as_ref()
                .is_none_or(|s| !s.is_revoked() && s.epoch() == epoch && s.lifetime() == lifetime)
    }
}

/// Atomically published, semantically verified resource pack.
#[derive(Debug, Clone)]
pub struct VerifiedResourcePack {
    pub id: [u8; 16],
    pub url: String,
    pub sha1: Sha1Digest,
    pub sha256: Sha256Digest,
    pub semantic_digest: Sha256Digest,
    pub applied_domains: BTreeSet<ResourceAssetDomain>,
    pub required: bool,
    pub epoch: u64,
    pub lifetime: ContentLifetime,
    pub content_publication_id: Option<u64>,
    pub content_snapshot: Option<PublishedContentSnapshot>,
}

impl VerifiedResourcePack {
    pub fn is_valid_for(&self, epoch: u64, lifetime: &ContentLifetime) -> bool {
        self.epoch == epoch
            && &self.lifetime == lifetime
            && self
                .content_snapshot
                .as_ref()
                .is_none_or(|s| !s.is_revoked() && s.epoch() == epoch && s.lifetime() == lifetime)
    }
}

/// Transactional host consumer receiving two-phase datapack and resource-pack commits.
///
/// Rollback and revoke hooks MUST NOT panic (they run in `Drop` guards during unwind).
/// Live hosts must retain, load, and activate the exact verified `archive` passed to
/// `stage_resource_pack` before returning `Ok(())` from `activate_resource_pack` and
/// sending `SuccessfullyLoaded` to the server.
pub trait ResourceSemanticsConsumer {
    fn stage_datapack_state(&mut self, epoch: u64, state: &PublishedDatapackState) -> Result<()>;
    fn activate_datapack_state(&mut self, epoch: u64) -> Result<()>;
    fn rollback_datapack_state(&mut self, epoch: u64);

    fn stage_resource_pack(
        &mut self,
        epoch: u64,
        pack: &VerifiedResourcePack,
        archive: &ResourcePackArchive,
    ) -> Result<()>;
    fn activate_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()>;
    fn rollback_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()>;
    fn pop_resource_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()>;

    /// Revoke all state for `epoch`.
    ///
    /// MUST NOT panic (runs in `Drop` guards during unwind). Custom consumers
    /// requiring confirmed teardown must record non-panicking failures
    /// internally and surface them from [`Self::verify_clean_state`] (as
    /// [`ResourceSemanticsEndpoint`] does).
    fn revoke_epoch(&mut self, epoch: u64);
    fn verify_clean_state(&self) -> Result<()>;
}

const LEASE_STATE_MOUNTING: u8 = 0;
const LEASE_STATE_LIVE: u8 = 1;
const LEASE_STATE_REVOKED: u8 = 2;

/// Shared live authorization lease handed to a [`ResourcePackAssetMounter`]
/// when a verified resource pack is mounted.
///
/// Starts non-live (`is_live() == false`) while
/// [`ResourcePackAssetMounter::mount_verified_pack`] is running, transitions to
/// live only once `activate_resource_pack` commits the pack as active, and
/// transitions immediately back to non-live on Step 19
/// [`PublishedContentSnapshot`] revocation or Step 24 unmount/rollback/drop.
/// Asset backends serving mounted pack files independently of
/// [`ResourceSemanticsEndpoint`] lookups MUST gate reads on [`Self::is_live`]
/// or [`Self::is_live_for`].
#[derive(Debug, Clone)]
pub struct MountedPackLease {
    epoch: u64,
    pack_id: [u8; 16],
    lifetime: ContentLifetime,
    semantic_digest: Sha256Digest,
    endpoint_state: Arc<AtomicU8>,
    content_snapshot: Option<PublishedContentSnapshot>,
}

impl MountedPackLease {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn pack_id(&self) -> [u8; 16] {
        self.pack_id
    }

    pub fn lifetime(&self) -> &ContentLifetime {
        &self.lifetime
    }

    pub fn semantic_digest(&self) -> Sha256Digest {
        self.semantic_digest
    }

    pub fn content_publication_id(&self) -> Option<u64> {
        self.content_snapshot
            .as_ref()
            .map(PublishedContentSnapshot::publication_id)
    }

    /// Returns `true` only once the endpoint has committed this mount as active
    /// (never during `mount_verified_pack`), while it has not been
    /// revoked/unmounted/dropped, and while any bound Step 19 content snapshot
    /// remains unrevoked.
    pub fn is_live(&self) -> bool {
        self.endpoint_state.load(Ordering::Acquire) == LEASE_STATE_LIVE
            && self
                .content_snapshot
                .as_ref()
                .is_none_or(|s| !s.is_revoked())
    }

    /// Returns `true` only if `(epoch, lifetime)` matches and [`Self::is_live`]
    /// holds.
    pub fn is_live_for(&self, epoch: u64, lifetime: &ContentLifetime) -> bool {
        self.epoch == epoch && &self.lifetime == lifetime && self.is_live()
    }
}

/// Host-supplied asset mounter required by [`ResourceSemanticsEndpoint`]
/// before a verified resource pack can stage, activate, and report
/// `SuccessfullyLoaded`.
///
/// Backends serving mounted pack assets independently MUST gate every read on
/// the supplied [`MountedPackLease::is_live`] / [`MountedPackLease::is_live_for`].
/// The lease stays non-live throughout `mount_verified_pack` and becomes live
/// only after `activate_resource_pack` commits the pack as active; revocation
/// of the bound Step 19 snapshot or Step 24 unmount, rollback, or drop reverts
/// it immediately. Unmount hooks MUST NOT panic (they run during rollback,
/// revocation, and drop) and MUST return `Err(_)` whenever the backend fails to
/// release the mount so the live session poisons immediately instead of
/// admitting further packs.
pub trait ResourcePackAssetMounter {
    fn mount_verified_pack(
        &mut self,
        epoch: u64,
        pack: &VerifiedResourcePack,
        archive: &ResourcePackArchive,
        lease: MountedPackLease,
    ) -> Result<()>;
    fn unmount_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()>;
    /// Verify that `(epoch, pack_id)` is no longer mounted in the backend.
    fn verify_pack_unmounted(&self, epoch: u64, pack_id: [u8; 16]) -> Result<()>;
    /// Verify that no packs from `epoch` remain mounted in the backend.
    fn verify_epoch_unmounted(&self, epoch: u64) -> Result<()>;
    fn verify_clean_state(&self) -> Result<()>;
}

/// Sole-owner asset mounter extracted from [`ResourceSemanticsEndpoint`]
/// together with its complete cleanup scope (every epoch that still had
/// staged, active, or unconfirmed unmounts and any recorded teardown error).
pub struct ExtractedAssetMounter {
    pub mounter: Box<dyn ResourcePackAssetMounter>,
    pub epochs_needing_cleanup: BTreeSet<u64>,
    pub last_unmount_error: Option<Error>,
}

impl fmt::Debug for ExtractedAssetMounter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtractedAssetMounter")
            .field("epochs_needing_cleanup", &self.epochs_needing_cleanup)
            .field("last_unmount_error", &self.last_unmount_error)
            .finish()
    }
}

/// Concrete in-memory transactional consumer for Step 24.
///
/// Deliberately has no `Default`. `new()` builds a datapack-only endpoint that
/// refuses resource-pack staging/activation with [`Error::UnsupportedTask`] so
/// a host can never acknowledge `SuccessfullyLoaded` without live asset
/// mounting. Use [`Self::with_asset_mounter`] to attach a host
/// [`ResourcePackAssetMounter`] that mounts the exact verified
/// [`ResourcePackArchive`] with a live [`MountedPackLease`] before activation
/// succeeds.
pub struct ResourceSemanticsEndpoint {
    staged_datapack: Option<PublishedDatapackState>,
    active_datapack: Option<PublishedDatapackState>,

    staged_packs: BTreeMap<[u8; 16], (VerifiedResourcePack, ResourcePackArchive)>,
    active_packs: BTreeMap<[u8; 16], (VerifiedResourcePack, ResourcePackArchive, Arc<AtomicU8>)>,
    max_total_archive_bytes: usize,
    pending_unmount_epochs: BTreeSet<u64>,
    last_unmount_error: Option<Error>,
    mounter: Option<Box<dyn ResourcePackAssetMounter>>,
}

impl fmt::Debug for ResourceSemanticsEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceSemanticsEndpoint")
            .field("has_staged_datapack", &self.staged_datapack.is_some())
            .field("has_active_datapack", &self.active_datapack.is_some())
            .field("staged_pack_count", &self.staged_packs.len())
            .field("active_pack_count", &self.active_packs.len())
            .field("max_total_archive_bytes", &self.max_total_archive_bytes)
            .field(
                "pending_unmount_epoch_count",
                &self.pending_unmount_epochs.len(),
            )
            .field("has_unmount_error", &self.last_unmount_error.is_some())
            .field("has_asset_mounter", &self.mounter.is_some())
            .finish()
    }
}

impl ResourceSemanticsEndpoint {
    /// Construct a datapack-only endpoint with no attached asset mounter.
    ///
    /// Resource-pack staging and activation fail closed with
    /// [`Error::UnsupportedTask`] until a host attaches a
    /// [`ResourcePackAssetMounter`] via [`Self::with_asset_mounter`].
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            staged_datapack: None,
            active_datapack: None,
            staged_packs: BTreeMap::new(),
            active_packs: BTreeMap::new(),
            max_total_archive_bytes: MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES,
            pending_unmount_epochs: BTreeSet::new(),
            last_unmount_error: None,
            mounter: None,
        }
    }

    /// Construct an endpoint enforcing live asset mounting via `mounter`
    /// before any resource pack can activate and report `SuccessfullyLoaded`.
    pub fn with_asset_mounter(mounter: Box<dyn ResourcePackAssetMounter>) -> Self {
        Self {
            staged_datapack: None,
            active_datapack: None,
            staged_packs: BTreeMap::new(),
            active_packs: BTreeMap::new(),
            max_total_archive_bytes: MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES,
            pending_unmount_epochs: BTreeSet::new(),
            last_unmount_error: None,
            mounter: Some(mounter),
        }
    }

    fn retained_archive_bytes(&self) -> usize {
        self.staged_packs
            .values()
            .map(|(_, a)| a.raw_archive_bytes.len())
            .chain(
                self.active_packs
                    .values()
                    .map(|(_, a, _)| a.raw_archive_bytes.len()),
            )
            .fold(0usize, usize::saturating_add)
    }

    /// Update the aggregate staged + active archive byte cap retained by this
    /// endpoint (must be within `1..=MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES` and
    /// at least the total bytes currently staged or active).
    pub fn set_max_total_archive_bytes(&mut self, max_bytes: usize) -> Result<()> {
        if max_bytes == 0 {
            return Err(Error::Invalid("max_total_archive_bytes"));
        }
        if max_bytes > MAX_ACTIVE_RESOURCE_PACK_TOTAL_BYTES {
            return Err(Error::Limit("max_total_archive_bytes"));
        }
        if max_bytes < self.retained_archive_bytes() {
            return Err(Error::Limit(
                "max_total_archive_bytes below currently retained archives",
            ));
        }
        self.max_total_archive_bytes = max_bytes;
        Ok(())
    }

    /// Builder variant of [`Self::set_max_total_archive_bytes`].
    ///
    /// Preserves ownership of `self` on rejection (`Err((err, Box::new(self)))`)
    /// without dropping the endpoint, revoking active leases, or unmounting
    /// packs.
    pub fn with_max_total_archive_bytes(
        mut self,
        max_bytes: usize,
    ) -> std::result::Result<Self, (Error, Box<Self>)> {
        if let Err(err) = self.set_max_total_archive_bytes(max_bytes) {
            return Err((err, Box::new(self)));
        }
        Ok(self)
    }

    /// Borrow the attached asset mounter, if any.
    pub fn asset_mounter(&self) -> Option<&dyn ResourcePackAssetMounter> {
        self.mounter.as_deref()
    }

    /// Mutably borrow the attached asset mounter, if any, for recovery or
    /// quarantine after a failed unmount.
    pub fn asset_mounter_mut(&mut self) -> Option<&mut (dyn ResourcePackAssetMounter + 'static)> {
        self.mounter.as_deref_mut()
    }

    /// Revoke all mounted leases, clear local records, and return ownership of
    /// the attached sole-owner asset mounter together with every epoch that
    /// still needs cleanup (staged, active, or previously failed teardown) and
    /// any recorded teardown error.
    pub fn into_asset_mounter_with_recovery(mut self) -> Option<ExtractedAssetMounter> {
        let mut epochs_needing_cleanup = std::mem::take(&mut self.pending_unmount_epochs);
        for (p, _) in self.staged_packs.values() {
            epochs_needing_cleanup.insert(p.epoch);
        }
        for (p, _, revoked) in self.active_packs.values() {
            revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
            epochs_needing_cleanup.insert(p.epoch);
        }
        self.staged_datapack = None;
        self.active_datapack = None;
        self.staged_packs.clear();
        self.active_packs.clear();
        let last_unmount_error = self.last_unmount_error.take();
        self.mounter.take().map(|mounter| ExtractedAssetMounter {
            mounter,
            epochs_needing_cleanup,
            last_unmount_error,
        })
    }

    /// Revoke all mounted leases, clear local records, and return ownership of
    /// the attached sole-owner asset mounter for external quarantine.
    ///
    /// Hosts transferring cleanup ownership to another recovery owner should
    /// prefer [`Self::into_asset_mounter_with_recovery`] so the set of epochs
    /// needing unmount and the recorded teardown error are transferred alongside
    /// the mounter.
    pub fn into_asset_mounter(self) -> Option<Box<dyn ResourcePackAssetMounter>> {
        self.into_asset_mounter_with_recovery().map(|e| e.mounter)
    }

    /// Borrow the set of epochs that have recorded unconfirmed unmount or
    /// clean-state teardown failures and must be cleaned via
    /// [`Self::retry_unmount_epoch`].
    pub fn pending_unmount_epochs(&self) -> &BTreeSet<u64> {
        &self.pending_unmount_epochs
    }

    /// Re-verify endpoint and mounter clean state to clear a sticky
    /// clean-state failure when no pending unmount epochs or local
    /// staged/active state remain.
    ///
    /// Unlike [`Self::retry_unmount_epoch`], this performs no `unmount_pack`
    /// call and refuses if any epoch remains in
    /// [`Self::pending_unmount_epochs`] or any staged/active state is still
    /// present.
    pub fn confirm_clean_state_recovery(&mut self) -> Result<()> {
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if self.staged_datapack.is_some()
            || self.active_datapack.is_some()
            || !self.staged_packs.is_empty()
            || !self.active_packs.is_empty()
        {
            return Err(Error::State(
                "resource semantics endpoint retains active or staged state",
            ));
        }
        if let Some(mounter) = self.mounter.as_ref() {
            if let Err(err) = mounter.verify_clean_state() {
                self.last_unmount_error.get_or_insert(err.clone());
                return Err(err);
            }
        }
        self.last_unmount_error = None;
        Ok(())
    }

    /// Retry epoch teardown/unmount and verify the endpoint and mounter are
    /// clean afterward.
    ///
    /// When multiple epochs have pending unmounts (or other epochs remain
    /// active/staged), a successful unmount removes `epoch` from
    /// [`Self::pending_unmount_epochs`] without reinserting it and returns
    /// `Err(Error::State(_))` until all remaining pending epochs and local
    /// state are also cleaned and mounter clean-state verification succeeds.
    pub fn retry_unmount_epoch(&mut self, epoch: u64) -> Result<()> {
        if self
            .staged_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.staged_datapack = None;
        }
        if self
            .active_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.active_datapack = None;
        }
        self.pop_resource_pack(epoch, None)?;
        self.pending_unmount_epochs.remove(&epoch);
        self.confirm_clean_state_recovery()
    }

    /// Eagerly remove and unmount any staged or active state bound to a
    /// revoked Step 19 [`PublishedContentSnapshot`]. Returns the number of
    /// distinct resource packs pruned, or the first unmount/clean-state error.
    pub fn prune_revoked_mounts(&mut self) -> Result<usize> {
        if self.staged_datapack.as_ref().is_some_and(|s| {
            s.content_snapshot
                .as_ref()
                .is_some_and(PublishedContentSnapshot::is_revoked)
        }) {
            self.staged_datapack = None;
        }
        if self.active_datapack.as_ref().is_some_and(|s| {
            s.content_snapshot
                .as_ref()
                .is_some_and(PublishedContentSnapshot::is_revoked)
        }) {
            self.active_datapack = None;
        }
        let mut to_unmount: BTreeSet<(u64, [u8; 16])> = BTreeSet::new();
        for (id, (p, _)) in &self.staged_packs {
            if p.content_snapshot
                .as_ref()
                .is_some_and(PublishedContentSnapshot::is_revoked)
            {
                to_unmount.insert((p.epoch, *id));
            }
        }
        for (id, (p, _, _)) in &self.active_packs {
            if p.content_snapshot
                .as_ref()
                .is_some_and(PublishedContentSnapshot::is_revoked)
            {
                to_unmount.insert((p.epoch, *id));
            }
        }
        let mut first_err: Option<Error> = None;
        for &(epoch, pack_id) in &to_unmount {
            if self
                .staged_packs
                .get(&pack_id)
                .is_some_and(|(p, _)| p.epoch == epoch)
            {
                self.staged_packs.remove(&pack_id);
            }
            if self
                .active_packs
                .get(&pack_id)
                .is_some_and(|(p, _, _)| p.epoch == epoch)
            {
                if let Some((_, _, revoked)) = self.active_packs.remove(&pack_id) {
                    revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
                }
            }
            if let Some(mounter) = self.mounter.as_mut() {
                let res = mounter
                    .unmount_pack(epoch, Some(pack_id))
                    .and_then(|()| mounter.verify_pack_unmounted(epoch, pack_id));
                if let Err(err) = res {
                    self.pending_unmount_epochs.insert(epoch);
                    self.last_unmount_error.get_or_insert(err.clone());
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if self.staged_packs.is_empty() && self.active_packs.is_empty() {
            if let Some(mounter) = self.mounter.as_ref() {
                if let Err(err) = mounter.verify_clean_state() {
                    for &(epoch, _) in &to_unmount {
                        self.pending_unmount_epochs.insert(epoch);
                    }
                    self.last_unmount_error.get_or_insert(err.clone());
                    return Err(err);
                }
            }
        }
        Ok(to_unmount.len())
    }

    /// Return the active datapack state only if `(epoch, lifetime)` matches and
    /// any bound Step 19 snapshot remains unrevoked.
    pub fn active_datapack_state(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
    ) -> Option<&PublishedDatapackState> {
        self.active_datapack
            .as_ref()
            .filter(|s| s.is_valid_for(epoch, lifetime))
    }

    /// Return all active verified resource packs matching `(epoch, lifetime)`
    /// whose bound Step 19 snapshot (if any) remains unrevoked.
    pub fn active_resource_packs(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
    ) -> Vec<&VerifiedResourcePack> {
        self.active_packs
            .values()
            .filter(|(pack, _, revoked)| {
                revoked.load(Ordering::Acquire) == LEASE_STATE_LIVE
                    && pack.is_valid_for(epoch, lifetime)
            })
            .map(|(pack, _, _)| pack)
            .collect()
    }

    /// Return the verified archive for an active resource pack only if
    /// `(epoch, lifetime)` matches and any bound Step 19 snapshot remains unrevoked.
    pub fn active_resource_pack_archive(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        pack_id: [u8; 16],
    ) -> Option<&ResourcePackArchive> {
        self.active_packs
            .get(&pack_id)
            .filter(|(pack, _, revoked)| {
                revoked.load(Ordering::Acquire) == LEASE_STATE_LIVE
                    && pack.is_valid_for(epoch, lifetime)
            })
            .map(|(_, archive, _)| archive)
    }

    /// Look up one resolved dynamic registry entry, failing closed on wrong
    /// epoch/lifetime, missing entry, or revoked Step 19 content snapshot.
    pub fn resolve_datapack_entry(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        registry: &Id,
        entry: &Id,
    ) -> Result<&ResolvedDynamicRegistryEntry> {
        let state = self
            .active_datapack_state(epoch, lifetime)
            .ok_or(Error::State("no valid published datapack state"))?;
        let reg = state
            .registries
            .get(registry)
            .ok_or_else(|| Error::Missing(format!("dynamic registry {registry}")))?;
        reg.entries
            .get(entry)
            .ok_or_else(|| Error::Missing(format!("dynamic registry entry {registry}::{entry}")))
    }

    /// Look up one resolved dynamic registry entry by its 0-based
    /// `minecraft:registry_data` wire numeric ID, failing closed on wrong
    /// epoch/lifetime, missing entry, or revoked Step 19 content snapshot.
    pub fn resolve_datapack_entry_by_wire_id(
        &self,
        epoch: u64,
        lifetime: &ContentLifetime,
        registry: &Id,
        wire_id: u32,
    ) -> Result<&ResolvedDynamicRegistryEntry> {
        let state = self
            .active_datapack_state(epoch, lifetime)
            .ok_or(Error::State("no valid published datapack state"))?;
        let reg = state
            .registries
            .get(registry)
            .ok_or_else(|| Error::Missing(format!("dynamic registry {registry}")))?;
        reg.resolve_by_wire_id(wire_id)
            .ok_or_else(|| Error::Missing(format!("dynamic registry entry {registry}#{wire_id}")))
    }
}

impl ResourceSemanticsConsumer for ResourceSemanticsEndpoint {
    fn stage_datapack_state(&mut self, epoch: u64, state: &PublishedDatapackState) -> Result<()> {
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if epoch == 0 || state.epoch != epoch {
            return Err(Error::State("staged datapack epoch mismatch"));
        }
        if !state.is_valid_for(epoch, &state.lifetime) {
            return Err(Error::State(
                "staged datapack content snapshot is revoked or invalid",
            ));
        }
        for (reg_id, reg) in &state.registries {
            if &reg.registry != reg_id || reg.ordered_ids.len() != reg.entries.len() {
                return Err(Error::State("staged datapack registry wire order mismatch"));
            }
            for (idx, id) in reg.ordered_ids.iter().enumerate() {
                match reg.entries.get(id) {
                    Some(entry)
                        if usize::try_from(entry.wire_id).ok() == Some(idx) && &entry.id == id => {}
                    _ => return Err(Error::State("staged datapack entry wire_id mismatch")),
                }
            }
        }
        if self.staged_datapack.is_some() {
            return Err(Error::State("datapack stage already in progress"));
        }
        self.staged_datapack = Some(state.clone());
        Ok(())
    }

    fn activate_datapack_state(&mut self, epoch: u64) -> Result<()> {
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        match self.staged_datapack.as_ref() {
            Some(s) if s.epoch == epoch => {
                if !s.is_valid_for(epoch, &s.lifetime) {
                    return Err(Error::State(
                        "staged datapack content snapshot was revoked before activation",
                    ));
                }
            }
            _ => return Err(Error::State("no staged datapack state for epoch")),
        }
        let staged = self
            .staged_datapack
            .take()
            .ok_or(Error::State("no staged datapack state"))?;
        self.active_datapack = Some(staged);
        Ok(())
    }

    fn rollback_datapack_state(&mut self, epoch: u64) {
        if self
            .staged_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.staged_datapack = None;
        }
        if self
            .active_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.active_datapack = None;
        }
    }

    fn stage_resource_pack(
        &mut self,
        epoch: u64,
        pack: &VerifiedResourcePack,
        archive: &ResourcePackArchive,
    ) -> Result<()> {
        if self.mounter.is_none() {
            return Err(Error::UnsupportedTask(
                "no ResourcePackAssetMounter attached; refusing to acknowledge resource pack without live asset mount"
                    .into(),
            ));
        }
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if epoch == 0 || pack.epoch != epoch {
            return Err(Error::State("staged resource pack epoch mismatch"));
        }
        if !pack.is_valid_for(epoch, &pack.lifetime) {
            return Err(Error::State(
                "staged resource pack content snapshot is revoked or invalid",
            ));
        }
        if self.staged_packs.contains_key(&pack.id) {
            return Err(Error::State("resource pack stage already in progress"));
        }
        if self.active_packs.contains_key(&pack.id) {
            return Err(Error::State("resource pack already active"));
        }
        let current_bytes = self.retained_archive_bytes();
        bounded_add(
            current_bytes,
            archive.raw_archive_bytes.len(),
            self.max_total_archive_bytes,
            "endpoint active resource pack total bytes",
        )?;
        let archive_sha1 = Sha1Digest::compute(&archive.raw_archive_bytes);
        let archive_sha256 = Sha256Digest::compute(&archive.raw_archive_bytes);
        if archive_sha1 != pack.sha1
            || archive_sha256 != pack.sha256
            || archive.semantic_digest(archive_sha1, archive_sha256) != pack.semantic_digest
        {
            return Err(Error::State(
                "staged resource pack archive does not match verified descriptor",
            ));
        }
        self.staged_packs
            .insert(pack.id, (pack.clone(), archive.clone()));
        Ok(())
    }

    fn activate_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        struct LeaseAbortGuard {
            state: Arc<AtomicU8>,
            armed: bool,
        }
        impl Drop for LeaseAbortGuard {
            fn drop(&mut self) {
                if self.armed {
                    self.state.store(LEASE_STATE_REVOKED, Ordering::Release);
                }
            }
        }

        if self.mounter.is_none() {
            return Err(Error::UnsupportedTask(
                "no ResourcePackAssetMounter attached; refusing to acknowledge resource pack without live asset mount"
                    .into(),
            ));
        }
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if self.retained_archive_bytes() > self.max_total_archive_bytes {
            return Err(Error::Limit("endpoint active resource pack total bytes"));
        }
        let endpoint_state = Arc::new(AtomicU8::new(LEASE_STATE_MOUNTING));
        let mut lease_guard = LeaseAbortGuard {
            state: Arc::clone(&endpoint_state),
            armed: true,
        };
        let Some(mounter) = self.mounter.as_mut() else {
            return Err(Error::UnsupportedTask(
                "no ResourcePackAssetMounter attached; refusing to acknowledge resource pack without live asset mount"
                    .into(),
            ));
        };
        match self.staged_packs.get(&pack_id) {
            Some((p, archive)) if p.epoch == epoch => {
                if !p.is_valid_for(epoch, &p.lifetime) {
                    return Err(Error::State(
                        "staged resource pack content snapshot was revoked before activation",
                    ));
                }
                let lease = MountedPackLease {
                    epoch,
                    pack_id,
                    lifetime: p.lifetime.clone(),
                    semantic_digest: p.semantic_digest,
                    endpoint_state: Arc::clone(&endpoint_state),
                    content_snapshot: p.content_snapshot.clone(),
                };
                mounter.mount_verified_pack(epoch, p, archive, lease)?;
                if !p.is_valid_for(epoch, &p.lifetime) {
                    let unmount_res = mounter
                        .unmount_pack(epoch, Some(pack_id))
                        .and_then(|()| mounter.verify_pack_unmounted(epoch, pack_id));
                    if let Err(err) = unmount_res {
                        self.pending_unmount_epochs.insert(epoch);
                        self.last_unmount_error.get_or_insert(err);
                    }
                    return Err(Error::State(
                        "staged resource pack content snapshot was revoked during mount",
                    ));
                }
            }
            _ => return Err(Error::State("no staged resource pack for epoch")),
        }
        let (pack, archive) = self
            .staged_packs
            .remove(&pack_id)
            .ok_or(Error::State("no staged resource pack"))?;
        self.active_packs
            .insert(pack_id, (pack, archive, Arc::clone(&endpoint_state)));
        lease_guard.armed = false;
        endpoint_state.store(LEASE_STATE_LIVE, Ordering::Release);
        Ok(())
    }

    fn rollback_resource_pack(&mut self, epoch: u64, pack_id: [u8; 16]) -> Result<()> {
        if self
            .staged_packs
            .get(&pack_id)
            .is_some_and(|(p, _)| p.epoch == epoch)
        {
            self.staged_packs.remove(&pack_id);
        }
        if self
            .active_packs
            .get(&pack_id)
            .is_some_and(|(p, _, _)| p.epoch == epoch)
        {
            if let Some((_, _, revoked)) = self.active_packs.remove(&pack_id) {
                revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
            }
        }
        let other_pending = self.pending_unmount_epochs.iter().any(|&e| e != epoch);
        if let Some(mounter) = self.mounter.as_mut() {
            let res = mounter
                .unmount_pack(epoch, Some(pack_id))
                .and_then(|()| mounter.verify_pack_unmounted(epoch, pack_id))
                .and_then(|()| {
                    if self.staged_packs.is_empty()
                        && self.active_packs.is_empty()
                        && !other_pending
                    {
                        mounter.verify_clean_state()
                    } else {
                        Ok(())
                    }
                });
            if let Err(err) = res {
                self.pending_unmount_epochs.insert(epoch);
                self.last_unmount_error.get_or_insert(err.clone());
                return Err(err);
            }
        }
        Ok(())
    }

    fn pop_resource_pack(&mut self, epoch: u64, pack_id: Option<[u8; 16]>) -> Result<()> {
        match pack_id {
            Some(id) => {
                if self
                    .staged_packs
                    .get(&id)
                    .is_some_and(|(p, _)| p.epoch == epoch)
                {
                    self.staged_packs.remove(&id);
                }
                if self
                    .active_packs
                    .get(&id)
                    .is_some_and(|(p, _, _)| p.epoch == epoch)
                {
                    if let Some((_, _, revoked)) = self.active_packs.remove(&id) {
                        revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
                    }
                }
            }
            None => {
                self.staged_packs.retain(|_, (p, _)| p.epoch != epoch);
                self.active_packs.retain(|_, (p, _, revoked)| {
                    if p.epoch == epoch {
                        revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
                        false
                    } else {
                        true
                    }
                });
            }
        }
        let other_pending = self.pending_unmount_epochs.iter().any(|&e| e != epoch);
        if let Some(mounter) = self.mounter.as_mut() {
            let res = mounter
                .unmount_pack(epoch, pack_id)
                .and_then(|()| match pack_id {
                    Some(id) => mounter.verify_pack_unmounted(epoch, id),
                    None => mounter.verify_epoch_unmounted(epoch),
                })
                .and_then(|()| {
                    if self.staged_packs.is_empty()
                        && self.active_packs.is_empty()
                        && !other_pending
                    {
                        mounter.verify_clean_state()
                    } else {
                        Ok(())
                    }
                });
            if let Err(err) = res {
                self.pending_unmount_epochs.insert(epoch);
                self.last_unmount_error.get_or_insert(err.clone());
                return Err(err);
            }
        }
        Ok(())
    }

    fn revoke_epoch(&mut self, epoch: u64) {
        if self
            .staged_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.staged_datapack = None;
        }
        if self
            .active_datapack
            .as_ref()
            .is_some_and(|s| s.epoch == epoch)
        {
            self.active_datapack = None;
        }
        let _ = self.pop_resource_pack(epoch, None);
    }

    fn verify_clean_state(&self) -> Result<()> {
        if self.staged_datapack.is_some()
            || self.active_datapack.is_some()
            || !self.staged_packs.is_empty()
            || !self.active_packs.is_empty()
        {
            return Err(Error::State(
                "resource semantics endpoint retains active or staged state",
            ));
        }
        if let Some(err) = self.last_unmount_error.as_ref() {
            return Err(err.clone());
        }
        if !self.pending_unmount_epochs.is_empty() {
            return Err(Error::State(
                "resource semantics endpoint has unconfirmed epoch unmounts",
            ));
        }
        if let Some(mounter) = self.mounter.as_ref() {
            mounter.verify_clean_state()?;
        }
        Ok(())
    }
}

impl Drop for ResourceSemanticsEndpoint {
    fn drop(&mut self) {
        let mut epochs: BTreeSet<u64> = self.pending_unmount_epochs.iter().copied().collect();
        for (p, _) in self.staged_packs.values() {
            epochs.insert(p.epoch);
        }
        for (p, _, revoked) in self.active_packs.values() {
            revoked.store(LEASE_STATE_REVOKED, Ordering::Release);
            epochs.insert(p.epoch);
        }
        self.staged_packs.clear();
        self.active_packs.clear();
        self.pending_unmount_epochs.clear();
        self.last_unmount_error = None;
        if let Some(mounter) = self.mounter.as_mut() {
            for epoch in epochs {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _ = mounter.unmount_pack(epoch, None);
                }));
            }
        }
    }
}

// ============================================================================
// Session outcomes, evidence, and rollback guards
// ============================================================================

/// Error returned by [`ResourceSemanticsSession::new`],
/// [`ResourceSemanticsSession::unavailable`], and
/// [`ResourceSemanticsSession::into_consumer`] when admission, teardown, or
/// clean-state verification fails.
///
/// Preserves ownership of the consumer so a host with sole ownership of its
/// [`ResourcePackAssetMounter`] or consumer handle can retry cleanup or
/// quarantine it rather than dropping the only handle. Deliberately does not
/// implement `From<ConsumerHandoffError<C>> for Error` so `?` cannot silently
/// discard the consumer.
pub struct ConsumerHandoffError<C> {
    error: Error,
    consumer: Option<C>,
}

impl<C> fmt::Debug for ConsumerHandoffError<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConsumerHandoffError")
            .field("error", &self.error)
            .field("has_consumer", &self.consumer.is_some())
            .finish()
    }
}

impl<C> fmt::Display for ConsumerHandoffError<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.error, f)
    }
}

impl<C> std::error::Error for ConsumerHandoffError<C> {}

impl<C> ConsumerHandoffError<C> {
    pub fn error(&self) -> &Error {
        &self.error
    }

    pub fn into_error(self) -> Error {
        self.error
    }

    pub fn consumer(&self) -> Option<&C> {
        self.consumer.as_ref()
    }

    pub fn consumer_mut(&mut self) -> Option<&mut C> {
        self.consumer.as_mut()
    }

    pub fn into_consumer(self) -> Option<C> {
        self.consumer
    }

    pub fn into_parts(self) -> (Error, Option<C>) {
        (self.error, self.consumer)
    }
}

/// Lifecycle state of [`ResourceSemanticsSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceSessionState {
    Active,
    Failed,
    Closed,
}

/// Outcome of handling `minecraft:select_known_packs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPacksSelectionOutcome {
    pub claimed: Vec<KnownPack>,
    pub skipped_uncertified: Vec<KnownPack>,
    pub response: SelectKnownPacksPacket,
    pub response_wire: Vec<u8>,
}

/// Summary of one accepted `minecraft:registry_data` packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRegistryDataSummary {
    pub registry: Id,
    pub total_entries: usize,
    pub resolved_from_known_packs: usize,
    pub inline_entries: usize,
}

/// Monotonic per-session offer token distinguishing repeated
/// `minecraft:resource_pack_push` offers across both same-UUID re-pushes and
/// reconnects (even if the caller reuses or lowers epoch numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourcePackOfferToken {
    session_id: u64,
    epoch: u64,
    id: [u8; 16],
    offer_seq: u64,
}

impl ResourcePackOfferToken {
    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn id(&self) -> [u8; 16] {
        self.id
    }

    pub fn offer_seq(&self) -> u64 {
        self.offer_seq
    }
}

/// Decision produced by `handle_resource_pack_push`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourcePackPushDecision {
    Accepted {
        offer: ResourcePackOfferToken,
        id: [u8; 16],
        required: bool,
        expected_sha1: ResourcePackHash,
        response: ResourcePackResponsePacket,
    },
    Rejected {
        id: [u8; 16],
        required: bool,
        reason: ResourcePackRejectionReason,
        response: ResourcePackResponsePacket,
        epoch_poisoned: bool,
    },
}

/// Outcome produced by `verify_and_apply_resource_pack`.
#[derive(Debug, Clone)]
pub enum ResourcePackApplyOutcome {
    Applied {
        pack: Box<VerifiedResourcePack>,
        responses: Vec<ResourcePackResponsePacket>,
    },
    Rejected {
        id: [u8; 16],
        required: bool,
        reason: ResourcePackRejectionReason,
        responses: Vec<ResourcePackResponsePacket>,
        epoch_poisoned: bool,
    },
    /// The offer token was previously canceled by `minecraft:resource_pack_pop`
    /// (for example before a same-UUID re-push) or originated from an earlier
    /// session (`0 < offer.session_id() < self.session_id()`, even if the
    /// caller reused or lowered epoch numbers). No live replacement offer or
    /// successor session state was touched and the epoch was not poisoned.
    StaleOffer { offer: ResourcePackOfferToken },
}

/// Outcome produced by `handle_resource_pack_pop`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackPopOutcome {
    pub popped_active: Vec<[u8; 16]>,
    pub discarded_pending: Vec<[u8; 16]>,
    pub discarded_offers: Vec<ResourcePackOfferToken>,
    pub responses: Vec<ResourcePackResponsePacket>,
}

/// Task-local readiness evidence for Step 24.
///
/// This is **not** permission to finish configuration or enter play.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSemanticsEvidence {
    pub epoch: u64,
    pub lifetime: ContentLifetime,
    pub claimed_known_packs: Vec<KnownPack>,
    pub committed_registry_count: usize,
    pub datapack_semantic_digest: Sha256Digest,
    pub active_resource_pack_ids: Vec<[u8; 16]>,
    pub content_publication_id: Option<u64>,
}

struct PendingResourcePack {
    offer: ResourcePackOfferToken,
    id: [u8; 16],
    url: String,
    expected_sha1: ResourcePackHash,
    required: bool,
}

enum PendingOfferLookup {
    Active(PendingResourcePack),
    StaleCanceled,
}

struct DatapackCommitGuard<'a, C: ResourceSemanticsConsumer> {
    consumer: &'a mut C,
    epoch: u64,
    armed: bool,
    session_state: &'a mut ResourceSessionState,
    failure: &'a mut Option<Error>,
    revocation_failed: &'a mut bool,
}

impl<C: ResourceSemanticsConsumer> Drop for DatapackCommitGuard<'_, C> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let epoch = self.epoch;
        let panicking = std::thread::panicking();
        if panicking {
            *self.session_state = ResourceSessionState::Failed;
            self.failure
                .get_or_insert(Error::State("datapack commit panicked"));
        }
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.consumer.rollback_datapack_state(epoch);
        }))
        .is_err()
        {
            *self.revocation_failed = true;
        }
        if panicking
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.consumer.revoke_epoch(epoch);
            }))
            .is_err()
        {
            *self.revocation_failed = true;
        }
    }
}

struct ResourcePackCommitGuard<'a, C: ResourceSemanticsConsumer> {
    consumer: &'a mut C,
    epoch: u64,
    pack_id: [u8; 16],
    armed: bool,
    session_state: &'a mut ResourceSessionState,
    failure: &'a mut Option<Error>,
    revocation_failed: &'a mut bool,
}

impl<C: ResourceSemanticsConsumer> Drop for ResourcePackCommitGuard<'_, C> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let epoch = self.epoch;
        let pack_id = self.pack_id;
        let panicking = std::thread::panicking();
        if panicking {
            *self.session_state = ResourceSessionState::Failed;
            self.failure
                .get_or_insert(Error::State("resource pack commit panicked"));
        }
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.consumer.rollback_resource_pack(epoch, pack_id)
        })) {
            Ok(Ok(())) => {}
            Ok(Err(_)) | Err(_) => {
                *self.revocation_failed = true;
                *self.session_state = ResourceSessionState::Failed;
                self.failure
                    .get_or_insert(Error::State("resource pack rollback failed"));
            }
        }
        if panicking
            && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.consumer.revoke_epoch(epoch);
            }))
            .is_err()
        {
            *self.revocation_failed = true;
        }
    }
}

struct PopUnwindGuard<'a, C: ResourceSemanticsConsumer> {
    consumer: &'a mut C,
    epoch: u64,
    armed: bool,
    session_state: &'a mut ResourceSessionState,
    failure: &'a mut Option<Error>,
    revocation_failed: &'a mut bool,
    pending_packs: &'a mut BTreeMap<[u8; 16], PendingResourcePack>,
    active_pack_bytes: &'a mut BTreeMap<[u8; 16], usize>,
    canceled_offers: &'a mut BTreeSet<ResourcePackOfferToken>,
    staged_registries: &'a mut BTreeMap<Id, ResolvedDynamicRegistry>,
    datapack_committed: &'a mut bool,
}

impl<C: ResourceSemanticsConsumer> Drop for PopUnwindGuard<'_, C> {
    fn drop(&mut self) {
        if !self.armed || !std::thread::panicking() {
            return;
        }
        *self.session_state = ResourceSessionState::Failed;
        self.failure
            .get_or_insert(Error::State("resource pack pop panicked"));
        self.pending_packs.clear();
        self.active_pack_bytes.clear();
        self.canceled_offers.clear();
        self.staged_registries.clear();
        *self.datapack_committed = false;
        let epoch = self.epoch;
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.consumer.revoke_epoch(epoch);
        }))
        .is_err()
        {
            *self.revocation_failed = true;
        }
    }
}

static NEXT_RESOURCE_SEMANTICS_SESSION_ID: AtomicU64 = AtomicU64::new(1);

fn allocate_session_id() -> Result<u64> {
    let mut cur = NEXT_RESOURCE_SEMANTICS_SESSION_ID.load(Ordering::Relaxed);
    loop {
        let Some(next) = cur.checked_add(1) else {
            return Err(Error::Limit("resource semantics session id"));
        };
        match NEXT_RESOURCE_SEMANTICS_SESSION_ID.compare_exchange_weak(
            cur,
            next,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(allocated) => return Ok(allocated),
            Err(observed) => cur = observed,
        }
    }
}

/// Epoch-scoped coordinator enforcing resource and datapack semantic parity.
/// Deliberately has no `Default`.
pub struct ResourceSemanticsSession<C: ResourceSemanticsConsumer> {
    session_id: u64,
    epoch: u64,
    inventory_state: ResourceSemanticsInventoryState,
    current_lifetime: Option<ContentLifetime>,
    consumer: Option<C>,
    state: ResourceSessionState,
    failure: Option<Error>,
    revocation_failed: bool,
    entered_play: bool,

    content_snapshot: Option<PublishedContentSnapshot>,
    datapack_validator: Option<Arc<dyn DatapackEntrySemanticValidator>>,
    resource_pack_validator: Option<Arc<dyn ResourcePackSemanticValidator>>,

    select_known_packs_done: bool,
    claimed_known_packs: Vec<KnownPack>,
    staged_registries: BTreeMap<Id, ResolvedDynamicRegistry>,
    total_registry_data_entries: usize,
    datapack_committed: bool,
    datapack_digest: Option<Sha256Digest>,

    resource_pack_events: usize,
    next_offer_seq: u64,
    pending_packs: BTreeMap<[u8; 16], PendingResourcePack>,
    canceled_offers: BTreeSet<ResourcePackOfferToken>,
    active_pack_bytes: BTreeMap<[u8; 16], usize>,
}

impl<C: ResourceSemanticsConsumer> ResourceSemanticsSession<C> {
    fn validate_consumer_for_admission(
        epoch: u64,
        consumer: C,
    ) -> std::result::Result<(u64, C), ConsumerHandoffError<C>> {
        if epoch == 0 {
            return Err(ConsumerHandoffError {
                error: Error::Invalid("resource semantics epoch must be non-zero"),
                consumer: Some(consumer),
            });
        }
        let clean_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            consumer.verify_clean_state()
        }));
        match clean_res {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                return Err(ConsumerHandoffError {
                    error,
                    consumer: Some(consumer),
                });
            }
            Err(_) => {
                return Err(ConsumerHandoffError {
                    error: Error::State("resource semantics consumer verify_clean_state panicked"),
                    consumer: Some(consumer),
                });
            }
        }
        let session_id = match allocate_session_id() {
            Ok(id) => id,
            Err(error) => {
                return Err(ConsumerHandoffError {
                    error,
                    consumer: Some(consumer),
                });
            }
        };
        Ok((session_id, consumer))
    }

    /// Construct an explicitly unavailable session. All known-pack claims and
    /// resource-pack semantic approvals fail closed.
    ///
    /// Preserves ownership of `consumer` inside [`ConsumerHandoffError`] on
    /// admission failure so sole-owner hosts can retry cleanup or quarantine.
    pub fn unavailable(
        epoch: u64,
        reason: ResourceSemanticsUnavailableReason,
        consumer: C,
    ) -> std::result::Result<Self, ConsumerHandoffError<C>> {
        let (session_id, consumer) = Self::validate_consumer_for_admission(epoch, consumer)?;
        Ok(Self {
            session_id,
            epoch,
            inventory_state: ResourceSemanticsInventoryState::Unavailable(reason),
            current_lifetime: None,
            consumer: Some(consumer),
            state: ResourceSessionState::Active,
            failure: None,
            revocation_failed: false,
            entered_play: false,
            content_snapshot: None,
            datapack_validator: None,
            resource_pack_validator: None,
            select_known_packs_done: false,
            claimed_known_packs: Vec::new(),
            staged_registries: BTreeMap::new(),
            total_registry_data_entries: 0,
            datapack_committed: false,
            datapack_digest: None,
            resource_pack_events: 0,
            next_offer_seq: 0,
            pending_packs: BTreeMap::new(),
            canceled_offers: BTreeSet::new(),
            active_pack_bytes: BTreeMap::new(),
        })
    }

    /// Construct a session backed by a validated [`HostResourceSemanticsInventory`].
    ///
    /// Preserves ownership of `consumer` inside [`ConsumerHandoffError`] on
    /// admission failure so sole-owner hosts can retry cleanup or quarantine.
    pub fn new(
        epoch: u64,
        inventory: HostResourceSemanticsInventory,
        consumer: C,
    ) -> std::result::Result<Self, ConsumerHandoffError<C>> {
        let (session_id, consumer) = Self::validate_consumer_for_admission(epoch, consumer)?;
        let lifetime = inventory.lifetime().clone();
        Ok(Self {
            session_id,
            epoch,
            inventory_state: ResourceSemanticsInventoryState::Known(Box::new(inventory)),
            current_lifetime: Some(lifetime),
            consumer: Some(consumer),
            state: ResourceSessionState::Active,
            failure: None,
            revocation_failed: false,
            entered_play: false,
            content_snapshot: None,
            datapack_validator: None,
            resource_pack_validator: None,
            select_known_packs_done: false,
            claimed_known_packs: Vec::new(),
            staged_registries: BTreeMap::new(),
            total_registry_data_entries: 0,
            datapack_committed: false,
            datapack_digest: None,
            resource_pack_events: 0,
            next_offer_seq: 0,
            pending_packs: BTreeMap::new(),
            canceled_offers: BTreeSet::new(),
            active_pack_bytes: BTreeMap::new(),
        })
    }

    /// Monotonic process-local identity distinguishing this session instance
    /// across reconnects regardless of caller epoch numbering.
    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn state(&self) -> ResourceSessionState {
        self.state
    }

    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }

    pub fn consumer(&self) -> Option<&C> {
        self.consumer.as_ref()
    }

    pub fn set_datapack_validator(&mut self, validator: Arc<dyn DatapackEntrySemanticValidator>) {
        self.datapack_validator = Some(validator);
    }

    pub fn set_resource_pack_validator(
        &mut self,
        validator: Arc<dyn ResourcePackSemanticValidator>,
    ) {
        self.resource_pack_validator = Some(validator);
    }

    /// Bind an unrevoked Step 19 [`PublishedContentSnapshot`] for exact
    /// `(epoch, lifetime)` alignment and content-reference validation.
    ///
    /// Must be called before datapack or resource-pack processing begins,
    /// matching NeoForge 21.1.248 configuration order (`neoforge:sync_registries`
    /// precedes `minecraft:synchronize_registries` and
    /// `minecraft:server_resource_pack`).
    pub fn bind_content_snapshot(&mut self, snapshot: PublishedContentSnapshot) -> Result<()> {
        self.ensure_active()?;
        if self.content_snapshot.is_some() {
            return Err(self.poison(Error::State("content snapshot already bound for epoch")));
        }
        if self.select_known_packs_done
            || self.datapack_committed
            || !self.pending_packs.is_empty()
            || !self.active_pack_bytes.is_empty()
            || self.resource_pack_events > 0
            || self.entered_play
        {
            return Err(self.poison(Error::State(
                "content snapshot must be bound before datapack or resource-pack processing",
            )));
        }
        let inv = self.known_inventory_checked()?;
        if snapshot.is_revoked() {
            return Err(self.poison(Error::State("bound content snapshot is revoked")));
        }
        if snapshot.epoch() != self.epoch || snapshot.lifetime() != inv.lifetime() {
            return Err(self.poison(Error::State("content snapshot epoch or lifetime mismatch")));
        }
        for req in inv.required_content_registries() {
            if snapshot.table(req).is_err() {
                return Err(self.poison(Error::Missing(format!(
                    "required content registry {req} missing from bound snapshot"
                ))));
            }
        }
        self.content_snapshot = Some(snapshot);
        Ok(())
    }

    fn ensure_active(&mut self) -> Result<()> {
        if self.state != ResourceSessionState::Active {
            return Err(Error::State("resource semantics session is not active"));
        }
        if self.revocation_failed {
            return Err(self.poison(Error::State(
                "resource semantics consumer revocation previously failed",
            )));
        }
        if self
            .content_snapshot
            .as_ref()
            .is_some_and(PublishedContentSnapshot::is_revoked)
        {
            return Err(self.poison(Error::State("bound content snapshot was revoked")));
        }
        Ok(())
    }

    fn ensure_configuration_phase(&mut self) -> Result<()> {
        if self.entered_play {
            return Err(self.poison(Error::State("configuration operation after play phase")));
        }
        Ok(())
    }

    fn observe_phase(&mut self, phase: Phase) -> Result<()> {
        match phase {
            Phase::Configuration if self.entered_play => {
                Err(self.poison(Error::State("configuration packet after play phase")))
            }
            Phase::Play => {
                self.entered_play = true;
                Ok(())
            }
            Phase::Configuration => Ok(()),
        }
    }

    fn known_inventory_checked(&self) -> Result<&HostResourceSemanticsInventory> {
        match &self.inventory_state {
            ResourceSemanticsInventoryState::Unavailable(_) => {
                Err(Error::State("resource semantics inventory is unavailable"))
            }
            ResourceSemanticsInventoryState::Known(inv) => {
                if self.current_lifetime.as_ref() != Some(inv.lifetime()) {
                    return Err(Error::State("resource semantics lifetime rotated"));
                }
                Ok(inv)
            }
        }
    }

    fn limits_or_default(&self) -> ResourceSemanticsLimits {
        match &self.inventory_state {
            ResourceSemanticsInventoryState::Known(inv) => inv.limits(),
            ResourceSemanticsInventoryState::Unavailable(_) => ResourceSemanticsLimits::default(),
        }
    }

    fn poison(&mut self, err: Error) -> Error {
        self.state = ResourceSessionState::Failed;
        if self.failure.is_none() {
            self.failure = Some(err.clone());
        }
        self.revoke_consumer();
        self.pending_packs.clear();
        self.active_pack_bytes.clear();
        self.canceled_offers.clear();
        self.staged_registries.clear();
        self.datapack_committed = false;
        err
    }

    fn revoke_consumer(&mut self) {
        if let Some(consumer) = self.consumer.as_mut() {
            let epoch = self.epoch;
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                consumer.revoke_epoch(epoch);
            }))
            .is_err()
            {
                self.revocation_failed = true;
            }
        }
    }

    /// Handle `minecraft:select_known_packs` (one-shot, before `registry_data`).
    ///
    /// Claims ONLY the certified subset of server-offered packs whose content
    /// dependencies are satisfied by the live unrevoked Step 19 snapshot.
    pub fn handle_select_known_packs(
        &mut self,
        bytes: &[u8],
    ) -> Result<KnownPacksSelectionOutcome> {
        self.ensure_active()?;
        self.ensure_configuration_phase()?;
        let (limits, lifetime_ok, has_required_regs) = match &self.inventory_state {
            ResourceSemanticsInventoryState::Unavailable(_) => {
                return Err(self.poison(Error::State(
                    "cannot select known packs with unavailable inventory",
                )));
            }
            ResourceSemanticsInventoryState::Known(inv) => (
                inv.limits(),
                self.current_lifetime.as_ref() == Some(inv.lifetime()),
                !inv.required_content_registries().is_empty(),
            ),
        };
        if !lifetime_ok {
            return Err(self.poison(Error::State("resource semantics lifetime rotated")));
        }
        if self.select_known_packs_done {
            return Err(self.poison(Error::State("duplicate select_known_packs")));
        }
        if has_required_regs && self.content_snapshot.is_none() {
            return Err(self.poison(Error::State(
                "required content snapshot not bound before select_known_packs",
            )));
        }

        let pkt = match SelectKnownPacksPacket::decode(bytes, limits) {
            Ok(p) => p,
            Err(err) => return Err(self.poison(err)),
        };

        let mut claimed = Vec::new();
        let mut skipped_uncertified = Vec::new();
        if let ResourceSemanticsInventoryState::Known(inv) = &self.inventory_state {
            for offered in pkt.known_packs {
                if let Some(cert) = inv.certified_known_packs().get(&offered) {
                    if cert.archive_sha256.is_zero() {
                        skipped_uncertified.push(offered);
                        continue;
                    }
                    let deps_ok = cert.content_dependencies.iter().all(|dep| {
                        self.content_snapshot.as_ref().is_some_and(|snap| {
                            !snap.is_revoked()
                                && snap
                                    .table(&dep.registry)
                                    .ok()
                                    .is_some_and(|t| t.lookup_by_name(&dep.entry).is_ok())
                        })
                    });
                    if deps_ok {
                        claimed.push(offered);
                    } else {
                        skipped_uncertified.push(offered);
                    }
                } else {
                    skipped_uncertified.push(offered);
                }
            }
        }

        let response = SelectKnownPacksPacket {
            known_packs: claimed.clone(),
        };
        let response_wire = match response.encode(limits) {
            Ok(w) => w,
            Err(err) => return Err(self.poison(err)),
        };

        self.select_known_packs_done = true;
        self.claimed_known_packs = claimed.clone();
        Ok(KnownPacksSelectionOutcome {
            claimed,
            skipped_uncertified,
            response,
            response_wire,
        })
    }

    /// Handle one `minecraft:registry_data` packet.
    ///
    /// Omitted (`data: None`) entries resolve strictly from claimed certified
    /// known packs in reverse claim order (later claimed packs override earlier
    /// ones). Any missing, unclaimed, unsupported, duplicate, or invalid entry
    /// fails closed and poisons the epoch.
    pub fn handle_registry_data(&mut self, bytes: &[u8]) -> Result<ResolvedRegistryDataSummary> {
        self.ensure_active()?;
        self.ensure_configuration_phase()?;
        let limits = match self.known_inventory_checked() {
            Ok(inv) => inv.limits(),
            Err(err) => return Err(self.poison(err)),
        };
        if !self.select_known_packs_done {
            return Err(self.poison(Error::State(
                "registry_data received before select_known_packs",
            )));
        }
        if self.datapack_committed {
            return Err(self.poison(Error::State("registry_data received after datapack commit")));
        }
        if self.staged_registries.len() >= limits.max_registry_data_packets_per_epoch {
            return Err(self.poison(Error::Limit("registry_data packets per epoch")));
        }

        let pkt = match RegistryDataPacket::decode(bytes, limits) {
            Ok(p) => p,
            Err(err) => return Err(self.poison(err)),
        };
        if self.staged_registries.contains_key(&pkt.registry) {
            return Err(self.poison(Error::Duplicate(format!(
                "duplicate registry_data packet for {}",
                pkt.registry
            ))));
        }

        let next_total = match bounded_add(
            self.total_registry_data_entries,
            pkt.entries.len(),
            limits.max_registry_data_total_entries,
            "registry_data total entries",
        ) {
            Ok(n) => n,
            Err(err) => return Err(self.poison(err)),
        };

        let is_supported = match &self.inventory_state {
            ResourceSemanticsInventoryState::Known(inv) => {
                inv.supported_dynamic_registries().contains(&pkt.registry)
            }
            ResourceSemanticsInventoryState::Unavailable(_) => false,
        };
        if !is_supported {
            return Err(self.poison(Error::UnsupportedTask(format!(
                "unsupported dynamic registry {}",
                pkt.registry
            ))));
        }

        let mut resolved_entries = BTreeMap::new();
        let mut ordered_ids = Vec::with_capacity(pkt.entries.len());
        let mut from_known_packs = 0usize;
        let mut inline_entries = 0usize;
        let validator = self.datapack_validator.clone();

        for (wire_idx, entry) in pkt.entries.into_iter().enumerate() {
            let wire_id = match u32::try_from(wire_idx) {
                Ok(id) => id,
                Err(_) => return Err(self.poison(Error::Limit("registry_data wire_id"))),
            };
            let (data, source) = match entry.data {
                Some(nbt) => {
                    if !matches!(nbt, ItemNbt::Compound(_)) {
                        return Err(self.poison(Error::Invalid(
                            "registry_data inline entry must be an NBT compound",
                        )));
                    }
                    inline_entries += 1;
                    (nbt, ResolvedDatapackEntrySource::NetworkInline)
                }
                None => {
                    if self.claimed_known_packs.is_empty() {
                        return Err(self.poison(Error::Missing(format!(
                            "omitted registry_data entry {}::{} with no claimed known packs",
                            pkt.registry, entry.id
                        ))));
                    }
                    let found = self.lookup_claimed_known_pack_entry(&pkt.registry, &entry.id);
                    let Some((local_nbt, source)) = found else {
                        return Err(self.poison(Error::Missing(format!(
                            "omitted registry_data entry {}::{} absent from claimed known packs",
                            pkt.registry, entry.id
                        ))));
                    };
                    from_known_packs += 1;
                    (local_nbt, source)
                }
            };

            if let Some(ref v) = validator {
                let validation_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    v.validate_entry(&pkt.registry, &entry.id, &data, &source)
                }));
                match validation_res {
                    Ok(Ok(())) => {}
                    Ok(Err(err)) => return Err(self.poison(err)),
                    Err(_) => {
                        return Err(
                            self.poison(Error::State("datapack entry semantic validator panicked"))
                        );
                    }
                }
                if self
                    .content_snapshot
                    .as_ref()
                    .is_some_and(PublishedContentSnapshot::is_revoked)
                {
                    return Err(self.poison(Error::State(
                        "bound content snapshot was revoked during datapack validation",
                    )));
                }
            }

            ordered_ids.push(entry.id.clone());
            resolved_entries.insert(
                entry.id.clone(),
                ResolvedDynamicRegistryEntry {
                    wire_id,
                    id: entry.id,
                    data,
                    source,
                },
            );
        }

        let summary = ResolvedRegistryDataSummary {
            registry: pkt.registry.clone(),
            total_entries: ordered_ids.len(),
            resolved_from_known_packs: from_known_packs,
            inline_entries,
        };
        self.staged_registries.insert(
            pkt.registry.clone(),
            ResolvedDynamicRegistry {
                registry: pkt.registry,
                ordered_ids,
                entries: resolved_entries,
            },
        );
        self.total_registry_data_entries = next_total;
        Ok(summary)
    }

    fn lookup_claimed_known_pack_entry(
        &self,
        registry: &Id,
        entry_id: &Id,
    ) -> Option<(ItemNbt, ResolvedDatapackEntrySource)> {
        let ResourceSemanticsInventoryState::Known(inv) = &self.inventory_state else {
            return None;
        };
        // Later claimed packs override earlier ones, matching datapack stack order.
        for pack_id in self.claimed_known_packs.iter().rev() {
            if let Some(cert) = inv.certified_known_packs().get(pack_id) {
                if let Some(local) = cert
                    .local_registry_entries
                    .get(registry)
                    .and_then(|m| m.get(entry_id))
                {
                    return Some((
                        local.data.clone(),
                        ResolvedDatapackEntrySource::KnownPack {
                            known_pack: cert.known_pack.clone(),
                            archive_sha256: cert.archive_sha256,
                            semantic_fingerprint: local.semantic_fingerprint,
                        },
                    ));
                }
            }
        }
        None
    }

    fn compute_datapack_digest(&self) -> Sha256Digest {
        let mut h = Sha256Hasher::new();
        hash_bytes_len_prefixed(&mut h, b"horizon:published_datapack_state:v1");
        h.update(&self.epoch.to_be_bytes());
        h.update(&(self.claimed_known_packs.len() as u64).to_be_bytes());
        for pack in &self.claimed_known_packs {
            hash_bytes_len_prefixed(&mut h, pack.namespace.as_bytes());
            hash_bytes_len_prefixed(&mut h, pack.id.as_bytes());
            hash_bytes_len_prefixed(&mut h, pack.version.as_bytes());
            if let ResourceSemanticsInventoryState::Known(inv) = &self.inventory_state {
                if let Some(cert) = inv.certified_known_packs().get(pack) {
                    h.update(cert.semantic_digest().as_bytes());
                }
            }
        }
        h.update(&(self.staged_registries.len() as u64).to_be_bytes());
        for (reg_id, reg) in &self.staged_registries {
            hash_bytes_len_prefixed(&mut h, reg_id.as_str().as_bytes());
            h.update(&(reg.ordered_ids.len() as u64).to_be_bytes());
            for (wire_idx, entry_id) in reg.ordered_ids.iter().enumerate() {
                let Some(entry) = reg.entries.get(entry_id) else {
                    continue;
                };
                debug_assert_eq!(usize::try_from(entry.wire_id).ok(), Some(wire_idx));
                h.update(&(wire_idx as u32).to_be_bytes());
                hash_bytes_len_prefixed(&mut h, entry_id.as_str().as_bytes());
                hash_item_nbt(&mut h, &entry.data);
                match &entry.source {
                    ResolvedDatapackEntrySource::NetworkInline => h.update(&[0]),
                    ResolvedDatapackEntrySource::KnownPack {
                        known_pack,
                        archive_sha256,
                        semantic_fingerprint,
                    } => {
                        h.update(&[1]);
                        hash_bytes_len_prefixed(&mut h, known_pack.namespace.as_bytes());
                        hash_bytes_len_prefixed(&mut h, known_pack.id.as_bytes());
                        hash_bytes_len_prefixed(&mut h, known_pack.version.as_bytes());
                        h.update(archive_sha256.as_bytes());
                        h.update(&semantic_fingerprint.to_be_bytes());
                    }
                }
            }
        }
        Sha256Digest::from_bytes(h.finalize())
    }

    /// Atomically commit claimed known packs and resolved dynamic registries to
    /// the consumer under a panic-safe rollback guard.
    pub fn commit_datapack_state(&mut self) -> Result<PublishedDatapackState> {
        self.ensure_active()?;
        self.ensure_configuration_phase()?;
        let lifetime = match self.known_inventory_checked() {
            Ok(inv) => inv.lifetime().clone(),
            Err(err) => return Err(self.poison(err)),
        };
        if !self.select_known_packs_done {
            return Err(self.poison(Error::State(
                "cannot commit datapack state before select_known_packs",
            )));
        }
        if self.datapack_committed {
            return Err(self.poison(Error::State("datapack state already committed")));
        }

        let digest = self.compute_datapack_digest();
        let state = PublishedDatapackState {
            epoch: self.epoch,
            lifetime,
            claimed_known_packs: self.claimed_known_packs.clone(),
            registries: self.staged_registries.clone(),
            semantic_digest: digest,
            content_snapshot: self.content_snapshot.clone(),
        };

        let epoch = self.epoch;
        let commit_res = {
            let Some(consumer) = self.consumer.as_mut() else {
                return Err(self.poison(Error::State("resource semantics consumer missing")));
            };
            let mut guard = DatapackCommitGuard {
                consumer,
                epoch,
                armed: false,
                session_state: &mut self.state,
                failure: &mut self.failure,
                revocation_failed: &mut self.revocation_failed,
            };
            guard.armed = true;
            match guard.consumer.stage_datapack_state(epoch, &state) {
                Ok(()) => match guard.consumer.activate_datapack_state(epoch) {
                    Ok(()) => {
                        if state
                            .content_snapshot
                            .as_ref()
                            .is_some_and(PublishedContentSnapshot::is_revoked)
                        {
                            Err(Error::State(
                                "bound content snapshot was revoked during datapack commit",
                            ))
                        } else {
                            guard.armed = false;
                            Ok(())
                        }
                    }
                    Err(err) => Err(err),
                },
                Err(err) => Err(err),
            }
        };

        if let Err(err) = commit_res {
            return Err(self.poison(err));
        }
        self.datapack_committed = true;
        self.datapack_digest = Some(digest);
        Ok(state)
    }

    /// Handle `minecraft:resource_pack_push` in `Configuration` or `Play`.
    ///
    /// Enforces event/active limits, duplicate UUID checks, URL hygiene, and
    /// hash policy. Emits `Accepted` only when pre-download checks pass.
    pub fn handle_resource_pack_push(
        &mut self,
        phase: Phase,
        bytes: &[u8],
    ) -> Result<ResourcePackPushDecision> {
        self.ensure_active()?;
        self.observe_phase(phase)?;
        let limits = self.limits_or_default();
        let next_events = match bounded_add(
            self.resource_pack_events,
            1,
            limits.max_resource_pack_events_per_epoch,
            "resource pack events per epoch",
        ) {
            Ok(n) => n,
            Err(err) => return Err(self.poison(err)),
        };
        let pkt = match ResourcePackPushPacket::decode(bytes, limits) {
            Ok(p) => p,
            Err(err) => return Err(self.poison(err)),
        };
        if self.pending_packs.contains_key(&pkt.id) || self.active_pack_bytes.contains_key(&pkt.id)
        {
            return Err(self.poison(Error::Duplicate("duplicate resource pack UUID".into())));
        }
        if self
            .pending_packs
            .len()
            .saturating_add(self.active_pack_bytes.len())
            >= limits.max_active_resource_packs
        {
            return Err(self.poison(Error::Limit("active resource packs")));
        }
        self.resource_pack_events = next_events;

        if matches!(
            self.inventory_state,
            ResourceSemanticsInventoryState::Unavailable(_)
        ) {
            return Ok(self.reject_push(
                pkt.id,
                pkt.required,
                ResourcePackRejectionReason::InventoryUnavailable,
                ResourcePackAction::Declined,
                Error::State("resource semantics inventory unavailable"),
            ));
        }
        if let Err(err) = self.known_inventory_checked() {
            return Ok(self.reject_push(
                pkt.id,
                pkt.required,
                ResourcePackRejectionReason::InventoryUnavailable,
                ResourcePackAction::Declined,
                err,
            ));
        }

        if let Err(err) = validate_resource_pack_url(
            &pkt.url,
            limits.allow_http_resource_pack_urls,
            limits.max_resource_pack_url_bytes,
        ) {
            return Ok(self.reject_push(
                pkt.id,
                pkt.required,
                ResourcePackRejectionReason::InvalidUrl,
                ResourcePackAction::InvalidUrl,
                err,
            ));
        }

        let expected_sha1 =
            match ResourcePackHash::parse(&pkt.hash, limits.allow_unhashed_resource_packs) {
                Ok(h) => h,
                Err(err) => {
                    let (reason, action) = if pkt.hash.is_empty() {
                        (
                            ResourcePackRejectionReason::UnhashedPackRefused,
                            ResourcePackAction::Declined,
                        )
                    } else {
                        (
                            ResourcePackRejectionReason::MalformedHash,
                            ResourcePackAction::FailedDownload,
                        )
                    };
                    return Ok(self.reject_push(pkt.id, pkt.required, reason, action, err));
                }
            };

        let offer_seq = match self.next_offer_seq.checked_add(1) {
            Some(seq) => seq,
            None => return Err(self.poison(Error::Limit("resource pack offer sequence"))),
        };
        self.next_offer_seq = offer_seq;
        let offer = ResourcePackOfferToken {
            session_id: self.session_id,
            epoch: self.epoch,
            id: pkt.id,
            offer_seq,
        };
        self.pending_packs.insert(
            pkt.id,
            PendingResourcePack {
                offer,
                id: pkt.id,
                url: pkt.url,
                expected_sha1,
                required: pkt.required,
            },
        );
        Ok(ResourcePackPushDecision::Accepted {
            offer,
            id: pkt.id,
            required: pkt.required,
            expected_sha1,
            response: ResourcePackResponsePacket {
                id: pkt.id,
                action: ResourcePackAction::Accepted,
            },
        })
    }

    fn take_pending_offer(&mut self, offer: ResourcePackOfferToken) -> Result<PendingOfferLookup> {
        if offer.session_id == 0 || offer.epoch == 0 {
            return Err(self.poison(Error::State("invalid resource pack offer token")));
        }
        if offer.session_id < self.session_id {
            return Ok(PendingOfferLookup::StaleCanceled);
        }
        if offer.session_id > self.session_id || offer.epoch != self.epoch {
            return Err(self.poison(Error::State("resource pack offer token session mismatch")));
        }
        if self
            .pending_packs
            .get(&offer.id)
            .is_some_and(|p| p.offer == offer)
        {
            let pending = self
                .pending_packs
                .remove(&offer.id)
                .ok_or_else(|| Error::Missing("unknown pending resource pack offer".into()))?;
            return Ok(PendingOfferLookup::Active(pending));
        }
        if self.canceled_offers.contains(&offer) {
            return Ok(PendingOfferLookup::StaleCanceled);
        }
        Err(self.poison(Error::Missing("unknown pending resource pack offer".into())))
    }

    fn reject_push(
        &mut self,
        id: [u8; 16],
        required: bool,
        reason: ResourcePackRejectionReason,
        action: ResourcePackAction,
        err: Error,
    ) -> ResourcePackPushDecision {
        let poison = required;
        if poison {
            self.poison(err);
        }
        ResourcePackPushDecision::Rejected {
            id,
            required,
            reason,
            response: ResourcePackResponsePacket { id, action },
            epoch_poisoned: poison,
        }
    }

    /// Verify a downloaded resource pack's SHA-1/SHA-256 digests, format `34`,
    /// active overlays, asset domains, Step 19 content references, and optional
    /// custom validator, then atomically stage (with the exact verified
    /// `archive`) and activate it.
    ///
    /// Returns [`ResourcePackApplyOutcome::StaleOffer`] without disturbing any
    /// live replacement offer or poisoning the epoch if `offer` was previously
    /// canceled by `minecraft:resource_pack_pop` or originated from an earlier
    /// session (`0 < offer.session_id() < self.session_id()`, even if the
    /// caller reused or lowered the epoch number). Future-session, invalid,
    /// epoch-mismatched, or unknown/replayed same-session tokens fail closed
    /// and poison.
    ///
    /// Emits `Downloaded` + `SuccessfullyLoaded` **only** when every check and
    /// atomic apply succeeds. Semantic/apply failures emit `Downloaded` +
    /// `FailedReload`; hash mismatches emit `FailedDownload`.
    pub fn verify_and_apply_resource_pack(
        &mut self,
        offer: ResourcePackOfferToken,
        archive: &ResourcePackArchive,
    ) -> Result<ResourcePackApplyOutcome> {
        self.ensure_active()?;
        let pending = match self.take_pending_offer(offer)? {
            PendingOfferLookup::Active(p) => p,
            PendingOfferLookup::StaleCanceled => {
                return Ok(ResourcePackApplyOutcome::StaleOffer { offer });
            }
        };
        let (limits, lifetime, implemented_domains, has_required_regs) = match &self.inventory_state
        {
            ResourceSemanticsInventoryState::Unavailable(_) => {
                return Ok(self.reject_apply(
                    pending,
                    ResourcePackRejectionReason::InventoryUnavailable,
                    true,
                    false,
                    Error::State("resource semantics inventory unavailable"),
                ));
            }
            ResourceSemanticsInventoryState::Known(inv) => {
                if self.current_lifetime.as_ref() != Some(inv.lifetime()) {
                    return Err(self.poison(Error::State("resource semantics lifetime rotated")));
                }
                (
                    inv.limits(),
                    inv.lifetime().clone(),
                    inv.implemented_resource_domains().clone(),
                    !inv.required_content_registries().is_empty(),
                )
            }
        };

        if archive.raw_archive_bytes.is_empty() {
            let err = Error::Invalid("empty resource pack archive");
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::HostApplyFailed(err.to_string()),
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                err,
            ));
        }
        if archive.raw_archive_bytes.len() > limits.max_resource_pack_archive_bytes {
            let err = Error::Limit("resource pack archive bytes");
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::HostApplyFailed(err.to_string()),
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                err,
            ));
        }
        let current_active_bytes: usize = self.active_pack_bytes.values().copied().sum();
        if let Err(err) = bounded_add(
            current_active_bytes,
            archive.raw_archive_bytes.len(),
            limits.max_active_resource_pack_total_bytes,
            "active resource pack total bytes",
        ) {
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::HostApplyFailed(err.to_string()),
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                err,
            ));
        }

        let sha1 = Sha1Digest::compute(&archive.raw_archive_bytes);
        if let ResourcePackHash::Sha1(expected) = pending.expected_sha1 {
            if sha1 != expected {
                return Ok(self.reject_apply(
                    pending,
                    ResourcePackRejectionReason::DownloadHashMismatch,
                    false,
                    false,
                    Error::Invalid("resource pack SHA-1 mismatch"),
                ));
            }
        }
        let sha256 = Sha256Digest::compute(&archive.raw_archive_bytes);

        if let Err(err) = archive.validate_shape(&limits) {
            let reason = match err {
                Error::Invalid("pack_format does not match MC 1.21.1")
                | Error::Invalid("pack supported_formats excludes MC 1.21.1 format")
                | Error::Invalid("archive metadata must be ResourcePack")
                | Error::Invalid("pack_format outside declared supported_formats")
                | Error::Invalid("pack format must be positive")
                | Error::Invalid("pack format range inverted") => {
                    ResourcePackRejectionReason::UnsupportedPackFormat
                }
                Error::Invalid("empty resource pack archive")
                | Error::Limit("resource pack archive bytes")
                | Error::Limit("resource pack assets") => {
                    ResourcePackRejectionReason::HostApplyFailed(err.to_string())
                }
                _ => ResourcePackRejectionReason::UnsupportedOverlay,
            };
            return Ok(self.reject_apply(
                pending,
                reason,
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                err,
            ));
        }

        let active_overlays = archive.metadata.active_overlay_dirs_for_1_21_1();
        if !active_overlays.is_empty()
            && !implemented_domains.contains_key(&ResourceAssetDomain::PackOverlays)
        {
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::UnsupportedOverlay,
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                Error::UnsupportedTask("active pack overlays lack PackOverlays attestation".into()),
            ));
        }

        let mut applied_domains = BTreeSet::new();
        for asset in &archive.assets {
            if let Some(dir) = &asset.overlay_dir {
                if !active_overlays.contains(dir.as_str()) {
                    continue;
                }
            }
            if !implemented_domains.contains_key(&asset.domain) {
                let domain = asset.domain.clone();
                return Ok(self.reject_apply(
                    pending,
                    ResourcePackRejectionReason::UnsupportedResourceDomain(domain.clone()),
                    true,
                    limits.fail_epoch_on_optional_pack_semantic_rejection,
                    Error::UnsupportedTask(format!(
                        "resource pack uses unimplemented asset domain {domain:?}"
                    )),
                ));
            }
            applied_domains.insert(asset.domain.clone());

            for dep in &asset.content_references {
                let ok = self.content_snapshot.as_ref().is_some_and(|snap| {
                    !snap.is_revoked()
                        && snap.epoch() == self.epoch
                        && snap.lifetime() == &lifetime
                        && snap
                            .table(&dep.registry)
                            .ok()
                            .is_some_and(|t| t.lookup_by_name(&dep.entry).is_ok())
                });
                if !ok {
                    return Ok(self.reject_apply(
                        pending,
                        ResourcePackRejectionReason::MissingContentReference(dep.clone()),
                        true,
                        limits.fail_epoch_on_optional_pack_semantic_rejection,
                        Error::Missing(format!(
                            "resource pack asset references unpublished {}::{}",
                            dep.registry, dep.entry
                        )),
                    ));
                }
            }
        }

        if has_required_regs && self.content_snapshot.is_none() {
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::HostApplyFailed(
                    "required content snapshot not bound".into(),
                ),
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                Error::State("required content snapshot not bound"),
            ));
        }

        if let Some(ref validator) = self.resource_pack_validator {
            let validation_outcome =
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    validator.validate_pack(pending.id, archive, self.content_snapshot.as_ref())
                })) {
                    Ok(res) => res,
                    Err(_) => {
                        return Err(
                            self.poison(Error::State("resource pack semantic validator panicked"))
                        );
                    }
                };
            if self
                .content_snapshot
                .as_ref()
                .is_some_and(PublishedContentSnapshot::is_revoked)
            {
                return Err(self.poison(Error::State(
                    "bound content snapshot was revoked during resource pack validation",
                )));
            }
            if let Err(err) = validation_outcome {
                let msg = err.to_string();
                return Ok(self.reject_apply(
                    pending,
                    ResourcePackRejectionReason::CustomSemanticValidationFailed(msg),
                    true,
                    limits.fail_epoch_on_optional_pack_semantic_rejection,
                    err,
                ));
            }
        }

        let verified = VerifiedResourcePack {
            id: pending.id,
            url: pending.url.clone(),
            sha1,
            sha256,
            semantic_digest: archive.semantic_digest(sha1, sha256),
            applied_domains,
            required: pending.required,
            epoch: self.epoch,
            lifetime,
            content_publication_id: self
                .content_snapshot
                .as_ref()
                .map(PublishedContentSnapshot::publication_id),
            content_snapshot: self.content_snapshot.clone(),
        };

        let epoch = self.epoch;
        let apply_res = {
            let Some(consumer) = self.consumer.as_mut() else {
                return Err(self.poison(Error::State("resource semantics consumer missing")));
            };
            let mut guard = ResourcePackCommitGuard {
                consumer,
                epoch,
                pack_id: verified.id,
                armed: false,
                session_state: &mut self.state,
                failure: &mut self.failure,
                revocation_failed: &mut self.revocation_failed,
            };
            guard.armed = true;
            match guard
                .consumer
                .stage_resource_pack(epoch, &verified, archive)
            {
                Ok(()) => match guard.consumer.activate_resource_pack(epoch, verified.id) {
                    Ok(()) => {
                        if verified
                            .content_snapshot
                            .as_ref()
                            .is_some_and(PublishedContentSnapshot::is_revoked)
                        {
                            Err(Error::State(
                                "bound content snapshot was revoked during resource pack commit",
                            ))
                        } else {
                            guard.armed = false;
                            Ok(())
                        }
                    }
                    Err(err) => Err(err),
                },
                Err(err) => Err(err),
            }
        };

        if let Err(err) = apply_res {
            if self.revocation_failed
                || self
                    .content_snapshot
                    .as_ref()
                    .is_some_and(PublishedContentSnapshot::is_revoked)
            {
                return Err(self.poison(err));
            }
            let msg = err.to_string();
            return Ok(self.reject_apply(
                pending,
                ResourcePackRejectionReason::HostApplyFailed(msg),
                true,
                limits.fail_epoch_on_optional_pack_semantic_rejection,
                err,
            ));
        }

        self.active_pack_bytes
            .insert(verified.id, archive.raw_archive_bytes.len());
        let id = verified.id;
        Ok(ResourcePackApplyOutcome::Applied {
            pack: Box::new(verified),
            responses: vec![
                ResourcePackResponsePacket {
                    id,
                    action: ResourcePackAction::Downloaded,
                },
                ResourcePackResponsePacket {
                    id,
                    action: ResourcePackAction::SuccessfullyLoaded,
                },
            ],
        })
    }

    fn reject_apply(
        &mut self,
        pending: PendingResourcePack,
        reason: ResourcePackRejectionReason,
        downloaded: bool,
        poison_optional: bool,
        err: Error,
    ) -> ResourcePackApplyOutcome {
        let should_poison = pending.required || poison_optional;
        if should_poison {
            self.poison(err);
        }
        let responses = if downloaded {
            vec![
                ResourcePackResponsePacket {
                    id: pending.id,
                    action: ResourcePackAction::Downloaded,
                },
                ResourcePackResponsePacket {
                    id: pending.id,
                    action: ResourcePackAction::FailedReload,
                },
            ]
        } else {
            vec![ResourcePackResponsePacket {
                id: pending.id,
                action: ResourcePackAction::FailedDownload,
            }]
        };
        ResourcePackApplyOutcome::Rejected {
            id: pending.id,
            required: pending.required,
            reason,
            responses,
            epoch_poisoned: should_poison,
        }
    }

    /// Record a download failure for a pending resource pack offer.
    ///
    /// Returns `Ok(None)` without poisoning if the offer was previously
    /// canceled by `minecraft:resource_pack_pop` or originated from an earlier
    /// session (`0 < offer.session_id() < self.session_id()`, even if the
    /// caller reused or lowered the epoch number). Future-session, invalid,
    /// epoch-mismatched, or unknown/replayed same-session tokens fail closed
    /// and poison. Otherwise emits `Some(FailedDownload)` and poisons the
    /// epoch if `required`.
    pub fn report_resource_pack_download_failed(
        &mut self,
        offer: ResourcePackOfferToken,
    ) -> Result<Option<ResourcePackResponsePacket>> {
        self.ensure_active()?;
        let pending = match self.take_pending_offer(offer)? {
            PendingOfferLookup::Active(p) => p,
            PendingOfferLookup::StaleCanceled => return Ok(None),
        };
        if pending.required {
            self.poison(Error::State("required resource pack download failed"));
        }
        Ok(Some(ResourcePackResponsePacket {
            id: pending.id,
            action: ResourcePackAction::FailedDownload,
        }))
    }

    /// Decline an optional pending resource pack offer.
    ///
    /// Returns `Ok(None)` without poisoning if the offer was previously
    /// canceled by `minecraft:resource_pack_pop` or originated from an earlier
    /// session (`0 < offer.session_id() < self.session_id()`, even if the
    /// caller reused or lowered the epoch number). Future-session, invalid,
    /// epoch-mismatched, or unknown/replayed same-session tokens fail closed
    /// and poison. Fails closed and poisons if the live offer is `required`.
    pub fn decline_optional_resource_pack(
        &mut self,
        offer: ResourcePackOfferToken,
    ) -> Result<Option<ResourcePackResponsePacket>> {
        self.ensure_active()?;
        let pending = match self.take_pending_offer(offer)? {
            PendingOfferLookup::Active(p) => p,
            PendingOfferLookup::StaleCanceled => return Ok(None),
        };
        if pending.required {
            return Err(self.poison(Error::State("cannot decline required resource pack")));
        }
        Ok(Some(ResourcePackResponsePacket {
            id: pending.id,
            action: ResourcePackAction::Declined,
        }))
    }

    /// Handle `minecraft:resource_pack_pop` in `Configuration` or `Play`.
    ///
    /// `Some(id)` cancels a pending pack (emitting `Discarded`) or pops an
    /// active pack. `None` cancels all pending packs (emitting `Discarded` for
    /// each) and clears all active packs. Any canceled pending offer token is
    /// recorded so late async completions cannot clobber a replacement offer
    /// sharing the same protocol UUID.
    pub fn handle_resource_pack_pop(
        &mut self,
        phase: Phase,
        bytes: &[u8],
    ) -> Result<ResourcePackPopOutcome> {
        self.ensure_active()?;
        self.observe_phase(phase)?;
        let limits = self.limits_or_default();
        let next_events = match bounded_add(
            self.resource_pack_events,
            1,
            limits.max_resource_pack_events_per_epoch,
            "resource pack events per epoch",
        ) {
            Ok(n) => n,
            Err(err) => return Err(self.poison(err)),
        };
        let pkt = match ResourcePackPopPacket::decode(bytes, limits) {
            Ok(p) => p,
            Err(err) => return Err(self.poison(err)),
        };
        self.resource_pack_events = next_events;
        let mut popped_active = Vec::new();
        let mut discarded_pending = Vec::new();
        let mut discarded_offers = Vec::new();
        let mut responses = Vec::new();

        match pkt.id {
            Some(id) => {
                if let Some(pending) = self.pending_packs.remove(&id) {
                    discarded_pending.push(id);
                    discarded_offers.push(pending.offer);
                    self.canceled_offers.insert(pending.offer);
                    responses.push(ResourcePackResponsePacket {
                        id,
                        action: ResourcePackAction::Discarded,
                    });
                }
                if self.active_pack_bytes.remove(&id).is_some() {
                    popped_active.push(id);
                }
            }
            None => {
                let pending_entries: Vec<([u8; 16], PendingResourcePack)> =
                    std::mem::take(&mut self.pending_packs)
                        .into_iter()
                        .collect();
                for (id, pending) in pending_entries {
                    discarded_pending.push(id);
                    discarded_offers.push(pending.offer);
                    self.canceled_offers.insert(pending.offer);
                    responses.push(ResourcePackResponsePacket {
                        id,
                        action: ResourcePackAction::Discarded,
                    });
                }
                let active_ids: Vec<[u8; 16]> = self.active_pack_bytes.keys().copied().collect();
                self.active_pack_bytes.clear();
                popped_active.extend(active_ids);
            }
        }

        let pop_res = if let Some(consumer) = self.consumer.as_mut() {
            let epoch = self.epoch;
            let mut guard = PopUnwindGuard {
                consumer,
                epoch,
                armed: true,
                session_state: &mut self.state,
                failure: &mut self.failure,
                revocation_failed: &mut self.revocation_failed,
                pending_packs: &mut self.pending_packs,
                active_pack_bytes: &mut self.active_pack_bytes,
                canceled_offers: &mut self.canceled_offers,
                staged_registries: &mut self.staged_registries,
                datapack_committed: &mut self.datapack_committed,
            };
            let res = guard.consumer.pop_resource_pack(epoch, pkt.id);
            guard.armed = false;
            res
        } else {
            Ok(())
        };
        if let Err(err) = pop_res {
            self.revocation_failed = true;
            return Err(self.poison(err));
        }

        Ok(ResourcePackPopOutcome {
            popped_active,
            discarded_pending,
            discarded_offers,
            responses,
        })
    }

    /// Rotate the live [`ContentLifetime`]. Any change immediately poisons this
    /// session and revokes the consumer so stale packs cannot survive reload.
    pub fn rotate_lifetime(&mut self, new_lifetime: ContentLifetime) {
        if matches!(
            self.inventory_state,
            ResourceSemanticsInventoryState::Unavailable(_)
        ) {
            self.poison(Error::State("resource semantics lifetime rotated"));
            return;
        }
        let changed = self
            .current_lifetime
            .as_ref()
            .is_none_or(|live| live != &new_lifetime);
        self.current_lifetime = Some(new_lifetime);
        if changed {
            self.poison(Error::State("resource semantics lifetime rotated"));
        }
    }

    /// Eagerly check whether the session lifetime and bound Step 19 snapshot
    /// remain live, poisoning and revoking/unmounting the consumer immediately
    /// if either has been revoked.
    pub fn poll_snapshot_liveness(&mut self) -> Result<()> {
        self.ensure_active()
    }

    /// Verify task-local Step 24 completion evidence.
    ///
    /// Does **not** authorize configuration finish or play entry.
    pub fn verify_ready_for_play_evidence(&self) -> Result<ResourceSemanticsEvidence> {
        if self.state != ResourceSessionState::Active {
            return Err(Error::State("resource semantics session is not active"));
        }
        let inv = self.known_inventory_checked()?;
        if self
            .content_snapshot
            .as_ref()
            .is_some_and(PublishedContentSnapshot::is_revoked)
        {
            return Err(Error::State("bound content snapshot was revoked"));
        }
        if !inv.required_content_registries().is_empty() && self.content_snapshot.is_none() {
            return Err(Error::State("required content snapshot not bound"));
        }
        if !self.datapack_committed {
            return Err(Error::State("datapack state has not been committed"));
        }
        if self.pending_packs.values().any(|p| p.required) {
            return Err(Error::State("required resource pack still pending"));
        }
        let digest = self
            .datapack_digest
            .ok_or(Error::State("missing committed datapack digest"))?;
        Ok(ResourceSemanticsEvidence {
            epoch: self.epoch,
            lifetime: inv.lifetime().clone(),
            claimed_known_packs: self.claimed_known_packs.clone(),
            committed_registry_count: self.staged_registries.len(),
            datapack_semantic_digest: digest,
            active_resource_pack_ids: self.active_pack_bytes.keys().copied().collect(),
            content_publication_id: self
                .content_snapshot
                .as_ref()
                .map(PublishedContentSnapshot::publication_id),
        })
    }

    /// Close this session and revoke all epoch state on the consumer (idempotent).
    pub fn close(&mut self) {
        self.revoke_consumer();
        self.pending_packs.clear();
        self.active_pack_bytes.clear();
        self.canceled_offers.clear();
        self.staged_registries.clear();
        self.datapack_committed = false;
        if self.state != ResourceSessionState::Failed {
            self.state = ResourceSessionState::Closed;
        }
    }

    /// Close this session, revoke the epoch, verify clean consumer state, and
    /// return ownership of the consumer for reuse in a fresh reconnect epoch.
    ///
    /// On teardown failure or dirty clean-state verification, returns
    /// [`ConsumerHandoffError`] carrying the consumer back so sole-owner hosts
    /// can retry cleanup or quarantine it.
    pub fn into_consumer(mut self) -> std::result::Result<C, ConsumerHandoffError<C>> {
        self.close();
        let Some(consumer) = self.consumer.take() else {
            return Err(ConsumerHandoffError {
                error: Error::State("resource semantics consumer already taken"),
                consumer: None,
            });
        };
        let clean = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            consumer.verify_clean_state()
        }))
        .map(|r| r.is_ok())
        .unwrap_or(false);
        if self.revocation_failed || !clean {
            return Err(ConsumerHandoffError {
                error: Error::State("consumer cleanup failed during resource semantics handoff"),
                consumer: Some(consumer),
            });
        }
        Ok(consumer)
    }
}

impl<C: ResourceSemanticsConsumer> Drop for ResourceSemanticsSession<C> {
    fn drop(&mut self) {
        self.close();
    }
}
