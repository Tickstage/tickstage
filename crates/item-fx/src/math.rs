//! 最小 3D 数学：右手系、Y 向上、列主序 4×4（与 `studio-render` 的 `Mat4::from_cols` 布局一致）。

use serde::Serialize;
use std::ops::Mul;

pub type Vec3 = [f32; 3];

pub fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale3(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
pub fn normalize(a: Vec3) -> Vec3 {
    let l = length(a);
    if l > 1e-12 {
        scale3(a, 1.0 / l)
    } else {
        [0.0; 3]
    }
}
pub fn lerp3(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// 单位四元数 `[x, y, z, w]`（与 Minecraft/JOML 的 NBT 顺序一致）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Quat(pub [f32; 4]);

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Quat = Quat([0.0, 0.0, 0.0, 1.0]);

    pub fn from_axis_angle(axis: Vec3, rad: f32) -> Self {
        let a = normalize(axis);
        let (s, c) = (rad * 0.5).sin_cos();
        Quat([a[0] * s, a[1] * s, a[2] * s, c])
    }

    /// JOML `rotationXYZ(x, y, z)`：矩阵为 `Rx · Ry · Rz`（作用于顶点时先 Z 后 Y 再 X）。
    pub fn rotation_xyz_deg(deg: Vec3) -> Self {
        let r = |v: f32| v.to_radians();
        Self::from_axis_angle([1.0, 0.0, 0.0], r(deg[0]))
            * Self::from_axis_angle([0.0, 1.0, 0.0], r(deg[1]))
            * Self::from_axis_angle([0.0, 0.0, 1.0], r(deg[2]))
    }

    /// JOML `rotationYXZ(y, x, z)`：矩阵为 `Ry · Rx · Rz`。
    pub fn rotation_yxz(y: f32, x: f32, z: f32) -> Self {
        Self::from_axis_angle([0.0, 1.0, 0.0], y) * Self::from_axis_angle([1.0, 0.0, 0.0], x) * Self::from_axis_angle([0.0, 0.0, 1.0], z)
    }

    pub fn normalized(self) -> Self {
        let q = self.0;
        let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        if l < 1e-12 || !l.is_finite() {
            Self::IDENTITY
        } else {
            Quat([q[0] / l, q[1] / l, q[2] / l, q[3] / l])
        }
    }

    /// 球面插值（取短弧），与 JOML `slerp` 行为一致。
    pub fn slerp(self, other: Quat, t: f32) -> Quat {
        let a = self.0;
        let mut b = other.0;
        let mut cos = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
        if cos < 0.0 {
            b = [-b[0], -b[1], -b[2], -b[3]];
            cos = -cos;
        }
        let (wa, wb) = if 1.0 - cos > 1e-6 {
            let ang = cos.clamp(-1.0, 1.0).acos();
            let s = ang.sin();
            (((1.0 - t) * ang).sin() / s, (t * ang).sin() / s)
        } else {
            (1.0 - t, t)
        };
        Quat([a[0] * wa + b[0] * wb, a[1] * wa + b[1] * wb, a[2] * wa + b[2] * wb, a[3] * wa + b[3] * wb]).normalized()
    }

    pub fn to_mat4(self) -> Mat4 {
        let [x, y, z, w] = self.0;
        let (xx, yy, zz) = (x * x, y * y, z * z);
        let (xy, xz, yz) = (x * y, x * z, y * z);
        let (wx, wy, wz) = (w * x, w * y, w * z);
        Mat4::from_cols([
            [1.0 - 2.0 * (yy + zz), 2.0 * (xy + wz), 2.0 * (xz - wy), 0.0],
            [2.0 * (xy - wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz + wx), 0.0],
            [2.0 * (xz + wy), 2.0 * (yz - wx), 1.0 - 2.0 * (xx + yy), 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
}

impl Mul for Quat {
    type Output = Quat;
    fn mul(self, o: Quat) -> Quat {
        let [ax, ay, az, aw] = self.0;
        let [bx, by, bz, bw] = o.0;
        Quat([
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ])
    }
}

/// 4×4 列主序矩阵 `cols[c][r]`，作用于列向量 `p' = M · p`。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4 {
        cols: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
    };

    pub const fn from_cols(cols: [[f32; 4]; 4]) -> Self {
        Self { cols }
    }

    /// 由行主序 16 个数构造（Minecraft 展示实体 `transformation` 的矩阵写法）。
    pub fn from_row_major(m: [f32; 16]) -> Self {
        let mut cols = [[0.0; 4]; 4];
        for r in 0..4 {
            for c in 0..4 {
                cols[c][r] = m[r * 4 + c];
            }
        }
        Self { cols }
    }

    pub fn translation(t: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.cols[3] = [t[0], t[1], t[2], 1.0];
        m
    }

    pub fn scale(s: Vec3) -> Self {
        let mut m = Self::IDENTITY;
        m.cols[0][0] = s[0];
        m.cols[1][1] = s[1];
        m.cols[2][2] = s[2];
        m
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let c = &self.cols;
        [
            c[0][0] * p[0] + c[1][0] * p[1] + c[2][0] * p[2] + c[3][0],
            c[0][1] * p[0] + c[1][1] * p[1] + c[2][1] * p[2] + c[3][1],
            c[0][2] * p[0] + c[1][2] * p[1] + c[2][2] * p[2] + c[3][2],
        ]
    }

    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        let c = &self.cols;
        [
            c[0][0] * v[0] + c[1][0] * v[1] + c[2][0] * v[2],
            c[0][1] * v[0] + c[1][1] * v[1] + c[2][1] * v[2],
            c[0][2] * v[0] + c[1][2] * v[1] + c[2][2] * v[2],
        ]
    }

    pub fn is_finite(&self) -> bool {
        self.cols.iter().flatten().all(|v| v.is_finite())
    }

    /// 列主序展平的 16 个数（可直接 `bytemuck` 上传到 WGSL `mat4x4f`）。
    pub fn to_cols_array(&self) -> [f32; 16] {
        let mut out = [0.0; 16];
        for c in 0..4 {
            out[c * 4..c * 4 + 4].copy_from_slice(&self.cols[c]);
        }
        out
    }
}

impl Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, rhs: Mat4) -> Mat4 {
        let mut out = [[0.0f32; 4]; 4];
        for (c, col) in out.iter_mut().enumerate() {
            for (r, v) in col.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.cols[k][r] * rhs.cols[c][k]).sum();
            }
        }
        Mat4 { cols: out }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn quat_matches_right_hand_rule() {
        let m = Quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::FRAC_PI_2).to_mat4();
        assert!(close(m.transform_point([1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
        let m = Quat::rotation_xyz_deg([90.0, 0.0, 0.0]).to_mat4();
        assert!(close(m.transform_point([0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]));
    }

    #[test]
    fn xyz_order_is_rx_ry_rz() {
        let q = Quat::rotation_xyz_deg([30.0, 40.0, 50.0]).to_mat4();
        let manual = Quat::from_axis_angle([1.0, 0.0, 0.0], 30f32.to_radians()).to_mat4()
            * Quat::from_axis_angle([0.0, 1.0, 0.0], 40f32.to_radians()).to_mat4()
            * Quat::from_axis_angle([0.0, 0.0, 1.0], 50f32.to_radians()).to_mat4();
        assert!(close(q.transform_point([1.0, 2.0, 3.0]), manual.transform_point([1.0, 2.0, 3.0])));
    }

    #[test]
    fn slerp_halfway() {
        let a = Quat::IDENTITY;
        let b = Quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::FRAC_PI_2);
        let h = a.slerp(b, 0.5).to_mat4().transform_point([1.0, 0.0, 0.0]);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(h, [s, 0.0, -s]));
    }
}
