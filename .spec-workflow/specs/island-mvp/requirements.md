# Requirements Document — island-mvp

## Introduction

AgentIsland 的第一个可用版本（MVP）。在 fork 自 Codenotch Windows（v1.27.0）的代码基础上完成以下工作：

1. **改名与共存**：改成 AgentIsland，并能与原版 Codenotch 同时运行；
2. **订阅用量**：显示 Claude 与 Gemini（经 Antigravity）的用量；
3. **状态颜色**：用颜色表示本机 agent 的状态：工作中、空闲、报错、待审批；
4. **审批流光边框**：agent 等待审批时，灵动岛出现"蛇皮框"式的流光边框；
5. **完成角标**：任务完成后，右上角出现未读角标（类似 QQ 新消息）；
6. **岛上审批**：Claude Code 的权限请求可以在灵动岛上直接点"允许 / 拒绝"。

MVP 只覆盖**本机**的 agent。VPS 相关功能属于 V2 及以后。

## Alignment with Product Vision

- 对应 product.md 的 Key Features 1–3 与分期规划中的 MVP 行。
- 践行"不打扰"原则：平时是小胶囊，只在审批、报错、完成时吸引注意。
- 践行"安全优先"原则：审批通道只接受本机经认证的请求，失败时安全回落到终端审批。
- 践行"数据源可降级"原则：用量读取失败时只影响对应卡片。

## Requirements

### Requirement 1：改名与共存

**User Story:** 作为用户，我希望这个工具以 AgentIsland 的名字运行，并能与原版 Codenotch 同时安装运行，这样两者不会互相干扰，也不会侵犯原作者的品牌。

#### Acceptance Criteria

1. WHEN 应用启动 THEN 托盘提示、设置窗口标题、安装包名称 SHALL 显示 "AgentIsland"，界面中不得出现 "Codenotch" 字样；"关于"页和 LICENSE 中保留上游 MIT 版权声明与出处链接。
2. WHEN 应用启动 THEN 系统 SHALL 使用独立的 Tauri identifier `com.xw9114.agentisland`、数据目录 `%APPDATA%\AgentIsland`、与上游不同的默认事件端口。
3. IF 原版 Codenotch 正在运行 THEN AgentIsland SHALL 仍能正常启动，且两者的事件、配置、单实例锁互不影响。
4. WHEN 用户安装 hooks THEN 系统 SHALL 写入名为 `agentisland-hook.exe` 的命令，且只把包含该名字的条目识别为自己的；不得修改或删除 Codenotch 或用户自己的 hook 条目。
5. WHEN 构建产物 THEN 应用图标 SHALL 替换为 AgentIsland 自有图标，不使用 Codenotch 的图标与横幅。

### Requirement 2：订阅用量面板

**User Story:** 作为同时订阅 Claude 和 Google AI（Gemini）的用户，我希望鼠标划过灵动岛就看到两者的用量和重置时间，这样不用逐个打开网站。

#### Acceptance Criteria

1. WHEN 本机存在 Claude Code 官方登录凭证 THEN 灵动岛 SHALL 显示 Claude 的当前会话窗口和每周窗口的已用比例与重置时间（沿用上游实现）。
2. WHEN 本机安装并登录了 Antigravity THEN 灵动岛 SHALL 显示 Gemini 模型的额度窗口与重置时间（沿用上游 Antigravity provider）。
3. IF 本机没有 `~/.codex/auth.json`（Codex 通过 API Key / 中转站使用）THEN 系统 SHALL 不显示 Codex 订阅额度卡片，也不报错。
4. WHEN 鼠标悬停在某个用量环上 THEN 系统 SHALL 显示悬浮卡片，列出各额度窗口、重置倒计时和读取时间。
5. IF 某个数据源读取失败或数据过期 THEN 该卡片 SHALL 显示 `stale` / `needsAuth` / `error` 状态，不得显示编造或过期的百分比；其他卡片不受影响。
6. 用量轮询 SHALL 遵守上游的最小间隔与 429 退避规则，不得为了显示更快而加密轮询。

### Requirement 3：agent 状态颜色

**User Story:** 作为用户，我希望不展开灵动岛、只看颜色就知道本机 agent 在干活、空闲、出错还是在等我，这样可以决定要不要切过去看。

#### Acceptance Criteria

1. WHEN 任一本机 Claude Code 会话正在执行（收到 `UserPromptSubmit` / `PreToolUse` / `PostToolUse` 之后、`Stop` 之前）THEN 灵动岛 SHALL 显示"工作中"配色。
2. WHEN 没有会话在工作、等待或报错 THEN 灵动岛 SHALL 显示"空闲"配色。
3. WHEN 某会话因 API 错误结束（Claude Code 的 `StopFailure` 事件，如 `rate_limit`、`authentication_failed`、`server_error`）THEN 灵动岛 SHALL 显示"报错"配色，悬浮卡片中显示该会话名称和错误类型。
4. WHEN 用户查看了报错会话（展开灵动岛或点击该会话）或该会话重新开始工作 THEN 报错状态 SHALL 清除。
5. IF 多个会话处于不同状态 THEN 灵动岛整体颜色 SHALL 按优先级取最高者：待审批 > 报错 > 工作中 > 空闲。
6. 各状态的颜色 SHALL 在设置中可调整，默认值由设计文档给出，并保证深色、浅色主题下都可辨识。
7. IF 状态只能依赖颜色区分 THEN 系统 SHALL 同时提供形状或动画差异（如工作中的旋转弧、报错的图标），保证色弱用户可辨识。

### Requirement 4：审批流光边框

**User Story:** 作为用户，我希望 agent 在等我审批时，灵动岛边缘出现明显的流光边框，这样即使我在看别的窗口也能注意到。

#### Acceptance Criteria

1. WHEN 有至少一个待处理的审批请求（经 Requirement 6 的审批通道，或 Claude Code 的 `Notification` 中 `permission_prompt` 类提醒）THEN 灵动岛 SHALL 在边框上显示沿轮廓流动的动画光带（"蛇皮框"）。
2. WHEN 所有待审批请求都已处理、超时或被取消 THEN 流光边框 SHALL 在 1 秒内消失。
3. IF 前台有全屏应用（视频、游戏、演示）THEN 流光边框 SHALL 遵循上游的全屏收起规则，不遮挡全屏内容，但胶囊仍保留提示色。
4. 流光动画 SHALL 在空闲时不占用 CPU；审批状态下的动画开销不应导致常驻 CPU 明显上升（目标见非功能需求）。

### Requirement 5：完成未读角标

**User Story:** 作为用户，我希望 agent 做完任务后，灵动岛右上角出现像 QQ 新消息一样的角标，这样我离开一会儿回来也知道有结果待看。

#### Acceptance Criteria

1. WHEN 某会话正常结束一轮（Claude Code 的 `Stop` 事件）THEN 灵动岛右上角 SHALL 显示未读角标，并显示未读数量（大于 9 时显示 "9+"）。
2. WHEN 用户展开灵动岛并查看了对应会话，或点击会话条目跳转到其终端 THEN 该会话的未读状态 SHALL 清除，角标数量相应减少。
3. IF 会话在用户查看前又开始了新一轮工作 THEN 该会话的未读状态 SHALL 保留，直到被查看。
4. WHEN 应用刚启动 THEN 系统 SHALL 不为已有会话生成未读角标（沿用上游"首次读取不算状态转换"的规则）。
5. 角标的提示音与弹出 SHALL 可以在设置中分别关闭（沿用上游开关）。

### Requirement 6：在灵动岛上直接审批（Claude Code）

**User Story:** 作为用户，我希望 Claude Code 请求权限时，直接在灵动岛上看到它要做什么并点"允许"或"拒绝"，这样不用切回终端，agent 也不会因为没人理而空转。

#### Acceptance Criteria

1. WHEN Claude Code 触发 `PermissionRequest` hook THEN hook 程序 SHALL 把请求（会话、工作目录、`tool_name`、`tool_input`、`permission_suggestions`）转发给 AgentIsland，并在 2 秒内出现在灵动岛的审批卡片上。
2. 审批卡片 SHALL 显示：所属会话或项目名、工具名、关键参数摘要（如 Bash 命令、要编辑的文件路径），长内容可展开查看完整内容。
3. WHEN 用户点击"允许" THEN hook 程序 SHALL 在 2 秒内向 Claude Code 输出 `decision.behavior = "allow"`。
4. WHEN 用户点击"拒绝" THEN hook 程序 SHALL 输出 `decision.behavior = "deny"`；用户可选填拒绝理由，作为 `message` 返回给 Claude。
5. IF Claude Code 提供了 `permission_suggestions`（如"以后都允许此命令"）THEN 审批卡片 SHALL 额外提供"始终允许"选项，选中时将对应建议放进 `updatedPermissions` 返回。
6. IF 同时有多个待审批请求 THEN 系统 SHALL 按到达顺序排队显示，并标明剩余数量；每个决定只作用于对应的那一个请求。
7. IF AgentIsland 未运行、事件服务不可达，或等待超过审批超时（默认 120 秒，可配置）THEN hook 程序 SHALL 不输出任何决定并以退出码 0 退出，使 Claude Code 回落到正常的终端审批对话框。
8. IF 用户已在终端里处理了该请求，或会话已结束 THEN 灵动岛上对应的审批卡片 SHALL 在检测到后移除；之后的点击不产生任何效果。
9. 审批接口 SHALL 只接受带有效 token、来自 127.0.0.1 的请求，拒绝浏览器跨站请求（沿用上游 server 的校验）。
10. Codex 与 Antigravity 的审批：MVP 中只做"待审批"提醒（若能检测到），不做岛上直接审批；能否支持在设计阶段调研后记录。

### Requirement 7：hooks 安装与管理

**User Story:** 作为用户，我希望在设置里一键安装或卸载 AgentIsland 需要的 Claude Code hooks，这样不用手改 `settings.json`。

#### Acceptance Criteria

1. WHEN 用户点击"安装 hooks" THEN 系统 SHALL 先备份 `~/.claude/settings.json`，再合并写入 AgentIsland 需要的事件（包括上游已有事件和新增的 `PermissionRequest`、`StopFailure`），保留用户已有的其他 hooks。
2. WHEN 用户点击"卸载 hooks" THEN 系统 SHALL 只移除命令中包含 `agentisland-hook` 的条目。
3. `PermissionRequest` hook 的 `timeout` SHALL 设置为大于应用内审批超时的值，保证超时后由 hook 程序自己回落，而不是被 Claude Code 强制取消。
4. 设置界面 SHALL 显示 hooks 当前状态：未安装 / 已安装 / 需更新。
5. 用户可在设置中单独关闭"岛上审批"；关闭后 SHALL 不注册 `PermissionRequest` hook，其他状态功能照常。

## Non-Functional Requirements

### Code Architecture and Modularity
- 新增逻辑放在 `windows/codenotch/src/dc/` 下（见 structure.md），对上游文件只做挂钩式修改，并以 `// [agentisland]` 标注。
- 审批队列（`dc/approval`）与 UI 绘制分离；hook 程序除 `permission` 模式外保持约 2 秒内退出的原则。
- 品牌相关常量只在 `dc/brand.rs` 定义一次。

### Performance
- 常驻内存 ≤ 150 MB；无审批、无会话工作时 CPU 接近 0。
- 审批请求到达灵动岛 ≤ 2 秒；点击后 hook 返回 ≤ 2 秒。
- 流光边框动画状态下，单核 CPU 占用目标 ≤ 3%。

### Security
- 审批接口只接受带有效 token 的本机请求；决定按请求 ID 一一对应，不可被其他请求复用。
- 日志与 `doctor` 输出中不记录 `tool_input` 的完整内容（可能含密钥），只记录工具名与截断的摘要。
- 不读取、不传输 Claude 凭证以外的任何机密；用量读取沿用上游的只读策略。

### Reliability
- AgentIsland 崩溃、未启动或卡死时，Claude Code 一定能回落到终端审批，不得被永久阻塞。
- 任一用量数据源失败不影响审批、状态与其他卡片。
- 应用重启后，未完成的审批请求视为失效，由 hook 程序按超时回落处理。

### Usability
- 审批卡片的"允许 / 拒绝"按钮在灵动岛展开后一次点击可达；危险命令（如包含 `rm -rf`、`git push --force`）用醒目样式提示，但不替用户做决定。
- 中文界面优先：所有新增文案提供简体中文和英文。
- 颜色之外提供形状或动画提示，照顾色弱用户。
