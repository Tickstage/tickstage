//! 展示实体 `transformation`（平移 · 左旋 · 缩放 · 右旋）及其 JSON 写法。

use crate::math::{self, Mat4, Quat, Vec3};
use serde::Serialize;
use serde_json::Value;

/// 分解形式的仿射变换。矩阵为 `T · L · S · R`，与原版 `Transformation.getMatrix()` 一致。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transformation {
    pub translation: Vec3,
    pub left_rotation: Quat,
    pub scale: Vec3,
    pub right_rotation: Quat,
}

impl Default for Transformation {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transformation {
    pub const IDENTITY: Transformation = Transformation { translation: [0.0; 3], left_rotation: Quat::IDENTITY, scale: [1.0; 3], right_rotation: Quat::IDENTITY };

    pub fn matrix(&self) -> Mat4 {
        Mat4::translation(self.translation) * self.left_rotation.to_mat4() * Mat4::scale(self.scale) * self.right_rotation.to_mat4()
    }

    /// 原版展示实体插值：平移/缩放线性，两个旋转分别 slerp。
    pub fn interpolate(&self, to: &Transformation, t: f32) -> Transformation {
        Transformation {
            translation: math::lerp3(self.translation, to.translation, t),
            left_rotation: self.left_rotation.slerp(to.left_rotation, t),
            scale: math::lerp3(self.scale, to.scale, t),
            right_rotation: self.right_rotation.slerp(to.right_rotation, t),
        }
    }
}

/// `transformation` 的两种 JSON 写法：分解对象，或 16 个数的行主序矩阵。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransformationValue {
    Decomposed(Transformation),
    Matrix(Mat4),
}

impl TransformationValue {
    pub fn matrix(&self) -> Mat4 {
        match self {
            Self::Decomposed(t) => t.matrix(),
            Self::Matrix(m) => *m,
        }
    }
}

fn num(v: &Value, what: &str) -> Result<f32, String> {
    v.as_f64().filter(|f| f.is_finite()).map(|f| f as f32).ok_or_else(|| format!("{what} 必须是有限数字"))
}

fn vec3(v: &Value, what: &str) -> Result<Vec3, String> {
    match v.as_array() {
        Some(a) if a.len() == 3 => Ok([num(&a[0], what)?, num(&a[1], what)?, num(&a[2], what)?]),
        _ => Err(format!("{what} 必须是 3 个数的数组")),
    }
}

/// 旋转：`[x, y, z, w]` 四元数，或 `{"angle": 弧度, "axis": [x, y, z]}`。
pub fn parse_rotation(v: &Value, what: &str) -> Result<Quat, String> {
    match v {
        Value::Array(a) if a.len() == 4 => {
            let q = [num(&a[0], what)?, num(&a[1], what)?, num(&a[2], what)?, num(&a[3], what)?];
            let len2: f32 = q.iter().map(|x| x * x).sum();
            if len2 < 1e-12 {
                return Err(format!("{what} 四元数长度为 0"));
            }
            Ok(Quat(q).normalized())
        }
        Value::Object(o) => {
            let angle = num(o.get("angle").ok_or_else(|| format!("{what} 缺少 angle"))?, what)?;
            let axis = vec3(o.get("axis").ok_or_else(|| format!("{what} 缺少 axis"))?, what)?;
            if math::length(axis) < 1e-9 {
                return Err(format!("{what} axis 长度为 0"));
            }
            Ok(Quat::from_axis_angle(axis, angle))
        }
        _ => Err(format!("{what} 必须是 [x,y,z,w] 或 {{angle, axis}}")),
    }
}

pub fn parse_transformation(v: &Value) -> Result<TransformationValue, String> {
    match v {
        Value::Array(a) if a.len() == 16 => {
            let mut m = [0.0f32; 16];
            for (o, x) in m.iter_mut().zip(a) {
                *o = num(x, "transformation 矩阵")?;
            }
            Ok(TransformationValue::Matrix(Mat4::from_row_major(m)))
        }
        Value::Object(o) => {
            for k in o.keys() {
                if !matches!(k.as_str(), "translation" | "left_rotation" | "scale" | "right_rotation") {
                    return Err(format!("transformation 含未知字段 `{k}`"));
                }
            }
            let mut t = Transformation::IDENTITY;
            if let Some(x) = o.get("translation") {
                t.translation = vec3(x, "translation")?;
            }
            if let Some(x) = o.get("scale") {
                t.scale = vec3(x, "scale")?;
            }
            if let Some(x) = o.get("left_rotation") {
                t.left_rotation = parse_rotation(x, "left_rotation")?;
            }
            if let Some(x) = o.get("right_rotation") {
                t.right_rotation = parse_rotation(x, "right_rotation")?;
            }
            Ok(TransformationValue::Decomposed(t))
        }
        _ => Err("transformation 必须是对象或 16 个数的数组".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn matrix_order_is_t_l_s_r() {
        let t = Transformation { translation: [1.0, 0.0, 0.0], left_rotation: Quat::from_axis_angle([0.0, 1.0, 0.0], std::f32::consts::FRAC_PI_2), scale: [2.0, 1.0, 1.0], right_rotation: Quat::IDENTITY };
        let p = t.matrix().transform_point([1.0, 0.0, 0.0]);
        assert!((p[0] - 1.0).abs() < 1e-5 && (p[2] + 2.0).abs() < 1e-5, "{p:?}");
    }

    #[test]
    fn parses_both_forms() {
        let d = parse_transformation(&json!({"scale": [2,2,2], "left_rotation": {"angle": 1.0, "axis": [0, 1, 0]}})).unwrap();
        assert!(matches!(d, TransformationValue::Decomposed(_)));
        let m = parse_transformation(&json!([1,0,0,5, 0,1,0,6, 0,0,1,7, 0,0,0,1])).unwrap();
        assert_eq!(m.matrix().transform_point([0.0; 3]), [5.0, 6.0, 7.0]);
        assert!(parse_transformation(&json!({"scael": [1,1,1]})).is_err());
        assert!(parse_transformation(&json!({"left_rotation": [0,0,0,0]})).is_err());
    }
}
