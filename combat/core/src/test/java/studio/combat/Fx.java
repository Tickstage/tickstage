package studio.combat;

import studio.combat.json.Json;
import studio.combat.model.Encounter;
import studio.combat.model.EncounterLoader;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

/** Test helpers. */
final class Fx {
    private Fx() {}

    static Path examples() { return Path.of(System.getProperty("combat.examples", "../../examples/combat")); }

    static String example(String name) {
        try { return Files.readString(examples().resolve(name)); } catch (IOException e) { throw new RuntimeException(e); }
    }

    static Encounter load(String json, String... sets) { return EncounterLoader.load(json, List.of(sets)); }

    record Run(Simulation sim, Map<String, Object> replay) {
        @SuppressWarnings("unchecked")
        List<Map<String, Object>> events() { return (List<Map<String, Object>>) replay.get("events"); }

        List<Map<String, Object>> events(String type) {
            List<Map<String, Object>> l = new ArrayList<>();
            for (Map<String, Object> e : events()) if (type.equals(e.get("type"))) l.add(e);
            return l;
        }

        int tickOf(String type) { return events(type).isEmpty() ? -1 : ((Number) events(type).get(0).get("tick")).intValue(); }
    }

    static Run run(Encounter e, long seed) { return run(e, seed, s -> {}); }

    static Run run(Encounter e, long seed, Consumer<Simulation> setup) {
        Simulation sim = new Simulation(e, SimOptions.defaults().withSeed(seed));
        ReplayRecorder rec = new ReplayRecorder(sim, 100);
        setup.accept(sim);
        sim.run();
        return new Run(sim, rec.toJson());
    }

    @SuppressWarnings("unchecked")
    static Map<String, Object> tree(String json) { return (Map<String, Object>) Json.parse(json); }

    /**
     * A tiny two-actor arena: hero (team a) vs brute (team b, two phases). Both scripted by default so tests drive
     * them precisely through inputs. %INPUTS% is replaced by the given input array body.
     */
    static String duel(String inputs) {
        return """
            {
              "format": "studio.encounter", "version": 1, "id": "duel", "seed": 1, "maxTicks": 400,
              "arena": { "shape": "circle", "center": [0, 64, 0], "radius": 20 },
              "statuses": [ { "id": "dazed", "durationTicks": 30, "flags": ["stun"] } ],
              "abilities": [
                { "id": "smite", "target": "enemy", "range": 30, "effects": [ { "type": "damage", "amount": 400 } ] },
                { "id": "jab", "target": "enemy", "range": 30, "cooldownTicks": 40, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "poke", "target": "enemy", "range": 30, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "free", "target": "enemy", "range": 30, "triggersGcd": false, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "big", "target": "enemy", "range": 30, "cost": { "mana": 50 }, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "near", "target": "enemy", "range": 2, "effects": [ { "type": "damage", "amount": 1 } ] },
                { "id": "kick", "target": "enemy", "range": 30, "triggersGcd": false, "effects": [ { "type": "interrupt", "lockoutTicks": 60 } ] },
                { "id": "doom", "target": "enemy", "range": 30, "effects": [ { "type": "area", "shape": "circle", "radius": 3, "warnTicks": 40,
                    "effects": [ { "type": "damage", "amount": 500 } ] } ] },
                { "id": "delayed", "target": "enemy", "range": 30, "effects": [ { "type": "delay", "ticks": 30, "effects": [ { "type": "damage", "amount": 500 } ] } ] },
                { "id": "bolt", "target": "enemy", "range": 30, "effects": [ { "type": "projectile", "speed": 2, "effects": [ { "type": "damage", "amount": 500 } ] } ] },
                { "id": "dot", "target": "enemy", "range": 30, "effects": [ { "type": "repeat", "count": 10, "everyTicks": 10, "effects": [ { "type": "damage", "amount": 20 } ] } ] },
                { "id": "charge_up", "target": "enemy", "range": 30, "windupTicks": 100, "effects": [ { "type": "damage", "amount": 900 } ] },
                { "id": "call", "target": "none", "effects": [ { "type": "spawn", "template": "imp", "count": 2 } ] },
                { "id": "guard", "target": "self", "triggersGcd": false, "effects": [ { "type": "shield", "amount": 100, "durationTicks": 50 } ] },
                { "id": "imp_bite", "target": "enemy", "range": 40, "effects": [ { "type": "damage", "amount": 1 } ] }
              ],
              "templates": [ { "id": "imp", "role": "minion", "hp": 50, "abilities": ["imp_bite"], "gcdTicks": 20,
                               "brain": { "rangeMax": 40, "rules": [ { "ability": "imp_bite" } ] } } ],
              "actors": [
                { "id": "hero", "team": "a", "role": "hero", "pos": [0, 64, -5], "hp": 1000, "control": "scripted", "gcdTicks": 10,
                  "resources": { "mana": { "max": 60 } },
                  "abilities": ["smite", "jab", "poke", "free", "big", "near", "kick", "guard"] },
                { "id": "brute", "team": "b", "role": "boss", "pos": [0, 64, 5], "hp": 1000, "control": "scripted", "gcdTicks": 0,
                  "abilities": ["doom", "delayed", "bolt", "dot", "charge_up", "call"],
                  "phases": [ { "id": "p1" }, { "id": "p2", "hpBelow": 0.8, "transitionTicks": 20, "abilities": ["doom", "poke"] } ] }
              ],
              "inputs": [ %INPUTS% ]
            }
            """.replace("%INPUTS%", inputs);
    }

    static String in(int tick, String actor, String kind, String extra) {
        return "{ \"tick\": " + tick + ", \"actor\": \"" + actor + "\", \"kind\": \"" + kind + "\"" + (extra.isEmpty() ? "" : ", " + extra) + " }";
    }

    static String cast(int tick, String actor, String ability, String target) {
        return in(tick, actor, "cast", "\"ability\": \"" + ability + "\"" + (target == null ? "" : ", \"target\": \"" + target + "\""));
    }
}
