package studio.combat.ai.team;

import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.json.J;

/**
 * 角色分工：按规则把职责（tank / healer / peel / ...）分给存活成员，写入黑板；并据共享目击设定集火目标。
 * 只使用本队已知信息（队友状态 + 黑板目击），不读世界真值。
 */
public final class TeamCoordinator {

    /** duty：职责名；prefer：按顺序优先的角色；fallback：none | highestMaxHp | anyAlive。 */
    public record DutyRule(String duty, List<String> prefer, String fallback) {}

    private final List<DutyRule> rules;
    private final String focusRule;

    public TeamCoordinator(List<DutyRule> rules, String focusRule) {
        this.rules = List.copyOf(rules);
        this.focusRule = focusRule;
    }

    public static TeamCoordinator fromJson(Map<String, Object> m) {
        List<DutyRule> rules = new ArrayList<>();
        for (Object o : J.arrOr(m, "duties")) {
            Map<String, Object> d = J.obj(o, "duty");
            rules.add(new DutyRule(J.str(d, "duty"), J.strings(d, "prefer"), J.str(d, "fallback", "none")));
        }
        return new TeamCoordinator(rules, J.str(m, "focus", "none"));
    }

    /**
     * @param members 本队成员（含自己，按 id 排序）
     * @return 有变化的职责说明（用于事件日志），空表示无变化
     */
    public List<String> assign(List<PerceivedActor> members, Blackboard board) {
        Map<String, String> next = new TreeMap<>();
        List<PerceivedActor> alive = members.stream().filter(PerceivedActor::alive)
                .sorted(Comparator.comparing(PerceivedActor::id)).toList();
        for (DutyRule r : rules) {
            PerceivedActor pick = null;
            String current = board.duties().get(r.duty());
            for (String role : r.prefer()) {
                List<PerceivedActor> c = alive.stream().filter(a -> a.role().equals(role)).toList();
                if (c.isEmpty()) continue;
                // 职责稳定：现任仍合格就不换人
                pick = c.stream().filter(a -> a.id().equals(current)).findFirst().orElse(c.get(0));
                break;
            }
            if (pick == null && !alive.isEmpty()) {
                switch (r.fallback()) {
                    case "highestMaxHp" -> pick = alive.stream()
                            .max(Comparator.comparingDouble(PerceivedActor::maxHp).thenComparing(PerceivedActor::id,
                                    Comparator.reverseOrder())).orElse(null);
                    case "anyAlive" -> pick = alive.get(0);
                    default -> {}
                }
            }
            if (pick != null) next.put(r.duty(), pick.id());
        }
        List<String> changes = new ArrayList<>();
        for (var e : next.entrySet()) {
            if (!e.getValue().equals(board.duties().get(e.getKey()))) changes.add(e.getKey() + "->" + e.getValue());
        }
        for (String d : board.duties().keySet()) if (!next.containsKey(d)) changes.add(d + "->none");
        board.duties().clear();
        board.duties().putAll(next);

        String focus = switch (focusRule) {
            case "lowestHpAdd" -> board.sightings().values().stream().filter(a -> "add".equals(a.role()) && a.alive())
                    .min(Comparator.comparingDouble(PerceivedActor::hp).thenComparing(PerceivedActor::id))
                    .map(PerceivedActor::id)
                    .orElse(board.sightings().values().stream().filter(a -> "boss".equals(a.role()) && a.alive())
                            .map(PerceivedActor::id).findFirst().orElse(null));
            case "boss" -> board.sightings().values().stream().filter(a -> "boss".equals(a.role()) && a.alive())
                    .map(PerceivedActor::id).findFirst().orElse(null);
            default -> null;
        };
        if (focus != null ? !focus.equals(board.focus()) : board.focus() != null) changes.add("focus->" + focus);
        board.setFocus(focus);
        return changes;
    }
}
