package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.List;
import java.util.Map;

public interface ActorView {
    String id();
    String name();
    String team();
    String role();
    String owner();
    int index();
    String template();
    int spawnTick();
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
    String castAbility();
    String castStage();
    String castTarget();
    boolean castInterruptible();
    int castStageEndTick();
    List<String> abilities();
    int cooldownReadyTick(String ability);
    int gcdReadyTick();
    double resource(String name);
    Map<String, Double> resources();
    boolean hasStatus(String id);
    boolean hasFlag(String flag);
    List<String> statuses();
    String forcedFocus();
    double moveSpeed();
    Vec3 moveTarget();
    String control();
    String action();
}
