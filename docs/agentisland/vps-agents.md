# VPS 上的 AI 管理（vps-agents）

> 2026-12-01。在 AgentIsland 的「控制台」窗口中实现：管理 VPS、浏览与传输文件、在选中的目录里与一个或多个 AI 对话。

## 参考的开源项目，以及各自借鉴了什么

| 项目 | 借鉴点 |
|---|---|
| [BloopAI/vibe-kanban](https://github.com/BloopAI/vibe-kanban)（约 2.9 万星） | 同一个界面里编排多个编程 agent（Claude Code / Codex / Gemini）；每个任务一条执行记录，可以随时停止 |
| [siteboon/claudecodeui](https://github.com/siteboon/claudecodeui)（约 1.5 万星） | 远程运行 Claude Code / Codex，对话流里把**工具调用折叠成一行**（如「🔧 Bash: npm test」），正文流式显示；左侧是项目与文件 |
| [smtg-ai/claude-squad](https://github.com/smtg-ai/claude-squad)（约 0.9 万星） | 多个 agent 并排各自工作，每个 agent 有独立的状态与输出 |
| AutoGen `RoundRobinGroupChat` + `TextMentionTermination` | 「一起做」模式：所有 AI 共享同一份对话记录，轮流发言并修改文件，全员说「完成」或达到轮数上限时结束 |
| CrewAI `Process.sequential`、MetaGPT / ChatDev 的 SOP | 「分工」模式：每个 AI 担任一个角色、负责一个环节（如 规划 → 实现 → 审查），上一环节的产出作为下一环节的输入 |

## 1. 添加 VPS：用一个文件夹保存密钥

- **VPS 文件夹**默认是 `~/.ssh`。它里面的 `config`（OpenSSH 格式）就是 VPS 列表：每个不带通配符的 `Host` 是一台 VPS，`IdentityFile` 指向同一文件夹里的密钥。文件夹可以在控制台里更换。
- **添加 VPS**：
  - 填写名称、地址、端口、用户；
  - 先备份 `config`，再追加一段 `Host`；
  - 在该文件夹里用 `ssh-keygen -t ed25519` 生成一对新密钥，界面显示**公钥**，并给出一行安装命令（追加到服务器的 `~/.ssh/authorized_keys`）；
  - 也可以选用文件夹里已有的私钥。
- **连接方式**：使用 Windows 自带的 OpenSSH（`ssh` / `scp`，参数为 `-F <文件夹>/config -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10`）。这样直接沿用用户现有的 config、known_hosts 和 ssh-agent；主机指纹首次连接时记录，之后固定校验。
  - 与 tech.md 原定方案的偏差：原计划用 russh。现在改用系统 OpenSSH，理由是不新增重依赖、能直接复用现有配置，而且这套实现经过长期检验。

## 2. 文件夹与传输

- **双栏文件管理器**：每一栏都可以选「本机」或任意一台 VPS。点击 VPS 进入它的家目录，点击文件夹进入下一级。
- **远程列目录**：用 `find <dir> -mindepth 1 -maxdepth 1 -printf '%y\t%s\t%T@\t%f\0'` 输出以 NUL 分隔的结果，文件名里有空格、中文也能可靠解析。
- **拖动传输**：
  - 把文件拖到另一栏即开始传输：本机 ↔ VPS 用 `scp -r`，VPS ↔ VPS 用 `scp -3`（数据经本机中转，两台 VPS 之间不需要互相信任）；
  - 从资源管理器拖进 VPS 那一栏即上传；
  - 传输以任务列表显示：进行中、完成、失败及原因。

## 3. 在选中的位置与 AI 对话

- 在 VPS 一栏选中一个文件夹或若干文件，点「在此对话」：文件夹即工作区，选中的文件作为重点上下文写进提示。
- **识别可用的 AI**：执行 `bash -lc 'command -v claude codex gemini'`。用登录 shell，是为了加载 nvm/npm 的 PATH。
- **无交互运行**：提示词一律**通过 stdin 传入**，避开 shell 转义和命令行长度限制。

| AI | 命令 | 输出 |
|---|---|---|
| Claude Code | `claude -p --output-format stream-json --verbose --permission-mode <模式> [--resume <id>]` | JSONL：`system/init`、`assistant`（text / tool_use）、`user`（tool_result）、`result` |
| Codex | `codex exec --json --skip-git-repo-check -s <沙箱> -`；续聊用 `codex exec resume <id> -` | JSONL：`thread.started`、`item.completed`（`agent_message` 或 `assistant_message`）、`turn.completed` |
| Gemini CLI | `gemini --output-format stream-json --approval-mode <模式>`（stdin 输入） | JSONL：`init`、`message`、`tool_use`、`tool_result`、`result` |

各家事件格式随版本变化，所以解析采用宽松策略：认得的事件转成统一格式（正文 / 工具调用 / 工具结果 / 结束 / 错误），认不出的直接忽略。

- **权限档位**（每次对话可选）：

| 档位 | Claude | Codex | Gemini |
|---|---|---|---|
| 只读 | `plan` | `-s read-only` | `plan` |
| 可改文件（默认） | `acceptEdits` | `-s workspace-write` | `auto_edit` |
| 完全放行 | `bypassPermissions` | `-s danger-full-access` | `yolo` |

- **停止**：远程命令先执行 `echo $$ > /tmp/agentisland-<run>.pid; exec <agent>`，停止时再 `kill` 这个 pid。直接关掉本地 ssh 不能保证远程进程退出。

## 4. 群聊的两种模式

两种模式都**按顺序**执行，同一时刻只有一个 AI 在改文件，不会互相冲突。这也是 AutoGen 与 CrewAI 的默认做法。

- **分工（流水线）**：每个 AI 配一个角色，默认依次为「规划 / 实现 / 审查」，可以改。第 i 环节收到：总任务、前面各环节的产出、「只完成你这一环节，最后用几句话总结产出」。
- **一起做（轮流协作）**：每轮所有 AI 依次发言。每个 AI 收到：总任务和到目前为止的对话记录（过长时截取最近一段），可以直接改文件；认为任务完成时在末尾写 `[DONE]`。一轮内所有 AI 都写了 `[DONE]`，或达到轮数上限（默认 3）时结束。

**输出展示**参考 claudecodeui 和 AutoGen 控制台：
- 每条消息带 AI 名称、颜色和所属环节或轮次；
- 正文流式显示，工具调用折叠为一行，可以展开；
- 结束时显示耗时和费用（CLI 提供时）。

## 5. 安全

- **密钥**：私钥只留在 VPS 文件夹里，不会读入应用、不上传、不写日志。界面只显示公钥。
- **远程命令**：由程序用 POSIX 单引号转义拼接，用户输入（路径、提示词）不会被当作命令执行。提示词走 stdin。
- **权限**：默认「可改文件」，「完全放行」需要在对话里显式选择。

## 6. 实现与验证

**入口**：托盘菜单 →「VPS 与 AI 控制台…」，或 设置 → 账户 →「VPS 与 AI」→「打开控制台」（窗口 `agentisland-console`，页面 `ui/agentisland/console.html`）。窗口在事件循环的下一轮创建，避免在同步命令里建窗口导致 WebView2 卡死。

**界面细节**：
- 成员可以重复（例如两个 Claude Code 分别写代码和审查），按顺序发言，名称自动编号为「#1 / #2」。
- AI 回复按 Markdown 渲染（标题、列表、粗体、行内代码、代码块、引用）。先整体转义再还原安全子集，原始 HTML 一律不生效。
- 工具调用折叠成一行；展开后，后续流式更新不会把它收起。只有本来就停在底部时，才自动滚动跟随。
- 关掉控制台窗口时对话仍在后台运行；重新打开后，自动恢复最近的对话（后端为每个对话保留事件，流式增量文本合并存储）。
- 每台 VPS 悬停时有「>_」按钮，用 VPS 文件夹的 config 打开一个 ssh 终端窗口，方便安装或登录 AI CLI。
- 文件栏支持键盘操作：↑↓ 选择，Enter 进入，Backspace 上一级，F5 刷新，Ctrl+A 全选。聊天栏宽度可以拖动，并在本机记住。
- 后端错误会翻译成中文（未安装、目录不存在、公钥认证失败、连接被拒绝等）。
- 拖到文件原本所在的文件夹会被拒绝：scp 把文件复制到自己身上会截断它。
- 文件操作（`src/dc/vps/ops.rs`）：双击文件预览前 64 KB，二进制文件不显示内容；右键菜单可以预览、复制路径、重命名（F2）、新建文件夹、刷新。只有 VPS 上的文件能删除，要点两次确认，并且拒绝删除或重命名 `/` 和顶层目录。本机文件请在资源管理器里删（那里有回收站）。远程命令统一走 `sh -c`，不依赖用户的登录 shell；所有路径都用单引号转义。
- 输入框都用页内对话框，不用 `window.prompt` / `confirm`，因为 WebView2 里没有这两个函数。

| 模块 | 文件 | 说明 |
|---|---|---|
| VPS 文件夹 | `src/dc/vps/{mod,sshconfig}.rs` | 解析 `config`、生成密钥、追加 Host（先备份）、探测系统和 AI |
| 命令拼接 / 执行 | `src/dc/vps/shell.rs` | 单引号转义、`bash -lc` + PATH 前导、无窗口启动 ssh/scp |
| 文件列表 | `src/dc/vps/files.rs` | 远程 `find -printf`，本机含盘符列表，上限 2000 项 |
| 传输 | `src/dc/vps/transfer.rs` | `scp -r -p`，VPS↔VPS 用 `-3`，可取消，保留最近 50 条 |
| AI CLI | `src/dc/vps/agents.rs` | 三个 CLI 的无头命令、权限映射、pid 文件停止、JSONL 解析 |
| 对话编排 | `src/dc/vps/chat.rs` | 单聊（续会话）、分工、一起做；`Runner` trait 便于测试 |
| SSH 执行器 | `src/dc/vps/runner.rs` | 流式读取、停止时先在远端结束进程组、退出码转可读错误 |
| Tauri 命令 | `src/dc/vps_commands.rs` | `dc_vps_*` / `dc_transfer_*` / `dc_chat_*`，事件 `dc://transfer`、`dc://chat` |
| 界面 | `ui/agentisland/console.{html,js}` | 左：VPS；中：上下两栏文件（任一栏可切本机/VPS，拖动即传输，也可从资源管理器拖入）；右：对话 |

**用法**：在任一栏打开 VPS 上的文件夹 → 可选中文件（作为「重点文件」写进提示词；只选中一个文件夹则以它为工作区）→ 右侧按顺序点选 AI → 选模式、角色或轮数、权限 → 输入任务发送。

**验证**：
- Rust：`cargo test -p codenotch vps::`，覆盖 config 解析、命令转义、列表解析、传输（成功/失败/取消）、三种 CLI 的流式解析、三种对话模式（用脚本化 Runner），以及 SSH 执行器（用本地假进程）。
- 前端：`node --test test-agentisland-console.cjs`，覆盖路径、面包屑、对话 spec、事件折叠和结束原因。
- 真机（`#[ignore]`；只读，文件操作测试只在 `/tmp` 下的临时目录里进行，结束后清理）：`AGENTISLAND_LIVE_VPS=<别名> cargo test -- --ignored live_`。已在两台真实 VPS（x86_64 和 aarch64）上跑通列表和探测；执行器在其中一台上正确报出「未安装」和「目录不存在」。
- 尚未在装有 AI CLI 的 VPS 上端到端跑过真实对话：两台 VPS 都没装 claude / codex / gemini，安装需要用户自行决定（界面会给出安装命令）。
