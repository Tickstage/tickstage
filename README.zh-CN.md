# Tickstage

[English](README.md) · **简体中文**

用代码制作 Minecraft Java 版特效，模拟战斗，把回放拍成影片。Tickstage 以每秒 20 tick 运行场景和战斗。你可以在本机预览，也可以把特效和战斗部署到 Paper 1.21.11 服务器。

[快速上手](#快速上手) · [TypeScript](#用-typescript-创作) · [桌面编辑器](#桌面编辑器) · [创作特效](#创作特效) · [战斗回放](#战斗回放) · [完整构建](#完整构建) · [MCP](#mcp)

## 快速上手

在 Bash 环境中安装 Rust 1.87 或更新版本。第一条校验命令会下载依赖并编译 CLI，只需要 CPU。生成图片需要支持 wgpu 的 GPU，导出视频还要安装 FFmpeg。

```bash
git clone https://github.com/Tickstage/tickstage.git
cd tickstage
./tickstage validate fixtures/core/showcase.json
./tickstage png fixtures/core/showcase.json --at 50% --out out/showcase.png
./tickstage render fixtures/core/showcase.json --out out/works
```

校验成功时会返回 `"ok": true` 和场景 ID `showcase-altar`。打开 `out/showcase.png` 查看中间帧，或在 `out/works/showcase-altar/` 查看视频、封面、胶片条和渲染报告。安装 Node.js 24 后，运行 `node web/serve.mjs out/works` 即可在本机浏览和比较作品。

## 桌面编辑器

[桌面预览版](desktop) 使用 MyGo 和 Rust 渲染器。目前在 Apple Silicon Mac 上验证过。除快速上手的工具外，还需 Go 1.27.1、Node.js 24 和 macOS 命令行开发工具。启动脚本离线构建，首次运行前请在仓库根目录联网准备依赖。

```bash
go -C desktop/app mod download
cargo build --release --locked --manifest-path desktop/viewd/Cargo.toml --target-dir target
npm ci --prefix agent
node sdk/src/cli.ts build astral-lotus --out out/lotus-preview.json
./desktop/run.sh out/lotus-preview.json
```

不传路径时会打开项目页。也可传入数据项目目录或受信任的 TypeScript 效果脚本。脚本会在本机执行，请先检查来源。编辑器保存会写回源文件，建议先用副本试用。

试试外部修改。转动镜头、选择一个部件，在另一终端从仓库根目录执行下面的命令。花瓣会切换到翡翠配色，当前选择、视角和播放位置保持不变。

```bash
node sdk/src/cli.ts build astral-lotus --variant jade --out out/lotus-preview.json
```

战斗回放和本地打包还需要导演和打包器。若已完成[完整构建](#完整构建)，在启动桌面端前运行 `source out/local/env.sh` 即可在同一终端使用它们。

默认打开作品时，主视口和播放条占据窗口。点「编辑」可查看大纲、属性和动画曲线，点「完成」返回观看。先回项目页再返回同一作品，未保存的修改仍然保留在当前进程里。退出前请保存修改。

可以直接定位到数据项目的变体、机位和时刻，或打开已有的战斗回放。用 `TICKSTAGE_WINDOW=1000x720` 可指定初始窗口尺寸。

```bash
./desktop/run.sh examples/projects/lantern-orbit --variant storm --shot orbit --tick 60
./desktop/run.sh examples/combat/prism-choir.replay.json
```

打开交付目录或其中的 `manifest.json`，即可直接查看资源包和播放文件的实际组合。也可用 `./desktop/run.sh <交付目录> --effect <特效ID> --tick 22` 定位。桌面端只预览画面，游戏音效可用 [studio-audio](audio) 离线试听。

<details>
<summary>让离线预览匹配游戏场景</summary>

在场景 JSON 的 `environment` 中设置 `timeOfDay`（正午 6000、午夜 18000）启用主世界光照和距离雾。`sky` 仍控制天顶颜色。用 `clouds: false` 关闭云层，用 `groundMaterial` 选择 `stone_bricks`、`deepslate_bricks`、`stone` 或 `solid`。方块的 `lightEmission` 范围为 0–15。

预览战斗时，在舞台 JSON 中设置 `"paper": true`，即可查看带名牌、预警和投射物的 Paper 风格画面。设置为 `false` 可保留电影镜头的特效。若服务器使用额外的技能映射，请在 `paperPreview.directory` 下的 `effects/` 中放入同一份 `fx-map.json` 和 `studio-fx-preview --layers-only` 的输出。未提供映射时只显示内置战斗特效。

这些设置只影响预览。比较实机时请保持机位、视场角和时间一致，粒子落点与透明面叠加仍可能有差异。

</details>

### 在 Mac 上双击启动

完成上面的依赖准备后，首次打包前联网缓存导演和打包器的依赖。最后一条命令会离线构建应用，并打印新生成的 `Tickstage.app` 路径。

```bash
cargo fetch --locked --manifest-path combat/director/Cargo.toml
cargo fetch --locked --manifest-path delivery/packer/Cargo.toml
python3 -B desktop/macos/build.py
```

把应用移到方便的位置，双击即可启动。运行时需要本机有 Node.js 24+ 和 Python 3.9+，无需源码仓库、Go、Rust 或 Minecraft。应用使用本机临时签名，未经 Apple 公证。

首次启动会把示例复制到 `~/Library/Application Support/Tickstage/Workspace`。外部 AI 工具可以直接编辑这里的作品，窗口会自动刷新。重新打包或移动应用会保留你的修改。

<details>
<summary>可选的本机预览资源</summary>

基础预览不需要安装或启动 Minecraft。Tickstage 不附带原版资源。缺少贴图时，预览器可用程序生成的粒子图案，无法补齐的物品贴图会显示为紫黑色。

有权获取相应资源的用户可从项目页或观看页选择「⋯ → 准备游戏资源」。先确认使用权，联网查询 1.21.11 的下载大小，再确认下载。首次准备完成后可断网使用。项目自己的资源优先，缓存只供本机预览，不随作品分发。

[资源工具](local/resources) 需要 Python 3.10 或以上版本。运行 `python3 -B -m local.resources status` 可离线查看状态。桌面入口只准备视觉资源。音频工具在缺少音源时可为部分事件生成合成音，报告标为 `builtin-synth`。需要原版声音的便携作品可用 `--no-audio` 只看画面。

</details>

## 创作特效

直接编辑 [JSON 场景](fixtures/core/showcase.json)，或用零依赖的 [TypeScript SDK](sdk/src/index.ts) 编排动画。示例 [星莲机关](examples/effects/astral-lotus.ts) 用层级变换控制两层花瓣错峰开合，让星环独立旋转。

```bash
node sdk/src/cli.ts build astral-lotus --out out/astral-lotus.json
./tickstage render out/astral-lotus.json --strict --out out/works
./tickstage render astral-lotus --out out/lib       # 构建和渲染一步完成
```

从 [最小模板](examples/effects/_template.ts) 开始写自己的特效。脚本拥有完整的 Node.js 权限，请只运行可信代码。运行 `./tickstage help` 查看命令和选项。

## 用 TypeScript 创作

先完成[完整构建](#完整构建)。从仓库根运行下面的命令，每个 `init` 使用新目录。Node 24 直接执行本地源码。只对自己信任的入口使用 `make`，它有当前用户的全部权限。查看别人发来的 v1 统一工程可直接用 `./stage inspect <目录>`，无需执行其代码或安装工程依赖。

```bash
npm ci --prefix sdk
./stage init out/first
./stage make out/first/src/main.ts --repro --view orbit
./stage inspect out/first --targets modelengine --emit

./stage init out/stars
cp examples/author/astrolabe/*.ts out/stars/src/
cp examples/author/astrolabe/views.json out/stars/
./stage make out/stars/src/main.ts --view folio
./stage inspect out/stars --view film

./stage init out/mist
cp examples/author/mist/*.ts out/mist/src/
./stage make out/mist/src/main.ts --repro --check
./stage inspect out/mist --encounter harbour --event warden:return:cast:1 \
  --ticks 0,12,23,24,30,32 --seed 7 --views front,side,top
./stage inspect out/mist --targets studio-combat --emit
```

- **init** 在空目录生成可改的入口、镜头和本地 SDK。直接编辑 `src/main.ts`，从 `#stage` 导入 `project`、`model`、`tile` 或 `scene`。用同步函数生成资产。模型每格 16 单位，旋转用度，时间每秒 20 tick。生成的动画通道使用右手增量，原始 bbmodel 保持其原有约定。
- **make** 冻结数据并默认出图。`--check` 跳过画面，`--repro` 做类型检查和两次独立构建，逐文件核对输出。所有请求成功才切换最新版本。复制结果里的 `project` 目录即可分享纯数据。要改稿请修改源码，保留完整的 `kit/`，不要直接改快照。原有模型放进 `assets/`，用 `models: [{id: 'owl', bbmodel: 'owl.bbmodel'}]` 引用。
- **inspect** 可对指定 `--revision` 重新出图。用 `--against <先前版本ID>` 查看输入和产物差异，加相同镜头和时间点可查看左右对照与差异图。事件格式为 `角色:技能:事件:序号`，序号从 1 开始，时间相对于各版自己的事件。视频使用第一个视角。JSON 的 `report` 指向逐帧证据。外部数据工程的输出保存在主目录下的 `.tickstage/inspect/runs`。
- **交付** 用 `--targets` 预检，补 `--emit` 编译并复核。请逐条审阅被阻断的差异。手写 MM 的 Mobs、Skills、DropTables 和 Items 可放入 `native/` 下同名子目录，重新 make 后用 `--native-mm --emit` 原样复制，也可同时选 `--targets modelengine`。仅核对原生文件字节，不能与自动生成的 MM 在同一请求混用。三条命令均不会部署或开服。

[十二曜机关](examples/author/astrolabe/main.ts)展示像素绘制、骨骼和运镜，[雾港守钟人](examples/author/mist/main.ts)展示模型、特效与战斗共用[时序参数](examples/author/mist/timing.ts)。已有场景可用 `project({id: 'light', fx: {spark: scene(myEffect)}})` 冻结为普通数据。用 `node --test acceptance/code/authoring.test.mjs` 独立复测代码创作流程。

[飞鳐](examples/author/motion/main.ts)用 `arcPath` 按弧长取样，`trail` 和 `follow` 控制拖尾和惯性，`timeline` 让动作、粒子和技能共享命中刻。用 `optimizeModel(model)` 返回的 `model` 和 `stats` 检查直角旋转优化，展示实体数以实际交付为准。[剑阵、闪电与引力场](examples/author/arcana/)和[机械飞龙](examples/author/wyvern/)都附有 `views.json`，请像十二曜示例一样复制。前者可用 `--view swords-film`，后者可用 `--view film`。

- **桌面对照** 运行 `desktop/run.sh out/mist --encounter harbour`，可跟随最新成功版本、固定版本或对比上一版。模型和特效可分别用 `--model keeper` 和 `--fx noon`。独立应用查看遭遇前，先用 `stage inspect` 生成对应版本的回放。
- **实拍对齐** 在预览命令上加 `--align capture.json`，使用 FFmpeg 和 ffprobe。示例 `{"recording":"fight.mp4","anchorMs":850,"markers":[{"name":"hit","tick":24,"ms":2050}]}` 将录像第 850 毫秒关联到指定事件，未选事件时对应第 0 刻。直接传本地 MP4 或 MOV 可估计运动偏差，匹配不可靠时返回 `unresolved`。对齐结果只用于视觉复核。
- **独立技能模型** 参考[联合导出示例](acceptance/code/skill-model.ts)，设置 `targets.mythicMobs["x-model-fx"] = true`，使用 `--targets mythicmobs,modelengine`。先审阅 `mm.model_fx` 近似项。每次起手、释放或显式指定施法者锚点的 cue 都能生成独立载体，播放一个从第 0 刻开始的单次动画。载体固定在触发位置，到期或施法者死亡时回收。中断、转阶段不会提前回收，跟随朝向、骨骼锚点、变速或多段播放会单独报出不支持。

## 统一工程

[示例工程](examples/projects)各有一份 [`tickstage.project.json`](examples/projects/prism-choir/tickstage.project.json)。`models` 和 `fx` 按 ID 注册资产，`combat` 按声明顺序列出状态、技能、怪物、掉落与遭遇文件，`targets` 配置导出目标，`preview` 保存变体、机位和策略。清单路径相对工程根目录，不能越界。可用 [JSON Schema](schemas/v1) 检查字段，或用下面的 CPU 工具一起检查跨文件引用。模拟需要先完成 Maven 依赖准备。

```bash
cargo build --offline -p tickstage-project
target/debug/tickstage-project validate examples/projects/prism-choir
target/debug/tickstage-project describe examples/projects/prism-choir
target/debug/tickstage-project materialize examples/projects/prism-choir --encounter prism-choir --out out/prism.json
combat/core/combat simulate out/prism.json --seed 7 --summary-only
```

`validate <dir> --strict` 将警告视为失败，诊断含源文件和 JSON Pointer。`materialize` 可加 `--variant short-warn`。标准遭遇写入 `--out`，元数据和特效绑定写到标准输出。工程工具只读取脚本，不运行脚本。

### 导入 MythicMobs 配置与导出工程

下面的命令将 [MM 5.13 样例](examples/mythicmobs) 严格导入新工程并校验。再用完整的 Prism Choir 工程生成 StudioCombat 交付包，核对包内文件。请为两次输出分别选用新目录。

```bash
cargo build --locked -p tickstage-compiler -p tickstage-project
compiler=target/debug/tickstage-compile
"$compiler" capabilities
"$compiler" import mythicmobs examples/mythicmobs --out out/lantern --strict
target/debug/tickstage-project validate out/lantern
"$compiler" compile examples/projects/prism-choir --targets studio-combat --out out/prism-dist
"$compiler" verify out/prism-dist
```

`--targets` 接受逗号分隔的目标列表。五个目标分别是 [StudioCombat](acceptance/specs/A3.md)（`studio-combat`）、[原版特效](acceptance/specs/A5.md)（`vanilla-fx`）、[MythicMobs](acceptance/specs/A6.md)（`mythicmobs`）、[ModelEngine](acceptance/specs/A12.md)（`modelengine`）和 [EmberEngine](acceptance/specs/A13.md)（`ember`）。链接中列出了实机依赖和各自的验证范围。MM 导入限于支持的机制，遇到无法表达的配置请先看严格模式诊断。

试运行 `"$compiler" check examples/projects/prism-choir --targets mythicmobs,modelengine` 会返回 `blocked`。这个工程含有需要确认的差异。逐项检查各目标的 `dispositions` 和 `acceptTemplate`，修改工程，或把同意的选项填入具体理由后随 `--accept` 逐条传给 `compile`。保持检查和编译的目标组合一致，MM 生成的模型指令取决于同批导出的模型后端。完整创作与实机验收见 [A8](acceptance/specs/A8.md)。

### 从空工作区创作 Boss

完成[完整构建](#完整构建)后，CLI 和 stdio MCP 使用同一组工具。先查看自带指南，返回的 `create` 和 `apply` 都是完整的工具参数。

```bash
mkdir -p out/ws
local/agent.sh out/local cli project_schema --root out/ws --trace --topic guide
local/agent.sh out/local cli project_create --root out/ws --trace --dir duel --id duel
local/agent.sh out/local cli help project_apply
```

1. 把指南中的 `apply` 对象传给 `project_apply`，或自行设计。CLI 支持 `--json` 和 `--input`。在 `models` 中指定骨骼、带颜色的方块与动画关键帧，每格 16 单位，每秒 20 tick。工具会生成带内嵌贴图的 `models/<id>.bbmodel`。独立特效模型设为 `effectOnly: true`，再登记 `kind: "model"` 和 `play` 片段，技能用 `fx.release` 引用特效 ID。
2. 按需填写 `combat` 的 `skills`、`mobs`（含阶段与决策规则）、`drops`、`statuses` 和 `encounters`。同 ID 的定义在原拆分文件中整条替换，局部改稿可用 `edits` 加 JSON Pointer。工程和战斗校验通过后才写入，`dryRun: true` 仅检查。底层文件工具仍可对已登记战斗定义之外的文件写入草稿。
3. 调用 `project_validate`、`encounter_simulate` 和 `encounter_query`。从技能释放事件选 tick，向 `encounter_direct` 传入 `run`、`mode: "still"`、`tick` 和 `camera`，MCP 会返回 PNG。新工程自带舞台、镜头和自动模型绑定。事件预览使用首个播放片段和基础锚点，复杂时序、骨骼锚点和朝向需核对交付效果。要单看某个场景、可信脚本或动画模型，给 `render` 传 `fx`。
4. 向 `project_balance` 传入 `seeds: [7,8,9]` 和队伍，改稿后把旧报告 ID 作为 `against` 传回，逐种子对比。用 `encounter_diff` 对比同种子的两份回放。先核对 `predictionScope`，只有 StudioCombat 的 core 伤害模式在相同输入下承诺一致性。MythicMobs 模拟只用于估计结构和节奏。
5. 用 `project_compile` 的 `mode: "capabilities"` 查看已接入目标，再用 `mode: "check"` 和 `targets: ["studio-combat"]` 核对降级。仅对同意的项目填写具体理由并传入 `accept`。模式 `compile` 在 `out/deliveries/` 下新建目录并复核，可用 `mode: "verify"` 加返回的 `delivery` 再次检查。全程不启动服务器。

工程校验会单独检查未应用预览覆盖的遭遇，即使预览变体名为 `base`。复现导演输出时先执行 `source out/local/env.sh`，在 `$STUDIO_ROOT` 下用 `reproduce.binary` 逐条执行 `reproduce.commands`，将 `<project>`、`<runDir>`、`<output>` 分别换成工程、回放和输出目录。单次传入的 `accept` 只对当次构建生效。要复用已确认的选择，用 `project_apply` 将其写入清单中对应目标的确认列表。

CLI 和 MCP 都可选加 `--trace`。第一个工作区根目录的 `tickstage.calls.jsonl` 会记录工具名、完整参数和结果 ID，注意保护创作内容。运行 `source out/local/env.sh && KEEP_TEST_WS=1 node --test agent/test/project-authoring.test.ts` 可复跑联测并保留工作区。

## 战斗回放

[Java 战斗引擎](combat/core) 能离线运行 [JSON 遭遇](examples/combat)。先完成下方的 Maven 依赖准备，再运行这两条命令。模拟过程无需 GPU 或游戏服务器。

```bash
combat/core/combat validate examples/combat/prism-choir.encounter.json
combat/core/combat simulate examples/combat/prism-choir.encounter.json --seed 7 --summary-only
```

这个例子中小队在第 1599 tick 获胜，结果摘要为 `cef5ebfe7646514d`。把 `--summary-only` 换成 `--out out/prism.replay.json` 即可保存完整回放。用 [策略配置](examples/ai/runtime) 改变决策，用 [导演层](combat/director) 和 [镜头示例](examples/director) 选择机位、慢放和角色动作。

## 完整构建

只试用特效预览时可以跳过本节。构建全部后端需要 Rust、Node.js 24+、JDK 21、Maven 3.9 和 FFmpeg（含 ffprobe）。配音还需要 Python 3。首次联网时从仓库根目录准备依赖。

```bash
cargo fetch --locked
cargo fetch --locked --manifest-path delivery/packer/Cargo.toml
cargo fetch --locked --manifest-path combat/director/Cargo.toml
cargo fetch --locked --manifest-path combat/actor-pack/Cargo.toml
npm ci --prefix agent
mvn -B -q -DskipTests -f combat/core/pom.xml package
mvn -B -q -DskipTests -f combat/ai/pom.xml package
mvn -B -q -DskipTests -f combat/ai/bridge-core/pom.xml package
mvn -B -q -DskipTests -f delivery/plugin/pom.xml package
mvn -B -q -DskipTests -f combat/paper/pom.xml package -Dstudiofx.jar="$PWD/delivery/plugin/target/studio-fx-player-0.1.0.jar"
```

之后即可离线构建。为每次构建指定新目录。

```bash
local/build.sh --check
local/build.sh --out out/local
local/verify.sh out/local
```

[打包器](delivery/packer) 把支持的特效导出为资源包和 `.fxp.json` 播放文件。客户端加载资源包，服务器使用 [StudioFxPlayer](delivery/plugin) 播放特效、用 [StudioCombat](combat/paper) 运行战斗。两个插件都在 `out/local/jars/`。上线前请在测试服验证效果。

## MCP

[AI 工具](agent/src) 提供 CLI 和 stdio MCP 两种入口。完成上面的构建后，可以列出可用工具，再跑一遍特效导出与战斗模拟。

```bash
mkdir -p out/ws
local/agent.sh out/local cli capabilities --root out/ws
local/e2e.sh out/local out/e2e --no-film
```

在 MCP 客户端中添加以下服务器配置，把仓库和工作区路径替换成本机绝对路径。完整渲染可能需要几分钟，请相应调整请求超时。

```json
{"command": "/abs/path/tickstage/local/agent.sh", "args": ["/abs/path/tickstage/out/local", "mcp", "--root", "/abs/path/workspace"]}
```

### 在桌面上看 AI 改作品

让外部 AI 和桌面端打开同一个项目。假设 MCP 的工作区是仓库下的 `out/ws`，可以先在仓库根目录运行下面的命令。

```bash
local/agent.sh out/local cli create_project --root out/ws --dir glow --example lantern-orbit
./desktop/run.sh out/ws/glow
```

在你常用的 AI 工具里说出想看到的效果。例如可以这样说。

> 把 glow 里的灯笼改成冰蓝色，保留原来的运动。先保存这一步，再让余烬密一些。最后检查场景，渲染第 60 tick。

每次保存一个完整改动，桌面端都会更新画面。你可以继续转动镜头或停在同一时刻观察。短时间内的连续写入可能合并显示。只在外部生成的候选不会自动写回作品。

<details>
<summary>可选实验 · 在限定范围内自动调参</summary>

在上面的工作区使用一个新项目名。[孢子绽放示例](examples/projects/spore-bloom) 为粒子覆盖率、触边和主体遮挡设置了数值目标。本地优化器逐版渲染，只调整[目标文件](examples/projects/spore-bloom/goals/readable.json)允许的参数，无需连接在线模型。

```bash
local/agent.sh out/local cli create_project --root out/ws --dir spores --example spore-bloom
local/agent.sh out/local cli iterate_start --root out/ws --project spores --goal-file goals/readable.json --run-id first
local/agent.sh out/local cli iterate_auto --root out/ws --project spores --run-id first --max-steps 24
local/agent.sh out/local cli iterate_status --root out/ws --project spores --run-id first --since 0
```

在 `out/ws/spores/out/iterations/first/` 查看各轮对照图。得分为零表示采样帧满足指定指标，采用前还需检查其他时刻和变体。外部 AI 可用 `iterate_step` 提议修改，用 `iterate_control` 暂停、恢复或取消。只有 `iterate_apply` 会写回所选参数，传 `--candidate best` 采用最佳候选，传 `--candidate baseline` 还原初始值。 如需扩大复核范围，请调用 `iterate_control` 的 `review` 操作，检查其他变体和采样点之间的整数 tick。

</details>

## 项目状态与贡献

当前为 0.1 源码版，主要在 Apple Silicon 上的 macOS 和 Metal 环境测试。离线预览近似游戏画面，不能代替客户端验收。旧命令 `./studio`、内部包名和文件格式标识保留兼容。仓库不包含游戏客户端、原版素材或本地验收记录。

欢迎提交 [问题](https://github.com/Tickstage/tickstage/issues) 和拉取请求。请附最小复现、执行命令和环境信息。按改动范围运行 `cargo test --workspace`、`npm test --prefix sdk` 或 `npm test --prefix web`。新增示例请使用原创素材。

[角色包](combat/actor-pack)和[音频](audio)测试共用水晶交付样例。首次运行前先从源码生成一次。若已有该样例，直接运行下面两条测试命令即可。

```bash
local/agent.sh out/local run studio-fx build delivery/examples/rune_crystal/rune_crystal.fx.json --out delivery/dist/rune_crystal
cargo test --manifest-path combat/actor-pack/Cargo.toml
python3 -B -m unittest discover -s audio/tests
```

## 许可证

可任选 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 许可证。

Tickstage 是独立社区项目，与 Mojang 或 Microsoft 无隶属关系，也未获其背书。
