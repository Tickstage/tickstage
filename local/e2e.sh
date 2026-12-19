#!/usr/bin/env bash
set -euo pipefail
HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
exec node "$HERE/lib/e2e.mjs" "$@"
