#!/usr/bin/env bash
# 多次实拍粒子评估（诊断补充；只读实拍与已有对照，不改任何校准目录的原判定，不连游戏、不部署）。
#   1) 用给定的 studio-fx-preview 渲额外粒子种子：冰灯正午 tick 64/75/85/92/98 及各自 ±1 tick（估时间斜率）；
#      水晶夜间 tick 0..110 逐 1/3 tick（时间序列与相变）。渲染输出按二进制 sha256 分目录，已存在则复用。
#      或用 PV_RENDERS 只读复用已有渲染目录（不渲染、不写该目录、不需要 jar 与二进制）。
#   2) multi-real.py pool：5 段冰灯实拍（原始 1 + 补拍 4）× 预览种子，先逐像素复现旧口径参照，再汇总。
#   3) multi-real.py timeline：水晶实拍逐帧序列，offset 0.2（原判定）与 0.1335（校准参考）并列。
# 参照一律是旧口径（legacy，-ss offset+T/20+0.001）：校准目录有 <组>/compare-legacy/、summary-legacy.json（新版
# target-preview.sh 的并列输出）时用它们；没有时（旧目录）用 <组>/compare/、summary.json。所选文件不是旧口径
# （例如只有新口径主结果）时 multi-real.py 退出，不读错。参照所用的预览目录从参照 compare.json 的 after/seeds 读取。
# 环境变量：
#   PV_CAL                  校准目录（默认 studio/out/target-calibration；也可是 target-preview.sh 新输出，如复用模式的 STUDIO_FX_OUT）
#   PV_RENDERS              只读复用的渲染目录（如 out/particle-validation/renders/34f3cfb4647e）。须含 binary.sha256、
#                           lantern-noon/seed0..N-1、crystal-third、crystal-seed/seed1..7；缺项即退出
#   STUDIO_FX_CLIENT_JAR    1.21.11 client.jar（未设 PV_RENDERS 时必需，只读；与原校准同一个）
#   STUDIO_FX_PREVIEW_BIN   预览二进制（默认 delivery/packer/target/release/studio-fx-preview；该路径会被别人重建，
#                           复现基线请用留存的 out/particle-validation/bin/studio-fx-preview-34f3cfb4647e）
#   PV_OUT                  输出根（默认 studio/out/particle-validation）
#   PV_RUN                  结果子目录名（默认 baseline）。$PV_OUT/$PV_RUN 已存在且非空时退出，不覆盖历史结果
#   PV_SEEDS                冰灯预览种子数（默认 16，种子 0..N-1；0 = 默认序列，1..3 与原校准同序列）
set -euo pipefail
SCRIPTS="$(dirname "$(realpath "$0")")"
DELIVERY="$(dirname "$SCRIPTS")"
STUDIO="$(dirname "$DELIVERY")"
OUT="${PV_OUT:-$STUDIO/out/particle-validation}"
RUN="${PV_RUN:-baseline}"
SEEDS="${PV_SEEDS:-16}"
CAL="${PV_CAL:-$STUDIO/out/target-calibration}"
ACC="$STUDIO/out/acceptance"
C2="$ACC/calibration-02.YXB4s4"
RES="$OUT/$RUN"
if [[ -d "$RES" && -n "$(ls -A "$RES")" ]]; then
  echo "结果目录 ${RES} 已存在且非空（历史结果不覆盖）；请换 PV_RUN 或 PV_OUT" >&2
  exit 2
fi
[[ -d "$CAL" ]] || { echo "找不到校准目录 PV_CAL=${CAL}" >&2; exit 2; }

if [[ -n "${PV_RENDERS:-}" ]]; then
  RENDERS="$PV_RENDERS"
  missing=()
  [[ -f "$RENDERS/binary.sha256" ]] || missing+=("binary.sha256")
  for s in $(seq 0 $((SEEDS - 1))); do
    [[ -f "$RENDERS/lantern-noon/seed$s/frost_lantern/report.json" ]] || missing+=("lantern-noon/seed$s")
  done
  [[ -f "$RENDERS/crystal-third/rune_crystal/report.json" ]] || missing+=("crystal-third")
  for s in $(seq 1 7); do
    [[ -f "$RENDERS/crystal-seed/seed$s/rune_crystal/report.json" ]] || missing+=("crystal-seed/seed$s")
  done
  if (( ${#missing[@]} )); then
    echo "PV_RENDERS=${RENDERS} 缺少：${missing[*]}" >&2
    exit 2
  fi
  read -r BINSHA BIN < "$RENDERS/binary.sha256"
  mkdir -p "$RES"
  echo "只读复用渲染 ${RENDERS}（二进制 ${BIN}，sha256 ${BINSHA}）；校准参照 ${CAL}；结果 ${RES}"
else
  BIN="${STUDIO_FX_PREVIEW_BIN:-$DELIVERY/packer/target/release/studio-fx-preview}"
  JAR="${STUDIO_FX_CLIENT_JAR:?需要 STUDIO_FX_CLIENT_JAR（1.21.11 client.jar），或用 PV_RENDERS 复用已有渲染}"
  [[ -x "$BIN" ]] || { echo "找不到预览二进制 ${BIN}" >&2; exit 1; }
  [[ -f "$JAR" ]] || { echo "找不到 client.jar ${JAR}" >&2; exit 1; }
  SHA="$(shasum -a 256 "$BIN" | cut -c1-12)"
  RENDERS="$OUT/renders/$SHA"
  mkdir -p "$RENDERS" "$RES"
  echo "二进制 ${BIN}（sha256 前缀 ${SHA}）→ 渲染 ${RENDERS}；校准参照 ${CAL}；结果 ${RES}"
  [[ -f "$RENDERS/binary.sha256" ]] || shasum -a 256 "$BIN" > "$RENDERS/binary.sha256"

  LANTERN_CAM=(--eye -0.04047,3.51165,5.8198 --target -0.04047,1.1603,0 --fov 70)
  CRYSTAL_CAM=(--eye 0,3.5,8 --target 0,1.2,0 --fov 70)
  LANTERN_BUNDLE="$ACC/target-01/lantern-bundle"
  TICKS=(64 75 85 92 98)
  RTICKS=""
  for t in "${TICKS[@]}"; do RTICKS+="${RTICKS:+,}$((t - 1)),$t,$((t + 1))"; done

  echo "== 1/3 渲染"
  for s in $(seq 0 $((SEEDS - 1))); do
    d="$RENDERS/lantern-noon/seed$s"
    [[ -f "$d/frost_lantern/report.json" ]] && continue
    "$BIN" "$LANTERN_BUNDLE" --out "$d" --size 2560x1440 --ticks "$RTICKS" --no-video --time day --particle-seed "$s" \
      "${LANTERN_CAM[@]}" --client-jar "$JAR" > /dev/null
  done
  # 水晶：0..110 每 1/3 tick 一帧（覆盖两套 offset 下实拍各帧的等效 tick），另渲 7 个种子的名义 tick 估离散度
  DENSE="$(python3 -I -B -c 'print(",".join(f"{k / 3:.4f}" for k in range(0, 331)))')"
  if [[ ! -f "$RENDERS/crystal-third/rune_crystal/report.json" ]]; then
    "$BIN" "$DELIVERY/dist/rune_crystal" --out "$RENDERS/crystal-third" --size 2560x1440 --ticks "$DENSE" --no-video --time night \
      "${CRYSTAL_CAM[@]}" --client-jar "$JAR" > /dev/null
  fi
  for s in $(seq 1 7); do
    d="$RENDERS/crystal-seed/seed$s"
    [[ -f "$d/rune_crystal/report.json" ]] && continue
    "$BIN" "$DELIVERY/dist/rune_crystal" --out "$d" --size 2560x1440 --ticks 6,30,45,62,78,80,90,94 --no-video --time night \
      --particle-seed "$s" "${CRYSTAL_CAM[@]}" --client-jar "$JAR" > /dev/null
  done
  BINSHA="$(shasum -a 256 "$BIN" | cut -d' ' -f1)"
fi

echo "== 2/3 冰灯正午：5 段实拍 × ${SEEDS} 个种子"
python3 -I -B - "$SCRIPTS" "$RES/lantern-noon.manifest.json" "$CAL" "$C2" "$ACC" "$RENDERS" "$SEEDS" "$BIN" "$BINSHA" <<'PY'
import importlib.util, json, sys
from pathlib import Path
scripts, out, cal, c2, acc, renders, n, binp, binsha = sys.argv[1:10]
spec = importlib.util.spec_from_file_location("multi_real", f"{scripts}/multi-real.py")
MR = importlib.util.module_from_spec(spec)
spec.loader.exec_module(MR)
refs = MR.legacy_references(cal)
prev, sets = [], {}


def previews_of(compare):
    """每段实拍用自己参照 compare.json 实际所用的预览；第一组（原始段）记为 gate，其余不同的记为 ref1、ref2…"""
    p = MR.reference_previews(json.loads(Path(compare).read_text()))
    key = (p["after"], tuple(p["seeds"]))
    if key not in sets:
        tag = "gate" if not sets else f"ref{len(sets)}"
        kind = "gate" if tag == "gate" else "ref"
        sets[key] = {"after": f"{tag}-after", "seeds": [f"{tag}-seed{i}" for i in range(1, len(p["seeds"]) + 1)]}
        prev.append({"name": f"{tag}-after", "seed": 0, "set": kind, "dir": p["after"]})
        prev.extend({"name": f"{tag}-seed{i}", "seed": i, "set": kind, "dir": d} for i, d in enumerate(p["seeds"], 1))
    return sets[key]


caps = [{"name": "orig", "role": "original", "video": f"{acc}/target-01/paper-lantern/lantern-noon.mp4", "offset": 0.165,
         "offsetSource": "原校准（正午 tick 30 亮灯）", "meta": f"{acc}/target-01/paper-lantern/record-noon.json",
         "compare": refs["lantern-noon"], "referencePreviews": previews_of(refs["lantern-noon"])}]
for i, o in enumerate([0.132, 0.265, 0.299, 0.165], 1):
    cmp = f"{c2}/cmp{i}/compare.json"
    caps.append({"name": f"qa{i}", "role": "repeat", "video": f"{c2}/ice-qa-{i}.mp4", "offset": o,
                 "offsetSource": "tick 30 蓝转黄第一帧", "meta": f"{c2}/ice-qa-{i}.stop.json",
                 "compare": cmp, "referencePreviews": previews_of(cmp)})
gate = caps[0]["referencePreviews"]
gate_after = next(p["dir"] for p in prev if p["name"] == gate["after"])
prev += [{"name": f"seed{s}", "seed": s, "set": "pool", "dir": f"{renders}/lantern-noon/seed{s}/frost_lantern"} for s in range(int(n))]
Path(out).write_text(json.dumps({
    "ticks": [64, 75, 85, 92, 98], "thresholds": [30, 45, 60], "previewShifts": [-1, 0, 1],
    "cameraReport": f"{gate_after}/report.json", "referenceSummary": refs["summary"],
    "referenceSelection": {"calibration": cal, **refs},
    "gatePreviews": [gate["after"], *gate["seeds"]],
    "onset": {"tick": 30, "point": [0, 0.5, 0], "radius": 0.2, "searchSeconds": [1.2, 2.2]},
    "bootstrap": {"n": 20000, "seed": 20261215}, "sheetPreviews": 4, "previewBinary": {"path": binp, "sha256": binsha},
    "captures": caps, "previews": prev}, ensure_ascii=False, indent=1) + "\n")
PY
python3 -I -B "$SCRIPTS/multi-real.py" pool "$RES/lantern-noon.manifest.json" "$RES/lantern-noon"

echo "== 3/3 水晶夜间：逐帧时间序列"
python3 -I -B - "$SCRIPTS" "$RES/rune_crystal.manifest.json" "$CAL" "$ACC" "$RENDERS" "$BIN" "$BINSHA" <<'PY'
import importlib.util, json, sys
from pathlib import Path
scripts, out, cal, acc, renders, binp, binsha = sys.argv[1:8]
spec = importlib.util.spec_from_file_location("multi_real", f"{scripts}/multi-real.py")
MR = importlib.util.module_from_spec(spec)
spec.loader.exec_module(MR)
refs = MR.legacy_references(cal)
Path(out).write_text(json.dumps({
    "real": f"{acc}/paper-01/real-night.mp4", "compare": refs["rune_crystal"],
    "referenceSelection": {"calibration": cal, **refs},
    "previewBinary": {"path": binp, "sha256": binsha},
    "previewDense": f"{renders}/crystal-third/rune_crystal",
    "previewSeeds": [f"{renders}/crystal-seed/seed{s}/rune_crystal" for s in range(1, 8)],
    "gateTicks": [6, 30, 45, 62, 78, 80, 90, 94],
    "offsets": [{"seconds": 0.2, "label": "原判定", "compare": refs["rune_crystal"]},
                {"seconds": 0.1335, "label": "校准参考", "compare": refs["rune_crystal-0.1335"]}],
    "plateau": [60, 76],
    "events": [
        {"name": "appear-t0", "kind": "实体", "what": "tick 0 圆盘出现：差分像素首次超过起效前底噪", "feature": "diff", "rule": "firstAbove", "window": [-1, 4]},
        {"name": "awaken-t40", "kind": "实体", "what": "tick 40 圆盘与水晶换 awakened 模型（紫→青）：差分平均色绿色占比最大单步上升", "feature": "diffGreenShare", "rule": "jump", "sign": 1, "window": [36, 44]},
        {"name": "flash-peak-t40", "kind": "粒子", "what": "tick 40 flash/end_rod：差分像素峰值", "feature": "diff", "rule": "argmax", "window": [39, 46]},
        {"name": "fracture-t78", "kind": "实体+粒子", "what": "tick 78 换 fractured 模型并开始缩小 + dust/glow 爆发：差分像素最大单步上升", "feature": "diff", "rule": "jump", "sign": 1, "window": [76, 82]},
        {"name": "decline-half", "kind": "实体+粒子", "what": "收尾：亮区跌破自身平台（tick 60–76 均值）一半的时刻", "feature": "bright", "rule": "halfDecline", "plateau": [60, 76], "window": [84, 104]}]},
    ensure_ascii=False, indent=1) + "\n")
PY
python3 -I -B "$SCRIPTS/multi-real.py" timeline "$RES/rune_crystal.manifest.json" "$RES/rune_crystal"
echo "完成：${RES}"
