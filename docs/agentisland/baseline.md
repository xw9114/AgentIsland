# 上游基线（island-mvp 任务 0）

> 记录日期：2026-11-30。用于区分"上游原本就有的问题"和"我们改出来的问题"。

## 环境

| 项 | 版本 |
|---|---|
| 操作系统 | Windows 11 Home China 10.0.26300 |
| Rust | rustc 1.100.1 / cargo 1.100.1（stable，x86_64-pc-windows-msvc，rustup 安装在用户目录） |
| MSVC | Visual Studio 2022 Build Tools 17.14，MSVC 14.44.35207 |
| Node.js | v24.14.0 |

## 上游 `vinzdg/codenotch@b155763`（v1.27.0）的 `windows/`

在独立 worktree 中构建并测试，未做任何修改：

| 命令 | 结果 | 耗时 |
|---|---|---|
| `cargo test --locked --workspace` | codenotch 362 通过 / 0 失败 / 7 忽略；codenotch-hook 2 通过 | 4 分 28 秒（含首次依赖编译） |
| `node --test test-*.cjs scripts/test-*.cjs` | 118 通过 / 0 失败 | — |

上游没有失败的测试。

## AgentIsland（island-mvp 任务 1–22 完成后）

| 命令 | 结果 |
|---|---|
| `cargo test --locked --workspace` | codenotch 425 通过 / 7 忽略；brand 3；brand_guard 3；hook 9；全部通过 |
| `node --test test-*.cjs scripts/test-*.cjs` | 129 通过 / 0 失败（上游 118 项 + 新增 11 项） |
| `cargo clippy --workspace --all-targets` | 新增和修改的代码无告警（上游原有告警未处理） |

上游原有测试全部保持通过，没有回归。
