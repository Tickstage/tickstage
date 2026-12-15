package studio.combat.model;

import java.util.LinkedHashMap;
import java.util.Map;

import static studio.combat.model.Schema.opt;
import static studio.combat.model.Schema.req;
import static studio.combat.model.T.*;

/** The single source of truth for the shape of {@code studio.encounter} v1. */
public final class EncounterSchema {
    private EncounterSchema() {}

    public static final String FORMAT = "studio.encounter";
    public static final int VERSION = 1;
    public static final int TICK_RATE = 20;
    public static final double BIG = Double.MAX_VALUE;
    public static final int MAX_OBSTACLES = 256;

    public static final String[] TARGET_SELECTORS = {
            "self", "focus", "lowestAlly", "lowestOtherAlly", "castingEnemy", "nearestEnemy", "farthestEnemy",
            "randomEnemy", "lowestEnemy", "focusPoint", "selfPoint", "randomEnemyPoint", "role:<role>"};

    /** Effect `type` -> object definition name. Tests assert every compiled effect kind appears here. */
    public static final Map<String, String> EFFECTS = effects();

    private static final Schema SCHEMA = build();

    public static Schema schema() { return SCHEMA; }

    private static Map<String, String> effects() {
        Map<String, String> m = new LinkedHashMap<>();
        for (String k : new String[]{"damage", "heal", "shield", "status", "cleanse", "area", "delay", "repeat", "projectile", "spawn", "move", "interrupt", "resource", "threat", "cue"})
            m.put(k, "Effect." + k);
        return m;
    }

    private static Schema build() {
        T effects = array(union("Effect"));
        T on = oneOf("target", "caster");
        T ticks = integer(0, 72000);
        T ticks1 = integer(1, 72000);
        T amount = num(0, 1e9);
        T frac = num(0, 1);
        Schema s = new Schema("Encounter", true);
        s.obj("Encounter", "Root document of an encounter (20 tick/s, Y up, 1.0 = one block).",
                req("format", constStr(FORMAT), "always \"studio.encounter\""),
                req("version", constInt(VERSION), "format version; readers reject other versions"),
                req("id", id(), "stable identifier, also the default replay id"),
                opt("name", str(), null, "display name"),
                opt("description", str(), null, "free text"),
                req("seed", integer(0, 9.007199254740991E15), "default RNG seed; CLI --seed overrides"),
                req("maxTicks", ticks1, "hard stop; reaching it ends the run with reason \"timeout\""),
                opt("tickRate", constInt(TICK_RATE), 20, "fixed at 20"),
                opt("decisionIntervalTicks", integer(1, 200), 4, "how often idle actors consult their DecisionPolicy"),
                req("arena", obj("Arena"), "walkable floor; movement is clamped inside it"),
                opt("statuses", array(obj("Status")), null, "status definitions referenced by effects"),
                req("abilities", array(obj("Ability"), 1), "ability definitions; actors list the ids they know"),
                opt("templates", array(obj("Template")), null, "actor blueprints for `spawn` effects and director spawns"),
                req("actors", array(obj("Actor"), 2), "actors present at tick 0, in stable processing order"),
                opt("inputs", array(obj("Input")), null, "timed external inputs (director script / scripted actors)"),
                opt("terrain", obj("Terrain"), null, "optional static obstacles (walls, pillars) on the arena floor layer; omitted = flat arena"));
        s.obj("Terrain", "Static obstacles on the single walkable layer [center.y, center.y+2). Bodies are circles on XZ; "
                        + "movement, forced motion, poses and spawns never enter a move-blocking box, Move decisions path around them.",
                opt("obstacles", array(obj("Obstacle")), null, "axis-aligned block boxes, at most " + MAX_OBSTACLES),
                opt("pathBudget", integer(16, 100000), 2048, "A* node expansions per path query; beyond it a move is rejected with path_budget"));
        s.obj("Obstacle", "Axis-aligned box (opposite corners min/max, blocks). Ignored by the simulation unless it overlaps the layer band.",
                req("id", id(), "unique among obstacles; named in rejections and events"),
                opt("name", str(), null, null),
                req("min", vec3(), "lowest corner [x,y,z]"),
                req("max", vec3(), "highest corner [x,y,z]; every axis must be > min"),
                opt("blocks", array(oneOf("move", "sight")), null, "what it blocks; default both. move: walking, forced motion, poses, spawns; sight: requiresSight abilities and cover effects"),
                opt("material", str(), null, "renderer hint, e.g. a block id; copied into the replay"),
                opt("tags", array(str()), null, null));
        s.obj("Arena", "Flat floor at center.y. circle uses radius, rect uses width (X) and depth (Z).",
                req("shape", oneOf("circle", "rect"), "floor outline"),
                req("center", vec3(), "floor center; y is the ground height"),
                opt("radius", num(1, 512), null, "circle radius in blocks"),
                opt("width", num(1, 1024), null, "rect extent along X"),
                opt("depth", num(1, 1024), null, "rect extent along Z"));
        s.obj("Status", "Timed state on an actor. Modifiers multiply per stack.",
                req("id", id(), "referenced by status/cleanse effects"),
                opt("name", str(), null, null),
                req("durationTicks", ticks1, "duration; re-application refreshes it"),
                opt("maxStacks", integer(1, 99), 1, "re-application adds a stack up to this"),
                opt("tickEveryTicks", ticks1, null, "run onTick every N ticks while active (first pulse N ticks after apply)"),
                opt("onTick", effects, null, "effects per pulse; caster = applier, target = holder"),
                opt("modifiers", obj("Modifiers"), null, "multipliers"),
                opt("flags", array(oneOf("stun", "silence", "root", "untargetable", "invulnerable", "taunt")), null,
                        "stun: no actions/moves; silence: no casts; root: no moves; taunt: holder's focus is forced to the applier"),
                opt("fx", str(), null, "presentation id carried by status events"));
        s.obj("Modifiers", "Multipliers (1 = unchanged), raised to the stack count.",
                opt("damageDealt", num(0, 100), 1, null),
                opt("damageTaken", num(0, 100), 1, null),
                opt("healingTaken", num(0, 100), 1, null),
                opt("moveSpeed", num(0, 100), 1, null));
        s.obj("Ability", "Cast pipeline: windup -> [charge] -> release (effects run) -> recovery.",
                req("id", id(), null),
                opt("name", str(), null, null),
                req("target", oneOf("enemy", "ally", "self", "point", "none"), "what a decision must name"),
                opt("range", num(0, 256), 0, "max distance (blocks, center to target edge) at start and release"),
                opt("cost", map(num(0, 1e9)), null, "resource -> amount, paid at release"),
                opt("cooldownTicks", ticks, 0, "starts at release"),
                opt("windupTicks", ticks, 0, "interruptible cast time before release (0 = instant)"),
                opt("charge", obj("Charge"), null, "optional hold stage after windup; scales numeric effects"),
                opt("recoveryTicks", ticks, 0, "after-release lock; not interruptible"),
                opt("interruptible", bool(), true, "whether interrupt effects/stuns can stop windup and charge"),
                opt("triggersGcd", bool(), true, "starts the actor's global cooldown"),
                opt("anim", obj("Bindings"), null, "animation names per stage, copied into frames"),
                opt("fx", obj("Bindings"), null, "presentation ids per stage, copied into events"),
                req("effects", effects, "run at release; composable"),
                opt("tags", array(str()), null, null),
                opt("requiresSight", bool(), false, "enemy/ally/point targets must be visible (no sight-blocking obstacle) at cast start and release"));
        s.obj("Charge", "Hold stage. scale = 1 + (maxScale-1) * held/maxTicks.",
                req("minTicks", ticks, "earliest legal early release"),
                req("maxTicks", ticks1, "auto release when reached"),
                opt("maxScale", num(0, 100), 1, "multiplier at full charge"));
        s.obj("Bindings", "Stage -> name.",
                opt("cast", str(), null, null), opt("charge", str(), null, null), opt("release", str(), null, null),
                opt("hit", str(), null, null), opt("interrupt", str(), null, null));
                s.obj("Template", "Actor blueprint for spawns. Spawned ids are <owner>.<template>.<n>.", concat(new Schema.Field[]{
                req("id", id(), null),
                opt("team", id(), null, "defaults to the owner's team"),
                opt("lifetimeTicks", ticks1, null, "despawn after this many ticks"),
        }, actorBody()));
        s.obj("Actor", "An actor present at tick 0.", concat(new Schema.Field[]{
                req("id", id(), null),
                req("team", id(), "actors on the same team are allies"),
                req("pos", vec3(), "spawn position (blocks)"),
                opt("yaw", num(-3600, 3600), 0, "Minecraft yaw in degrees: 0 faces +Z, 90 faces -X"),
                opt("control", oneOf("auto", "scripted", "mixed"), "auto", "who decides: policy only / inputs only / inputs pre-empt policy"),
                opt("phases", array(obj("Phase")), null, "ordered phases; first has no hpBelow"),
        }, actorBody()));
        s.obj("Resource", "A spendable pool.",
                req("max", num(0, 1e9), null),
                opt("start", num(0, 1e9), null, "defaults to max"),
                opt("regenPerSecond", num(0, 1e9), 0, null));
        s.obj("Phase", "Forward-only phase. Entering cancels the previous phase scope (pending casts, telegraphs, delayed and repeating effects).",
                req("id", id(), null),
                opt("name", str(), null, null),
                opt("hpBelow", num(0, 1), null, "enter when hp/maxHp < this"),
                opt("transitionTicks", ticks, 0, "busy + invulnerable while transitioning"),
                opt("abilities", array(id()), null, "replaces the usable ability set while in this phase"),
                opt("onEnter", effects, null, "run at phase entry with caster = target = the actor"),
                opt("anim", str(), null, "frame anim while transitioning"),
                opt("fx", str(), null, "carried by the phase event"));
        s.obj("Brain", "Parameters of the built-in policy (ignored by injected external policies).",
                opt("policy", oneOf("standard", "idle"), "standard", null),
                opt("focus", oneOf("threat", "nearest", "lowestHp", "farthest"), "nearest", "how the focus enemy is picked"),
                opt("rangeMin", num(0, 256), 0, "preferred minimum distance to focus"),
                opt("rangeMax", num(0, 256), 2.5, "preferred maximum distance to focus"),
                opt("dodge", bool(), true, "leave hostile telegraphs"),
                opt("reactionTicks", ticks, 6, "a telegraph must be visible this long before the actor reacts"),
                opt("reactionJitterTicks", ticks, 4, "seeded per-decision extra delay 0..N"),
                opt("spread", num(0, 64), 0, "keep at least this distance from allies when repositioning"),
                opt("rules", array(obj("Rule")), null, "first matching legal rule wins"));
        s.obj("Rule", "Priority rule: cast `ability` at `target` when `when` holds.",
                req("ability", id(), null),
                opt("target", str(), "focus", "selector: " + String.join(", ", TARGET_SELECTORS)),
                opt("when", obj("Condition"), null, null),
                opt("note", str(), null, "copied into decision explanations"));
        s.obj("Condition", "All present clauses must hold.",
                opt("selfHpBelow", frac, null, null), opt("selfHpAbove", frac, null, null),
                opt("targetHpBelow", frac, null, null), opt("targetHpAbove", frac, null, null),
                opt("targetCasting", bool(), null, "target is in an interruptible windup/charge"),
                opt("targetLacksStatus", id(), null, null), opt("selfLacksStatus", id(), null, null), opt("selfHasStatus", id(), null, null),
                opt("alliesBelow", obj("CountBelow"), null, "at least count allies (incl. self) under hp"),
                opt("enemiesNear", obj("CountNear"), null, "at least count enemies within radius"),
                opt("phase", id(), null, "self is in this phase"),
                opt("summonsBelow", integer(0, 99), null, "fewer living own summons than this"),
                opt("resourceAbove", map(num(0, 1e9)), null, null),
                opt("chance", frac, null, "seeded roll per evaluation"),
                opt("afterTick", ticks, null, null));
        s.obj("CountBelow", null, req("hp", frac, null), req("count", integer(1, 99), null));
        s.obj("CountNear", null, req("radius", num(0, 256), null), req("count", integer(1, 99), null));
        s.obj("Input", "External input. Actor kinds go through the same legality check as policy decisions.",
                req("tick", ticks, "applied at the start of this tick"),
                req("kind", oneOf("cast", "move", "hold", "release", "stop", "pose", "director", "external_damage"), null),
                opt("actor", id(), null, "required for actor kinds"),
                opt("ability", id(), null, "cast"),
                opt("target", id(), null, "cast or external_damage: target actor id"),
                opt("amount", num(-BIG, BIG), null, "external_damage: positive base damage, checked at runtime"),
                opt("point", vec3(), null, "cast at point / move destination / pose position"),
                opt("yaw", num(-1e9, 1e9), null, "pose: facing in Minecraft yaw degrees (wrapped)"),
                opt("face", str(), null, "move/hold: id of the actor to keep facing"),
                opt("op", oneOf("phase", "spawn", "cue", "control"), null, "director operation"),
                opt("phase", id(), null, "director phase: phase id to enter"),
                opt("template", id(), null, "director spawn"),
                opt("pos", vec3(), null, "director spawn/cue position"),
                opt("team", id(), null, "director spawn team"),
                opt("control", oneOf("auto", "scripted", "mixed"), null, "director control: new mode for actor"),
                opt("fx", str(), null, "director cue"),
                opt("note", str(), null, "copied into events"));

        s.union("Effect", "Composable effect node; `type` selects the variant.", "type", EFFECTS);
        s.obj("Effect.damage", "Damage after shields. amount * scale * (1 ± variance) * dealt * taken.",
                req("amount", amount, null), opt("variance", frac, 0, null), opt("on", on, "target", null), opt("fx", str(), null, null));
        s.obj("Effect.heal", "Restore hp up to maxHp.",
                req("amount", amount, null), opt("variance", frac, 0, null), opt("on", on, "target", null), opt("fx", str(), null, null));
        s.obj("Effect.shield", "Absorb pool consumed before hp, oldest first.",
                req("amount", amount, null), req("durationTicks", ticks1, null), opt("on", on, "target", null), opt("fx", str(), null, null));
        s.obj("Effect.status", "Apply or refresh a status.",
                req("status", id(), null), opt("stacks", integer(1, 99), 1, null), opt("durationTicks", ticks1, null, "override"),
                opt("on", on, "target", null), opt("fx", str(), null, null));
        s.obj("Effect.cleanse", "Remove a status.", req("status", id(), null), opt("on", on, "target", null));
        s.obj("Effect.area", "Shape anchored at release. warnTicks > 0 emits a telegraph and resolves later; hits run nested effects with target = each actor inside.",
                req("shape", oneOf("circle", "ring", "sector", "rect"), null),
                opt("at", oneOf("target", "caster", "point"), "target", "anchor; orientation is caster -> anchor (or caster yaw)"),
                opt("radius", num(0, 256), null, "circle/ring outer/sector"),
                opt("innerRadius", num(0, 256), 0, "ring hole / sector inner radius"),
                opt("angleDeg", num(1, 360), 90, "sector opening"),
                opt("width", num(0, 256), null, "rect width"),
                opt("length", num(0, 256), null, "rect length from anchor forward"),
                opt("warnTicks", ticks, 0, null),
                opt("affects", oneOf("enemies", "allies", "all"), "enemies", "relative to the caster's team"),
                opt("maxTargets", integer(1, 999), null, "nearest first"),
                opt("fx", str(), null, null),
                req("effects", effects, null),
                opt("cover", bool(), false, "true: sight-blocking obstacles between the anchor and an actor shield it; false: crosses obstacles"));
        s.obj("Effect.delay", "Run effects later (cancelled with the caster's phase scope).", req("ticks", ticks1, null), req("effects", effects, null));
        s.obj("Effect.repeat", "Run effects count times, first immediately, then every everyTicks.",
                req("count", integer(1, 999), null), req("everyTicks", ticks1, null), req("effects", effects, null));
        s.obj("Effect.projectile", "Homing projectile; effects run on arrival if target still valid.",
                req("speed", num(0.1, 500), "blocks per second"), opt("fx", str(), null, null), req("effects", effects, null),
                opt("cover", bool(), false, "true: absorbed by a sight-blocking obstacle on the straight line launch point -> target at arrival"));
        s.obj("Effect.spawn", "Summon template actors owned by the caster (cleaned up when the owner dies).",
                req("template", id(), null), opt("count", integer(1, 32), 1, null), opt("spread", num(0, 64), 1.5, "ring radius"),
                opt("at", oneOf("caster", "target", "point"), "caster", null), opt("lifetimeTicks", ticks1, null, "override"));
        s.obj("Effect.move", "Forced displacement spread over `ticks`.",
                opt("who", oneOf("caster", "target"), "caster", null), req("mode", oneOf("toward", "away"), "relative to the other party"),
                req("distance", num(0, 256), null), opt("ticks", ticks1, 4, null), opt("fx", str(), null, null));
        s.obj("Effect.interrupt", "Stop the target's interruptible windup/charge.",
                opt("lockoutTicks", ticks, 0, "interrupted ability also goes on cooldown for this long"), opt("fx", str(), null, null));
        s.obj("Effect.resource", "Add (or remove with negative amount) resource.",
                req("resource", id(), null), req("amount", num(-1e9, 1e9), null), opt("on", on, "target", null));
        s.obj("Effect.threat", "Target's threat toward the caster += amount.", req("amount", num(-1e9, 1e9), null), opt("on", on, "target", null));
        s.obj("Effect.cue", "Presentation-only event (no state change).", opt("fx", str(), null, null), opt("anim", str(), null, null), opt("on", on, "target", null));
        return s;
    }

    private static Schema.Field[] actorBody() {
        return new Schema.Field[]{
                opt("name", str(), null, null),
                req("role", id(), "free label (guardian, healer, boss, ...); used by role:<role> selectors"),
                opt("model", str(), null, "renderer model id"),
                req("hp", num(1, 1e9), "max and starting hp"),
                opt("resources", map(obj("Resource")), null, "resource name -> pool"),
                opt("moveSpeed", num(0, 64), 4, "blocks per second"),
                opt("radius", num(0.1, 16), 0.5, "body radius for ranges, areas and separation"),
                opt("gcdTicks", integer(0, 200), 10, "global cooldown after casts that trigger it"),
                opt("threatMult", num(0, 100), 1, "threat generated per point of damage"),
                opt("abilities", array(id()), null, "known abilities"),
                opt("brain", obj("Brain"), null, "built-in policy parameters"),
                opt("tags", array(str()), null, null)};
    }

    private static Schema.Field[] concat(Schema.Field[] a, Schema.Field[] b) {
        Schema.Field[] r = new Schema.Field[a.length + b.length];
        System.arraycopy(a, 0, r, 0, a.length);
        System.arraycopy(b, 0, r, a.length, b.length);
        return r;
    }
}
