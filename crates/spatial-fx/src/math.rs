//! 最小向量数学。内部一律 f64，输出网格时再转 f32。

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y: Vec3 = Vec3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };

    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Vec3 { x, y, z }
    }
    pub fn from_array(a: [f64; 3]) -> Self {
        Vec3::new(a[0], a[1], a[2])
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
    pub fn distance(self, o: Vec3) -> f64 {
        (self - o).length()
    }
    pub fn normalize_or(self, fallback: Vec3) -> Vec3 {
        let l = self.length();
        if l > 1e-9 && l.is_finite() {
            self / l
        } else {
            fallback
        }
    }
    pub fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        self + (o - self) * t
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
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
impl Div<f64> for Vec3 {
    type Output = Vec3;
    fn div(self, s: f64) -> Vec3 {
        Vec3::new(self.x / s, self.y / s, self.z / s)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

pub fn clamp01(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

pub fn smoothstep(t: f64) -> f64 {
    let t = clamp01(t);
    t * t * (3.0 - 2.0 * t)
}

/// 线性 0→1 包络：`attack` 上升、`hold` 保持、`release` 下降；区间外严格为 0。
pub fn envelope(age: f64, attack: f64, hold: f64, release: f64) -> f64 {
    if !(age >= 0.0) {
        return 0.0;
    }
    if age < attack {
        return age / attack;
    }
    let after_attack = age - attack;
    if after_attack < hold {
        return 1.0;
    }
    let r = after_attack - hold;
    if r < release {
        1.0 - r / release
    } else {
        0.0
    }
}

/// 向心 Catmull-Rom（alpha = 0.5）。在 p1→p2 之间按 t∈[0,1] 求值，
/// 对不均匀间距不产生尖点或自交环。
pub fn catmull_rom_centripetal(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, t: f64) -> Vec3 {
    fn knot(a: Vec3, b: Vec3) -> f64 {
        a.distance(b).sqrt().max(1e-6)
    }
    let t0 = 0.0;
    let t1 = t0 + knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let u = t1 + (t2 - t1) * t;
    let a1 = p0 * ((t1 - u) / (t1 - t0)) + p1 * ((u - t0) / (t1 - t0));
    let a2 = p1 * ((t2 - u) / (t2 - t1)) + p2 * ((u - t1) / (t2 - t1));
    let a3 = p2 * ((t3 - u) / (t3 - t2)) + p3 * ((u - t2) / (t3 - t2));
    let b1 = a1 * ((t2 - u) / (t2 - t0)) + a2 * ((u - t0) / (t2 - t0));
    let b2 = a2 * ((t3 - u) / (t3 - t1)) + a3 * ((u - t1) / (t3 - t1));
    b1 * ((t2 - u) / (t2 - t1)) + b2 * ((u - t1) / (t2 - t1))
}

/// 确定性 32 位整数哈希（无状态，适合按 tick 格点取噪声）。
pub fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// 格点值 → [-1, 1]。
pub fn lattice(seed: u32, channel: u32, i: i64) -> f64 {
    let h = hash_u32(
        seed ^ hash_u32(
            channel.wrapping_mul(0x9e37_79b9)
                ^ hash_u32(i as u32 ^ ((i >> 32) as u32).wrapping_mul(0x85eb_ca6b)),
        ),
    );
    (h as f64 / u32::MAX as f64) * 2.0 - 1.0
}

/// 平滑一维值噪声，`x` 为格点坐标，输出 [-1, 1]，对 x 连续。
pub fn value_noise(seed: u32, channel: u32, x: f64) -> f64 {
    let i = x.floor();
    let f = x - i;
    let i = i as i64;
    let a = lattice(seed, channel, i);
    let b = lattice(seed, channel, i + 1);
    a + (b - a) * smoothstep(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catmull_rom_hits_endpoints() {
        let p = [
            Vec3::new(0., 0., 0.),
            Vec3::new(1., 0., 0.),
            Vec3::new(2., 1., 0.),
            Vec3::new(3., 1., 0.),
        ];
        assert!(catmull_rom_centripetal(p[0], p[1], p[2], p[3], 0.0).distance(p[1]) < 1e-9);
        assert!(catmull_rom_centripetal(p[0], p[1], p[2], p[3], 1.0).distance(p[2]) < 1e-9);
    }

    #[test]
    fn envelope_is_zero_outside() {
        assert_eq!(envelope(-1.0, 2.0, 2.0, 2.0), 0.0);
        assert_eq!(envelope(6.0, 2.0, 2.0, 2.0), 0.0);
        assert_eq!(envelope(3.0, 2.0, 2.0, 2.0), 1.0);
        assert_eq!(envelope(0.0, 0.0, 0.0, 0.0), 0.0);
        assert_eq!(envelope(0.0, 0.0, 1.0, 0.0), 1.0);
    }

    #[test]
    fn noise_is_continuous() {
        let a = value_noise(7, 1, 3.999_999);
        let b = value_noise(7, 1, 4.0);
        assert!((a - b).abs() < 1e-4);
    }
}
