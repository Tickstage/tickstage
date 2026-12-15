"""输入加载与"回放 ↔ 导演报告 ↔ 视频"对应性校验。任何一项不满足都早失败，不写文件。"""

import hashlib
import json
import math
import os
import re
import subprocess

from . import track
from .errors import Diag, Fail
from .timemap import RULES, TimeMap


def display_path(path):
    """报告里的路径：在当前目录下给相对路径，否则只给文件名（不泄漏本机绝对路径）。"""
    ap = os.path.abspath(path)
    cwd = os.getcwd()
    return os.path.relpath(ap, cwd) if ap.startswith(cwd + os.sep) else os.path.basename(ap)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def load_json(path, what):
    if not os.path.isfile(path):
        raise Fail([Diag("error", "input_not_found", what, f"{what} 文件不存在：{display_path(path)}")])
    try:
        with open(path, "rb") as f:
            raw = f.read()
        return json.loads(raw.decode("utf-8")), raw
    except UnicodeDecodeError as e:
        raise Fail([Diag("error", "bad_json", what, f"{what} 不是 UTF-8：{e}")])
    except json.JSONDecodeError as e:
        raise Fail([Diag("error", "bad_json", what, f"{what} JSON 无效：第 {e.lineno} 行第 {e.colno} 列：{e.msg}")])


def finite(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def check_replay(r):
    d = []
    if not isinstance(r, dict):
        raise Fail([Diag("error", "wrong_type", "replay", "回放必须是 JSON 对象")])
    if r.get("format") != "studio.replay":
        d.append(Diag("error", "unsupported_format", "replay/format", f"需要 studio.replay，实际 {r.get('format')!r}"))
    if r.get("version") != 1:
        d.append(Diag("error", "unsupported_version", "replay/version", f"只认识 studio.replay 主版本 1，实际 {r.get('version')!r}（合同 §7.5：读取方必须拒绝不认识的主版本）"))
    if r.get("tickRate", 20) != 20 and not finite(r.get("tickRate")):
        d.append(Diag("error", "invalid_value", "replay/tickRate", "tickRate 必须是正数"))
    for k in ("actors", "frames", "events"):
        if not isinstance(r.get(k), list):
            d.append(Diag("error", "missing_field", f"replay/{k}", f"回放缺少数组 {k}"))
    if d:
        raise Fail(d)
    for i, e in enumerate(r["events"]):
        if not isinstance(e, dict) or not finite(e.get("tick")) or not isinstance(e.get("type"), str):
            d.append(Diag("error", "invalid_event", f"replay/events/{i}", "事件必须是带有限 tick 与字符串 type 的对象"))
            if len(d) > 20:
                break
    prev = -math.inf
    for i, e in enumerate(r["events"]):
        if isinstance(e, dict) and finite(e.get("tick")):
            if e["tick"] < prev:
                d.append(Diag("error", "unsorted_events", f"replay/events/{i}",
                              "回放事件未按 tick 排序（合同 §7.3 要求按 (tick, 发生顺序) 排序）；导演报告的事件索引将无法对应"))
                break
            prev = e["tick"]
    if d:
        raise Fail(d)


def check_report(rep):
    d = []
    if not isinstance(rep, dict) or rep.get("format") != "studio.director.report":
        raise Fail([Diag("error", "unsupported_format", "report/format", "需要 studio-director 的 <id>.report.json（format = studio.director.report）")])
    if rep.get("version") != 1:
        d.append(Diag("error", "unsupported_version", "report/version", f"只支持 studio.director.report v1，实际 {rep.get('version')!r}"))
    for k, sub in (("range", ("fromTick", "toTick")), ("timeMap", ("fps", "frames", "segments")), ("video", ("frames", "fps", "width", "height"))):
        v = rep.get(k)
        if not isinstance(v, dict):
            d.append(Diag("error", "missing_field", f"report/{k}", f"报告缺少 {k}"))
            continue
        for s in sub:
            if s not in v:
                d.append(Diag("error", "missing_field", f"report/{k}/{s}", f"报告缺少 {k}.{s}"))
    if not isinstance(rep.get("events"), list):
        d.append(Diag("error", "missing_field", "report/events", "报告缺少 events"))
    if not isinstance(rep.get("inputs", {}).get("replay", {}).get("sha256"), str):
        d.append(Diag("error", "missing_field", "report/inputs/replay/sha256", "报告没有记录回放的 sha256，无法证明对应"))
    if d:
        raise Fail(d)


PSNR_MIN = 20.0  # 同一份视频与其关键帧 PNG 实测约 29 dB（h264 有损）；不同机位约 13 dB


def keyframe_spotcheck(report, report_path, video_path, limit=3):
    """旧报告的补充校验：报告旁的封面/关键帧 PNG 是渲染时的原始帧，与视频对应帧比 PSNR。"""
    base = os.path.dirname(os.path.abspath(report_path))
    cands = []
    cov = report.get("cover") or {}
    if isinstance(cov.get("file"), str) and isinstance(cov.get("frame"), int):
        cands.append((cov["frame"], cov["file"]))
    kfs = [k for k in report.get("keyframes") or [] if isinstance(k, dict) and isinstance(k.get("file"), str) and isinstance(k.get("frame"), int)]
    if kfs:
        cands += [(kfs[0]["frame"], kfs[0]["file"]), (kfs[-1]["frame"], kfs[-1]["file"])]
    seen, picks = set(), []
    for f, rel in cands:
        p = os.path.join(base, rel)
        if f not in seen and os.path.isfile(p):
            seen.add(f)
            picks.append((f, p))
    out = {"checked": 0, "mismatched": 0, "psnr": [], "frames": [], "thresholdDb": PSNR_MIN}
    for f, p in picks[:limit]:
        r = subprocess.run(["ffmpeg", "-nostdin", "-v", "info", "-i", video_path, "-i", p, "-filter_complex",
                            f"[0:v]select='eq(n\\,{f})',format=rgb24[a];[1:v]format=rgb24[b];[a][b]psnr", "-frames:v", "1", "-f", "null", "-"],
                           capture_output=True)
        m = re.search(r"PSNR .*?average:([0-9.]+|inf)", r.stderr.decode(errors="replace"))
        if not m:
            continue
        v = 99.0 if m.group(1) == "inf" else round(float(m.group(1)), 2)
        out["checked"] += 1
        out["psnr"].append(v)
        out["frames"].append(f)
        out["mismatched"] += v < PSNR_MIN
    return out


def probe_video(path):
    try:
        out = subprocess.run(["ffprobe", "-v", "error", "-count_packets", "-show_entries",
                              "stream=index,codec_type,codec_name,width,height,avg_frame_rate,r_frame_rate,nb_frames,nb_read_packets,start_time",
                              "-of", "json", path], capture_output=True, check=True).stdout
    except FileNotFoundError:
        raise Fail([Diag("error", "tool_missing", "ffprobe", "找不到 ffprobe")])
    except subprocess.CalledProcessError as e:
        raise Fail([Diag("error", "video_unreadable", "video", f"ffprobe 读不了视频：{e.stderr.decode(errors='replace')[-300:]}")])
    return json.loads(out)


class Inputs:
    """校验通过的一组输入。"""

    def __init__(self, replay_path, report_path, video_path, require_video_hash=False):
        self.replay_path, self.report_path = replay_path, report_path
        self.require_video_hash = require_video_hash
        self.warnings = []  # 不阻断、但必须让调用方看见的问题（例如旧报告只能弱校验视频）
        self.replay, raw = load_json(replay_path, "replay")
        self.replay_sha = hashlib.sha256(raw).hexdigest()
        self.report, _ = load_json(report_path, "report")
        self.report_sha = sha256_file(report_path)
        check_report(self.report)
        check_replay(self.replay)
        rep = self.report
        if video_path is None:
            vp = rep["video"].get("path")
            if not isinstance(vp, str):
                raise Fail([Diag("error", "missing_field", "report/video/path", "报告没有视频文件名，请用 --video 指定")])
            video_path = os.path.join(os.path.dirname(os.path.abspath(report_path)), vp)
        self.video_path = video_path
        if not os.path.isfile(video_path):
            raise Fail([Diag("error", "input_not_found", "video", f"视频不存在：{display_path(video_path)}")])
        self.correspondence = self._correspond()
        self.track = track.decode(self.report, self.timemap.frames)
        if self.track is not None:
            self.correspondence["listenerTrack"] = self.track.summary()

    def _correspond(self):
        rep, r = self.report, self.replay
        d = []
        corr = {}
        want = rep["inputs"]["replay"]["sha256"]
        corr["replaySha256"] = self.replay_sha
        corr["reportReplaySha256"] = want
        corr["replayHashMatch"] = want == self.replay_sha
        if not corr["replayHashMatch"]:
            d.append(Diag("error", "replay_report_mismatch", "report/inputs/replay/sha256",
                          f"导演报告记录的回放 sha256 {want[:12]}… 与给出的回放 {self.replay_sha[:12]}… 不同：这份报告/视频不是用这份回放渲染的"))
        rid = rep.get("replay", {}).get("id")
        if rid is not None and rid != r.get("id"):
            d.append(Diag("error", "replay_report_mismatch", "report/replay/id", f"报告的回放 id {rid!r} ≠ 回放 {r.get('id')!r}"))
        tick_rate = float(r.get("tickRate", 20))
        if tick_rate != 20.0:
            d.append(Diag("error", "unsupported_tick_rate", "replay/tickRate", "studio-audio 时间轴固定 20 tick/s，这里只支持 tickRate 20 的回放"))
        # 导演层的帧序列规则有过演进（见 timemap.RULES）：按报告的帧数与逐事件 frame 选出唯一能复现的那一版
        cands = [TimeMap(rep["range"]["fromTick"], rep["range"]["toTick"], rep["timeMap"]["fps"], tick_rate, rep["timeMap"]["segments"], rule)
                 for rule in RULES]

        def fits(t):
            return t.frames == rep["timeMap"]["frames"] and all(
                isinstance(x, dict) and t.frame_of(float(x.get("tick", -1))) == x.get("frame") for x in rep["events"])
        tm = next((t for t in cands if fits(t)), cands[0])
        self.timemap = tm
        corr["timeMap"] = {"frames": tm.frames, "reportFrames": rep["timeMap"]["frames"], "fps": tm.fps, "rule": tm.rule,
                           "rangeTicks": [tm.from_tick, tm.to_tick], "slowSegments": len(tm.segments)}
        if tm.frames != rep["timeMap"]["frames"]:
            d.append(Diag("error", "timemap_mismatch", "report/timeMap/frames",
                          f"按报告的 range/segments 用已知规则 {list(RULES)} 复刻 TimeMap 得到 {[t.frames for t in cands]} 帧，报告是 {rep['timeMap']['frames']} 帧（导演层的 TimeMap 规则又变了，需要同步 timemap.py）"))
        # 报告事件 ↔ 回放事件逐条对应；报告 frame ↔ 复刻 TimeMap 逐条一致
        evs = r["events"]
        mism, frame_bad = [], []
        for k, re_ in enumerate(rep["events"]):
            i = re_.get("index")
            if not isinstance(i, int) or not 0 <= i < len(evs):
                mism.append(k)
                continue
            e = evs[i]
            if e.get("tick") != re_.get("tick") or e.get("type") != re_.get("type") or e.get("actor") != re_.get("actor") or e.get("ability") != re_.get("ability"):
                mism.append(k)
            if tm.frame_of(float(e["tick"])) != re_.get("frame"):
                frame_bad.append(k)
        in_range = [i for i, e in enumerate(evs) if tm.from_tick <= e["tick"] <= tm.to_tick]
        corr["events"] = {"reportEvents": len(rep["events"]), "replayEventsInRange": len(in_range),
                          "indexMismatches": len(mism), "frameMismatches": len(frame_bad)}
        if mism:
            d.append(Diag("error", "replay_report_mismatch", f"report/events/{mism[0]}",
                          f"{len(mism)} 个报告事件与回放 events[index] 的 tick/type/actor/ability 不一致"))
        if frame_bad:
            d.append(Diag("error", "timemap_mismatch", f"report/events/{frame_bad[0]}",
                          f"{len(frame_bad)} 个报告事件的 frame 与复刻 TimeMap 不一致"))
        if len(in_range) != len(rep["events"]) or (rep["events"] and [x.get("index") for x in rep["events"]] != in_range):
            d.append(Diag("error", "replay_report_mismatch", "report/events",
                          f"报告列出 {len(rep['events'])} 个区间内事件，回放在 [{tm.from_tick},{tm.to_tick}] 内有 {len(in_range)} 个"))
        self.in_range = in_range
        # 视频：报告不含视频哈希，只能核对帧数/帧率/分辨率（弱对应，如实写进报告）
        info = probe_video(self.video_path)
        vs = [s for s in info.get("streams", []) if s.get("codec_type") == "video"]
        aus = [s for s in info.get("streams", []) if s.get("codec_type") == "audio"]
        if len(vs) != 1:
            d.append(Diag("error", "video_unreadable", "video", f"视频应有 1 条视频流，实际 {len(vs)}"))
            raise Fail(d)
        v = vs[0]
        num, den = (int(x) for x in v.get("avg_frame_rate", "0/1").split("/"))
        fps = num / den if den else 0.0
        frames = int(v.get("nb_read_packets") or v.get("nb_frames") or 0)
        corr["video"] = {"file": display_path(self.video_path), "sha256": sha256_file(self.video_path), "frames": frames, "fps": fps,
                         "size": [v.get("width"), v.get("height")], "startTime": float(v.get("start_time") or 0.0),
                         "audioStreams": len(aus), "reportFrames": rep["video"]["frames"]}
        self._video_identity(corr["video"], d)
        if frames != rep["video"]["frames"] or frames != tm.frames:
            d.append(Diag("error", "video_report_mismatch", "video", f"视频 {frames} 帧，报告 video.frames {rep['video']['frames']}，TimeMap {tm.frames}"))
        if abs(fps - tm.fps) > 1e-6 or [v.get("width"), v.get("height")] != [rep["video"]["width"], rep["video"]["height"]]:
            d.append(Diag("error", "video_report_mismatch", "video", f"视频 {fps}fps {v.get('width')}x{v.get('height')} 与报告 {tm.fps}fps {rep['video']['width']}x{rep['video']['height']} 不符"))
        if abs(corr["video"]["startTime"]) > 1e-6:
            d.append(Diag("error", "video_start_offset", "video", f"视频流起点 {corr['video']['startTime']}s ≠ 0，帧时间将整体偏移"))
        if aus:
            d.append(Diag("error", "video_has_audio", "video", "输入视频已有音轨；本工具只给无声的导演成片配音，不覆盖既有音轨"))
        if d:
            raise Fail(d)
        return corr

    def _video_identity(self, cv, d):
        """新版导演报告记录了落盘 MP4 的 sha256：逐字节强校验。旧报告没有：弱校验 + 关键帧抽查 + 醒目警示。"""
        want = self.report["video"].get("sha256")
        cv["reportSha256"] = want
        if isinstance(want, str):
            cv["strength"] = "strong: sha256"
            cv["hashMatch"] = want == cv["sha256"]
            if not cv["hashMatch"]:
                d.append(Diag("error", "video_hash_mismatch", "report/video/sha256",
                              f"视频 sha256 {cv['sha256'][:12]}… 与导演报告记录的 {want[:12]}… 不同：这不是该报告渲染出的那份 MP4"
                              f"（帧数/帧率/分辨率相同也不行，可能是别的机位或重渲染的版本）"))
            return
        cv["hashMatch"] = None
        if self.require_video_hash:
            d.append(Diag("error", "video_hash_required", "report/video/sha256",
                          "要求强校验（--require-video-hash），但这份导演报告是旧版，没有记录 video.sha256：请用新版 studio-director 重新出片"))
            return
        spot = keyframe_spotcheck(self.report, self.report_path, self.video_path)
        cv["keyframeCheck"] = spot
        if spot["checked"] and spot["mismatched"] * 2 >= spot["checked"]:
            cv["strength"] = "weak+keyframes: 失败"
            d.append(Diag("error", "video_keyframe_mismatch", "video",
                          f"旧报告没有视频哈希；抽查报告旁的 {spot['checked']} 张关键帧 PNG，{spot['mismatched']} 张与视频对应帧明显不同"
                          f"（PSNR {spot['psnr']} dB < {PSNR_MIN}）：视频不是这份报告渲染的"))
            return
        cv["strength"] = ("weak+keyframes: 导演报告没有视频哈希，只核对了帧数、帧率、分辨率，并抽查 "
                          f"{spot['checked']} 张关键帧 PNG（PSNR {spot['psnr']} dB）") if spot["checked"] else \
            "weak: 导演报告没有视频哈希，只能核对帧数、帧率、分辨率；报告旁也没有可抽查的关键帧 PNG"
        self.warnings.append(Diag("warning", "video_weak_correspondence", "report/video/sha256",
                                  "旧版导演报告没有 video.sha256：同帧数、同帧率、同分辨率的另一份视频（例如别的机位）无法被逐字节排除。"
                                  + ("已用关键帧 PNG 抽查画面一致；" if spot["checked"] else "也没有关键帧 PNG 可抽查；")
                                  + "需要强校验请用新版 studio-director 重新出片，或加 --require-video-hash 让这种情况直接失败"))

    def recheck_video(self):
        """混音前再核一次：校验之后视频被替换也不能写出成品。"""
        now = sha256_file(self.video_path)
        if now != self.correspondence["video"]["sha256"]:
            raise Fail([Diag("error", "video_changed", "video", "视频在校验之后被改动或替换（sha256 变了），拒绝混音")])
