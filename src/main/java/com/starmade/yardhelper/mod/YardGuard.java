package com.starmade.yardhelper.mod;

import com.bulletphysics.linearmath.Transform;
import org.schema.game.common.controller.SegmentController;
import org.schema.game.common.controller.elements.ShipyardManagerContainerInterface;
import org.schema.game.common.controller.elements.shipyard.ShipyardCollectionManager;
import org.schema.game.common.controller.rails.RailController;
import org.schema.game.common.controller.rails.RailRelation;
import org.schema.game.common.data.ManagedSegmentController;
import org.schema.game.server.data.GameServerState;
import org.schema.schine.network.objects.Sendable;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * Keeps the game's overlap test honest about where a design in a shipyard is.
 *
 * <p>When a shipyard has loaded a design, the game tests it against the station for
 * overlapping blocks, using a second set of "potential" positions it keeps for everything
 * docked to the station. Every other user of that test brings those positions up to date
 * first; the shipyard does not. A design whose docked parts (turrets) join it while it is
 * itself being docked can be left with a potential position that was copied before its real
 * one was worked out: the test then takes the design to sit at the station's own origin,
 * finds it inside the station, and the shipyard throws the design out as "overlapping".
 *
 * <p>Called every tick on the game's thread. For a design newly docked in a shipyard it
 * says in the log where the test had it and where it is, brings the potential positions up
 * to date as the game does elsewhere, and once says what the game's test then finds.
 */
final class YardGuard {
    /** Ticks a newly docked design is watched for. */
    private static final int WATCH_TICKS = 200;
    private static final float EPSILON = 0.01f;

    private static final class Watch {
        int ticks;
        boolean told;
        boolean tested;
    }

    private final Map<String, Watch> watched = new HashMap<>();

    void tick() {
        GameServerState state = GameServerState.instance;
        if (state == null) return;
        List<String> docked = new ArrayList<>();
        for (Sendable s : state.getLocalAndRemoteObjectContainer().getLocalObjects().values()) {
            if (!(s instanceof SegmentController station) || !(s instanceof ManagedSegmentController<?> managed)) continue;
            if (!(managed.getManagerContainer() instanceof ShipyardManagerContainerInterface holder)) continue;
            if (station.isVirtualBlueprint()) continue;
            for (ShipyardCollectionManager yard : holder.getShipyard().getCollectionManagers()) {
                SegmentController design = yard.getCurrentDocked();
                if (design == null) continue;
                String key = design.getUniqueIdentifier() + "#" + design.getId();
                docked.add(key);
                Watch watch = watched.computeIfAbsent(key, k -> new Watch());
                if (watch.ticks < WATCH_TICKS) look(design, watch);
            }
        }
        watched.keySet().retainAll(docked);
    }

    private static void look(SegmentController design, Watch watch) {
        RailController rail = design.railController;
        if (!rail.isDockedAndExecuted()) return;
        watch.ticks++;
        List<SegmentController> off = new ArrayList<>();
        for (SegmentController part : withDocked(design)) {
            RailController r = part.railController;
            if (!same(r.getPotentialRelativeToRootLocalTransform(), r.getRelativeToRootLocalTransform())) off.add(part);
        }
        if (!off.isEmpty()) {
            SegmentController first = off.get(0);
            String before = show(first.railController.getPotentialRelativeToRootLocalTransform());
            rail.getRoot().railController.calculatePotentialChainTranformsRecursive(true);
            if (!watch.told) {
                watch.told = true;
                System.err.println("[Shipyard Helper] Shipyard: the game's overlap test had " + off.size() + " part(s) of \"" + design.getRealName()
                        + "\" in the wrong place; first " + first.getUniqueIdentifier() + " at " + before + ", docked at "
                        + show(first.railController.getRelativeToRootLocalTransform()) + ", now at "
                        + show(first.railController.getPotentialRelativeToRootLocalTransform()) + ". Brought up to date.");
            }
        }
        if (!watch.tested && watch.ticks >= 3) {
            watch.tested = true;
            boolean hit = rail.getCollisionChecker().checkPotentialCollisionWithRail(design, null, true);
            SegmentController from = rail.getCollisionChecker().getLastCollisionFrom();
            SegmentController with = rail.getCollisionChecker().getLastCollisionWith();
            System.err.println("[Shipyard Helper] Shipyard: \"" + design.getRealName() + "\" is docked at "
                    + show(rail.getRelativeToRootLocalTransform()) + "; the game's overlap test finds "
                    + (hit ? "an overlap of " + name(from) + " with " + name(with) + " (which it has at "
                    + (with == null ? "?" : show(with.railController.getPotentialRelativeToRootLocalTransform())) + ")" : "no overlap") + ".");
        }
    }

    private static String name(SegmentController c) {
        return c == null ? "?" : c.getUniqueIdentifier();
    }

    private static List<SegmentController> withDocked(SegmentController root) {
        List<SegmentController> out = new ArrayList<>();
        out.add(root);
        for (int i = 0; i < out.size(); i++) {
            for (RailRelation r : out.get(i).railController.next) out.add(r.docked.getSegmentController());
        }
        return out;
    }

    private static boolean same(Transform a, Transform b) {
        return a.origin.epsilonEquals(b.origin, EPSILON) && a.basis.epsilonEquals(b.basis, EPSILON);
    }

    /** A position and turn in a line: where the origin is, and where x, y and z point. */
    private static String show(Transform t) {
        return String.format("(%.1f, %.1f, %.1f) x>(%.0f, %.0f, %.0f) y>(%.0f, %.0f, %.0f) z>(%.0f, %.0f, %.0f)",
                t.origin.x, t.origin.y, t.origin.z,
                t.basis.m00, t.basis.m10, t.basis.m20, t.basis.m01, t.basis.m11, t.basis.m21, t.basis.m02, t.basis.m12, t.basis.m22);
    }
}
