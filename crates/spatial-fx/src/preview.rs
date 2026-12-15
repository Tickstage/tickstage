//! 无窗口的检查输出：软件光栅化 PNG、OBJ 网格导出。
//!
//! 仅用于肉眼验收和回归对比，不是正式渲染路径；正式渲染由渲染端消费 [`FxFrame`]。
#![allow(clippy::needless_range_loop)]

use crate::camera::{apply_camera, CameraPose, OverlaySample};
use crate::ground::Ground;
use crate::math::{clamp01, Vec3};
use crate::mesh::{BlendMode, FxMesh};
use crate::timeline::FxFrame;
use std::fmt::Write as _;

/// 预览相机。
#[derive(Clone, Copy, Debug)]
pub enum PreviewView {
    Perspective {
        eye: Vec3,
        target: Vec3,
        up: Vec3,
        fov_deg: f64,
    },
    /// 正上方正交俯视，`half_extent` 为视野半宽（格）。
    TopDown { center: Vec3, half_extent: f64 },
}

impl PreviewView {
    /// 观察者基础相机叠加本帧镜头效果。
    pub fn from_pose(pose: &CameraPose, frame: &FxFrame) -> Self {
        let (eye, target, up, fov) = apply_camera(pose, &frame.camera);
        PreviewView::Perspective {
            eye,
            target,
            up,
            fov_deg: fov,
        }
    }
}

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<[f64; 3]>,
    depth: Vec<f64>,
}

struct Projected {
    x: f64,
    y: f64,
    /// 用于深度比较的正值（越小越近）。
    z: f64,
}

struct Camera {
    view: PreviewView,
    right: Vec3,
    up: Vec3,
    fwd: Vec3,
    w: f64,
    h: f64,
}

const NEAR: f64 = 0.05;

impl Camera {
    fn new(view: PreviewView, w: usize, h: usize) -> Self {
        let (right, up, fwd) = match view {
            PreviewView::Perspective {
                eye, target, up, ..
            } => {
                let fwd = (target - eye).normalize_or(Vec3::new(0.0, 0.0, -1.0));
                let right = fwd.cross(up).normalize_or(Vec3::new(1.0, 0.0, 0.0));
                (right, right.cross(fwd), fwd)
            }
            // 俯视：屏幕右 = +X，屏幕上 = -Z（北），视线 = -Y。
            PreviewView::TopDown { .. } => (
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, -1.0),
                Vec3::new(0.0, -1.0, 0.0),
            ),
        };
        Camera {
            view,
            right,
            up,
            fwd,
            w: w as f64,
            h: h as f64,
        }
    }

    /// 视空间坐标（x 右, y 上, z 前）。
    fn to_view(&self, p: Vec3) -> Vec3 {
        let origin = match self.view {
            PreviewView::Perspective { eye, .. } => eye,
            PreviewView::TopDown { center, .. } => center + Vec3::new(0.0, 512.0, 0.0),
        };
        let d = p - origin;
        Vec3::new(d.dot(self.right), d.dot(self.up), d.dot(self.fwd))
    }

    fn project(&self, v: Vec3) -> Projected {
        match self.view {
            PreviewView::Perspective { fov_deg, .. } => {
                let f = 1.0 / (fov_deg.to_radians() / 2.0).tan();
                let aspect = self.w / self.h;
                let nx = v.x * f / aspect / v.z;
                let ny = v.y * f / v.z;
                Projected {
                    x: (nx * 0.5 + 0.5) * self.w,
                    y: (0.5 - ny * 0.5) * self.h,
                    z: v.z,
                }
            }
            PreviewView::TopDown { half_extent, .. } => {
                let aspect = self.w / self.h;
                let nx = v.x / (half_extent * aspect);
                let ny = v.y / half_extent;
                Projected {
                    x: (nx * 0.5 + 0.5) * self.w,
                    y: (0.5 - ny * 0.5) * self.h,
                    z: v.z,
                }
            }
        }
    }

    fn near_clip(&self) -> bool {
        matches!(self.view, PreviewView::Perspective { .. })
    }
}

/// 对 [p, attr] 多边形按近平面裁剪。
fn clip_near(poly: &[(Vec3, [f64; 4])]) -> Vec<(Vec3, [f64; 4])> {
    let mut out = Vec::new();
    for i in 0..poly.len() {
        let (a, ca) = poly[i];
        let (b, cb) = poly[(i + 1) % poly.len()];
        let ain = a.z >= NEAR;
        let bin = b.z >= NEAR;
        if ain {
            out.push((a, ca));
        }
        if ain != bin {
            let t = (NEAR - a.z) / (b.z - a.z);
            let mut c = [0.0; 4];
            for k in 0..4 {
                c[k] = ca[k] + (cb[k] - ca[k]) * t;
            }
            out.push((a.lerp(b, t), c));
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Mode {
    Opaque,
    Blend(BlendMode),
}

impl Canvas {
    pub fn new(width: usize, height: usize, sky: [f64; 3]) -> Self {
        let mut rgb = vec![sky; width * height];
        for y in 0..height {
            let k = y as f64 / height as f64;
            for x in 0..width {
                rgb[y * width + x] = [
                    sky[0] * (1.0 - 0.3 * k),
                    sky[1] * (1.0 - 0.3 * k),
                    sky[2] * (1.0 - 0.2 * k),
                ];
            }
        }
        Canvas {
            width,
            height,
            rgb,
            depth: vec![f64::INFINITY; width * height],
        }
    }

    fn triangle(&mut self, cam: &Camera, tri: [(Vec3, [f64; 4]); 3], mode: Mode) {
        let view: Vec<(Vec3, [f64; 4])> = tri.iter().map(|(p, c)| (cam.to_view(*p), *c)).collect();
        let poly = if cam.near_clip() {
            clip_near(&view)
        } else {
            view
        };
        if poly.len() < 3 {
            return;
        }
        for k in 1..poly.len() - 1 {
            self.raster(cam, [poly[0], poly[k], poly[k + 1]], mode);
        }
    }

    fn raster(&mut self, cam: &Camera, v: [(Vec3, [f64; 4]); 3], mode: Mode) {
        let p: Vec<Projected> = v.iter().map(|(q, _)| cam.project(*q)).collect();
        let area = (p[1].x - p[0].x) * (p[2].y - p[0].y) - (p[2].x - p[0].x) * (p[1].y - p[0].y);
        if area.abs() < 1e-12 {
            return;
        }
        let min_x = p
            .iter()
            .map(|q| q.x)
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as usize;
        let max_x = p
            .iter()
            .map(|q| q.x)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(self.width as f64 - 1.0);
        let min_y = p
            .iter()
            .map(|q| q.y)
            .fold(f64::INFINITY, f64::min)
            .floor()
            .max(0.0) as usize;
        let max_y = p
            .iter()
            .map(|q| q.y)
            .fold(f64::NEG_INFINITY, f64::max)
            .ceil()
            .min(self.height as f64 - 1.0);
        if max_x < 0.0 || max_y < 0.0 {
            return;
        }
        let perspective = cam.near_clip();
        for y in min_y..=max_y as usize {
            for x in min_x..=max_x as usize {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((p[1].x - px) * (p[2].y - py) - (p[2].x - px) * (p[1].y - py)) / area;
                let w1 = ((p[2].x - px) * (p[0].y - py) - (p[0].x - px) * (p[2].y - py)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                // 透视校正插值。
                let (b0, b1, b2) = if perspective {
                    let (i0, i1, i2) = (w0 / p[0].z, w1 / p[1].z, w2 / p[2].z);
                    let s = i0 + i1 + i2;
                    (i0 / s, i1 / s, i2 / s)
                } else {
                    (w0, w1, w2)
                };
                let z = b0 * p[0].z + b1 * p[1].z + b2 * p[2].z;
                let idx = y * self.width + x;
                let mut c = [0.0; 4];
                for k in 0..4 {
                    c[k] = b0 * v[0].1[k] + b1 * v[1].1[k] + b2 * v[2].1[k];
                }
                match mode {
                    Mode::Opaque => {
                        if z < self.depth[idx] {
                            self.depth[idx] = z;
                            self.rgb[idx] = [c[0], c[1], c[2]];
                        }
                    }
                    Mode::Blend(b) => {
                        // 不写深度；轻微偏置让贴地层通过深度测试。
                        if z <= self.depth[idx] + 1e-3 * z.max(1.0) {
                            let a = clamp01(c[3]);
                            let d = &mut self.rgb[idx];
                            for k in 0..3 {
                                d[k] = match b {
                                    BlendMode::Alpha => d[k] * (1.0 - a) + c[k] * a,
                                    BlendMode::Additive => (d[k] + c[k] * a).min(1.0),
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    pub fn draw_mesh(&mut self, view: PreviewView, mesh: &FxMesh) {
        let cam = Camera::new(view, self.width, self.height);
        for t in mesh.indices.chunks_exact(3) {
            let tri = [0, 1, 2].map(|k| {
                let v = &mesh.vertices[t[k] as usize];
                (
                    mesh.pos(t[k]),
                    [
                        v.color[0] as f64,
                        v.color[1] as f64,
                        v.color[2] as f64,
                        v.color[3] as f64,
                    ],
                )
            });
            self.triangle(&cam, tri, Mode::Blend(mesh.hints.blend));
        }
    }

    /// 画地面（不透明）。方块列地形画顶面与侧面，连续地形画网格。
    pub fn draw_ground(
        &mut self,
        view: PreviewView,
        ground: &dyn Ground,
        min: [i64; 2],
        max: [i64; 2],
    ) {
        let cam = Camera::new(view, self.width, self.height);
        let light = Vec3::new(0.4, 0.85, 0.3).normalize_or(Vec3::Y);
        let shade = |base: [f64; 3], n: Vec3| {
            let k = 0.45 + 0.55 * n.dot(light).max(0.0);
            [base[0] * k, base[1] * k, base[2] * k, 1.0]
        };
        let top_color = |ix: i64, iz: i64, h: f64| {
            let checker = if (ix + iz).rem_euclid(2) == 0 {
                1.0
            } else {
                0.93
            };
            let lift = clamp01(0.5 + h * 0.08);
            [
                0.36 * checker * lift + 0.1,
                0.42 * checker * lift + 0.1,
                0.34 * checker * lift + 0.08,
            ]
        };
        match ground.column_size() {
            Some(cs) => {
                let (x0, x1) = (
                    (min[0] as f64 / cs).floor() as i64,
                    (max[0] as f64 / cs).ceil() as i64,
                );
                let (z0, z1) = (
                    (min[1] as f64 / cs).floor() as i64,
                    (max[1] as f64 / cs).ceil() as i64,
                );
                for ix in x0..x1 {
                    for iz in z0..z1 {
                        let (ax, az) = (ix as f64 * cs, iz as f64 * cs);
                        let Some(h) = ground.height_at(ax + cs * 0.5, az + cs * 0.5) else {
                            continue;
                        };
                        let c = shade(top_color(ix, iz, h), Vec3::Y);
                        let p = [
                            Vec3::new(ax, h, az),
                            Vec3::new(ax + cs, h, az),
                            Vec3::new(ax + cs, h, az + cs),
                            Vec3::new(ax, h, az + cs),
                        ];
                        self.triangle(&cam, [(p[0], c), (p[1], c), (p[2], c)], Mode::Opaque);
                        self.triangle(&cam, [(p[0], c), (p[2], c), (p[3], c)], Mode::Opaque);
                        // 侧面：画到邻列顶面（或下方 2 格）。
                        let sides = [
                            (
                                Vec3::new(1.0, 0.0, 0.0),
                                ax + cs,
                                az,
                                ax + cs,
                                az + cs,
                                (ax + cs * 1.5, az + cs * 0.5),
                            ),
                            (
                                Vec3::new(-1.0, 0.0, 0.0),
                                ax,
                                az + cs,
                                ax,
                                az,
                                (ax - cs * 0.5, az + cs * 0.5),
                            ),
                            (
                                Vec3::new(0.0, 0.0, 1.0),
                                ax + cs,
                                az + cs,
                                ax,
                                az + cs,
                                (ax + cs * 0.5, az + cs * 1.5),
                            ),
                            (
                                Vec3::new(0.0, 0.0, -1.0),
                                ax,
                                az,
                                ax + cs,
                                az,
                                (ax + cs * 0.5, az - cs * 0.5),
                            ),
                        ];
                        for (n, sx0, sz0, sx1, sz1, (nx, nz)) in sides {
                            let bottom = ground
                                .height_at(nx, nz)
                                .map_or(h - 2.0, |nh| nh.max(h - 64.0));
                            if bottom >= h {
                                continue;
                            }
                            let c = shade([0.42, 0.33, 0.24], n);
                            let q = [
                                Vec3::new(sx0, h, sz0),
                                Vec3::new(sx1, h, sz1),
                                Vec3::new(sx1, bottom, sz1),
                                Vec3::new(sx0, bottom, sz0),
                            ];
                            self.triangle(&cam, [(q[0], c), (q[1], c), (q[2], c)], Mode::Opaque);
                            self.triangle(&cam, [(q[0], c), (q[2], c), (q[3], c)], Mode::Opaque);
                        }
                    }
                }
            }
            None => {
                let step = 0.5;
                let nx = ((max[0] - min[0]) as f64 / step) as i64;
                let nz = ((max[1] - min[1]) as f64 / step) as i64;
                for i in 0..nx {
                    for j in 0..nz {
                        let x = min[0] as f64 + i as f64 * step;
                        let z = min[1] as f64 + j as f64 * step;
                        let pts = [(x, z), (x + step, z), (x + step, z + step), (x, z + step)];
                        let mut q = [Vec3::ZERO; 4];
                        let mut ok = true;
                        for (k, (px, pz)) in pts.iter().enumerate() {
                            match ground.height_at(*px, *pz) {
                                Some(h) => q[k] = Vec3::new(*px, h, *pz),
                                None => ok = false,
                            }
                        }
                        if !ok {
                            continue;
                        }
                        let n = (q[2] - q[0]).cross(q[1] - q[3]).normalize_or(Vec3::Y);
                        let n = if n.y < 0.0 { -n } else { n };
                        let c = shade(top_color((x.floor()) as i64, (z.floor()) as i64, q[0].y), n);
                        self.triangle(&cam, [(q[0], c), (q[1], c), (q[2], c)], Mode::Opaque);
                        self.triangle(&cam, [(q[0], c), (q[2], c), (q[3], c)], Mode::Opaque);
                    }
                }
            }
        }
    }

    pub fn apply_overlay(&mut self, ov: &OverlaySample) {
        let (w, h) = (self.width as f64, self.height as f64);
        for y in 0..self.height {
            for x in 0..self.width {
                let nx = (x as f64 + 0.5) / w * 2.0 - 1.0;
                let ny = (y as f64 + 0.5) / h * 2.0 - 1.0;
                let d = &mut self.rgb[y * self.width + x];
                let va = ov.vignette_alpha(nx, ny);
                for k in 0..3 {
                    d[k] = d[k] * (1.0 - va) + ov.vignette.color[k] * va;
                    d[k] = d[k] * (1.0 - ov.flash[3]) + ov.flash[k] * ov.flash[3];
                }
            }
        }
    }

    pub fn to_rgb8(&self) -> Vec<u8> {
        self.rgb
            .iter()
            .flat_map(|c| c.map(|v| (clamp01(v) * 255.0).round() as u8))
            .collect()
    }

    pub fn encode_png(&self) -> Vec<u8> {
        encode_png_rgb8(self.width as u32, self.height as u32, &self.to_rgb8())
    }
}

/// 渲染一帧：地面 + 特效网格 + 叠层。
pub fn render_frame(
    frame: &FxFrame,
    view: PreviewView,
    ground: &dyn Ground,
    ground_min: [i64; 2],
    ground_max: [i64; 2],
    size: (usize, usize),
    with_overlay: bool,
) -> Canvas {
    let mut canvas = Canvas::new(size.0, size.1, [0.62, 0.72, 0.86]);
    canvas.draw_ground(view, ground, ground_min, ground_max);
    for m in &frame.meshes {
        canvas.draw_mesh(view, m);
    }
    if with_overlay {
        canvas.apply_overlay(&frame.overlay);
    }
    canvas
}

// ---------------------------------------------------------------------------
// PNG（无压缩 deflate 存储块，无外部依赖）
// ---------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, e) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *e = c;
    }
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffff_ffff
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &d in data {
        a = (a + d as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

pub fn encode_png_rgb8(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        raw.extend_from_slice(&rgb[y * w as usize * 3..(y + 1) * w as usize * 3]);
    }
    let mut z = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, c) in chunks.iter().enumerate() {
        z.push(if i + 1 == chunks.len() { 1 } else { 0 });
        let len = c.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

// ---------------------------------------------------------------------------
// OBJ
// ---------------------------------------------------------------------------

/// 导出 OBJ（顶点色扩展 `v x y z r g b`，每个网格一个 `o`）。
pub fn meshes_to_obj(meshes: &[FxMesh]) -> String {
    let mut s = String::from("# studio-spatial-fx mesh dump\n");
    let mut base = 1u32;
    for m in meshes {
        let _ = writeln!(s, "o {}_{:?}", m.source_id, m.layer);
        for (i, v) in m.vertices.iter().enumerate() {
            let p = m.pos(i as u32);
            let _ = writeln!(
                s,
                "v {:.5} {:.5} {:.5} {:.4} {:.4} {:.4}",
                p.x, p.y, p.z, v.color[0], v.color[1], v.color[2]
            );
        }
        for v in &m.vertices {
            let _ = writeln!(s, "vt {:.5} {:.5}", v.uv[0], v.uv[1]);
        }
        for v in &m.vertices {
            let _ = writeln!(
                s,
                "vn {:.5} {:.5} {:.5}",
                v.normal[0], v.normal[1], v.normal[2]
            );
        }
        for t in m.indices.chunks_exact(3) {
            let (a, b, c) = (t[0] + base, t[1] + base, t[2] + base);
            let _ = writeln!(s, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}");
        }
        base += m.vertices.len() as u32;
    }
    s
}
