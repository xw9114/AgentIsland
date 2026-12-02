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
| [pingdotgg/t3code](https://github.com/pingdotgg/t3code) | **整个多 Agent 工作台直接用它**（见 4.5）；群聊部分借鉴了：① **按预算交接上下文**（portable handoff）：换人接手时保留最初需求和最近的发言，长回复只砍中间，省略了什么要明说；② **`@模型` 点名委派**：群聊里 `@成员` 开头的消息只交给它一个处理；③ 每个子 agent 的状态一目了然（Agents 面板），父任务停止时子任务一起停 |

## 1. 添加 VPS：用一个文件夹保存密钥

- **VPS 文件夹**默认是 `~/.ssh`。它里面的 `config`（OpenSSH 格式）就是 VPS 列表：每个不带通配符的 `Host` 是一台 VPS，`IdentityFile` 指向同一文件夹里的密钥。文件夹可以在控制台里更换。
- **添加 VPS**：
  - 填写名称、地址、端口、用户；
  - 先备份 `config`，再追加一段 `Host`；
  - 在该文件夹里用 `ssh-keygen -t ed25519` 生成一对新密钥，界面显示**公钥**，并给出一行安装命令（追加到服务器的 `~/.ssh/authorized_keys`）；
  - 也可以选用文件夹里已有的私钥。
  - 安装命令是**幂等**的：先 `grep -qxF` 查重，已有同一行就不再追加，重复执行不会把 `authorized_keys` 写乱。
  - 添加完成的对话框里有「**测试连接**」（真的登录一次并检测装了哪些 AI）和「**用密码登录并安装公钥**」：后者弹出一个终端窗口，用 `ssh -t -o PreferredAuthentications=keyboard-interactive,password` 登录（只输一次密码，密码不经过应用），执行上面的安装命令后提示可以关闭。公钥认证失败时，对话区里也会出现同一个按钮。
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

**上下文交接**（参考 t3code 的 portable handoff）：交给下一个 AI 的对话记录有字数预算（12000 字；追加任务时的旧对话另给 5000 字）。超出时：
- 用户的**第一条需求**始终保留；
- 保留最近的若干条发言（每条至少约 600 字的份额），更早的写明「这里省略了 N 条较早的发言」；
- 预算按「注水」方式分配：短的发言原样保留，长的平分剩余额度，并**只砍中间**（保留开头的要点和结尾的总结）。

**追加任务**：同一个群聊里再发消息，分工模式的每个环节会额外收到「此前的对话」，一起做模式的记录里也带着用户之前的每条需求。

**审阅闸门**（参考 t3code workflow 里的 `ask` 人工审批）：分工模式可以勾选「每个环节做完先停下，等我确认再继续」。
- 每个环节（最后一个除外）完成后流水线暂停，对话里出现「⏸『规划』已完成，等你确认」卡片，岛上这个会话进入「等你处理」状态，任务栏闪烁；
- 「继续下一环节」时，输入框里写的话作为**补充意见**交给下一环节（也显示在对话里，记进历史）；输入框的「发送」此时变成「继续」，Ctrl+Enter 同样有效；
- 「到此为止」结束这一轮，结果显示「第 N 环节后按你的决定停下」（不算失败）；等待中按「停止」或退出应用也会立即结束等待。

**@点名**（参考 t3code 的 `@模型` 委派）：群聊里以 `@成员` 开头的消息，只让这一个 AI 回答，其他成员不动。它收到团队到目前为止的对话和这句话，在对话里显示为「点名」环节。
- 名字写法宽松：`@Claude Code`、`@claude`、`@Gemini`；同一个 CLI 出现两次时写 `@Codex #2` 或 `@codex2`（只写 `@Codex` 不算点名，会发给整个群）。
- 输入框里打 `@` 会弹出成员列表，↑↓ 选择，Tab / Enter 补全；对话顶部的**成员条**显示每个 AI 最近一次的状态（工作中 / 完成 / 失败 / 还没发言），点一下就把 `@它` 填进输入框。


- **分工（流水线）**：每个 AI 配一个角色，默认依次为「规划 / 实现 / 审查」，可以改。第 i 环节收到：总任务、前面各环节的产出、「只完成你这一环节，最后用几句话总结产出」。
- **一起做（轮流协作）**：每轮所有 AI 依次发言。每个 AI 收到：总任务和到目前为止的对话记录（过长时按上面的预算规则压缩），可以直接改文件；认为任务完成时在末尾写 `[DONE]`。一轮内所有 AI 都写了 `[DONE]`，或达到轮数上限（默认 3）时结束。

**输出展示**参考 claudecodeui 和 AutoGen 控制台：
- 每条消息带 AI 名称、颜色和所属环节或轮次；
- 正文流式显示，工具调用折叠为一行，可以展开；
- 结束时显示耗时和费用（CLI 提供时）。

## 4.5 多 Agent 工作台：直接用 t3code

群聊之外，控制台顶部的「**t3code**」按钮会打开一个独立窗口，里面是 VPS 上运行的 [t3code](https://github.com/pingdotgg/t3code)（MIT）**原版界面**：子 agent、`delegate_task` 委派、并行线程、worktree、审批、Lineage 面板都是它自己的。我们只补了一样东西：**右侧的 VPS 浮窗**，用来选机器。

**怎么连上**（和 t3code 桌面版的「SSH 环境」同一个思路）：
1. 在 VPS 上执行 `t3 serve --host 127.0.0.1 --port <P> --no-browser`（已在运行就复用）。服务只监听回环地址，用 `setsid nohup` 脱离 ssh 会话，日志写在 `~/.t3/agentisland-serve.log`；
2. 本机执行 `ssh -N -L 127.0.0.1:<P>:127.0.0.1:<P> <别名>` 做端口转发；
3. 第一次连接时，在 VPS 上执行 `t3 pair --label AgentIsland --ttl 10m`，拿到一次性配对链接后在窗口里打开；之后直接打开 `http://127.0.0.1:<P>/`。

- **本地端口必须等于远端端口**：实测通过 47373→3773 转发时，配对后接口返回 401。t3 只认自己的 origin，而且浏览器按 origin 分开保存登录状态。所以每台 VPS 分配一个固定端口：从 3773 起递增，记在 `%APPDATA%\AgentIsland\t3-links.json`。
- **安全**：窗口里有两个 webview。t3 页面是远程来源，没有配置任何 `remote` capability，Tauri 会拒绝它调用我们的命令。这很重要，因为同一个来源还会打开 AI 写出来的 HTML。右侧浮窗是本地页面，只用列出 VPS、查在线状态、连接、收起这几个命令。
- **AI 账号登录（t3 设置 → Providers → Sign in）**：t3 要打开的网页（`window.open`，比如登录链接、对话里的链接）一律交给系统默认浏览器。没有处理时 webview 会直接丢掉它，而且 Google 也不允许在内嵌 webview 里登录。Antigravity（Google）、Codex 登录完成后会跳回 VPS 上的 `http://127.0.0.1:<随机端口>/auth/callback`，所以打开浏览器之前，先为这个端口临时多开一条转发（只转 ≥1024 的端口、只监听本机，10 分钟后或关窗时结束），这样登录完会自动回到 VPS 上的 t3。转发没开成（比如本机这个端口被占用）时，浏览器照样打开，用 t3 自带的「粘贴最终 localhost 地址」输入框完成登录。
- **记住上次的 VPS**：从控制台点名打开时立即连接点名的那台；不指定机器直接打开时，等在线检查完成后自动连上次那台（离线或已从 config 删除就不连），浮窗列表也会滚到当前那台。
- **关闭窗口或退出应用**会结束本机的 ssh 转发。VPS 上的 `t3 serve` 和其中的线程会继续运行，下次打开直接接上。
- **一键安装 t3**：浮窗遇到「还没装 t3」时，提供「一键安装 t3」按钮。有些 VPS 下载 GitHub release 只有每秒约 10 KB，所以由本机代劳：
  1. 先检查 VPS 的 `uname -s/-m`，以及有没有 tar、sha256sum，得到平台（linux-x64、linux-arm64、darwin-arm64）；
  2. 本机向 `github.com/pingdotgg/t3code/releases/latest` 查询最新的正式版（只认 `x.y.z`），下载 `SHA256SUMS` 和对应的包，校验通过才保留，并缓存在 `%LOCALAPPDATA%\AgentIsland\t3\<版本>`，下一台 VPS 直接复用；
  3. 安装包通过 `ssh … 'cat > ~/.t3/agentisland-upload/<包名>'` 从标准输入发送，应用自己写入数据，所以浮窗能显示准确的上传百分比（scp 在没有终端时不输出进度）；
  4. 再用**一个 ssh 会话**完成安装：`SHA256SUMS` 和官方 `install.sh` 作为带引号的 here-document 放在脚本里一起发过去，原样写入；在 VPS 上再校验一次，解压到 `~/.t3/runtime/versions/<版本>` 并写入 `.install-complete`；然后执行固定 `T3CODE_VERSION` 的 `install.sh`，它发现包已经就位，只会写 `~/.local/bin/t3` 启动脚本；最后核对启动脚本运行的版本。装好后自动连接。
  - 整个安装只连 3 次（检查、上传、安装）。有的 VPS 会限制短时间内的连接次数：实测连续第 7 次时报 `Connection closed by … port 22`，是 sshd 在认证前关掉了连接。遇到这类握手前被断开的错误，会隔 3 秒、6 秒各重试一次。
  - 也可以在 VPS 上自己执行 `curl -fsSL https://t3.codes/install.sh | sh`。两种方式都装在用户目录里，不需要 root，不改 shell 配置，也不碰认证文件。
- **一台 VPS 只跑一个 t3 服务**：同一个 `~/.t3` 只能有一个服务，第二个会报 `ServerAlreadyRunningError`。所以启动脚本先用 `ss -ltnp` 加 `/proc/<pid>/cmdline` 找已经在跑的 t3 服务，有就沿用它自己的端口，没有才新启动；新服务一报错就立刻返回，不空等。
- **转发进程随应用一起结束**：每条 ssh 转发都放进一个带 `KILL_ON_JOB_CLOSE` 的 Job Object。应用崩溃或被任务管理器结束时，Windows 也会把它们一并结束，不留孤儿进程。
- **实测（一台以普通用户 ubuntu 登录的测试 VPS）**：
  - 第一次连接：复用已有服务（3773）→ 转发 → 自动配对 → 显示 t3 欢迎页；
  - 关掉窗口后，本机的转发全部结束；再打开时直接进 `/`，已经是登录状态，不再配对；
  - 在 t3 页面里调用 `dc_vps_list` 会被拒绝（`not allowed by ACL`）；
  - 浮窗可以收起成右上角的小按钮，绿点表示当前已连接。展开的浮窗正好盖住 t3 自己的右侧面板（环境、分支、Lineage），所以连接成功后浮窗会自动收起，连接失败时自动展开以显示原因；鼠标停在小按钮上会显示当前是哪台 VPS；
  - 一键安装：检查 → 本机下载（缓存后不再重复下载）→ 上传 → 安装，结果 `installed 0.1.13`；之后连接时自动拉起已停掉的服务，7 秒内打开页面，仍是登录状态。
- t3 的 Web 界面不建议用 root 运行（它的预览浏览器沙箱会拒绝 root），尽量用普通用户登录 VPS。t3 默认收集匿名使用数据，关闭方法见它的隐私说明。

## 4.6 点一台 VPS，界面同步到它

> 2026-12-01。目标：在左侧点一台 VPS，本机界面立刻换成这台 VPS 的状态。

**全应用只有一台“当前 VPS”**。后端在 `vps_commands.rs` 里保存它（`ACTIVE`）。切换时发出 `dc://vps-active { alias, from }` 事件，`from` 为 `console` 或 `t3`，表示是哪个窗口选的。所以控制台和 t3 窗口无论在哪边点，另一边都会跟着切换。

| 点一下 VPS 后 | 行为 |
|---|---|
| 左侧列表 | 这一行加 `.cur` 和 `aria-current` |
| 文件栏（当前焦点那一栏） | 切到这台 VPS。它有对话时打开该对话的工作目录，没有就回家目录 |
| 对话区 | 当前对话已经属于这台 VPS 时不动；否则打开它**正在运行**的对话，没有就打开最新的；一个都没有时开一个新对话，工作区就是这台 VPS |
| 历史 | 默认只列这台 VPS 的对话，顶部可以切换成“全部 VPS” |
| VPS 卡片（`#vps-view`，在对话区顶部） | 系统、已运行时间、负载、内存、家目录所在磁盘；装了哪些 AI CLI 及其版本；**正在运行的 AI 进程**；t3code 状态；本机与它的对话数 |
| t3 窗口 | 已经打开时切到这台 VPS（`t3_commands::follow`）；没打开就不主动打开。反过来，在 t3 浮窗里连上一台 VPS，控制台也会切过去 |

**一次 ssh 读完整台机器**（`src/dc/vps/snapshot.rs`，命令 `dc_vps_snapshot`）。有些 VPS 会限制短时间内的连接次数（见 4.5），所以只连一次：
- 用登录 shell 执行一段只读脚本，每行输出一个 `key\t值`：`uname`、`/proc/uptime`、`/proc/loadavg`、`/proc/meminfo`、`df -Pk $HOME`、各 CLI 的 `--version`（有 `timeout` 时限时 5 秒），以及 `ps -eo pid,etimes,args` 加 `/proc/<pid>/cwd`；
- 每一项都是可选的：没有 `/proc`、`timeout` 或 `ps -o etimes` 的机器，照样返回它能提供的部分；
- **怎么认出 AI 进程**：看程序本身，不看参数。程序名（或解释器执行的脚本路径）以 `claude` / `codex` / `gemini` 开头，或者路径里有一层目录以这个名字命名（`@anthropic-ai/claude-code/cli.js`、`…/claude/versions/1.0`）才算。`vim claude.md`、`grep`，以及快照脚本自己的 `bash -lc` 都不算。t3 只算 `serve` 进程，并从参数里读出端口；
- **哪些进程是我们启动的**：本应用的对话在 VPS 上留有 `/tmp/agentisland-<chat id>t<轮次>.pid`。快照把 pid 对上之后填 `chat` 字段，卡片上这一行会出现“打开对话”。其他进程标为“外部”，例如用户自己在 tmux 里开的 claude，或者 t3 的线程；
- 最多列 40 个进程，超出的只给出数量；
- 结果里还带上本机记录的 t3 链接（端口、是否已配对）。

**刷新**：15 秒内再点同一台，直接用上次的结果。卡片显示期间，窗口可见时每 30 秒静默刷新一次。这台 VPS 上有对话结束时，0.8 秒后再读一次。快照同时更新左侧列表的 AI 标签和对话区的“检测”结果，不会为同一台机器再登录一次。读的过程中又点了别的 VPS 时，旧结果只存起来，不会显示出来。

**t3 浮窗**：浮窗连接中又收到点名时，记住最后一次，连完再切过去，不再丢掉。

**验证**：
- Rust：`cargo test -p codenotch snapshot`，覆盖逐行解析、AI 进程判定（含误判样例）、pid 与对话的对应、只返回部分信息的机器、超过 40 个进程，并用本机的 sh 实际跑一遍脚本；
- 前端：`node --test test-agentisland-console.cjs`，覆盖对话跟随规则、历史过滤、卡片数据和时长/用量文字；
- 真机（`#[ignore]`）：`live_snapshot` 已在 x86_64 和 aarch64 两台 VPS 上跑通，单次 2–5 秒。`live_snapshot_sees_an_agent` 在 `/tmp` 里用 `exec -a claude sleep 20` 起一个替身，并写一个 pid 文件，确认能认出 `claude`、对应到对话 `cfeed01`、cwd 是 `/tmp`，读完立即清理。两台都通过，事后没有残留；
- 页面：在浏览器里用假的 `__TAURI__` 加载真实的 `console.html`/`console.js`，确认点 VPS 后列表、文件栏、对话、卡片、历史都同步；模拟 t3 窗口发来的事件时，控制台跟着切换，且不会反向再调用 `dc_vps_activate`。
- 真实窗口（CDP，见第 6 节）：13 台主机里依次点 <国内 VPS> 和 <海外 VPS>。每次约 3 秒后，左侧高亮、卡片（系统、负载、内存、磁盘、CLI、t3、对话数）、第二栏切到 `/root`、对话区切到这台 VPS 的新对话，`dc_vps_active` 也返回同一台，页面没有 JS 报错。在 VPS 的 `/tmp` 里起一个 `exec -a claude sleep 60` 替身后点「刷新」，卡片显示「正在运行的 AI · 1｜Claude Code 2 秒 /tmp 外部」，随后清理了替身。t3 窗口跟随这一项还没在真实窗口里测过：测试机都没装 t3，打开 t3 窗口会去安装或启动服务。

## 4.7 网络不好的 VPS：装包走镜像，GitHub 借本机代理

> 2026-12-02。国内节点（实测 <国内 VPS>）直连 GitHub、PyPI 都会超时，npm 官方源也偏慢。

**装包：用镜像（在 VPS 上配置一次）**
- npm 改用 `https://registry.npmmirror.com/`（原 `~/.npmrc` 已备份为 `~/.npmrc.bak-agentisland-<日期>`）。查一次包从几分钟降到约 1 秒；
- pip 在腾讯云上默认已经指向内网镜像 `mirrors.tencentyun.com`，不用改。

**GitHub：借本机的代理，只在 AI 对话进行时**（`src/dc/vps/tunnel.rs`）
- **开关**：VPS 卡片上的「经本机代理访问 GitHub」，按 VPS 分别保存在应用配置的 `vps_github_proxy` 里，默认关闭。
- **本机代理端口**：从 Windows 系统代理设置（`Internet Settings` 的 `ProxyEnable` / `ProxyServer`）读取。只认本机回环地址：`127.0.0.1:7897`、`localhost:…`，以及分协议写法中 `https=` 的那一项。系统代理关闭或者指向别的机器时，开关显示「暂不生效」。
- **怎么生效**：开关打开的 VPS 上，每一轮 AI 对话的 ssh 会：
  - 多带一条 `-R 127.0.0.1:<随机 41000–48999>:127.0.0.1:<本机端口>`，每轮单独选一个端口，同一台 VPS 上的两个对话互不影响；
  - 远程命令前面加上 `env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.https://github.com/.proxy GIT_CONFIG_VALUE_0=http://127.0.0.1:<端口>`（git 2.31 以上支持）。

  这一轮结束，隧道就随 ssh 一起断开。
- **只让 GitHub 走隧道**：只有 git 访问 `https://github.com/` 走本机代理，不设 `HTTPS_PROXY` / `ALL_PROXY`。npm、pip 走镜像，模型 API（中转站）直连，release 文件和 raw 文件也直连。VPS 上不装任何软件、不写任何文件、不开放任何对外端口。对外看就是你和服务器之间的一条 ssh 连接，和日常管理服务器一样。
- **Codex 的沙箱**：Codex 在「可改文件」档位（`workspace-write`）下禁止它执行的命令联网，连 `127.0.0.1` 也连不上（实测 0 毫秒被拒）。所以开关打开时，「可改文件」档位会额外加上 `-c sandbox_workspace_write.network_access=true`，续聊时也一样。「只读」档位保持不联网。Claude Code 和 Gemini CLI 不限制命令联网，不需要这个参数。
- **限制**：依赖你的电脑开着、系统代理在线；速度受你家上行带宽限制。所以适合 clone 仓库、拉几次 git 这种小流量；大文件请用「本机代下载再上传」的方式，和一键安装 t3 相同。

**验证**：
- 单测：
  - 系统代理字符串解析（只认本机地址）；
  - 隧道参数和 git 环境变量（不出现 `HTTPS_PROXY` / `ALL_PROXY`）；
  - 执行器只在借出代理时，才加 `-R` 和包装远程命令；
  - Codex 只在「可改文件」且借出代理时，才放开命令联网（续聊同样）；只读档位和 Claude 不受影响；
  - 卡片说明文字。
- 真机（<国内 VPS>，直连 GitHub 超时）：
  - `live_git_reaches_github_through_the_forward`：经过隧道，`git ls-remote https://github.com/git/git HEAD` 在 8 秒内返回；
  - `live_real_agent_reaches_github`：真实 Codex 通过应用的对话链路，自己执行 `git ls-remote` 并拿到 HEAD。「完全放行」和「可改文件」两个档位都通过；加上联网参数之前，「可改文件」档位会被沙箱拦下。

## 4.8 屏幕右边缘的 VPS 悬浮窗

> 2026-12-02。不用打开控制台，也能随时看到几台常用 VPS 的状态。

- **哪些 VPS**：只显示在控制台里加星（☆/★，存在配置的 `vps_starred` 里）的那几台，按加星顺序排列。第一颗星加上时悬浮窗自动打开，最后一颗星取消时自动关闭。可以在 设置 → 账户 → VPS 与 AI 里整体关闭（`vps_dock`，默认开），悬浮窗自己的 × 是暂时隐藏，到下次启动或从托盘「显示 VPS 浮窗」找回。
- **样子**：默认贴在主屏幕工作区的右边缘、垂直居中（可以拖走，见下面的实现部分；贴边时平时只是一条 4 px 指示条），每台 VPS 一个圆点：绿色在线，空心离线，红色表示端口能连上但读取失败，带圈表示有对话在跑，角标是正在运行的 AI 数。鼠标移上去就向左展开成卡片，显示延迟、负载、内存、磁盘，以及正在运行的对话，或者最近 30 分钟内结束的对话结果。移开 0.3 秒后收回。📌 可以固定展开，固定状态保存在悬浮窗自己的 localStorage 里。
- **操作**：点一行会打开控制台，并整体切到这台 VPS（复用 4.6 节）。控制台还没开时，靠 `dc_vps_focus_take` 一次性交接给新打开的控制台。右键菜单：在控制台中打开、ssh 终端、在 t3code 中打开、立即刷新、取消加星。
- **刷新节奏**：在线状态每 60 秒探测一次端口（不登录）。快照（4.6 节）每台每 5 分钟读一次，一台接一台读，不并发，避免一次发起很多 ssh 登录；离线的不读。后端会把 10 秒内的快照结果给控制台卡片和悬浮窗共用，同一台 VPS 不会连续登录两次。
- **实现**（`src/dc/vps_dock.rs`、`ui/agentisland/vpsdock.{html,js,css}`）：
  - 窗口无边框、透明、置顶、不进任务栏、不抢焦点。页面量出自己的大小后调用 `dc_vpsdock_fit`，Rust 据此把窗口贴在右边缘居中摆放（`dock_rect` 纯函数，有单测），所以整个窗口都是可交互区域。
  - **可以拖动**（2026-12-02）：按住悬浮窗（圆点、卡片或标题栏，按钮除外）移动超过 5 px 就是拖动，否则仍是点击。拖动由 Rust 跟随系统光标移动窗口（`dc_vpsdock_drag`，Windows 上读主键状态，左右键互换也认），松开后算出锚点存进配置的 `vps_dock_anchor`：在屏幕右半边就以右边缘为锚、向左展开，左半边以左边缘为锚、向右展开；离屏幕边缘 24 px 以内会吸附到边缘；拖出屏幕会被拉回来。锚点所在的屏幕被拔掉时回到主屏。双击标题栏回到默认位置（`dc_vpsdock_reset_place`）。拖动过程中页面的尺寸变化只改大小、不改位置。纯函数 `anchored_rect` / `anchor_at` 有单测。
  - **纯浮窗形态**（2026-12-02）：不开控制台也能完整使用。
    - **托盘兜底**：托盘图标永远显示（`tray_visible` 加载时和 `set_ui_flags` 里都强制为 true，设置里的开关不再生效）。托盘菜单新增「显示 VPS 浮窗」（× 隐藏或设置里关掉后找回）和「添加 VPS…」（打开浮窗并滑出添加卡片；浮窗还没建好时由 `dc_vpsdock_take_add` 一次性交接）。
    - **空状态**：config 里一台 VPS 都没有时，整个浮窗就是一个 + 按钮（`#add-first`）。展开后标题栏也有 +。
    - **紧凑列表**：超过 4 台时列表只显示 4 行，第 5 行露出一半提示可以滚动（`COMPACT_ROWS`）。
    - **配置卡片**：+ 或右键「编辑」时，在浮窗朝屏幕内侧的一边滑出卡片（`body[data-side]` 决定方向），不在窄浮窗里塞表单。添加：名称、IP/主机名、用户（默认 root）、端口（默认 22）、密钥（生成新的，或用文件夹里已有的）；生成新密钥时自动打开终端输一次密码装公钥。编辑：只改 IP、用户、端口（`dc_vps_edit` → `sshconfig::edit_block`），名称不改，因为它是加星、t3 配对和控制台记录的键；改前备份 config，块里其他行（IdentityFile、RemoteForward 等）、注释、每行自己的换行符都原样保留；一个 Host 行写了多个名字时拒绝修改。保存成功 2.5 秒后卡片自动收起。卡片打开期间鼠标移开不会收起，Esc 或 × 关闭。浮窗本来不抢焦点，打开卡片时调用 `dc_vpsdock_focus` 以便输入。
    - **贴边收起**：浮窗贴在屏幕左右边缘时（默认位置，或拖到边缘吸附），鼠标离开就缩成 4 px 宽的指示条，每台 VPS 一段、按状态着色；鼠标碰到就直接弹出卡片。不贴边（拖到屏幕中间）时只收成圆点列。固定（📌）、卡片、菜单、拖动中、没有 VPS 时都不收起（纯函数 `shouldTuck`）。`dc_vpsdock_fit` 返回 `{side, edge}` 告诉页面这两件事。
    - 功能性布局（指示条宽度、卡片位置、左右镜像）写在 `vpsdock-layout.css`，经用户同意由 Claude 维护；配色、动效（卡片滑出动画）、细节归 UI & QA 的 `vpsdock.css`。
  - 悬停判断不依赖 DOM 的 `mouseleave`，因为它在不抢焦点的透明窗口里不可靠（见 main.rs 的 `start_pointer_watchdog`）。改为 Rust 每 80 毫秒比较一次系统光标和窗口位置，变化时发 `dc://vpsdock-pointer`。比较的不是整个窗口，而是页面实际画出来的部分：窗口为了阴影不被裁掉，会在胶囊周围留一圈透明边，页面每次 `dc_vpsdock_fit` 都附上浮窗、指示条、卡片、菜单各自的方框（`solid`）。光标只有碰到这些方框才算进入；在透明边上时窗口设为 `set_ignore_cursor_events(true)`，点击直接落到下面的程序上。拖动中整个窗口都算实心。
  - `vpsdock.css` 只是能用的布局基线，视觉归 UI & QA。
- **顺带修复：配置文件的写入**。真机验证时，run.log 里出现过一次「config.json could not be read (EOF…)，running on defaults」。原因是 `save_checked` 用的 `fs::write` 会先清空文件，而应用运行时会反复重新读 `config.json`（usage、hooks、harness 各处，hook 程序也读），读的一方正好读在清空和写入之间。那一次只是临时用了默认值，没有写回去，所以设置没有丢。现在改为「先写临时文件，再整体替换」（`config::replace_file`），替换失败时才退回直接写入。
- **验证**：
  - 单测：`dock_rect`（贴边、居中、副屏负坐标、不超出屏幕）、配置原子替换（不残留临时文件）、`test-agentisland-vpsdock.cjs`（按加星顺序、在线/离线/读取失败、AI 数不计 t3 服务、最近结束的对话、5 分钟到期、离线不读）。
  - 真实应用（CDP，1280×800 逻辑像素、150% 缩放的屏幕）：
    - 启动时有星就自动打开，位置在 `(1249, 343)`，大小 32×66，紧贴右边缘、垂直居中；
    - 把系统光标移上去，展开为 268×116，向左长出、仍然居中，显示负载、内存、磁盘；移开后收回；
    - 📌 固定后不收回；右键菜单 5 项，Esc 关闭；
    - 点一行打开控制台，整体切到那台 VPS（左侧高亮、卡片、文件栏 `/root`）。

## 4.9 以 t3code 作为 AI 工作台（去掉自带群聊）

> 2026-12-02，按用户的决定调整：点一台 VPS，打开的应该是 t3code 这样的 AI 工作台，保留它的全部功能，右侧浮窗用来切换 VPS；自带的群聊去掉。

- **入口**：
  - 屏幕右边缘悬浮窗里点一行，打开这台 VPS 的 t3code 窗口（`dc_t3_open`）。窗口已经开着时就切到这台，连接中又点了别的，会在连完后切过去（4.6 节）。
  - 悬浮窗右键菜单：打开 t3code 工作台；在控制台中打开（文件、状态）；ssh 终端。
  - 控制台右栏只剩这台 VPS 的状态卡片和「打开 t3code 工作台」按钮。
- **去掉的部分**：控制台里的单聊、分工、一起做，以及 @点名、审阅闸门、对话历史，还有把文件拖进对话框插入路径的功能。DOM 锚点 `#history-btn #new-chat #crew #setup #log #composer #mention #msg #stop #send` 已删除，UI 契约测试同步更新。
- **暂时保留、等用户确认效果后再清理的部分**：群聊的后端（`vps/chat.rs`、`store.rs`、`runner.rs`、`dc_chat_*` 命令、灵动岛上的 VPS 会话、退出时的清理），以及 console.js 里只服务于群聊的纯函数和它们的单测。另外，4.7 节「经本机代理访问 GitHub」目前只作用在自带群聊的 ssh 上，改用 t3 之后，要改到 t3 的转发和 `t3 serve` 的环境变量上才能继续生效。
- **文件**：
  - 给 AI 看的小文件：直接用 t3 对话框的「+」。它会上传到 t3 服务端，作为这条消息的附件，有大小和数量上限。
  - 放进 VPS 目录的文件：仍然用控制台的双栏拖动传输。下一步计划在 t3 窗口右侧浮窗里加拖放上传，t3 的远程页面本身无法扩展。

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
- 灵动岛联动：每个 VPS 对话在岛上对应一个会话（`vps-<对话 id>`），标题是「主机 · 目录」，模型一栏显示「Codex @ 主机」这样的文字。AI 工作时状态为「运行中」，最后一次工具调用作为动态显示；对话结束后显示完成和未读，失败时显示错误。角标落在正在发言的 AI 的圆环上；如果这个 AI 没有自己的圆环（例如 Codex 走中转站），会落在标记为它的中转站圆环上，或者对应平台的号池圆环上。在岛上点这个会话会打开控制台并跳到这段对话。上游只加了一个字段 `Session.provider`（为空时不序列化）和 `focus_session` 里的一处分支。已在真实应用里用 CDP 走通：Codex 对话失败后，岛上的状态变为 error，中转站 openai 圆环显示「!」，点击后控制台显示这段对话。
- 退出 AgentIsland（例如托盘菜单的「退出」）时，会对每个还在 VPS 上运行的 AI 并行执行停止命令（`vps::stop_runs`），最多等 6 秒，因为只断开 ssh 并不会结束远端进程。`live_quit_stops_the_agent_on_the_vps` 已在真机上验证：用一个不理会取消信号的替身 AI 模拟应用已退出，`stop_runs` 之后远端没有任何残留。
- 关掉控制台窗口时对话仍在后台运行；重新打开时如果有正在运行的对话，会自动接上（后端为每个对话保留事件，流式增量文本合并存储）。
- 历史对话（`src/dc/vps/store.rs`）：每轮运行结束后保存到 `%APPDATA%\AgentIsland\chats\<id>.json`，内容包括事件、上下文和各 AI 的会话 ID，保留最近 30 个，先写临时文件再重命名。重启后在「历史」里点开就能接着聊，Claude 和 Codex 会续上自己的会话。「新对话」不会删除当前对话。在历史里删除一个还在运行的对话时，会先停止它，并删掉它在岛上的会话；之后后台线程结束时不会再把它写回磁盘，也不会让它重新出现在岛上（已在真实应用里验证）。
- 正在运行的回合会显示已用时间（「工作中… 1m05s」），每秒更新，不会重绘整个对话；从历史恢复的对话没有开始时间，只显示「工作中…」。
- AI 回复里的代码块，鼠标悬停时右上角出现「复制」按钮，只复制代码本身。
- 控制台窗口可见时，每 2 分钟静默重新检测一次在线状态（只检查端口，不登录，状态文字不闪烁）。
- 设置 → 账户 → 「VPS 与 AI」入口已在真实设置窗口里确认：位置和文字都正确，点「打开控制台」会打开控制台窗口。
- 输入框：把文件从文件栏拖进来会插入完整路径（含空格的路径加引号）；↑ 找回上一条消息；Esc 停止正在运行的 AI。
- 上方文件栏默认打开用户目录（`~` 由后端解析为家目录），桌面和下载都只差一层；下方文件栏会自动选中第一台在线的 VPS。
- 性能：点选文件只切换高亮，不再重建整个列表。在 2000 项的目录里，每次点击从 182 ms 降到 1.6 ms（页内计时）。对话里已经渲染过的 Markdown 会缓存起来，流式更新时不再重复解析。
- 文件栏：`.*` 按钮切换是否显示隐藏文件（默认隐藏；隐藏的包括 `.` 开头的文件，以及 Windows 上带隐藏或系统属性的项，如 AppData、Cookies），在文件栏里直接打字可以跳到对应文件名；左侧可以筛选 VPS。
- 每台 VPS 悬停时有「>_」按钮，用 VPS 文件夹的 config 打开一个 ssh 终端窗口，方便安装或登录 AI CLI。
- 文件栏支持键盘操作：↑↓ 选择，Enter 进入，Backspace 上一级，F5 刷新，Ctrl+A 全选。聊天栏宽度可以拖动，并在本机记住。
- 后端错误会翻译成中文（未安装、目录不存在、公钥认证失败、连接被拒绝等）。
- 拖到文件原本所在的文件夹会被拒绝：scp 把文件复制到自己身上会截断它。
- 文件操作（`src/dc/vps/ops.rs`）：双击文件预览前 64 KB，二进制文件不显示内容；右键菜单可以预览、复制路径、重命名（F2）、新建文件夹、刷新。只有 VPS 上的文件能删除，要点两次确认，并且拒绝删除或重命名 `/` 和顶层目录。本机文件请在资源管理器里删（那里有回收站）。远程命令统一走 `sh -c`，不依赖用户的登录 shell；所有路径都用单引号转义。
- 在线状态：控制台打开或点「刷新」时，并行检查每台 VPS 的 ssh 端口，最多约 3 秒，不登录。只有收到 sshd 的 `SSH-2.0-…` 问候才算在线；只能连上端口不算，因为透明代理（TUN 模式）会接受任何连接。经 ProxyJump / ProxyCommand 连接的主机显示「未知」。左侧列表按在线、未知、离线的顺序排列（同一组内保持 config 里的顺序），离线组前有「离线 · N」分隔。第一次打开时，第二栏会自动选第一台在线的 VPS；之后两栏各自记住上次的位置。
- 只开隧道的主机：config 里写了 `SessionType none` 的 Host（只用来转发端口，ssh 登录后不运行任何命令；和 ssh 一样，第一个 SessionType 生效），`dc_vps_list` 标记为 `tunnel_only`。发到这种主机的命令永远等不到回应，以前点它会等满 90 秒超时。现在所有在 VPS 上运行命令的入口（状态读取、文件列表与操作、AI 检测、对话、t3 连接与安装）先经过 `vps::command_host`，遇到它立即返回「{alias} is tunnel-only (SessionType none): it runs no commands」，页面翻成中文。界面上：控制台列表显示「仅隧道」标签，第二栏不会自动选它；t3 选择器把它们放在最后的「只开隧道（不能运行 t3）」分组里，不能点，也不会被自动重新打开；悬浮窗显示「仅隧道」（`.dk-row.tunnel`），不读取状态，点击无反应，右键菜单没有 t3 和「立即刷新」。ssh 终端照常打开（会建立它的隧道），文件拖放传输不经过这一检查。要在同一台机器上用 t3，在 config 里另加一个不写 `SessionType none` 的 Host 指向它。
- 窗口尺寸会适配屏幕：放得下就用 1320×820，否则取工作区的 92%。用 `AgentIsland.exe console` 可以直接打开控制台，适合做桌面快捷方式。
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
- 真实窗口：启动前设置环境变量 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<端口>`，再运行 `AgentIsland.exe console`，就能用 DevTools 协议（CDP）读取控制台页面的 DOM、捕获 JS 错误并截图，锁屏时也能用。已用这种方式确认：13 台主机都能读出来，在线检测正确，第二栏自动选中在线的 VPS 并列出 `/root`，真实 ssh 探测正常，页面没有 JS 错误。验证完要正常重启应用，关掉调试端口。
- 真实 ssh 链路（`#[ignore]`，只碰 `/tmp`，用完清理）：
  - `live_transfer_round_trip`：本机 ↔ VPS 往返，文件名含中文和空格；
  - `live_transfer_between_vpses`：VPS ↔ VPS（`scp -3`，另需设 `AGENTISLAND_LIVE_VPS2`）；
  - `live_stream_over_real_ssh`：把远端命令换成一段按 Claude JSONL 格式输出的脚本，确认提示词经 stdin 送达、逐行流式到达（不是结束后一次性到达）、解析和退出状态都正确；
  - `live_stream_stop_kills_the_remote_process`：停止后远端进程和 pid 文件都已清理。对照实验证实，只断开 ssh 时远端进程会继续运行，所以必须靠停止命令结束它。停止命令固定在 `sh -c` 下执行，不依赖用户的登录 shell。
- **真实 Codex 端到端**（2026-12-02，<国内 VPS>，x86_64，codex-cli 0.172.0，走自建中转站）：`AGENTISLAND_LIVE_VPS=<别名> AGENTISLAND_LIVE_AGENT=codex cargo test -- --ignored live_real_agent --nocapture`。测试通过应用自己的 `Chat` + `SshRunner`，在 `/tmp` 的临时目录里依次执行：
  - 单聊：让 AI 创建文件，VPS 上的内容正确；
  - 续聊：沿用同一个 session id，能说出自己刚建的文件名；
  - 「实现 → 审查」流水线：两个环节都成功，审查环节读到了实现环节写的文件。

  最后删除临时目录。连续两次全部通过，每次约 2 分钟。实测中发现的问题：
  - **模型名**：本机 Codex 配置的 `gpt-6.2-sol` 中转站返回 404（这个 Key 所在分组没有账号支持该模型）。按 `/v1/models` 的列表改用 `gpt-6.1-sol` 后正常；
  - **pid 文件残留**（已修）：远端命令 `exec` 了 agent，正常结束的回合删不掉自己的 pid 文件。现在每一轮开始时，先删掉同一对话前几轮的文件。快照只在「进程运行时间 ≤ pid 文件存在时间 + 5 秒」时，才把这个进程认作本应用启动的，避免 pid 被复用后误标；
  - **偶发断线**：第一次跑时，流水线第一环节在第 15 秒被 VPS 一侧关闭（ssh 报 `closed by remote host`；sshd 日志里只有 session closed，没有客户端断开）。不是 OOM，不是 sshd 的超时设置，用普通 ssh 和后续两次完整测试都没能复现，根因未明；
  - **Codex 自己的插件同步**：每次运行可能在后台起一个 `git fetch` 去 GitHub 拉插件仓库，这台机器访问 GitHub 很慢，会挂好几分钟。`-c features.plugins=false` 能不能避免还没有验证清楚（对照组也没出现新进程），所以没有改配置。
