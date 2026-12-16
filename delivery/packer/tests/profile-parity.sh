#!/usr/bin/env bash
# Keep the packer check independent of project materialization and the compiler.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
accept=camera.control:omit,scene.blocks:omit,model.cues:omit,model.additive:approximate,model.color:approximate,model.fullbright:approximate,model.mesh_faces:approximate,model.opacity:approximate,model.spawn_lag:approximate,model.uv_scroll:approximate,timing.subtick:approximate
for profile in dev release; do
    packer=(cargo run --locked --quiet --profile "$profile" --bin studio-fx --)
    "${packer[@]}" from-scene ../../examples/layers/prism-ward.json --out "$tmp/draft-$profile" \
        --namespace qa --accept "$accept" >/dev/null
    "${packer[@]}" build "$tmp/draft-$profile/"*.fx.json --out "$tmp/$profile" >/dev/null
    "${packer[@]}" verify "$tmp/$profile" >/dev/null
done
diff -rq "$tmp/dev" "$tmp/release"
