#!/usr/bin/env bash
set -euo pipefail

HERE="$(dirname -- "${BASH_SOURCE[0]}")"
[[ "$HERE" == /* ]] || HERE="$PWD/$HERE"
STUDIO="$(dirname -- "$HERE")"
[[ -f "$STUDIO/Cargo.toml" && -d "$STUDIO/agent/src" ]] || { echo "build.sh 必须位于仓库根的 local/ 下（找不到 $STUDIO/Cargo.toml）" >&2; exit 2; }
LIB="$HERE/lib/handoff.mjs"
export STUDIO_LOCAL_SOURCE="$STUDIO"

ALL="studio,project,compiler,fx,preview,director,actor-pack,core,ai,fx-player,paper"
OUT=""
PARTS="${ALL%,paper}"
JOBS=""
CHECK=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) OUT="${2:?--out 需要目录}"; shift 2 ;;
    --parts) PARTS="${2:?--parts 需要列表}"; shift 2 ;;
    --jobs) JOBS="${2:?--jobs 需要数字}"; shift 2 ;;
    --check) CHECK=1; shift ;;
    --all) PARTS="$ALL"; shift ;;
    -h|--help) echo "local/build.sh --out DIR [--all | --parts $ALL] [--jobs N] [--check]"; exit 0 ;;
    *) echo "未知参数：$1（见 --help）" >&2; exit 2 ;;
  esac
done

for p in ${PARTS//,/ }; do
  [[ ",$ALL," == *",$p,"* ]] || { echo "未知部件：$p（可选 $ALL）" >&2; exit 2; }
done
has() { [[ ",$PARTS," == *",$1,"* ]]; }
if has paper; then PARTS="$PARTS,ai,fx-player"; fi
if has ai; then PARTS="$PARTS,core"; fi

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
step() {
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
bins=()
packages=()
add_bin() {
  if has "$1"; then
    packages+=(-p "$2")
    bins+=("$3")
  fi
}
add_bin studio studio-cli studio
if has studio; then bins+=(tickstage); fi
add_bin project tickstage-project tickstage-project
add_bin compiler tickstage-compiler tickstage-compile
add_bin fx studio-delivery studio-fx
add_bin preview studio-delivery studio-fx-preview
add_bin director studio-director studio-director
add_bin actor-pack studio-actor-pack studio-actor-pack
if [[ ${#bins[@]} -gt 0 ]]; then
  if has preview; then CARGO+=(--features studio-delivery/preview); fi
  for bin in "${bins[@]}"; do CARGO+=(--bin "$bin"); done
  step "Cargo" cargo "${CARGO[@]}" --manifest-path "$SRC/Cargo.toml" "${packages[@]}"
  for bin in "${bins[@]}"; do cp "$CARGO_TARGET_DIR/release/$bin" "$OUT/bin/"; done
fi
unset CARGO_TARGET_DIR

MVN=(mvn -o -B -q -DskipTests)
[[ -n "${STUDIO_LOCAL_M2:-}" ]] && MVN+=("-Dmaven.repo.local=$STUDIO_LOCAL_M2")
modules=()
jars=()
add_jar() {
  if has "$1"; then
    modules+=(":$2")
    jars+=("$SRC/$3/target/$2-$4.jar")
  fi
}
add_jar core studio-combat-core combat/core 1.0.0
add_jar ai combat-ai combat/ai 0.1.0
add_jar fx-player studio-fx-player delivery/plugin 0.1.0
add_jar paper studio-combat-paper combat/paper 0.1.0
if [[ ${#modules[@]} -gt 0 ]]; then
  step "Maven" maven "${MVN[@]}" -f "$SRC/combat/pom.xml" -pl "$(IFS=,; echo "${modules[*]}")" -am package
  cp "${jars[@]}" "$OUT/jars/"
fi

q() { printf "%q" "$1"; }
cat > "$OUT/env.sh" <<EOF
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
export STUDIO_COMBAT_AI_RUNTIME=$(q "$OUT/jars/combat-ai-0.1.0.jar")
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
  echo "使用：source $OUT/env.sh 或 local/agent.sh $OUT cli tools；出片命令 $OUT/bin/tickstage"
} >&2

[[ $FAILED == 0 && $ART_OK == 1 && $REC_OK == 1 ]] && exit 0 || exit 1
