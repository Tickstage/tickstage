package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;

/**
 * 决策输出：只是「请求」。是否合法、效果如何，全部由规则层裁决；策略无法直接写世界。
 */
public sealed interface Intent permits Intent.Idle, Intent.MoveTo, Intent.Cast {

    String describe();

    Map<String, Object> toJson();

    /** face：希望注视的单位 id（可空）。规则层决定能否、多快转向。 */
    record Idle(String reason, String face) implements Intent {
        public Idle(String reason) { this(reason, null); }
        public Idle withFace(String f) { return new Idle(reason, f); }
        public String describe() { return "idle"; }
        public Map<String, Object> toJson() { return J.map("type", "idle", "reason", reason, "face", face); }
    }

    /** 沿航点移动；航点由策略自己的寻路给出，规则层逐 tick 做碰撞与速度限制。face 为移动时注视的单位（可空）。 */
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

    /** 施放技能；targetId 与 point 依技能目标类型二选一或都为空（self）。 */
    record Cast(String skillId, String targetId, Vec3 point) implements Intent {
        public String describe() { return "cast:" + skillId + (targetId != null ? ">" + targetId : ""); }
        public Map<String, Object> toJson() {
            return J.map("type", "cast", "skill", skillId, "target", targetId, "point",
                    point == null ? null : point.toList());
        }
    }
}
