#!/usr/bin/env bash
# 目标预览：以最终交付目录为准出图，并与同机位实拍对照（只读交付物与实拍，不改 dist/、不部署、不连游戏）。
#   1) 构建 studio-fx / studio-fx-preview（--features preview，带 wgpu）
#   2) 打包验证路径（不变）：examples/frost_lantern → build → verify → 预览（自动取景）
#   3) 三套实拍的同机位预览：rune_crystal 夜间、frost_lantern 夜间 / 正午（实拍所用的交付目录）
#   4) 有实拍时逐 tick 对照：背景相减 + 可重复 ROI，修改前 / 修改后 / 多种子离散度，写 compare.json
#      正式新结果（compare/、summary.*）：nearest 取帧（pts 最近，半帧取后一帧），时间基准是原始视频里可指认的
#      具体帧号与对应 tick（--anchor tick:零基帧号，见下方 *_ANCHOR）。旧小数 offset + 旧口径（legacy）另写
#      compare-legacy/ 与 summary-legacy.*，两套并列，旧结果可复现。口径定义见 compare-real.py 文件头与
#      docs/particle-validation.md §8–§9。
# 环境变量：
#   STUDIO_FX_CLIENT_JAR   1.21.11 client.jar（只读）：粒子贴图与包外原版资源。不设 = 无 jar 模式（粒子画纯色，
#                          报告与 scene.cli.json 带降级说明）；对照数值只在有 jar 模式下有意义。
#   STUDIO_FX_OUT          输出目录（默认 studio/out/target-calibration；无 jar 模式写到其下的 no-jar/，不覆盖有 jar 的证据）。
#                          其中已有 summary.json 或 summary-legacy.json 时退出，不覆盖历史结果（STUDIO_FX_OVERWRITE=1 才覆盖）
#   STUDIO_FX_BEFORE       修改前预览目录（默认 $STUDIO_FX_OUT/before，存在才做前后对比；新输出目录请显式给
#                          studio/out/target-calibration/before）
#   STUDIO_FX_SEEDS        额外粒子种子数（默认 3），用于估计随机序列离散度
#   STUDIO_FX_FRAME_RULE   主对照的实拍取帧口径：nearest（默认，用帧号锚点）| legacy（用旧小数 offset）
#   STUDIO_FX_HALF_FRAME   nearest 的半帧取舍：later（默认）| earlier
#   STUDIO_FX_LEGACY_COMPARE  1（默认）= 主口径不是 legacy 时另跑一遍 legacy（compare-legacy/、summary-legacy.*）；0 = 不跑
#   STUDIO_FX_REUSE        已有的预览输出目录（含 <组>/after、<组>/seedN）。设置后跳过 1–3 步（不构建、不渲染、不需要 jar），
#                          只读复用其中的预览，对照与汇总写到 STUDIO_FX_OUT（必须另给、且不能与之相同）
#   STUDIO_FX_ACCEPTANCE   实拍证据根（默认 studio/out/acceptance，只读）；找不到某段实拍时跳过该组对照
# 本脚本兼容 macOS 自带 /bin/bash 3.2（含 LANG=C.UTF-8）：紧跟中文的变量一律写成 ${VAR}。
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
BIN="$DELIVERY/packer/target/release"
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

# 实拍机位（父调度记录的位姿；vFOV 70 = 客户端 fov:0.0）。目标点只决定朝向。
CRYSTAL_CAM=(--eye 0,3.5,8 --target 0,1.2,0 --fov 70)
LANTERN_CAM=(--eye -0.04047,3.51165,5.8198 --target -0.04047,1.1603,0 --fov 70)
CRYSTAL_TICKS=6,30,45,62,78,80,90,94
# 85/92/98：实体在 tick 80 全部移除后只剩粒子（正午实拍到约 tick 99），用来评估雪花等粒子的扩散与消失
LANTERN_TICKS=5,24,36,50,64,75,85,92,98
# 灯身与冰锥所在的世界框（中心:半宽,半高，方块），对照时另报框外（粒子区）指标
LANTERN_BOX=0,0.6,0:0.85,1.3
LANTERN_BUNDLE="$ACC/target-01/lantern-bundle"
[[ -d "$LANTERN_BUNDLE" ]] || LANTERN_BUNDLE="$OUT/package-check/bundle"

# name bundle time ticks cam...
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
  cargo build --offline --quiet --release --manifest-path packer/Cargo.toml --features preview --bin studio-fx --bin studio-fx-preview

  echo "== 2/4 打包验证路径：frost_lantern 源 → build → verify → 预览"
  "$BIN/studio-fx" build examples/frost_lantern/frost_lantern.fx.json --out "$OUT/package-check/bundle" > /dev/null
  "$BIN/studio-fx" verify "$OUT/package-check/bundle" > /dev/null
  "$BIN/studio-fx-preview" "$OUT/package-check/bundle" --out "$OUT/package-check/preview" ${JAR[@]+"${JAR[@]}"} > /dev/null

  echo "== 3/4 同机位预览（2560×1440，与实拍同分辨率）"
  render rune_crystal "$DELIVERY/dist/rune_crystal" night "$CRYSTAL_TICKS" "${CRYSTAL_CAM[@]}"
  render lantern-night "$LANTERN_BUNDLE" night "$LANTERN_TICKS" "${LANTERN_CAM[@]}"
  render lantern-noon "$LANTERN_BUNDLE" day "$LANTERN_TICKS" "${LANTERN_CAM[@]}"
  # 视频：只给修改后的夜间水晶出一段（其余以关键帧为准，节省时间）
  "$BIN/studio-fx-preview" "$DELIVERY/dist/rune_crystal" --out "$OUT/rune_crystal/video" "${CRYSTAL_CAM[@]}" ${JAR[@]+"${JAR[@]}"} > /dev/null
fi

# rule subdir name real offset anchor mode ticks effect-id before-subdir [extra...]
# nearest 用帧号锚点（--anchor tick:零基帧号），legacy 用旧小数 offset（--offset）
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

# 正式时间基准：原始视频顺序解码零基帧号 ↔ 该帧上第一次可见的 tick（主线程逐帧肉眼核对）
#   水晶·夜间：tick 40 紫→青切换第一帧 = 第 66 帧
#   冰灯·夜间：tick 30 灯芯蓝转黄第一帧 = 第 49 帧（夜间第 4 帧特效肉眼仍不可见，不作“tick 0 出现”的锚点）
#   冰灯·正午：tick 30 灯芯蓝转黄第一帧 = 第 50 帧
CRYSTAL_ANCHOR=40:66
LANTERN_NIGHT_ANCHOR=30:49
LANTERN_NOON_ANCHOR=30:50
# 旧小数 offset（仅 legacy 与对照）：0.2 = 66/30 − 40/20 恰为整帧；0.132 / 0.165 比上面的锚点帧低约 0.04–0.05 帧，
# 在 nearest 下会把冰灯奇数 tick（x.5 帧，半帧平局）推到前一帧，结果依赖舍入，见 docs/particle-validation.md §8.5 / §9
CRYSTAL_OFFSET=0.2
LANTERN_NIGHT_OFFSET=0.132
LANTERN_NOON_OFFSET=0.165

# rule subdir：三组对照用同一口径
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
# 参考（不参与任何判定）：0.1335 来自旧口径各 tick 最佳帧偏移的中位数（−1.33 tick），属于逐帧择优，只按旧口径保留以复现旧输出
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
