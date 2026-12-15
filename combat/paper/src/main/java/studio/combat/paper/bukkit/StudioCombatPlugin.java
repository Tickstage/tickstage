package studio.combat.paper.bukkit;

import org.bukkit.configuration.file.FileConfiguration;
import org.bukkit.entity.Display;
import org.bukkit.entity.Entity;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.event.entity.PlayerDeathEvent;
import org.bukkit.event.player.PlayerQuitEvent;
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
import java.nio.charset.StandardCharsets;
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

    private SessionManager sessions;
    private Settings settings;
    private FxMap fxMap = FxMap.empty("none");
    private Scenarios scenarios;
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
            Files.createDirectories(getDataFolder().toPath().resolve("exports"));
            Files.createDirectories(getDataFolder().toPath().resolve("ai"));
        } catch (IOException e) {
            getLogger().warning("无法创建数据目录：" + e);
        }
        loadSettings();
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
        reloadConfig();
        FileConfiguration c = getConfig();
        String control = c.getString("takeover.control", "scripted");
        if (!control.equals("scripted") && !control.equals("mixed")) {
            warn("takeover.control 只能是 scripted 或 mixed，已用 scripted");
            control = "scripted";
        }
        SessionConfig sc = new SessionConfig(
                Math.max(0, c.getInt("session.lingerTicks", 200)),
                Math.max(0, c.getInt("session.stopLingerTicks", 60)),
                c.getBoolean("session.record", true),
                control,
                Math.max(0, c.getDouble("takeover.leaveDistance", 8)),
                Math.max(1, c.getInt("visual.drawEveryTicks", 2)),
                Math.max(0.2, c.getDouble("visual.particleStep", 0.5)),
                Math.max(0, c.getInt("visual.actionBarEvery", 5)),
                Math.max(0, c.getInt("fx.maxActivePerSession", 8)),
                Math.max(0, c.getInt("fx.maxPlaysPerTick", 2)));
        String ledger = c.getString("ai.ledger", "summary").toLowerCase(Locale.ROOT);
        if (!ledger.equals("summary") && !ledger.equals("none")) {
            warn("ai.ledger 只能是 summary 或 none，已用 summary");
            ledger = "summary";
        }
        settings = new Settings(sc, Math.max(1, c.getInt("session.maxSessions", 4)), Math.max(1, c.getInt("session.keepClosed", 8)),
                c.getBoolean("fx.enabled", true), c.getString("fx.mapFile", "fx-map.json"), c.getStringList("encounters.extraFiles"),
                ledger.equals("none") ? SessionAi.Ledger.NONE : SessionAi.Ledger.SUMMARY, c.getBoolean("ai.installExamples", true),
                Math.max(1, c.getInt("jobs.maxPending", 4)));
        aiConfigs = new AiConfigs(getDataFolder().toPath().resolve("ai"));
        aiNames = aiConfigs.names();
        Path mapPath = getDataFolder().toPath().resolve(settings.fxMapFile());
        try {
            fxMap = FxMap.parse(Files.readString(mapPath, StandardCharsets.UTF_8), mapPath.toString());
            for (String p : fxMap.problems()) warn("fx 映射 " + mapPath.getFileName() + "：" + p);
        } catch (IOException e) {
            fxMap = FxMap.empty(mapPath + "（读取失败：" + e.getMessage() + "）");
            warn("读取 fx 映射失败，交付特效全部降级：" + e);
        }
        List<Path> extra = new ArrayList<>();
        for (String f : settings.extraFiles()) {
            Path p = Path.of(f);
            extra.add(p.isAbsolute() ? p : getDataFolder().toPath().resolve(p));
        }
        scenarios = new Scenarios(getDataFolder().toPath().resolve("encounters"), extra, getClass().getClassLoader());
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
            for (Entity e : w.getEntitiesByClass(Display.class))
                if (e.getScoreboardTags().contains(DisplayStage.TAG)) { e.remove(); n++; }
        return n;
    }

    void warn(String msg) { getLogger().warning(msg); }

    Settings settings() { return settings; }
    FxMap fxMap() { return fxMap; }
    Scenarios scenarios() { return scenarios; }
    AiConfigs aiConfigs() { return aiConfigs; }
    Jobs jobs() { return jobs; }
    List<String> aiNames() { return aiNames; }
    void aiNames(List<String> names) { aiNames = List.copyOf(names); }
    Path workDir() { return getDataFolder().toPath().resolve("work"); }
    Path exportDir() { return getDataFolder().toPath().resolve("exports"); }
    SessionManager sessions() { return sessions; }

    @EventHandler
    public void onQuit(PlayerQuitEvent e) { sessions.playerGone(e.getPlayer().getUniqueId(), "下线"); }

    @EventHandler
    public void onDeath(PlayerDeathEvent e) { sessions.playerDied(e.getEntity().getUniqueId()); }

    @EventHandler
    public void onWorldUnload(WorldUnloadEvent e) { sessions.worldUnloaded(e.getWorld()); }
}
