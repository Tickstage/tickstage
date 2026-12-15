//! 无 GPU 的软件光栅预览，用来目检样例形体、配色与动画（不是正式渲染器）。
//!
//! 用法：`cargo run -p studio-model --example preview -- <model.bbmodel> <events.json|-> <out.png> <tick>...`
//! 输出一张横向拼接的联系表，每格一个 tick。事件参数为 `-` 时不用导演：
//! 以静止姿态叠加第一段动画（若有）渲染任意模型，相机按包围盒取景。

use studio_model::math::{self, Vec3};
use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
use studio_model::{Blend, DrawBatch, FrameGeometry, Model};

const W: usize = 360;
const H: usize = 300;

struct Canvas {
    color: Vec<[f32; 3]>,
    depth: Vec<f32>,
}

struct Cam {
    eye: Vec3,
    r: Vec3,
    u: Vec3,
    f: Vec3,
    focal: f32,
}

impl Cam {
    fn new(eye: Vec3, target: Vec3, fov: f32) -> Self {
        let f = math::normalize(math::sub(target, eye));
        let r = math::normalize(math::cross(f, [0.0, 1.0, 0.0]));
        let u = math::cross(r, f);
        Self { eye, r, u, f, focal: (H as f32 * 0.5) / (fov.to_radians() * 0.5).tan() }
    }
    fn project(&self, p: Vec3) -> Option<[f32; 3]> {
        let d = math::sub(p, self.eye);
        let z = math::dot(d, self.f);
        if z < 0.05 {
            return None;
        }
        Some([W as f32 * 0.5 + math::dot(d, self.r) * self.focal / z, H as f32 * 0.5 - math::dot(d, self.u) * self.focal / z, z])
    }
}

fn sample(model: &Model, b: &DrawBatch, uv: [f32; 2]) -> [f32; 4] {
    let Some(t) = b.material.texture.and_then(|i| model.textures.get(i)) else { return [1.0; 4] };
    let Some(px) = &t.rgba else { return [1.0, 0.0, 1.0, 1.0] };
    let (mut u, mut v) = (uv[0], uv[1]);
    if b.uv_wrap {
        u = u.rem_euclid(1.0);
        v = v.rem_euclid(1.0);
    }
    let x = ((u * t.width as f32).floor() as i64).clamp(0, t.width as i64 - 1) as usize;
    let y = ((v * t.height as f32).floor() as i64).clamp(0, t.height as i64 - 1) as usize;
    let i = (y * t.width as usize + x) * 4;
    [px[i] as f32 / 255.0, px[i + 1] as f32 / 255.0, px[i + 2] as f32 / 255.0, px[i + 3] as f32 / 255.0]
}

fn edge(a: [f32; 3], b: [f32; 3], x: f32, y: f32) -> f32 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}

fn draw_tri(c: &mut Canvas, cam: &Cam, model: &Model, b: &DrawBatch, idx: [usize; 3], light: Vec3) {
    let vs = [&b.vertices[idx[0]], &b.vertices[idx[1]], &b.vertices[idx[2]]];
    let Some(p0) = cam.project(vs[0].position) else { return };
    let Some(p1) = cam.project(vs[1].position) else { return };
    let Some(p2) = cam.project(vs[2].position) else { return };
    let area = edge(p0, p1, p2[0], p2[1]);
    if area.abs() < 1e-6 {
        return;
    }
    let n = vs[0].normal;
    let lit = if b.material.fullbright { 1.0 } else { (0.55 + 0.5 * math::dot(n, light).max(0.0)).min(1.0) };
    let (minx, maxx) = (p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as usize, p0[0].max(p1[0]).max(p2[0]).ceil().min(W as f32 - 1.0) as usize);
    let (miny, maxy) = (p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as usize, p0[1].max(p1[1]).max(p2[1]).ceil().min(H as f32 - 1.0) as usize);
    for y in miny..=maxy {
        for x in minx..=maxx {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = edge(p1, p2, fx, fy) / area;
            let w1 = edge(p2, p0, fx, fy) / area;
            let w2 = edge(p0, p1, fx, fy) / area;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            // 透视校正插值
            let iz = w0 / p0[2] + w1 / p1[2] + w2 / p2[2];
            let z = 1.0 / iz;
            let pi = y * W + x;
            if z >= c.depth[pi] {
                continue;
            }
            let uv = [
                (w0 * vs[0].uv[0] / p0[2] + w1 * vs[1].uv[0] / p1[2] + w2 * vs[2].uv[0] / p2[2]) * z,
                (w0 * vs[0].uv[1] / p0[2] + w1 * vs[1].uv[1] / p1[2] + w2 * vs[2].uv[1] / p2[2]) * z,
            ];
            let t = sample(model, b, uv);
            let col = [t[0] * b.color[0] * lit, t[1] * b.color[1] * lit, t[2] * b.color[2] * lit];
            let a = t[3] * b.color[3];
            let dst = &mut c.color[pi];
            match b.material.blend {
                Blend::Opaque | Blend::Cutout => {
                    if a < 0.1 {
                        continue;
                    }
                    *dst = col;
                    c.depth[pi] = z;
                }
                Blend::Translucent => {
                    for k in 0..3 {
                        dst[k] = dst[k] * (1.0 - a) + col[k] * a;
                    }
                }
                Blend::Additive => {
                    for k in 0..3 {
                        dst[k] += col[k] * a;
                    }
                }
            }
        }
    }
}

fn render(model: &Model, g: &FrameGeometry, owner: Option<Vec3>, focus: Vec3, radius: f32) -> Canvas {
    let mut c = Canvas { color: vec![[0.0; 3]; W * H], depth: vec![f32::INFINITY; W * H] };
    for y in 0..H {
        let t = y as f32 / H as f32;
        for x in 0..W {
            c.color[y * W + x] = [0.05 + 0.05 * t, 0.06 + 0.06 * t, 0.12 + 0.06 * t];
        }
    }
    let dir = math::normalize([2.6, 1.6, 4.2]);
    let cam = Cam::new(math::add(focus, math::scale3(dir, radius * 2.6)), focus, 50.0);
    let light = math::normalize([0.35, 1.0, 0.55]);
    // 持有者示意（灰色立柱）与地面格线
    let mut solid: Vec<DrawBatch> = Vec::new();
    if let Some(owner) = owner {
        let mut b = DrawBatch {
            material: studio_model::MaterialKey { texture: None, frame: 0, blend: Blend::Opaque, fullbright: false, double_sided: false },
            color: [0.32, 0.3, 0.36, 1.0],
            uv_wrap: false,
            vertices: vec![],
            indices: vec![],
        };
        let (lo, hi) = (math::add(owner, [-0.3, 0.0, -0.2]), math::add(owner, [0.3, 1.8, 0.2]));
        let corners = |m: [usize; 3]| [if m[0] == 0 { lo[0] } else { hi[0] }, if m[1] == 0 { lo[1] } else { hi[1] }, if m[2] == 0 { lo[2] } else { hi[2] }];
        let faces = [
            ([[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]], [0.0, 0.0, 1.0]),
            ([[1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]], [0.0, 0.0, -1.0]),
            ([[1, 0, 1], [1, 0, 0], [1, 1, 0], [1, 1, 1]], [1.0, 0.0, 0.0]),
            ([[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]], [-1.0, 0.0, 0.0]),
            ([[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]], [0.0, 1.0, 0.0]),
        ];
        for (q, n) in faces {
            let base = b.vertices.len();
            for m in q {
                b.vertices.push(studio_model::Vertex { position: corners(m), normal: n, uv: [0.0; 2], color: b.color });
            }
            b.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3].map(|x| x as u32));
        }
        solid.push(b);
    }
    for b in solid.iter().chain(g.batches.iter().filter(|b| b.material.blend.order() == 0)) {
        for t in b.indices.chunks_exact(3) {
            draw_tri(&mut c, &cam, model, b, [t[0] as usize, t[1] as usize, t[2] as usize], light);
        }
    }
    // 半透明与加色：三角形按视深由远到近
    let mut tris: Vec<(f32, &DrawBatch, [usize; 3])> = Vec::new();
    for b in g.batches.iter().filter(|b| b.material.blend.order() > 0) {
        for t in b.indices.chunks_exact(3) {
            let idx = [t[0] as usize, t[1] as usize, t[2] as usize];
            let cen = idx.iter().fold([0.0; 3], |s, &i| math::add(s, math::scale3(b.vertices[i].position, 1.0 / 3.0)));
            tris.push((math::dot(math::sub(cen, cam.eye), cam.f), b, idx));
        }
    }
    tris.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, b, idx) in tris {
        draw_tri(&mut c, &cam, model, b, idx, light);
    }
    // 挂点：小十字（可见为金色，隐藏为暗红）
    for l in &g.locators {
        if let Some(p) = cam.project(l.position) {
            let col = if l.visible { [1.0, 0.85, 0.3] } else { [0.6, 0.1, 0.1] };
            for d in -2i32..=2 {
                for (x, y) in [(p[0] as i32 + d, p[1] as i32), (p[0] as i32, p[1] as i32 + d)] {
                    if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
                        c.color[y as usize * W + x as usize] = col;
                    }
                }
            }
        }
    }
    c
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("用法：preview <model.bbmodel> <events.json> <out.png> <tick>...");
        std::process::exit(2);
    }
    let model = Model::load_file(&args[1]).expect("读取模型");
    for d in &model.diagnostics {
        eprintln!("{d}");
    }
    let script = (args[2] != "-").then(|| WardScript::parse(&std::fs::read_to_string(&args[2]).expect("读取事件")).expect("解析事件"));
    let dir = script.as_ref().map(|s| WardDirector::new(&model, s.events.clone(), WardTiming::default()).expect("样例模型"));
    let ticks: Vec<f64> = args[4..].iter().map(|s| s.parse().expect("tick")).collect();
    let cols = ticks.len().min(6);
    let rows = ticks.len().div_ceil(cols);
    let (cw, ch) = (W * cols, H * rows);
    let mut img = vec![0u8; cw * ch * 4];
    for (n, &t) in ticks.iter().enumerate() {
        let c = match (&script, &dir) {
            (Some(s), Some(d)) => {
                let anchor = |tk: f64| s.owner_position(tk);
                let fr = d.frame(t, &anchor);
                eprintln!("tick {t}: {:?}, {} 三角形, {} 批次", fr.phase, fr.geometry.triangle_count(), fr.geometry.batches.len());
                let o = s.owner_position(t);
                render(&model, &fr.geometry, Some(o), math::add(o, [0.0, 1.2, 0.0]), 1.9)
            }
            _ => {
                let mut pb = studio_model::Playback::default();
                if !model.animations.is_empty() {
                    pb.layers.push(studio_model::Layer::new(0, 0.0));
                }
                let g = model.frame(&pb, t, studio_model::Mat4::IDENTITY);
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for v in g.batches.iter().flat_map(|b| &b.vertices) {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v.position[k]);
                        hi[k] = hi[k].max(v.position[k]);
                    }
                }
                if lo[0] > hi[0] {
                    (lo, hi) = ([0.0; 3], [1.0; 3]);
                }
                eprintln!("tick {t}: {} 三角形, {} 批次", g.triangle_count(), g.batches.len());
                let focus = math::scale3(math::add(lo, hi), 0.5);
                render(&model, &g, None, focus, (math::length(math::sub(hi, lo)) * 0.5).max(0.2))
            }
        };
        let (ox, oy) = ((n % cols) * W, (n / cols) * H);
        for y in 0..H {
            for x in 0..W {
                let p = c.color[y * W + x];
                let i = ((oy + y) * cw + ox + x) * 4;
                for k in 0..3 {
                    img[i + k] = (p[k].clamp(0.0, 1.0) * 255.0) as u8;
                }
                img[i + 3] = 255;
            }
        }
    }
    let f = std::fs::File::create(&args[3]).expect("创建输出");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), cw as u32, ch as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&img).unwrap();
}
