package studio.fx.player.runtime;

/** 实例结束原因。无论哪种原因，结束时都会移除该实例生成的全部实体。 */
public enum EndReason {
    /** 正常播放完毕。 */
    COMPLETED,
    /** 被命令或 API 主动停止。 */
    STOPPED,
    /** 超过 timeoutTicks（防止 untilStopped 或异常情况下常驻）。 */
    TIMEOUT,
    /** 施法者下线、死亡（可配置）或实体失效。 */
    CASTER_GONE,
    /** 施法者换世界（展示实体无法跨世界跟随）。 */
    WORLD_CHANGED,
    /** 本实例的展示实体被外部移除（如区块卸载、其他插件清理）。 */
    ENTITY_LOST,
    /** 插件重载。 */
    RELOAD,
    /** 插件卸载/服务器关闭。 */
    PLUGIN_DISABLE,
    /** 播放过程中出现异常（已记录日志）。 */
    ERROR
}
