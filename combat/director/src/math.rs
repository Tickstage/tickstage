//! 导演层的小型向量工具（f32 渲染空间 / f64 回放空间）。

pub type V3 = [f32; 3];

pub fn v3(x: f32, y: f32, z: f32) -> V3 {
    [x, y, z]
}
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn norm(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-9 {
        mul(a, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}
pub fn lerp(a: V3, b: V3, t: f32) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
pub fn lerpf(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
pub fn dist(a: V3, b: V3) -> f32 {
    len(sub(a, b))
}
pub fn dist_xz(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
pub fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
pub fn smooth(x: f32) -> f32 {
    let x = clamp01(x);
    x * x * (3.0 - 2.0 * x)
}
/// 0..1 内的进度：`(t-a)/(b-a)`。
pub fn prog(t: f32, a: f32, b: f32) -> f32 {
    if b <= a {
        if t >= a {
            1.0
        } else {
            0.0
        }
    } else {
        clamp01((t - a) / (b - a))
    }
}
pub fn f3(a: [f64; 3]) -> V3 {
    [a[0] as f32, a[1] as f32, a[2] as f32]
}

/// 回放 yaw 契约（见 docs/director.md §2）：度，绕 +Y 右手旋转，0 = 面朝 +Z，90 = 面朝 +X。
pub fn yaw_forward(yaw_deg: f32) -> V3 {
    let r = yaw_deg.to_radians();
    [r.sin(), 0.0, r.cos()]
}
/// `yaw_forward` 的逆：水平方向 → yaw 度。
pub fn yaw_of(dir: V3) -> f32 {
    dir[0].atan2(dir[2]).to_degrees()
}
/// 把角度差折到 (-180, 180]。
pub fn wrap_deg(d: f32) -> f32 {
    let mut d = d % 360.0;
    if d > 180.0 {
        d -= 360.0;
    }
    if d <= -180.0 {
        d += 360.0;
    }
    d
}
pub fn lerp_yaw(a: f32, b: f32, t: f32) -> f32 {
    a + wrap_deg(b - a) * t
}

/// 确定性哈希噪声，0..1。
pub fn hash01(mut x: u64) -> f32 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ceb9fe1a85ec53);
    x ^= x >> 33;
    (x >> 40) as f32 / (1u64 << 24) as f32
}
pub fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
/// 平滑一维值噪声（确定性），用于镜头抖动和悬浮。
pub fn vnoise(seed: u64, t: f32) -> f32 {
    let i = t.floor();
    let f = t - i;
    let a = hash01(seed ^ (i as i64 as u64).wrapping_mul(0x9E3779B97F4A7C15));
    let b = hash01(seed ^ ((i as i64 + 1) as u64).wrapping_mul(0x9E3779B97F4A7C15));
    lerpf(a, b, smooth(f)) * 2.0 - 1.0
}

pub fn mix_color(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        lerpf(a[0], b[0], t),
        lerpf(a[1], b[1], t),
        lerpf(a[2], b[2], t),
        lerpf(a[3], b[3], t),
    ]
}
