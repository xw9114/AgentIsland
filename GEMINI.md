# GEMINI.md

开工前请先完整阅读仓库根目录的 [AGENTS.md](AGENTS.md)（职责分工、文件所有权、验收闸门均以此为唯一事实源，本文件不重复维护清单）。

## 关键红线
1. 绝不手改 `windows/codenotch/ui-dist/`、上游 `windows/codenotch/ui/*.html` 本体、`Sources/`/`Tests/`，也不越权修改 Rust 后端（`src/dc/*.rs`）或业务 JS（`ui/agentisland/*.js`）；测出后端/逻辑 Bug 按 `AGENTS.md` 第 5 节交接给 Claude。
2. 修改样式或提取 `.css` 时不得删除或重命名现有 `id`、`data-*` 与语义状态类；修改 `island.css` 必须遵守 `windows/codenotch/ui/README.md` 的抗锯齿与浅色主题约束。
3. 在独立 `git worktree` 和 `ui/*` / `test/*` 分支开发，统一使用 `LF` 换行；合入 `main` 前通过 `AGENTS.md` 第 4 节统一验收闸门并完成暗/浅色视觉核验。
