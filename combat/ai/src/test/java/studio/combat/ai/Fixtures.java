package studio.combat.ai;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.IntentResult;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;
import studio.combat.ai.api.SelfState;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.geom.Vec3;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.perception.Perceiver;
import studio.combat.ai.perception.PerceptionConfig;
import studio.combat.ai.perception.WorldFrame;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Registry;

/** 测试用的小世界：手工构造公开帧，经真实 Perceiver 生成观察。 */
public final class Fixtures {
    private Fixtures() {}

    public static Path examples() {
        String p = System.getProperty("studio.examples");
        return p != null ? Path.of(p) : Path.of("../../examples/ai");
    }

    public static Path scenarioPath() { return examples().resolve("crystal_colossus.json"); }

    /** 20×20 空地，外圈墙。 */
    public static GridMap openMap(int w, int d) {
        List<String> rows = new ArrayList<>();
        for (int k = 0; k < d; k++) {
            StringBuilder sb = new StringBuilder();
            for (int i = 0; i < w; i++) sb.append(i == 0 || k == 0 || i == w - 1 || k == d - 1 ? '#' : '.');
            rows.add(sb.toString());
        }
        return new GridMap(rows, 0);
    }

    public static GridMap map(String... rows) { return new GridMap(List.of(rows), 0); }

    public static PerceivedActor actor(String id, String team, String role, double x, double z, double yaw, double hp) {
        return new PerceivedActor(id, team, role, id, new Vec3(x, 0, z), yaw, hp, 100, "idle", null, true, true, 0, "sight");
    }

    public static PerceivedActor at(PerceivedActor a, int tick) {
        return new PerceivedActor(a.id(), a.team(), a.role(), a.name(), a.pos(), a.yaw(), a.hp(), a.maxHp(), a.action(),
                a.actionTarget(), a.alive(), true, tick, "sight");
    }

    public static SkillView skill(String id, String kind, String targetType, double range, int cd, boolean los) {
        return new SkillView(id, id, kind, targetType, range, 0, 20, cd, 10, 0, los, List.of());
    }

    public static SelfState self(PerceivedActor a, List<SkillView> skills) {
        return new SelfState(a.id(), a.team(), a.role(), a.name(), a.pos(), a.yaw(), a.hp(), a.maxHp(), true, 0.2, null, 0,
                skills, Map.of());
    }

    /** 一段恒定的世界历史：每 tick 一样，除了 hazards 按 publishTick 出现。 */
    public static final class World {
        public final GridMap map;
        public final Map<Integer, WorldFrame> frames = new HashMap<>();

        public World(GridMap map) { this.map = map; }

        public World constant(int fromTick, int toTick, List<PerceivedActor> actors, List<PerceivedHazard> hazards) {
            for (int t = fromTick; t <= toTick; t++) {
                List<PerceivedActor> as = new ArrayList<>();
                for (PerceivedActor a : actors) as.add(at(a, t));
                List<PerceivedHazard> hs = new ArrayList<>();
                for (PerceivedHazard h : hazards) if (h.publishTick() <= t) hs.add(h);
                frames.put(t, new WorldFrame(t, as, hs));
            }
            return this;
        }

        /** 直接放入帧（可包含「未来」预警，检验感知层是否过滤）。 */
        public World rawFrame(int tick, List<PerceivedActor> actors, List<PerceivedHazard> hazards) {
            List<PerceivedActor> as = new ArrayList<>();
            for (PerceivedActor a : actors) as.add(at(a, tick));
            frames.put(tick, new WorldFrame(tick, as, hazards));
            return this;
        }

        public Observation observe(Perceiver p, int tick, SelfState self, BoardView board) {
            return p.observe(tick, 20, frames::get, self, board, map, IntentResult.NONE);
        }
    }

    public static PerceptionConfig perception(double range, double fov, double hearing, int delay, int memory) {
        return new PerceptionConfig(range, fov, hearing, true, delay, memory, 30, true, true);
    }

    public static AgentProfile profile(String json) {
        return AgentProfile.fromJson(J.obj(Json.parse(json), "profile"), Registry.withBuiltins());
    }

    public static AgentProfile profile(String json, Registry reg) {
        return AgentProfile.fromJson(J.obj(Json.parse(json), "profile"), reg);
    }
}
