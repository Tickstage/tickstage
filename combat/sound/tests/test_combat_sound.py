"""studio-combat-sound 测试。在 studio/ 下运行：

    PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s combat/sound/tests -v

单元测试不需要 FFmpeg；集成测试需要 ffmpeg/ffprobe，验收产物（out/acceptance/...）不存在时自动跳过。
"""

import glob
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
PKG = os.path.dirname(HERE)
STUDIO = os.path.abspath(os.path.join(PKG, "..", ".."))
sys.path.insert(0, PKG)

from combat_sound import mapping, synth  # noqa: E402
from combat_sound.errors import Fail  # noqa: E402
from combat_sound.plan import Planner, sustain_span  # noqa: E402
from combat_sound.render import choose_listener  # noqa: E402
from combat_sound.timemap import RULES, TimeMap  # noqa: E402

BIN = os.path.join(PKG, "bin", "studio-combat-sound")
MAP = os.path.join(STUDIO, "examples", "director", "sound", "combat.soundmap.json")
ACC = os.path.join(STUDIO, "out", "acceptance")
SEED7 = os.path.join(ACC, "combat-01.FyBD1s", "seed7.replay.json")
WIPE = os.path.join(ACC, "combat-01.FyBD1s", "wipe.replay.json")
PARTY = os.path.join(ACC, "director-01.1vFN8m", "party", "auto_full.report.json")
DUEL = os.path.join(ACC, "director-01.1vFN8m", "duel", "final-duel.report.json")
HAVE_FF = shutil.which("ffmpeg") is not None and shutil.which("ffprobe") is not None
# 测试的临时文件只放在本工具的 QA 输出目录里，由 TemporaryDirectory 自己清理；COMBAT_SOUND_TEST_TMP 可改放别处
TMP_ROOT = os.environ.get("COMBAT_SOUND_TEST_TMP") or os.path.join(STUDIO, "out", "combat-sound-qa", ".test-tmp")


def tmpdir():
    os.makedirs(TMP_ROOT, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=TMP_ROOT)


def load_map(doc=None):
    if doc is None:
        with open(MAP, encoding="utf-8") as f:
            doc = json.load(f)
    m, d = mapping.validate(doc, "map", set(synth.INSTRUMENTS), set(synth.SUSTAINS))
    if m is None:
        raise AssertionError([x.json() for x in d])
    return m


def actor(aid, role, team="a"):
    return {"id": aid, "role": role, "team": team, "name": aid, "maxHp": 100}


def mini_replay(events, actors=None, ticks=200):
    actors = actors or [actor("hero", "guardian", "party"), actor("boss", "boss", "foe"), actor("pet", "summon", "party")]
    frames = [{"tick": t, "actors": [{"id": a["id"], "pos": [i * 2.0, 64, 0], "yaw": 0, "hp": 100, "maxHp": 100,
                                      "action": "idle", "actionTick": 0, "alive": True} for i, a in enumerate(actors)]}
              for t in range(ticks)]
    return {"format": "studio.replay", "version": 1, "id": "mini", "seed": 1, "tickRate": 20, "durationTicks": ticks,
            "actors": actors, "frames": frames, "events": events}


class FakeInputs:
    """绕过文件与视频，直接给 Planner 用的输入。"""

    def __init__(self, replay, from_tick, to_tick, segments=(), fps=30):
        self.replay = replay
        self.timemap = TimeMap(from_tick, to_tick, fps, 20.0, list(segments))
        self.in_range = [i for i, e in enumerate(replay["events"]) if from_tick <= e["tick"] <= to_tick]
        self.report = {"request": {"camera": {"mode": "auto"}}}


def plan_for(events, from_tick=0, to_tick=150, segments=(), smap=None, listener=None, actors=None):
    inp = FakeInputs(mini_replay(events, actors), from_tick, to_tick, segments)
    return Planner(inp, smap or load_map(), listener or {"mode": "centered"}).run(), inp


# ---------------------------------------------------------------- TimeMap


class TimeMapTest(unittest.TestCase):
    def test_matches_every_director_report_on_disk(self):
        paths = (glob.glob(os.path.join(ACC, "director-*", "**", "*.report.json"), recursive=True)
                 + glob.glob(os.path.join(STUDIO, "out", "director-demo", "**", "*.report.json"), recursive=True)
                 + glob.glob(os.path.join(STUDIO, "out", "camera-qa", "**", "*.report.json"), recursive=True))  # 新版（端点帧）报告，存在才测
        reps = []
        for p in paths:
            try:
                with open(p, encoding="utf-8") as f:
                    r = json.load(f)
            except (OSError, ValueError):
                continue
            if isinstance(r, dict) and r.get("format") == "studio.director.report":
                reps.append((p, r))
        if not reps:
            self.skipTest("没有导演报告")
        for p, r in reps:
            ok = []
            for rule in RULES:
                tm = TimeMap(r["range"]["fromTick"], r["range"]["toTick"], r["timeMap"]["fps"], 20.0, r["timeMap"]["segments"], rule)
                if tm.frames == r["timeMap"]["frames"] and all(tm.frame_of(e["tick"]) == e["frame"] for e in r["events"]):
                    ok.append(rule)
            self.assertTrue(ok, f"{p}：没有任何已知 TimeMap 规则能逐帧复现")

    def test_slowmo_stretches_and_is_monotonic(self):
        a = TimeMap(0, 100, 30, 20.0, [])
        b = TimeMap(0, 100, 30, 20.0, [(40, 60, 0.25)])
        self.assertEqual(a.frames, 150)  # 第 150 步累计量化后是 100.00005，超过 toTick
        e = TimeMap(0, 100, 30, 20.0, [], "endpoint")
        self.assertEqual((e.frames, e.ticks[-1]), (151, 100.0))  # 新规则补端点帧
        self.assertGreater(b.frames, a.frames + 80)
        self.assertTrue(all(x < y for x, y in zip(b.ticks, b.ticks[1:])))
        mid = b.frame_of(50)
        self.assertAlmostEqual(b.rate_at_frame(mid), 0.25, places=3)
        # 连续反查：tick_at_seconds(frame_of(t)/fps) == ticks[frame]
        for t in (10, 45, 50, 59.5, 80):
            f = b.frame_of(t)
            self.assertAlmostEqual(b.tick_at_seconds(f / 30), b.ticks[f], places=9)


# ---------------------------------------------------------------- 持续音配对


class SustainSpanTest(unittest.TestCase):
    def span(self, events, i):
        by = {}
        for j, e in enumerate(events):
            by.setdefault(e.get("actor"), []).append(j)
        return sustain_span(i, events[i], events, lambda a, k: [j for j in by.get(a, []) if j > k])

    def test_cast_release_interrupt_handoff(self):
        ev = [{"tick": 10, "type": "cast", "actor": "hero", "ability": "x", "windup": 20, "duration": 20},
              {"tick": 30, "type": "release", "actor": "hero", "ability": "x"}]
        self.assertEqual(self.span(ev, 0), (30, "resolve", 20.0))
        ev[1] = {"tick": 22, "type": "interrupt", "actor": "hero", "ability": "x", "reason": "interrupted"}
        self.assertEqual(self.span(ev, 0)[:2], (22, "cut"))
        ev = [{"tick": 10, "type": "cast", "actor": "hero", "ability": "x", "windup": 10, "duration": 60},
              {"tick": 20, "type": "charge", "actor": "hero", "ability": "x", "duration": 50},
              {"tick": 45, "type": "release", "actor": "hero", "ability": "x", "scale": 1.4}]
        self.assertEqual(self.span(ev, 0)[:2], (20, "handoff"))
        self.assertEqual(self.span(ev, 1), (45, "resolve", 50.0))

    def test_telegraph_area_cancel_expire(self):
        ev = [{"tick": 10, "type": "telegraph", "actor": "boss", "id": 7, "duration": 26},
              {"tick": 36, "type": "area", "actor": "boss", "id": 7}]
        self.assertEqual(self.span(ev, 0), (36, "resolve", 26.0))
        ev[1] = {"tick": 20, "type": "cancel", "actor": "boss", "ref": 7, "kind": "telegraph"}
        self.assertEqual(self.span(ev, 0)[:2], (20, "cut"))
        ev[1] = {"tick": 20, "type": "cancel", "actor": "boss", "ref": 7, "kind": "projectile"}
        self.assertEqual(self.span(ev, 0)[:2], (36, "expire"))

    def test_status_and_shield_follow_the_holder(self):
        ev = [{"tick": 10, "type": "status", "op": "apply", "actor": "boss", "target": "hero", "status": "burn", "duration": 40},
              {"tick": 20, "type": "death", "actor": "boss"},
              {"tick": 30, "type": "status", "op": "refresh", "actor": "boss", "target": "hero", "status": "burn", "duration": 40},
              {"tick": 35, "type": "status", "op": "expire", "actor": "boss", "target": "boss", "status": "burn"},
              {"tick": 60, "type": "status", "op": "remove", "actor": "hero", "target": "hero", "status": "burn", "reason": "cleanse"}]
        # 施加者死亡、别人身上的同名状态到期都不影响；refresh 把结束推到 70；持有者被驱散 → cut
        self.assertEqual(self.span(ev, 0)[:2], (60, "cut"))
        ev[4] = {"tick": 90, "type": "status", "op": "expire", "actor": "hero", "target": "hero", "status": "burn"}
        self.assertEqual(self.span(ev, 0)[:2], (70.0, "expire"))
        sh = [{"tick": 5, "type": "shield", "op": "gain", "actor": "hero", "target": "hero", "duration": 100},
              {"tick": 40, "type": "shield", "op": "break", "actor": "boss", "target": "hero"}]
        self.assertEqual(self.span(sh, 0)[:2], (40, "cut"))
        sh[1] = {"tick": 105, "type": "shield", "op": "expire", "actor": "hero"}
        self.assertEqual(self.span(sh, 0)[:2], (105, "expire"))
        sh[1] = {"tick": 50, "type": "death", "actor": "hero"}
        self.assertEqual(self.span(sh, 0)[:2], (50, "cut"))

    def test_phase_cut_by_death(self):
        ev = [{"tick": 10, "type": "phase", "actor": "boss", "duration": 50},
              {"tick": 30, "type": "death", "actor": "boss"}]
        self.assertEqual(self.span(ev, 0)[:2], (30, "cut"))


# ---------------------------------------------------------------- 计划


class PlanTest(unittest.TestCase):
    def test_every_event_accounted_and_unknown_counted(self):
        ev = [{"tick": 5, "type": "decision", "actor": "hero"},
              {"tick": 6, "type": "laser_show", "actor": "hero"},
              {"tick": 6, "type": "laser_show", "actor": "hero"},
              {"tick": 8, "type": "hit", "actor": "hero", "target": "boss", "ability": "x", "amount": 10}]
        p, inp = plan_for(ev)
        self.assertEqual(len(p["records"]), len(inp.in_range))
        st = {r["status"] for r in p["records"].values()}
        self.assertEqual(st, {"silent", "unknown", "voiced"})
        self.assertEqual(p["unknown"][0]["count"], 2)
        self.assertTrue(p["unknown"][0]["key"].startswith("laser_show"))
        self.assertEqual(p["coverage"]["laser_show"]["unknown"], 2)

    def test_same_tick_dedup_and_gain_cap(self):
        ev = [{"tick": 20, "type": "area", "actor": "boss", "ability": "rain", "id": i, "pos": [0, 64, i]} for i in range(3)]
        p, _ = plan_for(ev)
        self.assertEqual(len(p["cues"]), 1)
        c = p["cues"][0]
        self.assertEqual(len(c["events"]), 3)
        self.assertIn("merged×3", c["notes"])
        self.assertLessEqual(c["gain"], 1.0)
        self.assertEqual(sorted(r["status"] for r in p["records"].values()), ["merged", "merged", "voiced"])

    def test_budget_keeps_priority_and_protects_key_events(self):
        ev = [{"tick": 20, "type": "death", "actor": "boss"},
              {"tick": 20, "type": "death", "actor": "hero"},
              {"tick": 20, "type": "hit", "actor": "hero", "target": "boss", "ability": "a", "amount": 10},
              {"tick": 20, "type": "heal", "actor": "hero", "target": "hero", "ability": "b", "amount": 5},
              {"tick": 20, "type": "shield", "op": "gain", "actor": "hero", "target": "hero", "ability": "c"},
              {"tick": 20, "type": "status", "op": "apply", "actor": "hero", "target": "boss", "ability": "d"},
              {"tick": 20, "type": "spawn", "actor": "pet"}]
        p, _ = plan_for(ev)
        self.assertLessEqual(len(p["cues"]), 4)
        kept = {c["preset"] for c in p["cues"]}
        self.assertIn("death.boss", kept)
        self.assertIn("death.party", kept)
        for c in p["cues"]:
            if c["preset"].startswith("death."):
                self.assertFalse(any(n.startswith("budget") for n in c["notes"]), c)
        dropped = [r for r in p["records"].values() if r["status"] == "dropped_budget"]
        self.assertEqual(len(dropped) + len(p["cues"]), len(ev))

    def test_cooldown_and_fatigue(self):
        smap = load_map()
        ev = [{"tick": t, "type": "hit", "actor": "boss", "target": "hero", "ability": "status:burn", "amount": 3} for t in (10, 12, 14, 30)]
        p, _ = plan_for(ev, smap=smap)
        self.assertEqual([r["status"] for r in sorted(p["records"].values(), key=lambda r: r["index"])],
                         ["voiced", "dropped_cooldown", "dropped_cooldown", "voiced"])
        ev = [{"tick": t, "type": "hit", "actor": "hero", "target": "boss", "ability": "a", "amount": 5} for t in (10, 14)]
        p, _ = plan_for(ev, smap=smap)
        self.assertEqual(len(p["cues"]), 2)
        self.assertTrue(any(n.startswith("fatigue") for n in p["cues"][1]["notes"]))

    def test_slowmo_pitch_and_sustain_progress_follow_ticks(self):
        ev = [{"tick": 50, "type": "hit", "actor": "hero", "target": "boss", "ability": "a", "amount": 10},
              {"tick": 40, "type": "telegraph", "actor": "boss", "id": 1, "duration": 30, "pos": [0, 64, 0]},
              {"tick": 70, "type": "area", "actor": "boss", "id": 1, "pos": [0, 64, 0]}]
        p, inp = plan_for(ev, segments=[(35, 75, 0.25)])
        hit = next(c for c in p["cues"] if c["preset"].startswith("impact"))
        self.assertLess(hit["pitch"], 0.9)
        self.assertGreaterEqual(hit["pitch"], 0.86 * 0.98 - 1e-9)
        s = p["sustains"][0]
        tm = inp.timemap
        self.assertAlmostEqual(s["v0"], tm.frame_of(40) / 30)
        self.assertAlmostEqual(s["v1"], tm.frame_of(70) / 30)
        self.assertGreater(s["v1"] - s["v0"], 30 / 20 * 2.5)  # 慢放把 1.5 s 拉长到 ≥3.75 s
        self.assertEqual(s["endKind"], "resolve")
        self.assertAlmostEqual(s["progress"][0], 0.0, places=2)
        self.assertGreater(s["progress"][-1], 0.98)
        mid = s["progress"][len(s["progress"]) // 2]
        self.assertTrue(0.3 < mid < 0.7, mid)

    def test_range_slice_enters_midway_and_cuts_at_end(self):
        ev = [{"tick": 30, "type": "telegraph", "actor": "boss", "id": 1, "duration": 40, "pos": [0, 64, 0]},
              {"tick": 70, "type": "area", "actor": "boss", "id": 1, "pos": [0, 64, 0]},
              {"tick": 90, "type": "telegraph", "actor": "boss", "id": 2, "duration": 40, "pos": [0, 64, 0]},
              {"tick": 20, "type": "hit", "actor": "hero", "target": "boss", "ability": "a", "amount": 5}]
        ev.sort(key=lambda e: e["tick"])
        p, inp = plan_for(ev, from_tick=50, to_tick=100)
        self.assertEqual(len(p["records"]), 2)  # 只有 tick 70 的 area 与 tick 90 的 telegraph 在区间内
        a, b = sorted(p["sustains"], key=lambda s: s["v0"])
        self.assertTrue(a["enteredMidway"])
        self.assertEqual(a["v0"], 0.0)
        self.assertGreater(a["progress"][0], 0.45)  # 从 50% 进度处进入，不从头重放
        self.assertEqual(b["endKind"], "range_end")
        self.assertAlmostEqual(b["v1"], inp.timemap.frames / 30)

    def test_interrupt_cuts_windup(self):
        ev = [{"tick": 10, "type": "cast", "actor": "boss", "ability": "beam", "windup": 50, "duration": 50},
              {"tick": 25, "type": "interrupt", "actor": "boss", "target": "hero", "ability": "beam", "reason": "interrupted"}]
        p, inp = plan_for(ev)
        s = p["sustains"][0]
        self.assertEqual(s["endKind"], "cut")
        self.assertAlmostEqual(s["v1"], inp.timemap.frame_of(25) / 30)
        self.assertEqual([c["preset"] for c in p["cues"]], ["interrupt"])

    def test_static_listener_positions(self):
        ev = [{"tick": 20, "type": "hit", "actor": "boss", "target": "hero", "ability": "a", "amount": 50}]
        p, _ = plan_for(ev)
        self.assertEqual(p["cues"][0]["posSource"], "frames.target")
        self.assertEqual(p["cues"][0]["pos"], [0.0, 65.0, 0.0])


# ---------------------------------------------------------------- 映射与听者


class MapTest(unittest.TestCase):
    def test_example_map_valid(self):
        load_map()

    def test_errors_listed_together(self):
        with open(MAP, encoding="utf-8") as f:
            doc = json.load(f)
        doc["rules"] = [{"match": {"type": "hit"}, "sound": "nope"},
                        {"match": {"type": "hit"}, "sustain": "charge"},
                        {"match": {"tpye": "hit"}, "silent": True},
                        {"match": {"type": "hit"}, "sound": "impact.light", "volume": 3}]
        doc["presets"]["bad"] = {"instrument": "kazoo"}
        m, d = mapping.validate(doc, "map", set(synth.INSTRUMENTS), set(synth.SUSTAINS))
        self.assertIsNone(m)
        codes = {x.code for x in d}
        self.assertTrue({"unknown_preset", "sustain_type", "unknown_field", "invalid_value", "unknown_instrument"} <= codes, codes)

    def test_listener_choice_is_honest(self):
        self.assertEqual(choose_listener({"request": {"camera": {"mode": "auto"}}})["mode"], "centered")
        fixed = {"request": {"camera": {"mode": "fixed", "eye": [1, 2, 3], "target": [0, 0, 0]}, "segments": []}}
        self.assertEqual(choose_listener(fixed)["mode"], "static")
        seg = {"request": {"camera": {"mode": "fixed", "eye": [1, 2, 3], "target": [0, 0, 0]}, "segments": [{"fromTick": 0}]}}
        self.assertEqual(choose_listener(seg)["mode"], "centered")
        with self.assertRaises(Fail):
            choose_listener({"request": {"camera": {"mode": "follow"}}}, "static")

    def test_no_ability_or_role_names_in_code(self):
        names = set()
        for p in (SEED7, WIPE, os.path.join(STUDIO, "examples", "combat", "bramble-gate.replay.json")):
            if not os.path.isfile(p):
                continue
            with open(p, encoding="utf-8") as f:
                r = json.load(f)
            for e in r["events"]:
                for k in ("ability", "fx", "status"):
                    if isinstance(e.get(k), str) and len(e[k]) > 3:
                        names.add(e[k].split(":")[-1])
            for a in r["actors"]:
                names.update(x for x in (a.get("role"), a.get("template")) if isinstance(x, str) and len(x) > 3)
        if not names:
            self.skipTest("没有可扫描的回放")
        src = ""
        for p in glob.glob(os.path.join(PKG, "combat_sound", "*.py")):
            with open(p, encoding="utf-8") as f:
                src += f.read()
        hits = sorted(n for n in names if re.search(r"[\"']" + re.escape(n) + r"[\"']", src))
        self.assertEqual(hits, [], "技能/角色名不应出现在代码里，应写进声音映射")


# ---------------------------------------------------------------- 合成


class SynthTest(unittest.TestCase):
    def test_oneshots_deterministic_soft_attack_and_headroom(self):
        smap = load_map()
        for name, p in smap.presets.items():
            a = synth.render_oneshot(p["instrument"], p.get("params", {}), 123)
            b = synth.render_oneshot(p["instrument"], p.get("params", {}), 123)
            self.assertEqual(a, b, name)
            self.assertLessEqual(max(abs(v) for v in a), 0.851, name)
            self.assertLess(abs(a[0]), 0.02, f"{name} 首采样应接近 0（无咔哒）")
            self.assertTrue(all(math.isfinite(v) for v in a), name)

    def test_sustain_length_exact_and_bounded(self):
        for kind in synth.SUSTAINS:
            n = 12345
            prog = [min(1.0, k / 25) for k in range(30)]
            x = synth.render_sustain(kind, {}, n, prog, 7, 0.03, 0.025)
            self.assertEqual(len(x), n)
            self.assertLessEqual(max(abs(v) for v in x), 0.98)
            self.assertLess(abs(x[-1]), 0.01, kind)


# ---------------------------------------------------------------- 集成（需要 FFmpeg）


def run_cli(*args):
    p = subprocess.run([BIN, *args], capture_output=True, env=dict(os.environ, PYTHONDONTWRITEBYTECODE="1"))
    return p.returncode, json.loads(p.stdout.decode("utf-8"))


@unittest.skipUnless(HAVE_FF, "需要 ffmpeg/ffprobe")
class CliTest(unittest.TestCase):
    def test_bad_json_and_usage(self):
        with tmpdir() as tmp:
            bad = os.path.join(tmp, "r.json")
            with open(bad, "w") as f:
                f.write("{ nope")
            code, out = run_cli("check", "--replay", bad, "--report", bad, "--map", MAP)
            self.assertEqual(code, 1)
            self.assertFalse(out["ok"])
            self.assertEqual(out["errors"][0]["code"], "bad_json")
        code, out = run_cli("render")
        self.assertEqual(code, 2)
        self.assertEqual(out["errors"][0]["code"], "usage")

    @unittest.skipUnless(os.path.isfile(PARTY) and os.path.isfile(WIPE), "缺少验收产物")
    def test_replay_report_mismatch_fails_early(self):
        code, out = run_cli("check", "--replay", WIPE, "--report", PARTY, "--map", MAP)
        self.assertEqual(code, 1)
        self.assertIn("replay_report_mismatch", {e["code"] for e in out["errors"]})

    @unittest.skipUnless(os.path.isfile(DUEL) and os.path.isfile(WIPE), "缺少验收产物")
    def test_duel_check_static_listener_and_simultaneous_deaths(self):
        code, out = run_cli("check", "--full", "--replay", WIPE, "--report", DUEL, "--map", MAP)
        self.assertEqual(code, 0, out)
        self.assertEqual(out["listener"]["mode"], "static")
        self.assertTrue(out["plan"]["accounted"])
        self.assertEqual(out["correspondence"]["events"]["frameMismatches"], 0)
        deaths = [c for c in out["cues"] if c["preset"].startswith("death.")]
        frames = {c["frame"] for c in deaths}
        self.assertEqual(len(frames & {c["frame"] for c in deaths if c["preset"] == "death.boss"}), 1)
        same = [c for c in deaths if c["frame"] == next(c["frame"] for c in deaths if c["preset"] == "death.boss")]
        self.assertGreaterEqual(len(same), 2, "同归于尽：Boss 与队员同帧倒下，两个死亡音都要保留")

    def test_end_to_end_synthetic(self):
        ev = [{"tick": 4, "type": "cast", "actor": "boss", "ability": "beam", "windup": 20, "duration": 20},
              {"tick": 10, "type": "telegraph", "actor": "boss", "id": 1, "duration": 16, "pos": [0, 64, 0]},
              {"tick": 24, "type": "release", "actor": "boss", "ability": "beam"},
              {"tick": 26, "type": "area", "actor": "boss", "id": 1, "pos": [0, 64, 0], "hits": ["hero"]},
              {"tick": 26, "type": "hit", "actor": "boss", "target": "hero", "ability": "beam", "amount": 80},
              {"tick": 26, "type": "hit", "actor": "boss", "target": "hero", "ability": "beam", "amount": 80},
              {"tick": 40, "type": "death", "actor": "hero"},
              {"tick": 40, "type": "death", "actor": "boss"},
              {"tick": 41, "type": "mystery", "actor": "boss"}]
        rep_ = mini_replay(ev, ticks=60)
        with tmpdir() as tmp:
            rp = os.path.join(tmp, "r.replay.json")
            with open(rp, "w") as f:
                json.dump(rep_, f)
            with open(rp, "rb") as f:
                sha = hashlib.sha256(f.read()).hexdigest()
            tm = TimeMap(0, 59, 30, 20.0, [(20, 30, 0.4)])
            vid = os.path.join(tmp, "v.mp4")
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", f"testsrc=size=160x90:rate=30", "-frames:v", str(tm.frames),
                            "-pix_fmt", "yuv420p", "-c:v", "libx264", vid], check=True)
            report = {"format": "studio.director.report", "version": 1, "name": "mini",
                      "inputs": {"replay": {"path": "r.replay.json", "sha256": sha}},
                      "replay": {"id": "mini"}, "request": {"camera": {"mode": "auto"}, "segments": []},
                      "range": {"fromTick": 0.0, "toTick": 59.0},
                      "timeMap": {"fps": 30, "frames": tm.frames, "segments": [[20, 30, 0.4]]},
                      "video": {"path": "v.mp4", "frames": tm.frames, "fps": 30, "width": 160, "height": 90},
                      "events": [{"index": i, "tick": e["tick"], "type": e["type"], "actor": e.get("actor"), "ability": e.get("ability"),
                                  "frame": tm.frame_of(e["tick"])} for i, e in enumerate(ev)]}
            rpp = os.path.join(tmp, "mini.report.json")
            with open(rpp, "w") as f:
                json.dump(report, f)
            out_dir = os.path.join(tmp, "out")
            code, out = run_cli("render", "--replay", rp, "--report", rpp, "--map", MAP, "--out", out_dir)
            self.assertEqual(code, 0, out)
            self.assertEqual(out["measure"]["timing"]["maxAbsErrorSamples"], 0)
            self.assertTrue(all(out["mixReport"]["verify"].values()))
            self.assertEqual(out["mapping"]["unknownEvents"], 1)
            self.assertEqual(out["listener"]["mode"], "centered")
            with open(os.path.join(out_dir, "mini.combat-sound.json"), encoding="utf-8") as f:
                full = json.load(f)
            self.assertTrue(full["plan"]["accounted"])
            hits = [c for c in full["cues"] if c["preset"] == "impact.heavy"]
            self.assertEqual(len(hits), 1)
            self.assertEqual(len(hits[0]["events"]), 2)
            self.assertNotIn(tmp, json.dumps(full), "报告不应含本机绝对路径")
            # 输出已存在 → 早失败；成品 MP4 有音轨 → 拒绝作为输入
            code, out = run_cli("render", "--replay", rp, "--report", rpp, "--map", MAP, "--out", out_dir)
            self.assertEqual((code, out["errors"][0]["code"]), (1, "output_exists"))
            code, out = run_cli("check", "--replay", rp, "--report", rpp, "--video", os.path.join(out_dir, "mini.mp4"), "--map", MAP)
            self.assertEqual(code, 1)
            self.assertIn("video_has_audio", {e["code"] for e in out["errors"]})
            # 视频帧数与报告不符 → 早失败
            short = os.path.join(tmp, "short.mp4")
            subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", vid, "-frames:v", "10", "-c:v", "libx264", short], check=True)
            code, out = run_cli("check", "--replay", rp, "--report", rpp, "--video", short, "--map", MAP)
            self.assertIn("video_report_mismatch", {e["code"] for e in out["errors"]})


if __name__ == "__main__":
    unittest.main()
