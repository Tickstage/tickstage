//! `tickstage`（兼容旧名 `studio`）：单条命令出片。stdout 只输出一个 JSON 结果，退出码 0/1/2/3。
#![allow(clippy::result_large_err)]

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use serde_json::{json, Value};
use studio_cli::adapter::{coverage, AdaptOptions};
use studio_cli::diag::{exit, Failure, Partial};
use studio_cli::input::{prepare, BuildArgs, Env, InputSpec, Prepared};
use studio_cli::layers;
use studio_cli::portable::{self, Origin, PackOptions};
use studio_cli::timespec::TimeSpec;
use studio_cli::work::audio::{self, AudioSpec};
use studio_cli::work::{CoverSpec, RenderConfig, Session};
use studio_core::Simulation;
use studio_render::{ParticleBlend, VideoCodec};

const USAGE: &str = "\
Tickstage — 场景 / TS 脚本 / SDK 作品 → studio-core 仿真 → studio-render GPU 预览

用法: ./tickstage <命令> <输入> [选项]（旧入口 ./studio 仍可用，行为相同）

<输入> 三选一：
  scene.json                 已生成的 v1 场景 JSON（原样使用，不再经过 SDK）
  path/to/effect.ts          可信 TypeScript 效果脚本（经 node sdk/src/cli.ts build 生成）
  frost-bloom                examples/effects 下的 SDK 作品 id
  无论来源都由 studio-core 强制校验。
  也可以给作品目录（out/lib/<id>，写成路径）或便携包目录：先校验便携包再用其中的 scene.json，
  带依赖却没有便携包时报 portable_missing，不回退到原始路径。
  场景可带 x-layers 分层轨道（model / item-fx / vanilla-particles / spatial-fx / choreography），资源路径相对场景文件，
  见 docs/scene-layers.md；未接通或不渲染的特性一律写进 warnings，--strict 拒绝。

命令:
  render <输入> [--out DIR]          作品目录 DIR/<id>/：preview.mp4 cover.png filmstrip.png scene.json report.json
  png    <输入> --at T [--at T…] --out FILE|DIR
                                     指定时刻 PNG（多个时刻时 --out 为目录）
  strip  <输入> [--times LIST] --out FILE    关键帧条带 PNG
  video  <输入> --out FILE.mp4       只出 MP4（流式编码）
  batch  <源…> --out DIR             批量出作品目录，进程内复用同一 GPU 渲染器
                                     源：SDK batch 的 manifest.json、列表文件（每行一个输入，可带构建选项）或直接给输入
  validate <输入> [--strict]         只校验（不用 GPU），输出警告、未渲染内容与分层依赖
  stats  <输入> [--every N]          仿真统计（不用 GPU）：每 N tick 可见粒子数与峰值
  portable <输入|作品目录> --out DIR [--base DIR] [--asset-root DIR…] [--replace] [--audio CFG]
                                     生成独立便携包 DIR（scene.json + assets/ + portable.json），可复制到任意位置重放

构建选项（只对脚本 / 作品 id）: --seed N  --variant NAME  -p/--param k=v（可重复）  --params-json JSON  --id SCENE_ID
渲染选项: --size 1280x720  --fps 30  --msaa 4|1  --codec auto|videotoolbox|libx264|mpeg4  --bitrate KBPS
          --no-particles  --particle-blend alpha|additive
作品选项: --cover auto|T|LIST（默认 auto：按画面差异在视频中挑选；LIST 为候选关键时刻）  --strip LIST  --strip-count 6  --thumb-height PX  --replace  --strict
便携选项（render / batch）: 有 x-layers 依赖的作品默认另写 <id>/portable/ 并在 report.portable 给出入口；
          --asset-root DIR（可重复）放宽受控目录  --no-portable 不生成（作品不可脱离本机重放）
音效选项（render / batch / validate / portable）: --audio CFG  版本化音效配置（studio-scene-audio v1，docs/audio.md §13）：
          从 x-layers 的编舞/模型事件与配置里的中立事件混音，有声 MP4 作为 preview.mp4（视频流原样复制），
          另写 preview.wav、preview.report.json、audio.cues.json、audio.json，report.audio 逐事件给出结论；
          batch 列表行也可写 --audio CFG（相对列表文件）。便携包自带的配置自动使用。
          --no-audio 不混音  --audio-vanilla 允许本机原版 assets（STUDIO_AUDIO_ASSETS_ROOT/INDEX）试听，产物仅限本机
          不给 --audio 时行为与产物和以前逐字节一致
时间 T: 80（tick） 80t  2.5s  50%  end；LIST 为逗号分隔

stdout 为单个 JSON（失败时 {ok:false, stage, exitCode, errors, warnings}）。
退出码: 0 成功 / 1 场景非法或批量中有失败 / 2 用法错误或版本冲突 / 3 脚本、IO、GPU 或编码错误";

struct Args {
    rest: Vec<String>,
}

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let before = self.rest.len();
        self.rest.retain(|a| a != name);
        before != self.rest.len()
    }

    fn values(&mut self, names: &[&str]) -> Result<Vec<String>, Failure> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.rest.len() {
            if names.contains(&self.rest[i].as_str()) {
                if i + 1 >= self.rest.len() {
                    return Err(Failure::usage(format!("{} 需要一个值", self.rest[i])));
                }
                out.push(self.rest.remove(i + 1));
                self.rest.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(out)
    }

    fn value(&mut self, name: &str) -> Result<Option<String>, Failure> {
        let mut v = self.values(&[name])?;
        if v.len() > 1 {
            return Err(Failure::usage(format!("{name} 只能出现一次")));
        }
        Ok(v.pop())
    }

    fn number<T: std::str::FromStr>(&mut self, name: &str) -> Result<Option<T>, Failure> {
        self.value(name)?
            .map(|v| {
                v.parse::<T>()
                    .map_err(|_| Failure::usage(format!("{name}: {v:?} 不是合法数字")))
            })
            .transpose()
    }

    fn build_args(&mut self) -> Result<BuildArgs, Failure> {
        Ok(BuildArgs {
            seed: self.value("--seed")?,
            variant: self.value("--variant")?,
            params: self.values(&["-p", "--param"])?,
            params_json: self.value("--params-json")?,
            id: self.value("--id")?,
        })
    }

    /// 取出剩余位置参数；残留的 `--xxx` 视为未知选项。
    fn positionals(self) -> Result<Vec<String>, Failure> {
        if let Some(bad) = self.rest.iter().find(|a| a.starts_with('-') && a.len() > 1) {
            return Err(Failure::usage(format!("未知选项 {bad}")));
        }
        Ok(self.rest)
    }
}

fn render_config(a: &mut Args) -> Result<RenderConfig, Failure> {
    let mut c = RenderConfig::default();
    if let Some(s) = a.value("--size")? {
        let (w, h) = s
            .split_once(['x', 'X'])
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .ok_or_else(|| Failure::usage(format!("--size {s:?} 应为 WIDTHxHEIGHT")))?;
        c.width = w;
        c.height = h;
    }
    if let Some(v) = a.number("--fps")? {
        c.fps = v;
    }
    if let Some(v) = a.number("--msaa")? {
        c.msaa = v;
    }
    if let Some(v) = a.value("--codec")? {
        c.codec = match v.as_str() {
            "auto" => VideoCodec::Auto,
            "videotoolbox" | "h264_videotoolbox" => VideoCodec::VideoToolbox,
            "libx264" | "x264" => VideoCodec::Libx264,
            "mpeg4" => VideoCodec::Mpeg4,
            _ => return Err(Failure::usage(format!("--codec {v:?} 不支持"))),
        };
    }
    c.bitrate_kbps = a.number("--bitrate")?;
    c.adapt = AdaptOptions {
        particles: !a.flag("--no-particles"),
        particle_blend: match a.value("--particle-blend")?.as_deref() {
            None | Some("alpha") => ParticleBlend::Alpha,
            Some("additive") => ParticleBlend::Additive,
            Some(v) => {
                return Err(Failure::usage(format!(
                    "--particle-blend {v:?} 应为 alpha 或 additive"
                )))
            }
        },
    };
    if let Some(v) = a.value("--cover")? {
        c.cover = if v == "auto" {
            CoverSpec::Auto
        } else {
            let mut list = TimeSpec::parse_list(&v).map_err(Failure::usage)?;
            if list.len() == 1 {
                CoverSpec::At(list.remove(0))
            } else {
                CoverSpec::Among(list)
            }
        };
    }
    let strip = a.values(&["--strip", "--times"])?;
    if strip.len() > 1 {
        return Err(Failure::usage("--strip/--times 只能出现一次"));
    }
    if let Some(v) = strip.first() {
        c.strip = Some(TimeSpec::parse_list(v).map_err(Failure::usage)?);
    }
    if let Some(v) = a.number("--strip-count")? {
        c.strip_count = v;
    }
    c.thumb_height = a.number("--thumb-height")?;
    c.strict = a.flag("--strict");
    c.replace = a.flag("--replace");
    c.validate()?;
    Ok(c)
}

fn one_input(pos: Vec<String>, cmd: &str) -> Result<String, Failure> {
    match <[String; 1]>::try_from(pos) {
        Ok([x]) => Ok(x),
        Err(v) if v.is_empty() => Err(Failure::usage(format!("{cmd} 需要一个 <输入>"))),
        Err(v) => Err(Failure::usage(format!(
            "{cmd} 只接受一个 <输入>，多余的: {:?}",
            &v[1..]
        ))),
    }
}

fn require_out(out: Option<String>, cmd: &str) -> Result<PathBuf, Failure> {
    out.map(PathBuf::from)
        .ok_or_else(|| Failure::usage(format!("{cmd} 需要 --out")))
}

type Outcome = (Value, u8);

/// 解析（作品目录 / 便携包重定向并校验）后经 core 校验的输入。
struct Ready {
    p: Prepared,
    info: Option<Value>,
    origin: Option<Origin>,
    /// 便携包自带的音效配置。
    audio: Option<PathBuf>,
}

fn ready(spec: InputSpec, env: &Env) -> Result<Ready, Failure> {
    let r = portable::resolve(spec)?;
    let p = prepare(&r.spec, env)?;
    Ok(Ready {
        p,
        info: r.info,
        origin: r.origin,
        audio: r.audio,
    })
}

/// `--audio / --no-audio / --audio-vanilla`。
#[derive(Clone, Default)]
struct AudioCfg {
    path: Option<PathBuf>,
    none: bool,
    vanilla: bool,
}

fn audio_cfg(a: &mut Args) -> Result<AudioCfg, Failure> {
    let c = AudioCfg {
        path: a.value("--audio")?.map(PathBuf::from),
        none: a.flag("--no-audio"),
        vanilla: a.flag("--audio-vanilla"),
    };
    if c.none && (c.path.is_some() || c.vanilla) {
        return Err(Failure::usage(
            "--no-audio 不能与 --audio / --audio-vanilla 同时使用",
        ));
    }
    Ok(c)
}

/// 本作品用哪份音效配置：显式 `--audio`、便携包自带的配置，或不混音。两者都有且不是同一文件时报冲突。
fn pick_audio(c: &AudioCfg, bundled: Option<&Path>) -> Result<Option<AudioSpec>, Failure> {
    if c.none {
        return Ok(None);
    }
    let path = match (&c.path, bundled) {
        (Some(a), Some(b)) if a.canonicalize().ok() != b.canonicalize().ok() => {
            return Err(portable::audio_conflict(a, b));
        }
        (Some(a), _) => a.clone(),
        (None, Some(b)) => b.to_path_buf(),
        (None, None) if c.vanilla => {
            return Err(Failure::usage(
                "--audio-vanilla 需要同时给 --audio（或输入便携包自带音效配置）",
            ))
        }
        (None, None) => return Ok(None),
    };
    audio::load(&path, c.vanilla).map(Some)
}

fn with_input(mut v: Value, info: Option<Value>) -> Value {
    if let Some(i) = info {
        v["input"] = i;
    }
    v
}

/// render / batch 的便携包设置。
struct PortableCfg {
    enabled: bool,
    roots: Vec<PathBuf>,
}

fn portable_cfg(a: &mut Args) -> Result<PortableCfg, Failure> {
    Ok(PortableCfg {
        enabled: !a.flag("--no-portable"),
        roots: a
            .values(&["--asset-root"])?
            .into_iter()
            .map(PathBuf::from)
            .collect(),
    })
}

/// 出作品目录；成功后为有依赖（含音效）的作品生成 `<id>/portable/`。便携包失败则本作品算失败（产物保留，report 标明）。
fn render_one(
    s: &mut Session,
    input: Result<Ready, Failure>,
    out: &Path,
    pc: &PortableCfg,
    ac: &AudioCfg,
) -> (Value, Option<Failure>) {
    let r = match input {
        Ok(r) => r,
        Err(f) => return s.render_work(Err(f), out),
    };
    let sound = match pick_audio(ac, r.audio.as_deref()) {
        Ok(x) => x,
        Err(f) => {
            let mut v = f.to_json();
            v["status"] = json!("failed");
            v["id"] = json!(r.p.scene.id);
            return (with_input(v, r.info), Some(f));
        }
    };
    let final_dir = out.join(&r.p.scene.id);
    let abs = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    if pc.enabled && final_dir.exists() && abs(&r.p.base_dir).starts_with(abs(&final_dir)) {
        let f = Failure::usage(format!(
            "输入来自 {} 内的便携包，不能原地重渲到同一作品目录（换入时会删除它）",
            final_dir.display()
        ));
        return (f.to_json(), Some(f));
    }
    let keep = pc.enabled.then(|| r.p.clone());
    let (v, f) = s.render_work_with(Ok(r.p), out, sound.as_ref());
    let mut v = with_input(v, r.info);
    let Some(p) = keep.filter(|_| f.is_none()) else {
        return (v, f);
    };
    match portable::attach(
        &final_dir,
        &p,
        r.origin.as_ref(),
        &s.env,
        &pc.roots,
        sound.as_ref(),
    ) {
        Ok(Some(x)) => v["portable"] = x,
        Ok(None) => {
            v["portable"] = json!({ "selfContained": true, "entry": final_dir.join("scene.json") })
        }
        Err(e) => {
            v["ok"] = json!(false);
            v["portable"] = e.to_json();
            return (v, Some(e));
        }
    }
    (v, None)
}

fn ok(v: Value) -> Outcome {
    (v, exit::OK)
}

fn cmd_render(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let cfg = render_config(&mut a)?;
    let pc = portable_cfg(&mut a)?;
    let ac = audio_cfg(&mut a)?;
    let out = PathBuf::from(a.value("--out")?.unwrap_or_else(|| "out/works".into()));
    let input = one_input(a.positionals()?, "render")?;
    let mut s = Session::new(cfg, env);
    let r = ready(InputSpec::new(input, build), &s.env);
    let (v, f) = render_one(&mut s, r, &out, &pc, &ac);
    Ok((v, f.map_or(exit::OK, |f| f.exit)))
}

fn cmd_png(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let cfg = render_config(&mut a)?;
    let at: Vec<TimeSpec> = a
        .values(&["--at"])?
        .iter()
        .map(|v| TimeSpec::parse_list(v))
        .collect::<Result<Vec<_>, _>>()
        .map_err(Failure::usage)?
        .into_iter()
        .flatten()
        .collect();
    if at.is_empty() {
        return Err(Failure::usage("png 需要 --at T"));
    }
    let out = require_out(a.value("--out")?, "png")?;
    let input = one_input(a.positionals()?, "png")?;
    let mut s = Session::new(cfg, env);
    let Ready { p, info, .. } = ready(InputSpec::new(input, build), &s.env)?;
    let ticks = at
        .iter()
        .map(|t| t.resolve(p.scene.duration_ticks))
        .collect::<Result<Vec<_>, _>>()
        .map_err(Failure::usage)?;
    let paths: Vec<PathBuf> = if ticks.len() == 1 && out.extension().is_some_and(|e| e == "png") {
        vec![out]
    } else {
        ticks
            .iter()
            .map(|t| out.join(format!("{}@{}.png", p.scene.id, format_tick(*t))))
            .collect()
    };
    s.render_pngs(&p, &ticks, &paths)
        .map(|v| ok(with_input(v, info)))
}

fn format_tick(t: f64) -> String {
    let s = format!("{t:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn cmd_strip(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let cfg = render_config(&mut a)?;
    let out = require_out(a.value("--out")?, "strip")?;
    let input = one_input(a.positionals()?, "strip")?;
    let mut s = Session::new(cfg, env);
    let Ready { p, info, .. } = ready(InputSpec::new(input, build), &s.env)?;
    s.render_strip(&p, &out).map(|v| ok(with_input(v, info)))
}

fn cmd_video(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let cfg = render_config(&mut a)?;
    let out = require_out(a.value("--out")?, "video")?;
    let input = one_input(a.positionals()?, "video")?;
    let mut s = Session::new(cfg, env);
    let Ready { p, info, .. } = ready(InputSpec::new(input, build), &s.env)?;
    s.render_video(&p, &out).map(|v| ok(with_input(v, info)))
}

fn cmd_validate(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let strict = a.flag("--strict");
    let no_particles = a.flag("--no-particles");
    let ac = audio_cfg(&mut a)?;
    let input = one_input(a.positionals()?, "validate")?;
    let Ready {
        p,
        info,
        audio: bundled,
        ..
    } = ready(InputSpec::new(input, build), &env)?;
    let sound = pick_audio(&ac, bundled.as_deref())?;
    let opts = AdaptOptions {
        particles: !no_particles,
        ..Default::default()
    };
    // 分层只做 CPU 加载（解析、引用解析、依赖哈希、静态警告），与 render 的认领和警告一致。
    let loaded = layers::load(&p, &env)?;
    let mut warnings = p.sdk_warnings.clone();
    let mut list = coverage(&p.raw, &p.core_warnings, &loaded.claims(), &p.scene, &opts);
    list.extend(loaded.notices.iter().cloned());
    warnings.extend(list.iter().map(|n| n.to_value()));
    // 音效：提取台账并让 studio-audio 做解析、选音、解码检查（不写文件、不混音）。
    let audio_v = match &sound {
        Some(spec) => {
            let ex = audio::extract(&p, spec)?;
            warnings.extend(ex.notices.iter().map(|n| n.to_value()));
            let check = audio::check(&p, spec, &ex, &env)?;
            Some(audio::preview(spec, &ex, &env, Some(check)))
        }
        None => None,
    };
    let ok_ = !strict || warnings.is_empty();
    let mut v = json!({
        "ok": ok_, "id": p.scene.id, "title": p.title, "seed": p.scene.seed,
        "durationTicks": p.scene.duration_ticks, "sceneSha256": p.sha256, "source": p.source,
        "blocks": p.scene.blocks.len(), "emitters": p.scene.emitters.len(), "displays": p.scene.displays.len(),
        "peakParticleEstimate": p.scene.peak_particle_estimate(),
        "warnings": warnings,
    });
    if loaded.present {
        v["inputsSha256"] = json!(loaded.inputs_sha256);
        v["dependencies"] = loaded.dependencies_json();
        v["layers"] = json!(loaded.layers.iter().map(|l| l.report()).collect::<Vec<_>>());
    }
    if let Some(av) = audio_v {
        v["audio"] = av;
    }
    let v = with_input(v, info);
    Ok((v, if ok_ { exit::OK } else { exit::INVALID }))
}

fn cmd_stats(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let every: u32 = a.number("--every")?.unwrap_or(20);
    if every == 0 {
        return Err(Failure::usage("--every 必须 ≥ 1"));
    }
    let input = one_input(a.positionals()?, "stats")?;
    let Ready { p, info, .. } = ready(InputSpec::new(input, build), &env)?;
    let d = p.scene.duration_ticks;
    let mut sim = Simulation::new(p.scene.clone());
    let (mut peak, mut peak_tick, mut samples) = (0usize, 0u32, Vec::new());
    for t in 0..=d {
        if t > 0 {
            sim.step();
        }
        let n = sim.visible_count();
        if n > peak {
            peak = n;
            peak_tick = t;
        }
        if t % every == 0 || t == d {
            samples.push(json!({ "tick": t, "visible": n }));
        }
    }
    Ok(ok(with_input(
        json!({
            "ok": true, "id": p.scene.id, "title": p.title, "durationTicks": d, "sceneSha256": p.sha256,
            "peakVisible": peak, "peakTick": peak_tick, "every": every, "samples": samples,
            "stateHash": format!("{:016x}", sim.state_hash()),
        }),
        info,
    )))
}

fn cmd_portable(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let build = a.build_args()?;
    let out = require_out(a.value("--out")?, "portable")?;
    let base = a.value("--base")?.map(PathBuf::from);
    let ac = audio_cfg(&mut a)?;
    if ac.vanilla {
        return Err(Failure::usage(
            "portable 不打包原版资源，不接受 --audio-vanilla",
        ));
    }
    let opts = PackOptions {
        roots: a
            .values(&["--asset-root"])?
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        replace: a.flag("--replace"),
        audio: ac.path,
        no_audio: ac.none,
    };
    let input = one_input(a.positionals()?, "portable")?;
    portable::command(InputSpec::new(input, build), base, &env, &out, &opts).map(ok)
}

struct Job {
    label: String,
    input: Result<InputSpec, Failure>,
    /// 列表行自己的音效选项（`--audio` 相对列表文件目录）；`None` 用批量命令行的设置。
    audio: Option<AudioCfg>,
}

fn manifest_jobs(path: &Path, v: &Value, env: &Env) -> Vec<Job> {
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let scenes = v["scenes"].as_array().cloned().unwrap_or_default();
    scenes
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let label = format!("{}#scenes[{i}]", path.display());
            let mut extra = json!({ "file": env.display_path(path) });
            for k in ["sceneId", "effect", "variant", "seed", "params", "sha256", "sdkVersion"] {
                if let Some(x) = e.get(k) {
                    extra[k] = x.clone();
                }
            }
            let ok_ = e.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let out = e.get("out").and_then(Value::as_str);
            let input = match (ok_, out) {
                (true, Some(out)) => Ok(InputSpec {
                    reference: out.to_string(),
                    build: BuildArgs::default(),
                    base: Some(base.clone()),
                    extra: Some(extra),
                    expect_sha256: e.get("sha256").and_then(Value::as_str).map(str::to_string),
                }),
                _ => {
                    let errors = e
                        .get("errors")
                        .and_then(Value::as_array)
                        .cloned()
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| vec![json!({"code": "sdk_failed", "message": "manifest 条目未成功生成场景"})]);
                    Err(Failure::with_errors("sdk", exit::INVALID, errors).partial(Partial {
                        id: e.get("sceneId").and_then(Value::as_str).map(str::to_string),
                        title: e.get("title").and_then(Value::as_str).map(str::to_string),
                        seed: e.get("seed").and_then(Value::as_u64),
                        ..Default::default()
                    }))
                }
            };
            Job {
                label,
                input,
                audio: None,
            }
        })
        .collect()
}

fn list_jobs(path: &Path, text: &str) -> Vec<Job> {
    let base = path.parent().map(Path::to_path_buf).unwrap_or_default();
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|(n, l)| {
            let label = format!("{}:{}", path.display(), n + 1);
            let mut a = Args {
                rest: l.split_whitespace().map(str::to_string).collect(),
            };
            let mut audio = None;
            let input = a.build_args().and_then(|b| {
                let mut ac = audio_cfg(&mut a)?;
                if ac.path.is_some() || ac.none || ac.vanilla {
                    ac.path = ac
                        .path
                        .map(|p| if p.is_relative() { base.join(p) } else { p });
                    audio = Some(ac);
                }
                let r = one_input(a.positionals()?, "列表行")?;
                Ok(InputSpec {
                    base: Some(base.clone()),
                    ..InputSpec::new(r, b)
                })
            });
            Job {
                label,
                input,
                audio,
            }
        })
        .collect()
}

fn cmd_batch(mut a: Args, env: Env) -> Result<Outcome, Failure> {
    let t0 = Instant::now();
    let build = a.build_args()?;
    let cfg = render_config(&mut a)?;
    let pc = portable_cfg(&mut a)?;
    let ac = audio_cfg(&mut a)?;
    let out = require_out(a.value("--out")?, "batch")?;
    let sources = a.positionals()?;
    if sources.is_empty() {
        return Err(Failure::usage(
            "batch 需要至少一个源（manifest.json、列表文件或输入）",
        ));
    }
    let mut jobs = Vec::new();
    for src in &sources {
        let path = Path::new(src);
        let lower = src.to_ascii_lowercase();
        if lower.ends_with(".json") && path.is_file() {
            let manifest = std::fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .filter(|v| v.get("scenes").is_some_and(Value::is_array));
            if let Some(m) = manifest {
                jobs.extend(manifest_jobs(path, &m, &env));
                continue;
            }
        }
        if (lower.ends_with(".txt") || lower.ends_with(".list")) && path.is_file() {
            let text = std::fs::read_to_string(path)
                .map_err(|e| Failure::io("input", &format!("读取 {src}"), e))?;
            jobs.extend(list_jobs(path, &text));
            continue;
        }
        jobs.push(Job {
            label: src.clone(),
            input: Ok(InputSpec::new(src.clone(), build.clone())),
            audio: None,
        });
    }

    let mut s = Session::new(cfg, env);
    let mut results = Vec::new();
    let mut failed = 0;
    for (index, job) in jobs.into_iter().enumerate() {
        let input = job.input.and_then(|spec| ready(spec, &s.env));
        let jac = job.audio.unwrap_or_else(|| ac.clone());
        let run = std::panic::catch_unwind(AssertUnwindSafe(|| {
            render_one(&mut s, input, &out, &pc, &jac)
        }));
        let (mut v, f) = match run {
            Ok(x) => x,
            Err(panic) => {
                s.discard_renderer();
                let msg = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".into());
                let f = Failure::new("render", exit::RUNTIME, "panic", msg);
                (f.to_json(), Some(f))
            }
        };
        if f.is_some() {
            failed += 1;
        }
        v["index"] = json!(index);
        v["label"] = json!(job.label);
        eprintln!(
            "[{}] {} {}",
            index,
            if f.is_some() { "FAILED" } else { "ok" },
            v.get("id").and_then(Value::as_str).unwrap_or(&job.label)
        );
        results.push(v);
    }
    let v = json!({
        "ok": failed == 0, "outDir": out, "total": results.len(), "succeeded": results.len() - failed,
        "failed": failed, "adapter": s.adapter_summary(), "elapsedMs": t0.elapsed().as_millis() as u64,
        "jobs": results,
    });
    Ok((v, if failed == 0 { exit::OK } else { exit::INVALID }))
}

fn run(argv: Vec<String>) -> Outcome {
    let env = Env::from_env();
    let mut it = argv.into_iter();
    let cmd = it.next();
    let a = Args { rest: it.collect() };
    let result = match cmd.as_deref() {
        None | Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            std::process::exit(if cmd.is_some() { 0 } else { 2 });
        }
        Some("render") => cmd_render(a, env),
        Some("png" | "frame") => cmd_png(a, env),
        Some("strip") => cmd_strip(a, env),
        Some("video") => cmd_video(a, env),
        Some("batch") => cmd_batch(a, env),
        Some("validate") => cmd_validate(a, env),
        Some("stats") => cmd_stats(a, env),
        Some("portable") => cmd_portable(a, env),
        Some(c) => Err(Failure::usage(format!("未知命令 {c:?}"))),
    };
    match result {
        Ok(o) => o,
        Err(f) => (f.to_json(), f.exit),
    }
}

pub fn main() -> ExitCode {
    let (v, code) = run(std::env::args().skip(1).collect());
    println!(
        "{}",
        serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".into())
    );
    ExitCode::from(code)
}
