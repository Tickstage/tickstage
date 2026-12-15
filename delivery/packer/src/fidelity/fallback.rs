//! 离线、无原版素材时的纯算法几何回退：只为少数通用父模型生成几何与纹理变量，**不含任何贴图**。
//!
//! 几何由盒子/平面按方块单位直接构造（立方体家族、十字面片、台阶、地毯），纹理全部是 `#变量`，
//! 由引用它的子模型填写；不是原版文件，也不保证与原版逐字节一致（UV 走 item-fx 的默认推导）。
//! 贴图、具体方块模型（如 `block/stone`）、其余父模型一律不回退，仍由 item-fx 报缺失。

use serde_json::{json, Map, Value};

/// overlay 记录与模型文件里的来源标记。
pub const SOURCE: &str = "tickstage-fallback(geometry)";
const NOTE: &str = "tickstage 纯算法几何回退（只含纹理变量），不是原版文件，仅供离线预览";

/// 可回退的父模型（`minecraft:` 下的路径）。
pub const TEMPLATES: &[&str] = &[
    "block/cube",
    "block/cube_all",
    "block/cube_column",
    "block/cube_bottom_top",
    "block/cube_top",
    "block/orientable",
    "block/orientable_with_bottom",
    "block/leaves",
    "block/cross",
    "block/tinted_cross",
    "block/slab",
    "block/slab_top",
    "block/carpet",
    "item/handheld_rod",
];

const DIRS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn face(tex: &str, cull: Option<&str>, tint: bool) -> Value {
    let mut f = json!({ "texture": format!("#{tex}") });
    if let Some(c) = cull {
        f["cullface"] = json!(c);
    }
    if tint {
        f["tintindex"] = json!(0);
    }
    f
}

/// 轴对齐盒子；`tex(dir)` 给出各面的纹理变量，贴着方块边界的面带 cullface。
fn cuboid(from: [f64; 3], to: [f64; 3], tex: impl Fn(&str) -> &'static str, tint: bool) -> Value {
    let on_edge = |d: &str| match d {
        "down" => from[1] == 0.0,
        "up" => to[1] == 16.0,
        "north" => from[2] == 0.0,
        "south" => to[2] == 16.0,
        "west" => from[0] == 0.0,
        _ => to[0] == 16.0,
    };
    let faces: Map<String, Value> = DIRS.iter().map(|d| (d.to_string(), face(tex(d), on_edge(d).then_some(*d), tint))).collect();
    json!({ "from": from, "to": to, "faces": faces })
}

/// `block/cube` 的子模型：只把六个面的变量映射到语义变量。
fn cube_child(map: impl Fn(&str) -> &'static str, particle: &str) -> Value {
    let mut t: Map<String, Value> = DIRS.iter().map(|d| (d.to_string(), json!(format!("#{}", map(d))))).collect();
    t.insert("particle".into(), json!(format!("#{particle}")));
    json!({ "parent": "minecraft:block/cube", "textures": t })
}

/// 两片过方块中心、贯穿全宽的竖直面片，绕 y 转 45° 后按 rescale 拉伸，恰好连到对角的两条竖棱；双面。
fn cross(tint: bool) -> Value {
    let plane = |from: [f64; 3], to: [f64; 3], a: &str, b: &str| {
        json!({
            "from": from, "to": to, "shade": false,
            "rotation": { "origin": [8, 8, 8], "axis": "y", "angle": 45, "rescale": true },
            "faces": { (a): face("cross", None, tint), (b): face("cross", None, tint) },
        })
    };
    json!({
        "parent": "minecraft:block/block",
        "textures": { "particle": "#cross" },
        "elements": [plane([0.0, 0.0, 8.0], [16.0, 16.0, 8.0], "north", "south"), plane([8.0, 0.0, 0.0], [8.0, 16.0, 16.0], "west", "east")],
    })
}

fn slab(y0: f64, y1: f64) -> Value {
    let tex = |d: &str| match d {
        "down" => "bottom",
        "up" => "top",
        _ => "side",
    };
    json!({ "parent": "minecraft:block/block", "textures": { "particle": "#side" }, "elements": [cuboid([0.0, y0, 0.0], [16.0, y1, 16.0], tex, false)] })
}

/// `path` 为 `minecraft:` 之后的模型路径；不在 [`TEMPLATES`] 内返回 `None`。
pub fn template(path: &str) -> Option<Value> {
    let mut v = match path {
        "block/cube" => json!({ "parent": "minecraft:block/block", "elements": [cuboid([0.0; 3], [16.0; 3], |d| match d {
            "down" => "down", "up" => "up", "north" => "north", "south" => "south", "west" => "west", _ => "east",
        }, false)] }),
        "block/cube_all" => cube_child(|_| "all", "all"),
        "block/cube_column" => cube_child(|d| if matches!(d, "up" | "down") { "end" } else { "side" }, "side"),
        "block/cube_bottom_top" => cube_child(|d| match d { "up" => "top", "down" => "bottom", _ => "side" }, "side"),
        "block/cube_top" => cube_child(|d| if d == "up" { "top" } else { "side" }, "side"),
        "block/orientable_with_bottom" => cube_child(|d| match d { "up" => "top", "down" => "bottom", "north" => "front", _ => "side" }, "front"),
        "block/orientable" => json!({ "parent": "minecraft:block/orientable_with_bottom", "textures": { "bottom": "#top" } }),
        "block/leaves" => json!({ "parent": "minecraft:block/block", "textures": { "particle": "#all" }, "elements": [cuboid([0.0; 3], [16.0; 3], |_| "all", true)] }),
        "block/cross" => cross(false),
        "block/tinted_cross" => cross(true),
        "block/slab" => slab(0.0, 8.0),
        "block/slab_top" => slab(8.0, 16.0),
        "block/carpet" => json!({ "parent": "minecraft:block/block", "textures": { "particle": "#wool" }, "elements": [cuboid([0.0; 3], [16.0, 1.0, 16.0], |_| "wool", false)] }),
        // 与 item/handheld 只差 display；插件恒用 ItemDisplayTransform.NONE
        "item/handheld_rod" => json!({ "parent": "minecraft:item/handheld" }),
        _ => return None,
    };
    v["tickstage_fallback"] = json!(NOTE);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_parses_and_only_uses_texture_variables() {
        for p in TEMPLATES {
            let v = template(p).unwrap_or_else(|| panic!("{p}"));
            studio_item_fx::model::parse_model(&v).unwrap_or_else(|e| panic!("{p}: {e}"));
            for t in v["textures"].as_object().into_iter().flatten().filter_map(|(_, t)| t.as_str()) {
                assert!(t.starts_with('#'), "{p} 引用了具体贴图 {t}");
            }
        }
        assert!(template("block/stone").is_none());
        assert!(template("block/stairs").is_none());
    }
}
