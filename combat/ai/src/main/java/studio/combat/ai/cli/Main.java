package studio.combat.ai.cli;

import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import studio.combat.ai.api.CandidateTrace;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.DecisionContext;
import studio.combat.ai.api.DecisionTrace;
import studio.combat.ai.api.Limits;
import studio.combat.ai.api.Observation;
import studio.combat.ai.geom.GridMap;
import studio.combat.ai.json.J;
import studio.combat.ai.json.Json;
import studio.combat.ai.json.JsonException;
import studio.combat.ai.json.SchemaValidator;
import studio.combat.ai.sim.ArenaSim;
import studio.combat.ai.sim.Experiment;
import studio.combat.ai.sim.Overrides;
import studio.combat.ai.sim.Scenario;
import studio.combat.ai.utility.AgentProfile;
import studio.combat.ai.utility.Facts;
import studio.combat.ai.utility.Registry;
import studio.combat.ai.utility.UtilityBrain;

/**
 * 命令行：run / explain / whatif / counterfactual / experiment / validate / schema。
 * 退出码：0 成功，1 校验失败，2 用法或输入错误。
 */
public final class Main {
    private static final PrintStream OUT = new PrintStream(System.out, true, StandardCharsets.UTF_8);
    private static final PrintStream ERR = new PrintStream(System.err, true, StandardCharsets.UTF_8);

    public static void main(String[] argv) {
        int code;
        try {
            code = run(argv);
        } catch (JsonException | IllegalArgumentException e) {
            ERR.println("错误: " + e.getMessage());
            code = 2;
        } catch (Exception e) {
            ERR.println("错误: " + e);
            code = 2;
        }
        System.exit(code);
    }

    public static int run(String[] argv) throws Exception {
        if (argv.length == 0 || argv[0].equals("help") || argv[0].equals("--help")) {
            usage();
            return argv.length == 0 ? 2 : 0;
        }
        Args a = Args.parse(argv);
        return switch (a.cmd) {
            case "run" -> cmdRun(a);
            case "explain" -> cmdExplain(a);
            case "whatif" -> cmdWhatIf(a);
            case "counterfactual" -> cmdCounterfactual(a);
            case "experiment" -> cmdExperiment(a);
            case "validate" -> cmdValidate(a);
            case "schema" -> cmdSchema(a);
            default -> {
                usage();
                yield 2;
            }
        };
    }

    private static void usage() {
        OUT.println("""
                combat-ai —— 通用队伍/Boss 决策库的本地 CLI（无网络、无 MC 依赖）

                run <scenario.json> [--seed N] [--out DIR] [--set sel.path=v]... [--from-tick T]
                    [--max-ticks N] [--record-observations] [--frame-stride N]
                    运行参考模拟器，输出 DIR/replay.json、decisions.json、summary.json
                explain <decisions.json> [--actor ID] [--from T] [--to T] [--limit N]
                    以中文解释每次决定：感知时间、职责、胜出项、被拒候选及原因、反事实
                whatif <scenario.json> <decisions.json> --actor ID --tick T [--set ...]
                    用当时记录的观察（需 run --record-observations）在改参数后重算这一次决定
                counterfactual <scenario.json> --set ... [--from-tick T] [--seed N] [--max-ticks N]
                    同种子重跑：基线 vs 从 T 起改参数，对比结局、指标和第一次分歧的决定
                experiment <scenario.json> [--seeds 1..8] [--variant name:sel.path=v;sel.path=v]...
                    [--parallel N] [--timeout-sec S] [--max-ticks N] [--out FILE]
                    多种子 × 多变体并行实验，按角色聚合指标
                validate <file.json>...   按 format 字段做 schema 校验（场景/档案另做语义加载检查）
                schema [profile|scenario|decisions|replay|summary|experiment]   打印 JSON Schema

                选择器：actor id | role:<role> | * | scenario；数组按元素 id 匹配，如
                  role:healer.options.heal_ally.weight=0.2   scenario.skills.mend.power=40
                """);
    }

    // ------------------------------------------------------------------ run

    private static int cmdRun(Args a) throws Exception {
        Scenario sc = Scenario.load(Path.of(a.pos(0, "scenario")));
        long seed = a.longOpt("seed", sc.seed());
        ArenaSim.Options o = ArenaSim.Options.of(seed)
                .withOverrides(Overrides.parse(a.multi("set")), a.intOpt("from-tick", 0))
                .withMaxTicks(a.has("max-ticks") ? a.intOpt("max-ticks", 0) : null);
        if (a.has("record-observations")) o = o.withObservations();
        if (a.has("frame-stride")) {
            o = new ArenaSim.Options(o.seed(), o.overrides(), o.variantFromTick(), o.maxTicks(), o.recordObservations(),
                    true, true, Math.max(1, a.intOpt("frame-stride", 1)), o.registry());
        }
        ArenaSim.Result r = new ArenaSim(sc, o).run();
        Path out = Path.of(a.opt("out", "out/combat-ai/" + sc.id() + "-s" + seed));
        Json.writeFileCompact(out.resolve("replay.json"), r.replay());
        Json.writeFileCompact(out.resolve("decisions.json"), decisionsDoc(sc, seed, r.decisions()));
        Json.writeFile(out.resolve("summary.json"), r.summary());
        printSummary(r.summary());
        OUT.println("输出: " + out.toAbsolutePath());
        return 0;
    }

    /** 测试辅助：与 run 写出的 decisions.json 内容一致（场景信息省略）。 */
    public static Map<String, Object> decisionsDocForTest(ArenaSim.Result r) {
        List<Object> ds = new ArrayList<>();
        r.decisions().forEach(t -> ds.add(t.toJson()));
        return J.map("decisions", ds);
    }

    static Map<String, Object> decisionsDoc(Scenario sc, long seed, List<DecisionTrace> traces) {
        List<Object> ds = new ArrayList<>();
        traces.forEach(t -> ds.add(t.toJson()));
        return J.map("format", "studio.combat.ai.decisions", "version", 1, "scenario", sc.id(), "seed", seed,
                "tps", ArenaSim.TPS, "decisions", ds);
    }

    @SuppressWarnings("unchecked")
    private static void printSummary(Map<String, Object> s) {
        OUT.printf("场景 %s  种子 %s  结局 %s  用时 %.1fs  Boss 剩余 %.0f%%  阶段 %s  队员阵亡 %s%n", s.get("scenario"),
                s.get("seed"), s.get("outcome"), ((Number) s.get("seconds")).doubleValue(),
                100 * ((Number) s.getOrDefault("bossHpRatio", 0.0)).doubleValue(), s.get("bossPhase"), s.get("partyDeaths"));
        OUT.println(String.format("%-12s %8s %8s %8s %8s %6s %6s %6s %6s %8s", "角色", "伤害", "治疗", "护盾",
                "承伤", "中招", "躲开", "嘲讽", "召唤", "距Boss"));
        Map<String, Object> roles = (Map<String, Object>) s.get("roles");
        for (var e : roles.entrySet()) {
            Map<String, Object> m = (Map<String, Object>) e.getValue();
            OUT.println(String.format("%-12s %8.0f %8.0f %8.0f %8.0f %6.1f %6.1f %6.1f %6.1f %8.1f", e.getKey(),
                    d(m, "damageDealt"), d(m, "healingDone"), d(m, "shieldingDone"), d(m, "damageTaken"),
                    d(m, "hazardHits"), d(m, "hazardDodges"), d(m, "taunts"), d(m, "summons"), d(m, "avgDistToBoss")));
        }
    }

    private static double d(Map<String, Object> m, String k) {
        Object v = m.get(k);
        return v instanceof Number n ? n.doubleValue() : 0;
    }

    // ------------------------------------------------------------------ explain

    private static int cmdExplain(Args a) throws Exception {
        Map<String, Object> doc = J.obj(Json.read(Path.of(a.pos(0, "decisions.json")), Json.MAX_ARTIFACT_BYTES), "decisions");
        String actor = a.opt("actor", null);
        int from = a.intOpt("from", 0), to = a.intOpt("to", Integer.MAX_VALUE), limit = a.intOpt("limit", 20);
        int shown = 0;
        for (Object o : J.arrOr(doc, "decisions")) {
            DecisionTrace t = DecisionTrace.fromJson(J.obj(o, "decision"));
            if (actor != null && !actor.equals(t.actorId())) continue;
            if (t.tick() < from || t.tick() > to) continue;
            OUT.println(explain(t));
            if (++shown >= limit) break;
        }
        if (shown == 0) OUT.println("没有匹配的决定。");
        return 0;
    }

    @SuppressWarnings("unchecked")
    public static String explain(DecisionTrace t) {
        StringBuilder sb = new StringBuilder();
        sb.append(String.format("── tick %d  %s（%s）策略 %s%n", t.tick(), t.actorId(), t.role(), t.policy()));
        Map<String, Object> p = t.perception();
        sb.append(String.format("   感知：看到的是 tick %d 的世界（反应延迟 %d tick）；可见敌人 %s；记忆/共享 %s%n",
                t.perceivedTick(), t.tick() - t.perceivedTick(), p.get("enemiesVisible"), Json.writeCompact(p.get("enemiesRemembered"))));
        List<Object> hz = (List<Object>) p.getOrDefault("hazards", List.of());
        if (!hz.isEmpty()) {
            List<String> hs = new ArrayList<>();
            for (Object h : hz) {
                Map<String, Object> hm = (Map<String, Object>) h;
                hs.add(hm.get("id") + "(" + hm.get("skill") + ", 发布于" + num(hm.get("publishTick")) + ", 我在" + num(hm.get("firstSeenTick"))
                        + "看到, 剩" + num(hm.get("ticksLeft")) + "t)");
            }
            sb.append("   已知预警：").append(String.join("；", hs)).append('\n');
        }
        sb.append("   职责：").append(t.duty() == null ? "无" : t.duty()).append('\n');
        CandidateTrace c = t.chosen();
        if (c != null) {
            sb.append(String.format("   选择：%s → %s，得分 %.3f（权重 %.2f × 考量 %.3f%s%s）%n", c.label(), c.intent(), c.score(),
                    c.weight(), c.weight() == 0 ? 0 : c.base() / c.weight(), c.multipliers().isEmpty() ? "" : " × " + c.multipliers(),
                    c.noise() == 0 ? "" : String.format("，熟练度噪声 %+.3f", c.noise())));
            for (Map<String, Object> k : c.considerations()) {
                sb.append(String.format("      · %s：输入 %s=%s → %.3f%n", k.get("name"), k.get("input"),
                        num(k.get("raw")), ((Number) k.get("score")).doubleValue()));
            }
        } else {
            sb.append("   选择：无（待机）\n");
        }
        int n = 0;
        for (CandidateTrace r : t.ranked()) {
            if (r == c || (c != null && r.label().equals(c.label()))) continue;
            if (n++ >= 3) break;
            sb.append(String.format("   次选：%s 得分 %.3f%n", r.label(), r.score()));
        }
        n = 0;
        for (CandidateTrace r : t.rejected()) {
            if (n++ >= 6) break;
            sb.append(String.format("   被拒：%s（%s%s）可得分 %.3f%n", r.label(), r.rejectReason(),
                    r.rejectDetail() == null ? "" : "：" + r.rejectDetail(), r.score()));
        }
        if (t.rejectedTotal() > t.rejected().size()) sb.append("   ……另有 ").append(t.rejectedTotal() - t.rejected().size()).append(" 个被拒候选\n");
        for (Map<String, Object> cf : t.counterfactuals()) {
            if ("runner_up".equals(cf.get("kind"))) {
                sb.append(String.format("   反事实：%s 需权重 ×%s 才会胜出（差 %s）%n", cf.get("candidate"),
                        num(cf.get("flipWeightMultiplier")), num(cf.get("gap"))));
            } else {
                sb.append(String.format("   反事实：%s 若不被「%s」挡住会以 %s 胜出%n", cf.get("candidate"), cf.get("blockedBy"), num(cf.get("score"))));
            }
        }
        if (!t.claims().isEmpty()) sb.append("   黑板认领：").append(t.claims()).append('\n');
        if (!t.failures().isEmpty()) sb.append("   失败/异常：").append(t.failures()).append('\n');
        return sb.toString();
    }

    private static String num(Object o) {
        if (o == null) return "-";
        if (o instanceof Number n) return Json.num(Math.round(n.doubleValue() * 1000) / 1000.0);
        return o.toString();
    }

    // ------------------------------------------------------------------ whatif

    private static int cmdWhatIf(Args a) throws Exception {
        Scenario sc = Scenario.load(Path.of(a.pos(0, "scenario")));
        Map<String, Object> doc = J.obj(Json.read(Path.of(a.pos(1, "decisions.json")), Json.MAX_ARTIFACT_BYTES), "decisions");
        String actor = a.req("actor");
        int tick = a.intOpt("tick", -1);
        long seed = (long) J.num(doc, "seed", sc.seed());
        DecisionTrace found = null;
        for (Object o : J.arrOr(doc, "decisions")) {
            Map<String, Object> m = J.obj(o, "decision");
            if (actor.equals(m.get("actor")) && ((Number) m.get("tick")).intValue() >= tick) {
                found = DecisionTrace.fromJson(m);
                break;
            }
        }
        if (found == null) throw new IllegalArgumentException("找不到 " + actor + " 在 tick≥" + tick + " 的决定");
        if (found.observation() == null) throw new IllegalArgumentException("该决定没有记录观察；请用 run --record-observations 重新生成");
        Map<String, Object> scJson = sc.json();
        GridMap map = GridMap.fromJson(J.obj(scJson.get("map"), "map"));
        Observation obs = Observation.fromJson(found.observation(), map);
        String profileId = found.policy().startsWith("utility:") ? found.policy().substring(8) : found.policy();
        Map<String, Object> prof = findProfile(scJson, profileId);
        Limits limits = Limits.fromJson(J.objOr(scJson, "limits"));
        Registry reg = Registry.withBuiltins();
        Decision base = new UtilityBrain(AgentProfile.fromJson(prof, reg), reg)
                .decide(obs, new DecisionContext(DecisionContext.derive(seed, actor, found.tick()), limits));
        @SuppressWarnings("unchecked")
        Map<String, Object> variantProf = (Map<String, Object>) J.deepCopy(prof);
        Overrides ov = Overrides.parse(a.multi("set"));
        ov.applyToProfile(variantProf, actor, obs.self().role());
        Decision var = new UtilityBrain(AgentProfile.fromJson(variantProf, reg), reg)
                .decide(obs, new DecisionContext(DecisionContext.derive(seed, actor, found.tick()), limits));
        String orig = found.chosen() == null ? "idle" : found.chosen().label();
        String re = base.trace().chosen() == null ? "idle" : base.trace().chosen().label();
        String alt = var.trace().chosen() == null ? "idle" : var.trace().chosen().label();
        OUT.printf("决定：%s @ tick %d（只用当时的观察重算，不读世界真值）%n", actor, found.tick());
        OUT.printf("  记录中的选择：%s%n  原参数重算：  %s  %s%n  改参数后：    %s  %s%n", orig, re,
                re.equals(orig) ? "（复现一致）" : "（不一致！）", alt, alt.equals(re) ? "（未改变）" : "（改变）");
        OUT.println("  覆盖：" + a.multi("set"));
        OUT.println("── 改参数后的解释 ──");
        OUT.println(explain(var.trace()));
        return re.equals(orig) ? 0 : 1;
    }

    public static Map<String, Object> findProfilePublic(Map<String, Object> scJson, String profileId) {
        return findProfile(scJson, profileId);
    }

    static Map<String, Object> findProfile(Map<String, Object> scJson, String profileId) {
        List<Map<String, Object>> holders = new ArrayList<>();
        for (Object o : J.arrOr(scJson, "actors")) {
            Map<String, Object> am = J.obj(o, "actor");
            holders.add(am);
            for (Object p : J.arrOr(am, "phases")) holders.add(J.obj(p, "phase"));
        }
        for (Object t : J.objOr(scJson, "templates").values()) holders.add(J.obj(t, "template"));
        for (Map<String, Object> h : holders) {
            Object p = h.get("profile");
            if (p instanceof Map<?, ?> && profileId.equals(J.obj(p, "profile").get("id"))) return J.obj(p, "profile");
        }
        throw new IllegalArgumentException("场景里找不到档案 " + profileId);
    }

    // ------------------------------------------------------------------ counterfactual

    @SuppressWarnings("unchecked")
    private static int cmdCounterfactual(Args a) throws Exception {
        Scenario sc = Scenario.load(Path.of(a.pos(0, "scenario")));
        long seed = a.longOpt("seed", sc.seed());
        int from = a.intOpt("from-tick", 0);
        Integer maxTicks = a.has("max-ticks") ? a.intOpt("max-ticks", 0) : null;
        Overrides ov = Overrides.parse(a.multi("set"));
        if (ov.isEmpty()) throw new IllegalArgumentException("counterfactual 需要至少一个 --set");
        ArenaSim.Options bo = new ArenaSim.Options(seed, Overrides.NONE, 0, maxTicks, false, true, false, 1, Registry::withBuiltins);
        ArenaSim.Options vo = new ArenaSim.Options(seed, ov, from, maxTicks, false, true, false, 1, Registry::withBuiltins);
        ArenaSim.Result base = new ArenaSim(sc, bo).run();
        ArenaSim.Result var = new ArenaSim(sc, vo).run();
        Map<String, Object> report = compare(base, var);
        OUT.printf("反事实：种子 %d，从 tick %d 起应用 %s%n", seed, from, a.multi("set"));
        OUT.printf("  结局：%s → %s；用时 %.1fs → %.1fs；Boss 剩余 %.0f%% → %.0f%%；阵亡 %s → %s%n",
                base.summary().get("outcome"), var.summary().get("outcome"), d(base.summary(), "seconds"),
                d(var.summary(), "seconds"), 100 * d(base.summary(), "bossHpRatio"), 100 * d(var.summary(), "bossHpRatio"),
                base.summary().get("partyDeaths"), var.summary().get("partyDeaths"));
        Map<String, Object> div = (Map<String, Object>) report.get("firstDivergence");
        if (div == null) OUT.println("  两次运行的决定完全相同（覆盖没有影响任何选择）。");
        else OUT.printf("  第一次分歧：tick %s %s：基线选 %s，变体选 %s%n", div.get("tick"), div.get("actor"), div.get("baseline"), div.get("variant"));
        Map<String, Object> deltas = (Map<String, Object>) report.get("roleDeltas");
        for (var e : deltas.entrySet()) OUT.println("  " + e.getKey() + "：" + Json.writeCompact(e.getValue()));
        if (a.has("out")) Json.writeFile(Path.of(a.opt("out", "")), report);
        return 0;
    }

    @SuppressWarnings("unchecked")
    public static Map<String, Object> compare(ArenaSim.Result base, ArenaSim.Result var) {
        Map<String, Object> div = null;
        int n = Math.min(base.decisions().size(), var.decisions().size());
        for (int i = 0; i < n; i++) {
            DecisionTrace b = base.decisions().get(i), v = var.decisions().get(i);
            String bl = b.chosen() == null ? "idle" : b.chosen().label();
            String vl = v.chosen() == null ? "idle" : v.chosen().label();
            if (b.tick() != v.tick() || !b.actorId().equals(v.actorId()) || !bl.equals(vl)) {
                div = J.map("tick", b.tick(), "actor", b.actorId(), "baseline", bl, "variant", vl);
                break;
            }
        }
        Map<String, Object> deltas = new LinkedHashMap<>();
        Map<String, Object> br = (Map<String, Object>) base.summary().get("roles");
        Map<String, Object> vr = (Map<String, Object>) var.summary().get("roles");
        for (String role : br.keySet()) {
            if (!vr.containsKey(role)) continue;
            Map<String, Object> bm = (Map<String, Object>) br.get(role), vm = (Map<String, Object>) vr.get(role);
            Map<String, Object> dm = new LinkedHashMap<>();
            for (String k : bm.keySet()) {
                if (k.equals("count")) continue;
                double dv = Json.round(d(vm, k) - d(bm, k), 3);
                if (dv != 0) dm.put(k, dv);
            }
            if (!dm.isEmpty()) deltas.put(role, dm);
        }
        return J.map("format", "studio.combat.ai.counterfactual", "version", 1, "baseline", base.summary(),
                "variant", var.summary(), "firstDivergence", div, "roleDeltas", deltas);
    }

    // ------------------------------------------------------------------ experiment

    @SuppressWarnings("unchecked")
    private static int cmdExperiment(Args a) throws Exception {
        Scenario sc = Scenario.load(Path.of(a.pos(0, "scenario")));
        List<Long> seeds = parseSeeds(a.opt("seeds", "1..8"));
        List<Experiment.Variant> variants = new ArrayList<>();
        variants.add(new Experiment.Variant("baseline", Overrides.NONE, 0));
        for (String v : a.multi("variant")) {
            int colon = v.indexOf(':');
            if (colon <= 0) throw new IllegalArgumentException("--variant 格式为 name:sel.path=v;sel.path=v");
            List<String> sets = List.of(v.substring(colon + 1).split(";"));
            variants.add(new Experiment.Variant(v.substring(0, colon), Overrides.parse(sets), 0));
        }
        long t0 = System.nanoTime();
        List<Experiment.RunSummary> runs = Experiment.run(sc, variants, seeds, a.intOpt("parallel", 4),
                a.longOpt("timeout-sec", 120), a.has("max-ticks") ? a.intOpt("max-ticks", 0) : null);
        Map<String, Object> agg = Experiment.aggregate(runs);
        for (var e : agg.entrySet()) {
            Map<String, Object> v = (Map<String, Object>) e.getValue();
            OUT.printf("变体 %-18s 运行 %s（失败 %s） 胜率 %.0f%%  平均 %.1fs  Boss 剩余 %.0f%%  阵亡 %.2f%n", e.getKey(),
                    v.get("runs"), v.get("failed"), 100 * d(v, "victoryRate"), d(v, "avgSeconds"),
                    100 * d(v, "avgBossHpRatio"), d(v, "avgPartyDeaths"));
            Map<String, Object> roles = (Map<String, Object>) v.get("roles");
            for (var r : roles.entrySet()) {
                Map<String, Object> m = (Map<String, Object>) r.getValue();
                OUT.printf("    %-12s 伤害 %6.0f 治疗 %6.0f 护盾 %5.0f 承伤 %6.0f 中招 %4.1f 躲开 %4.1f 嘲讽 %4.1f 召唤 %4.1f 距Boss %5.1f%n",
                        r.getKey(), d(m, "damageDealt"), d(m, "healingDone"), d(m, "shieldingDone"), d(m, "damageTaken"),
                        d(m, "hazardHits"), d(m, "hazardDodges"), d(m, "taunts"), d(m, "summons"), d(m, "avgDistToBoss"));
            }
        }
        for (Experiment.RunSummary r : runs) if (r.error() != null) OUT.println("  失败: " + r.variant() + " seed " + r.seed() + " " + r.error());
        OUT.printf("共 %d 次运行，耗时 %.1fs%n", runs.size(), (System.nanoTime() - t0) / 1e9);
        if (a.has("out")) {
            List<Object> rs = new ArrayList<>();
            for (Experiment.RunSummary r : runs) rs.add(J.map("variant", r.variant(), "seed", r.seed(), "error", r.error(), "summary", r.summary()));
            Json.writeFile(Path.of(a.opt("out", "")), J.map("format", "studio.combat.ai.experiment", "version", 1,
                    "scenario", sc.id(), "seeds", seeds, "variants", variants.stream().map(v -> J.map("name", v.name(),
                            "overrides", v.overrides().entries().stream().map(Overrides.Entry::text).toList())).toList(),
                    "aggregate", agg, "runs", rs));
        }
        return 0;
    }

    static List<Long> parseSeeds(String s) {
        List<Long> out = new ArrayList<>();
        for (String part : s.split(",")) {
            if (part.contains("..")) {
                String[] r = part.split("\\.\\.");
                long lo = Long.parseLong(r[0].trim()), hi = Long.parseLong(r[1].trim());
                if (hi - lo > Experiment.MAX_RUNS) throw new IllegalArgumentException("种子范围过大");
                for (long x = lo; x <= hi; x++) out.add(x);
            } else if (!part.isBlank()) {
                out.add(Long.parseLong(part.trim()));
            }
        }
        if (out.isEmpty()) throw new IllegalArgumentException("没有种子");
        return out;
    }

    // ------------------------------------------------------------------ validate / schema

    private static int cmdValidate(Args a) throws Exception {
        if (a.positional.isEmpty()) throw new IllegalArgumentException("validate 需要文件");
        int bad = 0;
        for (String f : a.positional) {
            List<String> errs = validateFile(Path.of(f));
            if (errs.isEmpty()) OUT.println("OK    " + f);
            else {
                bad++;
                OUT.println("FAIL  " + f);
                errs.forEach(e -> OUT.println("      " + e));
            }
        }
        return bad == 0 ? 0 : 1;
    }

    public static List<String> validateFile(Path f) {
        List<String> errs = new ArrayList<>();
        Object doc;
        try {
            doc = Json.read(f, Json.MAX_ARTIFACT_BYTES);
        } catch (Exception e) {
            errs.add(e.getMessage());
            return errs;
        }
        String format = doc instanceof Map<?, ?> m ? (String) ((Map<String, Object>) m).get("format") : null;
        String name = SchemaValidator.nameForFormat(format);
        if (name == null) {
            errs.add("unknown or missing format: " + format);
            return errs;
        }
        errs.addAll(SchemaValidator.validate(doc, name));
        if (!errs.isEmpty()) return errs;
        try {
            if (name.equals("scenario")) {
                Scenario sc = Scenario.load(f);
                new ArenaSim(sc, ArenaSim.Options.of(sc.seed()).withMaxTicks(1).light()).run();
            } else if (name.equals("profile")) {
                Map<String, Object> pm = J.obj(doc, "profile");
                AgentProfile.fromJson(pm, Registry.withBuiltins());
                for (String fact : factsUsed(pm)) if (!Facts.known(fact)) errs.add("unknown fact '" + fact + "'");
            }
        } catch (RuntimeException | java.io.IOException e) {
            errs.add("semantic: " + e.getMessage());
        }
        return errs;
    }

    @SuppressWarnings("unchecked")
    private static List<String> factsUsed(Object o) {
        List<String> out = new ArrayList<>();
        if (o instanceof Map<?, ?> m) {
            for (var e : ((Map<String, Object>) m).entrySet()) {
                if ((e.getKey().equals("input") || e.getKey().equals("fact")) && e.getValue() instanceof String s) out.add(s);
                else out.addAll(factsUsed(e.getValue()));
            }
        } else if (o instanceof List<?> l) {
            for (Object x : l) out.addAll(factsUsed(x));
        }
        return out;
    }

    private static int cmdSchema(Args a) {
        if (a.positional.isEmpty()) {
            OUT.println("可用 schema：" + SchemaValidator.NAMES);
            return 0;
        }
        OUT.println(SchemaValidator.schemaText(a.positional.get(0)));
        return 0;
    }

    // ------------------------------------------------------------------ args

    static final class Args {
        String cmd;
        final List<String> positional = new ArrayList<>();
        final Map<String, List<String>> opts = new LinkedHashMap<>();
        private static final List<String> FLAGS = List.of("record-observations");

        static Args parse(String[] argv) {
            Args a = new Args();
            a.cmd = argv[0];
            for (int i = 1; i < argv.length; i++) {
                String s = argv[i];
                if (s.startsWith("--")) {
                    String k = s.substring(2);
                    String v;
                    int eq = k.indexOf('=');
                    if (eq > 0 && !k.startsWith("set") && !k.startsWith("variant")) {
                        v = k.substring(eq + 1);
                        k = k.substring(0, eq);
                    } else if (FLAGS.contains(k)) {
                        v = "true";
                    } else {
                        if (i + 1 >= argv.length) throw new IllegalArgumentException("--" + k + " 缺少值");
                        v = argv[++i];
                    }
                    a.opts.computeIfAbsent(k, x -> new ArrayList<>()).add(v);
                } else {
                    a.positional.add(s);
                }
            }
            return a;
        }

        boolean has(String k) { return opts.containsKey(k); }
        List<String> multi(String k) { return opts.getOrDefault(k, List.of()); }
        String opt(String k, String def) { return has(k) ? opts.get(k).get(opts.get(k).size() - 1) : def; }
        String req(String k) {
            if (!has(k)) throw new IllegalArgumentException("缺少 --" + k);
            return opt(k, null);
        }
        int intOpt(String k, int def) { return has(k) ? Integer.parseInt(opt(k, null)) : def; }
        long longOpt(String k, long def) { return has(k) ? Long.parseLong(opt(k, null)) : def; }
        String pos(int i, String what) {
            if (i >= positional.size()) throw new IllegalArgumentException("缺少参数 <" + what + ">");
            return positional.get(i);
        }
    }
}
