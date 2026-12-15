package studio.fx.player.runtime;

import studio.fx.player.format.Op;
import studio.fx.player.format.Playback;
import studio.fx.player.format.Transform;

/**
 * 服务器侧执行接口。Bukkit 实现见 {@code BukkitBackend}；测试使用记录型实现。
 * 所有调用都在服务器主线程上发生。
 */
public interface FxBackend {
    /** 不透明的实体句柄。 */
    interface Handle {}

    /** 在锚点位置生成展示实体（初始变换、不插值）。followYaw 时实体朝向 = 锚点 yaw。 */
    Handle spawn(EffectInstance owner, Playback.EntitySpec spec, String model, Transform initial, AnchorPose pose, boolean followYaw);

    void setModel(Handle h, String model);

    /** 从客户端当前显示值插值到目标，duration=0 为瞬切。 */
    void setTransform(Handle h, Transform target, int duration);

    /** 跟随锚点移动（平滑由实现决定）。 */
    void moveTo(Handle h, AnchorPose pose, boolean followYaw);

    boolean isAlive(Handle h);

    /** 移除实体；对已移除的句柄必须是无副作用的。 */
    void remove(Handle h);

    void particle(AnchorPose pose, Op.Particle op, double[] world);

    void sound(AnchorPose pose, Op.Sound op, double[] world);
}
