"""A13 failure paths and accounting without requiring any game or Ember installation."""
from copy import deepcopy
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

REPO = Path(__file__).resolve().parents[2]
CHECK = REPO / "acceptance/checks/A13.sh"


class EmberAcceptance(unittest.TestCase):
    def test_material_mutations(self):
        with patch.object(sys, "path", [str(CHECK.parent), *sys.path]):
            from A13_material import check_materials
        source = dict(outliner=[dict(name="veil_0", uuid="a"), dict(name="veil_1", uuid="b")])
        sidecar = {"animations": {"deploy": {"veil_0": [
            dict(channel="opacity", time=0.60, data_points=[{"x": 0.35}])
        ]}}}
        track = dict(name="veil_0", type="bone", keyframes=[
            dict(channel="ember_opacity", time=0.60, data_points=[{"x": 0.35}])
        ])
        original = dict(source, animations=[dict(name="deploy", animators={"a": track})])
        self.assertEqual(check_materials(source, sidecar, original), 1)
        for kind in ("bone", "name", "time", "value", "channel", "duplicate", "missing"):
            with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, "材质"):
                damaged = deepcopy(original)
                animators = damaged["animations"][0]["animators"]
                frames = animators["a"]["keyframes"]
                if kind == "bone":
                    animators["b"] = animators.pop("a")
                    animators["b"]["name"] = "veil_1"
                elif kind == "name":
                    animators["a"]["name"] = "veil_1"
                elif kind == "time":
                    frames[0]["time"] = 0.66
                elif kind == "value":
                    frames[0]["data_points"][0]["x"] = 0
                elif kind == "channel":
                    frames[0]["channel"] = "ember_color"
                elif kind == "duplicate":
                    frames.append(frames[0])
                else:
                    frames.clear()
                check_materials(source, sidecar, damaged)

    def test_missing_probe_target_fails_even_without_live_dependencies(self):
        with patch.object(sys, "path", [str(CHECK.parent), *sys.path]), tempfile.TemporaryDirectory() as temp:
            from A13_live import live
            dest = Path(temp)
            (dest / "blueprints").mkdir()
            blueprint = dict(animations=[{"name": "cast"}], outliner=[dict(uuid="hand", name="hand_r")])
            (dest / "blueprints/prism_colossus.bbmodel").write_text(json.dumps(blueprint))
            models = {"prism_colossus": dict(animations=["cast"], locators={})}
            def probe(assets):
                return live(dest, dest, dest, {"models": assets}, None, self.assertTrue)
            with patch.dict(os.environ, {}, clear=True):
                for assets in ({}, {"prism_colossus": {"animations": []}}):
                    with self.assertRaisesRegex(AssertionError, "缺少"):
                        probe(assets)
                for key in ("MODEL", "CLIP", "BONE"):
                    with self.subTest(key=key), patch.dict(os.environ, {"TICKSTAGE_EMBER_" + key: "absent"}):
                        with self.assertRaisesRegex(AssertionError, "缺少"):
                            probe(models)
                skipped = probe(models)
                self.assertFalse(skipped["verified"])
                self.assertIn("TICKSTAGE_EMBER_PAPER_JAR", skipped["reason"])

    def test_tools_required(self):
        for missing in ("COMPILER", "VALIDATOR"):
            with self.subTest(tool=missing), tempfile.TemporaryDirectory() as temp:
                result = Path(temp) / "result.json"
                env = dict(os.environ, ACCEPT_WORK=temp, ACCEPT_REPO=str(REPO), ACCEPT_RESULT=str(result),
                           TICKSTAGE_EMBER_COMPILER="/usr/bin/true", TICKSTAGE_EMBER_VALIDATOR="/usr/bin/true")
                del env["TICKSTAGE_EMBER_" + missing]
                run = subprocess.run([CHECK], env=env, capture_output=True)
                self.assertEqual(run.returncode, 1)
                doc = json.loads(result.read_text())
                self.assertEqual(doc["status"], "fail")
                self.assertIn("TICKSTAGE_EMBER_" + missing, doc["reason"])
                self.assertFalse(doc["steps"])

    def test_rejects_unverified_or_incomplete_reports(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, ACCEPT_WORK=temp, ACCEPT_RESULT="unused"):
            spec = importlib.util.spec_from_file_location("a13", CHECK.with_name("A13_check.py"))
            check = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(check)
            track = dict(assetKind="model", assetId="actor", logical="/models/actor")
            report = dict(inventory=[track], dispositions=[], occurrences=[], accepted=[],
                          output=dict(compiler=dict(ran=False, verified=False)))
            with self.assertRaisesRegex(RuntimeError, "不完整"):
                check.inspect(report, Path(temp))
            report["dispositions"] = [dict(track, decision="baked", features=["ember.model"])]
            with self.assertRaisesRegex(RuntimeError, "未调用"):
                check.inspect(report, Path(temp))
            report["occurrences"] = [dict(level="unsupported", reason=None)]
            with self.assertRaisesRegex(RuntimeError, "降级理由"):
                check.inspect(report, Path(temp))


if __name__ == "__main__":
    unittest.main()
