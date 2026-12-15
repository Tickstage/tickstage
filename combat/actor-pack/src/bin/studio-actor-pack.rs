//! studio-actor-pack 命令行：
//!   build <manifest.json> --out <dir> [--merge <resourcepack.zip>] [--no-preview]
//!   inspect <file.bbmodel> [--forward -z] [--max-parts N]
//!   gen-samples <dir> [--handoff]
//!   handoff <manifest.json> --out <new dir> [--base-visuals V] [--stage S] [--replay R] [--merge <resourcepack.zip>]
//!           [--fx-playback <x.fxp.json>]... [--shot <shot.json>]... [--no-preview]

use std::path::PathBuf;
use std::process::ExitCode;

use studio_actor_pack::bundle::{self, BuildOptions};
use studio_actor_pack::compile::{self, CompileOptions};
use studio_actor_pack::handoff::{self, HandoffOptions};
use studio_actor_pack::{pack, samples};

fn usage() -> ExitCode {
    eprintln!(
        "用法：\n  studio-actor-pack build <manifest.json> --out <dir> [--merge <resourcepack.zip>] [--no-preview]\n  \
         studio-actor-pack inspect <file.bbmodel> [--forward -z] [--max-parts N]\n  studio-actor-pack gen-samples <dir> [--handoff]\n  \
         studio-actor-pack handoff <manifest.json> --out <new dir> [--base-visuals V] [--stage S] [--replay R] [--merge zip] [--fx-playback F]... [--shot F]... [--no-preview]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { return usage() };
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let flags = |name: &str| -> Vec<PathBuf> { args.windows(2).filter(|w| w[0] == name).map(|w| PathBuf::from(&w[1])).collect() };
    match cmd.as_str() {
        "build" => {
            let (Some(manifest), Some(out)) = (args.get(1), flag("--out")) else { return usage() };
            let o = BuildOptions {
                manifest: PathBuf::from(manifest),
                out: PathBuf::from(out),
                merge: flag("--merge").map(PathBuf::from),
                preview: !args.iter().any(|a| a == "--no-preview"),
            };
            match bundle::build(&o) {
                Ok(b) => {
                    println!("{}", serde_json::to_string_pretty(&b.report).unwrap());
                    ExitCode::SUCCESS
                }
                Err(r) => {
                    eprintln!("{}", serde_json::to_string_pretty(&r).unwrap());
                    ExitCode::FAILURE
                }
            }
        }
        "inspect" => {
            let Some(path) = args.get(1) else { return usage() };
            let src = match std::fs::read(path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{path}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let id = compile::sanitize(PathBuf::from(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default().as_str());
            let opts = CompileOptions {
                id,
                namespace: "studioactor".into(),
                forward_neg_z: flag("--forward").as_deref() == Some("-z"),
                scale: 1.0,
                max_parts: flag("--max-parts").and_then(|s| s.parse().ok()).unwrap_or(24),
                actions: vec![],
                source_name: path.clone(),
                source_sha256: pack::sha256_hex(&src),
            };
            let c = compile::compile(&String::from_utf8_lossy(&src), &opts);
            println!("{}：{} 个部件（实体 {} 含名牌），{} 个片段", c.id, c.plan.parts.len(), c.plan.parts.len() + 1, c.plan.clips.len());
            for p in &c.plan.parts {
                println!("  part {:<16} {:>2} cube  fit {:.3}  骨骼 {:?}{}", p.name, p.elements.len(), p.fit, p.bones, if p.emissive() { "  [自发光]" } else { "" });
            }
            for (a, k) in &c.plan.actions {
                println!("  action {a:<10} → {k}");
            }
            for d in &c.diagnostics {
                println!("  {d}");
            }
            if c.ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
        }
        "gen-samples" => {
            let Some(dir) = args.get(1) else { return usage() };
            let dir = PathBuf::from(dir);
            if let Err(e) = std::fs::create_dir_all(&dir) {
                eprintln!("{}: {e}", dir.display());
                return ExitCode::FAILURE;
            }
            let set = if args.iter().any(|a| a == "--handoff") { samples::handoff_all() } else { samples::all() };
            for (name, v) in set {
                let bytes = samples::to_bytes(&v);
                if let Err(e) = std::fs::write(dir.join(&name), &bytes) {
                    eprintln!("{name}: {e}");
                    return ExitCode::FAILURE;
                }
                println!("{name}  {} 字节  sha256 {}", bytes.len(), pack::sha256_hex(&bytes));
            }
            ExitCode::SUCCESS
        }
        "handoff" => {
            let (Some(manifest), Some(out)) = (args.get(1), flag("--out")) else { return usage() };
            let o = HandoffOptions {
                manifest: PathBuf::from(manifest),
                out: PathBuf::from(out),
                base_visuals: flag("--base-visuals").map(PathBuf::from),
                stage: flag("--stage").map(PathBuf::from),
                replay: flag("--replay").map(PathBuf::from),
                merge: flag("--merge").map(PathBuf::from),
                fx_playbacks: flags("--fx-playback"),
                shots: flags("--shot"),
                preview: !args.iter().any(|a| a == "--no-preview"),
            };
            let (r, code) = match handoff::handoff(&o) {
                Ok(r) => (r, ExitCode::SUCCESS),
                Err(r) => (r, ExitCode::FAILURE),
            };
            let brief = serde_json::json!({
                "ok": r["ok"], "stage": r.get("stage"), "problems": r.get("problems"), "issueCounts": r.get("issueCounts"),
                "coverage": r["coverage"].get("sameModelBothSides").map(|n| format!("{n}/{} 个回放 model 两端同源", r["coverage"]["replayModels"])),
                "budget": r["budget"].get("observedPeak").map(|p| format!("峰值 {p}/{}", r["budget"]["maxEntitiesPerSession"])),
                "errors": r["issues"].as_array().map(|a| a.iter().filter(|i| i["severity"] == "error").cloned().collect::<Vec<_>>()),
                "report": "handoff.json",
            });
            println!("{}", serde_json::to_string_pretty(&brief).unwrap());
            code
        }
        _ => usage(),
    }
}
