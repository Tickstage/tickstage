package studio.combat.paper.bukkit;

import org.bukkit.configuration.file.YamlConfiguration;
import org.bukkit.configuration.InvalidConfigurationException;
import org.bukkit.entity.Interaction;
import org.bukkit.entity.Player;
import org.bukkit.entity.Projectile;
import org.bukkit.event.EventPriority;
import org.bukkit.event.entity.EntityDamageByEntityEvent;
import org.bukkit.event.entity.EntityDamageEvent;
import org.bukkit.event.entity.ProjectileHitEvent;
import org.bukkit.event.world.EntitiesLoadEvent;
import io.papermc.paper.event.player.PrePlayerAttackEntityEvent;
import studio.combat.paper.engine.ProjectRegistry;
import org.bukkit.entity.Display;
import org.bukkit.entity.Entity;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.event.entity.PlayerDeathEvent;
import org.bukkit.event.player.PlayerQuitEvent;
import org.bukkit.event.player.PlayerJoinEvent;
import org.bukkit.event.world.WorldUnloadEvent;
import org.bukkit.plugin.java.JavaPlugin;
import studio.combat.paper.engine.AiBundle;
import studio.combat.paper.engine.AiConfigs;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.Jobs;
import studio.combat.paper.engine.Scenarios;
import studio.combat.paper.engine.SessionAi;
import studio.combat.paper.engine.SessionConfig;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Enumeration;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.concurrent.Executors;
import java.util.jar.JarEntry;
import java.util.jar.JarFile;

public final class StudioCombatPlugin extends JavaPlugin implements Listener {

    record Settings(SessionConfig session, int maxSessions, int keepClosed, boolean fxEnabled, String fxMapFile, List<String> extraFiles,
                    SessionAi.Ledger aiLedger, boolean aiInstallExamples, int jobsMaxPending) {}

    static final String PARTIAL_RELOAD = "已更新有效项目，进行中的对局继续使用开局配置。保留的旧项目仍引用旧播放 ID，"
            + "此时执行 /studiofx reload 若移除旧 ID，相关特效会降级为 unknown_effect。请先修复失败项目。";

    private SessionManager sessions;
    private final ProjectRegistry<Settings> projects = new ProjectRegistry<>();
    private AiConfigs aiConfigs;
    private Jobs jobs;
    /** Tab 补全用的配置名缓存：启用、重载和每次 /scb ai list 后刷新，补全本身不读盘。 */
    private volatile List<String> aiNames = List.of();

    @Override
    public void onEnable() {
        saveDefaultConfig();
        if (!Files.exists(getDataFolder().toPath().resolve("fx-map.json"))) saveResource("fx-map.json", false);
        try {
            Files.createDirectories(getDataFolder().toPath().resolve("encounters"));
            Files.createDirectories(getDataFolder().toPath().resolve("projects"));
            Files.createDirectories(getDataFolder().toPath().resolve("exports"));
            Files.createDirectories(getDataFolder().toPath().resolve("ai"));
        } catch (IOException e) {
            getLogger().warning("无法创建数据目录：" + e);
        }
        loadSettings();
        Settings settings = settings();
        aiConfigs = new AiConfigs(getDataFolder().toPath().resolve("ai"));
        if (settings.aiInstallExamples()) installAiExamples();
        aiNames = aiConfigs.names();
        jobs = new Jobs(Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "StudioCombat-worker");
            t.setDaemon(true);
            t.setPriority(Thread.NORM_PRIORITY - 1);
            return t;
        }), r -> {
            // 回执回到主线程的下一 tick；插件已停用时丢弃
            if (isEnabled()) getServer().getScheduler().runTask(this, r);
            else throw new IllegalStateException("plugin disabled");
        }, settings.jobsMaxPending());
        sessions = new SessionManager(this);
        getServer().getOnlinePlayers().forEach(sessions::playerJoined);
        int orphans = purgeOrphans();
        if (orphans > 0) getLogger().info("启动时清理了 " + orphans + " 个遗留的 studio_combat 展示实体");
        CombatCommand cmd = new CombatCommand(this);
        Objects.requireNonNull(getCommand("studiocombat")).setExecutor(cmd);
        Objects.requireNonNull(getCommand("studiocombat")).setTabCompleter(cmd);
        getServer().getPluginManager().registerEvents(this, this);
        getLogger().info("核心能力：" + sessions.caps.describe() + "；特效：" + FxSinks.create(this, settings.fxEnabled()).status());
    }

    @Override
    public void onDisable() {
        if (sessions != null) sessions.stopAll("plugin_disable");
        // 在途的复演/导出会被中断；文件都是先写临时文件再改名，不会留下半个文件
        if (jobs != null) jobs.shutdown(2000);
    }

    void loadSettings() {
        Path root = getDataFolder().toPath();
        YamlConfiguration c = new YamlConfiguration();
        try {
            c.load(root.resolve("config.yml").toFile());
        } catch (IOException | InvalidConfigurationException ex) {
            throw new IllegalArgumentException("config.yml " + ex.getMessage(), ex);
        }
        for (String k : List.of("session", "takeover", "fx", "jobs", "ai", "encounters", "visual"))
            if (c.contains(k) && !c.isConfigurationSection(k)) throw new IllegalArgumentException("配置段无效 " + k);
        for (String k : List.of("session.lingerTicks", "session.stopLingerTicks", "visual.actionBarEvery", "fx.maxActivePerSession",
                "fx.maxPlaysPerTick", "visual.drawEveryTicks", "session.maxSessions", "session.keepClosed", "jobs.maxPending")) {
            int min = List.of("visual.drawEveryTicks", "session.maxSessions", "session.keepClosed", "jobs.maxPending").contains(k) ? 1 : 0;
            if (c.contains(k) && (!c.isInt(k) || c.getInt(k) < min)) throw new IllegalArgumentException("配置数值无效 " + k);
        }
        for (String k : List.of("takeover.control", "fx.mapFile", "ai.ledger"))
            if (c.contains(k) && !c.isString(k)) throw new IllegalArgumentException("配置应为字符串 " + k);
        for (String k : List.of("session.record", "fx.enabled", "ai.installExamples"))
            if (c.contains(k) && !c.isBoolean(k)) throw new IllegalArgumentException("配置应为布尔值 " + k);
        for (String k : List.of("takeover.leaveDistance", "visual.particleStep"))
            if (c.contains(k) && (!(c.get(k) instanceof Number n) || !Double.isFinite(n.doubleValue())
                    || n.doubleValue() < (k.startsWith("visual") ? 0.2 : 0))) throw new IllegalArgumentException("配置数值无效 " + k);
        if (c.contains("encounters.extraFiles") && (!c.isList("encounters.extraFiles")
                || c.getList("encounters.extraFiles").stream().anyMatch(v -> !(v instanceof String))))
            throw new IllegalArgumentException("encounters.extraFiles 应为路径列表");
        String control = c.getString("takeover.control", "scripted");
        if (!control.equals("scripted") && !control.equals("mixed")) throw new IllegalArgumentException("takeover.control 无效");
        SessionConfig sc = new SessionConfig(
                Math.max(0, c.getInt("session.lingerTicks", 200)),
                Math.max(0, c.getInt("session.stopLingerTicks", 60)),
                c.getBoolean("session.record", true),
                control,
                Math.max(0, c.getDouble("takeover.leaveDistance", 8)),
                Math.max(1, c.getInt("visual.drawEveryTicks", 2)),
                Math.max(0.2, c.getDouble("visual.particleStep", 0.5)),
                Math.max(0, c.getInt("visual.actionBarEvery", 5)),
                Math.max(0, c.getInt("fx.maxActivePerSession", SessionConfig.DEFAULT_FX_ACTIVE)),
                Math.max(0, c.getInt("fx.maxPlaysPerTick", SessionConfig.DEFAULT_FX_PER_TICK)));
        String ledger = c.getString("ai.ledger", "summary").toLowerCase(Locale.ROOT);
        if (!ledger.equals("summary") && !ledger.equals("none")) throw new IllegalArgumentException("ai.ledger 无效");
        Settings settings = new Settings(sc, Math.max(1, c.getInt("session.maxSessions", 4)), Math.max(1, c.getInt("session.keepClosed", 8)),
                c.getBoolean("fx.enabled", true), c.getString("fx.mapFile", "fx-map.json"), c.getStringList("encounters.extraFiles"),
                ledger.equals("none") ? SessionAi.Ledger.NONE : SessionAi.Ledger.SUMMARY, c.getBoolean("ai.installExamples", true),
                Math.max(1, c.getInt("jobs.maxPending", 4)));
        List<Path> extra = new ArrayList<>();
        for (String f : settings.extraFiles()) {
            Path p = Path.of(f);
            extra.add(p.isAbsolute() ? p : getDataFolder().toPath().resolve(p));
        }
        Scenarios standalone = new Scenarios(root.resolve("encounters"), extra, getClass().getClassLoader());
        try {
            projects.reload(root, settings, standalone, settings.fxMapFile(), BukkitRewards::item, () -> {
                if (sessions != null) sessions.stopAll("reload");
            });
        } catch (IOException ex) {
            throw new IllegalArgumentException(ex.getMessage(), ex);
        }
        registry().problems().forEach(this::warn);
        if (jobs != null) jobs.maxPending(settings.jobsMaxPending());
        if (aiConfigs != null) aiNames = aiConfigs.names();
        if (sessions != null && !registry().problems().isEmpty()) warn(PARTIAL_RELOAD);
        else if (sessions != null && getServer().getPluginManager().isPluginEnabled("StudioFxPlayer"))
            getLogger().info("若更换了播放文件，请同步重载 StudioFxPlayer 的效果表。");
    }

    /** 把 jar 内 ai-examples/ 释放到数据目录 ai/；已存在的文件一律不覆盖。 */
    private void installAiExamples() {
        Path dir = getDataFolder().toPath().resolve("ai").toAbsolutePath().normalize();
        int n = 0;
        try (JarFile jf = new JarFile(getFile())) {
            for (Enumeration<JarEntry> en = jf.entries(); en.hasMoreElements(); ) {
                JarEntry e = en.nextElement();
                if (e.isDirectory() || !e.getName().startsWith("ai-examples/")) continue;
                Path target = AiBundle.inside(dir, e.getName().substring("ai-examples/".length()));
                if (Files.exists(target)) continue;
                Files.createDirectories(target.getParent());
                try (InputStream in = jf.getInputStream(e)) { Files.copy(in, target); }
                n++;
            }
        } catch (IOException e) {
            warn("释放 AI 示例失败：" + e);
        }
        if (n > 0) getLogger().info("已释放 " + n + " 个 AI 示例文件到 " + dir);
    }

    private int purgeOrphans() {
        int n = 0;
        for (var w : getServer().getWorlds())
            for (Entity e : w.getEntitiesByClasses(Display.class, Interaction.class))
                if (e.getScoreboardTags().contains(DisplayStage.TAG)) { e.remove(); n++; }
        return n;
    }

    void warn(String msg) { getLogger().warning(msg); }

    ProjectRegistry.Snapshot<Settings> registry() { return projects.current(); }
    Settings settings() { return registry().settings(); }
    FxMap fxMap() { return registry().fallback(); }
    AiConfigs aiConfigs() { return aiConfigs; }
    Jobs jobs() { return jobs; }
    List<String> aiNames() { return aiNames; }
    void aiNames(List<String> names) { aiNames = List.copyOf(names); }
    Path workDir() { return getDataFolder().toPath().resolve("work"); }
    Path exportDir() { return getDataFolder().toPath().resolve("exports"); }
    SessionManager sessions() { return sessions; }

    @EventHandler public void onLoad(EntitiesLoadEvent event) {
        for (Entity entity : event.getEntities()) if (sessions.orphan(entity)) entity.remove();
    }

    @EventHandler(priority = EventPriority.HIGHEST)
    public void onAttack(PrePlayerAttackEntityEvent e) {
        if (e.willAttack() && e.isCancelled()) return;
        if (sessions.attack(e.getAttacked(), e.getPlayer(), false)) e.setCancelled(true);
    }

    @EventHandler(priority = EventPriority.HIGHEST, ignoreCancelled = true)
    public void onDamage(EntityDamageEvent e) {
        if (e.getEntity() instanceof Player) sessions.lockDamage(e);
        if (e instanceof EntityDamageByEntityEvent hit && hit.getEntity() instanceof Interaction) {
            Entity source = hit.getDamager();
            boolean projectile = source instanceof Projectile;
            Player attacker = source instanceof Player p ? p : source instanceof Projectile shot && shot.getShooter() instanceof Player p ? p : null;
            if (sessions.attack(hit.getEntity(), attacker, projectile)) hit.setCancelled(true);
        }
    }

    @EventHandler(priority = EventPriority.HIGHEST, ignoreCancelled = true)
    public void onProjectile(ProjectileHitEvent e) {
        if (sessions.attack(e.getHitEntity(), e.getEntity().getShooter() instanceof Player p ? p : null, true)) {
            e.setCancelled(true);
            e.getEntity().remove();
        }
    }

    @EventHandler
    public void onQuit(PlayerQuitEvent e) { sessions.playerGone(e.getPlayer().getUniqueId()); }

    @EventHandler(priority = EventPriority.MONITOR)
    public void onJoin(PlayerJoinEvent e) { sessions.playerJoined(e.getPlayer()); }

    @EventHandler
    public void onDeath(PlayerDeathEvent e) { sessions.playerDied(e.getEntity().getUniqueId()); }

    @EventHandler
    public void onWorldUnload(WorldUnloadEvent e) { sessions.worldUnloaded(e.getWorld()); }
}
