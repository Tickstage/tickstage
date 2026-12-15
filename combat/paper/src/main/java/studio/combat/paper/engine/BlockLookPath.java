package studio.combat.paper.engine;

import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.Consumer;
import java.util.regex.Pattern;

/**
 * 方块回退外观的实体生成路径与分项计时（Bukkit 调用在 {@link Backend} 后面，本类不依赖 Bukkit）。
 *
 * <p>默认走「实体快照」：用服务器自己的 NBT 解析与方块注册表把 {@code block_state} 解成方块状态，
 * 不经过 Bukkit {@code BlockData}。Paper 1.21.11 的 {@code CraftBlockData} 静态初始化会为全部方块状态各建一个
 * BlockData 并缓存字符串，进程内谁第一个创建 BlockData 谁付这笔一次性成本；快照路径不触发它。
 * 快照不可用（解析或创建抛异常）时本局改回 {@code createBlockData} 旧路径并告警一次；{@link Mode#BLOCK_DATA} 强制旧路径，供实机对照。
 * 说明见 {@code docs/actor-performance.md}。
 *
 * @param <C> 生成位置
 * @param <S> 实体快照
 * @param <D> Bukkit 方块数据
 * @param <E> 方块展示实体
 */
public final class BlockLookPath<C, S, D, E> {
    public enum Mode {
        SNAPSHOT("snapshot"), BLOCK_DATA("blockData");

        final String key;

        Mode(String key) { this.key = key; }

        /** {@code blockdata}（忽略大小写）强制旧路径，其余（含 null）为快照路径。 */
        public static Mode parse(String s) {
            return s != null && s.trim().equalsIgnoreCase("blockdata") ? BLOCK_DATA : SNAPSHOT;
        }
    }

    public interface Backend<C, S, D, E> {
        /** 材质名 → 方块注册名（如 {@code minecraft:end_rod}）；未知或非方块退回石头。 */
        String blockKey(String material);

        /** 由 SNBT 建实体快照（服务器 NBT 解析）。 */
        S snapshot(String snbt);

        /** 由快照建实体、配置、在 {@code at} 入世界。 */
        E fromSnapshot(S snapshot, C at);

        /** 旧路径：Bukkit BlockData。 */
        D blockData(String key);

        /** 旧路径：{@code world.spawn} 并设置方块与配置。 */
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

    /** 只含方块注册名的方块展示实体 SNBT；属性取方块默认状态，与 {@code Material.createBlockData()} 一致。 */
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

    /** 并入 {@code [actor-perf]} 的 {@code blockLook} 项。 */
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
