#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
DELIVERY="$(pwd)"
FX="${CARGO_TARGET_DIR:-$DELIVERY/../target}/release/studio-fx"

VANILLA=()
[[ -n "${STUDIO_FX_CLIENT_JAR:-}" ]] && VANILLA+=(--client-jar "$STUDIO_FX_CLIENT_JAR")
[[ -n "${STUDIO_FX_VANILLA_SOUNDS:-}" ]] && VANILLA+=(--vanilla-sounds "$STUDIO_FX_VANILLA_SOUNDS")

echo "== 1/5 打包器测试"
cargo test --offline --quiet --locked -p studio-delivery
cargo build --offline --quiet --release --locked -p studio-delivery

echo "== 2/5 构建示例 rune_crystal"
mkdir -p dist
"$FX" build examples/rune_crystal/rune_crystal.fx.json --out dist/rune_crystal ${VANILLA[@]+"${VANILLA[@]}"} > dist/rune_crystal.build.json
cat dist/rune_crystal.build.json

echo "== 3/5 独立校验交付目录"
"$FX" verify dist/rune_crystal ${VANILLA[@]+"${VANILLA[@]}"} > dist/rune_crystal.verify.json
python3 -I -c 'import json,sys; v=json.load(open(sys.argv[1])); print("verify ok =", v["ok"], "| 原版核对:", v["summary"]["vanillaCheck"]); sys.exit(0 if v["ok"] else 1)' dist/rune_crystal.verify.json

echo "== 4/5 插件测试与打包（Java 21）"
(cd plugin && mvn -o -q -Dstudiofx.delivery="$DELIVERY" package)

echo "== 5/5 汇总"
mkdir -p dist/plugin
cp plugin/target/studio-fx-player-0.1.0.jar dist/plugin/
(cd dist/plugin && shasum -a 256 studio-fx-player-0.1.0.jar > studio-fx-player-0.1.0.jar.sha256)
mkdir -p dist/server-layout/plugins/StudioFxPlayer/effects
cp dist/plugin/studio-fx-player-0.1.0.jar dist/server-layout/plugins/
cp dist/rune_crystal/effects/*.fxp.json dist/server-layout/plugins/StudioFxPlayer/effects/
SHA1=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["resourcePack"]["sha1"])' dist/rune_crystal/manifest.json)
cat > dist/server-layout/plugins/StudioFxPlayer/config.yml <<YML
allow-version-mismatch: false
resource-pack:
  sha1: "$SHA1"
  enforce-match: true
  send-on-join: false
  url: ""
  required: false
  prompt: ""
limits:
  max-instances: 128
  max-per-caster: 8
stop-on-caster-death: true
follow:
  teleport-duration: 2
YML
echo "资源包 SHA-1: $SHA1"
echo "完成：$DELIVERY/dist"
