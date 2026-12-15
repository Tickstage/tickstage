"""视频强校验、逐帧听者轨迹空间化、关键音截断告警。在 studio/ 下运行：

    PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s combat/sound/tests -v
"""

import base64
import hashlib
import json
import os
import struct
import subprocess
import sys
import unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from test_combat_sound import HAVE_FF, MAP, STUDIO, FakeInputs, load_map, mini_replay, run_cli, tmpdir  # noqa: E402
from combat_sound import tail, track  # noqa: E402
from combat_sound.errors import Fail  # noqa: E402
from combat_sound.plan import Planner  # noqa: E402
from combat_sound.render import choose_listener  # noqa: E402
from combat_sound.timemap import TimeMap  # noqa: E402

sys.path.insert(0, os.path.join(STUDIO, "audio"))
from studio_audio import dsp  # noqa: E402

CFG = load_map().mix["spatial"]


def track_doc(cams, segments=None):
    """按导演层 listener_track 的格式编码（eye, target, fov）。"""
    raw = b"".join(struct.pack("<7f", *e, *t, fov) for e, t, fov in cams)
    n = len(cams)
    return {"format": track.FORMAT, "version": 1, "source": "rendered-camera", "frames": n, "fps": 30, "encoding": "base64-f32le",
            "data": base64.b64encode(raw).decode(), "sha256": hashlib.sha256(raw).hexdigest(),
            "segments": segments or [{"fromFrame": 0, "toFrame": n, "shot": 0, "kind": "fixed", "cut": False, "firstPerson": False}]}


class TrackDecodeTest(unittest.TestCase):
    def test_roundtrip_and_strict_failures(self):
        cams = [([float(k), 70.0, 10.0], [0.0, 65.0, 0.0], 60.0) for k in range(5)]
        t = track.decode({"listenerTrack": track_doc(cams)}, 5)
        self.assertEqual(len(t.cams), 5)
        self.assertEqual(t.at(3)[0], [3.0, 70.0, 10.0])
        self.assertIsNone(track.decode({}, 5), "旧报告没有轨迹 → None（由调用方如实回退）")
        with self.assertRaises(Fail) as cm:
            track.decode({"listenerTrack": track_doc(cams)}, 6)
        self.assertEqual(cm.exception.diags[0].code, "listener_track_mismatch")
        bad = track_doc(cams)
        bad["sha256"] = "0" * 64
        with self.assertRaises(Fail) as cm:
            track.decode({"listenerTrack": bad}, 5)
        self.assertEqual(cm.exception.diags[0].code, "listener_track_invalid")

    def test_camera_file_returns_exact_frame_in_studio_audio(self):
        """切镜处相邻两帧机位截然不同：studio-audio 在 cue 的 tick（frame/fps×20）上必须恰好取回第 frame 帧，不混入邻帧。"""
        from studio_audio import mix
        for fps in (24, 30, 60):
            cams = [([float(k % 2) * 40 - 20, 70.0 + k, 5.0], [0.0, 65.0, float(k)], 60.0) for k in range(90)]
            t = track.decode({"listenerTrack": track_doc(cams)}, 90)
            with tmpdir() as tmp:
                p = os.path.join(tmp, "l.json")
                with open(p, "w") as f:
                    json.dump(track.camera_file(t, fps), f)
                lis = mix.Listener.from_file(p)
                for frame in range(90):
                    eye, tgt = lis.at(frame / fps * 20.0)
                    self.assertEqual((list(eye), list(tgt)), (t.cams[frame][0], t.cams[frame][1]), f"fps {fps} 帧 {frame}")

    def test_cut_detection(self):
        cams = [([0.0, 70.0, 10.0], [0.0, 65.0, 0.0], 60.0)] * 10
        segs = [{"fromFrame": 0, "toFrame": 4, "cut": False, "firstPerson": False},
                {"fromFrame": 4, "toFrame": 7, "cut": False, "firstPerson": False},  # 平滑推移：不算切
                {"fromFrame": 7, "toFrame": 10, "cut": True, "firstPerson": False}]
        t = track.decode({"listenerTrack": track_doc(cams, segs)}, 10)
        self.assertFalse(t.crosses_cut(0, 6))
        self.assertTrue(t.crosses_cut(5, 8))
        self.assertFalse(t.crosses_cut(7, 9))


class PlaceTest(unittest.TestCase):
    def test_handedness_matches_studio_audio(self):
        for eye, tgt in (([0, 2, 0], [0, 1, 10]), ([5, 4, 5], [-3, 1, -2]), ([-8, 3, 1], [4, 1, 1.5])):
            self.assertEqual([round(x, 9) for x in track.listener_right(eye, tgt)], [round(x, 9) for x in dsp.listener_right(eye, tgt)])

    def test_mirror_flips_pan_and_studio_audio_agrees(self):
        tgt, left, right = [0.0, 65.0, 0.0], [0.0, 65.0, -4.0], [0.0, 65.0, 4.0]
        east, west = [14.0, 68.0, 0.0], [-14.0, 68.0, 0.0]
        for p in (left, right):
            a, da = track.place(east, tgt, p, key=False, att_distance=48.0, cfg=CFG)
            b, db = track.place(west, tgt, p, key=False, att_distance=48.0, cfg=CFG)
            self.assertLess(da["pan"] * db["pan"], 0, "镜像机位声像必须反号")
            # studio-audio 对重新摆放的位置算出的声像/距离就是计划值
            self.assertAlmostEqual(dsp.pan_of(east, tgt, a), da["pan"], places=5)
            self.assertAlmostEqual(dsp.norm(dsp.sub(a, east)), da["distance"], places=3)
        # 绝对方向：从 +X 往 −X 看，右手是 −Z
        _, d = track.place(east, tgt, left, key=False, att_distance=48.0, cfg=CFG)
        self.assertGreater(d["panGeometric"], 0)

    def test_far_shot_key_floor_and_width(self):
        tgt, src = [0.0, 65.0, 0.0], [3.0, 65.0, 0.0]
        near = [0.0, 66.0, 8.0]
        far = [0.0, 80.0, 60.0]
        _, dn = track.place(near, tgt, src, key=False, att_distance=48.0, cfg=CFG)
        _, df = track.place(far, tgt, src, key=False, att_distance=48.0, cfg=CFG)
        self.assertEqual(dn["farScale"], 1.0)
        self.assertLess(df["farScale"], 0.25)
        self.assertGreater(df["expectedAttenuation"], 0.6, "远景下主体附近的声音不应变哑")
        # 很远的次要声音有下限、关键声音下限更高且更靠中
        lost = [0.0, 65.0, -400.0]
        _, dl = track.place(near, tgt, lost, key=False, att_distance=48.0, cfg=CFG)
        _, dk = track.place(near, tgt, [40.0, 65.0, 0.0], key=True, att_distance=48.0, cfg=CFG)
        _, dn2 = track.place(near, tgt, [40.0, 65.0, 0.0], key=False, att_distance=48.0, cfg=CFG)
        self.assertAlmostEqual(dl["expectedAttenuation"], CFG["minAttenuation"], places=5)
        self.assertGreaterEqual(dk["expectedAttenuation"], CFG["keyMinAttenuation"] - 1e-6)
        self.assertLess(abs(dk["pan"]), abs(dn2["pan"]))

    def test_choose_listener(self):
        cams = [([0.0, 70.0, 10.0], [0.0, 65.0, 0.0], 60.0)] * 3
        t = track.decode({"listenerTrack": track_doc(cams)}, 3)
        rep = {"request": {"camera": {"mode": "auto"}}}
        self.assertEqual(choose_listener(rep, None, t)["mode"], "trajectory")
        self.assertEqual(choose_listener(rep, "centered", t)["mode"], "centered")
        with self.assertRaises(Fail):
            choose_listener(rep, "trajectory", None)


class KeyTailTest(unittest.TestCase):
    def _plan(self, to_tick):
        ev = [{"tick": 50, "type": "death", "actor": "hero"}, {"tick": 50, "type": "death", "actor": "boss"},
              {"tick": 30, "type": "hit", "actor": "boss", "target": "hero", "ability": "a", "amount": 5}]
        ev.sort(key=lambda e: e["tick"])
        inp = FakeInputs(mini_replay(ev, ticks=200), 0, to_tick, [(40, 50, 0.35)])
        inp.report = {"request": {}}
        smap = load_map()
        return Planner(inp, smap, {"mode": "centered"}).run(), inp, smap

    def test_end_frame_double_death_is_located_and_fix_verified(self):
        # toTick 50：按 step 规则最后一帧落在 50 之前，两个死亡都"晚于最后一帧"
        plan, inp, smap = self._plan(50)
        diags, rows = tail.key_tail(plan, inp, smap, lambda c: 1.5)
        self.assertEqual(len(rows), 2, rows)
        self.assertEqual({d.code for d in diags}, {"key_cue_truncated"})
        self.assertTrue(all(r["cue"] is None and r["suggestExtraTicks"] for r in rows))
        # toTick 51：死亡落在末帧（与父验收 wipe342 同形），只剩一帧
        plan, inp, smap = self._plan(51)
        diags, rows = tail.key_tail(plan, inp, smap, lambda c: 1.5)
        self.assertEqual(len(rows), 2, rows)
        r = rows[0]
        self.assertEqual(r["tick"], 50)
        self.assertLess(r["keptSeconds"], 0.2)
        self.assertIn(f"帧 {r['frame']}", diags[0].message)
        # 按建议延长 toTick 后重新计划：不再告警
        plan2, inp2, _ = self._plan(51 + r["suggestExtraTicks"])
        _, rows2 = tail.key_tail(plan2, inp2, smap, lambda c: 1.5)
        self.assertEqual(rows2, [])
        # 少一个 tick 就还不够放完（建议是最小值）
        plan3, inp3, _ = self._plan(51 + r["suggestExtraTicks"] - 1)
        end = inp3.timemap.frames / inp3.timemap.fps
        self.assertLess(end - plan3["cues"][-1]["t"], 1.5)

    def test_non_key_cues_do_not_warn(self):
        plan, inp, smap = self._plan(31)
        _, rows = tail.key_tail(plan, inp, smap, lambda c: 1.5)
        self.assertEqual(rows, [], "非关键（低优先级）音被截断只走原来的 info")


def _mini_video(path, frames, pattern):
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"{pattern}=size=160x90:rate=30", "-frames:v", str(frames),
                    "-pix_fmt", "yuv420p", "-c:v", "libx264", path], check=True)


def _sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


@unittest.skipUnless(HAVE_FF, "需要 ffmpeg/ffprobe")
class SyncCliTest(unittest.TestCase):
    """合成小样：新报告（video.sha256 + listenerTrack）的强校验与按机位空间化，旧报告的弱校验警告。"""

    def _setup(self, tmp, eye):
        ev = [{"tick": 10, "type": "hit", "actor": "boss", "target": "hero", "ability": "a", "amount": 80},
              {"tick": 30, "type": "death", "actor": "boss"}]
        rep_ = mini_replay(ev, ticks=60)  # hero 在 x=0，boss 在 x=2，都在 z=0
        rp = os.path.join(tmp, "r.replay.json")
        with open(rp, "w") as f:
            json.dump(rep_, f)
        tm = TimeMap(0, 59, 30, 20.0, [(20, 35, 0.4)])
        vid = os.path.join(tmp, "v.mp4")
        _mini_video(vid, tm.frames, "testsrc")
        cams = [(eye, [1.0, 65.0, 0.0], 60.0)] * tm.frames
        report = {"format": "studio.director.report", "version": 1, "name": "mini",
                  "inputs": {"replay": {"path": "r.replay.json", "sha256": _sha(rp)}},
                  "replay": {"id": "mini"}, "request": {"camera": {"mode": "auto"}, "segments": []},
                  "range": {"fromTick": 0.0, "toTick": 59.0},
                  "timeMap": {"fps": 30, "frames": tm.frames, "segments": [[20, 35, 0.4]]},
                  "video": {"path": "v.mp4", "frames": tm.frames, "fps": 30, "width": 160, "height": 90, "sha256": _sha(vid)},
                  "listenerTrack": track_doc(cams),
                  "events": [{"index": i, "tick": e["tick"], "type": e["type"], "actor": e.get("actor"), "ability": e.get("ability"),
                              "frame": tm.frame_of(e["tick"])} for i, e in enumerate(ev)]}
        rpp = os.path.join(tmp, "mini.report.json")
        with open(rpp, "w") as f:
            json.dump(report, f)
        return rp, rpp, report, tm

    def test_strong_hash_trajectory_and_legacy(self):
        with tmpdir() as tmp:
            pans = {}
            for side, eye in (("south", [1.0, 68.0, 12.0]), ("north", [1.0, 68.0, -12.0])):
                d = os.path.join(tmp, side)
                os.makedirs(d)
                rp, rpp, report, tm = self._setup(d, eye)
                out_dir = os.path.join(d, "out")
                code, out = run_cli("render", "--replay", rp, "--report", rpp, "--map", MAP, "--out", out_dir)
                self.assertEqual(code, 0, out)
                self.assertEqual(out["listener"]["mode"], "trajectory")
                self.assertTrue(out["spatial"]["verify"]["ok"], out["spatial"])
                self.assertEqual(out["videoStrength"], "strong: sha256")
                with open(os.path.join(out_dir, "mini.combat-sound.json"), encoding="utf-8") as f:
                    full = json.load(f)
                hit = next(c for c in full["cues"] if c["preset"].startswith("impact"))
                pans[side] = hit["spatial"]["pan"]
                with open(os.path.join(out_dir, "mini.report.json"), encoding="utf-8") as f:
                    mix = json.load(f)
                self.assertAlmostEqual(next(e for e in mix["events"] if e["id"] == hit["id"])["spatial"]["pan"], pans[side], places=5)
            # 从 +Z 往 −Z 看，右手是 +X：hero(x=0) 在 target(x=1) 左边 → pan < 0；反向机位反号
            self.assertLess(pans["south"], 0)
            self.assertGreater(pans["north"], 0)

            os.makedirs(os.path.join(tmp, "swap"))
            rp, rpp, report, tm = self._setup(os.path.join(tmp, "swap"), [1.0, 68.0, 12.0])
            # 同规格（同帧数、帧率、分辨率）的另一份视频 → 明确失败，不写任何成品
            other = os.path.join(tmp, "swap", "other.mp4")
            _mini_video(other, tm.frames, "smptebars")
            out_dir = os.path.join(tmp, "swap", "out")
            for cmd in ("check", "render"):
                extra = ("--out", out_dir) if cmd == "render" else ()
                code, out = run_cli(cmd, "--replay", rp, "--report", rpp, "--video", other, "--map", MAP, *extra)
                self.assertEqual(code, 1)
                self.assertEqual(out["errors"][0]["code"], "video_hash_mismatch")
            self.assertFalse(os.path.exists(out_dir), "错配时连输出目录都不应创建")
            # 旧报告（无 video.sha256、无 listenerTrack）：照常通过但醒目警告并居中；强校验开关下失败
            del report["video"]["sha256"]
            del report["listenerTrack"]
            with open(rpp, "w") as f:
                json.dump(report, f)
            code, out = run_cli("check", "--replay", rp, "--report", rpp, "--video", other, "--map", MAP)
            self.assertEqual(code, 0, out)
            self.assertEqual(out["listener"]["mode"], "centered")
            self.assertIn("video_weak_correspondence", {w["code"] for w in out["warnings"]})
            code, out = run_cli("check", "--replay", rp, "--report", rpp, "--map", MAP, "--require-video-hash")
            self.assertEqual((code, out["errors"][0]["code"]), (1, "video_hash_required"))
            code, out = run_cli("check", "--replay", rp, "--report", rpp, "--map", MAP, "--listener", "trajectory")
            self.assertEqual((code, out["errors"][0]["code"]), (1, "no_listener_track"))


if __name__ == "__main__":
    unittest.main()
