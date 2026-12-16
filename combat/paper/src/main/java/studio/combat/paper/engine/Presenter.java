package studio.combat.paper.engine;

import studio.combat.model.Vec3;
import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.CombatListener;
import studio.combat.sim.Simulation;
import studio.combat.sim.TelegraphView;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * 表现层：在 step 内只收集事件（不读写模拟），step 返回后由会话调用 {@link #render} 一次，
 * 把姿态、动作、预警、投射物、受击和状态同步到 {@link Stage}，并把带 fx 的事件交给 {@link FxRouter}。
 * 角色实体只在首次出现时创建；预警与投射物只用粒子，不建实体。
 */
public final class Presenter implements CombatListener {
    /** 接管信息：名牌上显示接管者；pose 接管时隐藏身体（玩家本人就是这个角色）。 */
    public interface Controllers {
        String controllerName(String actorId);

        boolean hideBody(String actorId);
    }

    private record Proj(long id, String caster, String target, Vec3 from, Vec3 to, int start, int duration) {}

    private record Timed(String text, int rgb, int until) {}

    private static final int RED = 0xFF3333, GREEN = 0x55FF77, GOLD = 0xFFCC33, WHITE = 0xFFFFFF, MAGENTA = 0xFF44FF, GREY = 0x888888;

    private final SceneTransform tf;
    private final Stage stage;
    private final FxRouter fx;
    private final SessionConfig cfg;
    private final Controllers controllers;
    private final List<CombatEvent> pending = new ArrayList<>();
    private List<CombatEvent> last = List.of();
    private final Map<Long, Proj> projectiles = new LinkedHashMap<>();
    private final Map<String, Timed> glow = new HashMap<>();
    private final Map<String, Timed> flash = new HashMap<>();
    private final Set<String> shown = new LinkedHashSet<>();
    private final Set<Long> telegraphsSeen = new HashSet<>();
    private int telegraphsDrawn, projectilesDrawn, eventsRendered;
    private boolean disposed;

    public Presenter(SceneTransform tf, Stage stage, FxRouter fx, SessionConfig cfg, Controllers controllers) {
        this.tf = tf;
        this.stage = stage;
        this.fx = fx;
        this.cfg = cfg;
        this.controllers = controllers;
    }

    @Override
    public void onEvent(CombatEvent e) {
        pending.add(e);
    }

    /** 上一次 render 处理的事件（供会话把拒绝/打断等反馈给接管玩家）。 */
    public List<CombatEvent> lastEvents() { return last; }

    public void render(Simulation sim, int tick) {
        if (disposed) { pending.clear(); return; }
        stage.beginTick();
        fx.beginTick();
        for (CombatEvent e : pending) event(sim, e, tick);
        eventsRendered += pending.size();
        last = List.copyOf(pending);
        pending.clear();
        actors(sim, tick);
        fx.follow(stage, id -> {
            ActorView actor = sim.actor(id);
            if (actor == null || actor.removedTick() >= 0) return null;
            double[] at = tf.toWorld(actor.pos());
            return new FxSink.Pose(at[0], at[1], at[2], (float) actor.yaw());
        });
        for (CombatEvent e : last) {
            if (!(e.data().get("fx") instanceof String id)) continue;
            ActorView a = e.actor() == null ? null : sim.actor(e.actor());
            ActorView t = e.target() == null ? null : sim.actor(e.target());
            fx.route(id, e.type(), tick, tf.world(), a == null ? null : tf.toWorld(a.pos()),
                    t == null ? null : tf.toWorld(t.pos()), e.pos() == null ? null : tf.toWorld(e.pos()),
                    a == null ? 0 : (float) a.yaw(), e.actor(), stage);
        }
        telegraphs(sim, tick);
        projectiles(sim, tick);
    }

    // ------------------------------------------------------------------ actors

    private void actors(Simulation sim, int tick) {
        Set<String> present = new HashSet<>();
        for (ActorView v : sim.actors()) {
            present.add(v.id());
            ActorFrame f = frame(sim, v, tick);
            if (shown.add(v.id())) stage.spawnActor(v.id(), ActorLook.of(v), f);
            else stage.updateActor(v.id(), f);
            stage.syncLive(v, f, controllers.controllerName(v.id()) != null);
        }
        for (Iterator<String> it = shown.iterator(); it.hasNext(); ) {
            String id = it.next();
            if (!present.contains(id)) { stage.removeActor(id); it.remove(); }
        }
    }

    private ActorFrame frame(Simulation sim, ActorView v, int tick) {
        double[] w = tf.toWorld(v.pos());
        Double pr = sim.actionProgress(v);
        Timed g = glow.get(v.id());
        int glowRgb = g != null && g.until >= tick ? g.rgb : -1;
        if (glowRgb < 0 && v.alive()) {
            String a = v.action();
            if (a.equals("charge")) glowRgb = ActorLook.teamColor(v.team());
            else if (a.equals("stunned")) glowRgb = GOLD;
            else if (a.equals("transition")) glowRgb = WHITE;
        }
        return new ActorFrame(w[0], w[1], w[2], (float) v.yaw(), v.action(), pr == null ? -1 : pr, v.alive(), v.hpFrac(),
                label(sim, v, tick), glowRgb, controllers.hideBody(v.id()), tick);
    }

    private String label(Simulation sim, ActorView v, int tick) {
        StringBuilder b = new StringBuilder();
        String who = controllers.controllerName(v.id());
        b.append(teamCode(v.team())).append("§l").append(v.name() != null ? v.name() : v.id());
        if (who != null) b.append(" §r§e[").append(who).append("]");
        if (v.phase() != null && v.def().phases().size() > 1) b.append(" §r§7«").append(v.phase()).append("»");
        b.append('\n').append(bar(v.hpFrac(), 12, v.alive() ? (v.hpFrac() > 0.5 ? "§a" : v.hpFrac() > 0.25 ? "§e" : "§c") : "§8"))
                .append(" §f").append(Math.round(v.hp())).append("§7/").append(Math.round(v.maxHp()));
        if (v.shield() > 0) b.append(" §b⛨").append(Math.round(v.shield()));
        String action = v.action();
        b.append('\n').append(actionText(action));
        String ab = sim.actionAbility(v);
        if (ab != null && v.alive() && !action.equals("idle") && !action.equals("move")) {
            b.append(" §f").append(abilityName(sim, ab));
            Double pr = sim.actionProgress(v);
            if (pr != null) b.append(' ').append(bar(pr, 8, action.equals("charge") ? "§d" : "§6"));
        }
        List<String> st = v.statuses();
        Timed fl = flash.get(v.id());
        if (!st.isEmpty() || (fl != null && fl.until >= tick)) {
            b.append('\n');
            if (!st.isEmpty()) b.append("§7").append(String.join(" ", st));
            if (fl != null && fl.until >= tick) b.append(st.isEmpty() ? "" : " ").append(fl.text);
        }
        return b.toString();
    }

    private static String abilityName(Simulation sim, String id) {
        var def = sim.encounter().abilities().get(id);
        return def != null && def.name() != null ? def.name() : id;
    }

    private static String actionText(String action) {
        return switch (action) {
            case "move" -> "§7移动";
            case "cast" -> "§6前摇";
            case "charge" -> "§d蓄力";
            case "release" -> "§c§l释放";
            case "recover" -> "§7硬直";
            case "stunned" -> "§e眩晕";
            case "transition" -> "§f§l转阶段";
            case "dead" -> "§8倒下";
            default -> "§7待机";
        };
    }

    private static String teamCode(String team) {
        return switch (ActorLook.teamColor(team)) {
            case 0x55CCFF -> "§b";
            case 0xC060FF -> "§d";
            case 0x66CC44 -> "§a";
            case 0xBBBBBB -> "§7";
            default -> "§6";
        };
    }

    static String bar(double frac, int n, String color) {
        int k = (int) Math.round(Math.max(0, Math.min(1, frac)) * n);
        return color + "|".repeat(k) + "§8" + "|".repeat(n - k);
    }

    // ------------------------------------------------------------------ events

    private void event(Simulation sim, CombatEvent e, int tick) {
        ActorView a = e.actor() == null ? null : sim.actor(e.actor());
        ActorView t = e.target() == null ? null : sim.actor(e.target());
        double[] ap = a == null ? null : tf.toWorld(a.pos());
        double[] tp = t == null ? null : tf.toWorld(t.pos());
        double[] ep = e.pos() == null ? null : tf.toWorld(e.pos());
        double[] at = ep != null ? ep : ap;
        Map<String, Object> d = e.data();
        switch (e.type()) {
            case "cast" -> {
                if (ap != null) {
                    burst(Stage.Fx.ENCHANT, ap, 1.6, 0.6, 10, WHITE);
                    stage.sound("minecraft:block.enchantment_table.use", ap, 0.5f, a.role() != null && a.role().equals("boss") ? 0.6f : 1.3f);
                }
            }
            case "charge" -> { if (ap != null) burst(Stage.Fx.WITCH, ap, 1.2, 0.5, 8, WHITE); }
            case "release" -> {
                if (ap != null) {
                    burst(Stage.Fx.FIREWORK, ap, 1.2, 0.5, 10, WHITE);
                    stage.sound("minecraft:entity.illusioner.cast_spell", ap, 0.5f, 1.2f);
                }
            }
            case "interrupt" -> {
                if (ap != null) {
                    burst(Stage.Fx.CRIT, ap, 1.4, 0.5, 14, WHITE);
                    stage.sound("minecraft:block.anvil.land", ap, 0.35f, 1.7f);
                    flash.put(e.actor(), new Timed("§e打断:" + d.get("reason"), 0, tick + 20));
                }
            }
            case "telegraph" -> {
                if (at != null) stage.sound("minecraft:block.note_block.bell", at, 0.6f, 0.6f);
            }
            case "area" -> area(e, tick);
            case "cancel" -> {
                if ("projectile".equals(d.get("kind")) && d.get("ref") instanceof Number n) projectiles.remove(n.longValue());
                else if (at != null) burst(Stage.Fx.SMOKE, at, 0.4, 0.6, 6, GREY);
            }
            case "projectile" -> {
                if (d.get("id") instanceof Number id && d.get("duration") instanceof Number dur && e.pos() != null) {
                    Vec3 to = d.get("to") instanceof double[] arr ? new Vec3(arr[0], arr[1], arr[2]) : e.pos();
                    projectiles.put(id.longValue(), new Proj(id.longValue(), e.actor(), e.target(), e.pos(), to, tick, Math.max(1, dur.intValue())));
                    stage.sound("minecraft:entity.snowball.throw", tf.toWorld(e.pos()), 0.4f, 1.4f);
                }
            }
            case "hit" -> {
                if (tp != null) {
                    boolean immune = Boolean.TRUE.equals(d.get("immune"));
                    double amt = d.get("amount") instanceof Number n ? n.doubleValue() : 0;
                    burst(immune ? Stage.Fx.END_ROD : Stage.Fx.DAMAGE, tp, 1.2, 0.4, immune ? 4 : Math.min(8, 2 + (int) (amt / 40)), RED);
                    glow.put(e.target(), new Timed(null, immune ? WHITE : RED, tick + 5));
                    flash.put(e.target(), new Timed(immune ? "§f免疫" : "§c-" + Math.round(amt), 0, tick + 14));
                    stage.sound("minecraft:block.amethyst_block.hit", tp, 0.5f, immune ? 1.8f : 0.9f);
                }
            }
            case "heal" -> {
                if (tp != null) {
                    burst(Stage.Fx.HEART, tp, 1.8, 0.4, 3, GREEN);
                    glow.put(e.target(), new Timed(null, GREEN, tick + 5));
                    flash.put(e.target(), new Timed("§a+" + Math.round(d.get("amount") instanceof Number n ? n.doubleValue() : 0), 0, tick + 14));
                }
            }
            case "shield" -> {
                if (tp != null && "gain".equals(d.get("op"))) ring(tp, 0.8, 0x66DDFF, 14);
                else if (tp != null && "break".equals(d.get("op"))) burst(Stage.Fx.CRIT, tp, 1.0, 0.5, 8, WHITE);
            }
            case "status" -> {
                if (tp != null && "apply".equals(d.get("op")) && d.get("flags") instanceof List<?> fl && !fl.isEmpty())
                    burst(fl.contains("stun") ? Stage.Fx.SPARK : Stage.Fx.WITCH, tp, 2.0, 0.3, 6, GOLD);
            }
            case "phase" -> {
                if (ap != null) {
                    ring(ap, 2.5, MAGENTA, 40);
                    burst(Stage.Fx.FLASH, ap, 1.5, 0.1, 1, WHITE);
                    stage.sound("minecraft:block.beacon.power_select", ap, 1.0f, 0.6f);
                    flash.put(e.actor(), new Timed("§d§l" + d.get("name"), 0, tick + 60));
                }
            }
            case "death" -> {
                if (ap != null) {
                    burst(Stage.Fx.CLOUD, ap, 0.6, 0.5, 12, GREY);
                    stage.sound("minecraft:block.glass.break", ap, 0.7f, 0.7f);
                }
            }
            case "spawn" -> { if (ap != null) { burst(Stage.Fx.END_ROD, ap, 0.5, 0.4, 10, WHITE); stage.sound("minecraft:block.respawn_anchor.charge", ap, 0.4f, 1.5f); } }
            case "despawn" -> { if (ap != null) burst(Stage.Fx.SMOKE, ap, 0.5, 0.4, 8, GREY); }
            case "cue" -> { if (at != null) burst(Stage.Fx.FIREWORK, at, 1.0, 0.8, 12, WHITE); }
            case "displace" -> { if (ap != null) burst(Stage.Fx.CLOUD, ap, 0.2, 0.3, 6, GREY); }
            default -> {}
        }
    }

    private void area(CombatEvent e, int tick) {
        Shapes.Spec s = spec(e);
        if (s == null) return;
        List<double[]> pts = world(Shapes.fill(s, 1.4));
        boolean hostile = !"allies".equals(e.data().get("affects"));
        stage.particles(Stage.Fx.DUST, pts, hostile ? RED : GREEN, 1.5f, true);
        stage.sound("minecraft:entity.generic.explode", tf.toWorld(s.center()), 0.35f, 1.6f);
    }

    private static double num(Object o) { return o instanceof Number n ? n.doubleValue() : 0; }

    private static Shapes.Spec spec(CombatEvent e) {
        Map<String, Object> d = e.data();
        if (!(d.get("shape") instanceof String shape) || e.pos() == null) return null;
        return new Shapes.Spec(shape, e.pos(), num(d.get("yaw")), num(d.get("radius")), num(d.get("innerRadius")),
                d.get("angleDeg") == null ? 360 : num(d.get("angleDeg")), num(d.get("width")), num(d.get("length")));
    }

    // ------------------------------------------------------------------ telegraphs & projectiles

    private void telegraphs(Simulation sim, int tick) {
        boolean drawTick = cfg.drawEveryTicks() <= 1 || tick % cfg.drawEveryTicks() == 0;
        for (TelegraphView tv : sim.telegraphs()) {
            boolean first = telegraphsSeen.add(tv.id());
            if (!drawTick && !first) continue;
            Shapes.Spec s = new Shapes.Spec(tv.shape(), tv.center(), tv.yaw(), tv.radius(), tv.innerRadius(), tv.angleDeg(), tv.width(), tv.length());
            double span = Math.max(1, tv.resolveTick() - tv.startTick());
            double p = (tick - tv.startTick()) / span;
            stage.particles(Stage.Fx.DUST, world(Shapes.outline(s, cfg.particleStep())), teleColor(sim, tv), 1.1f, true);
            stage.particles(Stage.Fx.DUST, world(Shapes.progress(s, p, cfg.particleStep() * 1.5)), WHITE, 0.8f, true);
            telegraphsDrawn++;
        }
    }

    private static int teleColor(Simulation sim, TelegraphView tv) {
        if ("all".equals(tv.affects())) return MAGENTA;
        if ("allies".equals(tv.affects())) return GREEN;
        ActorView c = sim.actor(tv.caster());
        if (c != null && "boss".equals(c.role())) return RED;
        return ActorLook.teamColor(tv.team());
    }

    private void projectiles(Simulation sim, int tick) {
        for (Iterator<Proj> it = projectiles.values().iterator(); it.hasNext(); ) {
            Proj p = it.next();
            int el = tick - p.start;
            if (el >= p.duration) { it.remove(); continue; }
            ActorView t = p.target == null ? null : sim.actor(p.target);
            Vec3 to = t != null && t.alive() ? t.pos() : p.to;
            Vec3 from = p.from.add(new Vec3(0, 1.2, 0)), dest = to.add(new Vec3(0, 1.0, 0));
            List<double[]> pts = new ArrayList<>(3);
            for (int k = 0; k < 3; k++) {
                double f = Math.max(0, (el - k * 0.33) / p.duration);
                pts.add(tf.toWorld(from.add(dest.sub(from).mul(f))));
            }
            ActorView c = sim.actor(p.caster);
            stage.particles(Stage.Fx.DUST, pts, c == null ? WHITE : ActorLook.teamColor(c.team()), 1.3f, true);
            projectilesDrawn++;
        }
    }

    // ------------------------------------------------------------------ helpers

    private List<double[]> world(List<Vec3> pts) {
        List<double[]> out = new ArrayList<>(pts.size());
        for (Vec3 p : pts) out.add(tf.toWorld(p));
        return out;
    }

    private void burst(Stage.Fx kind, double[] at, double dy, double spread, int count, int rgb) {
        List<double[]> pts = new ArrayList<>(count);
        for (int k = 0; k < count; k++) {
            double ang = k * 2.399963;
            double r = spread * Math.sqrt((k + 0.5) / count);
            pts.add(new double[]{at[0] + Math.cos(ang) * r, at[1] + dy + (k % 3) * 0.15, at[2] + Math.sin(ang) * r});
        }
        stage.particles(kind, pts, rgb, 1.0f, false);
    }

    private void ring(double[] at, double r, int rgb, int n) {
        List<double[]> pts = new ArrayList<>(n);
        for (int k = 0; k < n; k++) {
            double ang = 2 * Math.PI * k / n;
            pts.add(new double[]{at[0] + Math.cos(ang) * r, at[1] + 0.2, at[2] + Math.sin(ang) * r});
        }
        stage.particles(Stage.Fx.DUST, pts, rgb, 1.2f, false);
    }

    /** 结束/停止时：清掉进行中的投射物与预警绘制，角色实体保持最终帧。 */
    public void freeze() {
        projectiles.clear();
        pending.clear();
    }

    public void dispose() {
        if (disposed) return;
        disposed = true;
        projectiles.clear();
        pending.clear();
        shown.clear();
        stage.dispose();
    }

    public Map<String, Object> stats() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("actorsShown", shown.size());
        m.put("telegraphsSeen", telegraphsSeen.size());
        m.put("telegraphDraws", telegraphsDrawn);
        m.put("projectileDraws", projectilesDrawn);
        m.put("projectilesActive", projectiles.size());
        m.put("eventsRendered", eventsRendered);
        return m;
    }
}
