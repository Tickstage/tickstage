//! CLI 场景分层 → studio-render 扩展绘制（ExtFrame / 动态网格 / 剔除 / 深度偏置 / ScreenOverlay）的接线回归。
//! 全部在真实 GPU 上运行；没有适配器时打印 SKIP 并跳过。
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_cli::adapter::{AdaptOptions, FrameLayer, SceneFrames};
use studio_cli::diag::Failure;
use studio_cli::imaging::effect_metrics;
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::layers;
use studio_cli::work::{RenderConfig, Session};
use studio_core::{Frame as CoreFrame, Scene};
use studio_render::{
    BlendMode, CullMode, DrawPhase, ExtDraw, ExtFrame, ExtMaterial, ExtMeshData, Frame as RenderFrame, Image,
    Mat4, MeshData, MeshInstance, Renderer, RendererConfig, ResourceStats, Shading,
};

fn root() -> PathBuf {
    Env::from_env().root
}

fn example(name: &str) -> PathBuf {
    root().join(format!("examples/layers/{name}.json"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-gpu-wiring-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn prep(path: &Path) -> Result<Prepared, Failure> {
    prepare(
        &InputSpec::new(path.to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
}

fn gpu(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: w,
        height: h,
        msaa_samples: 1,
        ..Default::default()
    }) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIP: 无 GPU 适配器: {e}");
            None
        }
    }
}

fn has_ffmpeg() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn frames_of(r: &mut Renderer, path: &Path, extra: Vec<Box<dyn FrameLayer>>) -> SceneFrames {
    let p = prep(path).unwrap();
    let mut l = layers::load(&p, &Env::from_env()).unwrap();
    let mut f = SceneFrames::new(
        p.scene.clone(),
        AdaptOptions {
            particles: false,
            ..Default::default()
        },
    );
    for x in l.take_layers().into_iter().chain(extra) {
        f.add_layer(x);
    }
    f.prepare(r).unwrap();
    f
}

/// 一帧：画面 + 本帧旧帧与扩展帧（克隆，便于检查与 release 后复查）。
fn draw(r: &mut Renderer, f: &mut SceneFrames, tick: f64) -> (Image, RenderFrame, ExtFrame) {
    let mut rf = RenderFrame::default();
    f.frame_at(tick, &mut rf).unwrap();
    let mut img = Image::default();
    f.draw(r, &mut rf, &mut img).unwrap();
    (img, rf, f.ext().clone())
}

/// 同一相机只含环境与方块（以及本帧叠层）的背景帧。
fn backdrop(r: &mut Renderer, f: &SceneFrames, rf: &RenderFrame) -> Image {
    let mut b = rf.clone();
    b.particles.clear();
    b.cubes.truncate(f.backdrop_cubes());
    b.meshes.clear();
    b.meshes.extend_from_slice(f.screen_overlays());
    let ext = ExtFrame {
        overlay: f.screen_overlay(),
        ..ExtFrame::default()
    };
    r.render_ext(&b, &ext).unwrap()
}

fn res_key(s: ResourceStats) -> (u32, u32, u32, u64) {
    (s.textures, s.meshes, s.ext_meshes, s.ext_mesh_bytes)
}

fn write_scene(dir: &Path, name: &str, v: &Value) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).unwrap();
    p
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// 把分层样例复制到临时目录（场景与 fx 文件），资源引用改为绝对→相对的样例目录。
fn copy_layers_example(dir: &Path, name: &str) -> Value {
    let mut v = read(&example(name));
    let base = root().join("examples/layers");
    for l in v["x-layers"].as_array_mut().unwrap() {
        for key in ["scene", "pack", "timeline", "model", "inputs"] {
            if let Some(rel) = l.get(key).and_then(Value::as_str) {
                let src = base.join(rel).canonicalize().unwrap();
                if key == "scene" {
                    let dst = dir.join(src.file_name().unwrap());
                    std::fs::copy(&src, &dst).unwrap();
                    l[key] = json!(dst.file_name().unwrap().to_str().unwrap());
                } else {
                    l[key] = json!(rel_from(dir, &src));
                }
            }
        }
    }
    v
}

fn rel_from(dir: &Path, target: &Path) -> String {
    let up = dir.canonicalize().unwrap().components().count() - 1;
    let mut s = "../".repeat(up);
    s.push_str(target.strip_prefix("/").unwrap().to_str().unwrap());
    s
}

/// 每条内置轨道都在扩展帧里得到正确材质：spatial-fx 不受光、带深度偏置、按 double_sided 不剔除、贴花与光带的排序；
/// item-fx 带纹理、背面剔除、Cutout 写深度、Translucent 不写深度且按深度排序。旧帧里不再有它们的网格。
#[test]
fn builtin_tracks_use_ext_materials() {
    let Some(mut r) = gpu(320, 180) else { return };

    let mut f = frames_of(&mut r, &example("stair-sigils"), vec![]);
    let (_, rf, ext) = draw(&mut r, &mut f, 40.0);
    assert!(rf.meshes.is_empty(), "贴花不再走旧网格");
    assert!(!ext.draws.is_empty());
    for d in &ext.draws {
        assert_eq!(d.material.shading, Shading::Unlit);
        assert!(matches!(
            d.material.blend,
            BlendMode::Alpha | BlendMode::Additive
        ));
        assert!(!d.material.depth_write);
        assert!(d.texture.is_none(), "颜色来自顶点色，不再烘焙颜色表纹理");
        assert!(
            (100..=102).contains(&d.order),
            "贴花 sort_order: {}",
            d.order
        );
    }
    assert!(
        ext.draws.iter().any(|d| d.material.depth_bias.constant < 0),
        "贴花带 RenderHints 的深度偏置"
    );
    // spatial-fx 的网格都声明 double_sided（mesh.rs 约定），按 hints 映射为不剔除。
    assert!(
        ext.draws.iter().all(|d| d.material.cull == CullMode::None),
        "double_sided → CullMode::None"
    );
    let st = r.ext_stats();
    assert_eq!(st.draws as usize, ext.draws.len());
    assert!(st.triangles > 0 && st.overlay, "{st:?}");
    f.release(&mut r);

    let mut f = frames_of(&mut r, &example("light-bands"), vec![]);
    let (_, rf, ext) = draw(&mut r, &mut f, 26.0);
    assert!(rf.meshes.is_empty());
    assert!(ext.draws.iter().all(|d| d.order == 200), "光带 sort_order");
    assert!(ext
        .draws
        .iter()
        .all(|d| d.material.blend == BlendMode::Additive));
    assert!(ext.overlay.is_identity(), "light-bands 没有镜头效果");
    f.release(&mut r);

    let mut f = frames_of(&mut r, &example("crystal-ripple"), vec![]);
    let (_, rf, ext) = draw(&mut r, &mut f, 22.0);
    assert!(rf.meshes.is_empty(), "物品不再走旧网格");
    assert!(!ext.draws.is_empty());
    let mut translucent = 0;
    for d in &ext.draws {
        assert!(d.texture.is_some(), "物品保留纹理");
        assert_eq!(d.material.cull, CullMode::Back);
        assert_eq!(d.order, 0, "Interleaved 阶段与旧帧内容（order 0）按深度混排");
        match d.material.blend {
            BlendMode::Opaque => assert!(d.material.depth_write && !d.material.sort_by_depth),
            BlendMode::Alpha => {
                translucent += 1;
                assert!(!d.material.depth_write && d.material.sort_by_depth);
                assert_eq!(d.material.phase, DrawPhase::Interleaved);
            }
            BlendMode::Additive => panic!("item-fx 没有加色材质"),
        }
    }
    assert!(translucent > 0, "涟漪含半透明批次");
    f.release(&mut r);
}

/// 光带的逐顶点颜色在 GPU 上连续插值：一条只有 4 段的光带，横跨屏幕的颜色是连续渐变，
/// 而不是每个三角形一种颜色的阶梯（旧的退化路径）。
#[test]
fn ribbon_vertex_colors_are_continuous() {
    let Some(mut r) = gpu(320, 180) else { return };
    let dir = tmp("gradient");
    let fx = json!({
        "format": "studio-spatial-fx", "version": 1, "id": "grad", "durationTicks": 20,
        "observers": [ { "id": "viewer", "eye": [0, 1, 8], "target": [0, 1, 0], "fovDeg": 50 } ],
        "ribbons": [ {
            "id": "bar", "mode": "billboard",
            "motion": { "kind": "keyframes", "keys": [
                { "tick": 0, "a": [-4, 1, 0] }, { "tick": 4, "a": [4, 1, 0] } ] },
            "style": {
                "lifetimeTicks": 10, "samplesPerTick": 1, "maxSegmentLength": 64, "maxSubdivisions": 1,
                "width": 1.0, "widthStart": 1.0, "widthEnd": 1.0,
                "gradient": [ { "t": 0, "color": [1, 0, 0, 1] }, { "t": 1, "color": [0, 0, 1, 1] } ],
                "blend": "alpha"
            }
        } ]
    });
    write_scene(&dir, "grad.fx.json", &fx);
    let scene = json!({
        "version": 1, "id": "grad", "seed": 1, "durationTicks": 20,
        "camera": { "eye": [0, 1, 8], "target": [0, 1, 0], "fov": 50 },
        "environment": { "sky": [0, 0, 0], "ground": [0, 0, 0], "groundY": -50 },
        "blocks": [], "emitters": [],
        "x-layers": [ { "kind": "spatial-fx", "id": "grad", "scene": "grad.fx.json" } ]
    });
    let path = write_scene(&dir, "grad.json", &scene);
    let mut f = frames_of(&mut r, &path, vec![]);
    let (img, _, ext) = draw(&mut r, &mut f, 4.0);
    assert_eq!(ext.draws.len(), 1);
    let (n_vert, n_tri) = r.ext_mesh_size(ext.draws[0].mesh).unwrap();
    assert!(n_tri <= 16, "只有少量三角形: {n_vert} 顶点 {n_tri} 三角形");
    let y = 90;
    let row: Vec<[u8; 4]> = (0..320).map(|x| img.pixel(x, y).unwrap()).collect();
    // 背景是灰色（天空），光带像素只有红蓝两个分量。
    let lit: Vec<&[u8; 4]> = row.iter().filter(|p| p[1] < 8).collect();
    assert!(lit.len() > 150, "光带横跨屏幕: {}", lit.len());
    let mut reds: Vec<u8> = lit.iter().map(|p| p[0]).collect();
    let max_step = lit
        .windows(2)
        .map(|w| (w[0][0] as i32 - w[1][0] as i32).abs())
        .max()
        .unwrap();
    reds.sort_unstable();
    reds.dedup();
    assert!(
        reds.len() as u32 > 4 * n_tri,
        "红色分量有 {} 个色阶，远多于三角形数 {n_tri}（逐三角形平均色只会有 ≤{n_tri} 个）",
        reds.len()
    );
    assert!(max_step <= 4, "相邻像素色差 {max_step}，应为连续渐变");
    f.release(&mut r);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 贴花带负深度偏置，但仍与场景方块共用深度缓冲：前方的墙挡住它，墙内像素与无贴花的背景逐字节一致。
#[test]
fn decals_are_occluded_by_scene_blocks() {
    let Some(mut r) = gpu(320, 180) else { return };
    let dir = tmp("occlusion");
    let mut v = copy_layers_example(&dir, "stair-sigils");
    let open = write_scene(&dir, "open.json", &v);
    v["blocks"].as_array_mut().unwrap().push(json!(
        { "id": "wall", "position": [0, 1.5, 5], "size": [5, 3, 0.4], "color": [0.9, 0.2, 0.2] }
    ));
    let walled = write_scene(&dir, "walled.json", &v);

    let mut fo = frames_of(&mut r, &open, vec![]);
    let (img_o, rf_o, ext_o) = draw(&mut r, &mut fo, 30.0);
    assert!(ext_o
        .draws
        .iter()
        .any(|d| d.material.depth_bias.constant < 0));
    let back_o = backdrop(&mut r, &fo, &rf_o);
    fo.release(&mut r);
    let mut fw = frames_of(&mut r, &walled, vec![]);
    let (img_w, rf_w, _) = draw(&mut r, &mut fw, 30.0);
    let back_w = backdrop(&mut r, &fw, &rf_w);
    fw.release(&mut r);

    let (w, h) = (img_o.width, img_o.height);
    let (mut hidden, mut leaked, mut visible_elsewhere) = (0, 0, 0);
    for y in 0..h {
        for x in 0..w {
            let wall = back_o.pixel(x, y) != back_w.pixel(x, y);
            let decal_open = img_o.pixel(x, y) != back_o.pixel(x, y);
            if wall && decal_open {
                hidden += 1;
                if img_w.pixel(x, y) != back_w.pixel(x, y) {
                    leaked += 1;
                }
            }
            if !wall && img_w.pixel(x, y) != back_w.pixel(x, y) {
                visible_elsewhere += 1;
            }
        }
    }
    assert!(hidden > 300, "墙确实挡在贴花前面: {hidden}");
    assert_eq!(leaked, 0, "偏置后的贴花穿过了墙: {leaked}/{hidden}");
    assert!(
        visible_elsewhere > 300,
        "墙外贴花照常可见: {visible_elsewhere}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 镜头效果（震动、FOV 冲击、闪白、暗角）只作用于目标观察者：以旁观者身份渲染，
/// 与把这些镜头效果整个删掉的 fx 逐字节一致；目标观察者自己则确实看到它们。
#[test]
fn non_target_observer_is_unaffected() {
    let Some(mut r) = gpu(320, 180) else { return };
    let dir = tmp("observer");
    let base = copy_layers_example(&dir, "stair-sigils");
    let fx_path = dir.join("stair-sigils.fx.json");
    let mut fx = read(&fx_path);
    fx["observers"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "bystander", "eye": [6, 9, 14], "target": [0, 1, -3], "fovDeg": 55 }));
    write_scene(&dir, "stair-sigils.fx.json", &fx);
    let mut calm = fx.clone();
    calm["cameraEffects"] = json!([]);
    write_scene(&dir, "calm.fx.json", &calm);

    let mut by = base.clone();
    by["x-layers"][0]["observer"] = json!("bystander");
    let by = write_scene(&dir, "bystander.json", &by);
    let mut nofx = base.clone();
    nofx["x-layers"][0]["scene"] = json!("calm.fx.json");
    let nofx = write_scene(&dir, "nofx.json", &nofx);
    let target = write_scene(&dir, "viewer.json", &base);

    let mut fb = frames_of(&mut r, &by, vec![]);
    let mut fn_ = frames_of(&mut r, &nofx, vec![]);
    let mut ft = frames_of(&mut r, &target, vec![]);
    for tick in [20.0, 45.0, 47.5, 52.0] {
        let (ib, rb, eb) = draw(&mut r, &mut fb, tick);
        let (inn, rn, _) = draw(&mut r, &mut fn_, tick);
        assert!(eb.overlay.is_identity(), "tick {tick}: 旁观者没有叠层");
        assert_eq!(rb.camera, rn.camera, "tick {tick}: 旁观者相机不受影响");
        assert_eq!(
            ib.data, inn.data,
            "tick {tick}: 旁观者画面应与无镜头效果逐字节一致"
        );
        let (it, rt, et) = draw(&mut r, &mut ft, tick);
        if tick > 44.0 && tick < 53.0 {
            assert!(!et.overlay.is_identity() && et.overlay.flash[3] > 0.0);
            assert_ne!(
                rt.camera, rn.camera,
                "tick {tick}: 目标观察者有震动 / FOV 冲击"
            );
            assert_ne!(it.data, inn.data);
        }
    }
    // 目标观察者的镜头效果结束后（暗角 4..58 收尾），画面回到与无效果逐字节一致。
    let (it, _, et) = draw(&mut r, &mut ft, 70.0);
    let (inn, _, _) = draw(&mut r, &mut fn_, 70.0);
    assert!(et.overlay.is_identity());
    assert_eq!(it.data, inn.data, "效果结束后与无效果逐字节一致");
    for mut f in [fb, fn_, ft] {
        f.release(&mut r);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 只实现旧方法的第三方层：推旧 `MeshInstance`（一个贴屏全屏叠加）并用 `screen_overlays` 声明。
struct LegacyVeil {
    mesh: Option<studio_render::MeshId>,
    pushed: usize,
}

impl FrameLayer for LegacyVeil {
    fn name(&self) -> &str {
        "legacy-veil"
    }
    fn prepare(&mut self, r: &mut Renderer) -> Result<(), String> {
        let id = r
            .create_mesh(&MeshData {
                positions: vec![[-50.0, 0.3, -50.0], [50.0, 0.3, -50.0], [50.0, 0.3, 50.0]],
                uvs: vec![],
                indices: vec![0, 2, 1],
            })
            .map_err(|e| e.to_string())?;
        self.mesh = Some(id);
        Ok(())
    }
    fn contribute(&mut self, _: &Scene, _: &CoreFrame, _: &mut RenderFrame) -> Result<(), String> {
        Ok(())
    }
    fn upload(&mut self, _: &mut Renderer, out: &mut RenderFrame) -> Result<(), String> {
        out.meshes.push(MeshInstance {
            color: [0.2, 0.9, 0.3, 0.5],
            blend: BlendMode::Alpha,
            emissive: 1.0,
            ..MeshInstance::new(self.mesh.unwrap(), Mat4::IDENTITY)
        });
        self.pushed = 1;
        Ok(())
    }
    fn screen_overlays(&self) -> usize {
        self.pushed
    }
    fn release(&mut self, r: &mut Renderer) {
        if let Some(id) = self.mesh.take() {
            let _ = r.remove_mesh(id);
        }
    }
}

/// 旧式第三方层与内置扩展轨道同场：旧网格照常绘制、旧式叠加照常进入背景帧，两者共用一张深度缓冲。
#[test]
fn legacy_third_party_layer_still_renders() {
    let Some(mut r) = gpu(320, 180) else { return };
    let before = res_key(r.resource_stats());
    let veil = || -> Box<dyn FrameLayer> {
        Box::new(LegacyVeil {
            mesh: None,
            pushed: 0,
        })
    };
    let mut plain = frames_of(&mut r, &example("crystal-ripple"), vec![]);
    let (img_plain, _, _) = draw(&mut r, &mut plain, 22.0);
    plain.release(&mut r);
    let mut f = frames_of(&mut r, &example("crystal-ripple"), vec![veil()]);
    let (img, rf, ext) = draw(&mut r, &mut f, 22.0);
    assert_eq!(rf.meshes.len(), 1, "旧层的网格在旧帧里");
    assert!(!ext.draws.is_empty(), "内置物品轨道在扩展帧里");
    assert_eq!(f.screen_overlays().len(), 1, "旧式叠加被收集给封面背景帧");
    assert!(
        effect_metrics(&img, &img_plain, 2).ratio > 0.2,
        "旧层确实画出来了"
    );
    f.release(&mut r);
    assert_eq!(
        res_key(r.resource_stats()),
        before,
        "旧层与扩展层都释放干净"
    );
}

/// 每条轨道（含六轨合奏）：随机顺序、重复取帧逐字节确定；release 后所有 GPU 资源回到基线，
/// 旧帧与扩展帧里的句柄都已失效（不会串到下一个作品）；同一渲染器之后照常可用。
#[test]
fn random_access_is_deterministic_and_resources_return_to_baseline() {
    let Some(mut r) = gpu(256, 144) else { return };
    let baseline = res_key(r.resource_stats());
    let mut exercised_ext = 0;
    for (name, ticks) in [
        ("crystal-ripple", [30.5, 12.0, 30.5, 22.0, 30.5]),
        ("prism-ward", [60.0, 20.0, 60.0, 110.0, 60.0]),
        ("star-rite", [50.0, 5.0, 50.0, 90.0, 50.0]),
        ("stair-sigils", [45.0, 10.0, 45.0, 70.0, 45.0]),
        ("light-bands", [26.0, 60.0, 26.0, 8.0, 26.0]),
        ("ensemble", [80.0, 20.0, 80.0, 130.0, 80.0]),
    ] {
        let mut f = frames_of(&mut r, &example(name), vec![]);
        let shots: Vec<(Image, RenderFrame, ExtFrame)> =
            ticks.iter().map(|t| draw(&mut r, &mut f, *t)).collect();
        for k in [2, 4] {
            assert_eq!(
                shots[0].0.data, shots[k].0.data,
                "{name}: 重复取同一时刻应逐字节一致"
            );
        }
        let peak = res_key(r.resource_stats());
        f.release(&mut r);
        assert_eq!(
            res_key(r.resource_stats()),
            baseline,
            "{name}: release 后资源回到基线（峰值 {peak:?}）"
        );
        let (_, rf, ext) = &shots[0];
        if !ext.draws.is_empty() {
            exercised_ext += 1;
            assert!(
                r.render_ext(rf, ext).is_err(),
                "{name}: release 后扩展网格应已删除"
            );
        }
        if !rf.meshes.is_empty() {
            assert!(r.render(rf).is_err(), "{name}: release 后旧网格应已删除");
        }
        // 全新转换器取同一时刻与随机取帧结果一致。
        let mut fresh = frames_of(&mut r, &example(name), vec![]);
        let (img, _, _) = draw(&mut r, &mut fresh, ticks[0]);
        assert_eq!(img.data, shots[0].0.data, "{name}: 与全新转换器一致");
        // 释放后同一转换器可再次使用（缓存按需重建）。
        fresh.release(&mut r);
        let (again, _, _) = draw(&mut r, &mut fresh, ticks[0]);
        assert_eq!(again.data, shots[0].0.data, "{name}: release 后再用");
        fresh.release(&mut r);
        assert_eq!(res_key(r.resource_stats()), baseline);
    }
    assert!(
        exercised_ext >= 4,
        "扩展路径被 item-fx / spatial-fx / ensemble 覆盖"
    );
}

/// 某层在第 n 帧上传失败（第三方层）或提交了已失效的扩展网格：报错、不污染之后的帧和下一个作品。
struct Flaky {
    fail_at: f64,
    tick: f64,
    stale: Option<studio_render::ExtMeshId>,
}

impl FrameLayer for Flaky {
    fn name(&self) -> &str {
        "flaky"
    }
    fn contribute(&mut self, _: &Scene, f: &CoreFrame, _: &mut RenderFrame) -> Result<(), String> {
        self.tick = f.tick;
        Ok(())
    }
    fn upload(&mut self, _: &mut Renderer, _: &mut RenderFrame) -> Result<(), String> {
        unreachable!("实现了 upload_ext 的层不再走 upload")
    }
    fn upload_ext(
        &mut self,
        r: &mut Renderer,
        _: &mut RenderFrame,
        ext: &mut ExtFrame,
    ) -> Result<(), String> {
        if self.tick == self.fail_at {
            return Err("模拟上传失败".into());
        }
        if self.tick == self.fail_at + 1.0 {
            // 已删除的扩展网格：渲染时报 UnknownMesh。
            let id = r
                .create_ext_mesh(&ExtMeshData::new())
                .map_err(|e| e.to_string())?;
            r.remove_ext_mesh(id).map_err(|e| e.to_string())?;
            self.stale = Some(id);
            ext.draws
                .push(ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha()));
        }
        Ok(())
    }
}

#[test]
fn errors_do_not_poison_frames_or_session() {
    let Some(mut r) = gpu(256, 144) else { return };
    let baseline = res_key(r.resource_stats());
    let flaky = || -> Box<dyn FrameLayer> {
        Box::new(Flaky {
            fail_at: 40.0,
            tick: 0.0,
            stale: None,
        })
    };
    let mut f = frames_of(&mut r, &example("ensemble"), vec![flaky()]);
    let (good, _, _) = draw(&mut r, &mut f, 80.0);
    let mut rf = RenderFrame::default();
    let mut img = Image::default();
    f.frame_at(40.0, &mut rf).unwrap();
    let e = f.draw(&mut r, &mut rf, &mut img).unwrap_err();
    assert!(e.to_string().contains("模拟上传失败"), "{e}");
    assert!(f.ext().draws.is_empty(), "出错帧的扩展帧被清空");
    f.frame_at(41.0, &mut rf).unwrap();
    let e = f.draw(&mut r, &mut rf, &mut img).unwrap_err();
    assert!(e.to_string().contains("网格"), "已删除的扩展网格: {e}");
    let (again, _, _) = draw(&mut r, &mut f, 80.0);
    assert_eq!(again.data, good.data, "出错后同一转换器照常出图");
    f.release(&mut r);
    assert_eq!(res_key(r.resource_stats()), baseline);

    if !has_ffmpeg() {
        eprintln!("SKIP: 会话部分需要 ffmpeg");
        return;
    }
    // 会话层面：一个作品中途失败后，同一会话再渲合奏，与全新会话逐帧一致。
    let cfg = RenderConfig {
        width: 192,
        height: 108,
        fps: 10,
        msaa: 1,
        strip_count: 3,
        ..Default::default()
    };
    let out = tmp("session");
    let p = prep(&example("ensemble")).unwrap();
    let mut s = Session::new(cfg.clone(), Env::from_env());
    let mut frames = s.frames_for(&p, vec![flaky()]).unwrap();
    assert!(s.render_ticks(&mut frames, &[10.0, 40.0, 60.0]).is_err());
    frames.release(s.renderer().unwrap());
    let (ra, fa) = s.render_work(prep(&example("ensemble")), &out.join("a"));
    assert!(fa.is_none(), "{ra}");
    let (rb, fb) =
        Session::new(cfg, Env::from_env()).render_work(prep(&example("ensemble")), &out.join("b"));
    assert!(fb.is_none(), "{rb}");
    assert_eq!(ra["stats"]["frameDigest"], rb["stats"]["frameDigest"]);
    assert_eq!(
        ra["stats"]["cover"]["sha256"],
        rb["stats"]["cover"]["sha256"]
    );
    let _ = std::fs::remove_dir_all(&out);
}

/// item-fx 的 `cull`：默认 back（原版），可选 none（双面）；两者画面不同，非法值是配置错误。
#[test]
fn item_cull_is_selectable() {
    let Some(mut r) = gpu(320, 180) else { return };
    let dir = tmp("cull");
    let mut v = copy_layers_example(&dir, "crystal-ripple");
    let back = write_scene(&dir, "back.json", &v);
    for l in v["x-layers"].as_array_mut().unwrap() {
        l["cull"] = json!("none");
    }
    let none = write_scene(&dir, "none.json", &v);
    let mut fb = frames_of(&mut r, &back, vec![]);
    let mut fnn = frames_of(&mut r, &none, vec![]);
    let (ib, _, eb) = draw(&mut r, &mut fb, 22.0);
    let (inn, _, en) = draw(&mut r, &mut fnn, 22.0);
    assert!(eb.draws.iter().all(|d| d.material.cull == CullMode::Back));
    assert!(en.draws.iter().all(|d| d.material.cull == CullMode::None));
    let diff = ib
        .data
        .chunks_exact(4)
        .zip(inn.data.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(diff > 100, "背面剔除改变了可见像素: {diff}");
    assert_eq!(fnn.layer_reports()[0]["stats"]["cull"], "none");
    fb.release(&mut r);
    fnn.release(&mut r);

    for l in v["x-layers"].as_array_mut().unwrap() {
        l["cull"] = json!("front");
    }
    let bad = write_scene(&dir, "bad.json", &v);
    let p = prep(&bad).unwrap();
    let f = layers::load(&p, &Env::from_env()).err().unwrap();
    assert_eq!(f.first_code(), "layer_bad_value");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 作品报告：分层作品带扩展绘制统计，fidelity 不再含过时的“稳定 API 无顶点色 / 无剔除 / 无偏置”说明；
/// 不带分层的作品报告格式不变（没有 extDraw）。
#[test]
fn reports_describe_real_wiring() {
    if gpu(16, 16).is_none() || !has_ffmpeg() {
        eprintln!("SKIP: 需要 GPU 与 ffmpeg");
        return;
    }
    let cfg = RenderConfig {
        width: 192,
        height: 108,
        fps: 10,
        msaa: 1,
        strip_count: 3,
        ..Default::default()
    };
    let out = tmp("reports");
    let mut s = Session::new(cfg, Env::from_env());
    let (res, f) = s.render_work(prep(&example("ensemble")), &out);
    assert!(f.is_none(), "{res}");
    assert!(res["warnings"].as_array().unwrap().is_empty(), "{res}");
    let report = std::fs::read_to_string(out.join("layers-ensemble/report.json")).unwrap();
    for stale in [
        "稳定 API",
        "平均色",
        "无背面剔除",
        "无深度偏置",
        "近裁剪面",
        "无顶点色",
    ] {
        assert!(!report.contains(stale), "报告仍含过时说明 {stale:?}");
    }
    let v: Value = serde_json::from_str(&report).unwrap();
    let ed = &v["stats"]["extDraw"];
    assert!(ed["peakDraws"].as_u64().unwrap() > 0, "{ed}");
    assert!(ed["peakTriangles"].as_u64().unwrap() > 0, "{ed}");
    assert!(ed["framesScreenOverlay"].as_u64().unwrap() > 0, "{ed}");

    let (res, f) = s.render_work(prep(&root().join("fixtures/core/minimal.json")), &out);
    assert!(f.is_none(), "{res}");
    let id = res["id"].as_str().unwrap();
    let v = read(&out.join(id).join("report.json"));
    assert!(v["stats"].get("extDraw").is_none(), "无分层作品报告不变");
    let _ = std::fs::remove_dir_all(&out);
}
