#!/usr/bin/env bash
# Tickstage 验收运行器。用法见 acceptance/README.md。
#
#   acceptance/run.sh            跑全部验收项
#   acceptance/run.sh A1 A3      只跑指定项
#   acceptance/run.sh --list     列出各项与归属单元
#
# 报告写到 out/acceptance/report.md 与 report.json；任一项未通过时退出码为 1，参数错误为 2。
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
command -v node >/dev/null || { echo "需要 Node.js 24+" >&2; exit 2; }
exec node "$HERE/lib/runner.mjs" "$@"
