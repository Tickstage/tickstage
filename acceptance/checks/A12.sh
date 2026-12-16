#!/usr/bin/env bash
set -euo pipefail
cd "$ACCEPT_REPO"
exec python3 -B acceptance/checks/A12_live.py
