#![allow(dead_code)]

use serde_json::{json, Value};
use studio_spatial_fx::{DecalConfig, FxMesh, RibbonConfig, Vec3};

pub fn decal(v: Value) -> DecalConfig {
    let mut base = json!({
        "id": "d",
        "spawnTick": 0,
        "position": [0, 0, 0],
        "timing": { "fadeInTicks": 0, "chargeTicks": 20, "holdTicks": 10, "fadeOutTicks": 5 }
    });
    merge(&mut base, v);
    let cfg: DecalConfig = serde_json::from_value(base).expect("decal json");
    cfg.validate("decal").expect("valid decal");
    cfg
}

pub fn ribbon(v: Value) -> RibbonConfig {
    let cfg: RibbonConfig = serde_json::from_value(v).expect("ribbon json");
    cfg.validate("ribbon").expect("valid ribbon");
    cfg
}

pub fn merge(a: &mut Value, b: Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k).or_insert(Value::Null), v);
            }
        }
        (a, b) => *a = b,
    }
}

pub fn assert_valid(meshes: &[FxMesh]) {
    for m in meshes {
        m.validate()
            .unwrap_or_else(|e| panic!("{} {:?}: {e}", m.source_id, m.layer));
        assert!(m.triangle_count() > 0, "empty mesh emitted");
    }
}

pub fn scene_path(name: &str) -> String {
    format!("{}/examples/scenes/{name}.json", env!("CARGO_MANIFEST_DIR"))
}

pub const SCENES: [&str; 3] = ["astrolabe", "light-ribbon", "echo-array"];

/// 网格全部顶点的世界坐标。
pub fn world_points(m: &FxMesh) -> Vec<Vec3> {
    (0..m.vertices.len() as u32).map(|i| m.pos(i)).collect()
}
