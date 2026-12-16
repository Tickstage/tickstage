package studio.combat.paper.engine;

import java.io.IOException;
import java.util.UUID;

public interface LivePlayerPort extends PlayerPort {
    void bind(UUID player, double actorMax, LiveRules rules);
    void restore(UUID player);
    double maxHealth(UUID player);
    boolean eligible(UUID player);
    void applyDamage(UUID player, double amount, boolean lethal, boolean core);
    void applyHeal(UUID player, double amount);
    void syncHealth(UUID player, double health);
    void displace(UUID player, double[] destination);
    void reward(UUID player, DropTable.Reward reward, String world, double[] deathPoint) throws IOException;
}
