# CLAUDE.md

开工前请先完整阅读仓库根目录的 [AGENTS.md](AGENTS.md)（职责分工、文件所有权、验收闸门均以此为唯一事实源，本文件不重复维护清单）。

## 关键红线
1. 绝不手改 `windows/codenotch/ui-dist/`、上游 `windows/codenotch/ui/*.html` 本体及 `Sources/`/`Tests/`。
2. 不与 UI & QA Agent 在同一脏工作目录并发修改；文本文件统一使用 `LF` 换行。
3. 合入 `main` 前必须通过 `AGENTS.md` 第 4 节的统一验收闸门（`windows/scripts/verify.ps1`）。
