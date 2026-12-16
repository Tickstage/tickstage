#!/usr/bin/env bash
# Keep the packer check independent of project materialization and the compiler.
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
accept=camera.control:omit:保留玩家视角,scene.blocks:omit:不生成背景方块,model.cues:omit:保留原样例对动画提示的省略选择
accept+=,model.additive:approximate:接受全亮混合,model.color:approximate:量化颜色,model.fullbright:approximate:使用展示体亮度
accept+=,model.mesh_faces:approximate:允许栅格边缘,model.opacity:approximate:量化透明度,model.spawn_lag:approximate:允许首帧滞后
accept+=,model.uv_scroll:approximate:按像素采样,timing.subtick:approximate:触发时刻取整
for profile in dev release; do
    packer=(cargo run --locked --quiet --profile "$profile" --bin studio-fx --)
    "${packer[@]}" from-scene ../../examples/layers/prism-ward.json --out "$tmp/draft-$profile" \
        --namespace qa --accept "$accept" >/dev/null
    "${packer[@]}" build "$tmp/draft-$profile/"*.fx.json --out "$tmp/$profile" >/dev/null
    "${packer[@]}" verify "$tmp/$profile" >/dev/null
done
diff -rq "$tmp/dev" "$tmp/release"
