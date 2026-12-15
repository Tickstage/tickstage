//! Debug-only SVG snapshot (flat-shaded painter's algorithm through the scene
//! camera). It exists so a scene can be eyeballed without the wgpu renderer;
//! it is not the production renderer and makes no fidelity promises.

use crate::frame::Frame;
use crate::math::{cos, sin, Vec3};
use crate::scene::{Color, Scene};
use std::fmt::Write;

#[derive(Clone, Copy, Debug)]
pub struct PreviewOptions {
    pub width: u32,
    pub height: u32,
    /// Half extent of the drawn ground grid, in blocks.
    pub ground_extent: f64,
    pub max_particles: usize,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        PreviewOptions {
            width: 960,
            height: 540,
            ground_extent: 72.0,
            max_particles: 60_000,
        }
    }
}

struct Cam {
    eye: Vec3,
    f: Vec3,
    r: Vec3,
    u: Vec3,
    focal: f64,
    cx: f64,
    cy: f64,
}

impl Cam {
    fn project(&self, p: Vec3) -> Option<(f64, f64, f64)> {
        let d = p - self.eye;
        let z = d.dot(self.f);
        if z < 0.05 {
            return None;
        }
        Some((
            self.cx + d.dot(self.r) / z * self.focal,
            self.cy - d.dot(self.u) / z * self.focal,
            z,
        ))
    }
}

fn hex(c: [f64; 3]) -> String {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn shade(c: Color, k: f64, sky: Color, fog: f64) -> String {
    hex([0, 1, 2].map(|i| (c[i] * k) * (1.0 - fog) + sky[i] * fog))
}

fn fog_at(dist: f64) -> f64 {
    ((dist - 18.0) / 90.0).clamp(0.0, 0.65)
}

const FACES: [(Vec3, [usize; 4], f64); 6] = [
    (Vec3::new(0.0, 1.0, 0.0), [2, 3, 7, 6], 1.0),
    (Vec3::new(0.0, -1.0, 0.0), [0, 4, 5, 1], 0.45),
    (Vec3::new(1.0, 0.0, 0.0), [1, 5, 7, 3], 0.82),
    (Vec3::new(-1.0, 0.0, 0.0), [0, 2, 6, 4], 0.7),
    (Vec3::new(0.0, 0.0, 1.0), [4, 6, 7, 5], 0.62),
    (Vec3::new(0.0, 0.0, -1.0), [0, 1, 3, 2], 0.76),
];

fn unit_corner(i: usize) -> Vec3 {
    Vec3::new(
        if i & 1 != 0 { 0.5 } else { -0.5 },
        if i & 2 != 0 { 0.5 } else { -0.5 },
        if i & 4 != 0 { 0.5 } else { -0.5 },
    )
}

/// Pushes the camera-facing faces of a box given by a corner mapping.
fn push_box(
    cam: &Cam,
    sky: Color,
    color: Color,
    corner: impl Fn(Vec3) -> Vec3,
    normal: impl Fn(Vec3) -> Vec3,
    out: &mut Vec<(f64, String)>,
) {
    let corners: Vec<Vec3> = (0..8).map(|i| corner(unit_corner(i))).collect();
    for (n, idx, k) in FACES {
        let center = idx.iter().fold(Vec3::ZERO, |a, &i| a + corners[i]) * 0.25;
        let wn = normal(n);
        if wn.dot(cam.eye - center) <= 0.0 {
            continue;
        }
        let pts: Option<Vec<_>> = idx.iter().map(|&i| cam.project(corners[i])).collect();
        let Some(pts) = pts else { continue };
        let dist = (center - cam.eye).length();
        let mut s = String::from("<polygon points=\"");
        for (x, y, _) in &pts {
            let _ = write!(s, "{x:.1},{y:.1} ");
        }
        let fill = shade(color, k, sky, fog_at(dist));
        let _ = write!(
            s,
            "\" fill=\"{fill}\" stroke=\"{fill}\" stroke-width=\"0.6\"/>"
        );
        out.push((dist, s));
    }
}

pub fn render_svg(scene: &Scene, frame: &Frame, opts: &PreviewOptions) -> String {
    let (w, h) = (f64::from(opts.width), f64::from(opts.height));
    let pose = &frame.camera;
    let f = (pose.target - pose.eye).normalize();
    let mut r = f.cross(Vec3::Y).normalize();
    if r.length() == 0.0 {
        r = Vec3::X;
    }
    let half = pose.fov.to_radians() * 0.5;
    let cam = Cam {
        eye: pose.eye,
        f,
        r,
        u: r.cross(f),
        focal: (h * 0.5) * cos(half) / sin(half),
        cx: w * 0.5,
        cy: h * 0.5,
    };
    let env = &scene.environment;
    let sky = env.sky;

    let mut svg = String::new();
    let _ = write!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\
         <defs><linearGradient id=\"sky\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">\
         <stop offset=\"0\" stop-color=\"{}\"/><stop offset=\"1\" stop-color=\"{}\"/></linearGradient></defs>\
         <rect width=\"{w}\" height=\"{h}\" fill=\"url(#sky)\"/>",
        hex(sky.map(|c| c * 0.8)),
        hex(sky.map(|c| c + (1.0 - c) * 0.35)),
    );

    // Ground tiles first, far to near: everything else stands on the plane.
    let mut ground = Vec::new();
    let step = 2.0;
    let n = (opts.ground_extent / step).ceil() as i64;
    let (gx, gz) = (
        (pose.target.x / step).round() * step,
        (pose.target.z / step).round() * step,
    );
    for i in -n..n {
        for j in -n..n {
            let x0 = gx + i as f64 * step;
            let z0 = gz + j as f64 * step;
            let quad = [
                (x0, z0),
                (x0 + step, z0),
                (x0 + step, z0 + step),
                (x0, z0 + step),
            ];
            let pts: Option<Vec<_>> = quad
                .iter()
                .map(|&(x, z)| cam.project(Vec3::new(x, env.ground_y, z)))
                .collect();
            let Some(pts) = pts else { continue };
            let center = Vec3::new(x0 + step * 0.5, env.ground_y, z0 + step * 0.5);
            let dist = (center - cam.eye).length();
            let k = if (i + j).rem_euclid(2) == 0 { 1.0 } else { 0.9 };
            let fill = shade(env.ground, k, sky, fog_at(dist));
            let mut s = String::from("<polygon points=\"");
            for (x, y, _) in &pts {
                let _ = write!(s, "{x:.1},{y:.1} ");
            }
            let _ = write!(
                s,
                "\" fill=\"{fill}\" stroke=\"{fill}\" stroke-width=\"0.6\"/>"
            );
            ground.push((dist, s));
        }
    }
    ground.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, s) in ground {
        svg.push_str(&s);
    }

    let mut items: Vec<(f64, String)> = Vec::new();
    for b in &scene.blocks {
        push_box(
            &cam,
            sky,
            b.color,
            |c| b.position + c.mul_elem(b.size),
            |n| n,
            &mut items,
        );
    }
    for (d, inst) in scene.displays.iter().zip(&frame.displays) {
        let m = inst.model.map(f64::from);
        let apply = |c: Vec3| {
            Vec3::new(
                m[0] * c.x + m[4] * c.y + m[8] * c.z + m[12],
                m[1] * c.x + m[5] * c.y + m[9] * c.z + m[13],
                m[2] * c.x + m[6] * c.y + m[10] * c.z + m[14],
            )
        };
        let origin = apply(Vec3::ZERO);
        let normal = |n: Vec3| apply(n) - origin;
        push_box(&cam, sky, d.color, apply, normal, &mut items);
    }
    for p in frame.particles.iter().take(opts.max_particles) {
        let pos = Vec3::new(
            f64::from(p.position[0]),
            f64::from(p.position[1]),
            f64::from(p.position[2]),
        );
        let Some((x, y, z)) = cam.project(pos) else {
            continue;
        };
        let radius = (f64::from(p.size) * 0.5 * cam.focal / z).max(0.6);
        let fill = shade(p.color.map(f64::from), 1.0, sky, fog_at(z) * 0.5);
        items.push((
            z,
            format!(
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{radius:.2}\" fill=\"{fill}\" fill-opacity=\"{:.2}\"/>",
                p.alpha
            ),
        ));
    }
    items.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, s) in items {
        svg.push_str(&s);
    }
    let _ = write!(
        svg,
        "<text x=\"10\" y=\"{:.0}\" font-family=\"monospace\" font-size=\"13\" fill=\"#ffffff\" fill-opacity=\"0.8\">\
         studio-core debug preview · {} · tick {:.2} · {} particles</text></svg>",
        h - 10.0,
        scene.id,
        frame.tick,
        frame.particles.len()
    );
    svg
}
