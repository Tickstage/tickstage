package studio.combat.paper.engine;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Consumer;
import java.util.function.Function;

/**
 * 每局一个：把事件上的 fx id 按 {@link FxMap} 转给 {@link FxSink}，并负责限流、句柄登记与清理。
 * 任何失败（插件缺失、特效不存在、限流、异常）都只计数并按 key 告警一次；内置粒子表现始终由 Presenter 负责，因此这里失败就是降级。
 */
public final class FxRouter {
    private final FxSink sink;
    private final FxMap map;
    private final int maxActive, maxPerTick;
    private final String tag;
    private final Consumer<String> warn;
    private record Playing(FxSink.Handle handle, FxMap.Entry entry, String actor) {}
    private final List<Playing> handles = new ArrayList<>();
    private final Map<String, Integer> lastPlay = new HashMap<>();
    private final TreeMap<String, Integer> counters = new TreeMap<>();
    private final TreeSet<String> warned = new TreeSet<>();
    private final TreeSet<String> unmapped = new TreeSet<>();
    private int playsThisTick;
    private boolean closed;

    public FxRouter(FxSink sink, FxMap map, int maxActive, int maxPerTick, String tag, Consumer<String> warn) {
        this.sink = sink;
        this.map = map;
        this.maxActive = maxActive;
        this.maxPerTick = maxPerTick;
        this.tag = tag;
        this.warn = warn;
    }

    public void beginTick() {
        playsThisTick = 0;
        for (Iterator<Playing> it = handles.iterator(); it.hasNext(); ) {
            FxSink.Handle h = it.next().handle();
            boolean running;
            try { running = h.running(); } catch (RuntimeException e) { running = false; }
            if (!running) it.remove();
        }
    }

    public void follow(Stage stage, Function<String, FxSink.Pose> actorPose) {
        for (var it = handles.listIterator(); it.hasNext();) {
            Playing p = it.next();
            if (p.actor == null || p.entry.bone() == null && !p.entry.followsActor()) continue;
            try {
                FxSink.Pose pose = p.entry.bone() == null ? actorPose.apply(p.actor) : stage.bone(p.actor, p.entry.bone());
                // 召唤物消失后保留最后一帧，直到播放完成或会话关闭。
                if (pose == null) it.set(new Playing(p.handle, p.entry, null));
                else p.handle.move(pose.offset(p.entry.yOffset()));
                continue;
            } catch (RuntimeException ex) {
                count("anchor_error", p.entry.fx(), ex.toString());
            }
            it.remove();
            try { p.handle.stop(); } catch (RuntimeException ex) { warn.accept(ex.toString()); }
        }
    }

    /** @return true 表示已交给交付特效播放 */
    public boolean route(String fx, String eventType, int tick, String world, double[] actorPos, double[] targetPos, double[] eventPos, float yaw) {
        return route(fx, eventType, tick, world, actorPos, targetPos, eventPos, yaw, null, null);
    }

    public boolean route(String fx, String eventType, int tick, String world, double[] actorPos, double[] targetPos,
                         double[] eventPos, float yaw, String actor, Stage stage) {
        if (closed || fx == null) return false;
        FxMap.Entry e = map.get(fx);
        if (e == null) {
            if (unmapped.size() < 256) unmapped.add(fx);
            return false;
        }
        if (!e.triggersOn(eventType)) return false;
        if (!sink.available()) { count("plugin_missing", "plugin:" + sink.status(), "StudioFxPlayer 不可用，" + fx + " 降级为内置粒子：" + sink.status()); return false; }
        if (!sink.effectIds().contains(e.effect())) {
            count("unknown_effect", "effect:" + e.effect(), "交付特效 \"" + e.effect() + "\" 未在 StudioFxPlayer 中加载（映射自 " + fx + "），降级为内置粒子");
            return false;
        }
        String key = e.channel() == null ? fx : "channel:" + actor + ":" + e.channel();
        Integer last = lastPlay.get(key);
        if (last != null && tick - last < e.cooldownTicks()) { count("cooldown", null, null); return false; }
        if (handles.size() >= maxActive || playsThisTick >= maxPerTick) {
            count("limited", "limit", "本局特效并发/每 tick 上限已到（maxActive=" + maxActive + ", maxPerTick=" + maxPerTick + "），超出部分降级");
            return false;
        }
        double[] at = switch (e.at()) {
            case "actor" -> actorPos != null ? actorPos : eventPos;
            case "target" -> targetPos != null ? targetPos : actorPos != null ? actorPos : eventPos;
            default -> eventPos != null ? eventPos : actorPos;
        };
        FxSink.Pose pose = e.bone() != null && actor != null ? (stage == null ? null : stage.bone(actor, e.bone()))
                : at == null ? null : new FxSink.Pose(at[0], at[1], at[2], yaw);
        if (pose == null) { count("no_anchor", "anchor:" + fx, "找不到特效挂点 " + fx + " " + actor + " " + e.bone()); return false; }
        try {
            FxSink.Handle h = sink.play(e, world, pose.offset(e.yOffset()), tag);
            handles.add(new Playing(h, e, actor));
            playsThisTick++;
            lastPlay.put(key, tick);
            count("played", null, null);
            return true;
        } catch (FxSink.PlayException ex) {
            count(ex.code.toLowerCase(), "err:" + ex.code + ":" + e.effect(), "播放 " + e.effect() + " 失败（" + ex.code + "）：" + ex.getMessage() + "，降级为内置粒子");
            return false;
        } catch (RuntimeException ex) {
            count("error", "exc:" + e.effect(), "播放 " + e.effect() + " 异常：" + ex + "，降级为内置粒子");
            return false;
        }
    }

    private void count(String key, String warnKey, String message) {
        counters.merge(key, 1, Integer::sum);
        if (warnKey != null && warned.add(warnKey) && message != null) warn.accept(message);
    }

    public FxMap bindings() { return map; }

    public int active() { return handles.size(); }

    /** 停止本局登记的全部句柄。幂等；关闭后不再接受新的播放。 */
    public int stopAll() {
        closed = true;
        int n = 0;
        for (Playing playing : handles) {
            FxSink.Handle h = playing.handle;
            try {
                if (h.running()) { h.stop(); n++; }
            } catch (RuntimeException ignored) {
                // 句柄所属插件可能已卸载；它卸载时会自行清理实体
            }
        }
        handles.clear();
        return n;
    }

    public Map<String, Object> stats() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("sink", sink.available() ? "available" : "absent");
        m.put("sinkStatus", sink.status());
        m.put("mapSource", map.source());
        m.put("mapEntries", map.entries().size());
        m.put("mapProblems", map.problems());
        m.put("active", handles.size());
        m.put("counters", new TreeMap<>(counters));
        m.put("warnings", new ArrayList<>(warned));
        m.put("unmappedFx", new ArrayList<>(unmapped));
        return m;
    }

    public int counter(String key) { return counters.getOrDefault(key, 0); }
}
