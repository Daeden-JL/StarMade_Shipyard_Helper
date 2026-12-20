package com.starmade.yardhelper.sync;

import java.io.IOException;

/** The shipyard's accounts, as the game server talks to them. */
public interface Accounts {
    /**
     * What the shipyard says to a player.
     *
     * @param url a link for the player to open, or empty where there is none
     */
    record Answer(String message, String url) {
    }

    /** The shipyard turned a request down; the message is a sentence for the player. */
    final class Refused extends IOException {
        public Refused(String sentence) {
            super(sentence);
        }
    }

    /**
     * Asks for a link that signs a player in to the shipyard.
     *
     * @throws Refused if the shipyard turns it down
     */
    Answer loginLink(String player) throws IOException;

    /**
     * Links a player to the account that was given a code.
     *
     * @throws Refused if the shipyard turns it down
     */
    Answer linkPlayer(String player, String code) throws IOException;

    /** Tells the shipyard who is in the game and who is in which faction. */
    void players(Roster.Snapshot snapshot) throws IOException;
}
