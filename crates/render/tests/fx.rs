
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

fn front_frame() -> Frame {
    Frame {
        camera: Camera::look_at([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], 90.0),
        environment: black_env(),
        ..Default::default()
    }
}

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

    let empty = r.create_ext_mesh(&ExtMeshData::new()).unwrap();
    let mut ext = ExtFrame::new();
    ext.draws
        .push(ExtDraw::new(empty, Mat4::IDENTITY, ExtMaterial::alpha()));
    ext.overlay.flash = [1.0, 1.0, 1.0, 0.0];
    ext.overlay.vignette.color = [1.0, 0.0, 0.0];
    assert_eq!(r.render_ext(&f, &ext).unwrap(), legacy);
    let st = r.ext_stats();
    assert_eq!((st.draws, st.draw_calls, st.overlay), (1, 0, false));
    assert_eq!(r.render(&f).unwrap(), legacy);
}

#[test]
fn vertex_colors_form_continuous_gradient() {
    let Some(mut r) = renderer(256, 128) else {
        return;
    };
    let red = [1.0, 0.0, 0.0, 1.0];
    let blue = [0.0, 0.0, 1.0, 1.0];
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
    let a = 0.25;
    let p = run(&mut r, ExtMaterial::alpha(), [1.0; 4]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| c[i as usize] * a + bg[i as usize] * (1.0 - a));
    assert!(close(p, want, 1), "alpha {p:?} vs {want:?}");
    let p = run(&mut r, ExtMaterial::additive(), [1.0; 4]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| bg[i as usize] + c[i as usize] * a);
    assert!(close(p, want, 1), "additive {p:?} vs {want:?}");
    let p = run(&mut r, ExtMaterial::alpha(), [1.0, 1.0, 1.0, 2.0]);
    let want = [0.0, 1.0, 2.0].map(|i: f32| c[i as usize] * 0.5 + bg[i as usize] * 0.5);
    assert!(close(p, want, 1), "tint {p:?} vs {want:?}");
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
    assert_eq!(top(&mut r, vec![da, db]), 'g');
    assert_eq!(top(&mut r, vec![db, da]), 'r');
    assert_eq!(top(&mut r, vec![da.with_order(5), db.with_order(1)]), 'r');
    let near = ExtDraw::new(
        a,
        Mat4::translation([0.0, 0.0, 1.0]),
        m.sorted_by_depth(true),
    );
    let far = ExtDraw::new(b, Mat4::IDENTITY, m.sorted_by_depth(true));
    assert_eq!(top(&mut r, vec![near, far]), 'r');
    let near_unsorted = ExtDraw::new(a, Mat4::translation([0.0, 0.0, 1.0]), m);
    assert_eq!(top(&mut r, vec![near_unsorted, db]), 'g');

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

    r.update_ext_mesh(id, &ExtMeshData::new()).unwrap();
    assert_eq!(center(&r.render_ext(&f, &draw(id)).unwrap())[1], 0);
    assert_eq!(r.resource_stats().ext_mesh_bytes, after_grow.ext_mesh_bytes);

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
