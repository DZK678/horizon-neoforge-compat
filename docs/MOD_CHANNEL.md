# The plug and its proof pair — GOAL.md steps 4 and 5 (scripted peers; no points)

A later Horizon mod registers one play channel through
`horizon_neoforge_compat::plug`, and exchanges that channel's payloads with
the NeoForge copy of the same mod on a 21.1.248 server. No server-side
helper is involved. The channel goes through NeoForge's normal modded
negotiation. **Both production finish refusals are unchanged. 32/100.
CANNOT JOIN.**

## The API (`src/plug.rs`, public, dependency-free)

| Call | What it does |
|---|---|
| `Plug::register(Channel, Option<Box<dyn ChannelHandler>>) -> ChannelHandle` | Registers one play channel: id (not `minecraft:`/`neoforge:`/`c:`/`horizon:`), exact version, direction relative to the server, optional, and a body bound of at most 32767. Clientbound and bidirectional channels need a handler; serverbound-only channels must not have one. |
| `Plug::registrations()` | Play-phase `Registration`s for the loader constructor, so the modded query offers the channel. Offering grants nothing. |
| `Plug::activate(&Loader) -> ActivePlug` | Binds the registrations to the server-selected play set. Refused unless the loader is in `State::Play`, which only the test-profile finish produces. A required channel must have been selected. |
| `ActivePlug::receive(channel, body) -> Routed` | Delivers a body only on a channel that is both registered and negotiated: `Routed::Delivered(replies)`. For any other channel it returns `Routed::NotPlug` and delivers nothing. A registered channel the server did not select fails the epoch, like NeoForge's client "No Channel for …". |
| `ActivePlug::send` / `Outbox::send` (inside a handler) | Validated serverbound payloads. Each send checks negotiation, direction and the body bound. A refused send sends nothing. Like NeoForge's client `checkPacket`, it does not end the epoch. |

Wire: the body is the bytes after the channel id in a vanilla play
`custom_payload` packet, which is what a NeoForge `PayloadRegistrar.play*`
payload codec writes. Decoding the body is the mod's job.

## Delivery vs passthrough

Without a plug, a play payload on a mod channel reaches the game as the
generic `Event::Packet(CustomPayload)`. That is framing only: no handler
runs and nothing answers. With the plug, a payload on a registered channel
goes to that mod's handler, and its replies go out as serverbound play
payloads. That payload never becomes a passthrough event. Both cases run on
the same scripted peer and are asserted separately
(`without_the_plug_the_same_payload_is_only_passthrough_framing`).

## Engine wiring (unit-test builds only)

- `early_configuration::PlugRoute`, `Profile::with_plug_route` and
  `Bridge::play_committed` are all `cfg(test)`.
- The play loop consults the route before Horizon's generic application
  routing. This is a single `#[cfg(test)]` match arm, placed after the brand
  and far-terrain arms.
- `Endpoint::finish` calls `play_committed` only in the test-only-play
  branch, after the bridge's own finish succeeded. A latched finish never
  activates a plug.
- The companion types `TestPlugFactory`, `TestPlugRoute` and `example_mod`
  are `cfg(test)`. Each new epoch, including a reconfiguration, clears the
  previous activation.
- `check.py` pins each of these sites.
- In a shipped build, the latch `modded_play_boundary_not_implemented` is
  still the only finish outcome, so the plug can never activate there.

## The throwaway pair

- **Core (`tests/mod_channel.rs`, 9 tests).** A made-up `example_mod`
  (one bidirectional channel, `example_mod:echo`) against a scripted stock
  server running the NeoForge copy of that mod. The server's negotiation is
  transcribed from `NetworkComponentNegotiator.negotiate` (pinned sources
  b4b91245…). The tests cover:
  - the exchange in both directions;
  - other channels never being delivered;
  - a server without the mod;
  - required and version-mismatch negotiation failures;
  - production and pre-finish refusal;
  - registration validation;
  - fail-closed body, direction and handler errors.
- **Engine (`test_only_play` in `ordered_owner_tests.rs`, 3 tests).** The
  same mod (in the companion) against a scripted TCP peer, through the actual
  `run` entry point and play loop:
  - the echo is delivered, and the reply reaches the peer as a serverbound
    play custom payload;
  - another mod's payload stays passthrough;
  - the no-plug run shows framing only;
  - a server without the mod that sends on its channel anyway ends the
    connection, and nothing is delivered.
- **Companion contract (`bridge_contract_tests.rs`, 3 tests).**
  - activation only after the test finish and engine commit;
  - refusal of a channel the server did not select;
  - no activation under the latch, or with any stock task missing.

## Limits

- Scripted peers only. There has been no isolated 21.1.248 server run.
  GOAL.md allows one, with an empty world and the EULA accepted only in that
  server's own directory, but it needs a separate decision (see the hand-off).
- Play-phase only. The plug does not handle configuration-phase mod
  channels, ad-hoc channels (only in `minecraft:register`), `c:register`-only
  channels, or bodies over 32767 (which need `neoforge:split`).
- Stricter than NeoForge in one case. A NeoForge client would accept a
  payload on a channel it registered optionally but never negotiated (ad
  hoc). The plug refuses it.
- Handlers run on the network thread. A plug payload inside a bundle is
  handled when it is read, not deferred to the end of the bundle.
- The engine route is test-only. Before step 7 lifts the refusal, the arm
  must become a production route, with the same ordering.
