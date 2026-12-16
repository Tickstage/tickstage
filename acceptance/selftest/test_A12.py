"""Negative controls for the live Model Engine assertions, no jars or game needed."""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "checks"))
import A12_live as a12

LOG = """running Paper version 1.21.11-133
[ModelEngine] Enabling ModelEngine vR4.0.9.17
[MythicMobs] MythicMobs configuration file loaded successfully
[MythicMobs] MythicMobs Premium v5.13.0.5 successfully loaded
[ModelEngine] [S] Compatibility applied: MythicMobs
[ModelEngine] [A] Importing amber.bbmodel.
[ModelEngine] [A] Resource pack zipped.
"""
CAST = "[12:17:31] [MythicMobs] +--- Running Skill amber_Cast_spin Async from MetaSkillMechanic\n"
STATE = "[12:17:31] [MythicMobs] |----- Executing SkillMechanic CustomMechanic:StateMechanic with power 1 (line: state{mid=amber;s=spin;loop=ONCE} @self)\n"


class TestA12(unittest.TestCase):
    def test_import_needs_own_id_and_clean_log(self):
        ids = {"amber"}
        self.assertEqual(a12.check_log(LOG, ids)["models"], ["amber"])
        for broken in [LOG.replace("amber", "other"), LOG.replace("R4.0.9", "R4.0.8"),
                       LOG + "[ModelEngine] [A] --Error: Unknown format.\n",
                       LOG + "[Server thread/WARN]: [MythicMobs] Bad skill\n",
                       LOG + "[ModelEngine] [A] Failed to load model\n"]:
            with self.assertRaises(ValueError):
                a12.check_log(broken, ids)

    def test_only_executed_states_of_the_correct_model_count(self):
        boss = {"casts": {"spin": "amber_Cast_spin"}}
        keys = [{"channel": "rotation", "time": t, "data_points": [{"x": t}]} for t in (0, 1)]
        clips = {"spin": {"length": 1, "animators": {"arm": {"keyframes": keys}}}}
        def check(window):
            return a12.trace(window, boss, "amber", clips)
        self.assertEqual(check(CAST + CAST + STATE), (["amber_Cast_spin"], [("12:17:31", "spin", 1)]))
        for window in [STATE + CAST, CAST + STATE.replace("Executing", "Evaluating"),
                       CAST + STATE.replace("mid=amber", "mid=other"), CAST.replace("spin", "other") + STATE]:
            self.assertFalse(check(window)[1])
        with self.assertRaises(ValueError):
            check(CAST + STATE.replace("s=spin", "s=missing"))
        keys[1]["data_points"] = keys[0]["data_points"]
        self.assertFalse(check(CAST + STATE)[1])

    def test_blank_static_and_no_cast_images_fail(self):
        def frame(start):
            return b"".join((b"\xff"*3 if start <= x < start + 40 else b"\0"*3) for x in range(640))*360
        images = {Path(str(i)): frame(i) for i in (0, 240, 242, 244, 270)}
        before, a, b, c, attack = images
        with patch.object(a12, "pixels", side_effect=images.get):
            for idle, fight in [([before]*3, [attack]), ([a]*3, [attack]), ([a,b,c], [a,b]), ([a,b,c], [before])]:
                with self.assertRaises(ValueError):
                    a12.visual(before, idle, fight)
            self.assertEqual(a12.visual(before, [a,b,c], [attack])["strongest"], attack.name)


if __name__ == "__main__":
    unittest.main()
