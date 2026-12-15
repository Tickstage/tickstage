"""战斗事件 → 声音计划（一次性 cue + 持续音实例）。纯函数：同样输入得到同样计划。

时间一律用"视频时间"：事件起点 = 导演报告里该事件的 frame / fps（即视觉第一次出现的那一帧）。
持续音的起止 tick 经复刻的 TimeMap 换成帧；片段外的部分裁掉，片段开始前已在进行的持续音从中段进入。
"""

import hashlib
import math

from .mapping import sub_of

TICK_RATE = 20.0


def finite_num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def h01(*parts):
    """确定性 [0,1) 哈希。"""
    d = hashlib.sha256("|".join(str(p) for p in parts).encode()).digest()
    return int.from_bytes(d[:8], "big") / 2 ** 64


class World:
    """回放查询：演员信息与某 tick 的位置。"""

    def __init__(self, replay):
        self.actors = {a["id"]: a for a in replay["actors"] if isinstance(a, dict) and "id" in a}
        self.frames = replay["frames"]
        self._pos = {}

    def actor(self, aid):
        return self.actors.get(aid) if aid else None

    def pos(self, aid, tick):
        if not aid:
            return None
        t = int(round(tick))
        key = (aid, t)
        if key in self._pos:
            return self._pos[key]
        p = None
        for tt in (t, t - 1, t + 1):
            if 0 <= tt < len(self.frames):
                fr = self.frames[tt]
                for a in fr.get("actors", []) if isinstance(fr, dict) else []:
                    if a.get("id") == aid and isinstance(a.get("pos"), list) and len(a["pos"]) == 3:
                        p = [float(x) for x in a["pos"]]
                        break
            if p:
                break
        self._pos[key] = p
        return p


def event_position(e, at, world):
    """返回 (位置, 来源)。at: auto|pos|actor|target|center（显式居中，不给位置）。"""
    if at == "center":
        return None, "center"
    order = {"pos": ["pos"], "actor": ["actor"], "target": ["target", "actor"],
             "auto": ["pos", "target", "actor"] if e.get("type") in ("hit", "heal") else ["pos", "actor", "target"]}[at]
    if e.get("type") in ("hit", "heal") and at == "auto":
        order = ["target", "pos", "actor"]
    for src in order:
        if src == "pos" and isinstance(e.get("pos"), list) and len(e["pos"]) == 3:
            return [float(x) for x in e["pos"]], "event.pos"
        if src in ("actor", "target"):
            p = world.pos(e.get(src), e["tick"])
            if p:
                return [p[0], p[1] + 1.0, p[2]], f"frames.{src}"
    return None, "none"


# ---------------------------------------------------------------- 持续音的起止配对（合同语义，与技能名无关）


def sustain_span(i, e, events, by_actor_after):
    """返回 (endTick, endKind, nominalTicks)。endKind: resolve（正常结算）/ cut（打断、取消、死亡）/ expire。"""
    t = e["tick"]
    typ = e["type"]
    if typ in ("cast", "charge"):
        nominal = float(e.get("windup") or 0) if typ == "cast" else float(e.get("duration") or 0)
        cap = t + max(float(e.get("duration") or 0), nominal) + 2.0
        for j in by_actor_after(e.get("actor"), i):
            f = events[j]
            if f["tick"] > cap:
                break
            ft = f["type"]
            same = f.get("ability") == e.get("ability")
            if typ == "cast" and ft == "charge" and same:
                return f["tick"], "handoff", nominal
            if ft == "release" and same:
                return f["tick"], "resolve", nominal
            if ft == "interrupt" and same:
                return f["tick"], "cut", nominal
            if ft in ("cast",) and f["tick"] > t:
                return f["tick"], "cut", nominal
            if ft in ("death", "despawn"):
                return f["tick"], "cut", nominal
        return min(cap, t + nominal if nominal > 0 else cap), "expire", nominal
    if typ == "telegraph":
        dur = float(e.get("duration") or 0)
        tid = e.get("id")
        for f in events[i + 1:]:
            if f["tick"] > t + dur + 1:
                break
            if f["type"] == "area" and f.get("id") == tid and tid is not None:
                return f["tick"], "resolve", dur
            if f["type"] == "cancel" and f.get("kind") == "telegraph" and f.get("ref") == tid and tid is not None:
                return f["tick"], "cut", dur
        return t + dur, "expire", dur
    dur = float(e.get("duration") or 0)
    if typ in ("status", "shield"):
        # 持有者：apply/gain/refresh/break 的 target，expire/remove 的 actor（合同 §7.3：到期和移除类事件的 actor 是持有者）
        def holder(f):
            if f["type"] in ("status", "shield") and f.get("op") in ("expire", "remove"):
                return f.get("actor")
            return f.get("target") or f.get("actor")
        h = holder(e)
        end = t + dur if dur > 0 else math.inf
        for f in events[i + 1:]:
            if f["tick"] > end + 1:
                break
            ft = f["type"]
            if ft in ("death", "despawn") and f.get("actor") == h:
                return f["tick"], "cut", dur
            if ft != typ or holder(f) != h or (typ == "status" and f.get("status") != e.get("status")):
                continue
            op = f.get("op")
            if op == "refresh":
                if finite_num(f.get("duration")):
                    end = f["tick"] + float(f["duration"])
            elif op in ("break", "remove"):
                return f["tick"], "cut", dur
            elif op == "expire":
                return f["tick"], "expire", dur
            elif op in ("apply", "gain"):
                return f["tick"], "cut", dur  # 被新实例顶替
        return (end if math.isfinite(end) else t), "expire", dur
    if typ in ("phase", "displace"):
        for j in by_actor_after(e.get("actor"), i):
            f = events[j]
            if f["tick"] > t + dur:
                break
            if f["type"] in ("death", "despawn"):
                return f["tick"], "cut", dur
        return t + dur, "expire", dur
    return t, "expire", 0.0


class Planner:
    def __init__(self, inputs, smap, listener):
        self.inp = inputs
        self.m = smap
        self.tm = inputs.timemap
        self.world = World(inputs.replay)
        self.events = inputs.replay["events"]
        self.listener = listener  # {"mode": "centered"|"static", ...}
        self._by_actor = {}
        for j, e in enumerate(self.events):
            self._by_actor.setdefault(e.get("actor"), []).append(j)

    def by_actor_after(self, aid, i):
        lst = self._by_actor.get(aid, [])
        lo, hi = 0, len(lst)
        while lo < hi:
            mid = (lo + hi) // 2
            if lst[mid] <= i:
                lo = mid + 1
            else:
                hi = mid
        return lst[lo:]

    def run(self):
        tm, m = self.tm, self.m
        fps = tm.fps
        video_end = tm.frames / fps
        events = self.events
        in_range = set(self.inp.in_range)
        records = {}  # 区间内每个事件一条
        coverage = {}
        unknown = {}
        oneshots = []
        sustains = []

        def cov(key, field):
            c = coverage.setdefault(key, {"events": 0, "voiced": 0, "silent": 0, "unknown": 0})
            c["events"] += 1
            c[field] += 1

        for i, e in enumerate(events):
            inside = i in in_range
            ri, rule = m.resolve(e, self.world.actor)
            sub = sub_of(e)
            key = e["type"] + (f".{sub}" if sub else "")
            if not inside:
                # 片段外：只关心"在片段开始前起、跨进片段"的持续音
                if rule and rule.get("sustain") and e["tick"] < tm.from_tick:
                    s = self._sustain(i, e, ri, rule, video_end, before_range=True)
                    if s:
                        sustains.append(s)
                continue
            frame = tm.frame_of(float(e["tick"]))
            rec = {"index": i, "tick": e["tick"], "type": e["type"], "sub": sub, "actor": e.get("actor"), "ability": e.get("ability"),
                   "frame": frame, "rule": ri, "outcome": []}
            records[i] = rec
            if rule is None:
                cov(key, "unknown")
                ak = (self.world.actor(e.get("actor")) or {}).get("role")
                uk = f"{key} ability={e.get('ability')} actorRole={ak}"
                u = unknown.setdefault(uk, {"key": uk, "count": 0, "firstTick": e["tick"], "events": []})
                u["count"] += 1
                if len(u["events"]) < 5:
                    u["events"].append(i)
                rec["status"] = "unknown"
                continue
            if rule.get("silent"):
                cov(key, "silent")
                rec["status"] = "silent"
                continue
            cov(key, "voiced")
            if frame is None:
                # 区间内但晚于最后一帧（片尾延长之外的最后零点几 tick）
                rec["status"] = "after_last_frame"
                continue
            if rule.get("sound"):
                pos, src = event_position(e, rule.get("at", "auto"), self.world)
                oneshots.append({
                    "kind": "oneshot", "preset": rule["sound"], "frame": frame, "t": frame / fps, "events": [i], "lead": i,
                    "gain": float(rule.get("volume", 0.6)), "basePitch": float(rule.get("pitch", 1.0)),
                    "priority": int(rule.get("priority", 3)), "cooldownMs": float(rule.get("cooldownMs", 0)),
                    "fatigue": rule.get("fatigue"), "pos": pos, "posSource": src, "rule": ri, "notes": [],
                })
                rec["outcome"].append("oneshot")
            if rule.get("sustain"):
                s = self._sustain(i, e, ri, rule, video_end, before_range=False)
                if s:
                    sustains.append(s)
                    rec["outcome"].append("sustain")
                else:
                    rec["outcome"].append("sustain_zero_length")
            rec["status"] = "voiced" if rec["outcome"] and rec["outcome"] != ["sustain_zero_length"] else "zero_length"

        stats = {"merged": 0, "cooldown": 0, "budgetDropped": 0, "budgetScaled": 0, "fatigued": 0, "ducked": 0,
                 "slowmoPitched": 0, "gainClamped": 0, "spanScaled": 0}
        cues = self._shape_oneshots(oneshots, records, stats)
        sus = self._shape_sustains(sustains, records, stats)
        return {"records": records, "coverage": coverage, "unknown": sorted(unknown.values(), key=lambda u: -u["count"]),
                "cues": cues, "sustains": sus, "stats": stats}

    # ------------------------------------------------------------ 持续音

    def _sustain(self, i, e, ri, rule, video_end, before_range):
        tm = self.tm
        t0 = float(e["tick"])
        t1, end_kind, nominal = sustain_span(i, e, self.events, self.by_actor_after)
        if t1 <= t0:
            return None
        if t1 < tm.from_tick:
            return None
        f0 = tm.frame_of(t0) if t0 >= tm.from_tick else None
        v0 = f0 / tm.fps if f0 is not None else (t0 - tm.from_tick) / TICK_RATE  # 片段前的部分按原速外推，反正会被裁掉
        f1 = tm.frame_of(t1)
        if f1 is None or t1 > tm.to_tick:
            v1, end_kind_eff = video_end, "range_end"
        else:
            v1, end_kind_eff = f1 / tm.fps, end_kind
        vs = max(0.0, v0)
        if v1 - vs < 1.0 / tm.fps * 0.5:
            return None
        pos, src = event_position(e, rule.get("at", "auto"), self.world)
        name = rule["sustain"]
        spec = self.m.sustains[name]
        # 进度：每 10 ms 一个点，按 TimeMap 把视频时间换回 tick，再除以名义时长
        steps = int(math.ceil((v1 - vs) / 0.01)) + 2
        nom = nominal if nominal > 0 else max(1.0, t1 - t0)
        prog = []
        for k in range(steps):
            tk = tm.tick_at_seconds(vs + k * 0.01)
            prog.append(round(min(1.0, max(0.0, (tk - t0) / nom)), 4))
        return {
            "kind": "sustain", "name": name, "spec": spec, "event": i, "events": [i], "t0Tick": t0, "t1Tick": t1, "nominalTicks": nom,
            "endKind": end_kind_eff, "contractEnd": end_kind, "v0": vs, "v1": v1, "enteredMidway": v0 < 0, "beforeRange": before_range,
            "gain": float(rule.get("sustainVolume", rule.get("volume", 0.5))), "priority": int(rule.get("priority", 3)),
            "pos": pos, "posSource": src, "rule": ri, "progress": prog, "frame0": f0,
        }

    def _shape_sustains(self, sus, records, stats):
        sus.sort(key=lambda s: (s["v0"], s["name"], s["event"]))
        out = []
        if self.m.mix["sustainMerge"]:
            for s in sus:
                prev = next((p for p in reversed(out) if p["name"] == s["name"] and abs(p["v0"] - s["v0"]) < 1e-9), None)
                if prev is not None:
                    prev["events"].append(s["event"])
                    if s["v1"] > prev["v1"]:
                        prev["v1"], prev["endKind"], prev["progress"] = s["v1"], s["endKind"], s["progress"]
                    stats["merged"] += 1
                    if s["event"] in records:
                        records[s["event"]]["outcome"].append(f"sustain_merged_into:{prev['event']}")
                    continue
                out.append(s)
        else:
            out = sus
        mg = self.m.mix["merge"]
        for s in out:
            n = len(s["events"])
            s["gain"] = min(1.0, s["gain"] * min(mg["maxGain"], 1 + mg["gainPerDouble"] * math.log2(n)))
        return out

    # ------------------------------------------------------------ 一次性音：合并、冷却、疲劳、预算、闪避、慢放

    def _shape_oneshots(self, cues, records, stats):
        tm, mix = self.tm, self.m.mix
        cues.sort(key=lambda c: (c["t"], -c["priority"], c["lead"]))
        mg = mix["merge"]
        kept = []
        last = {}  # preset -> 最近一个保留的 cue
        for c in cues:
            p = last.get(c["preset"])
            if p is not None:
                gap_ms = (c["t"] - p["t"]) * 1000.0
                if gap_ms <= mg["windowMs"]:
                    p["events"].append(c["lead"])
                    p["priority"] = max(p["priority"], c["priority"])
                    stats["merged"] += 1
                    records[c["lead"]]["status"] = "merged"
                    records[c["lead"]]["mergedInto"] = p["lead"]
                    continue
                if c["cooldownMs"] and gap_ms < c["cooldownMs"]:
                    stats["cooldown"] += 1
                    records[c["lead"]]["status"] = "dropped_cooldown"
                    records[c["lead"]]["suppressedBy"] = p["lead"]
                    continue
                f = c["fatigue"]
                if f and gap_ms < f["ms"]:
                    c["gain"] *= f["gain"]
                    c["notes"].append(f"fatigue×{f['gain']}")
                    stats["fatigued"] += 1
            kept.append(c)
            last[c["preset"]] = c
        for c in kept:
            n = len(c["events"])
            if n > 1:
                c["gain"] *= min(mg["maxGain"], 1 + mg["gainPerDouble"] * math.log2(n))
                c["notes"].append(f"merged×{n}")
        # 时间窗预算：同窗内最多 maxVoices 个，总增益不超过 maxGain（优先级低的先让）
        bd = mix["budget"]
        win = bd["windowMs"] / 1000.0
        buckets = {}
        for c in kept:
            buckets.setdefault(int(c["t"] // win), []).append(c)
        dropped = set()
        for _, group in sorted(buckets.items()):
            group.sort(key=lambda c: (-c["priority"], -c["gain"], c["lead"]))
            for c in group[int(bd["maxVoices"]):]:
                dropped.add(id(c))
                stats["budgetDropped"] += 1
                for ev in c["events"]:
                    records[ev]["status"] = "dropped_budget"
            live = [c for c in group if id(c) not in dropped]
            total = sum(c["gain"] for c in live)
            if total > bd["maxGain"] and len(live) > 1:
                # 关键事件（死亡、转阶段……priority ≥ duck.minPriority）不让路，且至少保住最响的一个；其余按比例让出空间
                guard = mix["duck"]["minPriority"]
                protected = [c for c in live if c["priority"] >= guard] or live[:1]
                yielding = [c for c in live if c not in protected]
                rest = sum(c["gain"] for c in yielding)
                room = max(0.0, bd["maxGain"] - sum(c["gain"] for c in protected))
                k = max(bd["minScale"], room / rest) if rest > 0 else 1.0
                if k < 1.0:
                    for c in yielding:
                        c["gain"] *= k
                        c["notes"].append(f"budget×{k:.2f}")
                        stats["budgetScaled"] += 1
        kept = [c for c in kept if id(c) not in dropped]
        # 滑动窗响度预算：密集段里尾音会跨窗累积，次要的 cue 按剩余空间让路（重要的 cue 豁免）
        span = bd["spanMs"] / 1000.0
        recent = []
        for c in kept:
            recent = [x for x in recent if c["t"] - x["t"] < span]
            used = sum(x["gain"] for x in recent)
            if c["priority"] < bd["spanExemptPriority"] and used + c["gain"] > bd["spanGain"]:
                k = max(bd["minScale"], (bd["spanGain"] - used) / c["gain"]) if c["gain"] > 0 else 1.0
                if k < 1.0:
                    c["gain"] *= k
                    c["notes"].append(f"span×{k:.2f}")
                    stats["spanScaled"] += 1
            recent.append(c)
        # 闪避：死亡、转阶段这类高优先级 cue 之后的一小段，低优先级 cue 让路
        dk = mix["duck"]
        heads = [c["t"] for c in kept if c["priority"] >= dk["minPriority"]]
        if heads:
            for c in kept:
                if c["priority"] <= dk["belowPriority"] and any(0 <= c["t"] - h <= dk["ms"] / 1000.0 for h in heads):
                    c["gain"] *= dk["gain"]
                    c["notes"].append(f"duck×{dk['gain']}")
                    stats["ducked"] += 1
        # 慢放：一次性音不拉伸（会糊），只轻微降调以配合画面；抖动避免机枪感
        sm = mix["slowmo"]
        for c in kept:
            rate = tm.rate_at_frame(c["frame"])
            c["rate"] = round(rate, 4)
            pitch = c["basePitch"] * (1 + mix["jitter"] * (2 * h01("pitch", c["lead"]) - 1))
            if rate < sm["below"]:
                f = min(1.0, max(sm["minPitch"], rate ** sm["pitchExponent"]))
                pitch *= f
                c["notes"].append(f"slowmo×{f:.3f}")
                stats["slowmoPitched"] += 1
            c["pitch"] = round(min(2.0, max(0.5, pitch)), 5)
            if c["gain"] > 1.0:
                c["gain"] = 1.0
                stats["gainClamped"] += 1
            c["gain"] = round(c["gain"], 5)
        return kept
