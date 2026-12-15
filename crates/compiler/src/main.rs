use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
};
use tickstage_compiler::*;

fn usage() -> CompileError {
    CompileError::new("usage",concat!(
        "capabilities [--target ID] | check PROJECT [--targets LIST] | ",
        "compile PROJECT --targets LIST --out DIR [--accept TARGET:FEATURE:ACTION:REASON] ",
        "[--model-provider modelengine|ember] | verify DIST | import mythicmobs DIR --out PROJECT [--strict]"
    ))
}
fn run() -> Result<Value> {
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or_else(usage)?;
    let mut next = || args.next().ok_or_else(usage);
    match command.as_str() {
        "capabilities" => {
            let targets = match next() {
                Err(_) => TargetId::ALL.to_vec(),
                Ok(flag) if flag == "--target" => vec![next()?.parse()?],
                _ => return Err(usage()),
            };
            if next().is_ok() {
                return Err(usage());
            }
            Ok(
                json!({"ok":true,"targets":targets.into_iter().map(capabilities).collect::<Vec<_>>()}),
            )
        }
        "verify" => {
            let dir = next()?;
            if next().is_ok() {
                return Err(usage());
            }
            verify(Path::new(&dir))
        }
        "import" => {
            if next()? != "mythicmobs" {
                return Err(usage());
            }
            let dir = next()?;
            if next()? != "--out" {
                return Err(usage());
            }
            let out = next()?;
            let strict = match next() {
                Err(_) => false,
                Ok(v) if v == "--strict" => true,
                _ => return Err(usage()),
            };
            if next().is_ok() {
                return Err(usage());
            }
            importers::mythicmobs::import(Path::new(&dir), Path::new(&out), strict)
        }
        "check" | "compile" => {
            let project = next()?;
            let mut targets: Option<BTreeSet<TargetId>> = None;
            let mut out = None;
            let mut accept = Acceptances::new();
            let mut provider = None;
            while let Ok(flag) = next() {
                match flag.as_str() {
                    "--targets" if targets.is_none() => {
                        let list = next()?;
                        targets = Some(if list == "all" {
                            TargetId::ALL.into_iter().collect()
                        } else {
                            list.split(',').map(str::parse).collect::<Result<_>>()?
                        });
                    }
                    "--model-provider" if provider.is_none() => provider = Some(next()?),
                    "--out" if out.is_none() && command == "compile" => {
                        out = Some(PathBuf::from(next()?))
                    }
                    "--accept" => {
                        let item = next()?;
                        let mut it = item.splitn(4, ':');
                        let target = it.next().ok_or_else(usage)?.parse()?;
                        accept.entry(target).or_default().push(Acceptance {
                            feature: it.next().ok_or_else(usage)?.into(),
                            action: it.next().ok_or_else(usage)?.into(),
                            reason: it.next().ok_or_else(usage)?.into(),
                        });
                    }
                    _ => return Err(usage()),
                }
            }
            if command == "compile" && (out.is_none() || targets.is_none()) {
                return Err(usage());
            }
            let loaded = tickstage_project::load_project(Path::new(&project))?;
            let targets = targets.unwrap_or_else(|| {
                if !loaded.ir.manifest.fields.contains_key("targets") {
                    return BTreeSet::from([TargetId::StudioCombat]);
                }
                TargetId::ALL
                    .into_iter()
                    .filter(|t| t.config(&loaded.ir)["enabled"] == true)
                    .collect()
            });
            let plan = CompilePlan::new(&loaded.ir, targets, provider.as_deref())?;
            compile(&loaded, &plan, &accept, out.as_deref())
        }
        _ => Err(usage()),
    }
}
fn main() -> ExitCode {
    let doc = match std::panic::catch_unwind(run) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => json!({"ok":false,"status":"error","code":e.code,"error":e}),
        Err(_) => json!({"ok":false,"status":"error","code":"internal"}),
    };
    println!("{doc}");
    if doc["ok"] == true {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
