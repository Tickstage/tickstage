#!/bin/sh
# 复现 out/audio-demo/ 下的全部示范。在 studio/ 下运行：sh examples/audio/run-demo.sh
# 公开部分只用本目录的原创合成音效；原版部分只在设置了下面两个环境变量时运行，产物仅供本机验收：
#   STUDIO_AUDIO_ASSETS_ROOT=<1.21.11 assets 目录>  STUDIO_AUDIO_ASSET_INDEX=<索引 id>
set -eu
cd "$(dirname "$0")/../.."
SA=audio/bin/studio-audio
OUT=out/audio-demo

# 1) 原创音效包：确定性生成，再生成一次必须与仓库里的逐字节一致
tmp=$(mktemp -d)
"$SA" synth-demo --out "$tmp/pack" >/dev/null
if ! diff -r "$tmp/pack" examples/audio/demo_pack; then
  echo "demo_pack 与重新生成的不一致（逐字节复现只在同一 FFmpeg/libvorbis 构建下成立，见 docs/audio.md §9）" >&2
  rm -rf "$tmp"; exit 1
fi
rm -rf "$tmp"
echo "demo_pack: 可复现"

# 2) 编舞时间线事件（studio-choreo events）→ star_rite 已渲染预览，原创音效、相机关键帧做听者
CHOREO=crates/choreography/target/debug/studio-choreo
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

# 3) 中立事件清单，无视频，只出 WAV（时长 = 最后一个声音结束）
"$SA" mix examples/audio/cues.example.json \
  --listener-eye 0,2,-6 --listener-target 0,1,0 \
  --pack examples/audio/demo_pack \
  --out "$OUT/cues-example" --name cues --replace > /dev/null
echo "cues-example: ok"

# 4) 本机原版验收：rune_crystal 交付目录的 5 个真实声音事件 + 已渲染目标预览（不可分发）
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
