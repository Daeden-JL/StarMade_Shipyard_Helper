package com.starmade.yardhelper.sync;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class GameConfigTest {
    static final class FakeTarget implements GameConfig.Target {
        String held = "";
        final List<String> put = new ArrayList<>();
        String serverCfg = "";

        @Override
        public String configPrint() {
            return held;
        }

        @Override
        public void putConfig(String name, byte[] bytes) {
            put.add(name);
            if (name.equals("server.cfg")) serverCfg = new String(bytes, StandardCharsets.ISO_8859_1);
        }

        @Override
        public void configDone(String print) {
            held = print;
        }
    }

    private static void game(Path root) throws IOException {
        Path config = Files.createDirectories(root.resolve("data/config"));
        Files.writeString(config.resolve("BlockConfig.xml"), "<Config/>");
        Files.writeString(config.resolve("BlockTypes.properties"), "CORE=1\n");
        Files.writeString(config.resolve("blockBehaviorConfig.xml"), "<BlockBehavior/>");
        Files.writeString(root.resolve("server.cfg"),
                "SUPER_ADMIN_PASSWORD = hunter2 //secret\nTHRUST_SPEED_LIMIT = 85 //speed\nWEAPON_RANGE_REFERENCE = 2000.0\n");
    }

    @Test
    void theConfigIsSentOnceAndAgainWhenItChanges(@TempDir Path root) throws IOException {
        game(root);
        FakeTarget target = new FakeTarget();
        GameConfig config = new GameConfig(root, target, line -> { });
        assertTrue(config.check());
        assertEquals(List.of("BlockConfig.xml", "BlockTypes.properties", "blockBehaviorConfig.xml", "server.cfg"), target.put);
        assertFalse(config.check(), "the shipyard holds this config already");

        Files.createDirectories(root.resolve("customBlockBehaviorConfig"));
        Files.writeString(root.resolve("customBlockBehaviorConfig/customBlockBehaviorConfig.xml"), "<BlockBehavior/>");
        target.put.clear();
        assertTrue(config.check());
        assertTrue(target.put.contains("customBlockBehaviorConfig.xml"));
    }

    @Test
    void onlyTheSettingsThatCountLeaveTheServer(@TempDir Path root) throws IOException {
        game(root);
        FakeTarget target = new FakeTarget();
        new GameConfig(root, target, line -> { }).check();
        assertEquals("THRUST_SPEED_LIMIT = 85 //speed\nWEAPON_RANGE_REFERENCE = 2000.0\n", target.serverCfg);
    }

    @Test
    void nothingIsSentWithoutTheBlockConfig(@TempDir Path root) throws IOException {
        Files.writeString(root.resolve("server.cfg"), "THRUST_SPEED_LIMIT = 85\n");
        FakeTarget target = new FakeTarget();
        assertFalse(new GameConfig(root, target, line -> { }).check());
        assertTrue(target.put.isEmpty());
    }
}
