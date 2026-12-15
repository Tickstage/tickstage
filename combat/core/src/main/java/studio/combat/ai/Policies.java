package studio.combat.ai;

import studio.combat.sim.Decision;
import studio.combat.sim.DecisionPolicy;

/** Built-in policies selectable from data via {@code brain.policy}. */
public final class Policies {
    private Policies() {}

    public static DecisionPolicy builtin(String name) {
        if ("idle".equals(name)) return ctx -> new Decision.Hold(null, "idle policy");
        return new StandardPolicy();
    }
}
