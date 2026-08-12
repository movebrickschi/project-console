# 项目控制台设计文档

## 1. 设计概述

系统采用“薄 GUI + 权威守护进程”模型。Tauri GUI 仅负责显示和用户意图采集；独立的 Rust sidecar `project-console-daemon` 负责 SQLite、进程树、运行状态、日志和业务校验。

```text
┌──────────────────────────────────────────────┐
│ project-console (Tauri 2)                    │
│  Vue 3 + Router + Pinia                      │
│       │ invoke / listen                      │
│  Rust GUI backend                            │
│       │ typed IPC client + reconnect         │
└───────┼──────────────────────────────────────┘
        │ Named Pipe (Windows) / UDS (Unix)
        │ NDJSON request / response / notify
┌───────▼──────────────────────────────────────┐
│ project-console-daemon (Rust sidecar)        │
│  handshake │ RPC router │ event hub          │
│  services  │ process manager │ log manager   │
│  repositories / migrations                   │
│       │                 │                    │
│    SQLite            child process trees     │
└──────────────────────────────────────────────┘
```

核心不变量：

- SQLite 连接只存在于 daemon。
- 子进程句柄、Job Object/进程组只存在于 daemon。
- GUI 中的状态是缓存；daemon 的快照是权威状态。
- IPC 断线不影响 daemon 与已托管运行实例。

## 2. 工程结构

```text
project-console/
├─ .kiro/specs/project-console/
├─ Cargo.toml                     # Rust workspace
├─ package.json                   # 前端脚本与固定版本依赖
├─ pnpm-lock.yaml
├─ index.html
├─ vite.config.ts
├─ tsconfig.json
├─ src/                           # Vue 3 前端
│  ├─ api/
│  ├─ components/
│  ├─ stores/
│  ├─ views/
│  └─ styles/
├─ crates/
│  ├─ console-proto/              # Rust/TS 共享协议模型与 OS 路径发现
│  ├─ console-client/             # 原生 daemon 客户端（无 Tauri/无 SQLite）
│  └─ console-daemon/             # 常驻守护进程
├─ src-tauri/                     # Tauri GUI Rust backend
│  ├─ capabilities/
│  ├─ src/
│  ├─ binaries/                   # 构建时复制的 target-triple sidecar
│  ├─ build.rs
│  └─ tauri.conf.json
└─ scripts/
   └─ prepare-sidecar.mjs         # 构建并复制 sidecar
```

## 3. 技术决策

### 3.1 Rust 异步与错误处理

- `tokio`：IPC、进程、定时器、信号和后台任务。
- `serde` / `serde_json`：协议与 JSON 字段。
- `thiserror`：领域/基础设施错误；边界处转换为协议错误。
- `tracing` + `tracing-subscriber`：结构化日志。
- `uuid`：实体和运行 ID。
- `time`：UTC 时间序列化。
- `rusqlite`（bundled）：避免依赖系统 SQLite。

同步 SQLite 操作通过专属存储执行器或 `spawn_blocking` 串行进入，避免阻塞 Tokio runtime；业务事务保持短小。daemon 是唯一写入者，但仍启用 WAL 以改善内部读写行为和诊断工具兼容性。

### 3.2 前端

- Vue 3 Composition API + `<script setup lang="ts">`。
- Vue Router 管理项目、详情和设置路由。
- Pinia 管理连接状态、项目缓存、运行快照及用户界面偏好。
- 前端只调用 Tauri commands，不自行打开 Named Pipe。
- 日志高频通知通过批处理进入虚拟列表，避免每行触发全局响应式更新。
- `src/api/client.ts` 是唯一 RPC 出口（`daemon_call`），错误统一归一化为 `{code, message, field?}`；`src/api/events.ts` 是唯一 `daemon-event`/`daemon-status` 监听点。
- 连接 store 维护 `sessionEpoch`：每次新会话或收到 `events.dropped` 时自增，其他 store 监听它重新拉取权威快照，不依赖事件连续性。
- 主题：daemon 持久化偏好，UI store 解析为 `data-theme=light|dark`；`system` 时跟随 `prefers-color-scheme`。
- 动效：时长与缓动统一由 `src/styles/tokens.css` 的 `--duration-*` / `--ease-*` 提供，进场慢于退场，`prefers-reduced-motion` 全局关闭；具体用在哪里、哪些地方故意不加见 [docs/界面动效.md](../../../docs/界面动效.md)。
- 侧栏是可折叠、可拖宽的抽屉：折叠态与宽度由 `stores/sidebar.ts` 持有并写入 localStorage（纯窗口布局偏好，不进 daemon 设置）。
- 测试：Vitest + happy-dom + `@vue/test-utils`；通过 vitest alias 把 `@tauri-apps/api/core|event` 换成可编程假宿主（`src/test/harness.ts`），视图与 store 可在无 WebView 环境下断言。

### 3.3 IPC

- Windows：Tokio Named Pipe；端点名称含当前用户稳定散列。
- Unix：应用 runtime 目录中的 Unix Domain Socket，权限 `0600`。
- 帧格式：UTF-8 NDJSON；每帧最大 1 MiB，日志通知按批次发送。
- 每个连接分离 reader、writer 和有界 outbound channel。

请求：

```json
{"jsonrpc":"2.0","id":"01...","method":"projects.list","params":{}}
```

响应：

```json
{"jsonrpc":"2.0","id":"01...","result":{"items":[]}}
```

错误：

```json
{"jsonrpc":"2.0","id":"01...","error":{"code":-32602,"message":"Invalid params","data":{"field":"path"}}}
```

通知：

```json
{"jsonrpc":"2.0","method":"event","params":{"topic":"runs","type":"run.status_changed","occurredAt":"...","payload":{}}}
```

首条调用必须为 `system.hello`，包含 `protocolVersion`、`clientVersion` 和 runtime 文件中的 bearer token。握手成功前只接受 `system.hello` 和有限的健康检查。

稳定错误类别：标准 JSON-RPC 错误、`UNAUTHENTICATED`、`INCOMPATIBLE_PROTOCOL`、`NOT_FOUND`、`CONFLICT`、`VALIDATION`、`PROCESS_FAILURE`、`STORAGE_FAILURE`、`INTERNAL`。

### 3.4 守护进程发现与单实例

应用数据布局（Windows 示例）：

```text
%LOCALAPPDATA%/ProjectConsole/
├─ project-console.db
├─ daemon.lock
├─ runtime.json
└─ logs/
```

`runtime.json` 通过临时文件 + rename 原子发布：

```json
{
  "schemaVersion": 1,
  "protocolVersion": 1,
  "pid": 1234,
  "endpoint": "...",
  "token": "256-bit random base64url",
  "startedAt": "..."
}
```

启动顺序：获取 OS 文件锁 → 迁移数据库 → 创建 IPC listener → 原子发布 runtime 文件 → 接受连接。第二实例锁定失败时探测已有实例；可用则退出 0，不可用则仅在确认 PID 已不存在后清理陈旧 runtime 文件并重试。

单次 accept 失败按瞬时故障处理：记录告警后以 50 ms 起步、2 s 封顶的指数退避重试，已建立的连接和受管进程不受影响；连续 8 次失败才判定端点不可用并退出，交由 GUI 重新拉起。退避期间收到 shutdown 立即返回，不拖慢有序退出。

daemon 由 GUI 分离启动时 stdio 被丢弃，因此 tracing 输出同时写入日志目录下的 `daemon.log`：单文件上限 2 MiB，连同 `.1`、`.2` 两代共保留 3 个文件，轮转在整条记录之前判定以免把一条事件切到两个文件。日志目录不可写时退化为仅 stdout，并记一条告警，不影响 daemon 启动。

daemon 消失有三种量级，各自对应一份现场：能记日志的、只来得及展开 panic 的、以及自身代码一行都跑不到的。

- **panic**：进程启动时安装 panic hook，把 payload、`file:line:column`、线程名与强制捕获的 backtrace 一并写入 `daemon.log` 后再交回原 hook。backtrace 强制捕获而非依赖 `RUST_BACKTRACE`——只复现一次的崩溃不值得因为环境变量没设而丢掉现场。
- **退出路径**：入口处的每条 return 都留一行日志（启动版本与 pid、已在运行、启动失败、有序退出、带错误停止），因此日志里没有收尾行的消失，才是进程真的没来得及说话。
- **被外部杀死 / 断电**：运行期在 runtime 目录维护 `session.json` 标记（`schemaVersion`/`pid`/`daemonVersion`/`startedAt`/`lastSeenAt`，正常收尾时补 `endedAt` 与 `endReason`），每 60 秒心跳刷新一次 `lastSeenAt`。下次启动读到未收尾的标记即以 WARN 报告上一进程的 pid、版本、启动时刻与最后存活时刻，把死亡时间卡在 60 秒内。标记经临时文件改名落盘，写入失败只告警一次，不阻断启动；损坏的标记按不存在处理。

GUI 首先读取 runtime 文件并连接；失败后通过 Tauri shell sidecar API 启动 daemon。启动是幂等的，GUI 轮询就绪状态。GUI 进程退出时不向 daemon 发送 shutdown。仅设置/诊断页的显式“停止守护进程”操作可请求关闭，并要求当前无运行实例或用户确认。

## 4. 模块设计

### 4.1 `console-proto`

包含：

- `RequestId`、request/response/error envelope。
- 所有方法 params/result DTO。
- Project、Command、Run、LogEntry、Settings DTO。
- topic 与 event payload。
- 协议版本、错误码、帧限制常量。
- 使用 `ts-rs` 导出 TypeScript 声明到 `src/api/generated/`。

协议 crate 不依赖数据库、Tauri 或 OS 进程 API。

### 4.2 daemon RPC 层

结构：`transport -> authenticated session -> router -> service -> repository/process manager`。

Handler 仅做反序列化、权限/会话检查和错误映射；业务规则位于 service。每个 RPC 带 tracing span，敏感字段通过显式 redaction 跳过。

初始方法集合：

- `system.hello/ping/info/shutdown`
- `projects.list/get/create/update/archive/restore/delete`
- `commands.list/get/create/update/delete/reorder`
- `runs.list/start/stop/restart/get`
- `logs.tail`
- `events.subscribe/unsubscribe`
- `settings.get/update`

### 4.3 数据库 schema v1

```text
projects
- id TEXT PK
- name TEXT NOT NULL
- root_path TEXT NOT NULL UNIQUE
- description TEXT NOT NULL DEFAULT ''
- tags_json TEXT NOT NULL DEFAULT '[]'
- archived INTEGER NOT NULL DEFAULT 0
- created_at TEXT NOT NULL
- updated_at TEXT NOT NULL

commands
- id TEXT PK
- project_id TEXT NOT NULL FK projects(id)
- name TEXT NOT NULL
- program TEXT NOT NULL
- args_json TEXT NOT NULL DEFAULT '[]'
- cwd TEXT
- env_json TEXT NOT NULL DEFAULT '{}'
- autostart INTEGER NOT NULL DEFAULT 0
- restart_policy TEXT NOT NULL DEFAULT 'never'
- stop_timeout_ms INTEGER NOT NULL DEFAULT 10000
- sort_order INTEGER NOT NULL DEFAULT 0
- created_at TEXT NOT NULL
- updated_at TEXT NOT NULL
- UNIQUE(project_id, name)

runs
- id TEXT PK
- command_id TEXT NOT NULL FK commands(id)
- pid INTEGER
- state TEXT NOT NULL
- started_at TEXT NOT NULL
- ended_at TEXT
- exit_code INTEGER
- termination_reason TEXT

settings
- key TEXT PK
- value_json TEXT NOT NULL
- updated_at TEXT NOT NULL

schema_migrations
- version INTEGER PK
- applied_at TEXT NOT NULL
```

索引覆盖 `commands.project_id/sort_order`、`runs.command_id/started_at`、`projects.archived/name`。日志主体不写 SQLite，避免高频写放大；仅运行元数据入库。

命令删除采用显式破坏性语义：若存在 active run，事务返回冲突；否则在同一事务中删除该命令的历史 run 后删除命令。协议 v1 的 `Run.commandId` 为必填且没有 command 墓碑，因此不保留指向已删除命令的孤立历史。GUI 必须在 Task 13 对此操作二次确认。项目物理删除仍遵守外键约束；用户可先显式删除相关命令及其历史。

### 4.4 进程管理器

每条 command 的操作通过 keyed mutex/actor 串行化。状态转换：

```text
            ┌──────────────┐
start ───► starting ───► running ───► stopping ───► exited
               │              │            │
               └──────────► failed ◄───────┘
                              │
                         restarting ───► starting
```

写入 `starting` 后先注册 provisional actor，再由 actor 执行 spawn 与 `running` CAS；即使启动 RPC 被取消，进程句柄和收尾职责也不会回落到连接任务。启动前解析可执行文件、cwd、参数和环境变量；使用兼容 Rust 1.85 且对调用方暴露安全 API 的 `process-wrap 8.2.1`。stdout/stderr 从 spawn 起持续 pipe 并排空，避免 Task 8 接管持久化前因管道写满而阻塞。每个 actor 启用 `KillOnDrop` 作为取消/崩溃时的最后所有权保障，但正常路径始终先显式停止并等待回收；GUI 关闭不会取消 daemon actor。Windows 每次运行落两层容器：`process-wrap` 的 Job 负责按请求终止整棵树并等待后代回收，daemon 自己再建一个带 `KILL_ON_JOB_CLOSE` 的 Job 并把根进程分配进去，句柄随 `SpawnedProcess` 存活。后者不可省——`process-wrap` 靠 `core.has_wrap::<KillOnDrop>()` 决定要不要加这个 limit，而它的 `spawn()` 在跑该钩子前已把 wrapper 表 `mem::take` 走，答案恒为否，limit 从未生效（8.2.1，上游至今如此），表现为强杀 daemon 后受管服务变成控制台再也管不到的孤儿。容器必须一个运行一个：Windows 拒绝把进程加入一个已有别的父 Job 的 Job。Unix 创建新 session/process group，并在强杀后以 signal-0 探测确认进程组消失；该平台没有等价的「随 daemon 消亡」保证，daemon 被杀后受管进程会被 reparent 继续运行。优雅停止会保留完整 timeout 给仍在清理的后代，超时后才强杀；根进程自然先退出时则先终止并回收容器中的剩余后代，再落终态或重启。daemon 有序退出时先关闭 start/restart/respawn gate，再并发停止所有受管 Job/进程组；连接回收、控制发送、actor reply/join、取消和 ownerless 对账均有界，进程管理器总 deadline 为 30 秒。

显式与自动重启均复用同一 Run ID，并递增 `restartAttempt`；仅在已终结 Run 上调用 restart 时创建新 Run。重启控制采用 250ms 起步、30s 封顶的指数退避；稳定运行 30s 后重置 crash 历史，60s 滑动窗口最多自动重启 5 次。达到上限统一落 `failed`，包括 `always` 策略下反复以 0 退出的短命进程。自动重启期间的 spawn 失败继续受同一退避和频率上限约束；autostart 初次 spawn 失败也执行最多 5 次有界退避重试。

### 4.5 日志管理器

stdout/stderr 各自独立异步读取，采用 loss-tolerant UTF-8 解码与最大行长保护。每条日志获得该 run 内单调递增 `seq`。

写入路径：

```text
logs/{command_id}/{run_id}/segment-{startSeq}-{index}.ndjson
logs/{command_id}/{run_id}/manifest.json
```

单文件超过保留上限即滚动到新 segment；正在写入的 segment 以 `.active` 结尾，关闭或下次启动恢复时改名为 `.ndjson`。`manifest.json` 持久化该 run 的 `maxSeq`，使 gap 在最早日志被保留策略删除后仍可判定。保留清理按 `maxFileBytes`、`maxFilesPerCommand` 和 `maxTotalBytes` 三级执行。

磁盘 writer 使用有界 channel 与批量 flush；内存为按 run 的 `VecDeque`。队列满时丢弃磁盘写入而非阻塞 pipe 排空，缺失序号由 `logs.tail` 的 gap 元数据报告。事件 hub 只发布批次。订阅者落后时返回 gap 元数据，客户端调用 `logs.tail(afterSeq)` 补齐磁盘或内存数据。

保留策略在 daemon 启动时读取并应用（`LogManager::new`），修改设置后对新启动的守护进程生效。`commands.delete` 成功后同步删除 `logs/{command_id}` 整个目录，配置与磁盘占用一起回收。

### 4.6 事件总线

daemon 内部使用广播通道，但每个客户端有独立 reader/writer 任务、有界 outbound 队列和独立 event pump。topic：

- `projects`
- `commands`
- `runs`
- `logs:{runId}`
- `daemon`

`events.subscribe` 接受 topic 列表与可选 `runIds`（仅 logs topic 有效），返回 `subscriptionId`；订阅 `daemon` 时立即补发一条当前健康状态通知。响应入队使用背压（不丢），通知入队使用 `try_send`（可丢），因此单个停止读取的客户端只影响自己。

pump 每轮把广播通道中已排队的事件合并投递：同一 run 的连续日志事件合并为一个批次（上限 `MAX_LOG_BATCH_ENTRIES` 条、128 KiB 文本）。丢弃通过两种方式回报：日志序号不连续时先发 `log.gap`，其余丢失（广播 lag 或队列满）累积为 `events.dropped { count }`，提示客户端重新拉取权威快照。pump 有 200 ms 空转 tick，保证突发结束后仍能补发丢弃回报。

连接重建后，前端先调用列表/快照 API，再恢复订阅；事件用于降低延迟而非替代权威快照。

### 4.7 GUI Rust 后端

连接逻辑放在独立 crate `console-client`（不依赖 Tauri、不依赖 rusqlite），因此可在无 WebView 环境下集成测试；`src-tauri` 只做 managed state、命令暴露和事件桥接。`AppPaths` 上移到 `console-proto`，保证 GUI 与 daemon 的发现路径不可能漂移。

`console-client::DaemonClient`：

- 单一共享连接与 request ID -> oneshot sender 表，请求超时后主动摘除挂起项。
- 握手在安装 reader/writer 之前直接完成，`token` 只存在于 Rust 侧，永不进入 WebView。
- reader task 分派 response 与 notification；连接断开时所有挂起请求立即以 `serverUnavailable` 失败。
- 发现顺序：读 `runtime.json` → 连接；失败且配置了 sidecar 时以独立进程组（Windows `DETACHED_PROCESS`，Unix `process_group(0)`）分离启动 daemon，并显式传入 `PROJECT_CONSOLE_DATA_DIR`，然后等待新的 runtime 记录。
- 重连使用 250 ms 起步、5 s 封顶的指数退避；`ConnectionState` 为 `connecting/connected/reconnecting/unavailable`，协议不兼容时置 `incompatible` 并给出可展示消息。
- `stop()` 只停止 GUI 侧任务，绝不终止 daemon。

`src-tauri`：

- `DaemonClientManager` 为 Tauri managed state。
- 命令仅三个：`daemon_status`、`daemon_reconnect`、`daemon_call{method, params}`；`daemon_call` 用 `RpcMethod` 重新校验方法名并拒绝 `system.hello`。
- 通过 `app.emit("daemon-event", ...)` 与 `app.emit("daemon-status", ...)` 向 WebView 转发。
- 窗口关闭只销毁 GUI；不终止 daemon sidecar。

Tauri capability 仅授予 app/path/event/window/webview 默认集合（不含 menu/tray/image/resources）；CSP 禁止远程内容、`object-src`/`frame-src` 置 none。

## 5. 关键流程

### 5.1 GUI 启动

1. Tauri setup 创建 client manager。
2. 读取 runtime 文件并连接。
3. 不可连接则请求启动 sidecar。
4. 完成 `system.hello`。
5. 向前端发布 connected 状态。
6. 前端加载 projects/runs/settings 快照并订阅事件。

### 5.2 启动命令

1. GUI 调用 `runs.start(commandId)`。
2. daemon 校验命令及同命令单实例约束。
3. 写入 `runs(starting)`。
4. 建立日志管道和 OS 进程容器，spawn 子进程。
5. 更新 `running` 并发布事件。
6. waiter 回收退出码，完成日志 flush，更新最终状态，按策略决定是否重启。

### 5.3 停止命令

1. 原子转换 `running -> stopping`。
2. 请求优雅终止。
3. 等待 command 配置的 timeout。
4. 超时则终止 Job Object/进程组。
5. waiter 统一完成最终状态写库，停止请求不自行重复回收。

## 6. 安全与隐私

- runtime token 每次 daemon 启动重新生成，不进入日志。
- runtime 文件及 IPC ACL 限制到当前用户。
- 所有 DTO 有长度/范围校验；服务端不信任前端。
- 默认不经 shell，避免注入和转义歧义。
- env 在数据库中保存，但日志与诊断只输出键名或掩码值。
- Tauri 禁止远程导航，采用严格 CSP 和最小 capability。

## 7. 测试策略

- 协议：serde round-trip、错误 envelope、TS 导出稳定性。
- 存储：临时 SQLite 上的迁移、CRUD、约束和事务测试。
- 服务：项目/命令校验与状态机单元测试。
- 进程：短生命周期 fixture 验证启动、日志、停止和进程树回收。
- IPC：真实本机端点完成握手、并发请求、通知、非法帧、重连测试。
- 前端：Vitest + happy-dom + 假宿主，覆盖 shell、项目 CRUD、命令编辑与运行控制、日志查看器、设置与诊断。
- 集成冒烟：`crates/console-client/tests/end_to_end.rs` 用真实 sidecar 二进制串起「建项目/命令 → 启动 → GUI 退出 → GUI 重开恢复 → 停止整棵进程树 → 日志按序号恢复 → 显式关闭 → 重启后数据仍在 → 删除命令回收日志目录」。

每个任务至少执行与改动范围对应的 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`pnpm typecheck` 或 `pnpm build`。

## 8. 打包与升级

- `scripts/prepare-sidecar.mjs` 根据 `rustc -vV` 的 host triple 构建 daemon，并复制为 Tauri externalBin 约定的 `project-console-daemon-{target-triple}[.exe]`。
- 开发和发布脚本均先准备 sidecar，再执行 `tauri dev/build`。
- `bundle` 声明 publisher/copyright/category/描述与图标集合；GUI 运行时按「可执行文件同目录 → 同目录 target-triple 名 → 开发期 `src-tauri/binaries`」顺序解析 sidecar 路径。
- Windows 拉起 sidecar 时优先带 `CREATE_BREAKAWAY_FROM_JOB`，避免 GUI 所属 Job 关闭时连带杀死守护进程；Job 禁止 breakaway 时回退为普通 detached 启动。
- 诊断导出在 WebView 内生成为纯文本并支持复制，不引入文件系统 capability；报告不含会话凭据，环境变量只输出键名。
- `README.md` 说明开发、测试、打包与故障排查，并记录已知限制（登录自启动仅持久化偏好、保留策略下次启动生效、桌面窗口级冒烟需手动执行）。
- Tauri bundle 包含 sidecar；首次 daemon 启动执行向前迁移。
- schema 迁移只前进；新 GUI 遇到不兼容旧 daemon 时提示重启/升级，不继续业务调用。
