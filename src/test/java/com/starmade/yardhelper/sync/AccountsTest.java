package com.starmade.yardhelper.sync;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;

import java.io.IOException;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Callable;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicLong;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** The /shipyard command and the presence report against a stand-in shipyard over HTTP. */
class AccountsTest {
    private static final ObjectMapper JSON = new ObjectMapper();
    private static final String TOKEN = "s3cret";

    /** What was asked, by path, and what is answered to it. */
    final Map<String, List<String>> asked = new HashMap<>();
    final Map<String, Object[]> answers = new HashMap<>();
    final List<String> tokens = new ArrayList<>();
    HttpServer http;
    HttpShipyard client;

    @BeforeEach
    void setUp() throws IOException {
        http = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        http.createContext("/api/sync/", this::handle);
        http.start();
        client = new HttpShipyard("http://127.0.0.1:" + http.getAddress().getPort() + "/", TOKEN);
    }

    @AfterEach
    void tearDown() {
        client.close();
        http.stop(0);
    }

    private void handle(HttpExchange x) throws IOException {
        String path = x.getRequestURI().getPath();
        synchronized (asked) {
            tokens.add(x.getRequestMethod() + " " + x.getRequestHeaders().getFirst("x-yard-sync-token"));
            asked.computeIfAbsent(path, p -> new ArrayList<>()).add(new String(x.getRequestBody().readAllBytes(), StandardCharsets.UTF_8));
        }
        Object[] answer = answers.getOrDefault(path, new Object[]{404, ""});
        int status = (Integer) answer[0];
        byte[] body = ((String) answer[1]).getBytes(StandardCharsets.UTF_8);
        x.sendResponseHeaders(status, status == 204 ? -1 : body.length);
        if (status != 204) x.getResponseBody().write(body);
        x.close();
    }

    private void answer(String path, int status, String body) {
        answers.put(path, new Object[]{status, body});
    }

    private String only(String path) {
        List<String> bodies = asked.get(path);
        assertEquals(1, bodies == null ? 0 : bodies.size(), "requests to " + path);
        return bodies.get(0);
    }

    @Test
    void theCommandAloneAsksForALinkAndTellsTheMessageThenTheLink() {
        answer("/api/sync/login-link", 200, "{\"url\":\"http://yard.example/#login=abc\",\"message\":\"Open this link to sign in.\"}");
        List<String> lines = PlayerLinks.answer(client, "Dae \"X\"", new String[0]);
        assertEquals(List.of("Open this link to sign in.", "http://yard.example/#login=abc"), lines);
        assertEquals("{\"player\":\"Dae \\\"X\\\"\"}", only("/api/sync/login-link"), "the exact name, as JSON");
        assertEquals(List.of("POST " + TOKEN), tokens, "with the shared secret");
    }

    @Test
    void anAnswerWithoutALinkIsJustTheMessage() {
        answer("/api/sync/login-link", 200, "{\"message\":\"You are already signed in.\",\"url\":\"\"}");
        assertEquals(List.of("You are already signed in."), PlayerLinks.answer(client, "Dae", new String[0]));
        answer("/api/sync/login-link", 200, "{\"message\":\"No link.\"}");
        assertEquals(List.of("No link."), PlayerLinks.answer(client, "Dae", new String[0]));
    }

    @Test
    void linkSendsThePlayerAndTheCode() throws IOException {
        answer("/api/sync/link-player", 200, "{\"message\":\"Linked to dae@example.com.\"}");
        assertEquals(List.of("Linked to dae@example.com."), PlayerLinks.answer(client, "Dae", new String[]{"LINK", "K7QX-2M"}));
        JsonNode body = JSON.readTree(only("/api/sync/link-player"));
        assertEquals("{\"player\":\"Dae\",\"code\":\"K7QX-2M\"}", body.toString());
        assertFalse(asked.containsKey("/api/sync/login-link"));
    }

    @Test
    void theShipyardsRefusalIsToldInItsOwnWords() {
        answer("/api/sync/link-player", 404, "{\"error\":\"That code is not known or has run out.\"}");
        assertEquals(List.of("That code is not known or has run out."), PlayerLinks.answer(client, "Dae", new String[]{"link", "nope"}));
        answer("/api/sync/login-link", 403, "{\"error\":\"Dae is not in the game.\"}");
        assertEquals(List.of("Dae is not in the game."), PlayerLinks.answer(client, "Dae", new String[0]));
        Accounts.Refused refused = assertThrows(Accounts.Refused.class, () -> client.loginLink("Dae"));
        assertEquals("Dae is not in the game.", refused.getMessage());
    }

    @Test
    void aRefusalWithoutASentenceStillSaysSomething() {
        // No answer set: the stand-in says 404 with no body, as a shipyard without accounts would.
        assertEquals(List.of("The web shipyard answered HTTP 404."), PlayerLinks.answer(client, "Dae", new String[0]));
        answer("/api/sync/login-link", 502, "<html>Bad gateway</html>");
        assertEquals(List.of("The web shipyard answered HTTP 502."), PlayerLinks.answer(client, "Dae", new String[0]));
    }

    @Test
    void aShipyardThatIsDownOrNotSetIsSaidPlainly() {
        http.stop(0);
        assertEquals(List.of(PlayerLinks.UNREACHABLE), PlayerLinks.answer(client, "Dae", new String[0]));
        assertEquals(List.of(PlayerLinks.NOT_SET), PlayerLinks.answer(null, "Dae", new String[0]));
        assertEquals(List.of(PlayerLinks.NOT_SET), PlayerLinks.answer(null, "Dae", new String[]{"link", "abc"}));
    }

    @Test
    void anythingElseGetsTheUsageAndAsksNothing() {
        List<String> usage = List.of(PlayerLinks.USAGE.split("\n"));
        assertEquals(2, usage.size());
        assertEquals(usage, PlayerLinks.answer(client, "Dae", new String[]{"help"}));
        assertEquals(usage, PlayerLinks.answer(client, "Dae", new String[]{"link"}));
        assertEquals(usage, PlayerLinks.answer(client, "Dae", new String[]{"link", "a", "b"}));
        assertTrue(asked.isEmpty());
    }

    /** The server thread, standing in. */
    static final class FakeServer implements SyncAgent.ServerThread {
        boolean up = true, stuck;

        @Override
        public boolean running() {
            return up;
        }

        @Override
        public <T> T call(Callable<T> work, long timeoutMillis) throws Exception {
            if (stuck) throw new TimeoutException("the server did not get to it");
            return work.call();
        }
    }

    private static final Roster ROSTER = () -> new Roster.Snapshot(List.of("Dae", "Mira"),
            List.of(new Roster.Group(10001, "Star Wrights", List.of("Dae", "Offline Olli")), new Roster.Group(10002, "Empty", List.of())));

    @Test
    void presenceTellsWhoIsOnlineAndEveryFactionWithAllItsMembers() throws Exception {
        answer("/api/sync/players", 204, "");
        FakeServer server = new FakeServer();
        List<String> log = new ArrayList<>();
        Presence presence = new Presence(ROSTER, client, server, log::add, () -> 0);
        assertTrue(presence.round());
        assertEquals("{\"online\":[\"Dae\",\"Mira\"],\"factions\":[{\"id\":10001,\"name\":\"Star Wrights\",\"members\":[\"Dae\",\"Offline Olli\"]},"
                + "{\"id\":10002,\"name\":\"Empty\",\"members\":[]}]}", only("/api/sync/players"));
        assertEquals(List.of("POST " + TOKEN), tokens);
        assertTrue(log.isEmpty());

        server.up = false;
        assertFalse(presence.round(), "nothing until the server loop is up");
        assertEquals(1, asked.get("/api/sync/players").size());
    }

    @Test
    void presenceFailuresAreLoggedAtMostOnceAMinute() {
        answer("/api/sync/players", 500, "");
        AtomicLong now = new AtomicLong(1_000_000);
        List<String> log = new ArrayList<>();
        FakeServer server = new FakeServer();
        Presence presence = new Presence(ROSTER, client, server, log::add, now::get);
        for (int i = 0; i < 5; i++) {
            presence.attempt();
            now.addAndGet(Presence.INTERVAL_MILLIS);
        }
        assertEquals(1, log.size(), String.join("\n", log));
        assertTrue(log.get(0).contains("HTTP 500"), log.get(0));
        assertFalse(log.get(0).contains(TOKEN));
        now.addAndGet(Presence.LOG_EVERY_MILLIS);
        server.stuck = true;
        presence.attempt();
        assertEquals(2, log.size());
        assertTrue(log.get(1).contains("did not get to it"), log.get(1));
    }
}
