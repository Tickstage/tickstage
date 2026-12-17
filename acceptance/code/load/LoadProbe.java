package stage.bench;

import com.destroystokyo.paper.event.server.ServerTickEndEvent;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import org.bukkit.Location;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.command.ConsoleCommandSender;
import org.bukkit.entity.ItemDisplay;
import org.bukkit.event.EventHandler;
import org.bukkit.event.Listener;
import org.bukkit.plugin.java.JavaPlugin;
import studio.fx.player.api.FxException;
import studio.fx.player.api.FxHandle;
import studio.fx.player.api.StudioFxApi;
import studio.fx.player.runtime.EndReason;
import studio.fx.player.runtime.PlayOptions;

/** Test-only player API exerciser for an otherwise empty flat loopback bench. */
public final class LoadProbe extends JavaPlugin implements Listener {
    private final List<FxHandle> handles = new ArrayList<>();
    private final StringBuilder rows = new StringBuilder();
    private StudioFxApi api;
    private World world;
    private String effect;
    private int width, duration, cycle, measure, elapsed, wave, clients;
    private boolean cancelled, running;
    private Path target;

    @Override public void onEnable() {
        api = getServer().getServicesManager().load(StudioFxApi.class);
        world = getServer().getWorlds().getFirst();
        getServer().getPluginManager().registerEvents(this, this);
        getServer().getScheduler().runTaskTimer(this, this::update, 1L, 1L);
    }

    @Override public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        if (!(sender instanceof ConsoleCommandSender) || running || args.length != 4
                || !args[0].matches("[a-z0-9_-]{1,48}") || !args[2].matches("[0148]")
                || !args[3].matches("20|1200")) return false;
        target = getDataFolder().toPath().resolve(args[0] + ".csv");
        effect = args[1];
        duration = api.effect(effect).orElseThrow().durationTicks();
        if (Files.exists(target) || duration < 6 || duration > 200 || !api.running().isEmpty()
                || world.getPlayers().size() < 2 || displays() != 0) return false;
        clients = world.getPlayers().size();
        width = Integer.parseInt(args[2]);
        measure = Integer.parseInt(args[3]);
        cycle = duration + 6;
        elapsed = 0;
        wave = 0;
        rows.setLength(0);
        rows.append("tick,serverTick,mspt,players,running,displays,wave,cancelled,nanos\n");
        running = true;
        getLogger().info("BEGIN " + target.getFileName() + " " + effect + " concurrency=" + width);
        return true;
    }

    private int displays() {
        return world.getEntitiesByClass(ItemDisplay.class).size();
    }

    private void update() {
        if (!running) return;
        try {
            int phase = elapsed % cycle;
            if (phase == 0) {
                if (!api.running().isEmpty() || displays() != 0) throw new IllegalStateException("residue");
                for (FxHandle handle : handles) {
                    if (handle.endReason() != (cancelled ? EndReason.STOPPED : EndReason.COMPLETED))
                        throw new IllegalStateException("unexpected end: " + handle.endReason());
                }
                handles.clear();
                if (elapsed >= measure + cycle * 2) {
                    running = false;
                    Files.createDirectories(target.getParent());
                    Files.writeString(target, rows, java.nio.file.StandardOpenOption.CREATE_NEW);
                    getLogger().info("COMPLETE " + target.getFileName() + " zero residue");
                    return;
                }
                wave++;
                cancelled = wave % 3 == 0;
                for (int i = 0; i < width; i++) {
                    int columns = Math.min(4, width);
                    double x = (i % columns - (columns - 1) * .5) * 3.5;
                    handles.add(api.playAt(effect, new Location(world, x, -59, -4 * (i / 4)), PlayOptions.DEFAULT));
                }
            }
            if (cancelled && phase == duration / 2) handles.forEach(FxHandle::stop);
            if (clients != world.getPlayers().size()) throw new IllegalStateException("client disconnected");
        } catch (IOException | FxException | RuntimeException ex) {
            running = false;
            handles.forEach(FxHandle::stop);
            handles.clear();
            getLogger().severe("FAILED " + target.getFileName() + " " + ex);
        }
    }

    @EventHandler public void sample(ServerTickEndEvent event) {
        if (!running || wave == 0) return;
        int tick = elapsed++ - cycle * 2;
        if (tick >= 0 && tick < measure) {
            rows.append(String.format(Locale.ROOT, "%d,%d,%.5f,%d,%d,%d,%d,%s,%d%n",
                tick, event.getTickNumber(), event.getTickDuration(), clients, api.running().size(),
                displays(), wave, cancelled, System.nanoTime()));
        }
    }
}
