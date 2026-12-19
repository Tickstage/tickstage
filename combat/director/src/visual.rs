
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_preview: Option<crate::actors::paper::Preview>,
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    #[serde(default)]
    pub anims: BTreeMap<String, String>,
    #[serde(default)]
    pub abilities: BTreeMap<String, AbilityBinding>,
    #[serde(default)]
    pub fx: BTreeMap<String, Vec<Prim>>,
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
    pub archetype: String,
    #[serde(default)]
    pub palette: Palette,
    #[serde(default)]
    pub gear: Vec<String>,
    #[serde(default = "d_scale")]
    pub scale: f32,
    #[serde(default)]
    pub build: BTreeMap<String, f32>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub model_animation: Option<String>,
    #[serde(default)]
    pub hover: f32,
    #[serde(default)]
    pub phases: Vec<PhaseLook>,
    #[serde(default)]
    pub tag_color: Option<[f32; 3]>,
    #[serde(default)]
    pub eye_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rig: Option<ModelRig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Box<Look>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelRig {
    #[serde(default)]
    pub clips: BTreeMap<String, String>,
    #[serde(default)]
    pub anims: BTreeMap<String, String>,
    #[serde(default)]
    pub actions: BTreeMap<String, String>,
    #[serde(default)]
    pub abilities: BTreeMap<String, String>,
    #[serde(default)]
    pub events: BTreeMap<String, String>,
    #[serde(default)]
    pub phases: BTreeMap<String, PhaseRig>,
    #[serde(default)]
    pub locators: BTreeMap<String, String>,
    #[serde(default)]
    pub fallback: Option<String>,
    #[serde(default)]
    pub fp_hide: Vec<String>,
    #[serde(default)]
    pub facing: f32,
    #[serde(default)]
    pub blend_ticks: Option<f32>,
    #[serde(default)]
    pub stride: Option<f32>,
    #[serde(default)]
    pub event_weight: Option<f32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PhaseRig {
    #[serde(default)]
    pub clips: BTreeMap<String, String>,
    #[serde(default)]
    pub layers: Vec<String>,
    #[serde(default)]
    pub enter: Option<String>,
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
    #[serde(default)]
    pub open: f32,
    #[serde(default)]
    pub fracture: f32,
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
    #[serde(default)]
    pub pose: Option<String>,
    #[serde(default)]
    pub weight: Option<f32>,
    #[serde(default)]
    pub label: Option<String>,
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
    #[serde(default)]
    pub weights: BTreeMap<String, f32>,
    #[serde(default)]
    pub slowmo: BTreeMap<String, [f32; 3]>,
    #[serde(default)]
    pub shots: BTreeMap<String, String>,
}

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

    pub fn resolve(&self, e: &Event) -> Resolved {
        if let Some(fx) = &e.fx {
            if let Some(p) = self.fx.get(fx) {
                return Resolved { source: format!("fx.{fx}"), prims: p.clone() };
            }
        }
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
