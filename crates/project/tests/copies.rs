//! Example projects carry byte copies of shared sources. Keep every copy
//! identical to its original until the duplicates are removed.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tree(dir: &Path, skip: &[&str]) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, skip: &[&str], out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if name == ".DS_Store" || skip.contains(&name.as_ref()) {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, skip, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, skip, &mut out);
    out
}

fn same_tree(original: &str, copy: &str, skip: &[&str]) -> usize {
    let a = tree(&repo().join(original), skip);
    let b = tree(&repo().join(copy), skip);
    assert_eq!(
        a.keys().collect::<Vec<_>>(),
        b.keys().collect::<Vec<_>>(),
        "{copy} lists different files than {original}"
    );
    for (rel, bytes) in &a {
        assert!(
            b[rel] == *bytes,
            "{copy}/{rel} differs from {original}/{rel}"
        );
    }
    a.len()
}

fn same_file(original: &str, copies: &[&str]) {
    let a = fs::read(repo().join(original)).unwrap();
    for copy in copies {
        let b = fs::read(repo().join(copy)).unwrap_or_else(|e| panic!("{copy}: {e}"));
        assert!(a == b, "{copy} differs from {original}");
    }
}

const PROJECTS: &str = "examples/projects";

#[test]
fn combat_models_match_the_actor_pack_handoff() {
    for project in ["prism-choir", "paper-party-ai"] {
        let n = same_tree(
            "examples/actor-pack/handoff",
            &format!("{PROJECTS}/{project}/assets/models"),
            &[],
        );
        assert_eq!(n, 7);
    }
}

#[test]
fn paper_party_combat_definitions_match_prism_choir() {
    let n = same_tree(
        &format!("{PROJECTS}/prism-choir/combat"),
        &format!("{PROJECTS}/paper-party-ai/combat"),
        &[],
    );
    assert_eq!(n, 5);
}

#[test]
fn rune_crystal_matches_the_delivery_example() {
    let n = same_tree(
        "delivery/examples/rune_crystal",
        &format!("{PROJECTS}/prism-choir/fx/rune_crystal"),
        &["generate.py"],
    );
    assert_eq!(n, 10);
}

#[test]
fn prism_ward_matches_the_model_example() {
    for file in ["prism_ward.bbmodel", "prism_ward.fx.json"] {
        same_file(
            &format!("examples/models/{file}"),
            &[
                &format!("{PROJECTS}/prism-choir/models/{file}"),
                &format!("{PROJECTS}/paper-party-ai/models/{file}"),
            ],
        );
    }
}

#[test]
fn director_ai_and_encounter_copies_match_their_originals() {
    same_tree(
        "examples/director/terrain",
        &format!("{PROJECTS}/pillar-gate/director"),
        &[],
    );
    same_tree(
        "examples/combat-paper-ai/party-warden-first",
        &format!("{PROJECTS}/paper-party-ai/ai/party-warden-first"),
        &[],
    );
    same_tree(
        "examples/ai/core-bridge",
        &format!("{PROJECTS}/prism-choir/profiles"),
        &[],
    );
    let p = |rel: &str| format!("{PROJECTS}/{rel}");
    let groups: [(&str, Vec<String>); 9] = [
        (
            "examples/combat/prism-choir.encounter.json",
            vec![
                p("prism-choir/encounter.json"),
                p("paper-party-ai/ai/party-warden-first/prism-choir.encounter.json"),
                "examples/combat-paper-ai/party-warden-first/prism-choir.encounter.json".into(),
            ],
        ),
        (
            "examples/combat/prism-choir.mixed-inputs.json",
            vec![p("prism-choir/inputs/mixed.json")],
        ),
        (
            "examples/combat/bramble-gate.encounter.json",
            vec![p("bramble-gate/encounter.json")],
        ),
        (
            "examples/director/stage.prism_choir.json",
            vec![
                p("prism-choir/director/stage.json"),
                p("paper-party-ai/director/stage.json"),
            ],
        ),
        (
            "examples/director/shots/auto_full.json",
            vec![
                p("prism-choir/director/shots/auto.json"),
                p("paper-party-ai/director/shots/auto.json"),
                p("bramble-gate/director/shots/auto.json"),
            ],
        ),
        (
            "examples/director/stage.bramble_gate.json",
            vec![p("bramble-gate/director/stage.json")],
        ),
        (
            "examples/director/visuals.bramble_gate.json",
            vec![p("bramble-gate/director/visuals.json")],
        ),
        (
            &p("prism-choir/director/visuals.json"),
            vec![p("paper-party-ai/director/visuals.json")],
        ),
        (
            "examples/choreography/star_rite.json",
            vec![
                p("prism-choir/choreography/star_rite.json"),
                p("paper-party-ai/choreography/star_rite.json"),
            ],
        ),
    ];
    for (original, copies) in &groups {
        same_file(
            original,
            &copies.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
}
