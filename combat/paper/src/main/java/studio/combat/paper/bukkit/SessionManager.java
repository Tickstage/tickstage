package studio.combat.paper.bukkit;

import org.bukkit.Bukkit;
import org.bukkit.Material;
import org.bukkit.World;
import org.bukkit.block.Block;
import org.bukkit.entity.Display;
import org.bukkit.entity.Interaction;
import org.bukkit.entity.Player;
import org.bukkit.attribute.Attribute;
import org.bukkit.NamespacedKey;
import org.bukkit.persistence.PersistentDataType;
import studio.combat.paper.engine.ProjectRegistry;
import org.bukkit.entity.Entity;
import org.bukkit.entity.TextDisplay;
import org.bukkit.scheduler.BukkitTask;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.paper.engine.AiBundle;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.CoreCaps;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.FxSink;
import studio.combat.paper.engine.PlateVisibility;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.paper.engine.SessionConfig;
import studio.combat.sim.Simulation;

import java.util.ArrayList;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.UUID;

/** 所有局的登记处：每局一个独立的 1-tick 定时任务；局回收时取消自己的任务，不影响其他局。 */
final class SessionManager {
    static final class Entry {
        final CombatSession session;
        final DisplayStage stage;
        final PlateVisibility<TextDisplay> plates;
        BukkitTask task;

        Entry(CombatSession s, DisplayStage st, PlateVisibility<TextDisplay> pv) { session = s; stage = st; plates = pv; }

        /** 推进一 tick，再按会话状态对账名牌可见性（结束保留期不 render，所以放在 tick 之后而不是 render 里）。 */
        void tick() {
            session.tick();
            plates.sync(session.selfHiddenPlates());
        }
    }

    private final StudioCombatPlugin plugin;
    private final Map<String, Entry> sessions = new LinkedHashMap<>();
    private final BukkitPlayerPort port;
    private final ChunkTickets chunkTickets;
    final CoreCaps caps = CoreCaps.probe(Simulation.class);

    SessionManager(StudioCombatPlugin plugin) {
        this.plugin = plugin;
        this.port = new BukkitPlayerPort(plugin);
        this.chunkTickets = new ChunkTickets(plugin);
    }

    int chunkTicketsHeld() { return chunkTickets.held(); }

    Entry get(String id) { return sessions.get(id); }

    Map<String, Entry> all() { return sessions; }

    long activeCount() { return sessions.values().stream().filter(e -> e.session.state() != CombatSession.State.CLOSED).count(); }

    /** 开局；返回给发送者的多行说明。失败抛 IllegalArgumentException / EncounterException。 */
    List<String> start(String id, ScenarioSource src, Long seed, World world, double x, double y, double z) {
        return start(id, src, seed, world, x, y, z, null);
    }

    /** ai 非空时本局挂该 AI 配置快照（场景必须是配置里的 encounter 文本）；ai 为 null 与旧入口完全相同。 */
    List<String> start(String id, ScenarioSource src, Long seed, World world, double x, double y, double z, AiBundle ai) {
        return start(id, src, seed, world, x, y, z, ai, false, List.of());
    }

    List<String> start(String id, ScenarioSource src, Long seed, World world, double x, double y, double z, AiBundle ai,
                       boolean live, List<UUID> players) {
        ProjectRegistry.Project project = plugin.registry().projects().get(src.name());
        if (live && project == null) throw new IllegalArgumentException("真实战斗需要项目:遭遇战，独立场景请使用 sandbox");
        if (live && players.size() > project.rules().slots().size())
            throw new IllegalArgumentException("玩家槽位不足，没有预设槽位时请用 join 和 take");
        Map<UUID, Double> previousHealth = new LinkedHashMap<>();
        for (UUID player : players) {
            if (sessionOf(player) != null) throw new IllegalArgumentException(port.name(player) + " 已经加入战斗");
            Player p = Bukkit.getPlayer(player);
            if (p == null || p.isDead() || p.getWorld() != world) throw new IllegalArgumentException("玩家必须在战斗世界内存活");
            previousHealth.put(player, p.getHealth());
        }
        Entry old = sessions.get(id);
        if (old != null && old.session.state() != CombatSession.State.CLOSED)
            throw new IllegalArgumentException("局 " + id + " 仍在进行或保留最终帧中，先 /scb stop " + id + " force");
        StudioCombatPlugin.Settings st = plugin.settings();
        if (activeCount() >= st.maxSessions()) throw new IllegalArgumentException("同时存在的局已达上限 maxSessions=" + st.maxSessions());
        Encounter enc = EncounterLoader.load(src.json());
        double[] b = bounds(enc, x, z);
        for (Entry e : sessions.values()) {
            if (e.session.state() == CombatSession.State.CLOSED || !e.session.transform().world().equals(world.getName())) continue;
            double[] o = bounds(e.session.encounter(), e.session.transform().ox(), e.session.transform().oz());
            if (b[0] - 2 < o[2] && o[0] - 2 < b[2] && b[1] - 2 < o[3] && o[1] - 2 < b[3])
                throw new IllegalArgumentException("场地与进行中的局 " + e.session.id() + " 重叠，请换一个原点");
        }
        if (old != null) sessions.remove(id);
        evictClosed(st.keepClosed());
        DisplayStage stage = new DisplayStage(plugin, chunkTickets, world, id, b[0] - 4, b[1] - 4, b[2] + 4, b[3] + 4, plugin::warn,
                live ? project.rules() : null, project == null ? null : project.actors());
        PlateVisibility<TextDisplay> plates = new PlateVisibility<>(new BukkitPlateViewers(plugin, plugin::warn));
        stage.plates(plates);
        FxSink sink = FxSinks.create(plugin, st.fxEnabled());
        FxMap map = project == null ? plugin.fxMap() : project.fx();
        SessionConfig cfg = st.session();
        CombatSession s;
        try {
            s = live ? CombatSession.openLive(id, project, seed, world.getName(), x, y, z, stage, sink, caps, cfg, port, plugin::warn)
                    : ai == null ? CombatSession.open(id, src, seed, world.getName(), x, y, z, stage, sink, map, caps, cfg, port, plugin::warn)
                    : CombatSession.open(id, src, seed, world.getName(), x, y, z, stage, sink, map, caps, cfg, port, plugin::warn, ai, st.aiLedger());
        } catch (RuntimeException ex) {
            stage.dispose();
            throw ex;
        }
        Entry entry = new Entry(s, stage, plates);
        sessions.put(id, entry);
        s.onClosed(() -> {
            if (entry.task != null) entry.task.cancel();
            plates.releaseAll();
            plugin.getLogger().info("[" + id + "] 已回收：" + s.status().get("closeReason") + "，残留实体 " + s.residualEntities());
        });
        List<String> out = new ArrayList<>();
        try {
            for (UUID player : players) {
                String message = s.join(player);
                if (s.controlledBy(player) == null) throw new IllegalArgumentException(port.name(player) + " 无法绑定玩家槽位 " + message);
                out.add(message);
            }
            entry.task = Bukkit.getScheduler().runTaskTimer(plugin, entry::tick, 1L, 1L);
        } catch (RuntimeException ex) {
            s.cleanup("start_failed");
            sessions.remove(id);
            previousHealth.forEach(port::syncHealth);
            throw ex;
        }
        out.add("§a开局 " + id + (live ? " [live]" : " [sandbox]") + "：" + src.name() + "（" + enc.id() + "）seed " + s.seed() + "，世界 " + world.getName()
                + String.format(" 原点 (%.2f, %.2f, %.2f)", x, y, z));
        out.add("§7核心能力：" + caps.describe() + "；特效：" + sink.status() + "；区块票据 " + stage.chunkTickets());
        if (ai != null) {
            out.add("§bAI 配置 " + ai.name() + "（" + ai.cfg().id + "）指纹 #" + ai.combined() + "，encounter #" + ai.cfg().encounterHash
                    + "，账本 " + st.aiLedger().name().toLowerCase() + "；/scb status " + id + " 查看每个角色实际使用的策略");
            ai.bindings().forEach((kind, m) -> ((Map<?, ?>) m).forEach((k, v) -> out.add("§7  " + kind + "." + k + " → " + v)));
            ai.warnings().forEach(d -> out.add("§e  警告 " + d.code() + " " + d.path() + " " + d.message()));
            plugin.getLogger().info("[" + id + "] AI 配置 " + ai.name() + " #" + ai.combined() + " 种子 " + s.seed() + " 绑定 " + ai.bindings());
        }
        String ground = groundCheck(world, enc, x, y, z);
        if (ground != null) out.add(ground);
        out.add("§7玩家可 /scb join " + id + " 加入；/scb status " + id + " 查看状态");
        return out;
    }

    static double[] bounds(Encounter enc, double ox, double oz) {
        Encounter.Arena a = enc.arena();
        double hx = a.circle() ? a.radius() : a.width() / 2, hz = a.circle() ? a.radius() : a.depth() / 2;
        return new double[]{ox - hx, oz - hz, ox + hx, oz + hz};
    }

    /** 只读检查：场地内地面是否为实心、上方两格是否可通行。不改任何方块。 */
    private static String groundCheck(World w, Encounter enc, double ox, double oy, double oz) {
        double[] b = bounds(enc, ox, oz);
        int total = 0, bad = 0;
        int fy = (int) Math.floor(oy);
        for (double x = b[0]; x <= b[2]; x += 2)
            for (double z = b[1]; z <= b[3]; z += 2) {
                if (enc.arena().circle() && Math.hypot(x - ox, z - oz) > enc.arena().radius()) continue;
                total++;
                Block floor = w.getBlockAt((int) Math.floor(x), fy - 1, (int) Math.floor(z));
                Block feet = floor.getRelative(0, 1, 0), head = floor.getRelative(0, 2, 0);
                if (!floor.getType().isSolid() || !feet.isPassable() || !head.isPassable() || feet.getType() == Material.WATER) bad++;
            }
        if (bad == 0) return "§7场地检查：" + total + " 个采样点均为平地";
        return "§e场地检查：" + bad + "/" + total + " 个采样点地面不实或上方有遮挡（仅提示；本插件不会改地形，表现位置以原点高度为准）";
    }

    void stopAll(String reason) {
        for (Entry e : new ArrayList<>(sessions.values())) e.session.cleanup(reason);
    }

    void forget(String id) { sessions.remove(id); }

    private void evictClosed(int keep) {
        List<String> closed = new ArrayList<>();
        for (Map.Entry<String, Entry> e : sessions.entrySet()) if (e.getValue().session.state() == CombatSession.State.CLOSED) closed.add(e.getKey());
        for (int k = 0; k < closed.size() - Math.max(0, keep - 1); k++) sessions.remove(closed.get(k));
    }

    CombatSession sessionOf(UUID player) {
        for (Entry e : sessions.values()) if (e.session.hasParticipant(player)) return e.session;
        return null;
    }

    void playerGone(UUID player) {
        for (Entry e : sessions.values()) if (e.session.hasParticipant(player)) e.session.disconnect(player);
    }

    void playerJoined(Player player) { port.deliverPending(player); }

    void lockDamage(org.bukkit.event.entity.EntityDamageEvent event) { port.lockDamage(event); }

    boolean attack(Entity target, Player player, boolean projectile) {
        if (!(target instanceof Interaction) || !target.getScoreboardTags().contains(DisplayStage.TAG)) return false;
        var data = target.getPersistentDataContainer();
        String sid = data.get(new NamespacedKey(plugin, "session"), PersistentDataType.STRING);
        String actor = data.get(new NamespacedKey(plugin, "actor"), PersistentDataType.STRING);
        if (sid == null || !target.getScoreboardTags().contains(DisplayStage.TAG + ":" + sid)) return false;
        Entry entry = sessions.get(sid);
        if (entry == null || actor == null || !entry.stage.owns(actor, target) || player == null) return true;
        var stat = player.getAttribute(Attribute.ATTACK_DAMAGE);
        double base = stat == null ? 1 : stat.getValue();
        if (entry.session.attack(player.getUniqueId(), actor, base, projectile ? 1 : player.getAttackCooldown()) && !projectile)
            player.resetCooldown();
        return true;
    }

    void playerDied(UUID player) {
        for (Entry e : sessions.values()) if (e.session.controlledBy(player) != null) e.session.untakeAndNotify(player, "玩家死亡");
    }

    void worldUnloaded(World w) {
        for (Entry e : new ArrayList<>(sessions.values()))
            if (e.session.transform().world().equals(w.getName())) e.session.cleanup("world_unload");
    }

    boolean orphan(Entity e) {
        if (!(e instanceof Display || e instanceof Interaction) || !e.getScoreboardTags().contains(DisplayStage.TAG)) return false;
        Entry owner = sessions.get(sessionId(e));
        return owner == null || owner.session.state() == CombatSession.State.CLOSED;
    }

    private String sessionId(Entity entity) {
        for (String tag : entity.getScoreboardTags())
            if (tag.startsWith(DisplayStage.TAG + ":")) return tag.substring(DisplayStage.TAG.length() + 1);
        return "?";
    }

    /** 残留扫描：已加载区块里带本插件标签的展示实体，按局归类；不属于任何未回收局的计为孤儿。 */
    Map<String, Object> residue(boolean purge) {
        TreeMap<String, Integer> owned = new TreeMap<>(), orphan = new TreeMap<>();
        Map<String, Integer> proxyCounts = new TreeMap<>();
        int removed = 0, displays = 0, interactions = 0;
        for (World w : Bukkit.getWorlds())
            for (Entity ent : w.getEntitiesByClasses(Display.class, Interaction.class)) {
                if (!ent.getScoreboardTags().contains(DisplayStage.TAG)) continue;
                String sid = sessionId(ent);
                boolean live = !orphan(ent);
                if (live) {
                    if (ent instanceof Interaction) {
                        interactions++;
                        proxyCounts.merge(sid, 1, Integer::sum);
                    }
                    else displays++;
                }
                (live ? owned : orphan).merge(sid, 1, Integer::sum);
                if (!live && purge) { ent.remove(); removed++; }
            }
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("owned", owned);
        m.put("orphans", orphan.values().stream().mapToInt(Integer::intValue).sum());
        m.put("orphansBySession", orphan);
        m.put("liveDisplays", displays);
        m.put("liveInteractions", interactions);
        m.put("activeBossBars", sessions.values().stream().mapToInt(e -> e.stage.activeBossBars()).sum());
        m.put("fxActive", sessions.values().stream().mapToInt(e -> e.session.fx().active()).sum());
        long tasks = sessions.values().stream().filter(e -> e.task != null && !e.task.isCancelled()).count();
        m.put("activeTasks", tasks);
        m.put("taskCancelled", tasks == 0);
        if (purge) m.put("removed", removed);
        TreeMap<String, Object> perSession = new TreeMap<>();
        for (Iterator<Entry> it = sessions.values().iterator(); it.hasNext(); ) {
            Entry e = it.next();
            Map<String, Object> s = new LinkedHashMap<>();
            s.put("state", e.session.state().name().toLowerCase());
            int live = owned.getOrDefault(e.session.id(), 0);
            int proxies = proxyCounts.getOrDefault(e.session.id(), 0);
            s.put("liveEntities", live);
            s.put("liveDisplays", live - proxies);
            s.put("liveInteractions", proxies);
            s.put("activeBossBars", e.stage.activeBossBars());
            s.put("residualAfterCleanup", e.session.residualEntities());
            s.put("fxActive", e.session.fx().active());
            s.put("taskCancelled", e.task == null || e.task.isCancelled());
            s.put("lostVisuals", e.stage.lostVisuals());
            s.put("platesHiddenFromSelf", e.plates.hiddenNow());
            perSession.put(e.session.id(), s);
        }
        m.put("sessions", perSession);
        m.put("chunkTicketsHeld", chunkTickets.held());
        return m;
    }
}
