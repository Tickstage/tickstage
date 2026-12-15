//! 输入解析：场景 JSON 文件 / 可信 TypeScript 效果脚本 / SDK 内置作品 id → 经 core 强制校验的场景。
//!
//! 脚本与作品 id 一律通过现有 SDK CLI（`node sdk/src/cli.ts build`）生成场景 JSON；
//! 无论来源，最终都由 `studio_core::parse_scene` 校验，下游只消费 JSON。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};
use studio_core::{parse_scene, Issue, Scene};

use crate::diag::{exit, Failure, Partial};
use crate::imaging::sha256_hex;

/// SDK 构建参数（只对脚本 / 作品 id 有效）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BuildArgs {
    pub seed: Option<String>,
    pub variant: Option<String>,
    pub params: Vec<String>,
    pub params_json: Option<String>,
    pub id: Option<String>,
}

impl BuildArgs {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn to_args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if let Some(s) = &self.seed {
            a.extend(["--seed".into(), s.clone()]);
        }
        if let Some(v) = &self.variant {
            a.extend(["--variant".into(), v.clone()]);
        }
        for p in &self.params {
            a.extend(["--param".into(), p.clone()]);
        }
        if let Some(j) = &self.params_json {
            a.extend(["--params-json".into(), j.clone()]);
        }
        if let Some(i) = &self.id {
            a.extend(["--id".into(), i.clone()]);
        }
        a
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Scene,
    Script,
    Effect,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Scene => "scene",
            Self::Script => "script",
            Self::Effect => "effect",
        }
    }
}

/// 一条输入：引用 + 构建参数；`base` 为相对路径的解析基准（列表文件所在目录）。
#[derive(Clone, Debug, PartialEq)]
pub struct InputSpec {
    pub reference: String,
    pub build: BuildArgs,
    pub base: Option<PathBuf>,
    /// 附加的来源信息（如 SDK batch manifest 条目），原样写入报告 `source`。
    pub extra: Option<Value>,
    /// 期望的场景 sha256（来自 manifest），不一致即失败。
    pub expect_sha256: Option<String>,
}

impl InputSpec {
    pub fn new(reference: impl Into<String>, build: BuildArgs) -> Self {
        Self {
            reference: reference.into(),
            build,
            base: None,
            extra: None,
            expect_sha256: None,
        }
    }

    fn resolved_path(&self) -> PathBuf {
        let p = PathBuf::from(&self.reference);
        match &self.base {
            Some(b) if p.is_relative() => b.join(p),
            _ => p,
        }
    }

    pub fn kind(&self) -> SourceKind {
        let r = self.reference.to_ascii_lowercase();
        if r.ends_with(".json") {
            SourceKind::Scene
        } else if r.ends_with(".ts") || r.ends_with(".mts") {
            SourceKind::Script
        } else if self.resolved_path().is_file() {
            SourceKind::Scene
        } else {
            SourceKind::Effect
        }
    }
}

/// 外部工具与仓库位置。
#[derive(Clone, Debug)]
pub struct Env {
    pub root: PathBuf,
    pub node: PathBuf,
    pub sdk_cli: PathBuf,
}

impl Env {
    /// `STUDIO_ROOT`（默认编译时的仓库根）、`STUDIO_NODE`（默认 PATH 中的 node）、`STUDIO_SDK_CLI`。
    pub fn from_env() -> Self {
        let root = std::env::var_os("STUDIO_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
        let root = root.canonicalize().unwrap_or(root);
        let node =
            std::env::var_os("STUDIO_NODE").map_or_else(|| PathBuf::from("node"), PathBuf::from);
        let sdk_cli = std::env::var_os("STUDIO_SDK_CLI")
            .map_or_else(|| root.join("sdk/src/cli.ts"), PathBuf::from);
        Self {
            root,
            node,
            sdk_cli,
        }
    }

    /// 报告里使用的路径：在仓库内则相对仓库根，否则原样。
    pub fn display_path(&self, p: &Path) -> String {
        let abs = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        abs.strip_prefix(&self.root)
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_else(|_| p.to_string_lossy().into_owned())
    }
}

/// 经 core 校验后的场景与其来源信息。
#[derive(Clone, Debug)]
pub struct Prepared {
    pub scene: Scene,
    pub core_warnings: Vec<Issue>,
    pub raw: Value,
    /// 原始字节，原样写入作品目录的 `scene.json`。
    pub bytes: Vec<u8>,
    pub sha256: String,
    pub title: String,
    pub source: Value,
    /// SDK 构建时的警告（stderr 诊断里的 warnings），原样保留。
    pub sdk_warnings: Vec<Value>,
    /// 场景内相对引用（`x-layers` 的资源文件）的解析基准：场景文件 / 脚本所在目录，
    /// 作品 id 为 `examples/effects`。与调用者的工作目录无关。
    pub base_dir: PathBuf,
}

/// 作品目录名必须安全：符合 core id 规则，且不能以 `.` 开头（排除 `.`、`..` 与隐藏/临时目录）。
pub fn safe_dir_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn partial_from(bytes: &[u8]) -> Partial {
    let raw: Option<Value> = serde_json::from_slice(bytes).ok();
    let get = |k: &str| raw.as_ref().and_then(|r| r.get(k));
    Partial {
        id: get("id").and_then(Value::as_str).map(str::to_string),
        title: get("meta")
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .map(str::to_string),
        seed: get("seed").and_then(Value::as_u64),
        duration_ticks: get("durationTicks")
            .and_then(Value::as_u64)
            .map(|d| d as u32),
        bytes: Some(bytes.to_vec()),
    }
}

/// SDK stderr 中最后一行 JSON 诊断 `{ok, errors, warnings}`。
fn sdk_diag(stderr: &str) -> (Vec<Value>, Vec<Value>) {
    for line in stderr.lines().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
            if v.get("errors").is_some() || v.get("warnings").is_some() {
                let arr = |k: &str| {
                    v.get(k)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                };
                return (arr("errors"), arr("warnings"));
            }
        }
    }
    (Vec::new(), Vec::new())
}

fn run_sdk(spec: &InputSpec, env: &Env) -> Result<(Vec<u8>, Vec<Value>), Failure> {
    let reference = match spec.kind() {
        SourceKind::Script => spec.resolved_path().to_string_lossy().into_owned(),
        _ => spec.reference.clone(),
    };
    let mut cmd = Command::new(&env.node);
    cmd.arg(&env.sdk_cli)
        .arg("build")
        .arg(&reference)
        .args(spec.build.to_args());
    let out = cmd.output().map_err(|e| {
        Failure::new(
            "sdk",
            exit::RUNTIME,
            "node_unavailable",
            format!("无法启动 {}: {e}", env.node.display()),
        )
        .hint("安装 Node ≥ 24，或用 STUDIO_NODE 指定路径")
    })?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let (errors, warnings) = sdk_diag(&stderr);
    if !out.status.success() {
        let code = out.status.code().unwrap_or(3);
        let exit_code = match code {
            1 => exit::INVALID,
            2 => exit::USAGE,
            _ => exit::RUNTIME,
        };
        let errors = if errors.is_empty() {
            vec![json!({
                "code": "sdk_failed",
                "message": format!("SDK 构建失败（退出码 {code}）"),
                "stderr": stderr.chars().rev().take(2000).collect::<String>().chars().rev().collect::<String>(),
            })]
        } else {
            errors
        };
        let mut f = Failure::with_errors("sdk", exit_code, errors);
        f.warnings = warnings;
        return Err(f);
    }
    Ok((out.stdout, warnings))
}

/// 解析输入、必要时调用 SDK 生成场景，并用 core 强制校验。
pub fn prepare(spec: &InputSpec, env: &Env) -> Result<Prepared, Failure> {
    let kind = spec.kind();
    let (bytes, sdk_warnings) = match kind {
        SourceKind::Scene => {
            if !spec.build.is_empty() {
                return Err(Failure::usage(
                    "--seed/--variant/--param/--params-json/--id 只适用于脚本或作品 id，场景 JSON 已固定",
                ));
            }
            let path = spec.resolved_path();
            let bytes = std::fs::read(&path)
                .map_err(|e| Failure::io("input", &format!("读取 {}", path.display()), e))?;
            (bytes, Vec::new())
        }
        SourceKind::Script | SourceKind::Effect => run_sdk(spec, env)?,
    };
    let sha256 = sha256_hex(&bytes);
    let partial = partial_from(&bytes);

    if let Some(expect) = &spec.expect_sha256 {
        if !expect.eq_ignore_ascii_case(&sha256) {
            return Err(Failure::new(
                "input",
                exit::INVALID,
                "manifest_mismatch",
                format!("场景文件 sha256={sha256} 与 manifest 记录的 {expect} 不一致"),
            )
            .hint("文件在 batch 之后被改过或 manifest 过期；重新运行 SDK batch")
            .partial(partial));
        }
    }

    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t,
        Err(e) => {
            return Err(Failure::new(
                "core",
                exit::INVALID,
                "invalid_json",
                format!("不是 UTF-8: {e}"),
            )
            .partial(partial))
        }
    };
    let parsed = match parse_scene(text) {
        Ok(p) => p,
        Err(e) => {
            let mut f = Failure::with_errors(
                "core",
                exit::INVALID,
                e.errors
                    .iter()
                    .map(|i| serde_json::to_value(i).unwrap_or(Value::Null))
                    .collect(),
            );
            f.warnings = e
                .warnings
                .iter()
                .map(|i| serde_json::to_value(i).unwrap_or(Value::Null))
                .collect();
            return Err(f.partial(partial));
        }
    };
    let raw: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let scene = parsed.scene;
    if !safe_dir_id(&scene.id) {
        return Err(Failure::new(
            "input",
            exit::INVALID,
            "unsafe_id",
            format!("场景 id {:?} 不能作为作品目录名（不得以 . 开头）", scene.id),
        )
        .hint("用 --id 指定，或修改场景 id"));
    }
    let meta = raw.get("meta");
    let title = meta
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .unwrap_or(&scene.id)
        .to_string();

    let mut source = json!({ "kind": kind.as_str() });
    let reference = match kind {
        SourceKind::Scene | SourceKind::Script => env.display_path(&spec.resolved_path()),
        SourceKind::Effect => spec.reference.clone(),
    };
    source["ref"] = Value::String(reference);
    if let Some(m) = meta {
        for k in ["sdk", "effect", "variant", "params"] {
            if let Some(v) = m.get(k) {
                source[k] = v.clone();
            }
        }
    }
    if let Some(extra) = &spec.extra {
        source["manifest"] = extra.clone();
    }
    let base_dir = match kind {
        SourceKind::Scene | SourceKind::Script => {
            let p = spec.resolved_path();
            let p = p.canonicalize().unwrap_or(p);
            p.parent().map(Path::to_path_buf).unwrap_or_default()
        }
        SourceKind::Effect => env.root.join("examples/effects"),
    };

    Ok(Prepared {
        scene,
        core_warnings: parsed.warnings,
        raw,
        bytes,
        sha256,
        title,
        source,
        sdk_warnings,
        base_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_ids() {
        assert!(safe_dir_id("frost-bloom.default.7"));
        assert!(!safe_dir_id("."));
        assert!(!safe_dir_id(".."));
        assert!(!safe_dir_id(".hidden"));
        assert!(!safe_dir_id("a/b"));
        assert!(!safe_dir_id(""));
    }

    #[test]
    fn kinds() {
        let k = |r: &str| InputSpec::new(r, BuildArgs::default()).kind();
        assert_eq!(k("a/b.json"), SourceKind::Scene);
        assert_eq!(k("x.ts"), SourceKind::Script);
        assert_eq!(k("frost-bloom"), SourceKind::Effect);
    }

    #[test]
    fn sdk_diag_parsing() {
        let (e, w) =
            sdk_diag("noise\n{\"ok\":false,\"errors\":[{\"code\":\"x\"}],\"warnings\":[]}\n");
        assert_eq!(e.len(), 1);
        assert!(w.is_empty());
    }
}
