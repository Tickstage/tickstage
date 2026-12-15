#!/usr/bin/env python3
"""预览改动前后的多段实拍对照（只读；标准库 + ffmpeg）。诊断用，不参与、不改变 compare-real.py 的判定。

  python3 -I preview-parity.py pool --manifest <lantern-noon.manifest.json> \\
      --set base=<渲染根> --set new=<渲染根> --seeds 0-15 --out <输出目录>

manifest 只取 captures（video、offset）、ticks 与第一个 compare.json 的几何参数（多段间断言一致）；
渲染根下为 seed<N>/<bundle 名>/frames/tick_<T>.png 与 background.png（studio-fx-preview --particle-seed N 的输出）。
同口径：旧口径（legacy）取帧 offset + T/20 + 0.001、背景帧 realBackgroundSeconds、预览 yuv420p 往返、按面积缩放、
差分阈值、ROI、地平线行、灯身框都由 compare-real.py / multi-real.py 的同名函数计算。
每段实拍 × 每个种子求面积与 IoU；面积比为 mean(预览)/mean(实拍)，区间为对数尺度 Welch 95%（multi-real.ratio_ci）。
"""
import argparse
import importlib.util
import json
import statistics
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, HERE / file)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


CR = load("compare_real", "compare-real.py")
MR = load("multi_real", "multi-real.py")
TPS = 20
SEEK_EPS = 0.001
REGIONS = ("below", "belowOutsideBox")


def seeds_arg(s):
    out = []
    for part in s.split(","):
        a, _, b = part.partition("-")
        out.extend(range(int(a), int(b or a) + 1))
    return out


def masks(ds, reg, thr):
    return {rg: frozenset(i for i in reg.idx[rg] if ds[i] > thr) for rg in REGIONS if rg in reg.idx}


def iou(a, b):
    u = len(a | b)
    return len(a & b) / u if u else 1.0


def pool(a):
    man = json.loads(Path(a.manifest).read_text())
    caps = man["captures"]
    geo, _ = MR.load_geometry([c["compare"] for c in caps])
    w, h = geo["size"]
    thr = geo["diffThreshold"]
    xbox = (geo["excludeBox"] or {}).get("pixels")
    reg = MR.Regions(w, h, geo["roi"], geo["horizonRow"], xbox)
    ticks = [int(t) for t in a.ticks.split(",")] if a.ticks else man["ticks"]
    seeds = seeds_arg(a.seeds)
    sets = dict(s.split("=", 1) for s in a.set)
    log = lambda *x: print(*x, file=sys.stderr, flush=True)

    real = {}
    for c in caps:
        log("实拍", c["name"])
        bg = CR.raw(c["video"], w, h, geo["realBackgroundSeconds"])
        for t in ticks:
            px = CR.raw(c["video"], w, h, c["offset"] + t / TPS + SEEK_EPS)
            real[(c["name"], t)] = masks(MR.diff_sum(px, bg), reg, thr)

    prev = {}
    for sname, root in sets.items():
        for sd in seeds:
            d = Path(root) / f"seed{sd}" / a.bundle / "frames"
            log("预览", sname, sd)
            bg = CR.raw(d / "background.png", w, h, yuv=True)
            for t in ticks:
                f = d / f"tick_{t}.png"
                if not f.exists():
                    sys.exit(f"缺少预览帧 {f}")
                prev[(sname, sd, t)] = masks(MR.diff_sum(CR.raw(f, w, h, yuv=True), bg), reg, thr)

    rows = []
    for t in ticks:
        row = {"tick": t, "real": {}, "sets": {}}
        for rg in REGIONS:
            if rg not in reg.idx:
                continue
            rv = [len(real[(c["name"], t)][rg]) for c in caps]
            row["real"][rg] = {"perCapture": dict(zip((c["name"] for c in caps), rv)), **MR.describe(rv)}
        for sname in sets:
            srow = {}
            for rg in row["real"]:
                pv = [len(prev[(sname, sd, t)][rg]) for sd in seeds]
                rv = [len(real[(c["name"], t)][rg]) for c in caps]
                ious = [iou(prev[(sname, sd, t)][rg], real[(c["name"], t)][rg]) for c in caps for sd in seeds]
                srow[rg] = {"preview": MR.describe(pv), "ratio": MR.ratio_ci(pv, rv, 4000, 20261215),
                            "meanIoU": MR.r3(statistics.mean(ious)), "iouPerCapture": {
                                c["name"]: MR.r3(statistics.mean(iou(prev[(sname, sd, t)][rg], real[(c["name"], t)][rg]) for sd in seeds))
                                for c in caps}}
            row["sets"][sname] = srow
        if len(sets) == 2:
            s0, s1 = list(sets)
            row["paired"] = {}
            for rg in row["real"]:
                da = [len(prev[(s1, sd, t)][rg]) - len(prev[(s0, sd, t)][rg]) for sd in seeds]
                di = [statistics.mean(iou(prev[(s1, sd, t)][rg], real[(c["name"], t)][rg]) -
                                      iou(prev[(s0, sd, t)][rg], real[(c["name"], t)][rg]) for c in caps) for sd in seeds]
                same = sum(1 for sd in seeds if prev[(s1, sd, t)][rg] == prev[(s0, sd, t)][rg])
                row["paired"][rg] = {"areaDelta": MR.describe(da), "iouDelta": MR.describe(di), "identicalSeeds": same}
        rows.append(row)

    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    doc = {"manifest": Path(a.manifest).name, "captures": [{"name": c["name"], "offset": c["offset"]} for c in caps],
           "frameRule": "legacy", "diffThreshold": thr, "seeds": seeds, "sets": list(sets), "rows": rows}
    (out / "pool.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1))
    lines = [f"# 多段对照（{len(caps)} 段实拍 × {len(seeds)} 种子，阈值 {thr}，旧口径取帧）", ""]
    for rg in REGIONS:
        if rg not in reg.idx:
            continue
        lines += [f"## {rg}", "", "| tick | 实拍均值 | " + " | ".join(f"{s} 比值 [95%] | {s} IoU" for s in sets) +
                  (" | 新−旧 面积 | 新−旧 IoU | 逐像素相同种子数 |" if len(sets) == 2 else " |"),
                  "|---|---|" + "---|---|" * len(sets) + ("---|---|---|" if len(sets) == 2 else "")]
        for r in rows:
            cells = [str(r["tick"]), str(r["real"][rg]["mean"])]
            for s in sets:
                x = r["sets"][s][rg]
                cells += [f"{x['ratio']['ratio']} {x['ratio']['logWelch95']}", str(x["meanIoU"])]
            if len(sets) == 2:
                p = r["paired"][rg]
                cells += [str(p["areaDelta"]["mean"]), str(p["iouDelta"]["mean"]), f"{p['identicalSeeds']}/{len(seeds)}"]
            lines.append("| " + " | ".join(cells) + " |")
        lines.append("")
    (out / "pool.md").write_text("\n".join(lines))
    print("\n".join(lines))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("pool")
    p.add_argument("--manifest", required=True)
    p.add_argument("--set", action="append", required=True, help="名称=渲染根（可给两次：前者为旧、后者为新）")
    p.add_argument("--seeds", default="0-15")
    p.add_argument("--bundle", default="frost_lantern")
    p.add_argument("--ticks", default="")
    p.add_argument("--out", required=True)
    a = ap.parse_args()
    if a.cmd == "pool":
        pool(a)


if __name__ == "__main__":
    main()
