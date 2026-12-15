//! 干净检出不带 delivery/dist，测试用项目原创样例离线构建真实的合并输入。
use std::path::PathBuf;
use std::sync::OnceLock;

#[allow(dead_code)] // paper_oracle tests only use prism_spec
pub fn fx(relative: &str) -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let input = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../delivery/examples/rune_crystal/rune_crystal.fx.json");
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rune-crystal-{}", std::process::id()));
        let options = studio_delivery::bundle::BuildOptions { out: out.clone(), description: None, vanilla: None };
        studio_delivery::bundle::build(&[input], &options).unwrap_or_else(|(_, reports)| panic!("rune_crystal 构建失败：{reports:?}"));
        out
    })
    .join(relative)
}

/// Stage the existing bundle API's input from the same authored model registry
/// that the encounter uses. Never write a second manifest beside the sources.
pub fn prism_spec() -> PathBuf {
    static INPUT: OnceLock<PathBuf> = OnceLock::new();
    INPUT.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/projects/prism-choir");
        let project = tickstage_project::load_project(&root).unwrap();
        let spec = tickstage_project::actor_pack_spec(&project.ir);
        assert_eq!(spec.actors.len(), 7);
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("prism-spec-{}.json", std::process::id()));
        std::fs::write(&file, serde_json::to_vec_pretty(&spec).unwrap()).unwrap();
        file
    }).clone()
}
