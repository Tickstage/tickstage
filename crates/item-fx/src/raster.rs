//! 极简 CPU 光栅化预览（无 GPU 时自检用，非最终渲染器）：透视、深度缓冲、
//! 镂空丢弃、半透明从后往前混合、原版风格面明暗与光照等级。

use crate::bake::Material;
use crate::frame::{FrameData, WorldTriangle};
use crate::library::AssetLibrary;
use crate::math::{self, Vec3};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct PreviewCamera {
    pub eye: Vec3,
    pub target: Vec3,
    pub fov_y_deg: f32,
    pub width: u32,
    pub height: u32,
}

/// 原版实体/物品渲染的方向明暗近似：上 1.0、下 0.5、南北 0.8、东西 0.6。
fn face_shade(n: Vec3) -> f32 {
    let up = if n[1] > 0.0 { 1.0 } else { 0.5 };
    n[0] * n[0] * 0.6 + n[2] * n[2] * 0.8 + n[1] * n[1] * up
}

struct Projected {
    sx: [f32; 3],
    sy: [f32; 3],
    inv_w: [f32; 3],
    z: [f32; 3],
}

fn project(cam: &PreviewCamera, p: [Vec3; 3]) -> Option<Projected> {
    let f = math::normalize(math::sub(cam.target, cam.eye));
    let r = math::normalize(math::cross(f, [0.0, 1.0, 0.0]));
    let u = math::cross(r, f);
    let t = (cam.fov_y_deg.to_radians() * 0.5).tan();
    let aspect = cam.width as f32 / cam.height as f32;
    let mut out = Projected { sx: [0.0; 3], sy: [0.0; 3], inv_w: [0.0; 3], z: [0.0; 3] };
    for (i, pi) in p.iter().enumerate() {
        let d = math::sub(*pi, cam.eye);
        let z = math::dot(d, f);
        if z < 0.05 {
            return None;
        }
        let x = math::dot(d, r) / (z * t * aspect);
        let y = math::dot(d, u) / (z * t);
        out.sx[i] = (x * 0.5 + 0.5) * cam.width as f32;
        out.sy[i] = (0.5 - y * 0.5) * cam.height as f32;
        out.inv_w[i] = 1.0 / z;
        out.z[i] = z;
    }
    Some(out)
}

struct Target {
    w: u32,
    h: u32,
    color: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

impl Target {
    fn raster(&mut self, pr: &Projected, mut shade: impl FnMut(f32, f32, f32) -> Option<[f32; 4]>, write_depth: bool) {
        let min_x = pr.sx.iter().cloned().fold(f32::INFINITY, f32::min).floor().max(0.0) as i64;
        let max_x = pr.sx.iter().cloned().fold(f32::NEG_INFINITY, f32::max).ceil().min(self.w as f32 - 1.0) as i64;
        let min_y = pr.sy.iter().cloned().fold(f32::INFINITY, f32::min).floor().max(0.0) as i64;
        let max_y = pr.sy.iter().cloned().fold(f32::NEG_INFINITY, f32::max).ceil().min(self.h as f32 - 1.0) as i64;
        let area = (pr.sx[1] - pr.sx[0]) * (pr.sy[2] - pr.sy[0]) - (pr.sx[2] - pr.sx[0]) * (pr.sy[1] - pr.sy[0]);
        if area.abs() < 1e-8 {
            return;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let e = |a: usize, b: usize| (pr.sx[b] - pr.sx[a]) * (py - pr.sy[a]) - (pr.sy[b] - pr.sy[a]) * (px - pr.sx[a]);
                let (w0, w1, w2) = (e(1, 2) / area, e(2, 0) / area, e(0, 1) / area);
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let iw = w0 * pr.inv_w[0] + w1 * pr.inv_w[1] + w2 * pr.inv_w[2];
                let depth = 1.0 / iw;
                let idx = (y as u32 * self.w + x as u32) as usize;
                if depth >= self.depth[idx] {
                    continue;
                }
                // 透视校正重心坐标
                let b = [w0 * pr.inv_w[0] / iw, w1 * pr.inv_w[1] / iw, w2 * pr.inv_w[2] / iw];
                let Some(c) = shade(b[0], b[1], b[2]) else { continue };
                let dst = &mut self.color[idx];
                for k in 0..3 {
                    dst[k] = dst[k] * (1.0 - c[3]) + c[k] * c[3];
                }
                if write_depth {
                    self.depth[idx] = depth;
                }
            }
        }
    }
}

/// 渲染一帧为 RGBA8。附带 y=0 的棋盘地面作空间参照。
pub fn render(frame: &FrameData, lib: &AssetLibrary, cam: &PreviewCamera) -> Vec<u8> {
    let (w, h) = (cam.width, cam.height);
    let mut color = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let t = y as f32 / h as f32;
        for _ in 0..w {
            color.push([lerp(0.05, 0.11, t), lerp(0.06, 0.13, t), lerp(0.12, 0.22, t)]);
        }
    }
    let mut tgt = Target { w, h, color, depth: vec![f32::INFINITY; (w * h) as usize] };

    // 地面
    let g = 3.0f32;
    for quad in [[[-g, 0.0, -g], [-g, 0.0, g], [g, 0.0, g]], [[-g, 0.0, -g], [g, 0.0, g], [g, 0.0, -g]]] {
        if let Some(pr) = project(cam, quad) {
            tgt.raster(&pr, |a, b, c| {
                let p = [0, 2].map(|k| a * quad[0][k] + b * quad[1][k] + c * quad[2][k]);
                let check = ((p[0].floor() + p[1].floor()) as i32).rem_euclid(2) == 0;
                let v = if check { 0.16 } else { 0.12 };
                let fade = (1.0 - (p[0].abs().max(p[1].abs()) / g)).clamp(0.0, 1.0);
                Some([v, v * 1.05, v * 1.2, 0.85 * fade])
            }, true);
        }
    }

    let tris = frame.world_triangles();
    let mut frames_cache: HashMap<(u32, u32, u32, u32), Vec<u8>> = HashMap::new();
    let mut draw = |t: &WorldTriangle, tgt: &mut Target, write_depth: bool| {
        // 原版物品渲染开启背面剔除：按绕序（世界空间法线朝向相机）判断。负缩放会把模型翻成“里朝外”，与原版一致。
        if math::dot(t.normal, math::sub(cam.eye, t.positions[0])) <= 0.0 {
            return;
        }
        let Some(pr) = project(cam, t.positions) else { return };
        let tex = lib.texture(t.texture);
        let key = (t.texture.0, t.texture_frame.frame, t.texture_frame.next, (t.texture_frame.blend * 1000.0) as u32);
        let rgba = frames_cache.entry(key).or_insert_with(|| tex.rgba(t.texture_frame).into_owned());
        let shade = if t.shade { face_shade(t.normal) } else { 1.0 };
        let k = shade * t.light_factor;
        tgt.raster(&pr, |a, b, c| {
            let u = a * t.uvs[0][0] + b * t.uvs[1][0] + c * t.uvs[2][0];
            let v = a * t.uvs[0][1] + b * t.uvs[1][1] + c * t.uvs[2][1];
            let s = tex.sample(rgba, u, v);
            let alpha = s[3] * t.color[3];
            if t.material == Material::Cutout && alpha < 0.1 {
                return None;
            }
            if alpha <= 0.0 {
                return None;
            }
            Some([(s[0] * t.color[0] * k).min(1.0), (s[1] * t.color[1] * k).min(1.0), (s[2] * t.color[2] * k).min(1.0), if t.material == Material::Cutout { 1.0 } else { alpha }])
        }, write_depth);
    };
    for t in tris.iter().filter(|t| t.material == Material::Cutout) {
        draw(t, &mut tgt, true);
    }
    let mut translucent: Vec<&WorldTriangle> = tris.iter().filter(|t| t.material == Material::Translucent).collect();
    let dist = |t: &WorldTriangle| {
        let c = math::scale3(math::add(math::add(t.positions[0], t.positions[1]), t.positions[2]), 1.0 / 3.0);
        math::length(math::sub(c, cam.eye))
    };
    translucent.sort_by(|a, b| dist(b).total_cmp(&dist(a)));
    for t in translucent {
        draw(t, &mut tgt, false);
    }
    tgt.color.iter().flat_map(|c| [to8(c[0]), to8(c[1]), to8(c[2]), 255]).collect()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// 把多张同尺寸图拼成网格（`cols` 列），间隔 `gap` 像素。
pub fn contact_sheet(images: &[Vec<u8>], w: u32, h: u32, cols: u32, gap: u32) -> (u32, u32, Vec<u8>) {
    let cols = cols.max(1);
    let rows = (images.len() as u32).div_ceil(cols).max(1);
    let (sw, sh) = (cols * w + (cols + 1) * gap, rows * h + (rows + 1) * gap);
    let mut out = vec![0u8; (sw * sh * 4) as usize];
    for px in out.chunks_exact_mut(4) {
        px.copy_from_slice(&[8, 9, 14, 255]);
    }
    for (i, img) in images.iter().enumerate() {
        let (cx, cy) = (gap + (i as u32 % cols) * (w + gap), gap + (i as u32 / cols) * (h + gap));
        for y in 0..h {
            let src = (y * w * 4) as usize;
            let dst = (((cy + y) * sw + cx) * 4) as usize;
            out[dst..dst + (w * 4) as usize].copy_from_slice(&img[src..src + (w * 4) as usize]);
        }
    }
    (sw, sh, out)
}
