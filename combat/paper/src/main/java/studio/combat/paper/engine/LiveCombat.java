package studio.combat.paper.engine;

import studio.combat.sim.ActorView;
import studio.combat.sim.CombatEvent;
import studio.combat.sim.Decision;
import studio.combat.sim.Input;
import studio.combat.sim.Simulation;

import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.function.Consumer;
import java.util.function.Predicate;

final class LiveCombat {
    final LiveRules rules;
    private final Simulation sim;
    private final LivePlayerPort port;
    private final SceneTransform transform;
    private final LootLedger loot;
    private final Map<String, UUID> players = new LinkedHashMap<>();
    private final Map<String, Integer> displacedUntil = new HashMap<>();
    private final Map<UUID, Integer> attacks = new HashMap<>();
    private final Consumer<String> log;
    private int skipped;

    LiveCombat(LiveRules rules, LivePlayerPort port, Simulation sim, SceneTransform transform, long seed, Consumer<String> log) {
        this.rules = rules;
        this.port = port;
        this.sim = sim;
        this.transform = transform;
        this.loot = new LootLedger(seed);
        this.log = log;
    }

    void bind(ActorView actor, UUID id) {
        port.bind(id, actor.maxHp(), rules);
        players.put(actor.id(), id);
        if (port.eligible(id)) port.syncHealth(id, actor.hp() * scale(id, actor));
    }

    void release(String actor) {
        UUID id = players.remove(actor);
        displacedUntil.remove(actor);
        if (id != null) {
            try { port.restore(id); }
            catch (RuntimeException ex) { log.accept("恢复玩家状态失败 " + actor + " " + ex); }
        }
    }

    void close() {
        for (String actor : List.copyOf(players.keySet())) release(actor);
        attacks.clear();
    }

    int skipped() { return skipped; }

    private double scale(UUID id, ActorView actor) { return rules.scale(port.maxHealth(id), actor.maxHp()); }

    boolean canAct(UUID id) {
        if (!port.eligible(id)) return false;
        PlayerPort.Pose pose = port.pose(id);
        return pose != null && !pose.dead() && pose.world().equals(transform.world())
                && sim.encounter().arena().contains(transform.toScene(pose.x(), pose.y(), pose.z()), 0);
    }

    boolean attack(UUID id, String actor, String alias, String target, double base, double cooldown) {
        if (actor == null || !id.equals(players.get(actor)) || !canAct(id) || attacks.getOrDefault(id, -1) == sim.tick()) return false;
        ActorView me = sim.actor(actor), victim = sim.actor(target);
        if (!me.alive() || me.hasFlag("stun") || me.transitioning() || victim == null || !victim.targetable()
                || rules.slots().containsKey(target) || me.team().equals(victim.team())) return false;
        LiveRules.Slot slot = rules.slots().get(actor);
        String primary = slot == null ? null : slot.primaryAbility();
        if (primary != null) {
            Decision.Cast cast = new Decision.Cast(primary, target, null, alias + ":attack");
            var rejection = sim.check(actor, cast);
            if (rejection == null) {
                sim.submit(Input.actor(sim.tick(), actor, cast));
                attacks.put(id, sim.tick());
                return true;
            }
            if (!rules.allowVanilla() || !rejection.code().equals("cooldown")) return false;
        }
        double amount = rules.attack(base, cooldown);
        if (!(amount > 0) || !Double.isFinite(amount)) return false;
        sim.submit(Input.externalDamage(sim.tick(), actor, target, amount, alias + ":melee"));
        attacks.put(id, sim.tick());
        return true;
    }

    void apply(List<CombatEvent> events, Predicate<UUID> joined) {
        for (CombatEvent e : events) {
            switch (e.type()) {
                case "hit", "heal" -> health(e);
                case "death" -> {
                    ActorView mob = sim.actor(e.actor());
                    DropTable table = mob == null ? null : rules.drops().get(mob.def().id());
                    if (table != null) {
                        UUID killer = players.get(e.data().get("by"));
                        loot.death(e.actor(), table, killer, joined).forEach((id, reward) ->
                                port.reward(id, reward, transform.world(), transform.toWorld(e.pos())));
                    }
                }
                case "displace" -> {
                    if (players.containsKey(e.actor()))
                        displacedUntil.merge(e.actor(), e.tick() + ((Number) e.data().get("duration")).intValue(), Math::max);
                }
                default -> {}
            }
        }
        for (String actor : List.copyOf(players.keySet())) {
            UUID id = players.get(actor);
            ActorView a = sim.actor(actor);
            if (!a.alive() || !port.eligible(id)) continue;
            if (rules.coreDamage()) port.syncHealth(id, a.hp() * scale(id, a));
            if (sim.tick() <= displacedUntil.getOrDefault(actor, -1)) {
                var dest = sim.encounter().arena().clamp(a.pos(), Math.max(0.31, a.radius()));
                port.displace(id, transform.toWorld(dest));
            }
        }
    }

    private void health(CombatEvent e) {
        boolean hit = e.type().equals("hit");
        ActorView target = sim.actor(e.target());
        if (target == null) return;
        double net = LiveRules.net(e);
        UUID source = players.get(e.actor());
        if (hit && source != null && rules.drops().containsKey(target.def().id())) loot.hit(e.target(), source, net);
        UUID id = players.get(e.target());
        if (id == null) return;
        if (!port.eligible(id)) { skipped++; return; }
        double amount = net * scale(id, target);
        if (!hit) {
            if (amount > 0) port.applyHeal(id, amount);
            return;
        }
        boolean lethal = !target.alive() && ((Number) e.data().get("hp")).doubleValue() <= 0;
        if (amount > 0 || lethal) {
            if (lethal && rules.spectate()) port.syncHealth(id, 1);
            else port.applyDamage(id, amount, lethal, rules.coreDamage());
        }
    }
}
