//! 把合并后的模型烘焙成按 (纹理, 材质, 亮度, 着色索引) 分组的三角网格。

use crate::diag::ResourceLocation;
use crate::math::{self, Mat4, Vec3};
use crate::model::{DisplayTransforms, ElementRotation, RawElement, FACE_NAMES};
use crate::texture::{AlphaKind, TextureAsset, TextureId};
use serde::Serialize;
use std::collections::HashMap;

/// 交给渲染端的材质（管线选择）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    /// 不透明/镂空：alpha < 0.1 丢弃，写深度。
    Cutout,
    /// 半透明：alpha 混合，从后往前。深度写入由渲染管线决定。
    Translucent,
}

/// 一组共享纹理与材质的三角形。坐标为**模型空间、方块单位**（像素 / 16，标准模型落在 `[0,1]³`）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MeshBatch {
    pub texture: TextureId,
    pub material: Material,
    /// 元素 `light_emission`（0..=15）：该批三角形可接收的最低方块光照。
    pub light_emission: u8,
    /// 面的 `tintindex`，-1 表示不着色。
    pub tint_index: i32,
    /// 元素 `shade` 标记。方块渲染可据此关闭方向明暗，物品实体始终使用实体光照。
    pub shade: bool,
    pub positions: Vec<Vec3>,
    /// 连续几何法线，保留给编辑器和旧渲染端。
    pub normals: Vec<Vec3>,
    /// 原版物品着色使用的轴向单位法线。每四个连续顶点一个，取决于实际烘焙后的角点精度。
    /// 属于渲染缓存，不改变已有的内联网格 JSON 格式。
    #[serde(skip)]
    pub quad_facings: Vec<Vec3>,
    /// 归一化 UV，左上原点；对应纹理**单帧**（动画纹理按帧整体替换内容即可）。
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

impl MeshBatch {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// 烘焙完成、可缓存复用的模型。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BakedModel {
    pub id: ResourceLocation,
    pub batches: Vec<MeshBatch>,
    pub display: DisplayTransforms,
    /// 模型空间包围盒（方块单位）；无几何时为 `None`。
    pub bounds: Option<(Vec3, Vec3)>,
    /// 是否为缺失模型占位。
    pub missing: bool,
}

/// 面纹理引用解析后的结果。
#[derive(Debug, Clone, Copy)]
pub(crate) struct FaceTexture {
    pub id: TextureId,
    pub force_translucent: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct BatchKey {
    texture: TextureId,
    material: Material,
    light_emission: u8,
    tint_index: i32,
    shade: bool,
}

#[derive(Default)]
struct Builder {
    batches: Vec<MeshBatch>,
    index: HashMap<BatchKey, usize>,
}

impl Builder {
    fn quad(&mut self, key: BatchKey, pos: [Vec3; 4], normal: Vec3, uv: [[f32; 2]; 4]) {
        let i = *self.index.entry(key).or_insert_with(|| {
            self.batches.push(MeshBatch {
                texture: key.texture,
                material: key.material,
                light_emission: key.light_emission,
                tint_index: key.tint_index,
                shade: key.shade,
                positions: Vec::new(),
                normals: Vec::new(),
                quad_facings: Vec::new(),
                uvs: Vec::new(),
                indices: Vec::new(),
            });
            self.batches.len() - 1
        });
        let b = &mut self.batches[i];
        let base = b.positions.len() as u32;
        b.positions.extend_from_slice(&pos);
        b.normals.extend_from_slice(&[normal; 4]);
        b.quad_facings.push(quad_facing(&pos));
        b.uvs.extend_from_slice(&uv);
        b.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn finish(self, id: ResourceLocation, display: DisplayTransforms, missing: bool) -> BakedModel {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in self.batches.iter().flat_map(|b| &b.positions) {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let bounds = lo[0].is_finite().then_some((lo, hi));
        BakedModel { id, batches: self.batches, display, bounds, missing }
    }
}

/// 原版 `FaceInfo` 的角点顺序（0 = from，1 = to），按 down, up, north, south, west, east。
const CORNERS: [[[usize; 3]; 4]; 6] = [
    [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]],
    [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
];
const NORMALS: [Vec3; 6] = [[0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];

/// 原版缺省 UV（像素）：按元素位置自动生成。
pub fn default_uv(dir: usize, from: Vec3, to: Vec3) -> [f32; 4] {
    match dir {
        0 => [from[0], 16.0 - to[2], to[0], 16.0 - from[2]],
        1 => [from[0], from[2], to[0], to[2]],
        2 => [16.0 - to[0], 16.0 - to[1], 16.0 - from[0], 16.0 - from[1]],
        3 => [from[0], 16.0 - to[1], to[0], 16.0 - from[1]],
        4 => [from[2], 16.0 - to[1], to[2], 16.0 - from[1]],
        _ => [16.0 - to[2], 16.0 - to[1], 16.0 - from[2], 16.0 - from[1]],
    }
}

/// 原版 `BlockFaceUV` 规则：面旋转只是把四个 UV 角点循环移位。
pub fn vertex_uvs(uv: [f32; 4], rotation: u32) -> [[f32; 2]; 4] {
    let shift = (rotation / 90) as usize;
    let mut out = [[0.0; 2]; 4];
    for (v, o) in out.iter_mut().enumerate() {
        let i = (v + shift) % 4;
        let u = if i == 0 || i == 1 { uv[0] } else { uv[2] };
        let w = if i == 0 || i == 3 { uv[1] } else { uv[3] };
        *o = [u / 16.0, w / 16.0];
    }
    out
}

/// 物品按前三个已烘焙角点求法线。方向比较必须在单精度归一化之后进行，
/// 精确平局保留 NORMALS 中较早的方向，无法构成面的四边形回退为 UP。
fn quad_facing(p: &[Vec3; 4]) -> Vec3 {
    let [x, y, z] = math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0]));
    let len = (x * x + (y * y + z * z)).sqrt();
    if len == 0.0 || !len.is_finite() {
        return NORMALS[1];
    }
    let n = math::scale3([x, y, z], 1.0 / len);
    let (mut best, mut facing) = (0.0, NORMALS[1]);
    for axis in NORMALS {
        let d = math::dot(n, axis);
        if d > best {
            best = d;
            facing = axis;
        }
    }
    facing
}

/// 轴旋转走全角矩阵。JOML 默认模式先把 sin 舍入到 f32，再从它求 cos 的绝对值。
/// 改用半角四元数或直接 cos 会在 45° 附近改变烘焙方向。
fn axis_rotation(axis: usize, degrees: f32) -> Mat4 {
    let radians = f64::from(degrees.to_radians());
    let sin = radians.sin() as f32;
    let cos = (1.0 - sin * sin).sqrt().copysign(radians.cos() as f32);
    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut rotation = Mat4::IDENTITY;
    rotation.cols[a][a] = cos;
    rotation.cols[a][b] = sin;
    rotation.cols[b][a] = -sin;
    rotation.cols[b][b] = cos;
    rotation
}

struct ElementTransform {
    origin: Vec3,
    matrix: Mat4,
}

impl ElementTransform {
    fn new(rot: &ElementRotation) -> Self {
        let (origin, mut matrix, rescale) = match *rot {
            ElementRotation::Single { origin, axis, angle, rescale } => (origin, axis_rotation(axis, angle), rescale),
            ElementRotation::Multi { origin, angles: [x, y, z], rescale } => {
                (origin, axis_rotation(2, z) * axis_rotation(1, y) * axis_rotation(0, x), rescale)
            }
        };
        // rescale 逐列乘以该列最大绝对分量的倒数，在变换顶点之前生效。
        if rescale {
            for col in &mut matrix.cols[..3] {
                let scale = 1.0 / col[0].abs().max(col[1].abs()).max(col[2].abs());
                for x in &mut col[..3] {
                    *x *= scale;
                }
            }
        }
        Self { origin: math::scale3(origin, 1.0 / 16.0), matrix }
    }

    fn point(&self, p: Vec3) -> Vec3 {
        // 与默认未启用 FMA 的 JOML 相同，从 Z 到 X 累加，最后加回原点。
        let [x, y, z] = math::sub(p, self.origin);
        let c = &self.matrix.cols;
        std::array::from_fn(|i| self.origin[i] + (c[0][i] * x + (c[1][i] * y + c[2][i] * z)))
    }
}

fn material_of(tex: &TextureAsset, force_translucent: bool) -> Material {
    if force_translucent || tex.alpha == AlphaKind::Translucent {
        Material::Translucent
    } else {
        Material::Cutout
    }
}

/// 烘焙 `elements`。`tex_of` 把面上的纹理引用（如 `#core`）映射到已加载纹理。
pub(crate) fn bake_elements(
    id: ResourceLocation,
    elements: &[RawElement],
    display: DisplayTransforms,
    textures: &[TextureAsset],
    tex_of: &dyn Fn(&str) -> FaceTexture,
    warnings: &mut Vec<String>,
) -> BakedModel {
    let mut b = Builder::default();
    for (ei, e) in elements.iter().enumerate() {
        let corners = [e.from, e.to].map(|p| math::scale3(p, 1.0 / 16.0));
        let rot = e.rotation.as_ref().map(ElementTransform::new);
        for f in &e.faces {
            let ft = tex_of(&f.texture);
            let tex = &textures[ft.id.0 as usize];
            let uv = f.uv.unwrap_or_else(|| default_uv(f.dir, e.from, e.to));
            if uv.iter().any(|v| !(0.0..=16.0).contains(v)) {
                warnings.push(format!("elements[{ei}].{}: uv {uv:?} 超出 0..16，真客户端表现不确定", FACE_NAMES[f.dir]));
            }
            let mut pos = CORNERS[f.dir].map(|c| std::array::from_fn(|i| corners[c[i]][i]));
            // 反向定义某条边时，连续法线也要与该面的有向边一致。
            let mut normal = NORMALS[f.dir];
            for (axis, &component) in NORMALS[f.dir].iter().enumerate() {
                if component == 0.0 && e.from[axis] > e.to[axis] {
                    normal = math::scale3(normal, -1.0);
                }
            }
            if let Some(r) = &rot {
                pos = pos.map(|p| r.point(p));
                normal = math::normalize(r.matrix.transform_vector(normal));
            }
            let key = BatchKey { texture: ft.id, material: material_of(tex, ft.force_translucent), light_emission: e.light_emission, tint_index: f.tint_index, shade: e.shade };
            b.quad(key, pos, normal, vertex_uvs(uv, f.rotation));
        }
    }
    b.finish(id, display, false)
}

/// `builtin/generated`：把 `layer0..N` 纹理挤出成 1 像素厚的物品模型（正反面 + 逐像素侧边）。
/// 侧边按首帧 alpha 生成；正面 z ∈ [7.5, 8.5] 像素，与原版生成器一致。
pub(crate) fn bake_generated(id: ResourceLocation, layers: &[FaceTexture], display: DisplayTransforms, textures: &[TextureAsset]) -> BakedModel {
    let mut b = Builder::default();
    let (z0, z1) = (7.5 / 16.0, 8.5 / 16.0);
    for (layer, ft) in layers.iter().enumerate() {
        let tex = &textures[ft.id.0 as usize];
        let key = BatchKey { texture: ft.id, material: material_of(tex, ft.force_translucent), light_emission: 0, tint_index: layer as i32, shade: true };
        b.quad(key, [[0.0, 1.0, z1], [0.0, 0.0, z1], [1.0, 0.0, z1], [1.0, 1.0, z1]], NORMALS[3], [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]]);
        b.quad(key, [[1.0, 1.0, z0], [1.0, 0.0, z0], [0.0, 0.0, z0], [0.0, 1.0, z0]], NORMALS[2], [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]]);
        let (w, h) = (tex.width as i32, tex.height as i32);
        let px = &tex.frames[0];
        let solid = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && px[((y * w + x) * 4 + 3) as usize] != 0;
        let (sx, sy) = (1.0 / w as f32, 1.0 / h as f32);
        for y in 0..h {
            for x in 0..w {
                if !solid(x, y) {
                    continue;
                }
                let (x0, x1) = (x as f32 * sx, (x + 1) as f32 * sx);
                let (y1, y0) = (1.0 - y as f32 * sy, 1.0 - (y + 1) as f32 * sy);
                // 侧面采样该像素中心附近，避免取到相邻透明像素。
                let (uc, vc) = ((x as f32 + 0.5) * sx, (y as f32 + 0.5) * sy);
                let (du, dv) = (sx * 0.25, sy * 0.25);
                let uv = [[uc - du, vc - dv], [uc - du, vc + dv], [uc + du, vc + dv], [uc + du, vc - dv]];
                if !solid(x, y - 1) {
                    b.quad(key, [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]], NORMALS[1], uv);
                }
                if !solid(x, y + 1) {
                    b.quad(key, [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]], NORMALS[0], uv);
                }
                if !solid(x - 1, y) {
                    b.quad(key, [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]], NORMALS[4], uv);
                }
                if !solid(x + 1, y) {
                    b.quad(key, [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]], NORMALS[5], uv);
                }
            }
        }
    }
    b.finish(id, display, false)
}

/// 缺失模型占位：整格紫黑方块。
pub(crate) fn bake_missing(id: ResourceLocation, missing_tex: TextureId) -> BakedModel {
    let mut b = Builder::default();
    let key = BatchKey { texture: missing_tex, material: Material::Cutout, light_emission: 0, tint_index: -1, shade: true };
    for dir in 0..6 {
        let pos = CORNERS[dir].map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]);
        b.quad(key, pos, NORMALS[dir], vertex_uvs([0.0, 0.0, 16.0, 16.0], 0));
    }
    b.finish(id, DisplayTransforms::default(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uv_rotation_shifts_corners() {
        let base = vertex_uvs([0.0, 0.0, 16.0, 16.0], 0);
        assert_eq!(base, [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]]);
        let r90 = vertex_uvs([0.0, 0.0, 16.0, 16.0], 90);
        assert_eq!(r90, [base[1], base[2], base[3], base[0]]);
    }

    #[test]
    fn exact_ties_and_degenerate_quads() {
        let facing = |a, b| quad_facing(&[[0.; 3], a, b, [0.; 3]]);
        assert_eq!(facing([0., 1., 0.], [1., 0., -1.]), NORMALS[2]);
        assert_eq!(facing([1., 0., 0.], [0., 1., -1.]), NORMALS[1]);
        assert_eq!(facing([0.; 3], [0.; 3]), NORMALS[1]);
    }

    #[test]
    fn faces_wind_outward() {
        for d in 0..6 {
            let p = CORNERS[d].map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]);
            let n = math::cross(math::sub(p[1], p[0]), math::sub(p[2], p[0]));
            assert!(math::dot(n, NORMALS[d]) > 0.0, "face {d}");
        }
    }
}
