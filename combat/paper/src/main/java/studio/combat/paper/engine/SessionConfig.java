package studio.combat.paper.engine;

/**
 * @param lingerTicks      正常结束后保留最终帧的 tick 数，0 = 立即回收
 * @param stopLingerTicks  正常停止后保留最终帧的 tick 数
 * @param record           录制完整 studio.replay（导出需要）
 * @param takeoverControl  玩家接管时切换到的控制模式：scripted（只听玩家）或 mixed（AI 继续，玩家输入优先）
 * @param leaveDistance    接管者离开场地边缘超过该距离时自动交还 AI
 * @param drawEveryTicks   预警轮廓的重绘间隔
 * @param particleStep     轮廓粒子间距（格）
 * @param actionBarEvery   接管者 actionbar 刷新间隔
 * @param fxMaxActive      本局同时存在的交付特效上限
 * @param fxMaxPerTick     本局每 tick 新播放的交付特效上限
 */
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
