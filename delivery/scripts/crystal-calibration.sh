#!/usr/bin/env bash
# 水晶多段夜间实拍对照（诊断补充；只读实拍与已有对照，不改任何既有 gate / summary，不连游戏、不部署）。
#   1) 用给定的 studio-fx-preview（需带 --layer / --entity-states）按实拍机位渲染：
#      FOV 77（旁观飞行 ×1.1，见 docs/particle-validation.md §7），施法朝向 0/90/-90，
#      全部 / 仅实体 / 仅粒子三层 × 0..106 每 1/3 tick；朝向 0 另渲 5 个粒子种子；
#      仅实体层另渲 1/12 tick 细网格（早段 0..16、晚段 76..104）；视场核对另渲 FOV 70/74/76/78/80 的早段。
#   2) crystal-multi.py all <manifest> <out>：元数据与模式/FOV 校验、t40 首闪定标、早段视场拟合、
#      逐帧发光面积/主体尺寸/粒子数量时间序列、本体与粒子分解、留出样本复测。
# 环境变量：
#   STUDIO_FX_PREVIEW_BIN   预览二进制（必需；独立 CARGO_TARGET_DIR 构建，不要用共享 target/release）
#   STUDIO_FX_CLIENT_JAR    1.21.11 client.jar（必需，只读）
#   CC_OUT                  输出根（必需，out/.crystal-calibration/<唯一目录>）
#   CC_SAMPLES              实拍目录（默认 out/acceptance/crystal-03.N33d8S）
#   CC_OPTIONS              客户端 options.txt（只读，可省略；仅记录）
#   CC_YAWS                 各段施法朝向，逗号分隔（必需；父调度给定，服务端日志未记录），如 0,90,0,0,-90,0
#   CC_HOLDOUT              留出段名，逗号分隔（必需），如 run4,run6：先只用其余段跑完并落盘，再全量跑
#   CC_MAPPED_JAR           可选：1.21.11 Mojang 映射合并 jar（只读），用 javap 摘出 FOV/Display 字节码证据
set -euo pipefail
SCRIPTS="$(dirname "$(realpath "$0")")"
DELIVERY="$(dirname "$SCRIPTS")"
STUDIO="$(dirname "$DELIVERY")"
BIN="${STUDIO_FX_PREVIEW_BIN:?需要 STUDIO_FX_PREVIEW_BIN}"
JAR="${STUDIO_FX_CLIENT_JAR:?需要 STUDIO_FX_CLIENT_JAR}"
OUT="${CC_OUT:?需要 CC_OUT}"
SAMPLES="${CC_SAMPLES:-$STUDIO/out/acceptance/crystal-03.N33d8S}"
OPTIONS="${CC_OPTIONS:-}"
YAWS="${CC_YAWS:?需要 CC_YAWS（父给定的施法朝向）}"
HOLDOUT="${CC_HOLDOUT:?需要 CC_HOLDOUT（留出段）}"
MAPPED="${CC_MAPPED_JAR:-}"
[[ -x "$BIN" ]] || { echo "找不到预览二进制 $BIN" >&2; exit 1; }
[[ -f "$JAR" ]] || { echo "找不到 client.jar $JAR" >&2; exit 1; }
"$BIN" --help 2>&1 | grep -q -- "--layer" || { echo "$BIN 不支持 --layer（需要本次修改后的 studio-fx-preview）" >&2; exit 1; }
SHA="$(shasum -a 256 "$BIN" | cut -c1-12)"
RENDERS="$OUT/renders/$SHA"
mkdir -p "$RENDERS"
shasum -a 256 "$BIN" > "$RENDERS/binary.sha256"
BUNDLE="$DELIVERY/dist/rune_crystal"
CAM=(--eye 0,3.5,8 --target 0,1.2,0)
grid() { python3 -I -c "import sys; a,b,d=map(int,sys.argv[1:]); print(','.join(f'{k/d:.4f}' for k in range(a*d,b*d+1)))" "$@"; }
THIRD="$(grid 0 106 3)"
LATE_SEEDS="$(grid 28 106 3)"
FINE="$(grid 0 16 12),$(grid 76 104 12)"
EARLY="$(grid 14 38 3)"
render() { # <dir> <args...>
  local d="$1"; shift
  [[ -f "$d/rune_crystal/report.json" ]] && return 0
  "$BIN" "$BUNDLE" --out "$d" --size 2560x1440 --no-video --time night --client-jar "$JAR" "${CAM[@]}" "$@" > "$d.log" 2>&1 \
    || { echo "渲染失败 ${d}（见 ${d}.log）" >&2; exit 1; }
}
echo "== 0 默认输出逐字节不变：按 QA 参考 fov77-0 的参数重渲并比对"
CHK="$RENDERS/default-check"
render "$CHK" --fov 77 --anchor-yaw 0 --ticks 6,30,45,62,78,80,90,94
for f in "$SAMPLES"/fov77-0/rune_crystal/frames/*.png; do
  cmp -s "$f" "$CHK/rune_crystal/frames/$(basename "$f")" || { echo "默认输出与 QA 参考不一致：$(basename "$f")" >&2; exit 1; }
done
if [[ -n "$MAPPED" ]]; then
  mkdir -p "$OUT/evidence"
  for c in net.minecraft.client.player.AbstractClientPlayer net.minecraft.client.renderer.GameRenderer \
           net.minecraft.world.entity.Display net.minecraft.client.multiplayer.ClientLevel; do
    javap -c -p -classpath "$MAPPED" "$c" > "$OUT/evidence/javap-${c##*.}.txt"
  done
  shasum -a 256 "$MAPPED" > "$OUT/evidence/mapped-jar.sha256"
fi
echo "== 1/2 渲染 → $RENDERS"
for yaw in 0 90 -90; do
  render "$RENDERS/all-y$yaw" --fov 77 --anchor-yaw "$yaw" --ticks "$THIRD"
  render "$RENDERS/ent-y$yaw" --fov 77 --anchor-yaw "$yaw" --ticks "$THIRD" --layer entities --entity-states
  render "$RENDERS/par-y$yaw" --fov 77 --anchor-yaw "$yaw" --ticks "$THIRD" --layer particles
done
for s in 1 2 3 4 5; do
  render "$RENDERS/seed$s-y0" --fov 77 --anchor-yaw 0 --ticks "$LATE_SEEDS" --particle-seed "$s"
done
for yaw in 0 90 -90; do
  render "$RENDERS/fine-ent-y$yaw" --fov 77 --anchor-yaw "$yaw" --ticks "$FINE" --layer entities --entity-states
  for f in 70 74 76 78 80; do
    render "$RENDERS/fov$f-ent-y$yaw" --fov "$f" --anchor-yaw "$yaw" --ticks "$EARLY" --layer entities
  done
done
for f in 70 74 76 78 80; do  # 全部层（含 dust 遮挡，与实拍同构）只渲朝向 0
  render "$RENDERS/fov$f-all-y0" --fov "$f" --anchor-yaw 0 --ticks "$EARLY"
done

echo "== 2/2 评估（先开发段，后全量）"
for stage in dev all; do
python3 -I - "$SAMPLES" "$RENDERS" "$OUT/manifest-$stage.json" "$OPTIONS" "$YAWS" "$HOLDOUT" "$stage" <<'PY'
import json, sys
from pathlib import Path
samples, renders, out, options = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3]), sys.argv[4]
yaws = [int(v) for v in sys.argv[5].split(",")]
holdout = set(sys.argv[6].split(","))
stage = sys.argv[7]
runs = [{"name": f"run{i}", "video": str(samples / f"run{i}.mp4"), "pos": str(samples / f"run{i}-pos.json"),
         "start": str(samples / f"run{i}-start.json"), "stop": str(samples / f"run{i}-stop.json"),
         "play": str(samples / f"run{i}-play.txt"), "yaw": y, "holdout": f"run{i}" in holdout,
         "f77cmp": str(samples / f"f77cmp{i}" / "compare.json")} for i, y in enumerate(yaws, 1)]
if stage == "dev":
    runs = [r for r in runs if not r["holdout"]]
doc = {
    "stage": stage, "effect": "rune_crystal", "anchorWorld": [0.5, 81.0, 0.5], "eyeHeight": 1.62,
    "camera": {"eye": [0, 3.5, 8], "target": [0, 1.2, 0]},
    "serverLog": str(samples / "paper.log"), "lumaTxt": str(samples / "luma.txt"),
    "clientOptions": options or None, "yawSource": "父调度给定（CC_YAWS），服务端日志未记录",
    "runs": runs, "renders": str(renders),
}
out.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
PY
python3 -I "$SCRIPTS/crystal-multi.py" all "$OUT/manifest-$stage.json" "$OUT/result-$stage"
done
if [[ -f "$OUT/predictions-holdout.json" ]]; then
  python3 -I "$SCRIPTS/crystal-multi.py" holdout "$OUT/result-all/summary.json" "$OUT/result-all/holdout-check.json"
fi
