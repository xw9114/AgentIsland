# Project Structure

> 总原则：**上游代码少动，新功能独立成模块**。目录、命名和写法尽量跟上游 Codenotch 保持一致，对上游文件只做"挂钩"式的小改动，以降低之后合并上游的冲突。

## Directory Organization

本地目录 `D:\ai_deskcontrol` 就是 fork 仓库的根目录（fork 自 `vinzdg/codenotch`）：

```
D:\ai_deskcontrol\
├── .spec-workflow/                 # 规格文档（steering / specs），纳入版本控制
├── docs/agentisland/               # 【新增】本项目自己的设计说明、provider 调研笔记
├── Sources/ …                      # 上游 macOS Swift 代码 —— 不修改、不构建
└── windows/                        # 我们实际开发的部分
    ├── Cargo.toml                  # workspace（上游）
    ├── codenotch/                  # 主程序 crate（上游目录名保留）
    │   ├── Cargo.toml              # 新增依赖写在这里，用注释分区标明「agentisland」
    │   ├── tauri.conf.json         # 改：productName / identifier / 图标 / 更新公钥
    │   ├── capabilities/           # Tauri 权限声明；管理窗口新增独立的 capability 文件
    │   ├── glyphs/                 # provider 图标（上游）
    │   ├── icons/                  # 应用图标 → 换成本项目的图标
    │   ├── ui/                     # 上游纯 HTML 界面（灵动岛、悬浮卡片、设置）
    │   │   ├── notch.html          # 改：审批流光边框、未读角标、审批按钮
    │   │   └── console/            # 【新增·构建产物】管理窗口的 Vite 输出，不手改
    │   └── src/
    │       ├── main.rs             # 上游入口；只加一行 `mod dc;` 和若干注册调用
    │       ├── server.rs           # 上游事件服务；挂钩：把 /permission 路由转给 dc::approval
    │       ├── … 上游其余模块 …
    │       └── dc/                 # 【新增】本项目全部 Rust 代码的根命名空间
    │           ├── mod.rs          # 对外入口：init(app)、注册 Tauri commands
    │           ├── brand.rs        # 产品名、数据目录、默认端口、hook 名等常量（唯一来源）
    │           ├── approval/       # MVP：审批队列、超时、决定回传
    │           ├── providers/      # MVP：新增的用量来源（gemini_cli.rs …）
    │           ├── secrets.rs      # Windows 凭据管理器封装
    │           ├── store/          # V2：SQLite 数据层（迁移脚本 + 仓储）
    │           ├── vps/            # V2：SSH 连接池、远程命令、远程 agent 状态
    │           ├── transfer/       # V2：SFTP 传输任务（本机↔VPS、VPS↔VPS）
    │           ├── gateway/        # V3：sub2api 管理接口客户端、Key 下发
    │           └── orchestrator/   # V4：多 agent 协作
    ├── codenotch-hook/             # hook 小程序 crate（上游）；新增 `permission` 模式
    ├── console/                    # 【新增】管理窗口前端（Vite + Vue 3 + TS）
    │   ├── package.json
    │   ├── vite.config.ts          # build.outDir → ../codenotch/ui/console
    │   └── src/
    │       ├── main.ts
    │       ├── api/                # 对 Tauri command 的类型化封装（唯一调用后端的地方）
    │       ├── views/              # 页面：Vps / Gateway / Transfer / Agents
    │       ├── components/         # 通用组件
    │       └── stores/             # 前端状态（Pinia）
    └── scripts/                    # 上游脚本 + 本项目新增脚本
```

**改名范围**（集中在 `dc/brand.rs` 和配置文件里，内部模块名不改）：

| 项 | 上游 | 本项目 |
|---|---|---|
| 产品名 / 窗口标题 | Codenotch | AgentIsland |
| Tauri identifier | `com.immidi.codenotch` | `com.xw9114.agentisland` |
| 数据目录 | `%APPDATA%\codenotch` | `%APPDATA%\AgentIsland` |
| 事件服务默认端口 | 48666 | 另选（在 brand.rs 中定义，避免冲突） |
| hook 程序 | `codenotch-hook.exe` | `agentisland-hook.exe`（通过 Cargo `[[bin]] name` 改名） |

hook 程序在 `settings.json` 里的识别标识也要改。上游的 `hooks_install.rs::is_ours()` 是按命令字符串识别自己的 hook 的，所以两个版本同时安装时，必须各自只认自己的 hook。

## Naming Conventions

### Files
- **Rust 模块**：`snake_case.rs`，与上游一致；子系统用目录加 `mod.rs`。
- **Vue 组件**：`PascalCase.vue`（如 `VpsList.vue`）。
- **TS 工具/接口文件**：`camelCase.ts`。
- **测试**：Rust 单元测试写在同文件的 `#[cfg(test)] mod tests`（上游做法）；跨模块测试放 `windows/codenotch/tests/`；UI 脚本测试沿用上游的 `test-*.cjs`。

### Code
- **Rust**：类型和 trait 用 `PascalCase`，函数和变量用 `snake_case`，常量用 `UPPER_SNAKE_CASE`。
- **Tauri command**：以 `dc_` 为前缀（如 `dc_approval_decide`），避免与上游命名冲突。
- **Tauri event**：用 `dc://<子系统>/<事件>`（如 `dc://approval/pending`）。
- **TS/Vue**：变量和函数用 `camelCase`，类型和组件用 `PascalCase`。

## Import Patterns

### Import Order（Rust）
1. 标准库 `std::`
2. 外部 crate（`tauri`、`serde`、`russh` …）
3. 本 crate：`crate::dc::…`，引用上游时用 `crate::<上游模块>`
4. 同目录：`super::` / `self::`

### Module/Package Organization
- `dc` 内部的模块可以依赖上游模块（如 `crate::state`、`crate::server`），**反过来上游模块只能通过 `crate::dc` 的公开入口调用我们的代码**，不能深入引用 `dc` 的内部。
- 前端只通过 `console/src/api/` 调用后端，组件里不直接写 `invoke()`。

## Code Structure Patterns

### Module Organization（Rust）
1. 模块文档注释 `//!`：说明这个模块**为什么存在**、边界在哪里（上游风格）
2. `use` 导入
3. 常量
4. 类型定义
5. 公开函数 / impl
6. 私有辅助函数
7. `#[cfg(test)] mod tests`

### Function Organization
- 入口先校验输入（尤其是 HTTP 请求、IPC 参数、远程返回的 JSON），用宽松解析：缺字段不当错误，这是上游的 server.rs 原则。
- 网络调用一律设置超时，放到后台线程或异步任务中执行，不阻塞 UI 线程。
- 失败要**可见地降级**（`stale`、`needsAuth`、`error` 状态），不编造数据。

### File Organization Principles
- 一个文件只负责一件事；子系统超过 3 个文件就拆成目录。
- 对上游文件的修改，用 `// [agentisland]` 注释标出开始位置，方便合并时识别。

## Code Organization Principles
1. **单一职责**：例如 `approval` 只管队列和决定，不管 UI 绘制。
2. **模块化**：每个阶段（V2/V3/V4）对应 `dc/` 下的独立目录，可以单独开关，用 Cargo feature 控制。
3. **可测试**：网络协议用固定的样本 JSON 测试，凭证读取通过 trait 注入，以便在测试中替换。
4. **一致性**：先找上游有没有相同问题的写法（重试、退避、脱敏、隐藏子进程窗口），有就复用。

## Module Boundaries
- **上游 vs 本项目**：上游代码视为"第三方"。改动它时只做最小挂钩，逻辑放进 `dc/`。
- **主进程 vs hook 程序**：hook 程序保持零依赖、体积小；除 `permission` 模式外必须在约 2 秒内退出。
- **后端 vs 前端**：业务状态以 Rust 侧为准，前端只负责展示和发起命令。
- **机密边界**：机密只在 `dc/secrets.rs` 中读写；不经 IPC 传给前端，不写入日志，不进入 `doctor` 输出。
- **平台**：只支持 Windows，新代码不用为 Linux 加 `cfg` 分支。

## Code Size Guidelines
- **新增文件**：一般不超过 500 行，超过就拆分。上游的大文件（如 `main.rs` 约 2900 行）不在约束范围内，也不去重构。
- **函数**：一般不超过 60 行；嵌套不超过 4 层。
- **Vue 组件**：单文件不超过 300 行。

## Dashboard/Monitoring Structure

管理窗口（console）是一个可以独立构建的子系统：

```
windows/console/       # 源码（Vite + Vue 3）
windows/codenotch/ui/console/   # 构建产物，Tauri 以独立窗口加载
```

- 管理窗口关闭时不影响灵动岛和审批功能；
- 它的 Tauri capability 单独声明，只开放 `dc_*` 命令。

## Documentation Standards
- 公开函数和 Tauri command 必须有文档注释。
- 注释写"为什么"，不写"做了什么"（与上游风格一致）。
- 每个新子系统在 `docs/agentisland/` 下写一份简短说明：数据来源、协议、失败时如何降级。
- 涉及非官方接口的 provider，必须在文档中注明来源和核实日期。
