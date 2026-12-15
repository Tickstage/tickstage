//! 出片：单帧 PNG、MP4 流式输出、关键帧条带、作品目录（`<out>/<id>/`）与报告。
//!
//! 作品目录先写到同级隐藏临时目录 `.<id>.partial-<pid>`，全部成功后整体换入，
//! 因此 `<out>/<id>/` 里永远是同一个版本的完整文件；失败只留 `status: failed` 的报告，
//! 且不会覆盖已有的成功版本。

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{json, Value};
use studio_core::FrameClock;
use studio_render::{
    ExtFrame, Frame as RenderFrame, Image, ParticleBlend, RenderError, Renderer, RendererConfig,
    VideoCodec, VideoEncoder, VideoOptions,
};

// 作品音效（`--audio`）。按任务边界不改 lib.rs，模块挂在这里：`studio_cli::work::audio`。
#[path = "audio.rs"]
pub mod audio;
// 渲染溯源（程序指纹、适配器、编码器）与换入前的画面漂移守卫：`studio_cli::work::provenance`。
#[path = "provenance.rs"]
pub mod provenance;

use crate::adapter::{coverage, AdaptError, AdaptOptions, FrameLayer, SceneFrames};
use crate::diag::{exit, Failure, Notice, Partial};
use crate::imaging::{
    compose_strip, cover_score, effect_metrics, is_uniform, sha256_hex, FrameDigest,
};
use crate::input::{safe_dir_id, Env, Prepared};
use crate::layers::{self, Loaded};
use crate::timespec::{default_strip_ticks, TimeSpec};

pub const REPORT_VERSION: u32 = 1;
pub const PREVIEW: &str = "preview.mp4";
pub const COVER: &str = "cover.png";
pub const FILMSTRIP: &str = "filmstrip.png";
pub const SCENE: &str = "scene.json";
pub const REPORT: &str = "report.json";

/// 封面怎么选。
#[derive(Clone, Debug, PartialEq)]
pub enum CoverSpec {
    /// 在视频遍历中按固定步长取至多 [`COVER_SAMPLES`] 帧候选，对每个候选用同一相机渲染只含环境与方块的背景帧，
    /// 按 [`cover_score`]（按差异强度加权的覆盖率，覆盖过满递减）取最高分，同分取最早。不看粒子数，
    /// 展示体、模型、分层轨道、粒子一视同仁；封面就是视频里的那一帧，不额外重渲染整段。
    Auto,
    /// 指定时刻（tick 可为小数），直接渲染该时刻。
    At(TimeSpec),
    /// 只在这些关键时刻（就近对齐到视频帧）里按同一评分挑选。
    Among(Vec<TimeSpec>),
}

/// 自动封面的候选帧上限（每个候选多一次背景渲染与一次 CPU 比较）。
pub const COVER_SAMPLES: u32 = 48;

/// 选中的封面帧。
#[derive(Clone, Debug)]
pub struct CoverPick {
    pub index: u32,
    pub tick: f64,
    pub particles: usize,
    pub ratio: f64,
    pub salience: f64,
    pub score: f64,
    pub image: Image,
}

/// 视频遍历中的封面评估器：候选帧升序，逐个比较。
#[derive(Clone, Debug, Default)]
pub struct CoverPicker {
    candidates: Vec<u32>,
    next: usize,
    pub evaluated: u32,
    pub best: Option<CoverPick>,
}

impl CoverPicker {
    /// 固定步长：`stride = ceil(frames / COVER_SAMPLES)`，含首帧与末帧。
    pub fn stride(frames: u32) -> Self {
        let stride = frames.div_ceil(COVER_SAMPLES).max(1);
        let mut c: Vec<u32> = (0..frames).step_by(stride as usize).collect();
        if frames > 0 && c.last() != Some(&(frames - 1)) {
            c.push(frames - 1);
        }
        Self::with(c)
    }

    pub fn with(mut candidates: Vec<u32>) -> Self {
        candidates.sort_unstable();
        candidates.dedup();
        Self {
            candidates,
            ..Default::default()
        }
    }

    pub fn wants(&mut self, index: u32) -> bool {
        while self.next < self.candidates.len() && self.candidates[self.next] < index {
            self.next += 1;
        }
        self.candidates.get(self.next) == Some(&index)
    }

    pub fn offer(&mut self, pick: CoverPick) {
        self.evaluated += 1;
        if self.best.as_ref().is_none_or(|b| pick.score > b.score) {
            self.best = Some(pick);
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub msaa: u32,
    pub codec: VideoCodec,
    pub bitrate_kbps: Option<u32>,
    pub adapt: AdaptOptions,
    /// 封面选择，见 [`CoverSpec`]。
    pub cover: CoverSpec,
    /// 条带时刻；`None` 取 `strip_count` 段中点。
    pub strip: Option<Vec<TimeSpec>>,
    pub strip_count: u32,
    /// 条带缩略高度；`None` 为输出高度的一半。
    pub thumb_height: Option<u32>,
    /// 场景有警告（未知字段、未渲染扩展等）即失败。
    pub strict: bool,
    /// 允许用不同内容覆盖已存在的同 id 作品。
    pub replace: bool,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 720,
            fps: 30,
            msaa: 4,
            codec: VideoCodec::Auto,
            bitrate_kbps: None,
            adapt: AdaptOptions::default(),
            cover: CoverSpec::Auto,
            strip: None,
            strip_count: 6,
            thumb_height: None,
            strict: false,
            replace: false,
        }
    }
}

impl RenderConfig {
    pub fn validate(&self) -> Result<(), Failure> {
        if self.width < 16 || self.height < 16 || self.width > 7680 || self.height > 4320 {
            return Err(Failure::usage(format!(
                "尺寸 {}x{} 超出 16..=7680 × 16..=4320",
                self.width, self.height
            )));
        }
        if !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return Err(Failure::usage(format!(
                "H.264 需要偶数宽高，当前 {}x{}",
                self.width, self.height
            )));
        }
        if !(1..=240).contains(&self.fps) {
            return Err(Failure::usage(format!(
                "fps 必须在 1..=240，当前 {}",
                self.fps
            )));
        }
        if self.msaa != 1 && self.msaa != 4 {
            return Err(Failure::usage(format!(
                "--msaa 只能是 1 或 4，当前 {}",
                self.msaa
            )));
        }
        if self.strip_count == 0 || self.strip_count > 32 {
            return Err(Failure::usage("--strip-count 必须在 1..=32"));
        }
        Ok(())
    }

    fn thumb_h(&self) -> u32 {
        self.thumb_height
            .unwrap_or(self.height / 2)
            .clamp(8, self.height)
    }
}

fn codec_name(c: VideoCodec) -> &'static str {
    match c {
        VideoCodec::Auto => "auto",
        VideoCodec::VideoToolbox => "h264_videotoolbox",
        VideoCodec::Libx264 => "libx264",
        VideoCodec::Mpeg4 => "mpeg4",
    }
}

fn blend_name(b: ParticleBlend) -> &'static str {
    match b {
        ParticleBlend::Alpha => "alpha",
        ParticleBlend::TranslucentCutout => "cutout-alpha",
        ParticleBlend::Additive => "additive",
    }
}

fn render_failure(e: RenderError) -> Failure {
    let (stage, code) = match &e {
        RenderError::NoAdapter | RenderError::RequestDevice(_) => ("render", "gpu_unavailable"),
        RenderError::FfmpegNotFound(_) => ("encode", "ffmpeg_not_found"),
        RenderError::EncoderUnavailable(_) => ("encode", "encoder_unavailable"),
        RenderError::Ffmpeg { .. } => ("encode", "ffmpeg_failed"),
        RenderError::Io(_) => ("io", "io_error"),
        RenderError::Png(_) => ("io", "png_error"),
        _ => ("render", "render_error"),
    };
    let mut f = Failure::new(stage, exit::RUNTIME, code, e.to_string());
    if let RenderError::Ffmpeg { stderr, .. } = &e {
        if let Some(serde_json::Value::Object(m)) = f.errors.first_mut() {
            m.insert("stderr".into(), Value::String(stderr.clone()));
        }
    }
    match code {
        "ffmpeg_not_found" => f.hint("安装 ffmpeg 或设置 STUDIO_FFMPEG"),
        "gpu_unavailable" => {
            f.hint("需要可用的 GPU 适配器（macOS 上为 Metal）；可用 WGPU_BACKEND 指定后端")
        }
        _ => f,
    }
}

fn adapt_failure(e: AdaptError) -> Failure {
    match e {
        AdaptError::Sim(s) => {
            Failure::new("render", exit::RUNTIME, "simulation_error", s.to_string())
        }
        AdaptError::Layer { layer, message } => Failure::new(
            "render",
            exit::RUNTIME,
            "layer_error",
            format!("{layer}: {message}"),
        ),
        AdaptError::Render(message) => {
            Failure::new("render", exit::RUNTIME, "render_error", message)
        }
    }
}

fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

/// 视频遍历中收集的统计。
#[derive(Clone, Debug, Default)]
pub struct VideoStats {
    pub frames: u32,
    pub peak_particles: usize,
    pub peak_index: u32,
    pub peak_tick: f64,
    pub mean_particles: f64,
    pub frames_with_particles: u32,
    pub blank_frames: u32,
    /// 旧帧 draw call + 扩展 draw call + 叠层（有叠层时 1）。
    pub max_draw_calls: u32,
    pub peak_ext_draws: u32,
    pub peak_ext_triangles: u64,
    pub frames_screen_overlay: u32,
    pub frame_digest: String,
    pub codec: Option<VideoCodec>,
    pub cover: Option<CoverPicker>,
}

/// 一个会话持有同一个 Renderer，批量任务在进程内复用（GPU 初始化与编码器探测只付一次）。
pub struct Session {
    pub cfg: RenderConfig,
    pub env: Env,
    renderer: Option<Renderer>,
}

impl Session {
    pub fn new(cfg: RenderConfig, env: Env) -> Self {
        Self {
            cfg,
            env,
            renderer: None,
        }
    }

    pub fn renderer(&mut self) -> Result<&mut Renderer, Failure> {
        if self.renderer.is_none() {
            let r = Renderer::new(RendererConfig {
                width: self.cfg.width,
                height: self.cfg.height,
                msaa_samples: self.cfg.msaa,
                ..Default::default()
            })
            .map_err(render_failure)?;
            self.renderer = Some(r);
        }
        Ok(self.renderer.as_mut().expect("renderer initialized"))
    }

    pub fn adapter_summary(&self) -> Option<String> {
        self.renderer.as_ref().map(Renderer::adapter_summary)
    }

    fn adapter_name(&self) -> Option<String> {
        self.renderer
            .as_ref()
            .map(|r| r.adapter_info().name.clone())
    }

    /// 发生 panic 后丢弃 Renderer，下一任务重新创建。
    pub fn discard_renderer(&mut self) {
        self.renderer = None;
    }

    /// 统一的 scene → frame 转换器：挂上分层实例（[`Loaded::take_layers`]）并做 GPU 准备。
    /// 准备失败时已释放层的 GPU 资源。
    pub fn frames_for(
        &mut self,
        p: &Prepared,
        layers: Vec<Box<dyn FrameLayer>>,
    ) -> Result<SceneFrames, Failure> {
        let mut frames = SceneFrames::new(p.scene.clone(), self.cfg.adapt);
        for l in layers {
            frames.add_layer(l);
        }
        let r = self.renderer()?;
        if let Err(e) = frames.prepare(r) {
            frames.release(r);
            return Err(adapt_failure(e));
        }
        Ok(frames)
    }

    /// 用一个作品的转换器做事，无论成功失败都释放层的 GPU 资源（批量复用同一 Renderer，不串到下一个作品）。
    fn with_frames<T>(
        &mut self,
        p: &Prepared,
        layers: Vec<Box<dyn FrameLayer>>,
        f: impl FnOnce(&mut Self, &mut SceneFrames) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let mut frames = self.frames_for(p, layers)?;
        let out = f(self, &mut frames);
        if let Some(r) = self.renderer.as_mut() {
            frames.release(r);
        }
        out
    }

    /// 场景 + 本次渲染选项的全部警告（SDK 警告、未渲染内容、分层静态与运行中警告、关闭粒子）。
    pub fn notices(
        &self,
        p: &Prepared,
        loaded: &Loaded,
        frames: Option<&SceneFrames>,
    ) -> Vec<Value> {
        let mut out: Vec<Value> = p.sdk_warnings.clone();
        let mut claims = loaded.claims();
        if let Some(f) = frames {
            claims.extend(f.claims());
        }
        let mut list = coverage(&p.raw, &p.core_warnings, &claims, &p.scene, &self.cfg.adapt);
        list.extend(loaded.notices.iter().cloned());
        if let Some(f) = frames {
            for n in f.layer_notices() {
                if !list.contains(&n) {
                    list.push(n);
                }
            }
        }
        out.extend(list.iter().map(Notice::to_value));
        out
    }

    fn strict_check(&self, warnings: &[Value]) -> Result<(), Failure> {
        if self.cfg.strict && !warnings.is_empty() {
            let mut f = Failure::with_errors("core", exit::INVALID, warnings.to_vec())
                .hint("--strict：警告视为错误");
            f.errors.insert(
                0,
                json!({"code": "strict_warnings", "message": format!("--strict：场景有 {} 条警告", warnings.len())}),
            );
            return Err(f);
        }
        Ok(())
    }

    /// 渲染一帧已映射好的渲染帧：各层上传本帧网格，旧帧 + 扩展帧一起 `render_ext_into`。
    fn draw_into(
        &mut self,
        frames: &mut SceneFrames,
        rf: &mut RenderFrame,
        img: &mut Image,
    ) -> Result<(), Failure> {
        let r = self.renderer()?;
        frames.draw(r, rf, img).map_err(adapt_failure)
    }

    /// 同一相机只画环境、方块与全屏叠加（旧式叠加实例 + 同一份 `ScreenOverlay`）的背景帧
    /// （`rf` 中的效果几何被清掉，扩展绘制不画）。
    fn draw_backdrop(
        &mut self,
        frames: &SceneFrames,
        rf: &mut RenderFrame,
    ) -> Result<Image, Failure> {
        rf.particles.clear();
        rf.cubes.truncate(frames.backdrop_cubes());
        rf.meshes.clear();
        rf.meshes.extend_from_slice(frames.screen_overlays());
        let ext = ExtFrame {
            overlay: frames.screen_overlay(),
            ..ExtFrame::default()
        };
        self.renderer()?
            .render_ext(rf, &ext)
            .map_err(render_failure)
    }

    /// 渲染任意时刻（tick），按时间升序求值以避免重复仿真，返回顺序与输入一致。
    pub fn render_ticks(
        &mut self,
        frames: &mut SceneFrames,
        ticks: &[f64],
    ) -> Result<Vec<(Image, usize)>, Failure> {
        let mut order: Vec<usize> = (0..ticks.len()).collect();
        order.sort_by(|&a, &b| ticks[a].total_cmp(&ticks[b]));
        let mut out: Vec<Option<(Image, usize)>> = vec![None; ticks.len()];
        let mut rf = RenderFrame::default();
        for i in order {
            let info = frames.frame_at(ticks[i], &mut rf).map_err(adapt_failure)?;
            let mut img = Image::default();
            self.draw_into(frames, &mut rf, &mut img)?;
            out[i] = Some((img, info.particles));
        }
        Ok(out
            .into_iter()
            .map(|x| x.expect("every tick rendered"))
            .collect())
    }

    /// 流式渲染整段视频到 `path`（编码器自带临时文件 + 原子改名）。给了 `picker` 时同时评估封面候选帧。
    pub fn encode_video(
        &mut self,
        frames: &mut SceneFrames,
        path: &Path,
        mut picker: Option<CoverPicker>,
    ) -> Result<VideoStats, Failure> {
        let d = frames.scene().duration_ticks;
        let clock = FrameClock::new(self.cfg.fps, d).map_err(|e| Failure::usage(e.to_string()))?;
        let n = clock.frame_count();
        let opts = VideoOptions {
            fps: self.cfg.fps,
            codec: self.cfg.codec,
            bitrate_kbps: self.cfg.bitrate_kbps,
            ffmpeg: None,
        };
        let (w, h) = (self.cfg.width, self.cfg.height);
        let mut encoder = VideoEncoder::create(path, w, h, &opts).map_err(render_failure)?;
        let mut stats = VideoStats {
            codec: Some(encoder.codec()),
            ..Default::default()
        };
        let mut hasher = FrameDigest::default();
        let mut rf = RenderFrame::default();
        let mut img = Image::default();
        let mut sum = 0u64;
        for i in 0..n {
            let info = frames
                .frame_for(&clock, i, &mut rf)
                .map_err(adapt_failure)?;
            self.draw_into(frames, &mut rf, &mut img)?;
            let r = self.renderer()?;
            let es = r.ext_stats();
            stats.max_draw_calls = stats
                .max_draw_calls
                .max(r.stats().draw_calls + es.draw_calls + u32::from(es.overlay));
            stats.peak_ext_draws = stats.peak_ext_draws.max(es.draws);
            stats.peak_ext_triangles = stats.peak_ext_triangles.max(es.triangles);
            stats.frames_screen_overlay += u32::from(es.overlay);
            hasher.update(&img.data);
            if is_uniform(&img) {
                stats.blank_frames += 1;
            }
            if info.particles > 0 {
                stats.frames_with_particles += 1;
            }
            if info.particles > stats.peak_particles || i == 0 {
                stats.peak_particles = info.particles;
                stats.peak_index = i;
                stats.peak_tick = info.tick;
            }
            sum += info.particles as u64;
            encoder.write_frame(&img).map_err(render_failure)?;
            if let Some(pk) = picker.as_mut() {
                if !pk.wants(i) {
                    continue;
                }
                let backdrop = self.draw_backdrop(frames, &mut rf)?;
                let m = effect_metrics(&img, &backdrop, 2);
                let (ratio, salience, score) = (m.ratio, m.salience, cover_score(&m));
                if pk.best.as_ref().is_none_or(|b| score > b.score) {
                    pk.offer(CoverPick {
                        index: i,
                        tick: info.tick,
                        particles: info.particles,
                        ratio,
                        salience,
                        score,
                        image: img.clone(),
                    });
                } else {
                    pk.evaluated += 1;
                }
            }
        }
        encoder.finish().map_err(render_failure)?;
        stats.cover = picker;
        stats.frames = n;
        stats.mean_particles = sum as f64 / f64::from(n.max(1));
        stats.frame_digest = hasher.finish();
        Ok(stats)
    }

    fn strip_ticks(&self, duration: u32) -> Result<Vec<f64>, Failure> {
        match &self.cfg.strip {
            Some(list) => list
                .iter()
                .map(|t| t.resolve(duration))
                .collect::<Result<_, _>>()
                .map_err(Failure::usage),
            None => Ok(default_strip_ticks(duration, self.cfg.strip_count)),
        }
    }

    /// 生成作品目录内容到 `dir`，返回报告（尚未写盘）。给了音效时，视频编码完成后在同一临时目录里混音，
    /// 有声 MP4 成为 `preview.mp4`（视频流原样复制）；混音失败整个作品失败，不会换入。
    fn build_work(
        &mut self,
        p: &Prepared,
        loaded: &mut Loaded,
        dir: &Path,
        sound: Option<(&audio::AudioSpec, audio::Extracted)>,
    ) -> Result<Value, Failure> {
        let audio_notices: Vec<Value> = sound
            .as_ref()
            .map(|(_, ex)| ex.notices.iter().map(Notice::to_value).collect())
            .unwrap_or_default();
        let mut early = self.notices(p, loaded, None);
        early.extend(audio_notices.iter().cloned());
        self.strict_check(&early)?;
        let d = p.scene.duration_ticks;
        let strip_ticks = self.strip_ticks(d)?;
        let clock = FrameClock::new(self.cfg.fps, d).map_err(|e| Failure::usage(e.to_string()))?;
        let n = clock.frame_count();
        let (picker, cover_at, selection) = match &self.cfg.cover {
            CoverSpec::Auto => (Some(CoverPicker::stride(n)), None, "auto"),
            CoverSpec::At(t) => (
                None,
                Some(t.resolve(d).map_err(Failure::usage)?),
                "explicit",
            ),
            CoverSpec::Among(list) => {
                let mut idx = Vec::new();
                for t in list {
                    let tick = t.resolve(d).map_err(Failure::usage)?;
                    let i = (tick * f64::from(self.cfg.fps) / 20.0).round() as u32;
                    idx.push(i.min(n.saturating_sub(1)));
                }
                (Some(CoverPicker::with(idx)), None, "candidates")
            }
        };
        std::fs::write(dir.join(SCENE), &p.bytes)
            .map_err(|e| Failure::io("io", "写 scene.json", e))?;

        let mut report = self.with_frames(p, loaded.take_layers(), |s, frames| {
            let vs = s.encode_video(frames, &dir.join(PREVIEW), picker)?;
            let pick = match cover_at {
                Some(t) => {
                    let mut rf = RenderFrame::default();
                    let info = frames.frame_at(t, &mut rf).map_err(adapt_failure)?;
                    let mut img = Image::default();
                    s.draw_into(frames, &mut rf, &mut img)?;
                    let backdrop = s.draw_backdrop(frames, &mut rf)?;
                    let m = effect_metrics(&img, &backdrop, 2);
                    CoverPick {
                        index: u32::MAX,
                        tick: info.tick,
                        particles: info.particles,
                        ratio: m.ratio,
                        salience: m.salience,
                        score: cover_score(&m),
                        image: img,
                    }
                }
                None => vs
                    .cover
                    .as_ref()
                    .and_then(|c| c.best.clone())
                    .ok_or_else(|| {
                        Failure::new(
                            "render",
                            exit::RUNTIME,
                            "cover_unavailable",
                            "没有可用的封面候选帧",
                        )
                    })?,
            };
            let evaluated = vs.cover.as_ref().map_or(1, |c| c.evaluated);
            let cover_png = pick.image.encode_png().map_err(render_failure)?;
            std::fs::write(dir.join(COVER), &cover_png)
                .map_err(|e| Failure::io("io", "写 cover.png", e))?;

            let strip_frames = s.render_ticks(frames, &strip_ticks)?;
            let imgs: Vec<Image> = strip_frames.iter().map(|(i, _)| i.clone()).collect();
            let strip = compose_strip(&imgs, s.cfg.thumb_h());
            let strip_png = strip.encode_png().map_err(render_failure)?;
            std::fs::write(dir.join(FILMSTRIP), &strip_png)
                .map_err(|e| Failure::io("io", "写 filmstrip.png", e))?;

            // 运行中才出现的层警告（如某帧超出预算被丢弃）在这里并入，--strict 再查一次，失败则不换入作品目录。
            let mut warnings = s.notices(p, loaded, Some(frames));
            warnings.extend(audio_notices.iter().cloned());
            s.strict_check(&warnings)?;
            let has_effects = !p.scene.emitters.is_empty()
                || !p.scene.displays.is_empty()
                || frames.layer_count() > 0;
            if vs.blank_frames > 0 {
                warnings.push(
                    Notice::new(
                        "blank_frames",
                        "",
                        format!("{} 帧是单一颜色的空画面", vs.blank_frames),
                    )
                    .to_value(),
                );
            }
            if s.cfg.adapt.particles && !p.scene.emitters.is_empty() && vs.peak_particles == 0 {
                warnings.push(
                    Notice::new(
                        "no_visible_particles",
                        "emitters",
                        "整段视频没有可见粒子".into(),
                    )
                    .to_value(),
                );
            }
            if has_effects && pick.ratio < 0.0005 {
                warnings.push(
                    Notice::new(
                        "cover_without_effects",
                        "",
                        format!(
                            "封面中特效像素占比 {:.4}%，几乎看不到特效",
                            pick.ratio * 100.0
                        ),
                    )
                    .to_value(),
                );
            }

            let mut stats = json!({
                "frames": vs.frames,
                "durationSeconds": round(f64::from(d) / 20.0, 3),
                "blocks": p.scene.blocks.len(),
                "emitters": p.scene.emitters.len(),
                "displays": p.scene.displays.len(),
                "peakParticles": vs.peak_particles,
                "peakParticlesTick": round(vs.peak_tick, 4),
                "meanParticles": round(vs.mean_particles, 2),
                "framesWithParticles": vs.frames_with_particles,
                "blankFrames": vs.blank_frames,
                "maxDrawCalls": vs.max_draw_calls,
                "frameDigest": vs.frame_digest,
                "cover": {
                    "tick": round(pick.tick, 4),
                    "frame": (pick.index != u32::MAX).then_some(pick.index),
                    "selection": selection,
                    "candidatesEvaluated": evaluated,
                    "score": round(pick.score, 6),
                    "particles": pick.particles,
                    "effectPixelRatio": round(pick.ratio, 4),
                    "salience": round(pick.salience, 4),
                    "sha256": sha256_hex(&cover_png),
                },
                "filmstrip": {
                    "ticks": strip_ticks.iter().map(|t| round(*t, 4)).collect::<Vec<_>>(),
                    "particles": strip_frames.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
                    "thumbHeight": s.cfg.thumb_h(),
                    "sha256": sha256_hex(&strip_png),
                },
                "video": {
                    "codec": vs.codec.map(codec_name),
                    "frames": vs.frames,
                    "fps": s.cfg.fps,
                },
            });
            if loaded.present {
                stats["layers"] = Value::Array(frames.layer_reports());
                stats["extDraw"] = json!({
                    "peakDraws": vs.peak_ext_draws,
                    "peakTriangles": vs.peak_ext_triangles,
                    "framesScreenOverlay": vs.frames_screen_overlay,
                });
            }
            Ok(s.report(p, loaded, "preview", stats, warnings, None))
        })?;
        if let Some((spec, ex)) = sound {
            let section = audio::mix(dir, p, spec, ex, &self.env)?;
            report["artifacts"]["audio"] = json!(audio::WAV);
            report["artifacts"]["audioReport"] = json!(audio::MIX_REPORT);
            report["artifacts"]["audioCues"] = json!(audio::CUES);
            report["artifacts"]["audioConfig"] = json!(audio::CONFIG);
            report["audio"] = section;
        }
        Ok(report)
    }

    fn report(
        &self,
        p: &Prepared,
        loaded: &Loaded,
        status: &str,
        stats: Value,
        warnings: Vec<Value>,
        error: Option<Value>,
    ) -> Value {
        let mut r = json!({
            "version": REPORT_VERSION,
            "id": p.scene.id,
            "title": p.title,
            "seed": p.scene.seed,
            "fps": self.cfg.fps,
            "width": self.cfg.width,
            "height": self.cfg.height,
            "durationTicks": p.scene.duration_ticks,
            "sceneSha256": p.sha256,
            "artifacts": if status == "preview" {
                json!({ "preview": PREVIEW, "cover": COVER, "filmstrip": FILMSTRIP, "scene": SCENE })
            } else {
                json!({ "scene": SCENE })
            },
            "warnings": warnings,
            "status": status,
            "stats": stats,
            "source": p.source,
            "render": self.render_info(),
        });
        if loaded.present {
            // 场景 + 全部分层依赖的合成哈希；版本冲突按它判断（依赖文件改了也算新版本）。
            r["inputsSha256"] = json!(loaded.inputs_sha256);
            r["dependencies"] = loaded.dependencies_json();
        }
        if let Some(e) = error {
            r["error"] = e;
        }
        let codec = r["stats"]["video"]["codec"].clone();
        r["render"]["provenance"]["encoder"]["codec"] = codec;
        r
    }

    fn render_info(&self) -> Value {
        json!({
            "engine": "studio-render",
            "tool": format!("studio-cli {}", env!("CARGO_PKG_VERSION")),
            "adapter": self.adapter_name(),
            "msaa": self.cfg.msaa,
            "particles": self.cfg.adapt.particles,
            "particleBlend": blend_name(self.cfg.adapt.particle_blend),
            "particleShape": "square-billboard",
            "ground": "infinite-plane",
            "verified": false,
            "note": "离线 GPU 预览，未与 Minecraft 实机逐像素比对",
            "provenance": provenance::describe(&self.cfg, self.renderer.as_ref().map(Renderer::adapter_info)),
        })
    }

    /// 渲染一个作品到 `<out>/<id>/`。返回给 stdout 的结果 JSON（含耗时等不可重现信息）。
    pub fn render_work(
        &mut self,
        input: Result<Prepared, Failure>,
        out: &Path,
    ) -> (Value, Option<Failure>) {
        self.render_work_with(input, out, None)
    }

    /// 同 [`Session::render_work`]，可带音效配置（`--audio`）。没有配置时行为与产物逐字节不变。
    pub fn render_work_with(
        &mut self,
        input: Result<Prepared, Failure>,
        out: &Path,
        sound: Option<&audio::AudioSpec>,
    ) -> (Value, Option<Failure>) {
        let t0 = Instant::now();
        let p = match input {
            Ok(p) => p,
            Err(f) => {
                let dir = self.write_failed(out, &f, None);
                return (failed_result(&f, dir, t0), Some(f));
            }
        };
        let final_dir = out.join(&p.scene.id);
        let mut loaded = match layers::load(&p, &self.env) {
            Ok(l) => l,
            Err(mut f) => {
                f.partial = Some(Partial {
                    id: Some(p.scene.id.clone()),
                    title: Some(p.title.clone()),
                    seed: Some(p.scene.seed),
                    duration_ticks: Some(p.scene.duration_ticks),
                    bytes: Some(p.bytes.clone()),
                });
                let dir = self.write_failed(out, &f, Some(&p));
                return (failed_result(&f, dir, t0), Some(f));
            }
        };
        let extracted = match sound
            .map(|spec| {
                audio::probe(&self.env, spec)?;
                audio::extract(&p, spec).map(|ex| (spec, ex))
            })
            .transpose()
        {
            Ok(x) => x,
            Err(mut f) => {
                f.partial = Some(Partial {
                    id: Some(p.scene.id.clone()),
                    title: Some(p.title.clone()),
                    seed: Some(p.scene.seed),
                    duration_ticks: Some(p.scene.duration_ticks),
                    bytes: Some(p.bytes.clone()),
                });
                let dir = self.write_failed(out, &f, Some(&p));
                return (failed_result(&f, dir, t0), Some(f));
            }
        };
        if let Err(f) = self.check_conflict(&final_dir, &p, &loaded, sound) {
            return (failed_result(&f, None, t0), Some(f));
        }
        let result = (|| {
            std::fs::create_dir_all(out)
                .map_err(|e| Failure::io("io", &format!("创建 {}", out.display()), e))?;
            let tmp = out.join(format!(".{}.partial-{}", p.scene.id, std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir(&tmp)
                .map_err(|e| Failure::io("io", &format!("创建 {}", tmp.display()), e))?;
            let built = self
                .build_work(&p, &mut loaded, &tmp, extracted)
                .and_then(|report| {
                    provenance::guard(&final_dir, &report, self.cfg.replace)?;
                    write_json(&tmp.join(REPORT), &report)?;
                    install(&tmp, &final_dir).map_err(|e| Failure::io("io", "换入作品目录", e))?;
                    Ok(report)
                });
            if built.is_err() {
                let _ = std::fs::remove_dir_all(&tmp);
            }
            built
        })();
        match result {
            Ok(report) => {
                let mut res = json!({
                    "ok": true,
                    "id": p.scene.id,
                    "title": p.title,
                    "status": "preview",
                    "dir": final_dir,
                    "report": final_dir.join(REPORT),
                    "artifacts": report["artifacts"],
                    "warnings": report["warnings"],
                    "stats": report["stats"],
                    "adapter": self.adapter_summary(),
                    "provenance": report["render"]["provenance"],
                    "elapsedMs": t0.elapsed().as_millis() as u64,
                });
                if let Some(a) = report.get("audio") {
                    res["audio"] = json!({
                        "status": a["status"], "inputsSha256": a["inputsSha256"], "summary": a["summary"],
                        "distribution": a["distribution"], "preview": a["outputs"]["preview"],
                        "wav": a["outputs"]["wav"], "verify": a["mix"]["verify"],
                    });
                }
                (res, None)
            }
            Err(mut f) => {
                if f.partial.is_none() {
                    f.partial = Some(Partial {
                        id: Some(p.scene.id.clone()),
                        title: Some(p.title.clone()),
                        seed: Some(p.scene.seed),
                        duration_ticks: Some(p.scene.duration_ticks),
                        bytes: Some(p.bytes.clone()),
                    });
                }
                let dir = self.write_failed(out, &f, Some(&p));
                (failed_result(&f, dir, t0), Some(f))
            }
        }
    }

    fn check_conflict(
        &self,
        final_dir: &Path,
        p: &Prepared,
        loaded: &Loaded,
        sound: Option<&audio::AudioSpec>,
    ) -> Result<(), Failure> {
        if !final_dir.exists() || self.cfg.replace {
            return Ok(());
        }
        let existing: Option<Value> = std::fs::read(final_dir.join(REPORT))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        // 有分层时比较场景 + 依赖的合成哈希；旧报告没有该字段时退回场景哈希。
        let content = |r: &Value| {
            r.get("inputsSha256")
                .or_else(|| r.get("sceneSha256"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let mine_content = if loaded.present {
            loaded.inputs_sha256.clone()
        } else {
            p.sha256.clone()
        };
        let same = existing.as_ref().and_then(content).as_deref() == Some(mine_content.as_str());
        let failed = existing
            .as_ref()
            .and_then(|r| r.get("status"))
            .and_then(Value::as_str)
            == Some("failed");
        if failed {
            return Ok(());
        }
        let settings = |r: &Value| {
            json!([
                r["width"],
                r["height"],
                r["fps"],
                r["render"]["msaa"],
                r["render"]["particles"],
                r["render"]["particleBlend"]
            ])
        };
        let mine = settings(&json!({
            "width": self.cfg.width, "height": self.cfg.height, "fps": self.cfg.fps, "render": self.render_info(),
        }));
        // 音效是作品内容的一部分：任一侧有音效时比较音效输入摘要（配置 + 音源包），没有音效的旧作品保持原判断。
        let audio_of = |r: &Value| r["audio"]["inputsSha256"].as_str().map(str::to_string);
        let mine_audio = sound.map(|a| a.inputs_sha256.clone());
        let what = match &existing {
            Some(r) if same && settings(r) == mine && audio_of(r) == mine_audio => return Ok(()),
            Some(r) if same && settings(r) == mine => format!(
                "同一场景已有{}的版本（audio.inputsSha256={}，本次 {}）",
                if audio_of(r).is_some() {
                    "带音效"
                } else {
                    "无音效"
                },
                audio_of(r).unwrap_or_else(|| "无".into()),
                mine_audio.clone().unwrap_or_else(|| "无音效".into())
            ),
            Some(r) if same => format!(
                "同一场景已用不同渲染设置出片（[w,h,fps,msaa,particles,blend]={}，本次 {mine}）",
                settings(r)
            ),
            Some(r) => format!(
                "已有不同内容的版本（sceneSha256={}{}）",
                r.get("sceneSha256").and_then(Value::as_str).unwrap_or("?"),
                r.get("inputsSha256")
                    .and_then(Value::as_str)
                    .map(|h| format!("，inputsSha256={h}"))
                    .unwrap_or_default()
            ),
            None => "目录已存在且不是作品目录".to_string(),
        };
        Err(Failure::new(
            "output",
            exit::USAGE,
            "version_conflict",
            format!(
                "{}：{what}，本次 sceneSha256={}{}",
                final_dir.display(),
                p.sha256,
                if loaded.present {
                    format!("，inputsSha256={}", loaded.inputs_sha256)
                } else {
                    String::new()
                }
            ),
        )
        .hint("用 --id 另存为新版本，或加 --replace 覆盖"))
    }

    /// 写 `status: failed` 报告。不覆盖已有的成功版本；id 未知或不安全时不写。
    fn write_failed(&self, out: &Path, f: &Failure, p: Option<&Prepared>) -> Option<PathBuf> {
        let partial = f.partial.as_ref()?;
        let id = partial.id.as_deref().filter(|id| safe_dir_id(id))?;
        let final_dir = out.join(id);
        if let Ok(b) = std::fs::read(final_dir.join(REPORT)) {
            if let Ok(r) = serde_json::from_slice::<Value>(&b) {
                if r.get("status").and_then(Value::as_str) == Some("preview") {
                    return None;
                }
            }
        } else if final_dir.exists() {
            return None;
        }
        let tmp = out.join(format!(".{id}.failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).ok()?;
        let bytes = partial.bytes.as_deref();
        if let Some(b) = bytes {
            std::fs::write(tmp.join(SCENE), b).ok()?;
        }
        let report = json!({
            "version": REPORT_VERSION,
            "id": id,
            "title": partial.title.clone().unwrap_or_else(|| id.to_string()),
            "seed": partial.seed,
            "fps": self.cfg.fps,
            "width": self.cfg.width,
            "height": self.cfg.height,
            "durationTicks": partial.duration_ticks,
            "sceneSha256": bytes.map(sha256_hex),
            "artifacts": if bytes.is_some() { json!({ "scene": SCENE }) } else { json!({}) },
            "warnings": f.warnings,
            "status": "failed",
            "stats": {},
            "source": p.map(|p| p.source.clone()),
            "render": self.render_info(),
            "error": { "stage": f.stage, "exitCode": f.exit, "errors": f.errors },
        });
        let ok =
            write_json(&tmp.join(REPORT), &report).is_ok() && install(&tmp, &final_dir).is_ok();
        if !ok {
            let _ = std::fs::remove_dir_all(&tmp);
            return None;
        }
        Some(final_dir)
    }

    /// 单独输出若干时刻的 PNG。
    pub fn render_pngs(
        &mut self,
        p: &Prepared,
        ticks: &[f64],
        paths: &[PathBuf],
    ) -> Result<Value, Failure> {
        let mut loaded = layers::load(p, &self.env)?;
        self.strict_check(&self.notices(p, &loaded, None))?;
        self.with_frames(p, loaded.take_layers(), |s, frames| {
            let imgs = s.render_ticks(frames, ticks)?;
            let warnings = s.notices(p, &loaded, Some(frames));
            s.strict_check(&warnings)?;
            let mut files = Vec::new();
            for ((img, particles), (path, tick)) in imgs.iter().zip(paths.iter().zip(ticks)) {
                let png = img.encode_png().map_err(render_failure)?;
                write_atomic(path, &png)?;
                files.push(json!({
                    "path": path, "tick": tick, "particles": particles,
                    "blank": is_uniform(img), "sha256": sha256_hex(&png),
                }));
            }
            let mut v = json!({ "ok": true, "id": p.scene.id, "files": files, "warnings": warnings, "sceneSha256": p.sha256 });
            s.attach_layers(&mut v, &loaded, frames);
            Ok(v)
        })
    }

    /// 单独输出关键帧条带。
    pub fn render_strip(&mut self, p: &Prepared, path: &Path) -> Result<Value, Failure> {
        let mut loaded = layers::load(p, &self.env)?;
        self.strict_check(&self.notices(p, &loaded, None))?;
        let ticks = self.strip_ticks(p.scene.duration_ticks)?;
        self.with_frames(p, loaded.take_layers(), |s, frames| {
            let imgs = s.render_ticks(frames, &ticks)?;
            let warnings = s.notices(p, &loaded, Some(frames));
            s.strict_check(&warnings)?;
            let strip = compose_strip(
                &imgs.iter().map(|(i, _)| i.clone()).collect::<Vec<_>>(),
                s.cfg.thumb_h(),
            );
            let png = strip.encode_png().map_err(render_failure)?;
            write_atomic(path, &png)?;
            let mut v = json!({
                "ok": true, "id": p.scene.id, "path": path, "ticks": ticks,
                "particles": imgs.iter().map(|(_, n)| *n).collect::<Vec<_>>(),
                "width": strip.width, "height": strip.height, "sha256": sha256_hex(&png),
                "warnings": warnings, "sceneSha256": p.sha256,
            });
            s.attach_layers(&mut v, &loaded, frames);
            Ok(v)
        })
    }

    /// 单独输出 MP4。
    pub fn render_video(&mut self, p: &Prepared, path: &Path) -> Result<Value, Failure> {
        let t0 = Instant::now();
        let mut loaded = layers::load(p, &self.env)?;
        self.strict_check(&self.notices(p, &loaded, None))?;
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| Failure::io("io", &format!("创建 {}", dir.display()), e))?;
        }
        self.with_frames(p, loaded.take_layers(), |s, frames| {
            let vs = s.encode_video(frames, path, None)?;
            let mut warnings = s.notices(p, &loaded, Some(frames));
            s.strict_check(&warnings)?;
            if vs.blank_frames > 0 {
                warnings.push(Notice::new("blank_frames", "", format!("{} 帧是单一颜色的空画面", vs.blank_frames)).to_value());
            }
            let mut v = json!({
                "ok": true, "id": p.scene.id, "path": path, "frames": vs.frames, "fps": s.cfg.fps,
                "codec": vs.codec.map(codec_name), "peakParticles": vs.peak_particles,
                "peakParticlesTick": vs.peak_tick, "blankFrames": vs.blank_frames, "frameDigest": vs.frame_digest,
                "warnings": warnings, "sceneSha256": p.sha256, "adapter": s.adapter_summary(),
                "elapsedMs": t0.elapsed().as_millis() as u64,
            });
            s.attach_layers(&mut v, &loaded, frames);
            Ok(v)
        })
    }

    fn attach_layers(&self, v: &mut Value, loaded: &Loaded, frames: &SceneFrames) {
        if loaded.present {
            v["inputsSha256"] = json!(loaded.inputs_sha256);
            v["dependencies"] = loaded.dependencies_json();
            v["layers"] = Value::Array(frames.layer_reports());
        }
    }
}

fn failed_result(f: &Failure, dir: Option<PathBuf>, t0: Instant) -> Value {
    let mut v = f.to_json();
    v["status"] = json!("failed");
    if let Some(p) = &f.partial {
        v["id"] = json!(p.id);
    }
    v["dir"] = json!(dir);
    v["elapsedMs"] = json!(t0.elapsed().as_millis() as u64);
    v
}

pub fn write_json(path: &Path, v: &Value) -> Result<(), Failure> {
    let mut s = serde_json::to_string_pretty(v).map_err(|e| Failure::io("io", "序列化 JSON", e))?;
    s.push('\n');
    std::fs::write(path, s).map_err(|e| Failure::io("io", &format!("写 {}", path.display()), e))
}

/// 先写同目录临时文件再改名。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| Failure::io("io", &format!("创建 {}", dir.display()), e))?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.partial", std::process::id()));
    std::fs::write(&tmp, bytes)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            Failure::io("io", &format!("写 {}", path.display()), e)
        })
}

/// 把完整的临时目录换成正式目录；旧版本先移开，换入成功后再删除。
fn install(tmp: &Path, final_dir: &Path) -> std::io::Result<()> {
    if final_dir.exists() {
        let name = final_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let old = final_dir.with_file_name(format!(".{name}.old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(final_dir, &old)?;
        if let Err(e) = std::fs::rename(tmp, final_dir) {
            let _ = std::fs::rename(&old, final_dir);
            return Err(e);
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    } else {
        std::fs::rename(tmp, final_dir)
    }
}
