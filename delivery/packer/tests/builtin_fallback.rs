//! 合成用户资源包直接测试 item-fx 的父链、优先级、着色和 CPU 光栅结果。
//! 正式的 build → verify → GPU 预览 → 再导出链路见 local_resources.rs；不改写交付产物。
//! 设置 TICKSTAGE_FALLBACK_QA_DIR 可保留 CPU 对照图和使用记录。
#![cfg(feature = "preview")]

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use studio_delivery::fidelity::{self, OverlayOptions};
use studio_delivery::hash::{hex, sha256};
use studio_delivery::zip::write_zip;
use studio_item_fx as fx;

const NS: &str = "userblk";
const EFF: &str = "blocks";

fn tmp(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join("builtin-fallback").join(name);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

fn qa_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("TICKSTAGE_FALLBACK_QA_DIR")?);
    std::fs::create_dir_all(&d).unwrap();
    Some(d)
}

// ---------- 用户贴图（测试内程序化生成，与任何游戏资产无关） ----------

fn png(f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut px = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16 {
        for x in 0..16 {
            px.extend_from_slice(&f(x, y));
        }
    }
    studio_delivery::png::encode_rgba(16, 16, &px)
}

fn noise(x: u32, y: u32, salt: u32) -> u8 {
    let mut h = x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263) ^ salt.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    (h >> 24) as u8
}

fn shade(c: [u8; 3], k: i32) -> [u8; 4] {
    let s = |v: u8| (v as i32 + k).clamp(0, 255) as u8;
    [s(c[0]), s(c[1]), s(c[2]), 255]
}

fn user_textures() -> BTreeMap<&'static str, Vec<u8>> {
    let mut t = BTreeMap::new();
    t.insert("tile", png(|x, y| if x % 8 == 0 || y % 8 == 0 { shade([70, 74, 86], 0) } else { shade([132, 140, 160], noise(x, y, 1) as i32 / 12 - 10) }));
    t.insert("log_side", png(|x, y| shade([104, 72, 44], if x % 4 == 1 { -30 } else { noise(x, y, 2) as i32 / 16 })));
    t.insert("log_top", png(|x, y| {
        let r = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt() as u32;
        if r >= 7 { shade([92, 64, 40], 0) } else { shade([176, 140, 92], if r % 2 == 0 { -24 } else { 0 }) }
    }));
    t.insert("crate_side", png(|x, y| if x < 2 || x > 13 || y < 2 || y > 13 || x == y { shade([120, 84, 48], 0) } else { shade([170, 128, 80], noise(x, y, 3) as i32 / 20) }));
    t.insert("crate_top", png(|x, y| if (x / 4 + y / 4) % 2 == 0 { shade([150, 110, 64], 0) } else { shade([170, 128, 80], 0) }));
    t.insert("oven_front", png(|x, y| if (4..12).contains(&x) && (8..13).contains(&y) { [255, 150, 40, 255] } else { shade([84, 84, 90], noise(x, y, 4) as i32 / 16) }));
    t.insert("oven_side", png(|x, y| shade([96, 96, 104], noise(x, y, 5) as i32 / 12)));
    t.insert("oven_top", png(|x, y| shade([120, 120, 128], if x % 5 == 0 { -20 } else { noise(x, y, 8) as i32 / 20 })));
    // 叶子：灰度 + 镂空孔，由物品定义的 tints 着色
    t.insert("leaves", png(|x, y| if noise(x, y, 6) < 50 { [0, 0, 0, 0] } else { shade([170, 170, 170], noise(x, y, 7) as i32 / 6 - 20) }));
    t.insert("flower", png(|x, y| {
        let petal = (x as i32 - 8).pow(2) + (y as i32 - 5).pow(2) <= 9;
        if petal { [230, 90, 160, 255] } else if (7..9).contains(&x) && y >= 7 { [60, 150, 60, 255] } else { [0, 0, 0, 0] }
    }));
    // 半透明玻璃：边框不透明、内部 alpha 110
    t.insert("glass", png(|x, y| if x == 0 || y == 0 || x == 15 || y == 15 { [200, 230, 255, 255] } else { [150, 200, 240, 110] }));
    t.insert("grass", png(|x, y| if (x * 5 + y * 3) % 7 < 2 && y > 2 + x % 3 { shade([180, 180, 180], -(y as i32) * 3) } else { [0, 0, 0, 0] }));
    t.insert("rug", png(|x, y| if (x + y) % 6 < 3 { [180, 60, 60, 255] } else { [220, 190, 120, 255] }));
    t.insert("rod", png(|x, y| if x + y == 15 || x + y == 16 { [200, 170, 90, 255] } else { [0, 0, 0, 0] }));
    t
}

fn tex(name: &str) -> String {
    format!("{NS}:block/{name}")
}

/// 模型 id → (模型 JSON, 物品定义 tints)。
fn user_models() -> Vec<(&'static str, Value, Option<Value>)> {
    vec![
        ("tile", json!({"parent": "minecraft:block/cube_all", "textures": {"all": tex("tile")}}), None),
        ("log", json!({"parent": "minecraft:block/cube_column", "textures": {"end": tex("log_top"), "side": tex("log_side")}}), None),
        ("crate", json!({"parent": "minecraft:block/cube_bottom_top", "textures": {"top": tex("crate_top"), "bottom": tex("crate_top"), "side": tex("crate_side")}}), None),
        ("oven", json!({"parent": "minecraft:block/orientable", "textures": {"front": tex("oven_front"), "side": tex("oven_side"), "top": tex("oven_top")}}), None),
        ("leaves", json!({"parent": "minecraft:block/leaves", "textures": {"all": tex("leaves")}}), Some(json!([{"type": "minecraft:constant", "value": 0x4a8f3c}]))),
        ("flower", json!({"parent": "minecraft:block/cross", "textures": {"cross": tex("flower")}}), None),
        ("slab", json!({"parent": "minecraft:block/slab", "textures": {"bottom": tex("tile"), "top": tex("tile"), "side": tex("tile")}}), None),
        ("glass", json!({"parent": "minecraft:block/cube_all", "textures": {"all": tex("glass")}}), None),
        ("grass", json!({"parent": "minecraft:block/tinted_cross", "textures": {"cross": tex("grass")}}), Some(json!([{"type": "minecraft:constant", "value": 0x6cae4a}]))),
        ("slab_top", json!({"parent": "minecraft:block/slab_top", "textures": {"bottom": tex("crate_top"), "top": tex("crate_top"), "side": tex("crate_side")}}), None),
        ("rug", json!({"parent": "minecraft:block/carpet", "textures": {"wool": tex("rug")}}), None),
        ("rod", json!({"parent": "minecraft:item/handheld_rod", "textures": {"layer0": tex("rod")}}), None),
        ("stub", json!({"parent": "minecraft:block/block", "textures": {"all": tex("crate_side")}, "elements": [
            {"from": [4, 0, 4], "to": [12, 8, 12], "faces": {"up": {"texture": "#all"}, "north": {"texture": "#all"}, "south": {"texture": "#all"}, "east": {"texture": "#all"}, "west": {"texture": "#all"}}}
        ]}), None),
    ]
}

// 此处直接构造目录，以覆盖正式源格式不开放的 tints、特殊父链与包内覆盖。
fn user_pack(name: &str, models: &[(&str, Value, Option<Value>)], extra_files: &[(&str, Vec<u8>)]) -> PathBuf {
    let pack = tmp(name);
    let write = |rel: &str, data: &[u8]| {
        let file = pack.join(rel);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, data).unwrap();
    };
    write("pack.mcmeta", &studio_delivery::pack::pack_mcmeta("Synthetic"));
    for (id, model, tints) in models {
        let mut def = json!({"model": {"type": "minecraft:model", "model": format!("{NS}:item/{EFF}/{id}")}});
        if let Some(t) = tints {
            def["model"]["tints"] = t.clone();
        }
        write(&format!("assets/{NS}/items/{EFF}/{id}.json"), &serde_json::to_vec(&def).unwrap());
        write(&format!("assets/{NS}/models/item/{EFF}/{id}.json"), &serde_json::to_vec(model).unwrap());
    }
    for (n, png) in user_textures() {
        write(&format!("assets/{NS}/textures/block/{n}.png"), &png);
    }
    for (p, b) in extra_files {
        write(p, b);
    }
    pack
}

fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                m.insert(p.strip_prefix(dir).unwrap().display().to_string(), hex(&sha256(&std::fs::read(&p).unwrap())));
            }
        }
    }
    m
}

fn compile(pack: &Path, opts: OverlayOptions) -> (fx::AssetLibrary, fx::Timeline, Vec<Value>) {
    let overlay = fidelity::vanilla_overlay_with(pack, &Value::Null, &opts).unwrap();
    assert!(overlay.records().is_empty());
    let mut lib = fx::AssetLibrary::open_with_fallback(pack, overlay.clone()).unwrap();
    let entities: Vec<_> = lib.pack().list_item_definitions(NS).iter().enumerate().map(|(i, id)| json!({
        "id": format!("e_{i}"), "itemModel": id, "spawnTick": 0, "cancelTick": 20,
        "transformation": {"translation": [(i % 5) as f64 * 1.5 - 3.0, 0.55, (i / 5) as f64 * 1.6 - 1.6]},
    })).collect();
    let spec = serde_json::from_value(json!({"version": 1, "durationTicks": 20, "entities": entities})).unwrap();
    let tl = fx::Timeline::compile(&spec, &mut lib).unwrap();
    (lib, tl, overlay.records())
}

fn item(id: &str) -> String {
    format!("{NS}:{EFF}/{id}")
}

fn errors(lib: &fx::AssetLibrary) -> Vec<String> {
    lib.diagnostics().iter().filter(|d| d.severity == fx::Severity::Error).map(|d| format!("{}: {}", d.subject, d.message)).collect()
}

fn files_of(records: &[Value]) -> BTreeMap<String, String> {
    records.iter().map(|r| (r["file"].as_str().unwrap().to_string(), r["source"].as_str().unwrap().to_string())).collect()
}

/// CPU 光栅出图（item-fx 自带的软件渲染器），返回 (PNG, 缺失纹理品红像素数, 前景像素数)。
fn raster(lib: &fx::AssetLibrary, tl: &fx::Timeline) -> (Vec<u8>, usize, usize) {
    let frame = tl.sample(lib, fx::TickTime { tick: 2, frac: 0.0 });
    let cam = fx::raster::PreviewCamera { eye: [0.0, 4.2, 7.4], target: [0.0, 0.4, 0.0], fov_y_deg: 48.0, width: 640, height: 400 };
    let empty = fx::raster::render(&fx::FrameData { entities: Vec::new(), ..frame.clone() }, lib, &cam);
    let rgba = fx::raster::render(&frame, lib, &cam);
    let magenta = rgba.chunks(4).filter(|p| p[0] > 200 && p[1] < 40 && p[2] > 200).count();
    let fg = rgba.chunks(4).zip(empty.chunks(4)).filter(|(a, b)| a != b).count();
    (studio_delivery::png::encode_rgba(cam.width, cam.height, &rgba), magenta, fg)
}

// ---------- 测试 ----------

#[test]
fn user_block_pack_previews_offline_with_explicit_geometry_fallback() {
    let b = user_pack("main", &user_models(), &[]);
    let before_bundle = snapshot(&b);

    // 显式关闭几何回退，保留 display 空桩作为对照。
    let (lib_old, tl_old, rec_old) = compile(&b, OverlayOptions::default());
    assert_eq!(rec_old, vec![json!({"file": "assets/minecraft/models/block/block.json", "source": "stub(display-only)", "inMemory": true})]);
    let missing_old: Vec<String> = errors(&lib_old);
    assert_eq!(missing_old.len(), 12, "除 stub 外 12 个模型都缺父模型：{missing_old:#?}");
    assert!(missing_old.iter().all(|e| e.contains("找不到模型 minecraft:block/") || e.contains("找不到模型 minecraft:item/handheld_rod")), "{missing_old:#?}");

    // 显式开启几何回退
    let (mut lib, tl, rec) = compile(&b, OverlayOptions { client_jar: None, geometry_fallback: true });
    let got = files_of(&rec);
    let fb = fidelity::SOURCE_GEOMETRY_FALLBACK;
    let want: BTreeMap<String, String> = [
        ("block/block", "stub(display-only)"),
        ("block/cube", fb),
        ("block/cube_all", fb),
        ("block/cube_column", fb),
        ("block/cube_bottom_top", fb),
        ("block/orientable", fb),
        ("block/orientable_with_bottom", fb),
        ("block/leaves", fb),
        ("block/cross", fb),
        ("block/slab", fb),
        ("block/tinted_cross", fb),
        ("block/slab_top", fb),
        ("block/carpet", fb),
        ("item/handheld_rod", fb),
    ]
    .into_iter()
    .map(|(p, s)| (format!("assets/minecraft/models/{p}.json"), s.to_string()))
    .collect();
    assert_eq!(got, want);
    assert!(rec.iter().filter(|r| r["source"] == fb).all(|r| r["approximate"] == true));
    assert!(rec.iter().all(|r| r["inMemory"] == true));
    assert!(!b.join("assets/minecraft").exists());
    // 模板注明来源且不驻留磁盘。
    let layer = fidelity::Overlay::new(&OverlayOptions { client_jar: None, geometry_fallback: true }).unwrap();
    let loc = fx::ResourceLocation::parse("minecraft:block/cube_all").unwrap();
    let bytes = fx::pack::AssetFallback::read(&*layer, fx::pack::AssetKind::Model, &loc).unwrap().unwrap();
    let template: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(template["tickstage_fallback"].as_str().unwrap().contains("不是原版文件"));

    for id in ["tile", "log", "crate", "oven", "leaves", "flower", "slab", "glass", "grass", "slab_top", "rug", "rod", "stub"] {
        let it = lib.item(&item(id));
        assert!(!it.missing && it.layers.iter().all(|l| !l.model.missing), "{id}");
    }
    assert!(errors(&lib).is_empty(), "{:#?}", errors(&lib));
    // item/handheld_rod → item/handheld：沿用 item-fx 的 builtin/generated 近似（Warning）
    assert!(lib.diagnostics().iter().any(|d| d.code == fx::DiagCode::BuiltinApproximation && d.subject.ends_with("/rod") && d.message.contains("minecraft:item/handheld")));

    let tris = |lib: &mut fx::AssetLibrary, id: &str| lib.item(&item(id)).layers.iter().flat_map(|l| l.model.batches.iter()).map(|b| b.indices.len() / 3).sum::<usize>();
    let bounds = |lib: &mut fx::AssetLibrary, id: &str| lib.item(&item(id)).layers[0].model.bounds.unwrap();
    assert_eq!(tris(&mut lib, "tile"), 12);
    assert_eq!(tris(&mut lib, "flower"), 8, "十字：两片面片 × 正反面");
    let (lo, hi) = bounds(&mut lib, "slab");
    assert!((lo[1] - 0.0).abs() < 1e-5 && (hi[1] - 0.5).abs() < 1e-5, "{lo:?} {hi:?}");
    let (lo, hi) = bounds(&mut lib, "flower");
    let unit = |v: [f32; 3], w: f32| v.iter().all(|x| (x - w).abs() < 1e-4);
    assert!(unit(lo, 0.0) && unit(hi, 1.0), "十字面片沿两条对角线连到四条竖棱：{lo:?} {hi:?}");
    assert_eq!(tris(&mut lib, "grass"), 8);
    let (lo, hi) = bounds(&mut lib, "slab_top");
    assert!((lo[1] - 0.5).abs() < 1e-5 && (hi[1] - 1.0).abs() < 1e-5, "{lo:?} {hi:?}");
    let (lo, hi) = bounds(&mut lib, "rug");
    assert!(lo[1].abs() < 1e-5 && (hi[1] - 1.0 / 16.0).abs() < 1e-5, "{lo:?} {hi:?}");

    // 纹理变量链（只核对用到的贴图集合）：cube_column 用 end+side；orientable 经 orientable_with_bottom 用 front/side/top
    let tex_of = |lib: &mut fx::AssetLibrary, id: &str| -> Vec<String> {
        let it = lib.item(&item(id));
        let ids: Vec<fx::TextureId> = it.layers[0].model.batches.iter().map(|b| b.texture).collect();
        let mut v: Vec<String> = ids.iter().map(|t| lib.texture(*t).id.to_string()).collect();
        v.sort();
        v.dedup();
        v
    };
    assert_eq!(tex_of(&mut lib, "log"), vec![tex("log_side"), tex("log_top")]);
    assert_eq!(tex_of(&mut lib, "oven"), vec![tex("oven_front"), tex("oven_side"), tex("oven_top")]);
    assert_eq!(tex_of(&mut lib, "crate"), vec![tex("crate_side"), tex("crate_top")]);

    // 着色与透明：叶子、草 tintindex 0 取物品定义的 tints；玻璃半透明；花与叶子镂空
    let leaves = lib.item(&item("leaves"));
    assert!(leaves.layers[0].model.batches.iter().all(|b| b.tint_index == 0));
    let tint = leaves.layers[0].tint(0);
    assert!((tint[1] - 0x8f as f32 / 255.0).abs() < 1e-3, "{tint:?}");
    let grass = lib.item(&item("grass"));
    assert!(grass.layers[0].model.batches.iter().all(|b| b.tint_index == 0));
    assert!((grass.layers[0].tint(0)[1] - 0xae as f32 / 255.0).abs() < 1e-3);
    let material = |lib: &mut fx::AssetLibrary, id: &str| lib.item(&item(id)).layers[0].model.batches.iter().map(|b| b.material).collect::<Vec<_>>();
    assert!(material(&mut lib, "glass").iter().all(|m| *m == fx::Material::Translucent));
    assert!(material(&mut lib, "flower").iter().all(|m| *m == fx::Material::Cutout));
    let alpha = |lib: &mut fx::AssetLibrary, id: &str| {
        let t = lib.item(&item(id)).layers[0].model.batches[0].texture;
        lib.texture(t).alpha
    };
    assert_eq!(alpha(&mut lib, "leaves"), fx::AlphaKind::Cutout);

    // 出图：回退后没有缺失纹理的品红像素，回退前有
    let (png_old, mag_old, _) = raster(&lib_old, &tl_old);
    let (png_new, mag_new, fg_new) = raster(&lib, &tl);
    if let Some(d) = qa_dir() {
        std::fs::write(d.join("cpu-before-fallback.png"), png_old).unwrap();
        std::fs::write(d.join("cpu-with-fallback.png"), png_new).unwrap();
        std::fs::write(d.join("overlay-records.json"), serde_json::to_vec_pretty(&json!({"legacy": rec_old, "fallback": rec, "legacyErrors": missing_old})).unwrap()).unwrap();
    }
    assert!(mag_old > 1000, "旧路径应显示缺失模型：{mag_old}");
    assert_eq!(mag_new, 0);
    assert!(fg_new > 20_000, "前景像素过少：{fg_new}");

    // 用户资源包本身从未被改动
    assert_eq!(snapshot(&b), before_bundle);
}

#[test]
fn unknown_vanilla_models_and_textures_stay_diagnosed() {
    let mut models = user_models();
    models.push(("stone", json!({"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/stone"}}), None));
    models.push(("stairs", json!({"parent": "minecraft:block/stairs", "textures": {"bottom": tex("tile"), "top": tex("tile"), "side": tex("tile")}}), None));
    let b = user_pack("unknown", &models, &[]);
    let (mut lib, _, rec) = compile(&b, OverlayOptions { client_jar: None, geometry_fallback: true });
    assert!(!files_of(&rec).keys().any(|f| f.contains("stairs") || f.contains("stone") || f.contains("/textures/")), "{rec:#?}");
    let _ = lib.item(&item("stone"));
    let _ = lib.item(&item("stairs"));
    let mut errs: Vec<(String, fx::DiagCode)> = lib.diagnostics().iter().filter(|d| d.severity == fx::Severity::Error).map(|d| (d.subject.clone(), d.code)).collect();
    errs.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        errs,
        vec![(format!("models/{NS}:item/{EFF}/stairs"), fx::DiagCode::MissingModel), ("textures/minecraft:block/stone".to_string(), fx::DiagCode::MissingTexture)]
    );
    assert!(lib.item(&item("stairs")).layers[0].model.missing);
}

#[test]
fn pack_assets_and_explicit_jar_win_without_touching_any_pack_file() {
    // 包内自带 minecraft:block/cube_all（半高立方体），回退不得覆盖
    let own_cube_all = json!({"parent": "minecraft:block/block", "elements": [{"from": [0, 0, 0], "to": [16, 8, 16], "faces": {
        "up": {"texture": "#all"}, "north": {"texture": "#all"}, "south": {"texture": "#all"}, "east": {"texture": "#all"}, "west": {"texture": "#all"}, "down": {"texture": "#all"}}}]});
    let models = vec![
        ("tile", json!({"parent": "minecraft:block/cube_all", "textures": {"all": tex("tile")}}), None),
        ("log", json!({"parent": "minecraft:block/cube_column", "textures": {"end": tex("log_top"), "side": tex("log_side")}}), None),
        ("mark", json!({"parent": "minecraft:block/cube_top", "textures": {"top": "minecraft:block/synthetic_mark", "side": tex("tile")}}), None),
    ];
    let own = serde_json::to_vec(&own_cube_all).unwrap();
    let b = user_pack("prio", &models, &[("assets/minecraft/models/block/cube_all.json", own.clone())]);

    // 自造 ZIP，故意加入损坏的同名 cube_all；读取它就会失败。
    let jar_cube_column = json!({"parent": "minecraft:block/block", "elements": [{"from": [2, 0, 2], "to": [14, 16, 14], "faces": {
        "up": {"texture": "#end"}, "down": {"texture": "#end"}, "north": {"texture": "#side"}, "south": {"texture": "#side"}, "east": {"texture": "#side"}, "west": {"texture": "#side"}}}]});
    let mut jar_files = BTreeMap::new();
    jar_files.insert("assets/minecraft/models/block/cube_all.json".to_string(), b"must not be read".to_vec());
    jar_files.insert("assets/minecraft/models/block/cube_column.json".to_string(), serde_json::to_vec(&jar_cube_column).unwrap());
    jar_files.insert("assets/minecraft/textures/block/synthetic_mark.png".to_string(), png(|x, y| if x == y { [255, 255, 0, 255] } else { [40, 40, 40, 255] }));
    jar_files.insert("assets/minecraft/textures/block/synthetic_mark.png.mcmeta".to_string(), br#"{"texture": {"blur": false}}"#.to_vec());
    let jar = tmp("prio-synthetic.jar");
    std::fs::write(&jar, write_zip(&jar_files)).unwrap();

    let extracted = snapshot(&b);
    let (mut lib, _, rec) = compile(&b, OverlayOptions { client_jar: Some(&jar), geometry_fallback: true });
    let got = files_of(&rec);
    let fb = fidelity::SOURCE_GEOMETRY_FALLBACK.to_string();
    let jar_src = fidelity::SOURCE_CLIENT_JAR.to_string();
    assert_eq!(got.get("assets/minecraft/models/block/cube_all.json"), None, "包内文件不得被覆盖或记录");
    assert_eq!(got["assets/minecraft/models/block/cube_column.json"], jar_src);
    assert_eq!(got["assets/minecraft/textures/block/synthetic_mark.png"], jar_src);
    assert_eq!(got["assets/minecraft/textures/block/synthetic_mark.png.mcmeta"], jar_src);
    assert_eq!(got["assets/minecraft/models/block/cube_top.json"], fb);
    assert_eq!(got["assets/minecraft/models/block/cube.json"], fb);
    assert_eq!(got["assets/minecraft/models/block/block.json"], "stub(display-only)");
    assert!(rec.iter().filter(|r| r["source"] == "client-jar").all(|r| r["redistributable"] == false));
    assert_eq!(std::fs::read(b.join("assets/minecraft/models/block/cube_all.json")).unwrap(), own);

    assert!(errors(&lib).is_empty(), "{:#?}", errors(&lib));
    let b_tile = lib.item(&item("tile")).layers[0].model.bounds.unwrap();
    assert!((b_tile.1[1] - 0.5).abs() < 1e-5, "用的应是包内半高 cube_all：{b_tile:?}");
    let b_log = lib.item(&item("log")).layers[0].model.bounds.unwrap();
    assert!((b_log.0[0] - 0.125).abs() < 1e-5, "用的应是 jar 里的 cube_column：{b_log:?}");

    assert!(rec.iter().all(|r| r["inMemory"] == true));
    assert_eq!(snapshot(&b), extracted, "即使库仍存活，也不得落地任何补充资源");
    drop(lib);
    assert_eq!(snapshot(&b), extracted);
}
