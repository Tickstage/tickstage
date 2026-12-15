"""原创战斗音色：全部由程序合成（正弦分音、频率滑移、确定性噪声、状态变量滤波、小型 Schroeder 混响）。

不读取任何外部素材。音色只按"乐器种类"命名（crystal / impact / heal ...），不认识任何技能名；
哪个事件用哪个音色、什么参数，全部由声音映射文件决定。

低疲劳的设计约束（所有音色共用）：
- 起音不短于 1.5 ms 的升余弦，没有硬咔哒；
- 总线 11 kHz 一阶低通 + 隔直，高频不刺；
- 频繁音色（变体 ≥3）按种子微调基频、分音和衰减，避免机枪感；
- 持续音的电平被 SUSTAIN_GAIN 固定，不做峰值归一，长短实例响度一致。
"""

import math
from array import array

RATE = 48000
TWO_PI = 2.0 * math.pi


class Noise:
    """xorshift32 白噪声，确定性。"""

    def __init__(self, seed):
        self.s = (seed * 2654435761 + 1) & 0xFFFFFFFF or 1

    def __call__(self):
        s = self.s
        s ^= (s << 13) & 0xFFFFFFFF
        s ^= s >> 17
        s ^= (s << 5) & 0xFFFFFFFF
        self.s = s
        return s / 2147483648.0 - 1.0

    def uniform(self, a, b):
        return a + (b - a) * (self() * 0.5 + 0.5)


def zeros(seconds):
    return array("d", bytes(8 * max(1, int(seconds * RATE))))


def attack_gain(i, n_att):
    if i >= n_att:
        return 1.0
    return 0.5 - 0.5 * math.cos(math.pi * i / n_att)


def add_partial(x, start, freq, amp, tau, att_s=0.002, glide_to=None, glide_s=0.1, detune_hz=0.0, dur=None):
    """在 x[start:] 叠加一个指数衰减的正弦分音（可选频率指数滑移、双振子微失谐）。"""
    n = len(x)
    if dur is None:
        dur = min(tau * 7.0, (n - start) / RATE)
    m = min(n - start, int(dur * RATE))
    if m <= 0 or freq <= 0:
        return
    n_att = max(1, int(att_s * RATE))
    dec = math.exp(-1.0 / (tau * RATE))
    g = amp
    ph = ph2 = 0.0
    sin = math.sin
    if glide_to is None:
        w = TWO_PI * freq / RATE
        w2 = TWO_PI * (freq + detune_hz) / RATE
        for i in range(m):
            s = sin(ph)
            if detune_hz:
                s = 0.5 * (s + sin(ph2))
                ph2 += w2
            x[start + i] += g * s * (attack_gain(i, n_att) if i < n_att else 1.0)
            ph += w
            g *= dec
    else:
        k = math.log(glide_to / freq) / max(1.0, glide_s * RATE)
        n_gl = int(glide_s * RATE)
        for i in range(m):
            f = freq * math.exp(k * min(i, n_gl))
            x[start + i] += g * sin(ph) * (attack_gain(i, n_att) if i < n_att else 1.0)
            ph += TWO_PI * f / RATE
            g *= dec


def svf_band(x, n0, n1, f_of, q, noise, amp_of):
    """状态变量带通滤波的噪声（中心频率、幅度随样本变化）。叠加到 x[n0:n1]。"""
    low = band = 0.0
    damp = 1.0 / max(q, 0.5)
    for i in range(n0, min(n1, len(x))):
        f = min(0.45, 2.0 * math.sin(math.pi * f_of(i) / RATE))
        hp = noise() - low - damp * band
        band += f * hp
        low += f * band
        x[i] += amp_of(i) * band


def lowpass(x, cutoff):
    a = 1.0 - math.exp(-TWO_PI * cutoff / RATE)
    y = 0.0
    for i in range(len(x)):
        y += a * (x[i] - y)
        x[i] = y


def dc_block(x):
    px = py = 0.0
    for i in range(len(x)):
        v = x[i]
        py = v - px + 0.995 * py
        px = v
        x[i] = py


def reverb(x, mix, size=1.0, tail_s=0.6):
    """小型 Schroeder 混响：4 梳状 + 2 全通，带阻尼。返回加了尾巴的新数组。"""
    if mix <= 0:
        return x
    out = array("d", x) + zeros(tail_s)
    n = len(out)
    wet = array("d", bytes(8 * n))
    for d0 in (1557, 1617, 1491, 1422):
        d = int(d0 * size)
        buf = array("d", bytes(8 * d))
        idx = 0
        filt = 0.0
        for i in range(n):
            y = buf[idx]
            filt = y * 0.7 + filt * 0.3
            buf[idx] = out[i] + filt * 0.8
            idx += 1
            if idx == d:
                idx = 0
            wet[i] += y * 0.25
    for d0, g in ((225, 0.5), (556, 0.5)):
        d = int(d0 * size)
        buf = array("d", bytes(8 * d))
        idx = 0
        for i in range(n):
            b = buf[idx]
            v = wet[i]
            y = -g * v + b
            buf[idx] = v + g * y
            idx += 1
            if idx == d:
                idx = 0
            wet[i] = y
    for i in range(n):
        out[i] += mix * wet[i]
    return out


def finish(x, peak=0.85, cutoff=11000.0, trim_db=-60.0):
    """总线处理：低通、隔直、裁掉尾部静音、尾部 8 ms 淡出、峰值归一。"""
    lowpass(x, cutoff)
    dc_block(x)
    n_in = min(len(x), int(0.001 * RATE))  # 统一 1 ms 升余弦入点：保证首采样为 0，无咔哒
    for i in range(n_in):
        x[i] *= attack_gain(i, n_in)
    p = max(1e-9, max(map(abs, x)))
    thr = p * 10 ** (trim_db / 20)
    end = len(x)
    while end > 1 and abs(x[end - 1]) < thr:
        end -= 1
    end = min(len(x), end + int(0.01 * RATE))
    x = x[:end]
    nf = min(len(x), int(0.008 * RATE))
    for i in range(nf):
        x[len(x) - 1 - i] *= i / nf
    k = peak / p
    for i in range(len(x)):
        x[i] *= k
    return x


# ---------------------------------------------------------------- 一次性音色


def crystal(p, seed):
    """晶体：非谐分音（1、2.76、5.4、8.93 系），微失谐拍频，轻噪声触点。"""
    nz = Noise(seed)
    base = p.get("base", 880.0) * (1 + 0.025 * nz())
    decay = p.get("decay", 0.6) * (1 + 0.15 * nz())
    bright = p.get("bright", 0.5)
    x = zeros(decay * 5 + 0.05)
    for k, (ratio, amp) in enumerate(((1.0, 1.0), (2.01, 0.3), (2.76, 0.55 * bright), (5.40, 0.28 * bright), (8.93, 0.12 * bright))):
        add_partial(x, 0, base * ratio * (1 + 0.004 * nz()), amp, decay / (1 + 0.9 * k), att_s=0.002, detune_hz=0.6 + 0.4 * k)
    n_click = int(0.004 * RATE)
    svf_band(x, 0, n_click, lambda i: 5200.0, 1.2, nz, lambda i: 0.12 * bright * (1 - i / n_click))
    return reverb(x, p.get("verb", 0.18), tail_s=0.5)


def pulse(p, seed):
    """释放脉冲：下滑正弦躯干 + 高位晶体泛音 + 下扫气声。"""
    nz = Noise(seed)
    base = p.get("base", 220.0) * (1 + 0.03 * nz())
    dur = p.get("dur", 0.4)
    x = zeros(dur + 0.1)
    add_partial(x, 0, base, 1.0, dur * 0.25, att_s=0.002, glide_to=base * p.get("drop", 0.55), glide_s=0.09)
    add_partial(x, 0, base * 2, 0.35, dur * 0.15, att_s=0.002, glide_to=base * 2 * p.get("drop", 0.55), glide_s=0.09)
    add_partial(x, 0, base * p.get("overtone", 6.1), 0.22, dur * 0.3, att_s=0.003, detune_hz=1.1)
    n = int(dur * RATE)
    svf_band(x, 0, n, lambda i: 3200.0 * math.exp(-3.0 * i / n) + 300.0, 1.5, nz,
             lambda i: 0.18 * math.sin(math.pi * min(1.0, i / n)) ** 2)
    return reverb(x, p.get("verb", 0.15), tail_s=0.45)


def impact(p, seed):
    """受击：低频敲击（下滑）+ 低通噪声冲击 + 可选晶体碎响。weight 0..1 决定轻重。"""
    nz = Noise(seed)
    w = p.get("weight", 0.5)
    x = zeros(0.6 + 0.4 * w)
    f0 = (95.0 + 70.0 * (1 - w)) * (1 + 0.04 * nz())
    add_partial(x, 0, f0, 1.0, 0.05 + 0.11 * w, att_s=0.0015, glide_to=f0 * 0.6, glide_s=0.08)
    add_partial(x, 0, f0 * 2.3, 0.35, 0.03 + 0.04 * w, att_s=0.0015)
    n = int((0.05 + 0.12 * w) * RATE)
    cut = 1800.0 + 2600.0 * (1 - w)
    svf_band(x, 0, n, lambda i: cut * (1 - 0.6 * i / n) + 200, 0.8, nz, lambda i: 0.55 * math.exp(-5.0 * i / n))
    glass = p.get("glass", 0.3)
    if glass > 0:
        for k in range(3):
            add_partial(x, int(k * 0.006 * RATE), nz.uniform(2200, 3600) * (1 + 0.3 * k), 0.18 * glass, 0.035, att_s=0.0015)
    return reverb(x, p.get("verb", 0.1), tail_s=0.4)


def heal(p, seed):
    """治疗：柔起音的上行琶音（大六/纯五系）+ 透气的高通噪声。"""
    nz = Noise(seed)
    base = p.get("base", 523.25) * (1 + 0.015 * nz())
    steps = p.get("steps", [1.0, 1.25, 1.5, 2.0])
    gap = p.get("gap", 0.05)
    x = zeros(gap * len(steps) + 1.0)
    for k, r in enumerate(steps):
        st = int(k * gap * RATE)
        add_partial(x, st, base * r, 0.6, 0.32, att_s=0.012, detune_hz=0.8)
        add_partial(x, st, base * r * 3, 0.08, 0.12, att_s=0.012)
    n = int((gap * len(steps) + 0.4) * RATE)
    svf_band(x, 0, n, lambda i: 6000.0, 0.9, nz, lambda i: 0.05 * math.sin(math.pi * i / n))
    return reverb(x, p.get("verb", 0.3), tail_s=0.8)


def swell(p, seed):
    """护盾上身：慢起音的晶莹和弦，带合唱式失谐，末尾一点亮光。"""
    nz = Noise(seed)
    base = p.get("base", 392.0)
    dur = p.get("dur", 0.7)
    x = zeros(dur + 0.6)
    n = int(dur * RATE)
    for ratio, amp in ((1.0, 0.5), (1.5, 0.4), (2.0, 0.3), (3.0, 0.12)):
        f = base * ratio
        w1, w2 = TWO_PI * f / RATE, TWO_PI * (f + 1.3) / RATE
        ph1 = ph2 = 0.0
        for i in range(n):
            u = i / n
            env = math.sin(math.pi * min(1.0, u * 1.6) / 2) ** 2 * (1.0 if u < 0.7 else (1 - u) / 0.3)
            x[i] += amp * env * 0.5 * (math.sin(ph1) + math.sin(ph2))
            ph1 += w1
            ph2 += w2
    add_partial(x, int(n * 0.55), base * 4.0, 0.25, 0.3, att_s=0.004, detune_hz=0.9)
    return reverb(x, p.get("verb", 0.3), tail_s=0.7)


def fracture(p, seed):
    """碎裂：随机非谐晶体颗粒（密度先密后疏）+ 低频闷响 + 低通噪声崩塌。size 0..1。"""
    nz = Noise(seed)
    size = p.get("size", 0.6)
    span = 0.25 + 0.7 * size
    x = zeros(span + 0.8)
    grains = int(16 + 44 * size)
    lo, hi = 1200.0 - 500.0 * size, 5200.0 - 1600.0 * size
    for g in range(grains):
        u = (nz() * 0.5 + 0.5) ** 2.2
        st = int(u * span * RATE)
        f = nz.uniform(lo, hi)
        a = 0.22 * (1 - 0.7 * u) * nz.uniform(0.5, 1.0)
        add_partial(x, st, f, a, nz.uniform(0.02, 0.07), att_s=0.0015)
        add_partial(x, st, f * 2.76, a * 0.3, 0.02, att_s=0.0015)
    add_partial(x, 0, 70.0 + 30 * (1 - size), 0.9 * size + 0.2, 0.1 + 0.15 * size, att_s=0.002, glide_to=45.0, glide_s=0.2)
    n = int((0.12 + 0.35 * size) * RATE)
    svf_band(x, 0, n, lambda i: 2600.0 * (1 - 0.7 * i / n) + 250, 0.7, nz, lambda i: 0.4 * math.exp(-4.0 * i / n))
    return reverb(x, p.get("verb", 0.3), tail_s=0.9)


def whoosh(p, seed):
    """气流：带通噪声扫频（指数），sin² 包络；可选一条很轻的正弦"拉丝"。"""
    nz = Noise(seed)
    dur = p.get("dur", 0.25) * (1 + 0.08 * nz())
    f_a, f_b = p.get("from", 600.0), p.get("to", 2400.0)
    peak_at = p.get("peakAt", 0.4)
    x = zeros(dur + 0.05)
    n = int(dur * RATE)
    k = math.log(f_b / f_a)

    def env(i):
        u = i / n
        return math.sin(math.pi / 2 * (u / peak_at if u < peak_at else 1 + (u - peak_at) / (1 - peak_at))) ** 2

    svf_band(x, 0, n, lambda i: f_a * math.exp(k * i / n), p.get("q", 2.0), nz, lambda i: 0.8 * env(i))
    if p.get("thump", 0.0) > 0:
        # 事件帧上的起音锚点：气流本身起得慢，加一下低频闷击让"出手"落在画面那一帧
        add_partial(x, 0, p.get("thumpHz", 95.0), p["thump"], 0.05, att_s=0.0015, glide_to=p.get("thumpHz", 95.0) * 0.7, glide_s=0.06)
    zip_amp = p.get("zip", 0.0)
    if zip_amp > 0:
        ph = 0.0
        for i in range(n):
            f = f_a * 1.5 * math.exp(k * i / n)
            x[i] += zip_amp * env(i) * math.sin(ph)
            ph += TWO_PI * f / RATE
    return reverb(x, p.get("verb", 0.08), tail_s=0.3)


def snap(p, seed):
    """打断：两下短促的"喀"+ 断续下滑的消散音。"""
    nz = Noise(seed)
    x = zeros(0.45)
    for k in range(2):
        st = int(k * 0.038 * RATE)
        n = int(0.004 * RATE)
        svf_band(x, st, st + n, lambda i: 3800.0, 1.0, nz, lambda i: 0.6)
        add_partial(x, st, 1900.0 * (1 + 0.1 * k), 0.3, 0.02, att_s=0.0015)
    st = int(0.07 * RATE)
    n = int(0.22 * RATE)
    ph = 0.0
    for i in range(n):
        u = i / n
        f = p.get("from", 1300.0) * math.exp(math.log(p.get("to", 280.0) / p.get("from", 1300.0)) * u)
        gate = 0.6 + 0.4 * math.cos(TWO_PI * 26.0 * i / RATE)
        x[st + i] += 0.35 * (1 - u) ** 1.5 * gate * math.sin(ph) * attack_gain(i, 60)
        ph += TWO_PI * f / RATE
    return reverb(x, p.get("verb", 0.12), tail_s=0.35)


def fall(p, seed):
    """倒下：小三度双音缓慢下滑一个八度，伴低闷响。"""
    nz = Noise(seed)
    base = p.get("base", 392.0) * (1 + 0.02 * nz())
    dur = p.get("dur", 1.0)
    x = zeros(dur + 0.5)
    for r, a in ((1.0, 0.5), (1.19, 0.35)):
        add_partial(x, 0, base * r, a, dur * 0.45, att_s=0.01, glide_to=base * r * 0.5, glide_s=dur * 0.9, dur=dur + 0.3)
    add_partial(x, 0, 80.0, 0.5, 0.12, att_s=0.002, glide_to=50.0, glide_s=0.15)
    return reverb(x, p.get("verb", 0.35), tail_s=0.9)


def sparkle(p, seed):
    """召唤：上行的细碎晶粒 + 柔和底音。"""
    nz = Noise(seed)
    dur = p.get("dur", 0.4)
    base = p.get("base", 1400.0)
    x = zeros(dur + 0.6)
    count = p.get("grains", 10)
    for g in range(count):
        u = g / max(1, count - 1)
        st = int(u * dur * RATE)
        add_partial(x, st, base * 2 ** (u * 1.4) * (1 + 0.03 * nz()), 0.25 * nz.uniform(0.6, 1.0), 0.06, att_s=0.002)
    add_partial(x, 0, base / 4, 0.25, dur * 0.6, att_s=0.03, detune_hz=0.7)
    return reverb(x, p.get("verb", 0.3), tail_s=0.7)


def dissolve(p, seed):
    """消散：下扫的带通噪声加几粒稀疏晶粒。"""
    nz = Noise(seed)
    dur = p.get("dur", 0.5)
    x = zeros(dur + 0.4)
    n = int(dur * RATE)
    svf_band(x, 0, n, lambda i: 3200.0 * math.exp(-1.7 * i / n), 2.5, nz, lambda i: 0.5 * math.sin(math.pi * i / n) ** 2)
    for g in range(4):
        add_partial(x, int(nz.uniform(0, dur * 0.7) * RATE), nz.uniform(1500, 2600), 0.12, 0.05, att_s=0.002)
    return reverb(x, p.get("verb", 0.25), tail_s=0.5)


def blip(p, seed):
    """小提示音：极短的柔和正弦（状态、持续伤害跳字）。"""
    nz = Noise(seed)
    f = p.get("base", 1700.0) * (1 + 0.03 * nz())
    x = zeros(0.2)
    add_partial(x, 0, f, 0.6, p.get("decay", 0.025), att_s=0.003)
    add_partial(x, 0, f * 2.0, 0.12, p.get("decay", 0.025) * 0.6, att_s=0.003)
    if p.get("second"):
        add_partial(x, int(0.05 * RATE), f * p["second"], 0.45, p.get("decay", 0.025), att_s=0.003)
    return reverb(x, p.get("verb", 0.1), tail_s=0.25)


def bloom(p, seed):
    """转阶段的绽放：低频冲击 + 宽和弦（晶体音色）长尾 + 噪声抬升。"""
    nz = Noise(seed)
    base = p.get("base", 110.0)
    x = zeros(3.0)
    add_partial(x, 0, 60.0, 1.0, 0.25, att_s=0.004, glide_to=38.0, glide_s=0.4)
    for r, a in ((1.0, 0.5), (1.5, 0.4), (2.0, 0.35), (2.5, 0.25), (3.0, 0.22), (4.0, 0.15), (6.0, 0.08)):
        add_partial(x, int(0.02 * RATE), base * r, a, 0.9, att_s=0.03, detune_hz=0.5 + 0.2 * r)
    n = int(0.4 * RATE)
    svf_band(x, 0, n, lambda i: 900.0 + 3000.0 * (i / n), 0.8, nz, lambda i: 0.3 * (1 - i / n))
    return reverb(x, p.get("verb", 0.4), size=1.2, tail_s=1.2)


INSTRUMENTS = {
    "crystal": crystal, "pulse": pulse, "impact": impact, "heal": heal, "swell": swell, "fracture": fracture,
    "whoosh": whoosh, "snap": snap, "fall": fall, "sparkle": sparkle, "dissolve": dissolve, "blip": blip, "bloom": bloom,
}


def render_oneshot(kind, params, seed):
    return finish(INSTRUMENTS[kind](params, seed), peak=params.get("peak", 0.85), cutoff=params.get("cutoff", 11000.0))


# ---------------------------------------------------------------- 持续音
# 持续音按"视频时间"出样本，但音色的进度（渐强、上滑、脉冲变密）跟随 progress[]——
# 即回放 tick 的进度。慢放时进度变慢而振荡器频率不变，听起来是"同一个蓄力被拉长"，不是变调。

SUSTAIN_GAIN = 0.55


def _progress_at(progress, i):
    j = i / 480.0
    k = int(j)
    if k + 1 >= len(progress):
        return progress[-1]
    f = j - k
    return progress[k] * (1 - f) + progress[k + 1] * f


def _sustain_env(i, n, fade_in, fade_out):
    g = 1.0
    if i < fade_in:
        g = 0.5 - 0.5 * math.cos(math.pi * i / fade_in)
    r = n - 1 - i
    if r < fade_out:
        g *= 0.5 - 0.5 * math.cos(math.pi * r / fade_out)
    return g


def sus_windup(p, n, progress, nz):
    base = p.get("base", 330.0)
    x = array("d", bytes(8 * n))
    parts = ((1.0, 0.5, 0.0), (1.5, 0.3, 0.7), (2.01, 0.2, 1.1))
    phs = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    sin = math.sin
    for i in range(n):
        u = _progress_at(progress, i)
        a = 0.2 + 0.8 * u ** 1.5
        s = 0.0
        for k, (r, amp, det) in enumerate(parts):
            f = base * r * (1 + 0.012 * u)
            s += amp * 0.5 * (sin(phs[2 * k]) + sin(phs[2 * k + 1]))
            phs[2 * k] += TWO_PI * f / RATE
            phs[2 * k + 1] += TWO_PI * (f + det + 0.4) / RATE
        x[i] = a * s
    svf_band(x, 0, n, lambda i: 3000.0 + 1500.0 * _progress_at(progress, i), 3.0, nz,
             lambda i: 0.07 * _progress_at(progress, i) ** 2)
    return x


def sus_charge(p, n, progress, nz):
    base = p.get("base", 262.0)
    semis = p.get("semitones", 7.0)
    x = array("d", bytes(8 * n))
    ph = ph2 = ph3 = trem = 0.0
    sin = math.sin
    grain_next = 0
    for i in range(n):
        u = _progress_at(progress, i)
        f = base * 2 ** (u * semis / 12.0)
        trem += TWO_PI * (3.0 + 9.0 * u) / RATE
        a = (0.3 + 0.7 * u) * (1 - 0.25 * (0.5 + 0.5 * sin(trem)))
        x[i] = a * (0.55 * sin(ph) + 0.25 * sin(ph2) + 0.12 * sin(ph3))
        ph += TWO_PI * f / RATE
        ph2 += TWO_PI * (f * 2.0 + 0.9) / RATE
        ph3 += TWO_PI * (f * 3.01) / RATE
    # 越蓄越密的晶粒
    i = 0
    while i < n:
        u = _progress_at(progress, i)
        add_partial(x, i, nz.uniform(2000, 3400) * (1 + 0.5 * u), 0.05 + 0.08 * u, 0.03, att_s=0.002)
        i += int(RATE * (0.12 - 0.08 * u) * nz.uniform(0.7, 1.3))
    return x


def sus_telegraph(p, n, progress, nz):
    """预警：低沉、柔和的心跳式脉冲，越临近结算越快；脉冲上有一粒很轻的晶体点。"""
    base = p.get("base", 110.0)
    x = array("d", bytes(8 * n))
    ph = ph2 = 0.0
    pulse_ph = 0.0
    sin = math.sin
    last_cycle = -1
    for i in range(n):
        u = _progress_at(progress, i)
        rate = p.get("rateFrom", 1.6) + (p.get("rateTo", 6.0) - p.get("rateFrom", 1.6)) * u * u
        pulse_ph += rate / RATE
        c = pulse_ph - math.floor(pulse_ph)
        env = (0.5 - 0.5 * math.cos(TWO_PI * min(1.0, c / 0.55))) if c < 0.55 else 0.0
        a = 0.35 + 0.65 * u
        x[i] = a * env * (0.6 * sin(ph) + 0.3 * sin(ph2))
        ph += TWO_PI * base / RATE
        ph2 += TWO_PI * base * 1.5 / RATE
        cyc = int(pulse_ph)
        if cyc != last_cycle:
            last_cycle = cyc
            if p.get("tick", 0.12) > 0:
                add_partial(x, i, p.get("tickBase", 1760.0) * (1 + 0.02 * nz()), p.get("tick", 0.12) * (0.4 + 0.6 * u), 0.03, att_s=0.002)
    return x


def sus_riser(p, n, progress, nz):
    """转阶段：低频隆隆 + 逐渐升高的带通噪声 + 渐强和弦。"""
    base = p.get("base", 110.0)
    x = array("d", bytes(8 * n))
    ph = [0.0] * 4
    sin = math.sin
    for i in range(n):
        u = _progress_at(progress, i)
        s = 0.45 * sin(ph[0])
        for k, r in enumerate((1.0, 1.5, 2.0)):
            s += 0.18 * u * sin(ph[k + 1])
            ph[k + 1] += TWO_PI * base * r * (1 + 0.03 * u) / RATE
        ph[0] += TWO_PI * (42.0 + 10.0 * u) / RATE
        x[i] = s * (0.4 + 0.6 * u)
    svf_band(x, 0, n, lambda i: 250.0 * 2 ** (4.0 * _progress_at(progress, i)), 2.0, nz,
             lambda i: 0.35 * (0.2 + 0.8 * _progress_at(progress, i)))
    return x


SUSTAINS = {"windup": sus_windup, "charge": sus_charge, "telegraph": sus_telegraph, "riser": sus_riser}


def render_sustain(kind, params, n, progress, seed, fade_in_s, fade_out_s):
    nz = Noise(seed)
    x = SUSTAINS[kind](params, n, progress, nz)
    fi = max(1, int(fade_in_s * RATE))
    fo = max(1, int(fade_out_s * RATE))
    g = SUSTAIN_GAIN * params.get("gain", 1.0)
    for i in range(n):
        x[i] *= g * _sustain_env(i, n, fi, fo)
    lowpass(x, params.get("cutoff", 9000.0))
    dc_block(x)
    for i in range(n):
        v = x[i]
        x[i] = 0.98 if v > 0.98 else (-0.98 if v < -0.98 else v)
    return x
