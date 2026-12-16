"""Assertions shared by the live runner and its negative tests."""
import re
from collections import Counter
from itertools import zip_longest

from live_project import require

TICK_TOLERANCE = 2
HEALTH_TOLERANCE = 0.01


def fields(lines):
    result = {}
    for line in lines:
        match = re.match(r"^\[\d\d:\d\d:\d\d\] \[Server thread/INFO\]: (\w+): (.*)$", line)
        if match:
            key, value = match.groups()
            require(key not in result, f"控制台字段重复 {key}")
            result[key] = value
    return result


def check_outcomes(status, exported, replay):
    for key in ("winner", "reason", "durationTicks", "digest"):
        require(status[key] == exported[key] == replay[key], f"实机状态、导出结算与回放不符 {key}")


def residue(state, session):
    import json
    for key in ("owned", "orphansBySession"):
        require(json.loads(state[key]) == {}, f"仍有残留 {key}")
    for key in ("orphans", "liveDisplays", "liveInteractions", "activeBossBars", "fxActive",
                "activeTasks", "chunkTicketsHeld"):
        require(state[key] == "0", f"残留计数异常 {key}")
    sessions = json.loads(state["sessions"])
    require(session in sessions and state["taskCancelled"] == "true", "缺少已回收会话")
    for row in sessions.values():
        require(row["state"] == "closed" and row["taskCancelled"] is True, "会话或任务仍在运行")
        for key in ("liveEntities", "liveDisplays", "liveInteractions", "activeBossBars",
                    "residualAfterCleanup", "fxActive", "platesHiddenFromSelf", "lostVisuals"):
            require(row[key] == 0, f"会话回收失败 {key}")


def inventory(data):
    slots = data["slots"]
    require(len(slots) >= 36, "背包快照不完整")
    totals = Counter()
    for slot in slots:
        if slot["hasStack"]:
            totals[slot["item"]["type"]] += slot["item"]["count"]
    return totals


def rewards(table, before, after):
    require(not before and after, "奖励必须来自空背包开局后的实际新增")
    # Enumerate the reachable inventories. Chance entries are rolled once;
    # weighted entries are sampled with replacement for each pool roll.
    def amounts(entry):
        n = entry["item"].get("amount", 1)
        return [n] if isinstance(n, int) else range(n["min"], n["max"] + 1)

    def add(states, entries):
        result = set()
        for state in states:
            for e in entries:
                k = e["item"]["material"]
                for n in amounts(e):
                    next_state = Counter(dict(state))
                    next_state[k] += n
                    if next_state <= after:
                        result.add(tuple(sorted(next_state.items())))
        return result

    states, pool = {()}, []
    for e in table["entries"]:
        if e["mode"] == "weighted":
            pool.append(e)
        elif e["chance"] > 0:
            states = add(states, [e]) | (states if e["chance"] < 1 else set())
    target = tuple(sorted(after.items()))
    rolls = table.get("rolls", {"min": 1, "max": 1}) if pool else {"min": 0, "max": 0}
    for i in range(rolls["max"] + 1):
        if i >= rolls["min"] and target in states:
            return
        states = add(states, pool)
        if not states:
            break
    raise ValueError(f"掉落表不可能得到背包内容 {dict(after)}")


def health(full, hurt, damage):
    require(full["health"] == full["maxHealth"] == hurt["maxHealth"] == 20, "玩家没有满血入场")
    require(all(not x["isDead"] and x["absorption"] == 0 and not x["onDeathScreen"] for x in [full, hurt]),
            "玩家死亡或有额外吸收")
    require(abs(full["health"] - hurt["health"] - damage) <= HEALTH_TOLERANCE, "客户端实测掉血不符")


def validate_inputs(sidecar, inputs, live):
    rerun = sidecar["rerun"]
    counts = rerun["inputs"]
    require(sidecar["pureAuto"] == (not live) and rerun["mode"] == ("external" if live else "auto"),
            "外部输入模式不符")
    require(rerun["end"] == "natural" and sidecar["result"] == "finished", "导出不是自然结算")
    require(counts["skipped"] == counts["unprocessedAtStop"] == 0 and counts["total"] == len(inputs),
            "有输入被跳过、截断或遗漏")
    if not live:
        require(inputs == [] and sidecar["externalInputs"] == 0, "自动对照局混入外部输入")
        return
    require(all(i["actor"] == "tester" and i["kind"] in ("director", "pose", "external_damage")
                for i in inputs), "录入了非玩家动作")
    controls = [i for i in inputs if i["kind"] == "director"]
    attacks = [i for i in inputs if i["kind"] == "external_damage"]
    poses = [i for i in inputs if i["kind"] == "pose"]
    require(len(controls) == counts["director"] == 1 and controls[0]["op"] == "control"
            and controls[0]["control"] == "scripted", "玩家没有单独接管，或有额外导演输入")
    require(len(poses) == counts["poses"] > 0 and len(attacks) == counts["actor"] > 0, "缺少位姿或真实攻击")
    require(all(i["target"] == "boss" and i["note"] == "player#1:melee" and i["amount"] > 0
                for i in attacks), "非玩家近战输入")
    require(sidecar["externalInputs"] == len(attacks) + 1 and rerun["players"] == ["player#1"],
            "外部动作数量或玩家来源不符")
    require(any(e["op"] == "take" and e["detail"] == "pose/scripted" and e["actor"] == "tester"
                for e in sidecar["controlHistory"]), "未录到真实玩家位姿接管")


def live_events(replay, inputs, case, info, damage):
    events = replay["events"]
    triggers = [e for e in events if e["type"] == case["stage"] and e.get("actor") == "boss"
                and e.get("ability") == case["skill"] and e.get("fx") == info["key"]]
    hits = [e for e in events if e["type"] == "hit" and e["target"] == "tester"]
    require(len(triggers) == len(hits) == 1 and hits[0]["actor"] == "boss" and
            hits[0]["ability"] == case["skill"] and hits[0]["amount"] == damage
            and hits[0]["hp"] == 20 - damage, "技能事件或伤害与客户端记录不符")
    melee = [(e["tick"], e["amount"]) for e in events if e["type"] == "hit" and e["target"] == "boss"
             and e["actor"] == "tester" and e["ability"] == "external_attack"]
    require(melee and melee[0][0] > hits[0]["tick"] and melee == [
        (i["tick"], i["amount"]) for i in inputs if i["kind"] == "external_damage"], "真实攻击和伤害没有逐项对应")
    require(any(e["type"] == "death" and e["actor"] == "boss" and e["by"] == "tester"
                and e["ability"] == "external_attack" and e["tick"] == melee[-1][0] for e in events),
            "Boss 没有被玩家真实攻击击杀")
    return triggers[0]["tick"]


def compare(paper, offline):
    """Retain the first divergence even when winner/digest happen to match."""
    differences, result = [], {}
    for replay in (paper, offline):
        require(replay["format"] == "studio.replay" and replay["seed"] == 7, "回放格式或种子错误")
        require(len(replay["frames"]) == replay["durationTicks"] == replay["summary"]["durationTicks"] > 0,
                "回放时长与帧数不一致")
        require(re.fullmatch("[0-9a-f]{16}", replay["summary"]["digest"]), "摘要无效")
    for key in ("winner", "reason", "digest"):
        a, b = paper["summary"][key], offline["summary"][key]
        result[key] = [a, b]
        if a != b:
            differences.append({"tick": paper["durationTicks"], "field": key, "paper": a, "offline": b})
    for kind, keys in [("phase", ("actor", "from", "phase")), ("cast", ("actor", "ability"))]:
        def sequence(replay):
            return [(e["tick"], *(e[k] for k in keys)) for e in replay["events"] if e["type"] == kind]
        left, right = sequence(paper), sequence(offline)
        require(left and right, f"缺少 {kind} 事件")
        result[kind] = {"paper": left, "offline": right}
        for a, b in zip_longest(left, right):
            if not a or not b or a[1:] != b[1:] or abs(a[0] - b[0]) > TICK_TOLERANCE:
                differences.append({"tick": min(x[0] for x in (a, b) if x), "field": kind, "paper": a, "offline": b})
                break
    for key in ("frames", "events", "checkpoints"):
        for a, b in zip_longest(paper[key], offline[key]):
            if a != b:
                differences.append({"tick": min(x["tick"] for x in (a, b) if x),
                                    "field": key, "paper": a, "offline": b})
                break
    result["firstDifference"] = min(differences, key=lambda d: d["tick"], default=None)
    result["ticks"] = [paper["durationTicks"], offline["durationTicks"]]
    return result
