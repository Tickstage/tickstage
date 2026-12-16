//! 构建与校验交付包：资源包 ZIP + 播放文件 + 导出预览 + 清单（哈希/版本/能力报告）。

use crate::capability::{self, BakeStats, Report};
use crate::hash::{hex, sha1, sha256};
use crate::itemfx_export;
use crate::jsonv::Issues;
use crate::pack::{self, Vanilla, JAVA_VERSION, MINECRAFT_VERSION, PROTOCOL_VERSION, RESOURCE_PACK_FORMAT};
use crate::playback::{self, CompileMeta, PLAYBACK_VERSION};
use crate::preview;
use crate::source::{load_source, Source};
use crate::zip::{write_zip, ZipReader};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const GENERATOR_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUNDLE_FORMAT: &str = "studio-fx-bundle";
pub const PAPER_API: &str = "1.21.11-R0.1-SNAPSHOT";
pub const PLAYER_PLUGIN: &str = "StudioFxPlayer >=0.1.0 <0.2.0";
pub const PACK_FILE: &str = "resourcepack.zip";

pub struct Checked {
    pub source: Source,
    pub baked: playback::Baked,
    pub report: Report,
    pub source_sha256: String,
}

/// 解析 + 烘焙 + 能力评估（不写文件）。失败时附带（若已生成）能力报告。
#[allow(clippy::result_large_err)]
pub fn check(path: &Path) -> Result<(Checked, Issues), (Issues, Option<Report>)> {
    let (mut src, mut iss) = load_source(path).map_err(|i| (i, None))?;
    let bytes = std::fs::read(path).unwrap_or_default();
    let mut occs = src.occurrences.clone();
    let mut baked = playback::bake_all(&src, &mut occs);
    // item-fx 分层：导出为普通展示实体，追加到源实体之后（播放文件与导出预览按同一路径处理）
    let mut taken: BTreeSet<String> = src.entities.iter().map(|e| e.id.clone()).collect();
    let mut layer_iss = Issues::default();
    for l in src.layers.clone() {
        let crate::source::LayerStatus::Export(spec) = &l.status else { continue };
        let mut li = Issues::default();
        if let Some(ex) = itemfx_export::export(&src, &l, spec, &mut taken, &mut occs, &mut li) {
            baked.layers.push(ex);
        }
        layer_iss.extend(li);
    }
    // model 分层：在 item-fx 之后导出，按剩余的模型数 / 实体数预算平分
    let model_layers: Vec<_> = src.layers.iter().filter(|l| matches!(l.status, crate::source::LayerStatus::ExportModel(_))).cloned().collect();
    if !model_layers.is_empty() {
        let mut used_models: BTreeSet<String> = BTreeSet::new();
        for e in &src.entities {
            used_models.insert(src.entity_model_key(e, &e.model));
            for (_, m) in &e.swaps {
                used_models.insert(src.entity_model_key(e, m));
            }
        }
        let mut used_entities = src.entities.len();
        for ex in &baked.layers {
            used_entities += ex.entities.len();
            for (e, _) in &ex.entities {
                used_models.insert(e.model.clone());
                used_models.extend(e.swaps.iter().map(|(_, m)| m.clone()));
            }
        }
        let mut left = model_layers.len();
        for l in &model_layers {
            let crate::source::LayerStatus::ExportModel(spec) = &l.status else { continue };
            let budget = playback::MAX_MODELS.saturating_sub(used_models.len()) / left;
            let entity_budget = playback::MAX_PLAYBACK_ENTITIES.saturating_sub(used_entities);
            left -= 1;
            let mut li = Issues::default();
            if let Some(ex) = crate::model_export::export(&src, l, spec, budget, entity_budget, &mut taken, &mut occs, &mut li) {
                if ex.stats["cueKeyframes"].as_u64().unwrap_or(0) > 0 {
                    if let Err(e) = crate::choreo_export::model_sounds(&mut src, l, spec, &mut occs) {
                        li.err("layer_resource_invalid", l.pointer.clone(), e);
                    }
                }
                used_entities += ex.entities.len();
                for (e, _) in &ex.entities {
                    used_models.insert(e.model.clone());
                    used_models.extend(e.swaps.iter().map(|(_, m)| m.clone()));
                }
                baked.layers.push(ex);
            }
            layer_iss.extend(li);
        }
    }
    // Sampled layers also consume the shared entity/model/operation budgets.
    for l in src.layers.clone() {
        let crate::source::LayerStatus::Sampled(spec) = &l.status else { continue };
        let exported = if l.kind == "choreography" {
            let used = src.entities.len() + baked.layers.iter().map(|e| e.entities.len()).sum::<usize>();
            let budget = playback::MAX_PLAYBACK_ENTITIES.saturating_sub(used);
            crate::choreo_export::export(&mut src, &l, spec, budget, &mut taken, &mut occs, &mut layer_iss)
        } else {
            crate::spatial_export::export(&mut src, &l, spec, &mut occs, &mut layer_iss)
        };
        match exported {
            Ok(ex) => baked.layers.push(ex),
            Err(e) => layer_iss.err("layer_resource_invalid", l.pointer, e),
        }
    }
    for ex in &mut baked.layers {
        for (e, b) in ex.entities.drain(..) {
            src.entities.push(e);
            baked.per_entity.push(b);
        }
    }
    if src.entities.len() > playback::MAX_PLAYBACK_ENTITIES {
        layer_iss.err(
            "limit_exceeded",
            "/layers",
            format!("导出后共 {} 个实体实例，超过插件上限 {}（每个亮度段/循环轮次各占一个）", src.entities.len(), playback::MAX_PLAYBACK_ENTITIES),
        );
    }
    if src.entities.is_empty() && src.sounds.is_empty() && src.particles.is_empty() {
        layer_iss.err("nothing_to_export", "", "No playable operations after sampling and omissions");
    }
    check_limits(&src, &baked, &mut layer_iss);
    let layer_failed = !layer_iss.ok();
    iss.extend(layer_iss);
    let mut stats = BakeStats::default();
    for b in &baked.per_entity {
        stats.segments += b.segments.len();
        stats.max_translation_error = stats.max_translation_error.max(b.max_t);
        stats.max_scale_error = stats.max_scale_error.max(b.max_s);
        stats.max_rotation_error_deg = stats.max_rotation_error_deg.max(b.max_r);
        stats.max_start_lag_translation = stats.max_start_lag_translation.max(b.lag_t);
        stats.max_start_lag_rotation_deg = stats.max_start_lag_rotation_deg.max(b.lag_r);
    }
    for v in [
        &mut stats.max_translation_error,
        &mut stats.max_scale_error,
        &mut stats.max_rotation_error_deg,
        &mut stats.max_start_lag_translation,
        &mut stats.max_start_lag_rotation_deg,
    ] {
        *v = crate::jsonv::round6(*v);
    }
    let mut report = capability::evaluate(&occs, &src.degrade, stats, &mut iss);
    report.layers = itemfx_export::layer_reports(&src, &baked.layers, &report);
    if layer_failed && report.status == "ok" {
        report.status = "blocked";
    }
    if !iss.ok() {
        return Err((iss, Some(report)));
    }
    Ok((Checked { source: src, baked, report, source_sha256: hex(&sha256(&bytes)) }, iss))
}

// Check the expanded operation counts before allocating JSON. A single
// ring specification can otherwise expand into millions of operations.
fn check_limits(src: &Source, baked: &playback::Baked, issues: &mut Issues) {
    let mut per_tick = vec![0usize; src.duration as usize + 1];
    let mut models = BTreeSet::new();
    for (e, b) in src.entities.iter().zip(&baked.per_entity) {
        models.insert(src.entity_model_key(e, &e.model));
        per_tick[e.spawn as usize] += 1;
        if e.despawn_explicit {
            per_tick[e.despawn as usize] += 1;
        }
        for (t, m) in &e.swaps {
            models.insert(src.entity_model_key(e, m));
            per_tick[*t as usize] += 1;
        }
        for seg in &b.segments {
            per_tick[seg.tick as usize] += 1;
        }
    }
    for p in &src.particles {
        let n = if p.pattern == crate::source::Pattern::Ring { p.points as usize } else { 1 };
        for t in (p.start..p.end).step_by(p.every as usize) {
            per_tick[t as usize] += n;
        }
    }
    for sound in &src.sounds {
        per_tick[sound.tick as usize] += 1;
    }
    let ops = per_tick.iter().sum::<usize>();
    let peak = per_tick.into_iter().max().unwrap_or(0);
    if models.len() > playback::MAX_MODELS || ops > playback::MAX_OPS || peak > playback::MAX_OPS_PER_TICK {
        issues.err("limit_exceeded", "/timeline", format!("Expanded playback has {} models, {ops} operations, peak {peak} per tick", models.len()));
    }
}

pub struct BuildOptions {
    pub out: PathBuf,
    pub description: Option<String>,
    pub vanilla: Option<Vanilla>,
}

fn file_entry(path: &str, data: &[u8]) -> Value {
    json!({ "path": path, "size": data.len(), "sha1": hex(&sha1(data)), "sha256": hex(&sha256(data)) })
}

/// 构建；成功返回清单。失败时不写任何输出文件。
pub fn build(inputs: &[PathBuf], opts: &BuildOptions) -> Result<(Value, Issues), (Issues, Vec<Value>)> {
    build_named(inputs, opts, &BTreeMap::new())
}

/// Project namespacing affects the playback registry only. Preserve the source
/// id for model and custom sound resource keys.
pub fn build_named(inputs: &[PathBuf], opts: &BuildOptions, playback_ids: &BTreeMap<String, String>) -> Result<(Value, Issues), (Issues, Vec<Value>)> {
    let mut all = Issues::default();
    let mut checked = Vec::new();
    let mut reports = Vec::new();
    for (i, p) in inputs.iter().enumerate() {
        match check(p) {
            Ok((c, w)) => {
                prefix(&mut all, w, inputs.len(), i);
                reports.push(json!({ "input": i, "report": c.report }));
                checked.push(c);
            }
            Err((e, r)) => {
                prefix(&mut all, e, inputs.len(), i);
                if let Some(r) = r {
                    reports.push(json!({ "input": i, "report": r }));
                }
            }
        }
    }
    if !all.ok() {
        return Err((all, reports));
    }
    let mut ids = BTreeSet::new();
    let mut playback_keys = BTreeSet::new();
    for c in &checked {
        let key=playback_ids.get(&c.source.id).unwrap_or(&c.source.id);
        if !ids.insert(c.source.id.clone()) {
            all.err("duplicate_id", "/id", format!("多个输入使用同一特效 id `{}`", c.source.id));
        } else if !playback_keys.insert(key) {
            all.err("duplicate_id", "/id", format!("duplicate playback id {key}"));
        }
    }
    if !all.ok() {
        return Err((all, reports));
    }
    let sources: Vec<Source> = checked.iter().map(|c| c.source.clone()).collect();
    let description = opts.description.clone().unwrap_or_else(|| {
        let names: Vec<String> = sources.iter().map(|s| format!("{}@{}", s.id, s.version)).collect();
        format!("studio-fx: {}", names.join(", "))
    });
    let (mut files, mut infos) = match pack::build_pack(&sources, &description) {
        Ok(x) => x,
        Err(e) => {
            all.extend(e);
            return Err((all, reports));
        }
    };
    // 分层资源：原样复制的引用闭包；多层/多源共用同一文件时按内容去重，同路径不同内容即冲突
    for (si, c) in checked.iter().enumerate() {
        for ex in &c.baked.layers {
            for (path, data) in &ex.files {
                match files.get(path) {
                    Some(prev) if prev != data => all.err(
                        "resource_conflict",
                        format!("{}{}", if checked.len() > 1 { format!("[{si}]") } else { String::new() }, c.source.layers[ex.layer].pointer),
                        format!("{path} 与包内已有的同名文件内容不同（不同分层资源包使用了同一命名空间路径）"),
                    ),
                    Some(_) => {}
                    None => {
                        files.insert(path.clone(), data.clone());
                    }
                }
            }
            for i in &ex.infos {
                if !infos.iter().any(|x| x.key == i.key) {
                    infos.push(i.clone());
                }
            }
        }
    }
    if !all.ok() {
        return Err((all, reports));
    }
    let zip = write_zip(&files);
    let pack_sha1 = hex(&sha1(&zip));
    let pack_sha256 = hex(&sha256(&zip));

    let mut outputs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut effects = Vec::new();
    let mut all_models = BTreeSet::new();
    let mut all_sounds = BTreeSet::new();
    for c in &checked {
        let pick = |d: &str| -> Vec<String> {
            c.report.features.iter().filter(|f| f.decision == d).map(|f| f.feature.clone()).collect()
        };
        let meta = CompileMeta {
            pack_sha1: &pack_sha1,
            pack_sha256: &pack_sha256,
            omitted: pick("omitted"),
            approximated: pick("approximated"),
            generator_version: GENERATOR_VERSION,
        };
        let id = playback_ids.get(&c.source.id).unwrap_or(&c.source.id);
        let mut pb = playback::compile(&c.source, &c.baked, &meta);
        pb["effect"]["id"] = json!(id);
        // 自检：编译结果必须通过独立校验
        let mut pi = Issues::default();
        let summary = playback::validate_playback(&pb, &mut pi);
        if !pi.ok() {
            all.err("internal", "", format!("编译出的播放文件未通过自检: {:?}", pi.errors));
            return Err((all, reports));
        }
        all_models.extend(summary.models.iter().cloned());
        all_sounds.extend(summary.sounds.iter().cloned());
        let pb_bytes = playback::to_bytes(&pb);
        debug_assert_eq!(serde_json::from_slice::<Value>(&pb_bytes).ok().as_ref(), Some(&pb));
        if pb_bytes.len() > 16 * 1024 * 1024 {
            all.err("limit_exceeded", "/timeline", format!("{id} exceeds the player limit of 16 MiB"));
            return Err((all, reports));
        }
        let pb_path = format!("effects/{id}.fxp.json");
        let pv = preview::preview_scene(&c.source, &c.baked, &infos);
        if let Err(e) = studio_core::parse_scene_value(&pv) {
            all.err("internal", "", format!("导出预览场景未通过 studio-core 校验: {:?}", e.errors));
            return Err((all, reports));
        }
        let pv_bytes = pack::pretty(&pv);
        let pv_path = format!("preview/{id}.scene.json");
        effects.push(json!({
            "id": id,
            "version": c.source.version,
            "namespace": c.source.namespace,
            "title": c.source.title,
            "durationTicks": c.source.duration,
            "source": { "sha256": c.source_sha256 },
            "playback": file_entry(&pb_path, &pb_bytes),
            "preview": file_entry(&pv_path, &pv_bytes),
            "itemModels": summary.models,
            "sounds": summary.sounds,
            "ops": summary.ops,
            "capabilities": c.report,
        }));
        outputs.insert(pb_path, pb_bytes);
        outputs.insert(pv_path, pv_bytes);
    }
    let closure = pack::check_closure(&files, &all_models, &all_sounds, opts.vanilla.as_ref(), &mut all);
    if !all.ok() {
        return Err((all, reports));
    }
    let manifest = json!({
        "format": BUNDLE_FORMAT,
        "formatVersion": 1,
        "generator": { "name": "studio-fx", "version": GENERATOR_VERSION },
        "target": {
            "edition": "java",
            "minecraft": MINECRAFT_VERSION,
            "protocol": PROTOCOL_VERSION,
            "resourcePackFormat": RESOURCE_PACK_FORMAT,
            "java": JAVA_VERSION,
            "server": "paper",
            "serverApi": PAPER_API,
            "playerPlugin": PLAYER_PLUGIN,
            "playbackFormatVersion": PLAYBACK_VERSION,
        },
        "resourcePack": {
            "path": PACK_FILE,
            "size": zip.len(),
            "sha1": pack_sha1,
            "sha256": pack_sha256,
            "entries": files.len(),
            "description": description,
        },
        "effects": effects,
        "closure": closure,
        "vanillaCheck": vanilla_summary(opts.vanilla.as_ref(), &closure),
    });
    outputs.insert(PACK_FILE.into(), zip);
    outputs.insert("manifest.json".into(), pack::pretty(&manifest));
    if let Err(e) = write_outputs(&opts.out, &outputs) {
        all.err("io", "", e);
        return Err((all, reports));
    }
    Ok((manifest, all))
}

fn vanilla_summary(v: Option<&Vanilla>, closure: &pack::Closure) -> Value {
    match v {
        None => json!({ "clientJar": "not_provided", "unverified": closure.unverified_vanilla }),
        Some(v) => json!({
            "clientJar": "provided",
            "version": v.version,
            "resourceMajor": v.resource_major,
            "soundsChecked": v.sounds.is_some(),
            "unverified": closure.unverified_vanilla,
        }),
    }
}

fn prefix(all: &mut Issues, iss: Issues, n: usize, i: usize) {
    let tag = |p: String| if n > 1 { format!("[{i}]{p}") } else { p };
    for mut e in iss.errors {
        e.pointer = tag(e.pointer);
        all.errors.push(e);
    }
    for mut w in iss.warnings {
        w.pointer = tag(w.pointer);
        all.warnings.push(w);
    }
}

fn write_outputs(out: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    // 先写入临时目录再整体替换，避免半成品
    let tmp = out.with_extension("tmp-build");
    let _ = std::fs::remove_dir_all(&tmp);
    for (rel, data) in files {
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| format!("{}: {e}", p.display()))?;
        std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if out.exists() {
        // 只删除本工具生成过的目录（以 manifest.json 判断），避免误删用户目录
        if !out.join("manifest.json").exists() && std::fs::read_dir(out).map(|mut d| d.next().is_some()).unwrap_or(false) {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{} 已存在且不是 studio-fx 输出目录，拒绝覆盖", out.display()));
        }
        std::fs::remove_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
}

/// 独立校验一个构建目录：哈希、ZIP 完整性、播放文件、引用闭合、版本匹配。
pub fn verify(dir: &Path, vanilla: Option<&Vanilla>) -> (Issues, Value) {
    verify_with(|rel| std::fs::read(dir.join(rel)).map_err(|e| e.to_string()), vanilla)
}

pub fn verify_with(read_file: impl Fn(&str) -> Result<Vec<u8>, String>, vanilla: Option<&Vanilla>) -> (Issues, Value) {
    let mut iss = Issues::default();
    let read = |rel: &str, iss: &mut Issues| -> Option<Vec<u8>> {
        match read_file(rel) {
            Ok(b) => Some(b),
            Err(e) => {
                iss.err("missing_file", rel, e.to_string());
                None
            }
        }
    };
    let Some(mbytes) = read("manifest.json", &mut iss) else { return (iss, Value::Null) };
    let manifest: Value = match serde_json::from_slice(&mbytes) {
        Ok(v) => v,
        Err(e) => {
            iss.err("invalid_json", "manifest.json", e.to_string());
            return (iss, Value::Null);
        }
    };
    if manifest["format"] != BUNDLE_FORMAT || manifest["formatVersion"] != 1 {
        iss.err("unsupported_format", "manifest.json", "不是 studio-fx-bundle v1 清单");
        return (iss, Value::Null);
    }
    if manifest["target"]["minecraft"] != MINECRAFT_VERSION || manifest["target"]["resourcePackFormat"] != RESOURCE_PACK_FORMAT {
        iss.err("version_mismatch", "manifest.json#/target", "清单目标版本不是 1.21.11 / 资源包格式 75");
    }
    let check_hash = |entry: &Value, data: &[u8], iss: &mut Issues| {
        let p = entry["path"].as_str().unwrap_or("?").to_string();
        if entry["sha256"].as_str() != Some(&hex(&sha256(data))) || entry["sha1"].as_str() != Some(&hex(&sha1(data))) {
            iss.err("hash_mismatch", p.clone(), "文件哈希与清单不符（文件被修改或清单过期）");
        }
        if entry["size"].as_u64() != Some(data.len() as u64) {
            iss.err("hash_mismatch", p, "文件大小与清单不符");
        }
    };
    let rp = &manifest["resourcePack"];
    let Some(zip) = read(rp["path"].as_str().unwrap_or(PACK_FILE), &mut iss) else { return (iss, manifest) };
    check_hash(rp, &zip, &mut iss);
    let mut files = pack::Files::new();
    match ZipReader::open(&zip) {
        Err(e) => iss.err("bad_zip", PACK_FILE, e),
        Ok(z) => {
            for e in &z.entries {
                if files.contains_key(&e.name) {
                    iss.err("bad_zip", e.name.clone(), "ZIP 内条目重复");
                }
                match z.read(e) {
                    Ok(d) => {
                        files.insert(e.name.clone(), d);
                    }
                    Err(err) => iss.err("bad_zip", e.name.clone(), err),
                }
            }
        }
    }
    let mut models = BTreeSet::new();
    let mut sounds = BTreeSet::new();
    for (i, eff) in manifest["effects"].as_array().into_iter().flatten().enumerate() {
        let pe = &eff["playback"];
        let path = pe["path"].as_str().unwrap_or("").to_string();
        let Some(pb) = read(&path, &mut iss) else { continue };
        check_hash(pe, &pb, &mut iss);
        if let Some(pv) = eff["preview"]["path"].as_str().and_then(|p| read(p, &mut iss)) {
            check_hash(&eff["preview"], &pv, &mut iss);
        }
        let v: Value = match serde_json::from_slice(&pb) {
            Ok(v) => v,
            Err(e) => {
                iss.err("invalid_json", path, e.to_string());
                continue;
            }
        };
        let mut pi = Issues::default();
        let s = playback::validate_playback(&v, &mut pi);
        for mut e in pi.errors {
            e.pointer = format!("{path}#{}", e.pointer);
            iss.errors.push(e);
        }
        if s.pack_sha1 != rp["sha1"].as_str().unwrap_or("") || s.pack_sha256 != rp["sha256"].as_str().unwrap_or("") {
            iss.err("version_mismatch", format!("{path}#/resourcePack"), "播放文件引用的资源包哈希与本目录资源包不一致");
        }
        if eff["id"].as_str() != Some(&s.id) || eff["version"].as_str() != Some(&s.version) {
            iss.err("version_mismatch", format!("manifest.json#/effects/{i}"), "清单中的特效 id/版本与播放文件不一致");
        }
        if eff["capabilities"]["status"] != "ok" {
            iss.err("capability_blocked", format!("manifest.json#/effects/{i}/capabilities"), "能力报告状态不是 ok");
        }
        models.extend(s.models);
        sounds.extend(s.sounds);
    }
    let closure = pack::check_closure(&files, &models, &sounds, vanilla, &mut iss);
    let summary = json!({
        "resourcePack": { "sha1": rp["sha1"], "sha256": rp["sha256"], "entries": files.len() },
        "effects": manifest["effects"].as_array().map(|a| a.iter().map(|e| json!({"id": e["id"], "version": e["version"]})).collect::<Vec<_>>()),
        "closure": closure,
        "vanillaCheck": vanilla_summary(vanilla, &closure),
    });
    (iss, summary)
}
