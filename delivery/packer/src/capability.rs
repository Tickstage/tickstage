//! 目标能力表与校验：每个可识别的内容特性都有固定等级，发布前逐项给出决定，
//! 需要 Mod / 无法表达 / 近似 的内容必须在源文件 `degrade` 中显式确认，否则阻断构建。

use crate::jsonv::Issues;
use serde::Serialize;
use std::collections::BTreeMap;

pub const TARGET: &str = "minecraft-java-1.21.11+paper";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// 原版客户端 + 本插件可精确播放。
    Exact,
    /// 原版可播，但由打包器转换（如缓动烘焙为多段线性插值），误差见 bake 统计。
    Baked,
    /// 原版只能近似，需 `degrade: approximate` 确认。
    Approximate,
    /// 需要额外客户端 Mod / 渲染扩展，第一阶段不导出，需 `degrade: omit` 确认。
    RequiresMod,
    /// 本管线无法表达，需 `degrade: omit` 确认。
    Unsupported,
    /// 只影响预览，不属于交付内容（如预览相机、天空颜色）。
    PreviewOnly,
}

pub struct FeatureDef {
    pub id: &'static str,
    pub level: Level,
    pub summary: &'static str,
}

macro_rules! f {
    ($id:literal, $lvl:ident, $s:literal) => {
        FeatureDef { id: $id, level: Level::$lvl, summary: $s }
    };
}

pub const FEATURES: &[FeatureDef] = &[
    f!("entity.item_display", Exact, "物品展示实体 + item_model 命名空间模型"),
    f!("entity.transform", Exact, "平移/旋转/缩放关键帧，客户端线性插值（旋转为四元数最短弧）"),
    f!("entity.ease_step", Exact, "step 缓动：0 时长瞬切"),
    f!("entity.model_swap", Exact, "按 tick 切换 item_model"),
    f!("entity.billboard", Exact, "朝向模式（fixed/vertical/horizontal/center）"),
    f!("entity.brightness", Exact, "固定亮度（自发光观感）"),
    f!("anchor.caster", Exact, "跟随施法者位置"),
    f!("anchor.follow_yaw", Exact, "跟随施法者水平朝向"),
    f!("anchor.fixed", Exact, "固定世界原点"),
    f!("particle.vanilla", Exact, "原版粒子（含 dust/dust_color_transition 颜色与尺寸）"),
    f!("particle.pattern", Exact, "point/ring/burst 图样，展开为逐 tick 粒子指令"),
    f!("sound.vanilla", Exact, "原版声音事件"),
    f!("sound.custom", Exact, "资源包自定义声音事件（sounds.json + ogg）"),
    f!("entity.ease_smooth", Baked, "smooth 缓动烘焙为多段线性插值"),
    f!("entity.rotation_split", Baked, "大角度或多轴欧拉旋转拆成多段四元数插值"),
    f!("entity.interpolation_start", Baked, "生成/瞬切当 tick 不能开始插值，首段插值晚 1 tick"),
    f!("entity.generated_model", Baked, "场景彩色方块转为生成的纯色立方体模型"),
    f!("timing.subtick", Approximate, "小数 tick 关键帧取整到整 tick"),
    f!("particle.rate", Approximate, "小数发射速率换算为每 N tick 发射整数个"),
    f!("particle.lifetime", Approximate, "粒子寿命由原版粒子类型决定，不能逐粒子指定"),
    f!("particle.motion", Approximate, "自有粒子物理（重力/阻力/径向速度/上升）不能逐粒子控制"),
    f!("particle.color_end", Approximate, "颜色渐变以 dust_color_transition 近似"),
    f!("particle.attach_frame", Approximate, "挂点发射器只跟随展示体平移，不随其旋转/缩放"),
    f!("particle.emitter_motion", Approximate, "发射器 motion 关键帧按发射时刻取样为偏移"),
    f!("camera.control", RequiresMod, "镜头控制（关键帧、震屏、视角锁定）"),
    f!("entity.skeleton", RequiresMod, "骨骼层级 / 蒙皮动画"),
    f!("entity.blend", RequiresMod, "自定义混合模式（加色/减色等）"),
    f!("entity.shader", RequiresMod, "自定义着色器"),
    f!("particle.alpha_fade", RequiresMod, "粒子透明度渐变"),
    f!("particle.size_curve", Approximate, "原版 dust 尺寸固定，使用起止尺寸的均值并限制到可播放范围"),
    f!("particle.inactive", PreviewOnly, "发射速率为零，不生成粒子指令"),
    f!("particle.limits", Approximate, "将粒子半径、初始尺寸或速度限制到播放器范围"),
    f!("particle.collision", RequiresMod, "粒子碰撞反弹/摩擦参数"),
    f!("post_effects", RequiresMod, "全屏后处理（泛光、色调、扭曲）"),
    f!("world.lights", Unsupported, "动态光源（本管线不修改世界方块）"),
    f!("scene.blocks", Unsupported, "场景静态方块（交付不在世界放置方块）"),
    f!("preview.camera", PreviewOnly, "静态预览相机"),
    f!("preview.environment", PreviewOnly, "预览天空/地面颜色"),
    // 场景分层 x-layers（见 docs/export-layers.md）。`layer.<kind>` 的 kind 中 [a-z_] 以外的字符写成 `_`。
    f!("layer.item_fx", Baked, "item-fx 轨道：时间线逐 tick 采样为展示实体（生成/换模型/插值段/移除），资源包按引用闭包原样复制"),
    f!("layer.model", Baked, "model 轨道（Blockbench 骨骼动画，studio-model 采样）：动态骨骼部件 → 物品展示实体，姿态按子 tick 烘焙为插值段，材质状态逐 tick 换模型，资源包为生成的部件模型与派生贴图（见 docs/model-delivery.md）"),
    f!("layer.choreography", Baked, "角色编排按输入和指定视角求值，骨骼部件烘焙为展示实体和模型切换"),
    f!("choreography.pose", Baked, "编排骨骼和部件的变换、显隐与换装"),
    f!("choreography.subtick_part", Unsupported, "部件显隐区间没有可播放的整 tick，该状态无法生成"),
    f!("choreography.subtick_material", Unsupported, "部件换装区间没有可播放的整 tick，省略该段材质切换"),
    f!("choreography.sampling", Approximate, "连续姿态按 tick 插值，生成延迟、剪切或瞬变可能产生误差"),
    f!("choreography.part_particles", Approximate, "展示实体预算不足，小部件按中心轨迹换成原版 dust；逐件记录在 stats.particleParts"),
    f!("choreography.material", Approximate, "部件按纯色和量化 alpha 生成贴图，无法解析纹理别名或完全还原混合"),
    f!("choreography.cue", Unsupported, "未绑定的编排提示、非原版声音或无法解析的事件"),
    f!("choreography.viewer", Approximate, "仅烘焙所选视角，对所有玩家播放同一份可见性"),
    f!("choreography.input", Baked, "按给定输入解析分支和中断，生成固定时间线"),
    f!("layer.spatial_fx", Baked, "按层时间与观察者求值空间轨道，贴花与光带各自需要近似确认"),
    f!("spatial_fx.decal", Approximate, "投影到场景地形，逐 tick 用有色 dust 采样贴花网格，原版控制寿命和混合"),
    f!("spatial_fx.ribbon", Approximate, "按预览视点逐 tick 用有色 dust 采样光带，原版控制寿命和混合"),
    f!("spatial_fx.visibility", Approximate, "按指定观察者过滤，所有玩家共享可见结果"),
    f!("spatial_fx.unsampled", Unsupported, "当前时间窗或采样预算内无可见网格"),
    f!("model.sound_alias", Approximate, "动画中无资源键的声音别名统一近似为 minecraft:block.amethyst_block.chime，保留时机与挂点"),
    f!("model.sound_outside", PreviewOnly, "声音关键帧在有效播放窗口外，不产生声音指令"),
    f!("model.sound", Baked, "将声音资源键按动画时间和挂点烘焙为声音事件"),
    f!("scene.extension", Unsupported, "x-layers 以外的 x- 扩展字段：语义未知，不导出"),
    f!("scene.extensions_unchecked", Unsupported, "草稿由只看 core 场景的旧接口生成，无法确认原始 JSON 的 x-layers 等扩展是否被丢弃"),
    f!("item_fx.pose", Baked, "实体位置/朝向/传送插值、transformation 插值与层摆放合成为单一 transformation，按 tick 分段线性烘焙（误差见层统计）"),
    f!("item_fx.display_context", Baked, "插件恒用 ItemDisplayTransform.NONE：时间线的 itemDisplay 上下文 display 变换烘焙进实体 transformation"),
    f!("item_fx.brightness_change", Baked, "亮度中途变化：在该 tick 换成带新亮度的新实体（新 id），首 tick 不能插值"),
    f!("item_fx.loop", Baked, "loopTicks 循环：每轮重新生成实体（新 id）"),
    f!("item_fx.spawn_lag", Approximate, "实体出现时已在运动（含亮度变化/循环导致的重新生成）：生成当 tick 不能插值，前 2 tick 内滞后至多约半 tick 的运动量（见层 stats.maxStartLag）"),
    f!("item_fx.brightness_pair", Approximate, "brightness 的 block≠sky：插件只能设 (b, b)，取 max(block, sky)"),
    f!("item_fx.texture_animation", Approximate, "动画贴图（.mcmeta）在客户端按全局时间播放，不随层的 startTick/timeScale（预览按层内 tick）"),
    f!("item_fx.shear", Approximate, "合成后的线性部分含剪切（非均匀缩放 + 右旋），插件的 T·R·S 无法精确表达"),
    f!("item_fx.display_layers", Approximate, "composite 各层 display 变换不同，只能按第一层烘焙"),
    f!("item_fx.display_select", Approximate, "物品定义按 display_context 选分支：客户端按 none 上下文求值"),
    f!("item_fx.cull_none", Approximate, "cull=none 双面绘制：原版物品恒背面剔除"),
    f!("item_fx.daylight", PreviewOnly, "预览日照系数"),
    f!("model.pose", Baked, "骨骼层级姿态（含导演跟随、层摆放）合成为每个部件的单一 transformation，按子 tick 分段线性烘焙（误差见层 stats.maxError）"),
    f!("model.part_split", Baked, "cube 相对部件的旋转不在已验证子集（单轴 ±22.5°/±45°）内：拆成独立部件，旋转由实体变换承担（多占实体）"),
    f!("model.visibility", Baked, "骨骼/元素显隐（含导演覆盖、透明度低于下限）：整部件不可见时换成空模型，部件内部分元素不可见时换成去掉这些元素的模型"),
    f!("model.texture_sequence", Baked, "序列帧贴图：按 studio-model 的帧号在整 tick 换成对应帧切片的模型（与特效起点同步）"),
    f!("model.spawn_lag", Approximate, "部件出现时已在运动：生成当 tick 不能插值，前 2 tick 内滞后（见层 stats.maxStartLag）"),
    f!("model.opacity", Approximate, "透明度乘数烘焙进派生贴图 alpha（按 stats.quantization.opacityStep 量化），逐 tick 换模型；原版 alpha<0.1 的像素被丢弃，半透明排序由客户端决定"),
    f!("model.color", Approximate, "颜色乘数烘焙进派生贴图 RGB（按 stats.quantization.colorStep 量化），逐 tick 换模型"),
    f!("model.uv_scroll", Approximate, "UV 偏移（滚动）烘焙为平移后的派生贴图（按 stats.quantization.uvStepPixels 量化，单位为 UV 空间像素，按贴图周期取模），逐 tick 换模型"),
    f!("model.additive", Approximate, "加色混合原版不可表达：改为全亮半透明（alpha = 亮度最大分量，背景按 1−alpha 变暗）"),
    f!("model.mesh_faces", Approximate, "mesh 多边形 → 零厚度元素（任意角度/x,y,z 多轴元素旋转，依据 1.21.11 更新日志与 studio-item-fx，未经真客户端确认）+ 逐面烘焙贴图（多边形外 alpha=0，边缘按纹素锯齿）"),
    f!("model.frame_interpolation", Approximate, "序列帧的 frame_interpolate 帧间混合不导出，按当前帧整帧切换"),
    f!("model.double_sided", Approximate, "cube 面使用双面贴图：原版物品恒背面剔除，只显示正面（mesh 面另生成反向面，不在此列）"),
    f!("model.fullbright", Approximate, "全亮贴图（emissive / 加色）：整部件全亮时实体亮度设 15，部分全亮时该元素 light_emission 15 + shade=false；原版物品仍有法线明暗，与预览的不受光不同"),
    f!("model.mirror", Approximate, "部件变换行列式 < 0（镜像骨骼）：原版按里朝外绘制"),
    f!("model.shear", Approximate, "合成后的部件变换含剪切（父骨骼非均匀缩放 + 子骨骼旋转），插件的 T·R·S 无法精确表达（见 stats.maxShear）"),
    f!("model.cues", Unsupported, "未绑定的动画粒子、脚本或无法解析的声音提示不导出"),
];

/// 能力 id 的规范写法：`layer.<kind>` 中 [a-z_] 以外的字符写成 `_`（与 agent 的写法一致），其余原样。
pub fn canonical(id: &str) -> String {
    match id.strip_prefix("layer.") {
        Some(kind) => format!("layer.{}", layer_kind_key(kind)),
        None => id.to_string(),
    }
}

pub fn layer_kind_key(kind: &str) -> String {
    kind.chars().map(|c| if c.is_ascii_lowercase() || c == '_' { c } else { '_' }).collect()
}

pub fn feature(id: &str) -> Option<&'static FeatureDef> {
    FEATURES.iter().find(|f| f.id == id)
}

/// 静态表之外，`layer.<任意 kind>` 也是合法能力：未接通的轨道，等级 Unsupported。
pub fn lookup(id: &str) -> Option<(Level, String)> {
    if let Some(f) = feature(id) {
        return Some((f.level, f.summary.to_string()));
    }
    id.strip_prefix("layer.")
        .filter(|k| !k.is_empty())
        .map(|k| (Level::Unsupported, format!("未接通的分层轨道 `{k}`：本管线不导出")))
}

#[derive(Debug, Clone)]
pub struct Occurrence {
    pub feature: String,
    pub pointer: String,
    /// 该处内容没有进入交付（分层存根、未检查的扩展）：除非显式 omit，否则阻断。
    pub unexported: bool,
}

impl Occurrence {
    pub fn new(feature: impl Into<String>, pointer: impl Into<String>) -> Self {
        Occurrence { feature: feature.into(), pointer: pointer.into(), unexported: false }
    }
}

#[derive(Debug, Clone)]
pub struct Degrade {
    pub feature: String,
    pub action: String,
    pub reason: String,
    pub pointer: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FeatureReport {
    pub feature: String,
    pub level: Level,
    /// exported / baked / approximated / omitted / blocked / preview_only
    pub decision: String,
    pub summary: String,
    pub occurrences: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acknowledged: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct BakeStats {
    pub segments: usize,
    pub max_translation_error: f64,
    pub max_scale_error: f64,
    pub max_rotation_error_deg: f64,
    /// 因“生成/瞬切当 tick 不能插值”造成的首 tick 偏差（不计入上面三项）。
    pub max_start_lag_translation: f64,
    pub max_start_lag_rotation_deg: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub target: &'static str,
    /// ok：可发布；blocked：存在未确认的不可导出内容。
    pub status: &'static str,
    pub features: Vec<FeatureReport>,
    pub bake: BakeStats,
    /// 场景分层逐层结果（无分层时省略，旧输出逐字节不变）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<serde_json::Value>,
}

pub fn valid_reason(reason: &str) -> bool {
    let reason = reason.trim();
    if reason.starts_with('<') || reason.contains('<') && reason.contains('>') {
        return false;
    }
    reason.chars().any(char::is_alphanumeric)
        && !matches!(reason.to_ascii_lowercase().as_str(), "todo" | "tbd" | "reason" | "占位符")
}

pub fn evaluate(occ: &[Occurrence], degrade: &[Degrade], bake: BakeStats, iss: &mut Issues) -> Report {
    let mut grouped: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
    for o in occ {
        let g = grouped.entry(o.feature.clone()).or_default();
        g.0.push(o.pointer.clone());
        g.1 |= o.unexported;
    }
    for d in degrade {
        match lookup(&d.feature) {
            None => iss.err("unknown_reference", format!("{}/feature", d.pointer), format!("未知能力 `{}`", d.feature)),
            Some((level, _)) => {
                let want = if d.feature.starts_with("layer.") {
                    Some("omit")
                } else {
                    match level {
                        Level::Approximate => Some("approximate"),
                        Level::RequiresMod | Level::Unsupported => Some("omit"),
                        _ => None,
                    }
                };
                match want {
                    None => iss.err(
                        "invalid_value",
                        format!("{}/feature", d.pointer),
                        format!("`{}` 原版可导出，不需要也不允许降级确认", d.feature),
                    ),
                    Some(w) if w != d.action => iss.err(
                        "invalid_value",
                        format!("{}/action", d.pointer),
                        format!("`{}` 的等级要求 action = \"{w}\"", d.feature),
                    ),
                    _ => {}
                }
                if !grouped.contains_key(&d.feature) {
                    iss.warn("degrade_unused", d.pointer.clone(), format!("`{}` 在内容中未出现，确认项无效", d.feature));
                }
            }
        }
    }
    let mut features = Vec::new();
    let mut blocked = false;
    for (id, (pointers, unexported)) in grouped {
        let (level, summary) = lookup(&id).expect("feature table covers every occurrence");
        let ack = degrade.iter().find(|d| d.feature == id);
        let omitted = ack.is_some_and(|d| d.action == "omit");
        let decision = if id.starts_with("layer.") || unexported {
            // 分层与未导出的存根：只有显式 omit 才放行；已导出的分层按等级记录。
            if omitted {
                "omitted"
            } else if unexported {
                "blocked"
            } else {
                match level {
                    Level::Exact => "exported",
                    Level::Baked => "baked",
                    _ => "blocked",
                }
            }
        } else {
            match level {
                Level::Exact => "exported",
                Level::Baked => "baked",
                Level::PreviewOnly => "preview_only",
                Level::Approximate if ack.is_some_and(|d| d.action == "approximate") => "approximated",
                Level::RequiresMod | Level::Unsupported if omitted => "omitted",
                _ => "blocked",
            }
        };
        if decision == "blocked" {
            blocked = true;
            let need = if level == Level::Approximate && !unexported && !id.starts_with("layer.") { "approximate" } else { "omit" };
            iss.err(
                "capability_blocked",
                pointers[0].clone(),
                format!(
                    "`{id}`（{summary}）在 {TARGET} 上等级为 {level:?}，共 {} 处；如接受，请在 degrade 中加入 {{\"feature\":\"{id}\",\"action\":\"{need}\",\"reason\":\"…\"}}",
                    pointers.len()
                ),
            );
        }
        features.push(FeatureReport {
            feature: id.clone(),
            level,
            decision: decision.to_string(),
            summary,
            occurrences: pointers,
            acknowledged: ack.map(|d| d.reason.clone()),
        });
    }
    features.sort_by(|a, b| a.level.cmp(&b.level).then(a.feature.cmp(&b.feature)));
    Report { target: TARGET, status: if blocked { "blocked" } else { "ok" }, features, bake, layers: Vec::new() }
}
