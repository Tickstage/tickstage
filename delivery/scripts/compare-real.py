#!/usr/bin/env python3
"""把 studio-fx-preview 的关键帧与同机位游戏内实拍逐 tick 对照（只读，仅用标准库 + ffmpeg）。

用法：
  python3 -I compare-real.py --real <实拍.mp4> (--anchor <tick>:<零基帧号> | --offset <tick0 所在秒>) --after <preview/<id>> \
      [--before <旧预览/<id>>] [--before-bg <旧预览背景.png>] [--seeds <dir,dir,...>] \
      --ticks 6,30,45 --out <dir> [--mode night|day] [--real-bg-seconds 0] [--search-frames 2] \
      [--probe 名称:tick:x,y,z:半径] [--width 1280] [--frame-rule nearest|legacy] [--half-frame later|earlier]

取帧口径（--frame-rule，写进 compare.json 的 frameRule）：
- nearest（默认）：先用 ffprobe 读出逐帧 pts 表（解码输出顺序，第 n 项 = 顺序解码第 n 帧，零起），时间零点
  取第一帧的 pts（非零起点的视频也按第一帧计）。tick T 的名义时刻 = offset + T/20（offset、T/20 按十进制
  精确有理数计算），取 pts 与之最近的帧。两帧等距（距离差 ≤ max(1e-4 帧, 一个容器时间基单位)）为半帧
  平局，按 --half-frame 取后一帧（默认，与 crystal-04 的名义帧 F40+⌈1.5(T−40)⌉ 一致）或前一帧。VFR 同样
  按实际 pts 取最近帧；所取帧与名义时刻相差超过半个名义帧间隔时记入 warnings。整段视频只顺序解码一次
  （-fps_mode passthrough，断言帧数与 pts 表一致），量化、拼图、实拍背景都用同一帧号的同一份像素；
  拼图的实拍列直接读 <out>/real_frames/tick_T.png（即量化所用像素的无损存档）。
- 时间基准（二选一）：
  - --anchor T:F（只用于 nearest，正式结果用它）：原始视频顺序解码零基第 F 帧就是可见事件 tick T 的第一帧。
    offset 取 pts 表里的精确值 times[F] − T/20（有理数），tick T 的名义时刻 = times[F] + (T'−T)/20。
    记入 compare.json 的 timeAnchor；offsetSeconds 为由此导出的值（仅供阅读，计算不用这个浮点数）。
  - --offset 秒：十进制 offset（旧小数 offset）。legacy 只能用它；nearest 下用它只作敏感性对照，不作正式结果。
    非整帧的小数 offset 会把半帧平局的 tick 推到某一侧（例：冰灯 0.165 让 t85 落在 132.45 帧而取 132），
    结果依赖舍入，见 docs/particle-validation.md §8.5 / §9。
- legacy：旧口径，原样保留以复现旧结果：`-ss offset + T/20 + 0.001`（ffmpeg 取第一个 pts ≥ seek 的帧）。
  offset 恰为整帧时刻时会越过名义帧、晚一帧（例：30 fps、offset 0.23333333、t94 取到第 149 帧而非 148）。
- 两种口径都另报 ±search-frames 帧（按帧号）内的最佳帧，只作“录制时间差”诊断，判定一律用名义帧。
  每行 realFrame 记录帧号、时刻、与名义时刻之差（tick）、是否半帧平局，以及原分辨率 rgb24 的 md5
  （legacy 下帧号由 md5 在顺序解码表中反查）。
- **背景相减**：实拍背景取同一视频起效前的一帧（--real-bg-seconds，默认 0 s，必须早于 offset），
  预览背景取 `<preview>/frames/background.png`（同机位、无特效）。掩码 = 与背景的逐像素差（R+G+B 绝对差之和）
  > --diff-threshold。白天也能用，不依赖“比夜空亮”的全图阈值。
- **可重复的局部裁切**：评估区（ROI）= 所有对照 tick 中 before/after 预览掩码并集的外接框，四周各扩 3% 画面宽。
  只由预览输出决定，不手写像素框；每个 tick 的指标只在 ROI 内统计。白天另报“地平线以下”分区（云会移动，
  地平线以上的差分混有云的位移）。
- 预览帧先经 yuv420p 往返（与实拍 h264 的 4:2:0 色度下采样一致），再与实拍一起按面积缩放到 --width。
- 指标：掩码面积比（预览/实拍）、IoU、precision、recall、掩码内平均颜色（RGB 与蓝色占比），夜间另报
  旧口径“亮区”（R+G+B > 180）面积比，便于与以前的结果对照。
- --seeds：同一版本、不同 --particle-seed 的预览目录，报告指标的均值与标准差（粒子随机序列带来的离散度），
  并在 seedSpread.perSeed 里逐种子列出（亮区面积比 / 地平线以下面积比等），供汇总分别报告单种子与固定种子池。
- --probe：把世界坐标点按预览报告里的相机投影到画面，取半径（方块）对应的圆形区域，报告该区平均颜色
  （用于“某个物体的颜色/亮度对不对”这类局部判断）。

汇总：`compare-real.py --summarize <OUT> [--compare-subdir compare] [--name summary]` 读取
<OUT>/{rune_crystal,lantern-night,lantern-noon}/<compare-subdir>/compare.json（以及可选的 <OUT>/explanations.json：
判定 id → 说明），写 <OUT>/<name>.json 与 <name>.md。各组取帧口径不一致时拒绝汇总。判定 id、阈值与判定统计量
不变；单种子（默认序列）与固定种子池（默认序列 + 给定种子，按给出顺序全用）在 measured 里分别报告，只报告、不改判定。

输出 <out>/compare.png（每行：实拍 | 修改前 | 修改后；无 --before 时为 实拍 | 修改后）、<out>/masks.png
（同排布的差分掩码）与 <out>/compare.json。
"""
import argparse
import bisect
import hashlib
import json
import math
import statistics
import subprocess
import sys
from fractions import Fraction
from pathlib import Path

TPS = 20
LEGACY_SEEK_EPS = 0.001
TIE_FRAMES = Fraction(1, 10000)
FRAME_RULES = ("nearest", "legacy")
HALF_FRAME = ("later", "earlier")


def ffmpeg(*args, stdin=None):
    r = subprocess.run(["ffmpeg", "-v", "error", "-y", *args], capture_output=True, input=stdin)
    if r.returncode != 0:
        sys.exit(r.stderr.decode(errors="replace"))
    return r.stdout


def raw(src, w, h, seek=None, yuv=False):
    pre = ["-ss", f"{seek:.4f}"] if seek is not None else []
    vf = ("format=yuv420p," if yuv else "") + f"scale={w}:{h}:flags=area"
    return ffmpeg(*pre, "-i", str(src), "-frames:v", "1", "-vf", vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-")


# ---- 取帧：逐帧 pts 表 + 名义帧规则 ----

def probe_timeline(src):
    """视频流逐帧时刻表。times[n] = 顺序解码第 n 帧（零起）的 pts − 第一帧 pts，单位秒（精确有理数）。"""
    r = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
                        "stream=time_base,start_time,r_frame_rate,avg_frame_rate:format=start_time:frame=pts,best_effort_timestamp",
                        "-of", "json", str(src)], capture_output=True)
    if r.returncode != 0:
        sys.exit(f"ffprobe 失败：{src}\n" + r.stderr.decode(errors="replace"))
    d = json.loads(r.stdout)
    st = d["streams"][0]
    tb = Fraction(st["time_base"])
    pts = []
    for f in d.get("frames", []):
        p = f.get("pts", f.get("best_effort_timestamp"))
        if p is None:
            sys.exit(f"{src}：有帧缺少 pts，无法按时刻取帧")
        pts.append(int(p))
    if len(pts) < 2:
        sys.exit(f"{src}：视频帧数不足（{len(pts)}）")
    if any(b <= a for a, b in zip(pts, pts[1:])):
        sys.exit(f"{src}：解码输出顺序的 pts 不严格递增，无法确定帧号")
    times = [(p - pts[0]) * tb for p in pts]
    gaps = [b - a for a, b in zip(times, times[1:])]
    interval = sorted(gaps)[len(gaps) // 2]
    return {
        "times": times,
        "interval": interval,
        "timeBase": tb,
        "summary": {
            "frames": len(pts),
            "timeBase": str(tb),
            "firstPts": pts[0],
            "originSeconds": float(pts[0] * tb),
            "streamStartTime": st.get("start_time"),
            "formatStartTime": d.get("format", {}).get("start_time"),
            "rFrameRate": st.get("r_frame_rate"),
            "avgFrameRate": st.get("avg_frame_rate"),
            "medianIntervalSeconds": float(interval),
            "minIntervalSeconds": float(min(gaps)),
            "maxIntervalSeconds": float(max(gaps)),
            # 容器时间戳量化（一个时间基单位）以内的抖动不算 VFR
            "vfr": any(abs(g - interval) > tb for g in gaps),
        },
    }


def pick_frame(times, target, interval, time_base, tie="later"):
    """pts 最近的帧号。两帧等距（距离差 ≤ max(1e-4 帧, 一个时间基单位)）为半帧平局，按 tie 取后/前一帧。
    返回 (帧号, 是否平局)；名义时刻超出首末帧半个帧间隔以外时退出。"""
    if target < times[0] - interval / 2 or target > times[-1] + interval / 2:
        sys.exit(f"名义时刻 {float(target):.6f} s 超出视频范围 [{float(times[0])}, {float(times[-1])}] s")
    j = bisect.bisect_left(times, target)
    cands = [i for i in (j - 1, j) if 0 <= i < len(times)]
    if len(cands) == 1:
        return cands[0], False
    a, b = cands
    da, db = target - times[a], times[b] - target
    if abs(da - db) <= max(TIE_FRAMES * interval, time_base):
        return (b if tie == "later" else a), True
    return (a if da < db else b), False


def legacy_frame(times, seek):
    """legacy 的 `-ss {seek:.4f}`（起点为 0 的视频）解出的帧：第一个 pts ≥ seek 的帧。仅作说明与测试，legacy 量化仍直接用 ffmpeg。"""
    return min(bisect.bisect_left(times, Fraction(f"{seek:.4f}")), len(times) - 1)


def decode_frames(src, w, h, want, n_expected):
    """顺序解码整段视频（与 raw() 相同的 scale=w:h:flags=area → rgb24），只保留 want 中的帧号。"""
    p = subprocess.Popen(["ffmpeg", "-v", "error", "-i", str(src), "-fps_mode", "passthrough",
                          "-vf", f"scale={w}:{h}:flags=area", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    n, k, got = w * h * 3, 0, {}
    while True:
        b = p.stdout.read(n)
        if len(b) < n:
            break
        if k in want:
            got[k] = b
        k += 1
    err = p.stderr.read()
    p.stdout.close()
    p.stderr.close()
    if p.wait() != 0:
        sys.exit(err.decode(errors="replace"))
    if k != n_expected:
        sys.exit(f"{src}：顺序解码得到 {k} 帧，pts 表为 {n_expected} 帧，帧号不可信")
    return got


def full_res_md5s(src):
    """顺序解码每帧（原分辨率、rgb24）的 md5，下标即帧号。"""
    out = ffmpeg("-i", str(src), "-fps_mode", "passthrough", "-pix_fmt", "rgb24", "-f", "framemd5", "-").decode()
    return [line.rsplit(",", 1)[1].strip() for line in out.splitlines() if line and not line.startswith("#")]


def seek_md5(src, seek):
    """legacy `-ss seek` 解出的那一帧（原分辨率、rgb24）的 md5。"""
    out = ffmpeg("-ss", f"{seek:.4f}", "-i", str(src), "-frames:v", "1", "-pix_fmt", "rgb24", "-f", "md5", "-").decode()
    return out.strip().split("=", 1)[1]


def write_rgb_png(path, px, w, h):
    ffmpeg("-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{w}x{h}", "-i", "-", "-frames:v", "1", str(path), stdin=px)


def md5(b):
    return hashlib.md5(b).hexdigest()


def diff_mask(px, bg, thr):
    n = len(px) // 3
    m = bytearray(n)
    for i in range(n):
        o = i * 3
        if abs(px[o] - bg[o]) + abs(px[o + 1] - bg[o + 1]) + abs(px[o + 2] - bg[o + 2]) > thr:
            m[i] = 1
    return m


def bright_mask(px, thr=180):
    n = len(px) // 3
    return bytearray(1 if px[i * 3] + px[i * 3 + 1] + px[i * 3 + 2] > thr else 0 for i in range(n))


def in_roi(i, w, roi):
    x, y = i % w, i // w
    return roi[0] <= x < roi[2] and roi[1] <= y < roi[3]


def mask_stats(rm, pm, px_r, px_p, w, roi, rows=None):
    inter = union = rn = pn = 0
    cr = [0, 0, 0]
    cp = [0, 0, 0]
    for i in range(len(rm)):
        if not in_roi(i, w, roi):
            continue
        if rows is not None and not (rows[0] <= i // w < rows[1]):
            continue
        a, b = rm[i], pm[i]
        if a:
            rn += 1
            for k in range(3):
                cr[k] += px_r[i * 3 + k]
        if b:
            pn += 1
            for k in range(3):
                cp[k] += px_p[i * 3 + k]
        inter += a and b
        union += a or b

    def mean(c, n):
        return [round(v / n, 1) for v in c] if n else None

    def blue(c):
        return round(c[2] / max(1e-9, sum(c)), 3) if c and sum(c) > 0 else None

    mr, mp = mean(cr, rn), mean(cp, pn)
    return {
        "realPixels": rn,
        "previewPixels": pn,
        "areaRatio": round(pn / rn, 3) if rn else None,
        "iou": round(inter / union, 3) if union else None,
        "precision": round(inter / pn, 3) if pn else None,
        "recall": round(inter / rn, 3) if rn else None,
        "realMeanRGB": mr,
        "previewMeanRGB": mp,
        "realBlueShare": blue(mr),
        "previewBlueShare": blue(mp),
    }


def project(cam, p, w, h):
    eye, tgt, fov = cam["eye"], cam["target"], cam["fovY"]
    f = [tgt[k] - eye[k] for k in range(3)]
    fl = math.sqrt(sum(v * v for v in f))
    f = [v / fl for v in f]
    r = [f[1] * 0 - f[2] * 1, f[2] * 0 - f[0] * 0, f[0] * 1 - f[1] * 0]  # f × up(0,1,0)
    rl = math.sqrt(sum(v * v for v in r))
    r = [v / rl for v in r]
    u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]]
    d = [p[k] - eye[k] for k in range(3)]
    x, y, z = (sum(d[k] * r[k] for k in range(3)), sum(d[k] * u[k] for k in range(3)), sum(d[k] * f[k] for k in range(3)))
    t = math.tan(math.radians(fov) / 2)
    return ((x / (z * t * (w / h)) + 1) / 2 * w, (1 - y / (z * t)) / 2 * h, z, h / 2 / (z * t))


def horizon_row(cam, h):
    eye, tgt, fov = cam["eye"], cam["target"], cam["fovY"]
    dx, dy, dz = (tgt[k] - eye[k] for k in range(3))
    pitch = math.atan2(dy, math.hypot(dx, dz))
    return int(round(h / 2 * (1 - math.tan(-pitch) / math.tan(math.radians(fov) / 2))))


def probe_stats(px, cam, spec, w, h):
    name, tick, pos, rad = spec
    cx, cy, z, ppb = project(cam, pos, w, h)
    rp = rad * ppb
    acc = [0, 0, 0]
    n = 0
    for y in range(max(0, int(cy - rp)), min(h, int(cy + rp) + 1)):
        for x in range(max(0, int(cx - rp)), min(w, int(cx + rp) + 1)):
            if (x - cx) ** 2 + (y - cy) ** 2 <= rp * rp:
                o = (y * w + x) * 3
                for k in range(3):
                    acc[k] += px[o + k]
                n += 1
    m = [round(v / n, 1) for v in acc] if n else None
    return {"center": [round(cx, 1), round(cy, 1)], "radiusPx": round(rp, 1), "meanRGB": m, "blueShare": round(m[2] / max(1e-9, sum(m)), 3) if m else None, "luma": round(0.2126 * m[0] + 0.7152 * m[1] + 0.0722 * m[2], 1) if m else None}


def write_ppm_mask(path, masks, w, h, roi):
    """多张掩码横排：实拍白、预览各自白，ROI 外压暗。"""
    cols = len(masks)
    out = bytearray(w * cols * h * 3)
    for c, m in enumerate(masks):
        for i, v in enumerate(m):
            x, y = i % w, i // w
            inside = roi[0] <= x < roi[2] and roi[1] <= y < roi[3]
            val = 255 if v else (40 if inside else 0)
            o = (y * w * cols + c * w + x) * 3
            out[o:o + 3] = bytes((val, val, val if not v else 255))
    path.write_bytes(f"P6 {w * cols} {h} 255\n".encode() + bytes(out))


def main():
    if len(sys.argv) >= 2 and sys.argv[1] == "--summarize":
        sp = argparse.ArgumentParser(prog="compare-real.py --summarize")
        sp.add_argument("root")
        sp.add_argument("--compare-subdir", default="compare", help="各组 compare.json 所在子目录名")
        sp.add_argument("--name", default="summary", help="输出 <root>/<name>.json 与 <name>.md")
        s = sp.parse_args(sys.argv[2:])
        return summarize(Path(s.root), s.compare_subdir, s.name)
    ap = argparse.ArgumentParser()
    ap.add_argument("--real", required=True)
    tb = ap.add_mutually_exclusive_group(required=True)
    tb.add_argument("--anchor", help="T:F：原始视频零基第 F 帧 = 可见事件 tick T 的第一帧（nearest 的正式时间基准）")
    tb.add_argument("--offset", type=str, help="tick 0 所在秒（相对第一帧；按十进制精确值计算）。legacy 必须用它")
    ap.add_argument("--frame-rule", choices=FRAME_RULES, default="nearest",
                    help="nearest：pts 最近帧（默认）；legacy：旧口径 -ss offset+T/20+0.001，仅用于复现旧结果")
    ap.add_argument("--half-frame", choices=HALF_FRAME, default="later", help="nearest 下半帧平局取后一帧（默认）或前一帧")
    ap.add_argument("--after", required=True, help="修改后的预览目录 <out>/<id>")
    ap.add_argument("--before", help="修改前的预览目录（同机位、同尺寸），可省略")
    ap.add_argument("--before-bg", help="修改前预览的背景帧（旧版本不输出 background.png 时给出）")
    ap.add_argument("--seeds", default="", help="逗号分隔：同版本不同粒子种子的预览目录")
    ap.add_argument("--ticks", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--mode", choices=["night", "day"], default="night")
    ap.add_argument("--real-bg-seconds", type=float, default=0.0)
    ap.add_argument("--search-frames", type=int, default=2)
    ap.add_argument("--diff-threshold", type=int, default=45)
    ap.add_argument("--width", type=int, default=1280)
    ap.add_argument("--probe", action="append", default=[], help="名称:tick:x,y,z:半径（方块）")
    ap.add_argument("--exclude-box", help="x,y,z:半宽,半高（方块）：世界坐标框投影到画面，另报框外（如去掉主体只看粒子）的指标")
    a = ap.parse_args()
    anchor = None
    if a.anchor:
        if a.frame_rule != "nearest":
            sys.exit("--anchor 只用于 --frame-rule nearest；legacy 用 --offset 复现旧结果")
        try:
            anchor = tuple(int(v) for v in a.anchor.split(":"))
            assert len(anchor) == 2 and anchor[1] >= 0
        except (ValueError, AssertionError):
            sys.exit(f"--anchor 格式为 tick:零基帧号，收到 {a.anchor}")
    else:
        offset_q = Fraction(a.offset)
        a.offset = float(a.offset)
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    w = a.width - a.width % 2
    h = (w * 9 // 16) // 2 * 2
    ticks = [int(x) for x in a.ticks.split(",")]
    after = Path(a.after)
    rep = json.loads((after / "report.json").read_text())
    cam = rep["render"]["camera"]
    hz = max(0, min(h, horizon_row(cam, h)))

    def frame(d, t):
        p = Path(d) / "frames" / f"tick_{t}.png"
        if not p.exists():
            sys.exit(f"缺少预览帧 {p}")
        return p

    variants = [("after", after, after / "frames" / "background.png")]
    if a.before:
        bg = Path(a.before_bg) if a.before_bg else Path(a.before) / "frames" / "background.png"
        if not bg.exists():
            sys.exit(f"缺少修改前预览的背景帧 {bg}（旧版本请用越过特效结束的 tick 渲一帧并用 --before-bg 指定）")
        variants.insert(0, ("before", Path(a.before), bg))
    seeds = [Path(s) for s in a.seeds.split(",") if s]

    # 实拍取帧：先定帧号（nearest）或沿用 seek（legacy），量化与拼图都用这里取到的同一份像素
    tl = probe_timeline(a.real)
    times, interval = tl["times"], tl["interval"]
    time_anchor = None
    if anchor:
        at, af = anchor
        if af >= len(times):
            sys.exit(f"--anchor 帧号 {af} 超出视频帧数 {len(times)}")
        offset_q = times[af] - Fraction(at, TPS)
        a.offset = float(offset_q)
        time_anchor = {"tick": at, "frame": af, "frameSeconds": round(float(times[af]), 6),
                       "derivedOffsetSeconds": round(a.offset, 6), "derivedOffsetExact": str(offset_q),
                       "definition": f"原始视频顺序解码零基第 {af} 帧 = tick {at} 可见事件的第一帧；tick T 的名义时刻 = 该帧 pts + (T−{at})/20"}
    if a.real_bg_seconds >= a.offset:
        sys.exit("--real-bg-seconds 必须早于 offset（起效前）")
    seq_md5 = full_res_md5s(a.real)
    if len(seq_md5) != len(times):
        sys.exit(f"{a.real}：framemd5 帧数 {len(seq_md5)} 与 pts 表 {len(times)} 不一致")
    warnings = []

    def frame_info(idx, target, tied):
        res = times[idx] - target
        info = {"index": idx, "seconds": round(float(times[idx]), 6), "targetSeconds": round(float(target), 6),
                "residualTicks": round(float(res * TPS), 4),
                "effectiveTick": round(float((times[idx] - offset_q) * TPS), 4), "halfFrameTie": tied,
                "fullResMd5": seq_md5[idx]}
        if abs(res) > interval / 2 + max(TIE_FRAMES * interval, tl["timeBase"]):
            warnings.append(f"帧 {idx} 与名义时刻 {float(target):.6f} s 相差 {float(res):.6f} s，超过半个名义帧间隔")
        return info

    def legacy_info(seek):
        h5 = seek_md5(a.real, seek)
        idx = [i for i, m in enumerate(seq_md5) if m == h5]
        return {"seek": round(seek, 4), "fullResMd5": h5, "sequentialIndexByMd5": idx,
                "index": idx[0] if len(idx) == 1 else None}

    if a.frame_rule == "legacy":
        real_bg = raw(a.real, w, h, a.real_bg_seconds)
        bg_info = legacy_info(a.real_bg_seconds)
        plan = {}
    else:
        bg_target = Fraction(str(a.real_bg_seconds))
        bi, bt = pick_frame(times, bg_target, interval, tl["timeBase"], a.half_frame)
        bg_info = frame_info(bi, bg_target, bt)
        plan = {}
        for t in ticks:
            target = offset_q + Fraction(t, TPS)
            ni, tied = pick_frame(times, target, interval, tl["timeBase"], a.half_frame)
            ks = [k for k in range(-a.search_frames, a.search_frames + 1) if 0 <= ni + k < len(times)]
            plan[t] = (target, ni, tied, ks)
        want = {bi} | {ni + k for _, ni, _, ks in plan.values() for k in ks}
        decoded = decode_frames(a.real, w, h, want, len(times))
        real_bg = decoded[bi]
        bg_info["rgbMd5"] = md5(real_bg)
        (out / "real_frames").mkdir(exist_ok=True)
    bgs = {name: raw(bg, w, h, yuv=True) for name, _, bg in variants}
    for s in seeds:
        bgs[str(s)] = raw(s / "frames" / "background.png", w, h, yuv=True)

    # ROI：before/after 预览掩码并集
    pv_px, pv_mask = {}, {}
    lo, hi = [w, h], [0, 0]
    for t in ticks:
        for name, d, _ in variants:
            px = raw(frame(d, t), w, h, yuv=True)
            m = diff_mask(px, bgs[name], a.diff_threshold)
            pv_px[(name, t)], pv_mask[(name, t)] = px, m
            for i, v in enumerate(m):
                if v:
                    x, y = i % w, i // w
                    lo = [min(lo[0], x), min(lo[1], y)]
                    hi = [max(hi[0], x), max(hi[1], y)]
    pad = int(w * 0.03)
    roi = [max(0, lo[0] - pad), max(0, lo[1] - pad), min(w, hi[0] + pad + 1), min(h, hi[1] + pad + 1)] if hi[0] else [0, 0, w, h]

    xbox = None
    if a.exclude_box:
        c, ext = a.exclude_box.split(":")
        cx, cy, _, ppb = project(cam, [float(v) for v in c.split(",")], w, h)
        hx, hy = (float(v) * ppb for v in ext.split(","))
        xbox = [int(cx - hx), int(cy - hy), int(cx + hx) + 1, int(cy + hy) + 1]

    def outside(m):
        if xbox is None:
            return m
        m = bytearray(m)
        for y in range(max(0, xbox[1]), min(h, xbox[3])):
            lo, hi = max(0, xbox[0]), min(w, xbox[2])
            m[y * w + lo:y * w + hi] = bytes(hi - lo)
        return m

    rows, pairs, mask_rows = [], [], []
    for t in ticks:
        search = {}
        if a.frame_rule == "legacy":
            nominal = a.offset + t / 20 + LEGACY_SEEK_EPS
            for k in range(-a.search_frames, a.search_frames + 1):
                seek = nominal + k / 30
                if seek < 0:
                    continue
                px = raw(a.real, w, h, seek)
                rm = diff_mask(px, real_bg, a.diff_threshold)
                st = mask_stats(rm, pv_mask[("after", t)], px, pv_px[("after", t)], w, roi)
                search[k] = (seek, px, rm, st)
        else:
            target, ni, tied, ks = plan[t]
            for k in ks:
                px = decoded[ni + k]
                rm = diff_mask(px, real_bg, a.diff_threshold)
                st = mask_stats(rm, pv_mask[("after", t)], px, pv_px[("after", t)], w, roi)
                search[k] = (float(times[ni + k]), px, rm, st)
        _, rpx, rm, _ = search[0]
        best_k = max(search, key=lambda k: search[k][3]["iou"] or 0)
        if a.frame_rule == "legacy":
            row = {"tick": t, "realSeconds": round(nominal, 3), "bestFrameShift": best_k, "bestShiftTicks": round(best_k / 30 * 20, 2), "variants": {}}
            rinfo = legacy_info(nominal)
            real_in = ["-ss", f"{nominal:.4f}", "-i", a.real]
        else:
            row = {"tick": t, "realSeconds": round(float(times[ni]), 3), "bestFrameShift": best_k,
                   "bestShiftTicks": round(float((times[ni + best_k] - times[ni]) * TPS), 2), "variants": {}}
            rinfo = frame_info(ni, target, tied)
            png = out / "real_frames" / f"tick_{t}.png"
            write_rgb_png(png, rpx, w, h)
            rinfo["png"] = f"real_frames/tick_{t}.png"
            real_in = ["-i", str(png)]
            diag = {}
            for k, (sec, spx, srm, sst) in sorted(search.items()):
                e = {"frame": ni + k, "effectiveTick": round(float((times[ni + k] - offset_q) * TPS), 4),
                     "iou": sst["iou"], "areaRatio": sst["areaRatio"]}
                if a.mode == "day":
                    e["belowHorizonAreaRatio"] = mask_stats(srm, pv_mask[("after", t)], spx, pv_px[("after", t)], w, roi, rows=(hz, h))["areaRatio"]
                else:
                    e["brightAreaRatio"] = mask_stats(bright_mask(spx), bright_mask(pv_px[("after", t)]), spx, pv_px[("after", t)], w, roi)["areaRatio"]
                diag[str(k)] = e
            row["searchDiagnostics"] = {"note": "按帧号 ±k 的诊断（after 对实拍），只用于估计时间差，判定一律用 k=0 的名义帧", "frames": diag}
        rinfo["rgbMd5"] = md5(rpx)
        for name, d, _ in variants:
            v = {"roi": mask_stats(rm, pv_mask[(name, t)], rpx, pv_px[(name, t)], w, roi)}
            v["bestFrame"] = mask_stats(search[best_k][2], pv_mask[(name, t)], search[best_k][1], pv_px[(name, t)], w, roi)
            if xbox:
                v["outsideBox"] = mask_stats(outside(rm), outside(pv_mask[(name, t)]), rpx, pv_px[(name, t)], w, roi)
            if a.mode == "day":
                v["belowHorizon"] = mask_stats(rm, pv_mask[(name, t)], rpx, pv_px[(name, t)], w, roi, rows=(hz, h))
                v["aboveHorizon"] = mask_stats(rm, pv_mask[(name, t)], rpx, pv_px[(name, t)], w, roi, rows=(0, hz))
            else:
                rb, pb = bright_mask(rpx), bright_mask(pv_px[(name, t)])
                v["brightArea"] = mask_stats(rb, pb, rpx, pv_px[(name, t)], w, roi)
            row["variants"][name] = v
        if seeds:
            ious, ratios, sky, out_ious, below, per = [], [], [], [], [], []
            rb = bright_mask(rpx) if a.mode == "night" else None
            for s in seeds:
                px = raw(frame(s, t), w, h, yuv=True)
                sm = diff_mask(px, bgs[str(s)], a.diff_threshold)
                st = mask_stats(rm, sm, rpx, px, w, roi)
                ious.append(st["iou"] or 0)
                ratios.append(st["areaRatio"] or 0)
                ps = {"dir": str(s), "iou": st["iou"], "areaRatio": st["areaRatio"]}
                if a.mode == "day":
                    ps["belowHorizonAreaRatio"] = mask_stats(rm, sm, rpx, px, w, roi, rows=(hz, h))["areaRatio"]
                else:
                    ps["brightAreaRatio"] = mask_stats(rb, bright_mask(px), rpx, px, w, roi)["areaRatio"]
                per.append(ps)
                if xbox:
                    out_ious.append(mask_stats(outside(rm), outside(sm), rpx, px, w, roi)["iou"] or 0)
                if a.mode == "day":
                    sky.append(mask_stats(rm, sm, rpx, px, w, roi, rows=(0, hz))["previewPixels"])
                    below.append(mask_stats(rm, sm, rpx, px, w, roi, rows=(hz, h))["areaRatio"] or 0)
            row["seedSpread"] = {
                "n": len(seeds),
                "iou": [round(statistics.mean(ious), 3), round(statistics.pstdev(ious), 3)],
                "areaRatio": [round(statistics.mean(ratios), 3), round(statistics.pstdev(ratios), 3)],
            }
            if sky:
                row["seedSpread"]["aboveHorizonPixels"] = sky
                row["seedSpread"]["belowHorizonAreaRatio"] = [round(x, 3) for x in below]
            if out_ious:
                row["seedSpread"]["outsideBoxIoU"] = [round(statistics.mean(out_ious), 3), round(statistics.pstdev(out_ious), 3)]
            row["seedSpread"]["perSeed"] = per
        probes = []
        for p in a.probe:
            name, pt, pos, rad = p.split(":")
            if int(pt) != t:
                continue
            spec = (name, int(pt), [float(x) for x in pos.split(",")], float(rad))
            pr = {"name": name, "real": probe_stats(rpx, cam, spec, w, h)}
            for vname, _, _ in variants:
                pr[vname] = probe_stats(pv_px[(vname, t)], cam, spec, w, h)
            probes.append(pr)
        if probes:
            row["probes"] = probes
        row["realFrame"] = rinfo
        rows.append(row)
        pairs.append((real_in, [frame(d, t) for _, d, _ in variants]))
        mask_rows.append([rm] + [pv_mask[(name, t)] for name, _, _ in variants])

    # 并排图：每行 实拍 | (修改前) | 修改后
    cw = 640
    ch = cw * 9 // 16
    inputs, filters = [], []
    n = 0
    for i, (real_in, frames) in enumerate(pairs):
        inputs += real_in
        labels = [f"[{n}]scale={cw}:{ch}:flags=area[r{i}]"]
        cols = [f"[r{i}]"]
        n += 1
        for j, f in enumerate(frames):
            inputs += ["-i", str(f)]
            labels.append(f"[{n}]format=yuv420p,scale={cw}:{ch}:flags=area[p{i}_{j}]")
            cols.append(f"[p{i}_{j}]")
            n += 1
        filters.append(";".join(labels) + f";{''.join(cols)}hstack=inputs={len(cols)}[row{i}]")
    chain = ";".join(filters) + ";" + "".join(f"[row{i}]" for i in range(len(pairs))) + f"vstack=inputs={len(pairs)}[v]"
    if len(pairs) == 1:
        chain = filters[0].replace("[row0]", "[v]")
    ffmpeg(*inputs, "-filter_complex", chain, "-map", "[v]", "-frames:v", "1", str(out / "compare.png"))
    # 掩码图（缩小一半）
    mw, mh = w // 2, h // 2
    tmp = []
    for i, ms in enumerate(mask_rows):
        small = []
        for m in ms:
            s = bytearray(mw * mh)
            for y in range(mh):
                for x in range(mw):
                    s[y * mw + x] = m[(y * 2) * w + x * 2] or m[(y * 2) * w + x * 2 + 1] or m[(y * 2 + 1) * w + x * 2]
            small.append(s)
        p = out / f".mask_{i}.ppm"
        write_ppm_mask(p, small, mw, mh, [v // 2 for v in roi])
        tmp.append(p)
    mi = []
    for p in tmp:
        mi += ["-i", str(p)]
    vchain = "".join(f"[{i}]" for i in range(len(tmp))) + f"vstack=inputs={len(tmp)}[v]" if len(tmp) > 1 else "[0]copy[v]"
    ffmpeg(*mi, "-filter_complex", vchain, "-map", "[v]", "-frames:v", "1", str(out / "masks.png"))
    for p in tmp:
        p.unlink()

    doc = {
        "real": a.real,
        "offsetSeconds": a.offset,
        "timeAnchor": time_anchor,
        "realBackgroundSeconds": a.real_bg_seconds,
        "mode": a.mode,
        "after": str(after),
        "before": a.before,
        "seeds": [str(s) for s in seeds],
        "camera": cam,
        "size": [w, h],
        "diffThreshold": a.diff_threshold,
        "roi": roi,
        "horizonRow": hz,
        "excludeBox": {"spec": a.exclude_box, "pixels": xbox} if xbox else None,
        "searchFrames": a.search_frames,
        "layout": "compare.png / masks.png 每行：实拍 | " + (" | ".join(name for name, _, _ in variants)),
        "rows": rows,
        "frameRule": frame_rule_doc(a.frame_rule, a.half_frame),
        "realTimeline": tl["summary"],
        "realBackgroundFrame": bg_info,
        "warnings": warnings,
    }
    (out / "compare.json").write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
    for m in warnings:
        print("警告：" + m, file=sys.stderr)
    print(json.dumps({"out": str(out), "roi": roi, "ticks": ticks, "frameRule": a.frame_rule, "timeAnchor": anchor and list(anchor)}, ensure_ascii=False))


def frame_rule_doc(rule, half):
    if rule == "legacy":
        return {"name": "legacy", "halfFrame": None,
                "definition": "旧口径：-ss {offset + T/20 + 0.001:.4f}，ffmpeg 取第一个 pts ≥ seek 的帧；offset 为整帧时刻时晚一帧。仅用于复现旧结果"}
    return {"name": "nearest", "halfFrame": half,
            "definition": "帧号 = 顺序解码（零起）中 pts−首帧pts 与 offset + T/20 最近的帧；距离差 ≤ max(1e-4 帧, 1 个时间基单位) 为半帧平局，"
                          + ("取后一帧" if half == "later" else "取前一帧") + "；量化、拼图、背景用同一帧号的同一份像素"}


# ---- 汇总判定 ----
# 判定阈值（写死在这里，结果文件里原样列出）：
PROBE_BLUE_TOL = 0.03          # 探针蓝色占比 |预览-实拍|
PROBE_LUMA = (0.8, 1.25)       # 探针亮度比 预览/实拍
AREA = (0.67, 1.5)             # 掩码面积比 预览/实拍
REGRESS_TOL = 0.03             # “不退化”：after IoU ≥ before IoU − max(0.03, 2×种子标准差)


def _row(doc, tick):
    for r in doc["rows"]:
        if r["tick"] == tick:
            return r
    return None


def rule_name(doc):
    return (doc.get("frameRule") or {}).get("name", "legacy")


def seed_values(row, key, legacy_key=None):
    """各种子的指标（按 --seeds 给出顺序）；旧 compare.json 没有 perSeed 时退回 seedSpread 里的同义列表。"""
    sp = row.get("seedSpread") or {}
    if sp.get("perSeed"):
        return [p.get(key) for p in sp["perSeed"]]
    return list(sp[legacy_key]) if legacy_key and sp.get(legacy_key) else None


def seed_report(single, seed_vals, area=AREA):
    """单种子（默认序列）与固定种子池（默认序列 + 各种子，按给出顺序全用）分别报告。只报告，不改判定。"""
    out = {"singleSeed": {"value": single, "inRange": single is not None and area[0] <= single <= area[1]}}
    if not seed_vals:
        out["seedPool"] = None
        return out
    vals = [single] + list(seed_vals)
    if any(v is None for v in vals):
        out["seedPool"] = {"samples": vals, "note": "有种子缺少该指标，不汇总"}
        return out
    mean = statistics.mean(vals)
    out["seedPool"] = {
        "samples": vals, "n": len(vals), "mean": round(mean, 3), "sd": round(statistics.stdev(vals), 3),
        "min": min(vals), "max": max(vals),
        "meanInRange": area[0] <= round(mean, 3) <= area[1],
        "inRangeCount": sum(area[0] <= v <= area[1] for v in vals),
        "note": "固定种子池只反映预览随机序列的离散；实拍只有一段，没有实拍离散度，不做显著性判断，也不替代原判定",
    }
    return out


def summarize(root, sub="compare", name="summary"):
    sets = {
        "rune_crystal": "水晶·夜间",
        "lantern-night": "冰灯·夜间",
        "lantern-noon": "冰灯·正午",
    }
    docs = {}
    for k in sets:
        p = root / k / sub / "compare.json"
        if p.exists():
            docs[k] = json.loads(p.read_text())
    rules = {k: (rule_name(d), (d.get("frameRule") or {}).get("halfFrame")) for k, d in docs.items()}
    if len(set(rules.values())) > 1:
        sys.exit(f"各组取帧口径不一致，拒绝汇总：{rules}")
    rule, half = next(iter(rules.values()), (None, None))
    expl_path = root / "explanations.json"
    expl = json.loads(expl_path.read_text()) if expl_path.exists() else {}
    checks = []

    def add(cid, title, ok, measured, criterion):
        status = "info" if ok is None else ("pass" if ok else "fail")
        checks.append({"id": cid, "title": title, "status": status,
                       "measured": measured, "criterion": criterion, "note": expl.get(cid)})

    d = docs.get("lantern-night")
    r = d and _row(d, 24)
    pr = r and next((p for p in r.get("probes", []) if p["name"] == "glyph"), None)
    if pr:
        rb, ab, bb = pr["real"]["blueShare"], pr["after"]["blueShare"], pr.get("before", {}).get("blueShare")
        lr = pr["after"]["luma"] / max(1e-9, pr["real"]["luma"])
        add("night-glyph-t24", "冰灯夜间 tick 24 前方蓝色符文（探针）",
            abs(ab - rb) <= PROBE_BLUE_TOL and PROBE_LUMA[0] <= lr <= PROBE_LUMA[1],
            {"real": pr["real"], "before": pr.get("before"), "after": pr["after"], "lumaRatio": round(lr, 3),
             "blueShareDiff": {"before": None if bb is None else round(bb - rb, 3), "after": round(ab - rb, 3)}},
            f"|蓝色占比差| ≤ {PROBE_BLUE_TOL}，亮度比 ∈ [{PROBE_LUMA[0]}, {PROBE_LUMA[1]}]")

    d = docs.get("rune_crystal")
    if d:
        late = {}
        for r in d["rows"]:
            v = r["variants"]
            late[r["tick"]] = {
                "brightArea": {n: v[n]["brightArea"]["areaRatio"] for n in v},
                "diffMask": {n: v[n]["roi"]["areaRatio"] for n in v},
                "diffMaskBestFrame": {n: v[n]["bestFrame"]["areaRatio"] for n in v},
                "iou": {n: v[n]["roi"]["iou"] for n in v},
                "bestShiftTicks": r["bestShiftTicks"],
            }
        t94 = late.get(94)
        if t94:
            ar = t94["brightArea"]["after"]
            r94 = _row(d, 94)
            m = {"perTick": late, "realFrame": r94.get("realFrame"),
                 **seed_report(ar, seed_values(r94, "brightAreaRatio")),
                 "decidedBy": "singleSeed（原判定：默认序列单张预览 / 单段实拍）"}
            add("crystal-t94-bright", "水晶 tick 94 亮区面积比（预览/实拍）",
                ar is not None and AREA[0] <= ar <= AREA[1], m,
                f"亮区（R+G+B>180）面积比 ∈ [{AREA[0]}, {AREA[1]}]")

    d = docs.get("lantern-noon")
    if d:
        for t in (85, 92, 98):
            r = _row(d, t)
            if not r:
                continue
            v = r["variants"]
            # 白天地平线以上的差分混有云的漂移（实拍随时间增长），粒子残留只看地平线以下
            ar = {n: v[n]["belowHorizon"]["areaRatio"] for n in v}
            m = {"belowHorizonAreaRatio": ar, "belowHorizonPixels": {"real": v["after"]["belowHorizon"]["realPixels"], **{n: v[n]["belowHorizon"]["previewPixels"] for n in v}},
                 "aboveHorizonPixels": {"real": v["after"]["aboveHorizon"]["realPixels"], **{n: v[n]["aboveHorizon"]["previewPixels"] for n in v}},
                 "seedSpread": r.get("seedSpread"), "bestShiftTicks": r["bestShiftTicks"]}
            # 此时只剩少量粒子，单一随机序列波动大：取修改后默认序列与各种子的均值判定
            samples = [ar["after"] or 0] + list((r.get("seedSpread") or {}).get("belowHorizonAreaRatio", []))
            mean = round(statistics.mean(samples), 3)
            m["afterSeedMean"] = mean
            m["realFrame"] = r.get("realFrame")
            m.update(seed_report(ar["after"], seed_values(r, "belowHorizonAreaRatio", "belowHorizonAreaRatio")))
            m["decidedBy"] = "seedPool 均值（原判定：默认序列 + 各种子面积比的均值 / 单段实拍）"
            add(f"noon-particles-t{t}", f"冰灯正午 tick {t}（实体已移除，只剩粒子）地平线以下粒子面积比", AREA[0] <= mean <= AREA[1], m,
                f"修改后（默认序列 + 各种子）地平线以下差分掩码面积比的均值 ∈ [{AREA[0]}, {AREA[1]}]")
        for t in (64, 75):
            r = _row(d, t)
            if not r:
                continue
            v = r["variants"]
            bh = {n: v[n]["belowHorizon"]["areaRatio"] for n in v}
            m = {
                "belowHorizonAreaRatio": bh,
                "outsideBoxIoU": {n: v[n].get("outsideBox", {}).get("iou") for n in v},
                "roiIoU": {n: v[n]["roi"]["iou"] for n in v},
                "aboveHorizonPixels": {"real": v["after"]["aboveHorizon"]["realPixels"],
                                       **{n: v[n]["aboveHorizon"]["previewPixels"] for n in v}},
                "seedSpread": r.get("seedSpread"),
                "bestShiftTicks": r["bestShiftTicks"],
            }
            ok = bh["after"] is not None and AREA[0] <= bh["after"] <= AREA[1]
            sky = (r.get("seedSpread") or {}).get("aboveHorizonPixels")
            if sky:
                m["realSkyWithinSeedRange"] = min(sky + [v["after"]["aboveHorizon"]["previewPixels"]]) <= m["aboveHorizonPixels"]["real"] <= max(sky + [v["after"]["aboveHorizon"]["previewPixels"]])
            m["belowHorizonInRange"] = ok
            add(f"noon-snow-t{t}", f"冰灯正午 tick {t} 地平线以下面积比与框外 IoU（含灯身，修改前也在范围内，仅参考）", None, m,
                "不判定：面积比含灯身与冰锥，不能区分修改前后；雪花的判定见实体移除后的 tick")

    for k, d in docs.items():
        bad = []
        for r in d["rows"]:
            v = r["variants"]
            if "before" not in v:
                continue
            sd = (r.get("seedSpread") or {}).get("iou", [0, 0])[1]
            tol = max(REGRESS_TOL, 2 * sd)
            b, a = v["before"]["roi"]["iou"] or 0, v["after"]["roi"]["iou"] or 0
            if a < b - tol:
                bad.append({"tick": r["tick"], "before": b, "after": a, "tolerance": round(tol, 3)})
        add(f"no-regress-{k}", f"{sets[k]} 各 tick ROI IoU 不退化", not bad,
            {"regressions": bad, "ticks": [r["tick"] for r in d["rows"]]},
            f"after IoU ≥ before IoU − max({REGRESS_TOL}, 2×种子标准差)")

    timing = {}
    for k, d in docs.items():
        sh = [r["bestShiftTicks"] for r in d["rows"]]
        sds = [r["seedSpread"]["iou"][1] for r in d["rows"] if r.get("seedSpread")]
        timing[k] = {"offsetSeconds": d["offsetSeconds"], "timeAnchor": d.get("timeAnchor"), "bestShiftTicks": sh,
                     "medianShiftTicks": statistics.median(sh) if sh else None,
                     "seedIoUStdMax": max(sds) if sds else None}
    doc = {"thresholds": {"probeBlue": PROBE_BLUE_TOL, "probeLuma": PROBE_LUMA, "area": AREA, "regress": REGRESS_TOL},
           "checks": checks, "timing": timing,
           "passed": sum(c["status"] == "pass" for c in checks), "failed": sum(c["status"] == "fail" for c in checks),
           "frameRule": {"name": rule, "halfFrame": half, "compareSubdir": sub},
           "seedReporting": "判定统计量与阈值沿用原定义（水晶 t94 用默认序列单张；冰灯正午 t85/92/98 用默认序列 + 各种子的均值）。"
                            "measured.singleSeed / measured.seedPool 分别报告两种口径，只报告、不改判定；单段实拍，统计不显著不等于达标"}
    (root / f"{name}.json").write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
    md = ["# 目标预览对照汇总", "", f"通过 {doc['passed']} 项，未达标 {doc['failed']} 项，仅参考 {sum(c['status'] == 'info' for c in checks)} 项。阈值见 {name}.json。", "",
          f"实拍取帧口径：**{rule}**" + (f"（半帧取{'后' if half == 'later' else '前'}一帧）" if rule == "nearest" else "（旧口径，复现用）") + f"；读取 `<组>/{sub}/compare.json`。", "",
          "| 判定 | 结果 | 标准 |", "|---|---|---|"]
    for c in checks:
        label = {"pass": "通过", "fail": "**未达标**", "info": "参考"}[c["status"]]
        md.append(f"| {c['title']} | {label} | {c['criterion']} |")
    md += ["", "## 录制时间差与随机误差", "",
           "| 组 | 时间基准 | offset (s) | 各 tick 最佳帧偏移 (tick) | 中位数 | 种子 IoU 标准差最大值 |", "|---|---|---|---|---|---|"]
    for k, t in timing.items():
        an = t.get("timeAnchor")
        base = f"tick {an['tick']} = 零基第 {an['frame']} 帧" if an else "小数 offset"
        off = round(t["offsetSeconds"], 6)
        md.append(f"| {sets[k]} | {base} | {off} | {t['bestShiftTicks']} | {t['medianShiftTicks']} | {t['seedIoUStdMax']} |")
    md += ["", "最佳帧偏移只是诊断（±k 帧中 IoU 最高者），判定一律用名义帧。"]
    pooled = [c for c in checks if "singleSeed" in c["measured"]]
    if pooled:
        md += ["", "## 单种子与固定种子池（只报告，不改判定）", "",
               "| 判定 | 判定口径 | 单种子（默认序列） | 种子池样本 | 池均值 ± SD | 池中落入门槛 |", "|---|---|---|---|---|---|"]
        for c in pooled:
            m, sp = c["measured"], c["measured"].get("seedPool")
            pool = (f"{sp['samples']} | {sp['mean']} ± {sp['sd']} | {sp['inRangeCount']}/{sp['n']}" if sp and "mean" in sp else "— | — | —")
            md.append(f"| {c['title']} | {m['decidedBy']} | {m['singleSeed']['value']} | {pool} |")
        md += ["", "种子池只反映预览随机序列的离散；每组只有一段实拍，没有实拍之间的离散度，不能据此判断显著性，也不把“不显著”当作达标。"]
    fails = [c for c in checks if c["status"] == "fail"]
    if fails:
        md += ["", "## 未达标说明", ""]
        for c in fails:
            md.append(f"- **{c['title']}**：{c['note'] or '（无说明，见 summary.json 的 measured）'}")
    notes = {k: v for k, v in expl.items() if k not in {c["id"] for c in fails}}
    if notes:
        md += ["", "## 其它说明", ""] + [f"- `{k}`：{v}" for k, v in notes.items()]
    (root / f"{name}.md").write_text("\n".join(md) + "\n")
    print(json.dumps({"passed": doc["passed"], "failed": doc["failed"],
                      "checks": {c["id"]: c["status"] for c in checks}}, ensure_ascii=False))


if __name__ == "__main__":
    main()
