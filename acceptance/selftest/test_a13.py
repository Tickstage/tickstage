"""A13 failure paths and accounting without requiring any game or Ember installation."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

REPO = Path(__file__).resolve().parents[2]
CHECK = REPO / "acceptance/checks/A13.sh"


class EmberAcceptance(unittest.TestCase):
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
