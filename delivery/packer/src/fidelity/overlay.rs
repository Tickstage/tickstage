//! 仅在解析实际用到的文件时解压。每个效果独立记录来源，可共享同一份压缩字节。
//! 此模块没有写入或清理文件的权限需求，也不从环境变量或用户目录探测资源。

use super::fallback;
use crate::zip::ZipReader;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use studio_item_fx::pack::{AssetFallback, AssetKind, MAX_FILE_BYTES};
use studio_item_fx::{DiagCode, Diagnostic, ResourceLocation};

pub const SOURCE_CLIENT_JAR: &str = "client-jar";
pub const SOURCE_DISPLAY_STUB: &str = "stub(display-only)";
pub use fallback::{SOURCE as SOURCE_GEOMETRY_FALLBACK, TEMPLATES as GEOMETRY_FALLBACK_TEMPLATES};

#[derive(Debug, Clone, Copy, Default)]
pub struct OverlayOptions<'a> {
    /// 调用方明确提供的本地资源 ZIP 或客户端 JAR。路径不进入记录。
    pub client_jar: Option<&'a Path>,
    /// 仅对支持的父模型使用纯算法几何，不提供任何贴图。
    pub geometry_fallback: bool,
}

struct LocalZip {
    zip: ZipReader<'static>,
    index: BTreeMap<String, usize>,
}

impl LocalZip {
    fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("无法读取本机资源 ZIP：{e}"))?;
        let zip = ZipReader::open_owned(bytes)?;
        let mut index = BTreeMap::new();
        for (i, e) in zip.entries.iter().enumerate() {
            if e.name.starts_with("assets/minecraft/") && !e.name.ends_with('/') && index.insert(e.name.clone(), i).is_some() {
                return Err("本机资源 ZIP 中存在重复条目".into());
            }
        }
        Ok(Self { zip, index })
    }

    fn read(&self, rel: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(&i) = self.index.get(rel) else { return Ok(None) };
        self.zip.read_limited(&self.zip.entries[i], MAX_FILE_BYTES).map(Some)
    }
}

/// 传给 `AssetLibrary::open_with_fallback`。包内资源由 item-fx 优先解析；本层只补缺。
pub struct Overlay {
    local: Option<Arc<LocalZip>>,
    geometry_fallback: bool,
    used: Mutex<BTreeMap<String, &'static str>>,
}

impl Overlay {
    /// 导入与交付校验只允许原创算法模板，始终忽略当前线程的预览资源。
    pub(crate) fn offline() -> Arc<Self> {
        Arc::new(Self { local: None, geometry_fallback: true, used: Mutex::default() })
    }

    pub fn new(opts: &OverlayOptions) -> Result<Arc<Self>, String> {
        Ok(Arc::new(Self {
            local: opts.client_jar.map(LocalZip::open).transpose()?.map(Arc::new),
            geometry_fallback: opts.geometry_fallback,
            used: Mutex::default(),
        }))
    }

    /// 共享只读 ZIP，重新开始本效果的使用记录。
    pub fn for_effect(&self) -> Arc<Self> {
        Arc::new(Self { local: self.local.clone(), geometry_fallback: self.geometry_fallback, used: Mutex::default() })
    }

    /// 仅返回已读取的逻辑资源名及来源，不含文件内容或本机路径。
    pub fn records(&self) -> Vec<Value> {
        self.used
            .lock()
            .unwrap()
            .iter()
            .map(|(file, &source)| match source {
                SOURCE_CLIENT_JAR => json!({ "file": file, "source": source, "redistributable": false, "inMemory": true }),
                SOURCE_GEOMETRY_FALLBACK => json!({ "file": file, "source": source, "approximate": true, "inMemory": true }),
                _ => json!({ "file": file, "source": source, "inMemory": true }),
            })
            .collect()
    }

    fn local_file(&self, rel: &str) -> Result<Option<Vec<u8>>, String> {
        let Some(local) = &self.local else { return Ok(None) };
        let Some(bytes) = local.read(rel)? else { return Ok(None) };
        // 精简 ZIP 有时仅保留 generated 的描述字段。空壳不能吞掉 layer0 的挤出几何。
        if matches!(rel, "assets/minecraft/models/item/generated.json" | "assets/minecraft/models/item/handheld.json")
            && serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(|v| v.is_object() && v.get("parent").is_none() && v.get("elements").is_none())
        {
            return Ok(None);
        }
        self.used.lock().unwrap().insert(rel.into(), SOURCE_CLIENT_JAR);
        Ok(Some(bytes))
    }

    /// 供目标渲染器取粒子定义和帧。粒子不在物品图集里。
    pub fn particle_file(&self, rel: &str) -> Result<Option<Vec<u8>>, String> {
        if !((rel.starts_with("assets/minecraft/particles/") && rel.ends_with(".json"))
            || (rel.starts_with("assets/minecraft/textures/particle/") && rel.ends_with(".png")))
        {
            return Ok(None);
        }
        super::safe_entry_name(rel)?;
        self.local_file(rel)
    }
}

impl AssetFallback for Overlay {
    fn read(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic> {
        if loc.namespace != "minecraft" {
            return Ok(None);
        }
        let (dir, ext) = match kind {
            AssetKind::ItemDefinition => ("items", ".json"),
            AssetKind::Model => ("models", ".json"),
            AssetKind::Texture => ("textures", ".png"),
            AssetKind::TextureMeta => ("textures", ".png.mcmeta"),
            _ => return Ok(None),
        };
        let rel = format!("assets/minecraft/{dir}/{}{ext}", loc.path);
        let io = |e| Diagnostic::error(DiagCode::Io, &rel, e);
        super::safe_entry_name(&rel).map_err(io)?;
        if let Some(bytes) = self.local_file(&rel).map_err(io)? {
            return Ok(Some(bytes));
        }
        if kind != AssetKind::Model {
            return Ok(None);
        }
        // 插件固定 ItemDisplayTransform.NONE，不需要 block/block 的 display 变换。
        let (value, source) = match loc.path.as_str() {
            "block/block" => (json!({}), SOURCE_DISPLAY_STUB),
            path if self.geometry_fallback => match fallback::template(path) {
                Some(v) => (v, SOURCE_GEOMETRY_FALLBACK),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        self.used.lock().unwrap().insert(rel, source);
        Ok(Some(crate::pack::pretty(&value)))
    }
}

/// 保留已有的参数形式；返回只读资源层，调用方须将其传给 `AssetLibrary::open_with_fallback`。
/// 资源解析由实际模型与图集驱动，不预取整个 verify 摘要中的引用。
pub fn vanilla_overlay_with(_pack_dir: &Path, _verify_summary: &Value, opts: &OverlayOptions) -> Result<Arc<Overlay>, String> {
    Overlay::new(opts)
}

/// 显式关闭算法几何，仅使用 ZIP、display 空桩与 item-fx 内置能力。
pub fn vanilla_overlay(pack_dir: &Path, verify_summary: &Value, client_jar: Option<&Path>) -> Result<Arc<Overlay>, String> {
    vanilla_overlay_with(pack_dir, verify_summary, &OverlayOptions { client_jar, geometry_fallback: false })
}
