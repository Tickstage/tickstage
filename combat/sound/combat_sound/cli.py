"""studio-combat-sound 命令行。stdout 永远只输出一份 JSON；退出码 0 成功，1 输入/核对失败，2 用法错误。"""

import argparse
import hashlib
import json
import os
import sys
import traceback

from . import mapping, synth
from .errors import Diag, Fail
from .inputs import Inputs, display_path, load_json


def emit(obj, code):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False, indent=1) + "\n")
    sys.stdout.flush()
    return code


def load_map(path):
    doc, raw = load_json(path, "map")
    smap, diags = mapping.validate(doc, "map", set(synth.INSTRUMENTS), set(synth.SUSTAINS))
    if smap is None:
        raise Fail(diags)
    return smap, hashlib.sha256(raw).hexdigest()


class Parser(argparse.ArgumentParser):
    def error(self, message):
        sys.exit(emit({"ok": False, "errors": [{"severity": "error", "code": "usage", "pointer": "", "message": message}]}, 2))


def main(argv=None):
    ap = Parser(prog="studio-combat-sound", description="战斗回放 + 导演成片 → 有声 MP4（原创合成音色，studio-audio 混音）")
    sp = ap.add_subparsers(dest="cmd", required=True, parser_class=Parser)

    def common(p):
        p.add_argument("--replay", required=True, help="studio.replay v1（导演报告 inputs.replay.sha256 必须与之相同）")
        p.add_argument("--report", required=True, help="studio-director 的 <id>.report.json")
        p.add_argument("--video", help="导演成片 MP4（默认取报告旁的 video.path）")
        p.add_argument("--map", required=True, help="声音映射 studio.combat.sound.map v1")
        p.add_argument("--listener", choices=["auto", "trajectory", "centered", "static"], default="auto",
                       help="auto：报告带逐帧听者轨迹就按真实运镜空间化，旧报告 fixed 机位用静态听者，否则居中；"
                            "trajectory：要求轨迹，否则失败；centered：显式居中；static：要求静态机位，否则失败")
        p.add_argument("--require-video-hash", action="store_true",
                       help="强校验：导演报告必须记录 video.sha256 且与视频一致；旧报告直接失败（默认对旧报告弱校验并警告）")

    pr = sp.add_parser("render", help="出有声 MP4 + WAV + 报告")
    common(pr)
    pr.add_argument("--out", required=True)
    pr.add_argument("--name", help="输出前缀（默认导演报告的 name）")
    pr.add_argument("--replace", action="store_true")
    pc = sp.add_parser("check", help="只做校验、对应性检查和声音计划，不写文件")
    common(pc)
    pc.add_argument("--full", action="store_true", help="附上逐事件、逐 cue 的计划")
    pp = sp.add_parser("palette", help="试听：把映射里的全部预设和持续音样例渲染成 WAV + 串烧 + 指标")
    pp.add_argument("--map", required=True)
    pp.add_argument("--out", required=True)
    pp.add_argument("--replace", action="store_true")
    a = ap.parse_args(argv)
    try:
        if a.cmd == "palette":
            from .palette import build
            smap, _ = load_map(a.map)
            return emit(build(smap, a.out, a.replace), 0)
        smap, smap_sha = load_map(a.map)
        inp = Inputs(a.replay, a.report, a.video, require_video_hash=a.require_video_hash)
        from . import render
        listener = render.choose_listener(inp.report, None if a.listener == "auto" else a.listener, inp.track)
        if a.cmd == "check":
            plan, secs = render.plan_only(inp, smap, listener)
            tail_diags, tail_rows = render.key_tail_check(plan, inp, smap)
            warns = [d.json() for d in inp.warnings + tail_diags]
            out = {"ok": True, "correspondence": inp.correspondence, "listener": listener,
                   "mapping": {"coverage": plan["coverage"], "unknown": plan["unknown"]},
                   "plan": render.summarize_plan(plan, inp), "spatial": plan.get("spatial"),
                   "keyTail": tail_rows, "keyTailNote": "check 不混音：关键音长度按合成结果估计（最长变体 ÷ 音高），render 以 studio-audio 实际长度为准",
                   "warnings": warns, "hints": [w["message"] for w in warns], "planSeconds": round(secs, 3)}
            if a.full:
                out["events"] = [render._event_row(r, plan) for r in sorted(plan["records"].values(), key=lambda r: r["index"])]
                out["cues"] = [render._cue_row(c, {}) for c in plan["cues"]]
                out["sustainInstances"] = [render._sus_row(s, {}) for s in plan["sustains"]]
            return emit(out, 0)
        name = a.name or inp.report.get("name") or "combat"
        diag = render.render(inp, smap, a.map, smap_sha, listener, a.out, name, a.replace)
        brief = {k: diag[k] for k in ("ok", "listener", "spatial", "keyTail", "plan", "mixReport", "measure", "perf", "hints", "errors", "warnings")}
        brief["videoStrength"] = diag["correspondence"]["video"]["strength"]
        brief["mapping"] = {"unknownEvents": diag["mapping"]["unknownEvents"], "unknown": diag["mapping"]["unknown"][:10]}
        brief["outputs"] = {k: (os.path.join(display_path(a.out), v["file"]) if isinstance(v, dict) else os.path.join(display_path(a.out), v))
                            for k, v in diag["outputs"].items()}
        brief["report"] = os.path.join(display_path(a.out), f"{name}.combat-sound.json")
        return emit(brief, 0 if diag["ok"] else 1)
    except Fail as f:
        return emit({"ok": False, "errors": [d.json() for d in f.diags if d.severity == "error"],
                     "warnings": [d.json() for d in f.diags if d.severity != "error"]}, 1)
    except Exception as e:  # 畸形输入引起的意外异常也以 JSON 报出
        return emit({"ok": False, "errors": [{"severity": "error", "code": "internal_error", "pointer": "",
                                              "message": f"{type(e).__name__}: {e}", "trace": traceback.format_exc()[-1500:]}]}, 1)
