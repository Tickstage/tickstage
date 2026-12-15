//! 贴图（材质槽）：嵌入 PNG 解码、序列帧与材质分类。

/// 材质混合方式（中立枚举，渲染端自行映射到管线）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Blend {
    /// 完全不透明，写深度。
    Opaque,
    /// 只有 0/255 两种 alpha：按阈值裁剪（建议 alpha < 0.1 丢弃），写深度。
    Cutout,
    /// 半透明 alpha 混合：`src*a + dst*(1-a)`，不写深度，需由后往前排序。
    Translucent,
    /// 加色：输出颜色已把透明度折算进亮度（rgb×a，a=1），按 `src + dst` 叠加，不写深度。
    Additive,
}

impl Blend {
    /// 绘制顺序：不透明/裁剪 → 半透明 → 加色。
    pub fn order(self) -> u8 {
        match self {
            Blend::Opaque | Blend::Cutout => 0,
            Blend::Translucent => 1,
            Blend::Additive => 2,
        }
    }
}

/// Blockbench 贴图 `render_mode`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Default,
    /// 全亮（不受光照）。
    Emissive,
    /// 加色混合。
    Additive,
    /// 叠层：按普通贴图处理并给出诊断。
    Layered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameOrderType {
    Loop,
    Backwards,
    BackAndForth,
}

#[derive(Debug, Clone)]
pub struct Texture {
    pub name: String,
    pub uuid: String,
    pub id: String,
    /// 图片像素尺寸（整条序列帧）。未解码时为声明值或 0。
    pub width: u32,
    pub height: u32,
    /// 面 UV 所在坐标空间的尺寸（单帧）。
    pub uv_width: f32,
    pub uv_height: f32,
    /// 解码后的 RGBA8（非预乘，sRGB 编码值，行优先、左上原点）。`None` 表示未嵌入或解码失败。
    pub rgba: Option<Vec<u8>>,
    /// 竖向堆叠的帧数（≥1）。
    pub frames: u32,
    /// 每帧持续 tick（MC mcmeta 约定，≥1）。
    pub frame_time: u32,
    /// 展开后的播放序列（帧号），空表示静态。
    pub frame_sequence: Vec<u32>,
    pub frame_interpolate: bool,
    pub render_mode: RenderMode,
    /// 由 `render_mode` 与像素 alpha 推导出的混合方式。
    pub blend: Blend,
    /// 全亮（emissive 模式或加色）。
    pub fullbright: bool,
    /// `render_sides == "double"`。
    pub double_sided: bool,
}

/// 某一时刻的贴图帧。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSample {
    pub frame: u32,
    /// `frame_interpolate` 时的下一帧与混合系数（0..1）；渲染端可选使用。
    pub next: u32,
    pub blend: f32,
}

impl Texture {
    /// 按寿命 tick 取帧。静态贴图恒为帧 0。
    pub fn frame_at(&self, life_ticks: f64) -> FrameSample {
        if self.frame_sequence.len() <= 1 {
            let f = self.frame_sequence.first().copied().unwrap_or(0);
            return FrameSample { frame: f, next: f, blend: 0.0 };
        }
        let ft = self.frame_time.max(1) as f64;
        let pos = (life_ticks.max(0.0) / ft).max(0.0);
        let n = self.frame_sequence.len();
        let i = (pos.floor() as u64 % n as u64) as usize;
        let frame = self.frame_sequence[i];
        let next = self.frame_sequence[(i + 1) % n];
        let blend = if self.frame_interpolate { (pos - pos.floor()) as f32 } else { 0.0 };
        FrameSample { frame, next, blend }
    }

    /// 把面 UV（贴图 UV 空间单位，即 `uv_width × uv_height` 的单帧坐标，与 PNG 实际像素尺寸无关）
    /// 换算到整张图的归一化坐标（左上原点）。
    pub fn normalize_uv(&self, u_px: f32, v_px: f32, frame: u32) -> [f32; 2] {
        let w = if self.uv_width > 0.0 { self.uv_width } else { 16.0 };
        let h = if self.uv_height > 0.0 { self.uv_height } else { 16.0 };
        let frames = self.frames.max(1) as f32;
        [u_px / w, (frame as f32 + v_px / h) / frames]
    }
}

pub(crate) fn expand_sequence(frames: u32, order_type: FrameOrderType, custom: Option<Vec<u32>>) -> Vec<u32> {
    if let Some(c) = custom {
        if !c.is_empty() {
            return c;
        }
    }
    if frames <= 1 {
        return vec![0];
    }
    match order_type {
        FrameOrderType::Loop => (0..frames).collect(),
        FrameOrderType::Backwards => (0..frames).rev().collect(),
        FrameOrderType::BackAndForth => {
            let mut v: Vec<u32> = (0..frames).collect();
            v.extend((1..frames - 1).rev());
            v
        }
    }
}

pub(crate) fn classify_alpha(rgba: &[u8]) -> Blend {
    let mut cut = false;
    for px in rgba.chunks_exact(4) {
        match px[3] {
            255 => {}
            0 => cut = true,
            _ => return Blend::Translucent,
        }
    }
    if cut {
        Blend::Cutout
    } else {
        Blend::Opaque
    }
}

/// 解析 `data:image/png;base64,...`。
pub(crate) fn decode_data_url(src: &str) -> Result<Vec<u8>, String> {
    let rest = src.strip_prefix("data:").ok_or("不是 data URL")?;
    let (head, data) = rest.split_once(',').ok_or("data URL 缺少逗号")?;
    if !head.ends_with(";base64") {
        return Err(format!("只支持 base64 data URL，实际 `{head}`"));
    }
    if !head.starts_with("image/png") {
        return Err(format!("只支持 PNG，实际 `{head}`"));
    }
    base64_decode(data)
}

pub(crate) fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in s.as_bytes() {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        let v = val(c).ok_or_else(|| format!("非法 base64 字符 `{}`", c as char))?;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

pub const MAX_TEXTURE_SIDE: u32 = 4096;

/// 解码为 RGBA8。
pub(crate) fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| format!("PNG 头无效：{e}"))?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > MAX_TEXTURE_SIDE || h > MAX_TEXTURE_SIDE * 64 {
        return Err(format!("PNG 尺寸 {w}×{h} 超出限制"));
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG 数据无效：{e}"))?;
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
        return Err("PNG 像素数量不符".into());
    }
    Ok((w, h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip_small() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGk").unwrap(), b"hi");
        assert!(base64_decode("a$").is_err());
    }

    #[test]
    fn sequences() {
        assert_eq!(expand_sequence(4, FrameOrderType::BackAndForth, None), vec![0, 1, 2, 3, 2, 1]);
        assert_eq!(expand_sequence(3, FrameOrderType::Backwards, None), vec![2, 1, 0]);
        assert_eq!(expand_sequence(3, FrameOrderType::Loop, Some(vec![0, 0, 2])), vec![0, 0, 2]);
    }
}
