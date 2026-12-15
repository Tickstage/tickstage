#!/usr/bin/env bash
# 复核一个 local 构建目录，stdout 一个 JSON；退出码 0 全部通过 / 1 有未通过项。
#
#   local/verify.sh <构建目录> [--no-mcp]
#
# 1. rehash     产物字节仍与 manifest.json 一致（没被替换、没被删）
# 2. reconcile  按 env.sh 运行 agent：capabilities / encounter_capabilities 与 agent 自己的探测函数报告的
#               后端路径都在构建目录内、sha256 与 manifest 一致；StudioAi 来自本构建的 Paper 插件 jar
# 3. mcp        stdio MCP 子进程：initialize → tools/list → capabilities → 关闭（不监听端口）
# 4. drift      源码快照与现在的源码比对；有差异只说明“产物对应快照时的源码”，不算失败
#
# 只写构建目录内部（root/agent/.cache、mcp-smoke/），不碰源码与共享目录。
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
