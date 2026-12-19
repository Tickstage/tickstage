package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;

public sealed interface Intent permits Intent.Idle, Intent.MoveTo, Intent.Cast {

    String describe();

    Map<String, Object> toJson();

    record Idle(String reason, String face) implements Intent {
        public Idle(String reason) { this(reason, null); }
        public Idle withFace(String f) { return new Idle(reason, f); }
        public String describe() { return "idle"; }
        public Map<String, Object> toJson() { return J.map("type", "idle", "reason", reason, "face", face); }
    }

    record MoveTo(List<Vec3> waypoints, String purpose, String face) implements Intent {
        public MoveTo { waypoints = List.copyOf(waypoints); }
        public MoveTo(List<Vec3> waypoints, String purpose) { this(waypoints, purpose, null); }
        public MoveTo withFace(String f) { return new MoveTo(waypoints, purpose, f); }
        public Vec3 destination() { return waypoints.isEmpty() ? null : waypoints.get(waypoints.size() - 1); }
        public String describe() { return "move:" + purpose; }
        public Map<String, Object> toJson() {
            List<Object> w = new ArrayList<>();
            for (Vec3 v : waypoints) w.add(v.toList());
            return J.map("type", "move", "purpose", purpose, "waypoints", w, "face", face);
        }
    }

    record Cast(String skillId, String targetId, Vec3 point) implements Intent {
        public String describe() { return "cast:" + skillId + (targetId != null ? ">" + targetId : ""); }
        public Map<String, Object> toJson() {
            return J.map("type", "cast", "skill", skillId, "target", targetId, "point",
                    point == null ? null : point.toList());
        }
    }
}
