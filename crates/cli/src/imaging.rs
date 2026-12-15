//! 纯 CPU 的图像小工具：缩略、拼条带、空画面判定、摘要。

use sha2::{Digest, Sha256};
use studio_render::Image;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 帧摘要：4 路 64 位乘法-异或混合，只用于“同一输入两次渲染是否逐像素一致”，不是密码学哈希。
/// SHA-256 对 720p 每帧 3.7 MB 的数据量太慢（整段视频会多花数秒）。
#[derive(Clone, Debug)]
pub struct FrameDigest {
    lanes: [u64; 4],
    len: u64,
}

impl Default for FrameDigest {
    fn default() -> Self {
        Self {
            lanes: [
                0x243f_6a88_85a3_08d3,
                0x1319_8a2e_0370_7344,
                0xa409_3822_299f_31d0,
                0x082e_fa98_ec4e_6c89,
            ],
            len: 0,
        }
    }
}

const MIX: u64 = 0x9e37_79b9_7f4a_7c15;

impl FrameDigest {
    pub fn update(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(32);
        for c in &mut chunks {
            for (i, lane) in self.lanes.iter_mut().enumerate() {
                let w = u64::from_le_bytes(c[i * 8..i * 8 + 8].try_into().expect("8 bytes"));
                *lane = (*lane ^ w).wrapping_mul(MIX).rotate_left(29);
            }
        }
        for (i, b) in chunks.remainder().iter().enumerate() {
            let lane = &mut self.lanes[i % 4];
            *lane = (*lane ^ u64::from(*b)).wrapping_mul(MIX).rotate_left(29);
        }
        self.len += bytes.len() as u64;
    }

    pub fn finish(&self) -> String {
        let mut out = String::with_capacity(64);
        for (i, lane) in self.lanes.iter().enumerate() {
            let mut x = *lane ^ self.len.rotate_left(i as u32 * 16);
            x ^= x >> 33;
            x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
            x ^= x >> 33;
            x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
            x ^= x >> 33;
            out.push_str(&format!("{x:016x}"));
        }
        out
    }
}

/// 面积平均缩放到 `w × h`（只用于缩小）。
pub fn downsample(src: &Image, w: u32, h: u32) -> Image {
    let mut out = Image::new(w, h);
    let sx = f64::from(src.width) / f64::from(w);
    let sy = f64::from(src.height) / f64::from(h);
    for y in 0..h {
        let y0 = (f64::from(y) * sy) as u32;
        let y1 = ((f64::from(y + 1) * sy).ceil() as u32).clamp(y0 + 1, src.height);
        for x in 0..w {
            let x0 = (f64::from(x) * sx) as u32;
            let x1 = ((f64::from(x + 1) * sx).ceil() as u32).clamp(x0 + 1, src.width);
            let mut acc = [0u32; 4];
            for yy in y0..y1 {
                let row = (yy * src.width) as usize * 4;
                for xx in x0..x1 {
                    let i = row + xx as usize * 4;
                    for (a, v) in acc.iter_mut().zip(&src.data[i..i + 4]) {
                        *a += u32::from(*v);
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let o = ((y * w + x) as usize) * 4;
            for (d, a) in out.data[o..o + 4].iter_mut().zip(acc) {
                *d = ((a + n / 2) / n) as u8;
            }
        }
    }
    out
}

pub const STRIP_GAP: u32 = 4;
const GAP_COLOR: [u8; 4] = [16, 16, 20, 255];

/// 把若干同尺寸帧缩到 `thumb_h` 高后横向拼接，帧间留 [`STRIP_GAP`] 像素深色间隔。
pub fn compose_strip(frames: &[Image], thumb_h: u32) -> Image {
    let (fw, fh) = frames.first().map_or((16, 9), |f| (f.width, f.height));
    let thumb_h = thumb_h.clamp(8, fh);
    let thumb_w =
        ((u64::from(fw) * u64::from(thumb_h) + u64::from(fh) / 2) / u64::from(fh)).max(1) as u32;
    let n = frames.len() as u32;
    let width = n * thumb_w + (n + 1) * STRIP_GAP;
    let height = thumb_h + 2 * STRIP_GAP;
    let mut out = Image::new(width, height);
    for px in out.data.chunks_exact_mut(4) {
        px.copy_from_slice(&GAP_COLOR);
    }
    for (i, f) in frames.iter().enumerate() {
        let t = if (f.width, f.height) == (thumb_w, thumb_h) {
            f.clone()
        } else {
            downsample(f, thumb_w, thumb_h)
        };
        let ox = STRIP_GAP + i as u32 * (thumb_w + STRIP_GAP);
        for y in 0..thumb_h {
            let src = (y * thumb_w) as usize * 4;
            let dst = (((y + STRIP_GAP) * width + ox) as usize) * 4;
            out.data[dst..dst + thumb_w as usize * 4]
                .copy_from_slice(&t.data[src..src + thumb_w as usize * 4]);
        }
    }
    out
}

/// 图像是否为单一颜色（完全空画面）。
pub fn is_uniform(img: &Image) -> bool {
    let mut px = img.data.chunks_exact(4);
    match px.next() {
        Some(first) => px.all(|p| p == first),
        None => true,
    }
}

/// 两张同尺寸图像中颜色差（任一通道 > `threshold`）的像素占比。
pub fn diff_ratio(a: &Image, b: &Image, threshold: u8) -> f64 {
    if a.data.len() != b.data.len() || a.data.is_empty() {
        return 1.0;
    }
    let diff = a
        .data
        .chunks_exact(4)
        .zip(b.data.chunks_exact(4))
        .filter(|(p, q)| (0..3).any(|c| p[c].abs_diff(q[c]) > threshold))
        .count();
    diff as f64 / (a.data.len() / 4) as f64
}

/// 效果相对背景的可见度。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectMetrics {
    /// 颜色差（任一通道 > threshold）像素占比。
    pub ratio: f64,
    /// 这些像素上最大通道差的均值 / 255。
    pub salience: f64,
    /// 按差异强度加权的覆盖率：每像素权重 `clamp((d − 24) / 96, 0, 1)`（d 为最大通道差），
    /// 暗角、雾这类大面积微弱变化几乎不计，清晰的主体按面积计。
    pub weighted: f64,
}

const WEIGHT_LO: u8 = 24;
const WEIGHT_SPAN: f64 = 96.0;

/// 计算 [`EffectMetrics`]；尺寸不同或为空时全为 0。
pub fn effect_metrics(frame: &Image, backdrop: &Image, threshold: u8) -> EffectMetrics {
    if frame.data.len() != backdrop.data.len() || frame.data.is_empty() {
        return EffectMetrics::default();
    }
    let (mut n, mut sum, mut w) = (0u64, 0u64, 0f64);
    for (p, q) in frame
        .data
        .chunks_exact(4)
        .zip(backdrop.data.chunks_exact(4))
    {
        let d = (0..3).map(|c| p[c].abs_diff(q[c])).max().unwrap_or(0);
        if d > threshold {
            n += 1;
            sum += u64::from(d);
        }
        if d > WEIGHT_LO {
            w += (f64::from(d - WEIGHT_LO) / WEIGHT_SPAN).min(1.0);
        }
    }
    let total = (frame.data.len() / 4) as f64;
    EffectMetrics {
        ratio: n as f64 / total,
        salience: if n == 0 {
            0.0
        } else {
            sum as f64 / n as f64 / 255.0
        },
        weighted: w / total,
    }
}

/// 封面评分的满分覆盖：加权覆盖超过它后线性回落，到两倍时为 0（全屏闪白、糊满镜头不是好封面）。
pub const COVER_FULL: f64 = 0.35;

/// 封面评分：加权覆盖率 `w`；`w ≤ COVER_FULL` 时等于 `w`，之后线性回落到 `2·COVER_FULL` 处为 0。
pub fn cover_score(m: &EffectMetrics) -> f64 {
    let w = m.weighted;
    if w <= COVER_FULL {
        w
    } else {
        (2.0 * COVER_FULL - w).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Image {
        let mut i = Image::new(w, h);
        for p in i.data.chunks_exact_mut(4) {
            p.copy_from_slice(&c);
        }
        i
    }

    #[test]
    fn downsample_averages() {
        let mut img = solid(4, 2, [0, 0, 0, 255]);
        img.data[0..4].copy_from_slice(&[200, 100, 0, 255]);
        img.data[4..8].copy_from_slice(&[200, 100, 0, 255]);
        let d = downsample(&img, 2, 1);
        assert_eq!(d.pixel(0, 0), Some([100, 50, 0, 255]));
        assert_eq!(d.pixel(1, 0), Some([0, 0, 0, 255]));
    }

    #[test]
    fn strip_layout() {
        let a = solid(32, 18, [255, 0, 0, 255]);
        let b = solid(32, 18, [0, 0, 255, 255]);
        let s = compose_strip(&[a, b], 9);
        assert_eq!(
            (s.width, s.height),
            (2 * 16 + 3 * STRIP_GAP, 9 + 2 * STRIP_GAP)
        );
        assert_eq!(s.pixel(STRIP_GAP, STRIP_GAP), Some([255, 0, 0, 255]));
        assert_eq!(
            s.pixel(2 * STRIP_GAP + 16, STRIP_GAP),
            Some([0, 0, 255, 255])
        );
        assert_eq!(s.pixel(0, 0), Some(GAP_COLOR));
        assert!(!is_uniform(&s));
        assert!(is_uniform(&solid(3, 3, [1, 2, 3, 255])));
    }

    #[test]
    fn frame_digest_sensitive() {
        let mut a = FrameDigest::default();
        a.update(&[1u8; 100]);
        let mut b = FrameDigest::default();
        b.update(&[1u8; 99]);
        b.update(&[2u8]);
        assert_ne!(a.finish(), b.finish());
        let mut c = FrameDigest::default();
        c.update(&[1u8; 100]);
        assert_eq!(a.finish(), c.finish());
        assert_eq!(a.finish().len(), 64);
    }

    #[test]
    fn cover_metrics_and_score() {
        let back = solid(10, 10, [60, 62, 70, 255]);
        let paint = |base: &Image, n: usize, c: [u8; 4]| {
            let mut f = base.clone();
            for p in f.data.chunks_exact_mut(4).take(n) {
                p.copy_from_slice(&c);
            }
            f
        };
        let subject = paint(&back, 20, [255, 62, 70, 255]);
        let m = effect_metrics(&subject, &back, 2);
        assert!((m.ratio - 0.2).abs() < 1e-12);
        assert!((m.salience - 195.0 / 255.0).abs() < 1e-12);
        assert!((m.weighted - 0.2).abs() < 1e-12);
        assert_eq!(effect_metrics(&back, &back, 2), EffectMetrics::default());

        // 微弱的全屏暗角：覆盖率 100%，但加权覆盖接近 0，不应胜过小而清晰的主体。
        let vignette = paint(&back, 100, [40, 42, 50, 255]);
        let small = paint(&back, 5, [255, 220, 120, 255]);
        let mv = effect_metrics(&vignette, &back, 2);
        assert_eq!(mv.ratio, 1.0);
        assert!(cover_score(&effect_metrics(&small, &back, 2)) > cover_score(&mv));
        // 暗角叠在主体上不加分；全屏闪白得 0 分。
        let both = paint(&vignette, 5, [255, 220, 120, 255]);
        assert!(
            cover_score(&effect_metrics(&both, &back, 2))
                <= cover_score(&effect_metrics(&small, &back, 2)) + 1e-12
        );
        let flash = paint(&small, 100, [250, 250, 250, 255]);
        assert_eq!(cover_score(&effect_metrics(&flash, &back, 2)), 0.0);
        // 更大的清晰主体得分更高，超过满分覆盖后回落。
        assert!(cover_score(&m) > cover_score(&effect_metrics(&small, &back, 2)));
        let mut big = m;
        big.weighted = 0.6;
        assert!(cover_score(&big) < cover_score(&m));
    }

    #[test]
    fn sha() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
