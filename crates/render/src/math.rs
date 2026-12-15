//! 不依赖外部数学库的最小 3D 数学：右手系、Y 向上、列主序矩阵、深度范围 0..1。

use std::ops::Mul;

pub type Vec3 = [f32; 3];

pub(crate) fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn scale3(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
pub(crate) fn normalize(a: Vec3) -> Vec3 {
    let l = length(a);
    if l > 1e-12 {
        scale3(a, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// 4×4 列主序矩阵，`cols[c][r]`。作用于列向量：`p' = M * p`。
#[derive(Debug, Clone, Copy, PartialEq)]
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
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    pub const fn from_cols(cols: [[f32; 4]; 4]) -> Self {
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

    /// 绕 X 轴旋转（度，右手定则）。
    pub fn rotation_x(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self::from_cols([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, c, s, 0.0],
            [0.0, -s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// 绕 Y 轴旋转（度，右手定则）。
    pub fn rotation_y(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self::from_cols([
            [c, 0.0, -s, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [s, 0.0, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// 绕 Z 轴旋转（度，右手定则）。
    pub fn rotation_z(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self::from_cols([
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// 绕任意轴旋转（度）。
    pub fn rotation_axis(axis: Vec3, deg: f32) -> Self {
        let [x, y, z] = normalize(axis);
        let (s, c) = deg.to_radians().sin_cos();
        let t = 1.0 - c;
        Self::from_cols([
            [t * x * x + c, t * x * y + s * z, t * x * z - s * y, 0.0],
            [t * x * y - s * z, t * y * y + c, t * y * z + s * x, 0.0],
            [t * x * z + s * y, t * y * z - s * x, t * z * z + c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// `Rz * Ry * Rx`（先绕 X，再 Y，最后 Z），单位度。按 Blockbench 欧拉顺序假定，待用真实 bbmodel 校准。
    pub fn rotation_euler_zyx(deg: Vec3) -> Self {
        Self::rotation_z(deg[2]) * Self::rotation_y(deg[1]) * Self::rotation_x(deg[0])
    }

    /// 以 `pivot` 为中心应用 `m`：`T(pivot) * m * T(-pivot)`，用于 bbmodel 元素/骨骼的旋转原点。
    pub fn around_pivot(pivot: Vec3, m: Mat4) -> Self {
        Self::translation(pivot) * m * Self::translation(scale3(pivot, -1.0))
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        let c = &self.cols;
        [
            c[0][0] * p[0] + c[1][0] * p[1] + c[2][0] * p[2] + c[3][0],
            c[0][1] * p[0] + c[1][1] * p[1] + c[2][1] * p[2] + c[3][1],
            c[0][2] * p[0] + c[1][2] * p[1] + c[2][2] * p[2] + c[3][2],
        ]
    }

    pub fn is_finite(&self) -> bool {
        self.cols.iter().flatten().all(|v| v.is_finite())
    }

    /// 右手系透视投影，深度映射到 0..1（wgpu/Metal 约定）。
    pub(crate) fn perspective_rh(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let f = 1.0 / (fov_y_rad * 0.5).tan();
        let r = far / (near - far);
        Self::from_cols([
            [f / aspect, 0.0, 0.0, 0.0],
            [0.0, f, 0.0, 0.0],
            [0.0, 0.0, r, -1.0],
            [0.0, 0.0, r * near, 0.0],
        ])
    }

    pub(crate) fn view_from_basis(eye: Vec3, right: Vec3, up: Vec3, forward: Vec3) -> Self {
        Self::from_cols([
            [right[0], up[0], -forward[0], 0.0],
            [right[1], up[1], -forward[1], 0.0],
            [right[2], up[2], -forward[2], 0.0],
            [-dot(right, eye), -dot(up, eye), dot(forward, eye), 1.0],
        ])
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
    fn rotations_are_right_handed() {
        assert!(close(
            Mat4::rotation_y(90.0).transform_point([1.0, 0.0, 0.0]),
            [0.0, 0.0, -1.0]
        ));
        assert!(close(
            Mat4::rotation_x(90.0).transform_point([0.0, 1.0, 0.0]),
            [0.0, 0.0, 1.0]
        ));
        assert!(close(
            Mat4::rotation_z(90.0).transform_point([1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0]
        ));
        let a = Mat4::rotation_axis([0.0, 1.0, 0.0], 37.0);
        let b = Mat4::rotation_y(37.0);
        assert!(close(
            a.transform_point([0.3, 0.2, 0.9]),
            b.transform_point([0.3, 0.2, 0.9])
        ));
    }

    #[test]
    fn pivot_keeps_pivot_fixed() {
        let m = Mat4::around_pivot(
            [1.0, 2.0, 3.0],
            Mat4::rotation_euler_zyx([30.0, 45.0, 60.0]),
        );
        assert!(close(m.transform_point([1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]));
    }
}
