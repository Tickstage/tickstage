# Tickstage

[English](README.md) · **简体中文**

用代码制作 Minecraft Java 版特效，模拟战斗，把回放拍成影片。Tickstage 以每秒 20 tick 运行场景和战斗。你可以在本机预览，也可以把特效和战斗部署到 Paper 1.21.11 服务器。

[快速上手](#快速上手) · [创作特效](#创作特效) · [战斗回放](#战斗回放) · [完整构建](#完整构建) · [MCP](#mcp)

## 快速上手

在 Bash 环境中安装 Rust 1.87 或更新版本。第一条校验命令会下载依赖并编译 CLI，只需要 CPU。生成图片需要支持 wgpu 的 GPU，导出视频还要安装 FFmpeg。

```bash
git clone https://github.com/kzheart/tickstage.git
cd tickstage
./tickstage validate fixtures/core/showcase.json
./tickstage png fixtures/core/showcase.json --at 50% --out out/showcase.png
./tickstage render fixtures/core/showcase.json --out out/works
```

校验成功时会返回 `"ok": true` 和场景 ID `showcase-altar`。打开 `out/showcase.png` 查看中间帧，或在 `out/works/showcase-altar/` 查看视频、封面、胶片条和渲染报告。安装 Node.js 24 后，运行 `node web/serve.mjs out/works` 即可在本机浏览和比较作品。

## 创作特效

直接编辑 [JSON 场景](fixtures/core/showcase.json)，或用零依赖的 [TypeScript SDK](sdk/src/index.ts) 编排动画。示例 [星莲机关](examples/effects/astral-lotus.ts) 用层级变换控制两层花瓣错峰开合，让星环独立旋转。

```bash
node sdk/src/cli.ts build astral-lotus --out out/astral-lotus.json
./tickstage render out/astral-lotus.json --strict --out out/works
./tickstage render astral-lotus --out out/lib       # 构建和渲染一步完成
```

从 [最小模板](examples/effects/_template.ts) 开始写自己的特效。脚本拥有完整的 Node.js 权限，请只运行可信代码。运行 `./tickstage help` 查看命令和选项。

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

## 项目状态与贡献

当前为 0.1 源码版，主要在 Apple Silicon 上的 macOS 和 Metal 环境测试。离线预览近似游戏画面，不能代替客户端验收。旧命令 `./studio`、内部包名和文件格式标识保留兼容。仓库不包含游戏客户端、原版素材或本地验收记录。

欢迎提交 [问题](https://github.com/kzheart/tickstage/issues) 和拉取请求。请附最小复现、执行命令和环境信息。按改动范围运行 `cargo test --workspace`、`npm test --prefix sdk` 或 `npm test --prefix web`。新增示例请使用原创素材。

## 许可证

可任选 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 许可证。

Tickstage 是独立社区项目，与 Mojang 或 Microsoft 无隶属关系，也未获其背书。
