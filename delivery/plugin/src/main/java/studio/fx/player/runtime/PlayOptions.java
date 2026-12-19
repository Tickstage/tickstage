package studio.fx.player.runtime;

public record PlayOptions(Boolean followYaw, boolean untilStopped, Integer timeoutTicks, boolean stopOnCasterDeath, String tag) {
    public static final PlayOptions DEFAULT = new PlayOptions(null, false, null, true, null);

    public PlayOptions {
        if (timeoutTicks != null && (timeoutTicks < 1 || timeoutTicks > 72_000)) {
            throw new IllegalArgumentException("timeoutTicks 须在 1..72000");
        }
    }

    public PlayOptions withFollowYaw(Boolean v) { return new PlayOptions(v, untilStopped, timeoutTicks, stopOnCasterDeath, tag); }
    public PlayOptions withUntilStopped(boolean v) { return new PlayOptions(followYaw, v, timeoutTicks, stopOnCasterDeath, tag); }
    public PlayOptions withTimeoutTicks(Integer v) { return new PlayOptions(followYaw, untilStopped, v, stopOnCasterDeath, tag); }
    public PlayOptions withStopOnCasterDeath(boolean v) { return new PlayOptions(followYaw, untilStopped, timeoutTicks, v, tag); }
    public PlayOptions withTag(String v) { return new PlayOptions(followYaw, untilStopped, timeoutTicks, stopOnCasterDeath, v); }
}
