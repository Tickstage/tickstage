//! 场景 x-layers 的 model 层（Blockbench `.bbmodel` 骨骼动画）导出：prism-ward 与灰盒夹具的
//! from-scene → build → verify 全流程、阻断与预算，以及“交付包重放 ↔ studio-model 直接采样”的三角形级独立对照。
//!
//! 对照（preview 特性）不经过导出器：源端按 `./studio` 的 model 轨道语义直接解析场景 JSON（play / prism-ward 导演、
//! `(t − startTick) × timeScale`、`loopTicks`、`endTick`、`T(offset)·Ry(yawDeg)·S(scale)`），用 studio-model
//! 生成世界三角形并采样源贴图；交付端只读交付目录（manifest/FXP/资源包 → item-fx 重放，itemDisplay 恒为 none）。
//! 每个整 tick 双向配对（源可见点 → 交付面，交付可见点 → 源面），比较位置与预乘颜色；判据见 `compare` 的 method 字段。
//! 设置 `MODEL_LAYERS_QA_DIR` 时把对照报告写入该目录。
//!
//! 输出目录每次唯一（不清理已有目录）。

use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use studio_delivery::bundle::{self, BuildOptions};

const PW_ACCEPTS: &[&str] = &[
    "camera.control:omit:预览相机不进交付",
    "scene.blocks:omit:演示用石柱不进交付",
    "model.cues:omit:碎裂火花等 effects 关键帧不导出",
    "model.additive:approximate:加色改为全亮半透明",
    "model.color:approximate:颜色按档位量化",
    "model.fullbright:approximate:全亮改为实体亮度 15",
    "model.mesh_faces:approximate:网格面烘焙为零厚度面",
    "model.opacity:approximate:透明度按档位量化",
    "model.spawn_lag:approximate:部件实体生成后前 2 tick 略滞后",
    "model.uv_scroll:approximate:UV 滚动按整档换模型",
    "timing.subtick:approximate:tick 内突变推迟到下一 tick",
];

const GB_ACCEPTS: &[&str] = &[
    "item_fx.brightness_pair:approximate:插件只能设单值亮度",
    "item_fx.texture_animation:approximate:动画贴图按客户端时钟播放",
    "item_fx.spawn_lag:approximate:重新生成的实体前 2 tick 略滞后",
    "model.color:approximate:颜色按档位量化",
    "model.fullbright:approximate:全亮改为实体亮度 15",
    "model.opacity:approximate:透明度按档位量化",
    "model.spawn_lag:approximate:部件实体生成后前 2 tick 略滞后",
    "model.uv_scroll:approximate:UV 滚动按整档换模型",
    "timing.subtick:approximate:tick 内突变推迟到下一 tick",
];

fn studio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/layers").join(name)
}
fn prism_ward() -> PathBuf {
    studio().join("examples/layers/prism-ward.json")
}
fn graybox() -> PathBuf {
    fixture("model-graybox.json")
}

/// 每次调用都给出一个尚不存在的目录（进程号 + 时间戳 + 序号）。
fn tmp(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let p = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("model-layers")
        .join(format!("{name}-{}-{stamp}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    assert!(!p.exists());
    p
}

fn cli(args: &[&str]) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_studio-fx")).args(args).output().unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: 非 JSON 输出 {e}\n{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    (out.status.code().unwrap_or(-1), v)
}

fn from_scene(scene: &Path, out: &Path, accepts: &[&str]) -> (i32, Value) {
    let mut args = vec!["from-scene".to_string(), scene.display().to_string(), "--out".into(), out.display().to_string(), "--namespace".into(), "qa".into()];
    for a in accepts {
        args.push("--accept".into());
        args.push(a.to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    cli(&refs)
}

fn blocked(v: &Value) -> BTreeSet<String> {
    v["report"]["features"].as_array().into_iter().flatten().filter(|f| f["decision"] == "blocked").map(|f| f["feature"].as_str().unwrap().to_string()).collect()
}
fn fx_path(v: &Value) -> PathBuf {
    PathBuf::from(v["fx"].as_str().expect("应写出草稿"))
}
fn model_layer(v: &Value) -> &Value {
    v["report"]["layers"].as_array().unwrap().iter().find(|l| l["kind"] == "model").expect("报告应含 model 层")
}

/// from-scene（附确认）→ check → build → verify，返回 (from-scene 输出, 交付目录)。
fn export(scene: &Path, name: &str, accepts: &[&str]) -> (Value, PathBuf) {
    let draft = tmp(&format!("{name}-draft"));
    let (code, v) = from_scene(scene, &draft, accepts);
    assert_eq!(code, 0, "{name}: {}", serde_json::to_string_pretty(&v["errors"]).unwrap());
    let fx = fx_path(&v);
    let (code, c) = cli(&["check", &fx.display().to_string()]);
    assert_eq!(code, 0, "{name} check: {}", serde_json::to_string_pretty(&c["errors"]).unwrap());
    let out = tmp(&format!("{name}-bundle"));
    bundle::build(&[fx], &BuildOptions { out: out.clone(), description: None, vanilla: None }).unwrap_or_else(|(iss, _)| panic!("{name}: {:?}", iss.errors));
    let (iss, _) = bundle::verify(&out, None);
    assert!(iss.ok(), "{name}: {:?}", iss.errors);
    let (code, vv) = cli(&["verify", &out.display().to_string()]);
    assert_eq!(code, 0, "{name} verify: {vv}");
    (v, out)
}

fn fxp_of(bundle_dir: &Path) -> Value {
    let m: Value = serde_json::from_slice(&std::fs::read(bundle_dir.join("manifest.json")).unwrap()).unwrap();
    serde_json::from_slice(&std::fs::read(bundle_dir.join(m["effects"][0]["playback"]["path"].as_str().unwrap())).unwrap()).unwrap()
}

fn pack_files(bundle_dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let data = std::fs::read(bundle_dir.join("resourcepack.zip")).unwrap();
    let z = studio_delivery::zip::ZipReader::open(&data).unwrap();
    z.entries.iter().map(|e| (e.name.clone(), z.read(e).unwrap())).collect()
}

/// 交付包里 model 层的资源结构：每个 FXP 模型键都有物品定义 → 模型 → 贴图，坐标在原版范围内，贴图为 2 的幂。
fn check_model_resources(bundle_dir: &Path, layer_index: u64) -> (usize, usize) {
    let fxp = fxp_of(bundle_dir);
    let files = pack_files(bundle_dir);
    let seg = format!("/layer_{layer_index}/");
    let keys: Vec<&str> = fxp["models"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|k| k.contains(&seg)).collect();
    assert!(!keys.is_empty());
    let mut textures = BTreeSet::new();
    for k in &keys {
        let (ns, path) = k.split_once(':').unwrap();
        let item: Value = serde_json::from_slice(files.get(&format!("assets/{ns}/items/{path}.json")).unwrap_or_else(|| panic!("缺物品定义 {k}"))).unwrap();
        let mref = item["model"]["model"].as_str().unwrap();
        let (mns, mpath) = mref.split_once(':').unwrap();
        let model: Value = serde_json::from_slice(files.get(&format!("assets/{mns}/models/{mpath}.json")).unwrap_or_else(|| panic!("缺模型 {mref}"))).unwrap();
        let els = model["elements"].as_array().unwrap();
        if path.ends_with("/empty") {
            assert!(els.is_empty());
            continue;
        }
        assert!(!els.is_empty(), "{k} 非空模型应有元素");
        for e in els {
            for c in ["from", "to"] {
                for v in e[c].as_array().unwrap() {
                    let v = v.as_f64().unwrap();
                    assert!((-16.0..=32.0).contains(&v), "{k}: 元素坐标 {v} 超出原版 [-16, 32]");
                }
            }
            if let Some(r) = e.get("rotation") {
                // 单轴旋转只允许原版角度；多轴（x/y/z 字段）用于网格面
                if let Some(a) = r.get("angle") {
                    assert!([-45.0, -22.5, 0.0, 22.5, 45.0].contains(&a.as_f64().unwrap()), "{k}: 单轴角度 {a}");
                }
            }
        }
        for (_, t) in model["textures"].as_object().unwrap() {
            let (tns, tpath) = t.as_str().unwrap().split_once(':').unwrap();
            assert!(tpath.starts_with("item/"), "贴图须在 items 图集: {t}");
            textures.insert(format!("assets/{tns}/textures/{tpath}.png"));
        }
    }
    for t in &textures {
        let png = files.get(t).unwrap_or_else(|| panic!("缺贴图 {t}"));
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert!(w.is_power_of_two() && h.is_power_of_two() && w >= 16 && h >= 16, "{t}: {w}×{h}");
    }
    (keys.len(), textures.len())
}

fn ops_by_entity(fxp: &Value) -> std::collections::BTreeMap<String, Vec<(u64, String)>> {
    let mut out: std::collections::BTreeMap<String, Vec<(u64, String)>> = Default::default();
    for step in fxp["timeline"].as_array().unwrap() {
        let tick = step["tick"].as_u64().unwrap();
        for op in step["ops"].as_array().unwrap() {
            if let Some(e) = op["entity"].as_str() {
                out.entry(e.to_string()).or_default().push((tick, op["op"].as_str().unwrap().to_string()));
            }
        }
    }
    out
}

// ---------- prism-ward ----------

#[test]
fn prism_ward_model_layer_is_delivered_as_part_entities() {
    let (v, out) = export(&prism_ward(), "pw", PW_ACCEPTS);
    let l = model_layer(&v);
    assert_eq!(l["decision"], "approximated");
    assert_eq!(l["pointer"], "/layers/0");
    assert!(l["inputSha256"].as_str().is_some_and(|s| s.len() == 64));
    let feats: BTreeSet<(String, String)> = l["features"].as_array().unwrap().iter().map(|f| (f["feature"].as_str().unwrap().into(), f["decision"].as_str().unwrap().into())).collect();
    for f in ["layer.model", "model.pose", "model.part_split", "model.visibility", "model.texture_sequence"] {
        assert!(feats.contains(&(f.into(), "baked".into())), "{f}: {feats:?}");
    }
    for f in ["model.additive", "model.opacity", "model.color", "model.mesh_faces", "model.uv_scroll", "model.spawn_lag"] {
        assert!(feats.contains(&(f.into(), "approximated".into())), "{f}: {feats:?}");
    }
    assert!(feats.contains(&("model.cues".into(), "omitted".into())));

    let st = &l["stats"];
    let n = st["entityInstances"].as_u64().unwrap() as usize;
    assert_eq!(st["instances"].as_array().unwrap().len(), n);
    assert!(n > 10 && n <= 64);
    let q = &st["quantization"];
    assert!(q["modelsPlanned"].as_u64().unwrap() <= q["modelBudget"].as_u64().unwrap());
    assert!(q["modelBudget"].as_u64().unwrap() <= 1024);
    assert!(st["meshFaces"].as_u64().unwrap() > 0, "prism-ward 含网格面");
    assert!(st["cueKeyframes"].as_u64().unwrap() > 0);
    assert!(st["maxCornerError"].as_f64().unwrap() < 0.15);

    let fxp = fxp_of(&out);
    assert!(fxp["models"].as_array().unwrap().len() <= 1024);
    assert!(fxp["entities"].as_array().unwrap().len() <= 64);
    let (keys, textures) = check_model_resources(&out, 0);
    assert_eq!(keys as u64, q["modelsWritten"].as_u64().unwrap(), "FXP 模型键 = 报告的写出数");
    assert!(keys as u64 <= q["modelsPlanned"].as_u64().unwrap());
    assert!(textures > 0);

    // 每个部件实体只生成一次，生成/移除与报告一致
    let ops = ops_by_entity(&fxp);
    for inst in st["instances"].as_array().unwrap() {
        let id = inst["id"].as_str().unwrap();
        let o = ops.get(id).unwrap_or_else(|| panic!("FXP 缺实体 {id}"));
        let spawns: Vec<u64> = o.iter().filter(|x| x.1 == "spawn").map(|x| x.0).collect();
        assert_eq!(spawns, vec![inst["spawnTick"].as_u64().unwrap()], "{id}");
        let swaps = o.iter().filter(|x| x.1 == "model").count();
        assert_eq!(swaps as u64, inst["modelSwaps"].as_u64().unwrap(), "{id}");
    }
}

#[test]
fn prism_ward_blocks_without_explicit_confirmations() {
    // 不确认任何近似：model.* 近似项与 cues 都应阻断，且不写出可构建草稿
    let (code, v) = from_scene(&prism_ward(), &tmp("pw-none"), &[]);
    assert_ne!(code, 0);
    let b = blocked(&v);
    for f in ["model.additive", "model.opacity", "model.mesh_faces", "model.cues", "model.spawn_lag"] {
        assert!(b.contains(f), "{f}: {b:?}");
    }
    assert!(!b.contains("layer.model"), "model 层本身可导出: {b:?}");
    assert!(v["errors"].as_array().unwrap().iter().any(|e| e["code"] == "capability_blocked" && e["pointer"].as_str().unwrap().starts_with("/layers/0")));
    let (code, c) = cli(&["check", &fx_path(&v).display().to_string()]);
    assert_ne!(code, 0, "被阻断的草稿不能通过 check: {c}");

    // cues 是 Unsupported：只能 omit，不能 approximate
    let no_cues: Vec<&str> = PW_ACCEPTS.iter().copied().filter(|a| !a.starts_with("model.cues")).collect();
    let (code, v) = from_scene(&prism_ward(), &tmp("pw-nocues"), &no_cues);
    assert_ne!(code, 0);
    assert_eq!(blocked(&v), BTreeSet::from(["model.cues".to_string(), "model.sound_alias".to_string()]));
    let mut approx_cues = no_cues.clone();
    approx_cues.push("model.cues:approximate:试图近似");
    let (code, v) = from_scene(&prism_ward(), &tmp("pw-approxcues"), &approx_cues);
    assert_ne!(code, 0, "{v}");
}

#[test]
fn model_layer_over_budget_is_limit_exceeded() {
    use studio_delivery::{jsonv::Issues, model_export, source};
    let draft = tmp("pw-budget");
    let (code, v) = from_scene(&prism_ward(), &draft, PW_ACCEPTS);
    assert_eq!(code, 0, "{v}");
    let (src, _) = source::load_source(&fx_path(&v)).unwrap_or_else(|i| panic!("{:?}", i.errors));
    let layer = src.layers.iter().find(|l| matches!(l.status, source::LayerStatus::ExportModel(_))).unwrap();
    let source::LayerStatus::ExportModel(spec) = &layer.status else { unreachable!() };
    for (budget, entities) in [(8usize, 64usize), (1024, 4)] {
        let mut iss = Issues::default();
        let r = model_export::export(&src, layer, spec, budget, entities, &mut BTreeSet::new(), &mut Vec::new(), &mut iss);
        assert!(r.is_none(), "budget {budget}/{entities} 应失败");
        assert!(iss.errors.iter().any(|e| e.code == "limit_exceeded" && e.pointer == "/layers/0"), "{:?}", iss.errors);
    }
}

#[test]
fn capabilities_advertise_model_layer_export() {
    let (code, c) = cli(&["capabilities"]);
    assert_eq!(code, 0);
    let m = c["layers"]["kinds"].as_array().unwrap().iter().find(|k| k["kind"] == "model").expect("能力表应列出 model 层");
    assert_eq!(m["feature"], "layer.model");
    assert_eq!(m["exported"], true);
    assert_eq!(m["omitOnly"], serde_json::json!(["model.cues"]));
    let approx: BTreeSet<&str> = m["approximations"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for f in ["model.spawn_lag", "model.opacity", "model.color", "model.uv_scroll", "model.additive", "model.mesh_faces", "model.fullbright"] {
        assert!(approx.contains(f), "{f}: {approx:?}");
    }
    let feats: BTreeSet<&str> = c["features"].as_array().unwrap().iter().filter_map(|f| f["feature"].as_str()).collect();
    for f in ["model.pose", "model.part_split", "model.cues", "model.opacity"] {
        assert!(feats.contains(f), "{f}");
    }
}

// ---------- 灰盒 ----------

#[test]
fn graybox_model_layer_coexists_with_displays_and_item_fx() {
    let scene = graybox();
    let (v, out) = export(&scene, "gb", GB_ACCEPTS);
    let l = model_layer(&v);
    assert_eq!(l["decision"], "approximated");
    assert_eq!(l["pointer"], "/layers/1");
    let item_fx = v["report"]["layers"].as_array().unwrap().iter().find(|l| l["kind"] == "item-fx").unwrap();
    assert_eq!(item_fx["decision"], "approximated");

    // 草稿引用的输入副本与哈希
    let res = &v["layers"].as_array().unwrap().iter().find(|l| l["kind"] == "model").unwrap()["resources"];
    let roles: BTreeSet<&str> = res.as_array().unwrap().iter().map(|r| r["role"].as_str().unwrap()).collect();
    assert_eq!(roles, BTreeSet::from(["model"]));
    assert!(res[0]["to"].as_str().unwrap().ends_with("-graybox_lamp.bbmodel"));

    let st = &l["stats"];
    let inst = st["instances"].as_array().unwrap();
    let parts: BTreeSet<&str> = inst.iter().map(|i| i["part"].as_str().unwrap()).collect();
    assert_eq!(parts, BTreeSet::from(["root", "root_tilted", "arm", "lamp"]));
    let tilted = inst.iter().find(|i| i["part"] == "root_tilted").unwrap();
    assert_eq!(tilted["rotatedElement"], "tilted", "30° 的 y 轴旋转不在原版角度内，应拆成独立部件");
    let root = inst.iter().find(|i| i["part"] == "root").unwrap();
    assert!(root["elements"].as_array().unwrap().iter().any(|e| e == "fin"), "22.5° 旋转保留在元素上");
    let lamp = inst.iter().find(|i| i["part"] == "lamp").unwrap();
    assert!(lamp["modelSwaps"].as_u64().unwrap() > 5, "序列帧 / 透明度 / UV 滚动应换模型");
    assert_eq!(lamp["exportedBrightness"], 15, "emissive 贴图 → 实体亮度 15");
    for i in inst {
        // startTick 4、endTick 76
        assert!(i["spawnTick"].as_u64().unwrap() >= 4, "{i}");
        assert!(i["despawnTick"].as_u64().unwrap() <= 76, "{i}");
    }
    assert_eq!(st["meshFaces"], 0);

    let fxp = fxp_of(&out);
    let ents: BTreeSet<&str> = fxp["entities"].as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert!(ents.contains("beacon"), "{ents:?}");
    assert!(ents.iter().any(|e| e.starts_with("core")), "{ents:?}");
    assert!(ents.iter().filter(|e| e.starts_with("lamp_")).count() == 4, "{ents:?}");
    check_model_resources(&out, 1);

    // 输入哈希随模型文件内容变化：复制场景并改动模型一个字节
    let dir = tmp("gb-hash");
    std::fs::create_dir_all(dir.join("model-graybox")).unwrap();
    let mut s: Value = serde_json::from_slice(&std::fs::read(&scene).unwrap()).unwrap();
    s["x-layers"].as_array_mut().unwrap().retain(|x| x["kind"] == "model");
    std::fs::write(dir.join("scene.json"), serde_json::to_vec_pretty(&s).unwrap()).unwrap();
    let bb = std::fs::read(fixture("model-graybox/graybox_lamp.bbmodel")).unwrap();
    std::fs::write(dir.join("model-graybox/graybox_lamp.bbmodel"), &bb).unwrap();
    let model_only: Vec<&str> = GB_ACCEPTS.iter().copied().filter(|a| a.starts_with("model.") || a.starts_with("timing.")).collect();
    let (code, a) = from_scene(&dir.join("scene.json"), &tmp("gb-hash-a"), &model_only);
    assert_eq!(code, 0, "{a}");
    let mut bb2 = bb.clone();
    let i = bb2.iter().rposition(|&c| c == b'}').unwrap();
    bb2.insert(i, b' ');
    std::fs::write(dir.join("model-graybox/graybox_lamp.bbmodel"), &bb2).unwrap();
    let (code, b) = from_scene(&dir.join("scene.json"), &tmp("gb-hash-b"), &model_only);
    assert_eq!(code, 0, "{b}");
    assert_ne!(model_layer(&a)["inputSha256"], model_layer(&b)["inputSha256"]);
}

#[test]
fn graybox_without_item_fx_confirmations_blocks_only_named_features() {
    let accepts: Vec<&str> = GB_ACCEPTS.iter().copied().filter(|a| a.starts_with("item_fx.")).collect();
    let (code, v) = from_scene(&graybox(), &tmp("gb-block"), &accepts);
    assert_ne!(code, 0);
    let b = blocked(&v);
    let expect: BTreeSet<String> = ["model.color", "model.fullbright", "model.opacity", "model.spawn_lag", "model.uv_scroll", "timing.subtick"].iter().map(|s| s.to_string()).collect();
    assert_eq!(b, expect);
    let (code, c) = cli(&["check", &fx_path(&v).display().to_string()]);
    assert_ne!(code, 0, "被阻断的草稿不能通过 check: {c}");
}

// ---------- 交付包重放 ↔ studio-model 独立对照 ----------

#[cfg(feature = "preview")]
mod replay {
    use super::*;
    use serde_json::json;
    use std::collections::{BTreeMap, HashMap};
    use studio_delivery::fidelity::{self, AnchorOpts};
    use studio_item_fx as fx;
    use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
    use studio_model::{self as sm, Blend};

    type V3 = [f64; 3];
    type M4 = [[f64; 4]; 4];

    fn sub(a: V3, b: V3) -> V3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    fn dot(a: V3, b: V3) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn cross(a: V3, b: V3) -> V3 {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }
    fn norm(a: V3) -> V3 {
        let l = dot(a, a).sqrt();
        if l < 1e-12 {
            [0.0; 3]
        } else {
            [a[0] / l, a[1] / l, a[2] / l]
        }
    }
    fn lerp3(p: &[V3; 3], w: [f64; 3]) -> V3 {
        [0, 1, 2].map(|k| p[0][k] * w[0] + p[1][k] * w[1] + p[2][k] * w[2])
    }
    fn apply(m: &M4, p: V3) -> V3 {
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }
    fn f3(p: [f32; 3]) -> V3 {
        p.map(f64::from)
    }

    /// 三角形内 7 个采样点（重心坐标）。
    const SAMPLES: [[f64; 3]; 7] = [
        [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0],
        [0.7, 0.15, 0.15],
        [0.15, 0.7, 0.15],
        [0.15, 0.15, 0.7],
        [0.45, 0.45, 0.1],
        [0.1, 0.45, 0.45],
        [0.45, 0.1, 0.45],
    ];

    /// 点到三角形的最近距离与（裁到三角形内的）重心坐标。
    fn closest(p: V3, t: &[V3; 3]) -> (f64, [f64; 3]) {
        let (a, b, c) = (t[0], t[1], t[2]);
        let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
        let (d1, d2) = (dot(ab, ap), dot(ac, ap));
        let dist = |w: [f64; 3]| {
            let q = lerp3(t, w);
            (dot(sub(p, q), sub(p, q)).sqrt(), w)
        };
        if d1 <= 0.0 && d2 <= 0.0 {
            return dist([1.0, 0.0, 0.0]);
        }
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        if d3 >= 0.0 && d4 <= d3 {
            return dist([0.0, 1.0, 0.0]);
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            let v = d1 / (d1 - d3);
            return dist([1.0 - v, v, 0.0]);
        }
        let cp = sub(p, c);
        let (d5, d6) = (dot(ab, cp), dot(ac, cp));
        if d6 >= 0.0 && d5 <= d6 {
            return dist([0.0, 0.0, 1.0]);
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            let w = d2 / (d2 - d6);
            return dist([1.0 - w, 0.0, w]);
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            return dist([0.0, 1.0 - w, w]);
        }
        let den = 1.0 / (va + vb + vc);
        let (v, w) = (vb * den, vc * den);
        dist([1.0 - v - w, v, w])
    }

    /// 交付三角形上一个交付纹素（`w × h` 贴图）在源三角形 UV 上的半宽 `(|Δu|, |Δv|)`（归一化）。
    fn footprint(sp: &[V3; 3], suv: &[[f64; 2]; 3], dp: &[V3; 3], duv: &[[f64; 2]; 3], w: f64, h: f64) -> (f64, f64) {
        // 交付：纹素步长 → 世界向量
        let (e1, e2) = (sub(dp[1], dp[0]), sub(dp[2], dp[0]));
        let f1 = [(duv[1][0] - duv[0][0]) * w, (duv[1][1] - duv[0][1]) * h];
        let f2 = [(duv[2][0] - duv[0][0]) * w, (duv[2][1] - duv[0][1]) * h];
        let det = f1[0] * f2[1] - f2[0] * f1[1];
        if det.abs() < 1e-12 {
            return (0.0, 0.0);
        }
        let inv = [[f2[1] / det, -f2[0] / det], [-f1[1] / det, f1[0] / det]];
        let step = |c: usize| [0, 1, 2].map(|k| e1[k] * inv[0][c] + e2[k] * inv[1][c]);
        // 源：世界向量 → 源 UV 增量（投影到源三角形平面）
        let (g1, g2) = (sub(sp[1], sp[0]), sub(sp[2], sp[0]));
        let (a11, a12, a22) = (dot(g1, g1), dot(g1, g2), dot(g2, g2));
        let gd = a11 * a22 - a12 * a12;
        if gd.abs() < 1e-18 {
            return (0.0, 0.0);
        }
        let to_uv = |x: V3| {
            let (b1, b2) = (dot(g1, x), dot(g2, x));
            let (a, b) = ((a22 * b1 - a12 * b2) / gd, (a11 * b2 - a12 * b1) / gd);
            [0, 1].map(|k| a * (suv[1][k] - suv[0][k]) + b * (suv[2][k] - suv[0][k]))
        };
        let (du, dv) = (to_uv(step(0)), to_uv(step(1)));
        (0.5 * (du[0].abs() + dv[0].abs()), 0.5 * (du[1].abs() + dv[1].abs()))
    }

    /// 均匀网格（按三角形包围盒登记）。
    struct Grid {
        cell: f64,
        map: HashMap<[i64; 3], Vec<usize>>,
    }
    impl Grid {
        fn new(cell: f64, tris: impl Iterator<Item = [V3; 3]>, pad: f64) -> Self {
            let mut map: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
            for (i, t) in tris.enumerate() {
                let lo = [0, 1, 2].map(|k| ((t[0][k].min(t[1][k]).min(t[2][k]) - pad) / cell).floor() as i64);
                let hi = [0, 1, 2].map(|k| ((t[0][k].max(t[1][k]).max(t[2][k]) + pad) / cell).floor() as i64);
                if (0..3).map(|k| hi[k] - lo[k] + 1).product::<i64>() > 50_000 {
                    continue;
                }
                for x in lo[0]..=hi[0] {
                    for y in lo[1]..=hi[1] {
                        for z in lo[2]..=hi[2] {
                            map.entry([x, y, z]).or_default().push(i);
                        }
                    }
                }
            }
            Grid { cell, map }
        }
        fn near(&self, p: V3) -> &[usize] {
            let k = p.map(|v| (v / self.cell).floor() as i64);
            self.map.get(&k).map(Vec::as_slice).unwrap_or(&[])
        }
    }

    // ----- 源端：场景 JSON + studio-model -----

    enum Drive {
        Play(sm::Playback),
        Ward(WardDirector<'static>, WardScript),
    }

    struct Src {
        model: &'static sm::Model,
        drive: Drive,
        start: f64,
        end: Option<f64>,
        ts: f64,
        looped: Option<f64>,
        l: M4,
    }

    fn num(v: &Value, k: &str) -> Option<f64> {
        v.get(k).and_then(Value::as_f64)
    }

    fn source_layer(scene: &Path) -> Src {
        let s: Value = serde_json::from_slice(&std::fs::read(scene).unwrap()).unwrap();
        let dir = scene.parent().unwrap();
        let l = s["x-layers"].as_array().unwrap().iter().find(|l| l["kind"] == "model").unwrap();
        let model: &'static sm::Model = Box::leak(Box::new(sm::Model::load_file(dir.join(l["model"].as_str().unwrap())).unwrap()));
        let drive = if let Some(items) = l["play"].as_array() {
            let layers = items
                .iter()
                .map(|it| {
                    let idx = model.animation_index(it["animation"].as_str().unwrap()).unwrap();
                    let mut x = sm::Layer::new(idx, num(it, "startTick").unwrap_or(0.0));
                    match it["mode"].as_str() {
                        Some("once") => x = x.mode(sm::LoopMode::Once),
                        Some("hold") => x = x.mode(sm::LoopMode::Hold),
                        Some("loop") => x = x.mode(sm::LoopMode::Loop),
                        _ => {}
                    }
                    if let Some(v) = num(it, "speed") {
                        x = x.speed(v as f32);
                    }
                    if let Some(v) = num(it, "weight") {
                        x = x.weight(v as f32);
                    }
                    if let Some(v) = num(it, "stopTick") {
                        x = x.stop_at(v);
                    }
                    x
                })
                .collect();
            Drive::Play(sm::Playback { layers, life_origin_tick: 0.0, ..Default::default() })
        } else {
            let d = &l["director"];
            assert_eq!(d["kind"], "prism-ward");
            let script = WardScript::parse(&std::fs::read_to_string(dir.join(d["events"].as_str().unwrap())).unwrap()).unwrap();
            let director = WardDirector::new(model, script.events.clone(), WardTiming::default()).unwrap();
            Drive::Ward(director, script)
        };
        let off = l["offset"].as_array().map(|a| [0, 1, 2].map(|i| a[i].as_f64().unwrap())).unwrap_or([0.0; 3]);
        let (sn, cs) = num(l, "yawDeg").unwrap_or(0.0).to_radians().sin_cos();
        let k = num(l, "scale").unwrap_or(1.0);
        Src {
            model,
            drive,
            start: num(l, "startTick").unwrap_or(0.0),
            end: num(l, "endTick"),
            ts: num(l, "timeScale").unwrap_or(1.0),
            looped: num(l, "loopTicks"),
            l: [[cs * k, 0.0, sn * k, off[0]], [0.0, k, 0.0, off[1]], [-sn * k, 0.0, cs * k, off[2]], [0.0, 0.0, 0.0, 1.0]],
        }
    }

    struct STri {
        p: [V3; 3],
        n: V3,
        uv: [[f64; 2]; 3],
        slot: Option<usize>,
        frame: u32,
        wrap: bool,
        color: [f64; 4],
        double: bool,
    }

    fn source_tris(s: &Src, t: f64) -> Vec<STri> {
        if t < s.start || s.end.is_some_and(|e| t >= e) {
            return Vec::new();
        }
        let mut lt = (t - s.start) * s.ts;
        if let Some(lp) = s.looped {
            lt = lt.rem_euclid(lp);
        }
        let pose = match &s.drive {
            Drive::Play(pb) => s.model.sample(pb, lt, sm::Mat4::IDENTITY),
            Drive::Ward(d, script) => {
                let st = d.state_at(lt);
                let Some(pb) = d.playback_for(&st) else { return Vec::new() };
                s.model.sample(&pb, lt, d.root_at(lt, &|x| script.owner_position(x)))
            }
        };
        let mut out = Vec::new();
        for b in pose.geometry(s.model).batches {
            for tri in b.indices.chunks_exact(3) {
                let v = [0, 1, 2].map(|i| b.vertices[tri[i] as usize]);
                let p = v.map(|x| apply(&s.l, f3(x.position)));
                out.push(STri {
                    p,
                    n: norm(cross(sub(p[1], p[0]), sub(p[2], p[0]))),
                    uv: v.map(|x| [x.uv[0] as f64, x.uv[1] as f64]),
                    slot: b.material.texture,
                    frame: b.material.frame,
                    wrap: b.uv_wrap,
                    color: b.color.map(f64::from),
                    double: b.material.double_sided,
                });
            }
        }
        out
    }

    /// 源贴图最近邻采样（与 `./studio` 一致：uv_wrap 时 Repeat；序列帧只在当前帧带内）。
    fn src_texel(m: &sm::Model, slot: Option<usize>, frame: u32, uv: [f64; 2], wrap: bool) -> [f64; 4] {
        let Some(t) = slot.and_then(|s| m.textures.get(s)) else { return [1.0; 4] };
        let Some(px) = &t.rgba else { return [1.0; 4] };
        let (w, h) = (t.width as i64, t.height as i64);
        let fr = t.frames.max(1) as i64;
        let fh = (h / fr).max(1);
        let band = (frame as i64).min(fr - 1) * fh;
        let mut x = (uv[0] * w as f64).floor() as i64;
        let mut y = (uv[1] * h as f64).floor() as i64;
        if wrap {
            x = x.rem_euclid(w);
            y = if fr > 1 { y.clamp(band, band + fh - 1) } else { y.rem_euclid(h) };
        } else {
            x = x.clamp(0, w - 1);
            y = y.clamp(band, band + fh - 1);
        }
        let i = ((y * w + x) * 4) as usize;
        [0, 1, 2, 3].map(|k| px[i + k] as f64 / 255.0)
    }

    /// 期望的预乘颜色：`(rgb·a, a)`；加色为发光量 `rgb·a·c`，alpha 不比较（None）。
    fn src_pm(m: &sm::Model, t: &STri, uv: [f64; 2]) -> ([f64; 3], Option<f64>) {
        let x = src_texel(m, t.slot, t.frame, uv, t.wrap);
        let c = t.color;
        let blend = t.slot.and_then(|s| m.textures.get(s)).map(|x| x.blend).unwrap_or(Blend::Opaque);
        if blend == Blend::Additive {
            return ([0, 1, 2].map(|k| x[k] * x[3] * c[k]), None);
        }
        let mut a = x[3] * c[3];
        if c[3] >= 0.999 && matches!(blend, Blend::Opaque | Blend::Cutout) && a < 0.1 {
            a = 0.0;
        }
        ([0, 1, 2].map(|k| x[k] * c[k] * a), Some(a))
    }

    // ----- 交付端：交付目录 → item-fx -----

    struct Delivered {
        lib: fx::AssetLibrary,
        tl: fx::Timeline,
        duration: u32,
    }

    struct DTri {
        p: [V3; 3],
        n: V3,
        uv: [[f64; 2]; 3],
        tex: fx::TextureId,
        frame: fx::TextureFrame,
        cutout: bool,
        tint: [f64; 3],
        entity: String,
        age: f64,
    }

    fn delivered(bundle_dir: &Path) -> Delivered {
        let ob = fidelity::open_bundle(bundle_dir, &tmp("replay")).unwrap_or_else(|(iss, _)| panic!("{:?}", iss.errors));
        let overlay = fidelity::vanilla_overlay(&ob.pack_dir, &ob.verify_summary, None).unwrap();
        let layers = fidelity::layers_from_playback(&ob.effects[0].fxp, AnchorOpts::default());
        let spec: fx::TimelineSpec = serde_json::from_value(layers.timeline).unwrap();
        let mut lib = fx::AssetLibrary::open_with_fallback(&ob.pack_dir, overlay).unwrap();
        let tl = fx::Timeline::compile(&spec, &mut lib).unwrap();
        Delivered { lib, tl, duration: layers.duration }
    }

    fn delivered_tris(d: &Delivered, t: f64, seg: &str) -> Vec<DTri> {
        let f = d.tl.sample(&d.lib, fx::TickTime::from_ticks(t));
        let mut out = Vec::new();
        for e in &f.entities {
            if !e.item_model.contains(seg) {
                continue;
            }
            assert_eq!(e.item_display, fx::DisplayContext::None);
            for l in &e.layers {
                for dc in &l.draws {
                    let b = l.batch(dc);
                    assert!(!d.lib.texture(dc.texture).missing, "{}: 缺贴图", e.item_model);
                    for tri in b.indices.chunks_exact(3) {
                        let idx = [0, 1, 2].map(|i| tri[i] as usize);
                        let p = idx.map(|i| f3(l.model_to_world.transform_point(b.positions[i])));
                        let c = cross(sub(p[1], p[0]), sub(p[2], p[0]));
                        if dot(c, c) < 1e-16 {
                            continue; // 缩放为 0 的实体：零面积，客户端不可见
                        }
                        out.push(DTri {
                            p,
                            n: norm(cross(sub(p[1], p[0]), sub(p[2], p[0]))),
                            uv: idx.map(|i| [b.uvs[i][0] as f64, b.uvs[i][1] as f64]),
                            tex: dc.texture,
                            frame: dc.texture_frame,
                            cutout: dc.material == fx::Material::Cutout,
                            tint: [0, 1, 2].map(|k| dc.color[k] as f64),
                            entity: e.id.clone(),
                            age: e.age,
                        });
                    }
                }
            }
        }
        out
    }

    fn del_pm(d: &Delivered, t: &DTri, w: [f64; 3]) -> ([f64; 3], f64) {
        let asset = d.lib.texture(t.tex);
        let rgba = asset.rgba(t.frame);
        let u = t.uv[0][0] * w[0] + t.uv[1][0] * w[1] + t.uv[2][0] * w[2];
        let v = t.uv[0][1] * w[0] + t.uv[1][1] * w[1] + t.uv[2][1] * w[2];
        let x = ((u * asset.width as f64).floor() as i64).clamp(0, asset.width as i64 - 1);
        let y = ((v * asset.height as f64).floor() as i64).clamp(0, asset.height as i64 - 1);
        let i = ((y * asset.width as i64 + x) * 4) as usize;
        let px = [0, 1, 2, 3].map(|k| rgba[i + k] as f64 / 255.0);
        let mut a = px[3];
        if t.cutout && a < 0.1 {
            a = 0.0;
        }
        ([0, 1, 2].map(|k| px[k] * t.tint[k] * a), a)
    }

    fn pm_gap(s: &([f64; 3], Option<f64>), d: &([f64; 3], f64)) -> f64 {
        let mut g = (0..3).map(|k| (s.0[k] - d.0[k]).abs()).fold(0.0, f64::max);
        if let Some(a) = s.1 {
            g = g.max((a - d.1).abs());
        }
        g
    }

    /// 对照：每个整 tick，源三角形内采样点 → 交付端同朝向三角形（距离 ≤ `geo_tol`）的颜色；
    /// 反向：交付端可见采样点 → 源三角形。源颜色取 UV 邻域（±0.35 纹素，UV 滚动层再加半个量化步长）内最接近的值。
    fn compare(name: &str, scene: &Path, bundle_dir: &Path, report: &Value) -> Value {
        let src = source_layer(scene);
        let del = delivered(bundle_dir);
        let st = &report["stats"];
        let q = &st["quantization"];
        let (so, sc, su) = (q["opacityStep"].as_f64().unwrap(), q["colorStep"].as_f64().unwrap(), q["uvStepPixels"].as_f64().unwrap());
        // 量化半步（颜色 + 透明度）+ 8 位取整与加色 (S/α, α) 编码
        let color_tol = 0.5 * (so + sc) + 3.0 / 255.0;
        let seg = format!("/layer_{}/", report["index"].as_u64().unwrap());
        const GEO_TOL: f64 = 0.01;
        const LAG_TOL: f64 = 0.3;
        // 导出器报告的部件包围盒角点误差上界：面上任意点的偏差不超过它（仿射插值）
        let bound = st["maxCornerError"].as_f64().unwrap() + 0.002;
        let (mut within_bound, mut max_bound_geo) = (0usize, 0.0f64);
        let mut max_bound_case: Option<Value> = None;
        let (mut color_checked, mut color_skipped) = (0usize, 0usize);
        let mut gap_hist = [0usize; 4];
        let mut max_case: Option<Value> = None;
        #[derive(Default)]
        struct Half {
            points: usize,
            lag: usize,
            far: usize,
            hist: [usize; 4],
            max: f64,
            max_tick: f64,
        }
        let mut half = Half::default();

        let (mut points, mut matched, mut lag_matched, mut missing, mut color_bad) = (0usize, 0usize, 0usize, 0usize, 0usize);
        let (mut rev_points, mut rev_missing) = (0usize, 0usize);
        let mut max_geo: f64 = 0.0;
        let mut max_color: f64 = 0.0;
        let mut geo_hist = [0usize; 4];
        let mut ticks_with_geometry = 0usize;
        let mut src_tri_total = 0usize;
        let mut del_tri_total = 0usize;
        let mut worst_missing: Vec<Value> = Vec::new();
        let mut worst_color: Vec<Value> = Vec::new();
        let mut rev_examples: Vec<Value> = Vec::new();
        let mut per_tick: BTreeMap<u32, Value> = BTreeMap::new();

        for tick in 0..del.duration {
            let t = tick as f64;
            let s = source_tris(&src, t);
            let d = delivered_tris(&del, t, &seg);
            if s.is_empty() && d.is_empty() {
                continue;
            }
            ticks_with_geometry += 1;
            src_tri_total += s.len();
            del_tri_total += d.len();
            let dgrid = Grid::new(0.25, d.iter().map(|x| x.p), LAG_TOL);
            let sgrid = Grid::new(0.25, s.iter().map(|x| x.p), LAG_TOL.max(bound));
            let (mut tick_bad, mut tick_missing, mut tick_rev) = (0usize, 0usize, 0usize);
            for st_ in &s {
                let model = src.model;
                let tex = st_.slot.and_then(|i| model.textures.get(i));
                let (tw, th) = tex.and_then(|x| x.rgba.as_ref().map(|_| (x.width as f64, x.height as f64))).unwrap_or((16.0, 16.0));
                let (uvw, uvh, frames) = tex.map(|x| (if x.uv_width > 0.0 { x.uv_width as f64 } else { 16.0 }, if x.uv_height > 0.0 { x.uv_height as f64 } else { 16.0 }, x.frames.max(1) as f64)).unwrap_or((16.0, 16.0, 1.0));
                // UV 滚动按 su 像素量化：源端邻域加半个量化步长
                let (su_u, su_v) = if st_.wrap { (0.5 * su / uvw, 0.5 * su / (uvh * frames)) } else { (0.0, 0.0) };
                let (ru, rv) = (su_u + 0.35 / tw, su_v + 0.35 / th);
                let offsets = [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)];
                for w in SAMPLES {
                    let p = lerp3(&st_.p, w);
                    let uv0 = [0, 1].map(|k| st_.uv[0][k] * w[0] + st_.uv[1][k] * w[1] + st_.uv[2][k] * w[2]);
                    let cands: Vec<([f64; 3], Option<f64>)> = offsets
                        .iter()
                        .map(|(a, b)| src_pm(model, st_, [uv0[0] + a * ru, uv0[1] + b * rv]))
                        .collect();
                    let visible = cands.iter().any(|c| c.1.map_or(c.0.iter().any(|v| *v > color_tol), |a| a > color_tol));
                    points += 1;
                    // 交付端候选：同朝向、距离最近
                    let mut best: Option<(f64, usize, [f64; 3])> = None;
                    for &j in dgrid.near(p) {
                        let dt = &d[j];
                        if dot(dt.n, st_.n) < 0.99 {
                            continue;
                        }
                        let (dist, bw) = closest(p, &dt.p);
                        if best.map_or(true, |b| dist < b.0 - 1e-9) {
                            best = Some((dist, j, bw));
                        }
                    }
                    let geo = best.map(|b| b.0).unwrap_or(f64::INFINITY);
                    if geo <= GEO_TOL {
                        matched += 1;
                        max_geo = max_geo.max(geo);
                        geo_hist[match geo {
                            g if g < 1e-4 => 0,
                            g if g < 1e-3 => 1,
                            g if g < 3e-3 => 2,
                            _ => 3,
                        }] += 1;
                    } else if best.is_some_and(|b| b.0 <= LAG_TOL && d[b.1].age <= 2.0 + 1e-9) {
                        // 生成滞后（model.spawn_lag，报告 maxStartLag 单列，不计入 maxCornerError）
                        lag_matched += 1;
                        continue;
                    } else if geo <= bound {
                        within_bound += 1;
                        if geo > max_bound_geo {
                            max_bound_geo = geo;
                            max_bound_case = best.map(|b| json!({ "tick": t, "point": p, "distance": geo, "deliveredEntity": d[b.1].entity, "age": d[b.1].age }));
                        }
                        continue;
                    } else if dgrid.near(p).iter().any(|&j| d[j].age <= 2.0 + 1e-9 && dot(d[j].n, st_.n) > 0.95 && closest(p, &d[j].p).0 <= LAG_TOL) {
                        lag_matched += 1;
                        continue;
                    } else if visible {
                        missing += 1;
                        tick_missing += 1;
                        if worst_missing.len() < 24 {
                            worst_missing.push(json!({ "tick": t, "point": p, "normal": st_.n, "nearest": if geo.is_finite() { json!(geo) } else { json!(null) },
                                                       "nearestEntity": best.map(|b| d[b.1].entity.clone()) }));
                        }
                        continue;
                    } else {
                        continue;
                    }
                    // 颜色：同一位置所有重合候选中最接近的
                    let lim = geo.max(GEO_TOL);
                    let mut gap = f64::INFINITY;
                    let mut gap_at: Option<(usize, ([f64; 3], f64), ([f64; 3], Option<f64>))> = None;
                    for &j in dgrid.near(p) {
                        let dt = &d[j];
                        if dot(dt.n, st_.n) < 0.99 {
                            continue;
                        }
                        let (dist, bw) = closest(p, &dt.p);
                        if dist > lim + 1e-9 {
                            continue;
                        }
                        let dp = del_pm(&del, dt, bw);
                        // 交付纹素可能跨越源纹素边界（网格面按密度重采样）：源端取该交付纹素在源 UV 上的足迹（半宽）内的所有源纹素
                        let asset = del.lib.texture(dt.tex);
                        let (eu, ev) = footprint(&st_.p, &st_.uv, &dt.p, &dt.uv, asset.width as f64, asset.height as f64);
                        let hu = (su_u + eu + 0.1 / tw).max(0.35 / tw);
                        let hv = (su_v + ev + 0.1 / th).max(0.35 / th);
                        let nu = ((4.0 * hu * tw).ceil() as i64).clamp(2, 32);
                        let nv = ((4.0 * hv * th).ceil() as i64).clamp(2, 32);
                        let c = src_pm(model, st_, uv0);
                        let g = pm_gap(&c, &dp);
                        if g < gap {
                            gap = g;
                            gap_at = Some((j, dp, c));
                        }
                        for iu in 0..=nu {
                            for iv in 0..=nv {
                                let uv = [uv0[0] - hu + 2.0 * hu * iu as f64 / nu as f64, uv0[1] - hv + 2.0 * hv * iv as f64 / nv as f64];
                                let c = src_pm(model, st_, uv);
                                let g = pm_gap(&c, &dp);
                                if g < gap {
                                    gap = g;
                                    gap_at = Some((j, dp, c));
                                }
                            }
                        }
                    }
                    if best.is_some_and(|b| d[b.1].age <= 2.0 + 1e-9) || geo > 1e-4 {
                        // 生成滞后 / 位姿已有偏差的点只核对位置：面内滑移无法由点面距离看出，纹素可能错位
                        color_skipped += 1;
                        continue;
                    }
                    color_checked += 1;
                    if gap > max_color {
                        max_color = gap;
                        max_case = gap_at.map(|(j, dp, sp)| {
                            json!({ "tick": t, "point": p, "uv": uv0, "sourceColor": st_.color, "sourceFrame": st_.frame, "deliveredEntity": d[j].entity, "deliveredPm": dp, "sourcePm": sp })
                        });
                    }
                    gap_hist[match gap {
                        g if g <= 2.0 / 255.0 => 0,
                        g if g <= 0.5 * (so + sc) + 2.0 / 255.0 => 1,
                        g if g <= color_tol => 2,
                        _ => 3,
                    }] += 1;
                    if gap > color_tol {
                        color_bad += 1;
                        tick_bad += 1;
                        if worst_color.len() < 64 && tick_bad <= 2 {
                            let tex_name = st_.slot.and_then(|i| model.textures.get(i)).map(|x| format!("{} {:?}", x.name, x.blend));
                            let (dj, dp, sp) = gap_at.map(|(j, a, b)| (Some(d[j].entity.clone()), json!(a), json!(b))).unwrap_or((None, json!(null), json!(null)));
                            worst_color.push(json!({ "tick": t, "point": p, "gap": gap, "geo": geo, "texture": tex_name, "frame": st_.frame, "wrap": st_.wrap, "sourceColor": st_.color, "uv": uv0,
                                                     "deliveredEntity": dj, "deliveredPm": dp, "sourcePm": sp,
                                                     "sourceWindow": (-1..=1).flat_map(|b| (-1..=1).map(move |a| (a, b))).map(|(a, b)| src_texel(model, st_.slot, st_.frame, [uv0[0] + a as f64 / tw, uv0[1] + b as f64 / th], st_.wrap).map(|x| (x * 255.0).round())).collect::<Vec<_>>(),
                                                     "deliveredTexture": gap_at.map(|(j, _, _)| del.lib.texture(d[j].tex).id.to_string()),
                                                     "deliveredUv": gap_at.map(|(j, _, _)| { let w = closest(p, &d[j].p).1; [0, 1].map(|k| d[j].uv[0][k] * w[0] + d[j].uv[1][k] * w[1] + d[j].uv[2][k] * w[2]) }),
                                                     "deliveredSize": gap_at.map(|(j, _, _)| { let a = del.lib.texture(d[j].tex); [a.width, a.height] }) }));
                        }
                    }
                }
            }
            // 反向：交付端可见点必须落在源三角形上（双面源也接受反向朝向）
            for dt in &d {
                for w in SAMPLES {
                    let dp = del_pm(&del, dt, w);
                    if dp.1 <= color_tol && dp.0.iter().all(|v| *v <= color_tol) {
                        continue;
                    }
                    rev_points += 1;
                    let p = lerp3(&dt.p, w);
                    let lag = dt.age <= 2.0 + 1e-9;
                    let (tol, cmin) = if lag { (LAG_TOL, 0.95) } else { (bound.max(0.03), 0.99) };
                    let ok = sgrid.near(p).iter().any(|&i| {
                        let s_ = &s[i];
                        let c = dot(s_.n, dt.n);
                        (c > cmin || (s_.double && c < -cmin)) && closest(p, &s_.p).0 <= tol
                    });
                    if !ok {
                        rev_missing += 1;
                        tick_rev += 1;
                        if rev_examples.len() < 64 && tick_rev <= 2 {
                            let nearest = s.iter().map(|x| (closest(p, &x.p).0, dot(x.n, dt.n))).min_by(|a, b| a.0.total_cmp(&b.0));
                            rev_examples.push(json!({ "tick": t, "point": p, "normal": dt.n, "entity": dt.entity, "age": dt.age, "alpha": dp.1,
                                                      "nearestSource": nearest.map(|x| json!({ "distance": x.0, "normalDot": x.1 })) }));
                        }
                    }
                }
            }
            // 半 tick 只核对位置（插值段、子 tick 保持与左极限的实际效果），只统计不断言
            {
                let th = t + 0.5;
                let sh = source_tris(&src, th);
                let dh = delivered_tris(&del, th, &seg);
                let hgrid = Grid::new(0.25, dh.iter().map(|x| x.p), LAG_TOL);
                for st_ in &sh {
                    for w in &SAMPLES[..4] {
                        let p = lerp3(&st_.p, *w);
                        let best = hgrid
                            .near(p)
                            .iter()
                            .filter(|&&j| dot(dh[j].n, st_.n) > 0.95)
                            .map(|&j| (closest(p, &dh[j].p).0, dh[j].age))
                            .min_by(|a, b| a.0.total_cmp(&b.0));
                        match best {
                            Some((_, age)) if age <= 2.0 + 1e-9 => half.lag += 1,
                            Some((g, _)) => {
                                half.points += 1;
                                half.hist[match g {
                                    g if g < 1e-3 => 0,
                                    g if g < 1e-2 => 1,
                                    g if g <= bound => 2,
                                    _ => 3,
                                }] += 1;
                                if g > half.max {
                                    half.max = g;
                                    half.max_tick = th;
                                }
                            }
                            None => half.far += 1,
                        }
                    }
                }
            }
            if tick_bad + tick_missing + tick_rev > 0 || tick % 20 == 0 {
                per_tick.insert(tick, json!({ "sourceTriangles": s.len(), "deliveredTriangles": d.len(), "colorMismatch": tick_bad, "missing": tick_missing, "reverseUnmatched": tick_rev }));
            }
        }
        json!({
            "name": name,
            "method": "源：场景 x-layers 的 model 层按 ./studio 语义解析（play / prism-ward 导演、时间映射、T(offset)·Ry(yawDeg)·S(scale)）→ studio-model 世界三角形 + 源贴图最近邻；交付：manifest/FXP/资源包 → layers_from_playback → item-fx 三角形 + 交付贴图（零面积三角形不计）。每个整 tick，源三角形 7 个内点找同朝向交付三角形：≤0.01 格为匹配，≤ 报告的 maxCornerError 记为界内偏差，实体生成后 2 tick 内放宽到 0.3 格（法线夹角 18° 内）；匹配且位姿偏差 ≤1e-4 格、非生成滞后的点比较预乘颜色（加色比较发光量 rgb·a·c），源端取交付纹素在源 UV 上的足迹（UV 滚动另加半个量化步长）内最接近的值；反向检查交付端可见点落在源三角形上（双面源接受反向朝向）。",
            "colorTolerance": color_tol,
            "quantization": q,
            "ticksWithGeometry": ticks_with_geometry,
            "sourceTriangles": src_tri_total,
            "deliveredTriangles": del_tri_total,
            "points": points,
            "matched": matched,
            "withinReportedBound": within_bound,
            "reportedCornerBound": bound,
            "maxWithinBoundDistance": max_bound_geo,
            "maxWithinBoundCase": max_bound_case,
            "spawnLagMatched": lag_matched,
            "missingVisible": missing,
            "colorChecked": color_checked,
            "colorSkippedLagOrOffset": color_skipped,
            "colorMismatch": color_bad,
            "maxGeometryDistance": max_geo,
            "geometryHistogram": { "<1e-4": geo_hist[0], "<1e-3": geo_hist[1], "<3e-3": geo_hist[2], "<=1e-2": geo_hist[3] },
            "maxColorGap": max_color,
            "maxColorCase": max_case,
            "colorGapHistogram": { "<=2/255": gap_hist[0], "<=量化半步+2/255": gap_hist[1], "<=容差(量化半步+3/255)": gap_hist[2], ">容差": gap_hist[3] },
            "halfTickGeometry": {
                "note": "t+0.5 时源三角形 4 个内点到交付同朝向（夹角 18° 内）三角形的距离；含子 tick 突变保持（timing.subtick）造成的偏差，只统计不断言",
                "points": half.points, "spawnLag": half.lag, "noCandidateWithin0.3": half.far,
                "histogram": { "<1e-3": half.hist[0], "<1e-2": half.hist[1], "<=reportedCornerBound": half.hist[2], ">reportedCornerBound": half.hist[3] },
                "max": half.max, "maxTick": half.max_tick,
            },
            "reversePoints": rev_points,
            "reverseUnmatched": rev_missing,
            "missingExamples": worst_missing,
            "colorExamples": worst_color,
            "reverseExamples": rev_examples,
            "ticks": per_tick,
        })
    }

    fn qa_write(name: &str, report: &Value) {
        if let Ok(dir) = std::env::var("MODEL_LAYERS_QA_DIR") {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{name}.json")), serde_json::to_vec_pretty(report).unwrap()).unwrap();
        }
    }

    fn check(name: &str, r: &Value) {
        let points = r["points"].as_u64().unwrap() as f64;
        assert!(points > 1000.0, "{name}: 采样点过少 {r}");
        assert_eq!(r["missingVisible"], 0, "{name}: 源可见点在交付端缺失\n{}", serde_json::to_string_pretty(&r["missingExamples"]).unwrap());
        assert_eq!(r["colorMismatch"], 0, "{name}: 颜色超差\n{}", serde_json::to_string_pretty(&r["colorExamples"]).unwrap());
        assert_eq!(r["reverseUnmatched"], 0, "{name}: 交付端多出可见面\n{}", serde_json::to_string_pretty(&r["reverseExamples"]).unwrap());
        assert!(r["maxGeometryDistance"].as_f64().unwrap() <= 0.01);
        assert!(r["spawnLagMatched"].as_f64().unwrap() < 0.1 * points, "{name}: 生成滞后点过多");
        assert!(r["withinReportedBound"].as_f64().unwrap() < 0.02 * points, "{name}: 超出 0.01 格的点过多");
    }

    #[test]
    fn graybox_replay_matches_studio_model_triangles() {
        let (v, out) = export(&graybox(), "gb-replay", GB_ACCEPTS);
        let r = compare("graybox", &graybox(), &out, model_layer(&v));
        qa_write("graybox-replay", &r);
        check("graybox", &r);
    }

    #[test]
    fn prism_ward_replay_matches_studio_model_triangles() {
        let (v, out) = export(&prism_ward(), "pw-replay", PW_ACCEPTS);
        let r = compare("prism-ward", &prism_ward(), &out, model_layer(&v));
        qa_write("prism-ward-replay", &r);
        check("prism-ward", &r);
    }
}
