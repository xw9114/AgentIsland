# 参与 AgentIsland / Contributing

谢谢你愿意帮忙！AgentIsland 只维护 Windows 版，代码在 [`windows/`](../windows/)。

## 从源码构建

需要 Rust（MSVC 工具链）、Node.js，以及 WebView2 运行时（Windows 11 自带）。

```powershell
cd windows
cargo run --locked -p agentisland-rebrand   # 生成 codenotch/ui-dist
cargo build --release --locked
.\target\release\codenotch.exe              # 启动应用（装好的版本叫 AgentIsland.exe）
.\target\release\codenotch.exe doctor       # 自检：凭据、数据源、hooks
```

更多细节（打包、更新、各服务的读取方式）见 [windows/README.md](../windows/README.md)。

## 提交之前

1. 读一遍 [AGENTS.md](../AGENTS.md)：哪些文件可以改，哪些绝不能手改（`ui-dist/`、上游的 `ui/*.html`、`Sources/`、`Tests/`），以及换行符约定（LF）。
2. 在 `windows/` 下运行统一验收脚本，全绿后再开 PR：

   ```powershell
   ./scripts/verify.ps1
   ```

3. **公开仓库，不写真实环境**：代码、测试数据、截图、提交说明里都不要出现真实的主机名、IP、域名、用户名，更不能出现密钥或 token。IP 用 `192.0.2.0/24` 这类文档保留段，域名用 `example.com`。

## 想加一个新的 AI 服务或中转站类型？

先开一个 [Provider Request](https://github.com/xw9114/AgentIsland/issues/new?template=provider_request.yml)，写清楚它的额度接口和凭据存放位置，再动手实现，这样不容易白做。

---

**English**: AgentIsland is Windows-only; the code lives in `windows/`. Read [AGENTS.md](../AGENTS.md) for which files may be changed, run `windows/scripts/verify.ps1` before opening a PR, and never commit real hostnames, IPs, domains, usernames or secrets.
