package studio.combat.ai;

import java.util.Map;

final class MainAccess {
    private MainAccess() {}

    static Map<String, Object> findProfile(Map<String, Object> scenario, String id) {
        return studio.combat.ai.cli.Main.findProfilePublic(scenario, id);
    }
}
