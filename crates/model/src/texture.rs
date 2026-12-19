
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Blend {
    Opaque,
    Cutout,
    Translucent,
    Additive,
}

impl Blend {
    pub fn order(self) -> u8 {
        match self {
            Blend::Opaque | Blend::Cutout => 0,
            Blend::Translucent => 1,
            Blend::Additive => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Default,
    Emissive,
    Additive,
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
    pub width: u32,
    pub height: u32,
    pub uv_width: f32,
    pub uv_height: f32,
    pub rgba: Option<Vec<u8>>,
    pub frames: u32,
    pub frame_time: u32,
    pub frame_sequence: Vec<u32>,
    pub frame_interpolate: bool,
    pub render_mode: RenderMode,
    pub blend: Blend,
    pub fullbright: bool,
    pub double_sided: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameSample {
    pub frame: u32,
    pub next: u32,
    pub blend: f32,
}

impl Texture {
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
