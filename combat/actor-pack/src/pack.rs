//! 资源包组装与合并（确定性 zip，复用 studio-delivery）。

use std::collections::BTreeMap;

use serde_json::{json, Value};
use studio_delivery::zip::{write_zip, ZipReader};

/// 1.21.11 资源包版本。
pub const RESOURCE_PACK_FORMAT: i64 = 75;

pub fn mcmeta(description: &str) -> Vec<u8> {
    studio_delivery::pack::pack_mcmeta(description)
}

pub fn zip(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    write_zip(files)
}

pub fn read_zip(data: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let z = ZipReader::open(data)?;
    let mut out = BTreeMap::new();
    for e in &z.entries {
        if e.name.ends_with('/') {
            continue;
        }
        out.insert(e.name.clone(), z.read(e)?);
    }
    Ok(out)
}

/// pack.mcmeta 声明的可用版本区间。
pub fn format_range(mcmeta: &[u8]) -> Result<(i64, i64), String> {
    let v: Value = serde_json::from_slice(mcmeta).map_err(|e| format!("pack.mcmeta 不是 JSON：{e}"))?;
    let p = v.get("pack").ok_or("pack.mcmeta 缺少 pack")?;
    let int = |k: &str| p.get(k).and_then(|x| x.as_i64().or_else(|| x.as_array().and_then(|a| a.first()).and_then(Value::as_i64)));
    match (int("min_format"), int("max_format"), p.get("pack_format").and_then(Value::as_i64)) {
        (Some(a), Some(b), _) => Ok((a, b)),
        (_, _, Some(f)) => Ok((f, f)),
        _ => Err("pack.mcmeta 没有 min_format/max_format 或 pack_format".into()),
    }
}

#[derive(Debug, Clone, Default)]
pub struct MergeReport {
    pub base_entries: usize,
    pub ours_entries: usize,
    pub merged_entries: usize,
    pub identical: Vec<String>,
    pub conflicts: Vec<String>,
    pub base_namespaces: Vec<String>,
    pub problems: Vec<String>,
}

impl MergeReport {
    pub fn ok(&self) -> bool {
        self.conflicts.is_empty() && self.problems.is_empty()
    }
    pub fn to_json(&self) -> Value {
        json!({
            "ok": self.ok(),
            "baseEntries": self.base_entries,
            "oursEntries": self.ours_entries,
            "mergedEntries": self.merged_entries,
            "identical": self.identical,
            "conflicts": self.conflicts,
            "baseNamespaces": self.base_namespaces,
            "problems": self.problems,
        })
    }
}

fn namespaces(files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut ns: Vec<String> = files.keys().filter_map(|k| k.strip_prefix("assets/")?.split('/').next().map(str::to_string)).collect();
    ns.sort();
    ns.dedup();
    ns
}

/// 把已有资源包（如 rune_crystal）与角色包合并。同路径同内容视为共享；同路径不同内容为冲突，
/// 不产出合并包。pack.mcmeta 重新生成，要求双方都支持 1.21.11（格式 75）。
pub fn merge(base: &BTreeMap<String, Vec<u8>>, ours: &BTreeMap<String, Vec<u8>>, description: &str) -> (Option<BTreeMap<String, Vec<u8>>>, MergeReport) {
    let mut r = MergeReport { base_entries: base.len(), ours_entries: ours.len(), base_namespaces: namespaces(base), ..Default::default() };
    for (name, files) in [("基础包", base), ("角色包", ours)] {
        match files.get("pack.mcmeta").map(|m| format_range(m)) {
            None => r.problems.push(format!("{name}缺少 pack.mcmeta")),
            Some(Err(e)) => r.problems.push(format!("{name}：{e}")),
            Some(Ok((a, b))) if !(a..=b).contains(&RESOURCE_PACK_FORMAT) => {
                r.problems.push(format!("{name}声明的格式 {a}..={b} 不含 1.21.11 的 {RESOURCE_PACK_FORMAT}"))
            }
            _ => {}
        }
    }
    let mut merged = base.clone();
    for (k, v) in ours {
        if k == "pack.mcmeta" {
            continue;
        }
        match base.get(k) {
            Some(b) if b == v => r.identical.push(k.clone()),
            Some(_) => r.conflicts.push(k.clone()),
            None => {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    // 原版语义：后加载的包按路径覆盖；本工具只允许无冲突合并，避免一方的模型被悄悄替换。
    merged.insert("pack.mcmeta".into(), mcmeta(description));
    r.merged_entries = merged.len();
    if r.ok() {
        (Some(merged), r)
    } else {
        (None, r)
    }
}

pub fn hashes(data: &[u8]) -> Value {
    json!({
        "size": data.len(),
        "sha1": studio_delivery::hash::hex(&studio_delivery::hash::sha1(data)),
        "sha256": studio_delivery::hash::hex(&studio_delivery::hash::sha256(data)),
    })
}

pub fn sha256_hex(data: &[u8]) -> String {
    studio_delivery::hash::hex(&studio_delivery::hash::sha256(data))
}
