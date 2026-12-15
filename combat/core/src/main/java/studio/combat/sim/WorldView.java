package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.List;
import java.util.Map;

/**
 * Read-only world queries available to policies and listeners.
 *
 * <p>The terrain queries ({@link #hasTerrain()} .. {@link #telegraphHits}) are default methods: an implementation written
 * against v1.0 keeps compiling and answers them as a flat, unobstructed arena. {@link Simulation} answers them from the
 * encounter's {@code terrain} with exactly the geometry it uses itself.
 */
public interface WorldView {
    int tick();
    Encounter encounter();
    /** Every spawned and not yet removed actor (dead bodies included), in stable processing order. */
    List<ActorView> actors();
    ActorView actor(String id);
    List<TelegraphView> telegraphs();
    /** Threat that {@code actor} holds toward others, highest first (ties by processing order). */
    Map<String, Double> threat(String actor);
    /** Legality test without side effects; null when legal. Same check the simulation applies. */
    Rejection check(String actor, Decision d);
    boolean insideArena(Vec3 p, double margin);
    Vec3 clampToArena(Vec3 p, double margin);

    record Rejection(String code, String message, String hint) {}

    // ------------------------------------------------------------------ terrain (all optional; flat defaults)

    /** True when obstacles take part in movement or sight. False means every query below has its flat answer. */
    default boolean hasTerrain() { return false; }

    /** Obstacles the simulation uses (on the walkable layer and blocking something), in document order. */
    default List<Encounter.Obstacle> obstacles() { return List.of(); }

    /** No sight-blocking obstacle crosses the XZ segment a -> b. */
    default boolean lineOfSight(Vec3 a, Vec3 b) { return true; }

    /** A body of {@code radius} at {@code body} is visible from {@code eye} (ray to its center or to either side is clear). */
    default boolean visibleFrom(Vec3 eye, Vec3 body, double radius) { return true; }

    /** {@code actor} sees {@code target}'s body (the test {@code requiresSight} abilities use at cast start and release). */
    default boolean canSee(String actor, String target) { return actor(actor) != null && actor(target) != null; }

    /** A body of {@code radius} can stand at p: inside the arena and overlapping no move-blocking obstacle. */
    default boolean walkable(Vec3 p, double radius) { return insideArena(p, radius); }

    /** Nearest point to p where a body of {@code radius} can stand (arena clamp, then push out of walls); null if none nearby. */
    default Vec3 nearestWalkable(Vec3 p, double radius) { return clampToArena(p, radius); }

    /** Where one straight walking step from -> to ends for a body of {@code radius} (stops at walls and slides along them). */
    default Vec3 sweep(Vec3 from, Vec3 to, double radius) { return clampToArena(to, radius); }

    /** The route a {@code Move} would take (the same planner the simulation runs for every move). */
    default PathResult path(Vec3 from, Vec3 to, double radius) { return PathResult.straight(from, clampToArena(to, radius)); }

    /** Whether the telegraph would hit a body of {@code radius} at p, cover included ({@link TelegraphView#touches} is shape only). */
    default boolean telegraphHits(TelegraphView t, Vec3 p, double radius) { return t.touches(p, radius); }
}
