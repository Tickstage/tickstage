//! 水晶涟漪样例：生成资源包 / 按帧率与慢放倍数采样 / CPU 预览出图。
//!
//! ```text
//! # 重新生成仓库内的示例资源包与时间线（写入 studio/examples/item-fx/）
//! cargo run -p studio-item-fx --example crystal_ripple -- write-pack <dir>
//! # 采样并出预览图：60fps、4 倍慢放、外圈再加 8 个错峰涟漪
//! cargo run -p studio-item-fx --example crystal_ripple -- preview <out_dir> --fps 60 --slow 4 --copies 8
//! ```

use studio_item_fx::raster::{self, PreviewCamera};
use studio_item_fx::texture::encode_png;
use studio_item_fx::{demo, AssetLibrary, Severity, TickTime, Timeline, TimelineSpec};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn arg_u32(args: &[String], name: &str, default: u32) -> u32 {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn arg_path(args: &[String], name: &str) -> Option<PathBuf> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(PathBuf::from)
}

fn default_pack() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/item-fx/crystal_ripple_pack")
}

fn write_pack(dir: &Path) -> std::io::Result<()> {
    demo::write_pack(&dir.join("crystal_ripple_pack"))?;
    std::fs::write(dir.join("crystal_ripple.timeline.json"), demo::timeline_file_bytes(0))?;
    std::fs::write(dir.join("crystal_ripple_x8.timeline.json"), demo::timeline_file_bytes(8))?;
    println!("已写入 {}", dir.display());
    Ok(())
}

fn preview(out: &Path, args: &[String]) -> Result<(), String> {
    let fps = arg_u32(args, "--fps", 60);
    let slow = arg_u32(args, "--slow", 4);
    let copies = arg_u32(args, "--copies", 0);
    let size = arg_u32(args, "--size", 256);
    let pack = arg_path(args, "--pack").unwrap_or_else(default_pack);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;

    let mut lib = AssetLibrary::open(&pack).map_err(|d| d.to_string())?;
    let spec: TimelineSpec = serde_json::from_value(demo::timeline_json(copies)).map_err(|e| e.to_string())?;
    let tl = Timeline::compile(&spec, &mut lib).map_err(|ds| ds.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n"))?;
    for d in lib.diagnostics().iter().chain(tl.diagnostics()) {
        if d.severity != Severity::Info {
            println!("诊断 {d}");
        }
    }

    let radius = if copies > 0 { 9.0 } else { 3.6 };
    let cam = PreviewCamera { eye: [radius * 0.75, radius * 0.75 + 1.0, radius], target: [0.4, 0.9, 0.0], fov_y_deg: 50.0, width: size, height: size };

    // 每个整 tick 一张：直观对比六帧几何。
    let ticks: Vec<Vec<u8>> = (0..=tl.duration_ticks()).map(|t| raster::render(&tl.sample(&lib, TickTime { tick: t, frac: 0.0 }), &lib, &cam)).collect();
    let (w, h, sheet) = raster::contact_sheet(&ticks, size, size, 4, 6);
    std::fs::write(out.join("ticks.png"), encode_png(w, h, &sheet)).map_err(|e| e.to_string())?;

    // 慢放序列：fps × slow 帧/秒的游戏时间采样。
    let n = tl.frame_count(fps, slow);
    let mut summary = String::new();
    let mut frames = Vec::new();
    for f in 0..n {
        let fd = tl.sample_frame(&lib, f, fps, slow);
        let tris = fd.world_triangles().len();
        let models: Vec<String> = fd.entities.iter().map(|e| format!("{}={}", e.id, e.item_model)).collect();
        summary.push_str(&format!("{{\"frame\":{f},\"tick\":{:.4},\"entities\":{},\"triangles\":{tris},\"models\":{:?}}}\n", fd.time.as_f64(), fd.entities.len(), models));
        if f % 2 == 0 && frames.len() < 48 {
            frames.push(raster::render(&fd, &lib, &cam));
        }
    }
    std::fs::write(out.join("frames.jsonl"), summary).map_err(|e| e.to_string())?;
    let (w, h, sheet) = raster::contact_sheet(&frames, size, size, 8, 4);
    std::fs::write(out.join("slowmo.png"), encode_png(w, h, &sheet)).map_err(|e| e.to_string())?;

    let mid = tl.sample(&lib, TickTime::from_ticks(2.5));
    let json = serde_json::to_vec_pretty(&mid.to_inline_json(&lib)).map_err(|e| e.to_string())?;
    std::fs::write(out.join("frame_t2.5.json"), json).map_err(|e| e.to_string())?;
    println!("时长 {} tick，{fps}fps × {slow} 倍慢放 = {n} 帧，输出到 {}", tl.duration_ticks(), out.display());
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match (args.first().map(String::as_str), args.get(1)) {
        (Some("write-pack"), Some(dir)) => write_pack(Path::new(dir)).map_err(|e| e.to_string()),
        (Some("preview"), Some(dir)) => preview(Path::new(dir), &args[2..]),
        _ => Err("用法：crystal_ripple write-pack <dir> | preview <out_dir> [--fps N] [--slow N] [--copies N] [--size PX] [--pack DIR]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
