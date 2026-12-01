# AgentIsland 多 AI 协作契约（AGENTS.md）

> 本文件是 **Claude**（功能/后端逻辑）与 **UI & QA Agent（Gemini）**（测试与 UI 美化设计）在同一仓库协作的唯一事实源。根目录的 `CLAUDE.md` 与 `GEMINI.md` 均只做入口指针，所有细则以本文件为准。

---

## 1. 职责分工与文件所有权

### Claude（功能开发 / Rust 后端 / 业务逻辑 / 逻辑单测）
- **Rust 与构建**：`windows/codenotch/src/`（自有逻辑集中在 `src/dc/`，上游文件仅做 `// [agentisland]` 最小挂钩）、`windows/codenotch-hook/`、`windows/agentisland-brand/`、`windows/agentisland-rebrand/`、`windows/codenotch/build/`
- **热点配置与验收脚本**：`Cargo.toml`、`tauri.conf.json`、`.github/workflows/windows.yml`、`windows/scripts/verify.ps1`
- **前端业务逻辑**：`windows/codenotch/ui/agentisland/*.js` 中的业务逻辑、状态管理与 Tauri IPC 调用，以及独立 `.html` 页面的 DOM 语义骨架（`id` / `data-*` / 表单字段）
- **逻辑类单测**：Rust 全量单测，以及覆盖 JS 业务逻辑的 `windows/test-agentisland-{island,relay,console,t3panel,vpsdock}.cjs`
- **架构与功能文档**：`docs/agentisland/` 下除 `ui-*.md` 外的全部文档（如 `vps-agents.md`、`relay-usage.md`、`baseline.md`）

### UI & QA Agent / Gemini（UI 美化设计 / 样式系统 / 视觉与契约回归）
- **全部样式**：`windows/codenotch/ui/agentisland/*.css`（含共享令牌 `tokens.css`、独立页样式表与 `island.css`），以及独立页面中尚未抽离或极短页面的内联 `<style>` 块
- **视觉与契约测试**：`windows/test-agentisland-ui-contract.cjs`、Playwright 视觉/暗浅色/交互回归脚本与验收报告
- **UI 文档**：`docs/agentisland/ui-*.md`（视觉规范、设计系统与验收记录）

### 双方禁区（绝不直接修改）
1. **`windows/codenotch/ui-dist/`**：构建产物，由 `agentisland-rebrand` / `build.rs` 从 `ui/` 生成，严禁手改。
2. **上游页面本体 `windows/codenotch/ui/*.html`**（`notch.html`、`settings.html`、`carry.html`、`taskbar.html`、`reset-alert.html`）：必须与上游保持字节一致，以降低同步冲突。AgentIsland 的样式和脚本只通过 `build/rebrand.rs::INJECTIONS` 注入（测试 `rebrand::tests::the_real_pages_can_take_the_injection` 会硬校验）。
3. **上游 macOS 目录 `Sources/`、`Tests/`**：本仓库只维护 Windows，不修改。

---

## 2. 交叉文件契约（HTML / CSS / DOM & IPC）

`console.html`、`t3panel.html`、`t3home.html`、`reason.html`、`vpsdock.html` 是双方最容易交叉的热点文件，遵循以下边界：

- **样式与结构分离**：
  - 复杂页面（`console.html`、`t3panel.html`）目标形态为独立 `.css`（`tokens.css` + 同名 `.css`，由 `rebrand_dir` 自动整目录复制到 `ui-dist/`，无需改动 `INJECTIONS`）；**在独立 `.css` 尚未合入 `main` 前，以及 `t3home.html` / `reason.html` 这类极短独立页中，页面内的 `<style>` 块归 UI & QA Agent，其余 DOM 结构与脚本归 Claude**。
- **DOM 锚点即接口**：JS 依赖的 `id`、`data-*` 属性、表单字段名以及语义状态类（如 `.cur`、`.sel`、`.on`、`.bad`、`.ok`、`.run`、`[hidden]`）属于稳定契约。
  - **UI Agent** 调整视觉、提取或重写样式时，**不得删除或重命名**现有 `id` / `data-*` / 状态钩子。
  - **Claude** 新增功能需要页面元素时，只挂载最小语义骨架与清晰的 `id` / `data-*`，不堆叠大段内联样式，视觉润色交由 UI Agent。
- **灵动岛抗锯齿红线**：修改 `ui/agentisland/island.css` 时必须遵守 `windows/codenotch/ui/README.md` 的约束，不得破坏 `#pillContour`、`#aaDefs`、`body.contour-ready`、SSAA 滤镜、`:root[data-theme="light"]` 浅色主题以及 `prefers-reduced-motion` 降级。
- **WebView2 约束**：禁用 `window.prompt` / `window.confirm`（WebView2 无原生实现），统一使用页内 `<dialog>`；所有页面必须同时适配暗色与浅色以及 1080p/高 DPI。

---

## 3. 工作区隔离、换行符与跨界 Bug 交接

- **禁止同目录并发写**：两个 Agent 不同时在同一个脏工作目录编辑文件。并行开发时各自使用独立的 `git worktree` 与分支：
  - Claude：`feat/*`、`fix/*`
  - UI & QA：`ui/*`、`test/*`
  - 变更验收通过后串行合入 `main`；另一方在自己的 worktree 执行 `git rebase main` 同步。
- **统一换行符（LF）**：根目录 `.gitattributes` 统一约定文本文件为 `LF`（`*.ps1` / `*.bat` / `*.cmd` 为 `CRLF`）。双方写文件统一使用 `LF`，避免产生纯换行符噪音 diff。
- **热点文件单写者**：`Cargo.toml`、`tauri.conf.json`、`build/rebrand.rs`、`.github/workflows/windows.yml`、`windows/scripts/verify.ps1` 由 Claude 统一维护；UI Agent 如需新增 `INJECTIONS` 注入项，在交接中注明由 Claude 统一合入。
- **公开仓库不写真实环境**：本仓库是 `vinzdg/codenotch` 的公开 fork。凡是进入 git 的内容（代码、文档、测试数据、截图、提交说明、PR 描述），都不能写真实的 VPS 别名、主机名、IP、自建服务域名（中转站等）、本机用户名或路径、邮箱，密钥和 token 更是一律不写。
  - 用占位写法：`<国内 VPS>`、`<海外 VPS>`、`<中转站域名>`、`<用户名>`；
  - 示例和测试数据里的 IP 用文档保留段 `192.0.2.0/24`、`198.51.100.0/24`、`203.0.113.0/24`，域名用 `example.com`；
  - 仓库自身的标识（如 workflow 里的 `xw9114/AgentIsland`）不受此限；
  - **自动检查**：`verify.ps1` 第一步会把已跟踪的文件和 `.git/info/private-words` 逐一比对。这个词表每行一个真实名称，放在 `.git` 里，不会被提交，同一个 clone 的所有 worktree 共用。发现任何一项就判失败；本机没有这个词表时跳过这一步。
  - 提交说明 `verify.ps1` 查不到，提交前需要自己检查一遍。
- **只报不越权改后端**：UI & QA Agent 测出 Rust/后端或 JS 业务 Bug 时，**不直接改动 `src/dc/*.rs` 或业务 `.js`**，而是按第 5 节输出精准交接单交给 Claude 修复；同理 Claude 不大改已完成美化的 `.css` 样式体系。

---

## 4. 确定性验收闸门（本地与 CI 统一，合入 `main` 前必过）

**首选统一入口**（由 Claude 维护并与 `.github/workflows/windows.yml` 保持同一份逻辑，本地与 CI 均调用它）：

```powershell
# 在 windows/ 目录下执行
./scripts/verify.ps1
```

`verify.ps1` 必须覆盖全部以下确定性检查（在脚本尚未合入前按相同步骤手动执行）：
1. **脚本语法与全量前端/UI 测试**：`node scripts/check-ui-scripts.mjs`、`.github/workflows/windows.yml` 中的全部上游 UI / i18n 测试、全部 `test-agentisland-{island,relay,console,t3panel,vpsdock}.cjs`，以及存在时的 `test-agentisland-ui-contract.cjs`。
2. **重建 `ui-dist`**：`cargo run --locked -p agentisland-rebrand`。
3. **Rust 全量单测与品牌护栏**：`cargo test --locked`。
4. **`src/dc/` 确定性 Clippy 闸门**（必须先校验 `cargo clippy` 编译退出码，再校验 `src/dc/` 下 0 warning，兼容正反斜杠；上游既有 warning 不拦截）：

```powershell
$clippyOut = & cargo clippy --all-targets --locked --message-format=short 2>&1
if ($LASTEXITCODE -ne 0) { $clippyOut; exit 1 }
$dcWarn = $clippyOut | Select-String "src[\\/]dc[\\/]"
if ($dcWarn) { $dcWarn; exit 1 }
```

涉及样式/布局改动时，另需确认：
- 暗色与浅色模式均无文字对比度异常或裁切；
- 控制台 / 浮窗 / 灵动岛在 Playwright Mock 或真机 WebView2 下 0 console / page error。

---

## 5. 交接模板（Agent 之间传递上下文用）

每次完成一轮任务或发现跨界 Bug，按以下 5 项简要交接：

```markdown
- **分支 / 改动文件**：`<branch>` — 列出改动的路径
- **验证结果**：哪些测试/检查已跑过、是否全绿
- **契约变更**：新增或调整的 `id` / `data-*` / Tauri command / event（无则写“无”）
- **发现的问题 / 待对方处理**：精准文件:行号 + 复现命令 + 建议修法
- **视觉/截图说明**：涉及 UI 改动时的关键变化点
```
