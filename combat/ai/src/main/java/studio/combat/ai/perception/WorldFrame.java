package studio.combat.ai.perception;

import java.util.List;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;

/**
 * 宿主（规则层）在某 tick 提供的「公开可观测投影」：所有单位的公开字段 + 已发布的预警。
 * 隐藏状态（冷却、阶段、仇恨、未发布技能、未来事件）不进入这里，感知层再按视野过滤。
 */
public record WorldFrame(int tick, List<PerceivedActor> actors, List<PerceivedHazard> hazards) {
    public WorldFrame {
        actors = List.copyOf(actors);
        hazards = List.copyOf(hazards);
    }

    public PerceivedActor actor(String id) {
        for (PerceivedActor a : actors) if (a.id().equals(id)) return a;
        return null;
    }
}
