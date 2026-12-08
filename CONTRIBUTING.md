# 参与贡献

欢迎通过 [GitHub Issues](https://github.com/movebrickschi/project-console/issues) 反馈问题和讨论改动。提交 bug 时，请附上应用版本、系统版本、复现步骤和预期结果。分享日志或截图前，请去掉主机地址、帐号、路径和凭据等个人信息。安全问题请参照[安全政策](SECURITY.md)私下报告。

使用 [README 中的环境要求](README.md#环境要求)安装依赖并运行桌面版。

```bash
pnpm install --frozen-lockfile
pnpm tauri:dev
```

提交 PR 前，运行受影响的测试。以下命令可在干净检出中准备前端和守护进程，再执行 Windows CI 的检查。

```bash
cargo fmt --all -- --check
pnpm build
pnpm sidecar:prepare
cargo clippy --workspace --all-targets -- -D warnings
pnpm protocol:check
cargo test --workspace
pnpm test --maxWorkers=4
```

修改 `crates/console-proto` 的协议模型后，请运行 `pnpm protocol:generate` 并随 PR 提交生成的 TypeScript 文件。
