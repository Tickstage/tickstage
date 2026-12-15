package studio.combat.ai.bridge.runtime;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.model.Encounter;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.WorldView;

/**
 * 只读监听：记录指定技能每次开始施放（core 的 cast 事件）的真实 tick、施法者和施法者当时的阶段，
 * 并和遭遇里 core 规则写的时间门槛（brain.rules[].when.afterTick）对照。不影响结算，digest 不变。
 */
final class AbilityTracker implements CombatListener {
    record Cast(String ability, String actor, int tick, String phase, Integer gate) {}

    private final List<String> abilities;
    private final Map<String, Integer> gates;
    private final List<Cast> casts = new ArrayList<>();
    private final List<Map<String, Object>> timeline = new ArrayList<>();
    private WorldView world;

    AbilityTracker(Encounter enc, List<String> abilities) {
        this.abilities = List.copyOf(abilities);
        this.gates = coreGates(enc);
    }

    /** 遭遇里每个技能在 core 规则中的最早时间门槛（任何角色或模板的规则都算，取最小值）。 */
    static Map<String, Integer> coreGates(Encounter enc) {
        Map<String, Integer> g = new TreeMap<>();
        List<Encounter.ActorDef> defs = new ArrayList<>(enc.actors());
        defs.addAll(enc.templates().values());
        for (Encounter.ActorDef d : defs) {
            if (d.brain() == null) continue;
            for (Encounter.RuleDef r : d.brain().rules())
                if (r.when() != null && r.when().afterTick() != null) g.merge(r.ability(), r.when().afterTick(), Math::min);
        }
        return g;
    }

    /** 绑定被监听的世界（读施法者当时的阶段）；在 Simulation 开跑前调用。 */
    void bind(WorldView w) { world = w; }

    @Override
    public void onEvent(CombatEvent e) {
        switch (e.type()) {
            case "phase" -> mark(e, "phase", e.data().get("phase"));
            case "death" -> mark(e, "death", null);
            case "release", "interrupt" -> { if (e.ability() != null && abilities.contains(e.ability())) mark(e, e.type(), e.ability()); }
            default -> {}
        }
        if (!"cast".equals(e.type()) || e.ability() == null || !abilities.contains(e.ability())) return;
        String phase = null;
        if (world != null && e.actor() != null) {
            ActorView a = world.actor(e.actor());
            if (a != null) phase = a.phase();
        }
        casts.add(new Cast(e.ability(), e.actor(), e.tick(), phase, gates.get(e.ability())));
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", e.tick());
        m.put("type", "cast");
        m.put("actor", e.actor());
        m.put("ability", e.ability());
        m.put("phase", phase);
        if (gates.get(e.ability()) != null) m.put("coreGateAfterTick", gates.get(e.ability()));
        timeline.add(m);
    }

    private void mark(CombatEvent e, String type, Object what) {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("tick", e.tick());
        m.put("type", type);
        m.put("actor", e.actor());
        if (what != null) m.put(type.equals("phase") ? "phase" : "ability", what);
        timeline.add(m);
    }

    /** 单局时间线：阶段切换、死亡、被追踪技能的开始施放 / 释放 / 打断，按发生顺序。 */
    List<Map<String, Object>> timeline() { return List.copyOf(timeline); }

    List<Cast> casts() { return List.copyOf(casts); }

    /** 单局：每个技能的施放次数、首次 tick、违反 core 门槛的次数。 */
    Map<String, Object> perRun() {
        Map<String, Object> m = new LinkedHashMap<>();
        for (String ab : abilities) {
            int n = 0, first = -1, viol = 0;
            for (Cast c : casts) if (c.ability().equals(ab)) {
                n++;
                if (first < 0) first = c.tick();
                if (c.gate() != null && c.tick() < c.gate()) viol++;
            }
            Map<String, Object> r = new LinkedHashMap<>();
            r.put("casts", n);
            r.put("firstTick", first < 0 ? null : first);
            r.put("gateViolations", viol);
            m.put(ab, r);
        }
        return m;
    }

    /** 批测汇总（按种子顺序合并，与线程数无关）。 */
    static Map<String, Object> summarize(List<String> abilities, Map<String, Integer> gates, List<List<Cast>> runs) {
        Map<String, Object> out = new LinkedHashMap<>();
        for (String ab : abilities) {
            int n = 0, seedsWith = 0, viol = 0;
            Integer earliest = null, latestFirst = null;
            Map<String, Integer> byPhase = new TreeMap<>();
            for (List<Cast> run : runs) {
                Integer first = null;
                for (Cast c : run) if (c.ability().equals(ab)) {
                    n++;
                    if (first == null) first = c.tick();
                    byPhase.merge(c.phase() == null ? "(none)" : c.phase(), 1, Integer::sum);
                    if (c.gate() != null && c.tick() < c.gate()) viol++;
                }
                if (first != null) {
                    seedsWith++;
                    earliest = earliest == null ? first : Math.min(earliest, first);
                    latestFirst = latestFirst == null ? first : Math.max(latestFirst, first);
                }
            }
            Map<String, Object> r = new LinkedHashMap<>();
            r.put("coreGateAfterTick", gates.get(ab));
            r.put("casts", n);
            r.put("seedsWithCast", seedsWith);
            r.put("earliestCastTick", earliest);
            r.put("latestFirstCastTick", latestFirst);
            r.put("byPhase", byPhase);
            r.put("gateViolations", viol);
            out.put(ab, r);
        }
        return out;
    }

    Map<String, Integer> gates() { return gates; }
}
