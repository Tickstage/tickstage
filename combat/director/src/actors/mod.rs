//! 模型演员：`archetype: "model"` 真正载入 `.bbmodel`（可选材质轨道 sidecar），按绑定把回放驱动映射成
//! studio-model 的播放层，再由 locator 给出技能挂点。
//!
//! 一切都是 (回放, t) 的纯函数：层的起点只来自 action 起点、技能实例、阶段时刻、死亡/出生时刻与事件 tick，
//! 不跨帧保存状态，所以任意乱序采样、换机位重渲都得到同一姿态。
//!
//! 资产按 (模型, sidecar) 去重：多个实例共享同一份 CPU 模型（`Arc`）与同一组 GPU 贴图。
//!
//! 子模块 [`forge`] 是代码创作 bbmodel 的工具，[`catalog`] 是本仓库原创的示例角色（可逐字节复现）。

pub mod catalog;
pub mod forge;
pub mod paper;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};
use studio_model::{Layer, LoopMode, Model, Playback, Pose, Severity};
use studio_render::Mat4;

use crate::diag::Diags;
use crate::geom::{Part, Unit};
use crate::math::{self, smooth, V3};
use crate::replay::{Event, ReplayIndex};
use crate::rig::{Anchors, Drive};
use crate::visual::{Look, ModelRig, VisualsDoc};

/// 通用挂点名（与 [`Anchors`] 字段一一对应）。
pub const ANCHORS: [&str; 7] = ["hand_r", "hand_l", "head", "eye", "chest", "feet", "overhead"];

/// 一份已载入的模型资产（模型 + 可选 sidecar），按键去重共享。
#[derive(Debug)]
pub struct Asset {
    pub key: String,
    pub model_path: String,
    pub sidecar_path: Option<String>,
    pub model: Model,
    pub model_sha256: String,
    pub sidecar_sha256: Option<String>,
    /// 静止姿态（单位根变换）的包围盒，方块单位、模型局部空间。
    pub rest_min: V3,
    pub rest_max: V3,
    /// 静止 + idle/walk 采样的并集（取景代理与影子用：翅膀、外晕等动起来才展开的部件）。
    pub motion_min: V3,
    pub motion_max: V3,
    pub rest_triangles: usize,
}

impl Asset {
    pub fn load(base: &Path, model_path: &str, sidecar: Option<&str>, diags: &mut Diags, at: &str) -> Result<Asset, String> {
        let full = base.join(model_path);
        let bytes = std::fs::read(&full).map_err(|e| format!("读取模型 {}：{e}", full.display()))?;
        let text = String::from_utf8(bytes.clone()).map_err(|_| format!("模型 {} 不是 UTF-8 文本", full.display()))?;
        let mut model = Model::from_bbmodel_str(&text).map_err(|e| format!("模型 {}：{}", full.display(), e.message))?;
        let mut sidecar_sha256 = None;
        if let Some(sc) = sidecar {
            let sfull = base.join(sc);
            let sb = std::fs::read(&sfull).map_err(|e| format!("读取 sidecar {}：{e}", sfull.display()))?;
            let n = model.apply_material_tracks_str(&String::from_utf8_lossy(&sb)).map_err(|e| format!("sidecar {}：{}", sfull.display(), e.message))?;
            diags.info("actor.sidecar", at, format!("{sc}：套用 {n} 条材质轨道"));
            sidecar_sha256 = Some(crate::session::sha256_hex(&sb));
        }
        for d in &model.diagnostics {
            let msg = format!("{model_path}：{} {}（{}）", d.code, d.message, d.path);
            match d.severity {
                Severity::Info => diags.info("actor.model.diag", at, msg),
                _ => diags.warn("actor.model.diag", at, msg),
            }
        }
        if model.animations.iter().any(|a| a.tracks.iter().any(|t| t.channel(studio_model::ChannelKind::Uv).is_some())) {
            diags.warn("actor.model.uvScroll", at, format!("{model_path} 含 uv_offset 轨道；渲染端采样器为 ClampToEdge，滚动贴图会在边缘拉伸"));
        }
        let geo = model.frame(&Playback::default(), 0.0, studio_model::Mat4::IDENTITY);
        let grow = |g: &studio_model::FrameGeometry, lo: &mut V3, hi: &mut V3| {
            for v in g.batches.iter().flat_map(|b| &b.vertices) {
                for k in 0..3 {
                    lo[k] = lo[k].min(v.position[k]);
                    hi[k] = hi[k].max(v.position[k]);
                }
            }
        };
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        grow(&geo, &mut lo, &mut hi);
        if lo[0] > hi[0] {
            return Err(format!("模型 {model_path} 静止姿态没有任何几何"));
        }
        let (mut mlo, mut mhi) = (lo, hi);
        for name in ["idle", "walk"] {
            let Some(i) = model.animation_index(name) else { continue };
            let len = (model.animations[i].length.max(0.05) as f64) * 20.0;
            for k in 0..8 {
                let pb = Playback { layers: vec![Layer::new(i, 0.0).mode(LoopMode::Loop)], ..Default::default() };
                grow(&model.frame(&pb, len * k as f64 / 8.0, studio_model::Mat4::IDENTITY), &mut mlo, &mut mhi);
            }
        }
        Ok(Asset {
            key: format!("{model_path}|{}", sidecar.unwrap_or("")),
            model_path: model_path.to_string(),
            sidecar_path: sidecar.map(str::to_string),
            rest_triangles: geo.triangle_count(),
            model,
            model_sha256: crate::session::sha256_hex(&bytes),
            sidecar_sha256,
            rest_min: lo,
            rest_max: hi,
            motion_min: mlo,
            motion_max: mhi,
        })
    }

    fn anim_len_ticks(&self, i: usize) -> f64 {
        (self.model.animations[i].length.max(0.05) as f64) * 20.0
    }

    pub fn report(&self) -> Value {
        json!({
            "key": self.key, "model": self.model_path, "modelSha256": self.model_sha256,
            "sidecar": self.sidecar_path, "sidecarSha256": self.sidecar_sha256,
            "bones": self.model.bones.len(), "elements": self.model.elements.len(), "locators": self.model.locators.len(),
            "animations": self.model.animations.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
            "textures": self.model.textures.iter().map(|t| json!([t.name, t.width, t.height])).collect::<Vec<_>>(),
            "restTriangles": self.rest_triangles,
            "restBounds": [self.rest_min, self.rest_max],
            "motionBounds": [self.motion_min, self.motion_max],
        })
    }
}

#[derive(Debug, Clone)]
struct Trigger {
    tick: f64,
    anim: usize,
    key: String,
}

/// 一个演员的模型绑定（解析后）。
#[derive(Debug)]
pub struct ActorModel {
    pub asset: Arc<Asset>,
    pub(crate) paper: Option<paper::Track>,
    pub rig: ModelRig,
    pub scale: f32,
    pub hover: f32,
    locators: [Option<usize>; 7],
    triggers: Vec<Trigger>,
    death: Option<usize>,
    spawn: Option<usize>,
    fp_hide: Vec<usize>,
    roots: Vec<usize>,
    phases: Vec<(String, ResolvedPhase)>,
    first_tick: f64,
}

#[derive(Debug, Default)]
struct ResolvedPhase {
    clips: BTreeMap<String, usize>,
    layers: Vec<usize>,
    enter: Option<usize>,
    show: Vec<usize>,
    hide: Vec<usize>,
}

/// 姿态解析时只读的上下文。
pub struct Ctx<'a> {
    pub ix: &'a ReplayIndex,
    pub vis: &'a VisualsDoc,
}

#[derive(Debug, Clone, PartialEq)]
struct Base {
    anim: usize,
    start: f64,
    since: f64,
    mode: LoopMode,
    speed: f32,
    label: String,
}

/// 一帧的模型姿态与派生量。
pub struct ModelFrame {
    pub pose: Pose,
    pub anchors: Anchors,
    pub presence: f32,
    /// 附加部件（地面阴影）。
    pub parts: Vec<Part>,
    /// 本帧的层（动画名、起点、权重），调试与测试用。
    pub layers: Vec<(String, f64, f32)>,
    pub base: String,
}

fn subject_is_target(kind: &str) -> bool {
    matches!(kind, "hit" | "heal" | "displace" | "status" | "shield")
}

/// 事件键是否命中：`[actor:|target:]type[.sub]`。
fn trigger_matches(key: &str, e: &Event, id: &str) -> bool {
    let (who, k) = match key.split_once(':') {
        Some(("actor", k)) => (Some(false), k),
        Some(("target", k)) => (Some(true), k),
        _ => (None, key),
    };
    let kind_ok = k == e.kind || e.sub_kind().as_deref() == Some(k);
    if !kind_ok {
        return false;
    }
    let tgt = who.unwrap_or_else(|| subject_is_target(&e.kind));
    if tgt {
        e.target.as_deref() == Some(id)
    } else {
        e.actor.as_deref() == Some(id)
    }
}

impl ActorModel {
    /// 解析一个演员的模型绑定；资产按键缓存。失败返回 Err（调用方改画回退外观）。
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(look: &Look, at: &str, base: &Path, cache: &mut HashMap<String, Result<Arc<Asset>, String>>, ix: &ReplayIndex, actor: usize, diags: &mut Diags) -> Result<ActorModel, String> {
        let path = look.model.as_deref().ok_or_else(|| "archetype \"model\" 缺少 model 路径".to_string())?;
        let key = format!("{path}|{}", look.sidecar.as_deref().unwrap_or(""));
        if !cache.contains_key(&key) {
            let r = Asset::load(base, path, look.sidecar.as_deref(), diags, at).map(Arc::new);
            if let Ok(a) = &r {
                diags.info("actor.asset", at, format!("{} sha256={} sidecar={}", a.model_path, a.model_sha256, a.sidecar_sha256.as_deref().unwrap_or("-")));
            }
            cache.insert(key.clone(), r);
        }
        let asset = cache[&key].clone()?;
        let rig = look.rig.clone().unwrap_or_default();
        let m = &asset.model;
        let id = ix.actors()[actor].id.clone();
        let anim = |name: &str, what: &str, diags: &mut Diags| -> Option<usize> {
            let i = m.animation_index(name);
            if i.is_none() {
                diags.warn("actor.anim.missing", format!("{at}.rig.{what}"), format!("模型 {path} 没有动画 \"{name}\"，该映射不生效（按回退链继续）"));
            }
            i
        };
        let bone = |name: &str, what: &str, diags: &mut Diags| -> Option<usize> {
            let i = m.bone_index(name);
            if i.is_none() {
                diags.warn("actor.bone.missing", format!("{at}.rig.{what}"), format!("模型 {path} 没有骨骼 \"{name}\""));
            }
            i
        };
        for (k, v) in rig.clips.iter().chain(&rig.anims).chain(&rig.actions).chain(&rig.abilities) {
            anim(v, k, diags);
        }
        let mut locators = [None; 7];
        let mut derived = Vec::new();
        for (i, name) in ANCHORS.iter().enumerate() {
            let want = rig.locators.get(*name).map(String::as_str).unwrap_or(name);
            locators[i] = m.locator_index(want);
            if locators[i].is_some() {
                continue;
            }
            if rig.locators.contains_key(*name) {
                diags.warn("actor.locator.missing", format!("{at}.rig.locators.{name}"), format!("模型 {path} 没有 locator \"{want}\"，挂点由包围盒推导"));
            } else {
                derived.push(*name);
            }
        }
        if !derived.is_empty() {
            diags.info("actor.locator.derived", at, format!("模型 {path} 没有同名 locator，这些挂点由包围盒推导：{}", derived.join(", ")));
        }
        let mut triggers = Vec::new();
        let mut death = None;
        let mut spawn = None;
        for (k, v) in &rig.events {
            let Some(ai) = anim(v, &format!("events.{k}"), diags) else { continue };
            match k.as_str() {
                "death" => death = Some(ai),
                "spawn" => spawn = Some(ai),
                _ => {
                    for e in ix.events() {
                        if trigger_matches(k, e, &id) {
                            triggers.push(Trigger { tick: e.tick, anim: ai, key: k.clone() });
                        }
                    }
                }
            }
        }
        triggers.sort_by(|a, b| a.tick.total_cmp(&b.tick));
        let mut phases = Vec::new();
        for (k, p) in &rig.phases {
            let mut r = ResolvedPhase::default();
            for (c, v) in &p.clips {
                if let Some(i) = anim(v, &format!("phases.{k}.clips.{c}"), diags) {
                    r.clips.insert(c.clone(), i);
                }
            }
            r.layers = p.layers.iter().filter_map(|v| anim(v, &format!("phases.{k}.layers"), diags)).collect();
            r.enter = p.enter.as_deref().and_then(|v| anim(v, &format!("phases.{k}.enter"), diags));
            r.show = p.show.iter().filter_map(|b| bone(b, &format!("phases.{k}.show"), diags)).collect();
            r.hide = p.hide.iter().filter_map(|b| bone(b, &format!("phases.{k}.hide"), diags)).collect();
            phases.push((k.clone(), r));
        }
        let fp_hide = rig.fp_hide.iter().filter_map(|b| bone(b, "fpHide", diags)).collect();
        let roots = (0..m.bones.len()).filter(|&b| m.bones[b].parent.is_none()).collect();
        let first_tick = ix.first_tick(actor).unwrap_or(0.0);
        Ok(ActorModel { asset, paper: None, rig, scale: look.scale, hover: look.hover, locators, triggers, death, spawn, fp_hide, roots, phases, first_tick })
    }

    fn phase<'s>(&'s self, cx: &Ctx, id: &str, t: f64) -> (Option<&'s ResolvedPhase>, f64) {
        let (n, since) = cx.ix.phase_of(id, t);
        let name = cx.ix.phase_name(id, t);
        let hit = self.phases.iter().find(|(k, _)| *k == n.to_string() || name.as_deref().is_some_and(|nm| nm.eq_ignore_ascii_case(k)));
        (hit.map(|(_, p)| p), if since.is_finite() { since } else { self.first_tick })
    }

    /// 片段/动画名 → 模型动画：阶段覆盖 → `rig.clips` → 同名动画。
    fn find(&self, ph: Option<&ResolvedPhase>, name: &str) -> Option<usize> {
        if let Some(i) = ph.and_then(|p| p.clips.get(name)) {
            return Some(*i);
        }
        let m = &self.asset.model;
        if let Some(i) = self.rig.clips.get(name).and_then(|n| m.animation_index(n)) {
            return Some(i);
        }
        m.animation_index(name)
    }

    fn mk(&self, anim: usize, since: f64, t: f64, d: &Drive, label: String) -> Base {
        let a = &self.asset.model.animations[anim];
        let looping = a.loop_mode == LoopMode::Loop;
        let walk = label.ends_with("walk");
        let start = if walk {
            let stride = self.rig.stride.unwrap_or(1.8).max(0.1) as f64;
            t - (d.travel as f64 / stride) * self.asset.anim_len_ticks(anim)
        } else if looping {
            self.first_tick
        } else {
            since
        };
        Base { anim, start, since, mode: if looping { LoopMode::Loop } else { LoopMode::Hold }, speed: 1.0, label }
    }

    /// 基础层（纯函数）。`log` 记录落空的映射（准备阶段做覆盖检查）。
    fn base(&self, cx: &Ctx, a: usize, t: f64, d: &Drive, mut log: Option<&mut Vec<String>>) -> Option<Base> {
        let id = &cx.ix.actors()[a].id;
        let (ph, _) = self.phase(cx, id, t);
        let mut miss = |what: String| {
            if let Some(l) = log.as_deref_mut() {
                l.push(what);
            }
        };
        if let Some(age) = d.death_age {
            if let Some(i) = self.death.or_else(|| self.find(ph, "dead")) {
                let since = t - age as f64;
                return Some(Base { anim: i, start: since, since, mode: LoopMode::Hold, speed: 1.0, label: "death".into() });
            }
            miss("dead".into());
        }
        if let (Some(i), Some(age)) = (self.spawn, d.spawn_age) {
            if (age as f64) < self.asset.anim_len_ticks(i) {
                let since = t - age as f64;
                return Some(Base { anim: i, start: since, since, mode: LoopMode::Hold, speed: 1.0, label: "spawn".into() });
            }
        }
        if !self.rig.abilities.is_empty() {
            let inst = cx.ix.instances.iter().rev().find(|i| {
                i.actor == *id && i.start <= t && t <= i.end.unwrap_or(i.start + 20.0) + if i.interrupted { 0.0 } else { 8.0 } && self.rig.abilities.contains_key(&i.ability)
            });
            if let Some(inst) = inst {
                let name = &self.rig.abilities[&inst.ability];
                match self.find(ph, name) {
                    Some(i) => return Some(self.mk(i, inst.cast.unwrap_or(inst.start), t, d, format!("ability:{}", inst.ability))),
                    None => miss(format!("ability:{}→{name}", inst.ability)),
                }
            }
        }
        let s = cx.ix.sample(a, t)?;
        if let Some(an) = s.extra.get("anim").and_then(Value::as_str) {
            let mapped = self.rig.anims.get(an).map(String::as_str);
            if let Some(i) = mapped.and_then(|n| self.find(ph, n)).or_else(|| self.asset.model.animation_index(an)) {
                return Some(self.mk(i, s.action_since, t, d, format!("anim:{an}")));
            }
        }
        let act = self.rig.actions.get(s.action).or_else(|| {
            self.rig.actions.iter().filter(|(k, _)| k.ends_with('*') && s.action.starts_with(&k[..k.len() - 1])).max_by_key(|(k, _)| k.len()).map(|(_, v)| v)
        });
        if let Some(i) = act.and_then(|n| self.find(ph, n)) {
            return Some(self.mk(i, s.action_since, t, d, format!("action:{}", s.action)));
        }
        let mut clip = d.clip.clone();
        if clip == "idle" && d.speed > 0.03 {
            clip = "walk".into();
        }
        let since = t - d.clip_age as f64;
        if let Some(i) = self.find(ph, &clip) {
            return Some(self.mk(i, since, t, d, format!("clip:{clip}")));
        }
        miss(clip.clone());
        let fb = self.rig.fallback.as_deref().unwrap_or("idle");
        if let Some(i) = self.find(ph, fb) {
            return Some(self.mk(i, since, t, d, format!("fallback:{fb}←{clip}")));
        }
        miss(fb.into());
        None
    }

    /// 同步模式选中的真实片段帧，便于检查 once 结束、跨快照保持与动作切换。
    pub fn paper_sample(&self, t: f64) -> Option<&paper::Sample> {
        self.paper.as_ref()?.at(t)
    }

    /// 准备阶段的覆盖检查：在给定时刻采样，返回落空的映射。
    pub fn probe(&self, cx: &Ctx, a: usize, t: f64, d: &Drive) -> Vec<String> {
        if self.paper.is_some() {
            return Vec::new();
        }
        let mut log = Vec::new();
        self.base(cx, a, t, d, Some(&mut log));
        log
    }

    /// 根变换：脚底位置 + 悬浮 → 偏航（模型 +Z 为正面）→ 缩放。
    pub fn root(&self, d: &Drive, shrink: f32) -> Mat4 {
        let pos = math::add(d.pos, [0.0, self.hover * self.scale, 0.0]);
        Mat4::translation(pos) * Mat4::rotation_y(d.yaw + self.rig.facing) * Mat4::scale([self.scale * shrink; 3])
    }

    /// 一帧：播放层 → 姿态 → 挂点。`drive_at` 用于回查切换前的状态（交叉淡化），保持纯函数。
    pub fn frame(&self, cx: &Ctx, a: usize, t: f64, d: &Drive, fp: bool, drive_at: &dyn Fn(f64) -> Option<Drive>) -> ModelFrame {
        if let Some(paper) = &self.paper {
            return paper.frame(self, t, d, fp);
        }
        let m = &self.asset.model;
        let id = &cx.ix.actors()[a].id;
        let mut pb = Playback { life_origin_tick: self.first_tick, ..Default::default() };
        let mut layers = Vec::new();
        let mut push = |pb: &mut Playback, l: Layer| {
            layers.push((m.animations[l.animation].name.clone(), l.start_tick, l.weight));
            pb.layers.push(l);
        };
        let base = self.base(cx, a, t, d, None);
        let base_label = base.as_ref().map(|b| b.label.clone()).unwrap_or_else(|| "rest".into());
        if let Some(b) = &base {
            let fade = self.rig.blend_ticks.unwrap_or(4.0).max(0.0) as f64;
            let age = t - b.since;
            let mut w = 1.0;
            if fade > 0.0 && age < fade && b.since > self.first_tick + 0.5 && b.label != "death" {
                let tp = b.since - 0.01;
                if let Some(prev) = drive_at(tp).and_then(|dp| self.base(cx, a, tp, &dp, None)) {
                    if prev.anim != b.anim || (prev.start - b.start).abs() > 1e-6 {
                        w = smooth((age / fade) as f32);
                        push(&mut pb, Layer::new(prev.anim, prev.start).mode(prev.mode).speed(prev.speed).weight(1.0 - w).overriding(false));
                    }
                }
            }
            push(&mut pb, Layer::new(b.anim, b.start).mode(b.mode).speed(b.speed).weight(w).overriding(false));
        }
        let (ph, since) = self.phase(cx, id, t);
        if let Some(p) = ph {
            for &o in &p.layers {
                let mode = if m.animations[o].loop_mode == LoopMode::Loop { LoopMode::Loop } else { LoopMode::Hold };
                push(&mut pb, Layer::new(o, since).mode(mode).overriding(false));
            }
            if let Some(e) = p.enter {
                if t >= since && t < since + self.asset.anim_len_ticks(e) {
                    push(&mut pb, Layer::new(e, since).mode(LoopMode::Once).overriding(false));
                }
            }
            pb.visibility.extend(p.show.iter().map(|&b| (b, true)));
            pb.visibility.extend(p.hide.iter().map(|&b| (b, false)));
        }
        // 事件叠加层：每个键只取最近一次仍在播放的触发。
        let hi = self.triggers.partition_point(|g| g.tick <= t);
        let mut seen: Vec<&str> = Vec::new();
        let ew = self.rig.event_weight.unwrap_or(1.0);
        for g in self.triggers[..hi].iter().rev() {
            if t - g.tick > 200.0 {
                break;
            }
            if seen.contains(&g.key.as_str()) || t >= g.tick + self.asset.anim_len_ticks(g.anim) || d.death_age.is_some() {
                continue;
            }
            seen.push(&g.key);
            push(&mut pb, Layer::new(g.anim, g.tick).mode(LoopMode::Once).weight(ew).overriding(false));
        }
        if fp {
            pb.visibility.extend(self.fp_hide.iter().map(|&b| (b, false)));
        }
        // 受击/治疗闪光与出现/消散。
        let mut presence = 1.0f32;
        if let Some(v) = d.vanish_age {
            presence = 1.0 - smooth(v / 18.0);
        }
        let spawn_in = if self.spawn.is_none() { d.spawn_age.map(|s| smooth(s / 8.0)).unwrap_or(1.0) } else { 1.0 };
        let flash = d.hit_age.map(|h| (1.0 - h / 4.0).max(0.0)).unwrap_or(0.0);
        let heal = d.heal_age.map(|h| (1.0 - h / 8.0).max(0.0)).unwrap_or(0.0);
        if flash > 0.0 || heal > 0.0 || presence < 1.0 {
            let k = 1.0 + 0.9 * flash;
            let tint = [k + 0.1 * heal, k + 0.45 * heal, k + 0.15 * heal, presence.max(0.0)];
            pb.tints.extend(self.roots.iter().map(|&b| (b, tint)));
        }
        let shrink = (presence * spawn_in).max(0.001);
        let root = self.root(d, shrink);
        let pose = m.sample(&pb, t, studio_model::Mat4 { cols: root.cols });
        let anchors = self.anchors(&pose, d, shrink);
        let mut parts = Vec::new();
        let ext = [(self.asset.motion_max[0] - self.asset.motion_min[0]) * 0.5, (self.asset.motion_max[2] - self.asset.motion_min[2]) * 0.5];
        let sr = (ext[0].max(ext[1]) * self.scale * 0.75).max(0.3) * shrink;
        let ground = [d.pos[0], d.pos[1] + 0.03, d.pos[2]];
        parts.push(Part::new(Unit::Disc, crate::geom::trs(ground, [0.0; 3], [sr, 1.0, sr]), [0.0, 0.0, 0.0]).alpha(0.4 * presence));
        ModelFrame { pose, anchors, presence, parts, layers, base: base_label }
    }

    fn anchors(&self, pose: &Pose, d: &Drive, shrink: f32) -> Anchors {
        let m = &self.asset.model;
        let root = self.root(d, shrink);
        let (lo, hi) = (self.asset.rest_min, self.asset.rest_max);
        let c_local = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
        let r_local = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let center = root.transform_point(c_local);
        let top = root.transform_point([c_local[0], hi[1], c_local[2]]);
        let fwd = math::yaw_forward(d.yaw + self.rig.facing);
        // 面向 +Z 时右手在 -X（与 Minecraft 实体一致）。
        let right = [-fwd[2], 0.0, fwd[0]];
        let s = self.scale * shrink;
        let derive = |i: usize| -> V3 {
            match ANCHORS[i] {
                "hand_r" => math::add(center, math::add(math::mul(right, (hi[0] - lo[0]) * 0.5 * s), math::mul(fwd, 0.3 * s))),
                "hand_l" => math::add(center, math::add(math::mul(right, -(hi[0] - lo[0]) * 0.5 * s), math::mul(fwd, 0.3 * s))),
                "head" | "eye" => math::sub(top, [0.0, 0.25 * s, 0.0]),
                "chest" => center,
                "feet" => d.pos,
                _ => math::add(top, [0.0, 0.35, 0.0]),
            }
        };
        let mut p = [[0.0f32; 3]; 7];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = self.locators[i].map(|li| pose.locator(m, li).position).unwrap_or_else(|| derive(i));
        }
        Anchors {
            hand_r: p[0],
            hand_l: p[1],
            head: p[2],
            eye: p[3],
            chest: p[4],
            feet: p[5],
            overhead: p[6],
            forward: fwd,
            center,
            radius: r_local * s,
        }
    }

    /// 镜头取景用的代理外观：镜头层只认内建原型的体型表，这里用同中心、同半径的内建原型代替。
    pub fn camera_proxy(&self, look: &Look) -> Look {
        let (lo, hi) = (self.asset.motion_min, self.asset.motion_max);
        let s = self.scale;
        let c = ((lo[1] + hi[1]) * 0.5 + self.hover) * s;
        let r = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() * s;
        let eye = self.locators[3].or(self.locators[2]).map(|li| {
            let pose = self.asset.model.sample(&Playback::default(), 0.0, studio_model::Mat4::IDENTITY);
            pose.locator(&self.asset.model, li).position[1] + self.hover
        });
        let mut p = Look { tag_color: look.tag_color, palette: look.palette.clone(), ..Look::default() };
        if c / r.max(1e-3) >= 1.1 {
            // colossus：中心 (hover+3.1)·scale，半径 3.9·scale。
            p.archetype = "colossus".into();
            p.scale = r / 3.9;
            p.hover = (c / p.scale - 3.1).max(1.2);
        } else {
            // humanoid：中心 1.0·scale，半径 1.1·scale。
            p.archetype = "humanoid".into();
            p.scale = r / 1.1;
        }
        p.eye_height = Some(eye.map(|e| e * s).unwrap_or(c) / p.scale);
        p
    }

    /// 挂点（ANCHORS 中的名字）绑定到的模型 locator 下标；无则由包围盒推导。
    pub fn anchor_locator(&self, anchor: &str) -> Option<usize> {
        ANCHORS.iter().position(|a| *a == anchor).and_then(|i| self.locators[i])
    }
}
