//! Stable reusable mod-adapter contract (`GOAL.md` Step 30, `adapter-api`).
//!
//! This module extends the minimal play-only [`crate::plug`] surface into a
//! bounded, per-connection stateful adapter contract covering:
//!
//! - Exact baseline and supported/rejected content-surface constraints
//!   ([`BaselineConstraints`], [`ContentSurface`]);
//! - Per-connection / per-epoch isolated state via [`AdapterFactory`];
//! - Both [`Phase::Configuration`] and [`Phase::Play`] negotiated custom-payload
//!   routing (`neoforge:register` / `neoforge:network`), while
//!   preserving reserved namespaces (`minecraft:`, `neoforge:`, `c:`, `horizon:`)
//!   and refusing custom `IConfigurationTask` handlers;
//! - Explicit lifecycle and reset hooks ([`ModAdapter::on_configuration_ready`],
//!   [`ModAdapter::on_play_enter`], [`ModAdapter::on_reset`]);
//! - Deterministic, bounded async/main-thread completion barriers
//!   ([`CompletionBarrierId`], [`DeliveryOutcome`], [`ActiveAdapterHost::complete_configuration_barrier`], [`ActiveAdapterHost::complete_play_barrier`])
//!   that must drain before play entry and are canceled cleanly on reset;
//! - Bounded budgets (`MAX_ADAPTER_CHANNELS`, `MAX_ADAPTER_BODY`,
//!   `MAX_REPLIES_PER_DELIVERY`, `MAX_PENDING_BARRIERS`, `MAX_DIAGNOSTICS`);
//! - Bounded, sanitized phase/channel diagnostics ([`AdapterDiagnostic`]).
//!
//! This contract never bypasses the verified NeoForge 21.1.248 finish gate:
//! [`ActiveAdapterHost::enter_play`] requires [`Loader::state`] == [`State::Play`]
//! (produced only by a verified [`crate::task_order::ConfigurationTaskRunner`]
//! finish) AND zero pending configuration barriers.

use crate::{
    check_baseline,
    codec::{Id, Phase, MAX_BODY, MAX_CHANNELS, MAX_STRING},
    loader::Loader,
    negotiation::{Direction, Registration, State},
    session::Outbound,
    Error, Result, MINECRAFT, NEOFORGE, PROTOCOL,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_HOST_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

/// Stable schema version of the reusable adapter contract.
pub const ADAPTER_CONTRACT_VERSION: u32 = 1;
/// Exact pinned upstream Horizon commit SHA verified by this compatibility layer.
pub const HORIZON_PIN: &str = "ae632edf48f6cae3ba52a5c81523ec712488c9cc";

/// Maximum body size per unsplit adapter payload (vanilla serverbound limit).
pub const MAX_ADAPTER_BODY: usize = MAX_BODY;
/// Maximum number of channels one adapter host may register in an epoch.
pub const MAX_ADAPTER_CHANNELS: usize = 64;
/// Maximum serverbound replies queued during a single payload delivery or barrier completion.
pub const MAX_REPLIES_PER_DELIVERY: usize = 16;
/// Maximum concurrent pending async/main-thread completion barriers per epoch.
pub const MAX_PENDING_BARRIERS: usize = 64;
/// Maximum retained diagnostic entries per epoch.
pub const MAX_DIAGNOSTICS: usize = 64;
/// Maximum byte length of a sanitized diagnostic detail string.
pub const MAX_DIAGNOSTIC_DETAIL_LEN: usize = 256;

/// Namespaces reserved for Minecraft, NeoForge, common networking, and Horizon engine internals.
pub const RESERVED_NAMESPACES: &[&str] = &["minecraft", "neoforge", "c", "horizon"];

/// Content and transport domains classified as supported vs explicitly rejected
/// on the Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248 baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ContentSurface {
    /// NeoForge `CustomPacketPayload` negotiated channels (configuration + play).
    NeoForgeCustomPayload,
    /// Optional `neoforge:split` transport when explicitly opted in and negotiated.
    NeoForgeSplitOptIn,
    /// Stock NeoForge 21.1.248 configuration tasks (`sync_config`, `data_maps`, `enums`, `feature_flags`).
    StockConfigurationTasks,
    /// Bidirectional semantic translation for items and data components.
    ItemsAndComponents,
    /// Bidirectional semantic translation for blocks, block states, chunks, and palettes.
    BlocksStatesChunks,
    /// Bidirectional semantic translation for entities and metadata serializers.
    EntitiesAndSerializers,
    /// Recipes, tags, menus, particles, and remaining audited content surfaces.
    RecipesTagsMenus,
    /// Known-pack and datapack resource semantic parity.
    ResourceSemantics,
    /// Fabric `ClientPlayNetworking` / `ServerPlayNetworking` via Sinytra Connector (outside plug).
    FabricSinytraNetworking,
    /// Simple Voice Chat UDP voice transport (outside plug).
    SimpleVoiceChatUdp,
    /// Custom mod `IConfigurationTask` handlers (deferred / outside plug).
    CustomConfigurationTasks,
    /// Server-side helper mod installation (explicitly forbidden by `GOAL.md`).
    ServerSideHelperMod,
    /// Non-21.1.248 NeoForge builds or wildcard `21.1.x` compatibility claims.
    OtherNeoForgeVersions,
    /// Silent fallback to vanilla protocol when NeoForge profile fails.
    VanillaFallback,
}

impl ContentSurface {
    /// Whether this surface is supported by the verified 21.1.248 compatibility layer.
    pub const fn is_supported(self) -> bool {
        matches!(
            self,
            Self::NeoForgeCustomPayload
                | Self::NeoForgeSplitOptIn
                | Self::StockConfigurationTasks
                | Self::ItemsAndComponents
                | Self::BlocksStatesChunks
                | Self::EntitiesAndSerializers
                | Self::RecipesTagsMenus
                | Self::ResourceSemantics
        )
    }

    /// Machine-readable reason when a surface is explicitly rejected.
    pub const fn rejection_reason(self) -> Option<&'static str> {
        match self {
            Self::FabricSinytraNetworking => {
                Some("Fabric networking via Sinytra Connector is outside the NeoForge plug")
            }
            Self::SimpleVoiceChatUdp => Some(
                "Simple Voice Chat UDP voice transport is outside the game custom-payload plug",
            ),
            Self::CustomConfigurationTasks => {
                Some("custom mod IConfigurationTask handlers are outside the baseline contract")
            }
            Self::ServerSideHelperMod => {
                Some("server-side helper mods are forbidden; servers keep stock NeoForge mods")
            }
            Self::OtherNeoForgeVersions => {
                Some("only exact MC 1.21.1 / protocol 767 / NeoForge 21.1.248 is supported")
            }
            Self::VanillaFallback => {
                Some("vanilla fallback is forbidden on explicit NeoForge profiles")
            }
            _ => None,
        }
    }
}

/// Exact version and baseline pin enforced by every adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineConstraints {
    pub contract_version: u32,
    pub minecraft: &'static str,
    pub protocol: i32,
    pub neoforge: &'static str,
    pub horizon_pin: &'static str,
}

impl BaselineConstraints {
    /// The only supported baseline for this crate.
    pub const fn pinned() -> Self {
        Self {
            contract_version: ADAPTER_CONTRACT_VERSION,
            minecraft: MINECRAFT,
            protocol: PROTOCOL,
            neoforge: NEOFORGE,
            horizon_pin: HORIZON_PIN,
        }
    }

    /// Validate that a caller's target baseline matches the exact pinned versions.
    pub fn verify_target(minecraft: &str, protocol: i32, neoforge: &str) -> Result<()> {
        check_baseline(minecraft, protocol, neoforge)
    }

    /// Fail closed if an adapter requests a rejected/out-of-scope surface.
    pub fn require_supported(surface: ContentSurface) -> Result<()> {
        if surface.is_supported() {
            Ok(())
        } else {
            Err(Error::UnsupportedTask(
                surface
                    .rejection_reason()
                    .unwrap_or("unsupported content surface")
                    .into(),
            ))
        }
    }
}

/// Reason an adapter epoch was reset or torn down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetReason {
    /// Server initiated reconfiguration; a fresh epoch will follow.
    Reconfiguration,
    /// Clean or transport-level disconnect.
    Disconnect,
    /// Configuration or barrier deadline expired.
    Timeout,
    /// Fail-closed protocol or unnegotiated-channel violation.
    ProtocolError,
    /// An async/main-thread completion barrier returned an error.
    BarrierFailed,
    /// Host explicitly closed the connection/runtime.
    HostClosed,
}

/// Bounded, sanitized diagnostic entry recorded by [`ActiveAdapterHost`].
///
/// [`ActiveAdapterHost`] strips ASCII/Unicode control characters and truncates
/// `detail` to [`MAX_DIAGNOSTIC_DETAIL_LEN`] (256 bytes). Adapters and external
/// log exporters remain responsible for redacting secrets or peer-supplied
/// payload text before placing them in error strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterDiagnostic {
    pub epoch: u64,
    pub phase: Phase,
    pub channel: Option<Id>,
    pub code: &'static str,
    pub detail: String,
}

fn sanitize_detail(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        let safe = if ch.is_control() { ' ' } else { ch };
        if out.len() + safe.len_utf8() > MAX_DIAGNOSTIC_DETAIL_LEN {
            break;
        }
        out.push(safe);
    }
    out
}

/// Channel declaration owned by a mod adapter for either `Phase::Configuration`
/// or `Phase::Play`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterChannel {
    pub phase: Phase,
    pub id: Id,
    /// Exact trimmed version string compared against server `neoforge:register` metadata.
    pub version: String,
    pub direction: Direction,
    /// Optional channels may be omitted by the server without failing negotiation.
    pub optional: bool,
    /// Per-message byte bound (`1..=MAX_ADAPTER_BODY`).
    pub max_body: usize,
}

/// Proof that an [`AdapterBuilder`] registered `(phase, id)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AdapterChannelHandle {
    phase: Phase,
    id: Id,
}

impl AdapterChannelHandle {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn id(&self) -> &Id {
        &self.id
    }
}

/// Monotonic, host-scoped identifier for an outstanding async/main-thread
/// completion barrier.
///
/// Each [`ActiveAdapterHost`] receives a globally unique host instance ID so a
/// delayed barrier completion from an earlier or sibling host can never match
/// or consume a barrier on a replacement host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompletionBarrierId {
    host_instance_id: u64,
    seq: u64,
}

impl CompletionBarrierId {
    /// Per-host monotonic sequence number of this barrier.
    pub fn raw(self) -> u64 {
        self.seq
    }
}

/// Result of handling one clientbound payload in [`ModAdapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryOutcome {
    /// Handling finished synchronously; any queued outbox replies may be emitted now.
    Complete,
    /// Handling deferred work to an async/main-thread barrier. The host tracks this
    /// barrier until [`ActiveAdapterHost::complete_configuration_barrier`] or [`ActiveAdapterHost::complete_play_barrier`] resolves it, and refuses
    /// phase transition into play while configuration barriers remain pending.
    Pending(CompletionBarrierId),
}

/// Read-only context passed to [`ModAdapter`] callbacks for the current epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpochContext {
    pub epoch: u64,
    pub phase: Phase,
    pub pack_sha256: [u8; 32],
    negotiated_config: BTreeSet<Id>,
    negotiated_play: BTreeSet<Id>,
}

impl EpochContext {
    /// Whether `handle` was negotiated by the server for this epoch.
    pub fn is_negotiated(&self, handle: &AdapterChannelHandle) -> bool {
        match handle.phase {
            Phase::Configuration => self.negotiated_config.contains(&handle.id),
            Phase::Play => self.negotiated_play.contains(&handle.id),
        }
    }

    /// Count of negotiated adapter channels in `phase`.
    pub fn negotiated_count(&self, phase: Phase) -> usize {
        match phase {
            Phase::Configuration => self.negotiated_config.len(),
            Phase::Play => self.negotiated_play.len(),
        }
    }
}

/// Bounded reply/barrier sink passed into [`ModAdapter`] payload callbacks.
pub struct AdapterOutbox<'a> {
    host_instance_id: u64,
    phase: Phase,
    entries: &'a BTreeMap<(Phase, Id), AdapterChannel>,
    negotiated: &'a BTreeSet<(Phase, Id)>,
    queued: Vec<Outbound>,
    next_barrier_id: &'a mut u64,
    pending_count: usize,
    allocated_barriers: Vec<CompletionBarrierId>,
}

impl AdapterOutbox<'_> {
    /// Queue a validated serverbound reply on a negotiated channel in the current phase.
    pub fn send(&mut self, channel: &AdapterChannelHandle, body: Vec<u8>) -> Result<()> {
        if self.queued.len() >= MAX_REPLIES_PER_DELIVERY {
            return Err(Error::Limit("adapter replies per delivery"));
        }
        if channel.phase != self.phase {
            return Err(Error::State("adapter reply phase mismatch"));
        }
        let out = validate_outbound(self.entries, self.negotiated, channel, body)?;
        self.queued.push(out);
        Ok(())
    }

    /// Allocate a bounded async/main-thread completion barrier for deferred work.
    pub fn begin_barrier(&mut self) -> Result<CompletionBarrierId> {
        if self.pending_count + self.allocated_barriers.len() >= MAX_PENDING_BARRIERS {
            return Err(Error::Limit("adapter pending barriers"));
        }
        *self.next_barrier_id = self
            .next_barrier_id
            .checked_add(1)
            .ok_or(Error::Limit("adapter barrier id overflow"))?;
        let id = CompletionBarrierId {
            host_instance_id: self.host_instance_id,
            seq: *self.next_barrier_id,
        };
        self.allocated_barriers.push(id);
        Ok(id)
    }
}

/// Stateful per-connection mod adapter trait.
///
/// Implementations are instantiated fresh per epoch via [`AdapterFactory`].
/// Every error returned from a payload or lifecycle callback fails the epoch
/// closed; the host must disconnect and never silently acknowledge.
pub trait ModAdapter: Send {
    /// Called once after modded setup selects configuration channels for this epoch.
    fn on_configuration_ready(&mut self, _ctx: &EpochContext) -> Result<()> {
        Ok(())
    }

    /// Called for each negotiated clientbound/bidirectional configuration payload.
    fn on_configuration_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        _body: &[u8],
        _outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        Err(Error::UnsupportedTask(format!(
            "unhandled configuration payload {}",
            channel.id
        )))
    }

    /// Called once after the verified 21.1.248 finish gate commits [`State::Play`]
    /// and all pending configuration barriers have drained.
    fn on_play_enter(&mut self, _ctx: &EpochContext) -> Result<()> {
        Ok(())
    }

    /// Called for each negotiated clientbound/bidirectional play payload.
    fn on_play_payload(
        &mut self,
        _ctx: &EpochContext,
        channel: &AdapterChannelHandle,
        _body: &[u8],
        _outbox: &mut AdapterOutbox<'_>,
    ) -> Result<DeliveryOutcome> {
        Err(Error::UnsupportedTask(format!(
            "unhandled play payload {}",
            channel.id
        )))
    }

    /// Called deterministically on reconfiguration, disconnect, timeout, or error.
    /// Adapters MUST clear all per-connection/per-epoch state here.
    fn on_reset(&mut self, reason: ResetReason);
}

/// Factory that constructs a fresh, isolated [`AdapterRegistrationSet`] for each
/// connection epoch (initial connect, reconnect, transfer, or reconfiguration).
pub trait AdapterFactory: Send + Sync {
    fn create_epoch(&self, epoch: u64) -> Result<AdapterRegistrationSet>;
}

/// Builder for declaring one epoch's channels and binding a [`ModAdapter`].
#[derive(Default)]
pub struct AdapterBuilder {
    entries: BTreeMap<(Phase, Id), AdapterChannel>,
}

fn refuse_direct_loader_dispatch(_: &[u8]) -> Result<()> {
    Err(Error::State(
        "adapter payloads must route through ActiveAdapterHost",
    ))
}

impl AdapterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one configuration-phase or play-phase channel for this epoch.
    pub fn register(&mut self, channel: AdapterChannel) -> Result<AdapterChannelHandle> {
        let (namespace, _) = channel
            .id
            .as_str()
            .split_once(':')
            .ok_or(Error::Invalid("adapter channel id"))?;
        if RESERVED_NAMESPACES.contains(&namespace) {
            return Err(Error::Invalid("reserved adapter channel namespace"));
        }
        if channel.version.is_empty()
            || channel.version.len() > MAX_STRING
            || channel.version.trim() != channel.version
        {
            return Err(Error::Invalid("adapter channel version"));
        }
        if channel.max_body == 0 || channel.max_body > MAX_ADAPTER_BODY {
            return Err(Error::Limit("adapter channel body"));
        }
        if self.entries.len() >= MAX_ADAPTER_CHANNELS.min(MAX_CHANNELS) {
            return Err(Error::Limit("adapter channels"));
        }
        let key = (channel.phase, channel.id.clone());
        if self.entries.contains_key(&key) {
            return Err(Error::Duplicate(format!(
                "{:?}:{}",
                channel.phase, channel.id
            )));
        }
        let handle = AdapterChannelHandle {
            phase: channel.phase,
            id: channel.id.clone(),
        };
        self.entries.insert(key, channel);
        Ok(handle)
    }

    /// Finalize the channel set with a fresh per-epoch [`ModAdapter`].
    pub fn build(self, adapter: Box<dyn ModAdapter>) -> AdapterRegistrationSet {
        AdapterRegistrationSet {
            entries: self.entries,
            adapter,
        }
    }
}

/// Immutable channel declarations paired with one fresh [`ModAdapter`] instance
/// for a single connection epoch.
pub struct AdapterRegistrationSet {
    entries: BTreeMap<(Phase, Id), AdapterChannel>,
    adapter: Box<dyn ModAdapter>,
}

impl AdapterRegistrationSet {
    /// Whether `(phase, channel)` is registered by this adapter set.
    pub fn owns(&self, phase: Phase, channel: &str) -> bool {
        Id::parse(channel).is_ok_and(|id| self.entries.contains_key(&(phase, id)))
    }

    /// Convert into [`Registration`]s to pass to [`Loader`] / `ConfigurationTaskBundle`.
    /// Offering registrations grants nothing until the server's setup selects them.
    pub fn registrations(&self) -> Vec<Registration> {
        self.entries
            .values()
            .map(|c| Registration {
                phase: c.phase,
                id: c.id.clone(),
                version: c.version.clone(),
                direction: c.direction,
                optional: c.optional,
                max_body: c.max_body,
                receive: (c.direction != Direction::Serverbound)
                    .then_some(refuse_direct_loader_dispatch as fn(&[u8]) -> Result<()>),
                validate_send: (c.direction != Direction::Clientbound)
                    .then_some(refuse_direct_loader_dispatch as fn(&[u8]) -> Result<()>),
            })
            .collect()
    }
}

/// Routing result from [`ActiveAdapterHost::receive_configuration`] or
/// [`ActiveAdapterHost::receive_play`].
#[derive(Debug, PartialEq, Eq)]
pub enum AdapterRouted {
    /// Channel is not owned by this adapter; host's normal routing applies.
    NotAdapter,
    /// Delivered to the adapter synchronously or with an async completion barrier.
    Delivered {
        replies: Vec<Outbound>,
        outcome: DeliveryOutcome,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostPhase {
    Configuration,
    Play,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingBarrier {
    phase: Phase,
    channel: Id,
}

/// Active per-epoch adapter host enforcing negotiation, phase separation,
/// budgets, async completion barriers, diagnostics, and fail-closed reset.
pub struct ActiveAdapterHost {
    host_instance_id: u64,
    loader_instance_id: u64,
    epoch: u64,
    pack_sha256: [u8; 32],
    phase: HostPhase,
    entries: BTreeMap<(Phase, Id), AdapterChannel>,
    negotiated: BTreeSet<(Phase, Id)>,
    adapter: Box<dyn ModAdapter>,
    next_barrier_id: u64,
    pending_barriers: BTreeMap<CompletionBarrierId, PendingBarrier>,
    diagnostics: Vec<AdapterDiagnostic>,
    reset_called: bool,
}

fn validate_outbound(
    entries: &BTreeMap<(Phase, Id), AdapterChannel>,
    negotiated: &BTreeSet<(Phase, Id)>,
    channel: &AdapterChannelHandle,
    body: Vec<u8>,
) -> Result<Outbound> {
    let key = (channel.phase, channel.id.clone());
    let entry = entries
        .get(&key)
        .ok_or_else(|| Error::Missing(format!("unregistered adapter channel {}", channel.id)))?;
    if !negotiated.contains(&key) {
        return Err(Error::UnsupportedTask(format!(
            "adapter channel {} not negotiated",
            channel.id
        )));
    }
    if entry.direction == Direction::Clientbound {
        return Err(Error::Invalid("adapter channel is clientbound only"));
    }
    if body.len() > entry.max_body {
        return Err(Error::Limit("adapter channel body"));
    }
    Ok(Outbound {
        channel: channel.id.clone(),
        body,
    })
}

impl ActiveAdapterHost {
    /// Bind an epoch's [`AdapterRegistrationSet`] after modded setup completes
    /// in configuration (`loader.state() == State::Configuring`).
    pub fn activate_configuration(
        reg_set: AdapterRegistrationSet,
        loader: &Loader,
        epoch: u64,
        pack_sha256: [u8; 32],
    ) -> Result<Self> {
        if epoch == 0 {
            return Err(Error::Invalid("adapter epoch must be non-zero"));
        }
        if pack_sha256 == [0u8; 32] {
            return Err(Error::Invalid("adapter pack_sha256 must be non-zero"));
        }
        if loader.state() != State::Configuring {
            return Err(Error::State(
                "adapter configuration activation requires Configuring state",
            ));
        }
        let mut negotiated = BTreeSet::new();
        for ((phase, id), entry) in &reg_set.entries {
            if *phase == Phase::Configuration {
                if loader
                    .accepted()
                    .contains(&(Phase::Configuration, id.clone()))
                {
                    negotiated.insert((Phase::Configuration, id.clone()));
                } else if !entry.optional {
                    return Err(Error::Missing(format!(
                        "required configuration adapter channel {id}"
                    )));
                }
            }
        }
        let mut host = Self {
            host_instance_id: NEXT_HOST_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            loader_instance_id: loader.instance_id(),
            epoch,
            pack_sha256,
            phase: HostPhase::Configuration,
            entries: reg_set.entries,
            negotiated,
            adapter: reg_set.adapter,
            next_barrier_id: 0,
            pending_barriers: BTreeMap::new(),
            diagnostics: Vec::new(),
            reset_called: false,
        };
        let ctx = host.context(Phase::Configuration);
        if let Err(err) = host.adapter.on_configuration_ready(&ctx) {
            host.record_diag(
                Phase::Configuration,
                None,
                "config_ready_failed",
                &err.to_string(),
            );
            host.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        host.record_diag(
            Phase::Configuration,
            None,
            "config_ready",
            &format!(
                "negotiated={} config channels",
                ctx.negotiated_count(Phase::Configuration)
            ),
        );
        Ok(host)
    }

    /// Transition into play ONLY after the verified 21.1.248 finish gate has
    /// moved `loader` to [`State::Play`] AND all configuration completion
    /// barriers have drained.
    pub fn enter_play(&mut self, loader: &Loader) -> Result<()> {
        if self.phase != HostPhase::Configuration {
            return Err(Error::State(
                "enter_play requires active Configuration phase",
            ));
        }
        if !self.pending_barriers.is_empty() {
            let err = Error::State("cannot enter play while configuration barriers are pending");
            self.record_diag(
                Phase::Configuration,
                None,
                "play_blocked_by_barriers",
                &format!("{} pending barrier(s)", self.pending_barriers.len()),
            );
            return Err(err);
        }
        if loader.instance_id() != self.loader_instance_id {
            return Err(Error::State(
                "adapter enter_play loader instance does not match configuration epoch",
            ));
        }
        if loader.state() != State::Play || !loader.is_verified_production_play() {
            return Err(Error::State(
                "adapter play activation requires a verified production State::Play epoch",
            ));
        }
        for ((phase, id), entry) in &self.entries {
            if *phase == Phase::Play {
                if loader.accepted().contains(&(Phase::Play, id.clone())) {
                    self.negotiated.insert((Phase::Play, id.clone()));
                } else if !entry.optional {
                    let err = Error::Missing(format!("required play adapter channel {id}"));
                    self.record_diag(
                        Phase::Play,
                        Some(id.clone()),
                        "required_play_channel_missing",
                        &err.to_string(),
                    );
                    self.reset(ResetReason::ProtocolError);
                    return Err(err);
                }
            }
        }
        self.phase = HostPhase::Play;
        let ctx = self.context(Phase::Play);
        if let Err(err) = self.adapter.on_play_enter(&ctx) {
            self.record_diag(Phase::Play, None, "play_enter_failed", &err.to_string());
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        self.record_diag(
            Phase::Play,
            None,
            "play_entered",
            &format!(
                "negotiated={} play channels",
                ctx.negotiated_count(Phase::Play)
            ),
        );
        Ok(())
    }

    /// Current epoch number.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether the adapter host is active (not reset/closed).
    pub fn is_active(&self) -> bool {
        self.phase != HostPhase::Closed
    }

    /// Whether the adapter host is currently in play.
    pub fn is_in_play(&self) -> bool {
        self.phase == HostPhase::Play
    }

    /// Whether `handle` was negotiated in the current active epoch.
    pub fn negotiated(&self, handle: &AdapterChannelHandle) -> bool {
        self.is_active() && self.negotiated.contains(&(handle.phase, handle.id.clone()))
    }

    /// Number of currently pending async/main-thread completion barriers.
    pub fn pending_barriers(&self) -> usize {
        self.pending_barriers.len()
    }

    /// Bounded diagnostic log for this epoch (control-character stripped and
    /// truncated to [`MAX_DIAGNOSTIC_DETAIL_LEN`]; adapters and exporters remain
    /// responsible for redacting secrets or peer payload text).
    pub fn diagnostics(&self) -> &[AdapterDiagnostic] {
        &self.diagnostics
    }

    /// Route one clientbound configuration-phase custom payload through the
    /// active [`crate::task_order::ConfigurationTaskRunner`].
    ///
    /// Non-adapter channels return [`AdapterRouted::NotAdapter`] without
    /// modifying or poisoning `runner`. For any channel owned by this adapter,
    /// `runner` must match the [`Loader`] instance bound at
    /// [`Self::activate_configuration`] and must admit the payload under its
    /// task-order rules, deadlines, and `Loader`'s cumulative epoch message and
    /// byte limits before the adapter callback runs. Any admission or adapter
    /// failure fails closed on both the host and `runner`.
    pub fn receive_configuration(
        &mut self,
        runner: &mut crate::task_order::ConfigurationTaskRunner,
        channel: &str,
        body: &[u8],
        now_ms: u64,
    ) -> Result<AdapterRouted> {
        if self.phase != HostPhase::Configuration {
            return Err(Error::State("adapter not in Configuration phase"));
        }
        let Ok(id) = Id::parse(channel) else {
            return Ok(AdapterRouted::NotAdapter);
        };
        let key = (Phase::Configuration, id.clone());
        if !self.entries.contains_key(&key) {
            return Ok(AdapterRouted::NotAdapter);
        }
        if runner.loader().instance_id() != self.loader_instance_id {
            let err = Error::State("configuration runner does not match bound Loader instance");
            self.record_diag(
                Phase::Configuration,
                Some(id),
                "runner_loader_mismatch",
                &err.to_string(),
            );
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        if let Err(err) = runner.admit_adapter_configuration(body.len(), now_ms) {
            self.record_diag(
                Phase::Configuration,
                Some(id),
                "runner_admission_rejected",
                &err.to_string(),
            );
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        let res = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.receive_in_phase(Phase::Configuration, channel, body)
        })) {
            Ok(res) => res,
            Err(payload) => {
                runner.poison_from_adapter();
                self.record_diag(
                    Phase::Configuration,
                    Some(id),
                    "handler_panic",
                    "adapter configuration callback panicked",
                );
                self.reset(ResetReason::ProtocolError);
                std::panic::resume_unwind(payload);
            }
        };
        if res.is_err() {
            runner.poison_from_adapter();
        }
        res
    }

    /// Route one clientbound play-phase custom payload.
    pub fn receive_play(&mut self, channel: &str, body: &[u8]) -> Result<AdapterRouted> {
        if self.phase != HostPhase::Play {
            return Err(Error::State("adapter not in Play phase"));
        }
        self.receive_in_phase(Phase::Play, channel, body)
    }

    fn receive_in_phase(
        &mut self,
        phase: Phase,
        channel: &str,
        body: &[u8],
    ) -> Result<AdapterRouted> {
        let Ok(id) = Id::parse(channel) else {
            return Ok(AdapterRouted::NotAdapter);
        };
        let key = (phase, id.clone());
        let Some(entry) = self.entries.get(&key) else {
            return Ok(AdapterRouted::NotAdapter);
        };
        if !self.negotiated.contains(&key) {
            let err = Error::UnsupportedTask(format!("adapter channel {id} not negotiated"));
            self.record_diag(phase, Some(id), "unnegotiated_channel", &err.to_string());
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        if entry.direction == Direction::Serverbound {
            let err = Error::Invalid("adapter channel is serverbound only");
            self.record_diag(phase, Some(id), "wrong_direction", &err.to_string());
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }
        if body.len() > entry.max_body {
            let err = Error::Limit("adapter channel body");
            self.record_diag(phase, Some(id), "body_limit_exceeded", &err.to_string());
            self.reset(ResetReason::ProtocolError);
            return Err(err);
        }

        let ctx = self.context(phase);
        let handle = AdapterChannelHandle {
            phase,
            id: id.clone(),
        };
        let mut next_id = self.next_barrier_id;
        let pending_count = self.pending_barriers.len();
        let mut outbox = AdapterOutbox {
            host_instance_id: self.host_instance_id,
            phase,
            entries: &self.entries,
            negotiated: &self.negotiated,
            queued: Vec::new(),
            next_barrier_id: &mut next_id,
            pending_count,
            allocated_barriers: Vec::new(),
        };

        let result = match phase {
            Phase::Configuration => {
                self.adapter
                    .on_configuration_payload(&ctx, &handle, body, &mut outbox)
            }
            Phase::Play => self
                .adapter
                .on_play_payload(&ctx, &handle, body, &mut outbox),
        };
        let queued = outbox.queued;
        let allocated = outbox.allocated_barriers;
        self.next_barrier_id = next_id;

        match result {
            Ok(outcome) => {
                match outcome {
                    DeliveryOutcome::Complete => {
                        if !allocated.is_empty() {
                            let err = Error::State(
                                "adapter allocated completion barrier but returned Complete",
                            );
                            self.record_diag(phase, Some(id), "dangling_barrier", &err.to_string());
                            self.reset(ResetReason::ProtocolError);
                            return Err(err);
                        }
                    }
                    DeliveryOutcome::Pending(barrier_id) => {
                        if allocated.len() != 1 || allocated[0] != barrier_id {
                            let err = Error::Invalid("unknown or mismatched completion barrier id");
                            self.record_diag(phase, Some(id), "invalid_barrier", &err.to_string());
                            self.reset(ResetReason::ProtocolError);
                            return Err(err);
                        }
                        self.pending_barriers
                            .insert(barrier_id, PendingBarrier { phase, channel: id });
                    }
                }
                Ok(AdapterRouted::Delivered {
                    replies: queued,
                    outcome,
                })
            }
            Err(err) => {
                self.record_diag(phase, Some(id), "handler_error", &err.to_string());
                self.reset(ResetReason::ProtocolError);
                Err(err)
            }
        }
    }

    /// Resolve a pending configuration-phase completion barrier against the
    /// active [`crate::task_order::ConfigurationTaskRunner`].
    ///
    /// Refuses if `runner` does not match the bound [`Loader`] instance or is
    /// no longer in `Configuring` (preventing configuration replies from being
    /// emitted after `Loader` commits `Play`). Any validation or barrier error
    /// fails closed on both the adapter host and `runner`, invoking
    /// [`ModAdapter::on_reset`] with [`ResetReason::BarrierFailed`].
    pub fn complete_configuration_barrier(
        &mut self,
        runner: &mut crate::task_order::ConfigurationTaskRunner,
        id: CompletionBarrierId,
        outcome: Result<Vec<(AdapterChannelHandle, Vec<u8>)>>,
    ) -> Result<Vec<Outbound>> {
        if self.phase != HostPhase::Configuration {
            return Err(Error::State("adapter not in Configuration phase"));
        }
        if id.host_instance_id != self.host_instance_id {
            return Err(Error::Missing(format!(
                "unknown completion barrier {}",
                id.seq
            )));
        }
        if runner.loader().instance_id() != self.loader_instance_id {
            let err = Error::State("configuration runner does not match bound Loader instance");
            self.record_diag(
                Phase::Configuration,
                None,
                "runner_loader_mismatch",
                &err.to_string(),
            );
            self.reset(ResetReason::BarrierFailed);
            return Err(err);
        }
        if runner.loader().state() != State::Configuring
            || runner.state() != crate::task_order::TaskRunnerState::Configuring
        {
            let err =
                Error::State("cannot complete configuration barrier after configuration ended");
            self.record_diag(
                Phase::Configuration,
                None,
                "barrier_after_configuration_ended",
                &err.to_string(),
            );
            self.reset(ResetReason::BarrierFailed);
            runner.poison_from_adapter();
            return Err(err);
        }
        if !self.pending_barriers.contains_key(&id) {
            return Err(Error::Missing(format!(
                "unknown completion barrier {}",
                id.seq
            )));
        }
        let res = self.complete_barrier_inner(Phase::Configuration, id, outcome);
        if res.is_err() {
            runner.poison_from_adapter();
        }
        res
    }

    /// Resolve a pending play-phase completion barrier.
    ///
    /// Any deferred outbound payloads are validated against `Phase::Play`,
    /// negotiated channels, direction, and body limits. A barrier error fails
    /// the adapter host closed and invokes [`ModAdapter::on_reset`] with
    /// [`ResetReason::BarrierFailed`].
    pub fn complete_play_barrier(
        &mut self,
        id: CompletionBarrierId,
        outcome: Result<Vec<(AdapterChannelHandle, Vec<u8>)>>,
    ) -> Result<Vec<Outbound>> {
        if self.phase != HostPhase::Play {
            return Err(Error::State("adapter not in Play phase"));
        }
        if id.host_instance_id != self.host_instance_id {
            return Err(Error::Missing(format!(
                "unknown completion barrier {}",
                id.seq
            )));
        }
        self.complete_barrier_inner(Phase::Play, id, outcome)
    }

    fn complete_barrier_inner(
        &mut self,
        expected_phase: Phase,
        id: CompletionBarrierId,
        outcome: Result<Vec<(AdapterChannelHandle, Vec<u8>)>>,
    ) -> Result<Vec<Outbound>> {
        let Some(pending) = self.pending_barriers.remove(&id) else {
            return Err(Error::Missing(format!(
                "unknown completion barrier {}",
                id.seq
            )));
        };
        if pending.phase != expected_phase {
            let err = Error::State("completion barrier phase mismatch");
            self.record_diag(
                pending.phase,
                Some(pending.channel),
                "barrier_phase_mismatch",
                &err.to_string(),
            );
            self.reset(ResetReason::BarrierFailed);
            return Err(err);
        }
        match outcome {
            Ok(deferred) => {
                if deferred.len() > MAX_REPLIES_PER_DELIVERY {
                    let err = Error::Limit("adapter replies per delivery");
                    self.record_diag(
                        pending.phase,
                        Some(pending.channel),
                        "barrier_reply_limit",
                        &err.to_string(),
                    );
                    self.reset(ResetReason::BarrierFailed);
                    return Err(err);
                }
                let mut out = Vec::with_capacity(deferred.len());
                for (handle, body) in deferred {
                    if handle.phase != pending.phase {
                        let err = Error::State("barrier reply phase mismatch");
                        self.record_diag(
                            pending.phase,
                            Some(pending.channel),
                            "barrier_phase_mismatch",
                            &err.to_string(),
                        );
                        self.reset(ResetReason::BarrierFailed);
                        return Err(err);
                    }
                    match validate_outbound(&self.entries, &self.negotiated, &handle, body) {
                        Ok(msg) => out.push(msg),
                        Err(err) => {
                            self.record_diag(
                                pending.phase,
                                Some(pending.channel),
                                "barrier_send_invalid",
                                &err.to_string(),
                            );
                            self.reset(ResetReason::BarrierFailed);
                            return Err(err);
                        }
                    }
                }
                Ok(out)
            }
            Err(err) => {
                self.record_diag(
                    pending.phase,
                    Some(pending.channel),
                    "barrier_failed",
                    &err.to_string(),
                );
                self.reset(ResetReason::BarrierFailed);
                Err(err)
            }
        }
    }

    /// Validate a mod-initiated serverbound configuration payload.
    /// Caller error does not poison the epoch (matching NeoForge `checkPacket`).
    pub fn send_configuration(
        &self,
        channel: &AdapterChannelHandle,
        body: Vec<u8>,
    ) -> Result<Outbound> {
        if self.phase != HostPhase::Configuration {
            return Err(Error::State("adapter not in Configuration phase"));
        }
        if channel.phase != Phase::Configuration {
            return Err(Error::State("expected Configuration channel handle"));
        }
        validate_outbound(&self.entries, &self.negotiated, channel, body)
    }

    /// Validate a mod-initiated serverbound play payload.
    /// Caller error does not poison the epoch (matching NeoForge `checkPacket`).
    pub fn send_play(&self, channel: &AdapterChannelHandle, body: Vec<u8>) -> Result<Outbound> {
        if self.phase != HostPhase::Play {
            return Err(Error::State("adapter not in Play phase"));
        }
        if channel.phase != Phase::Play {
            return Err(Error::State("expected Play channel handle"));
        }
        validate_outbound(&self.entries, &self.negotiated, channel, body)
    }

    /// Deterministically tear down the epoch, cancel all pending barriers, clear
    /// negotiated grants, and invoke [`ModAdapter::on_reset`] once.
    pub fn reset(&mut self, reason: ResetReason) {
        let diag_phase = match self.phase {
            HostPhase::Play => Phase::Play,
            HostPhase::Configuration | HostPhase::Closed => Phase::Configuration,
        };
        self.phase = HostPhase::Closed;
        self.negotiated.clear();
        self.pending_barriers.clear();
        if !self.reset_called {
            self.reset_called = true;
            self.adapter.on_reset(reason);
            self.record_diag(diag_phase, None, "epoch_reset", &format!("{reason:?}"));
        }
    }

    fn context(&self, phase: Phase) -> EpochContext {
        let negotiated_config = self
            .negotiated
            .iter()
            .filter(|(p, _)| *p == Phase::Configuration)
            .map(|(_, id)| id.clone())
            .collect();
        let negotiated_play = self
            .negotiated
            .iter()
            .filter(|(p, _)| *p == Phase::Play)
            .map(|(_, id)| id.clone())
            .collect();
        EpochContext {
            epoch: self.epoch,
            phase,
            pack_sha256: self.pack_sha256,
            negotiated_config,
            negotiated_play,
        }
    }

    fn record_diag(&mut self, phase: Phase, channel: Option<Id>, code: &'static str, detail: &str) {
        if self.diagnostics.len() >= MAX_DIAGNOSTICS {
            self.diagnostics.remove(0);
        }
        self.diagnostics.push(AdapterDiagnostic {
            epoch: self.epoch,
            phase,
            channel,
            code,
            detail: sanitize_detail(detail),
        });
    }
}
