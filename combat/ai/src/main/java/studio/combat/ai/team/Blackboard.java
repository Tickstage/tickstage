package studio.combat.ai.team;

import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.PerceivedActor;

/**
 * 一支队伍的共享黑板（可变，由宿主持有）。写入顺序由宿主按单位 id 排序保证确定性；
 * 策略只能通过 Decision.claims 请求认领，读到的是 BoardView 快照。
 */
public final class Blackboard {
    private final Map<String, BoardView.Claim> claims = new TreeMap<>();
    private final Map<String, String> duties = new TreeMap<>();
    private final Map<String, PerceivedActor> sightings = new TreeMap<>();
    private String focusTarget;

    public BoardView view(int tick) {
        claims.values().removeIf(c -> c.expiresTick() < tick);
        return new BoardView(claims, duties, sightings, focusTarget);
    }

    /** 应用一次决策的认领：先释放该成员旧的认领，再写入新的。 */
    public void applyClaims(String owner, int tick, Iterable<Decision.ClaimRequest> requests) {
        claims.values().removeIf(c -> c.owner().equals(owner));
        for (Decision.ClaimRequest r : requests) {
            BoardView.Claim existing = claims.get(r.key());
            if (existing != null && !existing.owner().equals(owner) && existing.expiresTick() >= tick) continue;
            claims.put(r.key(), new BoardView.Claim(r.key(), owner, tick, tick + Math.max(1, r.ttlTicks())));
        }
    }

    public void releaseAll(String owner) {
        claims.values().removeIf(c -> c.owner().equals(owner));
    }

    public void postSighting(PerceivedActor a) {
        PerceivedActor old = sightings.get(a.id());
        if (old == null || old.lastSeenTick() <= a.lastSeenTick()) sightings.put(a.id(), a.withSource("team", false));
    }

    public void forgetSightingsOlderThan(int tick) {
        sightings.values().removeIf(s -> s.lastSeenTick() < tick || !s.alive());
    }

    public Map<String, String> duties() { return duties; }

    public void setFocus(String id) { this.focusTarget = id; }

    public String focus() { return focusTarget; }

    public Map<String, PerceivedActor> sightings() { return sightings; }
}
