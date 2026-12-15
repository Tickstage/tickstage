//! studio-actor-pack：把带骨骼的 `.bbmodel` 角色离线编译为
//! Minecraft Java 1.21.11 原版物品模型资源包 + 中立骨骼/动作数据，供 Paper 端用 ItemDisplay 回放。
//! 规范见 `studio/docs/actor-pack.md`。

pub mod bundle;
pub mod compile;
pub mod handoff;
pub mod manifest;
pub mod pack;
pub mod samples;
pub mod vanilla;
