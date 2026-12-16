package studio.combat.paper.bukkit;

import net.kyori.adventure.text.Component;
import net.kyori.adventure.text.event.ClickEvent;
import net.kyori.adventure.text.event.HoverEvent;
import net.kyori.adventure.text.serializer.legacy.LegacyComponentSerializer;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.command.TabExecutor;
import org.bukkit.entity.Player;
import studio.combat.json.JsonWriter;
import studio.combat.model.Diagnostic;
import studio.combat.model.EncounterException;
import studio.combat.model.EncounterLoader;
import studio.combat.paper.engine.AiBundle;
import studio.combat.paper.engine.AiConfigs;
import studio.combat.paper.engine.CombatSession;
import studio.combat.paper.engine.Jobs;
import studio.combat.paper.engine.FxMap;
import studio.combat.paper.engine.ScenarioSource;
import studio.combat.paper.engine.SessionExport;
import studio.combat.sim.ActorView;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** /studiocombat（/scb）。管理子命令需 studiocombat.admin（控制台总是允许）；玩家子命令需 studiocombat.play 且只对已加入者生效。 */
final class CombatCommand implements TabExecutor {
    private static final LegacyComponentSerializer LEGACY = LegacyComponentSerializer.legacySection();
    private static final List<String> ADMIN = List.of("start", "stop", "list", "status", "stats", "export", "verify", "forget", "scenarios", "fx",
            "residue", "reload", "ai", "jobs");
    private static final List<String> PLAY = List.of("join", "leave", "take", "untake", "skills", "cast", "release", "cancel");

    private final StudioCombatPlugin plugin;

    CombatCommand(StudioCombatPlugin plugin) { this.plugin = plugin; }

    private static void say(CommandSender s, String text) { s.sendMessage(LEGACY.deserialize(text)); }

    @Override
    public boolean onCommand(CommandSender s, Command command, String label, String[] args) {
        if (args.length == 0 || args[0].equalsIgnoreCase("help")) { help(s); return true; }
        String sub = args[0].toLowerCase(Locale.ROOT);
        String[] a = Arrays.copyOfRange(args, 1, args.length);
        try {
            if (ADMIN.contains(sub)) {
                if (!s.hasPermission("studiocombat.admin")) { say(s, "§c需要权限 studiocombat.admin"); return true; }
                admin(s, sub, a);
            } else if (PLAY.contains(sub)) {
                if (!(s instanceof Player p)) { say(s, "§c玩家子命令只能由玩家执行"); return true; }
                if (!p.hasPermission("studiocombat.play")) { say(s, "§c需要权限 studiocombat.play"); return true; }
                play(p, sub, a);
            } else {
                say(s, "§c未知子命令 " + sub + "，/scb help 查看用法");
            }
        } catch (IllegalArgumentException e) {
            say(s, "§c" + e.getMessage());
        }
        return true;
    }

    private void help(CommandSender s) {
        say(s, "§6StudioCombat 命令");
        say(s, "§e/scb start <局> <世界> <x> <y> <z> [场景] [种子]§7  控制台开局（y 为地面高度）");
        say(s, "§e/scb start <局> here [场景] [种子]§7  以执行者脚下为原点");
        say(s, "§e  …末尾加 ai:<配置名>§7  本局挂 AI 配置（数据目录 ai/<名>/<名>.runtime.json；场景省略或写 - 即用配置自带的 encounter，种子默认取配置）");
        say(s, "§e  … <项目:遭遇战> [种子] --live [--players 玩家1,玩家2] §7真实战斗，加入后会受伤或死亡");
        say(s, "§e/scb ai list | ai check <名> | jobs§7  AI 配置校验（后台）/ 后台作业");
        say(s, "§e/scb list | status <局> | stats <局> | verify <局> | fx [局] | residue [purge]");
        say(s, "§e/scb stop <局> [force] | export <局> | forget <局> | scenarios | reload [projects|fx|config]");
        say(s, "§e/scb join <局> [槽位] | leave | take <角色> [skills] | untake | skills | cast <技能|序号> [目标|@self|@here] | release | cancel");
    }

    // ================================================================== admin

    private CombatSession need(String id) {
        SessionManager.Entry e = plugin.sessions().get(id);
        if (e == null) throw new IllegalArgumentException("没有局 " + id + "，现有：" + plugin.sessions().all().keySet());
        return e.session;
    }

    private void admin(CommandSender s, String sub, String[] a) {
        switch (sub) {
            case "start" -> start(s, a);
            case "stop" -> {
                if (a.length < 1) throw new IllegalArgumentException("用法：/scb stop <局> [force]");
                say(s, "§e" + need(a[0]).stop(a.length > 1 && a[1].equalsIgnoreCase("force")));
            }
            case "list" -> {
                if (plugin.sessions().all().isEmpty()) say(s, "§7没有局");
                for (SessionManager.Entry e : plugin.sessions().all().values()) {
                    CombatSession c = e.session;
                    say(s, "§e" + c.id() + " §7" + c.state().name().toLowerCase() + "/" + c.result() + " §f" + c.source().name() + " seed " + c.seed()
                            + " tick " + c.ticksProcessed() + " " + c.transform().world()
                            + String.format(" (%.1f, %.1f, %.1f)", c.transform().ox(), c.transform().oy(), c.transform().oz())
                            + (c.ai() == null ? "" : " §bai:" + c.ai().bundle().name() + " #" + c.ai().bundle().combined()));
                }
            }
            case "status" -> dump(s, need(arg(a, 0, "status <局>")).status());
            case "stats" -> {
                var stats = need(arg(a, 0, "stats <局>")).perf();
                stats.put("residue", plugin.sessions().residue(false));
                dump(s, stats);
            }
            case "verify" -> verify(s, need(arg(a, 0, "verify <局>")));
            case "export" -> export(s, need(arg(a, 0, "export <局>")));
            case "ai" -> ai(s, a);
            case "jobs" -> dump(s, plugin.jobs().stats());
            case "forget" -> {
                CombatSession c = need(arg(a, 0, "forget <局>"));
                if (c.state() != CombatSession.State.CLOSED) throw new IllegalArgumentException("局 " + c.id() + " 尚未回收，先 stop");
                plugin.sessions().forget(c.id());
                say(s, "§7已丢弃 " + c.id() + " 的记录");
            }
            case "scenarios" -> {
                for (var e : plugin.registry().scenarios().entrySet()) {
                    String status;
                    try {
                        EncounterLoader.Result r = EncounterLoader.check(e.getValue().json(), List.of());
                        status = r.encounter() != null ? "§aok §7(" + r.encounter().id() + ", seed " + r.encounter().seed() + ")"
                                : "§c" + r.errors().size() + " 个错误：" + r.errors().get(0).code() + " " + r.errors().get(0).path();
                    } catch (RuntimeException ex) {
                        status = "§c读取失败：" + ex.getMessage();
                    }
                    say(s, "§e" + e.getKey() + " §7" + e.getValue().origin() + " " + status);
                }
            }
            case "fx" -> {
                say(s, "§6特效桥：§f" + FxSinks.create(plugin, plugin.settings().fxEnabled()).status());
                if (a.length > 0) {
                    var session = need(a[0]);
                    showFx(s, session.source().name(), session.fx().bindings());
                    dump(s, session.fx().stats());
                } else if (plugin.registry().projectEffects().isEmpty()) {
                    showFx(s, "sandbox", plugin.fxMap());
                } else {
                    plugin.registry().projectEffects().forEach((id, fx) -> showFx(s, id, fx));
                }
            }
            case "residue" -> dump(s, plugin.sessions().residue(a.length > 0 && a[0].equalsIgnoreCase("purge")));
            case "reload" -> {
                if (a.length > 1 || a.length == 1 && !List.of("projects", "fx", "config").contains(a[0]))
                    throw new IllegalArgumentException("用法 /scb reload [projects|fx|config]");
                try {
                    plugin.loadSettings();
                } catch (RuntimeException ex) {
                    say(s, "§c重载失败，原配置与进行中的对局已保留");
                    for (String problem : String.valueOf(ex.getMessage()).split("\n")) say(s, "§c" + problem);
                    return;
                }
                plugin.registry().problems().forEach(problem -> say(s, "§e" + problem));
                if (plugin.registry().problems().isEmpty())
                    say(s, "§a已回收进行中的局并重载配置、特效与 " + plugin.registry().projects().size() + " 个项目场景");
                else say(s, "§e" + StudioCombatPlugin.PARTIAL_RELOAD);
                // AI 配置每次开局都重新读取，无需缓存；在途的后台作业只读自己的快照，不受重载影响
                if (plugin.jobs().pending() > 0) say(s, "§7仍有 " + plugin.jobs().pending() + " 个后台作业在跑（只读各自的快照），完成后照常回执");
            }
            default -> {}
        }
    }

    private static void showFx(CommandSender sender, String name, FxMap map) {
        say(sender, "§6" + name + " §f" + map.entries().size() + " 条映射");
        map.entries().values().forEach(e -> say(sender, "§7  " + e.fx() + " → " + e.effect() + " @" + e.at()
                + (e.bone() == null ? "" : ":" + e.bone()) + (e.on().isEmpty() ? "" : " on " + e.on())));
    }

    private static String arg(String[] a, int i, String usage) {
        if (a.length <= i) throw new IllegalArgumentException("用法：/scb " + usage);
        return a[i];
    }

    private void start(CommandSender s, String[] args) {
        String aiName = null;
        List<String> rest0 = new ArrayList<>();
        boolean live = false;
        List<java.util.UUID> players = new ArrayList<>();
        for (int i = 0; i < args.length; i++) {
            String t = args[i];
            if (t.equals("--live")) {
                live = true;
            } else if (t.equals("--players")) {
                for (String name : arg(args, ++i, "start ... --live --players p1,p2").split(",", -1)) {
                    Player p = Bukkit.getPlayerExact(name);
                    if (p == null || players.contains(p.getUniqueId())) throw new IllegalArgumentException("玩家不在线或重复 " + name);
                    players.add(p.getUniqueId());
                }
            } else if (t.startsWith("--")) throw new IllegalArgumentException("未知选项 " + t);
            else if (t.regionMatches(true, 0, "ai:", 0, 3)) {
                if (aiName != null) throw new IllegalArgumentException("只能指定一个 ai:<配置名>");
                aiName = t.substring(3);
            } else rest0.add(t);
        }
        if (!live && !players.isEmpty()) throw new IllegalArgumentException("--players 需要 --live");
        if (live && aiName != null) throw new IllegalArgumentException("ai: 配置仅用于 sandbox");
        String[] a = rest0.toArray(new String[0]);
        if (a.length < 2) throw new IllegalArgumentException("用法：/scb start <局> <世界> <x> <y> <z> [场景] [种子]  或  /scb start <局> here [场景] [种子]");
        String id = a[0];
        if (!id.matches("[a-z0-9_-]{1,32}")) throw new IllegalArgumentException("局 id 只能用 a-z0-9_-，最长 32");
        World w;
        double x, y, z;
        int rest;
        if (a[1].equalsIgnoreCase("here")) {
            if (!(s instanceof Player p)) throw new IllegalArgumentException("控制台请写世界与坐标");
            Location l = p.getLocation();
            w = l.getWorld();
            x = l.getBlockX() + 0.5;
            y = l.getBlockY();
            z = l.getBlockZ() + 0.5;
            rest = 2;
        } else {
            if (a.length < 5) throw new IllegalArgumentException("用法：/scb start <局> <世界> <x> <y> <z> [场景] [种子]");
            w = Bukkit.getWorld(a[1]);
            if (w == null) throw new IllegalArgumentException("世界 " + a[1] + " 未加载，可用：" + Bukkit.getWorlds().stream().map(World::getName).toList());
            x = num(a[2]);
            y = num(a[3]);
            z = num(a[4]);
            rest = 5;
        }
        Long seed = null;
        if (a.length > rest + 1 && !a[rest + 1].equalsIgnoreCase("default")) {
            try { seed = Long.parseLong(a[rest + 1]); } catch (NumberFormatException e) { throw new IllegalArgumentException("种子必须是整数"); }
        }
        if (aiName != null) {
            startAi(s, id, w, x, y, z, a.length > rest && !a[rest].equals("-") ? a[rest] : null, seed, aiName);
            return;
        }
        String scenario = a.length > rest ? a[rest] : "prism-choir";
        if (a.length > rest + 2) throw new IllegalArgumentException("开局参数过多");
        ScenarioSource src = plugin.registry().resolve(scenario);
        if (live && !plugin.registry().projects().containsKey(scenario) && players.isEmpty()) {
            live = false;
            say(s, "§e独立场景没有项目元数据，按 sandbox 运行，不会造成真实伤害");
        }
        try {
            for (String line : plugin.sessions().start(id, src, seed, w, x, y, z, null, live, players)) say(s, line);
        } catch (EncounterException e) {
            say(s, "§c场景 " + scenario + " 校验失败（" + e.diagnostics().size() + " 条）：");
            for (Diagnostic d : e.diagnostics().stream().limit(8).toList())
                say(s, "§c  " + d.code() + " " + d.path() + " " + d.message() + (d.hint() != null ? " §7(" + d.hint() + ")" : ""));
        }
    }

    /**
     * AI 开局：配置与场景文件在后台线程读取并校验（含哈希与目录约束），主线程回执里再建局。
     * 配置有任何错误都不开局、不回退内置策略；加载期间同一局 id 被占用则拒绝。
     */
    private void startAi(CommandSender s, String id, World w, double x, double y, double z, String scenario, Long seed, String aiName) {
        SessionManager.Entry old = plugin.sessions().get(id);
        if (old != null && old.session.state() != CombatSession.State.CLOSED)
            throw new IllegalArgumentException("局 " + id + " 仍在进行或保留最终帧中，先 /scb stop " + id + " force");
        String worldName = w.getName();
        record Prepared(AiBundle ai, ScenarioSource src) {}
        long job = submit(s, "AI 开局 " + id + " (" + aiName + ")", List.of("start:" + id), () -> {
            AiBundle b = plugin.aiConfigs().load(aiName);
            return new Prepared(b, scenario == null ? b.scenario() : plugin.registry().resolve(scenario));
        }, d -> {
            if (d.error() instanceof AiConfigs.Invalid inv) {
                reply(s, "§cAI 配置 " + aiName + " 无效（" + inv.errors.size() + " 条），未开局，也不会回退到内置策略：");
                for (Diagnostic g : inv.errors.stream().limit(8).toList())
                    reply(s, "§c  " + g.code() + " " + g.path() + " " + g.message() + (g.hint() != null ? " §7(" + g.hint() + ")" : ""));
                return;
            }
            if (d.error() != null) { reply(s, "§cAI 开局失败：" + d.error()); return; }
            World now = Bukkit.getWorld(worldName);
            if (now == null) { reply(s, "§c世界 " + worldName + " 已卸载，未开局"); return; }
            try {
                for (String line : plugin.sessions().start(id, d.value().src(), seed, now, x, y, z, d.value().ai())) reply(s, line);
            } catch (EncounterException e) {
                reply(s, "§c场景校验失败：" + e.getMessage());
            } catch (IllegalArgumentException e) {
                reply(s, "§c" + e.getMessage());
            }
        });
        say(s, "§7已在后台读取并校验 AI 配置 " + aiName + "（作业 #" + job + "），完成后在此回执并开局");
    }

    private void ai(CommandSender s, String[] a) {
        String op = arg(a, 0, "ai list | ai check <名>");
        switch (op) {
            case "list" -> {
                submit(s, "AI 配置列表", List.of("ai:list"), () -> {
                    List<String> lines = new ArrayList<>();
                    List<String> names = plugin.aiConfigs().names();
                    for (String n : names) {
                        try {
                            AiBundle b = plugin.aiConfigs().load(n);
                            lines.add("§e" + n + " §aok §7" + b.cfg().id + " #" + b.combined() + " encounter " + b.cfg().encounter.id()
                                    + " seed " + b.cfg().seed + (b.warnings().isEmpty() ? "" : " §e" + b.warnings().size() + " 条警告"));
                        } catch (AiConfigs.Invalid e) {
                            lines.add("§e" + n + " §c" + e.errors.size() + " 个错误：" + e.errors.get(0).code() + " " + e.errors.get(0).path());
                        }
                    }
                    if (names.isEmpty()) lines.add("§7" + plugin.aiConfigs().dir() + " 下没有 <名>/<名>.runtime.json");
                    plugin.aiNames(names);
                    return lines;
                }, d -> {
                    if (d.error() != null) reply(s, "§c读取失败：" + d.error());
                    else d.value().forEach(l -> reply(s, l));
                });
            }
            case "check" -> {
                String name = arg(a, 1, "ai check <名>");
                submit(s, "AI 配置校验 " + name, List.of("ai:check:" + name), () -> plugin.aiConfigs().load(name), d -> {
                    if (d.error() instanceof AiConfigs.Invalid inv) {
                        reply(s, "§c" + name + " 无效（" + inv.errors.size() + " 条）：");
                        for (Diagnostic g : inv.errors.stream().limit(12).toList())
                            reply(s, "§c  " + g.code() + " " + g.path() + " " + g.message() + (g.hint() != null ? " §7(" + g.hint() + ")" : ""));
                        return;
                    }
                    if (d.error() != null) { reply(s, "§c读取失败：" + d.error()); return; }
                    AiBundle b = d.value();
                    reply(s, "§a" + name + " ok §7" + b.cfg().id + " 指纹 #" + b.combined() + "，encounter " + b.cfg().encounter.id() + " #"
                            + b.cfg().encounterHash + "（" + b.encounterPath() + "），默认种子 " + b.cfg().seed);
                    b.bindings().forEach((kind, m) -> ((Map<?, ?>) m).forEach((k, v) -> reply(s, "§7  " + kind + "." + k + " → " + v)));
                    b.sha256().forEach((f, h) -> reply(s, "§8  " + f + " sha256 " + h.substring(0, 16) + "…"));
                    b.warnings().forEach(g -> reply(s, "§e  警告 " + g.code() + " " + g.path() + " " + g.message()));
                });
            }
            default -> throw new IllegalArgumentException("用法：/scb ai list | ai check <名>");
        }
    }

    /** 提交后台作业；冲突或已满时把原因告诉发送者。 */
    private <T> long submit(CommandSender s, String what, List<String> keys, Jobs.Work<T> work, java.util.function.Consumer<Jobs.Done<T>> done) {
        try {
            return plugin.jobs().submit(what, keys, work, done);
        } catch (Jobs.Busy e) {
            throw new IllegalArgumentException(e.getMessage());
        }
    }

    /** 回执：发送者已下线就只记日志。只在主线程调用。 */
    private void reply(CommandSender s, String text) {
        if (s instanceof Player p && !p.isOnline()) {
            plugin.getLogger().info("(回执给已下线的 " + p.getName() + ") " + text.replaceAll("§.", ""));
            return;
        }
        say(s, text);
    }

    private static String sessionKey(CombatSession c) { return "session:" + c.id() + "#" + c.serial(); }

    /** 校验：主线程只拍快照（运行中的局按当前 tick 截断），整局复演在后台线程。 */
    private void verify(CommandSender s, CombatSession c) {
        long t0 = System.nanoTime();
        SessionExport snap = c.snapshot();
        double snapMs = (System.nanoTime() - t0) / 1e6;
        java.nio.file.Path work = plugin.workDir();
        long job = submit(s, "verify " + c.id(), List.of(sessionKey(c)), () -> snap.verify(work), d -> {
            if (d.error() != null) { reply(s, "§c校验失败：" + d.error()); return; }
            reply(s, "§6[verify " + c.id() + " 作业 #" + d.id() + "，后台 " + Math.round(d.ms()) + " ms]");
            for (Map.Entry<String, Object> e : d.value().entrySet()) {
                Object v = e.getValue();
                reply(s, "§e" + e.getKey() + "§7: §f" + (v instanceof Map || v instanceof List ? JsonWriter.write(v) : String.valueOf(v)));
            }
        });
        say(s, String.format("§7已排队校验 %s（作业 #%d，主线程快照 %.2f ms，tick %d），复演在后台进行，完成后回执", c.id(), job, snapMs, snap.ticks()));
    }

    private static double num(String v) {
        try { return Double.parseDouble(v); } catch (NumberFormatException e) { throw new IllegalArgumentException("坐标必须是数字：" + v); }
    }

    /**
     * 导出：主线程只拍快照；序列化、复演校验和写文件都在后台线程，完成后回执文件清单、字节数与校验结论。
     * 同一局同时只允许一个导出/校验；同名导出（同 id/场景/种子）正在写时拒绝。
     */
    private void export(CommandSender s, CombatSession c) {
        if (c.state() == CombatSession.State.RUNNING) throw new IllegalArgumentException("本局仍在运行，先 stop 再导出");
        long t0 = System.nanoTime();
        SessionExport snap = c.snapshot();
        double snapMs = (System.nanoTime() - t0) / 1e6;
        Path dir = plugin.exportDir();
        long job = submit(s, "export " + c.id(), List.of(sessionKey(c), "export:" + snap.base()), () -> snap.writeTo(dir), d -> {
            if (d.error() != null) { reply(s, "§c导出失败：" + d.error()); return; }
            SessionExport.Written w = d.value();
            reply(s, "§a已导出 " + w.files().size() + " 个文件（" + w.bytes() + " 字节）到 " + dir + "（作业 #" + d.id() + "，后台 " + Math.round(w.ms()) + " ms）");
            for (String f : w.files()) reply(s, "§7  " + f);
            if (w.files().stream().noneMatch(k -> k.endsWith(".replay.json"))) reply(s, "§e没有回放：session.record=false 或本局一个 tick 也没跑");
            Map<String, Object> v = w.verify();
            reply(s, "§6重演类型：§f" + snap.rerunMode() + "（" + v.get("note") + "）§6，复演一致：" + (Boolean.TRUE.equals(v.get("match")) ? "§atrue" : "§cfalse")
                    + (v.get("refused") != null ? " §c" + v.get("refused") : ""));
            if (!snap.rerunMode().equals("irreproducible")) {
                if (snap.cliCommand() != null) reply(s, "§7CLI：" + snap.cliCommand());
                if (snap.studioAiCommand() != null) reply(s, "§7studio-ai 对照（在导出目录执行）：" + snap.studioAiCommand());
                reply(s, "§7离线（任意 tick 终止点均可，在导出目录执行）：" + snap.offlineCommand());
            }
        });
        say(s, String.format("§7已排队导出 %s（作业 #%d，主线程快照 %.2f ms），序列化/复演/写文件在后台进行，完成后回执", c.id(), job, snapMs));
    }

    private static void dump(CommandSender s, Map<String, Object> m) {
        for (Map.Entry<String, Object> e : m.entrySet()) {
            Object v = e.getValue();
            String text = v instanceof Map || v instanceof List ? JsonWriter.write(v) : String.valueOf(v);
            say(s, "§e" + e.getKey() + "§7: §f" + text);
        }
    }

    // ================================================================== player

    private CombatSession mine(Player p) {
        CombatSession c = plugin.sessions().sessionOf(p.getUniqueId());
        if (c == null) throw new IllegalArgumentException("你没有加入任何局，/scb join <局>");
        return c;
    }

    private void play(Player p, String sub, String[] a) {
        java.util.UUID u = p.getUniqueId();
        switch (sub) {
            case "join" -> {
                CombatSession cur = plugin.sessions().sessionOf(u);
                if (cur != null) throw new IllegalArgumentException("你已在局 " + cur.id() + " 中，先 /scb leave");
                say(p, need(arg(a, 0, "join <局> [槽位]")).join(u, a.length > 1 ? a[1] : null));
            }
            case "leave" -> say(p, mine(p).leave(u, "主动退出"));
            case "take" -> say(p, mine(p).take(u, arg(a, 0, "take <角色> [skills]"), a.length > 1 && a[1].equalsIgnoreCase("skills")));
            case "untake" -> say(p, mine(p).untake(u, "主动交还"));
            case "skills" -> skills(p, mine(p));
            case "cast" -> say(p, mine(p).cast(u, arg(a, 0, "cast <技能|序号> [目标]"), a.length > 1 ? a[1] : null));
            case "release" -> say(p, mine(p).release(u));
            case "cancel" -> say(p, mine(p).cancelCast(u));
            default -> {}
        }
    }

    private void skills(Player p, CombatSession c) {
        List<CombatSession.SkillRow> rows = c.skills(p.getUniqueId());
        if (rows.isEmpty()) { say(p, "§7先 /scb take <角色>，可接管：" + c.takeable()); return; }
        say(p, "§6" + c.controlledBy(p.getUniqueId()) + " 的技能（点击施放）：");
        for (CombatSession.SkillRow r : rows) {
            String state = r.blocker() == null ? "§a就绪" : switch (r.blocker()) {
                case "cooldown" -> "§c冷却 " + r.cooldownLeft() + "t";
                case "gcd" -> "§6公共冷却 " + r.gcdLeft() + "t";
                case "resource" -> "§9资源不足";
                case "busy" -> "§7施法中";
                default -> "§8" + r.blocker();
            };
            Component line = LEGACY.deserialize("§e[" + r.index() + "] §f" + r.name() + " §7(" + r.id() + ", " + r.target()
                    + (r.range() > 0 ? ", 射程 " + r.range() : "") + (r.cost().isEmpty() ? "" : ", " + r.cost()) + (r.charge() ? ", 可蓄力" : "") + ") " + state);
            Component btn = LEGACY.deserialize(" §b[施放]").clickEvent(ClickEvent.runCommand("/scb cast " + r.id()))
                    .hoverEvent(HoverEvent.showText(Component.text("/scb cast " + r.id() + "（敌/友目标默认取准星所指，否则取最近）")));
            line = line.append(btn);
            if (r.charge()) line = line.append(LEGACY.deserialize(" §d[松手]").clickEvent(ClickEvent.runCommand("/scb release")));
            p.sendMessage(line);
        }
        p.sendMessage(LEGACY.deserialize("§7[中止] ").clickEvent(ClickEvent.runCommand("/scb cancel"))
                .append(LEGACY.deserialize("§7[交还 AI]").clickEvent(ClickEvent.runCommand("/scb untake"))));
    }

    // ================================================================== tab

    @Override
    public List<String> onTabComplete(CommandSender s, Command command, String label, String[] args) {
        List<String> out = new ArrayList<>();
        if (args.length == 1) {
            if (s.hasPermission("studiocombat.admin")) out.addAll(ADMIN);
            if (s instanceof Player && s.hasPermission("studiocombat.play")) out.addAll(PLAY);
            out.add("help");
        } else {
            String sub = args[0].toLowerCase(Locale.ROOT);
            int i = args.length - 1;
            switch (sub) {
                case "stop", "status", "stats", "export", "verify", "forget", "join", "fx" -> { if (i == 1) out.addAll(plugin.sessions().all().keySet()); }
                case "start" -> {
                    if (i == 2) { out.add("here"); Bukkit.getWorlds().forEach(w -> out.add(w.getName())); }
                    boolean here = args.length > 2 && args[2].equalsIgnoreCase("here");
                    if ((here && i == 3) || (!here && i == 6)) out.addAll(plugin.registry().scenarios().keySet());
                    if (i > (here ? 3 : 6)) out.addAll(List.of("--live", "--players"));
                    if (i >= (here ? 3 : 6)) for (String n : plugin.aiNames()) out.add("ai:" + n);
                }
                case "ai" -> {
                    if (i == 1) out.addAll(List.of("list", "check"));
                    if (i == 2 && args[1].equalsIgnoreCase("check")) out.addAll(plugin.aiNames());
                }
                case "take" -> {
                    if (s instanceof Player p && i == 1) {
                        CombatSession c = plugin.sessions().sessionOf(p.getUniqueId());
                        if (c != null) out.addAll(c.takeable());
                    }
                    if (i == 2) out.add("skills");
                }
                case "cast" -> {
                    if (s instanceof Player p) {
                        CombatSession c = plugin.sessions().sessionOf(p.getUniqueId());
                        String actor = c == null ? null : c.controlledBy(p.getUniqueId());
                        if (actor != null && i == 1) out.addAll(c.simulation().actor(actor).abilities());
                        if (actor != null && i == 2) {
                            out.add("@self");
                            out.add("@here");
                            for (ActorView v : c.simulation().actors()) if (v.alive()) out.add(v.id());
                        }
                    }
                }
                case "reload" -> { if (i == 1) out.addAll(List.of("projects", "fx", "config")); }
                case "residue" -> { if (i == 1) out.add("purge"); }
                default -> {}
            }
        }
        String prefix = args[args.length - 1].toLowerCase(Locale.ROOT);
        return out.stream().filter(x -> x.toLowerCase(Locale.ROOT).startsWith(prefix)).toList();
    }
}
