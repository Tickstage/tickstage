//! 每帧求值耗时（不含光栅化）。`cargo run --release --example frame_timing`
use std::time::Instant;
use studio_spatial_fx::{FxScene, FxTimeline, Vec3, ViewContext};

fn main() {
    for name in ["astrolabe", "light-ribbon", "echo-array"] {
        let path = format!("{}/examples/scenes/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let scene = FxScene::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let tl = FxTimeline::from_scene(&scene).unwrap();
        let ground = scene.ground.as_ref().unwrap().build();
        let o = &scene.observers[0];
        let view = ViewContext {
            observer_id: &o.id,
            eye: Some(Vec3::from_array(o.eye)),
        };
        let (mut frames, mut worst, mut max_v) = (0u32, 0f64, 0usize);
        let start = Instant::now();
        let mut t = 0.0;
        while t <= scene.duration_ticks {
            let s = Instant::now();
            let f = tl.evaluate(t, &view, ground.as_ref());
            worst = worst.max(s.elapsed().as_secs_f64());
            max_v = max_v.max(f.vertex_count);
            frames += 1;
            t += 1.0 / 3.0; // 60 fps
        }
        let avg = start.elapsed().as_secs_f64() / frames as f64;
        println!(
            "{name:>13}: {frames} frames, avg {:.3} ms, worst {:.3} ms, max {max_v} vertices",
            avg * 1e3,
            worst * 1e3
        );
    }
}
