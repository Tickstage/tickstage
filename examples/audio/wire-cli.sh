#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
SA=audio/bin/studio-audio
OUT=${OUT:-out/audio-demo/wired}

case "${1:-layers}" in
layers)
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
