package studio.combat.paper.engine;

/**
 * 一个角色在某 tick 的可视状态（世界坐标）。
 *
 * @param action   帧动作：idle, move, cast, charge, release, recover, stunned, transition, dead
 * @param progress 当前施法阶段进度 0..1，没有时为 -1
 * @param glowRgb  受击/治疗等反馈的发光色，-1 为不发光
 * @param bodyHidden 由玩家接管时隐藏身体，只保留名牌
 */
public record ActorFrame(double x, double y, double z, float yaw, String action, double progress, boolean alive,
                         double hpFrac, String label, int glowRgb, boolean bodyHidden, int tick) {}
