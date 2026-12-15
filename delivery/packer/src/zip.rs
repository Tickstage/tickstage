//! 确定性 ZIP 写入（条目按路径排序、固定时间戳、无额外字段）与只读解析（用于校验产物和读取客户端 jar）。

use crate::hash::crc32;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{Read, Write};

/// 1980-01-01 00:00:00（DOS 时间的最小值），保证同输入同字节。
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 5) | 1; // 年偏移 0、1 月 1 日

pub fn write_zip(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(data).expect("deflate into memory");
        let deflated = enc.finish().expect("deflate into memory");
        let (method, body): (u16, &[u8]) =
            if deflated.len() < data.len() { (8, &deflated) } else { (0, data) };
        let offset = out.len() as u32;
        let header = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend_from_slice(&sig.to_le_bytes());
            if central {
                h.extend_from_slice(&20u16.to_le_bytes()); // version made by
            }
            h.extend_from_slice(&20u16.to_le_bytes()); // version needed
            h.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
            h.extend_from_slice(&method.to_le_bytes());
            h.extend_from_slice(&DOS_TIME.to_le_bytes());
            h.extend_from_slice(&DOS_DATE.to_le_bytes());
            h.extend_from_slice(&crc.to_le_bytes());
            h.extend_from_slice(&(body.len() as u32).to_le_bytes());
            h.extend_from_slice(&(data.len() as u32).to_le_bytes());
            h.extend_from_slice(&(name.len() as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // extra
            if central {
                h.extend_from_slice(&0u16.to_le_bytes()); // comment
                h.extend_from_slice(&0u16.to_le_bytes()); // disk
                h.extend_from_slice(&0u16.to_le_bytes()); // internal attr
                h.extend_from_slice(&0u32.to_le_bytes()); // external attr
                h.extend_from_slice(&offset.to_le_bytes());
            }
            h.extend_from_slice(name.as_bytes());
            h
        };
        out.extend(header(0x0403_4b50, false));
        out.extend_from_slice(body);
        central.extend(header(0x0201_4b50, true));
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    let n = files.len() as u16;
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    crc: u32,
    comp_size: usize,
    size: usize,
    local_offset: usize,
}

pub struct ZipReader<'a> {
    data: Cow<'a, [u8]>,
    pub entries: Vec<Entry>,
}

fn u16_at(d: &[u8], o: usize) -> Result<u16, String> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "截断的 ZIP".into())
}
fn u32_at(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "截断的 ZIP".into())
}

impl<'a> ZipReader<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 22 {
            return Err("文件过小，不是 ZIP".into());
        }
        let min = data.len().saturating_sub(22 + 65_535);
        let eocd = (min..=data.len() - 22)
            .rev()
            .find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
            .ok_or("找不到 ZIP 目录结尾")?;
        let count = u16_at(data, eocd + 10)? as usize;
        let cd_off = u32_at(data, eocd + 16)? as usize;
        if cd_off == 0xFFFF_FFFF || count == 0xFFFF {
            return Err("不支持 ZIP64".into());
        }
        let mut entries = Vec::with_capacity(count);
        let mut p = cd_off;
        for _ in 0..count {
            if u32_at(data, p)? != 0x0201_4b50 {
                return Err("中央目录损坏".into());
            }
            let flags = u16_at(data, p + 8)?;
            if flags & 1 != 0 {
                return Err("不支持加密条目".into());
            }
            let name_len = u16_at(data, p + 28)? as usize;
            let extra_len = u16_at(data, p + 30)? as usize;
            let comment_len = u16_at(data, p + 32)? as usize;
            let name_bytes = data.get(p + 46..p + 46 + name_len).ok_or("截断的 ZIP")?;
            let name = String::from_utf8(name_bytes.to_vec()).map_err(|_| "条目名不是 UTF-8")?;
            entries.push(Entry {
                name,
                method: u16_at(data, p + 10)?,
                crc: u32_at(data, p + 16)?,
                comp_size: u32_at(data, p + 20)? as usize,
                size: u32_at(data, p + 24)? as usize,
                local_offset: u32_at(data, p + 42)? as usize,
            });
            p += 46 + name_len + extra_len + comment_len;
        }
        Ok(ZipReader { data: Cow::Borrowed(data), entries })
    }

    /// 持有压缩字节，供多个惰性读者共享同一份索引和数据。
    pub fn open_owned(data: Vec<u8>) -> Result<ZipReader<'static>, String> {
        let entries = ZipReader::open(&data)?.entries;
        Ok(ZipReader { data: Cow::Owned(data), entries })
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    pub fn read(&self, e: &Entry) -> Result<Vec<u8>, String> {
        let lo = e.local_offset;
        if u32_at(&self.data, lo)? != 0x0403_4b50 {
            return Err(format!("{}: 本地头损坏", e.name));
        }
        let start = lo + 30 + u16_at(&self.data, lo + 26)? as usize + u16_at(&self.data, lo + 28)? as usize;
        let body = self.data.get(start..start + e.comp_size).ok_or("截断的条目")?;
        let out = match e.method {
            0 if body.len() == e.size => body.to_vec(),
            0 => return Err(format!("{}: 存储条目长度不符", e.name)),
            8 => {
                let mut v = Vec::with_capacity(e.size);
                DeflateDecoder::new(body)
                    .take(e.size as u64 + 1)
                    .read_to_end(&mut v)
                    .map_err(|err| format!("{}: 解压失败 {err}", e.name))?;
                v
            }
            m => return Err(format!("{}: 不支持的压缩方式 {m}", e.name)),
        };
        if out.len() != e.size || crc32(&out) != e.crc {
            return Err(format!("{}: CRC 或长度不符", e.name));
        }
        Ok(out)
    }

    pub fn read_name(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        match self.find(name) {
            Some(e) => self.read(e).map(Some),
            None => Ok(None),
        }
    }

    pub fn read_limited(&self, entry: &Entry, limit: u64) -> Result<Vec<u8>, String> {
        if entry.size as u64 > limit {
            return Err(format!("{}: 解压后超过 {limit} 字节", entry.name));
        }
        self.read(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_deterministic() {
        let mut files = BTreeMap::new();
        files.insert("b.txt".to_string(), b"hello hello hello hello hello".to_vec());
        files.insert("a/x.bin".to_string(), vec![1, 2, 3]);
        let z1 = write_zip(&files);
        let z2 = write_zip(&files);
        assert_eq!(z1, z2);
        let r = ZipReader::open(&z1).unwrap();
        let names: Vec<_> = r.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a/x.bin", "b.txt"]);
        assert_eq!(r.read_name("b.txt").unwrap().unwrap(), files["b.txt"]);
        assert_eq!(r.read_name("a/x.bin").unwrap().unwrap(), vec![1, 2, 3]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(ZipReader::open(b"not a zip at all, definitely not").is_err());
    }
}
