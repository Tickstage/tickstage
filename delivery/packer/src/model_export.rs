//! model 分层（Blockbench `.bbmodel` 骨骼动画，studio-model 采样）→ 交付内容：
//! 每个“部件”一个物品展示实体（生成 / 换模型 / 插值段 / 移除）+ 生成的部件模型与派生贴图。
//!
//! 1. 采样：时间映射、层摆放、`play` / prism-ward 导演与 `./studio` 的 model 轨道完全相同（同一个 studio-model）。
//! 2. 部件：相对父骨骼有运动、显隐或材质变化的骨骼（及其静止子骨骼）是一个部件；cube 的元素旋转不在已验证子集
//!    （单轴 ±22.5°/±45°）内时拆成独立部件，旋转由实体变换承担。部件几何在部件局部坐标中不随时间变化。
//! 3. 变换：部件矩阵 `W = 层矩阵 · F · T(c) · S(16/fit) · Ry(180°)`（F 为部件框架：像素 → 方块），
//!    插件端渲染 `W · Ry(180°) · (q/16 − 0.5)`，模型坐标 `q = 8 + (x − c)·fit` 落在 [-16, 32]。
//!    子 tick 网格上按插件语义贪心烘焙插值段（与 item-fx 共用 `bake_track`）。
//! 4. 材质：透明度/颜色/UV 偏移/序列帧按量化后的状态生成派生贴图（每个状态一个按面打包的图集）与模型，
//!    整 tick 用 `model` 指令切换；整部件不可见时切到空模型。量化粒度自适应变粗以满足模型数预算。

use crate::bake::{BakeResult, Pose};
use crate::capability::Occurrence;
use crate::hash::{hex, sha256};
use crate::itemfx_export::{bake_track, decompose, ident, mul, point_error, pose_matrix, ry, sanitize, unique_id, Err3, LayerExport, TrackSource, M4, SUBSAMPLES};
use crate::jsonv::{num, round6, vec_json, Issues};
use crate::pack::{pretty, Files, ModelInfo};
use crate::playback::MAX_PLAYBACK_ENTITIES;
use crate::source::{EntitySrc, LayerSrc, ModelDriver, ModelSpec, Source, MAX_LOCAL};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use studio_model::geometry::MIN_OPACITY;
use studio_model::model::CubeFace;
use studio_model::prism_ward::{WardDirector, WardScript, WardTiming};
use studio_model::{self as sm, Blend, LoopMode, Model, Shape, Severity};

/// 模型坐标半幅（像素）：`8 ± 24` 即原版元素 from/to 的合法范围 [-16, 32]，留一点余量。
const HALF_RANGE: f64 = 23.99;
/// 已在真客户端验证过的元素旋转角（单轴，与 combat/actor-pack 相同）。
const VERIFIED_ANGLES: [f64; 4] = [-45.0, -22.5, 22.5, 45.0];
const OPACITY_STEPS: [f64; 6] = [1.0 / 64.0, 1.0 / 32.0, 1.0 / 16.0, 1.0 / 8.0, 1.0 / 4.0, 1.0 / 2.0];
const COLOR_STEPS: [f64; 6] = [1.0 / 64.0, 1.0 / 32.0, 1.0 / 16.0, 1.0 / 8.0, 1.0 / 4.0, 1.0 / 2.0];
const UV_STEPS: [f64; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];
const AXES: [&str; 3] = ["x", "y", "z"];
const FACE_NAMES: [&str; 6] = ["north", "east", "south", "west", "up", "down"];
const MAX_REGION: usize = 256;

// ---------------- 矩阵 ----------------

fn from_sm(m: &sm::Mat4) -> M4 {
    let mut o = [[0.0; 4]; 4];
    for (c, col) in m.cols.iter().enumerate() {
        for (r, v) in col.iter().enumerate() {
            o[r][c] = *v as f64;
        }
    }
    o
}

fn tr(t: [f64; 3]) -> M4 {
    let mut m = ident();
    for i in 0..3 {
        m[i][3] = t[i];
    }
    m
}

fn sc(s: f64) -> M4 {
    let mut m = ident();
    for i in 0..3 {
        m[i][i] = s;
    }
    m
}

fn apply(m: &M4, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|k| m[i][k] * p[k]).sum::<f64>() + m[i][3])
}

fn det3(m: &M4) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

fn inv_affine(m: &M4) -> Option<M4> {
    let d = det3(m);
    if d.abs() < 1e-14 || !d.is_finite() {
        return None;
    }
    let a = |r: usize, c: usize| m[r][c];
    let mut o = ident();
    o[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) / d;
    o[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) / d;
    o[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) / d;
    o[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) / d;
    o[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) / d;
    o[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) / d;
    o[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) / d;
    o[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) / d;
    o[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) / d;
    for i in 0..3 {
        o[i][3] = -(0..3).map(|k| o[i][k] * m[k][3]).sum::<f64>();
    }
    Some(o)
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn f3(v: [f32; 3]) -> [f64; 3] {
    v.map(|x| x as f64)
}

// ---------------- 采样 ----------------

enum Drive<'a> {
    Play(sm::Playback),
    Ward(WardDirector<'a>, WardScript),
}

struct Sampler<'a> {
    model: &'a Model,
    drive: Drive<'a>,
    spec: &'a ModelSpec,
}

impl Sampler<'_> {
    /// `./studio` 的 `Common::local_tick`。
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

    /// 场景时刻 `t` 的姿态（层空间，未乘层矩阵）；`None` = 本层此刻不绘制。
    fn pose(&self, t: f64) -> Option<sm::Pose> {
        let lt = self.local(t)?;
        match &self.drive {
            Drive::Play(pb) => Some(self.model.sample(pb, lt, sm::Mat4::IDENTITY)),
            Drive::Ward(dir, script) => {
                let st = dir.state_at(lt);
                let pb = dir.playback_for(&st)?;
                let anchor = |x: f64| script.owner_position(x);
                Some(self.model.sample(&pb, lt, dir.root_at(lt, &anchor)))
            }
        }
    }
}

/// 元素当前的材质乘数（未量化）；`None` = 不可见。
#[derive(Clone, Copy, PartialEq)]
struct ElMat {
    color: [f64; 3],
    opacity: f64,
    uv: [f64; 2],
}

fn el_mat(model: &Model, pose: &sm::Pose, e: usize) -> Option<ElMat> {
    let el = &model.elements[e];
    if !el.visible {
        return None;
    }
    match el.bone {
        None => Some(ElMat { color: [1.0; 3], opacity: 1.0, uv: [0.0; 2] }),
        Some(b) => {
            let p = &pose.bones[b];
            if !p.visible || p.opacity < MIN_OPACITY {
                return None;
            }
            Some(ElMat { color: f3(p.color), opacity: p.opacity as f64, uv: [p.uv_offset[0] as f64, p.uv_offset[1] as f64] })
        }
    }
}

// ---------------- 部件 ----------------

#[derive(Clone)]
struct CubeG {
    from: [f64; 3],
    to: [f64; 3],
    /// 已验证子集内的元素旋转：(轴, 角度, 原点)，部件坐标。
    rot: Option<(usize, f64, [f64; 3])>,
    faces: Vec<(usize, CubeFace)>,
}

#[derive(Clone)]
struct PolyG {
    o: [f64; 3],
    pitch: f64,
    yaw: f64,
    /// 面内坐标（像素，u 向右 v 向上）。
    pts: Vec<[f64; 2]>,
    uvs: Vec<[f64; 2]>,
    tris: Vec<[usize; 3]>,
    rect: [f64; 4],
    tex: Option<usize>,
    double: bool,
}

#[derive(Clone)]
enum Geo {
    Cube(CubeG),
    Polys(Vec<PolyG>),
}

struct PEl {
    el: usize,
    geo: Geo,
    textures: Vec<usize>,
    /// 全部面都是全亮贴图。
    fullbright: bool,
    /// UV 偏移的周期（像素；0 = 不取模）与 V 偏移是否无效（全是序列帧贴图）。
    period: [f64; 2],
    v_ignored: bool,
    uv_used: bool,
}

struct Part {
    name: String,
    bones: Vec<usize>,
    anchor: Option<usize>,
    /// 拆分出来的旋转 cube：(元素, 相对锚点框架的平移)。
    rotated: Option<(usize, [f64; 3])>,
    els: Vec<PEl>,
    textures: Vec<usize>,
    center: [f64; 3],
    fit: f64,
    fullbright: bool,
}

impl Part {
    fn frame(&self, model: &Model, pose: &sm::Pose) -> M4 {
        let base = match self.anchor {
            Some(a) => mul(&from_sm(&pose.bones[a].world), &tr(f3(model.bones[a].origin).map(|v| -v))),
            None => from_sm(&pose.base()),
        };
        match self.rotated {
            None => base,
            Some((e, d)) => {
                let el = &model.elements[e];
                let o = f3(el.origin);
                mul(&mul(&base, &tr([d[0] + o[0], d[1] + o[1], d[2] + o[2]])), &from_sm(&sm::Mat4::rotation_euler_zyx(el.rotation)))
            }
        }
    }

    /// 插件端的实体 transformation（未分解）。
    fn entity_matrix(&self, layer: &M4, f: &M4) -> M4 {
        let tail = mul(&mul(&tr(self.center), &sc(16.0 / self.fit)), &ry(180.0));
        mul(&mul(layer, f), &tail)
    }

    fn q(&self, x: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| 8.0 + (x[i] - self.center[i]) * self.fit)
    }
}

fn verified_rotation(rot: [f32; 3]) -> Result<Option<(usize, f64)>, ()> {
    let nz: Vec<usize> = (0..3).filter(|&i| rot[i].abs() > 1e-6).collect();
    match nz.len() {
        0 => Ok(None),
        1 => {
            let a = rot[nz[0]] as f64;
            if VERIFIED_ANGLES.iter().any(|v| (v - a).abs() < 1e-4) {
                Ok(Some((nz[0], a)))
            } else {
                Err(())
            }
        }
        _ => Err(()),
    }
}

fn lcm_period(vals: impl Iterator<Item = f64>) -> f64 {
    let mut acc: u64 = 0;
    for v in vals {
        if v <= 0.0 || (v - v.round()).abs() > 1e-6 {
            return 0.0;
        }
        let v = v.round() as u64;
        acc = if acc == 0 {
            v
        } else {
            let (mut a, mut b) = (acc, v);
            while b != 0 {
                (a, b) = (b, a % b);
            }
            acc / a * v
        };
        if acc > 4096 {
            return 0.0;
        }
    }
    acc as f64
}

fn tex_uv_size(t: &sm::Texture) -> (f64, f64) {
    (if t.uv_width > 0.0 { t.uv_width as f64 } else { 16.0 }, if t.uv_height > 0.0 { t.uv_height as f64 } else { 16.0 })
}

/// 一个 mesh 面 → 零厚度元素（south 面朝多边形法线）。镜像 studio-model：四边形拆 (0,1,2)+(0,2,3)，其他取前三点。
fn poly_of(pts3: &[[f64; 3]], uvs: &[[f32; 2]], tex: Option<usize>, double: bool, planarity: &mut f64) -> Option<PolyG> {
    if pts3.len() < 3 {
        return None;
    }
    let mut n = cross3(sub3(pts3[1], pts3[0]), sub3(pts3[2], pts3[0]));
    if pts3.len() == 4 {
        let m = cross3(sub3(pts3[2], pts3[0]), sub3(pts3[3], pts3[0]));
        n = [n[0] + m[0], n[1] + m[1], n[2] + m[2]];
    }
    let len = dot3(n, n).sqrt();
    if len < 1e-10 {
        return None;
    }
    let n = n.map(|v| v / len);
    let tris: Vec<[usize; 3]> = if pts3.len() == 4 { vec![[0, 1, 2], [0, 2, 3]] } else { vec![[0, 1, 2]] };
    let used: BTreeSet<usize> = tris.iter().flatten().copied().collect();
    let k = used.len() as f64;
    let o: [f64; 3] = std::array::from_fn(|i| used.iter().map(|&j| pts3[j][i]).sum::<f64>() / k);
    let pitch = (-n[1]).clamp(-1.0, 1.0).asin();
    let yaw = n[0].atan2(n[2]);
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let eu = [cy, 0.0, -sy];
    let ev = [sp * sy, cp, sp * cy];
    let pts: Vec<[f64; 2]> = pts3
        .iter()
        .map(|p| {
            let d = sub3(*p, o);
            *planarity = planarity.max(dot3(d, n).abs());
            [dot3(d, eu), dot3(d, ev)]
        })
        .collect();
    let mut rect = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for &j in &used {
        rect[0] = rect[0].min(pts[j][0]);
        rect[1] = rect[1].min(pts[j][1]);
        rect[2] = rect[2].max(pts[j][0]);
        rect[3] = rect[3].max(pts[j][1]);
    }
    Some(PolyG {
        o,
        pitch: pitch.to_degrees(),
        yaw: yaw.to_degrees(),
        pts,
        uvs: uvs.iter().map(|u| [u[0] as f64, u[1] as f64]).collect(),
        tris,
        rect,
        tex,
        double,
    })
}

/// 部件几何的规范描述（部件局部坐标与贴图槽），用于跨部件按内容去重。
fn geometry_signature(model: &Model, part: &Part) -> String {
    let r = |v: f64| format!("{:.5}", v);
    let mut out = format!("{}|{}|{}|", part.textures.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(","), r(part.fit), part.fullbright);
    for pe in &part.els {
        out.push_str(&format!("e{}:{}:", pe.fullbright, model.elements[pe.el].bone.is_some()));
        match &pe.geo {
            Geo::Cube(c) => {
                let q = |x: [f64; 3]| part.q(x).map(r).join(",");
                out.push_str(&format!("{}|{}|{:?}|", q(c.from), q(c.to), c.rot.map(|(a, g, o)| (a, r(g), q(o)))));
                for (d, f) in &c.faces {
                    out.push_str(&format!("{d}:{:?}:{}:{:?};", f.uv, f.rotation, f.texture.map(|t| t as i64).unwrap_or(-1)));
                }
            }
            Geo::Polys(ps) => {
                for pg in ps {
                    out.push_str(&format!(
                        "{}|{}|{}|{:?}|{:?}|{:?}|{}|",
                        part.q(pg.o).map(r).join(","),
                        r(pg.pitch),
                        r(pg.yaw),
                        pg.pts.iter().map(|p| [r(p[0]), r(p[1])]).collect::<Vec<_>>(),
                        pg.uvs,
                        pg.tex,
                        pg.double
                    ));
                }
            }
        }
        out.push('#');
    }
    out
}

// ---------------- 材质状态 ----------------

#[derive(Clone, Copy, Debug, PartialEq)]
struct Quant {
    so: f64,
    sc: f64,
    su: f64,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
struct Key {
    els: Vec<Option<[i64; 6]>>,
    frames: Vec<u32>,
}

#[derive(Clone, Copy)]
struct QMat {
    color: [f64; 3],
    opacity: f64,
    uv: [f64; 2],
}

fn quantize(part: &Part, model: &Model, raw: &[Option<ElMat>], frames: &[u32], q: &Quant) -> Option<Key> {
    let full = (1.0 / q.so).round() as i64;
    let mut els = Vec::with_capacity(raw.len());
    for (pe, m) in part.els.iter().zip(raw) {
        let k = m.and_then(|m| {
            let o = m.opacity.clamp(0.0, 1.0);
            let qo = if o >= 0.999 { full } else { ((o / q.so).round() as i64).min(full) };
            if qo == 0 {
                return None;
            }
            let c = m.color.map(|c| (c.clamp(0.0, 1.0) / q.sc).round() as i64);
            let wrap = |v: f64, period: f64| {
                let u = (v / q.su).round() as i64;
                let p = period / q.su;
                if period > 0.0 && (p - p.round()).abs() < 1e-9 && p >= 1.0 {
                    u.rem_euclid(p.round() as i64)
                } else {
                    u
                }
            };
            let (u, v) = if pe.uv_used { (wrap(m.uv[0], pe.period[0]), if pe.v_ignored { 0 } else { wrap(m.uv[1], pe.period[1]) }) } else { (0, 0) };
            Some([c[0], c[1], c[2], qo, u, v])
        });
        els.push(k);
    }
    if els.iter().all(Option::is_none) {
        return None;
    }
    let fr = part
        .textures
        .iter()
        .map(|&slot| {
            let used = part.els.iter().zip(&els).any(|(pe, k)| k.is_some() && pe.textures.contains(&slot));
            if used && model.textures[slot].frames > 1 {
                frames.get(slot).copied().unwrap_or(0)
            } else {
                0
            }
        })
        .collect();
    Some(Key { els, frames: fr })
}

fn dequant(k: &[i64; 6], q: &Quant) -> QMat {
    let full = (1.0 / q.so).round() as i64;
    QMat {
        color: [0, 1, 2].map(|i| (k[i] as f64 * q.sc).min(1.0)),
        opacity: if k[3] >= full { 1.0 } else { k[3] as f64 * q.so },
        uv: [k[4] as f64 * q.su, k[5] as f64 * q.su],
    }
}

/// 源贴图在 UV 空间坐标 `(u, v)` 处的纹素（最近邻；`wrap` 时 Repeat，否则 Clamp，与 `./studio` 一致）。无贴图为白色。
fn texel(model: &Model, slot: Option<usize>, frame: u32, u: f64, v: f64, wrap: bool) -> [f64; 4] {
    let Some(t) = slot.and_then(|s| model.textures.get(s)) else { return [1.0; 4] };
    let Some(px) = t.rgba.as_ref() else { return [1.0; 4] };
    let (w, h) = (t.width as i64, t.height as i64);
    let frames = t.frames.max(1) as i64;
    let fh = (h / frames).max(1);
    let (uw, uh) = tex_uv_size(t);
    let mut x = (u / uw * w as f64).floor() as i64;
    let mut y = (v / uh * fh as f64).floor() as i64;
    if wrap {
        x = x.rem_euclid(w);
        y = if frames > 1 { y.clamp(0, fh - 1) } else { y.rem_euclid(fh) };
    } else {
        x = x.clamp(0, w - 1);
        y = y.clamp(0, fh - 1);
    }
    let f = (frame as i64).min(frames - 1);
    let i = (((f * fh + y) * w + x) * 4) as usize;
    if i + 3 >= px.len() {
        return [1.0; 4];
    }
    [0, 1, 2, 3].map(|k| px[i + k] as f64 / 255.0)
}

/// 材质烘焙：贴图 × 颜色 × 透明度；加色改为全亮半透明（alpha = 亮度最大分量）。
fn shade(model: &Model, slot: Option<usize>, t: [f64; 4], m: &QMat) -> [u8; 4] {
    let blend = slot.and_then(|s| model.textures.get(s)).map(|t| t.blend).unwrap_or(Blend::Opaque);
    let out = if blend == Blend::Additive {
        let c = m.color.map(|c| (c * m.opacity).clamp(0.0, 1.0));
        let s = [0, 1, 2].map(|k| t[k] * t[3] * c[k]);
        let a = s[0].max(s[1]).max(s[2]).clamp(0.0, 1.0);
        if a <= 0.0 {
            [0.0; 4]
        } else {
            [s[0] / a, s[1] / a, s[2] / a, a]
        }
    } else {
        let a = if blend == Blend::Opaque { m.opacity } else { t[3] * m.opacity };
        [t[0] * m.color[0], t[1] * m.color[1], t[2] * m.color[2], a]
    };
    out.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

struct Region {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

fn texel_scale(model: &Model, slot: Option<usize>) -> (f64, f64) {
    match slot.and_then(|s| model.textures.get(s)) {
        Some(t) if t.rgba.is_some() => {
            let (uw, uh) = tex_uv_size(t);
            let fh = t.height as f64 / t.frames.max(1) as f64;
            (t.width as f64 / uw, fh / uh)
        }
        _ => (1.0, 1.0),
    }
}

fn uv_offset_for(model: &Model, slot: Option<usize>, m: &QMat) -> [f64; 2] {
    match slot.and_then(|s| model.textures.get(s)) {
        Some(t) if t.frames > 1 => [m.uv[0], 0.0],
        Some(_) => m.uv,
        None => [0.0; 2],
    }
}

fn cube_region(model: &Model, f: &CubeFace, frame: u32, m: &QMat) -> Region {
    let [x0, y0, x1, y1] = f.uv.map(|v| v as f64);
    let (tx, ty) = texel_scale(model, f.texture);
    let textured = f.texture.and_then(|s| model.textures.get(s)).is_some_and(|t| t.rgba.is_some());
    let (w, h) = if textured {
        (((x1 - x0).abs() * tx).round().clamp(1.0, MAX_REGION as f64) as usize, ((y1 - y0).abs() * ty).round().clamp(1.0, MAX_REGION as f64) as usize)
    } else {
        (1, 1)
    };
    let off = uv_offset_for(model, f.texture, m);
    let wrap = off != [0.0, 0.0];
    let mut px = Vec::with_capacity(w * h);
    for j in 0..h {
        for i in 0..w {
            let u = x0 + (i as f64 + 0.5) / w as f64 * (x1 - x0) + off[0];
            let v = y0 + (j as f64 + 0.5) / h as f64 * (y1 - y0) + off[1];
            px.push(shade(model, f.texture, texel(model, f.texture, frame, u, v, wrap), m));
        }
    }
    Region { w, h, px }
}

fn poly_region(model: &Model, p: &PolyG, frame: u32, m: &QMat) -> Region {
    let (tx, ty) = texel_scale(model, p.tex);
    let area2 = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
    let (mut a_px, mut a_uv) = (0.0, 0.0);
    for t in &p.tris {
        a_px += area2(p.pts[t[0]], p.pts[t[1]], p.pts[t[2]]);
        a_uv += area2(p.uvs[t[0]], p.uvs[t[1]], p.uvs[t[2]]) * tx * ty;
    }
    let density = if a_px > 1e-12 { (a_uv / a_px).sqrt().ceil().clamp(2.0, 8.0) } else { 2.0 };
    let (ru, rv) = (p.rect[2] - p.rect[0], p.rect[3] - p.rect[1]);
    let w = (ru * density).ceil().clamp(1.0, MAX_REGION as f64) as usize;
    let h = (rv * density).ceil().clamp(1.0, MAX_REGION as f64) as usize;
    let (su, sv) = (ru / w as f64, rv / h as f64);
    let reach = 0.5 * su.max(sv);
    let off = uv_offset_for(model, p.tex, m);
    let wrap = off != [0.0, 0.0];
    let mut px = vec![[0u8; 4]; w * h];
    for j in 0..h {
        for i in 0..w {
            let pt = [p.rect[0] + (i as f64 + 0.5) * su, p.rect[3] - (j as f64 + 0.5) * sv];
            let mut best: Option<(f64, [f64; 2])> = None;
            for t in &p.tris {
                let (a, b, c) = (p.pts[t[0]], p.pts[t[1]], p.pts[t[2]]);
                let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
                if d.abs() < 1e-14 {
                    continue;
                }
                let l0 = ((b[1] - c[1]) * (pt[0] - c[0]) + (c[0] - b[0]) * (pt[1] - c[1])) / d;
                let l1 = ((c[1] - a[1]) * (pt[0] - c[0]) + (a[0] - c[0]) * (pt[1] - c[1])) / d;
                let l2 = 1.0 - l0 - l1;
                let (ua, ub, uc) = (p.uvs[t[0]], p.uvs[t[1]], p.uvs[t[2]]);
                if l0 >= -1e-9 && l1 >= -1e-9 && l2 >= -1e-9 {
                    best = Some((0.0, [0, 1].map(|k| l0 * ua[k] + l1 * ub[k] + l2 * uc[k])));
                    break;
                }
                // 边缘外半个纹素内也上色，避免相邻面之间露缝
                for (e0, e1, w0, w1) in [(a, b, ua, ub), (b, c, ub, uc), (c, a, uc, ua)] {
                    let dv = [e1[0] - e0[0], e1[1] - e0[1]];
                    let l2e = dv[0] * dv[0] + dv[1] * dv[1];
                    let s = if l2e > 0.0 { (((pt[0] - e0[0]) * dv[0] + (pt[1] - e0[1]) * dv[1]) / l2e).clamp(0.0, 1.0) } else { 0.0 };
                    let q = [e0[0] + s * dv[0], e0[1] + s * dv[1]];
                    let dist = ((pt[0] - q[0]).powi(2) + (pt[1] - q[1]).powi(2)).sqrt();
                    if dist <= reach && best.map_or(true, |b| dist < b.0) {
                        best = Some((dist, [0, 1].map(|k| w0[k] + s * (w1[k] - w0[k]))));
                    }
                }
            }
            if let Some((_, uv)) = best {
                px[j * w + i] = shade(model, p.tex, texel(model, p.tex, frame, uv[0] + off[0], uv[1] + off[1], wrap), m);
            }
        }
    }
    Region { w, h, px }
}

/// 按行打包（带 1 纹素外延，防止 mipmap/取样越界），尺寸取 2 的幂。返回 (宽, 高, 像素, 各区域 UV[0..16])。
fn pack_atlas(regions: &[Region]) -> (usize, usize, Vec<u8>, Vec<[f64; 4]>) {
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by(|&a, &b| regions[b].h.cmp(&regions[a].h).then(a.cmp(&b)));
    let area: usize = regions.iter().map(|r| (r.w + 2) * (r.h + 2)).sum();
    let max_w = regions.iter().map(|r| r.w + 2).max().unwrap_or(1);
    let width = max_w.max(((area as f64).sqrt() * 1.15).ceil() as usize).next_power_of_two().max(16);
    let mut pos = vec![(0usize, 0usize); regions.len()];
    let (mut x, mut y, mut row) = (0usize, 0usize, 0usize);
    for &i in &order {
        let r = &regions[i];
        if x + r.w + 2 > width {
            x = 0;
            y += row;
            row = 0;
        }
        pos[i] = (x, y);
        x += r.w + 2;
        row = row.max(r.h + 2);
    }
    let height = (y + row).next_power_of_two().max(16);
    let mut img = vec![0u8; width * height * 4];
    let mut uvs = Vec::with_capacity(regions.len());
    for (i, r) in regions.iter().enumerate() {
        let (ox, oy) = pos[i];
        for gy in 0..r.h + 2 {
            for gx in 0..r.w + 2 {
                let sx = gx.saturating_sub(1).min(r.w - 1);
                let sy = gy.saturating_sub(1).min(r.h - 1);
                let d = ((oy + gy) * width + ox + gx) * 4;
                img[d..d + 4].copy_from_slice(&r.px[sy * r.w + sx]);
            }
        }
        let (w, h) = (width as f64, height as f64);
        uvs.push([(ox + 1) as f64 * 16.0 / w, (oy + 1) as f64 * 16.0 / h, (ox + 1 + r.w) as f64 * 16.0 / w, (oy + 1 + r.h) as f64 * 16.0 / h]);
    }
    (width, height, img, uvs)
}

// ---------------- 变体模型 ----------------

struct Variant {
    model: Value,
    png: Vec<u8>,
    lo: [f64; 3],
    hi: [f64; 3],
    color: [f64; 3],
}

// 同一 f32 旋转在不同优化级别下可能调用分开或合并的 sin/cos。
// 只在输出边界取整。模型坐标单位是像素，0.0001 像素相当于 1/160000 格。
fn output_value(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

fn output_pose(p: Pose) -> Pose {
    let q = p.q.map(|x| (x * 1e5).round() / 1e5);
    let norm = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    Pose { t: p.t.map(output_value), q: q.map(|x| x / norm), s: p.s.map(output_value) }
}

fn output_error(e: Err3) -> Value {
    Err3 { r: output_value(e.r), ..e }.json()
}

fn build_variant(model: &Model, part: &Part, key: &Key, q: &Quant) -> Option<Variant> {
    enum Pending {
        Cube { base: Map<String, Value>, faces: Vec<(usize, usize, u8)> },
        Poly { base: Map<String, Value>, region: usize, double: bool },
    }
    let mut regions = Vec::new();
    let mut pend = Vec::new();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut grow = |p: [f64; 3]| {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    };
    let frame_of = |slot: Option<usize>| slot.and_then(|s| part.textures.iter().position(|&t| t == s)).map(|i| key.frames[i]).unwrap_or(0);
    for (pe, k) in part.els.iter().zip(&key.els) {
        let Some(k) = k else { continue };
        let m = dequant(k, q);
        let mut base = Map::new();
        if pe.fullbright && !part.fullbright {
            base.insert("light_emission".into(), json!(15));
            base.insert("shade".into(), json!(false));
        }
        match &pe.geo {
            Geo::Cube(c) => {
                let (from, to) = (part.q(c.from).map(output_value), part.q(c.to).map(output_value));
                grow(from);
                grow(to);
                base.insert("from".into(), vec_json(&from));
                base.insert("to".into(), vec_json(&to));
                if let Some((axis, angle, o)) = c.rot {
                    base.insert("rotation".into(), json!({ "origin": vec_json(&part.q(o).map(output_value)), "axis": AXES[axis], "angle": num(angle) }));
                }
                let mut faces = Vec::new();
                for (dir, f) in &c.faces {
                    regions.push(cube_region(model, f, frame_of(f.texture), &m));
                    faces.push((*dir, regions.len() - 1, f.rotation));
                }
                pend.push(Pending::Cube { base, faces });
            }
            Geo::Polys(ps) => {
                for p in ps {
                    let o = part.q(p.o);
                    let f = part.fit;
                    let from = [o[0] + p.rect[0] * f, o[1] + p.rect[1] * f, o[2]].map(output_value);
                    let to = [o[0] + p.rect[2] * f, o[1] + p.rect[3] * f, o[2]].map(output_value);
                    grow(from);
                    grow(to);
                    let mut b = base.clone();
                    b.insert("from".into(), vec_json(&from));
                    b.insert("to".into(), vec_json(&to));
                    let mut rot = Map::new();
                    rot.insert("origin".into(), vec_json(&o.map(output_value)));
                    if output_value(p.pitch) != 0.0 {
                        rot.insert("x".into(), num(output_value(p.pitch)));
                    }
                    if output_value(p.yaw) != 0.0 {
                        rot.insert("y".into(), num(output_value(p.yaw)));
                    }
                    if rot.len() > 1 {
                        b.insert("rotation".into(), Value::Object(rot));
                    }
                    regions.push(poly_region(model, p, frame_of(p.tex), &m));
                    pend.push(Pending::Poly { base: b, region: regions.len() - 1, double: p.double });
                }
            }
        }
    }
    if regions.is_empty() {
        return None;
    }
    let (w, h, img, uvs) = pack_atlas(&regions);
    let (mut sum, mut wsum) = ([0.0; 3], 0.0);
    for px in img.chunks_exact(4) {
        let a = px[3] as f64 / 255.0;
        for k in 0..3 {
            sum[k] += px[k] as f64 / 255.0 * a;
        }
        wsum += a;
    }
    let color = if wsum > 0.0 { sum.map(|s| s / wsum) } else { [0.8; 3] };
    let face = |r: usize, rot: u8, mirror: bool| {
        let u = uvs[r];
        let uv = if mirror { [u[2], u[1], u[0], u[3]] } else { u };
        let mut f = Map::new();
        f.insert("uv".into(), vec_json(&uv));
        f.insert("texture".into(), json!("#0"));
        if rot != 0 {
            f.insert("rotation".into(), json!(rot as u32 * 90));
        }
        Value::Object(f)
    };
    let mut elements = Vec::new();
    for p in pend {
        match p {
            Pending::Cube { mut base, faces } => {
                let mut fm = Map::new();
                for (dir, r, rot) in faces {
                    fm.insert(FACE_NAMES[dir].into(), face(r, rot, false));
                }
                base.insert("faces".into(), Value::Object(fm));
                elements.push(Value::Object(base));
            }
            Pending::Poly { mut base, region, double } => {
                let mut fm = Map::new();
                fm.insert("south".into(), face(region, 0, false));
                if double {
                    fm.insert("north".into(), face(region, 0, true));
                }
                base.insert("faces".into(), Value::Object(fm));
                elements.push(Value::Object(base));
            }
        }
    }
    let png = crate::png::encode_rgba(w as u32, h as u32, &img);
    Some(Variant { model: json!({ "elements": elements }), png, lo, hi, color })
}

// ---------------- 导出 ----------------

/// 导出一条 model 分层。`budget`：本层可用的物品模型数（播放文件 `models` 上限减去其他内容已用）；
/// `entity_budget`：本源还能新增的实体实例数。
#[allow(clippy::too_many_arguments)]
pub fn export(
    src: &Source,
    layer: &LayerSrc,
    spec: &ModelSpec,
    budget: usize,
    entity_budget: usize,
    taken: &mut BTreeSet<String>,
    occs: &mut Vec<Occurrence>,
    iss: &mut Issues,
) -> Option<LayerExport> {
    let p = layer.pointer.clone();
    let model_path = src.dir.join(&spec.model);
    let model = match Model::load_file(&model_path) {
        Ok(m) => m,
        Err(e) => {
            iss.err("layer_resource_invalid", format!("{p}/model"), format!("{}: {e}", spec.model));
            return None;
        }
    };
    let mut warnings = Vec::new();
    for d in &model.diagnostics {
        let code = format!("model.{}", d.code);
        match d.severity {
            // 解析失败的元素/动画在交付里同样缺失：不能当作成功导出。
            Severity::Error => iss.err(&code, format!("{p}/model"), format!("{}: {}", d.path, d.message)),
            Severity::Warning => {
                iss.warn(&code, format!("{p}/model"), format!("{}: {}", d.path, d.message));
                warnings.push(json!({ "code": code, "path": d.path, "message": d.message }));
            }
            Severity::Info => {}
        }
    }
    let mut cue_keyframes = 0usize;
    let drive = match &spec.driver {
        ModelDriver::Play(items) => {
            let mut layers = Vec::new();
            for it in items {
                let Some(idx) = model.animation_index(&it.animation) else {
                    iss.err("layer_resource_invalid", format!("{}/animation", it.pointer), format!("模型没有动画 `{}`", it.animation));
                    continue;
                };
                let mut l = sm::Layer::new(idx, it.start_tick).speed(it.speed as f32).weight(it.weight as f32);
                match it.mode.as_deref() {
                    None => {}
                    Some("once") => l = l.mode(LoopMode::Once),
                    Some("hold") => l = l.mode(LoopMode::Hold),
                    Some("loop") => l = l.mode(LoopMode::Loop),
                    Some(m) => iss.err("invalid_value", format!("{}/mode", it.pointer), format!("mode 只能是 once|hold|loop，得到 `{m}`")),
                }
                if let Some(s) = it.stop_tick {
                    l = l.stop_at(s);
                }
                cue_keyframes += model.animations[idx].events.len();
                layers.push(l);
            }
            Drive::Play(sm::Playback { layers, life_origin_tick: 0.0, ..Default::default() })
        }
        ModelDriver::PrismWard { events } => {
            let text = match std::fs::read_to_string(src.dir.join(events)) {
                Ok(t) => t,
                Err(e) => {
                    iss.err("layer_resource_invalid", format!("{p}/director/events"), format!("{events}: {e}"));
                    return None;
                }
            };
            let script = match WardScript::parse(&text) {
                Ok(s) => s,
                Err(e) => {
                    iss.err("layer_resource_invalid", format!("{p}/director/events"), format!("{events}: {e}"));
                    return None;
                }
            };
            let dir = match WardDirector::new(&model, script.events.clone(), WardTiming::default()) {
                Ok(d) => d,
                Err(e) => {
                    iss.err("layer_resource_invalid", format!("{p}/director"), e);
                    return None;
                }
            };
            cue_keyframes = model.animations.iter().map(|a| a.events.len()).sum();
            Drive::Ward(dir, script)
        }
    };
    if !iss.ok() {
        return None;
    }
    let sampler = Sampler { model: &model, drive, spec };
    let layer_m = mul(&mul(&tr(spec.offset), &ry(spec.yaw_deg)), &sc(spec.scale));
    let duration = src.duration;
    let n = SUBSAMPLES;
    let samples = duration as usize * n;
    let nb = model.bones.len();

    // ---- 1. 哪些骨骼相对父骨骼在动（变换 / 显隐 / 材质）----
    let mut first_rel: Vec<Option<M4>> = vec![None; nb];
    let mut moving = vec![false; nb];
    let mut vis_seen = vec![[false; 2]; nb];
    let mut mat_range = vec![[(f64::INFINITY, f64::NEG_INFINITY); 6]; nb];
    for k in 0..=samples {
        let Some(pose) = sampler.pose(k as f64 / n as f64) else { continue };
        let base = from_sm(&pose.base());
        for b in 0..nb {
            let parent = model.bones[b].parent;
            let pw = parent.map(|q| from_sm(&pose.bones[q].world)).unwrap_or(base);
            let w = from_sm(&pose.bones[b].world);
            if let Some(ip) = inv_affine(&pw) {
                let rel = mul(&ip, &w);
                match &first_rel[b] {
                    None => first_rel[b] = Some(rel),
                    Some(f) => {
                        let tol = 1e-3;
                        if (0..3).any(|i| (0..4).any(|j| (f[i][j] - rel[i][j]).abs() > tol * if j == 3 { 1.0 } else { 0.01 })) {
                            moving[b] = true;
                        }
                    }
                }
            }
            let (pvis, pop, pcol) = match parent {
                Some(q) => (pose.bones[q].visible, pose.bones[q].opacity as f64, f3(pose.bones[q].color)),
                None => (true, 1.0, [1.0; 3]),
            };
            let bp = &pose.bones[b];
            if pvis {
                vis_seen[b][bp.visible as usize] = true;
            }
            if bp.visible {
                let mut upd = |i: usize, v: f64| {
                    let r = &mut mat_range[b][i];
                    r.0 = r.0.min(v);
                    r.1 = r.1.max(v);
                };
                if pop > 1e-3 {
                    upd(0, bp.opacity as f64 / pop);
                }
                for c in 0..3 {
                    if pcol[c] > 1e-3 {
                        upd(1 + c, bp.color[c] as f64 / pcol[c]);
                    }
                }
                upd(4, bp.uv_offset[0] as f64);
                upd(5, bp.uv_offset[1] as f64);
            }
        }
    }
    let mut anchor: Vec<Option<usize>> = vec![None; nb];
    // 静止骨骼相对锚点的平移（像素）：G_b = G_parent · T(pos_b)
    let mut static_off: Vec<[f64; 3]> = vec![[0.0; 3]; nb];
    for b in 0..nb {
        let bone = &model.bones[b];
        let mat_dyn = mat_range[b].iter().any(|r| r.0.is_finite() && r.1 - r.0 > 1e-4);
        let vis_dyn = vis_seen[b] == [true, true];
        let lin_identity = first_rel[b].map_or(true, |r| (0..3).all(|i| (0..3).all(|j| (r[i][j] - if i == j { 1.0 } else { 0.0 }).abs() < 1e-5)));
        let parent_origin = bone.parent.map(|q| f3(model.bones[q].origin)).unwrap_or([0.0; 3]);
        if moving[b] || mat_dyn || vis_dyn || !lin_identity {
            anchor[b] = Some(b);
            static_off[b] = [0.0; 3];
        } else {
            anchor[b] = bone.parent.and_then(|q| anchor[q]);
            let pos = first_rel[b].map(|r| [0, 1, 2].map(|i| r[i][3] - (bone.origin[i] as f64 - parent_origin[i]))).unwrap_or([0.0; 3]);
            let up = bone.parent.filter(|q| anchor[*q] != Some(*q)).map(|q| static_off[q]).unwrap_or([0.0; 3]);
            static_off[b] = [up[0] + pos[0], up[1] + pos[1], up[2] + pos[2]];
        }
    }

    // ---- 2. 部件划分 + 部件局部几何 ----
    let lp = sanitize(&layer.id);
    let mut parts: Vec<Part> = Vec::new();
    let mut part_of_anchor: BTreeMap<Option<usize>, usize> = BTreeMap::new();
    let mut planarity: f64 = 0.0;
    let mut mesh_faces = 0usize;
    let mut cube_double = false;
    let mut split_rot = false;
    let new_part = |name: String, anchor: Option<usize>, rotated: Option<(usize, [f64; 3])>| Part {
        name,
        bones: Vec::new(),
        anchor,
        rotated,
        els: Vec::new(),
        textures: Vec::new(),
        center: [0.0; 3],
        fit: 1.0,
        fullbright: false,
    };
    for (e, el) in model.elements.iter().enumerate() {
        if !el.visible {
            continue;
        }
        let a = el.bone.and_then(|b| anchor[b]);
        let d = match el.bone {
            Some(b) if anchor[b] != Some(b) => static_off[b],
            _ => [0.0; 3],
        };
        let o = f3(el.origin);
        let rot_m = from_sm(&sm::Mat4::rotation_euler_zyx(el.rotation));
        let mut textures = BTreeSet::new();
        let (geo, rotated) = match &el.shape {
            Shape::Cube(c) => {
                let lo: [f64; 3] = std::array::from_fn(|i| c.from[i].min(c.to[i]) as f64 - c.inflate as f64);
                let hi: [f64; 3] = std::array::from_fn(|i| c.from[i].max(c.to[i]) as f64 + c.inflate as f64);
                let faces: Vec<(usize, CubeFace)> = c.faces.iter().enumerate().filter_map(|(i, f)| f.map(|f| (i, f))).collect();
                for (_, f) in &faces {
                    if let Some(t) = f.texture {
                        textures.insert(t);
                        if model.textures.get(t).is_some_and(|t| t.double_sided) {
                            cube_double = true;
                        }
                    }
                }
                match verified_rotation(el.rotation) {
                    Ok(rot) => {
                        let sh = |p: [f64; 3]| [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                        (Geo::Cube(CubeG { from: sh(lo), to: sh(hi), rot: rot.map(|(ax, ang)| (ax, ang, sh(o))), faces }), None)
                    }
                    Err(()) => {
                        split_rot = true;
                        (Geo::Cube(CubeG { from: sub3(lo, o), to: sub3(hi, o), rot: None, faces }), Some((e, d)))
                    }
                }
            }
            Shape::Mesh(mesh) => {
                let to_part = mul(&tr([d[0] + o[0], d[1] + o[1], d[2] + o[2]]), &rot_m);
                let verts: Vec<[f64; 3]> = mesh.vertices.iter().map(|v| apply(&to_part, f3(*v))).collect();
                let mut polys = Vec::new();
                for f in &mesh.faces {
                    let pts: Vec<[f64; 3]> = f.vertices.iter().map(|&i| verts[i]).collect();
                    let double = f.texture.and_then(|t| model.textures.get(t)).is_some_and(|t| t.double_sided);
                    if let Some(pg) = poly_of(&pts, &f.uvs, f.texture, double, &mut planarity) {
                        if let Some(t) = f.texture {
                            textures.insert(t);
                        }
                        polys.push(pg);
                        mesh_faces += 1;
                    }
                }
                if polys.is_empty() {
                    continue;
                }
                (Geo::Polys(polys), None)
            }
        };
        let tex: Vec<usize> = textures.into_iter().collect();
        let fullbright = !tex.is_empty() && tex.iter().all(|&t| model.textures[t].fullbright)
            && match &geo {
                Geo::Cube(c) => c.faces.iter().all(|(_, f)| f.texture.is_some()),
                Geo::Polys(ps) => ps.iter().all(|p| p.tex.is_some()),
            };
        let with_tex: Vec<&sm::Texture> = tex.iter().map(|&t| &model.textures[t]).collect();
        let period = [lcm_period(with_tex.iter().map(|t| tex_uv_size(t).0)), lcm_period(with_tex.iter().filter(|t| t.frames <= 1).map(|t| tex_uv_size(t).1))];
        let v_ignored = with_tex.iter().all(|t| t.frames > 1);
        let pel = PEl { el: e, geo, textures: tex.clone(), fullbright, period, v_ignored, uv_used: !with_tex.is_empty() };
        let idx = match rotated {
            Some(r) => {
                let a_name = a.map(|b| model.bones[b].name.clone()).unwrap_or_else(|| "root".into());
                parts.push(new_part(format!("{}_{}", sanitize(&a_name), sanitize(&el.name)), a, Some(r)));
                parts.len() - 1
            }
            None => *part_of_anchor.entry(a).or_insert_with(|| {
                let name = a.map(|b| model.bones[b].name.clone()).unwrap_or_else(|| "root".into());
                parts.push(new_part(sanitize(&name), a, None));
                parts.len() - 1
            }),
        };
        let part = &mut parts[idx];
        if !part.bones.iter().any(|n| *n == el.bone.unwrap_or(usize::MAX)) {
            if let Some(b) = el.bone {
                part.bones.push(b);
            }
        }
        for t in &tex {
            if !part.textures.contains(t) {
                part.textures.push(*t);
            }
        }
        part.els.push(pel);
    }
    for part in &mut parts {
        part.textures.sort();
        part.fullbright = part.els.iter().all(|e| e.fullbright);
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        let mut grow = |p: [f64; 3]| {
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        };
        for pe in &part.els {
            match &pe.geo {
                Geo::Cube(c) => {
                    grow(c.from);
                    grow(c.to);
                }
                Geo::Polys(ps) => {
                    for pg in ps {
                        let r = pg.pts.iter().map(|q| (q[0] * q[0] + q[1] * q[1]).sqrt()).fold(0.0, f64::max);
                        grow(pg.o.map(|v| v - r));
                        grow(pg.o.map(|v| v + r));
                    }
                }
            }
        }
        part.center = std::array::from_fn(|i| (lo[i] + hi[i]) / 2.0);
        let half = (0..3).map(|i| (hi[i] - lo[i]) / 2.0).fold(0.0, f64::max);
        part.fit = if half > HALF_RANGE { HALF_RANGE / half } else { 1.0 };
    }

    // ---- 3. 子 tick 网格上的部件变换 + 整 tick 材质原值 ----
    let np = parts.len();
    let mut grid: Vec<Vec<Option<(Pose, M4)>>> = vec![Vec::with_capacity(samples + 1); np];
    let mut raw: Vec<Vec<Option<Vec<Option<ElMat>>>>> = vec![Vec::with_capacity(duration as usize + 1); np];
    let mut frames_at: Vec<Vec<u32>> = Vec::with_capacity(duration as usize + 1);
    let (mut max_shear, mut mirrored) = (0.0f64, false);
    let mut range_err = None;
    for k in 0..=samples {
        let pose = sampler.pose(k as f64 / n as f64);
        let on_tick = k % n == 0;
        if on_tick {
            frames_at.push(pose.as_ref().map(|p| p.texture_frames.iter().map(|f| f.frame).collect()).unwrap_or_default());
        }
        for (pi, part) in parts.iter().enumerate() {
            let mats: Option<Vec<Option<ElMat>>> = pose.as_ref().map(|ps| part.els.iter().map(|pe| el_mat(&model, ps, pe.el)).collect());
            let visible = mats.as_ref().is_some_and(|m| m.iter().any(Option::is_some));
            // 部件框架只取决于骨骼矩阵：不可见时也有定义（作为插值目标的自然延续），显示与否由整 tick 的状态决定
            let entry = pose.as_ref().map(|ps| {
                let f = part.frame(&model, ps);
                let m = part.entity_matrix(&layer_m, &f);
                let (xp, residual) = decompose(&m);
                if visible {
                    if det3(&f) < 0.0 {
                        mirrored = true;
                    }
                    max_shear = max_shear.max(residual);
                    for i in 0..3 {
                        if xp.t[i].abs() > MAX_LOCAL || xp.s[i].abs() > 64.0 {
                            range_err.get_or_insert(format!("{}@{:.3}: translation {:?} / scale {:?}", part.name, k as f64 / n as f64, xp.t, xp.s));
                        }
                    }
                }
                (xp, m)
            });
            grid[pi].push(entry);
            if on_tick {
                raw[pi].push(mats);
            }
        }
    }
    // 缩放为 0 时旋转不定：沿用相邻非退化样本的朝向，避免无意义的旋转跳变
    let degenerate = |p: &Pose| p.s.iter().any(|s| s.abs() < 1e-6);
    for g in &mut grid {
        let Some(first_valid) = g.iter().position(|e| e.as_ref().is_some_and(|e| !degenerate(&e.0))) else { continue };
        let lead_q = g[first_valid].unwrap().0.q;
        let mut last_q = lead_q;
        for (k, e) in g.iter_mut().enumerate() {
            let Some(e) = e else { continue };
            if !degenerate(&e.0) {
                last_q = e.0.q;
            } else {
                e.0.q = if k < first_valid { lead_q } else { last_q };
            }
        }
    }

    // 子 tick 内的突变（阶跃关键帧、导演状态切换落在小数 tick）：插件只能在整 tick 瞬切，
    // 突变后到下一个整 tick 之前保持突变前的值，时刻误差计入 maxSubtickTiming（不计入插值误差）
    let frame_m = |part: &Part, x: f64| sampler.pose(x).map(|ps| part.entity_matrix(&layer_m, &part.frame(&model, &ps)));
    let mut holds: Vec<Vec<(f64, u32, (Pose, M4))>> = vec![Vec::new(); np];
    let mut jump_lag: f64 = 0.0;
    for (pi, part) in parts.iter().enumerate() {
        let g = grid[pi].clone();
        let step = |k: usize| match (k.checked_sub(1).and_then(|j| g[j]), g.get(k).copied().flatten()) {
            (Some(a), Some(b)) => point_error(&a.1, &b.1),
            _ => 0.0,
        };
        let mut k = 1;
        while k <= samples {
            let d = step(k);
            if k % n == 0 || d < 0.01 || d < 3.0 * step(k - 1).max(if k < samples { step(k + 1) } else { 0.0 }) {
                k += 1;
                continue;
            }
            let (mut lo, mut hi) = ((k - 1) as f64 / n as f64, k as f64 / n as f64);
            let (mut ma, mut mb) = (g[k - 1].unwrap().1, g[k].unwrap().1);
            for _ in 0..24 {
                let mid = 0.5 * (lo + hi);
                let Some(m) = frame_m(part, mid) else { break };
                if point_error(&ma, &m) >= point_error(&m, &mb) {
                    hi = mid;
                    mb = m;
                } else {
                    lo = mid;
                    ma = m;
                }
            }
            if point_error(&ma, &mb) < 0.005 {
                k += 1;
                continue;
            }
            let until = (k / n + 1) as u32;
            let (mut held, _) = decompose(&ma);
            if degenerate(&held) {
                held.q = g[k - 1].unwrap().0.q;
            }
            holds[pi].push((hi, until, (held, ma)));
            jump_lag = jump_lag.max(until as f64 - hi);
            for j in k..(until as usize * n).min(samples + 1) {
                if grid[pi][j].is_some() {
                    grid[pi][j] = Some((held, ma));
                }
            }
            k = until as usize * n + 1;
        }
    }

    // ---- 4. 材质量化：在模型数预算内取最细的粒度 ----
    // 几何相同的部件（如环绕排列的同形晶片）生成的模型按内容去重，预算按去重后计
    let sigs: Vec<String> = parts.iter().map(|part| geometry_signature(&model, part)).collect();
    let count = |q: &Quant| -> usize {
        let mut set = BTreeSet::new();
        for (pi, part) in parts.iter().enumerate() {
            for t in 0..=duration as usize {
                if let Some(Some(r)) = raw[pi].get(t) {
                    if let Some(key) = quantize(part, &model, r, &frames_at[t], q) {
                        set.insert((&sigs[pi], key));
                    }
                }
            }
        }
        set.len() + 1
    };
    let mut lv = [0usize; 3];
    let quant_of = |lv: &[usize; 3]| Quant { so: OPACITY_STEPS[lv[0]], sc: COLOR_STEPS[lv[1]], su: UV_STEPS[lv[2]] };
    let finest = count(&quant_of(&lv));
    let mut used = finest;
    while used > budget {
        let mut best: Option<([usize; 3], usize)> = None;
        for d in 0..3 {
            let max = [OPACITY_STEPS.len(), COLOR_STEPS.len(), UV_STEPS.len()][d] - 1;
            if lv[d] >= max {
                continue;
            }
            let mut c = lv;
            c[d] += 1;
            let k = count(&quant_of(&c));
            if k < used && best.map_or(true, |b| k < b.1) {
                best = Some((c, k));
            }
        }
        match best {
            Some((c, k)) => {
                lv = c;
                used = k;
            }
            None => break,
        }
    }
    let quant = quant_of(&lv);
    if used > budget {
        iss.err(
            "limit_exceeded",
            p.clone(),
            format!("model 分层在最粗量化下仍需 {used} 个物品模型，超过本层可用预算 {budget}（播放文件 models 上限 1024，减去其他内容已用）"),
        );
        return None;
    }

    // ---- 5. 实例 / 换模型 / 变换段 ----
    let ns = &src.namespace;
    let dir_seg = format!("{}/layer_{}", src.id, layer.index);
    let mut files = Files::new();
    let mut infos: Vec<ModelInfo> = Vec::new();
    let mut variant_key: BTreeMap<(usize, Key), String> = BTreeMap::new();
    let mut item_models: BTreeSet<String> = BTreeSet::new();
    let mut textures_out = 0usize;
    let empty_key = format!("{ns}:{dir_seg}/empty");
    let mut empty_used = false;
    let mut entities = Vec::new();
    let mut instances_json = Vec::new();
    let mut total = Err3::default();
    let mut start_lag = Err3::default();
    let mut corner_err: f64 = 0.0;
    let mut subtick: f64 = jump_lag;
    let mut ops_count = 0usize;
    let (mut any_opacity, mut any_color, mut any_uv, mut any_seq, mut any_vis, mut any_additive, mut any_fb) = (false, false, false, false, false, false, false);
    let mut interp_frames = BTreeSet::new();
    let mut put_variant = |pi: usize, key: &Key, files: &mut Files, infos: &mut Vec<ModelInfo>| -> String {
        if let Some(k) = variant_key.get(&(pi, key.clone())) {
            return k.clone();
        }
        let part = &parts[pi];
        let Some(v) = build_variant(&model, part, key, &quant) else {
            return String::new();
        };
        let th = &hex(&sha256(&v.png))[..16];
        let tex_loc = format!("{ns}:item/{dir_seg}/t{th}");
        files.insert(format!("assets/{ns}/textures/item/{dir_seg}/t{th}.png"), v.png.clone());
        let mut mj = v.model.clone();
        mj["textures"] = json!({ "0": tex_loc, "particle": tex_loc });
        let mbytes = pretty(&mj);
        let mh = &hex(&sha256(&mbytes))[..16];
        files.insert(format!("assets/{ns}/models/item/{dir_seg}/v{mh}.json"), mbytes);
        files.insert(
            format!("assets/{ns}/items/{dir_seg}/v{mh}.json"),
            pretty(&json!({ "model": { "type": "minecraft:model", "model": format!("{ns}:item/{dir_seg}/v{mh}") } })),
        );
        let key_s = format!("{ns}:{dir_seg}/v{mh}");
        if !infos.iter().any(|i| i.key == key_s) {
            let ok = v.lo.iter().zip(&v.hi).all(|(a, b)| a <= b);
            infos.push(ModelInfo {
                key: key_s.clone(),
                size: if ok { std::array::from_fn(|i| ((v.hi[i] - v.lo[i]) / 16.0).max(1.0 / 64.0)) } else { [1.0; 3] },
                center: if ok { std::array::from_fn(|i| ((v.hi[i] + v.lo[i]) / 2.0 - 8.0) / 16.0) } else { [0.0; 3] },
                color: v.color,
            });
        }
        variant_key.insert((pi, key.clone()), key_s.clone());
        key_s
    };
    // 量化后是否显示（透明度量化到 0 也算隐藏）
    let shown_at = |pi: usize, x: f64| -> bool {
        sampler.pose(x).is_some_and(|ps| {
            let mats: Vec<Option<ElMat>> = parts[pi].els.iter().map(|pe| el_mat(&model, &ps, pe.el)).collect();
            let frames: Vec<u32> = ps.texture_frames.iter().map(|f| f.frame).collect();
            quantize(&parts[pi], &model, &mats, &frames, &quant).is_some()
        })
    };
    let mut spawn_parts = 0usize;
    for (pi, part) in parts.iter().enumerate() {
        let keys: Vec<Option<Key>> = (0..=duration as usize)
            .map(|t| raw[pi][t].as_ref().and_then(|r| quantize(part, &model, r, &frames_at[t], &quant)))
            .collect();
        let Some(spawn) = keys.iter().position(Option::is_some).map(|t| t as u32) else { continue };
        let last = keys.iter().rposition(Option::is_some).unwrap() as u32;
        let end = (last < duration).then_some(last + 1);
        spawn_parts += 1;
        // 换模型
        let mut swaps: Vec<(u32, String)> = Vec::new();
        let first = put_variant(pi, keys[spawn as usize].as_ref().unwrap(), &mut files, &mut infos);
        let mut cur = first.clone();
        item_models.insert(first.clone());
        let mut variants = BTreeSet::new();
        variants.insert(first.clone());
        for t in spawn..=last {
            let want = match &keys[t as usize] {
                Some(k) => {
                    for (pe, ek) in part.els.iter().zip(&k.els) {
                        let Some(ek) = ek else { continue };
                        let full = (1.0 / quant.so).round() as i64;
                        let cfull = (1.0 / quant.sc).round() as i64;
                        any_opacity |= ek[3] < full;
                        any_color |= ek[0..3].iter().any(|&c| c < cfull);
                        any_uv |= ek[4] != 0 || ek[5] != 0;
                        for &slot in &pe.textures {
                            let tx = &model.textures[slot];
                            any_seq |= tx.frames > 1;
                            any_additive |= tx.blend == Blend::Additive;
                            any_fb |= tx.fullbright;
                            if tx.frame_interpolate && tx.frames > 1 {
                                interp_frames.insert(tx.name.clone());
                            }
                        }
                    }
                    if k.els.iter().any(Option::is_none) {
                        any_vis = true;
                    }
                    put_variant(pi, k, &mut files, &mut infos)
                }
                None => {
                    any_vis = true;
                    empty_used = true;
                    empty_key.clone()
                }
            };
            if want.is_empty() {
                continue;
            }
            if want != cur {
                swaps.push((t, want.clone()));
                cur = want.clone();
                item_models.insert(want.clone());
                variants.insert(want);
            }
        }
        // 显隐的精确时刻（整 tick 切换造成的取整误差）
        for t in spawn.max(1)..=last.min(duration) {
            let (a, b) = (keys[t as usize - 1].is_some(), keys[t as usize].is_some());
            if a != b {
                let (mut lo, mut hi) = ((t - 1) as f64, t as f64);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    if shown_at(pi, mid) == b {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                subtick = subtick.max(t as f64 - hi);
            }
        }
        // 变换段
        // 只在交付端确实显示（该 tick 的模型非空）的时刻约束插值与计误差
        let g = &grid[pi];
        let grid_at = |k: usize| if keys.get(k / n).is_some_and(Option::is_some) { g.get(k).copied().flatten() } else { None };
        let any_at = |x: f64| -> Option<(Pose, M4)> {
            if !keys.get(x.max(0.0).floor() as usize).is_some_and(Option::is_some) {
                return None;
            }
            if let Some((_, _, h)) = holds[pi].iter().find(|(tau, until, _)| x > *tau && x < *until as f64) {
                return Some(*h);
            }
            let m = frame_m(part, x)?;
            let (mut xp, _) = decompose(&m);
            if degenerate(&xp) {
                let k = ((x * n as f64).floor().max(0.0) as usize).min(samples);
                if let Some(q) = (0..=k).rev().find_map(|j| g[j].map(|e| e.0.q)).or_else(|| (k..=samples).find_map(|j| g[j].map(|e| e.0.q))) {
                    xp.q = q;
                }
            }
            Some((xp, m))
        };
        let tb = bake_track(&TrackSource { spawn, end, duration, n, grid: &grid_at, at: &any_at, left_limit: true });
        // 部件包围盒角点误差（方块，世界空间）
        let corners: Vec<[f64; 3]> = {
            let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for pe in &part.els {
                let pts: Vec<[f64; 3]> = match &pe.geo {
                    Geo::Cube(c) => vec![c.from, c.to],
                    Geo::Polys(ps) => ps
                        .iter()
                        .flat_map(|pg| {
                            let r = pg.pts.iter().map(|q| (q[0] * q[0] + q[1] * q[1]).sqrt()).fold(0.0, f64::max);
                            [pg.o.map(|v| v - r), pg.o.map(|v| v + r)]
                        })
                        .collect(),
                };
                for p in pts {
                    for i in 0..3 {
                        lo[i] = lo[i].min(p[i]);
                        hi[i] = hi[i].max(p[i]);
                    }
                }
            }
            (0..8)
                .map(|c| {
                    let x = [if c & 1 == 0 { lo[0] } else { hi[0] }, if c & 2 == 0 { lo[1] } else { hi[1] }, if c & 4 == 0 { lo[2] } else { hi[2] }];
                    let qv = part.q(x);
                    // 插件端模型空间：Ry180 · (q/16 − 0.5)
                    let v = [(qv[0] - 8.0) / 16.0, (qv[1] - 8.0) / 16.0, (qv[2] - 8.0) / 16.0];
                    [-v[0], v[1], -v[2]]
                })
                .collect()
        };
        let hi_k = end.map(|e| e as usize * n - 1).unwrap_or(samples);
        let mut part_corner: f64 = 0.0;
        for k in spawn as usize * n..=hi_k {
            if let Some((_, m)) = grid_at(k) {
                let sim = pose_matrix(&crate::itemfx_export::replay_segments(tb.spawn_pose, spawn, &tb.segs, k as f64 / n as f64));
                for c in &corners {
                    let (a, b) = (apply(&sim, *c), apply(&m, *c));
                    part_corner = part_corner.max(dot3(sub3(a, b), sub3(a, b)).sqrt());
                }
            }
        }
        corner_err = corner_err.max(part_corner);
        total = total.max(tb.err);
        start_lag = start_lag.max(tb.lag);
        ops_count += tb.segs.len() + swaps.len() + 1 + end.is_some() as usize;
        let brightness = part.fullbright.then_some(15u8);
        let fxp_id = unique_id(&format!("{lp}_{}", part.name), taken);
        instances_json.push(json!({
            "id": fxp_id, "part": part.name,
            "bones": part.bones.iter().map(|&b| model.bones[b].name.clone()).collect::<Vec<_>>(),
            "anchorBone": part.anchor.map(|b| model.bones[b].name.clone()),
            "rotatedElement": part.rotated.map(|(e, _)| model.elements[e].name.clone()),
            "elements": part.els.iter().map(|pe| model.elements[pe.el].name.clone()).collect::<Vec<_>>(),
            "fit": round6(part.fit),
            "spawnTick": spawn, "despawnTick": end, "exportedBrightness": brightness,
            "modelSwaps": swaps.len(), "variants": variants.len(), "transformSegments": tb.segs.len(),
            "maxError": output_error(tb.err), "maxCornerError": round6(part_corner),
        }));
        let ent = EntitySrc {
            id: fxp_id,
            model: first,
            spawn,
            despawn: end.unwrap_or(duration),
            despawn_explicit: end.is_some(),
            billboard: "fixed".into(),
            brightness,
            view_range: 1.0,
            keyframes: Vec::new(),
            swaps,
            pointer: p.clone(),
            layer: Some(layer.index),
        };
        let bake = BakeResult {
            spawn: Some(output_pose(tb.spawn_pose)),
            segments: tb.segs.into_iter().map(|mut seg| {
                seg.to = output_pose(seg.to);
                seg
            }).collect(),
            max_t: tb.err.t,
            max_s: tb.err.s,
            max_r: tb.err.r,
            lag_t: tb.lag.t,
            lag_r: tb.lag.r,
            rotation_split: false,
            start_delay: !tb.lag.small(),
        };
        entities.push((ent, bake));
    }
    if let Some(e) = range_err {
        iss.err("out_of_range", p.clone(), format!("导出后的部件变换超出插件范围（平移 ±{MAX_LOCAL} 格、缩放 ±64）：{e}"));
    }
    if entities.len() > entity_budget {
        iss.err(
            "limit_exceeded",
            p.clone(),
            format!("model 分层需要 {} 个部件实体，本源只剩 {entity_budget} 个（插件上限 {MAX_PLAYBACK_ENTITIES}）", entities.len()),
        );
    }
    if !iss.ok() {
        return None;
    }
    if empty_used {
        files.insert(format!("assets/{ns}/models/item/{dir_seg}/empty.json"), pretty(&json!({ "elements": [] })));
        files.insert(
            format!("assets/{ns}/items/{dir_seg}/empty.json"),
            pretty(&json!({ "model": { "type": "minecraft:model", "model": format!("{ns}:item/{dir_seg}/empty") } })),
        );
        item_models.insert(empty_key.clone());
        infos.push(ModelInfo { key: empty_key.clone(), size: [0.0; 3], center: [0.0; 3], color: [0.0; 3] });
    }
    textures_out += files.keys().filter(|k| k.ends_with(".png")).count();
    entities.sort_by(|a, b| a.0.spawn.cmp(&b.0.spawn).then(a.0.id.cmp(&b.0.id)));

    // ---- 6. 能力登记（指针都在本层下）----
    let mut add = |f: &str, sub: &str| occs.push(Occurrence::new(f, format!("{p}{sub}")));
    if !entities.is_empty() {
        add("entity.item_display", "");
        add("model.pose", "/model");
    }
    if entities.iter().any(|(e, _)| !e.swaps.is_empty()) {
        add("entity.model_swap", "/model");
    }
    if split_rot {
        add("model.part_split", "/model");
    }
    if any_vis {
        add("model.visibility", "/model");
    }
    if any_seq {
        add("model.texture_sequence", "/model");
    }
    if !start_lag.small() {
        add("entity.interpolation_start", "/model");
        add("model.spawn_lag", "/model");
    }
    if any_opacity {
        add("model.opacity", "/model");
    }
    if any_color {
        add("model.color", "/model");
    }
    if any_uv {
        add("model.uv_scroll", "/model");
    }
    if any_additive {
        add("model.additive", "/model");
    }
    if any_fb {
        add("model.fullbright", "/model");
    }
    if mesh_faces > 0 {
        add("model.mesh_faces", "/model");
    }
    if !interp_frames.is_empty() {
        add("model.frame_interpolation", "/model");
    }
    if cube_double {
        add("model.double_sided", "/model");
    }
    if mirrored {
        add("model.mirror", "/model");
    }
    if max_shear > 1e-4 {
        add("model.shear", "/model");
    }
    if subtick > 1e-6 {
        add("timing.subtick", "/timeScale");
    }
    if cue_keyframes > 0 {
        add("model.cues", match spec.driver {
            ModelDriver::Play(_) => "/play",
            ModelDriver::PrismWard { .. } => "/director",
        });
    }
    if entities.is_empty() {
        iss.warn("layer_empty", p.clone(), format!("分层 `{}` 在场景时长 {duration} tick 内没有任何可见部件", layer.id));
    }
    let models_total = item_models.len();
    let stats = json!({
        "entityInstances": entities.len(),
        "ops": ops_count,
        "itemModels": item_models,
        "parts": spawn_parts,
        "partsPlanned": parts.len(),
        "textures": textures_out,
        "meshFaces": mesh_faces,
        "maxMeshPlanarity": round6(planarity),
        "resourceFiles": files.keys().collect::<Vec<_>>(),
        "subsamplesPerTick": n,
        "maxError": output_error(total),
        "maxCornerError": round6(corner_err),
        "maxStartLag": output_error(start_lag),
        "maxSubtickTiming": round6(subtick),
        "maxShear": round6(max_shear),
        "quantization": {
            "opacityStep": round6(quant.so), "colorStep": round6(quant.sc), "uvStepPixels": quant.su,
            "modelBudget": budget, "modelsAtFinest": finest, "modelsPlanned": used, "modelsWritten": models_total,
        },
        "cueKeyframes": cue_keyframes,
        "frameInterpolationIgnored": interp_frames,
        "instances": instances_json,
        "modelWarnings": warnings,
    });
    Some(LayerExport { layer: layer.index, files, infos, entities, stats })
}
