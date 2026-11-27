# PRD：多平台 AI Agent 额度托盘

状态：P1 设计稿（本轮新增，待用户批准 P2 开工）
上游文档：`AGENTS.md`（工程约束）、`ARCHITECTURE.md`（技术方案）、`PROGRESS.md`（阶段状态）

## 1. 项目目标

把现有 Windows 原生托盘工具从「单一 Codex 额度显示」升级为「轻量、稳定、可扩展的多平台 AI Agent 订阅额度监控」，在保持现有 Codex 功能行为等价的前提下新增 OpenCode Go。

- 形态不变：便携单 EXE、Win32 原生托盘、无窗口主体、无本地服务。
- 交互不变：左键刷新、Hover 查看详情、右键原生菜单、开机启动可选、低额度提醒可选。
- 成本不变：主程序 Working Set 目标 ≤ 12 MiB，全链路 ≤ 90 MiB，无常驻动画与秒级轮询。
- 新增能力：同时监控 Codex 与 OpenCode Go，各平台独立刷新、独立退避、独立失败提示。

## 2. 版本范围

| 版本 | 平台 | 状态 |
|---|---|---|
| V1（当前） | Codex（5h + Weekly） | 已实现，已交付 `dist\codex-taskbar.exe` |
| V1.1（P2 后） | Codex（行为等价重构） | 计划 |
| V1.2（P3 后） | Codex + OpenCode Go（5h + Weekly + Monthly） | 计划 |

第一版多平台仅支持 **GPT/Codex** 与 **OpenCode Go**。

## 3. 明确不开发的功能

- Claude Code、Cursor、GitHub Copilot 等平台的接入代码（只保留文档化扩展点）。
- 任何 WebView / Electron / Tauri / 本地 HTTP 服务 / 插件运行时 / 动态加载框架。
- 账号管理、多账号切换 UI、团队/组织计费面板、成本报表。
- 云同步、遥测上报、自动更新、安装器。
- 代用户登录、代刷新凭据、兑换额度重置机会、发送模型推理请求。

## 4. 功能需求

### FR-1 平台额度读取

- FR-1.1 Codex：通过本机已登录的 Codex CLI（`codex app-server --stdio`）只读查询，保持现有实现。
- FR-1.2 OpenCode Go：通过 HTTPS + API key 只读查询额度接口，不读取 OpenCode 的 SQLite 凭据库。
- FR-1.3 单平台失败不影响其他平台展示；失败平台显示上次有效值与过期标记。
- FR-1.4 额度缺失、字段不支持、平台未提供窗口时一律显示「未知」，不得显示 0% 或 100%。

### FR-2 显示

- FR-2.1 主图标默认显示 Codex 5h 剩余百分比，可在设置中切换为主图标来源平台（默认值保证现有行为不变）。
- FR-2.2 Tooltip 显示各平台各窗口剩余百分比与恢复时间；超出 Windows 127 UTF-16 限制时优先截断次要平台内容，主图标平台内容不截断。
- FR-2.3 右键菜单按平台分组列出额度、重置机会（仅支持的平台）、立即刷新、开机启动、通知、关于、退出。

### FR-3 刷新与恢复

- FR-3.1 成功查询后 60 秒再查；平台收到额度更新通知时可提前刷新，最短间隔 15 秒。
- FR-3.2 失败退避 60/120/300 秒；认证失效与 HTTP 403 至少 300 秒；服务端提供 `Retry-After` 时不短于该值。
- FR-3.3 缓存有效期 30 分钟，过期后主图标显示 `--`，Tooltip 说明为历史值。
- FR-3.4 睡眠/唤醒、Explorer 重启后自动恢复图标与刷新。

### FR-4 设置与凭据

- FR-4.1 通知开关、主图标来源、平台顺序存入 `%LOCALAPPDATA%\CodexTaskbar\settings.json`。
- FR-4.2 OpenCode Go 凭据优先读取环境变量 `OPENCODE_API_KEY`；不写入日志与 settings。
- FR-4.3 开机启动沿用 HKCU Run，路径变更后自行修正。

## 5. 性能与安全要求

### 性能

- 主程序 Working Set ≤ 12 MiB（当前 9.5–10.3 MiB），全链路 ≤ 90 MiB（当前约 82 MiB）。
- 无常驻动画、无秒级轮询、无窗口枚举；稳态 CPU 在系统计时分辨率内不可测。
- 新增 HTTPS 客户端不得引入重量级运行时；优先使用系统组件。

### 安全与隐私

- 不读取 `auth.json`，不读取 OpenCode 凭据库；不记录、不输出 token、API key、邮箱、账户 ID、完整 RPC 原文、完整响应体。
- 日志只记录固定分类、耗时、状态码、重试次数。
- 不修改 Codex 配置、系统代理、SakuraCat 或其他应用设置；不强制刷新登录凭据。
- 新增第三方依赖须核对许可证并更新 `THIRD_PARTY_NOTICES.md`。
- API key 在任何失败路径下都不得出现在日志、错误消息、崩溃提示中。

## 6. 验收标准

### P1（本轮）

- 产出 OpenCode Go 技术调研结论并区分「已验证 / 待验证」。
- 产出本 PRD 与 `ARCHITECTURE.md`（含目标架构、Provider 接口、数据模型、数据流、测试策略、扩展方式）。
- `PROGRESS.md` 切换为 P0–P4 阶段并记录完成情况。
- 无 `src/`、`Cargo.toml`、`Cargo.lock`、`dist\*.exe` 改动。

### P2（Codex 迁移，行为等价）

- 引入 Provider 抽象后，Codex 行为逐项等价：图标文本/颜色/尺寸、Tooltip 全文、菜单条目与勾选态、401 清缓存、退避 60/120/300、30 分钟缓存、单实例、开机启动修正、日志行格式。
- `--probe` 输出与改造前逐字段一致。
- `cargo test`、`cargo clippy -D warnings`、`cargo build --release` 通过；`tools\` 全部脚本通过。

### P3（OpenCode Go 接入）

- 无网络、无真实 key 的模拟响应可覆盖：正常、缺字段、percent 越界、`resetInSec` 缺失、401、403、429（含 `Retry-After`）、5xx、超时、格式异常。
- 真实 key 实测一次，5h/周百分比与 OpenCode 官方控制台一致。
- Codex 侧复跑 P2 清单无回归；Working Set 增幅 < 2 MiB。

### P4（收尾）

- 综合测试、`measure.ps1 -Seconds 600` 资源采样、实机验收（Win10、DPI/主题、睡眠唤醒、断网恢复、登录自启动）、打包与文档同步。

## 7. 已知限制（本轮不修）

`account/read` 间歇性超时、`PERFORMANCE.md` 数据陈旧、Win10 与 DPI/主题/睡眠/断网/长时运行未验证、旧目录归档副本、Git 身份邮箱笔误。均记入 `PROGRESS.md` 待办，不阻塞 P2。
