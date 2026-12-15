package studio.combat.paper.engine;

import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.UUID;

/**
 * 一局内"按观察者隐藏名牌"的对账器：完整接管时只对操作者本人隐藏其角色的名牌，其他观察者不受影响。
 *
 * <p>拉取式：每 tick 由会话给出期望（角色 → 应看不到该名牌的玩家，见 {@link CombatSession#selfHiddenPlates()}），
 * 与已下发状态比较，只在有差异时调用 {@link Viewers}；状态不变的 tick 不产生任何调用。名牌实体由 Stage 在
 * 创建/补建/移除/回收时通过 {@link #bound}/{@link #unbound}/{@link #releaseAll} 告知，补建后自动对新实体重新隐藏。
 * 本类不接触 Bukkit，H 在插件里是 TextDisplay，测试里是替身。
 */
public final class PlateVisibility<H> {

    /** 只针对单个观察者的显示/隐藏。实现自行吞掉异常。 */
    public interface Viewers<H> {
        /** 对在线玩家隐藏；玩家不在线或实体已失效时返回 false（不记账）。 */
        boolean hide(UUID viewer, H plate);

        /** 恢复显示；玩家已离线时什么都不做（重连后的客户端本来就看得见）。 */
        void show(UUID viewer, H plate);
    }

    private record Applied(UUID viewer, Object plate) {}

    private final Viewers<H> viewers;
    private final Map<String, H> plates = new HashMap<>();
    private final Map<String, Applied> applied = new HashMap<>();
    private Map<String, UUID> want = Map.of();
    private boolean closed;
    private long hides, shows;

    public PlateVisibility(Viewers<H> viewers) { this.viewers = viewers; }

    /** 角色的名牌实体已创建（首次或补建）。补建时旧实体上的隐藏记录释放，期望仍在则对新实体重新隐藏。 */
    public void bound(String actorId, H plate) {
        if (closed || actorId == null || plate == null) return;
        H old = plates.put(actorId, plate);
        if (old == plate) return;
        drop(actorId);
        reconcile(actorId);
    }

    /** 角色的名牌实体已移除。 */
    public void unbound(String actorId) {
        if (actorId == null) return;
        drop(actorId);
        plates.remove(actorId);
    }

    /** 回收：释放全部隐藏记录，之后忽略一切调用。幂等。 */
    public void releaseAll() {
        if (closed) return;
        for (String a : new HashSet<>(applied.keySet())) drop(a);
        plates.clear();
        want = Map.of();
        closed = true;
    }

    /** 每 tick 调用；期望未变时直接返回。 */
    public void sync(Map<String, UUID> target) {
        if (closed || target.equals(want)) return;
        Set<String> touched = new HashSet<>(want.keySet());
        touched.addAll(target.keySet());
        want = Map.copyOf(target);
        for (String a : touched) reconcile(a);
    }

    private void reconcile(String actorId) {
        UUID w = want.get(actorId);
        H p = plates.get(actorId);
        Applied a = applied.get(actorId);
        if (a != null && a.plate == p && Objects.equals(a.viewer, w)) return;
        drop(actorId);
        if (w != null && p != null && viewers.hide(w, p)) {
            applied.put(actorId, new Applied(w, p));
            hides++;
        }
    }

    @SuppressWarnings("unchecked")
    private void drop(String actorId) {
        Applied a = applied.remove(actorId);
        if (a == null) return;
        viewers.show(a.viewer, (H) a.plate);
        shows++;
    }

    /** 当前隐藏记录数（诊断：回收后应为 0）。 */
    public int hiddenNow() { return applied.size(); }

    public long hides() { return hides; }

    public long shows() { return shows; }

    public boolean closed() { return closed; }

    /** 角色当前对谁隐藏，没有时为 null。 */
    public UUID hiddenFrom(String actorId) {
        Applied a = applied.get(actorId);
        return a == null ? null : a.viewer;
    }
}
