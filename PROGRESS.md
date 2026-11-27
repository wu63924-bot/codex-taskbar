# 进度：Codex Taskbar

更新日期：2026-11-27

## 阶段划分

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 项目审查、规范检查、基线冻结 | 已完成（2026-11-26） |
| P1 | 需求文档、技术调研、架构设计 | 已完成（2026-11-27） |
| P2 | Provider 架构改造、Codex 迁移与行为等价验证 | 已完成，待用户批准 P3（2026-11-27） |
| P3 | OpenCode Go 接入、多平台状态栏改造 | 未开始 |
| P4 | 综合测试、性能优化、实机验收及打包 | 未开始 |

## 当前阶段

P2 已完成：Provider 抽象与 Codex 迁移落地，Codex 行为逐项等价（实现记录见 `ARCHITECTURE.md` 第 13 节）；`dist\` 交付物未替换，等你批准 P3。

## 已完成并已验证

以下均为实际执行并取得结果，非计划项。

- 2026-11-26 本机复核：`cargo test` 17 项全部通过（1.51 s）
- 2026-11-26 本机复核：`cargo clippy --all-targets -- -D warnings` 通过，无警告
- 2026-11-26 本机复核：`dist\codex-taskbar.exe` 实际 SHA-256 为 `ff7fe0a8772df75ee1ca77aa2f927614395a35ad59302a4f41a0e2115c52fd6b`，与 `dist\SHA256SUMS.txt` 一致
- 2026-11-26 本机复核：交付 EXE 正在运行（单实例）
- 2026-11-26 迁移后复核：运行实例已从旧目录切换到 `D:\Pi-agent-Projects\多agent状态栏额度\dist\codex-taskbar.exe`；`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 由程序 `repair()` 自动改写为新路径
- 2026-11-26 迁移后复核：真实只读探针 7.16 秒成功，5h 剩余 94%、Weekly 78%、可用重置机会 2；托盘图标注册与 60 秒缓存刷新确认
- 2026-11-26 迁移后复核：`cargo build --release` 无需重新编译，`dist` 与当前源码一致，实测 SHA-256 与 `dist\SHA256SUMS.txt` 一致
- 2026-11-26 迁移后复核：`tools\test-rpc.ps1` 13/13、`test-tray.ps1`（未重启 Explorer）、`test-recovery.ps1`、`test-interaction.ps1` 通过；`test-rpc.ps1` 已补 `exit 0`，脚本退出码恢复为 0
- 2026-11-26 旧目录 `C:\Users\wy\Documents\ChatGPT\codex-token状态栏` 重命名为 `codex-token状态栏-已归档-20261126`（可逆归档，未删除；其 `.git` 无任何提交）
- 2026-11-27 P2 完成：新增 `src/provider.rs`（`QuotaSnapshot` 窗口集合、`ErrorKind`/`ProviderError`、`Provider` trait、双向 `From`）；`CodexProvider` 包装既有 RPC；`worker` 改为多 `Slot` 独立调度；`tray` 改用 `window(kind)` 查找；`usage.rs`/`storage.rs`/`startup.rs`/`icon.rs` 未改动
- 2026-11-27 P2 验证：`cargo test` 26 项（原 17 + 新增 9）、Clippy 无警告、Release 构建通过；`test-rpc` 13/13、`test-tray`、`test-recovery`、`test-interaction` 全通过；`--probe` 键集不变；`cache.json` 未迁移且旧文件可读
- 2026-10-12 额度故障诊断修复：401/403/429、网络超时、代理失败、格式异常、未知错误脱敏、Retry-After、认证退避、缓存时间前置，17 项测试与隔离注册表测试通过；本地 RPC 13 种场景通过
- 2026-10-12 隔离恢复测试通过：失败后至少等待 60 秒，恢复后缓存更新并记录 `quota_recovered`
- 真实 CLI `0.162.0-alpha.17.2` 探针通过，缓存更新为实际额度
- 静态 CRT Release，仅依赖 Windows 系统 DLL
- 原生托盘注册/注销、Explorer 重启后图标恢复、单实例拦截
- 五档 GDI 图标位图（16/20/24/28/32 px）已生成并检查
- 10 分钟资源采样：主程序平均 Working Set 9.68 MiB，全链路平均 82.63 MiB，最大子进程数 2

详细记录见 `VALIDATION.md`、`PERFORMANCE.md`。

## 未验证（不能视为通过）

- Windows 10 实机兼容性
- 深浅任务栏、五档 DPI、多显示器的最终视觉可读性
- 真实鼠标 Hover、左右键操作、通知气泡视觉
- 真实注销/登录后的开机自启动；以及用户移动 EXE 后的登录启动
- 真实断网/恢复
- 真实系统睡眠/唤醒
- CLI 升级与用户换号流程
- 2 小时以上稳定运行
- 瞬时 CPU 峰值
- 修复版未重新做资源采样，`PERFORMANCE.md` 中的旧哈希与数值不适用于当前交付物
- 迁移后实例由无代理变量的 shell 启动（日志 `proxy_variables=none`），真实查询仍成功；从带用户级 `HTTP_PROXY`/`HTTPS_PROXY` 的环境启动未单独验证
- 多平台故障隔离的端到端行为：P2 只有单 Provider，隔离能力由接口契约与 `worker::tests` 单测保证，未经双平台真实运行验证

## 待办

1. P3：OpenCode Go 接入（WinHTTP 客户端 + 响应解析 + 双平台状态栏 + `Cache::valid_for(platform)`）
2. P4：真机验收（Win10、DPI/主题、睡眠唤醒、断网恢复、登录自启动）、`measure.ps1` 资源采样、打包与文档同步
3. P3 开工前需用户确认：OpenCode 响应结构的实测方式（需用户自己的 key）、凭据来源、是否启用双托盘图标

## 已知问题与风险

- 项目目录名「多agent状态栏额度」与代码名 `codex-taskbar` 不一致，新会话需先读本文件确认用途
- cargo 不在系统 PATH，脱离本文档的命令示例会执行失败
- 仓库根目录残留 `rustup-init.exe`、`vs_BuildTools.exe`、`icon-preview.bmp`，均已在 `.gitignore` 或可安全保留；如不需要可手动清理
- `PERFORMANCE.md` 混有多个历史候选版本的哈希与数值，引用时须核对版本
- 日志显示 `account/read` 曾连续 18 次 15 秒（CLI 侧超时）`rpc_code=-32603` 失败并退避至 300 秒，随后 `quota_recovered`；根因未定位，分类仍依赖 CLI 文案
- `PERFORMANCE.md` 未随迁移与实例切换重新采样
- P1 待确认决策（`ARCHITECTURE.md` 第 11 节）：OpenCode 响应结构待实测、WinHTTP 与 ureq 取舍、凭据来源（环境变量/DPAPI）、单图标与双图标、WinHTTP 代理口径、双平台 Tooltip 取舍
- OpenCode Go 额度响应字段目前只有第三方实现 CodexBar 的文档，以及「端点存在（未认证返回 401）」的公开证据；官方仅文档化 CSV 用量导出，P3 开工前必须用真实 key 实测一次
- P2 reviewer 核对结论：403 退避 300 秒与基线 `error.contains("HTTP 403")` 一致；401 只清内存、不删磁盘缓存，与基线一致；退出日志行集与基线一致
- `test-interaction.ps1` 的 `PendingRpcShutdownMs` 单次出现 118 ms，随后复跑为 7 ms，判定为测量噪声；若再次复现需单独排查
- `codex::now()` 仍被 `worker`/`tray` 复用，属模块位置耦合（无行为影响），P3 前可移到公共模块

## 最近一次验证命令

```powershell
$env:PATH="C:\Users\wy\.cargo\bin;$env:PATH"
cd "D:\Pi-agent-Projects\多agent状态栏额度"
cargo test
cargo clippy --all-targets -- -D warnings
```

结果（P2，2026-11-27）：`cargo test` 26 项通过；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过；`tools\test-rpc.ps1` 13/13（退出码 0）、`test-tray.ps1`（注册与单实例，未重启 Explorer）、`test-recovery.ps1`（60 秒退避后自动恢复）、`test-interaction.ps1`（菜单、左键刷新、60 秒调度、查询中退出 7 ms）全部通过；`--probe` 输出键集与改造前一致。`dist\codex-taskbar.exe` 未被替换，哈希仍为 `FF7FE0A8…FD6B`。
