#!/usr/bin/env python3
"""跨脚本集成的离线测试：target-preview.sh / particle-validation.sh 的 bash 3.2 兼容与防覆盖，
multi-real.py 的旧口径参照选择（标准库；不联网、不启动游戏、不读写任何已有 out/ 目录）。

  COMPARE_REAL_TEST_DIR=<新建的空目录> python3 -I -B delivery/scripts/tests/test_frame_integration.py [-v]

所有临时目录建在 COMPARE_REAL_TEST_DIR 下，测试不清理。未设置时只跑不写文件的静态检查。
脚本一律用 macOS 自带的 /bin/bash（3.2）、LANG=C.UTF-8 运行，复现 “MODE�: unbound variable” 这类问题。
"""
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent
_spec = importlib.util.spec_from_file_location("multi_real", SCRIPTS / "multi-real.py")
MR = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(MR)

BASE = os.environ.get("COMPARE_REAL_TEST_DIR")
BASH = "/bin/bash"
SHELL_SCRIPTS = ("target-preview.sh", "particle-validation.sh")
# $NAME 后紧跟非 ASCII 字节：bash 3.2 在 C.UTF-8 等不被识别的 locale 下会把该字节并入变量名
UNBRACED = re.compile(rb"\$[A-Za-z_][A-Za-z0-9_]*[\x80-\xff]")


def sh(script, env, *args):
    e = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": os.environ.get("HOME", "/"), "LANG": "C.UTF-8", **env}
    return subprocess.run([BASH, str(SCRIPTS / script), *args], capture_output=True, env=e)


class StaticShell(unittest.TestCase):
    def test_no_unbraced_var_before_multibyte(self):
        for name in SHELL_SCRIPTS:
            for n, line in enumerate((SCRIPTS / name).read_bytes().splitlines(), 1):
                if line.lstrip().startswith(b"#"):
                    continue
                self.assertIsNone(UNBRACED.search(line), f"{name}:{n}: {line.decode(errors='replace')}")

    def test_bash32_syntax(self):
        for name in SHELL_SCRIPTS:
            r = subprocess.run([BASH, "-n", str(SCRIPTS / name)], capture_output=True)
            self.assertEqual(r.returncode, 0, r.stderr.decode(errors="replace"))


def mkdir(prefix):
    Path(BASE).mkdir(parents=True, exist_ok=True)
    return Path(tempfile.mkdtemp(prefix=prefix, dir=BASE))


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class TargetPreviewShell(unittest.TestCase):
    """复用模式 + 空实拍根：跳过全部对照，只验证入口在 bash 3.2 / C.UTF-8 下能走完，以及不覆盖已有汇总。"""

    def run_tp(self, out, **extra):
        root = out.parent
        (root / "acc").mkdir(exist_ok=True)
        (root / "reuse").mkdir(exist_ok=True)
        return sh("target-preview.sh", {"STUDIO_FX_REUSE": str(root / "reuse"), "STUDIO_FX_OUT": str(out),
                                        "STUDIO_FX_ACCEPTANCE": str(root / "acc"), **extra})

    def test_runs_under_bash32_c_utf8(self):
        out = mkdir("tp-") / "out"
        r = self.run_tp(out)
        self.assertEqual(r.returncode, 0, r.stderr.decode(errors="replace"))
        text = r.stdout.decode()
        self.assertIn(f"模式：reuse；取帧：nearest（半帧 later）；预览：{out.parent / 'reuse'}；输出：{out}", text)
        self.assertIn("跳过 rune_crystal（找不到实拍", text)
        self.assertTrue((out / "summary.json").exists() and (out / "summary-legacy.json").exists())
        # 已有汇总：拒绝覆盖（退出 2），STUDIO_FX_OVERWRITE=1 才覆盖
        before = (out / "summary.json").stat().st_mtime_ns
        r2 = self.run_tp(out)
        self.assertEqual(r2.returncode, 2, r2.stderr.decode(errors="replace"))
        self.assertIn("历史结果不覆盖", r2.stderr.decode())
        self.assertEqual((out / "summary.json").stat().st_mtime_ns, before)
        self.assertEqual(self.run_tp(out, STUDIO_FX_OVERWRITE="1").returncode, 0)

    def test_reuse_requires_distinct_out(self):
        root = mkdir("tp-same-")
        (root / "reuse").mkdir()
        r = sh("target-preview.sh", {"STUDIO_FX_REUSE": str(root / "reuse"), "STUDIO_FX_OUT": str(root / "reuse")})
        self.assertEqual(r.returncode, 2)


def write_json(p, doc):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(doc))
    return p


def cal_dir(layout):
    """假校准目录。old：compare/ 无 frameRule + summary.json；new：compare/ 为 nearest、compare-legacy/ 为 legacy；
    nearest-only：只有新口径主结果。"""
    root = mkdir(f"cal-{layout}-")
    nearest = {"frameRule": {"name": "nearest", "halfFrame": "later"}, "after": "/x/after", "seeds": []}
    legacy = {"frameRule": {"name": "legacy", "halfFrame": None}, "after": "/x/after", "seeds": []}
    old = {"after": "out/target-calibration/lantern-noon/after/frost_lantern", "seeds": ["out/target-calibration/lantern-noon/seed1/frost_lantern"]}
    for g in ("rune_crystal", "lantern-noon"):
        if layout == "old":
            write_json(root / g / "compare" / "compare.json", old)
        else:
            write_json(root / g / "compare" / "compare.json", nearest)
            if layout == "new":
                write_json(root / g / "compare-legacy" / "compare.json", legacy)
    write_json(root / "rune_crystal" / "compare-offset-0.1335" / "compare.json", legacy if layout != "old" else old)
    if layout == "old":
        write_json(root / "summary.json", {"checks": []})
    else:
        write_json(root / "summary.json", {"frameRule": {"name": "nearest", "halfFrame": "later"}, "checks": []})
        if layout == "new":
            write_json(root / "summary-legacy.json", {"frameRule": {"name": "legacy", "halfFrame": None}, "checks": []})
    return root


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class LegacyReferences(unittest.TestCase):
    def test_new_layout_uses_legacy_files(self):
        root = cal_dir("new")
        refs = MR.legacy_references(root)
        self.assertEqual(refs["lantern-noon"], str(root / "lantern-noon" / "compare-legacy" / "compare.json"))
        self.assertEqual(refs["rune_crystal"], str(root / "rune_crystal" / "compare-legacy" / "compare.json"))
        self.assertEqual(refs["summary"], str(root / "summary-legacy.json"))

    def test_old_layout_compatible(self):
        root = cal_dir("old")
        refs = MR.legacy_references(root)
        self.assertEqual(refs["lantern-noon"], str(root / "lantern-noon" / "compare" / "compare.json"))
        self.assertEqual(refs["summary"], str(root / "summary.json"))
        # 相对路径（calibration-02 cmp*/ 的写法）按 studio 根解析
        p = MR.reference_previews(json.loads(Path(refs["lantern-noon"]).read_text()))
        self.assertEqual(p["after"], str(MR.STUDIO / "out/target-calibration/lantern-noon/after/frost_lantern"))

    def test_nearest_only_refused(self):
        with self.assertRaises(SystemExit) as cm:
            MR.legacy_references(cal_dir("nearest-only"))
        self.assertIn("compare-legacy", str(cm.exception.code))

    def test_require_legacy(self):
        MR.require_legacy({"rows": []}, "old.json")
        MR.require_legacy({"frameRule": {"name": "legacy"}}, "legacy.json")
        with self.assertRaises(SystemExit):
            MR.require_legacy({"frameRule": {"name": "nearest"}}, "new.json")


@unittest.skipUnless(BASE, "需要 COMPARE_REAL_TEST_DIR")
class ParticleValidationShell(unittest.TestCase):
    """只走到写 manifest 之前的分支：不读实拍、不渲染。"""

    def fake_renders(self, root, seeds=2):
        r = root / "renders"
        for s in range(seeds):
            write_json(r / "lantern-noon" / f"seed{s}" / "frost_lantern" / "report.json", {})
        write_json(r / "crystal-third" / "rune_crystal" / "report.json", {})
        for s in range(1, 8):
            write_json(r / "crystal-seed" / f"seed{s}" / "rune_crystal" / "report.json", {})
        (r / "binary.sha256").write_text("ab" * 32 + "  /x/studio-fx-preview\n")
        return r

    def test_refuses_existing_result_dir(self):
        root = mkdir("pv-exist-")
        (root / "baseline").mkdir()
        (root / "baseline" / "pool.json").write_text("{}")
        r = sh("particle-validation.sh", {"PV_OUT": str(root), "PV_CAL": str(cal_dir("new"))})
        self.assertEqual(r.returncode, 2, r.stderr.decode(errors="replace"))
        self.assertIn("历史结果不覆盖", r.stderr.decode())

    def test_renders_reuse_lists_missing(self):
        root = mkdir("pv-miss-")
        (root / "renders").mkdir()
        r = sh("particle-validation.sh", {"PV_OUT": str(root / "out"), "PV_CAL": str(cal_dir("new")),
                                          "PV_RENDERS": str(root / "renders"), "PV_SEEDS": "2"})
        self.assertEqual(r.returncode, 2, r.stderr.decode(errors="replace"))
        self.assertIn("binary.sha256", r.stderr.decode())
        self.assertFalse(any((root / "renders").iterdir()), "复用的渲染目录被写入")

    def test_nearest_only_calibration_refused(self):
        root = mkdir("pv-near-")
        renders = self.fake_renders(root)
        listing = sorted(str(p) for p in renders.rglob("*"))
        r = sh("particle-validation.sh", {"PV_OUT": str(root / "out"), "PV_CAL": str(cal_dir("nearest-only")),
                                          "PV_RENDERS": str(renders), "PV_SEEDS": "2"})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("compare-legacy", r.stderr.decode())
        self.assertFalse((root / "out" / "baseline" / "lantern-noon.manifest.json").exists())
        self.assertEqual(sorted(str(p) for p in renders.rglob("*")), listing, "复用的渲染目录被改动")


if __name__ == "__main__":
    if not BASE:
        print("只跑静态检查：未设置 COMPARE_REAL_TEST_DIR（不写系统临时目录）", file=sys.stderr)
    unittest.main()
