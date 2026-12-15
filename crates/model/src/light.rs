//! Java 1.21.11 客户端的光照贴图与实体方向明暗（纯 CPU，供目标预览把物品与粒子放进同一套光照）。
//!
//! 来源（只读核对 1.21.11 客户端 jar）：
//! - `assets/minecraft/shaders/core/lightmap.fsh`：方块/天空亮度曲线、方块光偏黄、`mix(0.75, 0.04)`、
//!   `notGamma` 与亮度选项混合；
//! - `LightTexture.updateLightTexture`：`BlockFactor = 1.5 + 闪烁`（闪烁均值 0，这里取 0）、
//!   `BrightnessFactor = options.gamma`、`SkyLightColor/SkyFactor` 取环境属性；
//! - `data/minecraft/timeline/day.json`：主世界 `visual/sky_light_color`、`visual/sky_light_factor` 关键帧；
//!   `dimension_type/overworld.json` 的 `ambient_light = 0`；
//! - `shaders/include/light.glsl` 与 `Lighting`：两盏方向光 `(0.2,1,-0.7)`、`(-0.2,1,0.7)`（归一化），
//!   `min(1, (max(0,L0·n)+max(0,L1·n))·0.6 + 0.4)`。
//!
//! 物品（ItemDisplay）走 `item_entity_translucent_cull`：顶点色 = 方向明暗 × 光照贴图(方块光, 天空光)。
//! 模型元素的 `shade` 只被 `ModelBlockRenderer`（方块）读取，物品渲染不看它。

/// 光照贴图输入（`LightmapInfo` uniform 中与主世界相关的部分）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightEnv {
    pub sky_light_color: [f32; 3],
    pub sky_factor: f32,
    pub block_factor: f32,
    /// 客户端“亮度”选项（gamma），默认 0.5。
    pub gamma: f32,
    /// 天时（0..24000），仅用于报告。
    pub time_of_day: u32,
}

/// `day.json` 的天空光关键帧（ticks, 颜色 RGB24, 系数）。两轨关键帧时刻相同。
const SKY_KEYS: [(u32, u32, f32); 4] = [(730, 0xFFFFFF, 1.0), (11270, 0xFFFFFF, 1.0), (13140, 0x7A7AFF, 0.24), (22860, 0x7A7AFF, 0.24)];

fn rgb24(c: u32) -> [f32; 3] {
    [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0]
}

impl LightEnv {
    /// 主世界、晴天、无状态效果，给定天时（`/time set` 的值）。关键帧间线性插值，周期 24000。
    pub fn overworld(time_of_day: u32, gamma: f32) -> Self {
        let t = (time_of_day % 24000) as f32;
        let n = SKY_KEYS.len();
        let mut color = rgb24(SKY_KEYS[0].1);
        let mut factor = SKY_KEYS[0].2;
        for i in 0..n {
            let (t0, c0, f0) = SKY_KEYS[i];
            let (t1, c1, f1) = SKY_KEYS[(i + 1) % n];
            let (t0, mut t1) = (t0 as f32, t1 as f32);
            let mut tt = t;
            if t1 <= t0 {
                t1 += 24000.0;
                if tt < t0 {
                    tt += 24000.0;
                }
            }
            if tt >= t0 && tt <= t1 {
                let u = if t1 > t0 { (tt - t0) / (t1 - t0) } else { 0.0 };
                let (a, b) = (rgb24(c0), rgb24(c1));
                color = [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * u);
                factor = f0 + (f1 - f0) * u;
                break;
            }
        }
        LightEnv { sky_light_color: color, sky_factor: factor, block_factor: 1.5, gamma, time_of_day }
    }

    /// 将主世界晴天的两个亮度端点映射到 0..1，供天空与地表共用。
    pub fn daylight(&self) -> f32 {
        ((self.sky_factor - 0.24) / 0.76).clamp(0., 1.)
    }

    pub const NIGHT_TICKS: u32 = 18000;
    pub const NOON_TICKS: u32 = 6000;

    /// `lightmap.fsh` 在 (方块光, 天空光) 处的颜色（0..1，sRGB 编码值，直接乘到顶点色上）。
    pub fn lightmap(&self, block: u8, sky: u8) -> [f32; 3] {
        let bright = |level: u8| {
            let l = (level.min(15)) as f32 / 15.0;
            l / (4.0 - 3.0 * l)
        };
        let b = bright(block) * self.block_factor;
        let s = bright(sky) * self.sky_factor;
        let mut c = [b, b * ((b * 0.6 + 0.4) * 0.6 + 0.4), b * (b * b * 0.6 + 0.4)];
        // ambient_light = 0：AmbientLightFactor 为 0，不与 AmbientColor 混合
        for (k, ck) in c.iter_mut().enumerate() {
            *ck += self.sky_light_color[k] * s;
            *ck = *ck * 0.96 + 0.75 * 0.04;
            *ck = ck.clamp(0.0, 1.0);
        }
        let max = c[0].max(c[1]).max(c[2]);
        if max > 0.0 {
            let inv = 1.0 - max;
            let scaled = 1.0 - inv * inv * inv * inv;
            for x in &mut c {
                let ng = *x * (scaled / max);
                *x = *x + (ng - *x) * self.gamma;
            }
        }
        c.map(|x| x * 0.96 + 0.75 * 0.04)
    }

    /// 16×16 查表，下标 `[block][sky]`。
    pub fn table(&self) -> LightTable {
        let mut t = [[[0.0; 3]; 16]; 16];
        for (b, row) in t.iter_mut().enumerate() {
            for (s, c) in row.iter_mut().enumerate() {
                *c = self.lightmap(b as u8, s as u8);
            }
        }
        LightTable(t)
    }
}

/// 预计算的光照贴图。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightTable(pub [[[f32; 3]; 16]; 16]);

impl LightTable {
    pub fn get(&self, block: u8, sky: u8) -> [f32; 3] {
        self.0[block.min(15) as usize][sky.min(15) as usize]
    }
}

/// 主世界实体方向光（`Lighting.DIFFUSE_LIGHT_0/1`，世界坐标）。
pub fn diffuse_dirs() -> [[f32; 3]; 2] {
    let n = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / l)
    };
    [n([0.2, 1.0, -0.7]), n([-0.2, 1.0, 0.7])]
}

/// `minecraft_mix_light` 的亮度系数（法线需已归一化，世界坐标）。
pub fn entity_shade(normal: [f32; 3]) -> f32 {
    let [l0, l1] = diffuse_dirs();
    let d = |l: [f32; 3]| (l[0] * normal[0] + l[1] * normal[1] + l[2] * normal[2]).max(0.0);
    ((d(l0) + d(l1)) * 0.6 + 0.4).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() <= eps)
    }

    #[test]
    fn midnight_open_sky_is_blue_and_dim() {
        let env = LightEnv::overworld(LightEnv::NIGHT_TICKS, 0.5);
        assert_eq!(env.sky_factor, 0.24);
        let c = env.lightmap(0, 15);
        // 手算：(0.478,0.478,1)·0.24 → mix 0.75/0.04 → notGamma 混 0.5 → mix 0.75/0.04
        assert!(close(c, [0.276, 0.276, 0.49], 0.01), "{c:?}");
        assert!(c[2] > c[0] * 1.6, "夜间天空光应明显偏蓝：{c:?}");
    }

    #[test]
    fn noon_and_full_bright_are_nearly_white() {
        let noon = LightEnv::overworld(LightEnv::NOON_TICKS, 0.5);
        let c = noon.lightmap(0, 15);
        assert!(c.iter().all(|&x| x > 0.98), "{c:?}");
        let night = LightEnv::overworld(LightEnv::NIGHT_TICKS, 0.5);
        let full = night.lightmap(15, 15);
        assert!(full.iter().all(|&x| x > 0.98), "{full:?}");
        // 方块光 12 在夜间偏暖（红 > 蓝）
        let warm = night.lightmap(12, 0);
        assert!(warm[0] > warm[2], "{warm:?}");
    }

    #[test]
    fn keyframes_interpolate_through_dusk() {
        let a = LightEnv::overworld(12000, 0.5);
        assert!(a.sky_factor < 1.0 && a.sky_factor > 0.24, "{a:?}");
        let wrap = LightEnv::overworld(23500, 0.5);
        assert!(wrap.sky_factor > 0.24 && wrap.sky_factor < 1.0, "{wrap:?}");
    }

    #[test]
    fn entity_shade_matches_vanilla_light_glsl() {
        assert!((entity_shade([0.0, 1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!((entity_shade([0.0, -1.0, 0.0]) - 0.4).abs() < 1e-6);
        // 竖直朝 ±Z 的面只被一盏灯照到：0.7/|(-0.2,1,0.7)| · 0.6 + 0.4
        let side = 0.7 / (0.04f32 + 1.0 + 0.49).sqrt() * 0.6 + 0.4;
        assert!((entity_shade([0.0, 0.0, 1.0]) - side).abs() < 1e-5);
        assert!((entity_shade([0.0, 0.0, -1.0]) - side).abs() < 1e-5);
    }
}
