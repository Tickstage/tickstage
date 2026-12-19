package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;

public record PerceivedActor(String id, String team, String role, String name, Vec3 pos, double yaw,
                             double hp, double maxHp, String action, String actionTarget, boolean alive,
                             boolean visible, int lastSeenTick, String source, double radius, String owner,
                             List<String> statuses) {

    public PerceivedActor {
        statuses = statuses == null ? null : List.copyOf(statuses);
    }

    public PerceivedActor(String id, String team, String role, String name, Vec3 pos, double yaw,
                          double hp, double maxHp, String action, String actionTarget, boolean alive,
                          boolean visible, int lastSeenTick, String source) {
        this(id, team, role, name, pos, yaw, hp, maxHp, action, actionTarget, alive, visible, lastSeenTick, source, 0, null, null);
    }

    public double hpRatio() { return maxHp <= 0 ? 0 : hp / maxHp; }

    public PerceivedActor asMemory() {
        return new PerceivedActor(id, team, role, name, pos, yaw, hp, maxHp, action, actionTarget, alive,
                false, lastSeenTick, "memory", radius, owner, statuses);
    }

    public PerceivedActor withSource(String src, boolean vis) {
        return new PerceivedActor(id, team, role, name, pos, yaw, hp, maxHp, action, actionTarget, alive,
                vis, lastSeenTick, src, radius, owner, statuses);
    }

    public String castingSkill() {
        return action != null && action.startsWith("cast:") ? action.substring(5) : null;
    }

    public double edgeDistFrom(Vec3 p) {
        return Math.max(0, p.flatDist(pos) - radius);
    }

    public Map<String, Object> toJson() {
        Map<String, Object> m = J.map("id", id, "team", team, "role", role, "name", name, "pos", pos.toList(), "yaw", yaw,
                "hp", hp, "maxHp", maxHp, "action", action, "actionTarget", actionTarget, "alive", alive,
                "visible", visible, "lastSeenTick", lastSeenTick, "source", source);
        if (radius > 0) m.put("radius", radius);
        if (owner != null) m.put("owner", owner);
        if (statuses != null) m.put("statuses", new ArrayList<>(statuses));
        return m;
    }

    public static PerceivedActor fromJson(Map<String, Object> m) {
        return new PerceivedActor(J.str(m, "id"), J.str(m, "team"), J.str(m, "role", ""), J.str(m, "name", ""),
                Vec3.of(m.get("pos")), J.num(m, "yaw", 0), J.num(m, "hp"), J.num(m, "maxHp"),
                J.str(m, "action", "idle"), J.str(m, "actionTarget", null), J.bool(m, "alive", true),
                J.bool(m, "visible", true), J.integer(m, "lastSeenTick", 0), J.str(m, "source", "sight"),
                J.num(m, "radius", 0), J.str(m, "owner", null), m.containsKey("statuses") ? J.strings(m, "statuses") : null);
    }
}
