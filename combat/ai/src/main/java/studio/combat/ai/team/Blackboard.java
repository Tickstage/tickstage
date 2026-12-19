package studio.combat.ai.team;

import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.BoardView;
import studio.combat.ai.api.Decision;
import studio.combat.ai.api.PerceivedActor;

public final class Blackboard {
    private final Map<String, BoardView.Claim> claims = new TreeMap<>();
    private final Map<String, String> duties = new TreeMap<>();
    private final Map<String, PerceivedActor> sightings = new TreeMap<>();
    private String focusTarget;

    public BoardView view(int tick) {
        claims.values().removeIf(c -> c.expiresTick() < tick);
        return new BoardView(claims, duties, sightings, focusTarget);
    }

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
