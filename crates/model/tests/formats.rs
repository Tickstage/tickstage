//! 格式兼容与诊断：旧/新分组结构、变换约定、box UV、mesh、插值、受限 Molang、异常输入。

use serde_json::{json, Value};
use studio_model::math;
use studio_model::*;

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= c.len() { T[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn png_url(w: u32, h: u32, rgba: &[u8]) -> String {
    let mut buf = Vec::new();
    {
        let mut e = png::Encoder::new(&mut buf, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(rgba).unwrap();
    }
    format!("data:image/png;base64,{}", b64(&buf))
}

fn texture(alpha: u8, mode: &str) -> Value {
    let px: Vec<u8> = (0..16 * 16).flat_map(|_| [200, 220, 255, alpha]).collect();
    json!({ "name": "t.png", "uuid": "tex-1", "id": "0", "width": 16, "height": 16, "uv_width": 16, "uv_height": 16, "render_mode": mode, "source": png_url(16, 16, &px) })
}

fn cube(uuid: &str, from: [f32; 3], to: [f32; 3], origin: [f32; 3], rotation: [f32; 3]) -> Value {
    let f = json!({ "uv": [0, 0, 4, 4], "texture": 0 });
    json!({ "name": uuid, "type": "cube", "uuid": uuid, "from": from, "to": to, "origin": origin, "rotation": rotation,
        "faces": { "north": f, "east": f, "south": f, "west": f, "up": f, "down": f } })
}

fn anim_rot_y(deg: f32) -> Value {
    json!({ "uuid": "a1", "name": "turn", "loop": "hold", "length": 1.0, "animators": {
        "g-arm": { "name": "arm", "type": "bone", "keyframes": [
            { "channel": "rotation", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 0, "y": 0, "z": 0 }] },
            { "channel": "rotation", "time": 1.0, "interpolation": "linear", "data_points": [{ "x": 0, "y": deg, "z": 0 }] }
        ] } } })
}

/// 旧结构（4.x）：分组属性内嵌在 outliner。
fn old_format() -> Value {
    json!({
        "meta": { "format_version": "4.5", "model_format": "free", "box_uv": false },
        "name": "old", "resolution": { "width": 16, "height": 16 },
        "elements": [
            cube("c-body", [-2.0, 0.0, -2.0], [2.0, 4.0, 2.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            cube("c-arm", [4.0, 8.0, -1.0], [12.0, 10.0, 1.0], [4.0, 9.0, 0.0], [0.0, 0.0, 0.0]),
            { "name": "hand", "type": "locator", "uuid": "l-hand", "position": [12.0, 9.0, 0.0], "rotation": [0, 0, 0] }
        ],
        "outliner": [
            { "name": "root", "uuid": "g-root", "origin": [0, 0, 0], "rotation": [0, 0, 0], "children": [
                "c-body",
                { "name": "arm", "uuid": "g-arm", "origin": [4, 9, 0], "rotation": [0, 0, 0], "children": ["c-arm", "l-hand"] }
            ] }
        ],
        "textures": [texture(255, "default")],
        "animations": [anim_rot_y(90.0)]
    })
}

/// 新结构（5.x）：顶层 groups 保存属性，outliner 只保存 uuid 树。
fn new_format() -> Value {
    let mut v = old_format();
    v["meta"]["format_version"] = json!("5.0");
    v["groups"] = json!([
        { "name": "root", "uuid": "g-root", "origin": [0, 0, 0], "rotation": [0, 0, 0], "visibility": true },
        { "name": "arm", "uuid": "g-arm", "origin": [4, 9, 0], "rotation": [0, 0, 0], "visibility": true }
    ]);
    v["outliner"] = json!([{ "uuid": "g-root", "isOpen": true, "children": ["c-body", { "uuid": "g-arm", "isOpen": false, "children": ["c-arm", "l-hand"] }] }]);
    v
}

fn load(v: &Value) -> Model {
    Model::from_bbmodel_value(v).expect("可读取")
}

fn codes(m: &Model) -> Vec<&'static str> {
    m.diagnostics.iter().map(|d| d.code).collect()
}

fn near(a: Vec3, b: Vec3) -> bool {
    math::length(math::sub(a, b)) < 1e-4
}

#[test]
fn old_and_new_group_structures_are_equivalent() {
    let (a, b) = (load(&old_format()), load(&new_format()));
    assert!(a.diagnostics_at_least(Severity::Warning).next().is_none(), "{:?}", a.diagnostics);
    assert!(b.diagnostics_at_least(Severity::Warning).next().is_none(), "{:?}", b.diagnostics);
    assert_eq!(a.bones.len(), 2);
    assert_eq!(b.bones.len(), 2);
    assert_eq!(a.bones[1].name, "arm");
    assert_eq!(b.bones[1].origin, [4.0, 9.0, 0.0]);
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    for t in [0.0, 7.0, 20.0, 33.5] {
        assert_eq!(a.frame(&pb, t, Mat4::IDENTITY), b.frame(&pb, t, Mat4::IDENTITY), "tick {t}");
    }
}

#[test]
fn pivot_and_animation_rotation_conventions() {
    let m = load(&old_format());
    let hand = |t: f64| {
        let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
        m.sample(&pb, t, Mat4::IDENTITY).locator_by_name(&m, "hand").unwrap().position
    };
    // 静止：手在 (12,9,0) 像素。
    assert!(near(hand(0.0), [12.0 / 16.0, 9.0 / 16.0, 0.0]));
    // 动画 Y 旋转 +90 按 Blockbench 约定取反为 -90（绕 arm 的 pivot (4,9,0)）：
    // 从 pivot 指向 +X 的 8 像素臂，绕 Y 转 -90° 后指向 +Z。
    assert!(near(hand(20.0), [4.0 / 16.0, 9.0 / 16.0, 8.0 / 16.0]), "{:?}", hand(20.0));
    // 中点线性插值 45°。
    let h = hand(10.0);
    let r = 8.0 / 16.0 * std::f32::consts::FRAC_1_SQRT_2;
    assert!(near(h, [4.0 / 16.0 + r, 9.0 / 16.0, r]), "{h:?}");

    // 静态元素旋转：90° Z 旋转绕 origin。
    let mut v = old_format();
    v["elements"][0] = cube("c-body", [0.0, 0.0, 0.0], [4.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.0, 0.0, 90.0]);
    let m = load(&v);
    let g = m.frame(&Playback::default(), 0.0, Mat4::IDENTITY);
    // (4,0,0) 绕 Z 转 90° 到 (0,4,0)：长条竖起来。
    let verts: Vec<Vec3> = g.batches.iter().flat_map(|b| b.vertices.iter().map(|v| v.position)).collect();
    assert!(verts.iter().any(|p| near(*p, [0.0, 0.25, 0.0])), "旋转后应竖起来");
    assert!(!verts.iter().any(|p| (p[0] - 0.25).abs() < 1e-4 && p[1].abs() < 1e-4), "原 +X 端点不应保留");
}

#[test]
fn position_x_is_negated_and_scale_is_about_pivot() {
    let mut v = old_format();
    v["animations"] = json!([{ "uuid": "a2", "name": "move", "loop": "hold", "length": 0.5, "animators": {
        "g-arm": { "name": "arm", "type": "bone", "keyframes": [
            { "channel": "position", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 2, "y": 3, "z": 4 }] },
            { "channel": "scale", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 2, "y": 2, "z": 2 }] }
        ] } } }]);
    let m = load(&v);
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    let p = m.sample(&pb, 1.0, Mat4::IDENTITY).locator_by_name(&m, "hand").unwrap().position;
    // pivot (4,9,0) + 位移 (-2,3,4) + 缩放 2×(8,0,0)
    assert!(near(p, [(4.0 - 2.0 + 16.0) / 16.0, 12.0 / 16.0, 4.0 / 16.0]), "{p:?}");
}

#[test]
fn face_uv_winding_and_normals() {
    let m = load(&old_format());
    let g = m.frame(&Playback::default(), 0.0, Mat4::IDENTITY);
    // 2 个 cube × 6 面 × 2 三角形
    assert_eq!(g.triangle_count(), 24);
    for b in &g.batches {
        for t in b.indices.chunks_exact(3) {
            let [a, c, d] = [t[0], t[1], t[2]].map(|i| b.vertices[i as usize]);
            let n = math::cross(math::sub(c.position, a.position), math::sub(d.position, a.position));
            assert!(math::dot(n, a.normal) > 0.0, "三角形逆时针与法线一致");
        }
        for v in &b.vertices {
            assert!(v.uv[0] >= 0.0 && v.uv[0] <= 0.25 + 1e-6 && v.uv[1] <= 0.25 + 1e-6, "uv [0,0,4,4] / 16");
        }
    }
    // 北面（-Z）：从外看左上角在 +X，uv 左上 (0,0)。
    let north = g.batches[0].vertices.iter().filter(|v| v.normal[2] < -0.9 && (v.position[2] + 2.0 / 16.0).abs() < 1e-5).collect::<Vec<_>>();
    assert_eq!(north.len(), 4);
    let tl = north.iter().find(|v| v.uv == [0.0, 0.0]).unwrap();
    let max_x = north.iter().map(|v| v.position[0]).fold(f32::MIN, f32::max);
    let max_y = north.iter().map(|v| v.position[1]).fold(f32::MIN, f32::max);
    assert_eq!((tl.position[0], tl.position[1]), (max_x, max_y));
}

#[test]
fn box_uv_mesh_and_old_java_rotation() {
    let v = json!({
        "meta": { "format_version": "4.0", "model_format": "bedrock", "box_uv": true },
        "resolution": { "width": 64, "height": 64 },
        "elements": [
            { "name": "box", "type": "cube", "uuid": "b", "from": [0, 0, 0], "to": [4, 8, 2], "uv_offset": [10, 20], "faces": { "north": { "texture": 0 }, "up": { "texture": 0 } } },
            { "name": "java", "uuid": "j", "box_uv": false, "from": [0, 0, 0], "to": [1, 1, 1], "rotation": { "angle": 22.5, "axis": "y", "origin": [0, 0, 0] },
              "faces": { "up": { "uv": [0, 0, 1, 1], "texture": 0 } } },
            { "name": "m", "type": "mesh", "uuid": "m", "origin": [0, 0, 0], "rotation": [0, 0, 0],
              "vertices": { "a": [0, 0, 0], "b": [4, 0, 0], "c": [0, 4, 0], "d": [4, 4, 0], "e": [2, 6, 0], "f": [9, 9, 9] },
              "faces": {
                "q": { "vertices": ["a", "b", "c", "d"], "uv": { "a": [0, 0], "b": [4, 0], "c": [0, 4], "d": [4, 4] }, "texture": 0 },
                "t": { "vertices": ["c", "d", "e"], "uv": { "c": [0, 0], "d": [1, 0], "e": [0, 1] }, "texture": 0 },
                "bad": { "vertices": ["a", "b", "c", "d", "e"], "texture": 0 }
              } }
        ],
        "textures": [texture(255, "default")]
    });
    let m = load(&v);
    let Shape::Cube(c) = &m.elements[0].shape else { panic!() };
    let north = c.faces[0].unwrap();
    assert_eq!(north.uv, [12.0, 22.0, 16.0, 30.0], "box UV north = (u+dz, v+dz)..(+dx,+dy)");
    assert!(c.faces[1].is_some(), "box UV 自动生成全部面");
    assert_eq!(m.elements[1].rotation, [0.0, 22.5, 0.0]);
    let Shape::Mesh(ms) = &m.elements[2].shape else { panic!() };
    assert_eq!(ms.faces.len(), 2);
    assert!(codes(&m).contains(&"mesh_face_unsupported"));
    // 四边形顶点顺序 a,b,c,d 是蝶形，排序后成环（相邻顶点不对角）。
    let q = ms.faces.iter().find(|f| f.vertices.len() == 4).unwrap();
    let p: Vec<Vec3> = q.vertices.iter().map(|&i| ms.vertices[i]).collect();
    for k in 0..4 {
        assert!(math::length(math::sub(p[k], p[(k + 1) % 4])) < 4.0 + 1e-4, "环上相邻边长应为 4：{p:?}");
    }
    let g = m.frame(&Playback::default(), 0.0, Mat4::IDENTITY);
    assert_eq!(g.triangle_count(), 6 * 2 + 2 + 2 + 1);
}

#[test]
fn interpolation_from_json_step_catmull_and_two_data_points() {
    let mut v = old_format();
    v["animations"] = json!([{ "uuid": "a3", "name": "mix", "loop": "loop", "length": 4.0, "animators": {
        "g-arm": { "name": "arm", "type": "bone", "keyframes": [
            { "channel": "position", "time": 0.0, "interpolation": "step", "data_points": [{ "x": 0, "y": 0, "z": 0 }] },
            { "channel": "position", "time": 1.0, "interpolation": "linear", "data_points": [{ "x": 0, "y": 16, "z": 0 }, { "x": 0, "y": 32, "z": 0 }] },
            { "channel": "position", "time": 2.0, "interpolation": "linear", "data_points": [{ "x": 0, "y": 0, "z": 0 }] },
            { "channel": "position", "time": 3.0, "interpolation": "catmullrom", "data_points": [{ "x": 0, "y": 16, "z": 0 }] },
            { "channel": "position", "time": 4.0, "interpolation": "catmullrom", "data_points": [{ "x": 0, "y": 0, "z": 0 }] }
        ] } } }]);
    let m = load(&v);
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    let y = |t: f64| m.sample(&pb, t, Mat4::IDENTITY).locator_by_name(&m, "hand").unwrap().position[1] * 16.0 - 9.0;
    assert!((y(19.0) - 0.0).abs() < 1e-4, "step 保持前值");
    assert!((y(20.0) - 16.0).abs() < 1e-4, "到达值");
    assert!((y(30.0) - 16.0).abs() < 1e-4, "离开值 32 → 0 的中点");
    // 任一端为 catmullrom 即用 Catmull-Rom：3s→4s 段 p0=0,p1=16,p2=0,p3=0（无后邻点取 p2），中点 = 9
    let mid = y(70.0);
    assert!((mid - 9.0).abs() < 1e-3, "catmull 中点 {mid}");
    // 循环：tick 80 回到片段起点
    assert!((y(80.0) - y(0.0)).abs() < 1e-4);
}

#[test]
fn segments_override_and_weight() {
    let m = load(&old_format());
    let hand = |pb: &Playback, t: f64| m.sample(pb, t, Mat4::IDENTITY).locator_by_name(&m, "hand").unwrap().position;
    // 分段播放 0.5..1.0 循环：t=0 相当于片段 0.5s（-45°）
    let seg = Playback { layers: vec![Layer::new(0, 0.0).segment(0.5, 1.0).mode(LoopMode::Loop)], ..Default::default() };
    let full = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    assert!(near(hand(&seg, 0.0), hand(&full, 10.0)));
    assert!(near(hand(&seg, 5.0), hand(&full, 15.0)));
    // Once：结束后不贡献
    let once = Playback { layers: vec![Layer::new(0, 0.0).mode(LoopMode::Once)], ..Default::default() };
    assert!(near(hand(&once, 40.0), [0.75, 9.0 / 16.0, 0.0]));
    // 叠加：两层 90° 叠成 180°；覆盖层只剩最上层 90°
    let add = Playback { layers: vec![Layer::new(0, 0.0), Layer::new(0, 0.0)], ..Default::default() };
    assert!(near(hand(&add, 20.0), [-4.0 / 16.0, 9.0 / 16.0, 0.0]));
    let ov = Playback { layers: vec![Layer::new(0, 0.0), Layer::new(0, 0.0).overriding(true)], ..Default::default() };
    assert!(near(hand(&ov, 20.0), hand(&full, 20.0)));
    // 权重 0.5 → 45°
    let half = Playback { layers: vec![Layer::new(0, 0.0).weight(0.5)], ..Default::default() };
    assert!(near(hand(&half, 20.0), hand(&full, 10.0)));
    // 停止 tick 之后层被移除
    let stop = Playback { layers: vec![Layer::new(0, 0.0).stop_at(15.0)], ..Default::default() };
    assert!(near(hand(&stop, 15.0), [0.75, 9.0 / 16.0, 0.0]));
}

#[test]
fn legacy_ember_channels_life_time_and_unresolved_reported() {
    let mut v = old_format();
    v["animations"] = json!([{ "uuid": "a4", "name": "fx", "loop": "loop", "length": 1.0, "animators": {
        "g-arm": { "name": "arm", "type": "bone", "keyframes": [
            { "channel": "ember_uv", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": "q.life_time*16", "y": "query.life_time * -0.5 * 8", "z": 0 }] },
            { "channel": "ember_color", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 1, "y": 0.5, "z": 0.25 }] },
            { "channel": "ember_opacity", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": "v.fade" }] }
        ] },
        "g-root": { "name": "root", "type": "bone", "keyframes": [
            { "channel": "ember_opacity", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 0.5 }] },
            { "channel": "ember_color", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 2, "y": 1, "z": -1 }] },
            { "channel": "glow", "time": 0.0, "interpolation": "linear", "data_points": [{ "x": 1 }] }
        ] } } }]);
    let m = load(&v);
    let c = codes(&m);
    assert!(c.contains(&"molang_unsupported"), "{c:?}");
    let neg = m.diagnostics.iter().find(|d| d.code == "value_out_of_range").expect("负乘数应报警");
    assert!(neg.path.ends_with("data_points[0].z"), "{neg}");
    assert_eq!(m.diagnostics.iter().filter(|d| d.code == "value_out_of_range").count(), 1, "大于 1 的乘数合法，不报警");
    assert!(c.contains(&"unknown_channel"), "{c:?}");
    let d = m.diagnostics.iter().find(|d| d.code == "molang_unsupported").unwrap();
    assert!(d.path.contains("keyframes[2]") && d.message.contains("v.fade"), "{d}");

    let pb = Playback { layers: vec![Layer::new(0, 0.0)], life_origin_tick: -10.0, ..Default::default() };
    let pose = m.sample(&pb, 0.0, Mat4::IDENTITY);
    let arm = pose.bones[1];
    // life_time = 0.5s → uv = (8, -2) 像素
    assert_eq!(arm.uv_offset, [8.0, -2.0]);
    // 颜色继承：root (2, 1, −1→下限 0) × arm (1, 0.5, 0.25)，不提前裁限；透明度：root 0.5 × arm 无法计算 → 1
    assert_eq!(arm.color, [2.0, 0.5, 0.0]);
    assert_eq!(arm.opacity, 0.5);
    assert_eq!(pose.bones[0].opacity, 0.5);
    let g = pose.geometry(&m);
    let arm_batch = g.batches.iter().find(|b| b.uv_wrap).expect("arm 有 UV 偏移");
    assert_eq!(arm_batch.color, [1.0, 0.5, 0.0, 0.5], "输出时才裁到 0..1");
    assert_eq!(arm_batch.material.blend, Blend::Translucent, "不透明材质在透明度 < 1 时转为半透明");
    assert!(arm_batch.vertices.iter().any(|v| (v.uv[0] - 0.5).abs() < 1e-6), "uv 0 + 8px/16");
}

#[test]
fn materials_from_render_mode_and_alpha() {
    let mk = |alpha: u8, mode: &str| {
        let mut v = old_format();
        v["textures"] = json!([texture(alpha, mode)]);
        load(&v)
    };
    assert_eq!(mk(255, "default").textures[0].blend, Blend::Opaque);
    let old_name = mk(255, "normal");
    assert!(old_name.diagnostics.is_empty(), "旧版 render_mode=normal 等同 default：{:?}", old_name.diagnostics);
    assert_eq!(mk(0, "default").textures[0].blend, Blend::Cutout);
    assert_eq!(mk(128, "default").textures[0].blend, Blend::Translucent);
    let e = mk(255, "emissive");
    assert!(e.textures[0].fullbright && e.textures[0].blend == Blend::Opaque);
    let a = mk(255, "additive");
    assert_eq!(a.textures[0].blend, Blend::Additive);
    let mut pb = Playback::default();
    pb.tints.push((0, [0.8, 0.8, 0.8, 0.25]));
    let g = a.frame(&pb, 0.0, Mat4::IDENTITY);
    assert!(g.batches.iter().all(|b| b.color == [0.2, 0.2, 0.2, 1.0]), "{:?}", g.batches[0].color);
    // 贴图 UUID 引用
    let mut v = old_format();
    v["elements"][0]["faces"]["north"]["texture"] = json!("tex-1");
    v["elements"][0]["faces"]["south"]["texture"] = Value::Null;
    let m = load(&v);
    let Shape::Cube(c) = &m.elements[0].shape else { panic!() };
    assert_eq!(c.faces[0].unwrap().texture, Some(0));
    assert!(c.faces[2].is_none(), "texture: null 的面不绘制");
}

#[test]
fn visibility_flags_from_file() {
    let mut v = new_format();
    v["groups"][1]["visibility"] = json!(false);
    let m = load(&v);
    let g = m.frame(&Playback::default(), 0.0, Mat4::IDENTITY);
    assert_eq!(g.triangle_count(), 12, "arm 子树隐藏");
    assert!(!g.locator("hand").unwrap().visible);
    let mut v = old_format();
    v["elements"][0]["visibility"] = json!(false);
    assert_eq!(load(&v).frame(&Playback::default(), 0.0, Mat4::IDENTITY).triangle_count(), 12);
}

#[test]
fn diagnostics_for_broken_input() {
    assert!(Model::from_bbmodel_str("{not json").is_err());
    assert!(Model::from_bbmodel_str("[1,2]").is_err());
    let v = json!({
        "meta": { "format_version": "9.1" },
        "elements": [
            { "name": "tm", "type": "texture_mesh", "uuid": "x1" },
            "oops",
            { "name": "loc", "type": "locator", "uuid": "l1", "position": [0, 0, 0], "ignore_inherited_scale": true },
            { "name": "c", "type": "cube", "uuid": "c1", "from": [0, 0, 0], "to": [2, "a", 2], "stretch": [2, 1, 1], "faces": { "up": { "uv": [0, 0, 1, 1], "texture": 7 } } }
        ],
        "outliner": [ "c1", "ghost", { "name": "g", "uuid": "g1", "children": ["c1"] } ],
        "textures": [
            { "name": "ext", "uuid": "t1", "path": "/somewhere/a.png" },
            { "name": "broken", "uuid": "t2", "source": "data:image/png;base64,AAAA" },
            { "name": "jpeg", "uuid": "t3", "source": "data:image/jpeg;base64,AAAA" }
        ],
        "animations": [
            { "name": "a", "loop": "pingpong", "animators": {
                "nobody": { "name": "missing", "type": "bone", "keyframes": [{ "channel": "rotation", "time": 0, "data_points": [{ "x": "q.anim_time > 1 ? 1 : 0" }] }] },
                "c1": { "name": "c", "type": "null_object", "keyframes": [{ "channel": "position", "time": 0, "data_points": [{ "x": 1 }] }] }
            }, "anim_time_update": "q.anim_time + 1", "start_delay": "math.random(0,1)" }
        ]
    });
    let m = Model::from_bbmodel_value(&v).unwrap();
    let c = codes(&m);
    for want in [
        "newer_format",
        "unsupported_element_type",
        "bad_element",
        "bad_number",
        "missing_texture",
        "dangling_reference",
        "duplicate_placement",
        "texture_not_embedded",
        "texture_decode_failed",
        "bad_loop_mode",
        "animator_target_missing",
        "unsupported_animator",
        "unsupported_field",
        "molang_unsupported",
        "derived_length",
        "unsupported_field",
    ] {
        assert!(c.contains(&want), "缺少诊断 {want}：{c:?}");
    }
    for d in &m.diagnostics {
        assert!(!d.path.is_empty() && !d.message.is_empty(), "{d}");
    }
    assert!(m.diagnostics.iter().any(|d| d.path.ends_with(".stretch")));
    assert!(m.diagnostics.iter().any(|d| d.path.ends_with(".ignore_inherited_scale")));
    assert_eq!(std::mem::size_of::<Vertex>(), 48);
    // 降级后仍能出几何：cube 仍在（无贴图）。
    let g = m.frame(&Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() }, 5.0, Mat4::IDENTITY);
    assert_eq!(g.triangle_count(), 2);
    assert_eq!(g.batches[0].material.texture, None);
}

#[test]
fn fractional_ticks_interpolate_smoothly() {
    let m = load(&old_format());
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    let x = |t: f64| m.sample(&pb, t, Mat4::IDENTITY).locator_by_name(&m, "hand").unwrap().position[2];
    let (a, b, c) = (x(10.0), x(10.5), x(11.0));
    assert!(a < b && b < c, "{a} {b} {c}");
}
