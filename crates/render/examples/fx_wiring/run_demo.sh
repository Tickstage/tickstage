#!/usr/bin/env bash
# 在临时目录镜像 studio，追加一个只含演示 bin 的 crate，构建并在真实 GPU 上运行 render-fx 演示。
# 不修改仓库内任何 Cargo.toml / Cargo.lock，构建产物也只落在临时目录。
#
# 用法：run_demo.sh [输出目录]        默认输出到 studio/out/render-fx-demo
# 环境变量：RENDER_FX_WORK=<目录> 复用同一临时目录以加快重复构建。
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

# 只改镜像里的根清单：把演示 crate 加入 members。
grep -q 'crates/render-fx-demo' "$MIRROR/Cargo.toml" ||
  perl -0pi -e 's/members = \[/members = [\n    "crates\/render-fx-demo",/' "$MIRROR/Cargo.toml"

mkdir -p "$OUT"
cd "$MIRROR"
CARGO_TARGET_DIR="$WORK/target" cargo run --release --offline -p render-fx-demo -- "$STUDIO" "$OUT"
echo "临时目录：$WORK"
