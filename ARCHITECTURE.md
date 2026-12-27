# ARCHITECTURE：多平台额度托盘

状态（2026-12-24）：本文的 P2/P3 起始架构已由 P6 托管账户、任务栏浮层与 Phase 2 单账户暖会话扩展。当前实现以 `src/` 和第 20–21 节为准；OpenCode Go 可选启用，但真实额度尚未验收，不正式支持。Phase 2 源码已正式合并，候选已构建，运行 EXE/`dist` 尚未替换。
标注：`已验证` 表示有源码或文档证据；`待验证` 表示仍缺真实服务或目标环境证据；阶段记录保留历史上下文。

## 1. 当前架构（已实现）

### 技术栈

Rust stable + MSVC，目标 `x86_64-pc-windows-msvc`，静态 CRT（`.cargo/config.toml` 的 `+crt-static`），Release 使用体积优化、LTO、`panic=abort` 与 strip。依赖及版本以 `Cargo.toml` / `Cargo.lock` 为准；当前候选大小和哈希记录在 `VALIDATION.md`。

### 模块

| 文件 | 当前职责 |
|---|---|
| `main.rs` | 入口、单实例、启动项修正、`--probe` 模式 |
| `accounts.rs` / `account_ui.rs` | 托管账户模型、隔离存储与原生账户管理窗口 |
| `managed.rs` / `codex.rs` / `codex_managed.rs` | Codex 托管连接、归属核验、App Server RPC、逐账户采集/缓存与单账户暖会话；`codex_managed` 仅读认证缓存元数据做变化回退 |
| `worker.rs` | 托管采集（独占 `WarmSlot`）与可选平台槽调度、状态发布及独立退避 |
| `provider.rs` | 平台额度模型、结构化错误与 Provider 接口 |
| `http.rs` / `opencode.rs` | WinHTTP 白名单请求（64 KiB 响应上限）与 OpenCode Go Provider；真实额度未验收 |
| `tray.rs` | Win32 消息窗口、菜单（含暖会话子菜单）、通知、托盘兜底与浮层调度 |
| `taskbar.rs` | 任务栏浮层绘制、位置、可见性和资源管理 |
| `storage.rs` | 设置（含默认关闭的 `warm_session`）、OpenCode 缓存、原子文件写入与脱敏日志；旧 `cache.json` 不再读写 |
| `startup.rs` / `icon.rs` | HKCU Run 管理、单实例封装及托盘图标生成 |

### 当前数据流

```text
Codex 托管账户 → managed::Monitor → codex App Server / JSON-RPC
       ↓ 逐账户校验、调度与缓存
worker + tray → 额度视图 → 任务栏浮层 / 菜单 / 通知

可选 OpenCode Go Provider → http::get (WinHTTP) → 独立解析与缓存
```

`managed` 负责账户绑定和 Codex 采集；平台专属 HTTP 协议留在 Provider 模块。托盘与任务栏按已发布的额度视图渲染，不自行发网络请求。

## 2. Provider 层与历史设计

Provider 抽象当前服务于可选平台槽；Codex 托管账户由 `managed::Monitor` 负责，不再创建默认 Codex Provider。当前模块职责与数据流见第 1 节及第 20 节。下方 P2/P3 记录保留历史实现背景，不代表当前运行路径。
> 第 3–19 节包含接口/模型说明与各批次历史记录；其中的方案、接口路径和运行数据可能已被后续实现取代。当前运行路径与状态以第 1、8、20 节及 `VALIDATION.md` 为准。

## 3. Provider 接口（已实现，`src/provider.rs`）

```rust
pub mod window_kind {
    pub const FIVE_HOUR: &str = "five_hour";
    pub const WEEKLY: &str = "weekly";
    pub const MONTHLY: &str = "monthly";   // P3：OpenCode Go 月度窗口
}

pub enum ErrorKind { Auth, Denied, Network, Timeout, RateLimited, Parse, Internal, Unknown }

pub struct ProviderError {
    pub kind: ErrorKind,
    pub message: String,              // 用户可见中文文案，仅用于展示与日志
    pub retry_after: Option<u64>,
}

pub struct QuotaWindow { pub kind: String, pub remaining: f64, pub resets_at: Option<i64> }
pub struct QuotaSnapshot {
    pub windows: Vec<QuotaWindow>,    // 条目缺失 = 额度未知；remaining == 0.0 = 真实耗尽
    pub reset_count: Option<u64>,
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}

pub struct FetchCtx { pub wake: Option<usize>, pub stop: Arc<AtomicBool> }
pub struct FetchOutput { pub snapshot: QuotaSnapshot, pub account_key: Option<String> }

pub trait Provider {                  // 不强制 Send：仅在 worker 线程内构造与使用
    fn id(&self) -> &'static str;     // "codex" / "opencode"
    fn fetch(&mut self, ctx: &FetchCtx) -> Result<FetchOutput, ProviderError>;
    fn on_wake(&mut self) -> Result<bool, ProviderError> { Ok(false) }  // 推送通知
    fn on_success(&mut self) {}
    fn on_failure(&mut self, _error: &ProviderError) -> Option<String> { None }
    // P3：缓存按平台分文件，文件名校验与过期规则由实现自持
    fn load_cache(&mut self, now: u64) -> Option<(QuotaSnapshot, String)>;
    fn save_cache(&mut self, snapshot: &QuotaSnapshot, account_key: &str) -> bool;
}
```

与 P1 设计稿的差异（均为落地简化，理由如下）：

- 未引入 `ProviderInfo`／`WindowKind` 枚举：窗口种类由 `QuotaWindow.kind` 与 `window_kind` 常量表达，`reset_count: None` 即表示平台无此概念，避免为单平台新增无消费者的静态描述结构。
- 未在 `FetchCtx` 加 `timeout`：超时由实现内部负责（Codex 沿用 30 秒 RPC 超时），给接口加字段才是过度设计。
- `drain_updates` → `on_wake`；`reset_on_failure` → `on_failure`（返回失败前观察到的账户指纹，供上层判断账户切换）。
- 错误由 `FetchError{category}` 改为 `ProviderError{kind, message, retry_after}`：`kind` 驱动退避与清缓存，不再依赖文案匹配。
- trait 去掉 `Send`：`codex::Server` 持有 Win32 句柄，Provider 只在 worker 线程内使用，去掉约束可避免 `unsafe impl Send`，代价为零。

## 4. 统一额度数据模型

```rust
// 内存模型（src/provider.rs）：可扩展窗口集合，新增平台只加 kind
pub struct QuotaWindow { pub kind: String, pub remaining: f64, pub resets_at: Option<i64> }
pub struct QuotaSnapshot {
    pub windows: Vec<QuotaWindow>,
    pub reset_count: Option<u64>,
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}

// 磁盘与 --probe 沿用旧结构（src/usage.rs，本轮未改动）
pub struct Snapshot {
    pub five_hour: Option<Window>,
    pub weekly: Option<Window>,
    pub reset_count: Option<u64>,
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}

// 双向转换：five_hour ↔ kind="five_hour"，weekly ↔ kind="weekly"，其余 kind 不落盘
impl From<Snapshot> for QuotaSnapshot { /* ... */ }
impl From<&QuotaSnapshot> for Snapshot { /* ... */ }
```

规则：

- 条目缺失表示「额度未知」，`remaining == 0.0` 表示真实耗尽；`resets_at: None` 表示平台未提供。两者都不会落成 0 或 100。
- 过期与缓存标记留在视图层：`View { usable(), unverified_cache, error }`，P2 单平台一份，P3 起每平台一份，30 分钟 TTL 判定不变。
- **历史兼容**：旧 `cache.json` 格式曾供 P2 Codex Provider 使用；P6 已删除其生产读写代码。现有旧文件不会自动读取或删除。托管账户缓存按账户隔离；OpenCode（若启用）使用 `cache-opencode.json`。
- 磁盘缺失窗口表示未知，绝不填成 0 或 100；缓存过期按当前 Provider/托管账户路径的验证规则处理。

## 5. 模块依赖关系（P2/P3 基线）

```
main → tray → worker → provider → { codex → codex::Server , opencode → http }
                   ↓                    ↓
                storage ←──────── diagnostics ← usage
startup / icon 为叶子模块，不反向依赖
```

约束：`provider` 不依赖 `tray`（避免 UI 与采集耦合）；`http` 不依赖 `usage`/`diagnostics`（纯传输层）；错误文案统一由 `diagnostics` 产出。

## 6. 数据流与并发（P2/P3 基线）

- **单 worker 线程顺序轮询**（否决每平台一线程）：HTTP 查询亚秒级，Codex RPC 上限 30 秒，串行最坏叠加约 1 分钟可接受；保留现有 `SetEvent` 唤醒与 `WaitForSingleObject` 等待模型，线程数不增加，符合内存目标。
- 每个平台独立 `ProviderState { failures, deadline, last_error, account_key, view }`，退避完全独立；手动刷新与睡眠唤醒对全部平台置 `refresh`。
- 失败隔离：某平台失败只清该平台的快照与账户键，其他平台照常发布 `UPDATE`。
- 退出回收：`Worker::Drop` → join 线程 → `Server::Drop` 关闭 Job Object 杀整棵子进程树；HTTP 平台无资源需回收。

## 7. 刷新与缓存机制（P2/P3 基线）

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

### OpenCode Go（可选代码，真实额度未验收）

Provider、解析与离线测试已经编码；历史真实 key 请求曾返回 401。真实额度响应、百分比、重置时刻及与官方控制台的数值一致性尚未验收，因此不视为正式支持。

| 接口 | 认证 | 用途 | 证据 |
|---|---|---|---|
| `GET https://opencode.ai/inference/go/v1/usage` | `Authorization: Bearer <API key>` | Go 额度窗口 | 源码使用此端点；历史 key 请求返回 401；真实额度结构与数值仍待验证 |
| Console 状态与 CSV 用量接口 | Console 会话或官方文档规定的 API key | 订阅 meter / 用量导出 | 调研资料；不是当前 Provider 的额度采集路径 |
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

## 9. 测试策略与现状

1. 单元测试覆盖 Provider 解析、缓存校验、调度退避、账户隔离、任务栏布局、通知去重与 HTTP 响应边界。
2. `http.rs` 的响应处理在不联网条件下测试空响应、错误传播、恰好 64 KiB 与超限拒绝；WinHTTP 实际网络请求另行验证。
3. RPC 模拟沿用 `tools\\test-rpc.ps1`；托盘、交互与恢复脚本需在没有运行实例的隔离桌面环境执行。
4. `test-tray.ps1 -RestartExplorer` 会重启 Explorer，必须先保存桌面工作；不作为普通自动回归步骤。
5. 性能与 Windows 版本/DPI/多屏实测记录在 `PERFORMANCE.md`、`VALIDATION.md`，旧采样不能替代当前版本验证。

## 10. 可选平台扩展设计（历史方案）

新增平台的最小步骤：

1. 新建 `src/<platform>.rs`，实现 `Provider`，在 `ProviderInfo` 声明窗口集合与能力。
2. 若为 HTTP 平台，复用 `http.rs`；只需实现响应解析与错误映射到 `diagnostics` 分类。
3. `provider::build_providers()` 注册一行。
4. 如需新窗口类型，扩展 `WindowKind` 与 `Snapshot` 字段（带 `#[serde(default)]`）。
5. 缓存走 `<platform>` 独立文件，不触碰其他平台数据。

不引入：插件动态加载、脚本化 Provider、配置文件声明式解析。

## 11. 历史风险与待确认决策（P1/P3）

| # | 事项 | 影响 | 建议 |
|---|---|---|---|
| 1 | OpenCode `/zen/go/v1/usage` 响应结构与官方文档一致但未实测（`待验证`） | P3 解析代码可能需调整 | P3 开始前用用户自己的 key 实测一次；解析层与抽象层解耦，调整不影响 P2 |
| 2 | HTTPS 客户端选 WinHTTP 还是 ureq | 决定新增依赖与体积 | 推荐 WinHTTP；需用户确认 |
| 3 | 凭据来源：环境变量 vs DPAPI 输入框 | 决定 P3 交互 | 推荐环境变量起步 |
| 4 | 双平台时是否需要第二个托盘图标 | 影响 UI 复杂度 | 默认单图标 + 可配置主来源，双图标留 P4 |
| 5 | WinHTTP 代理来源与现有 env 代理口径是否统一 | 影响网络行为一致性 | 显式支持两种来源，日志标明来源 |
| 6 | Tooltip 双平台内容取舍 | 127 UTF-16 上限 | 主平台不截断，次要平台截断 |

## 12. OpenCode Go 历史调研摘要（当前端点见第 8 节）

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

## 13. P2 实现记录（2026-11-27）

本轮完成 Provider 抽象与 Codex 迁移，改动 5 个文件、新增 1 个文件，Codex 行为逐项等价。

| 事项 | 落地结果 |
|---|---|
| 内存模型 | `QuotaSnapshot{windows:Vec<QuotaWindow>}`，新增平台只需新增 `window_kind` 常量，不再新增固定字段 |
| 磁盘与 `--probe` | 仍用 `usage::Snapshot` 旧结构，靠双向 `From` 转换；`cache.json` 未迁移，旧文件可直接读入，未知 kind 不落盘 |
| 结构化错误 | `ErrorKind` 八值（Auth、Denied、Network、Timeout、RateLimited、Parse、Internal、Unknown），覆盖用户要求的六类并额外区分 403 与未分类；`diagnostics::classify_kind` 为唯一分类点，`retry()` 只吃 `ErrorKind`，认证与 403 仍 ≥300 秒（与基线 `error.contains("HTTP 403")` 等价） |
| 调度 | 保留单 worker；`Vec<Slot>` 每平台独立 `deadline/failures`，`next_deadline` 取最小值；`schedule_success`/`schedule_failure` 为纯函数并单测 |
| 退出 | `Worker::Drop` → stop → SetEvent → join → 各 Provider drop（`CodexProvider::on_failure` 置 `Server=None`，由 `Server::Drop` 关 Job 杀进程树）；实测查询中退出 7 ms，与改造前一致 |
| 测试 | 26 项（原 17 + 新增 9）：窗口集合双向转换、缺失≠0%、未知 kind 不落盘、旧缓存读入、错误分类全覆盖、退避表、按平台隔离、最小 deadline、成功清零 |

后续决策点：

- `Cache::valid()` 仍要求 16 位十六进制 `account_key`，因此 `cache-opencode.json` 的校验差异（`Cache::valid_for(platform)`）仍是 P3 待办，见第 4 节。
- `codex::now()` 被 `worker`/`tray` 复用，属位置耦合；P3 前可移至公共模块（无行为影响）。
- 多平台端到端故障隔离只能由 P3 的真实双平台运行或扩展脚本实证，当前由接口契约 + 单测 + 单平台真机脚本保证。

## 14. P3 实现记录（2026-11-27）

本轮接入 OpenCode Go 与双平台状态栏。改 6 个文件、新增 2 个文件；`dist\` 未替换。

| 事项 | 落地结果 |
|---|---|
| HTTP 客户端 | 新增 `src/http.rs`：WinHTTP + 静态 CRT，无新 crate；主机白名单 `opencode.ai`，响应上限 64 KiB，超时 5/10/15/20 秒，`Handle` RAII 关闭句柄；证书校验保持 WinHTTP 默认（未关闭）；禁用自动重定向（`WINHTTP_OPTION_REDIRECT_POLICY_NEVER`），避免认证头被跳转到非预期域名 |
| 代理 | 优先级 `HTTPS_PROXY`→`https_proxy`→`ALL_PROXY`→`all_proxy`→IE 系统代理→直连；直连时显式用 `WINHTTP_ACCESS_TYPE_NO_PROXY`，不隐式走机器级 WinHTTP 代理；不用 `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`（WPAD 可能阻塞）；日志只记 `proxy_source=env\|system\|direct`，不记地址；未实现 `NO_PROXY` |
| 状态码映射 | 401→Auth、403→Denied、429→RateLimited、5xx→Internal、其余→Unknown；`Retry-After` 仅在纯数字且小于上限时采用 |
| OpenCode Provider | 新增 `src/opencode.rs`：官方端点 `GET https://opencode.ai/inference/go/v1/usage` + `Authorization: Bearer`（2026-11-27 依官方文档核对，此前第三方资料的 `/zen/go/v1/usage` 不正确）；响应 `usage.{rolling,weekly,monthly}` 各含 `status`/`percent`/`resetsAt`，`percent` 为已用百分比、`resetsAt` 为 ISO 8601；另兼容早期扁平 `rollingUsage` 形状；字段缺失即未知、不填 0；`status=rate-limited` 且无 `percent` 视为该周期耗尽 |
| 账户指纹 | API key 的 FNV-1a 64 位（16 hex），不落盘密钥；指纹不符即丢弃旧缓存 |
| 缓存隔离 | Codex 继续用 `cache.json`（旧结构不变）；OpenCode 用 `cache-opencode.json`（`QuotaSnapshot` 原生结构，含 monthly）；两文件互不覆盖 |
| 调度 | 仍为单 worker；`Slot` 加 `activation: Activation{Always, Setting(fn(&Settings)->bool)}`，启用判定由注入的函数决定，`worker` 内无平台分支；启用瞬间 `deadline=now` 立即查询并清零失败；禁用平台不进入 `views`，也不被调度 |
| 界面 | `tray` 用 `Views{platforms:[PlatformView{id,view}]}`；主图标取 `main_platform` 对应平台，缺失时回退第一个；单平台 Tooltip 与 P2 逐字一致（首行 `Codex Usage`），多平台先输出每平台一行摘要、再展开主平台明细；`fit()` 按 UTF-16 码元整行取舍，上限 127 |
| 菜单 | 新增「启用 OpenCode Go」（勾选态；无 `OPENCODE_API_KEY` 时拒绝启用并提示）与「主图标平台」子菜单；仅 Codex 启用时菜单结构保持 P2 顺序；重置机会条目只对支持该概念的平台显示 |
| 通知 | 跟随主平台；切换平台或增删平台时清空 `notice_mask`，避免误报额度恢复 |
| 未配置凭据 | 返回 `ErrorKind::Auth`（300 秒退避），不发起任何网络请求 |

已知限制：`NO_PROXY` 未实现；月度窗口与百分比方向仍是待实测假设；真实账户验收未完成。

## 15. P3-V 验收记录（2026-11-27）

真实账户验收因缺少 `OPENCODE_API_KEY` 受阻（细节见 `VALIDATION.md` 顶部）。本轮补充了不依赖真实凭据的隔离验证，并修复实测暴露的退出阻塞缺陷。

| 事项 | 结果 |
|---|---|
| 退出机制 | `Worker::Drop` 原为无条件 `join`；HTTPS 请求进行中（实测阻塞 24 秒）会让退出被拖到网络超时。改为「置 stop + SetEvent + 最多等 200 ms」，超时 detach 线程；事件句柄改由 `Drop for Control` 关闭（绑定最后一个 `Arc`），detach 路径不泄漏句柄也不会出现线程使用已关闭句柄。实测正常退出 6–9 ms，阻塞中退出 206–225 ms |
| 单 worker 串行影响 | OpenCode 阻塞 24 秒期间 Codex 不刷新；阻塞结束后下一轮仍按原 60 秒锚点执行（实测第 60 秒整完成采样），不累积漂移。未重构线程模型 |
| 新增脚本 | `tools\test-opencode.ps1`：本地黑洞代理（只 accept 不响应）+ 自造无效 key，验证「仅 Codex 时无 OpenCode 请求」「双平台阻塞与独立退避」「阻塞中退出」；不产生外部认证流量 |
| 安全核查 | FNV-1a 仅作本机缓存归属判定，不参与认证；证书校验保持默认；重定向已禁用；日志只记 `proxy_source`；`NO_PROXY` 仍未实现 |

## 16. P5 任务栏额度浮层（2026-11-27 实现）

### 16.1 方案选型

| 方案 | 结论 | 理由 |
|---|---|---|
| `SetParent` 嵌入 `Shell_TrayWnd` | 否决 | 需依赖 Explorer 内部窗口层级；Win11 XAML 任务栏下渲染层级与输入路由不可控，Explorer 重启后子窗口被连带销毁 |
| DeskBand / AppBar | 否决 | DeskBand 在 Win11 被移除；AppBar 会挤压任务栏布局，与「不遮挡其他元素」目标冲突 |
| 独立置顶 layered 窗口（owner = `Shell_TrayWnd`） | **采用** | 不注入、不 Hook、不改系统文件；owner 用任务栏本身可让 owned window 始终压在 owner 之上，点击任务栏时不会被挤到下面 |

### 16.2 模块与数据流

```
worker ──PostMessage(UPDATE)──▶ tray::procedure
                                   ├─ update()            托盘图标（既有路径）
                                   └─ taskbar_sync()
                                        ├─ taskbar_data()   Views + Settings → Vec<PlatformData>
                                        └─ Taskbar::sync()  布局 → 绘制 → SetWindowPos/ShowWindow
```

`src/taskbar.rs` 分四层，自下而上：

1. **数据接入**：`PlatformData { short, name, windows[{label, remaining, resets_at}], updated_at, stale }`。模块内没有任何平台专属判断；平台名、窗口集合、顺序、隐藏全部由 `tray` 提供。
2. **布局（纯函数，可单测）**：`cells()` 组装文本单元与额度分级，`place()` 在任务栏空白带内按锚点与偏移定位并夹取边界。
3. **绘制**：`paint()` 用 GDI 在 32 位 DIB 上绘制文本得到覆盖率，再按 `premultiply/blend` 合成半透明背景与彩色文字，最后 `UpdateLayeredWindow` 整帧提交。
4. **Win32 窗口**：`Taskbar::attach/sync/layout_hidden/suppress/hover_tick/hide/destroy` 持有浮层与悬停提示窗口，窗口过程把左键/右键动作 `PostMessage(ACTION)`、悬停事件 `PostMessage(HOVER)` 回宿主；抑制期间由宿主 100ms 看门狗调用 `hover_tick()` 检测隐藏浮层区域的悬停。

### 16.3 任务栏定位

1. `FindWindowW("Shell_TrayWnd")` 取主任务栏；竖排（宽 ≤ 高）直接回退。
2. 遍历直接子窗口与一层嵌套：`ReBarWindow32`/`Start`/`TrayDummySearchControl` 的右缘作为左禁区，`TrayNotifyWnd` 的左缘作为右禁区，两者之间即空白带。
3. DPI 用 `GetDpiForMonitor(MDT_EFFECTIVE_DPI)`；进程为 Per-Monitor V2，坐标全部为物理像素，只有「设置值 → 物理值」走 `scale()`。
4. 实测（Win11 26200，1920×1080，96 DPI）：`ReBarWindow32` 40–348、`TrayNotifyWnd` 1721–1920 → 空白带 348–1721（1373 px）。
5. 锚点 `left`/`center`/`right` + `offset_px` 只决定**首次**定位：算出基准 `x` 存入 `State.taskbar_x`，之后每轮仅把它 `clamp` 到当前空白带，不再重新居中；被任务按钮挤压时临时让位，空白带恢复后回到基准。用户改「显示位置」时清空基准重算。实测打开计算器后空白带左界 348→378，浮层左边缘保持 903 不变。
6. 浮层 `CreateWindowExW` 的 owner 传 `FindWindowW("Shell_TrayWnd")`（找不到才传空）：owned window 永远在 owner 之上，实测点击任务栏后不再被 `Shell_TrayWnd` 压到下层（此前 `GW_HWNDPREV` 会变成 `Shell_TrayWnd`，屏幕上只剩任务栏背景）。代价是 Explorer 重启会连带销毁 owned window，因此 `taskbar_sync()` 每轮用 `Taskbar::alive()` 检查并重建。

### 16.4 绘制与 alpha

- `UpdateLayeredWindow(ULW_ALPHA)` 一次性更新位置、尺寸与像素，避免 WM_PAINT 闪烁。
- GDI `DrawTextW`/`TextOutW` **只写 RGB 并清零 alpha 通道**，因此先测每段宽度并把文字画到 DIB 上得到覆盖率，再按 `blend()` 与预乘背景合成；实测若跳过这一步，DWM 把像素当作「alpha=0 但 RGB 非零」处理，出现异色与命中测试穿透。
- DIB 与字体必须在 `UpdateLayeredWindow` **之后**释放：提前解选会让提交读到空位图，`GetLastError()` 返回 31。
- `ANTIALIASED_QUALITY` 保证灰度抗锯齿（ClearType 会写入亚像素分量，破坏单通道覆盖率）。
- 变更签名（文本 + 矩形 + alpha + 调色板哈希）相同且已可见时跳过重绘，但**最多跳过 `REPAINT_AFTER`（5 秒）**：超时后强制重绘并重新 `SetWindowPos(HWND_TOPMOST)`，用于从 DWM 丢弃表面或 Z 序被动变化中恢复。
- 宽度测量用 `GetTextExtentPoint32W`（与 `TextOutW` 同一 advance），`DrawTextW(DT_CALCRECT)` 偏小会导致裁字。`sync()` 用 `content + 2×PAD_X` 与 `line + 2×PAD_Y` 收敛：`Taskbar.measured` 记住上一帧实测宽度，下一轮直接从足够宽起步，避免先缩后扩闪一帧裁切；每轮循环最多 3 次，直到目标宽度/高度与实际窗口一致。

### 16.5 事件与兜底

| 触发 | 处理 |
|---|---|
| worker 发布 `UPDATE` | `taskbar_sync()` |
| `TaskbarCreated`（Explorer 重启） | `taskbar_sync()`；owned window 会随 owner 销毁，由 `Taskbar::alive()` 检出并重建 |
| `WM_SETTINGCHANGE` / `WM_DISPLAYCHANGE` / `WM_DPICHANGED` | 重算几何、主题与字号 |
| 定时器 5（5000 ms） | 兜底校验几何、自动隐藏与全屏状态；签名不变且距上次重绘不足 5 秒才跳过 |
| 左键 / 右键浮层 | `PostMessage(ACTION)`：左键 `refresh_now(source=taskbar)` 立即刷新，右键打开设置菜单 |
| 悬停浮层 | 普通态：`WM_MOUSEMOVE` 起 600 ms 定时器 → `PostMessage(HOVER, 1)`；`WM_MOUSELEAVE` → `PostMessage(HOVER, 0)`。抑制隐藏态：100ms 看门狗调用 `Taskbar::hover_tick()` 检测指针是否在原锚点内（不要求 `WindowFromPoint` 命中任务栏，全屏应用常覆盖任务栏）→ 停留 600 ms 后同样 `PostMessage(HOVER, 1)`；移出锚点或退出抑制时隐藏提示 |
| 隐藏与抑制 | `SHAppBarMessage(ABM_GETSTATE)` 报告自动隐藏且 `Shell_TrayWnd` 不可见；`SHQueryUserNotificationState` 为 `QUNS_RUNNING_D3D_FULL_SCREEN` 或 `QUNS_PRESENTATION_MODE`（不含 `QUNS_BUSY`，该值覆盖开始菜单、任务视图等普通交互）；前台窗口矩形完全覆盖其所在显示器（`covers()`，排除桌面与任务栏；最大化窗口只覆盖工作区，因此不触发），覆盖无边框全屏游戏、浏览器 F11 全屏与全屏视频。抑制生效时不再销毁 `Taskbar`：`suppress()` 隐藏浮层并保留窗口与提示路径，`layout_hidden()` 计算命中锚点但不绘制，退出抑制后 `sync()` 重新显示并清理抑制态。几何识别失败连续两轮（约 10 秒）才隐藏，避免布局抖动闪烁。首次抑制写 `taskbar_hidden reason=suppressed`，其它隐藏写 `taskbar_hidden reason=geometry|nodata|place|paint:<分类>`。手动刷新（浮层左键或菜单「立即刷新」）写 `refresh_requested source=taskbar|menu`。 |

`suppress()` 保留隐藏窗口会占用少量窗口资源，不再释放分层位图/字体/显存；用户请求全屏时仍可悬停查看详情，需以此换取该能力。

### 16.6 回退与安全

- 浮层创建失败：日志 `taskbar_attach_failed fallback=tray`，注册托盘图标兜底并保持重试；浮层恢复后自动移除兜底图标。
- 托盘图标默认不注册：`update()` 只在 `state.tray_fallback` 为真（`Taskbar::attach` 失败）时才 `Shell_NotifyIconW(NIM_ADD)`，浮层恢复后立即 `NIM_DELETE`。`mode` 字段仅为兼容旧配置保留，不再影响行为。
- 抑制期间保留隐藏窗口：`taskbar_sync()` 先查 `taskbar::suppressed()`，命中后调用 `Taskbar::suppress()` 隐藏浮层但保留窗口、提示窗口与布局锚点，以支持全屏期间鼠标停在原额度区域仍可查看详情（即使任务栏被全屏应用盖住）；不再释放分层位图/字体/显存，资源开销高于旧的销毁策略（旧的 14.80/14.83 MiB 工作集对比已不适用）。
- 不新增网络请求：`taskbar_data` 只读 `Views`，与托盘共用同一份快照与缓存。
- 主题：`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\SystemUsesLightTheme`；读取失败按深色处理。
- 悬停提示：使用自绘分层窗口 `CodexTaskbar.QuotaTip`（`WS_EX_TRANSPARENT`，不拦截输入）。普通态由浮层 `WM_MOUSEMOVE` 起 600 ms 延时、`WM_MOUSELEAVE` 收起；抑制隐藏态由宿主 100ms 看门狗调用 `hover_tick()`，指针位于原锚点即计时，停留 600 ms 后触发，移出/退出抑制时收起；不要求任务栏此时可命中。两者都通过 `taskbar::HOVER`（`WM_APP+4`）请宿主渲染 `details()` 文本。系统 tooltip 路径已移除：本机 comctl32 v5.82 上 `TTM_ADDTOOLW` 恒失败，保留窗口会在鼠标消息下崩在 comctl32（`0xc0000005`）。

### 16.7 设置模型（`storage::TaskbarSettings`）

| 字段 | 默认 | 取值与合法化 |
|---|---|---|
| `mode` | `tray` | 仅保留字段兼容，不再参与行为判断 |
| `anchor` | `center` | `left`/`center`/`right`，其余回退 `center` |
| `offset_px` | `0` | 逻辑像素，可为负，最终夹取到空白带 |
| `font_size` | `12` | 档位 10/12/14/16，其余回退 12 |
| `colors` | `true` | 关闭后所有数值使用统一前景色 |
| `text_color` | `auto` | `auto` 或 `#RRGGBB`（非法值按 auto） |
| `background_alpha` | `96` | 0–200，上限 200 避免完全遮住任务栏 |
| `gap_px` | `12` | 平台间距（逻辑像素） |
| `compact` | `false` | 只显示数值 |
| `countdown` | `false` | 已移除：字段仅保留以读取旧配置，始终按具体时刻显示 |
| `order` | 空 | 平台顺序；空表示按启用顺序 |
| `hidden` | 空 | 不在浮层显示的平台 |

整段 `#[serde(default)]`，旧 `settings.json` 缺 `taskbar` 键时保持托盘行为（有单测覆盖）。

### 16.8 已知限制

- 仅绑定主显示器任务栏（`Shell_TrayWnd`）；副屏 `Shell_SecondaryTrayWnd` 未适配。
- Win10 未实测：定位依赖 `ReBarWindow32`/`TrayNotifyWnd`，Win10 布局与 Win11 不同，当前代码按结构探测而非版本判断，回落托盘。
- 任务栏自动隐藏动画、全屏应用、睡眠唤醒、五档 DPI 仅实现检测逻辑，未逐一实机验证。
- 置顶层级依赖 DWM 合成顺序（本机实测浮层稳定位于任务栏之上 30/30 采样）。

## 17. 多账户批次 B：账户数据与迁移

`src/accounts.rs` 提供 `AccountBook`、`AccountStore`、`AccountRuntime` 和 `AccountCache`。`AccountId` 是由 Windows CSPRNG 生成的 128 位**本地**标识，不是供应商账户 ID。`AccountConfig` 分开保存平台、认证引用和代次、监控状态及显示属性；顺序由数组位置确定。显示属性不参与身份或缓存匹配。凭据引用为类型化标记，实际凭据不归此模块管理。

- 首次普通启动在应用数据目录初始化 `accounts.json` v1。旧 Codex 映射为默认本机登录，已启用的旧 OpenCode 映射为既有环境来源；继承平台顺序、隐藏和窗口偏好。不改写旧设置文件，也不搬运 `cache.json` / `cache-opencode.json`。迁移后正常复用已持久化 ID；同版本额外字段往返保留。文件损坏、超限或版本未知时拒绝覆盖，原单账户路径继续工作。
- 账户配置和缓存写入共用排他锁，在目标同目录创建固定保留名的暂存文件、同步并原子替换；写入时可回收中断留下的暂存文件。应用正常启动只初始化新存储；批次 B 的 `worker` 和 `tray` 不消费新账户列表，旧菜单和采集仍按旧配置运行。后续切换前须处理批次 B 期间的旧菜单设置变化。
- `AccountRuntime` 只接受当前账户、认证代次和请求标识均匹配的结果。`account-cache/` 每个本地 ID 只保存一份快照，读写前校验已落盘的当前配置；读入还要求文件内账户、平台、引用类型、代次、已核验本地归属标记及 30 分钟 TTL 全部匹配。坏缓存相当于未命中；若换绑或删除后的文件清理失败，旧文件仍不能通过校验。本地标记不能代替服务端证据，也不应使用原始账号、邮箱或密钥。
- 批次 B 不提供多账户连接、登录或调度；C 的接线见下一节，逐账户任务栏布局与个性化显示留给 D。

## 18. 多账户批次 C：Codex 连接与串行采集

- 「连接账户 → Codex（浏览器登录）」通过 App Server 发起官方 OAuth，仅将经过准入检查的官方 HTTPS 授权地址交给系统默认浏览器。单个在途尝试使用独立随机路径；只有匹配且非空的 `loginId` 成功通知才能进入验证。同一目录在登录进程退出后由新进程恢复认证，读取额度成功后才原子提交。取消、超时、错配通知、异常退出、验证或保存失败不会换绑，重新认证成功才替换引用并增加代次。
- `accounts.json` v1 为托管 Codex 增加可选的本地 `managed_home` 引用，路径为应用数据目录下 `codex-accounts/<随机标识>`；不同绑定不能共享引用。子进程显式使用 `cli_auth_credentials_store="keyring"`，禁用 daemon 自动启动，清空继承环境后只传必要的系统与网络变量。对 `auth.json` 仅检查是否存在，发现即拒绝；应用不读取凭据文件，不调用注销，也不查询、删除 Windows Keyring 条目。断开仅移除应用绑定与缓存；旧目录保留且不复用。
- 默认 Codex 与旧 OpenCode Go 沿用原设置、缓存、图标及浮层；新接入不开放 OpenCode Go。现有 Worker 在旧平台槽之外，每轮最多处理一个托管验证或采集任务；正常查询按账户轮转、独立 60 秒周期及退避，认证失效账户停止采集并提示重连。CLI 冷启动的握手段互斥，浏览器等待不占采集线程。额度进程按需启动并由 Job Object 回收。
- `AccountRuntime` 以本地绑定引用、认证代次和一次性票据隔离快照及写入。暂停、换绑、断开及认证失效后不显示旧快照；重启后必须重新读取额度，不恢复未经证实的磁盘值。`OwnerProof` 仅用于标记本地绑定；会话内比较只读 RPC 归属信号，但不保存平台标识，不能证明服务端账户或额度池彼此独立。
- C 仅在原生菜单提供账户动作和各自的 5h / Weekly 读数、重置时刻。真实 OAuth、正式产品 Keyring 恢复与两个账户的额度对照需单独授权；D 的个性化管理和逐账户浮层未开始。

## 19. 多账户批次 D：管理界面与逐账户任务栏展示

- 账户数据契约不变：`Presentation`（名称、图标、颜色、显隐、窗口集合）与数组顺序继续由 `accounts.rs` 维护；批次 D 只在 `managed.rs` 增加运行态编辑接口（`accounts`、`rename`、`set_icon`、`set_color`、`set_visible`、`move_account`），显示属性编辑不改变认证绑定、代次与已核验快照。
- `src/account_ui.rs` 是原生 Win32 管理窗口，只调用 `Monitor` 已有接口：列表、名称、图标、颜色、任务栏显隐、排序、暂停/恢复、重新认证、添加与移除；默认登录账户只读；移除只解除应用绑定。窗口只存在一个实例，状态存放在 `GWLP_USERDATA`，在 `WM_NCDESTROY` 释放；列表按内容签名重建，避免定时刷新打断鼠标操作。
- 任务栏账户块由 `src/taskbar.rs` 绘制：宿主提供 `AccountData`（名称、字形、颜色、5h、Weekly、重置时刻、更新时间、状态），模块内不做平台判断。排布顺序是先统一缩短名称，仍放不下再从尾部把完整账户块折叠为 `+N`；连一个账户块都放不下时只保留原有平台块。账户颜色只作用于图标与名称，数值仍按额度分级着色；未知额度一律显示 `--`。
- 空白带在按窗口类判断之后增加一次像素级细化（`free_columns` / `refined_band`）：Windows 11 的任务栏按钮由 XAML 绘制，不落在任何子窗口矩形内，只按窗口类会漏掉它们。细化用 `PrintWindow` 渲染任务栏本身（不含浮层），取中段行、出现最多的颜色作背景，按列判断色差，找出最长连续空白列；背景不占多数、识别失败或空白段过窄时回退到原有空白带，结果按 1 秒节流缓存。
- 分层窗口像素按 `0xAARRGGBB` 存放，`COLORREF`（`0x00BBGGRR`）的红蓝通道在 `premultiply` 中对调；这是绘制路径的既有约定，账户颜色、调色板颜色与自定义文字颜色共用同一实现。
- 隔离测试用的三个 opt-in 环境变量默认不生效：`CODEX_TASKBAR_SKIP_STARTUP_REPAIR` 跳过启动项修复，`CODEX_TASKBAR_SKIP_BROWSER` 跳过打开浏览器，`CODEX_TASKBAR_FORCE_OVERLAY_FAILURE` 仅在 `Taskbar::attach` 中模拟浮层创建失败以验证真实托盘兜底路径。

## 20. 当前实现：托管账户与任务栏显示

- 默认额度来源是 Codex 托管账户。`worker` 不再创建旧 Codex 平台槽；`Views.platforms` 用于可选 Provider 槽，当前 OpenCode Go 默认关闭，真实额度仍未验收。
- `managed::Monitor` 逐账户处理托管验证与采集；每轮最多处理一个账户任务，账户缓存独立并要求当前进程重新核验后才展示。
- `Presentation.windows` 控制账户显示的 5h/Weekly 窗口。零选择时浮层只显示图标与名称；兜底托盘图标、Tooltip 与低额度提醒固定跟随首个可见托管账户的 5h。
- 托盘图标仅在浮层创建失败、无可显示内容或发送低额度通知时注册。通知图标使用 30 秒 Win32 定时器撤销；`SetTimer` 失败时立即清除临时图标。通知发送成功仍记入账户去重状态。
- WinHTTP 响应体上限为 64 KiB；检查本次可读字节是否超过剩余预算后才分配/读取，超限返回格式错误。
- 旧 `cache.json` 不再读写也不自动删除；托管账户缓存与可选 OpenCode 缓存使用各自路径。

## 21. Phase 2：Codex 单账户暖会话（默认关闭）

- **所有权与范围**：`WarmSlot` 仅由 `worker` 线程独占持有；同一时刻最多 1 个已初始化暖 CLI 会话，仅绑定一个指定托管账户（account + managed_home + Stamp + auth_epoch）；禁止跨账户复用。默认关闭，未启用或未指定账户时保持冷启动 60 秒路径。
- **调度**：`WarmTarget` 绑定账户、隔离 home、配置 Stamp 与认证 epoch；`PERIOD=60s`、`PERIOD_ACTIVE=30s`、`ACTIVITY_WINDOW=60s`、`WARM_IDLE=120s`、`WARM_MAX_AGE=1800s`。仅健康且 60 秒活动窗口内的指定账户使用 30 秒周期；失败退避、`auth_lost`、暂停/非指定账户/关闭开关保持 60 秒或原退避。查询完成时按 `State::is_active(Instant::now())` 计算周期。
- **失效**：关闭、stamp 变化、暂停/断开、恢复中断、登录/重新授权开始、空闲 120 秒、最大寿命 30 分钟、取消/错误、认证失效均销毁暖会话；登录尝试期间禁止重开旧暖会话；`auth_lost` 时 `warm_target` 为空。
- **认证安全**：`codex_managed::WarmSession` 每次查询前/后核验 `verify_home`、`account/read` owner 一致，并比对 `CODEX_HOME\secrets\codex_auth.age` 的长度与修改时间（父目录/文件须为物理非重解析路径，不读取内容）；标记变化返回 Auth 错误，暖查询由 `Monitor` 销毁后冷重试一次；冷重试 owner 变化清空缓存并标记 `auth_lost`。标记不可观测时 `warm_query` 在打开暖会话前直接回退冷查询。
- **资源代价**：复用 CLI 降低 spawn/CPU/延迟，但常驻 CLI 提高平均总 Working Set（约 +41.9 MiB）；交互窗口内 30 秒周期使额度 RPC 约翻倍；实测见 `PERFORMANCE.md`。
- **已验证边界**：同账户真实重登验证 RPC 401 → `auth_retry` → 冷重试恢复；标记变化/缺失由离线集成测试与合成 GUI 验证，真实正常查询不改变标记。不同账户真实换绑、最终二进制真实重登标记路径、真实登出未验证；CLI 升级后需复核认证缓存文件行为。部署状态：正式源码已合并，候选 `target\phase2-release\release\codex-taskbar.exe` 已构建，运行 EXE/`dist` 未替换。
