package studio.combat.sim;

import studio.combat.ai.Policies;
import studio.combat.model.Diagnostic;
import studio.combat.model.Effect;
import studio.combat.model.Encounter;
import studio.combat.model.Schema;
import studio.combat.model.Vec3;

import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.PriorityQueue;
import java.util.TreeMap;

/**
 * Deterministic fixed-step encounter simulation (20 tick/s). One instance = one run; not thread-safe, but any number
 * of instances may run in parallel over the same {@link Encounter}.
 *
 * <p>Order inside tick t: (0) poses due at t, by (tick, submission order); (1) external inputs due at t, by (tick,
 * submission order); (2) scheduled jobs due at t, by (tick, schedule sequence); (3) resource regeneration; (4) decisions
 * of idle actors in processing order; (5) movement, then body separation; (6) cancelled-telegraph cleanup; (7) end check;
 * (8) frame/digest. Every event emitted while processing tick t carries tick t, and the frame for t is the state after all of it.
 *
 * <p>{@link #close()} ends the session at any time: nothing runs, fires or stays scheduled afterwards.
 */
public final class Simulation implements WorldView, AutoCloseable {
    public static final double RELEASE_LEASH = 1.5;
    public static final double TURN_DEG_PER_TICK = 30;
    /** Under forced motion, stun, root or a phase transition a pose may only turn the actor: XZ must stay within this. */
    public static final double POSE_HOLD_TOLERANCE = 0.05;
    /** After such a refusal, the next pose must land within this XZ distance of the simulated position. */
    public static final double POSE_RESYNC_TOLERANCE = 1.0;

    private final Encounter enc;
    private final SimOptions opts;
    /** Null on a flat arena: every terrain branch below is then skipped and the v1.0 statements run unchanged. */
    private final TerrainMap terrain;
    private final long seed;
    private final Scope root;
    private final List<ActorState> actors = new ArrayList<>();
    private final Map<String, ActorState> byId = new HashMap<>();
    private final List<ActorView> actorViews = Collections.unmodifiableList(actors);
    private final PriorityQueue<Job> jobs = new PriorityQueue<>();
    private final PriorityQueue<Pending> inputs = new PriorityQueue<>();
    private final PriorityQueue<PendingPose> poses = new PriorityQueue<>();
    private final List<Tele> telegraphs = new ArrayList<>();
    private final List<Proj> projectiles = new ArrayList<>();
    private final List<CombatListener> listeners = new ArrayList<>();
    private final Map<String, DecisionPolicy> policies = new HashMap<>();
    private final List<Diagnostic> rejections = new ArrayList<>();
    private final TreeMap<String, Integer> directorSpawns = new TreeMap<>();
    private int rejectionCount;
    private long jobSeq, eventSeq, scopeSeq, inputSeq, objSeq, poseSeq;
    private int tick;
    private boolean finished;
    private boolean constructing, stepping, closing, midTick;
    /** False while a tick is being processed and not yet chained into the digest (also after a callback threw mid-tick). */
    private boolean committed = true;
    private String closeReason;
    private CloseReport closeReport;
    private Outcome outcome;
    private long chain = 0xcbf29ce484222325L;

    private record Job(int tick, long seq, Scope scope, Runnable action) implements Comparable<Job> {
        public int compareTo(Job o) { return tick != o.tick ? Integer.compare(tick, o.tick) : Long.compare(seq, o.seq); }
    }

    private record Pending(Input input, long seq, boolean fromEncounter) implements Comparable<Pending> {
        public int compareTo(Pending o) {
            return input.tick() != o.input.tick() ? Integer.compare(input.tick(), o.input.tick()) : Long.compare(seq, o.seq);
        }
    }

    private record PendingPose(Pose pose, long seq, boolean fromEncounter) implements Comparable<PendingPose> {
        public int compareTo(PendingPose o) {
            return pose.tick() != o.pose.tick() ? Integer.compare(pose.tick(), o.pose.tick()) : Long.compare(seq, o.seq);
        }
    }

    private record Tele(TelegraphView view, Scope scope) {}

    private record Proj(long id, String caster, Scope scope, int arrive) {}

    /** Execution context of an effect list. */
    private record Ctx(ActorState caster, ActorState target, Vec3 point, double scale, Scope scope, String ability, String hitFx) {
        Ctx with(ActorState t, Scope s) { return new Ctx(caster, t, point, scale, s, ability, hitFx); }
    }

    public Simulation(Encounter encounter) { this(encounter, SimOptions.defaults()); }

    public Simulation(Encounter encounter, SimOptions options) {
        this.enc = encounter;
        this.opts = options;
        this.seed = options.seed() != null ? options.seed() : encounter.seed();
        this.root = new Scope(scopeSeq++, null, "encounter");
        this.terrain = TerrainMap.of(encounter);
        for (Encounter.ActorDef d : encounter.actors()) spawn(d, d.id(), d.team(), null, null, d.pos(), d.yaw(), null, false);
        constructing = true;
        for (Encounter.InputDef in : encounter.inputs()) {
            if (in.kind().equals("pose")) submitPose(in.tick(), in.actor(), in.point(), in.yaw() == null ? Double.NaN : in.yaw());
            else submit(toInput(in));
        }
        constructing = false;
    }

    private static Input toInput(Encounter.InputDef in) {
        if (in.kind().equals("external_damage"))
            return Input.externalDamage(in.tick(), in.actor(), in.target(), in.amount(), in.note());
        if (in.kind().equals("director"))
            return new Input(in.tick(), in.actor(), null,
                    new Input.Director(in.op(), in.actor(), in.phase(), in.template(), in.pos(), in.team(), in.control(), in.fx()), in.note());
        String note = in.note() == null ? "input" : in.note();
        Decision d = switch (in.kind()) {
            case "cast" -> new Decision.Cast(in.ability(), in.target(), in.point(), note);
            case "move" -> new Decision.Move(in.point(), in.face(), note);
            case "release" -> new Decision.Release(note);
            case "stop" -> new Decision.Stop(note);
            default -> new Decision.Hold(in.face(), note);
        };
        return new Input(in.tick(), in.actor(), d, null, in.note());
    }

    // ================================================================== public API

    /** Ignored after {@link #close()}. */
    public void addListener(CombatListener l) { if (!closing) listeners.add(l); }

    /** Replace the brain of one actor (works for actors spawned later too, by id). Ignored after {@link #close()}. */
    public void setPolicy(String actorId, DecisionPolicy p) { if (!closing) policies.put(actorId, p); }

    /** Queue an external input. Inputs for a past tick are rejected when processed. Ignored after {@link #close()}. */
    public void submit(Input in) { if (!closing) inputs.add(new Pending(in, inputSeq++, constructing)); }

    /**
     * Queue an externally authoritative position and yaw (degrees, any finite value; wrapped) for a scripted or mixed
     * actor, applied at the start of {@code tick} before that tick's inputs. Only XZ is used ({@code pos.y} is projected
     * onto the arena floor); a pose within an actor radius of the edge is clamped inside. The pose holds for that tick
     * only: no walking, body separation or automatic turning moves the actor in that tick, while forced displacement
     * still applies. It never touches the current cast, move target or control lock. Illegal poses never throw: they are
     * refused when their tick is processed with a {@code reject} event ({@code source:"pose"}) carrying the authoritative
     * {@code pos}, plus a runtime diagnostic. Ignored after {@link #close()}.
     */
    public void submitPose(int tick, String actorId, Vec3 pos, double yawDeg) {
        if (!closing) poses.add(new PendingPose(new Pose(tick, actorId, pos, yawDeg), poseSeq++, constructing));
    }

    public long seed() { return seed; }
    public boolean finished() { return finished; }
    public Outcome outcome() { return outcome; }
    /** True once {@link #close()} was called (also while a close requested inside {@code step()} is completing). */
    public boolean closed() { return closing; }
    /** What {@link #close()} released; null before it completed. */
    public CloseReport closeReport() { return closeReport; }
    /** Chained digest over every processed tick's canonical state (16 hex chars). */
    public String digest() { return String.format("%016x", chain); }

    /** Runs to the natural end; returns early with {@code null} when closed before it. */
    public Outcome run() {
        while (!finished && !closing) step();
        return outcome;
    }

    /** Process exactly one tick. No-op once finished or closed. */
    public void step() {
        if (finished || closing) return;
        stepping = true;
        committed = false;
        try {
            advance();
        } finally {
            stepping = false;
            if (closing && closeReport == null) release();
        }
    }

    private void advance() {
        while (!closing && !poses.isEmpty() && poses.peek().pose.tick() <= tick) applyPose(poses.poll());
        while (!closing && !inputs.isEmpty() && inputs.peek().input.tick() <= tick) applyInput(inputs.poll());
        while (!closing && !jobs.isEmpty() && jobs.peek().tick <= tick) {
            Job j = jobs.poll();
            if (j.scope.active()) j.action.run();
        }
        if (closing) return;
        for (ActorState a : actors)
            if (a.alive()) for (double[] r : a.res.values()) r[0] = Math.min(r[1], r[0] + r[2]);
        decide();
        if (closing) return;
        move();
        sweepCancelled();
        if (closing) return;
        for (ActorState a : actors) updateAction(a);
        checkEnd();
        chain = Rng.mix(chain * 31 + tickDigest());
        committed = true;
        for (CombatListener l : listeners.toArray(new CombatListener[0])) l.onTickEnd(tick, this);
        tick++;
        if (finished) outcome = buildOutcome();
    }

    // ================================================================== close

    /** Same as {@code close("closed")}. */
    @Override public void close() { close("closed"); }

    /**
     * End the session and release everything it still holds. Idempotent. Safe before the first step, between steps, after
     * the natural end, or from inside a listener/policy callback. Never rewrites history: committed frames, events,
     * {@link #outcome()} and {@link #digest()} stay as they were, actors keep their last state (summons are not despawned),
     * and an early close leaves {@code outcome()} null. Called from a callback inside {@code step()} before that tick was
     * committed (or after a callback threw out of it), the rest of the tick is dropped (no more events, no frame, no digest;
     * actors may show partial state).
     * Afterwards no decision, job, input, pose or event runs; {@code step}, {@code submit*}, {@code setPolicy} and
     * {@code addListener} become no-ops. Listeners get one {@link CombatListener#onClose}, then are detached.
     */
    public void close(String reason) {
        if (closing) return;
        closing = true;
        closeReason = reason == null ? "closed" : reason;
        midTick = !committed;
        root.cancel("closed");
        if (!stepping) release();
    }

    private void release() {
        List<String> present = new ArrayList<>(), spawned = new ArrayList<>();
        for (ActorState a : actors)
            if (!a.removed) {
                present.add(a.id);
                if (a.template != null) spawned.add(a.id);
            }
        List<Long> tl = new ArrayList<>(), pl = new ArrayList<>();
        for (Tele t : telegraphs) tl.add(t.view.id());
        for (Proj p : projectiles) pl.add(p.id());
        closeReport = new CloseReport(tick, closeReason, finished, outcome, digest(), midTick, List.copyOf(present), List.copyOf(spawned),
                List.copyOf(tl), List.copyOf(pl), jobs.size(), inputs.size(), poses.size());
        CombatListener[] ls = listeners.toArray(new CombatListener[0]);
        jobs.clear();
        inputs.clear();
        poses.clear();
        telegraphs.clear();
        projectiles.clear();
        policies.clear();
        listeners.clear();
        for (CombatListener l : ls) l.onClose(closeReport);
    }

    // ================================================================== WorldView

    @Override public int tick() { return tick; }
    @Override public Encounter encounter() { return enc; }

    @Override public List<ActorView> actors() {
        List<ActorView> l = new ArrayList<>();
        for (ActorState a : actors) if (!a.removed || a.removedTick == tick) l.add(a);
        return l;
    }

    /** All actors ever spawned (including removed summons), in processing order. */
    public List<ActorView> allActors() { return actorViews; }

    @Override public ActorView actor(String id) { return byId.get(id); }

    @Override public List<TelegraphView> telegraphs() {
        List<TelegraphView> l = new ArrayList<>();
        for (Tele t : telegraphs) if (t.scope.active()) l.add(t.view);
        return l;
    }

    @Override public Map<String, Double> threat(String actor) {
        ActorState a = byId.get(actor);
        Map<String, Double> m = new LinkedHashMap<>();
        if (a == null) return m;
        List<Map.Entry<String, Double>> es = new ArrayList<>(a.threat.entrySet());
        es.sort((x, y) -> {
            int c = Double.compare(y.getValue(), x.getValue());
            return c != 0 ? c : Integer.compare(byId.get(x.getKey()).index, byId.get(y.getKey()).index);
        });
        for (Map.Entry<String, Double> e : es) m.put(e.getKey(), e.getValue());
        return m;
    }

    @Override public Rejection check(String actor, Decision d) {
        ActorState a = byId.get(actor);
        if (a == null) return new Rejection("unknown_actor", "no actor \"" + actor + "\"", null);
        return check(a, d);
    }

    @Override public boolean insideArena(Vec3 p, double margin) { return enc.arena().contains(p, margin); }
    @Override public Vec3 clampToArena(Vec3 p, double margin) { return enc.arena().clamp(p, margin); }

    @Override public boolean hasTerrain() { return terrain != null; }
    @Override public List<Encounter.Obstacle> obstacles() { return terrain == null ? List.of() : terrain.obstacles; }
    @Override public boolean lineOfSight(Vec3 a, Vec3 b) { return terrain == null || terrain.clear(a, b); }

    @Override public boolean visibleFrom(Vec3 eye, Vec3 body, double radius) { return terrain == null || terrain.visible(eye, body, radius); }

    @Override public boolean canSee(String actor, String target) {
        ActorState a = byId.get(actor), t = byId.get(target);
        if (a == null || t == null) return false;
        return terrain == null || terrain.visible(a.pos, t.pos, t.radius());
    }

    @Override public boolean walkable(Vec3 p, double radius) {
        return enc.arena().contains(p, radius) && (terrain == null || terrain.blocking(p, radius) < 0);
    }

    @Override public Vec3 nearestWalkable(Vec3 p, double radius) {
        return terrain == null ? enc.arena().clamp(p, radius) : terrain.free(p, radius);
    }

    @Override public Vec3 sweep(Vec3 from, Vec3 to, double radius) {
        return terrain == null ? enc.arena().clamp(to, radius) : terrain.slide(from.withY(enc.arena().center().y()), to, radius);
    }

    @Override public PathResult path(Vec3 from, Vec3 to, double radius) {
        return terrain == null ? PathResult.straight(from, enc.arena().clamp(to, radius)) : terrain.path(from, to, radius);
    }

    @Override public boolean telegraphHits(TelegraphView t, Vec3 p, double radius) {
        if (!t.touches(p, radius)) return false;
        return terrain == null || !t.cover() || terrain.visible(t.center(), p, radius);
    }

    // single-entry cache: check() and the apply() right after it plan the same move once
    private int planActor = -1, planTick = -1;
    private Vec3 planFrom, planTo;
    private PathResult planned;
    /** Set by check() when a move fails for want of a route; carried into that reject event as {@code path}. */
    private PathResult pathRefusal;

    private PathResult plan(ActorState a, Vec3 point) {
        if (planActor == a.index && planTick == tick && a.pos.equals(planFrom) && point.equals(planTo)) return planned;
        planActor = a.index; planTick = tick; planFrom = a.pos; planTo = point;
        planned = terrain.path(a.pos, point, a.radius());
        return planned;
    }

    private static List<List<Double>> points(List<Vec3> l) {
        List<List<Double>> r = new ArrayList<>();
        for (Vec3 v : l) r.add(List.of(round4(v.x()), round4(v.y()), round4(v.z())));
        return r;
    }

    // ================================================================== infrastructure

    private Scope scope(Scope parent, String label) { return new Scope(scopeSeq++, parent, label); }

    private void schedule(Scope s, int at, Runnable r) { jobs.add(new Job(Math.max(at, tick), jobSeq++, s, r)); }

    private void emit(String type, ActorState actor, ActorState target, String ability, Vec3 pos, Object... kv) {
        if (closing) return;
        if (listeners.isEmpty()) { eventSeq++; return; }
        Map<String, Object> data = new LinkedHashMap<>();
        for (int k = 0; k + 1 < kv.length; k += 2) if (kv[k + 1] != null) data.put((String) kv[k], kv[k + 1]);
        CombatEvent e = new CombatEvent(tick, eventSeq++, type, actor == null ? null : actor.id, target == null ? null : target.id, ability, pos, data);
        for (int k = 0; k < listeners.size() && !closing; k++) listeners.get(k).onEvent(e);
    }

    private ActorState spawn(Encounter.ActorDef def, String id, String team, ActorState owner, String template, Vec3 pos, double yaw,
                             Integer lifetime, boolean announce) {
        Scope s = scope(owner != null ? owner.scope : root, "actor:" + id);
        Vec3 at = enc.arena().clamp(pos, def.radius());
        if (terrain != null) { Vec3 f = terrain.free(at, def.radius()); if (f != null) at = f; }
        ActorState a = new ActorState(this, def, actors.size(), id, team, owner == null ? null : owner.id, template,
                at, yaw, tick, s, seed);
        a.phaseScope = scope(s, "phase:" + (a.phase() == null ? "-" : a.phase()));
        actors.add(a);
        byId.put(id, a);
        if (announce)
            emit("spawn", a, null, null, a.pos, "team", team, "role", def.role(), "name", def.name(), "model", def.model(),
                    "template", template, "owner", a.owner, "lifetime", lifetime);
        if (lifetime != null) schedule(s, tick + lifetime, () -> despawn(a, "expired"));
        return a;
    }

    private int liveCount() { int n = 0; for (ActorState a : actors) if (!a.removed) n++; return n; }

    // ================================================================== legality (single entry point)

    private static Rejection rej(String code, String msg, String hint) { return new Rejection(code, msg, hint); }

    private static double edgeDist(ActorState a, ActorState t) { return Math.max(0, a.pos.distXZ(t.pos) - t.radius()); }

    private Rejection check(ActorState a, Decision d) {
        if (!a.alive()) return rej("dead", a.id + " is dead", null);
        if (d instanceof Decision.Hold) return null;
        if (a.transitioning()) return rej("transitioning", a.id + " is changing phase until tick " + a.transitionUntil, "wait for the transition");
        if (a.hasFlag("stun")) return rej("stunned", a.id + " is stunned", null);
        switch (d) {
            case Decision.Cast c -> {
                if (a.cast != null) return rej("busy", a.id + " is already casting " + a.cast.ability.id() + " (" + a.cast.stage + ")", "wait, or send stop first");
                Encounter.AbilityDef ab = enc.abilities().get(c.ability());
                if (ab == null) return rej("unknown_ability", "no ability \"" + c.ability() + "\"", Schema.suggest(String.valueOf(c.ability()), new ArrayList<>(enc.abilities().keySet())));
                if (!a.abilities().contains(ab.id()))
                    return rej("not_available", a.id + " cannot use " + ab.id() + (a.phase() != null ? " in phase " + a.phase() : ""), "usable now: " + a.abilities());
                if (a.hasFlag("silence")) return rej("silenced", a.id + " is silenced", null);
                int ready = a.cooldownReadyTick(ab.id());
                if (tick < ready) return rej("cooldown", ab.id() + " is on cooldown until tick " + ready, "ready in " + (ready - tick) + " ticks");
                if (ab.triggersGcd() && tick < a.gcdReady) return rej("gcd", "global cooldown until tick " + a.gcdReady, null);
                for (Map.Entry<String, Double> e : ab.cost().entrySet())
                    if (a.resource(e.getKey()) + 1e-9 < e.getValue())
                        return rej("resource", "needs " + e.getValue() + " " + e.getKey() + ", has " + round2(a.resource(e.getKey())), null);
                if (c.point() != null && !finite(c.point())) return rej("invalid_target", "point has a non-finite coordinate", null);
                switch (ab.target()) {
                    case "self" -> {
                        if (c.target() != null && !c.target().equals(a.id))
                            return rej("invalid_target", ab.id() + " targets its caster only, got " + c.target(), "omit target or use the caster's id");
                    }
                    case "enemy", "ally" -> {
                        if (c.target() == null) return rej("no_target", ab.id() + " needs a target actor", null);
                        ActorState t = byId.get(c.target());
                        if (t == null || !t.targetable()) return rej("invalid_target", "target " + c.target() + " is missing, dead or untargetable", null);
                        boolean ally = t.team.equals(a.team);
                        if (ab.target().equals("enemy") == ally) return rej("invalid_target", ab.id() + " needs an " + ab.target() + ", " + t.id + " is " + (ally ? "an ally" : "an enemy"), null);
                        double dist = edgeDist(a, t);
                        if (dist > ab.range() + 1e-9) return rej("out_of_range", t.id + " is " + round2(dist) + " away, range " + ab.range(), "move closer first");
                        if (terrain != null && ab.requiresSight() && !terrain.visible(a.pos, t.pos, t.radius()))
                            return rej("no_line_of_sight", t.id + " is hidden behind obstacle \"" + terrain.id(terrain.sightBlocker(a.pos, t.pos)) + "\"",
                                    "step around it until WorldView.canSee is true");
                    }
                    case "point" -> {
                        if (c.point() == null) return rej("no_target", ab.id() + " needs a point", null);
                        if (!enc.arena().contains(c.point(), 0)) return rej("invalid_target", "point is outside the arena", null);
                        double dist = a.pos.distXZ(c.point());
                        if (dist > ab.range() + 1e-9) return rej("out_of_range", "point is " + round2(dist) + " away, range " + ab.range(), "move closer first");
                        if (terrain != null && ab.requiresSight() && !terrain.clear(a.pos, c.point()))
                            return rej("no_line_of_sight", "point is hidden behind obstacle \"" + terrain.id(terrain.sightBlocker(a.pos, c.point())) + "\"",
                                    "pick a point WorldView.lineOfSight reaches");
                    }
                    default -> {}
                }
                return null;
            }
            case Decision.Move m -> {
                if (m.point() == null) return rej("no_target", "move needs a point", null);
                if (!finite(m.point())) return rej("invalid_target", "move point has a non-finite coordinate", null);
                if (a.cast != null) return rej("busy", a.id + " is casting " + a.cast.ability.id(), "send stop first");
                if (a.hasFlag("root")) return rej("rooted", a.id + " is rooted", null);
                if (terrain != null) {
                    pathRefusal = null;
                    PathResult pr = plan(a, m.point());
                    if (!pr.ok()) {
                        pathRefusal = pr;
                        Vec3 best = pr.end();
                        return rej(pr.code(), pr.reason(), best == null ? "pick a destination on this side of the walls"
                                : "closest reachable point [" + round2(best.x()) + ", " + round2(best.z()) + "] via " + pr.points().size() + " waypoint(s)");
                    }
                }
                return null;
            }
            case Decision.Release r -> {
                if (a.cast == null || !a.cast.stage.equals("charge")) return rej("not_charging", a.id + " is not charging", null);
                int held = tick - a.cast.stageStart;
                if (held < a.cast.ability.charge().minTicks())
                    return rej("charge_too_short", "held " + held + " ticks, needs " + a.cast.ability.charge().minTicks(), null);
                return null;
            }
            case Decision.Stop s -> {
                if (a.cast == null || a.cast.stage.equals("recovery")) return rej("not_casting", a.id + " has no windup or charge to stop", null);
                return null;
            }
            default -> { return null; }
        }
    }

    private static double round2(double v) { return Math.round(v * 100) / 100.0; }

    private static boolean finite(Vec3 p) { return Double.isFinite(p.x()) && Double.isFinite(p.y()) && Double.isFinite(p.z()); }

    /** Canonical form of a legal cast: self -> caster, none -> nothing, point -> point only, enemy/ally -> actor only. */
    private Decision.Cast normalize(ActorState a, Decision.Cast c) {
        Encounter.AbilityDef ab = enc.abilities().get(c.ability());
        return switch (ab.target()) {
            case "self" -> new Decision.Cast(c.ability(), a.id, null, c.reason());
            case "none" -> new Decision.Cast(c.ability(), null, null, c.reason());
            case "point" -> new Decision.Cast(c.ability(), null, c.point(), c.reason());
            default -> new Decision.Cast(c.ability(), c.target(), null, c.reason());
        };
    }

    private boolean apply(ActorState a, Decision d, String source) {
        pathRefusal = null;
        Rejection r = check(a, d);
        if (r != null) {
            rejectionCount++;
            if (rejections.size() < opts.maxRejections()) rejections.add(Diagnostic.runtime(r.code(), tick, a.id, source + " " + d.kind() + ": " + r.message(), r.hint()));
            Object path = terrain != null && d instanceof Decision.Move && pathRefusal != null ? points(pathRefusal.points()) : null;
            pathRefusal = null;
            emit("reject", a, null, d instanceof Decision.Cast c ? c.ability() : null, null,
                    "code", r.code(), "reason", r.message(), "source", source, "choice", d.kind(), "hint", r.hint(), "path", path);
            return false;
        }
        if (d instanceof Decision.Cast c) d = normalize(a, c);
        explain(a, d, source);
        switch (d) {
            case Decision.Cast c -> startCast(a, enc.abilities().get(c.ability()), c.target(), c.point());
            case Decision.Move m -> {
                if (terrain == null) { a.moveDest = enc.arena().clamp(m.point(), a.radius()); a.face = m.face(); }
                else {
                    PathResult pr = plan(a, m.point());
                    a.path = new ArrayList<>(pr.points());
                    a.moveDest = pr.end() != null ? pr.end() : a.pos;
                    a.face = m.face();
                    a.stuck = 0;
                    a.walkFrom = null;
                    a.moveSource = source;
                }
            }
            case Decision.Hold h -> { if (a.cast == null) { a.moveDest = null; a.face = h.face(); } }
            case Decision.Release rel -> { ActorState.Cast c = a.cast; release(a, c, chargeScale(c, tick - c.stageStart)); }
            case Decision.Stop s -> interrupt(a, "stopped", a, 0, null);
        }
        return true;
    }

    private void explain(ActorState a, Decision d, String source) {
        if (!opts.explain()) return;
        String ability = d instanceof Decision.Cast c ? c.ability() : null;
        String target = d instanceof Decision.Cast c ? c.target() : null;
        String reason = d.reason() == null ? "" : d.reason();
        String key = d.kind() + "|" + ability + "|" + target + "|" + reason.replaceAll("[0-9.]+", "#") + "|" + source;
        if (key.equals(a.lastExplain) && !(d instanceof Decision.Cast)) return;
        a.lastExplain = key;
        Vec3 point = d instanceof Decision.Cast c ? c.point() : d instanceof Decision.Move m ? m.point() : null;
        Object route = null;
        if (terrain != null && d instanceof Decision.Move m) {
            PathResult pr = plan(a, m.point());
            if (pr.points().size() > 1) route = points(pr.points());
        }
        emit("decision", a, target == null ? null : byId.get(target), ability, point, "choice", d.kind(), "reason", reason, "source", source, "path", route);
    }

    // ================================================================== inputs

    private void applyInput(Pending p) {
        Input in = p.input();
        if (in.tick() < tick) {
            runtimeReject(in.actor(), "late", "input for tick " + in.tick() + " arrived at tick " + tick, "submit inputs before their tick is processed");
            return;
        }
        for (int k = 0; k < listeners.size() && !closing; k++) listeners.get(k).onInput(in, p.fromEncounter());
        if (closing) return;
        if (in.director() != null) { director(in.director(), in.note()); return; }
        ActorState a = byId.get(in.actor());
        if (in.damage() != null) {
            externalDamage(in, a);
            return;
        }
        if (a == null) { runtimeReject(in.actor(), "unknown_actor", "no actor \"" + in.actor() + "\"", null); return; }
        if (a.control.equals("auto")) {
            runtimeReject(a.id, "not_controllable", a.id + " has control=auto", "set control to scripted or mixed");
            emit("reject", a, null, null, null, "code", "not_controllable", "reason", "control=auto", "source", "input", "choice", in.decision().kind());
            return;
        }
        if (a.control.equals("mixed") && a.cast != null && !a.cast.external && !a.cast.stage.equals("recovery")
                && (in.decision() instanceof Decision.Cast || in.decision() instanceof Decision.Move)) {
            ActorState.Cast own = a.cast;
            a.cast = null;
            Rejection r = check(a, in.decision());
            a.cast = own;
            if (r == null) interrupt(a, "preempted", null, 0, null);
        }
        if (apply(a, in.decision(), "input")) {
            if (a.control.equals("mixed")) a.externalLock = true;
            if (a.cast != null && in.decision() instanceof Decision.Cast) a.cast.external = true;
        }
    }

    private void externalDamage(Input in, ActorState a) {
        ActorState target = byId.get(in.damage().target());
        double amount = in.damage().amount();
        String code;
        if (a == null) code = "unknown_actor";
        else if (!a.alive()) code = "dead";
        else if (a.control.equals("auto")) code = "not_controllable";
        else if (target == null || !target.targetable() || a.team.equals(target.team)) code = "invalid_target";
        else if (!(amount > 0) || !Double.isFinite(amount * a.mod(0) * target.mod(1))) code = "invalid_amount";
        else {
            damage(a, target, amount * a.mod(0) * target.mod(1), "external_attack", null);
            if (a.control.equals("mixed")) a.externalLock = true;
            return;
        }
        runtimeReject(in.actor(), code, "external_damage: " + code, null);
        emit("reject", a, target, null, null, "code", code, "reason", code, "source", "input", "choice", "external_damage");
    }

    // ================================================================== poses

    private void applyPose(PendingPose pp) {
        Pose p = pp.pose();
        ActorState a = p.actor() == null ? null : byId.get(p.actor());
        if (p.tick() < tick) {
            rejectPose(a, p, "late", "pose for tick " + p.tick() + " arrived at tick " + tick, "submit poses before their tick is processed");
            return;
        }
        for (int k = 0; k < listeners.size() && !closing; k++) listeners.get(k).onPose(p, pp.fromEncounter());
        if (closing) return;
        if (a == null) { rejectPose(null, p, "unknown_actor", "no actor \"" + p.actor() + "\"", null); return; }
        Vec3 q = p.pos();
        if (q == null || !finite(q) || !Double.isFinite(p.yaw())) { rejectPose(a, p, "invalid_pose", "pose has a missing or non-finite coordinate or yaw", null); return; }
        if (a.poseSeenTick == tick) { rejectPose(a, p, "duplicate_pose", "second pose for " + a.id + " in tick " + tick, "send at most one pose per actor per tick; the first one counts"); return; }
        a.poseSeenTick = tick;
        if (a.control.equals("auto")) { rejectPose(a, p, "not_controllable", a.id + " has control=auto", "set control to scripted or mixed"); return; }
        if (!a.alive()) { rejectPose(a, p, "dead", a.id + " is dead", null); return; }
        if (!enc.arena().contains(q, 0)) { rejectPose(a, p, "outside_arena", "pose is outside the arena", "keep the entity inside the arena"); return; }
        Vec3 dest = enc.arena().clamp(q, a.radius());
        if (terrain != null) {
            int in = terrain.inside(q);
            Vec3 f = in >= 0 ? null : terrain.free(dest, a.radius());
            if (f == null) {
                rejectPose(a, p, "obstructed", "pose is inside obstacle \"" + terrain.id(in >= 0 ? in : terrain.blocking(dest, a.radius())) + "\"",
                        "keep the entity out of walls; the reject pos is authoritative");
                return;
            }
            dest = f;
        }
        double off = a.pos.distXZ(dest);
        String hold = !a.forced.isEmpty() ? "forced_motion" : a.hasFlag("stun") ? "stunned" : a.hasFlag("root") ? "rooted" : a.transitioning() ? "transitioning" : null;
        if (hold != null) {
            if (off > POSE_HOLD_TOLERANCE) {
                a.poseResync = true;
                rejectPose(a, p, hold, a.id + " is moved by the simulation (" + hold + "), pose is " + round2(off) + " away",
                        "put the entity at the reject pos; it may only turn until this ends");
                return;
            }
            dest = a.pos;
        } else if (a.poseResync && off > POSE_RESYNC_TOLERANCE) {
            rejectPose(a, p, "desync", "pose is " + round2(off) + " away from " + a.id + " after a simulation-controlled move",
                    "put the entity within " + POSE_RESYNC_TOLERANCE + " of the reject pos, then resume poses");
            return;
        }
        dest = new Vec3(dest.x() + 0.0, dest.y(), dest.z() + 0.0);
        a.poseMoved = a.pos.distXZ(dest) > 1e-6;
        a.pos = dest;
        a.yaw = Geometry.wrapYaw(p.yaw()) + 0.0;
        a.posedTick = tick;
        a.poseResync = false;
        a.lastPoseReject = null;
    }

    /** Every refusal is counted and emitted; only the first of a same-code streak per actor goes into the outcome's list. */
    private void rejectPose(ActorState a, Pose p, String code, String msg, String hint) {
        rejectionCount++;
        boolean repeat = a != null && code.equals(a.lastPoseReject);
        if (a != null) a.lastPoseReject = code;
        if (!repeat && rejections.size() < opts.maxRejections())
            rejections.add(Diagnostic.runtime(code, tick, a != null ? a.id : p.actor(), "pose: " + msg, hint));
        if (a != null) emit("reject", a, null, null, a.pos, "code", code, "reason", msg, "source", "pose", "choice", "pose", "hint", hint);
    }

    private void runtimeReject(String actor, String code, String msg, String hint) {
        rejectionCount++;
        if (rejections.size() < opts.maxRejections()) rejections.add(Diagnostic.runtime(code, tick, actor, msg, hint));
    }

    private void director(Input.Director d, String note) {
        switch (d.op()) {
            case "phase" -> {
                ActorState a = byId.get(d.actor());
                if (a == null || !a.alive()) { runtimeReject(d.actor(), "invalid_target", "director phase: actor missing or dead", null); return; }
                int idx = -1;
                for (int k = 0; k < a.def.phases().size(); k++) if (a.def.phases().get(k).id().equals(d.phase())) idx = k;
                if (idx <= a.phaseIdx) { runtimeReject(a.id, "bad_phase", "director phase: \"" + d.phase() + "\" is not ahead of " + a.phase(), "phases only move forward"); return; }
                enterPhase(a, idx, "director");
            }
            case "spawn" -> {
                Encounter.ActorDef t = enc.templates().get(d.template());
                ActorState owner = d.actor() == null ? null : byId.get(d.actor());
                String team = d.team() != null ? d.team() : t.team() != null ? t.team() : owner != null ? owner.team : null;
                if (team == null) { runtimeReject(d.actor(), "no_team", "director spawn of " + d.template() + " has no team", "set team on the input or the template"); return; }
                if (liveCount() >= opts.maxActors()) { runtimeReject(d.actor(), "actor_cap", "actor cap " + opts.maxActors() + " reached", null); return; }
                String id;
                if (owner != null) {
                    int n = owner.summonCounter.merge(t.id(), 1, Integer::sum);
                    id = owner.id + "." + t.id() + "." + n;
                } else id = "director." + t.id() + "." + directorSpawns.merge(t.id(), 1, Integer::sum);
                if (terrain != null && terrain.free(d.pos(), t.radius()) == null) {
                    runtimeReject(d.actor(), "obstructed", "director spawn of " + t.id() + " at a walled-in position", "pick a position clear of obstacles");
                    return;
                }
                spawn(t, id, team, owner, t.id(), d.pos(), 0, t.lifetimeTicks(), true);
            }
            case "cue" -> emit("cue", null, null, null, d.pos(), "fx", d.fx(), "note", note, "source", "director");
            case "control" -> {
                ActorState a = byId.get(d.actor());
                if (a == null) { runtimeReject(d.actor(), "unknown_actor", "director control: no actor", null); return; }
                a.control = d.control();
                a.externalLock = false;
                a.nextDecision = Math.min(a.nextDecision, tick);
                emit("control", a, null, null, null, "control", d.control(), "note", note);
            }
            default -> runtimeReject(d.actor(), "bad_op", "unknown director op " + d.op(), null);
        }
    }

    // ================================================================== decisions

    private DecisionPolicy policyFor(ActorState a) {
        return policies.computeIfAbsent(a.id, k -> Policies.builtin(a.def.brain().policy()));
    }

    private void decide() {
        int interval = enc.decisionIntervalTicks();
        for (int k = 0; k < actors.size() && !closing; k++) {
            ActorState a = actors.get(k);
            if (!a.alive() || a.transitioning() || a.hasFlag("stun") || a.control.equals("scripted")) continue;
            if (a.externalLock) {
                if (a.cast != null || a.moveDest != null) continue;
                a.externalLock = false;
            }
            if (a.cast != null && a.cast.stage.equals("recovery")) continue;
            if (tick < a.nextDecision) continue;
            a.nextDecision = tick + interval;
            Decision d = policyFor(a).decide(new DecisionContext(tick, a, this, a.policyRng));
            if (d == null) d = new Decision.Hold(null, "no decision");
            apply(a, d, "policy");
        }
    }

    // ================================================================== cast pipeline

    private void startCast(ActorState a, Encounter.AbilityDef ab, String target, Vec3 point) {
        ActorState.Cast c = new ActorState.Cast(ab, target, point, scope(a.phaseScope, "cast:" + ab.id()), tick);
        a.cast = c;
        a.moveDest = null;
        if (ab.triggersGcd()) a.gcdReady = tick + a.def.gcdTicks();
        ActorState t = target == null ? null : byId.get(target);
        faceNow(a, t != null && t != a ? t.pos : point);
        int total = ab.windupTicks() + (ab.charge() != null ? ab.charge().maxTicks() : 0);
        emit("cast", a, t, ab.id(), point, "duration", total, "windup", ab.windupTicks(),
                "chargeMax", ab.charge() == null ? null : ab.charge().maxTicks(), "interruptible", ab.interruptible(),
                "fx", ab.fx().get("cast"), "anim", ab.anim().get("cast"));
        a.stat("casts", 1);
        c.stage = "windup";
        c.stageStart = tick;
        c.stageEnd = tick + ab.windupTicks();
        if (ab.windupTicks() == 0) afterWindup(a, c);
        else schedule(c.scope, c.stageEnd, () -> { if (a.cast == c && c.stage.equals("windup")) afterWindup(a, c); });
    }

    private void afterWindup(ActorState a, ActorState.Cast c) {
        Encounter.Charge ch = c.ability.charge();
        if (ch == null) { release(a, c, 1); return; }
        c.stage = "charge";
        c.stageStart = tick;
        c.stageEnd = tick + ch.maxTicks();
        emit("charge", a, c.target == null ? null : byId.get(c.target), c.ability.id(), null, "duration", ch.maxTicks(), "minTicks", ch.minTicks(),
                "maxScale", ch.maxScale(), "fx", c.ability.fx().get("charge"), "anim", c.ability.anim().get("charge"));
        schedule(c.scope, c.stageEnd, () -> { if (a.cast == c && c.stage.equals("charge")) release(a, c, ch.maxScale()); });
    }

    private static double chargeScale(ActorState.Cast c, int held) {
        Encounter.Charge ch = c.ability.charge();
        if (ch == null) return 1;
        return 1 + (ch.maxScale() - 1) * Math.min(1.0, held / (double) ch.maxTicks());
    }

    private void release(ActorState a, ActorState.Cast c, double scale) {
        Encounter.AbilityDef ab = c.ability;
        ActorState t = c.target == null ? null : byId.get(c.target);
        if (ab.target().equals("enemy") || ab.target().equals("ally")) {
            if (t == null || !t.targetable()) { interrupt(a, "target_lost", null, 0, null); return; }
            if (edgeDist(a, t) > ab.range() + RELEASE_LEASH) { interrupt(a, "out_of_range", null, 0, null); return; }
            if (terrain != null && ab.requiresSight() && !terrain.visible(a.pos, t.pos, t.radius())) { interrupt(a, "no_line_of_sight", null, 0, null); return; }
        }
        if (terrain != null && ab.requiresSight() && ab.target().equals("point") && c.point != null && !terrain.clear(a.pos, c.point)) {
            interrupt(a, "no_line_of_sight", null, 0, null);
            return;
        }
        for (Map.Entry<String, Double> e : ab.cost().entrySet())
            if (a.resource(e.getKey()) + 1e-9 < e.getValue()) { interrupt(a, "resource", null, 0, null); return; }
        for (Map.Entry<String, Double> e : ab.cost().entrySet()) a.res.get(e.getKey())[0] -= e.getValue();
        if (ab.cooldownTicks() > 0) a.cooldowns.put(ab.id(), tick + ab.cooldownTicks());
        a.lastReleaseTick = tick;
        a.lastReleaseAbility = ab.id();
        Vec3 point = c.point != null ? c.point : t != null ? t.pos : null;
        faceNow(a, t != null && t != a ? t.pos : point);
        emit("release", a, t, ab.id(), c.point, "scale", scale == 1 ? null : round2(scale), "fx", ab.fx().get("release"), "anim", ab.anim().get("release"));
        if (ab.recoveryTicks() > 0) {
            c.stage = "recovery";
            c.stageStart = tick;
            c.stageEnd = tick + ab.recoveryTicks();
            schedule(c.scope, c.stageEnd, () -> {
                if (a.cast == c) { a.cast = null; emit("recover", a, null, ab.id(), null); a.nextDecision = Math.min(a.nextDecision, tick); }
            });
        } else a.cast = null;
        Scope es = scope(a.phaseScope, "effects:" + ab.id());
        run(ab.effects(), new Ctx(a, t, point, scale, es, ab.id(), ab.fx().get("hit")));
    }

    private void interrupt(ActorState a, String reason, ActorState by, int lockout, String fx) {
        ActorState.Cast c = a.cast;
        if (c == null) return;
        a.cast = null;
        c.scope.cancel(reason);
        if (lockout > 0) a.cooldowns.merge(c.ability.id(), tick + lockout, Math::max);
        emit("interrupt", a, by, c.ability.id(), null, "reason", reason, "stage", c.stage, "lockout", lockout > 0 ? lockout : null,
                "fx", fx != null ? fx : c.ability.fx().get("interrupt"));
        a.stat("interrupted", 1);
        a.nextDecision = Math.min(a.nextDecision, tick + 1);
    }

    // ================================================================== effects

    private void run(List<Effect> list, Ctx c) {
        for (Effect e : list) {
            if (!c.scope.active()) return;
            apply(e, c);
        }
    }

    private static ActorState recipient(Ctx c, boolean onCaster) { return onCaster ? c.caster : c.target; }

    private void apply(Effect e, Ctx c) {
        switch (e) {
            case Effect.Damage d -> {
                ActorState r = recipient(c, d.onCaster());
                if (r == null || !r.alive()) return;
                double amt = d.amount() * c.scale;
                if (d.variance() > 0) amt *= 1 + d.variance() * (2 * c.caster.combatRng.nextDouble() - 1);
                amt *= c.caster.mod(0) * r.mod(1);
                damage(c.caster, r, amt, c.ability, d.fx() != null ? d.fx() : c.hitFx);
            }
            case Effect.Heal h -> {
                ActorState r = recipient(c, h.onCaster());
                if (r == null || !r.alive()) return;
                double amt = h.amount() * c.scale;
                if (h.variance() > 0) amt *= 1 + h.variance() * (2 * c.caster.combatRng.nextDouble() - 1);
                amt *= r.mod(2);
                double applied = Math.min(amt, r.maxHp() - r.hp);
                r.hp += applied;
                c.caster.stat("healingDone", applied);
                emit("heal", c.caster, r, c.ability, null, "amount", round2(applied), "overheal", round2(amt - applied), "hp", round2(r.hp), "fx", h.fx());
            }
            case Effect.Shield s -> {
                ActorState r = recipient(c, s.onCaster());
                if (r == null || !r.alive()) return;
                ActorState.ShieldInst inst = new ActorState.ShieldInst(s.amount() * c.scale, tick + s.durationTicks(), c.caster.id);
                r.shields.add(inst);
                c.caster.stat("shieldingDone", inst.amount);
                emit("shield", c.caster, r, c.ability, null, "op", "gain", "amount", round2(inst.amount), "duration", s.durationTicks(),
                        "total", round2(r.shield()), "fx", s.fx());
                schedule(r.scope, inst.expires, () -> {
                    if (r.shields.remove(inst) && inst.amount > 0)
                        emit("shield", r, r, null, null, "op", "expire", "amount", round2(inst.amount), "total", round2(r.shield()));
                });
            }
            case Effect.ApplyStatus s -> {
                ActorState r = recipient(c, s.onCaster());
                if (r == null || !r.alive()) return;
                applyStatus(c.caster, r, enc.statuses().get(s.status()), s.stacks(), s.durationTicks(), c.ability, s.fx());
            }
            case Effect.Cleanse s -> {
                ActorState r = recipient(c, s.onCaster());
                if (r == null) return;
                for (ActorState.StatusInst inst : new ArrayList<>(r.statuses)) if (inst.def.id().equals(s.status())) removeStatus(r, inst, "cleanse");
            }
            case Effect.Area ar -> area(ar, c);
            case Effect.Delay d -> schedule(c.scope, tick + d.ticks(), () -> run(d.effects(), c));
            case Effect.Repeat rp -> {
                run(rp.effects(), c);
                for (int k = 1; k < rp.count(); k++) schedule(c.scope, tick + k * rp.everyTicks(), () -> run(rp.effects(), c));
            }
            case Effect.Projectile p -> projectile(p, c);
            case Effect.Spawn sp -> summon(sp, c);
            case Effect.Move m -> displace(m, c);
            case Effect.Interrupt in -> {
                ActorState r = c.target;
                if (r != null && r.alive() && r.castInterruptible()) interrupt(r, "interrupted", c.caster, in.lockoutTicks(), in.fx());
            }
            case Effect.Resource rs -> {
                ActorState r = recipient(c, rs.onCaster());
                if (r == null || !r.alive()) return;
                double[] pool = r.res.get(rs.resource());
                if (pool != null) pool[0] = Math.max(0, Math.min(pool[1], pool[0] + rs.amount() * c.scale));
            }
            case Effect.Threat th -> {
                ActorState holder = th.onCaster() ? c.caster : c.target, other = th.onCaster() ? c.target : c.caster;
                if (holder != null && other != null && holder != other) holder.threat.merge(other.id, th.amount(), Double::sum);
            }
            case Effect.Cue q -> {
                ActorState r = recipient(c, q.onCaster());
                emit("cue", c.caster, r, c.ability, r == null ? c.point : r.pos, "fx", q.fx(), "anim", q.anim());
            }
        }
    }

    private void damage(ActorState src, ActorState r, double amt, String ability, String fx) {
        if (r.invulnerable()) {
            emit("hit", src, r, ability, null, "amount", 0, "immune", true, "hp", round2(r.hp), "fx", fx);
            return;
        }
        double absorbed = 0;
        for (ActorState.ShieldInst s : new ArrayList<>(r.shields)) {
            if (absorbed >= amt) break;
            double take = Math.min(s.amount, amt - absorbed);
            s.amount -= take;
            absorbed += take;
            if (s.amount <= 1e-9) {
                r.shields.remove(s);
                emit("shield", src, r, ability, null, "op", "break", "amount", 0, "total", round2(r.shield()));
            }
        }
        double rest = amt - absorbed, before = r.hp;
        r.hp = Math.max(0, r.hp - rest);
        double dealt = before - r.hp;
        if (src != null && !src.team.equals(r.team)) r.threat.merge(src.id, (dealt + absorbed) * src.def.threatMult(), Double::sum);
        if (src != null) src.stat("damageDone", dealt + absorbed);
        r.stat("damageTaken", dealt + absorbed);
        emit("hit", src, r, ability, null, "amount", round2(dealt + absorbed), "absorbed", absorbed > 0 ? round2(absorbed) : null,
                "overkill", rest - dealt > 1e-9 ? round2(rest - dealt) : null, "hp", round2(r.hp), "fx", fx);
        if (r.hp <= 0) kill(r, src, ability);
        else checkPhase(r);
    }

    private void applyStatus(ActorState src, ActorState r, Encounter.StatusDef def, int stacks, Integer dur, String ability, String fx) {
        int duration = dur != null ? dur : def.durationTicks();
        ActorState.StatusInst inst = null;
        for (ActorState.StatusInst s : r.statuses) if (s.def.id().equals(def.id())) inst = s;
        String op;
        if (inst != null) {
            op = "refresh";
            inst.stacks = Math.min(def.maxStacks(), inst.stacks + stacks);
            inst.timer.cancel("refresh");
        } else {
            op = "apply";
            inst = new ActorState.StatusInst(def, src.id, scope(r.scope, "status:" + def.id()));
            inst.stacks = Math.min(def.maxStacks(), stacks);
            r.statuses.add(inst);
            if (def.tickEveryTicks() != null && !def.onTick().isEmpty()) schedulePulse(r, inst, tick + def.tickEveryTicks());
        }
        inst.expires = tick + duration;
        inst.timer = scope(inst.scope, "status-timer");
        ActorState.StatusInst fin = inst;
        schedule(inst.timer, inst.expires, () -> removeStatus(r, fin, "expire"));
        emit("status", src, r, ability, null, "op", op, "status", def.id(), "stacks", inst.stacks, "duration", duration,
                "flags", def.flags().isEmpty() ? null : def.flags(), "fx", fx != null ? fx : def.fx());
        if (def.has("stun") || def.has("silence")) {
            if (r.castInterruptible()) interrupt(r, def.has("stun") ? "stunned" : "silenced", src, 0, null);
        }
        if (def.has("stun") || def.has("root")) r.moveDest = null;
    }

    private void schedulePulse(ActorState r, ActorState.StatusInst inst, int at) {
        schedule(inst.scope, at, () -> {
            if (!r.statuses.contains(inst)) return;
            ActorState src = byId.get(inst.source);
            run(inst.def.onTick(), new Ctx(src, r, r.pos, inst.stacks, inst.scope, "status:" + inst.def.id(), inst.def.fx()));
            if (r.statuses.contains(inst)) schedulePulse(r, inst, tick + inst.def.tickEveryTicks());
        });
    }

    private void removeStatus(ActorState r, ActorState.StatusInst inst, String why) {
        if (!r.statuses.remove(inst)) return;
        inst.scope.cancel(why);
        emit("status", r, r, null, null, "op", why.equals("expire") ? "expire" : "remove", "status", inst.def.id(), "reason", why);
    }

    // ---------------------------------------------------------------- area / projectile / spawn / displace

    private void area(Effect.Area ar, Ctx c) {
        Vec3 anchor = switch (ar.at()) {
            case "caster" -> c.caster.pos;
            case "point" -> c.point != null ? c.point : c.target != null ? c.target.pos : c.caster.pos;
            default -> c.target != null ? c.target.pos : c.point != null ? c.point : c.caster.pos;
        };
        anchor = anchor.withY(enc.arena().center().y());
        double yaw;
        Vec3 aim = c.target != null && c.target != c.caster ? c.target.pos : c.point;
        if (c.caster.pos.distXZ(anchor) > 0.01) yaw = c.caster.pos.yawTo(anchor);
        else if (aim != null && c.caster.pos.distXZ(aim) > 0.01) yaw = c.caster.pos.yawTo(aim);
        else yaw = c.caster.yaw;
        yaw = Geometry.wrapYaw(yaw);
        long id = ++objSeq;
        TelegraphView tv = new TelegraphView(id, c.caster.id, c.caster.team, c.ability, ar.shape(), anchor, yaw, ar.radius(), ar.innerRadius(),
                ar.angleDeg(), ar.width(), ar.length(), ar.affects(), tick, tick + ar.warnTicks(), ar.cover());
        if (ar.warnTicks() <= 0) { resolveArea(ar, tv, c, false); return; }
        Scope ts = scope(c.scope, "telegraph:" + id);
        Tele tele = new Tele(tv, ts);
        telegraphs.add(tele);
        Vec3 f = Vec3.forward(yaw);
        emit("telegraph", c.caster, c.target, c.ability, anchor, "id", id, "shape", ar.shape(), "radius", nz(ar.radius()), "innerRadius", nz(ar.innerRadius()),
                "angleDeg", ar.shape().equals("sector") ? ar.angleDeg() : null, "width", nz(ar.width()), "length", nz(ar.length()),
                "yaw", round2(yaw), "dir", List.of(round4(f.x()), round4(f.z())), "duration", ar.warnTicks(), "affects", ar.affects(), "fx", ar.fx(),
                "cover", terrain != null && ar.cover() ? Boolean.TRUE : null);
        Ctx tc = c.with(c.target, ts);
        schedule(ts, tv.resolveTick(), () -> { telegraphs.remove(tele); resolveArea(ar, tv, tc, true); });
    }

    private static Double nz(double v) { return v == 0 ? null : v; }
    private static double round4(double v) { return Math.round(v * 10000) / 10000.0; }

    private void resolveArea(Effect.Area ar, TelegraphView tv, Ctx c, boolean telegraphed) {
        List<ActorState> hits = new ArrayList<>();
        List<String> covered = null;
        for (ActorState a : actors) {
            if (!a.targetable() || !tv.hostileTo(a.team)) continue;
            if (tv.touches(a.pos, a.radius())) {
                if (terrain != null && tv.cover() && !terrain.visible(tv.center(), a.pos, a.radius())) {
                    if (covered == null) covered = new ArrayList<>();
                    covered.add(a.id);
                    continue;
                }
                hits.add(a);
            }
        }
        hits.sort((x, y) -> {
            int k = Double.compare(x.pos.distXZ(tv.center()), y.pos.distXZ(tv.center()));
            return k != 0 ? k : Integer.compare(x.index, y.index);
        });
        if (ar.maxTargets() != null && hits.size() > ar.maxTargets()) hits = new ArrayList<>(hits.subList(0, ar.maxTargets()));
        List<String> ids = new ArrayList<>();
        for (ActorState h : hits) ids.add(h.id);
        emit("area", c.caster, null, c.ability, tv.center(), "id", tv.id(), "shape", ar.shape(), "radius", nz(ar.radius()), "innerRadius", nz(ar.innerRadius()),
                "angleDeg", ar.shape().equals("sector") ? ar.angleDeg() : null, "width", nz(ar.width()), "length", nz(ar.length()),
                "yaw", round2(tv.yaw()), "telegraphed", telegraphed, "hits", ids, "fx", ar.fx(),
                "cover", terrain != null && ar.cover() ? Boolean.TRUE : null, "covered", covered);
        for (ActorState h : hits) {
            if (!c.scope.active()) return;
            run(ar.effects(), c.with(h, c.scope));
        }
    }

    private void projectile(Effect.Projectile p, Ctx c) {
        ActorState t = c.target;
        Vec3 to = t != null ? t.pos : c.point;
        if (to == null) return;
        double perTick = p.speed() / 20.0;
        int travel = Math.max(1, (int) StrictMath.ceil(c.caster.pos.distXZ(to) / perTick));
        long id = ++objSeq;
        Scope ps = scope(c.scope, "projectile:" + id);
        Proj pr = new Proj(id, c.caster.id, ps, tick + travel);
        projectiles.add(pr);
        emit("projectile", c.caster, t, c.ability, c.caster.pos, "id", id, "to", to.toArray(), "duration", travel, "speed", p.speed(), "fx", p.fx(),
                "cover", terrain != null && p.cover() ? Boolean.TRUE : null);
        Ctx pc = c.with(t, ps);
        Vec3 launch = c.caster.pos;
        schedule(ps, pr.arrive(), () -> {
            projectiles.remove(pr);
            if (t != null && !t.targetable()) {
                emit("cancel", c.caster, t, c.ability, null, "ref", id, "kind", "projectile", "reason", "target_lost");
                return;
            }
            if (terrain != null && p.cover()) {
                Vec3 aim = t != null ? t.pos : to;
                if (t != null ? !terrain.visible(launch, aim, t.radius()) : !terrain.clear(launch, aim)) {
                    emit("cancel", c.caster, t, c.ability, terrain.sightImpact(launch, aim), "ref", id, "kind", "projectile", "reason", "obstructed",
                            "obstacle", terrain.id(terrain.sightBlocker(launch, aim)));
                    return;
                }
            }
            run(p.effects(), pc);
        });
    }

    private void summon(Effect.Spawn sp, Ctx c) {
        Encounter.ActorDef t = enc.templates().get(sp.template());
        Vec3 anchor = switch (sp.at()) {
            case "target" -> c.target != null ? c.target.pos : c.caster.pos;
            case "point" -> c.point != null ? c.point : c.caster.pos;
            default -> c.caster.pos;
        };
        String team = t.team() != null ? t.team() : c.caster.team;
        Integer life = sp.lifetimeTicks() != null ? sp.lifetimeTicks() : t.lifetimeTicks();
        for (int k = 0; k < sp.count(); k++) {
            if (liveCount() >= opts.maxActors()) { runtimeReject(c.caster.id, "actor_cap", "actor cap " + opts.maxActors() + " reached; spawn skipped", null); return; }
            double ang = c.caster.yaw + 360.0 * k / sp.count();
            Vec3 pos = anchor.add(Vec3.forward(ang).mul(sp.spread()));
            if (terrain != null) pos = terrain.stop(anchor.withY(enc.arena().center().y()), pos, t.radius());
            int n = c.caster.summonCounter.merge(t.id(), 1, Integer::sum);
            spawn(t, c.caster.id + "." + t.id() + "." + n, team, c.caster, t.id(), pos, c.caster.yaw, life, true);
        }
    }

    private void displace(Effect.Move m, Ctx c) {
        ActorState mover = m.caster() ? c.caster : c.target, other = m.caster() ? c.target : c.caster;
        if (mover == null || !mover.alive()) return;
        Vec3 ref = other != null && other != mover ? other.pos : c.point;
        Vec3 dir;
        double dist = m.distance();
        if (ref != null && mover.pos.distXZ(ref) > 1e-6) {
            Vec3 d = mover.pos.sub(ref).withY(0);
            dir = d.mul(1 / d.lenXZ());
            if (m.toward()) {
                dir = dir.mul(-1);
                double gap = mover.pos.distXZ(ref) - mover.radius() - (other != null && other != mover ? other.radius() : 0);
                dist = Math.min(dist, Math.max(0, gap));
            }
        } else dir = Vec3.forward(mover.yaw).mul(m.toward() ? 1 : -1);
        Vec3 dest;
        String wall = null;
        if (terrain == null) dest = enc.arena().clamp(mover.pos.add(dir.mul(dist)), mover.radius());
        else {
            dest = terrain.stop(mover.pos, mover.pos.add(dir.mul(dist)), mover.radius());
            wall = terrain.id(terrain.lastHit);
        }
        Vec3 delta = dest.sub(mover.pos);
        mover.forced.add(new double[]{delta.x() / m.ticks(), delta.z() / m.ticks(), m.ticks()});
        mover.poseResync = true;
        emit("displace", mover, other == mover ? null : other, c.ability, mover.pos, "to", dest.toArray(), "duration", m.ticks(), "fx", m.fx(),
                "blocked", wall);
    }

    // ================================================================== death, phases, cleanup

    private void kill(ActorState r, ActorState src, String ability) {
        if (!r.alive) return;
        if (r.cast != null) interrupt(r, "death", src, 0, null);
        r.alive = false;
        r.hp = 0;
        r.moveDest = null;
        r.forced.clear();
        r.scope.cancel("death");
        r.statuses.clear();
        r.shields.clear();
        r.stat("deaths", 1);
        if (src != null && src != r) src.stat("kills", 1);
        emit("death", r, null, ability, r.pos, "by", src == null ? null : src.id);
        despawnSummonsOf(r);
        if (r.owner != null) { r.removed = true; r.removedTick = tick; emit("despawn", r, null, null, r.pos, "reason", "died"); }
    }

    private void despawnSummonsOf(ActorState owner) {
        for (int k = 0; k < actors.size(); k++) {
            ActorState a = actors.get(k);
            if (!a.removed && owner.id.equals(a.owner)) despawn(a, "owner_gone");
        }
    }

    private void despawn(ActorState a, String reason) {
        if (a.removed) return;
        if (a.cast != null) interrupt(a, "despawn", null, 0, null);
        a.alive = false;
        a.removed = true;
        a.removedTick = tick;
        a.scope.cancel("despawn");
        a.statuses.clear();
        a.shields.clear();
        emit("despawn", a, null, null, a.pos, "reason", reason);
        despawnSummonsOf(a);
    }

    private void checkPhase(ActorState r) {
        List<Encounter.PhaseDef> ph = r.def.phases();
        while (r.alive() && r.phaseIdx + 1 < ph.size() && r.hp / r.maxHp() < ph.get(r.phaseIdx + 1).hpBelow()) enterPhase(r, r.phaseIdx + 1, "hp");
    }

    private void enterPhase(ActorState r, int idx, String cause) {
        String from = r.phase();
        if (r.cast != null) interrupt(r, "phase", null, 0, null);
        r.phaseScope.cancel("phase");
        Encounter.PhaseDef p = r.def.phases().get(idx);
        r.phaseScope = scope(r.scope, "phase:" + p.id());
        r.phaseIdx = idx;
        r.moveDest = null;
        r.transitionUntil = tick + p.transitionTicks();
        r.nextDecision = tick + p.transitionTicks();
        emit("phase", r, null, null, r.pos, "phase", p.id(), "name", p.name(), "from", from, "cause", cause,
                "duration", p.transitionTicks(), "fx", p.fx(), "anim", p.anim());
        run(p.onEnter(), new Ctx(r, r, r.pos, 1, r.phaseScope, "phase:" + p.id(), null));
    }

    private void sweepCancelled() {
        for (Tele t : new ArrayList<>(telegraphs))
            if (!t.scope.active()) {
                telegraphs.remove(t);
                emit("cancel", byId.get(t.view.caster()), null, t.view.ability(), t.view.center(), "ref", t.view.id(), "kind", "telegraph",
                        "reason", t.scope.cancelledBecause());
            }
        for (Proj p : new ArrayList<>(projectiles))
            if (!p.scope.active()) {
                projectiles.remove(p);
                emit("cancel", byId.get(p.caster()), null, null, null, "ref", p.id(), "kind", "projectile", "reason", p.scope.cancelledBecause());
            }
    }

    // ================================================================== movement

    private void faceNow(ActorState a, Vec3 p) {
        if (a.posedTick == tick) return;
        if (p != null && a.pos.distXZ(p) > 1e-6) a.yaw = Geometry.wrapYaw(a.pos.yawTo(p));
    }

    private void move() {
        for (ActorState a : actors) {
            if (terrain != null) { moveOnTerrain(a); continue; }
            Vec3 start = a.pos;
            a.movedThisTick = false;
            if (!a.alive()) continue;
            boolean posed = a.posedTick == tick;
            Vec3 p = a.pos;
            for (int k = 0; k < a.forced.size(); k++) {
                double[] f = a.forced.get(k);
                p = new Vec3(p.x() + f[0], p.y(), p.z() + f[1]);
                if (--f[2] <= 0) { a.forced.remove(k); k--; }
            }
            boolean walking = false;
            Vec3 heading = null;
            if (!posed && a.moveDest != null && a.cast == null && !a.transitioning() && !a.hasFlag("stun") && !a.hasFlag("root")) {
                double step = a.moveSpeed() / 20.0;
                Vec3 d = a.moveDest.sub(p).withY(0);
                double len = d.lenXZ();
                if (len <= step) { p = a.moveDest; a.moveDest = null; }
                else p = p.add(d.mul(step / len));
                walking = len > 1e-6;
                heading = a.moveDest != null ? a.moveDest : p.add(d);
            }
            a.pos = enc.arena().clamp(p, a.radius());
            a.movedThisTick = walking && start.distXZ(a.pos) > 1e-6;
            if (posed) { a.movedThisTick = a.poseMoved; continue; }
            Vec3 look = null;
            if (a.cast != null) {
                ActorState t = a.cast.target == null ? null : byId.get(a.cast.target);
                look = t != null && t != a ? t.pos : a.cast.point;
            } else if (walking) look = heading;
            else if (a.face != null && byId.containsKey(a.face)) look = byId.get(a.face).pos;
            if (look != null && a.pos.distXZ(look) > 1e-6) a.yaw = turn(a.yaw, a.pos.yawTo(look));
        }
        separate();
    }

    /** {@link #move()} for one actor when obstacles exist: swept forced motion, path following, stuck detection. */
    private void moveOnTerrain(ActorState a) {
        Vec3 start = a.pos;
        a.movedThisTick = false;
        if (!a.alive()) return;
        boolean posed = a.posedTick == tick;
        double r = a.radius();
        Vec3 p = a.pos;
        for (int k = 0; k < a.forced.size(); k++) {
            double[] f = a.forced.get(k);
            Vec3 want = new Vec3(p.x() + f[0], p.y(), p.z() + f[1]);
            Vec3 got = terrain.stop(p, want, r);
            int wall = terrain.lastHit;
            p = got;
            if (wall >= 0) {
                a.forced.clear();
                emit("displace", a, null, null, p, "to", p.toArray(), "duration", 0, "blocked", terrain.id(wall), "reason", "blocked");
                break;
            }
            if (--f[2] <= 0) { a.forced.remove(k); k--; }
        }
        boolean walking = false;
        Vec3 heading = null;
        if (!posed && a.moveDest != null && a.cast == null && !a.transitioning() && !a.hasFlag("stun") && !a.hasFlag("root")) {
            if (a.path == null || a.path.isEmpty()) a.path = new ArrayList<>(List.of(a.moveDest));
            double step = a.moveSpeed() / 20.0, left = step;
            // net progress since the previous walking tick, so a step undone by body separation does not count
            double progress = a.walkFrom == null ? step : start.distXZ(a.walkFrom);
            a.walkFrom = start;
            walking = p.distXZ(a.moveDest) > 1e-6;
            while (left > 1e-12 && a.moveDest != null) {
                Vec3 wp = a.path.get(0);
                Vec3 d = wp.sub(p).withY(0);
                double len = d.lenXZ();
                heading = len > 1e-9 ? wp : heading;
                if (len <= left) {
                    Vec3 got = terrain.slide(p, wp, r);
                    if (got.distXZ(wp) > 1e-6) { p = got; break; }
                    if (len > 1e-9) heading = wp.add(d);
                    p = wp;
                    left -= len;
                    a.path.remove(0);
                    if (a.path.isEmpty()) { a.moveDest = null; a.path = null; }
                } else {
                    p = terrain.slide(p, p.add(d.mul(left / len)), r);
                    left = 0;
                }
            }
            if (a.moveDest != null) {
                a.stuck = progress < step * 0.25 ? a.stuck + 1 : 0;
                if (a.stuck == STUCK_REPLAN_TICKS) {
                    PathResult pr = terrain.path(p, a.moveDest, r);
                    if (pr.ok()) a.path = new ArrayList<>(pr.points());
                    else abandonMove(a, pr.code(), pr.reason(), pr);
                } else if (a.stuck >= STUCK_GIVE_UP_TICKS) abandonMove(a, "stuck", a.id + " made no progress toward its destination for " + a.stuck + " ticks", null);
            } else { a.stuck = 0; a.walkFrom = null; }
        } else a.walkFrom = null;
        Vec3 np = enc.arena().clamp(p, r);
        if (terrain.blocking(np, r) >= 0 && terrain.blocking(start, r) < 0) np = start;
        a.pos = np;
        a.movedThisTick = walking && start.distXZ(a.pos) > 1e-6;
        if (posed) { a.movedThisTick = a.poseMoved; return; }
        Vec3 look = null;
        if (a.cast != null) {
            ActorState t = a.cast.target == null ? null : byId.get(a.cast.target);
            look = t != null && t != a ? t.pos : a.cast.point;
        } else if (walking) look = heading;
        else if (a.face != null && byId.containsKey(a.face)) look = byId.get(a.face).pos;
        if (look != null && a.pos.distXZ(look) > 1e-6) a.yaw = turn(a.yaw, a.pos.yawTo(look));
    }

    /** Ticks without progress before the route is re-planned, and before the move is dropped with a {@code reject}. */
    static final int STUCK_REPLAN_TICKS = 10, STUCK_GIVE_UP_TICKS = 30;

    private void abandonMove(ActorState a, String code, String why, PathResult pr) {
        String source = a.moveSource == null ? "policy" : a.moveSource;
        a.moveDest = null;
        a.path = null;
        a.stuck = 0;
        a.walkFrom = null;
        rejectionCount++;
        if (rejections.size() < opts.maxRejections()) rejections.add(Diagnostic.runtime(code, tick, a.id, source + " move: " + why, "the destination was dropped; issue a new move"));
        emit("reject", a, null, null, a.pos, "code", code, "reason", why, "source", source, "choice", "move",
                "hint", "the destination was dropped; issue a new move", "path", pr == null ? null : points(pr.points()));
    }

    private static double turn(double from, double to) {
        double d = Geometry.wrapYaw(to - from);
        if (Math.abs(d) <= TURN_DEG_PER_TICK) return Geometry.wrapYaw(to);
        return Geometry.wrapYaw(from + Math.signum(d) * TURN_DEG_PER_TICK);
    }

    private void separate() {
        for (int i = 0; i < actors.size(); i++) {
            ActorState a = actors.get(i);
            if (!a.alive()) continue;
            boolean pa = a.posedTick == tick;
            for (int j = i + 1; j < actors.size(); j++) {
                ActorState b = actors.get(j);
                if (!b.alive()) continue;
                boolean pb = b.posedTick == tick;
                if (pa && pb) continue;
                double min = a.radius() + b.radius();
                double dx = b.pos.x() - a.pos.x(), dz = b.pos.z() - a.pos.z();
                double d = StrictMath.sqrt(dx * dx + dz * dz);
                if (d >= min) continue;
                if (d < 1e-9) {
                    double ang = StrictMath.toRadians((i * 137 + j * 71) % 360);
                    dx = StrictMath.cos(ang); dz = StrictMath.sin(ang); d = 1e-9;
                } else { dx /= d; dz /= d; }
                double overlap = min - d;
                double ma = a.radius() * a.radius(), mb = b.radius() * b.radius();
                double sa, sb;
                if (pa) { sa = 0; sb = 1; }
                else if (pb) { sa = 1; sb = 0; }
                else { sa = mb / (ma + mb); sb = ma / (ma + mb); }
                if (terrain != null) { separateOnTerrain(a, b, pa, pb, dx, dz, overlap * sa, overlap * sb); continue; }
                if (!pa) a.pos = enc.arena().clamp(new Vec3(a.pos.x() - dx * overlap * sa, a.pos.y(), a.pos.z() - dz * overlap * sa), a.radius());
                if (!pb) b.pos = enc.arena().clamp(new Vec3(b.pos.x() + dx * overlap * sb, b.pos.y(), b.pos.z() + dz * overlap * sb), b.radius());
            }
        }
    }

    /** Body separation that never pushes into a wall: whatever one side cannot take is handed to the other. */
    private void separateOnTerrain(ActorState a, ActorState b, boolean pa, boolean pb, double dx, double dz, double pushA, double pushB) {
        if (!pa) {
            Vec3 from = a.pos;
            a.pos = terrain.stop(from, new Vec3(from.x() - dx * pushA, from.y(), from.z() - dz * pushA), a.radius());
            double shortA = pushA - from.distXZ(a.pos);
            if (!pb && shortA > 1e-9) pushB += shortA;
        }
        if (!pb) {
            Vec3 from = b.pos;
            b.pos = terrain.stop(from, new Vec3(from.x() + dx * pushB, from.y(), from.z() + dz * pushB), b.radius());
            double shortB = pushB - from.distXZ(b.pos);
            if (!pa && shortB > 1e-9) {
                Vec3 af = a.pos;
                a.pos = terrain.stop(af, new Vec3(af.x() - dx * shortB, af.y(), af.z() - dz * shortB), a.radius());
            }
        }
    }

    private void updateAction(ActorState a) {
        String act, anim = null, ab = null;
        if (!a.alive) act = "dead";
        else if (a.transitioning()) { act = "transition"; anim = a.phaseDef().anim(); }
        else if (a.hasFlag("stun")) act = "stunned";
        else if (a.lastReleaseTick == tick) {
            act = "release"; ab = a.lastReleaseAbility;
            anim = enc.abilities().get(ab).anim().get("release");
        } else if (a.cast != null) {
            ab = a.cast.ability.id();
            Map<String, String> an = a.cast.ability.anim();
            switch (a.cast.stage) {
                case "windup" -> { act = "cast"; anim = an.get("cast"); }
                case "charge" -> { act = "charge"; anim = an.getOrDefault("charge", an.get("cast")); }
                default -> { act = "recover"; anim = an.get("release"); }
            }
        } else if (a.movedThisTick) act = "move";
        else act = "idle";
        if (!act.equals(a.action) || !java.util.Objects.equals(ab, a.actionAbility)) a.actionTick = tick;
        a.action = act;
        a.actionAnim = anim;
        a.actionAbility = ab;
    }

    /** Frame helpers for recorders: anim name, ability and start tick of the current action, and stage progress 0..1. */
    public String actionAnim(ActorView v) { return ((ActorState) v).actionAnim; }
    public String actionAbility(ActorView v) { return ((ActorState) v).actionAbility; }
    public int actionTick(ActorView v) { return ((ActorState) v).actionTick; }

    public Double actionProgress(ActorView v) {
        ActorState a = (ActorState) v;
        if (a.cast == null || a.lastReleaseTick == tick) return null;
        int len = a.cast.stageEnd - a.cast.stageStart;
        if (len <= 0) return 1.0;
        return Math.max(0, Math.min(1, (tick + 1 - a.cast.stageStart) / (double) len));
    }

    /** Current focus: cast target, else facing target (for renderers / debugging). */
    public String focusOf(ActorView v) {
        ActorState a = (ActorState) v;
        if (a.cast != null && a.cast.target != null && !a.cast.target.equals(a.id)) return a.cast.target;
        return a.face;
    }

    // ================================================================== end / digest / outcome

    private String winner;
    private String reason;

    private void checkEnd() {
        List<String> standing = new ArrayList<>();
        boolean any = false;
        for (ActorState a : actors) {
            if (a.owner != null) continue;
            any = true;
            if (a.alive() && !standing.contains(a.team)) standing.add(a.team);
        }
        if (any && standing.size() <= 1) {
            finished = true;
            winner = standing.isEmpty() ? null : standing.get(0);
            reason = standing.isEmpty() ? "wipe" : "victory";
        } else if (tick + 1 >= enc.maxTicks()) {
            finished = true;
            winner = null;
            reason = "timeout";
        }
    }

    private long h;

    private void mix(long v) { h = (h ^ v) * 0x100000001b3L; h ^= h >>> 29; }
    private void mixD(double v) { mix(Double.doubleToLongBits(v)); }

    private long tickDigest() {
        h = 0xcbf29ce484222325L;
        mix(tick);
        for (ActorState a : actors) {
            if (a.removed && a.removedTick < tick) continue;
            mix(Rng.fnv(a.id));
            mix(a.alive ? 1 : 0);
            mixD(a.hp);
            mixD(a.pos.x()); mixD(a.pos.y()); mixD(a.pos.z());
            mixD(a.yaw);
            mix(a.phaseIdx);
            mix(a.transitionUntil);
            if (a.cast != null) { mix(Rng.fnv(a.cast.ability.id())); mix(Rng.fnv(a.cast.stage)); mix(a.cast.stageEnd); }
            for (Map.Entry<String, double[]> e : a.res.entrySet()) mixD(e.getValue()[0]);
            for (ActorState.StatusInst s : a.statuses) { mix(Rng.fnv(s.def.id())); mix(s.stacks); mix(s.expires); }
            for (ActorState.ShieldInst s : a.shields) mixD(s.amount);
            if (a.moveDest != null) { mixD(a.moveDest.x()); mixD(a.moveDest.z()); }
            for (Map.Entry<String, Double> e : a.threat.entrySet()) { mix(Rng.fnv(e.getKey())); mixD(e.getValue()); }
            for (Map.Entry<String, Integer> e : a.cooldowns.entrySet()) { mix(Rng.fnv(e.getKey())); mix(e.getValue()); }
            mix(a.gcdReady);
            mix(a.nextDecision);
            mix(Rng.fnv(a.control));
            mix(a.externalLock ? 1 : 0);
            mix(a.face == null ? 0 : Rng.fnv(a.face));
            for (double[] f : a.forced) { mixD(f[0]); mixD(f[1]); mixD(f[2]); }
            if (terrain != null) {
                mix(a.stuck);
                if (a.moveDest != null && a.path != null) for (Vec3 w : a.path) { mixD(w.x()); mixD(w.z()); }
            }
            if (a.cast != null) mix(a.cast.external ? 1 : 0);
            mix(a.policyRng.state());
            mix(a.combatRng.state());
        }
        mix(telegraphs.size());
        mix(projectiles.size());
        return h;
    }

    private Outcome buildOutcome() {
        Map<String, String> phases = new LinkedHashMap<>();
        Map<String, Map<String, Object>> stats = new LinkedHashMap<>();
        for (ActorState a : actors) {
            if (a.phase() != null) phases.put(a.id, a.phase());
            if (a.owner != null) continue;
            Map<String, Object> s = new LinkedHashMap<>();
            s.put("alive", a.alive());
            s.put("hp", round2(a.hp));
            for (Map.Entry<String, double[]> e : a.stats.entrySet()) s.put(e.getKey(), round2(e.getValue()[0]));
            stats.put(a.id, s);
        }
        return new Outcome(winner, reason, tick, seed, digest(), phases, stats, rejectionCount, List.copyOf(rejections));
    }
}
