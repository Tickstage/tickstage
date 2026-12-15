"""Synthetic I/O fixtures only. The game, Java and MC Pilot are never invoked."""
import contextlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock
from zipfile import ZipFile

from PIL import Image
import evidence as ev
import live


class EvidenceTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.game, self.offline, self.bundle = [self.root / d for d in ("mock", "offline", "bundle")]
        for folder in (self.game, self.offline, self.bundle):
            folder.mkdir()

        def entry(name):
            path = self.bundle / name
            return {"path": name, "size": path.stat().st_size,
                    "sha1": ev.sha(path, "sha1"), "sha256": ev.sha(path)}

        with ZipFile(self.bundle / "pack.zip", "w") as archive:
            archive.writestr("pack.mcmeta", "{}")
        pack = entry("pack.zip")
        effect = {"id": "fixture", "namespace": "synthetic", "version": "0.1.0"}
        ev.write(self.bundle / "playback.json", {
            "format": "studio-fx-playback", "formatVersion": 1, "effect": effect,
            "durationTicks": 10, "target": {"minecraft": ev.MC}, "resourcePack": pack})
        ev.write(self.bundle / "scene.json", {})
        playback = entry("playback.json")
        ev.write(self.bundle / "manifest.json", {
            "format": "studio-fx-bundle", "formatVersion": 1, "target": {"minecraft": ev.MC},
            "resourcePack": pack, "effects": [{**effect, "durationTicks": 10, "playback": playback,
                                              "preview": entry("scene.json")}]})
        ev.write(self.offline / "layers.json", {
            "format": "studio-fx-target-layers", "formatVersion": 1,
            "effect": {**effect, "playbackSha256": playback["sha256"]},
            "resourcePack": pack, "anchor": {"position": [0, 0, 0], "yaw": 0}})
        camera = {"eye": [0, 3.5, 8], "target": [0, 1.2, 0], "fovY": 70}
        size = [200, 100]
        self.ticks = [3, 3.5, 6]
        frames = []
        for index, tick in enumerate(self.ticks):
            name = f"frame{index}.png"
            Image.new("RGB", size, (index, 0, 255)).save(self.offline / name)
            frames.append({"tick": tick, "file": name})
        ev.write(self.offline / "report.json", {
            "format": "studio-fx-target-preview-report", "formatVersion": 2, "faithfulModels": True,
            "verify": {"ok": True}, "resourcePack": pack, "effect": "synthetic:fixture@0.1.0",
            "lighting": {"timeOfDay": 6000, "gamma": 0.5},
            "render": {"size": size, "time": 6000, "camera": camera, "frames": frames}})

        view = ev.profile(self.offline)
        game_frames = []
        for index, tick in enumerate(self.ticks):
            name = f"mock{index}.png"
            Image.new("RGB", size, (255, index, 0)).save(self.game / name)
            sample = {k: view[k] for k in ("eye", "yaw", "pitch", "gamma", "size", "fov", "time")}
            sample.update(tick=tick, serverTick=100+int(tick), startTick=100, partialTick=tick % 1,
                          minecraft=ev.MC, runId="mock", particles="ALL", packs=["vanilla", "file/tickstage.zip"],
                          clear=True, hudHidden=True, clouds="OFF", renderDistance=6,
                          renderer="mock", glVersion="mock")
            game_frames.append({"tick": tick, "sample": sample, "path": name, "width": size[0],
                                "height": size[1], "sha256": ev.sha(self.game / name)})
        hashes = {k + "Sha256": "1"*64 for k in ("plugin", "paper", "client", "probe", "director", "mcPilot", "program")}
        self.doc = {"schemaVersion": 1, "backend": ev.BACKEND, "ok": True, "state": "complete",
                    "profile": view, "runId": "mock", "frames": game_frames, "cleanup": {"stopped": True},
                    "server": {"runId": "mock", "stage": ev.STAGE, "packSha1": pack["sha1"],
                               "minecraft": ev.MC, "startTick": 100, "effect": effect["id"]},
                    "bundle": ev.bundle_files(self.bundle, "fixture")[0], "runtime": hashes}
        ev.write(self.game / "report.json", self.doc)

    def test_side_by_side_native_dimensions_and_order_without_pixel_gate(self):
        out = self.root / "review"
        report = ev.compare(self.game, self.offline, out)
        self.assertEqual("pending", report["visualReview"])
        self.assertEqual(self.ticks, [x["tick"] for x in report["pairs"]])
        with Image.open(out / report["pairs"][1]["path"]) as image:
            self.assertEqual((400, 132), image.size)
            self.assertEqual((1, 0, 255), image.getpixel((5, 50)))
            self.assertEqual((255, 1, 0), image.getpixel((205, 50)))
        with self.assertRaises(FileExistsError):
            ev.compare(self.game, self.offline, out)

    def test_platform_is_not_the_flat_acceptance_world(self):
        path = self.offline / "report.json"
        report = ev.read(path)
        for stage, ground in (("platform", "tickstage"), (ev.STAGE, "none")):
            report["lighting"].update(stage=stage, groundTexture=ground)
            ev.write(path, report)
            with self.assertRaisesRegex(ValueError, "stage flat"):
                ev.profile(self.offline)

    def test_no_subprocess_or_runtime_for_offline_cli(self):
        for argv in [["check", "--bundle", self.bundle, "--offline", self.offline],
                     ["verify", "--evidence", self.game, "--bundle", self.bundle],
                     ["compare", "--evidence", self.game, "--offline", self.offline, "--out", self.root/"pair"]]:
            with mock.patch("subprocess.Popen", side_effect=AssertionError("unexpected process")), \
                    mock.patch.dict("sys.modules", {"runtime": None}), \
                    contextlib.redirect_stdout(io.StringIO()) as stdout:
                self.assertEqual(0, live.main(list(map(str, argv))))
                self.assertTrue(json.loads(stdout.getvalue())["ok"])

    def test_explicit_opt_in_is_required_by_parser(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as stderr:
            live.parser().parse_args(["capture", "--offline", "unused", "--bundle", "unused",
                                      "--out", "unused", "--plugin", "unused", "--paper-runtime", "unused",
                                      "--client-cache", "unused"])
        self.assertIn("--final-acceptance", stderr.getvalue())

    def test_no_abbreviated_opt_in(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            live.parser().parse_args(["capture", "--offline", "unused", "--bundle", "unused",
                                      "--out", "unused", "--plugin", "unused", "--paper-runtime", "unused",
                                      "--client-cache", "unused", "--final"])

    def test_review_binds_the_final_report(self):
        review = ev.compare(self.game, self.offline, self.root / "pending", pending=self.doc)
        self.assertEqual(review["captureReportSha256"], ev.sha(self.game / "report.json"))

    def test_no_partial_or_wrong_source(self):
        for key, value in [("state", "failed"), ("frames", self.doc["frames"][:1]),
                           ("cleanup", {"stopped": False}), ("backend", "offline")]:
            ev.write(self.game / "report.json", {**self.doc, key: value})
            with self.subTest(key), self.assertRaises(ValueError):
                ev.verify(self.game)

    def test_camera_clock_hud_and_pack_drift(self):
        sample = self.doc["frames"][1]["sample"]
        for key, value in [("fov", 80), ("hudHidden", False), ("time", 18000), ("partialTick", 0.1),
                           ("yaw", 0), ("serverTick", 105), ("packs", ["vanilla"]), ("runId", "other")]:
            with self.subTest(key), self.assertRaises(ValueError):
                ev.check_sample({**sample, key: value}, self.doc["profile"], 3.5, "mock")

    def test_reject_same_file_even_for_identical_hash(self):
        source = self.offline / "frame0.png"
        os.link(source, self.game / "reused.png")
        self.doc["frames"][0].update(path="reused.png", sha256=ev.sha(source))
        ev.write(self.game / "report.json", self.doc)
        with self.assertRaisesRegex(ValueError, "独立来源"):
            ev.compare(self.game, self.offline, self.root / "comparison")

    def test_changed_or_escaped_file(self):
        ev.write(self.game / "report.json", self.doc)
        (self.game / "mock0.png").write_bytes((self.game / "mock1.png").read_bytes())
        with self.assertRaises(ValueError):
            ev.verify(self.game)
        with self.assertRaises(ValueError):
            ev.member(self.game, "../offline/frame0.png")

    def test_offline_replaced(self):
        (self.offline / "frame0.png").write_bytes((self.offline / "frame2.png").read_bytes())
        with self.assertRaises(ValueError):
            ev.compare(self.game, self.offline, self.root / "replacement")

    def test_shutdown_still_attempts_both_owned_instances_on_error(self):
        from runtime import Acceptance
        fake = Acceptance.__new__(Acceptance)
        fake.doc = {}
        fake.started = [("server", "paper-fixture"), ("client", "client-fixture")]
        fake.mct = mock.Mock(side_effect=[RuntimeError("unavailable"), {"stopped": True}])
        with self.assertRaisesRegex(ValueError, "停机"):
            fake.stop()
        self.assertEqual([mock.call("client", "stop", "client-fixture", timeout=45),
                          mock.call("server", "stop", "paper-fixture", timeout=45)], fake.mct.mock_calls)
        self.assertEqual({"stopped": False, "unconfirmed": ["client"]}, fake.doc["cleanup"])

    def test_bundle_mutation(self):
        ev.write(self.bundle / "playback.json", {})
        with self.assertRaises(ValueError):
            ev.verify(self.game, self.bundle)


if __name__ == "__main__":
    unittest.main()
