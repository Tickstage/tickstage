package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.List;
import java.util.Map;

public interface WorldView {
    int tick();
    Encounter encounter();
    List<ActorView> actors();
    ActorView actor(String id);
    List<TelegraphView> telegraphs();
    Map<String, Double> threat(String actor);
    Rejection check(String actor, Decision d);
    boolean insideArena(Vec3 p, double margin);
    Vec3 clampToArena(Vec3 p, double margin);

    record Rejection(String code, String message, String hint) {}


    default boolean hasTerrain() { return false; }

    default List<Encounter.Obstacle> obstacles() { return List.of(); }

    default boolean lineOfSight(Vec3 a, Vec3 b) { return true; }

    default boolean visibleFrom(Vec3 eye, Vec3 body, double radius) { return true; }

    default boolean canSee(String actor, String target) { return actor(actor) != null && actor(target) != null; }

    default boolean walkable(Vec3 p, double radius) { return insideArena(p, radius); }

    default Vec3 nearestWalkable(Vec3 p, double radius) { return clampToArena(p, radius); }

    default Vec3 sweep(Vec3 from, Vec3 to, double radius) { return clampToArena(to, radius); }

    default PathResult path(Vec3 from, Vec3 to, double radius) { return PathResult.straight(from, clampToArena(to, radius)); }

    default boolean telegraphHits(TelegraphView t, Vec3 p, double radius) { return t.touches(p, radius); }
}
