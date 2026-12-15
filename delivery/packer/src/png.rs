//! 最小 PNG 编解码：编码 RGBA8（示例贴图、生成的方块贴图）；解析头部做资源包校验；
//! 对 8 位 RGB/RGBA 非隔行图解码像素，用于计算预览平均色。

use crate::hash::crc32;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::{Read, Write};

const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut c = kind.to_vec();
    c.extend_from_slice(data);
    out.extend_from_slice(&c);
    out.extend_from_slice(&crc32(&c).to_be_bytes());
}

/// `rgba` 为行优先、每像素 4 字节。
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), (width * height * 4) as usize);
    let mut out = SIG.to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let mut raw = Vec::with_capacity(rgba.len() + height as usize);
    for row in rgba.chunks((width * 4) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::best());
    z.write_all(&raw).expect("zlib into memory");
    chunk(&mut out, b"IDAT", &z.finish().expect("zlib into memory"));
    chunk(&mut out, b"IEND", &[]);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct PngInfo {
    pub width: u32,
    pub height: u32,
    pub bit_depth: u8,
    pub color_type: u8,
    pub interlace: u8,
    /// 不透明像素的平均 sRGB 颜色（0..1），无法解码时为 None。
    pub average_color: Option<[f64; 3]>,
}

pub fn inspect(data: &[u8]) -> Result<PngInfo, String> {
    if data.len() < 8 || data[..8] != SIG {
        return Err("不是 PNG（签名不符）".into());
    }
    let mut p = 8;
    let mut info: Option<PngInfo> = None;
    let mut idat = Vec::new();
    let mut seen_end = false;
    while p + 12 <= data.len() {
        let len = u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = data[p + 4..p + 8].try_into().unwrap();
        let body = data.get(p + 8..p + 8 + len).ok_or("PNG 块被截断")?;
        let crc = data.get(p + 8 + len..p + 12 + len).ok_or("PNG 块被截断")?;
        if crc32(&data[p + 4..p + 8 + len]).to_be_bytes() != crc {
            return Err(format!("PNG 块 {} CRC 错误", String::from_utf8_lossy(&kind)));
        }
        match &kind {
            b"IHDR" => {
                if body.len() != 13 {
                    return Err("IHDR 长度错误".into());
                }
                info = Some(PngInfo {
                    width: u32::from_be_bytes(body[0..4].try_into().unwrap()),
                    height: u32::from_be_bytes(body[4..8].try_into().unwrap()),
                    bit_depth: body[8],
                    color_type: body[9],
                    interlace: body[12],
                    average_color: None,
                });
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => {
                seen_end = true;
                break;
            }
            _ => {}
        }
        p += 12 + len;
    }
    let mut info = info.ok_or("缺少 IHDR")?;
    if !seen_end {
        return Err("缺少 IEND".into());
    }
    if info.width == 0 || info.height == 0 {
        return Err("PNG 尺寸为 0".into());
    }
    let channels = match info.color_type {
        6 => 4,
        2 => 3,
        _ => 0,
    };
    if channels > 0 && info.bit_depth == 8 && info.interlace == 0 && info.width <= 4096 && info.height <= 4096 {
        let mut raw = Vec::new();
        ZlibDecoder::new(&idat[..]).read_to_end(&mut raw).map_err(|e| format!("IDAT 解压失败: {e}"))?;
        let stride = info.width as usize * channels;
        if raw.len() != (stride + 1) * info.height as usize {
            return Err("IDAT 数据长度与尺寸不符".into());
        }
        let mut prev = vec![0u8; stride];
        let (mut sum, mut n) = ([0f64; 3], 0f64);
        for y in 0..info.height as usize {
            let row = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
            let filter = row[0];
            let mut cur = row[1..].to_vec();
            for i in 0..stride {
                let a = if i >= channels { cur[i - channels] as i32 } else { 0 };
                let b = prev[i] as i32;
                let c = if i >= channels { prev[i - channels] as i32 } else { 0 };
                let pred = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => (a + b) / 2,
                    4 => {
                        let pp = a + b - c;
                        let (pa, pb, pc) = ((pp - a).abs(), (pp - b).abs(), (pp - c).abs());
                        if pa <= pb && pa <= pc {
                            a
                        } else if pb <= pc {
                            b
                        } else {
                            c
                        }
                    }
                    f => return Err(format!("未知的 PNG 过滤器 {f}")),
                };
                cur[i] = cur[i].wrapping_add(pred as u8);
            }
            for px in cur.chunks(channels) {
                let alpha = if channels == 4 { px[3] as f64 / 255.0 } else { 1.0 };
                for k in 0..3 {
                    sum[k] += px[k] as f64 / 255.0 * alpha;
                }
                n += alpha;
            }
            prev = cur;
        }
        if n > 0.0 {
            info.average_color = Some([sum[0] / n, sum[1] / n, sum[2] / n]);
        }
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_average() {
        let mut px = Vec::new();
        for i in 0..16 {
            if i % 2 == 0 {
                px.extend_from_slice(&[255, 0, 0, 255]);
            } else {
                px.extend_from_slice(&[0, 0, 255, 0]); // 完全透明，不计入
            }
        }
        let png = encode_rgba(4, 4, &px);
        let info = inspect(&png).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (4, 4, 6));
        assert_eq!(info.average_color, Some([1.0, 0.0, 0.0]));
    }

    #[test]
    fn rejects_corrupt() {
        let mut png = encode_rgba(1, 1, &[1, 2, 3, 4]);
        let n = png.len();
        png[n - 20] ^= 0xFF;
        assert!(inspect(&png).is_err());
        assert!(inspect(b"GIF89a").is_err());
    }
}
