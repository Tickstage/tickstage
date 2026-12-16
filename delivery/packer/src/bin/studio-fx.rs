//! studio-fx 命令行。退出码：0 成功；1 内容非法或能力阻断；2 用法错误；3 IO 错误。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use studio_delivery::bundle::{self, BuildOptions};
use studio_delivery::capability::FEATURES;
use studio_delivery::jsonv::Issues;
use studio_delivery::pack::Vanilla;
use studio_delivery::playback;
use studio_delivery::scene_import::{self, Accept, ImportError, ImportOptions};

const USAGE: &str = "用法:
  studio-fx check <fx.json>...                         校验源文件并输出能力报告（不写文件）
  studio-fx build <fx.json>... --out <dir> [--description <text>] [VANILLA]
                                                       构建资源包 ZIP + 播放文件 + 导出预览 + 清单
  studio-fx verify <dir> [VANILLA]                     独立校验构建目录（哈希/ZIP/播放文件/引用闭合/版本）
  studio-fx validate-playback <file.fxp.json>          校验单个播放文件
  studio-fx from-scene <scene.json> --out <dir> --namespace <ns> [--accept <feature>:<action>:<reason>,...]
                     [--layer-base <dir>]              从场景原始 JSON 生成交付源草稿（逐条认领 x-layers 与 x- 扩展）
                                                       分层资源路径默认相对场景文件目录；--layer-base 覆盖
                                                       layer.<kind>:omit 显式省略整类分层（如 layer.spatial_fx:omit）
  studio-fx capabilities                               打印能力表（JSON）
VANILLA（可选，离线只读）:
  --client-jar <minecraft-1.21.11-client.jar>          用原版客户端核对 parent/贴图与资源包版本
  --vanilla-sounds <sounds.json>                       用原版 sounds.json 核对声音事件键";

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap());
}

fn issues_json(iss: &Issues) -> (Value, Value) {
    (serde_json::to_value(&iss.errors).unwrap(), serde_json::to_value(&iss.warnings).unwrap())
}

struct Args {
    positional: Vec<String>,
    out: Option<PathBuf>,
    description: Option<String>,
    client_jar: Option<PathBuf>,
    vanilla_sounds: Option<PathBuf>,
    namespace: Option<String>,
    accept: Vec<Accept>,
    layer_base: Option<PathBuf>,
}

fn parse_args(raw: &[String]) -> Result<Args, String> {
    let mut a = Args { positional: vec![], out: None, description: None, client_jar: None, vanilla_sounds: None, namespace: None, accept: vec![], layer_base: None };
    let mut it = raw.iter();
    while let Some(x) = it.next() {
        let mut val = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} 需要参数"));
        match x.as_str() {
            "--out" => a.out = Some(PathBuf::from(val("--out")?)),
            "--description" => a.description = Some(val("--description")?),
            "--client-jar" => a.client_jar = Some(PathBuf::from(val("--client-jar")?)),
            "--vanilla-sounds" => a.vanilla_sounds = Some(PathBuf::from(val("--vanilla-sounds")?)),
            "--namespace" => a.namespace = Some(val("--namespace")?),
            "--accept" => {
                for item in Accept::parse_list(&val("--accept")?)? {
                    a.accept.push(item);
                }
            }
            "--layer-base" => a.layer_base = Some(PathBuf::from(val("--layer-base")?)),
            s if s.starts_with("--") => return Err(format!("未知选项 {s}")),
            s => a.positional.push(s.to_string()),
        }
    }
    Ok(a)
}

fn load_vanilla(a: &Args) -> Result<Option<Vanilla>, String> {
    let mut v = match &a.client_jar {
        Some(p) => Some(Vanilla::from_client_jar(p)?),
        None => None,
    };
    if let Some(s) = &a.vanilla_sounds {
        v.get_or_insert_with(Vanilla::default).load_sounds(s)?;
    }
    Ok(v)
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = raw.first().cloned() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let args = match parse_args(&raw[1..]) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match cmd.as_str() {
        "capabilities" => {
            let list: Vec<Value> = FEATURES.iter().map(|f| json!({ "feature": f.id, "level": f.level, "summary": f.summary })).collect();
            print(&json!({ "target": studio_delivery::capability::TARGET, "features": list, "layers": layers_capabilities(), "errorCodes": error_codes() }));
            ExitCode::SUCCESS
        }
        "check" => {
            if args.positional.is_empty() {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            let mut ok = true;
            let mut results = Vec::new();
            for p in &args.positional {
                match bundle::check(Path::new(p)) {
                    Ok((c, w)) => {
                        let (_, warnings) = issues_json(&w);
                        results.push(json!({ "input": p, "ok": true, "errors": [], "warnings": warnings, "report": c.report }));
                    }
                    Err((e, r)) => {
                        ok = false;
                        let (errors, warnings) = issues_json(&e);
                        results.push(json!({ "input": p, "ok": false, "errors": errors, "warnings": warnings, "report": r }));
                    }
                }
            }
            print(&json!({ "ok": ok, "results": results }));
            if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "build" => {
            let Some(out) = args.out.clone() else {
                eprintln!("build 需要 --out <dir>\n\n{USAGE}");
                return ExitCode::from(2);
            };
            if args.positional.is_empty() {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            let vanilla = match load_vanilla(&args) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(3);
                }
            };
            let inputs: Vec<PathBuf> = args.positional.iter().map(PathBuf::from).collect();
            match bundle::build(&inputs, &BuildOptions { out: out.clone(), description: args.description.clone(), vanilla }) {
                Ok((manifest, w)) => {
                    let (_, warnings) = issues_json(&w);
                    print(&json!({ "ok": true, "out": out, "warnings": warnings, "resourcePack": manifest["resourcePack"], "vanillaCheck": manifest["vanillaCheck"] }));
                    ExitCode::SUCCESS
                }
                Err((e, reports)) => {
                    let io = e.errors.iter().any(|i| i.code == "io");
                    let (errors, warnings) = issues_json(&e);
                    print(&json!({ "ok": false, "errors": errors, "warnings": warnings, "reports": reports }));
                    ExitCode::from(if io { 3 } else { 1 })
                }
            }
        }
        "verify" => {
            let [dir] = args.positional.as_slice() else {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            };
            let vanilla = match load_vanilla(&args) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(3);
                }
            };
            let (iss, summary) = bundle::verify(Path::new(dir), vanilla.as_ref());
            let (errors, warnings) = issues_json(&iss);
            print(&json!({ "ok": iss.ok(), "errors": errors, "warnings": warnings, "summary": summary }));
            if iss.ok() { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "validate-playback" => {
            let [file] = args.positional.as_slice() else {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            };
            let data = match std::fs::read(file) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("{file}: {e}");
                    return ExitCode::from(3);
                }
            };
            let mut iss = Issues::default();
            match serde_json::from_slice::<Value>(&data) {
                Ok(v) => {
                    playback::validate_playback(&v, &mut iss);
                }
                Err(e) => iss.err("invalid_json", "", e.to_string()),
            }
            let (errors, warnings) = issues_json(&iss);
            print(&json!({ "ok": iss.ok(), "errors": errors, "warnings": warnings }));
            if iss.ok() { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "from-scene" => {
            let ([scene], Some(out), Some(ns)) = (args.positional.as_slice(), args.out.clone(), args.namespace.clone()) else {
                eprintln!("from-scene 需要 <scene.json> --out <dir> --namespace <ns>\n\n{USAGE}");
                return ExitCode::from(2);
            };
            let opts = ImportOptions { namespace: &ns, accept: &args.accept, layer_base: args.layer_base.as_deref() };
            let res = match scene_import::import_scene_file(Path::new(scene), &out, &opts) {
                Ok(r) => r,
                Err(ImportError::Scene(e)) => {
                    print(&json!({ "ok": false, "stage": "scene", "errors": e.errors, "warnings": e.warnings }));
                    return ExitCode::from(1);
                }
                Err(ImportError::Invalid(iss)) => {
                    // 分层配置/资源错误、空场景：不写任何草稿
                    let (errors, warnings) = issues_json(&iss);
                    print(&json!({ "ok": false, "stage": "layers", "written": [], "errors": errors, "warnings": warnings }));
                    return ExitCode::from(1);
                }
                Err(ImportError::Io(e)) => {
                    eprintln!("{e}");
                    return ExitCode::from(3);
                }
            };
            // 生成后立即做能力检查，让未确认的不可导出内容一目了然
            let (ok, errors, mut warnings, report) = match bundle::check(&res.fx_path) {
                Ok((c, w)) => (true, json!([]), issues_json(&w).1, json!(c.report)),
                Err((e, r)) => {
                    let (er, wa) = issues_json(&e);
                    (false, er, wa, json!(r))
                }
            };
            if let Value::Array(w) = &mut warnings {
                w.splice(0..0, issues_json(&res.warnings).1.as_array().cloned().unwrap_or_default());
            }
            // 逐层：导入记录（场景指针、输入哈希、复制的资源）+ 能力评估后的决定与统计
            let decided = report["layers"].as_array().cloned().unwrap_or_default();
            let layers: Vec<Value> = res
                .layers
                .iter()
                .map(|l| {
                    let mut v = l.clone();
                    if let Some(d) = decided.iter().find(|d| d["id"] == l["id"]) {
                        for k in ["decision", "features", "stats"] {
                            if !d[k].is_null() {
                                v[k] = d[k].clone();
                            }
                        }
                    } else {
                        v["decision"] = json!("blocked");
                    }
                    v
                })
                .collect();
            print(&json!({ "ok": ok, "fx": res.fx_path, "written": res.written, "errors": errors, "warnings": warnings, "layers": layers, "sceneExtensions": res.extensions, "report": report }));
            if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("未知命令 {other}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// 对 agent 公开的分层能力：哪些轨道能进交付包、字段、调用格式、路径语义。
fn layers_capabilities() -> Value {
    json!({
        "field": "x-layers",
        "doc": "docs/export-layers.md",
        "kinds": [
            {
                "kind": "item-fx", "feature": "layer.item_fx", "level": "baked", "exported": true,
                "fields": ["pack", "timeline", "startTick", "endTick", "timeScale", "loopTicks", "offset", "yawDeg", "scale", "daylight", "cull", "enabled", "id", "note", "acknowledge"],
                "becomes": "每个时间线实体 → 物品展示实体（ItemDisplayTransform.NONE；display 上下文、位置/朝向、层摆放烘焙进 transformation）；item_model 逐 tick 切换；资源包按引用闭包原样复制（tints、composite、包内父模型、动画贴图 mcmeta 均保留）",
                "approximations": ["item_fx.spawn_lag", "item_fx.brightness_pair", "item_fx.texture_animation", "item_fx.shear", "item_fx.display_layers", "item_fx.display_select", "item_fx.cull_none", "timing.subtick"],
                "errorStats": "report.layers[].stats.maxError（子 tick 回放 vs item-fx 采样：平移/旋转度/缩放/单位立方体角点，方块）"
            },
            {
                "kind": "model", "feature": "layer.model", "level": "baked", "exported": true,
                "fields": ["model", "play", "director", "startTick", "endTick", "timeScale", "loopTicks", "offset", "yawDeg", "scale", "enabled", "id", "note", "acknowledge"],
                "drivers": ["play: [{animation, startTick, mode, speed, weight, stopTick}]", "director: {kind: \"prism-ward\", events}"],
                "becomes": "相对父骨骼有运动/显隐/材质变化的骨骼（连同静止子骨骼）→ 一个部件实体（ItemDisplayTransform.NONE，骨骼层级、导演跟随与层摆放合成为单一 transformation，子 tick 烘焙为插值段）；cube 元素旋转不在已验证子集时拆成独立部件；mesh 面 → 零厚度元素 + 逐面烘焙贴图；透明度/颜色/UV 滚动/序列帧按量化状态生成派生贴图与模型，整 tick 换模型，整部件不可见时换空模型（见 docs/model-delivery.md）",
                "approximations": ["model.sound_alias", "model.spawn_lag", "model.opacity", "model.color", "model.uv_scroll", "model.additive", "model.fullbright", "model.mesh_faces", "model.frame_interpolation", "model.double_sided", "model.mirror", "model.shear", "timing.subtick"],
                "omitOnly": ["model.cues"],
                "budgets": "部件实体与源内其他实体共用插件上限 64；生成的物品模型与其他内容共用播放文件 models 上限 1024，量化粒度自适应变粗（stats.quantization），最粗仍超出则 limit_exceeded",
                "errorStats": "report.layers[].stats.maxError（子 tick 回放 vs studio-model 采样：平移/旋转度/缩放/单位立方体角点，方块）、maxCornerError（部件包围盒角点，方块）、maxStartLag、maxSubtickTiming、maxShear"
            },
            { "kind": "choreography", "feature": "layer.choreography", "level": "baked", "exported": true, "fields": ["timeline", "inputs", "viewer", "startTick", "endTick", "timeScale", "loopTicks", "offset", "yawDeg", "scale", "enabled", "id", "note", "acknowledge"], "becomes": "按指定视角和输入烘焙展示实体、换装和原版声音", "approximations": ["choreography.sampling", "choreography.part_particles", "choreography.material", "choreography.viewer", "timing.subtick"], "omitOnly": ["choreography.cue", "choreography.subtick_part", "choreography.subtick_material", "camera.control"] },
            { "kind": "spatial-fx", "feature": "layer.spatial_fx", "level": "baked", "exported": true, "fields": ["scene", "observer", "startTick", "endTick", "timeScale", "loopTicks", "offset", "enabled", "id", "note", "acknowledge"], "becomes": "以原版 dust 近似贴花和光带", "approximations": ["spatial_fx.decal", "spatial_fx.ribbon", "spatial_fx.visibility"], "omitOnly": ["camera.control", "post_effects", "spatial_fx.unsampled"] },
            { "kind": "<其他>", "feature": "layer.<kind 中 [a-z_] 以外写成 _>", "level": "unsupported", "exported": false, "accept": "layer.<kind>:omit:<原因>" }
        ],
        "call": "studio-fx from-scene <scene.json> --out <dir> --namespace <ns> [--layer-base <dir>] [--accept <feature>:<action>:<reason>,...]",
        "accept": "feature:action:reason，可重复 --accept 或逗号分隔（逗号后不是 feature:action 时属于原因）；layer.* 只接受 omit（整类省略，草稿写为 status=unexported 的存根并保留原因与原文）；layer.item-fx 与 layer.item_fx 等价",
        "paths": "x-layers 里的资源路径相对场景文件所在目录解析（与 ./studio 相同，可含 ..，不能是绝对路径）；场景被复制到别处再导出时用 --layer-base <原场景目录>。from-scene 把资源复制进 <out>/layers/<内容哈希前12位>-<名字>，草稿里改写为相对 fx.json 的路径（不含 ..）",
        "blocking": "未知或不导出的非空层默认阻断（capability_blocked）；草稿保留存根，不能直接通过 check/build。enabled=false 或 startTick 不早于场景时长的层为 empty：不阻断，记 layer_empty 警告",
        "outputs": "from-scene / check / build 的 report.layers[]：id、kind、pointer、scenePointer、inputSha256、decision（exported|approximated|omitted|blocked|empty）、features、stats"
    })
}

fn error_codes() -> Value {
    let mut m = serde_json::Map::new();
    let mut add = |codes: &[&str], stage: &str, severity: &str, meaning: &str| {
        for c in codes {
            m.insert((*c).into(), json!({ "stage": stage, "severity": severity, "meaning": meaning }));
        }
    };
    add(&["scene_empty"], "from-scene", "error", "场景没有展示体、发射器或分层（不写草稿）");
    add(
        &["layer_bad_type", "layer_bad_value", "layer_bad_id", "layer_missing_field", "layer_unknown_field", "layer_duplicate_id"],
        "from-scene",
        "error",
        "x-layers 配置错误，指针为场景 JSON Pointer（不写草稿）",
    );
    add(
        &["layer_path", "layer_resource_missing", "layer_resource_unreadable", "layer_resource_invalid"],
        "from-scene",
        "error",
        "分层资源引用问题（不写草稿）",
    );
    add(&["nothing_to_export"], "check", "error", "草稿里没有任何会被导出的内容（分层全部省略/为空且无展示体、粒子、声音）");
    add(&["capability_blocked"], "check", "error", "存在未确认的近似/不可导出内容（含未知或不可导出的分层、x- 扩展）；消息附可粘贴的 degrade 条目");
    add(&["item_fx.<code>"], "check", "error|warning", "studio-item-fx 资源诊断：error 级阻断（客户端同样缺失），warning 级为警告");
    add(&["resource_conflict"], "build", "error", "不同分层资源包在同一路径放了不同内容");
    add(&["limit_exceeded"], "check", "error", "导出后实体实例超过插件上限 64，或 model 分层在最粗量化下物品模型仍超出播放文件 models 上限 1024 的剩余预算");
    add(&["model.<code>"], "from-scene|check", "error|warning", "studio-model 模型诊断：error 级阻断（交付同样缺失），warning 级为警告");
    add(&["out_of_range"], "check", "error", "导出后实体平移或缩放超出 ±64");
    add(&["layer_empty"], "from-scene", "warning", "空层（enabled=false 或开始时刻不早于场景结束）未导出");
    add(&["layer_outside_scene"], "check", "warning", "导出层的 startTick 不早于场景时长，本层不会出现");
    add(&["scene.<code>"], "from-scene", "warning", "core 场景解析警告（如未知字段被忽略），指针为场景 JSON Pointer");
    Value::Object(m)
}
