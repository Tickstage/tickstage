package studio.combat.ai.bridge.runtime;

import static org.junit.jupiter.api.Assertions.*;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.TreeSet;
import java.util.stream.LongStream;
import org.junit.jupiter.api.Test;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.SkillView;
import studio.combat.ai.json.J;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.EvalContext;
import studio.combat.ai.utility.Navigator;
import studio.combat.ai.utility.Registry;
import studio.combat.model.Encounter;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;
import studio.combat.sim.WorldView;

/**
 * 公平对照：时间门槛与遭遇一致（从遭遇规则读，不写死技能名和数值）、宿主投影修复、旧配置结果逐位不变、
 * 长时间托管的内存与轻量 API。断言机制，不断言胜率。
 */
class ParityTest {
    static final String FULL = "prism-choir.parity.full-ai.runtime.json";
    static final String PARTY = "prism-choir.parity.party-ai.runtime.json";
    static final String PRESSURE = "prism-choir.pressure.full-ai.runtime.json";

    static RuntimeConfig cfg(String name, String... sets) throws Exception {
        List<RuntimeConfig.Patch> ps = new ArrayList<>();
        for (String s : sets) ps.add(RuntimeConfig.Patch.parse(s));
        return RuntimeConfig.load(RuntimeTest.RT.resolve(name), ps);
    }

    static List<Long> seeds(long lo, long hi) { return LongStream.rangeClosed(lo, hi).boxed().toList(); }

    /** 条件树里出现的 afterTick 门槛（含 time.tick 事实写法）的最大值；没有门槛为 -1。 */
    static int gateOf(Object cond) {
        int g = -1;
        if (cond instanceof Map<?, ?> m) {
            if (m.get("afterTick") instanceof Number n) g = n.intValue();
            if ("time.tick".equals(m.get("fact")) && m.get("value") instanceof Number n
                    && (">=".equals(m.get("op")) || ">".equals(m.get("op")))) g = Math.max(g, n.intValue() + (">".equals(m.get("op")) ? 1 : 0));
            for (String k : List.of("all", "any")) if (m.get(k) instanceof List<?> l) for (Object c : l) {
                int x = gateOf(c);
                g = k.equals("all") ? Math.max(g, x) : (g < 0 ? x : Math.min(g, x));
            }
        } else if (cond instanceof List<?> l) {
            for (Object c : l) g = Math.max(g, gateOf(c));
        }
        return g;
    }

    @Test
    void parityProfilesCarryEveryTimeGateOfTheEncounterRules() throws Exception {
        RuntimeConfig c = cfg(FULL);
        Map<String, Integer> gates = AbilityTracker.coreGates(c.encounter);
        assertFalse(gates.isEmpty(), "the encounter has core time gates to mirror");
        java.util.Set<String> covered = new TreeSet<>();
        for (RuntimeConfig.Binding b : List.copyOf(c.actors.values())) {
            for (RuntimeConfig.ProfileRef p : b.phases().values()) {
                if (p == null) continue;
                for (Object o : J.arrOr(p.json(), "options")) {
                    Map<String, Object> opt = J.obj(o, "option");
                    Map<String, Object> act = J.objOr(opt, "action");
                    Integer gate = act.get("skill") == null ? null : gates.get((String) act.get("skill"));
                    if (gate == null) continue;
                    covered.add((String) act.get("skill"));
                    assertTrue(gateOf(opt.get("conditions")) >= gate, p.path() + " option " + opt.get("id") + " casts "
                            + act.get("skill") + " without the encounter's afterTick " + gate);
                }
            }
        }
        assertEquals(gates.keySet(), covered, "every gated ability of the encounter is used (and gated) by the AI profiles");
        // 对照：高压变体故意没有这些门槛
        RuntimeConfig hp = cfg(PRESSURE);
        boolean missing = false;
        for (RuntimeConfig.ProfileRef p : hp.actors.get("colossus").phases().values())
            for (Object o : J.arrOr(p.json(), "options")) {
                Map<String, Object> opt = J.obj(o, "option");
                Object skill = J.objOr(opt, "action").get("skill");
                Integer gate = skill == null ? null : gates.get((String) skill);
                if (gate != null && gateOf(opt.get("conditions")) < gate) missing = true;
            }
        assertTrue(missing, "the high-pressure variant stays the original, ungated sample");
    }

    @Test
    void parityBossNeverCastsBeforeTheCoreGateButStillEnrages() throws Exception {
        RuntimeConfig c = cfg(FULL);
        Map<String, Integer> gates = AbilityTracker.coreGates(c.encounter);
        List<String> track = new ArrayList<>(gates.keySet());
        List<Runner.SeedRow> rows = Runner.sweep(c, seeds(2001, 2200), 8, false, null, track);
        Map<String, Integer> seedsWithCast = new HashMap<>();
        for (Runner.SeedRow r : rows)
            for (AbilityTracker.Cast k : r.tracked()) {
                assertTrue(k.tick() >= k.gate(), "seed " + r.seed() + ": " + k);
                // 只在该技能所属的阶段放（遭遇里技能按阶段开放）
                for (Encounter.ActorDef d : c.encounter.actors())
                    if (d.id().equals(k.actor()) && !d.phases().isEmpty()) {
                        boolean inPhase = d.phases().stream().anyMatch(ph -> ph.id().equals(k.phase())
                                && (ph.abilities() == null ? d.abilities() : ph.abilities()).contains(k.ability()));
                        assertTrue(inPhase, "seed " + r.seed() + ": " + k);
                    }
                seedsWithCast.merge(k.ability(), 1, Integer::sum);
            }
        for (String ab : track) assertTrue(seedsWithCast.getOrDefault(ab, 0) > 0, ab + " is still used once its gate opens");
        // 打到门槛之后仍在 Boss 可放该技能的阶段的局，狂暴确实放出（没有被禁用）
        for (Runner.SeedRow r : rows) if (r.ai().durationTicks() > 2300 && "colossus".equals(r.ai().winner()))
            assertTrue(!r.tracked().isEmpty(), "seed " + r.seed() + " lasted past every gate without a gated cast");

        // 对照：高压变体在门槛之前就放（追踪器本身能发现违规）
        List<Runner.SeedRow> hp = Runner.sweep(cfg(PRESSURE), seeds(2001, 2010), 4, false, null, track);
        assertTrue(hp.stream().anyMatch(r -> r.tracked().stream().anyMatch(k -> k.tick() < k.gate())));
    }

    @Test
    void trackingAndProjectionLeaveLegacyResultsBitIdentical() throws Exception {
        // 与 out/acceptance/ripple-01 的 full-warden-first / party-warden-first 同绑定（2001..2200）
        List<Long> s = seeds(2001, 2200);
        assertEquals("d6f4a614a9107615", aggregate(Runner.sweep(cfg(PRESSURE), s, 8, false, null, List.of("crystal_requiem"))));
        assertEquals("8644dc1b0e2965d7", aggregate(Runner.sweep(cfg(PARTY, "projection.preset=\"legacy\""), s, 8, false, null)));
    }

    static String aggregate(List<Runner.SeedRow> rows) {
        return (String) ((Map<?, ?>) Runner.summarize(rows, false).get("ai")).get("aggregateDigest");
    }

    /** 跑到 actor 在 ≥ tick 的第一次决策，取当时的观察。 */
    static AiRuntime.Captured capture(RuntimeConfig c, long seed, String actor, int tick, CombatListener extra) {
        Simulation sim = new Simulation(c.encounter, SimOptions.defaults().withSeed(seed));
        if (extra != null) sim.addListener(extra);
        AiRuntime rt = new AiRuntime(c, sim, new AiRuntime.Options(AiRuntime.Level.SUMMARY, null, false, false, new AiRuntime.Capture(actor, tick)));
        while (!sim.finished() && rt.captured() == null) sim.step();
        assertNotNull(rt.captured(), actor + "@" + tick);
        return rt.captured();
    }

    static double fact(AiRuntime.Captured cap, String name, PerceivedActor target, String option) {
        AgentProfile p = AgentProfile.fromJson(cap.profile().json(), Registry.withBuiltins());
        var opt = p.options().stream().filter(o -> o.id().equals(option)).findFirst().orElseThrow();
        return new EvalContext(cap.obs(), p, opt, target, new Navigator(cap.obs(), p.nav(), Limits.DEFAULT), Registry.withBuiltins(),
                new SplittableRandom(1)).fact(name);
    }

    @Test
    void timeFactsReadTheRealDecisionTickAndPhaseEntry() throws Exception {
        RuntimeConfig c = cfg(FULL);
        int[] phaseTick = {-1};
        CombatListener l = new CombatListener() {
            @Override public void onEvent(CombatEvent e) {
                if ("phase".equals(e.type()) && "colossus".equals(e.actor())) phaseTick[0] = e.tick();
            }
        };
        AiRuntime.Captured cap = capture(c, 2004, "colossus", 1400, l);
        Observation obs = cap.obs();
        assertEquals(cap.record().tick, obs.tick(), "observation tick is the decision tick");
        assertTrue(obs.perceivedTick() < obs.tick(), "the perceived frame is older (reaction delay)");
        assertEquals(obs.tick(), fact(cap, "time.tick", null, "hold"));
        assertEquals(obs.perceivedTick(), fact(cap, "time.perceivedTick", null, "hold"));
        assertEquals("shatter", cap.phase());
        assertTrue(phaseTick[0] > 0);
        assertEquals(obs.tick() - phaseTick[0], fact(cap, "self.phaseTicks", null, "hold"), "phase time counts from core's phase event");
    }

    @Test
    void coreV2ProjectionFixesOwnSummonsRadiusAndSkillShape() throws Exception {
        RuntimeConfig v2 = cfg(PARTY), legacy = cfg(PARTY, "projection.preset=\"legacy\"");
        // binder 召唤后：库事实 self.ownSummons 在 core-v2 下按主人计数；legacy 下保持旧行为（core 的 id 不含 '#'，恒 0）
        AiRuntime.Captured a = capture(v2, 2004, "binder", 300, null), b = capture(legacy, 2004, "binder", 300, null);
        long owned = a.obs().allies().stream().filter(x -> "binder".equals(x.owner())).count();
        assertTrue(owned > 0, "binder has summons by tick 300");
        assertEquals(owned, fact(a, "self.ownSummons", null, "hold"));
        assertEquals(0.0, fact(b, "self.ownSummons", null, "hold"), "legacy projection keeps the historical value");

        Encounter.ActorDef boss = v2.encounter.actors().stream().filter(d -> d.id().equals("colossus")).findFirst().orElseThrow();
        PerceivedActor seen = a.obs().actor("colossus");
        assertEquals(boss.radius(), seen.radius(), 1e-9, "body radius is public");
        assertEquals(0.0, b.obs().actor("colossus").radius(), "legacy: unknown radius = centre distance");
        assertEquals(seen.edgeDistFrom(a.obs().self().pos()), fact(a, "target.edgeDistance", seen, "tether"), 1e-9);

        // 技能半径取真正结算效果那层 area（遭遇数据算出，不写死）；legacy 仍为 0
        AiRuntime.Captured m = capture(v2, 2004, "mender", 300, null);
        for (SkillView s : m.obs().self().skills()) {
            double want = CoreFrames.effectRadius(v2.encounter.abilities().get(s.id()).effects());
            assertEquals(want, s.radius(), 1e-9, s.id());
        }
        assertTrue(m.obs().self().skills().stream().anyMatch(s -> s.radius() > 0));
        assertTrue(capture(legacy, 2004, "mender", 300, null).obs().self().skills().stream().allMatch(s -> s.radius() == 0));
    }

    @Test
    void othersStatusesComeFromTheDelayedFrameOnlyVisibleOnes() throws Exception {
        RuntimeConfig c = cfg(PARTY);
        Map<Integer, List<String>> truth = new HashMap<>();
        Simulation[] simRef = new Simulation[1];
        CombatListener l = new CombatListener() {
            @Override public void onTickEnd(int tick, WorldView w) {
                ActorView boss = w.actor("colossus");
                List<String> vis = new ArrayList<>();
                for (String s : new TreeSet<>(boss.statuses())) {
                    Encounter.StatusDef d = w.encounter().statuses().get(s);
                    if (d.fx() != null && !d.fx().isEmpty()) vis.add(s);
                }
                truth.put(tick + 1, vis); // 第 T 帧 = T−1 结束时
            }
        };
        int checked = 0;
        for (int t = 200; t <= 1400; t += 120) {
            AiRuntime.Captured cap = capture(c, 2004, "binder", t, l);
            PerceivedActor boss = cap.obs().actor("colossus");
            if (boss == null || !boss.visible()) continue;
            assertEquals(truth.get(boss.lastSeenTick()), boss.statuses(), "statuses as of the perceived frame " + boss.lastSeenTick());
            if (!boss.statuses().isEmpty()) checked++;
            truth.clear();
        }
        assertTrue(checked > 0, "the boss carried a visible status at some sampled decision");
        // 自己的状态（含无特效的）只给本人
        AiRuntime.Captured w = capture(c, 2004, "warden", 900, null);
        assertTrue(w.obs().self().extras().containsKey("statuses"));
    }

    @Test
    void configRejectsBadProjectionAndAcceptsOverrides() throws Exception {
        RuntimeConfig c = cfg(FULL, "projection.statuses=false");
        assertEquals(new Projection(true, true, false, true), c.projection);
        assertEquals("custom", c.projection.preset());
        RuntimeConfig.Invalid bad = assertThrows(RuntimeConfig.Invalid.class, () -> cfg(FULL, "projection.preset=\"v9\""));
        assertTrue(bad.errors.stream().anyMatch(d -> d.code().equals("bad_projection")), bad.errors.toString());
        RuntimeConfig.Invalid bad2 = assertThrows(RuntimeConfig.Invalid.class, () -> cfg(FULL, "projection.radius=true"));
        assertTrue(bad2.errors.stream().anyMatch(d -> d.code().equals("bad_projection")), bad2.errors.toString());
        assertEquals(Projection.LEGACY, cfg(PRESSURE).projection, "configs without the key keep legacy semantics");
    }

    @Test
    void compactHostingKeepsTheRunAndBoundsPerSummonState() throws Exception {
        RuntimeConfig c = cfg(FULL);
        long seed = 2004;
        Runner.RunResult plain = Runner.run(c, seed, AiRuntime.Options.of(AiRuntime.Level.NONE), false);
        Runner.RunResult compact = Runner.run(c, seed, new AiRuntime.Options(AiRuntime.Level.NONE, null, false, false, null, true, 0), false);
        assertEquals(plain.outcome().digest(), compact.outcome().digest(), "compaction never changes decisions");
        Map<?, ?> tp = (Map<?, ?>) plain.rt().statsJson().get("total"), tc = (Map<?, ?>) compact.rt().statsJson().get("total");
        assertEquals(tp.get("decisions"), tc.get("decisions"));
        assertEquals(tp.get("outcomes"), tc.get("outcomes"));
        assertTrue(compact.rt().agentCount() < plain.rt().agentCount(), compact.rt().agentCount() + " vs " + plain.rt().agentCount());
        assertTrue(compact.rt().goneEntries() < plain.rt().goneEntries());
    }

    @Test
    void hostApiStepsLikeTheRunnerAndCapsTheLedger() throws Exception {
        RuntimeConfig c = StudioAiHost.load(RuntimeTest.RT.resolve(FULL));
        long seed = 2056;
        String want = Runner.run(c, seed, AiRuntime.Options.of(AiRuntime.Level.NONE), false).outcome().digest();

        Simulation sim = new Simulation(c.encounter, SimOptions.defaults().withSeed(seed));
        StudioAiHost.Session s = StudioAiHost.attach(c, sim, StudioAiHost.Settings.LIGHT);
        while (!sim.finished()) sim.step();
        s.finish();
        assertEquals(want, sim.outcome().digest());
        assertTrue(s.records().isEmpty(), "light hosting keeps no decision records");
        assertTrue(((Number) ((Map<?, ?>) s.stats().get("total")).get("decisions")).intValue() > 0);

        Simulation sim2 = new Simulation(c.encounter, SimOptions.defaults().withSeed(seed));
        StudioAiHost.Session d = StudioAiHost.attach(c, sim2, StudioAiHost.Settings.debug(50));
        while (!sim2.finished()) sim2.step();
        d.finish();
        assertEquals(want, sim2.outcome().digest());
        assertEquals(50, d.records().size());
        assertTrue(((Number) ((Map<?, ?>) d.stats().get("total")).get("droppedRecords")).intValue() > 0);

        Simulation late = new Simulation(c.encounter, SimOptions.defaults().withSeed(seed));
        late.step();
        assertThrows(IllegalStateException.class, () -> StudioAiHost.attach(c, late, StudioAiHost.Settings.LIGHT));
    }
}
