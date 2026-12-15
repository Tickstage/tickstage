"""三种输入 → 中立事件清单 `studio-audio-cues` v1。

- fxp：studio-fx-playback（或交付目录 / manifest.json），按播放器 EffectInstance 的规则重放实体位移求声音位置；
- choreo：`studio-choreo events|export` 的 TraceEvent 数组（或带 events 的对象），取 kind=sound；
- cues：中立清单本身。
"""

import hashlib
import json
import math
import os

from . import TICK_RATE
from .resources import diag, split_id, valid_id

CATEGORIES = ["master", "music", "record", "weather", "block", "hostile", "neutral", "player", "ambient", "voice", "ui"]


def rel_display(path: str) -> str:
    """报告里的路径：在当前目录下给相对路径，否则只给文件名。"""
    ap = os.path.abspath(path)
    cwd = os.getcwd()
    if ap.startswith(cwd + os.sep):
        return os.path.relpath(ap, cwd)
    return os.path.basename(ap)


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


class Anchor:
    def __init__(self, x=0.0, y=0.0, z=0.0, yaw=0.0):
        self.x, self.y, self.z, self.yaw = x, y, z, yaw

    def to_world(self, l, follow_yaw=True):
        if not follow_yaw or self.yaw == 0:
            return [self.x + l[0], self.y + l[1], self.z + l[2]]
        r = math.radians(self.yaw)
        c, s = math.cos(r), math.sin(r)
        return [self.x + l[0] * c - l[2] * s, self.y + l[1], self.z + l[0] * s + l[2] * c]

    def as_json(self):
        return {"position": [self.x, self.y, self.z], "yaw": self.yaw}


def finite(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def load(path: str, kind: str = "auto", *, anchor: Anchor, default_ns="minecraft", category="player",
         viewer=None, effect=None):
    """返回 (cues, diags, auto_packs)。auto_packs 是交付目录自带的资源包路径（自定义声音）。"""
    diags = []
    packs = []
    src = path
    if os.path.isdir(path):
        m = os.path.join(path, "manifest.json")
        if not os.path.isfile(m):
            raise InputError("input_not_found", f"目录 `{rel_display(path)}` 下没有 manifest.json")
        src = m
    with open(src, "rb") as f:
        try:
            doc = json.loads(f.read().decode("utf-8-sig"))
        except Exception as e:  # noqa: BLE001
            raise InputError("bad_json", f"`{rel_display(src)}` 不是合法 JSON：{e}") from e
    if kind == "auto":
        kind = detect(doc)
    if kind == "bundle":
        src, pack = bundle_playback(src, doc, effect)
        if pack:
            packs.append(pack)
        with open(src, "rb") as f:
            doc = json.loads(f.read().decode("utf-8-sig"))
        kind = "fxp"
    if kind == "fxp":
        events, meta = from_fxp(doc, anchor, diags)
    elif kind == "choreo":
        events, meta = from_choreo(doc, anchor, viewer, category, diags)
    elif kind == "cues":
        events, meta = from_cues(doc, diags)
    else:
        raise InputError("unsupported_format", "认不出输入格式；用 --format fxp|choreo|cues 指定")
    for e in events:
        if isinstance(e.get("sound"), str) and e["sound"]:
            ns, p = split_id(e["sound"], default_ns)
            if not valid_id(ns, p):
                diags.append(diag("error", "invalid_sound_id", e["pointer"], f"声音 id `{e['sound']}` 不合法", event=e["id"]))
            e["sound"] = f"{ns}:{p}"
    cues = {
        "format": "studio-audio-cues", "formatVersion": 1, "tickRate": TICK_RATE,
        "source": {"kind": kind, "file": rel_display(src), "sha256": sha256_file(src)},
        **meta,
        "events": events,
    }
    return cues, diags, packs


class InputError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def detect(doc):
    if isinstance(doc, list):
        return "choreo"
    if not isinstance(doc, dict):
        return "unknown"
    fmt = doc.get("format")
    if fmt == "studio-fx-playback":
        return "fxp"
    if fmt == "studio-fx-bundle":
        return "bundle"
    if fmt == "studio-audio-cues":
        return "cues"
    if isinstance(doc.get("events"), list):
        return "choreo"
    return "unknown"


def bundle_playback(manifest_path, doc, effect):
    base = os.path.dirname(manifest_path)
    effects = doc.get("effects") or []
    if effect:
        effects = [e for e in effects if e.get("id") == effect]
    if len(effects) != 1:
        ids = [e.get("id") for e in doc.get("effects") or []]
        raise InputError("ambiguous_effect", f"交付目录里有 {ids}，用 --effect 选一个")
    pb = os.path.join(base, effects[0]["playback"]["path"])
    rp = (doc.get("resourcePack") or {}).get("path")
    pack = os.path.join(base, rp) if rp and os.path.isfile(os.path.join(base, rp)) else None
    return pb, pack


def lerp(a, b, u):
    return [a[i] + (b[i] - a[i]) * u for i in range(3)]


class _Ent:
    """同 EffectInstance.EntityState：from/to/start/duration，retarget 从当前估算值出发。"""

    def __init__(self, t, tick):
        self.frm = t
        self.to = t
        self.start = tick
        self.dur = 0

    def at(self, tick):
        if self.dur <= 0 or tick >= self.start + self.dur:
            return self.to
        u = max(0.0, min(1.0, (tick - self.start) / self.dur))
        return lerp(self.frm, self.to, u)

    def retarget(self, tick, t, d):
        self.frm = self.at(tick)
        self.to = t
        self.start = tick
        self.dur = d


def from_fxp(doc, anchor, diags):
    follow = bool((doc.get("anchor") or {}).get("followYaw", True))
    live = {}
    events = []
    for ti, step in enumerate(doc.get("timeline") or []):
        tick = step.get("tick")
        for oi, op in enumerate(step.get("ops") or []):
            ptr = f"/timeline/{ti}/ops/{oi}"
            kind = op.get("op")
            tr = ((op.get("transform") or {}).get("translation")) if kind in ("spawn", "transform") else None
            if kind == "spawn":
                live[op.get("entity")] = _Ent(list(tr or [0, 0, 0]), tick)
            elif kind == "transform" and op.get("entity") in live:
                live[op["entity"]].retarget(tick, list(tr or [0, 0, 0]), int(op.get("duration") or 0))
            elif kind == "despawn":
                live.pop(op.get("entity"), None)
            elif kind == "sound":
                off = list(op.get("offset") or [0, 0, 0])
                ent = op.get("entity")
                if ent is not None:
                    if ent not in live:
                        diags.append(diag("error", "entity_not_live", ptr, f"声音挂在实体 `{ent}` 上，但该实体此刻不存在"))
                        continue
                    t = live[ent].at(tick)
                    off = [off[i] + t[i] for i in range(3)]
                events.append({
                    "id": f"e{len(events)}", "pointer": ptr, "tick": tick, "sound": op.get("sound"),
                    "category": op.get("category", "player"), "volume": op.get("volume", 1.0),
                    "pitch": op.get("pitch", 1.0), "position": anchor.to_world(off, follow),
                    "serverRange": True, "entity": ent,
                })
    meta = {"durationTicks": doc.get("durationTicks"), "anchor": {**anchor.as_json(), "followYaw": follow},
            "effect": doc.get("effect")}
    validate_events(events, diags)
    return events, meta


def viewer_class(viewer, owner):
    actor, persp = viewer
    if actor is not None and owner == actor:
        return persp
    return "spectator"


def parse_viewer(s):
    if s is None:
        return None
    if s == "spectator":
        return (None, "spectator")
    if ":" in s:
        a, p = s.split(":", 1)
        if p in ("first", "third") and a:
            return (a, p)
    raise InputError("bad_viewer", f"观察者写成 hero:first、hero:third 或 spectator，收到 `{s}`")


def from_choreo(doc, anchor, viewer, category, diags):
    arr = doc if isinstance(doc, list) else doc.get("events") or []
    base = "" if isinstance(doc, list) else "/events"
    events = []
    any_views = False
    filtered = []
    for i, ev in enumerate(arr):
        if not isinstance(ev, dict) or ev.get("kind") != "sound":
            continue
        ptr = f"{base}/{i}"
        data = ev.get("data") or {}
        views = ev.get("views")
        e = {
            "id": f"e{len(events) + len(filtered)}", "pointer": ptr, "tick": ev.get("tick"), "sound": data.get("sound"),
            "category": category, "volume": data.get("volume", 1.0), "pitch": data.get("pitch", 1.0),
            "position": anchor.to_world(ev["position"]) if isinstance(ev.get("position"), list) else None,
            "serverRange": False, "seq": ev.get("seq"), "target": ev.get("target"), "owner": ev.get("owner"),
            "views": views,
        }
        if views is not None:
            any_views = True
            if viewer is not None and viewer_class(viewer, ev.get("owner")) not in views:
                e["filtered"] = f"观察者 {viewer_class(viewer, ev.get('owner'))} 不在 views {views} 中"
                filtered.append(e)
                continue
        events.append(e)
    if any_views and viewer is None:
        diags.append(diag("warning", "viewer_unspecified", base or "/",
                          "有声音事件带 views，但没给 --viewer；按全部可见处理"))
    validate_events(events, diags)
    return events + filtered, {"viewer": None if viewer is None else ":".join(x for x in viewer if x)}


def from_cues(doc, diags):
    if doc.get("formatVersion") != 1:
        diags.append(diag("error", "unsupported_version", "/formatVersion", "只支持 formatVersion 1"))
    if doc.get("tickRate", TICK_RATE) != TICK_RATE:
        diags.append(diag("error", "unsupported_tick_rate", "/tickRate", "只支持 20 tick/s"))
    events = []
    for i, ev in enumerate(doc.get("events") or []):
        if not isinstance(ev, dict):
            diags.append(diag("error", "wrong_type", f"/events/{i}", "事件必须是对象"))
            continue
        e = dict(ev)
        e.setdefault("id", f"e{i}")
        e["pointer"] = f"/events/{i}"
        e.setdefault("category", "player")
        e.setdefault("volume", 1.0)
        e.setdefault("pitch", 1.0)
        e.setdefault("position", None)
        e.setdefault("serverRange", False)
        events.append(e)
    validate_events(events, diags)
    meta = {k: doc[k] for k in ("durationTicks",) if k in doc}
    return events, meta


def validate_events(events, diags):
    seen = set()
    for e in events:
        p = e["pointer"]
        if e["id"] in seen:
            diags.append(diag("error", "duplicate_id", p, f"事件 id `{e['id']}` 重复", event=e["id"]))
        seen.add(e["id"])
        if not finite(e.get("tick")):
            diags.append(diag("error", "invalid_tick", p, "tick 必须是有限数字", event=e["id"]))
        elif e["tick"] < 0:
            diags.append(diag("error", "negative_tick", p, f"tick {e['tick']} < 0", event=e["id"]))
        if not isinstance(e.get("sound"), str) or not e["sound"]:
            diags.append(diag("error", "missing_field", p, "缺少 sound", event=e["id"]))
        if not finite(e.get("volume")) or e["volume"] < 0:
            diags.append(diag("error", "invalid_value", p, "volume 必须是 ≥0 的数字", event=e["id"]))
        if not finite(e.get("pitch")) or e["pitch"] <= 0:
            diags.append(diag("error", "invalid_value", p, "pitch 必须是 >0 的数字", event=e["id"]))
        if e.get("category") not in CATEGORIES:
            diags.append(diag("error", "invalid_value", p, f"category `{e.get('category')}` 不在 {CATEGORIES}", event=e["id"]))
        pos = e.get("position")
        if pos is not None and not (isinstance(pos, list) and len(pos) == 3 and all(finite(x) for x in pos)):
            diags.append(diag("error", "invalid_value", p, "position 必须是 [x,y,z] 或 null", event=e["id"]))
        if "seed" in e and e["seed"] is not None and not (isinstance(e["seed"], int) and not isinstance(e["seed"], bool)):
            diags.append(diag("error", "invalid_value", p, "seed 必须是整数", event=e["id"]))
        stop = e.get("stopTick")
        if stop is not None and not (finite(stop) and finite(e.get("tick")) and stop > e["tick"]):
            diags.append(diag("error", "invalid_value", p, "stopTick 必须是大于 tick 的有限数字", event=e["id"]))
