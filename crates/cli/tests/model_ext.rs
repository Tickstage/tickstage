
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_cli::adapter::{AdaptOptions, FrameLayer, SceneFrames, EXT_FRAME_UNRENDERED};
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec};
use studio_cli::layers;
use studio_core::{Frame as CoreFrame, Scene};
use studio_render::{
    BlendMode, CullMode, DrawPhase, ExtFrame, Frame as RenderFrame, Image, Mat4, MeshData,
    MeshInstance, Renderer, RendererConfig, ResourceStats,
};

const W: u32 = 480;
const H: u32 = 120;
const SCALE: f64 = 2.0;
const DIST: f64 = 6.0;
const FOV: f64 = 30.0;

fn gpu() -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: W,
        height: H,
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

fn root() -> PathBuf {
    Env::from_env().root
}

fn fixture() -> PathBuf {
    root().join("crates/cli/tests/fixtures/model_sides/model_sides.bbmodel")
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("studio-model-ext-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn rel_from(dir: &Path, target: &Path) -> String {
    let dir = dir.canonicalize().unwrap();
    let a: Vec<_> = dir.components().collect();
    let b: Vec<_> = target.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(
        b[common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    parts.join("/")
}

fn element_x(i: usize) -> f64 {
    (-36.0 + 8.0 * i as f64 + 3.0) / 16.0 * SCALE
}

const CENTER_Y: f64 = 3.0 / 16.0 * SCALE;
const OFFSET_X: f64 = -3.0 / 16.0 * SCALE;

fn scene_json(dir: &Path, extra_layers: Vec<Value>) -> PathBuf {
    let cx = (element_x(0) + element_x(9)) * 0.5 + OFFSET_X;
    let eye = |z: f64| json!([cx, CENTER_Y, z]);
    let target = json!([cx, CENTER_Y, 0.0]);
    let mut layers = vec![json!({
        "kind": "model", "id": "sides", "model": rel_from(dir, &fixture()),
        "play": [{"animation": "show", "mode": "loop"}],
        "offset": [OFFSET_X, 0.0, 0.0], "scale": SCALE
    })];
    layers.extend(extra_layers);
    let v = json!({
        "version": 1, "id": "model-ext", "seed": 1, "durationTicks": 40,
        "camera": {
            "eye": eye(DIST), "target": target, "fov": FOV,
            "keyframes": [
                {"tick": 0, "eye": eye(DIST), "target": target, "fov": FOV},
                {"tick": 10, "eye": eye(DIST), "target": target, "fov": FOV},
                {"tick": 20, "eye": eye(-DIST), "target": target, "fov": FOV},
                {"tick": 30, "eye": eye(-DIST), "target": target, "fov": FOV}
            ]
        },
        "environment": {"sky": [0.1, 0.1, 0.15], "ground": [0.2, 0.2, 0.25], "groundY": -5},
        "blocks": [], "emitters": [],
        "x-layers": layers
    });
    let p = dir.join("scene.json");
    std::fs::write(&p, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    p
}

fn frames_of(r: &mut Renderer, path: &Path, extra: Vec<Box<dyn FrameLayer>>) -> SceneFrames {
    let p = prepare(
        &InputSpec::new(path.to_string_lossy(), BuildArgs::default()),
        &Env::from_env(),
    )
    .unwrap();
    let mut l = layers::load(&p, &Env::from_env()).unwrap();
    assert!(l.notices.is_empty(), "夹具场景无静态警告: {:?}", l.notices);
    let mut f = SceneFrames::new(p.scene.clone(), AdaptOptions::default());
    for x in l.take_layers().into_iter().chain(extra) {
        f.add_layer(x);
    }
    f.prepare(r).unwrap();
    f
}

struct Shot {
    img: Image,
    bg: Image,
    rf: RenderFrame,
    ext: ExtFrame,
}

fn shot(r: &mut Renderer, f: &mut SceneFrames, tick: f64) -> Shot {
    let mut rf = RenderFrame::default();
    f.frame_at(tick, &mut rf).unwrap();
    let mut img = Image::default();
    f.draw(r, &mut rf, &mut img).unwrap();
    let ext = f.ext().clone();
    let mut b = rf.clone();
    b.cubes.truncate(f.backdrop_cubes());
    b.meshes.clear();
    b.particles.clear();
    let bg = r.render(&b).unwrap();
    Shot { img, bg, rf, ext }
}

fn pixel_of(x_layer: f64, y_layer: f64, front: bool) -> (u32, u32) {
    let cx = (element_x(0) + element_x(9)) * 0.5 + OFFSET_X;
    let half_h = DIST * (FOV.to_radians() * 0.5).tan();
    let half_w = half_h * W as f64 / H as f64;
    let dx = x_layer + OFFSET_X - cx;
    let nx = if front { dx / half_w } else { -dx / half_w };
    let ny = (y_layer - CENTER_Y) / half_h;
    (
        ((nx + 1.0) * 0.5 * W as f64) as u32,
        ((1.0 - ny) * 0.5 * H as f64) as u32,
    )
}

fn px(img: &Image, at: (u32, u32)) -> [i32; 3] {
    let p = img.pixel(at.0, at.1).unwrap();
    [p[0] as i32, p[1] as i32, p[2] as i32]
}

fn diff(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|k| (a[k] - b[k]).abs()).max().unwrap()
}

fn visible(s: &Shot, i: usize, dx_frac: f64, front: bool) -> bool {
    let at = pixel_of(element_x(i) + dx_frac * 0.75, CENTER_Y, front);
    diff(px(&s.img, at), px(&s.bg, at)) > 12
}

fn color(s: &Shot, i: usize, dx_frac: f64, front: bool) -> [i32; 3] {
    px(&s.img, pixel_of(element_x(i) + dx_frac * 0.75, CENTER_Y, front))
}

fn res_key(s: ResourceStats) -> (u32, u32, u32, u64) {
    (s.textures, s.meshes, s.ext_meshes, s.ext_mesh_bytes)
}

#[test]
fn model_culls_by_semantics_and_keeps_material_features() {
    let Some(mut r) = gpu() else { return };
    let baseline = res_key(r.resource_stats());
    let dir = tmp("sides");
    let scene = scene_json(&dir, vec![]);
    let mut f = frames_of(&mut r, &scene, vec![]);

    let front = shot(&mut r, &mut f, 3.0);
    assert!(front.rf.meshes.is_empty(), "model 不再走旧网格");
    assert_eq!(
        front.ext.draws.len(),
        9,
        "9 种材质 → 9 个批次（cube 与 mesh 共用 opaque 贴图，合成一批）"
    );
    let mut seen = Vec::new();
    for d in &front.ext.draws {
        let m = d.material;
        assert_eq!(d.order, 0);
        match m.blend {
            BlendMode::Opaque => assert!(m.depth_write),
            BlendMode::Alpha | BlendMode::Additive => {
                assert!(!m.depth_write);
                assert_eq!(m.phase, DrawPhase::Interleaved);
            }
        }
        seen.push((m.blend, m.cull));
    }
    let doubles = seen.iter().filter(|(_, c)| *c == CullMode::None).count();
    assert_eq!(doubles, 2, "double 与 glass 两张双面贴图: {seen:?}");
    assert!(seen.contains(&(BlendMode::Alpha, CullMode::Back)));
    assert!(seen.contains(&(BlendMode::Additive, CullMode::Back)));
    assert!(seen.contains(&(BlendMode::Alpha, CullMode::None)));

    for i in 0..10 {
        assert!(visible(&front, i, 0.0, true), "正面元素 {i} 可见");
    }
    assert!(visible(&front, 2, -0.25, true), "镂空左半实心");
    assert!(!visible(&front, 2, 0.25, true), "镂空右半丢弃");
    let (l, rr) = (color(&front, 7, -0.25, true), color(&front, 7, 0.25, true));
    assert!(l[0] + 40 < rr[0], "镜像后左绿右黄: 左 {l:?} 右 {rr:?}");
    let c3 = color(&front, 5, 0.0, true);
    assert!(c3[0] > c3[1] + 60, "第 0 帧品红: {c3:?}");
    let s7 = shot(&mut r, &mut f, 7.0);
    let c7 = color(&s7, 5, 0.0, true);
    assert!(c7[1] > c7[0] + 60, "第 1 帧青: {c7:?}");
    let s0 = shot(&mut r, &mut f, 0.0);
    let a = color(&s0, 8, -0.25, true);
    assert!(a[0] > a[2] + 60, "tick 0 左红: {a:?}");
    let s10 = shot(&mut r, &mut f, 10.0);
    let b = color(&s10, 8, -0.25, true);
    assert!(b[2] > b[0] + 60, "tick 10 左蓝: {b:?}");
    let add = color(&front, 4, 0.0, true);
    let bg = px(&front.bg, pixel_of(element_x(4), CENTER_Y, true));
    assert!(add[1] > bg[1] + 40, "加色: {add:?} vs {bg:?}");

    let back = shot(&mut r, &mut f, 25.0);
    for i in 0..10 {
        let want = matches!(i, 6 | 9);
        assert_eq!(
            visible(&back, i, 0.0, false),
            want,
            "背面元素 {i} 可见性应为 {want}"
        );
    }

    let peak = res_key(r.resource_stats());
    for t in [3.0, 25.0, 7.0, 0.0, 10.0] {
        shot(&mut r, &mut f, t);
    }
    assert_eq!(res_key(r.resource_stats()), peak, "池复用，不增长");
    let report = f.layer_reports()[0].clone();
    assert_eq!(report["stats"]["dynamicMeshPool"], 9);
    assert_eq!(report["stats"]["singleSidedBatches"], 7);
    let codes: Vec<&str> = report["limits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        ["translucent_center_sort", "translucent_batch_unsorted"]
    );
    f.release(&mut r);
    assert_eq!(res_key(r.resource_stats()), baseline);
    let again = shot(&mut r, &mut f, 25.0);
    assert_eq!(again.img.data, back.img.data);
    f.release(&mut r);
}

struct Sheet {
    x: f32,
    z: f32,
    color: [f32; 4],
}

impl FrameLayer for Sheet {
    fn name(&self) -> &str {
        "sheet"
    }
    fn contribute(&mut self, _: &Scene, _: &CoreFrame, out: &mut RenderFrame) -> Result<(), String> {
        out.cubes.push(
            studio_render::Cube::new([self.x - 0.6, 0.0, self.z], [self.x + 0.6, 0.8, self.z])
                .with_color(self.color)
                .with_blend(BlendMode::Alpha)
                .with_emissive(1.0),
        );
        Ok(())
    }
}

#[test]
fn translucent_model_and_legacy_cube_sort_both_ways() {
    let Some(mut r) = gpu() else { return };
    let dir = tmp("swap");
    let scene = scene_json(&dir, vec![]);
    let glass_x = (element_x(9) + OFFSET_X) as f32;
    let red = [1.0, 0.1, 0.1, 0.5];
    let at = |front| pixel_of(element_x(9), CENTER_Y, front);
    let run = |r: &mut Renderer, z: Option<f32>, tick: f64| -> ([i32; 3], [i32; 3]) {
        let extra: Vec<Box<dyn FrameLayer>> = match z {
            Some(z) => vec![Box::new(Sheet {
                x: glass_x,
                z,
                color: red,
            })],
            None => vec![],
        };
        let mut f = frames_of(r, &scene, extra);
        let s = shot(r, &mut f, tick);
        f.release(r);
        let front = tick < 15.0;
        (px(&s.img, at(front)), px(&s.bg, at(front)))
    };
    for (tick, front) in [(3.0, true), (25.0, false)] {
        let (glass_only, bg) = run(&mut r, None, tick);
        let am = [0, 1, 2].map(|k| glass_only[k] as f64 - bg[k] as f64 * 0.498);
        let red8 = red.map(|v| v as f64 * 255.0);
        let near_z = if front { 0.5 } else { -0.5 };
        let (cube_near, _) = run(&mut r, Some(near_z), tick);
        let (cube_far, _) = run(&mut r, Some(-near_z), tick);
        let expect_cube_near = [0, 1, 2].map(|k| red8[k] * 0.5 + 0.5 * glass_only[k] as f64);
        let expect_cube_far =
            [0, 1, 2].map(|k| am[k] + 0.498 * (red8[k] * 0.5 + bg[k] as f64 * 0.5));
        let close = |p: [i32; 3], e: [f64; 3]| (0..3).all(|k| (p[k] as f64 - e[k]).abs() <= 4.0);
        assert!(
            close(cube_near, expect_cube_near),
            "{}: 方块在前 {cube_near:?}，期望 {expect_cube_near:?}",
            if front { "正面" } else { "背面" }
        );
        assert!(
            close(cube_far, expect_cube_far),
            "{}: 方块在后 {cube_far:?}，期望 {expect_cube_far:?}",
            if front { "正面" } else { "背面" }
        );
        assert!(diff(cube_near, cube_far) > 10, "互换后像素不同");
    }
}

struct LegacyQuad {
    mesh: Option<studio_render::MeshId>,
}

impl FrameLayer for LegacyQuad {
    fn name(&self) -> &str {
        "legacy-quad"
    }
    fn prepare(&mut self, r: &mut Renderer) -> Result<(), String> {
        let id = r
            .create_mesh(&MeshData {
                positions: vec![[-1.0, -0.5, 0.2], [1.0, -0.5, 0.2], [1.0, 1.0, 0.2]],
                uvs: vec![],
                indices: vec![0, 1, 2],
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
            color: [0.9, 0.6, 0.2, 1.0],
            ..MeshInstance::new(self.mesh.unwrap(), Mat4::IDENTITY)
        });
        Ok(())
    }
    fn release(&mut self, r: &mut Renderer) {
        if let Some(id) = self.mesh.take() {
            let _ = r.remove_mesh(id);
        }
    }
}

fn plain_scene(dir: &Path) -> PathBuf {
    let v = json!({
        "version": 1, "id": "legacy-only", "seed": 1, "durationTicks": 20,
        "camera": {"eye": [0, 0.5, 4], "target": [0, 0.2, 0], "fov": 50},
        "environment": {"sky": [0.1, 0.1, 0.15], "ground": [0.2, 0.2, 0.25], "groundY": -1},
        "blocks": [], "emitters": []
    });
    let p = dir.join("plain.json");
    std::fs::write(&p, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    p
}

#[test]
fn legacy_upload_keeps_pure_legacy_and_refuses_to_drop_ext() {
    let Some(mut r) = gpu() else { return };
    let dir = tmp("legacy");
    let mut f = frames_of(
        &mut r,
        &plain_scene(&dir),
        vec![Box::new(LegacyQuad { mesh: None })],
    );
    let mut rf = RenderFrame::default();
    f.frame_at(5.0, &mut rf).unwrap();
    f.upload(&mut r, &mut rf).expect("纯旧层仍可用旧接口");
    let old = r.render(&rf).unwrap();
    let mut rf2 = RenderFrame::default();
    f.frame_at(5.0, &mut rf2).unwrap();
    let mut img = Image::default();
    f.draw(&mut r, &mut rf2, &mut img).unwrap();
    assert_eq!(old, img, "纯旧层：upload + render 与 draw 逐字节一致");
    f.release(&mut r);

    let mut f = frames_of(
        &mut r,
        &scene_json(&dir, vec![]),
        vec![Box::new(LegacyQuad { mesh: None })],
    );
    let mut rf = RenderFrame::default();
    f.frame_at(3.0, &mut rf).unwrap();
    let e = f.upload(&mut r, &mut rf).unwrap_err();
    assert_eq!(e.code(), EXT_FRAME_UNRENDERED);
    let msg = e.to_string();
    assert!(msg.starts_with("layer sides: ext_frame_unrendered"), "{msg}");
    assert!(
        msg.contains("SceneFrames::draw") && msg.contains("render_ext_into"),
        "附迁移提示: {msg}"
    );
    assert_eq!(rf.meshes.len(), 1, "旧层内容仍在旧帧里");
    assert_eq!(f.ext().draws.len(), 9, "扩展帧保留，可直接改用 render_ext_into");
    let recovered = r.render_ext(&rf, f.ext()).unwrap();
    let mut rf2 = RenderFrame::default();
    f.frame_at(3.0, &mut rf2).unwrap();
    let mut img = Image::default();
    f.draw(&mut r, &mut rf2, &mut img).unwrap();
    assert_eq!(recovered, img, "按提示迁移后与 draw 一致");
    let mut rf3 = RenderFrame::default();
    f.frame_at(3.0, &mut rf3).unwrap();
    let ext = f.upload_ext(&mut r, &mut rf3).unwrap().clone();
    assert_eq!(r.render_ext(&rf3, &ext).unwrap(), img);
    f.release(&mut r);
}

#[test]
fn frame_interpolation_is_diagnosed() {
    let dir = tmp("interp");
    let mut model: Value = serde_json::from_slice(&std::fs::read(fixture()).unwrap()).unwrap();
    for t in model["textures"].as_array_mut().unwrap() {
        if t["name"] == "sequence.png" {
            t["frame_interpolate"] = json!(true);
        }
    }
    std::fs::write(dir.join("interp.bbmodel"), model.to_string()).unwrap();
    let scene = |ack: bool| {
        let mut l = json!({"kind": "model", "id": "m", "model": "interp.bbmodel",
                           "play": [{"animation": "show", "mode": "loop"}]});
        if ack {
            l["acknowledge"] = json!(["approximations"]);
        }
        let v = json!({"version": 1, "id": "interp", "seed": 1, "durationTicks": 20,
            "camera": {"eye": [0, 1, 4], "target": [0, 0, 0], "fov": 50},
            "environment": {"sky": [0.1, 0.1, 0.1], "ground": [0.2, 0.2, 0.2], "groundY": 0},
            "blocks": [], "emitters": [], "x-layers": [l]});
        let p = dir.join(format!("interp-{ack}.json"));
        std::fs::write(&p, v.to_string()).unwrap();
        let p = prepare(
            &InputSpec::new(p.to_string_lossy(), BuildArgs::default()),
            &Env::from_env(),
        )
        .unwrap();
        layers::load(&p, &Env::from_env()).unwrap()
    };
    let l = scene(false);
    let codes: Vec<&str> = l.notices.iter().map(|n| n.code.as_str()).collect();
    assert_eq!(codes, ["model_frame_interpolation_unrendered"]);
    assert!(scene(true).notices.is_empty(), "确认后不再是警告");
}
