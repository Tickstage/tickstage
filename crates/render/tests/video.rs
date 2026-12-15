//! 端到端视频测试：GPU 渲染 → ffmpeg 流式编码 → ffprobe/ffmpeg 解码核对帧数与像素。
//! 没有 GPU 或 ffmpeg 时打印 SKIP 并跳过。

use std::path::{Path, PathBuf};
use std::process::Command;

use studio_render::*;

fn tools_available() -> bool {
    let ok = |c: &str| {
        Command::new(c)
            .arg("-version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    let has = ok("ffmpeg") && ok("ffprobe");
    if !has {
        eprintln!("SKIP: 缺少 ffmpeg/ffprobe");
    }
    has
}

fn renderer(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: w,
        height: h,
        msaa_samples: 1,
        ..Default::default()
    }) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter) => {
            eprintln!("SKIP: 没有 GPU 适配器");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-render-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 第 i 帧：大块纯色方块左右移动，背景为天空渐变。
fn scene(i: u32, f: &mut Frame) {
    f.camera = Camera::look_at([0.0, 0.0, 6.0], [0.0; 3], 60.0);
    f.environment.fog = None;
    f.clear_geometry();
    let x = (i as f32 * 0.2).sin() * 1.5;
    f.cubes
        .push(Cube::centered([x, 0.0, 0.0], [2.0; 3]).with_color([0.9, 0.3, 0.1, 1.0]));
    f.particles
        .push(Particle::new([-x, 1.5, 1.0], 0.8, [0.2, 0.8, 1.0, 0.7]));
}

fn probe_frames(path: &Path) -> (u64, String) {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0"])
        .args([
            "-show_entries",
            "stream=nb_read_frames,codec_name,pix_fmt",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let n = text
        .lines()
        .find_map(|l| l.strip_prefix("nb_read_frames="))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    (n, text)
}

fn decode_frame(path: &Path, index: u32, w: u32, h: u32) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vf",
            &format!("select=eq(n\\,{index})"),
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout.len(), (w * h * 4) as usize);
    out.stdout
}

fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
    let (sum, n) = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .flat_map(|(p, q)| (0..3).map(move |i| (p[i] as i32 - q[i] as i32).unsigned_abs() as u64))
        .fold((0u64, 0u64), |(s, n), d| (s + d, n + 1));
    sum as f64 / n as f64
}

fn encode_and_check(codec: VideoCodec, w: u32, h: u32) -> Option<VideoInfo> {
    encode_and_check_with(
        VideoOptions {
            codec,
            ..Default::default()
        },
        w,
        h,
        4.0,
        codec.ffmpeg_name(),
    )
}

fn encode_and_check_with(
    opts: VideoOptions,
    w: u32,
    h: u32,
    max_err: f64,
    tag: &str,
) -> Option<VideoInfo> {
    let codec = opts.codec;
    let mut r = renderer(w, h)?;
    let dir = temp_dir(tag);
    let path = dir.join("clip.mp4");
    let info = match r.render_video(&path, &opts, 45, scene) {
        Err(RenderError::EncoderUnavailable(e)) if codec == VideoCodec::VideoToolbox => {
            eprintln!("SKIP: VideoToolbox 不可用: {e}");
            return None;
        }
        other => other.unwrap(),
    };
    assert_eq!(info.frames, 45);
    assert_ne!(info.codec, VideoCodec::Auto);
    let (n, meta) = probe_frames(&path);
    assert_eq!(n, 45, "ffprobe 解码帧数: {meta}");
    assert!(meta.contains("pix_fmt=yuv420p"), "{meta}");

    // 解码第 20 帧，与同一帧重新渲染的结果比较（有损编码允许小误差）。
    let mut f = Frame::default();
    scene(20, &mut f);
    let rendered = r.render(&f).unwrap();
    let decoded = decode_frame(&path, 20, w, h);
    let mad = mean_abs_diff(&rendered.data, &decoded);
    assert!(mad < max_err, "{codec:?} 第 20 帧平均误差 {mad:.2}");
    std::fs::remove_dir_all(&dir).ok();
    Some(info)
}

#[test]
fn libx264_end_to_end() {
    if !tools_available() {
        return;
    }
    encode_and_check(VideoCodec::Libx264, 320, 240);
}

#[test]
fn videotoolbox_end_to_end() {
    if !cfg!(target_os = "macos") || !tools_available() {
        return;
    }
    if let Some(info) = encode_and_check(VideoCodec::VideoToolbox, 640, 360) {
        assert_eq!(info.codec, VideoCodec::VideoToolbox);
    }
}

#[test]
fn auto_picks_concrete_codec() {
    if !tools_available() {
        return;
    }
    let Some(info) = encode_and_check(VideoCodec::Auto, 256, 144) else {
        return;
    };
    eprintln!("Auto 选择了 {:?}", info.codec);
}

#[test]
fn encoder_errors_are_clear() {
    let dir = temp_dir("errors");
    let p = dir.join("x.mp4");
    let opts = VideoOptions::default();
    assert!(matches!(
        VideoEncoder::create(&p, 321, 240, &opts),
        Err(RenderError::InvalidInput(_))
    ));
    assert!(matches!(
        VideoEncoder::create(
            &p,
            320,
            240,
            &VideoOptions {
                fps: 0,
                ..opts.clone()
            }
        ),
        Err(RenderError::InvalidInput(_))
    ));
    let missing = VideoOptions {
        ffmpeg: Some("/nonexistent/ffmpeg".into()),
        ..opts.clone()
    };
    let err = VideoEncoder::create(&p, 320, 240, &missing).err().unwrap();
    assert!(matches!(err, RenderError::FfmpegNotFound(_)), "{err}");

    if !tools_available() {
        return;
    }
    let mut enc = VideoEncoder::create(
        &p,
        64,
        64,
        &VideoOptions {
            codec: VideoCodec::Libx264,
            ..opts.clone()
        },
    )
    .unwrap();
    assert!(matches!(
        enc.write_rgba(&[0; 10]),
        Err(RenderError::InvalidInput(_))
    ));
    assert!(matches!(
        enc.write_frame(&Image::new(32, 32)),
        Err(RenderError::InvalidInput(_))
    ));
    enc.write_frame(&Image::new(64, 64)).unwrap();
    drop(enc); // 未 finish：进程被结束，不留下任何文件
    let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert!(leftovers.is_empty(), "drop 后不应残留文件: {leftovers:?}");

    // 0 帧 finish 返回 ffmpeg 错误且不留文件。
    let enc = VideoEncoder::create(
        &p,
        64,
        64,
        &VideoOptions {
            codec: VideoCodec::Libx264,
            ..opts
        },
    )
    .unwrap();
    assert!(matches!(enc.finish(), Err(RenderError::Ffmpeg { .. })));
    assert!(!p.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn mpeg4_end_to_end() {
    if !tools_available() {
        return;
    }
    let opts = VideoOptions {
        codec: VideoCodec::Mpeg4,
        ..Default::default()
    };
    encode_and_check_with(opts, 320, 240, 8.0, "mpeg4");
}

/// 写一个包装 ffmpeg 的 shell 脚本，用来模拟编码器故障。
#[cfg(unix)]
fn fake_ffmpeg(dir: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("ffmpeg-wrapper.sh");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\nexec ffmpeg \"$@\"\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[cfg(unix)]
#[test]
fn auto_falls_back_when_hardware_encoder_fails() {
    if !tools_available() {
        return;
    }
    let tools = temp_dir("fallback-tools");
    let wrapper = fake_ffmpeg(
        &tools,
        r#"for a in "$@"; do [ "$a" = "h264_videotoolbox" ] && { echo "模拟: 硬件编码器不可用" >&2; exit 1; }; done"#,
    );
    let opts = VideoOptions {
        codec: VideoCodec::Auto,
        ffmpeg: Some(wrapper.clone()),
        ..Default::default()
    };
    let Some(info) = encode_and_check_with(opts, 320, 180, 4.0, "fallback") else {
        return;
    };
    assert_eq!(
        info.codec,
        VideoCodec::Libx264,
        "硬编失败后应回退到 libx264"
    );

    // 显式要求 VideoToolbox 时给出明确的不可用错误，并带上 stderr 内容。
    let opts = VideoOptions {
        codec: VideoCodec::VideoToolbox,
        ffmpeg: Some(wrapper),
        ..Default::default()
    };
    let err = VideoEncoder::create(tools.join("x.mp4"), 320, 180, &opts)
        .err()
        .unwrap();
    assert!(
        matches!(&err, RenderError::EncoderUnavailable(m) if m.contains("模拟")),
        "{err}"
    );
    std::fs::remove_dir_all(&tools).ok();
}

#[cfg(unix)]
#[test]
fn encoder_crash_mid_stream_is_reported_and_cleaned_up() {
    if !tools_available() {
        return;
    }
    let tools = temp_dir("crash-tools");
    let out = temp_dir("crash-out");
    // 探测（输出到 null）正常；真正写 mp4 时读一点输入后崩溃。
    let wrapper = fake_ffmpeg(
        &tools,
        r#"for a in "$@"; do [ "$a" = "mp4" ] && { head -c 20000 > /dev/null; echo "模拟: 编码中途崩溃" >&2; exit 3; }; done"#,
    );
    let opts = VideoOptions {
        codec: VideoCodec::Libx264,
        ffmpeg: Some(wrapper),
        ..Default::default()
    };
    let mut enc = VideoEncoder::create(out.join("crash.mp4"), 64, 64, &opts).unwrap();
    let frame = Image::new(64, 64);
    let mut result = Ok(());
    for _ in 0..200 {
        result = enc.write_frame(&frame);
        if result.is_err() {
            break;
        }
    }
    let err = match result {
        Err(e) => e,
        Ok(()) => enc.finish().expect_err("ffmpeg 崩溃后 finish 应返回错误"),
    };
    assert!(
        matches!(&err, RenderError::Ffmpeg { stderr, .. } if stderr.contains("模拟")),
        "{err}"
    );
    let leftovers: Vec<_> = std::fs::read_dir(&out).unwrap().collect();
    assert!(leftovers.is_empty(), "崩溃后不应残留文件: {leftovers:?}");
    std::fs::remove_dir_all(&tools).ok();
    std::fs::remove_dir_all(&out).ok();
}
