//! 资源库：物品定义 → 模型（父链/纹理别名/display）→ 纹理，全部带缓存与诊断。

use crate::bake::{self, BakedModel, FaceTexture};
use crate::diag::{DiagCode, Diagnostic, ResourceLocation, Severity};
use crate::math::Mat4;
use crate::model::{self, DisplayContext, DisplayTransforms, RawModel, RawTexture};
use crate::pack::{AssetFallback, AssetKind, Pack, MAX_FILE_BYTES};
use crate::texture::{self, TextureAsset, TextureId};
use crate::transform::parse_transformation;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// 父模型链最大深度。
pub const MAX_PARENT_DEPTH: usize = 64;
/// 物品模型定义（composite/condition 等）的最大嵌套深度。
pub const MAX_ITEM_MODEL_DEPTH: usize = 32;
/// 单个物品展开后的最大图层数。
pub const MAX_ITEM_LAYERS: usize = 64;

/// 物品渲染时的一个图层（`composite` 会产生多个）。每层使用**自己模型**的 display 变换。
#[derive(Debug, Clone, PartialEq)]
pub struct ItemLayer {
    pub model: Arc<BakedModel>,
    /// 按 `tintindex` 下标的 RGB 着色（0..1）；越界的索引为白色。
    pub tints: Vec<[f32; 3]>,
    /// 物品定义中的 `transformation`（含父级 composite 的复合），在 display 变换之后、模型居中之前应用。
    pub transform: Mat4,
}

impl ItemLayer {
    pub fn tint(&self, index: i32) -> [f32; 3] {
        if index < 0 {
            return [1.0; 3];
        }
        self.tints.get(index as usize).copied().unwrap_or([1.0; 3])
    }
}

/// `item_model` ID 解析后的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedItem {
    pub id: String,
    pub layers: Vec<ItemLayer>,
    /// 定义缺失或无法解析（此时 layers 为一个紫黑方块）。
    pub missing: bool,
}

enum Geometry {
    Elements(Vec<model::RawElement>),
    Generated,
    Empty,
}

pub struct AssetLibrary {
    pack: Pack,
    fallback: Option<Arc<dyn AssetFallback>>,
    textures: Vec<TextureAsset>,
    texture_ids: HashMap<ResourceLocation, TextureId>,
    missing_texture: TextureId,
    raw_models: HashMap<ResourceLocation, Option<Arc<RawModel>>>,
    models: HashMap<ResourceLocation, Arc<BakedModel>>,
    items: HashMap<String, Arc<ResolvedItem>>,
    diags: Vec<Diagnostic>,
    seen: HashSet<(DiagCode, String, String)>,
}

thread_local! {
    static SCOPED_FALLBACK: RefCell<Option<Arc<dyn AssetFallback>>> = const { RefCell::new(None) };
}

impl AssetLibrary {
    /// 默认只读本地目录。若外层通过 `with_scoped_fallback` 显式指定了资源层，则在打开时绑定。
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Diagnostic> {
        Self::open_inner(root.as_ref(), SCOPED_FALLBACK.with(|f| f.borrow().clone()))
    }

    /// 只在包内文件不存在时才查询只读资源层。不会将其内容写回目录或暴露给 `pack()`。
    pub fn open_with_fallback(root: impl AsRef<Path>, fallback: Arc<dyn AssetFallback>) -> Result<Self, Diagnostic> {
        Self::open_inner(root.as_ref(), Some(fallback))
    }

    /// 供在内部调用 `open` 的同步分层加载器使用；只影响本线程、此闭包内新打开的库。
    /// 嵌套调用、提前返回或 panic 展开时均恢复旧值。可直接传参时优先使用 `open_with_fallback`。
    pub fn with_scoped_fallback<T>(fallback: Arc<dyn AssetFallback>, load: impl FnOnce() -> T) -> T {
        struct Restore(Option<Arc<dyn AssetFallback>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                SCOPED_FALLBACK.with(|f| f.replace(self.0.take()));
            }
        }
        let _restore = Restore(SCOPED_FALLBACK.with(|f| f.replace(Some(fallback))));
        load()
    }

    fn open_inner(root: &Path, fallback: Option<Arc<dyn AssetFallback>>) -> Result<Self, Diagnostic> {
        let (pack, diags) = Pack::open(root)?;
        let mut lib = Self {
            pack,
            fallback,
            textures: vec![TextureAsset::missing(ResourceLocation::new("minecraft", "missingno"))],
            texture_ids: HashMap::new(),
            missing_texture: TextureId(0),
            raw_models: HashMap::new(),
            models: HashMap::new(),
            items: HashMap::new(),
            diags: Vec::new(),
            seen: HashSet::new(),
        };
        for d in diags {
            lib.push(d);
        }
        Ok(lib)
    }

    fn read_fallback(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<Option<Vec<u8>>, Diagnostic> {
        let Some(layer) = &self.fallback else { return Ok(None) };
        let bytes = layer.read(kind, loc)?;
        if bytes.as_ref().is_some_and(|b| b.len() as u64 > MAX_FILE_BYTES) {
            return Err(Diagnostic::error(DiagCode::FileTooLarge, loc.to_string(), format!("补充资源超过上限 {MAX_FILE_BYTES}")));
        }
        Ok(bytes)
    }

    // 返回是否使用了补充层，防止给用户自己的 PNG 套上另一个来源的动画元数据。
    fn read_asset(&self, kind: AssetKind, loc: &ResourceLocation) -> Result<(Option<Vec<u8>>, bool), Diagnostic> {
        match self.pack.read(kind, loc)? {
            Some(data) => Ok((Some(data), false)),
            None => Ok((self.read_fallback(kind, loc)?, true)),
        }
    }

    pub fn pack(&self) -> &Pack {
        &self.pack
    }

    /// 所有已加载纹理；`TextureId(i)` 即下标 `i`。下标 0 恒为缺失纹理。
    pub fn textures(&self) -> &[TextureAsset] {
        &self.textures
    }

    pub fn texture(&self, id: TextureId) -> &TextureAsset {
        &self.textures[id.0 as usize]
    }

    pub fn missing_texture(&self) -> TextureId {
        self.missing_texture
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diags
    }

    pub fn has_errors(&self) -> bool {
        self.diags.iter().any(|d| d.severity == Severity::Error)
    }

    pub(crate) fn push(&mut self, d: Diagnostic) {
        if self.seen.insert((d.code, d.subject.clone(), d.message.clone())) {
            self.diags.push(d);
        }
    }

    /// 已解析过的物品（`Timeline::compile` 之后可无副作用地查询）。
    pub fn cached_item(&self, id: &str) -> Option<&Arc<ResolvedItem>> {
        self.items.get(id)
    }

    // ---------------- 物品定义 ----------------

    /// 解析 `item_model` ID（如 `crystal_ripple:ripple/f0` → `assets/crystal_ripple/items/ripple/f0.json`）。
    /// 永不失败：问题记入诊断，并以紫黑方块代替（与真客户端的缺失模型一致）。
    pub fn item(&mut self, id: &str) -> Arc<ResolvedItem> {
        if let Some(i) = self.items.get(id) {
            return i.clone();
        }
        let resolved = Arc::new(self.resolve_item(id));
        self.items.insert(id.to_string(), resolved.clone());
        resolved
    }

    fn missing_item(&mut self, id: &str) -> ResolvedItem {
        let model = self.missing_model(ResourceLocation::new("minecraft", "missing"));
        ResolvedItem { id: id.to_string(), layers: vec![ItemLayer { model, tints: Vec::new(), transform: Mat4::IDENTITY }], missing: true }
    }

    fn resolve_item(&mut self, id: &str) -> ResolvedItem {
        let loc = match ResourceLocation::parse(id) {
            Ok(l) => l,
            Err(e) => {
                self.push(Diagnostic::error(DiagCode::InvalidResourceLocation, id, e));
                return self.missing_item(id);
            }
        };
        let subject = format!("items/{loc}");
        let bytes = match self.read_asset(AssetKind::ItemDefinition, &loc).map(|(data, _)| data) {
            Ok(Some(b)) => b,
            Ok(None) => {
                self.push(Diagnostic::error(DiagCode::MissingItemDefinition, &subject, format!("找不到 assets/{}/items/{}.json", loc.namespace, loc.path)));
                return self.missing_item(id);
            }
            Err(d) => {
                self.push(d);
                return self.missing_item(id);
            }
        };
        let json: Value = match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(e) => {
                self.push(Diagnostic::error(DiagCode::InvalidJson, &subject, e.to_string()));
                return self.missing_item(id);
            }
        };
        let Some(root) = json.get("model") else {
            self.push(Diagnostic::error(DiagCode::InvalidItemDefinition, &subject, "缺少 model 字段"));
            return self.missing_item(id);
        };
        let mut layers = Vec::new();
        if let Err(e) = self.item_model(root, &subject, "model", Mat4::IDENTITY, 0, &mut layers) {
            self.push(Diagnostic::error(DiagCode::InvalidItemDefinition, &subject, e));
            return self.missing_item(id);
        }
        ResolvedItem { id: id.to_string(), layers, missing: false }
    }

    fn item_model(&mut self, v: &Value, subject: &str, path: &str, parent_tf: Mat4, depth: usize, out: &mut Vec<ItemLayer>) -> Result<(), String> {
        if depth > MAX_ITEM_MODEL_DEPTH {
            return Err(format!("{path}: 嵌套超过 {MAX_ITEM_MODEL_DEPTH} 层"));
        }
        let o = v.as_object().ok_or_else(|| format!("{path} 必须是对象"))?;
        let ty = o.get("type").and_then(Value::as_str).ok_or_else(|| format!("{path} 缺少 type"))?;
        let ty = ty.strip_prefix("minecraft:").unwrap_or(ty);
        let tf = match o.get("transformation") {
            Some(t) => parent_tf * parse_transformation(t).map_err(|e| format!("{path}.transformation: {e}"))?.matrix(),
            None => parent_tf,
        };
        let mut child = |lib: &mut Self, key: &str, val: &Value| lib.item_model(val, subject, &format!("{path}.{key}"), tf, depth + 1, out);
        match ty {
            "model" => {
                let m = o.get("model").and_then(Value::as_str).ok_or_else(|| format!("{path} 缺少 model"))?;
                let mloc = ResourceLocation::parse(m).map_err(|e| format!("{path}.model: {e}"))?;
                let tints = match o.get("tints") {
                    None => Vec::new(),
                    Some(Value::Array(list)) => list.iter().enumerate().map(|(i, t)| self.tint(t, subject, &format!("{path}.tints[{i}]"))).collect(),
                    Some(_) => return Err(format!("{path}.tints 必须是数组")),
                };
                let model = self.model(&mloc);
                if out.len() >= MAX_ITEM_LAYERS {
                    return Err(format!("图层数超过 {MAX_ITEM_LAYERS}"));
                }
                out.push(ItemLayer { model, tints, transform: tf });
            }
            "composite" => {
                let list = o.get("models").and_then(Value::as_array).ok_or_else(|| format!("{path} 缺少 models 数组"))?;
                for (i, m) in list.iter().enumerate() {
                    child(self, &format!("models[{i}]"), m)?;
                }
            }
            "empty" => {}
            "condition" => {
                let f = o.get("on_false").ok_or_else(|| format!("{path} 缺少 on_false"))?;
                self.push(Diagnostic::info(DiagCode::ItemModelBranchFallback, subject, format!("{path}: 离线预览不求值物品属性，condition 取 on_false")));
                child(self, "on_false", f)?;
            }
            "select" => match o.get("fallback") {
                Some(f) => {
                    self.push(Diagnostic::info(DiagCode::ItemModelBranchFallback, subject, format!("{path}: select 取 fallback")));
                    child(self, "fallback", f)?;
                }
                None => {
                    self.push(Diagnostic::warning(DiagCode::ItemModelBranchFallback, subject, format!("{path}: select 无 fallback，按原版显示缺失模型")));
                    let missing = self.missing_model(ResourceLocation::new("minecraft", "missing"));
                    out.push(ItemLayer { model: missing, tints: Vec::new(), transform: tf });
                }
            },
            "range_dispatch" => {
                // 展示实体中的默认物品属性值按 0 处理：取阈值 ≤ 0 的最后一项，否则 fallback。
                let entries = o.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
                let mut pick: Option<(f64, Value)> = None;
                for e in &entries {
                    let th = e.get("threshold").and_then(Value::as_f64).ok_or_else(|| format!("{path}.entries 项缺少 threshold"))?;
                    if th <= 0.0 && pick.as_ref().map_or(true, |(p, _)| th >= *p) {
                        pick = Some((th, e.get("model").cloned().ok_or_else(|| format!("{path}.entries 项缺少 model"))?));
                    }
                }
                self.push(Diagnostic::info(DiagCode::ItemModelBranchFallback, subject, format!("{path}: range_dispatch 按属性值 0 选择分支")));
                match (pick, o.get("fallback")) {
                    (Some((_, m)), _) => child(self, "entries", &m)?,
                    (None, Some(f)) => child(self, "fallback", f)?,
                    (None, None) => {
                        let missing = self.missing_model(ResourceLocation::new("minecraft", "missing"));
                        out.push(ItemLayer { model: missing, tints: Vec::new(), transform: tf });
                    }
                }
            }
            "special" | "bundle/selected_item" => {
                self.push(Diagnostic::warning(DiagCode::UnsupportedItemModelType, subject, format!("{path}: `{ty}` 依赖硬编码渲染器，离线预览不绘制")));
            }
            other => return Err(format!("{path}: 未知物品模型类型 `{other}`")),
        }
        Ok(())
    }

    fn tint(&mut self, v: &Value, subject: &str, path: &str) -> [f32; 3] {
        let rgb = |v: &Value| -> Option<[f32; 3]> {
            match v {
                Value::Number(n) => {
                    let c = n.as_i64()? as u32;
                    Some([((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0])
                }
                Value::Array(a) if a.len() == 3 => Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32, a[2].as_f64()? as f32]),
                _ => None,
            }
        };
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        let ty = ty.strip_prefix("minecraft:").unwrap_or(ty);
        let found = match ty {
            "constant" => v.get("value").and_then(rgb),
            "dye" | "firework" | "potion" | "team" | "custom_model_data" | "map_color" => {
                let d = v.get("default").and_then(rgb);
                if d.is_some() {
                    self.push(Diagnostic::info(DiagCode::UnsupportedTintSource, subject, format!("{path}: `{ty}` 依赖物品组件，取 default")));
                }
                d
            }
            _ => None,
        };
        found.unwrap_or_else(|| {
            self.push(Diagnostic::warning(DiagCode::UnsupportedTintSource, subject, format!("{path}: 着色来源 `{ty}` 不支持或缺少取值，按白色处理")));
            [1.0; 3]
        })
    }

    // ---------------- 模型 ----------------

    fn missing_model(&mut self, id: ResourceLocation) -> Arc<BakedModel> {
        Arc::new(bake::bake_missing(id, self.missing_texture))
    }

    fn load_raw(&mut self, loc: &ResourceLocation) -> Result<Option<Arc<RawModel>>, ()> {
        if let Some(r) = self.raw_models.get(loc) {
            return r.clone().map(Some).ok_or(());
        }
        let subject = format!("models/{loc}");
        let result = match self.read_asset(AssetKind::Model, loc).map(|(data, _)| data) {
            Ok(None) => return Ok(None),
            Err(d) => {
                self.push(d);
                None
            }
            Ok(Some(bytes)) => match serde_json::from_slice::<Value>(&bytes) {
                Err(e) => {
                    self.push(Diagnostic::error(DiagCode::InvalidJson, &subject, e.to_string()));
                    None
                }
                Ok(json) => match model::parse_model(&json) {
                    Err(e) => {
                        self.push(Diagnostic::error(DiagCode::InvalidModel, &subject, e));
                        None
                    }
                    Ok(m) => {
                        for w in &m.warnings {
                            self.push(Diagnostic::warning(DiagCode::InvalidModel, &subject, w.clone()));
                        }
                        Some(Arc::new(m))
                    }
                },
            },
        };
        self.raw_models.insert(loc.clone(), result.clone());
        result.map(Some).ok_or(())
    }

    /// 解析并烘焙模型（含父链合并）。失败时返回缺失模型占位并记录诊断。
    pub fn model(&mut self, loc: &ResourceLocation) -> Arc<BakedModel> {
        if let Some(m) = self.models.get(loc) {
            return m.clone();
        }
        let baked = self.build_model(loc).unwrap_or_else(|| self.missing_model(loc.clone()));
        self.models.insert(loc.clone(), baked.clone());
        baked
    }

    fn build_model(&mut self, loc: &ResourceLocation) -> Option<Arc<BakedModel>> {
        let subject = format!("models/{loc}");
        let mut chain: Vec<Arc<RawModel>> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut cur = loc.clone();
        let mut generated = false;
        loop {
            if names.len() >= MAX_PARENT_DEPTH {
                self.push(Diagnostic::error(DiagCode::ParentTooDeep, &subject, format!("父模型链超过 {MAX_PARENT_DEPTH} 层")));
                return None;
            }
            if names.contains(&cur.to_string()) {
                names.push(cur.to_string());
                self.push(Diagnostic::error(DiagCode::ParentCycle, &subject, format!("父模型循环：{}", names.join(" → "))));
                return None;
            }
            names.push(cur.to_string());
            let raw = match self.load_raw(&cur) {
                Ok(Some(r)) => r,
                Err(()) => return None,
                Ok(None) => {
                    let is_vanilla_generated = cur.namespace == "minecraft" && matches!(cur.path.as_str(), "item/generated" | "item/handheld");
                    if is_vanilla_generated && !chain.is_empty() {
                        self.push(Diagnostic::warning(DiagCode::BuiltinApproximation, &subject, format!("父模型 {cur} 属于原版资源、不在包内：按 builtin/generated 生成几何，但不带原版 display 变换")));
                        generated = true;
                        break;
                    }
                    let hint = if cur.namespace == "minecraft" && !chain.is_empty() { "（原版模型不在包内，也没有可用的本机资源或几何回退）" } else { "" };
                    self.push(Diagnostic::error(DiagCode::MissingModel, &subject, format!("找不到模型 {cur}{hint}")));
                    return None;
                }
            };
            chain.push(raw.clone());
            let Some(parent) = raw.parent.clone() else { break };
            match parent.as_str() {
                "builtin/generated" | "minecraft:builtin/generated" => {
                    generated = true;
                    break;
                }
                "builtin/entity" | "minecraft:builtin/entity" => {
                    self.push(Diagnostic::error(DiagCode::UnsupportedParent, &subject, "builtin/entity 已被物品定义的 special 类型取代，不支持"));
                    return None;
                }
                _ => {}
            }
            match ResourceLocation::parse(&parent) {
                Ok(p) => cur = p,
                Err(e) => {
                    self.push(Diagnostic::error(DiagCode::InvalidResourceLocation, &subject, format!("parent `{parent}`: {e}")));
                    return None;
                }
            }
        }

        // 合并：纹理按键由根向子覆盖；display 每个上下文取最近定义；几何取最近的 elements。
        let mut textures: HashMap<String, RawTexture> = HashMap::new();
        for m in chain.iter().rev() {
            for (k, t) in &m.textures {
                textures.insert(k.clone(), t.clone());
            }
        }
        let mut display = DisplayTransforms::default();
        for ctx in DisplayContext::WITH_TRANSFORM {
            if let Some(t) = chain.iter().find_map(|m| m.display.iter().find(|(c, _)| *c == ctx).map(|(_, t)| *t)) {
                display.set(ctx, t);
            }
        }
        let geometry = match chain.iter().find_map(|m| m.elements.clone()) {
            Some(e) => Geometry::Elements(e),
            None if generated => Geometry::Generated,
            None => Geometry::Empty,
        };

        let mut warnings = Vec::new();
        let baked = match geometry {
            Geometry::Empty => {
                self.push(Diagnostic::info(DiagCode::InvalidModel, &subject, "模型链没有 elements，也不是 builtin/generated：不绘制任何几何"));
                bake::bake_elements(loc.clone(), &[], display, &self.textures, &|_| unreachable!(), &mut warnings)
            }
            Geometry::Elements(elements) => {
                let mut refs: Vec<String> = elements.iter().flat_map(|e| e.faces.iter().map(|f| f.texture.clone())).collect();
                refs.sort();
                refs.dedup();
                let resolved: HashMap<String, FaceTexture> = refs.into_iter().map(|r| {
                    let ft = self.face_texture(&r, &textures, &subject);
                    (r, ft)
                }).collect();
                self.check_atlas(resolved.values().map(|f| f.id), &subject);
                bake::bake_elements(loc.clone(), &elements, display, &self.textures, &|r| resolved[r], &mut warnings)
            }
            Geometry::Generated => {
                let mut layers = Vec::new();
                for i in 0.. {
                    let key = format!("layer{i}");
                    if !textures.contains_key(&key) {
                        break;
                    }
                    layers.push(self.face_texture(&key, &textures, &subject));
                }
                if layers.is_empty() {
                    self.push(Diagnostic::warning(DiagCode::UnresolvedTextureVariable, &subject, "builtin/generated 模型缺少 layer0"));
                }
                self.check_atlas(layers.iter().map(|f| f.id), &subject);
                bake::bake_generated(loc.clone(), &layers, display, &self.textures)
            }
        };
        match warnings.len() {
            0 => {}
            1 => self.push(Diagnostic::warning(DiagCode::UvOutOfRange, &subject, warnings.remove(0))),
            n => self.push(Diagnostic::warning(DiagCode::UvOutOfRange, &subject, format!("{n} 处元素问题，首个：{}", warnings[0]))),
        }
        Some(Arc::new(baked))
    }

    fn check_atlas(&mut self, ids: impl Iterator<Item = TextureId>, subject: &str) {
        let mut atlases: Vec<_> = ids.filter_map(|i| self.textures[i.0 as usize].atlas).collect();
        atlases.sort_by_key(|a| *a as u8);
        atlases.dedup();
        if atlases.len() > 1 {
            self.push(Diagnostic::warning(DiagCode::MixedAtlas, subject, "1.21.11 要求一个物品模型的所有纹理来自同一图集（items 或 blocks），真客户端会显示错误"));
        }
    }

    /// 解析面上的纹理引用（`#var` 或 `var`），沿别名链查找，检测循环。
    fn face_texture(&mut self, reference: &str, textures: &HashMap<String, RawTexture>, subject: &str) -> FaceTexture {
        let mut name = reference.strip_prefix('#').unwrap_or(reference).to_string();
        let mut visited = vec![name.clone()];
        loop {
            match textures.get(&name) {
                None => {
                    self.push(Diagnostic::error(DiagCode::UnresolvedTextureVariable, subject, format!("纹理变量 `#{name}` 未定义（引用自 `{reference}`）")));
                    return FaceTexture { id: self.missing_texture, force_translucent: false };
                }
                Some(RawTexture::Alias(next)) => {
                    if visited.contains(next) {
                        visited.push(next.clone());
                        self.push(Diagnostic::error(DiagCode::TextureAliasCycle, subject, format!("纹理别名循环：#{}", visited.join(" → #"))));
                        return FaceTexture { id: self.missing_texture, force_translucent: false };
                    }
                    visited.push(next.clone());
                    name = next.clone();
                }
                Some(RawTexture::Sprite { id, force_translucent }) => {
                    let ft = *force_translucent;
                    let tex = match ResourceLocation::parse(id) {
                        Ok(loc) => self.load_texture(&loc),
                        Err(e) => {
                            self.push(Diagnostic::error(DiagCode::InvalidResourceLocation, subject, format!("纹理 `{id}`: {e}")));
                            self.missing_texture
                        }
                    };
                    return FaceTexture { id: tex, force_translucent: ft };
                }
            }
        }
    }

    // ---------------- 纹理 ----------------

    /// 按图集规则加载纹理（含 `.png.mcmeta` 动画）。失败返回缺失纹理并记录诊断。
    pub fn load_texture(&mut self, sprite: &ResourceLocation) -> TextureId {
        if let Some(id) = self.texture_ids.get(sprite) {
            return *id;
        }
        let asset = self.read_texture(sprite).unwrap_or_else(|| TextureAsset::missing(sprite.clone()));
        let id = TextureId(self.textures.len() as u32);
        self.textures.push(asset);
        self.texture_ids.insert(sprite.clone(), id);
        id
    }

    fn read_texture(&mut self, sprite: &ResourceLocation) -> Option<TextureAsset> {
        let subject = format!("textures/{sprite}");
        let (atlas, file) = match self.pack.atlas.locate(sprite) {
            Some((a, f)) => (Some(a), f),
            None if self.pack.atlas.has_unparsed_sources => {
                self.push(Diagnostic::warning(DiagCode::TextureNotInAtlas, &subject, "未能确认纹理所在图集（存在未实现的图集来源），按直接路径加载"));
                (None, sprite.clone())
            }
            None => {
                self.push(Diagnostic::error(DiagCode::TextureNotInAtlas, &subject, "纹理不在任何图集内（默认只收录 textures/item/ 与 textures/block/，可在 atlases/items.json 追加来源），真客户端显示为缺失纹理"));
                return None;
            }
        };
        let (bytes, supplemented) = match self.read_asset(AssetKind::Texture, &file) {
            Ok((Some(b), extra)) => (b, extra),
            Ok((None, _)) => {
                self.push(Diagnostic::error(DiagCode::MissingTexture, &subject, format!("找不到 assets/{}/textures/{}.png", file.namespace, file.path)));
                return None;
            }
            Err(d) => {
                self.push(d);
                return None;
            }
        };
        let (w, h, rgba) = match texture::decode_png(&bytes) {
            Ok(x) => x,
            Err(e) => {
                self.push(Diagnostic::error(DiagCode::InvalidTexture, &subject, e));
                return None;
            }
        };
        let meta = match self.pack.read(AssetKind::TextureMeta, &file).and_then(|data| {
            if data.is_none() && supplemented { self.read_fallback(AssetKind::TextureMeta, &file) } else { Ok(data) }
        }) {
            Ok(None) => None,
            Ok(Some(b)) => match serde_json::from_slice::<Value>(&b) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.push(Diagnostic::error(DiagCode::InvalidMcmeta, &subject, e.to_string()));
                    return None;
                }
            },
            Err(d) => {
                self.push(d);
                return None;
            }
        };
        match texture::split_animation(w, h, &rgba, meta.as_ref()) {
            Ok((fw, fh, frames, animation)) => {
                let alpha = texture::classify_alpha(&frames);
                Some(TextureAsset { id: sprite.clone(), width: fw, height: fh, frames, animation, alpha, atlas, missing: false })
            }
            Err(e) => {
                self.push(Diagnostic::error(DiagCode::InvalidMcmeta, &subject, e));
                None
            }
        }
    }
}
