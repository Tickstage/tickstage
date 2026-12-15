"""内置合成试听回退的测试（docs/audio-builtin-synth.md）。

全部离线：不读游戏资源、不联网。原版相关用例用临时目录伪造的索引 + 测试正弦音，不是真实 Minecraft 文件。
运行：python3 -m unittest discover -s audio/tests -v
"""

import hashlib
import io
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, os.path.dirname(HERE))

from studio_audio import builtin, cli, dsp, media, mix  # noqa: E402
from studio_audio.resources import split_id, valid_id  # noqa: E402

VANILLA_ENV = ("STUDIO_AUDIO_ASSETS_ROOT", "STUDIO_AUDIO_ASSET_INDEX")
EXAMPLES = {"rune_crystal": 5, "frost_lantern": 2}


def clean_env():
    return {k: v for k, v in os.environ.items() if k not in VANILLA_ENV}


def run_cli(*argv):
    buf = io.StringIO()
    with mock.patch.dict(os.environ, clean_env(), clear=True), redirect_stdout(buf):
        code = cli.main([str(a) for a in argv])
    return code, json.loads(buf.getvalue())


def sounds_in(doc):
    """fx 源里所有 {sound: ...} 指令（递归），按出现顺序。"""
    out = []
    if isinstance(doc, dict):
        if isinstance(doc.get("sound"), str):
            out.append(doc)
        for v in doc.values():
            out += sounds_in(v)
    elif isinstance(doc, list):
        for v in doc:
            out += sounds_in(v)
    return out


def example_sounds(name):
    with open(os.path.join(ROOT, "delivery/examples", name, f"{name}.fx.json"), encoding="utf-8") as f:
        return sounds_in(json.load(f))


def tone(freq, seconds, rate=48000):
    from array import array
    return array("d", (0.5 * math.sin(2 * math.pi * freq * i / rate) for i in range(int(seconds * rate))))


def write_ogg(path, freq=700, seconds=0.2):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    wav = path + ".tmp.wav"
    dsp.write_wav(wav, [tone(freq, seconds)], 48000)
    media.encode_ogg(wav, path)
    os.remove(wav)


def is_vanilla_marker(res):
    """gallery（web/lib/audio.mjs）判本机原版的规则：origin 为 vanilla 或 layer 以 vanilla 开头。"""
    return res.get("origin") == "vanilla" or str(res.get("layer", "")).startswith("vanilla")


class Base(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="studio-audio-builtin-")

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def cues(self, events):
        fd, p = tempfile.mkstemp(suffix=".json", dir=self.tmp)
        with os.fdopen(fd, "w") as f:
            json.dump({"format": "studio-audio-cues", "formatVersion": 1, "tickRate": 20, "events": events}, f)
        return p

    def outdir(self):
        return tempfile.mkdtemp(dir=self.tmp)

    def mix(self, events, *extra):
        out = self.outdir()
        code, rep = run_cli("mix", self.cues(events), "--out", out, "--no-listener", "--duration-seconds", "6", *extra)
        return code, rep, out


class CatalogTests(unittest.TestCase):
    def test_every_entry_synthesizes_mono_finite_audible(self):
        for key, spec in builtin.CATALOG.items():
            ns, path = split_id(key)
            self.assertEqual(ns, "minecraft")
            self.assertTrue(valid_id(ns, path), key)
            for v in range(1, spec[2] + 1):
                x = builtin.synthesize(key, v)
                peak = max(map(abs, x))
                self.assertTrue(all(s == s for s in x), key)
                self.assertGreater(peak, 0.3, key)
                self.assertLessEqual(peak, 0.81, key)
                self.assertLessEqual(len(x) / builtin.RATE, 5.0, key)
                self.assertEqual(abs(x[-1]), 0.0, f"{key} 末尾应淡出到 0")

    def test_repo_keys_are_covered(self):
        keys = {s["sound"] for n in EXAMPLES for s in example_sounds(n)}
        java = os.path.join(ROOT, "combat/paper/src/main/java/studio/combat/paper/engine/Presenter.java")
        if os.path.isfile(java):
            with open(java, encoding="utf-8") as f:
                keys |= set(re.findall(r'"(minecraft:[a-z0-9_.]+)"', f.read()))
        self.assertGreaterEqual(len(keys), 13)
        self.assertEqual(sorted(k for k in keys if k not in builtin.CATALOG), [])

    def test_variants_differ_and_layer_rejects_foreign_paths(self):
        a = builtin.synthesize("minecraft:block.glass.break", 1)
        b = builtin.synthesize("minecraft:block.glass.break", 2)
        self.assertNotEqual(a.tobytes(), b.tobytes())
        layer = builtin.BuiltinSynth()
        self.assertIsNone(layer.read(f"{builtin.FILE_NS}/minecraft/block.glass.break/9"))
        self.assertIsNone(layer.read(f"{builtin.FILE_NS}/minecraft/block.glas.break/1"))
        self.assertIsNone(layer.read("minecraft/sounds/block/glass1.ogg"))
        self.assertIsNotNone(layer.read(f"{builtin.FILE_NS}/minecraft/block.glass.break/1"))

    def test_label_is_not_a_vanilla_marker(self):
        self.assertFalse(is_vanilla_marker({"origin": builtin.ORIGIN, "layer": builtin.LABEL}))


class FallbackTests(Base):
    def test_examples_all_mixed_from_builtin_without_assets(self):
        for name, n in EXAMPLES.items():
            src = example_sounds(name)
            self.assertEqual(len(src), n)
            evs = [{"id": f"s{i}", "tick": s["tick"], "sound": s["sound"], "volume": s.get("volume", 1.0),
                    "pitch": s.get("pitch", 1.0), "position": None} for i, s in enumerate(src)]
            code, rep, out = self.mix(evs)
            self.assertEqual(code, 0, rep.get("errors"))
            self.assertEqual(rep["summary"]["mixed"] + rep["summary"]["truncated"], n)
            for e, s in zip(rep["events"], src):
                self.assertEqual(e["sound"], s["sound"])  # 资源键不变
                self.assertEqual(e["selected"]["file"]["origin"], builtin.ORIGIN)
                self.assertEqual(e["selected"]["synthetic"]["resourceKey"], s["sound"])
            self.assertEqual(rep["resources"], [{"layer": builtin.LABEL, "origin": builtin.ORIGIN, "synthetic": True}])
            self.assertFalse(any(is_vanilla_marker(r) for r in rep["resources"]))
            self.assertEqual(rep["builtinSynth"]["events"], [e["id"] for e in evs])
            self.assertEqual(rep["tool"]["builtinSynth"], builtin.LABEL)
            self.assertIn(builtin.APPROXIMATION, rep["approximations"])
            self.assertEqual([w["code"] for w in rep["warnings"]], ["builtin_synth_preview"])
            with open(os.path.join(out, "mix.report.json"), encoding="utf-8") as f:
                self.assertEqual(json.load(f)["builtinSynth"]["label"], builtin.LABEL)

    def test_typos_and_uncatalogued_keys_fail_loudly(self):
        for key, hint in (("minecraft:block.glas.break", "minecraft:block.glass.break"),
                          ("minecraft:block.amethyst_block.chimes", "minecraft:block.amethyst_block.chime"),
                          ("minecraft:block.glass", "minecraft:block.glass.break"),
                          ("minecraft:entity.cow.ambient", None),
                          ("minecraft:custom.rune_hum", None),
                          ("glacierfx:block.glass.break", None)):
            code, rep, out = self.mix([{"id": "x", "tick": 0, "sound": key}])
            self.assertEqual(code, 1, key)
            errs = [e for e in rep["errors"] if e["code"] == "unknown_sound_event"]
            self.assertEqual(len(errs), 1, key)
            self.assertEqual(errs[0].get("suggestion"), hint, key)
            self.assertIn("不会用别的声音代替", errs[0]["message"])
            self.assertEqual(rep["events"][0]["status"], "error")
            self.assertNotIn("selected", rep["events"][0])
            self.assertEqual(os.listdir(out), [])
        # --allow-missing 只把它降为 omitted 警告，同样不替代
        code, rep, _ = self.mix([{"id": "x", "tick": 0, "sound": "minecraft:block.glas.break"},
                                 {"id": "y", "tick": 5, "sound": "minecraft:block.glass.break"}], "--allow-missing")
        self.assertEqual(code, 0, rep.get("errors"))
        self.assertEqual([e["status"] for e in rep["events"]], ["omitted", "mixed"])
        self.assertEqual(rep["builtinSynth"]["events"], ["y"])

    def test_user_pack_definition_wins_even_when_broken(self):
        pack = os.path.join(self.tmp, "userpack")
        write_ogg(os.path.join(pack, "assets/minecraft/sounds/custom/glass.ogg"), 900)
        with open(os.path.join(pack, "assets/minecraft/sounds.json"), "w") as f:
            json.dump({"block.glass.break": {"sounds": ["custom/glass"]},
                       "block.bell.use": {"sounds": ["custom/missing_bell"]}}, f)
        code, rep, _ = self.mix([{"id": "g", "tick": 0, "sound": "minecraft:block.glass.break"}], "--pack", pack)
        self.assertEqual(code, 0, rep.get("errors"))
        self.assertEqual(rep["events"][0]["selected"]["file"]["origin"], "pack")
        self.assertNotIn("synthetic", rep["events"][0]["selected"])
        self.assertEqual(rep["resources"], [{"layer": "userpack", "origin": "pack"}])
        self.assertNotIn("builtinSynth", rep)
        self.assertNotIn("builtinSynth", rep["tool"])
        self.assertEqual(rep["approximations"], mix.APPROXIMATIONS)
        self.assertEqual(rep["warnings"], [])
        # 包里定义了键但文件缺失：照常报缺文件，不偷偷换成合成音
        code, rep, _ = self.mix([{"id": "b", "tick": 0, "sound": "minecraft:block.bell.use"}], "--pack", pack)
        self.assertEqual(code, 1)
        self.assertIn("missing_sound_file", [e["code"] for e in rep["errors"]])
        code, rep, _ = self.mix([{"id": "b", "tick": 0, "sound": "minecraft:block.bell.use"}], "--pack", pack, "--allow-missing",
                                "--allow-silent")
        self.assertEqual(rep["events"][0]["status"], "omitted")
        self.assertNotIn("builtinSynth", rep)

    def test_pack_event_reference_falls_through_to_builtin(self):
        pack = os.path.join(self.tmp, "refpack")
        os.makedirs(os.path.join(pack, "assets/mymod"))
        with open(os.path.join(pack, "assets/mymod/sounds.json"), "w") as f:
            json.dump({"boom": {"sounds": [{"name": "minecraft:entity.generic.explode", "type": "event"}]}}, f)
        code, rep, _ = self.mix([{"id": "b", "tick": 0, "sound": "mymod:boom"}], "--pack", pack)
        self.assertEqual(code, 0, rep.get("errors"))
        sel = rep["events"][0]["selected"]
        self.assertEqual(sel["via"], ["minecraft:entity.generic.explode"])
        self.assertEqual(sel["synthetic"]["synthKey"], "minecraft:entity.generic.explode")
        self.assertEqual(rep["events"][0]["sound"], "mymod:boom")

    def test_pack_cannot_impersonate_synth_files(self):
        pack = os.path.join(self.tmp, "imposter")
        write_ogg(os.path.join(pack, f"assets/{builtin.FILE_NS}/sounds/minecraft/block.glass.break/1.ogg"), 300)
        os.makedirs(os.path.join(pack, "assets/mymod"), exist_ok=True)
        with open(os.path.join(pack, "assets/mymod/sounds.json"), "w") as f:
            json.dump({"x": {"sounds": [f"{builtin.FILE_NS}:minecraft/block.glass.break/1"]}}, f)
        code, rep, _ = self.mix([{"id": "x", "tick": 0, "sound": "mymod:x"}], "--pack", pack)
        self.assertEqual(code, 0, rep.get("errors"))
        want = hashlib.sha1(builtin.wav_bytes(builtin.synthesize("minecraft:block.glass.break", 1))).hexdigest()
        self.assertEqual(rep["events"][0]["selected"]["sha1"], want)

    def test_explicit_vanilla_index_disables_builtin(self):
        """伪造的“原版”索引（测试正弦音，不是游戏文件）：给了原版就不回退，标记仍是 vanilla。"""
        assets = os.path.join(self.tmp, "fake-assets")
        ogg = os.path.join(self.tmp, "fake.ogg")
        write_ogg(ogg, 500)
        with open(ogg, "rb") as f:
            ogg_bytes = f.read()
        objs = {}
        sj = json.dumps({"block.bell.use": {"sounds": ["block/bell/fake"]}}).encode()
        for rel, data in (("minecraft/sounds.json", sj), ("minecraft/sounds/block/bell/fake.ogg", ogg_bytes)):
            h = hashlib.sha1(data).hexdigest()
            os.makedirs(os.path.join(assets, "objects", h[:2]), exist_ok=True)
            with open(os.path.join(assets, "objects", h[:2], h), "wb") as f:
                f.write(data)
            objs[rel] = {"hash": h, "size": len(data)}
        os.makedirs(os.path.join(assets, "indexes"))
        with open(os.path.join(assets, "indexes", "fake.json"), "w") as f:
            json.dump({"objects": objs}, f)
        args = ("--assets-root", assets, "--asset-index", "fake")
        code, rep, _ = self.mix([{"id": "b", "tick": 0, "sound": "minecraft:block.bell.use"}], *args)
        self.assertEqual(code, 0, rep.get("errors"))
        self.assertEqual(rep["events"][0]["selected"]["file"]["origin"], "vanilla")
        self.assertEqual(rep["resources"], [{"layer": "vanilla-index:fake", "origin": "vanilla"}])
        self.assertNotIn("builtinSynth", rep)
        code, rep, _ = self.mix([{"id": "g", "tick": 0, "sound": "minecraft:block.glass.break"}], *args)
        self.assertEqual(code, 1)
        err = [e for e in rep["errors"] if e["code"] == "unknown_sound_event"][0]
        self.assertNotIn("内置合成", err["message"])
        self.assertNotIn("suggestion", err)
        self.assertTrue(all(is_vanilla_marker(r) for r in rep["resources"]))

    def test_switch_off_restores_old_behaviour(self):
        """tickstage 对登记了需本机原版的便携包传 --no-builtin-synth：行为与没有回退时完全相同。"""
        code, rep, out = self.mix([{"id": "g", "tick": 0, "sound": "minecraft:block.glass.break"}], "--no-builtin-synth")
        self.assertEqual(code, 1)
        err = [e for e in rep["errors"] if e["code"] == "unknown_sound_event"][0]
        self.assertEqual(err["message"], "声音事件 `minecraft:block.glass.break` 在任何资源层的 sounds.json 里都没有")
        self.assertEqual(rep["params"]["builtinSynth"], "off")
        self.assertEqual(os.listdir(out), [])
        code, rep, _ = self.mix([{"id": "g", "tick": 0, "sound": "minecraft:block.glass.break"}])
        self.assertNotIn("builtinSynth", rep["params"])

    def test_reproducible_across_processes(self):
        evs = [{"id": "a", "tick": 0, "sound": "minecraft:block.amethyst_block.chime", "position": None},
               {"id": "b", "tick": 10, "sound": "minecraft:entity.generic.explode", "volume": 0.5, "position": None}]
        p = self.cues(evs)
        shas = []
        for _ in range(2):
            out = self.outdir()
            r = subprocess.run([os.path.join(ROOT, "audio/bin/studio-audio"), "mix", p, "--out", out, "--no-listener"],
                               env=clean_env(), capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout[-2000:])
            with open(os.path.join(out, "mix.wav"), "rb") as f:
                shas.append(hashlib.sha256(f.read()).hexdigest())
        self.assertEqual(shas[0], shas[1])


STUDIO_FX = os.path.join(ROOT, "target/release/studio-fx")


@unittest.skipUnless(os.access(STUDIO_FX, os.X_OK), "没有 target/release/studio-fx，跳过真实交付目录用例")
class BundleTests(Base):
    def test_built_bundles_resolve_every_sound_offline(self):
        for name, n in EXAMPLES.items():
            out = os.path.join(self.tmp, "bundle-" + name)
            r = subprocess.run([STUDIO_FX, "build", os.path.join(ROOT, "delivery/examples", name, f"{name}.fx.json"),
                                "--out", out], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout[-2000:] + r.stderr[-2000:])
            code, rep = run_cli("check", out, "--no-listener", "--duration-seconds", "8")
            self.assertEqual(code, 0, rep.get("errors"))
            self.assertEqual(rep["summary"]["mixed"], n)
            self.assertEqual({e["selected"]["file"]["origin"] for e in rep["events"]}, {builtin.ORIGIN})
            self.assertEqual([r["origin"] for r in rep["resources"]], ["pack", builtin.ORIGIN])


if __name__ == "__main__":
    unittest.main()
