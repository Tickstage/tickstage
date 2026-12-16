//! 交付源格式 `studio-fx-source` v1 的解析与校验（见 docs/delivery.md §3）。

use crate::capability::{Degrade, Occurrence};
use crate::jsonv::*;
use crate::particles;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const SOURCE_FORMAT: &str = "studio-fx-source";
pub const SOURCE_VERSION: i64 = 1;
pub const MAX_DURATION: i64 = 12_000;
pub const MAX_ENTITIES: usize = 64;
pub const MAX_MODELS: usize = 128;
pub const MAX_KEYFRAMES: usize = 1024;
pub const MAX_PARTICLE_SPECS: usize = 1024;
pub const MAX_SOUNDS: usize = 1024;
pub const MAX_LOCAL: f64 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ease {
    Linear,
    Smooth,
    Step,
}

impl Ease {
    pub fn apply(self, u: f64) -> f64 {
        match self {
            Ease::Linear => u,
            Ease::Step => 0.0,
            Ease::Smooth => u * u * (3.0 - 2.0 * u),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Keyframe {
    pub tick: u32,
    pub translation: [f64; 3],
    pub rotation: [f64; 3],
    pub scale: [f64; 3],
    pub ease: Ease,
}

#[derive(Debug, Clone)]
pub struct ModelSrc {
    pub id: String,
    pub model: String,
    pub textures: Vec<(String, String)>,
    pub preview_color: Option<[f64; 3]>,
    pub pointer: String,
}

#[derive(Debug, Clone)]
pub struct EntitySrc {
    pub id: String,
    pub model: String,
    pub spawn: u32,
    pub despawn: u32,
    /// 未写 despawnTick 时不生成 despawn 指令：实体存活到实例结束（完成、停止或 untilStopped 保持期结束）。
    pub despawn_explicit: bool,
    pub billboard: String,
    pub brightness: Option<u8>,
    pub view_range: f64,
    pub keyframes: Vec<Keyframe>,
    pub swaps: Vec<(u32, String)>,
    pub pointer: String,
    /// 由第几条分层导出（`model`/`swaps` 为完整的 item_model 键，不在 `models` 中声明）。
    pub layer: Option<usize>,
}

/// item-fx 分层（`layers[i]`，status = export）：资源路径相对源文件目录，时间映射与摆放与 `./studio` 的 x-layers 相同。
#[derive(Debug, Clone)]
pub struct ItemFxSpec {
    pub pack: String,
    pub timeline: String,
    pub start_tick: f64,
    pub end_tick: Option<f64>,
    pub time_scale: f64,
    pub loop_ticks: Option<f64>,
    pub offset: [f64; 3],
    pub yaw_deg: f64,
    pub scale: f64,
    pub daylight: Option<f64>,
    pub cull_none: bool,
}

/// model 分层的一个播放项（`play[i]`，与 `./studio` 的 model 轨道相同）。
#[derive(Debug, Clone)]
pub struct PlaySpec {
    pub animation: String,
    pub start_tick: f64,
    /// once | hold | loop；缺省用动画自身设置。
    pub mode: Option<String>,
    pub speed: f64,
    pub weight: f64,
    pub stop_tick: Option<f64>,
    pub pointer: String,
}

/// model 分层的驱动：通用关键帧播放，或内置导演。
#[derive(Debug, Clone)]
pub enum ModelDriver {
    Play(Vec<PlaySpec>),
    /// `director: {kind: "prism-ward", events}`。
    PrismWard { events: String },
}

/// model 分层（`layers[i]`，kind = model、status = export）：Blockbench `.bbmodel` 骨骼动画，
/// 时间映射与摆放与 `./studio` 的 x-layers 相同。
#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub model: String,
    pub driver: ModelDriver,
    pub start_tick: f64,
    pub end_tick: Option<f64>,
    pub time_scale: f64,
    pub loop_ticks: Option<f64>,
    pub offset: [f64; 3],
    pub yaw_deg: f64,
    pub scale: f64,
}

/// Shared clock and placement for sampled choreography / spatial layers.
#[derive(Debug, Clone)]
pub struct SampledLayer {
    pub file: String,
    pub inputs: Option<String>,
    pub viewer: Option<String>,
    pub timing: LayerTiming,
    pub ground_y: f64,
    pub columns: Vec<[f64; 5]>,
    pub eye: [f64; 3],
}

impl SampledLayer {
    pub fn local_tick(&self, tick: f64) -> Option<f64> {
        let (start, end, rate, period, ..) = self.timing;
        if tick < start || end.is_some_and(|e| tick >= e) { return None; }
        let t = (tick - start) * rate;
        Some(period.map_or(t, |p| t.rem_euclid(p)))
    }
}

#[derive(Debug, Clone)]
pub enum LayerStatus {
    Sampled(SampledLayer),
    Export(ItemFxSpec),
    ExportModel(ModelSpec),
    /// 不导出：除非 degrade 中 `layer.<kind>` omit，否则阻断。
    Unexported(String),
    /// 空层（禁用、不在场景时间内、没有内容）：不阻断，记警告。
    Empty(String),
}

#[derive(Debug, Clone)]
pub struct LayerSrc {
    pub index: usize,
    pub id: String,
    pub kind: String,
    pub pointer: String,
    pub scene_pointer: Option<String>,
    pub input_sha256: Option<String>,
    pub status: LayerStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    Point,
    Ring,
    Burst,
}

#[derive(Debug, Clone)]
pub struct ParticleSrc {
    pub pattern: Pattern,
    pub start: u32,
    pub end: u32,
    pub every: u32,
    pub entity: Option<String>,
    pub offset: [f64; 3],
    pub motion: Vec<(u32, [f64; 3])>,
    pub radius: f64,
    pub points: u32,
    pub axis: [f64; 3],
    pub spin: f64,
    pub phase: f64,
    pub particle: String,
    pub color: Option<[f64; 3]>,
    pub to_color: Option<[f64; 3]>,
    pub size: Option<f64>,
    pub count: u32,
    pub spread: [f64; 3],
    pub speed: f64,
    pub force: bool,
    pub pointer: String,
}

#[derive(Debug, Clone)]
pub struct SoundSrc {
    pub tick: u32,
    pub sound: String,
    pub category: String,
    pub volume: f64,
    pub pitch: f64,
    pub offset: [f64; 3],
    pub entity: Option<String>,
    pub pointer: String,
}

#[derive(Debug, Clone)]
pub struct CustomSound {
    pub name: String,
    pub files: Vec<String>,
    pub stream: bool,
    pub pointer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorMode {
    Caster,
    Fixed,
}

#[derive(Debug, Clone)]
pub struct Source {
    pub dir: PathBuf,
    pub id: String,
    pub version: String,
    pub namespace: String,
    pub title: Option<String>,
    pub duration: u32,
    pub timeout: u32,
    pub anchor_mode: AnchorMode,
    pub follow_yaw: bool,
    pub models: Vec<ModelSrc>,
    pub entities: Vec<EntitySrc>,
    pub particles: Vec<ParticleSrc>,
    pub sounds: Vec<SoundSrc>,
    pub custom_sounds: Vec<CustomSound>,
    pub occurrences: Vec<Occurrence>,
    pub degrade: Vec<Degrade>,
    /// 场景分层（from-scene 新草稿写 `layers`，可为空数组；旧源没有该字段）。
    pub layers: Vec<LayerSrc>,
    pub has_layers: bool,
}

impl Source {
    pub fn item_model_key(&self, model_id: &str) -> String {
        format!("{}:{}/{}", self.namespace, self.id, model_id)
    }
    /// 实体引用的模型 → item_model 键：分层实体直接是完整键，普通实体按 `ns:effect/model`。
    pub fn entity_model_key(&self, e: &EntitySrc, model: &str) -> String {
        if e.layer.is_some() {
            model.to_string()
        } else {
            self.item_model_key(model)
        }
    }
    pub fn entity(&self, id: &str) -> Option<&EntitySrc> {
        self.entities.iter().find(|e| e.id == id)
    }
    pub fn custom_sound_key(&self, name: &str) -> String {
        format!("{}:{}.{}", self.namespace, self.id, name)
    }
}

fn occ(list: &mut Vec<Occurrence>, feature: &'static str, pointer: impl Into<String>) {
    list.push(Occurrence::new(feature, pointer));
}

fn is_semver(s: &str) -> bool {
    let core = s.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<_> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.chars().all(|c| c.is_ascii_digit()))
        && s.len() <= 64
        && s.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

fn is_id(s: &str) -> bool {
    s.len() <= 64 && charset_ok(s, "_") && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

pub fn load_source(path: &Path) -> Result<(Source, Issues), Issues> {
    let mut iss = Issues::default();
    let text = match std::fs::read(path) {
        Ok(t) if t.len() > 8 * 1024 * 1024 => {
            iss.err("input_too_large", "", "源文件超过 8 MiB");
            return Err(iss);
        }
        Ok(t) => t,
        Err(e) => {
            iss.err("io", "", format!("{}: {e}", path.display()));
            return Err(iss);
        }
    };
    let value: Value = match serde_json::from_slice(&text) {
        Ok(v) => v,
        Err(e) => {
            iss.err("invalid_json", "", format!("第 {} 行第 {} 列: {e}", e.line(), e.column()));
            return Err(iss);
        }
    };
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    parse_source(&value, dir)
}

/// 成功时同时返回警告（如未使用的降级确认）。
pub fn parse_source(v: &Value, dir: PathBuf) -> Result<(Source, Issues), Issues> {
    let mut iss = Issues::default();
    match parse_inner(v, dir, &mut iss) {
        Some(s) if iss.ok() => Ok((s, iss)),
        _ => Err(iss),
    }
}

fn parse_inner(v: &Value, dir: PathBuf, iss: &mut Issues) -> Option<Source> {
    let mut o = obj(v, "", iss)?;
    let mut occs = Vec::new();
    match o.req_str("format", iss) {
        Some(SOURCE_FORMAT) | None => {}
        Some(f) => iss.err("unsupported_format", "/format", format!("期望 `{SOURCE_FORMAT}`，实际 `{f}`")),
    }
    if let Some(ver) = o.req("formatVersion", iss) {
        if ver.as_i64() != Some(SOURCE_VERSION) {
            iss.err("unsupported_version", "/formatVersion", format!("只支持 formatVersion {SOURCE_VERSION}"));
        }
    }
    let id = o.req_str("id", iss).unwrap_or("");
    if !id.is_empty() && !is_id(id) {
        iss.err("invalid_value", "/id", "id 须为 1..=64 位 [a-z0-9_]，且以字母开头");
    }
    let version = o.req_str("version", iss).unwrap_or("");
    if !version.is_empty() && !is_semver(version) {
        iss.err("invalid_value", "/version", "version 须为语义化版本，如 1.0.0");
    }
    let namespace = o.req_str("namespace", iss).unwrap_or("");
    if !namespace.is_empty() && (!charset_ok(namespace, "_.-") || namespace == "minecraft" || namespace.len() > 64) {
        iss.err("invalid_value", "/namespace", "命名空间须为 [a-z0-9_.-]，且不能是 minecraft");
    }
    let title = o.opt_str("title", iss).map(str::to_string);
    let duration = o.req_int("durationTicks", 1, MAX_DURATION, iss).unwrap_or(1) as u32;
    let timeout = o
        .opt_int("timeoutTicks", 1, MAX_DURATION * 2, iss)
        .flatten()
        .map(|t| t as u32)
        .unwrap_or(duration + 40);
    if timeout < duration {
        iss.err("out_of_range", "/timeoutTicks", "timeoutTicks 不能小于 durationTicks");
    }

    let (mut anchor_mode, mut follow_yaw) = (AnchorMode::Caster, false);
    if let Some(a) = o.req("anchor", iss) {
        if let Some(mut ao) = obj(a, "/anchor", iss) {
            match ao.req_str("mode", iss) {
                Some("caster") => anchor_mode = AnchorMode::Caster,
                Some("fixed") => anchor_mode = AnchorMode::Fixed,
                Some(m) => iss.err("invalid_value", "/anchor/mode", format!("未知 anchor.mode `{m}`（caster|fixed）")),
                None => {}
            }
            follow_yaw = ao.opt_bool("followYaw", iss).flatten().unwrap_or(false);
            ao.finish(iss);
        }
        occ(&mut occs, if anchor_mode == AnchorMode::Caster { "anchor.caster" } else { "anchor.fixed" }, "/anchor");
        if follow_yaw {
            occ(&mut occs, "anchor.follow_yaw", "/anchor/followYaw");
        }
    }

    // models
    let mut models = Vec::new();
    for (i, m) in o.req_arr("models", MAX_MODELS, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/models", i);
        let Some(mut mo) = obj(m, &p, iss) else { continue };
        let mid = mo.req_str("id", iss).unwrap_or("").to_string();
        if !mid.is_empty() && !is_id(&mid) {
            iss.err("invalid_value", mo.p("id"), "模型 id 须为 [a-z0-9_]，以字母开头");
        }
        if models.iter().any(|x: &ModelSrc| x.id == mid) {
            iss.err("duplicate_id", mo.p("id"), format!("模型 id `{mid}` 重复"));
        }
        let model = mo.req_str("model", iss).unwrap_or("").to_string();
        check_rel_path(&model, &mo.p("model"), ".json", iss);
        let mut textures = Vec::new();
        if let Some(t) = mo.get("textures") {
            let tp = mo.p("textures");
            if let Some(to) = obj(t, &tp, iss) {
                for (k, v) in to.map {
                    let kp = ptr(&tp, k);
                    if let Some(s) = as_str(v, &kp, iss) {
                        if !s.starts_with('#') && !s.starts_with("minecraft:") {
                            check_rel_path(s, &kp, ".png", iss);
                        }
                        textures.push((k.clone(), s.to_string()));
                    }
                }
            }
        }
        let preview_color = mo.opt_vec3("previewColor", 0.0, 1.0, iss).flatten();
        mo.finish(iss);
        models.push(ModelSrc { id: mid, model, textures, preview_color, pointer: p });
    }
    let has_layers = o.has("layers");
    if models.is_empty() && o.has("models") && !has_layers && !o.has("particles") && !o.has("sounds") {
        iss.err("out_of_range", "/models", "至少需要一个模型");
    }

    // entities
    let mut entities: Vec<EntitySrc> = Vec::new();
    for (i, e) in o.req_arr("entities", MAX_ENTITIES, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/entities", i);
        if let Some(ent) = parse_entity(e, &p, duration, &models, &mut occs, iss) {
            if entities.iter().any(|x| x.id == ent.id) {
                iss.err("duplicate_id", format!("{p}/id"), format!("实体 id `{}` 重复", ent.id));
            }
            entities.push(ent);
        }
    }

    // custom sounds
    let mut custom_sounds: Vec<CustomSound> = Vec::new();
    for (i, s) in o.opt_arr("customSounds", 256, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/customSounds", i);
        let Some(mut so) = obj(s, &p, iss) else { continue };
        let name = so.req_str("name", iss).unwrap_or("").to_string();
        if !name.is_empty() && !charset_ok(&name, "_.") {
            iss.err("invalid_value", so.p("name"), "声音名须为 [a-z0-9_.]");
        }
        if custom_sounds.iter().any(|c| c.name == name) {
            iss.err("duplicate_id", so.p("name"), format!("自定义声音 `{name}` 重复"));
        }
        let mut files = Vec::new();
        for (j, f) in so.req_arr("files", 32, iss).into_iter().flatten().enumerate() {
            let fp = ptr_i(&so.p("files"), j);
            if let Some(f) = as_str(f, &fp, iss) {
                check_rel_path(f, &fp, ".ogg", iss);
                files.push(f.to_string());
            }
        }
        if files.is_empty() && so.has("files") {
            iss.err("out_of_range", so.p("files"), "至少需要一个 ogg 文件");
        }
        let stream = so.opt_bool("stream", iss).flatten().unwrap_or(false);
        so.finish(iss);
        custom_sounds.push(CustomSound { name, files, stream, pointer: p });
    }

    let mut particles = Vec::new();
    for (i, pv) in o.opt_arr("particles", MAX_PARTICLE_SPECS, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/particles", i);
        let before = occs.len();
        if let Some(ps) = parse_particle(pv, &p, duration, &entities, &mut occs, iss) {
            if pv["sourceRate"].as_f64() == Some(0.0) {
                occs.truncate(before);
                occ(&mut occs, "particle.inactive", p);
            } else {
                particles.push(ps);
            }
        }
    }

    let mut sounds = Vec::new();
    for (i, sv) in o.opt_arr("sounds", MAX_SOUNDS, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/sounds", i);
        let Some(mut so) = obj(sv, &p, iss) else { continue };
        let tick = so.req_int("tick", 0, duration as i64, iss).unwrap_or(0) as u32;
        let sound = so.req_str("sound", iss).unwrap_or("").to_string();
        if !sound.is_empty() {
            if !is_resource_location(&sound) {
                iss.err("invalid_value", so.p("sound"), "声音须为命名空间键，如 minecraft:block.amethyst_block.chime");
            } else if sound.starts_with("minecraft:") {
                occ(&mut occs, "sound.vanilla", so.p("sound"));
            } else if custom_sounds.iter().any(|c| format!("{namespace}:{id}.{}", c.name) == sound) {
                occ(&mut occs, "sound.custom", so.p("sound"));
            } else {
                iss.err(
                    "unknown_reference",
                    so.p("sound"),
                    format!("`{sound}` 既不是 minecraft 声音，也不在 customSounds 中（自定义声音键为 {namespace}:{id}.<name>）"),
                );
            }
        }
        let category = so.opt_str("category", iss).unwrap_or("player").to_string();
        if !particles::SOUND_CATEGORIES.contains(&category.as_str()) {
            iss.err("invalid_value", so.p("category"), format!("未知声音类别 `{category}`"));
        }
        let volume = so.opt_num("volume", 0.0, 16.0, iss).flatten().unwrap_or(1.0);
        let pitch = so.opt_num("pitch", 0.5, 2.0, iss).flatten().unwrap_or(1.0);
        let offset = so.opt_vec3("offset", -MAX_LOCAL, MAX_LOCAL, iss).flatten().unwrap_or([0.0; 3]);
        let entity = so.opt_str("entity", iss).map(str::to_string);
        if let Some(eid) = &entity {
            check_entity_live(&entities, eid, tick, &so.p("entity"), iss);
        }
        so.finish(iss);
        sounds.push(SoundSrc { tick, sound, category, volume, pitch, offset, entity, pointer: p });
    }

    // 高级 / 预览字段：识别并登记能力，不导出
    for (key, feature) in [
        ("camera", "camera.control"),
        ("postEffects", "post_effects"),
        ("lights", "world.lights"),
        ("blocks", "scene.blocks"),
        ("previewCamera", "preview.camera"),
        ("previewEnvironment", "preview.environment"),
    ] {
        if let Some(v) = o.get(key) {
            if !is_empty_value(v) {
                occ(&mut occs, feature, format!("/{key}"));
            }
        }
    }

    let layers = parse_layers(&mut o, duration, &mut occs, iss);
    parse_scene_extensions(&mut o, &mut occs, iss);

    let mut degrade = Vec::new();
    for (i, d) in o.opt_arr("degrade", 128, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/degrade", i);
        let Some(mut dobj) = obj(d, &p, iss) else { continue };
        let feature = crate::capability::canonical(dobj.req_str("feature", iss).unwrap_or(""));
        let action = dobj.req_str("action", iss).unwrap_or("").to_string();
        if !action.is_empty() && action != "omit" && action != "approximate" {
            iss.err("invalid_value", dobj.p("action"), "action 只能是 omit 或 approximate");
        }
        let reason = dobj.req_str("reason", iss).unwrap_or("").to_string();
        if degrade.iter().any(|d: &Degrade| d.feature == feature) {
            iss.err("invalid_value", dobj.p("feature"), "duplicate degradation");
        }
        if !crate::capability::valid_reason(&reason) && dobj.has("reason") {
            iss.err("invalid_value", dobj.p("reason"), "降级必须写明实质原因，不能使用占位符");
        }
        dobj.finish(iss);
        degrade.push(Degrade { feature, action, reason, pointer: p });
    }
    o.mark("meta");
    o.finish(iss);

    if !entities.is_empty() {
        occ(&mut occs, "entity.item_display", "/entities");
    }
    for l in &layers {
        if matches!(l.status, LayerStatus::Export(_) | LayerStatus::ExportModel(_) | LayerStatus::Sampled(_)) {
            let key = format!("layer.{}", crate::capability::layer_kind_key(&l.kind));
            if let Some(d) = degrade.iter().find(|d: &&Degrade| d.feature == key && d.action == "omit") {
                iss.err(
                    "invalid_value",
                    d.pointer.clone(),
                    format!("`{key}` 已声明 omit，但 {} 仍要导出；省略的层应写成 status = \"unexported\" 的存根", l.pointer),
                );
            }
        }
    }
    let exports_layers = layers.iter().any(|l| matches!(l.status, LayerStatus::Export(_) | LayerStatus::ExportModel(_) | LayerStatus::Sampled(_)));
    // 有未确认省略的不可导出层时由能力评估逐层阻断，不笼统报 nothing_to_export
    let pending_layers = layers.iter().any(|l| {
        let key = format!("layer.{}", crate::capability::layer_kind_key(&l.kind));
        matches!(l.status, LayerStatus::Unexported(_)) && !degrade.iter().any(|d| d.feature == key && d.action == "omit")
    });
    if entities.is_empty() && particles.is_empty() && sounds.is_empty() && !exports_layers && !pending_layers {
        iss.err(
            "nothing_to_export",
            "",
            "没有任何会被导出的内容（无展示体、粒子、声音，分层全部省略/为空）；空场景请在 from-scene 阶段处理",
        );
    }
    Some(Source {
        dir,
        id: id.to_string(),
        version: version.to_string(),
        namespace: namespace.to_string(),
        title,
        duration,
        timeout,
        anchor_mode,
        follow_yaw,
        models,
        entities,
        particles,
        sounds,
        custom_sounds,
        occurrences: occs,
        degrade,
        layers,
        has_layers,
    })
}

pub const MAX_LAYERS: usize = 64;

fn is_layer_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// 相对源目录的资源目录（不以 / 结尾，不含 .. 或绝对路径）。
fn check_rel_dir(s: &str, p: &str, iss: &mut Issues) {
    let ok = !s.is_empty() && !s.starts_with('/') && !s.contains('\\') && !s.contains(':') && !s.split('/').any(|seg| seg.is_empty() || seg == "..");
    if !ok {
        iss.err("invalid_value", p, "须为源目录内的相对目录（不含 .. 或绝对路径）");
    }
}

fn parse_layers(o: &mut Obj, duration: u32, occs: &mut Vec<Occurrence>, iss: &mut Issues) -> Vec<LayerSrc> {
    let mut out: Vec<LayerSrc> = Vec::new();
    for (i, lv) in o.opt_arr("layers", MAX_LAYERS, iss).into_iter().flatten().enumerate() {
        let p = ptr_i("/layers", i);
        let Some(mut lo) = obj(lv, &p, iss) else { continue };
        let id = lo.req_str("id", iss).unwrap_or("").to_string();
        if !id.is_empty() && !is_layer_id(&id) {
            iss.err("invalid_value", lo.p("id"), "分层 id 须为 [A-Za-z0-9._-]{1,64}");
        }
        if out.iter().any(|x| x.id == id) {
            iss.err("duplicate_id", lo.p("id"), format!("分层 id `{id}` 重复"));
        }
        let kind = lo.req_str("kind", iss).unwrap_or("").to_string();
        let scene_pointer = lo.opt_str("scenePointer", iss).map(str::to_string);
        let input_sha256 = lo.opt_str("inputSha256", iss).map(str::to_string);
        if input_sha256.as_deref().is_some_and(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit())) {
            iss.err("invalid_value", lo.p("inputSha256"), "须为 64 位十六进制");
        }
        lo.mark("note");
        let status = lo.opt_str("status", iss).unwrap_or("export").to_string();
        let feature_key = format!("layer.{}", crate::capability::layer_kind_key(&kind));
        let status = match status.as_str() {
            "export" if matches!(kind.as_str(), "choreography" | "spatial-fx") => {
                let spatial = kind == "spatial-fx";
                let key = if spatial { "scene" } else { "timeline" };
                let file = lo.req_str(key, iss).unwrap_or("").to_string();
                check_rel_path(&file, &lo.p(key), ".json", iss);
                let timing = parse_layer_timing(&mut lo, iss);
                let mut spec = SampledLayer {
                    file, timing, viewer: None, inputs: None, ground_y: 0.0,
                    eye: [0.0, 2.0, 5.0], columns: Vec::new(),
                };
                if spatial {
                    if timing.5 != 0.0 || timing.6 != 1.0 {
                        iss.err("invalid_value", p.clone(), "spatial-fx only supports offset placement");
                    }
                    spec.viewer = lo.opt_str("observer", iss).map(str::to_string);
                    spec.ground_y = lo.opt_num("groundY", -1e6, 1e6, iss).flatten().unwrap_or(0.0);
                    spec.eye = lo.opt_vec3("eye", -1e6, 1e6, iss).flatten().unwrap_or(spec.eye);
                    for (j, col) in lo.opt_arr("columns", 65536, iss).into_iter().flatten().enumerate() {
                        if let Some(v) = as_vec::<5>(col, &ptr_i(&lo.p("columns"), j), -1e6, 1e6, iss) {
                            spec.columns.push(v);
                        }
                    }
                } else {
                    spec.viewer = lo.opt_str("viewer", iss).map(str::to_string);
                    spec.inputs = lo.opt_str("inputs", iss).map(str::to_string);
                    if let Some(file) = &spec.inputs { check_rel_path(file, &lo.p("inputs"), ".json", iss); }
                }
                lo.mark("acknowledge");
                occs.push(Occurrence::new(feature_key, p.clone()));
                LayerStatus::Sampled(spec)
            }
            "export" if kind == "model" => {
                let model = lo.req_str("model", iss).unwrap_or("").to_string();
                check_rel_path(&model, &lo.p("model"), ".bbmodel", iss);
                let driver = match (lo.has("play"), lo.has("director")) {
                    (true, false) => ModelDriver::Play(parse_play(&mut lo, iss)),
                    (false, true) => {
                        let dp = lo.p("director");
                        let mut events = String::new();
                        if let Some(mut d) = lo.get("director").and_then(|d| obj(d, &dp, iss)) {
                            match d.req_str("kind", iss) {
                                Some("prism-ward") | None => {}
                                Some(k) => iss.err("invalid_value", d.p("kind"), format!("未知导演 `{k}`（可用：prism-ward）")),
                            }
                            events = d.req_str("events", iss).unwrap_or("").to_string();
                            check_rel_path(&events, &d.p("events"), ".json", iss);
                            d.finish(iss);
                        }
                        ModelDriver::PrismWard { events }
                    }
                    _ => {
                        iss.err("invalid_value", p.clone(), "model 分层需要 play 或 director 之一");
                        ModelDriver::Play(Vec::new())
                    }
                };
                let t = parse_layer_timing(&mut lo, iss);
                lo.mark("acknowledge");
                occs.push(Occurrence::new(feature_key, p.clone()));
                if t.0 >= duration as f64 {
                    iss.warn("layer_outside_scene", lo.p("startTick"), format!("startTick {} 不早于 durationTicks {duration}，本层不会出现", t.0));
                }
                LayerStatus::ExportModel(ModelSpec { model, driver, start_tick: t.0, end_tick: t.1, time_scale: t.2, loop_ticks: t.3, offset: t.4, yaw_deg: t.5, scale: t.6 })
            }
            "export" => {
                if kind != "item-fx" {
                    iss.err("invalid_value", lo.p("kind"), format!("只有 item-fx / model / choreography / spatial-fx 分层能导出；`{kind}` 须写成 status = \"unexported\" 的存根"));
                }
                let pack = lo.req_str("pack", iss).unwrap_or("").to_string();
                check_rel_dir(&pack, &lo.p("pack"), iss);
                let timeline = lo.req_str("timeline", iss).unwrap_or("").to_string();
                check_rel_path(&timeline, &lo.p("timeline"), ".json", iss);
                let start_tick = lo.opt_num("startTick", 0.0, MAX_DURATION as f64, iss).flatten().unwrap_or(0.0);
                let end_tick = lo.opt_num("endTick", 0.0, 1e9, iss).flatten();
                if end_tick.is_some_and(|e| e <= start_tick) {
                    iss.err("invalid_order", lo.p("endTick"), "endTick 必须大于 startTick");
                }
                let time_scale = lo.opt_num("timeScale", 1e-3, 1e3, iss).flatten().unwrap_or(1.0);
                let loop_ticks = lo.opt_num("loopTicks", 1e-3, 1e6, iss).flatten();
                let offset = lo.opt_vec3("offset", -MAX_LOCAL, MAX_LOCAL, iss).flatten().unwrap_or([0.0; 3]);
                let yaw_deg = lo.opt_num("yawDeg", -36_000.0, 36_000.0, iss).flatten().unwrap_or(0.0);
                let scale = lo.opt_num("scale", 1e-3, 64.0, iss).flatten().unwrap_or(1.0);
                let daylight = lo.opt_num("daylight", 0.0, 1.0, iss).flatten();
                let cull_none = match lo.opt_str("cull", iss) {
                    None | Some("back") => false,
                    Some("none") => true,
                    Some(c) => {
                        iss.err("invalid_value", lo.p("cull"), format!("cull 只能是 back|none，得到 `{c}`"));
                        false
                    }
                };
                // acknowledge 只作用于 ./studio 预览的警告，不影响导出
                lo.mark("acknowledge");
                occs.push(Occurrence::new(feature_key, p.clone()));
                if daylight.is_some() {
                    occ(occs, "item_fx.daylight", lo.p("daylight"));
                }
                if cull_none {
                    occ(occs, "item_fx.cull_none", lo.p("cull"));
                }
                if start_tick >= duration as f64 {
                    iss.warn("layer_outside_scene", lo.p("startTick"), format!("startTick {start_tick} 不早于 durationTicks {duration}，本层不会出现"));
                }
                LayerStatus::Export(ItemFxSpec { pack, timeline, start_tick, end_tick, time_scale, loop_ticks, offset, yaw_deg, scale, daylight, cull_none })
            }
            "unexported" | "empty" => {
                let reason = lo.req_str("reason", iss).unwrap_or("").to_string();
                if reason.trim().is_empty() && lo.has("reason") {
                    iss.err("invalid_value", lo.p("reason"), "reason 不能为空");
                }
                lo.mark("original");
                if status == "unexported" {
                    occs.push(Occurrence { feature: feature_key, pointer: p.clone(), unexported: true });
                    LayerStatus::Unexported(reason)
                } else {
                    iss.warn("layer_empty", p.clone(), format!("分层 `{id}`（{kind}）为空，不导出：{reason}"));
                    LayerStatus::Empty(reason)
                }
            }
            other => {
                iss.err("invalid_value", lo.p("status"), format!("status 只能是 export|unexported|empty，得到 `{other}`"));
                LayerStatus::Empty(String::new())
            }
        };
        lo.finish(iss);
        out.push(LayerSrc { index: i, id, kind, pointer: p, scene_pointer, input_sha256, status });
    }
    out
}

/// `sceneExtensions`：from-scene 对原始场景 JSON 的扩展检查结果。
/// `{"checked": true, "ignored": [{"pointer": "/x-editor", "sha256": "…"}]}`；旧接口写 `{"checked": false}`。
fn parse_scene_extensions(o: &mut Obj, occs: &mut Vec<Occurrence>, iss: &mut Issues) {
    let Some(v) = o.get("sceneExtensions") else { return };
    let Some(mut eo) = obj(v, "/sceneExtensions", iss) else { return };
    match eo.req("checked", iss).map(Value::as_bool) {
        Some(Some(true)) => {}
        Some(Some(false)) => occs.push(Occurrence { feature: "scene.extensions_unchecked".into(), pointer: "/sceneExtensions".into(), unexported: true }),
        Some(None) => iss.err("wrong_type", "/sceneExtensions/checked", "应为布尔值"),
        None => {}
    }
    let ip = eo.p("ignored");
    for (i, x) in eo.opt_arr("ignored", 256, iss).into_iter().flatten().enumerate() {
        let p = ptr_i(&ip, i);
        let Some(mut xo) = obj(x, &p, iss) else { continue };
        xo.req_str("pointer", iss);
        xo.opt_str("sha256", iss);
        xo.finish(iss);
        occs.push(Occurrence { feature: "scene.extension".into(), pointer: p, unexported: true });
    }
    eo.finish(iss);
}

/// startTick, endTick, timeScale, loopTicks, offset, yawDeg, scale（与 item-fx 分层相同的范围）。
pub type LayerTiming = (f64, Option<f64>, f64, Option<f64>, [f64; 3], f64, f64);

fn parse_layer_timing(lo: &mut Obj, iss: &mut Issues) -> LayerTiming {
    let start_tick = lo.opt_num("startTick", 0.0, MAX_DURATION as f64, iss).flatten().unwrap_or(0.0);
    let end_tick = lo.opt_num("endTick", 0.0, 1e9, iss).flatten();
    if end_tick.is_some_and(|e| e <= start_tick) {
        iss.err("invalid_order", lo.p("endTick"), "endTick 必须大于 startTick");
    }
    let time_scale = lo.opt_num("timeScale", 1e-3, 1e3, iss).flatten().unwrap_or(1.0);
    let loop_ticks = lo.opt_num("loopTicks", 1e-3, 1e6, iss).flatten();
    let offset = lo.opt_vec3("offset", -MAX_LOCAL, MAX_LOCAL, iss).flatten().unwrap_or([0.0; 3]);
    let yaw_deg = lo.opt_num("yawDeg", -36_000.0, 36_000.0, iss).flatten().unwrap_or(0.0);
    let scale = lo.opt_num("scale", 1e-3, 64.0, iss).flatten().unwrap_or(1.0);
    (start_tick, end_tick, time_scale, loop_ticks, offset, yaw_deg, scale)
}

fn parse_play(lo: &mut Obj, iss: &mut Issues) -> Vec<PlaySpec> {
    let pp = lo.p("play");
    let mut out = Vec::new();
    for (i, v) in lo.req_arr("play", 64, iss).into_iter().flatten().enumerate() {
        let p = ptr_i(&pp, i);
        let Some(mut o) = obj(v, &p, iss) else { continue };
        let animation = o.req_str("animation", iss).unwrap_or("").to_string();
        let start_tick = o.opt_num("startTick", -1e9, 1e9, iss).flatten().unwrap_or(0.0);
        let mode = o.opt_str("mode", iss).map(str::to_string);
        if mode.as_deref().is_some_and(|m| !["once", "hold", "loop"].contains(&m)) {
            iss.err("invalid_value", o.p("mode"), "mode 只能是 once|hold|loop");
        }
        let speed = o.opt_num("speed", -1e3, 1e3, iss).flatten().unwrap_or(1.0);
        let weight = o.opt_num("weight", -1e3, 1e3, iss).flatten().unwrap_or(1.0);
        let stop_tick = o.opt_num("stopTick", -1e9, 1e9, iss).flatten();
        o.finish(iss);
        out.push(PlaySpec { animation, start_tick, mode, speed, weight, stop_tick, pointer: p });
    }
    if out.is_empty() && lo.has("play") {
        iss.err("out_of_range", pp, "play 至少需要一项");
    }
    out
}

fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::Bool(b) => !b,
        _ => false,
    }
}

pub fn check_rel_path(s: &str, p: &str, ext: &str, iss: &mut Issues) {
    let ok = !s.is_empty()
        && s.ends_with(ext)
        && !s.starts_with('/')
        && !s.contains('\\')
        && !s.contains(':')
        && !s.split('/').any(|seg| seg.is_empty() || seg == "..");
    if !ok {
        iss.err("invalid_value", p, format!("须为源目录内的相对路径（以 {ext} 结尾，不含 .. 或绝对路径）"));
    }
}

fn check_entity_live(entities: &[EntitySrc], eid: &str, tick: u32, p: &str, iss: &mut Issues) {
    match entities.iter().find(|e| e.id == eid) {
        None => iss.err("unknown_reference", p, format!("实体 `{eid}` 不存在")),
        Some(e) if tick < e.spawn || tick > e.despawn => iss.err(
            "entity_not_live",
            p,
            format!("tick {tick} 时实体 `{eid}` 不存在（存活区间 [{}, {}]）", e.spawn, e.despawn),
        ),
        _ => {}
    }
}

fn parse_entity(
    v: &Value,
    p: &str,
    duration: u32,
    models: &[ModelSrc],
    occs: &mut Vec<Occurrence>,
    iss: &mut Issues,
) -> Option<EntitySrc> {
    let mut o = obj(v, p, iss)?;
    let id = o.req_str("id", iss).unwrap_or("").to_string();
    if !id.is_empty() && !is_id(&id) {
        iss.err("invalid_value", o.p("id"), "实体 id 须为 [a-z0-9_]，以字母开头");
    }
    let model = o.req_str("model", iss).unwrap_or("").to_string();
    if !model.is_empty() && !models.iter().any(|m| m.id == model) {
        iss.err("unknown_reference", o.p("model"), format!("模型 `{model}` 未在 models 中声明"));
    }
    let spawn = o.opt_int("spawnTick", 0, duration as i64, iss).flatten().unwrap_or(0) as u32;
    let despawn_opt = o.opt_int("despawnTick", 0, duration as i64, iss).flatten();
    let despawn_explicit = despawn_opt.is_some();
    let despawn = despawn_opt.unwrap_or(duration as i64) as u32;
    if despawn <= spawn {
        iss.err("invalid_order", o.p("despawnTick"), "despawnTick 必须大于 spawnTick");
    }
    let billboard = o.opt_str("billboard", iss).unwrap_or("fixed").to_string();
    if !["fixed", "vertical", "horizontal", "center"].contains(&billboard.as_str()) {
        iss.err("invalid_value", o.p("billboard"), "billboard 只能是 fixed|vertical|horizontal|center");
    } else if billboard != "fixed" {
        occ(occs, "entity.billboard", o.p("billboard"));
    }
    let brightness = o.opt_int("brightness", 0, 15, iss).flatten().map(|b| b as u8);
    if brightness.is_some() {
        occ(occs, "entity.brightness", o.p("brightness"));
    }
    let view_range = o.opt_num("viewRange", 0.0625, 16.0, iss).flatten().unwrap_or(1.0);

    let mut keyframes: Vec<Keyframe> = Vec::new();
    let kp = o.p("keyframes");
    for (i, k) in o.req_arr("keyframes", MAX_KEYFRAMES, iss).into_iter().flatten().enumerate() {
        let p = ptr_i(&kp, i);
        let Some(mut ko) = obj(k, &p, iss) else { continue };
        let tick = ko.req_int("tick", 0, duration as i64, iss).unwrap_or(0) as u32;
        if let Some(prev) = keyframes.last() {
            if tick <= prev.tick {
                iss.err("invalid_order", ko.p("tick"), "关键帧 tick 必须严格递增");
            }
        }
        if tick < spawn || tick > despawn {
            iss.err("out_of_range", ko.p("tick"), format!("关键帧 tick {tick} 在实体存活区间 [{spawn}, {despawn}] 之外"));
        }
        if ko.has("sourceTick") {
            occ(occs, "timing.subtick", ko.p("sourceTick"));
            ko.opt_num("sourceTick", 0.0, 1e9, iss);
        }
        let translation = ko.req_vec3("translation", -MAX_LOCAL, MAX_LOCAL, iss).unwrap_or([0.0; 3]);
        let rotation = ko.opt_vec3("rotation", -36_000.0, 36_000.0, iss).flatten().unwrap_or([0.0; 3]);
        let scale = ko.opt_vec3("scale", -64.0, 64.0, iss).flatten().unwrap_or([1.0; 3]);
        let ease = match ko.opt_str("ease", iss).unwrap_or("linear") {
            "linear" => Ease::Linear,
            "smooth" => Ease::Smooth,
            "step" => Ease::Step,
            other => {
                iss.err("invalid_value", ko.p("ease"), format!("未知缓动 `{other}`（linear|smooth|step）"));
                Ease::Linear
            }
        };
        ko.finish(iss);
        keyframes.push(Keyframe { tick, translation, rotation, scale, ease });
    }
    if keyframes.is_empty() && o.has("keyframes") {
        iss.err("out_of_range", kp.clone(), "至少需要一个关键帧");
    }
    if keyframes.len() > 1 {
        occ(occs, "entity.transform", kp.clone());
    }
    for (i, k) in keyframes.iter().enumerate().take(keyframes.len().saturating_sub(1)) {
        match k.ease {
            Ease::Smooth => occ(occs, "entity.ease_smooth", format!("{kp}/{i}/ease")),
            Ease::Step => occ(occs, "entity.ease_step", format!("{kp}/{i}/ease")),
            Ease::Linear => {}
        }
    }

    let mut swaps: Vec<(u32, String)> = Vec::new();
    let sp = o.p("modelSwaps");
    for (i, s) in o.opt_arr("modelSwaps", MAX_KEYFRAMES, iss).into_iter().flatten().enumerate() {
        let p = ptr_i(&sp, i);
        let Some(mut so) = obj(s, &p, iss) else { continue };
        let tick = so.req_int("tick", 0, duration as i64, iss).unwrap_or(0) as u32;
        if tick <= spawn || tick >= despawn {
            iss.err("out_of_range", so.p("tick"), format!("换模型 tick 须在 ({spawn}, {despawn}) 内"));
        }
        if swaps.last().is_some_and(|(t, _)| tick <= *t) {
            iss.err("invalid_order", so.p("tick"), "modelSwaps tick 必须严格递增");
        }
        let m = so.req_str("model", iss).unwrap_or("").to_string();
        if !m.is_empty() && !models.iter().any(|x| x.id == m) {
            iss.err("unknown_reference", so.p("model"), format!("模型 `{m}` 未在 models 中声明"));
        }
        so.finish(iss);
        occ(occs, "entity.model_swap", p);
        swaps.push((tick, m));
    }

    for (key, feature) in [
        ("skeleton", "entity.skeleton"),
        ("bones", "entity.skeleton"),
        ("shader", "entity.shader"),
        ("generated", "entity.generated_model"),
    ] {
        if let Some(v) = o.get(key) {
            if !is_empty_value(v) {
                occ(occs, feature, o.p(key));
            }
        }
    }
    if let Some(b) = o.get("blend") {
        if b.as_str() != Some("normal") {
            occ(occs, "entity.blend", o.p("blend"));
        }
    }
    o.finish(iss);
    Some(EntitySrc {
        id,
        model,
        spawn,
        despawn,
        despawn_explicit,
        billboard,
        brightness,
        view_range,
        keyframes,
        swaps,
        pointer: p.to_string(),
        layer: None,
    })
}

fn parse_particle(
    v: &Value,
    p: &str,
    duration: u32,
    entities: &[EntitySrc],
    occs: &mut Vec<Occurrence>,
    iss: &mut Issues,
) -> Option<ParticleSrc> {
    let mut o = obj(v, p, iss)?;
    let pattern = match o.opt_str("pattern", iss).unwrap_or("point") {
        "point" => Pattern::Point,
        "ring" => Pattern::Ring,
        "burst" => Pattern::Burst,
        other => {
            iss.err("invalid_value", o.p("pattern"), format!("未知图样 `{other}`（point|ring|burst）"));
            Pattern::Point
        }
    };
    let start = o.req_int("start", 0, duration as i64, iss).unwrap_or(0) as u32;
    let end = o.req_int("end", 1, duration as i64 + 1, iss).unwrap_or(start as i64 + 1) as u32;
    if end <= start {
        iss.err("invalid_order", o.p("end"), "end 必须大于 start（左闭右开）");
    }
    let every = o.opt_int("every", 1, 1200, iss).flatten().unwrap_or(1) as u32;
    let entity = o.opt_str("entity", iss).map(str::to_string);
    if let Some(eid) = &entity {
        let ep = o.p("entity");
        let mut t = start;
        while t < end {
            let before = iss.errors.len();
            check_entity_live(entities, eid, t, &ep, iss);
            if iss.errors.len() > before {
                break;
            }
            t += every;
        }
    }
    let offset = o.opt_vec3("offset", -MAX_LOCAL, MAX_LOCAL, iss).flatten().unwrap_or([0.0; 3]);
    let mut motion = Vec::new();
    if let Some(arr) = o.opt_arr("motion", MAX_KEYFRAMES, iss) {
        let mp = o.p("motion");
        for (i, m) in arr.iter().enumerate() {
            let p = ptr_i(&mp, i);
            let Some(mut mo) = obj(m, &p, iss) else { continue };
            let t = mo.req_int("tick", 0, duration as i64, iss).unwrap_or(0) as u32;
            let off = mo.req_vec3("offset", -MAX_LOCAL, MAX_LOCAL, iss).unwrap_or([0.0; 3]);
            if motion.last().is_some_and(|(pt, _): &(u32, [f64; 3])| t <= *pt) {
                iss.err("invalid_order", mo.p("tick"), "motion tick 必须严格递增");
            }
            mo.finish(iss);
            motion.push((t, off));
        }
        if !motion.is_empty() {
            occ(occs, "particle.emitter_motion", mp);
        }
    }
    let radius = o.opt_num("radius", 0.0, MAX_LOCAL, iss).flatten().unwrap_or(0.0);
    let points = o.opt_int("points", 1, 256, iss).flatten().unwrap_or(1) as u32;
    let axis = o.opt_vec3("axis", -1.0, 1.0, iss).flatten().unwrap_or([0.0, 1.0, 0.0]);
    if axis.iter().map(|x| x * x).sum::<f64>() < 1e-6 {
        iss.err("degenerate", o.p("axis"), "axis 不能为零向量");
    }
    let spin = o.opt_num("spin", -20.0, 20.0, iss).flatten().unwrap_or(0.0);
    let phase = o.opt_num("phase", -360.0, 360.0, iss).flatten().unwrap_or(0.0);
    let particle = o.req_str("particle", iss).unwrap_or("").to_string();
    let color = o.opt_vec3("color", 0.0, 1.0, iss).flatten();
    let mut to_color = o.opt_vec3("toColor", 0.0, 1.0, iss).flatten();
    let mut size = o.opt_num("size", 0.01, 4.0, iss).flatten();
    if let Some(end) = o.opt_num("sizeEnd", 0.0, 16.0, iss).flatten() {
        // sizeEnd in imported scenes is in blocks, while dust uses a scale factor.
        if let Some(start) = size {
            size = Some(((start + 5.0 * end) * 0.5).clamp(0.01, 4.0));
            occ(occs, "particle.size_curve", o.p("sizeEnd"));
        } else {
            iss.err("invalid_value", o.p("sizeEnd"), "sizeEnd requires a dust size");
        }
    }
    if let Some(ce) = o.opt_vec3("colorEnd", 0.0, 1.0, iss).flatten() {
        occ(occs, "particle.color_end", o.p("colorEnd"));
        if particle != "minecraft:dust_color_transition" {
            iss.err(
                "invalid_value",
                o.p("colorEnd"),
                "colorEnd 只能用于 minecraft:dust_color_transition（会被近似为粒子寿命内的渐变）",
            );
        } else if to_color.is_some() {
            iss.err("invalid_value", o.p("colorEnd"), "colorEnd 与 toColor 不能同时出现");
        } else {
            to_color = Some(ce);
        }
    }
    if !particle.is_empty() {
        particles::check_particle(&particle, color.is_some(), to_color.is_some(), size.is_some(), &o.p("particle"), iss);
        occ(occs, "particle.vanilla", o.p("particle"));
    }
    if pattern != Pattern::Point {
        occ(occs, "particle.pattern", o.p("pattern"));
    }
    let count = o.opt_int("count", 0, 256, iss).flatten().unwrap_or(1) as u32;
    let spread = o.opt_vec3("spread", 0.0, 16.0, iss).flatten().unwrap_or([0.0; 3]);
    let speed = o.opt_num("speed", 0.0, 4.0, iss).flatten().unwrap_or(0.0);
    let force = o.opt_bool("force", iss).flatten().unwrap_or(false);

    // 原版无法逐粒子控制的属性：识别并登记
    let classify: [(&str, &'static str); 13] = [
        ("lifetime", "particle.lifetime"),
        ("gravity", "particle.motion"),
        ("drag", "particle.motion"),
        ("rise", "particle.motion"),
        ("radialSpeed", "particle.motion"),
        ("alphaEnd", "particle.alpha_fade"),
        ("subtickMotion", "timing.subtick"),
        ("clamped", "particle.limits"),
        ("collide", "particle.collision"),
        ("bounce", "particle.collision"),
        ("friction", "particle.collision"),
        ("sourceRate", "particle.rate"),
        ("attachFrame", "particle.attach_frame"),
    ];
    for (key, feature) in classify {
        if let Some(v) = o.get(key) {
            if !v.is_number() && !v.is_boolean() && !v.is_string() {
                iss.err("wrong_type", o.p(key), "应为数字、布尔或字符串");
            }
            occ(occs, feature, o.p(key));
        }
    }
    o.finish(iss);
    Some(ParticleSrc {
        pattern,
        start,
        end,
        every,
        entity,
        offset,
        motion,
        radius,
        points,
        axis,
        spin,
        phase,
        particle,
        color,
        to_color,
        size,
        count,
        spread,
        speed,
        force,
        pointer: p.to_string(),
    })
}
