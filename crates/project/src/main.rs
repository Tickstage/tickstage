use serde_json::{json, Value};
use std::{env, fs, path::Path, process::ExitCode};
use tickstage_project::*;

const USAGE:&str="tickstage-project validate <dir> [--strict] | describe <dir> | materialize <dir> (--encounter <id> | --fx <id>) [--variant <v>] --out <file> | schema <project|mob|skill|drop|encounter|status|fx-ref>";
fn error(code: &str, message: impl ToString) -> Value {
    json!({"ok":false,"errors":[{"code":code,"message":message.to_string()}]})
}
fn failed(ds: ProjectDiagnostics) -> Value {
    json!({"ok":false,"errors":ds.errors,"warnings":ds.warnings})
}
fn run(args: &[String]) -> Result<Value, Value> {
    let usage = || error("usage", USAGE);
    let [op, path, rest @ ..] = args else {
        return Err(usage());
    };
    let root = Path::new(path);
    match op.as_str() {
        "validate" if rest.is_empty() || rest == ["--strict"] => {
            Ok(json!(validate_project(root, !rest.is_empty())))
        }
        "describe" if rest.is_empty() => {
            let p = load_project(root).map_err(failed)?;
            Ok(
                json!({"ok":true,"manifest":p.ir.manifest,"combat":p.ir.combat,"sourceMap":p.source_map,"inputHashes":p.input_hashes,"warnings":p.warnings}),
            )
        }
        "schema" if rest.is_empty() => Ok(json_schema(match path.as_str() {
            "project" => SchemaTopic::Project,
            "mob" => SchemaTopic::Mob,
            "skill" => SchemaTopic::Skill,
            "drop" => SchemaTopic::Drop,
            "encounter" => SchemaTopic::Encounter,
            "status" => SchemaTopic::Status,
            "fx-ref" => SchemaTopic::FxRef,
            _ => return Err(usage()),
        })),
        "materialize" => {
            let (mut out, mut variant, mut selection) = (None, None, None);
            for pair in rest.chunks(2) {
                let [k, v] = pair else { return Err(usage()) };
                match k.as_str() {
                    "--out" if out.is_none() => out = Some(Path::new(v)),
                    "--variant" if variant.is_none() => variant = Some(v.as_str()),
                    "--encounter" | "--fx" if selection.is_none() => {
                        selection = Some((k.as_str(), v))
                    }
                    _ => return Err(usage()),
                }
            }
            let out = out.ok_or_else(usage)?;
            let (kind, id) = selection.ok_or_else(usage)?;
            let p = load_project(root).map_err(failed)?;
            let (data, mut report) = if kind == "--encounter" {
                let m = materialize_encounter(&p.ir, id, variant).map_err(failed)?;
                (
                    m.encounter,
                    json!({"meta":m.meta,"fxBindings":m.fx_bindings}),
                )
            } else {
                let m = materialize_fx_scene(&p.ir, id, variant).map_err(failed)?;
                (
                    m.input,
                    json!({"kind":m.kind,"baseDir":m.base_dir,"materialTracks":m.material_tracks}),
                )
            };
            if let Some(dir) = out.parent() {
                fs::create_dir_all(dir).map_err(|e| error("io", e))?;
            }
            fs::write(out, format!("{data:#}\n")).map_err(|e| error("io", e))?;
            report["ok"] = json!(true);
            report["out"] = json!(out);
            report["warnings"] = json!(p.warnings);
            Ok(report)
        }
        _ => Err(usage()),
    }
}
fn main() -> ExitCode {
    let v = run(&env::args().skip(1).collect::<Vec<_>>()).unwrap_or_else(|e| e);
    println!("{v}");
    if v["ok"] == false {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
