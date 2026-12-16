//! Bake the same resolved Plan used by the scene preview. Part identity is a
//! slot on a bone, so a skin change can use a model swap without respawning.
use crate::{
    bake::{BakeResult, Pose},
    capability::Occurrence,
    itemfx_export::{self as item, LayerExport, TrackSource, M4},
    jsonv::{is_resource_location, Issues},
    pack::{pretty, ModelInfo},
    playback::MAX_MODELS,
    source::{EntitySrc, LayerSrc, SampledLayer, SoundSrc, Source, MAX_SOUNDS},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use studio_choreography::{
    parse_inputs, parse_timeline,
    plan::{view_mask, VIEW_ALL},
    Plan, Viewer,
};

fn placement(offset: [f64; 3], yaw: f64, scale: f64) -> M4 {
    let mut m = item::ry(yaw);
    for i in 0..3 {
        for v in &mut m[i][..3] {
            *v *= scale;
        }
        m[i][3] = offset[i];
    }
    m
}

fn position(m: &M4, p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][3] + (0..3).map(|j| m[i][j] * p[j]).sum::<f64>())
}

fn vanilla_sound(key: &str) -> bool {
    key.starts_with("minecraft:") && is_resource_location(key)
}

// Blockbench times are seconds held in f32 by studio-model. Snap only the
// rounding uncertainty of the conversion, before any half-open window test.
fn normalized_tick(t: f64) -> f64 {
    let error = (f64::from(f32::EPSILON) * t.abs().max(1.0)).min(1e-3);
    if (t - t.round()).abs() <= error {
        t.round()
    } else {
        t
    }
}

/// Repeat a resolved local event at every layer loop, including events between
/// integer samples. Limit work before allocating or appending to the playback.
fn sounds(
    src: &mut Source,
    clock: (f64, Option<f64>, f64, Option<f64>),
    local: f64,
    clip_end: Option<f64>,
    sound: &SoundSrc,
    occs: &mut Vec<Occurrence>,
) -> Result<usize, String> {
    let (start, end, rate, period) = clock;
    let stop = end.unwrap_or(src.duration as f64).min(src.duration as f64);
    let local = normalized_tick(local);
    let local_stop = period.unwrap_or(f64::INFINITY).min(clip_end.unwrap_or(f64::INFINITY));
    if local < 0.0 || local >= local_stop {
        return Ok(0);
    }
    let mut n = 0;
    let mut rounded = false;
    loop {
        let cycle = n as f64 * period.unwrap_or_default();
        let t = normalized_tick(start + (cycle + local) / rate);
        let window_end = stop.min(normalized_tick(start + (cycle + local_stop) / rate));
        if t >= window_end {
            break;
        }
        if src.sounds.len() >= MAX_SOUNDS {
            return Err("sound event budget exceeded".into());
        }
        let window_start = normalized_tick(start + cycle / rate);
        let tick = (t.round() as u32)
            .min(window_end.ceil() as u32 - 1)
            .max(window_start.ceil() as u32);
        if tick as f64 >= window_end {
            return Err("no playback tick in sound window".into());
        }
        if (t - tick as f64).abs() > 1e-5 && !rounded {
            rounded = true;
            occs.push(Occurrence::new("timing.subtick", &sound.pointer));
        }
        src.sounds.push(SoundSrc { tick, ..sound.clone() });
        n += 1;
        if period.is_none() {
            break;
        }
    }
    Ok(n)
}

fn cube(src: &Source, out: &mut LayerExport, rgba: [u8; 4], emissive: bool) -> Result<String, String> {
    let tag = format!(
        "{}/choreo/{:02x}{:02x}{:02x}{:02x}_{}",
        src.id, rgba[0], rgba[1], rgba[2], rgba[3], emissive as u8
    );
    let key = format!("{}:{tag}", src.namespace);
    let root = format!("assets/{}", src.namespace);
    let path = format!("{root}/items/{tag}.json");
    if out.files.contains_key(&path) {
        return Ok(key);
    }
    if out.infos.len() >= MAX_MODELS {
        return Err("choreography model budget exceeded".into());
    }
    let tex = format!("{}:item/{tag}", src.namespace);
    out.files
        .insert(path, pretty(&json!({"model":{"type":"minecraft:model","model":tex}})));
    let mut model = crate::scene_import::box_model();
    model["textures"] = json!({"all":tex});
    if emissive {
        model["elements"][0]["shade"] = json!(false);
        model["elements"][0]["light_emission"] = json!(15);
    }
    out.files
        .insert(format!("{root}/models/item/{tag}.json"), pretty(&model));
    out.files.insert(
        format!("{root}/textures/item/{tag}.png"),
        crate::png::encode_rgba(1, 1, &rgba),
    );
    out.infos.push(ModelInfo {
        key: key.clone(),
        size: [1.0; 3],
        center: [0.0; 3],
        color: [0, 1, 2].map(|i| rgba[i] as f64 / 255.0),
    });
    Ok(key)
}

// The interpolation grid cannot prove that every discrete state was sampled.
// Inspect the resolved, viewer-filtered object/skin intervals, independently
// of the pose samples. A one-tick flash can be shorter than any fixed grid.
fn missed_states(
    plan: &Plan,
    viewer: &Viewer,
    layer: &SampledLayer,
    duration: u32,
    pointer: &str,
    occs: &mut Vec<Occurrence>,
) -> Result<Vec<serde_json::Value>, String> {
    let (start, end, rate, period, ..) = layer.timing;
    let horizon = (end.unwrap_or(duration as f64).min(duration as f64) - start).max(0.0) * rate;
    let cycle = period.unwrap_or(horizon);
    if cycle <= 0.0 {
        return Ok(vec![]);
    }
    let cycles = (horizon / cycle).ceil() as usize;
    let mut sources = BTreeMap::<_, Vec<_>>::new();
    for event in &plan.events {
        if matches!(
            event.kind,
            "spawn" | "remove" | "visibility" | "swap_part" | "remap_model"
        ) {
            if let (Some(target), Some(source)) = (event.target.as_deref(), plan.event_source(event)) {
                sources.entry((target, event.tick)).or_default().push(source);
            }
        }
    }
    let mut losses = BTreeSet::new();
    let mut details = Vec::new();
    let mut inspected = 0;
    for obj in &plan.objects {
        // Re-applying an identical skin or visibility flag must not split
        // a single short state into two apparent no-ops.
        let mut cuts = vec![obj.spawn];
        cuts.extend(obj.vis.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1].0));
        cuts.extend(obj.skins.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1].0));
        cuts.sort_unstable();
        cuts.dedup();
        let limit = obj.draw_end().min(plan.duration_ticks as f64).min(cycle);
        let state = |t: f64| -> Result<Vec<_>, String> {
            if t < obj.spawn as f64 || t >= limit {
                return Ok(vec![]);
            }
            let frame = plan.sample_with(t, viewer, false).map_err(|e| e.to_string())?;
            Ok(frame
                .draws
                .into_iter()
                .filter(|d| d.object == obj.id)
                .map(|d| (d.bone, d.model, d.part, d.texture, d.color, d.emissive))
                .collect())
        };
        // A socket without geometry or a skin change while hidden can alter
        // the plan without changing this viewer's draw list. Only split at
        // visible changes, so a short interval keeps its real entry and exit.
        let mut boundaries = vec![obj.spawn];
        for &tick in cuts.iter().skip(1) {
            let t = tick as f64;
            if t >= limit.min(horizon) {
                break;
            }
            if state(t - 1e-6)? != state(t)? {
                boundaries.push(tick);
            }
        }
        for (i, &a) in boundaries.iter().enumerate() {
            let lo = a as f64;
            let hi = boundaries.get(i + 1).map_or(limit, |&b| b as f64);
            if lo >= hi || lo >= horizon {
                continue;
            }
            // An interval containing an integer playback tick in every cycle
            // cannot be skipped. The final cycle can be clipped by endTick.
            let fades_in = a == obj.spawn && obj.fade_in.is_some_and(|f| f.ticks > 0);
            let first_cycle = if !fades_in && hi - lo >= rate {
                cycles.saturating_sub(1)
            } else {
                0
            };
            for n in first_cycle..cycles {
                inspected += 1;
                if inspected > crate::playback::MAX_OPS {
                    return Err("choreography interval budget exceeded".into());
                }
                let offset = n as f64 * cycle;
                let right = hi.min(horizon - offset);
                if right <= lo {
                    continue;
                }
                let begin = start + (lo + offset) / rate;
                // Alpha is zero at the exact start of a fade-in.
                let first = if fades_in { begin.floor() + 1.0 } else { begin.ceil() };
                let stop = start + (right + offset) / rate;
                if first < stop {
                    continue;
                }
                let current = state((lo + right) * 0.5)?;
                let previous = state(lo - 1e-6)?;
                let next = if right == hi { state(hi)? } else { vec![] };
                if current == previous || current == next {
                    continue;
                }
                let feature = if current.len() != previous.len() || current.is_empty() {
                    "choreography.subtick_part"
                } else {
                    "choreography.subtick_material"
                };
                // A -> B -> A loses both the entry and the return transition.
                // Do not blame an unrelated later change to a distinct state.
                let mut affected = BTreeSet::new();
                for tick in [Some(a), (next == previous && right == hi).then_some(hi as u32)]
                    .into_iter()
                    .flatten()
                {
                    if let Some(paths) = sources.get(&(obj.id.as_str(), tick)) {
                        affected.extend(paths.iter().copied());
                    }
                }
                if affected.is_empty() {
                    if let Some(paths) = sources.get(&(obj.id.as_str(), obj.spawn)) {
                        affected.extend(paths.iter().copied());
                    }
                }
                if affected.is_empty() {
                    return Err(format!("no source for missed state of {} at {a}", obj.id));
                }
                for source in &affected {
                    losses.insert((feature, format!("{pointer}/timeline{source}")));
                }
                details.push(json!({
                    "object":obj.id,"localStart":a,"localEnd":right,"cycle":n,
                    "start":begin,"end":stop,"feature":feature,"sources":affected
                }));
            }
        }
    }
    occs.extend(losses.into_iter().map(|(f, p)| Occurrence::new(f, p)));
    Ok(details)
}

struct Sample {
    pose: Pose,
    matrix: M4,
    rgba: [u8; 4],
    emissive: bool,
}

pub(crate) fn export(
    src: &mut Source,
    l: &LayerSrc,
    s: &SampledLayer,
    budget: usize,
    taken: &mut BTreeSet<String>,
    occs: &mut Vec<Occurrence>,
    iss: &mut Issues,
) -> Result<LayerExport, String> {
    let text = fs::read_to_string(src.dir.join(&s.file)).map_err(|e| e.to_string())?;
    let parsed = parse_timeline(&text).map_err(|e| format!("{e:?}"))?;
    let inputs = s
        .inputs
        .as_ref()
        .map(|path| {
            let json = fs::read_to_string(src.dir.join(path)).map_err(|e| e.to_string())?;
            parse_inputs(&json).map_err(|e| format!("{e:?}"))
        })
        .transpose()?;
    let plan = Plan::build(&parsed.timeline, inputs.as_ref()).map_err(|e| format!("{e:?}"))?;
    let viewer = Viewer::parse(s.viewer.as_deref().unwrap_or("spectator")).ok_or("invalid viewer")?;
    let p = &l.pointer;
    let mut features = BTreeSet::new();
    for i in parsed.warnings.iter().chain(&plan.issues) {
        iss.warn(
            "choreography.diagnostic",
            format!("{p}/timeline"),
            format!("{} {}: {}", i.path, i.code, i.message),
        );
        features.insert("choreography.cue");
    }
    if s.inputs.is_some() {
        occs.push(Occurrence::new("choreography.input", format!("{p}/inputs")));
    }
    let (start, end, rate, period, off, yaw, scale) = s.timing;
    let place = placement(off, yaw, scale);
    if start.fract() != 0.0
        || end.is_some_and(|x| x.fract() != 0.0)
        || period.is_some_and(|x| (x / rate).fract() != 0.0)
    {
        features.insert("timing.subtick");
    }
    if viewer != Viewer::spectator()
        || plan
            .events
            .iter()
            .any(|e| e.views.as_deref().is_some_and(|v| view_mask(v) != VIEW_ALL))
        || plan
            .objects
            .iter()
            .any(|o| o.vis.iter().any(|(_, v)| v.views != VIEW_ALL))
    {
        features.insert("choreography.viewer");
    }
    let missed = missed_states(&plan, &viewer, s, src.duration, p, occs)?;
    let mut sound_count = 0;
    for e in &plan.events {
        if !viewer.sees_event(e) {
            continue;
        }
        match e.kind {
            "sound" => {
                let sound = e.data["sound"].as_str().unwrap_or_default();
                let volume = e.data["volume"].as_f64().unwrap_or(1.0);
                let pitch = e.data["pitch"].as_f64().unwrap_or(1.0);
                if !vanilla_sound(sound) || !(0.0..=16.0).contains(&volume) || !(0.5..=2.0).contains(&pitch) {
                    features.insert("choreography.cue");
                    continue;
                }
                let op = SoundSrc {
                    tick: 0,
                    sound: sound.into(),
                    category: "player".into(),
                    volume,
                    pitch,
                    offset: position(&place, e.position.unwrap_or_default()),
                    entity: None,
                    pointer: format!("{p}/timeline"),
                };
                sound_count += sounds(src, (start, end, rate, period), e.tick as f64, None, &op, occs)?;
            }
            "cue" => {
                features.insert("choreography.cue");
            }
            "camera" => {
                features.insert("camera.control");
            }
            _ => {}
        }
    }
    if sound_count > 0 {
        features.insert("sound.vanilla");
    }
    let mut out = LayerExport {
        layer: l.index,
        files: Default::default(),
        infos: vec![],
        entities: vec![],
        stats: json!({}),
    };
    let mut tracks: BTreeMap<(String, String, usize), BTreeMap<usize, Sample>> = BTreeMap::new();
    let mut left = BTreeMap::new();
    let mut count = 0;
    // Two samples per tick keep interpolation error measurable. Never round
    // hidden intervals together or interpolate across a despawn.
    const N: usize = 2;
    // Sample the left limit independently so loop boundaries, teleports
    // and part swaps cannot turn into a one-tick sweep.
    for (k, before) in (0..=src.duration as usize * N).flat_map(|k| [(k, false), (k, true)]) {
        if before && (k == 0 || k % N != 0) {
            continue;
        }
        if !before && k == src.duration as usize * N {
            continue;
        }
        let scene_tick = k as f64 / N as f64 - if before { 1e-6 } else { 0.0 };
        let Some(t) = s.local_tick(scene_tick) else { continue };
        if t > plan.duration_ticks as f64 {
            continue;
        }
        let frame = plan.sample_with(t, &viewer, false).map_err(|e| e.to_string())?;
        let mut slots = BTreeMap::new();
        for draw in frame.draws {
            count += 1;
            if count > crate::playback::MAX_OPS * (N + 1) {
                return Err("choreography sample budget exceeded".into());
            }
            let slot = slots.entry((draw.object.clone(), draw.bone.clone())).or_insert(0);
            let key = (draw.object, draw.bone, *slot);
            *slot += 1;
            let m = std::array::from_fn(|i| std::array::from_fn(|j| draw.matrix[4 * j + i] as f64));
            let matrix = item::mul(&place, &m);
            if !matrix.iter().flatten().all(|v| v.is_finite()) {
                return Err("non-finite part matrix".into());
            }
            let (pose, shear) = item::decompose(&matrix);
            if before {
                left.entry(key).or_insert_with(BTreeMap::new).insert(k, (pose, matrix));
                continue;
            }
            if shear > 1e-5 {
                features.insert("choreography.sampling");
            }
            let mut rgba = [0; 4];
            if k % N == 0 {
                let [r, g, b] = draw.color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                let a = (draw.alpha.clamp(0.0, 1.0) * 15.0).round().max(1.0) as u8 * 17;
                if draw.texture.is_some() || draw.alpha < 1.0 {
                    features.insert("choreography.material");
                }
                rgba = [r, g, b, a];
            }
            tracks.entry(key).or_default().insert(
                k,
                Sample {
                    pose,
                    matrix,
                    rgba,
                    emissive: draw.emissive,
                },
            );
        }
    }
    let mut max_error = item::Err3::default();
    let mut fallback = vec![];
    let mut tracks: Vec<_> = tracks.into_iter().collect();
    // Keep the most visible parts as displays. A stable sort gives a
    // reproducible tie break by object, bone and slot.
    tracks.sort_by_cached_key(|(_, samples)| {
        std::cmp::Reverse(
            samples
                .values()
                .map(|v| {
                    let [x, y, z] = v.pose.s;
                    ((x * y).abs().max((y * z).abs()).max((x * z).abs()) * 1e6) as u64
                })
                .max()
                .unwrap_or(0),
        )
    });
    for ((object, bone, slot), samples) in tracks {
        let grid = |k: usize| samples.get(&k).map(|s| (s.pose, s.matrix));
        let limits = left.remove(&(object.clone(), bone.clone(), slot)).unwrap_or_default();
        let at = |t: f64| limits.get(&((t * N as f64).round() as usize)).copied();
        let mut ticks = samples.keys().copied().filter(|k| k % N == 0).peekable();
        if ticks.peek().is_none() && missed.is_empty() {
            features.insert("choreography.subtick_part");
        }
        while let Some(first) = ticks.next() {
            let initial = &samples[&first];
            let spawn = (first / N) as u32;
            let mut last = first;
            while let Some(&k) = ticks.peek() {
                if k != last + N || samples[&k].emissive != initial.emissive {
                    break;
                }
                ticks.next();
                last = k;
            }
            let despawn = (last / N) as u32 + 1;
            if out.entities.len() >= budget {
                features.insert("choreography.part_particles");
                fallback.push(json!({"object":object,"bone":bone,"slot":slot,"start":spawn,"end":despawn}));
                let mut lane = crate::spatial_export::Lane::default();
                for k in (first..=last).step_by(N) {
                    let v = &samples[&k];
                    lane.push((k / N) as u32, v.pose.t, v.rgba.map(|c| c as f64 / 255.0));
                }
                lane.finish(src, p);
                continue;
            }
            let mut swaps = vec![];
            let model = cube(src, &mut out, initial.rgba, initial.emissive)?;
            for k in (first + N..=last).step_by(N) {
                let v = &samples[&k];
                if v.rgba != samples[&(k - N)].rgba {
                    swaps.push(((k / N) as u32, cube(src, &mut out, v.rgba, v.emissive)?));
                }
            }
            let b = item::bake_track(&TrackSource {
                spawn,
                end: Some(despawn),
                duration: src.duration,
                n: N,
                grid: &grid,
                at: &at,
                left_limit: true,
            });
            if !b.err.small() {
                features.insert("choreography.sampling");
            }
            max_error = max_error.max(b.err);
            let id = item::unique_id(
                &format!("ch{}_{}", l.index, item::sanitize(&format!("{object}_{bone}_{slot}"))),
                taken,
            );
            out.entities.push((
                EntitySrc {
                    id,
                    model,
                    spawn,
                    despawn,
                    despawn_explicit: true,
                    billboard: "fixed".into(),
                    brightness: initial.emissive.then_some(15),
                    view_range: 1.0,
                    keyframes: vec![],
                    swaps,
                    pointer: p.clone(),
                    layer: Some(l.index),
                },
                BakeResult {
                    spawn: Some(b.spawn_pose),
                    segments: b.segs,
                    max_t: b.err.t,
                    max_s: b.err.s,
                    max_r: b.err.r,
                    lag_t: b.lag.t,
                    lag_r: b.lag.r,
                    ..Default::default()
                },
            ));
        }
    }
    if !left.is_empty() && missed.is_empty() {
        features.insert("choreography.subtick_part");
    }
    if !out.entities.is_empty() {
        features.insert("choreography.pose");
    }
    for f in features {
        occs.push(Occurrence::new(f, format!("{p}/timeline")));
    }
    out.stats = json!({"timeline":plan.id,"entities":out.entities.len(),"models":out.infos.len(),
        "sounds":sound_count,"missedStates":missed,"particleParts":fallback,"maxError":max_error.json(),"viewer":s.viewer.as_deref().unwrap_or("spectator")});
    Ok(out)
}

// studio-model sorts effects stably by time and produces one event for
// each data point. Keep the original keyframe pointer through this sort.
fn cue_origins(doc: &serde_json::Value, index: usize, base: &str) -> Vec<String> {
    let mut origins = vec![];
    let path = format!("{base}/animations/{index}/animators");
    for (id, track) in doc["animations"][index]["animators"].as_object().into_iter().flatten() {
        if id != "effects" && track["type"] != "effect" {
            continue;
        }
        let key = crate::jsonv::ptr(&path, id);
        for (i, frame) in track["keyframes"].as_array().into_iter().flatten().enumerate() {
            if !matches!(frame["channel"].as_str(), Some("sound" | "particle" | "timeline")) {
                continue;
            }
            let time = frame["time"]
                .as_f64()
                .map(|v| v as f32)
                .or_else(|| frame["time"].as_str()?.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or_default()
                .max(0.0);
            for _ in frame["data_points"].as_array().into_iter().flatten() {
                origins.push((time, format!("{key}/keyframes/{i}")));
            }
        }
    }
    origins.sort_by(|a, b| a.0.total_cmp(&b.0));
    origins.into_iter().map(|(_, p)| p).collect()
}

/// Refine model_export's aggregate cue diagnostic after the pose bake.
/// Unsupported particle/script cues remain explicit omissions. Old drafts
/// that opted out of cues keep that choice unless a sound mapping is approved.
pub(crate) fn model_sounds(
    src: &mut Source,
    l: &LayerSrc,
    s: &crate::source::ModelSpec,
    occs: &mut Vec<Occurrence>,
) -> Result<(), String> {
    use crate::source::ModelDriver;
    use studio_model::{
        prism_ward::{WardDirector, WardScript},
        Layer, LoopMode, Mat4, Model, Playback,
    };
    let text = fs::read_to_string(src.dir.join(&s.model)).map_err(|e| e.to_string())?;
    let doc = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let model = Model::from_bbmodel_value(&doc).map_err(|e| e.to_string())?;
    let place = placement(s.offset, s.yaw_deg, s.scale);
    let clock = (s.start_tick, s.end_tick, s.time_scale, s.loop_ticks);
    let end =
        (s.end_tick.unwrap_or(src.duration as f64).min(src.duration as f64) - s.start_tick).max(0.0) * s.time_scale;
    let horizon = s.loop_ticks.unwrap_or(end).min(normalized_tick(end));
    let omit = src
        .degrade
        .iter()
        .any(|d| d.feature == "model.cues" && d.action == "omit")
        && !src
            .degrade
            .iter()
            .any(|d| d.feature == "model.sound_alias" && d.action == "approximate");
    let ptr = format!(
        "{}/{}",
        l.pointer,
        if matches!(&s.driver, ModelDriver::Play(_)) {
            "play"
        } else {
            "director"
        }
    );
    occs.retain(|o| o.feature != "model.cues" || o.pointer != ptr);
    let mut outcomes = BTreeMap::<String, BTreeSet<&str>>::new();
    let dir = src.dir.clone();
    let mut emit = |source: &str,
                    tick: f64,
                    stop: Option<f64>,
                    channel: &str,
                    effect: &str,
                    locator: &str,
                    point: Option<[f32; 3]>|
     -> Result<&'static str, String> {
        if channel != "sound" || (!locator.is_empty() && point.is_none()) {
            return Ok("model.cues");
        }
        let (feature, key) = if vanilla_sound(effect) {
            ("model.sound", effect)
        } else if !omit && !effect.is_empty() && !effect.contains(':') {
            ("model.sound_alias", "minecraft:block.amethyst_block.chime")
        } else {
            return Ok("model.cues");
        };
        let sound = SoundSrc {
            tick: 0,
            sound: key.into(),
            category: "player".into(),
            volume: 1.0,
            pitch: 1.0,
            offset: position(&place, point.unwrap_or_default().map(f64::from)),
            entity: None,
            pointer: source.into(),
        };
        Ok(if sounds(src, clock, tick, stop, &sound, occs)? > 0 {
            feature
        } else {
            "model.sound_outside"
        })
    };
    match &s.driver {
        ModelDriver::Play(items) => {
            let mut pb = Playback {
                life_origin_tick: 0.0,
                ..Default::default()
            };
            for it in items {
                let i = model.animation_index(&it.animation).ok_or("unknown animation")?;
                let mut layer = Layer::new(i, it.start_tick)
                    .speed(it.speed as f32)
                    .weight(it.weight as f32);
                if let Some(stop) = it.stop_tick {
                    layer = layer.stop_at(stop);
                }
                if let Some(mode) = it.mode.as_deref() {
                    layer = layer.mode(match mode {
                        "loop" => LoopMode::Loop,
                        "hold" => LoopMode::Hold,
                        _ => LoopMode::Once,
                    });
                }
                pb.layers.push(layer);
            }
            for layer in &pb.layers {
                let anim = &model.animations[layer.animation];
                let speed = layer.speed as f64;
                let period = normalized_tick((anim.length + anim.loop_delay) as f64 * 20.0 / speed);
                let looping = layer.mode.unwrap_or(anim.loop_mode) == LoopMode::Loop && period > 0.0;
                let origins = cue_origins(&doc, layer.animation, &l.pointer);
                if origins.len() != anim.events.len() {
                    return Err(format!("cannot resolve cue sources for {}", anim.name));
                }
                for (e, source) in anim.events.iter().zip(origins) {
                    let result = outcomes.entry(source.clone()).or_default();
                    if e.channel != "sound" || !e.script.is_empty() || speed <= 0.0 || e.time > anim.length + 1e-5 {
                        result.insert("model.cues");
                        continue;
                    }
                    let first =
                        normalized_tick(layer.start_tick + (anim.start_delay as f64 + e.time as f64) * 20.0 / speed);
                    let mut tick = first;
                    if looping && tick < 0.0 {
                        tick = normalized_tick(tick + (-tick / period).ceil() * period);
                    }
                    let mut iterations = 0;
                    while tick >= 0.0 && tick < horizon && layer.stop_tick.map_or(true, |stop| tick < stop) {
                        let point = model
                            .locator_index(&e.locator)
                            .map(|i| model.sample(&pb, tick, Mat4::IDENTITY).locator(&model, i).position);
                        result.insert(emit(
                            &source,
                            tick,
                            layer.stop_tick,
                            &e.channel,
                            &e.effect,
                            &e.locator,
                            point,
                        )?);
                        if !looping {
                            break;
                        }
                        iterations += 1;
                        if iterations > MAX_SOUNDS {
                            return Err("model cue loop exceeds budget".into());
                        }
                        tick = normalized_tick(tick + period);
                    }
                }
            }
        }
        ModelDriver::PrismWard { events } => {
            let script = WardScript::parse(&fs::read_to_string(dir.join(events)).map_err(|e| e.to_string())?)?;
            let director = WardDirector::new(&model, script.events.clone(), Default::default())?;
            let anchor = |t| script.owner_position(t);
            let mut prev = -1.0;
            let limit = horizon.min(script.duration_ticks as f64);
            if limit > crate::playback::MAX_TICK as f64 {
                return Err("director cue window exceeds budget".into());
            }
            for i in 0..=limit.ceil() as u32 {
                let t = (i as f64).min(limit);
                for c in director.effects_between(prev, t, &anchor) {
                    outcomes
                        .entry(ptr.clone())
                        .or_default()
                        .insert(emit(&ptr, c.tick, None, &c.channel, &c.effect, &c.locator, c.position)?);
                }
                prev = t;
            }
        }
    }
    for (source, mut features) in outcomes {
        if features.len() > 1 {
            features.remove("model.sound_outside");
        }
        if features.is_empty() {
            features.insert("model.sound_outside");
        }
        for f in features {
            occs.push(Occurrence::new(f, &source));
        }
    }
    Ok(())
}
