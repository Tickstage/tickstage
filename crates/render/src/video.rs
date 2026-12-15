//! 通过 ffmpeg 子进程把 RGBA 帧流式编码为 MP4（H.264）。
//! 帧经 stdin 管道逐帧写入，不在内存中保留整段视频。

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use crate::error::{RenderError, Result};
use crate::image::Image;

/// 视频编码器选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    /// macOS 上优先 VideoToolbox 硬编，探测失败依次回退到 libx264、mpeg4。
    Auto,
    /// `h264_videotoolbox`（仅 macOS）。
    VideoToolbox,
    /// `libx264`，可移植软件编码。
    Libx264,
    /// ffmpeg 内置 `mpeg4`，几乎所有 ffmpeg 构建都有，质量较低。
    Mpeg4,
}

impl VideoCodec {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::VideoToolbox => "h264_videotoolbox",
            Self::Libx264 => "libx264",
            Self::Mpeg4 => "mpeg4",
        }
    }
}

#[derive(Debug, Clone)]
pub struct VideoOptions {
    pub fps: u32,
    pub codec: VideoCodec,
    /// 目标码率（kbit/s）。`None` 时：硬编/mpeg4 按分辨率估算（720p30 约 4 Mbps），libx264 用 CRF 18。
    pub bitrate_kbps: Option<u32>,
    /// ffmpeg 路径。`None` 时读取 `STUDIO_FFMPEG` 环境变量，再退回 PATH 中的 `ffmpeg`。
    pub ffmpeg: Option<PathBuf>,
}

impl Default for VideoOptions {
    fn default() -> Self {
        Self {
            fps: 30,
            codec: VideoCodec::Auto,
            bitrate_kbps: None,
            ffmpeg: None,
        }
    }
}

/// 编码完成后的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    pub path: PathBuf,
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// 实际使用的编码器（不会是 `Auto`）。
    pub codec: VideoCodec,
}

/// 流式 MP4 编码器。先写到同目录临时文件，`finish` 成功后原子改名；失败或提前 drop 会删除临时文件并结束 ffmpeg。
pub struct VideoEncoder {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<String>>,
    tmp_path: PathBuf,
    path: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    frames: u64,
    codec: VideoCodec,
}

impl VideoEncoder {
    pub fn create(
        path: impl AsRef<Path>,
        width: u32,
        height: u32,
        options: &VideoOptions,
    ) -> Result<Self> {
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(RenderError::InvalidInput(format!(
                "H.264 需要正的偶数宽高，当前 {width}x{height}"
            )));
        }
        if options.fps == 0 || options.fps > 240 {
            return Err(RenderError::InvalidInput(format!(
                "fps 必须在 1..=240，当前 {}",
                options.fps
            )));
        }
        let ffmpeg = resolve_ffmpeg(options)?;
        let codec = resolve_codec(&ffmpeg, options.codec, width, height)?;
        let path = path.as_ref().to_path_buf();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "video.mp4".into());
        let tmp_path = path.with_file_name(format!(".{name}.{}.partial", std::process::id()));
        let mut cmd = encode_command(
            &ffmpeg,
            codec,
            width,
            height,
            options.fps,
            options.bitrate_kbps,
        );
        cmd.arg("-f").arg("mp4").arg(&tmp_path);
        let (child, stdin, stderr) = spawn(cmd, &ffmpeg)?;
        Ok(Self {
            child: Some(child),
            stdin: Some(stdin),
            stderr: Some(stderr),
            tmp_path,
            path,
            width,
            height,
            fps: options.fps,
            frames: 0,
            codec,
        })
    }

    /// 实际使用的编码器。
    pub fn codec(&self) -> VideoCodec {
        self.codec
    }

    pub fn frames_written(&self) -> u64 {
        self.frames
    }

    pub fn write_frame(&mut self, image: &Image) -> Result<()> {
        if (image.width, image.height) != (self.width, self.height) {
            return Err(RenderError::InvalidInput(format!(
                "帧尺寸 {}x{} 与视频 {}x{} 不符",
                image.width, image.height, self.width, self.height
            )));
        }
        self.write_rgba(&image.data)
    }

    pub fn write_rgba(&mut self, rgba: &[u8]) -> Result<()> {
        let need = self.width as usize * self.height as usize * 4;
        if rgba.len() != need {
            return Err(RenderError::InvalidInput(format!(
                "帧数据 {} 字节，需要 {need}",
                rgba.len()
            )));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| RenderError::InvalidInput("编码器已结束".into()))?;
        if let Err(e) = stdin.write_all(rgba) {
            let stderr = self.abort();
            let message = if e.kind() == ErrorKind::BrokenPipe {
                format!("ffmpeg 在第 {} 帧提前退出", self.frames)
            } else {
                format!("写入第 {} 帧失败: {e}", self.frames)
            };
            return Err(RenderError::Ffmpeg { message, stderr });
        }
        self.frames += 1;
        Ok(())
    }

    /// 关闭输入、等待 ffmpeg 结束并检查退出码，成功后把临时文件改名为目标路径。
    pub fn finish(mut self) -> Result<VideoInfo> {
        drop(self.stdin.take());
        let status = self.child.take().map(|mut c| c.wait());
        let stderr = self
            .stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        let failure = match status {
            Some(Ok(s)) if s.success() && self.frames > 0 => None,
            Some(Ok(s)) if s.success() => Some("没有写入任何帧".to_string()),
            Some(Ok(s)) => Some(format!("退出状态 {s}")),
            Some(Err(e)) => Some(format!("等待进程失败: {e}")),
            None => Some("编码器已被中止".to_string()),
        };
        if let Some(message) = failure {
            let _ = std::fs::remove_file(&self.tmp_path);
            return Err(RenderError::Ffmpeg { message, stderr });
        }
        std::fs::rename(&self.tmp_path, &self.path)?;
        Ok(VideoInfo {
            path: self.path.clone(),
            frames: self.frames,
            width: self.width,
            height: self.height,
            fps: self.fps,
            codec: self.codec,
        })
    }

    fn abort(&mut self) -> String {
        drop(self.stdin.take());
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_file(&self.tmp_path);
        self.stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default()
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.abort();
        }
    }
}

fn resolve_ffmpeg(options: &VideoOptions) -> Result<PathBuf> {
    let path = options
        .ffmpeg
        .clone()
        .or_else(|| std::env::var_os("STUDIO_FFMPEG").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("ffmpeg"));
    match Command::new(&path)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(s) if s.success() => Ok(path),
        Ok(s) => Err(RenderError::FfmpegNotFound(format!(
            "{} -version 返回 {s}",
            path.display()
        ))),
        Err(e) => Err(RenderError::FfmpegNotFound(format!(
            "无法运行 {}: {e}（安装 ffmpeg，或设置 STUDIO_FFMPEG / VideoOptions::ffmpeg）",
            path.display()
        ))),
    }
}

fn resolve_codec(ffmpeg: &Path, wanted: VideoCodec, width: u32, height: u32) -> Result<VideoCodec> {
    let candidates: &[VideoCodec] = match wanted {
        VideoCodec::Auto if cfg!(target_os = "macos") => &[
            VideoCodec::VideoToolbox,
            VideoCodec::Libx264,
            VideoCodec::Mpeg4,
        ],
        VideoCodec::Auto => &[VideoCodec::Libx264, VideoCodec::Mpeg4],
        _ => std::slice::from_ref(&wanted),
    };
    let mut reasons = Vec::new();
    for &c in candidates {
        match probe(ffmpeg, c, width, height) {
            Ok(()) => return Ok(c),
            Err(e) => reasons.push(format!(
                "{}: {}",
                c.ffmpeg_name(),
                e.lines().last().unwrap_or("失败")
            )),
        }
    }
    Err(RenderError::EncoderUnavailable(reasons.join("; ")))
}

/// 以目标分辨率实际编码几帧到空输出，结果按 (ffmpeg, 编码器, 尺寸) 缓存在进程内。
/// 硬编常在真正写帧时才失败，只看 `-encoders` 列表不可靠。
fn probe(ffmpeg: &Path, codec: VideoCodec, width: u32, height: u32) -> Result<(), String> {
    type Cache = Mutex<HashMap<(PathBuf, VideoCodec, u32, u32), Result<(), String>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (ffmpeg.to_path_buf(), codec, width, height);
    if let Some(r) = CACHE
        .get_or_init(Default::default)
        .lock()
        .ok()
        .and_then(|m| m.get(&key).cloned())
    {
        return r;
    }
    let result = (|| {
        let mut cmd = encode_command(ffmpeg, codec, width, height, 30, None);
        cmd.args(["-f", "null", "-"]);
        let (mut child, mut stdin, stderr) = spawn(cmd, ffmpeg).map_err(|e| e.to_string())?;
        let frame = vec![128u8; width as usize * height as usize * 4];
        let write_ok = (0..3).all(|_| stdin.write_all(&frame).is_ok());
        drop(stdin);
        let status = child.wait().map_err(|e| e.to_string())?;
        let err = stderr.join().unwrap_or_default();
        if write_ok && status.success() {
            Ok(())
        } else {
            Err(if err.trim().is_empty() {
                format!("退出状态 {status}")
            } else {
                err.trim().to_string()
            })
        }
    })();
    if let Ok(mut m) = CACHE.get_or_init(Default::default).lock() {
        m.insert(key, result.clone());
    }
    result
}

fn encode_command(
    ffmpeg: &Path,
    codec: VideoCodec,
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: Option<u32>,
) -> Command {
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
    ])
    .args([
        "-s",
        &format!("{width}x{height}"),
        "-r",
        &fps.to_string(),
        "-i",
        "pipe:0",
        "-an",
    ])
    // 显式 BT.709 有限范围，避免播放器按默认矩阵解出偏色。
    .args([
        "-vf",
        "scale=out_color_matrix=bt709:out_range=tv:flags=bicubic,format=yuv420p",
    ])
    .args([
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ])
    .args(["-c:v", codec.ffmpeg_name(), "-g", &(fps * 2).to_string()]);
    let auto_kbps =
        || ((width as u64 * height as u64 * fps as u64) * 3 / 20 / 1000).clamp(500, 50_000) as u32;
    match codec {
        VideoCodec::VideoToolbox => {
            let kbps = bitrate_kbps.unwrap_or_else(auto_kbps);
            cmd.args([
                "-b:v",
                &format!("{kbps}k"),
                "-bf",
                "0",
                "-profile:v",
                "high",
            ]);
        }
        VideoCodec::Libx264 => {
            cmd.args(["-preset", "veryfast", "-profile:v", "high"]);
            match bitrate_kbps {
                Some(k) => cmd.args(["-b:v", &format!("{k}k")]),
                None => cmd.args(["-crf", "18"]),
            };
        }
        VideoCodec::Mpeg4 | VideoCodec::Auto => {
            let kbps = bitrate_kbps.unwrap_or_else(|| auto_kbps() * 2);
            cmd.args(["-b:v", &format!("{kbps}k")]);
        }
    }
    cmd.args(["-movflags", "+faststart"]);
    cmd
}

fn spawn(mut cmd: Command, ffmpeg: &Path) -> Result<(Child, ChildStdin, JoinHandle<String>)> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| RenderError::FfmpegNotFound(format!("无法启动 {}: {e}", ffmpeg.display())))?;
    let stdin = child.stdin.take().expect("stdin piped");
    let mut err_pipe = child.stderr.take().expect("stderr piped");
    // 持续排空 stderr，防止 ffmpeg 输出过多时阻塞导致 stdin 写入死锁；只保留尾部。
    let stderr = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        while let Ok(n) = err_pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > 64 * 1024 {
                buf.drain(..buf.len() - 32 * 1024);
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    Ok((child, stdin, stderr))
}
