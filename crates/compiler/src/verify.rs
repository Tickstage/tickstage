use crate::{
    artifact::relative,
    targets::studio_combat::{effect_id, follows_entity, BUNDLE_FORMAT, EFFECTS},
    *,
};
use std::{collections::BTreeSet, fs};
use studio_actor_pack::pack;
use studio_delivery::{
    jsonv::Issues,
    pack::{check_closure, Files},
    playback,
};

fn read<'a>(files: &'a Files, path: &str) -> Result<&'a [u8]> {
    relative(path)?;
    files
        .get(path)
        .map(Vec::as_slice)
        .ok_or_else(|| CompileError::new("missing_file", path))
}
fn doc(files: &Files, path: &str) -> Result<Value> {
    serde_json::from_slice(read(files, path)?)
        .map_err(|e| CompileError::new("invalid_json", e.to_string()).source(path, ""))
}
fn require(ok: bool, code: &'static str, path: &str) -> Result<()> {
    if !ok {
        return Err(CompileError::new(code, path));
    }
    Ok(())
}

fn studio(files: &Files, report: &Value) -> Result<()> {
    let project = string(&report["projectId"]);
    let root = format!("plugins/StudioCombat/projects/{project}");
    let bundle = doc(files, &format!("{root}/project-bundle.json"))?;
    require(
        bundle["format"] == BUNDLE_FORMAT
            && bundle["version"] == 1
            && bundle["projectId"] == project
            && bundle["minecraft"] == "1.21.11"
            && bundle["encounters"].is_array()
            && bundle["packageVersion"].is_string()
            && bundle["actorPackDir"] == "actor-pack"
            && bundle["fxBindingsFile"] == "fx-bindings.json",
        "invalid_bundle",
        &root,
    )?;
    let zip = read(files, "resourcepack.zip")?;
    let hashes = pack::hashes(zip);
    let pair = json!({"sha1":hashes["sha1"],"sha256":hashes["sha256"]});
    require(
        bundle["resourcePack"] == pair,
        "pack_hash_mismatch",
        "project-bundle.json",
    )?;
    let contents = pack::read_zip(zip).map_err(|e| CompileError::new("invalid_zip", e))?;
    let (lo, hi) = pack::format_range(read(&contents, "pack.mcmeta")?)
        .map_err(|e| CompileError::new("invalid_pack", e))?;
    require(
        (lo..=hi).contains(&pack::RESOURCE_PACK_FORMAT),
        "invalid_pack",
        "pack.mcmeta",
    )?;

    let bindings = doc(files, &format!("{root}/fx-bindings.json"))?;
    require(
        bindings["format"] == "tickstage.fx-bindings"
            && bindings["version"] == 1
            && bindings["bindings"].is_object(),
        "invalid_bindings",
        &root,
    )?;
    let index = doc(files, &format!("{root}/actor-pack/actors.json"))?;
    let namespace = string(&index["namespace"]);
    let expected_ids: BTreeSet<_> = array(&report["inventory"])
        .filter(|t| t["assetKind"] == "fx")
        .map(|t| effect_id(project, namespace, string(&t["assetId"])))
        .collect();
    let mut anchors = BTreeMap::new();
    let mut models = BTreeSet::new();
    let mut sounds = BTreeSet::new();
    let mut issues = Issues::default();
    for path in files.keys().filter(|p| p.ends_with(".fxp.json")) {
        let v = doc(files, path)?;
        let summary = playback::validate_playback(&v, &mut issues);
        require(
            path == &format!("{EFFECTS}/{}.fxp.json", summary.id),
            "effect_id_mismatch",
            path,
        )?;
        require(v["resourcePack"] == pair, "pack_hash_mismatch", path)?;
        anchors.insert(summary.id, v["anchor"]["mode"].clone());
        models.extend(summary.models);
        sounds.extend(summary.sounds);
    }
    require(
        anchors.keys().eq(expected_ids.iter()),
        "effect_id_mismatch",
        EFFECTS,
    )?;
    for (key, b) in entries(&bindings["bindings"]) {
        let id = string(&b["effectId"]);
        let fx = key.split('#').next().unwrap();
        require(
            id == effect_id(project, namespace, fx),
            "effect_id_mismatch",
            key,
        )?;
        let mode = anchors.get(id).ok_or_else(|| {
            CompileError::new("missing_effect", id)
                .source("fx-bindings.json", &format!("/bindings/{key}"))
        })?;
        if follows_entity(b) && mode != "caster" {
            return Err(CompileError::new(
                "fixed_anchor",
                format!("{key} requires a following caster anchor on {id}"),
            )
            .source(&format!("{EFFECTS}/{id}.fxp.json"), "/anchor/mode"));
        }
        require(
            matches!(
                b["at"].as_str(),
                Some("actor" | "target" | "bone" | "point")
            ) && (b["at"] != "bone" || !string(&b["bone"]).is_empty()),
            "invalid_binding",
            key,
        )?;
    }
    for id in array(&bundle["encounters"]) {
        let p = format!("{root}/encounters/{}", string(id));
        let encounter = doc(files, &format!("{p}.encounter.json"))?;
        require(
            encounter["id"] == *id
                && encounter["format"] == "studio.encounter"
                && encounter["version"] == 1,
            "invalid_encounter",
            &p,
        )?;
        let meta = doc(files, &format!("{p}.meta.json"))?;
        for k in ["live", "playerSlots", "mobDrops", "bossBars", "mobHitboxes"] {
            require(
                meta[k].is_object(),
                "invalid_meta",
                &format!("{p}.meta.json/{k}"),
            )?;
        }
        for (actor, hitbox) in entries(&meta["mobHitboxes"]) {
            require(
                hitbox["mode"] != "auto"
                    && ["width", "height"]
                        .iter()
                        .all(|k| hitbox[*k].as_f64().is_some_and(|v| v > 0.0)),
                "invalid_hitbox",
                &format!("{p}.meta.json/mobHitboxes/{actor}"),
            )?;
        }
        check_refs(&encounter, &bindings["bindings"])?;
        check_refs(&meta["hooks"], &bindings["bindings"])?;
    }

    require(
        index["format"] == "studio.actorpack.server"
            && index["version"] == 1
            && index["actors"].is_array()
            && index["resourcePack"] == hashes,
        "invalid_actor_pack",
        &root,
    )?;
    for actor in array(&index["actors"]) {
        let path = format!("{root}/actor-pack/{}", string(&actor["rig"]));
        let rig = doc(files, &path)?;
        require(
            rig["format"] == "studio.actor.rig"
                && rig["version"] == 1
                && rig["id"] == actor["id"]
                && rig["resourcePackSha1"] == hashes["sha1"],
            "invalid_rig",
            &path,
        )?;
        for part in array(&rig["parts"]) {
            models.insert(string(&part["item"]).into());
        }
    }
    check_closure(&contents, &models, &sounds, None, &mut issues);
    if !issues.ok() {
        return Err(
            CompileError::new("invalid_delivery", "playback or pack validation failed")
                .details(json!(issues)),
        );
    }
    Ok(())
}

fn check_refs(v: &Value, bindings: &Value) -> Result<()> {
    for (key, value) in entries(v) {
        if key == "fx" {
            for id in value.as_str().into_iter().chain(
                entries(value)
                    .filter(|(k, _)| !k.starts_with("x-"))
                    .filter_map(|(_, x)| x.as_str()),
            ) {
                require(bindings.get(id).is_some(), "missing_binding", id)?;
            }
        } else if !key.starts_with("x-") {
            check_refs(value, bindings)?;
        }
    }
    for child in array(v) {
        check_refs(child, bindings)?;
    }
    Ok(())
}

pub(crate) fn verify_files(files: &Files) -> Result<()> {
    let path = "compile-report.json";
    let report = doc(files, path)?;
    let digest = format!("{}\n", pack::sha256_hex(read(files, path)?));
    require(
        read(files, "compile-report.sha256")? == digest.as_bytes(),
        "hash_mismatch",
        path,
    )?;
    require(
        report["format"] == "tickstage.compile-report"
            && report["version"] == 1
            && report["status"] == "ok",
        "invalid_report",
        path,
    )?;
    let target: TargetId = serde_json::from_value(report["target"].clone())?;
    let tracks: Vec<Track> = serde_json::from_value(report["inventory"].clone())?;
    let dispositions: Vec<TrackDisposition> =
        serde_json::from_value(report["dispositions"].clone())?;
    check_coverage(&tracks, &dispositions)?;
    let mut analysis = TargetAnalysis {
        dispositions,
        ..Default::default()
    };
    let accepted: Vec<Acceptance> = serde_json::from_value(report["accepted"].clone())?;
    CapabilityRegistry::new(target, targets::backend(target).capabilities()).evaluate(
        &tracks,
        &mut analysis,
        &accepted,
    )?;
    require(
        !analysis.blocked()
            && json!(analysis.dispositions) == report["dispositions"]
            && json!(analysis.occurrences) == report["occurrences"],
        "invalid_disposition",
        path,
    )?;
    if target == TargetId::StudioCombat {
        studio(files, &report)?;
    } else if target == TargetId::VanillaFx {
        let (issues, _) = studio_delivery::bundle::verify_with(
            |name| {
                read(files, name)
                    .map(<[u8]>::to_vec)
                    .map_err(|e| e.to_string())
            },
            None,
        );
        if !issues.ok() {
            return Err(CompileError::new(
                "invalid_delivery",
                "standalone bundle failed verification",
            )
            .details(json!(issues)));
        }
        let manifest = doc(files, "manifest.json")?;
        let expected: BTreeSet<_> = tracks
            .iter()
            .filter(|t| t.asset_kind == "fx")
            .map(|t| {
                effect_id(
                    string(&report["projectId"]),
                    string(&report["output"]["namespace"]),
                    &t.asset_id,
                )
            })
            .collect();
        let mut seen = BTreeSet::new();
        for effect in array(&manifest["effects"]) {
            let id = string(&effect["id"]);
            require(
                seen.insert(id.to_string())
                    && effect["playback"]["path"] == format!("effects/{id}.fxp.json")
                    && effect["preview"]["path"] == format!("preview/{id}.scene.json"),
                "effect_id_mismatch",
                id,
            )?;
        }
        require(
            !expected.is_empty() && seen == expected,
            "effect_id_mismatch",
            "manifest.json",
        )?;
    }
    let ledger = &report["files"];
    for (file, entry) in entries(ledger) {
        require(
            pack::hashes(read(files, file)?) == *entry,
            "hash_mismatch",
            file,
        )?;
    }
    require(
        entries(ledger).count() + 2 == files.len(),
        "unexpected_file",
        "file count differs from ledger",
    )
}

fn collect(dir: &Path, prefix: &str, files: &mut Files) -> Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = format!("{prefix}{}", e.file_name().to_string_lossy());
        let ty = e.file_type()?;
        if ty.is_dir() {
            collect(&e.path(), &format!("{name}/"), files)?;
        } else if ty.is_file() {
            files.insert(name, fs::read(e.path())?);
        } else {
            return Err(CompileError::new("invalid_path", name));
        }
    }
    Ok(())
}
fn visit(dir: &Path, depth: usize, out: &mut Vec<Value>) -> Result<()> {
    if dir.join("compile-report.json").is_file() {
        let mut files = Files::new();
        collect(dir, "", &mut files)?;
        verify_files(&files)?;
        let report = doc(&files, "compile-report.json")?;
        out.push(
            json!({"projectId":report["projectId"],"target":report["target"],"files":files.len()}),
        );
    } else if depth < 2 {
        let mut children = vec![];
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                children.push(entry.path());
            }
        }
        children.sort();
        for child in children {
            visit(&child, depth + 1, out)?;
        }
    } else {
        return Err(CompileError::new(
            "missing_report",
            dir.display().to_string(),
        ));
    }
    Ok(())
}

pub fn verify(dir: &Path) -> Result<Value> {
    let mut verified = vec![];
    visit(dir, 0, &mut verified)?;
    require(
        !verified.is_empty(),
        "missing_report",
        "compile-report.json",
    )?;
    Ok(json!({"ok":true,"status":"ok","verified":verified}))
}
