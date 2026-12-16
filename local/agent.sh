#!/usr/bin/env bash
# 用某个 local 构建目录的后端运行 studio-agent（CLI 或 stdio MCP），也可直接运行构建出的二进制。
#
#   local/agent.sh <构建目录> cli <tool> [--key value | --json '{…}'] [--root DIR] [--trace]
#   local/agent.sh <构建目录> mcp --root <工作区> [--trace] [--trust-scripts DIR]
#   local/agent.sh <构建目录> run <tickstage|tickstage-project|tickstage-compile|studio|studio-fx|studio-fx-preview|studio-director|studio-actor-pack> [参数…]
#   local/agent.sh <构建目录> env          打印 env.sh（可直接 source）
#
# 不改变当前目录：相对路径相对调用者的工作目录。MCP 模式 stdout 只有协议消息。
set -euo pipefail
HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
STUDIO="$(dirname -- "$HERE")"
BUILD="${1:?用法：agent.sh <构建目录> cli|mcp|run|env …}"
MODE="${2:?用法：agent.sh <构建目录> cli|mcp|run|env …}"
shift 2
[[ "$BUILD" == /* ]] || BUILD="$PWD/$BUILD"
[[ -f "$BUILD/env.sh" && -f "$BUILD/manifest.json" ]] || { echo "{\"ok\":false,\"status\":\"unavailable\",\"errors\":[{\"code\":\"local_build_missing\",\"message\":\"$BUILD 不是 local/build.sh 生成的构建目录（缺 env.sh / manifest.json）\"}]}"; exit 3; }
# shellcheck disable=SC1091
source "$BUILD/env.sh"
case "$MODE" in
  cli) exec node "$STUDIO/agent/src/cli.ts" "$@" ;;
  mcp) exec node "$STUDIO/agent/src/mcp.ts" "$@" ;;
  run)
    bin="${1:?run 需要二进制名}"; shift
    [[ "$bin" =~ ^(tickstage|tickstage-project|tickstage-compile|studio|studio-fx|studio-fx-preview|studio-director|studio-actor-pack)$ ]] || { echo "未知二进制 $bin" >&2; exit 2; }
    [[ -x "$BUILD/bin/$bin" ]] || { echo "$BUILD/bin/$bin 不存在：这个部件没有构建（build.sh --parts）" >&2; exit 3; }
    exec "$BUILD/bin/$bin" "$@" ;;
  env) cat "$BUILD/env.sh" ;;
  *) echo "未知模式 $MODE（cli|mcp|run|env）" >&2; exit 2 ;;
esac
