package studio.combat.ai.api;

import java.util.List;

public record Decision(Intent intent, DecisionTrace trace, List<ClaimRequest> claims) {

    public record ClaimRequest(String key, int ttlTicks) {}

    public Decision {
        claims = List.copyOf(claims);
    }
}
