//! 场景 x-layers 导出：逐层识别与阻断、显式省略、item-fx 物品动画交付，以及“交付包重放 ↔ 源 item-fx”独立对照。
//!
//! 对照不经过导出器的采样代码：源端按 CLI 渲染语义（`(t − startTick) × timeScale`、`loopTicks` 取模、
//! `T(offset)·Ry(yawDeg)·S(scale)`）直接读场景 JSON + item-fx 时间线；交付端只读交付目录
//! （`fidelity::open_bundle` → `layers_from_playback` → item-fx，itemDisplay 恒为 none）。
//! 设置 `EXPORT_LAYERS_QA_DIR` 时把对照报告写入该目录；`EXPORT_LAYERS_QA_PAIRS="名称|场景|交付目录;…"` 追加外部样例。

use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use studio_delivery::bundle::{self, BuildOptions};

const APPROX_ACCEPTS: [&str; 3] = [
    "item_fx.brightness_pair:approximate:插件只能设单值亮度，取 max(block, sky)",
    "item_fx.texture_animation:approximate:动画贴图按客户端时钟播放",
    "item_fx.spawn_lag:approximate:重新生成的实体前 2 tick 略滞后",
];

fn studio() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/layers").join(name)
}
fn tmp(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join("export-layers").join(name);
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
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
fn error_codes(v: &Value) -> BTreeSet<(String, String)> {
    v["errors"].as_array().into_iter().flatten().map(|e| (e["code"].as_str().unwrap().into(), e["pointer"].as_str().unwrap_or("").into())).collect()
}
fn fx_path(v: &Value) -> PathBuf {
    PathBuf::from(v["fx"].as_str().expect("应写出草稿"))
}

/// from-scene（附确认）→ build → verify，返回 (from-scene 输出, 交付目录)。
fn export(scene: &Path, name: &str, accepts: &[&str]) -> (Value, PathBuf) {
    let draft = tmp(&format!("{name}-draft"));
    let (code, v) = from_scene(scene, &draft, accepts);
    assert_eq!(code, 0, "{name}: {}", serde_json::to_string_pretty(&v["errors"]).unwrap());
    let out = tmp(&format!("{name}-bundle"));
    bundle::build(&[fx_path(&v)], &BuildOptions { out: out.clone(), description: None, vanilla: None }).unwrap_or_else(|(iss, _)| panic!("{name}: {:?}", iss.errors));
    let (iss, _) = bundle::verify(&out, None);
    assert!(iss.ok(), "{name}: {:?}", iss.errors);
    (v, out)
}

fn fxp_of(bundle_dir: &Path) -> Value {
    let m: Value = serde_json::from_slice(&std::fs::read(bundle_dir.join("manifest.json")).unwrap()).unwrap();
    serde_json::from_slice(&std::fs::read(bundle_dir.join(m["effects"][0]["playback"]["path"].as_str().unwrap())).unwrap()).unwrap()
}

// ---------- 识别与阻断 ----------

#[test]
fn crystal_ripple_pure_layers_are_delivered_as_item_display_animation() {
    let scene = studio().join("examples/layers/crystal-ripple.json");
    let (code, v) = from_scene(&scene, &tmp("cr-blocked"), &[]);
    assert_eq!(code, 1);
    assert_eq!(
        blocked(&v),
        ["camera.control", "scene.blocks", "item_fx.brightness_pair", "item_fx.texture_animation", "item_fx.spawn_lag"].map(String::from).into_iter().collect()
    );
    let layers = v["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 2);
    for (i, l) in layers.iter().enumerate() {
        assert_eq!(l["kind"], "item-fx");
        assert_eq!(l["scenePointer"], format!("/x-layers/{i}"));
        assert_eq!(l["inputSha256"].as_str().unwrap().len(), 64);
        assert_eq!(l["decision"], "blocked", "{l}");
    }

    let mut acc = APPROX_ACCEPTS.to_vec();
    acc.extend(["camera.control:omit:镜头由玩家控制", "scene.blocks:omit:不放置方块"]);
    let (v, out) = export(&scene, "cr", &acc);
    let ids: Vec<&str> = v["layers"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["ripple-core", "ripple-ring"]);
    assert!(v["layers"].as_array().unwrap().iter().all(|l| l["decision"] == "approximated"));

    let m: Value = serde_json::from_slice(&std::fs::read(out.join("manifest.json")).unwrap()).unwrap();
    let models: Vec<&str> = m["effects"][0]["itemModels"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(models, (0..6).map(|i| format!("crystal_ripple:ripple/f{i}")).collect::<Vec<_>>(), "无普通 display，只交付真实物品模型");

    // 中央涟漪 5 倍慢放：场景 tick 10,15,…,35 依次为 f0…f5（同一实体的换模型 + 错峰实体）
    let fxp = fxp_of(&out);
    let mut shown: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for st in fxp["timeline"].as_array().unwrap() {
        for op in st["ops"].as_array().unwrap() {
            if op["entity"].as_str().is_some_and(|e| e.starts_with("ripple_core")) && op["model"].is_string() {
                shown.entry(st["tick"].as_i64().unwrap()).or_default().insert(op["model"].as_str().unwrap().into());
            }
        }
    }
    for (k, t) in (10..=35).step_by(5).enumerate() {
        assert!(shown.get(&t).is_some_and(|s| s.contains(&format!("crystal_ripple:ripple/f{k}"))), "tick {t}: {shown:?}");
    }
    assert!(fxp["entities"].as_array().unwrap().iter().all(|e| e["brightness"].is_u64()));

    // 确定性：同一草稿重复构建逐字节一致
    let out2 = tmp("cr-bundle-2");
    bundle::build(&[fx_path(&v)], &BuildOptions { out: out2.clone(), description: None, vanilla: None }).unwrap();
    for f in ["manifest.json", "resourcepack.zip"] {
        assert_eq!(std::fs::read(out.join(f)).unwrap(), std::fs::read(out2.join(f)).unwrap(), "{f}");
    }
}

#[test]
fn baked_layers_block_on_specific_losses_and_allow_explicit_omission() {
    let scene = studio().join("examples/layers/ensemble.json");
    let draft = tmp("ensemble-blocked");
    let (code, v) = from_scene(&scene, &draft, &APPROX_ACCEPTS);
    assert_eq!(code, 1);
    let b = blocked(&v);
    // model 层可以导出（见 tests/model_layers.rs）：不再整层阻断，而是阻断未确认的 model.* 近似项
    for f in ["choreography.cue", "choreography.part_particles", "spatial_fx.decal", "spatial_fx.ribbon", "post_effects", "model.cues", "model.opacity"] {
        assert!(b.contains(f), "{b:?}");
    }
    assert!(!b.contains("layer.model"), "{b:?}");
    let by_id: BTreeMap<&str, &Value> = v["layers"].as_array().unwrap().iter().map(|l| (l["id"].as_str().unwrap(), l)).collect();
    assert_eq!(by_id["rite"]["decision"], "blocked");
    assert_eq!(by_id["rite"]["scenePointer"], "/x-layers/0");
    assert_eq!(by_id["ripple-core"]["decision"], "approximated");
    // 写出的草稿本身也过不了 check / build
    let fx = fx_path(&v);
    let (code, c) = cli(&["check", fx.to_str().unwrap()]);
    assert_eq!(code, 1, "{c}");
    let pointers: BTreeSet<(String, String)> = error_codes(&c["results"][0]);
    assert!(pointers.contains(&("capability_blocked".into(), "/layers/0/timeline".into())), "{pointers:?}");
    // model 层（/layers/1）的阻断落在其字段上（model / director / timeScale），而不是整层
    assert!(pointers.iter().any(|(c, p)| c == "capability_blocked" && p.starts_with("/layers/1/")), "{pointers:?}");
    assert!(bundle::build(&[fx.clone()], &BuildOptions { out: tmp("ensemble-blocked-bundle"), description: None, vanilla: None }).is_err());
    // 删掉草稿里已有的 degrade（近似项确认）后仍被阻断：阻断不依赖某条 degrade 是否存在
    let mut src: Value = serde_json::from_slice(&std::fs::read(&fx).unwrap()).unwrap();
    src.as_object_mut().unwrap().remove("degrade");
    std::fs::write(&fx, serde_json::to_vec(&src).unwrap()).unwrap();
    assert!(bundle::check(&fx).is_err());

    // 明示降级：layer.<kind>:omit 带原因 → 通过，原因保留到报告
    let mut acc = APPROX_ACCEPTS.to_vec();
    acc.extend([
        "layer.choreography:omit:编舞角色交给服务端 NPC 插件",
        "layer.model:omit:模型轨道不在本次交付",
        "layer.spatial_fx:omit:空间特效需客户端 mod",
        "camera.control:omit:镜头由玩家控制",
        "scene.blocks:omit:不放置方块",
        "particle.lifetime:approximate:用原版粒子默认寿命",
        "particle.alpha_fade:omit:原版粒子不渐隐",
        "particle.motion:approximate:用原版粒子运动",
    ]);
    let draft2 = tmp("ensemble-omit");
    let (code, v) = from_scene(&scene, &draft2, &acc);
    if code != 0 {
        // 发射器可能带有更多需要确认的特性：把剩余非分层阻断项列出来，便于定位
        panic!("{}", serde_json::to_string_pretty(&v["errors"]).unwrap());
    }
    let by_id: BTreeMap<&str, &Value> = v["layers"].as_array().unwrap().iter().map(|l| (l["id"].as_str().unwrap(), l)).collect();
    assert_eq!(by_id["sigils"]["decision"], "omitted");
    assert_eq!(by_id["sigils"]["reason"], "空间特效需客户端 mod");
    assert_eq!(by_id["ward"]["reason"], "模型轨道不在本次交付");
    assert_eq!(by_id["ripple-ring"]["decision"], "approximated");
}

#[test]
fn unknown_kind_and_bad_layers_are_machine_readable() {
    // 未知类型：阻断为 layer.hologram，不是静默跳过
    let (code, v) = from_scene(&fixture("hologram.json"), &tmp("holo"), &[]);
    assert_eq!(code, 1);
    assert!(blocked(&v).contains("layer.hologram"), "{v}");
    assert_eq!(v["layers"][0]["decision"], "blocked");
    // 全部省略后没有可导出的内容 → nothing_to_export（区别于空场景）
    let (code, v) = from_scene(&fixture("hologram.json"), &tmp("holo-omit"), &["layer.hologram:omit:未来再做"]);
    assert_eq!(code, 1);
    assert!(error_codes(&v).iter().any(|(c, _)| c == "nothing_to_export"), "{v}");

    let dir = tmp("bad-scenes");
    std::fs::create_dir_all(&dir).unwrap();
    let base: Value = serde_json::from_slice(&std::fs::read(fixture("hologram.json")).unwrap()).unwrap();
    let write = |name: &str, f: &dyn Fn(&mut Value)| {
        let mut s = base.clone();
        f(&mut s);
        let p = dir.join(name);
        std::fs::write(&p, serde_json::to_vec_pretty(&s).unwrap()).unwrap();
        p
    };
    // 空场景
    let p = write("empty.json", &|s| {
        s.as_object_mut().unwrap().remove("x-layers");
    });
    let (code, v) = from_scene(&p, &dir.join("empty-out"), &[]);
    assert_eq!((code, v["stage"].as_str()), (1, Some("layers")));
    assert!(error_codes(&v).iter().any(|(c, _)| c == "scene_empty"), "{v}");
    assert_eq!(v["written"], json!([]));
    assert!(!dir.join("empty-out").exists());
    // 资源缺失：在读取阶段拒绝，不写任何文件
    let p = write("missing.json", &|s| {
        s["x-layers"] = json!([{ "id": "a", "kind": "item-fx", "pack": "no_such_pack", "timeline": "no.timeline.json" }]);
    });
    let (code, v) = from_scene(&p, &dir.join("missing-out"), &[]);
    assert_eq!(code, 1);
    assert!(error_codes(&v).iter().any(|(c, p)| c == "layer_resource_missing" && p.starts_with("/x-layers/0")), "{v}");
    assert!(!dir.join("missing-out").exists());
    // 缺 kind / 重复 id / 未知字段
    let p = write("shape.json", &|s| {
        s["x-layers"] = json!([
            { "id": "a" },
            { "id": "b", "kind": "hologram" },
            { "id": "b", "kind": "hologram" },
            { "id": "c", "kind": "item-fx", "pack": "p", "timeline": "t.json", "wobble": 1 }
        ]);
    });
    let (code, v) = from_scene(&p, &dir.join("shape-out"), &[]);
    assert_eq!(code, 1);
    let codes: BTreeSet<String> = error_codes(&v).into_iter().map(|(c, _)| c).collect();
    for c in ["layer_missing_field", "layer_duplicate_id", "layer_unknown_field"] {
        assert!(codes.contains(c), "{codes:?}");
    }
    // 非 x-layers 的 x- 扩展：阻断，需显式确认
    let p = write("ext.json", &|s| {
        s["x-layers"] = json!([]);
        s["displays"] = json!([{ "id": "d", "color": [1, 1, 1], "size": [1, 1, 1], "keyframes": [{ "tick": 0, "translation": [0, 0, 0], "rotation": [0, 0, 0], "scale": [1, 1, 1] }] }]);
        s["x-vendor"] = json!({ "glow": true });
    });
    let (code, v) = from_scene(&p, &dir.join("ext-out"), &[]);
    assert_eq!(code, 1);
    assert!(blocked(&v).contains("scene.extension"), "{v}");
    assert_eq!(v["sceneExtensions"]["ignored"][0]["pointer"], "/x-vendor");
    let (code, v) = from_scene(&p, &dir.join("ext-ok"), &["scene.extension:omit:厂商私有字段不影响观感"]);
    assert_eq!(code, 0, "{v}");

    // capabilities 机器可读：声明支持的层、调用格式与错误码
    let (code, caps) = cli(&["capabilities"]);
    assert_eq!(code, 0);
    assert!(caps["layers"]["call"].as_str().unwrap().contains("--layer-base"));
    let codes = caps["errorCodes"].as_object().unwrap();
    for c in ["scene_empty", "nothing_to_export", "layer_resource_missing", "layer_unknown_field", "capability_blocked", "resource_conflict"] {
        assert!(codes[c]["stage"].is_string(), "{c}");
    }
    let feats: BTreeMap<&str, &str> = caps["features"].as_array().unwrap().iter().map(|f| (f["feature"].as_str().unwrap(), f["level"].as_str().unwrap())).collect();
    assert_eq!(feats["layer.item_fx"], "baked");
    for feature in ["layer.spatial_fx", "layer.choreography"] {
        assert_eq!(feats[feature], "baked");
        let layer = caps["layers"]["kinds"].as_array().unwrap().iter().find(|v|v["feature"]==feature).unwrap();
        assert_eq!(layer["level"], feats[feature]);
        assert_eq!(layer["exported"], true);
    }
}

#[test]
fn legacy_api_cannot_vouch_for_extensions() {
    use studio_delivery::scene_import::import_scene;
    // 旧接口只拿到类型化场景（x-layers 已被 core 丢弃），不能保证扩展被处理 → 草稿必须阻断
    let scene = studio_core::load_scene_file(fixture("dual.json")).unwrap().scene;
    let r = import_scene(&scene, &tmp("legacy"), "qa", &[]).unwrap();
    let (_, report) = bundle::check(&r.fx_path).err().expect("旧接口导出必须阻断");
    let report = report.unwrap();
    assert!(report.features.iter().any(|f| f.feature == "scene.extensions_unchecked" && f.decision == "blocked"));
}

#[test]
fn conflicting_resource_paths_are_rejected() {
    // 两个特效引用同一路径但内容不同的物品模型 → resource_conflict
    let pack_src = studio().join("examples/item-fx/crystal_ripple_pack");
    let work = tmp("conflict");
    let pack2 = work.join("pack2");
    for e in walk(&pack_src) {
        let rel = e.strip_prefix(&pack_src).unwrap();
        let dst = pack2.join(rel);
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        let mut data = std::fs::read(&e).unwrap();
        if rel.ends_with("models/item/crystal_ripple/f0.json") {
            let mut m: Value = serde_json::from_slice(&data).unwrap();
            m["qa_marker"] = json!(1);
            data = serde_json::to_vec_pretty(&m).unwrap();
        }
        std::fs::write(&dst, data).unwrap();
    }
    std::fs::copy(studio().join("examples/item-fx/crystal_ripple.timeline.json"), work.join("t.timeline.json")).unwrap();
    let scene = |id: &str, pack: &str| {
        json!({
            "version": 1, "id": id, "seed": 1, "durationTicks": 20,
            "camera": { "eye": [3, 4, 8], "target": [0, 1, 0], "fov": 60 },
            "environment": { "sky": [0.1, 0.1, 0.2], "ground": [0.2, 0.2, 0.2], "groundY": 0 },
            "blocks": [], "displays": [], "emitters": [],
            "x-layers": [{ "id": "r", "kind": "item-fx", "pack": pack, "timeline": "t.timeline.json" }]
        })
    };
    let rel_orig = pathdiff(&pack_src, &work);
    std::fs::write(work.join("a.json"), serde_json::to_vec(&scene("qa-a", &rel_orig)).unwrap()).unwrap();
    std::fs::write(work.join("b.json"), serde_json::to_vec(&scene("qa-b", "pack2")).unwrap()).unwrap();
    let (ca, va) = from_scene(&work.join("a.json"), &work.join("da"), &APPROX_ACCEPTS);
    let (cb, vb) = from_scene(&work.join("b.json"), &work.join("db"), &APPROX_ACCEPTS);
    assert_eq!((ca, cb), (0, 0), "{va}\n{vb}");
    let (iss, _) = bundle::build(&[fx_path(&va), fx_path(&vb)], &BuildOptions { out: work.join("out"), description: None, vanilla: None }).err().expect("同路径不同内容必须拒绝");
    assert!(iss.errors.iter().any(|e| e.code == "resource_conflict"), "{:?}", iss.errors);
}

#[test]
fn instant_update_after_spawn_stays_exact() {
    // 生成后下一 tick 瞬时改变换（不是连续运动）：不应被中点生成姿态变成近似
    let work = tmp("instant");
    std::fs::create_dir_all(&work).unwrap();
    let tf = |t: [f64; 3], s: f64| json!({ "translation": t, "left_rotation": [0, 0, 0, 1], "scale": [s, s, s], "right_rotation": [0, 0, 0, 1] });
    let timeline = json!({
        "version": 1,
        "entities": [{
            "id": "hop", "spawnTick": 0, "lifetime": 6, "itemModel": "crystal_ripple:ripple/f1",
            "brightness": { "block": 15, "sky": 15 }, "transformation": tf([0.0, 0.0, 0.0], 1.0),
            "updates": [
                { "tick": 1, "transformation": tf([0.0, 1.0, 0.0], 0.5), "interpolationDuration": 0 },
                { "tick": 3, "transformation": tf([1.0, 1.0, 0.0], 0.5), "interpolationDuration": 2 }
            ]
        }]
    });
    std::fs::write(work.join("hop.timeline.json"), serde_json::to_vec(&timeline).unwrap()).unwrap();
    let pack = pathdiff(&studio().join("examples/item-fx/crystal_ripple_pack"), &work);
    let scene = json!({
        "version": 1, "id": "qa-instant", "seed": 1, "durationTicks": 10,
        "camera": { "eye": [3, 4, 8], "target": [0, 1, 0], "fov": 60 },
        "environment": { "sky": [0.1, 0.1, 0.2], "ground": [0.2, 0.2, 0.2], "groundY": 0 },
        "blocks": [], "displays": [], "emitters": [],
        "x-layers": [{ "id": "hop", "kind": "item-fx", "pack": pack, "timeline": "hop.timeline.json", "startTick": 2 }]
    });
    std::fs::write(work.join("scene.json"), serde_json::to_vec(&scene).unwrap()).unwrap();
    let (code, v) = from_scene(&work.join("scene.json"), &work.join("draft"), &APPROX_ACCEPTS[..2]);
    assert_eq!(code, 0, "{}", serde_json::to_string_pretty(&v["errors"]).unwrap());
    let l = &v["layers"][0];
    let feats: BTreeSet<&str> = l["features"].as_array().unwrap().iter().map(|f| f["feature"].as_str().unwrap()).collect();
    assert!(!feats.contains("item_fx.spawn_lag"), "{feats:?}");
    assert!(l["stats"]["maxError"]["unitCubePoint"].as_f64().unwrap() < 1e-3, "{}", l["stats"]["maxError"]);
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(d).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// `to` 相对 `from` 目录的路径（两者都是绝对路径）。
fn pathdiff(to: &Path, from: &Path) -> String {
    let to = to.canonicalize().unwrap();
    let from = from.canonicalize().unwrap();
    let a: Vec<_> = to.components().collect();
    let b: Vec<_> = from.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = vec!["..".into(); b.len() - common];
    parts.extend(a[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

// ---------- 交付包重放 ↔ 源 item-fx 独立对照 ----------
// 交付端重放依赖 fidelity（preview 特性）：`cargo test --features preview --test export_layers`。
#[cfg(feature = "preview")]
mod replay {
    use super::*;
    use studio_delivery::fidelity::{self, AnchorOpts};
    use studio_item_fx as fx;

    type M4 = [[f64; 4]; 4];

    fn m4(m: &fx::Mat4) -> M4 {
        // Mat4 为列主序：cols[c][r]
        let mut o = [[0.0; 4]; 4];
        for (c, col) in m.cols.iter().enumerate() {
            for (r, v) in col.iter().enumerate() {
                o[r][c] = *v as f64;
            }
        }
        o
    }
    fn mul(a: &M4, b: &M4) -> M4 {
        let mut o = [[0.0; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                o[r][c] = (0..4).map(|k| a[r][k] * b[k][c]).sum();
            }
        }
        o
    }
    fn apply(m: &M4, p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
    }
    /// 模型单位立方体 8 个角点的最大位移（方块）。
    fn corner_err(a: &M4, b: &M4) -> f64 {
        let mut e: f64 = 0.0;
        for i in 0..8 {
            let p = [(i & 1) as f64, ((i >> 1) & 1) as f64, ((i >> 2) & 1) as f64];
            let (x, y) = (apply(a, p), apply(b, p));
            e = e.max(((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt());
        }
        e
    }

    struct SrcLayer {
        id: String,
        start: f64,
        end: Option<f64>,
        scale_t: f64,
        looped: Option<f64>,
        l: M4,
        lib: fx::AssetLibrary,
        tl: fx::Timeline,
    }

    #[derive(Clone)]
    struct Drawn {
        layer: String,
        entity: String,
        item: String,
        model: String,
        m: M4,
        light: (u8, u8),
    }

    fn num(v: &Value, k: &str) -> Option<f64> {
        v.get(k).and_then(Value::as_f64)
    }

    fn source_layers(scene: &Path) -> Vec<SrcLayer> {
        let s: Value = serde_json::from_slice(&std::fs::read(scene).unwrap()).unwrap();
        let dir = scene.parent().unwrap();
        let mut out = Vec::new();
        for l in s["x-layers"].as_array().into_iter().flatten() {
            if l["kind"] != "item-fx" || l["enabled"] == json!(false) {
                continue;
            }
            let mut lib = fx::AssetLibrary::open(dir.join(l["pack"].as_str().unwrap())).unwrap();
            let spec = fx::Timeline::load_spec(dir.join(l["timeline"].as_str().unwrap())).unwrap();
            let mut tl = fx::Timeline::compile(&spec, &mut lib).unwrap();
            if let Some(d) = num(l, "daylight") {
                tl.daylight = d as f32;
            }
            let off = l["offset"].as_array().map(|a| [0, 1, 2].map(|i| a[i].as_f64().unwrap())).unwrap_or([0.0; 3]);
            let (sn, cs) = num(l, "yawDeg").unwrap_or(0.0).to_radians().sin_cos();
            let k = num(l, "scale").unwrap_or(1.0);
            let lm = [[cs * k, 0.0, sn * k, off[0]], [0.0, k, 0.0, off[1]], [-sn * k, 0.0, cs * k, off[2]], [0.0, 0.0, 0.0, 1.0]];
            out.push(SrcLayer {
                id: l["id"].as_str().unwrap().into(),
                start: num(l, "startTick").unwrap_or(0.0),
                end: num(l, "endTick"),
                scale_t: num(l, "timeScale").unwrap_or(1.0),
                looped: num(l, "loopTicks"),
                l: lm,
                lib,
                tl,
            });
        }
        out
    }

    fn source_at(layers: &[SrcLayer], t: f64) -> Vec<Drawn> {
        let mut out = Vec::new();
        for sl in layers {
            if t < sl.start || sl.end.is_some_and(|e| t >= e) {
                continue;
            }
            let mut local = (t - sl.start) * sl.scale_t;
            if let Some(lp) = sl.looped {
                local = local.rem_euclid(lp);
            }
            let f = sl.tl.sample(&sl.lib, fx::TickTime::from_ticks(local));
            for e in &f.entities {
                for lf in &e.layers {
                    out.push(Drawn {
                        layer: sl.id.clone(),
                        entity: e.id.clone(),
                        item: e.item_model.clone(),
                        model: lf.model_id.to_string(),
                        m: mul(&sl.l, &m4(&lf.model_to_world)),
                        light: (e.block_light, e.sky_light),
                    });
                }
            }
        }
        out
    }

    struct Delivered {
        lib: fx::AssetLibrary,
        tl: fx::Timeline,
        duration: u32,
    }

    fn delivered(bundle_dir: &Path, work: &Path) -> Delivered {
        let ob = fidelity::open_bundle(bundle_dir, work).unwrap_or_else(|(iss, _)| panic!("{:?}", iss.errors));
        let overlay = fidelity::vanilla_overlay(&ob.pack_dir, &ob.verify_summary, None).unwrap();
        let layers = fidelity::layers_from_playback(&ob.effects[0].fxp, AnchorOpts::default());
        let spec: fx::TimelineSpec = serde_json::from_value(layers.timeline).unwrap();
        let mut lib = fx::AssetLibrary::open_with_fallback(&ob.pack_dir, overlay).unwrap();
        let tl = fx::Timeline::compile(&spec, &mut lib).unwrap();
        Delivered { lib, tl, duration: layers.duration }
    }

    fn delivered_at(d: &Delivered, t: f64) -> Vec<Drawn> {
        let f = d.tl.sample(&d.lib, fx::TickTime::from_ticks(t));
        let mut out = Vec::new();
        for e in &f.entities {
            assert_eq!(e.item_display, fx::DisplayContext::None);
            for lf in &e.layers {
                out.push(Drawn { layer: String::new(), entity: e.id.clone(), item: e.item_model.clone(), model: lf.model_id.to_string(), m: m4(&lf.model_to_world), light: (e.block_light, e.sky_light) });
            }
        }
        out
    }

    fn mat_json(m: &M4) -> Value {
        json!(m.iter().map(|r| r.iter().map(|v| (v * 1e5).round() / 1e5).collect::<Vec<_>>()).collect::<Vec<_>>())
    }

    /// 逐采样点配对（同物品模型 + 同图层模型，按角点误差贪心最近），返回报告。
    fn compare(name: &str, scene: &Path, bundle_dir: &Path, key_ticks: &[f64]) -> Value {
        let src = source_layers(scene);
        let src_items: BTreeSet<String> = {
            let mut s = BTreeSet::new();
            for sl in &src {
                for t in 0..20_000 {
                    let local = t as f64 * 0.25;
                    if local > sl.tl.duration_ticks() as f64 + 1.0 {
                        break;
                    }
                    for e in sl.tl.sample(&sl.lib, fx::TickTime::from_ticks(local)).entities {
                        s.insert(e.item_model);
                    }
                }
            }
            s
        };
        let del = delivered(bundle_dir, &tmp(&format!("{name}-replay")));
        let mut worst = json!(null);
        let mut max_err: f64 = 0.0;
        let (mut samples, mut pairs, mut unmatched, mut other) = (0usize, 0usize, 0usize, 0usize);
        // 逐通道（方块光、天空光）源 vs 交付的最大差
        let mut light_gap = (0u8, 0u8);
        let mut models: BTreeMap<String, Value> = BTreeMap::new();
        let mut examples = Vec::new();
        let mut hist = [0usize; 5];
        for q in 0..(del.duration as usize * 4) {
            let t = q as f64 * 0.25;
            samples += 1;
            let s = source_at(&src, t);
            let (d, o): (Vec<Drawn>, Vec<Drawn>) = delivered_at(&del, t).into_iter().partition(|x| src_items.contains(&x.item));
            other += o.len();
            let mut groups: BTreeMap<(String, String), (Vec<Drawn>, Vec<Drawn>)> = BTreeMap::new();
            for x in s {
                groups.entry((x.item.clone(), x.model.clone())).or_default().0.push(x);
            }
            for x in d {
                groups.entry((x.item.clone(), x.model.clone())).or_default().1.push(x);
            }
            let key = key_ticks.contains(&t);
            let mut shown = BTreeSet::new();
            for ((item, _), (a, b)) in groups {
                let mut cand: Vec<(f64, usize, usize)> = Vec::new();
                for (i, x) in a.iter().enumerate() {
                    for (j, y) in b.iter().enumerate() {
                        cand.push((corner_err(&x.m, &y.m), i, j));
                    }
                }
                cand.sort_by(|p, q| p.0.total_cmp(&q.0));
                let (mut ua, mut ub) = (vec![false; a.len()], vec![false; b.len()]);
                for (e, i, j) in cand {
                    if ua[i] || ub[j] {
                        continue;
                    }
                    ua[i] = true;
                    ub[j] = true;
                    pairs += 1;
                    hist[match e {
                        e if e < 1e-4 => 0,
                        e if e < 1e-3 => 1,
                        e if e < 1e-2 => 2,
                        e if e < 5e-2 => 3,
                        _ => 4,
                    }] += 1;
                    light_gap.0 = light_gap.0.max(a[i].light.0.abs_diff(b[j].light.0));
                    light_gap.1 = light_gap.1.max(a[i].light.1.abs_diff(b[j].light.1));
                    if e > max_err {
                        max_err = e;
                        worst = json!({ "tick": t, "layer": a[i].layer, "sourceEntity": a[i].entity, "deliveredEntity": b[j].entity, "item": item, "cornerError": e,
                                        "source": mat_json(&a[i].m), "delivered": mat_json(&b[j].m) });
                    }
                    if key && examples.len() < 64 {
                        examples.push(json!({ "tick": t, "layer": a[i].layer, "sourceEntity": a[i].entity, "deliveredEntity": b[j].entity, "item": item,
                                              "cornerError": (e * 1e6).round() / 1e6, "sourceLight": [a[i].light.0, a[i].light.1], "deliveredLight": [b[j].light.0, b[j].light.1],
                                              "source": mat_json(&a[i].m), "delivered": mat_json(&b[j].m) }));
                    }
                }
                unmatched += ua.iter().filter(|x| !**x).count() + ub.iter().filter(|x| !**x).count();
                if key {
                    shown.insert(item);
                }
            }
            if key {
                models.insert(format!("{t}"), json!(shown));
            }
        }
        json!({
            "name": name,
            "scene": scene,
            "bundle": bundle_dir,
            "method": "源：场景 x-layers → item-fx 采样 × T(offset)·Ry(yawDeg)·S(scale)；交付：manifest/FXP/资源包 → layers_from_playback（itemDisplay none）→ item-fx；每 0.25 tick 采样，同物品+同图层模型按单位立方体角点误差贪心配对",
            "samples": samples,
            "pairs": pairs,
            "unmatched": unmatched,
            "otherDeliveredDraws": other,
            "maxCornerError": max_err,
            "cornerErrorHistogram": { "<1e-4": hist[0], "<1e-3": hist[1], "<1e-2": hist[2], "<5e-2": hist[3], ">=5e-2": hist[4] },
            "maxLightLevelGap": { "block": light_gap.0, "sky": light_gap.1, "note": "交付端为 (b, b)，b = max(block, sky)；差值即 item_fx.brightness_pair 的实际影响" },
            "worst": worst,
            "keyTickModels": models,
            "keyTickPairs": examples,
        })
    }

    fn qa_write(name: &str, report: &Value) {
        if let Ok(dir) = std::env::var("EXPORT_LAYERS_QA_DIR") {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{name}.compare.json")), serde_json::to_vec_pretty(report).unwrap()).unwrap();
        }
    }

    /// from-scene 输出里各层自报的最大单位立方体角点误差（+ 采样容差）。
    fn self_reported(v: &Value) -> f64 {
        v["layers"].as_array().unwrap().iter().filter_map(|l| l["stats"]["maxError"]["unitCubePoint"].as_f64()).fold(0.0, f64::max) + 1e-3
    }

    fn check_report(r: &Value, bound: f64) {
        assert_eq!(r["unmatched"], 0, "{}", serde_json::to_string_pretty(r).unwrap());
        assert!(r["pairs"].as_u64().unwrap() > 0);
        assert!(r["maxCornerError"].as_f64().unwrap() <= bound, "{}", serde_json::to_string_pretty(&r["worst"]).unwrap());
    }

    #[test]
    fn delivered_bundle_replays_source_item_fx_layers() {
        let mut acc = APPROX_ACCEPTS.to_vec();
        acc.extend(["camera.control:omit:镜头由玩家控制", "scene.blocks:omit:不放置方块"]);
        let (v, cr) = export(&studio().join("examples/layers/crystal-ripple.json"), "cmp-cr", &acc);
        let r = compare("crystal-ripple", &studio().join("examples/layers/crystal-ripple.json"), &cr, &[10.0, 15.0, 20.0, 25.0, 30.0, 35.0]);
        qa_write("crystal-ripple", &r);
        // 6 帧模型依次出现
        for (k, t) in ["10", "15", "20", "25", "30", "35"].iter().enumerate() {
            assert!(r["keyTickModels"][t].as_array().unwrap().contains(&json!(format!("crystal_ripple:ripple/f{k}"))), "{}", r["keyTickModels"]);
        }
        // 误差集中在重新生成实例的前 2 tick（item_fx.spawn_lag），独立测量不得超过导出器自报
        check_report(&r, self_reported(&v));
        assert!(r["maxCornerError"].as_f64().unwrap() < 0.08);

        let (v, dual) = export(&fixture("dual.json"), "cmp-dual", &APPROX_ACCEPTS);
        let r = compare("dual-fixture", &fixture("dual.json"), &dual, &[4.0, 6.0, 8.0, 10.0, 12.0, 20.0, 38.0, 40.0]);
        qa_write("dual-fixture", &r);
        assert!(r["otherDeliveredDraws"].as_u64().unwrap() > 0, "普通 display 仍在");
        check_report(&r, self_reported(&v));

        if let Ok(pairs) = std::env::var("EXPORT_LAYERS_QA_PAIRS") {
            for p in pairs.split(';').filter(|s| !s.is_empty()) {
                let f: Vec<&str> = p.split('|').collect();
                let keys: Vec<f64> = f.get(3).map(|s| s.split(',').map(|x| x.parse().unwrap()).collect()).unwrap_or_default();
                let r = compare(f[0], Path::new(f[1]), Path::new(f[2]), &keys);
                qa_write(f[0], &r);
                check_report(&r, 0.12);
            }
        }
    }
}

#[test]
fn ensemble_budget_fallback_reaches_the_real_pack_and_fxps() {
    let scene = studio().join("examples/layers/ensemble.json");
    let mut accepts = APPROX_ACCEPTS.to_vec();
    accepts.extend([
        "model.additive:approximate:use full brightness",
        "model.color:approximate:quantize tint",
        "model.fullbright:approximate:use display lighting",
        "model.mesh_faces:approximate:rasterize polygons",
        "model.opacity:approximate:quantize opacity",
        "model.spawn_lag:approximate:allow display delay",
        "model.uv_scroll:approximate:sample scroll by pixel",
        "model.sound_alias:approximate:play an amethyst chime",
        "model.cues:omit:unmapped particle cues",
        "camera.control:omit:leave camera to viewer",
        "post_effects:omit:do not alter the screen",
        "scene.blocks:omit:use the existing terrain",
        "particle.alpha_fade:omit:use native alpha",
        "particle.lifetime:approximate:use native lifetime",
        "particle.motion:approximate:use native physics",
        "timing.subtick:approximate:sample at playback ticks",
        "choreography.cue:omit:unbound ritual cues",
        "choreography.material:approximate:allow quantized alpha",
        "choreography.sampling:approximate:use sampled poses",
        "choreography.viewer:approximate:share spectator pose",
        "choreography.part_particles:approximate:trace small parts with dust",
        "spatial_fx.decal:approximate:project ring to dust",
        "spatial_fx.ribbon:approximate:sample ribbon as dust",
    ]);
    let (v, out) = export(&scene, "ensemble-real", &accepts);
    let stats=&v["layers"][0]["stats"];
    assert!(stats["entities"].as_u64().unwrap()>0);
    assert!(!stats["particleParts"].as_array().unwrap().is_empty());
    for i in [4,5] {
        assert!(v["layers"][i]["stats"]["dustOps"].as_u64().unwrap()>0);
    }
    let pb:Value=serde_json::from_slice(&std::fs::read(out.join("effects/layers_ensemble.fxp.json")).unwrap()).unwrap();
    assert_eq!(pb["entities"].as_array().unwrap().len(),studio_delivery::playback::MAX_PLAYBACK_ENTITIES);
    let ops:Vec<_>=pb["timeline"].as_array().unwrap().iter().flat_map(|row|row["ops"].as_array().unwrap()).collect();
    assert!(ops.iter().any(|o|o["op"]=="spawn" && o["model"].as_str().unwrap().contains("/choreo/")));
    assert!(ops.iter().any(|o|o["op"]=="transform" && o["entity"].as_str().unwrap().starts_with("ch0_")));
    assert!(ops.iter().any(|o|o["op"]=="sound" && o["sound"]=="minecraft:block.amethyst_block.chime"));
    assert!(ops.iter().any(|o|o["op"]=="particle" && o["particle"]=="minecraft:dust"));
}

#[test]
fn malformed_layers_and_unexplained_losses_are_rejected() {
    use studio_delivery::scene_import::Accept;
    for a in ["particle.rate:approximate","particle.rate:approximate:<reason>","particle.rate:approximate:TODO"] {
        assert!(Accept::parse(a).is_err(),"{a}");
    }
    let dir=tmp("layer-invalid");
    std::fs::create_dir_all(&dir).unwrap();
    let path=dir.join("scene.json");
    let mut doc:Value=serde_json::from_slice(&std::fs::read(fixture("hologram.json")).unwrap()).unwrap();
    for (kind,key) in [("choreography","timeline"),("spatial-fx","scene")] {
        doc["x-layers"]=json!([{"kind":kind,key:"missing.json"}]);
        std::fs::write(&path,doc.to_string()).unwrap();
        let (code,v)=from_scene(&path,&dir.join("draft"),&[]);
        assert_eq!(code,1);
        assert!(error_codes(&v).contains(&("layer_resource_missing".into(),format!("/x-layers/0/{key}"))),"{v}");
    }
}
