//! 实机演示：spatial-fx 三个样例场景 + item-fx「水晶涟漪」+ 两者同场，在真实 GPU 上经扩展绘制 API 出图/出片，
//! 并做归零、非目标观察者、结束后清空与资源清理检查。
//!
//! 构建方式（不改仓库 Cargo.toml）：在临时目录建一个只含本 bin 的 crate，
//! 依赖 `studio-render`、`studio-spatial-fx`、`studio-item-fx`、`serde_json`，`[[bin]] path` 指向本文件。
//! 详见 `studio/docs/render-fx.md`「实机演示」。
//!
//! 用法：`render-fx-demo <studio 根目录> <输出目录>`

mod item;
mod spatial;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};
use studio_item_fx as fx;
use studio_render as gpu;
use studio_spatial_fx as sfx;

const W: u32 = 640;
const H: u32 = 360;
const FPS: u32 = 30;

type Res<T> = Result<T, Box<dyn Error>>;

struct Checks(Vec<Value>);

impl Checks {
    fn add(&mut self, name: String, ok: bool, detail: Value) {
        println!("[{}] {name} {detail}", if ok { "PASS" } else { "FAIL" });
        self.0
            .push(json!({ "check": name, "ok": ok, "detail": detail }));
    }
    fn failed(&self) -> usize {
        self.0.iter().filter(|c| c["ok"] == false).count()
    }
}

#[derive(Default)]
struct Timing(Vec<f64>);

impl Timing {
    fn summary(&mut self) -> Value {
        if self.0.is_empty() {
            return Value::Null;
        }
        self.0.sort_by(f64::total_cmp);
        let n = self.0.len();
        json!({ "frames": n, "median_ms": round2(self.0[n / 2]), "p95_ms": round2(self.0[(n * 95 / 100).min(n - 1)]), "max_ms": round2(self.0[n - 1]) })
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(
        args.first()
            .ok_or("用法: render-fx-demo <studio 根目录> <输出目录>")?,
    );
    let out = PathBuf::from(args.get(1).ok_or("缺少输出目录")?);
    std::fs::create_dir_all(&out)?;

    let mut r = gpu::Renderer::new(gpu::RendererConfig {
        width: W,
        height: H,
        msaa_samples: 4,
        ..Default::default()
    })?;
    println!("GPU: {}", r.adapter_summary());
    // 预编译 spatial-fx（三层贴花偏置 + 拖尾）与 item-fx（剔除的 cutout / 半透明）会用到的管线。
    let mut warm = Vec::new();
    for base in [gpu::ExtMaterial::alpha(), gpu::ExtMaterial::additive()] {
        warm.push(base);
        for c in 1..=3 {
            warm.push(base.with_depth_bias(-c, -1.0));
        }
    }
    warm.push(gpu::ExtMaterial::opaque().with_cull(gpu::CullMode::Back));
    warm.push(gpu::ExtMaterial::alpha().with_cull(gpu::CullMode::Back));
    let t0 = Instant::now();
    r.prewarm_ext_materials(&warm)?;
    let prewarm_ms = t0.elapsed().as_secs_f64() * 1e3;
    let start = r.resource_stats();
    let mut checks = Checks(Vec::new());
    let mut report = json!({
        "adapter": r.adapter_summary(), "size": [W, H], "msaa": 4, "fps": FPS,
        "prewarm_ms": round2(prewarm_ms), "prewarmed_pipelines": r.resource_stats().ext_pipelines,
    });

    let mut scenes = serde_json::Map::new();
    for name in ["astrolabe", "light-ribbon", "echo-array"] {
        let v = spatial_scene(&mut r, &root, &out, name, &mut checks)?;
        scenes.insert(name.into(), v);
    }
    report["spatial"] = Value::Object(scenes);
    report["item"] = item_demo(&mut r, &root, &out, &mut checks)?;
    report["combined"] = combined_demo(&mut r, &root, &out, &mut checks)?;

    let end = r.resource_stats();
    checks.add(
        "全部演示结束后 GPU 资源回到初始值".into(),
        (end.textures, end.meshes, end.ext_meshes, end.ext_mesh_bytes)
            == (
                start.textures,
                start.meshes,
                start.ext_meshes,
                start.ext_mesh_bytes,
            ),
        json!({ "start": format!("{start:?}"), "end": format!("{end:?}") }),
    );
    report["resources_end"] = json!(format!("{end:?}"));
    let failed = checks.failed();
    report["checks"] = Value::Array(checks.0);
    std::fs::write(
        out.join("summary.json"),
        serde_json::to_string_pretty(&report)?,
    )?;
    println!("输出目录 {}，失败检查 {failed} 项", out.display());
    if failed > 0 {
        return Err(format!("{failed} 项检查失败").into());
    }
    Ok(())
}

fn video(path: &Path) -> Res<gpu::VideoEncoder> {
    let opts = gpu::VideoOptions {
        fps: FPS,
        ..Default::default()
    };
    Ok(gpu::VideoEncoder::create(path, W, H, &opts)?)
}

fn load_scene(root: &Path, name: &str) -> Res<sfx::FxScene> {
    let path = root.join(format!("crates/spatial-fx/examples/scenes/{name}.json"));
    let text = std::fs::read_to_string(&path)?;
    Ok(sfx::FxScene::from_json(&text).map_err(|e| format!("{}: {e:?}", path.display()))?)
}

fn eye_of(pose: &sfx::CameraPose) -> Option<sfx::Vec3> {
    Some(sfx::Vec3::from_array(pose.eye))
}

/// 一个 spatial-fx 样例：每位观察者一段 MP4 + 关键帧拼图，外加归零/非目标/结束/清理检查。
fn spatial_scene(
    r: &mut gpu::Renderer,
    root: &Path,
    out: &Path,
    name: &str,
    checks: &mut Checks,
) -> Res<Value> {
    let scene = load_scene(root, name)?;
    let tl = sfx::FxTimeline::from_scene(&scene).map_err(|e| format!("{e:?}"))?;
    let ground_cfg = scene
        .ground
        .clone()
        .unwrap_or(sfx::GroundConfig::Flat { y: 0.0 });
    let ground = ground_cfg.build();
    let before = r.resource_stats();
    let (cubes, meshes) = spatial::ground_geometry(r, &ground_cfg, 16)?;
    let mut bridge = spatial::SpatialFxBridge::new();
    let dir = out.join("spatial");
    std::fs::create_dir_all(&dir)?;
    let duration = scene.duration_ticks;
    let mut ext = gpu::ExtFrame::new();
    let mut img = gpu::Image::default();
    let mut eval_t = Timing::default();
    let mut render_t = Timing::default();
    let mut max_tris = 0u64;
    let mut observers = Vec::new();

    for obs in &scene.observers {
        let pose = obs.pose();
        let base = spatial::base_camera(&pose);
        let view = sfx::ViewContext {
            observer_id: &obs.id,
            eye: eye_of(&pose),
        };
        let ground_frame = |camera: gpu::Camera| {
            let mut f = gpu::Frame::new(camera);
            f.cubes.clone_from(&cubes);
            f.meshes.clone_from(&meshes);
            f
        };
        let frames = (duration * FPS as f64 / 20.0).ceil() as u32 + 1;
        let mut enc = video(&dir.join(format!("{name}_{}.mp4", obs.id)))?;
        let sheet_every = (frames / 8).max(1);
        let mut sheet = Vec::new();
        let mut overlay_frames = 0;
        let mut shake_frames = 0;
        for i in 0..frames {
            let t = i as f64 * 20.0 / FPS as f64;
            let t0 = Instant::now();
            let fxf = tl.evaluate(t, &view, &*ground);
            eval_t.0.push(t0.elapsed().as_secs_f64() * 1e3);
            let t1 = Instant::now();
            let frame = ground_frame(spatial::camera(&pose, &fxf.camera, &base));
            ext.clear();
            bridge.append(r, &fxf, [0.0; 3], &mut ext)?;
            r.render_ext_into(&frame, &ext, &mut img)?;
            render_t.0.push(t1.elapsed().as_secs_f64() * 1e3);
            max_tris = max_tris.max(r.ext_stats().triangles);
            overlay_frames += r.ext_stats().overlay as u32;
            shake_frames += !fxf.camera.is_identity() as u32;
            enc.write_frame(&img)?;
            if i % sheet_every == 0 && sheet.len() < 8 {
                img.save_png(dir.join(format!("{name}_{}_t{:05.1}.png", obs.id, t)))?;
                sheet.push(img.clone());
            }
        }
        enc.finish()?;
        save_sheet(&sheet, 4, &dir.join(format!("{name}_{}_sheet.png", obs.id)))?;

        // 归零：作用于该观察者的镜头效果全部结束后，画面与“无效果相机 + 无叠层”逐字节一致。
        let own_end = scene
            .camera_effects
            .iter()
            .filter(|c| c.observer == obs.id)
            .map(|c| c.end_tick())
            .fold(f64::NAN, f64::max);
        if own_end.is_finite() && own_end + 1.0 < duration {
            let t = own_end + 1.0;
            let fxf = tl.evaluate(t, &view, &*ground);
            let identity = fxf.camera.is_identity() && fxf.overlay.is_identity();
            ext.clear();
            bridge.append(r, &fxf, [0.0; 3], &mut ext)?;
            let a = r.render_ext(
                &ground_frame(spatial::camera(&pose, &fxf.camera, &base)),
                &ext,
            )?;
            ext.overlay = gpu::ScreenOverlay::NONE;
            let b = r.render_ext(&ground_frame(base), &ext)?;
            checks.add(
                format!("{name}/{}: 镜头与叠层在 t={t} 归零", obs.id),
                identity && a == b && !ext.draws.is_empty(),
                json!({ "t": t, "ext_draws": ext.draws.len(), "identity": identity }),
            );
        }
        // 非目标观察者：其他人的镜头效果生效期间，本观察者得到恒等采样，画面与无效果一致。
        for c in scene.camera_effects.iter().filter(|c| c.observer != obs.id) {
            let t = c.start_tick + 2.0;
            let fxf = tl.evaluate(t, &view, &*ground);
            ext.clear();
            bridge.append(r, &fxf, [0.0; 3], &mut ext)?;
            let a = r.render_ext(
                &ground_frame(spatial::camera(&pose, &fxf.camera, &base)),
                &ext,
            )?;
            ext.overlay = gpu::ScreenOverlay::NONE;
            let b = r.render_ext(&ground_frame(base), &ext)?;
            checks.add(
                format!("{name}/{}: 不受 {} 的 {} 影响", obs.id, c.observer, c.id),
                fxf.camera.is_identity() && fxf.overlay.is_identity() && a == b,
                json!({ "t": t }),
            );
            if c.id == "caster-flash" {
                // 同一 tick 两位观察者并排：只有施法者有闪白。
                let other = scene
                    .observers
                    .iter()
                    .find(|o| o.id == c.observer)
                    .expect("场景已校验");
                let opose = other.pose();
                let oview = sfx::ViewContext {
                    observer_id: &other.id,
                    eye: eye_of(&opose),
                };
                let ofx = tl.evaluate(t, &oview, &*ground);
                ext.clear();
                bridge.append(r, &ofx, [0.0; 3], &mut ext)?;
                let caster = r.render_ext(
                    &ground_frame(spatial::camera(
                        &opose,
                        &ofx.camera,
                        &spatial::base_camera(&opose),
                    )),
                    &ext,
                )?;
                save_sheet(
                    &[caster, a],
                    2,
                    &dir.join(format!("{name}_t{t}_caster_vs_{}.png", obs.id)),
                )?;
            }
        }
        observers.push(json!({ "id": obs.id, "frames": frames, "overlay_frames": overlay_frames, "camera_fx_frames": shake_frames }));
    }

    // 结束：寿命全部过去后没有任何扩展绘制，画面等于只有地面的旧帧渲染。
    let pose = scene
        .observers
        .first()
        .map(|o| o.pose())
        .ok_or("场景没有观察者")?;
    let first = &scene.observers[0].id;
    let late = duration + 400.0;
    let fxf = tl.evaluate(
        late,
        &sfx::ViewContext {
            observer_id: first,
            eye: eye_of(&pose),
        },
        &*ground,
    );
    ext.clear();
    bridge.append(r, &fxf, [0.0; 3], &mut ext)?;
    let mut f = gpu::Frame::new(spatial::base_camera(&pose));
    f.cubes.clone_from(&cubes);
    f.meshes.clone_from(&meshes);
    let a = r.render_ext(&f, &ext)?;
    let b = r.render(&f)?;
    checks.add(
        format!("{name}: 结束后无扩展绘制且画面等于纯地面"),
        fxf.meshes.is_empty() && ext.is_empty() && a == b,
        json!({ "t": late }),
    );

    let pool = bridge.pool_len();
    bridge.clear(r)?;
    for m in &meshes {
        r.remove_mesh(m.mesh)?;
    }
    let after = r.resource_stats();
    checks.add(
        format!("{name}: 清理后资源回到场景前"),
        (after.meshes, after.ext_meshes, after.ext_mesh_bytes)
            == (before.meshes, before.ext_meshes, before.ext_mesh_bytes),
        json!({ "dynamic_pool": pool }),
    );
    Ok(json!({
        "duration_ticks": duration,
        "observers": observers,
        "ground_cubes": cubes.len(),
        "max_ext_triangles": max_tris,
        "dynamic_mesh_pool": pool,
        "spatial_fx_evaluate": eval_t.summary(),
        "upload_render_readback": render_t.summary(),
    }))
}

struct ItemScene {
    lib: fx::AssetLibrary,
    tl: fx::Timeline,
}

fn load_item(root: &Path) -> Res<ItemScene> {
    let base = root.join("examples/item-fx");
    let mut lib =
        fx::AssetLibrary::open(base.join("crystal_ripple_pack")).map_err(|d| d.to_string())?;
    let spec = fx::Timeline::load_spec(base.join("crystal_ripple.timeline.json"))
        .map_err(|d| d.to_string())?;
    let tl = fx::Timeline::compile(&spec, &mut lib).map_err(|ds| format!("{ds:?}"))?;
    Ok(ItemScene { lib, tl })
}

fn stone_floor() -> gpu::Cube {
    gpu::Cube::new([-4.0, -1.0, -4.0], [4.0, 0.0, 4.0]).with_color([0.36, 0.37, 0.42, 1.0])
}

/// 水晶涟漪：60fps × 4 倍慢放，背面剔除开/关对比，结束后释放。
fn item_demo(r: &mut gpu::Renderer, root: &Path, out: &Path, checks: &mut Checks) -> Res<Value> {
    let s = load_item(root)?;
    let dir = out.join("item");
    std::fs::create_dir_all(&dir)?;
    let before = r.resource_stats();
    let camera = gpu::Camera::look_at([2.7, 3.7, 3.6], [0.4, 0.9, 0.0], 50.0);
    let mut frame = gpu::Frame::new(camera);
    frame.cubes.push(stone_floor());
    let mut bridge = item::ItemFxBridge::new();
    let mut ext = gpu::ExtFrame::new();
    let mut img = gpu::Image::default();
    let (fps, slow) = (60, 4);
    let total = s.tl.frame_count(fps, slow);
    let mut enc = gpu::VideoEncoder::create(
        dir.join("crystal_ripple_60fps_x4.mp4"),
        W,
        H,
        &gpu::VideoOptions {
            fps,
            ..Default::default()
        },
    )?;
    let mut timing = Timing::default();
    let mut sheet = Vec::new();
    let mut draws_max = 0;
    // 背面剔除的前提：item-fx 批次的三角形以逆时针为正面（几何绕序与面法线同侧）。
    let mut seen = std::collections::HashSet::new();
    let (mut ccw, mut cw, mut degenerate) = (0usize, 0usize, 0usize);
    for i in 0..=total {
        let data = s.tl.sample_frame(&s.lib, i, fps, slow);
        for layer in data.entities.iter().flat_map(|e| &e.layers) {
            for d in &layer.draws {
                if !seen.insert((layer.model_id.to_string(), d.batch)) {
                    continue;
                }
                let b = layer.batch(d);
                for t in b.indices.chunks_exact(3) {
                    let [p0, p1, p2] = [0, 1, 2].map(|k| b.positions[t[k] as usize]);
                    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                    let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
                    let c = [
                        e1[1] * e2[2] - e1[2] * e2[1],
                        e1[2] * e2[0] - e1[0] * e2[2],
                        e1[0] * e2[1] - e1[1] * e2[0],
                    ];
                    let n = b.normals[t[0] as usize];
                    let dot = c[0] * n[0] + c[1] * n[1] + c[2] * n[2];
                    if dot > 1e-9 {
                        ccw += 1;
                    } else if dot < -1e-9 {
                        cw += 1;
                    } else {
                        degenerate += 1;
                    }
                }
            }
        }
        let t0 = Instant::now();
        ext.clear();
        bridge.append(r, &s.lib, &data, &mut ext)?;
        r.render_ext_into(&frame, &ext, &mut img)?;
        timing.0.push(t0.elapsed().as_secs_f64() * 1e3);
        draws_max = draws_max.max(ext.draws.len());
        enc.write_frame(&img)?;
        if data.time.frac == 0.0 {
            img.save_png(dir.join(format!("crystal_ripple_tick{}.png", data.time.tick)))?;
            sheet.push(img.clone());
        }
    }
    enc.finish()?;
    save_sheet(&sheet, 4, &dir.join("crystal_ripple_ticks_sheet.png"))?;
    checks.add(
        "item: 全部批次三角形均为逆时针正面（与面法线同侧）".into(),
        cw == 0 && degenerate == 0 && ccw > 0,
        json!({ "batches": seen.len(), "ccw": ccw, "cw": cw, "degenerate": degenerate }),
    );

    // 背面剔除对比：同一 tick 剔除（原版）与双面（旧 API 行为）。
    let data = s.tl.sample(&s.lib, fx::TickTime { tick: 3, frac: 0.5 });
    let mut cull_imgs = Vec::new();
    for mode in [item::ItemCull::Back, item::ItemCull::None] {
        bridge.cull = mode;
        ext.clear();
        bridge.append(r, &s.lib, &data, &mut ext)?;
        cull_imgs.push(r.render_ext(&frame, &ext)?);
    }
    bridge.cull = item::ItemCull::Back;
    let diff = cull_imgs[0]
        .data
        .chunks_exact(4)
        .zip(cull_imgs[1].data.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    checks.add(
        "item: 背面剔除改变了可见像素（单面涟漪环背面被剔除）".into(),
        diff > 0,
        json!({ "tick": 3.5, "differing_pixels": diff }),
    );
    save_sheet(
        &cull_imgs,
        2,
        &dir.join("crystal_ripple_cull_back_vs_none.png"),
    )?;

    // 结束后：没有实体，扩展绘制为空。
    let end = s.tl.sample(
        &s.lib,
        fx::TickTime {
            tick: s.tl.duration_ticks() + 1,
            frac: 0.0,
        },
    );
    ext.clear();
    bridge.append(r, &s.lib, &end, &mut ext)?;
    let a = r.render_ext(&frame, &ext)?;
    let b = r.render(&frame)?;
    checks.add(
        "item: 时间线结束后画面等于空场景".into(),
        ext.draws.is_empty() && a == b,
        json!({}),
    );
    let cached = bridge.cached();
    bridge.clear(r)?;
    let after = r.resource_stats();
    checks.add(
        "item: 清理后网格与纹理回到演示前".into(),
        (after.textures, after.ext_meshes, after.ext_mesh_bytes)
            == (before.textures, before.ext_meshes, before.ext_mesh_bytes),
        json!({ "cached_meshes": cached.0, "cached_textures": cached.1 }),
    );
    Ok(json!({
        "frames": total + 1,
        "fps": fps,
        "slowdown": slow,
        "max_draws": draws_max,
        "cached_meshes": cached.0,
        "cached_textures": cached.1,
        "upload_render_readback": timing.summary(),
    }))
}

/// 同场：星象仪贴地预警 + 镜头效果，释放时刻（tick 40）在中心播放水晶涟漪（2 倍慢放、放大 1.6 倍），
/// 旧帧方块地面与几颗旧粒子共用深度缓冲。
fn combined_demo(
    r: &mut gpu::Renderer,
    root: &Path,
    out: &Path,
    checks: &mut Checks,
) -> Res<Value> {
    let scene = load_scene(root, "astrolabe")?;
    let tl = sfx::FxTimeline::from_scene(&scene).map_err(|e| format!("{e:?}"))?;
    let ground_cfg = scene.ground.clone().ok_or("astrolabe 应有地面")?;
    let ground = ground_cfg.build();
    let item = load_item(root)?;
    let dir = out.join("combined");
    std::fs::create_dir_all(&dir)?;
    let before = r.resource_stats();
    let (cubes, _) = spatial::ground_geometry(r, &ground_cfg, 16)?;
    let mut sfx_bridge = spatial::SpatialFxBridge::new();
    let mut item_bridge = item::ItemFxBridge::new();
    let h0 = ground.height_at(0.5, 0.5).unwrap_or(0.0) as f32;
    item_bridge.world = gpu::Mat4::translation([0.0, h0, 0.0]) * gpu::Mat4::scale([1.6; 3]);
    // 物品在贴花（100..102）与拖尾（200）之后绘制：半透明涟漪环比地面贴花更靠近相机。
    item_bridge.order = 300;
    let obs = &scene.observers[0];
    let pose = obs.pose();
    let base = spatial::base_camera(&pose);
    let view = sfx::ViewContext {
        observer_id: &obs.id,
        eye: eye_of(&pose),
    };
    let release = 40.0;
    let frames = (scene.duration_ticks * FPS as f64 / 20.0).ceil() as u32 + 1;
    let mut enc = video(&dir.join("astrolabe_with_crystal_ripple.mp4"))?;
    let mut ext = gpu::ExtFrame::new();
    let mut img = gpu::Image::default();
    let mut sheet = Vec::new();
    let mut timing = Timing::default();
    let mut max_draws = 0;
    for i in 0..frames {
        let t = i as f64 * 20.0 / FPS as f64;
        let t0 = Instant::now();
        let fxf = tl.evaluate(t, &view, &*ground);
        let mut frame = gpu::Frame::new(spatial::camera(&pose, &fxf.camera, &base));
        frame.cubes.clone_from(&cubes);
        ext.clear();
        sfx_bridge.append(r, &fxf, [0.0; 3], &mut ext)?;
        let item_t = (t - release) / 2.0;
        if item_t >= 0.0 && item_t <= item.tl.duration_ticks() as f64 {
            let data = item.tl.sample(&item.lib, fx::TickTime::from_ticks(item_t));
            item_bridge.append(r, &item.lib, &data, &mut ext)?;
            // 旧 API 粒子与扩展绘制同帧：几颗加色火花。
            for k in 0..6 {
                let a = k as f32 * 1.047 + item_t as f32;
                let rad = 1.2 + item_t as f32 * 0.25;
                frame.particles.push(gpu::Particle {
                    position: [a.cos() * rad, h0 + 1.0 + item_t as f32 * 0.2, a.sin() * rad],
                    size: 0.25,
                    color: [0.6, 0.9, 1.0, 0.8],
                    blend: gpu::ParticleBlend::Additive,
                    ..Default::default()
                });
            }
        }
        r.render_ext_into(&frame, &ext, &mut img)?;
        timing.0.push(t0.elapsed().as_secs_f64() * 1e3);
        max_draws = max_draws.max(ext.draws.len());
        enc.write_frame(&img)?;
        let tick = t.round();
        if (t - tick).abs() < 1e-9
            && [20.0, 36.0, 40.0, 42.0, 44.0, 46.0, 50.0, 60.0].contains(&tick)
        {
            img.save_png(dir.join(format!("astrolabe_crystal_t{tick:03}.png")))?;
            sheet.push(img.clone());
        }
    }
    enc.finish()?;
    save_sheet(&sheet, 4, &dir.join("astrolabe_crystal_sheet.png"))?;
    sfx_bridge.clear(r)?;
    item_bridge.clear(r)?;
    let after = r.resource_stats();
    checks.add(
        "combined: 清理后资源回到演示前".into(),
        (
            after.textures,
            after.meshes,
            after.ext_meshes,
            after.ext_mesh_bytes,
        ) == (
            before.textures,
            before.meshes,
            before.ext_meshes,
            before.ext_mesh_bytes,
        ),
        json!({}),
    );
    Ok(json!({ "frames": frames, "max_ext_draws": max_draws, "frame_total": timing.summary() }))
}

/// 2× 缩小后按网格拼图。
fn save_sheet(images: &[gpu::Image], cols: usize, path: &Path) -> Res<()> {
    if images.is_empty() {
        return Ok(());
    }
    let (tw, th) = (images[0].width / 2, images[0].height / 2);
    let cols = cols.min(images.len());
    let rows = images.len().div_ceil(cols);
    let gap = 4;
    let w = cols as u32 * (tw + gap) - gap;
    let h = rows as u32 * (th + gap) - gap;
    let mut sheet = gpu::Image::new(w, h);
    for px in sheet.data.chunks_exact_mut(4) {
        px.copy_from_slice(&[20, 20, 24, 255]);
    }
    for (n, img) in images.iter().enumerate() {
        let (ox, oy) = (
            (n % cols) as u32 * (tw + gap),
            (n / cols) as u32 * (th + gap),
        );
        for y in 0..th {
            for x in 0..tw {
                let mut acc = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = img.pixel(2 * x + dx, 2 * y + dy).unwrap_or([0, 0, 0, 255]);
                    for (a, v) in acc.iter_mut().zip(p) {
                        *a += v as u32;
                    }
                }
                let i = (((oy + y) * w + ox + x) * 4) as usize;
                for (d, a) in sheet.data[i..i + 4].iter_mut().zip(acc) {
                    *d = (a / 4) as u8;
                }
            }
        }
    }
    sheet.save_png(path)?;
    Ok(())
}
