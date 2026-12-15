package studio.acceptance;

import com.destroystokyo.paper.event.server.ServerTickEndEvent;
import com.google.gson.Gson;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.Map;
import net.kyori.adventure.text.Component;
import org.bukkit.*;
import org.bukkit.entity.Player;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.event.player.PlayerJoinEvent;
import org.bukkit.plugin.java.JavaPlugin;
import studio.fx.player.api.FxHandle;
import studio.fx.player.api.StudioFxApi;
import studio.fx.player.runtime.EndReason;
import studio.fx.player.runtime.PlayOptions;

/** Private final-acceptance server only. Uses the installed player's public API. */
public final class Director extends JavaPlugin implements Listener {
    private record Shot(String runId, String account, String effect, String packSha1, String stage,
                        double[] eye, float yaw, float pitch, float anchorYaw, int time, int lastTick) {}
    private Shot shot;
    private StudioFxApi fx;
    private World world;
    private Player viewer;
    private FxHandle handle;
    private int start;
    private boolean done;

    @Override public void onEnable() {
        try {
            shot = new Gson().fromJson(Files.readString(Path.of("shot.json")), Shot.class);
            fx = Bukkit.getServicesManager().load(StudioFxApi.class);
            if (!Bukkit.getMinecraftVersion().equals("1.21.11")
                    || !fx.effect(shot.effect).orElseThrow().resourcePackSha1().equals(shot.packSha1)) {
                throw new IllegalStateException("Wrong Minecraft or resource pack");
            }
            world = Bukkit.getWorlds().getFirst();
            world.setGameRule(GameRules.ADVANCE_TIME, false);
            world.setGameRule(GameRules.ADVANCE_WEATHER, false);
            world.setGameRule(GameRules.RANDOM_TICK_SPEED, 0);
            world.setGameRule(GameRules.SPAWN_MOBS, false);
            world.setStorm(false);
            world.setThundering(false);
            world.setFullTime(shot.time);
            world.setSpawnLocation(0, 0, 0, 0);
            if (world.getBlockAt(0, -1, 0).getType() != Material.STONE_BRICKS
                    || !world.getBlockAt(0, 0, 0).isEmpty()) {
                throw new IllegalStateException("Unexpected stage");
            }
            Bukkit.getPluginManager().registerEvents(this, this);
            Bukkit.getScheduler().runTaskTimer(this, this::advance, 1, 1);
        } catch (Exception failure) {
            fail(failure);
        }
    }

    @EventHandler public void join(PlayerJoinEvent event) {
        Player player = event.getPlayer();
        if (!player.getName().equals(shot.account) || viewer != null) {
            player.kick(Component.text("Private acceptance run"));
            return;
        }
        viewer = player;
        player.setGameMode(GameMode.SPECTATOR);
        player.teleport(new Location(world, shot.eye[0], shot.eye[1] - player.getEyeHeight(),
                shot.eye[2], shot.yaw, shot.pitch));
    }

    private void advance() {
        if (done || viewer == null || !viewer.isOnline()) return;
        try {
            // The local controller arms the shot only after a client-side in-world readiness check.
            if (start == 0 && Files.isRegularFile(Path.of("armed"))) {
                start = Bukkit.getCurrentTick() + 3;
            }
            if (start != 0 && Bukkit.getCurrentTick() == start) {
                handle = fx.playAt(shot.effect, new Location(world, 0, 0, 0, shot.anchorYaw, 0), PlayOptions.DEFAULT);
                var identity = Map.of("runId", shot.runId, "minecraft", Bukkit.getMinecraftVersion(),
                        "version", Bukkit.getVersion(), "plugin", Bukkit.getPluginManager()
                                .getPlugin("StudioFxPlayer").getPluginMeta().getVersion(),
                        "effect", handle.effectId(), "instanceId", handle.id().toString(),
                        "startTick", start, "stage", shot.stage, "packSha1", shot.packSha1);
                Files.writeString(Path.of("server.part"), new Gson().toJson(identity));
                Files.move(Path.of("server.part"), Path.of("server.json"), StandardCopyOption.ATOMIC_MOVE);
            }
        } catch (Exception failure) {
            fail(failure);
        }
    }

    @EventHandler public void endOfTick(ServerTickEndEvent event) {
        if (done || start == 0) return;
        int now = Bukkit.getCurrentTick();
        if (world.getTime() != shot.time || world.hasStorm() || !viewer.isOnline()
                || (now >= start && (handle == null
                || (!handle.isRunning() && handle.endReason() != EndReason.COMPLETED)))) {
            fail(new IllegalStateException("World, player or playback changed"));
            return;
        }
        // Ordered after this tick's world and display updates. No changes to the shipped plugin.
        viewer.sendActionBar(Component.text("ts/" + shot.runId + "/" + start + "/" + now));
        done = now - start == shot.lastTick;
    }

    private void fail(Exception cause) {
        done = true;
        getLogger().severe(cause.toString());
        try {
            Files.writeString(Path.of("director.error"), cause.toString());
        } catch (Exception ignored) {
            getLogger().severe("Could not save acceptance error");
        }
    }
}
