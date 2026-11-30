# Design Document — island-mvp

## Overview

在上游 Codenotch Windows（`windows/`，v1.27.0）基础上做五件事：

1. **品牌层**：抽出品牌常量，改名为 AgentIsland，并保证与原版 Codenotch 可以共存。
2. **状态层**：在上游四态状态机上增加"报错"状态和"未读"标记，并计算灵动岛的整体颜色。
3. **审批层**：新增 `dc::approval` 审批队列，以及事件服务上的 `/permission` 长轮询接口。
4. **hook 层**：hook 程序新增 `permission` 模式（阻塞等待决定），hooks 安装新增 `PermissionRequest` 与 `StopFailure` 两个事件。
5. **界面层**：在 `notch.html` 中挂载独立的 `ui/agentisland/` 脚本和样式，实现状态配色、流光边框、未读角标和审批卡片。

用量面板（Requirement 2）**不写新代码**：Claude 与 Antigravity 的 provider 沿用上游；Codex 在没有 `auth.json` 时上游本来就不显示。这一项只做验证。

## Steering Document Alignment

### Technical Standards (tech.md)
- 审批复用上游的"hook 程序 → 127.0.0.1 事件服务（token + 来源校验）"链路，不另开通道（tech.md 决策 3）。
- hook 程序除 `permission` 模式外，仍遵守"约 2 秒内退出、失败静默"的原则。
- 只用标准库和上游已有依赖（`tiny_http`、`serde_json`、`tauri`），MVP **不新增第三方依赖**。

### Project Structure (structure.md)
- 新增 Rust 代码放在 `src/dc/`，前端新增文件放在 `ui/agentisland/`。
- 对上游文件只做挂钩式修改，用 `// [agentisland]`（HTML 中用 `<!-- [agentisland] -->`）标注。
- 品牌常量只有一个来源：新建零依赖的 workspace crate `agentisland-brand`，主程序和 hook 程序都依赖它。structure.md 原定的 `dc/brand.rs` 改为这个 crate，因为 hook 程序是另一个 crate，没法引用主程序里的模块。

## Code Reuse Analysis

### Existing Components to Leverage
- **`server.rs`（tiny_http 事件服务）**：复用其 token 校验（`is_authorized`）和跨站拦截（`is_forbidden`），新增 `/permission` 路由。
- **`state.rs`（会话状态机 `Store`）**：复用会话识别、`ack_done`（看过即清除）、`sweep`（过期清理）和 `snapshot`；只追加字段与分支，不改原有语义。
- **`hooks_install.rs`**：复用其"先备份、再合并、只认自己条目"的逻辑；在事件表 `WIRING` 中追加事件，并把识别字符串改为品牌常量。
- **`codenotch-hook`**：复用其读取端口和 token、获取父进程 PID、构造请求的代码；新增 `permission` 分支。
- **`main.rs::broadcast` / Tauri 的 `state` 事件**：前端已监听 `state`，新增的数据直接附在 `Snapshot` 上，不另建事件。
- **上游"偷看"机制**（会话结束或需要处理时自动展开 5 秒）：审批到达时复用它展开灵动岛。
- **`#pillContourStroke`（胶囊的矢量轮廓）**：流光边框直接在这条 SVG 路径上做动画，不另画一层。
- **上游的全屏收起逻辑（`fullscreen.rs`）**：满足 Requirement 4.3，无需改动。

### Integration Points
- **Claude Code `settings.json`**：新增 `PermissionRequest`（带 `timeout` 和 `onFailure: "continue"`）与 `StopFailure` 两个事件。
- **本地 Claude Code 版本**：当前为 2.1.332。`onFailure` 需要 ≥ 2.1.295，满足。
- **数据目录**：`%APPDATA%\AgentIsland\`（`config.json`、`auth_token`、日志），不迁移、不读取 `%APPDATA%\codenotch\`。

## Architecture

```mermaid
sequenceDiagram
    participant CC as Claude Code
    participant H as agentisland-hook.exe (permission)
    participant S as server.rs 事件服务
    participant Q as dc::approval 队列
    participant UI as notch.html + ui/agentisland
    CC->>H: PermissionRequest (stdin JSON)
    H->>S: POST /permission (token, ppid, body)
    S->>Q: enqueue(req) → (id, Receiver)
    S-->>S: 把 tiny_http Request 移交给等待线程（不阻塞主循环）
    Q->>UI: broadcast → Snapshot.approvals
    UI->>Q: invoke dc_approval_decide(id, decision)
    Q-->>S: 等待线程通过 Receiver 收到 decision
    S->>H: 200 + decision JSON
    H->>CC: stdout: hookSpecificOutput.decision
    Note over H,CC: 超时 / 应用未运行 / 被取消 → 不输出、退出码 0 → 回到终端审批
```

**关键约束**：上游事件服务是**单线程顺序处理**请求的（`for req in server.incoming_requests()`）。如果 `/permission` 在主循环里等待，其他所有事件都会被卡住。所以必须把 `Request` 对象移交给独立线程去等待（tiny_http 的 `Request` 是 `Send`）。并发等待的线程数以队列上限（32）为界，超出直接返回"回落"。

### Modular Design Principles
- `dc/approval/queue.rs`：纯数据结构与超时逻辑，不依赖 Tauri，可以单测。
- `dc/approval/summary.rs`：根据 `tool_name`/`tool_input` 生成摘要和危险标记，是纯函数。
- `dc/approval/http.rs`：处理 `/permission` 请求、长轮询线程。
- `dc/approval/commands.rs`：Tauri command，给前端调用。
- 前端 `ui/agentisland/island.js` 只负责渲染和发起命令，状态以 Rust 侧为准。

## Components and Interfaces

### C1. `agentisland-brand` crate（新）
- **用途**：品牌常量的唯一来源。
- **接口**：
  ```rust
  pub const APP_NAME: &str = "AgentIsland";
  pub const DATA_DIR: &str = "AgentIsland";          // %APPDATA%\AgentIsland
  pub const DEFAULT_PORT: u16 = 48677;               // 上游为 48666
  pub const HOOK_BIN: &str = "agentisland-hook";     // 也用于 settings.json 中识别自己的条目
  pub const TOKEN_HEADER: &str = "X-AgentIsland-Token";
  pub const RELEASE_REPO: &str = "xw9114/AgentIsland";
  pub const INSTALLER_NAME: &str = "AgentIsland-Setup.exe";
  ```
- **依赖**：无。
- **改动点**：上游中所有 `join("codenotch")`、`48666`、`codenotch-hook`、`X-Codenotch-Token`、`vinzdg/codenotch`、`Codenotch-Setup.exe`（集中在 `config.rs`、`server.rs`、`doctor.rs`、`watcher.rs`、`hooks_install.rs`、`updater.rs`、`focus.rs`、`main.rs` 和 hook 程序中）改为引用这些常量。

### C2. 界面文案改名（构建期替换）
- **用途**：界面中有约 150 处 "Codenotch"（`settings.html` 130 处、`i18n.rs` 14 处等）。直接改这些上游文件会让每次合并都冲突。
- **方案**：
  - **HTML**：新增 `scripts/rebrand.mjs`，构建前把 `ui/` 复制到 `ui-dist/`，同时把用户可见的 "Codenotch" 替换成 "AgentIsland"；`tauri.conf.json` 的 `frontendDist` 改为 `ui-dist`。上游 `ui/` 源文件保持原样，只有我们新增的挂载行除外。
  - **Rust 文案**（`i18n.rs`、`tray.rs` 等）：直接替换为 `brand::APP_NAME`，或在 `format!` 中引用它。数量有限，接受这部分合并冲突。
  - "关于"页与 LICENSE 保留上游版权和链接（Requirement 1.1）。
- `ui-dist/` 加入 `.gitignore`。

### C3. 状态层扩展（修改 `state.rs`，挂钩式）
- **新增常量**：`ST_ERROR = "error"`。
- **`Session` 新增字段**：`unread: bool`、`error: String`（`StopFailure` 的错误类型）。
- **事件分支**：
  - `"stop_failure"`：`state = error`，`error = ev.message`（错误类型由 server 的 `parse` 从 `error` 字段取出）。
  - `"done"`：在原逻辑之外设置 `unread = true`。
  - `"running"`：在原逻辑之外清空 `error`，`unread` **不清**（Requirement 5.3）。
- **`ack_done` 扩展**：在原有清除逻辑之外，同时清除 `unread`，并把 `error` 状态改回 `idle`。
- **`Snapshot` 新增字段**：
  - `island: String`：灵动岛整体状态，优先级 `attention > error > running > idle`；
  - `unread: usize`：未读会话数；
  - `approvals: Vec<ApprovalView>`：由 `broadcast` 从队列中填入。
- 上游的 `agg` 字段**保持不变**，供上游界面继续使用。

### C4. 审批队列 `dc::approval::queue`（新）
- **用途**：管理挂起的审批请求，负责超时、取消和决定回传。
- **接口**：
  ```rust
  pub struct ApprovalQueue { /* Mutex<VecDeque<Pending>>, 上限 32 */ }
  impl ApprovalQueue {
      pub fn enqueue(&self, req: ApprovalRequest) -> Option<(String /*id*/, Receiver<Decision>)>; // 满了返回 None
      pub fn decide(&self, id: &str, d: Decision) -> bool;            // id 不存在或已失效时返回 false
      pub fn cancel_session(&self, session_id: &str) -> usize;        // 会话有新事件时调用
      pub fn expire(&self, now_ms: u64) -> usize;                     // 清理超时的请求
      pub fn views(&self) -> Vec<ApprovalView>;                       // 供前端渲染（已脱敏）
  }
  ```
- **id**：16 字节随机数的十六进制，用上游已依赖的 `ring::rand`。
- **取消规则**（Requirement 6.8）：同一会话收到 `running`、`done`、`stop_failure` 或 `session_end` 事件时，说明终端里已处理或会话已结束，`cancel_session` 会让对应的等待线程按"回落"返回。

### C5. `/permission` 接口 `dc::approval::http`（新）+ `server.rs` 挂钩
- `server.rs` 主循环中新增一个分支：`url.starts_with("/permission")`。它先走与 `/event` 相同的方法、来源和 token 校验，然后调用 `dc::approval::http::handle(req, &app)` 并 `continue`（`Request` 的所有权交给 handle）。
- **handle 的流程**：
  1. 读取请求体（上限 256 KB），解析出 `session_id`、`cwd`、`tool_name`、`tool_input`、`permission_suggestions`；
  2. 把会话标记为 attention（复用 `store.apply`，事件名为 `attention`，消息为摘要）；
  3. 调用 `enqueue`；
  4. `broadcast`；
  5. 起一个线程执行 `rx.recv_timeout(approval_timeout)`：
     - 收到决定：返回 `200`，响应体为 hook 要输出的 JSON；
     - 超时或取消：返回 `204`（hook 收到后不输出任何内容）；
  6. 结束后再 `broadcast` 一次。
- **超时**：`config.json` 新增 `approval_timeout_secs`，默认 120，取值范围 10–540。

### C6. hook 程序 `permission` 模式（修改 `codenotch-hook`，二进制改名）
- `Cargo.toml` 中加 `[[bin]] name = "agentisland-hook"`；读取端口和 token 的路径改用 brand 常量。
- 当 `argv[1] == "permission"` 时：
  - 发送 `POST /permission?ppid=…`；
  - 写超时 1 秒；读超时为 `approval_timeout_secs + 5` 秒（从 `config.json` 读取，读不到时用 125 秒）；
  - 只有响应是 `200` 且响应体为合法 JSON 时，才把响应体原样写到 stdout；
  - **其他任何情况**（连接失败、204、超时、响应体格式不对）都不输出任何内容，以退出码 0 退出。
- 其他事件的行为与上游完全一致。

### C7. hooks 安装扩展（修改 `hooks_install.rs`）
- `WIRING` 追加：
  - `("StopFailure", false, "stop_failure")`；
  - `("PermissionRequest", true, "permission")`：matcher 为 `"*"`；`timeout` 为 `approval_timeout_secs + 30`；**`onFailure: "continue"`**。
- 显式设置 `onFailure: "continue"` 的原因：官方文档说明，在没有 Git Bash 的 Windows 上，未设置 `onFailure` 的 `PermissionRequest` 命令 hook 失败时**可能会阻止操作**。显式设为 `continue`，保证 hook 出问题时不会拦住你。
- 识别自己条目的字符串改为 `brand::HOOK_BIN`。上游代码里同时识别 `codenotch-hook`、`eatbean-hook`、`pacman-hook`，这几个**必须去掉**，否则卸载时会误删原版 Codenotch 的 hook。
- 设置项 `approval_in_island: bool`（默认 true）：为 false 时不写入 `PermissionRequest` 条目（Requirement 7.5）。
- 状态检测："需更新"指已安装的条目缺少新事件，或 `timeout` 与当前配置不一致。

### C8. 审批摘要 `dc::approval::summary`（新，纯函数）
- `summarize(tool_name, tool_input) -> (summary: String, detail: String, danger: bool)`：
  - **Bash / PowerShell**：取 `command`（`description` 作为副标题）；
  - **Edit / Write / Read**：取 `file_path`；
  - **WebFetch**：取 `url`；
  - **MCP 工具**：显示 `server/tool`；
  - **其他工具**：显示工具名，以及 JSON 的前 200 个字符。
- `detail` 是完整 `tool_input` 的格式化 JSON，截断到 8 KB；只发给前端，不写日志。
- `danger` 由正则匹配，命中以下任意一项即为 true：`rm\s+-[a-z]*r[a-z]*f`、`git\s+push\s+.*(--force|-f\b)`、`git\s+reset\s+--hard`、`Remove-Item.*-Recurse`、`del\s+/s`、`format\s+[a-z]:`、`(curl|wget|iwr).*\|\s*(sh|bash|iex)`、`drop\s+(table|database)`。危险标记只影响显示样式，不替用户做决定。

### C9. Tauri commands（新，`dc::approval::commands`）
- `dc_approval_decide(id: String, action: "allow" | "allow_remember" | "deny", message: Option<String>) -> bool`
- `dc_approval_list() -> Vec<ApprovalView>`：前端初始化时拉取一次。
- `dc_approval_reason_window(id)`：打开一个可聚焦的小窗口 `ui/agentisland/reason.html`，用来输入自定义拒绝理由。原因是灵动岛窗口按上游设计是 `focusable: false`，接收不到键盘输入。
- 已在 `capabilities/default.json` 中放行这些命令。

### C10. 界面层 `ui/agentisland/`（新）+ `notch.html` 挂载
- `notch.html` 末尾只加两行，作为挂载点：
  ```html
  <!-- [agentisland] -->
  <link rel="stylesheet" href="agentisland/island.css"><script src="agentisland/island.js"></script>
  ```
- **island.js** 监听 `state` 事件，读取 `island`、`unread`、`approvals`：
  - **状态配色**：在 `body` 上设置 `data-island="idle|running|error|attention"`，CSS 变量控制胶囊的发光或描边颜色；
    - 默认颜色：空闲 `#8E8E93`、工作中 `#0A84FF`、报错 `#FF453A`、待审批 `#FF9F0A`；可在设置中修改，存入 `config.json`。
    - 形状辅助（Requirement 3.7）：工作中沿用上游的旋转弧，报错显示 "!" 图标，待审批显示流光。
  - **流光边框**：`approvals.length > 0` 或 `island === "attention"` 时，给 `#pillContourStroke` 加上 class `ai-snake`。它的原理是用 `stroke-dasharray` 截出一段亮色光带，再用 CSS `@keyframes` 改变 `stroke-dashoffset`，让光带沿轮廓循环流动，叠加一层渐变色。只有 class 存在时才有动画，没有时零开销。
  - **未读角标**：在胶囊右上角放一个绝对定位的红色圆点，显示数字，超过 9 显示 "9+"；数字为 0 时隐藏。
  - **审批卡片**：插在悬浮卡片的顶部，包括：
    - 标题行"待审批 1/N"、项目名、工具图标；
    - 摘要（等宽字体，危险请求加红色边框）、可展开的详情；
    - 按钮：允许 / 始终允许（仅当有 `permission_suggestions` 时显示）/ 拒绝；
    - 拒绝旁有一个下拉，提供预设理由：「换个方式」「先不要执行」「这一步不需要」「自定义…」；选「自定义…」会打开 reason 窗口。
  - **自动展开**：新审批到达时调用上游的"偷看"接口展开灵动岛，并在有待审批期间保持展开；全部处理完后恢复上游默认行为。
  - **已读判定**：卡片展开并停留 1.5 秒，视为已查看，调用上游的 ack 路径（扩展后同时清除 `unread` 和 `error`）。
- **文案**：在 `island.js` 中维护简体中文和英文两份文案，按 `stateSnap.lang_resolved` 选择。

### C11. 默认位置与 identifier（配置）
- `tauri.conf.json`：
  - `productName` 改为 `AgentIsland`，`identifier` 改为 `com.xw9114.agentisland`，图标换成新的；
  - updater 的 endpoints 指向 `xw9114/AgentIsland`，`pubkey` 暂时保留占位，自动安装处于关闭状态；
  - `frontendDist` 改为 `ui-dist`。
- `config.rs`：`default_notch_edge()` 改为 `"top"`，让默认位置是屏幕顶部居中，更接近"灵动岛"。这是挂钩式修改。
- **单实例锁**：tauri-plugin-single-instance 以 identifier 区分实例，identifier 改了，自然就和原版 Codenotch 隔离了（Requirement 1.3）。

## Data Models

### ApprovalRequest（Rust 内部）
```rust
struct ApprovalRequest {
    session_id: String,
    title: String,              // 项目名，来自 cwd，复用 state.rs 的 title_of
    tool_name: String,
    summary: String,            // 截断到 300 字符
    detail: String,             // 完整 tool_input 的格式化 JSON，截断到 8 KB；不写日志
    danger: bool,
    suggestions: Vec<serde_json::Value>, // permission_suggestions 原样保存
    created_ms: u64,
    expires_ms: u64,
}
```

### ApprovalView（发给前端，Serialize）
```rust
struct ApprovalView {
    id: String, session_id: String, title: String, tool_name: String,
    summary: String, detail: String, danger: bool,
    can_remember: bool,         // 等价于 !suggestions.is_empty()
    created_ms: u64, expires_ms: u64,
}
```

### Decision → hook 输出
| 用户操作 | `/permission` 响应体（hook 原样输出到 stdout） |
|---|---|
| 允许 | `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}` |
| 始终允许 | 同上，`decision` 中多出 `"updatedPermissions": <permission_suggestions 原样>` |
| 拒绝 | `{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"<理由，可为空>"}}}` |
| 超时、取消或应用退出 | HTTP 204，hook 不输出 → 回到终端审批 |

### config.json 新增字段（全部带默认值，旧配置可以兼容读取）
- `approval_in_island: bool = true`
- `approval_timeout_secs: u32 = 120`
- `island_colors: { idle, running, error, attention }`：取上文默认值。

## Error Handling

### Error Scenarios
1. **AgentIsland 未运行或端口不通**
   - **处理**：hook 连接 300 毫秒超时，不输出，以退出码 0 退出。
   - **用户看到**：Claude Code 照常在终端弹出审批框。
2. **用户迟迟不处理（超时）**
   - **处理**：等待线程超时后返回 204，并从队列移除这个请求；卡片消失。
   - **用户看到**：终端弹出审批框。如果 Claude Code 先到达它自己的 `timeout`，按 `onFailure: "continue"` 处理，同样回到终端。
3. **用户在终端里先处理了**
   - **处理**：同一会话的下一个事件（`running` / `done` / `stop_failure` / `session_end`）触发 `cancel_session`，卡片移除，之后再点击返回 false 并忽略。
   - **残留情况**：如果 Claude Code 直接杀掉 hook 进程，而且之后没有新事件，卡片会一直留到超时为止。这在 MVP 中可以接受。
4. **队列已满（超过 32 个）**
   - **处理**：新请求直接返回 204。
   - **用户看到**：多出来的请求在终端审批。
5. **应用在等待中退出或重启**
   - **处理**：TCP 连接断开，hook 读到错误后不输出。
   - **用户看到**：回到终端审批；重启后的队列为空（Reliability 要求）。
6. **伪造的请求（没有 token 或来自浏览器）**
   - **处理**：复用上游的 403 和 401 拒绝逻辑，不进入队列。
7. **请求体格式不对或缺字段**
   - **处理**：宽松解析；缺少 `tool_name` 时显示"未知工具"，仍可审批。请求体超过 256 KB 时截断，不让 `detail` 无限增长。
8. **用量数据源失败**
   - **处理**：沿用上游逻辑，显示 `stale`、`needsAuth` 或 `error`；与审批互不影响。

## Testing Strategy

### Unit Testing
- `approval::queue`：入队、决定、重复决定、未知 id、超时清理、按会话取消、队列满、id 唯一性。
- `approval::summary`：各工具的摘要提取；危险正则的命中与不误伤，例如 `rm -rf node_modules` 应命中，`rm file.txt` 不应命中；截断边界。
- Decision 的序列化：三种决定生成的 JSON 与官方文档的格式逐字段比对，用固定的 JSON 样本测试。
- `state.rs` 扩展：`stop_failure` 进入 error，`running` 清除 error 但保留 unread，`ack_done` 同时清除 unread 和 error，`island` 的优先级计算。
- `hooks_install`：
  - 合并时保留用户已有条目；
  - 卸载只删 `agentisland-hook` 的条目，原版 `codenotch-hook` 的条目要保留，需要专门写一个测试；
  - 关闭 `approval_in_island` 时不写入 `PermissionRequest`；
  - `onFailure` 和 `timeout` 的写入值正确。
- hook 程序：`permission` 模式只在 200 加合法 JSON 时输出，其他情况全部静默（用本地假服务器测试）。
- brand：用 `grep` 写一个测试，确保 `src/` 中不再出现 `join("codenotch")`、`48666`、`codenotch-hook`。

### Integration Testing
- 启动真实的 `server`（随机端口）加队列，模拟 hook 发起 `/permission`：
  - 测试 allow、deny、超时 204 和取消 204 四条路径；
  - **验证等待中的 `/permission` 不阻塞并发的 `/event` 请求**，这是单线程主循环的关键回归点。
- 用 `node --test` 测试 `ui/agentisland/island.js` 的纯函数：角标文本、颜色映射、卡片渲染数据。沿用上游的 `test-*.cjs` 方式。

### End-to-End Testing（手动，按清单执行）
1. 原版 Codenotch 与 AgentIsland 同时运行，两边的状态和 hooks 互不干扰。
2. 让 Claude Code 执行一个需要审批的 Bash 命令：灵动岛 2 秒内出现流光边框和审批卡片；点"允许"后命令执行。
3. 点"拒绝"并选择"先不要执行"：Claude 收到拒绝理由。
4. 点"始终允许"：同类命令不再需要审批（检查 `.claude/settings.local.json` 新增了规则）。
5. 退出 AgentIsland 后再触发审批：终端正常弹出审批框。
6. 不处理，等 120 秒：卡片消失，终端弹出审批框。
7. 在终端先处理：灵动岛上的卡片在下一个事件到达后消失。
8. 两个会话同时请求审批：卡片显示"1/2"，两个请求分别处理，互不串号。
9. 断网或制造限流（`StopFailure`）：灵动岛变成红色并显示错误类型；展开查看后恢复。
10. 任务完成后出现未读角标；展开停留 1.5 秒后清零；会话重新工作时角标不会被误清。
11. 前台有全屏视频时，灵动岛收起；退出全屏后恢复。

## 未纳入 MVP / 后续调研
- Codex 和 Antigravity 是否支持可阻塞的审批 hook：MVP 只显示它们上游已有的"等待中"状态，岛上直接审批暂不支持。
- 应用图标需要你提供或另行设计。MVP 先用临时图标，但不能沿用 Codenotch 的图标。
- 更新签名密钥：发布第一个正式版前生成，届时再打开自动更新。

## 实现偏差（实现阶段记录，以代码为准）

| 设计条目 | 原设计 | 实际实现 | 原因 |
|---|---|---|---|
| C1 品牌常量位置 | `dc/brand.rs` | 独立 workspace crate `agentisland-brand` | hook 程序是另一个 crate，引用不到主程序模块 |
| C2 界面改名 | Node 脚本 `scripts/rebrand.mjs` | `build.rs` 调用 `build/rebrand.rs` | Tauri 在编译期嵌入前端资源，用 Node 脚本的话，单独执行 `cargo build`/`cargo test` 时 `ui-dist` 可能不存在；放进 build.rs 后每次构建都会生成 |
| C10 挂载方式 | 在 `notch.html` 末尾加两行 | 由 `build/rebrand.rs` 的 `INJECTIONS` 只往 `ui-dist/` 里注入，`ui/*.html` 与上游逐字节一致 | 上游测试要求每个页面恰好只有一个 `<script>`；而且源文件不改，合并上游时零冲突 |
| C4/C5 取消规则 | 同一会话的任意后续事件都会取消待审批 | 只有以下三种情况会取消：会话结束（Stop/StopFailure/SessionEnd）；用户提交新提示（UserPromptSubmit）；**同一个调用**的 PostToolUse（按 `match_key` 匹配） | Claude 会并行执行工具调用，按原设计，无关的并行调用会误撤审批卡片 |
| C5 token | 与 `/event` 一致 | `/permission` **始终**要求 token，即使用户关闭了 `require_event_token` | 审批能放行命令执行，安全要求更高 |
| C9 理由窗口 | URL 带 `?id=` | 后端记录目标 id，页面通过 `dc_approval_reason_target` 获取；窗口已存在时复用并重新加载 | App URL 是路径，查询串不保证保留；先关后建同名窗口有竞态 |
| C11 主程序名 | 未提及 | `mainBinaryName: "AgentIsland"` | 默认仍叫 `codenotch.exe`，安装程序会把正在运行的原版 Codenotch 当成自己 |
| 新增 | — | Codex 用量门控 `dc::providers::codex_usage_gate`（没有 `~/.codex/auth.json` 时不显示用量环） | 满足需求 2.3：上游在用户走 API Key 时仍显示一张空卡片 |
| 新增 | — | `hooks_install` 在 settings.json 不是合法 JSON 时拒绝写入，不再覆盖 | 上游会把它当成空文件后覆盖，丢失用户的其他设置 |
| 按钮文案 | "允许并记住" | "始终允许" | 原文案在卡片宽度下会折成两行 |
