//! studio-choreo: validate / sample / export choreography timelines.
//!
//! Exit codes: 0 ok, 1 invalid timeline/inputs, 2 usage, 3 IO or sampling error.

use std::process::ExitCode;
use studio_choreography::{parse_inputs, parse_timeline, svg, Issue, Plan, Viewer};

const USAGE: &str = "usage:
  studio-choreo validate <timeline.json> [--strict]
  studio-choreo frame    <timeline.json> --tick T [--viewer V] [--inputs F] [--no-pose] [--out F]
  studio-choreo events   <timeline.json> [--from A] [--to B] [--viewer V] [--inputs F] [--out F]
  studio-choreo export   <timeline.json> [--fps N] [--viewer V] [--inputs F] [--no-pose] [--out F]
  studio-choreo preview  <timeline.json> --tick T [--viewer V] [--inputs F] [--yaw D] [--pitch D] [--size PX] --out F.svg
  studio-choreo summary  <timeline.json> [--inputs F]
viewer V: <actor>:first | <actor>:third | spectator   (default: spectator)";

struct Args {
    cmd: String,
    file: String,
    opts: Vec<(String, Option<String>)>,
}

impl Args {
    fn get(&self, k: &str) -> Option<&str> {
        self.opts.iter().find(|(n, _)| n == k).and_then(|(_, v)| v.as_deref())
    }
    fn flag(&self, k: &str) -> bool {
        self.opts.iter().any(|(n, _)| n == k)
    }
    fn num(&self, k: &str) -> Result<Option<f64>, String> {
        self.get(k).map(|v| v.parse::<f64>().map_err(|_| format!("--{k} expects a number"))).transpose()
    }
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let cmd = it.next().ok_or("missing command")?;
    let file = it.next().ok_or("missing timeline file")?;
    let mut opts = Vec::new();
    let rest: Vec<String> = it.collect();
    let mut i = 0;
    while i < rest.len() {
        let k = rest[i].strip_prefix("--").ok_or_else(|| format!("unexpected argument `{}`", rest[i]))?.to_string();
        let bool_flag = matches!(k.as_str(), "strict" | "no-pose");
        if bool_flag {
            opts.push((k, None));
            i += 1;
        } else {
            let v = rest.get(i + 1).ok_or_else(|| format!("--{k} needs a value"))?.clone();
            opts.push((k, Some(v)));
            i += 2;
        }
    }
    Ok(Args { cmd, file, opts })
}

fn issues_json(ok: bool, errors: &[Issue], warnings: &[Issue]) -> String {
    serde_json::to_string_pretty(&serde_json::json!({ "ok": ok, "errors": errors, "warnings": warnings })).unwrap_or_default()
}

fn write_out(args: &Args, text: &str) -> Result<(), String> {
    match args.get("out") {
        Some(path) => std::fs::write(path, text).map_err(|e| format!("write {path}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

enum Fail {
    Invalid(String),
    Usage(String),
    Io(String),
}

fn run() -> Result<(), Fail> {
    let args = parse_args().map_err(Fail::Usage)?;
    let text = std::fs::read_to_string(&args.file).map_err(|e| Fail::Io(format!("read {}: {e}", args.file)))?;
    let parsed = match parse_timeline(&text) {
        Ok(p) => p,
        Err(errors) => return Err(Fail::Invalid(issues_json(false, &errors, &[]))),
    };
    if args.cmd == "validate" {
        let strict = args.flag("strict");
        let ok = !strict || parsed.warnings.is_empty();
        let out = issues_json(ok, &[], &parsed.warnings);
        return if ok { write_out(&args, &out).map_err(Fail::Io) } else { Err(Fail::Invalid(out)) };
    }
    let inputs = match args.get("inputs") {
        Some(path) => {
            let t = std::fs::read_to_string(path).map_err(|e| Fail::Io(format!("read {path}: {e}")))?;
            Some(parse_inputs(&t).map_err(|errs| Fail::Invalid(issues_json(false, &errs, &[])))?)
        }
        None => None,
    };
    let plan = Plan::build(&parsed.timeline, inputs.as_ref()).map_err(|errs| Fail::Invalid(issues_json(false, &errs, &[])))?;
    for w in &plan.issues {
        eprintln!("{w}");
    }
    let viewer = match args.get("viewer") {
        Some(v) => Viewer::parse(v).ok_or_else(|| Fail::Usage(format!("bad --viewer `{v}`")))?,
        None => Viewer::spectator(),
    };
    let pretty = |v: &dyn erased::Ser| v.json();
    match args.cmd.as_str() {
        "frame" | "preview" => {
            let tick = args.num("tick").map_err(Fail::Usage)?.ok_or_else(|| Fail::Usage("--tick is required".into()))?;
            let frame = plan.sample_with(tick, &viewer, !args.flag("no-pose")).map_err(|e| Fail::Io(e.0))?;
            if args.cmd == "frame" {
                write_out(&args, &pretty(&frame)).map_err(Fail::Io)
            } else {
                if args.get("out").is_none() {
                    return Err(Fail::Usage("preview needs --out".into()));
                }
                let yaw = args.num("yaw").map_err(Fail::Usage)?.unwrap_or(35.0);
                let pitch = args.num("pitch").map_err(Fail::Usage)?.unwrap_or(22.0);
                let size = args.num("size").map_err(Fail::Usage)?.unwrap_or(640.0) as u32;
                write_out(&args, &svg::frame_svg(&frame, yaw, pitch, plan.ground_y, size.clamp(64, 4096))).map_err(Fail::Io)
            }
        }
        "events" => {
            let from = args.num("from").map_err(Fail::Usage)?.unwrap_or(0.0) as u32;
            let to = args.num("to").map_err(Fail::Usage)?.map_or(plan.duration_ticks + 1, |v| v as u32);
            let viewer = args.get("viewer").map(|_| viewer.clone());
            let ev: Vec<_> = plan.events_between(from, to, viewer.as_ref()).into_iter().cloned().collect();
            write_out(&args, &pretty(&ev)).map_err(Fail::Io)
        }
        "export" => {
            let fps = args.num("fps").map_err(Fail::Usage)?.unwrap_or(20.0) as u32;
            let ex = plan.export(fps, &viewer, !args.flag("no-pose")).map_err(|e| Fail::Usage(e.0))?;
            write_out(&args, &pretty(&ex)).map_err(Fail::Io)
        }
        "summary" => {
            let objects: Vec<_> = plan
                .objects
                .iter()
                .map(|o| serde_json::json!({ "id": o.id, "owner": o.owner, "spawn": o.spawn, "end": o.end, "rig": plan.lib.rigs[o.rig].id, "swaps": o.skins.len() - 1, "moves": o.motions.len() }))
                .collect();
            let scopes: Vec<_> = plan.scopes.iter().skip(1).map(|s| serde_json::json!({ "id": s.id, "script": s.script, "start": s.start, "detached": s.detached, "cancelledAt": s.cancelled_at })).collect();
            let mut kinds = std::collections::BTreeMap::new();
            for e in &plan.events {
                *kinds.entry(e.kind).or_insert(0u32) += 1;
            }
            let v = serde_json::json!({ "timeline": plan.id, "durationTicks": plan.duration_ticks, "objects": objects, "scopes": scopes, "eventKinds": kinds, "issues": plan.issues });
            write_out(&args, &pretty(&v)).map_err(Fail::Io)
        }
        other => Err(Fail::Usage(format!("unknown command `{other}`"))),
    }
}

mod erased {
    pub trait Ser {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Ser for T {
        fn json(&self) -> String {
            serde_json::to_string_pretty(self).unwrap_or_default()
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail::Invalid(json)) => {
            println!("{json}");
            ExitCode::from(1)
        }
        Err(Fail::Usage(m)) => {
            eprintln!("{m}\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Fail::Io(m)) => {
            eprintln!("{m}");
            ExitCode::from(3)
        }
    }
}
