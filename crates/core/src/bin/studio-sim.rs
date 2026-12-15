//! studio-sim: command-line front end for studio-core.

use std::process::ExitCode;
use studio_core::preview::{render_svg, PreviewOptions};
use studio_core::{load_scene_file, FrameClock, Parsed, Simulation};

const USAGE: &str = "\
studio-sim <command> <scene.json> [options]

commands:
  validate <scene> [--strict]           check a scene; prints errors/warnings as JSON
  frame    <scene> (--tick T | --seconds S) [--out FILE]
                                        sample one frame as JSON (fractional time allowed)
  hash     <scene> [--tick N]           state hash at integer tick N (default durationTicks)
  stats    <scene> [--every N]          visible particle count per N ticks (default 20)
  preview  <scene> (--tick T | --seconds S) --out FILE.svg [--width W] [--height H]
                                        debug SVG snapshot (not the production renderer)
  frames   <scene> --fps F              list frame times for a fixed frame rate

exit codes (same as the SDK CLI): 0 ok, 1 invalid scene, 2 usage/argument error, 3 io/simulation error";

/// Exit code plus message: 2 for usage errors, 3 for io/simulation errors.
struct CliError(u8, String);

impl From<String> for CliError {
    fn from(msg: String) -> Self {
        CliError(2, msg)
    }
}

impl From<&str> for CliError {
    fn from(msg: &str) -> Self {
        CliError(2, msg.to_string())
    }
}

fn runtime(e: impl std::fmt::Display) -> CliError {
    CliError(3, e.to_string())
}

struct Args {
    rest: Vec<String>,
}

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let before = self.rest.len();
        self.rest.retain(|a| a != name);
        before != self.rest.len()
    }
    fn value(&mut self, name: &str) -> Result<Option<String>, String> {
        match self.rest.iter().position(|a| a == name) {
            Some(i) if i + 1 < self.rest.len() => {
                let v = self.rest.remove(i + 1);
                self.rest.remove(i);
                Ok(Some(v))
            }
            Some(_) => Err(format!("{name} needs a value")),
            None => Ok(None),
        }
    }
    fn number(&mut self, name: &str) -> Result<Option<f64>, String> {
        self.value(name)?
            .map(|v| {
                v.parse::<f64>()
                    .map_err(|_| format!("{name}: {v:?} is not a number"))
            })
            .transpose()
    }
}

fn load(path: &str, strict: bool) -> Result<Parsed, ExitCode> {
    match load_scene_file(path) {
        Ok(p) if strict && !p.warnings.is_empty() => {
            let report = serde_json::json!({ "ok": false, "errors": p.warnings, "warnings": [] });
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Err(ExitCode::from(1))
        }
        Ok(p) => {
            for w in &p.warnings {
                eprintln!("warning: {w}");
            }
            Ok(p)
        }
        Err(e) => {
            let code = if e.has_code(studio_core::IssueCode::Io) {
                3
            } else {
                1
            };
            let report =
                serde_json::json!({ "ok": false, "errors": e.errors, "warnings": e.warnings });
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Err(ExitCode::from(code))
        }
    }
}

fn time_arg(args: &mut Args) -> Result<f64, String> {
    match (args.number("--tick")?, args.number("--seconds")?) {
        (Some(t), None) => Ok(t),
        (None, Some(s)) => Ok(s * 20.0),
        _ => Err("give exactly one of --tick or --seconds".into()),
    }
}

fn write_out(out: Option<String>, text: &str) -> Result<(), CliError> {
    match out {
        Some(path) => std::fs::write(&path, text).map_err(|e| runtime(format!("{path}: {e}"))),
        None => {
            use std::io::Write;
            // A closed pipe (e.g. `| head`) is not an error for the caller.
            let _ = writeln!(std::io::stdout().lock(), "{text}");
            Ok(())
        }
    }
}

fn run() -> Result<ExitCode, CliError> {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.len() < 2 || argv.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return Ok(if argv.is_empty() {
            ExitCode::from(2)
        } else {
            ExitCode::SUCCESS
        });
    }
    let cmd = argv.remove(0);
    let path = argv.remove(0);
    let mut args = Args { rest: argv };
    let strict = args.flag("--strict");
    let parsed = match load(&path, strict) {
        Ok(p) => p,
        Err(code) => return Ok(code),
    };

    match cmd.as_str() {
        "validate" => {
            let s = &parsed.scene;
            let report = serde_json::json!({
                "ok": true,
                "id": s.id,
                "durationTicks": s.duration_ticks,
                "blocks": s.blocks.len(),
                "emitters": s.emitters.len(),
                "displays": s.displays.len(),
                "peakParticleEstimate": s.peak_particle_estimate().round(),
                "warnings": parsed.warnings,
            });
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        "frame" => {
            let t = time_arg(&mut args)?;
            let out = args.value("--out")?;
            let mut sim = Simulation::new(parsed.scene);
            let frame = sim.frame_at(t).map_err(runtime)?;
            write_out(out, &serde_json::to_string(&frame).unwrap())?;
        }
        "hash" => {
            let mut sim = Simulation::new(parsed.scene);
            let tick = match args.number("--tick")? {
                Some(t) if t >= 0.0 && t.fract() == 0.0 => t as u32,
                Some(t) => return Err(format!("--tick {t} must be a non-negative integer").into()),
                None => sim.scene().duration_ticks,
            };
            sim.seek(tick).map_err(runtime)?;
            println!(
                "{{\"tick\":{tick},\"particles\":{},\"hash\":\"{:016x}\"}}",
                sim.particles().len(),
                sim.state_hash()
            );
        }
        "stats" => {
            let every = args.number("--every")?.unwrap_or(20.0).max(1.0) as u32;
            let mut sim = Simulation::new(parsed.scene);
            let started = std::time::Instant::now();
            let mut peak = 0usize;
            loop {
                peak = peak.max(sim.particles().len());
                if sim.tick() % every == 0 {
                    println!("tick {:>6}  visible {:>7}", sim.tick(), sim.visible_count());
                }
                if !sim.step() {
                    break;
                }
            }
            println!(
                "done: {} ticks, peak stored particles {peak}, {:.1} ms",
                sim.tick(),
                started.elapsed().as_secs_f64() * 1e3
            );
        }
        "preview" => {
            let t = time_arg(&mut args)?;
            let out = args.value("--out")?.ok_or("preview needs --out FILE.svg")?;
            let mut opts = PreviewOptions::default();
            if let Some(w) = args.number("--width")? {
                opts.width = w.clamp(16.0, 8192.0) as u32;
            }
            if let Some(h) = args.number("--height")? {
                opts.height = h.clamp(16.0, 8192.0) as u32;
            }
            let mut sim = Simulation::new(parsed.scene.clone());
            let frame = sim.frame_at(t).map_err(runtime)?;
            std::fs::write(&out, render_svg(&parsed.scene, &frame, &opts))
                .map_err(|e| runtime(format!("{out}: {e}")))?;
            eprintln!(
                "wrote {out} ({} particles, {} displays)",
                frame.particles.len(),
                frame.displays.len()
            );
        }
        "frames" => {
            let fps = args.number("--fps")?.ok_or("frames needs --fps")?;
            if fps.fract() != 0.0 || fps < 1.0 {
                return Err(format!("--fps {fps} must be a positive integer").into());
            }
            let clock = FrameClock::new(fps as u32, parsed.scene.duration_ticks)
                .map_err(|e| e.to_string())?;
            let times: Vec<f64> = (0..clock.frame_count())
                .map(|i| clock.time(i).ticks())
                .collect();
            println!(
                "{}",
                serde_json::json!({ "fps": clock.fps, "count": times.len(), "ticks": times })
            );
        }
        other => return Err(format!("unknown command {other:?}\n\n{USAGE}").into()),
    }
    if !args.rest.is_empty() {
        eprintln!("warning: ignored arguments {:?}", args.rest);
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(CliError(code, msg)) => {
            eprintln!("error: {msg}");
            ExitCode::from(code)
        }
    }
}
