"""FFmpeg / ffprobe 子进程封装：解码、探测、封装、流哈希。"""

import json
import shutil
import subprocess
from array import array

from .dsp import deinterleave


class ToolError(Exception):
    pass


def tool(name: str) -> str:
    p = shutil.which(name)
    if not p:
        raise ToolError(f"找不到 {name}，请安装 FFmpeg 并放到 PATH")
    return p


def _run(args, data: bytes | None = None) -> bytes:
    r = subprocess.run(args, input=data, capture_output=True)
    if r.returncode != 0:
        raise ToolError(r.stderr.decode("utf-8", "replace").strip()[-800:] or f"{args[0]} 退出码 {r.returncode}")
    return r.stdout


def ffmpeg_version() -> str:
    """逐字节复现只在同一 FFmpeg 构建（libvorbis / 原生 aac / vorbis 解码器）下成立，所以写进报告。"""
    return _run([tool("ffmpeg"), "-version"]).decode("utf-8", "replace").splitlines()[0]


def probe(path: str) -> dict:
    out = _run([tool("ffprobe"), "-v", "error", "-show_streams", "-show_format", "-of", "json", path])
    return json.loads(out)


def probe_bytes(data: bytes) -> dict:
    out = _run([tool("ffprobe"), "-v", "error", "-show_streams", "-of", "json", "-i", "pipe:0"], data)
    return json.loads(out)


def decode_audio_bytes(data: bytes):
    """解码任意 FFmpeg 能读的音频字节，保持原采样率与声道。返回 (rate, chans)。"""
    info = probe_bytes(data)
    streams = [s for s in info.get("streams", []) if s.get("codec_type") == "audio"]
    if not streams:
        raise ToolError("没有音频流")
    st = streams[0]
    rate = int(st["sample_rate"])
    nc = int(st["channels"])
    raw = _run([tool("ffmpeg"), "-v", "error", "-i", "pipe:0", "-map", "0:a:0", "-f", "f32le", "-acodec", "pcm_f32le", "-"], data)
    a = array("f")
    a.frombytes(raw[: len(raw) - len(raw) % 4])
    if any(v != v for v in a):
        raise ToolError("解码结果含 NaN")
    return rate, deinterleave(a, nc), st.get("codec_name")


def decode_track(path: str, rate: int, nc: int):
    """把容器里的第一条音轨解码成 f32 / 指定采样率与声道（遵从编辑列表，去掉编码器 priming）。"""
    raw = _run([tool("ffmpeg"), "-v", "error", "-i", path, "-map", "0:a:0", "-f", "f32le",
                "-acodec", "pcm_f32le", "-ar", str(rate), "-ac", str(nc), "-"])
    a = array("f")
    a.frombytes(raw[: len(raw) - len(raw) % 4])
    return deinterleave(a, nc)


def stream_hash(path: str, spec: str = "v:0") -> str:
    """不解码，按压缩包逐包算 sha256：两条流相同即证明视频未重编码。"""
    out = _run([tool("ffmpeg"), "-v", "error", "-i", path, "-map", f"0:{spec}", "-c", "copy",
                "-f", "streamhash", "-hash", "sha256", "-"])
    line = out.decode().strip().splitlines()[0]
    return line.split("SHA256=", 1)[-1]


def mux(video: str, wav: str, out: str, bitrate: str = "192k"):
    _run([tool("ffmpeg"), "-v", "error", "-y", "-i", video, "-i", wav,
          "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-c:a", "aac", "-b:a", bitrate,
          "-fflags", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "0", "-movflags", "+faststart",
          "-f", "mp4", out])


def encode_ogg(wav: str, out: str, quality: str = "5"):
    _run([tool("ffmpeg"), "-v", "error", "-y", "-i", wav, "-c:a", "libvorbis", "-q:a", quality,
          "-fflags", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "-1", "-f", "ogg", out])


def video_info(path: str) -> dict:
    info = probe(path)
    vs = [s for s in info["streams"] if s.get("codec_type") == "video"]
    aus = [s for s in info["streams"] if s.get("codec_type") == "audio"]
    others = [s for s in info["streams"] if s.get("codec_type") not in ("video", "audio")]
    if not vs:
        raise ToolError("输入视频没有视频流")
    v = vs[0]
    num, den = (int(x) for x in v.get("avg_frame_rate", v.get("r_frame_rate", "0/1")).split("/"))
    fps = num / den if den else 0.0
    frames = int(v["nb_frames"]) if v.get("nb_frames", "").isdigit() else None
    if frames and fps:
        duration = frames / fps
    else:
        duration = float(v.get("duration") or info["format"]["duration"])
    return {
        "codec": v.get("codec_name"), "width": v.get("width"), "height": v.get("height"),
        "fps": round(fps, 6), "frames": frames, "seconds": round(duration, 6),
        "videoStreams": len(vs), "audioStreams": len(aus), "otherStreams": len(others),
        "_duration": duration,
    }
