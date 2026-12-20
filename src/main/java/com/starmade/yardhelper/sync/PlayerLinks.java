package com.starmade.yardhelper.sync;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/**
 * What the /shipyard command does, apart from the game: asks the web shipyard and puts its
 * answer into lines for the player. It waits on the network, so it must not be called on the
 * server thread.
 */
public final class PlayerLinks {
    public static final String USAGE = "/shipyard link <code> - signs you in to the web shipyard: type the code its page shows\n"
            + "/shipyard - gives a link that signs you in instead";
    static final String NOT_SET = "This server is not connected to a web shipyard.";
    static final String UNREACHABLE = "The web shipyard cannot be reached right now. Try again in a moment.";

    private PlayerLinks() {
    }

    /**
     * Carries out a player's command.
     *
     * @param accounts the shipyard, or null where none is configured
     * @param args     what the player typed after the command
     * @return the lines to tell the player; a link is a line of its own
     */
    public static List<String> answer(Accounts accounts, String player, String[] args) {
        List<String> words = new ArrayList<>();
        for (String arg : args) {
            for (String word : arg.trim().split("\\s+")) {
                if (!word.isEmpty()) words.add(word);
            }
        }
        String first = words.isEmpty() ? "" : words.get(0).toLowerCase(Locale.ROOT);
        boolean link = first.equals("link") && words.size() == 2;
        if (!first.isEmpty() && !link) return List.of(USAGE.split("\n"));
        if (accounts == null) return List.of(NOT_SET);
        try {
            Accounts.Answer answer = link ? accounts.linkPlayer(player, words.get(1)) : accounts.loginLink(player);
            List<String> lines = new ArrayList<>();
            if (!answer.message().isEmpty()) lines.add(answer.message());
            if (!answer.url().isEmpty()) lines.add(answer.url());
            if (lines.isEmpty()) lines.add(link ? "Done." : "The web shipyard gave no link.");
            return lines;
        } catch (Accounts.Refused e) {
            return List.of(e.getMessage());
        } catch (IOException | RuntimeException e) {
            return List.of(UNREACHABLE);
        }
    }
}
