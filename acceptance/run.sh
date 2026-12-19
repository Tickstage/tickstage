#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
command -v node >/dev/null || { echo "需要 Node.js 24+" >&2; exit 2; }
exec node "$HERE/lib/runner.mjs" "$@"
