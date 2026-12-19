package studio.combat.paper.engine;

public record SessionConfig(int lingerTicks, int stopLingerTicks, boolean record, String takeoverControl, double leaveDistance,
                            int drawEveryTicks, double particleStep, int actionBarEvery, int fxMaxActive, int fxMaxPerTick) {
    public static final int DEFAULT_FX_ACTIVE = 32;
    public static final int DEFAULT_FX_PER_TICK = 8;

    public static SessionConfig defaults() {
        return new SessionConfig(200, 60, true, "scripted", 8, 2, 0.5, 5, DEFAULT_FX_ACTIVE, DEFAULT_FX_PER_TICK);
    }

    public SessionConfig withLinger(int linger, int stopLinger) {
        return new SessionConfig(linger, stopLinger, record, takeoverControl, leaveDistance, drawEveryTicks, particleStep, actionBarEvery, fxMaxActive, fxMaxPerTick);
    }
}
