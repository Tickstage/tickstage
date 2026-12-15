"""生成 src/main/resources/schema/*.schema.json（JSON Schema 2020-12 子集，与 SchemaValidator 支持的关键字一致）。"""
import json, os, sys
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), '..', 'src', 'main', 'resources', 'schema')
os.makedirs(OUT, exist_ok=True)

def dump(name, obj):
    obj = {"$schema": "https://json-schema.org/draft/2020-12/schema", "$id": f"studio.combat.ai/{name}.schema.json", **obj}
    with open(os.path.join(OUT, name + ".schema.json"), "w", encoding="utf-8") as f:
        json.dump(obj, f, ensure_ascii=False, indent=2); f.write("\n")

num = {"type": "number"}
integer = {"type": "integer"}
nint = {"type": "integer", "minimum": 0}
string = {"type": "string"}
boolean = {"type": "boolean"}
vec3 = {"type": "array", "items": num, "minItems": 3, "maxItems": 3, "description": "[x,y,z]，Y 向上，单位格"}
strs = {"type": "array", "items": string}
nstr = {"type": ["string", "null"]}

curve = {"type": "object", "required": ["type"], "properties": {
    "type": {"enum": ["linear", "power", "logistic", "inverse", "step", "bell", "points"]},
    "slope": num, "intercept": num, "exponent": num, "steepness": num, "midpoint": num,
    "threshold": num, "below": num, "above": num, "mean": num, "width": num,
    "points": {"type": "array", "items": {"type": "array", "items": num, "minItems": 2, "maxItems": 2}, "minItems": 1}},
    "additionalProperties": False}

condition = {"type": "object", "description": "可组合条件；每个对象恰好使用一种形式", "anyOf": [
    {"required": ["all"], "properties": {"all": {"type": "array", "items": {"$ref": "#/$defs/condition"}}}, "additionalProperties": False},
    {"required": ["any"], "properties": {"any": {"type": "array", "items": {"$ref": "#/$defs/condition"}}}, "additionalProperties": False},
    {"required": ["not"], "properties": {"not": {"$ref": "#/$defs/condition"}}, "additionalProperties": False},
    {"required": ["fact", "value"], "properties": {"fact": string, "op": {"enum": ["<", "<=", ">", ">=", "==", "!="]}, "value": num}, "additionalProperties": False},
    {"required": ["skillReady"], "properties": {"skillReady": boolean}, "additionalProperties": False},
    {"required": ["inRange"], "properties": {"inRange": boolean}, "additionalProperties": False},
    {"required": ["lineOfSight"], "properties": {"lineOfSight": boolean}, "additionalProperties": False},
    {"required": ["targetVisible"], "properties": {"targetVisible": boolean}, "additionalProperties": False},
    {"required": ["reachable"], "properties": {"reachable": boolean}, "additionalProperties": False},
    {"required": ["notClaimed"], "properties": {"notClaimed": string}, "additionalProperties": False},
    {"required": ["duty"], "properties": {"duty": string}, "additionalProperties": False},
    {"required": ["notDuty"], "properties": {"notDuty": string}, "additionalProperties": False},
    {"required": ["knownSkill"], "properties": {"knownSkill": string}, "additionalProperties": False},
    {"required": ["afterTick"], "properties": {"afterTick": nint}, "additionalProperties": False,
     "description": "真实战斗 tick ≥ afterTick（决策当 tick，与 core brain 的 afterTick 同义）"},
    {"required": ["beforeTick"], "properties": {"beforeTick": nint}, "additionalProperties": False,
     "description": "真实战斗 tick < beforeTick"},
    {"required": ["custom"], "properties": {"custom": string}, "additionalProperties": False}]}

consideration = {"type": "object", "required": ["input"], "properties": {
    "name": string, "input": {"type": "string", "description": "事实名，见 docs/agent-ai.md"},
    "range": {"type": "array", "items": num, "minItems": 2, "maxItems": 2}, "curve": {"$ref": "#/$defs/curve"},
    "missing": num}, "additionalProperties": False}

action = {"type": "object", "required": ["type"], "description": "cast / move / idle 或注册的自定义行为名", "properties": {
    "type": {"type": "string", "minLength": 1}, "skill": string,
    "mode": {"enum": ["approach", "keepRange", "escape", "away", "follow"]},
    "range": {"type": ["number", "string"]}, "rangeFactor": num, "min": num, "max": num, "distance": num,
    "lineOfSight": boolean, "reason": string}}

option = {"type": "object", "required": ["id", "action"], "properties": {
    "id": {"type": "string", "minLength": 1}, "weight": {"type": "number", "minimum": 0},
    "targets": {"enum": ["none", "self", "enemies", "visibleEnemies", "allies", "alliesAndSelf", "boss", "adds"]},
    "action": {"$ref": "#/$defs/action"},
    "conditions": {"type": "array", "items": {"$ref": "#/$defs/condition"}},
    "considerations": {"type": "array", "items": {"$ref": "#/$defs/consideration"}},
    "claim": string, "claimTtlTicks": nint, "tags": strs}, "additionalProperties": False}

perception = {"type": "object", "properties": {
    "viewRange": {"type": "number", "minimum": 0}, "fovDeg": {"type": "number", "minimum": 0, "maximum": 360},
    "hearingRange": {"type": "number", "minimum": 0}, "requireLineOfSight": boolean,
    "reactionDelayTicks": {"type": "integer", "minimum": 0, "maximum": 200}, "memoryTicks": nint,
    "hazardRange": {"type": "number", "minimum": 0}, "shareSightings": boolean, "alliesAlwaysKnown": boolean},
    "additionalProperties": False}

numMap = {"type": "object", "additionalProperties": num}

profile_defs = {"curve": curve, "condition": condition, "consideration": consideration, "action": action,
                "option": option, "perception": perception}
profile_body = {"type": "object", "required": ["format", "id", "options"], "properties": {
    "format": {"const": "studio.combat.ai.profile"}, "version": {"const": 1}, "id": string, "role": string,
    "skillLevel": {"enum": ["novice", "veteran", "master"]}, "proficiency": {"type": "number", "minimum": 0, "maximum": 1},
    "noiseScale": {"type": "number", "minimum": 0}, "blunderRate": {"type": "number", "minimum": 0, "maximum": 1},
    "inertia": {"type": "number", "minimum": 0}, "thinkIntervalTicks": {"type": "integer", "minimum": 1, "maximum": 200},
    "perception": {"$ref": "#/$defs/perception"},
    "navigation": {"type": "object", "properties": {"hazardPenalty": num, "hazardLookaheadTicks": nint,
                                                    "dangerMargin": num, "urgencyWindowTicks": nint}, "additionalProperties": False},
    "castPreferences": numMap, "targetPreferences": numMap, "focusBonus": num, "castSafetyCheck": boolean,
    "options": {"type": "array", "items": {"$ref": "#/$defs/option"}, "minItems": 1}},
    "additionalProperties": False}

dump("profile", {"title": "studio.combat.ai.profile v1 —— 智能体档案", **profile_body, "$defs": profile_defs})

profile_ref = {"anyOf": [{"type": "string", "description": "相对场景文件的档案路径"}, {"$ref": "#/$defs/profile"}]}
skill = {"type": "object", "required": ["kind"], "properties": {
    "name": string, "kind": {"enum": ["damage", "heal", "aoe_heal", "shield", "taunt", "summon", "ground_hazard", "self_hazard"]},
    "targetType": {"enum": ["enemy", "ally", "self", "ground"]}, "range": {"type": "number", "minimum": 0},
    "castTicks": nint, "cooldownTicks": nint, "power": num, "radius": num, "innerRadius": num,
    "shape": {"enum": ["circle", "ring"]}, "hazardDelayTicks": nint, "durationTicks": nint, "requiresLos": boolean,
    "summon": {"type": "object", "properties": {"template": string, "count": nint, "maxAlive": nint}, "additionalProperties": False},
    "tags": strs}, "additionalProperties": False}
actor_common = {"team": string, "role": string, "name": string, "pos": vec3, "yaw": num,
                "maxHp": {"type": "number", "minimum": 1}, "hp": num, "speed": {"type": "number", "minimum": 0, "maximum": 1},
                "skills": strs, "profile": {"$ref": "#/$defs/profileRef"}, "profileRef": string, "lifetimeTicks": nint}
phase = {"type": "object", "required": ["id", "skills", "profile"], "properties": {
    "id": string, "enterBelowHpRatio": {"type": "number", "minimum": 0, "maximum": 1}, "skills": strs,
    "profile": {"$ref": "#/$defs/profileRef"}, "profileRef": string,
    "onEnter": {"type": "object", "properties": {"stunTicks": nint, "summon": {"type": "object", "properties": {
        "template": string, "count": nint}, "additionalProperties": False}}, "additionalProperties": False}},
    "additionalProperties": False}
actor = {"type": "object", "required": ["id", "team", "pos", "maxHp"], "properties": {
    "id": {"type": "string", "minLength": 1}, **actor_common, "phases": {"type": "array", "items": {"$ref": "#/$defs/phase"}}},
    "additionalProperties": False}
template = {"type": "object", "required": ["maxHp", "skills", "profile"], "properties": dict(actor_common), "additionalProperties": False}
duty = {"type": "object", "required": ["duty"], "properties": {"duty": string, "prefer": strs,
        "fallback": {"enum": ["none", "highestMaxHp", "anyAlive"]}}, "additionalProperties": False}
limits = {"type": "object", "properties": {k: {"type": "integer", "minimum": 0} for k in
          ["maxTicks", "maxActors", "maxCandidates", "maxPathExpansions", "maxTraceCandidates", "maxHazards",
           "maxSummons", "maxPathSearchesPerDecision"]}, "additionalProperties": False}
scenario_defs = dict(profile_defs)
scenario_defs.update({"profile": profile_body, "profileRef": profile_ref, "skill": skill, "actor": actor, "phase": phase,
                      "template": template, "duty": duty, "limits": limits})
dump("scenario", {"title": "studio.combat.ai.scenario v1 —— 参考模拟器场景", "type": "object",
      "required": ["format", "map", "skills", "actors"], "properties": {
          "format": {"const": "studio.combat.ai.scenario"}, "version": {"const": 1}, "id": string, "title": string,
          "seed": integer, "maxTicks": {"type": "integer", "minimum": 1, "maximum": 72000}, "playerTeam": string,
          "limits": {"$ref": "#/$defs/limits"},
          "map": {"type": "object", "required": ["rows"], "properties": {"groundY": num, "rows": {"type": "array", "items": string, "minItems": 1}},
                  "additionalProperties": False},
          "skills": {"type": "object", "additionalProperties": {"$ref": "#/$defs/skill"}},
          "teams": {"type": "object", "additionalProperties": {"type": "object", "properties": {
              "duties": {"type": "array", "items": {"$ref": "#/$defs/duty"}}, "focus": {"enum": ["none", "boss", "lowestHpAdd"]}},
              "additionalProperties": False}},
          "templates": {"type": "object", "additionalProperties": {"$ref": "#/$defs/template"}},
          "actors": {"type": "array", "items": {"$ref": "#/$defs/actor"}, "minItems": 1}},
      "additionalProperties": False, "$defs": scenario_defs})

cand = {"type": "object", "required": ["option", "score"], "properties": {
    "option": string, "target": string, "intent": string, "weight": num, "base": num, "multipliers": numMap,
    "noise": num, "score": num, "considerations": {"type": "array", "items": {"type": "object", "required": ["input", "score"]}},
    "conditions": {"type": "array", "items": {"type": "object", "required": ["check", "pass"]}},
    "rejectReason": string, "rejectDetail": string}, "additionalProperties": False}
trace = {"type": "object", "required": ["actor", "tick", "perceivedTick", "reactionDelay", "perception", "ranked", "rejected"],
         "properties": {
    "actor": string, "role": string, "policy": string, "tick": nint, "perceivedTick": nint, "reactionDelay": nint,
    "duty": string, "perception": {"type": "object", "required": ["decisionTick", "perceivedTick", "enemiesVisible", "hazards"]},
    "chosen": {"$ref": "#/$defs/candidate"}, "ranked": {"type": "array", "items": {"$ref": "#/$defs/candidate"}},
    "rejected": {"type": "array", "items": {"$ref": "#/$defs/candidate"}}, "candidatesTotal": nint, "rejectedTotal": nint,
    "counterfactuals": {"type": "array", "items": {"type": "object", "required": ["kind", "candidate", "score"], "properties": {
        "kind": {"enum": ["runner_up", "blocked_better"]}}}},
    "claims": strs, "failures": strs, "observation": {"type": "object", "required": ["tick", "perceivedTick", "self", "actors", "hazards"]}},
    "additionalProperties": False}
dump("decisions", {"title": "studio.combat.ai.decisions v1 —— 决策追踪日志", "type": "object",
      "required": ["format", "decisions"], "properties": {
          "format": {"const": "studio.combat.ai.decisions"}, "version": {"const": 1}, "scenario": string, "seed": integer,
          "tps": integer, "decisions": {"type": "array", "items": {"$ref": "#/$defs/trace"}}},
      "additionalProperties": False, "$defs": {"candidate": cand, "trace": trace}})

base_actor = {"type": "object", "required": ["id", "team", "role", "name", "pos", "yaw", "hp", "maxHp", "action", "alive"],
              "properties": {"id": string, "team": string, "role": string, "name": string, "pos": vec3, "yaw": num,
                             "hp": num, "maxHp": num, "action": string, "alive": boolean}}
hazard = {"type": "object", "required": ["id", "shape", "center", "radius", "publishTick", "detonateTick"], "properties": {
    "id": string, "owner": string, "skill": string, "shape": {"enum": ["circle", "ring", "sector", "rect"]}, "center": vec3,
    "radius": num, "innerRadius": num, "publishTick": nint, "detonateTick": nint}}
dump("replay", {"title": "studio.combat.replay v1 —— 通用回放（20 tps，Y 向上）", "type": "object",
      "required": ["format", "version", "tps", "frames"], "properties": {
          "format": {"const": "studio.combat.replay"}, "version": {"const": 1}, "tps": {"const": 20}, "upAxis": {"const": "y"},
          "yawConvention": string, "scenario": string, "seed": integer, "ticks": nint, "frameStride": {"type": "integer", "minimum": 1},
          "outcome": string, "map": {"type": "object"},
          "frames": {"type": "array", "items": {"type": "object", "required": ["tick", "actors"], "properties": {
              "tick": nint, "actors": {"type": "array", "items": {"$ref": "#/$defs/actor"}},
              "hazards": {"type": "array", "items": {"$ref": "#/$defs/hazard"}}}}},
          "events": {"type": "array", "items": {"type": "object", "required": ["tick", "type"]}}},
      "$defs": {"actor": base_actor, "hazard": hazard}})

role = {"type": "object", "properties": {k: num for k in ["count", "damageDealt", "healingDone", "shieldingDone", "damageTaken",
        "hazardHits", "hazardDodges", "taunts", "summons", "avgDistToBoss", "nearBossShare", "movingShare"]}}
summary = {"type": "object", "required": ["format", "scenario", "seed", "outcome", "ticks", "roles", "actors"], "properties": {
    "format": {"const": "studio.combat.ai.summary"}, "version": {"const": 1}, "scenario": string, "seed": integer,
    "outcome": {"enum": ["victory", "defeat", "timeout", "aborted"]}, "ticks": nint, "seconds": num, "overrides": strs,
    "variantFromTick": nint, "bossHpRatio": num, "bossPhase": string, "partyDeaths": nint,
    "roles": {"type": "object", "additionalProperties": {"$ref": "#/$defs/role"}}, "actors": {"type": "object"}}}
dump("summary", {"title": "studio.combat.ai.summary v1 —— 单次运行汇总", **summary, "$defs": {"role": role}})
dump("experiment", {"title": "studio.combat.ai.experiment v1 —— 批量实验结果", "type": "object",
      "required": ["format", "seeds", "variants", "aggregate", "runs"], "properties": {
          "format": {"const": "studio.combat.ai.experiment"}, "version": {"const": 1}, "scenario": string,
          "seeds": {"type": "array", "items": integer},
          "variants": {"type": "array", "items": {"type": "object", "required": ["name", "overrides"]}},
          "aggregate": {"type": "object"},
          "runs": {"type": "array", "items": {"type": "object", "required": ["variant", "seed"], "properties": {
              "variant": string, "seed": integer, "error": string, "summary": {"$ref": "#/$defs/summary"}}}}},
      "$defs": {"summary": summary, "role": role}})
print("ok")
