//! 交接目录的逐帧对照（真实导演层 vs Paper 语义），写出 parity.replay.json。
//!
//!   cargo run --release --example handoff_parity -- <交接目录> <输出 json>
//!
//! 交接目录需含 director/replay.json 与 director/stage.json（handoff 时给 --replay / --stage）。

#[path = "../tests/parity/mod.rs"]
mod parity;

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(dir), Some(out)) = (args.first(), args.get(1)) else {
        eprintln!("用法：handoff_parity <交接目录> <输出 json>");
        return ExitCode::from(2);
    };
    let v = parity::replay_parity(&PathBuf::from(dir));
    if let Err(e) = std::fs::write(out, serde_json::to_vec_pretty(&v).unwrap()) {
        eprintln!("{out}: {e}");
        return ExitCode::FAILURE;
    }
    let brief: serde_json::Map<String, serde_json::Value> = v["actors"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, a)| (k.clone(), serde_json::json!({ "animSameRate": a["animSameRate"], "frameExactRate": a["frameExactRate"], "directorOnly": a["directorOnly"] })))
        .collect();
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "directorCounts": v["directorCounts"], "actors": brief })).unwrap());
    ExitCode::SUCCESS
}
