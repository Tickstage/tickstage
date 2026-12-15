package studio.combat.ai;

import java.util.Map;

/** 测试访问 CLI 内部的档案查找。 */
final class MainAccess {
    private MainAccess() {}

    static Map<String, Object> findProfile(Map<String, Object> scenario, String id) {
        return studio.combat.ai.cli.Main.findProfilePublic(scenario, id);
    }
}
