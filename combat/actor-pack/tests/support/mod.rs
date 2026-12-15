//! 干净检出不带 delivery/dist，测试用项目原创样例离线构建真实的合并输入。
use std::path::PathBuf;
use std::sync::OnceLock;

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
