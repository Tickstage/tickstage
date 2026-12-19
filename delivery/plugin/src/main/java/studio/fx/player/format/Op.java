package studio.fx.player.format;

public sealed interface Op {
    String[] ORDER = {"spawn", "model", "transform", "particle", "sound", "despawn"};

    record Spawn(String entity, String model, Transform transform) implements Op {}

    record Model(String entity, String model) implements Op {}

    record TransformTo(String entity, Transform transform, int duration) implements Op {}

    record Particle(String particle, ParticleKind kind, String entity, double[] offset, int count, double[] spread,
                    double speed, boolean force, double[] color, double[] toColor, double size) implements Op {}

    record Sound(String sound, String entity, String category, double volume, double pitch, double[] offset) implements Op {}

    record Despawn(String entity) implements Op {}
}
