package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.List;
import java.util.Map;

/** Read-only view of one actor. Snapshot semantics are not guaranteed: read it during the callback only. */
public interface ActorView {
    String id();
    String name();
    String team();
    String role();
    String owner();
    int index();
    /** Template id for spawned actors, else null. */
    String template();
    int spawnTick();
    /** Tick the actor was removed (despawned summon), or -1. */
    int removedTick();
    Encounter.ActorDef def();
    Vec3 pos();
    double yaw();
    double radius();
    double hp();
    double maxHp();
    default double hpFrac() { return maxHp() <= 0 ? 0 : hp() / maxHp(); }
    double shield();
    boolean alive();
    boolean targetable();
    String phase();
    boolean transitioning();
    /** Current cast ability id or null; stage is "windup", "charge" or "recovery". */
    String castAbility();
    String castStage();
    String castTarget();
    boolean castInterruptible();
    int castStageEndTick();
    /** Ability ids usable in the current phase. */
    List<String> abilities();
    int cooldownReadyTick(String ability);
    int gcdReadyTick();
    double resource(String name);
    Map<String, Double> resources();
    boolean hasStatus(String id);
    boolean hasFlag(String flag);
    List<String> statuses();
    /** Applier of the most recent active status with the taunt flag, or null. */
    String forcedFocus();
    double moveSpeed();
    Vec3 moveTarget();
    String control();
    /** Frame action name: idle, move, cast, charge, release, recover, stunned, transition, dead. */
    String action();
}
