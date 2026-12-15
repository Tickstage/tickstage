//! 出片：分镜/机位 → 逐帧渲染 → HUD → MP4 + 封面 + 关键帧 + 联系表 + 可追溯 JSON 报告。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use studio_render::{ExtFrame, Frame, Image, VideoCodec, VideoEncoder, VideoOptions};

use crate::camera::{first_person_view, fp_hides_self, key_moments, occluded_by_world, Cam, CameraPath, KeyMoment, Planner, Shot, World};
use crate::fx::FxOut;
use crate::hud::Canvas;
use crate::math::{self, vnoise, V3};
use crate::scene::{project, FrameInfo, FrameOpts, Gpu, Prepared};
use crate::shot::{timecode, ShotDoc, TimeMap};

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 一个镜头请求解析后的完整计划（不含像素）。纯函数，可单独测试。
pub struct Job {
    pub shot: ShotDoc,
    pub from: f64,
    pub to: f64,
    pub path: CameraPath,
    pub time: TimeMap,
    pub aspect: f32,
    /// 整场回放的关键时刻（击倒簇）。auto 机位据此预留镜头；任何机位都按它统计实际覆盖率。
    pub keys: Vec<KeyMoment>,
}

impl Job {
    pub fn plan(p: &Prepared, shot: ShotDoc) -> Job {
        let end = p.ix.duration();
        let late_drama = p.ix.events().iter().rev().take_while(|e| e.tick >= end - 30.0).any(|e| matches!(e.kind.as_str(), "death" | "phase"));
        let tail = shot.tail_ticks.unwrap_or(if late_drama { 48.0 } else { 0.0 }).max(0.0);
        let dur = end + tail;
        let (from, to) = shot.range.map(|r| (r.from_tick.max(0.0), r.to_tick.min(dur))).unwrap_or((0.0, dur));
        let aspect = shot.output.width as f32 / shot.output.height.max(1) as f32;
        let w = p.world();
        let planner = Planner { w: &w, aspect };
        // 机位路径总在整段回放上规划，时间片只是截取：同一 tick 的机位与区间无关。
        let keys_on = shot.camera.key_moments.unwrap_or(true);
        let mut shots = if shot.camera.mode == "auto" { planner.plan_auto_with(0.0, dur, keys_on) } else { vec![planner.plan_manual(&shot.camera, 0.0, dur)] };
        for seg in &shot.segments {
            let manual = {
                let mut s = planner.plan_manual(&seg.camera, seg.from_tick, seg.to_tick);
                s.start = seg.from_tick;
                s.end = seg.to_tick;
                s
            };
            let mut out: Vec<Shot> = Vec::new();
            for s in shots.drain(..) {
                if s.end <= seg.from_tick || s.start >= seg.to_tick {
                    out.push(s);
                    continue;
                }
                if s.start < seg.from_tick {
                    let mut a = s.clone();
                    a.end = seg.from_tick;
                    out.push(a);
                }
                if s.end > seg.to_tick {
                    let mut b = s.clone();
                    b.start = seg.to_tick;
                    b.cut = true;
                    out.push(b);
                }
            }
            out.push(manual);
            out.sort_by(|a, b| a.start.total_cmp(&b.start));
            shots = out;
        }
        let stiffness = shot.camera.stiffness.unwrap_or(3.6);
        let path = CameraPath::build(&w, shots, 0.0, dur, aspect, stiffness);
        let hints: Vec<_> = if shot.auto_slowmo { p.fx.slow.iter().filter(|h| h.tick >= from && h.tick <= to).cloned().collect() } else { vec![] };
        let time = TimeMap::build(from, to, shot.output.fps, p.ix.tick_rate(), &shot.speed, &hints);
        let keys = key_moments(&w);
        Job { shot, from, to, path, time, aspect, keys }
    }

    /// 某 tick 的最终机位（平滑 + 事件驱动的镜头抖动）。
    pub fn camera_at(&self, p: &Prepared, t: f64, shake: f32) -> Cam {
        let mut c = self.path.at(t);
        if shake > 0.001 {
            let s = shake.min(0.6);
            let n = |k: u64| vnoise(k, t as f32 * 1.7) * s;
            let off = [n(11), n(23) * 0.7, n(37)];
            c.eye = math::add(c.eye, off);
            c.target = math::add(c.target, math::mul(off, 0.6));
        }
        let _ = p;
        c
    }

    pub fn fp_actor(&self, p: &Prepared, t: f64) -> Option<usize> {
        let (_, s) = self.path.shot_at(t)?;
        let spec = s.spec.as_ref()?;
        fp_hides_self(&p.world(), spec, t).then(|| spec.actor.as_deref().and_then(|a| p.ix.actor(a))).flatten()
    }

    /// 关键时刻的实际覆盖率（纯 CPU，按最终机位逐帧检查，不看镜头自选的主体）。
    ///
    /// 只有至少一次击倒落在 `[from, to]` 内的簇才判定并计入分母（`moments`）。判定时，在
    /// `[tick - 提前量, last + 停留] ∩ [from, to]` 的输出帧上，检查区间内击倒涉及的必须入画角色（受害者 + 就近仍在场的来源）
    /// 是否：中心在画内、投影不过小、视线没被地形或无关角色挡住。区间外的击倒只列出，不影响判定。
    /// 击倒全在区间外、仅提前量或停留与区间相交的簇放进 `context`，统计照出但不判定。
    pub fn key_coverage(&self, p: &Prepared) -> KeyCoverage {
        let w = p.world();
        let in_range = |t: f64| t >= self.from - 1e-9 && t <= self.to + 1e-9;
        let mut cov = KeyCoverage { moments: Vec::new(), passed: 0, at_event_ok: 0, diags: Vec::new(), context: Vec::new(), notes: Vec::new() };
        for m in self.keys.iter().filter(|m| m.end >= self.from && m.start <= self.to) {
            let involved: Vec<usize> = m.cast_ix.iter().chain(&m.context_ix).copied().collect();
            let falls_in = m.falls.iter().filter(|f| in_range(f.tick)).count();
            let judged = falls_in > 0;
            // 判定只要求区间内击倒的受害者 / 来源同框；上下文簇沿用整簇 cast 做参考统计。
            let need: Vec<usize> = if judged {
                m.cast_ix.iter().copied().filter(|&a| m.falls.iter().any(|f| in_range(f.tick) && (f.victim_ix == a || f.by_ix == Some(a)))).collect()
            } else {
                m.cast_ix.clone()
            };
            let (mut lead_n, mut lead_ok, mut hold_n, mut hold_ok, mut all_n, mut all_ok, mut cropped) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
            let mut per: Vec<(u32, u32)> = vec![(0, 0); m.cast_ix.len()];
            let (mut ctx_n, mut ctx_ok) = (0u32, 0u32);
            for &t in &self.time.ticks {
                if t < m.start - 1e-9 || t > m.end + 1e-9 {
                    continue;
                }
                let cam = self.camera_at(p, t, 0.0);
                let mut every = true;
                let mut any_cast = false;
                for (k, &a) in m.cast_ix.iter().enumerate() {
                    let Some(sv) = screen_check(&w, &cam, self.aspect, a, t, &involved) else { continue };
                    per[k].0 += 1;
                    per[k].1 += sv.visible as u32;
                    if need.contains(&a) {
                        any_cast = true;
                        every &= sv.visible;
                        cropped += (sv.visible && !sv.whole) as u32;
                    }
                }
                for &a in &m.context_ix {
                    if let Some(sv) = screen_check(&w, &cam, self.aspect, a, t, &involved) {
                        ctx_n += 1;
                        ctx_ok += sv.visible as u32;
                    }
                }
                if !any_cast {
                    continue;
                }
                all_n += 1;
                all_ok += every as u32;
                if t < m.tick - 1e-9 {
                    lead_n += 1;
                    lead_ok += every as u32;
                } else if t > m.last + 1e-9 {
                    hold_n += 1;
                    hold_ok += every as u32;
                }
            }
            // 击倒当帧：每次击倒落在 tick ≥ 击倒 tick 的第一帧。
            // outOfRange = 拍摄区间外（不计）；unsampled = 区间内却没有输出帧（不算通过）；missed = 有帧但没拍到（真实漏拍）。
            let mut at_event = Vec::new();
            let (mut seen_n, mut missed_n, mut unsampled_n) = (0usize, 0usize, 0usize);
            let mut missing_ids: Vec<String> = Vec::new();
            for f in &m.falls {
                if !in_range(f.tick) {
                    at_event.push(json!({"victim": f.victim, "by": f.by, "tick": f.tick, "frame": null, "status": "outOfRange", "counted": false}));
                    continue;
                }
                let Some(fi) = self.time.frame_of(f.tick) else {
                    unsampled_n += 1;
                    at_event.push(json!({"victim": f.victim, "by": f.by, "tick": f.tick, "frame": null, "status": "unsampled", "counted": true}));
                    continue;
                };
                let t = self.time.ticks[fi];
                let cam = self.camera_at(p, t, 0.0);
                let mut need = vec![f.victim_ix];
                need.extend(f.by_ix.filter(|b| m.cast_ix.contains(b)));
                let mut seen = Vec::new();
                let mut missing = Vec::new();
                for &a in &need {
                    let id = p.ix.actors()[a].id.clone();
                    if screen_check(&w, &cam, self.aspect, a, t, &involved).is_some_and(|s| s.visible) {
                        seen.push(id);
                    } else {
                        missing.push(id);
                    }
                }
                if missing.is_empty() {
                    seen_n += 1;
                } else {
                    missed_n += 1;
                    missing_ids.extend(missing.iter().filter(|id| !missing_ids.contains(id)).cloned().collect::<Vec<_>>());
                }
                at_event.push(json!({"victim": f.victim, "by": f.by, "tick": f.tick, "frame": fi, "frameTick": t, "visible": seen, "missing": missing, "status": if missing.is_empty() { "seen" } else { "missed" }, "counted": true}));
            }
            let ratio = |ok: u32, n: u32| if n > 0 { Some(ok as f64 / n as f64) } else { None };
            let lead_trunc = m.start < self.from - 1e-9;
            let hold_trunc = m.end > self.to + 1e-9;
            let lead_r = ratio(lead_ok, lead_n);
            let hold_r = ratio(hold_ok, hold_n);
            let segs_ok = lead_r.is_none_or(|r| r >= 0.8) && hold_r.is_none_or(|r| r >= 0.8);
            let pass = judged && missed_n == 0 && unsampled_n == 0 && segs_ok;
            let status = match () {
                _ if !judged => "context",
                _ if pass => "pass",
                _ if missed_n > 0 || !segs_ok => "missed",
                _ => "unsampled",
            };
            let label = format!("T{}", m.tick);
            let overlap = (m.start.max(self.from), m.end.min(self.to));
            let entry = json!({
                "tick": m.tick, "last": m.last, "falls": m.falls, "cast": m.cast, "context": m.context,
                "window": [m.start, m.end], "lead": m.lead(), "hold": m.hold(),
                "truncated": {"lead": lead_trunc, "hold": hold_trunc},
                "frames": all_n, "allCastVisible": ratio(all_ok, all_n), "leadAllVisible": lead_r, "holdAllVisible": hold_r,
                "castVisible": m.cast.iter().zip(&per).map(|(id, (n, ok))| (id.clone(), json!(ratio(*ok, *n)))).collect::<serde_json::Map<_, _>>(),
                "contextVisible": ratio(ctx_ok, ctx_n), "croppedCastFrames": cropped,
                "atEvent": at_event, "pass": if judged { json!(pass) } else { Value::Null },
                "scope": if !judged { "context" } else if falls_in < m.falls.len() { "partial" } else { "inRange" },
                "status": status, "fallsInRange": falls_in, "required": need.iter().map(|&a| p.ix.actors()[a].id.clone()).collect::<Vec<_>>(),
                "rangeOverlap": [overlap.0, overlap.1], "leadFrames": lead_n, "holdFrames": hold_n,
            });
            if !judged {
                let part = if m.falls.iter().all(|f| f.tick < self.from) {
                    "停留段"
                } else if m.falls.iter().all(|f| f.tick > self.to) {
                    "提前量段"
                } else {
                    "簇内击倒间隙"
                };
                cov.notes.push((
                    "keyMoment.outOfRange",
                    label,
                    format!("击倒全在区间 [{}, {}] 外，只有{} T{}–T{} 落入区间；作为上下文列入 keyMomentsContext，不计入覆盖率", self.from, self.to, part, overlap.0, overlap.1),
                ));
                cov.context.push(entry);
                continue;
            }
            if falls_in < m.falls.len() {
                cov.notes.push(("keyMoment.partial", label.clone(), format!("簇内 {} 次击倒在区间外，只按区间内 {} 次判定（必须同框：{}）", m.falls.len() - falls_in, falls_in, entry["required"])));
            }
            if hold_trunc {
                cov.diags.push(("keyMoment.holdTruncated", label.clone(), format!("击倒后停留需到 T{}，range.toTick={} 截掉了 {:.0} tick", m.end, self.to, m.end - self.to)));
            }
            if lead_trunc {
                cov.diags.push(("keyMoment.leadTruncated", label.clone(), format!("击倒提前量需从 T{} 开始，range.fromTick={} 截掉了 {:.0} tick", m.start, self.from, self.from - m.start)));
            }
            if unsampled_n > 0 {
                cov.diags.push(("keyMoment.unsampled", label.clone(), format!("{unsampled_n} 次区间内击倒没有对应输出帧，无法核对，不算通过")));
            }
            if missed_n > 0 || !segs_ok {
                let ev = if missed_n > 0 { format!("{seen_n}/{} 全部可见（缺 {}）", seen_n + missed_n, missing_ids.join(", ")) } else { "全部可见".to_string() };
                cov.diags.push(("keyMoment.coverage", label.clone(), format!("关键角色同框不足：击倒当帧 {ev}，提前量 {}，停留 {}", fmt_ratio(lead_r), fmt_ratio(hold_r))));
            }
            cov.passed += pass as usize;
            cov.at_event_ok += (missed_n == 0 && unsampled_n == 0) as usize;
            cov.moments.push(entry);
        }
        if cov.moments.is_empty() {
            cov.notes.push(("keyMoment.none", String::new(), format!("区间 [{}, {}] 内没有击倒，关键覆盖不作判定（verdict = empty，不等于通过）", self.from, self.to)));
        }
        cov
    }

    /// 所有带权重（≥ 0.6）的区间内事件：参与者（actor / target）在事件帧上是否真的入画。
    pub fn event_coverage(&self, p: &Prepared) -> Value {
        let w = p.world();
        let (mut n, mut all, mut any) = (0u32, 0u32, 0u32);
        let mut missed = Vec::new();
        for (ei, e) in p.ix.events().iter().enumerate() {
            if e.tick < self.from - 1e-9 || e.tick > self.to + 1e-9 || p.vis.weight(e) < 0.6 {
                continue;
            }
            let Some(fi) = self.time.frame_of(e.tick) else { continue };
            let t = self.time.ticks[fi];
            let who: Vec<usize> = [e.actor.as_deref(), e.target.as_deref()].into_iter().flatten().filter_map(|a| p.ix.actor(a)).collect();
            if who.is_empty() {
                continue;
            }
            let cam = self.camera_at(p, t, 0.0);
            let vis: Vec<(usize, bool)> = who.iter().filter_map(|&a| screen_check(&w, &cam, self.aspect, a, t, &who).map(|s| (a, s.visible))).collect();
            if vis.is_empty() {
                continue;
            }
            n += 1;
            all += vis.iter().all(|v| v.1) as u32;
            any += vis.iter().any(|v| v.1) as u32;
            if !vis.iter().all(|v| v.1) {
                let lost: Vec<&str> = vis.iter().filter(|v| !v.1).map(|v| p.ix.actors()[v.0].id.as_str()).collect();
                let shot = self.path.shot_at(t).map(|(_, s)| s.reason.clone()).unwrap_or_default();
                missed.push(json!({"event": ei, "tick": e.tick, "type": e.kind, "missing": lost, "shot": shot}));
            }
        }
        json!({"definition": "权重≥0.6 的区间内事件，在事件帧上其 actor/target 是否入画（中心在画内、未被遮挡、投影不过小）", "events": n, "allParticipantsVisible": all, "anyParticipantVisible": any,
               "ratioAll": if n > 0 { all as f64 / n as f64 } else { 1.0 }, "missed": missed})
    }
}

/// 关键时刻覆盖统计。`moments` 只含击倒落在区间内、参与判定的簇（即分母）。
pub struct KeyCoverage {
    pub moments: Vec<Value>,
    pub passed: usize,
    pub at_event_ok: usize,
    /// 需要处理的问题（报告里记为 warn）。
    pub diags: Vec<(&'static str, String, String)>,
    /// 击倒全在区间外、只有提前量 / 停留与区间相交的簇：只供查看，不判定。
    pub context: Vec<Value>,
    /// 说明性诊断（报告里记为 info）。
    pub notes: Vec<(&'static str, String, String)>,
}

impl KeyCoverage {
    /// `pass` / `fail`；区间内没有击倒时为 `empty`（不是通过）。
    pub fn verdict(&self) -> &'static str {
        match () {
            _ if self.moments.is_empty() => "empty",
            _ if self.passed == self.moments.len() => "pass",
            _ => "fail",
        }
    }

    pub fn summary(&self) -> Value {
        let count = |s: &str| self.moments.iter().filter(|m| m["status"] == s).count();
        json!({
            "definition": "关键时刻 = 非召唤单位的 death 事件按 8 tick 聚簇；只有击倒落在 range 内的簇计入 moments 并判定，击倒全在区间外的簇列入 keyMomentsContext（context 计数），不判定。必须入画 = 区间内击倒的受害者 + 就近仍在场的来源；可见 = 中心在画内、投影半径 ≥ 0.015、视线不被地形或无关角色挡住。pass = 区间内每次击倒当帧有帧且全部可见，且提前量 / 停留段落在区间内的帧各 ≥ 80% 全部可见（被截掉的部分不计）",
            "moments": self.moments.len(), "passed": self.passed, "atEventAllVisible": self.at_event_ok,
            "missed": count("missed"), "unsampled": count("unsampled"), "context": self.context.len(), "verdict": self.verdict(),
        })
    }
}

fn fmt_ratio(r: Option<f64>) -> String {
    r.map(|r| format!("{:.0}%", r * 100.0)).unwrap_or_else(|| "无帧".into())
}

/// 单角色在某机位下的可见性。
#[derive(Debug, Clone, Copy)]
pub struct ScreenCheck {
    pub visible: bool,
    /// 包围球整个落在画内（没被画框裁掉）。
    pub whole: bool,
}

/// 角色 `a` 在机位 `cam` 下是否看得见。不在场（未登场 / 已移除）返回 None。
pub fn screen_check(w: &World, cam: &Cam, aspect: f32, a: usize, t: f64, involved: &[usize]) -> Option<ScreenCheck> {
    let v = w.view(a, t)?;
    let Some(q) = project(cam, aspect, v.center) else { return Some(ScreenCheck { visible: false, whole: false }) };
    let tv = (cam.fov.to_radians() * 0.5).tan();
    let ry = v.radius / (q[2] * tv);
    let rx = ry / aspect;
    let on = q[0].abs() <= 1.0 && q[1].abs() <= 1.0 && ry >= 0.015;
    let whole = q[0].abs() + rx <= 1.02 && q[1].abs() + ry <= 1.02;
    let clear = !occluded_by_world(w, cam.eye, v.center, involved, t);
    Some(ScreenCheck { visible: on && clear, whole })
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShotStats {
    pub frames: u32,
    pub subject_checks: u32,
    pub subject_visible: u32,
    pub primary_checks: u32,
    pub primary_visible: u32,
    pub blank_frames: u32,
    pub min_primary_screen: f32,
    pub max_primary_screen: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameDiag {
    pub blank: bool,
    pub luma_std: f32,
    pub subjects: u32,
    pub visible: u32,
    pub primary_visible: Option<bool>,
    pub primary_screen: Option<f32>,
}

/// 单帧渲染（含 HUD）。供视频循环与测试共用。
pub struct Renderer<'p> {
    pub p: &'p Prepared,
    pub gpu: Gpu,
    frame: Frame,
    ext: ExtFrame,
    fx: FxOut,
    pub img: Image,
}

impl<'p> Renderer<'p> {
    pub fn new(p: &'p Prepared, width: u32, height: u32) -> Result<Self, String> {
        Ok(Renderer { p, gpu: Gpu::new(width, height)?, frame: Frame::default(), ext: ExtFrame::default(), fx: FxOut::default(), img: Image::default() })
    }

    pub fn render(&mut self, job: &Job, t: f64, hud: bool, particles: bool) -> Result<(FrameInfo, FrameDiag), String> {
        let (w, h) = (job.shot.output.width, job.shot.output.height);
        self.gpu.resize(w, h)?;
        // 抖动来自事件基元；先粗算一次（无需几何）。
        let shake = self.shake_at(t);
        let cam = job.camera_at(self.p, t, shake);
        let opts = FrameOpts { particles, fp_actor: job.fp_actor(self.p, t), hp_bars: hud };
        let info = self.p.assemble(&mut self.gpu, t, cam, &opts, &mut self.frame, &mut self.ext, &mut self.fx);
        self.gpu.r.render_ext_into(&self.frame, &self.ext, &mut self.img).map_err(|e| format!("渲染失败：{e}"))?;
        let diag = self.diagnose(job, t, &info);
        if hud {
            self.hud(job, t, &info);
        }
        Ok((info, diag))
    }

    fn shake_at(&self, t: f64) -> f32 {
        let mut s = 0.0;
        for i in self.p.fx.active_at(t) {
            let inst = &self.p.fx.insts[i];
            if inst.kind == "shake" {
                let u = ((t - inst.start) / (inst.end - inst.start).max(1e-3)) as f32;
                s += inst.prim.f("amplitude", 0.25) * (1.0 - u.clamp(0.0, 1.0));
            }
        }
        s
    }

    fn diagnose(&self, job: &Job, t: f64, info: &FrameInfo) -> FrameDiag {
        // 空片检测：亮度标准差。
        let img = &self.img;
        let mut sum = 0.0f64;
        let mut sq = 0.0f64;
        let mut n = 0.0f64;
        let step = 8usize;
        for y in (0..img.height as usize).step_by(step) {
            for x in (0..img.width as usize).step_by(step) {
                let i = (y * img.width as usize + x) * 4;
                let l = (0.2126 * img.data[i] as f64 + 0.7152 * img.data[i + 1] as f64 + 0.0722 * img.data[i + 2] as f64) / 255.0;
                sum += l;
                sq += l * l;
                n += 1.0;
            }
        }
        let mean = sum / n.max(1.0);
        let std = ((sq / n.max(1.0)) - mean * mean).max(0.0).sqrt() as f32;
        let w = self.p.world();
        let (mut subjects, mut visible) = (0u32, 0u32);
        let mut pv = None;
        let mut ps = None;
        if let Some((_, shot)) = job.path.shot_at(t) {
            let fp = job.fp_actor(self.p, t);
            for &s in &shot.subjects {
                if Some(s) == fp {
                    continue;
                }
                let Some(v) = w.view(s, t) else { continue };
                if info.presence.get(&self.p.ix.actors()[s].id).copied().unwrap_or(0.0) < 0.3 {
                    continue;
                }
                subjects += 1;
                let on = project(&info.cam, job.aspect, v.center).is_some_and(|q| q[0].abs() < 1.0 && q[1].abs() < 1.0);
                let clear = !occluded_by_world(&w, info.cam.eye, v.center, &shot.subjects, t);
                let vis = on && clear;
                if vis {
                    visible += 1;
                }
                if Some(s) == shot.primary {
                    pv = Some(vis);
                    if let Some(q) = project(&info.cam, job.aspect, v.center) {
                        let tv = (info.cam.fov.to_radians() * 0.5).tan();
                        ps = Some(v.radius / (q[2] * tv));
                    }
                }
            }
        }
        FrameDiag { blank: std < 0.025, luma_std: std, subjects, visible, primary_visible: pv, primary_screen: ps }
    }

    fn hud(&mut self, job: &Job, t: f64, info: &FrameInfo) {
        let p = self.p;
        let w = p.world();
        let principal = w.principal();
        let mut cv = Canvas::new(&mut self.img);
        let k = cv.k;
        let (cw, ch) = (cv.w(), cv.h());
        let white = [0.96, 0.96, 0.98, 1.0];
        let dim = [0.82, 0.84, 0.9, 0.85];
        // 主敌血条。
        if let Some(b) = principal {
            if let Some(s) = p.ix.sample(b, t).filter(|s| s.present) {
                let def = &p.ix.actors()[b];
                let bw = 520.0 * k;
                let x = (cw - bw) * 0.5;
                let y = 26.0 * k;
                let name = if def.name.is_empty() { def.id.clone() } else { def.name.clone() };
                let (phase, _) = p.ix.phase_of(&def.id, t);
                cv.text(x, y - 16.0 * k, &name, 2.0, white);
                if phase > 0 {
                    let label = p.ix.phase_name(&def.id, t).map(|n| n.to_uppercase()).unwrap_or_else(|| format!("PHASE {phase}"));
                    let lw = cv.text_width(&label, 2.0);
                    cv.text(x + bw - lw, y - 16.0 * k, &label, 2.0, [1.0, 0.85, 0.5, 1.0]);
                }
                let frac = if s.max_hp > 0.0 { s.hp / s.max_hp } else { 0.0 };
                let ghost = p.ix.sample(b, t - 10.0).map(|g| if g.max_hp > 0.0 { g.hp / g.max_hp } else { 0.0 }).unwrap_or(frac);
                let tc = p.tag_color(b);
                cv.bar(x, y, bw, 12.0 * k, frac, ghost, tc);
            }
        }
        // 小队卡片。
        let party: Vec<usize> = (0..p.ix.actors().len())
            .filter(|&i| Some(i) != principal && !w.is_summoned(i) && p.ix.actors()[i].team != principal.map(|b| p.ix.actors()[b].team.as_str()).unwrap_or(""))
            .take(6)
            .collect();
        let mut y = ch - 22.0 * k - party.len() as f32 * 30.0 * k;
        for &a in &party {
            let Some(s) = p.ix.sample(a, t) else { continue };
            let def = &p.ix.actors()[a];
            let tc = p.tag_color(a);
            let x = 22.0 * k;
            let alive = s.alive && s.present;
            let a_mul = if alive { 1.0 } else { 0.5 };
            cv.rect(x, y, 6.0 * k, 22.0 * k, [tc[0], tc[1], tc[2], a_mul]);
            let name = if def.name.is_empty() { def.id.clone() } else { def.name.clone() };
            cv.text(x + 12.0 * k, y, &name, 2.0, [1.0, 1.0, 1.0, a_mul]);
            let role = def.role.to_uppercase();
            cv.text(x + 12.0 * k + cv.text_width(&name, 2.0) + 8.0 * k, y + 3.0 * k, &role, 1.0, [tc[0], tc[1], tc[2], a_mul]);
            let frac = if s.max_hp > 0.0 { s.hp / s.max_hp } else { 0.0 };
            let ghost = p.ix.sample(a, t - 10.0).map(|g| if g.max_hp > 0.0 { g.hp / g.max_hp } else { 0.0 }).unwrap_or(frac);
            cv.bar(x + 12.0 * k, y + 16.0 * k, 170.0 * k, 5.0 * k, frac, ghost, if alive { tc } else { [0.4, 0.4, 0.4] });
            if !alive && s.present {
                cv.text(x + 190.0 * k, y + 12.0 * k, "DOWN", 1.5, [1.0, 0.45, 0.4, 1.0]);
            }
            y += 30.0 * k;
        }
        // 右上：时间码、tick、镜头、速度。
        let frame_rate = job.time.fps as f64;
        let i = job.time.frame_of(t).unwrap_or(0);
        let tc = format!("{}  T{:.1}", timecode(i as f64 / frame_rate), t);
        let tw = cv.text_width(&tc, 2.0);
        cv.text(cw - tw - 20.0 * k, 14.0 * k, &tc, 2.0, white);
        if let Some((si, s)) = job.path.shot_at(t) {
            let mut label = format!("CAM {} #{}", s.kind.to_uppercase().replace('_', " "), si + 1);
            if s.spec.as_ref().filter(|sp| sp.mode == "first_person").and_then(|sp| first_person_view(&w, sp, t)).is_some_and(|f| f.degraded) {
                label.push_str(" > OVER SHOULDER");
            }
            let lw = cv.text_width(&label, 1.5);
            cv.text(cw - lw - 20.0 * k, 34.0 * k, &label, 1.5, dim);
        }
        let rate = job.time.rate_at_frame(i);
        if rate < 0.97 {
            let label = format!("SLOW x{rate:.2}");
            let lw = cv.text_width(&label, 2.0);
            cv.text(cw - lw - 20.0 * k, 50.0 * k, &label, 2.0, [1.0, 0.85, 0.45, 1.0]);
        }
        // 字幕（技能名）。
        let mut caps: BTreeMap<String, f32> = BTreeMap::new();
        for (c, a) in &info.captions {
            let e = caps.entry(c.clone()).or_insert(0.0);
            *e = e.max(*a);
        }
        let mut cy = ch - 96.0 * k;
        for (c, a) in caps.iter().take(2) {
            let s = c.to_uppercase();
            let tw = cv.text_width(&s, 2.5);
            cv.rect((cw - tw) * 0.5 - 10.0 * k, cy - 6.0 * k, tw + 20.0 * k, 28.0 * k, [0.05, 0.05, 0.1, 0.45 * a]);
            cv.text((cw - tw) * 0.5, cy, &s, 2.5, [1.0, 0.95, 0.85, *a]);
            cy -= 34.0 * k;
        }
        draw_key_hud(&mut cv, p, job, t, &info.cam);
        if job.fp_actor(p, t).is_some() {
            let (cx, cyy) = (cw * 0.5, ch * 0.5);
            cv.rect(cx - 7.0 * k, cyy - 1.0 * k, 14.0 * k, 2.0 * k, [1.0, 1.0, 1.0, 0.7]);
            cv.rect(cx - 1.0 * k, cyy - 7.0 * k, 2.0 * k, 14.0 * k, [1.0, 1.0, 1.0, 0.7]);
        }
        if p.is_fixture() {
            let s = "DIRECTOR FIXTURE - NOT COMBAT AI";
            let tw = cv.text_width(s, 1.0);
            cv.text(cw - tw - 14.0 * k, ch - 16.0 * k, s, 1.0, [1.0, 1.0, 1.0, 0.6]);
        } else {
            let seed = match &p.ix.replay.seed {
                serde_json::Value::Null => String::new(),
                v => format!(" SEED {v}"),
            };
            let s = format!("REPLAY {}{seed}", p.ix.replay.id).to_uppercase();
            let tw = cv.text_width(&s, 1.0);
            cv.text(cw - tw - 14.0 * k, ch - 16.0 * k, &s, 1.0, [1.0, 1.0, 1.0, 0.5]);
        }
    }
}

/// 屏幕坐标（像素）与是否在画内；身后的点按方向贴到画框边缘。
fn screen_px(cam: &Cam, aspect: f32, p: V3, cw: f32, ch: f32) -> (f32, f32, bool) {
    if let Some(q) = project(cam, aspect, p) {
        if q[0].abs() <= 0.97 && q[1].abs() <= 0.95 {
            return ((q[0] * 0.5 + 0.5) * cw, (0.5 - q[1] * 0.5) * ch, true);
        }
    }
    let f = math::norm(math::sub(cam.target, cam.eye));
    let r = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
    let u = math::cross(r, f);
    let o = math::sub(p, cam.eye);
    let (mut x, mut y) = (math::dot(o, r), math::dot(o, u));
    if math::dot(o, f) <= 0.05 && x.abs() < 1e-3 {
        x = 1.0;
    }
    let m = (x.abs() / 0.92).max(y.abs() / 0.86).max(1e-6);
    x /= m;
    y /= m;
    ((x * 0.5 + 0.5) * cw, (0.5 - y * 0.5) * ch, false)
}

/// 关键时刻的因果 HUD：左上击倒播报（谁、用什么、打倒了谁；来源已倒下时注明是遗留效果），
/// 画面里给受害者打 KO 标记，遗留效果来源画虚线连到受害者；不在画内的关键角色在画框边缘给方向指示。
fn draw_key_hud(cv: &mut Canvas, p: &Prepared, job: &Job, t: f64, cam: &Cam) {
    let w = p.world();
    let k = cv.k;
    let (cw, ch) = (cv.w(), cv.h());
    let aspect = cw / ch.max(1.0);
    let name = |id: &str| {
        p.ix.actor(id).map(|i| &p.ix.actors()[i]).map(|d| if d.name.is_empty() { d.id.clone() } else { d.name.clone() }).unwrap_or_else(|| id.to_string()).to_uppercase()
    };
    let label = |ab: &Option<String>| ab.as_deref().map(|a| p.vis.ability_label(a).replace('_', " ").to_uppercase()).unwrap_or_else(|| "?".into());
    let red = [1.0, 0.42, 0.38];
    let amber = [1.0, 0.78, 0.35];
    let mut y = 62.0 * k;
    for m in &job.keys {
        // 播报持续到覆盖这次击倒的镜头结束（至少到停留结束 / 击倒后 30 tick）。
        let shot_end = job.path.shot_at(m.tick).filter(|(_, s)| s.spec.is_none() && s.event.is_some_and(|e| m.falls.iter().any(|f| f.event == e))).map(|(_, s)| s.end).unwrap_or(m.end);
        let until = m.end.max(m.last + 30.0).max(shot_end);
        if t < m.tick - 1e-6 || t > until {
            continue;
        }
        let a = (((t - m.tick) as f32) / 2.0 + 0.8).min(1.0) * (((until - t) as f32) / 10.0).clamp(0.0, 1.0).max(if until >= job.to { 1.0 } else { 0.0 });
        let bg = [0.03, 0.03, 0.06, 0.62 * a];
        if m.falls.len() > 1 {
            let n = match m.falls.len() {
                2 => "DOUBLE".to_string(),
                3 => "TRIPLE".to_string(),
                n => format!("{n}X"),
            };
            let when = if m.last == m.tick { format!("SAME TICK T{}", m.tick) } else { format!("T{}-T{}", m.tick, m.last) };
            let head = format!("{n} KO  {when}");
            let tw = cv.text_width(&head, 2.0);
            cv.rect(16.0 * k, y - 4.0 * k, tw + 14.0 * k, 22.0 * k, bg);
            cv.text(23.0 * k, y, &head, 2.0, [red[0], red[1], red[2], a]);
            y += 24.0 * k;
        }
        for f in &m.falls {
            let src = f.by.as_deref().map(name).unwrap_or_else(|| "?".into());
            let (line, c) = match f.source_fell_at {
                Some(at) => (format!("{src} (DOWN T{at}) - {} LINGERING > {}", label(&f.ability), name(&f.victim)), amber),
                None => (format!("{src} - {} > {}", label(&f.ability), name(&f.victim)), [1.0, 0.95, 0.9]),
            };
            let tw = cv.text_width(&line, 1.5);
            cv.rect(16.0 * k, y - 4.0 * k, tw + 14.0 * k, 17.0 * k, bg);
            cv.text(23.0 * k, y, &line, 1.5, [c[0], c[1], c[2], a]);
            y += 19.0 * k;
        }
        y += 6.0 * k;
        if t > m.end.max(shot_end) + 1e-6 {
            continue;
        }
        // 屏幕锚定：受害者 KO、遗留效果来源 → 受害者虚线、画外方向指示。
        let feed_bottom = y;
        for f in &m.falls {
            let Some(v) = w.view(f.victim_ix, t) else { continue };
            let head = math::add(v.center, [0.0, (v.radius * 0.5).min(1.2) + 0.4, 0.0]);
            let (hx, hy, on) = screen_px(cam, aspect, head, cw, ch);
            let (vx, vy, _) = screen_px(cam, aspect, v.center, cw, ch);
            if on {
                cv.tag(hx, (hy - 26.0 * k).max(feed_bottom), "KO", 2.0, [red[0], red[1], red[2], a], [0.05, 0.02, 0.02, 0.55 * a]);
            } else {
                cv.tag(hx, hy.clamp(feed_bottom, ch - 40.0 * k), &format!("KO {}", name(&f.victim)), 1.5, [red[0], red[1], red[2], a], [0.05, 0.02, 0.02, 0.55 * a]);
            }
            if f.source_fell_at.is_some() {
                let Some(b) = f.by_ix else { continue };
                let Some(sp) = w.view(b, t).map(|v| math::add(v.center, [0.0, 0.6, 0.0])) else { continue };
                let (sx, sy, son) = screen_px(cam, aspect, sp, cw, ch);
                cv.line(sx, sy, vx, vy, 2.0, [amber[0], amber[1], amber[2], 0.8 * a], 6.0);
                let txt = if son { "SOURCE".to_string() } else { format!("SOURCE {}", f.by.as_deref().map(name).unwrap_or_default()) };
                cv.tag(sx, sy + 6.0 * k, &txt, 1.5, [amber[0], amber[1], amber[2], a], [0.05, 0.04, 0.0, 0.55 * a]);
            }
        }
    }
}

/// 出片参数。
pub struct Output {
    pub dir: PathBuf,
    pub name: String,
    pub video: bool,
    pub keyframes: bool,
    pub inputs: BTreeMap<String, (String, String)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRow {
    pub index: usize,
    pub tick: f64,
    #[serde(rename = "type")]
    pub kind: String,
    pub actor: Option<String>,
    pub target: Option<String>,
    pub ability: Option<String>,
    pub frame: Option<usize>,
    pub video_time: Option<String>,
    pub binding: String,
    pub prims: Vec<String>,
    pub instance: Option<String>,
    /// 该事件的视觉在对应帧上是否处于激活状态（事件同步核对）。
    pub fx_active_at_frame: Option<bool>,
    /// 同步分类：`active`（事件帧上视觉已激活）| `inactive`（有帧但视觉未激活）| `unsampled`（区间内却没有对应帧）；无视觉的事件省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync: Option<&'static str>,
}

pub fn run<'p>(p: &'p Prepared, shot: ShotDoc, out: &Output, renderer: Option<&mut Renderer<'p>>) -> Result<Value, String> {
    std::fs::create_dir_all(&out.dir).map_err(|e| format!("创建 {}：{e}", out.dir.display()))?;
    let job = Job::plan(p, shot);
    let (w, h) = (job.shot.output.width, job.shot.output.height);
    let mut own;
    let r: &mut Renderer<'p> = match renderer {
        Some(r) => r,
        None => {
            own = Renderer::new(p, w, h)?;
            &mut own
        }
    };
    let n = job.time.frames();
    // 关键帧：事件驱动（权重较高的事件 + 显示延迟）＋请求里的额外 tick。
    let mut key_ticks: Vec<(f64, String)> = Vec::new();
    for (i, e) in p.ix.events().iter().enumerate() {
        if e.tick < job.from || e.tick > job.to || p.vis.weight(e) < 0.6 {
            continue;
        }
        let delay = match e.kind.as_str() {
            "telegraph" => 14.0,
            "phase" => 22.0,
            "death" => 10.0,
            "summon" => 12.0,
            "shield" | "heal" => 5.0,
            _ => 2.0,
        };
        key_ticks.push(((e.tick + delay).min(job.to), format!("e{i}_{}", e.kind)));
    }
    for &t in &job.shot.keyframes {
        key_ticks.push((t, "req".into()));
    }
    key_ticks.sort_by(|a, b| a.0.total_cmp(&b.0));
    key_ticks.dedup_by(|a, b| (a.0 - b.0).abs() < 6.0);
    if key_ticks.len() > 24 {
        let step = key_ticks.len() as f64 / 24.0;
        key_ticks = (0..24).map(|i| key_ticks[(i as f64 * step) as usize].clone()).collect();
    }
    let key_frames: BTreeMap<usize, String> = key_ticks.iter().filter_map(|(t, l)| job.time.frame_of(*t).map(|f| (f, l.clone()))).collect();
    let cover_tick = job.shot.cover.unwrap_or_else(|| {
        p.ix.events().iter().filter(|e| e.tick >= job.from && e.tick <= job.to).max_by(|a, b| p.vis.weight(a).total_cmp(&p.vis.weight(b))).map(|e| e.tick + 20.0).unwrap_or((job.from + job.to) * 0.5).min(job.to)
    });
    let cover_frame = job.time.frame_of(cover_tick).unwrap_or(n / 2);

    let video_path = out.dir.join(format!("{}.mp4", out.name));
    let mut enc = if out.video {
        let codec = match job.shot.output.codec.as_deref() {
            Some("libx264") => VideoCodec::Libx264,
            Some("videotoolbox") => VideoCodec::VideoToolbox,
            Some("mpeg4") => VideoCodec::Mpeg4,
            _ => VideoCodec::Auto,
        };
        let opts = VideoOptions { fps: job.shot.output.fps, codec, bitrate_kbps: job.shot.output.bitrate_kbps.or(Some(5000)), ..Default::default() };
        Some(VideoEncoder::create(&video_path, w, h, &opts).map_err(|e| format!("编码器：{e}"))?)
    } else {
        None
    };
    let kf_dir = out.dir.join(format!("{}_keyframes", out.name));
    if out.keyframes {
        std::fs::create_dir_all(&kf_dir).map_err(|e| e.to_string())?;
    }
    let mut stats: Vec<ShotStats> = job.path.shots.iter().map(|_| ShotStats { min_primary_screen: f32::MAX, ..Default::default() }).collect();
    let mut keyframes = Vec::new();
    let mut frame_hashes = Vec::new();
    let mut track: Vec<TrackFrame> = Vec::with_capacity(n);
    let mut first_frame_active: BTreeMap<usize, bool> = BTreeMap::new();
    let mut event_frames: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (ei, e) in p.ix.events().iter().enumerate() {
        if let Some(f) = job.time.frame_of(e.tick) {
            if e.tick >= job.from && e.tick <= job.to {
                event_frames.entry(f).or_default().push(ei);
            }
        }
    }
    let mut thumbs: Vec<(Image, String)> = Vec::new();
    let mut blank_frames = 0u32;
    let (mut fp_frames, mut fp_pushed, mut fp_degraded) = (0u32, 0u32, 0u32);
    let world = p.world();
    let start = Instant::now();
    let mut render_ms = 0.0f64;
    for (fi, &t) in job.time.ticks.iter().enumerate() {
        let t0 = Instant::now();
        let (info, diag) = r.render(&job, t, job.shot.hud, job.shot.particles)?;
        render_ms += t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(evs) = event_frames.get(&fi) {
            for &ei in evs {
                let active = info.active_fx.iter().any(|&ii| p.fx.insts[ii].event == ei);
                let has = p.fx.insts.iter().any(|x| x.event == ei && !matches!(x.kind.as_str(), "slowmo" | "flash" | "vanish" | "pose" | "shake"));
                if has {
                    first_frame_active.insert(ei, active);
                }
            }
        }
        if diag.blank {
            blank_frames += 1;
        }
        let shot_now = job.path.shot_at(t);
        track.push(TrackFrame {
            cam: info.cam,
            shot: shot_now.map(|(si, _)| si),
            first_person: shot_now.and_then(|(_, s)| s.spec.as_ref()).is_some_and(|s| s.mode == "first_person"),
        });
        if let Some(spec) = job.path.shot_at(t).and_then(|(_, s)| s.spec.as_ref()).filter(|s| s.mode == "first_person") {
            if let Some(f) = first_person_view(&world, spec, t) {
                fp_frames += 1;
                fp_pushed += (f.pushed > 0.05 && !f.degraded) as u32;
                fp_degraded += f.degraded as u32;
            }
        }
        if let Some((si, _)) = job.path.shot_at(t) {
            let st = &mut stats[si];
            st.frames += 1;
            st.subject_checks += diag.subjects;
            st.subject_visible += diag.visible;
            if let Some(v) = diag.primary_visible {
                st.primary_checks += 1;
                st.primary_visible += v as u32;
            }
            if let Some(s) = diag.primary_screen {
                st.min_primary_screen = st.min_primary_screen.min(s);
                st.max_primary_screen = st.max_primary_screen.max(s);
            }
            st.blank_frames += diag.blank as u32;
        }
        if fi % 30 == 0 {
            frame_hashes.push(json!({"frame": fi, "sha256": sha256_hex(&r.img.data)}));
        }
        if let Some(e) = enc.as_mut() {
            e.write_frame(&r.img).map_err(|e| format!("写帧：{e}"))?;
        }
        if out.keyframes && (key_frames.contains_key(&fi) || fi == cover_frame) {
            if fi == cover_frame {
                r.img.save_png(out.dir.join(format!("{}_cover.png", out.name))).map_err(|e| e.to_string())?;
            }
            if let Some(label) = key_frames.get(&fi) {
                let file = kf_dir.join(format!("f{fi:05}_t{t:06.1}_{label}.png"));
                r.img.save_png(&file).map_err(|e| e.to_string())?;
                let shot = job.path.shot_at(t).map(|(_, s)| s.kind.clone()).unwrap_or_default();
                keyframes.push(json!({"frame": fi, "tick": t, "videoTime": timecode(job.time.seconds(fi)), "label": label, "shot": shot, "file": rel(&out.dir, &file), "lumaStd": diag.luma_std, "subjectsVisible": format!("{}/{}", diag.visible, diag.subjects)}));
                thumbs.push((downscale(&r.img, 4), format!("{} {}", timecode(job.time.seconds(fi)), label)));
            }
        }
    }
    let wall = start.elapsed().as_secs_f64();
    let video_info = match enc {
        Some(e) => {
            let info = e.finish().map_err(|e| format!("编码结束：{e}"))?;
            // 编码器已关闭、文件已落盘：对磁盘上的真实 MP4 取哈希，供下游（配音等）强校验"就是这份视频"。
            let (sha, bytes) = sha256_file(&video_path)?;
            Some(json!({"path": rel(&out.dir, &video_path), "frames": info.frames, "width": info.width, "height": info.height, "fps": info.fps, "codec": format!("{:?}", info.codec), "seconds": info.frames as f64 / info.fps as f64, "ffprobe": ffprobe_frames(&video_path), "sha256": sha, "bytes": bytes}))
        }
        None => None,
    };
    if out.keyframes && !thumbs.is_empty() {
        let sheet = contact_sheet(&thumbs, 4);
        sheet.save_png(out.dir.join(format!("{}_contact.png", out.name))).map_err(|e| e.to_string())?;
    }

    // ---- 报告 ----
    let mut with_visual = std::collections::BTreeSet::new();
    for x in &p.fx.insts {
        if !matches!(x.kind.as_str(), "slowmo" | "flash" | "vanish" | "pose" | "shake") {
            with_visual.insert(x.event);
        }
    }
    let events: Vec<EventRow> = p
        .ix
        .events()
        .iter()
        .enumerate()
        .filter(|(_, e)| e.tick >= job.from && e.tick <= job.to)
        .map(|(i, e)| {
            let f = job.time.frame_of(e.tick);
            let res = p.resolved.get(i);
            EventRow {
                index: i,
                tick: e.tick,
                kind: e.kind.clone(),
                actor: e.actor.clone(),
                target: e.target.clone(),
                ability: e.ability.clone(),
                frame: f,
                video_time: f.map(|f| timecode(job.time.seconds(f))),
                binding: res.map(|r| r.source.clone()).unwrap_or_default(),
                prims: res.map(|r| r.prims.iter().map(|p| p.kind.clone()).collect()).unwrap_or_default(),
                instance: p.ix.instance_of(i).map(|x| x.key.clone()),
                fx_active_at_frame: first_frame_active.get(&i).copied(),
                sync: with_visual.contains(&i).then_some(match first_frame_active.get(&i) {
                    Some(true) => "active",
                    Some(false) => "inactive",
                    None => "unsampled",
                }),
            }
        })
        .collect();
    let shots: Vec<Value> = job
        .path
        .shots
        .iter()
        .zip(&stats)
        .filter(|(s, _)| s.end > job.from && s.start < job.to)
        .map(|(s, st)| {
            let f0 = job.time.frame_of(s.start.max(job.from)).unwrap_or(0);
            let f1 = job.time.frame_of(s.end.min(job.to)).unwrap_or(n);
            let vis = if st.subject_checks > 0 { st.subject_visible as f32 / st.subject_checks as f32 } else { 1.0 };
            let pvis = if st.primary_checks > 0 { Some(st.primary_visible as f32 / st.primary_checks as f32) } else { None };
            json!({
                "shot": s, "startFrame": f0, "endFrame": f1,
                "startTime": timecode(job.time.seconds(f0)), "endTime": timecode(job.time.seconds(f1)),
                "subjectVisibility": vis, "primaryVisibility": pvis,
                "primaryScreenRadius": if st.min_primary_screen == f32::MAX { Value::Null } else { json!([st.min_primary_screen, st.max_primary_screen]) },
                "blankFrames": st.blank_frames, "frames": st.frames,
            })
        })
        .collect();
    // 区间内有视觉的事件都计入 checked：没拿到帧的（unsampled）算未同步，不会被悄悄漏掉。
    let unsampled = events.iter().filter(|e| e.sync == Some("unsampled")).count();
    let sync_total = first_frame_active.len() + unsampled;
    let sync_ok = first_frame_active.values().filter(|v| **v).count();
    let outside_before = with_visual.iter().filter(|&&i| p.ix.events()[i].tick < job.from).count();
    let outside_after = with_visual.iter().filter(|&&i| p.ix.events()[i].tick > job.to).count();
    let cov = job.key_coverage(p);
    let event_cov = job.event_coverage(p);
    let total_checks: u32 = stats.iter().map(|s| s.subject_checks).sum();
    let total_vis: u32 = stats.iter().map(|s| s.subject_visible).sum();
    let mut diags = p.diags.clone();
    for n in &r.gpu.notes {
        diags.warn("gpu", "", n.clone());
    }
    for (s, st) in job.path.shots.iter().zip(&stats) {
        if st.subject_checks > 10 && (st.subject_visible as f32) < st.subject_checks as f32 * 0.7 {
            diags.warn("shot.visibility", format!("shot@{}", s.start), format!("{} 镜头主体可见率 {:.0}%", s.kind, 100.0 * st.subject_visible as f32 / st.subject_checks as f32));
        }
    }
    if blank_frames > 0 {
        diags.warn("frames.blank", "", format!("{blank_frames} 帧疑似空画面"));
    }
    if unsampled > 0 {
        diags.warn("eventSync.unsampled", "", format!("{unsampled} 个区间内事件没有对应输出帧"));
    }
    let (ec_n, ec_all) = (event_cov["events"].as_u64().unwrap_or(0), event_cov["allParticipantsVisible"].as_u64().unwrap_or(0));
    if ec_n > 0 && (ec_all as f64) < ec_n as f64 * 0.8 {
        diags.warn("eventCoverage", "", format!("权重≥0.6 的事件中只有 {ec_all}/{ec_n} 在事件帧上参与者全部入画，明细见 eventCoverage.missed"));
    }
    for (code, at, msg) in &cov.diags {
        diags.warn(code, at.clone(), msg.clone());
    }
    for (code, at, msg) in &cov.notes {
        diags.info(code, at.clone(), msg.clone());
    }
    if fp_pushed + fp_degraded > 0 {
        diags.info("firstPerson.intrusion", "", format!("第一人称 {fp_frames} 帧中 {fp_pushed} 帧视点被推出大型角色体外，{fp_degraded} 帧降级为过肩"));
    }
    let report = json!({
        "format": "studio.director.report",
        "version": 1,
        "name": out.name,
        "generatedBy": "studio-director",
        "replay": {
            "id": p.ix.replay.id,
            "meta": p.ix.replay.extra.get("meta"),
            "isDirectorFixture": p.is_fixture(),
            "durationTicks": p.ix.duration(),
            "tickRate": p.ix.tick_rate(),
            "actors": p.ix.actors().iter().zip(&p.look_src).enumerate().map(|(i, (a, s))| json!({"id": a.id, "team": a.team, "role": a.role, "name": a.name, "look": s, "appearance": actor_appearance(p, i), "asset": p.models[i].as_ref().map(|m| m.asset.key.clone())})).collect::<Vec<_>>(),
            "canonicalSha256": sha256_hex(p.ix.canonical_json().as_bytes()),
        },
        "inputs": out.inputs.iter().map(|(k, (path, hash))| (k.clone(), json!({"path": path, "sha256": hash}))).collect::<serde_json::Map<_, _>>(),
        "request": job.shot,
        "range": {"fromTick": job.from, "toTick": job.to},
        "timeMap": {"frames": n, "fps": job.time.fps, "segments": job.time.segments, "seconds": n as f64 / job.time.fps as f64},
        "video": video_info,
        "listenerTrack": listener_track(&track, &job.path.shots, job.time.fps),
        "cover": {"frame": cover_frame, "tick": job.time.ticks.get(cover_frame), "file": if out.keyframes { json!(format!("{}_cover.png", out.name)) } else { Value::Null }},
        "keyframes": keyframes,
        "shots": shots,
        "events": events,
        "eventSync": {
            "checked": sync_total, "visualActiveOnEventFrame": sync_ok,
            "inactive": first_frame_active.values().filter(|v| !**v).count(), "unsampled": unsampled,
            "range": {"fromTick": job.from, "toTick": job.to, "inclusive": true, "firstFrameTick": job.time.ticks.first(), "lastFrameTick": job.time.ticks.last()},
            "outsideRange": {"beforeFrom": outside_before, "afterTo": outside_after},
        },
        "keyCoverage": cov.summary(),
        "keyMoments": cov.moments,
        "keyMomentsContext": cov.context,
        "eventCoverage": event_cov,
        "firstPerson": if fp_frames > 0 { json!({"frames": fp_frames, "pushedFrames": fp_pushed, "degradedFrames": fp_degraded}) } else { Value::Null },
        "visibility": {"subjectChecks": total_checks, "subjectVisible": total_vis, "ratio": if total_checks > 0 { total_vis as f64 / total_checks as f64 } else { 1.0 }, "blankFrames": blank_frames},
        "fxInstances": p.fx.insts.len(),
        "frameHashes": frame_hashes,
        "perf": {"wallSeconds": wall, "renderMsPerFrame": render_ms / n.max(1) as f64, "adapter": r.gpu.r.adapter_summary()},
        "diagnostics": diags,
        "actorAssets": p.actor_assets_json(),
        "provenance": provenance(p, video_info.is_some()),
        "notConnected": not_connected(p, video_info.is_some()),
    });
    let report_path = out.dir.join(format!("{}.report.json", out.name));
    std::fs::write(&report_path, serde_json::to_string_pretty(&report).unwrap()).map_err(|e| e.to_string())?;
    Ok(report)
}

/// 演员外观的实际来源：`model` 已加载模型资产；`fallback` 绑定要求模型但加载失败，画的是回退外观；
/// `procedural` 绑定本身就是程序化原型。
pub fn actor_appearance(p: &Prepared, a: usize) -> &'static str {
    if p.models[a].is_some() {
        "model"
    } else if p.vis.look_for(&p.ix.actors()[a]).0.archetype == "model" {
        "fallback"
    } else {
        "procedural"
    }
}

fn actors_with(p: &Prepared, kind: &str) -> Vec<String> {
    (0..p.ix.actors().len()).filter(|&a| actor_appearance(p, a) == kind).map(|a| p.ix.actors()[a].id.clone()).collect()
}

fn declared_source(p: &Prepared) -> Option<&str> {
    p.ix.replay.extra.get("meta").and_then(|m| m.get("source")).and_then(Value::as_str)
}

/// 整场回放的事件会引用的 model / choreography 基元文件路径（相对 visuals 目录，不按出片区间裁剪）。
fn fx_files(p: &Prepared) -> Vec<String> {
    let set: std::collections::BTreeSet<String> = p.fx.insts.iter().filter(|x| matches!(x.prim.kind.as_str(), "model" | "choreography")).filter_map(|x| x.prim.s("path").map(str::to_string)).collect();
    set.into_iter().collect()
}

/// 本片输入的实际来源（结构化）。只陈述导演能从输入里确认的事实；回放文件的产地不做推断。
pub fn provenance(p: &Prepared, video: bool) -> Value {
    json!({
        "replay": {
            "kind": if p.is_fixture() { "director-fixture" } else { "replay-file" },
            "declaredSource": declared_source(p),
            "liveStream": false,
        },
        "stage": {
            "id": p.stage.doc.id,
            "replayTerrain": p.ix.terrain.as_ref().map(|t| json!({"model": t.model, "obstacles": t.obstacles.len()})),
        },
        "actors": {
            "model": actors_with(p, "model"),
            "fallback": actors_with(p, "fallback"),
            "procedural": actors_with(p, "procedural"),
            "assets": p.assets.len(),
        },
        "fxFiles": {"paths": fx_files(p), "hashed": false},
        "audio": {"track": false, "video": video},
    })
}

fn id_list(ids: &[String]) -> String {
    let head: Vec<&str> = ids.iter().take(6).map(String::as_str).collect();
    if ids.len() > head.len() {
        format!("{} 等", head.join("、"))
    } else {
        head.join("、")
    }
}

/// 报告里如实列出这条出片链路还没接上、或只能部分确认的部分（按本片实际输入生成）。
pub fn not_connected(p: &Prepared, video: bool) -> Vec<String> {
    let mut v = Vec::new();
    if p.is_fixture() {
        v.push("回放是导演夹具（手写脚本轨迹，meta.source=director-fixture），不是战斗模拟、Paper 导出或 AI 的输出".to_string());
    } else {
        let src = match declared_source(p) {
            Some(s) => format!("回放文件自述 meta.source=\"{s}\"，导演未核实"),
            None => "回放文件未声明来源（无 meta.source）".to_string(),
        };
        v.push(format!("{src}：它可能是 Paper 导出，也可能是离线模拟产物，导演不判定，只凭 inputs.replay.sha256 追溯"));
    }
    v.push("未接实时流：导演只读取完整的回放文件离线出片，不消费增量帧".to_string());
    let fb = actors_with(p, "fallback");
    if !fb.is_empty() {
        v.push(format!("{} 个演员的模型绑定加载失败，画的是回退外观：{}（原因见 diagnostics actor.model.fallback）", fb.len(), id_list(&fb)));
    }
    let pr = actors_with(p, "procedural");
    if !pr.is_empty() {
        v.push(format!("{} 个演员的绑定是程序化原型，不是模型资产：{}", pr.len(), id_list(&pr)));
    }
    let fx = fx_files(p);
    if !fx.is_empty() {
        v.push(format!("事件级 model/choreography 基元引用的 {} 个文件未登记哈希（actorAssets 只含演员模型与 sidecar）：{}", fx.len(), id_list(&fx)));
    }
    v.push(match &p.ix.terrain {
        Some(t) => format!("场地：回放 terrain 的 {} 个盒体已并入舞台；地面、装饰与场外布景仍来自舞台文件 {}，需与回放手工对齐", t.obstacles.len(), p.stage.doc.id),
        None => format!("场地：回放没有 terrain 块，场地外观完全来自舞台文件 {}，需与回放场地手工对齐，导演无法核对场内障碍", p.stage.doc.id),
    });
    v.push(if video {
        "导演原片 MP4 无音轨；可凭 video.sha256、inputs.replay.sha256 与 listenerTrack 交给 combat-sound 后续配音".to_string()
    } else {
        "本次未编码视频，也没有音轨；配音需先出 MP4".to_string()
    });
    v
}

fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).display().to_string()
}

pub fn ffprobe_frames(path: &Path) -> Value {
    let out = std::process::Command::new(std::env::var("STUDIO_FFPROBE").unwrap_or_else(|_| "ffprobe".into()))
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames,codec_name,width,height,r_frame_rate,pix_fmt", "-of", "json"])
        .arg(path)
        .output();
    match out {
        Ok(o) if o.status.success() => serde_json::from_slice::<Value>(&o.stdout).ok().and_then(|v| v.get("streams").and_then(|s| s.get(0)).cloned()).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

pub fn downscale(img: &Image, f: u32) -> Image {
    let (w, h) = (img.width / f, img.height / f);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dy in 0..f {
                for dx in 0..f {
                    let i = (((y * f + dy) * img.width + x * f + dx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += img.data[i + c] as u32;
                    }
                }
            }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                data[o + c] = (acc[c] / (f * f)) as u8;
            }
        }
    }
    Image { width: w, height: h, data }
}

fn contact_sheet(thumbs: &[(Image, String)], cols: usize) -> Image {
    let (tw, th) = (thumbs[0].0.width, thumbs[0].0.height);
    let rows = thumbs.len().div_ceil(cols);
    let pad = 6u32;
    let label_h = 16u32;
    let w = cols as u32 * (tw + pad) + pad;
    let h = rows as u32 * (th + pad + label_h) + pad;
    let mut img = Image { width: w, height: h, data: vec![18u8; (w * h * 4) as usize] };
    for px in img.data.chunks_mut(4) {
        px[3] = 255;
    }
    for (i, (t, label)) in thumbs.iter().enumerate() {
        let ox = pad + (i % cols) as u32 * (tw + pad);
        let oy = pad + (i / cols) as u32 * (th + pad + label_h);
        for y in 0..th {
            for x in 0..tw {
                let s = ((y * tw + x) * 4) as usize;
                let d = (((oy + y) * w + ox + x) * 4) as usize;
                img.data[d..d + 4].copy_from_slice(&t.data[s..s + 4]);
            }
        }
        let mut cv = Canvas { img: &mut img, k: 1.0 };
        cv.text(ox as f32 + 2.0, (oy + th + 4) as f32, label, 1.0, [0.9, 0.9, 0.95, 1.0]);
    }
    img
}

// ---------------------------------------------------------------- 听者轨迹（供配音等下游使用）

/// 某个输出帧实际送进渲染器的机位（已含平滑、摇臂碰撞、第一人称、事件抖动）。
#[derive(Debug, Clone, Copy)]
pub struct TrackFrame {
    pub cam: Cam,
    pub shot: Option<usize>,
    pub first_person: bool,
}

pub const LISTENER_TRACK_FORMAT: &str = "studio.director.listener-track";
const TRACK_STRIDE: usize = 7;

/// 逐输出帧的最终渲染机位，紧凑内嵌进报告：`data` 是 base64 的 little-endian f32，
/// 每帧 7 个数 `eye.xyz, target.xyz, fovDeg`（第 k 帧在视频 k/fps 秒，慢放已体现在帧序里）。
/// `segments` 是按"镜头序号 + 第一人称"切开的连续帧段；`cut: true` 表示进入该段是硬切，
/// 下游不得跨这条边界在两帧之间插值。
pub fn listener_track(frames: &[TrackFrame], shots: &[Shot], fps: u32) -> Value {
    let mut raw = Vec::with_capacity(frames.len() * TRACK_STRIDE * 4);
    for f in frames {
        for v in f.cam.eye.iter().chain(f.cam.target.iter()).chain(std::iter::once(&f.cam.fov)) {
            raw.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut segments: Vec<Value> = Vec::new();
    let mut i = 0;
    while i < frames.len() {
        let (s, fp) = (frames[i].shot, frames[i].first_person);
        let mut j = i + 1;
        while j < frames.len() && frames[j].shot == s && frames[j].first_person == fp {
            j += 1;
        }
        let sh = s.and_then(|k| shots.get(k));
        let cut = i > 0 && s != frames[i - 1].shot && sh.is_some_and(|x| x.cut);
        segments.push(json!({"fromFrame": i, "toFrame": j, "shot": s, "kind": sh.map(|x| x.kind.clone()), "cut": cut, "firstPerson": fp}));
        i = j;
    }
    json!({
        "format": LISTENER_TRACK_FORMAT,
        "version": 1,
        "source": "rendered-camera",
        "frames": frames.len(),
        "fps": fps,
        "layout": ["eyeX", "eyeY", "eyeZ", "targetX", "targetY", "targetZ", "fovDeg"],
        "encoding": "base64-f32le",
        "axes": "Y 向上；right = normalize(forward × up) = (-f.z, 0, f.x)，与 scene::project 的屏幕 x 正方向一致",
        "data": base64(&raw),
        "sha256": sha256_hex(&raw),
        "segments": segments,
    })
}

/// 解出 [`listener_track`] 的逐帧机位；格式不符返回 None。
pub fn decode_listener_track(v: &Value) -> Option<Vec<Cam>> {
    if v.get("format")?.as_str()? != LISTENER_TRACK_FORMAT || v.get("encoding")?.as_str()? != "base64-f32le" {
        return None;
    }
    let raw = unbase64(v.get("data")?.as_str()?)?;
    let n = v.get("frames")?.as_u64()? as usize;
    if raw.len() != n * TRACK_STRIDE * 4 {
        return None;
    }
    let f: Vec<f32> = raw.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    Some(f.chunks_exact(TRACK_STRIDE).map(|c| Cam { eye: [c[0], c[1], c[2]], target: [c[3], c[4], c[5]], fov: c[6] }).collect())
}

/// 流式计算文件 sha256，返回 (十六进制, 字节数)。
pub fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("读取 {}：{e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let k = f.read(&mut buf).map_err(|e| format!("读取 {}：{e}", path.display()))?;
        if k == 0 {
            break;
        }
        total += k as u64;
        h.update(&buf[..k]);
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), total))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            s.push(if k <= c.len() { B64[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

fn unbase64(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if b.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for c in b.chunks(4) {
        let mut n = 0u32;
        let mut pad = 0;
        for &x in c {
            let v = match x {
                b'=' => {
                    pad += 1;
                    0
                }
                _ if pad > 0 => return None,
                _ => B64.iter().position(|&y| y == x)? as u32,
            };
            n = n << 6 | v;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad.min(2)]);
    }
    Some(out)
}
