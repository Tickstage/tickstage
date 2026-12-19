#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(dirname "$HERE")"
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
