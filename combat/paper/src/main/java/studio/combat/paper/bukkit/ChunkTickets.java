package studio.combat.paper.bukkit;

import org.bukkit.World;
import org.bukkit.plugin.Plugin;

import java.util.HashMap;
import java.util.Map;

final class ChunkTickets {
    private final Plugin plugin;
    private final Map<String, Integer> refs = new HashMap<>();

    ChunkTickets(Plugin plugin) { this.plugin = plugin; }

    private static String key(World w, int cx, int cz) { return w.getUID() + ":" + cx + ":" + cz; }

    void acquire(World w, int cx, int cz) {
        String k = key(w, cx, cz);
        if (!refs.containsKey(k)) w.addPluginChunkTicket(cx, cz, plugin);
        refs.merge(k, 1, Integer::sum);
    }

    void release(World w, int cx, int cz) {
        String k = key(w, cx, cz);
        Integer n = refs.get(k);
        if (n == null) return;
        if (n <= 1) {
            refs.remove(k);
            w.removePluginChunkTicket(cx, cz, plugin);
        } else {
            refs.put(k, n - 1);
        }
    }

    int held() { return refs.size(); }
}
