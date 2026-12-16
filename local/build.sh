#!/usr/bin/env bash
# Tickstage 本机离线构建入口：把现有源码快照到一个新目录，从快照构建一套版本相配的后端，生成 env.sh 与 manifest.json，
# 再用 agent 自己的探测核对它实际会用的后端路径与 sha256。
#
#   local/build.sh --check                     只查前置条件，不写任何文件
#   local/build.sh --out DIR [--parts LIST] [--jobs N]
#
# --out    构建目录（必填）：必须不存在或为空。所有产物、日志、缓存只写这里。
# 环境变量 STUDIO_LOCAL_M2：Maven 本地仓库（缺省 ~/.m2/repository），前置检查与 mvn -o 用同一个。
# --parts  逗号分隔，默认全部：studio,project,compiler,fx,preview,director,actor-pack,core,ai,bridge,fx-player,paper
#          paper 依赖 core 与 fx-player，会自动加上。未选的部件在 env.sh 里仍指向本目录内不存在的位置，
#          agent 会如实报 unavailable，不会回退到共享 target 里的旧产物。
#
# 只离线（cargo --offline --locked、mvn -o）；不改源码、不写共享 target / node_modules / out 下的已有目录，不跑测试，不联网。
# 不调用 ./studio、combat/core/combat、bridge-core/studio-ai（它们会往共享 target 构建）。
set -euo pipefail

HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
STUDIO="$(dirname -- "$HERE")"
[[ -f "$STUDIO/Cargo.toml" && -d "$STUDIO/agent/src" ]] || { echo "build.sh 必须位于仓库根的 local/ 下（找不到 $STUDIO/Cargo.toml）" >&2; exit 2; }
LIB="$HERE/lib/handoff.mjs"
export STUDIO_LOCAL_SOURCE="$STUDIO"

ALL="studio,project,compiler,fx,preview,director,actor-pack,core,ai,bridge,fx-player,paper"
OUT=""
PARTS="$ALL"
JOBS=""
CHECK=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) OUT="${2:?--out 需要目录}"; shift 2 ;;
    --parts) PARTS="${2:?--parts 需要列表}"; shift 2 ;;
    --jobs) JOBS="${2:?--jobs 需要数字}"; shift 2 ;;
    --check) CHECK=1; shift ;;
    -h|--help) sed -n '2,17p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "未知参数：$1（见 --help）" >&2; exit 2 ;;
  esac
done

for p in ${PARTS//,/ }; do
  [[ ",$ALL," == *",$p,"* ]] || { echo "未知部件：$p（可选 $ALL）" >&2; exit 2; }
done
has() { [[ ",$PARTS," == *",$1,"* ]]; }
if has paper; then has core || PARTS="$PARTS,core"; has fx-player || PARTS="$PARTS,fx-player"; fi

[[ $CHECK == 1 || -n "$OUT" ]] || { echo "缺 --out <新目录>（见 --help）" >&2; exit 2; }
command -v node >/dev/null 2>&1 || { echo '{"ok":false,"failed":["node"],"hint":"安装 Node 24+"}'; exit 1; }

PRE_JSON="$(node "$LIB" preflight "$STUDIO" "$PARTS")" && PRE_OK=1 || PRE_OK=0
if [[ $CHECK == 1 ]]; then
  printf '%s\n' "$PRE_JSON"
  [[ $PRE_OK == 1 ]] && exit 0 || exit 1
fi
if [[ $PRE_OK != 1 ]]; then
  printf '%s\n' "$PRE_JSON"
  echo "前置条件不满足，未开始构建（见上面 failed / checks[].hint）" >&2
  exit 1
fi

[[ "$OUT" == /* ]] || OUT="$PWD/$OUT"
if [[ -e "$OUT" ]]; then
  [[ -d "$OUT" && -z "$(ls -A "$OUT")" ]] || { echo "构建目录 $OUT 已存在且非空：本入口只写新目录" >&2; exit 2; }
else
  mkdir -p "$OUT"
fi
mkdir -p "$OUT/logs" "$OUT/bin" "$OUT/jars"
printf '%s\n' "$PRE_JSON" > "$OUT/preflight.json"

STATUS_FILE="$OUT/build.tsv"
: > "$STATUS_FILE"
log() { printf '[%s] %s\n' "$(date -u +%H:%M:%S)" "$*" >&2; }
step() { # name log-file command...
  local name="$1" logf="$OUT/logs/$2.log"; shift 2
  local t0; t0=$(date +%s)
  log "$name …"
  if "$@" >"$logf" 2>&1; then
    printf '%s\tok\t%s\n' "$name" "$(( $(date +%s) - t0 ))" >> "$STATUS_FILE"
    log "$name 完成（$(( $(date +%s) - t0 )) s）"
  else
    local rc=$?
    printf '%s\tfailed(%s)\t%s\n' "$name" "$rc" "$(( $(date +%s) - t0 ))" >> "$STATUS_FILE"
    log "$name 失败（退出码 $rc），日志 $logf 末尾："
    tail -n 40 "$logf" >&2 || true
    FAILED=1
    return 1
  fi
}
FAILED=0

log "构建目录 $OUT"
step "源码快照" snapshot node "$LIB" snapshot "$STUDIO" "$OUT" || { log "中止：没有可信的源码快照"; exit 1; }
SRC="$OUT/src"
step "STUDIO_ROOT 视图" view node "$LIB" view "$STUDIO" "$OUT" || { log "中止"; exit 1; }

export CARGO_TARGET_DIR="$OUT/cargo-target"
CARGO=(cargo build --offline --locked --release)
[[ -n "$JOBS" ]] && CARGO+=(-j "$JOBS")
copy_bin() { cp "$CARGO_TARGET_DIR/release/$1" "$OUT/bin/$1"; }

if has project; then
  step "cargo tickstage-project" cargo-project "${CARGO[@]}" --manifest-path "$SRC/Cargo.toml" -p tickstage-project --bin tickstage-project && copy_bin tickstage-project || true
fi
if has compiler; then
  step "cargo tickstage-compile" cargo-compiler "${CARGO[@]}" --manifest-path "$SRC/Cargo.toml" -p tickstage-compiler --bin tickstage-compile && copy_bin tickstage-compile || true
fi
if has studio; then
  step "cargo tickstage" cargo-studio "${CARGO[@]}" --manifest-path "$SRC/Cargo.toml" -p studio-cli --bin studio --bin tickstage \
    && copy_bin studio && copy_bin tickstage || true
fi
if has fx; then
  step "cargo studio-fx" cargo-fx "${CARGO[@]}" --manifest-path "$SRC/delivery/packer/Cargo.toml" --bin studio-fx && copy_bin studio-fx || true
fi
if has preview; then
  step "cargo studio-fx-preview" cargo-preview "${CARGO[@]}" --manifest-path "$SRC/delivery/packer/Cargo.toml" --features preview --bin studio-fx-preview && copy_bin studio-fx-preview || true
fi
if has director; then
  step "cargo studio-director" cargo-director "${CARGO[@]}" --manifest-path "$SRC/combat/director/Cargo.toml" --bin studio-director && copy_bin studio-director || true
fi
if has actor-pack; then
  step "cargo studio-actor-pack" cargo-actor-pack "${CARGO[@]}" --manifest-path "$SRC/combat/actor-pack/Cargo.toml" --bin studio-actor-pack && copy_bin studio-actor-pack || true
fi
unset CARGO_TARGET_DIR

MVN=(mvn -o -B -q -DskipTests)
[[ -n "${STUDIO_LOCAL_M2:-}" ]] && MVN+=("-Dmaven.repo.local=$STUDIO_LOCAL_M2")
if has core; then
  step "mvn combat/core" mvn-core "${MVN[@]}" -f "$SRC/combat/core/pom.xml" package \
    && cp "$SRC/combat/core/target/studio-combat-core-1.0.0.jar" "$OUT/jars/" || true
fi
if has ai; then
  step "mvn combat/ai" mvn-ai "${MVN[@]}" -f "$SRC/combat/ai/pom.xml" package \
    && cp "$SRC/combat/ai/target/combat-ai-0.1.0.jar" "$OUT/jars/" || true
fi
if has bridge; then
  step "mvn combat/ai/bridge-core" mvn-bridge "${MVN[@]}" -f "$SRC/combat/ai/bridge-core/pom.xml" package \
    && cp "$SRC/combat/ai/bridge-core/target/combat-ai-bridge-core-0.1.0.jar" "$OUT/jars/" || true
fi
if has fx-player; then
  step "mvn delivery/plugin (StudioFxPlayer)" mvn-fx-player "${MVN[@]}" -f "$SRC/delivery/plugin/pom.xml" package \
    && cp "$SRC/delivery/plugin/target/studio-fx-player-0.1.0.jar" "$OUT/jars/" || true
fi
if has paper; then
  if [[ -f "$OUT/jars/studio-combat-core-1.0.0.jar" && -f "$OUT/jars/studio-fx-player-0.1.0.jar" ]]; then
    step "mvn combat/paper (StudioCombat + StudioAi)" mvn-paper "${MVN[@]}" -f "$SRC/combat/paper/pom.xml" package \
      "-Dcombat.core.jar=$OUT/jars/studio-combat-core-1.0.0.jar" \
      "-Dstudiofx.jar=$OUT/jars/studio-fx-player-0.1.0.jar" \
      "-Dcombat.examples=$SRC/examples/combat" \
      "-Dcombat.ai.dir=$SRC/combat/ai" \
      "-Dpaper.ai.examples=$SRC/examples/combat-paper-ai" \
      "-Dpaper.build.dir=$SRC/combat/paper/target" \
      && cp "$SRC/combat/paper/target/studio-combat-paper-0.1.0.jar" "$OUT/jars/" || true
  else
    printf '%s\tskipped(依赖 core / fx-player 未构建成功)\t0\n' "mvn combat/paper" >> "$STATUS_FILE"
    log "跳过 Paper 插件：core 或 StudioFxPlayer 没有构建成功"
    FAILED=1
  fi
fi

q() { printf "%q" "$1"; }
cat > "$OUT/env.sh" <<EOF
# 由 local/build.sh 生成。用法：source $(q "$OUT/env.sh")
# 全部后端都指向本构建目录；STUDIO_ROOT 是本目录里的源码视图（软链回 studio，agent 的 .cache 写在视图里）。
export STUDIO_LOCAL_BUILD=$(q "$OUT")
export STUDIO_ROOT=$(q "$OUT/root")
export STUDIO_BIN=$(q "$OUT/bin/studio")
export TICKSTAGE_PROJECT_BIN=$(q "$OUT/bin/tickstage-project")
export TICKSTAGE_COMPILE_BIN=$(q "$OUT/bin/tickstage-compile")
export TICKSTAGE_SDK=$(q "$OUT/root/sdk")
export TICKSTAGE_BIN=$(q "$OUT/bin/tickstage")
export STUDIO_FX_BIN=$(q "$OUT/bin/studio-fx")
export STUDIO_FX=$(q "$OUT/bin/studio-fx")
export STUDIO_FX_PREVIEW=$(q "$OUT/bin/studio-fx-preview")
export STUDIO_DIRECTOR_BIN=$(q "$OUT/bin/studio-director")
export STUDIO_ACTOR_PACK_BIN=$(q "$OUT/bin/studio-actor-pack")
export STUDIO_COMBAT_CORE_JAR=$(q "$OUT/jars/studio-combat-core-1.0.0.jar")
export STUDIO_COMBAT_BRIDGE_JAR=$(q "$OUT/jars/combat-ai-bridge-core-0.1.0.jar")
export STUDIO_COMBAT_AI_RUNTIME=$(q "$OUT/jars/studio-combat-paper-0.1.0.jar")
export STUDIO_COMBAT_PAPER_JAR=$(q "$OUT/jars/studio-combat-paper-0.1.0.jar")
export STUDIO_FX_PLAYER_JAR=$(q "$OUT/jars/studio-fx-player-0.1.0.jar")
export STUDIO_SKIP_BUILD=1 COMBAT_SKIP_BUILD=1 STUDIO_AI_SKIP_BUILD=1 PYTHONDONTWRITEBYTECODE=1
EOF

BUILT=""
for p in ${ALL//,/ }; do has "$p" && BUILT="$BUILT,$p"; done
BUILT="${BUILT#,}"
ART_OK=1
node "$LIB" artifacts "$OUT" "$BUILT" "$STUDIO" > "$OUT/artifacts.json" || ART_OK=0
REC_OK=1
node "$LIB" reconcile "$OUT" "$STUDIO" > "$OUT/reconcile.json" || REC_OK=0

{
  echo "构建目录：$OUT"
  echo "步骤："
  awk -F'\t' '{printf "  %-44s %-24s %ss\n", $1, $2, $3}' "$STATUS_FILE"
  echo "产物登记：$([[ $ART_OK == 1 ]] && echo 通过 || echo 未通过) → $OUT/manifest.json"
  echo "agent 实际后端对账：$([[ $REC_OK == 1 ]] && echo 通过 || echo 未通过) → $OUT/reconcile.json"
  echo "使用：source $OUT/env.sh 或 local/agent.sh $OUT cli capabilities；出片命令 $OUT/bin/tickstage"
} >&2

[[ $FAILED == 0 && $ART_OK == 1 && $REC_OK == 1 ]] && exit 0 || exit 1
