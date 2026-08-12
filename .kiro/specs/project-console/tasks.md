# 项目控制台实施任务

## 执行规则

- 任务严格按编号推进；每项完成后更新本文件复选框并运行对应验证。
- `Depends on` 必须全部完成后才能开始该任务。
- 不跨越 daemon 边界：GUI 不直接访问 SQLite 或托管项目子进程。
- 原始 15 条清单未随请求传入，以下是依据需求与架构重建的等价 15 项计划。

## 依赖总览

```text
1
└─ 2
   └─ 3
      ├─ 4 ─ 5 ─ 6 ─ 7 ─ 8 ─ 9
      └───────────────────────── 10 ─ 11 ─ 12 ─ 13 ─ 14 ─ 15
```

其中 Task 4 可在 Task 3 后与 GUI 无关部分独立演进；为满足“逐个执行”，仍按编号顺序实施。

## 任务清单

- [x] **Task 1：工程脚手架与构建管线**
  - **Depends on:** 无
  - 创建 Cargo workspace、Vue 3 + TypeScript + Vite 前端、Tauri 2 GUI crate、`console-proto` 与 `console-daemon` crate。
  - 固定直接依赖版本，配置严格 TypeScript、Rust edition、格式化和基础 lint。
  - 配置 Tauri `externalBin`、capabilities、图标/应用标识和 Windows 构建参数。
  - 编写 sidecar 准备脚本：构建 daemon 并复制为带 host target triple 的二进制。
  - 提供最小 Vue 欢迎页、Tauri `run()` 入口及可启动的 daemon 占位入口。
  - **验证：** `pnpm install --frozen-lockfile`、`pnpm typecheck`、`pnpm build`、`cargo fmt --check`、`cargo check --workspace`、sidecar 文件命名检查。
  - **Requirements:** R-1, R-16

- [x] **Task 2：共享协议 crate `console-proto`**
  - **Depends on:** Task 1
  - 定义 JSON-RPC 2.0 request/response/error/notification envelope、请求 ID、稳定错误码和协议常量。
  - 定义 Project、Command、Run、Log、Settings DTO 及所有 params/results。
  - 使用 `ts-rs` 生成 `src/api/generated/` TypeScript 类型，并加入漂移检查。
  - 增加序列化 round-trip、错误响应和类型导出测试。
  - **验证：** `cargo test -p console-proto`，生成后工作树无意外差异。
  - **Requirements:** R-4, R-13, R-16

- [x] **Task 3：守护进程骨架与 IPC 服务端**
  - **Depends on:** Task 2
  - 实现应用数据/runtime 路径、单实例文件锁、随机 token、原子 runtime 文件。
  - 实现 Windows Named Pipe 与 Unix Domain Socket transport、NDJSON codec、帧大小限制。
  - 实现会话握手、RPC router、`system.hello/ping/info/shutdown` 与结构化 tracing。
  - 单客户端故障隔离；优雅关闭并安全清理 runtime 文件。
  - **验证：** 双实例、鉴权失败、ping、非法帧、并发客户端和 shutdown 集成测试。
  - **Requirements:** R-2, R-3, R-4, R-14, R-15

- [x] **Task 4：SQLite 存储层**
  - **Depends on:** Task 3
  - 集成 bundled SQLite，启用 WAL、foreign keys、busy timeout。
  - 实现迁移器和 schema v1：projects、commands、runs、settings、schema_migrations。
  - 实现连接/事务执行器及 Project/Command/Run/Settings repositories。
  - 覆盖迁移幂等、约束、事务回滚和 JSON 损坏错误。
  - **验证：** 临时数据库单元/集成测试与 `cargo clippy`。
  - **Requirements:** R-12, R-13, R-15

- [x] **Task 5：项目 CRUD 领域与 RPC**
  - **Depends on:** Task 4
  - 实现路径规范化、存在性/重复校验、名称/标签限制。
  - 实现 `projects.list/get/create/update/archive/restore/delete`。
  - 增加搜索、过滤、稳定排序和 Git 分支/remote 探测。
  - 成功变更后发布领域事件。
  - **验证：** service + RPC 测试覆盖正常、冲突和非法路径。
  - **Requirements:** R-5, R-9, R-14

- [x] **Task 6：命令定义 CRUD 与 RPC**
  - **Depends on:** Task 5
  - 实现结构化 args/env/cwd、autostart、restart policy、stop timeout 的校验和存储。
  - 实现 `commands.list/get/create/update/delete/reorder`。
  - 保证项目内名称唯一、排序事务化、运行时删除冲突可诊断。
  - **验证：** repository/service/RPC 测试覆盖 CRUD、重排和边界值。
  - **Requirements:** R-6, R-13, R-14

- [x] **Task 7：进程管理器**
  - **Depends on:** Task 6
  - 实现 Run 状态机与同命令操作串行化。
  - 实现 spawn、exit 回收、优雅停止、超时强杀和 restart。
  - Windows 使用 Job Object；Unix 使用 session/process group，终止完整进程树。
  - 实现 `never/on-failure/always` 退避、crash-loop 上限、autostart 和启动对账。
  - 暴露 `runs.list/get/start/stop/restart`。
  - **验证：** fixture 子进程集成测试覆盖退出码、超时、子孙进程、重启和 daemon 重连状态。
  - **Requirements:** R-1, R-7, R-15

- [x] **Task 8：日志管道**
  - **Depends on:** Task 7
  - 捕获 stdout/stderr，容错解码、按行切分、限制超长行并分配单调序号。
  - 实现有界环形缓冲和异步滚动文件 writer/保留清理。
  - 实现 `logs.tail(runId, afterSeq, limit)`，支持内存和磁盘补读。
  - 确保慢消费者不阻塞 pipe 排空并报告 gap。
  - **验证：** 大吞吐、混合流、非 UTF-8、超长行、轮转和补读测试。
  - **Requirements:** R-8, R-15

- [x] **Task 9：事件推送与订阅**
  - **Depends on:** Task 8
  - 实现 topic event hub 和每客户端有界 outbound 队列。
  - 实现 `events.subscribe/unsubscribe` 及 projects/commands/runs/logs/daemon 通知。
  - 对高频日志批处理；落后客户端收到 gap，其他客户端不受影响。
  - **验证：** 多订阅者、取消订阅、背压、断线清理和快照恢复测试。
  - **Requirements:** R-4, R-8, R-9, R-15

- [x] **Task 10：GUI 端 daemon 客户端与生命周期**
  - **Depends on:** Task 3, Task 9
  - 实现 Tauri managed `DaemonClientManager`、请求关联、通知分派和超时。
  - 实现读取 runtime、自动拉起 sidecar、握手、退避重连和版本不兼容提示。
  - 将通知转发为 WebView 事件；窗口退出不杀 daemon。
  - 收紧 Tauri commands、CSP 和 capability。
  - **验证：** Rust client 集成测试；GUI 启动/断线/重启 daemon 冒烟检查。
  - **Requirements:** R-1, R-3, R-4, R-14

- [x] **Task 11：前端基础架构**
  - **Depends on:** Task 10
  - 配置 Router、Pinia、typed API client 和 daemon event bridge。
  - 实现连接、项目、运行、设置 store 的快照加载和断线恢复。
  - 创建桌面布局、导航、全局错误/加载反馈和浅色/深色 token。
  - **验证：** `vue-tsc --noEmit`、生产构建及基础界面冒烟。
  - **Requirements:** R-3, R-10, R-16

- [x] **Task 12：项目列表与详情视图**
  - **Depends on:** Task 11
  - 实现项目列表、搜索、标签/归档过滤、空状态和稳定排序。
  - 实现新增/编辑表单、目录选择、校验、归档/恢复/删除确认。
  - 详情展示路径、Git 信息、标签及命令摘要。
  - **验证：** 类型检查、CRUD 手工/自动化冒烟和错误反馈检查。
  - **Requirements:** R-5, R-10

- [x] **Task 13：命令编辑与运行控制视图**
  - **Depends on:** Task 12
  - 实现命令列表/编辑器、args/env/cwd、autostart/restart/timeout 字段和重排。
  - 实现 start/stop/restart 控件、状态徽标、运行时长和冲突禁用状态。
  - 破坏性操作二次确认，敏感环境变量默认遮罩。
  - **验证：** 类型检查、配置持久化与完整运行控制冒烟。
  - **Requirements:** R-6, R-7, R-10, R-14

- [x] **Task 14：日志查看器**
  - **Depends on:** Task 13
  - 实现高性能虚拟列表、批量事件消费、tail 补读和 gap 恢复。
  - 实现跟随尾部/暂停、stdout/stderr 过滤、文本搜索、清屏（仅视图）和 ANSI 样式。
  - 切换运行实例时正确取消旧订阅并加载历史尾部。
  - **验证：** 大日志压力下 UI 响应性、过滤/跟随/重连恢复检查。
  - **Requirements:** R-8, R-9, R-10, R-15

- [x] **Task 15：设置、健壮性与打包**
  - **Depends on:** Task 14
  - 实现设置页、daemon 健康/版本/PID/路径/uptime 面板和脱敏诊断导出。
  - 完成孤儿记录对账、显式 daemon 关闭、磁盘清理及所有错误/空状态。
  - 完成应用图标、bundle 元数据、sidecar 发布构建和开发/打包说明。
  - 运行端到端冒烟：数据持久化、GUI 关闭后服务存活、GUI 重开恢复、进程树停止、日志恢复。
  - **验证：** `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`、`pnpm typecheck`、`pnpm build`、`pnpm tauri build --debug`（环境允许时）。
  - **Requirements:** R-2, R-11, R-15, R-16
