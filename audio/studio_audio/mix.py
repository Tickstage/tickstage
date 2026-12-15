"""编排：事件 → 选音 → 解码 → 变调/衰减/声像 → 叠加 → 限幅 → WAV/MP4 → 回读核对 → 报告。"""

import hashlib
import json
import math
import os
import shutil
import tempfile
from array import array

from . import TICK_RATE, VERSION, builtin, dsp, inputs, media
from .resources import IntegrityError, Library, VanillaIndex, diag, open_pack

PITCH_RANGE = (0.5, 2.0)        # 原版 SoundEngine 对音高的钳制（凭记忆，未对照客户端源码）
SERVER_RANGE_BASE = 16.0        # Paper World#playSound 下发半径 16·max(volume,1)（凭记忆）
FADE_MS = 5.0

APPROXIMATIONS = [
    "距离衰减按 OpenAL AL_LINEAR_DISTANCE：参考距离 0、滚降 1，最大距离 = max(实例音量,1)×attenuation_distance（默认 16）；公式凭记忆，未对照 1.21.11 客户端源码核实",
    "音量 = clamp(事件音量×条目音量×分类音量, 0, 1)×master；音高 = clamp(事件音高×条目音高, 0.5, 2)，以改变播放速率实现（时长随之改变）",
    "声像为等功率左右平移（中间各 −3 dB），只用声源相对听者的左右分量；没有 HRTF、前后/上下区分、多普勒、混响、遮挡",
    "声源与听者位置在发声那一 tick 取值后固定，不随播放期间的移动更新（原版跟随实体的声音会更新）",
    "立体声素材不做空间化、不做距离衰减（与 OpenAL 对多声道源的处理一致），只乘音量",
    "重采样为 Catmull-Rom 三次插值，无抗混叠滤波；原版 OpenAL Soft 的重采样器不同，高频细节会有差异",
    "选音复刻 WeighedSoundEvents（java.util.Random LCG + nextInt(总权重)）；但实机服务器每次下发随机种子，除非给出同一种子，否则实机选到哪个变体不可复现",
    "fxp 的服务器下发半径按 16×max(事件音量,1) 判断，以听者（相机）位置近似玩家位置",
    "限幅为前瞻峰值限幅器（攻击 5 ms、释放 80 ms），原版没有总线限幅，限幅生效时响度会与实机不同；报告给出削减量",
    "流式（stream: true）条目与普通条目同样整段解码；原版的流式播放、同时发声数上限（声道抢占）未模拟",
]


class Options:
    def __init__(self, **kw):
        self.input = kw.get("input")
        self.format = kw.get("format", "auto")
        self.effect = kw.get("effect")
        self.anchor = kw.get("anchor") or inputs.Anchor()
        self.default_ns = kw.get("default_ns", "minecraft")
        self.category = kw.get("category", "player")
        self.viewer = kw.get("viewer")
        self.packs = kw.get("packs") or []
        self.assets_root = kw.get("assets_root")
        self.asset_index = kw.get("asset_index")
        self.listener = kw.get("listener")  # None | Listener
        self.video = kw.get("video")
        self.duration_seconds = kw.get("duration_seconds")
        self.start_tick = kw.get("start_tick", 0.0)
        self.seed = kw.get("seed", 0)
        self.rate = kw.get("rate", 48000)
        self.ceiling_db = kw.get("ceiling_db", -1.0)
        self.volumes = kw.get("volumes") or {}
        self.allow_missing = kw.get("allow_missing", False)
        self.allow_outside = kw.get("allow_outside", False)
        self.server_range = kw.get("server_range", "auto")
        self.existing_audio = kw.get("existing_audio", "error")
        self.out_dir = kw.get("out_dir")
        self.name = kw.get("name", "mix")
        self.bitrate = kw.get("bitrate", "192k")
        self.replace = kw.get("replace", False)
        self.max_lag_ms = kw.get("max_lag_ms", 0.5)
        self.min_snr_db = kw.get("min_snr_db", 10.0)
        self.dry_run = kw.get("dry_run", False)
        self.no_listener = kw.get("no_listener", False)
        self.allow_silent = kw.get("allow_silent", False)
        self.builtin_synth = kw.get("builtin_synth", True)


class Listener:
    """静态位姿或相机关键帧（scene.md §3.3 语义：linear / step / smooth）。"""

    def __init__(self, keys, source):
        self.keys = sorted(keys, key=lambda k: k["tick"])
        self.source = source

    @classmethod
    def static(cls, eye, target, source="explicit"):
        return cls([{"tick": 0, "eye": list(eye), "target": list(target)}], source)

    @classmethod
    def from_file(cls, path):
        with open(path, "rb") as f:
            doc = json.loads(f.read().decode("utf-8-sig"))
        cam = None
        if isinstance(doc, dict):
            cam = doc.get("camera") or (doc.get("render") or {}).get("camera")
        if not isinstance(cam, dict) or "eye" not in cam or "target" not in cam:
            raise inputs.InputError("bad_camera", f"`{inputs.rel_display(path)}` 里没有 camera.eye/target 或 render.camera")
        keys = cam.get("keyframes") or [{"tick": 0, "eye": cam["eye"], "target": cam["target"]}]
        return cls([{"tick": k["tick"], "eye": k["eye"], "target": k["target"], "ease": k.get("ease", "linear")} for k in keys],
                   inputs.rel_display(path))

    def at(self, tick):
        ks = self.keys
        if tick <= ks[0]["tick"] or len(ks) == 1:
            return ks[0]["eye"], ks[0]["target"]
        for a, b in zip(ks, ks[1:]):
            if tick < b["tick"]:
                u = (tick - a["tick"]) / (b["tick"] - a["tick"])
                ease = a.get("ease", "linear")
                if ease == "step":
                    u = 0.0
                elif ease == "smooth":
                    u = u * u * (3 - 2 * u)
                return inputs.lerp(a["eye"], b["eye"], u), inputs.lerp(a["target"], b["target"], u)
        return ks[-1]["eye"], ks[-1]["target"]

    def as_json(self):
        return {"source": self.source, "keys": len(self.keys), "eye0": self.keys[0]["eye"], "target0": self.keys[0]["target"]}


def derive_seed(seed: int, key: str) -> int:
    h = hashlib.sha256(f"{seed}|{key}".encode()).digest()
    return int.from_bytes(h[:8], "big", signed=True)


def sha256_bytes(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def rnd(v, n=6):
    return None if v is None else (round(v, n) if isinstance(v, float) else v)


def run(o: Options):
    """返回 (report, exit_code)。exit 1 = 有错误（不落成品），0 = 成功。"""
    errors, warnings = [], []

    def add(d):
        (errors if d["severity"] == "error" else warnings).append(d)

    try:
        media.tool("ffmpeg"), media.tool("ffprobe")
    except media.ToolError as e:
        return fail([diag("error", "tool_missing", "", str(e))], []), 1

    try:
        cues, in_diags, auto_packs = inputs.load(o.input, o.format, anchor=o.anchor, default_ns=o.default_ns,
                                                 category=o.category, viewer=o.viewer, effect=o.effect)
    except inputs.InputError as e:
        return fail([diag("error", e.code, "", str(e))], []), 1
    except FileNotFoundError as e:
        return fail([diag("error", "input_not_found", "", str(e))], []), 1
    for d in in_diags:
        add(d)

    layers = []
    try:
        if o.assets_root or o.asset_index:
            if not (o.assets_root and o.asset_index):
                raise inputs.InputError("usage", "--assets-root 与 --asset-index 必须同时给出")
            layers.append(VanillaIndex(o.assets_root, o.asset_index))
        for p in auto_packs + list(o.packs):
            layers.append(open_pack(p))
    except (FileNotFoundError, inputs.InputError) as e:
        return fail([diag("error", "resource_not_found", "", str(e))], []), 1
    # 内置合成只在没有显式本机原版时作为回退；给了原版就完全不用，保持原版试听的来源隔离
    vanilla = any(l.origin == "vanilla" for l in layers)
    fallback = builtin.BuiltinSynth() if o.builtin_synth and not vanilla else None
    lib = Library(layers, fallback)
    for d in lib.load_diags:
        add(d)

    video = None
    if o.video:
        if not os.path.isfile(o.video):
            return fail([diag("error", "input_not_found", "", f"视频 `{inputs.rel_display(o.video)}` 不存在")], []), 1
        try:
            video = media.video_info(o.video)
        except media.ToolError as e:
            return fail([diag("error", "video_unreadable", "", str(e))], []), 1
        if video["audioStreams"] and o.existing_audio == "error":
            add(diag("error", "video_has_audio", "", f"输入视频已有 {video['audioStreams']} 条音轨；用 --existing-audio replace 明确替换"))
        if video["videoStreams"] > 1 or video["otherStreams"]:
            add(diag("warning", "extra_streams_dropped", "", "输入还有其他视频/数据流，输出只保留第一条视频流"))

    positional = any(e.get("position") is not None for e in cues["events"] if "filtered" not in e)
    if positional and o.listener is None and not o.no_listener:
        add(diag("error", "missing_listener", "", "有带位置的声音事件，但没给听者：用 --camera-from、--listener-eye/--listener-target，或 --no-listener 明确按非空间化处理"))

    rate = o.rate
    if video:
        total = int(round(video["_duration"] * rate))
    elif o.duration_seconds is not None:
        total = int(round(o.duration_seconds * rate))
    else:
        total = None  # 由事件结束时刻决定

    bad_events = {d.get("event") for d in errors if d.get("event")}
    occurrences = {}
    cache = {}
    rendered = []
    records = []
    for e in cues["events"]:
        rec = {"id": e["id"], "pointer": e["pointer"], "tick": e.get("tick"), "sound": e.get("sound"),
               "category": e.get("category"), "volume": e.get("volume"), "pitch": e.get("pitch"),
               "position": e.get("position")}
        if e.get("stopTick") is not None:
            rec["stopTick"] = e["stopTick"]
        records.append(rec)
        if "filtered" in e:
            rec.update(status="filtered", reason=e["filtered"])
            continue
        if e["id"] in bad_events:
            rec["status"] = "error"
            continue
        r = render_event(e, rec, o, lib, cache, occurrences, rate, add)
        if r is not None:
            rendered.append((e, rec, r))

    synth_used = [r for r in records if (r.get("selected") or {}).get("synthetic")]
    if synth_used:
        keys = sorted({r["sound"] for r in synth_used})
        add(diag("warning", "builtin_synth_preview", "",
                 f"{len(synth_used)} 个事件（{', '.join(keys)}）没有任何资源层定义，用内置原创合成音试听；"
                 "资源键不变，这不是原版声音。要听真实声音请用 --pack 提供资源包，或显式给出本机 assets"))

    if total is None:
        ends = [r[2]["start"] + len(r[2]["chans"][0]) for r in rendered]
        total = max([0] + ends)
        if total == 0 and not errors:
            add(diag("error", "nothing_to_render", "", "没有可渲染的事件，且没有给 --video 或 --duration-seconds"))
            total = 1

    L = array("d", bytes(8 * total))
    R = array("d", bytes(8 * total))
    fade = int(rate * FADE_MS / 1000)
    for e, rec, r in rendered:
        start = r["start"]
        n = len(r["chans"][0])
        end = start + n
        rec["timing"] = {"startSample": start, "startSeconds": rnd(start / rate), "endSeconds": rnd(end / rate),
                         "durationSeconds": rnd(n / rate)}
        if video and video["fps"]:
            rec["timing"]["videoFrame"] = int(math.floor(start / rate * video["fps"] + 1e-6))
        if end <= 0 or start >= total:
            sev = "warning" if o.allow_outside else "error"
            add(diag(sev, "event_outside_video", e["pointer"],
                     f"事件 {e['id']}（tick {e['tick']}）完全落在输出时长 {total / rate:.3f}s 之外", event=e["id"]))
            rec["status"] = "omitted" if o.allow_outside else "error"
            continue
        fi = fade if start < 0 else 0
        fo = fade if (end > total or r["stopped"]) else 0
        if r["stereo"]:
            span = dsp.add_into(L, r["chans"][0], start, r["gain"], fi, fo)
            dsp.add_into(R, r["chans"][1], start, r["gain"], fi, fo)
        else:
            gl, gr = dsp.pan_gains(r["pan"])
            span = dsp.add_into(L, r["chans"][0], start, r["gain"] * gl, fi, fo)
            dsp.add_into(R, r["chans"][0], start, r["gain"] * gr, fi, fo)
        if fi or fo:
            cut = []
            if fi:
                cut.append(f"开头 {span[0] / rate:.3f}s 在视频开始之前")
            if r["stopped"]:
                cut.append(f"在 stopTick {e['stopTick']} 提前停止，截掉 {r['stopped'] / rate:.3f}s")
            if end > total:
                cut.append(f"末尾 {(n - span[1]) / rate:.3f}s 超出视频结尾")
            add(diag("warning", "truncated", e["pointer"], f"事件 {e['id']} 被截断：" + "，".join(cut) + "（截断处 5 ms 淡入/淡出）", event=e["id"]))
            rec["status"] = "truncated"
            rec["truncated"] = {"headSeconds": rnd(span[0] / rate), "tailSeconds": rnd((n - span[1]) / rate)}
            if r["stopped"]:
                rec["truncated"]["stopTick"] = e["stopTick"]
                rec["truncated"]["stoppedSeconds"] = rnd(r["stopped"] / rate)
        else:
            rec["status"] = "mixed"

    (L, R), lim = dsp.limit([L, R], rate, o.ceiling_db)
    audible = sum(1 for r in records if r.get("status") in ("mixed", "truncated"))
    if audible == 0 and not errors:
        sev = "warning" if o.allow_silent else "error"
        add(diag(sev, "nothing_audible", "", f"{len(records)} 个声音事件里没有一个混进成品（输出将是静音）；确实需要静音成品时加 --allow-silent"))

    summary = {"input": len(records)}
    for k in ("mixed", "truncated", "filtered", "inaudible", "omitted", "error"):
        summary[k] = sum(1 for r in records if r.get("status") == k)
    missing_status = [r["id"] for r in records if "status" not in r]
    if missing_status:  # 守恒检查：每个输入事件必须有归宿
        add(diag("error", "internal_unaccounted", "", f"事件 {missing_status} 没有结论"))
    summary["accounted"] = sum(summary[k] for k in ("mixed", "truncated", "filtered", "inaudible", "omitted", "error")) == len(records)

    report = {
        "format": "studio-audio-report", "formatVersion": 1, "ok": False,
        "tool": {"name": "studio-audio", "version": VERSION, "ffmpeg": media.ffmpeg_version()},
        "source": cues["source"],
        "video": None if not video else {"file": inputs.rel_display(o.video), "sha256": inputs.sha256_file(o.video),
                                         **{k: v for k, v in video.items() if not k.startswith("_")}},
        "params": {"seed": o.seed, "sampleRate": rate, "channels": 2, "startTick": o.start_tick, "tickRate": TICK_RATE,
                   "ceilingDbfs": o.ceiling_db, "volumes": o.volumes, "defaultNamespace": o.default_ns,
                   "serverRange": o.server_range, "allowMissing": o.allow_missing, "allowOutside": o.allow_outside, "allowSilent": o.allow_silent,
                   "listener": None if o.listener is None else o.listener.as_json(),
                   "anchor": o.anchor.as_json(), "viewer": cues.get("viewer")},
        "resources": [{"layer": l.label, "origin": l.origin} for l in layers],
        "summary": summary,
        "events": records,
        "mix": {"frames": total, "seconds": rnd(total / rate), "limiter": lim},
        "approximations": APPROXIMATIONS,
    }
    if not o.builtin_synth:
        report["params"]["builtinSynth"] = "off"
    if synth_used:  # 只在真的用到时出现，未用内置合成的报告与以前一致
        report["tool"]["builtinSynth"] = builtin.LABEL
        report["resources"].append({"layer": builtin.LABEL, "origin": builtin.ORIGIN, "synthetic": True})
        report["builtinSynth"] = {"catalog": builtin.CATALOG_ID, "version": builtin.CATALOG_VERSION, "label": builtin.LABEL,
                                  "events": [r["id"] for r in synth_used], "keys": sorted({r["sound"] for r in synth_used}),
                                  "resourceKeysUnchanged": True, "note": builtin.NOTE}
        report["approximations"] = APPROXIMATIONS + [builtin.APPROXIMATION]

    if errors or o.dry_run:
        report["errors"], report["warnings"] = errors, warnings
        report["ok"] = not errors
        return report, (1 if errors else 0)

    out_dir = o.out_dir
    os.makedirs(out_dir, exist_ok=True)
    finals = {"wav": os.path.join(out_dir, f"{o.name}.wav"), "report": os.path.join(out_dir, f"{o.name}.report.json")}
    if video:
        finals["mp4"] = os.path.join(out_dir, f"{o.name}.mp4")
    for p in finals.values():
        if o.video and os.path.abspath(p) == os.path.abspath(o.video):
            return fail([diag("error", "output_overwrites_input", "", "输出会覆盖输入视频")], warnings), 1
        if os.path.exists(p) and not o.replace:
            return fail([diag("error", "output_exists", "", f"`{inputs.rel_display(p)}` 已存在；加 --replace 覆盖")], warnings), 1

    tmp = tempfile.mkdtemp(prefix=".studio-audio-", dir=out_dir)
    try:
        wav_tmp = os.path.join(tmp, "mix.wav")
        dsp.write_wav(wav_tmp, [L, R], rate)
        verify = {}
        rr, back = dsp.read_wav16(wav_tmp)
        verify["wav"] = {"ok": rr == rate and len(back) == 2 and len(back[0]) == total, "frames": len(back[0]), "sampleRate": rr}
        if not verify["wav"]["ok"]:
            add(diag("error", "verify_wav", "", "WAV 回读的采样率/声道/长度不符"))
        outputs = {"wav": {"file": inputs.rel_display(finals["wav"]), "sha256": inputs.sha256_file(wav_tmp)}}
        if video:
            mp4_tmp = os.path.join(tmp, "mix.mp4")
            media.mux(o.video, wav_tmp, mp4_tmp, o.bitrate)
            verify.update(verify_mp4(o, video, mp4_tmp, back, rate, [r for _, _, r in rendered], add))
            outputs["mp4"] = {"file": inputs.rel_display(finals["mp4"]), "sha256": inputs.sha256_file(mp4_tmp)}
        report["verify"] = verify
        report["outputs"] = outputs
        report["errors"], report["warnings"] = errors, warnings
        report["ok"] = not errors
        if errors:
            return report, 1
        os.replace(wav_tmp, finals["wav"])
        if video:
            os.replace(mp4_tmp, finals["mp4"])
        report["outputs"]["report"] = {"file": inputs.rel_display(finals["report"])}
        with open(finals["report"], "w", encoding="utf-8") as f:
            json.dump(report, f, ensure_ascii=False, indent=2)
            f.write("\n")
        return report, 0
    except media.ToolError as e:
        add(diag("error", "ffmpeg_failed", "", str(e)))
        report["errors"], report["warnings"], report["ok"] = errors, warnings, False
        return report, 1
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def unknown_message(key, lib):
    msg = f"声音事件 `{key}` 在任何资源层的 sounds.json 里都没有"
    if lib.fallback is None:
        return msg
    msg += f"，内置合成试听目录（{len(builtin.CATALOG)} 个常用键）也没有收录，不会用别的声音代替。"
    hint = builtin.suggest(key)
    if hint:
        msg += f"目录里最接近的是 `{hint}`（仅供参考：若不是误拼，它也可能是有效但未收录的事件）。"
    return msg + "要用这个声音请用 --pack 提供资源包，或显式给出本机 assets（--assets-root/--asset-index）"


def fail(errors, warnings):
    return {"format": "studio-audio-report", "formatVersion": 1, "ok": False, "errors": errors, "warnings": warnings}


def render_event(e, rec, o, lib, cache, occurrences, rate, add):
    key = e["sound"]
    ptr = e["pointer"]
    # 严格检查：事件可能选到的每个文件都要存在（原版加载时会静默丢掉缺失文件，这里不允许）
    if key in lib.events:
        missing = False
        for ent in lib.all_files(key):
            if "file" not in ent and not ent.get("missing"):
                try:
                    layer, rel, data = lib.find_file(ent["name"])
                except IntegrityError as ex:
                    layer, rel, data = None, None, None
                    ent["integrity"] = str(ex)
                if data is None:
                    ent["missing"] = rel or ent["name"]
                    if o.allow_missing:
                        ent["weight"] = 0  # 等价于原版加载时丢弃该条目
                else:
                    ent["file"] = (layer, rel, data)
            if ent.get("missing"):
                missing = True
                sev = "warning" if o.allow_missing else "error"
                if ent.get("integrity"):
                    add(diag(sev, "asset_integrity", ptr, ent["integrity"], event=e["id"]))
                else:
                    add(diag(sev, "missing_sound_file", ptr,
                             f"`{key}` 的条目 `{ent['name']}`（声明于 {ent['declaredIn']}）找不到 assets/{ent['missing']}", event=e["id"]))
        if missing and not o.allow_missing:
            rec["status"] = "error"
            return None
    k = f"{e.get('tick')}|{key}"
    n = occurrences.get(k, 0)
    occurrences[k] = n + 1
    seed = e["seed"] if e.get("seed") is not None else derive_seed(o.seed, f"{k}|{n}")
    chain, err = lib.select(key, dsp.JavaRandom(seed))
    rec["seed"] = seed
    if err:
        code, what = err
        msg = {"unknown_sound_event": unknown_message(what, lib),
               "empty_sound_event": f"声音事件 `{what}` 没有可选条目（或全部缺失）",
               "sound_event_cycle": f"type:event 引用成环：{what}"}[code]
        sev = "warning" if (o.allow_missing and code != "sound_event_cycle") else "error"
        extra = {}
        if code == "unknown_sound_event" and lib.fallback is not None and builtin.suggest(what):
            extra["suggestion"] = builtin.suggest(what)
        add(diag(sev, code, ptr, msg, event=e["id"], **extra))
        rec["status"] = "omitted" if sev == "warning" else "error"
        return None
    ent = chain[-1]
    layer, rel, data = ent["file"]
    rec["selected"] = {"via": [c["name"] for c in chain[:-1]], "name": ent["name"], "weight": ent["weight"],
                       "entryVolume": ent["volume"], "entryPitch": ent["pitch"],
                       "attenuationDistance": ent["attenuation_distance"], "stream": ent["stream"],
                       "declaredIn": ent["declaredIn"], "file": layer.ref(rel), "sha1": hashlib.sha1(data).hexdigest()}
    if layer is lib.fallback:
        _, sns, spath, _ = rel.split("/")
        rec["selected"]["synthetic"] = {"label": builtin.LABEL, "recipe": rec["selected"]["file"]["recipe"],
                                        "resourceKey": key, "synthKey": f"{sns}:{spath}", "note": builtin.NOTE}
    ck = (layer.label, rel)
    if ck not in cache:
        try:
            cache[ck] = media.decode_audio_bytes(data)
        except media.ToolError as ex:
            cache[ck] = ex
    dec = cache[ck]
    if isinstance(dec, Exception):
        add(diag("error", "decode_failed", ptr, f"解码 {layer.label}:assets/{rel} 失败：{dec}", event=e["id"]))
        rec["status"] = "error"
        return None
    src_rate, chans, codec = dec
    if len(chans[0]) == 0:
        add(diag("error", "decode_failed", ptr, f"{layer.label}:assets/{rel} 解码后为空", event=e["id"]))
        rec["status"] = "error"
        return None
    stereo = len(chans) >= 2
    if len(chans) > 2:
        chans = chans[:2]
        add(diag("warning", "downmix", ptr, "多于 2 声道的素材只取前两个声道", event=e["id"]))
    rec["decoded"] = {"codec": codec, "sampleRate": src_rate, "channels": len(chans), "seconds": rnd(len(chans[0]) / src_rate)}

    inst_vol = e["volume"] * ent["volume"]
    inst_pitch = e["pitch"] * ent["pitch"]
    pitch = min(PITCH_RANGE[1], max(PITCH_RANGE[0], inst_pitch))
    if pitch != inst_pitch:
        add(diag("warning", "pitch_clamped", ptr, f"音高 {inst_pitch:.4g} 被钳到 {pitch}", event=e["id"]))
    cat = o.volumes.get(e["category"], 1.0)
    vol = min(1.0, max(0.0, inst_vol * cat)) * o.volumes.get("master", 1.0)
    att, pan, dist, maxd = 1.0, 0.0, None, None
    pos = e.get("position")
    if pos is not None and o.listener is not None:
        eye, target = o.listener.at(e["tick"])
        dist = dsp.norm(dsp.sub(pos, eye))
        if not stereo:
            maxd = max(inst_vol, 1.0) * ent["attenuation_distance"]
            att = dsp.linear_attenuation(dist, maxd)
            pan = dsp.pan_of(eye, target, pos)
        if e.get("serverRange") and o.server_range == "auto":
            sr = SERVER_RANGE_BASE * max(e["volume"], 1.0)
            if dist > sr:
                att = 0.0
                rec["inaudibleReason"] = f"听者距离 {dist:.2f} 超出服务器下发半径 {sr:.1f}"
    if vol <= 0.0:
        rec["inaudibleReason"] = f"音量为 0（事件 {e['volume']} × 条目 {ent['volume']} × 分类 {cat} × master {o.volumes.get('master', 1.0)}）"
    if att <= 0.0 or vol <= 0.0:
        if "inaudibleReason" not in rec:
            rec["inaudibleReason"] = f"听者距离 {dist:.2f} ≥ 衰减距离 {maxd}"
        add(diag("warning", "inaudible", ptr, f"事件 {e['id']} 听不到：{rec['inaudibleReason']}", event=e["id"]))
        rec["status"] = "inaudible"
        rec["spatial"] = {"distance": rnd(dist), "maxDistance": maxd}
        return None
    gain = vol * att
    rec["applied"] = {"pitch": rnd(pitch), "volume": rnd(vol), "attenuation": rnd(att), "gain": rnd(gain)}
    rec["spatial"] = {"mode": "stereo-passthrough" if stereo else ("positional" if (pos is not None and o.listener) else "centered"),
                      "distance": rnd(dist), "maxDistance": maxd, "pan": rnd(pan)}
    out = dsp.resample(chans, src_rate, pitch, rate)
    start = int(round((e["tick"] - o.start_tick) / TICK_RATE * rate))
    stopped = 0
    if e.get("stopTick") is not None:
        # 提前停止（打断 / 层结束 / 循环回绕）：从 stopTick 起截掉尾部，截断处 5 ms 淡出
        keep = max(0, int(round((e["stopTick"] - o.start_tick) / TICK_RATE * rate)) - start)
        if keep < len(out[0]):
            stopped = len(out[0]) - keep
            out = [c[:keep] for c in out]
        if keep == 0:
            add(diag("warning", "stopped_before_start", ptr, f"事件 {e['id']} 的 stopTick 与起点重合，没有可播放的部分", event=e["id"]))
            rec["status"] = "omitted"
            return None
    return {"chans": out, "start": start, "gain": gain, "pan": pan, "stereo": stereo, "stopped": stopped}


def verify_mp4(o, video, mp4, master, rate, rendered, add):
    v = {}
    info = media.probe(mp4)
    vs = [s for s in info["streams"] if s["codec_type"] == "video"]
    aus = [s for s in info["streams"] if s["codec_type"] == "audio"]
    tracks_ok = (len(vs) == 1 and len(aus) == 1 and vs[0]["codec_name"] == video["codec"]
                 and (video["frames"] is None or int(vs[0].get("nb_frames", -1)) == video["frames"])
                 and aus[0]["codec_name"] == "aac" and int(aus[0]["sample_rate"]) == rate and int(aus[0]["channels"]) == 2)
    v["tracks"] = {"ok": tracks_ok, "video": {"codec": vs[0]["codec_name"] if vs else None, "frames": vs[0].get("nb_frames") if vs else None},
                   "audio": {"codec": aus[0]["codec_name"] if aus else None, "sampleRate": aus[0].get("sample_rate") if aus else None,
                             "channels": aus[0].get("channels") if aus else None, "seconds": aus[0].get("duration") if aus else None}}
    if not tracks_ok:
        add(diag("error", "verify_tracks", "", "输出 MP4 的轨道不是 1 视频（原编码、原帧数）+ 1 AAC 立体声"))
    hi, ho = media.stream_hash(o.video, "v:0"), media.stream_hash(mp4, "v:0")
    v["videoCopy"] = {"ok": hi == ho, "inputSha256": hi, "outputSha256": ho}
    if hi != ho:
        add(diag("error", "verify_video_reencoded", "", "输出视频流的压缩包哈希与输入不同（视频被重编码或改动）"))

    dec = media.decode_track(mp4, rate, 2)
    n_master, n_dec = len(master[0]), len(dec[0])
    tol = 1024
    v["duration"] = {"ok": abs(n_dec - n_master) <= tol, "expectedFrames": n_master, "decodedFrames": n_dec,
                     "diffMs": rnd((n_dec - n_master) / rate * 1000, 3), "videoSeconds": video["seconds"]}
    if not v["duration"]["ok"]:
        add(diag("error", "verify_duration", "", f"解码后音轨 {n_dec} 帧，期望 {n_master}±{tol}"))
    lag, corr = estimate_lag(master, dec, rendered, rate)
    snr = snr_db(master, dec, lag)
    max_lag = o.max_lag_ms * rate / 1000
    v["alignment"] = {"ok": lag is None or (abs(lag) <= max_lag and corr >= 0.9), "lagSamples": lag,
                      "lagMs": None if lag is None else rnd(lag / rate * 1000, 3), "correlation": rnd(corr, 4),
                      "toleranceMs": o.max_lag_ms}
    if not v["alignment"]["ok"]:
        add(diag("error", "verify_alignment", "", f"解码音轨相对母带偏移 {lag} 采样（相关 {corr:.3f}），超出 ±{o.max_lag_ms} ms"))
    env = envelope_check(master, dec, lag or 0, rate)
    v["decode"] = {"ok": (snr is None or snr >= o.min_snr_db) and env["ok"], "snrDb": rnd(snr, 2), "minSnrDb": o.min_snr_db, **env}
    if not v["decode"]["ok"]:
        add(diag("error", "verify_decode", "",
                 f"AAC 回读与母带不符：SNR {snr} dB（下限 {o.min_snr_db}），响度包络 {env}"))
    return v


def envelope_check(master, dec, lag, rate, win_ms=10.0, floor_db=-45.0, drop_db=6.0):
    """10 ms 窗 RMS 包络：母带有声（>floor）的每个窗，回读不得低于母带 drop_db 以上——防止静默漏音。"""
    w = int(rate * win_ms / 1000)
    n = len(master[0])
    worst, worst_at, active, drops = 0.0, None, 0, 0
    e_m = e_d = 0.0
    for s in range(0, n - w + 1, w):
        pm = pd = 0.0
        for c in range(2):
            m = master[c][s:s + w]
            d = dec[c][max(0, s + lag):max(0, s + lag) + w]
            pm += sum(x * x for x in m)
            pd += sum(x * x for x in d)
        e_m += pm
        e_d += pd
        rm = math.sqrt(pm / (2 * w))
        if rm <= 10 ** (floor_db / 20):
            continue
        active += 1
        diff = dsp.db(math.sqrt(pd / (2 * w)) or 1e-12) - dsp.db(rm)
        if diff < worst:
            worst, worst_at = diff, s
        if diff < -drop_db:
            drops += 1
    energy = None if e_m <= 0 else 10 * math.log10(max(e_d, 1e-20) / e_m)
    ok = drops == 0 and (energy is None or abs(energy) <= 1.0)
    return {"envelopeOk": ok, "activeWindows": active, "dropWindows": drops, "worstWindowDb": rnd(worst, 2),
            "worstWindowSeconds": None if worst_at is None else rnd(worst_at / rate, 3),
            "energyDiffDb": rnd(energy, 3), "windowMs": win_ms, "floorDbfs": floor_db, "maxDropDb": drop_db, "ok": ok}


def estimate_lag(master, dec, rendered, rate, win=4096, search=1100):
    """以第一个有声起音为中心取窗（含起音前的静音，避免周期信号的整周期歧义），
    对 ±search 采样做归一化互相关；相关度并列时取 |lag| 最小者。"""
    m = array("d", map(lambda a, b: a + b, master[0], master[1]))
    d = array("d", map(lambda a, b: a + b, dec[0], dec[1]))
    n = len(m)
    if n == 0:
        return None, 1.0
    onset = None
    for s in sorted(max(0, r["start"]) for r in rendered if r["start"] < n):
        if sum(x * x for x in m[s:s + 256]) > 1e-8:
            onset = s
            break
    if onset is None:
        return None, 1.0
    half = win // 2
    zeros = array("d", bytes(8 * (half + search)))
    mp = zeros + m + zeros
    dp = zeros + d + zeros + array("d", bytes(8 * max(0, n - len(d))))
    a0 = onset + len(zeros) - half
    seg = mp[a0:a0 + win]
    e1 = math.sqrt(sum(x * x for x in seg))
    top, top_lag = -2.0, 0
    for lag in sorted(range(-search, search + 1), key=lambda k: (abs(k), k)):
        part = dp[a0 + lag:a0 + lag + win]
        e2 = math.sqrt(sum(y * y for y in part)) or 1e-12
        c = sum(map(lambda x, y: x * y, seg, part)) / (e1 * e2)
        if c > top + 1e-6:
            top, top_lag = c, lag
    return top_lag, top


def snr_db(master, dec, lag):
    if lag is None:
        return None
    sig = noise = 0.0
    for c in range(2):
        m, d = master[c], dec[c]
        n = len(m)
        for i in range(n):
            j = i + lag
            y = d[j] if 0 <= j < len(d) else 0.0
            sig += m[i] * m[i]
            noise += (y - m[i]) ** 2
    if sig <= 0:
        return None
    return 10 * math.log10(sig / max(noise, 1e-20))
