#!/usr/bin/env python3
"""水晶夜间多段实拍对照（只读；标准库 + ffmpeg）。诊断补充，不改 compare-real.py 的原判定与任何既有 gate。

  python3 -I crystal-multi.py all <manifest.json> <out-dir>
  python3 -I crystal-multi.py holdout <out-dir>/summary.json <holdout-check.json>   # 按事先冻结的预测检查留出段

manifest 由 crystal-calibration.sh 写出：实拍段（视频、位置/录制/播放记录、父给定的施法朝向、是否留出）、
机位、服务端日志、客户端 options.txt（可选）、预览渲染根目录、已有 QA 参考（check-70/77.json、f77cmp*/compare.json）。

流程（全部参数在 PARAMS 中，先写 params.json 及其 sha256 再处理留出段）：
  1. meta     元数据与模式/FOV 校验：分辨率、帧率、丢帧/重复帧、相机位置与朝向、旁观模式、时间、FOV 推导链。
  2. clock    逐帧全画面平均亮度定 t40 首闪帧 F40（固定规则：窗口内最大单帧跃升），对照 luma.txt；
              帧号约定：顺序解码第 k 帧（pts = k/30）。compare-real 的 `-ss offset+T/20+0.001` 在 offset 恰为
              整帧时刻时取到第 k+1 帧，单列为“gate 约定”。
  3. repro    用 gate 约定逐项复现 f77cmp*/compare.json 的实拍/预览像素数，不一致即退出、不写结论。
  4. fov      早段（t14–38，法阵静止）：实拍对 FOV 70/74/77/80 仅实体渲染的亮度 NCC 与法阵亮度加权半径。
  5. entclock 法阵本体时钟：法阵区亮度对 1/12 tick 仅实体模板做 NCC，得每帧“本体等效 tick − 标签”；
              早段 t1–11（放大）与晚段 t87–97（收缩）分开报，晚段不参与任何时间拟合。
  6. series   逐帧：差分面积、亮区面积（gate 口径与去静态亮点口径）、本体/本体外分解（本体 = 同标签仅实体
              预览掩码膨胀 2 px）、本体外亮斑数（8 连通）、亮区平均亮度。预览侧同口径（全部/仅实体/仅粒子三层、
              朝向 0 的 6 个种子）。
  7. compare  固定物理时刻（标签 = F40 + 1.5·(T−40)）对照；开发段与留出段分开汇总。
"""
import hashlib
import importlib.util
import json
import math
import os
import statistics
import subprocess
import sys
import zlib
from array import array
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent


def _load(name, file):
    spec = importlib.util.spec_from_file_location(name, HERE / file)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


CR = _load("compare_real", "compare-real.py")
MR = _load("multi_real", "multi-real.py")

W, H = 1280, 720
FPS, TPS = 30, 20
PARAMS = {
    "size": [W, H],
    "diffThreshold": 45,               # 与 gate 相同
    "brightThreshold": 180,            # gate 的“亮区”：R+G+B > 180
    "roi": [214, 44, 914, 545],        # 6 份 f77cmp ROI 的并集（逐段复现时用各自 ROI）
    "f40Window": [30, 110],            # 首闪搜索窗（帧）
    "bodyDilate": 2,                   # 本体掩码膨胀（px）
    "discRadius": 2.05,                # 法阵区：半径 2.05 方块圆（缩放 4 时纹理所在）投影外接框 + 4 px
    "discBoxFov": 70,                  # 法阵区外接框按此 FOV（成像最大）投影
    "radiusBinaryThreshold": 20,       # 二值半径：亮度差 > 20
    "crystalColumnHalf": 14,           # 法阵区内去掉水晶所在竖条（法阵中心以上）
    "nccSearch": 3.0,                  # 本体时钟：模板搜索 ±3 tick
    "nccMin": 0.85,                    # 低于此相关度的帧不计入时钟统计
    "earlyWindow": [1.0, 11.0],        # 法阵放大段
    "lateWindow": [87.0, 97.0],        # 法阵收缩段
    "fovWindow": [14.0, 38.0],         # 法阵静止段
    "fovCandidates": [70, 74, 76, 77, 78, 80],
    "nccTieEps": 0.002,                # NCC 与峰值相差不超过此值的模板视为并列；取并列 tick 的中位数
    "nccTieMaxSpan": 0.25,             # 并列跨度超过 0.25 tick（法阵静止段）记为无法定时、不计入
    "firstFrameBias": 0.333,           # “首闪第一帧 = t40”的平均标签偏早量（tick），见 §2
    "compareTicks": [30, 45, 62, 78, 80, 90, 94],
    "seriesRange": [-1.0, 106.0],
}
CAM = None  # all() 中按 manifest 填


def r3(x):
    return None if x is None else round(x, 3)


def sha256(path):
    return MR.sha256(path)


# ---------- 几何 ----------

def project(p, fov):
    cam = {"eye": CAM["eye"], "target": CAM["target"], "fovY": fov}
    x, y, _, ppb = CR.project(cam, p, W, H)
    return x, y, ppb


def disc_box(fov=77.0):
    pts = [project([PARAMS["discRadius"] * math.cos(a / 36 * 2 * math.pi), 0.53, PARAMS["discRadius"] * math.sin(a / 36 * 2 * math.pi)], fov) for a in range(36)]
    xs, ys = [p[0] for p in pts], [p[1] for p in pts]
    return [int(min(xs)) - 4, int(min(ys)) - 4, int(max(xs)) + 5, int(max(ys)) + 5]


def disc_index():
    cx, cy, _ = project([0, 0.53, 0], 77.0)
    b = disc_box(PARAMS["discBoxFov"])  # 按最大成像（最小 FOV）取框，各 FOV 候选都不被裁切
    half = PARAMS["crystalColumnHalf"]
    return [y * W + x for y in range(b[1], b[3]) for x in range(b[0], b[2]) if not (y < cy and abs(x - cx) <= half)], cx


ROI_IDX = None
_DGI = None


def disc_green_index():
    """法阵下半椭圆（法阵中心行以下，避开水晶与上方粒子）：t40 换 awakened 模型时颜色由紫变青。"""
    global _DGI
    if _DGI is None:
        idx, _ = disc_index()
        _, cy, _ = project([0, 0.53, 0], 77.0)
        _DGI = [i for i in idx if i // W > cy]
    return _DGI


def roi_index(roi):
    return [y * W + x for y in range(roi[1], roi[3]) for x in range(roi[0], roi[2])]


# ---------- 像素 ----------

def luma(px):
    return array("f", (0.2126 * px[i] + 0.7152 * px[i + 1] + 0.0722 * px[i + 2] for i in range(0, len(px), 3)))


def diff_sum(px, bg, idx):
    out = {}
    for i in idx:
        o = i * 3
        out[i] = abs(px[o] - bg[o]) + abs(px[o + 1] - bg[o + 1]) + abs(px[o + 2] - bg[o + 2])
    return out


def dilate(mask_set, r):
    out = set()
    for i in mask_set:
        x, y = i % W, i // W
        for dy in range(-r, r + 1):
            yy = y + dy
            if 0 <= yy < H:
                for dx in range(-r, r + 1):
                    xx = x + dx
                    if 0 <= xx < W:
                        out.add(yy * W + xx)
    return out


def comps(pixels):
    """8 连通域面积（降序），输入为像素下标集合。"""
    seen, out = set(), []
    for s in pixels:
        if s in seen:
            continue
        stack, n = [s], 0
        seen.add(s)
        while stack:
            i = stack.pop()
            n += 1
            x, y = i % W, i // W
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    j = (y + dy) * W + (x + dx)
                    if j in pixels and j not in seen and 0 <= x + dx < W:
                        seen.add(j)
                        stack.append(j)
        out.append(n)
    return sorted(out, reverse=True)


def metrics(px, bg, body):
    """一帧的全部面积类指标（ROI 内）。body：本体掩码像素集合（已膨胀），None 表示不分解。"""
    thr, bthr = PARAMS["diffThreshold"], PARAMS["brightThreshold"]
    ds = diff_sum(px, bg, ROI_IDX)
    diff = {i for i, v in ds.items() if v > thr}
    bright = set()
    lsum = 0.0
    for i in ROI_IDX:
        o = i * 3
        s = px[o] + px[o + 1] + px[o + 2]
        if s > bthr:
            bright.add(i)
            lsum += 0.2126 * px[o] + 0.7152 * px[o + 1] + 0.0722 * px[o + 2]
    glow = bright & diff
    m = {"diff": len(diff), "bright": len(bright), "glow": len(glow),
         "brightLuma": r3(lsum / len(bright)) if bright else None}
    if body is not None:
        m["diffBody"] = len(diff & body)
        m["brightBody"] = len(bright & body)
        m["glowBody"] = len(glow & body)
        out = glow - body
        cs = comps(out)
        m["glowOutBlobs"] = len(cs)
        m["glowOutBlobMedian"] = statistics.median(cs) if cs else None
        cs2 = comps(diff - body)
        m["diffOutBlobs"] = len(cs2)
    return m, diff


def ncc(a, b):
    n = len(a)
    ma, mb = sum(a) / n, sum(b) / n
    num = da = db = 0.0
    for x, y in zip(a, b):
        x -= ma
        y -= mb
        num += x * y
        da += x * x
        db += y * y
    return num / math.sqrt(da * db) if da > 0 and db > 0 else 0.0


def region(lum, bgl, idx):
    return array("f", (lum[i] - bgl[i] for i in idx))


def radius_moment(reg, idx, cx, binary=None):
    """法阵区沿水平方向的二阶矩半径（px）。binary=None：按亮度差加权；否则亮度差 > binary 的像素等权。"""
    sw = sx = 0.0
    for v, i in zip(reg, idx):
        if binary is not None:
            v = 1.0 if v > binary else 0.0
        if v > 0:
            sw += v
            sx += v * (i % W - cx) ** 2
    return math.sqrt(sx / sw) if sw > 0 else None


# ---------- 预览 ----------

def render_frames(d):
    rep = json.loads((Path(d) / "rune_crystal" / "report.json").read_text())
    return rep, {round(f["tick"] * 12): f for f in rep["render"]["frames"]}


def preview_png(d, f):
    return CR.raw(Path(d) / "rune_crystal" / f["file"], W, H, yuv=True)


def _preview_job(args):
    d, keys, kind, cache, body_name = args
    rep, frames = render_frames(d)
    bg = CR.raw(Path(d) / "rune_crystal" / "frames" / "background.png", W, H, yuv=True)
    bgl = luma(bg)
    didx, cx = disc_index()
    out = {}
    for k in keys:
        f = frames[k]
        px = preview_png(d, f)
        rec = {"tick": f["tick"], "quads": f["particles"]}
        if kind in ("all", "par", "ent"):
            body = load_body(cache.parent, body_name, k) if body_name else None
            m, diff = metrics(px, bg, body)
            rec.update(m)
            if kind == "ent":
                body = dilate(diff, PARAMS["bodyDilate"])
                (cache / f"{k}.z").write_bytes(zlib.compress(array("i", sorted(body)).tobytes()))
                rec["states"] = f.get("entityStates")
        if kind in ("ent", "fine", "fov", "all"):
            reg = region(luma(px), bgl, didx)
            (cache / f"{k}.disc").write_bytes(zlib.compress(reg.tobytes()))
            rec["discRadius"] = r3(radius_moment(reg, didx, cx))
            rec["discRadiusBin"] = r3(radius_moment(reg, didx, cx, PARAMS["radiusBinaryThreshold"]))
            if kind == "fine":
                rec["states"] = f.get("entityStates")
        out[k] = rec
    return out


def process_preview(name, d, kind, keys, cache_root, pool, body_name=None):
    cache = cache_root / name
    cache.mkdir(parents=True, exist_ok=True)
    done = cache / "metrics.json"
    if done.exists():
        return {int(k): v for k, v in json.loads(done.read_text()).items()}
    chunks = [keys[i::12] for i in range(12)]
    res = {}
    for part in pool.map(_preview_job, [(str(d), c, kind, cache, body_name) for c in chunks if c]):
        res.update(part)
    done.write_text(json.dumps(res))
    return res


def load_body(cache_root, name, k):
    p = cache_root / name / f"{k}.z"
    return set(array("i", zlib.decompress(p.read_bytes()))) if p.exists() else None


def load_disc(cache_root, name, k):
    a = array("f")
    a.frombytes(zlib.decompress((cache_root / name / f"{k}.disc").read_bytes()))
    return a


# ---------- 实拍 ----------

def frame_luma_series(video):
    out = []
    for px in MR.all_frames(video, W, H):
        out.append(sum(px[0::3]) * 0.2126 + sum(px[1::3]) * 0.7152 + sum(px[2::3]) * 0.0722)
    n = W * H
    return [v / n for v in out]


def detect_events(series, diffs_first):
    lo, hi = PARAMS["f40Window"]
    jumps = [(series[k] - series[k - 1], k) for k in range(max(1, lo), min(hi, len(series)))]
    jumps.sort(reverse=True)
    return {"F40": jumps[0][1], "jump": r3(jumps[0][0]), "secondJump": [jumps[1][1], r3(jumps[1][0])]}


def label(k, f40):
    return 40 + (k - f40) * 2 / 3


def key12(t):
    return round(t * 12)


def _real_job(args):
    run, f40, yaw, cache_root, rngs = args
    video = run["video"]
    bg = None
    rows, ent, fine = [], f"ent-y{yaw}", f"fine-ent-y{yaw}"
    didx, cx = disc_index()
    fine_keys = sorted(int(p.stem) for p in (cache_root / fine).glob("*.disc"))
    fov_names = [f"fov{f}-ent-y{yaw}" if f != 77 else ent for f in PARAMS["fovCandidates"]]
    prev = None
    for k, px in enumerate(MR.all_frames(video, W, H)):
        if bg is None:
            bg, bgl = px, luma(px)
        L = label(k, f40)
        rec = {"k": k, "label": r3(L)}
        if prev is not None:
            ds = diff_sum(px, prev, ROI_IDX)
            rec["frameDelta"] = sum(ds.values())
        prev = px
        if not (rngs["series"][0] <= L <= rngs["series"][1]):
            rows.append(rec)
            continue
        lk = key12(L)
        body = load_body(cache_root, ent, lk)
        m, _ = metrics(px, bg, body)
        rec.update(m)
        if 34 <= L <= 46:
            didx_g = disc_green_index()
            g = t = 0
            for i in didx_g:
                o = i * 3
                d = abs(px[o] - bg[o]) + abs(px[o + 1] - bg[o + 1]) + abs(px[o + 2] - bg[o + 2])
                if d > PARAMS["diffThreshold"]:
                    g += px[o + 1]
                    t += px[o] + px[o + 1] + px[o + 2]
            rec["discGreenShare"] = r3(g / t) if t else None
        lum = None
        if rngs["early"][0] <= L <= rngs["early"][1] or rngs["late"][0] <= L <= rngs["late"][1]:
            lum = luma(px)
            reg = region(lum, bgl, didx)
            cand = [(ncc(reg, load_disc(cache_root, fine, q)), q) for q in fine_keys if abs(q / 12 - L) <= PARAMS["nccSearch"]]
            if cand:
                top = max(c[0] for c in cand)
                ties = sorted(q for v, q in cand if v >= top - PARAMS["nccTieEps"])
                span = (ties[-1] - ties[0]) / 12
                q = statistics.median(ties)
                rec["entClock"] = {"ncc": r3(top), "tau": r3(q / 12), "lead": r3(q / 12 - L), "tieSpan": r3(span),
                                   "resolved": span <= PARAMS["nccTieMaxSpan"]}
        if rngs["fov"][0] <= L <= rngs["fov"][1]:
            lum = lum or luma(px)
            reg = region(lum, bgl, didx)
            rec["discRadius"] = r3(radius_moment(reg, didx, cx))
            rec["discRadiusBin"] = r3(radius_moment(reg, didx, cx, PARAMS["radiusBinaryThreshold"]))
            rec["fovNcc"] = {str(f): r3(ncc(reg, load_disc(cache_root, n, lk))) for f, n in zip(PARAMS["fovCandidates"], fov_names)}
        if 45 <= L <= 75 and abs(L - round(L)) < 1e-6 and int(round(L)) % 5 == 0:
            lum = lum or luma(px)
            full = region(lum, bgl, ROI_IDX)
            rec["yawNcc"] = {}
            for y in (0, 90, -90):
                f = render_frames_cached(cache_root, y, lk)
                if f is not None:
                    rec["yawNcc"][str(y)] = r3(ncc(full, f))
        rows.append(rec)
    return run["name"], rows


_YAW_CACHE = {}


def render_frames_cached(cache_root, yaw, lk):
    p = cache_root / f"yawfull-y{yaw}" / f"{lk}.lum"
    if not p.exists():
        return None
    a = array("f")
    a.frombytes(zlib.decompress(p.read_bytes()))
    return a


def _yawfull_job(args):
    d, keys, cache = args
    _, frames = render_frames(d)
    bgl = luma(CR.raw(Path(d) / "rune_crystal" / "frames" / "background.png", W, H, yuv=True))
    for k in keys:
        reg = region(luma(preview_png(d, frames[k])), bgl, ROI_IDX)
        (cache / f"{k}.lum").write_bytes(zlib.compress(reg.tobytes()))
    return len(keys)


# ---------- gate 复现 ----------

def gate_frame(f40, tick):
    """compare-real：-ss (F40/30 − 2) + T/20 + 0.001 → 第一个 pts ≥ seek 的帧。"""
    seek = (f40 / 30 - 2) + tick / 20 + 0.001
    return MR.frame_at(seek)


def reproduce(manifest, f40s, renders):
    items = []
    for run in manifest["runs"]:
        path = run["f77cmp"]
        doc = json.loads(Path(path).read_text())
        f40 = f40s[run["name"]]
        assert abs(doc["offsetSeconds"] - (f40 / 30 - 2)) < 1e-6, (run["name"], doc["offsetSeconds"], f40)
        roi = doc["roi"]
        idx = roi_index(roi)
        bg = CR.raw(run["video"], W, H, doc["realBackgroundSeconds"])
        pdir = Path(renders) / f"all-y{run['yaw']}"
        pbg = CR.raw(pdir / "rune_crystal" / "frames" / "background.png", W, H, yuv=True)
        _, frames = render_frames(pdir)
        for r in doc["rows"]:
            t = r["tick"]
            px = CR.raw(run["video"], W, H, doc["offsetSeconds"] + t / 20 + 0.001)
            pp = preview_png(pdir, frames[key12(t)])
            rm, pm = CR.diff_mask(px, bg, 45), CR.diff_mask(pp, pbg, 45)
            got = {
                "roi.real": sum(rm[i] for i in idx), "roi.preview": sum(pm[i] for i in idx),
                "bright.real": sum(1 for i in idx if px[i * 3] + px[i * 3 + 1] + px[i * 3 + 2] > 180),
                "bright.preview": sum(1 for i in idx if pp[i * 3] + pp[i * 3 + 1] + pp[i * 3 + 2] > 180),
            }
            v = r["variants"]["after"]
            want = {"roi.real": v["roi"]["realPixels"], "roi.preview": v["roi"]["previewPixels"],
                    "bright.real": v["brightArea"]["realPixels"], "bright.preview": v["brightArea"]["previewPixels"]}
            seq = gate_frame(f40, t)
            for key in want:
                items.append({"run": run["name"], "tick": t, "metric": key, "want": want[key], "got": got[key],
                              "ok": want[key] == got[key], "gateFrame": seq, "nominalFrame": f40 + round((t - 40) * 1.5)})
    return items


def frame_identity(manifest, f40s):
    """gate 的 seek（offset + 40/20 + 0.001）解码出的帧与顺序解码第几帧逐字节相同。"""
    out = []
    for run in manifest["runs"]:
        f40 = f40s[run["name"]]
        seekpx = CR.raw(run["video"], W, H, (f40 / 30 - 2) + 40 / 20 + 0.001)
        h = hashlib.md5(seekpx).hexdigest()
        seq = {}
        for k, px in enumerate(MR.all_frames(run["video"], W, H)):
            if f40 - 1 <= k <= f40 + 2:
                seq[k] = hashlib.md5(px).hexdigest()
            if k > f40 + 2:
                break
        match = [k for k, v in seq.items() if v == h]
        out.append({"run": run["name"], "F40": f40, "seekMd5": h, "sequentialMd5": seq, "seekEqualsSequentialFrame": match,
                    "ok": match == [f40 + 1]})
    return out


# ---------- 元数据 ----------

def jdata(path):
    return json.loads(Path(path).read_text())["data"]["data"]


def read_options(path):
    if not path or not Path(path).exists():
        return None
    kv = {}
    for line in Path(path).read_text().splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            kv[k] = v
    st = Path(path).stat()
    keep = ["fov", "fovEffectScale", "gamma", "particles", "bobView", "graphicsMode", "renderDistance", "maxFps", "enableVsync", "guiScale"]
    return {"path": str(path), "mtimeEpoch": int(st.st_mtime), "values": {k: kv.get(k) for k in keep}}


def meta(manifest):
    cam = manifest["camera"]
    eye, tgt = cam["eye"], cam["target"]
    dx, dy, dz = (tgt[i] - eye[i] for i in range(3))
    want_pitch = math.degrees(math.atan2(-dy, math.hypot(dx, dz)))
    want_yaw = math.degrees(math.atan2(-dx, dz))  # MC：yaw 0 = +Z，90 = −X
    log = Path(manifest["serverLog"]).read_text().splitlines()
    plays = [l for l in log if "开始播放" in l]
    mode = [l for l in log if "game mode to" in l]
    tset = [l for l in log if "Set the time to" in l]
    runs, checks = [], []
    positions = set()
    for r in manifest["runs"]:
        pos, start, stop = jdata(r["pos"]), jdata(r["start"]), jdata(r["stop"])
        probe = MR.probe_video(r["video"])
        eye_rel = [r3(pos["x"] - manifest["anchorWorld"][0]), r3(pos["y"] + manifest["eyeHeight"] - manifest["anchorWorld"][1]), r3(pos["z"] - manifest["anchorWorld"][2])]
        positions.add((pos["x"], pos["y"], pos["z"], pos["yaw"], pos["pitch"]))
        yaw_err = (pos["yaw"] - want_yaw + 180) % 360 - 180
        info = {
            "name": r["name"], "video": r["video"], "sha256": sha256(r["video"]), "probe": probe,
            "position": {k: pos[k] for k in ("x", "y", "z", "yaw", "pitch", "onGround")}, "eyeRelative": eye_rel,
            "recorder": {k: stop.get(k) for k in ("width", "height", "fps", "captured", "encoded", "duplicate", "dropped", "rendererFps", "capturedFps", "captureBackend", "upscaled")},
            "play": Path(r["play"]).read_text().strip(), "yawGiven": r["yaw"], "yawSource": "父调度给定（sfx playat … <yaw>），服务端日志未记录",
            "holdout": r["holdout"],
        }
        ok = (probe["size"] == [2560, 1440] and abs(probe["fps"] - 30) < 1e-9 and stop["dropped"] == 0 and not stop.get("upscaled")
              and eye_rel == [r3(v) for v in eye] and abs(pos["pitch"] - want_pitch) < 1e-3 and abs(yaw_err) < 1e-3)
        info["ok"] = ok
        runs.append(info)
    checks.append({"id": "positions-identical", "ok": len(positions) == 1, "detail": sorted(positions)})
    checks.append({"id": "camera-matches-preview", "ok": all(r["ok"] for r in runs),
                   "detail": {"wantPitch": r3(want_pitch), "wantYaw": r3(want_yaw), "eye": eye}})
    spectator = any("Spectator" in l for l in mode)
    checks.append({"id": "spectator-mode", "ok": spectator, "detail": mode})
    checks.append({"id": "time-night-18000", "ok": any("18000" in l for l in tset), "detail": tset})
    checks.append({"id": "plays-logged", "ok": len(plays) >= len(manifest["runs"]), "detail": plays})
    opts = read_options(manifest.get("clientOptions"))
    fov_opt = float(opts["values"]["fov"]) if opts and opts["values"].get("fov") is not None else 0.0
    eff = float(opts["values"]["fovEffectScale"]) if opts and opts["values"].get("fovEffectScale") is not None else 1.0
    base = 70 + 40 * fov_opt
    mod = (1.1 if spectator else 1.0) * (1.0 + 1.0) / 2
    mod = 1 + eff * (mod - 1)
    fov = {
        "optionsFov": fov_opt, "baseDegrees": base, "fovEffectScale": eff, "flying": spectator,
        "speedRatioAssumed": 1.0, "modifier": r3(mod), "fovY": r3(base * mod),
        "chain": [
            "options.txt fov:0.0 → OptionInstance 值 70 + 40×0.0 = 70°（父给定，亦见 clientOptions）",
            "paper.log：Set <player>'s game mode to Spectator Mode → 旁观者 abilities.flying = true",
            "AbstractClientPlayer.getFieldOfViewModifier：flying ×1.1f；×(移速属性/行走速度 + 1)/2（旁观静止、未疾跑时 = 1）；Mth.lerp(fovEffectScale, 1, f)",
            "GameRenderer.tickFov：fovModifier += (目标 − 当前)×0.5 每 tick，录制前已静止数秒，收敛到 1.1",
            "GameRenderer.getFov：fov = options.fov × lerp(partialTick, oldFovModifier, fovModifier) → 77°（垂直）",
        ],
        "evidence": "evidence/javap-*.txt（本机 1.21.11 Mojang 映射合并 jar，javap -c）",
    }
    if opts:
        import time
        opts["mtimeLocal"] = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(opts["mtimeEpoch"]))
        opts["playLogTimes"] = [l[1:9] for l in plays]
        opts["note"] = "options.txt 的修改时间若晚于录制（对照 playLogTimes），只能作旁证；FOV 以父给定设置与日志为准，并由早段几何独立核对"
    return {"runs": runs, "checks": checks, "clientOptions": opts, "fovDerivation": fov}


# ---------- 汇总 ----------

def interp_metric(prev, t, key):
    """预览指标在 1/3 tick 网格上线性插值到任意 t（只用于标签恰在网格上时的等值检查与相位敏感性）。"""
    k = t * 3
    a, b = math.floor(k), math.ceil(k)
    va, vb = prev.get(key12(a / 3)), prev.get(key12(b / 3))
    if va is None or vb is None or va.get(key) is None or vb.get(key) is None:
        return None
    if a == b:
        return va[key]
    return va[key] + (vb[key] - va[key]) * (k - a)


def desc(xs):
    xs = [x for x in xs if x is not None]
    if not xs:
        return None
    return {"n": len(xs), "mean": r3(statistics.mean(xs)), "sd": r3(statistics.stdev(xs)) if len(xs) > 1 else None,
            "min": r3(min(xs)), "max": r3(max(xs))}


def _init(cam, roi):
    global CAM, ROI_IDX
    CAM = cam
    ROI_IDX = roi_index(roi)


def all_cmd(manifest_path, out):
    global CAM, ROI_IDX
    manifest = json.loads(Path(manifest_path).read_text())
    CAM = manifest["camera"]
    ROI_IDX = roi_index(PARAMS["roi"])
    out.mkdir(parents=True, exist_ok=True)
    renders = Path(manifest["renders"])
    # 预览侧指标只取决于渲染与 PARAMS，开发段与全量共用（按参数摘要分目录）
    cache = out.parent / ("cache-" + hashlib.sha256(json.dumps(PARAMS, sort_keys=True).encode()).hexdigest()[:12])
    cache.mkdir(exist_ok=True)
    pj = json.dumps({"params": PARAMS, "manifest": manifest}, ensure_ascii=False, indent=2, sort_keys=True)
    (out / "params.json").write_text(pj + "\n")
    (out / "params.sha256").write_text(hashlib.sha256(pj.encode()).hexdigest() + "\n")
    log = lambda *a: print(*a, file=sys.stderr, flush=True)

    log("== meta")
    md = meta(manifest)
    (out / "meta.json").write_text(json.dumps(md, ensure_ascii=False, indent=2) + "\n")

    log("== clock")
    with ProcessPoolExecutor(min(12, os.cpu_count() or 4), initializer=_init, initargs=(CAM, PARAMS["roi"])) as pool:
        lumas = dict(zip([r["name"] for r in manifest["runs"]], pool.map(frame_luma_series, [r["video"] for r in manifest["runs"]])))
    clock = {}
    for r in manifest["runs"]:
        ev = detect_events(lumas[r["name"]], None)
        clock[r["name"]] = ev
    luma_txt = {}
    for line in Path(manifest["lumaTxt"]).read_text().splitlines():
        if ":" in line:
            name, rest = line.split(":", 1)
            vals = {int(a): float(b) for a, b in (p.split("=") for p in rest.split())}
            ks = sorted(vals)
            luma_txt[name.strip().replace(".mp4", "")] = max(ks[1:], key=lambda k: vals[k] - vals[k - 1])
    for n, ev in clock.items():
        ev["lumaTxtF40"] = luma_txt.get(n)
        ev["agreesWithLumaTxt"] = luma_txt.get(n) == ev["F40"]
    f40s = {n: ev["F40"] for n, ev in clock.items()}
    (out / "clock.json").write_text(json.dumps({"events": clock, "lumaSeries": {n: [r3(v) for v in s] for n, s in lumas.items()}}, indent=1) + "\n")
    if not all(ev["agreesWithLumaTxt"] for ev in clock.values()):
        sys.exit("t40 首闪帧与 luma.txt 不一致，停止")

    log("== repro")
    items = reproduce(manifest, f40s, renders)
    ident = frame_identity(manifest, f40s)
    (out / "reproduction.json").write_text(json.dumps({"items": items, "ok": sum(i["ok"] for i in items), "total": len(items),
                                                       "frameIdentity": ident}, indent=1) + "\n")
    if not all(x["ok"] for x in ident):
        sys.exit("gate seek 帧身份与预期（顺序第 F40+1 帧）不符，停止（见 reproduction.json）")
    if not all(i["ok"] for i in items):
        sys.exit(f"gate 复现失败 {sum(not i['ok'] for i in items)}/{len(items)} 项，停止（见 reproduction.json）")

    log("== preview")
    yaws = sorted({r["yaw"] for r in manifest["runs"]})
    third = [k for k in range(0, 106 * 12 + 1, 4)]
    prev = {}
    with ProcessPoolExecutor(min(12, os.cpu_count() or 4), initializer=_init, initargs=(CAM, PARAMS["roi"])) as pool:
        for y in yaws:
            for layer in ("ent", "all", "par"):
                name = f"{layer}-y{y}"
                keys = sorted(render_frames(renders / name)[1])
                prev[name] = process_preview(name, renders / name, layer, keys, cache, pool, None if layer == "ent" else f"ent-y{y}")
            name = f"fine-ent-y{y}"
            prev[name] = process_preview(name, renders / name, "fine", sorted(render_frames(renders / name)[1]), cache, pool)
            for f in PARAMS["fovCandidates"]:
                if f == 77:
                    continue
                for layer in ("ent", "all"):
                    name = f"fov{f}-{layer}-y{y}"
                    if (renders / name).exists():
                        prev[name] = process_preview(name, renders / name, "fov", sorted(render_frames(renders / name)[1]), cache, pool)
            yc = cache / f"yawfull-y{y}"
            if not yc.exists():
                yc.mkdir()
                keys = [key12(t) for t in range(45, 76, 5)]
                list(pool.map(_yawfull_job, [(str(renders / f"ent-y{y}"), [k], yc) for k in keys]))
        for s in range(1, 6):
            name = f"seed{s}-y0"
            if (renders / name).exists():
                prev[name] = process_preview(name, renders / name, "all", sorted(render_frames(renders / name)[1]), cache, pool, "ent-y0")

        log("== real")
        rngs = {"series": PARAMS["seriesRange"], "early": PARAMS["earlyWindow"], "late": PARAMS["lateWindow"], "fov": PARAMS["fovWindow"]}
        real = dict(pool.map(_real_job, [(r, f40s[r["name"]], r["yaw"], cache, rngs) for r in manifest["runs"]]))
    (out / "series.json").write_text(json.dumps({"real": real, "preview": {k: {str(t): v for t, v in d.items()} for k, d in prev.items()}}) + "\n")

    log("== summarize")
    summary = summarize(manifest, md, clock, items, real, prev)
    (out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps({"out": str(out), "reproduced": f"{sum(i['ok'] for i in items)}/{len(items)}"}, ensure_ascii=False))


def summarize(manifest, md, clock, items, real, prev):
    runs = manifest["runs"]
    groups = {"dev": [r for r in runs if not r["holdout"]], "holdout": [r for r in runs if r["holdout"]]}
    S = {"params": PARAMS, "meta": {"checks": md["checks"], "fov": md["fovDerivation"]}, "groups": {g: [r["name"] for r in rs] for g, rs in groups.items()}}

    # 帧约定
    conv = []
    for r in runs:
        f40 = clock[r["name"]]["F40"]
        conv.append({"run": r["name"], "F40": f40, "offsetSeconds": r3(f40 / 30 - 2),
                     "gateFrameForT40": gate_frame(f40, 40), "shiftFrames": gate_frame(f40, 40) - f40})
    S["frameConvention"] = conv

    # 重复帧（帧间零变化）与事件
    ev = {}
    for r in runs:
        rows = real[r["name"]]
        deltas = [(x["k"], x.get("frameDelta")) for x in rows if x.get("frameDelta") is not None]
        active = [d for k, d in deltas if -2 <= label(k, clock[r["name"]]["F40"]) <= 100]
        zero = [k for k, d in deltas if d == 0 and -2 <= label(k, clock[r["name"]]["F40"]) <= 100]
        first = next((x["k"] for x in rows if (x.get("diff") or 0) >= 20), None)
        ev[r["name"]] = {"F40": clock[r["name"]]["F40"], "firstVisibleFrame(diff≥20)": first,
                         "F40−first": None if first is None else clock[r["name"]]["F40"] - first,
                         "zeroDeltaFramesInEffect": zero, "minActiveDelta": min(active) if active else None,
                         "recorderDuplicate": None}
    for info in md["runs"]:
        ev[info["name"]]["recorderDuplicate"] = info["recorder"]["duplicate"]
    for r in runs:
        gs = [(x["k"], x["discGreenShare"]) for x in real[r["name"]] if x.get("discGreenShare") is not None]
        jumps = sorted(((b[1] - a[1], b[0]) for a, b in zip(gs, gs[1:]) if b[0] == a[0] + 1), reverse=True)
        fm = jumps[0][1] if jumps else None
        ev[r["name"]]["modelSwitchFrame"] = fm
        ev[r["name"]]["modelSwitchJump"] = r3(jumps[0][0]) if jumps else None
        ev[r["name"]]["modelSwitchSecondJump"] = r3(jumps[1][0]) if len(jumps) > 1 else None
        ev[r["name"]]["modelMinusFlash"] = None if fm is None else fm - ev[r["name"]]["F40"]
    S["events"] = ev

    # 朝向核对
    yawchk = {}
    for r in runs:
        acc = {}
        for x in real[r["name"]]:
            for y, v in (x.get("yawNcc") or {}).items():
                acc.setdefault(y, []).append(v)
        means = {y: r3(statistics.mean(v)) for y, v in acc.items()}
        yawchk[r["name"]] = {"given": r["yaw"], "nccMean": means, "best": int(max(means, key=means.get)) if means else None}
        yawchk[r["name"]]["agrees"] = yawchk[r["name"]]["best"] == r["yaw"]
    S["yawCheck"] = yawchk

    # FOV：早段静止期，法阵区 NCC 峰值（对仅实体模板）+ 半径 ∝ 1/tan(fov/2) 的同标签反推。
    # 半径分别对“仅实体”与“全部层”（含 dust 遮挡，与实拍同构）预览反推；全部层只渲了朝向 0。
    fovres = {}
    for r in runs:
        y = r["yaw"]
        ncc_acc = {str(f): [] for f in PARAMS["fovCandidates"]}
        est, inv = {}, {}
        for x in real[r["name"]]:
            if "fovNcc" not in x:
                continue
            for f, v in x["fovNcc"].items():
                ncc_acc[f].append(v)
            lk = key12(x["label"])
            for layer in ("ent", "all"):
                names = {f: (f"fov{f}-{layer}-y{y}" if f != 77 else f"{layer}-y{y}") for f in PARAMS["fovCandidates"]}
                if not all(n in prev for n in names.values()):
                    continue
                for key in ("discRadius", "discRadiusBin"):
                    pts = [(f, prev[n].get(lk, {}).get(key)) for f, n in names.items()]
                    pts = [(f, v) for f, v in pts if v]
                    tag = f"{layer}.{key}"
                    for f, v in pts:
                        inv.setdefault(tag, {}).setdefault(f, []).append(v * math.tan(math.radians(f) / 2))
                    rr = x.get(key)
                    if rr and len(pts) >= 2:
                        # 在候选 FOV 之间按半径线性内插（不假设严格 1/tan 比例）
                        pts.sort()
                        fh = None
                        for (f1, v1), (f2, v2) in zip(pts, pts[1:]):
                            if (v1 - rr) * (v2 - rr) <= 0 and v1 != v2:
                                fh = f1 + (f2 - f1) * (v1 - rr) / (v1 - v2)
                                break
                        est.setdefault(tag, []).append(fh if fh is not None else (pts[0][0] - 99 if rr > pts[0][1] else pts[-1][0] + 99))
        nm = {f: statistics.mean(v) if v else -1 for f, v in ncc_acc.items()}
        fovres[r["name"]] = {"nccMean": {f: r3(v) for f, v in nm.items()}, "nccBest": max(nm, key=nm.get),
                             "radiusFov": {k: (desc([e for e in v if 40 < e < 120]) or {}) | {"outOfRange": sum(not 40 < e < 120 for e in v)} for k, v in est.items()},
                             "radiusTimesTan": {k: {str(f): r3(statistics.mean(v)) for f, v in d.items()} for k, d in inv.items()}}
    S["fov"] = fovres

    # 本体时钟
    ec = {}
    for r in runs:
        res = {}
        for wname, (a, b) in (("early", PARAMS["earlyWindow"]), ("late", PARAMS["lateWindow"])):
            pts = [x["entClock"] for x in real[r["name"]] if "entClock" in x and a <= x["label"] <= b and x["entClock"]["ncc"] >= PARAMS["nccMin"] and x["entClock"]["resolved"]]
            leads = [p["lead"] for p in pts]
            res[wname] = {"n": len(leads), "median": r3(statistics.median(leads)) if leads else None,
                          "min": min(leads) if leads else None, "max": max(leads) if leads else None,
                          "perFrame": [(x["label"], x["entClock"]["lead"], x["entClock"]["ncc"], x["entClock"]["tieSpan"]) for x in real[r["name"]] if "entClock" in x and a <= x["label"] <= b]}
        ec[r["name"]] = res
    S["entityClock"] = ec

    # 固定时刻对照
    table = {}
    for T in PARAMS["compareTicks"]:
        lk = key12(T)
        row = {}
        for r in runs:
            f40 = clock[r["name"]]["F40"]
            byk = {x["k"]: x for x in real[r["name"]]}
            nominal = byk.get(f40 + round((T - 40) * 1.5))
            gate = byk.get(gate_frame(f40, T))
            y = r["yaw"]
            pa, pe, pp = prev[f"all-y{y}"].get(lk), prev[f"ent-y{y}"].get(lk), prev[f"par-y{y}"].get(lk)
            row[r["name"]] = {"yaw": y, "holdout": r["holdout"],
                              "real": {k: nominal.get(k) for k in ("diff", "bright", "glow", "brightBody", "glowBody", "glowOutBlobs", "glowOutBlobMedian", "diffOutBlobs", "brightLuma")} if nominal else None,
                              "realGateFrame": {k: gate.get(k) for k in ("diff", "bright", "glow")} if gate else None,
                              "previewAll": pa and {k: pa.get(k) for k in ("diff", "bright", "glow", "brightLuma")},
                              "previewEnt": pe and {k: pe.get(k) for k in ("diff", "bright", "glow")},
                              "previewPar": pp and {k: pp.get(k) for k in ("diff", "bright", "glow")}}
        seeds = [prev[n].get(lk) for n in ["all-y0"] + [f"seed{s}-y0" for s in range(1, 6)] if n in prev]
        seeds = [s for s in seeds if s]
        table[str(T)] = {"runs": row, "previewSeedsY0": {k: desc([s.get(k) for s in seeds]) for k in ("diff", "bright", "glow")}}
    S["fixedTime"] = table

    # 本体/粒子分解：同一标签的仅实体预览掩码（膨胀）把亮区分成“本体内”与“本体外”，实拍与预览用同一分区
    decomp = {}
    for T in PARAMS["compareTicks"]:
        lk = key12(T)
        out = {}
        for gname, rs in groups.items():
            acc = {k: [] for k in ("rBody", "rOut", "pBody", "pOut", "rBlobs", "pBlobs", "rBlobMedian", "pBlobMedian", "pParOnly", "pEntOnly")}
            for r in rs:
                x = table[str(T)]["runs"][r["name"]]["real"]
                if x is None:
                    continue
                y = r["yaw"]
                p = prev[f"all-y{y}"][lk]
                acc["rBody"].append(x["glowBody"])
                acc["rOut"].append(x["glow"] - x["glowBody"])
                acc["rBlobs"].append(x["glowOutBlobs"])
                acc["pBody"].append(p["glowBody"])
                acc["pOut"].append(p["glow"] - p["glowBody"])
                acc["pBlobs"].append(p["glowOutBlobs"])
                acc["rBlobMedian"].append(x["glowOutBlobMedian"])
                acc["pBlobMedian"].append(p["glowOutBlobMedian"])
                acc["pParOnly"].append(prev[f"par-y{y}"][lk]["glow"])
                acc["pEntOnly"].append(prev[f"ent-y{y}"][lk]["glow"])
            d = {k: desc(v) for k, v in acc.items()}
            mean = lambda k: statistics.mean(acc[k]) if acc[k] else None
            if acc["rBody"]:
                d["deltaBody"] = r3(mean("pBody") - mean("rBody"))
                d["deltaOut"] = r3(mean("pOut") - mean("rOut"))
                d["ratioBody"] = r3(mean("pBody") / mean("rBody")) if mean("rBody") else None
                d["ratioOut"] = r3(mean("pOut") / mean("rOut")) if mean("rOut") else None
                d["ratioTotal"] = r3((mean("pBody") + mean("pOut")) / (mean("rBody") + mean("rOut")))
            out[gname] = d
        seeds = [prev[n][lk] for n in ["all-y0"] + [f"seed{s}-y0" for s in range(1, 6)] if n in prev and lk in prev[n]]
        out["previewSeedsY0"] = {"glowBody": desc([s["glowBody"] for s in seeds]), "glowOut": desc([s["glow"] - s["glowBody"] for s in seeds]),
                                 "glowOutBlobs": desc([s["glowOutBlobs"] for s in seeds]),
                                 "glowOutBlobMedian": desc([s["glowOutBlobMedian"] for s in seeds])}
        decomp[str(T)] = out
    S["decompositionReal"] = decomp

    # 本体按“早段本体时钟”冻结的超前量对齐（不用晚段拟合），检验晚段本体面积；粒子仍按首闪时钟（名义标签）
    aligned = {}
    for T in PARAMS["compareTicks"]:
        out = {}
        for r in runs:
            lead = ec[r["name"]]["early"]["median"]
            x = table[str(T)]["runs"][r["name"]]["real"]
            pa = prev[f"all-y{r['yaw']}"]
            if x is None or lead is None:
                continue
            pb = interp_metric(pa, T + lead, "glowBody")
            pb_late = interp_metric(pa, T + ec[r["name"]]["late"]["median"], "glowBody") if ec[r["name"]]["late"]["median"] is not None else None
            out[r["name"]] = {"earlyLead": lead, "realBody": x["glowBody"], "previewBodyNominal": pa[key12(T)]["glowBody"],
                              "previewBodyAtEarlyLead": r3(pb), "ratioNominal": r3(pa[key12(T)]["glowBody"] / x["glowBody"]) if x["glowBody"] else None,
                              "ratioEarlyLead": r3(pb / x["glowBody"]) if pb and x["glowBody"] else None,
                              "ratioLateLead(诊断，含循环)": r3(pb_late / x["glowBody"]) if pb_late and x["glowBody"] else None}
        aligned[str(T)] = out
    S["bodyEntityClock"] = aligned

    # 时间敏感度：预览（朝向 0，6 个种子均值）亮区对时间的对数斜率，用中心差分 ±1/3 tick
    slopes = {}
    names = [n for n in ["all-y0"] + [f"seed{s}-y0" for s in range(1, 6)] if n in prev]
    for T in PARAMS["compareTicks"]:
        vals = []
        for n in names:
            a, b = prev[n].get(key12(T - 1 / 3)), prev[n].get(key12(T + 1 / 3))
            if a and b and a["bright"] > 0 and b["bright"] > 0:
                vals.append((math.log(b["bright"]) - math.log(a["bright"])) / (2 / 3))
        slopes[str(T)] = {"dlnBright_dTick": r3(statistics.mean(vals)) if vals else None,
                          "ratioPerTick": r3(math.exp(-statistics.mean(vals))) if vals else None}
    S["timeSensitivity"] = slopes

    # 每段的亮区比（预览/实拍）：名义（首闪第一帧 = t40）与 gate 约定（晚一帧）
    ratios = {}
    for T in PARAMS["compareTicks"]:
        row = {}
        for r in runs:
            v = table[str(T)]["runs"][r["name"]]
            if not v["real"] or not v["realGateFrame"]:
                continue
            pb = v["previewAll"]["bright"]
            row[r["name"]] = {"nominal": r3(pb / v["real"]["bright"]), "gateConvention": r3(pb / v["realGateFrame"]["bright"]),
                              "glowNominal": r3(v["previewAll"]["glow"] / v["real"]["glow"]),
                              "blobMedianReal": v["real"]["glowOutBlobMedian"]}
        ratios[str(T)] = row
    S["brightRatios"] = ratios

    # 种子池：预览朝向 0 的 6 个种子（含默认序列）对实拍。gate 只用默认序列（seed 0）。
    pool = {}
    seednames = [n for n in ["all-y0"] + [f"seed{s}-y0" for s in range(1, 6)] if n in prev]
    for T in PARAMS["compareTicks"]:
        lk = key12(T)
        ps = [prev[n][lk] for n in seednames if lk in prev[n]]
        row = {"seeds": len(ps), "seed0OverPoolBright": r3(prev["all-y0"][lk]["bright"] / statistics.mean(p["bright"] for p in ps)) if ps else None}
        for label_, sel in (("yaw0", [r for r in runs if r["yaw"] == 0]), ("allRuns", runs)):
            rb = [table[str(T)]["runs"][r["name"]]["real"] for r in sel]
            rg = [table[str(T)]["runs"][r["name"]]["realGateFrame"] for r in sel]
            if not ps or not all(rb) or len(rb) < 2:
                continue
            row[label_] = {
                "n": len(rb),
                "bright": MR.ratio_ci([p["bright"] for p in ps], [x["bright"] for x in rb], 2000, 1),
                "brightGateConvention": MR.ratio_ci([p["bright"] for p in ps], [x["bright"] for x in rg], 2000, 1),
                "glowBody": MR.ratio_ci([p["glowBody"] for p in ps], [x["glowBody"] for x in rb], 2000, 1),
                "glowOut": MR.ratio_ci([p["glow"] - p["glowBody"] for p in ps], [x["glow"] - x["glowBody"] for x in rb], 2000, 1),
                "deltaBody": r3(statistics.mean(p["glowBody"] for p in ps) - statistics.mean(x["glowBody"] for x in rb)),
                "deltaOut": r3(statistics.mean(p["glow"] - p["glowBody"] for p in ps) - statistics.mean(x["glow"] - x["glowBody"] for x in rb)),
            }
        sl = slopes[str(T)]["dlnBright_dTick"]
        row["firstFrameBiasFactor"] = r3(math.exp(-sl * PARAMS["firstFrameBias"])) if sl is not None else None
        row["gateFrameFactor"] = r3(math.exp(-sl * 2 / 3)) if sl is not None else None
        pool[str(T)] = row
    S["seedPool"] = pool

    # 以 t40 换模型（实体离散事件）的帧标定，与以首闪（粒子）标定并列
    evc = {}
    for T in PARAMS["compareTicks"]:
        row = {}
        for r in runs:
            fm = ev[r["name"]].get("modelSwitchFrame")
            if fm is None:
                continue
            byk = {x["k"]: x for x in real[r["name"]]}
            x = byk.get(fm + round((T - 40) * 1.5))
            if x and x.get("bright"):
                row[r["name"]] = {"frame": x["k"], "label(按首闪)": x["label"], "bright": x["bright"],
                                  "ratioSeed0": r3(prev[f"all-y{r['yaw']}"][key12(T)]["bright"] / x["bright"])}
        evc[str(T)] = row
    S["entityEventCalibrated"] = evc
    return S


def holdout_cmd(summary_path, out_path):
    """按 predictions-holdout.json 中事先写下的判据逐条检查留出段（判据阈值与该文件文字一致）。"""
    S = json.loads(Path(summary_path).read_text())
    hold = S["groups"]["holdout"]
    res = []

    def add(pid, ok, detail):
        res.append({"id": pid, "ok": bool(ok), "detail": detail})

    f = {n: S["fov"][n] for n in hold}
    # 预测冻结时的半径口径是“仅实体模板、亮度加权”，这里仍用它判定；全部层口径一并列出
    add("P1-fov", all(v["nccBest"] == "77" and 76 <= (v["radiusFov"]["ent.discRadius"].get("mean") or 0) <= 80 for v in f.values()),
        {n: {"nccBest": v["nccBest"], "radiusFov": {k: d.get("mean") for k, d in v["radiusFov"].items()}} for n, v in f.items()})
    conv = {c["run"]: c for c in S["frameConvention"] if c["run"] in hold}
    add("P2-frame-convention", all(c["shiftFrames"] == 1 for c in conv.values()), conv)
    body = {T: v["holdout"].get("ratioBody") for T, v in S["decompositionReal"].items() if int(T) <= 90}
    add("P3-body-ratio", all(x is not None and 0.95 <= x <= 1.06 for x in body.values()), body)
    pe = {}
    for T in ("62", "80", "90"):
        h = S["decompositionReal"][T]["holdout"]
        pe[T] = {"ratioOut": h["ratioOut"], "blobRatio": r3(h["pBlobs"]["mean"] / h["rBlobs"]["mean"])}
    add("P4-particle-excess", all(v["ratioOut"] > 1.15 and 0.8 <= v["blobRatio"] <= 1.35 for v in pe.values()), pe)
    t94 = {n: S["brightRatios"]["94"][n] for n in hold}
    add("P5-t94-nominal", all(0.67 <= v["nominal"] <= 1.5 and v["gateConvention"] > v["nominal"] for v in t94.values()), t94)
    ck = {n: {w: S["entityClock"][n][w]["median"] for w in ("early", "late")} for n in hold}
    add("P6-entity-clock", all(-1.2 <= v["early"] <= 0.8 and -1.2 <= v["late"] <= 0.8 and abs(v["early"] - v["late"]) <= 0.7 for v in ck.values()), ck)
    doc = {"summary": str(summary_path), "holdout": hold, "results": res, "passed": sum(r["ok"] for r in res), "total": len(res)}
    Path(out_path).write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps({r["id"]: r["ok"] for r in res}, ensure_ascii=False))


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "all":
        return all_cmd(sys.argv[2], Path(sys.argv[3]))
    if len(sys.argv) == 4 and sys.argv[1] == "holdout":
        return holdout_cmd(sys.argv[2], sys.argv[3])
    sys.exit(__doc__)


if __name__ == "__main__":
    main()
