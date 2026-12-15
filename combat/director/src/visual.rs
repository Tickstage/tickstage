//! 可视绑定 `studio.director.visuals` v1：把回放里的演员、action、技能、事件映射到通用视觉基元。
//!
//! Rust 侧只实现基元（贴花、弹道、光束、爆发、光柱、护盾泡、模型、编排时间线……）和通用骨架；
//! 哪个技能长什么样、哪个角色穿什么，全部在这份 JSON 里，可整体替换。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::diag::Diags;
use crate::replay::{ActorDef, Event};

pub const FORMAT: &str = "studio.director.visuals";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VisualsDoc {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub actors: ActorLooks,
    /// handoff 自动附带的离线 Paper 预览。未配置时沿用影视动作与淡化。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_preview: Option<crate::actors::paper::Preview>,
    /// 回放 action 字符串 → 内置动作片段名。支持前缀通配 `"cast_*"`。
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    /// 回放帧里的 `anim`（战斗核心为技能/阶段绑定的动画名）→ 内置动作片段名。优先于 `actions`。
    #[serde(default)]
    pub anims: BTreeMap<String, String>,
    #[serde(default)]
    pub abilities: BTreeMap<String, AbilityBinding>,
    /// 事件 `fx` 字段 → 基元列表（优先级最高）。
    #[serde(default)]
    pub fx: BTreeMap<String, Vec<Prim>>,
    /// 事件类型 → 基元列表；`"*"` 为任意未覆盖类型的兜底。
    #[serde(default)]
    pub defaults: BTreeMap<String, Vec<Prim>>,
    #[serde(default)]
    pub director: DirectorTuning,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorLooks {
    #[serde(default)]
    pub by_id: BTreeMap<String, Look>,
    #[serde(default)]
    pub by_model: BTreeMap<String, Look>,
    #[serde(default)]
    pub by_role: BTreeMap<String, Look>,
    #[serde(default)]
    pub by_team: BTreeMap<String, Look>,
    #[serde(default)]
    pub default: Option<Look>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Palette {
    #[serde(default)]
    pub primary: Option<[f32; 3]>,
    #[serde(default)]
    pub secondary: Option<[f32; 3]>,
    #[serde(default)]
    pub accent: Option<[f32; 3]>,
    #[serde(default)]
    pub skin: Option<[f32; 3]>,
    #[serde(default)]
    pub metal: Option<[f32; 3]>,
    #[serde(default)]
    pub glow: Option<[f32; 3]>,
    #[serde(default)]
    pub dark: Option<[f32; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    /// 内置原型：`humanoid` / `colossus` / `sentinel`；或 `model`（用 `model` 指向 .bbmodel）。
    pub archetype: String,
    #[serde(default)]
    pub palette: Palette,
    #[serde(default)]
    pub gear: Vec<String>,
    #[serde(default = "d_scale")]
    pub scale: f32,
    /// 体型：肩宽、躯干、腿长等系数。
    #[serde(default)]
    pub build: BTreeMap<String, f32>,
    /// `archetype: "model"` 时的 .bbmodel 路径（相对绑定文件）。
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_animation: Option<String>,
    /// 悬浮高度（格）。
    #[serde(default)]
    pub hover: f32,
    /// 阶段形态（按 phase 值索引；Boss 用）。
    #[serde(default)]
    pub phases: Vec<PhaseLook>,
    /// 屏幕上的角色标签色（HUD）。
    #[serde(default)]
    pub tag_color: Option<[f32; 3]>,
    /// 第一人称眼高（格，未缩放）。
    #[serde(default)]
    pub eye_height: Option<f32>,
    /// `archetype: "model"` 时可选的材质轨道 sidecar（相对绑定文件，`studio-model/material-tracks`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<String>,
    /// `archetype: "model"` 的动作/挂点绑定；缺省时按内建片段名与同名 locator 自动对应。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig: Option<ModelRig>,
    /// 模型缺失或载入失败时改画的内建外观（明确回退；缺省为默认人形）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Box<Look>>,
}

/// 模型演员绑定：把通用驱动（内建片段、回放 anim/action、技能实例、阶段、事件）映射到 bbmodel 动画名，
/// 把通用挂点（hand_r/hand_l/head/eye/chest/feet/overhead）映射到 locator 名。所有键都是数据，可整体替换。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRig {
    /// 内建片段名（idle/walk/swing/…）→ 模型动画名。未列出的片段直接找同名动画。
    #[serde(default)]
    pub clips: BTreeMap<String, String>,
    /// 回放帧 `anim` → 模型动画名（优先于片段映射；模型里存在同名动画时也直接使用）。
    #[serde(default)]
    pub anims: BTreeMap<String, String>,
    /// 回放 `action` → 模型动画名，支持前缀通配 `"cast_*"`。
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    /// 技能 → 施放期间的模型动画名（优先级仅次于死亡/出生）。
    #[serde(default)]
    pub abilities: BTreeMap<String, String>,
    /// 事件键 → 一次性叠加动画。键为事件类型或子类型（`hit`、`interrupt.interrupted`、`death`、`spawn`…），
    /// 可加前缀 `actor:` / `target:` 指定演员在事件中的身份（缺省：hit/heal/displace/status/shield 看 target，其余看 actor）。
    /// `death` 与 `spawn` 作为基础层播放（death 停在末帧）。
    #[serde(default)]
    pub events: BTreeMap<String, String>,
    /// 阶段（数字或阶段名；首个阶段事件前为 `"0"`）→ 阶段绑定。
    #[serde(default)]
    pub phases: BTreeMap<String, PhaseRig>,
    /// 通用挂点 → locator 名。未列出的挂点找同名 locator，再缺则由包围盒推导并给诊断。
    #[serde(default)]
    pub locators: BTreeMap<String, String>,
    /// 所有映射都落空时的动画（缺省 `idle`）。
    #[serde(default)]
    pub fallback: Option<String>,
    /// 第一人称时隐藏的骨骼。
    #[serde(default)]
    pub fp_hide: Vec<String>,
    /// 模型正面相对 +Z 的偏航修正（度）。
    #[serde(default)]
    pub facing: f32,
    /// 基础层切换的交叉淡化（tick，缺省 4）。
    #[serde(default)]
    pub blend_ticks: Option<f32>,
    /// 行走动画一个循环对应的位移（格，缺省 1.8），步态与回放位移锁定。
    #[serde(default)]
    pub stride: Option<f32>,
    /// 事件叠加层权重（缺省 1）。
    #[serde(default)]
    pub event_weight: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PhaseRig {
    /// 本阶段内覆盖的片段/动画映射（例：`{"idle": "idle_p2"}`）。
    #[serde(default)]
    pub clips: BTreeMap<String, String>,
    /// 本阶段常驻叠加层，从进入阶段的时刻起播放：循环动画按循环播放，其余停在末帧（外壳张开、光环展开、材质脉动等）。
    #[serde(default)]
    pub layers: Vec<String>,
    /// 进入本阶段时的一次性叠加层。
    #[serde(default)]
    pub enter: Option<String>,
    /// 本阶段显示 / 隐藏的骨骼子树。
    #[serde(default)]
    pub show: Vec<String>,
    #[serde(default)]
    pub hide: Vec<String>,
}

fn d_scale() -> f32 {
    1.0
}

impl Default for Look {
    fn default() -> Self {
        Look {
            archetype: "humanoid".into(),
            palette: Palette::default(),
            gear: vec![],
            scale: 1.0,
            build: BTreeMap::new(),
            model: None,
            model_animation: None,
            hover: 0.0,
            phases: vec![],
            tag_color: None,
            eye_height: None,
            sidecar: None,
            rig: None,
            fallback: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PhaseLook {
    #[serde(default)]
    pub shell: Option<[f32; 3]>,
    #[serde(default)]
    pub core: Option<[f32; 3]>,
    #[serde(default)]
    pub glow: Option<[f32; 3]>,
    /// 外壳张开程度 0..1。
    #[serde(default)]
    pub open: f32,
    /// 外壳碎裂/离散程度 0..1。
    #[serde(default)]
    pub fracture: f32,
    /// 环绕晶阵的环数与每环数量。
    #[serde(default)]
    pub rings: Vec<u32>,
    #[serde(default)]
    pub hover: Option<f32>,
    #[serde(default)]
    pub scale: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AbilityBinding {
    /// 施法期间的肢体动作片段（覆盖 action 映射）。
    #[serde(default)]
    pub pose: Option<String>,
    /// 自动导演的兴趣权重乘子。
    #[serde(default)]
    pub weight: Option<f32>,
    /// 显示名（HUD 字幕）。
    #[serde(default)]
    pub label: Option<String>,
    /// 事件类型 → 基元。
    #[serde(flatten)]
    pub on: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prim {
    pub kind: String,
    #[serde(flatten)]
    pub p: Map<String, Value>,
}

impl Prim {
    pub fn num(&self, k: &str) -> Option<f32> {
        self.p.get(k).and_then(Value::as_f64).map(|v| v as f32)
    }
    pub fn f(&self, k: &str, d: f32) -> f32 {
        self.num(k).unwrap_or(d)
    }
    pub fn s(&self, k: &str) -> Option<&str> {
        self.p.get(k).and_then(Value::as_str)
    }
    pub fn b(&self, k: &str, d: bool) -> bool {
        self.p.get(k).and_then(Value::as_bool).unwrap_or(d)
    }
    pub fn color(&self, k: &str, d: [f32; 4]) -> [f32; 4] {
        match self.p.get(k).and_then(Value::as_array) {
            Some(a) if a.len() >= 3 => {
                let g = |i: usize| a.get(i).and_then(Value::as_f64).map(|v| v as f32);
                [g(0).unwrap_or(d[0]), g(1).unwrap_or(d[1]), g(2).unwrap_or(d[2]), g(3).unwrap_or(d[3])]
            }
            _ => d,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectorTuning {
    /// 事件类型 → 兴趣权重。
    #[serde(default)]
    pub weights: BTreeMap<String, f32>,
    /// 事件类型 → 自动慢放（rate, 前置 tick, 后置 tick）。
    #[serde(default)]
    pub slowmo: BTreeMap<String, [f32; 3]>,
    /// 事件类型 → 自动导演镜头模板（threat/caster/boss/impact/support/reveal/summon/fall/group）。
    #[serde(default)]
    pub shots: BTreeMap<String, String>,
}

/// 一条事件解析出的基元，以及解析来源（写进报告，便于追溯）。
#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub source: String,
    pub prims: Vec<Prim>,
}

pub fn load_str(src: &str) -> Result<VisualsDoc, String> {
    let v: VisualsDoc = serde_json::from_str(src).map_err(|e| format!("visuals JSON 无效：{e}"))?;
    Ok(v)
}

impl VisualsDoc {
    pub fn validate(&self, d: &mut Diags) {
        if self.format != FORMAT {
            d.error("visuals.format", "format", format!("期望 \"{FORMAT}\""));
        }
        for (name, b) in &self.abilities {
            for (k, v) in &b.on {
                if parse_prims(v).is_none() {
                    d.warn("visuals.ability", format!("abilities.{name}.{k}"), "无法解析为基元列表（对象或数组）");
                }
            }
        }
    }

    /// 演员外观：byId → byModel → byRole → byTeam → default。
    pub fn look_for(&self, a: &ActorDef) -> (Look, String) {
        if let Some(l) = self.actors.by_id.get(&a.id) {
            return (l.clone(), format!("actors.byId.{}", a.id));
        }
        if let Some(m) = &a.model {
            if let Some(l) = self.actors.by_model.get(m) {
                return (l.clone(), format!("actors.byModel.{m}"));
            }
        }
        if let Some(l) = self.actors.by_role.get(&a.role) {
            return (l.clone(), format!("actors.byRole.{}", a.role));
        }
        if let Some(l) = self.actors.by_team.get(&a.team) {
            return (l.clone(), format!("actors.byTeam.{}", a.team));
        }
        (self.actors.default.clone().unwrap_or_default(), "actors.default".into())
    }

    /// action 字符串 → 片段名。
    pub fn clip_for_action(&self, action: &str) -> Option<&str> {
        if let Some(c) = self.actions.get(action) {
            return Some(c);
        }
        self.actions
            .iter()
            .filter(|(k, _)| k.ends_with('*') && action.starts_with(&k[..k.len() - 1]))
            .max_by_key(|(k, _)| k.len())
            .map(|(_, v)| v.as_str())
    }

    /// 事件 → 基元：`fx` 键 → `abilities[ability][type]` → `defaults[type]` → `defaults["*"]`。
    pub fn resolve(&self, e: &Event) -> Resolved {
        if let Some(fx) = &e.fx {
            if let Some(p) = self.fx.get(fx) {
                return Resolved { source: format!("fx.{fx}"), prims: p.clone() };
            }
        }
        // 子类型键（如 shield.gain / interrupt.interrupted）优先于 `type`。
        let sub = e.sub_kind();
        let kinds: Vec<&str> = sub.as_deref().into_iter().chain([e.kind.as_str()]).collect();
        if let Some(ab) = &e.ability {
            if let Some(b) = self.abilities.get(ab) {
                for k in &kinds {
                    if let Some(p) = b.on.get(*k).and_then(parse_prims) {
                        return Resolved { source: format!("abilities.{ab}.{k}"), prims: p };
                    }
                }
            }
        }
        for k in &kinds {
            if let Some(p) = self.defaults.get(*k) {
                return Resolved { source: format!("defaults.{k}"), prims: p.clone() };
            }
        }
        if let Some(p) = self.defaults.get("*") {
            return Resolved { source: "defaults.*".into(), prims: p.clone() };
        }
        Resolved { source: "none".into(), prims: vec![] }
    }

    pub fn weight(&self, e: &Event) -> f32 {
        let base = e.sub_kind().and_then(|k| self.director.weights.get(&k).copied()).or_else(|| self.director.weights.get(&e.kind).copied()).unwrap_or(0.5);
        let mul = e.ability.as_ref().and_then(|a| self.abilities.get(a)).and_then(|b| b.weight).unwrap_or(1.0);
        base * mul
    }

    pub fn director_shot(&self, e: &Event) -> Option<&str> {
        e.sub_kind().and_then(|k| self.director.shots.get(&k)).or_else(|| self.director.shots.get(&e.kind)).map(String::as_str)
    }

    pub fn ability_pose(&self, ability: &str) -> Option<&str> {
        self.abilities.get(ability).and_then(|b| b.pose.as_deref())
    }

    pub fn ability_label<'a>(&'a self, ability: &'a str) -> &'a str {
        self.abilities.get(ability).and_then(|b| b.label.as_deref()).unwrap_or(ability)
    }
}

fn parse_prims(v: &Value) -> Option<Vec<Prim>> {
    match v {
        Value::Array(_) => serde_json::from_value(v.clone()).ok(),
        Value::Object(_) => serde_json::from_value::<Prim>(v.clone()).ok().map(|p| vec![p]),
        _ => None,
    }
}
