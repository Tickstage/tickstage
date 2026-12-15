//! `kind: "model"`：Blockbench `.bbmodel` 动态模型（studio-model）。
//!
//! 两种驱动：
//! - `play`：通用关键帧播放，`[{animation, startTick, mode, speed, weight}]`，任意 bbmodel 可用；
//! - `director: {kind: "prism-ward", events}`：studio-model 内置的护盾导演（展开、跟随、受击、消散、清场），
//!   事件脚本格式见 docs/model.md §2.5。
//!
//! 每帧输出世界空间三角形批次（层空间），第 i 个非空批次写进本层动态扩展网格池的第 i 个网格
//! （`update_ext_mesh` 原地更新，容量不够才扩容，`release` 时释放）。材质按模型语义映射：
//! `double_sided=false` → 背面剔除（studio-model 已对镜像骨骼翻转绕序，输出恒为逆时针正面），
//! Opaque/Cutout → 不透明 cutout 写深度，Translucent/Additive → 不写深度、`DrawPhase::Interleaved`
//! （与 core 粒子、物品半透明批次、choreography 半透明方块一起按相机空间深度从远到近），
//! 受光与旧网格路径相同（fullbright → emissive 1）。UV 滚动批次（`uv_wrap`）在 Clamp 采样器上用
//! 2×2 平铺纹理 + 逐三角形整数平移精确模拟 Repeat 寻址。

use serde_json::{json, Value};
use studio_core::{Frame as CoreFrame, Scene};
use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
use studio_model::{Blend, DrawBatch, FrameGeometry, Layer, LoopMode, Model, Playback, Severity};
use studio_render::{
    CullMode, DrawPhase, ExtDraw, ExtFrame, ExtMaterial, ExtMeshData, ExtMeshId,
    Frame as RenderFrame, Renderer, Shading, TextureId,
};

use super::{check_span, limit, report_base, unrendered, Common, Ctx, Fields, NoticeSet};
use crate::adapter::FrameLayer;
use crate::diag::Notice;

const FIELDS: &[&str] = &["model", "play", "director"];
const FIDELITY: &[&str] = &[
    "扩展网格（动态网格池原地更新）：double_sided=false 的批次剔除背面（逆时针为正面，镜像骨骼已由 studio-model 翻转绕序，仍显示正面），double_sided=true 双面；stats.singleSidedBatches 为单帧剔除背面的批次峰值",
    "Opaque/Cutout 写深度（alpha<0.1 丢弃）；Translucent/Additive 不写深度，与 core 粒子、物品半透明批次、choreography 半透明方块一起按批次包围盒中心的相机空间深度从远到近排序（DrawPhase::Interleaved），批次内部三角形不排序（见 limits）",
    "UV 滚动批次用 2×2 平铺纹理模拟 Repeat 寻址（与 Repeat 采样器逐纹素一致）；序列帧取 studio-model 给出的当前帧",
    "受光与旧网格路径相同（方向光 + 环境光的平面着色，fullbright 贴图全亮）",
];

enum Driver {
    Play(Playback),
    Ward { script: WardScript },
}

pub struct ModelLayer {
    c: Common,
    model: Model,
    driver: Driver,
    acknowledged: Vec<String>,
    pending: Option<FrameGeometry>,
    /// 槽 → (原纹理, 2×2 平铺纹理)，按需创建。
    textures: Vec<(Option<TextureId>, Option<TextureId>)>,
    /// 动态扩展网格池：第 i 个非空批次写进第 i 个网格。只增不减，`release` 时释放。
    pool: Vec<ExtMeshId>,
    scratch: ExtMeshData,
    notices: NoticeSet,
    last_tick: Option<f64>,
    frames_active: u32,
    peak_triangles: usize,
    peak_batches: usize,
    peak_single_sided: usize,
    peak_sorted: usize,
    /// 动态网格池的最大长度（release 后池清空，报告仍可读）。
    peak_pool: usize,
    cues_fired: u32,
}

fn parse_mode(s: &str) -> Option<LoopMode> {
    match s {
        "once" => Some(LoopMode::Once),
        "hold" => Some(LoopMode::Hold),
        "loop" => Some(LoopMode::Loop),
        _ => None,
    }
}

pub fn build(ctx: &mut Ctx, c: &Common, f: &Fields) -> Option<Box<dyn FrameLayer>> {
    f.deny_unknown(ctx, FIELDS);
    let rel = f.str(ctx, "model", true)?;
    let (_, bytes) = ctx.file(c, "model", &rel)?;
    let text = String::from_utf8_lossy(&bytes);
    let model = match Model::from_bbmodel_str(&text) {
        Ok(m) => m,
        Err(e) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.model", c.path),
                e.to_string(),
            );
            return None;
        }
    };
    let mut acknowledged = Vec::new();
    for d in &model.diagnostics {
        let code = format!("model.{}", d.code);
        let msg = format!("{}: {}", d.path, d.message);
        match d.severity {
            Severity::Error => ctx.warn(&code, &c.path, msg),
            Severity::Warning => {
                unrendered(ctx, c, "approximations", &code, msg, &mut acknowledged)
            }
            Severity::Info => acknowledged.push(format!("info {code}: {msg}")),
        }
    }

    let driver = match (f.has("play"), f.has("director")) {
        (true, true) | (false, false) => {
            ctx.error(
                "layer_bad_value",
                &c.path,
                "model 轨道需要 play 或 director 之一",
            );
            return None;
        }
        (true, false) => {
            let Some(items) = f.map.get("play").and_then(Value::as_array) else {
                ctx.error(
                    "layer_bad_type",
                    &format!("{}.play", c.path),
                    "play 应为数组",
                );
                return None;
            };
            let mut layers = Vec::new();
            for (i, it) in items.iter().enumerate() {
                let path = format!("{}.play[{i}]", c.path);
                let Some(map) = it.as_object() else {
                    ctx.error("layer_bad_type", &path, "应为对象");
                    continue;
                };
                let pf = Fields {
                    map,
                    path: path.clone(),
                };
                for k in map.keys() {
                    if ![
                        "animation",
                        "startTick",
                        "mode",
                        "speed",
                        "weight",
                        "stopTick",
                    ]
                    .contains(&k.as_str())
                    {
                        ctx.error(
                            "layer_unknown_field",
                            &format!("{path}.{k}"),
                            format!("play 项不认识字段 {k}"),
                        );
                    }
                }
                let Some(name) = pf.str(ctx, "animation", true) else {
                    continue;
                };
                let Some(idx) = model.animation_index(&name) else {
                    ctx.error(
                        "layer_bad_value",
                        &format!("{path}.animation"),
                        format!("模型没有动画 {name:?}"),
                    );
                    continue;
                };
                let mut l = Layer::new(idx, pf.num(ctx, "startTick").unwrap_or(0.0));
                if let Some(m) = pf.str(ctx, "mode", false) {
                    match parse_mode(&m) {
                        Some(m) => l = l.mode(m),
                        None => ctx.error(
                            "layer_bad_value",
                            &format!("{path}.mode"),
                            "mode 应为 once / hold / loop",
                        ),
                    }
                }
                if let Some(s) = pf.num(ctx, "speed") {
                    l = l.speed(s as f32);
                }
                if let Some(w) = pf.num(ctx, "weight") {
                    l = l.weight(w as f32);
                }
                if let Some(t) = pf.num(ctx, "stopTick") {
                    l = l.stop_at(t);
                }
                layers.push(l);
            }
            let events: usize = layers
                .iter()
                .map(|l| model.animations[l.animation].events.len())
                .sum();
            if events > 0 {
                unrendered(
                    ctx,
                    c,
                    "cues",
                    "model_cues_unrendered",
                    format!(
                        "所播动画含 {events} 个 effects 关键帧（粒子/声音提示），本渲染不生成它们"
                    ),
                    &mut acknowledged,
                );
            }
            Driver::Play(Playback {
                layers,
                life_origin_tick: 0.0,
                ..Default::default()
            })
        }
        (false, true) => {
            let Some(map) = f.map.get("director").and_then(Value::as_object) else {
                ctx.error(
                    "layer_bad_type",
                    &format!("{}.director", c.path),
                    "director 应为对象",
                );
                return None;
            };
            let df = Fields {
                map,
                path: format!("{}.director", c.path),
            };
            for k in map.keys() {
                if !["kind", "events"].contains(&k.as_str()) {
                    ctx.error(
                        "layer_unknown_field",
                        &format!("{}.director.{k}", c.path),
                        format!("director 不认识字段 {k}"),
                    );
                }
            }
            let kind = df.str(ctx, "kind", true)?;
            if kind != "prism-ward" {
                ctx.error(
                    "layer_bad_value",
                    &format!("{}.director.kind", c.path),
                    format!("未知导演 {kind:?}（可用：prism-ward）"),
                );
                return None;
            }
            let ev = df.str(ctx, "events", true)?;
            let (_, bytes) = ctx.file(c, "director.events", &ev)?;
            let script = match WardScript::parse(&String::from_utf8_lossy(&bytes)) {
                Ok(s) => s,
                Err(e) => {
                    ctx.error(
                        "layer_resource_invalid",
                        &format!("{}.director.events", c.path),
                        e,
                    );
                    return None;
                }
            };
            if let Err(e) = WardDirector::new(&model, script.events.clone(), WardTiming::default())
            {
                ctx.error("layer_resource_invalid", &format!("{}.director", c.path), e);
                return None;
            }
            let events: usize = model.animations.iter().map(|a| a.events.len()).sum();
            if events > 0 {
                unrendered(
                    ctx,
                    c,
                    "cues",
                    "model_cues_unrendered",
                    format!("模型动画含 {events} 个 effects 关键帧（粒子/声音提示，如碎裂火花），本渲染不生成它们"),
                    &mut acknowledged,
                );
            }
            check_span(ctx, c, f64::from(script.duration_ticks));
            Driver::Ward { script }
        }
    };
    let interpolated: Vec<String> = model
        .textures
        .iter()
        .filter(|t| t.frame_interpolate && t.frames > 1)
        .map(|t| t.name.clone())
        .collect();
    if !interpolated.is_empty() {
        unrendered(
            ctx,
            c,
            "approximations",
            "model_frame_interpolation_unrendered",
            format!(
                "序列帧贴图 {} 声明了 frame_interpolate，本渲染不做帧间混合，按当前帧整帧切换",
                interpolated.join(", ")
            ),
            &mut acknowledged,
        );
    }
    let slots = model.textures.len();
    Some(Box::new(ModelLayer {
        c: c.clone(),
        model,
        driver,
        acknowledged,
        pending: None,
        textures: vec![(None, None); slots],
        pool: Vec::new(),
        scratch: ExtMeshData::new(),
        notices: NoticeSet::default(),
        last_tick: None,
        frames_active: 0,
        peak_triangles: 0,
        peak_batches: 0,
        peak_single_sided: 0,
        peak_sorted: 0,
        peak_pool: 0,
        cues_fired: 0,
    }))
}

/// 模型材质 → 扩展材质（剔除按 `double_sided`，受光与旧网格路径一致）。
fn material(blend: Blend, fullbright: bool, double_sided: bool) -> ExtMaterial {
    let base = match blend {
        Blend::Opaque | Blend::Cutout => ExtMaterial::opaque(),
        Blend::Translucent => ExtMaterial::alpha().with_phase(DrawPhase::Interleaved),
        Blend::Additive => ExtMaterial::additive().with_phase(DrawPhase::Interleaved),
    };
    base.with_shading(Shading::Lit)
        .with_emissive(if fullbright { 1.0 } else { 0.0 })
        .with_cull(if double_sided {
            CullMode::None
        } else {
            CullMode::Back
        })
}

impl ModelLayer {
    fn texture(
        &mut self,
        r: &mut Renderer,
        slot: usize,
        tiled: bool,
    ) -> Result<Option<TextureId>, String> {
        let Some(t) = self.model.textures.get(slot) else {
            return Ok(None);
        };
        let Some(px) = t.rgba.as_ref() else {
            return Ok(None);
        };
        let (w, h) = (t.width, t.height);
        let entry = &mut self.textures[slot];
        let cell = if tiled { &mut entry.1 } else { &mut entry.0 };
        if let Some(id) = cell {
            return Ok(Some(*id));
        }
        let id = if tiled {
            let (tw, th) = (w * 2, h * 2);
            let mut out = vec![0u8; (tw * th * 4) as usize];
            for y in 0..th {
                for x in 0..tw {
                    let s = (((y % h) * w + (x % w)) * 4) as usize;
                    let d = ((y * tw + x) * 4) as usize;
                    out[d..d + 4].copy_from_slice(&px[s..s + 4]);
                }
            }
            r.create_texture(tw, th, &out)
        } else {
            r.create_texture(w, h, px)
        }
        .map_err(|e| e.to_string())?;
        *cell = Some(id);
        Ok(Some(id))
    }
}

/// Repeat 寻址模拟：去索引后每个三角形的 UV 平移整数个周期使最小值落在 [0,1)，再除以 2 映射到 2×2 平铺纹理。
/// 返回跨度超过一个周期（无法精确模拟）的三角形数。
fn wrap_uvs(
    b: &DrawBatch,
    positions: &mut Vec<[f32; 3]>,
    uvs: &mut Vec<[f32; 2]>,
    indices: &mut Vec<u32>,
) -> usize {
    let mut overflow = 0;
    for tri in b.indices.chunks_exact(3) {
        let v = [tri[0], tri[1], tri[2]].map(|i| b.vertices[i as usize]);
        let su = v
            .iter()
            .map(|x| x.uv[0])
            .fold(f32::INFINITY, f32::min)
            .floor();
        let sv = v
            .iter()
            .map(|x| x.uv[1])
            .fold(f32::INFINITY, f32::min)
            .floor();
        let base = positions.len() as u32;
        for x in v {
            let (u, w): (f32, f32) = (x.uv[0] - su, x.uv[1] - sv);
            if u > 2.0 + 1e-4 || w > 2.0 + 1e-4 {
                overflow += 1;
            }
            positions.push(x.position);
            uvs.push([u.min(2.0) * 0.5, w.min(2.0) * 0.5]);
        }
        indices.extend([base, base + 1, base + 2]);
    }
    overflow
}

impl FrameLayer for ModelLayer {
    fn name(&self) -> &str {
        &self.c.id
    }

    fn contribute(
        &mut self,
        _scene: &Scene,
        frame: &CoreFrame,
        _out: &mut RenderFrame,
    ) -> Result<(), String> {
        let Some(t) = self.c.local_tick(frame.tick) else {
            self.pending = None;
            return Ok(());
        };
        let geom = match &self.driver {
            Driver::Play(pb) => self.model.frame(pb, t, studio_model::Mat4::IDENTITY),
            Driver::Ward { script } => {
                let dir =
                    WardDirector::new(&self.model, script.events.clone(), WardTiming::default())?;
                let anchor = |x: f64| script.owner_position(x);
                if let Some(prev) = self.last_tick.filter(|p| *p < t) {
                    self.cues_fired += dir.effects_between(prev, t, &anchor).len() as u32;
                } else if self.last_tick.is_none() {
                    self.cues_fired += dir.effects_between(-1.0, t, &anchor).len() as u32;
                }
                dir.frame(t, &anchor).geometry
            }
        };
        self.last_tick = Some(t);
        self.pending = Some(geom);
        Ok(())
    }

    fn upload(&mut self, _r: &mut Renderer, _out: &mut RenderFrame) -> Result<(), String> {
        Err("model 轨道只能经扩展路径（upload_ext）渲染".into())
    }

    fn upload_ext(
        &mut self,
        r: &mut Renderer,
        _out: &mut RenderFrame,
        ext: &mut ExtFrame,
    ) -> Result<(), String> {
        let Some(geom) = self.pending.take() else {
            return Ok(());
        };
        if geom.batches.is_empty() {
            return Ok(());
        }
        let place = self.c.matrix();
        let (mut tris, mut used, mut single, mut sorted) = (0, 0, 0, 0);
        for b in &geom.batches {
            if b.indices.is_empty() {
                continue;
            }
            tris += b.indices.len() / 3;
            let wrap = b.uv_wrap && b.material.texture.is_some();
            let d = &mut self.scratch;
            d.clear();
            if wrap {
                let overflow = wrap_uvs(b, &mut d.positions, &mut d.uvs, &mut d.indices);
                if overflow > 0 {
                    self.notices.push(Notice::new(
                        "model_uv_wrap_span",
                        &self.c.path,
                        "有三角形的 UV 跨度超过一个贴图周期，Repeat 模拟在该处被夹紧".into(),
                    ));
                }
            } else {
                d.positions.extend(b.vertices.iter().map(|v| v.position));
                d.uvs.extend(b.vertices.iter().map(|v| v.uv));
                d.indices.extend_from_slice(&b.indices);
            }
            if used == self.pool.len() {
                let id = r
                    .create_ext_mesh(&ExtMeshData::new())
                    .map_err(|e| e.to_string())?;
                self.pool.push(id);
                self.peak_pool = self.peak_pool.max(self.pool.len());
            }
            let mesh = self.pool[used];
            used += 1;
            r.update_ext_mesh(mesh, &self.scratch)
                .map_err(|e| e.to_string())?;
            let texture = match b.material.texture {
                Some(slot) => self.texture(r, slot, wrap)?,
                None => None,
            };
            let k = &b.material;
            if !k.double_sided {
                single += 1;
            }
            if matches!(k.blend, Blend::Translucent | Blend::Additive) {
                sorted += 1;
            }
            let mut draw = ExtDraw::new(mesh, place, material(k.blend, k.fullbright, k.double_sided))
                .with_color(b.color);
            if let Some(t) = texture {
                draw = draw.with_texture(t);
            }
            ext.draws.push(draw);
        }
        self.frames_active += 1;
        self.peak_triangles = self.peak_triangles.max(tris);
        self.peak_batches = self.peak_batches.max(geom.batches.len());
        self.peak_single_sided = self.peak_single_sided.max(single);
        self.peak_sorted = self.peak_sorted.max(sorted);
        Ok(())
    }

    fn ext_materials(&self) -> Vec<ExtMaterial> {
        let mut out = Vec::new();
        for blend in [Blend::Opaque, Blend::Translucent, Blend::Additive] {
            for double_sided in [false, true] {
                out.push(material(blend, false, double_sided));
            }
        }
        out
    }

    fn release(&mut self, r: &mut Renderer) {
        self.pending = None;
        for id in self.pool.drain(..) {
            let _ = r.remove_ext_mesh(id);
        }
        for (a, b) in self.textures.iter_mut() {
            for id in [a.take(), b.take()].into_iter().flatten() {
                let _ = r.remove_texture(id);
            }
        }
    }

    fn notices(&self) -> Vec<Notice> {
        self.notices.list()
    }

    fn report(&self) -> Value {
        let driver = match &self.driver {
            Driver::Play(pb) => json!({
                "kind": "play",
                "animations": pb.layers.iter().map(|l| self.model.animations[l.animation].name.clone()).collect::<Vec<_>>(),
            }),
            Driver::Ward { script } => json!({
                "kind": "prism-ward", "events": script.events.len(), "durationTicks": script.duration_ticks,
            }),
        };
        let mut v = report_base(
            &self.c,
            FIDELITY,
            &self.acknowledged,
            json!({
                "driver": driver,
                "bones": self.model.bones.len(),
                "elements": self.model.elements.len(),
                "textures": self.model.textures.len(),
                "framesActive": self.frames_active,
                "peakTriangles": self.peak_triangles,
                "peakBatches": self.peak_batches,
                "singleSidedBatches": self.peak_single_sided,
                "peakSortedBatches": self.peak_sorted,
                "dynamicMeshPool": self.peak_pool,
                "cuesFired": self.cues_fired,
            }),
        );
        let mut limits = Vec::new();
        if self.peak_sorted > 0 {
            limits.push(limit(
                "translucent_center_sort",
                "半透明 / 加色批次以包围盒中心的相机空间深度为排序键：相交、互相包裹或跨度很大的批次与其他半透明内容之间可能次序不对",
            ));
            limits.push(limit(
                "translucent_batch_unsorted",
                "同一半透明批次内部的三角形按生成顺序绘制、不逐三角形排序；同批次自身重叠处的前后可能不对",
            ));
        }
        v["limits"] = json!(limits);
        v
    }
}
