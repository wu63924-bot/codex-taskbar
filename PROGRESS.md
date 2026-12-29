# 进度：Codex Taskbar

更新日期：2026-12-29

## 2026-12-29 GitHub 首页与便携版发布准备

- 已补充 README 的下载、校验、账户接入、操作和已知限制说明。主图 `docs/assets/hero.png` 和演示 `docs/assets/hover.gif` 由程序绘制，以虚构数据模拟深色任务栏与悬停详情。
- 原分发 EXE 含本机 Cargo 路径，已在独立构建目录映射路径并保留静态 CRT。新 `dist` SHA-256 为 `DD67B7539CC49EFAA900DBFB170A1D9F7044B529E7E62DD3D71552B5AF795698`。未修改程序源码、运行实例或用户设置。下方部署记录中的 `02053A…CAAF` 仍对应当时实测版本。
- 离线构建与 Clippy 通过，独立注册表测试在沙箱内失败。暂存时 Git 无法创建 .git/index.lock（Permission denied），未提交或推送。完整结果见 [验证记录](VALIDATION.md)。
- 独立只读审查结论为有条件通过。已按源码校正持续遮挡重试、通知刷新适用范围、CLI 查找路径及专项脚本使用边界。独立注册表测试和 Git 写权限仍待解决。
- 发布交接以本机留存的公开快照 main（5d39f2c）为对照。增量为两张新素材、src/taskbar.rs、src/tray.rs、README、PROGRESS、PERFORMANCE、VALIDATION 和 dist 下的 EXE、校验和及三份文档副本，共 13 个文件。未在线核对远端。应在允许独立测试键写入的环境通过测试，确认远端基线后合入增量，保留公开分支对 9 个旧采样和预览文件的排除。

## 2026-12-29 悬停提示遮挡看门狗、日志限频与部署

- 需求与实现：复用 `src/tray.rs` 的 100ms `WM_TIMER` 6 分支（`src/tray.rs:1725-1730`），新增 `Taskbar::relift_tip_if_covered()`（`src/taskbar.rs:2076-2101`）。提示隐藏时每周期只做一次 `IsWindowVisible` 并复位防护状态；提示可见时才扫描上方窗口，被普通应用遮挡则 `SetWindowPos(HWND_TOPMOST, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` 重新置顶，不新增定时器或线程。
- 遮挡判定取舍：扫描上限由 8 层提高到 `TIP_SCAN_LIMIT = 64`（`src/taskbar.rs:53`），覆盖此前实测提示沉到可见 z 序第 17 位的情况；`system_ui_occluder()` 白名单忽略任务栏弹出层、开始菜单、tooltip 等系统 UI（`src/taskbar.rs:1125-1144`），`Shell_TrayWnd` 不在白名单仍会触发补偿。重新置顶以 `TIP_RELIFT_INTERVAL = 1s` 节流（`src/taskbar.rs:55`）；持续遮挡时 `TipGuard` 允许在间隔期满后重试，只有从无遮挡转为遮挡时才可能记录日志（`src/taskbar.rs:1546-1590`）。
- 日志刷屏根因与修复：首版仅在遮挡边沿记日志，实测 QQMusic 的 `TXGuiFoundation` 窗口周期性抢回 topmost，导致遮挡边沿反复出现、每秒成对写入 `activity_noted source=hover` 与 `taskbar_tip_relifted`。新增 `TIP_RELIFT_LOG_INTERVAL = 60s` 与 `TipGuard::claim_log()`，仅在实际置顶成功且处于边沿时记录固定分类 `taskbar_tip_relifted`（不含坐标和内容）；同一提示显示周期内 60 秒时间窗限频，`hide_tip()` 复位周期状态（`src/taskbar.rs:2104-2111`）。
- 自动化验证：`cargo test --offline` 退出 0（163 通过、0 失败、1 忽略，新增 `system_ui_occluders_are_not_fought` 与 `tip_guard_throttles_relift_and_limits_logs`）；`cargo clippy --offline --all-targets -- -D warnings` 退出 0；`CARGO_TARGET_DIR=target/tip-watchdog-release cargo build --offline --release` 成功，部署产物 783,872 字节、SHA-256 `02053AFACB8883AEBF12DF988FC19AA982BE55BF085536573AECFF79E367CAAF`。GUI z 序由下方实机合成窗验证覆盖。
- 部署：旧正式/`dist` EXE、文档与校验和备份在 `target\backup-tip-watchdog-20261229`（含中间版 `89a40956…` 与 `974F229B…`）；旧 PID 22976 经宿主窗口消息正常退出（84ms、无残留）。最终 EXE 已同步 `target\release` 与 `dist`，`dist\SHA256SUMS.txt` 与 `dist` 文档副本同步（保留 `dist\LICENSE`，哈希仍为 `08F3D2B3…0F549E`）；新正式实例 PID 22252 于 11:46:12 启动、响应正常，浮层可见，`settings.json`、`accounts.json` 与暖会话开关未改。
- 实机验证（正式实例 PID 22252 + 隔离合成紫色 topmost 遮挡窗，未重启 Explorer、未关闭用户窗口）：普通悬停 636ms 显示、移出 15–26ms 隐藏（另一轮因桌面自动化移动光标回钉 46 次耗时 1467ms）；合成窗 `CC00CC` 覆盖提示中心后看门狗 **23ms** 内重新置顶，可见 z 序 `QuotaTip` 第 1、合成窗第 2、上方相交遮挡 0，前台焦点未变；5 个采样点像素与遮挡前完全一致（`pixel_restored=True`、`all5_restored=True`），确认重抬后未空白。持续 17 次 topmost 重抢（1611ms）仅新增 1 条 `taskbar_tip_relifted` 日志，382ms 恢复置顶；隐藏后 1300ms 内提示不可见且日志增量为 0；销毁合成窗后二次悬停 636ms 显示、隐藏 15ms，前台与光标均恢复。详见 `VALIDATION.md` 顶部。
- 资源点采样：PID 22252 运行约 400 秒后连续 10 次、每秒 1 次采样，10 次恒定：Working Set 13,246,464 B（12.63 MiB）、Private Bytes 2,174,976 B（2.07 MiB）、线程 4；对比本轮开始前记录的约 14.9 MiB / 2.2 MiB，WS 约低 2.3 MiB、Private 约低 0.13 MiB（短时点采样，详见 `PERFORMANCE.md` 顶部）。
- 未验证与缺口：仅单显示器 1920×1080/96 DPI 实机；Windows 10、多显示器/DPI、真实独占全屏、真实开始菜单/任务栏弹出层交互与 60 秒跨周期日志限频的长时间实机运行未测；当前会话无子 Agent 委派工具，独立 Reviewer 未执行；本轮未重跑 `tools\test-*.ps1` GUI 回归脚本（改动仅提示窗看门狗，避免干扰运行实例）。未提交 Git。

## 2026-12-29 悬停提示被最大化/全屏应用遮挡修复与部署

- 根因：`show_tip()` 只用 `UpdateLayeredWindow` 与 `ShowWindow(SW_SHOWNOACTIVATE)`，提示窗未重新置顶，实测在可见 z 序中落到第 17 位，被任务栏、最大化的 Muse 与 WINWORD 压住；浮层因每帧 `SetWindowPos(HWND_TOPMOST)` 正常。
- 修复：`show_tip()` 在绘制成功后用 `SetWindowPos(self.tip, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)` 重新置顶（`src/taskbar.rs:1965-1978`）；普通态与全屏抑制态悬停共用该唯一显示路径。不改位置尺寸、不抢焦点、不触发 `RELIFT`。
- 验证与部署：`cargo test --offline` 161 通过、0 失败、1 忽略；Clippy 退出 0；Release 构建 782,336 字节，SHA-256 `6215750C42C291CB7260B6807EB40E65CDC0A001710E65E6D976D50EED9B4F44`。旧正式/`dist` EXE 与文档备份在 `target\backup-hover-tip-20261229`（10 项校验 0 不匹配）；旧 PID 14340 正常退出（59ms、无残留）；新 EXE 已同步 `target\release` 与 `dist`，`dist\SHA256SUMS.txt` 与文档副本已同步（保留 `dist\LICENSE`）；新正式实例 PID 5940 启动成功（2.12s 内浮层可见）。
- 实机验证：正式实例用隔离合成前景窗验证。最大化场景提示 768ms 出现，rect `1099,990-1312,1049`（213×59），与最大化窗重叠 100%，可见 z 序 `tipZ=1` 位于合成最大化窗 `z=5` 之上、上方相交遮挡 0；屏幕采样 16 色、亮像素 845，1.2s 稳定且未抢焦点，移出 25ms 隐藏。全屏抑制场景 1891ms 浮层隐藏，提示 860ms 出现，`tipZ=1` 位于全屏窗 `z=4` 之上，屏幕采样同为 16 色，移出 104ms 隐藏，恢复前台后浮层可见；合成窗已退出，前台与光标已恢复。GUI z 序无有意义的单元测试，未新增测试；清理探针计划任务与临时脚本，保留日志。未提交 Git。

## 2026-12-27 全屏悬停 v2 修复与重新部署

- 根因：抑制态悬停被 `WindowFromPoint` 必须命中任务栏的门控挡住；全屏应用盖住任务栏时命中全屏窗。已移除该门控，只按隐藏浮层锚点判定光标。
- 验证与部署：`cargo test --offline` 161 通过、0 失败、1 忽略；Clippy 退出 0；Release 构建 782,336 字节，SHA-256 `19568402DFF71BEB3A65A5D0242BD84324C9447C642121EEE9DAD2DE24AAA4A1`；隔离不透明全屏窗验证提示可见（屏幕提示区域 16 色）。已同步 `target\release`/`dist`/`SHA256SUMS.txt`/文档副本（`dist` EXE 为同源路径映射构建 `BF683EC0…4B3E59`）；旧 PID 2968 正常退出（523ms，备份在 `target\backup-fullscreen-hover-v2-premerge`），新正式实例 PID 8876 运行正常。正式实例全屏实机确认：抑制后浮层隐藏，鼠标停留原额度区域 **717ms** 后提示可见且屏幕采样 16 色，移出后 **47ms** 隐藏，退出全屏后浮层恢复；日志无错误/暖会话。未提交 Git。

## 2026-12-27 GitHub 发布准备

已合并 Phase 2 暖会话及全屏悬停修改。当前按原额度区域坐标判定悬停，已在正式实例与隔离不透明全屏窗验证；发布版使用路径映射重建，`dist` EXE 为 `BF683EC0…4B3E59`。原始日志、性能采样和 Phase 2 本机证据仅在本地保留。构建验证见 VALIDATION.md。

## 2026-12-27 全屏隐藏浮层保留悬停详情（历史版本，要求命中任务栏）

- 实现：全屏等抑制期间仅隐藏浮层并保留隐藏窗口与布局锚点；100ms 看门狗检测真实命中任务栏的悬停，停留 600ms 后复用自绘详情提示；退出全屏恢复浮层。修改 `src/taskbar.rs`、`src/tray.rs`，同步 README/ARCHITECTURE/PRD 与本记录。
- 验证与部署：`cargo test --offline` 161 通过、0 失败、1 忽略；Clippy 退出 0；Release 构建 782,848 字节，SHA-256 `EB15263BADF2B51F700D823CB4B6E665C0F41E670B1F6BCEF2462904570BEA72`；隔离真实窗口悬停验证、隔离 `test-tray`/`test-interaction`/`test-overlay-visibility` 均通过；独立 Reviewer 有条件通过，发现已闭环。已按授权同步 `dist` 与 `target\release` 并重启正式实例：旧 PID 14280 正常退出（26ms，残留 0），旧文件备份在 `target\backup-fullscreen-hover-premerge`；新实例 PID 18532 启动正常，正式程序全屏抑制实测浮层隐藏但句柄保留，任务栏可见时悬停约 0.6 秒显示详情（213×59），移出隐藏，退出全屏后浮层恢复（详见 `VALIDATION.md` 顶部）。未提交 Git；未验证项见 `VALIDATION.md`。

## 2026-12-27 收尾复核

- 本轮离线测试共 156 项，155 项通过，1 项受沙箱注册表权限阻塞。默认运行 154 通过、1 失败、1 忽略，忽略的暖会话超时用例已单独通过。严格 Clippy 和独立目录 Release 构建均通过。未改源码或测试断言，详见 `VALIDATION.md` 顶部。
- 确认根目录 `rustup-init.exe` 和 `vs_BuildTools.exe` 为未被项目引用的安装包后已删除。删除后独立构建成功。
- 本轮开始时，`target\release`、`dist` 和 `target\phase2-release\release` 下的 `codex-taskbar.exe` 已具有相同 SHA-256（`A6DA198E…541296`），运行实例 PID 14280 来自 `target\release`。12 月 24 日的“未部署”仅反映当时记录。当前无需重复覆盖相同文件，部署过程及实机验收尚未核实。
- 本轮未停止或替换运行实例，未改 `dist`，未提交 Git。重启验收和同步交付文档待授权。

## 阶段划分

| 阶段 | 内容 | 状态 |
|---|---|---|
| P0 | 项目审查、规范检查、基线冻结 | 已完成（2026-11-26） |
| P1 | 需求文档、技术调研、架构设计 | 已完成（2026-11-27） |
| P2 | Provider 架构改造与 Codex 迁移 | 已完成；当前 Codex 额度由托管账户路径采集 |
| P3 | OpenCode Go Provider | 代码与离线测试完成；真实额度未验收，不正式支持 |
| P4 | 综合回归、性能测量、实机验收与交付 | 自动化回归已多轮完成；Win10/DPI/多屏/睡眠等环境验收仍有缺口 |
| P5 | 任务栏额度浮层 | 已实现；目标系统与显示环境验收未全部完成 |
| P6 | 多账户管理与个性化显示 | 主体实现与多轮验证已完成；边界项见 `VALIDATION.md` |
| Phase 2 | Codex 单账户暖会话原型 | 正式路径和 dist 的 EXE 已与候选一致，默认关闭，重启验收待授权 |

## 当前状态

项目处于维护和补齐验收阶段。默认监控 Codex 托管账户；OpenCode Go 可选启用，但真实额度响应和官方控制台数值仍未验收。

2026-12-24 Phase 2 正式合并与部署准备：已将已验收最终补丁的 12 个源码/工具文件合并到正式工作区；12 文件与候选逐字节一致，其余源码/工具/配置去行尾归一化差异 0。原有 13 个未提交文件既有改动保留并更新管理文档；补丁 SHA-256 `F4B912B3…B55A6E`，已验收候选 EXE `E9379CFE…2E9439`。正式工作区独立 Release 构建（`--target-dir target\phase2-release`）退出 0，候选 `target\phase2-release\release\codex-taskbar.exe` 780,800 字节、SHA-256 `A6DA198E…541296`（不同构建目录导致哈希不同，源码一致性证据见 `VALIDATION.md`）。**未替换运行中的 `target\release\codex-taskbar.exe`（`AC0C7D7E…B9EFF8D`，PID 3508）、未改 `dist`、未部署、未提交 Git**。暖会话默认关闭，正式替换与启动验证等待授权。备份与回滚方案见 `VALIDATION.md` 与 `target\backup-phase2-premerge\`。

2026-12-21 修复批次：HTTP 响应体在分配缓冲区前检查 64 KiB 剩余预算，并校验实际读取长度；低额度通知发送后若 `SetTimer` 失败，立即撤销临时托盘图标，同时保留通知去重状态。新增回归测试；`cargo test` 129 项、Clippy 与 Release 构建均通过。详细结果与候选哈希见 `VALIDATION.md`。

本轮没有替换正在运行的 `target\release\codex-taskbar.exe`。下方历史记录只描述其记录日期的代码、构建与部署状态；当前状态以上文和最新验证章节为准。

## Phase 2 单账户暖会话：正式源码合并与部署准备（2026-12-24）

- 目标与范围：Codex 单账户暖会话，默认关闭；冷启动 60 秒、失败退避与全部安全回退保留。仅指定单个健康托管账户可启用；空闲 120 秒/最大寿命 30 分钟回收；不跨账户复用。
- 安全：每次查询前后校验隔离目录、`owner` 与认证缓存元数据（仅 `secrets\codex_auth.age` 的 len/mtime，不读内容）；Auth 失败销毁并冷重试一次，冷重试 owner 变化清缓存并标记认证失效；登录/重新授权/换绑/断开/暂停/退出销毁对应会话。
- 性能收益与取舍：暖会话 60 秒组相对冷启动 60 秒组，CLI CPU 降约 95.5%、平均延迟降约 54%、稳态延迟降约 59%、spawn 10→1；平均总 Working Set 增加约 41.9 MiB，峰值提交内存基本持平；交互 60 秒窗口内 30 秒周期使额度 RPC 约翻倍。详细数据见 `PERFORMANCE.md`。
- Reviewer：独立复核委派 `已脱敏` 结论“有条件通过”，无 blocking/important 代码缺陷；S1/S2 修复、S4 修复、S3 锁定 Menu 快照不变量；唯一 important 报告表述 I-1 已修正（真实重登使用 pre-marker 驱动并走 RPC 401 路径，标记路径由离线/合成测试验证）。Minor 项见 `VALIDATION.md`。
- 未验证：不同账户真实浏览器换绑、最终二进制真实浏览器重登触发标记路径、真实登出、`ExplorerRestart`、30 分钟性能重跑；CLI 升级后需复核 `secrets\codex_auth.age` 行为，标记不可观测时自动回退冷查询，不得移除回退或放宽 owner 检查。
- 部署与回滚：候选 `target\phase2-release\release\codex-taskbar.exe`（780,800 字节，SHA-256 `A6DA198ECB646BB11B12E05F4BC37F71508BA15BD69541AB8FB68989FA541296`）；部署前备份 `target\backup-phase2-premerge\`（当前运行 EXE、dist EXE、合并前文件与 SHA256SUMS）；正式替换、`dist` 文档/EXE 同步、启动验证与回滚步骤见 `VALIDATION.md`，均需另行授权。
- 技术债务与残余风险：暖会话仅支持单账户；平均内存上升；30 分钟长时刷新改写标记时的自我退役仅为性能退化（未长测）；旧脚本对全局 `CODEX_HOME` 与环境变量有假设；同长度仅 mtime 变化的标记测试与暖会话已存在后标记变为不可观测的 Monitor 级测试可补强；正式 `dist` 文档副本待部署时同步。

## 历史阶段记录

P0–P6 阶段编号作为历史批次标记保留。曾经写作“待开始”的阶段说明不代表当前开发进度；详细实现与实机记录见 `VALIDATION.md`。

## 已完成并已验证

以下各项是按记录日期执行并取得结果的历史验证；当前构建与状态以本文件顶部最新记录为准。

- 2026-11-26 本机复核：`cargo test` 17 项全部通过（1.51 s）
- 2026-11-26 本机复核：`cargo clippy --all-targets -- -D warnings` 通过，无警告
- 2026-11-26 本机复核：`dist\codex-taskbar.exe` 实际 SHA-256 为 `ff7fe0a8772df75ee1ca77aa2f927614395a35ad59302a4f41a0e2115c52fd6b`，与 `dist\SHA256SUMS.txt` 一致
- 2026-11-26 本机复核：交付 EXE 正在运行（单实例）
- 2026-11-26 迁移后复核：运行实例已从旧目录切换到 `dist\codex-taskbar.exe`；`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 由程序 `repair()` 自动改写为新路径
- 2026-11-26 迁移后复核：真实只读探针 7.16 秒成功，5h 剩余 94%、Weekly 78%、可用重置机会 2；托盘图标注册与 60 秒缓存刷新确认
- 2026-11-26 迁移后复核：`cargo build --release` 无需重新编译，`dist` 与当前源码一致，实测 SHA-256 与 `dist\SHA256SUMS.txt` 一致
- 2026-11-26 迁移后复核：`tools\test-rpc.ps1` 13/13、`test-tray.ps1`（未重启 Explorer）、`test-recovery.ps1`、`test-interaction.ps1` 通过；`test-rpc.ps1` 已补 `exit 0`，脚本退出码恢复为 0
- 2026-11-26 旧目录 `%USERPROFILE%\Documents\ChatGPT\codex-token状态栏` 重命名为 `codex-token状态栏-已归档-20261126`（可逆归档，未删除；其 `.git` 无任何提交）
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
- **OpenCode Go 真实账户验收未完成**：真实额度字段、百分比方向、恢复时间、月度窗口和官方控制台比对均未验证；最近记录的真实请求返回 HTTP 401。不得视为正式支持。
- OpenCode 账户切换：缓存按 key 指纹隔离，切换后丢弃旧缓存只有单测覆盖，未做真实换 key
- `NO_PROXY` 未实现：设置了该变量的用户仍会走代理
- 任务栏浮层：Windows 10 实机、副屏任务栏（`Shell_SecondaryTrayWnd`）、五档 DPI、深浅主题切换、任务栏自动隐藏、全屏应用、睡眠唤醒后重定位、Explorer 重启后重建均未实机验证
- 自绘悬停提示的视觉可读性与深浅主题表现：仅验证出现/隐藏与尺寸（295×148），未核对文字内容与配色
- 任务栏浮层长期运行的 GDI 对象与句柄增长仅做短时抽样

## 待办

1. OpenCode Go 真实额度与官方控制台比对仍未完成；在证据齐全前保持“不正式支持”状态。
2. 按目标环境补齐 Windows 10、DPI/主题、多显示器、睡眠唤醒、断网恢复和长期稳定性验收。
3. 当前运行实例占用全局单实例；本轮未运行 `tools/test-tray.ps1` 与 `tools/test-interaction.ps1`，未停止该实例。
4. 新候选未做性能采样；`PERFORMANCE.md` 中数据属于各自注明的历史构建。
5. Phase 2 暖会话候选已合并源码并构建，等待授权正式 EXE 替换、`dist` EXE/文档副本/`SHA256SUMS.txt` 同步与启动验证；正式启用前补测或复核不同账户真实换绑、最终版本真实重登标记路径与 CLI 升级兼容性。

## 已知问题与风险

- Cargo 不在系统 PATH，命令需先加入 `%USERPROFILE%\.cargo\bin`。
- `PERFORMANCE.md` 保留多个历史候选版本数据；本轮 Release 候选未重新做资源采样。
- 历史日志中 `account/read` 曾出现连续 CLI 超时并最终恢复，根因尚未定位。
- OpenCode Go 真实额度与官方控制台比对未完成；当前保留可选实验代码，不正式支持。
- `NO_PROXY` 尚未实现；设置该变量时不会绕过当前代理选择逻辑。
- `codex::now()` 仍由 `worker` 与 `tray` 复用，属于无行为影响的模块耦合，可在后续维护中评估。
- 任务栏副屏、Windows 10、DPI/主题、睡眠唤醒等实机边界仍未全部验收。
- 托管账户上限为 128；`Monitor::step()` 每轮选择一个账户任务，高账户数下的完整刷新周期未实测。

## 历史验证命令（P5，2026-11-27）

```powershell
$env:PATH="$HOME\.cargo\bin;$env:PATH"
# 在项目根目录运行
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

结果（批次 D 部署：正式 EXE 替换与实机验收，2026-12-14）：部署前核查确认生产源码最新修改 `12:45:11` 早于已验收候选构建 `12:48:45`，无验收后未验证改动；分支 `master`、HEAD `5cdc8b4`，工作区含批次 B/C/D 未提交改动。独立目录 `target\deploy-d` 重建：`cargo test --offline` 109/109、Clippy `-D warnings`、Release 全部通过，候选 766,464 字节、SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`；托盘五项契约（`ExplorerRestart` Not tested）、RPC 13/13、恢复两项、交互三项（查询中退出 9 ms）、浮层五场景 `LongestBlankMs=0`、多账户隔离（敏感命中 0、残留 0）与连接契约均通过。旧正式版 608,256 字节（SHA-256 `A53A91D2…2661`）已备份至 `%USERPROFILE%\CodexTaskbar-Backup\20261214-142524\`，仅停止正式 `codex-taskbar.exe`（PID 29404）后替换，替换后哈希与候选一致，替换时间 14:25。实机验收：单实例有效、浮层可见（29 色）、真实额度 5h 71% / Weekly 87% 正常刷新、`WM_CLOSE` 正常退出且无残留 `codex-taskbar.exe`、未新增遗留 `codex.exe` 子进程；开机启动项仍指向原正式路径，`dist\` 未改动，未提交未发布。因授权禁止修改真实 `accounts.json`/Keyring，且正式目录只有默认槽账户，多账户显示与管理（12 行列表、默认账户只读、`+1` 折叠、显隐 1256↔1216、上移/下移、重命名往返）改用同一已部署二进制 + 隔离数据目录实机完成。当前正式进程 PID 4804，批次 D 部署完成并冻结，进入日常维护；正式目录多账户、简洁模式复跑、`-RestartExplorer`、DPI/主题、睡眠唤醒、2 小时稳定性、Windows 10、真实登录与 OpenCode Go 仍未验证。
结果（托管默认显示，2026-12-14，批次 E，基线 `0df81a1`）：`cargo clippy --all-targets --offline -- -D warnings` 通过（exit 0、无警告）；`cargo test --offline` 113 项通过、0 失败；`cargo build --release` 通过。代码变更：worker 移除旧 Codex 槽并把托管 `step()` 提到每轮平台槽之前；`Monitor::accounts()` 仅返回托管账户并新增 `set_windows` 与 `refresh`（`Control::refresh` 同步调用，手动刷新不再只刷新平台槽）；余额窗口经 `NO_WINDOW` 标记区分“显式全不选”与“旧配置空列表”，混合标记按剩余真实窗口处理；账户管理窗口新增“显示 5 小时”“显示本周”复选框（单独一行，窗口高度 410→450）；任务栏账户块按选择渲染 5h/周、零选择只画图标与名称；托盘兜底图标、tooltip、提醒统一以首个可见托管账户 5h 为准，无托管账户才回退平台槽；删除随之失效的 `CodexProvider`、`Server::drain_notifications`/`notified`、`storage::Cache` 及两条旧缓存兼容测试。测试断言按新契约同步：旧槽不再出现在管理列表、空视图不再伪造 GPT 占位、单平台 tooltip 标题为“<平台> 额度”、手动刷新只提前健康账户。审查与自审发现并修复两处缺陷：复选框与图标/颜色下拉框同排遮挡、手动刷新不刷新托管账户；独立只读复核由 architect 子 Agent 完成（reviewer 角色两次 401 不可用），结论“有条件通过”，3 项必须修复已全部处理。实机验收（隔离目录 + 真实目录，2026-12-14）：旧默认槽在两处管理界面都不再出现（隔离 12→11 行、真实 2 行均为托管账户）；旧空 `windows` 运行态显示 5h 且磁盘未被改写；勾选写入依次得到 `[none]`→`[weekly]`→`[five_hour|weekly]`，浮层绿色数值像素 2100→2328→2533；重启后保持 `1,1`；隔离目录浮层 234 ms 出现、470 ms 收敛；真实目录首帧 5161 ms（CLI 冷启动），两账户 5h 94%/84%、92%/78% 转“监控中”，单实例有效，`accounts.json` 前后 SHA-256 一致。正式 EXE 已替换为 `target\release\codex-taskbar.exe`（762,368 字节，SHA-256 `5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E`），旧版备份见下节。未处理：托盘兜底图标/通知未实机触发、双选与 `+N` 折叠未逐像素核对、未做旧版首显对照计时、未测高 DPI 管理窗口排版。


## 正式版本对应关系（2026-12-14 固化）

- 生产代码提交：`c1aa343`（批次 B/C/D：多账户数据层、托管采集、任务栏账户展示；13 个文件）
- 测试脚本提交：`8d7eca0`（隔离夹具、连接契约、托盘契约回归；4 个文件）
- 正式 EXE：`target\release\codex-taskbar.exe`，766,464 字节，SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`，替换时间 `2026-12-14 14:25`
- 旧版备份：`%USERPROFILE%\CodexTaskbar-Backup\20261214-142524\codex-taskbar-20261208-A53A91D2.exe`，608,256 字节，SHA-256 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`
- `dist\` 仍是 2026-10-12 的旧交付物，未随本次部署更新；需要分发时另行授权打包。
- 提交为纯本地操作：未推送、未打标签、未修改生产代码、未重新构建、未替换 EXE。

### 批次 E 部署（2026-12-14）

- 生产代码与文档：本批次提交「批次 E：停用旧默认 Codex 槽，托管账户成为默认额度来源并支持 5h/周选择」，含 `src/` 10 个文件、`README.md`、`ARCHITECTURE.md`、`PROGRESS.md`、`VALIDATION.md`、`docs/superpowers/plans/2026-12-14-managed-codex-default.md`、`dist/` 5 个文件；实际提交哈希以 Git 历史为准（写死会在 amend 后失效）。
- 正式 EXE：`target\release\codex-taskbar.exe`，762,368 字节，SHA-256 `5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E`，替换时间 `2026-12-14 19:11`；替换前已停止旧实例（PID 12188）。
- 旧版备份：`%USERPROFILE%\CodexTaskbar-Backup\20261214-191041\codex-taskbar-802AB85B.exe`，766,464 字节，SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`（回退方式：停止新实例后把该文件复制回 `target\release\codex-taskbar.exe`）。
- `dist\` 已随本次部署更新：`codex-taskbar.exe`（762,368 字节、同一 SHA-256）、`README.md`、`VALIDATION.md`、`PERFORMANCE.md`、`THIRD_PARTY_NOTICES.md` 副本与 `SHA256SUMS.txt`。`PERFORMANCE.md` 的采样数据仍是旧版本，未随本批次重新采样。
- 部署后实机：单实例有效（第二实例 8 秒内退出）、浮层 116×22、两账户 5h 94%/84% 与 92%/78% 均“监控中”、`accounts.json` 前后 SHA-256 一致、开机启动项未改动（`repair()` 指向同一路径）。
- 本次提交为纯本地操作：未推送、未打标签。`.gitignore` 未包含 `Temp/`，本轮临时验证产物全部放在会话 scratch 目录，未写入工作区。
