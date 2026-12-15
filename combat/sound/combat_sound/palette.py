"""试听：把映射里的全部一次性预设（每个变体）和持续音样例渲染成 WAV，另出一条串烧和逐音指标。"""

import json
import math
import os

from . import synth
from .plan import h01
from .render import SR, dsp  # noqa: F401  dsp 由 render 从 studio-audio 引入


def metrics(x):
    n = len(x)
    peak = max(abs(v) for v in x) or 1e-12
    tot = sum(v * v for v in x)
    dif = sum((x[i] - x[i - 1]) ** 2 for i in range(1, n))
    thr = peak * 0.5
    att = next((i for i, v in enumerate(x) if abs(v) >= thr), 0)
    w = int(0.05 * SR)
    st = max(math.sqrt(sum(v * v for v in x[i:i + w]) / w) for i in range(0, max(1, n - w), w // 2)) if n > w else math.sqrt(tot / n)
    return {"seconds": round(n / SR, 3), "peakDbfs": round(20 * math.log10(peak), 2),
            "rms50msMaxDbfs": round(20 * math.log10(max(st, 1e-12)), 2),
            "attackToHalfPeakMs": round(att / SR * 1000, 2),
            "brightnessHz": round(SR / (2 * math.pi) * math.sqrt(dif / tot), 1) if tot > 0 else 0.0}


def build(smap, out, replace):
    if os.path.exists(out) and os.listdir(out) and not replace:
        from .errors import Diag, Fail
        raise Fail([Diag("error", "output_exists", "out", "试听目录非空；加 --replace 覆盖其中的同名文件")])
    os.makedirs(out, exist_ok=True)
    rows = []
    reel = []
    gap = [0.0] * int(0.35 * SR)
    for name in sorted(smap.presets):
        p = smap.presets[name]
        for v in range(p.get("variants", 1)):
            seed = int(h01("variant", name, v) * 2 ** 31)
            x = synth.render_oneshot(p["instrument"], p.get("params", {}), seed)
            fn = f"oneshot_{name}_{v}.wav"
            dsp.write_wav(os.path.join(out, fn), [x], SR)
            rows.append({"file": fn, "preset": name, "instrument": p["instrument"], "variant": v, **metrics(x)})
            reel.extend(x)
            reel.extend(gap)
    for name in sorted(smap.sustains):
        s = smap.sustains[name]
        for end, secs in (("resolve", 1.6), ("cut", 0.9)):
            n = int(secs * SR)
            steps = int(secs / 0.01) + 2
            full = 1.6 if end == "cut" else secs
            prog = [min(1.0, k * 0.01 / full) for k in range(steps)]
            fo = {"resolve": s.get("fadeOutResolve", 0.06), "cut": s.get("fadeOutCut", 0.025)}[end]
            x = synth.render_sustain(s["kind"], s.get("params", {}), n, prog, int(h01("sustain", name) * 2 ** 31), s.get("fadeIn", 0.03), fo)
            fn = f"sustain_{name}_{end}.wav"
            dsp.write_wav(os.path.join(out, fn), [x], SR)
            rows.append({"file": fn, "sustain": name, "kind": s["kind"], "end": end, **metrics(x)})
            reel.extend(x)
            reel.extend(gap)
    dsp.write_wav(os.path.join(out, "reel.wav"), [reel], SR)
    doc = {"format": "studio.combat.sound.palette", "version": 1, "namespace": smap.namespace, "sampleRate": SR,
           "sounds": rows, "reel": {"file": "reel.wav", "seconds": round(len(reel) / SR, 2)},
           "note": "全部为程序合成（synth.py），无外部素材。brightnessHz 为一阶差分估算的频谱重心，越低越柔和"}
    with open(os.path.join(out, "palette.json"), "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    return {"ok": True, "out": os.path.basename(os.path.abspath(out)), "sounds": len(rows), "reelSeconds": doc["reel"]["seconds"],
            "maxBrightnessHz": max(r["brightnessHz"] for r in rows), "minAttackMs": min(r["attackToHalfPeakMs"] for r in rows)}

