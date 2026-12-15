package studio.combat.paper.engine;

import studio.combat.sim.ActorView;

import java.util.List;

/**
 * 一局的表现后端（世界坐标）。实现负责实体与粒子；会话只通过这里接触世界，
 * 且本接口不提供任何改方块、伤害实体、改玩家背包或属性的操作。
 */
public interface Stage {
    /** 每 tick 渲染前调用，用于统计本 tick 新建的实体和粒子数。 */
    void beginTick();

    /** 为角色创建一次性的一组展示实体；之后只通过 {@link #updateActor} 移动和变形。 */
    void spawnActor(String id, ActorLook look, ActorFrame frame);

    void updateActor(String id, ActorFrame frame);

    void removeActor(String id);

    void particles(Fx kind, List<double[]> points, int rgb, float size, boolean force);

    void sound(String key, double[] at, float volume, float pitch);

    /** 移除本局全部实体、释放区块票据。幂等。 */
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

    /** 粒子种类（Bukkit 层映射到 org.bukkit.Particle）。 */
    enum Fx { DUST, CRIT, HEART, HAPPY, END_ROD, ENCHANT, CLOUD, FIREWORK, SMOKE, WITCH, DAMAGE, SPARK, SOUL, FLASH }
}
