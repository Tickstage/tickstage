package studio.combat.model;

import java.util.List;

public sealed interface Effect {
    String type();

    record Damage(double amount, double variance, boolean onCaster, String fx) implements Effect { public String type() { return "damage"; } }
    record Heal(double amount, double variance, boolean onCaster, String fx) implements Effect { public String type() { return "heal"; } }
    record Shield(double amount, int durationTicks, boolean onCaster, String fx) implements Effect { public String type() { return "shield"; } }
    record ApplyStatus(String status, int stacks, Integer durationTicks, boolean onCaster, String fx) implements Effect { public String type() { return "status"; } }
    record Cleanse(String status, boolean onCaster) implements Effect { public String type() { return "cleanse"; } }
    record Area(String shape, String at, double radius, double innerRadius, double angleDeg, double width, double length,
                int warnTicks, String affects, Integer maxTargets, String fx, List<Effect> effects, boolean cover) implements Effect {
        public Area(String shape, String at, double radius, double innerRadius, double angleDeg, double width, double length,
                    int warnTicks, String affects, Integer maxTargets, String fx, List<Effect> effects) {
            this(shape, at, radius, innerRadius, angleDeg, width, length, warnTicks, affects, maxTargets, fx, effects, false);
        }
        public String type() { return "area"; }
    }
    record Delay(int ticks, List<Effect> effects) implements Effect { public String type() { return "delay"; } }
    record Repeat(int count, int everyTicks, List<Effect> effects) implements Effect { public String type() { return "repeat"; } }
    record Projectile(double speed, String fx, List<Effect> effects, boolean cover) implements Effect {
        public Projectile(double speed, String fx, List<Effect> effects) { this(speed, fx, effects, false); }
        public String type() { return "projectile"; }
    }
    record Spawn(String template, int count, double spread, String at, Integer lifetimeTicks) implements Effect { public String type() { return "spawn"; } }
    record Move(boolean caster, boolean toward, double distance, int ticks, String fx) implements Effect { public String type() { return "move"; } }
    record Interrupt(int lockoutTicks, String fx) implements Effect { public String type() { return "interrupt"; } }
    record Resource(String resource, double amount, boolean onCaster) implements Effect { public String type() { return "resource"; } }
    record Threat(double amount, boolean onCaster) implements Effect { public String type() { return "threat"; } }
    record Cue(String fx, String anim, boolean onCaster) implements Effect { public String type() { return "cue"; } }
}
