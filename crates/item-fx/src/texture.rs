//! 纹理：PNG 解码为 RGBA8、`.png.mcmeta` 帧动画、透明度分类。

use crate::diag::ResourceLocation;
use crate::pack::Atlas;
use serde::Serialize;
use serde_json::Value;

/// 单帧尺寸上限（像素）。
pub const MAX_TEXTURE_DIM: u32 = 4096;
/// 动画帧数上限。
pub const MAX_ANIMATION_FRAMES: usize = 1024;

/// 纹理在 `MeshBatch` 中的句柄（`AssetLibrary::textures()` 的下标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct TextureId(pub u32);

/// 透明度分类（按所有动画帧统计）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AlphaKind {
    /// 全部 alpha = 255。
    Opaque,
    /// 只有 0 与 255（镂空，alpha < 0.1 丢弃即可）。
    Cutout,
    /// 存在半透明像素，需要 alpha 混合。
    Translucent,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AnimationFrame {
    /// 源帧下标（`TextureAsset::frames` 的下标）。
    pub index: u32,
    /// 持续 tick 数（≥1）。
    pub time: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Animation {
    pub sequence: Vec<AnimationFrame>,
    pub interpolate: bool,
    /// 一个循环的总 tick 数。
    pub period: u32,
}

/// 某个时刻应显示的动画帧。`blend > 0` 时为 `frame` 与 `next` 的线性混合（`interpolate: true`）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TextureFrame {
    pub frame: u32,
    pub next: u32,
    pub blend: f32,
}

impl TextureFrame {
    pub const STILL: TextureFrame = TextureFrame { frame: 0, next: 0, blend: 0.0 };
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextureAsset {
    /// 模型里引用的纹理 ID（图集 sprite ID）。
    pub id: ResourceLocation,
    /// 单帧宽高（像素）。模型 UV 0..16 映射到单帧，而不是整张竖条。
    pub width: u32,
    pub height: u32,
    /// 每个源帧的 RGBA8（行优先，左上原点）。静态纹理只有 1 帧。
    pub frames: Vec<Vec<u8>>,
    pub animation: Option<Animation>,
    pub alpha: AlphaKind,
    pub atlas: Option<Atlas>,
    /// 是否为缺失纹理占位（紫黑棋盘）。
    pub missing: bool,
}

impl TextureAsset {
    /// 真客户端风格的缺失纹理：16×16 紫黑 2×2 棋盘。
    pub fn missing(id: ResourceLocation) -> Self {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u32 {
            for x in 0..16u32 {
                let magenta = (x / 8 + y / 8) % 2 == 0;
                rgba.extend_from_slice(if magenta { &[248, 0, 248, 255] } else { &[0, 0, 0, 255] });
            }
        }
        Self { id, width: 16, height: 16, frames: vec![rgba], animation: None, alpha: AlphaKind::Opaque, atlas: None, missing: true }
    }

    /// 全局 tick（20 tick/秒）时应显示的帧。动画按整 tick 推进（与原版一致，不随帧间小数变化）。
    pub fn frame_at(&self, tick: u64) -> TextureFrame {
        let Some(anim) = &self.animation else { return TextureFrame::STILL };
        let mut t = (tick % anim.period as u64) as u32;
        let n = anim.sequence.len();
        for (i, f) in anim.sequence.iter().enumerate() {
            if t < f.time {
                let next = anim.sequence[(i + 1) % n].index;
                let blend = if anim.interpolate { t as f32 / f.time as f32 } else { 0.0 };
                return TextureFrame { frame: f.index, next, blend };
            }
            t -= f.time;
        }
        TextureFrame::STILL
    }

    /// 合成某一帧的 RGBA8（插值动画按 RGB 线性混合，alpha 取当前帧，与原版插值着色器一致）。
    pub fn rgba(&self, f: TextureFrame) -> std::borrow::Cow<'_, [u8]> {
        let a = &self.frames[(f.frame as usize).min(self.frames.len() - 1)];
        if f.blend <= 0.0 || f.next == f.frame {
            return std::borrow::Cow::Borrowed(a);
        }
        let b = &self.frames[(f.next as usize).min(self.frames.len() - 1)];
        let t = f.blend.clamp(0.0, 1.0);
        let out = a
            .chunks_exact(4)
            .zip(b.chunks_exact(4))
            .flat_map(|(pa, pb)| {
                let mix = |i: usize| (pa[i] as f32 * (1.0 - t) + pb[i] as f32 * t).round() as u8;
                [mix(0), mix(1), mix(2), pa[3]]
            })
            .collect();
        std::borrow::Cow::Owned(out)
    }

    /// 以 (u, v) ∈ [0,1]² 最近邻采样某帧，返回 0..1 的 RGBA（CPU 预览与测试用）。
    pub fn sample(&self, frame: &[u8], u: f32, v: f32) -> [f32; 4] {
        let wrap = |x: f32| x - x.floor();
        let (u, v) = (if (0.0..=1.0).contains(&u) { u } else { wrap(u) }, if (0.0..=1.0).contains(&v) { v } else { wrap(v) });
        let x = ((u * self.width as f32) as u32).min(self.width - 1);
        let y = ((v * self.height as f32) as u32).min(self.height - 1);
        let i = ((y * self.width + x) * 4) as usize;
        [frame[i] as f32 / 255.0, frame[i + 1] as f32 / 255.0, frame[i + 2] as f32 / 255.0, frame[i + 3] as f32 / 255.0]
    }
}

/// 解码 PNG 为 RGBA8，返回 (宽, 高, 像素)。
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| format!("PNG 解码失败：{e}"))?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > MAX_TEXTURE_DIM || h > MAX_TEXTURE_DIM * MAX_ANIMATION_FRAMES as u32 {
        return Err(format!("PNG 尺寸 {w}×{h} 超出范围"));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG 解码失败：{e}"))?;
    let data = &buf[..info.buffer_size()];
    let px = (w * h) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("调色板 PNG 未能展开".into()),
    };
    if rgba.len() != px * 4 {
        return Err("PNG 像素数据长度不符".into());
    }
    Ok((w, h, rgba))
}

/// 编码 RGBA8 为 PNG（资源包生成与预览图输出用）。
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("PNG 头写入内存不会失败");
        w.write_image_data(rgba).expect("PNG 数据写入内存不会失败");
    }
    out
}

pub fn classify_alpha<'a>(frames: impl IntoIterator<Item = &'a Vec<u8>>) -> AlphaKind {
    let mut kind = AlphaKind::Opaque;
    for f in frames {
        for px in f.chunks_exact(4) {
            match px[3] {
                255 => {}
                0 => kind = kind.max(AlphaKind::Cutout),
                _ => return AlphaKind::Translucent,
            }
        }
    }
    kind
}

/// 解析 `.png.mcmeta` 的 `animation` 段，把整图切成帧。
/// 返回 (帧宽, 帧高, 各帧像素, 动画)。没有 `animation` 段时整图为单帧。
/// (帧宽, 帧高, 各帧 RGBA8, 动画)。
pub type SplitFrames = (u32, u32, Vec<Vec<u8>>, Option<Animation>);

pub fn split_animation(width: u32, height: u32, rgba: &[u8], mcmeta: Option<&Value>) -> Result<SplitFrames, String> {
    let Some(anim) = mcmeta.and_then(|m| m.get("animation")) else {
        if width > MAX_TEXTURE_DIM || height > MAX_TEXTURE_DIM {
            return Err(format!("纹理 {width}×{height} 超过 {MAX_TEXTURE_DIM}"));
        }
        return Ok((width, height, vec![rgba.to_vec()], None));
    };
    if !anim.is_object() {
        return Err("animation 必须是对象".into());
    }
    let get_u32 = |k: &str| -> Result<Option<u32>, String> {
        match anim.get(k) {
            None => Ok(None),
            Some(v) => v.as_u64().filter(|&n| n >= 1 && n <= u32::MAX as u64).map(|n| Some(n as u32)).ok_or_else(|| format!("animation.{k} 必须是正整数")),
        }
    };
    let frametime = get_u32("frametime")?.unwrap_or(1);
    let interpolate = match anim.get("interpolate") {
        None => false,
        Some(v) => v.as_bool().ok_or("animation.interpolate 必须是布尔值")?,
    };
    let (fw, fh) = match (get_u32("width")?, get_u32("height")?) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, height),
        (None, Some(h)) => (width, h),
        (None, None) => (width.min(height), width.min(height)),
    };
    if width % fw != 0 || height % fh != 0 {
        return Err(format!("图片 {width}×{height} 不能被帧尺寸 {fw}×{fh} 整除"));
    }
    if fw > MAX_TEXTURE_DIM || fh > MAX_TEXTURE_DIM {
        return Err(format!("帧尺寸 {fw}×{fh} 超过 {MAX_TEXTURE_DIM}"));
    }
    let (cols, rows) = (width / fw, height / fh);
    let count = (cols * rows) as usize;
    if count > MAX_ANIMATION_FRAMES {
        return Err(format!("动画帧数 {count} 超过上限 {MAX_ANIMATION_FRAMES}"));
    }
    let mut frames = Vec::with_capacity(count);
    for i in 0..count as u32 {
        let (ox, oy) = ((i % cols) * fw, (i / cols) * fh);
        let mut f = Vec::with_capacity((fw * fh * 4) as usize);
        for y in 0..fh {
            let start = (((oy + y) * width + ox) * 4) as usize;
            f.extend_from_slice(&rgba[start..start + (fw * 4) as usize]);
        }
        frames.push(f);
    }
    let sequence = match anim.get("frames") {
        None => (0..count as u32).map(|index| AnimationFrame { index, time: frametime }).collect::<Vec<_>>(),
        Some(Value::Array(list)) => {
            let mut seq = Vec::with_capacity(list.len());
            for item in list {
                let (index, time) = match item {
                    Value::Number(n) => (n.as_u64().ok_or("frames 项必须是非负整数")?, frametime as u64),
                    Value::Object(o) => {
                        let idx = o.get("index").and_then(Value::as_u64).ok_or("frames 项缺少 index")?;
                        let t = match o.get("time") {
                            None => frametime as u64,
                            Some(v) => v.as_u64().filter(|&t| t >= 1).ok_or("frames.time 必须是正整数")?,
                        };
                        (idx, t)
                    }
                    _ => return Err("frames 项必须是整数或对象".into()),
                };
                if index as usize >= count {
                    return Err(format!("frames 引用了不存在的帧 {index}（共 {count} 帧）"));
                }
                seq.push(AnimationFrame { index: index as u32, time: time.min(u32::MAX as u64) as u32 });
            }
            seq
        }
        Some(_) => return Err("animation.frames 必须是数组".into()),
    };
    if sequence.is_empty() {
        return Err("动画没有任何帧".into());
    }
    let period = sequence.iter().map(|f| f.time as u64).sum::<u64>().min(u32::MAX as u64) as u32;
    Ok((fw, fh, frames, Some(Animation { sequence, interpolate, period })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_timing_and_interpolation() {
        // 2×6 图 → 3 帧 2×2
        let rgba: Vec<u8> = (0..2 * 6).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let meta: Value = serde_json::json!({"animation": {"frametime": 2, "interpolate": true, "frames": [0, {"index": 2, "time": 4}, 1]}});
        let (w, h, frames, anim) = split_animation(2, 6, &rgba, Some(&meta)).unwrap();
        assert_eq!((w, h, frames.len()), (2, 2, 3));
        let tex = TextureAsset { id: ResourceLocation::new("t", "t"), width: w, height: h, frames, animation: anim, alpha: AlphaKind::Opaque, atlas: None, missing: false };
        assert_eq!(tex.animation.as_ref().unwrap().period, 8);
        assert_eq!(tex.frame_at(0), TextureFrame { frame: 0, next: 2, blend: 0.0 });
        assert_eq!(tex.frame_at(1), TextureFrame { frame: 0, next: 2, blend: 0.5 });
        assert_eq!(tex.frame_at(2).frame, 2);
        assert_eq!(tex.frame_at(5), TextureFrame { frame: 2, next: 1, blend: 0.75 });
        assert_eq!(tex.frame_at(7), TextureFrame { frame: 1, next: 0, blend: 0.5 });
        assert_eq!(tex.frame_at(8).frame, 0);
    }

    #[test]
    fn bad_mcmeta_is_rejected() {
        let rgba = vec![255u8; 4 * 4 * 4];
        for m in [
            serde_json::json!({"animation": {"frames": [9]}}),
            serde_json::json!({"animation": {"frametime": 0}}),
            serde_json::json!({"animation": {"width": 3}}),
        ] {
            assert!(split_animation(4, 4, &rgba, Some(&m)).is_err(), "{m}");
        }
    }

    #[test]
    fn alpha_classes() {
        assert_eq!(classify_alpha([&vec![1, 2, 3, 255]]), AlphaKind::Opaque);
        assert_eq!(classify_alpha([&vec![1, 2, 3, 255, 0, 0, 0, 0]]), AlphaKind::Cutout);
        assert_eq!(classify_alpha([&vec![1, 2, 3, 128]]), AlphaKind::Translucent);
    }

    #[test]
    fn png_roundtrip() {
        let rgba: Vec<u8> = (0..3 * 2 * 4).map(|i| i as u8 * 7).collect();
        let png = encode_png(3, 2, &rgba);
        assert_eq!(decode_png(&png).unwrap(), (3, 2, rgba));
    }
}
