package com.starmade.yardhelper.mod;

import api.mod.StarMod;
import api.utils.game.PlayerUtils;
import api.utils.game.chat.CommandInterface;
import com.starmade.yardhelper.sync.Accounts;
import com.starmade.yardhelper.sync.PlayerLinks;
import org.schema.game.common.data.player.PlayerState;
import org.schema.game.server.data.GameServerState;

import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.function.Supplier;

/**
 * The /shipyard chat command: a player's way into the web shipyard. Being in the game is
 * what proves who they are, so the shipyard hands out its sign-in links through here.
 */
final class ShipyardCommand implements CommandInterface {
    private final StarMod mod;
    private final TickPump pump;
    /** The shipyard, or null while none is configured. */
    private final Supplier<Accounts> accounts;
    /** Players with a request under way, so that one player cannot queue up many. */
    private final Set<String> asking = ConcurrentHashMap.newKeySet();
    /** Asking the shipyard waits on the network, which the server thread must never do. */
    private final ExecutorService worker = Executors.newSingleThreadExecutor(r -> {
        Thread t = new Thread(r, "ShipyardHelper-links");
        t.setDaemon(true);
        return t;
    });

    ShipyardCommand(StarMod mod, TickPump pump, Supplier<Accounts> accounts) {
        this.mod = mod;
        this.pump = pump;
        this.accounts = accounts;
    }

    @Override
    public String getCommand() {
        return "shipyard";
    }

    @Override
    public String[] getAliases() {
        return new String[]{"shipyard"};
    }

    @Override
    public String getDescription() {
        return "Web shipyard sign-in:\n" + PlayerLinks.USAGE;
    }

    @Override
    public boolean isAdminOnly() {
        return false;
    }

    @Override
    public boolean onCommand(PlayerState player, String[] args) {
        try {
            String name = player.getName();
            String[] words = args == null ? new String[0] : args.clone();
            if (!asking.add(name)) {
                PlayerUtils.sendMessage(player, "[Shipyard] Still asking the web shipyard, one moment.");
                return true;
            }
            try {
                worker.execute(() -> {
                    try {
                        tell(name, PlayerLinks.answer(accounts.get(), name, words));
                    } catch (Throwable t) {
                        System.err.println("[Shipyard Helper] /shipyard failed: " + t);
                        tell(name, List.of("The command hit an internal error."));
                    } finally {
                        asking.remove(name);
                    }
                });
            } catch (RuntimeException e) {
                asking.remove(name);
                throw e;
            }
        } catch (Throwable t) {
            // A command handler must never throw into the server's packet handling.
            System.err.println("[Shipyard Helper] /shipyard failed: " + t);
            PlayerUtils.sendMessage(player, "The command hit an internal error.");
        }
        return true;
    }

    @Override
    public void serverAction(PlayerState player, String[] args) {
        // Unused by StarLoader; onCommand already runs on the server.
    }

    @Override
    public StarMod getMod() {
        return mod;
    }

    /**
     * Chat lines for one player alone, handed to the tick thread. A link is sent whole and
     * on a line of its own, so that it can be opened or copied from the chat.
     */
    private void tell(String playerName, List<String> answer) {
        List<String> lines = new ArrayList<>();
        for (String line : answer) {
            if (line.startsWith("http://") || line.startsWith("https://")) lines.add(line);
            else for (String part : YardCommand.wrap(line)) lines.add("[Shipyard] " + part);
        }
        pump.submit(budget -> {
            GameServerState state = GameServerState.instance;
            PlayerState target = state == null ? null : state.getPlayerStatesByName().get(playerName);
            if (target != null) {
                for (String line : lines) PlayerUtils.sendMessage(target, line);
            }
            return -1;
        });
    }

    /** Lets the worker thread go when the mod is disabled. */
    void close() {
        worker.shutdownNow();
    }
}
