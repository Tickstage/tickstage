package studio.combat.replay;

import studio.combat.model.Schema;

import static studio.combat.model.Schema.opt;
import static studio.combat.model.Schema.req;
import static studio.combat.model.T.*;

/**
 * {@code studio.replay} v1. Open schema: readers MUST ignore unknown fields (forward compatibility); writers only add
 * optional fields within a major version.
 */
public final class ReplaySchema {
    private ReplaySchema() {}

    public static final String FORMAT = "studio.replay";
    public static final int VERSION = 1;

    public static final String[] EVENT_TYPES = {"cast", "charge", "release", "interrupt", "recover", "telegraph", "area", "cancel", "projectile",
            "hit", "heal", "shield", "status", "phase", "death", "spawn", "despawn", "displace", "cue", "control", "reject", "decision"};

    public static final String[] ACTIONS = {"idle", "move", "cast", "charge", "release", "recover", "stunned", "transition", "dead"};

    private static final Schema SCHEMA = new Schema("Replay", false)
            .obj("Replay", "One simulated run, self-contained for an independent renderer.",
                    req("format", constStr(FORMAT), null),
                    req("version", constInt(VERSION), "major version; reject others"),
                    req("id", str(), "encounter id"),
                    req("seed", integer(0, 9.007199254740991E15), null),
                    req("tickRate", constInt(20), null),
                    req("durationTicks", integer(1, 1e9), "number of processed ticks; frames cover ticks 0..durationTicks-1"),
                    opt("conventions", any(), null, "human-readable restatement of units and angles"),
                    opt("arena", any(), null, "copy of the encounter arena"),
                    opt("terrain", any(), null, "equivalent obstacle description (only when the encounter declares terrain); see docs/combat-terrain.md"),
                    req("actors", array(obj("ReplayActor")), "every actor that ever existed, including summons"),
                    req("frames", array(obj("Frame")), "one per tick, in tick order"),
                    req("events", array(obj("Event")), "sorted by (tick, seq)"),
                    opt("checkpoints", array(obj("Checkpoint")), null, "periodic state digests"),
                    opt("summary", any(), null, "outcome and statistics"))
            .obj("ReplayActor", null,
                    req("id", str(), null), req("team", str(), null), req("role", str(), null), req("name", str(), null),
                    opt("model", str(), null, "renderer model id"), opt("radius", num(0, 64), null, null), opt("maxHp", num(0, 1e9), null, null),
                    opt("spawnTick", integer(0, 1e9), 0, null), opt("removedTick", integer(0, 1e9), null, "summons only"),
                    opt("owner", str(), null, null), opt("template", str(), null, null))
            .obj("Frame", "State after the tick was processed.",
                    req("tick", integer(0, 1e9), null), req("actors", array(obj("FrameActor")), "actors that exist at this tick"))
            .obj("FrameActor", null,
                    req("id", str(), null), req("pos", vec3(), "feet position, blocks"), req("yaw", num(-180, 180), "Minecraft yaw degrees"),
                    req("hp", num(0, 1e9), null), req("maxHp", num(0, 1e9), null), req("action", oneOf(ACTIONS), null),
                    req("alive", bool(), null), opt("actionTick", integer(0, 1e9), null, "tick the action started"),
                    opt("anim", str(), null, "animation name bound by the ability/phase"), opt("ability", str(), null, null),
                    opt("progress", num(0, 1), null, "stage progress for cast/charge/recover"), opt("shield", num(0, 1e9), null, null),
                    opt("phase", str(), null, null), opt("target", str(), null, "cast or facing target"),
                    opt("res", any(), null, "resource name -> value"), opt("statuses", array(str()), null, null))
            .obj("Event", "Common fields; type-specific fields are documented in docs/combat.md.",
                    req("tick", integer(0, 1e9), null), req("type", oneOf(EVENT_TYPES), "unknown types must be ignored by readers"),
                    opt("actor", str(), null, "subject / source"), opt("target", str(), null, null), opt("ability", str(), null, null),
                    opt("pos", vec3(), null, null), opt("radius", num(0, 1e9), null, null), opt("duration", integer(0, 1e9), null, "ticks"),
                    opt("fx", str(), null, "presentation binding id"))
            .obj("Checkpoint", null, req("tick", integer(0, 1e9), null), req("digest", str(), "chained state digest after this tick"));

    public static Schema schema() { return SCHEMA; }
}
