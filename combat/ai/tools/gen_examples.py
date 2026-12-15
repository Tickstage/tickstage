"""生成 examples/ai 下的原创示例（水晶巨灵两阶段试炼）。手改 JSON 也可以，这个脚本只是起点。"""
import json, os, sys

OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), '..', '..', '..', 'examples', 'ai')
P = os.path.join(OUT, 'profiles')
os.makedirs(P, exist_ok=True)

def dump(path, obj):
    with open(path, 'w', encoding='utf-8') as f:
        json.dump(obj, f, ensure_ascii=False, indent=2)
        f.write('\n')

def lin(lo, hi):
    return {"range": [lo, hi]}

def cons(name, inp, lo=0, hi=1, curve=None, missing=None):
    c = {"name": name, "input": inp, "range": [lo, hi]}
    if curve: c["curve"] = curve
    if missing is not None: c["missing"] = missing
    return c

INV = {"type": "inverse"}
STEP = lambda t, b, a: {"type": "step", "threshold": t, "below": b, "above": a}
PTS = lambda *pts: {"type": "points", "points": [list(p) for p in pts]}

def evade(weight):
    return {"id": "evade_hazard", "weight": weight, "targets": "none",
            "action": {"type": "move", "mode": "escape"},
            "conditions": [{"fact": "self.inDanger", "op": ">", "value": 0.5}],
            "considerations": [cons("危险紧迫度", "self.dangerUrgency", 0, 1, PTS((0, 0.6), (1, 1)))],
            "tags": ["survival"]}

HOLD = {"id": "hold", "weight": 0.03, "targets": "none", "action": {"type": "idle", "reason": "nothing_better"}}

def profile(pid, role, level, options, **kw):
    d = {"format": "studio.combat.ai.profile", "version": 1, "id": pid, "role": role, "skillLevel": level}
    d.update(kw)
    d["options"] = options
    return d

guardian = profile("guardian-standard", "guardian", "veteran", [
    {"id": "taunt_boss", "weight": 2.4, "targets": "boss", "action": {"type": "cast", "skill": "provoke"},
     "conditions": [{"skillReady": True}, {"duty": "tank"}, {"targetVisible": True}, {"inRange": True}],
     "considerations": [cons("Boss 正在打别人", "target.targetingAlly", 0, 1, STEP(0.5, 0.25, 1.0)),
                        cons("我在仇恨表上", "target.targetingSelf", 0, 1, INV)]},
    {"id": "taunt_add", "weight": 2.0, "targets": "adds", "action": {"type": "cast", "skill": "provoke"},
     "conditions": [{"skillReady": True}, {"targetVisible": True}, {"inRange": True},
                    {"fact": "target.targetingAlly", "op": ">", "value": 0.5}],
     "considerations": [cons("小怪离我", "target.distance", 0, 8, INV)]},
    {"id": "strike", "weight": 1.0, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "bulwark_strike"},
     "conditions": [{"skillReady": True}, {"inRange": True}],
     "considerations": [cons("集火目标", "target.isFocus", 0, 1, PTS((0, 0.7), (1, 1)))]},
    {"id": "shield_ally", "weight": 1.6, "targets": "alliesAndSelf", "action": {"type": "cast", "skill": "aegis"},
     "claim": "shield:{target}", "claimTtlTicks": 40,
     "conditions": [{"skillReady": True}, {"fact": "target.hpRatio", "op": "<", "value": 0.65},
                    {"notClaimed": "shield:{target}"}, {"inRange": True}],
     "considerations": [cons("缺血", "target.missingHpRatio", 0.3, 0.9)]},
    {"id": "engage_boss", "weight": 1.3, "targets": "boss",
     "action": {"type": "move", "mode": "approach", "range": "skill:bulwark_strike"},
     "conditions": [{"duty": "tank"}],
     "considerations": [cons("离 Boss 远", "target.distanceOverRange", 0.8, 4, PTS((0, 0.4), (1, 1)))]},
    {"id": "intercept_add", "weight": 1.5, "targets": "adds",
     "action": {"type": "move", "mode": "approach", "range": "skill:bulwark_strike"},
     "considerations": [cons("小怪在追队友", "target.targetingAlly", 0, 1, STEP(0.5, 0.3, 1.0)),
                        cons("距离", "target.distance", 0, 20, INV)]},
    evade(2.0), HOLD],
    proficiency=0.8, targetPreferences={"add": 1.25}, focusBonus=1.15,
    perception={"viewRange": 22, "fovDeg": 150, "hearingRange": 4, "memoryTicks": 120})

healer = profile("healer-standard", "healer", "veteran", [
    {"id": "heal_ally", "weight": 2.2, "targets": "alliesAndSelf", "action": {"type": "cast", "skill": "mend"},
     "claim": "heal:{target}", "claimTtlTicks": 30,
     "conditions": [{"fact": "target.hpRatio", "op": "<", "value": 0.88}, {"skillReady": True},
                    {"notClaimed": "heal:{target}"}, {"inRange": True}],
     "considerations": [cons("缺血", "target.missingHpRatio", 0.05, 0.7, {"type": "power", "exponent": 0.7})]},
    {"id": "group_heal", "weight": 2.4, "targets": "self", "action": {"type": "cast", "skill": "renewal_bloom"},
     "conditions": [{"skillReady": True}, {"fact": "allies.nearbyLowHp", "op": ">=", "value": 2}],
     "considerations": [cons("身边伤员数", "allies.nearbyLowHp", 1, 4)]},
    {"id": "approach_wounded", "weight": 1.4, "targets": "allies",
     "action": {"type": "move", "mode": "approach", "range": "skill:mend"},
     "conditions": [{"fact": "target.hpRatio", "op": "<", "value": 0.8}, {"fact": "target.distanceOverRange", "op": ">", "value": 1}],
     "considerations": [cons("缺血", "target.missingHpRatio", 0, 0.8)]},
    {"id": "keep_distance", "weight": 1.2, "targets": "boss",
     "action": {"type": "move", "mode": "keepRange", "min": 9, "max": 12},
     "conditions": [{"fact": "target.distance", "op": "<", "value": 8.5}],
     "considerations": [cons("Boss 太近", "target.distance", 3, 9, INV)]},
    {"id": "poke", "weight": 0.5, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "radiant_mote"},
     "conditions": [{"skillReady": True}, {"inRange": True}, {"lineOfSight": True}],
     "considerations": [cons("全队健康", "allies.minHpRatio", 0.6, 1)]},
    evade(3.0), HOLD],
    proficiency=0.8, targetPreferences={"guardian": 1.2},
    perception={"viewRange": 26, "fovDeg": 200, "hearingRange": 4, "memoryTicks": 120})

astro = profile("astromancer-standard", "astromancer", "veteran", [
    {"id": "starbolt", "weight": 1.2, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "starbolt"},
     "conditions": [{"skillReady": True}, {"inRange": True}, {"lineOfSight": True}],
     "considerations": [cons("集火目标", "target.isFocus", 0, 1, PTS((0, 0.75), (1, 1)))]},
    {"id": "starfall", "weight": 1.7, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "starfall"},
     "conditions": [{"skillReady": True}, {"inRange": True}, {"lineOfSight": True}, {"fact": "target.isBoss", "op": ">", "value": 0.5}],
     "considerations": [cons("聚团程度", "target.clusterSize", 0, 3, PTS((0, 0.5), (1, 1)))]},
    {"id": "firing_position", "weight": 1.3, "targets": "boss",
     "action": {"type": "move", "mode": "keepRange", "min": 10, "max": 15, "lineOfSight": True},
     "considerations": [cons("没有射界", "target.losFromSelf", 0, 1, STEP(0.5, 1.0, 0.25)),
                        cons("站位偏离", "target.distance", 0, 20, {"type": "bell", "mean": 0.6, "width": 0.25}, 0.5)]},
    {"id": "kite_add", "weight": 1.6, "targets": "adds", "action": {"type": "move", "mode": "away", "distance": 7},
     "conditions": [{"fact": "target.distance", "op": "<", "value": 5}],
     "considerations": [cons("小怪贴身", "target.distance", 0, 5, INV)]},
    evade(4.0), HOLD],
    proficiency=0.85, targetPreferences={"add": 1.1}, focusBonus=1.2,
    perception={"viewRange": 30, "fovDeg": 140, "hearingRange": 3, "memoryTicks": 100})

summoner = profile("summoner-standard", "summoner", "veteran", [
    {"id": "call_familiar", "weight": 2.5, "targets": "self", "action": {"type": "cast", "skill": "call_familiar"},
     "conditions": [{"skillReady": True}, {"fact": "self.ownSummons", "op": "<", "value": 1}]},
    {"id": "spirit_lash", "weight": 1.1, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "spirit_lash"},
     "conditions": [{"skillReady": True}, {"inRange": True}, {"lineOfSight": True}],
     "considerations": [cons("集火目标", "target.isFocus", 0, 1, PTS((0, 0.7), (1, 1)))]},
    {"id": "ward_bond", "weight": 1.5, "targets": "allies", "action": {"type": "cast", "skill": "ward_bond"},
     "claim": "shield:{target}", "claimTtlTicks": 40,
     "conditions": [{"skillReady": True}, {"fact": "target.hpRatio", "op": "<", "value": 0.55},
                    {"notClaimed": "shield:{target}"}, {"inRange": True}],
     "considerations": [cons("缺血", "target.missingHpRatio", 0.4, 0.9)]},
    {"id": "position", "weight": 1.0, "targets": "boss",
     "action": {"type": "move", "mode": "keepRange", "min": 7, "max": 10, "lineOfSight": True},
     "considerations": [cons("没有射界", "target.losFromSelf", 0, 1, STEP(0.5, 1.0, 0.3))]},
    evade(3.0), HOLD],
    proficiency=0.75, targetPreferences={"add": 1.4}, focusBonus=1.1,
    perception={"viewRange": 24, "fovDeg": 170, "hearingRange": 4, "memoryTicks": 100})

familiar = profile("star-familiar", "summon", "veteran", [
    {"id": "claw", "weight": 1.2, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "familiar_claw"},
     "conditions": [{"skillReady": True}, {"inRange": True}]},
    {"id": "hunt_add", "weight": 1.6, "targets": "adds",
     "action": {"type": "move", "mode": "approach", "range": "skill:familiar_claw"},
     "conditions": [{"duty": "peel"}],
     "considerations": [cons("小怪在追队友", "target.targetingAlly", 0, 1, STEP(0.5, 0.5, 1.0)),
                        cons("距离", "target.distance", 0, 25, INV)]},
    {"id": "engage_boss", "weight": 0.8, "targets": "boss",
     "action": {"type": "move", "mode": "approach", "range": "skill:familiar_claw"}},
    evade(1.5), HOLD],
    proficiency=0.7, targetPreferences={"add": 2.0},
    perception={"viewRange": 20, "fovDeg": 360, "hearingRange": 4, "memoryTicks": 80})

def boss_opts(phase2):
    o = [
        {"id": "crush", "weight": 1.5, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "prism_crush"},
         "conditions": [{"skillReady": True}, {"inRange": True}],
         "considerations": [cons("仇恨", "target.threat", 0, 1, PTS((0, 0.3), (1, 1))),
                            cons("被嘲讽", "target.selfExtra.tauntedBy.", 0, 1, STEP(0.5, 0.15, 1.0))]},
        {"id": "chase", "weight": 1.0, "targets": "enemies",
         "action": {"type": "move", "mode": "approach", "range": "skill:prism_crush"},
         "considerations": [cons("仇恨", "target.threat", 0, 1, PTS((0, 0.2), (1, 1))),
                            cons("被嘲讽", "target.selfExtra.tauntedBy.", 0, 1, STEP(0.5, 0.2, 1.0))]},
        {"id": "spikes", "weight": 1.4, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "spike_eruption"},
         "conditions": [{"skillReady": True}, {"inRange": True}, {"lineOfSight": True}],
         "considerations": [cons("远处的人", "target.distance", 3, 16), cons("聚团", "target.clusterSize", 0, 3, PTS((0, 0.5), (1, 1)))]},
        evade(1.2), HOLD]
    if phase2:
        o += [
            {"id": "nova", "weight": 1.6, "targets": "self", "action": {"type": "cast", "skill": "shatter_nova"},
             "conditions": [{"skillReady": True}, {"fact": "enemies.visibleCount", "op": ">=", "value": 2}],
             "considerations": [cons("可见敌人数", "enemies.visibleCount", 1, 4)]},
            {"id": "shard_call", "weight": 1.3, "targets": "self", "action": {"type": "cast", "skill": "shard_call"},
             "conditions": [{"skillReady": True}, {"fact": "self.ownSummons", "op": "<", "value": 2}]}]
    return o

boss_p1 = profile("colossus-p1", "boss", "veteran", boss_opts(False), proficiency=0.85,
                  perception={"viewRange": 30, "fovDeg": 220, "hearingRange": 5, "reactionDelayTicks": 4, "memoryTicks": 200},
                  targetPreferences={"healer": 1.1})
boss_p2 = profile("colossus-p2", "boss", "veteran", boss_opts(True), proficiency=0.9,
                  perception={"viewRange": 30, "fovDeg": 260, "hearingRange": 6, "reactionDelayTicks": 3, "memoryTicks": 200},
                  targetPreferences={"healer": 1.2})
shard = profile("crystal-shard", "add", "novice", [
    {"id": "bite", "weight": 1.2, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "shard_bite"},
     "conditions": [{"skillReady": True}, {"inRange": True}],
     "considerations": [cons("被嘲讽", "target.selfExtra.tauntedBy.", 0, 1, STEP(0.5, 0.4, 1.0))]},
    {"id": "hunt", "weight": 1.0, "targets": "enemies",
     "action": {"type": "move", "mode": "approach", "range": "skill:shard_bite"},
     "considerations": [cons("距离", "target.distance", 0, 25, INV),
                        cons("被嘲讽", "target.selfExtra.tauntedBy.", 0, 1, STEP(0.5, 0.4, 1.0))]},
    evade(0.6), HOLD],
    targetPreferences={"healer": 2.0, "astromancer": 1.5, "summoner": 1.3},
    perception={"viewRange": 18, "fovDeg": 360, "hearingRange": 4, "memoryTicks": 200})

for name, p in [("guardian", guardian), ("healer", healer), ("astromancer", astro), ("summoner", summoner),
                ("star_familiar", familiar), ("colossus_p1", boss_p1), ("colossus_p2", boss_p2), ("crystal_shard", shard)]:
    dump(os.path.join(P, name + ".json"), p)

rows = ["################################"] + ["#" + "." * 30 + "#"] * 8 + ["#............,,,,,,............#"] \
    + ["#" + "." * 30 + "#"] * 2 + ["#.......oo............oo.......#"] * 2 + ["#" + "." * 30 + "#"] * 5 \
    + ["#.....oo................oo.....#"] * 2 + ["#" + "." * 30 + "#"] * 10 + ["################################"]
assert len(rows) == 32

skills = {
    "bulwark_strike": {"name": "壁垒重击", "kind": "damage", "range": 2.6, "castTicks": 0, "cooldownTicks": 20, "power": 20},
    "provoke": {"name": "挑衅", "kind": "taunt", "range": 10, "castTicks": 0, "cooldownTicks": 160, "power": 300, "durationTicks": 100},
    "aegis": {"name": "圣盾", "kind": "shield", "range": 8, "castTicks": 4, "cooldownTicks": 180, "power": 140, "durationTicks": 120},
    "mend": {"name": "愈合", "kind": "heal", "range": 13, "castTicks": 20, "cooldownTicks": 6, "power": 75},
    "renewal_bloom": {"name": "复苏之花", "kind": "aoe_heal", "radius": 7, "castTicks": 30, "cooldownTicks": 260, "power": 90},
    "radiant_mote": {"name": "辉光点", "kind": "damage", "range": 13, "castTicks": 12, "cooldownTicks": 30, "power": 12, "requiresLos": True},
    "starbolt": {"name": "星矢", "kind": "damage", "range": 17, "castTicks": 16, "cooldownTicks": 8, "power": 34, "requiresLos": True},
    "starfall": {"name": "星落", "kind": "ground_hazard", "range": 17, "castTicks": 24, "cooldownTicks": 220, "power": 260,
                 "radius": 3.2, "hazardDelayTicks": 12, "requiresLos": True},
    "call_familiar": {"name": "唤星灵", "kind": "summon", "castTicks": 30, "cooldownTicks": 200,
                      "summon": {"template": "star_familiar", "count": 1, "maxAlive": 1}},
    "spirit_lash": {"name": "灵鞭", "kind": "damage", "range": 11, "castTicks": 10, "cooldownTicks": 14, "power": 22, "requiresLos": True},
    "ward_bond": {"name": "护灵契", "kind": "shield", "range": 11, "castTicks": 6, "cooldownTicks": 200, "power": 110, "durationTicks": 120},
    "familiar_claw": {"name": "星爪", "kind": "damage", "range": 2.2, "castTicks": 0, "cooldownTicks": 16, "power": 16},
    "prism_crush": {"name": "棱晶重击", "kind": "damage", "range": 3.4, "castTicks": 18, "cooldownTicks": 36, "power": 95, "radius": 2.0},
    "spike_eruption": {"name": "晶刺地裂", "kind": "ground_hazard", "range": 20, "castTicks": 10, "cooldownTicks": 80, "power": 130,
                       "radius": 2.6, "hazardDelayTicks": 30, "requiresLos": True},
    "shatter_nova": {"name": "碎晶新星", "kind": "self_hazard", "shape": "ring", "radius": 12, "innerRadius": 4.5,
                     "castTicks": 20, "cooldownTicks": 220, "power": 160, "hazardDelayTicks": 26},
    "shard_call": {"name": "唤晶屑", "kind": "summon", "castTicks": 20, "cooldownTicks": 420,
                   "summon": {"template": "crystal_shard", "count": 2, "maxAlive": 4}},
    "shard_bite": {"name": "晶屑啃咬", "kind": "damage", "range": 1.8, "castTicks": 0, "cooldownTicks": 20, "power": 24},
}

scenario = {
    "format": "studio.combat.ai.scenario", "version": 1, "id": "crystal-colossus-trial",
    "title": "水晶巨灵试炼（原创两阶段示例）",
    "seed": 7, "maxTicks": 3600, "playerTeam": "party",
    "limits": {"maxTraceCandidates": 8, "maxCandidates": 256, "maxPathExpansions": 6000},
    "map": {"groundY": 64, "rows": rows},
    "skills": skills,
    "teams": {
        "party": {"duties": [{"duty": "tank", "prefer": ["guardian"], "fallback": "highestMaxHp"},
                             {"duty": "healer", "prefer": ["healer"]},
                             {"duty": "peel", "prefer": ["summon", "guardian"], "fallback": "anyAlive"}],
                  "focus": "lowestHpAdd"},
        "colossus": {"duties": [], "focus": "none"}},
    "templates": {
        "star_familiar": {"role": "summon", "name": "星灵", "maxHp": 220, "speed": 0.28, "lifetimeTicks": 700,
                          "skills": ["familiar_claw"], "profile": "profiles/star_familiar.json"},
        "crystal_shard": {"role": "add", "name": "晶屑", "maxHp": 200, "speed": 0.17,
                          "skills": ["shard_bite"], "profile": "profiles/crystal_shard.json"}},
    "actors": [
        {"id": "guardian", "team": "party", "role": "guardian", "name": "守护·岩盾", "pos": [16.5, 64, 5.5], "yaw": 0,
         "maxHp": 950, "speed": 0.2, "skills": ["bulwark_strike", "provoke", "aegis"], "profile": "profiles/guardian.json"},
        {"id": "healer", "team": "party", "role": "healer", "name": "治疗·晨露", "pos": [14.5, 64, 3.5], "yaw": 0,
         "maxHp": 540, "speed": 0.21, "skills": ["mend", "renewal_bloom", "radiant_mote"], "profile": "profiles/healer.json"},
        {"id": "astromancer", "team": "party", "role": "astromancer", "name": "星术·曜", "pos": [18.5, 64, 3.5], "yaw": 0,
         "maxHp": 480, "speed": 0.22, "skills": ["starbolt", "starfall"], "profile": "profiles/astromancer.json"},
        {"id": "summoner", "team": "party", "role": "summoner", "name": "召唤·铃", "pos": [12.5, 64, 4.5], "yaw": 0,
         "maxHp": 520, "speed": 0.21, "skills": ["call_familiar", "spirit_lash", "ward_bond"], "profile": "profiles/summoner.json"},
        {"id": "colossus", "team": "colossus", "role": "boss", "name": "水晶巨灵", "pos": [16.5, 64, 24.5], "yaw": 180,
         "maxHp": 5200, "speed": 0.12,
         "phases": [
             {"id": "p1-棱晶", "skills": ["prism_crush", "spike_eruption"], "profile": "profiles/colossus_p1.json"},
             {"id": "p2-碎晶", "enterBelowHpRatio": 0.5,
              "skills": ["prism_crush", "spike_eruption", "shatter_nova", "shard_call"],
              "profile": "profiles/colossus_p2.json",
              "onEnter": {"stunTicks": 40, "summon": {"template": "crystal_shard", "count": 2}}}]}],
}
dump(os.path.join(OUT, "crystal_colossus.json"), scenario)
print("ok", OUT)

# ---------------------------------------------------------------------------
# combat/core 适配示例：给 examples/combat/prism-choir.encounter.json 的四名队员写的档案（只引用该遭遇的技能 id）
CB = os.path.join(OUT, 'core-bridge')
os.makedirs(CB, exist_ok=True)
def mana(n):
    return {"fact": "self.extra.resource.mana", "op": ">=", "value": n}

cb_warden = profile("core-warden", "guardian", "veteran", [
    {"id": "taunt", "weight": 2.4, "targets": "boss", "action": {"type": "cast", "skill": "aegis_cry"},
     "conditions": [{"skillReady": True}, {"duty": "tank"}, {"targetVisible": True}, {"inRange": True}],
     "considerations": [cons("Boss 没在打我", "target.targetingSelf", 0, 1, PTS((0, 1), (1, 0.5)))]},
    {"id": "kick", "weight": 2.2, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "shatter_kick"},
     "conditions": [{"skillReady": True}, {"fact": "target.casting", "op": ">", "value": 0.5}, {"inRange": True}]},
    {"id": "bulwark", "weight": 1.6, "targets": "self", "action": {"type": "cast", "skill": "bulwark"},
     "conditions": [{"skillReady": True}, {"fact": "self.hpRatio", "op": "<", "value": 0.6}]},
    {"id": "slam", "weight": 1.0, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "aegis_slam"},
     "conditions": [{"skillReady": True}, {"inRange": True}]},
    {"id": "engage", "weight": 1.3, "targets": "boss", "action": {"type": "move", "mode": "approach", "range": "skill:aegis_slam"},
     "conditions": [{"duty": "tank"}],
     "considerations": [cons("离 Boss 远", "target.distanceOverRange", 0.8, 4, PTS((0, 0.4), (1, 1)))]},
    evade(2.0), HOLD],
    perception={"viewRange": 34, "fovDeg": 180, "hearingRange": 4})

cb_mender = profile("core-mender", "healer", "veteran", [
    {"id": "mend", "weight": 2.2, "targets": "alliesAndSelf", "action": {"type": "cast", "skill": "mend_light"},
     "claim": "heal:{target}", "claimTtlTicks": 40,
     "conditions": [{"fact": "target.hpRatio", "op": "<", "value": 0.92}, {"skillReady": True}, mana(26),
                    {"notClaimed": "heal:{target}"}, {"inRange": True}],
     "considerations": [cons("缺血", "target.missingHpRatio", 0.05, 0.6, {"type": "power", "exponent": 0.6})]},
    {"id": "pulse", "weight": 2.6, "targets": "self", "action": {"type": "cast", "skill": "radiant_pulse"},
     "conditions": [{"skillReady": True}, mana(55), {"fact": "allies.nearbyLowHp", "op": ">=", "value": 2}]},
    {"id": "ward", "weight": 1.7, "targets": "alliesAndSelf", "action": {"type": "cast", "skill": "ward_seal"},
     "claim": "shield:{target}", "claimTtlTicks": 40,
     "conditions": [{"skillReady": True}, mana(35), {"fact": "target.hpRatio", "op": "<", "value": 0.55},
                    {"notClaimed": "shield:{target}"}, {"inRange": True}]},
    {"id": "glint", "weight": 0.5, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "glint"},
     "conditions": [{"skillReady": True}, {"inRange": True}],
     "considerations": [cons("全队健康", "allies.minHpRatio", 0.6, 1)]},
    {"id": "spacing", "weight": 1.2, "targets": "boss", "action": {"type": "move", "mode": "keepRange", "min": 8, "max": 12},
     "conditions": [{"fact": "target.distance", "op": "<", "value": 7.5}]},
    {"id": "reach_wounded", "weight": 1.3, "targets": "allies", "action": {"type": "move", "mode": "approach", "range": "skill:mend_light"},
     "conditions": [{"fact": "target.hpRatio", "op": "<", "value": 0.7}, {"fact": "target.distanceOverRange", "op": ">", "value": 1}]},
    evade(3.0), HOLD],
    perception={"viewRange": 34, "fovDeg": 220, "hearingRange": 4})

cb_star = profile("core-starcaller", "starcaller", "veteran", [
    {"id": "bolt", "weight": 1.2, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "star_bolt"},
     "conditions": [{"skillReady": True}, mana(12), {"inRange": True}]},
    {"id": "lance", "weight": 1.5, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "nova_lance"},
     "conditions": [{"skillReady": True}, mana(30), {"inRange": True}]},
    {"id": "lattice", "weight": 1.6, "targets": "boss", "action": {"type": "cast", "skill": "meteor_lattice"},
     "conditions": [{"skillReady": True}, mana(45), {"inRange": True}]},
    {"id": "range", "weight": 1.2, "targets": "boss", "action": {"type": "move", "mode": "keepRange", "min": 9, "max": 13},
     "considerations": [cons("站位偏离", "target.distance", 0, 20, {"type": "bell", "mean": 0.55, "width": 0.2}, 0.5)]},
    evade(4.0), HOLD],
    perception={"viewRange": 34, "fovDeg": 160, "hearingRange": 3})

cb_binder = profile("core-binder", "binder", "veteran", [
    {"id": "lumen", "weight": 2.0, "targets": "self", "action": {"type": "cast", "skill": "call_lumen"},
     "conditions": [{"skillReady": True}, mana(60), {"fact": "self.ownSummons", "op": "<", "value": 1}]},
    {"id": "tether", "weight": 1.3, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "tether_bind"},
     "conditions": [{"skillReady": True}, mana(20), {"inRange": True}]},
    {"id": "wisp", "weight": 1.0, "targets": "visibleEnemies", "action": {"type": "cast", "skill": "wisp_shot"},
     "conditions": [{"skillReady": True}, {"inRange": True}]},
    {"id": "range", "weight": 1.0, "targets": "boss", "action": {"type": "move", "mode": "keepRange", "min": 7, "max": 11}},
    evade(3.0), HOLD],
    perception={"viewRange": 34, "fovDeg": 180, "hearingRange": 4})

for name, p in [("warden", cb_warden), ("mender", cb_mender), ("starcaller", cb_star), ("binder", cb_binder)]:
    dump(os.path.join(CB, name + ".json"), p)
print("ok core-bridge")
