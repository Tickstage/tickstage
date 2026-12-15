//! 逐帧输出：可直接交给 wgpu 渲染端的实例/网格/纹理引用。

use crate::bake::{BakedModel, Material, MeshBatch};
use crate::diag::ResourceLocation;
use crate::library::AssetLibrary;
use crate::math::{self, Mat4, Vec3};
use crate::model::DisplayContext;
use crate::texture::{TextureFrame, TextureId};
use crate::transform::Transformation;
use serde::Serialize;
use std::sync::Arc;

pub const TICKS_PER_SECOND: u32 = 20;

/// 精确的时间点：整 tick + [0,1) 小数。离散事件（模型切换、寿命、纹理动画）只看 `tick`，
/// 避免 `2/3 × 3 = 1.9999…` 之类浮点误差把切换点算错。
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize)]
pub struct TickTime {
    pub tick: u64,
    pub frac: f64,
}

impl TickTime {
    pub fn from_ticks(t: f64) -> Self {
        let t = t.max(0.0);
        Self { tick: t.floor() as u64, frac: t - t.floor() }
    }

    /// 第 `frame` 帧（`fps` 帧/秒，慢放 `slowdown` 倍）对应的游戏时间，整数运算求整 tick。
    pub fn from_frame(frame: u64, fps: u32, slowdown: u32) -> Self {
        let den = fps.max(1) as u64 * slowdown.max(1) as u64;
        let num = frame * TICKS_PER_SECOND as u64;
        Self { tick: num / den, frac: (num % den) as f64 / den as f64 }
    }

    pub fn as_f64(self) -> f64 {
        self.tick as f64 + self.frac
    }
}

/// 一次绘制：某个模型批次 + 当帧纹理帧 + 颜色/光照。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawCall {
    /// `LayerFrame::model.batches` 的下标。
    pub batch: usize,
    pub texture: TextureId,
    pub texture_frame: TextureFrame,
    pub material: Material,
    /// 乘到纹理上的 RGBA（来自物品定义 `tints`）。
    pub color: [f32; 4],
    /// `max(实体方块光, 元素 light_emission)`，0..=15。
    pub block_light: u8,
    pub sky_light: u8,
    /// 由 (block_light, sky_light × 日照) 近似原版光照贴图得到的亮度系数 0..1，乘到颜色上。
    pub light_factor: f32,
    /// 元素自身 `light_emission / 15`。原版里它只抬高光照等级（已计入 `light_factor`），
    /// 不关闭方向明暗；仅供想额外表现“发光感”的渲染端参考。
    pub emissive: f32,
    pub shade: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerFrame {
    pub model_id: ResourceLocation,
    /// 模型空间（方块单位，`[0,1]³`）→ 世界。
    pub model_to_world: Mat4,
    pub draws: Vec<DrawCall>,
    #[serde(skip)]
    pub model: Arc<BakedModel>,
}

impl LayerFrame {
    pub fn batch(&self, draw: &DrawCall) -> &MeshBatch {
        &self.model.batches[draw.batch]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityFrame {
    pub id: String,
    pub item_model: String,
    pub item_display: DisplayContext,
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// 当前（插值后的）`transformation`。
    pub transformation: Transformation,
    /// 实体矩阵：`T(position) · R(yaw,pitch) · transformation`。
    pub entity_matrix: Mat4,
    pub block_light: u8,
    pub sky_light: u8,
    /// 自生成起经过的 tick（含小数）。
    pub age: f64,
    pub layers: Vec<LayerFrame>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameData {
    pub time: TickTime,
    pub seconds: f64,
    pub entities: Vec<EntityFrame>,
}

/// 世界空间三角形（CPU 预览、测试、导出用）。`normal` 由顶点绕序得出（逆时针为正面），
/// 原版物品渲染开启背面剔除，渲染端应按绕序剔除背面。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTriangle {
    pub positions: [Vec3; 3],
    pub uvs: [[f32; 2]; 3],
    pub normal: Vec3,
    pub texture: TextureId,
    pub texture_frame: TextureFrame,
    pub material: Material,
    pub color: [f32; 4],
    pub light_factor: f32,
    pub emissive: f32,
    pub shade: bool,
}

impl FrameData {
    pub fn draw_count(&self) -> usize {
        self.entities.iter().flat_map(|e| &e.layers).map(|l| l.draws.len()).sum()
    }

    /// 展开为世界空间三角形。
    pub fn world_triangles(&self) -> Vec<WorldTriangle> {
        let mut out = Vec::new();
        for l in self.entities.iter().flat_map(|e| &e.layers) {
            let m = l.model_to_world;
            for d in &l.draws {
                let b = l.batch(d);
                for tri in b.indices.chunks_exact(3) {
                    let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                    let p = idx.map(|i| m.transform_point(b.positions[i]));
                    let n = math::normalize(math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0])));
                    out.push(WorldTriangle {
                        positions: p,
                        uvs: idx.map(|i| b.uvs[i]),
                        normal: n,
                        texture: d.texture,
                        texture_frame: d.texture_frame,
                        material: d.material,
                        color: d.color,
                        light_factor: d.light_factor,
                        emissive: d.emissive,
                        shade: d.shade,
                    });
                }
            }
        }
        out
    }

    /// 世界空间包围盒。
    pub fn world_bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for t in self.world_triangles() {
            for p in t.positions {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        lo[0].is_finite().then_some((lo, hi))
    }

    /// 该帧用到的纹理及其帧号（渲染端据此 `update_texture`）。
    pub fn texture_frames(&self) -> Vec<(TextureId, TextureFrame)> {
        let mut v: Vec<_> = self.entities.iter().flat_map(|e| &e.layers).flat_map(|l| &l.draws).map(|d| (d.texture, d.texture_frame)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.frame.cmp(&b.1.frame)));
        v.dedup_by(|a, b| a.0 == b.0);
        v
    }

    /// 用资源库把整帧序列化为自包含 JSON（网格内联，便于 SDK/调试工具消费）。
    pub fn to_inline_json(&self, lib: &AssetLibrary) -> serde_json::Value {
        let mut v = serde_json::to_value(self).expect("帧数据可序列化");
        for (ei, e) in self.entities.iter().enumerate() {
            for (li, l) in e.layers.iter().enumerate() {
                for (di, d) in l.draws.iter().enumerate() {
                    let b = l.batch(d);
                    let dv = &mut v["entities"][ei]["layers"][li]["draws"][di];
                    dv["textureId"] = serde_json::json!(lib.texture(d.texture).id.to_string());
                    dv["mesh"] = serde_json::to_value(b).expect("网格可序列化");
                }
            }
        }
        v
    }
}
