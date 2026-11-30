# 用量面板验证（island-mvp 任务 23）

> 记录日期：2026-11-30。凭证和 token 均未记录。

| 需求 | 检查方式 | 结果 |
|---|---|---|
| 2.1 Claude 显示会话和每周窗口、重置时间 | `cargo test -p codenotch agentisland_live_claude_usage -- --ignored --nocapture`（用本机 Claude Code 登录信息调用一次官方用量接口） | ✅ 返回 `session`（Current session）和 `weekly_all`（Weekly, all models）两个窗口，比例都在 0–100% 之间，都带重置时间。`doctor` 显示凭证有效，plan 为 pro |
| 2.2 Gemini（Antigravity）额度 | `agentisland doctor` | ⚠️ 检测到 `~/.gemini/antigravity`，但 Credential Manager 里的 `gemini:antigravity` 凭证**已过期**，本地 language server 没有运行，也没装 `agy` CLI。卡片会显示需要登录或出错，不会显示编造的数字。**需要用户重新登录 Antigravity，或安装官方 `agy` CLI 并登录** |
| 2.3 没有 `~/.codex/auth.json` 时不显示 Codex | 单元测试 `dc::providers::tests::api_key_codex_shows_no_usage_cell` | ✅ 已修复：上游在"装了 Codex 但没用 ChatGPT 登录"时仍会显示一张"尚无用量快照"的空卡片。现在在广播前把状态置为 `absent`，卡片不再出现。Codex 的工作状态检测（activity.rs）不受影响 |
| 2.4 悬停卡片显示各窗口、重置倒计时 | Playwright 加载 `ui-dist/notch.html`（模拟 `__TAURI__`） | ✅ 卡片正常渲染（上游逻辑未改动） |
| 2.5 失败时可见降级、不编造数据 | 沿用上游 `stale`、`needsAuth`、`error` 逻辑 | ✅ 未改动 |
| 2.6 轮询遵守最小间隔和 429 退避 | 沿用上游 | ✅ 未改动；实测调用一次，没有加密轮询 |
| 品牌隔离 | `agentisland doctor` | ✅ 配置位于 `%APPDATA%\AgentIsland\config.json`，端口 48677，标题为 "AgentIsland doctor" |

## 待用户处理
- 重新登录 Antigravity，或安装 `agy` CLI，Gemini 额度才能显示。
