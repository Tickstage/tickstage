//! Deterministic math kit: trigonometry is pure arithmetic (no libm), so the
//! same timeline samples bit-identically on every IEEE-754 platform.

use std::ops::{Add, Mul, Neg, Sub};

pub const TAU: f64 = std::f64::consts::TAU;
const PI: f64 = std::f64::consts::PI;
const FRAC_PI_2: f64 = std::f64::consts::FRAC_PI_2;
const DEG: f64 = PI / 180.0;

/// Sine via range reduction plus a degree-17 Taylor polynomial (|err| < 1e-11).
pub fn sin(x: f64) -> f64 {
    if !x.is_finite() {
        return f64::NAN;
    }
    let mut r = x - TAU * (x / TAU).round();
    if r > FRAC_PI_2 {
        r = PI - r;
    } else if r < -FRAC_PI_2 {
        r = -PI - r;
    }
    let r2 = r * r;
    const D: [f64; 8] = [6.0, 20.0, 42.0, 72.0, 110.0, 156.0, 210.0, 272.0];
    let mut acc = 1.0;
    for d in D.iter().rev() {
        acc = 1.0 - r2 / d * acc;
    }
    r * acc
}

pub fn cos(x: f64) -> f64 {
    sin(x + FRAC_PI_2)
}

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    pub const ONE: Vec3 = Vec3::new(1.0, 1.0, 1.0);
    pub const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    pub const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    pub const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn from_array(a: [f64; 3]) -> Self {
        Self::new(a[0], a[1], a[2])
    }
    pub fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    pub fn to_f32(self) -> [f32; 3] {
        [self.x as f32, self.y as f32, self.z as f32]
    }
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn normalized_or(self, fallback: Vec3) -> Vec3 {
        let l = self.length();
        if l > 1e-12 && l.is_finite() {
            self * (1.0 / l)
        } else {
            fallback
        }
    }
    pub fn mul_elem(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }
    pub fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        Vec3::new(lerp(self.x, o.x, t), lerp(self.y, o.y, t), lerp(self.z, o.z, t))
    }
    /// Orthonormal plane basis for normal `n` (same rule as scene.md §6).
    pub fn basis(n: Vec3) -> (Vec3, Vec3) {
        let seed = if n.x.abs() >= 0.99 { Vec3::Z } else { Vec3::X };
        let e1 = (seed - n * seed.dot(n)).normalized_or(Vec3::Z);
        (e1, n.cross(e1))
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for Vec3 {
    type Output = Vec3;
    fn mul(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

/// Row-major 3x3 matrix; `cols()` gives the transformed basis axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3(pub [[f64; 3]; 3]);

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    pub fn from_cols(a: Vec3, b: Vec3, c: Vec3) -> Mat3 {
        Mat3([[a.x, b.x, c.x], [a.y, b.y, c.y], [a.z, b.z, c.z]])
    }
    pub fn col(&self, i: usize) -> Vec3 {
        Vec3::new(self.0[0][i], self.0[1][i], self.0[2][i])
    }
    /// Euler degrees, `R = Rz · Ry · Rx` (X first, then Y, then Z; extrinsic).
    pub fn from_euler_deg(e: Vec3) -> Mat3 {
        let (sx, cx) = (sin(e.x * DEG), cos(e.x * DEG));
        let (sy, cy) = (sin(e.y * DEG), cos(e.y * DEG));
        let (sz, cz) = (sin(e.z * DEG), cos(e.z * DEG));
        let rx = Mat3([[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]]);
        let ry = Mat3([[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]]);
        let rz = Mat3([[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]]);
        rz.mul(&ry).mul(&rx)
    }
    /// Rotation by `deg` around a unit `axis` (right-handed).
    pub fn axis_angle_deg(axis: Vec3, deg: f64) -> Mat3 {
        let (s, c) = (sin(deg * DEG), cos(deg * DEG));
        let t = 1.0 - c;
        let Vec3 { x, y, z } = axis;
        Mat3([
            [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
        ])
    }
    pub fn mul(&self, o: &Mat3) -> Mat3 {
        let mut r = [[0.0; 3]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = self.0[i][0] * o.0[0][j] + self.0[i][1] * o.0[1][j] + self.0[i][2] * o.0[2][j];
            }
        }
        Mat3(r)
    }
    pub fn apply(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z,
        )
    }
    pub fn scale_cols(&self, s: Vec3) -> Mat3 {
        Mat3::from_cols(self.col(0) * s.x, self.col(1) * s.y, self.col(2) * s.z)
    }
}

/// Affine transform `p ↦ linear·p + translation` (linear may contain scale).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub linear: Mat3,
    pub translation: Vec3,
}

impl Default for Affine {
    fn default() -> Self {
        Affine::IDENTITY
    }
}

impl Affine {
    pub const IDENTITY: Affine = Affine { linear: Mat3::IDENTITY, translation: Vec3::ZERO };

    /// `T(t) · R · S(s)`.
    pub fn trs(t: Vec3, r: Mat3, s: Vec3) -> Affine {
        Affine { linear: r.scale_cols(s), translation: t }
    }
    pub fn translate(t: Vec3) -> Affine {
        Affine { linear: Mat3::IDENTITY, translation: t }
    }
    pub fn then(&self, child: &Affine) -> Affine {
        Affine {
            linear: self.linear.mul(&child.linear),
            translation: self.linear.apply(child.translation) + self.translation,
        }
    }
    pub fn point(&self, p: Vec3) -> Vec3 {
        self.linear.apply(p) + self.translation
    }
    /// Rotation part with scale removed (Gram–Schmidt on the columns).
    pub fn rotation(&self) -> Mat3 {
        let x = self.linear.col(0).normalized_or(Vec3::X);
        let y0 = self.linear.col(1);
        let y = (y0 - x * y0.dot(x)).normalized_or(Vec3::Y);
        Mat3::from_cols(x, y, x.cross(y))
    }
    pub fn scale(&self) -> Vec3 {
        Vec3::new(self.linear.col(0).length(), self.linear.col(1).length(), self.linear.col(2).length())
    }
    /// Column-major 4x4.
    pub fn to_cols_f32(&self) -> [f32; 16] {
        let m = &self.linear.0;
        let t = self.translation;
        [
            m[0][0] as f32, m[1][0] as f32, m[2][0] as f32, 0.0,
            m[0][1] as f32, m[1][1] as f32, m[2][1] as f32, 0.0,
            m[0][2] as f32, m[1][2] as f32, m[2][2] as f32, 0.0,
            t.x as f32, t.y as f32, t.z as f32, 1.0,
        ]
    }
}

/// Unit quaternion `[x, y, z, w]` of a pure rotation matrix.
pub fn quat_from_mat(r: &Mat3) -> [f64; 4] {
    let m = &r.0;
    let tr = m[0][0] + m[1][1] + m[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, 0.25 * s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[1][0] - m[0][1]) / s]
    };
    // Canonical sign so equal rotations serialize identically.
    if q[3] < 0.0 {
        [-q[0], -q[1], -q[2], -q[3]]
    } else {
        q
    }
}
