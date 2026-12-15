//! 一次完整构建：清单 → 每个角色编译 → 资源包（可选合并）→ 服务端骨架/索引 → 参考对照 → 预览 → build.json。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use studio_model::{Layer, LoopMode, Playback};

use crate::compile::{self, row_major12, ClipMode, CompileOptions, Compiled, RigPlan};
use crate::manifest::{self, Manifest};
use crate::pack;
use crate::vanilla;

pub const SERVER_FORMAT: &str = "studio.actorpack.server";
pub const REFERENCE_FORMAT: &str = "studio.actor.reference";

pub struct BuildOptions {
    pub manifest: PathBuf,
    pub out: PathBuf,
    pub merge: Option<PathBuf>,
    pub preview: bool,
}

pub struct Built {
    pub manifest: Manifest,
    pub actors: Vec<Compiled>,
    pub pack_files: BTreeMap<String, Vec<u8>>,
    pub report: Value,
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}

fn pretty(v: &Value) -> Vec<u8> {
    studio_delivery::pack::pretty(v)
}

/// 只编译（不写盘）：供测试与 `inspect` 使用。
pub fn compile_manifest(manifest_path: &Path) -> Result<(Manifest, Vec<Compiled>), Vec<String>> {
    let text = fs::read_to_string(manifest_path).map_err(|e| vec![format!("{}: {e}", manifest_path.display())])?;
    let base = manifest_path.parent().unwrap_or(Path::new("."));
    let m = manifest::parse(&text, base)?;
    let mut out = Vec::new();
    for a in &m.actors {
        let src = fs::read(&a.bbmodel).map_err(|e| vec![format!("{}: {e}", a.bbmodel.display())])?;
        let opts = CompileOptions {
            id: a.id.clone(),
            namespace: m.namespace.clone(),
            forward_neg_z: a.forward_neg_z,
            scale: a.scale,
            max_parts: m.limits.max_parts_per_actor,
            actions: a.actions.clone(),
            source_name: a.bbmodel.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            source_sha256: pack::sha256_hex(&src),
        };
        out.push(compile::compile(&String::from_utf8_lossy(&src), &opts));
    }
    Ok((m, out))
}

pub fn pack_files(m: &Manifest, actors: &[Compiled]) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    files.insert("pack.mcmeta".to_string(), pack::mcmeta(&m.description));
    for a in actors {
        files.extend(a.files.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    files
}

/// 与 Paper 端 `RigActor` 相同语义的参考播放（直接用 studio-model 采样，不经烘焙表）。
pub fn reference_playback(plan: &RigPlan, clip_key: &str, local_tick: u32) -> Playback {
    let Some(c) = plan.clip(clip_key) else { return Playback::default() };
    match c.mode {
        ClipMode::Loop => Playback { layers: vec![Layer::new(c.anim, 0.0).mode(LoopMode::Loop)], ..Default::default() },
        ClipMode::Once if local_tick as usize >= c.frames => Playback::default(),
        _ => Playback { layers: vec![Layer::new(c.anim, 0.0).mode(LoopMode::Hold)], ..Default::default() },
    }
}

pub fn reference(plan: &RigPlan, id: &str) -> Value {
    let mats = |pb: &Playback, t: f64| -> Vec<Value> { plan.matrices(pb, t).iter().map(|m| json!(row_major12(m))).collect() };
    let mut cases = Vec::new();
    for (action, key) in &plan.actions {
        let c = plan.clip(key).expect("clip");
        let n = c.frames as u32;
        let mut ticks = vec![0, 1, n / 2, n.saturating_sub(1), n, n + 3, 2 * n + 1];
        ticks.dedup();
        for t in ticks {
            let pb = reference_playback(plan, key, t);
            // 循环用原始 tick 直接采样（studio-model 自己取模），越过边界时依赖片段首尾接缝（编译器检查 loop_not_seamless）。
            let tick = if c.mode == ClipMode::Loop { t as f64 } else { t.min(n - 1) as f64 };
            cases.push(json!({ "action": action, "clip": key, "localTick": t, "progress": -1, "matrices": mats(&pb, tick) }));
        }
        if c.mode == ClipMode::Progress {
            for p in [0.0f64, 0.37, 1.0] {
                let t = (p * (n - 1) as f64).round();
                let pb = reference_playback(plan, key, 0);
                cases.push(json!({ "action": action, "clip": key, "localTick": 5, "progress": p, "matrices": mats(&pb, t) }));
            }
        }
    }
    let idle = plan.actions.get("idle").cloned();
    // 未映射的动作回落到 idle（没有 idle 时回到静止姿态）。
    let fb_pb = idle.as_ref().map(|k| reference_playback(plan, k, 4)).unwrap_or_default();
    cases.push(json!({ "action": "__unmapped__", "clip": idle, "localTick": 4, "progress": -1, "matrices": mats(&fb_pb, 4.0) }));
    json!({
        "format": REFERENCE_FORMAT,
        "version": 1,
        "id": id,
        "note": "studio-model 直接采样的部件矩阵（3×4 行主序），Paper 端 RigActor 必须逐值一致（容差 1e-4）。",
        "rest": mats(&Playback::default(), 0.0),
        "cases": cases,
    })
}

/// 预览姿态：(标签, 动作, 本地 tick 或进度)。
const PREVIEW_POSES: [(&str, &str, f64); 7] =
    [("idle", "idle", 10.0), ("move", "move", 6.0), ("cast", "cast", 0.8), ("charge", "charge", 8.0), ("release", "release", 4.0), ("transition", "transition", 14.0), ("dead", "dead", 1e9)];

fn preview(lib: &mut studio_item_fx::AssetLibrary, plan: &RigPlan, rig: &Value) -> (u32, u32, Vec<u8>) {
    let (w, h) = (220u32, 280u32);
    let lo: Vec<f32> = rig["bounds"]["min"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
    let hi: Vec<f32> = rig["bounds"]["max"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap() as f32).collect();
    let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let extent = (0..3).map(|k| (hi[k] - lo[k]) / 2.0).fold(0.0f32, f32::max);
    let mut images = Vec::new();
    for (_, action, t) in PREVIEW_POSES {
        let Some(key) = plan.actions.get(action) else { continue };
        let c = plan.clip(key).unwrap();
        let local = if c.mode == ClipMode::Progress { (t * (c.frames - 1) as f64).round() } else { t.min((c.frames - 1) as f64) };
        let pb = plan.clip_playback(c);
        let f = vanilla::frame(lib, plan, &pb, local, [0.0; 3]);
        images.push(vanilla::render(lib, &f, center, extent, w, h));
    }
    vanilla::contact_sheet(&images, w, h, images.len() as u32)
}

/// 合影：第一个角色（Boss）在后方施法，其余角色在前排，各取不同动作。
fn lineup(lib: &mut studio_item_fx::AssetLibrary, actors: &[Compiled]) -> (u32, u32, Vec<u8>) {
    let poses = ["cast", "idle", "move", "charge", "release"];
    let mut entities = Vec::new();
    let n = actors.len().saturating_sub(1).max(1) as f32;
    for (i, a) in actors.iter().enumerate() {
        let at = if i == 0 { [0.0, 0.0, -2.5] } else { [((i - 1) as f32 - (n - 1.0) / 2.0) * 1.7, 0.0, 2.0] };
        let action = poses[i.min(poses.len() - 1)];
        let Some(c) = a.plan.actions.get(action).and_then(|k| a.plan.clip(k)) else { continue };
        let local = if c.mode == ClipMode::Progress { ((c.frames - 1) as f64 * 0.8).round() } else { (c.frames / 3) as f64 };
        entities.extend(vanilla::frame(lib, &a.plan, &a.plan.clip_playback(c), local, at).entities);
    }
    let frame = studio_item_fx::FrameData { time: studio_item_fx::TickTime::from_ticks(0.0), seconds: 0.0, entities };
    let cam = studio_item_fx::raster::PreviewCamera { eye: [5.5, 5.2, 9.5], target: [0.0, 1.4, 0.0], fov_y_deg: 45.0, width: 760, height: 480 };
    (760, 480, studio_item_fx::raster::render(&frame, lib, &cam))
}

pub fn build(o: &BuildOptions) -> Result<Built, Value> {
    let fail = |stage: &str, problems: Vec<String>| json!({ "ok": false, "stage": stage, "problems": problems });
    let (m, actors) = compile_manifest(&o.manifest).map_err(|e| fail("manifest", e))?;
    let mut actor_reports = Vec::new();
    let mut any_error = false;
    for a in &actors {
        any_error |= !a.ok();
        actor_reports.push(json!({
            "id": a.id,
            "ok": a.ok(),
            "parts": a.plan.parts.len(),
            "entities": a.plan.parts.len() + 1,
            "clips": a.plan.clips.iter().map(|c| json!({ "key": c.key, "frames": c.frames })).collect::<Vec<_>>(),
            "actions": a.plan.actions,
            "diagnostics": a.diagnostics.iter().map(|d| d.to_json()).collect::<Vec<_>>(),
        }));
    }
    if any_error {
        let r = json!({ "ok": false, "stage": "compile", "actors": actor_reports });
        let _ = write(&o.out.join("build.json"), &pretty(&r));
        return Err(r);
    }

    let files = pack_files(&m, &actors);
    let zip = pack::zip(&files);
    let zip_hash = pack::hashes(&zip);
    write(&o.out.join("pack/actor-pack.zip"), &zip).map_err(|e| fail("write", vec![e]))?;
    // 解包副本按内容哈希分目录，避免旧文件混入校验。
    let unpacked = o.out.join(format!("pack/unpacked-{}", &zip_hash["sha256"].as_str().unwrap()[..12]));
    for (k, v) in &files {
        write(&unpacked.join(k), v).map_err(|e| fail("write", vec![e]))?;
    }

    // 原版解析回读
    let mut lib = vanilla::open(&unpacked).map_err(|e| fail("vanilla", vec![e]))?;
    let mut vanilla_report = Vec::new();
    let mut vanilla_ok = true;
    for a in &actors {
        let (missing, diags) = vanilla::validate(&mut lib, &a.plan);
        vanilla_ok &= missing.is_empty() && diags.is_empty();
        vanilla_report.push(json!({ "id": a.id, "missingItems": missing, "diagnostics": diags }));
    }

    // 合并
    let mut merge_report = Value::Null;
    if let Some(base_path) = &o.merge {
        let base_bytes = fs::read(base_path).map_err(|e| fail("merge", vec![format!("{}: {e}", base_path.display())]))?;
        let base = pack::read_zip(&base_bytes).map_err(|e| fail("merge", vec![e]))?;
        let base_desc = base
            .get("pack.mcmeta")
            .and_then(|b| serde_json::from_slice::<Value>(b).ok())
            .and_then(|v| v["pack"]["description"].as_str().map(str::to_string))
            .unwrap_or_default();
        let desc = format!("{base_desc} + {}", m.description);
        let (merged, r) = pack::merge(&base, &files, &desc);
        let mut rep = r.to_json();
        rep["base"] = json!({ "path": base_path.display().to_string(), "hash": pack::hashes(&base_bytes) });
        match merged {
            Some(mf) => {
                let mz = pack::zip(&mf);
                write(&o.out.join("pack/merged.zip"), &mz).map_err(|e| fail("write", vec![e]))?;
                rep["merged"] = json!({ "path": "pack/merged.zip", "hash": pack::hashes(&mz) });
            }
            None => {
                let r = json!({ "ok": false, "stage": "merge", "merge": rep });
                let _ = write(&o.out.join("build.json"), &pretty(&r));
                return Err(r);
            }
        }
        merge_report = rep;
    }

    // 服务端骨架 + 索引 + 参考
    let server_dir = o.out.join("server/plugins/StudioCombat/actor-pack");
    let mut index_actors = Vec::new();
    for (a, e) in actors.iter().zip(&m.actors) {
        let rel = format!("rigs/{}.rig.json", a.id);
        let mut rig = a.rig.clone();
        rig["resourcePackSha1"] = zip_hash["sha1"].clone();
        write(&server_dir.join(&rel), &pretty(&rig)).map_err(|e| fail("write", vec![e]))?;
        write(&o.out.join(format!("reference/{}.reference.json", a.id)), &pretty(&reference(&a.plan, &a.id))).map_err(|e| fail("write", vec![e]))?;
        index_actors.push(json!({ "id": a.id, "rig": rel, "models": e.models, "roles": e.roles }));
    }
    let mut index = json!({
        "format": SERVER_FORMAT,
        "version": 1,
        "namespace": m.namespace,
        "resourcePack": zip_hash,
        "limits": {
            "maxEntitiesPerSession": m.limits.max_entities_per_session,
            "updateEveryTicks": m.limits.update_every_ticks,
        },
        "actors": index_actors,
    });
    if let Some(h) = merge_report.get("merged").map(|m| m["hash"].clone()) {
        index["mergedResourcePack"] = h;
    }
    write(&server_dir.join("actors.json"), &pretty(&index)).map_err(|e| fail("write", vec![e]))?;

    // 预览
    let mut previews = Vec::new();
    if o.preview {
        for a in &actors {
            let (w, h, rgba) = preview(&mut lib, &a.plan, &a.rig);
            let rel = format!("preview/{}.png", a.id);
            write(&o.out.join(&rel), &studio_delivery::png::encode_rgba(w, h, &rgba)).map_err(|e| fail("write", vec![e]))?;
            previews.push(json!({ "id": a.id, "path": rel, "poses": PREVIEW_POSES.iter().map(|p| p.0).collect::<Vec<_>>() }));
        }
    }

    if o.preview && !actors.is_empty() {
        let (w, h, rgba) = lineup(&mut lib, &actors);
        write(&o.out.join("preview/lineup.png"), &studio_delivery::png::encode_rgba(w, h, &rgba)).map_err(|e| fail("write", vec![e]))?;
        previews.push(json!({ "id": "lineup", "path": "preview/lineup.png", "poses": ["boss cast", "party idle/move/charge"] }));
    }

    let report = json!({
        "ok": vanilla_ok,
        "tool": "studio-actor-pack",
        "minecraft": "1.21.11",
        "resourcePackFormat": pack::RESOURCE_PACK_FORMAT,
        "namespace": m.namespace,
        "pack": { "path": "pack/actor-pack.zip", "entries": files.len(), "hash": zip_hash, "unpacked": unpacked.strip_prefix(&o.out).unwrap_or(&unpacked).display().to_string() },
        "merge": merge_report,
        "server": { "dir": "server/plugins/StudioCombat/actor-pack", "index": "actors.json" },
        "vanillaCheck": { "ok": vanilla_ok, "by": "studio-item-fx (offline 1.21.11 item model resolver)", "actors": vanilla_report },
        "actors": actor_reports,
        "previews": previews,
    });
    write(&o.out.join("build.json"), &pretty(&report)).map_err(|e| fail("write", vec![e]))?;
    if !vanilla_ok {
        return Err(report);
    }
    Ok(Built { manifest: m, actors, pack_files: files, report })
}
