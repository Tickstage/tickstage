//! 回环对照：bbmodel 经 studio-model 采样的三角形，必须与「编译出的资源包 → 原版物品模型解析
//! （studio-item-fx）→ ItemDisplay 链（含 Ry180 与 T(-0.5)）→ 烘焙矩阵」得到的三角形逐顶点一致
//! （位置、UV、法线朝向）。

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use studio_actor_pack::bundle;
use studio_actor_pack::compile::{self, ActionSpec, ClipMode, CompileOptions, Compiled};
use studio_actor_pack::pack;
use studio_actor_pack::samples::{self, Builder, Mat};
use studio_actor_pack::vanilla;
use studio_model::{Model, Playback, Severity};

fn opts(id: &str) -> CompileOptions {
    CompileOptions {
        id: id.into(),
        namespace: "studioactor".into(),
        forward_neg_z: false,
        scale: 1.0,
        max_parts: 24,
        actions: vec![],
        source_name: format!("{id}.bbmodel"),
        source_sha256: String::new(),
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("actor-pack-tests").join(name);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_pack(c: &[&Compiled], dir: &str) -> PathBuf {
    let d = tmp(dir);
    let mut files = BTreeMap::new();
    files.insert("pack.mcmeta".to_string(), pack::mcmeta("test"));
    for x in c {
        files.extend(x.files.clone());
    }
    // 内容哈希子目录：同名测试的旧文件不会混进来。
    let d = d.join(&pack::sha256_hex(&pack::zip(&files))[..12]);
    for (k, v) in &files {
        let p = d.join(k);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, v).unwrap();
    }
    d
}

type Vtx = ([f32; 3], [f32; 2], [f32; 3]);

fn model_vertices(c: &Compiled, pb: &Playback, tick: f64) -> Vec<Vtx> {
    let g = c.plan.model.frame(pb, tick, c.plan.root);
    let mut out = Vec::new();
    for b in &g.batches {
        for &i in &b.indices {
            let v = b.vertices[i as usize];
            out.push((v.position, v.uv, v.normal));
        }
    }
    out
}

fn vanilla_vertices(lib: &mut studio_item_fx::AssetLibrary, c: &Compiled, pb: &Playback, tick: f64) -> Vec<Vtx> {
    let mut out = Vec::new();
    for t in vanilla::triangles(lib, &c.plan, pb, tick) {
        for k in 0..3 {
            out.push((t.positions[k], t.uvs[k], t.normal));
        }
    }
    out
}

fn close(a: &Vtx, b: &Vtx) -> bool {
    (0..3).all(|k| (a.0[k] - b.0[k]).abs() < 2e-3) && (0..2).all(|k| (a.1[k] - b.1[k]).abs() < 2e-3) && (0..3).all(|k| (a.2[k] - b.2[k]).abs() < 2e-2)
}

/// 两侧顶点集合互相覆盖（三角剖分可以不同）。返回不匹配的样本。
fn compare(a: &[Vtx], b: &[Vtx]) -> Result<(), String> {
    if a.is_empty() || b.is_empty() {
        return Err(format!("空几何：{} vs {}", a.len(), b.len()));
    }
    for (name, x, y) in [("studio-model", a, b), ("vanilla", b, a)] {
        if let Some(miss) = x.iter().find(|p| !y.iter().any(|q| close(p, q))) {
            return Err(format!("{name} 顶点 {miss:?} 在另一侧找不到对应"));
        }
    }
    Ok(())
}

fn check_all_clips(c: &Compiled, dir: &str) {
    assert!(c.ok(), "{}: {:?}", c.id, c.diagnostics);
    let d = write_pack(&[c], dir);
    let mut lib = vanilla::open(&d).unwrap();
    let (missing, diags) = vanilla::validate(&mut lib, &c.plan);
    assert!(missing.is_empty() && diags.is_empty(), "{missing:?} {diags:?}");
    compare(&model_vertices(c, &Playback::default(), 0.0), &vanilla_vertices(&mut lib, c, &Playback::default(), 0.0)).unwrap();
    for clip in &c.plan.clips {
        let pb = c.plan.clip_playback(clip);
        for t in [0, clip.frames / 3, clip.frames / 2 + 1, clip.frames - 1] {
            let r = compare(&model_vertices(c, &pb, t as f64), &vanilla_vertices(&mut lib, c, &pb, t as f64));
            r.unwrap_or_else(|e| panic!("{} {} t={t}: {e}", c.id, clip.key));
        }
    }
}

#[test]
fn every_sample_roundtrips_through_vanilla_item_models() {
    for (name, v) in samples::all() {
        let id = name.trim_end_matches(".bbmodel");
        let c = compile::compile(&v.to_string(), &opts(id));
        let noisy: Vec<String> = c.diagnostics.iter().filter(|d| d.severity != "info").map(|d| d.to_string()).collect();
        assert!(noisy.is_empty(), "{id} 样例不应有 warning：{noisy:?}");
        check_all_clips(&c, id);
    }
}

#[test]
fn committed_samples_are_reproducible_and_director_loadable() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/actor-pack");
    for (name, v) in samples::all() {
        let on_disk = std::fs::read(dir.join(&name)).unwrap_or_else(|e| panic!("{name}: {e}（先运行 gen-samples）"));
        assert_eq!(on_disk, samples::to_bytes(&v), "{name} 与生成器输出不一致");
        // 导演/渲染上游用同一个 studio-model 读取：不允许任何 warning 以上的诊断。
        let m = Model::from_bbmodel_str(std::str::from_utf8(&on_disk).unwrap()).unwrap();
        let bad: Vec<_> = m.diagnostics_at_least(Severity::Warning).collect();
        assert!(bad.is_empty(), "{name}: {bad:?}");
        assert!(m.textures.iter().all(|t| t.rgba.is_some()), "{name} 贴图必须嵌入");
        for a in ["idle", "walk", "cast", "charge", "release", "recover", "stunned", "transition", "death"] {
            assert!(m.animation_index(a).is_some(), "{name} 缺少动画 {a}");
        }
    }
}

#[test]
fn manifest_builds_bundle_with_merge_and_hashes() {
    bundle_with_merge(support::prism_spec(), "bundle", 7);
}

/// 旧的五角色样例（examples/actor-pack/*.bbmodel）仍走同一条清单 → 打包 → 合并 → 服务端索引流程。
#[test]
fn legacy_five_actor_samples_build_bundle_with_merge() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/actor-pack").canonicalize().unwrap();
    let actor = |id: &str, model: &str| {
        serde_json::json!({"id": id, "bbmodel": dir.join(format!("{id}.bbmodel")), "match": {"models": [model]}})
    };
    let mut colossus = actor("prism_colossus", "studio:prism_colossus");
    colossus["forward"] = "+z".into();
    colossus["scale"] = 1.0.into();
    colossus["actions"] = serde_json::json!({"move": "walk", "cast": {"anim": "cast", "mode": "progress"}, "dead": "death"});
    let manifest = serde_json::json!({
        "format": "studio.actorpack",
        "version": 1,
        "namespace": "studioactor",
        "description": "studio actor pack: prism colossus + party",
        "limits": {"maxPartsPerActor": 24, "maxEntitiesPerSession": 240, "updateEveryTicks": 2},
        "actors": [
            colossus,
            actor("hero_guardian", "studio:block_hero_guardian"),
            actor("hero_healer", "studio:block_hero_healer"),
            actor("hero_starcaller", "studio:block_hero_starcaller"),
            actor("hero_binder", "studio:block_hero_binder"),
        ],
    });
    let file = tmp("legacy-spec").join("actor-pack.json");
    std::fs::write(&file, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    bundle_with_merge(file, "legacy-bundle", 5);
}

fn bundle_with_merge(manifest: PathBuf, dir: &str, actors: usize) {
    let out = tmp(dir);
    let o = bundle::BuildOptions {
        manifest,
        out: out.clone(),
        merge: Some(support::fx("resourcepack.zip")),
        preview: false,
    };
    let b = bundle::build(&o).unwrap_or_else(|e| panic!("{e:#}"));
    let r = &b.report;
    assert_eq!(r["ok"], true);
    assert_eq!(r["merge"]["ok"], true, "{:#}", r["merge"]);
    assert!(r["merge"]["conflicts"].as_array().unwrap().is_empty());
    let merged = std::fs::read(out.join("pack/merged.zip")).unwrap();
    let mf = pack::read_zip(&merged).unwrap();
    assert!(mf.keys().any(|k| k.starts_with("assets/studiofx/")) && mf.keys().any(|k| k.starts_with("assets/studioactor/")));
    assert_eq!(pack::format_range(&mf["pack.mcmeta"]).unwrap(), (75, 75));
    assert_eq!(r["merge"]["merged"]["hash"]["sha1"].as_str().unwrap(), studio_delivery::hash::hex(&studio_delivery::hash::sha1(&merged)));
    // 确定性：同输入同字节。
    let again = bundle::build(&o).unwrap();
    assert_eq!(again.report["pack"]["hash"], r["pack"]["hash"]);
    assert_eq!(again.report["merge"]["merged"]["hash"], r["merge"]["merged"]["hash"]);
    // 服务端索引指向的骨架都存在且 sha1 一致
    let idx: serde_json::Value = serde_json::from_slice(&std::fs::read(out.join("server/plugins/StudioCombat/actor-pack/actors.json")).unwrap()).unwrap();
    assert_eq!(idx["actors"].as_array().unwrap().len(), actors);
    for a in idx["actors"].as_array().unwrap() {
        let rig: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out.join("server/plugins/StudioCombat/actor-pack").join(a["rig"].as_str().unwrap())).unwrap()).unwrap();
        assert_eq!(rig["resourcePackSha1"], idx["resourcePack"]["sha1"]);
        assert_eq!(rig["format"], "studio.actor.rig");
    }
}

#[test]
fn merge_rejects_conflicts_and_incompatible_formats() {
    let mut base = BTreeMap::new();
    base.insert("pack.mcmeta".to_string(), pack::mcmeta("base"));
    base.insert("assets/studioactor/items/x.json".to_string(), b"{\"a\":1}".to_vec());
    base.insert("assets/other/items/y.json".to_string(), b"same".to_vec());
    let mut ours = BTreeMap::new();
    ours.insert("pack.mcmeta".to_string(), pack::mcmeta("ours"));
    ours.insert("assets/studioactor/items/x.json".to_string(), b"{\"a\":2}".to_vec());
    ours.insert("assets/other/items/y.json".to_string(), b"same".to_vec());
    let (m, r) = pack::merge(&base, &ours, "m");
    assert!(m.is_none());
    assert_eq!(r.conflicts, vec!["assets/studioactor/items/x.json".to_string()]);
    assert_eq!(r.identical, vec!["assets/other/items/y.json".to_string()]);

    ours.remove("assets/studioactor/items/x.json");
    base.insert("pack.mcmeta".to_string(), br#"{"pack":{"description":"old","pack_format":34}}"#.to_vec());
    let (m, r) = pack::merge(&base, &ours, "m");
    assert!(m.is_none() && r.problems.iter().any(|p| p.contains("不含 1.21.11")), "{:?}", r.problems);
}

/// 非单轴/非 22.5° 倍数的 cube 旋转、带静态旋转的子骨骼：拆成独立部件后仍逐顶点一致。
#[test]
fn free_rotations_split_into_parts_and_stay_exact() {
    let mut b = Builder::new("tilted");
    let crystal = Mat::Crystal([120, 80, 200], [220, 200, 255], [40, 20, 80]);
    let root = b.bone("root", None, [0.0, 0.0, 0.0]);
    let arm = b.bone_r("arm", Some(root), [4.0, 10.0, 0.0], [10.0, 0.0, 33.0]);
    let tip = b.bone_r("tip", Some(arm), [4.0, 4.0, 0.0], [0.0, 17.0, 0.0]);
    b.cube(root, "base", [-4.0, 0.0, -4.0], [4.0, 8.0, 4.0], crystal);
    let c = b.cube(root, "odd", [-2.0, 8.0, -2.0], [2.0, 14.0, 2.0], crystal);
    b.tilt(c, 0, 30.0);
    let c = b.cube(root, "legal", [3.0, 2.0, -1.0], [5.0, 6.0, 1.0], crystal);
    b.tilt(c, 1, -22.5);
    b.cube(arm, "upper", [3.0, 4.0, -1.0], [5.0, 12.0, 1.0], crystal);
    b.cube(tip, "lower", [3.0, 0.0, -1.0], [5.0, 4.0, 1.0], crystal);
    b.anim("idle", "loop", 1.0).rot(arm, &[(0.0, [0.0; 3]), (0.5, [20.0, 10.0, -15.0]), (1.0, [0.0; 3])]);
    let c = compile::compile(&b.finish().to_string(), &opts("tilted"));
    let names: Vec<&str> = c.plan.parts.iter().map(|p| p.name.as_str()).collect();
    assert!(c.diagnostics.iter().any(|d| d.code == "element_split_part"), "{:?}", c.diagnostics);
    // root（base+legal）、root_r（odd）、arm（upper + 静止子骨骼 tip 的旋转是 17° → 拆）
    assert!(names.contains(&"root") && names.contains(&"root_r") && names.contains(&"arm"), "{names:?}");
    check_all_clips(&c, "tilted");
}

#[test]
fn forward_and_scale_options_are_honoured() {
    let (_, v) = &samples::all()[1];
    let mut o = opts("hero_guardian");
    o.forward_neg_z = true;
    o.scale = 1.5;
    let c = compile::compile(&v.to_string(), &o);
    check_all_clips(&c, "scaled");
    // 前向翻转：剑尖（原 +Z）现在朝 -Z
    let g = c.plan.model.frame(&Playback::default(), 0.0, c.plan.root);
    let min_z = g.batches.iter().flat_map(|b| &b.vertices).map(|v| v.position[2]).fold(f32::MAX, f32::min);
    assert!(min_z < -1.3, "min_z={min_z}");
}

#[test]
fn unsupported_data_is_diagnosed_not_faked() {
    // mesh 元素 → error；材质通道 → warning；未知动画 → error；超出部件上限 → error
    let mesh = r#"{"meta":{"format_version":"4.10","model_format":"free"},"resolution":{"width":16,"height":16},
      "elements":[{"type":"mesh","uuid":"m1","name":"m","origin":[0,0,0],"vertices":{"a":[0,0,0],"b":[1,0,0],"c":[0,1,0]},
      "faces":{"f":{"vertices":["a","b","c"],"uv":{"a":[0,0],"b":[1,0],"c":[0,1]}}}}],"outliner":["m1"],"textures":[]}"#;
    let c = compile::compile(mesh, &opts("mesh"));
    assert!(!c.ok());
    assert!(c.diagnostics.iter().any(|d| d.code == "mesh_not_expressible" || d.code == "no_geometry"), "{:?}", c.diagnostics);
    assert!(c.rig.is_null(), "有 error 时不产出骨架");

    let (_, v) = &samples::all()[0];
    let mut o = opts("prism_colossus");
    o.max_parts = 6;
    o.actions = vec![ActionSpec { action: "cast".into(), anim: "nope".into(), mode: Some(ClipMode::Hold) }];
    let c = compile::compile(&v.to_string(), &o);
    let codes: Vec<&str> = c.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"too_many_parts") && codes.contains(&"unknown_animation"), "{codes:?}");

    let mut m: serde_json::Value = v.clone();
    let anim = &mut m["animations"][0]["animators"];
    let first = anim.as_object_mut().unwrap().values_mut().next().unwrap();
    first["keyframes"].as_array_mut().unwrap().push(serde_json::json!({
        "channel": "color", "time": 0, "interpolation": "linear", "data_points": [{"x": 2, "y": 1, "z": 1}], "uuid": "c0"
    }));
    let c = compile::compile(&m.to_string(), &opts("prism_colossus"));
    assert!(c.ok());
    assert!(c.diagnostics.iter().any(|d| d.code == "material_channel_dropped" && d.severity == "warning"));
}

#[test]
fn non_seamless_loops_are_flagged() {
    let mut b = Builder::new("spin");
    let crystal = Mat::Crystal([120, 80, 200], [220, 200, 255], [40, 20, 80]);
    let ring = b.bone("ring", None, [0.0, 8.0, 0.0]);
    b.cube(ring, "shard", [6.0, 6.0, -1.0], [8.0, 10.0, 1.0], crystal);
    b.anim("idle", "loop", 1.0).rot_lin(ring, &[(0.0, [0.0; 3]), (1.0, [0.0, 90.0, 0.0])]);
    b.anim("walk", "loop", 1.0).rot_lin(ring, &[(0.0, [0.0; 3]), (1.0, [0.0, 360.0, 0.0])]);
    let c = compile::compile(&b.finish().to_string(), &opts("spin"));
    let flagged: Vec<&str> = c.diagnostics.iter().filter(|d| d.code == "loop_not_seamless").map(|d| d.path.as_str()).collect();
    assert_eq!(flagged, vec!["animations.idle"], "{:?}", c.diagnostics);
}

#[test]
fn rotation_classifier_accepts_only_verified_subset() {
    use studio_model::Mat4;
    assert_eq!(compile::classify_rotation(&Mat4::IDENTITY), Some(None));
    assert_eq!(compile::classify_rotation(&Mat4::rotation_z(-22.5)), Some(Some((2, -22.5))));
    assert_eq!(compile::classify_rotation(&Mat4::rotation_y(45.0)), Some(Some((1, 45.0))));
    assert_eq!(compile::classify_rotation(&Mat4::rotation_x(30.0)), None);
    assert_eq!(compile::classify_rotation(&Mat4::rotation_x(90.0)), None);
    assert_eq!(compile::classify_rotation(&(Mat4::rotation_x(22.5) * Mat4::rotation_y(22.5))), None);
}
