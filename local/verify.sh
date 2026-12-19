#!/usr/bin/env bash
set -uo pipefail
HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
STUDIO="$(dirname -- "$HERE")"
LIB="$HERE/lib/handoff.mjs"
BUILD="${1:?用法：verify.sh <构建目录> [--no-mcp]}"
[[ "$BUILD" == /* ]] || BUILD="$PWD/$BUILD"
[[ -f "$BUILD/manifest.json" && -f "$BUILD/env.sh" ]] || { echo "{\"ok\":false,\"error\":\"$BUILD 不是 local 构建目录\"}"; exit 1; }
MCP=1
[[ "${2:-}" == "--no-mcp" ]] && MCP=0
export STUDIO_LOCAL_SOURCE="$STUDIO"

REH="$(node "$LIB" rehash "$BUILD")"; R1=$?
REC="$(node "$LIB" reconcile "$BUILD" "$STUDIO")"; R2=$?
if [[ $MCP == 1 ]]; then
  mkdir -p "$BUILD/mcp-smoke"
  MC="$(node "$LIB" mcp-smoke "$BUILD" "$BUILD/mcp-smoke" "$STUDIO")"; R3=$?
else
  MC='{"skipped":true}'; R3=0
fi
DR="$(node "$LIB" drift "$BUILD" "$STUDIO")"

OK=false
[[ $R1 == 0 && $R2 == 0 && $R3 == 0 ]] && OK=true
printf '{\n"ok": %s,\n"build": %s,\n"rehash": %s,\n"reconcile": %s,\n"mcp": %s,\n"drift": %s\n}\n' \
  "$OK" "$(node -e 'process.stdout.write(JSON.stringify(process.argv[1]))' "$BUILD")" "$REH" "$REC" "$MC" "$DR"
[[ $OK == true ]]
