# Product Overview

> 产品名：**AgentIsland**（仓库 https://github.com/xw9114/AgentIsland ）

## Product Purpose

同时使用多个 AI 编程订阅（Claude / ChatGPT-Codex / Gemini）和多台 VPS 上的 agent 时，信息散落在各家网站、各个终端和各台服务器上：

- 额度还剩多少、什么时候重置，要逐个网站去查；
- 本机 agent 是在干活、在等审批、出错了还是已经干完，要切到终端才知道；
- 多台 VPS 上的 agent 要靠 SSH 一台台登录管理，API Key 分发、文件传输都靠手工。

本产品是一个 **Windows 桌面常驻工具**：平时是屏幕顶部的一个"灵动岛"，用颜色和角标传达状态；展开后集中展示订阅用量与 agent 状态；另有管理后台负责 VPS、API Key 分发、文件传输和多 agent 协作。

## Target Users

- **主要用户**：同时订阅多个 AI 编程工具、在本机和多台 VPS 上运行 CLI agent（Claude Code / Codex CLI / Gemini CLI）的个人开发者。
- **痛点**：
  - 额度信息分散，经常在不知情时被限流；
  - agent 等审批时没人理，白白浪费时间；
  - VPS 上的 agent 配置（API Key、Base URL）分发和文件同步全靠手工，易出错。

## Key Features

1. **灵动岛悬浮窗**：屏幕顶部居中、置顶、无边框的胶囊窗口，鼠标划过展开。
   - 颜色表示状态：工作中 / 空闲 / 报错；
   - 需要审批时出现**动态流光边框**（"蛇皮框"）；
   - 任务完成时右上角出现**未读角标**（类似 QQ 新消息）。
2. **订阅用量面板**：展示 Claude Pro/Max 和 Gemini（通过 Antigravity）的已用比例、重置时间与订阅状态。Codex 当前通过 API Key / 中转站使用，没有订阅额度可显示；如中转站提供余额接口，在 V3 对接。
3. **本机 agent 状态与审批**：监控本机 agent 会话状态；审批请求可在灵动岛上**直接点"允许 / 拒绝"**，结果回传给 agent。
4. **VPS 管理**：添加 / 管理多台 VPS（SSH），查看 VPS 上各 agent 的运行状态。
5. **API 分发（对接现有网关）**：对接已部署的 sub2api 管理接口，管理账号、创建 API Key，并一键把 Key / Base URL 写入指定 VPS 的 agent 配置。本产品**不自建网关**。
6. **文件传输**：本机 ↔ VPS、VPS ↔ VPS 的文件浏览与传输。
7. **多 agent 协作**：一台 VPS 上多个 agent 协同开发同一项目。具体模式待调研开源项目后，选效果最好的方案。

## Business Objectives

个人自用工具，目标如下：

- 一眼掌握所有订阅的额度和重置时间，减少意外限流；
- 缩短 agent 等待审批的空转时间；
- 把多台 VPS 上 agent 的配置与管理从"手工 SSH"变成"界面操作"。

## Success Metrics

- **查看额度**：从鼠标移到岛上到看清全部订阅用量 ≤ 1 秒，不需要打开浏览器。
- **审批响应**：审批请求出现到灵动岛提示 ≤ 2 秒；在岛上点击后，agent 侧 ≤ 2 秒内收到结果。
- **资源占用**：常驻时内存 ≤ 150 MB、CPU 空闲时接近 0。
- **VPS 配置下发**：新建 Key 到写入 VPS 配置一次完成，不需要手动 SSH。

## Product Principles

1. **不打扰**：默认是一个很小的胶囊，只在需要人介入（审批、报错、完成）时才吸引注意。
2. **安全优先**：SSH 凭证、API Key、网关管理令牌全部加密存于本机（Windows 凭据管理器 / DPAPI），不明文落盘，不上传任何第三方。审批通道只接受本机经过认证的请求。
3. **复用而非重造**：
   - 以 [Codenotch](https://github.com/vinzdg/codenotch) 的 Windows 版（`windows/`，Rust + Tauri 2，MIT）为基础 fork 扩展，复用其灵动岛、用量 providers 和会话状态检测；
   - fork 后**更换名称与品牌标识**（Codenotch 名称和设计归原作者），并保留 MIT 版权声明；
   - API 网关直接对接现成的 sub2api；多 agent 协作参考成熟开源方案。
4. **数据源可降级**：订阅用量依赖非官方接口，可能随时失效。某个数据源失效时，只在该卡片上显示"不可用"，不影响其他功能。
5. **分期交付**：每期都能独立使用，不追求一次做完。

## Monitoring & Visibility

- **Dashboard Type**：Windows 桌面应用（Tauri）。灵动岛悬浮窗加独立的设置 / 管理窗口。
- **Real-time Updates**：本机 agent 通过 hooks 推送事件到本地服务；订阅用量定时轮询（间隔可配置）；VPS 状态在后续版本通过 SSH 或守护进程上报。
- **Key Metrics Displayed**：各订阅用量百分比、重置倒计时、订阅状态；各 agent 会话状态、待审批数、未读完成数。
- **Sharing Capabilities**：无（个人工具）。

## 分期规划

| 阶段 | 范围 |
|---|---|
| **MVP** | fork Codenotch Windows 并改名；复用其灵动岛与 Claude 用量；启用上游 Antigravity provider 显示 Gemini 额度；审批流光边框、完成未读角标，以及在岛上直接审批 |
| **V2** | VPS 管理（SSH）、VPS 上 agent 状态查看、文件传输（本机 ↔ VPS、VPS ↔ VPS） |
| **V3** | 对接 sub2api：账号管理、创建 API Key、一键下发到 VPS |
| **V4** | 多 agent 协作同一项目（方案调研后确定）、远程审批 |

## Future Vision

### Potential Enhancements
- **用量历史**：记录各订阅用量曲线，预测何时会被限流。
- **更多数据源**：国内 Coding Plan（智谱、Kimi 等）可按插件方式接入。
- **通知联动**：审批 / 完成事件同步推送到手机。
