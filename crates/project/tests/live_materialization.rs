use serde_json::json;
use std::path::Path;
use tickstage_project::{load_project, materialize_encounter, ProjectIR};

fn prism() -> ProjectIR {
    load_project(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects/prism-choir"))
        .unwrap()
        .ir
}

#[test]
fn auto_box_uses_runtime_geometry_and_explicit_box_keeps_dimensions() {
    let mut ir = prism();
    ir.manifest.fields["models"]["prism_colossus"]["hitbox"] = json!({"mode":"auto"});
    let auto = materialize_encounter(&ir, "prism-choir", None).unwrap();
    assert!(!auto.meta.mob_hitboxes.contains_key("colossus"));
    let explicit = json!({"mode":"explicit","width":2.25,"height":4});
    ir.manifest.fields["models"]["prism_colossus"]["hitbox"] = explicit.clone();
    let sized = materialize_encounter(&ir, "prism-choir", None).unwrap();
    assert_eq!(sized.meta.mob_hitboxes["colossus"], explicit);
}

#[test]
fn area_and_director_cue_default_to_the_event_point() {
    let ir = prism();
    let m = materialize_encounter(&ir, "prism-choir", None).unwrap();
    let b = &m.fx_bindings.bindings;
    assert_eq!(b["fx.choir_hum"]["at"], "point");
    assert_eq!(b["fx.meteor_lattice"]["at"], "point");
    assert_eq!(b["fx.prism_shatter"]["at"], "actor");
    assert_eq!(b["fx.prism_shatter"]["followYaw"], true);
}
