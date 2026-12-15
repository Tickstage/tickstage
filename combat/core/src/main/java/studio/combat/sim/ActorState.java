package studio.combat.sim;

import studio.combat.model.Encounter;
import studio.combat.model.Vec3;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;

/** Mutable per-actor state owned by {@link Simulation}. Exposed to the outside only as {@link ActorView}. */
final class ActorState implements ActorView {
    final Simulation sim;
    final Encounter.ActorDef def;
    final int index;
    final String id, team, owner, template;
    final int spawnTick;
    final Rng policyRng, combatRng;
    final Scope scope;
    Scope phaseScope;

    Vec3 pos;
    double yaw;
    double hp;
    boolean alive = true, removed;
    int removedTick = -1;
    final TreeMap<String, double[]> res = new TreeMap<>(); // name -> {cur, max, regenPerTick}
    final TreeMap<String, Integer> cooldowns = new TreeMap<>();
    int gcdReady;
    int phaseIdx;
    int transitionUntil = -1;
    Cast cast;
    int lastReleaseTick = -1;
    String lastReleaseAbility;
    final List<StatusInst> statuses = new ArrayList<>();
    final List<ShieldInst> shields = new ArrayList<>();
    final TreeMap<String, Double> threat = new TreeMap<>();
    Vec3 moveDest;
    String face;
    final List<double[]> forced = new ArrayList<>(); // {dx, dz, ticksLeft}
    String control;
    boolean externalLock;
    int nextDecision;
    final TreeMap<String, Integer> summonCounter = new TreeMap<>();
    boolean movedThisTick;
    String action = "idle", actionAnim, actionAbility;
    int actionTick;
    String lastExplain;
    // pose bookkeeping (transient; not part of the digest): last tick a pose was seen / applied, sim-authority resync
    int poseSeenTick = -1, posedTick = -1;
    boolean poseMoved, poseResync;
    String lastPoseReject;
    final Map<String, double[]> stats = new TreeMap<>();
    // terrain only (unused on a flat arena): remaining waypoints of the current move, no-progress counter, who issued the move
    List<Vec3> path;
    Vec3 walkFrom;
    int stuck;
    String moveSource;

    static final class Cast {
        final Encounter.AbilityDef ability;
        final String target;
        final Vec3 point;
        final Scope scope;
        final int startTick;
        boolean external;
        String stage; // windup | charge | recovery
        int stageStart, stageEnd;

        Cast(Encounter.AbilityDef ability, String target, Vec3 point, Scope scope, int startTick) {
            this.ability = ability; this.target = target; this.point = point; this.scope = scope; this.startTick = startTick;
        }
    }

    static final class StatusInst {
        final Encounter.StatusDef def;
        final String source;
        final Scope scope;
        Scope timer;
        int stacks;
        int expires;

        StatusInst(Encounter.StatusDef def, String source, Scope scope) { this.def = def; this.source = source; this.scope = scope; }
    }

    static final class ShieldInst {
        double amount;
        final int expires;
        final String source;
        ShieldInst(double amount, int expires, String source) { this.amount = amount; this.expires = expires; this.source = source; }
    }

    ActorState(Simulation sim, Encounter.ActorDef def, int index, String id, String team, String owner, String template, Vec3 pos, double yaw,
               int spawnTick, Scope scope, long seed) {
        this.sim = sim; this.def = def; this.index = index; this.id = id; this.team = team; this.owner = owner; this.template = template;
        this.pos = pos; this.yaw = Geometry.wrapYaw(yaw); this.spawnTick = spawnTick; this.scope = scope;
        this.hp = def.hp();
        this.control = def.control() == null ? "auto" : def.control();
        this.policyRng = Rng.derive(seed, "policy:" + id);
        this.combatRng = Rng.derive(seed, "combat:" + id);
        for (Map.Entry<String, Encounter.ResourceDef> e : def.resources().entrySet())
            res.put(e.getKey(), new double[]{e.getValue().start(), e.getValue().max(), e.getValue().regenPerSecond() / 20.0});
        this.nextDecision = spawnTick;
        this.actionTick = spawnTick;
    }

    Encounter.PhaseDef phaseDef() { return def.phases().isEmpty() ? null : def.phases().get(phaseIdx); }

    double mod(int which) {
        double m = 1;
        for (StatusInst s : statuses) {
            Encounter.Modifiers md = s.def.modifiers();
            double v = switch (which) { case 0 -> md.damageDealt(); case 1 -> md.damageTaken(); case 2 -> md.healingTaken(); default -> md.moveSpeed(); };
            m *= StrictMath.pow(v, s.stacks);
        }
        return m;
    }

    boolean invulnerable() { return transitioning() || hasFlag("invulnerable"); }

    void stat(String key, double v) { stats.computeIfAbsent(key, k -> new double[1])[0] += v; }

    // ----------------------------------------------------------------- ActorView

    @Override public String id() { return id; }
    @Override public String name() { return def.name(); }
    @Override public String team() { return team; }
    @Override public String role() { return def.role(); }
    @Override public String owner() { return owner; }
    @Override public int index() { return index; }
    @Override public String template() { return template; }
    @Override public int spawnTick() { return spawnTick; }
    @Override public int removedTick() { return removedTick; }
    @Override public Encounter.ActorDef def() { return def; }
    @Override public Vec3 pos() { return pos; }
    @Override public double yaw() { return yaw; }
    @Override public double radius() { return def.radius(); }
    @Override public double hp() { return hp; }
    @Override public double maxHp() { return def.hp(); }
    @Override public double shield() { double s = 0; for (ShieldInst x : shields) s += x.amount; return s; }
    @Override public boolean alive() { return alive && !removed; }
    @Override public boolean targetable() { return alive() && !hasFlag("untargetable"); }
    @Override public String phase() { Encounter.PhaseDef p = phaseDef(); return p == null ? null : p.id(); }
    @Override public boolean transitioning() { return transitionUntil > sim.tick(); }
    @Override public String castAbility() { return cast == null ? null : cast.ability.id(); }
    @Override public String castStage() { return cast == null ? null : cast.stage; }
    @Override public String castTarget() { return cast == null ? null : cast.target; }
    @Override public boolean castInterruptible() { return cast != null && cast.ability.interruptible() && !cast.stage.equals("recovery"); }
    @Override public int castStageEndTick() { return cast == null ? -1 : cast.stageEnd; }

    @Override public List<String> abilities() {
        Encounter.PhaseDef p = phaseDef();
        return p != null && p.abilities() != null ? p.abilities() : def.abilities();
    }

    @Override public int cooldownReadyTick(String ability) { return cooldowns.getOrDefault(ability, 0); }
    @Override public int gcdReadyTick() { return gcdReady; }
    @Override public double resource(String name) { double[] r = res.get(name); return r == null ? 0 : r[0]; }

    @Override public Map<String, Double> resources() {
        TreeMap<String, Double> m = new TreeMap<>();
        for (Map.Entry<String, double[]> e : res.entrySet()) m.put(e.getKey(), e.getValue()[0]);
        return m;
    }

    @Override public boolean hasStatus(String id) { for (StatusInst s : statuses) if (s.def.id().equals(id)) return true; return false; }
    @Override public boolean hasFlag(String flag) { for (StatusInst s : statuses) if (s.def.has(flag)) return true; return false; }
    @Override public List<String> statuses() { List<String> l = new ArrayList<>(); for (StatusInst s : statuses) l.add(s.def.id()); return l; }
    @Override public String forcedFocus() {
        String f = null;
        for (StatusInst s : statuses) if (s.def.has("taunt")) f = s.source;
        return f;
    }
    @Override public double moveSpeed() { return def.moveSpeed() * mod(3); }
    @Override public Vec3 moveTarget() { return moveDest; }
    @Override public String control() { return control; }
    @Override public String action() { return action; }
}
