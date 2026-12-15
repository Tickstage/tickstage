"""纯函数 DSP：重采样、距离衰减、声像、叠加、限幅、WAV 读写。数据用 array('d')，按声道分开。"""

import math
import struct
from array import array

MASK48 = (1 << 48) - 1


class JavaRandom:
    """java.util.Random / Minecraft LegacyRandomSource 的 48 位 LCG，用于按种子选音。"""

    def __init__(self, seed: int):
        self.s = (seed ^ 0x5DEECE66D) & MASK48

    def next_bits(self, bits: int) -> int:
        self.s = (self.s * 0x5DEECE66D + 0xB) & MASK48
        r = self.s >> (48 - bits)
        if r >= 1 << (bits - 1) and bits == 32:
            r -= 1 << 32
        return r

    def next_int(self, bound: int) -> int:
        if bound <= 0:
            raise ValueError("bound must be positive")
        if bound & -bound == bound:
            return (bound * self.next_bits(31)) >> 31
        while True:
            j = self.next_bits(31)
            k = j % bound
            if j - k + (bound - 1) < (1 << 31):
                return k


def resample(channels, src_rate: int, pitch: float, out_rate: int):
    """按播放速率 src_rate·pitch 读源，输出 out_rate 采样；Catmull-Rom 三次插值，越界视为 0。"""
    step = src_rate * pitch / out_rate
    n_src = len(channels[0])
    if n_src == 0:
        return [array("d") for _ in channels]
    n_out = max(1, math.ceil(n_src / step))
    out = []
    for ch in channels:
        x = ch
        res = array("d", bytes(8 * n_out))
        last = n_src - 1
        for i in range(n_out):
            p = i * step
            k = int(p)
            t = p - k
            if t == 0.0:
                res[i] = x[k] if k <= last else 0.0
                continue
            y0 = x[k - 1] if 0 < k <= last + 1 else 0.0
            y1 = x[k] if k <= last else 0.0
            y2 = x[k + 1] if k + 1 <= last else 0.0
            y3 = x[k + 2] if k + 2 <= last else 0.0
            a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3
            b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3
            c = -0.5 * y0 + 0.5 * y2
            res[i] = ((a * t + b) * t + c) * t + y1
        out.append(res)
    return out


def sub(a, b):
    return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]


def norm(v):
    return math.sqrt(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])


def listener_right(eye, target):
    """右手方向 = forward × up（y 向上）。面朝 +Z 时右手是 −X。"""
    f = sub(target, eye)
    n = norm(f)
    if n < 1e-9:
        f = [0.0, 0.0, 1.0]
    else:
        f = [f[0] / n, f[1] / n, f[2] / n]
    r = [-f[2], 0.0, f[0]]  # f × (0,1,0)
    rn = norm(r)
    if rn < 1e-9:  # 正上/正下看：退化为 +X 右
        return [1.0, 0.0, 0.0]
    return [r[0] / rn, r[1] / rn, r[2] / rn]


def pan_of(eye, target, pos):
    v = sub(pos, eye)
    d = norm(v)
    if d < 1e-9:
        return 0.0
    r = listener_right(eye, target)
    return max(-1.0, min(1.0, (v[0] * r[0] + v[1] * r[1] + v[2] * r[2]) / d))


def pan_gains(pan: float):
    """等功率声像：中间各 −3 dB。"""
    th = (pan + 1.0) * math.pi / 4.0
    return math.cos(th), math.sin(th)


def linear_attenuation(distance: float, max_distance: float) -> float:
    """OpenAL AL_LINEAR_DISTANCE，参考距离 0，滚降 1，距离钳到 max。"""
    if max_distance <= 0:
        return 0.0
    return max(0.0, 1.0 - min(distance, max_distance) / max_distance)


def add_into(dst, src, offset: int, gain: float, fade_in: int = 0, fade_out: int = 0):
    """把 src[j] 叠加到 dst[offset+j]（越界部分丢弃），返回实际写入的 [起, 止) 源区间。"""
    n = len(dst)
    j0 = max(0, -offset)
    j1 = min(len(src), n - offset)
    if j1 <= j0:
        return (j0, j0)
    for j in range(j0, j1):
        g = gain
        if fade_in and j - j0 < fade_in:
            g *= (j - j0) / fade_in
        if fade_out and j1 - 1 - j < fade_out:
            g *= (j1 - 1 - j) / fade_out
        dst[offset + j] += src[j] * g
    return (j0, j1)


def peak(chans) -> float:
    return max((max(map(abs, c)) if len(c) else 0.0) for c in chans)


def db(x: float) -> float:
    return -math.inf if x <= 0 else 20.0 * math.log10(x)


def limit(chans, rate: int, ceiling_db: float = -1.0, attack_ms: float = 5.0, release_ms: float = 80.0):
    """前瞻峰值限幅：逐帧所需增益，反向线性攻击、正向线性释放；保证输出峰值不超过 ceiling。"""
    ceiling = 10.0 ** (ceiling_db / 20.0)
    n = len(chans[0])
    pre = peak(chans)
    stats = {"ceilingDbfs": ceiling_db, "prePeakDbfs": round(db(pre), 3), "limitedFrames": 0, "maxReductionDb": 0.0}
    if n == 0 or pre <= ceiling:
        stats["postPeakDbfs"] = stats["prePeakDbfs"]
        return chans, stats
    need = array("d", [1.0]) * n
    for c in chans:
        for i, v in enumerate(c):
            a = abs(v)
            if a > ceiling:
                g = ceiling / a
                if g < need[i]:
                    need[i] = g
    atk = 1.0 / max(1, int(rate * attack_ms / 1000))
    rel = 1.0 / max(1, int(rate * release_ms / 1000))
    g = array("d", need)
    for i in range(n - 2, -1, -1):
        cap = g[i + 1] + atk
        if cap < g[i]:
            g[i] = cap
    for i in range(1, n):
        cap = g[i - 1] + rel
        if cap < g[i]:
            g[i] = cap
    out = []
    for c in chans:
        o = array("d", map(lambda v, k: v * k, c, g))
        # 浮点舍入保护：限幅后仍超出的样本强制夹到 ceiling（计入统计）
        for i, v in enumerate(o):
            if v > ceiling:
                o[i] = ceiling
            elif v < -ceiling:
                o[i] = -ceiling
        out.append(o)
    gmin = min(g)
    stats["limitedFrames"] = sum(1 for k in g if k < 1.0)
    stats["maxReductionDb"] = round(-db(gmin), 3)
    stats["postPeakDbfs"] = round(db(peak(out)), 3)
    return out, stats


def to_pcm16(chans) -> bytes:
    n = len(chans[0])
    nc = len(chans)
    buf = array("h", bytes(2 * n * nc))
    for ci, c in enumerate(chans):
        for i, v in enumerate(c):
            s = int(round(v * 32767.0))
            buf[i * nc + ci] = 32767 if s > 32767 else (-32768 if s < -32768 else s)
    if struct.pack("=h", 1) != struct.pack("<h", 1):
        buf.byteswap()
    return buf.tobytes()


def write_wav(path, chans, rate: int):
    data = to_pcm16(chans)
    nc = len(chans)
    hdr = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVE"
    hdr += b"fmt " + struct.pack("<IHHIIHH", 16, 1, nc, rate, rate * nc * 2, nc * 2, 16)
    hdr += b"data" + struct.pack("<I", len(data))
    with open(path, "wb") as f:
        f.write(hdr + data)


def read_wav16(path):
    with open(path, "rb") as f:
        b = f.read()
    if b[:4] != b"RIFF" or b[8:12] != b"WAVE":
        raise ValueError("not a RIFF/WAVE file")
    pos = 12
    fmt = None
    data = None
    while pos + 8 <= len(b):
        cid = b[pos:pos + 4]
        size = struct.unpack("<I", b[pos + 4:pos + 8])[0]
        body = b[pos + 8:pos + 8 + size]
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", body[:16])
        elif cid == b"data":
            data = body
        pos += 8 + size + (size & 1)
    if fmt is None or data is None or fmt[0] != 1 or fmt[5] != 16:
        raise ValueError("only 16-bit PCM WAV supported")
    nc, rate = fmt[1], fmt[2]
    a = array("h")
    a.frombytes(data)
    if struct.pack("=h", 1) != struct.pack("<h", 1):
        a.byteswap()
    chans = [array("d", (v / 32767.0 for v in a[c::nc])) for c in range(nc)]
    return rate, chans


def deinterleave(floats, nc: int):
    return [array("d", floats[c::nc]) for c in range(nc)]
