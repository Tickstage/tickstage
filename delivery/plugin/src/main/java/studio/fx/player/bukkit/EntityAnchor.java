package studio.fx.player.bukkit;

import org.bukkit.Location;
import org.bukkit.entity.Entity;
import studio.fx.player.runtime.Anchor;
import studio.fx.player.runtime.AnchorPose;

/** 以实体（通常是玩家）为锚点：位置取脚下，朝向取 yaw。实体失效/死亡后锚点失效。 */
final class EntityAnchor implements Anchor {
    private final Entity entity;
    private final String key;

    EntityAnchor(Entity entity) {
        this.entity = entity;
        this.key = entity.getUniqueId().toString();
    }

    static AnchorPose poseOf(Location l) {
        return new AnchorPose(l.getWorld().getName(), l.getX(), l.getY(), l.getZ(), l.getYaw());
    }

    @Override
    public AnchorPose pose() {
        if (!entity.isValid() || entity.isDead()) {
            return null;
        }
        return poseOf(entity.getLocation());
    }

    @Override
    public boolean moves() {
        return true;
    }

    @Override
    public String key() {
        return key;
    }
}
