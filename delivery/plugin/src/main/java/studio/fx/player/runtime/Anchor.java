package studio.fx.player.runtime;

/** 特效锚点：施法者实体或固定世界坐标。 */
public interface Anchor {
    /** 当前位姿；锚点已失效时返回 null（此时用 {@link #goneReason()} 作为结束原因）。 */
    AnchorPose pose();

    default EndReason goneReason() {
        return EndReason.CASTER_GONE;
    }

    /** 是否随锚点移动（固定原点返回 false）。 */
    boolean moves();

    /** 用于按施法者批量停止/限流的键（如玩家 UUID）；固定原点返回 null。 */
    String key();

    static Anchor fixed(AnchorPose pose) {
        return new Anchor() {
            @Override
            public AnchorPose pose() {
                return pose;
            }

            @Override
            public boolean moves() {
                return false;
            }

            @Override
            public String key() {
                return null;
            }
        };
    }
}
