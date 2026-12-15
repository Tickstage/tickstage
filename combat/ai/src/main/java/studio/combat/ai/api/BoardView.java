package studio.combat.ai.api;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.json.J;

/**
 * 团队黑板的只读快照：认领（避免重复支援）、职责分工（duty -> 持有者）、队友共享的目击情报。
 * 只包含本队成员写入的内容，不含任何世界真值。
 */
public record BoardView(Map<String, Claim> claims, Map<String, String> duties,
                        Map<String, PerceivedActor> sightings, String focusTarget) {

    public static final BoardView EMPTY = new BoardView(Map.of(), Map.of(), Map.of(), null);

    public record Claim(String key, String owner, int sinceTick, int expiresTick) {
        public Map<String, Object> toJson() {
            return J.map("key", key, "owner", owner, "sinceTick", sinceTick, "expiresTick", expiresTick);
        }
    }

    public BoardView {
        claims = Map.copyOf(new TreeMap<>(claims));
        duties = Map.copyOf(new TreeMap<>(duties));
        sightings = Map.copyOf(new TreeMap<>(sightings));
    }

    /** 被别人（非 self）认领时返回认领者，否则 null。 */
    public String claimedByOther(String key, String self) {
        Claim c = claims.get(key);
        return c != null && !c.owner().equals(self) ? c.owner() : null;
    }

    public String holder(String duty) { return duties.get(duty); }

    public List<String> dutiesOf(String actorId) {
        List<String> out = new ArrayList<>();
        new TreeMap<>(duties).forEach((d, h) -> { if (h.equals(actorId)) out.add(d); });
        return out;
    }

    public long claimCount(String prefix) {
        return claims.keySet().stream().filter(k -> k.startsWith(prefix)).count();
    }

    public Map<String, Object> toJson() {
        List<Object> cl = new ArrayList<>();
        new TreeMap<>(claims).values().forEach(c -> cl.add(c.toJson()));
        List<Object> si = new ArrayList<>();
        new TreeMap<>(sightings).values().forEach(s -> si.add(s.toJson()));
        return J.map("claims", cl, "duties", new TreeMap<>(duties), "sightings", si, "focusTarget", focusTarget);
    }

    public static BoardView fromJson(Map<String, Object> m) {
        Map<String, Claim> cl = new TreeMap<>();
        for (Object o : J.arrOr(m, "claims")) {
            Map<String, Object> c = J.obj(o, "claim");
            cl.put(J.str(c, "key"), new Claim(J.str(c, "key"), J.str(c, "owner"), J.integer(c, "sinceTick", 0),
                    J.integer(c, "expiresTick", 0)));
        }
        Map<String, String> du = new TreeMap<>();
        J.objOr(m, "duties").forEach((k, v) -> du.put(k, String.valueOf(v)));
        Map<String, PerceivedActor> si = new TreeMap<>();
        for (Object o : J.arrOr(m, "sightings")) {
            PerceivedActor a = PerceivedActor.fromJson(J.obj(o, "sighting"));
            si.put(a.id(), a);
        }
        return new BoardView(cl, du, si, J.str(m, "focusTarget", null));
    }
}
