#!/usr/bin/env bash
# Tickstage 桌面客户端：增量构建渲染侧车（Rust/wgpu）与 MyGo 窗口程序，然后启动。
#   desktop/run.sh <stage 工作区> [--fx ID | --model ID --clip NAME | --encounter ID --shot NAME] [--revision HASH]
#   desktop/run.sh [作品路径]   作品可以是场景 .json、数据项目目录、.ts 效果脚本或交付包目录 [--effect 名] [--tick N]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$HERE")"
# 与 stage 共用本机已构建的物化器、导演和模拟器。
if [[ -z "${STUDIO_LOCAL_BUILD:-}" && -f "$ROOT/out/local/env.sh" ]]; then
  source "$ROOT/out/local/env.sh"
fi
TARGET="${CARGO_TARGET_DIR:-$ROOT/target}"
[[ "$TARGET" = /* ]] || TARGET="$PWD/$TARGET"
cargo build --quiet --release --offline --locked --manifest-path "$HERE/viewd/Cargo.toml" --target-dir "$TARGET" 1>&2
BIN="$TARGET/desktop/tickstage-desktop"
mkdir -p "$(dirname "$BIN")"
GOFLAGS=-mod=mod GOPROXY=off go -C "$HERE/app" build -o "$BIN" .
export TICKSTAGE_ROOT="$ROOT" TICKSTAGE_VIEWD="$TARGET/release/tickstage-viewd"
exec "$BIN" "$@"
