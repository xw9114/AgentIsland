# Tasks Document — island-mvp

> 路径约定：未写前缀的路径都相对于 `windows/`。所有 cargo 命令都在 `windows/` 目录下执行。
> 每个任务完成后，都要跑 `cargo test --locked`，保证通过。

## 阶段 0：基线

- [x] 0. 建立上游基线：确认能构建、测试能通过
  - File: `docs/agentisland/baseline.md`（新建，记录结果）
  - 在 `windows/` 下执行 `cargo build --release` 和 `cargo test --locked`，再执行上游的 `node --test *.cjs`，记录通过情况、耗时和工具链版本。
  - Purpose: 后续每一步改动都能和这个基线对比，区分是我们引入的问题还是上游原有的问题。
  - _Leverage: windows/README.md 的构建步骤, .github/workflows/windows.yml_
  - _Requirements: 非功能需求 Reliability_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust/Tauri 构建工程师 | Task: 在 D:\ai_deskcontrol\windows 下用 MSVC 工具链构建上游 Codenotch Windows 版并运行全部测试（cargo test --locked 与 node --test），把结果、失败用例、Rust/Node 版本写入 docs/agentisland/baseline.md | Restrictions: 不修改任何源代码；长时间构建用后台运行并重定向输出；若缺工具链，只记录缺什么并停下询问用户，不自行安装系统级软件 | Success: baseline.md 记录了构建是否成功、测试通过/失败数量和环境版本。开始前在 tasks.md 中把本任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

## 阶段 1：品牌与共存（Requirement 1）

- [x] 1. 新建品牌常量 crate `agentisland-brand`
  - File: `agentisland-brand/Cargo.toml`、`agentisland-brand/src/lib.rs`（新建）、`Cargo.toml`（workspace members）
  - 定义 design.md C1 中的全部常量（APP_NAME、DATA_DIR、DEFAULT_PORT=48677、HOOK_BIN、TOKEN_HEADER、RELEASE_REPO、INSTALLER_NAME），零依赖。
  - Purpose: 品牌信息只在这一处定义。
  - _Leverage: design.md C1_
  - _Requirements: 1.2, 1.4_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 创建零依赖的 workspace crate agentisland-brand，导出 design.md C1 列出的常量，并加入 windows/Cargo.toml 的 members；为常量写简短文档注释说明用途 | Restrictions: 不引入任何依赖；不改上游其他文件；常量值必须与 design.md 一致 | Success: cargo build 通过，主程序与 hook 程序都能依赖它。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 2. 主程序：数据目录、端口、token 请求头改用品牌常量
  - File: `codenotch/Cargo.toml`（加 brand 依赖）、`codenotch/src/config.rs`、`codenotch/src/server.rs`
  - 把 `config_path()` 和 `auth_token_path()` 中的 `"codenotch"` 改为 `brand::DATA_DIR`；`default_port()` 改为 `brand::DEFAULT_PORT`；server 校验的 token 请求头名改为 `brand::TOKEN_HEADER`。同步修改相关单元测试里的端口和请求头。
  - Purpose: 与原版 Codenotch 的配置、token、端口隔离。
  - _Leverage: config.rs:395/457, server.rs:10 与 is_authorized_headers_
  - _Requirements: 1.2, 1.3_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者，熟悉 Tauri | Task: 让主程序的数据目录、默认端口和 token 请求头改用 agentisland-brand 常量，每处修改用 // [agentisland] 标注 | Restrictions: 只做挂钩式最小修改；不改变 token 生成算法和来源校验逻辑；不迁移或读取 %APPDATA%\codenotch | Success: 测试全部通过；运行时只读写 %APPDATA%\AgentIsland；grep 不到 join("codenotch") 和 48666（测试样本除外）。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 3. 主程序：其余品牌引用（日志目录、自启动项、窗口类名、进程识别）
  - File: `codenotch/src/doctor.rs`、`codenotch/src/watcher.rs`、`codenotch/src/autostart.rs`、`codenotch/src/taskbar_native.rs`、`codenotch/src/focus.rs`、`codenotch/src/main.rs`
  - watch.log 路径改用 DATA_DIR；**自启动注册表项名 `NAME` 改为 APP_NAME**（否则会与原版 Codenotch 的开机自启项互相覆盖）；原生窗口类名 `CodenotchNativeTaskbar` 改为 `AgentIslandNativeTaskbar`；`focus.rs:235` 和 `main.rs:2093` 中排除自身进程时用的 `"codenotch"` 改为小写的 APP_NAME。
  - Purpose: 两个应用同时运行时不互相覆盖、不误认对方的窗口和进程。
  - _Leverage: 上述文件中 grep "codenotch|Codenotch" 的结果_
  - _Requirements: 1.2, 1.3_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust/Win32 开发者 | Task: 把上述文件中影响运行时隔离的 codenotch 标识改为 brand 常量，逐处用 // [agentisland] 标注 | Restrictions: 只改运行时标识，不改代码注释里对上游的说明；不重构周边代码 | Success: 测试通过；手动检查注册表 Run 项名为 AgentIsland；与原版 Codenotch 同时运行时，任务栏条带和焦点判断互不干扰。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 4. hook 程序改名并改用品牌路径
  - File: `codenotch-hook/Cargo.toml`、`codenotch-hook/src/main.rs`
  - 加 `[[bin]] name = "agentisland-hook"`，依赖 brand；读取 token 和 config 的路径改为 `%APPDATA%\{DATA_DIR}\…`；默认端口和请求头改用常量；同步修改测试。
  - Purpose: hook 只把事件发给 AgentIsland，可执行文件名与上游区分。
  - _Leverage: codenotch-hook/src/main.rs 现有的 read_token/read_port/build_request_
  - _Requirements: 1.4_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 让 hook 程序生成 agentisland-hook.exe，所有路径、端口和请求头改用 brand 常量 | Restrictions: 除 brand 外保持零依赖；不改变"约 2 秒内退出、失败静默"的行为；本任务不加 permission 模式 | Success: cargo build 产出 agentisland-hook.exe；单元测试断言请求头为 X-AgentIsland-Token。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 5. hooks 安装：只识别自己的条目
  - File: `codenotch/src/hooks_install.rs`
  - `is_ours` 等识别逻辑只匹配 `brand::HOOK_BIN`，**删除对 codenotch-hook、eatbean-hook、pacman-hook 的识别**；exe 路径改为 `agentisland-hook.exe`；补充测试：settings.json 中同时有 codenotch-hook 和 agentisland-hook 时，安装和卸载都不影响 codenotch-hook 的条目。
  - Purpose: 防止卸载 AgentIsland 时误删原版 Codenotch 的 hooks。
  - _Leverage: hooks_install.rs 现有的 load/备份/合并逻辑_
  - _Requirements: 1.4, 7.2_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 修改 hooks_install.rs 的识别规则与 exe 路径，并写出共存场景的单元测试 | Restrictions: 不改变备份和合并语义；本任务不新增事件（任务 15 再做）；测试使用临时目录，不碰真实的 ~/.claude | Success: 新测试证明原版条目在安装、卸载后保持不变；原有测试全部通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 6. 更新器与 Tauri 配置、图标
  - File: `codenotch/src/updater.rs`、`codenotch/tauri.conf.json`、`codenotch/src/trayicon.rs`
  - updater 的 RELEASE_API 和下载地址改用 `brand::RELEASE_REPO` 与 `INSTALLER_NAME`；tauri.conf.json 中 productName 改为 AgentIsland，identifier 改为 `com.xw9114.agentisland`，updater 的 endpoints 指向新仓库，bundle 的 icon 指向 `../agentisland-assets/icons/*`；trayicon.rs 的 `include_bytes!` 改为指向 `agentisland-assets/icons/tray-color.png`。
  - Purpose: 不再提示安装原版 Codenotch，单实例锁和图标都与上游隔离。
  - _Leverage: windows/agentisland-assets/icons/（已生成的临时图标）_
  - _Requirements: 1.1, 1.2, 1.3, 1.5_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Tauri 2 开发者 | Task: 按 design.md C11 修改 tauri.conf.json、updater.rs、trayicon.rs | Restrictions: pubkey 保留占位，不生成签名密钥；不替换 codenotch/icons/ 下的上游二进制文件，而是改为引用 agentisland-assets；updater 的单元测试样本同步更新 | Success: 构建出的安装包名、托盘图标、单实例锁都是 AgentIsland 自己的；updater 测试通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 7. Rust 中用户可见的文案改名
  - File: `codenotch/src/tray.rs`、`codenotch/src/i18n.rs`、`codenotch/src/taskbar.rs`、`codenotch/src/claude_auth.rs`、`codenotch/src/copilot.rs`、`codenotch/src/doctor.rs`、`codenotch/src/main.rs`
  - 把托盘提示、窗口标题、登录窗口标题、User-Agent、提示文字、doctor 标题、启动失败信息中的 "Codenotch" 改为 `brand::APP_NAME`（无法用 `concat!` 的地方改用 `format!`）。
  - Purpose: 界面上不出现 Codenotch（Requirement 1.1）。
  - _Leverage: 本文件列出的 grep 结果_
  - _Requirements: 1.1_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 替换 Rust 代码中所有用户可见的 Codenotch 文案为 brand::APP_NAME | Restrictions: 不改代码注释；不改 i18n 的键（键是英文原文，用于匹配）而只改值，若键本身含 Codenotch，需同步修改所有引用处；保持各语言翻译完整 | Success: 运行时托盘、窗口标题、doctor 输出都显示 AgentIsland；测试通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 8. 前端构建期改名脚本 `rebrand.mjs`
  - File: `scripts/rebrand.mjs`（新建）、`codenotch/tauri.conf.json`（build 配置）、仓库根目录 `.gitignore`
  - 脚本把 `codenotch/ui/` 复制到 `codenotch/ui-dist/`，替换用户可见的 "Codenotch"；保留"关于"区域中上游版权和链接的原文（通过白名单标记识别）；脚本可重复运行。tauri.conf.json 的 `frontendDist` 改为 `ui-dist`，并设置 `beforeDevCommand` 和 `beforeBuildCommand` 调用该脚本；`ui-dist/` 加入 `.gitignore`。
  - Purpose: 不修改上游 HTML 源文件也能完成界面改名，降低合并冲突。
  - _Leverage: design.md C2_
  - _Requirements: 1.1_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Node.js 工具开发者 | Task: 编写零依赖的 Node 脚本完成 ui/ → ui-dist/ 的复制与文案替换，并接入 Tauri 构建 | Restrictions: 只用 Node 内置模块；不修改 ui/ 源文件；不替换 URL、文件名、CSS 类名、JS 标识符中的 codenotch（只替换显示文本），对替换规则写测试 | Success: 生成的 ui-dist 中用户可见文本不含 Codenotch，上游链接和版权保留；node --test 通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 9. 品牌守卫测试与默认位置
  - File: `codenotch/src/config.rs`（default_notch_edge 改为 "top"）、`codenotch/tests/brand_guard.rs`（新建）
  - 默认位置改为顶部居中；新增集成测试扫描 `src/`，确保不再出现 `join("codenotch")`、`48666`、`"codenotch-hook"`、`X-Codenotch-Token`、`vinzdg/codenotch/releases`（测试样本和注释可加白名单）。
  - Purpose: 防止以后合并上游时把品牌标识悄悄带回来。
  - _Leverage: config.rs:197_
  - _Requirements: 1.2, 1.3_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 测试工程师 | Task: 修改默认位置并编写品牌守卫测试 | Restrictions: 白名单要精确到文件和行内容，不能整体放过某个文件；默认位置只改默认值，已有用户配置不受影响 | Success: 守卫测试通过；故意加入 48666 时测试失败。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

## 阶段 2：状态层（Requirement 3、5）

- [x] 10. 状态机：报错状态、未读标记、灵动岛整体状态
  - File: `codenotch/src/state.rs`、`codenotch/src/server.rs`（parse 时从 `error` 字段取错误类型）
  - 按 design.md C3：新增 `ST_ERROR`；Session 新增 `unread` 和 `error`；处理 `stop_failure` 事件；`done` 置为未读；`running` 清除 error 但保留 unread；`ack_done` 同时清除 unread 和 error；Snapshot 新增 `island`（优先级 attention > error > running > idle）与 `unread`。上游的 `agg` 字段保持不变。补充单元测试。
  - Purpose: 为状态配色和未读角标提供数据。
  - _Leverage: state.rs 现有的 apply/ack_done/snapshot_
  - _Requirements: 3.1–3.5, 5.1–5.4_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 按 design.md C3 扩展状态机并补齐单元测试 | Restrictions: 不改变上游四态的原有语义和 agg 字段；新增分支用 // [agentisland] 标注；首次读取不产生未读（沿用上游规则） | Success: 新增测试覆盖 stop_failure、未读保留、ack 清除、island 优先级；上游测试全部通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

## 阶段 3：审批（Requirement 6、7）

- [x] 11. `dc` 模块骨架与配置字段
  - File: `codenotch/src/dc/mod.rs`（新建）、`codenotch/src/main.rs`（加 `mod dc;` 和初始化调用）、`codenotch/src/config.rs`（新增 approval_in_island、approval_timeout_secs、island_colors，带默认值和范围限制）
  - Purpose: 为审批与界面扩展提供挂载点和配置。
  - _Leverage: config.rs 现有的 serde default 写法与 clamp 函数_
  - _Requirements: 6.7, 7.5, 3.6_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust/Tauri 开发者 | Task: 创建 dc 模块入口（init 函数、命令注册的集中点），在 main.rs 中挂钩一次；在 config.rs 中新增三个配置字段 | Restrictions: main.rs 只加最少的行；旧 config.json 缺字段时必须能正常读取；approval_timeout_secs 限制在 10–540 之间 | Success: 构建通过；读旧配置的测试通过；新字段的默认值正确。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 12. 审批摘要与危险命令识别
  - File: `codenotch/src/dc/approval/summary.rs`（新建）、`codenotch/src/dc/approval/mod.rs`（新建）
  - 实现 design.md C8 的 `summarize`，附带单元测试（各工具的摘要、截断、危险正则命中与不误伤）。危险匹配不依赖 regex crate，用手写匹配，以免新增依赖。
  - Purpose: 让审批卡片一眼看清 agent 要做什么。
  - _Leverage: state.rs 中的 truncate、title_of_
  - _Requirements: 6.2_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 实现纯函数 summarize(tool_name, tool_input) -> (summary, detail, danger) 及其测试 | Restrictions: 不新增第三方依赖；detail 截断到 8 KB；不在任何地方记录 detail 日志 | Success: 测试覆盖 Bash、PowerShell、Edit、Write、WebFetch、MCP 和未知工具；rm -rf node_modules 命中危险，rm a.txt 不命中。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 13. 审批队列与决定序列化
  - File: `codenotch/src/dc/approval/queue.rs`（新建）
  - 实现 design.md C4 的 ApprovalQueue（容量上限 32、随机 id、decide、cancel_session、expire、views）和 Decision → hook 输出 JSON 的序列化。附带单元测试，其中三种决定生成的 JSON 要与官方文档的格式逐字段一致。
  - Purpose: 审批的核心数据结构，不依赖 Tauri，可以独立测试。
  - _Leverage: ring::rand（上游已依赖）_
  - _Requirements: 6.3–6.8_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 并发编程开发者 | Task: 用 Mutex + std::sync::mpsc 实现审批队列，并写序列化代码 | Restrictions: 不依赖 tauri 和 tokio；一个决定只能生效一次；队列满时 enqueue 返回 None | Success: 单元测试覆盖入队、决定、重复决定、未知 id、超时、按会话取消、队列满、id 唯一；JSON 样本测试通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 14. `/permission` 长轮询接口
  - File: `codenotch/src/dc/approval/http.rs`（新建）、`codenotch/src/server.rs`（新增路由分支；在 /event 处理中调用 cancel_session）
  - 按 design.md C5 实现：复用来源校验和 token 校验；把 Request 交给等待线程；有决定时返回 200 和 JSON，超时或取消时返回 204；会话收到 running/done/stop_failure/session_end 事件时取消该会话的待审批请求。集成测试：随机端口启动服务，验证 allow、deny、超时、取消四条路径，并验证**等待中的 /permission 不阻塞并发的 /event**。
  - Purpose: 打通审批链路的服务端。
  - _Leverage: server.rs 的 is_forbidden/is_authorized、store.apply、crate::broadcast_
  - _Requirements: 6.1, 6.7, 6.8, 6.9_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 网络编程开发者 | Task: 实现 /permission 接口及 server.rs 中的挂钩 | Restrictions: 主循环中绝不阻塞；校验逻辑与 /event 完全一致；请求体上限 256 KB；日志中不输出 tool_input | Success: 四条路径的集成测试和不阻塞测试全部通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 15. 给前端的审批命令与状态广播
  - File: `codenotch/src/dc/approval/commands.rs`（新建）、`codenotch/src/main.rs`（在 broadcast 中填入 approvals，在 generate_handler 中注册命令）、`codenotch/capabilities/default.json`
  - 实现 `dc_approval_decide`、`dc_approval_list`；Snapshot.approvals 由队列的 views() 填入；在 capability 中放行这些命令。
  - Purpose: 让灵动岛能显示审批请求并回传决定。
  - _Leverage: main.rs::broadcast, generate_handler!_
  - _Requirements: 6.3–6.6_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Tauri 2 开发者 | Task: 实现审批相关的 Tauri 命令并接入广播 | Restrictions: 命令参数严格校验（action 只能是三个值之一，message 不超过 500 字符）；不向前端暴露 suggestions 原文以外的内部字段 | Success: 前端可以通过 invoke 完成一次决定；单元测试覆盖参数校验。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 16. hook 程序 `permission` 模式
  - File: `codenotch-hook/src/main.rs`
  - 按 design.md C6 实现：读超时为 approval_timeout_secs + 5 秒；只有收到 200 且响应体是合法 JSON 时才输出到 stdout，其他所有情况静默并以退出码 0 退出。测试：在本地起假服务器，分别返回 200+JSON、200+非法内容、204，以及模拟连接拒绝。
  - Purpose: 打通审批链路的 Claude Code 一侧。
  - _Leverage: 现有的 send/build_request/read_port_
  - _Requirements: 6.1, 6.3, 6.4, 6.7_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 为 hook 程序新增阻塞式的 permission 模式 | Restrictions: 除 brand 外保持零依赖（JSON 合法性只做轻量检查：首个非空白字符为 `{` 且能完整读取）；其他事件的行为完全不变；任何错误都不能让退出码非 0 | Success: 假服务器测试的四种情况全部符合预期。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 17. hooks 安装：新增 StopFailure 与 PermissionRequest
  - File: `codenotch/src/hooks_install.rs`
  - WIRING 追加 `StopFailure`；`PermissionRequest` 的 matcher 为 `*`，`timeout` 为 approval_timeout_secs + 30，并设置 `onFailure: "continue"`；`approval_in_island=false` 时不写入 PermissionRequest；状态检测区分"未安装 / 已安装 / 需更新"。补充测试。
  - Purpose: 一键安装或卸载审批所需的 hooks。
  - _Leverage: 任务 5 修改后的 hooks_install.rs_
  - _Requirements: 7.1–7.5_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Rust 开发者 | Task: 扩展 hooks 安装逻辑并补测试 | Restrictions: 写入前必须备份；保留用户其他条目；测试用临时目录 | Success: 测试验证写入的 JSON 中 timeout 和 onFailure 正确、开关生效、需更新判定准确。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

## 阶段 4：界面（Requirement 3–6）

- [x] 18. 状态配色、流光边框、未读角标
  - File: `codenotch/ui/agentisland/island.css`、`codenotch/ui/agentisland/island.js`（新建）、`codenotch/ui/notch.html`（末尾加两行挂载代码）
  - 监听 `state` 事件：设置 `body[data-island]`；颜色从配置读取（默认值见 design.md C10）；报错时显示 "!" 图标；有待审批时给 `#pillContourStroke` 加上 `ai-snake` 动画；右上角角标在超过 9 时显示 "9+"。所有纯函数（颜色映射、角标文本）导出，供测试使用。
  - Purpose: 不展开也能看懂状态。
  - _Leverage: notch.html 中的 stateSnap、#pillContourStroke、上游配色变量_
  - _Requirements: 3.1–3.7, 4.1–4.4, 5.1_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: 前端开发者，擅长 CSS 动画与 SVG | Task: 在独立文件中实现状态配色、流光边框和未读角标，并通过两行代码挂载进 notch.html | Restrictions: 不修改 notch.html 的其他内容；动画只用 CSS（stroke-dashoffset），没有待审批时不运行动画；深色和浅色主题都要清晰可辨 | Success: 四种状态视觉可区分（含非颜色提示）；没有审批时 CPU 接近 0；纯函数测试通过。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 19. 审批卡片与自动展开、已读判定
  - File: `codenotch/ui/agentisland/island.js`、`codenotch/ui/agentisland/island.css`
  - 在悬浮卡片顶部渲染审批卡片：显示"待审批 1/N"、项目名、工具名、摘要（危险请求加红框）、可展开详情；按钮为允许 / 始终允许 / 拒绝，拒绝附预设理由。新审批到达时调用上游的"偷看"机制展开，并在有待审批期间保持展开。卡片展开停留 1.5 秒后调用上游的 ack 路径。提供简体中文和英文文案。
  - Purpose: 在灵动岛上完成审批。
  - _Leverage: notch.html 的 card 与 renderCard、上游 peek 和 ack_scan 的调用方式_
  - _Requirements: 5.2, 6.2–6.6_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: 前端开发者 | Task: 实现审批卡片的交互，通过 invoke('dc_approval_decide') 回传决定 | Restrictions: 所有动态文本用 textContent 写入，防止注入；不改变上游卡片的其他内容；决定一次后立即禁用按钮，防止重复点击 | Success: 手动验证一次允许、一次拒绝和两个请求排队都正确；中英文文案完整。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 20. 自定义拒绝理由窗口
  - File: `codenotch/ui/agentisland/reason.html`（新建）、`codenotch/src/dc/approval/commands.rs`（新增 dc_approval_reason_window）
  - 打开一个可聚焦的小窗口，输入理由后提交；对应的请求已失效时提示并自动关闭。
  - Purpose: 弥补灵动岛窗口无法输入文字的限制。
  - _Leverage: 上游 carry.html 的独立小窗口写法_
  - _Requirements: 6.4_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: Tauri 2 开发者 | Task: 实现理由输入窗口及打开它的命令 | Restrictions: 理由限制在 500 字符以内；窗口只能用于当前那一个审批 id；关闭窗口不算拒绝 | Success: 输入理由后 Claude 收到对应 message；请求已失效时窗口正确提示。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 21. 设置页扩展：审批开关、超时、配色、hooks 状态
  - File: `codenotch/ui/agentisland/settings-ext.js`（新建）、`codenotch/ui/settings.html`（末尾加一行挂载代码）、`codenotch/src/dc/mod.rs`（读写这三个配置的命令）
  - Purpose: 用户可以自己调整 Requirement 3.6 和 7.4/7.5 涉及的选项。
  - _Leverage: settings.html 现有的分区样式与 hooks 安装按钮_
  - _Requirements: 3.6, 7.4, 7.5_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: 前端开发者 | Task: 以注入脚本的方式在设置页的 Hooks 区域下方增加 AgentIsland 分区 | Restrictions: 不改写 settings.html 的现有结构；修改审批开关或超时后，提示用户点"重新安装 hooks" | Success: 修改的配置能保存并在重启后生效；hooks 状态显示准确。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 22. 前端纯函数测试
  - File: `test-agentisland-island.cjs`（新建，放在 windows/ 下，与上游测试同一位置）
  - 测试颜色映射、角标文本（0 / 1 / 9 / 10 → 9+）、审批卡片数据整理、文案选择。
  - Purpose: 防止界面逻辑回归。
  - _Leverage: 上游 test-*.cjs 的写法_
  - _Requirements: 3.5, 5.1, 6.6_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: 前端测试工程师 | Task: 用 node --test 为 island.js 导出的纯函数编写测试 | Restrictions: 不引入测试框架依赖；不依赖真实的 Tauri 环境 | Success: node --test 全部通过，CI 中也会运行这些测试。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

## 阶段 5：验证与交付

- [x] 23. 用量面板验证（Requirement 2）
  - File: `docs/agentisland/usage-check.md`（新建）
  - 在本机运行 `agentisland.exe doctor` 并实际观察：Claude 卡片的两个窗口和重置时间正确；Antigravity（Gemini）卡片显示或给出明确的未安装提示；没有 `~/.codex/auth.json` 时不显示 Codex 卡片；断网时显示 stale，不显示编造的数字。
  - Purpose: 确认沿用上游的 providers 在改名后仍然可用。
  - _Leverage: 上游 doctor 子命令_
  - _Requirements: 2.1–2.6_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: QA 工程师 | Task: 按清单验证用量面板，把结果写入 usage-check.md（凭证、token、百分比原值一律打码） | Restrictions: 不提交任何凭证；发现问题记录下来并停下询问，不自行修改 provider 逻辑 | Success: 清单每一项都有结论，附带截图路径或日志摘要。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_

- [x] 24. 构建安装包与端到端手动验证
  - File: `docs/agentisland/island-mvp-e2e.md`（新建）、`.github/workflows/windows-package.yml`（产物名改为 AgentIsland）
  - 构建 NSIS 安装包；逐项执行 design.md「End-to-End Testing」中的 11 项清单并记录结果；CI 产物名改为 AgentIsland-Setup.exe。
  - Purpose: MVP 交付验收。
  - _Leverage: 上游 windows-package.yml_
  - _Requirements: 全部_
  - _Prompt: Implement the task for spec island-mvp, first run spec-workflow-guide to get the workflow guide then implement the task: Role: 发布工程师兼 QA | Task: 构建安装包并完成端到端验证清单 | Restrictions: 不发布 GitHub Release（只在本地构建）；验证中需要真实执行危险命令的场景，用无害命令代替，例如在临时目录里 rm -rf；记录要如实，失败项不得标为通过 | Success: e2e 文档 11 项都有结果；全部通过，或列出遗留问题交给用户决定。开始前把任务标为 [-]，完成后用 log-implementation 记录，再标为 [x]_
