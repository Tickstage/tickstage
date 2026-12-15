#!/usr/bin/env python3
"""生成播放文件夹具：Rust（studio-fx validate-playback）与 Java（PlaybackParser）共用。

每个 invalid 夹具由合法基线做单处修改得到，expected.json 记录两端都必须**恰好**报出的 {code, pointer} 集合。
用法：python3 -I make_fixtures.py
"""
import copy
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
I = [0, 0, 0, 1]
T0 = {"translation": [0, 1, 0], "rotation": I, "scale": [1, 1, 1]}
T1 = {"translation": [0, 2, 0], "rotation": [0, 0.707107, 0, 0.707107], "scale": [2, 2, 2]}

BASE = {
    "format": "studio-fx-playback",
    "formatVersion": 1,
    "effect": {"id": "fixture", "version": "1.0.0", "namespace": "testfx"},
    "target": {"minecraft": "1.21.11", "resourcePackFormat": 75},
    "resourcePack": {"sha1": "0" * 40, "sha256": "0" * 64},
    "generator": {"name": "fixture", "version": "0"},
    "durationTicks": 20,
    "timeoutTicks": 40,
    "anchor": {"mode": "caster", "followYaw": False},
    "models": ["testfx:fixture/a", "testfx:fixture/b"],
    "entities": [{"id": "core", "billboard": "fixed", "brightness": 15, "viewRange": 1}],
    "notes": {"omitted": [], "approximated": []},
    "timeline": [
        {"tick": 0, "ops": [
            {"op": "spawn", "entity": "core", "model": "testfx:fixture/a", "transform": T0},
            {"op": "sound", "sound": "minecraft:block.amethyst_block.chime", "category": "player", "volume": 1, "pitch": 1, "offset": [0, 0, 0]},
        ]},
        {"tick": 1, "ops": [
            {"op": "transform", "entity": "core", "transform": T1, "duration": 9},
        ]},
        {"tick": 10, "ops": [
            {"op": "model", "entity": "core", "model": "testfx:fixture/b"},
            {"op": "particle", "particle": "minecraft:dust", "entity": "core", "offset": [0, 0.5, 0], "count": 4,
             "spread": [0.2, 0.2, 0.2], "speed": 0, "force": False, "color": [1, 0.5, 0], "size": 1},
            {"op": "particle", "particle": "minecraft:end_rod", "offset": [0, 0, 0], "count": 1,
             "spread": [0, 0, 0], "speed": 0.1, "force": True},
        ]},
        {"tick": 20, "ops": [{"op": "despawn", "entity": "core"}]},
    ],
}


def mut(fn):
    d = copy.deepcopy(BASE)
    fn(d)
    return d


def setp(path, value):
    def f(d):
        cur = d
        for k in path[:-1]:
            cur = cur[k]
        cur[path[-1]] = value
    return f


CASES = {
    "bad_format": (setp(["format"], "other"), [("unsupported_format", "/format")]),
    "bad_version": (setp(["formatVersion"], 2), [("unsupported_version", "/formatVersion")]),
    "mc_mismatch": (setp(["target", "minecraft"], "1.21.10"), [("version_mismatch", "/target/minecraft")]),
    "pack_format_mismatch": (setp(["target", "resourcePackFormat"], 69), [("version_mismatch", "/target/resourcePackFormat")]),
    "unknown_field": (setp(["entities", 0, "glow"], True), [("unknown_field", "/entities/0/glow")]),
    "missing_field": (lambda d: d.pop("anchor"), [("missing_field", "/anchor")]),
    "wrong_type": (setp(["durationTicks"], "20"), [("wrong_type", "/durationTicks")]),
    "not_integer": (setp(["timeline", 1, "ops", 0, "duration"], 2.5), [("not_integer", "/timeline/1/ops/0/duration")]),
    "bad_sha1": (setp(["resourcePack", "sha1"], "XYZ"), [("invalid_value", "/resourcePack/sha1")]),
    "timeout_lt_duration": (setp(["timeoutTicks"], 10), [("out_of_range", "/timeoutTicks")]),
    "tick_beyond_duration": (setp(["timeline", 3, "tick"], 21), [("out_of_range", "/timeline/3/tick")]),
    "tick_order": (setp(["timeline", 2, "tick"], 1), [("invalid_order", "/timeline/2/tick")]),
    "op_order": (lambda d: d["timeline"][2]["ops"].reverse(), [("op_order", "/timeline/2/ops/2/op")]),
    "spawn_twice": (lambda d: d["timeline"][1]["ops"].insert(0, {"op": "spawn", "entity": "core", "model": "testfx:fixture/a", "transform": T0}),
                    [("entity_already_spawned", "/timeline/1/ops/0/entity")]),
    "before_spawn": (lambda d: d["timeline"][0]["ops"].pop(0),
                     [("entity_not_live", "/timeline/1/ops/0/entity"), ("entity_not_live", "/timeline/2/ops/0/entity"),
                      ("entity_not_live", "/timeline/2/ops/1/entity"), ("entity_not_live", "/timeline/3/ops/0/entity")]),
    "after_despawn": (lambda d: d["timeline"][3]["ops"].insert(0, {"op": "model", "entity": "core", "model": "testfx:fixture/a"})
                      or d["timeline"].insert(3, {"tick": 15, "ops": [{"op": "despawn", "entity": "core"}]}),
                      [("entity_not_live", "/timeline/4/ops/0/entity"), ("entity_not_live", "/timeline/4/ops/1/entity")]),
    "interp_on_spawn": (lambda d: d["timeline"][0]["ops"].insert(1, {"op": "transform", "entity": "core", "transform": T1, "duration": 5}),
                        [("interpolation_on_spawn_tick", "/timeline/0/ops/1/duration")]),
    "duplicate_op": (lambda d: d["timeline"][1]["ops"].append({"op": "transform", "entity": "core", "transform": T0, "duration": 3}),
                     [("duplicate_op", "/timeline/1/ops/1/op")]),
    "unknown_model": (setp(["timeline", 2, "ops", 0, "model"], "testfx:fixture/zzz"), [("unknown_reference", "/timeline/2/ops/0/model")]),
    "unknown_entity": (setp(["timeline", 2, "ops", 1, "entity"], "ghost"), [("unknown_reference", "/timeline/2/ops/1/entity")]),
    "bad_model_key": (setp(["models", 1], "Bad Key"), [("invalid_value", "/models/1"), ("unknown_reference", "/timeline/2/ops/0/model")]),
    "quat_not_normalized": (setp(["timeline", 1, "ops", 0, "transform", "rotation"], [0, 0.5, 0, 0.5]),
                            [("invalid_value", "/timeline/1/ops/0/transform/rotation")]),
    "particle_missing_color": (lambda d: d["timeline"][2]["ops"][1].pop("color"), [("missing_field", "/timeline/2/ops/1/particle")]),
    "particle_extra_data": (setp(["timeline", 2, "ops", 2, "size"], 1), [("invalid_value", "/timeline/2/ops/2/particle")]),
    "particle_unsupported": (setp(["timeline", 2, "ops", 2, "particle"], "minecraft:block"), [("unsupported_particle", "/timeline/2/ops/2/particle")]),
    "sound_bad_category": (setp(["timeline", 0, "ops", 1, "category"], "loud"), [("invalid_value", "/timeline/0/ops/1/category")]),
    "unknown_op": (setp(["timeline", 2, "ops", 2, "op"], "explode"), [("invalid_value", "/timeline/2/ops/2/op")]),
    "out_of_range": (setp(["timeline", 2, "ops", 1, "count"], 9999), [("out_of_range", "/timeline/2/ops/1/count")]),
    "duplicate_entity": (lambda d: d["entities"].append(copy.deepcopy(d["entities"][0])), [("duplicate_id", "/entities/1/id")]),
}


def main():
    (HERE / "valid" / "minimal.fxp.json").write_text(json.dumps(BASE, indent=2) + "\n")
    expected = {}
    for name, (fn, errs) in sorted(CASES.items()):
        (HERE / "invalid" / f"{name}.fxp.json").write_text(json.dumps(mut(fn), indent=2) + "\n")
        expected[name] = [{"code": c, "pointer": p} for c, p in errs]
    (HERE / "invalid" / "expected.json").write_text(json.dumps(expected, indent=2) + "\n")
    print(f"{len(CASES)} invalid + 1 valid")


if __name__ == "__main__":
    main()
