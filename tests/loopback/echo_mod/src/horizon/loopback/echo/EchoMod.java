// GOAL.md step 5, TESTS ONLY. The NeoForge 21.1.248 server copy of the made-up
// `example_mod` whose Horizon copy lives in integration/compat_bridge.rs
// (cfg(test)). It exists only to prove the plug on an isolated loopback test
// server. It is not shipped, is not a helper for real servers, and must never
// be put on a server people play on.
package horizon.loopback.echo;

import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.PacketFlow;
import net.minecraft.server.level.ServerPlayer;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.fml.common.Mod;
import net.neoforged.neoforge.common.NeoForge;
import net.neoforged.neoforge.event.entity.player.PlayerEvent;
import net.neoforged.neoforge.network.PacketDistributor;
import net.neoforged.neoforge.network.event.RegisterPayloadHandlersEvent;
import net.neoforged.neoforge.network.handling.IPayloadContext;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

@Mod(EchoMod.MOD_ID)
public final class EchoMod {
    public static final String MOD_ID = "example_mod";
    /** The line the operator greps for in the server log. */
    public static final String PROOF = "HORIZON_LOOPBACK_ECHO";
    /** Disconnect reason the Horizon-side runner asserts. */
    public static final String OK_REASON = "horizon loopback echo ok";
    private static final Logger LOG = LoggerFactory.getLogger(MOD_ID);

    public EchoMod(IEventBus modBus) {
        modBus.addListener(EchoMod::register);
        NeoForge.EVENT_BUS.addListener(EchoMod::onLogin);
    }

    /** Same shape as the Horizon copy: play, bidirectional, version "1", optional. */
    static void register(RegisterPayloadHandlersEvent event) {
        event.registrar("1").optional().playBidirectional(Echo.TYPE, Echo.CODEC, EchoMod::handle);
    }

    static void onLogin(PlayerEvent.PlayerLoggedInEvent event) {
        if (!(event.getEntity() instanceof ServerPlayer player)) {
            return;
        }
        if (!player.connection.hasChannel(Echo.TYPE)) {
            LOG.info("{} client-lacks-channel player={}", PROOF, player.getGameProfile().getName());
            player.connection.disconnect(Component.literal("horizon loopback echo: client lacks example_mod:echo"));
            return;
        }
        LOG.info("{} sent counter=1 text=ping", PROOF);
        PacketDistributor.sendToPlayer(player, new Echo(1, "ping"));
    }

    static void handle(Echo echo, IPayloadContext context) {
        if (context.flow() != PacketFlow.SERVERBOUND) {
            return;
        }
        if (echo.counter() == 2 && echo.text().equals("pong:ping")) {
            LOG.info("{} ok counter=2 text=pong:ping", PROOF);
            context.disconnect(Component.literal(OK_REASON));
        } else {
            LOG.info("{} unexpected counter={} text={}", PROOF, echo.counter(), echo.text());
            context.disconnect(Component.literal("horizon loopback echo unexpected"));
        }
    }
}
