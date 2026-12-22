// GOAL.md step 5, TESTS ONLY: offline check that the server copy's codec reads
// and writes exactly the bytes the Horizon copy (example_mod::encode) uses.
// Runs on a plain classpath; it does not bootstrap or start Minecraft.
import horizon.loopback.echo.Echo;
import io.netty.buffer.Unpooled;
import java.util.Arrays;
import java.util.HexFormat;
import net.minecraft.network.FriendlyByteBuf;

public final class CodecCheck {
    static byte[] encode(Echo echo) {
        FriendlyByteBuf buf = new FriendlyByteBuf(Unpooled.buffer());
        Echo.CODEC.encode(buf, echo);
        byte[] out = new byte[buf.readableBytes()];
        buf.readBytes(out);
        return out;
    }

    static Echo decode(byte[] body) {
        return Echo.CODEC.decode(new FriendlyByteBuf(Unpooled.wrappedBuffer(body)));
    }

    static void expect(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
        System.out.println("ok " + what);
    }

    public static void main(String[] args) {
        HexFormat hex = HexFormat.of();
        // example_mod::encode(1, "ping") and encode(2, "pong:ping") from the Rust side.
        byte[] ping = hex.parseHex("0170696e67");
        byte[] pong = hex.parseHex("02706f6e673a70696e67");
        expect(Arrays.equals(encode(new Echo(1, "ping")), ping), "server ping bytes == Horizon encode(1, ping)");
        expect(decode(pong).equals(new Echo(2, "pong:ping")), "Horizon reply bytes decode to (2, pong:ping)");
        expect(Echo.TYPE.id().toString().equals("example_mod:echo"), "channel id example_mod:echo");
        for (byte[] bad : new byte[][] {new byte[0], hex.parseHex("80"), new byte[257]}) {
            boolean refused = false;
            try { decode(bad); } catch (IllegalArgumentException e) { refused = true; }
            expect(refused, "refuses body " + (bad.length > 8 ? bad.length + " bytes" : hex.formatHex(bad)));
        }
        System.out.println("PASS: example_mod:echo server codec matches the Horizon copy (offline; no server started)");
    }
}
