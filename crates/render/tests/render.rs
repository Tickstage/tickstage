//! 真实 GPU 像素测试。没有 GPU 适配器的环境会打印 SKIP 并跳过。

use studio_render::*;

fn renderer(w: u32, h: u32) -> Option<Renderer> {
    match Renderer::new(RendererConfig {
        width: w,
        height: h,
        msaa_samples: 1,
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

/// 纯黑天空、无雾，默认光照。
fn black_env() -> Environment {
    Environment {
        sky_zenith: [0.0; 3],
        sky_horizon: [0.0; 3],
        sky_ground: [0.0; 3],
        fog: None,
        ..Default::default()
    }
}

fn frame(camera: Camera) -> Frame {
    Frame {
        camera,
        environment: black_env(),
        ..Default::default()
    }
}

fn near(a: [u8; 4], b: [u8; 3], tol: i32) -> bool {
    (0..3).all(|i| (a[i] as i32 - b[i] as i32).abs() <= tol)
}

fn center(img: &Image) -> [u8; 4] {
    img.pixel(img.width / 2, img.height / 2).unwrap()
}

fn lit(n: [f32; 3]) -> u8 {
    let l = Light::default();
    let d = l.direction;
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let nl = ((n[0] * d[0] + n[1] * d[1] + n[2] * d[2]) / len).max(0.0);
    ((l.ambient[0] + l.color[0] * nl).min(1.0) * 255.0).round() as u8
}

#[test]
fn sky_gradient_and_ground() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], 90.0));
    f.environment.sky_zenith = [0.0, 0.0, 1.0];
    f.environment.sky_horizon = [0.0, 1.0, 0.0];
    f.environment.sky_ground = [1.0, 0.0, 0.0];
    let img = r.render(&f).unwrap();
    let top = img.pixel(32, 0).unwrap();
    let bottom = img.pixel(32, 63).unwrap();
    assert!(top[2] > top[1] && top[0] == 0, "上方应偏天顶蓝: {top:?}");
    assert!(
        bottom[0] > 240 && bottom[2] == 0,
        "下方应为地面红: {bottom:?}"
    );
    assert_eq!(top[3], 255);
}

#[test]
fn axes_y_up_x_right() {
    let Some(mut r) = renderer(128, 128) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0, 0.0, 10.0], [0.0, 0.0, 0.0], 60.0));
    f.cubes.push(
        Cube::centered([3.0, 0.0, 0.0], [1.0; 3])
            .with_color([1.0, 0.0, 0.0, 1.0])
            .with_emissive(1.0),
    );
    f.cubes.push(
        Cube::centered([0.0, 3.0, 0.0], [1.0; 3])
            .with_color([0.0, 1.0, 0.0, 1.0])
            .with_emissive(1.0),
    );
    let img = r.render(&f).unwrap();
    let centroid = |ch: usize| {
        let (mut sx, mut sy, mut n) = (0u64, 0u64, 0u64);
        for y in 0..img.height {
            for x in 0..img.width {
                if img.pixel(x, y).unwrap()[ch] > 200 {
                    sx += x as u64;
                    sy += y as u64;
                    n += 1;
                }
            }
        }
        assert!(n > 0);
        (sx / n, sy / n)
    };
    let (rx, ry) = centroid(0);
    let (gx, gy) = centroid(1);
    assert!(
        rx > 80 && (60..68).contains(&ry),
        "+X 应在右侧: ({rx},{ry})"
    );
    assert!(
        gy < 48 && (60..68).contains(&gx),
        "+Y 应在上方: ({gx},{gy})"
    );
}

#[test]
fn depth_test_independent_of_order() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let near_red = Cube::centered([0.0, 0.0, 2.0], [1.0; 3])
        .with_color([1.0, 0.0, 0.0, 1.0])
        .with_emissive(1.0);
    let far_blue = Cube::centered([0.0, 0.0, -2.0], [3.0; 3])
        .with_color([0.0, 0.0, 1.0, 1.0])
        .with_emissive(1.0);
    for cubes in [vec![near_red, far_blue], vec![far_blue, near_red]] {
        let mut f = frame(Camera::look_at([0.0, 0.0, 8.0], [0.0; 3], 60.0));
        f.cubes = cubes;
        let img = r.render(&f).unwrap();
        assert!(
            near(center(&img), [255, 0, 0], 0),
            "近处红块应遮挡远处蓝块: {:?}",
            center(&img)
        );
        assert!(
            near(img.pixel(24, 32).unwrap(), [0, 0, 255], 0),
            "红块旁应露出蓝块"
        );
    }
}

#[test]
fn face_lighting_follows_world_normal() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let big = || Cube::centered([0.0; 3], [4.0; 3]);
    let cases = [
        ([0.0, 10.0, 0.001], [0.0, 1.0, 0.0]), // 俯视看 up 面
        ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),   // 看 south 面
        ([0.0, 0.0, -10.0], [0.0, 0.0, -1.0]), // 看 north 面（背光）
        ([10.0, 0.0, 0.0], [1.0, 0.0, 0.0]),   // east
        ([0.0, -10.0, 0.001], [0.0, -1.0, 0.0]),
    ];
    let mut values = Vec::new();
    for (eye, n) in cases {
        let mut f = frame(Camera::look_at(eye, [0.0; 3], 40.0));
        f.cubes.push(big());
        let c = center(&r.render(&f).unwrap());
        assert!(
            near(c, [lit(n); 3], 2),
            "法线 {n:?}: 得到 {c:?} 期望 {}",
            lit(n)
        );
        values.push(c[0]);
    }
    assert!(
        values[0] > values[1] && values[1] > values[2],
        "顶面 > 南面 > 北面: {values:?}"
    );

    // 绕 Y 旋转 30° 后，从南面正对看到的是原 south 面，法线变为 (sin30, 0, cos30)。
    let mut f = frame(Camera::look_at([0.0, 0.0, 10.0], [0.0; 3], 20.0));
    f.cubes.push(big().rotated([0.0; 3], [0.0, 30.0, 0.0]));
    let c = center(&r.render(&f).unwrap());
    let e = lit([0.5, 0.0, 0.866_025]);
    assert!(near(c, [e; 3], 2), "旋转后亮度 {c:?}，期望 {e}");
    assert_ne!(e, lit([0.0, 0.0, 1.0]));
}

fn checker_texture(r: &mut Renderer) -> TextureId {
    #[rustfmt::skip]
    let px = [
        255, 0, 0, 255,   0, 255, 0, 255,
        0, 0, 255, 255,   255, 255, 255, 255,
    ];
    r.create_texture(2, 2, &px).unwrap()
}

fn quadrants(img: &Image) -> [[u8; 4]; 4] {
    let (w, h) = (img.width, img.height);
    [
        img.pixel(w / 4, h / 4).unwrap(),
        img.pixel(3 * w / 4, h / 4).unwrap(),
        img.pixel(w / 4, 3 * h / 4).unwrap(),
        img.pixel(3 * w / 4, 3 * h / 4).unwrap(),
    ]
}

#[test]
fn nearest_texture_and_face_uv_orientation() {
    let Some(mut r) = renderer(96, 96) else {
        return;
    };
    let tex = checker_texture(&mut r);
    // 南面 z=1，从 +Z 看，视野刚好被面填满。
    let cam = Camera::look_at([0.5, 0.5, 2.0], [0.5, 0.5, 0.0], 53.13);
    let mut f = frame(cam);
    f.cubes.push(
        Cube::new([0.0; 3], [1.0; 3])
            .with_texture(tex)
            .with_emissive(1.0),
    );
    let img = r.render(&f).unwrap();
    let allowed = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 255],
        [0, 0, 0],
    ];
    for y in 4..92 {
        for x in 4..92 {
            let p = img.pixel(x, y).unwrap();
            assert!(
                allowed.iter().any(|a| near(p, *a, 0)),
                "({x},{y}) 出现插值色 {p:?}，应为最近邻"
            );
        }
    }
    let q = quadrants(&img);
    assert!(
        near(q[0], [255, 0, 0], 0) && near(q[1], [0, 255, 0], 0),
        "上排应为 红 绿: {q:?}"
    );
    assert!(
        near(q[2], [0, 0, 255], 0) && near(q[3], [255, 255, 255], 0),
        "下排应为 蓝 白: {q:?}"
    );

    // 顺时针旋转 90°：原左上(红)转到右上。
    f.cubes[0] = f.cubes[0].with_face(
        FaceDir::South,
        Face {
            rotation_deg: 90,
            ..Face::default()
        },
    );
    let q = quadrants(&r.render(&f).unwrap());
    assert!(
        near(q[1], [255, 0, 0], 0) && near(q[0], [0, 0, 255], 0),
        "旋转后右上应为红、左上为蓝: {q:?}"
    );

    // 隐藏 south 面后透过去看到 north 面内侧（双面渲染）。从内侧看 uv 左右镜像：右上为红、左上为绿。
    f.cubes[0] = f.cubes[0].with_face(FaceDir::South, Face::HIDDEN);
    let img = r.render(&f).unwrap();
    assert!(
        near(img.pixel(56, 40).unwrap(), [255, 0, 0], 0),
        "{:?}",
        img.pixel(56, 40)
    );
    assert!(
        near(img.pixel(40, 40).unwrap(), [0, 255, 0], 0),
        "{:?}",
        img.pixel(40, 40)
    );
}

#[test]
fn uv_rect_from_atlas_pixels() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    // 4x2 图集，只取右半 2x2（蓝、黄 / 青、品红）。
    let mut atlas = vec![0u8; 4 * 2 * 4];
    let colors = [
        [0, 0, 0],
        [0, 0, 0],
        [0, 0, 255],
        [255, 255, 0],
        [0, 0, 0],
        [0, 0, 0],
        [0, 255, 255],
        [255, 0, 255],
    ];
    for (i, c) in colors.iter().enumerate() {
        atlas[i * 4..i * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
    }
    let tex = r.create_texture(4, 2, &atlas).unwrap();
    let uv = UvRect::from_pixels(2.0, 0.0, 2.0, 2.0, 4, 2);
    let mut f = frame(Camera::look_at([0.5, 0.5, 2.0], [0.5, 0.5, 0.0], 53.13));
    f.cubes.push(
        Cube::new([0.0; 3], [1.0; 3])
            .with_texture(tex)
            .with_uv_all(uv)
            .with_emissive(1.0),
    );
    let q = quadrants(&r.render(&f).unwrap());
    assert!(near(q[0], [0, 0, 255], 0) && near(q[1], [255, 255, 0], 0));
    assert!(near(q[2], [0, 255, 255], 0) && near(q[3], [255, 0, 255], 0));
}

#[test]
fn alpha_cutout_discards_transparent_texels() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let tex = r
        .create_texture(2, 1, &[255, 0, 0, 255, 255, 255, 255, 0])
        .unwrap();
    let mut f = frame(Camera::look_at([0.5, 0.5, 2.0], [0.5, 0.5, 0.0], 53.13));
    f.cubes.push(
        Cube::new([0.0, 0.0, 0.9], [1.0, 1.0, 1.0])
            .with_texture(tex)
            .with_emissive(1.0),
    );
    let img = r.render(&f).unwrap();
    assert!(near(img.pixel(16, 32).unwrap(), [255, 0, 0], 0));
    // 右半纹素 alpha=0 被裁掉，透过去看到薄片背面（north 面内侧镜像，仍是红色纹素），不能是白色。
    assert!(
        near(img.pixel(48, 32).unwrap(), [255, 0, 0], 0),
        "{:?}",
        img.pixel(48, 32)
    );
}

#[test]
fn particles_blend_and_are_occluded() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let cam = Camera::look_at([0.0, 0.0, 5.0], [0.0; 3], 60.0);

    let mut f = frame(cam);
    f.particles
        .push(Particle::new([0.0; 3], 1.0, [1.0, 1.0, 1.0, 0.5]));
    assert!(
        near(center(&r.render(&f).unwrap()), [128, 128, 128], 1),
        "半透明白粒子叠黑底"
    );

    // 粒子在不透明方块后面：被遮挡。
    let wall = Cube::centered([0.0, 0.0, 0.0], [2.0, 2.0, 0.2]).with_emissive(1.0);
    let mut f = frame(cam);
    f.cubes.push(wall);
    f.particles
        .push(Particle::new([0.0, 0.0, -1.0], 1.0, [1.0, 0.0, 0.0, 1.0]));
    assert!(
        near(center(&r.render(&f).unwrap()), [255, 255, 255], 0),
        "方块后的粒子应被深度测试挡住"
    );

    // 粒子在方块前面：半透明红叠白。
    f.particles[0].position = [0.0, 0.0, 1.0];
    f.particles[0].color = [1.0, 0.0, 0.0, 0.5];
    assert!(near(center(&r.render(&f).unwrap()), [255, 128, 128], 1));

    // 加色混合。
    let mut f = frame(cam);
    for z in [0.0, 0.5] {
        f.particles.push(Particle {
            blend: ParticleBlend::Additive,
            ..Particle::new([0.0, 0.0, z], 1.0, [0.3, 0.0, 0.0, 1.0])
        });
    }
    assert!(near(center(&r.render(&f).unwrap()), [153, 0, 0], 1));
}

#[test]
fn transparent_sorting_is_back_to_front() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let red = Cube::centered([0.0, 0.0, 1.0], [1.0, 1.0, 0.1])
        .with_color([1.0, 0.0, 0.0, 0.5])
        .with_emissive(1.0)
        .with_blend(BlendMode::Alpha);
    let blue = Cube::centered([0.0, 0.0, -1.0], [1.0, 1.0, 0.1])
        .with_color([0.0, 0.0, 1.0, 0.5])
        .with_emissive(1.0)
        .with_blend(BlendMode::Alpha);
    for cubes in [vec![red, blue], vec![blue, red]] {
        let mut f = frame(Camera::look_at([0.0, 0.0, 5.0], [0.0; 3], 30.0));
        f.cubes = cubes;
        let c = center(&r.render(&f).unwrap());
        // 每个薄片前后两层：蓝 ×2 后红 ×2（单层 α=0.5，两层总 α=0.75）。
        // blue: 0 → 191.25；red: r=191.25, b=191.25*0.25=47.8
        assert!(near(c, [191, 0, 48], 2), "排序后应为红在蓝前: {c:?}");
    }
}

#[test]
fn particles_sorted_back_to_front() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let a = Particle::new([0.0, 0.0, 1.0], 1.0, [1.0, 0.0, 0.0, 0.5]);
    let b = Particle::new([0.0, 0.0, -1.0], 1.0, [0.0, 0.0, 1.0, 0.5]);
    for ps in [vec![a, b], vec![b, a]] {
        let mut f = frame(Camera::look_at([0.0, 0.0, 5.0], [0.0; 3], 30.0));
        f.particles = ps;
        assert!(near(center(&r.render(&f).unwrap()), [128, 0, 64], 1));
    }
}

#[test]
fn linear_fog() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0; 3], [0.0, 0.0, -1.0], 30.0));
    f.environment.fog = Some(Fog {
        color: [0.0, 0.0, 1.0],
        start: 10.0,
        end: 60.0,
    });
    f.cubes
        .push(Cube::new([-20.0, -20.0, -51.0], [20.0, 20.0, -50.0]).with_emissive(1.0));
    // 距离 50 → 雾因子 0.8：白 * 0.2 + 蓝 * 0.8
    assert!(near(center(&r.render(&f).unwrap()), [51, 51, 255], 2));
}

#[test]
fn sun_square_in_sky() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0; 3], [0.0, 1.0, -1.0], 60.0));
    f.environment.light.direction = [0.0, 1.0, -1.0];
    f.environment.sun_size_deg = 10.0;
    f.environment.sun_color = [1.0, 1.0, 0.0];
    let img = r.render(&f).unwrap();
    assert!(near(center(&img), [255, 255, 0], 0));
    assert!(img.pixel(2, 2).unwrap()[0] < 100);
}

#[test]
fn readback_handles_unaligned_width_and_resize() {
    let Some(mut r) = renderer(300, 200) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0, 0.0, 5.0], [0.0, 0.0, 0.0], 60.0));
    f.cubes.push(
        Cube::new([-100.0, -100.0, -1.0], [0.0, 100.0, 0.0])
            .with_color([1.0, 0.0, 0.0, 1.0])
            .with_emissive(1.0),
    );
    let img = r.render(&f).unwrap();
    assert_eq!(
        (img.width, img.height, img.data.len()),
        (300, 200, 300 * 200 * 4)
    );
    for y in 0..200 {
        assert!(
            near(img.pixel(149, y).unwrap(), [255, 0, 0], 0),
            "行 {y} 左半应为红"
        );
        assert!(
            near(img.pixel(150, y).unwrap(), [0, 0, 0], 0),
            "行 {y} 右半应为黑"
        );
    }
    r.resize(122, 66).unwrap();
    let mut reused = img;
    r.render_into(&f, &mut reused).unwrap();
    assert_eq!(
        (reused.width, reused.height, reused.data.len()),
        (122, 66, 122 * 66 * 4)
    );
    assert!(near(reused.pixel(60, 33).unwrap(), [255, 0, 0], 0));
    assert!(near(reused.pixel(61, 33).unwrap(), [0, 0, 0], 0));
}

#[test]
fn empty_frame_and_batching_stats() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let mut f = frame(Camera::default());
    r.render(&f).unwrap();
    assert_eq!(
        r.stats(),
        RenderStats {
            draw_calls: 1,
            mesh_instances: 0,
            particles: 0
        }
    );

    let tex = checker_texture(&mut r);
    for i in 0..1000 {
        f.cubes
            .push(Cube::block([i % 10, i / 100, (i / 10) % 10]).with_texture(tex));
        f.particles
            .push(Particle::new([0.0, i as f32 * 0.01, 0.0], 0.1, [1.0; 4]));
    }
    r.render(&f).unwrap();
    let s = r.stats();
    assert_eq!(
        (s.draw_calls, s.mesh_instances, s.particles),
        (3, 1000, 1000),
        "同纹理方块与粒子应各合并为一次绘制"
    );
}

#[test]
fn custom_mesh_and_release() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let tri = MeshData {
        positions: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [0.5, 0.0]],
        indices: vec![0, 1, 2],
    };
    let mesh = r.create_mesh(&tri).unwrap();
    let mut f = frame(Camera::look_at([0.0, 0.0, 3.0], [0.0; 3], 60.0));
    let mut inst = MeshInstance::new(mesh, Mat4::translation([0.0, 0.0, 0.0]));
    inst.color = [0.0, 1.0, 0.0, 1.0];
    inst.emissive = 1.0;
    f.meshes.push(inst);
    let mut cube = MeshInstance::new(r.cube_mesh(), Mat4::translation([5.0, 0.0, 0.0]));
    cube.emissive = 1.0;
    f.meshes.push(cube);
    assert!(near(center(&r.render(&f).unwrap()), [0, 255, 0], 0));

    r.remove_mesh(mesh).unwrap();
    assert!(matches!(r.render(&f), Err(RenderError::UnknownMesh(_))));
    assert!(r.remove_mesh(r.cube_mesh()).is_err());
}

#[test]
fn clear_errors() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    assert!(matches!(
        r.create_texture(2, 2, &[0; 3]),
        Err(RenderError::InvalidInput(_))
    ));
    assert!(matches!(
        r.create_texture(0, 2, &[]),
        Err(RenderError::InvalidInput(_))
    ));
    let bad_mesh = MeshData {
        positions: vec![[0.0; 3]],
        uvs: vec![],
        indices: vec![0, 0, 5],
    };
    assert!(matches!(
        r.create_mesh(&bad_mesh),
        Err(RenderError::InvalidInput(_))
    ));

    let tex = r.create_texture(1, 1, &[1, 2, 3, 4]).unwrap();
    r.remove_texture(tex).unwrap();
    let mut f = frame(Camera::default());
    f.cubes.push(Cube::block([0, 0, 0]).with_texture(tex));
    let err = r.render(&f).unwrap_err();
    assert!(matches!(err, RenderError::UnknownTexture(_)), "{err}");

    let mut f = frame(Camera {
        fov_y_deg: 0.0,
        ..Default::default()
    });
    assert!(matches!(r.render(&f), Err(RenderError::InvalidInput(_))));
    f.camera = Camera::look_at([1.0; 3], [1.0; 3], 60.0);
    assert!(matches!(r.render(&f), Err(RenderError::InvalidInput(_))));
    f.camera = Camera::default();
    f.cubes
        .push(Cube::block([0, 0, 0]).with_transform(Mat4::translation([f32::NAN, 0.0, 0.0])));
    assert!(matches!(r.render(&f), Err(RenderError::InvalidInput(_))));
    assert!(r.resize(0, 10).is_err());
    assert!(Renderer::new(RendererConfig {
        msaa_samples: 3,
        ..Default::default()
    })
    .is_err());

    // 出错后渲染器仍可用。
    f.cubes.clear();
    r.render(&f).unwrap();
}

#[test]
fn png_roundtrip_and_texture_from_png() {
    let Some(mut r) = renderer(48, 32) else {
        return;
    };
    let mut f = frame(Camera::look_at([0.0, 0.0, 4.0], [0.0; 3], 60.0));
    f.cubes.push(
        Cube::centered([0.0; 3], [1.0; 3])
            .with_color([0.2, 0.4, 0.6, 1.0])
            .with_emissive(1.0),
    );
    let img = r.render(&f).unwrap();
    let bytes = img.encode_png().unwrap();
    let back = Image::read_png(&bytes[..]).unwrap();
    assert_eq!(img, back);
    let dir = std::env::temp_dir().join(format!("studio-render-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("t.png");
    img.save_png(&p).unwrap();
    let id = r.load_texture_png(&p).unwrap();
    assert_eq!(r.texture_size(id), Some((48, 32)));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn zero_thickness_plane_shows_correct_side() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let tex = checker_texture(&mut r);
    let red = UvRect::from_pixels(0.0, 0.0, 1.0, 1.0, 2, 2);
    let green = UvRect::from_pixels(1.0, 0.0, 1.0, 1.0, 2, 2);
    let plane = Cube::new([-0.5, -0.5, 0.0], [0.5, 0.5, 0.0])
        .with_texture(tex)
        .with_emissive(1.0)
        .with_face(FaceDir::South, Face::new(red))
        .with_face(FaceDir::North, Face::new(green));
    let mirrored = plane.then(Mat4::scale([-1.0, 1.0, 1.0]));
    let rotated = plane.rotated([0.0; 3], [0.0, 180.0, 0.0]);
    for dist in [2.0f32, 20.0, 120.0] {
        let fov = 2.0 * (0.3 / dist).atan().to_degrees();
        for (cube, south_color, north_color) in [
            (plane, [255, 0, 0], [0, 255, 0]),
            (mirrored, [255, 0, 0], [0, 255, 0]),
            (rotated, [0, 255, 0], [255, 0, 0]),
        ] {
            for blend in [BlendMode::Opaque, BlendMode::Alpha] {
                for (eye, want) in [
                    ([0.0, 0.0, dist], south_color),
                    ([0.0, 0.0, -dist], north_color),
                ] {
                    let mut f = frame(Camera::look_at(eye, [0.0; 3], fov));
                    f.camera.near = 0.05;
                    f.camera.far = 256.0;
                    f.cubes.push(cube.with_blend(blend));
                    let img = r.render(&f).unwrap();
                    let bad = (0..64 * 64)
                        .filter(|i| !near(img.pixel(i % 64, i / 64).unwrap(), want, 0))
                        .count();
                    assert_eq!(
                        bad, 0,
                        "距离 {dist} 视点 {eye:?} {blend:?}：{bad} 个像素不是 {want:?}"
                    );
                }
            }
        }
    }
}

/// 锁定文档中的面 UV 朝向表：从外面看每个面，屏幕左上必须是纹素 (0,0)=红、右上=绿。
#[test]
fn six_face_uv_orientation_table() {
    let Some(mut r) = renderer(64, 64) else {
        return;
    };
    let tex = checker_texture(&mut r);
    let cube = Cube::centered([0.0; 3], [1.0; 3])
        .with_texture(tex)
        .with_emissive(1.0);
    let views: [(FaceDir, [f32; 3], [f32; 3]); 6] = [
        (FaceDir::North, [0.0, 0.0, -2.0], [0.0, 1.0, 0.0]),
        (FaceDir::East, [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (FaceDir::South, [0.0, 0.0, 2.0], [0.0, 1.0, 0.0]),
        (FaceDir::West, [-2.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        (FaceDir::Up, [0.0, 2.0, 0.0], [0.0, 0.0, -1.0]),
        (FaceDir::Down, [0.0, -2.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    for (dir, eye, up) in views {
        let mut f = frame(Camera {
            up,
            ..Camera::look_at(eye, [0.0; 3], 53.13)
        });
        f.cubes.push(cube);
        let q = quadrants(&r.render(&f).unwrap());
        assert!(
            near(q[0], [255, 0, 0], 0) && near(q[1], [0, 255, 0], 0) && near(q[2], [0, 0, 255], 0),
            "{dir:?} 面朝向错误: {q:?}"
        );
    }
}

#[test]
fn glass_and_particles_interleave_by_depth() {
    let Some(mut r) = renderer(32, 32) else {
        return;
    };
    let glass = Cube::centered([0.0, 0.0, 0.0], [2.0, 2.0, 0.0])
        .with_color([0.0, 0.0, 1.0, 0.5])
        .with_emissive(1.0)
        .with_blend(BlendMode::Alpha);
    let behind = Particle::new([0.0, 0.0, -1.0], 2.0, [1.0, 0.0, 0.0, 1.0]);
    let mut f = frame(Camera::look_at([0.0, 0.0, 5.0], [0.0; 3], 20.0));
    f.cubes.push(glass);
    f.particles.push(behind);
    // 红粒子在玻璃后：红被半透明蓝覆盖 → (128, 0, 128)，而不是粒子盖在玻璃上的纯红。
    assert!(
        near(center(&r.render(&f).unwrap()), [128, 0, 128], 1),
        "{:?}",
        center(&r.render(&f).unwrap())
    );
    f.particles[0].position = [0.0, 0.0, 1.0];
    assert!(near(center(&r.render(&f).unwrap()), [255, 0, 0], 0));
}
