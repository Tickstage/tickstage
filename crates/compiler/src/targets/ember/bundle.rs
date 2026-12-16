use super::*;
use crate::artifact::{relative, TempDir};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};
use studio_actor_pack::pack::sha256_hex;

fn configured(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

// Loading somebody else's project is not permission to execute its files.
// The caller selects the tool, or explicitly trusts the project's relative path.
pub(super) fn compiler(ctx: &CompileContext) -> Option<PathBuf> {
    configured("TICKSTAGE_EMBER_COMPILER")
        .or_else(|| configured("EMBER_COMPILER_BIN"))
        .or_else(|| {
            ctx.config["compiler"]
                .as_str()
                .filter(|_| {
                    env::var("TICKSTAGE_EMBER_TRUST_PROJECT_COMPILER").as_deref() == Ok("1")
                })
                .map(|p| ctx.project.root.join(p))
        })
}

fn invoke(program: &Path, args: &[&str], cwd: &Path, stage: &'static str) -> Result<()> {
    let executable = program
        .canonicalize()
        .map_err(|e| CompileError::new(stage, e.to_string()))?;
    let tool = ExternalToolRunner {
        timeout: Duration::from_secs(120),
    };
    let result = tool.run(&executable, args, cwd)?;
    // Unknown skips are never success. Tool output contains local paths and
    // timing, so keep it out of the hashed delivery.
    let bad = result
        .stdout
        .lines()
        .chain(result.stderr.lines())
        .find(|line| {
            let line = line.trim().to_ascii_lowercase();
            line.contains("skipped")
                || line.starts_with("警告")
                || line.starts_with("错误")
                || line.starts_with("失败")
                || line.starts_with("failed")
                || line.starts_with("warning:")
                || line.starts_with("error")
                || line.contains("[error]")
        });
    if result.code != Some(0) || bad.is_some() {
        return Err(CompileError::new(stage, "Ember tool failed or reported unsupported data")
            .details(json!({"exitCode":result.code, "diagnostic":bad.or_else(||result.stderr.lines().next())
                .or_else(||result.stdout.lines().next()).unwrap_or_default().chars().take(400).collect::<String>()})));
    }
    Ok(())
}

fn regular(root: &Path, name: &str) -> Result<Vec<u8>> {
    relative(name)?;
    let mut path = root.to_owned();
    for component in name.split('/') {
        path.push(component);
        if path.is_symlink() {
            return Err(CompileError::new("ember.invalid_bundle", name));
        }
    }
    if !path.is_file() {
        return Err(CompileError::new("ember.invalid_bundle", name));
    }
    Ok(fs::read(path)?)
}

pub(super) fn compile(
    ctx: &CompileContext,
    out: &mut ArtifactWriter,
    expected: &BTreeSet<String>,
) -> Result<Value> {
    let Some(tool) = compiler(ctx) else {
        return Ok(json!({"ran":false,"verified":false,"code":"ember.compiler_not_run"}));
    };
    let validator = configured("TICKSTAGE_EMBER_VALIDATOR").unwrap_or_else(|| tool.clone());
    let dir = TempDir::new(&env::temp_dir())?;
    let root = &dir.0;
    fs::create_dir(root.join("blueprints"))?;
    for (name, bytes) in out.files() {
        fs::write(root.join(name), bytes)?;
    }
    invoke(
        &tool,
        &["--input", "blueprints", "--output", "bundle", "--plaintext"],
        root,
        "ember.compile_failed",
    )?;
    let manifest = regular(root, "bundle/manifest.json")?;
    let doc: Value = serde_json::from_slice(&manifest)?;
    let mut ids = BTreeSet::new();
    let mut textures = BTreeSet::new();
    for (kind, ext) in [("models", "emdl"), ("textures", "png")] {
        for item in array(&doc[kind]) {
            let hash = string(&item["sha256"]);
            let id = if kind == "models" {
                string(&item["id"])
            } else {
                hash
            };
            let path = format!("{kind}/{id}.{ext}");
            let fresh = if kind == "models" {
                ids.insert(id.to_owned())
            } else {
                textures.insert(id.to_owned())
            };
            if !fresh
                || id.is_empty()
                || item["path"] != path
                || hash.len() != 64
                || id.contains('/')
            {
                return Err(CompileError::new("ember.invalid_bundle", path));
            }
            let path = format!("bundle/{path}");
            let bytes = regular(root, &path)?;
            if bytes.is_empty() || item["bytes"] != bytes.len() || sha256_hex(&bytes) != hash {
                return Err(CompileError::new("ember.invalid_bundle", path));
            }
            out.write(&path, bytes)?;
        }
    }
    if ids != *expected || string(&doc["sha256"]).len() != 64 {
        return Err(CompileError::new(
            "ember.invalid_bundle",
            "model inventory or manifest digest mismatch",
        ));
    }
    for (path, bytes) in out.files() {
        if path.starts_with("blueprints/")
            && path.ends_with(".png")
            && !textures.contains(&sha256_hex(bytes))
        {
            return Err(CompileError::new("ember.missing_pbr", path));
        }
    }
    out.write("bundle/manifest.json", manifest)?;
    // Validate the precise file set that will be published, without side files
    // or stale outputs from the compiler's working directory.
    let verify = TempDir::new(&env::temp_dir())?;
    for (name, bytes) in out.files().iter().filter(|(p, _)| p.starts_with("bundle/")) {
        let file = verify.0.join(name);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, bytes)?;
    }
    invoke(
        &validator,
        &["--verify", "bundle"],
        &verify.0,
        "ember.verify_failed",
    )?;
    Ok(
        json!({"ran":true,"verified":true,"plaintext":true,"manifestSha256":doc["sha256"],"models":ids.len(),"textures":textures.len()}),
    )
}
