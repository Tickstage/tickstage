"""关键音被片尾截断的定位告警。

关键音 = priority ≥ mix.duck.minPriority 的一次性 cue（判据只看映射数据，不看预设名或技能名）。
视频在它之后只剩 R 秒、而它自然长 L 秒时，R < tail.minFraction × L 就告警，并用复刻的 TimeMap
算出"导演 range.toTick 至少再加多少 tick"才能放完——只建议延长停留帧，不改事件时间，也不补造声音。
"""

import math

from .errors import Diag
from .timemap import TimeMap

MAX_EXTRA_TICKS = 20 * 60  # 只在 1 分钟（回放时间）内找；更长说明不是"补停留"能解决的问题


def _extra_ticks(tm, tick, need_seconds):
    """最少把 toTick 延长多少 tick，事件帧之后才有 need_seconds 秒视频。同一套 segments、同一规则。"""
    def ok(n):
        t2 = TimeMap(tm.from_tick, tm.to_tick + n, tm.fps, tm.tick_rate, tm.segments, tm.rule)
        f = t2.frame_of(tick)
        return f is not None and t2.frames / t2.fps - f / t2.fps >= need_seconds - 1e-9
    if not ok(MAX_EXTRA_TICKS):
        return None
    lo, hi = 0, MAX_EXTRA_TICKS
    while lo < hi:  # 视频时长随 toTick 单调不减
        mid = (lo + hi) // 2
        if ok(mid):
            hi = mid
        else:
            lo = mid + 1
    return lo


def key_tail(plan, inputs, smap, length_of):
    """length_of(cue) → 该 cue 的自然时长（秒，已含音高）。返回 (diags, rows)。"""
    tm = inputs.timemap
    key_pri = smap.mix["duck"]["minPriority"]
    min_frac = smap.mix["tail"]["minFraction"]
    end = tm.frames / tm.fps
    duration = inputs.replay.get("durationTicks")
    tail_req = (inputs.report.get("request") or {}).get("tailTicks")
    rows, diags = [], []
    events = inputs.replay["events"]
    for c in plan["cues"]:
        if c["priority"] < key_pri:
            continue
        L = length_of(c)
        if not L:
            continue
        R = max(0.0, end - c["t"])
        if R >= min_frac * L:
            continue
        lead = events[c["lead"]]
        need_full = _extra_ticks(tm, float(lead["tick"]), L)
        need_min = _extra_ticks(tm, float(lead["tick"]), min_frac * L)
        row = {"cue": f"c{c['lead']}", "preset": c["preset"], "events": c["events"], "tick": lead["tick"], "frame": c["frame"],
               "seconds": round(c["t"], 4), "keptSeconds": round(R, 4), "naturalSeconds": round(L, 4),
               "keptFraction": round(R / L, 4), "toTick": tm.to_tick,
               "suggestExtraTicks": need_full, "suggestToTick": None if need_full is None else tm.to_tick + need_full,
               "minExtraTicks": need_min}
        rows.append(row)
    for e_i, rec in sorted(plan["records"].items()):
        # 区间内、但晚于最后一帧的关键事件：画面上根本没有它的帧
        if rec["status"] != "after_last_frame":
            continue
        ri = rec.get("rule")
        rule = smap.rules[ri] if ri is not None else {}
        if int(rule.get("priority", 3)) >= key_pri and rule.get("sound"):
            L = length_of({"preset": rule["sound"], "pitch": float(rule.get("pitch", 1.0)), "lead": None})
            need = _extra_ticks(tm, float(rec["tick"]), L)
            rows.append({"cue": None, "preset": rule["sound"], "events": [e_i], "tick": rec["tick"], "frame": None, "seconds": None,
                         "keptSeconds": 0.0, "naturalSeconds": round(L, 4), "keptFraction": 0.0, "toTick": tm.to_tick,
                         "suggestExtraTicks": need, "suggestToTick": None if need is None else tm.to_tick + need,
                         "minExtraTicks": _extra_ticks(tm, float(rec["tick"]), min_frac * L)})
    for r in rows:
        ev = ", ".join(f"#{i}" for i in r["events"][:4])
        if r["suggestExtraTicks"] is None:
            fix = f"在 {MAX_EXTRA_TICKS} tick 内延长都放不完，属于片段截取本身的取舍"
        else:
            to = tm.to_tick + r["suggestExtraTicks"]
            fix = f"把导演 range.toTick 从 {tm.to_tick:g} 提到 ≥ {to:g}（+{r['suggestExtraTicks']} tick 停留帧"
            if r.get("minExtraTicks") is not None:
                fix += f"；至少 +{r['minExtraTicks']} 才能放出 {min_frac:.0%}"
            fix += "）"
            if isinstance(duration, (int, float)) and to > duration:
                fix += (f"；回放在 tick {duration:g} 结束，超出部分是导演层的停留帧，range 会被钳到 回放时长 + tailTicks"
                        f"（{'当前 tailTicks = ' + format(tail_req, 'g') if tail_req is not None else '请求未设 tailTicks，用导演层默认值'}）："
                        f"出片后 range.toTick 若没到 {to:g}，再设 tailTicks ≥ {math.ceil(to - duration)}")
        if r["cue"] is None:
            msg = f"关键事件 {ev}（tick {r['tick']}，{r['preset']}）晚于最后一帧，画面和声音里都没有它；{fix}。不改事件时间、不补造声音"
        else:
            msg = (f"关键音 {r['preset']}（事件 {ev}，tick {r['tick']}，帧 {r['frame']}）离片尾只剩 {r['keptSeconds'] * 1000:.0f} ms，"
                   f"自然长 {r['naturalSeconds']:.2f} s，只放出 {r['keptFraction']:.0%}；{fix}。不改事件时间、不补造声音")
        diags.append(Diag("warning", "key_cue_truncated", f"events/{r['events'][0]}", msg))
    return diags, rows
