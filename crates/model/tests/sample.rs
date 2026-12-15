//! 针对样例「棱光守护」的端到端测试：姿态、跟随、可见层、透明度、UV、帧序列、随机访问、清场。

use studio_model::math;
use studio_model::prism_ward::*;
use studio_model::*;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/models")
}

fn load() -> (Model, WardScript) {
    let m = Model::load_file(root().join("prism_ward.bbmodel")).expect("样例模型");
    let s = WardScript::parse(&std::fs::read_to_string(root().join("prism_ward.events.json")).unwrap()).unwrap();
    (m, s)
}

fn dist(a: Vec3, b: Vec3) -> f32 {
    math::length(math::sub(a, b))
}

#[test]
fn sample_loads_cleanly() {
    let (m, _) = load();
    let bad: Vec<String> = m.diagnostics_at_least(Severity::Warning).map(|d| d.to_string()).collect();
    assert!(bad.is_empty(), "样例不应有警告：{bad:#?}");
    assert_eq!(m.textures.len(), 3);
    assert_eq!(m.textures[0].blend, Blend::Translucent);
    assert!(!m.textures[0].fullbright);
    assert_eq!(m.textures[1].blend, Blend::Additive);
    assert_eq!(m.textures[2].blend, Blend::Cutout);
    assert!(m.textures[2].fullbright);
    assert_eq!((m.textures[2].frames, m.textures[2].frame_time), (4, 4));
    for k in 0..5 {
        assert!(m.locator_index(&format!("shard_{k}_tip")).is_some());
        assert!(!m.bones[m.bone_index(&format!("shard_{k}_frags")).unwrap()].visible, "碎片默认隐藏");
    }
    assert!(m.locator_index("core").is_some());
    let mesh = m.elements.iter().filter(|e| matches!(e.shape, Shape::Mesh(_))).count();
    let cube = m.elements.iter().filter(|e| matches!(e.shape, Shape::Cube(_))).count();
    assert!(mesh >= 30 && cube >= 15, "晶体为多面 mesh，不是方块占位：mesh={mesh} cube={cube}");
}

#[test]
fn deploy_poses_differ_over_time_and_follow_owner() {
    let (m, s) = load();
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let anchor = |t: f64| s.owner_position(t);
    let tip = |t: f64| d.frame(t, &anchor).geometry.locator("shard_2_tip").unwrap().position;
    let core = |t: f64| d.frame(t, &anchor).geometry.locator("core").unwrap().position;
    // 展开初期晶片聚在中心附近，展开后位于约 22/16 格半径的环上。
    let r_early = dist([tip(1.0)[0], 0.0, tip(1.0)[2]], [core(1.0)[0], 0.0, core(1.0)[2]]);
    let r_open = dist([tip(30.0)[0], 0.0, tip(30.0)[2]], [core(30.0)[0], 0.0, core(30.0)[2]]);
    assert!(r_early < 0.6, "展开初期半径 {r_early}");
    assert!((1.2..1.9).contains(&r_open), "展开后半径 {r_open}");
    // 待机：同一晶片不同时刻位置不同（旋转 + 漂浮）。
    assert!(dist(tip(30.0), tip(50.0)) > 0.2);
    // 跟随：持有者 40..120 tick 从 x=0 走到 x=4。移动中有滞后，停下后追上。
    let c80 = core(80.0);
    assert!(c80[0] < s.owner_position(80.0)[0] && c80[0] > s.owner_position(80.0)[0] - 0.4, "跟随滞后 {c80:?}");
    let c150 = core(150.0);
    assert!((c150[0] - 4.0).abs() < 1e-4 && (c150[2]).abs() < 1e-4, "停下后对齐 {c150:?}");
    // 挂点高度：核心在持有者脚下 22/16 格附近（含漂浮 ±1.2 像素）。
    assert!((c150[1] - 22.0 / 16.0).abs() < 0.1, "{c150:?}");
}

#[test]
fn locators_follow_bone_chain() {
    let (m, _) = load();
    let pb = Playback::default();
    let p0 = m.sample(&pb, 0.0, Mat4::IDENTITY);
    let p1 = m.sample(&pb, 0.0, Mat4::translation([10.0, 2.0, -3.0]));
    let a = p0.locator_by_name(&m, "shard_0_tip").unwrap().position;
    let b = p1.locator_by_name(&m, "shard_0_tip").unwrap().position;
    assert!(dist(math::add(a, [10.0, 2.0, -3.0]), b) < 1e-5);
    // 静止姿态下 shard_0 位于 +Z，尖端因 10° 外倾而比基座更靠外。
    assert!(a[2] > 22.0 / 16.0 && a[1] > 1.8, "{a:?}");
    // shard_1 绕 Y 转了 72°。
    let t1 = p0.locator_by_name(&m, "shard_1_tip").unwrap().position;
    let ang = t1[0].atan2(t1[2]).to_degrees();
    assert!((ang - 72.0).abs() < 3.0, "shard_1 角度 {ang}");
}

#[test]
fn visibility_layers_and_subtree_toggle() {
    let (m, s) = load();
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let anchor = |t: f64| s.owner_position(t);
    let tris = |t: f64| d.frame(t, &anchor).geometry.triangle_count();
    // 70 tick 碎裂：碎片子树显示，三角形增加；86 tick 起整片子树隐藏。
    assert!(tris(71.0) > tris(69.0));
    let f90 = d.frame(90.0, &anchor);
    let tip0 = f90.geometry.locator("shard_0_tip").unwrap();
    assert!(!tip0.visible, "隐藏子树里的挂点标记为不可见");
    assert!(f90.geometry.locator("shard_1_tip").unwrap().visible);
    assert!(tris(90.0) < tris(69.0));

    // 直接用 API：隐藏 shard_0 恰好减少它整棵子树的三角形。
    let base = Playback::default();
    let full = m.frame(&base, 0.0, Mat4::IDENTITY).triangle_count();
    let mut hidden = base.clone();
    hidden.visibility.push((m.bone_index("shard_0").unwrap(), false));
    let without = m.frame(&hidden, 0.0, Mat4::IDENTITY).triangle_count();
    let shard0 = m.bone_index("shard_0").unwrap();
    let expect: usize = m
        .elements
        .iter()
        .filter(|e| e.bone.is_some_and(|b| m.is_descendant(b, shard0) && m.bones[b].name != "shard_0_frags" && !m.bones[b].name.contains("_frag_")))
        .map(|e| match &e.shape {
            Shape::Mesh(ms) => ms.faces.iter().map(|f| f.vertices.len() - 2).sum::<usize>(),
            Shape::Cube(c) => c.faces.iter().flatten().count() * 2,
        })
        .sum();
    assert_eq!(full - without, expect, "隐藏 shard_0 应恰好移除其可见子树的三角形");
    // 子树里重新显示子骨骼不能越过被隐藏的祖先。
    let mut child_on = hidden.clone();
    child_on.visibility.push((m.bone_index("shard_0_body").unwrap(), true));
    assert_eq!(m.frame(&child_on, 0.0, Mat4::IDENTITY).triangle_count(), without);
    // 默认隐藏的碎片可以被显示。
    let mut frags = Playback::default();
    frags.visibility.push((m.bone_index("shard_0_frags").unwrap(), true));
    assert!(m.frame(&frags, 0.0, Mat4::IDENTITY).triangle_count() > full);
}

#[test]
fn opacity_color_inheritance_and_additive_folding() {
    let (m, s) = load();
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let anchor = |t: f64| s.owner_position(t);
    // tick 0：整体透明度 0 → 无几何，但挂点仍在。
    let f0 = d.frame(0.0, &anchor).geometry;
    assert_eq!(f0.triangle_count(), 0);
    assert!(!f0.locators.is_empty());
    // tick 3（0.15s）：ward ember_opacity 线性 0→1 用 0.3s，此时 0.5，继承到所有子骨骼。
    let f3 = d.frame(3.0, &anchor).geometry;
    let crystal: Vec<&DrawBatch> = f3.batches.iter().filter(|b| b.material.texture == Some(0)).collect();
    assert!(!crystal.is_empty());
    for b in &crystal {
        assert_eq!(b.material.blend, Blend::Translucent);
        assert!((b.color[3] - 0.5).abs() < 1e-3, "{:?}", b.color);
    }
    for b in f3.batches.iter().filter(|b| b.material.blend == Blend::Additive) {
        assert_eq!(b.color[3], 1.0, "加色批次 alpha 恒为 1");
        assert!(b.color[0] <= 0.5 + 1e-3, "透明度折算进亮度 {:?}", b.color);
    }
    // 绘制顺序：不透明/裁剪 → 半透明 → 加色。
    let orders: Vec<u8> = d.frame(40.0, &anchor).geometry.batches.iter().map(|b| b.material.blend.order()).collect();
    assert!(orders.windows(2).all(|w| w[0] <= w[1]), "{orders:?}");

    // 熄灭（tick 100 命中 shard_3）：颜色乘数沿 shard_3 子树继承。
    let f110 = d.frame(110.0, &anchor).geometry;
    let dimmed = f110.batches.iter().any(|b| b.material.texture == Some(0) && (b.color[0] - 0.36).abs() < 0.02 && (b.color[2] - 0.78).abs() < 0.02);
    assert!(dimmed, "应有一个批次带 dim 颜色 (0.36,0.42,0.78)");

    // Playback 级着色：ward 乘 0.5 alpha，所有非加色批次 alpha 减半。
    let mut pb = Playback::default();
    pb.tints.push((m.bone_index("ward").unwrap(), [1.0, 1.0, 1.0, 0.5]));
    let g = m.frame(&pb, 0.0, Mat4::IDENTITY);
    for b in &g.batches {
        if b.material.blend != Blend::Additive {
            assert!(b.color[3] <= 0.5 + 1e-6, "{:?}", b.color);
        }
    }
}

#[test]
fn uv_scroll_and_texture_frames() {
    let (m, s) = load();
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let anchor = |t: f64| s.owner_position(t);
    let core_uv = |t: f64| -> (bool, [f32; 2]) {
        let g = d.frame(t, &anchor).geometry;
        // 第一个加色且贴图为 flow 的批次里，第一个顶点来自 shard_0 内核。
        let b = g.batches.iter().find(|b| b.material.texture == Some(1) && !b.vertices.is_empty()).unwrap();
        (b.uv_wrap, b.vertices[0].uv)
    };
    let (w40, a) = core_uv(40.0);
    let (_, b) = core_uv(41.0);
    assert!(w40, "UV 滚动批次需要 Repeat 寻址");
    // 内核 ember_uv.y = q.life_time * -14 像素/秒；1 tick = 0.05s → -0.7 像素 → /16。
    assert!((b[1] - a[1] - (-0.7 / 16.0)).abs() < 1e-4, "{a:?} {b:?}");
    assert!((b[0] - a[0]).abs() < 1e-6);

    // 法印序列帧：frame_time = 4 tick，4 帧循环，UV 落在当前帧的竖向区间里。
    for t in [20.0, 24.0, 33.0, 47.0] {
        let g = d.frame(t, &anchor).geometry;
        let expect = ((t as u32) / 4) % 4;
        let sig: Vec<&DrawBatch> = g.batches.iter().filter(|b| b.material.texture == Some(2)).collect();
        assert!(!sig.is_empty());
        for b in sig {
            assert_eq!(b.material.frame, expect, "tick {t}");
            assert!(b.material.fullbright);
            for v in &b.vertices {
                let lo = expect as f32 / 4.0 - 1e-5;
                let hi = (expect + 1) as f32 / 4.0 + 1e-5;
                assert!(v.uv[1] >= lo && v.uv[1] <= hi, "tick {t} uv {:?}", v.uv);
            }
        }
    }
}

#[test]
fn random_access_is_repeatable() {
    let (m, s) = load();
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let anchor = |t: f64| s.owner_position(t);
    let ticks: Vec<f64> = vec![0.0, 3.5, 17.25, 40.0, 71.0, 72.5, 101.0, 133.0, 191.0, 205.0, 225.0];
    let forward: Vec<FrameGeometry> = ticks.iter().map(|&t| d.frame(t, &anchor).geometry).collect();
    let mut order: Vec<usize> = (0..ticks.len()).collect();
    order.reverse();
    order.swap(2, 7);
    for i in order {
        let again = d.frame(ticks[i], &anchor).geometry;
        assert_eq!(again, forward[i], "tick {} 随机访问结果不同", ticks[i]);
    }
    // 另一个导演实例同样一致。
    let d2 = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    assert_eq!(d2.frame(133.0, &anchor).geometry, forward[7]);
}

#[test]
fn state_is_separate_from_clip_length_and_cancel_clears() {
    let (m, s) = load();
    let anchor = |t: f64| s.owner_position(t);
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    // deploy 状态 14 tick，但 deploy 片段 20 tick 仍在 Active 中播放（ward 缩放未回到 1）。
    assert_eq!(d.state_at(13.0).phase, Phase::Deploying);
    assert_eq!(d.state_at(14.0).phase, Phase::Active);
    let pb = d.playback_at(16.0).unwrap();
    let pose = m.sample(&pb, 16.0, Mat4::IDENTITY);
    let ward = pose.bones[m.bone_index("ward").unwrap()].world;
    let sx = math::length([ward.cols[0][0], ward.cols[0][1], ward.cols[0][2]]) * 16.0;
    assert!((sx - 1.0).abs() > 0.005, "deploy 片段仍在作用，缩放 {sx}");

    // 消散：片段 28 tick，状态默认 30 tick（末帧保持），之后清场。
    assert_eq!(d.state_at(195.0).phase, Phase::Dissipating);
    let f219 = d.frame(219.0, &anchor);
    assert_eq!(f219.phase, Phase::Dissipating);
    assert_eq!(f219.geometry.triangle_count(), 0, "片段末帧透明度为 0");
    let f220 = d.frame(220.0, &anchor);
    assert_eq!(f220.phase, Phase::Cleared);
    assert!(f220.geometry.is_empty(), "清场后无几何、无挂点");
    assert!(d.frame(500.0, &anchor).geometry.is_empty());

    // 状态更短：截断片段。
    let short = WardDirector::new(&m, s.events.clone(), WardTiming { dissipate_ticks: 10, ..Default::default() }).unwrap();
    assert_eq!(short.state_at(199.0).phase, Phase::Dissipating);
    assert!(short.frame(199.0, &anchor).geometry.triangle_count() > 0);
    assert_eq!(short.state_at(200.0).phase, Phase::Cleared);

    // 立即取消。
    let ev = vec![TimedEvent { tick: 0, event: WardEvent::Deploy }, TimedEvent { tick: 50, event: WardEvent::Cancel { immediate: true } }];
    let imm = WardDirector::new(&m, ev, WardTiming::default()).unwrap();
    assert!(imm.frame(49.0, &anchor).geometry.triangle_count() > 0);
    assert!(imm.frame(50.0, &anchor).geometry.is_empty());
}

#[test]
fn losing_all_shards_auto_dissipates_and_redeploy_works() {
    let (m, s) = load();
    let anchor = |t: f64| s.owner_position(t);
    let mut ev = vec![TimedEvent { tick: 0, event: WardEvent::Hit { shard: None, style: HitStyle::Shatter } }, TimedEvent { tick: 5, event: WardEvent::Deploy }];
    for (i, t) in [30, 34, 38, 42, 46, 47].iter().enumerate() {
        ev.push(TimedEvent { tick: *t, event: WardEvent::Hit { shard: None, style: if i % 2 == 0 { HitStyle::Shatter } else { HitStyle::Dim } } });
    }
    ev.push(TimedEvent { tick: 120, event: WardEvent::Deploy });
    let d = WardDirector::new(&m, ev, WardTiming::default()).unwrap();
    let st = d.state_at(50.0);
    assert!(st.shards.iter().all(|s| !s.is_intact()));
    assert_eq!(st.ignored.len(), 2, "部署前受击与第 6 次受击被忽略：{:?}", st.ignored);
    // 最后一片在 46 失去，+8 tick 自动消散，+30 tick 清场。
    assert_eq!(d.state_at(53.0).phase, Phase::Active);
    assert_eq!(d.state_at(54.0).phase, Phase::Dissipating);
    assert_eq!(d.state_at(84.0).phase, Phase::Cleared);
    assert!(d.frame(100.0, &anchor).geometry.is_empty());
    // 清场后可再次展开，晶片全部复原。
    let st = d.state_at(140.0);
    assert_eq!(st.phase, Phase::Active);
    assert!(st.shards.iter().all(|s| s.is_intact()));
    assert!(d.frame(140.0, &anchor).geometry.triangle_count() > 400);
}

#[test]
fn effect_cues_report_locator_positions() {
    let (m, s) = load();
    let anchor = |t: f64| s.owner_position(t);
    let d = WardDirector::new(&m, s.events.clone(), WardTiming::default()).unwrap();
    let cues = d.effects_between(69.0, 70.0, &anchor);
    let shatter = cues.iter().find(|c| c.effect == "prism_shatter").expect("碎裂粒子提示");
    assert_eq!(shatter.locator, "shard_0_tip");
    let tip = d.frame(70.0, &anchor).geometry.locator("shard_0_tip").unwrap().position;
    assert!(dist(shatter.position.unwrap(), tip) < 1e-5);
    assert!(d.effects_between(0.0, 60.0, &anchor).iter().all(|c| c.effect != "prism_shatter"));
}

#[test]
fn sample_file_is_reproducible_from_generator_constants() {
    // 生成器确定性的弱检查：文件内 uuid 唯一，贴图均为内嵌 PNG。
    let text = std::fs::read_to_string(root().join("prism_ward.bbmodel")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut uuids = std::collections::HashSet::new();
    for e in v["elements"].as_array().unwrap() {
        assert!(uuids.insert(e["uuid"].as_str().unwrap().to_string()));
    }
    for t in v["textures"].as_array().unwrap() {
        assert!(t["source"].as_str().unwrap().starts_with("data:image/png;base64,"));
    }
}
