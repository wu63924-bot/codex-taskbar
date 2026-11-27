# V1 验证记录

## 2026-11-27 P3：OpenCode Go 接入与双平台状态栏

以下为本机实际执行结果；测试所用可执行文件为 `target\release\codex-taskbar.exe`（P3 构建，546,816 字节），`dist\codex-taskbar.exe` 未被替换。

- `cargo test` 52 项通过（P2 的 26 项一项未删、断言未放宽，新增 26 项）。
  - OpenCode 数据层 11 项：两种响应形状、三窗口、缺失字段不入集合、真实 0%、越界与非法数值、无效重置时间、非法 JSON、空负载、指纹稳定性。
  - 调度与隔离 9 项：按平台退避、认证/403 ≥300 秒、最小 deadline、禁用不调度、双平台隔离、启用跟随设置、启用瞬间立即查询、视图只含启用平台、成功清零。
  - 界面 6 项：单平台 Tooltip 与 P2 逐字一致（首行 `Codex Usage`）、多平台摘要优先、Tooltip ≤127 UTF-16、整行取舍、主平台回退、平台标签与菜单标题。
- `cargo clippy --all-targets -- -D warnings` 通过，无警告；`cargo build --release` 通过。
- `tools\test-rpc.ps1` 13/13（退出码 0），脚本断言未修改，说明 `--probe` 输出结构与 P2 一致。
- `tools\test-tray.ps1` 托盘注册与单实例 Pass（未执行 Explorer 重启项）。
- `tools\test-recovery.ps1` 首次失败不立即重试、60 秒退避后自动恢复 Pass。
- `tools\test-interaction.ps1` 原生菜单、左键刷新、60 秒自动刷新 Pass，查询中退出 7 ms。
- `--probe` 键集与 P2 基线完全一致（`five_hour/weekly/reset_count/reset_details/fetched_at`），读数 5h 98%、Weekly 78%、可用重置机会 2。
- WinHTTP 请求链实测（隔离目录，`OPENCODE_API_KEY` 设为**自造的无效值**，非真实凭据）：禁用自动重定向成功、认证头设置成功、`GET https://opencode.ai/zen/go/v1/usage` 返回 **401**，映射为「认证失效（HTTP 401），请检查 OpenCode API Key」并按认证类退避 300 秒；日志无密钥、无响应原文、无 URL。此条只证明调用链与错误映射可用，不证明额度字段结构。
- 双平台离线验证（隔离 `LOCALAPPDATA`、未配置 `OPENCODE_API_KEY`）：
  - `opencode_enabled=false`：日志只有 `monitor_started`、`proxy_variables=none`、`proxy_source=system` 与 Codex 的重试行，无任何 OpenCode 记录 → 禁用平台不发请求。
  - `opencode_enabled=true` 且主平台为 OpenCode：Codex 与 OpenCode 各自 `retry_scheduled failures=1`，OpenCode 为 300 秒、Codex 为 60 秒 → 独立失败计数与独立退避，一方失败不影响另一方。
  - 未配置凭据时不发起网络请求；日志无密钥、无响应原文、无代理地址。
- 性能短采样（25 秒，隔离目录）：Working Set 10.52 MiB、Private 1.74 MiB、5 线程、161 句柄。不是长期采样，长期数据留 P4。
- 未完成：**真实 OpenCode Go 账户验收**（本机 `OPENCODE_API_KEY` 未配置且未获授权）。接口结构、百分比方向（统一按「已用」解释）、月度窗口、真实 401/429 处理、账户切换均未与官方控制台比对，因此不得把 OpenCode Go 视为已正式支持。

## 2026-11-27 P2：Provider 架构改造与 Codex 迁移

以下为本机实际执行结果。

- `cargo test` 26 项通过（改造前 17 项，新增 9 项：窗口集合双向转换、缺失≠0%、未知 kind 不落盘、旧 `cache.json` 读入、错误分类全覆盖、退避表、按平台隔离、最小 deadline、成功清零）。
- `cargo clippy --all-targets -- -D warnings` 通过，无警告；`cargo build --release` 通过。
- `tools\test-rpc.ps1` 13/13 通过，脚本退出码 0；脚本断言未修改，说明 `--probe` 输出结构与改造前一致。
- `tools\test-tray.ps1` 托盘注册与单实例 Pass（未执行 Explorer 重启项）。
- `tools\test-recovery.ps1` 首次失败不立即重试、60 秒退避后自动恢复 Pass。
- `tools\test-interaction.ps1` 原生菜单、左键刷新、60 秒自动刷新 Pass，查询中退出 7 ms（与改造前一致；中间一次测得 118 ms，复跑回到 7 ms，判定为测量噪声）。
- `--probe` 键集与改造前完全一致：`fetched_at/five_hour/remaining/reset_count/reset_details/resets_at/weekly`，同一时刻数值一致（5h 98%、Weekly 78%、可用重置机会 2）。
- 磁盘 `cache.json` 结构未变，改造后的程序能读入改造前写入的文件。
- `dist\codex-taskbar.exe` 未被替换，SHA-256 仍为 `FF7FE0A8…FD6B`；测试期间停止过运行实例，结束后已恢复原程序运行。
- 未验证：多平台故障隔离的端到端行为（P2 仅单 Provider，隔离由接口契约与单元测试保证）；Windows 10、DPI/主题视觉、睡眠唤醒、真实断网、登录自启动、2 小时以上运行仍未验证。

## 2026-11-26 迁移后只读复核

以下为本机实际执行结果，替换此前记录作为当前状态依据。

- 迁移后交付 EXE 真实只读探针成功：7.16 秒，5h 剩余 94%、Weekly 78%、可用重置机会 2；未读取、未输出任何凭据。
- 运行实例已从旧目录切换到 `D:\Pi-agent-Projects\多agent状态栏额度\dist\codex-taskbar.exe`；单实例、托盘图标注册与 60 秒缓存刷新确认；`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 由程序 `repair()` 自动改写为新路径。
- `cargo build --release` 无需重新编译，说明 `dist` 与当前源码一致；实测 SHA-256 与 `dist\SHA256SUMS.txt` 一致；`cargo test` 17 项通过，Clippy 全目标无警告。
- `tools\test-rpc.ps1` 13 种场景通过，脚本退出码为 0（新增 `exit 0`，修正预期失败调用导致的 `$LASTEXITCODE` 外泄）。
- `tools\test-tray.ps1` 托盘注册与单实例通过（未执行 Explorer 重启项）；`tools\test-recovery.ps1` 首次失败 60 秒退避后自动恢复通过；`tools\test-interaction.ps1` 原生菜单、左键刷新、60 秒自动刷新通过，RPC 查询中退出 7 ms。
- 本次实例由无代理变量的 shell 启动，日志 `proxy_variables=none`，真实查询成功；代理变量存在时的继承行为沿用此前记录，本次未新增验证。
- 历史日志显示 `account/read` 曾连续 18 次 15 秒（CLI 侧超时）`rpc_code=-32603` 失败并退避至 300 秒后恢复；根因未定位，不视为已修复。
- 旧目录已重命名为 `C:\Users\wy\Documents\ChatGPT\codex-token状态栏-已归档-20261126`（可逆归档，未删除）。
- 未验证项（Win10、DPI/主题视觉、睡眠唤醒、真实断网、登录自启动、2 小时以上运行）不受本次复核影响，仍未通过。

## 2026-10-12 额度故障诊断修复

- 17 项 Rust 测试通过，包括 401/403/429、网络超时、代理连接失败、响应格式异常、未知错误脱敏、Retry-After、认证退避和缓存时间前置。隔离注册表测试在真实用户环境通过。
- Clippy 全目标检查和 Release 构建通过。
- 本地 RPC 模拟：正常、噪声、未登录、未知错误、401、403、429、代理/网络失败、格式异常、崩溃、30 秒超时、CLI 缺失，13 种场景通过；原始错误中的测试 Token 和邮箱未泄露。
- 隔离恢复测试通过：首次请求失败后至少等待 60 秒，重启查询服务后取得新额度，缓存更新并记录 quota_recovered；日志未出现测试敏感数据。
- 代理配置保持不变；不强制刷新认证。原始历史失败原因未能复现，分类依赖 CLI 提供的信息，没有状态码时保留未知分类。
- 旧版资源数据保留在 PERFORMANCE.md，不代表本次修复后的重新测量结果。
- 新版交付 EXE 的真实探针通过，CLI 为 `0.162.0-alpha.17.2`；启动后台后缓存更新为实际额度。真实系统断网恢复仍未测试，自动恢复证据来自隔离故障模拟。

## 已验证

- 实际 Codex CLI `0.159.0-alpha.12.1`：初始化、读取账户、5h/Weekly、重置时间及可用重置机会。
- 15 项 Rust 测试：窗口顺序/缺失/范围、多桶、字段为空、权威 reset count、RPC ID/脱敏、缓存边界、Tooltip 长度边界、通知阈值、单实例、隔离启动项写入、GDI 资源释放和图标像素状态。
- 本地模拟 app-server：正常、噪声/错误 ID、未登录、RPC 错误、进程崩溃、30 秒超时、CLI 缺失。
- 130 秒真实监控采样：多次更新、60 秒调度加 RPC 耗时、通知刷新、缓存再次写入、正常退出。
- 原生托盘注册与注销。
- 当前 Windows 11 会话中实际重启 Explorer：同一监控进程恢复图标，API 查询确认图标重新注册。
- 真实重复启动：第二进程及时退出。
- 实际 GDI 图标位图：16/20/24/28/32 像素，预览放大两倍查看。
- Clippy 全目标检查无警告。
- 静态 CRT Release：仅依赖 Windows 系统 DLL，不依赖 VCRUNTIME140/WebView2/.NET。
- 精简后台后真实额度读取成功，进程树包含工具、app-server 和 conhost，无额外 MCP/插件进程。
- 最终候选 Release 连续运行 10 分钟；主程序平均 9.68 MiB、整体平均 82.63 MiB，详细口径见性能报告。
- 隔离服务下消息触发原生菜单窗口可见；左键刷新产生实际新查询；没有通知时 60 秒自动查询通过。
- 模拟 RPC 无响应时退出约 8 ms，未等待完整 30 秒 timeout。

## 未验证或验证有限

- Windows 10 实机兼容性。
- 深浅任务栏、五档 DPI、多显示器上的最终视觉可读性；位图预览不等于托盘截图。
- 鼠标真实 Hover、左右键操作和通知气泡最终视觉；已验证对应原生实现与托盘注册。
- 真实注销/登录后的自动启动；已验证注册表读写和路径格式。
- 用户移动 EXE 后的真实登录启动；路径修正逻辑已实现。
- 真实网络断开/恢复；本地超时/崩溃/错误场景不能替代断网。
- 真实系统睡眠/唤醒；已实现恢复事件刷新。
- 实际 CLI 升级与用户换号流程；已实现重查和账户指纹失配清理内存缓存。
- 2 小时或更长的稳定运行。
- 瞬时 CPU 峰值；资源报告采用有注明窗口的采样。

完整验收尚未完成，不能将以上未验证项视为已通过。
