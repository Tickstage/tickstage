#!/usr/bin/env python3
"""多次实拍 × 多粒子种子的同口径汇总（只读；标准库 + ffmpeg）。诊断用补充，不改 compare-real.py 的原判定。

  python3 -I multi-real.py pool     <manifest.json> <out-dir>   # 冰灯正午：多段实拍、多种子，按像素面积汇总
  python3 -I multi-real.py timeline <manifest.json> <out-dir>   # 水晶夜间：逐帧时间序列、相变检测、亮区/轨迹/时间分离

同口径：取帧（旧口径 legacy：-ss offset + T/20 + 0.001）、背景（实拍取 realBackgroundSeconds 那一帧，预览取 background.png）、
预览 yuv420p 往返、按面积缩放、差分阈值、ROI、地平线行全部从已有 compare.json 读入，并由 compare-real.py 的同名函数计算；
pool 先逐项复现已有 compare.json / summary.json 里的像素数，复现失败即退出，不写结论。

参照只能是旧口径（legacy）结果：manifest 引用的每个 compare.json / summary.json 都先检查 frameRule（无此字段的旧文件
即旧口径），遇到 nearest 等新口径结果直接退出，不拿新主结果去做旧口径复现。校准目录的参照选择见 legacy_references()：
新版 target-preview 输出用 <组>/compare-legacy/ 与 summary-legacy.json，旧目录用 <组>/compare/ 与 summary.json。

时间定义：名义帧是主值。±1 帧只用来估面积对时间的斜率，把时间不确定度折算成比值不确定度，从不择优替换名义帧。
"""
import hashlib
import importlib.util
import json
import math
import random
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("compare_real", HERE / "compare-real.py")
CR = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(CR)

FPS = 30
TPS = 20
SEEK_EPS = 0.001  # 与 compare-real.py 相同
STUDIO = HERE.parent.parent


# ---------- 旧口径参照 ----------

def studio_path(p):
    """compare.json 里记录的路径：绝对路径原样；相对路径按 studio 根解析（calibration-02 的 cmp*/ 记录的是相对路径）。"""
    p = Path(p)
    return p if p.is_absolute() else STUDIO / p


def require_legacy(doc, path):
    """多段复验只复现旧口径；新口径（nearest）的主结果一律拒绝。"""
    rule = CR.rule_name(doc)
    if rule != "legacy":
        sys.exit(f"{path} 是 {rule} 口径的结果，多段复验只能用旧口径（legacy）参照："
                 "请指向 <组>/compare-legacy/compare.json 与 summary-legacy.json（target-preview.sh 默认并列输出）")
    return doc


def legacy_references(cal):
    """校准目录 cal 中的旧口径参照，逐项检查口径：
    - 新版 target-preview 输出：<组>/compare-legacy/compare.json、summary-legacy.json（主结果 compare/、summary.* 是新口径，不读）；
    - 旧目录（如 out/target-calibration）或 STUDIO_FX_FRAME_RULE=legacy 的输出：<组>/compare/compare.json、summary.json；
    - 择优 offset 0.1335 的参考组始终是旧口径：rune_crystal/compare-offset-0.1335/compare.json。
    优先 *-legacy；不存在时退回旧位置，但所选文件不是旧口径（例如只有新口径主结果）时退出。"""
    cal = Path(cal)

    def pick(cands):
        for p in cands:
            if p.exists():
                require_legacy(json.loads(p.read_text()), p)
                return str(p)
        sys.exit("找不到旧口径参照：" + " 或 ".join(map(str, cands)))

    refs = {g: pick([cal / g / "compare-legacy" / "compare.json", cal / g / "compare" / "compare.json"])
            for g in ("rune_crystal", "lantern-noon")}
    refs["rune_crystal-0.1335"] = pick([cal / "rune_crystal" / "compare-offset-0.1335" / "compare.json"])
    refs["summary"] = pick([cal / "summary-legacy.json", cal / "summary.json"])
    return refs


def reference_previews(doc):
    """参照 compare.json 实际所用的预览目录（after 与各种子）。复用模式的输出里预览不在校准目录下，必须从这里取。"""
    return {"after": str(studio_path(doc["after"])), "seeds": [str(studio_path(s)) for s in doc.get("seeds", [])]}


# ---------- 基础 ----------

def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def probe_video(path):
    r = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries",
                        "stream=r_frame_rate,nb_read_frames,start_time,width,height", "-of", "json", str(path)],
                       capture_output=True, check=True)
    s = json.loads(r.stdout)["streams"][0]
    num, den = (int(x) for x in s["r_frame_rate"].split("/"))
    return {"fps": num / den, "frames": int(s["nb_read_frames"]), "start": float(s.get("start_time", 0)),
            "size": [s["width"], s["height"]]}


def frame_at(seek, fps=FPS):
    """ffmpeg 输入端精确 seek 输出的帧：第一个 pts ≥ seek 的帧（start_time 为 0）。"""
    return max(0, math.ceil(seek * fps - 1e-6))


def all_frames(video, w, h):
    """逐帧解码（按面积缩放到 w×h），生成器。"""
    p = subprocess.Popen(["ffmpeg", "-v", "quiet", "-i", str(video), "-vf", f"scale={w}:{h}:flags=area",
                          "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE)
    n = w * h * 3
    try:
        while True:
            b = p.stdout.read(n)
            if len(b) < n:
                break
            yield b
    finally:  # 调用方提前停止时结束解码，不留 Broken pipe 报错
        if p.poll() is None:
            p.kill()
        p.stdout.close()
        p.wait()


def diff_sum(px, bg):
    """逐像素 |ΔR|+|ΔG|+|ΔB|，与 compare-real.diff_mask 的判据相同（> 阈值 即掩码）。"""
    d = [abs(a - b) for a, b in zip(px, bg)]
    return [d[i] + d[i + 1] + d[i + 2] for i in range(0, len(d), 3)]


class Regions:
    """像素下标集合：ROI ∩ 地平线以下、再去掉灯身框。与 compare-real 的 mask_stats(rows=(hz,h)) / outside() 同义。"""

    def __init__(self, w, h, roi, hz, xbox=None):
        self.w, self.h = w, h
        below = [y * w + x for y in range(max(hz, roi[1]), min(h, roi[3])) for x in range(roi[0], roi[2])]
        self.idx = {"below": below}
        if xbox:
            def inbox(i):
                x, y = i % w, i // w
                return max(0, xbox[0]) <= x < min(w, xbox[2]) and max(0, xbox[1]) <= y < min(h, xbox[3])
            self.idx["belowOutsideBox"] = [i for i in below if not inbox(i)]
        roi_all = [y * w + x for y in range(roi[1], roi[3]) for x in range(roi[0], roi[2])]
        self.idx["roi"] = roi_all

    def count(self, ds, thr, region):
        return sum(1 for i in self.idx[region] if ds[i] > thr)

    def mask(self, ds, thr, region):
        m = bytearray(self.w * self.h)
        for i in self.idx[region]:
            if ds[i] > thr:
                m[i] = 1
        return m


def components(mask, w, h):
    """8 连通域面积列表（降序）。"""
    seen = bytearray(len(mask))
    out = []
    for s in range(len(mask)):
        if not mask[s] or seen[s]:
            continue
        stack, n = [s], 0
        seen[s] = 1
        while stack:
            i = stack.pop()
            n += 1
            x, y = i % w, i // w
            for dy in (-1, 0, 1):
                yy = y + dy
                if not 0 <= yy < h:
                    continue
                for dx in (-1, 0, 1):
                    xx = x + dx
                    if 0 <= xx < w:
                        j = yy * w + xx
                        if mask[j] and not seen[j]:
                            seen[j] = 1
                            stack.append(j)
        out.append(n)
    return sorted(out, reverse=True)


# ---------- 统计 ----------

def describe(xs):
    xs = list(xs)
    n = len(xs)
    m = statistics.mean(xs) if n else None
    sd = statistics.stdev(xs) if n > 1 else None
    return {"n": n, "mean": r3(m), "sd": r3(sd), "cv": r3(sd / m) if sd is not None and m else None,
            "median": r3(statistics.median(xs)) if n else None, "min": min(xs) if n else None, "max": max(xs) if n else None}


def r3(x):
    return None if x is None else round(x, 3)


# 学生 t 分布 0.975 分位（自由度 1..30），其余按 1/df 线性插值；df > 30 时插值到 1.96
_T975 = [12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160, 2.145, 2.131,
         2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056, 2.052, 2.048, 2.045, 2.042]


def t975(df):
    if df >= 30:
        return 1.96 + (2.042 - 1.96) * 30 / df
    lo = max(1, int(df))
    if lo >= 30:
        return _T975[29]
    a, b = _T975[lo - 1], _T975[lo]
    f = (1 / lo - 1 / df) / (1 / lo - 1 / (lo + 1))
    return a + (b - a) * f


def ratio_ci(p, r, n_boot, seed):
    """均值比 mean(p)/mean(r)：两侧独立有放回重采样（固定种子，结果可复现）的 95% 百分位区间，
    以及对数尺度 delta 法区间。"""
    mp, mr = statistics.mean(p), statistics.mean(r)
    rng = random.Random(seed)
    bs = []
    for _ in range(n_boot):
        a = statistics.mean(rng.choices(p, k=len(p)))
        b = statistics.mean(rng.choices(r, k=len(r)))
        if b > 0:
            bs.append(a / b)
    bs.sort()
    q = lambda f: bs[min(len(bs) - 1, int(f * len(bs)))]
    var = (statistics.variance(p) / (len(p) * mp * mp) if len(p) > 1 else 0) + \
          (statistics.variance(r) / (len(r) * mr * mr) if len(r) > 1 else 0)
    se = math.sqrt(var)
    R = mp / mr
    # 对数尺度 Welch：自由度按 Welch–Satterthwaite，样本少（实拍 5 段）时比 1.96 与百分位自助法更保守
    a = statistics.variance(p) / (len(p) * mp * mp) if len(p) > 1 else 0
    b = statistics.variance(r) / (len(r) * mr * mr) if len(r) > 1 else 0
    df = (a + b) ** 2 / ((a * a / (len(p) - 1) if len(p) > 1 else 0) + (b * b / (len(r) - 1) if len(r) > 1 else 0) or 1e-12)
    tq = t975(df)
    return {"ratio": r3(R), "logWelch95": [r3(R * math.exp(-tq * se)), r3(R * math.exp(tq * se))], "welchDf": round(df, 1),
            "bootstrap95": [r3(q(0.025)), r3(q(0.975))], "bootstrapN": n_boot, "bootstrapSeed": seed,
            "logDelta95": [r3(R * math.exp(-1.96 * se)), r3(R * math.exp(1.96 * se))], "logSE": r3(se),
            "note": "主区间 logWelch95；自助法与 1.96 在 n=5 时偏窄，仅供参考"}


# ---------- pool：冰灯正午 ----------

def load_geometry(paths):
    """从全部参考 compare.json 读几何参数并断言一致。"""
    keys = ("size", "roi", "horizonRow", "diffThreshold", "realBackgroundSeconds", "mode")
    docs = [require_legacy(json.loads(Path(p).read_text()), p) for p in paths]
    g = {k: docs[0][k] for k in keys}
    # 补拍的 cmp1..4 未带 --exclude-box：取有此项的对照（原始段）的框，并要求所有带框的对照一致
    boxes = [d["excludeBox"] for d in docs if d.get("excludeBox")]
    g["excludeBox"] = boxes[0] if boxes else None
    for p, d in zip(paths, docs):
        for k in keys:
            if d[k] != g[k]:
                sys.exit(f"几何参数不一致：{p} 的 {k} = {d[k]}，参考为 {g[k]}")
        if d.get("excludeBox") and d["excludeBox"]["pixels"] != g["excludeBox"]["pixels"]:
            sys.exit(f"excludeBox 不一致：{p}")
    return g, docs


def onset(video, cam, spec, w, h, recorded_offset):
    """可见事件的第一帧：探针圆内平均“黄度”(R+G)/2−B 在搜索窗内的最大单帧跃升，取跃升后的那一帧。"""
    pt, rad = spec["point"], spec["radius"]
    cx, cy, _, ppb = CR.project(cam, pt, w, h)
    rp = rad * ppb
    pix = [(y * w + x) for y in range(int(cy - rp), int(cy + rp) + 1) for x in range(int(cx - rp), int(cx + rp) + 1)
           if (x - cx) ** 2 + (y - cy) ** 2 <= rp * rp]
    lo, hi = spec["searchSeconds"]
    series = []
    for k, f in enumerate(all_frames(video, w, h)):
        if k / FPS > hi + 0.2:
            break
        r = g = b = 0
        for i in pix:
            o = i * 3
            r += f[o]
            g += f[o + 1]
            b += f[o + 2]
        n = len(pix)
        series.append((r + g) / 2 / n - b / n)
    jumps = [(series[k] - series[k - 1], k) for k in range(1, len(series)) if lo <= k / FPS <= hi]
    jumps.sort(reverse=True)
    (j1, k), (j2, _) = jumps[0], jumps[1]
    derived = k / FPS - spec["tick"] / TPS
    return {"rule": f"探针 {pt} 半径 {rad} 方块内平均 (R+G)/2−B 的最大单帧跃升，取跃升后的第一帧；offset = 帧pts − {spec['tick']}/20",
            "frame": k, "pts": r3(k / FPS), "jump": round(j1, 1), "secondJump": round(j2, 1),
            "derivedOffset": round(derived, 4), "recordedOffset": recorded_offset,
            "recordedMinusDerivedFrames": round((recorded_offset - derived) * FPS, 2),
            "nominalTickFrameIsOnsetFrame": frame_at(recorded_offset + spec["tick"] / TPS + SEEK_EPS) == k,
            "series": {str(i): round(v, 1) for i, v in enumerate(series) if abs(i - k) <= 6}}


def pace(meta_path):
    if not meta_path or not Path(meta_path).exists():
        return None
    d = json.loads(Path(meta_path).read_text())
    d = d.get("data", d)
    d = d.get("data", d)
    return {k: d.get(k) for k in ("captured", "encoded", "duplicate", "dropped", "rendererFps", "capturedFps", "elapsedSeconds")}


def pool(manifest_path, out):
    man = json.loads(Path(manifest_path).read_text())
    out.mkdir(parents=True, exist_ok=True)
    caps = man["captures"]
    geo, ref_docs = load_geometry([c["compare"] for c in caps])
    w, h = geo["size"]
    roi, hz, thr0 = geo["roi"], geo["horizonRow"], geo["diffThreshold"]
    xbox = (geo["excludeBox"] or {}).get("pixels")
    ticks = man["ticks"]
    thresholds = man.get("thresholds", [thr0])
    if thr0 not in thresholds:
        thresholds.append(thr0)
    reg = Regions(w, h, roi, hz, xbox)
    cam = json.loads((Path(man["cameraReport"])).read_text())["render"]["camera"]
    log = lambda *a: print(*a, file=sys.stderr, flush=True)

    def stat_frame(px, bg):
        ds = diff_sum(px, bg)
        res = {rg: {str(t): reg.count(ds, t, rg) for t in thresholds} for rg in ("below", "belowOutsideBox") if rg in reg.idx}
        return ds, res

    # --- 实拍 ---
    real = []
    for c, ref in zip(caps, ref_docs):
        log("实拍", c["name"])
        info = probe_video(c["video"])
        bg = CR.raw(c["video"], w, h, geo["realBackgroundSeconds"])
        entry = {"name": c["name"], "role": c.get("role", "repeat"), "video": c["video"], "videoSha256": sha256(c["video"]),
                 "offset": c["offset"], "offsetSource": c.get("offsetSource"), "video_info": info, "pace": pace(c.get("meta")),
                 "compare": c["compare"], "ticks": {}}
        if man.get("onset"):
            entry["onset"] = onset(c["video"], cam, man["onset"], w, h, c["offset"])
        # 底噪：起效前（pts < offset − 1 帧）各帧与背景帧的差分
        noise = {}
        k = 1
        while (k + 1) / FPS < c["offset"]:
            _, res = stat_frame(CR.raw(c["video"], w, h, k / FPS + SEEK_EPS), bg)
            noise[str(k)] = res
            k += 1
        entry["noiseFloor"] = noise
        entry["_bg"] = bg
        for t in ticks:
            row = {}
            for k in (-1, 0, 1):
                seek = c["offset"] + t / TPS + SEEK_EPS + k / FPS
                idx = frame_at(seek)
                px = CR.raw(c["video"], w, h, seek)
                ds, res = stat_frame(px, bg)
                fr = {"seek": round(seek, 4), "frame": idx, "pts": r3(idx / FPS),
                      "effectiveTick": round((idx / FPS - c["offset"]) * TPS, 3), "pixels": res}
                if k == 0:
                    m = reg.mask(ds, thr0, "below")
                    fr["blobs"] = components(m, w, h)
                    if "belowOutsideBox" in reg.idx:
                        fr["blobsOutsideBox"] = components(reg.mask(ds, thr0, "belowOutsideBox"), w, h)
                row[str(k)] = fr
            entry["ticks"][str(t)] = row
        real.append(entry)

    # 背景互查：各段 0 s 背景帧两两差分（地平线以下），排查上一段残留的落地粒子
    bgcheck = {}
    for i in range(len(real)):
        for j in range(i + 1, len(real)):
            ds = diff_sum(real[i]["_bg"], real[j]["_bg"])
            bgcheck[f"{real[i]['name']}~{real[j]['name']}"] = {rg: reg.count(ds, thr0, rg) for rg in ("below", "belowOutsideBox") if rg in reg.idx}
    for e in real:
        del e["_bg"]

    # --- 预览 ---
    shifts = man.get("previewShifts", [0])
    prev = []
    for p in man["previews"]:
        log("预览", p["name"])
        d = Path(p["dir"])
        bg = CR.raw(d / "frames" / "background.png", w, h, yuv=True)
        entry = {"name": p["name"], "seed": p.get("seed"), "dir": str(d), "set": p.get("set", "pool"), "ticks": {}}
        for t in ticks:
            row = {}
            for s in shifts:
                f = d / "frames" / f"tick_{t + s}.png"
                if not f.exists():
                    if s == 0:
                        sys.exit(f"缺少预览帧 {f}")
                    continue
                ds, res = stat_frame(CR.raw(f, w, h, yuv=True), bg)
                fr = {"file": str(f), "pixels": res}
                if s == 0:
                    fr["blobs"] = components(reg.mask(ds, thr0, "below"), w, h)
                    if "belowOutsideBox" in reg.idx:
                        fr["blobsOutsideBox"] = components(reg.mask(ds, thr0, "belowOutsideBox"), w, h)
                row[str(s)] = fr
            entry["ticks"][str(t)] = row
        prev.append(entry)

    # --- 复现断言：逐项对照已有 compare.json（实拍、after、种子）与 summary.json ---
    repro = []

    def check(what, got, want):
        ok = got == want
        repro.append({"what": what, "got": got, "want": want, "ok": ok})

    byname = {p["name"]: p for p in prev}
    for c, e, ref in zip(caps, real, ref_docs):
        for r in ref["rows"]:
            t = r["tick"]
            if str(t) not in e["ticks"]:
                continue
            fr = e["ticks"][str(t)]["0"]
            check(f"{c['name']} t{t} 实拍地平线以下像素", fr["pixels"]["below"][str(thr0)], r["variants"]["after"]["belowHorizon"]["realPixels"])
            check(f"{c['name']} t{t} 实拍取帧秒数", round(c["offset"] + t / TPS + SEEK_EPS, 3), r["realSeconds"])
            ap = c.get("referencePreviews", {})
            if "after" in ap and ap["after"] in byname:
                check(f"{c['name']} t{t} 预览 after 地平线以下像素", byname[ap["after"]]["ticks"][str(t)]["0"]["pixels"]["below"][str(thr0)],
                      r["variants"]["after"]["belowHorizon"]["previewPixels"])
            want = (r.get("seedSpread") or {}).get("belowHorizonAreaRatio")
            if want and "seeds" in ap:
                rp = fr["pixels"]["below"][str(thr0)]
                got = [round(byname[s]["ticks"][str(t)]["0"]["pixels"]["below"][str(thr0)] / rp, 3) for s in ap["seeds"]]
                check(f"{c['name']} t{t} 种子面积比", got, want)
    if man.get("referenceSummary"):
        sm = require_legacy(json.loads(Path(man["referenceSummary"]).read_text()), man["referenceSummary"])
        orig = next(c for c in caps if c.get("role") == "original")
        gate = [byname[n] for n in man["gatePreviews"]]
        oe = next(e for e in real if e["name"] == orig["name"])
        for ck in sm["checks"]:
            if not ck["id"].startswith("noon-particles-t"):
                continue
            t = int(ck["id"].rsplit("t", 1)[1])
            rp = oe["ticks"][str(t)]["0"]["pixels"]["below"][str(thr0)]
            rs = [round(g["ticks"][str(t)]["0"]["pixels"]["below"][str(thr0)] / rp, 3) for g in gate]
            check(f"原判定 {ck['id']} 统计量（after+种子面积比均值）", round(statistics.mean(rs), 3), ck["measured"]["afterSeedMean"])
            check(f"原判定 {ck['id']} 结果", "fail" if not (CR.AREA[0] <= round(statistics.mean(rs), 3) <= CR.AREA[1]) else "pass", ck["status"])
    # 池内种子与原校准同种子的预览是否逐像素数相同（只报告：同一二进制应相同，换了二进制则不同）
    pool_vs_gate = {}
    for p in prev:
        if p["set"] != "pool":
            continue
        g = next((q for q in prev if q["set"] == "gate" and q["seed"] == p["seed"]), None)
        if g:
            pool_vs_gate[p["name"]] = all(p["ticks"][str(t)]["0"]["pixels"] == g["ticks"][str(t)]["0"]["pixels"] for t in ticks)
    bad = [r for r in repro if not r["ok"]]
    (out / "reproduction.json").write_text(json.dumps({"ok": not bad, "poolSeedSameAsOriginalRender": pool_vs_gate,
                                                       "checks": repro}, ensure_ascii=False, indent=2) + "\n")
    if bad:
        sys.exit("复现失败（同口径不成立，不写结论）：\n" + "\n".join(f"  {b['what']}: got {b['got']} want {b['want']}" for b in bad))
    log(f"复现通过 {len(repro)} 项")

    # --- 汇总 ---
    pool_prev = [p for p in prev if p["set"] == "pool"]
    gate_prev = [byname[n] for n in man["gatePreviews"]]
    nb, bseed = man.get("bootstrap", {}).get("n", 20000), man.get("bootstrap", {}).get("seed", 20261215)
    regions = [rg for rg in ("below", "belowOutsideBox") if rg in reg.idx]
    summary = {}
    for t in ticks:
        T = str(t)
        st = {}
        for rg in regions:
            st[rg] = {}
            for thr in thresholds:
                rs = [e["ticks"][T]["0"]["pixels"][rg][str(thr)] for e in real]
                ps = [p["ticks"][T]["0"]["pixels"][rg][str(thr)] for p in pool_prev]
                gs = [p["ticks"][T]["0"]["pixels"][rg][str(thr)] for p in gate_prev]
                d = {"real": rs, "realNames": [e["name"] for e in real], "preview": ps, "previewNames": [p["name"] for p in pool_prev],
                     "realStats": describe(rs), "previewStats": describe(ps)}
                if min(rs) > 0:
                    d["ratioOfMeans"] = ratio_ci(ps, rs, nb, bseed + t)
                    # 原判定统计量（after+种子 3 个，逐个比单段实拍后取均值）按每段实拍各算一遍
                    d["gateStatPerCapture"] = {e["name"]: r3(statistics.mean(g / r for g in gs)) for e, r in zip(real, rs)}
                    d["gateStatPooled"] = r3(statistics.mean(gs) / statistics.mean(rs))
                    # 同一统计量换成全部池内种子（种子越多，预览侧随机序列的影响越小）
                    d["gateStatPerCaptureAllSeeds"] = {e["name"]: r3(statistics.mean(p / r for p in ps)) for e, r in zip(real, rs)}
                    d["leaveOneOut"] = {e["name"]: r3(statistics.mean(ps) / statistics.mean([x for j, x in enumerate(rs) if j != i]))
                                        for i, e in enumerate(real)}
                    logs = [math.log(x) for x in rs]
                    homo = {}
                    for i, e in enumerate(real):
                        rest = [x for j, x in enumerate(logs) if j != i]
                        if len(rest) > 1 and statistics.stdev(rest) > 0:
                            homo[e["name"]] = r3((logs[i] - statistics.mean(rest)) / statistics.stdev(rest))
                    d["leaveOneOutZ"] = homo
                    d["previewWithinRealRange"] = sum(min(rs) <= x <= max(rs) for x in ps)
                st[rg][str(thr)] = d
        # 时间：名义帧为主值；±1 帧只估斜率
        tm = {}
        for rg in regions:
            slopes, q = [], []
            for e in real:
                a, b = e["ticks"][T]["-1"], e["ticks"][T]["1"]
                pa, pb = a["pixels"][rg][str(thr0)], b["pixels"][rg][str(thr0)]
                dt = b["effectiveTick"] - a["effectiveTick"]
                if pa > 0 and pb > 0 and dt > 0:
                    slopes.append((math.log(pb) - math.log(pa)) / dt)
                q.append(e["ticks"][T]["0"]["effectiveTick"] - t)
            sp = None
            if all(str(s) in p["ticks"][T] for p in pool_prev for s in (-1, 1)):
                m1 = statistics.mean(p["ticks"][T]["-1"]["pixels"][rg][str(thr0)] for p in pool_prev)
                p1 = statistics.mean(p["ticks"][T]["1"]["pixels"][rg][str(thr0)] for p in pool_prev)
                if m1 > 0 and p1 > 0:
                    sp = (math.log(p1) - math.log(m1)) / 2
            s_real = statistics.median(slopes) if slopes else None
            s = s_real if s_real is not None else sp
            qm = statistics.mean(q)
            t_on = 0.5 * FPS ** -1 * TPS  # “第一帧”标定：真实事件在前一帧与该帧之间，期望晚半帧
            tm[rg] = {
                "realSlopePerTick": [r3(x) for x in slopes], "realSlopeMedian": r3(s_real), "previewSlopePerTick": r3(sp),
                "quantizationTicks": [round(x, 3) for x in q], "quantizationMean": round(qm, 3),
                "onsetDefinitionLateTicks": {"mean": round(t_on, 3), "range": [0, round(2 * t_on, 3)]},
                "ratioFactorQuantization": r3(math.exp(s * qm)) if s is not None else None,
                "ratioFactorOnset": {"mean": r3(math.exp(s * t_on)), "range": [r3(math.exp(s * 2 * t_on)), 1.0]} if s is not None else None,
                "note": "ratioFactor：把实拍从“偏晚”校回名义时刻后，预览/实拍比值应乘的系数（仅为估计，不替换名义值）",
            }
        # 斑块：数量对应存活粒子数，单斑面积对应尺寸与贴图
        bl = {}
        for key in ("blobs", "blobsOutsideBox"):
            rb = [e["ticks"][T]["0"].get(key) for e in real]
            pb = [p["ticks"][T]["0"].get(key) for p in pool_prev]
            if rb[0] is None:
                continue
            bl[key] = {
                "realCount": [len(x) for x in rb], "previewCount": [len(x) for x in pb],
                "realCountStats": describe([len(x) for x in rb]), "previewCountStats": describe([len(x) for x in pb]),
                "realBlobMedianArea": r3(statistics.median([a for x in rb for a in x])) if any(rb) else None,
                "previewBlobMedianArea": r3(statistics.median([a for x in pb for a in x])) if any(pb) else None,
                "realBlobMeanArea": r3(statistics.mean([a for x in rb for a in x])) if any(rb) else None,
                "previewBlobMeanArea": r3(statistics.mean([a for x in pb for a in x])) if any(pb) else None,
            }
        summary[T] = {"stats": st, "timing": tm, "blobs": bl}

    doc = {"tool": "delivery/scripts/multi-real.py pool", "manifest": str(manifest_path), "previewBinary": man.get("previewBinary"),
           "referenceFrameRule": "legacy", "referenceSelection": man.get("referenceSelection"), "geometry": geo,
           "thresholds": thresholds, "previewShifts": shifts, "gatePreviews": man["gatePreviews"],
           "criterionNote": "原判定（compare-real.py：after+3 种子面积比均值 ∈ [0.67, 1.5]，单段实拍）不变；本文件只作诊断补充",
           "captures": real, "previews": prev, "backgroundCrossCheck": bgcheck, "summary": summary}
    (out / "pool.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
    write_samples_csv(out / "samples.csv", real, prev, ticks, regions, thresholds)
    write_pool_svg(out / "pool.svg", summary, ticks, str(thr0))
    write_pool_sheet(out / "sheet.png", man, real, pool_prev[: man.get("sheetPreviews", 4)], ticks, w, h, roi, hz)
    print(json.dumps({"out": str(out), "reproduced": len(repro),
                      "ratio": {T: summary[T]["stats"]["below"][str(thr0)].get("ratioOfMeans", {}).get("ratio") for T in summary}},
                     ensure_ascii=False))


def write_samples_csv(path, real, prev, ticks, regions, thresholds):
    lines = ["side,name,tick,frameShift,region,threshold,pixels,frame,effectiveTick"]
    for e in real:
        for t in ticks:
            for k, fr in e["ticks"][str(t)].items():
                for rg in regions:
                    for thr in thresholds:
                        lines.append(f"real,{e['name']},{t},{k},{rg},{thr},{fr['pixels'][rg][str(thr)]},{fr['frame']},{fr['effectiveTick']}")
    for p in prev:
        for t in ticks:
            for s, fr in p["ticks"][str(t)].items():
                for rg in regions:
                    for thr in thresholds:
                        lines.append(f"preview,{p['name']},{t},{s},{rg},{thr},{fr['pixels'][rg][str(thr)]},,{t + int(s)}")
    path.write_text("\n".join(lines) + "\n")


# ---------- 可视化（SVG，手写；蓝 = 实拍，橙 = 预览） ----------

BLUE, ORANGE, INK, INK2, GRID = "#257de0", "#f47230", "#191919", "#666666", "#e6e6e6"


def svg_doc(wd, ht, body, title):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{wd}" height="{ht}" viewBox="0 0 {wd} {ht}" '
            f'font-family="-apple-system,Segoe UI,sans-serif" font-size="12">\n<title>{title}</title>\n'
            f'<rect width="{wd}" height="{ht}" fill="#ffffff"/>\n{body}\n</svg>\n')


def write_pool_svg(path, summary, ticks, thr):
    W, H = 980, 760
    parts = []
    # 面板 1：各 tick 原始样本（对数纵轴）
    x0, y0, pw, ph = 70, 50, 860, 300
    regions = [("below", "地平线以下"), ("belowOutsideBox", "地平线以下且灯身框外")]
    vals = [v for T in summary for rg, _ in regions if rg in summary[T]["stats"]
            for v in summary[T]["stats"][rg][thr]["real"] + summary[T]["stats"][rg][thr]["preview"] if v > 0]
    lo, hi = math.log10(max(1, min(vals)) * 0.8), math.log10(max(vals) * 1.25)
    Y = lambda v: y0 + ph - (math.log10(max(v, 1)) - lo) / (hi - lo) * ph
    parts.append(f'<text x="{x0}" y="24" font-size="15" fill="{INK}">每个 tick 的原始样本：差分掩码像素数（对数轴，1280×720 口径，阈值 {thr}）</text>')
    parts.append(f'<g font-size="12"><circle cx="{x0 + 600}" cy="20" r="5" fill="{BLUE}"/><text x="{x0 + 610}" y="24" fill="{INK}">实拍（每段一点）</text>'
                 f'<circle cx="{x0 + 720}" cy="20" r="5" fill="{ORANGE}"/><text x="{x0 + 730}" y="24" fill="{INK}">预览（每个种子一点）</text></g>')
    e = lo
    while e <= hi:
        for m in (1, 2, 5):
            v = m * 10 ** math.floor(e)
            if lo <= math.log10(v) <= hi:
                parts.append(f'<line x1="{x0}" x2="{x0 + pw}" y1="{Y(v):.1f}" y2="{Y(v):.1f}" stroke="{GRID}"/>'
                             f'<text x="{x0 - 6}" y="{Y(v) + 4:.1f}" text-anchor="end" fill="{INK2}">{v:g}</text>')
        e = math.floor(e) + 1
    slot = pw / len(ticks)
    for i, t in enumerate(ticks):
        T = str(t)
        cx = x0 + slot * (i + 0.5)
        parts.append(f'<text x="{cx:.1f}" y="{y0 + ph + 18}" text-anchor="middle" fill="{INK}">tick {t}</text>')
        for j, (rg, label) in enumerate(regions):
            if rg not in summary[T]["stats"]:
                continue
            d = summary[T]["stats"][rg][thr]
            gx = cx + (j - 0.5) * slot * 0.45
            parts.append(f'<text x="{gx:.1f}" y="{y0 + ph + 32}" text-anchor="middle" font-size="10" fill="{INK2}">{"全部" if j == 0 else "框外"}</text>')
            for side, col, dx, names in (("real", BLUE, -9, d["realNames"]), ("preview", ORANGE, 9, d["previewNames"])):
                xs = d[side]
                for k, (v, nm) in enumerate(zip(xs, names)):
                    jit = ((k * 7) % 9 - 4) * 1.3
                    parts.append(f'<circle cx="{gx + dx + jit:.1f}" cy="{Y(v):.1f}" r="4" fill="{col}" fill-opacity="0.75" stroke="#fff" stroke-width="1">'
                                 f'<title>{label} tick {t} {"实拍" if side == "real" else "预览"} {nm}: {v} px</title></circle>')
                m = statistics.mean(xs)
                parts.append(f'<line x1="{gx + dx - 8:.1f}" x2="{gx + dx + 8:.1f}" y1="{Y(m):.1f}" y2="{Y(m):.1f}" stroke="{INK}" stroke-width="2"/>')
    # 面板 2：均值比与 95% 区间；每段实拍的原判定统计量
    y1, ph2 = y0 + ph + 80, 260
    parts.append(f'<text x="{x0}" y="{y1 - 16}" font-size="15" fill="{INK}">预览/实拍：合并均值比（黑，对数 Welch 95% 区间）与原判定统计量逐段实拍（蓝点）；灰带 = 原门槛 [0.67, 1.5]</text>')
    rlo, rhi = math.log10(0.4), math.log10(4.0)
    Yr = lambda v: y1 + ph2 - (math.log10(min(max(v, 0.4), 4.0)) - rlo) / (rhi - rlo) * ph2
    parts.append(f'<rect x="{x0}" y="{Yr(1.5):.1f}" width="{pw}" height="{Yr(0.67) - Yr(1.5):.1f}" fill="#f2f2f2"/>')
    for v in (0.5, 0.67, 1, 1.5, 2, 3):
        parts.append(f'<line x1="{x0}" x2="{x0 + pw}" y1="{Yr(v):.1f}" y2="{Yr(v):.1f}" stroke="{GRID if v != 1 else "#bdbdbd"}"/>'
                     f'<text x="{x0 - 6}" y="{Yr(v) + 4:.1f}" text-anchor="end" fill="{INK2}">{v:g}</text>')
    for i, t in enumerate(ticks):
        T = str(t)
        cx = x0 + slot * (i + 0.5)
        parts.append(f'<text x="{cx:.1f}" y="{y1 + ph2 + 18}" text-anchor="middle" fill="{INK}">tick {t}</text>')
        for j, (rg, label) in enumerate(regions):
            if rg not in summary[T]["stats"]:
                continue
            d = summary[T]["stats"][rg][thr]
            gx = cx + (j - 0.5) * slot * 0.45
            parts.append(f'<text x="{gx:.1f}" y="{y1 + ph2 + 32}" text-anchor="middle" font-size="10" fill="{INK2}">{"全部" if j == 0 else "框外"}</text>')
            ro = d.get("ratioOfMeans")
            if not ro:
                continue
            a, b = ro["logWelch95"]
            parts.append(f'<line x1="{gx:.1f}" x2="{gx:.1f}" y1="{Yr(a):.1f}" y2="{Yr(b):.1f}" stroke="{INK}" stroke-width="2"/>'
                         f'<rect x="{gx - 5:.1f}" y="{Yr(ro["ratio"]) - 5:.1f}" width="10" height="10" fill="{INK}">'
                         f'<title>{label} tick {t} 均值比 {ro["ratio"]}（95% {a}–{b}）</title></rect>'
                         f'<text x="{gx + 8:.1f}" y="{Yr(ro["ratio"]) + 4:.1f}" font-size="10" fill="{INK}">{ro["ratio"]}</text>')
            for k, (nm, v) in enumerate(d["gateStatPerCapture"].items()):
                parts.append(f'<circle cx="{gx - 14 - (k % 3) * 4:.1f}" cy="{Yr(v):.1f}" r="4" fill="{BLUE}" fill-opacity="0.75" stroke="#fff">'
                             f'<title>{label} tick {t} 原判定统计量 vs {nm}: {v}</title></circle>')
    path.write_text(svg_doc(W, H, "\n".join(parts), "冰灯正午多次实拍汇总"))


def write_pool_sheet(path, man, real, prevs, ticks, w, h, roi, hz):
    """对照图：每行一个 tick，列 = 各段实拍名义帧 | 预览若干种子；只裁 ROI ∩ 地平线以下。"""
    sx, sy = 2560 / w, 1440 / h
    cx0, cy0 = int(roi[0] * sx), int(hz * sy)
    cw, ch = int((roi[2] - roi[0]) * sx) // 2 * 2, int((roi[3] - hz) * sy) // 2 * 2
    tw = 300
    th = int(tw * ch / cw) // 2 * 2
    inputs, rows = [], []
    n = 0
    for i, t in enumerate(ticks):
        cols = []
        for e in real:
            fr = e["ticks"][str(t)]["0"]
            inputs += ["-ss", f"{fr['seek']:.4f}", "-i", e["video"]]
            cols.append(f"[{n}]crop={cw}:{ch}:{cx0}:{cy0},scale={tw}:{th}:flags=area,drawtext=text='{e['name']}':x=4:y=4:fontsize=14:fontcolor=white:box=1:boxcolor=black@0.5[c{i}_{len(cols)}]")
            n += 1
        for p in prevs:
            inputs += ["-i", p["ticks"][str(t)]["0"]["file"]]
            cols.append(f"[{n}]format=yuv420p,crop={cw}:{ch}:{cx0}:{cy0},scale={tw}:{th}:flags=area,drawtext=text='{p['name']} t{t}':x=4:y=4:fontsize=14:fontcolor=white:box=1:boxcolor=black@0.5[c{i}_{len(cols)}]")
            n += 1
        rows.append(";".join(cols) + ";" + "".join(f"[c{i}_{k}]" for k in range(len(cols))) + f"hstack=inputs={len(cols)}[r{i}]")
    chain = ";".join(rows) + ";" + "".join(f"[r{i}]" for i in range(len(ticks))) + f"vstack=inputs={len(ticks)}[v]"
    try:
        CR.ffmpeg(*inputs, "-filter_complex", chain, "-map", "[v]", "-frames:v", "1", str(path))
    except SystemExit as ex:  # ffmpeg 未带 drawtext（无 libfreetype）时退回无标注；列顺序见 pool.json
        print(f"对照图带标注失败，改为无标注：{ex}", file=sys.stderr)
        import re
        chain = re.sub(r",drawtext=[^\[]*", "", chain)
        CR.ffmpeg(*inputs, "-filter_complex", chain, "-map", "[v]", "-frames:v", "1", str(path))


# ---------- timeline：水晶夜间 ----------

def frame_features(px, bg, roi, w, thr, bright_thr=180):
    ds = diff_sum(px, bg)
    n_b = n_d = n_bf = 0
    sx = sy = 0
    bx0, by0, bx1, by1 = 10 ** 9, 10 ** 9, -1, -1
    cr = [0, 0, 0]
    xs, ys = [], []
    for y in range(roi[1], roi[3]):
        base = y * w
        for x in range(roi[0], roi[2]):
            i = base + x
            o = i * 3
            if ds[i] > thr:
                n_d += 1
                cr[0] += px[o]
                cr[1] += px[o + 1]
                cr[2] += px[o + 2]
            if px[o] + px[o + 1] + px[o + 2] > bright_thr:
                n_b += 1
                if ds[i] > thr:  # 轨迹只看“亮且与背景不同”的像素，排除实拍里静态的亮物
                    n_bf += 1
                    xs.append(x)
                    ys.append(y)
                    sx += x
                    sy += y
                    bx0, by0, bx1, by1 = min(bx0, x), min(by0, y), max(bx1, x), max(by1, y)
    mc = [round(c / n_d, 1) for c in cr] if n_d else None
    xs.sort()
    ys.sort()
    pct = lambda v, f: v[min(len(v) - 1, int(f * len(v)))]
    return {"brightSpan5_95": [pct(xs, 0.95) - pct(xs, 0.05), pct(ys, 0.95) - pct(ys, 0.05)] if n_bf else None,"bright": n_b, "diff": n_d, "brightFx": n_bf,
            "brightCentroid": [round(sx / n_bf, 1), round(sy / n_bf, 1)] if n_bf else None,
            "brightBox": [bx0, by0, bx1 + 1, by1 + 1] if n_bf else None,
            "diffMeanRGB": mc, "diffGreenShare": round(mc[1] / max(1e-9, sum(mc)), 4) if mc else None}


def detect(series, ev, to_tick):
    """同一条固定规则作用于一条序列。series: [(time, features)]，to_tick(time) → 该序列的 tick 刻度。
    规则：jump（窗内 key 最大单步上升/下降，取变化后的那一项）、argmax（窗内峰值）、
    firstAbove（窗内第一次超过窗前各项最大值，即超出底噪）、halfDecline（以平台窗均值为 1，
    下降窗内第一次跌破 0.5 的时刻，线性插值；按各自平台归一，与面积大小无关）。返回 (tick, 说明)。"""
    key, (lo, hi), rule = ev["feature"], ev["window"], ev["rule"]
    pts = [(to_tick(t), f[key]) for t, f in series if f[key] is not None]
    win = [(i, t, v) for i, (t, v) in enumerate(pts) if lo <= t <= hi]
    if not win:
        return None
    if rule == "jump":
        sign = ev.get("sign", 1)
        i, t, v = max(((i, t, v) for i, t, v in win if i > 0), key=lambda x: (x[2] - pts[x[0] - 1][1]) * sign)
        return t, {"change": r3(v - pts[i - 1][1])}
    if rule == "argmax":
        i, t, v = max(win, key=lambda x: x[2])
        return t, {"peak": v}
    if rule == "firstAbove":
        floor = max((v for t, v in pts if t < lo), default=0)
        for i, t, v in win:
            if v > floor:
                return t, {"floor": floor, "value": v}
        return None
    if rule == "halfDecline":
        a, b = ev["plateau"]
        plateau = statistics.mean(v for t, v in pts if a <= t <= b)
        level = 0.5 * plateau
        for (i, t, v) in win:
            if i > 0 and pts[i - 1][1] >= level > v:
                t0, v0 = pts[i - 1]
                return t0 + (v0 - level) / (v0 - v) * (t - t0), {"plateau": r3(plateau), "level": r3(level)}
        return None
    raise ValueError(rule)


def timeline(manifest_path, out):
    man = json.loads(Path(manifest_path).read_text())
    out.mkdir(parents=True, exist_ok=True)
    ref = require_legacy(json.loads(Path(man["compare"]).read_text()), man["compare"])
    w, h = ref["size"]
    roi, thr = ref["roi"], ref["diffThreshold"]
    video = man["real"]
    log = lambda *a: print(*a, file=sys.stderr, flush=True)
    log("实拍逐帧")
    bg = CR.raw(video, w, h, ref["realBackgroundSeconds"])
    real = [(k / FPS, frame_features(f, bg, roi, w, thr)) for k, f in enumerate(all_frames(video, w, h))]
    log("预览逐 tick")
    pdir = Path(man["previewDense"])
    pbg = CR.raw(pdir / "frames" / "background.png", w, h, yuv=True)
    # 小数 tick 的帧文件名会截断精度，按 report.json 的 tick → file 映射读取
    frames = sorted((f["tick"], pdir / f["file"]) for f in json.loads((pdir / "report.json").read_text())["render"]["frames"])
    pticks = [t for t, _ in frames]
    prev = [(t, frame_features(CR.raw(f, w, h, yuv=True), pbg, roi, w, thr)) for t, f in frames]
    # 种子离散度：同一二进制、不同 --particle-seed，只在名义 tick 上
    seed_feats = []
    for sd in man.get("previewSeeds", []):
        sd = Path(sd)
        sbg = CR.raw(sd / "frames" / "background.png", w, h, yuv=True)
        fm = {f["tick"]: sd / f["file"] for f in json.loads((sd / "report.json").read_text())["render"]["frames"]}
        seed_feats.append({t: frame_features(CR.raw(fm[t], w, h, yuv=True), sbg, roi, w, thr) for t in man["gateTicks"]})

    # 复现：名义帧亮区像素数（两套 offset）与已有 compare.json 一致
    repro = []
    offsets = man["offsets"]
    for o in offsets:
        doc = require_legacy(json.loads(Path(o["compare"]).read_text()), o["compare"])
        for r in doc["rows"]:
            t = r["tick"]
            k = frame_at(o["seconds"] + t / TPS + SEEK_EPS)
            got = real[k][1]["bright"]
            want = r["variants"]["after"]["brightArea"]["realPixels"]
            repro.append({"what": f"offset {o['seconds']} t{t} 实拍亮区像素（帧 {k}）", "got": got, "want": want, "ok": got == want})
            if t in pticks:
                # 预览侧只报告：换了预览二进制（如修正后的粒子模型）本就应该不同
                got = prev[pticks.index(t)][1]["bright"]
                want = r["variants"]["after"]["brightArea"]["previewPixels"]
                repro.append({"what": f"t{t} 预览亮区像素（密集渲染 vs 原校准 after）", "got": got, "want": want, "ok": got == want, "fatal": False})
    bad = [r for r in repro if not r["ok"] and r.get("fatal", True)]
    pv = [r for r in repro if r.get("fatal") is False]
    (out / "reproduction.json").write_text(json.dumps({"ok": not bad, "previewSameAsOriginalRender": f"{sum(r['ok'] for r in pv)}/{len(pv)}",
                                                       "checks": repro}, ensure_ascii=False, indent=2) + "\n")
    if bad:
        sys.exit("复现失败：\n" + "\n".join(f"  {b['what']}: got {b['got']} want {b['want']}" for b in bad))
    log(f"复现通过 {len(repro)} 项")

    # 相变：同一条规则分别作用于实拍（帧）与预览（tick）
    # 实拍先换算到原判定 offset 的 tick 刻度，窗口两侧各放宽 0.2 s，以容纳另一套 offset
    o0 = offsets[0]["seconds"]
    events = []
    for ev in man["events"]:
        lo_t, hi_t = ev["window"]
        pad = 0.2 * TPS
        rb = detect(real, {**ev, "window": [lo_t - pad, hi_t + pad]}, lambda t: (t - o0) * TPS)
        pb = detect(prev, ev, lambda t: t)
        if not rb or not pb:
            events.append({**ev, "found": False})
            continue
        rt, rinfo = rb
        pt, pinfo = pb
        rsec = rt / TPS + o0
        events.append({**ev, "found": True, "realSeconds": round(rsec, 4), "realFrame": round(rsec * FPS, 2), "real": rinfo,
                       "previewTick": round(pt, 3), "preview": pinfo,
                       "realTickUnder": {str(o["seconds"]): round((rsec - o["seconds"]) * TPS, 2) for o in offsets},
                       "lagVsPreviewTicks": {str(o["seconds"]): round((rsec - o["seconds"]) * TPS - pt, 2) for o in offsets},
                       "resolutionTicks": {"real": round(TPS / FPS, 3), "preview": 1.0}})

    # 名义帧逐 tick：亮区面积 / 质心（轨迹）/ 外接框，两套 offset 并列
    # 幅度与时间分开：各序列以自己的平台（manifest.plateau 窗内亮区均值）归一，归一后的比值只剩形状与时间差
    pa, pb_ = man["plateau"]
    plat_p = statistics.mean(f["bright"] for t, f in prev if pa <= t <= pb_)
    plat_r = {str(o["seconds"]): statistics.mean(f["bright"] for t, f in real if pa <= (t - o["seconds"]) * TPS <= pb_) for o in offsets}
    gate = []
    for t in man["gateTicks"]:
        pf = prev[pticks.index(t)][1]
        row = {"tick": t, "preview": pf, "real": {}}
        if seed_feats:
            allf = [pf] + [sf[t] for sf in seed_feats]
            pick = {"bright": lambda f: f["bright"], "centroidX": lambda f: f["brightCentroid"][0], "centroidY": lambda f: f["brightCentroid"][1],
                    "boxWidth": lambda f: f["brightBox"][2] - f["brightBox"][0], "span5_95X": lambda f: f["brightSpan5_95"][0],
                    "span5_95Y": lambda f: f["brightSpan5_95"][1]}
            row["previewSeedSpread"] = {k: describe([fn(f) for f in allf]) for k, fn in pick.items()}
        for o in offsets:
            k = frame_at(o["seconds"] + t / TPS + SEEK_EPS)
            rf = real[k][1]
            c1, c2 = rf["brightCentroid"], pf["brightCentroid"]
            row["real"][str(o["seconds"])] = {
                "frame": k, "features": rf, "brightRatio": r3(pf["bright"] / rf["bright"]) if rf["bright"] else None,
                "brightRatioPlateauNormalized": r3(pf["bright"] / plat_p / (rf["bright"] / plat_r[str(o["seconds"])])) if rf["bright"] else None,
                "centroidShiftPx": [round(c2[0] - c1[0], 1), round(c2[1] - c1[1], 1)] if c1 and c2 else None,
                "span5_95Ratio": [r3(pf["brightSpan5_95"][k] / max(1, rf["brightSpan5_95"][k])) for k in (0, 1)]
                if pf["brightSpan5_95"] and rf["brightSpan5_95"] else None,
                "boxSizeRatio": [r3((pf["brightBox"][2] - pf["brightBox"][0]) / max(1, rf["brightBox"][2] - rf["brightBox"][0])),
                                 r3((pf["brightBox"][3] - pf["brightBox"][1]) / max(1, rf["brightBox"][3] - rf["brightBox"][1]))]
                if rf["brightBox"] and pf["brightBox"] else None}
        gate.append(row)

    doc = {"tool": "delivery/scripts/multi-real.py timeline", "manifest": str(manifest_path), "previewBinary": man.get("previewBinary"),
           "referenceFrameRule": "legacy", "referenceSelection": man.get("referenceSelection"), "real": video, "realSha256": sha256(video),
           "previewDense": str(pdir), "geometry": {"size": [w, h], "roi": roi, "diffThreshold": thr, "brightThreshold": 180},
           "offsets": offsets, "events": events, "gate": gate,
           "plateau": {"window": man["plateau"], "preview": r3(plat_p), "real": {k: r3(v) for k, v in plat_r.items()},
                       "ratio": {k: r3(plat_p / v) for k, v in plat_r.items()}},
           "series": {"real": [{"t": r3(t), **f} for t, f in real], "preview": [{"tick": t, **f} for t, f in prev]}}
    (out / "timeline.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
    write_timeline_svg(out / "timeline.svg", real, prev, offsets, events)
    print(json.dumps({"out": str(out), "reproduced": len(repro),
                      "events": {e["name"]: e.get("lagVsPreviewTicks") for e in events}}, ensure_ascii=False))


def write_timeline_svg(path, real, prev, offsets, events):
    W, H = 980, 640
    parts = []
    x0, pw = 70, 860
    tmin, tmax = 0, max(t for t, _ in prev)
    X = lambda t: x0 + (t - tmin) / (tmax - tmin) * pw
    panels = [("bright", "亮区像素（R+G+B>180，ROI 内）", 50), ("diffGreenShare", "差分掩码平均色的绿色占比（紫→青相变）", 360)]
    dashes = ["", "6 4"]
    for key, label, y0 in panels:
        ph = 230
        vals = [f[key] for _, f in real + prev if f[key] is not None]
        lo, hi = min(vals), max(vals)
        hi += (hi - lo) * 0.05 or 1
        Y = lambda v: y0 + ph - (v - lo) / (hi - lo) * ph
        parts.append(f'<text x="{x0}" y="{y0 - 14}" font-size="15" fill="{INK}">{label}</text>')
        for i in range(5):
            v = lo + (hi - lo) * i / 4
            parts.append(f'<line x1="{x0}" x2="{x0 + pw}" y1="{Y(v):.1f}" y2="{Y(v):.1f}" stroke="{GRID}"/>'
                         f'<text x="{x0 - 6}" y="{Y(v) + 4:.1f}" text-anchor="end" fill="{INK2}">{v:.3g}</text>')
        for t in range(0, int(tmax) + 1, 10):
            parts.append(f'<text x="{X(t):.1f}" y="{y0 + ph + 16}" text-anchor="middle" fill="{INK2}">{t}</text>')
        pts = " ".join(f"{X(t):.1f},{Y(f[key]):.1f}" for t, f in prev if f[key] is not None)
        parts.append(f'<polyline points="{pts}" fill="none" stroke="{ORANGE}" stroke-width="2"/>')
        for j, o in enumerate(offsets):
            pts = " ".join(f"{X((t - o['seconds']) * TPS):.1f},{Y(f[key]):.1f}" for t, f in real
                           if f[key] is not None and tmin <= (t - o["seconds"]) * TPS <= tmax)
            parts.append(f'<polyline points="{pts}" fill="none" stroke="{BLUE}" stroke-width="2" stroke-dasharray="{dashes[j % 2]}"/>')
        for e in events:
            if e.get("found"):
                parts.append(f'<line x1="{X(e["previewTick"]):.1f}" x2="{X(e["previewTick"]):.1f}" y1="{y0}" y2="{y0 + ph}" stroke="{INK2}" stroke-dasharray="2 3"/>')
    ly = 620
    parts.append(f'<g><line x1="{x0}" x2="{x0 + 24}" y1="{ly}" y2="{ly}" stroke="{ORANGE}" stroke-width="2"/><text x="{x0 + 30}" y="{ly + 4}" fill="{INK}">预览（逐 tick）</text>')
    for j, o in enumerate(offsets):
        xx = x0 + 160 + j * 260
        parts.append(f'<line x1="{xx}" x2="{xx + 24}" y1="{ly}" y2="{ly}" stroke="{BLUE}" stroke-width="2" stroke-dasharray="{dashes[j % 2]}"/>'
                     f'<text x="{xx + 30}" y="{ly + 4}" fill="{INK}">实拍 offset {o["seconds"]} s（{o["label"]}）</text>')
    parts.append(f'<text x="{x0 + pw}" y="{ly + 4}" text-anchor="end" fill="{INK2}">横轴 tick；竖虚线 = 预览侧检出的相变</text></g>')
    path.write_text(svg_doc(W, H, "\n".join(parts), "水晶夜间时间序列"))


def main():
    if len(sys.argv) != 4 or sys.argv[1] not in ("pool", "timeline"):
        sys.exit(__doc__)
    {"pool": pool, "timeline": timeline}[sys.argv[1]](Path(sys.argv[2]), Path(sys.argv[3]))


if __name__ == "__main__":
    main()
