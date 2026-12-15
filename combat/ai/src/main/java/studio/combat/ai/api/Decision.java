package studio.combat.ai.api;

import java.util.List;

/**
 * 决策结果：意图 + 解释追踪 + 想写进本队黑板的认领请求（由宿主按确定顺序应用）。
 */
public record Decision(Intent intent, DecisionTrace trace, List<ClaimRequest> claims) {

    public record ClaimRequest(String key, int ttlTicks) {}

    public Decision {
        claims = List.copyOf(claims);
    }
}
