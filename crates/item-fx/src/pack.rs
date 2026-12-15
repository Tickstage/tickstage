//! 资源包文件访问：所有读取都限定在包根目录内，并解析图集（atlas）来源。

use crate::diag::{DiagCode, Diagnostic, ResourceLocation};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// 单个资源文件的读取上限，防止误读巨型文件。
pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    ItemDefinition,
    Model,
    Texture,
    TextureMeta,
    Atlas,
}

impl AssetKind {
    fn dir_ext(self) -> (&'static str, &'static str) {
        match self {
            Self::ItemDefinition => ("items", ".json"),
            Self::Model => ("models", ".json"),
            Self::Texture => ("textures", ".png"),
            Self::TextureMeta => ("textures", ".png.mcmeta"),
            Self::Atlas => ("atlases", ".json"),
        }
    }
}

/// 仅用于补充包内缺失的物品定义、模型、纹理和纹理元数据。实现方不得更改原包。
/// 导出、枚举文件和读取图集仍只访问 `Pack` 的根目录。
pub trait AssetFallback: Send + Sync {
    fn read(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic>;
}

/// 1.21.11 起物品纹理与方块纹理分属两张图集；一个物品模型的所有纹理必须来自同一张。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Atlas {
    Blocks,
    Items,
}

#[derive(Debug, Clone)]
enum AtlasSource {
    Directory { atlas: Atlas, source: String, prefix: String },
    Single { atlas: Atlas, resource: ResourceLocation, sprite: ResourceLocation },
}

/// 图集来源：原版默认 `block/`→blocks、`item/`→items，再叠加包内
/// `assets/minecraft/atlases/{blocks,items}.json` 的 `directory`/`single` 来源。
#[derive(Debug, Clone)]
pub struct AtlasConfig {
    sources: Vec<AtlasSource>,
    /// 包内图集文件含本实现不解析的来源类型（filter/unstitch/paletted_permutations 等）。
    pub has_unparsed_sources: bool,
}

impl AtlasConfig {
    fn vanilla() -> Self {
        Self {
            sources: vec![
                AtlasSource::Directory { atlas: Atlas::Blocks, source: "block".into(), prefix: "block/".into() },
                AtlasSource::Directory { atlas: Atlas::Items, source: "item".into(), prefix: "item/".into() },
            ],
            has_unparsed_sources: false,
        }
    }

    /// 纹理 ID → (所在图集, 实际 png 文件的资源位置)。不在任何图集内返回 `None`。
    pub fn locate(&self, sprite: &ResourceLocation) -> Option<(Atlas, ResourceLocation)> {
        // 后加入的来源优先，便于包覆盖。
        for s in self.sources.iter().rev() {
            match s {
                AtlasSource::Single { atlas, resource, sprite: id } if id == sprite => {
                    return Some((*atlas, resource.clone()));
                }
                AtlasSource::Directory { atlas, source, prefix } => {
                    if let Some(rest) = sprite.path.strip_prefix(prefix.as_str()) {
                        if !rest.is_empty() {
                            let path = if source.is_empty() { rest.to_string() } else { format!("{source}/{rest}") };
                            return Some((*atlas, ResourceLocation::new(&sprite.namespace, &path)));
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
}

/// 一个已打开的本地资源包（目录形式）。
#[derive(Debug, Clone)]
pub struct Pack {
    root: PathBuf,
    pub atlas: AtlasConfig,
}

impl Pack {
    /// 打开资源包目录。第二个返回值是打开阶段的诊断（缺 pack.mcmeta、图集文件有误等）。
    pub fn open(root: impl AsRef<Path>) -> Result<(Self, Vec<Diagnostic>), Diagnostic> {
        let shown = root.as_ref().display().to_string();
        let root = fs::canonicalize(root.as_ref())
            .map_err(|e| Diagnostic::error(DiagCode::Io, &shown, format!("无法打开资源包目录：{e}")))?;
        if !root.is_dir() {
            return Err(Diagnostic::error(DiagCode::Io, &shown, "资源包必须是目录（暂不支持 zip）"));
        }
        let mut diags = Vec::new();
        let mut pack = Self { root, atlas: AtlasConfig::vanilla() };
        if !pack.root.join("pack.mcmeta").is_file() {
            diags.push(Diagnostic::warning(DiagCode::Io, "pack.mcmeta", "资源包根目录缺少 pack.mcmeta，真客户端不会识别该包"));
        }
        for (name, atlas) in [("blocks", Atlas::Blocks), ("items", Atlas::Items)] {
            let loc = ResourceLocation::new("minecraft", name);
            match pack.read(AssetKind::Atlas, &loc) {
                Ok(Some(bytes)) => pack.parse_atlas(&bytes, atlas, &loc, &mut diags),
                Ok(None) => {}
                Err(d) => diags.push(d),
            }
        }
        Ok((pack, diags))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn rel_path(kind: AssetKind, loc: &ResourceLocation) -> PathBuf {
        let (dir, ext) = kind.dir_ext();
        let mut p = PathBuf::from("assets");
        p.push(&loc.namespace);
        p.push(dir);
        for seg in loc.path.split('/') {
            p.push(seg);
        }
        let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        p.set_file_name(format!("{file}{ext}"));
        p
    }

    /// 读取资源文件。文件不存在返回 `Ok(None)`；越界（含符号链接逃逸）、过大或 IO 错误返回诊断。
    pub fn read(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic> {
        let rel = Self::rel_path(kind, loc);
        let subject = rel.display().to_string();
        let full = self.root.join(&rel);
        let meta = match fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Diagnostic::error(DiagCode::Io, subject, e.to_string())),
        };
        let canon = fs::canonicalize(&full).map_err(|e| Diagnostic::error(DiagCode::Io, &subject, e.to_string()))?;
        if !canon.starts_with(&self.root) {
            return Err(Diagnostic::error(DiagCode::OutsidePack, subject, "文件解析到资源包目录之外（符号链接逃逸），拒绝读取"));
        }
        let len = if meta.file_type().is_symlink() { fs::metadata(&canon).map(|m| m.len()).unwrap_or(0) } else { meta.len() };
        if len > MAX_FILE_BYTES {
            return Err(Diagnostic::error(DiagCode::FileTooLarge, subject, format!("文件 {len} 字节，超过上限 {MAX_FILE_BYTES}")));
        }
        if !canon.is_file() {
            return Ok(None);
        }
        fs::read(&canon).map(Some).map_err(|e| Diagnostic::error(DiagCode::Io, subject, e.to_string()))
    }

    /// 列出 `assets/<namespace>/items/` 下所有物品定义的 ID（递归，排序）。
    pub fn list_item_definitions(&self, namespace: &str) -> Vec<ResourceLocation> {
        let base = self.root.join("assets").join(namespace).join("items");
        let mut out = Vec::new();
        let mut stack = vec![base.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    stack.push(p);
                } else if let Some(rel) = p.strip_prefix(&base).ok().and_then(|r| r.to_str()) {
                    if let Some(stem) = rel.strip_suffix(".json") {
                        if let Ok(loc) = ResourceLocation::parse(&format!("{namespace}:{}", stem.replace('\\', "/"))) {
                            out.push(loc);
                        }
                    }
                }
            }
        }
        out.sort();
        out
    }

    fn parse_atlas(&mut self, bytes: &[u8], atlas: Atlas, loc: &ResourceLocation, diags: &mut Vec<Diagnostic>) {
        let subject = format!("atlases/{}.json", loc.path);
        let v: Value = match serde_json::from_slice(bytes) {
            Ok(v) => v,
            Err(e) => {
                diags.push(Diagnostic::error(DiagCode::InvalidJson, subject, e.to_string()));
                return;
            }
        };
        let Some(list) = v.get("sources").and_then(Value::as_array) else {
            diags.push(Diagnostic::error(DiagCode::InvalidJson, subject, "缺少 sources 数组"));
            return;
        };
        for s in list {
            let ty = s.get("type").and_then(Value::as_str).unwrap_or("");
            match ty.strip_prefix("minecraft:").unwrap_or(ty) {
                "directory" => {
                    let source = s.get("source").and_then(Value::as_str).unwrap_or("").to_string();
                    let prefix = s.get("prefix").and_then(Value::as_str).unwrap_or("").to_string();
                    if source.split('/').any(|seg| seg == "..") {
                        diags.push(Diagnostic::error(DiagCode::OutsidePack, &subject, "directory 来源含 `..`，已忽略"));
                        continue;
                    }
                    self.atlas.sources.push(AtlasSource::Directory { atlas, source, prefix });
                }
                "single" => {
                    let Some(res) = s.get("resource").and_then(Value::as_str) else { continue };
                    let Ok(resource) = ResourceLocation::parse(res) else {
                        diags.push(Diagnostic::error(DiagCode::InvalidResourceLocation, &subject, format!("single 来源 `{res}` 非法")));
                        continue;
                    };
                    let sprite = s.get("sprite").and_then(Value::as_str).and_then(|x| ResourceLocation::parse(x).ok()).unwrap_or_else(|| resource.clone());
                    self.atlas.sources.push(AtlasSource::Single { atlas, resource, sprite });
                }
                other => {
                    self.atlas.has_unparsed_sources = true;
                    diags.push(Diagnostic::warning(DiagCode::TextureNotInAtlas, &subject, format!("图集来源类型 `{other}` 未实现，相关纹理按直接路径近似加载")));
                }
            }
        }
    }
}
