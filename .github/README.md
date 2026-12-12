<div align="center">

# AgentIsland

**给 Windows 上的 AI 编程玩家做的「灵动岛」**
额度一眼看清 · Claude Code 审批不用切回终端 · 多台 VPS 上的 AI 一处管

[![Windows](https://github.com/xw9114/AgentIsland/actions/workflows/windows.yml/badge.svg)](https://github.com/xw9114/AgentIsland/actions/workflows/windows.yml)
[![Release](https://img.shields.io/github/v/release/xw9114/AgentIsland?label=release)](https://github.com/xw9114/AgentIsland/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/xw9114/AgentIsland/total)](https://github.com/xw9114/AgentIsland/releases)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)
[![License](https://img.shields.io/badge/license-MIT-green)](../LICENSE)

[中文](#为什么做它) · [English](#english)

![AgentIsland：屏幕顶部是灵动岛与额度圆环，下面弹出 Claude Code 的审批卡片；右侧边缘是 VPS Dock](../docs/agentisland/screenshots/hero.png)

<a href="https://github.com/xw9114/AgentIsland/releases/latest/download/AgentIsland-Setup.exe"><img src="../docs/design/download-windows.svg" alt="下载 Windows 版" height="48"></a>

</div>

## 为什么做它

同时开着 Claude Code、Codex、Cursor，挂着几个中转站，再加上两三台 VPS 在后台跑 Agent，你大概经常这样：

- 不知道哪个额度快用完了，等它报 429 才发现；
- Claude Code 弹出权限请求，人却在浏览器里，回来一看它已经干等了十分钟；
- 想看 VPS 上的 AI 还在不在跑，得一台一台 ssh 上去 `ps`。

AgentIsland 是贴在屏幕边缘的一条小黑岛，把这三件事收在一个地方。

## 它能做什么

### 1. 所有额度，一圈看完

每个 AI 服务一个圆环，颜色随用量从绿到红；鼠标停上去，能看到每个限额窗口还剩多少、什么时候重置。

- **Claude**（多账号）、**Codex**、**Cursor**、**GitHub Copilot**、**Antigravity**、**Z.ai GLM**、**Grok**、**OpenCode**、**DeepSeek**、**Qoder**、**Mistral**、**Command Code**……没装的服务不会占位置；
- **中转站额度**：new-api / one-api 及其衍生站、sub2api 都能接。自建 sub2api 用管理员密钥读取上游账号池，**每个上游平台一个环**，鼠标停在环里显示「健康数 / 总数」，Claude 挂了、Gemini 还正常，一眼就能看出来；
- Claude 在干活时，圆环里有一道细弧在转；等你处理时，变成琥珀色并闪烁。

### 2. 在灵动岛上审批 Claude Code

Claude Code 要跑命令、改文件时，请求直接弹到岛上：**允许 / 拒绝 / 总是允许**，不用切回终端。超时没处理会自动退回终端，照常审批，不会卡死会话。可能有破坏性的命令会额外标注出来。

### 3. VPS 与 AI 控制台

![VPS 与 AI 控制台：左侧 VPS 列表，中间双栏文件管理，右侧是选中 VPS 的状态与正在运行的 AI](../docs/agentisland/screenshots/console.png)

- **直接沿用你的 `~/.ssh/config`**：不重复录入，主机指纹、ssh-agent、跳板机配置照常生效。添加 VPS 时自动生成 ed25519 密钥，并给出一行可重复执行的公钥安装命令；
- **双栏文件管理**：本机 ↔ VPS、VPS ↔ VPS 拖拽传输，也能从资源管理器直接拖进去；
- **一眼看到 VPS 上谁在跑**：负载、内存、磁盘，装了哪些 AI CLI，正在运行的 Claude Code / Codex / Gemini CLI 各在哪个目录、跑了多久；
- **VPS Dock**：屏幕边缘的一列小胶囊，每台 VPS 一个表情，在线、离线、有 AI 在干活一看便知，可以拖动，也能收进屏幕边缘；
- **t3code 工作台**：一键在 VPS 上启动 [t3code](https://github.com/pingdotgg/t3code)，经 SSH 隧道在本地窗口打开，多 Agent 委派、并行线程、worktree 都在里面；还能让 VPS 借本机代理访问 GitHub。

## 快速开始

1. **下载安装**：[AgentIsland-Setup.exe](https://github.com/xw9114/AgentIsland/releases/latest/download/AgentIsland-Setup.exe)。安装到当前用户，不需要管理员权限；系统里没有 WebView2 时会自动下载。
2. **第一次运行时看到「Windows 已保护你的电脑」**：安装包还没有代码签名，点「**更多信息**」→「**仍要运行**」即可。
3. **连接 Claude Code**：第一次启动时，岛上会弹出「连接 Claude Code」，点「**连接**」就行。连接后才能看到 Claude 的工作状态，并在岛上审批。错过了也没关系：右键托盘图标 → 设置 → **账号** → 在 Claude 那一行打开「**允许 Claude Code 通知 AgentIsland**」。
4. **可选**：在 **账号** 页最下方「**中转站额度**」里添加中转站；在托盘菜单「**VPS 与 AI 控制台…**」里管理 VPS。

之后有新版本时，设置里会提示更新。

## 隐私与安全

- **不收集任何使用数据**，没有统计或埋点。应用只访问各 AI 服务自己的额度接口、你添加的中转站，以及 GitHub 的版本检查接口；
- 中转站密钥等敏感信息存放在 **Windows 凭据管理器**（`AgentIsland/…`），不写进配置文件，也不写进日志；
- 审批服务只监听 `127.0.0.1`，每台机器生成一个独立令牌，并校验请求来源；
- SSH 走系统自带的 OpenSSH，`BatchMode=yes`，应用从不经手你的密码。

## 与 Codenotch 的关系

AgentIsland fork 自 [vinzdg/codenotch](https://github.com/vinzdg/codenotch)（MIT）的 Windows 版。额度圆环、悬停卡片和各服务的读取逻辑都来自上游；灵动岛审批、中转站额度、VPS 控制台、VPS Dock 和 t3code 集成是 AgentIsland 新增的。

两者可以**同时安装、互不干扰**：数据目录、端口、hook 程序名和开机启动项都是分开的。

## 常见问题

<details>
<summary>装好后岛上没有 Claude 的状态，也收不到审批？</summary>

确认已经连接 Claude Code：首次启动时岛上的「连接」，或者 设置 → 账号 → Claude 那一行的「允许 Claude Code 通知 AgentIsland」。它会在 `~/.claude/settings.json` 里写入 AgentIsland 自己的 hook，不会改动你已有的其他 hook。关掉它会只删掉这些 hook。打开后，新开的 Claude Code 会话就会生效。
</details>

<details>
<summary>报 bug 时要附什么？</summary>

在命令行运行 `"%LOCALAPPDATA%\AgentIsland\AgentIsland.exe" doctor`（安装位置不同就换成你的路径），把输出贴进 issue；运行日志在 `%APPDATA%\AgentIsland\run.log`。贴之前请检查一遍，删掉主机名、IP 之类的私人信息。
</details>

<details>
<summary>支持 macOS 或 Linux 吗？</summary>

AgentIsland 目前只维护 Windows。macOS 用户可以直接用上游的 [Codenotch](https://github.com/vinzdg/codenotch)。
</details>

## 参与贡献

欢迎提 issue 和 PR。开发约定、文件分工和合并前必须通过的检查，都写在 [AGENTS.md](../AGENTS.md)；从源码构建请看 [windows/README.md](../windows/README.md)。合并前在 `windows/` 下运行：

```powershell
./scripts/verify.ps1
```

如果 AgentIsland 帮到了你，点个 ⭐ 就是对它最大的支持，也能让更多人看到它。

## License

[MIT](../LICENSE)。上游 Codenotch 的版权归其作者所有。

---

## English

**AgentIsland** is a Windows "dynamic island" for people who code with AI. It sits on a screen edge and:

- **Shows every usage limit at a glance**: Claude (multiple accounts), Codex, Cursor, GitHub Copilot, Antigravity, Z.ai GLM, Grok, OpenCode, DeepSeek, Qoder, Mistral, Command Code, plus **API relays** (new-api / one-api / sub2api). A self-hosted sub2api gets one ring per upstream platform, showing the real headroom left in its account pool.
- **Lets you approve Claude Code permission requests on the island**: Allow / Deny / Always allow, without switching back to the terminal. If you don't answer in time, the request falls back to the normal terminal prompt.
- **Manages your VPSes and the AI agents on them**: reads your existing `~/.ssh/config`, has a two-pane file manager with drag-and-drop transfers, shows which Claude Code / Codex / Gemini CLI processes run where, has an edge dock with one status pill per VPS, and opens [t3code](https://github.com/pingdotgg/t3code) on a VPS over an SSH tunnel with one click.

**Get started**

1. Download [AgentIsland-Setup.exe](https://github.com/xw9114/AgentIsland/releases/latest/download/AgentIsland-Setup.exe). It installs per user, with no admin rights needed.
2. The installer is not code-signed yet. If SmartScreen appears, choose **More info → Run anyway**.
3. On first launch the island asks to **Connect Claude Code**: click **Connect**. You can also do this later under tray icon → Settings → **Accounts** → **Let Claude Code notify AgentIsland** on the Claude row.

**Privacy**: no telemetry. Secrets live in Windows Credential Manager, the approval server listens on loopback only with a per-install token, and SSH goes through the system OpenSSH.

AgentIsland is a fork of [vinzdg/codenotch](https://github.com/vinzdg/codenotch) (MIT) and can be installed side by side with it.
