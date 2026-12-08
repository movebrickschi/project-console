# 项目控制台

在一个桌面应用里管理本地项目命令、后台服务、日志和 SSH 会话。关掉界面后，守护进程继续托管已经启动的服务和 SSH 会话。

[查看最新版本](https://github.com/movebrickschi/project-console/releases/latest) · [构建与使用](docs/构建与使用.md) · [反馈问题](https://github.com/movebrickschi/project-console/issues)

![项目控制台的运行与日志界面，使用演示数据](docs/images/project-console-demo.png)

## 从源码运行

`v0.1.0` 为源码版。准备好下文列出的环境后，从 Windows x64 的 PowerShell 克隆并启动桌面应用。

```powershell
git clone --branch v0.1.0 https://github.com/movebrickschi/project-console.git
cd project-console
pnpm install --frozen-lockfile
pnpm tauri:dev
```

应用打开后，在「项目」新增一个项目并选择根目录。进入项目详情，添加并启动一条命令，再到「运行」查看状态和日志。

Windows x64 安装包会在完成安装与桌面流程验证后发布。macOS 和 Linux 的安装与桌面流程也仍待验证。

## 功能

- 集中登记本地项目与常用命令，启动和停止服务，并实时查看运行日志。
- 从侧栏「本地」打开交互式终端，使用独立标签栏管理本地会话。
- 登记远程主机并用密码或私钥连接 SSH，在同一工作区切换终端和 SFTP 文件会话。支持查看远端 CPU、内存、网卡和磁盘等指标，以及用 tar.gz 打包上传或下载。
- 重开窗口后接续 SSH 会话并回放已缓冲的输出。

关闭窗口只是收进系统托盘，托盘图标左键点击可重新打开；右键菜单里的「退出（服务继续运行）」只关掉界面，
「退出并停止所有服务」才会有序停止守护进程与它托管的全部进程树。

只想启动、打包或用免安装版，不改代码的话，直接看 [docs/构建与使用.md](docs/构建与使用.md)。

## 架构

```text
project-console (Tauri GUI)  ──IPC──▶  project-console-daemon (sidecar)
  Vue 3 + Pinia + Router                  SQLite / 进程树 / 日志 / 事件
```

| Crate / 目录 | 职责 |
| --- | --- |
| `crates/console-proto` | Rust/TS 共享协议模型、错误码、OS 路径发现 |
| `crates/console-client` | 原生 daemon 客户端：发现、拉起 sidecar、握手、重连、请求关联（不依赖 Tauri / SQLite） |
| `crates/console-daemon` | 常驻守护进程：SQLite、进程管理、日志管道、事件总线 |
| `src-tauri` | Tauri 宿主：managed 客户端、三个命令、事件桥接 |
| `src` | Vue 前端：stores、视图、日志查看器 |

- SQLite 连接与子进程句柄只存在于守护进程；GUI 只通过 IPC 读写。
- 会话凭据（`runtime.json` 中的 token）只存在于 Rust 侧，永不进入 WebView。
- SSH 主机的密码、私钥口令与 sudo 密码保存在操作系统凭据库（Windows Credential Manager / macOS Keychain /
  Linux Secret Service），SQLite 只记录“是否已存”。主机列表一律只回“是否已存”；只有编辑对话框里点
  眼睛图标才会用 `hosts.revealSecret` 按主机和用途单取一条明文回来看。
- SSH 服务器公钥按 trust-on-first-use 记录在 `ssh_known_hosts` 表；指纹变化时拒绝连接并报错。
- SSH 终端数据走事件管道（带序号的 base64 分片），推送丢失由 `ssh.gap` + `ssh.attach`
  从守护进程侧的回放缓冲（每会话约 2 MB）补齐，与日志的 seq/gap/tail 机制同构。
- 数据位置：Windows `%LOCALAPPDATA%\ProjectConsole`，Unix `$XDG_DATA_HOME/project-console`（可用 `PROJECT_CONSOLE_DATA_DIR` 覆盖）。
- 界面动效有统一的时长与曲线约定，也明确写了哪些地方**故意不加**；动 UI 之前先看 [docs/界面动效.md](docs/界面动效.md)。

## 环境要求

- Rust stable（Windows CI 使用 stable 工具链）
- Node.js 22.12+ 与 pnpm 10（`packageManager` 已固定版本）
- Windows 从源码构建需要 Microsoft C++ Build Tools 中的 MSVC 和 Windows SDK，以及 WebView2 运行时。[Tauri Windows 环境要求](https://v2.tauri.app/start/prerequisites/#windows)
- Linux 需要 `webkit2gtk` 和 `libayatana-appindicator` 等 Tauri 依赖。SSH 凭据存储还依赖 `libdbus-1`。

## 开发

```bash
pnpm install --frozen-lockfile
pnpm dev            # 仅前端（浏览器中会显示“桌面宿主不可用”）
pnpm tauri:dev      # 构建 sidecar 后启动完整桌面应用
```

`pnpm tauri:dev` 会先执行 `pnpm sidecar:prepare`：编译 `console-daemon` 并复制为
`src-tauri/binaries/project-console-daemon-<target-triple>`，这是 Tauri `externalBin` 要求的命名。

单独运行守护进程（调试用）：

```bash
cargo run -p console-daemon --bin project-console-daemon
$env:PROJECT_CONSOLE_LOG = "debug"   # 结构化日志级别（GUI 侧同名变量生效）
```

### 免安装（portable）调试运行

> 本节产物**只用于排查**：debug 二进制没开优化，拖窗口时肉眼可见地发飘。日常使用的绿色目录必须
> 从 release 构建出，做法与实测数据见 [docs/构建与使用.md](docs/构建与使用.md#免安装绿色目录)。

debug 构建保留控制台窗口，`tracing` 日志直接打印到终端，适合免安装排查。

```powershell
pnpm build                     # 生成 dist/，供下一步编译进可执行文件
pnpm sidecar:prepare           # 生成 src-tauri/binaries/project-console-daemon-<triple>.exe
cargo build -p project-console --features tauri/custom-protocol
```

`--features tauri/custom-protocol` 不能省略。Tauri 仅凭这个 feature 决定加载 `devUrl` 还是内嵌的
`frontendDist`，与 debug/release 无关；缺少它时可执行文件**不含任何前端产物**，启动后会去连
`devUrl`，于是要么白屏，要么显示恰好占用该端口的其他项目页面。`pnpm tauri:dev` 与
`pnpm tauri:build` 由 CLI 自行处理，只有手工 `cargo build` 需要显式带上。

直接运行 `target\debug\project-console.exe` 即可：GUI 找不到同目录的 sidecar 时会回退到
`src-tauri/binaries/`（该路径在编译期写入，仅本机开发有效）。

要得到可拷走的绿色目录，把两个文件放到同一个文件夹并去掉 target triple 后缀：

```powershell
$out = "$PWD\portable"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item target\debug\project-console.exe $out\
Copy-Item src-tauri\binaries\project-console-daemon-x86_64-pc-windows-msvc.exe `
  "$out\project-console-daemon.exe"

$env:PROJECT_CONSOLE_DATA_DIR = "$out\data"   # 可选：数据与安装版隔离
$env:PROJECT_CONSOLE_LOG = "debug"            # 可选：GUI 侧日志级别
& "$out\project-console.exe"
```

GUI 会自动分离启动同目录的 `project-console-daemon.exe`，随后在数据目录写入
`project-console.db`、`logs/` 与 `runtime/runtime.json`。关闭窗口后守护进程继续运行；
需要彻底停止请在设置页点「关闭守护进程」。

守护进程自身的日志写在数据目录的 `logs/daemon.log`（2 MB 一轮转，共留三代），
sidecar 由 GUI 拉起时 stdio 虽被丢弃，这个文件仍然有。想边跑边看就手动前台启动它：

```powershell
$env:PROJECT_CONSOLE_DATA_DIR = "$PWD\portable\data"
$env:PROJECT_CONSOLE_LOG = "debug"
.\portable\project-console-daemon.exe        # 再启动 GUI，它会连接到这个实例
```

守护进程突然消失时，`daemon.log` 里会有 panic 的位置与调用栈，或每条退出路径各自的收尾行；
被外部杀掉这种自身代码跑不到的情况，则由 `runtime/session.json` 的未收尾标记在下次启动时以 WARN 报出。
怎么对号入座见[构建与使用](docs/构建与使用.md#守护进程自己没了去哪儿看)。

修改 `crates/console-proto` 中的协议模型后，必须重新生成 TypeScript 类型：

```bash
pnpm protocol:generate     # 写入 src/api/generated
pnpm protocol:check        # 校验是否有漂移（cargo test 亦会校验）
```

## 测试

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace        # 单元 + IPC/进程/日志/事件/端到端集成测试
pnpm typecheck                # vue-tsc --noEmit
pnpm test                     # Vitest + happy-dom 视图与 store 测试
pnpm build                    # 生产前端构建
```

要点：

- `cargo test --workspace` 会构建 `project-console-daemon`、`process-fixture` 与 `panic-fixture`
  三个二进制，集成测试依赖它们；单独运行 `cargo test -p console-client` 只会编译 console-daemon 的
  库，用的仍是上次构建的守护进程 exe，所以请先 `cargo build -p console-daemon`。忘了也不会静默测到
  旧二进制：测试会先比对 exe 与 `crates/console-daemon/src` 的时间戳，过期时直接报“binary is older than”。
- 端到端冒烟位于 `crates/console-client/tests/end_to_end.rs`，覆盖：数据持久化、GUI 退出后服务存活、
  GUI 重开后状态恢复、整棵进程树停止、日志按序号恢复、命令删除回收日志目录。
- SSH 端到端位于 `crates/console-client/tests/ssh_end_to_end.rs`：测试内起一个 russh 回显服务器，
  覆盖主机登记（私钥认证，不触碰系统凭据库）、会话建立、终端数据按序推送、`ssh.attach` 回放与关闭。
- 前端测试通过 vitest alias 把 `@tauri-apps/api/*` 换成可编程假宿主（`src/test/harness.ts`），
  无需 WebView 即可断言视图行为。

## 打包

```bash
pnpm tauri:build              # sidecar release 构建 + tauri build
pnpm tauri build --no-bundle  # 只要 release 可执行文件，跳过安装包
pnpm tauri build --debug      # 快速验证打包链路，产物不要日常使用
```

产物包含主程序与同名 sidecar；`bundle.externalBin` 负责把 target-triple 二进制复制到安装目录。
安装包路径、耗时参考、免安装绿色目录的做法见 [docs/构建与使用.md](docs/构建与使用.md#打包)。

## 故障排查

| 现象 | 处理 |
| --- | --- |
| 界面显示“不可用”并提示协议不兼容 | GUI 与 daemon 版本不一致。重新执行 `pnpm sidecar:prepare` 后重启应用。 |
| 界面一直“重连中” | 查看是否存在残留 `runtime.json`（数据目录 `runtime/`）。守护进程未运行时 GUI 会自动拉起 sidecar；若 sidecar 缺失，日志会提示 `daemon sidecar binary was not found`。 |
| 浏览器中打开前端后所有操作报错 | 预期行为：`pnpm dev` 没有桌面宿主，IPC 不可用。请使用 `pnpm tauri:dev`。 |
| 窗口里显示的是别的项目的页面或一片空白 | 该可执行文件是不带 `--features tauri/custom-protocol` 编译的，没有内嵌前端，只会去连 `devUrl`。按「免安装调试运行」重新编译即可。控制台自身的开发端口是 17420，刻意避开 Tauri 默认的 1420，以免与被托管项目的 dev server 抢占。 |
| 需要彻底停止后台服务 | 设置页“关闭守护进程”，会有序停止所有受管进程树。 |
| 日志出现“缺口”提示 | 推送落后或保留策略已清理该区间；查看器会自动按序号补读仍在磁盘上的部分。 |
| 想从零开始 | 关闭守护进程后删除数据目录（`%LOCALAPPDATA%\ProjectConsole` 或 `$XDG_DATA_HOME/project-console`）。 |

## 已知限制

- 设置项“登录时启动守护进程”注册的是控制台本身（`HKCU\...\CurrentVersion\Run`），由它在启动后拉起守护进程，
  这样登录时不会弹出守护进程的控制台窗口。目前只在 Windows 上实现，其它平台勾选后会明确报“暂不支持”。
- 保存日志保留策略会立即清理已有日志并对新运行实例生效；已在运行的实例沿用它启动时的单文件上限，直到该运行结束。
- 运行记录按「每条命令保留 N 条」清理（默认 200），在守护进程启动、运行实例结束和保存设置后各执行一次；
  被删除的记录连同其日志目录一并回收，运行中的实例永远不会被清理掉。
- 桌面窗口级冒烟（真实 WebView 交互）需要手动执行，仓库内的自动化测试覆盖到宿主命令与视图逻辑为止。

## 参与贡献

修改代码前可查看[贡献指南](CONTRIBUTING.md)。涉及安全的报告请通过[私下渠道](SECURITY.md)提交。

项目采用 [MIT 许可证](LICENSE)。第三方依赖适用各自的许可证。
