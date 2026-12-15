#!/bin/sh
# 与现有 CLI 的后续接线示例（只演示调用顺序，不修改任何现有模块）。在 studio/ 下运行。
# 画面照常由现有工具渲染；studio-audio 只读它们的产物（MP4 + 相机 + 事件），再出有声 MP4。
set -eu
cd "$(dirname "$0")/../.."
SA=audio/bin/studio-audio
OUT=${OUT:-out/audio-demo/wired}

case "${1:-layers}" in
layers)
  # A. 场景分层（./studio render）+ 编舞时间线：编舞事件由 studio-choreo 导出，相机取作品目录的 scene.json。
  #    作品目录约定见 docs/cli.md §5；layer offset / viewer 要与 scene.json 的 x-layers 条目一致。
  mkdir -p "$OUT"
  ./studio render examples/layers/star-rite.json --out "$OUT/works" --replace > /dev/null
  W="$OUT/works/layers-star-rite"
  CHOREO=${CHOREO:-"cargo run -q --offline --manifest-path crates/choreography/Cargo.toml --bin studio-choreo --"}
  $CHOREO events examples/choreography/star_rite.json --from 0 --to 141 --viewer spectator > "$OUT/star_rite.events.json"
  "$SA" mix "$OUT/star_rite.events.json" --video "$W/preview.mp4" --camera-from "$W/scene.json" \
    --anchor 0,0.1,0 --viewer spectator --default-namespace studiodemo --pack examples/audio/demo_pack \
    --out "$W" --name preview.audio --replace
  ;;
fxp)
  # B. 交付目录（studio-fx-preview 目标预览）：fxp 的 sound 指令 + 交付包自带资源包 + 本机原版 assets。
  #    相机取目标预览 report.json 的 render.camera；锚点与 --anchor-yaw 保持一致。
  : "${STUDIO_AUDIO_ASSETS_ROOT:?需要本机 1.21.11 assets 目录}" "${STUDIO_AUDIO_ASSET_INDEX:?需要资产索引 id}"
  P=out/delivery-fidelity/rune_crystal
  [ -f "$P/rune_crystal/preview.mp4" ] || delivery/packer/target/release/studio-fx-preview delivery/dist/rune_crystal --out "$P"
  "$SA" mix delivery/dist/rune_crystal --video "$P/rune_crystal/preview.mp4" \
    --camera-from "$P/rune_crystal/report.json" --anchor 0,0,0,0 \
    --out "$OUT/rune_crystal" --name rune_crystal --replace
  ;;
*)
  echo "用法：$0 [layers|fxp]" >&2; exit 2 ;;
esac
