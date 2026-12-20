package com.starmade.yardhelper.sync;

import java.util.function.Consumer;
import java.util.function.LongSupplier;

/**
 * Tells the web shipyard every few seconds who is in the game and who is in which faction.
 * The shipyard's accounts go by it: a player has to be in the game to sign in, and sees the
 * shipyards of their own faction. The names are read on the server thread, which is a walk
 * over two small tables; the sending happens on this class's own thread.
 */
public final class Presence {
    static final long INTERVAL_MILLIS = 10_000;
    /** A failure is logged at most this often. */
    static final long LOG_EVERY_MILLIS = 60_000;
    private static final long SERVER_THREAD_WAIT = 30_000;

    private final Roster roster;
    private final Accounts accounts;
    private final SyncAgent.ServerThread server;
    private final Consumer<String> log;
    private final LongSupplier clock;

    private boolean logged;
    private long lastLogged;
    private volatile boolean stopping;
    private Thread thread;

    public Presence(Roster roster, Accounts accounts, SyncAgent.ServerThread server, Consumer<String> log, LongSupplier clock) {
        this.roster = roster;
        this.accounts = accounts;
        this.server = server;
        this.log = log;
        this.clock = clock;
    }

    public synchronized void start() {
        if (thread != null) return;
        thread = new Thread(this::loop, "ShipyardHelper-presence");
        thread.setDaemon(true);
        thread.start();
    }

    /** Stops the reports and waits a moment for the one in progress to notice. */
    public synchronized void stop() {
        stopping = true;
        if (thread == null) return;
        thread.interrupt();
        try {
            thread.join(5_000);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        thread = null;
    }

    private void loop() {
        while (!stopping) {
            attempt();
            try {
                Thread.sleep(INTERVAL_MILLIS);
            } catch (InterruptedException e) {
                return;
            }
        }
    }

    /** One report, with a failure logged rather than thrown, and not more than once a minute. */
    void attempt() {
        try {
            round();
        } catch (Throwable t) {
            if (stopping) return;
            long now = clock.getAsLong();
            if (logged && now - lastLogged < LOG_EVERY_MILLIS) return;
            logged = true;
            lastLogged = now;
            log.accept("Sync: could not tell the shipyard who is in the game: " + (t.getMessage() == null ? t : t.getMessage()));
        }
    }

    /**
     * One report.
     *
     * @return whether one was sent; none is while the server loop is not up
     */
    public boolean round() throws Exception {
        if (!server.running()) return false;
        Roster.Snapshot snapshot = server.call(roster::now, SERVER_THREAD_WAIT);
        accounts.players(snapshot);
        return true;
    }
}
