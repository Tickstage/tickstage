"""声音映射 `studio.combat.sound.map` v1：战斗事件 → 原创音色。纯数据，代码里没有任何技能名。

规则按顺序匹配，第一条命中即生效。规则要么 `silent: true`（有意静音），要么给 `sound`（一次性音色）
和/或 `sustain`（持续音）。一条规则都没命中的事件记为 unknown，按 键 × 次数 统计。
"""

import fnmatch
import math

from .errors import Diag
from .track import SPATIAL_DEFAULTS

FORMAT = "studio.combat.sound.map"
MATCH_KEYS = {"type", "sub", "ability", "fx", "actor", "actorRole", "targetRole", "actorTeam", "where", "min", "max"}
RULE_KEYS = {"match", "silent", "sound", "sustain", "volume", "pitch", "at", "priority", "cooldownMs", "fatigue", "why", "sustainVolume"}
AT_VALUES = {"auto", "pos", "actor", "target", "center"}  # center：显式居中（不参与声像与距离）
# 持续音只对合同里有明确"开始-结束"语义的事件类型开放（见 docs/combat.md §7.3）
SUSTAIN_TYPES = {"cast", "charge", "telegraph", "phase", "status", "shield", "displace"}
MIX_DEFAULTS = {
    "merge": {"windowMs": 45.0, "gainPerDouble": 0.3, "maxGain": 1.5},
    "budget": {"windowMs": 60.0, "maxVoices": 4, "maxGain": 1.3, "minScale": 0.35, "spanMs": 300.0, "spanGain": 1.8, "spanExemptPriority": 6},
    "duck": {"minPriority": 8, "belowPriority": 4, "ms": 500.0, "gain": 0.6},
    "slowmo": {"pitchExponent": 0.14, "minPitch": 0.86, "below": 0.97},
    "sustainMerge": True,
    "jitter": 0.02,
    "master": 1.0,
    # 带逐帧听者轨迹时的空间化参数（含义见 track.SPATIAL_DEFAULTS）
    "spatial": dict(SPATIAL_DEFAULTS),
    # 关键音（priority ≥ duck.minPriority）被片尾截掉超过 (1 − minFraction) 时告警
    "tail": {"minFraction": 0.5},
}


def sub_of(e):
    t = e.get("type")
    if t in ("shield", "status"):
        return e.get("op")
    if t in ("interrupt", "cancel", "despawn"):
        return e.get("reason") if t != "cancel" else e.get("kind")
    return None


def _num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def _strs(v):
    return isinstance(v, str) or (isinstance(v, list) and v and all(isinstance(x, str) for x in v))


class SoundMap:
    def __init__(self, doc, label):
        self.doc = doc
        self.label = label
        self.namespace = doc.get("namespace", "combatsfx")
        self.attenuation = doc.get("attenuation", 48.0)
        self.presets = doc.get("presets", {})
        self.sustains = doc.get("sustains", {})
        self.rules = doc.get("rules", [])
        self.mix = {}
        for k, v in MIX_DEFAULTS.items():
            got = doc.get("mix", {}).get(k)
            self.mix[k] = {**v, **got} if isinstance(v, dict) and isinstance(got, dict) else (v if got is None else got)

    def resolve(self, e, actor_of):
        """返回 (规则序号, 规则) 或 (None, None)。"""
        a = actor_of(e.get("actor"))
        tg = actor_of(e.get("target"))
        for i, r in enumerate(self.rules):
            if self._match(r.get("match", {}), e, a, tg):
                return i, r
        return None, None

    @staticmethod
    def _one(pat, value):
        if value is None:
            return False
        pats = [pat] if isinstance(pat, str) else pat
        return any(fnmatch.fnmatchcase(str(value), p) for p in pats)

    def _match(self, m, e, a, tg):
        if "type" in m and not self._one(m["type"], e.get("type")):
            return False
        if "sub" in m and not self._one(m["sub"], sub_of(e)):
            return False
        if "ability" in m and not self._one(m["ability"], e.get("ability")):
            return False
        if "fx" in m and not self._one(m["fx"], e.get("fx")):
            return False
        if "actor" in m and not self._one(m["actor"], e.get("actor")):
            return False
        if "actorRole" in m and not self._one(m["actorRole"], a.get("role") if a else None):
            return False
        if "actorTeam" in m and not self._one(m["actorTeam"], a.get("team") if a else None):
            return False
        if "targetRole" in m and not self._one(m["targetRole"], tg.get("role") if tg else None):
            return False
        for k, v in m.get("where", {}).items():
            got = e.get(k)
            if isinstance(v, list) and not isinstance(got, list):
                if got not in v:
                    return False
            elif got != v:
                return False
        for k, v in m.get("min", {}).items():
            if not _num(e.get(k)) or e[k] < v:
                return False
        for k, v in m.get("max", {}).items():
            if not _num(e.get(k)) or e[k] > v:
                return False
        return True


def validate(doc, label, instruments, sustain_kinds):
    """严格校验，一次列出全部问题。返回 (SoundMap|None, diags)。"""
    d = []

    def err(code, ptr, msg):
        d.append(Diag("error", code, f"{label}{ptr}", msg))

    if not isinstance(doc, dict):
        err("wrong_type", "", "声音映射必须是 JSON 对象")
        return None, d
    if doc.get("format") != FORMAT:
        err("unsupported_format", "/format", f"需要 format = {FORMAT}，实际 {doc.get('format')!r}")
    if doc.get("version") != 1:
        err("unsupported_version", "/version", f"只支持 version 1，实际 {doc.get('version')!r}")
    known_top = {"format", "version", "namespace", "attenuation", "presets", "sustains", "rules", "mix", "description", "notes"}
    for k in doc:
        if k not in known_top and not k.startswith("x-"):
            err("unknown_field", f"/{k}", f"未知字段 {k!r}（扩展字段请用 x- 前缀）")
    ns = doc.get("namespace", "combatsfx")
    if not isinstance(ns, str) or not ns or not all(c.islower() or c.isdigit() or c in "_-." for c in ns):
        err("invalid_value", "/namespace", "namespace 只能含小写字母、数字、_-.")
    if not _num(doc.get("attenuation", 48.0)) or doc.get("attenuation", 48.0) <= 0:
        err("invalid_value", "/attenuation", "attenuation 必须是正数")
    presets = doc.get("presets", {})
    if not isinstance(presets, dict) or not presets:
        err("missing_field", "/presets", "presets 必须是非空对象")
        presets = {}
    for name, p in presets.items():
        ptr = f"/presets/{name}"
        if not isinstance(p, dict):
            err("wrong_type", ptr, "预设必须是对象")
            continue
        if not all(c.islower() or c.isdigit() or c in "_-." for c in name):
            err("invalid_value", ptr, "预设名只能含小写字母、数字、_-.")
        if p.get("instrument") not in instruments:
            err("unknown_instrument", f"{ptr}/instrument", f"未知音色 {p.get('instrument')!r}，可用：{', '.join(sorted(instruments))}")
        v = p.get("variants", 1)
        if not isinstance(v, int) or isinstance(v, bool) or not 1 <= v <= 8:
            err("invalid_value", f"{ptr}/variants", "variants 必须是 1..8 的整数")
        if not isinstance(p.get("params", {}), dict):
            err("wrong_type", f"{ptr}/params", "params 必须是对象")
        for k in p:
            if k not in ("instrument", "params", "variants", "why"):
                err("unknown_field", f"{ptr}/{k}", f"未知字段 {k!r}")
    sustains = doc.get("sustains", {})
    if not isinstance(sustains, dict):
        err("wrong_type", "/sustains", "sustains 必须是对象")
        sustains = {}
    for name, s in sustains.items():
        ptr = f"/sustains/{name}"
        if not isinstance(s, dict) or s.get("kind") not in sustain_kinds:
            err("unknown_sustain_kind", ptr, f"持续音必须给 kind，可用：{', '.join(sorted(sustain_kinds))}")
            continue
        for k in s:
            if k not in ("kind", "params", "fadeIn", "fadeOutResolve", "fadeOutCut", "why"):
                err("unknown_field", f"{ptr}/{k}", f"未知字段 {k!r}")
    rules = doc.get("rules")
    if not isinstance(rules, list) or not rules:
        err("missing_field", "/rules", "rules 必须是非空数组")
        rules = []
    for i, r in enumerate(rules):
        ptr = f"/rules/{i}"
        if not isinstance(r, dict):
            err("wrong_type", ptr, "规则必须是对象")
            continue
        for k in r:
            if k not in RULE_KEYS:
                err("unknown_field", f"{ptr}/{k}", f"未知字段 {k!r}，可用：{', '.join(sorted(RULE_KEYS))}")
        m = r.get("match")
        if not isinstance(m, dict) or not m:
            err("missing_field", f"{ptr}/match", "match 必须是非空对象")
            m = {}
        for k, v in m.items():
            if k not in MATCH_KEYS:
                err("unknown_field", f"{ptr}/match/{k}", f"未知匹配键 {k!r}，可用：{', '.join(sorted(MATCH_KEYS))}")
            elif k in ("where",):
                if not isinstance(v, dict):
                    err("wrong_type", f"{ptr}/match/{k}", "where 必须是对象")
            elif k in ("min", "max"):
                if not isinstance(v, dict) or not all(_num(x) for x in v.values()):
                    err("wrong_type", f"{ptr}/match/{k}", f"{k} 必须是 字段→数字 的对象")
            elif not _strs(v):
                err("wrong_type", f"{ptr}/match/{k}", f"{k} 必须是字符串或非空字符串数组（支持 * 通配）")
        silent = r.get("silent") is True
        if silent and ("sound" in r or "sustain" in r):
            err("invalid_value", ptr, "silent 规则不能同时给 sound/sustain")
        if not silent and "sound" not in r and "sustain" not in r:
            err("missing_field", ptr, "规则必须给 sound、sustain 之一，或 silent: true")
        if "sound" in r and r["sound"] not in presets:
            err("unknown_preset", f"{ptr}/sound", f"引用了未定义的预设 {r['sound']!r}")
        if "sustain" in r:
            if r["sustain"] not in sustains:
                err("unknown_sustain", f"{ptr}/sustain", f"引用了未定义的持续音 {r['sustain']!r}")
            types = m.get("type")
            types = [types] if isinstance(types, str) else (types or [])
            if not types or any(t not in SUSTAIN_TYPES for t in types):
                err("sustain_type", f"{ptr}/match/type", f"持续音规则必须限定 type ⊆ {sorted(SUSTAIN_TYPES)}（这些类型在合同里有开始-结束语义）")
        for k in ("volume", "sustainVolume"):
            if k in r and (not _num(r[k]) or not 0 <= r[k] <= 1):
                err("invalid_value", f"{ptr}/{k}", f"{k} 必须在 [0,1]")
        if "pitch" in r and (not _num(r["pitch"]) or not 0.5 <= r["pitch"] <= 2):
            err("invalid_value", f"{ptr}/pitch", "pitch 必须在 [0.5,2]")
        if "at" in r and r["at"] not in AT_VALUES:
            err("invalid_value", f"{ptr}/at", f"at 必须是 {sorted(AT_VALUES)} 之一")
        if "priority" in r and (not isinstance(r["priority"], int) or isinstance(r["priority"], bool) or not 0 <= r["priority"] <= 10):
            err("invalid_value", f"{ptr}/priority", "priority 必须是 0..10 的整数")
        if "cooldownMs" in r and (not _num(r["cooldownMs"]) or r["cooldownMs"] < 0):
            err("invalid_value", f"{ptr}/cooldownMs", "cooldownMs 必须 ≥ 0")
        if "fatigue" in r:
            f = r["fatigue"]
            if not isinstance(f, dict) or not _num(f.get("ms")) or not _num(f.get("gain")) or not 0 < f["gain"] <= 1:
                err("invalid_value", f"{ptr}/fatigue", "fatigue 必须是 {ms: >0, gain: (0,1]}")
    mix = doc.get("mix", {})
    if not isinstance(mix, dict):
        err("wrong_type", "/mix", "mix 必须是对象")
    else:
        for k, v in mix.items():
            if k not in MIX_DEFAULTS:
                err("unknown_field", f"/mix/{k}", f"未知字段 {k!r}，可用：{', '.join(MIX_DEFAULTS)}")
            elif isinstance(MIX_DEFAULTS[k], dict):
                if not isinstance(v, dict):
                    err("wrong_type", f"/mix/{k}", "必须是对象")
                    continue
                for kk, vv in v.items():
                    if kk not in MIX_DEFAULTS[k]:
                        err("unknown_field", f"/mix/{k}/{kk}", f"未知字段 {kk!r}")
                    elif not _num(vv):
                        err("wrong_type", f"/mix/{k}/{kk}", "必须是数字")
            elif k == "sustainMerge" and not isinstance(v, bool):
                err("wrong_type", f"/mix/{k}", "必须是布尔值")
            elif k in ("jitter", "master") and (not _num(v) or v < 0 or (k == "jitter" and v > 0.2) or (k == "master" and not 0 < v <= 4)):
                err("invalid_value", f"/mix/{k}", "jitter ∈ [0,0.2]，master ∈ (0,4]")
        ranges = {("spatial", "refDistance"): (1e-3, 1e6), ("spatial", "minAttenuation"): (0.0, 0.99), ("spatial", "keyMinAttenuation"): (0.0, 0.99),
                  ("spatial", "panWidth"): (0.0, 1.0), ("spatial", "keyPanWidth"): (0.0, 1.0), ("tail", "minFraction"): (0.0, 1.0)}
        for (k, kk), (lo, hi) in ranges.items():
            v = mix.get(k, {}).get(kk) if isinstance(mix.get(k), dict) else None
            if _num(v) and not lo <= v <= hi:
                err("invalid_value", f"/mix/{k}/{kk}", f"{kk} 必须在 [{lo}, {hi}]")
    if any(x.severity == "error" for x in d):
        return None, d
    return SoundMap(doc, label), d
