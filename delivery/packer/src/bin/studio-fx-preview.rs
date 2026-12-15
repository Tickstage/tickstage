//! studio-fx-preview：以**最终交付目录**为准的目标预览。
//!
//! 交付目录（manifest + resourcepack.zip + effects/*.fxp.json）→ `bundle::verify` → 资源包解压 →
//! 播放文件转 item-fx 时间线 + 原版粒子事件（中立层文件）→ studio-item-fx 解析真实物品模型
//! （命名空间、父链、PNG/UV、镂空/半透明、元素旋转、display）→ studio-render 离屏出图 / MP4。
//! 退出码：0 成功；1 校验失败或有 Error 级资源诊断（仅几何近似仍成功）；2 用法错误；3 IO/GPU 错误。

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use studio_delivery::fidelity::{self, AnchorOpts, Note};
use studio_delivery::mclight::{self, LightEnv, LightTable};
use studio_delivery::vparticles::{self, ParticleSim, SimOptions};
use studio_item_fx as fx;
use studio_render as gpu;

const USAGE: &str = "用法:
  studio-fx-preview <交付目录> --out <dir> [选项]
选项:
  --effect <id>              只处理指定特效（默认全部）
  --layers-only              只校验、解压并写中立层文件，不渲染
  --size <W>x<H>             渲染尺寸（默认 1280x720，需偶数）
  --fps <n>                  视频帧率（默认 30）
  --eye <x,y,z>              相机位置，锚点坐标（默认：按全时段模型包围盒自动取景，从 +Z 方向、仰角 22°）
  --target <x,y,z>           相机注视点（默认：包围盒中心）
  --fov <deg>                垂直视场角（默认 70，原版默认 FOV）
  --time <night|day|ticks>   天时：night = 18000（午夜）、day = 6000（正午）或 0..24000 的数（默认 night）。
                             物品与粒子按原版 1.21.11 光照贴图（主世界天空光关键帧）着色
  --gamma <0..1>             客户端亮度选项（默认 0.5，原版默认）
  --particle-seed <n>        粒子随机序列盐值（默认 0）。换盐值可估计随机序列带来的离散度
  --no-cull                  诊断用：物品不做背面剔除（原版剔除）
  --anchor-yaw <deg>         施法者 yaw（仅 followYaw 特效生效，默认 0）
  --ticks <a,b,...>          关键帧 tick（默认按时长取 6 个）
  --client-jar <jar|zip>     只读本机资源，只在内存按需解析。包内优先，缺少时尝试算法几何和自有粒子。
                             近似模型仍可预览，报告标记 faithfulModels=false。重放本机资源需再次提供。
  --no-video                 不写 MP4
  --stage <platform|flat>    深色砖台（默认）或晴天无云的平坦石砖场地
  --no-ground                不画地面
  --layer <all|entities|particles>
                             诊断用：只画实体或只画粒子（默认 all）。用于把法阵/水晶本体与粒子的面积分开计
  --entity-states            诊断用：report.render.frames 每帧附上各实体的模型、平移与缩放（与出图同一次采样）";

struct Opts {
    bundle: PathBuf,
    out: PathBuf,
    effect: Option<String>,
    layers_only: bool,
    size: (u32, u32),
    fps: u32,
    /// None = 按时间线包围盒自动取景
    eye: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
    fov: f32,
    time_of_day: u32,
    gamma: f32,
    particle_seed: u64,
    cull: bool,
    yaw: f64,
    ticks: Option<Vec<f64>>,
    client_jar: Option<PathBuf>,
    video: bool,
    ground: bool,
    flat: bool,
    layer: Layer,
    entity_states: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layer {
    All,
    Entities,
    Particles,
}

impl Layer {
    fn name(self) -> &'static str {
        match self {
            Layer::All => "all",
            Layer::Entities => "entities",
            Layer::Particles => "particles",
        }
    }
}

fn parse_vec3(s: &str) -> Result<[f32; 3], String> {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse::<f32>()).collect::<Result<_, _>>().map_err(|e| format!("`{s}`: {e}"))?;
    v.try_into().map_err(|_| format!("`{s}` 需要 3 个数"))
}

fn parse(raw: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        bundle: PathBuf::new(),
        out: PathBuf::new(),
        effect: None,
        layers_only: false,
        size: (1280, 720),
        fps: 30,
        eye: None,
        target: None,
        fov: 70.0,
        time_of_day: LightEnv::NIGHT_TICKS,
        gamma: 0.5,
        particle_seed: 0,
        cull: true,
        yaw: 0.0,
        ticks: None,
        client_jar: None,
        video: true,
        ground: true,
        flat: false,
        layer: Layer::All,
        entity_states: false,
    };
    let mut pos = Vec::new();
    let mut out = None;
    let mut it = raw.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a} 需要参数"));
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(val()?)),
            "--effect" => o.effect = Some(val()?),
            "--layers-only" => o.layers_only = true,
            "--size" => {
                let v = val()?;
                let (w, h) = v.split_once('x').ok_or("--size 形如 1280x720")?;
                o.size = (w.parse().map_err(|_| "--size 宽度非法")?, h.parse().map_err(|_| "--size 高度非法")?);
                if o.size.0 % 2 == 1 || o.size.1 % 2 == 1 || o.size.0 < 64 || o.size.1 < 64 {
                    return Err("--size 需为 ≥64 的偶数".into());
                }
            }
            "--fps" => o.fps = val()?.parse().map_err(|_| "--fps 非法")?,
            "--eye" => o.eye = Some(parse_vec3(&val()?)?),
            "--target" => o.target = Some(parse_vec3(&val()?)?),
            "--fov" => o.fov = val()?.parse().map_err(|_| "--fov 非法")?,
            "--time" => {
                o.time_of_day = match val()?.as_str() {
                    "night" => LightEnv::NIGHT_TICKS,
                    "day" => LightEnv::NOON_TICKS,
                    t => t.parse::<u32>().ok().filter(|v| *v < 24000).ok_or_else(|| format!("--time 只能是 night/day 或 0..24000，实际 {t}"))?,
                }
            }
            "--gamma" => o.gamma = val()?.parse::<f32>().ok().filter(|g| (0.0..=1.0).contains(g)).ok_or("--gamma 需在 0..1")?,
            "--particle-seed" => o.particle_seed = val()?.parse().map_err(|_| "--particle-seed 非法")?,
            "--no-cull" => o.cull = false,
            "--anchor-yaw" => o.yaw = val()?.parse().map_err(|_| "--anchor-yaw 非法")?,
            "--ticks" => o.ticks = Some(val()?.split(',').map(|s| s.trim().parse::<f64>().map_err(|_| format!("--ticks 项 `{s}` 非法"))).collect::<Result<_, _>>()?),
            "--client-jar" => o.client_jar = Some(PathBuf::from(val()?)),
            "--no-video" => o.video = false,
            "--no-ground" => o.ground = false,
            "--stage" => o.flat = match val()?.as_str() {
                "platform" => false,
                "flat" => true,
                _ => return Err("--stage 只接受 platform 或 flat".into()),
            },
            "--layer" => {
                o.layer = match val()?.as_str() {
                    "all" => Layer::All,
                    "entities" => Layer::Entities,
                    "particles" => Layer::Particles,
                    v => return Err(format!("--layer 只能是 all/entities/particles，实际 {v}")),
                }
            }
            "--entity-states" => o.entity_states = true,
            s if s.starts_with("--") => return Err(format!("未知选项 {s}")),
            s => pos.push(PathBuf::from(s)),
        }
    }
    if pos.len() != 1 {
        return Err("需要恰好一个交付目录".into());
    }
    o.bundle = pos.remove(0);
    o.out = out.ok_or("缺少 --out")?;
    if !(1..=120).contains(&o.fps) {
        return Err("--fps 需在 1..=120".into());
    }
    Ok(o)
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    let mut s = serde_json::to_string_pretty(v).unwrap();
    s.push('\n');
    std::fs::write(path, s).map_err(|e| format!("{}: {e}", path.display()))
}

/// 默认使用 Tickstage 自有 RGBA 帧。显式提供外部资源时，仅在内存中覆盖对应类型。
#[derive(Default)]
struct ParticleSprites {
    by_kind: HashMap<String, Vec<gpu::Image>>,
    /// 资源可能来自包内、自有贴图或显式提供的本机 ZIP。仅保留逻辑键。
    external: Vec<String>,
    packaged: Vec<String>,
    builtin: Vec<String>,
    missing: Vec<String>,
}

impl ParticleSprites {
    // 供复用本渲染器的桌面端单独加载粒子。
    #[allow(dead_code)]
    fn load(jar: Option<&Path>, kinds: &[String]) -> Result<Self, String> {
        let overlay = fidelity::Overlay::new(&fidelity::OverlayOptions { client_jar: jar, geometry_fallback: false })?;
        Self::load_for_pack(None, &overlay, kinds)
    }

    fn load_for_pack(pack: Option<&Path>, overlay: &fidelity::Overlay, kinds: &[String]) -> Result<Self, String> {
        let mut sprites = Self::default();
        for k in kinds {
            let mut local = false;
            let mut frames = vparticles::pack_sprites(pack,k,|rel| {
                let data=overlay.particle_file(rel)?;
                local |= data.is_some();
                Ok(data)
            })?;
            if frames.is_empty() {
                frames = vparticles::original_sprites(k);
                if frames.is_empty() {
                    sprites.missing.push(k.clone());
                    continue;
                }
                sprites.builtin.push(k.clone());
            } else if local {
                sprites.external.push(k.clone());
            } else {
                sprites.packaged.push(k.clone());
            }
            sprites.by_kind.insert(k.clone(), frames);
        }
        Ok(sprites)
    }

    fn source(&self) -> &'static str {
        match (self.external.is_empty(), self.packaged.is_empty(), self.builtin.is_empty()) {
            (true, true, _) => "tickstage",
            (true, false, true) => "pack",
            (false, true, true) => fidelity::SOURCE_CLIENT_JAR,
            _ => "mixed",
        }
    }
}

/// GPU 资源缓存。物品网格走 studio-render 扩展绘制（逐顶点颜色 + 背面剔除），
/// 光照（方向明暗 × 光照贴图）逐帧算进顶点色。
#[derive(Default)]
struct GpuCache {
    floor: Option<gpu::TextureId>,
    // 一帧内每个连续绘制批次独占一个槽。按峰值复用，不能按模型 ID 覆写仍待提交的顶点色。
    meshes: Vec<gpu::ExtMeshId>,
    scratch: gpu::ExtMeshData,
    textures: HashMap<fx::TextureId, (gpu::TextureId, fx::TextureFrame)>,
    sprites: HashMap<(String, u32), gpu::TextureId>,
}

/// 3×3 部分的逆转置（原版 `PoseStack.Pose.computeNormalMatrix`）作用到法线上并归一化。
fn normal_to_world(m: &fx::Mat4, n: [f32; 3]) -> [f32; 3] {
    let c = m.cols;
    let a = [[c[0][0], c[1][0], c[2][0]], [c[0][1], c[1][1], c[2][1]], [c[0][2], c[1][2], c[2][2]]];
    // 余子式矩阵 = det · M^{-T}
    let cof = |r0: usize, c0: usize| {
        let (r1, r2) = ((r0 + 1) % 3, (r0 + 2) % 3);
        let (c1, c2) = ((c0 + 1) % 3, (c0 + 2) % 3);
        a[r1][c1] * a[r2][c2] - a[r1][c2] * a[r2][c1]
    };
    let det = a[0][0] * cof(0, 0) + a[0][1] * cof(0, 1) + a[0][2] * cof(0, 2);
    let s = if det < 0.0 { -1.0 } else { 1.0 };
    let mut out = [0.0f32; 3];
    for (i, o) in out.iter_mut().enumerate() {
        *o = s * (cof(i, 0) * n[0] + cof(i, 1) * n[1] + cof(i, 2) * n[2]);
    }
    let l = (out[0] * out[0] + out[1] * out[1] + out[2] * out[2]).sqrt();
    if l > 1e-12 {
        out.map(|x| x / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// 只排四边形引用，排序时不搬动顶点。每个实例保留自己的变换、颜色和亮度。
struct ItemQuad<'a> {
    transform: &'a fx::Mat4,
    batch: &'a fx::MeshBatch,
    first: usize,
    color: [f32; 4],
    texture: gpu::TextureId,
    distance_squared: f32,
}

impl ItemQuad<'_> {
    fn append(&self, mesh: &mut gpu::ExtMeshData) {
        let base = mesh.positions.len() as u32;
        for i in self.first..self.first + 4 {
            mesh.push_vertex(self.transform.transform_point(self.batch.positions[i]), self.batch.uvs[i], self.color);
        }
        mesh.push_triangle(base, base + 1, base + 2);
        mesh.push_triangle(base, base + 2, base + 3);
    }
}

impl GpuCache {
    fn items(&mut self, r: &mut gpu::Renderer, ext: &mut gpu::ExtFrame, s: &Scene, frame: &fx::FrameData) -> gpu::Result<usize> {
        let (mut opaque, mut translucent) = (Vec::new(), Vec::new());
        for layer in frame.entities.iter().flat_map(|e| &e.layers) {
            let transform = &layer.model_to_world;
            for draw in &layer.draws {
                let texture = self.texture(r, s.lib, draw.texture, draw.texture_frame)?;
                let batch = layer.batch(draw);
                let lm = s.light.get(draw.block_light, draw.sky_light);
                let [red, green, blue, alpha] = draw.color;
                for (q, &normal) in batch.quad_facings.iter().enumerate() {
                    let k = mclight::entity_shade(normal_to_world(transform, normal));
                    let color = [red * lm[0] * k, green * lm[1] * k, blue * lm[2] * k, alpha];
                    let first = q * 4;
                    let mut quad = ItemQuad { transform, batch, first, color, texture, distance_squared: 0.0 };
                    if draw.material == fx::Material::Translucent {
                        let center = fx::math::lerp3(batch.positions[first], batch.positions[first + 2], 0.5);
                        let delta = fx::math::sub(transform.transform_point(center), s.camera.position);
                        quad.distance_squared = fx::math::dot(delta, delta);
                        translucent.push(quad);
                    } else {
                        opaque.push(quad);
                    }
                }
            }
        }
        // 透视视图按四边形中心到相机的距离稳定排序。跨模型、跨纹理保持顺序，只合并连续同材质段。
        translucent.sort_by(|a, b| b.distance_squared.total_cmp(&a.distance_squared));
        for quads in [&opaque, &translucent] {
            for run in quads.chunk_by(|a, b| a.texture == b.texture) {
                self.scratch.clear();
                for q in run {
                    q.append(&mut self.scratch);
                }
                let mesh = if let Some(&id) = self.meshes.get(ext.draws.len()) {
                    r.update_ext_mesh(id, &self.scratch)?;
                    id
                } else {
                    let id = r.create_ext_mesh(&self.scratch)?;
                    self.meshes.push(id);
                    id
                };
                let material = item_material(run[0].batch.material, s.cull);
                ext.draws.push(gpu::ExtDraw::new(mesh, gpu::Mat4::IDENTITY, material).with_texture(run[0].texture));
            }
        }
        Ok(2 * (opaque.len() + translucent.len()))
    }

    fn texture(&mut self, r: &mut gpu::Renderer, lib: &fx::AssetLibrary, id: fx::TextureId, frame: fx::TextureFrame) -> gpu::Result<gpu::TextureId> {
        let asset = lib.texture(id);
        match self.textures.get_mut(&id) {
            Some((gid, cur)) => {
                if *cur != frame {
                    r.update_texture(*gid, &asset.rgba(frame))?;
                    *cur = frame;
                }
                Ok(*gid)
            }
            None => {
                let gid = r.create_mipped_texture(asset.width, asset.height, &asset.rgba(frame))?;
                self.textures.insert(id, (gid, frame));
                Ok(gid)
            }
        }
    }

    fn sprite(&mut self, r: &mut gpu::Renderer, sprites: &ParticleSprites, kind: &str, i: u32) -> gpu::Result<Option<gpu::TextureId>> {
        let Some(list) = sprites.by_kind.get(kind) else { return Ok(None) };
        let key = (kind.to_string(), i);
        if let Some(t) = self.sprites.get(&key) {
            return Ok(Some(*t));
        }
        let t = r.create_texture_from_image(&list[i as usize % list.len()])?;
        self.sprites.insert(key, t);
        Ok(Some(t))
    }

    fn clear(&mut self, r: &mut gpu::Renderer) {
        if let Some(id) = self.floor.take() { let _ = r.remove_texture(id); }
        for id in self.meshes.drain(..) {
            let _ = r.remove_ext_mesh(id);
        }
        for (_, (id, _)) in self.textures.drain() {
            let _ = r.remove_texture(id);
        }
        for (_, id) in self.sprites.drain() {
            let _ = r.remove_texture(id);
        }
    }
}

/// 原版物品渲染类型 `item_entity_translucent_cull`：剔除背面、写深度；镂空批次按不透明 cutout 画。
/// 光照已在顶点色里，材质一律不再受渲染器自带的方向光影响。
fn item_material(m: fx::Material, cull: bool) -> gpu::ExtMaterial {
    let cull = if cull { gpu::CullMode::Back } else { gpu::CullMode::None };
    match m {
        fx::Material::Cutout => gpu::ExtMaterial::opaque().with_cull(cull).with_shading(gpu::Shading::Unlit),
        fx::Material::Translucent => gpu::ExtMaterial::alpha().with_cull(cull).with_depth(true, true).with_alpha_cutoff(0.1).with_coverage_filter(),
    }
}

struct Scene<'a> {
    lib: &'a fx::AssetLibrary,
    tl: &'a fx::Timeline,
    sim: &'a ParticleSim,
    sprites: &'a ParticleSprites,
    camera: gpu::Camera,
    backdrop: Option<&'a Backdrop>,
    light: LightTable,
    cull: bool,
    layer: Layer,
}

#[derive(Default, Clone)]
struct FrameStats {
    entities: usize,
    triangles: usize,
    particles: usize,
    states: Vec<Value>,
}

/// `t = None`：只画环境与地面（同机位背景，供对照脚本做背景相减）。
fn render_at(r: &mut gpu::Renderer, cache: &mut GpuCache, s: &Scene, t: Option<f64>) -> gpu::Result<(gpu::Image, FrameStats)> {
    let mut frame = gpu::Frame::new(s.camera);
    if let Some(stage) = s.backdrop {
        stage.draw(r, cache, &mut frame, &s.light)?;
    } else {
        // 独立材质测试的无环境底色。
        frame.environment = gpu::Environment { sky_zenith: [0.; 3], sky_horizon: [0.; 3], sky_ground: [0.; 3], ..Default::default() };
    }
    let mut ext = gpu::ExtFrame::new();
    let mut st = FrameStats::default();
    let Some(t) = t else { return Ok((r.render_ext(&frame, &ext)?, st)) };
    let data = s.tl.sample(s.lib, fx::TickTime::from_ticks(t));
    st.entities = data.entities.len();
    st.states = data
        .entities
        .iter()
        .map(|e| json!({ "id": e.id, "itemModel": e.item_model, "translation": e.transformation.translation.map(|v| fidelity_num(v as f64)), "scale": e.transformation.scale.map(|v| fidelity_num(v as f64)) }))
        .collect();
    if s.layer != Layer::Particles {
        st.triangles = cache.items(r, &mut ext, s, &data)?;
    }
    let quads = if s.layer == Layer::Entities {
        Vec::new()
    } else {
        s.sim.render_quads(t, &s.light, 15, |k| s.sprites.by_kind.get(k).map_or(0, |v| v.len() as u32))
    };
    st.particles = quads.len();
    for q in quads {
        let kind = &s.sim.kinds[q.kind as usize];
        let texture = match q.sprite_index {
            Some(i) => cache.sprite(r, s.sprites, kind, i)?,
            None => None,
        };
        frame.particles.push(gpu::Particle {
            position: q.position,
            size: q.size,
            color: q.color,
            texture,
            blend: gpu::ParticleBlend::TranslucentCutout,
            ..Default::default()
        });
    }
    Ok((r.render_ext(&frame, &ext)?, st))
}

/// 场地随交付物载入一次。纹理只保留在内存和当前 GPU 缓存里。
struct Backdrop {
    atmosphere: gpu::Atmosphere,
    ground: bool,
    flat: bool,
    tile: Option<gpu::Image>,
    source: &'static str,
}

impl Backdrop {
    fn load(root: &Path, overlay: &fidelity::Overlay, light: LightEnv, ground: bool, flat: bool) -> Result<Self, String> {
        use fx::pack::{AssetFallback, AssetKind};
        let mut atmosphere = gpu::Atmosphere::new(light.daylight(), 0., light.time_of_day);
        if flat { atmosphere.cloud_y = None; }
        let mut stage = Self { atmosphere, ground, flat, tile: None, source: if ground { "tickstage" } else { "none" } };
        if ground {
            let block = if flat { "stone_bricks" } else { "deepslate_bricks" };
            let id = fx::ResourceLocation::parse(&format!("minecraft:block/{block}"))?;
            let rel = format!("assets/minecraft/textures/block/{block}.png");
            let (png, source) = match std::fs::read(root.join(&rel)) {
                Ok(bytes) => (Some(bytes), "pack"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    (overlay.read(AssetKind::Texture, &id).map_err(|e| e.to_string())?, fidelity::SOURCE_CLIENT_JAR)
                }
                Err(e) => return Err(format!("{rel}: {e}")),
            };
            if let Some(bytes) = png {
                let tile = gpu::Image::read_png(&bytes[..]).map_err(|e| format!("{rel}: {e}"))?;
                if tile.width != tile.height {
                    return Err(format!("{rel}: 场地方块需要正方形贴图"));
                }
                stage.tile = Some(tile);
                stage.source = source;
            }
        }
        Ok(stage)
    }

    fn extent(&self) -> f32 {
        if self.flat { 128. } else { 15.5 }
    }

    fn stone(&self) -> [f32; 3] {
        if self.flat { [0.48; 3] } else { [0.26 + self.atmosphere.daylight * 0.018; 3] }
    }

    fn draw(&self, r: &mut gpu::Renderer, cache: &mut GpuCache, frame: &mut gpu::Frame, light: &LightTable) -> gpu::Result<()> {
        frame.atmosphere = Some(self.atmosphere);
        frame.environment = self.atmosphere.environment(light.get(0, 15));
        if self.ground {
            let mut floor = gpu::masonry(self.extent(), 0., self.stone());
            if self.flat { floor.surface = gpu::Surface::StoneBricks; }
            if let Some(tile) = &self.tile {
                let texture = match cache.floor {
                    Some(id) => id,
                    None => {
                        let id = r.create_mipped_texture(tile.width, tile.height, &tile.data)?;
                        cache.floor = Some(id);
                        id
                    }
                };
                floor = floor.with_texture(texture).with_color([1.; 4]).with_surface(gpu::Surface::Tiled);
            }
            frame.cubes.push(floor);
        }
        Ok(())
    }
}

/// 3×5 点阵数字与少量字母，用于条带上的 tick 标签。
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        't' => [2, 7, 2, 2, 3],
        '=' => [0, 7, 0, 7, 0],
        '.' => [0, 0, 0, 0, 2],
        _ => [0; 5],
    }
}

fn draw_text(img: &mut gpu::Image, x0: u32, y0: u32, s: &str, scale: u32) {
    let mut x = x0;
    for c in s.chars() {
        let g = glyph(c);
        for (row, bits) in g.iter().enumerate() {
            for col in 0..3 {
                if bits & (4 >> col) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let (px, py) = (x + col * scale + dx, y0 + row as u32 * scale + dy);
                            if px < img.width && py < img.height {
                                let i = ((py * img.width + px) * 4) as usize;
                                img.data[i..i + 4].copy_from_slice(&[255, 230, 120, 255]);
                            }
                        }
                    }
                }
            }
        }
        x += 4 * scale;
    }
}

/// 2 列条带，每格缩小一半（2×2 平均）。
fn contact_sheet(frames: &[(f64, gpu::Image)]) -> gpu::Image {
    let (w, h) = (frames[0].1.width / 2, frames[0].1.height / 2);
    let cols = 2u32;
    let rows = (frames.len() as u32).div_ceil(cols);
    let mut out = gpu::Image::new(w * cols, h * rows);
    for (i, (t, img)) in frames.iter().enumerate() {
        let (ox, oy) = ((i as u32 % cols) * w, (i as u32 / cols) * h);
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let p = img.pixel(x * 2 + dx, y * 2 + dy).unwrap_or([0; 4]);
                    for (a, v) in acc.iter_mut().zip(p) {
                        *a += v as u32;
                    }
                }
                let o = (((oy + y) * out.width + ox + x) * 4) as usize;
                for (d, a) in out.data[o..o + 4].iter_mut().zip(acc) {
                    *d = (a / 4) as u8;
                }
            }
        }
        draw_text(&mut out, ox + 8, oy + 8, &format!("t={}", fmt_tick(*t)), 4);
    }
    out
}

fn fmt_tick(t: f64) -> String {
    if t.fract() == 0.0 {
        format!("{}", t as i64)
    } else {
        format!("{t:.1}")
    }
}

fn diag_json(d: &fx::Diagnostic) -> Value {
    serde_json::to_value(d).unwrap_or(Value::Null)
}

/// 已解析模型的摘要：证明预览用的是真实几何（批次、三角形、纹理、镂空），而不是包围盒色块。
fn model_summary(lib: &mut fx::AssetLibrary, ids: &[String]) -> Value {
    let mut out = serde_json::Map::new();
    for id in ids {
        let item = lib.item(id);
        let mut layers = Vec::new();
        for l in &item.layers {
            let m = &l.model;
            let mut textures = BTreeMap::new();
            let mut tris = 0;
            for b in &m.batches {
                tris += b.indices.len() / 3;
                let t = lib.texture(b.texture);
                let opaque = t.frames.first().map(|f| f.chunks(4).filter(|p| p[3] >= 26).count()).unwrap_or(0);
                let total = (t.width * t.height).max(1) as usize;
                textures.insert(
                    t.id.to_string(),
                    json!({ "size": [t.width, t.height], "alpha": format!("{:?}", t.alpha), "coverage": fidelity_num(opaque as f64 / total as f64), "missing": t.missing }),
                );
            }
            layers.push(json!({
                "model": m.id.to_string(),
                "missing": m.missing,
                "batches": m.batches.len(),
                "triangles": tris,
                "bounds": m.bounds.map(|(a, b)| json!([a, b])),
                "textures": textures,
            }));
        }
        out.insert(id.clone(), json!({ "missing": item.missing, "layers": layers }));
    }
    Value::Object(out)
}

fn fidelity_num(x: f64) -> Value {
    studio_delivery::jsonv::num(x)
}

/// 全时段（每 2 tick 采样）模型包围盒 → 机位：从 +Z（锚点前方）方向、仰角 22° 看向中心，距离让包围球占画面约 70%。
fn auto_camera(tl: &fx::Timeline, lib: &fx::AssetLibrary, fov: f32, size: (u32, u32)) -> ([f32; 3], [f32; 3]) {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    let mut t = 0;
    while t <= tl.duration_ticks() {
        if let Some((a, b)) = tl.sample(lib, fx::TickTime { tick: t, frac: 0.0 }).world_bounds() {
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        t += 2;
    }
    if !lo[0].is_finite() {
        return ([0.0, 3.0, 8.0], [0.0, 1.0, 0.0]);
    }
    let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) * 0.5);
    let r = (0..3).map(|k| (hi[k] - lo[k]) * 0.5).map(|h| h * h).sum::<f32>().sqrt().max(0.5);
    let half = (fov.to_radians() * 0.5).tan() * (size.0.min(size.1) as f32 / size.1 as f32);
    let d = r / (half * 0.7);
    let el = 22f32.to_radians();
    ([c[0], c[1] + d * el.sin(), c[2] + d * el.cos()], c)
}

fn default_ticks(duration: u32) -> Vec<f64> {
    let d = duration as f64;
    [0.06, 0.3, 0.45, 0.62, 0.8, 0.94].iter().map(|f| (d * f).round()).collect()
}

struct EffectResult {
    report: Value,
    valid: bool,
}

fn process_effect(o: &Opts, ob: &fidelity::OpenedBundle, resources: &fidelity::Overlay, eff: &fidelity::Effect, gpu_state: &mut Option<gpu::Renderer>) -> Result<EffectResult, String> {
    let edir = o.out.join(&eff.id);
    std::fs::create_dir_all(&edir).map_err(|e| e.to_string())?;
    let layers = fidelity::layers_from_playback(&eff.fxp, AnchorOpts { yaw: o.yaw });
    let mut timeline = layers.timeline.clone();
    timeline["pack"] = json!("../pack");
    let tl_path = edir.join("itemfx.timeline.json");

    let particles_doc = json!({
        "format": fidelity::PARTICLES_FORMAT,
        "formatVersion": 1,
        "coordinates": "锚点在原点、Y 向上、方块单位；已含挂实体时服务端估算的平移与 followYaw 旋转",
        "durationTicks": layers.duration,
        "events": layers.particles,
    });
    write_json(&edir.join("particles.json"), &particles_doc)?;

    // 每个效果单独记录实际读取的资源，避免整包的引用污染单效果报告。
    let resources = resources.for_effect();
    let mut lib = fx::AssetLibrary::open_with_fallback(&ob.pack_dir, resources.clone()).map_err(|d| d.to_string())?;
    let spec = serde_json::from_value(timeline.clone()).map_err(|e| e.to_string())?;
    let mut tl = fx::Timeline::compile(&spec, &mut lib).map_err(|ds| ds.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("; "))?;
    let light_env = LightEnv::overworld(o.time_of_day, o.gamma);
    let light = light_env.table();
    let backdrop = Backdrop::load(&ob.pack_dir, &resources, light_env, o.ground && !o.layers_only, o.flat)?;
    // 当前 CLI 按 timeOfDay 使用彩色光照贴图，另保留旧查看器兼容的标量。
    tl.daylight = cli_daylight(&light);
    let models: Vec<String> = eff.fxp["models"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
    let model_info = model_summary(&mut lib, &models);
    let lib_diags: Vec<Value> = lib.diagnostics().iter().map(diag_json).collect();
    let tl_diags: Vec<Value> = tl.diagnostics().iter().map(diag_json).collect();
    let valid = !lib.diagnostics().iter().chain(tl.diagnostics()).any(|d| d.severity == fx::Severity::Error);

    let sim = ParticleSim::with_options(&layers.particles, &SimOptions { ground: o.ground.then_some(0.0), seed: o.particle_seed });
    let mut notes: Vec<Note> = layers.notes.clone();
    let generic: Vec<&String> = sim.kinds.iter().filter(|k| !vparticles::MODELED.contains(&k.as_str())).collect();
    if !generic.is_empty() {
        notes.push(Note { kind: "approximated", code: "particle_generic".into(), message: format!("这些粒子只用通用参数近似：{generic:?}") });
    }
    let sprites = ParticleSprites::load_for_pack(Some(&ob.pack_dir), &resources, &sim.kinds)?;
    let overlay = resources.records();
    let uses_local = overlay.iter().any(|r| r["source"] == fidelity::SOURCE_CLIENT_JAR);
    let approximate = overlay.iter().any(|r| r["approximate"] == true);
    let display_stub = overlay.iter().any(|r| r["source"] == fidelity::SOURCE_DISPLAY_STUB);
    let faithful = valid && !approximate;
    let replay = json!({
        "requiresClientJar": uses_local,
        "requiresGeometryFallback": approximate,
        "requiresDisplayStub": display_stub,
        "overlayIncluded": false,
        "missingModelResources": !valid,
    });
    timeline["meta"]["replay"] = replay.clone();
    write_json(&tl_path, &timeline)?;
    let jar_mode = if o.client_jar.is_some() { "with-jar" } else { "no-jar" };
    if !sprites.builtin.is_empty() {
        notes.push(Note {
            kind: "approximated",
            code: "particle_sprite".into(),
            message: format!("以下粒子使用 Tickstage 自有贴图，轮廓、颜色和消散动画为近似效果：{:?}", sprites.builtin),
        });
    }
    if !sprites.missing.is_empty() {
        notes.push(Note {
            kind: "approximated",
            code: "particle_sprite_missing".into(),
            message: format!("未支持的粒子没有贴图，用纯色方块显示：{:?}", sprites.missing),
        });
    }
    if !overlay.is_empty() {
        notes.push(Note {
            kind: "supplemented",
            code: "vanilla_overlay".into(),
            message: "包外资源只在内存中解析，pack/ 只含交付包文件。实际使用记录见 resourcePack.vanillaOverlay。".into(),
        });
    }
    if uses_local {
        notes.push(Note {
            kind: "local_only",
            code: "local_resources".into(),
            message: "本次预览使用本机资源，仅供本机查看。这些资源不可再分发，也未写入场景或资源包。重放需向 studio-fx-preview 再次提供相同的 --client-jar。".into(),
        });
    }
    if approximate {
        notes.push(Note {
            kind: "approximated",
            code: "geometry_fallback".into(),
            message: "部分父模型使用 Tickstage 算法几何近似。重放需使用支持该回退的预览器，不能据此确认原版一致性。".into(),
        });
    }
    if display_stub {
        notes.push(Note {
            kind: "replay",
            code: "display_stub".into(),
            message: "block/block 仅补充空的 display 变换，适用于本次 itemDisplay=none。重放需要支持该处理的预览器。".into(),
        });
    }
    if !valid {
        notes.push(Note {
            kind: "not_rendered",
            code: "incomplete_models".into(),
            message: "模型资源或时间线有错误，画面可能包含占位。请检查 diagnostics。".into(),
        });
    }
    let fixed_notes = [
        ("approximated", "lighting", "物品与粒子按原版 1.21.11 光照贴图（lightmap.fsh + 主世界天空光关键帧，方块光闪烁取均值）和实体两盏方向光着色；未设 brightness 的实体按露天位置（方块光 0、天空光 15）。晴空、云、星点和砖台按场景生成，未模拟天气与周围建筑"),
        ("approximated", "translucent_sort", "半透明物品按四边形中心到相机的距离从远到近绘制，alpha < 0.1 丢弃。镂空批次先写深度，交叉面和共面重叠仍可能有差异"),
        ("approximated", "particle_collision", "hasPhysics 粒子只与预览地面平面（y = 0）碰撞，不与其他方块碰撞；--no-ground 时不碰撞"),
        ("approximated", "particle_layer", "原版 OPAQUE 层粒子（dust、flame 等）按 alpha 混合绘制，贴图半透明像素与原版 cutout 略有差异"),
        ("approximated", "timing", "按服务端 tick 即时到达客户端计算，未模拟网络延迟与客户端插值起点相差的 0~1 tick"),
        ("approximated", "camera", "相机由调用方给定或按包围盒自动取景，不是游戏内机位的测量值"),
    ];
    for (k, c, m) in fixed_notes {
        notes.push(Note { kind: k, code: c.into(), message: m.into() });
    }
    if !o.cull {
        notes.push(Note { kind: "approximated", code: "no_cull".into(), message: "诊断模式 --no-cull：物品未做背面剔除（原版剔除）".into() });
    }

    let ticks = o.ticks.clone().unwrap_or_else(|| default_ticks(layers.duration));
    let (eye, target, auto_cam) = match (o.eye, o.target) {
        (Some(e), Some(t)) => (e, t, false),
        (e, t) => {
            let (ae, at) = auto_camera(&tl, &lib, o.fov, o.size);
            (e.unwrap_or(ae), t.unwrap_or(at), true)
        }
    };
    let end_tick = (layers.duration as f64).max(sim.end_tick()).ceil();
    let mut frames_out = Vec::new();
    let mut video = Value::Null;
    if !o.layers_only {
        if gpu_state.is_none() {
            let cfg = gpu::RendererConfig { width: o.size.0, height: o.size.1, ..Default::default() };
            *gpu_state = Some(gpu::Renderer::new(cfg).map_err(|e| format!("GPU: {e}"))?);
        }
        let r = gpu_state.as_mut().unwrap();
        let mut camera = gpu::Camera::look_at(eye, target, o.fov);
        camera.far = 200.0;
        let scene = Scene {
            lib: &lib,
            tl: &tl,
            sim: &sim,
            sprites: &sprites,
            camera,
            backdrop: Some(&backdrop),
            light,
            cull: o.cull,
            layer: o.layer,
        };
        let mut cache = GpuCache::default();
        let fdir = edir.join("frames");
        std::fs::create_dir_all(&fdir).map_err(|e| e.to_string())?;
        let (bg, _) = render_at(r, &mut cache, &scene, None).map_err(|e| e.to_string())?;
        bg.save_png(fdir.join("background.png")).map_err(|e| e.to_string())?;
        let mut stills = Vec::new();
        for &t in &ticks {
            let (img, st) = render_at(r, &mut cache, &scene, Some(t)).map_err(|e| e.to_string())?;
            let name = format!("tick_{}.png", fmt_tick(t).replace('.', "_"));
            img.save_png(fdir.join(&name)).map_err(|e| e.to_string())?;
            let mut fr = json!({ "tick": t, "file": format!("frames/{name}"), "entities": st.entities, "triangles": st.triangles, "particles": st.particles });
            if o.entity_states {
                fr["entityStates"] = Value::Array(st.states);
            }
            frames_out.push(fr);
            stills.push((t, img));
        }
        if !stills.is_empty() {
            contact_sheet(&stills).save_png(edir.join("sheet.png")).map_err(|e| e.to_string())?;
        }
        if o.video {
            let path = edir.join("preview.mp4");
            let n = (end_tick * o.fps as f64 / 20.0).ceil() as u64;
            let mut enc = gpu::VideoEncoder::create(&path, o.size.0, o.size.1, &gpu::VideoOptions { fps: o.fps, ..Default::default() }).map_err(|e| e.to_string())?;
            for i in 0..=n {
                let t = i as f64 * 20.0 / o.fps as f64;
                let (img, _) = render_at(r, &mut cache, &scene, Some(t)).map_err(|e| e.to_string())?;
                enc.write_frame(&img).map_err(|e| e.to_string())?;
            }
            let info = enc.finish().map_err(|e| e.to_string())?;
            video = json!({ "file": "preview.mp4", "frames": info.frames, "fps": info.fps, "seconds": fidelity_num(info.frames as f64 / info.fps as f64), "codec": format!("{:?}", info.codec), "coversTicks": [0, end_tick] });
        }
        cache.clear(r);
    }

    let layers_doc = json!({
        "format": fidelity::LAYERS_FORMAT,
        "replay": replay,
        "formatVersion": 1,
        "effect": { "namespace": eff.namespace, "id": eff.id, "version": eff.version, "playback": eff.playback_path, "playbackSha256": eff.playback_sha256 },
        "resourcePack": { "dir": "../pack", "sha256": ob.manifest["resourcePack"]["sha256"], "sha1": ob.manifest["resourcePack"]["sha1"] },
        "durationTicks": layers.duration,
        "anchor": { "position": [0, 0, 0], "yaw": o.yaw, "followYaw": eff.fxp["anchor"]["followYaw"] },
        "layers": [
            { "kind": "item-fx", "timeline": "itemfx.timeline.json", "pack": "../pack", "spec": "docs/item-fx.md §4（Timeline::load_spec 直接读取）" },
            { "kind": "vanilla-particles", "events": "particles.json", "model": "studio_delivery::vparticles（1.21.11 客户端构造参数）" }
        ],
        "sounds": layers.sounds,
        "notes": notes,
    });
    write_json(&edir.join("layers.json"), &layers_doc)?;
    let mut scene = cli_scene(eff, &layers, &tl, o, eye, target, jar_mode, &notes, &backdrop, &sprites);
    scene["meta"]["replay"] = replay.clone();
    write_json(&edir.join("scene.cli.json"), &scene)?;

    let light_doc = json!({
        "model": "minecraft 1.21.11 lightmap.fsh + 实体两盏方向光（mclight）",
        "timeOfDay": light_env.time_of_day,
        "groundTexture": backdrop.source,
        "stage": if o.flat { "overworld-flat-stone-bricks-v1" } else { "platform" },
        "gamma": light_env.gamma,
        "skyLightColor": light_env.sky_light_color.map(|x| fidelity_num(x as f64)),
        "skyFactor": fidelity_num(light_env.sky_factor as f64),
        "openSky": light.get(0, 15).map(|x| fidelity_num(x as f64)),
        "fullBright": light.get(15, 15).map(|x| fidelity_num(x as f64)),
    });
    let sprite_frames: BTreeMap<_, _> = sprites.by_kind.iter().map(|(k, v)| (k, v.len())).collect();
    let report = json!({
        "format": "studio-fx-target-preview-report",
        "formatVersion": 2,
        "bundle": o.bundle.file_name().unwrap_or_default().to_string_lossy(),
        "effect": format!("{}:{}@{}", eff.namespace, eff.id, eff.version),
        "faithfulModels": faithful,
        "usesLocalResources": uses_local,
        "replay": replay,
        "verify": { "ok": true, "summary": ob.verify_summary },
        "resourcePack": { "extractedTo": "pack", "files": ob.pack_files, "sha256": ob.manifest["resourcePack"]["sha256"], "vanillaOverlay": overlay },
        "models": model_info,
        "diagnostics": { "assets": lib_diags, "timeline": tl_diags },
        "clientJar": { "mode": jar_mode, "path": null, "spritesLoaded": sprites.external, "spritesMissing": sprites.missing },
        "particles": { "events": layers.particles.len(), "instances": sim.tracks.len(), "kinds": sim.kinds, "seed": o.particle_seed, "ground": o.ground.then_some(0.0), "landed": sim.tracks.iter().filter(|t| t.landed).count(), "sprites": sprites.source(), "packSprites": sprites.packaged, "builtinSprites": sprites.builtin, "spriteFrames": sprite_frames },
        "lighting": light_doc,
        "cull": if o.cull { "back" } else { "none" },
        "sounds": layers.sounds.len(),
        "notes": layers_doc["notes"],
        "render": if o.layers_only { Value::Null } else { json!({
            "size": [o.size.0, o.size.1],
            "camera": { "eye": eye, "target": target, "fovY": o.fov, "auto": auto_cam, "note": "自动取景或手动给定，均不是游戏内机位的测量值" },
            "time": light_env.time_of_day,
            "background": "frames/background.png",
            "frames": frames_out,
            "sheet": "sheet.png",
            "video": video,
        }) },
    });
    let mut report = report;
    if o.layer != Layer::All && report["render"].is_object() {
        report["render"]["layer"] = json!(o.layer.name());
    }
    write_json(&edir.join("report.json"), &report)?;
    Ok(EffectResult { report, valid })
}

/// item-fx 标量亮度 `light_factor(0, 15, d)` 等于露天光照贴图三通道平均时的 d（二分）。
fn cli_daylight(light: &LightTable) -> f32 {
    let c = light.get(0, 15);
    let goal = (c[0] + c[1] + c[2]) / 3.0;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        let mid = (lo + hi) * 0.5;
        if fx::timeline::light_factor(0, 15, mid) < goal {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// CLI 场景共享光照和粒子事件；回退项写入 meta.warnings。
#[allow(clippy::too_many_arguments)]
fn cli_scene(eff: &fidelity::Effect, layers: &fidelity::Layers, tl: &fx::Timeline, o: &Opts, eye: [f32; 3], target: [f32; 3], jar_mode: &str, notes: &[Note], backdrop: &Backdrop, sprites:&ParticleSprites) -> Value {
    let sun = LightEnv::overworld(o.time_of_day, o.gamma);
    let sky = gpu::Atmosphere::new(sun.daylight(), 0., sun.time_of_day).environment(sun.lightmap(0,15)).sky_zenith;
    let ground = backdrop.stone();
    let mut warnings: Vec<Value> = notes
        .iter()
        .filter(|n| n.kind != "supplemented")
        .map(|n| json!({ "code": n.code, "kind": n.kind, "message": n.message }))
        .collect();
    if !sprites.builtin.is_empty() || !sprites.external.is_empty() {
        warnings.push(json!({
            "code": "cli_builtin_particles", "kind": "approximated",
            "message": "独立场景优先读取作者包内完整粒子帧，缺失时使用自有序列。本机补充资源不会写入场景",
        }));
    }
    if !layers.sounds.is_empty() {
        warnings.push(json!({ "code": "sounds_not_rendered", "kind": "not_rendered", "message": format!("{} 个声音事件不渲染（layers.json 列出）", layers.sounds.len()) }));
    }
    let mut x_layers = vec![json!({ "kind": "item-fx", "id": eff.id, "pack": "../pack", "timeline": "itemfx.timeline.json", "daylight": tl.daylight })];
    if backdrop.source == "pack" {
        x_layers[0]["groundTexture"] = json!(if o.flat {"minecraft:block/stone_bricks"} else {"minecraft:block/deepslate_bricks"});
    }
    if !layers.particles.is_empty() {
        x_layers.push(json!({
            "kind": "vanilla-particles",
            "id": format!("{}-particles", eff.id),
            "events": "particles.json",
            "seed": o.particle_seed,
        }));
        if !sprites.packaged.is_empty() { x_layers[1]["pack"]=json!("../pack"); }
    }
    json!({
        "version": 1,
        "id": format!("{}-target", eff.id),
        "seed": 1,
        "durationTicks": layers.duration,
        "camera": { "eye": eye, "target": target, "fov": o.fov },
        "environment": { "sky": sky, "ground": ground, "timeOfDay": o.time_of_day, "gamma": o.gamma,
                         "groundMaterial": if o.flat {"stone_bricks"} else {"deepslate_bricks"},
                         "groundHalfExtent": if o.ground {backdrop.extent()} else {0.}, "clouds": !o.flat },
        "blocks": [],
        "emitters": [],
        "displays": [],
        "x-layers": x_layers,
        "meta": {
            "generatedBy": "studio-fx-preview（由交付目录生成）",
            "clientJar": jar_mode,
            "particleEvents": layers.particles.len(),
            "notWired": { "sounds": layers.sounds.len() },
            "warnings": warnings,
        },
    })
}

fn run(o: &Opts) -> Result<bool, (u8, String)> {
    if let Some(path) = &o.client_jar {
        let local = path.canonicalize().map_err(|e| (3, format!("无法读取本机资源 ZIP：{e}")))?;
        if o.out.canonicalize().is_ok_and(|out| local.starts_with(out)) {
            return Err((3, "本机资源 ZIP 必须位于预览输出目录之外".into()));
        }
    }
    fidelity::prepare_out(&o.out).map_err(|e| (3, e))?;
    let ob = match fidelity::open_bundle(&o.bundle, &o.out) {
        Ok(b) => b,
        Err((iss, _)) => {
            let v = json!({ "ok": false, "stage": "verify", "errors": iss.errors, "warnings": iss.warnings });
            if !iss.errors.iter().any(|e| e.code == "existing_pack") {
                let _ = write_json(&o.out.join("report.json"), &v);
            }
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
            return Ok(false);
        }
    };
    // 不让失败或被中断的重渲染沿用上一次的成功状态。
    write_json(&o.out.join("report.json"), &json!({"ok":false,"stage":"preview","incomplete":true})).map_err(|e| (3, e))?;
    let resources = fidelity::Overlay::new(&fidelity::OverlayOptions { client_jar: o.client_jar.as_deref(), geometry_fallback: true })
        .map_err(|e| (3, e))?;
    let mut overlay = BTreeMap::new();
    let mut renderer = None;
    let mut all_ok = true;
    let mut summary = Vec::new();
    let mut matched = false;
    for eff in &ob.effects {
        if o.effect.as_deref().is_some_and(|id| id != eff.id) {
            continue;
        }
        matched = true;
        let r = process_effect(o, &ob, &resources, eff, &mut renderer).map_err(|e| (3, format!("{}: {e}", eff.id)))?;
        all_ok &= r.valid;
        for record in r.report["resourcePack"]["vanillaOverlay"].as_array().into_iter().flatten() {
            overlay.insert(record["file"].as_str().unwrap().to_owned(), record.clone());
        }
        summary.push(json!({
            "effect": r.report["effect"],
            "faithfulModels": r.report["faithfulModels"],
            "usesLocalResources": r.report["usesLocalResources"],
            "replay": r.report["replay"],
            "dir": eff.id,
            "errors": r.report["diagnostics"]["assets"].as_array().map(|a| a.iter().filter(|d| d["severity"] == "error").count()),
            "frames": r.report["render"]["frames"].as_array().map(|a| a.len()),
            "video": r.report["render"]["video"]["file"],
        }));
    }
    if !matched {
        return Err((2, format!("交付目录中没有特效 {:?}", o.effect)));
    }
    let v = json!({
        "ok": all_ok,
        "bundle": o.bundle.file_name().unwrap_or_default().to_string_lossy(),
        "warnings": ob.warnings.warnings,
        "usesLocalResources": summary.iter().any(|v| v["usesLocalResources"] == true),
        "pack": { "dir": "pack", "files": ob.pack_files, "vanillaOverlay": overlay.into_values().collect::<Vec<_>>() },
        "effects": summary,
        "renderer": renderer.as_ref().map(|r| r.adapter_summary()),
    });
    write_json(&o.out.join("report.json"), &v).map_err(|e| (3, e))?;
    println!("{}", serde_json::to_string_pretty(&v).unwrap());
    Ok(all_ok)
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!("{USAGE}");
        return ExitCode::from(if raw.is_empty() { 2 } else { 0 });
    }
    let o = match parse(&raw) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&o) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err((code, e)) => {
            eprintln!("{e}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
fn test_dir(tag: &str) -> PathBuf {
    let target = std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().to_owned();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    target.join("layer-tests").join(format!("{tag}-{}-{stamp}", std::process::id()))
}

/// 剔除不变量（需要 GPU）：封闭体剔除前后一致；单面片背面不可见；零厚度双面（正反两套三角形）与
/// item/generated 两侧可见；镂空（alpha < 0.1）透出背景。无 GPU 时设 `STUDIO_SKIP_GPU_TESTS=1` 跳过。
#[cfg(test)]
mod cull_tests {
    use super::*;

    const S: u32 = 64;

    fn renderer() -> Option<gpu::Renderer> {
        if std::env::var_os("STUDIO_SKIP_GPU_TESTS").is_some() {
            eprintln!("STUDIO_SKIP_GPU_TESTS：跳过 GPU 剔除测试");
            return None;
        }
        Some(gpu::Renderer::new(gpu::RendererConfig { width: S, height: S, ..Default::default() }).expect("GPU 不可用（可设 STUDIO_SKIP_GPU_TESTS=1 跳过）"))
    }

    /// 逆时针（从正面看）四边形 a b c d。
    fn quad(m: &mut gpu::ExtMeshData, q: [[f32; 3]; 4]) {
        let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let i: Vec<u32> = (0..4).map(|k| m.push_vertex(q[k], uv[k], [1.0, 0.1, 0.1, 1.0])).collect();
        m.push_triangle(i[0], i[1], i[2]);
        m.push_triangle(i[0], i[2], i[3]);
    }

    fn front_quad() -> [[f32; 3]; 4] {
        [[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.5, 0.5, 0.0], [-0.5, 0.5, 0.0]]
    }

    fn reversed(q: [[f32; 3]; 4]) -> [[f32; 3]; 4] {
        [q[0], q[3], q[2], q[1]]
    }

    fn render(r: &mut gpu::Renderer, mesh: &gpu::ExtMeshData, tex: Option<gpu::TextureId>, mat: gpu::ExtMaterial, eye: [f32; 3]) -> gpu::Image {
        let id = r.create_ext_mesh(mesh).unwrap();
        let frame = gpu::Frame::new(gpu::Camera::look_at(eye, [0.0, 0.0, 0.0], 50.0));
        let mut ext = gpu::ExtFrame::new();
        let mut d = gpu::ExtDraw::new(id, gpu::Mat4::IDENTITY, mat);
        if let Some(t) = tex {
            d = d.with_texture(t);
        }
        ext.draws.push(d);
        let img = r.render_ext(&frame, &ext).unwrap();
        r.remove_ext_mesh(id).unwrap();
        img
    }

    fn px(img: &gpu::Image, x: u32, y: u32) -> [u8; 3] {
        let o = ((y * img.width + x) * 4) as usize;
        [img.data[o], img.data[o + 1], img.data[o + 2]]
    }

    fn is_red(p: [u8; 3]) -> bool {
        p[0] > 180 && p[1] < 80 && p[2] < 80
    }

    #[test]
    fn alpha_threshold_is_local_to_item_materials() {
        let Some(mut r) = renderer() else { return };
        let mut m = gpu::ExtMeshData::new();
        quad(&mut m, front_quad());
        let old = gpu::ExtMaterial::alpha();
        let item = item_material(fx::Material::Translucent, true);
        let center = |r: &mut gpu::Renderer, mesh: &gpu::ExtMeshData, tex, mat| px(&render(r, mesh, tex, mat, [0., 0., 2.]), S / 2, S / 2);
        let background = center(&mut r, &gpu::ExtMeshData::new(), None, old);
        let low = r.create_texture(1, 1, &[255, 255, 255, 25]).unwrap();
        let high = r.create_texture(1, 1, &[255, 255, 255, 26]).unwrap();
        assert_ne!(center(&mut r, &m, Some(low), old), background);
        assert_eq!(center(&mut r, &m, Some(low), item), background);
        assert_ne!(center(&mut r, &m, Some(high), item), background);
        assert!(r.prewarm_ext_materials(&[old.with_alpha_cutoff(f32::NAN)]).is_err());
    }

    #[test]
    fn reflected_nonuniform_scale_keeps_inverse_transpose_normal() {
        let mirrored = fx::Mat4::scale([-2.0, 3.0, 0.5]);
        assert_eq!(normal_to_world(&mirrored, [1., 0., 0.]), [-1., 0., 0.]);
        assert_eq!(normal_to_world(&mirrored, [0., 1., 0.]), [0., 1., 0.]);
        let n = normal_to_world(&mirrored, [1., 1., 0.]);
        assert!((n[0] / n[1] + 1.5).abs() < 1e-6);
    }

    /// 两个同模型实例，位置与光照不同。另一个模型的一片绿玻璃插在红蓝两面之间。
    /// 交换提交次序不应让末实例的灯光覆盖前者，也不能丢掉深处的颜色。
    #[test]
    fn independent_instances_and_interleaved_glass() {
        let Some(mut r) = renderer() else { return };
        let dir = test_dir("glass");
        let write = |path: &str, data: &[u8]| {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, data).unwrap();
        };
        let plane = |z, u| json!({"from":[0,0,z],"to":[16,16,z],"faces":{"north":{"texture":"#a","uv":[u,0,u+8,16]}}});
        for (name, elements, pixels) in [
            ("pair", vec![plane(5, 8), plane(11, 0)], [255, 0, 0, 128, 0, 0, 255, 128]),
            ("middle", vec![plane(8, 0)], [0, 255, 0, 128, 0, 255, 0, 128]),
        ] {
            let id = format!("probe:item/{name}");
            write(&format!("assets/probe/items/{name}.json"), json!({"model":{"type":"minecraft:model","model":id}}).to_string().as_bytes());
            write(&format!("assets/probe/models/item/{name}.json"), json!({"textures":{"a":id},"elements":elements}).to_string().as_bytes());
            write(&format!("assets/probe/textures/item/{name}.png"), &fx::texture::encode_png(2, 1, &pixels));
        }
        let mut library = fx::AssetLibrary::open(dir).unwrap();
        let entity = |id, model, x, light| json!({"id":id,"spawnTick":0,"itemModel":model,"position":[x,0,0],"brightness":{"block":light,"sky":0}});
        let mut spec: fx::TimelineSpec = serde_json::from_value(json!({"version":1, "durationTicks":2, "entities":[
            entity("bright", "probe:pair", -0.7, 15), entity("dim", "probe:pair", 0.7, 0), entity("green", "probe:middle", -0.7, 15)
        ]})).unwrap();
        let normal = fx::Timeline::compile(&spec, &mut library).unwrap();
        spec.entities.reverse();
        let reversed = fx::Timeline::compile(&spec, &mut library).unwrap();
        assert!(!library.has_errors(), "{:?}", library.diagnostics());
        let mut light = LightTable([[[1.; 3]; 16]; 16]);
        light.0[0][0] = [0.2; 3];
        let mut cache = GpuCache::default();
        let mut draw = |tl: &fx::Timeline| {
            let scene = Scene {
                lib: &library, tl, sim: &ParticleSim::new(&[]), sprites: &ParticleSprites::default(),
                camera: gpu::Camera::look_at([0., 0., 3.], [0.; 3], 50.),
                backdrop: None, light, cull: true, layer: Layer::Entities,
            };
            let (image, stats) = render_at(&mut r, &mut cache, &scene, Some(0.)).unwrap();
            assert_eq!(stats.triangles, 10);
            image
        };
        let a = draw(&normal);
        let b = draw(&reversed);
        assert_eq!(a.data, b.data);
        let [red, green, blue] = px(&a, 16, 32);
        assert!(red > 10 && green > red && blue > green, "三层应从远到近混合，实际 {red} {green} {blue}");
        let right = px(&a, 48, 32);
        assert!(right[2] > 5 && right[2] < blue / 3, "同模型的暗实例应独立着色：{right:?}");
        assert_eq!(cache.meshes.len(), 3, "合并连续同纹理段并跨帧复用");
    }

    #[test]
    fn closed_opaque_model_is_unchanged_by_culling() {
        let Some(mut r) = renderer() else { return };
        let mut m = gpu::ExtMeshData::new();
        let h = 0.5;
        // 立方体六面，均从外侧看为逆时针
        quad(&mut m, [[-h, -h, h], [h, -h, h], [h, h, h], [-h, h, h]]);
        quad(&mut m, [[h, -h, -h], [-h, -h, -h], [-h, h, -h], [h, h, -h]]);
        quad(&mut m, [[h, -h, h], [h, -h, -h], [h, h, -h], [h, h, h]]);
        quad(&mut m, [[-h, -h, -h], [-h, -h, h], [-h, h, h], [-h, h, -h]]);
        quad(&mut m, [[-h, h, h], [h, h, h], [h, h, -h], [-h, h, -h]]);
        quad(&mut m, [[-h, -h, -h], [h, -h, -h], [h, -h, h], [-h, -h, h]]);
        for eye in [[1.6, 1.2, 2.4], [-2.0, -1.0, -1.5]] {
            let a = render(&mut r, &m, None, item_material(fx::Material::Cutout, true), eye);
            let b = render(&mut r, &m, None, item_material(fx::Material::Cutout, false), eye);
            let diff = a.data.chunks(4).zip(b.data.chunks(4)).filter(|(p, q)| (0..3).any(|k| p[k].abs_diff(q[k]) > 8)).count();
            assert!(diff <= (S * S / 200) as usize, "封闭体剔除前后有 {diff} 个像素不同");
            assert!(is_red(px(&a, S / 2, S / 2)));
        }
    }

    #[test]
    fn single_sided_face_hidden_from_behind_only_when_culled() {
        let Some(mut r) = renderer() else { return };
        let mut m = gpu::ExtMeshData::new();
        quad(&mut m, front_quad());
        for mat in [fx::Material::Cutout, fx::Material::Translucent] {
            assert!(is_red(px(&render(&mut r, &m, None, item_material(mat, true), [0.0, 0.0, 2.0]), S / 2, S / 2)), "{mat:?} 正面不可见");
            assert!(!is_red(px(&render(&mut r, &m, None, item_material(mat, true), [0.0, 0.0, -2.0]), S / 2, S / 2)), "{mat:?} 背面未被剔除");
            assert!(is_red(px(&render(&mut r, &m, None, item_material(mat, false), [0.0, 0.0, -2.0]), S / 2, S / 2)), "{mat:?} --no-cull 背面应可见");
        }
    }

    #[test]
    fn double_sided_zero_thickness_and_generated_items_stay_visible() {
        let Some(mut r) = renderer() else { return };
        // 零厚度双面（Blockbench 双面 / item/generated 正反两层）：两套绕序相反的三角形共面
        let mut m = gpu::ExtMeshData::new();
        quad(&mut m, front_quad());
        quad(&mut m, reversed(front_quad()));
        // item/generated 的挤出：正反面相距 1/16
        let mut g = gpu::ExtMeshData::new();
        quad(&mut g, front_quad().map(|p| [p[0], p[1], 1.0 / 32.0]));
        quad(&mut g, reversed(front_quad()).map(|p| [p[0], p[1], -1.0 / 32.0]));
        for mesh in [&m, &g] {
            for mat in [fx::Material::Cutout, fx::Material::Translucent] {
                for eye in [[0.0, 0.0, 2.0], [0.0, 0.0, -2.0], [1.2, 0.4, -1.5]] {
                    let img = render(&mut r, mesh, None, item_material(mat, true), eye);
                    assert!(is_red(px(&img, S / 2, S / 2)), "{mat:?} 双面在 {eye:?} 被误剔除");
                }
            }
        }
    }

    #[test]
    fn cutout_holes_show_the_background() {
        let Some(mut r) = renderer() else { return };
        // 4×4 白色纹理，中间 2×2 alpha = 0（原版 alpha < 0.1 丢弃）
        let mut rgba = vec![255u8; 4 * 4 * 4];
        for y in 1..3 {
            for x in 1..3 {
                rgba[(y * 4 + x) * 4 + 3] = 0;
            }
        }
        let tex = r.create_texture(4, 4, &rgba).unwrap();
        let mut m = gpu::ExtMeshData::new();
        quad(&mut m, front_quad());
        quad(&mut m, reversed(front_quad()));
        let empty = render(&mut r, &gpu::ExtMeshData::new(), None, item_material(fx::Material::Cutout, true), [0.0, 0.0, 2.0]);
        for mat in [fx::Material::Cutout, fx::Material::Translucent] {
            for eye in [[0.0, 0.0, 2.0], [0.0, 0.0, -2.0]] {
                let img = render(&mut r, &m, Some(tex), item_material(mat, true), eye);
                let c = px(&img, S / 2, S / 2);
                let bg = px(&empty, S / 2, S / 2);
                assert!((0..3).all(|k| c[k].abs_diff(bg[k]) <= 6), "{mat:?} {eye:?}：镂空处 {c:?} ≠ 背景 {bg:?}");
                // 四边一圈不透明（四边形在画面中约占 ±13 像素）
                assert!(is_red(px(&img, S / 2 - 11, S / 2)), "{mat:?} {eye:?}：镂空边框不可见");
            }
        }
    }
}

/// 诊断开关 `--layer` / `--entity-states`：解析、默认值，以及对交付样例的分层出图（需要 GPU）。
#[cfg(test)]
mod layer_tests {
    use super::*;

    #[test]
    fn author_tile_precedes_the_builtin_world_and_is_read_once() {
        let dir=test_dir("backdrop");
        let blocks=dir.join("assets/minecraft/textures/block");
        std::fs::create_dir_all(&blocks).unwrap();
        let overlay=fidelity::Overlay::new(&Default::default()).unwrap();
        let sun=LightEnv::overworld(6000,0.5);
        let stage=Backdrop::load(&dir,&overlay,sun,true,false).unwrap();
        assert_eq!(stage.source,"tickstage");
        assert_eq!(stage.extent(),15.5);
        assert!(stage.atmosphere.cloud_y.is_some());
        let path=blocks.join("stone_bricks.png");
        let pixels=[34,56,78,255];
        std::fs::write(&path,fx::texture::encode_png(1,1,&pixels)).unwrap();
        let tile=Backdrop::load(&dir,&overlay,sun,true,true).unwrap();
        assert_eq!(tile.source,"pack");
        assert!(tile.atmosphere.cloud_y.is_none());
        assert!(overlay.records().is_empty());
        std::fs::write(&path,b"invalid").unwrap();
        assert_eq!(tile.tile.unwrap().data,pixels);
        assert!(Backdrop::load(&dir,&overlay,sun,true,true).is_err());
        assert!(Backdrop::load(&dir,&overlay,sun,false,true).unwrap().tile.is_none());
    }

    fn args(extra: &[&str]) -> Vec<String> {
        ["bundle", "--out", "o"].iter().chain(extra).map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_draw_everything_without_states() {
        let o = parse(&args(&[])).unwrap();
        assert!(o.layer == Layer::All);
        assert!(!o.entity_states);
    }

    #[test]
    fn layer_values_parse_and_reject_unknown() {
        assert!(parse(&args(&["--layer", "entities"])).unwrap().layer == Layer::Entities);
        assert!(parse(&args(&["--layer", "particles"])).unwrap().layer == Layer::Particles);
        assert!(parse(&args(&["--layer", "all", "--entity-states"])).unwrap().entity_states);
        assert!(parse(&args(&["--layer", "sky"])).is_err());
    }

    fn render_layer(layer: &[&str], tag: &str) -> Option<Value> {
        if std::env::var_os("STUDIO_SKIP_GPU_TESTS").is_some() {
            return None;
        }
        let dir = test_dir(tag);
        let bundle = dir.join("bundle");
        let out = dir.join("preview");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/rune_crystal/rune_crystal.fx.json");
        studio_delivery::bundle::build(&[source], &studio_delivery::bundle::BuildOptions { out: bundle.clone(), description: None, vanilla: None })
            .map_err(|(issues, _)| issues.errors).unwrap();
        let mut a: Vec<String> = vec![bundle.display().to_string(), "--out".into(), out.display().to_string()];
        for s in ["--size", "128x72", "--ticks", "30,94.5", "--no-video", "--eye", "0,3.5,8", "--target", "0,1.2,0", "--fov", "77"].iter().chain(layer) {
            a.push(s.to_string());
        }
        let o = parse(&a).unwrap();
        assert!(run(&o).unwrap());
        serde_json::from_slice(&std::fs::read(out.join("rune_crystal/report.json")).unwrap()).ok()
    }

    #[test]
    fn layers_split_entities_and_particles() {
        let (Some(all), Some(ent), Some(par)) =
            (render_layer(&[], "all"), render_layer(&["--layer", "entities", "--entity-states"], "ent"), render_layer(&["--layer", "particles"], "par"))
        else {
            return;
        };
        let f = |r: &Value, i: usize, k: &str| r["render"]["frames"][i][k].as_u64().unwrap();
        // 默认输出不带诊断字段（与修改前逐字节一致由 crystal-calibration.sh 对 QA 参考帧比对）
        assert!(all["render"].get("layer").is_none());
        assert!(all["render"]["frames"][0].get("entityStates").is_none());
        assert_eq!(ent["render"]["layer"], "entities");
        assert_eq!(par["render"]["layer"], "particles");
        for i in 0..2 {
            assert_eq!(f(&ent, i, "particles"), 0);
            assert_eq!(f(&par, i, "triangles"), 0);
            assert_eq!(f(&ent, i, "triangles"), f(&all, i, "triangles"));
            assert_eq!(f(&par, i, "particles"), f(&all, i, "particles"));
        }
        // tick 30：法阵缩放 4；tick 94.5：t92 起 4 tick 从 2.988889 插值到 1.111111，进度 2.5/4
        let disc = |i: usize| ent["render"]["frames"][i]["entityStates"].as_array().unwrap().iter().find(|e| e["id"] == "disc").unwrap()["scale"][0].as_f64().unwrap();
        assert!((disc(0) - 4.0).abs() < 1e-6);
        assert!((disc(1) - (2.988889 + (1.111111 - 2.988889) * 2.5 / 4.0)).abs() < 1e-4, "{}", disc(1));
    }
}
