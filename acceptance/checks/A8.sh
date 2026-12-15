#!/usr/bin/env bash
# A8 占位：规格见 acceptance/specs/A8.md。实现时把本文件换成真正的检查，保持结果协议（见 acceptance/lib/runner.mjs）。
exec node "$(dirname "$0")/../lib/pending.mjs" A8
