package studio.combat.ai.bridge.runtime;

import java.io.IOException;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Set;
import studio.combat.sim.Simulation;

/**
 * 给宿主（如 Paper 插件的 CombatSession）用的轻量入口：加载运行时配置，把 AI 策略挂到宿主自己创建、自己逐 tick
 * {@code step()} 的 {@link Simulation} 上。结算仍只由 core 完成；这里不开线程、不写文件、不做 I/O（加载配置除外）。
 *
 * <pre>{@code
 * RuntimeConfig cfg = StudioAiHost.load(Path.of("examples/ai/runtime/prism-choir.parity.full-ai.runtime.json"));
 * Simulation sim = new Simulation(cfg.encounter, SimOptions.defaults().withSeed(seed));
 * StudioAiHost.Session ai = StudioAiHost.attach(cfg, sim, StudioAiHost.Settings.LIGHT);
 * while (!sim.finished()) sim.step();     // 宿主按自己的节奏推进
 * ai.finish();
 * Map<String, Object> stats = ai.stats();
 * }</pre>
 *
 * <p>内存：{@link Settings#LIGHT} 不保留决策原文（账本关闭，只有计数），并定期清理已消失召唤物的运行时状态，
 * 所以长时间托管时内存只与同时在场的单位数有关。需要排查时用 {@link Settings#debug(int)} 打开账本并限制条数。
 */
public final class StudioAiHost {
    private StudioAiHost() {}

    /**
     * @param ledger         是否保留决策记录原文（false 时只有计数）
     * @param maxKeptRecords 保留原文时最多几条（0 = 不限）；超出丢最早的
     * @param compact        定期清理已消失召唤物（长时间托管时打开）
     * @param actors         只保留这些角色的记录原文（null = 全部）
     */
    public record Settings(boolean ledger, int maxKeptRecords, boolean compact, Set<String> actors) {
        public static final Settings LIGHT = new Settings(false, 0, true, null);

        public static Settings debug(int maxKeptRecords) { return new Settings(true, maxKeptRecords, true, null); }

        AiRuntime.Options options() {
            return new AiRuntime.Options(ledger ? AiRuntime.Level.SUMMARY : AiRuntime.Level.NONE, actors, false, false, null,
                    compact, Math.max(0, maxKeptRecords));
        }
    }

    /** 加载并校验配置；失败时 {@link RuntimeConfig.Invalid#errors} 带全部诊断。 */
    public static RuntimeConfig load(Path config) throws IOException, RuntimeConfig.Invalid {
        return RuntimeConfig.load(config);
    }

    /**
     * 挂到一个尚未开始推进（tick 0）的 Simulation 上。Simulation 必须用 {@code cfg.encounter} 创建：
     * 配置里的绑定、技能校验都针对那份遭遇。
     */
    public static Session attach(RuntimeConfig cfg, Simulation sim, Settings s) {
        if (sim.encounter() != cfg.encounter && !sim.encounter().id().equals(cfg.encounter.id()))
            throw new IllegalArgumentException("simulation runs encounter " + sim.encounter().id() + " but the config binds " + cfg.encounter.id());
        if (sim.tick() != 0) throw new IllegalStateException("attach before the first step (simulation is at tick " + sim.tick() + ")");
        return new Session(new AiRuntime(cfg, sim, s.options()));
    }

    /** 一次托管的战斗。只在宿主的 tick 线程上调用。 */
    public static final class Session {
        private final AiRuntime rt;

        Session(AiRuntime rt) { this.rt = rt; }

        /** 由 AI 驱动的角色（含已生成的召唤物）。 */
        public List<String> aiActors() { return rt.aiActors(); }

        /** 汇总计数：total 与 perActor（同 CLI 的 ai 字段）。 */
        public Map<String, Object> stats() { return rt.statsJson(); }

        /** 被 core 拒绝或被打断的前若干条决策（最多 20 条）。 */
        public List<Object> notable() { return rt.notableJson(); }

        /** 保留的决策记录（账本关闭时为空）。 */
        public List<DecisionRecord> records() { return rt.records(); }

        /** 写出账本（studio.combat.ai.ledger v1）；账本关闭时只有表头和计数。 */
        public void writeLedger(Path file, long seed) throws IOException { rt.writeLedger(file, seed); }

        /** 战斗结束（或宿主中止）时调用一次：把未落定的决策按当时状态关账。 */
        public void finish() { rt.finish(); }

        /** 运行时内部仍在跟踪的单位数（用于观察内存是否有界）。 */
        public int trackedAgents() { return rt.agentCount(); }
    }
}
