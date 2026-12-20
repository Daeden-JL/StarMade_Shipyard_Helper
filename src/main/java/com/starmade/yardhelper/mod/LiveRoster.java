package com.starmade.yardhelper.mod;

import com.starmade.yardhelper.sync.Roster;
import org.schema.game.common.data.player.PlayerState;
import org.schema.game.common.data.player.faction.Faction;
import org.schema.game.server.data.GameServerState;

import java.util.ArrayList;
import java.util.List;

/** The running game's players and factions. Must be called on the server thread. */
final class LiveRoster implements Roster {
    @Override
    public Snapshot now() {
        GameServerState state = GameServerState.instance;
        if (state == null) throw new IllegalStateException("the game server is not up");
        List<String> online = new ArrayList<>();
        for (PlayerState p : state.getPlayerStatesByName().values()) online.add(p.getName());
        List<Group> factions = new ArrayList<>();
        for (Faction f : state.getFactionManager().getFactionCollection()) {
            // The game's own factions (pirates, traders, the NPC factions) have ids below zero.
            if (!f.isPlayerFaction() || f.isNPC()) continue;
            // The members are kept by player name, the ones who are not in the game included.
            factions.add(new Group(f.getIdFaction(), f.getName(), new ArrayList<>(f.getMembersUID().keySet())));
        }
        return new Snapshot(online, factions);
    }
}
