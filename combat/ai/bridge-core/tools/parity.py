#!/usr/bin/env python3
"""
prism-choir 公平对照矩阵：同种子、同时间上限、同 core 结算下比较全 AI / 小队 AI / Boss AI / core 内置策略，
并逐项消融（宿主投影、召唤物、队伍协调、感知、Boss 时间门槛）。只读 examples/，所有产物写进 --out（必须是新目录）。

用法：
  parity.py --out DIR [--seeds 2001..2200] [--fresh-seeds 7001..7300] [--threads 8]
            [--cp CLASSES | --launcher PATH] [--only main|ablation|all] [--case-seeds 2004] [--no-typical]

--cp 指向已编译的 classes（镜像构建时用，不触发编译）；不给时用 bridge-core/studio-ai 启动器。
输出：matrix.json（每行的完整汇总）、report.md（表格）、checks.json（机制核对）、variants/（消融用的派生配置）、
typical.json（主对照各行典型局的时间线）、typical/（--case-seeds 的完整账本与回放）。
"""
import argparse
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
STUDIO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
RT = os.path.join(STUDIO, "examples", "ai", "runtime")
PARTY = ["warden", "mender", "starcaller", "binder"]
TRACK = "crystal_requiem,refraction_beam,prism_rain"
FULL = "prism-choir.parity.full-ai.runtime.json"
PARTY_AI = "prism-choir.parity.party-ai.runtime.json"
BOSS_AI = "prism-choir.parity.boss-ai.runtime.json"
PRESSURE = "prism-choir.pressure.full-ai.runtime.json"


def j(v):
    return json.dumps(v, ensure_ascii=False, separators=(",", ":"))


def rows():
    """(名称, 配置, --set 列表, 派生编辑, 参照行, 说明)。参照行用于同种子配对比较。"""
    main = [
        ("party-ai", PARTY_AI, [], None, None, "小队 AI 对 core Boss（core-v2 投影）"),
        ("full-ai", FULL, [], None, None, "全 AI：小队 AI 对 Boss 公平档案"),
        ("boss-ai", BOSS_AI, [], None, None, "Boss 公平档案对 core 小队"),
        ("pressure-full-ai", PRESSURE, [], None, "full-ai", "高压变体（原样例：requiem 按 hp<0.3，无开场门槛，legacy 投影）"),
        ("party-ai@legacy", PARTY_AI, ['projection.preset="legacy"'], None, "party-ai", "小队 AI，legacy 投影（= 验收 party-warden-first）"),
        ("full-ai@legacy", FULL, ['projection.preset="legacy"'], None, "full-ai", "全 AI 公平档案，legacy 投影"),
    ]
    abl = []
    for base, cfg in (("full-ai", FULL), ("party-ai", PARTY_AI)):
        for flag in ("bodyRadius", "summonOwner", "statuses", "skillShape"):
            abl.append((f"{base}-{flag}-off", cfg, [f"projection.{flag}=false"], None, base, f"投影：关闭 {flag}"))
        abl.append((f"{base}-lumen-core", cfg, [], ("template_core", "lumen_sprite"), base, "召唤物：光精灵交给 core 内置策略"))
        abl.append((f"{base}-binder-cap2", cfg, [
            'binder.options.lumen.conditions=[{"skillReady":true},{"fact":"self.extra.resource.mana","op":">=","value":60},'
            '{"fact":"self.ownSummons","op":"<","value":2}]'], None, base, "召唤物：binder 只在自己的召唤物 <2 时召唤（与 core 规则 summonsBelow 2 同义）"))
        abl.append((f"{base}-lumen-approach-0.6", cfg, ["lumen_sprite.options.approach.action.rangeFactor=0.6"], None, base,
                    "召唤物：光精灵贴近到射程 0.6 倍再出手（给反应延迟内的目标移动留余量）"))
        abl.append((f"{base}-no-coordinator", cfg, [], ("drop_teams", None), base, "队伍协调：去掉协调器（无 tank/healer 职责与集火）"))
        abl.append((f"{base}-fov360", cfg, [f"{m}.perception.fovDeg=360" for m in PARTY], None, base, "感知：小队视野角 360°（反应延迟不变）"))
        abl.append((f"{base}-no-share", cfg, [f"{m}.perception.shareSightings=false" for m in PARTY], None, base, "感知：小队不共享目击"))
    abl.append(("full-ai-wisp-core", FULL, [], ("template_core", "shard_wisp"), "full-ai", "召唤物：碎晶灵交给 core 内置策略"))
    abl.append(("full-ai-requiem-hp30", FULL, [
        'colossus@shatter.options.requiem.conditions=[{"skillReady":true},{"fact":"self.hpRatio","op":"<","value":0.3}]'],
        None, "full-ai", "Boss 门槛：requiem 改回 hp<0.3（其余公平）"))
    abl.append(("full-ai-no-opening-gates", FULL, [
        'colossus@facet.options.beam.conditions=[{"skillReady":true},{"inRange":true},{"fact":"target.distance","op":">","value":6}]',
        'colossus@facet.options.rain.conditions=[{"skillReady":true},{"fact":"enemies.visibleCount","op":">=","value":2}]'],
        None, "full-ai", "Boss 门槛：去掉 beam≥120 / rain≥160 开场门槛（requiem 仍 ≥2200）"))
    return main, abl


def rebase(spec, src_dir, dst_dir):
    if not isinstance(spec, str) or spec == "core":
        return spec
    return os.path.relpath(os.path.join(src_dir, spec), dst_dir)


def derive(cfg_name, edit, name, out):
    """写一份派生配置：路径全部重定位到新目录，保持「配置里只写相对路径」的约定。"""
    src = os.path.join(RT, cfg_name)
    d = json.load(open(src, encoding="utf-8"))
    vdir = os.path.join(out, "variants")
    os.makedirs(vdir, exist_ok=True)
    d["id"] = d["id"] + "+" + name
    enc = d["encounter"]
    if isinstance(enc, dict):
        enc["path"] = rebase(enc["path"], RT, vdir)
    else:
        d["encounter"] = rebase(enc, RT, vdir)
    for t in d.get("teams", {}).values():
        t["coordinator"] = rebase(t.get("coordinator"), RT, vdir)
    for group in ("actors", "templates"):
        for b in d.get(group, {}).values():
            if "profile" in b:
                b["profile"] = rebase(b["profile"], RT, vdir)
            for k, v in list(b.get("phases", {}).items()):
                b["phases"][k] = rebase(v, RT, vdir)
    kind, arg = edit
    if kind == "template_core":
        d["templates"][arg] = {"policy": "core"}
    elif kind == "drop_teams":
        d.pop("teams", None)
    else:
        raise SystemExit("unknown edit " + kind)
    path = os.path.join(vdir, name + ".runtime.json")
    with open(path, "w", encoding="utf-8") as f:
        json.dump(d, f, ensure_ascii=False, indent=2)
        f.write("\n")
    return path


def call(cmd_base, args):
    p = subprocess.run(cmd_base + args, capture_output=True, text=True)
    try:
        out = json.loads(p.stdout)
    except json.JSONDecodeError:
        raise SystemExit("studio-ai produced no JSON (exit %d): %s" % (p.returncode, p.stderr[-2000:]))
    if p.returncode != 0:
        raise SystemExit("studio-ai failed (exit %d): %s" % (p.returncode, j(out.get("errors"))))
    return out


def sweep(cmd_base, cfg, sets, seeds, threads):
    a = ["sweep", cfg, "--seeds", seeds, "--threads", str(threads), "--per-seed", "--track", TRACK]
    for s in sets:
        a += ["--set", s]
    return call(cmd_base, a)


def run_one(cmd_base, cfg, sets, seed, out_dir=None):
    a = ["run", cfg, "--seed", str(seed), "--track", TRACK, "--record", "full" if out_dir else "none"]
    for s in sets:
        a += ["--set", s]
    if out_dir:
        a += ["--out", out_dir]
    return call(cmd_base, a)


def pick_typical(res):
    """不预设哪方是 AI：时长中位、与同种子 core 对照胜者不同的第一局、最长一局、第一局超时、少数方获胜的第一局。"""
    per = sorted(res["perSeed"], key=lambda r: (r["durationTicks"], r["seed"]))
    out = {per[len(per) // 2]["seed"]: "median_duration", per[-1]["seed"]: "longest"}
    for r in res["perSeed"]:
        if r.get("core") and r["core"]["winner"] != r["winner"]:
            out.setdefault(r["seed"], "winner_differs_from_core")
            break
    for r in res["perSeed"]:
        if r["reason"] == "timeout":
            out.setdefault(r["seed"], "timeout")
            break
    w = res["ai"]["winners"]
    minority = min(w, key=w.get) if len(w) > 1 else None
    for r in res["perSeed"]:
        if minority and (r["winner"] or "(none)") == minority:
            out.setdefault(r["seed"], "minority_winner:" + minority)
            break
    return out


def timeline_brief(run):
    t = run["tracked"]["timeline"]
    party = {"warden", "mender", "starcaller", "binder"}
    brief = {"winner": run["outcome"]["winner"], "reason": run["outcome"]["reason"], "durationTicks": run["outcome"]["durationTicks"],
             "digest": run["outcome"]["digest"]}
    brief["phases"] = [(e["tick"], e["actor"], e["phase"]) for e in t if e["type"] == "phase"]
    brief["gatedCasts"] = [(e["tick"], e["ability"], e.get("phase"), e.get("coreGateAfterTick")) for e in t if e["type"] == "cast"
                           and e["ability"] == "crystal_requiem"]
    brief["firstBeam"] = next((e["tick"] for e in t if e["type"] == "cast" and e["ability"] == "refraction_beam"), None)
    brief["firstRain"] = next((e["tick"] for e in t if e["type"] == "cast" and e["ability"] == "prism_rain"), None)
    brief["deaths"] = [(e["tick"], e["actor"]) for e in t if e["type"] == "death" and (e["actor"] in party or e["actor"] == "colossus")]
    brief["rejectedByCode"] = run["ai"]["total"]["rejectedByCode"]
    return brief


def summarize(name, desc, cfg, sets, res, ref):
    ai = res["ai"]
    per = {r["seed"]: r for r in res["perSeed"]}
    n = res["runs"]
    party = ai["winners"].get("party", 0)
    row = {
        "name": name, "desc": desc, "config": os.path.relpath(cfg, STUDIO), "set": sets, "runs": n,
        "winners": ai["winners"], "partyWinRate": round(party / n, 3), "timeouts": ai["reasons"].get("timeout", 0),
        "durationTicks": ai["durationTicks"], "aggregateDigest": ai["aggregateDigest"],
        "rejectedByCode": ai["rejectedByCode"], "staleTargetRejections": ai["staleTargetRejections"],
        "tracked": res.get("tracked"), "core": res.get("core"), "fingerprint": res.get("fingerprint", {}).get("combined"),
    }
    if ref is not None:
        rp = {r["seed"]: r for r in ref["_res"]["perSeed"]}
        flips = {"partyGained": 0, "partyLost": 0, "same": 0}
        for s, r in per.items():
            a, b = rp[s]["winner"], r["winner"]
            if a == b:
                flips["same"] += 1
            elif b == "party":
                flips["partyGained"] += 1
            elif a == "party":
                flips["partyLost"] += 1
            else:
                flips["same"] += 0
                flips.setdefault("otherChange", 0)
                flips["otherChange"] += 1
        row["vs"] = ref["name"]
        row["pairedVsRef"] = flips
        row["partyWinDelta"] = round(row["partyWinRate"] - ref["partyWinRate"], 3)
    if "core" in res:
        cp = sum(1 for r in res["perSeed"] if r.get("core", {}).get("winner") == "party")
        both = sum(1 for r in res["perSeed"] if r.get("core", {}).get("winner") == "party" and r["winner"] == "party")
        row["pairedVsCoreParty"] = {"coreParty": cp, "aiParty": party, "both": both}
    row["_res"] = res
    return row


def report(rows_, seeds, fresh, enc_max):
    lines = ["# prism-choir 公平对照矩阵", "",
             f"- 种子：同条件 `{seeds}`；泛化（事先固定、未用于调参）`{fresh}`",
             f"- 时间上限：遭遇 maxTicks = {enc_max}（超时记为 timeout，不算任何一方胜）",
             "- 结算：全部由 combat/core 完成；core 列是同种子 core 内置策略（双方 brain.policy）的对照。", ""]
    for seedset in (seeds, fresh):
        sel = [r for r in rows_ if r["seeds"] == seedset]
        if not sel:
            continue
        lines += [f"## 种子 {seedset}", "",
                  "| 行 | 说明 | 小队胜 | Boss 胜 | 超时 | 时长 p50/均值/最大 | 对参照 | core 小队胜 | requiem 违规/最早 |",
                  "|---|---|---|---|---|---|---|---|---|"]
        for r in sel:
            w = r["winners"]
            d = r["durationTicks"]
            tr = (r.get("tracked") or {}).get("crystal_requiem", {})
            vs = ""
            if "pairedVsRef" in r:
                p = r["pairedVsRef"]
                vs = f"{r['vs']}: +{p['partyGained']}/−{p['partyLost']}（Δ{r['partyWinDelta']:+.3f}）"
            core = r.get("pairedVsCoreParty", {}).get("coreParty", "")
            lines.append(f"| `{r['name']}` | {r['desc']} | {w.get('party', 0)} | {w.get('colossus', 0)} | {r['timeouts']} | "
                         f"{d['p50']}/{d['mean']}/{d['max']} | {vs} | {core} | {tr.get('gateViolations', '')}/{tr.get('earliestCastTick', '')} |")
        lines.append("")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--seeds", default="2001..2200")
    ap.add_argument("--fresh-seeds", default="7001..7300")
    ap.add_argument("--threads", type=int, default=8)
    ap.add_argument("--cp")
    ap.add_argument("--launcher", default=os.path.join(STUDIO, "combat", "ai", "bridge-core", "studio-ai"))
    ap.add_argument("--only", choices=["main", "ablation", "all"], default="all")
    ap.add_argument("--case-seeds", default="2004", help="主对照各行都完整记录（账本+回放）并给出时间线的种子")
    ap.add_argument("--no-typical", action="store_true")
    a = ap.parse_args()
    out = os.path.abspath(a.out)
    if os.path.exists(out) and os.listdir(out):
        raise SystemExit("--out must be a new or empty directory: " + out)
    os.makedirs(out, exist_ok=True)
    cmd = ["java", "-cp", a.cp, "studio.combat.ai.bridge.runtime.StudioAi"] if a.cp else [a.launcher]
    enc = json.load(open(os.path.join(STUDIO, "examples", "combat", "prism-choir.encounter.json"), encoding="utf-8"))
    main_rows, abl_rows = rows()
    plan = []
    if a.only in ("main", "all"):
        plan += [(r, a.seeds) for r in main_rows] + [(r, a.fresh_seeds) for r in main_rows]
    if a.only in ("ablation", "all"):
        names = {r[0] for r, _ in plan}
        need = {r[4] for r in abl_rows}
        plan += [(r, a.seeds) for r in main_rows if r[0] in need and r[0] not in names]
        plan += [(r, a.seeds) for r in abl_rows]
    done = {}
    results = []
    for (name, cfg, sets, edit, ref, desc), seeds in plan:
        path = derive(cfg, edit, name, out) if edit else os.path.join(RT, cfg)
        print(f"[parity] {name} {seeds}", file=sys.stderr, flush=True)
        res = sweep(cmd, path, sets, seeds, a.threads)
        refrow = done.get((ref, seeds)) if ref else None
        row = summarize(name, desc, path, sets, res, refrow)
        row["seeds"] = seeds
        row["_path"] = path
        done[(name, seeds)] = row
        results.append(row)
    typical = []
    if not a.no_typical:
        case = [int(x) for x in a.case_seeds.split(",") if x.strip()]
        for r in results:
            if r["seeds"] != a.seeds or r["name"] not in [m[0] for m in main_rows]:
                continue
            picks = {s: "case" for s in case}
            picks.update({s: why for s, why in pick_typical(r["_res"]).items() if s not in picks})
            for s, why in picks.items():
                d = os.path.join(out, "typical", r["name"], f"seed-{s}") if why == "case" else None
                print(f"[parity] typical {r['name']} seed {s} ({why})", file=sys.stderr, flush=True)
                one = run_one(cmd, r["_path"], r["set"], s, d)
                typical.append({"row": r["name"], "seed": s, "why": why, **timeline_brief(one), "files": one.get("files")})
        with open(os.path.join(out, "typical.json"), "w", encoding="utf-8") as f:
            json.dump(typical, f, ensure_ascii=False, indent=1)
            f.write("\n")
    clean = [{k: v for k, v in r.items() if not k.startswith("_")} for r in results]
    with open(os.path.join(out, "matrix.json"), "w", encoding="utf-8") as f:
        json.dump({"studio": STUDIO, "seeds": a.seeds, "freshSeeds": a.fresh_seeds, "encounterMaxTicks": enc.get("maxTicks"),
                   "rows": clean}, f, ensure_ascii=False, indent=2)
        f.write("\n")
    for r in results:
        with open(os.path.join(out, f"sweep-{r['name']}-{r['seeds'].replace('..', '_')}.json"), "w", encoding="utf-8") as f:
            json.dump(r["_res"], f, ensure_ascii=False, indent=1)
    with open(os.path.join(out, "report.md"), "w", encoding="utf-8") as f:
        f.write(report(clean, a.seeds, a.fresh_seeds, enc.get("maxTicks")))
        if typical:
            f.write("## 典型局（时间线摘录）\n\n| 行 | 种子 | 为何选 | 胜者 | 时长 | Boss 转阶段 | requiem 开始施放（阶段/门槛） | 首次 beam / rain | 小队与 Boss 死亡 |\n"
                    "|---|---|---|---|---|---|---|---|---|\n")
            for t in typical:
                ph = ", ".join(f"{p[0]}→{p[2]}" for p in t["phases"]) or "—"
                gc = ", ".join(f"{g[0]}（{g[2]}/≥{g[3]}）" for g in t["gatedCasts"]) or "—"
                de = ", ".join(f"{d[1]}@{d[0]}" for d in t["deaths"]) or "—"
                f.write(f"| `{t['row']}` | {t['seed']} | {t['why']} | {t['winner'] or t['reason']} | {t['durationTicks']} | {ph} | {gc} | "
                        f"{t['firstBeam']} / {t['firstRain']} | {de} |\n")
            f.write("\n")
    checks = []
    for r in clean:
        tr = (r.get("tracked") or {}).get("crystal_requiem")
        if tr and not r["name"].startswith("pressure") and "requiem-hp30" not in r["name"]:
            checks.append({"check": "requiem_respects_core_gate", "row": r["name"], "seeds": r["seeds"],
                           "pass": tr["gateViolations"] == 0 and set(tr["byPhase"]) <= {"shatter"}, "detail": tr})
        for ab in ("refraction_beam", "prism_rain"):
            t2 = (r.get("tracked") or {}).get(ab)
            if t2 and not r["name"].startswith("pressure") and "no-opening-gates" not in r["name"]:
                checks.append({"check": ab + "_respects_core_gate", "row": r["name"], "seeds": r["seeds"],
                               "pass": t2["gateViolations"] == 0, "detail": {k: t2[k] for k in ("gateViolations", "earliestCastTick")}})
    with open(os.path.join(out, "checks.json"), "w", encoding="utf-8") as f:
        json.dump({"allPass": all(c["pass"] for c in checks), "checks": checks}, f, ensure_ascii=False, indent=2)
        f.write("\n")
    print(json.dumps({"ok": True, "out": out, "rows": len(clean), "checksPass": all(c["pass"] for c in checks)}))


if __name__ == "__main__":
    main()
