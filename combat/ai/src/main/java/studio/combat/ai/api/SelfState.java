package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;

/**
 * 自身状态（无延迟、精确）。extras 是规则层愿意告诉自己的私有量，
 * 例如 Boss 自己的仇恨表 "threat.<id>"、阶段 "phase"；对手永远看不到这些。
 */
public record SelfState(String id, String team, String role, String name, Vec3 pos, double yaw, double hp,
                        double maxHp, boolean alive, double speed, String castingSkill, int castRemaining,
                        List<SkillView> skills, Map<String, Double> extras) {

    public double hpRatio() { return maxHp <= 0 ? 0 : hp / maxHp; }

    public boolean casting() { return castingSkill != null; }

    public SkillView skill(String sid) {
        for (SkillView s : skills) if (s.id().equals(sid)) return s;
        return null;
    }

    public double extra(String key, double def) { return extras.getOrDefault(key, def); }

    public Map<String, Object> toJson() {
        List<Object> sk = new ArrayList<>();
        for (SkillView s : skills) sk.add(s.toJson());
        return J.map("id", id, "team", team, "role", role, "name", name, "pos", pos.toList(), "yaw", yaw, "hp", hp,
                "maxHp", maxHp, "alive", alive, "speed", speed, "castingSkill", castingSkill,
                "castRemaining", castRemaining, "skills", sk, "extras", new TreeMap<>(extras));
    }

    public static SelfState fromJson(Map<String, Object> m) {
        List<SkillView> sk = new ArrayList<>();
        for (Object o : J.arrOr(m, "skills")) sk.add(SkillView.fromJson(J.obj(o, "skill")));
        Map<String, Double> ex = new TreeMap<>();
        J.objOr(m, "extras").forEach((k, v) -> ex.put(k, ((Number) v).doubleValue()));
        return new SelfState(J.str(m, "id"), J.str(m, "team"), J.str(m, "role", ""), J.str(m, "name", ""),
                Vec3.of(m.get("pos")), J.num(m, "yaw", 0), J.num(m, "hp"), J.num(m, "maxHp"),
                J.bool(m, "alive", true), J.num(m, "speed", 0.2), J.str(m, "castingSkill", null),
                J.integer(m, "castRemaining", 0), List.copyOf(sk), ex);
    }
}
