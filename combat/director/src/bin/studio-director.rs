
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use studio_director::{fixture, replay, scene, session, shot, stage};

struct Args {
    cmd: String,
    kv: BTreeMap<String, Vec<String>>,
    flags: Vec<String>,
}

fn parse() -> Args {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().unwrap_or_default();
    let mut kv: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut flags = Vec::new();
    let rest: Vec<String> = it.collect();
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        if let Some(k) = a.strip_prefix("--") {
            if k.starts_with("no-") || i + 1 >= rest.len() || rest[i + 1].starts_with("--") {
                flags.push(k.to_string());
            } else {
                kv.entry(k.to_string()).or_default().push(rest[i + 1].clone());
                i += 1;
            }
        }
        i += 1;
    }
    Args { cmd, kv, flags }
}

impl Args {
    fn resources(&self) -> Result<Vec<PathBuf>, String> {
        let mut files = self.all("client-jar");
        if files.len() > 1 || self.flag("client-jar") || self.flag("resource-pack") {
            return Err("用法：--client-jar <jar> [--resource-pack <zip>]...".into());
        }
        files.extend(self.all("resource-pack"));
        Ok(files)
    }

    fn get(&self, k: &str) -> Result<PathBuf, String> {
        self.kv.get(k).and_then(|v| v.first()).map(PathBuf::from).ok_or(format!("缺少 --{k}"))
    }
    fn all(&self, k: &str) -> Vec<PathBuf> {
        self.kv.get(k).map(|v| v.iter().map(PathBuf::from).collect()).unwrap_or_default()
    }
    fn flag(&self, k: &str) -> bool {
        self.flags.iter().any(|f| f == k)
    }
}

fn hash_file(p: &Path) -> (String, String) {
    let bytes = std::fs::read(p).unwrap_or_default();
    (p.display().to_string(), session::sha256_hex(&bytes))
}

fn main() -> ExitCode {
    match run(parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("错误：{e}");
            ExitCode::FAILURE
        }
    }
}

fn preview(a: &Args) -> Result<(), String> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let send = |out: &mut io::StdoutLock<'_>, bytes: &[u8]| {
        out.write_all(bytes).and_then(|_| out.flush()).map_err(|e| e.to_string())
    };
    send(&mut output, b"TSP1")?;
    let p = studio_director::prepare(&a.get("replay")?, &a.get("visuals")?, &a.get("stage")?)?;
    let mut doc = shot::load_str(&std::fs::read_to_string(a.get("shot")?).map_err(|e| e.to_string())?)?;
    (doc.output.width, doc.output.height) = (960, 540);
    let mut renderer = session::Renderer::new(&p, doc.output.width, doc.output.height)?;
    let files = a.resources()?;
    if !files.is_empty() { renderer.gpu.load_terrain(&files, &p)?; }
    let job = session::Job::plan(&p, doc);
    let mut request = [0; 4];
    while input.read(&mut request[..1]).map_err(|e| e.to_string())? != 0 {
        input.read_exact(&mut request[1..]).map_err(|e| e.to_string())?;
        let tick = u32::from_le_bytes(request) as f64;
        renderer.render(&job, tick, job.shot.hud, job.shot.particles && !a.flag("no-particles"))?;
        output.write_all(&request).map_err(|e| e.to_string())?;
        send(&mut output, &renderer.img.data)?;
    }
    Ok(())
}

fn run(a: Args) -> Result<(), String> {
    match a.cmd.as_str() {
        "preview" => preview(&a),
        "fixture" => {
            let st = stage::load_file(&a.get("stage")?)?;
            let r = match a.kv.get("which").and_then(|v| v.first()).map(String::as_str).unwrap_or("colossus") {
                "duel" => fixture::ember_duel(&st),
                _ => fixture::crystal_colossus(&st),
            };
            let out = a.get("out")?;
            std::fs::write(&out, serde_json::to_string(&r).unwrap()).map_err(|e| e.to_string())?;
            println!("导演夹具（非 AI 战斗）→ {}：{} 帧，{} 事件", out.display(), r.frames.len(), r.events.len());
            Ok(())
        }
        "validate" => {
            let ix = replay::load_file(&a.get("replay")?)?;
            let diags = if let (Ok(v), Ok(s)) = (a.get("visuals"), a.get("stage")) {
                studio_director::prepare(&a.get("replay")?, &v, &s)?.diags
            } else {
                ix.diags.clone()
            };
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({
                "id": ix.replay.id, "actors": ix.actors().len(), "frames": ix.replay.frames.len(), "events": ix.events().len(),
                "instances": ix.instances, "canonicalSha256": session::sha256_hex(ix.canonical_json().as_bytes()), "diagnostics": diags,
            })).unwrap());
            Ok(())
        }
        "plan" => {
            let p = studio_director::prepare(&a.get("replay")?, &a.get("visuals")?, &a.get("stage")?)?;
            let s = shot::load_str(&std::fs::read_to_string(a.get("shot")?).map_err(|e| e.to_string())?)?;
            let job = session::Job::plan(&p, s);
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({"shots": job.path.shots, "frames": job.time.frames(), "segments": job.time.segments})).unwrap());
            Ok(())
        }
        "render" | "still" => {
            let (rp, vp, sp) = (a.get("replay")?, a.get("visuals")?, a.get("stage")?);
            let p = studio_director::prepare(&rp, &vp, &sp)?;
            let shots = a.all("shot");
            if shots.is_empty() {
                return Err("缺少 --shot".into());
            }
            let files = a.resources()?;
            let mut r: Option<session::Renderer> = None;
            for sh in shots {
                let doc = shot::load_str(&std::fs::read_to_string(&sh).map_err(|e| format!("{}: {e}", sh.display()))?)?;
                let rr = match r.as_mut() {
                    Some(x) => x,
                    None => {
                        let mut renderer = session::Renderer::new(&p, doc.output.width, doc.output.height)?;
                        if !files.is_empty() { renderer.gpu.load_terrain(&files, &p)?; }
                        r.insert(renderer)
                    }
                };
                if a.cmd == "still" {
                    let tick: f64 = a.kv.get("tick").and_then(|v| v.first()).and_then(|s| s.parse().ok()).ok_or("缺少 --tick")?;
                    let job = session::Job::plan(&p, doc.clone());
                    let (_, d) = rr.render(&job, tick, doc.hud, doc.particles && !a.flag("no-particles"))?;
                    let out = a.get("out")?;
                    rr.img.save_png(&out).map_err(|e| e.to_string())?;
                    println!("{} ← tick {tick}（主体可见 {}/{}，lumaStd {:.3}）", out.display(), d.visible, d.subjects, d.luma_std);
                    continue;
                }
                let name = a.kv.get("name").and_then(|v| v.first()).cloned().unwrap_or_else(|| doc.id.clone());
                let mut inputs = BTreeMap::new();
                for (i, file) in files.iter().enumerate() { inputs.insert(format!("terrain.{i}"), hash_file(file)); }
                inputs.insert("replay".into(), hash_file(&rp));
                inputs.insert("visuals".into(), hash_file(&vp));
                inputs.insert("stage".into(), hash_file(&sp));
                inputs.insert("shot".into(), hash_file(&sh));
                let out = session::Output { dir: a.get("out")?, name: if a.all("shot").len() > 1 { doc.id.clone() } else { name }, video: !a.flag("no-video"), keyframes: !a.flag("no-keyframes"), inputs };
                let mut doc = doc;
                if a.flag("no-particles") {
                    doc.particles = false;
                }
                let rep = session::run(&p, doc, &out, Some(rr))?;
                println!(
                    "{}：{} 帧，可见率 {:.1}%，事件同步 {}/{}，空帧 {}，{:.2} ms/帧",
                    out.name,
                    rep["timeMap"]["frames"],
                    rep["visibility"]["ratio"].as_f64().unwrap_or(0.0) * 100.0,
                    rep["eventSync"]["visualActiveOnEventFrame"],
                    rep["eventSync"]["checked"],
                    rep["visibility"]["blankFrames"],
                    rep["perf"]["renderMsPerFrame"].as_f64().unwrap_or(0.0)
                );
            }
            let _ = scene::opts_default;
            Ok(())
        }
        _ => Err("用法：studio-director <fixture|validate|plan|render|still|preview> ...（见源码头注释）".into()),
    }
}
