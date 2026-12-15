"""出片：生成本次的原创音色包 → 写 studio-audio-cues → 调 audio/bin/studio-audio mix → 独立核对 → AI 诊断报告。"""

import bisect
import hashlib
import json
import math
import os
import statistics
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

from . import synth, tail, track
from .errors import Diag, Fail
from .inputs import display_path, sha256_file
from .plan import Planner, h01

HERE = os.path.dirname(os.path.abspath(__file__))
STUDIO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
STUDIO_AUDIO = os.path.join(STUDIO, "audio", "bin", "studio-audio")
sys.path.insert(0, os.path.join(STUDIO, "audio"))
from studio_audio import dsp, media  # noqa: E402  复用现有音频模块的 WAV 读写与 ogg 编码

SR = 48000
TOOL_VERSION = "1.0.0"
PACK_MARKER = ".studio-combat-sound-pack"
FADES = {"resolve": 0.06, "handoff": 0.04, "cut": 0.025, "expire": 0.12, "range_end": 0.02}


def choose_listener(report, force=None, track=None):
    """有导演导出的逐帧机位（listenerTrack）就按真实运镜空间化；旧报告只有 fixed 机位能用静态听者；其余如实居中。"""
    req = report.get("request", {}) if isinstance(report.get("request"), dict) else {}
    cam = req.get("camera") or {}
    segs = req.get("segments") or []
    if force == "centered":
        return {"mode": "centered", "reason": "命令行 --listener centered（显式居中：不做声像、不做距离衰减）"}
    if track is not None and force in (None, "trajectory"):
        sm = track.summary()
        return {"mode": "trajectory", "track": sm,
                "reason": f"导演报告内嵌逐帧听者轨迹（最终渲染机位，{sm['frames']} 帧，{sm['hardCuts']} 次硬切，第一人称 {sm['firstPersonFrames']} 帧）："
                          "每个声音在它的事件帧上按当帧机位做声像和距离，切镜前后各用各的机位，不跨帧插值。"
                          "持续音只在起始帧定位（studio-audio 不能动态平移），跨硬切的持续音居中"}
    if force == "trajectory":
        raise Fail([Diag("error", "no_listener_track", "report/listenerTrack",
                         "要求按真实运镜空间化（--listener trajectory），但这份导演报告是旧版，没有 listenerTrack：请用新版 studio-director 重新出片")])
    if cam.get("mode") == "fixed" and cam.get("eye") and cam.get("target") and not cam.get("actor") and not segs:
        return {"mode": "static", "eye": cam["eye"], "target": cam["target"],
                "reason": "导演请求为 fixed 机位：导演层对 fixed 直接使用请求的常量 eye/target（不漂移，drift 只用于自动镜头），这里取同一对值作静态听者。"
                          "唯一未复刻的是平滑后的摇臂碰撞/近景净空：若地形挡在 target 与 eye 之间，导演层会把 eye 往 target 收，此时听者略远于实际机位"}
    why = f"旧版导演报告只有分镜元数据，没有逐帧听者轨迹 listenerTrack（camera.mode={cam.get('mode')!r}" + ("，含手动分段" if segs else "") + "）：不虚构空间，全部居中、不做距离衰减；用新版 studio-director 重新出片即可按真实运镜空间化"
    if force == "static":
        raise Fail([Diag("error", "no_static_camera", "report/request/camera", "要求静态听者，但导演请求不是无分段的 fixed 机位：" + why)])
    return {"mode": "centered", "reason": why}


def _write_ogg(job):
    """PCM 经管道直接编码成 ogg（不落临时文件）。参数与 studio-audio 的 encode_ogg 一致，可复现。"""
    ogg, samples = job
    pcm = dsp.to_pcm16([samples])
    subprocess.run([media.tool("ffmpeg"), "-v", "error", "-y", "-f", "s16le", "-ar", str(SR), "-ac", "1", "-i", "-",
                    "-c:a", "libvorbis", "-q:a", "6", "-fflags", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "-1",
                    "-f", "ogg", ogg], input=pcm, check=True, capture_output=True)
    return ogg


def build_pack(pack_dir, smap, sustains, oneshot_presets):
    """本次出片的音色包：映射里用到的预设（含变体）+ 每个持续音实例。内容寻址，可复现。"""
    ns = smap.namespace
    marker = os.path.join(pack_dir, PACK_MARKER)
    if os.path.isdir(pack_dir) and os.listdir(pack_dir) and not os.path.isfile(marker):
        raise Fail([Diag("error", "output_exists", display_path(pack_dir), f"{os.path.basename(pack_dir)} 已存在且不是本工具生成的音色包（缺 {PACK_MARKER}），拒绝写入")])
    os.makedirs(pack_dir, exist_ok=True)
    with open(marker, "w", encoding="utf-8") as f:
        f.write("由 studio-combat-sound 生成；--replace 只清理本目录里未被 sounds.json 引用的 ogg\n")
    root = os.path.join(pack_dir, "assets", ns)
    os.makedirs(os.path.join(root, "sounds", "oneshot"), exist_ok=True)
    os.makedirs(os.path.join(root, "sounds", "sustain"), exist_ok=True)
    sj = {}
    jobs = []
    meta = {"oneshot": {}, "sustain": {}}
    att = smap.attenuation
    for name in sorted(oneshot_presets):
        p = smap.presets[name]
        entries = []
        for v in range(p.get("variants", 1)):
            stem = f"{name}_{v}"
            ogg = os.path.join(root, "sounds", "oneshot", stem + ".ogg")
            seed = int(h01("variant", name, v) * 2 ** 31)
            x = synth.render_oneshot(p["instrument"], p.get("params", {}), seed)
            jobs.append((ogg, x))
            entries.append({"name": f"{ns}:oneshot/{stem}", "attenuation_distance": att})
            meta["oneshot"][stem] = {"seconds": round(len(x) / SR, 4)}
        sj[name] = {"sounds": entries}
    for s in sustains:
        spec = s["spec"]
        n = max(1, int(round((s["v1"] - s["v0"]) * SR)))
        fi = 0.04 if s["enteredMidway"] else spec.get("fadeIn", 0.03)
        fo = {"resolve": spec.get("fadeOutResolve"), "cut": spec.get("fadeOutCut")}.get(s["endKind"]) or FADES[s["endKind"]]
        seed = int(h01("sustain", s["name"]) * 2 ** 31)
        key = hashlib.sha256(json.dumps([s["name"], spec, n, s["progress"], fi, fo, seed], sort_keys=True).encode()).hexdigest()[:16]
        s["file"] = key
        s["sound"] = f"{ns}:sus.{key}"
        if f"sus.{key}" in sj:
            continue
        x = synth.render_sustain(spec["kind"], spec.get("params", {}), n, s["progress"], seed, fi, fo)
        ogg = os.path.join(root, "sounds", "sustain", key + ".ogg")
        jobs.append((ogg, x))
        sj[f"sus.{key}"] = {"sounds": [{"name": f"{ns}:sustain/{key}", "attenuation_distance": att}]}
        meta["sustain"][key] = {"name": s["name"], "seconds": round(n / SR, 4), "endKind": s["endKind"]}
    with ThreadPoolExecutor(max_workers=min(8, os.cpu_count() or 2)) as ex:
        list(ex.map(_write_ogg, jobs))
    with open(os.path.join(root, "sounds.json"), "w", encoding="utf-8") as f:
        json.dump(sj, f, indent=1, sort_keys=True)
        f.write("\n")
    # 上一次 --replace 留下的旧实例：只删本工具生成、且这次 sounds.json 不再引用的 ogg
    wanted = {e["name"].split(":", 1)[1] + ".ogg" for v in sj.values() for e in v["sounds"]}
    stale = 0
    for sub in ("oneshot", "sustain"):
        d = os.path.join(root, "sounds", sub)
        for fn in sorted(os.listdir(d)):
            if fn.endswith(".ogg") and f"{sub}/{fn}" not in wanted:
                os.remove(os.path.join(d, fn))
                stale += 1
    with open(os.path.join(pack_dir, "pack.mcmeta"), "w", encoding="utf-8") as f:
        json.dump({"pack": {"description": "studio-combat-sound 原创程序合成战斗音色（本次出片生成）", "min_format": 75, "max_format": 75}},
                  f, ensure_ascii=False, indent=1)
        f.write("\n")
    return {"oneshotFiles": len(meta["oneshot"]), "sustainFiles": len(meta["sustain"]), "events": len(sj), "encoded": len(jobs),
            "staleRemoved": stale}


def _position(item, listener):
    if listener["mode"] == "static":
        return item["pos"]
    if listener["mode"] == "trajectory":
        return item.get("listenPos")
    return None


def to_cues(plan, listener):
    """计划 → studio-audio-cues v1。tick 用"视频时间 × 20"，所以 studio-audio 的线性时间轴就等于视频时间。"""
    out = []
    for c in plan["cues"]:
        out.append({"id": f"c{c['lead']}", "tick": c["t"] * 20.0, "sound": None, "preset": c["preset"],
                    "volume": c["gain"], "pitch": c["pitch"], "position": _position(c, listener),
                    "seed": int(h01("seed", c["lead"]) * 2 ** 31)})
    for s in plan["sustains"]:
        out.append({"id": f"s{s['event']}", "tick": s["v0"] * 20.0, "sound": s["sound"], "volume": round(min(1.0, s["gain"]), 5),
                    "pitch": 1.0, "position": _position(s, listener), "seed": 1})
    return out


def run_studio_audio(cues_path, video, pack, listener, out_dir, name, replace, master, camera_path=None):
    cmd = [STUDIO_AUDIO, "mix", cues_path, "--format", "cues", "--video", video, "--pack", pack,
           "--out", out_dir, "--name", name, "--seed", "0", "--volume", f"master={master}"]
    if listener["mode"] == "trajectory":
        cmd += ["--camera-from", camera_path]
    elif listener["mode"] == "static":
        cmd += ["--listener-eye", ",".join(str(v) for v in listener["eye"]), "--listener-target", ",".join(str(v) for v in listener["target"])]
    else:
        cmd += ["--no-listener"]
    if replace:
        cmd.append("--replace")
    env = dict(os.environ, PYTHONDONTWRITEBYTECODE="1")
    p = subprocess.run(cmd, capture_output=True, env=env)
    try:
        res = json.loads(p.stdout.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise Fail([Diag("error", "studio_audio_failed", "studio-audio", f"studio-audio 没有输出 JSON（退出码 {p.returncode}）：{p.stderr.decode(errors='replace')[-600:]}")])
    return p.returncode, res


# ---------------------------------------------------------------- 独立核对


def measure(wav_path, plan, mix_report, fps, master=1.0):
    rate, chans = dsp.read_wav16(wav_path)
    L, R = chans[0], chans[1]
    n = len(L)
    evs = {e["id"]: e for e in mix_report.get("events", [])}
    # 1) 计划起点 vs studio-audio 实际落点（采样）
    errs = []
    for c in plan["cues"]:
        e = evs.get(f"c{c['lead']}")
        if e and e.get("timing"):
            errs.append(e["timing"]["startSample"] - int(round(c["frame"] / fps * rate)))
    for s in plan["sustains"]:
        e = evs.get(f"s{s['event']}")
        if e and e.get("timing") and s["frame0"] is not None and not s["enteredMidway"]:
            errs.append(e["timing"]["startSample"] - int(round(s["frame0"] / fps * rate)))
    # 2) 成品 WAV 上实测起音：只测"同帧没有别的 cue、前 60 ms 内也没有"的一次性 cue（起音可归属）。
    #    阈值 = 前 40 ms 的底（含持续音）峰值 × 1.6 + 0.003，在 [−10, +40] ms 内找第一个越过的采样。
    onsets = sorted(c["t"] for c in plan["cues"]) + sorted(s["v0"] for s in plan["sustains"] if not s["enteredMidway"])
    onsets.sort()
    onset_err, undetected, eligible, masked = [], 0, 0, 0
    by_preset = {}
    for c in plan["cues"]:
        t = c["t"]
        k = bisect.bisect_left(onsets, t - 0.06)
        near = [x for x in onsets[k:bisect.bisect_right(onsets, t + 0.03)]]
        if len(near) != 1:
            continue
        s0 = int(round(t * rate))
        a, b = s0 - int(0.04 * rate), s0 - int(0.002 * rate)
        if a < 0 or s0 + int(0.04 * rate) >= n:
            continue
        base = max(abs(L[i]) + abs(R[i]) for i in range(a, b))
        # 只测自身足够盖过底（含前一个音的尾巴、持续音）的 cue；估计峰值 ≈ 0.85 × 增益 × master × √2（居中等功率）
        if 1.2 * c["gain"] * master < 4.0 * base + 0.01:
            masked += 1
            continue
        eligible += 1
        thr = base * 1.6 + 0.003
        hit = None
        for i in range(s0 - int(0.01 * rate), s0 + int(0.04 * rate)):
            if abs(L[i]) + abs(R[i]) > thr:
                hit = i
                break
        if hit is None:
            undetected += 1
        else:
            onset_err.append((hit - s0) / rate * 1000.0)
            by_preset.setdefault(c["preset"], []).append((hit - s0) / rate * 1000.0)
    # 3) 响度与"亮度"（一阶差分能量比估算的频谱重心，越低越不刺耳）
    def db(x):
        return 20 * math.log10(x) if x > 0 else -200.0
    win = int(0.4 * rate)
    peak = 0.0
    tot = 0.0
    dif = 0.0
    st_max, st_at = 0.0, 0.0
    acc = 0.0
    prev = 0.0
    for i in range(n):
        m = 0.5 * (L[i] + R[i])
        a2 = m * m
        tot += a2
        dif += (m - prev) ** 2
        prev = m
        acc += a2
        av = abs(L[i]) if abs(L[i]) > abs(R[i]) else abs(R[i])
        if av > peak:
            peak = av
        if (i + 1) % win == 0:
            r = math.sqrt(acc / win)
            if r > st_max:
                st_max, st_at = r, (i + 1 - win) / rate
            acc = 0.0
    centroid = rate / (2 * math.pi) * math.sqrt(dif / tot) if tot > 0 else 0.0
    # 4) 每秒 cue 密度
    dens = {}
    for c in plan["cues"]:
        dens[int(c["t"])] = dens.get(int(c["t"]), 0) + 1
    dmax = max(dens.items(), key=lambda kv: kv[1]) if dens else (0, 0)
    abs_err = [abs(e) for e in errs]
    return {
        "timing": {
            "cuesChecked": len(errs), "maxAbsErrorSamples": max(abs_err) if abs_err else None,
            "maxAbsErrorMs": round(max(abs_err) / rate * 1000, 4) if abs_err else None,
            "note": "计划起点 = 导演报告事件 frame / fps；误差 = studio-audio 实际落点 − 计划起点。画面侧本身按帧量化（≤1 帧 = 1000/fps ms），这是视觉的事件帧，声画以它为准",
            "measuredOnset": {
                "eligible": eligible, "checked": len(onset_err), "undetected": undetected, "maskedByBed": masked,
                "medianMs": round(statistics.median(onset_err), 3) if onset_err else None,
                "p95Ms": round(sorted(onset_err)[max(0, math.ceil(0.95 * len(onset_err)) - 1)], 3) if onset_err else None,
                "maxAbsMs": round(max(abs(x) for x in onset_err), 3) if onset_err else None,
                "byPreset": {k: {"n": len(v), "medianMs": round(statistics.median(v), 3), "maxMs": round(max(v), 3)} for k, v in sorted(by_preset.items())},
                "method": "成品 WAV 上，对 [−60, +30] ms 内没有其他起音的一次性 cue，且自身估计峰值 ≥ 4×前 40 ms 底峰值（否则计入 maskedByBed）的一次性 cue，找越过（底峰值×1.6 + 0.003）的第一个采样；正值 = 起音晚于事件帧（含 1 ms 入点、音色自身起音和慢起音音色）",
            },
        },
        "loudness": {
            "peakDbfs": round(db(peak), 2), "rmsDbfs": round(db(math.sqrt(tot / max(1, n))), 2),
            "shortTermMaxDbfs": round(db(st_max), 2), "shortTermMaxAt": round(st_at, 3),
            "brightnessHz": round(centroid, 1),
            "brightnessNote": "一阶差分能量比估算的频谱重心（单声道和）。数值越低越柔和；参考：粉噪约 6–8 kHz，柔和的音效混音 1–2.5 kHz",
        },
        "density": {"cuesPerSecondMax": dmax[1], "atSecond": dmax[0], "cuesPerSecondMean": round(len(plan["cues"]) / max(1e-9, n / rate), 2)},
    }


def hints(diag):
    h = []
    for u in diag["mapping"]["unknown"][:8]:
        h.append(f"未映射：{u['key']} ×{u['count']}（首见 tick {u['firstTick']}）——在映射里加规则，或显式 silent")
    st = diag["plan"]["stats"]
    total = max(1, diag["plan"]["oneshotCandidates"])
    if st["budgetDropped"] / total > 0.1:
        h.append(f"预算丢弃 {st['budgetDropped']}/{total} 个一次性音：同窗太挤，考虑给高频事件加 cooldownMs 或降低 maxVoices 以外的优先级")
    lim = diag.get("mixReport", {}).get("limiter", {})
    if lim.get("maxReductionDb", 0) > 1.0:
        h.append(f"总线限幅最大压了 {lim['maxReductionDb']} dB：整体偏响，降低映射里的 volume 或 mix.budget.maxGain")
    m = diag.get("measure", {})
    if m and m["loudness"]["brightnessHz"] > 3500:
        h.append(f"亮度 {m['loudness']['brightnessHz']} Hz 偏高，长时间听容易疲劳：降低晶体类预设的 bright 或 cutoff")
    if m and m["density"]["cuesPerSecondMax"] > 14:
        h.append(f"第 {m['density']['atSecond']} 秒有 {m['density']['cuesPerSecondMax']} 个 cue，偏密")
    if diag["listener"]["mode"] == "centered":
        h.append("听者居中：" + ("命令行显式居中" if "命令行" in diag["listener"]["reason"] else "旧版导演报告没有逐帧听者轨迹，声音不做声像/衰减；用新版 studio-director 重新出片即可按真实运镜空间化"))
    for w in diag.get("warnings", []):
        if w["code"] in ("key_cue_truncated", "video_weak_correspondence"):
            h.append(w["message"])
    return h


def verify_spatial(plan, mev):
    """混音后反查：studio-audio 在 cue 起点按 --camera-from 算出的声像和距离，必须等于计划按同一帧机位算的值。"""
    dp, dd, n, worst = 0.0, 0.0, 0, None
    for it, cid in [(c, f"c{c['lead']}") for c in plan["cues"]] + [(s, f"s{s['event']}") for s in plan["sustains"]]:
        sp = it.get("spatial") or {}
        got = (mev.get(cid) or {}).get("spatial") or {}
        if sp.get("mode") != "trajectory" or got.get("pan") is None or got.get("distance") is None:
            continue
        n += 1
        a, b = abs(got["pan"] - sp["pan"]), abs(got["distance"] - sp["distance"])
        if a > dp or b > dd:
            worst = {"id": cid, "frame": sp["frame"], "plannedPan": sp["pan"], "mixPan": got["pan"], "plannedDistance": sp["distance"], "mixDistance": got["distance"]}
        dp, dd = max(dp, a), max(dd, b)
    return {"checked": n, "maxPanError": round(dp, 6), "maxDistanceError": round(dd, 5), "worst": worst, "ok": dp <= 1e-3 and dd <= 1e-2}


def plan_only(inputs, smap, listener):
    t0 = time.perf_counter()
    plan = Planner(inputs, smap, listener).run()
    if listener["mode"] == "trajectory":
        plan["spatial"] = track.apply(plan, inputs.track, smap, inputs.timemap.fps)
    return plan, time.perf_counter() - t0


_LEN_CACHE = {}


def synth_length(smap, preset):
    """预设最长变体的自然时长（秒，音高 1）。check 阶段不混音，用合成结果估计关键音长度。"""
    if preset not in _LEN_CACHE:
        p = smap.presets[preset]
        _LEN_CACHE[preset] = max(len(synth.render_oneshot(p["instrument"], p.get("params", {}), int(h01("variant", preset, v) * 2 ** 31)))
                                 for v in range(p.get("variants", 1))) / SR
    return _LEN_CACHE[preset]


def key_tail_check(plan, inputs, smap):
    return tail.key_tail(plan, inputs, smap, lambda c: synth_length(smap, c["preset"]) / c["pitch"])


def summarize_plan(plan, inputs):
    recs = plan["records"]
    counts = {}
    for r in recs.values():
        counts[r["status"]] = counts.get(r["status"], 0) + 1
    ends = {}
    for s in plan["sustains"]:
        ends[s["endKind"]] = ends.get(s["endKind"], 0) + 1
    by_type = {}
    for s in plan["sustains"]:
        by_type[s["name"]] = by_type.get(s["name"], 0) + 1
    candidates = sum(1 for r in recs.values() if "oneshot" in r["outcome"])
    return {
        "eventsInRange": len(recs), "accounted": sum(counts.values()) == len(inputs.in_range) == len(recs), "status": counts,
        "oneshotCandidates": candidates, "oneshotCues": len(plan["cues"]),
        "sustains": {"instances": len(plan["sustains"]), "byName": by_type, "endedBy": ends,
                     "enteredMidway": sum(1 for s in plan["sustains"] if s["enteredMidway"]),
                     "mergedEvents": sum(len(s["events"]) - 1 for s in plan["sustains"])},
        "stats": plan["stats"],
    }


def render(inputs, smap, smap_path, smap_sha, listener, out_dir, name, replace):
    perf = {}
    t_all = time.perf_counter()
    kinds = (".mp4", ".wav", ".report.json", ".cues.json", ".combat-sound.json") + ((".listener.json",) if listener["mode"] == "trajectory" else ())
    outs = {k: os.path.join(out_dir, f"{name}{k}") for k in kinds}
    pack_dir = os.path.join(out_dir, f"{name}.pack")
    existing = [p for p in list(outs.values()) + [pack_dir] if os.path.exists(p)]
    if existing and not replace:
        raise Fail([Diag("error", "output_exists", display_path(existing[0]), f"输出已存在（{len(existing)} 项）；加 --replace 覆盖")])
    if os.path.abspath(outs[".mp4"]) == os.path.abspath(inputs.video_path):
        raise Fail([Diag("error", "output_overwrites_input", "out", "输出 MP4 与输入视频是同一个文件")])
    plan, perf["planSeconds"] = plan_only(inputs, smap, listener)
    summary = summarize_plan(plan, inputs)
    if not summary["accounted"]:
        raise Fail([Diag("error", "internal_unaccounted", "plan", "有事件没有归宿")])
    if not plan["cues"] and not plan["sustains"]:
        raise Fail([Diag("error", "nothing_audible", "plan", "区间内没有任何事件映射到声音")])
    os.makedirs(out_dir, exist_ok=True)
    t = time.perf_counter()
    presets = sorted({c["preset"] for c in plan["cues"]})
    pack_info = build_pack(pack_dir, smap, plan["sustains"], presets)
    perf["synthSeconds"] = time.perf_counter() - t
    cues = to_cues(plan, listener)
    for c in cues:
        if c["sound"] is None:
            c["sound"] = f"{smap.namespace}:{c.pop('preset')}"
        c["category"] = "player"
    doc = {"format": "studio-audio-cues", "formatVersion": 1, "tickRate": 20,
           "x-note": "tick = 视频秒 × 20（由 studio-combat-sound 从导演报告的事件帧换算，已含慢放与片段截取）", "events": cues}
    with open(outs[".cues.json"], "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    if listener["mode"] == "trajectory":
        with open(outs[".listener.json"], "w", encoding="utf-8") as f:
            json.dump(track.camera_file(inputs.track, inputs.timemap.fps), f, ensure_ascii=False, separators=(",", ":"))
            f.write("\n")
    inputs.recheck_video()
    t = time.perf_counter()
    code, mixres = run_studio_audio(outs[".cues.json"], inputs.video_path, pack_dir, listener, out_dir, name, replace, smap.mix["master"],
                                    outs.get(".listener.json"))
    perf["mixSeconds"] = time.perf_counter() - t
    errors = []
    if code != 0 or not mixres.get("ok"):
        for e in mixres.get("errors", [])[:20]:
            errors.append(Diag("error", "studio_audio:" + e.get("code", "?"), e.get("pointer", ""), e.get("message", "")))
        if not errors:
            errors.append(Diag("error", "studio_audio_failed", "studio-audio", f"studio-audio 失败（退出码 {code}）"))
        raise Fail(errors)
    with open(outs[".report.json"], encoding="utf-8") as f:
        mix_report = json.load(f)
    t = time.perf_counter()
    meas = measure(outs[".wav"], plan, mix_report, inputs.timemap.fps, smap.mix["master"])
    perf["verifySeconds"] = time.perf_counter() - t
    perf["totalSeconds"] = time.perf_counter() - t_all
    perf["videoSeconds"] = inputs.timemap.duration_seconds
    perf["realtimeFactor"] = round(perf["totalSeconds"] / perf["videoSeconds"], 3)
    perf = {k: round(v, 3) if isinstance(v, float) else v for k, v in perf.items()}

    ms = mix_report["summary"]
    statuses = {e["id"]: e["status"] for e in mix_report["events"]}
    bad = [i for i, s in statuses.items() if s not in ("mixed", "truncated")]
    warns = []
    trunc = [i for i, s in statuses.items() if s == "truncated"]
    if bad:
        errors.append(Diag("error", "cue_not_mixed", "mix", f"{len(bad)} 个 cue 没有混进成品：{bad[:5]}"))
    if meas["timing"]["maxAbsErrorSamples"] not in (None, 0):
        if meas["timing"]["maxAbsErrorSamples"] > 1:
            errors.append(Diag("error", "timing_error", "mix", f"cue 落点与事件帧最大差 {meas['timing']['maxAbsErrorSamples']} 采样"))
    if trunc:
        warns.append(Diag("info", "truncated_at_edges", "mix", f"{len(trunc)} 个 cue 跨过视频结尾被截断（片尾或片段截取），属预期；关键音另见 key_cue_truncated"))
    mev = {e["id"]: e for e in mix_report["events"]}

    def mixed_length(c):
        tm_ = ((mev.get(f"c{c['lead']}") or {}).get("timing") or {}) if c.get("lead") is not None else {}
        return tm_.get("durationSeconds") or synth_length(smap, c["preset"]) / c["pitch"]
    tail_diags, tail_rows = tail.key_tail(plan, inputs, smap, mixed_length)
    warns = list(inputs.warnings) + tail_diags + warns
    spatial_check = verify_spatial(plan, mev) if listener["mode"] == "trajectory" else None
    if spatial_check and not spatial_check["ok"]:
        errors.append(Diag("error", "spatial_mismatch", "mix", f"studio-audio 实际声像/距离与计划不符：{spatial_check}"))
    verify_ok = all(v.get("ok") for v in mix_report["verify"].values() if isinstance(v, dict) and "ok" in v)
    if not verify_ok:
        errors.append(Diag("error", "studio_audio_verify", "mix", "studio-audio 的核对项未全部通过"))

    rep = inputs.report
    diag = {
        "format": "studio.combat.sound.report", "version": 1, "tool": {"name": "studio-combat-sound", "version": TOOL_VERSION,
                                                                       "ffmpeg": mix_report.get("tool", {}).get("ffmpeg")},
        "ok": not errors,
        "inputs": {
            "replay": {"file": display_path(inputs.replay_path), "sha256": inputs.replay_sha, "id": inputs.replay.get("id"),
                       "seed": inputs.replay.get("seed"), "winner": (inputs.replay.get("summary") or {}).get("winner"),
                       "reason": (inputs.replay.get("summary") or {}).get("reason")},
            "directorReport": {"file": display_path(inputs.report_path), "sha256": inputs.report_sha, "name": rep.get("name"),
                               "cameraMode": (rep.get("request", {}).get("camera") or {}).get("mode")},
            "video": inputs.correspondence["video"],
            "soundMap": {"file": display_path(smap_path), "sha256": smap_sha},
        },
        "correspondence": inputs.correspondence,
        "listener": listener,
        "spatial": None if listener["mode"] != "trajectory" else {**plan["spatial"], "verify": spatial_check},
        "keyTail": tail_rows,
        "timeline": {"rangeTicks": [inputs.timemap.from_tick, inputs.timemap.to_tick], "frames": inputs.timemap.frames,
                     "fps": inputs.timemap.fps, "seconds": round(inputs.timemap.duration_seconds, 4),
                     "slowSegments": inputs.timemap.segments},
        "mapping": {"coverage": dict(sorted(plan["coverage"].items())), "unknown": plan["unknown"],
                    "unknownEvents": sum(u["count"] for u in plan["unknown"])},
        "plan": summary,
        "pack": pack_info,
        "mixReport": {"summary": ms, "limiter": mix_report["mix"]["limiter"],
                      "verify": {k: v.get("ok") for k, v in mix_report["verify"].items() if isinstance(v, dict)}},
        "measure": meas,
        "outputs": {"mp4": {"file": os.path.basename(outs[".mp4"]), "sha256": sha256_file(outs[".mp4"])},
                    "wav": {"file": os.path.basename(outs[".wav"]), "sha256": sha256_file(outs[".wav"])},
                    "cues": os.path.basename(outs[".cues.json"]), "mixReport": os.path.basename(outs[".report.json"]),
                    "pack": os.path.basename(pack_dir), **({"listener": os.path.basename(outs[".listener.json"])} if ".listener.json" in outs else {})},
        "perf": perf,
        "events": [_event_row(r, plan) for r in sorted(plan["records"].values(), key=lambda r: r["index"])],
        "cues": [_cue_row(c, statuses) for c in plan["cues"]],
        "sustainInstances": [_sus_row(s, statuses) for s in plan["sustains"]],
        "errors": [d.json() for d in errors],
        "warnings": [d.json() for d in warns],
    }
    diag["hints"] = hints(diag)
    with open(outs[".combat-sound.json"], "w", encoding="utf-8") as f:
        json.dump(diag, f, ensure_ascii=False, indent=1)
        f.write("\n")
    return diag


def _event_row(r, plan):
    row = {"index": r["index"], "tick": r["tick"], "type": r["type"], "frame": r["frame"], "status": r["status"]}
    for k in ("sub", "ability", "actor", "rule", "mergedInto", "suppressedBy"):
        if r.get(k) is not None:
            row[k] = r[k]
    if r["outcome"]:
        row["outcome"] = r["outcome"]
    return row


def _cue_row(c, statuses):
    row = {"id": f"c{c['lead']}", "preset": c["preset"], "frame": c["frame"], "seconds": round(c["t"], 6), "events": c["events"],
           "gain": c["gain"], "pitch": c["pitch"], "priority": c["priority"], "rate": c["rate"], "pos": c["pos"],
           "posSource": c["posSource"], "notes": c["notes"], "mixStatus": statuses.get(f"c{c['lead']}")}
    if "spatial" in c:
        row["spatial"] = c["spatial"]
    return row


def _sus_row(s, statuses):
    return {"id": f"s{s['event']}", "name": s["name"], "events": s["events"], "ticks": [s["t0Tick"], s["t1Tick"]],
            "seconds": [round(s["v0"], 6), round(s["v1"], 6)], "endKind": s["endKind"], "contractEnd": s["contractEnd"],
            "enteredMidway": s["enteredMidway"], "gain": round(s["gain"], 5), "file": s.get("file"),
            "mixStatus": statuses.get(f"s{s['event']}"), **({"spatial": s["spatial"]} if "spatial" in s else {})}
