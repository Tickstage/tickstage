"""命令行：events / check / mix / synth-demo。stdout 只输出 JSON；退出码 0 成功、1 输入或核对失败、2 用法错误。"""

import argparse
import json
import os
import sys

from . import VERSION, inputs, mix


def vec3(s):
    try:
        v = [float(x) for x in s.split(",")]
    except ValueError:
        raise argparse.ArgumentTypeError(f"需要 x,y,z，收到 `{s}`")
    if len(v) != 3:
        raise argparse.ArgumentTypeError(f"需要 x,y,z，收到 `{s}`")
    return v


def anchor_arg(s):
    try:
        v = [float(x) for x in s.split(",")]
    except ValueError:
        v = []
    if len(v) not in (3, 4):
        raise argparse.ArgumentTypeError(f"--anchor 写成 x,y,z 或 x,y,z,yaw，收到 `{s}`")
    return inputs.Anchor(*v)


def volumes_arg(s):
    out = {}
    for part in s.split(","):
        k, _, v = part.partition("=")
        if k not in inputs.CATEGORIES:
            raise argparse.ArgumentTypeError(f"未知分类 `{k}`")
        out[k] = float(v)
    return out


def add_input_args(p):
    p.add_argument("input", help="fxp.json / 交付目录或 manifest.json / studio-choreo events 输出 / studio-audio-cues")
    p.add_argument("--format", choices=["auto", "fxp", "choreo", "cues", "bundle"], default="auto")
    p.add_argument("--effect", help="交付目录含多个效果时选 id")
    p.add_argument("--anchor", type=anchor_arg, default=inputs.Anchor(), help="锚点 x,y,z[,yaw]（fxp 锚点 / 编舞层 offset），默认原点")
    p.add_argument("--default-namespace", default="minecraft", help="无命名空间的声音 id 用此命名空间（默认 minecraft，同原版）")
    p.add_argument("--category", default="player", choices=inputs.CATEGORIES, help="编舞事件没有分类，用此分类（默认 player）")
    p.add_argument("--viewer", help="编舞观察者 hero:first / hero:third / spectator，按 views 过滤")


def build_parser():
    ap = argparse.ArgumentParser(prog="studio-audio", description="离线音效混音与验收（不启动客户端、不重渲染画面）")
    ap.add_argument("--version", action="version", version=f"studio-audio {VERSION}")
    sp = ap.add_subparsers(dest="cmd", required=True)

    pe = sp.add_parser("events", help="把输入归一成中立事件清单 studio-audio-cues")
    add_input_args(pe)
    pe.add_argument("--out", help="写到文件（默认 stdout）")

    for name, helptext in (("mix", "混音并输出 WAV / 有声 MP4 / 报告"), ("check", "只做解析、选音、解码与时间核对，不写文件")):
        p = sp.add_parser(name, help=helptext)
        add_input_args(p)
        p.add_argument("--video", help="已渲染的 MP4（视频流原样复制）")
        p.add_argument("--duration-seconds", type=float, help="没有视频时的输出时长（默认取最后一个声音结束）")
        p.add_argument("--start-tick", type=float, default=0.0, help="视频第 0 秒对应的 tick（默认 0）")
        p.add_argument("--pack", action="append", default=[], help="资源包目录或 zip，可多次；后给的优先级高")
        p.add_argument("--assets-root", default=os.environ.get("STUDIO_AUDIO_ASSETS_ROOT"),
                       help="原版 assets 目录（含 indexes/ 与 objects/），只读；也可用环境变量 STUDIO_AUDIO_ASSETS_ROOT")
        p.add_argument("--asset-index", default=os.environ.get("STUDIO_AUDIO_ASSET_INDEX"),
                       help="资产索引 id（indexes/<id>.json）或文件路径；也可用 STUDIO_AUDIO_ASSET_INDEX")
        g = p.add_argument_group("听者")
        g.add_argument("--camera-from", help="从 scene.json（camera/keyframes）或预览 report.json（render.camera）取听者")
        g.add_argument("--listener-eye", type=vec3)
        g.add_argument("--listener-target", type=vec3)
        g.add_argument("--no-listener", action="store_true", help="明确不做空间化：全部居中、不衰减")
        p.add_argument("--seed", type=int, default=0, help="选音种子（事件里写了 seed 时用事件的）")
        p.add_argument("--sample-rate", type=int, default=48000)
        p.add_argument("--ceiling-db", type=float, default=-1.0, help="限幅上限 dBFS（默认 -1）")
        p.add_argument("--volume", type=volumes_arg, default={}, help="分类音量，如 master=1,player=0.8")
        p.add_argument("--server-range", choices=["auto", "off"], default="auto", help="fxp 事件按 Paper 下发半径判断是否听得到")
        p.add_argument("--allow-missing", action="store_true", help="缺资源降为警告（事件或条目照原版丢弃，并在报告中列出）")
        p.add_argument("--allow-outside", action="store_true", help="完全落在视频外的事件降为警告")
        p.add_argument("--allow-silent", action="store_true", help="允许没有任何可听事件的静音成品（默认报 nothing_audible）")
        p.add_argument("--no-builtin-synth", action="store_true",
                       help="关闭内置合成试听回退（tickstage 对登记了需本机原版的便携包自动使用；默认开启）")
        if name == "mix":
            p.add_argument("--out", required=True, help="输出目录")
            p.add_argument("--name", default="mix", help="输出文件名前缀（<name>.wav/.mp4/.report.json）")
            p.add_argument("--existing-audio", choices=["error", "replace"], default="error")
            p.add_argument("--bitrate", default="192k")
            p.add_argument("--replace", action="store_true", help="覆盖已存在的输出")
            p.add_argument("--max-lag-ms", type=float, default=0.5)
            p.add_argument("--min-snr-db", type=float, default=10.0)

    ps = sp.add_parser("synth-demo", help="生成原创示范音效资源包（程序合成，确定性）")
    ps.add_argument("--out", required=True, help="资源包目录")
    ps.add_argument("--namespace", default="studiodemo")
    ps.add_argument("--replace", action="store_true")
    return ap


def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False, indent=2) + "\n")


def main(argv=None):
    try:
        return _main(argv)
    except SystemExit:
        raise
    except Exception as e:  # noqa: BLE001  畸形输入不得以 traceback 结束，stdout 仍给 JSON
        emit({"ok": False, "errors": [{"severity": "error", "code": "internal_error", "pointer": "",
                                       "message": f"{type(e).__name__}: {e}"}], "warnings": []})
        return 1


def _main(argv=None):
    ap = build_parser()
    a = ap.parse_args(argv)
    try:
        viewer = inputs.parse_viewer(getattr(a, "viewer", None))
    except inputs.InputError as e:
        ap.error(str(e))

    if a.cmd == "events":
        try:
            cues, diags, _ = inputs.load(a.input, a.format, anchor=a.anchor, default_ns=a.default_namespace,
                                         category=a.category, viewer=viewer, effect=a.effect)
        except (inputs.InputError, FileNotFoundError) as e:
            emit({"ok": False, "errors": [{"severity": "error", "code": getattr(e, "code", "input_not_found"), "pointer": "", "message": str(e)}], "warnings": []})
            return 1
        errors = [d for d in diags if d["severity"] == "error"]
        cues["diagnostics"] = diags
        if a.out:
            with open(a.out, "w", encoding="utf-8") as f:
                json.dump(cues, f, ensure_ascii=False, indent=2)
                f.write("\n")
            emit({"ok": not errors, "out": a.out, "events": len(cues["events"]), "errors": errors,
                  "warnings": [d for d in diags if d["severity"] != "error"]})
        else:
            emit(cues)
        return 1 if errors else 0

    if a.cmd == "synth-demo":
        from . import synth
        try:
            res = synth.build_pack(a.out, a.namespace, replace=a.replace)
        except FileExistsError as e:
            emit({"ok": False, "errors": [{"severity": "error", "code": "output_exists", "pointer": "", "message": str(e)}], "warnings": []})
            return 1
        emit({"ok": True, **res})
        return 0

    listener = None
    if a.camera_from and (a.listener_eye or a.listener_target or a.no_listener) or (a.no_listener and (a.listener_eye or a.listener_target)):
        ap.error("--camera-from、--listener-eye/--listener-target、--no-listener 只能选一种")
    if (a.listener_eye is None) != (a.listener_target is None):
        ap.error("--listener-eye 与 --listener-target 必须同时给出")
    try:
        if a.camera_from:
            listener = mix.Listener.from_file(a.camera_from)
        elif a.listener_eye:
            listener = mix.Listener.static(a.listener_eye, a.listener_target)
    except (inputs.InputError, FileNotFoundError, ValueError) as e:
        emit({"ok": False, "errors": [{"severity": "error", "code": getattr(e, "code", "bad_camera"), "pointer": "", "message": str(e)}], "warnings": []})
        return 1
    if a.no_listener:
        listener = None
    o = mix.Options(
        input=a.input, format=a.format, effect=a.effect, anchor=a.anchor, default_ns=a.default_namespace,
        category=a.category, viewer=viewer, packs=a.pack, assets_root=a.assets_root, asset_index=a.asset_index,
        listener=listener, video=a.video, duration_seconds=a.duration_seconds, start_tick=a.start_tick, seed=a.seed,
        rate=a.sample_rate, ceiling_db=a.ceiling_db, volumes=a.volume, allow_missing=a.allow_missing,
        allow_outside=a.allow_outside, server_range=a.server_range, dry_run=(a.cmd == "check"),
        out_dir=getattr(a, "out", None), name=getattr(a, "name", "mix"), existing_audio=getattr(a, "existing_audio", "error"),
        bitrate=getattr(a, "bitrate", "192k"), replace=getattr(a, "replace", False),
        max_lag_ms=getattr(a, "max_lag_ms", 0.5), min_snr_db=getattr(a, "min_snr_db", 10.0),
        no_listener=a.no_listener, allow_silent=a.allow_silent, builtin_synth=not a.no_builtin_synth,
    )
    report, code = mix.run(o)
    emit(report)
    return code
