package studio.combat.paper.engine;

import java.util.Set;

public interface FxSink {
    boolean available();

    String status();

    Set<String> effectIds();

    Handle playAt(String effectId, String world, double x, double y, double z, float yaw, Integer timeoutTicks, String tag) throws PlayException;

    record Pose(double x, double y, double z, float yaw) {
        public Pose offset(double dy) { return new Pose(x, y + dy, z, yaw); }
    }

    default Handle play(FxMap.Entry entry, String world, Pose pose, String tag) throws PlayException {
        return playAt(entry.effect(), world, pose.x(), pose.y(), pose.z(), pose.yaw(), entry.timeoutTicks(), tag);
    }

    interface Handle {
        default void move(Pose pose) {}

        boolean running();

        void stop();
    }

    final class PlayException extends Exception {
        public final String code;

        public PlayException(String code, String message) {
            super(message);
            this.code = code;
        }
    }

    static FxSink absent(String reason) {
        return new FxSink() {
            @Override public boolean available() { return false; }
            @Override public String status() { return reason; }
            @Override public Set<String> effectIds() { return Set.of(); }
            @Override public Handle playAt(String e, String w, double x, double y, double z, float yaw, Integer t, String tag) throws PlayException {
                throw new PlayException("PLUGIN_MISSING", reason);
            }
        };
    }
}
