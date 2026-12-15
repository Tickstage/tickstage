"""把 out/combat-sound-qa/ 下各成片的 *.combat-sound.json 汇总成 Markdown 表（stdout）。"""

import glob
import json
import os
import sys

q = sys.argv[1]
rows = []
for p in sorted(glob.glob(os.path.join(q, "*", "*.combat-sound.json"))):
    if os.path.basename(os.path.dirname(p)) == "repeat":
        continue
    with open(p, encoding="utf-8") as f:
        d = json.load(f)
    m, pl, mx = d["measure"], d["plan"], d["mixReport"]
    rows.append({
        "case": os.path.relpath(p, q).replace(".combat-sound.json", ""),
        "ok": d["ok"],
        "replay": f"{d['inputs']['replay']['id']} seed {d['inputs']['replay']['seed']} ({d['inputs']['replay']['reason']})",
        "seconds": d["timeline"]["seconds"],
        "slow": len(d["timeline"]["slowSegments"]),
        "rule": d["correspondence"]["timeMap"].get("rule"),
        "listener": d["listener"]["mode"],
        "events": pl["eventsInRange"], "accounted": pl["accounted"], "unknown": d["mapping"]["unknownEvents"],
        "cues": pl["oneshotCues"], "sus": pl["sustains"]["instances"], "midway": pl["sustains"]["enteredMidway"],
        "ends": ",".join(f"{k}:{v}" for k, v in sorted(pl["sustains"]["endedBy"].items())),
        "merged": pl["stats"]["merged"], "dropped": pl["stats"]["budgetDropped"] + pl["stats"]["cooldown"],
        "mixed": f"{mx['summary']['mixed'] + mx['summary']['truncated']}/{mx['summary']['input']}",
        "verify": all(mx["verify"].values()),
        "err": m["timing"]["maxAbsErrorSamples"],
        "onset": f"{m['timing']['measuredOnset']['medianMs']} / {m['timing']['measuredOnset']['p95Ms']} (n={m['timing']['measuredOnset']['checked']})",
        "peak": m["loudness"]["peakDbfs"], "rms": m["loudness"]["rmsDbfs"], "lim": mx["limiter"]["maxReductionDb"],
        "bright": m["loudness"]["brightnessHz"], "dens": f"{m['density']['cuesPerSecondMean']} / {m['density']['cuesPerSecondMax']}",
        "time": f"{d['perf']['totalSeconds']} s ({d['perf']['realtimeFactor']}×)",
    })

print("# studio-combat-sound QA 汇总\n")
print("由 `examples/director/sound/run-qa.sh` 生成。逐项细节见各目录的 `<name>.combat-sound.json`。\n")
print("| 成片 | ok | 回放 | 时长 s | 慢放段 | TimeMap 规则 | 听者 | 区间事件 | 全部有归宿 | 未知映射 | 一次性 cue | 持续音 | 中段进入 | 持续音结束方式 | 合并 | 冷却/预算丢弃 | studio-audio 混入 | 核对全过 | 落点误差(采样) | 实测起音 中位/p95 ms | 峰值 dBFS | RMS dBFS | 限幅 dB | 亮度 Hz | cue/s 均/峰 | 耗时 |")
print("|" + "---|" * 26)
for r in rows:
    print("| " + " | ".join(str(r[k]) for k in ("case", "ok", "replay", "seconds", "slow", "rule", "listener", "events", "accounted", "unknown",
                                                  "cues", "sus", "midway", "ends", "merged", "dropped", "mixed", "verify", "err", "onset",
                                                  "peak", "rms", "lim", "bright", "dens", "time")) + " |")
rep = os.path.join(q, "logs", "repeat.json")
if os.path.isfile(rep):
    with open(rep, encoding="utf-8") as f:
        r = json.load(f)
    print(f"\n可复现（duel 重出一遍）：{'逐字节一致' if r['ok'] else '不一致'}（" + "，".join(f"{k} {'=' if v['identical'] else '≠'}" for k, v in r.items() if isinstance(v, dict)) + "）")
neg = os.path.join(q, "logs", "negative.mismatch.json")
if os.path.isfile(neg):
    with open(neg, encoding="utf-8") as f:
        n = json.load(f)
    print(f"\n反例（wipe 回放 + party 报告）：ok={n['ok']}，错误码 {sorted({e['code'] for e in n['errors']})}")
