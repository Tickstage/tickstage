"""导演报告内嵌的逐帧听者轨迹（`listenerTrack`）→ 每个 cue 在其事件帧上的真实声像与距离。

轨迹是导演层每个输出帧实际送进渲染器的机位（含平滑、摇臂碰撞、切镜、第一人称、事件抖动），
第 k 帧对应视频 k/fps 秒；慢放已经体现在帧序里。这里只在 cue 所在的那一帧取机位，从不在两帧之间插值，
所以切镜前后不会混出一个不存在的中间机位。

声像与衰减仍由 studio-audio 计算：本模块把声源沿"听者 → 声源"方向重新摆放（方向决定声像，长度决定衰减），
再把逐帧机位写成 `--camera-from` 能读的关键帧文件。混音后用 studio-audio 报告里的 pan/distance 反查核对。
"""

import base64
import hashlib
import math
import struct

from .errors import Diag, Fail

FORMAT = "studio.director.listener-track"
STRIDE = 7  # eye.xyz, target.xyz, fovDeg

SPATIAL_DEFAULTS = {
    # 远景：机位到注视点的距离超过 refDistance 时，所有声源距离按 refDistance/焦距 等比缩小——
    # 画面主体总在"refDistance 格"处，离主体更远的声源仍相对更弱，镜头拉远不会让整场变哑。
    "refDistance": 10.0,
    # 衰减下限（相对 studio-audio 的线性衰减，1 = 不衰减）：任何声源都不会远到听不见；关键声音下限更高
    "minAttenuation": 0.3,
    "keyMinAttenuation": 0.8,
    # 声像宽度：|pan| 乘这个系数（1 = 完全按几何）；关键声音更靠中，避免死亡等关键音被甩到一侧
    "panWidth": 0.85,
    "keyPanWidth": 0.5,
}


def _sub(a, b):
    return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]


def _dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def _norm(v):
    return math.sqrt(_dot(v, v))


def _unit(v):
    n = _norm(v)
    return [v[0] / n, v[1] / n, v[2] / n] if n > 1e-9 else None


def listener_right(eye, target):
    """与 studio-audio dsp.listener_right、导演层 scene::project 的屏幕 x 同一约定：right = forward × up。"""
    f = _unit(_sub(target, eye)) or [0.0, 0.0, 1.0]
    r = _unit([-f[2], 0.0, f[0]])
    return r or [1.0, 0.0, 0.0]


class Track:
    def __init__(self, cams, meta):
        self.cams = cams  # [(eye, target, fov)]
        self.meta = meta
        self.segments = meta.get("segments") or []
        # 每帧所在分段的序号，用于判断一个持续音是否跨了硬切或第一人称边界
        self.seg_of = [0] * len(cams)
        for si, s in enumerate(self.segments):
            for k in range(max(0, s["fromFrame"]), min(len(cams), s["toFrame"])):
                self.seg_of[k] = si

    def at(self, frame):
        return self.cams[max(0, min(len(self.cams) - 1, frame))]

    def crosses_cut(self, f0, f1):
        """[f0, f1) 内是否有硬切或第一人称切换。"""
        a, b = max(0, f0), min(len(self.cams) - 1, f1)
        if b <= a:
            return False
        s0, s1 = self.seg_of[a], self.seg_of[b]
        return any(self.segments[k].get("cut") or self.segments[k].get("firstPerson") != self.segments[s0].get("firstPerson")
                   for k in range(s0 + 1, s1 + 1))

    def summary(self):
        cuts = sum(1 for s in self.segments if s.get("cut"))
        fp = sum(s["toFrame"] - s["fromFrame"] for s in self.segments if s.get("firstPerson"))
        return {"frames": len(self.cams), "segments": len(self.segments), "hardCuts": cuts, "firstPersonFrames": fp,
                "source": self.meta.get("source"), "sha256": self.meta.get("sha256")}


def decode(report, frames_expected):
    """返回 Track，报告没有轨迹时返回 None；轨迹损坏或帧数不符直接失败（不悄悄退回居中）。"""
    tr = report.get("listenerTrack")
    if tr is None:
        return None
    ptr = "report/listenerTrack"
    if not isinstance(tr, dict) or tr.get("format") != FORMAT or tr.get("version") != 1 or tr.get("encoding") != "base64-f32le":
        raise Fail([Diag("error", "listener_track_invalid", ptr, f"不认识的听者轨迹（需要 {FORMAT} v1，base64-f32le）")])
    try:
        raw = base64.b64decode(tr.get("data", ""), validate=True)
    except (ValueError, TypeError) as e:
        raise Fail([Diag("error", "listener_track_invalid", f"{ptr}/data", f"轨迹数据不是合法 base64：{e}")])
    if tr.get("sha256") and hashlib.sha256(raw).hexdigest() != tr["sha256"]:
        raise Fail([Diag("error", "listener_track_invalid", f"{ptr}/sha256", "轨迹数据与其 sha256 不符（报告被改动或截断）")])
    n = tr.get("frames")
    if not isinstance(n, int) or len(raw) != n * STRIDE * 4:
        raise Fail([Diag("error", "listener_track_invalid", f"{ptr}/frames", f"轨迹声明 {n} 帧，数据 {len(raw)} 字节，不是 {STRIDE}×4 字节/帧")])
    if n != frames_expected:
        raise Fail([Diag("error", "listener_track_mismatch", f"{ptr}/frames",
                         f"轨迹 {n} 帧，但报告 TimeMap / 视频是 {frames_expected} 帧：机位无法逐帧对上，拒绝使用（不回退居中）")])
    vals = struct.unpack(f"<{n * STRIDE}f", raw)
    cams = []
    for k in range(n):
        c = vals[k * STRIDE:(k + 1) * STRIDE]
        if not all(math.isfinite(x) for x in c):
            raise Fail([Diag("error", "listener_track_invalid", f"{ptr}/data", f"第 {k} 帧机位含非有限数")])
        cams.append(([c[0], c[1], c[2]], [c[3], c[4], c[5]], c[6]))
    segs = tr.get("segments") or []
    if segs and (segs[0].get("fromFrame") != 0 or segs[-1].get("toFrame") != n
                 or any(a.get("toFrame") != b.get("fromFrame") for a, b in zip(segs, segs[1:]))):
        raise Fail([Diag("error", "listener_track_invalid", f"{ptr}/segments", "分段没有首尾相接地覆盖全部帧")])
    return Track(cams, {k: v for k, v in tr.items() if k != "data"})


def place(eye, target, pos, *, key, att_distance, cfg):
    """在给定机位下为一个声源算出交给 studio-audio 的位置。返回 (新位置, 明细)。

    studio-audio 用 pan = (P−eye)·right / |P−eye|、衰减 = 1 − |P−eye| / attenuation_distance。
    这里保持声源方向所在的竖直半平面，只改它与 right 的夹角（声像宽度）和长度（远景缩放 + 衰减下限）。
    """
    v = _sub(pos, eye)
    d = _norm(v)
    focus = _norm(_sub(target, eye))
    r = listener_right(eye, target)
    pan_raw = _dot(v, r) / d if d > 1e-9 else 0.0
    scale = min(1.0, cfg["refDistance"] / focus) if focus > 1e-6 else 1.0
    d_eff = d * scale
    floor = cfg["keyMinAttenuation"] if key else cfg["minAttenuation"]
    d_cap = (1.0 - floor) * att_distance
    floored = d_eff > d_cap
    d_eff = min(d_eff, d_cap)
    pan = max(-1.0, min(1.0, pan_raw * (cfg["keyPanWidth"] if key else cfg["panWidth"])))
    # 与 right 正交、尽量保持原方向的单位向量（正前方/上下方向）
    g = _unit(_sub(v, [r[0] * _dot(v, r), r[1] * _dot(v, r), r[2] * _dot(v, r)])) if d > 1e-9 else None
    if g is None:
        g = _unit(_sub(target, eye)) or [0.0, 0.0, 1.0]
    s = math.sqrt(max(0.0, 1.0 - pan * pan))
    u = [pan * r[i] + s * g[i] for i in range(3)]
    new = [eye[i] + d_eff * u[i] for i in range(3)]
    detail = {"pan": round(pan, 6), "panGeometric": round(pan_raw, 6), "distance": round(d_eff, 4), "distanceWorld": round(d, 4),
              "focus": round(focus, 4), "farScale": round(scale, 4), "attenuationFloor": floor if floored else None,
              "expectedAttenuation": round(max(0.0, 1.0 - d_eff / att_distance), 6), "key": key}
    return new, detail


def camera_file(track, fps):
    """studio-audio `--camera-from` 读的关键帧：每帧一个，tick 与 cue 用同一表达式（frame / fps × 20），
    ease = step：查询落在两帧之间时取前一帧，绝不跨切镜插值。"""
    keys = [{"tick": f / fps * 20.0, "eye": e, "target": t, "ease": "step"} for f, (e, t, _) in enumerate(track.cams)]
    return {"format": "studio-combat-sound.listener", "version": 1,
            "x-note": "由导演报告 listenerTrack 逐帧展开；tick = 视频秒 × 20，与 cues.json 同一时间轴",
            "camera": {"eye": keys[0]["eye"], "target": keys[0]["target"], "keyframes": keys}}


def apply(plan, track, smap, fps):
    """给计划里每个 cue / 持续音实例算出交给 studio-audio 的位置（`listenPos`）和明细（`spatial`）。"""
    cfg = smap.mix["spatial"]
    key_pri = smap.mix["duck"]["minPriority"]
    att = smap.attenuation
    stats = {"positioned": 0, "centeredNoPos": 0, "centeredByRule": 0, "sustainCenteredAcrossCut": 0, "floored": 0, "farScaled": 0}

    def one(item, frame, label):
        if item["pos"] is None:
            item["listenPos"] = None
            item["spatial"] = {"mode": "centered", "why": "规则显式居中" if item["posSource"] == "center" else "事件没有可用位置"}
            stats["centeredByRule" if item["posSource"] == "center" else "centeredNoPos"] += 1
            return
        eye, target, _ = track.at(frame)
        new, det = place(eye, target, item["pos"], key=item["priority"] >= key_pri, att_distance=att, cfg=cfg)
        item["listenPos"] = [round(x, 5) for x in new]
        item["spatial"] = {"mode": "trajectory", "frame": frame, **det}
        stats["positioned"] += 1
        stats["floored"] += det["attenuationFloor"] is not None
        stats["farScaled"] += det["farScale"] < 1.0
        if det["attenuationFloor"] is not None:
            item["notes"].append(f"{label}floor{det['attenuationFloor']}")

    for c in plan["cues"]:
        one(c, c["frame"], "")
    for s in plan["sustains"]:
        s.setdefault("notes", [])
        f0 = 0 if s["enteredMidway"] or s["frame0"] is None else s["frame0"]
        f1 = int(round(s["v1"] * fps))
        if s["pos"] is not None and track.crosses_cut(f0, f1):
            # studio-audio 只在起点定一次位：跨硬切的持续音若沿用切前声像，切后可能左右反向，所以如实居中
            s["listenPos"] = None
            s["spatial"] = {"mode": "centered", "why": f"持续音跨硬切或第一人称切换（帧 {f0}–{f1}），studio-audio 不能动态平移，居中而不沿用切前声像"}
            s["notes"].append("centered:cut")
            stats["sustainCenteredAcrossCut"] += 1
            continue
        one(s, f0, "sustain:")
    return stats
