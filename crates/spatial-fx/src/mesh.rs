//! 中立网格输出格式：渲染端（wgpu 等）可以直接上传，不需要了解本 crate 的内部类型。
//!
//! 约定：
//! - 三角形列表（triangle list），`indices.len() % 3 == 0`，索引为 u32。
//! - 正面为逆时针（CCW）且与 `normal` 同侧；但所有特效网格都建议双面渲染（`double_sided`）。
//! - `color` 为 sRGB 编码的 RGB + 直通（非预乘）alpha，分量 0..1。
//! - 顶点位置是相对 `FxMesh::origin`（f64 世界坐标，整数格）的 f32 偏移，Y 向上，单位为格。
//!   这样在 ±3000 万格的世界坐标下 f32 精度仍是毫格级；渲染端用 `origin - 相机位置`（f64 相减后转 f32）
//!   作为模型平移即可做相机相对渲染。

use crate::math::Vec3;
use serde::Serialize;

/// 48 字节，`#[repr(C)]`：position@0 normal@12 uv@24 color@32，可按字节直接上传。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BlendMode {
    /// `src * a + dst * (1 - a)`
    Alpha,
    /// `src * a + dst`
    Additive,
}

/// 网格的语义层。渲染端按 `sort_order` 升序绘制；同层内按提交顺序。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MeshLayer {
    DecalFill,
    DecalProgress,
    DecalOutline,
    Ribbon,
}

/// 渲染状态提示。本 crate 不做任何 GPU 调用，只描述意图。
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderHints {
    pub blend: BlendMode,
    pub depth_test: bool,
    /// 半透明特效一律不写深度，避免互相遮挡与排序伪影。
    pub depth_write: bool,
    pub double_sided: bool,
    /// 建议的深度偏置（wgpu `DepthBiasState.constant`，负值靠近相机）。
    pub depth_bias_constant: i32,
    pub depth_bias_slope_scale: f32,
    /// 绘制顺序：小的先画。
    pub sort_order: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxMesh {
    /// 来源实例 id（贴花 / 拖尾）。
    pub source_id: String,
    /// 顶点位置的世界原点（f64，整数格）。世界坐标 = origin + position。
    pub origin: [f64; 3],
    pub layer: MeshLayer,
    pub hints: RenderHints,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Vertex {
    pub const SIZE: usize = 48;

    /// 顶点数组的原始字节视图（小端平台上即 GPU 顶点缓冲内容）。
    pub fn as_bytes(vertices: &[Vertex]) -> &[u8] {
        // SAFETY: Vertex 为 repr(C)、仅含 f32、无填充（4·12 = 48 字节）。
        unsafe {
            std::slice::from_raw_parts(
                vertices.as_ptr() as *const u8,
                std::mem::size_of_val(vertices),
            )
        }
    }
}

const _: () = assert!(std::mem::size_of::<Vertex>() == Vertex::SIZE);

impl FxMesh {
    /// `anchor` 为网格附近任意世界点，原点取其向下取整的整数格。
    pub fn new(source_id: &str, layer: MeshLayer, hints: RenderHints, anchor: Vec3) -> Self {
        let origin = if anchor.is_finite() {
            [anchor.x.floor(), anchor.y.floor(), anchor.z.floor()]
        } else {
            [0.0; 3]
        };
        FxMesh {
            source_id: source_id.to_string(),
            origin,
            layer,
            hints,
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }

    fn origin_vec(&self) -> Vec3 {
        Vec3::from_array(self.origin)
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// 追加顶点，`p` 为世界坐标（内部转为相对 origin 的 f32）。
    pub fn push_vertex(&mut self, p: Vec3, n: Vec3, uv: [f64; 2], color: [f64; 4]) -> u32 {
        let idx = self.vertices.len() as u32;
        let local = p - self.origin_vec();
        self.vertices.push(Vertex {
            position: local.to_f32(),
            normal: n.to_f32(),
            uv: [uv[0] as f32, uv[1] as f32],
            color: [
                color[0] as f32,
                color[1] as f32,
                color[2] as f32,
                color[3] as f32,
            ],
        });
        idx
    }

    /// 追加三角形；会按 `normal` 修正绕序，使 (b-a)×(c-a) 与法线同向。
    pub fn push_triangle_oriented(&mut self, a: u32, b: u32, c: u32, normal: Vec3) {
        let pa = self.local_pos(a);
        let pb = self.local_pos(b);
        let pc = self.local_pos(c);
        let n = (pb - pa).cross(pc - pa);
        if n.dot(normal) >= 0.0 {
            self.indices.extend_from_slice(&[a, b, c]);
        } else {
            self.indices.extend_from_slice(&[a, c, b]);
        }
    }

    /// 顶点 `i` 的世界坐标（f64）。
    /// 追加一个独立三角形（世界坐标）。按 f32 局部坐标检查面积，退化则丢弃并返回 false，
    /// 保证输出总能通过 [`FxMesh::validate`]。
    pub fn push_triangle_world(
        &mut self,
        p: [Vec3; 3],
        n: Vec3,
        uv: [[f64; 2]; 3],
        color: [f64; 4],
    ) -> bool {
        let o = self.origin_vec();
        let l = p.map(|q| {
            let f = (q - o).to_f32();
            Vec3::new(f[0] as f64, f[1] as f64, f[2] as f64)
        });
        if !((l[1] - l[0]).cross(l[2] - l[0]).length() > 1e-10) {
            return false;
        }
        let a = self.push_vertex(p[0], n, uv[0], color);
        let b = self.push_vertex(p[1], n, uv[1], color);
        let c = self.push_vertex(p[2], n, uv[2], color);
        self.push_triangle_oriented(a, b, c, n);
        true
    }

    pub fn pos(&self, i: u32) -> Vec3 {
        self.local_pos(i) + self.origin_vec()
    }

    fn local_pos(&self, i: u32) -> Vec3 {
        let p = self.vertices[i as usize].position;
        Vec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
    }

    /// 三角形在 XZ 平面上的投影面积之和（用于形状完整性验收）。
    pub fn projected_area_xz(&self) -> f64 {
        self.indices
            .chunks_exact(3)
            .map(|t| {
                let a = self.local_pos(t[0]);
                let b = self.local_pos(t[1]);
                let c = self.local_pos(t[2]);
                ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs() * 0.5
            })
            .sum()
    }

    /// 三维表面积之和。
    pub fn surface_area(&self) -> f64 {
        self.indices
            .chunks_exact(3)
            .map(|t| {
                let a = self.local_pos(t[0]);
                let b = self.local_pos(t[1]);
                let c = self.local_pos(t[2]);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    /// 结构合法性：索引不越界、无 NaN、颜色/UV 有限、无零面积三角形。返回首个问题描述。
    pub fn validate(&self) -> Result<(), String> {
        if !self.origin.iter().all(|c| c.is_finite()) {
            return Err("origin not finite".into());
        }
        if self.indices.len() % 3 != 0 {
            return Err("index count not a multiple of 3".into());
        }
        for (i, v) in self.vertices.iter().enumerate() {
            let all = v
                .position
                .iter()
                .chain(v.normal.iter())
                .chain(v.uv.iter())
                .chain(v.color.iter());
            if all.clone().any(|c| !c.is_finite()) {
                return Err(format!("vertex {i} has non-finite attribute"));
            }
            if v.color.iter().any(|c| !(0.0..=1.0).contains(c)) {
                return Err(format!("vertex {i} color outside 0..1"));
            }
        }
        for (ti, t) in self.indices.chunks_exact(3).enumerate() {
            if t.iter().any(|&i| i as usize >= self.vertices.len()) {
                return Err(format!("triangle {ti} index out of range"));
            }
            let a = self.local_pos(t[0]);
            let b = self.local_pos(t[1]);
            let c = self.local_pos(t[2]);
            if (b - a).cross(c - a).length() < 1e-12 {
                return Err(format!("triangle {ti} is degenerate"));
            }
        }
        Ok(())
    }
}
