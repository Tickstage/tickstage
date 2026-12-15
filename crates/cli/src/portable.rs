//! 便携重放包：把带 `x-layers` 依赖的场景连同它明确引用的资源打成一个独立目录，
//! 复制到任何位置、机器或交给另一个 Agent 都能原样校验与重放（docs/portable.md）。
//!
//! ```text
//! <包>/scene.json          引用改写到 assets/ 的场景（自己的 sha256，不冒用原 sceneSha256）
//! <包>/origin.scene.json   原始场景字节（sha256 = 原 sceneSha256）
//! <包>/assets/<sha12>-<名> 依赖文件或资源包目录的逐字节副本
//! <包>/portable.json       清单：每个引用的 JSON 指针、原引用、包内路径与原始摘要
//! <包>/audio.json          （有音效时）音源包引用改写到 assets/ 的音效配置
//! <包>/origin.audio.json   （有音效时）原始音效配置字节
//! ```
//!
//! 音效配置与场景同一套规则：`audio.json` 必须等于“原始配置 + 清单登记的 `/packs/i` 改写”，
//! 原创音源包按目录摘要入包；原版 assets 从不入包（`--audio-vanilla` 只在本机试听）。
//!
//! 包是**派生物**：`scene.json` 必须正好等于“把原始场景里登记的引用换成包内路径”的结果，
//! 每个资源的摘要必须等于原依赖的摘要，否则整包拒绝（`portable_*` 错误码，退出码 1）。
//! 作品目录里的包位于 `<作品>/portable/`，原 `scene.json` 与 `report.json` 的既有字段不变。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::diag::{exit, Failure};
use crate::imaging::sha256_hex;
use crate::input::{prepare, Env, InputSpec, Prepared};
use crate::layers::{self, Dependency, Loaded};
use crate::work::audio::{self, AudioSpec, PackRef};
use crate::work::{write_atomic, write_json, REPORT, SCENE};

/// 作品目录内的包子目录名。
pub const DIR: &str = "portable";
pub const MANIFEST: &str = "portable.json";
pub const ORIGIN: &str = "origin.scene.json";
pub const FORMAT: &str = "studio-portable/1";
pub const AUDIO: &str = "audio.json";
pub const AUDIO_ORIGIN: &str = "origin.audio.json";
const ASSETS: &str = "assets";
const MAX_FILES: usize = 4096;
const MAX_BYTES: u64 = 512 << 20;

/// 各轨道里指向文件的字段（`.` 分隔嵌套），`true` 表示目录（资源包）。
/// 与 `layers` 记录的依赖逐条对齐：多一条、少一条都报 `portable_reference_unmapped`。
const REF_FIELDS: &[(&str, &[(&str, bool)])] = &[
    ("choreography", &[("timeline", false), ("inputs", false)]),
    ("model", &[("model", false), ("director.events", false)]),
    ("item-fx", &[("pack", true), ("timeline", false)]),
    ("spatial-fx", &[("scene", false)]),
    ("vanilla-particles", &[("events", false), ("pack",true)]),
];

/// 场景原始字节与可公开的来源信息；重打包时沿着包链保留最初的原始场景。
#[derive(Clone, Debug)]
pub struct Origin {
    pub bytes: Vec<u8>,
    pub source: Value,
    pub inputs_sha256: Option<String>,
}

/// [`resolve`] 的结果：真正要用的输入，以及（来自包或作品目录时）说明与原始场景。
pub struct Resolved {
    pub spec: InputSpec,
    pub info: Option<Value>,
    pub origin: Option<Origin>,
    /// 便携包自带的音效配置（`audio.json`）；render / validate 自动使用。
    pub audio: Option<PathBuf>,
}

#[derive(Default)]
pub struct PackOptions {
    /// 除仓库根与场景目录外允许打包的根目录。
    pub roots: Vec<PathBuf>,
    pub replace: bool,
    /// `portable --audio`：一并打包的音效配置。
    pub audio: Option<PathBuf>,
    pub no_audio: bool,
}

#[derive(Default)]
struct Errs(Vec<Value>);

impl Errs {
    fn push(&mut self, code: &str, path: &str, message: impl Into<String>) {
        self.0
            .push(json!({ "code": code, "path": path, "message": message.into() }));
    }

    fn digest(&mut self, code: &str, path: &str, what: &str, expected: &str, actual: &str) {
        self.0.push(json!({
            "code": code, "path": path, "expected": expected, "actual": actual,
            "message": format!("{what}: 期望 sha256 {expected}，实际 {actual}"),
        }));
    }

    fn finish(self, hint: &str) -> Result<(), Failure> {
        if self.0.is_empty() {
            return Ok(());
        }
        Err(Failure::with_errors("portable", exit::INVALID, self.0).hint(hint))
    }
}

fn fail(code: &str, message: impl Into<String>) -> Failure {
    Failure::new("portable", exit::INVALID, code, message)
}

fn read_json(path: &Path) -> Result<Value, Failure> {
    let bytes = std::fs::read(path)
        .map_err(|e| Failure::io("portable", &format!("读取 {}", path.display()), e))?;
    serde_json::from_slice(&bytes).map_err(|e| {
        fail(
            "portable_bad_manifest",
            format!("{} 不是合法 JSON: {e}", path.display()),
        )
    })
}

fn spec_path(spec: &InputSpec) -> PathBuf {
    let p = PathBuf::from(&spec.reference);
    match &spec.base {
        Some(b) if p.is_relative() => b.join(p),
        _ => p,
    }
}

/// 只有写成路径（`.`、`..`、含分隔符或绝对路径）的目录才当作作品目录 / 便携包，裸名仍是 SDK 作品 id。
fn path_like(spec: &InputSpec) -> bool {
    matches!(spec.reference.as_str(), "." | "..")
        || spec.reference.contains('/')
        || spec.reference.contains(std::path::MAIN_SEPARATOR)
        || Path::new(&spec.reference).is_absolute()
}

fn absolute(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    match (abs.parent(), abs.file_name()) {
        (Some(dir), Some(name)) => dir
            .canonicalize()
            .unwrap_or_else(|_| dir.to_path_buf())
            .join(name),
        _ => abs,
    }
}

/// 引用字段在场景里的位置。
#[derive(Clone, Debug)]
struct Site {
    pointer: String,
    layer: String,
    role: String,
    dir: bool,
    value: String,
}

/// 扫描 `x-layers` 中的文件引用：启用的已知轨道算有效引用，`enabled:false` 的另列（不打包、原样保留）。
fn scan_refs(raw: &Value) -> (Vec<Site>, Vec<Site>) {
    let (mut active, mut skipped) = (Vec::new(), Vec::new());
    let Some(arr) = raw.get(layers::KEY).and_then(Value::as_array) else {
        return (active, skipped);
    };
    for (i, e) in arr.iter().enumerate() {
        let Some(map) = e.as_object() else { continue };
        let kind = map.get("kind").and_then(Value::as_str).unwrap_or("");
        let Some((_, fields)) = REF_FIELDS.iter().find(|(k, _)| *k == kind) else {
            continue;
        };
        let layer = map
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("{kind}-{i}"), str::to_string);
        let disabled = map.get("enabled") == Some(&Value::Bool(false));
        for (role, dir) in fields.iter() {
            let pointer = format!(
                "/{}/{i}/{}",
                layers::KEY,
                role.split('.').collect::<Vec<_>>().join("/")
            );
            let Some(value) = e.pointer(&pointer[format!("/{}/{i}", layers::KEY).len()..]) else {
                continue;
            };
            let Some(value) = value.as_str() else {
                continue;
            };
            let site = Site {
                pointer,
                layer: layer.clone(),
                role: role.to_string(),
                dir: *dir,
                value: value.to_string(),
            };
            if disabled {
                skipped.push(site);
            } else {
                active.push(site);
            }
        }
    }
    (active, skipped)
}

/// 包内场景 = 原始场景里的登记引用换成包内路径；没有引用时就是原始字节。
fn rewrite(origin: &[u8], refs: &[(String, String)]) -> Result<Vec<u8>, String> {
    if refs.is_empty() {
        return Ok(origin.to_vec());
    }
    let mut raw: Value = serde_json::from_slice(origin).map_err(|e| e.to_string())?;
    for (pointer, to) in refs {
        let slot = raw
            .pointer_mut(pointer)
            .ok_or_else(|| format!("原始场景缺少 {pointer}"))?;
        *slot = Value::String(to.clone());
    }
    let mut out = serde_json::to_vec_pretty(&raw).map_err(|e| e.to_string())?;
    out.push(b'\n');
    Ok(out)
}

/// 包内相对路径：`/` 分隔、无空段、无 `.`/`..`、不含隐藏段与反斜杠。
fn safe_rel(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.contains('\\')
        && !s.chars().any(char::is_control)
        && s.split('/')
            .all(|c| !c.is_empty() && !c.starts_with('.') && !c.contains(':'))
}

fn dir_digest(files: &[(String, String)]) -> String {
    let mut manifest = String::new();
    for (rel, sha) in files {
        manifest.push_str(&format!("{rel}\0{sha}\n"));
    }
    sha256_hex(manifest.as_bytes())
}

/// 递归列出非隐藏文件（与分层依赖哈希同一口径），符号链接一律拒绝（防越界与循环）。
fn list_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<String>,
    links: &mut Vec<String>,
) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let ft = e.file_type()?;
        if ft.is_symlink() {
            links.push(rel);
        } else if ft.is_dir() {
            list_files(root, &path, out, links)?;
        } else {
            out.push(rel);
            if out.len() > MAX_FILES {
                return Err(std::io::Error::other(format!("文件数超过 {MAX_FILES}")));
            }
        }
    }
    Ok(())
}

/// 读入的一个资源：文件（`files` 只有一项、路径为空）或目录。
struct Asset {
    name: String,
    src: PathBuf,
    dir: bool,
    sha256: String,
    bytes: u64,
    files: Vec<(String, String, Vec<u8>)>,
}

impl Asset {
    fn read(src: &Path, dir: bool) -> Result<Self, (&'static str, String)> {
        if !dir {
            let data = std::fs::read(src).map_err(|e| {
                (
                    "portable_unreadable",
                    format!("读取 {}: {e}", src.display()),
                )
            })?;
            let sha = sha256_hex(&data);
            return Ok(Self {
                name: String::new(),
                src: src.to_path_buf(),
                dir,
                sha256: sha.clone(),
                bytes: data.len() as u64,
                files: vec![(String::new(), sha, data)],
            });
        }
        let (mut list, mut links) = (Vec::new(), Vec::new());
        list_files(src, src, &mut list, &mut links).map_err(|e| {
            (
                "portable_unreadable",
                format!("遍历 {}: {e}", src.display()),
            )
        })?;
        if !links.is_empty() {
            return Err((
                "portable_symlink",
                format!(
                    "资源包内有符号链接（拒绝打包，避免越界或循环）: {}",
                    links.join(", ")
                ),
            ));
        }
        list.sort();
        let mut files = Vec::new();
        let mut bytes = 0u64;
        for rel in list {
            let data = std::fs::read(src.join(&rel))
                .map_err(|e| ("portable_unreadable", format!("读取 {rel}: {e}")))?;
            bytes += data.len() as u64;
            if bytes > MAX_BYTES {
                return Err(("portable_too_large", format!("资源包超过 {MAX_BYTES} 字节")));
            }
            files.push((rel, sha256_hex(&data), data));
        }
        let pairs: Vec<(String, String)> = files
            .iter()
            .map(|(r, s, _)| (r.clone(), s.clone()))
            .collect();
        Ok(Self {
            name: String::new(),
            src: src.to_path_buf(),
            dir,
            sha256: dir_digest(&pairs),
            bytes,
            files,
        })
    }

    fn manifest(&self) -> Value {
        let mut v = json!({
            "path": self.name, "kind": if self.dir { "dir" } else { "file" },
            "sha256": self.sha256, "bytes": self.bytes,
        });
        if self.dir {
            v["files"] = Value::Array(
                self.files
                    .iter()
                    .map(|(r, s, d)| json!({ "path": r, "sha256": s, "bytes": d.len() }))
                    .collect(),
            );
        }
        v
    }
}

/// `assets/<sha12>-<安全化的原名>`；原名已带同一前缀（重打包）时不再叠加。
fn asset_name(src: &Path, sha: &str) -> String {
    let prefix = format!("{}-", &sha[..12]);
    let raw = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    name = name.trim_start_matches('.').to_string();
    if let Some(rest) = name.strip_prefix(&prefix) {
        name = rest.to_string();
    }
    if name.is_empty() {
        name = "asset".into();
    }
    format!("{ASSETS}/{prefix}{name}")
}

fn dep_abs(env: &Env, d: &Dependency) -> PathBuf {
    let p = Path::new(&d.path);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        env.root.join(p)
    };
    p.canonicalize().unwrap_or(p)
}

/// 可公开的来源：去掉 manifest 附加信息，仓库外的绝对路径只留文件名。
fn public_source(source: &Value) -> Value {
    let mut s = source.clone();
    if let Some(m) = s.as_object_mut() {
        m.remove("manifest");
        if let Some(r) = m.get("ref").and_then(Value::as_str) {
            let p = Path::new(r);
            if p.is_absolute() {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                m.insert("ref".into(), Value::String(name));
            }
        }
    }
    s
}

/// 写进包里的来源路径：仓库内为相对路径，仓库外只留文件名（不泄漏本机目录）。
fn public_path(env: &Env, p: &Path) -> String {
    let shown = env.display_path(p);
    if Path::new(&shown).is_absolute() {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        shown
    }
}

/// 报告里与像素相关的渲染设置 → 重放命令参数。
fn replay_render(report: Option<&Value>) -> Vec<String> {
    let mut a = vec!["render".to_string(), SCENE.to_string()];
    let Some(r) = report else { return a };
    if let (Some(w), Some(h)) = (r["width"].as_u64(), r["height"].as_u64()) {
        a.extend(["--size".into(), format!("{w}x{h}")]);
    }
    if let Some(f) = r["fps"].as_u64() {
        a.extend(["--fps".into(), f.to_string()]);
    }
    if let Some(m) = r["render"]["msaa"].as_u64() {
        a.extend(["--msaa".into(), m.to_string()]);
    }
    if r["render"]["particles"] == Value::Bool(false) {
        a.push("--no-particles".into());
    }
    if let Some(b) = r["render"]["particleBlend"].as_str() {
        a.extend(["--particle-blend".into(), b.to_string()]);
    }
    a
}

/// 打包来源：已校验的场景与其分层加载结果，以及（来自旧作品时）report 里登记的依赖摘要。
struct Source<'a> {
    p: &'a Prepared,
    loaded: &'a Loaded,
    origin: Origin,
    /// 渲染时 report.dependencies：每个依赖必须与之逐条一致（layer、role、sha256）。
    expect: Option<Vec<Value>>,
    report: Option<Value>,
    audio: Option<&'a AudioSpec>,
}

/// 组装好的包内容（尚未写盘）。
struct Bundle {
    scene: Vec<u8>,
    manifest: Value,
    assets: Vec<Asset>,
    /// (改写后的 audio.json, 原始配置字节)
    audio: Option<(Vec<u8>, Vec<u8>)>,
}

/// 受控根：仓库根、场景目录、调用者工作目录（项目根；`/` 与 `$HOME` 除外，太宽）、`--asset-root`。
fn allowed_roots(env: &Env, p: &Prepared, extra: &[PathBuf]) -> Result<Vec<PathBuf>, Failure> {
    let mut roots = vec![env.root.clone(), p.base_dir.clone()];
    let home = std::env::var_os("HOME").and_then(|h| PathBuf::from(h).canonicalize().ok());
    if let Ok(cwd) = std::env::current_dir().and_then(|c| c.canonicalize()) {
        if cwd.parent().is_some() && Some(&cwd) != home.as_ref() {
            roots.push(cwd);
        }
    }
    for r in extra {
        roots.push(
            r.canonicalize()
                .map_err(|e| Failure::usage(format!("--asset-root {}: {e}", r.display())))?,
        );
    }
    Ok(roots)
}

/// 生成包内容（不写盘）。
fn assemble(src: &Source, env: &Env, opts: &PackOptions) -> Result<Bundle, Failure> {
    let p = src.p;
    let roots = allowed_roots(env, p, &opts.roots)?;
    let origin_raw: Value = serde_json::from_slice(&src.origin.bytes).map_err(|e| {
        fail(
            "portable_origin_mismatch",
            format!("原始场景不是 JSON: {e}"),
        )
    })?;
    let (sites, skipped) = scan_refs(&p.raw);
    let mut errs = Errs::default();
    let mut used = vec![false; src.loaded.deps.len()];
    let mut assets: Vec<Asset> = Vec::new();
    let mut refs = Vec::new();
    for site in &sites {
        let at = site.pointer.as_str();
        let Some(original) = origin_raw.pointer(at).and_then(Value::as_str) else {
            errs.push(
                "portable_origin_mismatch",
                at,
                "原始场景在此位置没有对应的引用字符串",
            );
            continue;
        };
        if site.value.is_empty() || Path::new(&site.value).is_absolute() {
            errs.push(
                "portable_bad_reference",
                at,
                format!("引用必须是相对路径，得到 {:?}", site.value),
            );
            continue;
        }
        let abs = match p.base_dir.join(&site.value).canonicalize() {
            Ok(a) => a,
            Err(e) => {
                errs.push(
                    "portable_missing_dependency",
                    at,
                    format!("找不到 {:?}: {e}", site.value),
                );
                continue;
            }
        };
        let dep = src.loaded.deps.iter().enumerate().position(|(i, d)| {
            !used[i] && d.layer == site.layer && d.role == site.role && dep_abs(env, d) == abs
        });
        let Some(di) = dep else {
            errs.push(
                "portable_reference_unmapped",
                at,
                format!("分层加载没有为 {}.{} 记录对应依赖", site.layer, site.role),
            );
            continue;
        };
        used[di] = true;
        let Some(root) = roots.iter().find(|r| abs.starts_with(r)) else {
            errs.push(
                "portable_outside_root",
                at,
                format!(
                    "{:?} 解析到受控目录（仓库根、场景目录、--asset-root）之外，拒绝打包",
                    site.value
                ),
            );
            continue;
        };
        let inner = abs.strip_prefix(root).unwrap_or(&abs);
        if inner
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        {
            errs.push(
                "portable_hidden_path",
                at,
                format!("{:?} 经过隐藏目录或是隐藏文件，拒绝打包", site.value),
            );
            continue;
        }
        if site.dir && (roots.contains(&abs) || p.base_dir.starts_with(&abs)) {
            errs.push(
                "portable_dir_too_broad",
                at,
                format!(
                    "{:?} 是受控根目录或场景所在目录的上级，不能作为资源包整体打包",
                    site.value
                ),
            );
            continue;
        }
        let dep = &src.loaded.deps[di];
        if let Some(expect) = &src.expect {
            let hit = expect.iter().any(|e| {
                e["layer"] == json!(dep.layer)
                    && e["role"] == json!(dep.role)
                    && e["sha256"] == json!(dep.sha256)
            });
            if !hit {
                let was = expect
                    .iter()
                    .find(|e| e["layer"] == json!(dep.layer) && e["role"] == json!(dep.role))
                    .and_then(|e| e["sha256"].as_str())
                    .unwrap_or("（report 未登记）");
                errs.digest(
                    "portable_dependency_drift",
                    at,
                    &format!("{:?} 与渲染时 report.dependencies 记录的不一致", site.value),
                    was,
                    &dep.sha256,
                );
                continue;
            }
        }
        let mut asset = match Asset::read(&abs, site.dir) {
            Ok(a) => a,
            Err((code, msg)) => {
                errs.push(code, at, msg);
                continue;
            }
        };
        if asset.sha256 != dep.sha256 {
            errs.digest(
                "portable_dependency_changed",
                at,
                &format!("{:?} 在加载后被改动", site.value),
                &dep.sha256,
                &asset.sha256,
            );
            continue;
        }
        let idx = match assets
            .iter()
            .position(|a| a.sha256 == asset.sha256 && a.dir == asset.dir)
        {
            Some(i) => i,
            None => {
                asset.name = asset_name(&abs, &asset.sha256);
                assets.push(asset);
                assets.len() - 1
            }
        };
        refs.push(json!({
            "pointer": site.pointer, "layer": site.layer, "role": site.role,
            "original": original, "ref": assets[idx].name, "sha256": dep.sha256,
        }));
    }
    for (i, d) in src.loaded.deps.iter().enumerate() {
        if !used[i] {
            errs.push(
                "portable_reference_unmapped",
                &d.layer,
                format!(
                    "依赖 {}（{}）不在已知的引用字段里，无法确定改写位置",
                    d.path, d.role
                ),
            );
        }
    }
    if let Some(expect) = &src.expect {
        if expect.len() != src.loaded.deps.len() {
            errs.push(
                "portable_dependency_drift",
                "dependencies",
                format!(
                    "report 登记 {} 个依赖，当前场景加载出 {} 个",
                    expect.len(),
                    src.loaded.deps.len()
                ),
            );
        }
    }
    let audio_refs = match src.audio {
        Some(a) => assemble_audio(a, src, &roots, &mut assets, &mut errs),
        None => Vec::new(),
    };
    let total: u64 = assets.iter().map(|a| a.bytes).sum();
    if total > MAX_BYTES {
        errs.push(
            "portable_too_large",
            "",
            format!("资源合计 {total} 字节，超过 {MAX_BYTES}"),
        );
    }
    errs.finish("只打包场景 x-layers 与音效配置 packs 明确引用、位于仓库根 / 场景（配置）目录 / --asset-root 之内的资源")?;

    let pairs: Vec<(String, String)> = refs
        .iter()
        .map(|r| {
            (
                r["pointer"].as_str().unwrap_or_default().to_string(),
                r["ref"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    let scene =
        rewrite(&src.origin.bytes, &pairs).map_err(|e| fail("portable_origin_mismatch", e))?;
    let audio_files = match src.audio {
        Some(a) => {
            let pairs: Vec<(String, String)> = audio_refs
                .iter()
                .map(|r| (s_of(&r["pointer"]), s_of(&r["ref"])))
                .collect();
            let cfg = rewrite(&a.bytes, &pairs).map_err(|e| fail("portable_audio_mismatch", e))?;
            Some((cfg, a.bytes.clone()))
        }
        None => None,
    };
    let mut replay = replay_render(src.report.as_ref());
    if let Some(a) = src.audio {
        replay.extend(["--audio".to_string(), AUDIO.to_string()]);
        if a.vanilla {
            replay.push("--audio-vanilla".into());
        }
    }
    let mut manifest = json!({
        "format": FORMAT,
        "id": p.scene.id,
        "title": p.title,
        "scene": SCENE,
        "sceneSha256": sha256_hex(&scene),
        "origin": {
            "scene": ORIGIN,
            "sceneSha256": sha256_hex(&src.origin.bytes),
            "inputsSha256": src.origin.inputs_sha256,
            "source": src.origin.source,
        },
        "assets": assets.iter().map(Asset::manifest).collect::<Vec<_>>(),
        "references": refs,
        "skipped": skipped.iter().map(|s| json!({
            "pointer": s.pointer, "layer": s.layer, "role": s.role, "ref": s.value,
            "reason": "enabled:false，未渲染，不打包",
        })).collect::<Vec<_>>(),
        "replay": {
            "validate": if src.audio.is_some() { json!(["validate", SCENE, "--audio", AUDIO]) } else { json!(["validate", SCENE]) },
            "render": replay,
        },
        "tool": format!("studio-cli {}", env!("CARGO_PKG_VERSION")),
    });
    if let (Some(a), Some((cfg, origin))) = (src.audio, &audio_files) {
        manifest["audio"] = json!({
            "config": AUDIO,
            "sha256": sha256_hex(cfg),
            "origin": { "config": AUDIO_ORIGIN, "sha256": sha256_hex(origin), "path": public_path(env, &a.path) },
            "inputsSha256": a.inputs_sha256,
            "references": audio_refs,
            "vanilla": if a.vanilla { "本机原版仅用于渲染时试听，不在包内；重放需 --audio-vanilla 与本机 assets" } else { "未使用" },
        });
    }
    Ok(Bundle {
        scene,
        manifest,
        assets,
        audio: audio_files,
    })
}

fn s_of(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// 音效配置的 `packs[i]`：与场景依赖同样的拒绝规则（绝对路径、越界、隐藏、过宽目录、摘要漂移）。
fn assemble_audio(
    a: &AudioSpec,
    src: &Source,
    roots: &[PathBuf],
    assets: &mut Vec<Asset>,
    errs: &mut Errs,
) -> Vec<Value> {
    let mut refs = Vec::new();
    let origin: Value = match serde_json::from_slice(&a.bytes) {
        Ok(v) => v,
        Err(e) => {
            errs.push(
                "portable_audio_mismatch",
                AUDIO,
                format!("音效配置不是 JSON: {e}"),
            );
            return refs;
        }
    };
    let mut roots = roots.to_vec();
    roots.push(a.base.clone());
    let expect = src
        .report
        .as_ref()
        .and_then(|r| r["audio"]["packs"].as_array().cloned());
    for pk in &a.packs {
        let at = format!("audio:{}", pk.pointer);
        if origin.pointer(&pk.pointer).and_then(Value::as_str) != Some(pk.value.as_str()) {
            errs.push(
                "portable_origin_mismatch",
                &at,
                "原始音效配置在此位置没有对应的引用字符串",
            );
            continue;
        }
        let Some(root) = roots.iter().find(|r| pk.abs.starts_with(r)) else {
            errs.push(
                "portable_outside_root",
                &at,
                format!("{:?} 解析到受控目录（仓库根、场景目录、音效配置目录、--asset-root）之外，拒绝打包", pk.value),
            );
            continue;
        };
        let inner = pk.abs.strip_prefix(root).unwrap_or(&pk.abs);
        if inner
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        {
            errs.push(
                "portable_hidden_path",
                &at,
                format!("{:?} 经过隐藏目录或是隐藏文件，拒绝打包", pk.value),
            );
            continue;
        }
        if pk.dir
            && (roots.contains(&pk.abs)
                || a.base.starts_with(&pk.abs)
                || src.p.base_dir.starts_with(&pk.abs))
        {
            errs.push(
                "portable_dir_too_broad",
                &at,
                format!(
                    "{:?} 是受控根目录或配置 / 场景所在目录的上级，不能作为音源包整体打包",
                    pk.value
                ),
            );
            continue;
        }
        if let Some(expect) = &expect {
            let was = expect
                .iter()
                .find(|e| e["pointer"] == json!(pk.pointer))
                .and_then(|e| e["sha256"].as_str());
            if was != Some(pk.sha256.as_str()) {
                errs.digest(
                    "portable_dependency_drift",
                    &at,
                    &format!("{:?} 与渲染时 report.audio.packs 记录的不一致", pk.value),
                    was.unwrap_or("（report 未登记）"),
                    &pk.sha256,
                );
                continue;
            }
        }
        let mut asset = match Asset::read(&pk.abs, pk.dir) {
            Ok(x) => x,
            Err((code, msg)) => {
                errs.push(code, &at, msg);
                continue;
            }
        };
        if asset.sha256 != pk.sha256 {
            errs.digest(
                "portable_dependency_changed",
                &at,
                &format!("{:?} 在加载后被改动", pk.value),
                &pk.sha256,
                &asset.sha256,
            );
            continue;
        }
        let idx = match assets
            .iter()
            .position(|x| x.sha256 == asset.sha256 && x.dir == asset.dir)
        {
            Some(i) => i,
            None => {
                asset.name = asset_name(&pk.abs, &asset.sha256);
                assets.push(asset);
                assets.len() - 1
            }
        };
        refs.push(json!({
            "pointer": pk.pointer, "original": pk.value, "ref": assets[idx].name, "sha256": pk.sha256,
        }));
    }
    if let Some(expect) = &expect {
        if expect.len() != a.packs.len() {
            errs.push(
                "portable_dependency_drift",
                "audio",
                format!(
                    "report.audio 登记 {} 个音源包，当前配置有 {} 个",
                    expect.len(),
                    a.packs.len()
                ),
            );
        }
    }
    refs
}

fn write_tree(dir: &Path, b: &Bundle, origin: &[u8]) -> Result<(), Failure> {
    let (manifest, assets) = (&b.manifest, &b.assets);
    let io = |what: &str, e: std::io::Error| Failure::io("portable", what, e);
    std::fs::create_dir_all(dir).map_err(|e| io(&format!("创建 {}", dir.display()), e))?;
    std::fs::write(dir.join(SCENE), &b.scene).map_err(|e| io("写包内 scene.json", e))?;
    std::fs::write(dir.join(ORIGIN), origin).map_err(|e| io("写 origin.scene.json", e))?;
    if let Some((cfg, org)) = &b.audio {
        std::fs::write(dir.join(AUDIO), cfg).map_err(|e| io("写包内 audio.json", e))?;
        std::fs::write(dir.join(AUDIO_ORIGIN), org).map_err(|e| io("写 origin.audio.json", e))?;
    }
    for a in assets {
        for (rel, _, data) in &a.files {
            let path = if rel.is_empty() {
                dir.join(&a.name)
            } else {
                dir.join(&a.name).join(rel)
            };
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io(&format!("创建 {}", parent.display()), e))?;
            }
            std::fs::write(&path, data).map_err(|e| io(&format!("写 {}", path.display()), e))?;
        }
    }
    write_json(&dir.join(MANIFEST), manifest)
}

/// 打包并原子换入 `out`。写完先在临时目录里完整校验并重新加载，确认每个依赖摘要与原始一致。
fn pack(src: &Source, env: &Env, out: &Path, opts: &PackOptions) -> Result<Value, Failure> {
    let bundle = assemble(src, env, opts)?;
    let (manifest, assets) = (&bundle.manifest, &bundle.assets);
    let out = absolute(out);
    let mut errs = Errs::default();
    // 输出不能落进任何依赖（会把包拷进自身），依赖与源场景（音效配置）目录也不能落进输出（换入时会被删）。
    for (s, is_dep) in assets
        .iter()
        .map(|a| (&a.src, true))
        .chain([(&src.p.base_dir, false)])
        .chain(src.audio.map(|a| (&a.base, false)))
    {
        if (is_dep && out.starts_with(s)) || s.starts_with(&out) {
            errs.push(
                "portable_out_overlap",
                "--out",
                format!(
                    "输出目录与源 {} 互相包含（可能形成循环或覆盖源文件）",
                    env.display_path(s)
                ),
            );
        }
    }
    errs.finish("把 --out 指到源场景目录与依赖之外的新目录")?;
    if out.exists() {
        if !out.join(MANIFEST).is_file() {
            return Err(Failure::new(
                "portable",
                exit::USAGE,
                "portable_out_exists",
                format!("{} 已存在且不是便携包，拒绝覆盖", out.display()),
            ));
        }
        if !opts.replace {
            return Err(Failure::new(
                "portable",
                exit::USAGE,
                "portable_out_exists",
                format!("{} 已有便携包", out.display()),
            )
            .hint("加 --replace 覆盖"));
        }
    }
    let parent = out.parent().unwrap_or(Path::new("."));
    let name = out
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| DIR.into());
    let tmp = parent.join(format!(".{name}.portable-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let staged =
        write_tree(&tmp, &bundle, &src.origin.bytes).and_then(|_| self_check(&tmp, src, env));
    if let Err(f) = staged {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(f);
    }
    let old = parent.join(format!(".{name}.portable-old-{}", std::process::id()));
    if out.exists() {
        std::fs::rename(&out, &old).map_err(|e| Failure::io("portable", "移开旧便携包", e))?;
    }
    if let Err(e) = std::fs::rename(&tmp, &out) {
        let _ = std::fs::rename(&old, &out);
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(Failure::io("portable", "换入便携包", e));
    }
    let _ = std::fs::remove_dir_all(&old);
    let manifest_sha = std::fs::read(out.join(MANIFEST))
        .map(|b| sha256_hex(&b))
        .unwrap_or_default();
    Ok(json!({
        "ok": true,
        "id": manifest["id"],
        "dir": out,
        "entry": out.join(SCENE),
        "manifest": out.join(MANIFEST),
        "manifestSha256": manifest_sha,
        "sceneSha256": manifest["sceneSha256"],
        "originSceneSha256": manifest["origin"]["sceneSha256"],
        "assets": assets.len(),
        "references": manifest["references"].as_array().map_or(0, Vec::len),
        "bytes": assets.iter().map(|a| a.bytes).sum::<u64>(),
        "skipped": manifest["skipped"],
        "replay": manifest["replay"],
        "audio": manifest.get("audio").map(|a| json!({ "config": a["config"], "references": a["references"].as_array().map_or(0, Vec::len), "inputsSha256": a["inputsSha256"] })),
    }))
}

/// 刚写好的包：清单校验 + 重新 prepare / 分层加载，依赖摘要多重集合必须与来源一致。
fn self_check(dir: &Path, src: &Source, env: &Env) -> Result<(), Failure> {
    let v = verify(dir)?;
    let p = prepare(
        &InputSpec::new(v.scene.to_string_lossy(), Default::default()),
        env,
    )?;
    let loaded = layers::load(&p, env)?;
    let key = |d: &Dependency| format!("{}\0{}\0{}", d.layer, d.role, d.sha256);
    let mut a: Vec<String> = src.loaded.deps.iter().map(key).collect();
    let mut b: Vec<String> = loaded.deps.iter().map(key).collect();
    a.sort();
    b.sort();
    if a != b {
        return Err(fail(
            "portable_selfcheck_failed",
            "包内场景重新加载后的依赖摘要与原始依赖不一致",
        ));
    }
    match (src.audio, &v.audio) {
        (None, None) => {}
        (Some(want), Some(path)) => {
            let got = audio::load(path, want.vanilla)?;
            let key = |p: &PackRef| format!("{}\0{}", p.pointer, p.sha256);
            let (x, y): (Vec<String>, Vec<String>) = (
                want.packs.iter().map(key).collect(),
                got.packs.iter().map(key).collect(),
            );
            if x != y {
                return Err(fail(
                    "portable_selfcheck_failed",
                    "包内音效配置重新加载后的音源包摘要与原始不一致",
                ));
            }
        }
        _ => {
            return Err(fail(
                "portable_selfcheck_failed",
                "包内音效配置与来源不一致（有无音效不符）",
            ))
        }
    }
    Ok(())
}

/// 已校验的便携包。
pub struct Verified {
    pub dir: PathBuf,
    pub scene: PathBuf,
    pub manifest: Value,
    pub origin: Origin,
    /// 包内音效配置（清单有 `audio` 时）。
    pub audio: Option<PathBuf>,
}

impl Verified {
    fn info(&self, work: Option<&Path>) -> Value {
        let mut v = json!({
            "kind": "portable",
            "verified": true,
            "dir": self.dir,
            "entry": self.scene,
            "sceneSha256": self.manifest["sceneSha256"],
            "originSceneSha256": self.manifest["origin"]["sceneSha256"],
            "assets": self.manifest["assets"].as_array().map_or(0, Vec::len),
        });
        if let Some(w) = work {
            v["workDir"] = json!(w);
        }
        if let Some(a) = &self.audio {
            v["audio"] = json!(a);
        }
        v
    }
}

fn read_inside(root: &Path, rel: &str, field: &str, errs: &mut Errs) -> Option<Vec<u8>> {
    if !safe_rel(rel) {
        errs.push(
            "portable_bad_path",
            field,
            format!("包内路径 {rel:?} 不合法（须为相对、无 .. 与隐藏段）"),
        );
        return None;
    }
    let path = root.join(rel);
    match std::fs::symlink_metadata(&path) {
        Err(_) => {
            errs.push("portable_missing", field, format!("包内缺少 {rel}"));
            return None;
        }
        Ok(m) if m.file_type().is_symlink() => {
            errs.push("portable_symlink", field, format!("{rel} 是符号链接"));
            return None;
        }
        Ok(m) if !m.is_file() => {
            errs.push("portable_missing", field, format!("{rel} 不是文件"));
            return None;
        }
        Ok(_) => {}
    }
    match path.canonicalize() {
        Ok(c) if c.starts_with(root) => {}
        _ => {
            errs.push("portable_escape", field, format!("{rel} 解析到包外"));
            return None;
        }
    }
    match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) => {
            errs.push("portable_unreadable", field, format!("读取 {rel}: {e}"));
            None
        }
    }
}

/// 校验便携包：路径安全、每个文件摘要、无多余文件、场景可由原始场景按清单推导、无未登记引用。
/// 任何一项不符都失败（stage `portable`，退出码 1），不会回退到其他位置找依赖。
pub fn verify(dir: &Path) -> Result<Verified, Failure> {
    let root = dir.canonicalize().map_err(|e| {
        fail(
            "portable_missing",
            format!("便携包目录 {}: {e}", dir.display()),
        )
    })?;
    let mpath = root.join(MANIFEST);
    if !mpath.is_file() {
        return Err(fail(
            "portable_manifest_missing",
            format!("{} 下没有 {MANIFEST}", dir.display()),
        ));
    }
    let m = read_json(&mpath)?;
    if m["format"] != json!(FORMAT) {
        return Err(fail(
            "portable_bad_manifest",
            format!("format 应为 {FORMAT}，得到 {}", m["format"]),
        ));
    }
    let mut errs = Errs::default();
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let scene_rel = s(&m["scene"]);
    let origin_rel = s(&m["origin"]["scene"]);
    let mut listed: BTreeSet<String> =
        [MANIFEST.to_string(), scene_rel.clone(), origin_rel.clone()]
            .into_iter()
            .collect();
    let scene = read_inside(&root, &scene_rel, "scene", &mut errs);
    let origin = read_inside(&root, &origin_rel, "origin.scene", &mut errs);
    if let Some(b) = &scene {
        let actual = sha256_hex(b);
        if actual != s(&m["sceneSha256"]) {
            errs.digest(
                "portable_scene_tampered",
                &scene_rel,
                "包内场景",
                &s(&m["sceneSha256"]),
                &actual,
            );
        }
    }
    if let Some(b) = &origin {
        let actual = sha256_hex(b);
        if actual != s(&m["origin"]["sceneSha256"]) {
            errs.digest(
                "portable_origin_tampered",
                &origin_rel,
                "原始场景",
                &s(&m["origin"]["sceneSha256"]),
                &actual,
            );
        }
    }
    let mut asset_names = BTreeSet::new();
    for (i, a) in m["assets"].as_array().into_iter().flatten().enumerate() {
        let name = s(&a["path"]);
        let field = format!("assets[{i}]");
        if !name.starts_with(&format!("{ASSETS}/")) || !safe_rel(&name) {
            errs.push(
                "portable_bad_path",
                &field,
                format!("资源路径 {name:?} 必须位于 {ASSETS}/ 下"),
            );
            continue;
        }
        asset_names.insert(name.clone());
        let expect = s(&a["sha256"]);
        if a["kind"] == json!("dir") {
            let mut pairs = Vec::new();
            for f in a["files"].as_array().into_iter().flatten() {
                let rel = format!("{name}/{}", s(&f["path"]));
                listed.insert(rel.clone());
                let Some(b) = read_inside(&root, &rel, &field, &mut errs) else {
                    continue;
                };
                let actual = sha256_hex(&b);
                if actual != s(&f["sha256"]) {
                    errs.digest(
                        "portable_tampered",
                        &rel,
                        "资源文件",
                        &s(&f["sha256"]),
                        &actual,
                    );
                }
                pairs.push((s(&f["path"]), actual));
            }
            pairs.sort();
            if dir_digest(&pairs) != expect && errs.0.is_empty() {
                errs.digest(
                    "portable_tampered",
                    &name,
                    "资源包目录摘要",
                    &expect,
                    &dir_digest(&pairs),
                );
            }
        } else {
            listed.insert(name.clone());
            if let Some(b) = read_inside(&root, &name, &field, &mut errs) {
                let actual = sha256_hex(&b);
                if actual != expect {
                    errs.digest("portable_tampered", &name, "资源文件", &expect, &actual);
                }
            }
        }
    }
    let audio_path = verify_audio(&root, &m, &asset_names, &mut listed, &mut errs);
    let (mut all, mut links) = (Vec::new(), Vec::new());
    if let Err(e) = list_files(&root, &root, &mut all, &mut links) {
        errs.push("portable_unreadable", "", format!("遍历包目录: {e}"));
    }
    for l in links {
        errs.push("portable_symlink", &l, format!("包内不允许符号链接: {l}"));
    }
    for f in all.iter().filter(|f| !listed.contains(*f)) {
        errs.push(
            "portable_unexpected_file",
            f,
            format!("{f} 不在清单里（包被加入了未登记的文件）"),
        );
    }
    let scene_raw: Option<Value> = scene.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    let origin_raw: Option<Value> = origin.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    let mut pairs = Vec::new();
    let mut pointers = BTreeSet::new();
    for (i, r) in m["references"].as_array().into_iter().flatten().enumerate() {
        let (pointer, to, original) = (s(&r["pointer"]), s(&r["ref"]), s(&r["original"]));
        let field = format!("references[{i}]");
        if !asset_names.contains(&to) {
            errs.push(
                "portable_bad_reference",
                &field,
                format!("引用 {to:?} 不是清单里的资源"),
            );
        }
        if let Some(raw) = &scene_raw {
            if raw.pointer(&pointer) != Some(&json!(to)) {
                errs.push(
                    "portable_scene_mismatch",
                    &pointer,
                    format!("包内场景此处应为 {to:?}"),
                );
            }
        }
        if let Some(raw) = &origin_raw {
            if raw.pointer(&pointer) != Some(&json!(original)) {
                errs.push(
                    "portable_origin_mismatch",
                    &pointer,
                    format!("原始场景此处应为 {original:?}"),
                );
            }
        }
        pointers.insert(pointer.clone());
        pairs.push((pointer, to));
    }
    if let Some(raw) = &scene_raw {
        for site in scan_refs(raw).0 {
            if !pointers.contains(&site.pointer) {
                errs.push(
                    "portable_unlisted_reference",
                    &site.pointer,
                    format!("场景引用 {:?} 未在清单登记", site.value),
                );
            }
        }
    } else if scene.is_some() {
        errs.push(
            "portable_scene_tampered",
            &scene_rel,
            "包内场景不是合法 JSON",
        );
    }
    if errs.0.is_empty() {
        if let (Some(sb), Some(ob)) = (&scene, &origin) {
            match rewrite(ob, &pairs) {
                Ok(derived) if &derived == sb => {}
                _ => errs.push(
                    "portable_scene_mismatch",
                    &scene_rel,
                    "包内场景不等于“原始场景 + 清单引用改写”的结果（除登记引用外还有改动）",
                ),
            }
        }
    }
    errs.finish("便携包已损坏或被改动；从原作品重新生成：./tickstage portable <作品目录或源场景> --out <新目录>")?;
    Ok(Verified {
        audio: audio_path,
        scene: root.join(&scene_rel),
        origin: Origin {
            bytes: origin.unwrap_or_default(),
            source: m["origin"]["source"].clone(),
            inputs_sha256: m["origin"]["inputsSha256"].as_str().map(str::to_string),
        },
        manifest: m,
        dir: root,
    })
}

/// 清单的 `audio` 块：两份配置的摘要、引用指向清单资源、`audio.json` = 原始配置 + 登记改写、没有未登记的 packs。
fn verify_audio(
    root: &Path,
    m: &Value,
    asset_names: &BTreeSet<String>,
    listed: &mut BTreeSet<String>,
    errs: &mut Errs,
) -> Option<PathBuf> {
    let a = m.get("audio").filter(|a| !a.is_null())?;
    let (cfg_rel, org_rel) = (s_of(&a["config"]), s_of(&a["origin"]["config"]));
    listed.insert(cfg_rel.clone());
    listed.insert(org_rel.clone());
    let cfg = read_inside(root, &cfg_rel, "audio.config", errs);
    let org = read_inside(root, &org_rel, "audio.origin", errs);
    for (b, rel, want, what) in [
        (&cfg, &cfg_rel, s_of(&a["sha256"]), "包内音效配置"),
        (&org, &org_rel, s_of(&a["origin"]["sha256"]), "原始音效配置"),
    ] {
        if let Some(b) = b {
            let actual = sha256_hex(b);
            if actual != want {
                errs.digest("portable_audio_tampered", rel, what, &want, &actual);
            }
        }
    }
    let cfg_raw: Option<Value> = cfg.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    let org_raw: Option<Value> = org.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    let mut pairs = Vec::new();
    let mut pointers = BTreeSet::new();
    for (i, r) in a["references"].as_array().into_iter().flatten().enumerate() {
        let (pointer, to, original) = (s_of(&r["pointer"]), s_of(&r["ref"]), s_of(&r["original"]));
        let field = format!("audio.references[{i}]");
        if !asset_names.contains(&to) {
            errs.push(
                "portable_bad_reference",
                &field,
                format!("引用 {to:?} 不是清单里的资源"),
            );
        }
        if cfg_raw
            .as_ref()
            .is_some_and(|c| c.pointer(&pointer) != Some(&json!(to)))
        {
            errs.push(
                "portable_audio_mismatch",
                &pointer,
                format!("包内音效配置此处应为 {to:?}"),
            );
        }
        if org_raw
            .as_ref()
            .is_some_and(|c| c.pointer(&pointer) != Some(&json!(original)))
        {
            errs.push(
                "portable_origin_mismatch",
                &pointer,
                format!("原始音效配置此处应为 {original:?}"),
            );
        }
        pointers.insert(pointer.clone());
        pairs.push((pointer, to));
    }
    match &cfg_raw {
        Some(c) => {
            for i in 0..c["packs"].as_array().map_or(0, Vec::len) {
                let ptr = format!("/packs/{i}");
                if !pointers.contains(&ptr) {
                    errs.push(
                        "portable_unlisted_reference",
                        &format!("audio:{ptr}"),
                        "音效配置的音源包未在清单登记",
                    );
                }
            }
        }
        None if cfg.is_some() => errs.push(
            "portable_audio_tampered",
            &cfg_rel,
            "包内音效配置不是合法 JSON",
        ),
        None => {}
    }
    if let (Some(cb), Some(ob)) = (&cfg, &org) {
        match rewrite(ob, &pairs) {
            Ok(d) if &d == cb => {}
            _ => errs.push(
                "portable_audio_mismatch",
                &cfg_rel,
                "包内音效配置不等于“原始配置 + 清单引用改写”的结果",
            ),
        }
    }
    Some(root.join(cfg_rel))
}

fn missing_portable(dir: &Path) -> Failure {
    fail(
        "portable_missing",
        format!(
            "作品目录 {} 的场景依赖外部资源，但没有可用的便携包 {DIR}/{MANIFEST}，不会回退到原始路径",
            dir.display()
        ),
    )
    .hint("旧作品：./tickstage portable <作品目录> --out <新目录>（按 report.source 定位依赖并核对摘要，可用 --base 指定原场景目录）；或重新 render")
}

/// 作品目录的场景是否依赖外部文件（report 登记了依赖，或场景里有引用字段）。
fn work_has_deps(dir: &Path, report: &Value) -> bool {
    if report["dependencies"]
        .as_array()
        .is_some_and(|d| !d.is_empty())
        || report.get("portable").is_some()
        || report.get("audio").is_some()
    {
        return true;
    }
    std::fs::read(dir.join(SCENE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|raw| !scan_refs(&raw).0.is_empty())
}

/// 输入重定向：作品目录优先用其中的便携包，便携包先校验再用；带依赖却没有包时报错而非回退。
/// 普通场景文件、脚本、作品 id 原样返回。
pub fn resolve(spec: InputSpec) -> Result<Resolved, Failure> {
    let path = spec_path(&spec);
    if path_like(&spec) && path.is_dir() {
        if !spec.build.is_empty() {
            return Err(Failure::usage(
                "作品目录 / 便携包已固定场景，不能再带构建选项",
            ));
        }
        let into = |v: &Verified, work: Option<&Path>| Resolved {
            spec: InputSpec::new(v.scene.to_string_lossy(), Default::default()),
            info: Some(v.info(work)),
            origin: Some(v.origin.clone()),
            audio: v.audio.clone(),
        };
        if path.join(MANIFEST).is_file() {
            let v = verify(&path)?;
            return Ok(into(&v, None));
        }
        if path.join(REPORT).is_file() {
            if path.join(DIR).join(MANIFEST).is_file() {
                let v = verify(&path.join(DIR))?;
                return Ok(into(&v, Some(&path)));
            }
            let report = read_json(&path.join(REPORT)).unwrap_or(Value::Null);
            if work_has_deps(&path, &report) {
                return Err(missing_portable(&path));
            }
            let scene = path.join(SCENE);
            return Ok(Resolved {
                info: Some(
                    json!({ "kind": "work", "selfContained": true, "workDir": path, "entry": scene }),
                ),
                spec: InputSpec::new(scene.to_string_lossy(), Default::default()),
                origin: None,
                audio: None,
            });
        }
        return Err(Failure::new(
            "input",
            exit::USAGE,
            "not_a_work_dir",
            format!(
                "{} 既不是作品目录（缺 report.json）也不是便携包（缺 {MANIFEST}）",
                path.display()
            ),
        ));
    }
    let is_scene_file = path.is_file() && path.file_name().is_some_and(|n| n == SCENE);
    if is_scene_file {
        let parent = path.parent().unwrap_or(Path::new("."));
        if parent.join(MANIFEST).is_file() {
            let v = verify(parent)?;
            return Ok(Resolved {
                info: Some(v.info(None)),
                origin: Some(v.origin.clone()),
                audio: v.audio.clone(),
                spec,
            });
        }
        // 作品目录里的原始 scene.json（字节与 report.sceneSha256 一致，确认是同一作品）：
        // 有便携包就改用包；有依赖却没有包时报错，不按作品目录去解析 ../ 引用。
        if spec.expect_sha256.is_none() && spec.build.is_empty() && parent.join(REPORT).is_file() {
            let report = read_json(&parent.join(REPORT)).unwrap_or(Value::Null);
            let sha = std::fs::read(&path)
                .map(|b| sha256_hex(&b))
                .unwrap_or_default();
            let same = report["sceneSha256"] == json!(sha);
            if same && !parent.join(DIR).join(MANIFEST).is_file() && work_has_deps(parent, &report)
            {
                return Err(missing_portable(parent));
            }
            if same && parent.join(DIR).join(MANIFEST).is_file() {
                let v = verify(&parent.join(DIR))?;
                let mut info = v.info(Some(parent));
                info["requested"] = json!(path);
                return Ok(Resolved {
                    spec: InputSpec::new(v.scene.to_string_lossy(), Default::default()),
                    info: Some(info),
                    origin: Some(v.origin.clone()),
                    audio: v.audio.clone(),
                });
            }
        }
    }
    Ok(Resolved {
        spec,
        info: None,
        origin: None,
        audio: None,
    })
}

/// 原子改写 report.json（viewer 会扫描它），格式与 work 写出的一致。
fn write_report(path: &Path, v: &Value) -> Result<(), Failure> {
    let mut s = serde_json::to_string_pretty(v).map_err(|e| Failure::io("io", "序列化 JSON", e))?;
    s.push('\n');
    write_atomic(path, s.as_bytes())
}

/// render / batch 成功后：为有依赖的作品在 `<作品>/portable/` 生成便携包，并在 report.json 补 `portable` 字段。
/// 依赖摘要必须与刚写好的 report.dependencies 一致。无依赖的场景返回 `None`（作品目录本身已自包含，不改 report）。
pub fn attach(
    work_dir: &Path,
    p: &Prepared,
    origin: Option<&Origin>,
    env: &Env,
    roots: &[PathBuf],
    sound: Option<&AudioSpec>,
) -> Result<Option<Value>, Failure> {
    if p.raw.get(layers::KEY).is_none() && sound.is_none() {
        return Ok(None);
    }
    let loaded = layers::load(p, env)?;
    if loaded.deps.is_empty() && scan_refs(&p.raw).0.is_empty() && sound.is_none() {
        return Ok(None);
    }
    let report_path = work_dir.join(REPORT);
    let mut report = read_json(&report_path)?;
    let result = (|| {
        if report["sceneSha256"] != json!(p.sha256) {
            return Err(fail(
                "portable_scene_tampered",
                "作品目录的 report.sceneSha256 与本次渲染的场景不一致",
            ));
        }
        if report["audio"]["inputsSha256"] != json!(sound.map(|a| &a.inputs_sha256)) {
            return Err(fail(
                "portable_dependency_drift",
                "作品目录的 report.audio.inputsSha256 与本次音效配置不一致",
            ));
        }
        let src = Source {
            p,
            loaded: &loaded,
            origin: origin.cloned().unwrap_or_else(|| Origin {
                bytes: p.bytes.clone(),
                source: public_source(&p.source),
                inputs_sha256: Some(loaded.inputs_sha256.clone()),
            }),
            expect: Some(
                report["dependencies"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
            ),
            report: Some(report.clone()),
            audio: sound,
        };
        pack(
            &src,
            env,
            &work_dir.join(DIR),
            &PackOptions {
                roots: roots.to_vec(),
                replace: true,
                ..Default::default()
            },
        )
    })();
    match result {
        Ok(v) => {
            report["portable"] = json!({
                "status": "ok",
                "dir": DIR,
                "entry": format!("{DIR}/{SCENE}"),
                "manifest": format!("{DIR}/{MANIFEST}"),
                "manifestSha256": v["manifestSha256"],
                "sceneSha256": v["sceneSha256"],
                "originSceneSha256": v["originSceneSha256"],
                "assets": v["assets"],
                "references": v["references"],
                "bytes": v["bytes"],
            });
            if !v["audio"].is_null() {
                report["portable"]["audio"] = v["audio"].clone();
            }
            write_report(&report_path, &report)?;
            Ok(Some(v))
        }
        Err(f) => {
            report["portable"] = json!({ "status": "failed", "errors": f.errors });
            let _ = write_report(&report_path, &report);
            Err(f)
        }
    }
}

/// `./studio portable <输入> --out DIR`：源场景 / 脚本 / 作品 id / 作品目录 / 便携包 → 独立便携包。
/// 旧作品目录（没有 portable/）按 report.source（或 `--base`）定位原场景目录，每个依赖须与 report 登记的摘要一致。
pub fn command(
    spec: InputSpec,
    base: Option<PathBuf>,
    env: &Env,
    out: &Path,
    opts: &PackOptions,
) -> Result<Value, Failure> {
    let path = spec_path(&spec);
    let old_work = path_like(&spec)
        && path.is_dir()
        && !path.join(MANIFEST).is_file()
        && path.join(REPORT).is_file()
        && !path.join(DIR).join(MANIFEST).is_file();
    if old_work {
        return from_old_work(&path, base, env, out, opts);
    }
    if base.is_some() {
        return Err(Failure::usage("--base 只用于没有便携包的旧作品目录"));
    }
    let r = resolve(spec)?;
    let p = prepare(&r.spec, env)?;
    let loaded = layers::load(&p, env)?;
    let sound = match (&opts.audio, &r.audio) {
        _ if opts.no_audio => None,
        (Some(a), Some(b)) if a.canonicalize().ok() != b.canonicalize().ok() => {
            return Err(audio_conflict(a, b));
        }
        (Some(a), _) | (None, Some(a)) => Some(audio::load(a, false)?),
        (None, None) => None,
    };
    let src = Source {
        p: &p,
        loaded: &loaded,
        origin: r.origin.unwrap_or_else(|| Origin {
            bytes: p.bytes.clone(),
            source: public_source(&p.source),
            inputs_sha256: loaded.present.then(|| loaded.inputs_sha256.clone()),
        }),
        expect: None,
        report: None,
        audio: sound.as_ref(),
    };
    let mut v = pack(&src, env, out, opts)?;
    if let Some(i) = r.info {
        v["input"] = i;
    }
    Ok(v)
}

/// 输入（便携包）已带音效配置，又显式给了另一个 `--audio`。
pub fn audio_conflict(given: &Path, bundled: &Path) -> Failure {
    Failure::new(
        "audio",
        exit::USAGE,
        "audio_config_conflict",
        format!(
            "输入便携包已带音效配置 {}，又给了 --audio {}",
            bundled.display(),
            given.display()
        ),
    )
    .hint("去掉 --audio 使用包内配置，或加 --no-audio 后从源场景重新渲染")
}

fn from_old_work(
    dir: &Path,
    base: Option<PathBuf>,
    env: &Env,
    out: &Path,
    opts: &PackOptions,
) -> Result<Value, Failure> {
    let report = read_json(&dir.join(REPORT))?;
    let scene_path = dir.join(SCENE);
    let bytes = std::fs::read(&scene_path)
        .map_err(|e| Failure::io("portable", &format!("读取 {}", scene_path.display()), e))?;
    let actual = sha256_hex(&bytes);
    let recorded = report["sceneSha256"].as_str().unwrap_or_default();
    if actual != recorded {
        let mut e = Errs::default();
        e.digest(
            "portable_scene_tampered",
            SCENE,
            "作品目录 scene.json 与 report.sceneSha256 不一致",
            recorded,
            &actual,
        );
        e.finish("作品目录被改动，无法确认原始版本")?;
    }
    let base = match base {
        Some(b) => b,
        None => {
            let source = &report["source"];
            let r = source["ref"].as_str().unwrap_or_default();
            match source["kind"].as_str() {
                Some("effect") => env.root.join("examples/effects"),
                Some("scene" | "script") if !r.is_empty() => {
                    let p = Path::new(r);
                    let p = if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        env.root.join(p)
                    };
                    p.parent().map(Path::to_path_buf).unwrap_or_default()
                }
                _ => PathBuf::new(),
            }
        }
    };
    let base = base.canonicalize().map_err(|_| {
        fail(
            "portable_source_unresolved",
            format!("无法按 report.source 定位原场景目录（{}）", base.display()),
        )
        .hint("用 --base <原场景所在目录> 指定依赖的解析基准")
    })?;
    let mut p = prepare(
        &InputSpec::new(scene_path.to_string_lossy(), Default::default()),
        env,
    )?;
    p.base_dir = base;
    let loaded = layers::load(&p, env)
        .map_err(|f| f.hint("旧作品的依赖按原场景目录解析；位置变了用 --base 指定"))?;
    let expect = match report["dependencies"].as_array() {
        Some(d) => d.clone(),
        None if loaded.deps.is_empty() => Vec::new(),
        None => {
            return Err(fail(
                "portable_unbound",
                "report.json 没有 dependencies，无法把依赖绑定到渲染时的摘要",
            ))
        }
    };
    let sound = match report
        .get("audio")
        .filter(|a| !a.is_null() && !opts.no_audio)
    {
        None => None,
        Some(a) => {
            let cfg = dir.join(audio::CONFIG);
            let cfg_bytes = std::fs::read(&cfg).map_err(|e| {
                fail(
                    "portable_audio_missing",
                    format!("作品有音效但缺 {}: {e}", cfg.display()),
                )
            })?;
            if a["config"]["sha256"] != json!(sha256_hex(&cfg_bytes)) {
                return Err(fail(
                    "portable_audio_tampered",
                    "作品目录的 audio.json 与 report.audio.config.sha256 不一致",
                ));
            }
            let recorded = Path::new(a["config"]["path"].as_str().unwrap_or_default());
            let recorded = if recorded.is_absolute() {
                recorded.to_path_buf()
            } else {
                env.root.join(recorded)
            };
            let abase = recorded
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default()
                .canonicalize()
                .map_err(|_| {
                    fail(
                        "portable_source_unresolved",
                        format!(
                            "无法按 report.audio.config.path 定位音效配置目录（{}）",
                            recorded.display()
                        ),
                    )
                })?;
            let spec = audio::from_bytes(cfg_bytes, recorded, abase, a["vanilla"] == json!(true))?;
            if a["inputsSha256"] != json!(spec.inputs_sha256) {
                return Err(fail(
                    "portable_dependency_drift",
                    "音源包与渲染时 report.audio 记录的摘要不一致",
                ));
            }
            Some(spec)
        }
    };
    let src = Source {
        p: &p,
        loaded: &loaded,
        origin: Origin {
            bytes,
            source: public_source(&report["source"]),
            inputs_sha256: report["inputsSha256"].as_str().map(str::to_string),
        },
        expect: Some(expect),
        report: Some(report.clone()),
        audio: sound.as_ref(),
    };
    let mut v = pack(&src, env, out, opts)?;
    v["input"] = json!({ "kind": "work", "workDir": dir, "base": p.base_dir });
    Ok(v)
}

/// 便于测试与外部工具：清单里的全部文件（相对包目录）。
pub fn manifest_files(manifest: &Value) -> Vec<String> {
    let mut out = vec![MANIFEST.to_string()];
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    out.push(s(&manifest["scene"]));
    out.push(s(&manifest["origin"]["scene"]));
    if manifest.get("audio").is_some_and(|a| !a.is_null()) {
        out.push(s(&manifest["audio"]["config"]));
        out.push(s(&manifest["audio"]["origin"]["config"]));
    }
    for a in manifest["assets"].as_array().into_iter().flatten() {
        if a["kind"] == json!("dir") {
            for f in a["files"].as_array().into_iter().flatten() {
                out.push(format!("{}/{}", s(&a["path"]), s(&f["path"])));
            }
        } else {
            out.push(s(&a["path"]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_paths() {
        assert!(safe_rel("assets/abc-x.json"));
        assert!(!safe_rel("../x"));
        assert!(!safe_rel("/abs"));
        assert!(!safe_rel("assets/.hidden"));
        assert!(!safe_rel("a//b"));
        assert!(!safe_rel("a\\b"));
        assert!(!safe_rel("C:x"));
    }

    #[test]
    fn asset_names_are_stable_under_repack() {
        let sha = "0123456789abcdef".repeat(4);
        let a = asset_name(Path::new("/x/prism ward.bbmodel"), &sha);
        assert_eq!(a, "assets/0123456789ab-prism_ward.bbmodel");
        let again = asset_name(Path::new(&a), &sha);
        assert_eq!(a, again);
    }

    #[test]
    fn scan_and_rewrite() {
        let raw = json!({ "x-layers": [
            { "kind": "model", "model": "../m.bbmodel", "director": { "kind": "prism-ward", "events": "e.json" } },
            { "kind": "item-fx", "id": "fx", "pack": "p", "timeline": "t.json", "enabled": false },
            { "kind": "unknown", "scene": "zzz" },
        ]});
        let (a, s) = scan_refs(&raw);
        assert_eq!(
            a.iter().map(|x| x.pointer.as_str()).collect::<Vec<_>>(),
            ["/x-layers/0/model", "/x-layers/0/director/events"]
        );
        assert_eq!(a[0].layer, "model-0");
        assert_eq!(s.len(), 2);
        let bytes = serde_json::to_vec(&raw).unwrap();
        let out = rewrite(&bytes, &[("/x-layers/0/model".into(), "assets/a".into())]).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["x-layers"][0]["model"], "assets/a");
        assert_eq!(rewrite(&bytes, &[]).unwrap(), bytes);
    }
}
