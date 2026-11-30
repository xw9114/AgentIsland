# Technology Stack

> 标注约定：**【已核实】** 表示已对照源码或官方文档确认；**【待调研】** 表示在对应阶段的设计文档中查证，未确认前不得写进代码。

## Project Type

Windows 桌面常驻应用（托盘程序 + 屏幕边缘悬浮窗 + 设置/管理窗口），附带一个供 CLI agent hooks 调用的命令行小程序。

基础代码：fork [vinzdg/codenotch](https://github.com/vinzdg/codenotch) 的 `windows/` 目录（v1.27.0，commit `b155763`）。【已核实】

## Core Technologies

### Primary Language(s)
- **Rust 2021 edition**（MSVC 工具链），cargo workspace 管理。【已核实】
- **前端**：
  - 灵动岛与悬浮卡片沿用上游的纯 HTML/CSS/JS（`ui/notch.html` 等），不引入框架，方便与上游合并；
  - **新增的管理窗口**（VPS、API 分发、文件传输、多 agent）界面复杂，采用 **Vite + TypeScript + Vue 3** 单独构建，产物放进 Tauri 的前端资源。
  - 选 Vue 而非 React 的原因：模板写法更接近上游的纯 HTML，体积和上手成本更低。

### Key Dependencies/Libraries

**继承自上游**【已核实，见 `windows/codenotch/Cargo.toml`】
- **tauri 2.11**（`tray-icon`、`image-png`）：窗口、托盘、IPC。
- **tauri-plugin-single-instance / tauri-plugin-updater**：单实例运行、自动更新。
- **tiny_http 0.12**：本机事件服务，接收 hook 上报。
- **ureq 2**（`native-tls`、`proxy-from-env`）：同步 HTTP 客户端，用于各家用量接口，支持 `HTTPS_PROXY`。
- **rusqlite 0.32**（bundled）：读取各工具的本地 SQLite。
- **notify 6**：监听会话 transcript 等文件的变化。
- **ring / base64 / serde / chrono**：加解密与序列化。
- **windows 0.58**：Win32 API，包括 DWM、DirectComposition、Credential Manager（`Win32_Security_Credentials`）。

**本项目新增**（版本在对应阶段确定）
- **russh + russh-sftp**（V2）：纯 Rust 的 SSH/SFTP 客户端，用于 VPS 连接、远程命令和文件传输，不依赖系统 `ssh.exe`。
- **tokio**（V2）：russh 需要异步运行时。只在 VPS 模块内使用，不改造上游的同步代码。
- **Vue 3 + Vite + TypeScript**：管理窗口前端。

### Application Architecture

单进程 Tauri 应用，按模块组织，事件驱动：

```
┌──────────── Claude Code / Codex / Gemini CLI（本机）────────────┐
│  hooks ──► agentisland-hook.exe ──HTTP(127.0.0.1, token)──┐    │
└───────────────────────────────────────────────────────────┼────┘
                                                            ▼
┌──────────────────────────── 主进程（Rust）──────────────────────────────┐
│ server（事件服务） ─► state / activity（会话状态机） ─► 灵动岛 UI       │
│ approval（新增：挂起的审批队列） ◄──── 岛上点击允许/拒绝 ────┘          │
│ usage providers（claude / codex / gemini…）── 定时轮询 ──► 用量面板      │
│ vps（V2：russh 连接池、远程命令、SFTP 传输）                            │
│ gateway（V3：sub2api 管理接口客户端）                                   │
│ orchestrator（V4：多 agent 协作）                                       │
│ secrets（Credential Manager 封装）  store（SQLite：VPS/任务/记录）       │
└──────────────────────────────────────────────────────────────────────────┘
```

**审批链路（MVP 核心新增）**【已核实 Claude Code 文档】
1. 在 `~/.claude/settings.json` 中注册 `PermissionRequest` 事件，command 指向 hook 程序的新模式 `permission`。
2. hook 程序把事件 JSON（含 `tool_name`、`tool_input`、`permission_suggestions`）POST 到本机服务，**长轮询等待**结果。
3. 主进程把请求放入审批队列，灵动岛显示流光边框和请求摘要；用户点击后返回结果。
4. hook 程序向 stdout 输出：
   ```json
   {"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}
   ```
   拒绝时 `behavior` 为 `"deny"`，可附带 `message`。
5. **兜底**：应用未运行、连接失败或等待超时（默认 120 秒，可配置，小于 hook 的 `timeout`）时，hook 程序**静默退出、不输出任何内容**，Claude Code 回到正常的终端审批对话框。

与上游的差异：上游 hook 程序的铁律是"约 2 秒内退出、绝不阻塞 Claude Code"。审批模式是**唯一**允许阻塞的模式，其他事件保持原有行为。

### Data Storage
- **配置**：沿用上游的 `config.json` 格式，但数据目录改为 `%APPDATA%\AgentIsland\`，避免与已安装的 Codenotch 冲突。
- **结构化数据**（V2 起）：SQLite 数据库 `%APPDATA%\AgentIsland\data.db`，保存 VPS 列表、传输任务、审批历史。
- **机密信息**：SSH 私钥口令、VPS 密码、sub2api 管理令牌一律存入 **Windows 凭据管理器**，SQLite 中只存引用 ID。
- **本机事件服务 token**：沿用上游机制，随机 32 字节写入数据目录下的 `auth_token`。

### External Integrations

| 集成 | 方式 | 状态 |
|---|---|---|
| Claude 订阅用量 | `GET https://api.anthropic.com/api/oauth/usage`，token 取自 `~/.claude/.credentials.json`（非公开接口） | 【已核实】上游已实现 |
| Codex 订阅用量 | 上游通过 `~/.codex/auth.json` 读取 ChatGPT 订阅额度。用户的 Codex 走 API Key / 中转站，**没有订阅额度**，MVP 不显示，相关 provider 在没有该文件时不出现 | 【已核实】本机无 `auth.json` |
| Gemini 用量 | 用户通过 Antigravity 使用 Gemini，直接复用上游 Antigravity provider（`agy` CLI 或本地 language server） | 【已核实】上游已实现 |
| Claude Code 审批 | `PermissionRequest` hook | 【已核实】见上文 |
| Codex / Antigravity 审批拦截 | 是否有可阻塞的权限 hook 尚未确认 | 【待调研】不确定时 MVP 只做提醒，岛上直接审批先只支持 Claude Code |
| VPS | SSH（russh），密钥或密码认证 | V2 |
| sub2api | 管理后台 API（账号、Key 管理） | 【待调研】V3 设计时查阅其接口文档 |
| 多 agent 协作 | 调研 claude-squad、vibe-kanban 等开源项目后选型 | 【待调研】V4 |

### Monitoring & Dashboard Technologies
- **灵动岛**：上游的 WebView2 透明窗口 + 纯 JS。
- **实时通信**：
  - hook → 主进程：HTTP；
  - 主进程 → 前端：Tauri event；
  - 前端 → 主进程：Tauri command。
- **状态管理**：Rust 侧 `AppState` 为唯一数据源，前端只渲染。

## Development Environment

### Build & Development Tools
- **构建**：`cargo build --release`；安装包用 `npx @tauri-apps/cli@2 build`（NSIS），沿用上游的 GitHub Actions 工作流 `windows-package.yml`。【已核实】
- **前端**：管理窗口用 Vite dev server 热更新；灵动岛 HTML 直接刷新。
- **自检**：沿用上游 `doctor` 子命令，并扩展检查审批 hook 和 VPS 连通性。

### Code Quality Tools
- **静态检查**：`cargo clippy`、`cargo fmt`；前端用 `vue-tsc` + ESLint。
- **测试**：
  - `cargo test --locked`，上游已有大量单元测试和协议样本测试；
  - 上游的 `node --test *.cjs` UI 测试保留；
  - 新增模块必须附带单元测试，网络协议用样本 JSON 固定格式，**测试中不得出现真实凭证**。

### Version Control & Collaboration
- **Git**，个人 fork 仓库，保留 `upstream` 远程指向 `vinzdg/codenotch`。
- **分支**：`main` 为可用版本，功能在 `feat/*` 分支开发；定期 `git fetch upstream` 并合并上游的 `windows/` 变更。
- **降低合并冲突的约定**：
  - 新功能放进**新文件/新模块**，对上游文件只做最小挂钩式修改；
  - 改名只改**对外可见部分**（产品名、图标、identifier、数据目录、hook 程序名、默认端口），内部模块名保持上游原样。

## Deployment & Distribution
- **目标平台**：Windows 10/11 x64。只支持 Windows，上游的 Linux 构建不维护。
- **分发**：GitHub Releases 发布 NSIS 安装包，按用户安装，不需要管理员权限。
- **依赖**：WebView2（Windows 11 自带）。
- **更新**：沿用 tauri-plugin-updater，改用自己生成的签名密钥。

## Technical Requirements & Constraints

### Performance Requirements
- 常驻内存 ≤ 150 MB，空闲 CPU 接近 0（product.md 指标）。
- 审批请求从 hook 触发到岛上出现 ≤ 2 秒；点击后 hook 返回 ≤ 2 秒。
- 用量轮询遵守各接口的频率限制：沿用上游的 5 分钟最小间隔和 429 退避，不得加密轮询。

### Compatibility Requirements
- **平台**：Windows 10 22H2+ / Windows 11，x64。
- **共存**：可与原版 Codenotch 同时运行，因此端口、数据目录、hook 程序名、`settings.json` 里的 hook 标识都必须与上游不同。
- **Claude Code 版本**：`PermissionRequest` hook 的最低版本【待调研】。

### Security & Compliance
- 本机事件服务只监听 `127.0.0.1`，校验随机 token，拒绝浏览器跨站请求。上游已实现，审批接口必须同样校验。
- **审批防伪造**：只有带有效 token 的本机请求才能创建审批；岛上的决定只能回传给对应的挂起请求，以请求 ID 一一对应。
- 机密信息只存凭据管理器；日志与 `doctor` 输出必须脱敏，上游已有脱敏逻辑，新模块需复用。
- VPS 主机指纹首次连接时确认，之后固定校验，防中间人。
- 读取各订阅凭证属于非公开用法，风险已在 product.md 中说明。

### Scalability & Reliability
- 个人工具，预期 ≤ 20 台 VPS、≤ 50 个并发 agent 会话。
- 任何单一数据源或 VPS 失败只影响自身卡片，不得导致主进程崩溃或界面卡死。网络调用都放在后台线程，并设置超时。

## Technical Decisions & Rationale

### Decision Log
1. **以 Codenotch Windows 为基础 fork**：灵动岛、用量 providers 和会话检测已经成熟，自建需要数周。代价是要持续合并上游，通过"新功能放新模块、只改对外标识"来控制。
2. **fork `vinzdg/codenotch` 而非 `Im-Midi/codenotch-windows`**：后者最后一次提交在 2026-09-14，上游 `windows/` 目录仍在活跃更新（最近一次提交在 2026-11-27）。
3. **审批复用"hook 程序 + 本机事件服务"链路**：不另起通道，安全机制（token、loopback 校验）直接复用。不用 Claude Code 的 `type: "http"` hook，是因为它要求把 token 放进环境变量，而且应用未运行时无法做到"静默回落到终端审批"。
4. **管理窗口用 Vue 3 + Vite，灵动岛保持纯 HTML**：两类界面复杂度差别很大；灵动岛不动框架，便于跟上游同步。
5. **SSH 用 russh 而非调用系统 ssh.exe**：可以在进程内管理连接池、拿到结构化错误，并做 SFTP 进度回报。
6. **API 网关不自建，对接 sub2api**：用户已确认。

## Known Limitations
- **用量接口非官方**：Claude、Codex 等接口随时可能变化；上游以"失败可见、不编造数字"的原则降级，本项目沿用。
- **非 Claude Code 的审批**：Codex 和 Antigravity 能否在岛上直接审批尚未确认，MVP 中可能只能做到状态提醒。
- **上游合并成本**：上游迭代很快（约每周多次提交），需要定期同步，长期不合并会越积越难。
- **品牌与命名**：Codenotch 名称和设计归原作者。本项目产品名为 **AgentIsland**。
