# Executed Java/Rust split reference — `neoforge:split`

Baseline: **Minecraft 1.21.1 / protocol 767 / NeoForge 21.1.248 only**.
Recorded run: 2026-12-11, Linux x86_64, Java 21 (Azul Zulu 21.0.13.1+2), Rust 1.100.1.

This implements `GOAL.md` Step 13 (`java-split`): genuine source-extracted
upstream NeoForge 21.1.248 split codec and splitter/reassembler execution
against the actual official MC 1.21.1 classfiles and metadata-pinned libraries,
compared bidirectionally against Rust's `src/split.rs` (`Part`, `Reassembler`,
`OutboundSplitter`).

**Still cannot join.** No finish latch, handler, controller, default opt-out,
or Horizon engine patch is changed. No live Minecraft server is started.

## Files and ownership

- `tests/reference/prepare_split.py`: verifies pinned external inputs, extracts
  and mechanically name-adapts the three `provenance/split.json` NeoForge
  sources, and compiles them with Java 21 against official MC 1.21.1.
- `tests/reference/SplitReference.java`: test-only line driver; delegates wire
  encoding/decoding, threshold computation, splitting, and reassembly to the
  extracted upstream classes.
- `tests/reference/differential_split.py`: bounded bidirectional differential
  suite, literal anchors, malformed/truncation sweep, classified policy
  divergences, boundary refusals, and smoke corpus.
- `tests/reference/split-results.json`: machine-readable actual release-run
  evidence and hashes.
- `tests/reference/split-validation.txt`: human-readable execution transcript.
- `src/bin/split-reference.rs`: autodiscovered dependency-free Rust test driver.

The existing `java-query` reference files (`prepare.py`, `CodecReference.java`,
`differential.py`, `results.json`, `validation.txt`, `src/bin/codec-reference.rs`)
are left untouched.

## Exact input verification

Preparation downloads only into a caller-selected directory **outside the
repository** and verifies:

- NeoForge `21.1.248` sources archive SHA-256
  `b4b912457549ff586873ce78b39b08af96f11a0e3a54c6b77576c6a25907083f` and
  publisher `.sha256`.
- All three source digests in `provenance/split.json`:
  - `SplitPacketPayload.java`: `3503fc94bce80767f57b9dcd07418692dd2390d57f3e9e3a10936c2e2780d44a`
  - `GenericPacketSplitter.java`: `550a1c005c992c60a4de3924bbfd8dea691c2e8469462cad4a1dc882599ea732`
  - `NeoForgeStreamCodecs.java`: `a2de86a00f85a3be554b759c72716afdcbda5bfdd6f539b5fa81f846be46c616`
- Official 1.21.1 `version.json` SHA-256
  `c777c905e70200bf7320364d9478b6c069c5599c348cbb22498b9d79e7f2faab` (also
  accepting the historical `prepare.py` cache digest
  `bb0a1413744530df54451e4f973bac81b1e27477999e79cfe7e66aaf6d4db6e6`).
- Official 1.21.1 server bundle SHA-1 `59353fb40c36d304f2035d51e7d6e6baa98dc05c`
  and official mappings SHA-1 `03f8985492bda0afc0898465341eb0acef35f570`.
- Extracted server runtime SHA-256
  `c301de10f575027d13eac18c7f34409d60648cf56a35d566aa1f530ff617840a`, with all
  6,148 `.class` entries verified unchanged in the unsigned local copy.
- Headless library artifact SHA-1 values from official metadata.

## Source audit and mechanical adaptations

Retained directly from the verified NeoForge 21.1.248 sources:

1. `NeoForgeStreamCodecs.UNBOUNDED_BYTE_ARRAY`: exact `StreamCodec` calling
   `FriendlyByteBuf.readByteArray()` / `writeByteArray(byte[])`.
2. `SplitPacketPayload`: exact record, `TYPE` (`neoforge:split`),
   `STREAM_CODEC`, and `type()`.
3. `GenericPacketSplitter`: exact `SizeLimits`, `compressedSizeLimits`
   (`CompressionDecoder.MAXIMUM_COMPRESSED_LENGTH`), `uncompressedSizeLimits`
   (`CompressionDecoder.MAXIMUM_UNCOMPRESSED_LENGTH`), `STATE_FIRST`,
   `STATE_LAST`, `determineMaxPayloadSize`, splitting loop, `receivedPacket`
   reassembly state machine, and `PacketFlow` dispatch.

`createPacket` returns `SplitPacketPayload` directly after switching on
`PacketFlow` (`zh`) rather than constructing `ClientboundCustomPayloadPacket`
(`zn`), whose `<clinit>` requires full Minecraft registry bootstrap. Every
mechanical symbol mapping is checked against `server_mappings.txt` during
preparation.

## Reproduce

From the checkout root, with `JAVA_HOME` pointing to a Java 21 JDK and
`SCRATCH` outside the repository:

```sh
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/split-reference.XXXXXX")"
export CARGO_TARGET_DIR="$SCRATCH/rust-target"
python3 tests/reference/prepare_split.py --scratch "$SCRATCH" --java-home "$JAVA_HOME"
cargo test --offline --locked --release --bin split-reference
cargo build --offline --locked --release --bin split-reference
python3 tests/reference/differential_split.py \
  --scratch "$SCRATCH" --java-home "$JAVA_HOME" \
  --rust-bin "$CARGO_TARGET_DIR/release/split-reference" \
  --report "$SCRATCH/split-results.json"
```

## Assertions and classified policy differences

The recorded release run passed:

- **8** upstream `CompressionDecoder` (`2,097,152` compressed / `8,388,608`
  uncompressed) and `determineMaxPayloadSize(limit) == limit - 26` checks.
- **95** `SplitPacketPayload.STREAM_CODEC` single-part round-trips across all
  three markers, VarInt boundaries (127/128, 16,383/16,384, 32,763, 1,048,576),
  and seeded binary payloads.
- **2** independent literal wire anchors in both Java and Rust encoders.
- **84** Rust `OutboundSplitter` → Java `GenericPacketSplitter` cases (58
  multi-part reassemblies across both flows, both Configuration and Play,
  multi-byte packet IDs crossing part boundaries, 256-part max, and 2 MiB + 1
  byte at `MAXIMUM_COMPRESSED_LENGTH`).
- **38** Java `GenericPacketSplitter` → Rust `Reassembler` cases (26 multi-part
  reassemblies including exact 1 MiB parts, with 24 exact part-for-part wire
  matches where directional caps do not tighten below `limit - 26`).
- Consecutive back-to-back split reassembly in both Java and Rust.
- **283** shared malformed/truncation cases rejected by both (including every
  proper byte prefix of 1-byte and 2-byte VarInt split bodies, empty array,
  bad VarInts, and trailing bytes).
- **14** explicitly classified upstream-accepts/Rust-rejects and allocator
  divergences: marker-only 1-byte parts, unknown marker bytes, duplicate
  `STATE_FIRST` restart vs. terminal poisoning, orphan middle/last, oversized
  parts (`> 1 MiB` and Java's 2 MiB-threshold part), `> 256` parts, `> 8 MiB`
  aggregate, and upstream `Unpooled.buffer()` backing-array zero-padding on
  non-power-of-two packet sizes.
- **13** Rust `OutboundSplitter` threshold/protocol/limit/packet-ID refusals.
- **256** bounded deterministic smoke inputs (every Rust acceptance agrees).
## Text envelope

Both `SplitReference.java` and `src/bin/split-reference.rs` speak a line-oriented,
tab-separated protocol over stdin/stdout for trusted local differential testing
(never network-exposed). Every response line begins with `REF\tOK\t<result>` or
`REF\tERR\t<classification>`.

- `limits\t<packet_limit>` (Java only): returns `<max_payload>\t<max_compressed>\t<max_uncompressed>` from `GenericPacketSplitter.determineMaxPayloadSize` and `CompressionDecoder`.
- `part_encode\t<marker>\t<content_hex>` (Java only): encodes `SplitPacketPayload.STREAM_CODEC` for `[marker] || content` (or raw `content` when `marker < 0`), returning hex wire bytes.
- `part_decode\t<body_hex>` (Java & Rust): decodes one `neoforge:split` part body (with full-buffer consumption), returning `<marker_decimal>:<content_hex>`.
- `split\t<flow>\t<protocol>\t<packet_limit>\t<original_hex>` (Java & Rust; Java also supports `split_heap` using `Unpooled.buffer()`): returns `U\t<original_hex>` if unsplit or `S\t<part0_hex>;<part1_hex>;...` if split.
- `reassemble\t<part0_hex>;<part1_hex>;...` (Java & Rust): feeds each split part in sequence and returns `<pending_0_or_1>\t<completed0_hex>;...`.
