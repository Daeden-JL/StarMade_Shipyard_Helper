package com.starmade.yardhelper.sync;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;

/**
 * Sends the game's config to the shipyard, which works the numbers of systems (thrust, power,
 * shields, weapons) out from it: the block config, the block behaviour config with the server's
 * custom one, and the two settings of server.cfg that count. Sent again whenever it changes.
 */
public final class GameConfig {
    /** Where the shipyard takes the config. */
    public interface Target {
        /** The fingerprint of the config the shipyard holds, or empty if it holds none. */
        String configPrint() throws IOException;

        void putConfig(String name, byte[] bytes) throws IOException;

        void configDone(String print) throws IOException;
    }

    /** One file, under the name the shipyard knows it by. */
    public record Part(String name, byte[] bytes) {
    }

    /** The settings of server.cfg the numbers depend on; nothing else of that file leaves the server. */
    static final List<String> SETTINGS = List.of("THRUST_SPEED_LIMIT", "WEAPON_RANGE_REFERENCE");
    private static final long CHECK_EVERY_MS = 10 * 60 * 1000L;

    private final Path root;
    private final Target target;
    private final Consumer<String> log;
    private Thread thread;
    private volatile boolean stopped;
    private String lastTrouble = "";

    /** @param root the game's folder, where server.cfg is */
    public GameConfig(Path root, Target target, Consumer<String> log) {
        this.root = root;
        this.target = target;
        this.log = log;
    }

    /** The config as it is on disk now. Empty without the block config, which nothing can be read without. */
    public static List<Part> gather(Path root) throws IOException {
        List<Part> parts = new ArrayList<>();
        Path config = root.resolve("data").resolve("config");
        if (!Files.isRegularFile(config.resolve("BlockConfig.xml")) || !Files.isRegularFile(config.resolve("BlockTypes.properties"))) {
            return parts;
        }
        parts.add(new Part("BlockConfig.xml", Files.readAllBytes(config.resolve("BlockConfig.xml"))));
        parts.add(new Part("BlockTypes.properties", Files.readAllBytes(config.resolve("BlockTypes.properties"))));
        Path behaviour = config.resolve("blockBehaviorConfig.xml");
        if (Files.isRegularFile(behaviour)) parts.add(new Part("blockBehaviorConfig.xml", Files.readAllBytes(behaviour)));
        Path custom = root.resolve("customBlockBehaviorConfig").resolve("customBlockBehaviorConfig.xml");
        if (Files.isRegularFile(custom)) parts.add(new Part("customBlockBehaviorConfig.xml", Files.readAllBytes(custom)));
        Path server = root.resolve("server.cfg");
        if (Files.isRegularFile(server)) {
            StringBuilder kept = new StringBuilder();
            for (String line : Files.readAllLines(server, StandardCharsets.ISO_8859_1)) {
                int eq = line.indexOf('=');
                if (eq > 0 && SETTINGS.contains(line.substring(0, eq).trim())) kept.append(line).append('\n');
            }
            parts.add(new Part("server.cfg", kept.toString().getBytes(StandardCharsets.ISO_8859_1)));
        }
        return parts;
    }

    /** A fingerprint of the files: their names, sizes and content. */
    public static String print(List<Part> parts) {
        try {
            MessageDigest sha = MessageDigest.getInstance("SHA-256");
            for (Part p : parts) {
                sha.update((p.name() + ":" + p.bytes().length + "\n").getBytes(StandardCharsets.UTF_8));
                sha.update(p.bytes());
            }
            StringBuilder hex = new StringBuilder();
            for (byte b : sha.digest()) hex.append(String.format("%02x", b));
            return hex.toString();
        } catch (NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    /**
     * Sends the config if the shipyard does not hold this very one.
     *
     * @return whether it was sent
     */
    public boolean check() throws IOException {
        List<Part> parts = gather(root);
        if (parts.isEmpty()) return false;
        String print = print(parts);
        if (print.equals(target.configPrint())) return false;
        for (Part p : parts) target.putConfig(p.name(), p.bytes());
        target.configDone(print);
        log.accept("Sent the game's config to the shipyard (" + parts.size() + " files): its system numbers follow this server.");
        return true;
    }

    public synchronized void start() {
        if (thread != null) return;
        thread = new Thread(() -> {
            while (!stopped) {
                try {
                    check();
                    lastTrouble = "";
                } catch (Throwable t) {
                    // Said once per kind of trouble: the shipyard may simply be away.
                    String trouble = String.valueOf(t.getMessage());
                    if (!trouble.equals(lastTrouble)) log.accept("The game's config did not reach the shipyard: " + trouble);
                    lastTrouble = trouble;
                }
                try {
                    Thread.sleep(lastTrouble.isEmpty() ? CHECK_EVERY_MS : 60_000L);
                } catch (InterruptedException e) {
                    return;
                }
            }
        }, "shipyard-game-config");
        thread.setDaemon(true);
        thread.start();
    }

    public synchronized void stop() {
        stopped = true;
        if (thread != null) thread.interrupt();
    }
}
