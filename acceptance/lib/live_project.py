"""Create a controlled one-on-one encounter in a copy of the supplied unified project."""
import hashlib
import json
import shutil
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read(path):
    return path.read_text(encoding="utf-8")


def load(path):
    return json.loads(read(path))


def save(path, obj):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def sha(path, algorithm="sha256"):
    return hashlib.new(algorithm, path.read_bytes()).hexdigest()


def inside(root, name):
    path = (root / name).resolve()
    require(path.is_relative_to(root.resolve()) and path.is_file(), f"工程文件越界或不存在 {name}")
    return path


def records(root, manifest, key):
    for name in manifest["combat"].get(key, []):
        path = inside(root, name)
        data = load(path)
        for entry in data if isinstance(data, list) else [data]:
            yield entry, path, data


def ref(binding):
    return binding.get("ref") if isinstance(binding, dict) else binding


def damages(node):
    for e in node.get("effects", []):
        if e["type"] == "damage":
            yield e
        elif e["type"] == "area":
            yield from damages(e)


def stage_binding(skill, stage):
    if stage == "hit":
        damage, = damages(skill)
        if damage.get("fx"):
            return damage["fx"]
    return skill.get("fx", {}).get(stage)


def choose(root, manifest, default):
    skills = {x["id"]: (x, p, doc) for x, p, doc in records(root, manifest, "skills")}
    candidates = []
    for mob, _, _ in records(root, manifest, "mobs"):
        if mob.get("role") != "boss" or not mob.get("model") or not mob.get("drops"):
            continue
        if len(mob.get("phases", [])) < 2:
            continue
        abilities = list(mob.get("abilities", []))
        for phase in mob.get("phases", []):
            abilities.extend(phase.get("abilities", []))
        for name in abilities:
            skill, path, doc = skills[name]
            hits = list(damages(skill))
            if len(hits) != 1 or hits[0].get("on") == "caster" or skill["target"] == "ally":
                continue
            if default and name == "colossal_strike":
                skill.setdefault("fx", {})["release"] = {"ref": "fx.prism_shatter", "at": "actor",
                                                         "followYaw": True, "yOffset": 5}
            for stage in ("release", "cast", "hit"):
                binding = stage_binding(skill, stage)
                fx = manifest["fx"].get(ref(binding), {})
                if fx.get("kind") != "model" or not fx.get("play"):
                    continue
                override = binding if isinstance(binding, dict) else {}
                if override.get("at", fx.get("anchor", {}).get("at", "actor")) == "actor":
                    candidates.append((mob, skill, path, doc, stage, fx))
    require(candidates, "需要两阶段 Boss 自身单次伤害技能的 bbmodel 施法者绑定，阶段特效不计")
    # Prefer direct hits to delayed area hits if the author supplies both.
    return min(candidates, key=lambda c: not any(e["type"] == "damage" for e in c[1]["effects"]))


def make_project(source, root, default):
    source, root = source.resolve(), root.resolve()
    require((source / "tickstage.project.json").is_file(), "找不到输入工程 tickstage.project.json")
    require(not root.is_relative_to(source), "测试目录不得位于输入工程内")
    require(not any(p.is_symlink() for p in source.rglob("*")), "验收工程不得含符号链接")
    shutil.copytree(source, root)
    file = root / "tickstage.project.json"
    manifest = load(file)
    mob, skill, path, doc, stage, fx = choose(root, manifest, default)
    model = manifest["models"][mob["model"]]
    actor_file = inside(root, model["bbmodel"])
    fx_file = inside(root, fx["bbmodel"])
    animated = {a["name"] for a in load(fx_file).get("animations", [])
                if any(b.get("keyframes") for b in a.get("animators", {}).values())}
    require(any(a["animation"] in animated for a in fx["play"]), "技能没有引用 bbmodel 中的动画关键帧")
    drop = next((d for d, _, _ in records(root, manifest, "drops") if d["id"] == mob.get("drops")), None)
    require(drop and drop.get("delivery", "inventory") == "inventory", "Boss 需要背包奖励表")
    # Keep the authored skill, including its effect list, animation and target. Only
    # change timing/range/damage for one unambiguous hit before the first melee.
    damage, = damages(skill)
    damage.update(amount=4, variance=0)
    skill.update(range=max(skill.get("range", 0), 3), cooldownTicks=1000, windupTicks=12)
    save(path, doc)
    phases = [{"id": p["id"]} for p in mob.get("phases", [])[:2]]
    phases[1].update(hpBelow=0.6, transitionTicks=2)
    counter = {"id": "accept_counter", "target": "enemy", "range": 4, "cooldownTicks": 16,
               "effects": [{"type": "damage", "amount": 2}]}

    def brain(ability, when, target="enemy"):
        selector = {"point": "focusPoint", "self": "self", "none": "self"}.get(target, "focus")
        return {"rangeMax": 4, "dodge": False, "rules": [
            {"ability": ability, "target": selector, "when": {"afterTick": when}}]}

    # The slot's AI only acts in the autonomous A4 control. A real player takes
    # scripted control before that and has no primaryAbility, so melee goes
    # through Paper's interaction entity and the external_damage input path.
    encounter = {"id": "accept_live", "seed": 7, "maxTicks": 900, "decisionIntervalTicks": 2,
                 "arena": {"shape": "circle", "center": [0, 64, 0], "radius": 16},
                 "live": {"damageMode": "core", "hpSyncMode": "scaled", "allowVanillaWeaponDamage": True},
                 "actors": [
                     {"id": "tester", "role": "guardian", "kind": "player_slot", "team": "party",
                      "pos": [0, 64, -2.5], "hp": 20, "moveSpeed": 0,
                      "abilities": [counter["id"]], "brain": brain(counter["id"], 120)},
                     {"id": "boss", "team": "enemy", "kind": "mob", "mobRef": mob["id"],
                      "pos": [0, 64, 0], "yaw": 180, "overrides": {
                          "hp": 4, "moveSpeed": 0, "radius": 1, "abilities": [skill["id"]],
                          "phases": phases, "brain": brain(skill["id"], 48, skill["target"])}}]}
    for kind, data in [("skills", counter), ("encounters", encounter)]:
        name = f"combat/{kind}/accept_live.json"
        require(not (root / name).exists(), f"与验收文件重名 {name}")
        save(root / name, data)
        manifest["combat"][kind].append(name)
    # Original preview variants address the original encounter only.
    manifest.pop("preview", None)
    save(file, manifest)
    return {"project": manifest["id"], "encounter": encounter["id"], "mob": mob["id"],
            "skill": skill["id"], "skillFile": str(path.relative_to(root)), "stage": stage,
            "ref": ref(stage_binding(skill, stage)), "model": mob["model"], "modelHash": sha(actor_file),
            "fxModel": fx["bbmodel"], "fxHash": sha(fx_file), "play": fx["play"],
            "defaultBinding": default, "drop": drop}


def change_damage(root, case):
    path = inside(root, case["skillFile"])
    doc = load(path)
    skill = next(s for s in (doc if isinstance(doc, list) else [doc]) if s["id"] == case["skill"])
    hit, = damages(skill)
    require(hit["amount"] == 4, "重载前伤害不符")
    hit["amount"] = 7
    save(path, doc)


def inspect_bundle(dist, case):
    """Tie both shapes and the resolved release key to the verified compiler output."""
    report = load(dist / "compile-report.json")
    project = dist / "plugins/StudioCombat/projects" / case["project"]
    enc = load(project / "encounters/accept_live.encounter.json")
    skill = next(s for s in enc["abilities"] if s["id"] == case["skill"])
    key = stage_binding(skill, case["stage"])
    require(key.split("#")[0] == case["ref"], "编译后的技能特效引用错误")
    binding = load(project / "fx-bindings.json")["bindings"][key]
    require(case["stage"] in binding["on"] and binding["at"] == "actor", "技能需绑定施法者锚点")
    actors = project / "actor-pack"
    index = load(actors / "actors.json")
    boss = next(a for a in enc["actors"] if a["id"] == "boss")
    entry = next(a for a in index["actors"] if boss["model"] in a["models"])
    rig = load(inside(actors, entry["rig"]))
    require(entry["id"] == case["model"] and rig["source"]["sha256"] == case["modelHash"],
            "Boss 角色包骨架不是本工程的 bbmodel")
    require(report["inputs"][case["fxModel"]] == case["fxHash"], "技能模型输入哈希不匹配")
    require(index["resourcePack"]["sha1"] == sha(dist / "resourcepack.zip", "sha1"), "角色包校验失败")
    fxp = inside(dist, "plugins/StudioFxPlayer/effects/" + binding["effectId"] + ".fxp.json")
    playback = load(fxp)
    require(playback["effect"]["id"] == binding["effectId"] and playback["resourcePack"]["sha1"]
            == index["resourcePack"]["sha1"], "播放文件或资源包不匹配")
    require(any(op["op"] == "transform" for t in playback["timeline"] for op in t["ops"]),
            "bbmodel 没有导出骨骼变换轨道")
    return {"binding": binding, "key": key, "parts": [p["item"] for p in rig["parts"]],
            "height": rig["restHeight"], "fxp": str(fxp.relative_to(dist.resolve())),
            "pack": index["resourcePack"], "duration": playback["durationTicks"]}


def preview_bundle(dist, target, info):
    # studio-fx-preview consumes the standalone delivery manifest. Index the
    # verified artifacts and apply the same per-play yaw override as StudioFxBridge.
    target.mkdir()

    def artifact(source, playback=None):
        dest = target / source.name
        if playback is None:
            shutil.copyfile(source, dest)
        else:
            save(dest, playback)
        return {"path": dest.name, "size": dest.stat().st_size, "sha1": sha(dest, "sha1"), "sha256": sha(dest)}

    fxp = dist / info["fxp"]
    data = load(fxp)
    override = info["binding"].get("followYaw")
    if override is not None:
        require(type(override) is bool, "技能朝向覆盖必须为布尔值")
        data.setdefault("anchor", {})["followYaw"] = override
    effect = dict(data["effect"], playback=artifact(fxp, data if override is not None else None),
                  capabilities={"status": load(dist / "compile-report.json")["status"]})
    save(target / "manifest.json", {"format": "studio-fx-bundle", "formatVersion": 1,
         "target": data["target"], "resourcePack": artifact(dist / "resourcepack.zip"), "effects": [effect]})
