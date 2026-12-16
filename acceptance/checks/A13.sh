#!/usr/bin/env bash
set -euo pipefail
cd "$ACCEPT_REPO"
exec python3 acceptance/checks/A13_check.py
