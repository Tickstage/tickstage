//! 通用场景分层：场景 JSON 顶层的 `x-layers` 数组，每项是一条挂在同一 core 时间轴上的渲染轨道。
//!
//! 规范见 `docs/scene-layers.md`。流程分两段：
//! 1. [`load`]（纯 CPU，`validate` 与 `render` 共用）：解析每项配置（未知字段即报错）、按场景文件目录解析
//!    资源引用、读取并哈希依赖文件、构造层实例、给出静态警告；
//! 2. 层实例实现 [`FrameLayer`]，由 [`crate::adapter::SceneFrames`] 逐帧驱动，GPU 资源在作品结束时释放。
//!
//! 新轨道只需：在 [`KINDS`] 登记 kind、写一个 `fn build(&Common, &Map, &mut Ctx) -> Result<Box<dyn FrameLayer>, ()>`、
//! 在 [`build_layer`] 里分派。公共字段（时间映射、摆放、确认清单）由 [`Common`] 统一处理。

mod choreo;
mod item_fx;
mod model;
mod spatial;
mod vanilla;
#[allow(dead_code)]
#[path = "../../../../delivery/packer/src/vparticles.rs"]
mod vparticles;

// studio-render 官方接线参考（docs/render-fx.md §4），原样编译进 CLI，不复制维护。
// 其中只供样例 / 演示用的辅助函数（ground_geometry、base_camera 等）在 CLI 中不调用。
#[allow(dead_code)]
#[path = "../../../render/examples/fx_wiring/item.rs"]
mod fx_item;
#[allow(dead_code)]
#[path = "../../../render/examples/fx_wiring/spatial.rs"]
mod fx_spatial;

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use studio_core::Scene;
use studio_render::{Mat4, MeshData, MeshId, Renderer, TextureId};

use crate::adapter::FrameLayer;
use crate::diag::{exit, Failure, Notice};
use crate::imaging::sha256_hex;
use crate::input::{Env, Prepared};

/// 场景中的分层字段。
pub const KEY: &str = "x-layers";
/// 已接通的轨道类型。
pub const KINDS: &[&str] = &["item-fx", "model", "choreography", "spatial-fx", "vanilla-particles"];

const COMMON_FIELDS: &[&str] = &[
    "kind",
    "id",
    "enabled",
    "startTick",
    "endTick",
    "timeScale",
    "loopTicks",
    "offset",
    "yawDeg",
    "scale",
    "acknowledge",
    "note",
];

/// 每条轨道共有的字段：时间映射、摆放、对“不渲染特性”的显式确认。
#[derive(Clone, Debug)]
pub struct Common {
    pub index: usize,
    pub id: String,
    pub kind: String,
    /// 本项在场景里的路径，如 `x-layers[2]`。
    pub path: String,
    /// 场景 tick → 层内 tick：`(t − startTick) × timeScale`，再按 `loopTicks` 取模。
    pub start_tick: f64,
    pub end_tick: Option<f64>,
    pub time_scale: f64,
    pub loop_ticks: Option<f64>,
    pub offset: [f64; 3],
    pub yaw_deg: f64,
    pub scale: f64,
    /// 作者明确接受“不渲染”的特性名（如 `events`、`cues`）。被确认的项写入 report 的 `acknowledged`，不进 warnings。
    pub acknowledge: Vec<String>,
}

impl Common {
    /// 场景 tick 对应的层内 tick；层未开始或已结束时为 `None`。
    pub fn local_tick(&self, scene_tick: f64) -> Option<f64> {
        if scene_tick < self.start_tick || self.end_tick.is_some_and(|e| scene_tick >= e) {
            return None;
        }
        let t = (scene_tick - self.start_tick) * self.time_scale;
        Some(match self.loop_ticks {
            Some(l) => t.rem_euclid(l),
            None => t,
        })
    }

    /// 层空间 → 世界：`T(offset) · Ry(yawDeg) · S(scale)`。
    pub fn matrix(&self) -> Mat4 {
        Mat4::translation(self.offset.map(|v| v as f32))
            * Mat4::rotation_y(self.yaw_deg as f32)
            * Mat4::scale([self.scale as f32; 3])
    }

    /// 世界点 → 层空间（[`Common::matrix`] 的逆）。
    pub fn to_layer(&self, p: [f64; 3]) -> [f64; 3] {
        let d = [
            p[0] - self.offset[0],
            p[1] - self.offset[1],
            p[2] - self.offset[2],
        ];
        let (s, c) = self.yaw_deg.to_radians().sin_cos();
        // Ry(θ)⁻¹ = Ry(−θ)
        let x = c * d[0] - s * d[2];
        let z = s * d[0] + c * d[2];
        [x / self.scale, d[1] / self.scale, z / self.scale]
    }

    pub fn acknowledged(&self, feature: &str) -> bool {
        self.acknowledge.iter().any(|a| a == feature)
    }

    fn summary(&self) -> Value {
        let mut v = json!({
            "index": self.index, "id": self.id, "kind": self.kind,
            "startTick": self.start_tick, "timeScale": self.time_scale,
            "offset": self.offset, "yawDeg": self.yaw_deg, "scale": self.scale,
        });
        if let Some(e) = self.end_tick {
            v["endTick"] = json!(e);
        }
        if let Some(l) = self.loop_ticks {
            v["loopTicks"] = json!(l);
        }
        v
    }
}

/// 一个依赖资源（文件或目录）的可追溯记录。
#[derive(Clone, Debug, PartialEq)]
pub struct Dependency {
    pub layer: String,
    pub role: String,
    /// 仓库内为相对仓库根的路径，否则为绝对路径。
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    /// 目录依赖（资源包）包含的文件数；文件依赖为 `None`。
    pub files: Option<u64>,
}

impl Dependency {
    pub fn to_value(&self) -> Value {
        let mut v = json!({
            "layer": self.layer, "role": self.role, "path": self.path,
            "sha256": self.sha256, "bytes": self.bytes,
        });
        if let Some(n) = self.files {
            v["files"] = json!(n);
        }
        v
    }
}

/// 加载期上下文：错误、警告、依赖都收集在这里，最后一次性返回。
pub struct Ctx<'a> {
    pub scene: &'a Scene,
    base: &'a Path,
    env: &'a Env,
    errors: Vec<Value>,
    pub notices: Vec<Notice>,
    pub deps: Vec<Dependency>,
}

impl<'a> Ctx<'a> {
    pub fn error(&mut self, code: &str, path: &str, message: impl Into<String>) {
        self.errors
            .push(json!({ "code": code, "path": path, "message": message.into() }));
    }

    pub fn warn(&mut self, code: &str, path: &str, message: impl Into<String>) {
        self.notices.push(Notice::new(code, path, message.into()));
    }

    fn resolve(&mut self, c: &Common, field: &str, rel: &str) -> Option<PathBuf> {
        let at = format!("{}.{field}", c.path);
        if rel.is_empty() || Path::new(rel).is_absolute() {
            self.error(
                "layer_path",
                &at,
                format!("资源路径必须是相对场景文件目录的相对路径，得到 {rel:?}"),
            );
            return None;
        }
        let p = self.base.join(rel);
        match p.canonicalize() {
            Ok(p) => Some(p),
            Err(e) => {
                self.error(
                    "layer_resource_missing",
                    &at,
                    format!(
                        "找不到 {}（相对 {}）: {e}",
                        rel,
                        self.env.display_path(self.base)
                    ),
                );
                None
            }
        }
    }

    /// 读取一个依赖文件并记录哈希。
    pub fn file(&mut self, c: &Common, field: &str, rel: &str) -> Option<(PathBuf, Vec<u8>)> {
        let p = self.resolve(c, field, rel)?;
        match std::fs::read(&p) {
            Ok(bytes) => {
                self.deps.push(Dependency {
                    layer: c.id.clone(),
                    role: field.to_string(),
                    path: self.env.display_path(&p),
                    sha256: sha256_hex(&bytes),
                    bytes: bytes.len() as u64,
                    files: None,
                });
                Some((p, bytes))
            }
            Err(e) => {
                self.error(
                    "layer_resource_unreadable",
                    &format!("{}.{field}", c.path),
                    format!("读取 {}: {e}", p.display()),
                );
                None
            }
        }
    }

    /// 一个依赖目录（资源包）：递归哈希全部非隐藏文件（按相对路径排序）。
    pub fn dir(&mut self, c: &Common, field: &str, rel: &str) -> Option<PathBuf> {
        let p = self.resolve(c, field, rel)?;
        let mut files = Vec::new();
        if let Err(e) = walk(&p, &p, &mut files) {
            self.error(
                "layer_resource_unreadable",
                &format!("{}.{field}", c.path),
                format!("遍历 {}: {e}", p.display()),
            );
            return None;
        }
        files.sort();
        let mut manifest = String::new();
        let mut bytes = 0u64;
        for rel in &files {
            match std::fs::read(p.join(rel)) {
                Ok(b) => {
                    bytes += b.len() as u64;
                    manifest.push_str(&format!("{rel}\0{}\n", sha256_hex(&b)));
                }
                Err(e) => {
                    self.error(
                        "layer_resource_unreadable",
                        &format!("{}.{field}", c.path),
                        format!("读取 {rel}: {e}"),
                    );
                    return None;
                }
            }
        }
        self.deps.push(Dependency {
            layer: c.id.clone(),
            role: field.to_string(),
            path: self.env.display_path(&p),
            sha256: sha256_hex(manifest.as_bytes()),
            bytes,
            files: Some(files.len() as u64),
        });
        Some(p)
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        if e.file_type()?.is_dir() {
            walk(root, &path, out)?;
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            out.push(
                rel.components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    Ok(())
}

/// 配置字段读取：类型错误记入 `ctx`，返回 `None`。
pub struct Fields<'m> {
    pub map: &'m Map<String, Value>,
    pub path: String,
}

impl<'m> Fields<'m> {
    fn at(&self, k: &str) -> String {
        format!("{}.{k}", self.path)
    }

    pub fn has(&self, k: &str) -> bool {
        self.map.get(k).is_some_and(|v| !v.is_null())
    }

    pub fn str(&self, ctx: &mut Ctx, k: &str, required: bool) -> Option<String> {
        match self.map.get(k) {
            None | Some(Value::Null) => {
                if required {
                    ctx.error(
                        "layer_missing_field",
                        &self.at(k),
                        format!("缺少必填字段 {k}"),
                    );
                }
                None
            }
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                ctx.error("layer_bad_type", &self.at(k), "应为字符串");
                None
            }
        }
    }

    pub fn num(&self, ctx: &mut Ctx, k: &str) -> Option<f64> {
        match self.map.get(k) {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_f64().filter(|x| x.is_finite()) {
                Some(x) => Some(x),
                None => {
                    ctx.error("layer_bad_type", &self.at(k), "应为有限数");
                    None
                }
            },
        }
    }

    pub fn bool(&self, ctx: &mut Ctx, k: &str) -> Option<bool> {
        match self.map.get(k) {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => {
                ctx.error("layer_bad_type", &self.at(k), "应为 true/false");
                None
            }
        }
    }

    pub fn vec3(&self, ctx: &mut Ctx, k: &str) -> Option<[f64; 3]> {
        let v = self.map.get(k)?;
        let arr = v.as_array().filter(|a| a.len() == 3).and_then(|a| {
            let x: Vec<f64> = a
                .iter()
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite())
                .collect();
            (x.len() == 3).then(|| [x[0], x[1], x[2]])
        });
        if arr.is_none() {
            ctx.error("layer_bad_type", &self.at(k), "应为 [x, y, z]");
        }
        arr
    }

    pub fn strings(&self, ctx: &mut Ctx, k: &str) -> Vec<String> {
        match self.map.get(k) {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) if a.iter().all(Value::is_string) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            Some(_) => {
                ctx.error("layer_bad_type", &self.at(k), "应为字符串数组");
                Vec::new()
            }
        }
    }

    /// 未在 `COMMON_FIELDS` 与 `own` 中的字段一律报错（拼错的字段不会被静默忽略）。
    pub fn deny_unknown(&self, ctx: &mut Ctx, own: &[&str]) {
        for k in self.map.keys() {
            if !COMMON_FIELDS.contains(&k.as_str()) && !own.contains(&k.as_str()) {
                ctx.error(
                    "layer_unknown_field",
                    &self.at(k),
                    format!(
                        "{} 轨道不认识字段 {k}（可用：{}）",
                        self.map.get("kind").and_then(Value::as_str).unwrap_or("?"),
                        own.join(", ")
                    ),
                );
            }
        }
    }
}

/// 加载结果。没有 `x-layers` 时为空，`inputs_sha256` 等于场景 sha256。
pub struct Loaded {
    pub present: bool,
    pub layers: Vec<Box<dyn FrameLayer>>,
    /// 静态警告（未知轨道、未渲染特性、资源诊断、超出场景时长等）。
    pub notices: Vec<Notice>,
    pub deps: Vec<Dependency>,
    /// 场景 + 全部依赖的合成哈希，用于版本冲突判断。
    pub inputs_sha256: String,
}

impl Loaded {
    /// 取走层实例（交给 [`crate::adapter::SceneFrames`]），元数据留在这里写报告。
    pub fn take_layers(&mut self) -> Vec<Box<dyn FrameLayer>> {
        std::mem::take(&mut self.layers)
    }

    /// 交给覆盖检查的认领：`x-layers` 整体由加载器负责（里面的每一项都已逐项给出结构化结果）。
    pub fn claims(&self) -> Vec<String> {
        if self.present {
            vec![KEY.to_string()]
        } else {
            Vec::new()
        }
    }

    pub fn dependencies_json(&self) -> Value {
        Value::Array(self.deps.iter().map(Dependency::to_value).collect())
    }
}

fn inputs_digest(scene_sha: &str, deps: &[Dependency]) -> String {
    let mut s = format!("scene\0{scene_sha}\n");
    for d in deps {
        s.push_str(&format!(
            "{}\0{}\0{}\0{}\n",
            d.layer, d.role, d.path, d.sha256
        ));
    }
    sha256_hex(s.as_bytes())
}

fn parse_common(ctx: &mut Ctx, index: usize, map: &Map<String, Value>, kind: &str) -> Common {
    let path = format!("{KEY}[{index}]");
    let f = Fields {
        map,
        path: path.clone(),
    };
    let id = f
        .str(ctx, "id", false)
        .unwrap_or_else(|| format!("{kind}-{index}"));
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        ctx.error(
            "layer_bad_id",
            &format!("{path}.id"),
            format!("id {id:?} 只能含 [A-Za-z0-9._-]，1..=64 字符"),
        );
    }
    let start_tick = f.num(ctx, "startTick").unwrap_or(0.0);
    let time_scale = f.num(ctx, "timeScale").unwrap_or(1.0);
    if time_scale <= 0.0 {
        ctx.error(
            "layer_bad_value",
            &format!("{path}.timeScale"),
            "timeScale 必须 > 0",
        );
    }
    let loop_ticks = f.num(ctx, "loopTicks");
    if loop_ticks.is_some_and(|l| l <= 0.0) {
        ctx.error(
            "layer_bad_value",
            &format!("{path}.loopTicks"),
            "loopTicks 必须 > 0",
        );
    }
    let end_tick = f.num(ctx, "endTick");
    if end_tick.is_some_and(|e| e <= start_tick) {
        ctx.error(
            "layer_bad_value",
            &format!("{path}.endTick"),
            "endTick 必须大于 startTick",
        );
    }
    let scale = f.num(ctx, "scale").unwrap_or(1.0);
    if scale <= 0.0 {
        ctx.error(
            "layer_bad_value",
            &format!("{path}.scale"),
            "scale 必须 > 0",
        );
    }
    let _ = f.str(ctx, "note", false);
    Common {
        index,
        id,
        kind: kind.to_string(),
        path,
        start_tick,
        end_tick,
        time_scale: time_scale.max(1e-6),
        loop_ticks,
        offset: f.vec3(ctx, "offset").unwrap_or([0.0; 3]),
        yaw_deg: f.num(ctx, "yawDeg").unwrap_or(0.0),
        scale: scale.max(1e-6),
        acknowledge: f.strings(ctx, "acknowledge"),
    }
}

/// 层在场景时间轴上实际可见的层内时长；用于“轨道比场景长、被截断”的提示。
pub fn check_span(ctx: &mut Ctx, c: &Common, natural_ticks: f64) {
    let scene_end = f64::from(ctx.scene.duration_ticks);
    if c.loop_ticks.is_some() {
        return;
    }
    let end = c.end_tick.unwrap_or(f64::INFINITY).min(scene_end);
    let visible = ((end - c.start_tick) * c.time_scale).max(0.0);
    if c.start_tick >= scene_end {
        ctx.warn(
            "layer_outside_scene",
            &c.path,
            format!(
                "startTick {} 不早于场景时长 {scene_end}，本轨道不会出现",
                c.start_tick
            ),
        );
    } else if visible + 1e-9 < natural_ticks && c.end_tick.is_none() {
        ctx.warn(
            "layer_truncated",
            &c.path,
            format!("轨道自身时长 {natural_ticks} tick，在场景内只播放到层内 {visible:.2} tick（场景 {scene_end} tick 结束）"),
        );
    }
}

fn build_layer(ctx: &mut Ctx, c: &Common, map: &Map<String, Value>) -> Option<Box<dyn FrameLayer>> {
    let f = Fields {
        map,
        path: c.path.clone(),
    };
    match c.kind.as_str() {
        "item-fx" => item_fx::build(ctx, c, &f),
        "vanilla-particles" => vanilla::build(ctx, c, &f),
        "model" => model::build(ctx, c, &f),
        "choreography" => choreo::build(ctx, c, &f),
        "spatial-fx" => spatial::build(ctx, c, &f),
        _ => None,
    }
}

/// 解析并构造场景的全部分层（不触碰 GPU）。配置或资源错误 → `Failure`（stage `layer`，退出码 1）。
pub fn load(p: &Prepared, env: &Env) -> Result<Loaded, Failure> {
    let Some(entries) = p.raw.get(KEY) else {
        return Ok(Loaded {
            present: false,
            layers: Vec::new(),
            notices: Vec::new(),
            deps: Vec::new(),
            inputs_sha256: p.sha256.clone(),
        });
    };
    let mut ctx = Ctx {
        scene: &p.scene,
        base: &p.base_dir,
        env,
        errors: Vec::new(),
        notices: Vec::new(),
        deps: Vec::new(),
    };
    let mut layers = Vec::new();
    match entries.as_array() {
        None => ctx.error("layer_bad_type", KEY, "x-layers 应为数组"),
        Some(arr) => {
            let mut ids: Vec<String> = Vec::new();
            for (i, e) in arr.iter().enumerate() {
                let path = format!("{KEY}[{i}]");
                let Some(map) = e.as_object() else {
                    ctx.error("layer_bad_type", &path, "每一项应为对象");
                    continue;
                };
                let kind = map.get("kind").and_then(Value::as_str).unwrap_or("");
                if !KINDS.contains(&kind) {
                    ctx.warn(
                        "unrendered_layer",
                        &path,
                        format!(
                            "未知轨道类型 {kind:?}（已接通：{}），本项未渲染",
                            KINDS.join(", ")
                        ),
                    );
                    continue;
                }
                let c = parse_common(&mut ctx, i, map, kind);
                if ids.contains(&c.id) {
                    ctx.error(
                        "layer_duplicate_id",
                        &format!("{path}.id"),
                        format!("id {:?} 重复", c.id),
                    );
                }
                ids.push(c.id.clone());
                if (Fields {
                    map,
                    path: path.clone(),
                })
                .bool(&mut ctx, "enabled")
                    == Some(false)
                {
                    ctx.warn(
                        "layer_disabled",
                        &path,
                        format!("{} 设为 enabled:false，本次未渲染", c.id),
                    );
                    continue;
                }
                if let Some(l) = build_layer(&mut ctx, &c, map) {
                    layers.push(l);
                }
            }
        }
    }
    if !ctx.errors.is_empty() {
        let mut f = Failure::with_errors("layer", exit::INVALID, ctx.errors);
        f.warnings = ctx.notices.iter().map(Notice::to_value).collect();
        return Err(f);
    }
    let inputs_sha256 = inputs_digest(&p.sha256, &ctx.deps);
    Ok(Loaded {
        present: true,
        layers,
        notices: ctx.notices,
        deps: ctx.deps,
        inputs_sha256,
    })
}

/// 本作品每帧新建、下一帧（或作品结束时）释放的 GPU 资源。
#[derive(Default)]
pub struct Transient {
    meshes: Vec<MeshId>,
    textures: Vec<TextureId>,
}

impl Transient {
    pub fn clear(&mut self, r: &mut Renderer) {
        for m in self.meshes.drain(..) {
            let _ = r.remove_mesh(m);
        }
        for t in self.textures.drain(..) {
            let _ = r.remove_texture(t);
        }
    }

    pub fn mesh(&mut self, r: &mut Renderer, data: &MeshData) -> Result<MeshId, String> {
        let id = r.create_mesh(data).map_err(|e| e.to_string())?;
        self.meshes.push(id);
        Ok(id)
    }

    pub fn texture(
        &mut self,
        r: &mut Renderer,
        w: u32,
        h: u32,
        rgba: &[u8],
    ) -> Result<TextureId, String> {
        let id = r.create_texture(w, h, rgba).map_err(|e| e.to_string())?;
        self.textures.push(id);
        Ok(id)
    }
}

/// 把顶点平移到包围盒中心，返回中心（实例变换里补回）。半透明实例按变换原点排序，
/// 世界坐标网格若都用单位变换，排序键全是原点，层间遮挡顺序会错。
pub fn rebase(positions: &mut [[f32; 3]]) -> [f32; 3] {
    if positions.is_empty() {
        return [0.0; 3];
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in positions.iter() {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let c = [
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    ];
    for p in positions.iter_mut() {
        for i in 0..3 {
            p[i] -= c[i];
        }
    }
    c
}

/// 颜色表纹理 `(宽, 高, RGBA8)`。
pub type ColorTable = (u32, u32, Vec<u8>);

/// 只能走旧 `MeshData` 的第三方层用的退化方案：每个三角形取三顶点平均色，写进一张颜色表纹理的
/// 独立纹素，三角形三个顶点的 UV 都指向这个纹素中心（采样器为最近邻，颜色在三角形内恒定）。
/// 内置轨道不再使用（逐顶点颜色走 `ExtMeshData`）。返回去索引后的网格与纹理 `(w, h, rgba)`；三角形为空时返回 `None`。
pub fn bake_triangle_colors(
    positions: &[[f32; 3]],
    colors: &[[f32; 4]],
    indices: &[u32],
) -> Option<(MeshData, ColorTable)> {
    let n = indices.len() / 3;
    if n == 0 {
        return None;
    }
    let w = (n as u32).clamp(1, 256);
    let h = (n as u32).div_ceil(w);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut mesh = MeshData {
        positions: Vec::with_capacity(n * 3),
        uvs: Vec::with_capacity(n * 3),
        indices: Vec::with_capacity(n * 3),
    };
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    for (k, tri) in indices.chunks_exact(3).enumerate() {
        let mut c = [0f32; 4];
        for &i in tri {
            for (a, v) in c.iter_mut().zip(colors[i as usize]) {
                *a += v / 3.0;
            }
            mesh.positions.push(positions[i as usize]);
        }
        let (x, y) = (k as u32 % w, k as u32 / w);
        let o = ((y * w + x) * 4) as usize;
        rgba[o..o + 4].copy_from_slice(&c.map(to8));
        let uv = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
        let base = (k * 3) as u32;
        mesh.uvs.extend([uv; 3]);
        mesh.indices.extend([base, base + 1, base + 2]);
    }
    Some((mesh, (w, h, rgba)))
}

/// 场景方块 + groundY 构成的地面高度（层空间），供 spatial-fx 贴花投影等使用。
#[derive(Clone, Debug)]
pub struct SceneGround {
    ground_y: f64,
    /// (x0, z0, x1, z1, top)
    cols: Vec<(f64, f64, f64, f64, f64)>,
    pub grid_aligned: bool,
}

impl SceneGround {
    pub fn from_scene(scene: &Scene) -> Self {
        let mut grid_aligned = true;
        let cols = scene
            .blocks
            .iter()
            .map(|b| {
                let h = b.size * 0.5;
                let lo = b.position - h;
                let hi = b.position + h;
                for v in [lo.x, lo.z, hi.x, hi.z] {
                    if (v - v.round()).abs() > 1e-9 {
                        grid_aligned = false;
                    }
                }
                (lo.x, lo.z, hi.x, hi.z, hi.y)
            })
            .collect();
        Self {
            ground_y: scene.environment.ground_y,
            cols,
            grid_aligned,
        }
    }

    /// 世界 (x, z) 处最高的顶面（方块顶面或地面）。
    pub fn height(&self, x: f64, z: f64) -> f64 {
        self.cols
            .iter()
            .filter(|c| x >= c.0 && x < c.2 && z >= c.1 && z < c.3)
            .fold(self.ground_y, |h, c| h.max(c.4))
    }
}

/// 运行中出现的诊断按 (code, path) 去重、保序累计。
#[derive(Default, Clone, Debug)]
pub struct NoticeSet(Vec<Notice>);

impl NoticeSet {
    pub fn push(&mut self, n: Notice) {
        if !self.0.iter().any(|m| m.code == n.code && m.path == n.path) {
            self.0.push(n);
        }
    }

    pub fn list(&self) -> Vec<Notice> {
        self.0.clone()
    }
}

/// 层 report 的公共骨架。
pub fn report_base(c: &Common, fidelity: &[&str], acknowledged: &[String], extra: Value) -> Value {
    let mut v = c.summary();
    v["fidelity"] = json!(fidelity);
    v["acknowledged"] = json!(acknowledged);
    v["stats"] = extra;
    v
}

/// 报告 `limits` 中的一项：渲染端无法按源语义精确表达、但不构成警告的已知限制（机器可读 `code`）。
pub fn limit(code: &str, message: &str) -> Value {
    json!({ "code": code, "message": message })
}

/// 未被确认的“不渲染特性”记为警告，已确认的记入 `acknowledged`。
pub fn unrendered(
    ctx: &mut Ctx,
    c: &Common,
    feature: &str,
    code: &str,
    message: String,
    acknowledged: &mut Vec<String>,
) {
    if c.acknowledged(feature) {
        acknowledged.push(format!("{feature}: {message}"));
    } else {
        ctx.warn(
            code,
            &c.path,
            format!("{message}（如接受不渲染，在本项 acknowledge 中加入 \"{feature}\"）"),
        );
    }
}
