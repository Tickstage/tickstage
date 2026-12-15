//! `kind: "choreography"`：编排时间线（studio-choreography）——方块人骨架、分阶段姿态、环绕/跟随/落点、
//! 部件替换与可见性。`Plan::sample` 的绘制清单中每项是单位立方体 `[-0.5,0.5]³` 的世界矩阵，直接映射为
//! render 的 `Cube`（变换 = 层矩阵 · 部件矩阵）。
//!
//! 观察者：`viewer`（默认 `spectator`）只用于可见性过滤；镜头始终是 core 场景相机。
//! 事件轨迹（sound / camera / cue）不是几何，本渲染不体现，默认作为警告列出，可用 `acknowledge: ["events"]` 确认。

use serde_json::{json, Value};
use studio_choreography::{parse_inputs, parse_timeline, Plan, Severity, Viewer};
use studio_core::{Frame as CoreFrame, Scene};
use studio_render::{BlendMode, Cube, Frame as RenderFrame, Mat4};

use super::{check_span, report_base, unrendered, Common, Ctx, Fields, NoticeSet};
use crate::adapter::FrameLayer;
use crate::diag::Notice;

const FIELDS: &[&str] = &["timeline", "inputs", "viewer"];
const FIDELITY: &[&str] = &[
    "部件 texture 是不透明字符串 id，未映射资产：按 color 纯色绘制",
    "建议镜头（Frame.camera）不使用，镜头始终取 core 场景相机",
];

pub struct ChoreoLayer {
    c: Common,
    plan: Plan,
    viewer: Viewer,
    viewer_label: String,
    acknowledged: Vec<String>,
    notices: NoticeSet,
    frames_active: u32,
    peak_draws: usize,
    events: Vec<(String, usize)>,
}

pub fn build(ctx: &mut Ctx, c: &Common, f: &Fields) -> Option<Box<dyn FrameLayer>> {
    f.deny_unknown(ctx, FIELDS);
    let tl = f.str(ctx, "timeline", true);
    let inputs = f.str(ctx, "inputs", false);
    let viewer_label = f
        .str(ctx, "viewer", false)
        .unwrap_or_else(|| "spectator".into());
    let Some(viewer) = Viewer::parse(&viewer_label) else {
        ctx.error(
            "layer_bad_value",
            &format!("{}.viewer", c.path),
            "viewer 应为 spectator、<actor>:first 或 <actor>:third",
        );
        return None;
    };
    let (_, bytes) = ctx.file(c, "timeline", &tl?)?;
    let inputs_bytes = match inputs {
        Some(rel) => Some(ctx.file(c, "inputs", &rel)?.1),
        None => None,
    };
    let issue_list = |is: Vec<studio_choreography::Issue>| {
        is.iter()
            .map(|i| format!("[{}] {}: {}", i.code, i.path, i.message))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let parsed = match parse_timeline(&String::from_utf8_lossy(&bytes)) {
        Ok(p) => p,
        Err(is) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.timeline", c.path),
                issue_list(is),
            );
            return None;
        }
    };
    let inputs = match inputs_bytes {
        Some(b) => match parse_inputs(&String::from_utf8_lossy(&b)) {
            Ok(i) => Some(i),
            Err(is) => {
                ctx.error(
                    "layer_resource_invalid",
                    &format!("{}.inputs", c.path),
                    issue_list(is),
                );
                return None;
            }
        },
        None => None,
    };
    let plan = match Plan::build(&parsed.timeline, inputs.as_ref()) {
        Ok(p) => p,
        Err(is) => {
            ctx.error(
                "layer_resource_invalid",
                &format!("{}.timeline", c.path),
                issue_list(is),
            );
            return None;
        }
    };
    let mut acknowledged = Vec::new();
    for i in parsed.warnings.iter().chain(&plan.issues) {
        let code = format!("choreography.{}", i.code);
        let msg = format!("{}: {}", i.path, i.message);
        match i.severity {
            Severity::Error => ctx.warn(&code, &c.path, msg),
            Severity::Warning => {
                unrendered(ctx, c, "approximations", &code, msg, &mut acknowledged)
            }
        }
    }
    let textured = parsed
        .timeline
        .models
        .iter()
        .flat_map(|m| &m.parts)
        .filter(|p| p.texture.is_some())
        .count();
    if textured > 0 {
        unrendered(
            ctx,
            c,
            "textures",
            "choreography_texture_unmapped",
            format!("{textured} 个部件声明了 texture，没有资产映射，按纯色绘制"),
            &mut acknowledged,
        );
    }
    // 观察者可见、落在层内时长里的非几何事件。
    let mut events: Vec<(String, usize)> = Vec::new();
    for e in plan.events_between(0, plan.duration_ticks + 1, Some(&viewer)) {
        if matches!(e.kind, "sound" | "camera" | "cue") {
            match events.iter_mut().find(|(k, _)| k == e.kind) {
                Some((_, n)) => *n += 1,
                None => events.push((e.kind.to_string(), 1)),
            }
        }
    }
    if !events.is_empty() {
        let list = events
            .iter()
            .map(|(k, n)| format!("{k}×{n}"))
            .collect::<Vec<_>>()
            .join("，");
        unrendered(
            ctx,
            c,
            "events",
            "choreography_events_unrendered",
            format!("事件轨迹 {list} 不是几何，本渲染不体现（音效、镜头提示、下游 cue）"),
            &mut acknowledged,
        );
    }
    check_span(ctx, c, f64::from(plan.duration_ticks));
    Some(Box::new(ChoreoLayer {
        c: c.clone(),
        plan,
        viewer,
        viewer_label,
        acknowledged,
        notices: NoticeSet::default(),
        frames_active: 0,
        peak_draws: 0,
        events,
    }))
}

impl FrameLayer for ChoreoLayer {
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
            return Ok(());
        };
        if t > f64::from(self.plan.duration_ticks) {
            return Ok(());
        }
        let f = self
            .plan
            .sample_with(t, &self.viewer, false)
            .map_err(|e| e.to_string())?;
        let place = self.c.matrix();
        for d in &f.draws {
            let m = &d.matrix;
            let cols = [
                [m[0], m[1], m[2], m[3]],
                [m[4], m[5], m[6], m[7]],
                [m[8], m[9], m[10], m[11]],
                [m[12], m[13], m[14], m[15]],
            ];
            if !cols.iter().flatten().all(|v| v.is_finite()) {
                self.notices.push(Notice::new(
                    "choreography_nonfinite_draw",
                    &self.c.path,
                    format!("{}/{} 矩阵含非有限数，已跳过", d.object, d.part),
                ));
                continue;
            }
            let a = d.alpha.clamp(0.0, 1.0) as f32;
            if a <= 0.0 {
                continue;
            }
            let col = d.color.map(|v| v.clamp(0.0, 1.0) as f32);
            out.cubes.push(
                Cube::new([-0.5; 3], [0.5; 3])
                    .with_transform(place * Mat4::from_cols(cols))
                    .with_color([col[0], col[1], col[2], a])
                    .with_blend(if a < 0.999 {
                        BlendMode::Alpha
                    } else {
                        BlendMode::Opaque
                    })
                    .with_emissive(if d.emissive { 1.0 } else { 0.0 }),
            );
        }
        if !f.draws.is_empty() {
            self.frames_active += 1;
        }
        self.peak_draws = self.peak_draws.max(f.draws.len());
        Ok(())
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
                "timelineId": self.plan.id,
                "durationTicks": self.plan.duration_ticks,
                "viewer": self.viewer_label,
                "objects": self.plan.objects.len(),
                "framesActive": self.frames_active,
                "peakDraws": self.peak_draws,
                "events": self.events.iter().map(|(k, n)| json!({"kind": k, "count": n})).collect::<Vec<_>>(),
            }),
        )
    }
}
