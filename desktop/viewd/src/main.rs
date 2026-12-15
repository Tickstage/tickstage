//! tickstage-viewd：桌面客户端的常驻渲染进程。
//!
//! 协议（stdin 每行一个 JSON 请求，stdout 回一行 JSON 头，帧请求在头之后紧跟 `bytes` 个 RGBA8 字节）：
//! - `{"op":"load","id":N,"path":"/abs/scene.json","baseDir":"/abs/dir"}`：校验并准备场景，成功后才替换当前场景；
//!   失败时保留上一份有效场景，回 `ok:false` 与 errors。
//! - 交付载入使用 load + bundle=true，path 为交付目录，effect 可选，scratch 为调用方新建的私有空目录。
//!   仅本机适配层可附加 assetsZip 读取参数。载入返回后立即清理 scratch，帧只消费内存中的数据。
//! - `{"op":"frame","id":N,"tick":T,"width":W,"height":H,"camera":{"eye":[..],"target":[..],"fov":F}}`：
//!   在当前场景上渲染一帧；`camera` 省略时用场景自带机位。头里带 `rev`（渲染所用场景的 load id）。
//! - `{"op":"scan","id":N,"step":S}`：不渲染，每 S tick 求值一次，回粒子数、各发射器粒子数、展示体位置与作品机位。
//! stdin 关闭即退出。stderr 只写诊断。

mod draft;
mod target;

use std::io::{self, BufRead, BufWriter, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{json, Value};
use studio_cli::adapter::SceneFrames;
use studio_cli::input::{self, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::layers;
use studio_cli::work::{RenderConfig, Session};
use studio_render::{Camera, Frame as RenderFrame, Image};

struct Current {
    rev: u64,
    frames: SceneFrames,
    duration: u32,
}

struct Daemon {
    session: Session,
    current: Option<Current>,
    target: Option<target::Target>,
    rf: RenderFrame,
    img: Image,
}

fn fail_json(f: &studio_cli::diag::Failure) -> Value {
    let mut v = f.to_json();
    if let Some(o) = v.as_object_mut() {
        o.insert("ok".into(), json!(false));
    }
    v
}

fn vec3(v: &Value) -> Option<[f32; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (i, x) in a.iter().enumerate() {
        out[i] = x.as_f64()? as f32;
    }
    Some(out)
}

impl Daemon {
    fn load(&mut self, req: &Value) -> Value {
        let t0 = Instant::now();
        let id = req["id"].as_u64().unwrap_or(0);
        let Some(path) = req["path"].as_str() else {
            return json!({"ok": false, "errors": [{"code": "bad_request", "message": "load 缺少 path"}]});
        };
        if req["bundle"] == true {
            return match target::Target::load(req) {
                Ok((target, head)) => {
                    self.release();
                    self.target = Some(target);
                    head
                }
                Err(code) => json!({"ok": false, "errors": [{"code": code}]}),
            };
        }
        let env = Env::from_env();
        let spec = InputSpec::new(path, BuildArgs::default());
        let mut p: Prepared = match input::prepare(&spec, &env) {
            Ok(p) => p,
            Err(f) => return fail_json(&f),
        };
        if let Some(b) = req["baseDir"].as_str() {
            p.base_dir = PathBuf::from(b);
        }
        let mut loaded = match layers::load(&p, &env) {
            Ok(l) => l,
            Err(f) => return fail_json(&f),
        };
        let enhanced = draft::enhance(&p, &env, &mut loaded, req).is_some();
        let mut frames = match self.session.frames_for(&p, loaded.take_layers()) {
            Ok(f) => f,
            Err(f) => return fail_json(&f),
        };
        let warnings = self.session.notices(&p, &loaded, Some(&frames));
        // 先确认新场景能出第 0 帧，再替换旧场景。
        let mut probe = RenderFrame::default();
        if let Err(e) = frames.frame_at(0.0, &mut probe) {
            if let Ok(r) = self.session.renderer() {
                frames.release(r);
            }
            return json!({"ok": false, "errors": [{"code": e.code(), "message": e.to_string()}]});
        }
        self.release();
        let deps: Vec<String> = loaded.deps.iter().map(|d| d.path.clone()).collect();
        let duration = p.scene.duration_ticks;
        let layer_reports = frames.layer_reports();
        self.current = Some(Current {
            rev: id,
            frames,
            duration,
        });
        json!({
            "ok": true, "rev": id, "sceneId": p.scene.id, "durationTicks": duration,
            "usesResources": enhanced, "sha256": p.sha256, "warnings": warnings, "deps": deps,
            "root": env.root, "ms": t0.elapsed().as_secs_f64() * 1000.0,
            "adapter": self.session.adapter_summary(), "layers": layer_reports,
        })
    }

    fn release(&mut self) {
        if let Some(mut old) = self.current.take() {
            if let Ok(r) = self.session.renderer() {
                old.frames.release(r);
            }
        }
        if let Some(mut old) = self.target.take() {
            if let Ok(r) = self.session.renderer() {
                old.release(r);
            }
        }
    }

    /// 逐 tick 求值（不渲染）：粒子总数、各发射器粒子数、展示体位置与可见性、作品机位。
    fn scan(&mut self, req: &Value) -> Value {
        let t0 = Instant::now();
        let Some(cur) = self.current.as_mut() else {
            return json!({"ok": false, "errors": [{"code": "no_scene", "message": "尚未载入有效场景"}]});
        };
        let step = req["step"].as_u64().unwrap_or(1).clamp(1, 1000) as u32;
        let mut ids: Vec<String> = Vec::new();
        let mut samples = Vec::new();
        let mut t = 0u32;
        loop {
            let core = match cur.frames.simulation().frame_at(f64::from(t)) {
                Ok(c) => c,
                Err(e) => {
                    return json!({"ok": false, "errors": [{"code": "simulation_error", "message": e.to_string()}]})
                }
            };
            if ids.is_empty() {
                ids = core.displays.iter().map(|d| d.id.clone()).collect();
            }
            let mut per: Vec<u32> = Vec::new();
            for p in &core.particles {
                let i = usize::from(p.emitter);
                if per.len() <= i {
                    per.resize(i + 1, 0);
                }
                per[i] += 1;
            }
            let disp: Vec<Value> = core
                .displays
                .iter()
                .map(|d| {
                    let vis = d.scale.iter().any(|s| *s != 0.0);
                    json!([
                        d.translation[0],
                        d.translation[1],
                        d.translation[2],
                        if vis { 1 } else { 0 }
                    ])
                })
                .collect();
            samples.push(json!({
                "t": t, "p": core.particles.len(), "pe": per, "d": disp,
                "cam": [core.camera.eye.to_array(), core.camera.target.to_array(), core.camera.fov],
            }));
            if t >= cur.duration {
                break;
            }
            t = (t + step).min(cur.duration);
        }
        json!({"ok": true, "rev": cur.rev, "ids": ids, "samples": samples, "ms": t0.elapsed().as_secs_f64() * 1000.0})
    }

    fn frame(&mut self, req: &Value) -> (Value, Option<Vec<u8>>) {
        let t0 = Instant::now();
        if let Some(target) = self.target.as_mut() {
            if let Ok(r) = self.session.renderer() {
                if let Ok(frame) = target.frame(r, req) {
                    return frame;
                }
            }
            return (
                json!({"ok": false, "rev": req["rev"], "errors": [{"code": "render_error"}]}),
                None,
            );
        }
        let Some(cur) = self.current.as_mut() else {
            return (
                json!({"ok": false, "errors": [{"code": "no_scene", "message": "尚未载入有效场景"}]}),
                None,
            );
        };
        let w = req["width"].as_u64().unwrap_or(960).clamp(16, 4096) as u32;
        let h = req["height"].as_u64().unwrap_or(540).clamp(16, 4096) as u32;
        let tick = req["tick"]
            .as_f64()
            .unwrap_or(0.0)
            .clamp(0.0, f64::from(cur.duration));
        let r = match self.session.renderer() {
            Ok(r) => r,
            Err(f) => return (fail_json(&f), None),
        };
        if let Err(e) = r.resize(w, h) {
            return (
                json!({"ok": false, "errors": [{"code": "render_error", "message": e.to_string()}]}),
                None,
            );
        }
        let core = match cur.frames.simulation().frame_at(tick) {
            Ok(c) => c,
            Err(e) => {
                return (
                    json!({"ok": false, "errors": [{"code": "simulation_error", "message": e.to_string()}]}),
                    None,
                )
            }
        };
        let info = match cur.frames.adapt(&core, &mut self.rf) {
            Ok(i) => i,
            Err(e) => {
                return (
                    json!({"ok": false, "errors": [{"code": e.code(), "message": e.to_string()}]}),
                    None,
                )
            }
        };
        let cam = &req["camera"];
        if let (Some(eye), Some(target)) = (vec3(&cam["eye"]), vec3(&cam["target"])) {
            let fov = cam["fov"].as_f64().unwrap_or(50.0) as f32;
            let mut c = Camera::look_at(eye, target, fov);
            c.near = 0.05;
            c.far = cur.frames.far();
            self.rf.camera = c;
        }
        let r = self.session.renderer().expect("renderer exists");
        if let Err(e) = cur.frames.draw(r, &mut self.rf, &mut self.img) {
            return (
                json!({"ok": false, "errors": [{"code": e.code(), "message": e.to_string()}]}),
                None,
            );
        }
        let displays: Vec<Value> = core
            .displays
            .iter()
            .map(|d| {
                json!({"id": d.id, "t": d.translation, "r": d.rotation, "s": d.scale,
                       "size": d.size, "color": d.color})
            })
            .collect();
        let used = self.rf.camera;
        let head = json!({
            "ok": true, "rev": cur.rev, "tick": tick, "width": self.img.width, "height": self.img.height,
            "bytes": self.img.data.len(), "particles": info.particles, "displays": displays,
            "sceneCamera": {"eye": core.camera.eye.to_array(), "target": core.camera.target.to_array(), "fov": core.camera.fov},
            "camera": {"eye": used.position, "target": used.target, "fov": used.fov_y_deg, "far": used.far},
            "ms": t0.elapsed().as_secs_f64() * 1000.0,
        });
        (head, Some(self.img.data.clone()))
    }
}

fn main() {
    let cfg = RenderConfig {
        width: 960,
        height: 540,
        ..RenderConfig::default()
    };
    let mut d = Daemon {
        session: Session::new(cfg, Env::from_env()),
        current: None,
        target: None,
        rf: RenderFrame::default(),
        img: Image::default(),
    };
    let stdin = io::stdin();
    let mut out = BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let v = json!({"ok": false, "errors": [{"code": "bad_request", "message": e.to_string()}]});
                let _ = writeln!(out, "{v}");
                let _ = out.flush();
                continue;
            }
        };
        let op = req["op"].as_str().unwrap_or("").to_string();
        let id = req["id"].clone();
        let res = catch_unwind(AssertUnwindSafe(|| match op.as_str() {
            "load" => (d.load(&req), None),
            "frame" => d.frame(&req),
            "scan" => (d.scan(&req), None),
            "ping" => (json!({"ok": true}), None),
            _ => (
                json!({"ok": false, "errors": [{"code": "bad_request", "message": format!("未知 op {op:?}")}]}),
                None,
            ),
        }));
        let (mut head, body) = match res {
            Ok(r) => r,
            Err(_) => {
                d.current = None;
                d.target = None;
                d.session.discard_renderer();
                (
                    json!({"ok": false, "errors": [{"code": "viewd_panic", "message": "渲染进程内部错误，已丢弃当前场景，需要重新载入"}]}),
                    None,
                )
            }
        };
        if let Some(o) = head.as_object_mut() {
            o.insert("op".into(), json!(op));
            o.insert("id".into(), id);
            if body.is_none() {
                o.insert("bytes".into(), json!(0));
            }
        }
        if writeln!(out, "{head}").is_err() {
            break;
        }
        if let Some(b) = body {
            if out.write_all(&b).is_err() {
                break;
            }
        }
        if out.flush().is_err() {
            break;
        }
    }
}
