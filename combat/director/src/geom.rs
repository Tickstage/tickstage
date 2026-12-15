//! 几何：单位网格库、矩阵小工具、逐帧动态网格桶、绘制部件 `Part`。

use studio_render::{ExtMeshData, Mat4};

use crate::math::{self, V3};

/// 内置单位网格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Unit {
    /// 单位立方体 [-0.5,0.5]³（走 studio-render 的 Cube 路径，支持贴图）。
    Cube,
    /// 八面体，半径 1，Y 方向 ±1。
    Octa,
    /// 六棱晶柱：底面 y=0 → 柱身到 0.72 → 尖顶 y=1，半径 1。
    Crystal,
    /// 双锥晶体：y=-1..1，腰部半径 1（六边）。
    Bipyramid,
    /// 20 面体细分一次，半径 1。
    Sphere,
    /// 开口圆柱，半径 1，y=0..1。
    Cylinder,
    /// 圆锥，底半径 1 于 y=0，尖顶 y=1。
    Cone,
    /// XZ 平面圆盘，半径 1。
    Disc,
    /// 环带：XZ 平面，内径 0.82 外径 1。
    Ring,
}

pub const UNITS: &[Unit] = &[
    Unit::Octa,
    Unit::Crystal,
    Unit::Bipyramid,
    Unit::Sphere,
    Unit::Cylinder,
    Unit::Cone,
    Unit::Disc,
    Unit::Ring,
];

pub fn unit_mesh(u: Unit) -> ExtMeshData {
    let mut m = ExtMeshData::new();
    let w = [1.0f32; 4];
    match u {
        Unit::Cube => {}
        Unit::Octa => {
            let v = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
            let f = [[0, 2, 4], [4, 2, 1], [1, 2, 5], [5, 2, 0], [4, 3, 0], [1, 3, 4], [5, 3, 1], [0, 3, 5]];
            for t in f {
                let a = m.push_vertex(v[t[0]], [0.0, 0.0], w);
                let b = m.push_vertex(v[t[1]], [0.0, 0.0], w);
                let c = m.push_vertex(v[t[2]], [0.0, 0.0], w);
                m.push_triangle(a, b, c);
            }
        }
        Unit::Crystal | Unit::Bipyramid => {
            let n = 6;
            let ring = |y: f32| -> Vec<V3> {
                (0..n)
                    .map(|i| {
                        let a = i as f32 / n as f32 * std::f32::consts::TAU;
                        [a.cos(), y, a.sin()]
                    })
                    .collect()
            };
            let (lo, hi, top, bot) = if u == Unit::Crystal { (0.0, 0.72, 1.0, None) } else { (0.0, 0.0, 1.0, Some(-1.0)) };
            let r0 = ring(lo);
            let r1 = ring(hi);
            for i in 0..n {
                let j = (i + 1) % n;
                if hi > lo {
                    flat_quad(&mut m, r0[i], r0[j], r1[j], r1[i]);
                }
                flat_tri(&mut m, r1[i], r1[j], [0.0, top, 0.0]);
                match bot {
                    Some(b) => flat_tri(&mut m, r0[j], r0[i], [0.0, b, 0.0]),
                    None => flat_tri(&mut m, r0[j], r0[i], [0.0, lo, 0.0]),
                }
            }
        }
        Unit::Sphere => {
            let t = (1.0 + 5f32.sqrt()) / 2.0;
            let mut v: Vec<V3> = vec![
                [-1.0, t, 0.0], [1.0, t, 0.0], [-1.0, -t, 0.0], [1.0, -t, 0.0],
                [0.0, -1.0, t], [0.0, 1.0, t], [0.0, -1.0, -t], [0.0, 1.0, -t],
                [t, 0.0, -1.0], [t, 0.0, 1.0], [-t, 0.0, -1.0], [-t, 0.0, 1.0],
            ];
            for p in &mut v {
                *p = math::norm(*p);
            }
            let f: [[usize; 3]; 20] = [
                [0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
                [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1],
            ];
            for tri in f {
                let (a, b, c) = (v[tri[0]], v[tri[1]], v[tri[2]]);
                let ab = math::norm(math::mul(math::add(a, b), 0.5));
                let bc = math::norm(math::mul(math::add(b, c), 0.5));
                let ca = math::norm(math::mul(math::add(c, a), 0.5));
                flat_tri(&mut m, a, ab, ca);
                flat_tri(&mut m, ab, b, bc);
                flat_tri(&mut m, ca, bc, c);
                flat_tri(&mut m, ab, bc, ca);
            }
        }
        Unit::Cylinder | Unit::Cone => {
            let n = 20;
            for i in 0..n {
                let a0 = i as f32 / n as f32 * std::f32::consts::TAU;
                let a1 = (i + 1) as f32 / n as f32 * std::f32::consts::TAU;
                let p0 = [a0.cos(), 0.0, a0.sin()];
                let p1 = [a1.cos(), 0.0, a1.sin()];
                if u == Unit::Cylinder {
                    let v0 = i as f32 / n as f32;
                    let v1 = (i + 1) as f32 / n as f32;
                    let a = m.push_vertex(p0, [v0, 1.0], w);
                    let b = m.push_vertex(p1, [v1, 1.0], w);
                    let c = m.push_vertex([p1[0], 1.0, p1[2]], [v1, 0.0], w);
                    let d = m.push_vertex([p0[0], 1.0, p0[2]], [v0, 0.0], w);
                    m.push_triangle(a, b, c);
                    m.push_triangle(a, c, d);
                } else {
                    flat_tri(&mut m, p1, p0, [0.0, 1.0, 0.0]);
                    flat_tri(&mut m, p0, p1, [0.0, 0.0, 0.0]);
                }
            }
        }
        Unit::Disc | Unit::Ring => {
            let n = 40;
            let inner = if u == Unit::Ring { 0.82 } else { 0.0 };
            for i in 0..n {
                let a0 = i as f32 / n as f32 * std::f32::consts::TAU;
                let a1 = (i + 1) as f32 / n as f32 * std::f32::consts::TAU;
                let o0 = [a0.cos(), 0.0, a0.sin()];
                let o1 = [a1.cos(), 0.0, a1.sin()];
                if inner > 0.0 {
                    flat_quad(&mut m, math::mul(o0, inner), math::mul(o1, inner), o1, o0);
                } else {
                    flat_tri(&mut m, [0.0, 0.0, 0.0], o1, o0);
                }
            }
        }
    }
    m
}

fn flat_tri(m: &mut ExtMeshData, a: V3, b: V3, c: V3) {
    let w = [1.0f32; 4];
    let i = m.push_vertex(a, [0.0, 0.0], w);
    let j = m.push_vertex(b, [1.0, 0.0], w);
    let k = m.push_vertex(c, [0.5, 1.0], w);
    m.push_triangle(i, j, k);
}

fn flat_quad(m: &mut ExtMeshData, a: V3, b: V3, c: V3, d: V3) {
    flat_tri(m, a, b, c);
    flat_tri(m, a, c, d);
}

// ---- 矩阵 ----

pub fn trs(t: V3, euler_deg: V3, s: V3) -> Mat4 {
    Mat4::translation(t) * Mat4::rotation_euler_zyx(euler_deg) * Mat4::scale(s)
}

/// 局部 +Y 轴对齐到 `dir`，再做缩放。
pub fn align_y(origin: V3, dir: V3, s: V3) -> Mat4 {
    let y = math::norm(dir);
    let helper = if y[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let x = math::norm(math::cross(helper, y));
    let z = math::cross(x, y);
    let r = Mat4::from_cols([
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [z[0], z[1], z[2], 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    Mat4::translation(origin) * r * Mat4::scale(s)
}

pub fn yaw_m(yaw_deg: f32) -> Mat4 {
    Mat4::rotation_y(yaw_deg)
}

/// 绘制部件：单位网格 + 变换 + 材质。演员、Boss、基元都输出部件，渲染端统一转换。
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub unit: Unit,
    pub m: Mat4,
    pub color: [f32; 4],
    pub emissive: f32,
    pub blend: Blend,
    /// 第一人称时隐藏（属于被附身演员的头/躯干）。
    pub owner_hidden_fp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Blend {
    Opaque,
    Alpha,
    Additive,
}

impl Part {
    pub fn new(unit: Unit, m: Mat4, color: [f32; 3]) -> Part {
        Part { unit, m, color: [color[0], color[1], color[2], 1.0], emissive: 0.0, blend: Blend::Opaque, owner_hidden_fp: false }
    }
    pub fn glow(mut self, e: f32) -> Part {
        self.emissive = e;
        self
    }
    pub fn additive(mut self, a: f32) -> Part {
        self.blend = Blend::Additive;
        self.color[3] = a;
        self
    }
    pub fn alpha(mut self, a: f32) -> Part {
        self.blend = Blend::Alpha;
        self.color[3] = a;
        self
    }
    pub fn fp_hidden(mut self) -> Part {
        self.owner_hidden_fp = true;
        self
    }
    pub fn center(&self) -> V3 {
        self.m.transform_point([0.0, 0.0, 0.0])
    }
}

/// 逐帧动态网格（顶点色，世界坐标）。
#[derive(Default)]
pub struct Bucket {
    pub mesh: ExtMeshData,
}

impl Bucket {
    pub fn clear(&mut self) {
        self.mesh.clear();
    }
    pub fn tri(&mut self, a: V3, b: V3, c: V3, ca: [f32; 4], cb: [f32; 4], cc: [f32; 4]) {
        let i = self.mesh.push_vertex(a, [0.0, 0.0], ca);
        let j = self.mesh.push_vertex(b, [1.0, 0.0], cb);
        let k = self.mesh.push_vertex(c, [0.5, 1.0], cc);
        self.mesh.push_triangle(i, j, k);
    }
    pub fn quad(&mut self, a: V3, b: V3, c: V3, d: V3, ca: [f32; 4], cd: [f32; 4]) {
        // a,b 一侧颜色 ca；c,d 一侧颜色 cd。
        self.tri(a, b, c, ca, ca, cd);
        self.tri(a, c, d, ca, cd, cd);
    }
    /// 水平环带（内外径、高度、可选弧段）。
    pub fn annulus(&mut self, c: V3, r0: f32, r1: f32, y: f32, c_in: [f32; 4], c_out: [f32; 4], a0: f32, a1: f32, seg: usize) {
        for i in 0..seg {
            let t0 = a0 + (a1 - a0) * i as f32 / seg as f32;
            let t1 = a0 + (a1 - a0) * (i + 1) as f32 / seg as f32;
            let p = |r: f32, t: f32| [c[0] + r * t.sin(), y, c[2] + r * t.cos()];
            self.quad(p(r0, t0), p(r0, t1), p(r1, t1), p(r1, t0), c_in, c_out);
        }
    }
    /// 竖直圆筒带（光柱/护盾环），颜色自下而上渐变。
    pub fn tube(&mut self, c: V3, r: f32, y0: f32, y1: f32, c0: [f32; 4], c1: [f32; 4], seg: usize) {
        for i in 0..seg {
            let t0 = i as f32 / seg as f32 * std::f32::consts::TAU;
            let t1 = (i + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let p = |t: f32, y: f32| [c[0] + r * t.sin(), y, c[2] + r * t.cos()];
            self.quad(p(t0, y0), p(t1, y0), p(t1, y1), p(t0, y1), c0, c1);
        }
    }
    /// 面向相机的带状线段（光束、拖尾）。
    pub fn ribbon(&mut self, pts: &[V3], widths: &[f32], colors: &[[f32; 4]], eye: V3) {
        if pts.len() < 2 {
            return;
        }
        let mut sides = Vec::with_capacity(pts.len());
        for i in 0..pts.len() {
            let prev = pts[i.saturating_sub(1)];
            let next = pts[(i + 1).min(pts.len() - 1)];
            let tangent = math::norm(math::sub(next, prev));
            let view = math::norm(math::sub(eye, pts[i]));
            let mut side = math::norm(math::cross(tangent, view));
            if math::len(side) < 0.5 {
                side = [0.0, 1.0, 0.0];
            }
            sides.push(math::mul(side, widths[i] * 0.5));
        }
        for i in 0..pts.len() - 1 {
            let a = math::sub(pts[i], sides[i]);
            let b = math::add(pts[i], sides[i]);
            let c = math::add(pts[i + 1], sides[i + 1]);
            let d = math::sub(pts[i + 1], sides[i + 1]);
            self.tri(a, b, c, colors[i], colors[i], colors[i + 1]);
            self.tri(a, c, d, colors[i], colors[i + 1], colors[i + 1]);
        }
    }
    /// 面向相机的方片。
    pub fn billboard(&mut self, c: V3, right: V3, up: V3, w: f32, h: f32, color: [f32; 4]) {
        let r = math::mul(right, w * 0.5);
        let u = math::mul(up, h * 0.5);
        let a = math::sub(math::sub(c, r), u);
        let b = math::sub(math::add(c, r), u);
        let cc = math::add(math::add(c, r), u);
        let d = math::add(math::sub(c, r), u);
        self.quad(a, b, cc, d, color, color);
    }
    /// 左对齐的方片（血条用）。
    pub fn bar(&mut self, left: V3, right: V3, up: V3, w: f32, h: f32, color: [f32; 4]) {
        let r = math::mul(right, w);
        let u = math::mul(up, h * 0.5);
        let a = math::sub(left, u);
        let b = math::add(math::sub(left, u), r);
        let c = math::add(math::add(left, u), r);
        let d = math::add(left, u);
        self.quad(a, b, c, d, color, color);
    }
}
