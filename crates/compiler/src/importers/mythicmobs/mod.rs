//! MM 5.13 data importer. Interpret only recognized data, never execute
//! mechanics, scripts, commands or placeholders from the source pack.
mod drops;
mod mechanics;
mod mobs;
use crate::{
    array,
    artifact::TempDir,
    string,
    targets::mythicmobs::yaml::{self, Node},
    CompileError, Result,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use tickstage_project::{load_project, write_project, ProjectIR, MANIFEST};

type Definitions = BTreeMap<String, Node>;

fn id(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_start_matches(['.', '_', '-'])
        .to_owned()
}
fn definitions(root: &Path, folder: &str) -> Result<Definitions> {
    let dir = root.join(folder);
    let mut defs = Definitions::new();
    if !dir.exists() {
        return Ok(defs);
    }
    if dir.is_symlink() {
        return Err(CompileError::new("invalid_mm_source", folder));
    }
    let mut files = fs::read_dir(&dir)?.collect::<std::io::Result<Vec<_>>>()?;
    let mut bytes = 0u64;
    files.sort_by_key(|f| f.file_name());
    for f in files {
        let path = f.path();
        if !matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("yml" | "yaml")
        ) {
            continue;
        }
        let file = format!("{folder}/{}", f.file_name().to_string_lossy());
        bytes = bytes.saturating_add(f.metadata()?.len());
        if !f.file_type()?.is_file() || bytes > 4 * 1024 * 1024 {
            return Err(CompileError::new("invalid_mm_source", file));
        }
        for n in yaml::parse(&file, &fs::read_to_string(&path)?)? {
            let key = id(&n.key);
            if key.is_empty() || defs.contains_key(&key) || n.children.is_empty() {
                return Err(
                    n.invalid("invalid, empty or duplicate definition after id normalization")
                );
            }
            defs.insert(key, n);
        }
    }
    Ok(defs)
}

#[derive(Default)]
struct Importer {
    mobs: Definitions,
    skills: Definitions,
    tables: Definitions,
    statuses: BTreeMap<String, Value>,
    abilities: BTreeMap<String, Value>,
    fx: Value,
    drops: Vec<Value>,
    unsupported: Vec<Value>,
    approximated: Vec<Value>,
    visited: BTreeSet<String>,
    warnings: Vec<Value>,
    budget: usize,
}
impl Importer {
    fn skip(&mut self, n: &Node, code: &str) {
        let d = n.issue(code);
        if !self.unsupported.contains(&d) {
            self.unsupported.push(d);
        }
    }
    fn approx(&mut self, n: &Node, code: &str) {
        let d = n.issue(code);
        if !self.approximated.contains(&d) {
            self.approximated.push(d);
        }
    }
    fn fields(&mut self, n: &Node, keys: &[&str]) {
        for x in &n.children {
            if !keys.iter().any(|k| x.key.eq_ignore_ascii_case(k)) {
                self.skip(x, "unknown_field");
            } else if matches!(
                x.key.to_ascii_lowercase().as_str(),
                "skills" | "drops" | "conditions" | "targetconditions"
            ) {
                if !x.value.is_empty() && x.value != "[]"
                    || x.children.iter().any(|v| !v.key.is_empty())
                {
                    self.skip(x, "expected_list");
                }
            } else if matches!(
                x.key.to_ascii_lowercase().as_str(),
                "options" | "modules" | "bossbar"
            ) {
                if !x.value.is_empty() && x.value != "{}" {
                    self.skip(x, "expected_mapping");
                }
            } else if !x.children.is_empty() {
                self.skip(x, "expected_scalar");
            }
        }
    }

    fn project(&mut self) -> Result<ProjectIR> {
        let boss = self
            .mobs
            .iter()
            .max_by_key(|(_, n)| {
                (
                    n.get("BossBar")
                        .is_some_and(|b| !b.text("Enabled").eq_ignore_ascii_case("false")),
                    n.text("Health").parse::<f64>().unwrap_or(20.) as u64,
                    n.list("Skills").len(),
                )
            })
            .map(|(k, _)| k.clone())
            .ok_or_else(|| CompileError::new("invalid_mm_source", "no Mobs/*.yml definitions"))?;
        let mut mobs = vec![];
        for (key, n) in self.mobs.clone() {
            mobs.push(self.mob(&key, &n, key == boss)?);
        }
        // Unused definitions are still part of the import. Do not silently lose
        // a plugin action simply because no mob invokes it in this pack.
        for (key, n) in self.skills.clone() {
            if !self.visited.contains(&key) {
                self.fields(&n, &["Skills", "Cooldown"]);
                let body = self.effects(n.list("Skills"), 1)?;
                if body.is_empty() || self.abilities.contains_key(&key) {
                    self.skip(&n, "unbound_metaskill");
                } else {
                    let seconds = if let Some(cd) = n.get("Cooldown") {
                        cd.value
                            .parse::<f64>()
                            .ok()
                            .filter(|s| s.is_finite() && *s >= 0.)
                            .ok_or_else(|| cd.invalid("invalid cooldown"))?
                    } else {
                        0.
                    };
                    self.approx(&n, "unbound_skill_default_target");
                    self.abilities.insert(
                        key.clone(),
                        json!({"id":key,"target":"enemy","range":48,
                        "cooldownTicks":(seconds*20.).round() as u32,"effects":body}),
                    );
                }
            }
        }
        for (key, n) in self.tables.clone() {
            if !self.visited.contains(&format!("drop:{key}")) {
                self.fields(&n, &["Drops", "MinItems", "MaxItems", "TotalItems"]);
                self.drop_table(&key, &n)?;
            }
        }
        fn offensive(v: &Value) -> bool {
            v["type"] == "damage" && v["amount"].as_f64().is_some_and(|a| a > 0.)
                || array(&v["effects"]).any(offensive)
        }
        if !mobs.iter().any(|m| {
            array(&m["abilities"]).any(|a| self.abilities.get(string(a)).is_some_and(offensive))
        }) {
            self.warnings.push(json!({"code":"no_offensive_skills"}));
        }
        let mut ir = ProjectIR::new(serde_json::from_value(json!({
            "format":"tickstage.project","version":1,"id":"imported-mm","namespace":"imported_mm",
            "minecraft":"1.21.11","packageVersion":"1.0.0","fx":self.fx,
            "targets":{"mythicMobs":{"enabled":true,"prefix":"TS_"}}
        }))?);
        if !self.unsupported.is_empty() {
            ir.manifest
                .fields
                .insert("x-mm-unmapped".into(), json!(self.unsupported));
        }
        // A placed mob inherits its faction exactly as a summoned template
        // does. The synthetic opponents must not share any imported faction.
        let mut party = "party".to_owned();
        while mobs.iter().any(|m| m["defaultTeam"] == party) {
            party.push('_');
        }
        let mut actors = vec![json!({"id":boss,"kind":"mob","mobRef":boss,"pos":[0,64,0]})];
        let mut strike = "party_strike".to_string();
        while self.abilities.contains_key(&strike) {
            strike.push('_');
        }
        self.abilities.insert(
            strike.clone(),
            json!({"id":strike,"target":"enemy","range":12,"cooldownTicks":20,
            "effects":[{"type":"damage","amount":3}]}),
        );
        for (i, role) in ["guardian", "scout", "ranger", "mage"].iter().enumerate() {
            actors.push(json!({"id":format!("{boss}_party_{i}"),"role":role,"kind":"sim_actor","team":party,"hp":120,
                "pos":[i as i32 * 2-3,64,-6],"abilities":[strike],"brain":{"rules":[{"ability":strike,"target":"focus"}]}}));
        }
        ir.combat = serde_json::from_value(json!({
            "mobs":mobs,"skills":self.abilities.values().collect::<Vec<_>>(),"statuses":self.statuses.values().collect::<Vec<_>>(),
            "drops":self.drops,"encounters":[{"id":"imported-arena","seed":7,"maxTicks":3600,
                "arena":{"shape":"circle","radius":24,"center":[0,64,0]},"actors":actors}]
        }))?;
        Ok(ir)
    }
}

pub fn import(source: &Path, out: &Path, strict: bool) -> Result<Value> {
    if !source.is_dir() || source.is_symlink() {
        return Err(CompileError::new(
            "invalid_mm_source",
            "expected directory containing Mobs/ and Skills/",
        ));
    }
    let mut imp = Importer {
        mobs: definitions(source, "Mobs")?,
        skills: definitions(source, "Skills")?,
        tables: definitions(source, "DropTables")?,
        fx: json!({}),
        budget: 20000,
        ..Default::default()
    };
    let ir = imp.project()?;
    let ok = !strict || imp.unsupported.is_empty();
    let mut report = json!({"format":"tickstage.import-report","version":1,"source":"mythicmobs","ok":ok,
        "unsupported":imp.unsupported,"approximated":imp.approximated,"warnings":imp.warnings,
        "mobs":ir.combat.mobs.len(),"skills":ir.combat.skills.len()-1,"encounter":"imported-arena",
        "predictionScope":{"target":"mythicmobs","a4ParityGuaranteed":false,"mode":"structural_and_pacing_estimate"}});
    if out.is_symlink() || out.exists() && (!out.is_dir() || fs::read_dir(out)?.next().is_some()) {
        return Err(CompileError::new(
            "unmanaged_output",
            "import needs a fresh directory",
        ));
    }
    let stage = TempDir::new(
        out.parent()
            .ok_or_else(|| CompileError::new("invalid_path", "output"))?,
    )?;
    if ok {
        write_project(&ir, &stage.0)?;
        let file = stage.0.join(MANIFEST);
        let mut manifest: Value = serde_json::from_slice(&fs::read(&file)?)?;
        let arena = "combat/encounters/imported-arena.json";
        fs::rename(
            stage.0.join(string(&manifest["combat"]["encounters"][0])),
            stage.0.join(arena),
        )?;
        manifest["combat"]["encounters"] = json!([arena]);
        fs::write(file, format!("{manifest:#}\n"))?;
        load_project(&stage.0)?;
    } else {
        report["code"] = json!("unsupported_mm_input");
    }
    fs::write(stage.0.join("import-report.json"), format!("{report:#}\n"))?;
    fs::rename(&stage.0, out)?;
    Ok(report)
}
