package studio.combat.ai.perception;

import java.util.List;
import studio.combat.ai.api.PerceivedActor;
import studio.combat.ai.api.PerceivedHazard;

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
