// Only the player's inputs change. The exact materialized encounter, including both
// actors, their effects and the encounter clock, is loaded by the combat core.
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import studio.combat.json.JsonWriter;
import studio.combat.model.EncounterLoader;
import studio.combat.paper.engine.LiveRules;
import studio.combat.replay.ReplayRecorder;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.SimOptions;
import studio.combat.sim.Simulation;

class A8Basic {
    public static void main(String[] args) throws Exception {
        var encounter = EncounterLoader.load(Files.readString(Path.of(args[0])), List.of());
        if (!encounter.inputs().isEmpty()) throw new IllegalArgumentException("unexpected inputs");
        String player = args[2], boss = args[3], primary = args[4];
        var rules = new LiveRules(true, false, true, Double.parseDouble(args[5]), Double.parseDouble(args[6]),
                false, Map.of(), Map.of(), Map.of(), Map.of());
        for (int i = 7; i < args.length; i++) {
            try (var sim = new Simulation(encounter, SimOptions.defaults().withSeed(Long.parseLong(args[i])))) {
                var recorder = new ReplayRecorder(sim, 100);
                sim.submit(Input.director(0, new Input.Director("control", player, null, null, null, null, "scripted", null)));
                int ready = 0;
                while (!sim.finished()) {
                    var me = sim.actor(player);
                    var target = sim.actor(boss);
                    int tick = sim.tick();
                    if (me.alive() && !me.transitioning() && !me.hasFlag("stun") && me.castAbility() == null
                            && target.alive() && target.targetable()) {
                        boolean approach = me.pos().distXZ(target.pos()) > 3 || !sim.canSee(player, boss);
                        if (!approach && !primary.isEmpty()) {
                            // Do not mix in vanilla fallback hits while the mapped attack is cooling down.
                            var attack = Decision.cast(primary, boss, "primary");
                            var rejection = sim.check(player, attack);
                            if (rejection == null) sim.submit(Input.actor(tick, player, attack));
                            else approach = "out_of_range".equals(rejection.code());
                        } else if (!approach && tick >= ready) {
                            // Unarmed, fully charged ordinary attacks. The Paper adapter applies scale and cap.
                            sim.submit(Input.externalDamage(tick, player, boss, rules.attack(1, 1), "melee"));
                            ready = tick + 5;
                        }
                        if (approach) {
                            var move = Decision.move(target.pos(), boss, "approach");
                            if (sim.check(player, move) == null) sim.submit(Input.actor(tick, player, move));
                        }
                    }
                    sim.step();
                }
                if ("victory".equals(sim.outcome().reason()) && sim.actor(player).team().equals(sim.outcome().winner())) {
                    Files.writeString(Path.of(args[1]), JsonWriter.write(recorder.toJson()));
                    return;
                }
            }
        }
        System.exit(4); // No ordinary-attack win in this seed set.
    }
}
