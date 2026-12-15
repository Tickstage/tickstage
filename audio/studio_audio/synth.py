"""原创示范音效：纯程序合成（正弦分音、FM、确定性噪声），编码成 Ogg Vorbis 资源包。不含任何外部素材。"""

import json
import math
import os
import shutil
import tempfile
from array import array

from . import dsp, media

RATE = 48000
MARKER = ".studio-audio-synth"


class Noise:
    """xorshift32，确定性白噪声。"""

    def __init__(self, seed):
        self.s = seed & 0xFFFFFFFF or 1

    def __call__(self):
        s = self.s
        s ^= (s << 13) & 0xFFFFFFFF
        s ^= s >> 17
        s ^= (s << 5) & 0xFFFFFFFF
        self.s = s
        return s / 2147483648.0 - 1.0


def buf(seconds):
    return array("d", bytes(8 * int(seconds * RATE)))


def normalize(x, peak=0.7):
    p = max(map(abs, x)) or 1.0
    k = peak / p
    for i in range(len(x)):
        x[i] *= k
    return x


def charge():
    """蓄力：从 196 Hz 滑到 392 Hz 的五度叠音 + 微颤 + 渐强噪声嘶声，1.6 s。"""
    n = buf(1.6)
    N = len(n)
    ns = Noise(11)
    ph = [0.0, 0.0, 0.0]
    lp = bp = 0.0
    for i in range(N):
        t = i / RATE
        u = i / N
        f = 196.0 * 2 ** u * (1 + 0.006 * math.sin(2 * math.pi * 5.5 * t))
        env = min(1.0, u / 0.8) ** 2 * (1.0 if u < 0.85 else (1 - u) / 0.15)
        s = 0.0
        for k, (mul, amp) in enumerate(((1.0, 0.6), (1.5, 0.3), (2.0, 0.2))):
            ph[k] += 2 * math.pi * f * mul / RATE
            s += amp * math.sin(ph[k])
        x = ns()
        lp += 0.08 * (x - lp)       # 低通
        bp += 0.25 * ((x - lp) - bp)  # 再低通一次 → 中频嘶声
        n[i] = env * (s + 0.12 * u * bp)
    return normalize(n)


def chime(base, seed):
    """钟片：非谐分音（1, 2.76, 5.40, 8.93）指数衰减 + 轻 FM 起音，1.3 s。"""
    n = buf(1.3)
    ns = Noise(seed)
    parts = [(1.0, 1.0, 2.2), (2.76, 0.5, 4.0), (5.40, 0.25, 7.0), (8.93, 0.12, 11.0)]
    for i in range(len(n)):
        t = i / RATE
        s = 0.0
        for mul, amp, dec in parts:
            fm = 1.0 + 0.002 * math.exp(-30 * t) * math.sin(2 * math.pi * 7 * base * t)
            s += amp * math.exp(-dec * t) * math.sin(2 * math.pi * base * mul * fm * t)
        click = 0.15 * ns() * math.exp(-400 * t)
        n[i] = s * min(1.0, t / 0.002) + click
    return normalize(n)


def release():
    """释放：下滑低频冲击 + 高通噪声爆裂 + 随机钟点尾巴，2.0 s。"""
    n = buf(2.0)
    ns = Noise(29)
    ph = 0.0
    hp_prev_x = hp_y = 0.0
    pings = []
    rng = dsp.JavaRandom(7)
    for _ in range(9):
        pings.append((0.15 + rng.next_int(1200) / 1000.0, 1200 + rng.next_int(1600)))
    for i in range(len(n)):
        t = i / RATE
        f = 50 + 90 * math.exp(-t * 9)
        ph += 2 * math.pi * f / RATE
        thump = 0.9 * math.sin(ph) * math.exp(-t * 6)
        x = ns()
        hp_y = 0.92 * (hp_y + x - hp_prev_x)
        hp_prev_x = x
        burst = 0.5 * hp_y * math.exp(-t * 14)
        tail = 0.0
        for t0, fp in pings:
            if t >= t0:
                dt = t - t0
                tail += 0.12 * math.exp(-dt * 6) * math.sin(2 * math.pi * fp * dt)
        n[i] = (thump + burst + tail) * min(1.0, t / 0.003)
    return normalize(n, 0.8)


SOUNDS = {
    "rite/charge": charge,
    "sprite/chime1": lambda: chime(880.0, 3),
    "sprite/chime2": lambda: chime(1046.5, 5),
    "rite/release": release,
}


def sounds_json(ns):
    return {
        "rite.charge": {"sounds": [{"name": f"{ns}:rite/charge", "attenuation_distance": 24}],
                        "subtitle": f"subtitles.{ns}.rite.charge"},
        "sprite.chime": {"sounds": [{"name": f"{ns}:sprite/chime1"}, {"name": f"{ns}:sprite/chime2", "weight": 2, "volume": 0.8}],
                         "subtitle": f"subtitles.{ns}.sprite.chime"},
        "rite.release": {"sounds": [{"name": f"{ns}:rite/release", "volume": 0.9}],
                         "subtitle": f"subtitles.{ns}.rite.release"},
        "rite.echo": {"sounds": [{"name": f"{ns}:rite.release", "type": "event"}, {"name": f"{ns}:sprite.chime", "type": "event"}]},
    }


def build_pack(out, ns="studiodemo", replace=False):
    if os.path.exists(out) and os.listdir(out):
        if not replace:
            raise FileExistsError(f"`{out}` 非空；加 --replace 覆盖")
        if not os.path.isfile(os.path.join(out, MARKER)):
            raise FileExistsError(f"`{out}` 非空且不是 synth-demo 生成的资源包（缺 {MARKER}），拒绝覆盖")
        shutil.rmtree(out)
    files = {}
    with tempfile.TemporaryDirectory(prefix="studio-audio-synth-") as tmp:
        for name, fn in SOUNDS.items():
            wav = os.path.join(tmp, name.replace("/", "_") + ".wav")
            dsp.write_wav(wav, [fn()], RATE)
            dst = os.path.join(out, "assets", ns, "sounds", *name.split("/")) + ".ogg"
            os.makedirs(os.path.dirname(dst), exist_ok=True)
            media.encode_ogg(wav, dst)
            files[f"assets/{ns}/sounds/{name}.ogg"] = os.path.getsize(dst)
    with open(os.path.join(out, "assets", ns, "sounds.json"), "w", encoding="utf-8") as f:
        json.dump(sounds_json(ns), f, indent=2)
        f.write("\n")
    with open(os.path.join(out, "pack.mcmeta"), "w", encoding="utf-8") as f:
        json.dump({"pack": {"description": f"studio-audio 原创程序合成示范音效（{ns}）", "min_format": 75, "max_format": 75}},
                  f, ensure_ascii=False, indent=2)
        f.write("\n")
    with open(os.path.join(out, MARKER), "w", encoding="utf-8") as f:
        f.write("由 studio-audio synth-demo 生成；--replace 只覆盖带此标记的目录\n")
    return {"pack": out, "namespace": ns, "events": sorted(sounds_json(ns)), "files": files}
