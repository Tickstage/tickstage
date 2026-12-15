package studio.combat.ai.sim;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import studio.combat.ai.json.J;

/**
 * 批量实验：种子 × 变体，并行运行。每次运行从场景 JSON 深拷贝构建，独立的随机源、感知器与黑板，
 * 没有静态可变状态，所以并行与串行结果逐字节一致。墙钟超时只作为保护，超时的运行记为 timeout_wallclock。
 */
public final class Experiment {
    public static final int MAX_RUNS = 2000;

    public record Variant(String name, Overrides overrides, int fromTick) {}

    public record RunSummary(String variant, long seed, Map<String, Object> summary, String error) {}

    private Experiment() {}

    public static List<RunSummary> run(Scenario sc, List<Variant> variants, List<Long> seeds, int parallel,
                                       long timeoutSec, Integer maxTicks) throws InterruptedException {
        int total = variants.size() * seeds.size();
        if (total > MAX_RUNS) throw new IllegalArgumentException("too many runs: " + total + " > " + MAX_RUNS);
        int threads = Math.max(1, Math.min(parallel, Runtime.getRuntime().availableProcessors()));
        ExecutorService pool = Executors.newFixedThreadPool(threads, r -> {
            Thread t = new Thread(r, "combat-ai-experiment");
            t.setDaemon(true);
            return t;
        });
        try {
            List<Future<Map<String, Object>>> futures = new ArrayList<>();
            List<String[]> keys = new ArrayList<>();
            for (Variant v : variants) {
                for (long seed : seeds) {
                    ArenaSim.Options o = ArenaSim.Options.of(seed).withOverrides(v.overrides(), v.fromTick())
                            .withMaxTicks(maxTicks).light();
                    futures.add(pool.submit(() -> new ArenaSim(sc, o).run().summary()));
                    keys.add(new String[]{v.name(), Long.toString(seed)});
                }
            }
            long deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(Math.max(1, timeoutSec));
            List<RunSummary> out = new ArrayList<>();
            for (int i = 0; i < futures.size(); i++) {
                String[] k = keys.get(i);
                try {
                    long left = Math.max(1, deadline - System.nanoTime());
                    out.add(new RunSummary(k[0], Long.parseLong(k[1]), futures.get(i).get(left, TimeUnit.NANOSECONDS), null));
                } catch (TimeoutException e) {
                    futures.get(i).cancel(true);
                    out.add(new RunSummary(k[0], Long.parseLong(k[1]), null, "timeout_wallclock"));
                } catch (java.util.concurrent.ExecutionException e) {
                    out.add(new RunSummary(k[0], Long.parseLong(k[1]), null,
                            e.getCause().getClass().getSimpleName() + ": " + e.getCause().getMessage()));
                }
            }
            return out;
        } finally {
            pool.shutdownNow();
        }
    }

    /** 按变体聚合：胜率、平均时长、各角色指标均值。 */
    @SuppressWarnings("unchecked")
    public static Map<String, Object> aggregate(List<RunSummary> runs) {
        Map<String, List<RunSummary>> byVariant = new LinkedHashMap<>();
        for (RunSummary r : runs) byVariant.computeIfAbsent(r.variant(), k -> new ArrayList<>()).add(r);
        Map<String, Object> out = new LinkedHashMap<>();
        for (var e : byVariant.entrySet()) {
            List<RunSummary> ok = e.getValue().stream().filter(r -> r.summary() != null).toList();
            Map<String, Object> v = new LinkedHashMap<>();
            v.put("runs", e.getValue().size());
            v.put("failed", e.getValue().size() - ok.size());
            v.put("victoryRate", ok.stream().filter(r -> "victory".equals(r.summary().get("outcome"))).count() / (double) Math.max(1, ok.size()));
            v.put("avgSeconds", ok.stream().mapToDouble(r -> ((Number) r.summary().get("seconds")).doubleValue()).average().orElse(0));
            v.put("avgBossHpRatio", ok.stream().mapToDouble(r -> ((Number) r.summary().get("bossHpRatio")).doubleValue()).average().orElse(0));
            v.put("avgPartyDeaths", ok.stream().mapToDouble(r -> ((Number) r.summary().get("partyDeaths")).doubleValue()).average().orElse(0));
            Map<String, Map<String, Double>> roles = new TreeMap<>();
            for (RunSummary r : ok) {
                Map<String, Object> rs = J.obj(r.summary().get("roles"), "roles");
                for (var re : rs.entrySet()) {
                    Map<String, Double> acc = roles.computeIfAbsent(re.getKey(), k -> new LinkedHashMap<>());
                    ((Map<String, Object>) re.getValue()).forEach((k, val) -> {
                        if (val instanceof Number n && !k.equals("count")) acc.merge(k, n.doubleValue() / ok.size(), Double::sum);
                    });
                }
            }
            v.put("roles", roles);
            out.put(e.getKey(), v);
        }
        return out;
    }
}
