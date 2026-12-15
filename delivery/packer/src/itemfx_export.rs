//! item-fx 分层 → 交付内容：展示实体（生成 / 换模型 / 插值段 / 移除）+ 资源包引用闭包。
//!
//! 时间线语义全部来自 studio-item-fx：`Timeline::sample` 给出任意场景时刻的实体状态，本模块只做三件事：
//! 1. 按 `./studio` 的 x-layers 时间映射（startTick / timeScale / loopTicks / endTick）在整数场景 tick 与
//!    子 tick 网格上采样，把每个实体换算成插件能播放的单一 transformation：
//!    `M = 层矩阵 · entity_matrix · Ry(180°) · display[ctx] · Ry(180°)⁻¹`（插件恒用 `ItemDisplayTransform.NONE`）。
//! 2. 按插件语义（每次 `interpolation_delay=0`，平移/缩放线性、旋转 slerp）贪心生成最少的 transform 段，
//!    再在子 tick 网格上回放，与源采样逐点比较得出误差（写进能力报告的层统计）。
//! 3. 从分层资源包复制被引用物品的闭包（items → models 父链 → textures + .mcmeta），字节不变。

use crate::bake::{angle_deg, slerp, BakeResult, Pose, Segment};
use crate::capability::Occurrence;
use crate::jsonv::{round6, Issues};
use crate::pack::{Files, ModelInfo};
use crate::playback::MAX_INTERPOLATION;
use crate::source::{EntitySrc, ItemFxSpec, LayerSrc, Source, MAX_LOCAL};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use studio_item_fx as fx;

/// 每 tick 的子采样数（回放误差、贪心合并都在这个网格上比较）。
pub const SUBSAMPLES: usize = 8;
const EPS_T: f64 = 1e-4;
const EPS_S: f64 = 1e-4;
const EPS_R_DEG: f64 = 0.01;

type M4 = [[f64; 4]; 4];

pub struct LayerExport {
    /// 在 `Source::layers` 中的下标。
    pub layer: usize,
    pub files: Files,
    pub infos: Vec<ModelInfo>,
    pub entities: Vec<(EntitySrc, BakeResult)>,
    pub stats: Value,
}

// ---------------- 矩阵 ----------------

fn ident() -> M4 {
    let mut m = [[0.0; 4]; 4];
    for (i, r) in m.iter_mut().enumerate() {
        r[i] = 1.0;
    }
    m
}

fn mul(a: &M4, b: &M4) -> M4 {
    let mut m = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            m[r][c] = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    m
}

fn from_fx(m: &fx::Mat4) -> M4 {
    let mut o = [[0.0; 4]; 4];
    for (c, col) in m.cols.iter().enumerate() {
        for (r, v) in col.iter().enumerate() {
            o[r][c] = *v as f64;
        }
    }
    o
}

fn ry(deg: f64) -> M4 {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// 层矩阵：`T(offset) · Ry(yawDeg) · S(scale)`，与 `./studio` 的 x-layers 摆放一致（studio-render `Mat4::rotation_y`）。
fn layer_matrix(s: &ItemFxSpec) -> M4 {
    let mut t = ident();
    for i in 0..3 {
        t[i][3] = s.offset[i];
    }
    let mut sc = ident();
    for i in 0..3 {
        sc[i][i] = s.scale;
    }
    mul(&mul(&t, &ry(s.yaw_deg)), &sc)
}

fn quat_mat(q: [f64; 4]) -> [[f64; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y)],
        [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x)],
        [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y)],
    ]
}

fn mat_quat(r: &[[f64; 3]; 3]) -> [f64; 4] {
    let tr = r[0][0] + r[1][1] + r[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [(r[2][1] - r[1][2]) / s, (r[0][2] - r[2][0]) / s, (r[1][0] - r[0][1]) / s, 0.25 * s]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s = (1.0 + r[0][0] - r[1][1] - r[2][2]).sqrt() * 2.0;
        [0.25 * s, (r[0][1] + r[1][0]) / s, (r[0][2] + r[2][0]) / s, (r[2][1] - r[1][2]) / s]
    } else if r[1][1] > r[2][2] {
        let s = (1.0 + r[1][1] - r[0][0] - r[2][2]).sqrt() * 2.0;
        [(r[0][1] + r[1][0]) / s, 0.25 * s, (r[1][2] + r[2][1]) / s, (r[0][2] - r[2][0]) / s]
    } else {
        let s = (1.0 + r[2][2] - r[0][0] - r[1][1]).sqrt() * 2.0;
        [(r[0][2] + r[2][0]) / s, (r[1][2] + r[2][1]) / s, 0.25 * s, (r[1][0] - r[0][1]) / s]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    let q = q.map(|v| v / n);
    if q[3] < 0.0 {
        q.map(|v| -v)
    } else {
        q
    }
}

fn pose_matrix(p: &Pose) -> M4 {
    let r = quat_mat(p.q);
    let mut m = ident();
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j] * p.s[j];
        }
        m[i][3] = p.t[i];
    }
    m
}

fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// 仿射矩阵 → 插件的 `T · Q · S`（右旋恒为单位）。返回位姿与剪切残差（单位立方体角点的最大偏差，方块）。
fn decompose(m: &M4) -> (Pose, f64) {
    let col = |j: usize| [m[0][j], m[1][j], m[2][j]];
    let c = [col(0), col(1), col(2)];
    let mut s = c.map(norm3);
    let det = c[0][0] * (c[1][1] * c[2][2] - c[1][2] * c[2][1]) - c[1][0] * (c[0][1] * c[2][2] - c[0][2] * c[2][1])
        + c[2][0] * (c[0][1] * c[1][2] - c[0][2] * c[1][1]);
    if det < 0.0 {
        s[0] = -s[0];
    }
    let unit = |v: [f64; 3], k: f64| if k.abs() > 1e-12 { Some(v.map(|x| x / k)) } else { None };
    // Gram-Schmidt：先取最长的非退化列，保证正交基稳定
    let u0 = unit(c[0], s[0]).unwrap_or([1.0, 0.0, 0.0]);
    let u1 = match unit(c[1], s[1]) {
        Some(v) => {
            let d = v[0] * u0[0] + v[1] * u0[1] + v[2] * u0[2];
            let w = [v[0] - d * u0[0], v[1] - d * u0[1], v[2] - d * u0[2]];
            let n = norm3(w);
            if n > 1e-12 {
                w.map(|x| x / n)
            } else {
                perpendicular(u0)
            }
        }
        None => perpendicular(u0),
    };
    let u2 = cross(u0, u1);
    let r = [[u0[0], u1[0], u2[0]], [u0[1], u1[1], u2[1]], [u0[2], u1[2], u2[2]]];
    let q = mat_quat(&r);
    let pose = Pose { t: [m[0][3], m[1][3], m[2][3]], q, s };
    let residual = point_error(m, &pose_matrix(&pose));
    (pose, residual)
}

fn perpendicular(u: [f64; 3]) -> [f64; 3] {
    let a = if u[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let w = cross(u, a);
    let n = norm3(w);
    w.map(|x| x / n)
}

/// 两个仿射变换作用在以原点为中心的单位立方体角点上的最大距离（方块）。
fn point_error(a: &M4, b: &M4) -> f64 {
    let mut e: f64 = 0.0;
    for corner in 0..8 {
        let p = [if corner & 1 == 0 { -0.5 } else { 0.5 }, if corner & 2 == 0 { -0.5 } else { 0.5 }, if corner & 4 == 0 { -0.5 } else { 0.5 }];
        let d: [f64; 3] = std::array::from_fn(|i| (0..3).map(|k| (a[i][k] - b[i][k]) * p[k]).sum::<f64>() + a[i][3] - b[i][3]);
        e = e.max(norm3(d));
    }
    e
}

fn interp(a: &Pose, b: &Pose, u: f64) -> Pose {
    Pose {
        t: std::array::from_fn(|k| a.t[k] + (b.t[k] - a.t[k]) * u),
        q: slerp(a.q, b.q, u),
        s: std::array::from_fn(|k| a.s[k] + (b.s[k] - a.s[k]) * u),
    }
}

#[derive(Clone, Copy, Default)]
struct Err3 {
    t: f64,
    r: f64,
    s: f64,
    point: f64,
}

impl Err3 {
    fn of(sim: &Pose, truth: &Pose, truth_m: &M4) -> Err3 {
        Err3 {
            t: norm3(std::array::from_fn(|k| sim.t[k] - truth.t[k])),
            r: angle_deg(sim.q, truth.q),
            s: (0..3).map(|k| (sim.s[k] - truth.s[k]).abs()).fold(0.0, f64::max),
            point: point_error(&pose_matrix(sim), truth_m),
        }
    }
    fn max(self, o: Err3) -> Err3 {
        Err3 { t: self.t.max(o.t), r: self.r.max(o.r), s: self.s.max(o.s), point: self.point.max(o.point) }
    }
    fn small(&self) -> bool {
        self.t < EPS_T && self.r < EPS_R_DEG && self.s < EPS_S
    }
    fn json(&self) -> Value {
        json!({ "translation": round6(self.t), "rotationDeg": round6(self.r), "scale": round6(self.s), "unitCubePoint": round6(self.point) })
    }
}

/// 插件端的插值器（与 `fidelity` 的转换、原版展示实体一致）：每次设置都从当前显示值出发。
#[derive(Clone, Copy)]
struct Sim {
    from: Pose,
    to: Pose,
    start: f64,
    dur: f64,
}

impl Sim {
    fn at(&self, x: f64) -> Pose {
        if self.dur <= 0.0 || x >= self.start + self.dur {
            self.to
        } else if x <= self.start {
            self.from
        } else {
            interp(&self.from, &self.to, (x - self.start) / self.dur)
        }
    }
}

// ---------------- 采样 ----------------

#[derive(Clone)]
struct State {
    item: String,
    ctx: fx::DisplayContext,
    bright: Option<fx::Brightness>,
    age: f64,
    m: M4,
    pose: Pose,
    shear: f64,
    layer_spread: f64,
}

impl State {
    fn same_discrete(&self, o: &State) -> bool {
        self.item == o.item && self.ctx == o.ctx && self.bright == o.bright && o.age + 1e-9 >= self.age
    }
}

struct Sampler<'a> {
    spec: &'a ItemFxSpec,
    lib: &'a fx::AssetLibrary,
    tl: &'a fx::Timeline,
    brightness: BTreeMap<String, Vec<(u32, Option<fx::Brightness>)>>,
    layer: M4,
    flip: M4,
    flip_inv: M4,
}

impl Sampler<'_> {
    fn local(&self, t: f64) -> Option<f64> {
        let s = self.spec;
        if t < s.start_tick || s.end_tick.is_some_and(|e| t >= e) {
            return None;
        }
        let u = (t - s.start_tick) * s.time_scale;
        Some(match s.loop_ticks {
            Some(l) => u.rem_euclid(l),
            None => u,
        })
    }

    fn at(&self, t: f64) -> BTreeMap<String, State> {
        let mut out = BTreeMap::new();
        let Some(local) = self.local(t) else { return out };
        let frame = self.tl.sample(self.lib, fx::TickTime::from_ticks(local));
        for e in &frame.entities {
            let em = mul(&self.layer, &from_fx(&e.entity_matrix));
            let per_layer: Vec<M4> = e
                .layers
                .iter()
                .map(|l| mul(&mul(&mul(&em, &self.flip), &from_fx(&l.model.display.matrix(e.item_display))), &self.flip_inv))
                .collect();
            let m = per_layer.first().copied().unwrap_or(em);
            let layer_spread = per_layer.iter().map(|x| point_error(x, &m)).fold(0.0, f64::max);
            let (pose, shear) = decompose(&m);
            let tick = local.floor() as u32;
            let bright = self.brightness.get(&e.id).and_then(|list| {
                let i = list.partition_point(|(t, _)| *t <= tick);
                i.checked_sub(1).and_then(|i| list[i].1)
            });
            out.insert(e.id.clone(), State { item: e.item_model.clone(), ctx: e.item_display, bright, age: e.age, m, pose, shear, layer_spread });
        }
        out
    }
}

/// 亮度覆盖的时间表（`Timeline` 的编译结果是私有的，按同样的规则从 spec 重建：
/// 更新按 (tick, 序号) 排序，移除之后的更新忽略）。
fn brightness_table(spec: &fx::TimelineSpec) -> BTreeMap<String, Vec<(u32, Option<fx::Brightness>)>> {
    let mut out = BTreeMap::new();
    for e in &spec.entities {
        let end = match (e.lifetime, e.cancel_tick) {
            (Some(l), Some(c)) => Some((e.spawn_tick + l).min(c)),
            (Some(l), None) => Some(e.spawn_tick + l),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        let mut list = vec![(e.spawn_tick, e.brightness)];
        let mut ups: Vec<(usize, &fx::timeline::UpdateSpec)> = e.updates.iter().enumerate().collect();
        ups.sort_by_key(|(i, u)| (u.tick, *i));
        for (_, u) in ups {
            if u.tick < e.spawn_tick || end.is_some_and(|x| u.tick >= x) {
                continue;
            }
            if u.brightness.is_some() || u.clear_brightness {
                list.push((u.tick, if u.clear_brightness { None } else { u.brightness }));
            }
        }
        out.insert(e.id.clone(), list);
    }
    out
}

fn sanitize(s: &str) -> String {
    let mut o: String = s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect();
    o.truncate(40);
    o
}

fn unique_id(base: &str, taken: &mut BTreeSet<String>) -> String {
    let mut id = base.to_string();
    let mut n = 2;
    while !taken.insert(id.clone()) {
        id = format!("{base}_{n}");
        n += 1;
    }
    id
}

// ---------------- 资源闭包 ----------------

struct Closure<'a> {
    root: &'a Path,
    files: Files,
    models_seen: BTreeSet<String>,
    display_select: bool,
}

impl Closure<'_> {
    fn read(&mut self, rel: &str) -> Result<Option<Vec<u8>>, String> {
        let p = self.root.join(rel);
        match std::fs::read(&p) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{rel}: {e}")),
        }
    }

    fn add(&mut self, kind: &str, loc: &str, ext: &str, required: bool) -> Result<Option<Value>, String> {
        let l = fx::ResourceLocation::parse(loc).map_err(|e| format!("`{loc}`: {e}"))?;
        let rel = format!("assets/{}/{kind}/{}{ext}", l.namespace, l.path);
        match self.read(&rel)? {
            Some(bytes) => {
                if l.namespace == "minecraft" {
                    return Err(format!("{rel}: 分层资源包覆盖了原版资源，导出会影响全部同名物品，拒绝复制"));
                }
                let v = if ext == ".json" { serde_json::from_slice(&bytes).ok() } else { None };
                self.files.insert(rel.clone(), bytes);
                if ext == ".png" {
                    let meta = format!("{rel}.mcmeta");
                    if let Some(mb) = self.read(&meta)? {
                        self.files.insert(meta, mb);
                    }
                }
                Ok(v)
            }
            None if l.namespace == "minecraft" => Ok(None),
            None if required => Err(format!("{rel} 不在分层资源包内")),
            None => Ok(None),
        }
    }

    fn item(&mut self, id: &str) -> Result<(), String> {
        let def = self.add("items", id, ".json", true)?.ok_or_else(|| format!("物品定义 `{id}` 不是合法 JSON"))?;
        self.node(&def["model"])
    }

    fn node(&mut self, v: &Value) -> Result<(), String> {
        match v {
            Value::Object(o) => {
                let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
                let ty = ty.strip_prefix("minecraft:").unwrap_or(ty);
                match ty {
                    "model" => {
                        if let Some(m) = o.get("model").and_then(Value::as_str) {
                            self.model(m, 0)?;
                        }
                    }
                    "special" => {
                        if let Some(m) = o.get("base").and_then(Value::as_str) {
                            self.model(m, 0)?;
                        }
                    }
                    "select" => {
                        let prop = o.get("property").and_then(Value::as_str).unwrap_or("");
                        if prop.trim_start_matches("minecraft:") == "display_context" {
                            self.display_select = true;
                        }
                    }
                    _ => {}
                }
                for (k, child) in o {
                    if k != "model" || !child.is_string() {
                        self.node(child)?;
                    }
                }
                Ok(())
            }
            Value::Array(a) => a.iter().try_for_each(|x| self.node(x)),
            _ => Ok(()),
        }
    }

    fn model(&mut self, loc: &str, depth: usize) -> Result<(), String> {
        let l = fx::ResourceLocation::parse(loc).map_err(|e| format!("`{loc}`: {e}"))?;
        let key = l.to_string();
        if depth > 64 || !self.models_seen.insert(key.clone()) {
            return Ok(());
        }
        if l.path.starts_with("builtin/") {
            return Ok(());
        }
        let Some(m) = self.add("models", &key, ".json", true)? else { return Ok(()) };
        if let Some(p) = m.get("parent").and_then(Value::as_str) {
            self.model(p, depth + 1)?;
        }
        if let Some(Value::Object(t)) = m.get("textures") {
            for v in t.values() {
                let s = match v {
                    Value::String(s) => Some(s.as_str()),
                    Value::Object(o) => o.get("sprite").and_then(Value::as_str),
                    _ => None,
                };
                if let Some(s) = s.filter(|s| !s.starts_with('#')) {
                    self.add("textures", s, ".png", true)?;
                }
            }
        }
        Ok(())
    }
}

fn model_info(lib: &fx::AssetLibrary, item: &fx::ResolvedItem, key: &str) -> ModelInfo {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut colors = Vec::new();
    for layer in &item.layers {
        let tf = mul(&from_fx(&layer.transform), &{
            let mut t = ident();
            for i in 0..3 {
                t[i][3] = -0.5;
            }
            t
        });
        if let Some((a, b)) = layer.model.bounds {
            for corner in 0..8 {
                let pick = |bit: usize, i: usize| (if corner & bit == 0 { a[i] } else { b[i] }) as f64;
                let p = [pick(1, 0), pick(2, 1), pick(4, 2)];
                for i in 0..3 {
                    let v = (0..3).map(|k| tf[i][k] * p[k]).sum::<f64>() + tf[i][3];
                    lo[i] = lo[i].min(v);
                    hi[i] = hi[i].max(v);
                }
            }
        }
        for b in &layer.model.batches {
            let tex = lib.texture(b.texture);
            if let Some(f) = tex.frames.first() {
                let (mut sum, mut n) = ([0.0; 3], 0.0);
                for px in f.chunks_exact(4) {
                    let a = px[3] as f64 / 255.0;
                    for k in 0..3 {
                        sum[k] += px[k] as f64 / 255.0 * a;
                    }
                    n += a;
                }
                if n > 0.0 {
                    let tint = layer.tint(b.tint_index);
                    colors.push(std::array::from_fn::<f64, 3, _>(|k| sum[k] / n * tint[k] as f64));
                }
            }
        }
    }
    let ok = lo.iter().zip(&hi).all(|(a, b)| a < b);
    let size = if ok { std::array::from_fn(|i| hi[i] - lo[i]) } else { [1.0; 3] };
    let center = if ok { std::array::from_fn(|i| (hi[i] + lo[i]) / 2.0) } else { [0.0; 3] };
    let color = if colors.is_empty() {
        [0.8; 3]
    } else {
        std::array::from_fn(|k| colors.iter().map(|c| c[k]).sum::<f64>() / colors.len() as f64)
    };
    ModelInfo { key: key.to_string(), size, center, color }
}

// ---------------- 导出 ----------------

struct Instance {
    entity: String,
    fxp_id: String,
    spawn: u32,
    /// 移除 tick（不含）；`None` = 存活到实例结束。
    end: Option<u32>,
    bright: Option<fx::Brightness>,
}

fn diag_code(d: &fx::Diagnostic) -> String {
    serde_json::to_value(d.code).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// 导出一条 item-fx 分层。`taken`：本源已占用的实体 id。错误写进 `iss`（指针为 `/layers/<i>…`）。
pub fn export(src: &Source, layer: &LayerSrc, spec: &ItemFxSpec, taken: &mut BTreeSet<String>, occs: &mut Vec<Occurrence>, iss: &mut Issues) -> Option<LayerExport> {
    let p = layer.pointer.clone();
    let pack_dir: PathBuf = src.dir.join(&spec.pack);
    let tl_path = src.dir.join(&spec.timeline);
    let mut lib = match fx::AssetLibrary::open(&pack_dir) {
        Ok(l) => l,
        Err(d) => {
            iss.err("layer_resource_invalid", format!("{p}/pack"), d.to_string());
            return None;
        }
    };
    let tspec = match fx::Timeline::load_spec(&tl_path) {
        Ok(s) => s,
        Err(d) => {
            iss.err("layer_resource_invalid", format!("{p}/timeline"), d.to_string());
            return None;
        }
    };
    let mut tl = match fx::Timeline::compile(&tspec, &mut lib) {
        Ok(t) => t,
        Err(ds) => {
            for d in ds {
                iss.err("layer_resource_invalid", format!("{p}/timeline"), d.to_string());
            }
            return None;
        }
    };
    if let Some(d) = spec.daylight {
        tl.daylight = d as f32;
    }
    let mut warnings = Vec::new();
    for d in lib.diagnostics().iter().chain(tl.diagnostics()) {
        let code = format!("item_fx.{}", diag_code(d));
        match d.severity {
            // 缺失/损坏的资源在真客户端同样显示为紫黑方块：不能当作成功导出。
            fx::Severity::Error => iss.err(&code, p.clone(), format!("{}: {}", d.subject, d.message)),
            fx::Severity::Warning => {
                iss.warn(&code, p.clone(), format!("{}: {}", d.subject, d.message));
                warnings.push(json!({ "code": code, "subject": d.subject, "message": d.message }));
            }
            fx::Severity::Info => {}
        }
    }
    if !iss.ok() {
        return None;
    }

    let flip = ry(180.0);
    let sampler = Sampler { spec, lib: &lib, tl: &tl, brightness: brightness_table(&tspec), layer: layer_matrix(spec), flip, flip_inv: ry(-180.0) };
    let duration = src.duration;
    let n = SUBSAMPLES;
    let grid: Vec<BTreeMap<String, State>> = (0..=(duration as usize) * n).map(|k| sampler.at(k as f64 / n as f64)).collect();
    let at_tick = |t: u32| &grid[t as usize * n];

    // 实例划分：出现 / 消失、亮度变化、循环重开（age 回退）都在整数 tick 上切分。
    let lp = sanitize(&layer.id);
    let mut ids: BTreeSet<&String> = BTreeSet::new();
    for g in &grid {
        ids.extend(g.keys());
    }
    let mut instances: Vec<Instance> = Vec::new();
    let mut subtick: f64 = 0.0;
    let mut respawn_bright = false;
    let mut looped = false;
    for eid in ids {
        let mut cur: Option<usize> = None;
        let mut gen = 0;
        for t in 0..=duration {
            let now = at_tick(t).get(eid);
            let prev = if t > 0 { at_tick(t - 1).get(eid) } else { None };
            let restart = match (prev, now) {
                (Some(a), Some(b)) => {
                    if b.bright != a.bright {
                        respawn_bright = true;
                    }
                    if b.age + 1e-9 < a.age {
                        looped = true;
                    }
                    b.bright != a.bright || b.age + 1e-9 < a.age
                }
                _ => false,
            };
            if let Some(i) = cur {
                if now.is_none() || restart {
                    instances[i].end = Some(t);
                    cur = None;
                }
            }
            if let Some(st) = now {
                if cur.is_none() {
                    gen += 1;
                    let base = if gen == 1 { format!("{lp}_{}", sanitize(eid)) } else { format!("{lp}_{}_{gen}", sanitize(eid)) };
                    instances.push(Instance { entity: eid.clone(), fxp_id: unique_id(&base, taken), spawn: t, end: None, bright: st.bright });
                    cur = Some(instances.len() - 1);
                }
            }
            // 离散变化发生在 (t-1, t] 内的哪一刻：二分求精确场景时刻，记录取整误差
            if t > 0 {
                let changed = |x: &BTreeMap<String, State>| match (prev, x.get(eid)) {
                    (None, None) => false,
                    (Some(a), Some(b)) => !a.same_discrete(b),
                    _ => true,
                };
                if changed(at_tick(t)) {
                    let (mut lo, mut hi) = ((t - 1) as f64, t as f64);
                    for _ in 0..40 {
                        let mid = 0.5 * (lo + hi);
                        if changed(&sampler.at(mid)) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    subtick = subtick.max(t as f64 - hi);
                }
            }
        }
    }
    instances.sort_by(|a, b| a.spawn.cmp(&b.spawn).then(a.fxp_id.cmp(&b.fxp_id)));

    let mut entities = Vec::new();
    let mut keys: BTreeSet<String> = BTreeSet::new();
    let mut ctxs: BTreeSet<&'static str> = BTreeSet::new();
    let (mut max_shear, mut max_spread) = (0.0f64, 0.0f64);
    let mut total = Err3::default();
    let mut start_lag = Err3::default();
    let mut bright_pair: f64 = 0.0;
    let mut range_err = None;
    let mut instances_json = Vec::new();
    let mut ops_count = 0usize;
    for inst in &instances {
        let last = inst.end.map(|e| e - 1).unwrap_or(duration);
        // 插值目标可以落在移除 tick 上（取左极限），否则最后一个 tick 内的运动会丢失
        let limit = inst.end.unwrap_or(duration);
        let end_pose = inst.end.and_then(|e| sampler.at(e as f64 - 1e-6).get(&inst.entity).map(|s| s.pose));
        let st = |t: u32| at_tick(t).get(&inst.entity).expect("实例区间内实体存在");
        let v = |t: u32| if t > last { end_pose.unwrap_or_else(|| st(last).pose) } else { st(t).pose };
        // 模型（含 display 上下文）
        let s0 = st(inst.spawn);
        let mut swaps: Vec<(u32, String)> = Vec::new();
        let mut model = s0.item.clone();
        keys.insert(model.clone());
        for t in inst.spawn..=last {
            let s = st(t);
            if s.ctx != fx::DisplayContext::None {
                ctxs.insert(s.ctx.key());
            }
            max_shear = max_shear.max(s.shear);
            max_spread = max_spread.max(s.layer_spread);
            for k in 0..3 {
                if s.pose.t[k].abs() > MAX_LOCAL || s.pose.s[k].abs() > 64.0 {
                    range_err.get_or_insert(format!("{}@tick {t}: translation {:?} / scale {:?}", inst.fxp_id, s.pose.t, s.pose.s));
                }
            }
            if s.item != model {
                model = s.item.clone();
                keys.insert(model.clone());
                swaps.push((t, model.clone()));
            }
        }
        // 生成当 tick 不能插值：首 tick 内有运动时生成姿态取 V(s) 与 V(s+1) 的中点，最大滞后减半
        let spawn_pose = {
            let (a, b) = (v(inst.spawn), v(inst.spawn + 1));
            // 只在 (s, s+1] 内连续运动时取中点；s+1 处的瞬时修改（左极限 ≠ V(s+1)）保持原样，不把精确变成近似
            let continuous = |n: &State| sampler.at(inst.spawn as f64 + 1.0 - 1e-6).get(&inst.entity).is_some_and(|l| Err3::of(&l.pose, &b, &n.m).small());
            let moving = inst.spawn < limit && at_tick(inst.spawn + 1).get(&inst.entity).is_some_and(|n| !Err3::of(&a, &b, &n.m).small() && continuous(n));
            if moving { interp(&a, &b, 0.5) } else { a }
        };
        // 变换段：贪心合并 + 跳变瞬切
        let mut segs: Vec<Segment> = Vec::new();
        let mut sim = Sim { from: spawn_pose, to: spawn_pose, start: inst.spawn as f64, dur: 0.0 };
        let truth = |x: f64| -> Option<(Pose, M4)> {
            let k = (x * n as f64).round() as usize;
            grid.get(k).and_then(|g| g.get(&inst.entity)).map(|s| (s.pose, s.m))
        };
        let matches = |sim: &Sim, a: u32, b: u32| -> bool {
            (a as usize * n + 1..=b as usize * n).all(|k| {
                let x = k as f64 / n as f64;
                truth(x).is_none_or(|(p, m)| Err3::of(&sim.at(x), &p, &m).small())
            })
        };
        let mut t = inst.spawn + 1;
        while t <= last {
            let c = sim.at(t as f64);
            let target = v(t);
            if !Err3::of(&c, &target, &st(t).m).small() {
                // 源本身在 t 处跳变（换 display 上下文、瞬时修改）→ 瞬切；否则是生成当 tick 不能插值造成的滞后 → 用 1 tick 追上
                let jump = sampler.at(t as f64 - 1e-6).get(&inst.entity).is_none_or(|l| !Err3::of(&l.pose, &target, &st(t).m).small());
                if jump || t >= limit {
                    segs.push(Segment { tick: t, to: target, duration: 0 });
                    sim = Sim { from: target, to: target, start: t as f64, dur: 0.0 };
                } else {
                    let to = v(t + 1);
                    segs.push(Segment { tick: t, to, duration: 1 });
                    sim = Sim { from: c, to, start: t as f64, dur: 1.0 };
                }
                t += 1;
                continue;
            }
            if t >= limit {
                break;
            }
            if matches(&sim, t, t + 1) {
                t += 1;
                continue;
            }
            let mut best = 1u32;
            let mut k = 1u32;
            while t + k <= limit && k as i64 <= MAX_INTERPOLATION {
                let cand = Sim { from: c, to: v(t + k), start: t as f64, dur: k as f64 };
                if !matches(&cand, t, t + k) {
                    break;
                }
                best = k;
                k += 1;
            }
            let to = v(t + best);
            segs.push(Segment { tick: t, to, duration: best });
            sim = Sim { from: c, to, start: t as f64, dur: best as f64 };
            t += best;
        }
        ops_count += segs.len() + swaps.len() + 1 + inst.end.is_some() as usize;
        // 回放误差：实体显示区间 [spawn, end) 上的全部子采样
        let replay = |x: f64, segs: &[Segment]| -> Pose {
            let mut s = Sim { from: spawn_pose, to: spawn_pose, start: inst.spawn as f64, dur: 0.0 };
            for g in segs {
                if (g.tick as f64) > x {
                    break;
                }
                let from = s.at(g.tick as f64);
                s = Sim { from, to: g.to, start: g.tick as f64, dur: g.duration as f64 };
            }
            s.at(x)
        };
        let hi_k = inst.end.map(|e| e as usize * n - 1).unwrap_or(duration as usize * n);
        let mut inst_err = Err3::default();
        let mut lag = Err3::default();
        for k in inst.spawn as usize * n..=hi_k {
            let x = k as f64 / n as f64;
            if let Some((p, m)) = truth(x) {
                let e = Err3::of(&replay(x, &segs), &p, &m);
                inst_err = inst_err.max(e);
                if k < (inst.spawn as usize + 2) * n {
                    lag = lag.max(e);
                }
            }
        }
        total = total.max(inst_err);
        start_lag = start_lag.max(lag);
        let brightness = inst.bright.map(|b| {
            bright_pair = bright_pair.max((b.block as f64 - b.sky as f64).abs());
            b.block.max(b.sky)
        });
        instances_json.push(json!({
            "id": inst.fxp_id, "entity": inst.entity, "spawnTick": inst.spawn, "despawnTick": inst.end,
            "brightness": inst.bright.map(|b| json!({ "block": b.block, "sky": b.sky })), "exportedBrightness": brightness,
            "modelSwaps": swaps.len(), "transformSegments": segs.len(), "maxError": inst_err.json(),
        }));
        let ent = EntitySrc {
            id: inst.fxp_id.clone(),
            model: s0.item.clone(),
            spawn: inst.spawn,
            despawn: inst.end.unwrap_or(duration),
            despawn_explicit: inst.end.is_some(),
            billboard: "fixed".into(),
            brightness,
            view_range: 1.0,
            keyframes: Vec::new(),
            swaps,
            pointer: p.clone(),
            layer: Some(layer.index),
        };
        let bake = BakeResult {
            spawn: Some(spawn_pose),
            segments: segs,
            max_t: inst_err.t,
            max_s: inst_err.s,
            max_r: inst_err.r,
            lag_t: lag.t,
            lag_r: lag.r,
            rotation_split: false,
            start_delay: !lag.small(),
        };
        entities.push((ent, bake));
    }
    if let Some(e) = range_err {
        iss.err("out_of_range", p.clone(), format!("导出后的实体变换超出插件范围（平移 ±{MAX_LOCAL} 格、缩放 ±64）：{e}"));
    }

    // 能力登记（指针都在本层下，便于逐层汇总）
    let mut add = |f: &str, sub: &str| occs.push(Occurrence::new(f, format!("{p}{sub}")));
    if !entities.is_empty() {
        add("entity.item_display", "");
        add("item_fx.pose", "/timeline");
    }
    if entities.iter().any(|(e, _)| !e.swaps.is_empty()) {
        add("entity.model_swap", "/timeline");
    }
    if !ctxs.is_empty() {
        add("item_fx.display_context", "/timeline");
    }
    if respawn_bright {
        add("item_fx.brightness_change", "/timeline");
    }
    if looped {
        add("item_fx.loop", "/loopTicks");
    }
    if bright_pair > 0.0 {
        add("item_fx.brightness_pair", "/timeline");
    }
    if subtick > 1e-6 {
        add("timing.subtick", "/timeScale");
    }
    if !start_lag.small() {
        add("entity.interpolation_start", "/timeline");
        add("item_fx.spawn_lag", "/timeline");
    }
    if max_shear > EPS_T {
        add("item_fx.shear", "/timeline");
    }
    if max_spread > EPS_T {
        add("item_fx.display_layers", "/timeline");
    }

    // 资源闭包 + 预览信息
    let mut closure = Closure { root: &pack_dir, files: Files::new(), models_seen: BTreeSet::new(), display_select: false };
    let mut infos = Vec::new();
    let mut animated = BTreeSet::new();
    for k in &keys {
        if let Err(e) = closure.item(k) {
            iss.err("layer_resource_invalid", format!("{p}/pack"), e);
            continue;
        }
        let item = lib.item(k);
        for l in &item.layers {
            for b in &l.model.batches {
                let tex = lib.texture(b.texture);
                if tex.animation.is_some() {
                    animated.insert(tex.id.to_string());
                }
            }
        }
        infos.push(model_info(&lib, &item, k));
    }
    if !animated.is_empty() {
        occs.push(Occurrence::new("item_fx.texture_animation", format!("{p}/pack")));
    }
    if closure.display_select && !ctxs.is_empty() {
        occs.push(Occurrence::new("item_fx.display_select", format!("{p}/pack")));
    }
    if entities.is_empty() {
        iss.warn("layer_empty", p.clone(), format!("分层 `{}` 在场景时长 {duration} tick 内没有任何可见实体", layer.id));
    }
    let r6 = |x: f64| round6(x);
    let stats = json!({
        "entityInstances": entities.len(),
        "ops": ops_count,
        "itemModels": keys,
        "displayContextsBaked": ctxs,
        "animatedTextures": animated,
        "resourceFiles": closure.files.keys().collect::<Vec<_>>(),
        "subsamplesPerTick": n,
        "maxError": total.json(),
        "maxStartLag": start_lag.json(),
        "maxSubtickTiming": r6(subtick),
        "maxShear": r6(max_shear),
        "maxDisplayLayerSpread": r6(max_spread),
        "maxBrightnessPairGap": bright_pair,
        "instances": instances_json,
        "itemFxWarnings": warnings,
    });
    Some(LayerExport { layer: layer.index, files: closure.files, infos, entities, stats })
}

/// 汇总本源全部分层的决定（在能力评估之后调用）。
pub fn layer_reports(src: &Source, exports: &[LayerExport], report: &crate::capability::Report) -> Vec<Value> {
    use crate::source::LayerStatus;
    src.layers
        .iter()
        .map(|l| {
            let prefix = l.pointer.clone();
            let mut feats = Vec::new();
            let mut worst = "exported";
            for f in &report.features {
                if f.occurrences.iter().any(|o| o == &prefix || o.starts_with(&format!("{prefix}/"))) {
                    feats.push(json!({ "feature": f.feature, "level": f.level, "decision": f.decision }));
                    worst = match (worst, f.decision.as_str()) {
                        (_, "blocked") | ("blocked", _) => "blocked",
                        (_, "omitted") | ("omitted", _) => "omitted",
                        (_, "approximated") | ("approximated", _) => "approximated",
                        _ => worst,
                    };
                }
            }
            let (decision, reason) = match &l.status {
                LayerStatus::Export(_) => (worst, None),
                LayerStatus::Unexported(r) => (if worst == "omitted" { "omitted" } else { "blocked" }, Some(r.clone())),
                LayerStatus::Empty(r) => ("empty", Some(r.clone())),
            };
            let mut v = json!({
                "index": l.index, "id": l.id, "kind": l.kind, "pointer": l.pointer,
                "scenePointer": l.scene_pointer, "inputSha256": l.input_sha256,
                "decision": decision, "features": feats,
            });
            if let Some(r) = reason {
                v["reason"] = json!(r);
            }
            if let Some(e) = exports.iter().find(|e| e.layer == l.index) {
                v["stats"] = e.stats.clone();
            }
            v
        })
        .collect()
}
