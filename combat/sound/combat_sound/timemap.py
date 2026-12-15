"""studio-director 的 TimeMap（输出帧 → 回放 tick）的逐位复刻。

来源：combat/director/src/shot.rs `TimeMap::build` / `frame_of`。输入取导演报告里已经展开的
`range` 与 `timeMap.segments`（手动慢放 + 自动慢放提示，速率已是 f64），因此不依赖绑定文件。
复刻结果必须与报告的帧数和每个事件的 `frame` 完全一致，否则判为报告与回放不对应。
"""

import bisect
import math

RAMP = 6.0  # 与 shot.rs 的 RAMP 常量耦合：导演层改了这个值，这里要同步改
# 已知的两版帧序列规则（都来自 shot.rs）：
#   "step"     ：从 fromTick 按 step×rate 步进，直到超过 toTick；
#   "endpoint" ：同上，最后一步没恰好落在 toTick 时再补一帧 toTick（rate_at_frame 末尾沿用前一步）。
RULES = ("step", "endpoint")


def _round_half_away(x):
    return math.floor(x + 0.5) if x >= 0 else -math.floor(-x + 0.5)


class TimeMap:
    def __init__(self, from_tick, to_tick, fps, tick_rate, segments, rule="step"):
        if rule not in RULES:
            raise ValueError(f"unknown TimeMap rule {rule!r}")
        self.rule = rule
        self.from_tick = float(from_tick)
        self.to_tick = float(to_tick)
        self.fps = int(fps)
        self.tick_rate = float(tick_rate)
        self.segments = [(float(a), float(b), float(r)) for a, b, r in segments]
        self.ticks = self._build()

    def rate_at(self, t):
        r = 1.0
        for a, b, rr in self.segments:
            if t < a - RAMP or t > b + RAMP:
                k = 0.0
            elif t < a:
                k = (t - (a - RAMP)) / RAMP
            elif t > b:
                k = 1.0 - (t - b) / RAMP
            else:
                k = 1.0
            k = min(1.0, max(0.0, k))
            k = k * k * (3.0 - 2.0 * k)
            r = min(r, 1.0 + (rr - 1.0) * k)
        return max(r, 0.02)

    def _build(self):
        step = self.tick_rate / max(self.fps, 1)
        ticks = []
        t = self.from_tick
        while t <= self.to_tick + 1e-9 and len(ticks) < 200_000:
            ticks.append(t)
            t = _round_half_away((t + step * self.rate_at(t)) * 1e6) / 1e6
        if self.rule == "endpoint" and self.to_tick >= self.from_tick and ticks and ticks[-1] < self.to_tick - 1e-6 and len(ticks) < 200_000:
            ticks.append(self.to_tick)
        return ticks

    @property
    def frames(self):
        return len(self.ticks)

    def frame_of(self, tick):
        """首个 tick ≥ `tick` 的输出帧；超出末帧返回 None（同 shot.rs）。"""
        i = bisect.bisect_left(self.ticks, tick - 1e-9)
        return i if i < len(self.ticks) else None

    def rate_at_frame(self, i):
        if self.rule == "endpoint":
            i = min(i, max(0, len(self.ticks) - 3))
        if i + 1 < len(self.ticks):
            return (self.ticks[i + 1] - self.ticks[i]) * self.fps / self.tick_rate
        return 1.0

    def seconds(self, frame):
        return frame / self.fps

    def tick_at_seconds(self, sec):
        """视频时间 → 连续 tick（帧间线性插值）。用于让持续音按游戏进度而非视频时间推进。"""
        x = sec * self.fps
        n = len(self.ticks)
        if x <= 0:
            return self.ticks[0] + x / self.fps * self.tick_rate
        i = int(math.floor(x))
        if i >= n - 1:
            return self.ticks[-1] + (x - (n - 1)) / self.fps * self.tick_rate
        return self.ticks[i] + (x - i) * (self.ticks[i + 1] - self.ticks[i])

    def seconds_of_tick(self, tick):
        """tick → 该 tick 首次出现在画面上的视频时间（帧量化，和画面完全一致）。超出末帧返回 None。"""
        f = self.frame_of(tick)
        return None if f is None else f / self.fps

    @property
    def duration_seconds(self):
        return len(self.ticks) / self.fps
