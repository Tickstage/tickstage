//! 正常构建、校验和再导出。外部 ZIP 仅含测试内生成的材质、模型和帧，不读取游戏或其缓存。

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use studio_delivery::zip::ZipReader;

fn dir(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("resources-{tag}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(feature = "preview")]
fn read_json(p: impl AsRef<Path>) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

fn command(cmd: &mut Command, exit: i32) -> Value {
    let res = cmd.output().unwrap();
    assert_eq!(res.status.code(), Some(exit), "{cmd:?}\n{}\n{}", String::from_utf8_lossy(&res.stdout), String::from_utf8_lossy(&res.stderr));
    serde_json::from_slice(&res.stdout).unwrap()
}

fn source(dir: &Path, id: &str, model: Value) -> PathBuf {
    let path = dir.join(format!("{id}.fx.json"));
    let value = json!({
        "format": "studio-fx-source", "formatVersion": 1, "id": id, "version": "0.1.0", "namespace": "artist",
        "durationTicks": 6, "anchor": {"mode": "fixed", "followYaw": false},
        "models": [{"id": "tile", "model": format!("{id}.json")}],
        "entities": [{"id": "tile", "model": "tile", "brightness": 15, "spawnTick": 0, "despawnTick": 6,
            "keyframes": [{"tick": 0, "translation": [0, 0, 0]}]}],
    });
    fs::write(&path, value.to_string()).unwrap();
    fs::write(dir.join(format!("{id}.json")), model.to_string()).unwrap();
    fs::write(dir.join("own.png"), studio_delivery::png::encode_rgba(4, 4, &[15, 230, 50, 255].repeat(16))).unwrap();
    path
}

fn build(out: &Path, inputs: &[PathBuf]) {
    command(Command::new(env!("CARGO_BIN_EXE_studio-fx")).arg("build").args(inputs).arg("--out").arg(out), 0);
    command(Command::new(env!("CARGO_BIN_EXE_studio-fx")).arg("verify").arg(out), 0);
    let zip = fs::read(out.join("resourcepack.zip")).unwrap();
    let z = ZipReader::open(&zip).unwrap();
    assert!(z.entries.iter().all(|e| !e.name.starts_with("assets/minecraft/")));
}

#[test]
fn build_requires_resolvable_cube_textures_and_inherited_geometry() {
    let d = dir("parents");
    let mut models = vec![];
    for (id, textures) in [
        ("cube_all", json!({"all":"#my_tile","my_tile":"own.png"})),
        ("cube_column", json!({"end":"own.png","side":"#end"})),
        ("cube_bottom_top", json!({"side":"own.png","bottom":"#side","top":"#side"})),
        ("cube_top", json!({"side":"own.png","top":"#side"})),
    ] {
        models.push(source(&d, id, json!({"parent": format!("block/{id}"), "textures": textures})));
    }
    let out = d.join("valid");
    build(&out, &models);
    let bytes = fs::read(out.join("resourcepack.zip")).unwrap();
    let zip = ZipReader::open(&bytes).unwrap();
    let model = zip.read_name("assets/artist/models/item/cube_all/tile.json").unwrap().unwrap();
    let value: Value = serde_json::from_slice(&model).unwrap();
    assert_eq!(value["parent"], "minecraft:block/cube_all");
    assert_eq!(value["textures"]["my_tile"], "artist:item/cube_all/own");
    assert!(value.get("elements").is_none());
    for (id, bad, code) in [
        ("alias", json!({"parent":"block/cube_all","textures":{"all":"#loop","loop":"#all"}}), "unknown_reference"),
        ("missing", json!({"parent":"block/cube_column","textures":{"side":"own.png"}}), "unknown_reference"),
        ("missing_top", json!({"parent":"block/cube_bottom_top","textures":{"side":"own.png","bottom":"#side"}}), "unknown_reference"),
        ("override", json!({"parent":"block/cube_top","textures":{"side":"own.png","top":"#side","up":"#side"}}), "invalid_value"),
        ("empty", json!({"parent":"block/cube_all","textures":{"all":"own.png"},"elements":[]}), "invalid_value"),
        ("unknown", json!({"parent":"block/stairs","textures":{"all":"own.png"}}), "invalid_value"),
        ("invalid", json!({"parent":"block/cube_all","textures":{"all":"minecraft:block/../not_a_tile"}}), "invalid_value"),
    ] {
        let out = d.join(format!("bad-{id}"));
        let v = command(Command::new(env!("CARGO_BIN_EXE_studio-fx")).arg("build").arg(source(&d, id, bad)).arg("--out").arg(&out), 1);
        assert!(v["errors"].as_array().unwrap().iter().any(|e| e["code"] == code), "{v}");
        assert!(!out.exists());
    }
}

#[cfg(feature = "preview")]
mod preview {
    use super::*;
    use std::collections::BTreeMap;
    use studio_delivery::png::encode_rgba;
    use studio_delivery::zip::write_zip;

    const TEX: &str = "assets/minecraft/textures/block/animated.png";
    const PARENT: &str = "assets/minecraft/models/block/cube_all.json";

    fn resources() -> BTreeMap<String, Vec<u8>> {
        let mut files = BTreeMap::new();
        files.insert("version.json".into(), br#"{"id":"1.21.11","pack_version":{"resource_major":75}}"#.to_vec());
        files.insert(PARENT.into(), br#"{"parent":"minecraft:block/synthetic","credit":"test-only-in-memory"}"#.to_vec());
        files.insert(
            "assets/minecraft/models/block/synthetic.json".into(),
            serde_json::to_vec(&json!({
                "elements":[{"from":[0,0,0], "to":[16,8,16], "faces":{
                    "down":{"texture":"#all"}, "up":{"texture":"#all"}, "north":{"texture":"#all"},
                    "south":{"texture":"#all"}, "east":{"texture":"#all"}, "west":{"texture":"#all"}}}]
            }))
            .unwrap(),
        );
        files.insert(TEX.into(), encode_rgba(2, 4, &[[240, 10, 10, 255].repeat(4), [10, 10, 240, 255].repeat(4)].concat()));
        files.insert(format!("{TEX}.mcmeta"), br#"{"animation":{"frametime":1},"credit":"test-only-in-memory"}"#.to_vec());
        files.insert("assets/minecraft/models/item/generated.json".into(), br#"{"credit":"metadata only"}"#.to_vec());
        files.insert("assets/minecraft/textures/block/not_used.png".into(), b"invalid but never needed".to_vec());
        files
    }

    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut stack = vec![root.to_owned()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let p = entry.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    files.insert(p.strip_prefix(root).unwrap().to_owned(), fs::read(p).unwrap());
                }
            }
        }
        files
    }

    fn clean(out: &Path, zip: &Path, inputs: &BTreeMap<String, Vec<u8>>) {
        for (file, data) in snapshot(out) {
            assert!(!file.starts_with("pack/assets/minecraft"), "{file:?}");
            assert!(!file.to_string_lossy().contains("assets/minecraft/"), "{file:?}");
            let text = String::from_utf8_lossy(&data);
            assert!(!text.contains(zip.to_str().unwrap()) && !text.contains("test-only-in-memory"), "{file:?}");
            for input in inputs.values() {
                assert_ne!(&data, input, "{file:?}");
            }
        }
    }

    fn preview(bundle: &Path, out: &Path, zip: Option<&Path>, render: bool) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_studio-fx-preview"));
        cmd.arg(bundle).arg("--out").arg(out).args(["--ticks", "1,2", "--size", "192x160", "--no-video", "--time", "day", "--no-ground"]);
        if !render {
            cmd.arg("--layers-only");
        }
        if let Some(z) = zip {
            cmd.arg("--client-jar").arg(z);
        }
        cmd
    }

    fn import(scene: &Path, out: &Path, exit: i32) -> Value {
        command(
            Command::new(env!("CARGO_BIN_EXE_studio-fx")).arg("from-scene").arg(scene).arg("--out").arg(out).args(["--namespace", "qa"]),
            exit,
        )
    }

    fn dominant_pixels(out: &Path, name: &str, channel: usize) -> usize {
        let frame = |path: &str| studio_item_fx::texture::decode_png(&fs::read(out.join(path)).unwrap()).unwrap().2;
        let bg = frame("background.png");
        frame(name)
            .chunks_exact(4)
            .zip(bg.chunks_exact(4))
            .filter(|(p, b)| p != b && p[channel] > 60 && p[channel] / 3 > p[(channel + 1) % 3] && p[channel] / 3 > p[(channel + 2) % 3])
            .count()
    }

    #[test]
    fn offline_cube_is_renderable_approximate_and_round_trips_as_a_reference() {
        let d = dir("offline");
        let b = d.join("bundle");
        build(&b, &[source(&d, "cube", json!({"parent":"block/cube_all","textures":{"all":"own.png"}}))]);
        let before = snapshot(&b);
        let out = d.join("out");
        let gpu = std::env::var_os("STUDIO_SKIP_GPU_TESTS").is_none();
        let summary = command(&mut preview(&b, &out, None, gpu), 0);
        assert_eq!(summary["ok"], true);
        assert_eq!(summary["effects"][0]["faithfulModels"], false);
        assert_eq!(summary["effects"][0]["errors"], 0);
        let r = read_json(out.join("cube/report.json"));
        assert_eq!(r["faithfulModels"], false);
        assert_eq!(r["replay"]["requiresGeometryFallback"], true);
        assert!(r["notes"].as_array().unwrap().iter().any(|n| n["kind"] == "approximated" && n["code"] == "geometry_fallback"));
        assert_eq!(r["models"]["artist:cube/tile"]["layers"][0]["triangles"], 12);
        if gpu {
            assert!(dominant_pixels(&out.join("cube/frames"), "tick_1.png", 1) > 200);
        }
        assert!(!out.join("pack/assets/minecraft").exists());
        let scene = out.join("cube/scene.cli.json");
        let draft = d.join("draft");
        let v = import(&scene, &draft, 0);
        assert!(v["warnings"].as_array().unwrap().iter().any(|w| w["code"] == "item_fx.builtin_approximation"));
        let reexport = d.join("rebuilt");
        build(&reexport, &[PathBuf::from(v["fx"].as_str().unwrap())]);
        let bytes = fs::read(reexport.join("resourcepack.zip")).unwrap();
        let zip = ZipReader::open(&bytes).unwrap();
        for (rel, data) in snapshot(&out.join("pack/assets")) {
            let name = format!("assets/{}", rel.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"));
            assert_eq!(zip.read_name(&name).unwrap().unwrap(), data, "{name}");
        }
        assert!(!snapshot(&draft).keys().any(|k| k.to_string_lossy().contains("assets/minecraft/")));
        assert_eq!(snapshot(&b), before);
    }

    #[test]
    fn local_animation_is_per_effect_lazy_and_never_copied_even_on_failure() {
        let d = dir("local");
        let b = d.join("bundle");
        let local = source(&d, "local", json!({"parent":"block/cube_all","textures":{"all":"minecraft:block/animated"}}));
        let own = source(&d, "own", json!({"parent":"item/generated","textures":{"layer0":"own.png"}}));
        build(&b, &[local, own]);
        let before = snapshot(&b);
        let files = resources();
        let zip = d.join("private-path.assets.zip");
        fs::write(&zip, write_zip(&files)).unwrap();
        let out = d.join("out");
        let gpu = std::env::var_os("STUDIO_SKIP_GPU_TESTS").is_none();
        let selected = command(preview(&b, &out, Some(&zip), false).args(["--effect", "own"]), 0);
        assert_eq!(selected["usesLocalResources"], false);
        assert_eq!(selected["pack"]["vanillaOverlay"], json!([]));
        let summary = command(&mut preview(&b, &out, Some(&zip), gpu), 0);
        assert!(!summary.to_string().contains(zip.to_str().unwrap()));
        assert_eq!(summary["usesLocalResources"], true);
        let own = read_json(out.join("own/report.json"));
        assert_eq!(own["usesLocalResources"], false);
        assert!(own["models"]["artist:own/tile"]["layers"][0]["triangles"].as_u64().unwrap() >= 12);
        let r = read_json(out.join("local/report.json"));
        assert_eq!(r["faithfulModels"], true);
        assert_eq!(r["models"]["artist:local/tile"]["layers"][0]["bounds"][1][1], 0.5);
        assert_eq!(r["clientJar"]["path"], Value::Null);
        assert_eq!(r["replay"]["requiresClientJar"], true);
        assert_eq!(r["replay"]["overlayIncluded"], false);
        assert_eq!(r["resourcePack"]["vanillaOverlay"].as_array().unwrap().len(), 4);
        assert!(r["resourcePack"]["vanillaOverlay"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["inMemory"] == true && v["redistributable"] == false));
        for (name, key) in [("scene.cli.json", "meta"), ("itemfx.timeline.json", "meta"), ("layers.json", "")] {
            let doc = read_json(out.join("local").join(name));
            let obj = if key.is_empty() { &doc } else { &doc[key] };
            assert_eq!(obj["replay"], r["replay"]);
        }
        if gpu {
            let frames = out.join("local/frames");
            assert!(dominant_pixels(&frames, "tick_1.png", 2) > 200);
            assert!(dominant_pixels(&frames, "tick_2.png", 0) > 200);
        }
        clean(&out, &zip, &files);
        let draft = d.join("draft");
        let failed = import(&out.join("local/scene.cli.json"), &draft, 1);
        assert_eq!(failed["written"], json!([]));
        assert!(!draft.exists());

        // 同一位置重新渲染，不可复用旧的 ZIP 补充层。
        let missing = command(&mut preview(&b, &out, None, false), 1);
        assert_eq!(missing["usesLocalResources"], false);
        let r = read_json(out.join("local/report.json"));
        assert!(r["diagnostics"]["assets"].as_array().unwrap().iter().any(|v| v["code"] == "missing_texture"));
        clean(&out, &zip, &files);
        let mut damaged = files.clone();
        damaged.insert(format!("{TEX}.mcmeta"), b"broken".to_vec());
        fs::write(&zip, write_zip(&damaged)).unwrap();
        command(&mut preview(&b, &out, Some(&zip), false), 1);
        let r = read_json(out.join("local/report.json"));
        assert!(r["diagnostics"]["assets"].as_array().unwrap().iter().any(|v| v["code"] == "invalid_mcmeta"));
        clean(&out, &zip, &damaged);
        fs::write(&zip, b"truncated").unwrap();
        let failed = preview(&b, &out, Some(&zip), false).output().unwrap();
        assert_eq!(failed.status.code(), Some(3));
        assert_eq!(read_json(out.join("report.json"))["ok"], false);
        assert!(!String::from_utf8_lossy(&failed.stderr).contains(zip.to_str().unwrap()));
        clean(&out, &zip, &files);
        assert_eq!(snapshot(&b), before);
    }

    #[test]
    fn legacy_pack_is_blocked_before_writing_even_for_an_orphan_or_metadata_only() {
        let d = dir("legacy");
        let b = d.join("bundle");
        build(&b, &[source(&d, "cube", json!({"parent":"block/cube_all","textures":{"all":"own.png"}}))]);
        let mut files = resources();
        files.insert("nested/cache.assets.zip".into(), write_zip(&resources()));
        for (i, rel) in [PARENT, TEX, &format!("{TEX}.mcmeta"), "nested/cache.assets.zip"].iter().enumerate() {
            let out = d.join(format!("old-{i}"));
            command(&mut preview(&b, &out, None, false), 0);
            let file = out.join("pack").join(rel);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, &files[*rel]).unwrap();
            // 用户修改过解压目录。复用 --out 不能递归删除它，也不能把旧资源当作本次交付内容。
            let original = snapshot(&out);
            let refused = command(&mut preview(&b, &out, None, false), 1);
            assert_eq!(refused["errors"][0]["code"], "existing_pack");
            assert_eq!(snapshot(&out), original);
            fs::remove_file(out.join(".studio-fx-preview")).unwrap();
            fs::remove_file(out.join("report.json")).unwrap();
            let before = snapshot(&out);
            let draft = d.join("existing");
            fs::create_dir_all(&draft).unwrap();
            fs::write(draft.join("keep.txt"), b"author file").unwrap();
            let original = snapshot(&draft);
            let r = import(&out.join("cube/scene.cli.json"), &draft, 1);
            assert_eq!(r["stage"], "layers");
            assert_eq!(r["written"], json!([]));
            assert!(r["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == "layer_resource_invalid" && e["message"].as_str().unwrap().contains(*rel)));
            assert_eq!(snapshot(&draft), original);
            assert_eq!(snapshot(&out), before);
        }
    }

    #[test]
    fn particle_and_item_definition_lookups_are_local_only() {
        let d = dir("sprites");
        let src = source(&d, "spark", json!({"parent":"item/generated","textures":{"layer0":"own.png"}}));
        let mut value = read_json(&src);
        value["particles"] =
            json!([{"pattern":"point","start":0,"end":4,"every":1,"particle":"minecraft:flame","count":2,"offset":[0,0.5,0],"speed":0.01}]);
        fs::write(&src, value.to_string()).unwrap();
        let b = d.join("bundle");
        build(&b, &[src]);
        let mut files = resources();
        files.insert("assets/minecraft/particles/flame.json".into(), br#"{"textures":["test_frame"]}"#.to_vec());
        files.insert("assets/minecraft/textures/particle/test_frame.png".into(), encode_rgba(2, 2, &[255, 90, 10, 255].repeat(4)));
        files.insert(
            "assets/minecraft/items/test_item.json".into(),
            br#"{"model":{"type":"minecraft:model","model":"minecraft:item/local"}}"#.to_vec(),
        );
        files.insert(
            "assets/minecraft/models/item/local.json".into(),
            br#"{"parent":"item/generated","textures":{"layer0":"minecraft:block/animated"}}"#.to_vec(),
        );
        let zip = d.join("resources.zip");
        fs::write(&zip, write_zip(&files)).unwrap();
        let out = d.join("out");
        command(&mut preview(&b, &out, Some(&zip), std::env::var_os("STUDIO_SKIP_GPU_TESTS").is_none()), 0);
        let r = read_json(out.join("spark/report.json"));
        assert_eq!(r["clientJar"]["spritesLoaded"], json!(["flame"]));
        assert_eq!(r["particles"]["sprites"], "client-jar");
        assert_eq!(r["replay"]["requiresClientJar"], true);
        assert_eq!(r["resourcePack"]["vanillaOverlay"].as_array().unwrap().len(), 2, "未用到的物品与材质不得预取");
        let layer = studio_delivery::fidelity::Overlay::new(&studio_delivery::fidelity::OverlayOptions {
            client_jar: Some(&zip),
            geometry_fallback: true,
        })
        .unwrap();
        let mut lib = studio_item_fx::AssetLibrary::open_with_fallback(out.join("pack"), layer.clone()).unwrap();
        let item = lib.item("minecraft:test_item");
        assert!(!item.missing && !lib.has_errors() && !item.layers[0].model.batches.is_empty());
        assert_eq!(layer.records().len(), 4);
        assert!(lib.pack().list_item_definitions("minecraft").is_empty());
        clean(&out, &zip, &files);
    }
}
