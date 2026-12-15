//! Paper 同步预览。只读交接包的快照，不需要 JVM、游戏目录或在线服务。
//! 一次构建实例时间线，乱序采样也能保留动作起点和上一次下发的姿态。
use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::Arc;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use studio_model::{Layer, LoopMode, Mat4, Playback};

use super::{ActorModel, ModelFrame};
use crate::math;
use crate::replay::{ActorDef, DisplaySample, ReplayIndex};
use crate::rig::Drive;
use crate::session::sha256_hex;
use crate::visual::{Look, VisualsDoc};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sampling {
    /// RigActor.pose 每 tick 目标姿态。
    Pose,
    /// initial + update 保持最近下发的矩阵，不推测客户端插值。
    Sent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub directory: String,
    pub bindings_sha256: String,
    pub sampling: Sampling,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: String,
    version: u32,
    index_sha256: String,
    bindings: BTreeMap<String, Binding>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    rig_sha256: String,
    parts: Vec<Part>,
    scale: f32,
    facing: f32,
    role_look: Option<Look>,
}

#[derive(Debug, Deserialize)]
struct Part {
    name: String,
    offsets: Vec<Offset>,
}

#[derive(Debug, Deserialize)]
struct Offset {
    bone: Option<usize>,
    cols: [[f32; 4]; 4],
}

#[derive(Deserialize)]
struct Index {
    format: String,
    version: u32,
    #[serde(default)]
    limits: Limits,
    actors: Vec<Entry>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    update_every_ticks: Option<i64>,
    max_entities_per_session: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    id: String,
    rig: String,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default)]
    roles: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Source {
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct RigPart {
    name: String,
}

#[derive(Debug, Deserialize)]
struct Rig {
    format: String,
    version: u32,
    id: String,
    source: Source,
    parts: Vec<RigPart>,
    rest: Vec<[f32; 12]>,
    #[serde(default, rename="restHeight")]
    rest_height: Option<f32>,
    clips: BTreeMap<String, Clip>,
    #[serde(default)]
    actions: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct Clip {
    anim: String,
    mode: Mode,
    frames: i32,
    tracks: Vec<Vec<f32>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Loop,
    Once,
    Hold,
    Progress,
}

impl Clip {
    fn frame_at(&self, local: i32, progress: f64) -> i32 {
        let last = self.frames - 1;
        match self.mode {
            Mode::Loop => local.rem_euclid(self.frames),
            Mode::Once if local >= self.frames => -1,
            Mode::Progress if progress >= 0.0 => {
                let p = progress.min(1.0) * last as f64;
                // Math.round 取最近整数，正好半帧向上。
                p.round() as i32
            }
            _ => local.clamp(0, last),
        }
    }
}

impl Rig {
    fn clip(&self, action: &str) -> Option<&Clip> {
        self.actions.get(action).or_else(|| self.actions.get("idle")).and_then(|key| self.clips.get(key))
    }

    fn validate(&self, id: &str, b: &Binding) -> Result<(), String> {
        let n = self.parts.len();
        if self.format != "studio.actor.rig"
            || self.version != 1
            || self.id != id
            || n == 0
            || self.rest.len() != n
            || b.parts.len() != n
            || self.parts.iter().zip(&b.parts).any(|(p, q)| p.name != q.name || q.offsets.is_empty())
            || self.actions.values().any(|key| !self.clips.contains_key(key))
        {
            return Err(format!("{id} 的骨架、部件或动作表不匹配"));
        }
        for (key, c) in &self.clips {
            if !(1..=12000).contains(&c.frames)
                || c.tracks.len() != n
                || c.tracks.iter().any(|t| (t.len() != 12 && t.len() != 12 * c.frames as usize) || t.iter().any(|x| !x.is_finite()))
            {
                return Err(format!("{id}.{key} 的帧数或矩阵轨道无效"));
            }
        }
        Ok(())
    }
}

fn child(base: &Path, name: &str) -> Result<std::path::PathBuf, String> {
    if name.is_empty() || Path::new(name).components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(format!("交接目录路径无效：{name}"));
    }
    Ok(base.join(name))
}

fn read<T: DeserializeOwned>(dir: &Path, path: &str, sha: &str) -> Result<T, String> {
    let bytes = std::fs::read(child(dir, path)?).map_err(|e| format!("{path}：{e}"))?;
    if sha256_hex(&bytes) != sha {
        return Err(format!("{path} 与交接包 SHA-256 不符"));
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("{path}：{e}"))
}

#[derive(Debug)]
pub(crate) struct Bound {
    entry: Entry,
    rig: Rig,
    binding: Binding,
    sampling: Sampling,
    step: i32,
}

pub(crate) struct Pack {
    entries: Vec<Arc<Bound>>,
}

impl Pack {
    pub(crate) fn load(base: &Path, cfg: &Preview, ix: &ReplayIndex) -> Result<Self, String> {
        let dir = child(base, &cfg.directory)?;
        let mut manifest: Manifest = read(&dir, "bindings.json", &cfg.bindings_sha256)?;
        let index: Index = read(&dir, "actors.json", &manifest.index_sha256)?;
        if manifest.format != "studio.actor.preview" || manifest.version != 1 || index.format != "studio.actorpack.server" || index.version != 1 {
            return Err("不支持的 Paper 交接格式或版本".into());
        }
        let step = index.limits.update_every_ticks.unwrap_or(2).clamp(1, 10) as i32;
        let mut entries = Vec::new();
        for entry in index.actors {
            let binding = manifest.bindings.remove(&entry.id).ok_or_else(|| format!("缺少 {} 的部件绑定", entry.id))?;
            let rig: Rig = read(&dir, &entry.rig, &binding.rig_sha256)?;
            rig.validate(&entry.id, &binding)?;
            entries.push(Arc::new(Bound { entry, binding, rig, sampling: cfg.sampling, step }));
        }
        let pack = Self { entries };
        // 同一份 visuals 可以换回放。Paper 先生成再删除，溢出时方块回退不能宣称模型同步。
        let max = index.limits.max_entities_per_session.unwrap_or(240).clamp(8, 2048) as usize;
        let need: Vec<_> = ix.actors().iter().map(|a| pack.resolve(a).map_or(0, |b| b.rig.parts.len() + 1)).collect();
        let mut last = vec![None; need.len()];
        let mut used = 0;
        for (i, f) in ix.replay.frames.iter().enumerate() {
            if f.tick.fract() != 0.0 || !(0.0..=i32::MAX as f64).contains(&f.tick) {
                return Err(format!("Paper 预览需要非负整数 tick，实际为 {}", f.tick));
            }
            let mut next = 0;
            for s in &f.actors {
                let a = ix.actor_ix[&s.id];
                if last[a] != Some(i) {
                    used += need[a];
                }
                last[a] = Some(i + 1);
                next += need[a];
            }
            if used > max {
                return Err(format!("tick {} 超出 Paper 实体预算 {used}/{max}，无法同步方块回退外观", f.tick));
            }
            used = next;
        }
        Ok(pack)
    }

    pub(crate) fn resolve(&self, a: &ActorDef) -> Option<&Arc<Bound>> {
        let m = a.model.as_deref().unwrap_or("").to_lowercase();
        let r = a.role.to_lowercase();
        self.entries
            .iter()
            .find(|b| !m.is_empty() && b.entry.models.iter().any(|s| s.to_lowercase() == m))
            .or_else(|| self.entries.iter().find(|b| !r.is_empty() && b.entry.roles.iter().any(|s| s.to_lowercase() == r)))
    }
}

impl Bound {
    pub(crate) fn look(&self, vis: &VisualsDoc, a: &ActorDef) -> Option<(Look, String)> {
        let model = a.model.as_deref().unwrap_or("").to_lowercase();
        if let Some(key) = self.entry.models.iter().find(|m| m.to_lowercase() == model).or_else(|| self.entry.models.first()) {
            return vis.actors.by_model.get(key).cloned().map(|l| (l, format!("actors.byModel.{key}")));
        }
        self.binding.role_look.clone().map(|l| (l, format!("paperPreview.{}", self.entry.id)))
    }
}

/// 一条可见或被接管的实例记录。frame=-1 是静止姿态，sample_tick 为选中该帧的 tick。
#[derive(Debug)]
pub struct Sample {
    pub tick: i32,
    pub action: String,
    pub start: i32,
    pub frame: i32,
    pub sample_tick: i32,
    pub hidden: bool,
    until: f64,
    pos: [f64; 3],
    yaw: f32,
    start_pos: math::V3,
    start_yaw: f32,
}

#[derive(Debug)]
pub(crate) struct Track {
    bound: Arc<Bound>,
    keys: Vec<Sample>,
}

impl Track {
    pub(crate) fn build(bound: &Arc<Bound>, m: &ActorModel, ix: &ReplayIndex, actor: usize) -> Result<Self, String> {
        let b = &bound.binding;
        let rig = &bound.rig;
        if rig.source.sha256 != m.asset.model_sha256
            || m.scale != b.scale
            || m.rig.facing != b.facing
            || m.hover != 0.0
            || b.parts
                .iter()
                .flat_map(|p| &p.offsets)
                .any(|o| o.bone.is_some_and(|i| i >= m.asset.model.bones.len()) || !Mat4 { cols: o.cols }.is_finite())
            || rig.clips.values().any(|c| m.asset.model.animation_index(&c.anim).is_none())
        {
            return Err(format!("{} 的模型、比例、正面或骨骼与交付数据不符", rig.id));
        }
        let frames = &ix.replay.frames;
        // 导演片尾可延长。末快照仍在场的演员保持最后姿态，避免整场同时闪消。
        let removed = ix.actors()[actor].extra.get("removedTick").and_then(|x| x.as_f64());
        let mut keys: Vec<Sample> = Vec::new();
        let sign = if ix.yaw_convention() == "minecraft" { -1.0 } else { 1.0 };
        for (i, f) in frames.iter().enumerate() {
            let Some(s) = f.actors.iter().find(|s| s.id == ix.actors()[actor].id) else { continue };
            let tick = f.tick as i32;
            // Presenter 只以当前快照的在场名单为准。缺席后同 id 再出现时重新 initial。
            let prev = keys.last().filter(|p| p.until == f.tick);
            let action = if !s.alive {
                "dead"
            } else if s.action.is_empty() {
                "idle"
            } else {
                &s.action
            };
            let same = prev.filter(|p| p.action == action);
            let start = same.map_or(tick, |p| p.start);
            let hidden = s.extra.get("bodyHidden").and_then(|x| x.as_bool()).unwrap_or(false);
            let progress = s.extra.get("progress").and_then(|x| x.as_f64()).unwrap_or(-1.0);
            let mut frame = rig.clip(action).map_or(-1, |c| c.frame_at(tick - start, progress));
            let mut sample_tick = tick;
            let mut pos = s.pos;
            let mut yaw = sign * s.yaw as f32;
            if bound.sampling == Sampling::Sent {
                if let Some(p) = same.filter(|p| !hidden && !p.hidden && tick - p.sample_tick < bound.step) {
                    frame = p.frame;
                    sample_tick = p.sample_tick;
                }
                // ItemDisplayParts.move 的容差与矩阵更新步长无关。
                if let Some(p) = prev {
                    let d2: f64 = pos.iter().zip(p.pos).map(|(x, y)| (x - y).powi(2)).sum();
                    if d2 < 1e-6 && (p.yaw - yaw).abs() < 0.05 {
                        pos = p.pos;
                        yaw = p.yaw;
                    }
                }
            }
            let until = frames.get(i + 1).map_or_else(|| removed.map_or(f64::INFINITY, |r| r.max(f.tick) + 1.0), |next| next.tick);
            // 新一次移动从上一次已显示的位置开始，原始下发值仍供同步探针核对。
            let (start_pos,start_yaw)=prev.filter(|p|!p.hidden)
                .map_or((pos.map(|x|x as f32),yaw), |p|p.location(f.tick));
            keys.push(Sample { start_pos,start_yaw,tick, action: action.to_owned(), start, frame, sample_tick, hidden, until, pos, yaw });
        }
        Ok(Self { bound: Arc::clone(bound), keys })
    }

    pub(crate) fn display(&self) -> Vec<DisplaySample> {
        self.keys.iter().map(|s| DisplaySample { until: s.until, pos: s.pos.map(|x| x as f32), yaw: s.yaw, visible: !s.hidden }).collect()
    }

    pub(crate) fn at(&self, t: f64) -> Option<&Sample> {
        let i = self.keys.partition_point(|k| k.tick as f64 <= t).checked_sub(1)?;
        self.keys.get(i).filter(|k| t < k.until)
    }

    pub(crate) fn drive(&self, id: &str, t: f64) -> Option<Drive> {
        let s = self.at(t).filter(|s| !s.hidden)?;
        let age = (t - s.start as f64) as f32;
        Some(Drive {
            id_seed: math::hash_str(id),
            t: t as f32,
            pos: s.pos.map(|v| v as f32),
            yaw: s.yaw,
            speed: 0.0,
            travel: 0.0,
            clip: s.action.clone(),
            clip_age: age,
            hit_age: None,
            heal_age: None,
            death_age: (s.action == "dead").then_some(age),
            vanish_age: None,
            spawn_age: None,
            phase: 0,
            phase_age: 0.0,
            prev_phase: 0,
            aim: None,
        })
    }

    pub(crate) fn frame(&self, m: &ActorModel, t: f64, d: &Drive, fp: bool) -> ModelFrame {
        self.evaluate(m,t,d,fp,false)
    }

    pub(crate) fn present(&self,m:&ActorModel,t:f64,d:&mut Drive,fp:bool)->ModelFrame {
        let interpolate=self.bound.sampling==Sampling::Sent;
        if interpolate {
            if let Some(s)=self.at(t){ (d.pos,d.yaw)=s.location(t); }
        }
        let mut mf=self.evaluate(m,t,d,fp,interpolate);
        if let Some(h)=self.bound.rig.rest_height {
            mf.anchors.overhead=math::add(d.pos,[0.,h+0.4,0.]);
        }
        mf
    }

    fn local(&self,s:&Sample,i:usize)-> Mat4 {
        let rig=&self.bound.rig;
        let rows=match rig.clip(&s.action).filter(|_|s.frame>=0){
            Some(c)=>{
                let track=&c.tracks[i];
                let start=if track.len()==12 {0} else {s.frame as usize * 12};
                &track[start..start+12]
            }
            None=>&rig.rest[i][..],
        };
        let mut local=Mat4::IDENTITY;
        for(j,x) in rows.iter().enumerate(){local.cols[j%4][j/4]=*x;}
        local
    }

    fn evaluate(&self, m: &ActorModel, t: f64, d: &Drive, fp: bool, interpolate:bool) -> ModelFrame {
        let s = self.at(t).expect("同步演员仅在 drive 存在时绘制");
        let rig = &self.bound.rig;
        let clip = rig.clip(&s.action).filter(|_| s.frame >= 0);
        let mut layers = Vec::new();
        let origin = t - s.frame.max(0) as f64;
        let mut pb = Playback { life_origin_tick: origin, ..Default::default() };
        if let Some(c) = clip {
            let anim = m.asset.model.animation_index(&c.anim).unwrap();
            let mode = if matches!(c.mode, Mode::Loop) { LoopMode::Loop } else { LoopMode::Hold };
            pb.layers.push(Layer::new(anim, origin).mode(mode));
            layers.push((c.anim.clone(), origin, 1.0));
        }
        if fp {
            pb.visibility.extend(m.fp_hide.iter().map(|&b| (b, false)));
        }
        // 只有挂点而没有实体的骨骼沿用同一烘焙时刻的源姿态。实体直接使用交付矩阵，
        // 已含 forward 和 scale，外层只施加脚底平移及 Minecraft yaw。
        let root = Mat4 { cols: m.root(d, 1.0).cols };
        let mut pose = m.asset.model.sample(&pb, t, root);
        // 交付编译器丢弃材质轨并只打包首张纹理，不让源模型的透明度等通道吞掉可见部件。
        for bone in &mut pose.bones {
            bone.color = [1.0; 3];
            bone.opacity = 1.0;
            bone.uv_offset = [0.0; 2];
        }
        for texture in &mut pose.texture_frames {
            texture.frame = 0;
            texture.next = 0;
            texture.blend = 0.0;
        }
        let world = Mat4::translation(d.pos) * Mat4::rotation_y(d.yaw);
        let fraction=((t-s.sample_tick as f64) as f32/self.bound.step as f32).clamp(0.,1.);
        let from=if interpolate && fraction<1. {
            self.at(s.sample_tick as f64 - 1.).filter(|a|!a.hidden && a.until==s.sample_tick as f64)
        } else {None};
        for (i,p) in self.bound.binding.parts.iter().enumerate() {
            let mut local=self.local(s,i);
            if let Some(previous)=from {
                local=blend_part(self.local(previous,i),local,fraction);
            }
            let entity = world * local;
            for offset in &p.offsets {
                let bone = entity * Mat4 { cols: offset.cols };
                match offset.bone {
                    Some(b) => pose.bones[b].world = bone,
                    None => pose.root = bone * Mat4::scale([16.0; 3]),
                }
            }
        }
        let anchors = m.anchors(&pose, d, 1.0);
        ModelFrame {
            pose,
            anchors,
            presence: 1.0,
            parts: vec![],
            layers,
            base: if clip.is_some() { format!("action:{}", s.action) } else { "rest".into() },
        }
    }
}

impl Sample {
    fn location(&self,t:f64)->(math::V3,f32) {
        let f=((t-self.tick as f64)*0.5).clamp(0.,1.) as f32;
        (math::lerp(self.start_pos,self.pos.map(|p|p as f32),f),math::lerp_yaw(self.start_yaw,self.yaw,f))
    }
}

// 骨架交接中的刚体部件按最短弧插值，避免旋转时直接混合矩阵造成的缩短。
// 退化或镜像变换保留端点和矩阵插值，避免分解引入 NaN。
fn blend_part(from:Mat4,to:Mat4,t:f32)->Mat4 {
    use studio_item_fx::{Transformation,Quat};
    if t<=0. || from==to {return from;}
    if t>=1. {return to;}
    let split=|matrix:Mat4| {
        let c=matrix.cols;
        let axes=[0,1,2].map(|i|[c[i][0],c[i][1],c[i][2]]);
        let scale=axes.map(|v|math::dot(v,v).sqrt());
        let [x,y,z]=axes.map(math::norm);
        if math::dot(math::cross(x,y),z)<0.999 {return None;}
        // 取四元数最大分量所在的列。180° 时反对称项同时为零，
        // 仍须从对称项取出另外两轴的符号，避免左右肢体在中间帧翻面。
        let trace = x[0] + y[1] + z[2];
        let rotation = Quat(if trace > 0. {
            [y[2]-z[1],z[0]-x[2],x[1]-y[0],1.+trace]
        } else if x[0]>=y[1] && x[0]>=z[2] {
            [1.+x[0]-y[1]-z[2],y[0]+x[1],z[0]+x[2],y[2]-z[1]]
        } else if y[1]>=z[2] {
            [y[0]+x[1],1.+y[1]-x[0]-z[2],z[1]+y[2],z[0]-x[2]]
        } else {
            [z[0]+x[2],z[1]+y[2],1.+z[2]-x[0]-y[1],x[1]-y[0]]
        }).normalized();
        Some(Transformation{translation:[c[3][0],c[3][1],c[3][2]],left_rotation:rotation,scale,right_rotation:Quat::IDENTITY})
    };
    if let (Some(a),Some(b))=(split(from),split(to)){
        Mat4{cols:a.interpolate(&b,t).matrix().cols}
    }else{
        Mat4{cols:std::array::from_fn(|i|std::array::from_fn(|j|math::lerpf(from.cols[i][j],to.cols[i][j],t)))}
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    #[test]
    fn half_turn_about_mixed_axes_does_not_flip_a_bone() {
        let turn = |z:f32| Mat4::rotation_z(z)*Mat4::scale([-1.,1.,-1.]);
        let expected=turn(60.).transform_point([1.,0.,0.]);
        let actual=blend_part(turn(50.),turn(70.),0.5).transform_point([1.,0.,0.]);
        assert!(math::dist(expected,actual)<1e-5);
    }

    #[test]
    fn turn_keeps_rigid_bones_and_wraps_at_the_short_arc() {
        let a=Mat4::rotation_y(170.);
        let b=Mat4::rotation_y(-170.);
        let half=blend_part(a,b,0.5).transform_point([0.,0.,1.]);
        assert!(math::dist(half,[0.,0.,-1.])<1e-5);
        assert_eq!(blend_part(a,b,0.),a);
        assert_eq!(blend_part(a,b,1.),b);
    }
}
