// GOAL.md step 5, TESTS ONLY. See EchoMod.
package horizon.loopback.echo;

import java.nio.charset.StandardCharsets;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.ResourceLocation;

/** Made-up body, identical to the Horizon copy: one counter byte (< 0x80), then UTF-8 text. */
public record Echo(int counter, String text) implements CustomPacketPayload {
    public static final Type<Echo> TYPE =
            new Type<>(ResourceLocation.fromNamespaceAndPath("example_mod", "echo"));
    public static final int MAX_BODY = 256;
    public static final StreamCodec<FriendlyByteBuf, Echo> CODEC = StreamCodec.of(Echo::write, Echo::read);

    static void write(FriendlyByteBuf buf, Echo echo) {
        byte[] text = echo.text.getBytes(StandardCharsets.UTF_8);
        if (echo.counter < 0 || echo.counter >= 0x80 || text.length + 1 > MAX_BODY) {
            throw new IllegalArgumentException("example_mod:echo body out of range");
        }
        buf.writeByte(echo.counter);
        buf.writeBytes(text);
    }

    static Echo read(FriendlyByteBuf buf) {
        int length = buf.readableBytes();
        if (length < 1 || length > MAX_BODY) {
            throw new IllegalArgumentException("example_mod:echo body length " + length);
        }
        int counter = buf.readUnsignedByte();
        if (counter >= 0x80) {
            throw new IllegalArgumentException("example_mod:echo counter " + counter);
        }
        byte[] text = new byte[length - 1];
        buf.readBytes(text);
        return new Echo(counter, new String(text, StandardCharsets.UTF_8));
    }

    @Override
    public Type<? extends CustomPacketPayload> type() {
        return TYPE;
    }
}
