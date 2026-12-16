//! Exact-baseline NeoForge 21.1.248 config-file configuration task (`GOAL.md` step 14).
//!
//! Audited against the official NeoForge 21.1.248 sources artifact (SHA-256
//! `b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f`),
//! verified against its official Maven publisher checksum. Source file hashes
//! are pinned in `provenance/config-files.json`. Paths below are under
//! `net/neoforged/neoforge/`:
//!
//! * `network/payload/ConfigFilePayload.java`: channel `neoforge:config_file`,
//!   codec `ByteBufCodecs.STRING_UTF8` (`fileName`) followed by
//!   `NeoForgeStreamCodecs.UNBOUNDED_BYTE_ARRAY` (`contents`, VarInt length + raw bytes).
//! * `network/NetworkInitialization.java`: registered as `configurationToClient`,
//!   optional, version `"1"`. There is NO serverbound acknowledgment channel.
//! * `network/ConfigurationInitialization.java`: registers `SyncConfig` only when
//!   `listener.hasChannel(ConfigFilePayload.TYPE)` is true.
//! * `network/configuration/SyncConfig.java`: sends one `ConfigFilePayload` per
//!   registered `ModConfig.Type.SERVER` config and immediately calls
//!   `listener().finishCurrentTask(type())` without waiting for any client reply.
//! * `network/ConfigSync.java`: `receiveSyncedConfig` applies synced bytes only on
//!   non-local servers (`!Minecraft.getInstance().isLocalServer()`) and only when
//!   `fileName` is present in `ModConfigs.getFileMap()`.
//! * `common/NeoForgeConfig.java`: defines the stock `neoforge-server.toml` keys
//!   (`removeErroringBlockEntities`, `removeErroringEntities`,
//!   `fullBoundingBoxLadders`, `permissionHandler`, `advertiseDedicatedServerToLan`).
//!
//! Local stricter safety policy:
//! * Per-payload wire body is bounded by `MAX_BODY` (32,767 bytes) and file names
//!   by `MAX_FILE_NAME` (256 bytes); aggregate file count, wire bytes, and content
//!   bytes are bounded per epoch by [`ConfigFileLimits`]. `max_total_wire_bytes`
//!   and `max_total_content_bytes` are trusted host policy (matching `SyncLimits`);
//!   all accounting uses checked arithmetic.
//! * File names must be non-empty, normalized relative names without control
//!   characters, backslashes, drive colons, empty segments, or `.` / `..` segments.
//! * **Known names only:** unlike upstream's `Optional.ofNullable(...).ifPresent(...)`
//!   which silently ignores unknown file names, receiving an unknown file name is a
//!   terminal refusal here.
//! * **Refuse unenforceable semantics:** the host must semantically validate every
//!   received config file and refuse any option, value, or syntax it cannot enforce.
//! * Duplicate file names within the same epoch, trailing bytes, negative/overflow
//!   VarInts, and local-integrated connections (both `receive` and `commit_for_epoch`)
//!   fail CLOSED and poison the epoch.
//! * Staged configs are committed atomically via [`ConfigFileHost::commit_atomically`]
//!   before entering play; no partial batch is published on failure, and teardown
//!   revokes epoch-local state via [`ConfigFileHost::clear_epoch`] (at most once).
//! * There is deliberately no default host and no automatic Loader/owner/patch wiring.
//!   Completing this task never grants permission to finish configuration or join.

use crate::{
    codec::{Id, Phase, Reader, Writer, MAX_BODY},
    negotiation::{Direction, Registration},
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

pub const CHANNEL: &str = "neoforge:config_file";
pub const VERSION: &str = "1";
/// Stock NeoForge 21.1.248 server config file name (`ModConfig.Type.SERVER`, modid `neoforge`).
pub const NEOFORGE_SERVER_CONFIG: &str = "neoforge-server.toml";
/// Local cap on config file name length in UTF-8 bytes.
pub const MAX_FILE_NAME: usize = 256;
/// Hard local ceiling on config files accepted in one configuration epoch.
pub const MAX_CONFIG_FILES: usize = 64;
/// Default aggregate wire/content byte ceiling across all config payloads in one epoch.
pub const DEFAULT_MAX_TOTAL_WIRE_BYTES: usize = 262_144;
/// Local cap on a single TOML key length in `neoforge-server.toml`.
pub const MAX_TOML_KEY: usize = 64;
/// Local cap on a single string value inside `neoforge-server.toml`.
pub const MAX_TOML_STRING: usize = 256;

/// Validates a normalized relative config file name.
/// Rejects empty names, overlong names, ASCII control characters (including NUL),
/// backslashes, drive colons, leading/trailing slashes, empty path segments, and
/// `.` / `..` segments.
pub fn validate_file_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(Error::Invalid("empty config file name"));
    }
    if name.len() > MAX_FILE_NAME {
        return Err(Error::Limit("config file name"));
    }
    if name
        .bytes()
        .any(|b| b.is_ascii_control() || b == b'\\' || b == b':')
    {
        return Err(Error::Invalid("config file name"));
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err(Error::Invalid("config file name path"));
    }
    for segment in name.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Error::Invalid("config file name traversal"));
        }
    }
    Ok(())
}

/// Exact NeoForge 21.1.248 `ConfigFilePayload` wire structure (`neoforge:config_file`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFilePayload {
    pub file_name: String,
    pub contents: Vec<u8>,
}
impl ConfigFilePayload {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes)?;
        let file_name = r.string(MAX_FILE_NAME)?;
        validate_file_name(&file_name)?;
        let content_len = r.count(MAX_BODY)?;
        let mut contents = Vec::with_capacity(content_len.min(1024));
        for _ in 0..content_len {
            contents.push(r.byte()?);
        }
        r.finish()?;
        Ok(Self {
            file_name,
            contents,
        })
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        validate_file_name(&self.file_name)?;
        let mut w = Writer::new();
        w.string(&self.file_name, MAX_FILE_NAME)?;
        w.count(self.contents.len(), MAX_BODY)?;
        for &b in &self.contents {
            w.byte(b)?;
        }
        Ok(w.finish())
    }
}

/// Real wire validator registration for `neoforge:config_file` (configuration,
/// clientbound, optional, version `"1"`). There is NO serverbound ack channel.
pub fn registration() -> Result<Registration> {
    fn validate_payload(body: &[u8]) -> Result<()> {
        ConfigFilePayload::decode(body).map(|_| ())
    }
    Ok(Registration {
        phase: Phase::Configuration,
        id: Id::parse(CHANNEL)?,
        version: VERSION.into(),
        direction: Direction::Clientbound,
        optional: true,
        max_body: MAX_BODY,
        receive: Some(validate_payload),
        validate_send: None,
    })
}

/// Whether the connection targets a remote server or a local integrated server.
/// Upstream `ConfigSync.receiveSyncedConfig` refuses to apply synced configs when
/// `Minecraft.getInstance().isLocalServer()` is true; this task fails closed on
/// `LocalIntegrated` in both `receive` and `commit_for_epoch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionLocality {
    Remote,
    LocalIntegrated,
}

/// Aggregate budgets across one configuration epoch, in addition to `MAX_BODY`
/// per payload and `MAX_FILE_NAME` per file name. `max_total_wire_bytes` and
/// `max_total_content_bytes` are trusted host policy (uncapped, matching
/// `SyncLimits`); arithmetic is checked everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigFileLimits {
    pub max_files: usize,
    pub max_file_bytes: usize,
    pub max_total_wire_bytes: usize,
    pub max_total_content_bytes: usize,
}
impl Default for ConfigFileLimits {
    fn default() -> Self {
        Self {
            max_files: MAX_CONFIG_FILES,
            max_file_bytes: MAX_BODY,
            max_total_wire_bytes: DEFAULT_MAX_TOTAL_WIRE_BYTES,
            max_total_content_bytes: DEFAULT_MAX_TOTAL_WIRE_BYTES,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConfigFileUsage {
    pub files: usize,
    pub wire_bytes: usize,
    pub content_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFileState {
    Active,
    Committed,
    Poisoned,
    Closed,
}

/// Host contract for validating, enforcing, and atomically publishing synced
/// server config files. There is deliberately no blanket or default implementation.
///
/// CONTRACT (enforced by the implementor):
/// * `known_files` returns the exact set of config file names the host knows how
///   to parse and enforce. It must remain stable across the epoch; an unavailable
///   host returns `Err`.
/// * `validate_config` parses `contents` for `file_name` and checks that EVERY
///   effective setting/semantic is actually enforced by the host. Any syntax error,
///   unknown key, or unenforceable setting MUST return `Err` without mutating
///   visible host state.
/// * `commit_atomically` publishes the entire validated epoch batch atomically.
///   `Err` must leave all visible host state unchanged.
/// * `clear_epoch` revokes any connection-local synced config state applied for
///   `epoch` on disconnect or reconfiguration. `ConfigFileTask::close` invokes
///   `clear_epoch` at most once per task instance.
pub trait ConfigFileHost {
    type Prepared;
    fn known_files(&self) -> Result<&BTreeSet<String>>;
    fn validate_config(
        &self,
        epoch: u64,
        file_name: &str,
        contents: &[u8],
    ) -> Result<Self::Prepared>;
    fn commit_atomically(
        &mut self,
        epoch: u64,
        prepared: BTreeMap<String, Self::Prepared>,
    ) -> Result<()>;
    fn clear_epoch(&mut self, epoch: u64);
}

/// Evidence that all config payloads received in `epoch` were validated and
/// atomically committed by the host. `SyncConfig` has NO client ack channel;
/// `ack_channel()` is always `None`.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "record epoch commit completion; SyncConfig has no wire ack"]
pub struct ConfigSyncOutcome {
    epoch: u64,
    applied_files: BTreeSet<String>,
}
impl ConfigSyncOutcome {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn applied_files(&self) -> &BTreeSet<String> {
        &self.applied_files
    }
    /// NeoForge `SyncConfig` finishes server-side immediately after sending all
    /// `neoforge:config_file` payloads and expects NO client acknowledgment.
    pub fn ack_channel(&self) -> Option<&'static str> {
        None
    }
}

/// Epoch-scoped `neoforge:config_file` task owning its host so callers cannot
/// swap hosts between validation and commit.
///
/// Every error or unwinding panic transitions the task to `Poisoned`, discards
/// all staged configs, and refuses further deliveries or commits in this epoch.
/// Calling `close` transitions any state (including `Poisoned`) to `Closed` and
/// revokes epoch-local host state at most once; `Closed` remains terminal.
pub struct ConfigFileTask<H: ConfigFileHost> {
    epoch: u64,
    locality: ConnectionLocality,
    host: H,
    limits: ConfigFileLimits,
    state: ConfigFileState,
    failure: Option<Error>,
    staged: BTreeMap<String, H::Prepared>,
    usage: ConfigFileUsage,
}
impl<H: ConfigFileHost> ConfigFileTask<H> {
    pub fn new(
        epoch: u64,
        locality: ConnectionLocality,
        host: H,
        limits: ConfigFileLimits,
    ) -> Result<Self> {
        if limits.max_files > MAX_CONFIG_FILES {
            return Err(Error::Limit("config file count budget"));
        }
        if limits.max_file_bytes > MAX_BODY {
            return Err(Error::Limit("config file byte budget"));
        }
        let known = host.known_files()?;
        if known.len() > MAX_CONFIG_FILES {
            return Err(Error::Limit("known config files"));
        }
        for name in known {
            validate_file_name(name)?;
        }
        Ok(Self {
            epoch,
            locality,
            host,
            limits,
            state: ConfigFileState::Active,
            failure: None,
            staged: BTreeMap::new(),
            usage: ConfigFileUsage::default(),
        })
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn locality(&self) -> ConnectionLocality {
        self.locality
    }
    pub fn state(&self) -> ConfigFileState {
        self.state
    }
    /// First returned processing error; `None` if poisoned by an unwinding panic.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    pub fn usage(&self) -> ConfigFileUsage {
        self.usage
    }
    pub fn staged_count(&self) -> usize {
        self.staged.len()
    }
    pub fn host(&self) -> &H {
        &self.host
    }
    pub fn into_host(self) -> H {
        self.host
    }

    /// Receive one complete, negotiated `neoforge:config_file` payload body.
    /// Produces NO outbound reply (`SyncConfig` has no client ack).
    pub fn receive(&mut self, body: &[u8]) -> Result<()> {
        self.step(ConfigFileState::Active, ConfigFileState::Active, |this| {
            if this.locality != ConnectionLocality::Remote {
                return Err(Error::State(
                    "config sync refused on local integrated server",
                ));
            }
            this.usage.wire_bytes = bounded_add(
                this.usage.wire_bytes,
                body.len(),
                this.limits.max_total_wire_bytes,
                "config sync total wire bytes",
            )?;
            let payload = ConfigFilePayload::decode(body)?;
            if payload.contents.len() > this.limits.max_file_bytes {
                return Err(Error::Limit("config file contents"));
            }
            let known = this.host.known_files()?;
            if !known.contains(&payload.file_name) {
                return Err(Error::UnsupportedTask(format!(
                    "{CHANNEL}: unknown config file {}",
                    payload.file_name
                )));
            }
            if this.staged.contains_key(&payload.file_name) {
                return Err(Error::Duplicate(payload.file_name));
            }
            let next_files = bounded_add(
                this.usage.files,
                1,
                this.limits.max_files,
                "config sync file count",
            )?;
            let next_content = bounded_add(
                this.usage.content_bytes,
                payload.contents.len(),
                this.limits.max_total_content_bytes,
                "config sync total content bytes",
            )?;
            let prepared =
                this.host
                    .validate_config(this.epoch, &payload.file_name, &payload.contents)?;
            this.usage.files = next_files;
            this.usage.content_bytes = next_content;
            this.staged.insert(payload.file_name, prepared);
            Ok(())
        })
    }

    /// Atomically commit all validated config files staged during this epoch.
    /// Even when zero files were sent, re-checks locality and host availability
    /// and invokes `commit_atomically` so the host explicitly records the epoch
    /// boundary. Refuses `ConnectionLocality::LocalIntegrated`.
    pub fn commit_for_epoch(&mut self) -> Result<ConfigSyncOutcome> {
        self.step(
            ConfigFileState::Active,
            ConfigFileState::Committed,
            |this| {
                if this.locality != ConnectionLocality::Remote {
                    return Err(Error::State(
                        "config sync refused on local integrated server",
                    ));
                }
                let known = this.host.known_files()?;
                for name in this.staged.keys() {
                    if !known.contains(name) {
                        return Err(Error::UnsupportedTask(format!(
                            "{CHANNEL}: config file no longer known {name}"
                        )));
                    }
                }
                let staged = std::mem::take(&mut this.staged);
                let applied_files: BTreeSet<String> = staged.keys().cloned().collect();
                this.host.commit_atomically(this.epoch, staged)?;
                Ok(ConfigSyncOutcome {
                    epoch: this.epoch,
                    applied_files,
                })
            },
        )
    }

    /// Close this epoch on disconnect or reconfiguration, discarding any staged
    /// payloads and revoking epoch-local host config state at most once.
    pub fn close(&mut self) {
        if self.state == ConfigFileState::Closed {
            return;
        }
        self.staged.clear();
        self.host.clear_epoch(self.epoch);
        self.state = ConfigFileState::Closed;
    }

    fn step<T>(
        &mut self,
        required: ConfigFileState,
        next: ConfigFileState,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.state == ConfigFileState::Closed {
            return Err(Error::State("config sync task closed"));
        }
        if self.state == ConfigFileState::Poisoned {
            self.staged.clear();
            return Err(self
                .failure
                .clone()
                .unwrap_or(Error::State("config sync poisoned by panic")));
        }
        let correct = self.state == required;
        // Poison BEFORE parsing or host callbacks so an unwinding panic cannot retry.
        self.state = ConfigFileState::Poisoned;
        let result = if correct {
            f(self)
        } else {
            Err(Error::State("config sync task ordering"))
        };
        match result {
            Ok(value) => {
                self.state = next;
                Ok(value)
            }
            Err(error) => {
                self.staged.clear();
                self.failure = Some(error.clone());
                Err(error)
            }
        }
    }
}

/// Stock NeoForge 21.1.248 `neoforge-server.toml` schema, audited from
/// `net/neoforged/neoforge/common/NeoForgeConfig.java` (`NeoForgeConfig.Server`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeoForgeServerConfig {
    pub remove_erroring_block_entities: bool,
    pub remove_erroring_entities: bool,
    pub full_bounding_box_ladders: bool,
    pub permission_handler: String,
    pub advertise_dedicated_server_to_lan: bool,
}
impl Default for NeoForgeServerConfig {
    fn default() -> Self {
        Self {
            remove_erroring_block_entities: false,
            remove_erroring_entities: false,
            full_bounding_box_ladders: false,
            permission_handler: "neoforge:default_handler".into(),
            advertise_dedicated_server_to_lan: true,
        }
    }
}

/// Explicit host enforcement capabilities for `neoforge-server.toml`.
/// Every client-observable setting defaults to `false` (not enforced) so a host
/// cannot accidentally accept a server config option it does not implement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NeoForgeServerConfigCapabilities {
    /// Whether the host implements NeoForge's `fullBoundingBoxLadders` ladder
    /// collision semantics when enabled by the server.
    pub supports_full_bounding_box_ladders: bool,
}

impl NeoForgeServerConfig {
    /// Parses a strictly bounded flat TOML subset matching `NeoForgeConfig.Server`.
    /// Strips an optional leading UTF-8 BOM and supports both basic (`"..."`) and
    /// literal (`'...'`) TOML strings. Rejects non-UTF-8 bytes, control characters,
    /// tables/sections, invalid/overlong keys, duplicate keys, unknown keys,
    /// malformed values, and overlong strings without reflecting untrusted keys in
    /// error diagnostics.
    pub fn parse_toml(contents: &[u8]) -> Result<Self> {
        if contents.len() > MAX_BODY {
            return Err(Error::Limit("neoforge-server.toml size"));
        }
        let text = std::str::from_utf8(contents).map_err(|_| Error::Utf8)?;
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        if text
            .bytes()
            .any(|b| b.is_ascii_control() && !matches!(b, b'\t' | b'\r' | b'\n'))
        {
            return Err(Error::Invalid("neoforge-server.toml control character"));
        }
        let mut config = Self::default();
        let mut seen: BTreeSet<&'static str> = BTreeSet::new();
        for raw_line in text.lines() {
            let line = strip_toml_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                return Err(Error::UnsupportedTask(
                    "neoforge-server.toml: unexpected TOML table".into(),
                ));
            }
            let (raw_key, raw_val) = line
                .split_once('=')
                .ok_or(Error::Invalid("neoforge-server.toml syntax"))?;
            let key = raw_key.trim();
            let val = raw_val.trim();
            if key.is_empty() || val.is_empty() {
                return Err(Error::Invalid("neoforge-server.toml empty key or value"));
            }
            if key.len() > MAX_TOML_KEY {
                return Err(Error::Limit("neoforge-server.toml key"));
            }
            if !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err(Error::Invalid("neoforge-server.toml key"));
            }
            enum Field {
                RemoveErroringBlockEntities,
                RemoveErroringEntities,
                FullBoundingBoxLadders,
                PermissionHandler,
                AdvertiseDedicatedServerToLan,
            }
            let (canonical_key, field): (&'static str, Field) = match key {
                "removeErroringBlockEntities" => (
                    "removeErroringBlockEntities",
                    Field::RemoveErroringBlockEntities,
                ),
                "removeErroringEntities" => {
                    ("removeErroringEntities", Field::RemoveErroringEntities)
                }
                "fullBoundingBoxLadders" => {
                    ("fullBoundingBoxLadders", Field::FullBoundingBoxLadders)
                }
                "permissionHandler" => ("permissionHandler", Field::PermissionHandler),
                "advertiseDedicatedServerToLan" => (
                    "advertiseDedicatedServerToLan",
                    Field::AdvertiseDedicatedServerToLan,
                ),
                _ => {
                    return Err(Error::UnsupportedTask(format!(
                        "{NEOFORGE_SERVER_CONFIG}: unsupported key"
                    )));
                }
            };
            if !seen.insert(canonical_key) {
                return Err(Error::Duplicate(canonical_key.to_owned()));
            }
            match field {
                Field::RemoveErroringBlockEntities => {
                    config.remove_erroring_block_entities = parse_toml_bool(val)?;
                }
                Field::RemoveErroringEntities => {
                    config.remove_erroring_entities = parse_toml_bool(val)?;
                }
                Field::FullBoundingBoxLadders => {
                    config.full_bounding_box_ladders = parse_toml_bool(val)?;
                }
                Field::PermissionHandler => {
                    config.permission_handler = parse_toml_string(val)?;
                }
                Field::AdvertiseDedicatedServerToLan => {
                    config.advertise_dedicated_server_to_lan = parse_toml_bool(val)?;
                }
            }
        }
        Ok(config)
    }

    /// Checks whether every client-observable setting in this config is enforced
    /// by `capabilities`. Refuses `fullBoundingBoxLadders = true` when the host
    /// does not implement it.
    pub fn enforce(&self, capabilities: NeoForgeServerConfigCapabilities) -> Result<()> {
        if self.full_bounding_box_ladders && !capabilities.supports_full_bounding_box_ladders {
            return Err(Error::UnsupportedTask(format!(
                "{NEOFORGE_SERVER_CONFIG}: fullBoundingBoxLadders=true is not enforced by host"
            )));
        }
        Ok(())
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn parse_toml_bool(val: &str) -> Result<bool> {
    match val {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Error::Invalid("neoforge-server.toml boolean")),
    }
}

fn parse_toml_string(val: &str) -> Result<String> {
    if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        if inner.contains('\'') {
            return Err(Error::Invalid("neoforge-server.toml literal string"));
        }
        if inner.len() > MAX_TOML_STRING {
            return Err(Error::Limit("neoforge-server.toml string"));
        }
        return Ok(inner.to_owned());
    }
    let inner = val
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or(Error::Invalid("neoforge-server.toml string"))?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let next = chars
                .next()
                .ok_or(Error::Invalid("neoforge-server.toml string escape"))?;
            match next {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                _ => return Err(Error::Invalid("neoforge-server.toml string escape")),
            }
        } else if ch == '"' {
            return Err(Error::Invalid("neoforge-server.toml string"));
        } else {
            out.push(ch);
        }
        if out.len() > MAX_TOML_STRING {
            return Err(Error::Limit("neoforge-server.toml string"));
        }
    }
    Ok(out)
}

fn bounded_add(current: usize, added: usize, max: usize, name: &'static str) -> Result<usize> {
    current
        .checked_add(added)
        .filter(|n| *n <= max)
        .ok_or(Error::Limit(name))
}
