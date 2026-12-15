//! 原创示范场景：黄昏中的浮空岛祭坛，旋转水晶、环绕方块、半透明玻璃拱、螺旋粒子、火花与地面符文。
//! 贴图全部在代码中程序化生成，不依赖任何外部资源。
//!
//! cargo run --release --example demo -- [输出目录] [帧数] [宽x高] [auto|videotoolbox|libx264|mpeg4]

use std::f32::consts::TAU;
use std::time::Instant;

use studio_render::*;

const TILE: u32 = 16;
const ATLAS_W: u32 = TILE * 8;
const ATLAS_H: u32 = TILE * 2;

#[derive(Clone, Copy)]
enum Tile {
    GrassTop = 0,
    GrassSide,
    Dirt,
    Stone,
    Crystal,
    Planks,
    Glass,
    Lantern,
    Spark,
    Orb,
    Rune,
}

fn tile_uv(t: Tile) -> UvRect {
    let i = t as u32;
    UvRect::from_pixels(
        ((i % 8) * TILE) as f32,
        ((i / 8) * TILE) as f32,
        TILE as f32,
        TILE as f32,
        ATLAS_W,
        ATLAS_H,
    )
}

fn hash(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(374_761_393)
        ^ y.wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
}

fn rgb(c: [f32; 3], k: f32) -> [u8; 4] {
    [
        (c[0] * k * 255.0).clamp(0.0, 255.0) as u8,
        (c[1] * k * 255.0).clamp(0.0, 255.0) as u8,
        (c[2] * k * 255.0).clamp(0.0, 255.0) as u8,
        255,
    ]
}

fn build_atlas() -> Image {
    let mut img = Image::new(ATLAS_W, ATLAS_H);
    let mut put = |tile: Tile, f: &dyn Fn(u32, u32) -> [u8; 4]| {
        let i = tile as u32;
        let (ox, oy) = ((i % 8) * TILE, (i / 8) * TILE);
        for y in 0..TILE {
            for x in 0..TILE {
                let p = ((oy + y) * ATLAS_W + ox + x) as usize * 4;
                img.data[p..p + 4].copy_from_slice(&f(x, y));
            }
        }
    };
    let grass = [0.36, 0.62, 0.24];
    let dirt = [0.55, 0.38, 0.24];
    put(Tile::GrassTop, &|x, y| {
        rgb(grass, 0.8 + 0.3 * hash(x, y, 1))
    });
    put(Tile::GrassSide, &|x, y| {
        let edge = 3 + (hash(x, 0, 2) * 3.0) as u32;
        if y < edge {
            rgb(grass, 0.8 + 0.3 * hash(x, y, 1))
        } else {
            rgb(dirt, 0.8 + 0.3 * hash(x, y, 3))
        }
    });
    put(Tile::Dirt, &|x, y| rgb(dirt, 0.8 + 0.3 * hash(x, y, 3)));
    put(Tile::Stone, &|x, y| {
        let crack = hash(x / 3, y / 2, 4) > 0.82;
        rgb(
            [0.55, 0.56, 0.6],
            if crack {
                0.65
            } else {
                0.85 + 0.2 * hash(x, y, 5)
            },
        )
    });
    put(Tile::Crystal, &|x, y| {
        let facet = ((x + y) % 7 == 0) as u32 as f32;
        let d = (x as f32 - 7.5).abs().max((y as f32 - 7.5).abs()) / 8.0;
        rgb([0.45, 0.95, 1.0], 0.7 + 0.35 * (1.0 - d) + 0.25 * facet)
    });
    put(Tile::Planks, &|x, y| {
        let seam = y % 4 == 3 || (x + (y / 4) * 5) % 16 == 0;
        rgb(
            [0.72, 0.52, 0.3],
            if seam {
                0.6
            } else {
                0.85 + 0.15 * hash(x, y / 4, 6)
            },
        )
    });
    put(Tile::Glass, &|x, y| {
        let border = x == 0 || y == 0 || x == 15 || y == 15;
        let streak = x + y == 6 || x + y == 8;
        if border {
            [220, 240, 255, 230]
        } else if streak {
            [255, 255, 255, 140]
        } else {
            [170, 215, 255, 60]
        }
    });
    put(Tile::Lantern, &|x, y| {
        let frame = !(2..=13).contains(&x) || !(2..=13).contains(&y);
        if frame {
            rgb([0.3, 0.25, 0.2], 1.0)
        } else {
            rgb([1.0, 0.8, 0.4], 0.85 + 0.15 * hash(x, y, 7))
        }
    });
    put(Tile::Spark, &|x, y| {
        let (dx, dy) = ((x as i32 - 7).abs(), (y as i32 - 7).abs());
        let a = if (dx <= 1 && dy <= 6) || (dy <= 1 && dx <= 6) {
            255
        } else if dx + dy <= 5 {
            150
        } else {
            0
        };
        [255, 255, 255, a]
    });
    put(Tile::Orb, &|x, y| {
        let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt() / 7.5;
        // 量化成三层同心环，保持像素风。
        let a = if d < 0.45 {
            255
        } else if d < 0.75 {
            170
        } else if d < 1.0 {
            70
        } else {
            0
        };
        [255, 255, 255, a]
    });
    put(Tile::Rune, &|x, y| {
        let on = (x == 3 || x == 12) && y > 2 && y < 13
            || (y == 3 || y == 12) && x > 2 && x < 13
            || x == y && x > 4 && x < 11;
        [255, 255, 255, if on { 255 } else { 0 }]
    });
    img
}

struct Scene {
    atlas: TextureId,
    island: Vec<Cube>,
}

fn build_island(atlas: TextureId) -> Vec<Cube> {
    let mut cubes = Vec::new();
    let block = |p: [i32; 3]| Cube::block(p).with_texture(atlas);
    for x in -6..=6 {
        for z in -6..=6 {
            let r2 = x * x + z * z;
            if r2 > 32 {
                continue;
            }
            cubes.push(block([x, 0, z]).with_uv_top_bottom_side(
                tile_uv(Tile::GrassTop),
                tile_uv(Tile::Dirt),
                tile_uv(Tile::GrassSide),
            ));
            for k in 1..8 {
                if r2 > 32 - k * 5 + (hash(x as u32, z as u32, 9) * 4.0) as i32 {
                    break;
                }
                let t = if k <= 2 { Tile::Dirt } else { Tile::Stone };
                cubes.push(block([x, -k, z]).with_uv_all(tile_uv(t)));
            }
        }
    }
    for x in -1..=1 {
        for z in -1..=1 {
            cubes.push(block([x, 1, z]).with_uv_all(tile_uv(Tile::Planks)));
        }
    }
    // 石柱
    for (i, &(x, z)) in [(-4, -2), (4, 2), (-2, 4), (2, -4)].iter().enumerate() {
        for y in 1..=(2 + i as i32 % 2) {
            cubes.push(block([x, y, z]).with_uv_all(tile_uv(Tile::Stone)));
        }
    }
    cubes
}

fn build_frame(scene: &Scene, i: u32, fps: u32, f: &mut Frame) {
    let t = i as f32 / fps as f32;
    let center = [0.5, 3.6, 0.5];
    f.camera = Camera::orbit(
        [0.5, 2.2, 0.5],
        14.0,
        25.0 + t * 36.0,
        20.0 + 4.0 * (t * 0.8).sin(),
        55.0,
    );
    f.environment = Environment {
        sky_zenith: [0.10, 0.15, 0.36],
        sky_horizon: [0.96, 0.62, 0.46],
        sky_ground: [0.22, 0.18, 0.30],
        light: Light {
            direction: [-0.55, 0.55, -0.62],
            color: [0.62, 0.52, 0.42],
            ambient: [0.42, 0.42, 0.52],
        },
        fog: Some(Fog {
            color: [0.80, 0.56, 0.50],
            start: 18.0,
            end: 60.0,
        }),
        sun_size_deg: 7.0,
        sun_color: [1.0, 0.86, 0.6],
    };
    f.clear_geometry();
    f.cubes.extend_from_slice(&scene.island);
    let atlas = scene.atlas;

    // 旋转水晶：外层不透明 + 内层加色光晕
    let bob = (t * 2.0).sin() * 0.15;
    let crystal_c = [center[0], center[1] + bob, center[2]];
    let spin = Mat4::rotation_euler_zyx([35.0, t * 70.0, 45.0]);
    f.cubes.push(
        Cube::centered([0.0; 3], [1.0, 1.0, 1.0])
            .with_texture(atlas)
            .with_uv_all(tile_uv(Tile::Crystal))
            .with_emissive(0.85)
            .with_transform(Mat4::translation(crystal_c) * spin),
    );
    let pulse = 1.5 + 0.12 * (t * 6.0).sin();
    f.cubes.push(
        Cube::centered([0.0; 3], [pulse; 3])
            .with_color([0.3, 0.8, 1.0, 0.35])
            .with_blend(BlendMode::Additive)
            .with_emissive(1.0)
            .with_transform(Mat4::translation(crystal_c) * Mat4::rotation_y(-t * 40.0) * spin),
    );

    // 环绕的灯笼方块
    for k in 0..4 {
        let a = t * 1.3 + k as f32 * TAU / 4.0;
        let p = [
            center[0] + 2.4 * a.cos(),
            center[1] + 0.4 * (a * 2.0).sin(),
            center[2] + 2.4 * a.sin(),
        ];
        f.cubes.push(
            Cube::centered([0.0; 3], [0.45; 3])
                .with_texture(atlas)
                .with_uv_all(tile_uv(Tile::Lantern))
                .with_emissive(0.7)
                .with_transform(
                    Mat4::translation(p)
                        * Mat4::rotation_y(-a.to_degrees() * 2.0)
                        * Mat4::rotation_x(20.0),
                ),
        );
    }

    // 半透明玻璃拱门
    for s in 0..9 {
        let a = s as f32 / 8.0 * std::f32::consts::PI;
        let pos = [
            -4.5 + 4.0 * (1.0 - a.cos()) * 0.5 * 2.0,
            1.0 + 3.0 * a.sin(),
            4.0,
        ];
        f.cubes.push(
            Cube::centered(pos, [0.9; 3])
                .with_texture(atlas)
                .with_uv_all(tile_uv(Tile::Glass))
                .with_blend(BlendMode::Alpha)
                .rotated(pos, [0.0, 0.0, -a.to_degrees() + 90.0]),
        );
    }

    // 粒子：双螺旋
    let orb = tile_uv(Tile::Orb);
    for strand in 0..2 {
        for n in 0..900 {
            let h = ((n as f32 / 900.0) + t * 0.18).fract();
            let a = h * 9.0 * TAU + strand as f32 * std::f32::consts::PI - t * 2.0;
            let r = 1.6 * (1.0 - h * 0.6);
            let c = [0.35 + 0.6 * h, 0.85 - 0.5 * h, 1.0];
            f.particles.push(Particle {
                position: [
                    center[0] + r * a.cos(),
                    1.2 + h * 7.0,
                    center[2] + r * a.sin(),
                ],
                size: 0.22 * (1.0 - h * 0.5),
                color: [c[0], c[1], c[2], 0.85 * (1.0 - h).powf(0.7)],
                texture: Some(atlas),
                uv: orb,
                ..Default::default()
            });
        }
    }

    // 粒子：周期性火花爆发（加色、受重力）
    let spark = tile_uv(Tile::Spark);
    let period = 1.6;
    let age = t % period;
    for n in 0..800u32 {
        let u = hash(n, 1, 11) * TAU;
        let v = hash(n, 2, 12) * 2.0 - 1.0;
        let speed = 2.0 + 3.0 * hash(n, 3, 13);
        let dir = [
            (1.0 - v * v).sqrt() * u.cos(),
            v.abs() * 0.8 + 0.2,
            (1.0 - v * v).sqrt() * u.sin(),
        ];
        let a = age + hash(n, 4, 14) * 0.15;
        let life = 1.0 - a / period;
        f.particles.push(Particle {
            position: [
                crystal_c[0] + dir[0] * speed * a,
                crystal_c[1] + dir[1] * speed * a - 2.5 * a * a,
                crystal_c[2] + dir[2] * speed * a,
            ],
            size: 0.18 * life + 0.04,
            color: [1.0, 0.7 + 0.3 * life, 0.35, life.max(0.0)],
            rotation_deg: n as f32 * 37.0 + t * 180.0,
            texture: Some(atlas),
            uv: spark,
            blend: ParticleBlend::Additive,
        });
    }

    // 粒子：漂浮尘光
    for n in 0..700u32 {
        let x = (hash(n, 5, 15) - 0.5) * 18.0;
        let z = (hash(n, 6, 16) - 0.5) * 18.0;
        let y = ((hash(n, 7, 17) * 8.0 + t * (0.2 + 0.3 * hash(n, 8, 18))) % 8.0) - 1.0;
        let tw = 0.5 + 0.5 * (t * 3.0 + n as f32).sin();
        f.particles.push(Particle {
            position: [x + (t + n as f32).sin() * 0.3, y, z],
            size: 0.09,
            color: [1.0, 0.85, 0.5, 0.35 + 0.5 * tw],
            texture: Some(atlas),
            uv: orb,
            ..Default::default()
        });
    }

    // 粒子：地面旋转符文环
    let rune = tile_uv(Tile::Rune);
    for n in 0..24 {
        let a = n as f32 / 24.0 * TAU + t * 0.6;
        f.particles.push(Particle {
            position: [
                0.5 + 3.2 * a.cos(),
                1.35 + 0.1 * (t * 3.0 + n as f32).sin(),
                0.5 + 3.2 * a.sin(),
            ],
            size: 0.5,
            color: [0.5, 0.9, 1.0, 0.9],
            rotation_deg: -a.to_degrees(),
            texture: Some(atlas),
            uv: rune,
            blend: ParticleBlend::Additive,
        });
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = std::path::PathBuf::from(args.first().map(String::as_str).unwrap_or("demo-out"));
    let frames: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(150);
    let (w, h) = args
        .get(2)
        .and_then(|s| s.split_once('x'))
        .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
        .unwrap_or((1280u32, 720u32));
    let codec = match args.get(3).map(String::as_str) {
        Some("videotoolbox") => VideoCodec::VideoToolbox,
        Some("libx264") => VideoCodec::Libx264,
        Some("mpeg4") => VideoCodec::Mpeg4,
        _ => VideoCodec::Auto,
    };
    let fps = 30;
    std::fs::create_dir_all(&out)?;

    let t0 = Instant::now();
    let mut r = Renderer::with_size(w, h)?;
    let atlas_img = build_atlas();
    atlas_img.save_png(out.join("atlas.png"))?;
    let atlas = r.create_texture_from_image(&atlas_img)?;
    let scene = Scene {
        atlas,
        island: build_island(atlas),
    };
    let setup = t0.elapsed();

    let te = Instant::now();
    let mut enc = VideoEncoder::create(
        out.join("demo.mp4"),
        w,
        h,
        &VideoOptions {
            fps,
            codec,
            ..Default::default()
        },
    )?;
    let enc_setup = te.elapsed();
    let mut frame = Frame::default();
    let mut img = Image::default();
    let mut render_time = std::time::Duration::ZERO;
    let t1 = Instant::now();
    for i in 0..frames {
        build_frame(&scene, i, fps, &mut frame);
        let tr = Instant::now();
        r.render_into(&frame, &mut img)?;
        render_time += tr.elapsed();
        if i == 0 || i == frames / 2 || i + 1 == frames {
            img.save_png(out.join(format!("frame_{i:04}.png")))?;
        }
        enc.write_frame(&img)?;
    }
    let codec_used = enc.codec();
    let info = enc.finish()?;
    let total = t1.elapsed();
    let s = r.stats();
    println!("GPU: {}", r.adapter_summary());
    println!(
        "输出: {} ({}x{} @{}fps, {} 帧, 编码器 {:?})",
        info.path.display(),
        w,
        h,
        fps,
        info.frames,
        codec_used
    );
    println!(
        "每帧: {} 实例, {} 粒子, {} 次绘制",
        s.mesh_instances, s.particles, s.draw_calls
    );
    println!(
        "GPU 初始化 {:.0} ms；编码器创建(含探测) {:.0} ms；渲染+读回 平均 {:.2} ms/帧；渲染+编码循环 {:.2} s",
        setup.as_secs_f64() * 1e3,
        enc_setup.as_secs_f64() * 1e3,
        render_time.as_secs_f64() * 1e3 / frames.max(1) as f64,
        total.as_secs_f64()
    );
    Ok(())
}
