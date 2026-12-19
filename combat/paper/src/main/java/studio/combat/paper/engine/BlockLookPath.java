package studio.combat.paper.engine;

import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.Consumer;
import java.util.regex.Pattern;

public final class BlockLookPath<C, S, D, E> {
    public enum Mode {
        SNAPSHOT("snapshot"), BLOCK_DATA("blockData");

        final String key;

        Mode(String key) { this.key = key; }

        public static Mode parse(String s) {
            return s != null && s.trim().equalsIgnoreCase("blockdata") ? BLOCK_DATA : SNAPSHOT;
        }
    }

    public interface Backend<C, S, D, E> {
        String blockKey(String material);

        S snapshot(String snbt);

        E fromSnapshot(S snapshot, C at);

        D blockData(String key);

        E fromBlockData(D data, C at);
    }

    static final String ENTITY_ID = "minecraft:block_display";
    private static final Pattern KEY = Pattern.compile("[a-z0-9_.-]+:[a-z0-9_./-]+");

    private final Backend<C, S, D, E> backend;
    private final ActorPerf perf;
    private final Consumer<String> warn;
    private final String sessionId;
    private final Mode mode;
    private final Map<String, String> keys = new HashMap<>();
    private final Map<String, S> snapshots = new HashMap<>();
    private boolean snapshotOff;
    private String fallback;
    private int viaSnapshot, viaBlockData;

    public BlockLookPath(Mode mode, Backend<C, S, D, E> backend, ActorPerf perf, Consumer<String> warn, String sessionId) {
        this.mode = mode;
        this.backend = backend;
        this.perf = perf;
        this.warn = warn;
        this.sessionId = sessionId;
    }

    public static String snbt(String blockKey) {
        if (!KEY.matcher(blockKey).matches()) throw new IllegalArgumentException("不是方块注册名：" + blockKey);
        return "{id:\"" + ENTITY_ID + "\",block_state:{Name:\"" + blockKey + "\"}}";
    }

    public E spawn(String material, C at) {
        long t0 = System.nanoTime();
        String key = keys.computeIfAbsent(material, backend::blockKey);
        long t1 = perf.add(ActorPerf.Phase.BLOCK_RESOLVE, t0);
        if (mode == Mode.SNAPSHOT && !snapshotOff && KEY.matcher(key).matches()) {
            try {
                S s = snapshots.get(key);
                if (s == null) {
                    s = backend.snapshot(snbt(key));
                    snapshots.put(key, s);
                }
                long t2 = perf.add(ActorPerf.Phase.BLOCK_STATE, t1);
                E e = backend.fromSnapshot(s, at);
                perf.add(ActorPerf.Phase.BLOCK_ENTITY, t2);
                viaSnapshot++;
                return e;
            } catch (RuntimeException ex) {
                snapshotOff = true;
                fallback = ex.getClass().getSimpleName() + ": " + ex.getMessage();
                warn.accept("[" + sessionId + "] 方块外观快照路径不可用（" + fallback + "），本局改用 Bukkit BlockData");
                t1 = System.nanoTime();
            }
        }
        D data = backend.blockData(key);
        long t2 = perf.add(ActorPerf.Phase.BLOCK_STATE, t1);
        E e = backend.fromBlockData(data, at);
        perf.add(ActorPerf.Phase.BLOCK_ENTITY, t2);
        viaBlockData++;
        return e;
    }

    public Map<String, Object> report() {
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("mode", mode.key);
        m.put("viaSnapshot", viaSnapshot);
        m.put("viaBlockData", viaBlockData);
        m.put("snapshots", snapshots.size());
        if (fallback != null) m.put("fallback", fallback);
        return m;
    }
}
