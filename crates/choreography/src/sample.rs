//! Pure sampling of a resolved [`Plan`]: world transforms of objects, bones and
//! sockets, the renderer-neutral draw list, and viewer filtering.

use crate::doc::{Face, View, TICKS_PER_SECOND};
use crate::math::{lerp, quat_from_mat, sin, cos, Affine, Mat3, Vec3, TAU};
use crate::plan::{CMotion, Endpoint, MotionSeg, Plan, TraceEvent, VIEW_FIRST, VIEW_SPECTATOR, VIEW_THIRD};
use crate::pose::{self, Chan};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Point {
    Root,
    Bone(usize),
    Socket(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PointRef {
    pub obj: usize,
    pub point: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Perspective {
    First,
    Third,
}

/// Who is looking. `actor` = the player character the viewer controls (if any).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewer {
    pub actor: Option<String>,
    pub perspective: Perspective,
}

impl Viewer {
    pub fn first(actor: &str) -> Viewer {
        Viewer { actor: Some(actor.into()), perspective: Perspective::First }
    }
    pub fn third(actor: &str) -> Viewer {
        Viewer { actor: Some(actor.into()), perspective: Perspective::Third }
    }
    pub fn spectator() -> Viewer {
        Viewer { actor: None, perspective: Perspective::Third }
    }
    /// `"hero:first"`, `"hero:third"`, `"hero"` (= third) or `"spectator"`.
    pub fn parse(s: &str) -> Option<Viewer> {
        if s == "spectator" {
            return Some(Viewer::spectator());
        }
        let (a, p) = s.split_once(':').unwrap_or((s, "third"));
        if a.is_empty() {
            return None;
        }
        match p {
            "first" => Some(Viewer::first(a)),
            "third" => Some(Viewer::third(a)),
            _ => None,
        }
    }
    /// The view class of content owned by `owner`.
    pub fn tag(&self, owner: &str) -> View {
        match &self.actor {
            Some(a) if !owner.is_empty() && a == owner => match self.perspective {
                Perspective::First => View::First,
                Perspective::Third => View::Third,
            },
            _ => View::Spectator,
        }
    }
    fn tag_bit(&self, owner: &str) -> u8 {
        match self.tag(owner) {
            View::First => VIEW_FIRST,
            View::Third => VIEW_THIRD,
            View::Spectator => VIEW_SPECTATOR,
        }
    }
    pub fn sees_event(&self, e: &TraceEvent) -> bool {
        match &e.views {
            None => true,
            Some(v) => v.contains(&self.tag(&e.owner)),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SampleError(pub String);

impl fmt::Display for SampleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SampleError {}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Xform {
    pub position: [f64; 3],
    /// `[x, y, z, w]`.
    pub quaternion: [f64; 4],
    pub scale: [f64; 3],
    /// Column-major 4x4.
    pub matrix: [f32; 16],
}

impl Xform {
    fn of(a: &Affine) -> Xform {
        Xform { position: a.translation.to_array(), quaternion: quat_from_mat(&a.rotation()), scale: a.scale().to_array(), matrix: a.to_cols_f32() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedXform {
    pub name: String,
    #[serde(flatten)]
    pub xform: Xform,
}

/// Neutral pose of one live object (independent of the viewer except `visible`).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectPose {
    pub id: String,
    pub owner: String,
    pub rig: String,
    /// Whether anything of it is drawn for this viewer.
    pub visible: bool,
    pub alpha: f64,
    pub root: Xform,
    pub bones: Vec<NamedXform>,
    pub sockets: Vec<NamedXform>,
}

/// One cuboid to draw; `matrix` maps the unit cube `[-0.5, 0.5]³` to world space (size included).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawItem {
    pub object: String,
    pub bone: String,
    pub model: String,
    pub part: String,
    pub texture: Option<String>,
    pub color: [f64; 3],
    pub emissive: bool,
    pub alpha: f64,
    pub matrix: [f32; 16],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewCamera {
    pub eye: [f64; 3],
    pub target: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub format: &'static str,
    pub version: u32,
    pub tick: f64,
    pub seconds: f64,
    pub viewer: Viewer,
    /// Suggested camera for viewers bound to an actor.
    pub camera: Option<ViewCamera>,
    pub objects: Vec<ObjectPose>,
    pub draws: Vec<DrawItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub format: &'static str,
    pub version: u32,
    pub timeline: String,
    pub duration_ticks: u32,
    pub fps: u32,
    pub viewer: Viewer,
    pub frames: Vec<Frame>,
    pub events: Vec<TraceEvent>,
    pub issues: Vec<crate::issue::Issue>,
}

pub struct ObjPose {
    /// Object root with scale and fade scale.
    pub root: Affine,
    pub bones: Vec<Affine>,
    pub alpha: f64,
}

pub(crate) struct Ctx<'p> {
    plan: &'p Plan,
    finalizing: bool,
    caps: Vec<Option<Affine>>,
    in_progress: Vec<bool>,
    cycle: bool,
    memo: HashMap<(usize, u64, usize), Rc<ObjPose>>,
    depth: u32,
}

fn rigid(a: &Affine) -> Affine {
    Affine { linear: a.rotation(), translation: a.translation }
}

/// Rotation whose +Z is `fwd` and whose +Y is as close to `up` as possible.
fn look(fwd: Vec3, up: Vec3) -> Mat3 {
    let z = fwd.normalized_or(Vec3::Z);
    let x = up.cross(z);
    if x.length() < 1e-9 {
        return Mat3::IDENTITY;
    }
    let x = x.normalized_or(Vec3::X);
    Mat3::from_cols(x, z.cross(x), z)
}

impl<'p> Ctx<'p> {
    pub(crate) fn new(plan: &'p Plan, finalizing: bool) -> Self {
        let n = plan.captures.len();
        Ctx { plan, finalizing, caps: vec![None; if finalizing { n } else { 0 }], in_progress: vec![false; if finalizing { n } else { 0 }], cycle: false, memo: HashMap::new(), depth: 0 }
    }

    pub(crate) fn into_captures(self) -> (Vec<Affine>, bool) {
        (self.caps.into_iter().map(|c| c.unwrap_or(Affine::IDENTITY)).collect(), self.cycle)
    }

    pub(crate) fn capture(&mut self, i: usize) -> Affine {
        if !self.finalizing {
            return self.plan.capture_values.get(i).copied().unwrap_or(Affine::IDENTITY);
        }
        if let Some(v) = self.caps[i] {
            return v;
        }
        if self.in_progress[i] {
            self.cycle = true;
            return Affine::IDENTITY;
        }
        self.in_progress[i] = true;
        let c = self.plan.captures[i].clone();
        let v = self.point_limited(&c.at, f64::from(c.tick), c.seg_limit);
        self.in_progress[i] = false;
        self.caps[i] = Some(v);
        v
    }

    /// Rigid world frame of a point; anchors are frozen at their removal tick.
    pub(crate) fn point(&mut self, p: &PointRef, t: f64) -> Affine {
        self.point_limited(p, t, None)
    }

    fn point_limited(&mut self, p: &PointRef, t: f64, seg_limit: Option<usize>) -> Affine {
        let plan = self.plan;
        let o = &plan.objects[p.obj];
        let mut t = t.max(f64::from(o.spawn));
        if let Some(e) = o.end {
            t = t.min(f64::from(e));
        }
        let pose = self.object_pose(p.obj, t, seg_limit);
        let rig = &plan.lib.rigs[o.rig];
        let a = match p.point {
            Point::Root => pose.root,
            Point::Bone(b) => pose.bones[b],
            Point::Socket(k) => pose.bones[rig.sockets[k].bone].then(&rig.sockets[k].local),
        };
        rigid(&a)
    }

    pub(crate) fn object_pose(&mut self, o: usize, t: f64, seg_limit: Option<usize>) -> Rc<ObjPose> {
        let key = (o, t.to_bits(), seg_limit.unwrap_or(usize::MAX));
        if let Some(p) = self.memo.get(&key) {
            return p.clone();
        }
        self.depth += 1;
        let pose = if self.depth > 64 {
            self.cycle = true;
            let n = self.plan.lib.rigs[self.plan.objects[o].rig].bones.len();
            ObjPose { root: Affine::IDENTITY, bones: vec![Affine::IDENTITY; n], alpha: 0.0 }
        } else {
            self.compute(o, t, seg_limit)
        };
        self.depth -= 1;
        let rc = Rc::new(pose);
        self.memo.insert(key, rc.clone());
        rc
    }

    fn endpoint(&mut self, e: &Endpoint) -> Vec3 {
        let mut p = match e.capture {
            Some(c) => self.capture(c).translation,
            None => e.position,
        } + e.offset;
        if e.ground {
            p.y = self.plan.ground_y + e.offset.y;
        }
        p
    }

    fn motion(&mut self, seg: &MotionSeg, local: f64, t: f64) -> Affine {
        match &seg.kind {
            CMotion::Fixed(a) => *a,
            CMotion::Follow { anchor, local: l, inherit } => {
                let af = self.point(anchor, t);
                if *inherit {
                    af.then(l)
                } else {
                    Affine { linear: l.linear, translation: af.translation + l.translation }
                }
            }
            CMotion::Orbit { anchor, offset, radius, period, phase, axis, face, anchor_space } => {
                let af = self.point(anchor, t);
                let (off, ax) = if *anchor_space { (af.linear.apply(*offset), af.linear.apply(*axis)) } else { (*offset, *axis) };
                let (e1, e2) = Vec3::basis(ax);
                let ang = TAU * (phase / 360.0 + local / period);
                let radial = e1 * cos(ang) + e2 * sin(ang);
                let pos = af.translation + off + radial * *radius;
                let rot = match face {
                    Face::Outward => look(radial, ax),
                    Face::Tangent | Face::Velocity => look(ax.cross(radial) * period.signum(), ax),
                    Face::None => Mat3::IDENTITY,
                };
                Affine { linear: rot, translation: pos }
            }
            CMotion::Path { origin, keys, loop_ticks } => {
                let base = origin.map(|c| self.capture(c)).unwrap_or(Affine::IDENTITY);
                let mut lt = local;
                if let Some(l) = loop_ticks {
                    lt = lt.rem_euclid(*l);
                }
                let next = keys.partition_point(|k| k.0 <= lt);
                let (pos, rot) = if next == 0 {
                    (keys[0].1, keys[0].2)
                } else if next == keys.len() {
                    (keys[next - 1].1, keys[next - 1].2)
                } else {
                    let (a, b) = (&keys[next - 1], &keys[next]);
                    let u = b.3.apply((lt - a.0) / (b.0 - a.0));
                    (a.1.lerp(b.1, u), a.2.lerp(b.2, u))
                };
                base.then(&Affine::trs(pos, Mat3::from_euler_deg(rot), Vec3::ONE))
            }
            CMotion::Lock { capture, offset, ground } => {
                let c = self.capture(*capture);
                let mut p = c.translation + *offset;
                if *ground {
                    p.y = self.plan.ground_y + offset.y;
                }
                Affine { linear: c.linear, translation: p }
            }
            CMotion::Travel { from, to, ticks, arc, ease, face } => {
                let (a, b) = (self.endpoint(from), self.endpoint(to));
                let raw = (local / ticks).clamp(0.0, 1.0);
                let u = ease.apply(raw);
                let pos = a.lerp(b, u) + Vec3::Y * (arc * 4.0 * u * (1.0 - u));
                let rot = match face {
                    Face::Velocity => look((b - a) + Vec3::Y * (arc * 4.0 * (1.0 - 2.0 * u)), Vec3::Y),
                    _ => Mat3::IDENTITY,
                };
                Affine { linear: rot, translation: pos }
            }
        }
    }

    fn compute(&mut self, o: usize, t: f64, seg_limit: Option<usize>) -> ObjPose {
        let plan = self.plan;
        let obj = &plan.objects[o];
        let rig = &plan.lib.rigs[obj.rig];
        let segs = match seg_limit {
            Some(n) => &obj.motions[..n.min(obj.motions.len())],
            None => &obj.motions[..],
        };
        let i = segs.partition_point(|s| f64::from(s.start) <= t);
        let mut root = Affine::IDENTITY;
        if let Some(seg) = segs.get(i.saturating_sub(1)) {
            let local = (t - f64::from(seg.start)).max(0.0);
            root = self.motion(seg, local, t);
            if let Some([amp, period]) = seg.bob {
                root.translation = root.translation + Vec3::Y * (amp * sin(TAU * local / period));
            }
            if seg.spin != 0.0 {
                root.linear = root.linear.mul(&Mat3::from_euler_deg(Vec3::new(0.0, seg.spin * local, 0.0)));
            }
        }
        let (alpha, sf) = fade(obj, t);
        let root = root.then(&Affine::trs(Vec3::ZERO, Mat3::IDENTITY, obj.scale * sf));

        let mut chans = vec![Chan::REST; rig.bones.len()];
        for &p in &plan.play_order[o] {
            let play = &plan.plays[p];
            let action = &plan.lib.actions[play.action];
            if let Some((w, pose)) = pose::sample(action, play.control.start, &play.built, t) {
                pose::blend(&mut chans, action, &play.bone_map, w, &pose);
            }
        }
        let mut bones: Vec<Affine> = Vec::with_capacity(rig.bones.len());
        for (b, c) in rig.bones.iter().zip(&chans) {
            let local = Affine::trs(b.pivot + c.pos, Mat3::from_euler_deg(b.rest + c.rot), c.scale);
            let parent = b.parent.map_or(root, |p| bones[p]);
            bones.push(parent.then(&local));
        }
        ObjPose { root, bones, alpha }
    }
}

fn fade(obj: &crate::plan::ObjectRec, t: f64) -> (f64, f64) {
    let (mut alpha, mut sf) = (1.0, 1.0);
    if let Some(f) = obj.fade_in {
        if f.ticks > 0 {
            let u = ((t - f64::from(obj.spawn)) / f64::from(f.ticks)).clamp(0.0, 1.0);
            alpha *= u;
            sf *= lerp(f.scale, 1.0, u);
        }
    }
    if let Some(e) = obj.end {
        let e = f64::from(e);
        if t >= e {
            match obj.fade_out {
                Some(f) if f.ticks > 0 => {
                    let u = ((t - e) / f64::from(f.ticks)).clamp(0.0, 1.0);
                    alpha *= 1.0 - u;
                    sf *= lerp(1.0, f.scale, u);
                }
                _ => alpha = 0.0,
            }
        }
    }
    (alpha, sf)
}

fn last_at<T>(list: &[(u32, T)], t: f64) -> Option<&T> {
    let i = list.partition_point(|(k, _)| f64::from(*k) <= t);
    list.get(i.checked_sub(1)?).map(|(_, v)| v)
}

impl Plan {
    fn check_time(&self, tick: f64) -> Result<(), SampleError> {
        if !tick.is_finite() || tick < 0.0 || tick > f64::from(self.duration_ticks) {
            return Err(SampleError(format!("tick {tick} outside [0, {}]", self.duration_ticks)));
        }
        Ok(())
    }

    /// Objects drawn (or fading) at `tick`, in creation order.
    pub fn live_objects(&self, tick: f64) -> Vec<usize> {
        (0..self.objects.len()).filter(|&o| f64::from(self.objects[o].spawn) <= tick && tick < self.objects[o].draw_end()).collect()
    }

    /// World frame (rotation + translation, no scale) of `"obj"` / `"obj#socket"` / `"obj#bone"` by absolute id.
    pub fn point_at(&self, reference: &str, tick: f64) -> Option<Affine> {
        let (name, sub) = match reference.split_once('#') {
            Some((a, b)) => (a, Some(b)),
            None => (reference, None),
        };
        let obj = self.object_index(name)?;
        let rig = &self.lib.rigs[self.objects[obj].rig];
        let point = match sub {
            None => Point::Root,
            Some(s) => rig.socket(s).map(Point::Socket).or_else(|| rig.bone(s).map(Point::Bone))?,
        };
        Some(Ctx::new(self, false).point(&PointRef { obj, point }, tick))
    }

    /// Full frame: neutral poses of live objects plus the viewer-filtered draw list.
    pub fn sample(&self, tick: f64, viewer: &Viewer) -> Result<Frame, SampleError> {
        self.sample_with(tick, viewer, true)
    }

    pub fn sample_with(&self, tick: f64, viewer: &Viewer, poses: bool) -> Result<Frame, SampleError> {
        self.check_time(tick)?;
        let mut ctx = Ctx::new(self, false);
        let mut objects = Vec::new();
        let mut draws = Vec::new();
        let mut camera = None;
        for o in self.live_objects(tick) {
            let obj = &self.objects[o];
            let rig = &self.lib.rigs[obj.rig];
            let pose = ctx.object_pose(o, tick, None);
            let vis = last_at(&obj.vis, tick).expect("visibility state");
            let shown = !vis.hidden && vis.views & viewer.tag_bit(&obj.owner) != 0 && pose.alpha > 0.0;
            let own_first = viewer.perspective == Perspective::First && viewer.actor.as_deref() == Some(obj.id.as_str());
            let mut drew = false;
            if shown {
                let skin = last_at(&obj.skins, tick).expect("skin state");
                for (bi, bone) in rig.bones.iter().enumerate() {
                    if vis.hidden_bones.binary_search(&bi).is_ok() || (own_first && !bone.first_person) {
                        continue;
                    }
                    for r in &skin[bi] {
                        let m = &self.lib.models[r.model];
                        let p = &m.parts[r.part];
                        let alpha = pose.alpha * p.alpha;
                        if alpha <= 0.0 {
                            continue;
                        }
                        let mat = pose.bones[bi].then(&Affine::trs(p.origin, p.rotation, p.size));
                        drew = true;
                        draws.push(DrawItem {
                            object: obj.id.clone(),
                            bone: bone.name.clone(),
                            model: m.id.clone(),
                            part: p.id.clone(),
                            texture: p.texture.clone(),
                            color: p.color,
                            emissive: p.emissive,
                            alpha,
                            matrix: mat.to_cols_f32(),
                        });
                    }
                }
            }
            if viewer.actor.as_deref() == Some(obj.id.as_str()) {
                let eye = match rig.socket("eye") {
                    Some(k) => rigid(&pose.bones[rig.sockets[k].bone].then(&rig.sockets[k].local)),
                    None => Affine { linear: rigid(&pose.root).linear, translation: pose.root.translation + Vec3::Y * 1.6 },
                };
                let fwd = eye.linear.col(2);
                camera = Some(match viewer.perspective {
                    Perspective::First => ViewCamera { eye: eye.translation.to_array(), target: (eye.translation + fwd * 4.0).to_array() },
                    Perspective::Third => ViewCamera { eye: (eye.translation - fwd * 4.0 + Vec3::Y * 1.2).to_array(), target: eye.translation.to_array() },
                });
            }
            if poses {
                objects.push(ObjectPose {
                    id: obj.id.clone(),
                    owner: obj.owner.clone(),
                    rig: rig.id.clone(),
                    visible: drew,
                    alpha: pose.alpha,
                    root: Xform::of(&pose.root),
                    bones: rig.bones.iter().zip(&pose.bones).map(|(b, a)| NamedXform { name: b.name.clone(), xform: Xform::of(a) }).collect(),
                    sockets: rig.sockets.iter().map(|s| NamedXform { name: s.name.clone(), xform: Xform::of(&pose.bones[s.bone].then(&s.local)) }).collect(),
                });
            }
        }
        Ok(Frame {
            format: "studio.choreography.frame",
            version: crate::doc::VERSION,
            tick,
            seconds: tick / f64::from(TICKS_PER_SECOND),
            viewer: viewer.clone(),
            camera,
            objects,
            draws,
        })
    }

    /// Preview and export share this path: frames at `fps` plus the viewer's event track.
    pub fn export(&self, fps: u32, viewer: &Viewer, poses: bool) -> Result<Export, SampleError> {
        if !(1..=240).contains(&fps) {
            return Err(SampleError(format!("fps {fps} outside 1..=240")));
        }
        let count = u64::from(self.duration_ticks) * u64::from(fps) / u64::from(TICKS_PER_SECOND) + 1;
        let mut frames = Vec::with_capacity(count as usize);
        for i in 0..count {
            let tick = (i * u64::from(TICKS_PER_SECOND)) as f64 / f64::from(fps);
            frames.push(self.sample_with(tick, viewer, poses)?);
        }
        Ok(Export {
            format: "studio.choreography.export",
            version: crate::doc::VERSION,
            timeline: self.id.clone(),
            duration_ticks: self.duration_ticks,
            fps,
            viewer: viewer.clone(),
            frames,
            events: self.events.iter().filter(|e| viewer.sees_event(e)).cloned().collect(),
            issues: self.issues.clone(),
        })
    }
}
