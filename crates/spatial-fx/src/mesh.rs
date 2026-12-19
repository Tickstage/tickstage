
use crate::math::Vec3;
use serde::Serialize;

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
    Alpha,
    Additive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MeshLayer {
    DecalFill,
    DecalProgress,
    DecalOutline,
    Ribbon,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderHints {
    pub blend: BlendMode,
    pub depth_test: bool,
    pub depth_write: bool,
    pub double_sided: bool,
    pub depth_bias_constant: i32,
    pub depth_bias_slope_scale: f32,
    pub sort_order: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxMesh {
    pub source_id: String,
    pub origin: [f64; 3],
    pub layer: MeshLayer,
    pub hints: RenderHints,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Vertex {
    pub const SIZE: usize = 48;

    pub fn as_bytes(vertices: &[Vertex]) -> &[u8] {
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
