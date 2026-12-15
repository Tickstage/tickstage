#!/usr/bin/env python3
"""compare-real.py 实拍取帧口径的离线回归测试（标准库 + ffmpeg/ffprobe；不联网、不启动游戏）。

  COMPARE_REAL_TEST_DIR=<新建的空目录> python3 -I -B delivery/scripts/tests/test_compare_real.py [-v]

合成视频与临时预览目录写在 COMPARE_REAL_TEST_DIR 下的新子目录里，测试不清理。未设置时退出（不写系统临时目录）。
每帧画面是均匀灰度 50 + 帧号，读回像素即可知道取到的是第几帧。
可选：COMPARE_REAL_EVIDENCE=<crystal-03 目录>（含 run1.mp4）时，额外核对父调度给出的 run1 t94 帧身份。
"""
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from fractions import Fraction
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
SCRIPT = HERE.parent / "compare-real.py"
_spec = importlib.util.spec_from_file_location("compare_real", SCRIPT)
CR = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(CR)

BASE = os.environ.get("COMPARE_REAL_TEST_DIR")
W, H = 64, 36


def run(*cmd):
    r = subprocess.run([str(c) for c in cmd], capture_output=True)
    if r.returncode != 0:
        raise RuntimeError(r.stderr.decode(errors="replace"))
    return r.stdout


def make_video(path, frames, setpts=None, ts_offset=None):
    """灰度 50+N 的 ffv1/mkv 视频。setpts 给出时按表达式改写时间戳（VFR）。"""
    vf = "format=gray,geq=lum='50+N'"
    if setpts:
        vf += f",setpts='{setpts}'"
    args = ["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=black:s={W}x{H}:r=30:d={frames / 30}",
            "-vf", vf, "-fps_mode", "passthrough", "-c:v", "ffv1"]
    if ts_offset is not None:
        args += ["-output_ts_offset", str(ts_offset)]
    run(*args, path)
    return path


def frame_no(px):
    vals = set(px)
    assert len(vals) == 1, f"非均匀帧：{sorted(vals)[:5]}"
    return vals.pop() - 50


def cfr_times(n, fps=30):
    return [Fraction(k, fps) for k in range(n)]


class PickRule(unittest.TestCase):
    """纯规则：不依赖 ffmpeg。"""
    tb = Fraction(1, 15360)

    def pick(self, times, offset, tick, tie="later"):
        return CR.pick_frame(times, Fraction(offset) + Fraction(tick, 20), Fraction(1, 30), self.tb, tie)

    def test_parent_case_t94(self):
        # 父调度亲验：30 fps、F40=67、offset=0.23333333，t94 应取零起第 148 帧；旧口径取到 149
        times = cfr_times(201)
        self.assertEqual(self.pick(times, "0.23333333", 94), (148, False))
        self.assertEqual(CR.legacy_frame(times, 0.23333333 + 94 / 20 + 0.001), 149)

    def test_whole_frame_ticks_equal_f40_formula(self):
        times = cfr_times(201)
        for t in range(40, 101, 2):
            self.assertEqual(self.pick(times, "0.23333333", t)[0], 67 + 3 * (t - 40) // 2, t)

    def test_half_frame_tie(self):
        # t45：F40 + 7.5 帧，截断的 offset 让浮点值落在 74.4999999，必须按平局处理
        times = cfr_times(201)
        self.assertEqual(self.pick(times, "0.23333333", 45, "later"), (75, True))
        self.assertEqual(self.pick(times, "0.23333333", 45, "earlier"), (74, True))
        self.assertEqual(self.pick(times, Fraction(7, 30), 45, "later"), (75, True))

    def test_non_aligned_offset_is_nearest_not_ceil(self):
        # 冰灯正午 offset 0.165：t75 在第 117.45 帧，最近帧 117；旧口径（首个 pts ≥ seek）取 118
        times = cfr_times(154)
        self.assertEqual(self.pick(times, "0.165", 75), (117, False))
        self.assertEqual(CR.legacy_frame(times, 0.165 + 75 / 20 + 0.001), 118)
        # t64 在第 100.95 帧：两种规则都取 101
        self.assertEqual(self.pick(times, "0.165", 64), (101, False))
        self.assertEqual(CR.legacy_frame(times, 0.165 + 64 / 20 + 0.001), 101)

    def test_container_rounding_still_tie(self):
        # mkv 的 1 ms 时间基把 74/30、75/30 量化成 2.467/2.500：距离差在一个时间基内，仍判平局
        times = [Fraction(round(k * 1000 / 30), 1000) for k in range(201)]
        self.assertEqual(CR.pick_frame(times, Fraction("0.23333333") + Fraction(45, 20), Fraction(33, 1000), Fraction(1, 1000)), (75, True))

    def test_out_of_range_exits(self):
        with self.assertRaises(SystemExit):
            CR.pick_frame(cfr_times(10), Fraction(1), Fraction(1, 30), self.tb)


class AnchorRule(unittest.TestCase):
    """正式时间基准：原始视频零基帧号 ↔ tick（主线程裁定：水晶 t40=66，冰灯正午 t30=50、夜间 t30=49）。"""
    tb = Fraction(1, 15360)

    def pick(self, times, anchor, tick, tie="later"):
        at, af = anchor
        return CR.pick_frame(times, times[af] + Fraction(tick - at, 20), Fraction(1, 30), self.tb, tie)

    def test_crystal_t94_is_147(self):
        times = cfr_times(206)
        self.assertEqual(self.pick(times, (40, 66), 94), (147, False))
        # 旧小数 offset 0.2 + legacy 取到 148（整帧 offset + 0.001 越帧）
        self.assertEqual(CR.legacy_frame(times, 0.2 + 94 / 20 + 0.001), 148)

    def test_crystal_even_ticks_one_frame_earlier_than_legacy(self):
        times = cfr_times(206)
        for t in (6, 30, 45, 62, 78, 80, 90, 94):
            new = self.pick(times, (40, 66), t)[0]
            old = CR.legacy_frame(times, 0.2 + t / 20 + 0.001)
            self.assertEqual(old - new, 0 if t % 2 else 1, t)

    def test_lantern_anchor_frames(self):
        noon, night = cfr_times(154), cfr_times(179)
        # 名义帧 = F30 + ⌈1.5(T−30)⌉；奇数 tick 为半帧平局，取后一帧
        for t in (5, 24, 36, 50, 64, 75, 85, 92, 98):
            k = 3 * (t - 30)
            want_noon, want_night = 50 + -(-k // 2), 49 + -(-k // 2)
            self.assertEqual(self.pick(noon, (30, 50), t), (want_noon, t % 2 == 1), t)
            self.assertEqual(self.pick(night, (30, 49), t), (want_night, t % 2 == 1), t)
        self.assertEqual(self.pick(noon, (30, 50), 85), (133, True))
        self.assertEqual(self.pick(noon, (30, 50), 85, "earlier"), (132, True))

    def test_lantern_anchor_equals_legacy_old_offsets(self):
        # 冰灯：锚点 + nearest（半帧取后）与旧小数 offset + legacy 逐 tick 同帧
        noon, night = cfr_times(154), cfr_times(179)
        for t in (5, 24, 36, 50, 64, 75, 85, 92, 98):
            self.assertEqual(self.pick(noon, (30, 50), t)[0], CR.legacy_frame(noon, 0.165 + t / 20 + 0.001), t)
            self.assertEqual(self.pick(night, (30, 49), t)[0], CR.legacy_frame(night, 0.132 + t / 20 + 0.001), t)

    def test_decimal_offset_sensitivity(self):
        # 近似小数 offset 在 nearest 下把半帧平局推到前一帧：正午 0.165 的 t85 → 132，夜间 0.1333 的 t5 → 11
        noon, night = cfr_times(154), cfr_times(179)
        self.assertEqual(CR.pick_frame(noon, Fraction("0.165") + Fraction(85, 20), Fraction(1, 30), self.tb), (132, False))
        self.assertEqual(CR.pick_frame(night, Fraction("0.1333") + Fraction(5, 20), Fraction(1, 30), self.tb), (11, False))
        self.assertEqual(self.pick(night, (30, 49), 5), (12, True))


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class Video(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        Path(BASE).mkdir(parents=True, exist_ok=True)
        cls.dir = Path(tempfile.mkdtemp(prefix="video-", dir=BASE))
        cls.cfr = make_video(cls.dir / "cfr.mkv", 160)
        cls.vfr = make_video(cls.dir / "vfr.mkv", 60, setpts="(N + if(gte(N,10), 0.5, 0) + if(gte(N,30), 2, 0))/30/TB")
        cls.late = make_video(cls.dir / "start2.mkv", 60, ts_offset=2)

    def test_timeline_cfr(self):
        tl = CR.probe_timeline(self.cfr)
        self.assertEqual(tl["summary"]["frames"], 160)
        self.assertFalse(tl["summary"]["vfr"])
        self.assertEqual(tl["times"][0], 0)
        self.assertLessEqual(abs(tl["interval"] - Fraction(1, 30)), tl["timeBase"])

    def test_decode_by_index_and_legacy_seek(self):
        tl = CR.probe_timeline(self.cfr)
        got = CR.decode_frames(self.cfr, W, H, {0, 74, 75, 148}, tl["summary"]["frames"])
        self.assertEqual({k: frame_no(v) for k, v in got.items()}, {0: 0, 74: 74, 75: 75, 148: 148})
        idx, _ = CR.pick_frame(tl["times"], Fraction("0.23333333") + Fraction(94, 20), tl["interval"], tl["timeBase"])
        self.assertEqual(idx, 148)
        # 旧口径 -ss 实际解出第 149 帧（复现缺陷，legacy 保留它）
        self.assertEqual(frame_no(CR.raw(self.cfr, W, H, 0.23333333 + 94 / 20 + 0.001)), 149)
        # 同一帧号下，顺序解码与 -ss 解码逐字节相同（两条像素管线一致）
        self.assertEqual(CR.raw(self.cfr, W, H, 148 / 30), got[148])

    def test_vfr_uses_actual_pts(self):
        tl = CR.probe_timeline(self.vfr)
        self.assertTrue(tl["summary"]["vfr"])
        times = tl["times"]
        # 第 10 帧在 10.5/30 s；目标 10.2/30 s 离第 10 帧更近（0.3 帧）而非第 9 帧（1.2 帧）
        idx, tied = CR.pick_frame(times, Fraction(102, 300), tl["interval"], tl["timeBase"])
        self.assertEqual((idx, tied), (10, False))
        # 第 29 帧在 29.5/30，第 30 帧在 31.5/30；目标 30.5/30 两边等距 → 平局，后一帧
        self.assertEqual(CR.pick_frame(times, Fraction(305, 300), tl["interval"], tl["timeBase"]), (30, True))
        got = CR.decode_frames(self.vfr, W, H, {10, 30}, tl["summary"]["frames"])
        self.assertEqual(frame_no(got[10]), 10)
        self.assertEqual(frame_no(got[30]), 30)

    def test_non_zero_start(self):
        tl = CR.probe_timeline(self.late)
        self.assertAlmostEqual(tl["summary"]["originSeconds"], 2.0, places=3)
        self.assertEqual(tl["times"][0], 0)
        idx, _ = CR.pick_frame(tl["times"], Fraction("0.2") + Fraction(10, 20), tl["interval"], tl["timeBase"])
        self.assertEqual(idx, 21)
        self.assertEqual(frame_no(CR.decode_frames(self.late, W, H, {idx}, tl["summary"]["frames"])[idx]), 21)

    def test_full_res_md5_matches_decoded(self):
        md5s = CR.full_res_md5s(self.cfr)
        self.assertEqual(len(md5s), 160)
        self.assertEqual(md5s[148], CR.seek_md5(self.cfr, 148 / 30))
        self.assertEqual(md5s[149], CR.seek_md5(self.cfr, 0.23333333 + 94 / 20 + 0.001))


def fake_preview(root, ticks, size=(W, H)):
    """最小预览目录：report.json（相机）+ frames/{background,tick_T}.png。"""
    (root / "frames").mkdir(parents=True)
    (root / "report.json").write_text(json.dumps({"render": {"camera": {"eye": [0, 3.5, 8], "target": [0, 1.2, 0], "fovY": 70}}}))
    run("ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=0x101010:s={size[0]}x{size[1]}", "-frames:v", "1", root / "frames" / "background.png")
    for t in ticks:
        run("ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c=0x101010:s={size[0]}x{size[1]}", "-vf",
            f"drawbox=x={8 + t % 20}:y=8:w=20:h=14:color=white:t=fill", "-frames:v", "1", root / "frames" / f"tick_{t}.png")
    return root


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class EndToEnd(unittest.TestCase):
    """跑完整 compare-real：量化与拼图必须是同一帧；legacy 保留旧行为。"""

    @classmethod
    def setUpClass(cls):
        Path(BASE).mkdir(parents=True, exist_ok=True)
        cls.dir = Path(tempfile.mkdtemp(prefix="e2e-", dir=BASE))
        cls.video = make_video(cls.dir / "real.mkv", 160)
        cls.ticks = [45, 94]
        cls.after = fake_preview(cls.dir / "after", cls.ticks)
        cls.seed = fake_preview(cls.dir / "seed1", cls.ticks)

    def compare(self, out, rule, *extra):
        run(sys.executable, "-I", "-B", SCRIPT, "--real", self.video, "--offset", "0.23333333", "--after", self.after,
            "--seeds", self.seed, "--ticks", ",".join(map(str, self.ticks)), "--out", out, "--width", W,
            "--search-frames", 1, "--frame-rule", rule, *extra)
        return json.loads((out / "compare.json").read_text())

    def test_nearest_quantified_equals_mosaic_frame(self):
        out = self.dir / "nearest"
        doc = self.compare(out, "nearest")
        self.assertEqual(doc["frameRule"]["name"], "nearest")
        rows = {r["tick"]: r for r in doc["rows"]}
        self.assertEqual(rows[94]["realFrame"]["index"], 148)
        self.assertEqual(rows[45]["realFrame"]["index"], 75)
        self.assertTrue(rows[45]["realFrame"]["halfFrameTie"])
        # mkv 时间基 1 ms：148/30 s 存成 4.933 s，残差不超过一个时间基（0.02 tick）
        self.assertLessEqual(abs(rows[94]["realFrame"]["residualTicks"]), 0.02)
        self.assertEqual(doc["realBackgroundFrame"]["index"], 0)
        for t, r in rows.items():
            png = out / r["realFrame"]["png"]
            px = CR.raw(png, W, H)
            # 拼图读的 PNG 就是量化所用像素：md5 相同，且灰度即帧号
            self.assertEqual(hashlib.md5(px).hexdigest(), r["realFrame"]["rgbMd5"])
            self.assertEqual(frame_no(px), r["realFrame"]["index"])
            self.assertEqual(r["realFrame"]["fullResMd5"], CR.full_res_md5s(self.video)[r["realFrame"]["index"]])
            self.assertIn("perSeed", r["seedSpread"])
            self.assertEqual(r["searchDiagnostics"]["frames"]["0"]["frame"], r["realFrame"]["index"])
        self.assertTrue((out / "compare.png").exists())

    def test_legacy_keeps_old_frame(self):
        doc = self.compare(self.dir / "legacy", "legacy")
        rows = {r["tick"]: r for r in doc["rows"]}
        self.assertEqual(doc["frameRule"]["name"], "legacy")
        self.assertEqual(rows[94]["realSeconds"], round(0.23333333 + 94 / 20 + 0.001, 3))
        self.assertEqual(rows[94]["realFrame"]["sequentialIndexByMd5"], [149])
        self.assertEqual(rows[45]["realFrame"]["sequentialIndexByMd5"], [75])

    def test_earlier_half_frame(self):
        doc = self.compare(self.dir / "earlier", "nearest", "--half-frame", "earlier")
        rows = {r["tick"]: r for r in doc["rows"]}
        self.assertEqual(rows[45]["realFrame"]["index"], 74)
        self.assertEqual(rows[94]["realFrame"]["index"], 148)

    def anchored(self, out, *extra):
        r = subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), "--real", str(self.video), "--after", str(self.after),
                            "--ticks", ",".join(map(str, self.ticks)), "--out", str(out), "--width", str(W),
                            "--search-frames", "1", *map(str, extra)], capture_output=True)
        return r

    def test_anchor_matches_frame_numbers(self):
        out = self.dir / "anchor"
        r = self.anchored(out, "--anchor", "40:67")
        self.assertEqual(r.returncode, 0, r.stderr.decode())
        doc = json.loads((out / "compare.json").read_text())
        rows = {r["tick"]: r for r in doc["rows"]}
        self.assertEqual(doc["frameRule"]["name"], "nearest")
        self.assertEqual({k: doc["timeAnchor"][k] for k in ("tick", "frame")}, {"tick": 40, "frame": 67})
        # mkv 1 ms 时间基：第 67 帧存成 2.233 s，导出的 offset 用该帧实际 pts
        self.assertAlmostEqual(doc["offsetSeconds"], doc["timeAnchor"]["frameSeconds"] - 2, places=9)
        self.assertEqual(rows[94]["realFrame"]["index"], 148)
        self.assertEqual((rows[45]["realFrame"]["index"], rows[45]["realFrame"]["halfFrameTie"]), (75, True))
        for r in rows.values():
            self.assertEqual(frame_no(CR.raw(out / r["realFrame"]["png"], W, H)), r["realFrame"]["index"])

    def test_anchor_refusals(self):
        # legacy 不接受锚点；锚点与小数 offset 互斥；帧号越界退出
        self.assertNotEqual(self.anchored(self.dir / "r1", "--anchor", "40:67", "--frame-rule", "legacy").returncode, 0)
        self.assertNotEqual(self.anchored(self.dir / "r2", "--anchor", "40:67", "--offset", "0.2").returncode, 0)
        self.assertNotEqual(self.anchored(self.dir / "r3", "--anchor", "40:999").returncode, 0)
        self.assertNotEqual(self.anchored(self.dir / "r4", "--anchor", "40").returncode, 0)
        self.assertNotEqual(self.anchored(self.dir / "r5").returncode, 0)


def crystal_doc(rule, after_ratio, seed_ratios):
    row = {"tick": 94, "bestShiftTicks": 0.0,
           "variants": {"after": {"brightArea": {"areaRatio": after_ratio}, "roi": {"areaRatio": 1.0, "iou": 0.5},
                                  "bestFrame": {"areaRatio": 1.0}}},
           "seedSpread": {"n": len(seed_ratios), "iou": [0.5, 0.01], "areaRatio": [1, 0],
                          "perSeed": [{"brightAreaRatio": v} for v in seed_ratios]}}
    d = {"offsetSeconds": 0.2, "rows": [row]}
    if rule:
        d["frameRule"] = {"name": rule, "halfFrame": "later" if rule == "nearest" else None}
    return d


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class Summarize(unittest.TestCase):
    def write(self, root, sub, doc, key="rune_crystal"):
        p = root / key / sub
        p.mkdir(parents=True, exist_ok=True)
        (p / "compare.json").write_text(json.dumps(doc))

    def test_single_seed_decides_pool_only_reported(self):
        root = Path(tempfile.mkdtemp(prefix="sum-", dir=BASE))
        # 单种子 1.6 超门槛、种子池均值 1.3 在门槛内：判定仍按原定义（单种子）为未达标
        self.write(root, "compare", crystal_doc("nearest", 1.6, [1.2, 1.2, 1.2]))
        CR.summarize(root)
        s = json.loads((root / "summary.json").read_text())
        c = next(c for c in s["checks"] if c["id"] == "crystal-t94-bright")
        self.assertEqual(c["status"], "fail")
        self.assertFalse(c["measured"]["singleSeed"]["inRange"])
        self.assertEqual(c["measured"]["seedPool"]["n"], 4)
        self.assertTrue(c["measured"]["seedPool"]["meanInRange"])
        self.assertEqual(s["frameRule"]["name"], "nearest")
        self.assertIn("单种子与固定种子池", (root / "summary.md").read_text())

    def test_mixed_rules_refused(self):
        root = Path(tempfile.mkdtemp(prefix="mix-", dir=BASE))
        self.write(root, "compare", crystal_doc("nearest", 1.0, []))
        self.write(root, "compare", crystal_doc(None, 1.0, []), key="lantern-night")
        with self.assertRaises(SystemExit):
            CR.summarize(root)

    def test_anchor_in_summary(self):
        root = Path(tempfile.mkdtemp(prefix="anc-", dir=BASE))
        d = crystal_doc("nearest", 1.0, [])
        d["timeAnchor"] = {"tick": 40, "frame": 66}
        self.write(root, "compare", d)
        CR.summarize(root)
        s = json.loads((root / "summary.json").read_text())
        self.assertEqual(s["timing"]["rune_crystal"]["timeAnchor"], {"tick": 40, "frame": 66})
        self.assertIn("tick 40 = 零基第 66 帧", (root / "summary.md").read_text())

    def test_subdir_and_name(self):
        root = Path(tempfile.mkdtemp(prefix="sub-", dir=BASE))
        self.write(root, "compare-legacy", crystal_doc("legacy", 1.0, []))
        CR.summarize(root, "compare-legacy", "summary-legacy")
        s = json.loads((root / "summary-legacy.json").read_text())
        self.assertEqual(s["frameRule"]["name"], "legacy")
        self.assertIsNone(next(c for c in s["checks"] if c["id"] == "crystal-t94-bright")["measured"]["seedPool"])


EVIDENCE = os.environ.get("COMPARE_REAL_EVIDENCE")


@unittest.skipUnless(EVIDENCE and (Path(EVIDENCE or "/") / "run1.mp4").exists(), "未提供 crystal-03 实拍（COMPARE_REAL_EVIDENCE）")
class ParentEvidence(unittest.TestCase):
    """只读：crystal-03 run1.mp4，父调度的 seek.md5 / sequential.md5。"""

    def test_run1_t94_frame_identity(self):
        v = Path(EVIDENCE) / "run1.mp4"
        tl = CR.probe_timeline(v)
        idx, tied = CR.pick_frame(tl["times"], Fraction("0.23333333") + Fraction(94, 20), tl["interval"], tl["timeBase"])
        self.assertEqual((idx, tied), (148, False))
        md5s = CR.full_res_md5s(v)
        self.assertEqual(md5s[148], "16377f152c4231fe58daec98dfd31434")
        self.assertEqual(CR.seek_md5(v, 0.23333333 + 94 / 20 + 0.001), "3ae60ce4d9977f440033f68330b96846")
        self.assertEqual(md5s[149], "3ae60ce4d9977f440033f68330b96846")


if __name__ == "__main__":
    if not BASE:
        print("跳过需要写文件的用例：未设置 COMPARE_REAL_TEST_DIR（不写系统临时目录）", file=sys.stderr)
    unittest.main()
