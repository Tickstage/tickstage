---
name: tickstage-ui
description: 编写、检查、打包和本地热更 TickStage 的 .tick 界面、组件、HUD、规则与字体。
---

从仓库根目录执行。通用组件看 `examples/content/ui-kit/src`，动态主题、SVG 和 HUD 看 `examples/content/showcase/src`。

```sh
p=examples/content/ui-kit
node agent/src/cli.ts content_schema --topic guide
node agent/src/cli.ts content_check --project "$p"
node agent/src/cli.ts content_inspect --project "$p" --screen kitchen
node agent/src/cli.ts content_preview --project "$p" --screen kitchen
node agent/src/cli.ts content_build --project "$p"
node agent/src/cli.ts content_bundle --project "$p"
```

- 在 `src/screens/*.tick` 写单根 `<Screen id="kitchen" provider="library" modal>`，用 `<script setup lang="ts">` 导入 `../components/*.tick`。组件给稳定 id，用 `defineProps` 传标量、`<slot/>` 放调用方内容。脚本只用静态支持的 `ref`、`computed` 和 `useAction`。
- 用 `<style scoped>` 写 px 尺寸、定位或 flex。用 `:class="{ dusk: warm }"`、`:style="{ color: accent, fontWeight: warm ? 600 : 700 }"` 切换主题。长列表用 `<ScrollList virtual row-height="17">`，直接子项写 `v-for` 和唯一 `:key`。
- 叶节点可加 `motion="enter clipX 0 1 0 440"`。图标用 `<Svg width="10" height="10"><path d="M1 5L4 8L9 2" fill="none" stroke="#FFFFFF"/></Svg>`。查 `content_schema --topic motion` 或 `--topic svg`。
- 在 `src/rules/library.ts` 从 `#stage` 导入并默认导出 `defineRules({id:'library',state:{entries:['Inbox']},rules:[]})`。provider 对齐规则 id。服务端动作在规则中校验，查 `content_schema --topic rules`。
- `font-weight` 支持 100–900，步长 100，normal 为 400，bold 为 700。生成字体包后启用资源包，CSS 使用 `font-family:"kit:sans"`。仅对可信字体使用输出的 `-Dtickstage.fontSha256=...` 客户端启动参数。

```sh
node agent/src/cli.ts content_font_pack --out out/kit-font --family kit:sans --regular Regular.ttf --medium Medium.ttf --semibold SemiBold.ttf --bold Bold.ttf
```

本地 Paper 的 TickstageLink 配置设 `dev.hotReloadPort: 18765` 和可选的 `dev.hotReloadToken`（均写在 YAML 的 dev 节下），启动后运行下列命令。未设令牌时省略最后一项。端口 0 关闭服务。使用独立测试目录，同名文件会被覆盖。

```sh
node agent/src/content-dev.ts --project "$p" --push "$PAPER/plugins/TickstageLink" --reload-url http://127.0.0.1:18765/reload --reload-token "$TOKEN"
```

使用 `--push` 或 `--reload-url` 时默认跳过离线 PNG 和 delta.json。加 `--preview` 恢复预览和增量文件，多屏项目用 `--screen <id>` 指定界面，`--state-file` 也会启用预览。

检查每行 JSON 的 `ok`、`pushed`、`reloaded`、`timingMs`。也可手动 `/tlink reload`。在客户端确认界面、HUD 和交互，离线预览无法验证实际字体或同步。

插件在 Paper 主线程通过 ServicesManager 获取 `LinkContentService`。外部 provider 先 `register(owner,id,provider)`，再 `registerModule(owner,namespace,bundlePath,Set.of())`，传入 `dist/bundle` 和清单中的 namespace。异步检查 `ReloadResult.success()`，用 `open(player,id)`、`showHud(player,id)`、`refresh(player)`。同一 owner 重新注册可替换，`unregisterModule(owner,namespace)` 会连同依赖它的模块一起卸载。

### 世界道具与时间线

- 在 `src/props.ts` 从 `#stage` 导入 `defineProps`，写 `export default defineProps([{id:'lamp',world:'world',x:2,y:65,z:2,model:'lamp',clip:'idle',interactTag:'inspect'}])`。也可只写根目录 `props.json` 数组。模型放在 `assets/blueprints/`，省略扩展名。道具 id 唯一，clip 可省略，yaw 默认 0，scale 默认 1（0.05–32）。
- `interactTag` 开启骨骼射线点击，maxDistance 默认 6（0–32，0 关闭）。在 rules 数组加 `{on:'model',id:'inspect',actions:[{op:'timeline.play',id:'glow'}]}`。id 匹配标签，事件可读 action、instanceId 和 interactTag。
- 在 `src/timelines/glow.ts` 从 `#stage` 导入 `defineTimeline`。示例见 `showcase/src/timelines/crystal.ts`。HUD 的 value 指向本项目 HUD。残影与过渡可用 actor 指定角色，默认作用于 caster，也可用 anchor 指向 target。颜色支持 #RRGGBB、#AARRGGBB 或整数。查 `content_schema --topic timelines` 和 `--topic props`。
- 参考 `showcase/src/timelines/arrival.ts`。每条时间轴最多 16 个 `actors`，写 `{id,model,clip:'idle',scale:1,offset:[0,0,0],yaw:0}`，挂接用 `attachTo,attachOffset`。连线和残影自动创建锚点，也可设 `anchored:true`。
- `actor_move` 的 value 填角色名，frames 写 2–64 个递增的 `{tick,x,y,z,yaw,scale?,ease?}`，坐标相对起点或父角色。切动作写 `{kind:'actor_anim',value:'bow',clip:'idle',loop:true,fade:2}`。
- ribbon 默认 `ARC_SLASH`，可设 radius、startAngle、endAngle。沿路径用 `PATH_POINTS` 和 points。连线用 `ANCHOR_LINK`，fromActor/toActor 填 caster、target 或角色名，可设 fromSocket、toSocket、pulseSpeed、arcLift。共用 widthStart、widthEnd、tintArgb、endTintArgb、additive、length、fade。
- `{kind:'hud_value',value:'harborCharge',from:0,to:1,length:36,ease:'smooth'}` 临时覆盖同名 player 源，停止后恢复，ease 默认 linear。衣柜条目可填 equipTimeline、unequipTimeline，`portals/*.json` 可填 enterTimeline，均引用项目时间轴。

```ts
export default defineTimeline({id:'glow',duration:60,tracks:[
  {kind:'hud',value:'hint'},
  {kind:'decal',shape:'SIGIL',radius:2,tintArgb:'#80FFF0AA'},
  {kind:'afterimage',count:4,length:12,strength:1},
  {kind:'model_transition',at:20,value:'ASSEMBLE',length:20,count:32,upward:0.1,spread:1},
  {kind:'hud_hide',at:50,value:'hint'}
]});
```
