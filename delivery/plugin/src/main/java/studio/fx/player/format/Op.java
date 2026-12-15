package studio.fx.player.format;

/** 时间线指令。同一 tick 内按 spawn → model → transform → particle → sound → despawn 执行。 */
public sealed interface Op {
    String[] ORDER = {"spawn", "model", "transform", "particle", "sound", "despawn"};

    record Spawn(String entity, String model, Transform transform) implements Op {}

    record Model(String entity, String model) implements Op {}

    /** duration 为插值时长（tick），0 表示瞬切。 */
    record TransformTo(String entity, Transform transform, int duration) implements Op {}

    /** entity 可为 null（相对锚点）。color/toColor 为 0..1 RGB，可为 null。 */
    record Particle(String particle, ParticleKind kind, String entity, double[] offset, int count, double[] spread,
                    double speed, boolean force, double[] color, double[] toColor, double size) implements Op {}

    record Sound(String sound, String entity, String category, double volume, double pitch, double[] offset) implements Op {}

    record Despawn(String entity) implements Op {}
}
