package studio.combat.paper.engine;

import java.util.UUID;

/** 会话对真实玩家的只读查询与消息通道。会话从不修改玩家的背包、属性、位置或生命。 */
public interface PlayerPort {
    /** 玩家当前位姿；离线时返回 null。look 为单位视线向量，eyeY 为眼睛高度。 */
    Pose pose(UUID player);

    String name(UUID player);

    void message(UUID player, String text);

    void actionBar(UUID player, String text);

    record Pose(String world, double x, double y, double z, float yaw, double eyeY, double lookX, double lookY, double lookZ, boolean dead) {}
}
