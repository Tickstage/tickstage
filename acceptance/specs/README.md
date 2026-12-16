# 验收规格约定

每项一份 `A<n>.md`，由归属单元在实现时把 `acceptance/checks/A<n>.sh` 的占位换成真正的检查。

## 写检查脚本

- 文件名 `acceptance/checks/A<n>.<任意扩展名>`，可执行，从仓库根运行。
- 运行器提供环境变量：`ACCEPT_REPO`（仓库根）、`ACCEPT_WORK`（`out/acceptance/A<n>/`，每次运行前清空）、`ACCEPT_RESULT`（结果文件路径）、`ACCEPT_OUT`。
- 写出 `ACCEPT_RESULT`，JSON：`{"status": "pass"|"fail", "reason": "...", "steps": [...], "evidence": {...}}`。`steps` 每项可含 `name`、`status`、`seconds`、`command`、`log`、`note`、`counts`、`details`，报告会渲染成表格。
- 退出码：通过为 0，失败为非 0 且不等于 3（3 留给未实现）。退出码和 `status` 不一致时运行器判失败。
- 中间产物、截图、日志只写 `ACCEPT_WORK`。
- 超时：运行器对每个检查脚本有总时长上限 `ACCEPT_CHECK_TIMEOUT_MS`（默认 3 小时）。超时后对脚本的进程组先发 SIGTERM、10 秒后 SIGKILL，判失败，不采用脚本写出的结果。检查脚本若把子命令放进独立进程组，要自己处理 SIGTERM 并结束这些进程组（A1 的做法见 `acceptance/lib/steps.mjs` 的 `createRunner`）。
- 结果里的路径写成相对仓库根的形式；运行器汇总报告前也会把仓库根替换成相对路径。可复用 `acceptance/lib/steps.mjs` 的 `relativize` 与 `displayCommand`。

## 规格里的命令

A2 起的大部分命令现在还不存在，规格里写的是验收契约：命令名、输入、输出字段。归属单元可以改名或调整字段，但要在同一次提交里改规格，让规格、脚本、实现三者一致。改动通过标准本身需要维护者同意。

## 实机项

实机项一律用测试台，由 `acceptance/bench/bench.sh` 提供（接口见 `acceptance/README.md`）：本机隔离的 Paper 1.21.11，只监听 127.0.0.1，离线模式，mct 驱动 Fabric 1.21.11 客户端。检查脚本负责 `up` 和 `down`，失败时也要 `down`（用 `trap`）。测试台目前只管理一个客户端；需要多个玩家时扩展 `bench.sh`，用 `TICKSTAGE_BENCH_CLIENT` 和 `TICKSTAGE_BENCH_ACCOUNT` 区分实例名和账号。

中断测试台时，检查脚本要对它发 SIGTERM，或者让它在前台运行后再中断。非交互 shell 里放到后台启动的进程会忽略 SIGINT，用 SIGINT 中断后台的测试台不会触发清理。

## 共用样例

- `examples/combat/prism-choir.encounter.json`，种子 7：离线与 Paper 实测都是第 1599 tick 小队胜，摘要 `cef5ebfe7646514d`（U0 测试台实测，见 `out/acceptance/bench/status.json`）。可作为 A4 的第一个对照样例。
- 统一工程样例在 `examples/projects/<名字>/`，每个目录一份 `tickstage.project.json`（例如 `examples/projects/prism-choir`）。A2 到 A6、A12、A13 默认都用这里的样例。
