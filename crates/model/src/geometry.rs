
use std::collections::HashMap;

use crate::math::{self, Mat4, Vec3};
use crate::model::{Model, Shape};
use crate::pose::{LocatorPose, Playback, Pose};
use crate::texture::Blend;

#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MaterialKey {
    pub texture: Option<usize>,
    pub frame: u32,
    pub blend: Blend,
    pub fullbright: bool,
    pub double_sided: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawBatch {
    pub material: MaterialKey,
    pub color: [f32; 4],
    pub uv_wrap: bool,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameGeometry {
    pub batches: Vec<DrawBatch>,
    pub locators: Vec<LocatorPose>,
}

impl FrameGeometry {
    pub fn triangle_count(&self) -> usize {
        self.batches.iter().map(|b| b.indices.len() / 3).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.batches.is_empty() && self.locators.is_empty()
    }
    pub fn locator(&self, name: &str) -> Option<&LocatorPose> {
        self.locators.iter().find(|l| l.name == name)
    }
}

pub const MIN_OPACITY: f32 = 1.0 / 512.0;

const FACE_CORNERS: [[[usize; 3]; 4]; 6] = [
    [[1, 1, 0], [0, 1, 0], [0, 0, 0], [1, 0, 0]],
    [[1, 1, 1], [1, 1, 0], [1, 0, 0], [1, 0, 1]],
    [[0, 1, 1], [1, 1, 1], [1, 0, 1], [0, 0, 1]],
    [[0, 1, 0], [0, 1, 1], [0, 0, 1], [0, 0, 0]],
    [[0, 1, 0], [1, 1, 0], [1, 1, 1], [0, 1, 1]],
    [[0, 0, 1], [1, 0, 1], [1, 0, 0], [0, 0, 0]],
];

struct Builder<'a> {
    model: &'a Model,
    batches: Vec<DrawBatch>,
    index: HashMap<(MaterialKey, [u32; 4], bool), usize>,
}

impl Builder<'_> {
    fn batch(&mut self, texture: Option<usize>, frame: u32, color: [f32; 3], opacity: f32, uv_wrap: bool) -> usize {
        let tex = texture.and_then(|t| self.model.textures.get(t));
        let mut blend = tex.map(|t| t.blend).unwrap_or(Blend::Opaque);
        if opacity < 0.999 && matches!(blend, Blend::Opaque | Blend::Cutout) {
            blend = Blend::Translucent;
        }
        let c = if blend == Blend::Additive {
            [color[0] * opacity, color[1] * opacity, color[2] * opacity, 1.0]
        } else {
            [color[0], color[1], color[2], opacity]
        };
        let c = c.map(|x| x.clamp(0.0, 1.0));
        let key = MaterialKey {
            texture,
            frame,
            blend,
            fullbright: tex.is_some_and(|t| t.fullbright),
            double_sided: tex.is_some_and(|t| t.double_sided),
        };
        let uv_wrap = uv_wrap && texture.is_some();
        let k = (key, c.map(f32::to_bits), uv_wrap);
        if let Some(&i) = self.index.get(&k) {
            return i;
        }
        self.batches.push(DrawBatch { material: key, color: c, uv_wrap, vertices: Vec::new(), indices: Vec::new() });
        self.index.insert(k, self.batches.len() - 1);
        self.batches.len() - 1
    }

    fn polygon(&mut self, bi: usize, pts: &[Vec3], uvs: &[[f32; 2]], flip: bool) {
        let n = math::cross(math::sub(pts[1], pts[0]), math::sub(pts[2], pts[0]));
        let n = if pts.len() == 4 {
            math::add(n, math::cross(math::sub(pts[2], pts[0]), math::sub(pts[3], pts[0])))
        } else {
            n
        };
        if math::length(n) < 1e-10 {
            return;
        }
        let normal = math::normalize(if flip { math::scale3(n, -1.0) } else { n });
        let b = &mut self.batches[bi];
        let base = b.vertices.len() as u32;
        let color = b.color;
        for (p, uv) in pts.iter().zip(uvs) {
            b.vertices.push(Vertex { position: *p, normal, uv: *uv, color });
        }
        let tris: &[[u32; 3]] = if pts.len() == 4 { &[[0, 1, 2], [0, 2, 3]] } else { &[[0, 1, 2]] };
        for t in tris {
            if flip {
                b.indices.extend([base + t[0], base + t[2], base + t[1]]);
            } else {
                b.indices.extend([base + t[0], base + t[1], base + t[2]]);
            }
        }
    }
}

impl Pose {
    pub fn geometry(&self, model: &Model) -> FrameGeometry {
        let mut b = Builder { model, batches: Vec::new(), index: HashMap::new() };
        let base = self.base();
        for el in &model.elements {
            if !el.visible {
                continue;
            }
            let (bw, borigin, color, opacity, uvo) = match el.bone {
                Some(bi) => {
                    let p = &self.bones[bi];
                    if !p.visible {
                        continue;
                    }
                    (p.world, model.bones[bi].origin, p.color, p.opacity, p.uv_offset)
                }
                None => (base, [0.0; 3], [1.0; 3], 1.0, [0.0; 2]),
            };
            if opacity < MIN_OPACITY {
                continue;
            }
            let rot = Mat4::rotation_euler_zyx(el.rotation);
            let m = bw * Mat4::translation(math::sub(el.origin, borigin)) * rot;
            if !m.is_finite() {
                continue;
            }
            let flip = m.det3() < 0.0;
            let offset_for = |tex: Option<usize>| -> [f32; 2] {
                match tex.and_then(|t| model.textures.get(t)) {
                    Some(t) if t.frames > 1 => [uvo[0], 0.0],
                    _ => uvo,
                }
            };
            let wrap_for = |tex: Option<usize>| offset_for(tex) != [0.0, 0.0];
            let uv_of = |tex: Option<usize>, frame: u32, u: f32, v: f32| -> [f32; 2] {
                let o = offset_for(tex);
                match tex.and_then(|t| model.textures.get(t)) {
                    Some(t) => t.normalize_uv(u + o[0], v + o[1], frame),
                    None => [(u + o[0]) / model.resolution[0], (v + o[1]) / model.resolution[1]],
                }
            };
            let frame_of = |tex: Option<usize>| tex.and_then(|t| self.texture_frames.get(t)).map(|f| f.frame).unwrap_or(0);
            match &el.shape {
                Shape::Cube(c) => {
                    let lo = [c.from[0].min(c.to[0]), c.from[1].min(c.to[1]), c.from[2].min(c.to[2])];
                    let hi = [c.from[0].max(c.to[0]), c.from[1].max(c.to[1]), c.from[2].max(c.to[2])];
                    let ft = [math::sub(lo, [c.inflate; 3]), math::add(hi, [c.inflate; 3])];
                    for (fi, face) in c.faces.iter().enumerate() {
                        let Some(face) = face else { continue };
                        let frame = frame_of(face.texture);
                        let bi = b.batch(face.texture, frame, color, opacity, wrap_for(face.texture));
                        let corners = FACE_CORNERS[fi];
                        let pts: Vec<Vec3> = corners
                            .iter()
                            .map(|k| {
                                let local = [ft[k[0]][0] - el.origin[0], ft[k[1]][1] - el.origin[1], ft[k[2]][2] - el.origin[2]];
                                m.transform_point(local)
                            })
                            .collect();
                        let [x0, y0, x1, y1] = face.uv;
                        let uvc = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                        let uvs: Vec<[f32; 2]> = (0..4)
                            .map(|i| {
                                let c = uvc[(i + 4 - face.rotation as usize) % 4];
                                uv_of(face.texture, frame, c[0], c[1])
                            })
                            .collect();
                        b.polygon(bi, &[pts[0], pts[3], pts[2], pts[1]], &[uvs[0], uvs[3], uvs[2], uvs[1]], flip);
                    }
                }
                Shape::Mesh(mesh) => {
                    for f in &mesh.faces {
                        let frame = frame_of(f.texture);
                        let bi = b.batch(f.texture, frame, color, opacity, wrap_for(f.texture));
                        let pts: Vec<Vec3> = f.vertices.iter().map(|&v| m.transform_point(mesh.vertices[v])).collect();
                        let uvs: Vec<[f32; 2]> = f.uvs.iter().map(|uv| uv_of(f.texture, frame, uv[0], uv[1])).collect();
                        b.polygon(bi, &pts, &uvs, flip);
                    }
                }
            }
        }
        let mut batches: Vec<DrawBatch> = b.batches.into_iter().filter(|x| !x.indices.is_empty()).collect();
        batches.sort_by_key(|x| x.material.blend.order());
        FrameGeometry { batches, locators: self.locators(model) }
    }
}

impl Model {
    pub fn frame(&self, playback: &Playback, tick: f64, root: Mat4) -> FrameGeometry {
        self.sample(playback, tick, root).geometry(self)
    }
}
