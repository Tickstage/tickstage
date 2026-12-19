#!/usr/bin/env bash
set -euo pipefail

STUDIO="$(cd "$(dirname "$0")/../../../.." && pwd)"
OUT="${1:-$STUDIO/out/render-fx-demo}"
WORK="${RENDER_FX_WORK:-$(mktemp -d -t render-fx-demo.XXXXXX)}"
MIRROR="$WORK/studio"

rsync -a --delete --exclude target --exclude out --exclude web --exclude node_modules \
  --exclude delivery "$STUDIO/" "$MIRROR/"

mkdir -p "$MIRROR/crates/render-fx-demo"
cat > "$MIRROR/crates/render-fx-demo/Cargo.toml" <<'EOF'
[package]
name = "render-fx-demo"
version = "0.1.0"
edition = "2021"
publish = false

[[bin]]
name = "render-fx-demo"
path = "../render/examples/fx_wiring/demo.rs"

[dependencies]
studio-render = { path = "../render" }
studio-spatial-fx = { path = "../spatial-fx" }
studio-item-fx = { path = "../item-fx" }
serde_json = "1"
EOF

grep -q 'crates/render-fx-demo' "$MIRROR/Cargo.toml" ||
  perl -0pi -e 's/members = \[/members = [\n    "crates\/render-fx-demo",/' "$MIRROR/Cargo.toml"

mkdir -p "$OUT"
cd "$MIRROR"
CARGO_TARGET_DIR="$WORK/target" cargo run --release --offline -p render-fx-demo -- "$STUDIO" "$OUT"
echo "临时目录：$WORK"
