package studio.combat.paper;

import studio.combat.model.Vec3;

import java.util.ArrayList;
import java.util.List;

public final class StubSim {
    public final List<Object[]> poses = new ArrayList<>();
    public int closes;

    public void submitPose(int tick, String actorId, Vec3 pos, double yawDeg) { poses.add(new Object[]{tick, actorId, pos, yawDeg}); }

    public void close() { closes++; }
}
