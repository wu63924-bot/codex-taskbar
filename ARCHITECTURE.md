# ARCHITECTURE：多平台额度托盘

状态：P1 设计稿。第 2、3、6、7、8、10 节的「目标」部分均为**设计，尚未实现**；第 1 节为已交付的现状。
标注：`已验证`＝源码或官方文档核实；`待验证`＝第三方资料或未实测；`假设`＝设计推测。

## 1. 当前架构（已实现）

### 技术栈

Rust stable + MSVC，`x86_64-pc-windows-msvc`，静态 CRT（`.cargo/config.toml` 的 `+crt-static`），Release `opt-level=s` + LTO + `panic=abort` + `strip`。依赖仅 `serde`、`serde_json`、`windows-sys`。产物 509,440 字节，仅依赖 Windows 系统 DLL。

### 模块

| 文件 | 职责 |
|---|---|
| `main.rs` | 入口、单实例互斥 `Local\CodexTaskbar.SingleInstance`、启动项修正、`--probe`/`--tray-smoke` 模式 |
| `codex.rs` | CLI 发现（`CODEX_TASKBAR_CLI` → PATH → `%LOCALAPPDATA%\OpenAI\Codex\bin` → npm 候选）、`codex app-server --stdio` 子进程、Job Object `KILL_ON_JOB_CLOSE`、JSON-RPC 请求/响应匹配、`account/read` + `account/rateLimits/read`、通知 drain、`Drop` 清理进程树 |
| `worker.rs` | 后台线程；60 秒成功后刷新；60/120/300 秒失败退避；缓存每分钟落盘；账户指纹变化或认证失效时清快照 |
| `tray.rs` | 隐藏消息窗口、`Shell_NotifyIconW` 托盘、`View` 渲染（图标文本、Tooltip ≤127 UTF-16、菜单）、30 分钟 TTL、通知阈值、DPI 适配、`TaskbarCreated` 恢复 |
| `usage.rs` | `Snapshot`/`Window`/`ResetCredit` 数据结构、Codex 额度解析、退避序列 |
| `storage.rs` | `%LOCALAPPDATA%\CodexTaskbar\` 下 `settings.json`/`cache.json`/`log.txt`，`MoveFileExW` 原子替换，日志超 1 MB 时清空重写 |
| `diagnostics.rs` | 错误分类（401/403/429/5xx/认证/代理/超时/格式/未知）、RPC 错误码与 `Retry-After` 提取、代理变量存在性探测 |
| `startup.rs` | HKCU Run 读写、路径修正、单实例互斥封装 |
| `icon.rs` | 运行时绘制数字笔画生成 16/20/24/28/32 px 图标，无字体引擎 |

### 数据流（现状）

```
codex app-server (子进程, stdio)
   ↓ JSON-RPC
codex::Server::read() → usage::parse() → Snapshot
   ↓
worker (线程) → Control.view (Mutex<View>) → PostMessage(UPDATE)
   ↓
tray::update() → 图标 + NOTIFYICONDATAW.szTip
   ↓
storage::save("cache.json") / log()（仅分类字段）
```

### 单点耦合（P2 必须解耦）

- `worker.rs:104-111`、`:188-209` 直接调用 `codex::Server`，无平台抽象。
- `tray.rs:40-110` 的 `View::usable/text/tooltip` 硬编码 Codex 的 5h/Weekly 语义。
- `storage::Cache` 字段即 Codex 语义（`storage.rs:13-29`）。

## 2. 目标架构（设计，未实现）

在 worker 与具体平台之间插入 `provider` 层：worker 面向 `Provider` 列表，tray 面向「平台视图列表」。平台差异用**数据**（窗口列表、能力标志）表达，不用 `if platform == ...` 分支。

```
worker (单线程, 顺序轮询)
  ├─ ProviderState[codex]    → Box<dyn Provider> = CodexProvider(codex::Server)
  └─ ProviderState[opencode] → Box<dyn Provider> = OpenCodeProvider(http)
        ↓ FetchOutcome{skeleton} / FetchError{category,retry_after}
   Views { primary_source, platforms: Vec<PlatformView> } → PostMessage(UPDATE)
        ↓
   tray: 图标(主平台主窗口) + Tooltip(多平台紧凑) + 菜单(按平台分组)
```

### 新增与改动文件

```
src/provider.rs   新增  Provider trait、ProviderInfo、FetchCtx/FetchOutcome/FetchError、build_providers()
src/http.rs       新增  WinHTTP 极简客户端（GET + Bearer，返回 status/body/Retry-After）
src/opencode.rs   新增  OpenCode Go 响应解析 → Snapshot
src/codex.rs      小改  impl Provider（包装现有 read/drain_updates）
src/usage.rs      小改  Snapshot 增加 monthly（#[serde(default)]）
src/worker.rs     中改  ProviderState 循环替代单 Server 轮询
src/tray.rs       中改  Views 渲染；单平台路径保持逐字节等价
src/diagnostics.rs 小改 classify 增加平台参数（401 文案平台化）、HTTP 分类入口
其他文件          不动  main.rs/storage.rs/startup.rs/icon.rs
```

## 3. Provider 接口（最小设计）

```rust
pub enum WindowKind { FiveHour, Weekly, Monthly }

/// 静态描述：平台差异用数据表达，避免 per-platform 分支
pub struct ProviderInfo {
    pub id: &'static str,                 // "codex" | "opencode"
    pub display: &'static str,            // "Codex" | "OpenCode Go"
    pub windows: &'static [WindowKind],   // Codex: [FiveHour, Weekly]
    pub reset_credits: bool,              // Codex=true；OpenCode Go=false（假设）
    pub needs_process: bool,              // Codex=true（子进程）；OpenCode=false
}

pub struct FetchCtx<'a> {
    pub timeout: std::time::Duration,
    pub stop: &'a std::sync::atomic::AtomicBool,
    pub wake: Option<usize>,              // 复用现有 SetEvent 唤醒
}

pub struct FetchOutcome {
    pub snapshot: usage::Snapshot,
    pub account_key: Option<String>,      // Codex 指纹；OpenCode=None
}

pub struct FetchError {
    pub category: String,                 // 复用 diagnostics 的中文分类串
    pub retry_after: Option<u64>,
}

pub trait Provider: Send {
    fn info(&self) -> &'static ProviderInfo;
    /// 阻塞查询；内部分段等待 stop/wake，超时返回网络超时分类
    fn fetch(&mut self, ctx: &FetchCtx<'_>) -> Result<FetchOutcome, FetchError>;
    /// 推送更新探测，默认无（仅 Codex 有 stdout 通知）
    fn drain_updates(&mut self) -> Result<bool, String> { Ok(false) }
    /// 失败后是否必须销毁重建（Codex 子进程=true，HTTP=false）
    fn reset_on_failure(&self) -> bool { false }
}
```

粒度论证：一个 `fetch` + 一个可选 `drain_updates` 覆盖「本地子进程 stdio」与「HTTPS」两种传输；窗口数量与类型差异由 `Snapshot` 的 `Option` 字段 + `ProviderInfo.windows` 表达；错误用统一分类串，使 `worker` 现有的 `diagnostics::retry/auth` 退避逻辑零改动复用。不引入 async runtime、不引入消息队列。

错误与认证状态不得只靠字符串匹配：现有 `diagnostics::auth()`（`diagnostics.rs:91-93`）用「认证失效 / 已登录 / 登录方式」子串判断，`retry()` 依赖它触发 ≥300 秒退避。401 文案按平台改写时，必须满足以下之一，否则认证类退避会静默失效：(a) 平台化文案保留上述关键字；(b) `FetchError` 增加结构化 `auth_invalid: bool`，`retry()` 改用它。P2 推荐 (b)，从根上解除文案与退避逻辑的耦合；若选 (a)，须补回归测试锁定关键字。

## 4. 统一额度数据模型

```rust
pub struct Window {
    pub remaining: f64,          // 0..=100，向下取整展示
    pub resets_at: Option<i64>,  // None = 平台未提供
}

pub struct Snapshot {
    pub five_hour: Option<Window>,
    pub weekly: Option<Window>,
    #[serde(default)] pub monthly: Option<Window>,   // 新增；旧 cache.json 可直接读
    pub reset_count: Option<u64>,                    // None = 平台无此概念
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}
```

规则：

- 字段缺失一律 `None` → 显示「未知」，绝不落 0/100（沿用 `usage.rs` 与 AGENTS 红线）。
- 过期/缓存/估算标记留在视图层：`PlatformView { usable(), unverified_cache, error }`，每个平台各持一份 30 分钟 TTL 判定。
- 缓存文件按平台拆分：`cache.json`（Codex，结构不变，旧文件可直接读）+ `cache-opencode.json`（新增，schema 相同，`account_key` 为空串）。**不引入版本号**：新增字段用 `#[serde(default)]`，分文件隔离使 P2 零迁移风险。
- 磁盘校验需区分平台：现有 `Cache::valid()`（`storage.rs:19-28`）要求 `account_key` 为 16 位十六进制，OpenCode 无账户指纹会永远校验失败。因此扩展为 `Cache::valid_for(platform)`：Codex 沿用现有三条件；OpenCode 跳过 `account_key` 条件，只校验时钟不超前、百分比范围与 `reset_details` 上限。该差异必须在 P3 落地前写进代码，否则 OpenCode 的 30 分钟缓存与重启恢复会失效。

## 5. 模块依赖关系

```
main → tray → worker → provider → { codex → codex::Server , opencode → http }
                   ↓                    ↓
                storage ←──────── diagnostics ← usage
startup / icon 为叶子模块，不反向依赖
```

约束：`provider` 不依赖 `tray`（避免 UI 与采集耦合）；`http` 不依赖 `usage`/`diagnostics`（纯传输层）；错误文案统一由 `diagnostics` 产出。

## 6. 数据流与并发（目标）

- **单 worker 线程顺序轮询**（否决每平台一线程）：HTTP 查询亚秒级，Codex RPC 上限 30 秒，串行最坏叠加约 1 分钟可接受；保留现有 `SetEvent` 唤醒与 `WaitForSingleObject` 等待模型，线程数不增加，符合内存目标。
- 每个平台独立 `ProviderState { failures, deadline, last_error, account_key, view }`，退避完全独立；手动刷新与睡眠唤醒对全部平台置 `refresh`。
- 失败隔离：某平台失败只清该平台的快照与账户键，其他平台照常发布 `UPDATE`。
- 退出回收：`Worker::Drop` → join 线程 → `Server::Drop` 关闭 Job Object 杀整棵子进程树；HTTP 平台无资源需回收。

## 7. 刷新与缓存机制（目标）

| 项 | 规则 | 现状可否复用 |
|---|---|---|
| 成功间隔 | 60 秒 | 复用 |
| 失败退避 | 60 / 120 / 300 秒 | 复用 |
| 认证失效、403 | ≥300 秒 | 复用 |
| `Retry-After` | 取较大值，上限 1 年（沿用 `diagnostics::rpc` 现有 31,536,000 秒限幅） | 复用（HTTP 头解析新增） |
| 推送提前刷新 | 最短 15 秒 | 复用（仅 Codex 有推送） |
| 缓存有效期 | 30 分钟，过期主图标 `--` | 复用 |
| 落盘节流 | 每平台最长每分钟一次 | 复用 |

## 8. 认证与安全方案

### Codex（现状，不变）

由 CLI 管理登录；本工具 `account/read` 传 `refreshToken:false`，账户指纹 = 账户响应 JSON 的 `DefaultHasher`（16 位 hex），不落盘凭据，不写 `auth.json`。

### OpenCode Go（设计，未实现）

额度接口候选（`已验证` 仅指端点存在）：

| 接口 | 认证 | 用途 | 证据 |
|---|---|---|---|
| `GET https://opencode.ai/zen/go/v1/usage` | `Authorization: Bearer <API key>`（认证形式来自第三方资料，`待验证`） | 额度百分比（5h/周/月） | 无凭据请求返回 **401**，仅证明端点存在（`已验证`）；响应结构与认证形式来自 CodexBar 文档（`待验证`） |
| `GET https://opencode.ai/console/api/go/status` | Console 会话 + workspace | 订阅 meter（`usedMicroCents`/`limitMicroCents`） | 无凭据请求返回 **401**（`已验证`）；结构 `待验证` |
| `GET https://opencode.ai/console/api/v2/usage/export?range=7d` | `Bearer oc_sk_...`，需 `Usage › Read` | 按天 CSV 成本导出 | `已验证`（官方文档），非额度百分比 |

凭据方案对比（均零新增 crate，`已验证` `windows-sys` 0.61.2 提供相应 feature）：

| 方案 | 依赖 | 优点 | 缺点 |
|---|---|---|---|
| 环境变量 `OPENCODE_API_KEY` | 无 | 零存储代码，不落盘 | 用户需自行设置系统变量 |
| DPAPI（`Win32_Security_Cryptography`） | 无 | 本机加密文件，可做输入框 | 需新增输入交互 |
| 凭据管理器（`Win32_Security_Credentials`） | 无 | 系统统一管理 | 控制面板可见明文 |

推荐：P3 用环境变量起步；P4 视需要再加 DPAPI。任何方案都不读 OpenCode 的 SQLite 凭据库（需引入 rusqlite，否决）。

强制约束：API key 不得进入日志、错误消息、Tooltip、菜单、崩溃提示；日志仅记 `platform`、`status`、分类、耗时。响应体不落盘（缓存只存解析后的百分比与重置时间）。

### HTTPS 客户端取舍

| 方案 | 新依赖 | 体积 | 备注 |
|---|---|---|---|
| WinHTTP（`Win32_Networking_WinHttp`，`已验证` feature 存在） | 0 | 约 300–400 行 unsafe FFI | 系统 TLS 校验，支持代理；需显式处理代理来源 |
| ureq + rustls | +2 个依赖树 | +1–2 MiB | 代码更短，但违反「新增依赖须充分理由」 |

推荐 WinHTTP。**代理语义差异（重要）**：现有 Codex 路径沿用进程继承的 `HTTP_PROXY` 等环境变量；WinHTTP 默认读系统代理配置而非环境变量。实现须显式判断：检测到代理环境变量时用 `WINHTTP_OPTION_PROXY` 显式设置，否则用自动代理。`proxy_summary()` 的日志口径同步扩展为「代理来源」，仍只记变量名与存在性，不记值。

## 9. 测试策略（目标）

1. 单元测试：OpenCode 响应解析（缺字段、百分比越界、`resetInSec` 缺失 → 未知而非 0）、多平台 Tooltip 127 UTF-16 截断、`classify` 平台化后各状态、`Snapshot` 向后兼容（旧 `cache.json` 反序列化）。
2. HTTP 模拟（不联网、不用真实 key）：`http.rs` 抽出 `fn get(&self, url, headers) -> Result<HttpResponse, HttpError>`，测试注入本地桩；新增 `--probe-opencode <json 文件>` 模式读取本地响应体（复用现有 `--probe` 思路）。
3. RPC 模拟：沿用 `tools\test-rpc.ps1` 13 场景。
4. 交互与恢复：`test-tray.ps1`、`test-recovery.ps1`、`test-interaction.ps1` 全部复跑。
5. 资源：`measure.ps1 -Seconds 600`，Working Set 增幅 <2 MiB。
6. P2 行为等价清单（逐项对照改造前后）：图标文本/颜色/尺寸、Tooltip 全文、菜单条目与勾选态、401 清缓存、退避序列、30 分钟 TTL、单实例、开机启动修正、日志行格式、`--probe` 输出。

## 10. 后续平台扩展方式（只文档化，不写代码）

新增平台的最小步骤：

1. 新建 `src/<platform>.rs`，实现 `Provider`，在 `ProviderInfo` 声明窗口集合与能力。
2. 若为 HTTP 平台，复用 `http.rs`；只需实现响应解析与错误映射到 `diagnostics` 分类。
3. `provider::build_providers()` 注册一行。
4. 如需新窗口类型，扩展 `WindowKind` 与 `Snapshot` 字段（带 `#[serde(default)]`）。
5. 缓存走 `<platform>` 独立文件，不触碰其他平台数据。

不引入：插件动态加载、脚本化 Provider、配置文件声明式解析。

## 11. 风险与待确认决策

| # | 事项 | 影响 | 建议 |
|---|---|---|---|
| 1 | OpenCode `/zen/go/v1/usage` 响应结构与官方文档一致但未实测（`待验证`） | P3 解析代码可能需调整 | P3 开始前用用户自己的 key 实测一次；解析层与抽象层解耦，调整不影响 P2 |
| 2 | HTTPS 客户端选 WinHTTP 还是 ureq | 决定新增依赖与体积 | 推荐 WinHTTP；需用户确认 |
| 3 | 凭据来源：环境变量 vs DPAPI 输入框 | 决定 P3 交互 | 推荐环境变量起步 |
| 4 | 双平台时是否需要第二个托盘图标 | 影响 UI 复杂度 | 默认单图标 + 可配置主来源，双图标留 P4 |
| 5 | WinHTTP 代理来源与现有 env 代理口径是否统一 | 影响网络行为一致性 | 显式支持两种来源，日志标明来源 |
| 6 | Tooltip 双平台内容取舍 | 127 UTF-16 上限 | 主平台不截断，次要平台截断 |

## 12. OpenCode Go 调研结论摘要

`已验证`（官方文档 + 公开探测）：

- 订阅：Go $10/月、Go Plus $40/月、Go Teams $20/人/月（2 人起）；超限可购 Extra Usage。
- 官方文档化 API：`GET https://opencode.ai/console/api/v2/usage/export?range=7d|30d|90d`，Bearer `oc_sk_...`，需 `Usage › Read`，返回按 UTC 日 CSV（requests/tokens/cost），限 300 req/min，429 带 `Retry-After`，401/403/503 语义明确。**不是额度百分比接口**。
- `/zen/go/v1/usage` 与 `/console/api/go/status` 在无凭据时返回 401，说明端点存在。

`待验证`（来自 CodexBar 文档，接入前必须实测）：

- `/zen/go/v1/usage` 返回 `usage.rolling/weekly/monthly.percent`（0..100，1 表示 1%）、`rollingUsage.usagePercent`、`rollingUsage.resetInSec`，weekly 可选，`resets = now + resetInSec`。
- `/console/api/go/status` 返回 `access.meters.fiveHour/week/month` 的 `usedMicroCents`/`limitMicroCents`，百分比 `100*used/limit`；月度重置缺失时用 `access.endsAt`。
- 凭据可来自 `OPENCODE_API_KEY`、OpenCode CLI SQLite 凭据表或旧 `auth.json` 的 `opencode-go` 条目（本项目只采用第一种）。
- 无凭据时可按本地 SQLite 历史估算（固定 $12/$30/$60 分母，`dataConfidence: estimated`）——本项目不实现，无凭据即视为「未配置」。

### 是否消耗模型推理额度

- `/zen/go/v1/usage`、`/console/api/go/status` 与 CSV 用量导出都是计量读取接口，请求体不含模型 prompt，按现有资料不产生推理用量（`待验证`：未用真实 key 实测）。
- 限频：官方只对 CSV 导出写明「与 Console API 其他端点共享 300 次/分钟」，额度接口是否同池未确认（`待验证`）。本项目按 60 秒刷新间隔，不做高频轮询，避免触发限频。
- 结论：可以在不消耗模型推理额度的前提下读取额度，前提是只调用上述计量接口；本项目不会调用推理接口。

来源：

- https://opencode.ai/docs/console/go/
- https://opencode.ai/docs/console/api/usage-export/
- https://github.com/steipete/CodexBar（`docs/opencode.md`、`docs/opencodego.md`，main 分支）
