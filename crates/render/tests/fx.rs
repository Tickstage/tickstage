//! 扩展绘制 API 的真实 GPU 测试：逐顶点渐变、混合语义、深度交互与偏置、剔除、顺序、
//! 叠层（含归零）、动态网格复用与清理、旧路径逐字节相容、性能与缓冲不增长。
//! 没有 GPU 适配器的环境会打印 SKIP 并跳过。

use std::time::Instant;
use studio_render::*;

fn renderer_msaa(w: u32, h: u32, msaa: u32) -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: w,
        height: h,
        msaa_samples: msaa,
        ..Default::default()
    }) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter) => {
            eprintln!("SKIP: 没有 GPU 适配器");
            None
        }
        Err(e) => panic!("创建渲染器失败: {e}"),
    }
}

fn renderer(w: u32, h: u32) -> Option<Renderer> {
    renderer_msaa(w, h, 1)
}

fn black_env() -> Environment {
    Environment {
        sky_zenith: [0.0; 3],
        sky_horizon: [0.0; 3],
        sky_ground: [0.0; 3],
        fog: None,
        ..Default::default()
    }
}

/// 位于原点、看向 -Z 的相机；z=0 平面上可见范围为 [-2,2]²。
fn front_frame() -> Frame {
    Frame {
        camera: Camera::look_at([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], 90.0),
        environment: black_env(),
        ..Default::default()
    }
}

/// z 平面上的矩形，正面朝 +Z（逆时针），四角颜色依次为 左下、右下、右上、左上。
fn quad(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, colors: [[f32; 4]; 4]) -> ExtMeshData {
    ExtMeshData {
        positions: vec![[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: colors.to_vec(),
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

fn solid_quad(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, c: [f32; 4]) -> ExtMeshData {
    quad(x0, y0, x1, y1, z, [c; 4])
}

fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y).unwrap()
}

fn center(img: &Image) -> [u8; 4] {
    px(img, img.width / 2, img.height / 2)
}

fn close(a: [u8; 4], b: [f32; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - (b[i] * 255.0).round() as i32).abs() <= tol)
}

/// 全屏、全亮的旧帧背景方块（emissive=1 → 颜色精确）。
fn backdrop(color: [f32; 3], z: f32) -> Cube {
    Cube::new([-10.0, -10.0, z - 0.5], [10.0, 10.0, z])
        .with_color([color[0], color[1], color[2], 1.0])
        .with_emissive(1.0)
}

#[test]
fn empty_ext_is_byte_identical_to_legacy_render() {
    let Some(mut r) = renderer(96, 64) else {
        return;
    };
    let mut f = Frame::new(Camera::orbit([0.5, 0.5, 0.5], 5.0, 30.0, 20.0, 60.0));
    f.cubes
        .push(Cube::block([0, 0, 0]).with_color([0.4, 0.8, 0.3, 1.0]));
    f.cubes.push(
        Cube::block([1, 0, 0])
            .with_color([0.2, 0.3, 0.9, 0.5])
            .with_blend(BlendMode::Alpha),
    );
    f.cubes.push(
        Cube::block([0, 1, 0])
            .with_color([1.0, 0.5, 0.1, 0.6])
            .with_blend(BlendMode::Additive),
    );
    f.particles
        .push(Particle::new([0.5, 1.6, 0.5], 0.3, [1.0, 0.6, 0.1, 0.8]));
    let legacy = r.render(&f).unwrap();
    let legacy_stats = r.stats();

    let ext = ExtFrame::default();
    assert_eq!(r.render_ext(&f, &ext).unwrap(), legacy);
    assert_eq!(r.stats(), legacy_stats);
    assert_eq!(r.ext_stats(), ExtStats::default());

    // 空网格的绘制与 alpha=0 的叠层都不产生任何像素变化。
    let empty = r.create_ext_mesh(&ExtMeshData::new()).unwrap();
    let mut ext = ExtFrame::new();
    ext.draws
        .push(ExtDraw::new(empty, Mat4::IDENTITY, ExtMaterial::alpha()));
    ext.overlay.flash = [1.0, 1.0, 1.0, 0.0];
    ext.overlay.vignette.color = [1.0, 0.0, 0.0];
    assert_eq!(r.render_ext(&f, &ext).unwrap(), legacy);
    let st = r.ext_stats();
    assert_eq!((st.draws, st.draw_calls, st.overlay), (1, 0, false));
    // 旧入口不受之前扩展调用影响。
    assert_eq!(r.render(&f).unwrap(), legacy);
}

#[test]
fn vertex_colors_form_continuous_gradient() {
    let Some(mut r) = renderer(256, 128) else {
        return;
    };
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
    // 只有 4 个顶点（横跨整个画面宽度）：中间所有颜色都来自 GPU 逐像素插值。
    let m = r
        .create_ext_mesh(&quad(-4.0, -1.0, 4.0, 1.0, 0.0, [red, blue, blue, red]))
        .unwrap();
    let mut ext = ExtFrame::new();
    ext.draws
        .push(ExtDraw::new(m, Mat4::IDENTITY, ExtMaterial::alpha()));
    let img = r.render_ext(&front_frame(), &ext).unwrap();
    let row: Vec<[u8; 4]> = (0..256).map(|x| px(&img, x, 64)).collect();
    let mut distinct = std::collections::BTreeSet::new();
    for w in row.windows(2) {
        assert!(w[1][0] <= w[0][0], "红色应单调递减: {:?}", w);
        assert!(w[1][2] >= w[0][2], "蓝色应单调递增: {:?}", w);
        // 相邻像素差不超过 2：没有分段色带。
        assert!((w[1][0] as i32 - w[0][0] as i32).abs() <= 2, "{w:?}");
    }
    for p in &row {
        distinct.insert(p[0]);
        assert!(
            (p[0] as i32 + p[2] as i32 - 255).abs() <= 1,
            "r+b 应为 255: {p:?}"
        );
        assert_eq!(p[1], 0);
    }
    assert!(distinct.len() >= 200, "渐变级数过少: {}", distinct.len());
    let mid = px(&img, 128, 64);
    assert!((mid[0] as i32 - 127).abs() <= 2, "中点约为一半: {mid:?}");
}

#[test]
fn blend_semantics_are_exact() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let bg = [0.2, 0.2, 0.2];
    let mut f = front_frame();
    f.cubes.push(backdrop(bg, -1.0));
    let c = [1.0, 0.6, 0.0, 0.25];
    let mesh = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, c))
        .unwrap();
    let run = |r: &mut Renderer, mat: ExtMaterial, tint: [f32; 4]| {
        let mut ext = ExtFrame::new();
        ext.draws
            .push(ExtDraw::new(mesh, Mat4::IDENTITY, mat).with_color(tint));
        center(&r.render_ext(&f, &ext).unwrap())
    };
    // Alpha：src·a + dst·(1−a)
    let a = 0.25;
    let p = run(&mut r, ExtMaterial::alpha(), [1.0; 4]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| c[i as usize] * a + bg[i as usize] * (1.0 - a));
    assert!(close(p, want, 1), "alpha {p:?} vs {want:?}");
    // Additive：dst + src·a
    let p = run(&mut r, ExtMaterial::additive(), [1.0; 4]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| bg[i as usize] + c[i as usize] * a);
    assert!(close(p, want, 1), "additive {p:?} vs {want:?}");
    // 实例色与顶点色相乘：alpha 被实例色 ×2 → 0.5。
    let p = run(&mut r, ExtMaterial::alpha(), [1.0, 1.0, 1.0, 2.0]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| c[i as usize] * 0.5 + bg[i as usize] * 0.5);
    assert!(close(p, want, 1), "tint {p:?} vs {want:?}");
    // Opaque cutout：alpha 0.25 ≥ 0.1 → 不透明写出；实例 alpha ×0.2 → 0.05 被丢弃。
    let unlit = ExtMaterial::opaque().with_shading(Shading::Unlit);
    let p = run(&mut r, unlit, [1.0; 4]);
    assert!(close(p, [1.0, 0.6, 0.0], 1), "opaque {p:?}");
    let p = run(&mut r, unlit, [1.0, 1.0, 1.0, 0.2]);
    assert!(close(p, bg, 1), "cutout {p:?}");
    assert_eq!(p[3], 255);
}

#[test]
fn lit_ext_mesh_matches_legacy_mesh_shading() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let mut f = Frame {
        camera: Camera::look_at([1.0, 2.0, 3.0], [0.0, 0.0, 0.0], 60.0),
        environment: black_env(),
        ..Default::default()
    };
    let tri = MeshData {
        positions: vec![[-1.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 0.5, -1.0]],
        uvs: vec![],
        indices: vec![0, 1, 2],
    };
    let legacy_mesh = r.create_mesh(&tri).unwrap();
    f.meshes.push(MeshInstance {
        color: [0.9, 0.7, 0.5, 1.0],
        ..MeshInstance::new(legacy_mesh, Mat4::IDENTITY)
    });
    let legacy = center(&r.render(&f).unwrap());
    f.meshes.clear();
    let ext_mesh = r.create_ext_mesh(&ExtMeshData::from_mesh(&tri)).unwrap();
    let mut ext = ExtFrame::new();
    ext.draws.push(
        ExtDraw::new(ext_mesh, Mat4::IDENTITY, ExtMaterial::opaque())
            .with_color([0.9, 0.7, 0.5, 1.0]),
    );
    let got = center(&r.render_ext(&f, &ext).unwrap());
    assert!(legacy[0] > 30, "应击中三角形: {legacy:?}");
    assert_eq!(got, legacy);
}

#[test]
fn ext_and_legacy_share_depth_buffer() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let green = [0.0, 1.0, 0.0, 1.0];
    let red = [1.0, 0.0, 0.0, 1.0];
    let far_quad = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, -3.0, red))
        .unwrap();
    let near_quad = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.5, red))
        .unwrap();

    // 旧帧不透明方块遮挡后方的扩展绘制（alpha 与 opaque 都一样）。
    let mut f = front_frame();
    f.cubes.push(backdrop([0.0, 1.0, 0.0], 0.0));
    for mat in [
        ExtMaterial::alpha(),
        ExtMaterial::additive(),
        ExtMaterial::opaque(),
    ] {
        let mut ext = ExtFrame::new();
        ext.draws.push(ExtDraw::new(far_quad, Mat4::IDENTITY, mat));
        let p = center(&r.render_ext(&f, &ext).unwrap());
        assert!(close(p, [0.0, 1.0, 0.0], 1), "{:?}: {p:?}", mat.blend);
    }
    // 扩展不透明绘制写深度：遮挡后方的旧帧半透明粒子。
    let mut f = front_frame();
    f.particles
        .push(Particle::new([0.0, 0.0, -1.0], 2.0, green));
    let mut ext = ExtFrame::new();
    ext.draws.push(ExtDraw::new(
        near_quad,
        Mat4::IDENTITY,
        ExtMaterial::opaque().with_shading(Shading::Unlit),
    ));
    let p = center(&r.render_ext(&f, &ext).unwrap());
    assert!(close(p, [1.0, 0.0, 0.0], 1), "粒子应被挡住: {p:?}");
    // 关闭深度测试时，扩展绘制无视旧帧遮挡。
    let mut f = front_frame();
    f.cubes.push(backdrop([0.0, 1.0, 0.0], 0.0));
    let mut ext = ExtFrame::new();
    ext.draws.push(ExtDraw::new(
        far_quad,
        Mat4::IDENTITY,
        ExtMaterial::alpha().with_depth(false, false),
    ));
    let p = center(&r.render_ext(&f, &ext).unwrap());
    assert!(close(p, [1.0, 0.0, 0.0], 1), "depth_test=false: {p:?}");
}

#[test]
fn depth_bias_pulls_decal_in_front_but_not_through_walls() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    // 斜视地面：方块顶面 y=0，贴花比顶面低 0.004 格。
    let mut f = Frame {
        camera: Camera::look_at([0.0, 3.0, 3.0], [0.0, 0.0, 0.0], 60.0),
        environment: black_env(),
        ..Default::default()
    };
    f.cubes.push(
        Cube::new([-8.0, -1.0, -8.0], [8.0, 0.0, 8.0])
            .with_color([0.0, 0.0, 1.0, 1.0])
            .with_emissive(1.0),
    );
    let mut decal = ExtMeshData::new();
    // 细分网格：三角化与方块顶面不同。
    let n = 16;
    for j in 0..=n {
        for i in 0..=n {
            let x = -2.0 + 4.0 * i as f32 / n as f32;
            let z = -2.0 + 4.0 * j as f32 / n as f32;
            decal.push_vertex([x, -0.004, z], [0.0; 2], [1.0, 0.0, 0.0, 1.0]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            decal.push_triangle(a, a + n + 1, a + 1);
            decal.push_triangle(a + 1, a + n + 1, a + n + 2);
        }
    }
    let mesh = r.create_ext_mesh(&decal).unwrap();
    let red_coverage = |r: &mut Renderer, f: &Frame, mat: ExtMaterial| {
        let mut ext = ExtFrame::new();
        ext.draws.push(ExtDraw::new(mesh, Mat4::IDENTITY, mat));
        let img = r.render_ext(f, &ext).unwrap();
        img.data
            .chunks_exact(4)
            .filter(|p| p[0] > 200 && p[2] < 50)
            .count()
    };
    let plain = red_coverage(&mut r, &f, ExtMaterial::alpha());
    let biased = red_coverage(
        &mut r,
        &f,
        ExtMaterial::alpha().with_depth_bias(-20000, -2.0),
    );
    eprintln!("贴花像素：无偏置 {plain}，有偏置 {biased}");
    assert_eq!(plain, 0, "无偏置时略低于地面的贴花应被挡住");
    assert!(biased > 500, "偏置应把贴花拉到地面之上: {biased}");

    // 前方竖墙：偏置不应穿墙。
    f.cubes.push(
        Cube::new([-8.0, -1.0, 2.5], [8.0, 8.0, 2.6])
            .with_color([0.0, 1.0, 0.0, 1.0])
            .with_emissive(1.0),
    );
    let walled = red_coverage(
        &mut r,
        &f,
        ExtMaterial::alpha().with_depth_bias(-20000, -2.0),
    );
    assert_eq!(walled, 0, "墙后的贴花不应透出");
}

#[test]
fn cull_modes_follow_ccw_front_faces() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let mesh = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, [1.0, 1.0, 1.0, 1.0]))
        .unwrap();
    let front = front_frame();
    let back = Frame {
        camera: Camera::look_at([0.0, 0.0, -2.0], [0.0, 0.0, 0.0], 90.0),
        environment: black_env(),
        ..Default::default()
    };
    let visible = |r: &mut Renderer, f: &Frame, cull: CullMode| {
        let mut ext = ExtFrame::new();
        ext.draws.push(ExtDraw::new(
            mesh,
            Mat4::IDENTITY,
            ExtMaterial::alpha().with_cull(cull),
        ));
        center(&r.render_ext(f, &ext).unwrap())[0] > 200
    };
    assert!(visible(&mut r, &front, CullMode::None));
    assert!(visible(&mut r, &back, CullMode::None));
    assert!(visible(&mut r, &front, CullMode::Back));
    assert!(!visible(&mut r, &back, CullMode::Back));
    assert!(!visible(&mut r, &front, CullMode::Front));
    assert!(visible(&mut r, &back, CullMode::Front));
    // 负缩放翻转绕序：按“里朝外”处理，不自动纠正（与原版物品渲染一致）。
    let mut ext = ExtFrame::new();
    ext.draws.push(ExtDraw::new(
        mesh,
        Mat4::scale([-1.0, 1.0, 1.0]),
        ExtMaterial::alpha().with_cull(CullMode::Back),
    ));
    assert!(center(&r.render_ext(&front, &ext).unwrap())[0] < 50);
}

#[test]
fn draw_order_phase_and_depth_sort() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let red = [1.0, 0.0, 0.0, 1.0];
    let green = [0.0, 1.0, 0.0, 1.0];
    let a = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, red))
        .unwrap();
    let b = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, green))
        .unwrap();
    let f = front_frame();
    let top = |r: &mut Renderer, draws: Vec<ExtDraw>| {
        let ext = ExtFrame {
            draws,
            ..Default::default()
        };
        let p = center(&r.render_ext(&f, &ext).unwrap());
        if p[0] > 200 {
            'r'
        } else if p[1] > 200 {
            'g'
        } else {
            '?'
        }
    };
    let m = ExtMaterial::alpha();
    let da = ExtDraw::new(a, Mat4::IDENTITY, m);
    let db = ExtDraw::new(b, Mat4::IDENTITY, m);
    // 同 order：后提交者在上。
    assert_eq!(top(&mut r, vec![da, db]), 'g');
    assert_eq!(top(&mut r, vec![db, da]), 'r');
    // order 小的先画。
    assert_eq!(top(&mut r, vec![da.with_order(5), db.with_order(1)]), 'r');
    // 按深度排序：近处（z=1）的红色即使先提交也画在最后。
    let near = ExtDraw::new(
        a,
        Mat4::translation([0.0, 0.0, 1.0]),
        m.sorted_by_depth(true),
    );
    let far = ExtDraw::new(b, Mat4::IDENTITY, m.sorted_by_depth(true));
    assert_eq!(top(&mut r, vec![near, far]), 'r');
    let near_unsorted = ExtDraw::new(a, Mat4::translation([0.0, 0.0, 1.0]), m);
    assert_eq!(top(&mut r, vec![near_unsorted, db]), 'g');

    // 阶段：旧帧半透明粒子（绿，z=0.5）与扩展红色面（z=0）。
    let mut f = front_frame();
    f.particles.push(Particle::new([0.0, 0.0, 0.5], 3.0, green));
    let run = |r: &mut Renderer, phase: DrawPhase| {
        let mut ext = ExtFrame::new();
        ext.draws
            .push(ExtDraw::new(a, Mat4::IDENTITY, m.with_phase(phase)));
        center(&r.render_ext(&f, &ext).unwrap())
    };
    assert!(
        run(&mut r, DrawPhase::BeforeTransparent)[1] > 200,
        "粒子盖在先画的扩展面上"
    );
    assert!(
        run(&mut r, DrawPhase::AfterTransparent)[0] > 200,
        "后画的扩展面盖住粒子"
    );
}

#[test]
fn overlay_matches_cpu_reference_and_resets() {
    let Some(mut r) = renderer(80, 60) else {
        return;
    };
    let bg = [0.3, 0.5, 0.7];
    let mut f = front_frame();
    f.cubes.push(backdrop(bg, -1.0));
    let base = r.render(&f).unwrap();

    let cases = [
        ScreenOverlay {
            flash: [1.0, 1.0, 1.0, 0.4],
            ..Default::default()
        },
        ScreenOverlay {
            vignette: Vignette {
                color: [0.6, 0.0, 0.1],
                intensity: 0.9,
                radius: 0.2,
                softness: 0.5,
            },
            ..Default::default()
        },
        ScreenOverlay {
            flash: [1.0, 0.9, 0.6, 0.3],
            vignette: Vignette {
                color: [0.0; 3],
                intensity: 1.0,
                radius: 0.5,
                softness: 0.0,
            },
        },
    ];
    for ov in cases {
        let ext = ExtFrame {
            overlay: ov,
            ..Default::default()
        };
        let img = r.render_ext(&f, &ext).unwrap();
        assert!(r.ext_stats().overlay);
        let mut worst = 0;
        let mut edge = 0;
        for y in 0..img.height {
            for x in 0..img.width {
                let nx = (x as f32 + 0.5) / img.width as f32 * 2.0 - 1.0;
                let ny = (y as f32 + 0.5) / img.height as f32 * 2.0 - 1.0;
                let b = px(&base, x, y);
                let src = [0, 1, 2].map(|k| b[k] as f32 / 255.0);
                let want = ov.apply(src, nx, ny);
                let got = px(&img, x, y);
                // 硬边暗角：只跳过紧贴半径边界、GPU/CPU 浮点可能落在两侧的像素。
                let dist = (nx * nx + ny * ny).sqrt() / std::f32::consts::SQRT_2;
                if ov.vignette.softness == 0.0 && (dist - ov.vignette.radius).abs() < 0.01 {
                    edge += 1;
                    continue;
                }
                for k in 0..3 {
                    let d = (got[k] as i32 - (want[k] * 255.0).round() as i32).abs();
                    worst = worst.max(d);
                }
                assert_eq!(got[3], 255);
            }
        }
        assert!(worst <= 2, "叠层与 CPU 参考相差 {worst}: {ov:?}");
        assert!(edge < 200, "跳过的边界像素过多: {edge}");
    }
    // 叠层只作用于当次调用：下一次不带叠层的渲染与基线逐字节一致（归零）。
    assert_eq!(r.render_ext(&f, &ExtFrame::new()).unwrap(), base);
    assert!(!r.ext_stats().overlay);
    assert_eq!(r.render(&f).unwrap(), base);
}

#[test]
fn dynamic_mesh_reuses_buffers_and_cleans_up() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let f = front_frame();
    let baseline = r.resource_stats();
    let id = r.create_ext_mesh(&ExtMeshData::new()).unwrap();
    let draw = |id| ExtFrame {
        draws: vec![ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha())],
        ..Default::default()
    };
    let img = r.render_ext(&f, &draw(id)).unwrap();
    assert_eq!(center(&img)[0], 0);
    assert_eq!(r.ext_stats().draw_calls, 0);

    // 大网格：整屏红色。
    let mut big = ExtMeshData::new();
    for k in 0..500 {
        let z = -0.001 * k as f32;
        let q = solid_quad(-3.0, -3.0, 3.0, 3.0, z, [1.0, 0.0, 0.0, 1.0]);
        let base = big.positions.len() as u32;
        big.positions.extend(q.positions);
        big.colors.extend(q.colors);
        big.uvs.extend(q.uvs);
        big.indices.extend(q.indices.iter().map(|i| i + base));
    }
    r.update_ext_mesh(id, &big).unwrap();
    assert_eq!(r.ext_mesh_size(id), Some((2000, 1000)));
    let img = r.render_ext(&f, &draw(id)).unwrap();
    assert!(px(&img, 2, 2)[0] > 200);
    let after_grow = r.resource_stats();
    assert!(after_grow.ext_buffer_allocations > baseline.ext_buffer_allocations);

    // 缩小：不重新分配，且旧数据不会残留（角落恢复为背景）。
    r.update_ext_mesh(
        id,
        &solid_quad(-0.5, -0.5, 0.5, 0.5, 0.0, [0.0, 1.0, 0.0, 1.0]),
    )
    .unwrap();
    let img = r.render_ext(&f, &draw(id)).unwrap();
    assert!(center(&img)[1] > 200);
    assert_eq!(px(&img, 2, 2), [0, 0, 0, 255]);
    let after_shrink = r.resource_stats();
    assert_eq!(
        after_shrink.ext_buffer_allocations,
        after_grow.ext_buffer_allocations
    );
    assert_eq!(after_shrink.ext_mesh_bytes, after_grow.ext_mesh_bytes);
    assert_eq!(r.ext_stats().triangles, 2);

    // 清空后不绘制但保留缓冲。
    r.update_ext_mesh(id, &ExtMeshData::new()).unwrap();
    assert_eq!(center(&r.render_ext(&f, &draw(id)).unwrap())[1], 0);
    assert_eq!(r.resource_stats().ext_mesh_bytes, after_grow.ext_mesh_bytes);

    // 释放：资源计数回到基线；之后引用报错，但渲染器仍可正常使用。
    r.remove_ext_mesh(id).unwrap();
    let after = r.resource_stats();
    assert_eq!(after.ext_meshes, baseline.ext_meshes);
    assert_eq!(after.ext_mesh_bytes, baseline.ext_mesh_bytes);
    assert_eq!(after.meshes, baseline.meshes);
    assert_eq!(after.textures, baseline.textures);
    assert!(matches!(
        r.render_ext(&f, &draw(id)),
        Err(RenderError::UnknownMesh(_))
    ));
    assert!(matches!(
        r.update_ext_mesh(id, &big),
        Err(RenderError::UnknownMesh(_))
    ));
    assert!(matches!(
        r.remove_ext_mesh(id),
        Err(RenderError::UnknownMesh(_))
    ));
    assert!(r.render_ext(&f, &ExtFrame::new()).is_ok());

    // 纹理与网格批量创建/释放后回到基线。
    let mut made = Vec::new();
    for i in 0..20 {
        let t = r.create_texture(2, 2, &[255; 16]).unwrap();
        let m = r
            .create_ext_mesh(&solid_quad(0.0, 0.0, 1.0, 1.0, i as f32, [1.0; 4]))
            .unwrap();
        made.push((t, m));
    }
    for (t, m) in made {
        r.remove_texture(t).unwrap();
        r.remove_ext_mesh(m).unwrap();
    }
    let end = r.resource_stats();
    assert_eq!(
        (end.textures, end.ext_meshes, end.ext_mesh_bytes),
        (baseline.textures, 0, 0)
    );
}

#[test]
fn invalid_ext_input_is_rejected_without_poisoning_renderer() {
    let Some(mut r) = renderer(16, 16) else {
        return;
    };
    let ok = solid_quad(0.0, 0.0, 1.0, 1.0, 0.0, [1.0; 4]);
    let bad_inputs = [
        ExtMeshData {
            colors: vec![[1.0; 4]; 3],
            ..ok.clone()
        },
        ExtMeshData {
            uvs: vec![[0.0; 2]; 1],
            ..ok.clone()
        },
        ExtMeshData {
            indices: vec![0, 1],
            ..ok.clone()
        },
        ExtMeshData {
            indices: vec![0, 1, 9],
            ..ok.clone()
        },
        ExtMeshData {
            colors: vec![[f32::NAN, 0.0, 0.0, 1.0]; 4],
            ..ok.clone()
        },
    ];
    for bad in &bad_inputs {
        assert!(
            matches!(r.create_ext_mesh(bad), Err(RenderError::InvalidInput(_))),
            "{bad:?}"
        );
    }
    let id = r.create_ext_mesh(&ok).unwrap();
    for bad in &bad_inputs {
        assert!(matches!(
            r.update_ext_mesh(id, bad),
            Err(RenderError::InvalidInput(_))
        ));
    }
    let f = front_frame();
    let mut nan = Mat4::IDENTITY;
    nan.cols[3][0] = f32::NAN;
    let bad_frames = [
        ExtFrame {
            draws: vec![ExtDraw::new(id, nan, ExtMaterial::alpha())],
            ..Default::default()
        },
        ExtFrame {
            draws: vec![ExtDraw::new(
                id,
                Mat4::IDENTITY,
                ExtMaterial::alpha().with_depth_bias(-1, f32::NAN),
            )],
            ..Default::default()
        },
        ExtFrame {
            overlay: ScreenOverlay {
                flash: [1.0, 1.0, 1.0, f32::INFINITY],
                ..Default::default()
            },
            ..Default::default()
        },
        ExtFrame {
            overlay: ScreenOverlay {
                vignette: Vignette {
                    intensity: 1.0,
                    softness: -1.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    for bad in &bad_frames {
        assert!(
            matches!(r.render_ext(&f, bad), Err(RenderError::InvalidInput(_))),
            "{bad:?}"
        );
    }
    let unknown_tex = ExtFrame {
        draws: vec![
            ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha()).with_texture({
                let t = r.create_texture(1, 1, &[255; 4]).unwrap();
                r.remove_texture(t).unwrap();
                t
            }),
        ],
        ..Default::default()
    };
    assert!(matches!(
        r.render_ext(&f, &unknown_tex),
        Err(RenderError::UnknownTexture(_))
    ));
    // 出错后渲染器仍然可用。
    let good = ExtFrame {
        draws: vec![ExtDraw::new(id, Mat4::IDENTITY, ExtMaterial::alpha())],
        ..Default::default()
    };
    assert!(r.render_ext(&f, &good).is_ok());
}

#[test]
fn textured_ext_draw_samples_texture_times_vertex_color() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    // 左半白、右半半透明黑的 2x1 纹理。
    let tex = r
        .create_texture(2, 1, &[255, 255, 255, 255, 0, 0, 0, 0])
        .unwrap();
    let mesh = r
        .create_ext_mesh(&solid_quad(-2.0, -2.0, 2.0, 2.0, 0.0, [0.0, 1.0, 1.0, 1.0]))
        .unwrap();
    let mut ext = ExtFrame::new();
    ext.draws.push(
        ExtDraw::new(
            mesh,
            Mat4::IDENTITY,
            ExtMaterial::opaque().with_shading(Shading::Unlit),
        )
        .with_texture(tex),
    );
    let img = r.render_ext(&front_frame(), &ext).unwrap();
    assert!(
        close(px(&img, 8, 16), [0.0, 1.0, 1.0], 1),
        "{:?}",
        px(&img, 8, 16)
    );
    assert_eq!(
        px(&img, 24, 16),
        [0, 0, 0, 255],
        "alpha 0 纹素被 cutout 丢弃"
    );
}

#[test]
fn msaa_resize_and_fog_work_with_ext() {
    let Some(mut r) = renderer_msaa(48, 32, 4) else {
        return;
    };
    let mesh = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, [1.0, 0.0, 0.0, 1.0]))
        .unwrap();
    let mut ext = ExtFrame::new();
    ext.draws.push(ExtDraw::new(
        mesh,
        Mat4::IDENTITY,
        ExtMaterial::additive().with_cull(CullMode::Back),
    ));
    ext.overlay.flash = [0.0, 0.0, 1.0, 0.5];
    let img = r.render_ext(&front_frame(), &ext).unwrap();
    assert!(
        close(center(&img), [0.5, 0.0, 0.5], 2),
        "{:?}",
        center(&img)
    );
    r.resize(33, 17).unwrap();
    let img = r.render_ext(&front_frame(), &ext).unwrap();
    assert_eq!((img.width, img.height), (33, 17));
    assert!(close(center(&img), [0.5, 0.0, 0.5], 2));
    // 雾：加色绘制随距离衰减到 0。
    let mut f = front_frame();
    f.environment.fog = Some(Fog {
        color: [0.0; 3],
        start: 0.0,
        end: 1.0,
    });
    ext.overlay = ScreenOverlay::NONE;
    let img = r.render_ext(&f, &ext).unwrap();
    assert_eq!(center(&img), [0, 0, 0, 255]);
}

/// 性能与缓冲复用：每帧重建一条长拖尾 + 数百个物品实例，预热后不再分配任何 GPU 缓冲或管线。
#[test]
fn per_frame_rebuild_does_not_allocate_after_warmup() {
    let Some(mut r) = renderer(320, 180) else {
        return;
    };
    let mut f = Frame::new(Camera::look_at([0.0, 6.0, 14.0], [0.0, 1.0, 0.0], 60.0));
    f.cubes.push(Cube::new([-8.0, -1.0, -8.0], [8.0, 0.0, 8.0]));
    let ribbon = r.create_ext_mesh(&ExtMeshData::new()).unwrap();
    let item = r
        .create_ext_mesh(&solid_quad(-0.2, -0.2, 0.2, 0.2, 0.0, [0.5, 0.8, 1.0, 1.0]))
        .unwrap();
    let decal = r
        .create_ext_mesh(&solid_quad(-3.0, -3.0, 3.0, 3.0, 0.0, [1.0, 0.3, 0.2, 0.4]))
        .unwrap();
    r.prewarm_ext_materials(&[
        ExtMaterial::additive(),
        ExtMaterial::alpha().with_depth_bias(-1, -1.0),
        ExtMaterial::alpha().with_depth_bias(-2, -1.0),
        ExtMaterial::alpha().with_depth_bias(-3, -1.0),
        ExtMaterial::opaque().with_cull(CullMode::Back),
        // 着色与排序不参与管线键：不会多建管线。
        ExtMaterial::opaque()
            .with_cull(CullMode::Back)
            .with_shading(Shading::Unlit),
    ])
    .unwrap();
    assert_eq!(r.resource_stats().ext_pipelines, 5);
    let mut data = ExtMeshData::new();
    let mut ext = ExtFrame::new();
    let mut img = Image::default();
    let mut frame_ms = Vec::new();
    let mut warm = ResourceStats::default();
    let frames = 60;
    for k in 0..frames {
        let t0 = Instant::now();
        // 每帧长度不同的拖尾（首帧最长 4000 段），颜色沿长度渐变。
        data.clear();
        let segs = 4000 - (k * 37) % 1000;
        for i in 0..=segs {
            let s = i as f32 / segs as f32;
            let a = s * 12.0 + k as f32 * 0.1;
            let p = [
                a.cos() * (2.0 + s * 3.0),
                1.0 + s,
                a.sin() * (2.0 + s * 3.0),
            ];
            let c = [1.0 - s, 0.4, s, 1.0 - s];
            data.push_vertex(p, [0.0, s], c);
            data.push_vertex([p[0], p[1] + 0.3, p[2]], [1.0, s], c);
            if i > 0 {
                let b = 2 * i;
                data.push_triangle(b - 2, b - 1, b);
                data.push_triangle(b - 1, b + 1, b);
            }
        }
        r.update_ext_mesh(ribbon, &data).unwrap();
        ext.clear();
        ext.draws
            .push(ExtDraw::new(ribbon, Mat4::IDENTITY, ExtMaterial::additive()).with_order(200));
        for layer in 0..3 {
            ext.draws.push(
                ExtDraw::new(
                    decal,
                    Mat4::translation([0.0, 0.015 + 0.004 * layer as f32, 0.0])
                        * Mat4::rotation_x(-90.0),
                    ExtMaterial::alpha().with_depth_bias(-1 - layer, -1.0),
                )
                .with_order(100 + layer),
            );
        }
        for i in 0..400 {
            let x = (i % 20) as f32 * 0.5 - 5.0;
            let z = (i / 20) as f32 * 0.5 - 5.0;
            ext.draws.push(ExtDraw::new(
                item,
                Mat4::translation([x, 0.5, z]) * Mat4::rotation_y(k as f32 * 3.0 + i as f32),
                ExtMaterial::opaque().with_cull(CullMode::Back),
            ));
        }
        ext.overlay.flash = [1.0, 1.0, 1.0, if k % 10 == 0 { 0.3 } else { 0.0 }];
        r.render_ext_into(&f, &ext, &mut img).unwrap();
        frame_ms.push(t0.elapsed().as_secs_f64() * 1e3);
        if k == 4 {
            warm = r.resource_stats();
        }
    }
    let end = r.resource_stats();
    assert_eq!(
        end.ext_buffer_allocations, warm.ext_buffer_allocations,
        "预热后不应再分配缓冲"
    );
    assert_eq!(end.ext_pipelines, warm.ext_pipelines);
    assert_eq!(
        end.ext_pipelines, 5,
        "additive + 3 种偏置的 alpha + 剔除的 opaque"
    );
    let st = r.ext_stats();
    assert_eq!(st.draws, 404);
    assert!(
        st.draw_calls <= 6,
        "同网格同材质的物品应合成一次实例化绘制: {}",
        st.draw_calls
    );
    let mut sorted = frame_ms[5..].to_vec();
    sorted.sort_by(f64::total_cmp);
    eprintln!(
        "扩展帧耗时（含读回，{} 帧）：中位 {:.2} ms，最慢 {:.2} ms，{}",
        sorted.len(),
        sorted[sorted.len() / 2],
        sorted[sorted.len() - 1],
        r.adapter_summary()
    );
}

#[test]
fn video_ext_streams_frames() {
    let Some(mut r) = renderer(64, 48) else {
        return;
    };
    let mesh = r
        .create_ext_mesh(&solid_quad(-1.0, -1.0, 1.0, 1.0, 0.0, [1.0, 0.5, 0.0, 1.0]))
        .unwrap();
    let dir = std::env::temp_dir().join(format!("studio-render-fx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ext.mp4");
    let res = r.render_video_ext(&path, &VideoOptions::default(), 6, |i, f, ext| {
        f.camera = Camera::look_at([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], 90.0);
        f.environment = black_env();
        ext.draws.push(ExtDraw::new(
            mesh,
            Mat4::rotation_z(i as f32 * 15.0),
            ExtMaterial::alpha(),
        ));
        ext.overlay.flash = [1.0, 1.0, 1.0, i as f32 / 10.0];
    });
    match res {
        Ok(info) => assert_eq!(info.frames, 6),
        Err(RenderError::FfmpegNotFound(e)) => eprintln!("SKIP: {e}"),
        Err(e) => panic!("{e}"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}
