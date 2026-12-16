use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
use tickstage_compiler::*;
use tickstage_project::{load_project, materialize_encounter, MANIFEST};

struct Work(PathBuf);
impl Work {
    fn new() -> Self {
        static ID: AtomicU64 = AtomicU64::new(0);
        let p = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "mm-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn source(&self, mobs: &str, skills: &str) {
        for (kind, body) in [("Mobs", mobs), ("Skills", skills)] {
            let dir = self.0.join(kind);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("source.yml"), body).unwrap();
        }
    }
    fn import(&self) -> PathBuf {
        let dst = self.0.join("project");
        let r = importers::mythicmobs::import(&self.0, &dst, true).unwrap();
        assert_eq!(r["ok"], true, "{r}");
        dst
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn example() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/mythicmobs")
}
fn read(file: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}
fn sample(work: &Work) -> PathBuf {
    let root = work.0.join("sample");
    let output = Command::new(env!("CARGO_BIN_EXE_tickstage-compile"))
        .args(["import", "mythicmobs"])
        .arg(example())
        .arg("--out")
        .arg(&root)
        .arg("--strict")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report = read(root.join("import-report.json"));
    assert_eq!(report["unsupported"], json!([]));
    assert_eq!(report["skills"], 4);
    root
}
fn run(root: &Path, out: Option<&Path>) -> Result<Value> {
    let p = load_project(root)?;
    let plan = CompilePlan::new(&p.ir, BTreeSet::from([TargetId::MythicMobs]), None)?;
    compile(&p, &plan, &Acceptances::new(), out)
}
fn acknowledge(root: &Path, features: &[(&str, &str)]) {
    let file = root.join(MANIFEST);
    let mut m = read(&file);
    m["targets"]["mythicMobs"]["accept"] = json!(features
        .iter()
        .map(|(f, a)| json!({"feature":f,"action":a,"reason":"fixture on a single flat arena"}))
        .collect::<Vec<_>>());
    fs::write(file, m.to_string()).unwrap();
}
const BASIC: &[(&str, &str)] = &[
    ("mm.selector", "approximate"),
    ("mm.range_3d", "approximate"),
    ("mm.damage_vanilla_formula", "approximate"),
];

#[test]
fn cli_import_materializes_and_runs_core() {
    let w = Work::new();
    let root = sample(&w);
    assert!(tickstage_project::validate_project(&root, true).ok);
    let loaded = load_project(&root).unwrap();
    let e = materialize_encounter(&loaded.ir, "imported-arena", None)
        .unwrap()
        .encounter;
    assert_eq!(loaded.ir.combat.mobs.len(), 1);
    assert_eq!(e["actors"].as_array().unwrap().len(), 5);
    assert_eq!(
        e["actors"][0]["brain"]["rules"][0]["ability"],
        "beaconflash"
    );
    let file = w.0.join("arena.json");
    fs::write(&file, e.to_string()).unwrap();
    let replay = w.0.join("replay.json");
    let output = Command::new(example().join("../../combat/core/combat"))
        .arg("simulate")
        .arg(&file)
        .args(["--seed", "7", "--out"])
        .arg(&replay)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let r = read(replay);
    assert_eq!(r["summary"]["winner"], "party");
    let boss: Vec<_> = r["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["actor"] == "lanternkeeper")
        .collect();
    for id in ["beaconflash", "nightchime", "lanternbloom"] {
        assert!(boss
            .iter()
            .any(|e| e["type"] == "release" && e["ability"] == id));
    }
    assert!(boss.iter().any(|e| e["ability"] == "beaconflash"
        && e["type"] == "hit"
        && e["tick"] == 5
        && e["amount"] == 2));
}

#[test]
fn acknowledgement_inventory_closure_and_determinism() {
    let w = Work::new();
    let root = sample(&w);
    let out = w.0.join("dist");
    let blocked = run(&root, Some(&out)).unwrap();
    assert_eq!(blocked["code"], "capability_blocked");
    assert_eq!(blocked["acceptTemplate"].as_array().unwrap().len(), 3);
    assert!(!out.exists());
    acknowledge(&root, &[("mm.range_3d", "omit")]);
    assert_eq!(run(&root, None).unwrap_err().code, "invalid_value");
    acknowledge(&root, BASIC);
    let report = run(&root, Some(&out)).unwrap();
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(run(&root, Some(&out)).unwrap(), report);
    let path = out.join("imported-mm/mythicmobs");
    assert_eq!(verify(&path).unwrap()["ok"], true);
    let r = read(path.join("compile-report.json"));
    assert_eq!(r["predictionScope"]["a4ParityGuaranteed"], false);
    assert_eq!(
        r["inventory"].as_array().unwrap().len(),
        r["dispositions"].as_array().unwrap().len()
    );
    assert!(!r.to_string().contains("party_strike"));
    let mob = fs::read_to_string(path.join("Mobs/TS_lanternkeeper.yml")).unwrap();
    assert_eq!(mob.matches("~onTimer:").count(), 1);
    assert!(mob.contains("mm.range_3d approximate") && mob.contains("TS_lanternkeeper_BrainTick"));
    assert!(path.join("DropTables/TS_lanternkeeper_loot.yml").is_file());
    assert_eq!(fs::read_dir(path.join("Mobs")).unwrap().count(), 1);
}

#[test]
fn unsupported_preserves_raw_and_strict_fails_closed() {
    let w = Work::new();
    w.source("Foo:\n  Type: ZOMBIE\n  Options:\n    SomeExtension: 5\n  Skills:\n    - skill{s=Test} @target ~onTimer:20\n  Drops:\n    - Plugin:custom 1\n",
        "Test:\n  Skills:\n    - damage{a=<custom.x>}\n    - plugin{foo=test} # retain me\n    - heal{a=1} @unknown\n    - damage{a=3}\n");
    let root = w.0.join("dest");
    let r = importers::mythicmobs::import(&w.0, &root, false).unwrap();
    assert_eq!(r["unsupported"].as_array().unwrap().len(), 5, "{r}");
    assert!(r["unsupported"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["file"] == "Skills/source.yml"
            && d["line"] == 4
            && d["raw"] == "    - plugin{foo=test} # retain me"));
    assert_eq!(read(root.join(MANIFEST))["x-mm-unmapped"], r["unsupported"]);
    let strict = w.0.join("strict");
    let rs = importers::mythicmobs::import(&w.0, &strict, true).unwrap();
    assert_eq!(rs["ok"], false);
    assert_eq!(rs["unsupported"], r["unsupported"]);
    assert!(!strict.join(MANIFEST).exists());
    assert_eq!(read(strict.join("import-report.json")), rs);
    assert_eq!(
        importers::mythicmobs::import(&w.0, &root, false)
            .unwrap_err()
            .code,
        "unmanaged_output"
    );
}

#[test]
fn recursive_skills_and_duplicate_keys_do_not_publish() {
    for skills in [
        "Loop:\n  Skills:\n    - skill{s=Loop}\n",
        "Loop:\n  State: 1\n  State: 2\n",
    ] {
        let w = Work::new();
        w.source(
            "One:\n  Type: HUSK\n  Skills:\n    - skill{s=Loop} @target ~onTimer:40\n",
            skills,
        );
        let dest = w.0.join("dest");
        let error = importers::mythicmobs::import(&w.0, &dest, false).unwrap_err();
        assert_eq!(error.code, "invalid_mm_yaml");
        assert_eq!(error.details.unwrap()["line"], 3);
        assert!(!dest.exists());
    }
}

#[test]
fn nested_aura_repeat_phases_and_summon() {
    let w = Work::new();
    w.source("Guardian:\n  Type: HUSK\n  Health: 80\n  Skills:\n  - setstance{s=idle} @self ~onSpawn\n  - setstance{s=fury} @self ~onDamaged <50%\n  - skill{s=Sparks} @target ~onTimer:20\nPet:\n  Type: SILVERFISH\n",
"Sparks:\n  Conditions:\n    - stance{s=idle} true\n    - healthpercent{p=>20} true\n  Skills:\n    - skill{s=Pulse;repeat=2;repeatInterval=3}\n    - aura{auraName=burn;d=60;i=5;onTick=Pulse;maxStacks=3}\n    - summon{type=Pet;a=2} @self\n    - missile{oh=Pulse;v=10}\nPulse:\n  Skills:\n    - damage{a=3} @PIR{r=5;limit=2}\n");
    let root = w.import();
    let data = json!(load_project(&root).unwrap().ir.combat);
    assert_eq!(data["statuses"][0]["tickEveryTicks"], 5);
    assert_eq!(data["mobs"][0]["phases"][1]["hpBelow"], 0.5);
    assert_eq!(
        data["mobs"][0]["brain"]["rules"][0]["when"],
        json!({"phase":"idle","selfHpAbove":0.2})
    );
    let effects = &data["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "sparks")
        .unwrap()["effects"];
    assert_eq!(effects[0]["count"], 3);
    assert_eq!(effects[0]["effects"][0]["type"], "area");
    assert_eq!(effects[2]["template"], "pet");
    assert_eq!(effects[3]["type"], "projectile");
}

#[test]
fn empty_after_omission_does_not_publish() {
    let w = Work::new();
    let root = sample(&w);
    let file = root.join("combat/skills/definitions.json");
    let mut skills = read(&file);
    skills[0]["effects"] = json!([{"type":"interrupt","lockoutTicks":3}]);
    fs::write(file, skills.to_string()).unwrap();
    let mut a = BASIC.to_vec();
    a.push(("mm.effect_interrupt", "omit"));
    acknowledge(&root, &a);
    let out = w.0.join("dist");
    assert_eq!(
        run(&root, Some(&out)).unwrap_err().code,
        "nothing_to_export"
    );
    assert!(!out.exists());
}

#[test]
fn no_combat_or_empty_selection_yields_nothing() {
    let w = Work::new();
    let root = sample(&w);
    let file = root.join(MANIFEST);
    let mut m = read(&file);
    m["targets"]["mythicMobs"]["exportMobs"] = json!([]);
    fs::write(file, m.to_string()).unwrap();
    for path in [root, example().join("../projects/bramble-gate")] {
        assert_eq!(run(&path, None).unwrap()["code"], "nothing_to_export");
    }
}

#[test]
fn reachable_skill_graph_and_single_dispatcher() {
    let w = Work::new();
    let root = example().join("../projects/prism-choir");
    let loaded = load_project(&root).unwrap();
    let plan = CompilePlan::new(&loaded.ir, BTreeSet::from([TargetId::MythicMobs]), None).unwrap();
    let blocked = run(&root, None).unwrap();
    let mut a = Acceptances::new();
    for template in blocked["acceptTemplate"].as_array().unwrap() {
        let fields = template.as_str().unwrap().split(':').collect::<Vec<_>>();
        a.entry(TargetId::MythicMobs).or_default().push(Acceptance {
            feature: fields[1].into(),
            action: fields[2].into(),
            reason: "Isolated flat arena fixture with vanilla actors".into(),
        });
    }
    let compiled = compile(&loaded, &plan, &a, Some(&w.0)).unwrap();
    let report = &compiled["targets"]["mythicmobs"];
    assert_eq!(report["status"], "ok");
    assert!(report["output"]["mobs"]["lumen_sprite"].is_null());
    let path = w.0.join("prism-choir/mythicmobs");
    let mob = fs::read_to_string(path.join("Mobs/ts_prism_colossus.yml")).unwrap();
    assert!(mob.contains("~onDamaged <") && mob.contains("~onSpawn"));
    assert!(!mob.contains("Invisible") && !mob.contains("model{"));
    assert_eq!(mob.matches("~onTimer:").count(), 1);
    let skills = fs::read_dir(path.join("Skills"))
        .unwrap()
        .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    for mechanism in [
        "<random.float.0to1>",
        "skill.acted",
        "ts_prism_colossus_Enter_shatter",
        "stance{s=facet}",
        "setAI{ai=false}",
        "summon{type=ts_shard_wisp",
        "totem{",
        "@EntitiesInLine",
        "@EntitiesInCone",
    ] {
        assert!(skills.contains(mechanism), "missing {mechanism}");
    }
    assert!(
        skills.find("skill{s=ts_prism_colossus_Rule_0}").unwrap()
            < skills.find("skill{s=ts_prism_colossus_Rule_6}").unwrap()
    );
    assert!(!skills.contains("aegis_slam"));
}

#[test]
fn unsupported_rule_is_omitted_as_a_unit() {
    let w = Work::new();
    let root = sample(&w);
    let file = root.join("combat/mobs/definitions.json");
    let mut mobs = read(&file);
    mobs[0]["brain"]["rules"][0]["when"] = json!({"targetCasting":true});
    mobs[0]["brain"]["rules"][1]["target"] = json!("castingEnemy");
    fs::write(file, mobs.to_string()).unwrap();
    let mut a = BASIC.to_vec();
    a.extend([
        ("mm.selector_casting_enemy", "omit"),
        ("mm.condition_target_casting", "omit"),
    ]);
    acknowledge(&root, &a);
    let result = run(&root, Some(&w.0)).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let skills = w.0.join("imported-mm/mythicmobs/Skills");
    assert!(!skills.join("TS_lanternkeeper_Rule_0.yml").exists());
    assert!(!skills.join("TS_lanternkeeper_Rule_1.yml").exists());
    assert!(skills.join("TS_lanternkeeper_Rule_2.yml").exists());
}

#[test]
fn check_no_damage_warning_and_unknown_stance_are_actionable() {
    let w = Work::new();
    w.source(
        "One:\n  Type: HUSK\n  Skills:\n    - skill{s=Rest} @self ~onTimer:20\n",
        "Rest:\n  Conditions:\n    - stance{s=unknown} true\n  Skills:\n    - heal{a=1}\n",
    );
    let dest = w.0.join("dest");
    let r = importers::mythicmobs::import(&w.0, &dest, false).unwrap();
    assert_eq!(r["warnings"][0]["code"], "no_offensive_skills");
    assert_eq!(r["unsupported"][0]["code"], "unknown_stance");
    let rules = read(dest.join("combat/mobs/definitions.json"));
    assert_eq!(rules[0]["brain"]["rules"][0]["when"], json!({"chance":0.0}));
}

#[test]
fn declarative_model_and_effect_bindings_without_third_party_assets() {
    let w = Work::new();
    w.source("Dawn:\n  Type: STRAY\n  Skills:\n    - model{mid=bell} @self ~onSpawn\n    - skill{s=Flare} @target ~onTimer:60\n",
        "Flare:\n  Cooldown: 3.5\n  Conditions:\n    - healthpercent{p=<0.4} true\n  Skills:\n    - state{mid=bell;s=cast} @self\n    - sound{s=block.bell.use;v=2;p=0.9} @self\n    - damage{a=4}\n");
    let root = w.import();
    let p = load_project(&root).unwrap();
    let combat = json!(p.ir.combat);
    assert_eq!(combat["mobs"][0]["x-mm-model"]["id"], "bell");
    assert_eq!(
        combat["mobs"][0]["brain"]["rules"][0]["when"]["selfHpBelow"],
        0.4
    );
    assert_eq!(combat["skills"][0]["cooldownTicks"], 70);
    assert_eq!(combat["skills"][0]["effects"][0]["anim"], "cast");
    assert_eq!(
        p.ir.manifest.fields["fx"]["fx_0"]["sounds"][0]["sound"],
        "minecraft:block.bell.use"
    );
    let blocked = run(&root, None).unwrap();
    assert!(blocked["acceptTemplate"]
        .to_string()
        .contains("mm.model:omit"));
    assert!(blocked["acceptTemplate"]
        .to_string()
        .contains("mm.animation:omit"));
}

#[test]
fn layered_effects_and_resource_limits_are_audited() {
    let w = Work::new();
    let root = sample(&w);
    let mobs_file = root.join("combat/mobs/definitions.json");
    let skills_file = root.join("combat/skills/definitions.json");
    let mut mobs = read(&mobs_file);
    mobs[0]["resources"] = json!({"focus":{"max":60,"regenPerSecond":5}});
    let mut skills = read(&skills_file);
    skills[0]["cost"] = json!({"focus":10});
    skills[0]["effects"] = json!([
        {"type":"resource","resource":"focus","amount":10,"on":"caster"},
        {"type":"shield","on":"caster","amount":8,"durationTicks":40},
        {"type":"status","status":"spark","on":"caster","fx":"custom_harp"},
        {"type":"repeat","count":3,"everyTicks":4,"effects":[{"type":"heal","amount":2,"on":"caster"}]},
        {"type":"cleanse","status":"spark","on":"caster"},
        {"type":"projectile","speed":8,"effects":[{"type":"damage","amount":4}]}
    ]);
    let mut m = read(root.join(MANIFEST));
    m["combat"]["statuses"] = json!(["statuses.json"]);
    for (name, sound) in [
        ("fallback_bell", "minecraft:block.note_block.bell"),
        ("custom_harp", "minecraft:block.note_block.harp"),
    ] {
        m["fx"][name] = json!({"kind":"vanilla","sounds":[{"sound":sound,"pitch":1,"volume":1}]});
    }
    let status = json!([{"id":"spark","fx":"fallback_bell","durationTicks":50,"tickEveryTicks":10,"maxStacks":3,
        "onTick":[{"type":"delay","ticks":1,"effects":[{"type":"heal","amount":1},{"type":"resource","resource":"focus","on":"caster","amount":3}]}],"modifiers":{"healingTaken":1.2,"damageDealt":1.3}}]);
    for (file, value) in [
        (root.join(MANIFEST), m),
        (root.join("statuses.json"), status),
        (skills_file, skills),
        (mobs_file, mobs),
    ] {
        fs::write(file, value.to_string()).unwrap();
    }
    let mut a = BASIC.to_vec();
    for f in [
        "mm.shield_fifo",
        "mm.status_damage_dealt",
        "mm.heal_modifier_scope",
        "mm.projectile_physics",
    ] {
        a.push((f, "approximate"));
    }
    acknowledge(&root, &a);
    let result = run(&root, Some(&w.0)).unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let dir = w.0.join("imported-mm/mythicmobs/Skills");
    let s = fs::read_dir(dir)
        .unwrap()
        .map(|p| fs::read_to_string(p.unwrap().path()).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!s.contains("sound{s=block.note_block.bell;"));
    for expected in [
        "sound{s=block.note_block.harp;",
        "repeat=2;repeatInterval=4",
        "missile{v=8",
        "min(60,max(0,",
        "var=caster.res_focus",
        "auraName=ts_spark;d=49",
        "var=skill.ts_stacks;type=INTEGER;value=<target.aura.ts_spark.stacks>",
        "1*<skill.var.ts_stacks>",
        "3*<skill.var.ts_stacks>",
        "1.2^<caster.aura.ts_spark.stacks>",
        "1.3^<caster.aura.ts_spark.stacks>",
        "auraremove{aura=ts_spark}",
        "type=ABSORPTION",
    ] {
        assert!(s.contains(expected), "missing {expected}");
    }
}

#[test]
fn import_preserves_recipients_lifecycle_calls_and_independent_drop_chances() {
    let w = Work::new();
    w.source(
        "Keeper:\n  Type: HUSK\n  Faction: party\n  Health: 120\n  Skills:\n    - skill{s=Cast} @target ~onTimer:20\n    - skill{s=Wave;repeat=2;repeatInterval=5} @PIR{r=12} ~onSpawn\n    - skill{s=Wave;repeat=2;repeatInterval=5} @PIR{r=12} ~onDamaged <50%\n  Drops:\n    - emerald 1 1\n    - Gems\nPet:\n  Type: SILVERFISH\n  Faction: party\n",
        "Cast:\n  Conditions:\n    - healthpercent{p=<0.2} true\n    - healthpercent{p=<0.9} true\n  Skills:\n    - skill{s=Mend} @self\n    - summon{type=Pet;r=0} @TargetLocation\nMend:\n  Skills:\n    - delay 4\n    - heal{a=4}\nWave:\n  Skills:\n    - damage{a=9}\n");
    fs::create_dir(w.0.join("DropTables")).unwrap();
    fs::write(
        w.0.join("DropTables/gems.yml"),
        "Gems:\n  TotalItems: 1\n  Drops:\n    - diamond 1 8\n    - gold_ingot 1 2\n",
    )
    .unwrap();
    let root = w.import();
    let p = load_project(&root).unwrap();
    let encounter = materialize_encounter(&p.ir, "imported-arena", None)
        .unwrap()
        .encounter;
    let boss = &encounter["actors"][0];
    assert_eq!(boss["team"], "party");
    assert_ne!(boss["team"], encounter["actors"][1]["team"]);
    assert_eq!(boss["team"], encounter["templates"][0]["team"]);
    assert_eq!(boss["brain"]["rules"][0]["when"]["selfHpBelow"], 0.2);
    let data = json!(p.ir.combat);
    let wave = &data["mobs"][0]["hooks"]["onSpawn"][0];
    assert_eq!(wave, &boss["phases"][1]["onEnter"][0]);
    assert_eq!(wave["radius"], 12.);
    assert_eq!(wave["effects"][0]["count"], 3);
    assert_eq!(wave["effects"][0]["everyTicks"], 5);
    let cast = &data["skills"][0]["effects"];
    assert_eq!(cast[0]["effects"][0]["on"], "caster");
    assert_eq!(cast[1]["at"], "target");
    let entries = &data["drops"][0]["entries"];
    assert_eq!(entries[0]["chance"], 1.);
    assert_eq!(entries[1]["weight"], 8.);
    assert_eq!(entries[2]["weight"], 2.);
}

#[test]
fn strict_rejects_unrepresentable_conjunction_and_bad_callback_arguments_at_source() {
    let w = Work::new();
    w.source("Keeper:\n  Type: HUSK\n  Skills:\n    - skill{s=Wave;foo=1} @PIR{r=4;bogus=1} ~onSpawn\n    - skill{s=Cast} @target ~onTimer:20\n",
        "Wave:\n  Skills:\n    - damage{a=3}\nCast:\n  Conditions:\n    - hasaura{aura=mist} false\n    - hasaura{aura=fog} false\n  Skills:\n    - damage{a=3}\n");
    let r = importers::mythicmobs::import(&w.0, &w.0.join("dest"), true).unwrap();
    assert_eq!(r["ok"], false);
    for (code, file, line) in [
        ("skill_parameters", "Mobs/source.yml", 4),
        ("selector_parameters", "Mobs/source.yml", 4),
        ("unsupported_condition", "Skills/source.yml", 7),
    ] {
        assert!(
            r["unsupported"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["code"] == code && d["file"] == file && d["line"] == line),
            "{r}"
        );
    }
}

#[test]
fn damage_follows_delays_and_conflicting_resource_names_remain_distinct() {
    let w = Work::new();
    let root = sample(&w);
    let file = root.join("combat/mobs/definitions.json");
    let mut mobs = read(&file);
    mobs[0]["resources"] = json!({"sea.foam":{"max":10},"sea_foam":{"max":2}});
    fs::write(file, mobs.to_string()).unwrap();
    let file = root.join("combat/skills/definitions.json");
    let mut skills = read(&file);
    skills[0]["damageProfile"] = json!({"kind":"true","ignoreArmor":false});
    skills[0]["cost"] = json!({"sea.foam":4});
    skills[0]["fx"] = json!({"hit":"fx_1"});
    skills[0]["effects"] = json!([{"type":"delay","ticks":15,"effects":[{"type":"damage","amount":10}]},{"type":"interrupt","fx":"fx_1"}]);
    fs::write(file, skills.to_string()).unwrap();
    let mut a = BASIC.to_vec();
    a.push(("mm.effect_interrupt", "omit"));
    acknowledge(&root, &a);
    let r = run(&root, Some(&w.0)).unwrap();
    let report = &r["targets"]["mythicmobs"];
    assert!(report["dispositions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["logical"] == "/combat/skills/0/effects/1/fx" && d["decision"] == "omitted"));
    assert!(report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["code"] == "true_damage_forces_ignore_armor"));
    let output = w.0.join("imported-mm/mythicmobs");
    let mob = fs::read_to_string(output.join("Mobs/TS_lanternkeeper.yml")).unwrap();
    assert!(mob.contains("res_sea_2efoam") && mob.contains("res_sea_5ffoam"));
    let body = fs::read_to_string(output.join("Skills/TS_lanternkeeper_Effect_0.yml")).unwrap();
    assert!(body.contains("ia=true") && body.contains("sound{s=block.bell.use"));
    let call =
        fs::read_to_string(output.join("Skills/TS_lanternkeeper_Cast_beaconflash.yml")).unwrap();
    assert!(call.contains("res_sea_2efoam") && !call.contains("res_sea_5ffoam"));
}

#[test]
fn lifecycle_calls_must_not_replace_an_enemy_or_location_with_the_caster() {
    for trigger in ["~onSpawn", "~onDamaged <50%", "~onDeath"] {
        for selector in [
            "@RandomThreatTarget",
            "@RTT",
            "@ThreatTable",
            "@TT",
            "@TargetLocation",
            "@target",
        ] {
            let w = Work::new();
            w.source(&format!("Keeper:\n  Type: HUSK\n  Skills:\n    - skill{{s=Wave}} {selector} {trigger}\n    - damage{{a=2}} @target ~onTimer:20\n"),
                     "Wave:\n  Skills:\n    - delay 2\n    - damage{a=9}\n");
            let r = importers::mythicmobs::import(&w.0, &w.0.join("dest"), true).unwrap();
            assert_eq!(r["ok"], false, "{selector} {trigger}");
            assert!(
                r["unsupported"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["code"] == "unavailable_focus"
                        && d["file"] == "Mobs/source.yml"
                        && d["line"] == 4),
                "{selector} {trigger}: {r}"
            );
        }
    }
}

#[test]
fn a_stance_only_callback_still_checks_repeat_and_area_arguments() {
    for line in [
        "skill{s=Shift;repeat=bogus} @self",
        "skill{s=Shift} @PIR{r=12;bogus=2}",
    ] {
        let w = Work::new();
        w.source(&format!("Keeper:\n  Type: HUSK\n  Skills:\n    - skill{{s=Attack}} @target ~onTimer:20\n    - {line} ~onDamaged <50%\n"),
                 "Shift:\n  Skills:\n    - setstance{s=angry}\nAttack:\n  Skills:\n    - damage{a=2}\n");
        let r = importers::mythicmobs::import(&w.0, &w.0.join("dest"), true).unwrap();
        assert_eq!(r["ok"], false, "{line}");
        assert!(
            r["unsupported"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["line"] == 5
                    && matches!(
                        d["code"].as_str(),
                        Some("invalid_repeat" | "selector_parameters")
                    )),
            "{r}"
        );
    }
}
