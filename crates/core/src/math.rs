//! Small deterministic math kit. Trigonometry is pure arithmetic (no libm) so
//! results are bit-identical on every IEEE-754 platform.

use std::ops::{Add, Mul, Neg, Sub};

pub const TAU: f64 = std::f64::consts::TAU;
const PI: f64 = std::f64::consts::PI;
const FRAC_PI_2: f64 = std::f64::consts::FRAC_PI_2;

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
    // Nested Horner form of r - r³/3! + r⁵/5! - …, denominators (2k)(2k+1).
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    pub const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    pub const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    pub const ONE: Vec3 = Vec3::new(1.0, 1.0, 1.0);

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
    pub fn get(self, axis: usize) -> f64 {
        match axis {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }
    pub fn set(&mut self, axis: usize, v: f64) {
        match axis {
            0 => self.x = v,
            1 => self.y = v,
            _ => self.z = v,
        }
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
    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            Vec3::ZERO
        }
    }
    pub fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        self + (o - self) * t
    }
    pub fn mul_elem(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }
    /// Ring/spiral basis for a unit normal `n`: `e1` is +X projected onto the
    /// plane (+Z when `n` is nearly ±X) and `e2 = n × e1`, so increasing angle is a
    /// right-handed rotation about `n`. For `n = +Y`: `e1 = +X`, `e2 = −Z`.
    pub fn basis(n: Vec3) -> (Vec3, Vec3) {
        let r = if n.x.abs() < 0.99 {
            Vec3::X
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let e1 = (r - n * r.dot(n)).normalize();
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

/// Row-major 3x3 rotation matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3(pub [[f64; 3]; 3]);

impl Mat3 {
    pub const IDENTITY: Mat3 = Mat3([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);

    /// `R = Rz · Ry · Rx` from Euler degrees (X applied first, extrinsic).
    pub fn from_euler_deg(deg: Vec3) -> Mat3 {
        let k = PI / 180.0;
        let (sx, cx) = (sin(deg.x * k), cos(deg.x * k));
        let (sy, cy) = (sin(deg.y * k), cos(deg.y * k));
        let (sz, cz) = (sin(deg.z * k), cos(deg.z * k));
        Mat3([
            [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
            [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
            [-sy, cy * sx, cy * cx],
        ])
    }

    pub fn mul_vec(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z,
        )
    }

    /// Quaternion `[x, y, z, w]` of a proper rotation matrix.
    pub fn to_quat(&self) -> [f64; 4] {
        let m = &self.0;
        let trace = m[0][0] + m[1][1] + m[2][2];
        let q = if trace > 0.0 {
            let s = (trace + 1.0).sqrt() * 2.0;
            [
                (m[2][1] - m[1][2]) / s,
                (m[0][2] - m[2][0]) / s,
                (m[1][0] - m[0][1]) / s,
                0.25 * s,
            ]
        } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
            let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
            [
                0.25 * s,
                (m[0][1] + m[1][0]) / s,
                (m[0][2] + m[2][0]) / s,
                (m[2][1] - m[1][2]) / s,
            ]
        } else if m[1][1] > m[2][2] {
            let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
            [
                (m[0][1] + m[1][0]) / s,
                0.25 * s,
                (m[1][2] + m[2][1]) / s,
                (m[0][2] - m[2][0]) / s,
            ]
        } else {
            let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
            [
                (m[0][2] + m[2][0]) / s,
                (m[1][2] + m[2][1]) / s,
                0.25 * s,
                (m[1][0] - m[0][1]) / s,
            ]
        };
        if q[3] < 0.0 {
            [-q[0], -q[1], -q[2], -q[3]]
        } else {
            q
        }
    }
}

/// Affine transform `T · R · S`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Mat3,
    pub scale: Vec3,
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        translation: Vec3::ZERO,
        rotation: Mat3::IDENTITY,
        scale: Vec3::ONE,
    };

    pub fn apply_point(&self, p: Vec3) -> Vec3 {
        self.rotation.mul_vec(p.mul_elem(self.scale)) + self.translation
    }

    /// Column-major 4x4 of `T · R · S · diag(extra)`.
    pub fn to_cols(&self, extra: Vec3) -> [f32; 16] {
        let r = &self.rotation.0;
        let s = self.scale.mul_elem(extra);
        let sv = [s.x, s.y, s.z];
        let mut out = [0f32; 16];
        for c in 0..3 {
            for row in 0..3 {
                out[c * 4 + row] = (r[row][c] * sv[c]) as f32;
            }
        }
        out[12] = self.translation.x as f32;
        out[13] = self.translation.y as f32;
        out[14] = self.translation.z as f32;
        out[15] = 1.0;
        out
    }
}

pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trig_matches_std_closely() {
        let mut x = -50.0;
        while x < 50.0 {
            assert!((sin(x) - x.sin()).abs() < 1e-10, "sin({x})");
            assert!((cos(x) - x.cos()).abs() < 1e-10, "cos({x})");
            x += 0.0137;
        }
    }

    #[test]
    fn euler_rotation_order_is_x_then_y_then_z() {
        // 90° about X sends +Y to +Z; then 90° about Y sends +Z to +X.
        let r = Mat3::from_euler_deg(Vec3::new(90.0, 90.0, 0.0));
        let v = r.mul_vec(Vec3::Y);
        assert!((v - Vec3::X).length() < 1e-9, "{v:?}");
    }

    #[test]
    fn quaternion_of_y_rotation() {
        let q = Mat3::from_euler_deg(Vec3::new(0.0, 90.0, 0.0)).to_quat();
        let h = (0.5f64).sqrt();
        assert!((q[1] - h).abs() < 1e-9 && (q[3] - h).abs() < 1e-9, "{q:?}");
    }
}
