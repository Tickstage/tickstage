package studio.combat.paper.engine;

public record ActorFrame(double x, double y, double z, float yaw, String action, double progress, boolean alive,
                         double hpFrac, String label, int glowRgb, boolean bodyHidden, int tick) {}
