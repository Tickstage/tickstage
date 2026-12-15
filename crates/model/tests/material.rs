//! 材质动画语义回归：颜色/透明度乘数、UV 偏移单位与继承、序列帧只滚 U、life_time 零点、
//! 淡出不跳变、跨出生时刻重放一致，以及 sidecar 覆盖（模拟 Blockbench 重存丢失自定义通道）。

use serde_json::{json, Value};
use studio_model::prism_ward::*;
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

/// 不透明白色 PNG 贴图槽。`png_w × png_h` 是图片像素，`uv_w × uv_h` 是面 UV 所在空间（单帧）。
fn tex(name: &str, png_w: u32, png_h: u32, uv_w: u32, uv_h: u32, frame_time: u32) -> Value {
    let px = vec![255u8; (png_w * png_h * 4) as usize];
    let mut buf = Vec::new();
    {
        let mut e = png::Encoder::new(&mut buf, png_w, png_h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&px).unwrap();
    }
    json!({ "name": name, "uuid": format!("t-{name}"), "width": png_w, "height": png_h, "uv_width": uv_w, "uv_height": uv_h,
        "frame_time": frame_time, "source": format!("data:image/png;base64,{}", b64(&buf)) })
}

/// 只有 north 面的方块，面 UV `[0,0,4,4]`。
fn panel(uuid: &str, texture: usize) -> Value {
    json!({ "name": uuid, "type": "cube", "uuid": uuid, "from": [0, 0, 0], "to": [4, 4, 1], "origin": [0, 0, 0],
        "faces": { "north": { "uv": [0, 0, 4, 4], "texture": texture } } })
}

fn kf(channel: &str, time: f32, x: Value, y: Value, z: Value) -> Value {
    json!({ "channel": channel, "time": time, "interpolation": "linear", "data_points": [{ "x": x, "y": y, "z": z }] })
}

fn anim(name: &str, looping: &str, length: f32, bones: &[(&str, Vec<Value>)]) -> Value {
    let animators: serde_json::Map<String, Value> =
        bones.iter().map(|(b, k)| (format!("g-{b}"), json!({ "name": b, "type": "bone", "keyframes": k }))).collect();
    json!({ "uuid": format!("a-{name}"), "name": name, "loop": looping, "length": length, "animators": animators })
}

/// `parent`（元素 p，贴图 0）→ `child`（元素 c，贴图 1）；`side`（元素 s，贴图 2）挂在根下。
fn rig(textures: Vec<Value>, animations: Vec<Value>) -> Model {
    let v = json!({
        "meta": { "format_version": "4.10", "model_format": "free", "box_uv": false },
        "name": "rig", "resolution": { "width": 16, "height": 16 },
        "elements": [panel("p", 0), panel("c", 1), panel("s", 2)],
        "outliner": [
            { "name": "parent", "uuid": "g-parent", "origin": [0, 0, 0], "children": [
                "p",
                { "name": "child", "uuid": "g-child", "origin": [0, 0, 0], "children": ["c"] }
            ] },
            { "name": "side", "uuid": "g-side", "origin": [0, 0, 0], "children": ["s"] }
        ],
        "textures": textures,
        "animations": animations
    });
    Model::from_bbmodel_value(&v).expect("可读取")
}

fn three_plain() -> Vec<Value> {
    vec![tex("a", 16, 16, 16, 16, 1), tex("b", 16, 16, 16, 16, 1), tex("c", 16, 16, 16, 16, 1)]
}

fn batch(g: &FrameGeometry, texture: usize) -> &DrawBatch {
    g.batches.iter().find(|b| b.material.texture == Some(texture)).unwrap_or_else(|| panic!("缺少贴图 {texture} 的批次"))
}

fn min_uv(b: &DrawBatch) -> [f32; 2] {
    b.vertices.iter().fold([f32::MAX; 2], |m, v| [m[0].min(v.uv[0]), m[1].min(v.uv[1])])
}

fn max_uv(b: &DrawBatch) -> [f32; 2] {
    b.vertices.iter().fold([f32::MIN; 2], |m, v| [m[0].max(v.uv[0]), m[1].max(v.uv[1])])
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn neutral_channel_names_and_ember_aliases_are_equivalent() {
    let mk = |c: &str, o: &str, u: &str| {
        rig(
            three_plain(),
            vec![anim("fx", "loop", 1.0, &[(
                "parent",
                vec![kf(c, 0.0, json!(0.5), json!(1), json!(1)), kf(o, 0.0, json!(0.5), json!(0), json!(0)), kf(u, 0.0, json!(2), json!(0), json!(0))],
            )])],
        )
    };
    let neutral = mk("color", "opacity", "uv_offset");
    let legacy = mk("ember_color", "ember_opacity", "ember_uv");
    assert!(neutral.diagnostics.iter().all(|d| d.severity < Severity::Warning), "{:?}", neutral.diagnostics);
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    assert_eq!(neutral.frame(&pb, 3.0, Mat4::IDENTITY), legacy.frame(&pb, 3.0, Mat4::IDENTITY));
    assert_eq!(ChannelKind::from_name("uv_offset").unwrap().name(), "uv_offset");
    assert_eq!(ChannelKind::from_name("ember_uv").unwrap().name(), "uv_offset");
}

#[test]
fn parent_child_uv_offsets_are_not_inherited() {
    // 父用 16 宽贴图偏移 U=4；子用 32 宽贴图偏移 V=8。旧实现会把父的 4 加到子上。
    let m = rig(
        vec![tex("a", 16, 16, 16, 16, 1), tex("b", 32, 32, 32, 32, 1), tex("c", 16, 16, 16, 16, 1)],
        vec![anim("scroll", "loop", 1.0, &[
            ("parent", vec![kf("uv_offset", 0.0, json!(4), json!(0), json!(0))]),
            ("child", vec![kf("uv_offset", 0.0, json!(0), json!(8), json!(0))]),
        ])],
    );
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    let pose = m.sample(&pb, 0.0, Mat4::IDENTITY);
    let (p, c) = (m.bone_index("parent").unwrap(), m.bone_index("child").unwrap());
    assert_eq!(pose.bones[p].uv_offset, [4.0, 0.0]);
    assert_eq!(pose.bones[c].uv_offset, [0.0, 8.0], "子骨骼只含自身偏移");
    let g = pose.geometry(&m);
    assert_eq!(min_uv(batch(&g, 0)), [4.0 / 16.0, 0.0]);
    assert_eq!(min_uv(batch(&g, 1)), [0.0, 8.0 / 32.0], "子贴图 U 不应被父偏移带走");
    assert!(batch(&g, 0).uv_wrap && batch(&g, 1).uv_wrap);
    assert!(!batch(&g, 2).uv_wrap, "无偏移的骨骼不需要 Repeat");
}

#[test]
fn uv_offsets_add_without_weight_and_override_replaces() {
    let a = anim("a", "loop", 1.0, &[("parent", vec![kf("uv_offset", 0.0, json!(2), json!(0), json!(0))])]);
    let b = anim("b", "loop", 1.0, &[("parent", vec![kf("uv_offset", 0.0, json!(3), json!(1), json!(0))])]);
    let m = rig(three_plain(), vec![a, b]);
    let p = m.bone_index("parent").unwrap();
    let uv = |layers: Vec<Layer>| m.sample(&Playback { layers, ..Default::default() }, 0.0, Mat4::IDENTITY).bones[p].uv_offset;
    assert_eq!(uv(vec![Layer::new(0, 0.0), Layer::new(1, 0.0)]), [5.0, 1.0], "正权重轨道相加");
    assert_eq!(uv(vec![Layer::new(0, 0.0).weight(0.25), Layer::new(1, 0.0).weight(0.5)]), [5.0, 1.0], "偏移不乘权重");
    assert_eq!(uv(vec![Layer::new(0, 0.0), Layer::new(1, 0.0).weight(0.0)]), [2.0, 0.0], "零权重不贡献");
    assert_eq!(uv(vec![Layer::new(0, 0.0), Layer::new(1, 0.0).weight(-1.0)]), [2.0, 0.0], "负权重不贡献");
    assert_eq!(uv(vec![Layer::new(0, 0.0), Layer::new(1, 0.0).overriding(true)]), [3.0, 1.0], "override 替换");
    assert_eq!(uv(vec![Layer::new(0, 0.0), Layer::new(1, 0.0).overriding(true).weight(0.0)]), [2.0, 0.0], "零权重 override 不清空");
}

#[test]
fn uv_offset_unit_is_uv_space_not_png_pixels() {
    // a：PNG 16，UV 16；b：PNG 64，UV 16（高清贴图）；c：PNG 32，UV 32。三者都偏移 U=4。
    let m = rig(
        vec![tex("a", 16, 16, 16, 16, 1), tex("b", 64, 64, 16, 16, 1), tex("c", 32, 32, 32, 32, 1)],
        vec![anim("scroll", "loop", 1.0, &[
            ("parent", vec![kf("uv_offset", 0.0, json!(4), json!(0), json!(0))]),
            ("child", vec![kf("uv_offset", 0.0, json!(4), json!(0), json!(0))]),
            ("side", vec![kf("uv_offset", 0.0, json!(4), json!(0), json!(0))]),
        ])],
    );
    let g = m.frame(&Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() }, 0.0, Mat4::IDENTITY);
    assert_eq!(min_uv(batch(&g, 0))[0], 0.25);
    assert_eq!(min_uv(batch(&g, 1))[0], 0.25, "按 uv_width 归一，与 PNG 像素宽无关");
    assert_eq!(min_uv(batch(&g, 2))[0], 0.125, "uv_width 加倍，同一偏移归一后减半");
}

#[test]
fn color_multipliers_above_one_survive_until_output() {
    // 父 ×2、子 ×0.25：先大后小应得 0.5（旧实现先把 2 夹成 1，得 0.25）。
    let m = rig(
        three_plain(),
        vec![
            anim("chain", "loop", 1.0, &[
                ("parent", vec![kf("color", 0.0, json!(2), json!(2), json!(2)), kf("opacity", 0.0, json!(3), json!(0), json!(0))]),
                ("child", vec![kf("color", 0.0, json!(0.25), json!(0.5), json!(1)), kf("opacity", 0.0, json!(0.25), json!(0), json!(0))]),
            ]),
            anim("boost", "loop", 1.0, &[("side", vec![kf("color", 0.0, json!(4), json!(4), json!(4))])]),
            anim("cut", "loop", 1.0, &[("side", vec![kf("color", 0.0, json!(0.25), json!(0.5), json!(0.125))])]),
        ],
    );
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    let pose = m.sample(&pb, 0.0, Mat4::IDENTITY);
    let (p, c) = (m.bone_index("parent").unwrap(), m.bone_index("child").unwrap());
    assert_eq!(pose.bones[p].color, [2.0, 2.0, 2.0], "BonePose 保留未裁限的乘数");
    assert_eq!(pose.bones[c].color, [0.5, 1.0, 2.0]);
    assert_eq!(pose.bones[c].opacity, 0.75);
    let g = pose.geometry(&m);
    assert_eq!(batch(&g, 0).color, [1.0, 1.0, 1.0, 1.0], "父在输出时裁到 1");
    assert_eq!(batch(&g, 1).color, [0.5, 1.0, 1.0, 0.75]);
    assert_eq!(batch(&g, 1).material.blend, Blend::Translucent);

    // 同骨骼两层：×4 再 ×(0.25, 0.5, 0.125) → (1, 2→1, 0.5)。
    let side = m.bone_index("side").unwrap();
    let two = Playback { layers: vec![Layer::new(1, 0.0), Layer::new(2, 0.0)], ..Default::default() };
    assert_eq!(m.sample(&two, 0.0, Mat4::IDENTITY).bones[side].color, [1.0, 2.0, 0.5]);
    // 半权重：lerp(1, 4, 0.5) = 2.5；lerp(1, 0.25, 0.5) = 0.625 → 1.5625。
    let half = Playback { layers: vec![Layer::new(1, 0.0).weight(0.5), Layer::new(2, 0.0).weight(0.5)], ..Default::default() };
    assert!(close(m.sample(&half, 0.0, Mat4::IDENTITY).bones[side].color[0], 1.5625));

    // Playback 着色 ×2 与轨道 ×0.25 → 0.5，不能先把 2 夹成 1。
    let tinted = Playback { layers: vec![Layer::new(2, 0.0)], tints: vec![(side, [2.0, 2.0, 8.0, 1.0])], ..Default::default() };
    let gt = m.frame(&tinted, 0.0, Mat4::IDENTITY);
    assert_eq!(batch(&gt, 2).color, [0.5, 1.0, 1.0, 1.0]);
    // 负乘数按 0。
    let neg = Playback { tints: vec![(side, [-1.0, 1.0, 1.0, 1.0])], ..Default::default() };
    assert_eq!(m.sample(&neg, 0.0, Mat4::IDENTITY).bones[side].color[0], 0.0);
}

#[test]
fn additive_folds_before_clamping() {
    // 贴图 b 为加色；父 ×2 颜色、子 ×0.25 透明度 → rgb×a = 0.5，旧实现先裁 2→1 得 0.25。
    let mut add = tex("b", 16, 16, 16, 16, 1);
    add["render_mode"] = json!("additive");
    let m = rig(
        vec![tex("a", 16, 16, 16, 16, 1), add.clone(), add],
        vec![
            anim("chain", "loop", 1.0, &[
                ("parent", vec![kf("color", 0.0, json!(2), json!(2), json!(2))]),
                ("child", vec![kf("opacity", 0.0, json!(0.25), json!(0), json!(0))]),
            ]),
            anim("same", "loop", 1.0, &[("side", vec![kf("color", 0.0, json!(2), json!(4), json!(8)), kf("opacity", 0.0, json!(0.25), json!(0), json!(0))])]),
        ],
    );
    let g = m.frame(&Playback { layers: vec![Layer::new(0, 0.0), Layer::new(1, 0.0)], ..Default::default() }, 0.0, Mat4::IDENTITY);
    assert_eq!(batch(&g, 1).material.blend, Blend::Additive);
    assert_eq!(batch(&g, 1).color, [0.5, 0.5, 0.5, 1.0], "父子链");
    assert_eq!(batch(&g, 2).color, [0.5, 1.0, 1.0, 1.0], "同骨骼：2×0.25、4×0.25、8×0.25→裁到 1");
}

/// `child` 的元素使用 4 帧序列贴图（PNG 16×64，UV 16×16，每帧 2 tick）。
fn sequence_rig(child_keys: Vec<Value>, extra: Vec<Value>) -> Model {
    let mut anims = vec![anim("idle", "loop", 2.0, &[("child", child_keys)])];
    anims.extend(extra);
    rig(vec![tex("a", 16, 16, 16, 16, 1), tex("seq", 16, 64, 16, 16, 2), tex("c", 16, 16, 16, 16, 1)], anims)
}

#[test]
fn sequence_texture_scrolls_u_only_with_locatable_warning() {
    let m = sequence_rig(vec![kf("uv_offset", 0.0, json!("q.life_time * 20"), json!(6), json!(0))], vec![]);
    assert_eq!(m.textures[1].frames, 4);
    let w: Vec<&Diagnostic> = m.diagnostics.iter().filter(|d| d.code == "uv_v_ignored_on_sequence").collect();
    assert_eq!(w.len(), 1, "{:?}", m.diagnostics);
    assert_eq!(w[0].severity, Severity::Warning);
    assert!(w[0].path.starts_with("animations[0].animators.g-child.keyframes[0]") && w[0].path.ends_with(".data_points[0].y"), "{}", w[0]);
    assert!(w[0].message.contains("seq"), "{}", w[0]);

    let pb = Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() };
    for tick in [0.0, 1.5, 2.0, 5.25, 7.75] {
        let g = m.frame(&pb, tick, Mat4::IDENTITY);
        let b = batch(&g, 1);
        let frame = ((tick / 2.0).floor() as u32) % 4;
        assert_eq!(b.material.frame, frame);
        let (lo, hi) = (min_uv(b), max_uv(b));
        // 面 V 0..4（帧高 16）→ 帧带内 [frame, frame + 0.25] / 4，V 偏移 6 被忽略。
        assert!(close(lo[1], frame as f32 / 4.0) && close(hi[1], (frame as f32 + 0.25) / 4.0), "tick {tick}：V 必须停在当前帧带 {lo:?}..{hi:?}");
        // U：life_time×20 = tick 个 UV 单位。
        assert!(close(lo[0], tick as f32 / 16.0), "tick {tick} U {}", lo[0]);
    }

    // 只有 V 偏移的序列帧：偏移被丢弃，也不需要 Repeat。
    let v_only = sequence_rig(vec![kf("uv_offset", 0.0, json!(0), json!(6), json!(0))], vec![]);
    let g = v_only.frame(&pb, 3.0, Mat4::IDENTITY);
    assert!(!batch(&g, 1).uv_wrap);
    // 纯 U 偏移不报警。
    let u_only = sequence_rig(vec![kf("uv_offset", 0.0, json!(3), json!(0), json!(0))], vec![]);
    assert!(u_only.diagnostics.iter().all(|d| d.code != "uv_v_ignored_on_sequence"));
}

#[test]
fn life_time_counts_from_instance_birth_origin() {
    let m = sequence_rig(vec![kf("uv_offset", 0.0, json!("q.life_time * 16"), json!(0), json!(0))], vec![]);
    let c = m.bone_index("child").unwrap();
    // 出生 tick 10，层从 tick 0 开始：life_time 只看出生原点，与层起点无关。
    let pb = Playback { layers: vec![Layer::new(0, 0.0)], life_origin_tick: 10.0, ..Default::default() };
    let pose = m.sample(&pb, 17.5, Mat4::IDENTITY);
    assert_eq!(pose.life_ticks, 7.5);
    assert_eq!(pose.bones[c].uv_offset[0], 7.5 / 20.0 * 16.0);
    assert_eq!(pose.texture_frames[1].frame, 3, "序列帧也从出生原点起算：7.5 tick / 2 = 第 3 帧");
}

#[test]
fn fade_out_does_not_jump_sequence_frames_or_scroll() {
    // idle 循环 + 从 tick 30.25 开始 1 秒淡出（opacity 1→0, once）。
    let fade = anim("fade", "once", 1.0, &[("child", vec![kf("opacity", 0.0, json!(1), json!(0), json!(0)), kf("opacity", 1.0, json!(0), json!(0), json!(0))])]);
    let m = sequence_rig(vec![kf("uv_offset", 0.0, json!("q.life_time * 8"), json!(0), json!(0))], vec![fade]);
    let pb_at = |t: f64| {
        let mut layers = vec![Layer::new(0, 0.0)];
        if t >= 30.25 {
            layers.push(Layer::new(1, 30.25).mode(LoopMode::Hold));
        }
        Playback { layers, life_origin_tick: 0.0, ..Default::default() }
    };
    let mut prev: Option<(u32, f32, f32)> = None;
    let mut t = 28.0;
    while t <= 36.0 {
        let g = m.frame(&pb_at(t), t, Mat4::IDENTITY);
        let b = batch(&g, 1);
        let frame = ((t / 2.0).floor() as u32) % 4;
        assert_eq!(b.material.frame, frame, "tick {t}：帧号只取决于寿命，淡出层不重置");
        let (u, alpha) = (min_uv(b)[0], b.color[3]);
        assert!(close(u, (t / 20.0 * 8.0) as f32 / 16.0), "tick {t}：U 滚动与淡出无关");
        if let Some((_, pu, pa)) = prev {
            assert!((u - pu).abs() <= 0.25 / 20.0 * 8.0 / 16.0 + 1e-5, "tick {t}：U 跳变 {pu}→{u}");
            assert!((alpha - pa).abs() <= 0.25 / 20.0 + 1e-5, "tick {t}：透明度跳变 {pa}→{alpha}");
        }
        prev = Some((frame, u, alpha));
        t += 0.25;
    }
    assert!(close(prev.unwrap().2, 1.0 - (36.0 - 30.25) / 20.0));
}

#[test]
fn replay_across_birth_moments_is_identical() {
    let fade = anim("fade", "once", 1.0, &[("child", vec![kf("opacity", 0.0, json!(1), json!(0), json!(0)), kf("opacity", 1.0, json!(0), json!(0), json!(0))])]);
    let m = sequence_rig(
        vec![kf("uv_offset", 0.0, json!("q.life_time * 8"), json!(0), json!(0)), kf("color", 0.0, json!("1 + q.life_time"), json!(1), json!(1))],
        vec![fade],
    );
    let pb = |birth: f64| Playback {
        layers: vec![Layer::new(0, birth), Layer::new(1, birth + 12.5).mode(LoopMode::Hold)],
        life_origin_tick: birth,
        ..Default::default()
    };
    let offsets: Vec<f64> = (0..40).map(|i| i as f64 * 0.75).collect();
    let early: Vec<FrameGeometry> = offsets.iter().map(|&o| m.frame(&pb(0.0), o, Mat4::IDENTITY)).collect();
    // 同一实例在 tick 137.5 出生，按相同寿命偏移倒序重放。
    for (i, &o) in offsets.iter().enumerate().rev() {
        assert_eq!(m.frame(&pb(137.5), 137.5 + o, Mat4::IDENTITY), early[i], "寿命 {o} tick 时结果不同");
    }
}

// ---------------------------------------------------------------- sidecar

fn sample_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/models")
}

/// 模拟 Blockbench 重存：删掉所有自定义材质通道的关键帧。
fn strip_material_keyframes(v: &mut Value) -> usize {
    let mut removed = 0;
    for a in v["animations"].as_array_mut().unwrap() {
        for an in a["animators"].as_object_mut().unwrap().values_mut() {
            if let Some(k) = an["keyframes"].as_array_mut() {
                let before = k.len();
                k.retain(|kf| !kf["channel"].as_str().unwrap_or("").starts_with("ember_"));
                removed += before - k.len();
            }
        }
    }
    removed
}

#[test]
fn sidecar_restores_material_tracks_lost_on_resave() {
    let dir = sample_dir();
    let text = std::fs::read_to_string(dir.join("prism_ward.bbmodel")).unwrap();
    let original = Model::from_bbmodel_str(&text).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    assert!(strip_material_keyframes(&mut v) > 0);
    let mut resaved = Model::from_bbmodel_value(&v).unwrap();
    let script = WardScript::parse(&std::fs::read_to_string(dir.join("prism_ward.events.json")).unwrap()).unwrap();
    let anchor = |t: f64| script.owner_position(t);
    let ticks = [0.0, 3.0, 17.25, 40.0, 41.0, 72.5, 101.0, 110.0, 133.0, 191.0, 205.0, 219.5];
    let frames = |m: &Model| -> Vec<FrameGeometry> {
        let d = WardDirector::new(m, script.events.clone(), WardTiming::default()).unwrap();
        ticks.iter().map(|&t| d.frame(t, &anchor).geometry).collect()
    };
    let want = frames(&original);
    assert_ne!(frames(&resaved), want, "剥掉材质通道后画面应不同（否则测试无效）");

    let n = resaved.apply_material_tracks_file(dir.join("prism_ward.fx.json")).expect("sidecar 可读");
    assert!(n > 0);
    let warn: Vec<&Diagnostic> = resaved.diagnostics_at_least(Severity::Warning).collect();
    assert!(warn.is_empty(), "{warn:?}");
    assert_eq!(frames(&resaved), want, "sidecar 恢复后与原文件逐值相同");

    // 原文件本来就带 ember_*，再套 sidecar 是同值覆盖，结果不变。
    let mut both = Model::from_bbmodel_str(&text).unwrap();
    both.apply_material_tracks_file(dir.join("prism_ward.fx.json")).unwrap();
    assert_eq!(frames(&both), want);
}

#[test]
fn sidecar_overrides_per_channel_and_reports_problems() {
    let mut m = sequence_rig(vec![kf("uv_offset", 0.0, json!(2), json!(0), json!(0)), kf("color", 0.0, json!(0.5), json!(0.5), json!(0.5))], vec![]);
    let c = m.bone_index("child").unwrap();
    let side = r#"{
      "format": "studio-model/material-tracks", "version": 1,
      "animations": {
        "idle": {
          "child": [ {"channel": "uv_offset", "time": 0, "data_points": [{"x": 5, "y": 1}]} ],
          "side": [ {"channel": "opacity", "time": 0, "data_points": [{"x": 0.5}]},
                    {"channel": "rotation", "time": 0, "data_points": [{"x": 0, "y": 90, "z": 0}]} ],
          "ghost": []
        },
        "missing": {}
      }
    }"#;
    let n = m.apply_material_tracks_str(side).unwrap();
    assert_eq!(n, 2);
    let codes: Vec<(&str, &str)> = m.diagnostics.iter().map(|d| (d.code, d.path.as_str())).collect();
    assert!(codes.contains(&("uv_v_ignored_on_sequence", "sidecar.animations.idle.child.keyframes[0].data_points[0].y")), "{codes:?}");
    assert!(codes.contains(&("sidecar_channel_not_material", "sidecar.animations.idle.side.keyframes[1].channel")), "{codes:?}");
    assert!(codes.contains(&("sidecar_target_missing", "sidecar.animations.idle.ghost")), "{codes:?}");
    assert!(codes.contains(&("sidecar_target_missing", "sidecar.animations.missing")), "{codes:?}");

    let pose = m.sample(&Playback { layers: vec![Layer::new(0, 0.0)], ..Default::default() }, 0.0, Mat4::IDENTITY);
    assert_eq!(pose.bones[c].uv_offset, [5.0, 1.0], "uv_offset 被整条替换");
    assert_eq!(pose.bones[c].color, [0.5, 0.5, 0.5], "未出现在 sidecar 的通道保持原样");
    assert_eq!(pose.bones[m.bone_index("side").unwrap()].opacity, 0.5, "sidecar 可为原本没有轨道的骨骼新增材质通道");

    assert!(m.apply_material_tracks_str(r#"{"format": "something-else", "animations": {}}"#).is_err());
    assert!(m.apply_material_tracks_str("[]").is_err());
}
