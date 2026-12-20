package com.starmade.yardhelper.sync;

import java.util.List;

/** The game's players and factions, as the shipyard's accounts need them. Must be called on the server thread. */
public interface Roster {
    /**
     * A faction of players.
     *
     * @param members the names of all its members, whether they are in the game or not
     */
    record Group(int id, String name, List<String> members) {
    }

    /**
     * @param online   the names of the players connected right now
     * @param factions every faction of players; the game's own factions are left out
     */
    record Snapshot(List<String> online, List<Group> factions) {
    }

    Snapshot now();
}
