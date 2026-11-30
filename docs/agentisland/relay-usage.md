# 中转站额度（relay-usage）

> 2026-12-01。中转站逐个手动添加；自建 sub2api 每个上游平台一个圆环。

## 用户看到的效果

| 类型 | 设置里的"类型" | 圆环 | 悬停卡片 |
|---|---|---|---|
| 别人的中转站（new-api / one-api 及其衍生） | 自动识别 / new-api | 已用 ÷ 总额度；不限额的 key 不画弧，只显示已花费金额 | 剩余 / 总额 |
| 别人的中转站（sub2api） | 自动识别 / sub2api（用户密钥） | 有总额度时显示额度；否则显示最紧的限额窗口（5h / 1d / 7d、每日 / 每周 / 每月）；纯钱包余额模式只显示余额 | 各窗口与重置时间 |
| **自建 sub2api** | 自建 sub2api（管理员密钥） | **每个上游平台一个环**（Claude、OpenAI、Gemini、Antigravity、Grok……），显示该平台账号池的**真实剩余余量** | 每个账号的占用、状态与重置时间；**鼠标停在环里显示「健康数/总数」** |

不同平台分开显示，是为了让"Claude 挂了但 Gemini 正常"能一眼看出来。

## 自建 sub2api 的计算方法

数据来源：
- `GET /api/v1/admin/accounts`：分页读取账号列表；
- `POST /api/v1/admin/accounts/usage/batch`：每批最多 100 个账号，`force:false`，只读 sub2api 自己的缓存，不会每次轮询都去探上游。

**账号健康**：必须同时满足以下全部条件。
- `status == "active"`；
- `schedulable == true`；
- `rate_limit_reset_at`、`overload_until`、`temp_unschedulable_until` 都不在未来；
- `expires_at` 没有过期。

**单个账号的剩余**：
- 不健康：0；
- 健康：1 − 该账号最紧窗口的利用率。优先看通用窗口 `five_hour`、`seven_day`、`gemini_shared_daily`，这几个都没有时再看其他已计量的窗口；
- 健康但 sub2api 没有给出利用率（比如 API Key 型账号）：按 1（完全可用）计，卡片上注明"无额度数据，按可用计"。

**平台环**：
- 已用 = 1 − Σ 剩余 ÷ 账号总数。不健康的账号拉低剩余，所以环反映的是真正还能用的量；
- 重置时间：取"正在占用额度的账号"里最早的恢复时间，包括限流解除时间和窗口重置时间。

**管理员密钥权限**：在 sub2api 后台新建一个受限管理员密钥，只勾选 `accounts.read` 和 `accounts.usage.read`。权限名取自 sub2api `backend/internal/pkg/adminaccess/catalog.go`。

## 请求与安全

- **密钥存储**：密钥只存在 Windows 凭据管理器里，目标名 `AgentIsland/relay/<id>`。`config.json` 只保存名称、地址、类型、单位和图标。设置页永远拿不到已保存的密钥，只知道"有没有"。
- **请求方式**：密钥只通过请求头发给它所属的那个中转站。普通密钥用 `Authorization: Bearer`，管理员密钥用 `x-api-key`。
- **错误信息**：报错内容里不会出现密钥，这一点有测试保证。
- **http 地址**：设置页和列表都会提示"明文传输"。
- **地址规范化**：地址末尾的 `/v1`、`/api/v1` 会被去掉，因此直接粘贴 OpenAI 风格的 base URL 也能用。
- **轮询频率**：每 5 分钟读一次。点击圆环会立即重读，但同一个中转站 30 秒内最多重读一次。
- **读取失败**：网络失败时保留上次的读数并标记为过期；鉴权失败（401/403）时清空旧读数，避免吊销后的密钥还显示旧数字；超过 15 分钟没有成功读取也会标记为过期。

## 依据（读过的源码）

- **new-api**：`controller/billing.go`。`hard_limit_usd` = 剩余 + 已用，`total_usage` = 已用 × 100；单位跟随站点设置；不限额的 key 返回 100000000；错误以 HTTP 200 + `error` 对象返回。
- **sub2api**：
  - `handler/gateway_handler.go` 中的 `Usage` 处理两种模式 `quota_limited` 和 `unrestricted`；
  - 账号字段见 `handler/dto/types.go` 的 `Account`；
  - 账号额度结构见 `service/account_usage_service.go` 的 `UsageInfo` / `UsageProgress`；
  - 状态和平台常量见 `domain/constants.go`。
- **线上实测**：对 `api.xw9114.online` 发不带密钥的请求，`/v1/usage` 和 `/api/v1/admin/accounts` 都返回 401（路由存在）；sub2api 的错误 `code` 是字符串（如 `"UNAUTHORIZED"`），解析时已兼容。

## 测试

- **Rust**：
  - `dc::relay::parse`：解析与账号池计算，共 19 项；
  - `dc::relay::fetch`：用本地假中转站测地址规范化、自动识别、鉴权失败只请求一次、分页与 100 个一批，共 9 项；
  - `dc::relay`：读取结果转成圆环、过期与鉴权降级、增删改校验，共 16 项；
  - `dc::secrets`：内存实现测试；另有一项可选测试会对真实凭据管理器做写入、读取、删除，需手动开启，已实测通过。
- **前端**：`test-agentisland-relay.cjs`，共 10 项。
- **Playwright**（模拟 Tauri 环境）：
  - 灵动岛：圆环、环内健康数、中文卡片、点击刷新；
  - 设置页：添加、测试、保存、两步删除。

## 已知限制

- 灵动岛窗口宽度有限，圆环总数（上游订阅环 + 中转站环）建议不超过 9 个。环太多时，可以在 设置 → 账户 里关掉暂时不看的上游订阅环。
- 托盘菜单和任务栏模式目前不显示中转站环，它们由上游的独立代码绘制。
