//! The plug (GOAL.md step 4): the small public API a later Horizon mod uses to
//! exchange ITS OWN play-phase messages with the NeoForge copy of the same mod
//! that already runs on a 21.1.248 server. No server-side helper is involved:
//! the channel is offered in the ordinary NeoForge modded-network query, the
//! server's own `NetworkComponentNegotiator` selects it, and afterwards each
//! payload body travels in a vanilla play `custom_payload` packet under the
//! channel id, exactly as NeoForge's `PayloadRegistrar.play*` registrations do.
//!
//! A mod does three things:
//!
//! 1. [`Plug::register`] one [`Channel`] (id, version, direction, optional,
//!    body bound) and, for a clientbound or bidirectional channel, its
//!    [`ChannelHandler`]. It gets a [`ChannelHandle`] back.
//! 2. The host builds its loader with [`Plug::registrations`], so the channel
//!    is offered to the server. This grants nothing by itself.
//! 3. After configuration finished INTO PLAY, the host calls
//!    [`Plug::activate`]. From then on [`ActivePlug::receive`] delivers each
//!    clientbound body on a negotiated plug channel to that channel's handler,
//!    and [`ActivePlug::send`] (or [`Outbox::send`] inside a handler) turns a
//!    mod's body into a validated serverbound payload.
//!
//! What this is NOT:
//!
//! - Not a way into play. [`Plug::activate`] refuses unless the loader is in
//!   [`State::Play`], which today only the separately compiled test-profile
//!   finish produces (`test-profile` feature, GOAL.md step 3). Both production
//!   finish refusals are unchanged, so in a production build no plug channel
//!   can ever be activated, sent on or delivered.
//! - Not passthrough. A body is delivered only on a channel that THIS mod
//!   registered AND the server's setup selected for play in THIS epoch. A
//!   channel the plug does not know is reported as [`Routed::NotPlug`] and left
//!   to the host's ordinary routing; it is never handed to a plug handler.
//!   A registered channel the server did not select fails closed (NeoForge's
//!   client disconnects with "No Channel for ..." in the same situation).
//! - Not configuration-phase channels, ad-hoc (`minecraft:register`-only) or
//!   common (`c:register`-only) channels, or `neoforge:split` for bodies over
//!   the bound. Those are deliberately out of scope for this minimal plug.
//! - Not game semantics: the handler gets the raw body (the bytes NeoForge's
//!   payload `StreamCodec` writes after the channel id); decoding it is the
//!   mod's job. Handlers run synchronously on the host's network thread and
//!   must do bounded work only.
use crate::{
    codec::{Id, Phase, MAX_BODY, MAX_CHANNELS, MAX_STRING},
    loader::Loader,
    negotiation::{Direction, Registration, State},
    session::Outbound,
    Error, Result,
};
use std::collections::{BTreeMap, BTreeSet};

/// Largest body a plug channel may declare, in either direction. This is the
/// vanilla serverbound custom-payload limit (32767) and the crate's
/// [`MAX_BODY`]; larger bodies would need `neoforge:split`, which the plug
/// does not offer.
pub const MAX_PLUG_BODY: usize = MAX_BODY;
/// Most plug channels one connection may register.
pub const MAX_PLUG_CHANNELS: usize = 64;
/// Most serverbound bodies one handler call may queue.
pub const MAX_REPLIES_PER_DELIVERY: usize = 16;

/// One play-phase channel a mod owns. `direction` is relative to the server,
/// like NeoForge's `PacketFlow` on a registration (`None` flow = both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub id: Id,
    /// Compared exactly with the server registration's version.
    pub version: String,
    pub direction: Direction,
    /// Optional: a server without the mod drops the channel and the
    /// connection still proceeds; the channel is then simply inactive.
    /// Required: a server without it fails the modded negotiation.
    pub optional: bool,
    /// Bound on every body on this channel, at most [`MAX_PLUG_BODY`].
    pub max_body: usize,
}

/// A mod's receiver for one clientbound or bidirectional channel.
pub trait ChannelHandler: Send {
    /// One whole clientbound body on `channel`. Anything queued on `outbox`
    /// is sent after this returns Ok, in order. An Err fails the plug epoch;
    /// the host must disconnect.
    fn receive(
        &mut self,
        channel: &ChannelHandle,
        body: &[u8],
        outbox: &mut Outbox<'_>,
    ) -> Result<()>;
}

/// Proof that this plug registered a channel. Cheap to clone; only
/// [`Plug::register`] creates one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChannelHandle(Id);
impl ChannelHandle {
    pub fn id(&self) -> &Id {
        &self.0
    }
}

struct Entry {
    channel: Channel,
    handler: Option<Box<dyn ChannelHandler>>,
}

/// A mod's channel registrations for ONE connection epoch. Build a fresh one
/// per connection (and per reconfiguration), with fresh handler state.
#[derive(Default)]
pub struct Plug {
    entries: BTreeMap<Id, Entry>,
}

/// Namespaces a mod may not register under: the game, the loader, the common
/// networking protocol and Horizon's own engine channels.
const RESERVED_NAMESPACES: &[&str] = &["minecraft", "neoforge", "c", "horizon"];

fn refuse_outside_play(_: &[u8]) -> Result<()> {
    // Configuration-phase dispatch never looks up a play key; if it ever did,
    // refuse rather than accept a body the plug did not deliver.
    Err(Error::State("plug channels carry play payloads only"))
}

impl Plug {
    pub fn new() -> Self {
        Self::default()
    }
    /// Register one play channel. A clientbound or bidirectional channel needs
    /// a handler; a serverbound-only channel must not have one.
    pub fn register(
        &mut self,
        channel: Channel,
        handler: Option<Box<dyn ChannelHandler>>,
    ) -> Result<ChannelHandle> {
        let (namespace, _) = channel
            .id
            .as_str()
            .split_once(':')
            .ok_or(Error::Invalid("plug channel id"))?;
        if RESERVED_NAMESPACES.contains(&namespace) {
            return Err(Error::Invalid("reserved plug channel namespace"));
        }
        if channel.version.is_empty()
            || channel.version.len() > MAX_STRING
            || channel.version.trim() != channel.version
        {
            // NeoForge strips registration versions; an unstripped one could
            // never match the server's.
            return Err(Error::Invalid("plug channel version"));
        }
        if channel.max_body == 0 || channel.max_body > MAX_PLUG_BODY {
            return Err(Error::Limit("plug channel body"));
        }
        let receives = channel.direction != Direction::Serverbound;
        if receives != handler.is_some() {
            return Err(Error::Invalid(
                "plug direction requires exact handler coverage",
            ));
        }
        if self.entries.len() >= MAX_PLUG_CHANNELS.min(MAX_CHANNELS) {
            return Err(Error::Limit("plug channels"));
        }
        if self.entries.contains_key(&channel.id) {
            return Err(Error::Duplicate(channel.id.to_string()));
        }
        let handle = ChannelHandle(channel.id.clone());
        self.entries
            .insert(channel.id.clone(), Entry { channel, handler });
        Ok(handle)
    }
    /// Whether `channel` is one of this plug's registrations (negotiated or not).
    pub fn owns(&self, channel: &str) -> bool {
        Id::parse(channel).is_ok_and(|id| self.entries.contains_key(&id))
    }
    /// The play-phase registrations to pass to the loader constructor, so the
    /// modded query offers them. Offering grants nothing; only the server's
    /// setup does, and only [`Plug::activate`] acts on it.
    pub fn registrations(&self) -> Vec<Registration> {
        self.entries
            .values()
            .map(|entry| {
                let c = &entry.channel;
                Registration {
                    phase: Phase::Play,
                    id: c.id.clone(),
                    version: c.version.clone(),
                    direction: c.direction,
                    optional: c.optional,
                    max_body: c.max_body,
                    receive: (c.direction != Direction::Serverbound)
                        .then_some(refuse_outside_play as fn(&[u8]) -> Result<()>),
                    validate_send: (c.direction != Direction::Clientbound)
                        .then_some(refuse_outside_play as fn(&[u8]) -> Result<()>),
                }
            })
            .collect()
    }
    /// Bind the registrations to what the server selected for play in this
    /// epoch. Refuses unless `loader` finished configuration into
    /// [`State::Play`] (only the test-profile finish can, today). A required
    /// channel must have been selected; an optional one the server did not
    /// select stays registered but inactive.
    pub fn activate(self, loader: &Loader) -> Result<ActivePlug> {
        if loader.state() != State::Play {
            return Err(Error::State(
                "plug activation requires a finished play epoch",
            ));
        }
        let mut negotiated = BTreeSet::new();
        for (id, entry) in &self.entries {
            if loader.accepted().contains(&(Phase::Play, id.clone())) {
                negotiated.insert(id.clone());
            } else if !entry.channel.optional {
                return Err(Error::Missing(format!("required plug channel {id}")));
            }
        }
        Ok(ActivePlug {
            entries: self.entries,
            negotiated,
            failed: false,
        })
    }
}

/// What [`ActivePlug::receive`] did with one clientbound payload.
#[derive(Debug, PartialEq, Eq)]
pub enum Routed {
    /// Not a channel this plug registered: the host's own routing applies.
    /// Nothing was delivered.
    NotPlug,
    /// Delivered to the registered handler; these validated serverbound
    /// payloads (possibly none) must now be sent, in order.
    Delivered(Vec<Outbound>),
}

/// Serverbound bodies a handler queues while it runs.
pub struct Outbox<'a> {
    entries: &'a BTreeMap<Id, Entry>,
    negotiated: &'a BTreeSet<Id>,
    queued: Vec<Outbound>,
}
impl Outbox<'_> {
    /// Queue `body` on a negotiated serverbound or bidirectional plug channel.
    pub fn send(&mut self, channel: &ChannelHandle, body: Vec<u8>) -> Result<()> {
        if self.queued.len() >= MAX_REPLIES_PER_DELIVERY {
            return Err(Error::Limit("plug replies"));
        }
        let out = outbound(self.entries, self.negotiated, channel, body)?;
        self.queued.push(out);
        Ok(())
    }
}

fn outbound(
    entries: &BTreeMap<Id, Entry>,
    negotiated: &BTreeSet<Id>,
    channel: &ChannelHandle,
    body: Vec<u8>,
) -> Result<Outbound> {
    let entry = entries
        .get(&channel.0)
        .ok_or_else(|| Error::Missing(format!("unregistered plug channel {}", channel.0)))?;
    if !negotiated.contains(&channel.0) {
        // NeoForge's own client throws in checkPacket here; the server would
        // disconnect with "No Channel for ...".
        return Err(Error::UnsupportedTask(format!(
            "plug channel {} not negotiated",
            channel.0
        )));
    }
    if entry.channel.direction == Direction::Clientbound {
        return Err(Error::Invalid("plug channel is clientbound only"));
    }
    if body.len() > entry.channel.max_body {
        return Err(Error::Limit("plug channel body"));
    }
    Ok(Outbound {
        channel: channel.0.clone(),
        body,
    })
}

/// A plug bound to one play epoch's negotiated set. Every error is terminal
/// for the epoch: the host must disconnect, and nothing more is delivered.
pub struct ActivePlug {
    entries: BTreeMap<Id, Entry>,
    negotiated: BTreeSet<Id>,
    failed: bool,
}
impl ActivePlug {
    /// Whether the server selected `channel` for play in this epoch.
    pub fn negotiated(&self, channel: &ChannelHandle) -> bool {
        !self.failed && self.negotiated.contains(&channel.0)
    }
    /// Whether `channel` is one of this plug's registrations (negotiated or not).
    pub fn owns(&self, channel: &str) -> bool {
        Id::parse(channel).is_ok_and(|id| self.entries.contains_key(&id))
    }
    /// One clientbound play payload body (no packet id, no channel prefix).
    pub fn receive(&mut self, channel: &str, body: &[u8]) -> Result<Routed> {
        if self.failed {
            return Err(Error::State("plug epoch failed"));
        }
        let Ok(id) = Id::parse(channel) else {
            return Ok(Routed::NotPlug);
        };
        if !self.entries.contains_key(&id) {
            return Ok(Routed::NotPlug);
        }
        self.failed = true;
        let result = self.deliver(id, body);
        if result.is_ok() {
            self.failed = false;
        }
        result
    }
    fn deliver(&mut self, id: Id, body: &[u8]) -> Result<Routed> {
        if !self.negotiated.contains(&id) {
            return Err(Error::UnsupportedTask(format!(
                "plug channel {id} not negotiated"
            )));
        }
        let entry = self.entries.get_mut(&id).expect("checked registration");
        if body.len() > entry.channel.max_body {
            return Err(Error::Limit("plug channel body"));
        }
        let handle = ChannelHandle(id);
        let mut handler = entry
            .handler
            .take()
            .ok_or(Error::Invalid("plug channel is serverbound only"))?;
        let mut outbox = Outbox {
            entries: &self.entries,
            negotiated: &self.negotiated,
            queued: Vec::new(),
        };
        let result = handler.receive(&handle, body, &mut outbox);
        let queued = outbox.queued;
        self.entries
            .get_mut(&handle.0)
            .expect("checked registration")
            .handler = Some(handler);
        result.map(|()| Routed::Delivered(queued))
    }
    /// A mod-initiated serverbound payload on a negotiated plug channel. A
    /// refusal sends nothing and, like NeoForge's client-side `checkPacket`,
    /// is the caller's error: it does not fail the epoch.
    pub fn send(&self, channel: &ChannelHandle, body: Vec<u8>) -> Result<Outbound> {
        if self.failed {
            return Err(Error::State("plug epoch failed"));
        }
        outbound(&self.entries, &self.negotiated, channel, body)
    }
    /// Terminal: drop every grant. Reconfiguration needs a fresh [`Plug`].
    pub fn fail(&mut self) {
        self.failed = true;
        self.negotiated.clear();
    }
}
