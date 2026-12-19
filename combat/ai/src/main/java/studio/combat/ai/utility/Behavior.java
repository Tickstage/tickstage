package studio.combat.ai.utility;

import java.util.List;
import studio.combat.ai.api.Intent;
import studio.combat.ai.api.PerceivedActor;

public interface Behavior {

    record Plan(Intent intent, String failReason, String failDetail) {
        public static Plan ok(Intent intent) { return new Plan(intent, null, null); }
        public static Plan fail(String reason, String detail) { return new Plan(null, reason, detail); }
        public boolean ok() { return intent != null; }
    }

    default List<PerceivedActor> targets(EvalContext base) { return null; }

    Plan plan(EvalContext ctx);

    default String describe(EvalContext ctx) { return getClass().getSimpleName(); }
}
