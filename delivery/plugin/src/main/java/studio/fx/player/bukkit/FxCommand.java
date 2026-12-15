package studio.fx.player.bukkit;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.UUID;
import org.bukkit.Bukkit;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.command.TabExecutor;
import org.bukkit.entity.Entity;
import org.bukkit.entity.Player;
import studio.fx.player.api.FxException;
import studio.fx.player.api.FxHandle;
import studio.fx.player.format.Playback;
import studio.fx.player.runtime.EffectInstance;
import studio.fx.player.runtime.EndReason;
import studio.fx.player.runtime.PlayOptions;

/**
 * /studiofx play &lt;effect&gt; [player] [--hold] [--timeout N] [--yaw|--no-yaw]
 * /studiofx playat &lt;effect&gt; &lt;world&gt; &lt;x&gt; &lt;y&gt; &lt;z&gt; [yaw] [--hold] [--timeout N]
 * /studiofx stop &lt;instance-uuid|player|all&gt;
 * /studiofx list | effects | info &lt;effect&gt; | reload
 */
final class FxCommand implements TabExecutor {
    private final StudioFxPlugin plugin;

    FxCommand(StudioFxPlugin plugin) {
        this.plugin = plugin;
    }

    private static void msg(CommandSender s, String text) {
        s.sendMessage("[StudioFx] " + text);
    }

    @Override
    public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        if (args.length == 0) {
            return false;
        }
        try {
            switch (args[0].toLowerCase(Locale.ROOT)) {
                case "play" -> play(sender, args);
                case "playat" -> playAt(sender, args);
                case "stop" -> stop(sender, args);
                case "list" -> list(sender);
                case "effects" -> effects(sender);
                case "info" -> info(sender, args);
                case "reload" -> {
                    int stopped = plugin.stopForReload();
                    EffectRegistry r = plugin.reloadEffects();
                    msg(sender, "已停止 " + stopped + " 个运行中实例；已加载 " + r.effects().size() + " 个特效，" + r.problems().size() + " 个文件未通过校验（详见控制台）");
                }
                default -> {
                    return false;
                }
            }
        } catch (FxException e) {
            msg(sender, "失败（" + e.code() + "）：" + e.getMessage());
        } catch (IllegalArgumentException e) {
            msg(sender, "参数错误：" + e.getMessage());
        }
        return true;
    }

    private record Flags(PlayOptions options, List<String> rest) {}

    private Flags flags(String[] args, int from) {
        PlayOptions o = plugin.defaults(null);
        List<String> rest = new ArrayList<>();
        for (int i = from; i < args.length; i++) {
            switch (args[i]) {
                case "--hold" -> o = o.withUntilStopped(true);
                case "--yaw" -> o = o.withFollowYaw(true);
                case "--no-yaw" -> o = o.withFollowYaw(false);
                case "--timeout" -> {
                    if (i + 1 >= args.length) {
                        throw new IllegalArgumentException("--timeout 需要 tick 数");
                    }
                    o = o.withTimeoutTicks(Integer.parseInt(args[++i]));
                }
                default -> rest.add(args[i]);
            }
        }
        return new Flags(o, rest);
    }

    private void play(CommandSender sender, String[] args) throws FxException {
        if (args.length < 2) {
            throw new IllegalArgumentException("用法：/studiofx play <effect> [player] [--hold] [--timeout N] [--yaw|--no-yaw]");
        }
        Flags f = flags(args, 2);
        Entity caster;
        if (!f.rest().isEmpty()) {
            caster = Bukkit.getPlayerExact(f.rest().get(0));
            if (caster == null) {
                throw new IllegalArgumentException("玩家不在线：" + f.rest().get(0));
            }
        } else if (sender instanceof Player p) {
            caster = p;
        } else {
            throw new IllegalArgumentException("控制台需要指定玩家，或使用 playat");
        }
        FxHandle h = plugin.play(args[1], caster, f.options());
        msg(sender, "开始播放 " + args[1] + "，实例 " + h.id());
    }

    private void playAt(CommandSender sender, String[] args) throws FxException {
        Flags f = flags(args, 2);
        List<String> r = f.rest();
        if (args.length < 2 || r.size() < 4) {
            throw new IllegalArgumentException("用法：/studiofx playat <effect> <world> <x> <y> <z> [yaw]");
        }
        World w = Bukkit.getWorld(r.get(0));
        if (w == null) {
            throw new IllegalArgumentException("世界不存在：" + r.get(0));
        }
        float yaw = r.size() > 4 ? Float.parseFloat(r.get(4)) : 0f;
        Location at = new Location(w, Double.parseDouble(r.get(1)), Double.parseDouble(r.get(2)), Double.parseDouble(r.get(3)), yaw, 0f);
        FxHandle h = plugin.playAt(args[1], at, f.options());
        msg(sender, "开始播放 " + args[1] + "，实例 " + h.id());
    }

    private void stop(CommandSender sender, String[] args) {
        if (args.length < 2) {
            throw new IllegalArgumentException("用法：/studiofx stop <instance-uuid|player|all>");
        }
        int n;
        if (args[1].equalsIgnoreCase("all")) {
            n = plugin.manager().stopAll(EndReason.STOPPED);
        } else {
            Player p = Bukkit.getPlayerExact(args[1]);
            if (p != null) {
                n = plugin.manager().stopByKey(p.getUniqueId().toString(), EndReason.STOPPED);
            } else {
                n = plugin.manager().stop(UUID.fromString(args[1]), EndReason.STOPPED) ? 1 : 0;
            }
        }
        msg(sender, "已停止 " + n + " 个实例");
    }

    private void list(CommandSender sender) {
        msg(sender, "运行中 " + plugin.manager().size() + " 个：");
        for (EffectInstance i : plugin.manager().running()) {
            msg(sender, " " + i.id() + "  " + i.playback().key() + "  tick " + i.playbackTick() + "/" + i.playback().durationTicks()
                + "  " + i.phase() + "  实体 " + i.liveEntityCount());
        }
    }

    private void effects(CommandSender sender) {
        msg(sender, "已加载 " + plugin.effects().size() + " 个特效：");
        for (Playback p : plugin.effects().values()) {
            msg(sender, " " + p.key() + "  " + p.durationTicks() + " tick  " + p.opCount() + " 条指令  资源包 " + p.packSha1().substring(0, 10) + "…");
        }
    }

    private void info(CommandSender sender, String[] args) {
        Playback p = args.length > 1 ? plugin.effects().get(args[1]) : null;
        if (p == null) {
            throw new IllegalArgumentException("未加载的特效");
        }
        msg(sender, p.key() + "（" + p.namespace() + "），目标 " + p.minecraft() + " / 资源包格式 " + p.resourcePackFormat());
        msg(sender, " 锚点：" + (p.anchorFixed() ? "固定原点" : "施法者") + (p.followYaw() ? "，跟随朝向" : ""));
        msg(sender, " 时长 " + p.durationTicks() + " tick，超时 " + p.timeoutTicks() + " tick，实体 " + p.entities().size());
        msg(sender, " 模型：" + p.models());
        msg(sender, " 资源包 SHA-1：" + p.packSha1());
        msg(sender, " 已省略（需 Mod/无法表达，作者已确认）：" + (p.omitted().isEmpty() ? "无" : p.omitted()));
        msg(sender, " 近似（作者已确认）：" + (p.approximated().isEmpty() ? "无" : p.approximated()));
    }

    @Override
    public List<String> onTabComplete(CommandSender sender, Command command, String alias, String[] args) {
        List<String> out = new ArrayList<>();
        if (args.length == 1) {
            out.addAll(List.of("play", "playat", "stop", "list", "effects", "info", "reload"));
        } else if (args.length == 2 && List.of("play", "playat", "info").contains(args[0].toLowerCase(Locale.ROOT))) {
            out.addAll(plugin.effects().keySet());
        } else if (args.length == 2 && args[0].equalsIgnoreCase("stop")) {
            out.add("all");
            Bukkit.getOnlinePlayers().forEach(p -> out.add(p.getName()));
        } else if (args.length == 3 && args[0].equalsIgnoreCase("play")) {
            Bukkit.getOnlinePlayers().forEach(p -> out.add(p.getName()));
        } else if (args.length == 3 && args[0].equalsIgnoreCase("playat")) {
            Bukkit.getWorlds().forEach(w -> out.add(w.getName()));
        }
        String last = args[args.length - 1].toLowerCase(Locale.ROOT);
        out.removeIf(s -> !s.toLowerCase(Locale.ROOT).startsWith(last));
        return out;
    }
}
