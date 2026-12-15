#!/bin/sh
# 复现 out/combat-sound-qa/ 的全部产物：测试、试听板、两条验收成片、三条通用性复核、反例、汇总。
# 用法（任意目录）：sh examples/director/sound/run-qa.sh
# 输入默认取父验收目录，可用环境变量覆盖：ACC_COMBAT、ACC_DIRECTOR。
# 不切换目录、不删除任何东西；重跑时对本工具自己的输出用 --replace 覆盖。
set -eu

S="$(dirname -- "$0")/../../.."
[ -x "$S/combat/sound/bin/studio-combat-sound" ] || { echo "找不到 studio 根目录" >&2; exit 2; }
B="$S/combat/sound/bin/studio-combat-sound"
MAP="$S/examples/director/sound/combat.soundmap.json"
Q="$S/out/combat-sound-qa"
ACC_COMBAT="${ACC_COMBAT:-$S/out/acceptance/combat-01.FyBD1s}"
ACC_DIRECTOR="${ACC_DIRECTOR:-$S/out/acceptance/director-01.1vFN8m}"
mkdir -p "$Q/logs"

step() { printf '== %s\n' "$1" >&2; }

step "测试"
PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s "$S/combat/sound/tests" -v > "$Q/logs/tests.log" 2>&1 \
  || { tail -30 "$Q/logs/tests.log" >&2; exit 1; }
tail -3 "$Q/logs/tests.log" >&2

step "试听板（全部原创音色 + 持续音样例）"
"$B" palette --map "$MAP" --out "$Q/palette" --replace > "$Q/logs/palette.json"

render() {  # render <输出目录名> <回放> <导演报告> <名字>
  step "出片 $1/$4"
  "$B" render --replay "$2" --report "$3" --map "$MAP" --out "$Q/$1" --name "$4" --replace > "$Q/logs/$1.$4.json" \
    || { cat "$Q/logs/$1.$4.json" >&2; exit 1; }
}

# 验收 1：seed7 整场 + 自动导演整片（居中听者）
render party "$ACC_COMBAT/seed7.replay.json" "$ACC_DIRECTOR/party/auto_full.report.json" auto_full
# 验收 2：wipe 回放 + 同归于尽决斗片段（fixed 机位 → 静态听者；时间片 + 0.35 慢放）
render duel "$ACC_COMBAT/wipe.replay.json" "$ACC_DIRECTOR/duel/final-duel.report.json" final-duel
# 通用性：同一工具、同一映射，换片段/换回放/换导演规则，零代码改动
render generality "$ACC_COMBAT/seed7.replay.json" "$ACC_DIRECTOR/party/pc_slice_slowmo.report.json" pc_slice_slowmo
render generality "$ACC_COMBAT/wipe.replay.json" "$ACC_DIRECTOR/wipe/wipe342.report.json" wipe342
render generality "$S/examples/combat/bramble-gate.replay.json" "$S/out/director-demo/bramble-gate/auto_full.report.json" bramble-gate
# 新版导演层（TimeMap 补端点帧）的同一段决斗：父验收之后的并行产物，存在时才跑
CQ="$S/out/camera-qa/wipe-duel/final-duel.report.json"
if [ -f "$CQ" ]; then
  step "出片 generality/final-duel-endpoint（新版导演报告）"
  "$B" render --replay "$ACC_COMBAT/wipe.replay.json" --report "$CQ" --map "$MAP" --out "$Q/generality" --name final-duel-endpoint --replace \
    > "$Q/logs/generality.final-duel-endpoint.json" || { cat "$Q/logs/generality.final-duel-endpoint.json" >&2; exit 1; }
fi

step "可复现：duel 同输入重出一遍，WAV/MP4/cues 逐字节比对"
render repeat "$ACC_COMBAT/wipe.replay.json" "$ACC_DIRECTOR/duel/final-duel.report.json" final-duel
PYTHONDONTWRITEBYTECODE=1 python3 - "$Q" > "$Q/logs/repeat.json" <<'PY'
import hashlib, json, os, sys
q = sys.argv[1]
def h(p):
    with open(p, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()
res = {k: {"first": h(os.path.join(q, "duel", "final-duel" + k)), "repeat": h(os.path.join(q, "repeat", "final-duel" + k))}
       for k in (".wav", ".mp4", ".cues.json")}
for v in res.values():
    v["identical"] = v["first"] == v["repeat"]
res["ok"] = all(v["identical"] for v in res.values() if isinstance(v, dict))
print(json.dumps(res, indent=1))
sys.exit(0 if res["ok"] else 1)
PY

step "反例：回放与报告不对应必须早失败"
if "$B" check --replay "$ACC_COMBAT/wipe.replay.json" --report "$ACC_DIRECTOR/party/auto_full.report.json" --map "$MAP" \
     > "$Q/logs/negative.mismatch.json"; then
  echo "反例没有失败" >&2; exit 1
fi

step "汇总"
PYTHONDONTWRITEBYTECODE=1 python3 "$S/examples/director/sound/summarize.py" "$Q" > "$Q/SUMMARY.md"
cat "$Q/SUMMARY.md"
