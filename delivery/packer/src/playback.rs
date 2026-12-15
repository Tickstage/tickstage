//! 播放文件 `studio-fx-playback` v1：编译（源 → 逐 tick 指令流）与独立校验。
//! 插件端（Java）实现同一套校验规则，两边共用 `delivery/fixtures/playback/` 夹具。

use crate::bake::{self, BakeResult, Pose};
use crate::capability::Occurrence;
use crate::jsonv::*;
use crate::pack::{MINECRAFT_VERSION, RESOURCE_PACK_FORMAT};
use crate::particles::{self, Data};
use crate::source::{AnchorMode, Pattern, Source};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use studio_core::math::Vec3;

pub const PLAYBACK_FORMAT: &str = "studio-fx-playback";
pub const PLAYBACK_VERSION: i64 = 1;
pub const MAX_TICK: i64 = 24_000;
pub const MAX_OPS_PER_TICK: usize = 1024;
pub const MAX_OPS: usize = 200_000;
pub const MAX_PLAYBACK_ENTITIES: usize = 64;
/// 播放文件 `models` 数组上限（插件校验）。
pub const MAX_MODELS: usize = 1024;
pub const MAX_INTERPOLATION: i64 = 1200;

/// 同一 tick 内的执行顺序（插件按此顺序执行并校验文件顺序）。
pub const OP_ORDER: &[&str] = &["spawn", "model", "transform", "particle", "sound", "despawn"];

pub fn op_rank(op: &str) -> Option<usize> {
    OP_ORDER.iter().position(|o| *o == op)
}

pub struct Baked {
    pub per_entity: Vec<BakeResult>,
    /// item-fx 分层导出结果（实体已追加进 `Source::entities` / `per_entity`）。
    pub layers: Vec<crate::itemfx_export::LayerExport>,
}

/// 烘焙所有实体并登记由此产生的能力项（拆段、首段延迟）。
pub fn bake_all(src: &Source, occs: &mut Vec<Occurrence>) -> Baked {
    let mut per_entity = Vec::new();
    for e in &src.entities {
        let r = bake::bake(&e.keyframes, e.spawn, e.despawn);
        if r.rotation_split {
            occs.push(Occurrence::new("entity.rotation_split", format!("{}/keyframes", e.pointer)));
        }
        if r.start_delay {
            occs.push(Occurrence::new("entity.interpolation_start", format!("{}/keyframes", e.pointer)));
        }
        per_entity.push(r);
    }
    Baked { per_entity, layers: Vec::new() }
}

fn transform_json(p: &Pose) -> Value {
    json!({ "translation": vec_json(&p.t), "rotation": vec_json(&p.q), "scale": vec_json(&p.s) })
}

fn ring_offsets(axis: [f64; 3], radius: f64, points: u32, theta0: f64) -> Vec<[f64; 3]> {
    let n = Vec3::from_array(axis).normalize();
    let (e1, e2) = Vec3::basis(n);
    (0..points)
        .map(|j| {
            let th = theta0 + std::f64::consts::TAU * j as f64 / points as f64;
            (e1 * (radius * th.cos()) + e2 * (radius * th.sin())).to_array()
        })
        .collect()
}

fn motion_offset(motion: &[(u32, [f64; 3])], t: u32) -> [f64; 3] {
    if motion.is_empty() {
        return [0.0; 3];
    }
    if t <= motion[0].0 {
        return motion[0].1;
    }
    let last = motion.last().unwrap();
    if t >= last.0 {
        return last.1;
    }
    let i = motion.partition_point(|m| m.0 <= t) - 1;
    let (a, b) = (motion[i], motion[i + 1]);
    let u = (t - a.0) as f64 / (b.0 - a.0) as f64;
    [0, 1, 2].map(|k| a.1[k] + (b.1[k] - a.1[k]) * u)
}

pub struct CompileMeta<'a> {
    pub pack_sha1: &'a str,
    pub pack_sha256: &'a str,
    pub omitted: Vec<String>,
    pub approximated: Vec<String>,
    pub generator_version: &'a str,
}

pub fn compile(src: &Source, baked: &Baked, meta: &CompileMeta) -> Value {
    let mut ticks: BTreeMap<u32, Vec<(usize, Value)>> = BTreeMap::new();
    let mut push = |tick: u32, op: Value| {
        let rank = op_rank(op["op"].as_str().unwrap()).unwrap();
        ticks.entry(tick).or_default().push((rank, op));
    };
    let mut models = BTreeSet::new();
    let mut entities = Vec::new();
    for (e, b) in src.entities.iter().zip(&baked.per_entity) {
        let mut ent = Map::new();
        ent.insert("id".into(), json!(e.id));
        ent.insert("billboard".into(), json!(e.billboard));
        if let Some(br) = e.brightness {
            ent.insert("brightness".into(), json!(br));
        }
        ent.insert("viewRange".into(), num(e.view_range));
        entities.push(Value::Object(ent));
        let key = src.entity_model_key(e, &e.model);
        models.insert(key.clone());
        push(e.spawn, json!({ "op": "spawn", "entity": e.id, "model": key, "transform": transform_json(b.spawn.as_ref().unwrap()) }));
        for (t, m) in &e.swaps {
            let key = src.entity_model_key(e, m);
            models.insert(key.clone());
            push(*t, json!({ "op": "model", "entity": e.id, "model": key }));
        }
        for s in &b.segments {
            push(s.tick, json!({ "op": "transform", "entity": e.id, "transform": transform_json(&s.to), "duration": s.duration }));
        }
        if e.despawn_explicit {
            push(e.despawn, json!({ "op": "despawn", "entity": e.id }));
        }
    }
    for p in &src.particles {
        let data = particles::data_of(&p.particle).unwrap_or(Data::None);
        let mut t = p.start;
        while t < p.end {
            let base = {
                let m = motion_offset(&p.motion, t);
                [p.offset[0] + m[0], p.offset[1] + m[1], p.offset[2] + m[2]]
            };
            let (offsets, count, spread): (Vec<[f64; 3]>, u32, [f64; 3]) = match p.pattern {
                Pattern::Point => (vec![base], p.count, p.spread),
                Pattern::Ring => {
                    let th0 = std::f64::consts::TAU * p.spin * t as f64 / 20.0 + p.phase.to_radians();
                    let ring = ring_offsets(p.axis, p.radius, p.points, th0);
                    (ring.into_iter().map(|o| [base[0] + o[0], base[1] + o[1], base[2] + o[2]]).collect(), p.count, p.spread)
                }
                Pattern::Burst => (vec![base], p.points * p.count.max(1), [p.radius.max(p.spread[0]), p.radius.max(p.spread[1]), p.radius.max(p.spread[2])]),
            };
            for off in offsets {
                let mut op = Map::new();
                op.insert("op".into(), json!("particle"));
                op.insert("particle".into(), json!(p.particle));
                if let Some(e) = &p.entity {
                    op.insert("entity".into(), json!(e));
                }
                op.insert("offset".into(), vec_json(&off));
                op.insert("count".into(), json!(count));
                op.insert("spread".into(), vec_json(&spread));
                op.insert("speed".into(), num(p.speed));
                op.insert("force".into(), json!(p.force));
                if data != Data::None {
                    op.insert("color".into(), vec_json(&p.color.unwrap()));
                }
                if data == Data::DustTransition {
                    op.insert("toColor".into(), vec_json(&p.to_color.unwrap()));
                }
                if matches!(data, Data::Dust | Data::DustTransition) {
                    op.insert("size".into(), num(p.size.unwrap()));
                }
                push(t, Value::Object(op));
            }
            t += p.every;
        }
    }
    for s in &src.sounds {
        let mut op = Map::new();
        op.insert("op".into(), json!("sound"));
        op.insert("sound".into(), json!(s.sound));
        if let Some(e) = &s.entity {
            op.insert("entity".into(), json!(e));
        }
        op.insert("category".into(), json!(s.category));
        op.insert("volume".into(), num(s.volume));
        op.insert("pitch".into(), num(s.pitch));
        op.insert("offset".into(), vec_json(&s.offset));
        push(s.tick, Value::Object(op));
    }
    let timeline: Vec<Value> = ticks
        .into_iter()
        .map(|(tick, mut ops)| {
            ops.sort_by_key(|(r, _)| *r); // 稳定排序：同类指令保持源顺序
            json!({ "tick": tick, "ops": ops.into_iter().map(|(_, o)| o).collect::<Vec<_>>() })
        })
        .collect();
    json!({
        "format": PLAYBACK_FORMAT,
        "formatVersion": PLAYBACK_VERSION,
        "effect": { "id": src.id, "version": src.version, "namespace": src.namespace },
        "target": { "minecraft": MINECRAFT_VERSION, "resourcePackFormat": RESOURCE_PACK_FORMAT },
        "resourcePack": { "sha1": meta.pack_sha1, "sha256": meta.pack_sha256 },
        "generator": { "name": "studio-fx", "version": meta.generator_version },
        "durationTicks": src.duration,
        "timeoutTicks": src.timeout,
        "anchor": { "mode": if src.anchor_mode == AnchorMode::Caster { "caster" } else { "fixed" }, "followYaw": src.follow_yaw },
        "models": models.into_iter().collect::<Vec<_>>(),
        "entities": entities,
        "notes": { "omitted": meta.omitted, "approximated": meta.approximated },
        "timeline": timeline,
    })
}

#[derive(Debug, Default)]
pub struct PlaybackSummary {
    pub id: String,
    pub version: String,
    pub namespace: String,
    pub pack_sha1: String,
    pub pack_sha256: String,
    pub models: BTreeSet<String>,
    pub sounds: BTreeSet<String>,
    pub ops: usize,
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// 独立校验播放文件（与 Java `PlaybackParser` 规则一致）。
pub fn validate_playback(v: &Value, iss: &mut Issues) -> PlaybackSummary {
    let mut sum = PlaybackSummary::default();
    let Some(mut o) = obj(v, "", iss) else { return sum };
    match o.req_str("format", iss) {
        Some(PLAYBACK_FORMAT) | None => {}
        Some(f) => iss.err("unsupported_format", "/format", format!("期望 `{PLAYBACK_FORMAT}`，实际 `{f}`")),
    }
    if let Some(ver) = o.req("formatVersion", iss) {
        if ver.as_i64() != Some(PLAYBACK_VERSION) {
            iss.err("unsupported_version", "/formatVersion", format!("只支持 formatVersion {PLAYBACK_VERSION}"));
            return sum;
        }
    }
    if let Some(e) = o.req("effect", iss) {
        if let Some(mut eo) = obj(e, "/effect", iss) {
            sum.id = eo.req_str("id", iss).unwrap_or("").to_string();
            if !sum.id.is_empty() && !charset_ok(&sum.id, "_") {
                iss.err("invalid_value", "/effect/id", "id 须为 [a-z0-9_]");
            }
            sum.version = eo.req_str("version", iss).unwrap_or("").to_string();
            sum.namespace = eo.req_str("namespace", iss).unwrap_or("").to_string();
            if !sum.namespace.is_empty() && !charset_ok(&sum.namespace, "_.-") {
                iss.err("invalid_value", "/effect/namespace", "命名空间须为 [a-z0-9_.-]");
            }
            eo.finish(iss);
        }
    }
    if let Some(t) = o.req("target", iss) {
        if let Some(mut to) = obj(t, "/target", iss) {
            if let Some(mc) = to.req_str("minecraft", iss) {
                if mc != MINECRAFT_VERSION {
                    iss.err("version_mismatch", "/target/minecraft", format!("播放文件目标 {mc}，本工具/插件只支持 {MINECRAFT_VERSION}"));
                }
            }
            if let Some(f) = to.req_int("resourcePackFormat", 0, 10_000, iss) {
                if f != RESOURCE_PACK_FORMAT {
                    iss.err("version_mismatch", "/target/resourcePackFormat", format!("资源包格式 {f} 与 1.21.11 的 {RESOURCE_PACK_FORMAT} 不符"));
                }
            }
            to.finish(iss);
        }
    }
    if let Some(r) = o.req("resourcePack", iss) {
        if let Some(mut ro) = obj(r, "/resourcePack", iss) {
            if let Some(h) = ro.req_str("sha1", iss) {
                if !is_hex(h, 40) {
                    iss.err("invalid_value", "/resourcePack/sha1", "须为 40 位小写十六进制");
                }
                sum.pack_sha1 = h.to_string();
            }
            if let Some(h) = ro.req_str("sha256", iss) {
                if !is_hex(h, 64) {
                    iss.err("invalid_value", "/resourcePack/sha256", "须为 64 位小写十六进制");
                }
                sum.pack_sha256 = h.to_string();
            }
            ro.finish(iss);
        }
    }
    if let Some(g) = o.get("generator") {
        if let Some(mut go) = obj(g, "/generator", iss) {
            go.req_str("name", iss);
            go.req_str("version", iss);
            go.finish(iss);
        }
    }
    let duration_opt = o.req_int("durationTicks", 1, MAX_TICK, iss);
    let duration = duration_opt.unwrap_or(MAX_TICK);
    if let Some(t) = o.req_int("timeoutTicks", 1, MAX_TICK * 2, iss) {
        if duration_opt.is_some_and(|d| t < d) {
            iss.err("out_of_range", "/timeoutTicks", "timeoutTicks 不能小于 durationTicks");
        }
    }
    if let Some(a) = o.req("anchor", iss) {
        if let Some(mut ao) = obj(a, "/anchor", iss) {
            if let Some(m) = ao.req_str("mode", iss) {
                if m != "caster" && m != "fixed" {
                    iss.err("invalid_value", "/anchor/mode", "mode 只能是 caster|fixed");
                }
            }
            if let Some(f) = ao.req("followYaw", iss) {
                if !f.is_boolean() {
                    iss.err("wrong_type", "/anchor/followYaw", "应为布尔值");
                }
            }
            ao.finish(iss);
        }
    }
    let mut models = BTreeSet::new();
    for (i, m) in o.req_arr("models", MAX_MODELS, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/models", i);
        if let Some(s) = as_str(m, &p, iss) {
            if !is_resource_location(s) {
                iss.err("invalid_value", p, format!("`{s}` 不是合法的 item_model 命名空间键"));
            } else if !models.insert(s.to_string()) {
                iss.err("duplicate_id", p, format!("模型 `{s}` 重复"));
            }
        }
    }
    let mut ent_ids: Vec<String> = Vec::new();
    for (i, e) in o.req_arr("entities", MAX_PLAYBACK_ENTITIES, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/entities", i);
        let Some(mut eo) = obj(e, &p, iss) else { continue };
        let id = eo.req_str("id", iss).unwrap_or("").to_string();
        if !id.is_empty() && !charset_ok(&id, "_") {
            iss.err("invalid_value", eo.p("id"), "实体 id 须为 [a-z0-9_]");
        }
        if ent_ids.contains(&id) {
            iss.err("duplicate_id", eo.p("id"), format!("实体 `{id}` 重复"));
        }
        if let Some(b) = eo.req_str("billboard", iss) {
            if !["fixed", "vertical", "horizontal", "center"].contains(&b) {
                iss.err("invalid_value", eo.p("billboard"), "billboard 只能是 fixed|vertical|horizontal|center");
            }
        }
        eo.opt_int("brightness", 0, 15, iss);
        eo.req_num("viewRange", 0.0625, 16.0, iss);
        eo.finish(iss);
        ent_ids.push(id);
    }
    if let Some(n) = o.req("notes", iss) {
        if let Some(mut no) = obj(n, "/notes", iss) {
            for k in ["omitted", "approximated"] {
                let kp = no.p(k);
                for (i, x) in no.req_arr(k, 256, iss).into_iter().flatten().enumerate() {
                    as_str(x, &ptr_i(&kp, i), iss);
                }
            }
            no.finish(iss);
        }
    }

    // 时间线：生命周期状态机
    #[derive(PartialEq, Clone, Copy)]
    enum St {
        Pending,
        Live(i64),
        Gone,
    }
    let mut state: BTreeMap<String, St> = ent_ids.iter().map(|id| (id.clone(), St::Pending)).collect();
    let mut last_tick = -1i64;
    let mut total = 0usize;
    for (i, t) in o.req_arr("timeline", MAX_TICK as usize + 1, iss).into_iter().flatten().enumerate() {
        let tp = ptr_i("/timeline", i);
        let Some(mut to) = obj(t, &tp, iss) else { continue };
        let tick = to.req_int("tick", 0, duration, iss).unwrap_or(last_tick + 1);
        if tick <= last_tick {
            iss.err("invalid_order", to.p("tick"), "timeline tick 必须严格递增");
        }
        last_tick = tick;
        let opp = to.p("ops");
        let ops = to.req_arr("ops", MAX_OPS_PER_TICK, iss);
        let mut last_rank = 0usize;
        let mut seen_ops: BTreeSet<(String, String)> = BTreeSet::new();
        for (j, op) in ops.into_iter().flatten().enumerate() {
            let p = ptr_i(&opp, j);
            total += 1;
            let Some(mut oo) = obj(op, &p, iss) else { continue };
            let Some(kind) = oo.req_str("op", iss) else { continue };
            let Some(rank) = op_rank(kind) else {
                iss.err("invalid_value", oo.p("op"), format!("未知指令 `{kind}`"));
                continue;
            };
            if rank < last_rank {
                iss.err("op_order", oo.p("op"), format!("同一 tick 内指令须按 {OP_ORDER:?} 顺序排列"));
            }
            last_rank = rank;
            if matches!(kind, "spawn" | "model" | "transform" | "despawn") {
                if let Some(e) = oo.map.get("entity").and_then(Value::as_str) {
                    if !seen_ops.insert((kind.to_string(), e.to_string())) {
                        iss.err("duplicate_op", oo.p("op"), format!("同一 tick 内实体 `{e}` 只能有一条 {kind} 指令"));
                    }
                }
            }
            let entity_ref = |oo: &mut Obj, required: bool, iss: &mut Issues| -> Option<String> {
                let p = oo.p("entity");
                let e = if required { oo.req_str("entity", iss) } else { oo.opt_str("entity", iss) };
                let e = e?;
                if !ent_ids.iter().any(|x| x == e) {
                    iss.err("unknown_reference", p, format!("实体 `{e}` 未在 entities 中声明"));
                    return None;
                }
                Some(e.to_string())
            };
            let check_model = |oo: &mut Obj, iss: &mut Issues| {
                if let Some(m) = oo.req_str("model", iss) {
                    if !models.contains(m) {
                        iss.err("unknown_reference", oo.p("model"), format!("模型 `{m}` 未在 models 中声明"));
                    }
                }
            };
            match kind {
                "spawn" => {
                    if let Some(e) = entity_ref(&mut oo, true, iss) {
                        if state[&e] != St::Pending {
                            iss.err("entity_already_spawned", oo.p("entity"), format!("实体 `{e}` 只能生成一次"));
                        } else {
                            state.insert(e, St::Live(tick));
                        }
                    }
                    check_model(&mut oo, iss);
                    check_transform(&mut oo, iss);
                }
                "model" | "transform" | "despawn" => {
                    let duration = if kind == "transform" { oo.req_int("duration", 0, MAX_INTERPOLATION, iss) } else { None };
                    if let Some(e) = entity_ref(&mut oo, true, iss) {
                        match state[&e] {
                            St::Live(spawned) => {
                                if kind == "transform" {
                                    let d = duration.unwrap_or(0);
                                    if d > 0 && spawned == tick {
                                        iss.err(
                                            "interpolation_on_spawn_tick",
                                            oo.p("duration"),
                                            "生成当 tick 不能开始插值（客户端不会从初值过渡）；请推迟到下一 tick",
                                        );
                                    }
                                }
                                if kind == "despawn" {
                                    state.insert(e, St::Gone);
                                }
                            }
                            _ => iss.err("entity_not_live", oo.p("entity"), format!("tick {tick} 时实体 `{e}` 未生成或已移除")),
                        }
                    }
                    if kind == "model" {
                        check_model(&mut oo, iss);
                    }
                    if kind == "transform" {
                        check_transform(&mut oo, iss);
                    }
                }
                "particle" => {
                    if let Some(e) = entity_ref(&mut oo, false, iss) {
                        if !matches!(state[&e], St::Live(_)) {
                            iss.err("entity_not_live", oo.p("entity"), format!("tick {tick} 时实体 `{e}` 未生成或已移除"));
                        }
                    }
                    let key = oo.req_str("particle", iss).unwrap_or("").to_string();
                    let color = oo.opt_vec3("color", 0.0, 1.0, iss).flatten().is_some();
                    let to_color = oo.opt_vec3("toColor", 0.0, 1.0, iss).flatten().is_some();
                    let size = oo.opt_num("size", 0.01, 4.0, iss).flatten().is_some();
                    if !key.is_empty() {
                        particles::check_particle(&key, color, to_color, size, &oo.p("particle"), iss);
                    }
                    oo.req_vec3("offset", -MAX_LOCAL_PB, MAX_LOCAL_PB, iss);
                    oo.req_int("count", 0, 256, iss);
                    oo.req_vec3("spread", 0.0, 16.0, iss);
                    oo.req_num("speed", 0.0, 4.0, iss);
                    if let Some(f) = oo.req("force", iss) {
                        if !f.is_boolean() {
                            iss.err("wrong_type", oo.p("force"), "应为布尔值");
                        }
                    }
                }
                "sound" => {
                    if let Some(e) = entity_ref(&mut oo, false, iss) {
                        if !matches!(state[&e], St::Live(_)) {
                            iss.err("entity_not_live", oo.p("entity"), format!("tick {tick} 时实体 `{e}` 未生成或已移除"));
                        }
                    }
                    if let Some(s) = oo.req_str("sound", iss) {
                        if !is_resource_location(s) {
                            iss.err("invalid_value", oo.p("sound"), "声音须为命名空间键");
                        } else {
                            sum.sounds.insert(s.to_string());
                        }
                    }
                    if let Some(c) = oo.req_str("category", iss) {
                        if !particles::SOUND_CATEGORIES.contains(&c) {
                            iss.err("invalid_value", oo.p("category"), format!("未知声音类别 `{c}`"));
                        }
                    }
                    oo.req_num("volume", 0.0, 16.0, iss);
                    oo.req_num("pitch", 0.5, 2.0, iss);
                    oo.req_vec3("offset", -MAX_LOCAL_PB, MAX_LOCAL_PB, iss);
                }
                _ => unreachable!(),
            }
            oo.finish(iss);
        }
        to.finish(iss);
    }
    if total > MAX_OPS {
        iss.err("limit_exceeded", "/timeline", format!("指令总数 {total} 超过上限 {MAX_OPS}"));
    }
    for (id, st) in &state {
        if *st == St::Pending {
            iss.warn("entity_never_spawned", "/entities", format!("实体 `{id}` 从未生成"));
        }
    }
    o.finish(iss);
    sum.models = models;
    sum.ops = total;
    sum
}

const MAX_LOCAL_PB: f64 = 64.0;

/// 播放文件序列化：头部缩进，时间线每条指令一行（便于 diff 与人工审阅）。
pub fn to_bytes(v: &Value) -> Vec<u8> {
    let mut head = v.clone();
    let tl = head.as_object_mut().and_then(|o| o.remove("timeline")).unwrap_or(Value::Array(vec![]));
    let mut s = serde_json::to_string_pretty(&head).expect("serialize");
    s.truncate(s.trim_end().len() - 1);
    let s_trim = s.trim_end().len();
    s.truncate(s_trim);
    s.push_str(",\n  \"timeline\": [\n");
    let ticks = tl.as_array().cloned().unwrap_or_default();
    for (i, t) in ticks.iter().enumerate() {
        s.push_str(&format!("    {{\"tick\": {}, \"ops\": [\n", t["tick"]));
        let ops = t["ops"].as_array().cloned().unwrap_or_default();
        for (j, op) in ops.iter().enumerate() {
            s.push_str("      ");
            s.push_str(&op.to_string());
            if j + 1 < ops.len() {
                s.push(',');
            }
            s.push('\n');
        }
        s.push_str("    ]}");
        if i + 1 < ticks.len() {
            s.push(',');
        }
        s.push('\n');
    }
    s.push_str("  ]\n}\n");
    s.into_bytes()
}

fn check_transform(oo: &mut Obj, iss: &mut Issues) {
    let p = oo.p("transform");
    let Some(t) = oo.req("transform", iss) else { return };
    let Some(mut to) = obj(t, &p, iss) else { return };
    to.req_vec3("translation", -MAX_LOCAL_PB, MAX_LOCAL_PB, iss);
    let rp = to.p("rotation");
    if let Some(r) = to.req("rotation", iss) {
        if let Some(q) = as_vec::<4>(r, &rp, -1.0, 1.0, iss) {
            let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
            if (n - 1.0).abs() > 1e-3 {
                iss.err("invalid_value", rp, format!("旋转四元数须归一化（|q| = {n:.4}）"));
            }
        }
    }
    to.req_vec3("scale", -64.0, 64.0, iss);
    to.finish(iss);
}
