//! 无窗口预览：读取场景 JSON，在指定 tick 输出透视 PNG、俯视 PNG、OBJ 与 summary.json。
//!
//! 用法：
//!   spatial-fx-preview <scene.json> --out <dir> [--ticks 0,10,20] [--observer id]
//!                      [--size 640x360] [--top-extent 10]

use std::path::PathBuf;
use std::process::ExitCode;
use studio_spatial_fx::preview::{meshes_to_obj, render_frame, PreviewView};
use studio_spatial_fx::{FlatGround, FxScene, FxTimeline, Ground, Vec3, ViewContext};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut scene_path = None;
    let mut out = PathBuf::from("spatial-fx-out");
    let mut ticks: Option<Vec<f64>> = None;
    let mut observer: Option<String> = None;
    let mut size = (640usize, 360usize);
    let mut top_extent = 10.0;
    let mut i = 0;
    while i < args.len() {
        let next = |i: &mut usize| -> Result<String, String> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("missing value for {}", args[*i - 1]))
        };
        match args[i].as_str() {
            "--out" => out = PathBuf::from(next(&mut i)?),
            "--ticks" => {
                ticks = Some(
                    next(&mut i)?
                        .split(',')
                        .map(|s| {
                            s.trim()
                                .parse::<f64>()
                                .map_err(|e| format!("bad tick `{s}`: {e}"))
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
            "--observer" => observer = Some(next(&mut i)?),
            "--size" => {
                let v = next(&mut i)?;
                let (w, h) = v.split_once('x').ok_or("size must be WxH")?;
                size = (
                    w.parse().map_err(|_| "bad width")?,
                    h.parse().map_err(|_| "bad height")?,
                );
                if size.0 == 0 || size.1 == 0 || size.0 > 4096 || size.1 > 4096 {
                    return Err("size must be 1..=4096".into());
                }
            }
            "--top-extent" => top_extent = next(&mut i)?.parse().map_err(|_| "bad top extent")?,
            s if !s.starts_with("--") && scene_path.is_none() => {
                scene_path = Some(PathBuf::from(s))
            }
            s => return Err(format!("unknown argument `{s}`")),
        }
        i += 1;
    }
    let scene_path =
        scene_path.ok_or("usage: spatial-fx-preview <scene.json> --out <dir> [--ticks ..]")?;
    let text = std::fs::read_to_string(&scene_path)
        .map_err(|e| format!("{}: {e}", scene_path.display()))?;
    let scene = FxScene::from_json(&text).map_err(|e| e.to_string())?;
    let timeline = FxTimeline::from_scene(&scene).map_err(|e| e.to_string())?;
    let ground: Box<dyn Ground + Send + Sync> = match &scene.ground {
        Some(g) => g.build(),
        None => Box::new(FlatGround { y: 0.0 }),
    };
    let obs = match &observer {
        Some(id) => scene
            .observers
            .iter()
            .find(|o| &o.id == id)
            .ok_or(format!("unknown observer `{id}`"))?,
        None => scene.observers.first().ok_or("scene has no observers")?,
    };
    let ticks = ticks.unwrap_or_else(|| {
        let d = scene.duration_ticks;
        (0..6).map(|k| (d * k as f64 / 5.0).round()).collect()
    });
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;

    let center = Vec3::from_array(obs.target);
    let gmin = [
        (center.x - top_extent * 2.0).floor() as i64,
        (center.z - top_extent * 2.0).floor() as i64,
    ];
    let gmax = [
        (center.x + top_extent * 2.0).ceil() as i64,
        (center.z + top_extent * 2.0).ceil() as i64,
    ];
    let mut summary = Vec::new();
    let mut prev_tick = f64::NEG_INFINITY;
    for &t in &ticks {
        let eye = Vec3::from_array(obs.eye);
        let frame = timeline.evaluate(
            t,
            &ViewContext {
                observer_id: &obs.id,
                eye: Some(eye),
            },
            ground.as_ref(),
        );
        let persp = PreviewView::from_pose(&obs.pose(), &frame);
        let top = PreviewView::TopDown {
            center,
            half_extent: top_extent,
        };
        let stem = format!("{}_t{:05.1}", scene.id, t);
        let c1 = render_frame(&frame, persp, ground.as_ref(), gmin, gmax, size, true);
        std::fs::write(out.join(format!("{stem}_persp.png")), c1.encode_png())
            .map_err(|e| e.to_string())?;
        let c2 = render_frame(
            &frame,
            top,
            ground.as_ref(),
            gmin,
            gmax,
            (size.1, size.1),
            false,
        );
        std::fs::write(out.join(format!("{stem}_top.png")), c2.encode_png())
            .map_err(|e| e.to_string())?;
        std::fs::write(
            out.join(format!("{stem}.obj")),
            meshes_to_obj(&frame.meshes),
        )
        .map_err(|e| e.to_string())?;
        let events = timeline.events_between(prev_tick.min(t - 1e-9), t);
        prev_tick = t;
        let invalid: Vec<String> = frame
            .meshes
            .iter()
            .filter_map(|m| {
                m.validate()
                    .err()
                    .map(|e| format!("{} {:?}: {e}", m.source_id, m.layer))
            })
            .collect();
        summary.push(serde_json::json!({
            "tick": t,
            "vertices": frame.vertex_count,
            "triangles": frame.triangle_count,
            "meshes": frame.meshes.iter().map(|m| serde_json::json!({
                "source": m.source_id, "layer": m.layer, "triangles": m.triangle_count(),
                "areaXZ": (m.projected_area_xz() * 1000.0).round() / 1000.0,
            })).collect::<Vec<_>>(),
            "camera": frame.camera,
            "overlay": frame.overlay,
            "decalStates": frame.decal_states,
            "events": events,
            "diagnostics": frame.diagnostics,
            "invalidMeshes": invalid,
        }));
        println!(
            "t={t:>6.1}  meshes={:>2}  tris={:>6}  -> {}",
            frame.meshes.len(),
            frame.triangle_count,
            stem
        );
    }
    let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
    std::fs::write(out.join(format!("{}_summary.json", scene.id)), text)
        .map_err(|e| e.to_string())?;
    Ok(())
}
