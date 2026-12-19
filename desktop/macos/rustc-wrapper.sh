#!/bin/sh
if [ "${CARGO_PKG_NAME:-}" = studio-cli ]; then
    export CARGO_MANIFEST_DIR=crates/cli
fi
exec "$@"
