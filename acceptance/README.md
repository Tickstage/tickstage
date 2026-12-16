# 验收运行器与实机测试台

v1.0 的验收清单以可执行脚本的形式放在 `acceptance/`：A1 到 A6、A8、A12、A13（A7、A9、A10、A11 推迟到第二阶段）。先写验收，实现后补。

## 运行器

```bash
acceptance/run.sh            # 跑全部验收项
acceptance/run.sh A1 A3      # 只跑指定项
acceptance/run.sh --list     # 列出各项与归属单元
ACCEPT_VERBOSE=1 acceptance/run.sh A1   # 同时把检查输出打到终端
```

- 报告：`out/acceptance/report.md` 与 `report.json`，只包含本次选中的项。各项的日志与中间产物在 `out/acceptance/<编号>/`。
- 退出码：全部通过为 0，有失败或未实现为 1，参数错误为 2。
- 每项结果是"通过"、"失败"或"未实现"。未实现也算失败，原因里写明归属单元。
- 规格：`acceptance/specs/<编号>.md`，写清命令、输入、预期输出与归属。脚本协议见 `acceptance/specs/README.md`。归属表在 `acceptance/checks.json`。

A1（回归）已实现：判定逻辑自测、工程清单一致性检查、本地构建、测试用样例（水晶交付包与角色包）、4 个 Cargo 工程的测试与 1 个只编译的 Cargo 工程、5 个 Maven 工程、agent 测试，以及 prism-choir 摘要 `cef5ebfe7646514d`。前置条件同 README「完整构建」一节（Rust、Node.js 24、JDK 21、Maven 3.9、FFmpeg，首次联网准备依赖）。全量约需 10 分钟。

## 实机测试台

实机验收用的测试台由 `acceptance/bench/bench.sh` 提供。它在本机起一套隔离环境：Paper 1.21.11 只监听 `127.0.0.1`、离线模式、平坦世界，由 `mct`（MC Pilot CLI，0.20 或更新）驱动 Fabric 1.21.11 客户端。另需 `jq`、`curl`、`lsof`。规格里引用的接口如下。

```bash
acceptance/bench/bench.sh up                 # 下载并校验 Paper，从源码构建 StudioFxPlayer 与 StudioCombat，起服，客户端进服
acceptance/bench/bench.sh up --plugin X.jar --plugin DIR   # 额外装第三方插件 jar，或把目录内容合并进 plugins/
acceptance/bench/bench.sh scenario prism-choir 7   # 开一局内置战斗，中段与结束各截一张图，结束后强制回收并核对残留
acceptance/bench/bench.sh mct server exec "list"   # 绑定测试台 MCT_HOME 与工程目录的 mct，规格里的 mct 命令都走这里
acceptance/bench/bench.sh mods-probe         # 用额外 Mod 目录加载 Fabric API 并核对客户端的 Mod 列表
acceptance/bench/bench.sh status
acceptance/bench/bench.sh down               # 停服停客户端，核对没有残留测试台的进程
```

`up` 的选项：`--no-build` 复用上次构建的插件，`--no-client` 只起服，`--plugin <jar 或目录>` 额外安装插件（可重复），`--extra-mods <目录>` 让客户端额外加载该目录下的 Mod。

| 位置 | 内容 |
|---|---|
| `out/acceptance/bench/` | mct 工程、服务器目录、插件构建、截图 `screens/`、状态与日志 |
| `acceptance/.cache/paper/` | Paper jar 及其构建号与 sha256 |
| `acceptance/.cache/mods/` | 额外 Mod（如 Fabric API，按发布方给出的哈希校验） |
| `acceptance/.cache/plugins/` | 本机已有的第三方插件 jar |
| `acceptance/.cache/mct-home/` | 独立的 `MCT_HOME`：客户端实例、mct 运行状态、客户端运行时缓存 |

以上目录都被 gitignore，jar、Minecraft 资源和凭据一律不入库。

环境变量：`TICKSTAGE_BENCH_PORT`（服务器起始端口，默认 25591）、`TICKSTAGE_BENCH_WS_PORT`（mct 控制客户端用的 WebSocket 端口起点，默认 25700），被占用时都向上找；`TICKSTAGE_BENCH_CLIENT`（客户端实例名）、`TICKSTAGE_BENCH_ACCOUNT`（离线账号，默认 `TsBench`，`up` 时自动 op）、`TICKSTAGE_PAPER_BUILD`（固定 Paper 构建号）、`TICKSTAGE_BENCH_MCT_HOME`。

### 测试台须满足的要求

- **隔离**：服务器端口和客户端控制端口都只监听回环地址；`MCT_HOME`、服务器目录、端口、进程记录按 worktree 各自独立，多个 worktree 可以同时各起一套。
- **插件**：每次 `up` 都清空服务器的 `plugins/`（含插件数据目录），只装从源码构建的两个 Studio 插件和本次 `--plugin` 指定的内容，上一轮验收项的插件不会带到下一轮。实际装上的 jar 列在 `out/acceptance/bench/plugins.txt`。MythicMobs、ModelEngine、EmberEngine 等 jar 由检查脚本从 `acceptance/.cache/plugins/` 或规格写明的环境变量取得。
- **额外 Mod**：mct 没有给客户端加 JVM 参数的选项，但它启动客户端时会继承环境变量。`--extra-mods` 只在启动客户端那一次设置 `JAVA_TOOL_OPTIONS=-Dfabric.addMods=<目录>`，实例自己的 `mods/` 不变。需要客户端 Mod 的验收（例如 A13 的 EmberEngine 客户端）用这种方式加载。
- **下载校验**：Paper jar 按 Paper API 的 sha256 校验，构建号和哈希随 jar 保存；离线时只用重新校验通过的缓存，否则失败。
- **进程生命周期**：只处理测试台自己启动并记录的进程，不按路径子串搜索进程，不碰其他进程。进程一启动就记录身份，每次发信号前重新核对是同一个进程且属于本实例。`down` 在 `mct down` 失败时继续按记录清理；记录的进程都已退出、端口都没有监听之后才清空记录并返回 0，否则返回非零。`up` 中途失败或被 SIGTERM 中断要自动清理；`up` 被强杀后，单独执行 `down` 也要能清理干净。
- **场景**：`scenario` 在等待超时、截图失败、状态查询失败、强制回收没有确认、残留查询失败时都返回非零；残留要求 `owned` 与 `orphans` 为空、每个会话的实体计数为 0、区块票据已释放。
