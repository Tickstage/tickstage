package studio.combat.sim;

import studio.combat.model.Vec3;

public record TelegraphView(long id, String caster, String team, String ability, String shape, Vec3 center, double yaw, double radius,
                            double innerRadius, double angleDeg, double width, double length, String affects, int startTick, int resolveTick,
                            boolean cover) {
    public TelegraphView(long id, String caster, String team, String ability, String shape, Vec3 center, double yaw, double radius,
                         double innerRadius, double angleDeg, double width, double length, String affects, int startTick, int resolveTick) {
        this(id, caster, team, ability, shape, center, yaw, radius, innerRadius, angleDeg, width, length, affects, startTick, resolveTick, false);
    }

    public boolean touches(Vec3 p, double bodyRadius) {
        return Geometry.touches(shape, center, yaw, radius, innerRadius, angleDeg, width, length, p, bodyRadius);
    }

    public boolean hostileTo(String otherTeam) {
        return switch (affects) {
            case "all" -> true;
            case "allies" -> team.equals(otherTeam);
            default -> !team.equals(otherTeam);
        };
    }
}
