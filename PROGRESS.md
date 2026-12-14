# 进度：Codex Taskbar

更新日期：2026-12-14

## 阶段划分

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 项目审查、规范检查、基线冻结 | 已完成（2026-11-26） |
| P1 | 需求文档、技术调研、架构设计 | 已完成（2026-11-27） |
| P2 | Provider 架构改造、Codex 迁移与行为等价验证 | 已完成，待用户批准 P3（2026-11-27） |
| P3 | OpenCode Go 接入、多平台状态栏改造 | 代码完成；真实账户验收受阻（2026-11-27） |
| P4 | 综合测试、性能优化、实机验收及打包 | 未开始 |
| P5 | 任务栏额度浮层 | P5-V 实机验收完成；2 处缺陷已修，悬停提示已改为自绘（2026-11-27） |
| P6 | 多账户管理与任务栏个性化显示 | A 双账户隔离实测；B 数据层离线验证；C 连接与采集已完成离线验证与正式应用实机验收；D 已完成最终收口并冻结（2026-12-14） |

## 当前阶段
P5-V 实机验收（Git 基线 `a898388`）已验证定位、字号四档、简洁模式、彩色开关、模式切换、命中测试、左键详情、右键菜单结构、菜单选择链路、自绘悬停提示与 Explorer 重启恢复；修复 tooltip 命中区仅 1×1 与 `TTM_ADDTOOLW` 失败后崩溃两处缺陷。本机 comctl32 v5.82 下**系统 tooltip 无法注册**，悬停提示已改为自绘分层窗口并实测可用；自动隐藏、全屏、睡眠唤醒、副屏与多档 DPI 仍未验证。

P3 代码与离线验证已完成；本机 `OPENCODE_API_KEY` 请求返回 401（key 不被接受），真实额度数值与控制台比对仍未**验证**，不宣称正式支持 OpenCode Go。P4 未开始。

P6 批次 A（多账户认证隔离可行性验证，2026-12-13）已完成**离线**部分：`src/` 零改动，新增测试工具 `tools\test-multi-account-isolation.ps1`。已验证协议不支持按账户读额度（必须独立 `CODEX_HOME`）、独立 `CODEX_HOME` 隔离有效、并发双实例不串号、按需启停整轮 P50 111 ms。**未验证**：真实双账户登录与额度正确性、凭据存储写入路径（`auto` 实测会回退明文 file）、真实并发额度查询。详细记录见 `VALIDATION.md`。批次 B/C/D 需在真实隔离验证通过后进行。

批次 A 补验已用 `tools/test-account-connect-contract.ps1` 对两套本地 CLI schema 跑通统一连接契约 Mock；真实浏览器、Key 安全输入与持久化、实际额度归属均未验证。

后续实测：用户确认 Codex A/B 双窗口额度及重置时间与官方页面一致。测试绑定切换、双实例只读查询、默认监控续查、App Server 取消和错误回调均有证据；生产绑定／缓存、真实迟到授权竞态及正式应用退出仍有验证缺口。OpenCode Go 实测暂缓。详见 `VALIDATION.md`。

P6 批次 C 已完成离线验证与正式应用实机验收（2026-12-14）：账户 A 完成连接、暂停、恢复、断开、重新连接全流程，账户 B 作为隔离证据；取消与重复连接被阻止；最终退出 77 ms 且无残留进程；重启后两个账户由新进程重新核验，未直接展示磁盘旧值。默认 Codex 单账户功能不变，OpenCode Go 新连接仍灰显。实机读数尚未与官方页面对照确认；异常回调与迟到结果、2 小时以上稳定性、原生菜单目视与 Windows 10 未验证。真实数据目录因临时启动项被自动拉起而新增 `accounts.json` 与一个废弃托管目录（未删除，待用户决定）。未修改生产源码，未打包或替换 `dist/`，未开始 D。

P6 批次 D 已完成最终收口并冻结（2026-12-14）：托盘测试契约已按“浮层正常不注册常驻图标、浮层失败时托盘兜底”修正并通过；隔离实机已验证 12 账户 `+2` 折叠与恢复、简洁模式 6/12 账户布局及往返；Cargo、Clippy、Release、RPC、恢复、交互、浮层可见性、多账户隔离和连接契约均通过。候选与临时产物已删除，正式进程、启动项和浮层已恢复；未替换正式 EXE、未修改 `dist/`、未发布。

2026-12-14 托管默认显示（批次 E）：已停用旧默认 Codex 平台槽——不再构造 `CodexProvider` 槽，`codex::Server` 的 `drain_notifications`/`notified`、旧 `cache.json` 的 `storage::Cache` 格式随之成为死代码并删除；磁盘上的 `legacy_codex` 记录、默认认证与凭据目录未改动，账户管理窗口与托盘不再显示旧槽。worker 每轮先执行托管 `step()` 再进入可选平台槽（OpenCode）与事件等待，避免可选平台同步 HTTPS 把托管首查推迟；托管归属仍须本进程重新核验。`Presentation.windows` 已接入账户管理窗口（“显示 5 小时”“显示本周”两个复选框）与任务栏账户块：新托管账户默认 5h，旧空配置运行态兼容 5h，显式全不选以 `none` 标记持久化并在任务栏只显示图标与名称；托盘兜底图标、tooltip 与额度提醒改为首个托管账户的 5h。当前状态见下方验证记录：仅完成代码、Clippy、单元测试与隔离 Release 构建，**未做实机验证**，未替换正式 EXE、未修改真实账户目录、未提交。

2026-12-14 入口兜底与通知安全（批次 F）：已修复上一轮只读审查发现的缺陷，并通过离线与隔离实机验证——① 没有可显示内容时由托盘图标提供操作入口（全屏、自动隐藏等暂时性抑制不参与判断，图标不闪现）；② 通知标题按 UTF-16 容量安全截断，消除 `panic = "abort"` 下的切片越界；③ 提醒去重按账户隔离，未注册图标时不评估，且仅在 Windows 接受发送后才标记已提醒；④ `update()` 失败时回滚托盘注册状态；⑤ 账户管理界面动作错误优先于后台提示，并区分「尚未连接」与「请先选择账户」；⑥ 简洁模式零选也显示图标＋名称；⑦ 调度去掉重复启用同步、到点判断改用刷新后时钟、无查询时不重复发布；⑧ 删除 `Server::start_with_wake`。`cargo test` 121 passed / 0 failed、Clippy `-D warnings` 通过、候选 Release 765,952 字节（SHA-256 `BDF672FF…E714F90`）；`tools/test-tray.ps1` 用候选 EXE 实机通过（`NoContentTrayEntry`、`OverlayFailureTrayFallback`、`Registration`、`SingleInstance`、`ExitCleanup` 全部 Pass，未启用 `-RestartExplorer`）。**已正式部署**（经用户授权）：旧版 `5C849FFE…B53149E` 备份至 `C:\Users\wy\CodexTaskbar-Backup\20261214-202036\codex-taskbar-5C849FFE.exe`，优雅停止后用已实测候选替换 `target\release`，部署后哈希 `BDF672FF…E714F90` 与实测字节一致；新实例 PID 18932 运行中，浮层可见（137 秒时 182×22，两个托管账户已核验渲染），单实例保护有效，`accounts.json` 未被改写。真实配置 `notifications=true`，故托盘图标按新逻辑常驻以提供通知发送通道。气泡通知实机弹出、Explorer 重启恢复、真实多账户同重置时刻去重仍未验证。**第三批内存测量已完成，且未做任何性能改造**：峰值位于外部 `codex` CLI（约 519 MiB 私有内存，`conhost` 仅约 1.2 MiB），削减托盘程序自身分配无法降低；主程序私有内存 1.84–2.86 MiB、句柄 155–202、GDI 对象稳定，未见增长。看门狗读屏自检单次 6.43 ms 且几乎不随尺寸变化，但实测环境中因 `covered_above()` 遮挡判定几乎不触发（浮层 819/819 窗口可见，进程空闲 CPU 仅 0.295% 单核），故**决定不调整看门狗周期**；潜在最坏情况（浮层可见且上方无遮挡）约需单核 6.4%，已记录待观察。详见 `VALIDATION.md`。

2026-12-14 批次 F 修订（通知图标按需临时注册）：部署后真实配置 `notifications=true` 使托盘图标常驻隐藏区，用户要求隐藏区不出现图标且保留低额度提醒。已将 `tray_needed` 第三参数由 `notifications` 改为 `notice_icon`：开启提醒不再导致常驻图标；`notify()` 改为发送前临时注册，发送成功后由 `NOTICE_ICON_TIMER`（30 秒）撤销，失败立即撤销；关闭提醒时 `save_settings` 立即清除。`cargo test` 121 passed / 0 failed、Clippy 通过、候选 766,464 字节（SHA-256 `AC0C7D7E…B9EFF8D`）、`tools/test-tray.ps1` 全项 Pass。**已部署**：上一版 `BDF672FF…` 备份至 `C:\Users\wy\CodexTaskbar-Backup\20261214-203640\codex-taskbar-BDF672FF.exe`，当前正式实例 PID 13128。实机确认 `notifications=true` 且 `tray_icon_present=False`（连续 4 次复查稳定），浮层 182×22，`accounts.json` 未被改写。提醒真正触发时图标会临时出现约 30 秒——这是 Win32 气泡通知的物理前提；该路径未实机验证（当前额度约 92–94%，不会触发阈值）。验证时发现 `settings.json` 在 20:31:33 被改为 `notifications=false`，已按用户要求恢复为 `true`（仅改该字段）。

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

- 2026-11-27 P3 实现：新增 `src/http.rs`（WinHTTP、白名单、超时、代理优先级、RAII）与 `src/opencode.rs`（额度解析、指纹缓存、Provider）；`worker` 改为 `Vec<Slot>` + `Activation` 注入启用判定；`tray` 改为 `Views` 渲染、多平台 Tooltip、主图标平台切换与启用开关；`provider`/`codex`/`storage` 相应扩展
- 2026-11-27 P3 验证：`cargo test` 52 项通过、Clippy 无警告、Release 构建通过（546,816 字节）；`test-rpc` 13/13、`test-tray`、`test-recovery`、`test-interaction`（退出 7 ms）全通过；`--probe` 键集与 P2 基线一致
- 2026-11-27 P3 双平台离线验证：`opencode_enabled=false` 时日志无任何 OpenCode 记录（不发请求）；启用且无凭据时 OpenCode 独立失败并 300 秒退避，Codex 的 60 秒退避不受影响；日志新增 `proxy_source=system`，未出现密钥或响应原文
- 2026-11-27 P3 WinHTTP 调用链实测：用自造无效 key 请求 `zen/go/v1/usage` 返回 401，按认证类退避 300 秒；同时确认禁用自动重定向与认证头设置成功。仅证明调用链与错误映射，不代表额度字段结构已验证
- 2026-11-27 P3-V 故障隔离实测（新增 `tools\test-opencode.ps1`，本地黑洞代理 + 自造无效 key）：仅 Codex 时无 OpenCode 请求；双平台时 OpenCode 阻塞 24 秒后 `网络超时` 并独立退避 60 秒，Codex 仍在第 60 秒精确完成下一次采样；阻塞中关闭程序退出 220 ms
- 2026-11-27 P3-V 缺陷修复：`Worker::Drop` 原无条件 `join`，HTTPS 阻塞时退出 >5 秒（首轮脚本判失败）；改为最多等待 200 ms，超时 detach 线程并保留事件句柄。修复后 Release 555,520 字节，52 项测试、Clippy、四个脚本回归全部通过
- 2026-11-27 P3-V 第二轮：退出修复安全性核查，事件句柄改由 `Drop for Control` 关闭（绑定最后一个 `Arc`），消除 detach 路径句柄泄漏风险；`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 已设置，Codex 子进程回收不受影响。复跑 test-opencode（阻塞中退出 206 ms）与 test-interaction（7 ms）通过
- 2026-11-27 P3-V 第三轮：按官方文档修正 OpenCode 端点（`/zen/go/v1/usage` → `/inference/go/v1/usage`）、新增 ISO 8601 `resetsAt` 解析与 `rate-limited` 耗尽语义；`percent` 为「已用」的假设被官方证实。真实 key 请求返回 401（key 不被接受），真实额度数值仍未验证。55 项测试、Clippy、release 556,544 字节，五个脚本全部通过
- 2026-11-27 P3 性能短采样：25 秒隔离目录运行，Working Set 10.52 MiB、Private 1.74 MiB、5 线程、161 句柄（对比 P2 运行实例 9.67 MiB，增幅 <2 MiB 目标内）
- 2026-11-27 P5：新增 `src/taskbar.rs`（独立置顶 layered 浮层：任务栏空白带定位、预乘 alpha 合成、tooltip、左右键转发、全屏/自动隐藏/几何失败回退）与 `TaskbarSettings`（模式、锚点、偏移、字号、颜色、透明度、间距、简洁模式、倒计时、平台顺序与隐藏）；`tray` 增加「任务栏显示」菜单、5 秒兜底定时器与 `taskbar_sync`；`Cargo.toml` 仅新增 `Win32_UI_Controls` feature
- 2026-11-27 P5 实测：本机 Win11 26200 浮层稳定显示在任务栏之上（`WindowFromPoint` 30/30 命中自身）；12 号居中 312×22、16 号 388×28、10 号居左 274×19、简洁居右 212×22，坐标均在空白带内
- 2026-11-27 P5 缺陷修复（均为实测定位）：GDI 文本绘制清零 alpha 导致命中穿透与异色；`DIB` 在 `UpdateLayeredWindow` 之前释放导致提交失败（`GetLastError=31`）；高度与宽度估算不足导致整帧被丢弃
- 2026-11-27 P5 新增只读探针 `examples\taskbar-probe.rs`（任务栏结构 dump + 浮层可见性/命中验证），不进入交付物
- 2026-11-27 P5 字号快捷项：`TaskbarSettings::stepped(up)` 在 10/12/14/16 之间逐档移动并保持边界，菜单新增「增大字号」「减小字号」
- 2026-11-27 P5-V 实机验收：定位（居左 348 / 居中中心 1034 / 居右 1721）、字号 10/12/14/16（304×19 / 347×22 / 350×25 / 390×25）、简洁 235×25、彩色开关后文字色统一、模式切换、命中 30/30、左键详情对话框、右键菜单 21 项结构全部通过
- 2026-11-27 P5-V 缺陷修复：`update_tooltip` 按客户区发送 `TTM_NEWTOOLRECTW`（原命中区仅 1×1，悬停几乎不触发）；`TTM_ADDTOOLW` 返回值检查，失败记 `taskbar_tooltip_unavailable` 并销毁 tooltip（原失败后鼠标移到浮层会崩在 `comctl32.dll`）
- 2026-11-27 P5-V 悬停提示改为自绘：新增 `CodexTaskbar.QuotaTip` 分层窗口（`paint_tip`，多行同色文本，优先贴浮层上方），浮层 `WM_MOUSEMOVE` 起 600 ms 定时器、`WM_MOUSELEAVE` 收起；宿主新增 `taskbar::HOVER` 消息；系统 tooltip 路径已移除。实测 295×148、移开即隐藏
- 2026-11-27 P5-V Explorer 重启验证：`taskkill /f /im explorer` 后浮层 HWND 不变、期间记 `taskbar_hidden reason=suppressed`、恢复后按新布局重新居中
- 2026-11-27 交互调整：浮层左键改为立即刷新（`Action::Refresh` → `refresh_now(state, "taskbar")`），详情入口移到右键菜单「立即刷新」下方的新项「额度详情」（`DETAILS`=106）；新增日志分类 `refresh_requested source=taskbar|menu`
- 2026-11-27 托盘图标常驻：`update()` 删除按浮层可见性增删图标的逻辑（原 `mode=taskbar` 时图标随浮层闪动，被误认为程序退出重启）；`mode` 收敛为 `tray` / `both`，旧值 `taskbar` 归一到 `both`；菜单模式项由三项减为两项
- 2026-11-27 P5-V 新增只读探针 `examples\tip-probe.rs`（复现 `TTM_ADDTOOLW` 返回值与 `InitCommonControlsEx` 行为），不进入交付物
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
- 双平台故障隔离：隔离目录 + 黑洞代理实测「禁用不发请求」「启用后独立退避」「24 秒阻塞不推迟 Codex 的 60 秒周期」「阻塞中退出 220 ms」；真实双账户同时在线、真实网络恢复后的恢复未验证
- **OpenCode Go 真实账户验收（P3-V 阻塞项）**：`OPENCODE_API_KEY` 的 Process/User/Machine 三作用域均未配置，真实额度字段、百分比方向、恢复时间、月度窗口、官方控制台比对全部未验证
- OpenCode 账户切换：缓存按 key 指纹隔离，切换后丢弃旧缓存只有单测覆盖，未做真实换 key
- `NO_PROXY` 未实现：设置了该变量的用户仍会走代理
- 任务栏浮层：Windows 10 实机、副屏任务栏（`Shell_SecondaryTrayWnd`）、五档 DPI、深浅主题切换、任务栏自动隐藏、全屏应用、睡眠唤醒后重定位、Explorer 重启后重建均未实机验证
- 自绘悬停提示的视觉可读性与深浅主题表现：仅验证出现/隐藏与尺寸（295×148），未核对文字内容与配色
- 任务栏浮层长期运行的 GDI 对象与句柄增长仅做短时抽样

## 待办

1. P3-V 收尾：`OPENCODE_API_KEY` 已配置且当前请求成功（两平台数据齐全、日志无失败分类）；剩余官方控制台数值比对，以及「是否正式支持 OpenCode Go」的决定；P4 再评估 DPAPI 凭据界面
2. P4：真机验收（Win10、DPI/主题、睡眠唤醒、断网恢复、登录自启动）、`measure.ps1` 长期资源采样、打包与文档同步
3. P4 前需用户确认：是否把 OpenCode Go 列为正式支持平台（依赖真实账户验收结果）
4. P5 剩余实机验收（需你配合或授权）：任务栏自动隐藏、全屏应用、睡眠唤醒、副屏任务栏、五档 DPI、深浅主题切换、透明度目视确认；Explorer 重启与自绘悬停提示本轮已完成

## 已知问题与风险

- 项目目录名「多agent状态栏额度」与代码名 `codex-taskbar` 不一致，新会话需先读本文件确认用途
- cargo 不在系统 PATH，脱离本文档的命令示例会执行失败
- 仓库根目录残留 `rustup-init.exe`、`vs_BuildTools.exe`、`icon-preview.bmp`，均已在 `.gitignore` 或可安全保留；如不需要可手动清理
- `PERFORMANCE.md` 混有多个历史候选版本的哈希与数值，引用时须核对版本
- 日志显示 `account/read` 曾连续 18 次 15 秒（CLI 侧超时）`rpc_code=-32603` 失败并退避至 300 秒，随后 `quota_recovered`；根因未定位，分类仍依赖 CLI 文案
- `PERFORMANCE.md` 未随迁移与实例切换重新采样
- P1 决策已在 P3 定案：WinHTTP（无新 crate）、环境变量凭据、单图标 + 主平台切换、多平台 Tooltip「摘要优先」；OpenCode 响应结构仍待真实 key 实测
- OpenCode Go 额度响应字段目前只有第三方实现 CodexBar 的文档，以及「端点存在（未认证返回 401）」的公开证据；P3 按两种已知形状做了容错解析，未用真实 key 验证
- P2 reviewer 核对结论：403 退避 300 秒与基线 `error.contains("HTTP 403")` 一致；401 只清内存、不删磁盘缓存，与基线一致；退出日志行集与基线一致
- `test-interaction.ps1` 的 `PendingRpcShutdownMs` 单次出现 118 ms，随后复跑为 7 ms，判定为测量噪声；若再次复现需单独排查
- `codex::now()` 仍被 `worker`/`tray` 复用，属模块位置耦合（无行为影响），可在 P4 移至公共模块
- `tools\test-tray.ps1` 已与当前托盘设计对齐：浮层正常时不注册常驻图标，强制浮层失败时验证托盘兜底，并保留注册、单实例和退出清理断言；`ExplorerRestart` 仍为 opt-in，本轮未执行该脚本分支。

## 最近一次验证命令

```powershell
$env:PATH="C:\Users\wy\.cargo\bin;$env:PATH"
cd "D:\Pi-agent-Projects\多agent状态栏额度"
cargo test
cargo clippy --all-targets -- -D warnings
```

结果（P5，2026-11-27）：`cargo test` 73 项通过（新增任务栏布局、额度分级、设置合法化、平台顺序与占位 4 组）；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（602,112 字节）；`tools\test-rpc.ps1` 13/13、`test-tray.ps1`（注册与单实例，未重启 Explorer）、`test-recovery.ps1`、`test-interaction.ps1`（正常退出 7 ms）、`test-opencode.ps1`（阻塞 24 秒 + 独立退避 + 阻塞中退出）全部通过。任务栏浮层在 Win11 26200 实测：居中 312×22（12 号）、388×28（16 号）、居左 274×19（10 号）、简洁居右 212×22，均落在空白带 348–1721 内；`dist\codex-taskbar.exe` 未被替换。真实 OpenCode 额度请求仍为 401，账户验收未完成。

结果（P5 字号快捷项，2026-11-27）：`cargo test` 73 项通过（`TaskbarSettings::stepped` 的四档步进与边界断言并入既有设置测试）；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（603,136 字节）。「字体大小」子菜单新增「增大字号」「减小字号」，到 10 号或 16 号时对应项置灰；菜单项的真实鼠标点击未做自动化验证。

结果（P5-V，2026-11-27，基线 `a898388`）：`cargo test` 73 项通过；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（自绘提示最终构建 606,208 字节）。实机验证定位（居左 348 / 居中 1034 / 居右 1721）、字号 10/12/14/16（304×19 / 347×22 / 350×25 / 390×25）、简洁 235×25、彩色开关、模式切换、命中 30/30、左键详情（对话框 279×275）、右键菜单 21 项结构与勾选态、菜单选择生效、自绘悬停提示（295×148，贴在浮层上方，移开即隐藏）、Explorer 重启后浮层 HWND 不变并重新居中。修复两处缺陷：tooltip 命中区仅 1×1；`TTM_ADDTOOLW` 失败后保留 tooltip 导致鼠标移动时崩在 `comctl32.dll`（0xc0000005）。本机系统 tooltip 无法注册，悬停提示已改为自绘并移除系统 tooltip 路径。`dist\codex-taskbar.exe` 未替换；自动隐藏、全屏、睡眠唤醒未执行。

结果（左键改为刷新，2026-11-27）：`cargo test` 74 项通过（新增 `click_actions_map_to_refresh_and_menu`）；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（606,208 字节）。真实左键点击后日志记 `refresh_requested source=taskbar`、不再弹对话框；右键菜单含「立即刷新」「额度详情」，菜单高度 429→451。已知限制：`background_alpha = 0`（完全透明）时窗口背景 alpha 为 0，鼠标落在文字空隙会穿透到 `Shell_TrayWnd`。

结果（托盘图标常驻，2026-11-27）：`cargo test` 74 项通过；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（606,208 字节）。菜单模式项实测只剩「仅系统托盘」「任务栏 + 托盘」且勾选态正确；旧 `mode=taskbar` 读入后归一到 `both`，浮层 240×22 正常显示。图标常驻由代码路径保证（`update()` 不再有 `NIM_DELETE` 分支），Win11 XAML 托盘图标无法脚本枚举，需目视确认。

结果（恢复三档模式 + 显隐去抖，2026-11-27，推翻 `b1ea593` 的图标常驻方案）：`cargo test` 74 项通过；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（606,208 字节）。`mode` 恢复 `tray`/`taskbar`/`both` 三档，`update()` 以 `shows_tray()` 决定是否注册托盘图标，「仅任务栏」模式不注册任何图标。实测：`mode=taskbar` 下主托盘 UIA 无本程序按钮，点开「显示隐藏的图标」溢出区（`TopLevelWindowForOverflowXamlIsland`，按钮坐标 1717,1064）后枚举到 8 个图标（NVIDIA 设置、PI-Desktop、Process Lasso、微信、SakuraCat、Wallpaper Engine、安全删除硬件、C-Media Audio Control Panel），其中没有本程序。浮层在溢出面板展开的 18 秒内 `IsWindowVisible` 恒为 1，同期 `quns` 恒为 5，未出现 `taskbar_hidden` 记录。`suppressed()` 移除 `QUNS_BUSY`（只保留 `QUNS_RUNNING_D3D_FULL_SCREEN`/`QUNS_PRESENTATION_MODE`），抑制与几何识别失败各自连续两轮（约 10 秒）才隐藏，`place` 失败改为记 `taskbar_hidden reason=place`。未验证：打开开始菜单/任务视图后长时间停留、真实全屏游戏抑制、Win10。

结果（点击任务栏导致浮层消失，2026-11-27）：现象是点击任务栏/桌面任意位置后浮层不显示。定位证据：浮层 `IsWindowVisible=1`、矩形正常，但屏幕取样只有 1 种颜色（`1C1C1C` 任务栏背景），且 `GW_HWNDPREV` 为 `Shell_TrayWnd`——浮层被任务栏压到下层，并非隐藏或内容丢失。修复：`CreateWindowExW` 的 owner 改用 `FindWindowW("Shell_TrayWnd")`（owned window 始终在 owner 之上）；新增 `REPAINT_AFTER=5s` 心跳强制重绘并重新置顶；新增 `Taskbar::alive()` 并在 `taskbar_sync()` 每轮检查，用于 Explorer 重启销毁 owned window 后重建。`cargo test` 74 项、Clippy、Release（606,208 字节）全部通过；真实点击 (700,1064)、(1400,1064)、(600,700)、(1050,1064)、(900,1000) 五处，浮层每次均为 `vis=1`、`267×25`、45 色（修复前同序列掉到 1 色，约 7 秒后才由心跳恢复）。未验证：Explorer 重启后的重建路径、5 秒心跳的长期 CPU/内存影响。

结果（去掉托盘图标模式与恢复倒计时、修复文字裁切，2026-11-27）：菜单删除「仅系统托盘 / 仅任务栏 / 两者同时」与「恢复倒计时」共四项；托盘图标默认完全不注册，只在 `Taskbar::attach` 失败时注册兜底图标（`state.tray_fallback`）并在浮层恢复后移除；`details()` 去掉 `countdown` 分支与 `countdown()` 函数，恢复时间固定显示具体时刻；`paint()` 改为返回实测文本宽度与行高，`sync()` 按实测值校正宽高并重绘，解决字数多时文字被裁切。`cargo test` 73 项通过、Clippy 无警告、Release 605,696 字节。实测字号 10/12/16 → 226×19 / 258×22 / 309×28，文字像素 257 / 349 / 596，均无空帧；溢出区 8 个图标无本程序。未验证：菜单项文本需目视确认（`#32768` 无法用 UIA/`GetMenu` 枚举）；兜底图标路径未触发。

结果（全屏游戏/全屏视频时销毁浮层，2026-11-27）：新增前台窗口全屏判定（`GetForegroundWindow` + `GetWindowRect` + `MonitorFromWindow`/`GetMonitorInfoW`，排除 `Progman` 与 `Shell_TrayWnd`，最大化窗口只覆盖工作区不算全屏）；`suppressed()` 改为公开，`taskbar_sync()` 命中抑制即销毁 `Taskbar`（`state.taskbar = None`），释放分层位图、字体与显存，退出全屏后重建；删除抑制去抖（`SUPPRESS_STREAK`），几何识别保留 `GEOMETRY_STREAK=2`。`cargo test` 74 项（新增 `cover_detection_tells_fullscreen_from_maximized`）、Clippy、Release 全部通过。实测：WinForms 无边框全屏窗体强制前台后 2 秒内 `CodexTaskbar.QuotaOverlay=0`、日志 `taskbar_hidden reason=suppressed`；关闭后 2 秒内重建为 266×22（43 色）；工作集 14.80 MiB（抑制）vs 14.83 MiB（显示）。未验证：真实独占全屏游戏与网页全屏视频、Win+Tab/开始菜单的短暂全屏化。


结果（修复浮层文字被裁切，2026-11-28）：现象是左右两端文字被切（`Go`→`io`、末尾 `%` 缺失）。三处根因：① `placement()` 锁定基准 x 后只改 `left` 仍沿用旧 `right`，窗口被压窄（日志 `taskbar_set want=266 now=256`），改为 `right = x + width`；② `DrawTextW(DT_CALCRECT)` 测宽比 `TextOutW` 的 advance 偏小，改用 `GetTextExtentPoint32W` 并取其 `cy` 作行高；③ 每轮 sync 都从字符估算起步，先缩后扩会闪一帧裁切，新增 `Taskbar.measured` 记住实测宽度并把估算系数从 0.6 调到 0.7。`cargo test` 75 项（新增宽度断言）、Clippy、Release 606,208 字节通过。实测：冷启动与 12 秒稳态无 `paint_overflow`；浮层 266×22、57 色（修复前 256 宽、42 色）；打开计算器后左边缘 893 与宽度 266 不变。保留 `paint_overflow` 日志作为异常诊断。
结果（显示位置稳定，2026-11-28）：原实现每轮按空白带中心重新居中，空白带左界是 `ReBarWindow32` 右缘，打开未固定程序会加按钮使其变宽，中心随之漂移。改为基准锁定：`placement()` 首次按锚点算出基准 `x` 存入 `State.taskbar_x`（内存保留，跨窗口重建不丢），之后仅 `clamp` 到当前空白带；被挤压时临时让位，恢复后回到基准；用户改「显示位置」清空基准。`cargo test` 75 项（新增 `placement_keeps_position_until_it_would_overflow`）、Clippy、Release 606,208 字节全部通过。实测打开计算器：空白带 348→378，浮层左边缘保持 903 不变；关闭后仍 903。未验证：分辨率/显示器切换后基准越界只夹取不回居中。

结果（修复点击任务栏后浮层整块消失数秒，2026-11-29 ~ 12-01）：现象是点击任务栏空白处、打开「隐藏的图标」面板、点开始按钮或启动普通软件后，任务栏中间的额度浮层整块不见，几秒后自行恢复，日志无任何 `taskbar_hidden`。两轮取证（屏幕像素颜色计数 80~300 ms 采样 + 顶层 z 序 dump + `SendMessageTimeout(WM_NULL)` 响应性探测）：消失时浮层 `IsWindowVisible=1`、尺寸不变，窗口矩形内只剩 1 种颜色；第一轮 z 序为 `above: Shell_TrayWnd/explorer`（任务栏被提到 topmost 组顶盖住浮层），第二轮 `above=[]` 且 `hostPing=0 ms`（UI 线程没卡，`GW_HWNDPREV` 只有隐藏辅助窗口）——即点击引起的 z 序变化让 DWM 丢弃了分层窗口表面，**只有重新 `UpdateLayeredWindow` 才能恢复，仅改 z 序不行**；恢复之所以要几秒，是因为重绘只发生在 5 秒心跳里（实测空白 3.3~4.2 秒，另一次叠加 CLI 查询超时达 26 秒）。修复：`tray` 用 `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT)` 事件驱动，宿主收到后 `Taskbar::invalidate()` + `taskbar_sync()`，等于「重新置顶 + 立刻补一帧」，不再等心跳；中间版本试过的 `lift_if_covered()`（只置顶不重绘）已删除；`Cargo.toml` 增 `Win32_UI_Accessibility` feature（同一 crate，无新依赖，`Cargo.lock` 未变）。`cargo test` 76 项（新增 `invalidate_forces_next_repaint`）、Clippy、Release 606,208 字节通过；`test-interaction`（三项 Pass、退出 7 ms）、`test-recovery`（两项 Pass）通过。实测：修复前点击后首次采样即 `colors=1`；最终版连点空白带各 5 次、点隐藏图标面板、开关开始菜单、启动 notepad，全程无 `colors<=2` 采样。`tools\test-tray.ps1` 因仍断言托盘图标常驻而失败（与 11-27 设计冲突，非本次回归）。未验证：真实鼠标目视、Explorer 重启后重建、多显示器与五档 DPI、「前台不变但 z 序改变」的其它触发源（仍靠心跳兜底）；`dist\codex-taskbar.exe` 未替换。

结果（浮层自检自愈 + 可见性回归，2026-12-01）：接上一轮，补两处根因收尾。① **自检自愈**：`taskbar::displayed_blank()` 在本轮重绘前读回屏幕像素，若"浮层矩形内只剩一种颜色且上方没有可见窗口"就记固定分类 `taskbar_blank_recovered`（每轮最多一次，`covered_above()` 排除任务栏弹出层等合法遮挡，避免误报）；`Taskbar::needs_repaint()` 给补帧加 200 ms 节流。② **覆盖"前台不变"的触发**：浮层窗口过程新增 `WM_WINDOWPOSCHANGED` → 投递 `taskbar::RELIFT`，宿主收到后按 `needs_repaint()` 判断并补帧，堵住"z 序变了但前台没变"这条原先只能等 5 秒心跳的路径。③ **回归脚本** `tools\test-overlay-visibility.ps1`：真实点任务栏空白处、开关开始菜单、点任务栏时钟，各采样 3 秒（100 ms 间隔），空白超过 500 ms 即 Fail；已写入 `AGENTS.md` 标准验证流程。`cargo test` 77 项（新增 `repaint_request_is_throttled_after_paint`）、Clippy、Release 607,232 字节通过；`test-overlay-visibility`（三例 `LongestBlankMs=0`、`MinColors=44`、RESULT: Pass）、`test-interaction`（三项 Pass、退出 10 ms）、`test-recovery`（两项 Pass）通过；运行 6 分钟日志中 `taskbar_blank_recovered` 计数为 0（无遮挡误报）。未验证：真实鼠标目视、Explorer 重启、多显示器与五档 DPI；`dist\codex-taskbar.exe` 未替换。

结果（修复点击任务栏应用图标时浮层跟着闪没，2026-12-08）：现象是点任务栏上的应用图标，浮层"跟着图标一起显示和消失"。取证（100 ms 采样 `SHQueryUserNotificationState` + `SHAppBarMessage(ABM_GETSTATE)` + 前台窗口 + 浮层状态）：点击任务栏按钮时系统在 `QUNS_RUNNING_D3D_FULL_SCREEN`(2) 与 `QUNS_ACCEPTS_NOTIFICATIONS`(5) 之间反复闪现，每段 0.3~1.4 秒，期间前台窗口是 `Shell_TrayWnd`；`suppressed()` 把 quns=2 直接当全屏应用，于是每一段闪现都销毁再重建浮层。日志侧证据：`taskbar_hidden reason=suppressed` 累计 516 条，而同一台机器上真实全屏使用远少于此。修复：① `suppressed()` 不再单独采信 `QUNS_RUNNING_D3D_FULL_SCREEN`——任务栏缩略图与切换动画同样走 D3D 合成，该状态必须再用 `fullscreen_foreground()`（前台窗口铺满显示器）佐证；`QUNS_PRESENTATION_MODE` 属用户显式状态，保留直接采信。② 抑制加连续成立门槛 `SUPPRESS_DWELL=1500 ms`（`dwell_elapsed()`），自动隐藏滑出等瞬时抖动不再触发销毁。`cargo test` 78 项（新增 `dwell_needs_continuous_suppression`）、Clippy、Release 607,744 字节通过；`test-overlay-visibility`（新增"任务栏应用图标点击"用例，5 轮 × 4 用例全部 `LongestBlankMs=0`、`taskbar_hidden` 计数不变）、`test-interaction`（三项 Pass、退出 10 ms）、`test-recovery`（两项 Pass，需先把鼠标移离浮层——留在浮层上会被当作左键刷新从而多测一次查询）通过。同时修正回归脚本的任务栏窗口识别：Win11 任务栏是嵌套 XAML，`GetWindow` 逐层遍历会落空，改用 `EnumChildWindows` 平铺枚举，空白带恢复为 318-1705。未验证：Windows 10、真实全屏游戏/视频下抑制是否仍及时、多显示器与五档 DPI。`dist\codex-taskbar.exe` 未替换。

结果（看门狗自愈，2026-12-08 第二轮）：抑制门槛上线后点任务栏应用图标（PI-Desktop）仍闪。30 ms 采样取证：`VIS|1|...`（只剩 1 色）与 `fg=Shell_TrayWnd` 成对出现，7 次空白累计 332 ms，浮层 hwnd 不变、`taskbar_hidden` 不增长——Shell 在前台切换瞬间把任务栏再次提到 topmost 组顶压住浮层，原有前台事件钩子补帧早于 Shell 重新置顶，只能等 5 秒心跳。修复：新增 100 ms 看门狗（`OVERLAY_WATCH_MS`），`covered_by_taskbar()`（正上方第一个相交可见窗口是 `Shell_TrayWnd`）→ `raise()` + 补帧记 `taskbar_relifted`；`is_blank()`（未遮挡但整行一色）→ 补帧记 `taskbar_blank_recovered`；其它窗口（开始菜单、任务栏弹层）在上时不动作。实测：同一 UIA 用例 6 次点击，修复前 `blankTotalMs=3050 worst=2055`，修复后三轮 `173/96`、`91/91`、`176/91`（上界即看门狗周期）；`taskbar_relifted` 累计 3、`taskbar_hidden` 保持 516。资源 60 秒采样：CPU 0.23%（单核）、Working Set 平均 10.19 MiB（+0.5 MiB）。`cargo test` 78 项、Clippy、Release 608,256 字节通过；`test-overlay-visibility` 五用例（新增 UIA 用例）全 `LongestBlankMs=0`、`test-interaction` 三项 Pass（退出 9 ms）、`test-recovery` 两项 Pass。未验证：Windows 10、真实全屏游戏/网页全屏视频、多显示器与五档 DPI、看门狗长时间运行的 GDI 句柄增长。`dist\codex-taskbar.exe` 未替换。

结果（批次 D 最终收口，2026-12-14）：按当前设计完成托盘契约与两项实机验收。`tools\test-tray.ps1` 明确验证浮层正常时不注册常驻图标、强制浮层失败时托盘兜底，并保留注册、单实例、退出清理断言；`ExplorerRestart` 仍为 Not tested。隔离环境使用默认槽、5 个长名称账户和 6 个新增账户，共 12 个账户：正常模式受限宽度实际触发尾部 `+2`，通过账户管理界面隐藏 6 个账户后恢复完整显示且 `+N` 消失；简洁模式 6/12 账户均验证布局、图标、百分比、未知额度 `--`，切回正常模式后 `+2` 恢复。新鲜回归候选 `target\batch-d-final\release\codex-taskbar.exe`（SHA-256 `7A83D6C075E1CB592933D5AB4627FA4253ECAA8922F18CCFF0B56925C8540A88`，766,464 字节）：`cargo test --offline` 109/109、Clippy、Release 通过；托盘五项契约、RPC 13/13、恢复两项、交互三项、浮层五场景、多账户隔离与连接契约通过。多账户隔离首次同进程复跑因残留测试夹具环境变量误用假 CLI 而失败，未计入；清除变量后在独立进程中通过（敏感命中 0、残留 0）。正式 EXE 保持 SHA-256 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`，正式实例恢复为 PID `29404`；`dist\`、开机启动项和真实账户目录未修改，未发布。批次 D 已冻结并进入日常维护；DPI/屏宽/主题、睡眠唤醒、2 小时稳定性、Windows 10、真实登录/额度、OpenCode Go 正式支持及 Explorer 重启后的托盘恢复分支仍未验证。

结果（批次 D 部署：正式 EXE 替换与实机验收，2026-12-14）：部署前核查确认生产源码最新修改 `12:45:11` 早于已验收候选构建 `12:48:45`，无验收后未验证改动；分支 `master`、HEAD `5cdc8b4`，工作区含批次 B/C/D 未提交改动。独立目录 `target\deploy-d` 重建：`cargo test --offline` 109/109、Clippy `-D warnings`、Release 全部通过，候选 766,464 字节、SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`；托盘五项契约（`ExplorerRestart` Not tested）、RPC 13/13、恢复两项、交互三项（查询中退出 9 ms）、浮层五场景 `LongestBlankMs=0`、多账户隔离（敏感命中 0、残留 0）与连接契约均通过。旧正式版 608,256 字节（SHA-256 `A53A91D2…2661`）已备份至 `C:\Users\wy\CodexTaskbar-Backup\20261214-142524\`，仅停止正式 `codex-taskbar.exe`（PID 29404）后替换，替换后哈希与候选一致，替换时间 14:25。实机验收：单实例有效、浮层可见（29 色）、真实额度 5h 71% / Weekly 87% 正常刷新、`WM_CLOSE` 正常退出且无残留 `codex-taskbar.exe`、未新增遗留 `codex.exe` 子进程；开机启动项仍指向原正式路径，`dist\` 未改动，未提交未发布。因授权禁止修改真实 `accounts.json`/Keyring，且正式目录只有默认槽账户，多账户显示与管理（12 行列表、默认账户只读、`+1` 折叠、显隐 1256↔1216、上移/下移、重命名往返）改用同一已部署二进制 + 隔离数据目录实机完成。当前正式进程 PID 4804，批次 D 部署完成并冻结，进入日常维护；正式目录多账户、简洁模式复跑、`-RestartExplorer`、DPI/主题、睡眠唤醒、2 小时稳定性、Windows 10、真实登录与 OpenCode Go 仍未验证。
结果（托管默认显示，2026-12-14，批次 E，基线 `0df81a1`）：`cargo clippy --all-targets --offline -- -D warnings` 通过（exit 0、无警告）；`cargo test --offline` 113 项通过、0 失败；`cargo build --release` 通过。代码变更：worker 移除旧 Codex 槽并把托管 `step()` 提到每轮平台槽之前；`Monitor::accounts()` 仅返回托管账户并新增 `set_windows` 与 `refresh`（`Control::refresh` 同步调用，手动刷新不再只刷新平台槽）；余额窗口经 `NO_WINDOW` 标记区分“显式全不选”与“旧配置空列表”，混合标记按剩余真实窗口处理；账户管理窗口新增“显示 5 小时”“显示本周”复选框（单独一行，窗口高度 410→450）；任务栏账户块按选择渲染 5h/周、零选择只画图标与名称；托盘兜底图标、tooltip、提醒统一以首个可见托管账户 5h 为准，无托管账户才回退平台槽；删除随之失效的 `CodexProvider`、`Server::drain_notifications`/`notified`、`storage::Cache` 及两条旧缓存兼容测试。测试断言按新契约同步：旧槽不再出现在管理列表、空视图不再伪造 GPT 占位、单平台 tooltip 标题为“<平台> 额度”、手动刷新只提前健康账户。审查与自审发现并修复两处缺陷：复选框与图标/颜色下拉框同排遮挡、手动刷新不刷新托管账户；独立只读复核由 architect 子 Agent 完成（reviewer 角色两次 401 不可用），结论“有条件通过”，3 项必须修复已全部处理。实机验收（隔离目录 + 真实目录，2026-12-14）：旧默认槽在两处管理界面都不再出现（隔离 12→11 行、真实 2 行均为托管账户）；旧空 `windows` 运行态显示 5h 且磁盘未被改写；勾选写入依次得到 `[none]`→`[weekly]`→`[five_hour|weekly]`，浮层绿色数值像素 2100→2328→2533；重启后保持 `1,1`；隔离目录浮层 234 ms 出现、470 ms 收敛；真实目录首帧 5161 ms（CLI 冷启动），两账户 5h 94%/84%、92%/78% 转“监控中”，单实例有效，`accounts.json` 前后 SHA-256 一致。正式 EXE 已替换为 `target\release\codex-taskbar.exe`（762,368 字节，SHA-256 `5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E`），旧版备份见下节。未处理：托盘兜底图标/通知未实机触发、双选与 `+N` 折叠未逐像素核对、未做旧版首显对照计时、未测高 DPI 管理窗口排版。


## 正式版本对应关系（2026-12-14 固化）

- 生产代码提交：`c1aa343`（批次 B/C/D：多账户数据层、托管采集、任务栏账户展示；13 个文件）
- 测试脚本提交：`8d7eca0`（隔离夹具、连接契约、托盘契约回归；4 个文件）
- 正式 EXE：`target\release\codex-taskbar.exe`，766,464 字节，SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`，替换时间 `2026-12-14 14:25`
- 旧版备份：`C:\Users\wy\CodexTaskbar-Backup\20261214-142524\codex-taskbar-20261208-A53A91D2.exe`，608,256 字节，SHA-256 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`
- `dist\` 仍是 2026-10-12 的旧交付物，未随本次部署更新；需要分发时另行授权打包。
- 提交为纯本地操作：未推送、未打标签、未修改生产代码、未重新构建、未替换 EXE。

### 批次 E 部署（2026-12-14）

- 生产代码与文档：本批次提交「批次 E：停用旧默认 Codex 槽，托管账户成为默认额度来源并支持 5h/周选择」，含 `src/` 10 个文件、`README.md`、`ARCHITECTURE.md`、`PROGRESS.md`、`VALIDATION.md`、`docs/superpowers/plans/2026-12-14-managed-codex-default.md`、`dist/` 5 个文件；实际提交哈希以 Git 历史为准（写死会在 amend 后失效）。
- 正式 EXE：`target\release\codex-taskbar.exe`，762,368 字节，SHA-256 `5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E`，替换时间 `2026-12-14 19:11`；替换前已停止旧实例（PID 12188）。
- 旧版备份：`C:\Users\wy\CodexTaskbar-Backup\20261214-191041\codex-taskbar-802AB85B.exe`，766,464 字节，SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`（回退方式：停止新实例后把该文件复制回 `target\release\codex-taskbar.exe`）。
- `dist\` 已随本次部署更新：`codex-taskbar.exe`（762,368 字节、同一 SHA-256）、`README.md`、`VALIDATION.md`、`PERFORMANCE.md`、`THIRD_PARTY_NOTICES.md` 副本与 `SHA256SUMS.txt`。`PERFORMANCE.md` 的采样数据仍是旧版本，未随本批次重新采样。
- 部署后实机：单实例有效（第二实例 8 秒内退出）、浮层 116×22、两账户 5h 94%/84% 与 92%/78% 均“监控中”、`accounts.json` 前后 SHA-256 一致、开机启动项未改动（`repair()` 指向同一路径）。
- 本次提交为纯本地操作：未推送、未打标签。`.gitignore` 未包含 `Temp/`，本轮临时验证产物全部放在会话 scratch 目录，未写入工作区。
