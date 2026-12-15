package studio.fx.player.runtime;

/**
 * 播放选项（不可变）。
 *
 * @param followYaw        覆盖播放文件的 anchor.followYaw；null = 使用文件值
 * @param untilStopped     播放到末帧后保持末帧状态，直到 stop() 或超时
 * @param timeoutTicks     覆盖超时（从开始计）；null = 使用文件的 timeoutTicks
 * @param stopOnCasterDeath 施法者死亡时结束（CASTER_GONE）
 * @param tag              调用方自定义标签（只用于查询与日志）
 */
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
