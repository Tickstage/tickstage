//! `kind: "item-fx"`：资源包 + ItemDisplay 时间线，逐 tick 换真实物品模型（studio-item-fx）。
//!
//! GPU 接线复用 `crates/render/examples/fx_wiring/item.rs`（[`super::fx_item`]）：`MeshBatch` 按
//! (模型, 批次) 只上传一次为扩展网格（UV 原样）；实例矩阵 = 层矩阵 · `model_to_world`；
//! Cutout → 不透明 cutout（写深度）、Translucent → Alpha（不写深度，`DrawPhase::Interleaved`：与旧帧 Alpha 内容
//! 和 model 半透明批次一起按包围盒中心的相机空间深度从远到近排序）；
//! `shade` → 受光 / 不受光；颜色 = tints × 光照系数；动画纹理按帧 `update_texture`；
//! 剔除由 `cull` 选择（默认 `back`，与原版物品渲染一致）。

use serde_json::{json, Value};
use studio_core::{Frame as CoreFrame, Scene};
use studio_item_fx as fx;
use studio_render::{CullMode, DrawPhase, ExtFrame, ExtMaterial, Frame as RenderFrame, Renderer};

use super::fx_item::{ItemCull, ItemFxBridge};
use super::{check_span, limit, report_base, unrendered, Common, Ctx, Fields, NoticeSet};
use crate::adapter::FrameLayer;
use crate::diag::Notice;

const FIELDS: &[&str] = &["pack", "timeline", "daylight", "cull", "groundTexture"];
const FIDELITY_BACK: &[&str] = &[
    "扩展网格：背面剔除（逆时针为正面，负缩放按里朝外，与原版一致）",
    SORT_NOTE,
    "light_emission 只计入光照系数，不另加发光（与原版一致）",
];
const FIDELITY_NONE: &[&str] = &[
    "扩展网格：cull=none 按双面绘制（作者选择，与原版不同：单面面片背面可见，半透明面可能叠加两次）",
    SORT_NOTE,
    "light_emission 只计入光照系数，不另加发光（与原版一致）",
];
const SORT_NOTE: &str = "半透明批次不写深度，与 core 粒子、model 半透明/加色批次、choreography 半透明方块一起按包围盒中心的相机空间深度从远到近排序（DrawPhase::Interleaved）；以中心为键，相交或互相包裹的物体、批次内部三角形不逐像素排序（limits: translucent_center_sort）；spatial-fx 贴花与光带按 sort_order 画在这一序列之前";
/// Interleaved 阶段里 `order` 是主键，旧帧内容视为 0；物品取 0 才与它们按深度混排。
const ITEM_ORDER: i32 = 0;

pub struct ItemFxLayer {
    c: Common,
    lib: fx::AssetLibrary,
    tile: Option<studio_render::Image>,
    tile_texture: Option<studio_render::TextureId>,
    timeline: fx::Timeline,
    light: Option<studio_model::light::LightTable>,
    columns: crate::lighting::Columns,
    acknowledged: Vec<String>,
    pending: Option<fx::FrameData>,
    bridge: ItemFxBridge,
    notices: NoticeSet,
    frames_active: u32,
    peak_entities: usize,
    peak_draws: usize,
    models_seen: Vec<String>,
}

pub fn build(ctx: &mut Ctx, c: &Common, f: &Fields) -> Option<Box<dyn FrameLayer>> {
    f.deny_unknown(ctx, FIELDS);
    let pack = f.str(ctx, "pack", true);
    let tl = f.str(ctx, "timeline", true);
    let daylight = f.num(ctx, "daylight");
    let cull = match f.str(ctx, "cull", false).as_deref() {
        None | Some("back") => ItemCull::Back,
        Some("none") => ItemCull::None,
        Some(other) => {
            ctx.error(
                "layer_bad_value",
                &format!("{}.cull", c.path),
                format!(
                    "cull 只能是 \"back\"（默认，原版背面剔除）或 \"none\"（双面），得到 {other:?}"
                ),
            );
            ItemCull::Back
        }
    };
    let pack = ctx.dir(c, "pack", &pack?)?;
    let (tl_path, _) = ctx.file(c, "timeline", &tl?)?;
    let mut lib = match fx::AssetLibrary::open(&pack) {
        Ok(l) => l,
        Err(d) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.pack", c.path),
                d.to_string(),
            );
            return None;
        }
    };
    let mut tile = None;
    if let Some(id) = f
        .str(ctx, "groundTexture", false)
        .filter(|_| ctx.scene.environment.ground_half_extent != Some(0.))
    {
        let read = || -> Result<studio_render::Image, String> {
            let location = fx::ResourceLocation::parse(&id)?;
            let bytes = lib
                .pack()
                .read(fx::pack::AssetKind::Texture, &location)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("未找到场地贴图 {id}"))?;
            let image = studio_render::Image::read_png(&bytes[..]).map_err(|e| e.to_string())?;
            if image.width != image.height {
                return Err("场地方块需要正方形贴图".into());
            }
            Ok(image)
        };
        match read() {
            Ok(image) => tile = Some(image),
            Err(e) => {
                ctx.error("layer_resource_invalid", &f.at("groundTexture"), e);
                return None;
            }
        }
    }
    let spec = match fx::Timeline::load_spec(&tl_path) {
        Ok(s) => s,
        Err(d) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.timeline", c.path),
                d.to_string(),
            );
            return None;
        }
    };
    let mut timeline = match fx::Timeline::compile(&spec, &mut lib) {
        Ok(t) => t,
        Err(ds) => {
            for d in ds {
                ctx.error(
                    "layer_resource_invalid",
                    &format!("{}.timeline", c.path),
                    d.to_string(),
                );
            }
            return None;
        }
    };
    if let Some(d) = daylight {
        timeline.daylight = d.clamp(0.0, 1.0) as f32;
    }
    let mut acknowledged = Vec::new();
    let diags: Vec<fx::Diagnostic> = lib
        .diagnostics()
        .iter()
        .chain(timeline.diagnostics())
        .cloned()
        .collect();
    for d in diags {
        let code = serde_json::to_value(d.code)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        match d.severity {
            // Error = 与真客户端显示不同（缺失资源以紫黑占位）：属于缺层，进警告。
            fx::Severity::Error => ctx.warn(
                &format!("item_fx.{code}"),
                &c.path,
                format!("{}: {}", d.subject, d.message),
            ),
            fx::Severity::Warning => unrendered(
                ctx,
                c,
                "approximations",
                &format!("item_fx.{code}"),
                format!("{}: {}", d.subject, d.message),
                &mut acknowledged,
            ),
            fx::Severity::Info => {
                acknowledged.push(format!("info item_fx.{code}: {}: {}", d.subject, d.message))
            }
        }
    }
    check_span(ctx, c, timeline.duration_ticks() as f64);
    let mut bridge = ItemFxBridge::new();
    bridge.cull = cull;
    bridge.world = c.matrix();
    bridge.order = ITEM_ORDER;
    bridge.translucent_phase = DrawPhase::Interleaved;
    Some(Box::new(ItemFxLayer {
        c: c.clone(),
        tile,
        tile_texture: None,
        lib,
        timeline,
        columns: crate::lighting::Columns::new(ctx.scene),
        light: (ctx.scene.environment.time_of_day.is_some()
            || ctx.scene.blocks.iter().any(|b| b.light_emission.is_some()))
        .then(|| crate::lighting::sun(ctx.scene).table()),
        acknowledged,
        pending: None,
        bridge,
        notices: NoticeSet::default(),
        frames_active: 0,
        peak_entities: 0,
        peak_draws: 0,
        models_seen: Vec::new(),
    }))
}

impl FrameLayer for ItemFxLayer {
    fn name(&self) -> &str {
        &self.c.id
    }

    fn contribute(
        &mut self,
        _scene: &Scene,
        frame: &CoreFrame,
        _out: &mut RenderFrame,
    ) -> Result<(), String> {
        self.pending = self.c.local_tick(frame.tick).map(|t| {
            self.timeline
                .sample_with_light(&self.lib, fx::TickTime::from_ticks(t), |p| {
                    self.columns.at(self.bridge.world.transform_point(p))
                })
        });
        Ok(())
    }

    fn upload(&mut self, _r: &mut Renderer, _out: &mut RenderFrame) -> Result<(), String> {
        Err("item-fx 轨道只能经扩展路径（upload_ext）渲染".into())
    }

    fn upload_ext(
        &mut self,
        r: &mut Renderer,
        out: &mut RenderFrame,
        ext: &mut ExtFrame,
    ) -> Result<(), String> {
        let Some(data) = self.pending.take() else {
            return Ok(());
        };
        if let (Some(img), Some(floor)) = (&self.tile, out.cubes.first_mut()) {
            let handle = match self.tile_texture {
                Some(t) => t,
                None => {
                    let id = r
                        .create_mipped_texture(img.width, img.height, &img.data)
                        .map_err(|e| e.to_string())?;
                    self.tile_texture = Some(id);
                    id
                }
            };
            floor.surface = studio_render::Surface::Tiled;
            floor.texture = Some(handle);
            floor.color = [1.; 4];
        }
        let mut draws = 0;
        for e in &data.entities {
            for layer in &e.layers {
                let model = layer.model_id.to_string();
                if !self.models_seen.contains(&model) {
                    self.models_seen.push(model);
                }
                draws += layer.draws.len();
            }
        }
        if let Some(table) = &self.light {
            self.bridge
                .append_with_light(r, &self.lib, &data, ext, Some(&|b, s| table.get(b, s)))
        } else {
            self.bridge.append(r, &self.lib, &data, ext)
        }
        .map_err(|e| e.to_string())?;
        if !data.entities.is_empty() {
            self.frames_active += 1;
        }
        self.peak_entities = self.peak_entities.max(data.entities.len());
        self.peak_draws = self.peak_draws.max(draws);
        Ok(())
    }

    fn ext_materials(&self) -> Vec<ExtMaterial> {
        let cull = match self.bridge.cull {
            ItemCull::Back => CullMode::Back,
            ItemCull::None => CullMode::None,
        };
        let mut trans = ExtMaterial::alpha()
            .sorted_by_depth(true)
            .with_phase(DrawPhase::Interleaved)
            .with_cull(cull);
        if self.light.is_some() {
            trans = trans.with_depth(true, true).with_alpha_cutoff(0.1);
        }
        vec![ExtMaterial::opaque().with_cull(cull), trans]
    }

    fn release(&mut self, r: &mut Renderer) {
        self.pending = None;
        if let Some(texture) = self.tile_texture.take() {
            let _ = r.remove_texture(texture);
        }
        if self.bridge.clear(r).is_err() {
            // 句柄已不在渲染器里（渲染器被替换）：缓存作废，之后按需重新上传。
            let b = &self.bridge;
            let (cull, world, order, phase) = (b.cull, b.world, b.order, b.translucent_phase);
            self.bridge = ItemFxBridge::new();
            self.bridge.cull = cull;
            self.bridge.world = world;
            self.bridge.order = order;
            self.bridge.translucent_phase = phase;
        }
    }

    fn notices(&self) -> Vec<Notice> {
        // 采样期间新出现的 Error 级诊断（构建时已报的会被上层去重）。
        let mut set = self.notices.clone();
        for d in self.lib.diagnostics() {
            if d.severity == fx::Severity::Error {
                let code = serde_json::to_value(d.code)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                set.push(Notice::new(
                    &format!("item_fx.{code}"),
                    &self.c.path,
                    format!("{}: {}", d.subject, d.message),
                ));
            }
        }
        set.list()
    }

    fn report(&self) -> Value {
        let mut v = report_base(
            &self.c,
            match self.bridge.cull {
                ItemCull::Back => FIDELITY_BACK,
                ItemCull::None => FIDELITY_NONE,
            },
            &self.acknowledged,
            json!({
                "durationTicks": self.timeline.duration_ticks(),
                "cull": match self.bridge.cull { ItemCull::Back => "back", ItemCull::None => "none" },
                "cachedMeshes": self.bridge.cached().0,
                "entities": self.timeline.entity_spans().len(),
                "framesActive": self.frames_active,
                "peakEntities": self.peak_entities,
                "peakDraws": self.peak_draws,
                "distinctModels": self.models_seen,
            }),
        );
        v["limits"] = json!([limit(
            "translucent_center_sort",
            "半透明批次以包围盒中心的相机空间深度为排序键：相交、互相包裹或跨度很大的半透明面与其他半透明内容之间可能次序不对；批次内部三角形不排序"
        )]);
        v
    }
}
