#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
DELIVERY="$(pwd)"
STUDIO="$(cd .. && pwd)"
OUT="${STUDIO_FX_OUT:-$STUDIO/out/target-calibration}"
BEFORE="${STUDIO_FX_BEFORE:-$OUT/before}"
SEEDS="${STUDIO_FX_SEEDS:-3}"
FRAME_RULE="${STUDIO_FX_FRAME_RULE:-nearest}"
HALF_FRAME="${STUDIO_FX_HALF_FRAME:-later}"
LEGACY_COMPARE="${STUDIO_FX_LEGACY_COMPARE:-1}"
REUSE="${STUDIO_FX_REUSE:-}"
BIN="${CARGO_TARGET_DIR:-$STUDIO/target}/release"
ACC="${STUDIO_FX_ACCEPTANCE:-$STUDIO/out/acceptance}"
JAR=()
MODE="no-jar"
if [[ -n "$REUSE" ]]; then
  [[ -n "${STUDIO_FX_OUT:-}" ]] || { echo "STUDIO_FX_REUSE 需要同时给出新的 STUDIO_FX_OUT" >&2; exit 2; }
  [[ -d "$REUSE" ]] || { echo "找不到 STUDIO_FX_REUSE=$REUSE" >&2; exit 2; }
  mkdir -p "$OUT"
  [[ ! "$OUT" -ef "$REUSE" ]] || { echo "STUDIO_FX_OUT 不能与 STUDIO_FX_REUSE 相同（复用目录只读）" >&2; exit 2; }
  MODE="reuse"
elif [[ -n "${STUDIO_FX_CLIENT_JAR:-}" ]]; then
  JAR+=(--client-jar "$STUDIO_FX_CLIENT_JAR")
  MODE="with-jar"
else
  OUT="$OUT/no-jar"
fi
PV="${REUSE:-$OUT}"
if [[ "${STUDIO_FX_OVERWRITE:-0}" != "1" && ( -e "$OUT/summary.json" || -e "$OUT/summary-legacy.json" ) ]]; then
  echo "输出目录 ${OUT} 已有汇总（历史结果不覆盖）；请另给新的 STUDIO_FX_OUT，确需覆盖时设 STUDIO_FX_OVERWRITE=1" >&2
  exit 2
fi
mkdir -p "$OUT"
echo "模式：${MODE}；取帧：${FRAME_RULE}（半帧 ${HALF_FRAME}）；预览：${PV}；输出：${OUT}"

CRYSTAL_CAM=(--eye 0,3.5,8 --target 0,1.2,0 --fov 70)
LANTERN_CAM=(--eye -0.04047,3.51165,5.8198 --target -0.04047,1.1603,0 --fov 70)
CRYSTAL_TICKS=6,30,45,62,78,80,90,94
LANTERN_TICKS=5,24,36,50,64,75,85,92,98
LANTERN_BOX=0,0.6,0:0.85,1.3
LANTERN_BUNDLE="$ACC/target-01/lantern-bundle"
[[ -d "$LANTERN_BUNDLE" ]] || LANTERN_BUNDLE="$OUT/package-check/bundle"

render() {
  local name=$1 bundle=$2 time=$3 ticks=$4; shift 4
  "$BIN/studio-fx-preview" "$bundle" --out "$OUT/$name/after" --size 2560x1440 --ticks "$ticks" --no-video --time "$time" "$@" ${JAR[@]+"${JAR[@]}"} > /dev/null
  local s
  for s in $(seq 1 "$SEEDS"); do
    "$BIN/studio-fx-preview" "$bundle" --out "$OUT/$name/seed$s" --size 2560x1440 --ticks "$ticks" --no-video --time "$time" --particle-seed "$s" "$@" ${JAR[@]+"${JAR[@]}"} > /dev/null
  done
}

if [[ "$MODE" == "reuse" ]]; then
  echo "== 1–3/4 跳过构建与渲染：只读复用 ${PV}"
else
  echo "== 1/4 构建（离线）"
  cargo build --offline --quiet --release --locked -p studio-delivery --features preview --bin studio-fx --bin studio-fx-preview

  echo "== 2/4 打包验证路径：frost_lantern 源 → build → verify → 预览"
  "$BIN/studio-fx" build examples/frost_lantern/frost_lantern.fx.json --out "$OUT/package-check/bundle" > /dev/null
  "$BIN/studio-fx" verify "$OUT/package-check/bundle" > /dev/null
  "$BIN/studio-fx-preview" "$OUT/package-check/bundle" --out "$OUT/package-check/preview" ${JAR[@]+"${JAR[@]}"} > /dev/null

  echo "== 3/4 同机位预览（2560×1440，与实拍同分辨率）"
  render rune_crystal "$DELIVERY/dist/rune_crystal" night "$CRYSTAL_TICKS" "${CRYSTAL_CAM[@]}"
  render lantern-night "$LANTERN_BUNDLE" night "$LANTERN_TICKS" "${LANTERN_CAM[@]}"
  render lantern-noon "$LANTERN_BUNDLE" day "$LANTERN_TICKS" "${LANTERN_CAM[@]}"
  "$BIN/studio-fx-preview" "$DELIVERY/dist/rune_crystal" --out "$OUT/rune_crystal/video" "${CRYSTAL_CAM[@]}" ${JAR[@]+"${JAR[@]}"} > /dev/null
fi

compare() {
  local rule=$1 sub=$2 name=$3 real=$4 offset=$5 anchor=$6 mode=$7 ticks=$8 id=$9; shift 9
  local bsub=$1; shift
  if [[ ! -f "$real" ]]; then
    echo "   跳过 ${name}（找不到实拍 ${real}）"
    return
  fi
  local args=() seeds="" s
  if [[ "$rule" == "legacy" ]]; then
    args+=(--offset "$offset")
  else
    args+=(--anchor "$anchor")
  fi
  for s in $(seq 1 "$SEEDS"); do seeds+="${seeds:+,}$PV/$name/seed$s/$id"; done
  [[ -n "$seeds" ]] && args+=(--seeds "$seeds")
  if [[ -d "$BEFORE/$bsub/$id" ]]; then
    args+=(--before "$BEFORE/$bsub/$id" --before-bg "$BEFORE/$bsub/$id/frames/tick_400.png")
  fi
  python3 -I -B scripts/compare-real.py --real "$real" --mode "$mode" --after "$PV/$name/after/$id" \
    --ticks "$ticks" --out "$OUT/$name/$sub" --frame-rule "$rule" --half-frame "$HALF_FRAME" "${args[@]}" "$@" > /dev/null
  echo "   ${name} [${rule}] → ${OUT}/${name}/${sub}/{compare.png,masks.png,compare.json}"
}

CRYSTAL_ANCHOR=40:66
LANTERN_NIGHT_ANCHOR=30:49
LANTERN_NOON_ANCHOR=30:50
CRYSTAL_OFFSET=0.2
LANTERN_NIGHT_OFFSET=0.132
LANTERN_NOON_OFFSET=0.165

compare_all() {
  local rule=$1 sub=$2
  compare "$rule" "$sub" rune_crystal "$ACC/paper-01/real-night.mp4" "$CRYSTAL_OFFSET" "$CRYSTAL_ANCHOR" night "$CRYSTAL_TICKS" rune_crystal rune_crystal
  compare "$rule" "$sub" lantern-night "$ACC/target-01/paper-lantern/lantern-night.mp4" "$LANTERN_NIGHT_OFFSET" "$LANTERN_NIGHT_ANCHOR" night "$LANTERN_TICKS" frost_lantern lantern-night \
    --probe glyph:24:0,1.3,1.6:0.3 --exclude-box "$LANTERN_BOX"
  compare "$rule" "$sub" lantern-noon "$ACC/target-01/paper-lantern/lantern-noon.mp4" "$LANTERN_NOON_OFFSET" "$LANTERN_NOON_ANCHOR" day "$LANTERN_TICKS" frost_lantern lantern-day \
    --probe glyph:24:0,1.3,1.6:0.3 --exclude-box "$LANTERN_BOX"
}

echo "== 4/4 实拍对照"
if [[ "$MODE" == "no-jar" ]]; then
  echo "   无 jar 模式：粒子为纯色方块，与实拍和有 jar 基线不可比，跳过对照（降级说明见各 report.json / scene.cli.json）"
  echo "完成：${OUT}"
  exit 0
fi
reference_offset() {
  [[ -f "$ACC/paper-01/real-night.mp4" ]] || return 0
  local ref_args=() ref_seeds="" s
  for s in $(seq 1 "$SEEDS"); do ref_seeds+="${ref_seeds:+,}$PV/rune_crystal/seed$s/rune_crystal"; done
  [[ -n "$ref_seeds" ]] && ref_args+=(--seeds "$ref_seeds")
  [[ -d "$BEFORE/rune_crystal/rune_crystal" ]] && ref_args+=(--before "$BEFORE/rune_crystal/rune_crystal" --before-bg "$BEFORE/rune_crystal/rune_crystal/frames/tick_400.png")
  python3 -I -B scripts/compare-real.py --real "$ACC/paper-01/real-night.mp4" --offset 0.1335 --mode night --frame-rule legacy \
    --after "$PV/rune_crystal/after/rune_crystal" --ticks "$CRYSTAL_TICKS" --out "$OUT/rune_crystal/compare-offset-0.1335" ${ref_args[@]+"${ref_args[@]}"} > /dev/null
  echo "   rune_crystal（参考，择优 offset 0.1335，旧口径，不参与判定）→ ${OUT}/rune_crystal/compare-offset-0.1335/"
}

compare_all "$FRAME_RULE" compare
python3 -I -B scripts/compare-real.py --summarize "$OUT"
if [[ "$FRAME_RULE" == "legacy" ]]; then
  reference_offset
elif [[ "$LEGACY_COMPARE" == "1" ]]; then
  echo "   旧口径（legacy）复算，仅用于与旧结果对照"
  compare_all legacy compare-legacy
  reference_offset
  python3 -I -B scripts/compare-real.py --summarize "$OUT" --compare-subdir compare-legacy --name summary-legacy
fi
echo "完成：${OUT}（汇总：summary.json / summary.md，口径 ${FRAME_RULE}；旧口径并列见 summary-legacy.*；未达标项见 summary.md）"
