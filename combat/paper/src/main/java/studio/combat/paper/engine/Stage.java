package studio.combat.paper.engine;

import studio.combat.sim.ActorView;

import java.util.List;

public interface Stage {
    void beginTick();

    void spawnActor(String id, ActorLook look, ActorFrame frame);

    void updateActor(String id, ActorFrame frame);

    void removeActor(String id);

    void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force);

    void sound(String key, double[] at, float volume, float pitch);

    void dispose();

    int liveEntities();

    default FxSink.Pose bone(String actor, String name) { return null; }
    default void syncLive(ActorView actor, ActorFrame frame, boolean controlled) {}
    default int liveInteractions() { return 0; }
    default int activeBossBars() { return 0; }
    default int chunkTickets() { return 0; }

    long entitiesCreated();

    int entitiesCreatedThisTick();

    int particlesThisTick();

    enum Fx { DUST, CRIT, HEART, HAPPY, END_ROD, ENCHANT, CLOUD, FIREWORK, SMOKE, WITCH, DAMAGE, SPARK, SOUL, FLASH }
}
