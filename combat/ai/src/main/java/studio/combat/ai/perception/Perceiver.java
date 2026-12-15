package studio.combat.ai.perception;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.IntFunction;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.IntentResult;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;

/**
 * 单个智能体的感知器（有状态：记忆、已见预警、已知对手技能）。
 * 每次 observe 只读取 tick − reactionDelay 那一帧的公开投影，并按距离/视野角/视线过滤。
 */
public final class Perceiver {
    private final String selfId;
    private final PerceptionConfig cfg;
    private final Map<String, PerceivedActor> memory = new TreeMap<>();
    private final Map<String, PerceivedHazard> hazards = new TreeMap<>();
    private final Set<String> knownEnemySkills = new TreeSet<>();
    private final List<PerceivedActor> lastVisibleEnemies = new ArrayList<>();

    public Perceiver(String selfId, PerceptionConfig cfg) {
        this.selfId = selfId;
        this.cfg = cfg;
    }

    public PerceptionConfig config() { return cfg; }

    /** 换感知参数但保留记忆（用于从某 tick 起切换档案的反事实实验）。 */
    public Perceiver withConfig(PerceptionConfig c) {
        Perceiver p = new Perceiver(selfId, c);
        p.memory.putAll(memory);
        p.hazards.putAll(hazards);
        p.knownEnemySkills.addAll(knownEnemySkills);
        return p;
    }

    /** 本次观察中亲眼（视觉/听觉）看到的敌人，供宿主写入黑板共享。 */
    public List<PerceivedActor> lastVisibleEnemies() { return List.copyOf(lastVisibleEnemies); }

    /**
     * @param history 按 tick 取公开帧；只会被请求 perceivedTick 这一帧
     */
    public Observation observe(int tick, int tps, IntFunction<WorldFrame> history, SelfState self, BoardView board,
                               GridMap map, IntentResult last) {
        int perceivedTick = Math.max(0, tick - cfg.reactionDelayTicks());
        WorldFrame frame = history.apply(perceivedTick);
        if (frame == null || frame.tick() != perceivedTick) {
            throw new IllegalStateException("host history missing frame " + perceivedTick);
        }
        PerceivedActor eye = frame.actor(selfId);
        Vec3 eyePos = eye != null ? eye.pos() : self.pos();
        double eyeYaw = eye != null ? eye.yaw() : self.yaw();
        lastVisibleEnemies.clear();

        Map<String, PerceivedActor> seen = new TreeMap<>();
        for (PerceivedActor a : frame.actors()) {
            if (a.id().equals(selfId)) continue;
            boolean ally = a.team().equals(self.team());
            String src = sense(a, eyePos, eyeYaw, map);
            if (src == null && ally && cfg.alliesAlwaysKnown()) src = "team";
            if (src == null) continue;
            PerceivedActor p = new PerceivedActor(a.id(), a.team(), a.role(), a.name(), a.pos(), a.yaw(), a.hp(),
                    a.maxHp(), a.action(), a.actionTarget(), a.alive(), true, perceivedTick, src, a.radius(), a.owner(),
                    a.statuses());
            seen.put(a.id(), p);
            memory.put(a.id(), p);
            if (!ally && !"team".equals(src)) {
                if (a.alive()) lastVisibleEnemies.add(p);
                String sk = a.castingSkill();
                if (sk != null) knownEnemySkills.add(sk);
            }
        }
        // 记忆：看不见的单位保留最后已知状态，超过 memoryTicks 遗忘；
        // 队友经由队伍界面总是已知，所以帧里没有的队友就是已离场（如召唤物消散），立即遗忘
        memory.entrySet().removeIf(e -> perceivedTick - e.getValue().lastSeenTick() > cfg.memoryTicks()
                || (cfg.alliesAlwaysKnown() && e.getValue().team().equals(self.team()) && !seen.containsKey(e.getKey())));
        List<PerceivedActor> out = new ArrayList<>();
        for (PerceivedActor m : memory.values()) {
            PerceivedActor s = seen.get(m.id());
            if (s != null) { out.add(s); continue; }
            PerceivedActor shared = board.sightings().get(m.id());
            if (shared != null && shared.lastSeenTick() > m.lastSeenTick() && shared.lastSeenTick() <= perceivedTick) {
                out.add(shared.withSource("team", false));
            } else if (m.alive()) {
                out.add(m.asMemory());
            }
        }
        // 队友共享、自己从未见过的敌人
        for (PerceivedActor shared : board.sightings().values()) {
            if (memory.containsKey(shared.id()) || shared.id().equals(selfId)) continue;
            if (shared.lastSeenTick() > perceivedTick || perceivedTick - shared.lastSeenTick() > cfg.memoryTicks()) continue;
            out.add(shared.withSource("team", false));
        }
        out.sort((x, y) -> x.id().compareTo(y.id()));

        for (PerceivedHazard h : frame.hazards()) {
            if (h.publishTick() > perceivedTick) continue;
            if (hazards.containsKey(h.id())) continue;
            double reach = Math.max(h.radius(), h.length());
            if (eyePos.flatDist(h.center()) - reach > cfg.hazardRange()) continue;
            hazards.put(h.id(), h.seenAt(perceivedTick));
            if (h.skillId() != null && !h.skillId().isEmpty()) knownEnemySkills.add(h.skillId());
        }
        hazards.entrySet().removeIf(e -> e.getValue().detonateTick() < tick);
        return new Observation(tick, perceivedTick, tps, self, out, new ArrayList<>(hazards.values()),
                knownEnemySkills, board, map, last);
    }

    private String sense(PerceivedActor a, Vec3 eyePos, double eyeYaw, GridMap map) {
        double d = eyePos.flatDist(a.pos());
        if (d <= cfg.hearingRange()) return "hearing";
        if (d > cfg.viewRange()) return null;
        if (cfg.fovDeg() < 360) {
            double bearing = Vec3.yawTowards(eyePos, a.pos());
            if (Vec3.yawDiff(bearing, eyeYaw) > cfg.fovDeg() / 2) return null;
        }
        if (cfg.requireLineOfSight() && !map.lineOfSight(eyePos, a.pos())) return null;
        return "sight";
    }
}
