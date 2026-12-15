//! `kind: "spatial-fx"`：地表投影预警贴花、连续 Ribbon 光带、观察者镜头效果（studio-spatial-fx）。
//!
//! - 地面：**取 core 场景本身**（`blocks` 顶面 + `groundY`），台阶和平台写在场景 `blocks` 里，贴花沿台阶投影，
//!   台阶同时出现在画面背景中。fx 文件自带的 `ground` 只用于 crate 自测，这里忽略（report 中注明）。
//! - 观察者：渲染相机即 `observer`（默认 fx 文件第一个观察者）；`visibleTo` 与镜头效果的受众按它过滤，
//!   billboard 光带朝向渲染相机。镜头震动 / FOV 冲击直接作用于本帧相机（影响之后的所有层与背景）；
//!   采样为恒等时相机原样保留（与无效果逐字节一致）。
//! - GPU 接线复用 `crates/render/examples/fx_wiring/spatial.rs`（[`super::fx_spatial`]）：每个 `FxMesh`
//!   写进层实例自己的动态扩展网格池（逐顶点颜色、原样 UV），材质取 `RenderHints`（混合、深度测试/写入、
//!   深度偏置、`double_sided` → 剔除、`sort_order`），与场景方块共用深度缓冲；闪白 / 暗角是
//!   studio-render 的 `ScreenOverlay`，只作用于本次渲染（即本观察者）。
//!
//! 摆放只支持 `offset`（贴花投影与列切分以整数格对齐），`yawDeg` / `scale` 会被拒绝。

use serde_json::{json, Value};
use studio_core::{Frame as CoreFrame, Scene};
use studio_render::{ExtFrame, Frame as RenderFrame, Renderer};
use studio_spatial_fx as sfx;

use super::fx_spatial::{self, SpatialFxBridge};
use super::{check_span, report_base, Common, Ctx, Fields, NoticeSet, SceneGround};
use crate::adapter::FrameLayer;
use crate::diag::Notice;

const FIELDS: &[&str] = &["scene", "observer"];
const FIDELITY: &[&str] = &[
    "贴花 / 光带为动态扩展网格：逐顶点颜色在 GPU 上连续插值，深度偏置、剔除、混合与 sort_order 取自 RenderHints，与场景方块共用深度缓冲（被遮挡）",
    "闪白 / 暗角为 studio-render ScreenOverlay，只作用于本观察者的这次渲染，在全部内容之后合成",
    "fx 文件自带的 ground 与 observers 的机位不使用：地面取 core 场景方块，镜头取 core 场景相机",
];

struct LayerGround {
    ground: SceneGround,
    offset: [f64; 3],
    column: Option<f64>,
}

impl sfx::Ground for LayerGround {
    fn height_at(&self, x: f64, z: f64) -> Option<f64> {
        Some(self.ground.height(x + self.offset[0], z + self.offset[2]) - self.offset[1])
    }
    fn column_size(&self) -> Option<f64> {
        self.column
    }
}

pub struct SpatialLayer {
    c: Common,
    fx_id: String,
    duration: f64,
    timeline: sfx::FxTimeline,
    observer: String,
    ground: LayerGround,
    acknowledged: Vec<String>,
    pending: Option<sfx::FxFrame>,
    bridge: SpatialFxBridge,
    notices: NoticeSet,
    frames_active: u32,
    peak_triangles: usize,
    peak_meshes: usize,
    peak_pool: usize,
    frames_camera: u32,
    frames_overlay: u32,
}

pub fn build(ctx: &mut Ctx, c: &Common, f: &Fields) -> Option<Box<dyn FrameLayer>> {
    f.deny_unknown(ctx, FIELDS);
    if c.yaw_deg != 0.0 || c.scale != 1.0 {
        ctx.error(
            "layer_bad_value",
            &c.path,
            "spatial-fx 轨道只支持 offset 摆放（贴花按整数格列投影），不支持 yawDeg / scale",
        );
    }
    let rel = f.str(ctx, "scene", true)?;
    let observer = f.str(ctx, "observer", false);
    let (_, bytes) = ctx.file(c, "scene", &rel)?;
    let scene = match sfx::FxScene::from_json(&String::from_utf8_lossy(&bytes)) {
        Ok(s) => s,
        Err(e) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.scene", c.path),
                format!("[{:?}] {}: {}", e.code, e.path, e.message),
            );
            return None;
        }
    };
    let timeline = match sfx::FxTimeline::from_scene(&scene) {
        Ok(t) => t,
        Err(e) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.scene", c.path),
                format!("[{:?}] {}: {}", e.code, e.path, e.message),
            );
            return None;
        }
    };
    let observer = observer
        .or_else(|| scene.observers.first().map(|o| o.id.clone()))
        .unwrap_or_else(|| "viewer".into());
    if !scene.observers.is_empty() && !scene.observers.iter().any(|o| o.id == observer) {
        ctx.error(
            "layer_bad_value",
            &format!("{}.observer", c.path),
            format!("fx 场景没有观察者 {observer:?}"),
        );
        return None;
    }
    let mut acknowledged = Vec::new();
    for e in scene
        .camera_effects
        .iter()
        .filter(|e| e.observer != observer)
    {
        acknowledged.push(format!(
            "info: 镜头效果 {} 只作用于观察者 {}，本次以 {observer} 的视角渲染，按设计不可见",
            e.id, e.observer
        ));
    }
    for d in scene.decals.iter().filter(|d| {
        d.visible_to
            .as_ref()
            .is_some_and(|v| !v.contains(&observer))
    }) {
        acknowledged.push(format!(
            "info: 贴花 {} 对 {observer} 不可见（visibleTo）",
            d.id
        ));
    }
    for r in scene.ribbons.iter().filter(|r| {
        r.visible_to
            .as_ref()
            .is_some_and(|v| !v.contains(&observer))
    }) {
        acknowledged.push(format!(
            "info: 光带 {} 对 {observer} 不可见（visibleTo）",
            r.id
        ));
    }
    let ground = SceneGround::from_scene(ctx.scene);
    let integral = c.offset[0].fract() == 0.0 && c.offset[2].fract() == 0.0;
    let column = (ground.grid_aligned && integral).then_some(1.0);
    if column.is_none() && !ctx.scene.blocks.is_empty() {
        acknowledged.push(
            "info: 场景方块或 offset 不在整数格上，地面按连续地形投影（台阶处按高度误差细分/丢弃）"
                .into(),
        );
    }
    check_span(ctx, c, scene.duration_ticks);
    Some(Box::new(SpatialLayer {
        c: c.clone(),
        fx_id: scene.id.clone(),
        duration: scene.duration_ticks,
        timeline,
        observer,
        ground: LayerGround {
            ground,
            offset: c.offset,
            column,
        },
        acknowledged,
        pending: None,
        bridge: SpatialFxBridge::new(),
        notices: NoticeSet::default(),
        frames_active: 0,
        peak_triangles: 0,
        peak_meshes: 0,
        peak_pool: 0,
        frames_camera: 0,
        frames_overlay: 0,
    }))
}

impl FrameLayer for SpatialLayer {
    fn name(&self) -> &str {
        &self.c.id
    }

    fn contribute(
        &mut self,
        _scene: &Scene,
        frame: &CoreFrame,
        out: &mut RenderFrame,
    ) -> Result<(), String> {
        let Some(t) = self.c.local_tick(frame.tick) else {
            self.pending = None;
            return Ok(());
        };
        let eye_w = out.camera.position.map(f64::from);
        let eye = self.c.to_layer(eye_w);
        let fxf = self.timeline.evaluate(
            t,
            &sfx::ViewContext {
                observer_id: &self.observer,
                eye: Some(sfx::Vec3::from_array(eye)),
            },
            &self.ground,
        );
        for d in &fxf.diagnostics {
            self.notices.push(Notice::new(
                &format!("spatial_fx.{}", d.code),
                &format!("{}.{}", self.c.path, d.source_id),
                d.message.clone(),
            ));
        }
        if !fxf.camera.is_identity() {
            let pose = sfx::CameraPose {
                eye: eye_w,
                target: out.camera.target.map(f64::from),
                fov_deg: f64::from(out.camera.fov_y_deg),
            };
            out.camera = fx_spatial::camera(&pose, &fxf.camera, &out.camera);
            self.frames_camera += 1;
        }
        self.pending = Some(fxf);
        Ok(())
    }

    fn upload(&mut self, _r: &mut Renderer, _out: &mut RenderFrame) -> Result<(), String> {
        Err("spatial-fx 轨道只能经扩展路径（upload_ext）渲染".into())
    }

    fn upload_ext(
        &mut self,
        r: &mut Renderer,
        _out: &mut RenderFrame,
        ext: &mut ExtFrame,
    ) -> Result<(), String> {
        let Some(fxf) = self.pending.take() else {
            return Ok(());
        };
        // 只支持 offset 摆放（build 中已拒绝 yawDeg / scale）：层矩阵 = T(offset)，
        // 等价于以 −offset 为相机相对原点。
        let origin = self.c.offset.map(|v| -v);
        self.bridge
            .append(r, &fxf, origin, ext)
            .map_err(|e| e.to_string())?;
        if !fxf.overlay.is_identity() {
            self.frames_overlay += 1;
        }
        if !fxf.meshes.is_empty() {
            self.frames_active += 1;
        }
        self.peak_triangles = self.peak_triangles.max(fxf.triangle_count);
        self.peak_meshes = self.peak_meshes.max(fxf.meshes.len());
        self.peak_pool = self.peak_pool.max(self.bridge.pool_len());
        Ok(())
    }

    fn release(&mut self, r: &mut Renderer) {
        self.pending = None;
        if self.bridge.clear(r).is_err() {
            // 已不在渲染器里的网格（渲染器被替换）无须再释放；池本身清空，之后按需重建。
            self.bridge = SpatialFxBridge::new();
        }
    }

    fn notices(&self) -> Vec<Notice> {
        self.notices.list()
    }

    fn report(&self) -> Value {
        report_base(
            &self.c,
            FIDELITY,
            &self.acknowledged,
            json!({
                "fxSceneId": self.fx_id,
                "durationTicks": self.duration,
                "observer": self.observer,
                "groundColumns": self.ground.column.is_some(),
                "framesActive": self.frames_active,
                "framesCameraEffect": self.frames_camera,
                "framesOverlay": self.frames_overlay,
                "peakMeshes": self.peak_meshes,
                "dynamicMeshPool": self.peak_pool,
                "peakTriangles": self.peak_triangles,
            }),
        )
    }
}
