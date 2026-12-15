use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use studio_item_fx::texture::encode_png;
use studio_item_fx::{
    demo, AlphaKind, AssetLibrary, DiagCode, DisplayContext, FrameData, Material, Severity, TickTime, Timeline, TimelineSpec,
};

fn examples_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/item-fx")
}

fn demo_setup() -> (AssetLibrary, Timeline) {
    let mut lib = AssetLibrary::open(examples_dir().join("crystal_ripple_pack")).unwrap();
    let spec = Timeline::load_spec(examples_dir().join("crystal_ripple.timeline.json")).unwrap();
    let tl = Timeline::compile(&spec, &mut lib).unwrap();
    (lib, tl)
}

fn at(tl: &Timeline, lib: &AssetLibrary, t: f64) -> FrameData {
    tl.sample(lib, TickTime::from_ticks(t))
}

fn entity<'a>(f: &'a FrameData, id: &str) -> Option<&'a studio_item_fx::EntityFrame> {
    f.entities.iter().find(|e| e.id == id)
}

/// 临时资源包（测试结束删除）。
struct TempPack(PathBuf);

impl TempPack {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("studio-item-fx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("pack.mcmeta"), r#"{"pack":{"description":"t","min_format":75,"max_format":75}}"#).unwrap();
        Self(p)
    }
    fn file(&self, rel: &str, bytes: impl AsRef<[u8]>) -> &Self {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
        self
    }
    fn json(&self, rel: &str, v: Value) -> &Self {
        self.file(rel, serde_json::to_vec(&v).unwrap())
    }
    fn item(&self, name: &str, model: &str) -> &Self {
        self.json(&format!("assets/t/items/{name}.json"), json!({"model": {"type": "minecraft:model", "model": model}}))
    }
    fn texture(&self, rel: &str, w: u32, h: u32, rgba: &[u8]) -> &Self {
        self.file(rel, encode_png(w, h, rgba))
    }
}

impl Drop for TempPack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn solid(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    (0..w * h).flat_map(|_| c).collect()
}

fn codes(lib: &AssetLibrary) -> Vec<(Severity, DiagCode)> {
    lib.diagnostics().iter().map(|d| (d.severity, d.code)).collect()
}

fn has(lib: &AssetLibrary, sev: Severity, code: DiagCode) -> bool {
    codes(lib).contains(&(sev, code))
}

// ---------------- 示例：六帧逐 tick 切换真实模型 ----------------

#[test]
fn each_tick_switches_to_a_different_real_model() {
    let (lib, tl) = demo_setup();
    assert!(!lib.has_errors(), "示例包不应有错误：{:#?}", lib.diagnostics());
    assert!(lib.diagnostics().iter().all(|d| d.severity == Severity::Info), "示例包不应有警告：{:#?}", lib.diagnostics());
    assert_eq!(tl.duration_ticks(), 6);

    type Signature = (Vec<[i32; 3]>, BTreeSet<(u32, [i32; 2])>, String);
    let mut prev: Option<Signature> = None;
    for tick in 0..6u64 {
        let f = tl.sample(&lib, TickTime { tick, frac: 0.0 });
        let e = entity(&f, "ripple").expect("主实体存活");
        assert_eq!(e.item_model, demo::frame_item_id(tick as usize));
        assert_eq!(e.layers.len(), 1);
        let layer = &e.layers[0];
        assert!(!layer.model.missing);
        // 模型空间（不含实体变换）的几何与 UV 签名：证明换的是模型本身，而不是贴图或整体变换。
        let mut pos: Vec<[i32; 3]> = layer.model.batches.iter().flat_map(|b| &b.positions).map(|p| p.map(|v| (v * 1024.0).round() as i32)).collect();
        pos.sort();
        let uvs: BTreeSet<(u32, [i32; 2])> = layer.model.batches.iter().flat_map(|b| b.uvs.iter().map(move |uv| (b.texture.0, uv.map(|v| (v * 1024.0).round() as i32)))).collect();
        let world = f.world_triangles();
        assert!(!world.is_empty());
        if let Some((pp, pu, pm)) = &prev {
            assert_ne!(&pos, pp, "tick {tick} 的模型空间几何必须变化");
            assert_ne!(&uvs, pu, "tick {tick} 的纹理/UV 必须变化");
            assert_ne!(&layer.model_id.to_string(), pm);
        }
        prev = Some((pos, uvs, layer.model_id.to_string()));
    }
    // 包围盒逐帧扩张（涟漪向外传播）。
    let widths: Vec<f32> = (0..6).map(|i| {
        let m = lib.cached_item(&demo::frame_item_id(i)).unwrap().layers[0].model.clone();
        let (lo, hi) = m.bounds.unwrap();
        hi[0] - lo[0]
    }).collect();
    assert!(widths.windows(2).all(|w| w[1] > w[0]), "{widths:?}");
}

#[test]
fn frame_rate_landing_points() {
    let (lib, tl) = demo_setup();
    let models = |fps: u32, slow: u32| -> Vec<String> {
        (0..tl.frame_count(fps, slow)).map(|f| entity(&tl.sample_frame(&lib, f, fps, slow), "ripple").map(|e| e.item_model.clone()).unwrap_or_default()).collect()
    };
    let idx = |v: &[String]| v.iter().map(|m| m.chars().last().unwrap().to_digit(10).unwrap()).collect::<Vec<_>>();

    let m30 = models(30, 1);
    assert_eq!(m30.len(), 9);
    assert_eq!(idx(&m30), vec![0, 0, 1, 2, 2, 3, 4, 4, 5], "30fps：第 3 帧恰好落在 tick 2，不能因浮点误差显示 f1");
    let m60 = models(60, 1);
    assert_eq!(m60.len(), 18);
    for k in 0..6 {
        assert_eq!(idx(&m60).iter().filter(|&&x| x == k).count(), 3, "60fps 每个模型 3 帧");
    }
    let slow = models(60, 4);
    assert_eq!(slow.len(), 72);
    for k in 0..6 {
        assert_eq!(idx(&slow).iter().filter(|&&x| x == k).count(), 12, "60fps×4 慢放每个模型 12 帧");
    }
    assert_eq!(TickTime::from_frame(3, 30, 1), TickTime { tick: 2, frac: 0.0 });
    assert_eq!(TickTime::from_frame(1, 60, 4).tick, 0);
    assert!((TickTime::from_frame(1, 60, 4).frac - 1.0 / 12.0).abs() < 1e-12);
}

#[test]
fn materials_textures_and_light() {
    let (lib, tl) = demo_setup();
    let by_name = |n: &str| lib.textures().iter().find(|t| t.id.path.ends_with(n)).unwrap();
    assert_eq!(by_name("shard").alpha, AlphaKind::Opaque);
    assert_eq!(by_name("spark").alpha, AlphaKind::Cutout);
    assert_eq!(by_name("ripple").alpha, AlphaKind::Translucent);
    let core = by_name("core");
    let anim = core.animation.as_ref().expect("core 为动画纹理");
    assert_eq!((core.width, core.height, core.frames.len(), anim.period, anim.interpolate), (16, 16, 4, 12, true));

    let f = at(&tl, &lib, 1.5);
    let e = entity(&f, "ripple").unwrap();
    let layer = &e.layers[0];
    let mut saw = (false, false);
    for d in &layer.draws {
        let b = layer.batch(d);
        let tex = lib.texture(d.texture);
        if tex.id.path.ends_with("ripple") {
            assert_eq!(d.material, Material::Translucent);
            assert_eq!(b.tint_index, 0);
            assert!((d.color[0] - 0.776).abs() < 0.01 && (d.color[1] - 0.936).abs() < 0.01, "f1 的常量着色：{:?}", d.color);
            saw.0 = true;
        }
        if tex.id.path.ends_with("core") {
            assert_eq!(d.material, Material::Cutout);
            assert_eq!((b.light_emission, d.block_light, d.emissive), (15, 15, 1.0));
            assert_eq!(d.texture_frame.frame, 0);
            assert_eq!(d.texture_frame.blend, 0.5, "tick 1 处于第 0 帧（frametime 2）中点");
            saw.1 = true;
        }
    }
    assert!(saw.0 && saw.1);

    assert!(e.layers[0].draws.iter().all(|d| d.light_factor == 1.0), "方块光/天空光 15 时全亮");
    // tick 4 起亮度覆盖改为方块光 6、天空光 4：低于 6 的元素被抬到 6，高于 6 的保留自身发光。
    let f = at(&tl, &lib, 3.0);
    let e = entity(&f, "ripple").unwrap();
    let core_draw = e.layers[0].draws.iter().find(|d| lib.texture(d.texture).id.path.ends_with("core")).unwrap();
    assert_eq!(core_draw.light_factor, 1.0);
    let f = at(&tl, &lib, 4.0);
    let e = entity(&f, "ripple").unwrap();
    assert_eq!((e.block_light, e.sky_light), (6, 4));
    for d in &e.layers[0].draws {
        let b = e.layers[0].batch(d);
        assert_eq!(d.block_light, b.light_emission.max(6));
        assert_eq!(d.light_factor, studio_item_fx::timeline::light_factor(d.block_light, 4, 1.0));
    }
    let factors: Vec<f32> = e.layers[0].draws.iter().map(|d| d.light_factor).collect();
    assert!(factors.iter().any(|&f| f < 0.6) && factors.contains(&1.0), "入夜后普通元素变暗、发光 15 的火花保持全亮：{factors:?}");
    assert!((studio_item_fx::timeline::light_factor(0, 15, 1.0) - 1.0).abs() < 1e-6);
    assert!(studio_item_fx::timeline::light_factor(0, 15, 0.0) <= 0.03 + 1e-6);
    // 纹理动画按全局 tick 推进。
    let frames: Vec<u32> = (0..12).map(|t| core.frame_at(t).frame).collect();
    assert_eq!(frames, vec![0, 0, 1, 1, 2, 2, 3, 3, 2, 2, 1, 1]);
}

#[test]
fn transformation_and_teleport_interpolation() {
    let (lib, tl) = demo_setup();
    let scale = |t: f64, id: &str| entity(&at(&tl, &lib, t), id).unwrap().transformation.scale[0];
    // 主实体：tick 1 设新 transformation，duration 5，从 0.9 → 1.25。
    assert!((scale(0.0, "ripple") - 0.9).abs() < 1e-5);
    assert!((scale(1.0, "ripple") - 0.9).abs() < 1e-5);
    assert!((scale(3.5, "ripple") - 1.075).abs() < 1e-5);
    assert!((scale(4.5, "ripple") - (0.9 + 0.35 * 0.7)).abs() < 1e-5);
    let rot = entity(&at(&tl, &lib, 3.5), "ripple").unwrap().transformation.left_rotation.0;
    let half_angle = 2.0 * rot[1].atan2(rot[3]);
    assert!((half_angle.to_degrees() - 30.0).abs() < 0.1, "旋转 slerp 到一半应为 30°，实际 {}", half_angle.to_degrees());

    // echo：tick 3 设置 scale 1.4，startInterpolation 1、duration 2 → 4..6 之间插值（但 5 被取消）。
    assert_eq!(scale(3.0, "echo"), 1.0);
    assert_eq!(scale(3.9, "echo"), 1.0, "延迟期内保持旧值");
    assert_eq!(scale(4.0, "echo"), 1.0);
    assert!((scale(4.5, "echo") - 1.1).abs() < 1e-5);
    // 传送插值：tick 3 起 2 tick 从 (1.6,0.9) 到 (1.9,1.3)。
    let p = |t: f64| entity(&at(&tl, &lib, t), "echo").unwrap().position;
    assert_eq!(p(2.5), [1.6, 0.9, 0.4]);
    let mid = p(4.0);
    assert!((mid[0] - 1.75).abs() < 1e-5 && (mid[1] - 1.1).abs() < 1e-5, "{mid:?}");
    // 模型切换不插值：tick 3.999 仍是 f3，tick 4 立即变 f4。
    assert_eq!(entity(&at(&tl, &lib, 3.999), "echo").unwrap().item_model, demo::frame_item_id(3));
    assert_eq!(entity(&at(&tl, &lib, 4.0), "echo").unwrap().item_model, demo::frame_item_id(4));
}

#[test]
fn termination_cancel_and_cleanup() {
    let (lib, tl) = demo_setup();
    assert!(entity(&at(&tl, &lib, 5.999), "ripple").is_some());
    assert!(entity(&at(&tl, &lib, 4.999), "echo").is_some());
    assert!(entity(&at(&tl, &lib, 5.0), "echo").is_none(), "echo 在 tick 5 被取消（早于寿命 6）");
    assert!(entity(&at(&tl, &lib, 1.999), "echo").is_none(), "生成前不可见");
    for t in [6.0, 6.5, 100.0] {
        let f = at(&tl, &lib, t);
        assert!(f.entities.is_empty() && f.draw_count() == 0 && f.world_triangles().is_empty() && f.texture_frames().is_empty());
    }
    let spans = tl.entity_spans();
    assert_eq!(spans, vec![("ripple".into(), 0, Some(6)), ("echo".into(), 2, Some(5))]);
}

#[test]
fn random_access_matches_sequential() {
    let (lib, tl) = demo_setup();
    let times: Vec<f64> = (0..40).map(|i| i as f64 * 0.17).collect();
    let seq: Vec<Value> = times.iter().map(|&t| serde_json::to_value(at(&tl, &lib, t)).unwrap()).collect();
    let mut order: Vec<usize> = (0..times.len()).collect();
    order.reverse();
    order.rotate_left(13);
    for i in order {
        assert_eq!(serde_json::to_value(at(&tl, &lib, times[i])).unwrap(), seq[i], "t={}", times[i]);
    }
}

/// 按内容比较（PNG 比解码后的像素，JSON 比解析后的值），不受 png/serde_json 版本的编码细节影响。
fn same_content(rel: &str, a: &[u8], b: &[u8]) -> bool {
    if rel.ends_with(".png") {
        return studio_item_fx::texture::decode_png(a).unwrap() == studio_item_fx::texture::decode_png(b).unwrap();
    }
    serde_json::from_slice::<Value>(a).unwrap() == serde_json::from_slice::<Value>(b).unwrap()
}

#[test]
fn checked_in_pack_matches_generator() {
    let dir = examples_dir();
    for (rel, bytes) in demo::pack_files() {
        let on_disk = std::fs::read(dir.join("crystal_ripple_pack").join(&rel)).unwrap_or_else(|_| panic!("缺少 {rel}"));
        assert!(same_content(&rel, &on_disk, &bytes), "{rel} 与生成器不一致，请重新运行 write-pack");
    }
    for (file, copies) in [("crystal_ripple.timeline.json", 0), ("crystal_ripple_x8.timeline.json", 8)] {
        assert!(same_content(file, &std::fs::read(dir.join(file)).unwrap(), &demo::timeline_file_bytes(copies)), "{file}");
    }
    // 生成的模型 JSON 不应含 f32 展宽噪声（如 6.800000190734863）。
    let f2 = std::fs::read_to_string(dir.join("crystal_ripple_pack/assets/crystal_ripple/models/item/crystal_ripple/f2.json")).unwrap();
    assert!(!f2.contains("00000"), "f2.json 含浮点噪声");
}

#[test]
fn every_tick_is_visibly_different_on_screen() {
    use studio_item_fx::raster::{render, PreviewCamera};
    let (lib, tl) = demo_setup();
    let cam = PreviewCamera { eye: [2.7, 3.7, 3.6], target: [0.4, 0.9, 0.0], fov_y_deg: 50.0, width: 96, height: 96 };
    let img = |t: u64| render(&tl.sample(&lib, TickTime { tick: t, frac: 0.0 }), &lib, &cam);
    let empty = render(&FrameData { time: TickTime::from_ticks(0.0), seconds: 0.0, entities: Vec::new() }, &lib, &cam);
    let diff = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8)).count();
    let frames: Vec<Vec<u8>> = (0..=6).map(img).collect();
    for t in 0..6 {
        assert!(diff(&frames[t], &empty) > 30, "tick {t} 应有可见内容");
        assert!(diff(&frames[t], &frames[t + 1]) > 30, "tick {t}→{} 画面应明显变化", t + 1);
    }
    assert_eq!(diff(&frames[6], &empty), 0, "结束后画面与空场景一致");
}

#[test]
fn spawn_tick_interpolation_is_immediate() {
    let pack = TempPack::new("spawn");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let spec: TimelineSpec = serde_json::from_value(json!({"version": 1, "entities": [{
        "id": "a", "spawnTick": 3, "lifetime": 5, "itemModel": "t:x", "interpolationDuration": 4,
        "updates": [{"tick": 3, "transformation": {"scale": [2, 2, 2]}}, {"tick": 4, "transformation": {"scale": [4, 4, 4]}}]
    }]})).unwrap();
    let tl = Timeline::compile(&spec, &mut lib).unwrap();
    assert!(tl.diagnostics().iter().any(|d| d.severity == Severity::Warning && d.message.contains("spawnTick+1")));
    let s = |t: f64| tl.sample(&lib, TickTime::from_ticks(t)).entities[0].transformation.scale[0];
    assert_eq!(s(3.0), 2.0, "生成同 tick 的修改立即生效");
    assert_eq!(s(3.9), 2.0);
    assert_eq!(s(4.0), 2.0);
    assert_eq!(s(6.0), 3.0, "tick 4 起 4 tick 插值到 4，tick 6 为一半");
}

#[test]
fn scaled_timeline_stays_consistent() {
    let mut lib = AssetLibrary::open(examples_dir().join("crystal_ripple_pack")).unwrap();
    let spec: TimelineSpec = serde_json::from_value(demo::timeline_json(32)).unwrap();
    let tl = Timeline::compile(&spec, &mut lib).unwrap();
    assert_eq!(tl.duration_ticks(), 2 + 2 * 31 + 6);
    let f = at(&tl, &lib, 20.5);
    // ring9 于 tick 20 生成 → f0；ring8 于 18 → f2；ring7 于 16 → f4。
    assert_eq!(entity(&f, "ring9").unwrap().item_model, demo::frame_item_id(0));
    assert_eq!(entity(&f, "ring8").unwrap().item_model, demo::frame_item_id(2));
    assert_eq!(entity(&f, "ring7").unwrap().item_model, demo::frame_item_id(4));
    assert!(entity(&f, "ring6").is_none());
    assert!(at(&tl, &lib, tl.duration_ticks() as f64).entities.is_empty());
}

#[test]
fn composite_item_layers_use_own_transforms() {
    let mut lib = AssetLibrary::open(examples_dir().join("crystal_ripple_pack")).unwrap();
    let halo = lib.item("crystal_ripple:ripple/halo");
    assert!(!halo.missing);
    assert_eq!(halo.layers.len(), 2);
    assert_eq!(halo.layers[0].model.id.path, "item/crystal_ripple/f0");
    let p = halo.layers[1].transform.transform_point([0.0, 0.0, 0.0]);
    assert_eq!(p, [0.0, 0.25, 0.0]);
    assert_eq!(halo.layers[1].transform.transform_point([1.0, 0.0, 0.0])[0], 0.8);
}

// ---------------- 矩阵链与 display 上下文 ----------------

#[test]
fn display_contexts_and_item_display_flip() {
    let pack = TempPack::new("display");
    pack.texture("assets/t/textures/item/w.png", 2, 2, &solid(2, 2, [255; 4]))
        .json("assets/t/models/item/m.json", json!({
            "textures": {"a": "t:item/w"},
            "elements": [{"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"east": {"texture": "#a"}}}],
            "display": {
                "head": {"translation": [0, 16, 0], "scale": [2, 2, 2]},
                "thirdperson_righthand": {"rotation": [0, 90, 0], "translation": [4, 0, 0]}
            }
        }))
        .item("m", "t:item/m");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let spec = |ctx: &str| serde_json::from_value::<TimelineSpec>(json!({"version": 1, "entities": [{"id": "e", "spawnTick": 0, "itemModel": "t:m", "itemDisplay": ctx, "position": [10, 20, 30]}]})).unwrap();
    let east_face_x = |lib: &mut AssetLibrary, ctx: &str| {
        let tl = Timeline::compile(&spec(ctx), lib).unwrap();
        let f = tl.sample(lib, TickTime::from_ticks(0.0));
        let tris = f.world_triangles();
        let c: [f32; 3] = [0, 1, 2].map(|k| tris.iter().flat_map(|t| t.positions).map(|p| p[k]).sum::<f32>() / (tris.len() * 3) as f32);
        (c, tris[0].normal)
    };
    // none：模型中心落在实体位置；ItemDisplay 额外绕 Y 转 180°，east(+X) 面朝向 -X。
    let (c, n) = east_face_x(&mut lib, "none");
    assert!((c[0] - 9.5).abs() < 1e-4 && (c[1] - 20.0).abs() < 1e-4 && (c[2] - 30.0).abs() < 1e-4, "{c:?}");
    assert!((n[0] + 1.0).abs() < 1e-4);
    // head：先缩放 2 倍再上移 1 格。
    let (c, _) = east_face_x(&mut lib, "head");
    assert!((c[0] - 9.0).abs() < 1e-4 && (c[1] - 21.0).abs() < 1e-4, "{c:?}");
    // 右手：绕 Y 90° 后平移 (4/16) 再翻转 → east 面朝 +Z 方向的反向。
    let (c, n) = east_face_x(&mut lib, "thirdperson_righthand");
    assert!((n[2] - 1.0).abs() < 1e-4, "{n:?}");
    assert!((c[0] - 9.75).abs() < 1e-4 && (c[2] - 30.5).abs() < 1e-4, "{c:?}");
    // 左手自动复制右手并镜像。
    let (cl, nl) = east_face_x(&mut lib, "thirdperson_lefthand");
    assert!((nl[2] + 1.0).abs() < 1e-4, "{nl:?}");
    assert!((cl[0] - 10.25).abs() < 1e-4 && (cl[2] - 29.5).abs() < 1e-4, "{cl:?}");
    assert!(!lib.has_errors(), "{:#?}", lib.diagnostics());
    let _ = DisplayContext::Head;
}

#[test]
fn uv_defaults_rotation_and_element_rotation() {
    let pack = TempPack::new("uv");
    pack.texture("assets/t/textures/item/w.png", 4, 4, &solid(4, 4, [255; 4]))
        .json("assets/t/models/item/m.json", json!({
            "textures": {"a": "t:item/w"},
            "elements": [
                {"from": [4, 0, 2], "to": [12, 8, 6], "faces": {"south": {"texture": "#a"}, "up": {"texture": "#a", "uv": [0, 0, 8, 16], "rotation": 90}}},
                {"from": [0, 0, 8], "to": [16, 0, 8], "rotation": {"origin": [8, 0, 8], "axis": "y", "angle": 45, "rescale": true},
                 "faces": {"down": {"texture": "#a"}}}
            ]
        }));
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let m = lib.model(&studio_item_fx::ResourceLocation::new("t", "item/m"));
    let b = &m.batches[0];
    // south 缺省 uv = [4, 8, 12, 16]（像素）→ 角点 0 为 (0.25, 0.5)。
    // 面按 down/up/north/south/west/east 顺序烘焙：先 up 后 south。
    assert_eq!(b.uvs[4..8], [[0.25, 0.5], [0.25, 1.0], [0.75, 1.0], [0.75, 0.5]]);
    // up 面 rotation 90：角点 0 取原角点 1 的 uv。
    assert_eq!(b.uvs[0..4], [[0.0, 1.0], [0.5, 1.0], [0.5, 0.0], [0.0, 0.0]]);
    // 绕 Y 45° 并 rescale：线段端点 (0,0,8) → 距原点 8·√2 像素。
    let p = b.positions[8..12].iter().map(|p| ((p[0] - 0.5).powi(2) + (p[2] - 0.5).powi(2)).sqrt() * 16.0).fold(0.0f32, f32::max);
    assert!((p - 8.0 * 2f32.sqrt()).abs() < 1e-3, "{p}");
}

#[test]
fn builtin_generated_extrudes_sprite() {
    let pack = TempPack::new("gen");
    // 2×2：一个透明像素
    let rgba = [[255, 0, 0, 255], [0, 0, 0, 0], [0, 255, 0, 255], [0, 0, 255, 255]].concat();
    pack.texture("assets/t/textures/item/s.png", 2, 2, &rgba)
        .json("assets/t/models/item/g.json", json!({"parent": "builtin/generated", "textures": {"layer0": "t:item/s"}}))
        .json("assets/t/models/item/v.json", json!({"parent": "minecraft:item/generated", "textures": {"layer0": "t:item/s"}}));
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let g = lib.model(&studio_item_fx::ResourceLocation::new("t", "item/g"));
    assert_eq!(g.batches.len(), 1);
    // 正反 2 面 + 3 个实心像素的外露边：上行 1 像素(上/左/右/下中下方为实心→3 边)… 合计 8 条边。
    assert_eq!(g.batches[0].triangle_count(), (2 + 8) * 2);
    assert_eq!(g.batches[0].material, Material::Cutout);
    assert!(!lib.has_errors());
    let v = lib.model(&studio_item_fx::ResourceLocation::new("t", "item/v"));
    assert!(!v.missing);
    assert!(has(&lib, Severity::Warning, DiagCode::BuiltinApproximation));
}

// ---------------- 缺项与非法输入诊断 ----------------

#[test]
fn missing_and_invalid_assets_are_diagnosed() {
    let pack = TempPack::new("diag");
    pack.texture("assets/t/textures/item/ok.png", 2, 2, &solid(2, 2, [9, 9, 9, 255]))
        .texture("assets/t/textures/fx/outside_atlas.png", 2, 2, &solid(2, 2, [9, 9, 9, 255]))
        .texture("assets/t/textures/item/bad_anim.png", 2, 2, &solid(2, 2, [9, 9, 9, 255]))
        .file("assets/t/textures/item/bad_anim.png.mcmeta", r#"{"animation": {"frames": [7]}}"#)
        .file("assets/t/textures/item/broken.png", b"not a png")
        .item("no_model", "t:item/nope")
        .item("cycle", "t:item/c1")
        .json("assets/t/models/item/c1.json", json!({"parent": "t:item/c2"}))
        .json("assets/t/models/item/c2.json", json!({"parent": "t:item/c1"}))
        .item("alias", "t:item/alias")
        .json("assets/t/models/item/alias.json", json!({"textures": {"a": "#b", "b": "#a"}, "elements": [{"from": [0,0,0], "to": [1,1,1], "faces": {"up": {"texture": "#a"}, "down": {"texture": "#undefined"}}}]}))
        .item("tex", "t:item/tex")
        .json("assets/t/models/item/tex.json", json!({"textures": {"m": "t:item/missing", "o": "t:fx/outside_atlas", "b": "t:item/bad_anim", "x": "t:item/broken", "mix": "t:block/stone", "ok": "t:item/ok"},
            "elements": [{"from": [0,0,0], "to": [1,1,1], "faces": {"up": {"texture": "#m"}, "down": {"texture": "#o"}, "north": {"texture": "#b"}, "south": {"texture": "#x"}, "east": {"texture": "#mix"}, "west": {"texture": "#ok"}}}]}))
        .texture("assets/t/textures/block/stone.png", 2, 2, &solid(2, 2, [1, 1, 1, 255]))
        .item("vanilla", "t:item/vanilla")
        .json("assets/t/models/item/vanilla.json", json!({"parent": "minecraft:block/cube_all", "textures": {"all": "t:item/ok"}}))
        .item("oob", "t:item/oob")
        .json("assets/t/models/item/oob.json", json!({"elements": [{"from": [0,0,0], "to": [40,1,1], "faces": {}}]}))
        .json("assets/t/items/special.json", json!({"model": {"type": "minecraft:special", "model": {"type": "minecraft:chest"}, "base": "t:item/ok"}}))
        .json("assets/t/items/unknown.json", json!({"model": {"type": "minecraft:hologram"}}))
        .json("assets/t/items/select.json", json!({"model": {"type": "minecraft:select", "property": "minecraft:main_hand", "cases": []}}))
        .file("assets/t/items/badjson.json", "{ nope");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();

    let missing = lib.item("t:does_not_exist");
    assert!(missing.missing && missing.layers[0].model.missing);
    assert!(lib.texture(missing.layers[0].model.batches[0].texture).missing);
    assert!(has(&lib, Severity::Error, DiagCode::MissingItemDefinition));

    assert!(lib.item("t:no_model").layers[0].model.missing);
    assert!(has(&lib, Severity::Error, DiagCode::MissingModel));

    assert!(lib.item("t:cycle").layers[0].model.missing);
    let cyc = lib.diagnostics().iter().find(|d| d.code == DiagCode::ParentCycle).unwrap();
    assert!(cyc.message.contains("t:item/c1 → t:item/c2 → t:item/c1"), "{}", cyc.message);

    let alias = lib.item("t:alias");
    assert!(!alias.missing);
    assert!(has(&lib, Severity::Error, DiagCode::TextureAliasCycle));
    assert!(has(&lib, Severity::Error, DiagCode::UnresolvedTextureVariable));
    assert!(alias.layers[0].model.batches.iter().all(|b| lib.texture(b.texture).missing));

    lib.item("t:tex");
    for c in [DiagCode::MissingTexture, DiagCode::TextureNotInAtlas, DiagCode::InvalidMcmeta, DiagCode::InvalidTexture] {
        assert!(has(&lib, Severity::Error, c), "{c:?}: {:#?}", lib.diagnostics());
    }
    assert!(has(&lib, Severity::Warning, DiagCode::MixedAtlas));

    assert!(lib.item("t:vanilla").layers[0].model.missing);
    assert!(lib.diagnostics().iter().any(|d| d.code == DiagCode::MissingModel && d.message.contains("原版模型不在包内")));

    assert!(lib.item("t:oob").layers[0].model.missing);
    assert!(has(&lib, Severity::Error, DiagCode::InvalidModel));

    assert!(lib.item("t:special").layers.is_empty());
    assert!(has(&lib, Severity::Warning, DiagCode::UnsupportedItemModelType));
    assert!(lib.item("t:unknown").missing);
    assert!(has(&lib, Severity::Error, DiagCode::InvalidItemDefinition));
    assert!(lib.item("t:select").layers[0].model.missing);
    assert!(lib.item("t:badjson").missing);
    assert!(has(&lib, Severity::Error, DiagCode::InvalidJson));

    for bad in ["t:../escape", "T:upper", "t:a//b", "t:"] {
        assert!(lib.item(bad).missing);
    }
    assert!(has(&lib, Severity::Error, DiagCode::InvalidResourceLocation));
}

#[test]
fn custom_atlas_source_allows_other_directories() {
    let pack = TempPack::new("atlas");
    pack.texture("assets/t/textures/fx/glow.png", 2, 2, &solid(2, 2, [200, 200, 255, 128]))
        .json("assets/minecraft/atlases/items.json", json!({"sources": [{"type": "minecraft:directory", "source": "fx", "prefix": "fx/"}]}))
        .json("assets/t/models/item/m.json", json!({"textures": {"g": "t:fx/glow"}, "elements": [{"from": [0,0,0], "to": [16,16,0], "faces": {"south": {"texture": "#g"}}}]}))
        .item("m", "t:item/m");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let item = lib.item("t:m");
    assert!(!lib.has_errors(), "{:#?}", lib.diagnostics());
    let b = &item.layers[0].model.batches[0];
    assert_eq!(b.material, Material::Translucent);
    assert!(!lib.texture(b.texture).missing);
}

#[cfg(unix)]
#[test]
fn symlink_escape_is_rejected() {
    let pack = TempPack::new("escape");
    let outside = std::env::temp_dir().join(format!("studio-item-fx-outside-{}.json", std::process::id()));
    std::fs::write(&outside, r#"{"elements": []}"#).unwrap();
    std::fs::create_dir_all(pack.0.join("assets/t/models/item")).unwrap();
    std::os::unix::fs::symlink(&outside, pack.0.join("assets/t/models/item/evil.json")).unwrap();
    pack.item("evil", "t:item/evil");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    assert!(lib.item("t:evil").layers[0].model.missing);
    assert!(has(&lib, Severity::Error, DiagCode::OutsidePack));
    let _ = std::fs::remove_file(outside);
}

#[test]
fn invalid_timelines_are_rejected_with_all_errors() {
    let pack = TempPack::new("tl");
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let spec: TimelineSpec = serde_json::from_value(json!({"version": 1, "entities": [
        {"id": "a", "spawnTick": 5, "itemModel": "t:x", "billboard": "center", "brightness": {"block": 16, "sky": 0},
         "updates": [{"tick": 2, "itemModel": "t:y"}, {"tick": 6, "transformation": {"scale": [1, 1]}}]},
        {"id": "a", "spawnTick": 0, "lifetime": 0, "itemModel": "t:x"}
    ]})).unwrap();
    let errs = Timeline::compile(&spec, &mut lib).unwrap_err();
    let text: Vec<String> = errs.iter().map(|d| d.message.clone()).collect();
    for needle in ["billboard", "brightness", "更新早于生成", "scale", "重复", "lifetime"] {
        assert!(text.iter().any(|t| t.contains(needle)), "缺少 `{needle}`：{text:#?}");
    }
    assert!(serde_json::from_value::<TimelineSpec>(json!({"version": 1, "entities": [{"id": "a", "spawnTick": 0, "itemModel": "t:x", "typo": 1}]})).is_err());

    // 缺失物品不阻止编译：以紫黑方块显示并记诊断。
    let ok: TimelineSpec = serde_json::from_value(json!({"version": 1, "entities": [{"id": "a", "spawnTick": 0, "lifetime": 2, "itemModel": "t:ghost"}]})).unwrap();
    let tl = Timeline::compile(&ok, &mut lib).unwrap();
    let f = tl.sample(&lib, TickTime::from_ticks(1.0));
    assert!(f.entities[0].layers[0].model.missing);
    assert!(has(&lib, Severity::Error, DiagCode::MissingItemDefinition));
}

/// 独立非对称长方体的离线参考值。方向顺序为下、上、北、南、西、东。
/// 同为 45°，不同面的顶点取整会产生真平局或微小胜差。
#[test]
fn baked_item_facings_follow_rotated_vertices() {
    let pack = TempPack::new("facings");
    let cases = [
        ([8.5, -8.1, -13.7], [9.7, -0.6, -13.2], json!({"origin": [-9.8,-9,4.1], "axis":"x","angle":45}), [0, 1, 2, 3, 4, 5]),
        ([-1.9, -13.2, -12.5], [-1.6, -8.7, -4.2], json!({"origin":[10.7,9.7,-6.4],"axis":"y","angle":45}), [0, 1, 2, 3, 3, 2]),
        ([-9.4, -4.7, -8.2], [-9.2, 1.8, -1.9], json!({"origin":[-1.3,-10.7,13.7],"axis":"z","angle":45}), [0, 4, 2, 3, 4, 1]),
        ([14.8, 5.7, 3.8], [21.2, 10.1, 11.3], json!({"origin":[9.9,10.3,-11.7],"axis":"x","angle":-45,"rescale":true}), [0, 2, 0, 1, 4, 5]),
        ([9.2, -6.0, 10.0], [11.3, -4.6, 11.6], json!({"origin":[2.6,13.1,1.3],"x":135,"y":180,"z":-90,"rescale":true}), [3, 2, 2, 3, 0, 1]),
    ];
    let faces: Value = ["down", "up", "north", "south", "west", "east"].into_iter()
        .map(|name| (name.to_owned(), json!({"texture":"#t"}))).collect();
    let elements: Vec<_> = cases.iter().map(|(from, to, rotation, _)| {
        json!({"from":from, "to":to, "rotation":rotation, "faces":faces})
    }).collect();
    pack.item("probe", "t:item/probe")
        .texture("assets/t/textures/item/probe.png", 1, 1, &[255; 4])
        .json("assets/t/models/item/probe.json", json!({"textures":{"t":"t:item/probe"}, "elements":elements}));
    let mut lib = AssetLibrary::open(&pack.0).unwrap();
    let item = lib.item("t:probe");
    assert!(!lib.has_errors(), "{:?}", lib.diagnostics());
    let batch = &item.layers[0].model.batches[0];
    let axes = [[0.,-1.,0.], [0.,1.,0.], [0.,0.,-1.], [0.,0.,1.], [-1.,0.,0.], [1.,0.,0.]];
    let expected: Vec<_> = cases.iter().flat_map(|case| case.3.map(|d| axes[d])).collect();
    assert_eq!(batch.quad_facings, expected);
    assert_eq!(batch.positions.len(), batch.quad_facings.len() * 4);
    assert_ne!(batch.normals[0], batch.quad_facings[0], "编辑器仍使用连续法线");
    assert!(serde_json::to_value(batch).unwrap().get("quad_facings").is_none());
}
