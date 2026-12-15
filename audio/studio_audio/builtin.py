"""内置合成试听：没有任何资源层定义某个声音事件时的离线回退（docs/audio-builtin-synth.md）。

- 只按**资源键**选一种原创程序合成音色（衰减正弦、FM、Karplus-Strong、确定性噪声），不含、不读取、不转录任何外部音频；
- 只填补空缺：真实资源层（用户/项目资源包、交付包自带资源包、显式本机原版索引）里有定义的键一律用真实层；
  给了本机原版索引时整个回退关闭，不与原版混用；
- 不改事件的资源键，报告里逐条标注 `origin: builtin-synth`；
- 按需懒生成，只在进程内缓存，不落盘、不联网。目录之外的键仍报 `unknown_sound_event`，不做前缀或近似替代。
"""

import cmath
import hashlib
import math
import struct
from array import array

from . import dsp
from .resources import Layer, normalize_entry

CATALOG_ID = "tickstage-synth-preview"
CATALOG_VERSION = 1
LABEL = f"builtin-synth:{CATALOG_ID}@{CATALOG_VERSION}"
ORIGIN = "builtin-synth"
FILE_NS = "tickstage_builtin_synth"
NOTE = ("Tickstage 内置原创程序合成的试听近似音：不是 Minecraft 原版声音，也不来自原版采样或转录；"
        "只在没有任何资源层定义该键时用于离线试听，交付包里的资源键保持不变，游戏内仍播放该键对应的声音")
APPROXIMATION = ("内置合成试听（" + LABEL + "）：没有资源定义的声音事件按资源键选原创合成音色，只求观感接近，"
                 "音色、时长、响度、变体数都与游戏内不同；正式验收请用真实资源包或本机原版")
RATE = 48000


# ---------------------------------------------------------------- 基础件


class Rng:
    """xorshift64*：确定性、跨进程稳定（不用 Python 的 hash/random）。"""

    def __init__(self, text: str):
        self.s = int.from_bytes(hashlib.sha256(text.encode()).digest()[:8], "big") or 1

    def u(self) -> float:
        s = self.s
        s ^= s >> 12
        s ^= (s << 25) & 0xFFFFFFFFFFFFFFFF
        s ^= s >> 27
        self.s = s
        return ((s * 0x2545F4914F6CDD1D) & 0xFFFFFFFFFFFFFFFF) / 18446744073709551616.0

    def uniform(self, a, b):
        return a + (b - a) * self.u()

    def pick(self, seq):
        return seq[int(self.u() * len(seq)) % len(seq)]

    def noise(self) -> float:
        return 2.0 * self.u() - 1.0


def buf(seconds):
    return array("d", bytes(8 * max(1, int(seconds * RATE))))


def ping(x, t0, f, amp, decay, attack=0.002, phase=0.0):
    """在 x 的 t0 秒处叠加一个指数衰减正弦，衰减到约 −60 dB 截止。"""
    i0 = int(round(t0 * RATE))
    if i0 >= len(x) or f <= 0 or f >= RATE * 0.45 or amp == 0:
        return
    n = min(len(x) - i0, int(7.0 / decay * RATE) + 1)
    rot = cmath.exp(2j * math.pi * f / RATE)
    z = cmath.exp(1j * phase)
    dk = math.exp(-decay / RATE)
    na = max(1, int(attack * RATE))
    g = amp
    for k in range(n):
        v = g * z.imag
        if k < na:
            v *= k / na
        x[i0 + k] += v
        z *= rot
        g *= dk


def noise_burst(x, rng, t0, dur, amp, decay, hp=0.0, lp=1.0):
    """t0 起一段衰减噪声；hp/lp 为一阶滤波系数（0 = 不高通，1 = 不低通）。"""
    i0 = int(round(t0 * RATE))
    n = min(len(x) - i0, int(dur * RATE))
    lo = prev = hy = 0.0
    dk = math.exp(-decay / RATE)
    g = amp
    for k in range(max(0, n)):
        w = rng.noise()
        lo += lp * (w - lo)
        if hp:
            hy = hp * (hy + lo - prev)
            prev = lo
            v = hy
        else:
            v = lo
        x[i0 + k] += g * v
        g *= dk


def sweep_tone(x, t0, dur, f_from, f_to, harmonics, amp, attack, release, trem_hz=0.0, trem=0.0, vib_hz=0.0, vib=0.0):
    """频率指数滑动的谐波叠音，带起音/释放包络与颤音。"""
    i0 = int(round(t0 * RATE))
    n = min(len(x) - i0, int(dur * RATE))
    ph = [0.0] * len(harmonics)
    na, nr = max(1, int(attack * RATE)), max(1, int(release * RATE))
    ratio = f_to / f_from
    for k in range(max(0, n)):
        u = k / n
        t = k / RATE
        f = f_from * ratio ** u
        if vib:
            f *= 1.0 + vib * math.sin(2 * math.pi * vib_hz * t)
        env = min(1.0, k / na, (n - k) / nr)
        if trem:
            env *= 1.0 - trem * (0.5 + 0.5 * math.sin(2 * math.pi * trem_hz * t))
        s = 0.0
        for j, (mul, a) in enumerate(harmonics):
            ph[j] += 2 * math.pi * f * mul / RATE
            s += a * math.sin(ph[j])
        x[i0 + k] += amp * env * s


def bandpass_noise(x, rng, t0, dur, f_from, f_to, amp, q=1.2, shape="arch"):
    """Chamberlin 状态变量带通噪声，中心频率指数滑动；shape：arch（先强后弱的拱形）/ decay / swell。"""
    i0 = int(round(t0 * RATE))
    n = min(len(x) - i0, int(dur * RATE))
    lo = bp = 0.0
    damp = 1.0 / q
    for k in range(max(0, n)):
        u = k / n
        fc = f_from * (f_to / f_from) ** u
        fk = 2 * math.sin(math.pi * min(fc, RATE * 0.2) / RATE)
        hi = rng.noise() - lo - damp * bp
        bp += fk * hi
        lo += fk * bp
        if shape == "arch":
            env = math.sin(math.pi * u) ** 2
        elif shape == "swell":
            env = u * u * min(1.0, (1 - u) * 12)
        else:
            env = (1 - u) ** 3 * min(1.0, k / 96)
        x[i0 + k] += amp * env * bp


def finish(x, peak=0.7):
    p = max(map(abs, x)) or 1.0
    k = peak / p
    for i in range(len(x)):
        x[i] *= k
    # 末尾 3 ms 淡出，防止截断爆音
    m = min(len(x), int(0.003 * RATE))
    for i in range(m):
        x[len(x) - 1 - i] *= i / m
    return x


# ---------------------------------------------------------------- 音色配方（每个返回单声道 array("d")）

CRYSTAL = ((1.0, 1.0, 1.0), (2.32, 0.45, 1.7), (4.25, 0.22, 2.6), (6.63, 0.10, 3.6))
SCALE = (1.0, 1.122, 1.26, 1.498, 1.682, 2.0)


def crystal(rng, f0=1400.0, notes=3, spread=0.25, dur=1.2, decay=5.0, bright=1.0):
    """晶体：非谐分音的短促清亮叮声，若干音随机错开。"""
    x = buf(dur)
    for i in range(notes):
        t0 = 0.0 if i == 0 else rng.uniform(0.03, spread)
        f = f0 * (1.0 if i == 0 else rng.pick(SCALE)) * (1 + rng.uniform(-0.012, 0.012))
        a = 1.0 if i == 0 else rng.uniform(0.35, 0.8)
        for mul, amp, dm in CRYSTAL:
            ping(x, t0, f * mul, a * amp * (bright if mul > 1 else 1.0), decay * dm, phase=rng.uniform(0, 6.28))
    noise_burst(x, rng, 0.0, 0.01, 0.12, 400, hp=0.9)
    return finish(x)


def resonate(rng, f0=620.0, dur=2.2):
    """共鸣：缓起的两组微失谐晶体分音，产生拍频。"""
    x = buf(dur)
    for det in (1.0, 1.0045):
        for mul, amp, dm in CRYSTAL:
            ping(x, 0.0, f0 * det * mul, amp, 1.4 * dm, attack=0.12, phase=rng.uniform(0, 6.28))
    return finish(x, 0.65)


def shatter(rng, dur=0.9, pings=14, lo=1800.0, hi=6500.0, noise=0.7, tonal=1.0, cracks=3):
    """碎裂：高通噪声爆裂（几道裂响）+ 大量高频碎片叮声。"""
    x = buf(dur)
    for c in range(cracks):
        t0 = 0.0 if c == 0 else rng.uniform(0.01, 0.12)
        noise_burst(x, rng, t0, dur - t0, noise * (1.0 if c == 0 else 0.5), rng.uniform(14, 24), hp=0.85)
    for _ in range(pings):
        t0 = rng.uniform(0.0, 0.35) ** 1.5
        ping(x, t0, rng.uniform(lo, hi), tonal * rng.uniform(0.15, 0.5), rng.uniform(10, 28), attack=0.001)
    return finish(x, 0.75)


def hum(rng, f_from, f_to, dur, attack=0.25, release=0.35, trem_hz=5.0, trem=0.25, shimmer=0, bright=1.0):
    """能量嗡鸣：滑音谐波叠音 + 颤幅，可选晶体闪光。"""
    x = buf(dur)
    harm = ((1.0, 1.0), (2.0, 0.45 * bright), (3.0, 0.22 * bright), (4.01, 0.12 * bright))
    sweep_tone(x, 0.0, dur, f_from, f_to, harm, 0.6, attack, release, trem_hz=trem_hz, trem=trem)
    for _ in range(shimmer):
        t0 = rng.uniform(0.1, dur * 0.8)
        ping(x, t0, rng.uniform(1800, 4200), 0.12, rng.uniform(8, 16))
    return finish(x)


BELL = ((0.5, 0.35, 0.8), (1.0, 1.0, 1.0), (1.19, 0.5, 1.4), (1.5, 0.35, 1.7), (2.0, 0.4, 2.0), (2.51, 0.2, 2.7), (3.01, 0.15, 3.3))


def bell(rng, f0=520.0, dur=2.5, decay=1.6, strike=0.25):
    """钟：近谐分音（含小三度色彩）缓慢衰减 + 敲击噪声。"""
    x = buf(dur)
    for mul, amp, dm in BELL:
        ping(x, 0.0, f0 * mul * (1 + rng.uniform(-0.002, 0.002)), amp, decay * dm, attack=0.001, phase=rng.uniform(0, 6.28))
    noise_burst(x, rng, 0.0, 0.02, strike, 250, hp=0.8)
    return finish(x)


def pluck(rng, f0=440.0, dur=1.0, damp=0.996, bright=0.6, tone=0.0):
    """拨弦：Karplus-Strong；tone>0 时叠加正弦以得到电钢琴式音头。"""
    x = buf(dur)
    period = max(2, int(round(RATE / f0)))
    line = array("d", (rng.noise() for _ in range(period)))
    lo = 0.0
    for i in range(period):
        lo += bright * (line[i] - lo)
        line[i] = lo
    j = 0
    for i in range(len(x)):
        a = line[j]
        b = line[(j + 1) % period]
        line[j] = damp * 0.5 * (a + b)
        x[i] = a
        j = (j + 1) % period
    if tone:
        ping(x, 0.0, f0, tone, 4.0)
        ping(x, 0.0, f0 * 2, tone * 0.4, 7.0)
    return finish(x)


def spell(rng, f0=520.0, dur=1.4, steps=6, air=0.35, fall=False):
    """施法：FM 叮声琶音（上行或下行）+ 渐起的气声。"""
    x = buf(dur)
    span = dur * 0.6
    for i in range(steps):
        t0 = span * i / steps
        k = (steps - 1 - i) if fall else i
        f = f0 * SCALE[k % len(SCALE)] * (2 ** (k // len(SCALE)))
        i0 = int(t0 * RATE)
        n = min(len(x) - i0, int(0.45 * RATE))
        for s in range(n):
            t = s / RATE
            idx = 2.5 * math.exp(-t * 9)
            x[i0 + s] += 0.5 * math.exp(-t * 7) * math.sin(2 * math.pi * f * t + idx * math.sin(2 * math.pi * f * 2.0 * t)) * min(1.0, s / 64)
    bandpass_noise(x, rng, 0.0, dur, 900, 3200, air, q=2.0, shape="swell")
    return finish(x)


CLANK = ((1.0, 1.0, 6.0), (2.71, 0.7, 8.0), (4.13, 0.5, 11.0), (5.43, 0.35, 14.0), (7.9, 0.2, 18.0), (10.3, 0.12, 24.0))


def clank(rng, f0=330.0, dur=1.0, thud=0.8, ring=1.0):
    """金属撞击：非谐金属分音 + 低频闷响 + 撞击噪声。"""
    x = buf(dur)
    for mul, amp, dec in CLANK:
        ping(x, 0.0, f0 * mul * (1 + rng.uniform(-0.01, 0.01)), amp * ring, dec / max(ring, 0.3), attack=0.0005)
    sweep_tone(x, 0.0, min(dur, 0.25), 120, 55, ((1.0, 1.0),), thud, 0.001, 0.2)
    noise_burst(x, rng, 0.0, 0.05, 0.6, 90, hp=0.6)
    return finish(x)


def whoosh(rng, dur=0.45, f_lo=400.0, f_hi=2400.0, q=1.3, twang=0.0):
    """挥动/投掷：带通噪声扫频，可叠一声弓弦。"""
    x = buf(dur)
    bandpass_noise(x, rng, 0.0, dur, f_lo, f_hi, 1.0, q=q, shape="arch")
    if twang:
        sweep_tone(x, 0.0, min(dur, 0.18), 330, 250, ((1.0, 1.0), (2.0, 0.5), (3.0, 0.3)), twang, 0.001, 0.15)
    return finish(x)


def boom(rng, dur=1.6, f0=55.0, rumble=0.8, crack=0.7, flutter=True):
    """爆炸/雷：下坠低频 + 低通噪声隆隆（带起伏）+ 起始裂响。"""
    x = buf(dur)
    sweep_tone(x, 0.0, min(dur, 0.9), f0 * 2.2, f0, ((1.0, 1.0), (2.0, 0.3)), 0.9, 0.002, 0.7)
    lo = lo2 = 0.0
    n = len(x)
    g_rate = 2.2 / dur
    for i in range(n):
        t = i / RATE
        lo += 0.035 * (rng.noise() - lo)
        lo2 += 0.08 * (lo - lo2)
        env = math.exp(-t * g_rate * 2) * min(1.0, i / 240)
        if flutter:
            env *= 0.7 + 0.3 * math.sin(2 * math.pi * (3.0 + 2.0 * math.sin(t * 1.3)) * t)
        x[i] += rumble * 6.0 * env * lo2
    noise_burst(x, rng, 0.0, 0.06, crack, 60, hp=0.5)
    return finish(x, 0.8)


def click(rng, f=2200.0, dur=0.08, body=0.6):
    """点击：极短的正弦嗒声 + 噪声刺。"""
    x = buf(dur)
    ping(x, 0.0, f, body, 120, attack=0.0003)
    ping(x, 0.0, f * 0.5, body * 0.6, 90, attack=0.0003)
    noise_burst(x, rng, 0.0, 0.004, 0.5, 1500, hp=0.7)
    return finish(x, 0.6)


def blip(rng, f_from=900.0, f_to=1800.0, dur=0.14, notes=1, gap=0.06):
    """拾取：短促上滑音，可连两声。"""
    x = buf(dur + gap * (notes - 1))
    for i in range(notes):
        sweep_tone(x, gap * i, dur, f_from * (1.26 ** i), f_to * (1.26 ** i), ((1.0, 1.0), (2.0, 0.2)), 0.7, 0.003, dur * 0.7)
    return finish(x, 0.6)


def arpeggio(rng, f0=523.25, step=0.11, tail=1.1, notes=(1.0, 1.26, 1.498, 2.0)):
    """大三和弦琶音钟声。"""
    x = buf(step * len(notes) + tail)
    for i, m in enumerate(notes):
        for mul, amp, dm in ((1.0, 1.0, 1.0), (2.0, 0.35, 1.6), (3.0, 0.15, 2.4)):
            ping(x, step * i, f0 * m * mul, amp * (0.8 + 0.2 * i / len(notes)), 3.2 * dm)
    return finish(x)


def thump(rng, f0=110.0, dur=0.35, noise=0.5, hp=0.0):
    """打击：下坠低频闷击 + 短噪声。"""
    x = buf(dur)
    sweep_tone(x, 0.0, dur, f0 * 1.8, f0, ((1.0, 1.0), (2.0, 0.25)), 0.9, 0.001, dur * 0.8)
    noise_burst(x, rng, 0.0, min(dur, 0.12), noise, 45, hp=hp, lp=0.35)
    return finish(x, 0.7)


def hiss(rng, dur=0.7, bright=0.9, crackle=0):
    """嘶声：高通噪声快速起、缓慢消退，可夹杂噼啪。"""
    x = buf(dur)
    noise_burst(x, rng, 0.0, dur, 0.8, 4.0 / dur, hp=bright)
    for _ in range(crackle):
        noise_burst(x, rng, rng.uniform(0.0, dur * 0.7), 0.006, rng.uniform(0.4, 1.0), 700, hp=0.5)
    return finish(x, 0.6)


def crackle(rng, dur=1.4, pops=28, delay=0.25):
    """烟花闪烁：延时后的大量随机噼啪。"""
    x = buf(dur)
    for _ in range(pops):
        t0 = delay + rng.uniform(0.0, dur - delay - 0.05) ** 1.2
        noise_burst(x, rng, t0, 0.012, rng.uniform(0.3, 1.0), 500, hp=0.4)
        ping(x, t0, rng.uniform(2500, 6000), 0.2, 60)
    return finish(x, 0.65)


def rocket(rng, dur=1.1):
    """升空：上扬哨音 + 渐弱喷射噪声。"""
    x = buf(dur)
    sweep_tone(x, 0.0, dur, 700, 2300, ((1.0, 1.0), (2.0, 0.15)), 0.25, 0.05, 0.3)
    bandpass_noise(x, rng, 0.0, dur, 2500, 700, 1.0, q=0.9, shape="decay")
    return finish(x)


def warp(rng, f0=330.0, dur=1.0, wobble=11.0, rise=False):
    """传送/传送门：剧烈颤音的滑音 + 颤动带通噪声。"""
    x = buf(dur)
    f_from, f_to = (f0 * 0.6, f0 * 1.6) if rise else (f0 * 1.8, f0 * 0.7)
    sweep_tone(x, 0.0, dur, f_from, f_to, ((1.0, 1.0), (1.5, 0.4), (2.0, 0.3)), 0.6, 0.02, dur * 0.4,
               trem_hz=wobble * 0.7, trem=0.4, vib_hz=wobble, vib=0.04)
    bandpass_noise(x, rng, 0.0, dur, 600, 1800, 0.5, q=3.0, shape="arch")
    return finish(x)


def chord(rng, f0=392.0, dur=2.2, notes=(1.0, 1.26, 1.498, 2.0), shimmer=10):
    """宏大和弦：缓起的钟式和弦 + 闪光。"""
    x = buf(dur)
    for m in notes:
        for mul, amp, dm in ((1.0, 1.0, 1.0), (2.0, 0.4, 1.5), (3.0, 0.2, 2.2)):
            ping(x, 0.0, f0 * m * mul, amp, 1.3 * dm, attack=0.08, phase=rng.uniform(0, 6.28))
    for _ in range(shimmer):
        ping(x, rng.uniform(0.05, dur * 0.6), rng.uniform(1500, 4500), 0.15, rng.uniform(6, 14))
    return finish(x)


def crunch(rng, dur=0.3, grains=9, lp=0.25):
    """石块：成簇的低通噪声颗粒。"""
    x = buf(dur)
    for i in range(grains):
        t0 = 0.0 if i == 0 else rng.uniform(0.0, dur * 0.5) ** 1.3
        noise_burst(x, rng, t0, 0.04, rng.uniform(0.4, 1.0), rng.uniform(60, 140), lp=lp)
    return finish(x, 0.65)


def mixdown(*parts, gains=None):
    """把几个配方结果叠在一起（长度取最长）。"""
    n = max(len(p) for p in parts)
    x = array("d", bytes(8 * n))
    for p, g in zip(parts, gains or [1.0] * len(parts)):
        for i, v in enumerate(p):
            x[i] += g * v
    return finish(x)


# ---------------------------------------------------------------- 目录：资源键 → (配方, 参数, 变体数, 条目音量)
# 只收录精确键；键名据公开的命名习惯手写，未读取任何游戏资源。

RECIPES = {f.__name__: f for f in (crystal, resonate, shatter, hum, bell, pluck, spell, clank, whoosh, boom, click,
                                   blip, arpeggio, thump, hiss, crackle, rocket, warp, chord, crunch)}


def _combo(kind):
    def make(rng, **_):
        if kind == "firecharge":
            return mixdown(whoosh(rng, dur=0.6, f_lo=300, f_hi=1500), hiss(rng, dur=0.8, crackle=6), gains=(0.7, 0.8))
        if kind == "blaze":
            return mixdown(whoosh(rng, dur=0.5, f_lo=500, f_hi=2000), hiss(rng, dur=0.6, crackle=10), gains=(0.6, 0.9))
        if kind == "potion":
            return mixdown(shatter(rng, dur=0.8, pings=8, lo=2200, hi=5200), blip(rng, 500, 1100, 0.12, notes=3, gap=0.07),
                           gains=(0.9, 0.5))
        if kind == "power_select":
            return mixdown(hum(rng, 220, 330, 0.9, attack=0.05, release=0.4, trem=0.1), crystal(rng, f0=1760, notes=2, dur=0.9),
                           gains=(0.8, 0.6))
        raise KeyError(kind)
    make.__name__ = f"combo:{kind}"
    return make


C = {
    # 紫水晶
    "block.amethyst_block.chime": ("crystal", {"f0": 1480, "notes": 3}, 3, 1.0),
    "block.amethyst_block.hit": ("crystal", {"f0": 1250, "notes": 1, "dur": 0.5, "decay": 9.0}, 2, 1.0),
    "block.amethyst_block.resonate": ("resonate", {"f0": 620}, 2, 1.0),
    "block.amethyst_block.break": ("shatter", {"pings": 10, "lo": 1400, "hi": 4200, "noise": 0.4, "tonal": 1.3}, 2, 1.0),
    "block.amethyst_block.place": ("crystal", {"f0": 1100, "notes": 2, "dur": 0.5, "decay": 10.0}, 2, 1.0),
    "block.amethyst_block.step": ("crystal", {"f0": 1600, "notes": 1, "dur": 0.3, "decay": 16.0, "bright": 0.6}, 3, 0.5),
    "block.amethyst_cluster.break": ("shatter", {"pings": 18, "lo": 1600, "hi": 5200, "noise": 0.45, "tonal": 1.4}, 2, 1.0),
    "block.amethyst_cluster.place": ("crystal", {"f0": 1350, "notes": 2, "dur": 0.6, "decay": 8.0}, 2, 1.0),
    # 信标 / 能量
    "block.beacon.activate": ("hum", {"f_from": 110, "f_to": 220, "dur": 2.6, "shimmer": 8}, 1, 1.0),
    "block.beacon.deactivate": ("hum", {"f_from": 220, "f_to": 82, "dur": 2.0, "attack": 0.05, "release": 0.9}, 1, 1.0),
    "block.beacon.ambient": ("hum", {"f_from": 110, "f_to": 112, "dur": 3.0, "attack": 0.6, "release": 0.6, "trem": 0.35, "bright": 0.6}, 1, 0.9),
    "block.beacon.power_select": (_combo("power_select"), {}, 1, 1.0),
    "block.conduit.activate": ("hum", {"f_from": 165, "f_to": 330, "dur": 2.2, "trem_hz": 3.0, "shimmer": 12, "bright": 0.8}, 1, 1.0),
    "block.respawn_anchor.charge": ("hum", {"f_from": 140, "f_to": 280, "dur": 1.3, "attack": 0.05, "release": 0.5, "trem_hz": 9.0, "trem": 0.5}, 2, 1.0),
    "block.portal.trigger": ("warp", {"f0": 180, "dur": 3.5, "wobble": 5.0, "rise": True}, 1, 1.0),
    "block.end_portal.spawn": ("chord", {"f0": 98, "dur": 3.5, "notes": (1.0, 1.5, 2.0, 3.0), "shimmer": 16}, 1, 1.0),
    # 玻璃 / 钟 / 音符盒
    "block.glass.break": ("shatter", {}, 3, 1.0),
    "block.bell.use": ("bell", {"f0": 520, "dur": 3.0}, 1, 1.0),
    "block.note_block.bell": ("bell", {"f0": 784, "dur": 1.6, "decay": 2.8, "strike": 0.1}, 1, 1.0),
    "block.note_block.chime": ("crystal", {"f0": 1568, "notes": 1, "dur": 1.6, "decay": 2.4}, 1, 1.0),
    "block.note_block.harp": ("pluck", {"f0": 370, "dur": 1.2}, 1, 1.0),
    "block.note_block.pling": ("pluck", {"f0": 370, "dur": 1.2, "damp": 0.998, "tone": 0.6}, 1, 1.0),
    # 附魔 / 施法 / 传送
    "block.enchantment_table.use": ("spell", {"f0": 660, "dur": 1.4, "steps": 7}, 2, 1.0),
    "entity.illusioner.cast_spell": ("spell", {"f0": 440, "dur": 1.2, "steps": 5, "air": 0.5, "fall": True}, 2, 1.0),
    "entity.evoker.cast_spell": ("spell", {"f0": 330, "dur": 1.3, "steps": 5, "air": 0.55}, 2, 1.0),
    "entity.enderman.teleport": ("warp", {"f0": 300, "dur": 0.9}, 2, 1.0),
    "item.chorus_fruit.teleport": ("warp", {"f0": 420, "dur": 0.8, "wobble": 14.0}, 2, 1.0),
    "item.totem.use": ("chord", {"f0": 392, "dur": 2.6}, 1, 1.0),
    "ui.toast.challenge_complete": ("arpeggio", {"f0": 659.25, "step": 0.13, "tail": 1.4, "notes": (1.0, 1.26, 1.498, 2.0, 2.52)}, 1, 1.0),
    # 铁砧 / 金属
    "block.anvil.land": ("clank", {"f0": 300, "dur": 1.2}, 1, 1.0),
    "block.anvil.use": ("clank", {"f0": 420, "dur": 0.7, "thud": 0.3, "ring": 0.7}, 1, 1.0),
    # 投掷 / 挥击 / 射击
    "entity.snowball.throw": ("whoosh", {"dur": 0.35, "f_lo": 500, "f_hi": 2600}, 2, 1.0),
    "entity.egg.throw": ("whoosh", {"dur": 0.3, "f_lo": 600, "f_hi": 2800}, 2, 1.0),
    "entity.ender_pearl.throw": ("whoosh", {"dur": 0.4, "f_lo": 450, "f_hi": 2200}, 2, 1.0),
    "entity.splash_potion.throw": ("whoosh", {"dur": 0.35, "f_lo": 500, "f_hi": 2400}, 2, 1.0),
    "entity.arrow.shoot": ("whoosh", {"dur": 0.3, "f_lo": 900, "f_hi": 3500, "q": 2.0, "twang": 0.7}, 2, 1.0),
    "entity.player.attack.sweep": ("whoosh", {"dur": 0.28, "f_lo": 700, "f_hi": 3200, "q": 1.0}, 2, 1.0),
    "entity.arrow.hit": ("thump", {"f0": 180, "dur": 0.2, "noise": 0.4, "hp": 0.5}, 2, 1.0),
    "entity.player.attack.strong": ("thump", {"f0": 95, "dur": 0.3, "noise": 0.7}, 2, 1.0),
    "entity.player.attack.crit": ("mix_crit", {}, 2, 1.0),
    "entity.player.hurt": ("thump", {"f0": 130, "dur": 0.3, "noise": 0.5}, 2, 1.0),
    "entity.generic.hurt": ("thump", {"f0": 120, "dur": 0.3, "noise": 0.55}, 2, 1.0),
    # 爆炸 / 雷电 / 烟花
    "entity.generic.explode": ("boom", {}, 3, 1.0),
    "entity.lightning_bolt.thunder": ("boom", {"dur": 4.5, "f0": 40, "rumble": 1.0, "crack": 0.5}, 2, 1.0),
    "entity.lightning_bolt.impact": ("boom", {"dur": 1.4, "f0": 70, "rumble": 0.5, "crack": 1.0, "flutter": False}, 2, 1.0),
    "entity.firework_rocket.launch": ("rocket", {}, 2, 1.0),
    "entity.firework_rocket.blast": ("boom", {"dur": 0.9, "f0": 90, "rumble": 0.4, "crack": 1.0, "flutter": False}, 2, 1.0),
    "entity.firework_rocket.large_blast": ("boom", {"dur": 1.6, "f0": 60, "rumble": 0.7, "crack": 1.0}, 2, 1.0),
    "entity.firework_rocket.twinkle": ("crackle", {}, 2, 1.0),
    # 火 / 熔岩
    "block.fire.extinguish": ("hiss", {"dur": 0.7}, 2, 1.0),
    "block.lava.extinguish": ("hiss", {"dur": 0.9, "bright": 0.8, "crackle": 8}, 2, 1.0),
    "entity.generic.extinguish_fire": ("hiss", {"dur": 0.6}, 2, 1.0),
    "item.firecharge.use": (_combo("firecharge"), {}, 2, 1.0),
    "entity.blaze.shoot": (_combo("blaze"), {}, 2, 1.0),
    "entity.splash_potion.break": (_combo("potion"), {}, 2, 1.0),
    # 拾取 / 升级 / 界面 / 机关
    "entity.experience_orb.pickup": ("blip", {"f_from": 1400, "f_to": 2100, "dur": 0.1}, 3, 0.8),
    "entity.item.pickup": ("blip", {"f_from": 700, "f_to": 1300, "dur": 0.08}, 2, 0.8),
    "entity.player.levelup": ("arpeggio", {}, 1, 1.0),
    "ui.button.click": ("click", {}, 1, 0.8),
    "block.lever.click": ("click", {"f": 1500, "dur": 0.1}, 1, 0.8),
    "block.stone_button.click_on": ("click", {"f": 1800, "dur": 0.09, "body": 0.5}, 1, 0.8),
    # 石头
    "block.stone.break": ("crunch", {"dur": 0.35, "grains": 11}, 3, 1.0),
    "block.stone.place": ("crunch", {"dur": 0.22, "grains": 5, "lp": 0.2}, 3, 1.0),
    "block.stone.hit": ("crunch", {"dur": 0.15, "grains": 3, "lp": 0.3}, 3, 0.6),
}


def _crit(rng, **_):
    return mixdown(thump(rng, f0=100, dur=0.3, noise=0.6), crystal(rng, f0=2400, notes=2, dur=0.4, decay=14.0), gains=(0.8, 0.5))


_crit.__name__ = "combo:crit"
RECIPES["mix_crit"] = _crit

CATALOG = {f"minecraft:{k}": v for k, v in C.items()}


def recipe_name(spec) -> str:
    r = spec[0]
    return r if isinstance(r, str) else r.__name__


def synthesize(key: str, variant: int):
    """资源键 + 变体号 → 单声道 array("d")，48 kHz。同一 (目录版本, 键, 变体) 恒得同一结果。"""
    r, params, _, _ = CATALOG[key]
    fn = RECIPES[r] if isinstance(r, str) else r
    return fn(Rng(f"{CATALOG_ID}@{CATALOG_VERSION}|{key}|{variant}"), **params)


def wav_bytes(x) -> bytes:
    data = dsp.to_pcm16([x])
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE"
    hdr += b"fmt " + struct.pack("<IHHIIHH", 16, 1, 1, RATE, RATE * 2, 2, 16)
    hdr += b"data" + struct.pack("<I", len(data))
    return hdr + data


class BuiltinSynth(Layer):
    """回退层：不参与 sounds.json 合并，只为所有真实层都没定义的目录键提供注册与合成文件。"""

    origin = ORIGIN
    label = LABEL
    file_ns = FILE_NS

    def __init__(self):
        self._files = {}

    def namespaces(self):
        return []

    def read(self, rel):
        """rel = `<FILE_NS>/<ns>/<path>/<variant>`。"""
        if rel in self._files:
            return self._files[rel]
        parts = rel.split("/")
        if len(parts) != 4 or parts[0] != FILE_NS or not parts[3].isdigit():
            return None
        key = f"{parts[1]}:{parts[2]}"
        if key not in CATALOG or not 1 <= int(parts[3]) <= CATALOG[key][2]:
            return None
        b = wav_bytes(synthesize(key, int(parts[3])))
        self._files[rel] = b
        return b

    def file_rel(self, path: str) -> str:
        return f"{FILE_NS}/{path}"

    def ref(self, rel):
        parts = rel.split("/")
        key = f"{parts[1]}:{parts[2]}" if len(parts) == 4 else None
        return {"origin": ORIGIN, "layer": LABEL, "path": f"synth:{rel}", "synthetic": True,
                "recipe": recipe_name(CATALOG[key]) if key in CATALOG else None}

    def registrations(self):
        """(键, 条目列表)：条目指向内部命名空间的合成文件。"""
        for key, (_, _, variants, vol) in CATALOG.items():
            ns, path = key.split(":", 1)
            ents = []
            for v in range(1, variants + 1):
                e = normalize_entry({"name": f"{FILE_NS}:{ns}/{path}/{v}", "volume": vol})
                e["declaredIn"] = LABEL
                ents.append(e)
            yield key, ents


def suggest(key: str):
    """目录内与 key 最接近的键（只用于诊断提示，从不自动替代）。"""
    import difflib

    m = difflib.get_close_matches(key, list(CATALOG), n=1, cutoff=0.85)
    return m[0] if m else None
