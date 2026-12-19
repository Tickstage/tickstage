package studio.fx.player.runtime;

public interface Anchor {
    AnchorPose pose();

    default EndReason goneReason() {
        return EndReason.CASTER_GONE;
    }

    boolean moves();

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
