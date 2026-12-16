/* Test driver only. Wire operations and split/reassembly logic are delegated
 * to extracted upstream NeoForge 21.1.248 classes and official MC 1.21.1 classes.
 * Default package is necessary to access Mojang's obfuscated default-package classes.
 * This file contains no Minecraft or NeoForge implementation code.
 */
import io.netty.buffer.Unpooled;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

public final class SplitReference {
    private static final HexFormat HEX = HexFormat.of();
    private static final int MAX_LINE_LEN = 24_000_000;

    private static zh parseFlow(String value) {
        return switch (value) {
            case "serverbound" -> zh.a;
            case "clientbound" -> zh.b;
            default -> throw new IllegalArgumentException("flow");
        };
    }

    private static String encodePayload(SplitPacketPayload payload) {
        vw buffer = new vw(Unpooled.buffer());
        try {
            SplitPacketPayload.STREAM_CODEC.encode(buffer, payload);
            byte[] bytes = new byte[buffer.readableBytes()];
            buffer.readBytes(bytes);
            return HEX.formatHex(bytes);
        } finally {
            buffer.release();
        }
    }

    private static SplitPacketPayload decodePayload(String bodyHex) {
        vw buffer = new vw(Unpooled.wrappedBuffer(HEX.parseHex(bodyHex)));
        try {
            SplitPacketPayload value = SplitPacketPayload.STREAM_CODEC.decode(buffer);
            // Framing policy, not a property of StreamCodec.decode itself.
            if (buffer.isReadable()) {
                throw new IllegalArgumentException("trailing bytes (local wrapper)");
            }
            return value;
        } finally {
            buffer.release();
        }
    }

    private static SplitPacketPayload verifySplitPayload(SplitPacketPayload split) {
        if (!split.a().a().toString().equals("neoforge:split")) {
            throw new IllegalStateException("unexpected payload channel: " + split.a().a());
        }
        return split;
    }

    private static String request(String line) {
        String[] req = line.split("\t", -1);
        if (req.length < 2) {
            throw new IllegalArgumentException("request");
        }
        switch (req[0]) {
            case "limits": {
                if (req.length != 2) {
                    throw new IllegalArgumentException("limits");
                }
                int limit = Integer.parseInt(req[1]);
                int maxPayload = GenericPacketSplitterCore.determineMaxPayloadSize(limit);
                return maxPayload + "\t" + vr.a + "\t" + vr.b;
            }
            case "part_encode": {
                if (req.length != 3) {
                    throw new IllegalArgumentException("part_encode");
                }
                int marker = Integer.parseInt(req[1]);
                byte[] content = HEX.parseHex(req[2]);
                byte[] combined;
                if (marker < 0) {
                    combined = content;
                } else {
                    combined = new byte[content.length + 1];
                    combined[0] = (byte) marker;
                    System.arraycopy(content, 0, combined, 1, content.length);
                }
                return encodePayload(new SplitPacketPayload(combined));
            }
            case "part_decode": {
                if (req.length != 2) {
                    throw new IllegalArgumentException("part_decode");
                }
                SplitPacketPayload value = decodePayload(req[1]);
                byte[] raw = value.payload();
                // Mirrors GenericPacketSplitter.receivedPacket reading payload()[0]
                int marker = raw[0] & 0xff;
                byte[] content = Arrays.copyOfRange(raw, 1, raw.length);
                return marker + ":" + HEX.formatHex(content);
            }
            case "split":
            case "split_heap": {
                if (req.length != 5) {
                    throw new IllegalArgumentException("split");
                }
                zh flow = parseFlow(req[1]);
                int packetLimit = Integer.parseInt(req[3]);
                byte[] original = HEX.parseHex(req[4]);
                boolean useUnpooledHeap = req[0].equals("split_heap");
                List<SplitPacketPayload> packets = GenericPacketSplitterCore.encodeBytes(flow, packetLimit, original, useUnpooledHeap);
                if (packets == null) {
                    return "U\t" + req[4];
                }
                List<String> encoded = new ArrayList<>(packets.size());
                for (SplitPacketPayload packet : packets) {
                    SplitPacketPayload split = verifySplitPayload(packet);
                    encoded.add(encodePayload(split));
                }
                return "S\t" + String.join(";", encoded);
            }
            case "reassemble": {
                if (req.length != 2 || req[1].isEmpty()) {
                    throw new IllegalArgumentException("reassemble");
                }
                GenericPacketSplitterCore splitter = new GenericPacketSplitterCore();
                List<String> completed = new ArrayList<>();
                for (String partHex : req[1].split(";", -1)) {
                    SplitPacketPayload payload = decodePayload(partHex);
                    byte[] full = splitter.receivedPacket(payload);
                    if (full != null) {
                        completed.add(HEX.formatHex(full));
                    }
                }
                return (splitter.isPending() ? "1" : "0") + "\t" + String.join(";", completed);
            }
            default:
                throw new IllegalArgumentException("action");
        }
    }

    public static void main(String[] args) throws Exception {
        if (Runtime.version().feature() != 21) {
            throw new IllegalStateException("Java 21 required");
        }
        BufferedReader input = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        for (String line; (line = input.readLine()) != null;) {
            try {
                if (line.length() > MAX_LINE_LEN) {
                    throw new IllegalArgumentException("request size");
                }
                System.out.println("REF\tOK\t" + request(line));
            } catch (RuntimeException | LinkageError error) {
                if (System.getenv("REFERENCE_DEBUG") != null) {
                    error.printStackTrace(System.err);
                }
                System.out.println("REF\tERR\t" + error.getClass().getName());
            }
        }
    }
}
