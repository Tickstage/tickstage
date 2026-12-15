package studio.combat.ai.sim;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.Limits;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.JsonException;

/**
 * 场景：地图、技能、单位模板、单位、队伍分工规则。加载时把 profile 文件引用内联，
 * 之后整个场景就是一棵自包含的 JSON 树；每次运行都深拷贝，互不共享可变状态。
 */
public final class Scenario {
    public static final String FORMAT = "studio.combat.ai.scenario";

    private final Map<String, Object> root;

    private Scenario(Map<String, Object> root) {
        this.root = root;
    }

    public static Scenario load(Path file) throws IOException {
        Map<String, Object> m = J.obj(Json.read(file), "scenario");
        Path dir = file.toAbsolutePath().getParent();
        resolveProfiles(m, dir);
        return fromJson(m);
    }

    public static Scenario fromJson(Map<String, Object> m) {
        if (!FORMAT.equals(m.get("format"))) throw new JsonException("not a " + FORMAT + " document");
        Scenario s = new Scenario(m);
        s.validate();
        return s;
    }

    /** 深拷贝的 JSON 树（含已内联的档案）。 */
    @SuppressWarnings("unchecked")
    public Map<String, Object> json() { return (Map<String, Object>) J.deepCopy(root); }

    public String id() { return J.str(root, "id", "scenario"); }

    public long seed() { return (long) J.num(root, "seed", 1); }

    @SuppressWarnings("unchecked")
    private static void resolveProfiles(Map<String, Object> m, Path dir) throws IOException {
        List<Map<String, Object>> holders = new ArrayList<>();
        for (Object a : J.arrOr(m, "actors")) {
            Map<String, Object> am = J.obj(a, "actor");
            holders.add(am);
            for (Object p : J.arrOr(am, "phases")) holders.add(J.obj(p, "phase"));
        }
        for (Object t : J.objOr(m, "templates").values()) holders.add(J.obj(t, "template"));
        Map<String, Map<String, Object>> cache = new TreeMap<>();
        for (Map<String, Object> h : holders) {
            Object p = h.get("profile");
            if (p instanceof String ref) {
                Map<String, Object> prof = cache.get(ref);
                if (prof == null) {
                    Path f = dir.resolve(ref).normalize();
                    prof = J.obj(Json.read(f), "profile " + ref);
                    cache.put(ref, prof);
                }
                h.put("profile", J.deepCopy(prof));
                h.put("profileRef", ref);
            }
        }
    }

    private void validate() {
        GridMap.fromJson(J.obj(root.get("map"), "map"));
        Limits.fromJson(J.objOr(root, "limits"));
        Map<String, Object> skills = J.objOr(root, "skills");
        for (var e : skills.entrySet()) SkillDef.fromJson(e.getKey(), J.obj(e.getValue(), "skill " + e.getKey()));
        List<Object> actors = J.arrOr(root, "actors");
        if (actors.isEmpty()) throw new JsonException("scenario has no actors");
        java.util.Set<String> ids = new java.util.HashSet<>();
        for (Object a : actors) {
            Map<String, Object> am = J.obj(a, "actor");
            String id = J.str(am, "id");
            if (!ids.add(id)) throw new JsonException("duplicate actor id '" + id + "'");
            if (id.contains("#")) throw new JsonException("actor id must not contain '#': " + id);
            Vec3.of(am.get("pos"));
            for (String sk : skillIds(am)) {
                if (!skills.containsKey(sk)) throw new JsonException("actor '" + id + "' references unknown skill '" + sk + "'");
            }
            if (am.get("profile") == null && J.arrOr(am, "phases").isEmpty()) {
                throw new JsonException("actor '" + id + "' has no profile");
            }
        }
        for (var e : J.objOr(root, "templates").entrySet()) {
            Map<String, Object> t = J.obj(e.getValue(), "template");
            for (String sk : J.strings(t, "skills")) {
                if (!skills.containsKey(sk)) throw new JsonException("template '" + e.getKey() + "' references unknown skill '" + sk + "'");
            }
        }
    }

    static List<String> skillIds(Map<String, Object> actor) {
        List<String> out = new ArrayList<>(J.strings(actor, "skills"));
        for (Object p : J.arrOr(actor, "phases")) out.addAll(J.strings(J.obj(p, "phase"), "skills"));
        return out;
    }

    /** 单位规格（来自 actors[] 或 templates{}）。 */
    public record ActorSpec(String id, String team, String role, String name, Vec3 pos, double yaw, double maxHp,
                            double hp, double speed, List<String> skills, Map<String, Object> profile,
                            List<PhaseSpec> phases, int lifetimeTicks, String summonedBy) {

        public static ActorSpec fromJson(Map<String, Object> m) {
            List<PhaseSpec> phases = new ArrayList<>();
            for (Object p : J.arrOr(m, "phases")) phases.add(PhaseSpec.fromJson(J.obj(p, "phase")));
            double maxHp = J.num(m, "maxHp");
            Map<String, Object> profile = m.get("profile") == null ? null : J.obj(m.get("profile"), "profile");
            List<String> skills = J.strings(m, "skills");
            if (profile == null && !phases.isEmpty()) {
                profile = phases.get(0).profile();
                skills = phases.get(0).skills();
            }
            return new ActorSpec(J.str(m, "id", ""), J.str(m, "team", ""), J.str(m, "role", ""),
                    J.str(m, "name", J.str(m, "id", "")), m.get("pos") == null ? Vec3.ZERO : Vec3.of(m.get("pos")),
                    J.num(m, "yaw", 0), maxHp, J.num(m, "hp", maxHp), J.num(m, "speed", 0.2), skills, profile,
                    phases, J.integer(m, "lifetimeTicks", 0), null);
        }
    }

    /** Boss 阶段（隐藏状态，对手不可见）。 */
    public record PhaseSpec(String id, double enterBelowHpRatio, List<String> skills, Map<String, Object> profile,
                            int stunTicks, String summonTemplate, int summonCount) {
        public static PhaseSpec fromJson(Map<String, Object> m) {
            Map<String, Object> on = J.objOr(m, "onEnter");
            Map<String, Object> sm = J.objOr(on, "summon");
            return new PhaseSpec(J.str(m, "id"), J.num(m, "enterBelowHpRatio", 1.0), J.strings(m, "skills"),
                    J.obj(m.get("profile"), "phase profile"), J.integer(on, "stunTicks", 0),
                    J.str(sm, "template", null), J.integer(sm, "count", 0));
        }
    }

    public static Map<String, Object> describe(Scenario s) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("id", s.id());
        m.put("seed", s.seed());
        return m;
    }
}
