package studio.combat.model;

import java.util.List;
import java.util.Map;

public record Encounter(String id, String name, long seed, int maxTicks, int decisionIntervalTicks, Arena arena,
                        Map<String, StatusDef> statuses, Map<String, AbilityDef> abilities, Map<String, ActorDef> templates,
                        List<ActorDef> actors, List<InputDef> inputs, Object source, Terrain terrain) {

    public Encounter(String id, String name, long seed, int maxTicks, int decisionIntervalTicks, Arena arena,
                     Map<String, StatusDef> statuses, Map<String, AbilityDef> abilities, Map<String, ActorDef> templates,
                     List<ActorDef> actors, List<InputDef> inputs, Object source) {
        this(id, name, seed, maxTicks, decisionIntervalTicks, arena, statuses, abilities, templates, actors, inputs, source, null);
    }

    public record Terrain(List<Obstacle> obstacles, int pathBudget) {
        public static final double LAYER_HEIGHT = 2.0;
        public static final int DEFAULT_PATH_BUDGET = 2048;

        public List<Obstacle> active(double floorY) {
            List<Obstacle> l = new java.util.ArrayList<>();
            for (Obstacle o : obstacles) if (o.onLayer(floorY) && (o.blocksMove() || o.blocksSight())) l.add(o);
            return l;
        }
    }

    public record Obstacle(String id, String name, Vec3 min, Vec3 max, boolean blocksMove, boolean blocksSight, String material,
                           List<String> tags) {
        public boolean onLayer(double floorY) { return min.y() < floorY + Terrain.LAYER_HEIGHT && max.y() > floorY; }
        public double top(double floorY) { return max.y() - floorY; }
    }

    public record Arena(String shape, Vec3 center, double radius, double width, double depth) {
        public boolean circle() { return "circle".equals(shape); }

        public boolean contains(Vec3 p, double margin) {
            if (circle()) return p.distXZ(center) <= radius - margin + 1e-9;
            return Math.abs(p.x() - center.x()) <= width / 2 - margin + 1e-9 && Math.abs(p.z() - center.z()) <= depth / 2 - margin + 1e-9;
        }

        public Vec3 clamp(Vec3 p, double margin) {
            double gy = center.y();
            if (circle()) {
                double r = Math.max(0, radius - margin);
                Vec3 d = p.sub(center).withY(0);
                double l = d.lenXZ();
                if (l <= r) return p.withY(gy);
                return center.add(d.mul(r / l)).withY(gy);
            }
            double hx = Math.max(0, width / 2 - margin), hz = Math.max(0, depth / 2 - margin);
            return new Vec3(Math.max(center.x() - hx, Math.min(center.x() + hx, p.x())), gy,
                    Math.max(center.z() - hz, Math.min(center.z() + hz, p.z())));
        }
    }

    public record Modifiers(double damageDealt, double damageTaken, double healingTaken, double moveSpeed) {
        public static final Modifiers NONE = new Modifiers(1, 1, 1, 1);
    }

    public record StatusDef(String id, String name, int durationTicks, int maxStacks, Integer tickEveryTicks, List<Effect> onTick,
                            Modifiers modifiers, List<String> flags, String fx) {
        public boolean has(String flag) { return flags.contains(flag); }
    }

    public record Charge(int minTicks, int maxTicks, double maxScale) {}

    public record AbilityDef(String id, String name, String target, double range, Map<String, Double> cost, int cooldownTicks,
                             int windupTicks, Charge charge, int recoveryTicks, boolean interruptible, boolean triggersGcd,
                             Map<String, String> anim, Map<String, String> fx, List<Effect> effects, List<String> tags,
                             boolean requiresSight) {
        public AbilityDef(String id, String name, String target, double range, Map<String, Double> cost, int cooldownTicks,
                          int windupTicks, Charge charge, int recoveryTicks, boolean interruptible, boolean triggersGcd,
                          Map<String, String> anim, Map<String, String> fx, List<Effect> effects, List<String> tags) {
            this(id, name, target, range, cost, cooldownTicks, windupTicks, charge, recoveryTicks, interruptible, triggersGcd, anim, fx, effects, tags, false);
        }
    }

    public record ResourceDef(double max, double start, double regenPerSecond) {}

    public record PhaseDef(String id, String name, Double hpBelow, int transitionTicks, List<String> abilities, List<Effect> onEnter,
                           String anim, String fx) {}

    public record Condition(Double selfHpBelow, Double selfHpAbove, Double targetHpBelow, Double targetHpAbove, Boolean targetCasting,
                            String targetLacksStatus, String selfLacksStatus, String selfHasStatus, double[] alliesBelow,
                            double[] enemiesNear, String phase, Integer summonsBelow, Map<String, Double> resourceAbove, Double chance,
                            Integer afterTick) {
        public static final Condition ALWAYS = new Condition(null, null, null, null, null, null, null, null, null, null, null, null, null, null, null);
    }

    public record RuleDef(String ability, String target, Condition when, String note) {}

    public record BrainDef(String policy, String focus, double rangeMin, double rangeMax, boolean dodge, int reactionTicks,
                           int reactionJitterTicks, double spread, List<RuleDef> rules) {
        public static final BrainDef DEFAULT = new BrainDef("standard", "nearest", 0, 2.5, true, 6, 4, 0, List.of());
    }

    public record ActorDef(String id, String name, String team, String role, String model, Vec3 pos, double yaw, String control,
                           List<PhaseDef> phases, double hp, Map<String, ResourceDef> resources, double moveSpeed, double radius,
                           int gcdTicks, double threatMult, List<String> abilities, BrainDef brain, Integer lifetimeTicks,
                           boolean template, List<String> tags) {}

    public record InputDef(int index, int tick, String kind, String actor, String ability, String target, Vec3 point, String op,
                           String phase, String template, Vec3 pos, String team, String control, String fx, String note,
                           Double yaw, String face, Double amount) {
        public InputDef(int index, int tick, String kind, String actor, String ability, String target, Vec3 point, String op,
                        String phase, String template, Vec3 pos, String team, String control, String fx, String note, Double yaw, String face) {
            this(index, tick, kind, actor, ability, target, point, op, phase, template, pos, team, control, fx, note, yaw, face, null);
        }

        public InputDef(int index, int tick, String kind, String actor, String ability, String target, Vec3 point, String op,
                        String phase, String template, Vec3 pos, String team, String control, String fx, String note) {
            this(index, tick, kind, actor, ability, target, point, op, phase, template, pos, team, control, fx, note, null, null);
        }
    }

    public ActorDef actor(String id) {
        for (ActorDef a : actors) if (a.id().equals(id)) return a;
        return null;
    }
}
