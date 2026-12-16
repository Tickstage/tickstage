use super::*;
use studio_model::{
    model::FACE_NAMES, Bone, Element, Mat4, Model, Playback, PIXELS_PER_BLOCK as PX,
};

// Tags are removed by ME when deriving the runtime part ID. "mount" is
// an exact bone name, not a prefix. See MythicCraft, Modeling/Bone-Behaviors.
fn part_id(name: &str) -> &str {
    match name.split_once('_') {
        Some((
            "b" | "ob" | "h" | "hi" | "tag" | "p" | "seg" | "segf" | "tl" | "tlf" | "g" | "ir"
            | "il" | "ih" | "leash" | "phead" | "pbody" | "plarm" | "prarm" | "plleg" | "prleg",
            id,
        )) => id,
        _ => name,
    }
}
fn collision(b: &Bone) -> bool {
    b.name == "hitbox" || b.name.starts_with("b_") || b.name.starts_with("ob_")
}
fn dimensions(m: &Model, b: &Bone) -> Option<[f32; 3]> {
    let [i] = *b.elements.as_slice() else {
        return None;
    };
    let Shape::Cube(c) = &m.elements[i].shape else {
        return None;
    };
    let size: [f32; 3] = std::array::from_fn(|j| c.to[j] - c.from[j]);
    (b.children.is_empty()
        && b.locators.is_empty()
        && size.iter().all(|n| *n > 0. && *n <= 1024.)
        && (b.name.starts_with("ob_") || (size[0] - size[2]).abs() < 1e-4)
        && (b.name != "hitbox"
            || (b.parent.is_none() && b.rotation == [0.; 3] && m.elements[i].rotation == [0.; 3])))
        .then_some(size)
}

pub(super) fn validate(m: &PreparedModel, spec: &Value, id: &str) -> Result<Value> {
    let model = &m.model;
    let tr = Transform::new(spec);
    let path = format!("/models/{id}");
    if !valid_name(id) || !tr.scale.is_finite() || tr.scale <= 0. {
        return Err(
            CompileError::new("invalid_value", "invalid model ID or scale").source(MANIFEST, &path),
        );
    }
    let mut ids = BTreeSet::new();
    let mut uuids = BTreeSet::new();
    let mut authored = None;
    for b in &model.bones {
        let error = |code, reason: &str| {
            CompileError::new(code, format!("{}: {reason}", b.name)).source(&m.file, "/outliner")
        };
        let part = part_id(&b.name);
        if !valid_name(&b.name) || part.is_empty() || (part == "hitbox" && b.name != "hitbox") {
            return Err(error(
                "invalid_bone_name",
                "expected a lowercase bone name with a nonempty part ID",
            ));
        }
        if !ids.insert(part) || (!b.uuid.is_empty() && !uuids.insert(&b.uuid)) {
            return Err(error(
                "resource_conflict",
                "duplicate Model Engine part ID or bone UUID",
            ));
        }
        if collision(b) {
            let size = dimensions(model, b).ok_or_else(|| {
                error("invalid_hitbox", "expected one positive cube, square X/Z except ob_, and an unrotated root for hitbox")
            })?;
            if b.name == "hitbox" {
                authored = Some((size[0], size[1], b.origin[1]));
            }
        }
        if (b.name == "mount"
            || matches!(
                b.name.split_once('_'),
                Some((
                    "p" | "tag" | "seg" | "segf" | "tl" | "tlf" | "ir" | "il" | "ih",
                    _
                ))
            ))
            && !b.elements.is_empty()
        {
            return Err(error("invalid_bone", "expected a cube-less attachment"));
        }
    }
    if ids.contains("ts_loose") && model.elements.iter().any(|e| e.bone.is_none()) {
        return Err(CompileError::new("resource_conflict", "ts_loose").source(&m.file, "/outliner"));
    }
    for (i, e) in model.elements.iter().enumerate() {
        if needs_pivot(e) && ids.contains(format!("ts_pivot_{i}").as_str()) {
            return Err(CompileError::new(
                "resource_conflict",
                "generated pivot name already in use",
            )
            .source(&m.file, "/outliner"));
        }
    }
    for (i, t) in model.textures.iter().enumerate() {
        if t.rgba.is_none()
            || !string(&m.original["textures"][i]["source"]).starts_with("data:image/png;base64,")
        {
            return Err(
                CompileError::new("invalid_texture", "an embedded PNG is required")
                    .source(&m.file, &format!("/textures/{i}/source")),
            );
        }
    }
    let box_spec = &spec["hitbox"];
    let (source, w, h, eye) = if box_spec["mode"] == "explicit" {
        let px = |k: &str| box_spec[k].as_f64().unwrap_or(0.) as f32 * PX;
        let height = px("height");
        (
            "explicit",
            px("width"),
            height,
            if box_spec["eyeHeight"].is_number() {
                px("eyeHeight")
            } else {
                height * 0.85
            },
        )
    } else if let Some((w, h, eye)) = authored {
        ("bone", w * tr.scale, h * tr.scale, eye * tr.scale)
    } else {
        let [lo, hi] = m.bounds.ok_or_else(|| {
            CompileError::new(
                "invalid_hitbox",
                "provide explicit bounds for a model with no visible geometry",
            )
            .source(MANIFEST, &path)
        })?;
        let w = (hi[0] - lo[0]).max(hi[2] - lo[2]) * PX * tr.scale;
        let h = (hi[1] - lo[1].min(0.)) * PX * tr.scale;
        // Locator coordinates are pre-pose pixels. Sample the full parent
        // transform in the same rest pose used for the geometry bounds.
        let eye = model.locator_index("eye").map_or(h * 0.85, |index| {
            let pose = model.sample(&Playback::default(), 0., Mat4::IDENTITY);
            pose.locator(model, index).position[1] * PX * tr.scale
        });
        ("bounds", w, h, eye.clamp(0., h.max(0.)))
    };
    if ![w, h].iter().all(|v| *v > 0. && *v <= 1024.) || !(0. ..=h).contains(&eye) {
        return Err(CompileError::new(
            "invalid_hitbox",
            "width/height must be in (0,64] blocks and eye height within the hitbox",
        )
        .source(MANIFEST, &format!("{path}/hitbox")));
    }
    Ok(json!({"source":source,"width":w/PX,"height":h/PX,"eyeHeight":eye/PX}))
}

pub(crate) fn hidden_parts(m: &PreparedModel) -> Vec<&str> {
    m.model
        .bones
        .iter()
        .filter(|b| !b.visible && !collision(b))
        .map(|b| part_id(&b.name))
        .collect()
}

// Model Engine accepts item-model rotations on a cube. Move any other
// rotation to a child bone at the same pivot, retaining the parent animation.
fn needs_pivot(e: &Element) -> bool {
    matches!(e.shape, Shape::Cube(_))
        && (e.rotation.iter().filter(|&&v| v != 0.).count() > 1
            || e.rotation
                .iter()
                .any(|v| !matches!(v.abs(), 0. | 22.5 | 45.)))
}
fn placement(e: &Element, i: usize, tr: Transform) -> Value {
    let id = uuid("cube", i);
    if !needs_pivot(e) {
        return json!(id);
    }
    json!({"name":format!("ts_pivot_{i}"),"uuid":uuid("pivot",i),"origin":tr.point(e.origin),
        "rotation":tr.rotation(e.rotation),"children":[id]})
}

fn cube(e: &Element, i: usize, tr: Transform, white: usize) -> Option<Value> {
    let Shape::Cube(c) = &e.shape else {
        return None;
    };
    let mut from = tr.point(c.from);
    let mut to = tr.point(c.to);
    if tr.rotate {
        for k in [0, 2] {
            std::mem::swap(&mut from[k], &mut to[k]);
        }
    }
    let rotation = if needs_pivot(e) {
        [0.; 3]
    } else {
        tr.rotation(e.rotation)
    };
    let mut faces = json!({});
    for (i, f) in c.faces.iter().enumerate() {
        let dest = if tr.rotate && i < 4 { (i + 2) % 4 } else { i };
        // Horizontal faces keep their local up direction. On the caps the
        // frame itself turns half a revolution, including for mirrored UVs.
        let turn = if tr.rotate && i >= 4 { 2 } else { 0 };
        faces[FACE_NAMES[dest]] = match f {
            Some(f) => {
                json!({"uv":f.uv,"rotation":90_u16 * ((f.rotation+turn)%4) as u16,"texture":f.texture.unwrap_or(white)})
            }
            None => json!({"uv":[0,0,0,0],"texture":null}),
        };
    }
    Some(
        json!({"name":e.name,"type":"cube","uuid":uuid("cube",i),"from":from,"to":to,
        "origin":tr.point(e.origin),"rotation":rotation,"inflate":c.inflate*tr.scale,
        "box_uv":false,"visibility":e.visible,"faces":faces}),
    )
}

fn group(m: &Model, i: usize, tr: Transform) -> Value {
    let b = &m.bones[i];
    let children = b
        .elements
        .iter()
        .filter(|&&j| matches!(m.elements[j].shape, Shape::Cube(_)))
        .map(|&j| placement(&m.elements[j], j, tr))
        .chain(b.children.iter().map(|&j| group(m, j, tr)))
        .chain(b.locators.iter().map(|&j| json!(uuid("locator", j))))
        .collect::<Vec<_>>();
    json!({"name":b.name,"uuid":uuid("bone",i),"origin":tr.point(b.origin),"rotation":tr.rotation(b.rotation),
        "visibility":b.visible,"export":true,"children":children})
}

pub(super) fn blueprint(
    prepared: &PreparedModel,
    id: &str,
    tr: Transform,
    hitbox: &Value,
) -> Value {
    let m = &prepared.model;
    let mut elements = vec![];
    let mut loose = vec![];
    let keep_box = hitbox["source"] == "bone";
    let mut white = false;
    for (i, e) in m.elements.iter().enumerate() {
        if !keep_box && e.bone.is_some_and(|j| m.bones[j].name == "hitbox") {
            continue;
        }
        if let Some(c) = cube(e, i, tr, m.textures.len()) {
            if let Shape::Cube(shape) = &e.shape {
                white |= shape.faces.iter().flatten().any(|f| f.texture.is_none());
            }
            if e.bone.is_none() {
                loose.push(placement(e, i, tr));
            }
            elements.push(c);
        }
    }
    let mut roots = m
        .root_bones
        .iter()
        .filter(|&&i| keep_box || m.bones[i].name != "hitbox")
        .map(|&i| group(m, i, tr))
        .collect::<Vec<_>>();
    for (i, l) in m.locators.iter().enumerate() {
        let key = uuid("locator", i);
        if l.bone.is_none() {
            roots.push(json!(key));
        }
        elements.push(json!({"type":"locator","name":l.name,"uuid":key,"position":tr.point(l.position),"rotation":tr.rotation(l.rotation)}));
    }
    if !loose.is_empty() {
        roots.push(json!({"name":"ts_loose","uuid":uuid("loose",0),"origin":[0,0,0],"rotation":[0,0,0],"children":loose}));
    }
    if !keep_box {
        let px = |k: &str| hitbox[k].as_f64().unwrap() * PX as f64;
        let r = px("width") / 2.;
        let pivot = [0., px("eyeHeight"), 0.];
        elements.push(
            json!({"name":"hitbox","type":"cube","uuid":uuid("hitbox",0),
        "from":[-r,0.,-r],"to":[r,px("height"),r],"origin":pivot,"rotation":[0,0,0],"faces":{}}),
        );
        roots.push(
            json!({"name":"hitbox","uuid":uuid("hitbox",1),"origin":pivot,
        "rotation":[0,0,0],"children":[uuid("hitbox",0)]}),
        );
    }
    let mut textures = m
        .textures
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let source = &prepared.original["textures"][i];
            // R4.0.9 reads the space-delimited frame_order when writing
            // .png.mcmeta. A backwards tag alone still plays forwards.
            let order = if t.frames > 1 {
                t.frame_sequence
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                String::new()
            };
            json!({
                "name":format!("{id}_{i}.png"),"uuid":uuid("texture",i),"id":i.to_string(),
                "width":t.width,"height":t.height,"uv_width":t.uv_width,"uv_height":t.uv_height,
                "source":source["source"],"internal":true,"visible":true,
                "namespace":"","folder":"","path":"","relative_path":"","render_mode":"default",
                "frame_time":t.frame_time,"frame_interpolate":t.frame_interpolate,
                "frame_order_type":source["frame_order_type"].as_str().unwrap_or("loop"),
                "frame_order":order
            })
        })
        .collect::<Vec<_>>();
    // studio-model defines an untextured face as white, never texture 0.
    if white {
        let i = textures.len();
        // Single opaque white RGBA pixel, embedded like every source PNG.
        let png="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGP4DwQACfsD/fteaysAAAAASUVORK5CYII=";
        textures.push(
            json!({"name":format!("{id}_{i}.png"),"id":i.to_string(),"uuid":uuid("texture",i),
            "namespace":"","folder":"","path":"","relative_path":"","internal":true,"visible":true,
            "width":1,"height":1,"uv_width":m.resolution[0],"uv_height":m.resolution[1],
            "source":format!("data:image/png;base64,{png}")}),
        );
    }
    json!({"meta":{"format_version":"4.10","model_format":"free","box_uv":false},"name":id,
        "resolution":{"width":m.resolution[0],"height":m.resolution[1]},
        "elements":elements,"outliner":roots,"textures":textures})
}
