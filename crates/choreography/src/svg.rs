//! Debug preview: orthographic, flat-shaded SVG of a frame's draw list.
//! Not a renderer — only for quickly eyeballing poses and layouts.

use crate::math::{cos, sin, Vec3};
use crate::sample::Frame;
use std::fmt::Write;

const FACES: [[usize; 4]; 6] = [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]];

/// `yaw`/`pitch` in degrees orbit the view around the scene; `ground_y` draws a grid.
pub fn frame_svg(frame: &Frame, yaw: f64, pitch: f64, ground_y: f64, size: u32) -> String {
    let (yr, pr) = (yaw.to_radians(), pitch.to_radians());
    // View basis: right, up, toward-viewer.
    let fwd = Vec3::new(sin(yr) * cos(pr), sin(pr), cos(yr) * cos(pr));
    let right = Vec3::Y.cross(fwd).normalized_or(Vec3::X);
    let up = fwd.cross(right);
    let project = |p: Vec3| (p.dot(right), -p.dot(up), p.dot(fwd));
    let light = Vec3::new(0.4, 0.8, 0.45).normalized_or(Vec3::Y);

    // (depth, 2D points, fill, alpha)
    type Poly = (f64, Vec<(f64, f64)>, String, f64);
    let mut polys: Vec<Poly> = Vec::new();
    for d in &frame.draws {
        let m = &d.matrix;
        let corner = |i: usize| {
            let l = Vec3::new(if i & 4 != 0 { 0.5 } else { -0.5 }, if i & 2 != 0 { 0.5 } else { -0.5 }, if i & 1 != 0 { 0.5 } else { -0.5 });
            Vec3::new(
                f64::from(m[0]) * l.x + f64::from(m[4]) * l.y + f64::from(m[8]) * l.z + f64::from(m[12]),
                f64::from(m[1]) * l.x + f64::from(m[5]) * l.y + f64::from(m[9]) * l.z + f64::from(m[13]),
                f64::from(m[2]) * l.x + f64::from(m[6]) * l.y + f64::from(m[10]) * l.z + f64::from(m[14]),
            )
        };
        let c: Vec<Vec3> = (0..8).map(corner).collect();
        for f in FACES {
            let (a, b, cc) = (c[f[0]], c[f[1]], c[f[2]]);
            let mut n = (b - a).cross(cc - a).normalized_or(Vec3::ZERO);
            let center = (c[f[0]] + c[f[1]] + c[f[2]] + c[f[3]]) * 0.25;
            let mid = (0..8).fold(Vec3::ZERO, |s, i| s + c[i]) * 0.125;
            if n.dot(center - mid) < 0.0 {
                n = -n;
            }
            if n.dot(fwd) <= 0.0 {
                continue;
            }
            let shade = if d.emissive { 1.0 } else { 0.55 + 0.45 * n.dot(light).max(0.0) };
            let col = format!(
                "#{:02x}{:02x}{:02x}",
                ((d.color[0] * shade).clamp(0.0, 1.0) * 255.0) as u8,
                ((d.color[1] * shade).clamp(0.0, 1.0) * 255.0) as u8,
                ((d.color[2] * shade).clamp(0.0, 1.0) * 255.0) as u8
            );
            let pts: Vec<(f64, f64)> = f.iter().map(|&i| {
                let (x, y, _) = project(c[i]);
                (x, y)
            }).collect();
            polys.push((project(center).2, pts, col, d.alpha));
        }
    }
    polys.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut grid = Vec::new();
    for i in -6..=6 {
        let k = f64::from(i);
        grid.push((Vec3::new(k, ground_y, -6.0), Vec3::new(k, ground_y, 6.0)));
        grid.push((Vec3::new(-6.0, ground_y, k), Vec3::new(6.0, ground_y, k)));
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in polys.iter().flat_map(|p| p.1.iter()) {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
        x1 = x1.max(p.0);
        y1 = y1.max(p.1);
    }
    if x0 > x1 {
        (x0, y0, x1, y1) = (-3.0, -4.0, 3.0, 1.0);
    }
    let pad = 0.6;
    let (w, h) = (x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad);
    let span = w.max(h);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let s = f64::from(size) / span;
    let tx = |x: f64| (x - cx) * s + f64::from(size) / 2.0;
    let ty = |y: f64| (y - cy) * s + f64::from(size) / 2.0;

    let mut out = String::new();
    let _ = writeln!(out, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">"#);
    let _ = writeln!(out, r##"<rect width="100%" height="100%" fill="#14161c"/>"##);
    for (a, b) in grid {
        let (ax, ay, _) = project(a);
        let (bx, by, _) = project(b);
        let _ = writeln!(out, r##"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="#2c3140" stroke-width="1"/>"##, tx(ax), ty(ay), tx(bx), ty(by));
    }
    for (_, pts, col, alpha) in &polys {
        let p: Vec<String> = pts.iter().map(|(x, y)| format!("{:.1},{:.1}", tx(*x), ty(*y))).collect();
        let _ = writeln!(out, r##"<polygon points="{}" fill="{col}" fill-opacity="{alpha:.3}" stroke="#0b0c10" stroke-opacity="{:.3}" stroke-width="0.6"/>"##, p.join(" "), alpha * 0.5);
    }
    let _ = writeln!(out, r##"<text x="8" y="18" fill="#c8cbd6" font-family="monospace" font-size="13">tick {:.2} · {} draws</text>"##, frame.tick, frame.draws.len());
    out.push_str("</svg>\n");
    out
}
