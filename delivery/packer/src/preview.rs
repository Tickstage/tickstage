//! “导出预览”草稿：把**实际会被播放**的时序（烘焙后的插值段、换模型、展开后的粒子）
//! 转回 studio-core 场景 v1。模型只用平均色 + 包围盒方块表示（镂空、贴图、元素形状全部丢失），
//! 因此**不是目标预览**；以交付目录为准的目标预览见 `studio-fx-preview`（docs/delivery.md §13）。

use crate::bake::{slerp, Pose};
use crate::pack::ModelInfo;
use crate::particles::{self, Data};
use crate::playback::Baked;
use crate::source::{Pattern, Source};
use serde_json::{json, Value};
use studio_core::math::Vec3;

fn quat_to_euler(q: [f64; 4]) -> [f64; 3] {
    // R = Rz·Ry·Rx；与 studio_core::math::Mat3::from_euler_deg 互逆
    let [x, y, z, w] = q;
    let r20 = 2.0 * (x * z - w * y);
    let r21 = 2.0 * (y * z + w * x);
    let r22 = 1.0 - 2.0 * (x * x + y * y);
    let r10 = 2.0 * (x * y + w * z);
    let r00 = 1.0 - 2.0 * (y * y + z * z);
    let ry = (-r20).clamp(-1.0, 1.0).asin();
    let (rx, rz) = if r20.abs() < 0.999_999 {
        (r21.atan2(r22), r10.atan2(r00))
    } else {
        // 万向锁：令 rz = 0，则 R = Ry·Rx，rx = atan2(-r12, r11)
        let r12 = 2.0 * (y * z - w * x);
        let r11 = 1.0 - 2.0 * (x * x + z * z);
        ((-r12).atan2(r11), 0.0)
    };
    [rx.to_degrees(), ry.to_degrees(), rz.to_degrees()]
}

fn unwrap(prev: [f64; 3], mut e: [f64; 3]) -> [f64; 3] {
    for k in 0..3 {
        while e[k] - prev[k] > 180.0 {
            e[k] -= 360.0;
        }
        while e[k] - prev[k] < -180.0 {
            e[k] += 360.0;
        }
    }
    e
}

/// 客户端显示的位姿在整数 tick 的取值（按烘焙段重建）。
fn displayed(spawn: Pose, segs: &[crate::bake::Segment], t: u32) -> Pose {
    let mut cur = spawn;
    for s in segs {
        if t < s.tick {
            break;
        }
        if s.duration == 0 || t >= s.tick + s.duration {
            cur = s.to;
        } else {
            let u = (t - s.tick) as f64 / s.duration as f64;
            return Pose {
                t: [0, 1, 2].map(|k| cur.t[k] + (s.to.t[k] - cur.t[k]) * u),
                q: slerp(cur.q, s.to.q, u),
                s: [0, 1, 2].map(|k| cur.s[k] + (s.to.s[k] - cur.s[k]) * u),
            };
        }
    }
    cur
}

fn vanilla_lifetime(particle: &str) -> u32 {
    match particle.trim_start_matches("minecraft:") {
        "end_rod" => 66,
        "electric_spark" | "small_flame" | "crit" | "enchanted_hit" => 8,
        "flame" | "soul_fire_flame" => 10,
        "enchant" | "portal" | "reverse_portal" => 40,
        "totem_of_undying" => 50,
        "firework" => 12,
        "flash" | "sonic_boom" | "gust" | "small_gust" => 4,
        _ => 18,
    }
}

fn default_color(particle: &str) -> [f64; 3] {
    match particle.trim_start_matches("minecraft:") {
        "flame" | "small_flame" => [1.0, 0.6, 0.2],
        "soul_fire_flame" | "soul" | "sculk_soul" => [0.3, 0.9, 1.0],
        "electric_spark" | "glow" | "scrape" => [0.6, 0.9, 1.0],
        "portal" | "reverse_portal" | "witch" | "enchant" => [0.7, 0.3, 1.0],
        "happy_villager" | "wax_off" => [0.4, 1.0, 0.4],
        "wax_on" | "totem_of_undying" => [1.0, 0.8, 0.2],
        _ => [1.0, 1.0, 1.0],
    }
}

pub fn preview_scene(src: &Source, baked: &Baked, models: &[ModelInfo]) -> Value {
    let mut displays = Vec::new();
    let info = |key: &str| models.iter().find(|m| m.key == key);
    for (e, b) in src.entities.iter().zip(&baked.per_entity) {
        let Some(spawn) = b.spawn else { continue };
        // 模型区间
        let mut spans = Vec::new();
        let mut start = e.spawn;
        let mut model = e.model.clone();
        for (t, m) in &e.swaps {
            spans.push((start, *t, model.clone()));
            start = *t;
            model = m.clone();
        }
        spans.push((start, e.despawn, model));
        // model 分层：材质状态逐 tick 换模型，包围盒相同的相邻区间合并为一个方块（取首段颜色），空模型区间不画
        if e.layer.is_some_and(|l| matches!(src.layers.get(l).map(|l| &l.status), Some(crate::source::LayerStatus::ExportModel(_) | crate::source::LayerStatus::Sampled(_)))) {
            let boxed = |m: &String| info(&src.entity_model_key(e, m)).map(|i| (i.size, i.center));
            let mut merged: Vec<(u32, u32, String)> = Vec::new();
            for (a, z, m) in spans {
                match merged.last_mut() {
                    Some(last) if boxed(&last.2) == boxed(&m) => last.1 = z,
                    _ => merged.push((a, z, m)),
                }
            }
            merged.retain(|(_, _, m)| boxed(m).map_or(true, |(size, _)| size.iter().any(|v| *v > 0.0)));
            spans = merged;
        }
        // 采样位姿：每段断点 + 段内每 2 tick
        let mut ticks: Vec<u32> = vec![e.spawn, e.despawn];
        for s in &b.segments {
            ticks.push(s.tick);
            let mut t = s.tick;
            while t < s.tick + s.duration {
                ticks.push(t);
                t += 2;
            }
            ticks.push(s.tick + s.duration);
        }
        ticks.retain(|t| *t >= e.spawn && *t <= e.despawn);
        ticks.sort_unstable();
        ticks.dedup();
        for (k, (a, z, m)) in spans.iter().enumerate() {
            let key = src.entity_model_key(e, m);
            let mi = info(&key);
            let (size, center, color) = mi.map(|i| (i.size, i.center, i.color)).unwrap_or(([1.0; 3], [0.0; 3], [0.8; 3]));
            let mut keys = Vec::new();
            let mut prev_e = [0.0; 3];
            let hidden = |tick: u32| json!({ "tick": tick, "translation": [0, -512, 0], "scale": [0, 0, 0], "ease": "step" });
            if *a > 0 {
                keys.push(hidden(0));
            }
            let mut last_tick = None;
            let span_ticks: std::collections::BTreeSet<u32> =
                ticks.iter().copied().chain([*a, *z]).filter(|t| *t >= *a && *t <= *z).collect();
            for t in span_ticks {
                if t == *z && *z < src.duration && k + 1 < spans.len() {
                    // 下一个模型接管，本段在 z 处隐藏
                    continue;
                }
                let p = displayed(spawn, &b.segments, t);
                let mut eul = quat_to_euler(p.q);
                if last_tick.is_some() {
                    eul = unwrap(prev_e, eul);
                }
                prev_e = eul;
                let r = studio_core::math::Mat3::from_euler_deg(Vec3::from_array(eul));
                let c = r.mul_vec(Vec3::from_array([center[0] * p.s[0], center[1] * p.s[1], center[2] * p.s[2]]));
                let tr = [p.t[0] + c.x, p.t[1] + c.y, p.t[2] + c.z];
                keys.push(json!({
                    "tick": t,
                    "translation": crate::jsonv::vec_json(&tr),
                    "rotation": crate::jsonv::vec_json(&eul),
                    "scale": crate::jsonv::vec_json(&p.s),
                }));
                last_tick = Some(t);
            }
            if *z < src.duration {
                keys.push(hidden(*z));
            }
            // 去掉 tick 重复（隐藏帧与可见帧同 tick 时保留后者语义：先可见后隐藏不可能同 tick）
            keys.dedup_by(|b2, a2| a2["tick"] == b2["tick"]);
            if keys.len() > 1024 {
                let step = keys.len().div_ceil(1000);
                let last = keys.last().cloned();
                keys = keys.into_iter().step_by(step).collect();
                if let Some(l) = last {
                    if keys.last() != Some(&l) {
                        keys.push(l);
                    }
                }
            }
            displays.push(json!({
                "id": format!("{}__{}", e.id, k),
                "color": crate::jsonv::vec_json(&color),
                "size": crate::jsonv::vec_json(&size),
                "keyframes": keys,
            }));
        }
    }

    let mut emitters = Vec::new();
    for (i, p) in src.particles.iter().enumerate() {
        let data = particles::data_of(&p.particle).unwrap_or(Data::None);
        let color = p.color.unwrap_or_else(|| default_color(&p.particle));
        let size = match data {
            Data::Dust | Data::DustTransition => (p.size.unwrap_or(1.0) * 0.2).clamp(0.02, 1.0),
            _ => 0.12,
        };
        let per_emit = match p.pattern {
            Pattern::Point => p.count.max(1) as f64,
            Pattern::Ring => (p.points * p.count.max(1)) as f64,
            Pattern::Burst => (p.points * p.count.max(1)) as f64,
        };
        let kind = match p.pattern {
            Pattern::Ring => "ring",
            _ => "burst",
        };
        let radius = match p.pattern {
            Pattern::Ring => p.radius,
            Pattern::Burst => p.radius.max(p.spread.iter().cloned().fold(0.0, f64::max)),
            Pattern::Point => p.spread.iter().cloned().fold(0.0, f64::max),
        };
        let end = p.end.min(src.duration);
        let mut em = json!({
            "id": format!("p{i}"),
            "kind": kind,
            "start": p.start,
            "end": end.max(p.start + 1),
            "position": crate::jsonv::vec_json(&p.offset),
            "color": crate::jsonv::vec_json(&color),
            "count": crate::jsonv::num((per_emit / p.every as f64).min(1000.0)),
            "radius": crate::jsonv::num(radius.min(256.0)),
            "speed": crate::jsonv::num(p.speed.min(8.0)),
            "lifetime": vanilla_lifetime(&p.particle),
            "size": crate::jsonv::num(size),
            "gravity": 0,
            "collide": false,
            "axis": crate::jsonv::vec_json(&p.axis),
            "spin": crate::jsonv::num(p.spin),
        });
        if let Some(tc) = p.to_color {
            em["colorEnd"] = crate::jsonv::vec_json(&tc);
        }
        // 挂到实体：把实体平移路径 + 发射器 motion 采样为 motion 关键帧
        let ent = p.entity.as_ref().and_then(|id| src.entities.iter().zip(&baked.per_entity).find(|(e, _)| &e.id == id));
        if ent.is_some() || !p.motion.is_empty() {
            let mut keys = Vec::new();
            let mut t = p.start;
            loop {
                let mut off = [0.0; 3];
                if let Some((_, b)) = ent {
                    if let Some(sp) = b.spawn {
                        off = displayed(sp, &b.segments, t).t;
                    }
                }
                let m = if p.motion.is_empty() { [0.0; 3] } else { motion_at(&p.motion, t) };
                keys.push(json!({ "tick": t, "offset": crate::jsonv::vec_json(&[off[0] + m[0], off[1] + m[1], off[2] + m[2]]) }));
                if t >= end || keys.len() >= 1000 {
                    break;
                }
                t = (t + 2).min(end);
            }
            em["motion"] = Value::Array(keys);
        }
        emitters.push(em);
    }
    let sounds: Vec<String> = src.sounds.iter().map(|s| format!("tick {}: {}", s.tick, s.sound)).collect();
    json!({
        "version": 1,
        "id": format!("{}-export-preview", src.id),
        "seed": 1,
        "durationTicks": src.duration,
        "camera": { "eye": [0, 3.5, 8], "target": [0, 1.2, 0], "fov": 60 },
        "environment": { "sky": [0.08, 0.09, 0.14], "ground": [0.22, 0.24, 0.22] },
        "blocks": [],
        "emitters": emitters,
        "displays": displays,
        "meta": {
            "generatedBy": "studio-fx build（导出预览：只含会被实际播放的内容）",
            "effect": format!("{}:{}@{}", src.namespace, src.id, src.version),
            "notes": [
                "包围盒色块草稿，不是目标预览：模型形状/贴图/镂空均未表达；目标预览请用 studio-fx-preview <交付目录>",
                "粒子寿命/运动为原版近似值，仅供预览",
                "实体位姿按客户端线性插值重建（含生成后首 tick 延迟）",
            ],
            "soundsNotRendered": sounds,
        }
    })
}

fn motion_at(motion: &[(u32, [f64; 3])], t: u32) -> [f64; 3] {
    if t <= motion[0].0 {
        return motion[0].1;
    }
    let last = motion[motion.len() - 1];
    if t >= last.0 {
        return last.1;
    }
    let i = motion.partition_point(|m| m.0 <= t) - 1;
    let (a, b) = (motion[i], motion[i + 1]);
    let u = (t - a.0) as f64 / (b.0 - a.0) as f64;
    [0, 1, 2].map(|k| a.1[k] + (b.1[k] - a.1[k]) * u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::euler_quat;

    #[test]
    fn euler_roundtrip() {
        for e in [[10.0, 20.0, 30.0], [0.0, 90.0, 0.0], [-45.0, 10.0, 170.0], [0.0, 0.0, 0.0]] {
            let q = euler_quat(e);
            let back = quat_to_euler(q);
            let q2 = euler_quat(back);
            assert!(crate::bake::angle_deg(q, q2) < 1e-6, "{e:?} -> {back:?}");
        }
    }
}
