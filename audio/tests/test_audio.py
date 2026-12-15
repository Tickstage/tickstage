"""studio-audio 测试。运行：cd studio && python3 -m unittest discover -s audio/tests -v

只用合成素材与 lavfi 小视频；原版 assets 测试仅在设置 STUDIO_AUDIO_ASSETS_ROOT/STUDIO_AUDIO_ASSET_INDEX 时运行。
"""

import hashlib
import io
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from array import array
from contextlib import redirect_stdout

HERE = os.path.dirname(os.path.abspath(__file__))
STUDIO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.dirname(HERE))

from studio_audio import cli, dsp, inputs, media, mix  # noqa: E402
from studio_audio.resources import DirPack, Library  # noqa: E402

RATE = 48000


def tone(freq, seconds, rate=RATE, amp=0.5, attack=0):
    n = int(seconds * rate)
    return array("d", (amp * math.sin(2 * math.pi * freq * i / rate) * (min(1.0, i / attack) if attack else 1.0) for i in range(n)))


def write_ogg(path, chans, rate=RATE):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    wav = path + ".tmp.wav"
    dsp.write_wav(wav, chans, rate)
    media.encode_ogg(wav, path)
    os.remove(wav)


def sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def run_cli(*argv):
    buf = io.StringIO()
    with redirect_stdout(buf):
        code = cli.main([str(a) for a in argv])
    return code, json.loads(buf.getvalue())


class Fixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="studio-audio-test-")
        t = cls.tmp
        base = os.path.join(t, "base", "assets", "t")
        # 方波起音的短音，便于定位；44.1 kHz 用来测重采样
        write_ogg(os.path.join(base, "sounds", "beep.ogg"), [tone(1000, 0.25, 44100, attack=0)], 44100)
        for i, f in enumerate((300, 600, 900)):
            write_ogg(os.path.join(base, "sounds", f"var{i}.ogg"), [tone(f, 0.2)])
        write_ogg(os.path.join(base, "sounds", "wide.ogg"), [tone(500, 0.2), tone(700, 0.2)])
        write_ogg(os.path.join(base, "sounds", "loud.ogg"), [tone(200, 0.5, amp=0.99)])
        sounds = {
            "beep": {"sounds": ["t:beep"]},
            "var": {"sounds": ["t:var0", "t:var1", "t:var2"]},
            "wide": {"sounds": ["t:wide"]},
            "loud": {"sounds": ["t:loud"]},
            "far": {"sounds": [{"name": "t:beep", "attenuation_distance": 4}]},
            "ref": {"sounds": [{"name": "t:beep", "type": "event"}]},
            "broken": {"sounds": ["t:var0", "t:does_not_exist"]},
            "cycle_a": {"sounds": [{"name": "t:cycle_b", "type": "event"}]},
            "cycle_b": {"sounds": [{"name": "t:cycle_a", "type": "event"}]},
        }
        with open(os.path.join(base, "sounds.json"), "w") as f:
            json.dump(sounds, f)
        over = os.path.join(t, "over", "assets", "t")
        write_ogg(os.path.join(over, "sounds", "alt.ogg"), [tone(1500, 0.1)])
        with open(os.path.join(over, "sounds.json"), "w") as f:
            json.dump({"var": {"replace": True, "sounds": ["t:alt"]}, "beep": {"sounds": [{"name": "t:alt", "weight": 3}]}}, f)
        cls.base = os.path.join(t, "base")
        cls.over = os.path.join(t, "over")
        cls.video = os.path.join(t, "v.mp4")
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=20", "-t", "2",
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", cls.video], check=True)
        cls.video_audio = os.path.join(t, "va.mp4")
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", cls.video, "-f", "lavfi", "-i", "sine=f=440:d=2",
                        "-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", "aac", cls.video_audio], check=True)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def cues(self, events, name="c.json"):
        p = os.path.join(self.tmp, name)
        with open(p, "w") as f:
            json.dump({"format": "studio-audio-cues", "formatVersion": 1, "tickRate": 20, "events": events}, f)
        return p

    def outdir(self):
        return tempfile.mkdtemp(dir=self.tmp)

    def mix(self, events, *extra, video=None, name="c.json"):
        p = self.cues(events, name)
        out = self.outdir()
        args = ["mix", p, "--pack", self.base, "--out", out, "--no-listener"]
        if video:
            args += ["--video", video]
        elif "--duration-seconds" not in extra:
            args += ["--duration-seconds", "1.5"]
        code, rep = run_cli(*args, *extra)
        return code, rep, out


class DspTests(unittest.TestCase):
    def test_java_random_matches_java_util_random(self):
        self.assertEqual(dsp.JavaRandom(0).next_bits(32), -1155484576)
        self.assertEqual(dsp.JavaRandom(42).next_bits(32), -1170105035)
        r = dsp.JavaRandom(7)
        vals = [r.next_int(3) for _ in range(200)]
        self.assertEqual(set(vals), {0, 1, 2})

    def test_resample_pitch_and_rate(self):
        src = tone(1000, 0.5, 44100)
        out = dsp.resample([src], 44100, 2.0, 48000)[0]
        self.assertEqual(len(out), math.ceil(len(src) / (44100 * 2.0 / 48000)))
        crossings = sum(1 for a, b in zip(out, out[1:]) if a <= 0 < b)
        seconds = len(out) / 48000
        self.assertAlmostEqual(crossings / seconds, 2000, delta=20)
        same = dsp.resample([src], 44100, 1.0, 44100)[0]
        self.assertEqual(list(same), list(src))

    def test_add_into_sums_and_clips_bounds(self):
        dst = array("d", [0.0] * 10)
        dsp.add_into(dst, array("d", [1.0] * 4), -2, 0.5)
        dsp.add_into(dst, array("d", [1.0] * 4), 0, 0.25)
        dsp.add_into(dst, array("d", [1.0] * 4), 8, 1.0)
        self.assertEqual(list(dst), [0.75, 0.75, 0.25, 0.25, 0, 0, 0, 0, 1.0, 1.0])

    def test_pan_right_hand_rule(self):
        eye, target = [0, 0, 0], [0, 0, 1]  # 面朝 +Z
        self.assertGreater(dsp.pan_of(eye, target, [-3, 0, 1]), 0.5)   # −X 在右
        self.assertLess(dsp.pan_of(eye, target, [3, 0, 1]), -0.5)
        self.assertEqual(dsp.pan_of(eye, target, [0, 0, 5]), 0.0)
        gl, gr = dsp.pan_gains(1.0)
        self.assertAlmostEqual(gl, 0.0, places=9)
        self.assertAlmostEqual(gr, 1.0, places=9)

    def test_linear_attenuation(self):
        self.assertEqual(dsp.linear_attenuation(0, 16), 1.0)
        self.assertAlmostEqual(dsp.linear_attenuation(8, 16), 0.5)
        self.assertEqual(dsp.linear_attenuation(20, 16), 0.0)

    def test_limiter_never_exceeds_ceiling(self):
        a = tone(100, 0.3, amp=3.0)
        (l, r), st = dsp.limit([a, array("d", a)], RATE, -1.0)
        self.assertLessEqual(dsp.peak([l, r]), 10 ** (-1 / 20) + 1e-12)
        self.assertGreater(st["limitedFrames"], 0)
        self.assertGreater(st["maxReductionDb"], 9)


class VerifyTests(unittest.TestCase):
    """核对器自身要能抓到错位与漏音，否则“核对通过”没有意义。"""

    def signal(self):
        t = array("d", [0.0] * 2000) + tone(1000, 0.2) + array("d", [0.0] * 4000)
        return [t, array("d", t)]

    def test_lag_detects_shift_on_periodic_tone(self):
        m = self.signal()
        for shift in (0, 37, 480, -200):
            if shift >= 0:
                d = [array("d", [0.0] * shift) + c[:len(c) - shift] for c in m]
            else:
                d = [c[-shift:] + array("d", [0.0] * -shift) for c in m]
            lag, corr = mix.estimate_lag(m, d, [{"start": 2000}], RATE)
            self.assertEqual(lag, shift)
            self.assertGreater(corr, 0.99)

    def test_envelope_catches_dropout(self):
        m = self.signal()
        ok = mix.envelope_check(m, m, 0, RATE)
        self.assertTrue(ok["ok"])
        d = [array("d", c) for c in m]
        for c in d:
            for i in range(4000, 6000):
                c[i] = 0.0
        bad = mix.envelope_check(m, d, 0, RATE)
        self.assertFalse(bad["ok"])
        self.assertGreater(bad["dropWindows"], 0)


class LibraryTests(Fixture):
    def test_merge_replace_append_and_event_ref(self):
        lib = Library([DirPack(self.base, "base"), DirPack(self.over, "over")])
        self.assertEqual([e["name"] for e in lib.events["t:var"]["entries"]], ["t:alt"])           # replace
        self.assertEqual([e["name"] for e in lib.events["t:beep"]["entries"]], ["t:beep", "t:alt"])  # 追加
        self.assertEqual(lib.weight("t:beep"), 4)
        self.assertEqual(lib.weight("t:ref"), 4)  # event 条目的权重 = 被引用事件的总权重
        chain, err = lib.select("t:ref", dsp.JavaRandom(1))
        self.assertIsNone(err)
        self.assertEqual(chain[0]["type"], "event")
        _, err = lib.select("t:cycle_a", dsp.JavaRandom(1))
        self.assertEqual(err[0], "sound_event_cycle")
        layer, rel, data = lib.find_file("t:alt")
        self.assertEqual(layer.label, "over")

    def test_seeded_selection_follows_java_random(self):
        lib = Library([DirPack(self.base, "base")])
        for seed in range(20):
            chain, _ = lib.select("t:var", dsp.JavaRandom(seed))
            self.assertEqual(chain[0]["name"], f"t:var{dsp.JavaRandom(seed).next_int(3)}")


class InputTests(Fixture):
    def test_rune_crystal_fxp_has_five_sound_events(self):
        cues, diags, packs = inputs.load(os.path.join(STUDIO, "delivery/dist/rune_crystal"), anchor=inputs.Anchor())
        self.assertEqual([d for d in diags if d["severity"] == "error"], [])
        ev = cues["events"]
        self.assertEqual([e["tick"] for e in ev], [0, 20, 40, 78, 92])
        self.assertEqual(ev[3]["sound"], "minecraft:block.amethyst_cluster.break")
        self.assertEqual(ev[3]["entity"], "crystal")
        self.assertTrue(packs and packs[0].endswith("resourcepack.zip"))

    def test_fxp_entity_interpolation_and_anchor_yaw(self):
        doc = {"format": "studio-fx-playback", "anchor": {"followYaw": True}, "durationTicks": 20, "timeline": [
            {"tick": 0, "ops": [{"op": "spawn", "entity": "e", "transform": {"translation": [0, 1, 0]}}]},
            {"tick": 1, "ops": [{"op": "transform", "entity": "e", "transform": {"translation": [0, 3, 0]}, "duration": 10}]},
            {"tick": 6, "ops": [{"op": "sound", "entity": "e", "sound": "t:beep", "offset": [1, 0, 0]}]},
        ]}
        p = os.path.join(self.tmp, "e.fxp.json")
        with open(p, "w") as f:
            json.dump(doc, f)
        cues, diags, _ = inputs.load(p, anchor=inputs.Anchor(10, 0, 0, 90))
        pos = cues["events"][0]["position"]
        self.assertAlmostEqual(pos[0], 10.0)
        self.assertAlmostEqual(pos[1], 2.0)
        self.assertAlmostEqual(pos[2], 1.0)

    def test_choreo_viewer_filter_and_namespace(self):
        evs = [{"seq": 1, "tick": 0, "kind": "sound", "owner": "hero", "views": ["first"], "position": [0, 0, 0],
                "data": {"sound": "beep", "volume": 1, "pitch": 1}},
               {"seq": 2, "tick": 5, "kind": "sound", "owner": "hero", "views": None, "position": [0, 0, 0],
                "data": {"sound": "beep", "volume": 1, "pitch": 1}},
               {"seq": 3, "tick": 5, "kind": "spawn"}]
        p = os.path.join(self.tmp, "ch.json")
        with open(p, "w") as f:
            json.dump(evs, f)
        cues, _, _ = inputs.load(p, anchor=inputs.Anchor(0, 0.1, 0), default_ns="t", viewer=("hero", "third"))
        self.assertEqual(len(cues["events"]), 2)
        filtered = [e for e in cues["events"] if "filtered" in e]
        self.assertEqual(len(filtered), 1)
        self.assertEqual(cues["events"][0]["sound"], "t:beep")
        self.assertAlmostEqual(cues["events"][0]["position"][1], 0.1)


class MixTests(Fixture):
    def test_overlap_is_sum_of_parts(self):
        a = {"id": "a", "tick": 2, "sound": "t:beep"}
        b = {"id": "b", "tick": 3, "sound": "t:wide", "volume": 0.5}
        _, ra, oa = self.mix([a], name="a.json")
        _, rb, ob = self.mix([b], name="b.json")
        code, rab, oab = self.mix([a, b], name="ab.json")
        self.assertEqual(code, 0, rab)
        _, la = dsp.read_wav16(os.path.join(oa, "mix.wav"))
        _, lb = dsp.read_wav16(os.path.join(ob, "mix.wav"))
        _, lab = dsp.read_wav16(os.path.join(oab, "mix.wav"))
        worst = max(abs(lab[c][i] - la[c][i] - lb[c][i]) for c in range(2) for i in range(len(lab[0])))
        self.assertLess(worst, 2.5 / 32767)
        start = rab["events"][0]["timing"]["startSample"]
        self.assertEqual(start, int(2 / 20 * RATE))
        self.assertEqual(max(abs(x) for x in lab[0][:start]), 0.0)
        self.assertGreater(max(abs(x) for x in lab[0][start:start + 200]), 0.01)
        self.assertEqual(rab["summary"]["mixed"], 2)
        self.assertTrue(rab["summary"]["accounted"])

    def test_resample_44100_source_to_48000_and_pitch(self):
        code, rep, _ = self.mix([{"id": "p", "tick": 0, "sound": "t:beep", "pitch": 2.0}])
        self.assertEqual(code, 0, rep)
        ev = rep["events"][0]
        self.assertEqual(ev["decoded"]["sampleRate"], 44100)
        self.assertAlmostEqual(ev["timing"]["durationSeconds"], ev["decoded"]["seconds"] / 2, delta=0.001)

    def test_pitch_clamp_warns(self):
        code, rep, _ = self.mix([{"id": "p", "tick": 0, "sound": "t:beep", "pitch": 3.0}])
        self.assertEqual(code, 0)
        self.assertEqual(rep["events"][0]["applied"]["pitch"], 2.0)
        self.assertIn("pitch_clamped", [w["code"] for w in rep["warnings"]])

    def test_negative_tick_fails_without_outputs(self):
        code, rep, out = self.mix([{"id": "n", "tick": -1, "sound": "t:beep"}])
        self.assertEqual(code, 1)
        self.assertIn("negative_tick", [e["code"] for e in rep["errors"]])
        self.assertEqual(os.listdir(out), [])

    def test_time_boundaries(self):
        code, rep, out = self.mix([{"id": "late", "tick": 39.9, "sound": "t:beep"}], video=self.video)
        self.assertEqual(code, 0, rep)
        self.assertEqual(rep["events"][0]["status"], "truncated")
        self.assertIn("truncated", [w["code"] for w in rep["warnings"]])
        code, rep, out = self.mix([{"id": "out", "tick": 40, "sound": "t:beep"}], video=self.video)
        self.assertEqual(code, 1)
        self.assertIn("event_outside_video", [e["code"] for e in rep["errors"]])
        self.assertEqual(os.listdir(out), [])
        code, rep, _ = self.mix([{"id": "out", "tick": 40, "sound": "t:beep"}, {"id": "ok", "tick": 0, "sound": "t:beep"}],
                                "--allow-outside", video=self.video)
        self.assertEqual(code, 0)
        self.assertEqual([e["status"] for e in rep["events"]], ["omitted", "mixed"])
        code, rep, _ = self.mix([{"id": "head", "tick": 5, "sound": "t:beep"}], "--start-tick", "7", video=self.video)
        self.assertEqual(code, 0, rep)
        ev = rep["events"][0]
        self.assertEqual(ev["status"], "truncated")
        self.assertAlmostEqual(ev["truncated"]["headSeconds"], 0.1, delta=1e-6)

    def test_stop_tick_cuts_tail_with_fade(self):
        full = {"id": "full", "tick": 2, "sound": "t:loud"}
        code, rf, of = self.mix([full], name="full.json")
        self.assertEqual(code, 0, rf)
        code, rs, os_ = self.mix([dict(full, id="cut", stopTick=6)], name="cut.json")
        self.assertEqual(code, 0, rs)
        ev = rs["events"][0]
        self.assertEqual(ev["status"], "truncated")
        self.assertEqual(ev["stopTick"], 6)
        self.assertAlmostEqual(ev["truncated"]["stoppedSeconds"], ev["decoded"]["seconds"] - 0.2, delta=1e-3)
        _, lf = dsp.read_wav16(os.path.join(of, "mix.wav"))
        _, ls = dsp.read_wav16(os.path.join(os_, "mix.wav"))
        stop = int(6 / 20 * RATE)
        self.assertEqual(max(abs(x) for x in ls[0][stop:]), 0.0)
        self.assertGreater(max(abs(x) for x in lf[0][stop:stop + 2000]), 0.1)
        head = int(2 / 20 * RATE)
        self.assertEqual(ls[0][head:stop - 300], lf[0][head:stop - 300])
        code, rb, _ = self.mix([dict(full, id="bad", stopTick=2)], name="bad.json")
        self.assertEqual(code, 1)
        self.assertIn("invalid_value", [e["code"] for e in rb["errors"]])

    def test_missing_resources_strict_and_allow(self):
        code, rep, out = self.mix([{"id": "u", "tick": 0, "sound": "t:nope"}])
        self.assertEqual(code, 1)
        self.assertIn("unknown_sound_event", [e["code"] for e in rep["errors"]])
        self.assertEqual(os.listdir(out), [])
        code, rep, out = self.mix([{"id": "b", "tick": 0, "sound": "t:broken"}])
        self.assertEqual(code, 1)  # 即使碰巧选到存在的变体也要失败
        self.assertIn("missing_sound_file", [e["code"] for e in rep["errors"]])
        code, rep, out = self.mix([{"id": "b", "tick": 0, "sound": "t:broken"}, {"id": "u", "tick": 1, "sound": "t:nope"}],
                                  "--allow-missing")
        self.assertEqual(code, 0, rep)
        self.assertEqual([e["status"] for e in rep["events"]], ["mixed", "omitted"])
        self.assertEqual(rep["events"][0]["selected"]["name"], "t:var0")
        self.assertEqual(sorted(w["code"] for w in rep["warnings"]), ["missing_sound_file", "unknown_sound_event"])
        code, rep, _ = self.mix([{"id": "c", "tick": 0, "sound": "t:cycle_a"}], "--allow-missing")
        self.assertEqual(code, 1)

    def test_same_seed_reproducible_and_seed_changes_selection(self):
        evs = [{"id": f"v{i}", "tick": i, "sound": "t:var", "volume": 0.2} for i in range(12)]
        _, r1, o1 = self.mix(evs, "--seed", "5")
        _, r2, o2 = self.mix(evs, "--seed", "5")
        _, r3, o3 = self.mix(evs, "--seed", "6")
        pick = lambda r: [e["selected"]["name"] for e in r["events"]]  # noqa: E731
        self.assertEqual(pick(r1), pick(r2))
        self.assertEqual(sha(os.path.join(o1, "mix.wav")), sha(os.path.join(o2, "mix.wav")))
        self.assertNotEqual(pick(r1), pick(r3))
        self.assertGreater(len(set(pick(r1))), 1)
        _, r4, _ = self.mix([{"id": "s", "tick": 0, "sound": "t:var", "seed": 3}])
        self.assertEqual(r4["events"][0]["selected"]["name"], f"t:var{dsp.JavaRandom(3).next_int(3)}")

    def test_video_copied_tracks_and_alignment(self):
        code, rep, out = self.mix([{"id": "a", "tick": 4, "sound": "t:beep"}, {"id": "b", "tick": 20, "sound": "t:var"}],
                                  video=self.video)
        self.assertEqual(code, 0, rep)
        v = rep["verify"]
        self.assertTrue(v["videoCopy"]["ok"] and v["tracks"]["ok"] and v["alignment"]["ok"] and v["decode"]["ok"], v)
        mp4 = os.path.join(out, "mix.mp4")
        self.assertEqual(media.stream_hash(mp4, "v:0"), media.stream_hash(self.video, "v:0"))
        self.assertEqual(rep["events"][0]["timing"]["videoFrame"], 4)
        info = media.probe(mp4)
        self.assertEqual(sorted(s["codec_type"] for s in info["streams"]), ["audio", "video"])
        reenc = os.path.join(self.tmp, "reenc.mp4")
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", mp4, "-map", "0:v", "-c:v", "libx264", "-crf", "30", reenc], check=True)
        self.assertNotEqual(media.stream_hash(reenc, "v:0"), media.stream_hash(self.video, "v:0"))
        code2, rep2, out2 = self.mix([{"id": "a", "tick": 4, "sound": "t:beep"}, {"id": "b", "tick": 20, "sound": "t:var"}],
                                     video=self.video)
        self.assertEqual(rep["outputs"]["mp4"]["sha256"], rep2["outputs"]["mp4"]["sha256"])

    def test_existing_audio_requires_explicit_replace(self):
        code, rep, _ = self.mix([{"id": "a", "tick": 0, "sound": "t:beep"}], video=self.video_audio)
        self.assertEqual(code, 1)
        self.assertIn("video_has_audio", [e["code"] for e in rep["errors"]])
        code, rep, _ = self.mix([{"id": "a", "tick": 0, "sound": "t:beep"}], "--existing-audio", "replace", video=self.video_audio)
        self.assertEqual(code, 0, rep)
        self.assertTrue(rep["verify"]["videoCopy"]["ok"])

    def test_spatial_attenuation_pan_and_stereo(self):
        p = self.cues([{"id": "r", "tick": 0, "sound": "t:beep", "position": [-4, 0, 4]},
                       {"id": "far", "tick": 0, "sound": "t:far", "position": [0, 0, 10]},
                       {"id": "w", "tick": 0, "sound": "t:wide", "position": [100, 0, 0]}], "sp.json")
        code, rep = run_cli("check", p, "--pack", self.base, "--listener-eye", "0,0,0", "--listener-target", "0,0,1",
                            "--duration-seconds", "1")
        self.assertEqual(code, 0, rep)
        r, far, w = rep["events"]
        self.assertGreater(r["spatial"]["pan"], 0.5)
        self.assertAlmostEqual(r["applied"]["attenuation"], 1 - math.sqrt(32) / 16, places=5)
        self.assertEqual(far["status"], "inaudible")
        self.assertEqual(w["spatial"]["mode"], "stereo-passthrough")
        self.assertEqual(w["applied"]["attenuation"], 1.0)
        self.assertEqual(rep["summary"]["inaudible"], 1)
        self.assertTrue(rep["summary"]["accounted"])

    def test_missing_listener_is_an_error(self):
        p = self.cues([{"id": "r", "tick": 0, "sound": "t:beep", "position": [1, 0, 0]}], "nl.json")
        code, rep = run_cli("check", p, "--pack", self.base, "--duration-seconds", "1")
        self.assertEqual(code, 1)
        self.assertIn("missing_listener", [e["code"] for e in rep["errors"]])

    def test_limiter_applied_on_dense_overlap(self):
        evs = [{"id": f"l{i}", "tick": 0, "sound": "t:loud"} for i in range(4)]
        code, rep, out = self.mix(evs)
        self.assertEqual(code, 0, rep)
        lim = rep["mix"]["limiter"]
        self.assertGreater(lim["maxReductionDb"], 0)
        self.assertLessEqual(lim["postPeakDbfs"], -1.0 + 1e-3)

    def test_silence_is_not_success(self):
        code, rep, out = self.mix([{"id": "z", "tick": 0, "sound": "t:beep", "volume": 0}])
        self.assertEqual(code, 1)
        self.assertEqual(rep["events"][0]["status"], "inaudible")
        self.assertIn("nothing_audible", [e["code"] for e in rep["errors"]])
        self.assertEqual(os.listdir(out), [])
        code, rep, _ = self.mix([{"id": "z", "tick": 0, "sound": "t:beep"}], "--volume", "player=0", "--allow-silent")
        self.assertEqual(code, 0, rep)
        self.assertEqual(rep["summary"]["inaudible"], 1)
        self.assertIn("nothing_audible", [w["code"] for w in rep["warnings"]])
        p = os.path.join(self.tmp, "nosound.json")
        with open(p, "w") as f:
            json.dump([{"seq": 1, "tick": 0, "kind": "spawn"}], f)
        code, rep = run_cli("mix", p, "--video", self.video, "--no-listener", "--out", self.outdir())
        self.assertEqual(code, 1)
        self.assertIn("nothing_audible", [e["code"] for e in rep["errors"]])

    def test_each_event_reports_its_own_missing_file(self):
        code, rep, _ = self.mix([{"id": "a", "tick": 0, "sound": "t:broken"}, {"id": "b", "tick": 1, "sound": "t:broken"}])
        self.assertEqual(code, 1)
        self.assertEqual(sorted(e["event"] for e in rep["errors"] if e["code"] == "missing_sound_file"), ["a", "b"])

    def test_malformed_input_gives_json_not_traceback(self):
        code, rep, _ = self.mix([{"id": "m", "tick": 0, "sound": 5}])
        self.assertEqual(code, 1)
        self.assertIn("missing_field", [e["code"] for e in rep["errors"]])
        p = os.path.join(self.tmp, "badtl.fxp.json")
        with open(p, "w") as f:
            json.dump({"format": "studio-fx-playback", "timeline": [5]}, f)
        code, rep = run_cli("mix", p, "--no-listener", "--duration-seconds", "1", "--out", self.outdir())
        self.assertEqual(code, 1)
        self.assertFalse(rep["ok"])
        self.assertTrue(rep["errors"])

    def test_synth_replace_refuses_foreign_directory(self):
        d = os.path.join(self.tmp, "foreign")
        os.makedirs(d)
        with open(os.path.join(d, "keep.txt"), "w") as f:
            f.write("x")
        code, rep = run_cli("synth-demo", "--out", d, "--replace")
        self.assertEqual(code, 1)
        self.assertTrue(os.path.isfile(os.path.join(d, "keep.txt")))

    def test_usage_error_exit_2(self):
        with self.assertRaises(SystemExit) as cm, redirect_stdout(io.StringIO()):
            import contextlib
            with contextlib.redirect_stderr(io.StringIO()):
                cli.main(["mix", "x.json"])
        self.assertEqual(cm.exception.code, 2)


@unittest.skipUnless(os.environ.get("STUDIO_AUDIO_ASSETS_ROOT") and os.environ.get("STUDIO_AUDIO_ASSET_INDEX"),
                     "未设置原版 assets 环境变量，跳过本机原版验收")
class VanillaTests(unittest.TestCase):
    def test_rune_crystal_resolves_all_five(self):
        code, rep = run_cli("check", os.path.join(STUDIO, "delivery/dist/rune_crystal"), "--listener-eye", "0,3.27,8.21",
                            "--listener-target", "0,1.3,0", "--duration-seconds", "6.6333333")
        self.assertEqual(code, 0, rep.get("errors"))
        self.assertEqual(rep["summary"]["mixed"] + rep["summary"]["truncated"], 5)
        for e in rep["events"]:
            self.assertEqual(e["selected"]["file"]["origin"], "vanilla")
        self.assertNotIn(os.environ["STUDIO_AUDIO_ASSETS_ROOT"], json.dumps(rep))


if __name__ == "__main__":
    unittest.main()
