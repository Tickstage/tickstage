"""Verify the actual Ember data boundary, including two independent negative controls."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import time
import zlib

repo = Path.cwd()
work = Path(os.environ["ACCEPT_WORK"]).resolve()
result = Path(os.environ["ACCEPT_RESULT"])
steps, evidence = [], {}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def read(path):
    return json.loads(path.read_text())


def run(label, *args, negative=False, cwd=repo, env=None, timeout=150):
    log = work / f"{len(steps):02d}-{label}.log"
    started = time.monotonic()
    proc = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, cwd=cwd, env=env)
    log.write_bytes(proc.stdout + proc.stderr)
    ok = proc.returncode > 0 if negative else proc.returncode == 0
    steps.append(dict(name=label, status="pass" if ok else "fail", log=os.path.relpath(log, repo),
                      seconds=round(time.monotonic() - started, 2)))
    require(ok, f"{label} 退出码 {proc.returncode}，见 {log.name}")
    return proc.stdout.decode()


def executable(key):
    path = Path(os.getenv(key, ""))
    require(path.is_file() and os.access(path, os.X_OK), f"缺少可执行的 {key}")
    return path.resolve()


def png(pixel, size=256):
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\0" + bytes(pixel) * size) * size)) + chunk(b"IEND", b""))


def fixture(root):
    src = repo / "examples/projects/prism-choir"
    manifest = read(src / "tickstage.project.json")
    boss = manifest["models"]["prism_colossus"]
    boss["director"]["locators"] = {"focus": "hand_r"}
    ward = manifest["fx"]["fx.prism_shatter"]
    # The game-ready probe uses the same asset paths and sidecar as the full example.
    for file in (boss["bbmodel"], ward["bbmodel"], ward["materialTracks"]):
        (root / file).parent.mkdir(exist_ok=True, parents=True)
        shutil.copyfile(src / file, root / file)
    for kind, rgba in (("n", (128, 128, 255, 255)), ("s", (72, 10, 0, 255))):
        (root / f"assets/models/prism_colossus_{kind}.png").write_bytes(png(rgba))
    doc = {k: manifest[k] for k in ("format", "version", "id", "packageVersion", "namespace", "minecraft")}
    doc.update(models={"prism_colossus": boss}, fx={"fx.prism_shatter": ward})
    (root / "tickstage.project.json").write_text(json.dumps(doc))


def files(root):
    return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob("*") if p.is_file()}


def inspect(report, dest):
    tracks = report["inventory"]
    dispositions = report["dispositions"]
    expected = {t["logical"]: t for t in tracks}
    require(tracks and len(expected) == len(tracks) == len(dispositions)
            and {d["logical"] for d in dispositions} == set(expected)
            and all(all(d[k] == v for k, v in expected[d["logical"]].items()) for d in dispositions),
            "模型轨道不完整或来源不一致")
    require(all(d["features"] and d["decision"] != "blocked" for d in dispositions), "有未处理轨道")
    require(all(o["reason"] for o in report["occurrences"] if o["level"] in ("unsupported", "approximate")),
            "缺少降级理由")
    status = report["output"]["compiler"]
    require(status["ran"] and status["verified"], "未调用 Ember 编译器和校验器")
    evidence.update(report=os.path.relpath(dest / "compile-report.json", repo), compiler=status,
                    tracks=len(tracks), approved=report["accepted"])


def inspect_fixture(report, dest):
    conversions = [w for w in report["warnings"] if w["code"] == "ember.locator_bone"]
    used = [w for w in conversions if w["references"]]
    require(len(conversions) == 13 and len(used) == 7, "缺少挂点转换诊断或引用")
    require({a["feature"] for a in report["accepted"]} ==
            {"ember.playback", "ember.action_mode", "ember.event_binding"}, "降级清单不符")
    ward = read(dest / "blueprints/fx.prism_shatter.bbmodel")
    channels = {k["channel"] for a in ward["animations"] for t in a["animators"].values() for k in t["keyframes"]}
    require({"ember_color", "ember_opacity", "ember_uv"} <= channels and not {"color", "opacity", "uv_offset"} & channels,
            "材质通道没有完全转换")
    require(any(t["assetKind"] == "material" for t in report["inventory"]), "缺少材质清单")
    textures = {t["sha256"] for t in read(dest / "bundle/manifest.json")["textures"]}
    for suffix in ("n", "s"):
        path = dest / f"blueprints/prism_colossus_{suffix}.png"
        require(hashlib.sha256(path.read_bytes()).hexdigest() in textures, "编译器没有收录 PBR 贴图")
    evidence.update(locators=len(conversions), referenced=len(used), channels=sorted(channels))


def offline():
    compiler = executable("TICKSTAGE_EMBER_COMPILER")
    validator = executable("TICKSTAGE_EMBER_VALIDATOR")
    run("build", "cargo", "build", "--locked", "--offline", "-p", "tickstage-compiler", timeout=600)
    cli = Path(os.getenv("CARGO_TARGET_DIR", "target")).resolve() / "debug/tickstage-compile"
    flags = []
    custom = os.getenv("ACCEPT_PROJECT")
    project = Path(custom) if custom else work / "fixture"
    if not custom:
        fixture(project)
        blocked = json.loads(run("unapproved", cli, "check", project, "--targets", "ember", negative=True))
        require(blocked["code"] == "capability_blocked" and len(blocked["acceptTemplate"]) == 3,
                "未确认的降级没有阻断")
        flags = ["--accept", "ember:ember.action_mode:approximate:施法使用模型自带时长",
                 "--accept", "ember:ember.playback:omit:只验收护盾资产，调度由宿主负责",
                 "--accept", "ember:ember.event_binding:omit:保留事件数据，不提供音效和粒子资源"]
    response = json.loads(run("export", cli, "compile", project, "--targets", "ember", "--out", work / "dist", *flags))
    dest = work / "dist" / response["projectId"] / "ember"
    require(response["ok"] and json.loads(run("verify-delivery", cli, "verify", dest))["ok"], "Tickstage 校验失败")
    report = read(dest / "compile-report.json")
    inspect(report, dest)
    from A13_material import inspect_materials
    evidence["materialFrames"] = inspect_materials(project, dest, report["output"])
    if not custom:
        require(evidence["materialFrames"] > 0, "未核对任何材质关键帧")
        inspect_fixture(report, dest)
    rebuilt = work / "rebuilt"
    log = run("rebuild", compiler, "--input", dest / "blueprints", "--output", rebuilt, "--plaintext")
    require(not re.search(r"Skipped|警告|\bERROR\b|[1-9]\d* 失败", log, re.I), "Ember 编译出现丢失或错误")
    require(files(rebuilt) == files(dest / "bundle"), "独立重编结果与交付物不同")
    if not custom:
        # Check actual compiler counts, not just the JSON input or successful exit.
        counts = re.search(r"骨骼 (\d+), 方块 \d+, 动画 (\d+), 关键帧 (\d+), 事件帧 (\d+)", log)
        require(counts, "未找到 Ember 编译统计")
        bones = sum(m["bones"] for m in report["output"]["models"].values())
        models = [read(p) for p in (dest / "blueprints").glob("*.bbmodel")]
        animations = [a for m in models for a in m["animations"]]
        keys = [t for a in animations for t in a["animators"].values()]
        totals = (bones, len(animations), *(sum(len(t["keyframes"]) for t in keys if t["type"] == kind)
                                           for kind in ("bone", "effect")))
        require(tuple(map(int, counts.groups())) == totals, "Ember 编译统计与蓝图不符")
        evidence["compiled"] = dict(zip(("bones", "animations", "keyframes", "events"), totals))
    verified = run("verify-ember", validator, "--verify", rebuilt)
    require(not re.search(r"失败|错误|\b(?:ERROR|FAILED)\b", verified, re.I), "Ember 校验报告包含错误")
    bad = work / "invalid"
    bad.mkdir()
    (bad / "broken.bbmodel").write_text("{")
    bad_log = run("reject-model", compiler, "--input", bad, "--output", work / "bad-output", "--plaintext", negative=True)
    require("broken.bbmodel" in bad_log, "编译负例未指向无效模型")
    damaged = next((rebuilt / "models").glob("*.emdl"))
    damaged.write_bytes(damaged.read_bytes()[:-1])
    verify_log = run("reject-truncated", validator, "--verify", rebuilt, negative=True)
    require(damaged.name in verify_log, "校验负例未指向损坏的文件")
    return dest, report["output"]


def main():
    status, reason = "fail", "检查中断"
    try:
        dest, output = offline()
        from A13_live import live
        try:
            evidence["live"] = live(repo, work, dest, output, run, require)
        except Exception as error:
            evidence["live"] = dict(verified=False, reason=str(error))
            raise
        status, reason = "pass", "Ember 编译、复编、校验及两个负例通过"
        reason += "，实机已验证" if evidence["live"]["verified"] else "，实机缺少前提，详见 evidence.live"
    except Exception as error:
        reason = str(error)
        print(reason, file=sys.stderr)
    finally:
        result.write_text(json.dumps(dict(status=status, reason=reason, steps=steps, evidence=evidence),
                                     ensure_ascii=False, indent=2))
    return 0 if status == "pass" else 1


if __name__ == "__main__":
    sys.exit(main())
