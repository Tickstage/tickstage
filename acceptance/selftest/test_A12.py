"""Negative controls for the live Model Engine assertions, no jars or game needed."""
import gzip
import io
import json
import sys
import zipfile
import unittest
from contextlib import nullcontext
from tempfile import TemporaryDirectory
from pathlib import Path
from unittest.mock import Mock, patch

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
    def test_midnight_uses_only_this_launch_and_preserves_offsets(self):
        with TemporaryDirectory() as tmp, patch.object(a12.time, "sleep"):
            latest = Path(tmp) / "latest.log"
            old = b"[bootstrap] Loading Paper old\nResource pack zipped.\n"
            first = b"[bootstrap] Loading Paper new\n"
            (latest.parent / "older.log.gz").write_bytes(gzip.compress(old))
            latest.write_bytes(old)
            log = a12.PaperLog(latest)
            with self.assertRaises(ValueError):
                log.read()
            (latest.parent / "previous.log.gz").write_bytes(gzip.compress(old))
            latest.write_bytes(first)
            self.assertEqual(log.read(), first)
            offset = len(log.read())
            latest.write_bytes(b"cast\n")
            with self.assertRaises(ValueError):
                log.read()
            (latest.parent / "midnight.log.gz").write_bytes(gzip.compress(first + b"spawn\n"))
            self.assertEqual(log.read(), first + b"spawn\ncast\n")
            self.assertEqual(log.read()[offset:], b"spawn\ncast\n")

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

    def test_resource_pack_must_match_blueprint_frame_order(self):
        def archive(order):
            data = io.BytesIO()
            with zipfile.ZipFile(data, "w") as pack:
                pack.writestr("pack.mcmeta", "{}")
                pack.writestr("assets/modelengine/models/amber/arm.json", "{}")
                tex = "assets/modelengine/textures/entity/amber_0.png"
                pack.writestr(tex, b"sample")
                if order is not None:
                    pack.writestr(tex + ".mcmeta", json.dumps({"animation": {"frames": order}}))
            return data

        sequences = {"amber_0.png": [1, 0]}
        for order in (None, [], [0, 1]):
            with self.assertRaises(ValueError):
                a12.assets(archive(order), {"amber"}, sequences)
        self.assertEqual(len(a12.assets(archive([1, 0]), {"amber"}, sequences)), 3)

    def test_ground_cleanup_is_scoped_and_requires_positive_empty_check(self):
        check = Mock(started=True, live_pid=42, player="Observer", work=Path("."))
        check.pid.return_value = 42
        check.server.return_value = ["Observer has the following entity data: [0.0d, -60.0d, 5.0d]"]
        a12.ModelCheck.clear_ground(check, "after")
        item, xp, verify = [call.args[0] for call in check.server.call_args_list]
        for command, kind in [(item, "item"), (xp, "experience_orb")]:
            selector = f"@e[type=minecraft:{kind},x=0,y=-60,z=0,distance=..24]"
            self.assertEqual(command, "minecraft:execute in minecraft:overworld run minecraft:kill " + selector)
            self.assertIn("unless entity " + selector, verify)
        for player in ("Other", "OtherObserver", "<Chat> Observer", ""):
            check.server.return_value = ([f"{player} has the following entity data: [1.0d, 2.0d, 3.0d]"]
                                         if player else [])
            with self.assertRaises(ValueError):
                a12.ModelCheck.clear_ground(check, "before")
        check.server.reset_mock()
        for started, pid in [(False, 42), (True, 43)]:
            check.started = started
            check.pid.return_value = pid
            with self.assertRaises(ValueError):
                a12.ModelCheck.clear_ground(check, "before")
            check.server.assert_not_called()

    def test_cleanup_failure_restores_client_after_shutdown(self):
        for prior in (None, b"original"):
            for pid in (42, 43):
                with self.subTest(prior=prior, pid=pid), TemporaryDirectory() as tmp:
                    check = object.__new__(a12.ModelCheck)
                    check.game = check.work = Path(tmp)
                    pack = check.game / "resourcepacks" / a12.PACK
                    pack.parent.mkdir()
                    pack.write_bytes(b"test")
                    options = check.game / "options.txt"
                    options.write_bytes(b"test")
                    check.previous_pack, check.options = prior, b"options"
                    check.started = check.installed = True
                    check.seated = False
                    check.live_pid, check.player, check.target = 42, "Observer", "boss"
                    check.pid = Mock(return_value=pid)
                    check.build = check.start = check.preserve = Mock()
                    check.step = lambda *_: nullcontext()
                    check.exercise = lambda: setattr(check, "summoned", True)
                    check.down = lambda: setattr(check, "started", False)
                    check.server = Mock(return_value=[])
                    with self.assertRaisesRegex(ValueError, "已更换" if pid != 42 else "验空"):
                        check.run_all()
                    if pid != 42:
                        check.server.assert_not_called()
                    self.assertFalse(check.started)
                    self.assertEqual(options.read_bytes(), check.options)
                    self.assertEqual(pack.read_bytes() if pack.exists() else None, prior)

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
