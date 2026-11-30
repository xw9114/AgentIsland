# island-mvp 端到端验证（任务 24）

> 记录日期：2026-11-30。安装包：`windows/target/release/bundle/nsis/AgentIsland_1.27.0_x64-setup.exe`（3.6 MB，未签名，未发布）。

## 构建
- `cargo build --release --locked -p codenotch-hook --target-dir target/hook`，然后执行 `npx @tauri-apps/cli@2.11.4 build --config tauri.bundle.conf.json`，两步都成功。
- 安装包内主程序为 `AgentIsland.exe`（`mainBinaryName`），hook 程序为 `agentisland-hook.exe`。
  - 这里改掉了一个共存问题：主程序原本仍叫 `codenotch.exe`，安装程序检查"程序是否在运行"时，会把正在运行的原版 Codenotch 当成自己。
- `.github/workflows/windows-package.yml` 已同步改名：安装包、hook、主程序、doctor 日志路径、发布地址。

## 用真实程序跑的端到端测试（脚本见 scratchpad `tools/e2e.ps1`，不修改 `~/.claude/settings.json`）

| # | 场景 | 结果 |
|---|---|---|
| 5 | AgentIsland 没运行时收到审批请求 | ✅ hook 在 354 ms 内退出，退出码 0，无输出，Claude Code 会回到终端审批 |
| 6 | 审批一直没人处理（测试时把超时改成 10 秒） | ✅ 10.05 秒后退出，退出码 0，无输出；灵动岛上的卡片自动消失 |
| — | 审批挂起期间其他事件是否被阻塞 | ✅ 其他事件 29 ms 返回（真实程序，单线程事件服务没有被卡住） |
| — | 普通事件延迟 | ✅ 28 ms |
| — | 不带 token 伪造 `/permission` 请求 | ✅ 返回 401 |
| — | 灵动岛显示审批卡片 | ✅ 截图 `.playwright-mcp/e2e/2-approval.png`：位于屏幕顶部，橙色描边，显示"待审批 1/1"、项目名、标红的"可能有破坏性"、命令与说明，以及允许 / 始终允许 / 拒绝 / 理由 四个按钮 |
| 10 | 任务完成后的未读角标 | ✅ 截图 `4-unread-error.png`：收起状态的胶囊外角上显示红色 "1" |
| — | Codex 走 API Key 时不显示用量环 | ✅ 两张截图里都只有 Claude、Copilot、Antigravity 等，没有 Codex |

## 用模拟 Tauri 环境验证的交互（Playwright + `ui-dist`）
- **新审批到达**：自动展开卡片，计数正确（1/2），倒计时正常，流光动画运行。
- **点击按钮**：选预设理由后发出 `dc_approval_decide(deny, "先不要执行")`，随后所有按钮禁用。
- **请求处理完**：流光消失；报错状态下角标显示 "!"；卡片展开 1.5 秒后发出 `dc_island_seen`。
- **顶部位置**：角标位于胶囊外侧下角，超过 9 条显示 "9+"。
- **自定义理由窗口**：请求仍在时可以 Ctrl+Enter 提交并关闭窗口；请求已失效时显示提示，不会发出任何决定。

## 需要你手动确认的项（涉及真实 Claude Code 会话或安装 hooks）
| # | 场景 | 现状 |
|---|---|---|
| 1 | 与原版 Codenotch 同时运行 | 程序层面已隔离（数据目录、端口、hook、token 请求头、自启动项、窗口类、identifier、主程序名都不同，并由 `tests/brand_guard.rs` 守护），但没有和真实安装的 Codenotch 一起实测 |
| 2 | 真实 Claude Code 中点"允许"后命令执行 | 链路各段都有自动化测试；需要在设置里点"重新安装 hooks"后实际试一次 |
| 3 | 点"拒绝"并选理由，Claude 能收到理由 | 同上 |
| 4 | "始终允许"后同类命令不再询问 | 需要实测：检查 `.claude/settings.local.json` 中是否新增了规则 |
| 7 | 先在终端处理，灵动岛卡片随后消失 | 取消规则已有单元测试和集成测试；需要实测 |
| 9 | 限流（StopFailure）时灵动岛变红 | 状态机已有单元测试；实测时，本机还有其他正在运行的 Claude 会话被推断为"等待中"，按优先级显示为橙色，这符合设计（待审批 > 报错） |
| 11 | 前台全屏时收起 | 沿用上游逻辑，未改动 |

## 已知事项
- Antigravity 凭证已过期，Gemini 额度需要重新登录 Antigravity 或安装 `agy` 后才能显示（见 `usage-check.md`）。
- 安装包未签名，首次运行时 SmartScreen 会拦截，需要点"更多信息 → 仍要运行"；自动更新的签名密钥尚未生成。
