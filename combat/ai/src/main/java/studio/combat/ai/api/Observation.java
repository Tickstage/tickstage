package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.json.J;

/**
 * 观察快照——策略唯一的输入。它是不可变的，且只包含：
 * <ul>
 *   <li>自身精确状态（self）；</li>
 *   <li>在 perceivedTick（= tick − 反应延迟）那一刻、可见范围/视野角/视线允许看到的单位，以及记忆和队友共享的旧情报；</li>
 *   <li>已发布且被看到的地面预警；</li>
 *   <li>已亲眼见过对手施放的技能 id（knownEnemySkills）；</li>
 *   <li>本队黑板快照、公开静态地形、上一个意图的裁决结果。</li>
 * </ul>
 * 未来事件、对手冷却/阶段/技能表等隐藏状态在构造上就不存在于此。
 */
public record Observation(int tick, int perceivedTick, int tps, SelfState self, List<PerceivedActor> actors,
                          List<PerceivedHazard> hazards, Set<String> knownEnemySkills, BoardView board,
                          GridMap map, IntentResult lastResult) {

    public Observation {
        actors = List.copyOf(actors);
        hazards = List.copyOf(hazards);
        knownEnemySkills = Set.copyOf(new TreeSet<>(knownEnemySkills));
    }

    public int reactionDelay() { return tick - perceivedTick; }

    public List<PerceivedActor> enemies() {
        List<PerceivedActor> out = new ArrayList<>();
        for (PerceivedActor a : actors) if (!a.team().equals(self.team()) && a.alive()) out.add(a);
        return out;
    }

    /** 队友（不含自己）。 */
    public List<PerceivedActor> allies() {
        List<PerceivedActor> out = new ArrayList<>();
        for (PerceivedActor a : actors) if (a.team().equals(self.team()) && a.alive() && !a.id().equals(self.id())) out.add(a);
        return out;
    }

    public PerceivedActor actor(String id) {
        for (PerceivedActor a : actors) if (a.id().equals(id)) return a;
        return null;
    }

    public Map<String, Object> toJson() {
        List<Object> ac = new ArrayList<>();
        actors.forEach(a -> ac.add(a.toJson()));
        List<Object> hz = new ArrayList<>();
        hazards.forEach(h -> hz.add(h.toJson()));
        return J.map("tick", tick, "perceivedTick", perceivedTick, "tps", tps, "self", self.toJson(), "actors", ac,
                "hazards", hz, "knownEnemySkills", new ArrayList<>(new TreeSet<>(knownEnemySkills)),
                "board", board.toJson(), "lastResult", lastResult.toJson());
    }

    /** 反序列化：地形不随观察存储，需由调用方提供同一份公开地图。 */
    public static Observation fromJson(Map<String, Object> m, GridMap map) {
        List<PerceivedActor> ac = new ArrayList<>();
        for (Object o : J.arrOr(m, "actors")) ac.add(PerceivedActor.fromJson(J.obj(o, "actor")));
        List<PerceivedHazard> hz = new ArrayList<>();
        for (Object o : J.arrOr(m, "hazards")) hz.add(PerceivedHazard.fromJson(J.obj(o, "hazard")));
        return new Observation(J.integer(m, "tick", 0), J.integer(m, "perceivedTick", 0), J.integer(m, "tps", 20),
                SelfState.fromJson(J.obj(m.get("self"), "self")), ac, hz, new TreeSet<>(J.strings(m, "knownEnemySkills")),
                BoardView.fromJson(J.objOr(m, "board")), map, IntentResult.fromJson(J.objOr(m, "lastResult")));
    }
}
