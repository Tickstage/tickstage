#!/bin/sh
# --remap-path-prefix 不处理 env! 字面量。客户端设置 STUDIO_ROOT，
# studio-cli 编译期的兜底路径也应相对于运行时工作区。
if [ "${CARGO_PKG_NAME:-}" = studio-cli ]; then
    export CARGO_MANIFEST_DIR=crates/cli
fi
exec "$@"
