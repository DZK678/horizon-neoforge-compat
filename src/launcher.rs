//! Opt-in launcher/runtime profile validation and lifecycle coordination
//! (`GOAL.md` Step 25, `launcher`).
//!
//! Targets **Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248** only.
//!
//! Design invariants:
//! - Default opt-outs remain disabled: [`LaunchProfile::new`] defaults to
//!   [`TransferPolicy::Refuse`] and `split_opt_in = false`.
//! - Reconnect, attested transfer, and reconfiguration always preserve the
//!   exact [`LaunchProfile`] and allocate fresh monotonic epochs through
//!   [`TaskOrderLifecycle`] — there is no vanilla fallback.
//! - Cookies are bounded and carried **only** across attested transfers; they
//!   are wiped on disconnects, refused transfers, reconnects, and close.
//! - Disconnect classification fails closed: NeoForge protocol, finish, policy,
//!   and transfer refusals are never auto-retried.
//! - Both production finish refusals remain untouched in [`crate::loader::Loader`]
//!   and [`ConfigurationTaskRunner::finish_configuration`].

use crate::{
    check_baseline,
    codec::Id,
    task_order::{
        ConfigurationTaskBundle, ConfigurationTaskRunner, TaskGraphPolicy, TaskOrderDeadlines,
        TaskOrderLifecycle,
    },
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Maximum explicit adapter channels allowed on a [`LaunchProfile`].
pub const MAX_ADAPTERS: usize = 1_024;
/// Maximum allowlisted destinations on [`TransferPolicy::RetainExactProfile`].
pub const MAX_TRANSFER_TARGETS: usize = 64;
/// Maximum chained transfer hops allowed on a single launcher session.
pub const MAX_TRANSFER_HOPS: u8 = 8;
/// Hard ceiling on automatic reconnect attempts.
pub const MAX_RECONNECT_ATTEMPTS: u8 = 16;
/// Conservative default automatic reconnect attempts.
pub const DEFAULT_RECONNECT_ATTEMPTS: u8 = 5;
/// Maximum stored cookies retained per explicit session.
pub const MAX_COOKIES: usize = 64;
/// Maximum payload bytes for a single stored cookie (matches vanilla MC 1.21.1).
pub const MAX_COOKIE_BYTES: usize = 5_120;
/// Maximum byte length accepted by [`LaunchProfile::parse_kv`].
pub const MAX_PROFILE_TEXT_BYTES: usize = 65_536;
/// Maximum line count accepted by [`LaunchProfile::parse_kv`].
pub const MAX_PROFILE_LINES: usize = 2_048;
/// Default Minecraft server port when omitted in [`ServerTarget::parse`].
pub const DEFAULT_MINECRAFT_PORT: u16 = 25565;

const MAX_HOST_BYTES: usize = 255;

/// Canonicalized server endpoint `(host, port)`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ServerTarget {
    host: String,
    port: u16,
}

impl fmt::Debug for ServerTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ServerTarget({})", self.to_address())
    }
}

impl fmt::Display for ServerTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_address())
    }
}

impl ServerTarget {
    /// Construct a canonicalized target from an explicit host and port.
    pub fn new(host: &str, port: u16) -> Result<Self> {
        if port == 0 {
            return Err(Error::Invalid("server target port must be 1..=65535"));
        }
        let host = canonicalize_host(host)?;
        Ok(Self { host, port })
    }

    /// Construct a canonicalized target from wire `Transfer` packet fields.
    pub fn from_wire(host: &str, port: i32) -> Result<Self> {
        let port = u16::try_from(port)
            .map_err(|_| Error::Invalid("transfer target port out of range 1..=65535"))?;
        Self::new(host, port)
    }

    /// Parse `host`, `host:port`, `[ipv6]`, or `[ipv6]:port`.
    pub fn parse(addr: &str) -> Result<Self> {
        if addr.is_empty() {
            return Err(Error::Invalid("server target address is empty"));
        }
        if addr.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return Err(Error::Invalid(
                "server target address contains whitespace or control bytes",
            ));
        }
        if addr.starts_with("friend:") {
            return Err(Error::Invalid(
                "friend invite addresses are not permitted on explicit NeoForge profiles",
            ));
        }
        if let Some(rest) = addr.strip_prefix('[') {
            let (inner, after) = rest
                .split_once(']')
                .ok_or(Error::Invalid("unterminated bracketed host"))?;
            if !inner.contains(':') {
                return Err(Error::Invalid("bracketed host must be an IPv6 literal"));
            }
            let port = if after.is_empty() {
                DEFAULT_MINECRAFT_PORT
            } else if let Some(port_str) = after.strip_prefix(':') {
                parse_port(port_str)?
            } else {
                return Err(Error::Invalid("invalid suffix after bracketed host"));
            };
            let host = canonicalize_host(inner)?;
            return Ok(Self { host, port });
        }
        if addr.contains('[') || addr.contains(']') {
            return Err(Error::Invalid("stray bracket in server target address"));
        }
        if let Some((host_part, port_part)) = addr.rsplit_once(':') {
            if host_part.contains(':') {
                return Err(Error::Invalid("IPv6 literals must be bracketed"));
            }
            let port = parse_port(port_part)?;
            let host = canonicalize_host(host_part)?;
            Ok(Self { host, port })
        } else {
            let host = canonicalize_host(addr)?;
            Ok(Self {
                host,
                port: DEFAULT_MINECRAFT_PORT,
            })
        }
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Format as `host:port` (or `[ipv6]:port` for IPv6 hosts).
    pub fn to_address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

fn parse_port(port_str: &str) -> Result<u16> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Error::Invalid("invalid port digits"));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| Error::Invalid("port out of range 1..=65535"))?;
    if port == 0 {
        return Err(Error::Invalid("server target port must be 1..=65535"));
    }
    Ok(port)
}

fn canonicalize_host(raw: &str) -> Result<String> {
    let trimmed = if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if !inner.contains(':') {
            return Err(Error::Invalid("bracketed host must be an IPv6 literal"));
        }
        inner
    } else if raw.contains('[') || raw.contains(']') {
        return Err(Error::Invalid("stray bracket in server host"));
    } else {
        raw
    };
    if trimmed.is_empty() {
        return Err(Error::Invalid("server target host is empty"));
    }
    if trimmed.len() > MAX_HOST_BYTES {
        return Err(Error::Limit("server target host"));
    }
    if trimmed.starts_with("friend:") {
        return Err(Error::Invalid(
            "friend invite hosts are not permitted on explicit NeoForge profiles",
        ));
    }
    if !trimmed.is_ascii() {
        return Err(Error::Invalid("server target host must be ASCII"));
    }
    for b in trimmed.bytes() {
        if b <= 0x20 || b == 0x7f || matches!(b, b'/' | b'\\' | b'@' | b'?' | b'#') {
            return Err(Error::Invalid("invalid character in server target host"));
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains(':') {
        let addr: std::net::Ipv6Addr = lower
            .parse()
            .map_err(|_| Error::Invalid("invalid IPv6 literal in server target host"))?;
        Ok(addr.to_string())
    } else {
        if !lower.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        }) {
            return Err(Error::Invalid("invalid hostname character"));
        }
        Ok(lower)
    }
}

/// Transfer policy for explicit NeoForge connections.
///
/// Defaults to [`TransferPolicy::Refuse`], matching fail-closed behavior when
/// no destination allowlist has been attested out of band.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TransferPolicy {
    /// Refuse every configuration- and play-phase transfer packet.
    #[default]
    Refuse,
    /// Follow transfers only to explicitly attested targets up to `max_hops`,
    /// preserving the exact [`LaunchProfile`] and bounded cookies.
    RetainExactProfile {
        allowed_targets: BTreeSet<ServerTarget>,
        max_hops: u8,
    },
}

impl TransferPolicy {
    /// Construct an attested transfer allowlist with strict bounds.
    pub fn retain_exact_profile(
        targets: impl IntoIterator<Item = ServerTarget>,
        max_hops: u8,
    ) -> Result<Self> {
        if max_hops == 0 {
            return Err(Error::Invalid("transfer max_hops must be positive"));
        }
        if max_hops > MAX_TRANSFER_HOPS {
            return Err(Error::Limit("transfer max_hops"));
        }
        let mut allowed_targets = BTreeSet::new();
        for target in targets {
            if allowed_targets.len() >= MAX_TRANSFER_TARGETS && !allowed_targets.contains(&target) {
                return Err(Error::Limit("transfer allowed_targets"));
            }
            if !allowed_targets.insert(target) {
                return Err(Error::Duplicate("transfer target".into()));
            }
        }
        if allowed_targets.is_empty() {
            return Err(Error::Invalid(
                "transfer allowlist must contain at least one target",
            ));
        }
        Ok(Self::RetainExactProfile {
            allowed_targets,
            max_hops,
        })
    }

    /// Validate that this policy allows transferring to `target` from `current_hops`,
    /// returning the next hop count on success.
    pub fn allows(&self, target: &ServerTarget, current_hops: u8) -> Result<u8> {
        match self {
            Self::Refuse => Err(Error::State("transfer_profile_reselection_required")),
            Self::RetainExactProfile {
                allowed_targets,
                max_hops,
            } => {
                if current_hops >= *max_hops {
                    return Err(Error::Limit("transfer_hop_limit"));
                }
                if !allowed_targets.contains(target) {
                    return Err(Error::Invalid("unattested_transfer_target"));
                }
                current_hops
                    .checked_add(1)
                    .ok_or(Error::Limit("transfer_hop_limit"))
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Refuse => Ok(()),
            Self::RetainExactProfile {
                allowed_targets,
                max_hops,
            } => {
                if allowed_targets.is_empty() {
                    return Err(Error::Invalid(
                        "transfer allowlist must contain at least one target",
                    ));
                }
                if allowed_targets.len() > MAX_TRANSFER_TARGETS {
                    return Err(Error::Limit("transfer allowed_targets"));
                }
                if *max_hops == 0 || *max_hops > MAX_TRANSFER_HOPS {
                    return Err(Error::Limit("transfer max_hops"));
                }
                Ok(())
            }
        }
    }
}

/// Reconnection policy for explicit NeoForge sessions.
///
/// Preserving the exact [`LaunchProfile`] across every retry is an
/// unconfigurable invariant, not a toggle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReconnectPolicy {
    pub max_attempts: u8,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            max_attempts: DEFAULT_RECONNECT_ATTEMPTS,
        }
    }
}

impl ReconnectPolicy {
    pub fn new(max_attempts: u8) -> Result<Self> {
        if max_attempts > MAX_RECONNECT_ATTEMPTS {
            return Err(Error::Limit("reconnect max_attempts"));
        }
        Ok(Self { max_attempts })
    }

    pub fn validate(&self) -> Result<()> {
        if self.max_attempts > MAX_RECONNECT_ATTEMPTS {
            return Err(Error::Limit("reconnect max_attempts"));
        }
        Ok(())
    }
}

/// Explicit opt-in launcher profile targeting the exact audited baseline.
#[derive(Clone, PartialEq, Eq)]
pub struct LaunchProfile {
    minecraft: String,
    protocol: i32,
    loader: String,
    pack_sha256: [u8; 32],
    adapters: BTreeSet<Id>,
    transfer_policy: TransferPolicy,
    reconnect_policy: ReconnectPolicy,
    deadlines: TaskOrderDeadlines,
    split_opt_in: bool,
}

impl fmt::Debug for LaunchProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchProfile")
            .field("minecraft", &self.minecraft)
            .field("protocol", &self.protocol)
            .field("loader", &self.loader)
            .field("pack_sha256_prefix", &&self.pack_sha256_hex()[..16])
            .field("adapter_count", &self.adapters.len())
            .field("transfer_policy", &self.transfer_policy_label())
            .field(
                "reconnect_max_attempts",
                &self.reconnect_policy.max_attempts,
            )
            .field("deadlines", &self.deadlines)
            .field("split_opt_in", &self.split_opt_in)
            .finish()
    }
}

impl LaunchProfile {
    /// Construct an explicit profile with default fail-closed opt-outs
    /// (`TransferPolicy::Refuse` and `split_opt_in = false`).
    pub fn new(
        minecraft: &str,
        protocol: i32,
        loader: &str,
        pack_sha256: [u8; 32],
        adapters: Vec<Id>,
    ) -> Result<Self> {
        check_baseline(minecraft, protocol, loader)?;
        if pack_sha256 == [0u8; 32] {
            return Err(Error::Invalid("pack_sha256 must be non-zero"));
        }
        if adapters.len() > MAX_ADAPTERS {
            return Err(Error::Limit("adapter declarations"));
        }
        let mut unique = BTreeSet::new();
        for adapter in adapters {
            if is_reserved_namespace(namespace_of(adapter.as_str())) {
                return Err(Error::Invalid(
                    "adapter channel cannot use a reserved namespace",
                ));
            }
            if !unique.insert(adapter) {
                return Err(Error::Duplicate("adapter channel".into()));
            }
        }
        let profile = Self {
            minecraft: minecraft.to_owned(),
            protocol,
            loader: loader.to_owned(),
            pack_sha256,
            adapters: unique,
            transfer_policy: TransferPolicy::Refuse,
            reconnect_policy: ReconnectPolicy::default(),
            deadlines: TaskOrderDeadlines::default(),
            split_opt_in: false,
        };
        profile.check_serialized_bounds()?;
        Ok(profile)
    }

    pub fn with_transfer_policy(mut self, policy: TransferPolicy) -> Result<Self> {
        policy.validate()?;
        self.transfer_policy = policy;
        self.check_serialized_bounds()?;
        Ok(self)
    }

    pub fn with_reconnect_policy(mut self, policy: ReconnectPolicy) -> Result<Self> {
        policy.validate()?;
        self.reconnect_policy = policy;
        self.check_serialized_bounds()?;
        Ok(self)
    }

    pub fn with_deadlines(mut self, deadlines: TaskOrderDeadlines) -> Result<Self> {
        deadlines.validate()?;
        self.deadlines = deadlines;
        self.check_serialized_bounds()?;
        Ok(self)
    }

    pub fn with_split_opt_in(mut self, split_opt_in: bool) -> Self {
        self.split_opt_in = split_opt_in;
        self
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

    pub fn pack_sha256(&self) -> [u8; 32] {
        self.pack_sha256
    }

    pub fn pack_sha256_hex(&self) -> String {
        encode_hex(&self.pack_sha256)
    }

    pub fn adapters(&self) -> &BTreeSet<Id> {
        &self.adapters
    }

    pub fn transfer_policy(&self) -> &TransferPolicy {
        &self.transfer_policy
    }

    pub fn reconnect_policy(&self) -> ReconnectPolicy {
        self.reconnect_policy
    }

    pub fn deadlines(&self) -> TaskOrderDeadlines {
        self.deadlines
    }

    pub fn split_opt_in(&self) -> bool {
        self.split_opt_in
    }

    /// Re-verify every baseline, fingerprint, namespace, and policy invariant.
    pub fn validate(&self) -> Result<()> {
        check_baseline(&self.minecraft, self.protocol, &self.loader)?;
        if self.pack_sha256 == [0u8; 32] {
            return Err(Error::Invalid("pack_sha256 must be non-zero"));
        }
        if self.adapters.len() > MAX_ADAPTERS {
            return Err(Error::Limit("adapter declarations"));
        }
        for adapter in &self.adapters {
            if is_reserved_namespace(namespace_of(adapter.as_str())) {
                return Err(Error::Invalid(
                    "adapter channel cannot use a reserved namespace",
                ));
            }
        }
        self.transfer_policy.validate()?;
        self.reconnect_policy.validate()?;
        self.deadlines.validate()?;
        self.check_serialized_bounds()?;
        Ok(())
    }

    fn check_serialized_bounds(&self) -> Result<()> {
        let kv = self.to_kv();
        if kv.len() > MAX_PROFILE_TEXT_BYTES {
            return Err(Error::Limit("launch profile text bytes"));
        }
        if kv.split('\n').count() > MAX_PROFILE_LINES {
            return Err(Error::Limit("launch profile line count"));
        }
        Ok(())
    }

    fn transfer_policy_label(&self) -> String {
        match &self.transfer_policy {
            TransferPolicy::Refuse => "refuse".to_owned(),
            TransferPolicy::RetainExactProfile {
                allowed_targets,
                max_hops,
            } => format!(
                "retain(targets={},max_hops={})",
                allowed_targets.len(),
                max_hops
            ),
        }
    }

    /// Redacted single-line summary suitable for CLI inspection and logs.
    pub fn summary(&self) -> String {
        let hex = self.pack_sha256_hex();
        format!(
            "minecraft={} protocol={} neoforge={} pack_sha256_prefix={} adapters={} transfer={} reconnect_max_attempts={} epoch_lifetime_ms={} task_timeout_ms={} split_opt_in={}",
            self.minecraft,
            self.protocol,
            self.loader,
            &hex[..16],
            self.adapters.len(),
            self.transfer_policy_label(),
            self.reconnect_policy.max_attempts,
            self.deadlines.epoch_lifetime_ms,
            self.deadlines.task_timeout_ms,
            self.split_opt_in,
        )
    }

    /// Serialize deterministically to the strict `key=value` profile format.
    pub fn to_kv(&self) -> String {
        let mut lines = vec![
            format!("minecraft={}", self.minecraft),
            format!("protocol={}", self.protocol),
            format!("neoforge={}", self.loader),
            format!("pack_sha256={}", self.pack_sha256_hex()),
        ];
        for adapter in &self.adapters {
            lines.push(format!("adapter={adapter}"));
        }
        match &self.transfer_policy {
            TransferPolicy::Refuse => lines.push("transfer_policy=refuse".to_owned()),
            TransferPolicy::RetainExactProfile {
                allowed_targets,
                max_hops,
            } => {
                lines.push("transfer_policy=retain".to_owned());
                lines.push(format!("transfer_max_hops={max_hops}"));
                for target in allowed_targets {
                    lines.push(format!("transfer_target={}", target.to_address()));
                }
            }
        }
        lines.push(format!(
            "reconnect_max_attempts={}",
            self.reconnect_policy.max_attempts
        ));
        lines.push(format!(
            "epoch_lifetime_ms={}",
            self.deadlines.epoch_lifetime_ms
        ));
        lines.push(format!(
            "task_timeout_ms={}",
            self.deadlines.task_timeout_ms
        ));
        lines.push(format!("split_opt_in={}", self.split_opt_in));
        lines.push(String::new());
        lines.join("\n")
    }

    /// Parse the strict bounded `key=value` profile format.
    ///
    /// Unknown keys (including any attempt to pass test-only or finish-bypass
    /// flags), duplicate single-value keys, control bytes, missing required
    /// fields, and inconsistent transfer options are rejected.
    pub fn parse_kv(text: &str) -> Result<Self> {
        if text.len() > MAX_PROFILE_TEXT_BYTES {
            return Err(Error::Limit("launch profile text bytes"));
        }
        let mut minecraft: Option<String> = None;
        let mut protocol: Option<i32> = None;
        let mut loader: Option<String> = None;
        let mut pack_sha256: Option<[u8; 32]> = None;
        let mut adapters: Vec<Id> = Vec::new();
        let mut transfer_policy_mode: Option<&str> = None;
        let mut transfer_targets: Vec<ServerTarget> = Vec::new();
        let mut transfer_max_hops: Option<u8> = None;
        let mut reconnect_max_attempts: Option<u8> = None;
        let mut epoch_lifetime_ms: Option<u64> = None;
        let mut task_timeout_ms: Option<u64> = None;
        let mut split_opt_in: Option<bool> = None;

        for (line_idx, raw_line) in text.split('\n').enumerate() {
            if line_idx >= MAX_PROFILE_LINES {
                return Err(Error::Limit("launch profile line count"));
            }
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7f) {
                return Err(Error::Invalid("control character in launch profile"));
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let (key, value) = trimmed
                .split_once('=')
                .ok_or(Error::Invalid("expected key=value line in launch profile"))?;
            let key = key.trim();
            let value = value.trim();
            if key.is_empty() || value.is_empty() {
                return Err(Error::Invalid("empty key or value in launch profile"));
            }
            match key {
                "minecraft" => set_once(&mut minecraft, value.to_owned(), "minecraft")?,
                "protocol" => {
                    let parsed: i32 = value
                        .parse()
                        .map_err(|_| Error::Invalid("invalid protocol integer"))?;
                    set_once(&mut protocol, parsed, "protocol")?;
                }
                "neoforge" => set_once(&mut loader, value.to_owned(), "neoforge")?,
                "pack_sha256" => {
                    let digest = decode_sha256_hex(value)?;
                    set_once(&mut pack_sha256, digest, "pack_sha256")?;
                }
                "adapter" => {
                    if adapters.len() >= MAX_ADAPTERS {
                        return Err(Error::Limit("adapter declarations"));
                    }
                    adapters.push(Id::parse(value)?);
                }
                "transfer_policy" => {
                    let mode = match value {
                        "refuse" => "refuse",
                        "retain" => "retain",
                        _ => {
                            return Err(Error::Invalid("transfer_policy must be refuse or retain"))
                        }
                    };
                    set_once(&mut transfer_policy_mode, mode, "transfer_policy")?;
                }
                "transfer_target" => {
                    if transfer_targets.len() >= MAX_TRANSFER_TARGETS {
                        return Err(Error::Limit("transfer allowed_targets"));
                    }
                    transfer_targets.push(ServerTarget::parse(value)?);
                }
                "transfer_max_hops" => {
                    let parsed: u8 = value
                        .parse()
                        .map_err(|_| Error::Invalid("invalid transfer_max_hops integer"))?;
                    set_once(&mut transfer_max_hops, parsed, "transfer_max_hops")?;
                }
                "reconnect_max_attempts" => {
                    let parsed: u8 = value
                        .parse()
                        .map_err(|_| Error::Invalid("invalid reconnect_max_attempts integer"))?;
                    set_once(
                        &mut reconnect_max_attempts,
                        parsed,
                        "reconnect_max_attempts",
                    )?;
                }
                "epoch_lifetime_ms" => {
                    let parsed: u64 = value
                        .parse()
                        .map_err(|_| Error::Invalid("invalid epoch_lifetime_ms integer"))?;
                    set_once(&mut epoch_lifetime_ms, parsed, "epoch_lifetime_ms")?;
                }
                "task_timeout_ms" => {
                    let parsed: u64 = value
                        .parse()
                        .map_err(|_| Error::Invalid("invalid task_timeout_ms integer"))?;
                    set_once(&mut task_timeout_ms, parsed, "task_timeout_ms")?;
                }
                "split_opt_in" => {
                    let parsed = parse_bool(value)?;
                    set_once(&mut split_opt_in, parsed, "split_opt_in")?;
                }
                _ => return Err(Error::Invalid("unknown key in launch profile")),
            }
        }

        let minecraft = minecraft.ok_or_else(|| Error::Missing("minecraft".into()))?;
        let protocol = protocol.ok_or_else(|| Error::Missing("protocol".into()))?;
        let loader = loader.ok_or_else(|| Error::Missing("neoforge".into()))?;
        let pack_sha256 = pack_sha256.ok_or_else(|| Error::Missing("pack_sha256".into()))?;

        let transfer_policy = match transfer_policy_mode.unwrap_or("refuse") {
            "refuse" => {
                if !transfer_targets.is_empty() || transfer_max_hops.is_some() {
                    return Err(Error::Invalid(
                        "transfer_target and transfer_max_hops require transfer_policy=retain",
                    ));
                }
                TransferPolicy::Refuse
            }
            "retain" => {
                let max_hops =
                    transfer_max_hops.ok_or_else(|| Error::Missing("transfer_max_hops".into()))?;
                TransferPolicy::retain_exact_profile(transfer_targets, max_hops)?
            }
            _ => unreachable!("validated above"),
        };

        let mut deadlines = TaskOrderDeadlines::default();
        if let Some(ms) = epoch_lifetime_ms {
            deadlines.epoch_lifetime_ms = ms;
        }
        if let Some(ms) = task_timeout_ms {
            deadlines.task_timeout_ms = ms;
        }

        let reconnect_policy = match reconnect_max_attempts {
            Some(max_attempts) => ReconnectPolicy::new(max_attempts)?,
            None => ReconnectPolicy::default(),
        };

        if adapters.len() > MAX_ADAPTERS {
            return Err(Error::Limit("adapter declarations"));
        }
        let mut unique = BTreeSet::new();
        for adapter in adapters {
            if is_reserved_namespace(namespace_of(adapter.as_str())) {
                return Err(Error::Invalid(
                    "adapter channel cannot use a reserved namespace",
                ));
            }
            if !unique.insert(adapter) {
                return Err(Error::Duplicate("adapter channel".into()));
            }
        }
        let profile = Self {
            minecraft,
            protocol,
            loader,
            pack_sha256,
            adapters: unique,
            transfer_policy,
            reconnect_policy,
            deadlines,
            split_opt_in: split_opt_in.unwrap_or(false),
        };
        profile.validate()?;
        Ok(profile)
    }
}

/// Strictly parse `--neoforge-profile <path>` from CLI arguments, returning
/// `Ok(None)` when absent and refusing duplicates, missing values, or any
/// attempt to pass test-profile / finish-bypass flags.
pub fn parse_cli_profile_path(args: &[String]) -> Result<Option<String>> {
    let mut found: Option<String> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--neoforge-profile" => {
                let path = iter
                    .next()
                    .ok_or(Error::Invalid("--neoforge-profile requires a file path"))?;
                if path.is_empty() || path.starts_with('-') {
                    return Err(Error::Invalid("invalid --neoforge-profile path"));
                }
                if found.replace(path.clone()).is_some() {
                    return Err(Error::Duplicate("--neoforge-profile".into()));
                }
            }
            "--test-profile" | "--skip-finish-refusal" | "--allow-vanilla-fallback" => {
                return Err(Error::Invalid(
                    "forbidden test/bypass flag rejected by production launcher parser",
                ));
            }
            _ => {}
        }
    }
    Ok(found)
}

fn is_reserved_namespace(ns: &str) -> bool {
    matches!(ns, "minecraft" | "neoforge" | "c" | "horizon")
}

fn namespace_of(id: &str) -> &str {
    id.split_once(':').map_or("", |(ns, _)| ns)
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<()> {
    if slot.is_some() {
        return Err(Error::Duplicate(name.into()));
    }
    *slot = Some(value);
    Ok(())
}

fn parse_bool(value: &str) -> Result<bool> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Error::Invalid("boolean value must be true or false")),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_sha256_hex(hex: &str) -> Result<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Invalid(
            "pack_sha256 must be exactly 64 ASCII hex digits",
        ));
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        out[i] = (hex_nibble(bytes[i * 2])? << 4) | hex_nibble(bytes[i * 2 + 1])?;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(Error::Invalid("invalid hex digit in pack_sha256")),
    }
}

/// Classification of a disconnect for automatic reconnection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisconnectClass {
    /// Transient socket/network loss or server shutdown/full/restart.
    RetryableTransport,
    /// Protocol, policy, loader, finish, transfer, kick, ban, or auth refusal.
    NonRetryablePolicyOrProtocol,
}

/// Classify whether a disconnect may be automatically retried (always keeping
/// the exact [`LaunchProfile`]). Fails closed on unknown server reasons and on
/// every NeoForge/loader/finish/transfer refusal.
pub fn classify_disconnect(reason: &str, key: Option<&str>, from_server: bool) -> DisconnectClass {
    const NEVER_KEYS: [&str; 18] = [
        "disconnect.transfer",
        "neoforge.network.",
        "multiplayer.disconnect.banned",
        "multiplayer.disconnect.ip_banned",
        "multiplayer.disconnect.kicked",
        "multiplayer.disconnect.not_whitelisted",
        "multiplayer.disconnect.incompatible",
        "multiplayer.disconnect.outdated_client",
        "multiplayer.disconnect.outdated_server",
        "multiplayer.disconnect.duplicate_login",
        "multiplayer.disconnect.unverified_username",
        "disconnect.loginFailedInfo.invalidSession",
        "disconnect.loginFailedInfo.insufficientPrivileges",
        "disconnect.loginFailedInfo.userBanned",
        "horizon.multiplayer.not_signed_in",
        "horizon.multiplayer.invalid_address",
        "horizon.multiplayer.incoming_too_large",
        "horizon.build_mismatch",
    ];
    const RETRY_KEYS: [&str; 6] = [
        "multiplayer.disconnect.server_shutdown",
        "multiplayer.disconnect.server_full",
        "multiplayer.disconnect.slow_login",
        "multiplayer.disconnect.authservers_down",
        "disconnect.loginFailedInfo.serversUnavailable",
        "disconnect.timeout",
    ];
    if let Some(k) = key {
        if k == "disconnect.loginFailedInfo" || NEVER_KEYS.iter().any(|p| k.starts_with(p)) {
            return DisconnectClass::NonRetryablePolicyOrProtocol;
        }
        if RETRY_KEYS.iter().any(|p| k.starts_with(p)) {
            return DisconnectClass::RetryableTransport;
        }
    }

    let lower = reason.to_ascii_lowercase();
    const NEVER_TEXT: [&str; 32] = [
        "configuration/",
        "play/split:",
        "play/transfer:",
        "play/policy:",
        "play/order:",
        "play/plug:",
        "play/batch:",
        "play/admission:",
        "play/encode:",
        "connection/login:",
        "connection/policy:",
        "connection/transfer:",
        "connection/profile:",
        "launcher/",
        "modded_play_boundary_not_implemented",
        "unsupported_baseline",
        "inventory_mismatch",
        "compatibility_tasks_or_content_incomplete",
        "unsupported common network version",
        "ban",
        "kick",
        "white-list",
        "whitelist",
        "incompatible",
        "outdated",
        "another location",
        "online mode",
        "invalid server address",
        "invalid session",
        "multiplayer is disabled",
        "failed to verify username",
        "microsoft account",
    ];
    if NEVER_TEXT.iter().any(|needle| lower.contains(needle)) {
        return DisconnectClass::NonRetryablePolicyOrProtocol;
    }
    if !from_server {
        return DisconnectClass::RetryableTransport;
    }
    const RETRY_TEXT: [&str; 6] = [
        "server closed",
        "timed out",
        "the server is full",
        "took too long to log in",
        "authentication servers",
        "restart",
    ];
    if RETRY_TEXT.iter().any(|needle| lower.contains(needle)) {
        DisconnectClass::RetryableTransport
    } else {
        DisconnectClass::NonRetryablePolicyOrProtocol
    }
}

/// Wire intent for a connection attempt started by [`LauncherRuntime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionIntent {
    Login,
    Transfer { hop: u8 },
}

/// Immutable description of one connection or reconfiguration epoch started by
/// [`LauncherRuntime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionSpec {
    pub connection_id: u64,
    pub epoch: u64,
    pub target: ServerTarget,
    pub intent: ConnectionIntent,
    pub profile: LaunchProfile,
    pub cookies: BTreeMap<Id, Vec<u8>>,
}

/// Approved transfer transition waiting for [`LauncherRuntime::begin_transferred_connection`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferDecision {
    pub target: ServerTarget,
    pub next_hop: u8,
    pub profile: LaunchProfile,
    pub cookie_count: usize,
}

/// Scheduled reconnect attempt preserving the exact [`LaunchProfile`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconnectPlan {
    pub target: ServerTarget,
    pub attempt: u8,
    pub max_attempts: u8,
    pub profile: LaunchProfile,
}

/// Outcome of [`LauncherRuntime::on_disconnect`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisconnectOutcome {
    Reconnect(ReconnectPlan),
    Stopped { class: DisconnectClass },
}

/// Current state of [`LauncherRuntime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeState {
    Idle,
    Active,
    AwaitingTransfer,
    AwaitingReconnect,
    Closed,
}

/// Coordinates an explicit NeoForge [`LaunchProfile`] across initial login,
/// reconfiguration, attested transfers, disconnects, reconnects, and terminal
/// cleanup while owning the underlying [`TaskOrderLifecycle`].
pub struct LauncherRuntime {
    profile: LaunchProfile,
    origin: ServerTarget,
    current_target: ServerTarget,
    next_connection_id: u64,
    active_connection_id: Option<u64>,
    lifecycle: TaskOrderLifecycle,
    cookies: BTreeMap<Id, Vec<u8>>,
    transfer_hops: u8,
    pending_transfer: Option<(ServerTarget, u8)>,
    pending_reconnect: Option<u8>,
    reconnect_attempts: u8,
    state: RuntimeState,
}

impl LauncherRuntime {
    pub fn new(profile: LaunchProfile, target: ServerTarget) -> Result<Self> {
        profile.validate()?;
        Ok(Self {
            profile,
            origin: target.clone(),
            current_target: target,
            next_connection_id: 1,
            active_connection_id: None,
            lifecycle: TaskOrderLifecycle::new(),
            cookies: BTreeMap::new(),
            transfer_hops: 0,
            pending_transfer: None,
            pending_reconnect: None,
            reconnect_attempts: 0,
            state: RuntimeState::Idle,
        })
    }

    pub fn profile(&self) -> &LaunchProfile {
        &self.profile
    }

    pub fn origin(&self) -> &ServerTarget {
        &self.origin
    }

    pub fn current_target(&self) -> &ServerTarget {
        &self.current_target
    }

    pub fn state(&self) -> RuntimeState {
        self.state
    }

    pub fn active_connection_id(&self) -> Option<u64> {
        self.active_connection_id
    }

    pub fn current_epoch(&self) -> Option<u64> {
        self.lifecycle.current_epoch()
    }

    pub fn closed_epochs(&self) -> u64 {
        self.lifecycle.closed_epochs()
    }

    pub fn transfer_hops(&self) -> u8 {
        self.transfer_hops
    }

    pub fn reconnect_attempts(&self) -> u8 {
        self.reconnect_attempts
    }

    pub fn cookies(&self) -> &BTreeMap<Id, Vec<u8>> {
        &self.cookies
    }

    pub fn active_runner(&self) -> Option<&ConfigurationTaskRunner> {
        self.lifecycle.active()
    }

    pub fn active_runner_mut(&mut self) -> Option<&mut ConfigurationTaskRunner> {
        self.lifecycle.active_mut()
    }

    /// Start the initial connection epoch. Refuses if already started or closed.
    pub fn begin_initial_connection<F>(
        &mut self,
        build_bundle: F,
        policy: TaskGraphPolicy,
        now_ms: u64,
    ) -> Result<ConnectionSpec>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        if self.state != RuntimeState::Idle {
            return Err(Error::State(
                "initial connection allowed only from Idle state",
            ));
        }
        let policy = self.bound_policy(policy)?;
        let connection_id = self.allocate_connection_id()?;
        let epoch = self.lifecycle.begin_epoch(
            self.profile.minecraft(),
            self.profile.protocol(),
            self.profile.loader(),
            build_bundle,
            policy,
            now_ms,
        )?;
        self.active_connection_id = Some(connection_id);
        self.transfer_hops = 0;
        self.state = RuntimeState::Active;
        Ok(ConnectionSpec {
            connection_id,
            epoch,
            target: self.current_target.clone(),
            intent: ConnectionIntent::Login,
            profile: self.profile.clone(),
            cookies: BTreeMap::new(),
        })
    }

    /// Re-enter configuration on the same connection: closes the previous epoch
    /// first, allocates a fresh monotonic epoch, keeps connection ID, target,
    /// cookies, and the exact [`LaunchProfile`].
    pub fn on_reconfiguration<F>(
        &mut self,
        build_bundle: F,
        policy: TaskGraphPolicy,
        now_ms: u64,
    ) -> Result<ConnectionSpec>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        if self.state != RuntimeState::Active {
            return Err(Error::State(
                "reconfiguration requires an active connection",
            ));
        }
        let connection_id = self
            .active_connection_id
            .ok_or(Error::State("missing active connection id"))?;
        let policy = match self.bound_policy(policy) {
            Ok(p) => p,
            Err(err) => {
                self.lifecycle.close_active_epoch();
                self.active_connection_id = None;
                self.cookies.clear();
                self.transfer_hops = 0;
                self.state = RuntimeState::Idle;
                return Err(err);
            }
        };
        let epoch = match self.lifecycle.reconnect(
            self.profile.minecraft(),
            self.profile.protocol(),
            self.profile.loader(),
            build_bundle,
            policy,
            now_ms,
        ) {
            Ok(epoch) => epoch,
            Err(err) => {
                self.active_connection_id = None;
                self.cookies.clear();
                self.transfer_hops = 0;
                self.state = RuntimeState::Idle;
                return Err(err);
            }
        };
        Ok(ConnectionSpec {
            connection_id,
            epoch,
            target: self.current_target.clone(),
            intent: if self.transfer_hops == 0 {
                ConnectionIntent::Login
            } else {
                ConnectionIntent::Transfer {
                    hop: self.transfer_hops,
                }
            },
            profile: self.profile.clone(),
            cookies: self.cookies.clone(),
        })
    }

    /// Store a bounded cookie on the active connection.
    pub fn store_cookie(&mut self, key: Id, payload: Vec<u8>) -> Result<()> {
        if self.state != RuntimeState::Active {
            return Err(Error::State("cookies may only be stored while Active"));
        }
        if payload.len() > MAX_COOKIE_BYTES {
            return Err(Error::Limit("cookie payload bytes"));
        }
        if self.cookies.len() >= MAX_COOKIES && !self.cookies.contains_key(&key) {
            return Err(Error::Limit("cookie count"));
        }
        self.cookies.insert(key, payload);
        Ok(())
    }

    /// Process a wire `Transfer(host, port)` packet. Always closes the active
    /// epoch **first**. On policy approval, preserves the exact profile and
    /// cookies for [`Self::begin_transferred_connection`]; on refusal, clears
    /// cookies and leaves zero fallback target.
    pub fn on_transfer(&mut self, host: &str, port: i32) -> Result<TransferDecision> {
        self.lifecycle.close_active_epoch();
        self.active_connection_id = None;
        if self.state != RuntimeState::Active {
            self.cookies.clear();
            self.transfer_hops = 0;
            self.pending_transfer = None;
            return Err(Error::State("transfer requires an active connection"));
        }
        let target = match ServerTarget::from_wire(host, port) {
            Ok(target) => target,
            Err(err) => {
                self.clear_transfer_and_return_idle();
                return Err(err);
            }
        };
        let next_hop = match self
            .profile
            .transfer_policy()
            .allows(&target, self.transfer_hops)
        {
            Ok(hop) => hop,
            Err(err) => {
                self.clear_transfer_and_return_idle();
                return Err(err);
            }
        };
        self.pending_transfer = Some((target.clone(), next_hop));
        self.state = RuntimeState::AwaitingTransfer;
        Ok(TransferDecision {
            target,
            next_hop,
            profile: self.profile.clone(),
            cookie_count: self.cookies.len(),
        })
    }

    /// Start the attested transfer connection prepared by [`Self::on_transfer`].
    /// Allocates a new connection ID and fresh monotonic epoch, carries cookies,
    /// and preserves the exact [`LaunchProfile`].
    pub fn begin_transferred_connection<F>(
        &mut self,
        build_bundle: F,
        policy: TaskGraphPolicy,
        now_ms: u64,
    ) -> Result<ConnectionSpec>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        if self.state != RuntimeState::AwaitingTransfer {
            return Err(Error::State("no approved transfer is pending"));
        }
        let (target, hop) = match self.pending_transfer.take() {
            Some(entry) => entry,
            None => {
                self.clear_transfer_and_return_idle();
                return Err(Error::State("missing pending transfer target"));
            }
        };
        let policy = match self.bound_policy(policy) {
            Ok(p) => p,
            Err(err) => {
                self.clear_transfer_and_return_idle();
                return Err(err);
            }
        };
        let connection_id = match self.allocate_connection_id() {
            Ok(id) => id,
            Err(err) => {
                self.clear_transfer_and_return_idle();
                return Err(err);
            }
        };
        let epoch = match self.lifecycle.begin_epoch(
            self.profile.minecraft(),
            self.profile.protocol(),
            self.profile.loader(),
            build_bundle,
            policy,
            now_ms,
        ) {
            Ok(epoch) => epoch,
            Err(err) => {
                self.clear_transfer_and_return_idle();
                return Err(err);
            }
        };
        self.current_target = target.clone();
        self.transfer_hops = hop;
        self.active_connection_id = Some(connection_id);
        self.state = RuntimeState::Active;
        Ok(ConnectionSpec {
            connection_id,
            epoch,
            target,
            intent: ConnectionIntent::Transfer { hop },
            profile: self.profile.clone(),
            cookies: self.cookies.clone(),
        })
    }

    /// Handle a disconnect. Always closes the active epoch **first**, clears
    /// transfer cookies, resets transfer hops, and schedules a profile-preserving
    /// reconnect only for retryable non-user-initiated failures within policy.
    pub fn on_disconnect(
        &mut self,
        reason: &str,
        key: Option<&str>,
        from_server: bool,
        user_initiated: bool,
    ) -> DisconnectOutcome {
        self.lifecycle.close_active_epoch();
        self.active_connection_id = None;
        self.cookies.clear();
        self.transfer_hops = 0;
        self.pending_transfer = None;
        self.pending_reconnect = None;

        if self.state == RuntimeState::Closed {
            self.reconnect_attempts = 0;
            return DisconnectOutcome::Stopped {
                class: DisconnectClass::NonRetryablePolicyOrProtocol,
            };
        }

        let class = if user_initiated {
            DisconnectClass::NonRetryablePolicyOrProtocol
        } else {
            classify_disconnect(reason, key, from_server)
        };
        let max_attempts = self.profile.reconnect_policy().max_attempts;
        if class == DisconnectClass::RetryableTransport && self.reconnect_attempts < max_attempts {
            self.reconnect_attempts = self.reconnect_attempts.saturating_add(1);
            let attempt = self.reconnect_attempts;
            self.pending_reconnect = Some(attempt);
            self.state = RuntimeState::AwaitingReconnect;
            DisconnectOutcome::Reconnect(ReconnectPlan {
                target: self.current_target.clone(),
                attempt,
                max_attempts,
                profile: self.profile.clone(),
            })
        } else {
            self.reconnect_attempts = 0;
            self.state = RuntimeState::Idle;
            DisconnectOutcome::Stopped { class }
        }
    }

    /// Begin a scheduled reconnect with a fresh connection ID, fresh monotonic
    /// epoch, `ConnectionIntent::Login`, empty cookies, and exact [`LaunchProfile`].
    pub fn begin_reconnect<F>(
        &mut self,
        build_bundle: F,
        policy: TaskGraphPolicy,
        now_ms: u64,
    ) -> Result<ConnectionSpec>
    where
        F: FnOnce(u64) -> Result<ConfigurationTaskBundle>,
    {
        if self.state != RuntimeState::AwaitingReconnect {
            return Err(Error::State("no reconnect is pending"));
        }
        if self.pending_reconnect.take().is_none() {
            self.state = RuntimeState::Idle;
            return Err(Error::State("missing pending reconnect attempt"));
        }
        let policy = match self.bound_policy(policy) {
            Ok(p) => p,
            Err(err) => {
                self.state = RuntimeState::Idle;
                return Err(err);
            }
        };
        let connection_id = match self.allocate_connection_id() {
            Ok(id) => id,
            Err(err) => {
                self.state = RuntimeState::Idle;
                return Err(err);
            }
        };
        let epoch = match self.lifecycle.begin_epoch(
            self.profile.minecraft(),
            self.profile.protocol(),
            self.profile.loader(),
            build_bundle,
            policy,
            now_ms,
        ) {
            Ok(epoch) => epoch,
            Err(err) => {
                self.state = RuntimeState::Idle;
                return Err(err);
            }
        };
        self.cookies.clear();
        self.transfer_hops = 0;
        self.active_connection_id = Some(connection_id);
        self.state = RuntimeState::Active;
        Ok(ConnectionSpec {
            connection_id,
            epoch,
            target: self.current_target.clone(),
            intent: ConnectionIntent::Login,
            profile: self.profile.clone(),
            cookies: BTreeMap::new(),
        })
    }

    /// Mark the active connection as stable in play, resetting the consecutive
    /// reconnect attempt counter.
    pub fn mark_stable_connection(&mut self) {
        if self.state == RuntimeState::Active {
            self.reconnect_attempts = 0;
        }
    }

    /// Idempotent terminal teardown: closes any active epoch, wipes cookies and
    /// pending plans, and refuses all subsequent operations.
    pub fn close(&mut self) {
        self.lifecycle.close_active_epoch();
        self.active_connection_id = None;
        self.cookies.clear();
        self.transfer_hops = 0;
        self.pending_transfer = None;
        self.pending_reconnect = None;
        self.reconnect_attempts = 0;
        self.state = RuntimeState::Closed;
    }

    fn bound_policy(&self, policy: TaskGraphPolicy) -> Result<TaskGraphPolicy> {
        policy.deadlines.validate()?;
        let ceiling = self.profile.deadlines();
        if policy.deadlines.epoch_lifetime_ms > ceiling.epoch_lifetime_ms
            || policy.deadlines.task_timeout_ms > ceiling.task_timeout_ms
        {
            return Err(Error::Invalid(
                "task deadlines cannot exceed launch profile deadlines",
            ));
        }
        Ok(policy)
    }

    fn allocate_connection_id(&mut self) -> Result<u64> {
        let id = self.next_connection_id;
        self.next_connection_id = id
            .checked_add(1)
            .ok_or(Error::Limit("launcher connection id counter"))?;
        Ok(id)
    }

    fn clear_transfer_and_return_idle(&mut self) {
        self.cookies.clear();
        self.transfer_hops = 0;
        self.pending_transfer = None;
        self.reconnect_attempts = 0;
        self.state = RuntimeState::Idle;
    }
}

impl Drop for LauncherRuntime {
    fn drop(&mut self) {
        self.close();
    }
}
