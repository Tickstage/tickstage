#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
SA=audio/bin/studio-audio
OUT=out/audio-demo

tmp=$(mktemp -d)
"$SA" synth-demo --out "$tmp/pack" >/dev/null
if ! diff -r "$tmp/pack" examples/audio/demo_pack; then
  echo "demo_pack 与重新生成的不一致（逐字节复现只在同一 FFmpeg/libvorbis 构建下成立，见 docs/audio.md §9）" >&2
  rm -rf "$tmp"; exit 1
fi
rm -rf "$tmp"
echo "demo_pack: 可复现"

CHOREO="${CARGO_TARGET_DIR:-target}/debug/studio-choreo"
if [ -x "$CHOREO" ]; then
  "$CHOREO" events examples/choreography/star_rite.json --from 0 --to 141 --viewer spectator > examples/audio/star_rite.events.json
fi
"$SA" mix examples/audio/star_rite.events.json \
  --video out/cli-layers/layers-star-rite/preview.mp4 \
  --camera-from out/cli-layers/layers-star-rite/scene.json \
  --anchor 0,0.1,0 --viewer spectator --default-namespace studiodemo \
  --pack examples/audio/demo_pack --seed 0 \
  --out "$OUT/star_rite" --name star_rite --replace > /dev/null
echo "star_rite: ok"

"$SA" mix examples/audio/cues.example.json \
  --listener-eye 0,2,-6 --listener-target 0,1,0 \
  --pack examples/audio/demo_pack \
  --out "$OUT/cues-example" --name cues --replace > /dev/null
echo "cues-example: ok"

if [ -n "${STUDIO_AUDIO_ASSETS_ROOT:-}" ] && [ -n "${STUDIO_AUDIO_ASSET_INDEX:-}" ]; then
  D="$OUT/rune_crystal-local-vanilla"
  "$SA" mix delivery/dist/rune_crystal \
    --video out/delivery-fidelity/rune_crystal/rune_crystal/preview.mp4 \
    --camera-from out/delivery-fidelity/rune_crystal/rune_crystal/report.json \
    --out "$D" --name rune_crystal --replace > /dev/null
  echo "rune_crystal (local vanilla): ok"
  printf '%s\n' "本目录的 WAV/MP4 混入了 Minecraft 原版音频，仅供本机验收，不得分发或提交。" > "$D/NOT_FOR_DISTRIBUTION.txt"
else
  echo "跳过原版验收（未设置 STUDIO_AUDIO_ASSETS_ROOT / STUDIO_AUDIO_ASSET_INDEX）"
fi
