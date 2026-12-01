# AgentIsland UI 视觉规范（Design System）

> 视觉定位：**静谧精工的桌面仪表（Quiet Precision Desktop Instrument）**。参考 Zed、Linear、Raycast 与 Geist 的工程美学——克制、高信息密度、层次分明、不花哨。

## 核心原则

1. **亮度叠层（Luminance Stacking）而非廉价阴影**：暗色采用 4 阶深石墨灰（`#0e0f12` → `#131519` → `#191c22` → `#21252d`），浅色采用 3 阶暖瓷白（`#f5f5f3` → `#fbfbfa` → `#ffffff`），通过微小亮度台阶与半透明 1px 发丝线（`--border-subtle` / `--border-default`）界定结构。
2. **克制的主色与语义色**：主交互色为青黛靛蓝（暗 `#5e8bff` / 浅 `#2f64e8`），状态色（绿/琥珀/红）暗浅两套独立校准，避免高饱和玩具色。
3. **工程化排版**：
   - 正文优先 `Segoe UI Variable Text` + `PingFang SC / Microsoft YaHei UI`，代码/路径优先 `JetBrains Mono / Cascadia Mono`；
   - 字重分三档（`400` 正文、`500` 列表/标签、`600` 标题/重点）；
   - 一切时间、延迟、费用、文件大小、倒计时统一开启 `font-variant-numeric: tabular-nums`。
4. **严格遵守 DOM 与上游契约**：
   - 共享样式变量收敛在 `windows/codenotch/ui/agentisland/tokens.css`；
   - 独立窗口各自加载对应样式表（`console.css`、`t3panel.css` 等），保持全部 `id` / `data-*` / 状态类名不变；
   - `island.css` 严守 `windows/codenotch/ui/README.md` 抗锯齿红线，并同时适配 `:root[data-theme="light"]`。
