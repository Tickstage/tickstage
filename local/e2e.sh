#!/usr/bin/env bash
# 最小端到端（只调用现有 studio-agent CLI，后端全部来自给定的 local 构建目录）。
#
#   local/e2e.sh <构建目录> <新工作区> [--seeds 7,11] [--film-seeds 7,11] [--no-film] [--no-fx]
#
# 特效：空目录 create_project → 写原创片段 → validate → render（离线 GPU 预览）→ select → export（blocked 时显式确认）→ verify_package
# 战斗：encounter_create paper-party-ai → encounter_validate → encounter_simulate（studio-ai，seed 7 / 11）
#       → encounter_direct render + sound（原创合成音色的有声片）
# 工作区必须不存在或为空。每次调用写 <工作区>/calls/NN-<tool>.json，汇总 e2e.json、summary.md；stdout 一个 JSON。
# 整场两部有声片在 Apple M4 Pro 上约数分钟；只验证链路时可加 --no-film 或 --film-seeds 11。
set -euo pipefail
HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
exec node "$HERE/lib/e2e.mjs" "$@"
