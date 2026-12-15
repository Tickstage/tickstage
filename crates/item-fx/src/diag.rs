//! 诊断信息与资源位置（命名空间 ID）。

use serde::Serialize;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// 预览结果与真客户端不同（缺失模型/纹理会以紫黑方块代替）。
    Error,
    /// 能预览，但可能与真客户端不一致，或使用了近似。
    Warning,
    /// 提示性信息（例如条件分支取了回退值）。
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagCode {
    InvalidResourceLocation,
    OutsidePack,
    FileTooLarge,
    Io,
    InvalidJson,
    MissingItemDefinition,
    MissingModel,
    MissingTexture,
    InvalidItemDefinition,
    InvalidModel,
    ParentCycle,
    ParentTooDeep,
    TextureAliasCycle,
    UnresolvedTextureVariable,
    UnsupportedItemModelType,
    ItemModelBranchFallback,
    UnsupportedTintSource,
    UnsupportedParent,
    BuiltinApproximation,
    InvalidTexture,
    InvalidMcmeta,
    TextureNotInAtlas,
    MixedAtlas,
    ElementOutOfRange,
    UvOutOfRange,
    LimitExceeded,
    InvalidTimeline,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: DiagCode,
    /// 出问题的资源 ID、文件或时间线路径。
    pub subject: String,
    pub message: String,
}

impl Diagnostic {
    pub fn new(severity: Severity, code: DiagCode, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self { severity, code, subject: subject.into(), message: message.into() }
    }
    pub fn error(code: DiagCode, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, subject, message)
    }
    pub fn warning(code: DiagCode, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, subject, message)
    }
    pub fn info(code: DiagCode, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Info, code, subject, message)
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{:?}/{:?}] {}: {}", self.severity, self.code, self.subject, self.message)
    }
}

/// `namespace:path` 形式的资源 ID；省略命名空间时为 `minecraft`。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceLocation {
    pub namespace: String,
    pub path: String,
}

impl ResourceLocation {
    /// 按 Minecraft 规则校验：命名空间 `[a-z0-9_.-]`，路径 `[a-z0-9_.-/]`；
    /// 额外拒绝空段、`.`、`..` 段，保证解析后的文件路径不可能逃出资源包。
    pub fn parse(s: &str) -> Result<Self, String> {
        let (ns, path) = match s.split_once(':') {
            Some((ns, p)) => (ns, p),
            None => ("minecraft", s),
        };
        if ns.is_empty() || !ns.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-')) {
            return Err(format!("命名空间 `{ns}` 含非法字符（仅允许 a-z 0-9 _ . -）"));
        }
        if path.is_empty() || !path.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'/')) {
            return Err(format!("路径 `{path}` 为空或含非法字符（仅允许 a-z 0-9 _ . - /）"));
        }
        if path.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
            return Err(format!("路径 `{path}` 含空段或 `.`/`..` 段"));
        }
        Ok(Self { namespace: ns.to_string(), path: path.to_string() })
    }

    pub fn new(namespace: &str, path: &str) -> Self {
        Self { namespace: namespace.into(), path: path.into() }
    }
}

impl fmt::Display for ResourceLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.path)
    }
}

impl Serialize for ResourceLocation {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rules() {
        assert_eq!(ResourceLocation::parse("item/x").unwrap().to_string(), "minecraft:item/x");
        assert_eq!(ResourceLocation::parse("a.b:c/d_e-1").unwrap().namespace, "a.b");
        for bad in ["", "A:b", "a:", "a:B", "a:../x", "a:x//y", "a:./x", "a:x/..", "a:x\\y", "a:b c"] {
            assert!(ResourceLocation::parse(bad).is_err(), "{bad} 应被拒绝");
        }
    }
}
