//! Only the active editor view can borrow local materials. The author pack,
//! source bytes, dependency hashes, thumbnails and delivery inputs stay intact.
use serde_json::Value;
use std::path::Path;
use studio_cli::{
    input::{Env, Prepared},
    layers::{self, Loaded},
};
use studio_delivery::fidelity;
use studio_item_fx::AssetLibrary;

pub fn enhance(p: &Prepared, env: &Env, loaded: &mut Loaded, req: &Value) -> Option<()> {
    let zip = Path::new(req["assetsZip"].as_str()?);
    if !loaded.notices.iter().any(|n| {
        matches!(
            n.code.as_str(),
            "item_fx.missing_texture" | "item_fx.missing_model" | "item_fx.missing_item_definition"
        )
    }) {
        return None;
    }
    let overlay = fidelity::Overlay::new(&fidelity::OverlayOptions {
        client_jar: Some(zip),
        geometry_fallback: true,
    })
    .ok()?;
    let second =
        AssetLibrary::with_scoped_fallback(overlay.clone(), || layers::load(p, env)).ok()?;
    let used = overlay
        .records()
        .iter()
        .any(|r| r["source"] == fidelity::SOURCE_CLIENT_JAR);
    *loaded = second;
    used.then_some(())
}
