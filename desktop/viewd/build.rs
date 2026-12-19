use std::{env, fs, path::PathBuf};

fn main() {
    let src = "../../delivery/packer/src/bin/studio-fx-preview.rs";
    println!("cargo:rerun-if-changed={src}");
    let source = fs::read_to_string(src).expect("studio-fx-preview source");
    let (renderer, _) = source
        .split_once("\nstruct EffectResult {")
        .expect("studio-fx-preview render/CLI boundary changed");
    let body = renderer
        .lines()
        .skip_while(|s| s.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("target_renderer.rs"), body).unwrap();
}
