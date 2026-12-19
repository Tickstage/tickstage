package studio.combat.paper.engine;

import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.UUID;

public final class PlateVisibility<H> {

    public interface Viewers<H> {
        boolean hide(UUID viewer, H plate);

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

    public void bound(String actorId, H plate) {
        if (closed || actorId == null || plate == null) return;
        H old = plates.put(actorId, plate);
        if (old == plate) return;
        drop(actorId);
        reconcile(actorId);
    }

    public void unbound(String actorId) {
        if (actorId == null) return;
        drop(actorId);
        plates.remove(actorId);
    }

    public void releaseAll() {
        if (closed) return;
        for (String a : new HashSet<>(applied.keySet())) drop(a);
        plates.clear();
        want = Map.of();
        closed = true;
    }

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

    public int hiddenNow() { return applied.size(); }

    public long hides() { return hides; }

    public long shows() { return shows; }

    public boolean closed() { return closed; }

    public UUID hiddenFrom(String actorId) {
        Applied a = applied.get(actorId);
        return a == null ? null : a.viewer;
    }
}
