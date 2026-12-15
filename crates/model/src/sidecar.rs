//! 材质轨道 sidecar：在 `.bbmodel` 之外单独存放颜色 / 透明度 / UV 偏移关键帧，按「动画名 + 骨骼名」覆盖。
//!
//! Blockbench 不认识自定义通道，打开再保存可能把它们丢掉；放进 sidecar 就不受重存影响。
//! 加载是显式的：调用方自行决定读哪份 sidecar，本 crate 不按文件名自动查找。
//!
//! ```json
//! {
//!   "format": "studio-model/material-tracks",
//!   "version": 1,
//!   "animations": {
//!     "<动画名>": {
//!       "<骨骼名>": [
//!         { "channel": "opacity", "time": 0, "interpolation": "linear", "data_points": [{ "x": 1 }] }
//!       ]
//!     }
//!   }
//! }
//! ```
//!
//! 关键帧与 bbmodel 关键帧同格式（插值、两个 data_points、受限 Molang 都可用）；通道名用
//! `color` / `opacity` / `uv_offset`，也接受 `ember_*` 别名。覆盖粒度是（动画, 骨骼, 通道）：
//! sidecar 中出现的通道整条替换 bbmodel 中的同名通道，未出现的通道保持原样。

use serde_json::Value;

use crate::anim::{self, Track};
use crate::diag::{Diagnostics, LoadError};
use crate::model::{self, Model};

pub const MATERIAL_TRACKS_FORMAT: &str = "studio-model/material-tracks";
pub const MATERIAL_TRACKS_VERSION: u64 = 1;

impl Model {
    /// 套用材质轨道 sidecar，返回被替换或新增的通道数。
    /// 仅当格式标识不符或顶层结构无效时返回错误；其余问题追加到 [`Model::diagnostics`]，路径以 `sidecar.` 开头。
    pub fn apply_material_tracks_str(&mut self, src: &str) -> Result<usize, LoadError> {
        let v: Value = serde_json::from_str(src).map_err(|e| LoadError { message: format!("sidecar JSON 无效：{e}") })?;
        self.apply_material_tracks_value(&v)
    }

    pub fn apply_material_tracks_file(&mut self, path: impl AsRef<std::path::Path>) -> Result<usize, LoadError> {
        let p = path.as_ref();
        let s = std::fs::read_to_string(p).map_err(|e| LoadError { message: format!("{}: {e}", p.display()) })?;
        self.apply_material_tracks_str(&s)
    }

    pub fn apply_material_tracks_value(&mut self, v: &Value) -> Result<usize, LoadError> {
        let obj = v.as_object().ok_or_else(|| LoadError { message: "sidecar 顶层不是对象".into() })?;
        match obj.get("format").and_then(Value::as_str) {
            Some(MATERIAL_TRACKS_FORMAT) => {}
            other => return Err(LoadError { message: format!("sidecar format 应为 `{MATERIAL_TRACKS_FORMAT}`，实际 {other:?}") }),
        }
        let anims = obj.get("animations").and_then(Value::as_object).ok_or_else(|| LoadError { message: "sidecar 缺少 animations 对象".into() })?;

        let mut d = Diagnostics::default();
        let version = obj.get("version").and_then(Value::as_u64).unwrap_or(0);
        if version != MATERIAL_TRACKS_VERSION {
            d.warn("newer_format", "sidecar.version", format!("sidecar 版本 {version}，按 {MATERIAL_TRACKS_VERSION} 尽力读取"));
        }
        let mut replaced = 0;
        for (anim_name, bones_v) in anims {
            let apath = format!("sidecar.animations.{anim_name}");
            let Some(ai) = self.animation_index(anim_name) else {
                d.warn("sidecar_target_missing", &apath, format!("模型中没有动画 `{anim_name}`，已忽略"));
                continue;
            };
            let Some(bones_o) = bones_v.as_object() else {
                d.warn("bad_animation", &apath, "应为 { 骨骼名: [关键帧] } 对象，已忽略");
                continue;
            };
            for (bone_name, kfs_v) in bones_o {
                let bpath = format!("{apath}.{bone_name}");
                let Some(bone) = self.bone_index(bone_name) else {
                    d.warn("sidecar_target_missing", &bpath, format!("模型中没有骨骼 `{bone_name}`，已忽略"));
                    continue;
                };
                let Some(kfs) = kfs_v.as_array() else {
                    d.warn("bad_keyframe", &bpath, "应为关键帧数组，已忽略");
                    continue;
                };
                let sequence = model::sequence_texture_of(&self.bones[bone], &self.elements, &self.textures);
                let mut incoming = Track { bone, channels: Vec::new() };
                anim::ingest_keyframes(&mut incoming, kfs, &bpath, true, sequence.as_deref(), &mut d);
                incoming.finish();
                let tracks = &mut self.animations[ai].tracks;
                let ti = match tracks.iter().position(|t| t.bone == bone) {
                    Some(i) => i,
                    None => {
                        tracks.push(Track { bone, channels: Vec::new() });
                        tracks.len() - 1
                    }
                };
                let target = &mut tracks[ti];
                for ch in incoming.channels {
                    target.channels.retain(|c| c.kind != ch.kind);
                    target.channels.push(ch);
                    replaced += 1;
                }
                target.finish();
                if target.channels.is_empty() {
                    tracks.remove(ti);
                }
            }
        }
        self.diagnostics.extend(d.items);
        Ok(replaced)
    }
}
