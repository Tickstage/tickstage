//! `DrawPhase::Interleaved`：扩展半透明绘制与旧帧 Alpha 内容（方块 / 网格 / 粒子）按相机空间深度合并排序。
//! 断言用精确的混合公式（先远后近），因此两种绘制次序得到的像素必然不同；没有 GPU 适配器时 SKIP。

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

const BG: [f32; 3] = [0.2, 0.2, 0.2];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 0.5];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 0.5];

/// 相机在 z=±2 看向原点；两侧各有一块全亮灰色背景板（另一侧的背景板在相机身后，看不到）。
fn frame(from_front: bool) -> Frame {
    let z = if from_front { 2.0 } else { -2.0 };
    let mut f = Frame {
        camera: Camera::look_at([0.0, 0.0, z], [0.0, 0.0, 0.0], 90.0),
        environment: Environment {
            sky_zenith: [0.0; 3],
            sky_horizon: [0.0; 3],
            sky_ground: [0.0; 3],
            fog: None,
            ..Default::default()
        },
        ..Default::default()
    };
    let c = [BG[0], BG[1], BG[2], 1.0];
    f.cubes.push(
        Cube::new([-10.0, -10.0, -3.5], [10.0, 10.0, -3.0])
            .with_color(c)
            .with_emissive(1.0),
    );
    f.cubes.push(
        Cube::new([-10.0, -10.0, 3.0], [10.0, 10.0, 3.5])
            .with_color(c)
            .with_emissive(1.0),
    );
    f
}

/// 零厚度、全亮的旧帧 Alpha 方块（零厚度只画朝向相机的一面，混合一次）。
fn legacy_sheet(z: f32, c: [f32; 4]) -> Cube {
    Cube::new([-1.0, -1.0, z], [1.0, 1.0, z])
        .with_color(c)
        .with_blend(BlendMode::Alpha)
        .with_emissive(1.0)
}

fn sheet_mesh(r: &mut Renderer) -> ExtMeshId {
    r.create_ext_mesh(&ExtMeshData {
        positions: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
        uvs: vec![],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3],
    })
    .unwrap()
}

fn sheet(mesh: ExtMeshId, z: f32, c: [f32; 4], m: ExtMaterial) -> ExtDraw {
    ExtDraw::new(mesh, Mat4::translation([0.0, 0.0, z]), m).with_color(c)
}

fn interleaved() -> ExtMaterial {
    ExtMaterial::alpha().with_phase(DrawPhase::Interleaved)
}

fn center(img: &Image) -> [u8; 4] {
    img.pixel(img.width / 2, img.height / 2).unwrap()
}

fn alpha_over(dst: [f32; 3], c: [f32; 4]) -> [f32; 3] {
    [0, 1, 2].map(|k| c[k] * c[3] + dst[k] * (1.0 - c[3]))
}

fn add_over(dst: [f32; 3], c: [f32; 4]) -> [f32; 3] {
    [0, 1, 2].map(|k| (dst[k] + c[k] * c[3]).min(1.0))
}

fn assert_px(img: &Image, want: [f32; 3], what: &str) {
    let p = center(img);
    let ok = (0..3).all(|k| (p[k] as i32 - (want[k] * 255.0).round() as i32).abs() <= 2);
    assert!(ok, "{what}: 得到 {p:?}，期望 {want:?}");
}

/// 同一机位两物前后互换、相机反向：旧帧 Alpha 方块与 Interleaved 扩展面总是先远后近。
/// 对照：同样的扩展面用 `BeforeTransparent` 时，旧帧方块无论远近都盖在上面。
#[test]
fn legacy_alpha_and_interleaved_ext_sort_by_camera_depth() {
    let Some(mut r) = renderer(48, 48) else {
        return;
    };
    let mesh = sheet_mesh(&mut r);
    let red_over_green = alpha_over(alpha_over(BG, GREEN), RED);
    let green_over_red = alpha_over(alpha_over(BG, RED), GREEN);
    let shot = |r: &mut Renderer, front: bool, legacy_z: f32, ext_z: f32, m: ExtMaterial| {
        let mut f = frame(front);
        f.cubes.push(legacy_sheet(legacy_z, RED));
        let ext = ExtFrame {
            draws: vec![sheet(mesh, ext_z, GREEN, m)],
            ..Default::default()
        };
        r.render_ext(&f, &ext).unwrap()
    };
    // 正面：旧帧在前（z=0.5）/ 扩展在前，两次互换。
    let a = shot(&mut r, true, 0.5, 0.0, interleaved());
    assert_px(&a, red_over_green, "正面，旧帧方块在前");
    let b = shot(&mut r, true, 0.0, 0.5, interleaved());
    assert_px(&b, green_over_red, "正面，扩展面在前");
    assert_ne!(center(&a), center(&b), "互换后像素必须不同");
    // 相机反向：同样的摆放，前后关系随之对调。
    let c = shot(&mut r, false, 0.5, 0.0, interleaved());
    assert_px(&c, green_over_red, "背面，扩展面离相机更近");
    let d = shot(&mut r, false, 0.0, 0.5, interleaved());
    assert_px(&d, red_over_green, "背面，旧帧方块离相机更近");
    // 对照：BeforeTransparent 下旧帧总画在之后，扩展面在前时结果错误（修复前的物品就是这样）。
    let old = ExtMaterial::alpha().sorted_by_depth(true);
    let wrong = shot(&mut r, true, 0.0, 0.5, old);
    assert_px(&wrong, red_over_green, "BeforeTransparent 语义不变");
    assert_ne!(center(&wrong), center(&b));
}

/// 旧帧 Alpha 粒子与 Interleaved 扩展面互换前后；扩展加色面也按深度插入（旧帧加色仍在最后）。
#[test]
fn particles_and_additive_interleave_by_depth() {
    let Some(mut r) = renderer(48, 48) else {
        return;
    };
    let mesh = sheet_mesh(&mut r);
    let shot = |r: &mut Renderer, p_z: f32, ext: ExtDraw| {
        let mut f = frame(true);
        f.particles.push(Particle::new([0.0, 0.0, p_z], 3.0, RED));
        let ext = ExtFrame {
            draws: vec![ext],
            ..Default::default()
        };
        r.render_ext(&f, &ext).unwrap()
    };
    let near_particle = shot(&mut r, 0.5, sheet(mesh, 0.0, GREEN, interleaved()));
    assert_px(
        &near_particle,
        alpha_over(alpha_over(BG, GREEN), RED),
        "粒子在前",
    );
    let far_particle = shot(&mut r, -0.5, sheet(mesh, 0.0, GREEN, interleaved()));
    assert_px(
        &far_particle,
        alpha_over(alpha_over(BG, RED), GREEN),
        "扩展面在前",
    );

    let additive = ExtMaterial::additive().with_phase(DrawPhase::Interleaved);
    let add_behind = shot(&mut r, 0.5, sheet(mesh, 0.0, GREEN, additive));
    assert_px(
        &add_behind,
        alpha_over(add_over(BG, GREEN), RED),
        "加色面在粒子后方：先加色再被粒子混合",
    );
    let add_front = shot(&mut r, -0.5, sheet(mesh, 0.0, GREEN, additive));
    assert_px(
        &add_front,
        add_over(alpha_over(BG, RED), GREEN),
        "加色面在粒子前方",
    );
    assert_ne!(center(&add_behind), center(&add_front));
}

/// `order` 仍是主键（旧帧内容视为 order 0）；同深度同 order 时旧帧在前、扩展按提交顺序。
#[test]
fn explicit_order_still_wins_in_interleaved_phase() {
    let Some(mut r) = renderer(48, 48) else {
        return;
    };
    let mesh = sheet_mesh(&mut r);
    let shot = |r: &mut Renderer, legacy_z: f32, d: ExtDraw| {
        let mut f = frame(true);
        f.cubes.push(legacy_sheet(legacy_z, RED));
        let ext = ExtFrame {
            draws: vec![d],
            ..Default::default()
        };
        r.render_ext(&f, &ext).unwrap()
    };
    let red_over_green = alpha_over(alpha_over(BG, GREEN), RED);
    let green_over_red = alpha_over(alpha_over(BG, RED), GREEN);
    // 扩展面在后方，但 order=1 > 0：画在旧帧之后。
    let late = shot(&mut r, 0.5, sheet(mesh, 0.0, GREEN, interleaved()).with_order(1));
    assert_px(&late, green_over_red, "order 1 画在旧帧之后");
    // 扩展面在前方，但 order=-1：画在旧帧之前。
    let early = shot(&mut r, 0.0, sheet(mesh, 0.5, GREEN, interleaved()).with_order(-1));
    assert_px(&early, red_over_green, "order -1 画在旧帧之前");
    // 同深度、同 order：旧帧在前（先画），扩展面在上。
    let tie = shot(&mut r, 0.0, sheet(mesh, 0.0, GREEN, interleaved()));
    assert_px(&tie, green_over_red, "同键时旧帧先画");
}

/// 切开旧帧批次只改变 draw call 划分，不改变旧帧像素；没有旧帧 Alpha 内容时 Interleaved 绘制照常合批。
#[test]
fn splitting_keeps_legacy_pixels_and_batching() {
    let Some(mut r) = renderer(64, 48) else {
        return;
    };
    let mesh = sheet_mesh(&mut r);
    let mut f = frame(true);
    f.cubes.push(legacy_sheet(-2.2, [0.1, 0.4, 0.8, 0.3]));
    f.cubes.push(legacy_sheet(1.2, [0.8, 0.4, 0.1, 0.3]));
    // 同纹理的粒子按深度相邻，旧路径合成一个批次；Interleaved 绘制插在中间会把它切开。
    for i in 0..12 {
        let z = -2.0 + i as f32 * 0.3;
        f.particles.push(Particle::new(
            [0.3 * (i % 4) as f32 - 0.5, 0.2, z + 0.1],
            0.6,
            [0.9, 0.5, 0.1, 0.4],
        ));
    }
    f.cubes.push(
        Cube::new([-0.3, -0.3, 0.2], [0.3, 0.3, 0.4])
            .with_color([0.2, 0.9, 0.4, 0.7])
            .with_blend(BlendMode::Additive),
    );
    let base = r.render(&f).unwrap();
    let base_calls = r.stats().draw_calls;
    // 完全透明（被丢弃）的 Interleaved 绘制散布在旧帧序列中：旧帧批次被切开，像素不变。
    let ghost = [0.0, 0.0, 0.0, 0.0];
    let draws = (0..8)
        .map(|k| sheet(mesh, -1.9 + k as f32 * 0.45, ghost, interleaved()))
        .collect();
    let ext = ExtFrame {
        draws,
        ..Default::default()
    };
    let split = r.render_ext(&f, &ext).unwrap();
    assert_eq!(split, base, "切开旧帧批次不改变像素");
    assert!(
        r.stats().draw_calls > base_calls,
        "被切开的旧帧批次计入 draw call：{} vs {base_calls}",
        r.stats().draw_calls
    );
    assert!(r.ext_stats().draw_calls >= 2);

    // 没有旧帧 Alpha 内容：400 个同网格 Interleaved 实例合成 1 次绘制。
    let f = frame(true);
    let draws: Vec<ExtDraw> = (0..400)
        .map(|k| sheet(mesh, -2.5 + k as f32 * 0.01, [0.0, 0.3, 0.9, 0.01], interleaved()))
        .collect();
    let ext = ExtFrame {
        draws,
        ..Default::default()
    };
    r.render_ext(&f, &ext).unwrap();
    assert_eq!(r.ext_stats().draw_calls, 1);
    // 中间插入一个旧帧粒子：只切成两段。
    let mut f = frame(true);
    f.particles
        .push(Particle::new([0.0, 0.0, -0.5], 0.2, [1.0, 1.0, 1.0, 0.5]));
    r.render_ext(&f, &ext).unwrap();
    assert_eq!(r.ext_stats().draw_calls, 2);
}

/// 只有 Before/After 阶段与不透明扩展绘制时，旧帧部分与旧路径逐字节一致（Interleaved 未使用时零影响）。
#[test]
fn without_interleaved_draws_legacy_output_is_unchanged() {
    let Some(mut r) = renderer(64, 48) else {
        return;
    };
    let mesh = sheet_mesh(&mut r);
    let mut f = frame(true);
    f.cubes.push(legacy_sheet(0.3, RED));
    f.particles
        .push(Particle::new([0.2, 0.1, 0.6], 1.0, [0.2, 0.4, 1.0, 0.6]));
    let base = r.render(&f).unwrap();
    let stats = r.stats();
    // 透明度为 0 的 Before/After 绘制：不改变像素，也不切开旧帧批次。
    let ghost = [0.0; 4];
    let ext = ExtFrame {
        draws: vec![
            sheet(mesh, 0.0, ghost, ExtMaterial::alpha()),
            sheet(
                mesh,
                0.0,
                ghost,
                ExtMaterial::alpha().with_phase(DrawPhase::AfterTransparent),
            ),
        ],
        ..Default::default()
    };
    assert_eq!(r.render_ext(&f, &ext).unwrap(), base);
    assert_eq!(r.stats(), stats);
}
