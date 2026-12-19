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
