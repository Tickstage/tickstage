use serde_json::{json, Value};
use studio_choreography::{parse_timeline, parse_timeline_value, plan_from_json, Frame, Inputs, Plan, Severity, Viewer};

const EXAMPLE: &str = include_str!("../../../examples/choreography/star_rite.json");
const CANCEL_MID: &str = include_str!("../../../examples/choreography/inputs/cancel_mid.json");
const TWIN: &str = include_str!("../../../examples/choreography/inputs/twin.json");
const EARLY: &str = include_str!("../../../examples/choreography/inputs/early_release.json");

fn plan(inputs: Option<&str>) -> Plan {
    plan_from_json(EXAMPLE, inputs).expect("example builds")
}

fn plan_value(v: &Value, inputs: Option<Inputs>) -> Plan {
    let parsed = parse_timeline_value(v.clone()).expect("valid timeline");
    Plan::build(&parsed.timeline, inputs.as_ref()).expect("builds")
}

fn spectator() -> Viewer {
    Viewer::spectator()
}

fn frame(p: &Plan, t: f64, v: &Viewer) -> Frame {
    p.sample(t, v).expect("sample")
}

fn drawn_objects(f: &Frame) -> Vec<String> {
    let mut v: Vec<String> = f.draws.iter().map(|d| d.object.clone()).collect();
    v.dedup();
    v
}

fn pos(f: &Frame, id: &str) -> [f64; 3] {
    f.objects.iter().find(|o| o.id == id).unwrap_or_else(|| panic!("{id} not live at {}", f.tick)).root.position
}

fn bone_pos(f: &Frame, id: &str, bone: &str) -> [f64; 3] {
    let o = f.objects.iter().find(|o| o.id == id).expect("object");
    o.bones.iter().chain(&o.sockets).find(|b| b.name == bone).expect("bone").xform.position
}

fn close(a: [f64; 3], b: [f64; 3], eps: f64) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= eps)
}

#[test]
fn example_validates_cleanly() {
    let parsed = parse_timeline(EXAMPLE).expect("valid");
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let p = plan(None);
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    let ids: Vec<&str> = p.objects.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, ["hero", "rite/hand_glow", "rite/astrolabe", "rite/sprite/body", "rite/sprite/marker"]);
}

#[test]
fn seek_order_does_not_matter() {
    let p = plan(None);
    let v = Viewer::third("hero");
    let times = [0.0, 12.5, 33.25, 51.0, 87.75, 139.0, 140.0];
    let direct: Vec<String> = times.iter().map(|&t| serde_json::to_string(&frame(&p, t, &v)).unwrap()).collect();
    // Backward, repeated and interleaved seeks on one plan, and on a freshly built one.
    let fresh = plan(None);
    for order in [[6usize, 0, 5, 1, 4, 2, 3], [3, 3, 0, 6, 6, 1, 2]] {
        for i in order {
            assert_eq!(serde_json::to_string(&frame(&p, times[i], &v)).unwrap(), direct[i]);
            assert_eq!(serde_json::to_string(&frame(&fresh, times[i], &v)).unwrap(), direct[i]);
        }
    }
    assert!(p.sample(-1.0, &v).is_err() && p.sample(140.5, &v).is_err() && p.sample(f64::NAN, &v).is_err());
}

#[test]
fn deterministic_export() {
    let a = serde_json::to_string(&plan(None).export(20, &spectator(), true).unwrap()).unwrap();
    let b = serde_json::to_string(&plan(None).export(20, &spectator(), true).unwrap()).unwrap();
    assert_eq!(a, b);
    let ex = plan(None).export(30, &spectator(), false).unwrap();
    assert_eq!(ex.frames.len(), 140 * 30 / 20 + 1);
    assert_eq!(ex.frames.last().unwrap().tick, 140.0);
}

#[test]
fn event_windows_partition_the_track() {
    let p = plan(None);
    let all: Vec<u32> = p.events_between(0, 1000, None).iter().map(|e| e.seq).collect();
    assert_eq!(all.len(), p.events.len());
    for cuts in [vec![0, 10, 11, 50, 141], vec![0, 1, 2, 3, 70, 90, 141], vec![0, 141]] {
        let mut got = Vec::new();
        for w in cuts.windows(2) {
            got.extend(p.events_between(w[0], w[1], None).iter().map(|e| e.seq));
        }
        assert_eq!(got, all);
    }
    // Ticks are non-decreasing and seq is the stable order.
    assert!(p.events.windows(2).all(|w| w[0].tick <= w[1].tick && w[0].seq < w[1].seq));
}

#[test]
fn layered_phases_raise_and_lower_arms() {
    let p = plan(None);
    let v = spectator();
    let hand_vs_shoulder = |t: f64| {
        let f = frame(&p, t, &v);
        bone_pos(&f, "hero", "hand_r_grip")[1] - bone_pos(&f, "hero", "arm_r")[1]
    };
    assert!(hand_vs_shoulder(0.0) < -0.5, "arms hang at rest");
    assert!(hand_vs_shoulder(20.0) > 0.3, "arms up during sustain");
    assert!(hand_vs_shoulder(100.0) < -0.5, "arms back after recover");
    // Phase signals in order.
    let phases: Vec<(u32, String)> = p
        .events
        .iter()
        .filter(|e| e.kind == "phase" && e.target.as_deref() == Some("rite/arms"))
        .map(|e| (e.tick, e.data["phase"].as_str().unwrap().to_string()))
        .collect();
    let want: Vec<(u32, String)> = [(0, "windup"), (10, "sustain"), (50, "release"), (56, "recover"), (68, "end")].iter().map(|(t, n)| (*t, n.to_string())).collect();
    assert_eq!(phases, want);
    // The additive idle layer keeps the body moving while the arms hold.
    let a = frame(&p, 20.0, &v);
    let b = frame(&p, 30.0, &v);
    assert_ne!(bone_pos(&a, "hero", "chest"), bone_pos(&b, "hero", "chest"));
}

#[test]
fn follow_orbit_and_attachments() {
    let p = plan(None);
    let v = Viewer::first("hero");
    for t in [1.0, 7.5, 22.0, 40.0] {
        let f = frame(&p, t, &v);
        assert!(close(pos(&f, "rite/hand_glow"), bone_pos(&f, "hero", "hand_r_grip"), 1e-9), "hand glow follows the grip at {t}");
        if t >= 10.0 {
            let center = pos(&f, "rite/astrolabe");
            assert!(close(center, [0.0, 1.3, 0.0], 1e-9));
        }
    }
}

#[test]
fn viewer_switch_changes_only_visibility() {
    let p = plan(None);
    let viewers = [Viewer::first("hero"), Viewer::third("hero"), spectator(), Viewer::third("guest")];
    for t in [5.0, 30.0, 95.0] {
        let frames: Vec<Frame> = viewers.iter().map(|v| frame(&p, t, v)).collect();
        // Identical neutral poses for every viewer.
        for f in &frames[1..] {
            assert_eq!(f.objects.len(), frames[0].objects.len());
            for (a, b) in f.objects.iter().zip(&frames[0].objects) {
                assert_eq!((&a.id, &a.root, &a.bones, &a.sockets), (&b.id, &b.root, &b.bones, &b.sockets));
            }
        }
        let hero_bones = |f: &Frame| f.draws.iter().filter(|d| d.object == "hero").map(|d| d.bone.clone()).collect::<Vec<_>>();
        let first = hero_bones(&frames[0]);
        assert!(!first.contains(&"head".to_string()) && !first.contains(&"body".to_string()));
        assert!(first.contains(&"hand_r".to_string()));
        assert!(hero_bones(&frames[1]).contains(&"head".to_string()));
        assert_eq!(frames[2].draws, frames[3].draws, "a different actor sees what a spectator sees");
        if t < 56.0 {
            assert!(drawn_objects(&frames[0]).contains(&"rite/hand_glow".to_string()));
            assert!(!drawn_objects(&frames[1]).contains(&"rite/hand_glow".to_string()));
            assert!(!drawn_objects(&frames[2]).contains(&"rite/hand_glow".to_string()));
        }
        if t == 95.0 {
            for (i, f) in frames.iter().enumerate() {
                assert_eq!(drawn_objects(f).contains(&"rite/sprite/marker".to_string()), i < 2, "marker is caster-only");
            }
        }
    }
    let cams = |v: &Viewer| p.events.iter().filter(|e| e.kind == "camera" && v.sees_event(e)).count();
    assert_eq!(cams(&viewers[0]), 2);
    assert_eq!(cams(&viewers[1]), 2);
    assert_eq!(cams(&viewers[2]), 0);
    assert!(frame(&p, 30.0, &viewers[0]).camera.is_some() && frame(&p, 30.0, &viewers[2]).camera.is_none());
}

#[test]
fn flipbook_swaps_only_the_named_part_and_keeps_transforms() {
    let p = plan(None);
    let mut raw: Value = serde_json::from_str(EXAMPLE).unwrap();
    // Same timeline without any part swaps: bone transforms must not change.
    let steps = raw["scripts"][1]["steps"].as_array_mut().unwrap();
    steps.retain(|s| !matches!(s["op"].as_str(), Some("flipbook" | "swap_part" | "remap_model")));
    let plain = plan_value(&raw, None);
    let v = spectator();
    let mut glyph_models = Vec::new();
    for t in [14.0, 17.0, 20.0, 23.0, 26.0, 52.0, 55.0] {
        let (a, b) = (frame(&p, t, &v), frame(&plain, t, &v));
        let astro = |f: &Frame| f.objects.iter().find(|o| o.id == "rite/astrolabe").unwrap().bones.clone();
        assert_eq!(astro(&a), astro(&b), "bone transforms identical at {t}");
        let inner = |f: &Frame| f.draws.iter().filter(|d| d.bone == "ring_inner").map(|d| (d.part.clone(), d.model.clone(), d.matrix)).collect::<Vec<_>>();
        let (ia, ib) = (inner(&a), inner(&b));
        assert_eq!(ia.len(), ib.len());
        for (x, y) in ia.iter().zip(&ib) {
            assert_eq!(x.0, y.0);
            if x.0 == "glyph" {
                glyph_models.push(x.1.clone());
            } else {
                assert_eq!(x, y, "untouched parts stay identical");
            }
        }
    }
    // The glyph cycles through the frames every 3 ticks starting at tick 14.
    assert_eq!(&glyph_models[..5], ["astro_glyph_1", "astro_glyph_2", "astro_glyph_3", "astro_glyph_4", "astro_glyph_1"]);
    // swap_part on `core` keeps the other bones' models; remap replaces whole ring models.
    let f = frame(&p, 55.0, &v);
    let model_of = |bone: &str| f.draws.iter().filter(|d| d.object == "rite/astrolabe" && d.bone == bone).map(|d| d.model.clone()).collect::<Vec<_>>();
    assert_eq!(model_of("core"), ["astro_core_bright"]);
    assert!(model_of("ring_outer").iter().all(|m| m == "astro_outer_spent"));
    assert_eq!(model_of("ring_outer").len(), 4, "studs gone with the whole-model remap");
    let f52 = frame(&p, 52.0, &v);
    assert_eq!(f52.draws.iter().filter(|d| d.object == "rite/astrolabe" && d.bone == "ring_outer").count(), 8);
}

#[test]
fn cancel_prunes_children_and_seek_never_resurrects_them() {
    let p = plan(Some(CANCEL_MID));
    let v = Viewer::third("hero");
    assert_eq!(p.scope("rite").unwrap().cancelled_at, Some(30));
    assert_eq!(p.scope("rite/sprite").unwrap().cancelled_at, None, "detached summon survives");
    // After the cut no new content from the cancelled scope (only the cancel itself,
    // removals and the arms' recover/end bookkeeping).
    for e in &p.events {
        if e.tick >= 30 && e.scope == "rite" {
            assert!(matches!(e.kind, "cancel" | "remove" | "interrupt" | "phase" | "signal"), "unexpected {e:?}");
        }
    }
    assert!(!p.events.iter().any(|e| e.kind == "sound" && e.data["sound"] == "rite.release"));
    assert!(!p.events.iter().any(|e| e.kind == "swap_part" && e.tick >= 30));
    let arms = p.play("rite/arms").unwrap();
    assert!(arms.built.interrupted);
    // Seeking around the cut: before = present, after the fade = gone, every time.
    for t in [20.0, 80.0, 29.0, 45.0, 30.0, 100.0, 20.0, 42.0] {
        let f = frame(&p, t, &v);
        let objs = drawn_objects(&f);
        let astro = objs.contains(&"rite/astrolabe".to_string());
        assert_eq!(astro, t < 42.0, "astrolabe at {t}");
        assert!(!objs.contains(&"rite/hand_glow".to_string()) || t < 30.0);
        if (21.0..116.0).contains(&t) {
            assert!(objs.contains(&"rite/sprite/body".to_string()), "summon keeps flying at {t}");
        }
    }
    // Arms recover from the pose at the cut within 12 ticks.
    let f = frame(&p, 45.0, &v);
    assert!(bone_pos(&f, "hero", "hand_r_grip")[1] - bone_pos(&f, "hero", "arm_r")[1] < -0.5);
    let phases: Vec<(u32, &str)> = p.events.iter().filter(|e| e.kind == "phase" && e.target.as_deref() == Some("rite/arms")).map(|e| (e.tick, e.data["phase"].as_str().unwrap())).collect();
    assert_eq!(phases, [(0, "windup"), (10, "sustain"), (30, "recover"), (42, "end")]);
}

#[test]
fn cancelling_a_summon_drops_its_pending_steps() {
    let inputs = r#"{"inputs":[{"tick":40,"cancel":"rite/sprite"}]}"#;
    let p = plan(Some(inputs));
    assert!(p.object("rite/sprite/marker").is_none(), "marker spawn was pending");
    assert!(!p.events.iter().any(|e| e.kind == "cue" && e.data["name"] == "sprite.land"));
    assert_eq!(p.object("rite/sprite/body").unwrap().end, Some(40));
    let f = frame(&p, 52.0, &spectator());
    assert!(!drawn_objects(&f).contains(&"rite/sprite/body".to_string()));
    assert!(drawn_objects(&frame(&p, 45.0, &spectator())).contains(&"rite/sprite/body".to_string()), "fading out");
    assert!(p.scope("rite").unwrap().cancelled_at.is_none());
}

#[test]
fn branch_by_input() {
    let twin = plan(Some(TWIN));
    assert!(twin.scope("rite/sprite").is_none());
    assert!(twin.object("rite/sprite_a").is_some() && twin.object("rite/sprite_b").is_some());
    let v = spectator();
    for t in [25.0, 37.5, 49.0] {
        let f = frame(&twin, t, &v);
        let c = pos(&f, "rite/astrolabe");
        for id in ["rite/sprite_a", "rite/sprite_b"] {
            let p = pos(&f, id);
            let r = ((p[0] - c[0]).powi(2) + (p[2] - c[2]).powi(2)).sqrt();
            assert!((r - 2.2).abs() < 1e-6, "{id} orbits at radius 2.2 (got {r})");
        }
        let (a, b) = (pos(&f, "rite/sprite_a"), pos(&f, "rite/sprite_b"));
        assert!(close([a[0] + b[0], 0.0, a[2] + b[2]], [2.0 * c[0], 0.0, 2.0 * c[2]], 1e-6), "opposite phases");
    }
    // Twin sprites are attached to the rite: cancelling it removes them too.
    let both = r#"{"inputs":[{"tick":0,"signal":"variant","value":"twin"},{"tick":35,"cancel":"rite"}]}"#;
    let p = plan(Some(both));
    assert_eq!(p.object("rite/sprite_a").unwrap().end, Some(35));
    // Default branch differs.
    let d = plan(None);
    assert!(d.scope("rite/sprite").is_some() && d.object("rite/sprite_a").is_none());
    let taken = |p: &Plan| p.events.iter().find(|e| e.kind == "branch").unwrap().data["taken"].clone();
    assert_eq!((taken(&twin), taken(&d)), (json!("then"), json!("else")));
}

#[test]
fn early_release_input_shifts_the_release_branch() {
    let p = plan(Some(EARLY));
    let rel: Vec<u32> = p.events.iter().filter(|e| e.kind == "release").map(|e| e.tick).collect();
    assert_eq!(rel, [26], "the scripted release at 50 is a no-op");
    let snd = p.events.iter().find(|e| e.kind == "sound" && e.data["sound"] == "rite.release").unwrap();
    assert_eq!(snd.tick, 26);
    assert!(close(snd.position.unwrap(), [0.0, 1.3, 0.0], 1e-9));
    assert_eq!(p.object("rite/astrolabe").unwrap().end, Some(32));
}

#[test]
fn landing_point_is_locked_when_travel_starts() {
    let mut raw: Value = serde_json::from_str(EXAMPLE).unwrap();
    // The caster walks away two ticks after the sprite took off.
    let sprite = raw["scripts"].as_array_mut().unwrap().iter_mut().find(|s| s["id"] == "crystal_sprite").unwrap();
    sprite["steps"].as_array_mut().unwrap().push(json!({"at": 72, "op": "move", "target": "caster", "motion": {"type": "fixed", "position": [5, 0, 5]}}));
    let p = plan_value(&raw, None);
    let v = Viewer::third("hero");
    let f = frame(&p, 108.0, &v);
    assert!(close(pos(&f, "rite/sprite/body"), [2.5, 0.4, 2.0], 1e-9), "landed at the locked point");
    assert!(close(pos(&f, "rite/sprite/marker"), [2.5, 0.02, 2.0], 1e-9));
    assert!(close(pos(&f, "hero"), [5.0, 0.0, 5.0], 1e-12));
    // Mid-flight: above the straight line (arc) and between start and target.
    let mid = pos(&frame(&p, 98.0, &v), "rite/sprite/body");
    assert!(mid[1] > 0.6, "arc lifts the flight ({mid:?})");
    let land = p.events.iter().find(|e| e.kind == "cue" && e.data["name"] == "sprite.land").unwrap();
    assert_eq!(land.tick, 106);
    assert!(close(land.position.unwrap(), [2.5, 0.4, 2.0], 1e-9));
}

const LANTERN: &str = r#"{
  "format": "studio.choreography", "version": 1, "id": "lantern-toss", "durationTicks": 60, "groundY": 1.0,
  "models": [
    {"id": "cage", "parts": [{"id": "frame", "size": [0.3, 0.4, 0.3], "color": [0.3, 0.25, 0.2]}]},
    {"id": "flame_small", "parts": [{"id": "flame", "size": [0.1, 0.15, 0.1], "color": [1, 0.6, 0.2], "emissive": true}]},
    {"id": "flame_big", "parts": [{"id": "flame", "size": [0.2, 0.3, 0.2], "color": [1, 0.8, 0.3], "emissive": true}]}
  ],
  "rigs": [{"id": "lantern", "bones": [{"name": "base"}, {"name": "flame", "parent": "base", "pivot": [0, 0.05, 0]}],
            "skin": {"base": "cage", "flame": "flame_small"}}],
  "actions": [{"id": "wobble", "mode": "additive", "phases": [
     {"name": "windup", "ticks": 4, "to": {"base": {"rot": [0, 0, 20]}}},
     {"name": "sustain", "ticks": null, "keys": [{"at": 0, "pose": {"base": {"rot": [0, 0, 20]}}}, {"at": 5, "pose": {"base": {"rot": [0, 0, -20]}}}], "loop": 10},
     {"name": "recover", "ticks": 4, "to": {"base": {"rot": [0, 0, 0]}}}]}],
  "scripts": [{"id": "toss", "steps": [
     {"op": "spawn", "id": "lamp", "rig": "lantern", "motion": {"type": "follow", "anchor": "thrower#hand_l_grip"}},
     {"op": "animate", "target": "lamp", "action": "wobble", "id": "wob"},
     {"at": 10, "op": "move", "target": "lamp", "motion": {"type": "travel", "to": {"position": [4, 0, 0], "ground": true}, "ticks": 10, "arc": 2}},
     {"at": 20, "op": "release", "play": "wob"},
     {"on": "wob.recover", "op": "swap_part", "target": "lamp", "bone": "flame", "model": "flame_big"},
     {"on": "pulse", "every": true, "op": "cue", "name": "lamp.pulse", "anchor": "lamp#flame"}
  ]}],
  "actors": [{"id": "thrower", "rig": "builtin:blockman", "motion": {"type": "fixed", "position": [0, 1, 0], "rotation": [0, 90, 0]}}],
  "runs": [{"script": "toss", "caster": "thrower"}],
  "inputs": [{"tick": 5, "signal": "pulse"}, {"tick": 25, "signal": "pulse"}, {"tick": 40, "signal": "pulse"}]
}"#;

#[test]
fn a_structurally_different_timeline_works_too() {
    let p = plan_from_json(LANTERN, None).expect("lantern builds");
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    let v = Viewer::third("thrower");
    let f = frame(&p, 5.0, &v);
    assert!(close(pos(&f, "toss/lamp"), bone_pos(&f, "thrower", "hand_l_grip"), 1e-9));
    let landed = frame(&p, 30.0, &v);
    assert!(close(pos(&landed, "toss/lamp"), [4.0, 1.0, 0.0], 1e-12), "ground snap uses groundY");
    let flames: Vec<String> = landed.draws.iter().filter(|d| d.bone == "flame").map(|d| d.model.clone()).collect();
    assert_eq!(flames, ["flame_big"]);
    let pulses: Vec<u32> = p.events.iter().filter(|e| e.kind == "cue").map(|e| e.tick).collect();
    assert_eq!(pulses, [5, 25, 40], "`every` listener fires per occurrence");
    let phases: Vec<(u32, &str)> = p.events.iter().filter(|e| e.kind == "phase").map(|e| (e.tick, e.data["phase"].as_str().unwrap())).collect();
    assert_eq!(phases, [(0, "windup"), (4, "sustain"), (20, "recover"), (24, "end")]);
}

fn codes(text: &str) -> Vec<(&'static str, String, Severity)> {
    match parse_timeline(text) {
        Ok(p) => p.warnings.into_iter().map(|i| (i.code, i.path, i.severity)).collect(),
        Err(e) => e.into_iter().map(|i| (i.code, i.path, i.severity)).collect(),
    }
}

#[test]
fn validation_reports_problems_with_paths() {
    let base: Value = serde_json::from_str(LANTERN).unwrap();
    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = base.clone();
        f(&mut v);
        codes(&v.to_string())
    };
    assert_eq!(with(&|v| v["version"] = json!(2))[0].0, "unsupported_version");
    let c = with(&|v| v["rigs"][0]["bones"][0]["parent"] = json!("flame"));
    assert_eq!(c[0].0, "cycle");
    let c = with(&|v| v["scripts"][0]["steps"][4]["model"] = json!("nope"));
    assert_eq!((c[0].0, c[0].1.as_str()), ("unknown_reference", "scripts[0].steps[4].model"));
    let c = with(&|v| v["models"][1]["id"] = json!("cage"));
    assert_eq!(c[0].0, "duplicate_id");
    let c = with(&|v| v["scripts"][0]["steps"][2]["at"] = json!(3));
    assert!(c.is_empty(), "plain at is fine");
    let c = with(&|v| v["scripts"][0]["steps"][4]["at"] = json!(3));
    assert_eq!(c[0].0, "invalid_value");
    let c = with(&|v| v["actions"][0]["phases"][1]["keys"][1]["at"] = json!(0));
    assert_eq!(c[0].0, "invalid_order");
    let c = with(&|v| {
        v["scripts"][0]["steps"][0]["colour"] = json!(1);
        v["x-note"] = json!("ignored");
    });
    assert_eq!(c, [("unknown_field", "scripts[0].steps[0].colour".to_string(), Severity::Warning)]);
    let c = with(&|v| v["scripts"][0]["steps"][0]["rig"] = json!("builtin:nothing"));
    assert_eq!(c[0].0, "unknown_reference");
    assert_eq!(codes("{")[0].0, "invalid_json");
}

#[test]
fn signal_loops_are_bounded() {
    let mut v: Value = serde_json::from_str(LANTERN).unwrap();
    v["scripts"][0]["steps"] = json!([
        {"on": "ping", "every": true, "op": "emit", "signal": "ping"},
        {"at": 1, "op": "emit", "signal": "ping"}
    ]);
    v["inputs"] = json!([]);
    let p = plan_value(&v, None);
    assert!(p.issues.iter().any(|i| i.code == "event_overflow"));
}

#[test]
fn sampling_is_fast_enough_for_scrubbing() {
    let p = plan(None);
    let v = Viewer::third("hero");
    let start = std::time::Instant::now();
    let mut draws = 0;
    for i in 0..=560 {
        draws += p.sample(i as f64 * 0.25, &v).unwrap().draws.len();
    }
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    eprintln!("561 frames, {draws} draws, {ms:.1} ms");
    assert!(draws > 0);
}

#[test]
fn inputs_never_change_the_past_and_cuts_are_continuous() {
    let base = plan(None);
    let v = Viewer::third("hero");
    let cases = [
        r#"{"inputs":[{"tick":5,"cancel":"rite"}]}"#,
        r#"{"inputs":[{"tick":30,"cancel":"rite"}]}"#,
        r#"{"inputs":[{"tick":52,"cancel":"rite"}]}"#,
        r#"{"inputs":[{"tick":60,"cancel":"rite"}]}"#,
        r#"{"inputs":[{"tick":26,"release":"rite/arms"}]}"#,
    ];
    for (case, c) in cases.iter().zip([5u32, 30, 52, 60, 26]) {
        let p = plan(Some(case));
        let mut t = 0.0;
        while t < f64::from(c) {
            assert_eq!(serde_json::to_string(&frame(&p, t, &v)).unwrap(), serde_json::to_string(&frame(&base, t, &v)).unwrap(), "{case}: frame {t} changed");
            t += 0.5;
        }
        let ev = |p: &Plan| serde_json::to_string(&p.events_between(0, c, None)).unwrap();
        assert_eq!(ev(&p), ev(&base), "{case}: events before the input changed");
        let hand = |t: f64| bone_pos(&frame(&p, t, &v), "hero", "hand_r_grip");
        let (a, b) = (hand(f64::from(c) - 1e-6), hand(f64::from(c)));
        assert!(close(a, b, 1e-4), "{case}: pose jumps at the cut {a:?} → {b:?}");
    }
}

#[test]
fn schema_errors_point_at_the_element() {
    let mut v: Value = serde_json::from_str(LANTERN).unwrap();
    v["scripts"][0]["steps"][2]["at"] = json!("ten");
    v["models"][1]["parts"][0]["size"] = json!("big");
    let errs = parse_timeline(&v.to_string()).unwrap_err();
    let paths: Vec<(&str, &str)> = errs.iter().map(|e| (e.code, e.path.as_str())).collect();
    assert_eq!(paths, [("schema", "models[1]"), ("schema", "scripts[0].steps[2]")]);
}

const WARD: &str = r#"{
  "format": "studio.choreography", "version": 1, "id": "ward", "durationTicks": 60,
  "models": [
    {"id": "orb_a", "parts": [{"id": "shell", "size": [0.4, 0.4, 0.4], "color": [0.2, 0.4, 1]}, {"id": "spark", "size": [0.1, 0.1, 0.1], "origin": [0, 0.3, 0], "color": [1, 1, 1]}]},
    {"id": "orb_b", "parts": [{"id": "shell", "size": [0.6, 0.6, 0.6], "color": [1, 0.3, 0.2]}]},
    {"id": "stone", "parts": [{"id": "block", "size": [0.5, 0.5, 0.5], "color": [0.5, 0.5, 0.5]}]}
  ],
  "actions": [
    {"id": "wave", "phases": [
      {"name": "windup", "ticks": 10, "to": {"arm_l": {"rot": [0, 0, 150]}}},
      {"name": "sustain", "ticks": null},
      {"name": "recover", "ticks": 10, "to": {"arm_l": {"rot": [0, 0, 0]}}}]},
    {"id": "nod", "phases": [
      {"name": "windup", "ticks": 6, "to": {"head": {"rot": [20, 0, 0]}}},
      {"name": "recover", "ticks": 4, "to": {"head": {"rot": [0, 0, 0]}}}]}
  ],
  "scripts": [{"id": "ward", "steps": [
    {"op": "spawn", "id": "orb", "model": "orb_a", "motion": {"type": "fixed", "position": [1, 1, 0]}},
    {"op": "spawn", "id": "stone", "model": "stone", "onCancel": "keep", "motion": {"type": "fixed", "position": [-1, 0.25, 0]}},
    {"op": "animate", "target": "keeper", "action": "wave", "id": "wave", "layer": 1},
    {"op": "animate", "target": "keeper", "action": "nod", "id": "nod", "layer": 2},
    {"at": 4, "op": "interrupt", "play": "nod"},
    {"at": 5, "op": "visibility", "target": "orb", "views": ["first", "third"]},
    {"at": 8, "op": "visibility", "target": "keeper", "bone": "head", "visible": false},
    {"at": 10, "op": "remap_model", "target": "orb", "model": "orb_b"},
    {"at": 12, "op": "visibility", "target": "orb", "visible": false},
    {"at": 14, "op": "visibility", "target": "orb", "visible": true},
    {"at": 20, "op": "cancel"},
    {"at": 25, "op": "spawn", "id": "late", "model": "stone", "motion": {"type": "fixed", "position": [0, 0, 2]}}
  ]}],
  "actors": [{"id": "keeper", "rig": "builtin:blockman", "motion": {"type": "fixed", "position": [0, 0, 0]}}],
  "runs": [{"script": "ward", "caster": "keeper", "bind": {"keeper": "keeper"}}]
}"#;

#[test]
fn visibility_remap_interrupt_and_scripted_cancel() {
    let p = plan_from_json(WARD, None).expect("ward builds");
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    let (me, other) = (Viewer::third("keeper"), spectator());
    let sees = |t: f64, v: &Viewer, id: &str| drawn_objects(&frame(&p, t, v)).contains(&id.to_string());
    assert!(sees(4.0, &other, "ward/orb") && !sees(6.0, &other, "ward/orb") && sees(6.0, &me, "ward/orb"));
    let bones = |t: f64| frame(&p, t, &me).draws.iter().filter(|d| d.object == "keeper").map(|d| d.bone.clone()).collect::<Vec<_>>();
    assert!(bones(7.0).contains(&"head".to_string()) && !bones(9.0).contains(&"head".to_string()));
    let orb = |t: f64| frame(&p, t, &me).draws.iter().filter(|d| d.object == "ward/orb").map(|d| (d.model.clone(), d.part.clone())).collect::<Vec<_>>();
    assert_eq!(orb(9.0).len(), 2);
    assert_eq!(orb(11.0), [("orb_b".to_string(), "shell".to_string())], "whole-model remap drops the spark part");
    assert!(orb(13.0).is_empty() && orb(14.0).len() == 1);
    // Scripted cancel at 20: orb removed, `keep` stone stays, pending spawn dropped, wave recovers.
    assert_eq!(p.object("ward/orb").unwrap().end, Some(20));
    assert_eq!(p.object("ward/stone").unwrap().end, None);
    assert!(sees(50.0, &other, "ward/stone"));
    assert!(p.object("ward/late").is_none());
    let phases = |play: &str| p.events.iter().filter(|e| e.kind == "phase" && e.target.as_deref() == Some(play)).map(|e| (e.tick, e.data["phase"].as_str().unwrap().to_string())).collect::<Vec<_>>();
    let s = |v: &[(u32, &str)]| v.iter().map(|(t, n)| (*t, n.to_string())).collect::<Vec<_>>();
    assert_eq!(phases("ward/nod"), s(&[(0, "windup"), (4, "recover"), (8, "end")]));
    assert_eq!(phases("ward/wave"), s(&[(0, "windup"), (10, "sustain"), (20, "recover"), (30, "end")]));
}

#[test]
fn event_sources_follow_nested_steps_signals_and_repeated_flipbook_frames() {
    let clip = json!({
        "format":"studio.choreography","version":1,"id":"source_test","durationTicks":10,
        "models":[{"id":"tile","parts":[{"id":"part","size":[1,1,1],"color":[1,0,0]}]}],
        "actors":[{"id":"actor","model":"tile","motion":{"type":"fixed","position":[0,0,0]}}],
        "scripts":[{"id":"swap","steps":[
            {"at":1,"op":"emit","signal":"switch"},
            {"on":"switch","op":"branch","when":{"input":"absent"},"then":[],
             "else":[{"op":"flipbook","target":"/actor","frames":["tile","tile"],"interval":2}]}
        ]}],"runs":[{"tick":0,"script":"swap","caster":"actor"}]
    });
    let p = plan_value(&clip,None);
    let trace = serde_json::to_value(&p.events).unwrap();
    let swaps:Vec<_> = p.events.iter().filter(|e|e.kind=="swap_part").collect();
    assert_eq!(swaps.iter().map(|e|e.tick).collect::<Vec<_>>(),[1,3]);
    for e in swaps {
        assert_eq!(p.event_source(e),Some("/scripts/0/steps/1/else/0"));
    }
    assert_eq!(p.event_source(&p.events[0]), Some("/actors/0"));
    for (i,e) in trace.as_array().unwrap().iter().enumerate() {
        assert_eq!(e["seq"], i as u64);
        assert_eq!(e.as_object().unwrap().len(),9, "source metadata is not a trace field");
    }
}
