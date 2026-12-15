#!/usr/bin/env python3
"""One-shot final acceptance. Every other command works with files only."""
from __future__ import annotations

import argparse
import json
import signal
import sys
import uuid
from pathlib import Path


def parser():
    commands = argparse.ArgumentParser(description="独立最终验收工具。普通创作和预览无需此工具。")
    verbs = commands.add_subparsers(dest="operation", required=True)
    inspect = verbs.add_parser("check", help="离线检查正式交付包和离线机位")
    verify = verbs.add_parser("verify", help="离线校验已有实机证据的文件身份与完整性")
    compare = verbs.add_parser("compare", help="离线生成同机位、同阶段的左右并排图")
    capture = verbs.add_parser("capture", allow_abbrev=False, help="仅在明确发起最终实机验收时使用")
    capture.add_argument("--final-acceptance", action="store_true", required=True,
                         help="本次明确允许启动独立 MC Pilot 客户端和本地 Paper")
    for sub in (inspect, capture, compare):
        sub.add_argument("--offline", type=Path, required=True, help="离线特效子目录，含 report.json 和 layers.json")
    for sub in (inspect, capture, verify):
        sub.add_argument("--bundle", type=Path, required=sub != verify, help="正式交付包目录")
    for sub in (compare, verify):
        sub.add_argument("--evidence", type=Path, required=True, help="已有完整采集目录")
    for sub in (compare, capture):
        sub.add_argument("--out", type=Path, required=True, help="全新输出目录")
    capture.add_argument("--plugin", type=Path, required=True, help="本地正式 StudioFxPlayer JAR")
    capture.add_argument("--paper-runtime", type=Path, required=True, help="已有同版 Paper 运行时和 EULA 文件")
    capture.add_argument("--client-cache", type=Path, required=True, help="本机自备 MC Pilot cache 目录")
    return commands


def error_message(error):
    if isinstance(error, KeyboardInterrupt):
        return "已取消"
    if isinstance(error, OSError):
        return f"{type(error).__name__} ({error.errno})"
    if isinstance(error, (RuntimeError, ValueError, KeyError)):
        return str(error)
    return type(error).__name__


def inputs(args):
    from evidence import bundle_files, match_bundle, profile
    view = profile(args.offline)
    identity, archive, playback = bundle_files(args.bundle, view["effect"])
    match_bundle(identity, view)
    return view, identity, archive, playback


def final_acceptance(args):
    if not args.final_acceptance:
        raise ValueError("未明确发起最终实机验收")
    from evidence import BACKEND, compare, write
    from runtime import Acceptance, bind_inputs

    out = args.out
    out.mkdir(parents=True, exist_ok=False)
    doc = {"schemaVersion": 1, "backend": BACKEND, "state": "preparing", "ok": False,
           "frames": [], "runId": uuid.uuid4().hex, "visualReview": "pending"}
    write(out / "status.json", doc)

    def cancel(*_):
        raise KeyboardInterrupt

    prior = signal.signal(signal.SIGTERM, cancel)
    try:
        view, bundle, archive, playback = inputs(args)
        doc.update(profile=view, bundle=bundle, runtime=bind_inputs(args))
        (out / "frames").mkdir()
        session = Acceptance(args, doc)
        doc["project"] = session.work.name
        write(out / "status.json", doc)
        session.prepare(archive, playback)
        doc["state"] = "starting"
        write(out / "status.json", doc)
        try:
            session.collect()
        except Exception:
            session.diagnostics()
            raise
        finally:
            # A second cancellation during shutdown must not skip the other instance.
            old_int = signal.signal(signal.SIGINT, signal.SIG_IGN)
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            try:
                session.stop()
            finally:
                signal.signal(signal.SIGINT, old_int)
                signal.signal(signal.SIGTERM, cancel)
        doc.update(state="complete", ok=True, review="review/review.json")
        compare(out, args.offline, out / "review", pending=doc)
    except (Exception, KeyboardInterrupt) as error:
        doc.pop("review", None)
        doc.update(state="failed", ok=False, error=error_message(error))
    finally:
        signal.signal(signal.SIGTERM, prior)
    write(out / "report.json", doc)
    write(out / "status.json", doc)
    return doc


def main(argv=None):
    args = parser().parse_args(argv)
    try:
        if args.operation == "capture":
            result = final_acceptance(args)
        elif args.operation == "check":
            view, bundle, _, _ = inputs(args)
            result = {"ok": True, "operation": "check", "gameStarted": False, "profile": view, "bundle": bundle}
        elif args.operation == "verify":
            from evidence import verify
            doc = verify(args.evidence, args.bundle)
            result = {"ok": True, "operation": "verify", "gameStarted": False, "runId": doc["runId"],
                      "verifiedFiles": len(doc["frames"]), "visualReview": "pending"}
        else:
            from evidence import compare
            result = compare(args.evidence, args.offline, args.out)
    except (Exception, KeyboardInterrupt) as error:
        result = {"operation": args.operation, "ok": False, "error": error_message(error)}
    print(json.dumps(result, ensure_ascii=False, allow_nan=False))
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
