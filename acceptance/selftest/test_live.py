"""Run with python3 -m unittest discover -s acceptance/selftest -p test_live.py."""
import copy
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "acceptance/lib"))

from live_assert import check_outcomes, compare, health, residue, rewards, validate_inputs
from live_project import preview_bundle, change_damage, load, make_project, save, sha
from live_visual import bone_snapshot, measure


class ProjectTest(unittest.TestCase):
    def test_one_display_query_can_cross_a_second(self):
        def row(at, n, instance="effect"):
            return f'[{at}] [Server thread/INFO]: "studiofxplayer:instance": "{instance}", UUID: [I; 0, 0, 0, {n}]'
        rows = [row("23:43:28" if n < 2 else "23:43:29", n) for n in range(20)]
        self.assertEqual(bone_snapshot(rows + [row("23:43:29", 21, "other")], "effect"),
                         (23 * 3600 + 43 * 60 + 28, rows))
        midnight = [row("23:59:59", 1), row("00:00:00", 2)]
        self.assertEqual(bone_snapshot(midnight, "effect"), (86399, midnight))
        for bad in ([], [row("00:00:00", 1, "other")], rows + [rows[-1]],
                    rows + [row("23:43:28", 21)], rows + [row("23:43:30", 21)]):
            with self.assertRaises(ValueError):
                bone_snapshot(bad, "effect")

    def test_outcome_cross_check(self):
        original = dict(winner="party", reason="victory", durationTicks=154, digest="123")
        check_outcomes(original, original, original)
        for field in original:
            changed = {**original, field: "different"}
            for cases in ((original, changed, original), (changed, original, original),
                          (changed, changed, original), (original, original, changed)):
                with self.assertRaisesRegex(ValueError, field):
                    check_outcomes(*cases)

    def test_yaw_override_only_applies_to_preview_copy(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            save(root / "compile-report.json", {"status": "ok"})
            (root / "resourcepack.zip").write_bytes(b"pack")
            for i, (default, override) in enumerate(((False, True), (True, False), (True, None))):
                source = {"anchor": {"followYaw": default, "offset": 3}, "effect": {}, "target": {}}
                save(root / "test.fxp.json", source)
                target = root / str(i)
                preview_bundle(root, target, {"fxp": "test.fxp.json", "binding": {"followYaw": override}})
                expected = default if override is None else override
                self.assertEqual(load(target / "test.fxp.json")["anchor"], {"followYaw": expected, "offset": 3})
                self.assertEqual(load(root / "test.fxp.json"), source)
                playback = load(target / "manifest.json")["effects"][0]["playback"]
                self.assertEqual(playback["sha256"], sha(target / "test.fxp.json"))

    def test_phase_alone_is_not_a_custom_skill(self):
        with tempfile.TemporaryDirectory() as folder:
            with self.assertRaisesRegex(ValueError, "阶段特效"):
                make_project(REPO / "examples/projects/prism-choir", Path(folder) / "copy", False)

    def test_override_preserves_authored_files_and_binds_original_names(self):
        with tempfile.TemporaryDirectory() as folder:
            source, dest = Path(folder) / "input", Path(folder) / "copy"
            make_project(REPO / "examples/projects/prism-choir", source, True)
            # Turn the fixture back into a supplied project with distinct ids.
            manifest = load(source / "tickstage.project.json")
            manifest["id"] = "custom-test"
            manifest["combat"]["skills"].pop()
            manifest["combat"]["encounters"].pop()
            for kind in ("skills", "encounters"):
                (source / "combat" / kind / "accept_live.json").unlink()
            manifest["fx"]["fx.custom"] = manifest["fx"]["fx.prism_shatter"]
            save(source / "tickstage.project.json", manifest)
            skills = source / "combat/skills/core.json"
            rows = load(skills)
            strike = next(r for r in rows if r["id"] == "colossal_strike")
            strike["id"] = "custom-strike"
            strike["fx"]["release"]["ref"] = "fx.custom"
            save(skills, rows)
            mobs = source / "combat/mobs/core.json"
            mobs.write_text(mobs.read_text().replace("colossal_strike", "custom-strike"))
            original = sha(skills)
            case = make_project(source, dest, False)
            self.assertEqual((case["project"], case["skill"], case["ref"]), ("custom-test", "custom-strike", "fx.custom"))
            self.assertFalse(case["defaultBinding"])
            change_damage(dest, case)
            self.assertEqual(sha(skills), original)
            self.assertNotEqual(sha(dest / case["skillFile"]), original)


class ChecksTest(unittest.TestCase):
    def test_sequence_changes_and_first_tick(self):
        paper = {"format": "studio.replay", "seed": 7, "durationTicks": 7,
                 "summary": {"durationTicks": 7, "digest": "0011223344556677", "winner": "party", "reason": "victory"},
                 "events": [{"tick": 1, "type": "cast", "actor": "a", "ability": "one"},
                            {"tick": 2, "type": "cast", "actor": "b", "ability": "two"},
                            {"tick": 3, "type": "phase", "actor": "a", "from": "x", "phase": "y"}],
                 "frames": [{"tick": i} for i in range(7)], "checkpoints": []}
        self.assertIsNone(compare(paper, paper)["firstDifference"])
        for section, index, key, value, tick in [
            ("events", 0, "ability", "wrong", 1), ("events", 1, "actor", "a", 2),
            ("events", 2, "tick", 6, 3), ("events", 2, "phase", "z", 3),
            ("frames", 4, "state", "wrong", 4),
            ("summary", None, "digest", "1234567801234567", 7),
            ("summary", None, "winner", "enemy", 7), ("summary", None, "reason", "wipe", 7),
        ]:
            with self.subTest(key=key):
                other = copy.deepcopy(paper)
                row = other[section] if index is None else other[section][index]
                row[key] = value
                self.assertEqual(compare(paper, other)["firstDifference"]["tick"], tick)

    def test_reject_missing_and_injected_inputs(self):
        meta = {"result": "finished", "pureAuto": False, "externalInputs": 2,
                "controlHistory": [{"op": "take", "detail": "pose/scripted", "actor": "tester"}],
                "rerun": {"mode": "external", "end": "natural", "players": ["player#1"],
                          "inputs": {"total": 3, "poses": 1, "director": 1, "actor": 1,
                                     "skipped": 0, "unprocessedAtStop": 0}}}
        inputs = [{"kind": "director", "op": "control", "actor": "tester", "control": "scripted"},
                  {"kind": "pose", "actor": "tester"},
                  {"kind": "external_damage", "actor": "tester", "target": "boss", "note": "player#1:melee", "amount": 1}]
        validate_inputs(meta, inputs, True)
        for invalid in (inputs[:-1], [dict(inputs[0], op="phase"), *inputs[1:]],
                        [*inputs[:2], dict(inputs[2], note="injected")]):
            with self.assertRaises(ValueError):
                validate_inputs(meta, invalid, True)

    def test_inventory_is_delta_and_checks_weighted_rolls(self):
        table = load(REPO / "examples/projects/prism-choir/combat/drops/colossus.json")
        good = Counter({"minecraft:amethyst_shard": 4, "minecraft:amethyst_block": 1})
        rewards(table, Counter(), good)
        for invalid in (Counter(), Counter({"minecraft:amethyst_shard": 4}),
                        Counter({"minecraft:amethyst_shard": 6, "minecraft:amethyst_block": 2})):
            with self.assertRaises(ValueError):
                rewards(table, Counter(), invalid)
        with self.assertRaises(ValueError):
            rewards(table, good, good)

    def test_real_hp_drop_is_required(self):
        full = {"health": 20, "maxHealth": 20, "isDead": False, "absorption": 0, "onDeathScreen": False}
        health(full, dict(full, health=16), 4)
        for remaining in (20, 15.98, 13):
            with self.assertRaises(ValueError):
                health(full, dict(full, health=remaining), 4)

    def test_empty_is_not_missing_or_still_owned(self):
        for values in ({}, {"owned": '{"s":1}'}, {"owned": "{}", "orphansBySession": "{}", "orphans": "1"}):
            with self.assertRaises((ValueError, KeyError)):
                residue(values, "s")

    def test_bone_thresholds_and_wrong_asset(self):
        timeline = {"durationTicks": 12, "entities": [
            {"spawnTick": 5, "cancelTick": 6, "updates": [], "itemModel": "x:arm", "yaw": 180,
             "interpolationDuration": 1, "transformation": {"translation": [0, 0, 0],
                "scale": [1, 1, 1], "left_rotation": [0, 0, 0, 1], "right_rotation": [0, 0, 0, 1]}}]}
        line = ('"minecraft:item_model": "x:arm", Pos: [0d, 1d, 2d], Rotation: [180f, 0f], '
                'translation: [0f, 0f, 0f], left_rotation: [0f, 0f, 0f, 1f], '
                'right_rotation: [0f, 0f, 0f, 1f], scale: [1f, 1f, 1f], interpolation_duration: 1')
        self.assertEqual(measure([line], timeline, 4, [0, 1, 2])["tickDelta"], 1)
        for bad, tick in [(line, 3), (line.replace("180f", "169f"), 5),
                          (line.replace("0d", "0.251d"), 5), (line.replace("arm", "head"), 5)]:
            with self.assertRaises(ValueError):
                measure([bad], timeline, tick, [0, 1, 2])


if __name__ == "__main__":
    unittest.main()
