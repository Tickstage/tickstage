use super::*;
#[derive(Default, Clone)]
pub(super) struct Call {
    pub name: String,
    pub args: BTreeMap<String, String>,
    pub target: String,
    pub selector: BTreeMap<String, String>,
    pub trigger: String,
    pub extra: String,
}

fn part(s: &str) -> Option<(String, BTreeMap<String, String>)> {
    let (name, attrs) = s.split_once('{').unwrap_or((s, ""));
    let mut args = BTreeMap::new();
    if s.contains('{') {
        for attr in attrs
            .strip_suffix('}')?
            .split(';')
            .filter(|v| !v.is_empty())
        {
            let (k, v) = attr.split_once('=')?;
            if v.is_empty()
                || args
                    .insert(
                        k.trim().to_ascii_lowercase(),
                        v.trim().trim_matches('"').to_string(),
                    )
                    .is_some()
            {
                return None;
            }
        }
    }
    Some((name.to_ascii_lowercase(), args))
}
impl Call {
    pub fn parse(n: &Node) -> Option<Self> {
        let mut tokens = n.value.split_whitespace();
        let (name, args) = part(tokens.next()?)?;
        let mut c = Self {
            name,
            args,
            ..Default::default()
        };
        for token in tokens {
            if let Some(t) = token.strip_prefix('@') {
                if !c.target.is_empty() {
                    return None;
                }
                (c.target, c.selector) = part(t)?;
            } else if let Some(t) = token.strip_prefix('~') {
                if !c.trigger.is_empty() {
                    return None;
                }
                c.trigger = t.to_ascii_lowercase();
            } else if c.extra.is_empty() {
                c.extra = token.into();
            } else {
                return None;
            }
        }
        Some(c)
    }
    pub fn arg<'a>(&'a self, names: &str, default: &'a str) -> &'a str {
        names
            .split('|')
            .find_map(|k| self.args.get(k))
            .map_or(default, String::as_str)
    }
    pub fn number(&self, names: &str, default: f64) -> Option<f64> {
        let s = self.arg(names, "");
        if s.is_empty() {
            return Some(default);
        }
        s.parse::<f64>().ok().filter(|x| x.is_finite())
    }
    pub fn count(&self, names: &str, default: u32) -> Option<u32> {
        let n = self.number(names, default as f64)?;
        (n.fract() == 0. && (0.0..=72000.0).contains(&n)).then_some(n as u32)
    }
    pub fn only(&self, keys: &str) -> bool {
        self.args.keys().all(|k| keys.split('|').any(|s| s == k))
    }
    pub fn selector(&self) -> Option<&'static str> {
        Some(match self.target.as_str() {
            "self" => "self",
            "selflocation" => "selfPoint",
            "targetlocation" => "focusPoint",
            "rtt" | "randomthreattarget" => "randomEnemy",
            "tt" | "threattable" | "target" | "" => "focus",
            "pir" | "playersinradius" | "eir" | "entitiesinradius" | "eno" | "eirr" | "eic"
            | "eil" => {
                if self.selector.get("limit").is_some_and(|l| l == "1") {
                    match self
                        .selector
                        .get("sort")
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("random") => "randomEnemy",
                        Some("furthest" | "farthest") => "farthestEnemy",
                        Some("nearest") | None => "nearestEnemy",
                        _ => return None,
                    }
                } else {
                    "self"
                }
            }
            _ => return None,
        })
    }
    pub fn area(&self, effects: Vec<Value>) -> Option<Vec<Value>> {
        let shape = match self.target.as_str() {
            "pir" | "playersinradius" | "eir" | "entitiesinradius" | "eno" => "circle",
            "eirr" => "ring",
            "eic" => "sector",
            "eil" => "rect",
            _ => return Some(effects),
        };
        let a = &self.selector;
        if a.keys().any(|k| {
            !matches!(
                k.as_str(),
                "r" | "radius" | "range" | "min" | "max" | "angle" | "length" | "limit" | "sort"
            )
        }) {
            return None;
        }
        let mut area = json!({"type":"area","shape":shape,"at":"caster","effects":effects});
        let number = |keys: &str, d: f64| -> Option<f64> {
            let n = keys
                .split('|')
                .find_map(|k| a.get(k))
                .map_or(Some(d), |s| s.parse().ok())?;
            (n.is_finite() && n >= 0.).then_some(n)
        };
        let r = number("r|radius|range|max", 5.)?;
        if shape == "rect" {
            area["length"] = json!(number("length", 8.)?);
            area["width"] = json!(2. * r);
        } else {
            area["radius"] = json!(r);
        }
        if shape == "ring" {
            let min = number("min", 1.)?;
            if min >= r {
                return None;
            }
            area["innerRadius"] = json!(min);
        }
        if shape == "sector" {
            area["angleDeg"] = json!(number("angle", 90.)?);
        }
        if let Some(n) = a.get("limit") {
            area["maxTargets"] = json!(n.parse::<u32>().ok()?);
        }
        Some(vec![area])
    }
}

// Propagate the recipient through nested calls and delays. Area and
// projectile bodies rebind the target, while an aura pulse targets its holder.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Aim {
    Target,
    Caster,
    Point,
}

impl Importer {
    pub(super) fn stance(&mut self, n: &Node, c: &Call) -> Option<String> {
        let st = id(c.arg("s|stance", ""));
        if st.is_empty()
            || !c.only("s|stance")
            || !matches!(c.target.as_str(), "" | "self")
            || !c.selector.is_empty()
        {
            self.skip(n, "stance_parameters");
            return None;
        }
        Some(st)
    }

    pub(super) fn effects(&mut self, lines: &[Node], depth: usize) -> Result<Vec<Value>> {
        self.effects_for(lines, depth, Aim::Target)
    }
    fn effects_for(&mut self, lines: &[Node], depth: usize, aim: Aim) -> Result<Vec<Value>> {
        let mut out = vec![];
        if depth > 16 || lines.len() > self.budget {
            if let Some(n) = lines.first() {
                return Err(n.invalid("cyclic or excessive skill expansion"));
            }
        }
        self.budget -= lines.len();
        for (i, n) in lines.iter().enumerate() {
            let Some(c) = Call::parse(n) else {
                self.skip(n, "invalid_mechanic");
                continue;
            };
            if !c.trigger.is_empty() {
                self.skip(n, "nested_trigger");
                continue;
            }
            if c.name == "delay" {
                if !c.target.is_empty() || !c.args.is_empty() {
                    self.skip(n, "delay_parameters");
                    continue;
                }
                let Ok(ticks) = c.extra.parse::<u32>() else {
                    self.skip(n, "invalid_delay");
                    continue;
                };
                let rest = self.effects_for(&lines[i + 1..], depth + 1, aim)?;
                if rest.is_empty() {
                    self.skip(n, "empty_delay");
                } else {
                    out.push(json!({"type":"delay","ticks":ticks,"effects":rest}));
                }
                break;
            }
            out.extend(self.expand(n, &c, depth, aim, None)?);
        }
        Ok(out)
    }
    pub(super) fn expand(
        &mut self,
        n: &Node,
        c: &Call,
        depth: usize,
        inherited: Aim,
        entry: Option<&mut Option<String>>,
    ) -> Result<Vec<Value>> {
        if c.selector().is_none() {
            self.skip(n, "unknown_selector");
            return Ok(vec![]);
        }
        if !c.selector.is_empty()
            && !matches!(
                c.target.as_str(),
                "pir"
                    | "eir"
                    | "playersinradius"
                    | "entitiesinradius"
                    | "eno"
                    | "eirr"
                    | "eic"
                    | "eil"
            )
        {
            self.skip(n, "selector_parameters");
            return Ok(vec![]);
        }
        if c.target == "tt" || c.selector.contains_key("sort") {
            self.approx(n, "selector_order");
        }
        if matches!(
            c.target.as_str(),
            "eir" | "eno" | "eirr" | "eic" | "eil" | "entitiesinradius"
        ) {
            self.approx(n, "area_team_and_anchor");
        }
        let aim = match c.target.as_str() {
            "" => inherited,
            "self" | "selflocation" => Aim::Caster,
            "targetlocation" | "target" | "tt" | "threattable" | "rtt" | "randomthreattarget"
                if inherited == Aim::Caster =>
            {
                self.skip(n, "unavailable_focus");
                return Ok(vec![]);
            }
            "targetlocation" if depth == 0 || inherited == Aim::Point => Aim::Point,
            "rtt" | "randomthreattarget" | "tt" | "threattable" if depth > 0 => {
                self.skip(n, "nested_selector");
                return Ok(vec![]);
            }
            _ => Aim::Target,
        };
        let mut effects = match c.name.as_str() {
            "skill" | "meta" | "missile" | "projectile" => {
                let projectile = matches!(c.name.as_str(), "missile" | "projectile");
                let name = id(if projectile {
                    c.arg("onhit|oh", "")
                } else {
                    c.arg("s|skill", "")
                });
                let Some(def) = self.skills.get(&name).cloned() else {
                    self.skip(n, "unknown_skill");
                    return Ok(vec![]);
                };
                self.visited.insert(name);
                self.fields(
                    &def,
                    &["Cooldown", "Conditions", "TargetConditions", "Skills"],
                );
                if depth > 0 || projectile || entry.is_some() || c.trigger == "ondeath" {
                    for k in ["Cooldown", "Conditions", "TargetConditions"] {
                        if let Some(row) = def.get(k) {
                            self.skip(row, "nested_skill_guard");
                        }
                    }
                }
                let mut body = def.list("Skills");
                let mut extracted = false;
                if let Some(stance) = entry.filter(|_| !projectile) {
                    if let Some(row) = body.first() {
                        if let Some(set) = Call::parse(row).filter(|k| {
                            k.name == "setstance" && k.trigger.is_empty() && k.extra.is_empty()
                        }) {
                            *stance = self.stance(row, &set);
                            extracted = stance.is_some();
                            body = &body[1..];
                        }
                    }
                }
                let inner =
                    self.effects_for(body, depth + 1, if projectile { Aim::Target } else { aim })?;
                if !projectile && !c.only("s|skill|repeat|repeatinterval|sync") {
                    self.skip(n, "skill_parameters");
                }
                if inner.is_empty() && !extracted {
                    self.skip(n, "empty_skill");
                    return Ok(vec![]);
                }
                if projectile {
                    if !c.only("oh|onhit|v|velocity|stopatblock|sb") {
                        self.skip(n, "projectile_parameters");
                    }
                    self.approx(n, "projectile_physics");
                    let Some(speed) = c.number("v|velocity", 10.) else {
                        self.skip(n, "invalid_speed");
                        return Ok(vec![]);
                    };
                    vec![
                        json!({"type":"projectile","speed":speed,"cover":c.arg("stopatblock|sb","true")=="true","effects":inner}),
                    ]
                } else {
                    inner
                }
            }
            "aura" | "stun" | "taunt" => {
                let name = id(c.arg("auraname|name|aura", &c.name));
                let (Some(d), Some(max), Some(interval)) = (
                    c.count("d|duration", 40),
                    c.count("maxstacks", 1),
                    c.count("i|interval", 20),
                ) else {
                    self.skip(n, "invalid_status");
                    return Ok(vec![]);
                };
                if !c.only(
                    "auraname|name|aura|d|duration|maxstacks|i|interval|ot|ontick|refreshduration",
                ) {
                    self.skip(n, "aura_parameters");
                }
                let mut status = json!({"id":name,"durationTicks":d,"maxStacks":max});
                if c.name != "aura" {
                    status["flags"] = json!([c.name]);
                    self.approx(n, "cc_semantics");
                }
                let tick = id(c.arg("ontick|ot", ""));
                if !tick.is_empty() {
                    if let Some(def) = self.skills.get(&tick).cloned() {
                        self.visited.insert(tick);
                        self.fields(&def, &["Skills"]);
                        status["tickEveryTicks"] = json!(interval);
                        status["onTick"] = json!(self.effects(def.list("Skills"), depth + 1)?);
                    } else {
                        self.skip(n, "unknown_tick_skill");
                    }
                }
                if self
                    .statuses
                    .get(&name)
                    .is_some_and(|s| s != &status && s.get("x-placeholder").is_none())
                {
                    self.approx(n, "shared_status_definition");
                }
                self.statuses.insert(name.clone(), status);
                vec![json!({"type":"status","status":name,"durationTicks":d})]
            }
            _ => {
                let Some(effect) = self.simple(n, c, aim) else {
                    self.skip(n, "unsupported_mechanic_or_expression");
                    return Ok(vec![]);
                };
                vec![effect]
            }
        };
        if !c.extra.is_empty() && c.trigger.is_empty() {
            self.skip(n, "inline_condition");
        }
        for e in &mut effects {
            if !matches!(c.name.as_str(), "skill" | "meta")
                && aim == Aim::Caster
                && matches!(
                    string(&e["type"]),
                    "status" | "heal" | "damage" | "cleanse" | "cue" | "threat"
                )
            {
                e["on"] = json!("caster");
            }
            if c.target == "target" && depth > 0 {
                self.approx(n, "inherited_focus");
            }
        }
        // Extracted stance changes have no remaining effect, but their call still needs validation.
        let empty = effects.is_empty();
        if c.args.contains_key("repeatinterval") && !c.args.contains_key("repeat") {
            self.skip(n, "invalid_repeat");
        }
        if c.args.contains_key("repeat") {
            let (Some(count), Some(interval)) =
                (c.count("repeat", 0), c.count("repeatinterval", 1))
            else {
                self.skip(n, "invalid_repeat");
                return Ok(vec![]);
            };
            effects = vec![
                json!({"type":"repeat","count":count+1,"everyTicks":interval,"effects":effects}),
            ];
        }
        let Some(effects) = c.area(effects) else {
            self.skip(n, "selector_parameters");
            return Ok(vec![]);
        };
        Ok(if empty { vec![] } else { effects })
    }
    pub(super) fn ensure_status(&mut self, name: &str) {
        self.statuses
            .entry(name.into())
            .or_insert_with(|| json!({"id":name,"durationTicks":20,"x-placeholder":true}));
    }
    fn simple(&mut self, n: &Node, c: &Call, aim: Aim) -> Option<Value> {
        let keys = match c.name.as_str() {
            "damage" | "heal" | "threat" => "a|amount",
            "auraremove" => "aura|name|auraname",
            "summon" => "t|type|a|amount|r|radius",
            "pull" | "throw" | "lunge" => "v|velocity|s|speed|force|f",
            "state" => "s|state|mid",
            "particles" | "particle" | "effect:particles" | "e:p" => {
                "p|particle|a|amount|hspread|vspread|hs|vs|s|speed"
            }
            "sound" | "effect:sound" | "e:s" => "s|sound|v|volume|p|pitch",
            _ => return None,
        };
        if !c.only(&format!("{keys}|repeat|repeatinterval")) {
            self.skip(n, "mechanic_parameters");
        }
        Some(match c.name.as_str() {
            "damage" | "heal" | "threat" => {
                json!({"type":c.name,"amount":c.number("a|amount",1.)?})
            }
            "auraremove" => {
                let name = id(c.arg(keys, ""));
                self.ensure_status(&name);
                json!({"type":"cleanse","status":name})
            }
            "summon" => {
                let template = id(c.arg("type|t", ""));
                if !self.mobs.contains_key(&template) {
                    return None;
                }
                json!({"type":"spawn","template":template,"count":c.count("a|amount",1)?,"spread":c.number("r|radius",1.5)?,
                    "at":match aim{Aim::Target=>"target",Aim::Point=>"point",Aim::Caster=>"caster"}})
            }
            "pull" | "throw" | "lunge" => {
                self.approx(n, "move_velocity_impulse");
                json!({"type":"move","mode":if c.name=="throw"{"away"}else{"toward"},
                    "who":if c.name=="lunge"{"caster"}else{"target"},"distance":c.number(keys,1.)?.abs()*2.,"ticks":4})
            }
            "state" => {
                self.approx(n, "external_model_animation");
                json!({"type":"cue","anim":c.arg("s|state","")})
            }
            _ => {
                let key = format!("fx_{}", self.fx.as_object()?.len());
                let mut spec = json!({"kind":"vanilla"});
                let resource = |s: &str| {
                    let s = s.to_ascii_lowercase();
                    if s.contains(':') {
                        s
                    } else {
                        format!("minecraft:{s}")
                    }
                };
                if matches!(c.name.as_str(), "effect:sound" | "sound" | "e:s") {
                    spec["sounds"] = json!([{"sound":resource(c.arg("s|sound","entity.player.levelup")),
                        "volume":c.number("v|volume",1.)?,"pitch":c.number("p|pitch",1.)?}]);
                } else {
                    let h = c.number("hs|hspread", 0.)?;
                    spec["particles"] = json!([{"particle":resource(c.arg("p|particle","flame")),"count":c.count("a|amount",1)?,
                        "spread":[h,c.number("vs|vspread",0.)?,h],"speed":c.number("s|speed",0.)?}]);
                }
                self.fx[&key] = spec;
                json!({"type":"cue","fx":key})
            }
        })
    }
}
