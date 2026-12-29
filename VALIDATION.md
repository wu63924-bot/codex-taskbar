# V1 验证记录

## 2026-12-29 GitHub 首页与分发文件核验

- **便携版**。原 `dist` 二进制可提取 6 处本机 Cargo 目录。用相同工作树和锁文件，在独立 `CARGO_TARGET_DIR` 下以 `-C target-feature=+crt-static` 和 `--remap-path-prefix` 映射用户目录、项目根目录后执行 `cargo build --release --offline --locked` 成功。新的 `dist/codex-taskbar.exe` 为 **783,872 字节**，SHA-256 为 `DD67B7539CC49EFAA900DBFB170A1D9F7044B529E7E62DD3D71552B5AF795698`，与 `dist/SHA256SUMS.txt` 一致。未更改应用代码、版本、依赖或构建配置。隔离构建没有覆盖 `target/release`。
- **离线测试**。`cargo test --offline --locked --quiet` 运行 164 项，162 通过、1 失败、1 忽略。`startup::tests::quoted_startup_path_round_trips_without_real_startup` 在 `src/startup.rs:130` 打开独立测试键 `HKCU\Software\CodexTaskbarTests` 失败，报错「无法打开开机启动配置」。沙箱外复测未获执行，未操作真实启动项。原有忽略项为 `codex::managed::tests::warm_query_times_out_and_process_is_reaped`。`cargo clippy --offline --locked --all-targets -- -D warnings` 通过。
- **公开内容**。按 Git 跟踪文件和未忽略的新文件清单扫描文本、二进制可打印 ASCII 与 UTF-16LE 字符串，并检查本地可达历史对象。规则覆盖常见密钥前缀、私钥头、带凭据的 URL、授权头、敏感字段赋值、邮箱、账户标识、本机路径和配置文件。当前分发 EXE 不再命中本机路径。邮箱及密钥样式命中经核对为测试样例、占位符或代码符号，未发现真实密钥。旧历史中仍有本机路径及提交者元数据，未改写历史。仅扫描发布范围，未打开个人配置、凭据或忽略的本机备份。
- **展示与边界**。`hero.png`（1280 × 500）和 `hover.gif`（1088 × 340，53 帧，11.55 秒）均为模拟图。检查过静态图、动画关键帧、Markdown 结构、仓库内链接及锚点。未在线检验 GitHub 渲染或下载，未启动分发 EXE、重跑桌面交互脚本、登录、查询真实额度或重新测量内存。以下实机数据对应各自记录的版本。

## 2026-12-29 悬停提示遮挡看门狗、日志限频与部署

- 实现：复用宿主 100ms `WM_TIMER` 6 看门狗（`src/tray.rs:1725-1730`），调用 `Taskbar::relift_tip_if_covered()`（`src/taskbar.rs:2076-2101`）。提示隐藏时每周期仅一次 `IsWindowVisible`，并复位 `TipGuard`；可见时用 `first_above_within(self.tip, TIP_SCAN_LIMIT)` 找上方第一个可见且相交的窗口，若不属于系统 UI 白名单则节流后 `SetWindowPos(HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` 重新置顶，不新增定时器或线程。
- 遮挡判断取舍：扫描上限设为 `TIP_SCAN_LIMIT = 64`（`src/taskbar.rs:53`），解决既有 8 层在提示落到可见 z 序第 17 位时漏检的问题；`system_ui_occluder()`（`src/taskbar.rs:1125-1144`）将 `#32768`、`tooltips_class32`、`Windows.UI.Core.CoreWindow`、`XamlExplorerHostIslandWindow`、`TopLevelWindowForOverflowXamlIsland`、`NotifyIconOverflowWindow`、`TaskListThumbnailWnd`、`TaskListOverlayWnd`、`MultitaskingViewFrame`、`ForegroundStaging`、`Shell_InputSwitchTopLevelWindow`、`Shell_LightDismissOverlay`、`DV2ControlHost` 视为合法覆盖并跳过争执；`Shell_TrayWnd` 不在白名单，被任务栏盖住仍补偿。重新置顶由 `TIP_RELIFT_INTERVAL = 1s` 节流。持续遮挡时至少间隔 1 秒可再次尝试置顶，遮挡边沿只影响日志记录（`TipGuard::observe`，`src/taskbar.rs:1546-1577`）。
- 日志限频根因与实现：首版只在遮挡边沿记日志；实测 QQMusic 的 `TXGuiFoundation`（pid 21604）周期性重新置顶，导致遮挡边沿每秒反复出现并成对产生 `activity_noted source=hover` 与 `taskbar_tip_relifted`。新增 `TIP_RELIFT_LOG_INTERVAL = 60s` 与 `TipGuard::claim_log()`（`src/taskbar.rs:57, 1579-1589`），仅在实际 `SetWindowPos` 成功且为遮挡边沿时返回 true，由宿主记录固定分类 `taskbar_tip_relifted`（不含坐标与内容）；同一提示显示周期内固定 60 秒窗限频，`hide_tip()` 复位周期状态（`src/taskbar.rs:2104-2111`）。
- 自动化验证：`cargo test --offline` 退出 0（163 通过、0 失败、1 忽略；`codex::managed::tests::warm_query_times_out_and_process_is_reaped` 忽略），新增回归测试 `system_ui_occluders_are_not_fought`（`src/taskbar.rs:2864`）与 `tip_guard_throttles_relift_and_limits_logs`（`src/taskbar.rs:2892`，覆盖 1 秒节流、遮挡边沿、显示周期复位与 60 秒日志窗）；`cargo clippy --offline --all-targets -- -D warnings` 退出 0；`CARGO_TARGET_DIR=target/tip-watchdog-release cargo build --offline --release` 成功，部署产物 783,872 字节，SHA-256 `02053AFACB8883AEBF12DF988FC19AA982BE55BF085536573AECFF79E367CAAF`。GUI z 序与置顶像素结果由下方实机验证覆盖，未用单元测试替代。
- 部署与备份：备份在 `target\backup-tip-watchdog-20261229`，含旧正式/`dist` EXE（`6215750C…9B4F44`，782,336 字节）、旧 `dist` 文档与 `SHA256SUMS.txt`、根 `PROGRESS.md`/`VALIDATION.md`，以及中间版 `89a40956…c321799`、`974F229B…CEE2B74`；初始备份 11 项校验 0 不匹配。旧 PID 22976 经宿主窗口消息正常退出（84ms、无残留）；最终 `02053A…CAAF` 同步到 `target\release\codex-taskbar.exe` 与 `dist\codex-taskbar.exe`（两者哈希一致），`dist\SHA256SUMS.txt` 已更新，`dist` 文档副本同步，`dist\LICENSE` 保留且哈希 `08F3D2B3AE617BDB8483FF3E534C1D61731D94C2E86D5A8789212196000F549E` 未变。新正式实例 PID 22252 于 11:46:12 启动，`Responding=True`，浮层可见（rect `1099,1053,1184,1075`）；`settings.json`、`accounts.json` 与暖会话开关未改。
- 实机验证方法：保留并使用正式实例 PID 22252（`target\release\codex-taskbar.exe`），由 `target\tip-watchdog-validation.ps1` 创建独立合成 topmost 紫色窗 `CodexTaskbar.ValidationOccluder`（`0xCC00CC`，覆盖工作区 `0,0-1920,1048`），不激活窗口、不移动/关闭用户窗口；普通悬停用真实光标停留并因桌面自动化持续移动光标做了回钉（46 次），看门狗阶段用宿主既有 `HOVER` 消息（`WM_APP+4`）确定性保持提示显示，用屏幕像素采样与 `EnumWindows` 可见 z 序双重确认；提示为分层半透明背景，故在提示显示前先对同一紫色遮挡窗采样 5 点像素作为基线，重抬后比较全部 5 点是否恢复。前台窗口与光标在结束时恢复。
- 实机数据（原始输出保留在 `target\validation-out.txt`）：① 初始状态 `host_hwnd=4588886 overlay_hwnd=10422916 visible=True`，`tip_hwnd=2818962 initially_visible=False rect=1099,990,1312,1049`，提示尺寸 213×59、中心 `1206,1020`；正常运行日志有 `activity_noted source=hover` 等既有分类。② 普通悬停：`hover_shown ok=True delay_ms=1467 cursor_pins=46`，两次不同阶段分别 1467ms（外部光标移动回钉 46 次）与 636ms（`cursor_pins=0`）；提示 `top_at_center=CodexTaskbar.QuotaTip first_above=none`；移出隐藏 26ms / 15ms，前台保持 `Chrome_WidgetWin_1@1967916`。③ 合成遮挡→看门狗重抬：遮挡窗 `visible=True pixel=CC00CC`，提示挡住前 5 点基线 `421642,421642,A6A09A,9B8F90,9B8F90`；`ShowAndTrack` 采样到遮挡（`first_top=CodexTaskbar.ValidationOccluder`、`first_pixel=CC00CC`、`saw_cover=True`、`cover_ms=0`、`cover_samples=2`、`other=0`）后 **`relift_ms=23`** 恢复提示；重抬后 `pixel_after=421642`、`pixel_restored=True`、`all5_restored=True`，`relift_top=CodexTaskbar.QuotaTip first_above=none`，可见顶层窗口 30 个中 `tip_rank=1`、合成窗 `synth_rank=2`，`relift_focus_unchanged=True tip_visible=True`；日志 `log_after_relift delta=1`，内容为 `1798516315 taskbar_tip_relifted`。④ 持续争抢限频：合成窗每 80ms 重推 topmost 共 `raises=17`、持续 `ms=1611`；结果 `recover_ok=True recover_ms=382 log_delta=1 still_top=CodexTaskbar.QuotaTip pixel=421642 focus_unchanged=True`，同一显示周期日志仅增 1 条。⑤ 提示隐藏：`hide ok=True hide_ms=19`；等待 1300ms 后 `tip_visible=False top_at_center=TXGuiFoundation pixel=CC00CC tip_rank=-1 synth_rank=2 visible_top_level=29 log_relift_delta=0 hidden_log_lines=`（空），确认隐藏态不重抬、不记 relift 日志。⑥ 清理与复测：销毁合成窗后 `synth_visible=False top_at_center=TXGuiFoundation pixel=FFFFFF`；二次普通悬停 `hover2_shown ok=True delay_ms=636 cursor_pins=0 tip_visible=True`，`hover2_hidden ok=True hide_ms=15`；最终 `focus_unchanged=True finally_cursor_restored=738,473 tip_visible=False overlay_visible=True`。
- 资源与日志运行状态：PID 22252 启动后约 400 秒、验证脚本结束后连续 10 次每秒点采样，10 次均相同：Working Set **13,246,464 B（12.63 MiB）**、Private Bytes **2,174,976 B（2.07 MiB）**、线程 4、`Responding=True`；验证过程中瞬时采样在 12.59–12.65 MiB / 2.03–2.25 MiB 间波动。对比上轮记录基线约 14.9 MiB / 2.2 MiB：WS 约低 2.3 MiB，Private 约低 0.13 MiB（短时点采样，不作长期结论）。日志在最后 10 秒空闲采样前后均为 772,348 字节、`taskbar_tip_relifted` 条数增量 0；历史刷屏日志保留未清理，不修改运行日志。
- 未验证与缺口：仅单显示器 1920×1080/96 DPI；Windows 10、多显示器/五档 DPI、任务栏自动隐藏、真实独占全屏/视频、真实开始菜单/通知区域/任务栏弹出层交互未测；60 秒日志限频仅由确定性单测覆盖，未进行真实 60 秒跨周期长测；QQMusic 周期性抢 topmost 为现场干扰源，未修改其他应用设置；本轮未重跑 `tools\test-rpc.ps1`、`test-recovery.ps1`、`test-interaction.ps1`、`test-tray.ps1`、`test-opencode.ps1`、`test-overlay-visibility.ps1`（避免干扰运行实例与桌面）；当前会话无子 Agent 委派工具，独立 Reviewer 未执行。未提交 Git；`settings.json`、`accounts.json`、暖会话开关未改。

## 2026-12-29 悬停提示被最大化/全屏应用遮挡修复与部署

- 根因：`src/taskbar.rs` 的 `show_tip()` 仅调用 `paint_tip()`（`UpdateLayeredWindow`）与 `ShowWindow(SW_SHOWNOACTIVATE)`，提示窗 `CodexTaskbar.QuotaTip` 创建后从未通过 `SetWindowPos` 重新置顶；既有探针实测提示窗虽带 `WS_EX_TOPMOST` 样式，却在可见 z 序中排到第 17 位，被 `Shell_TrayWnd`、最大化的 Muse 与 `WINWORD` 压住；浮层 `CodexTaskbar.QuotaOverlay` 因 `raise()` 与每帧重绘都调用 `SetWindowPos(HWND_TOPMOST)` 保持第 1 位。
- 修复：`show_tip()` 在 `paint_tip(...).is_ok()` 后调用 `SetWindowPos(self.tip, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)`（`src/taskbar.rs:1965-1978`）。不改提示位置与尺寸；`SWP_NOACTIVATE` 不抢焦点；提示窗类 `DefWindowProcW` 不投递 `RELIFT`，不会形成重绘循环。已检查普通悬停与全屏抑制态悬停共用该唯一显示路径，`hide_tip()` 为唯一隐藏路径，无其他显示提示入口。
- 自动化验证：`cargo test --offline` 退出 0（161 通过、0 失败、1 忽略）；`cargo clippy --offline --all-targets -- -D warnings` 退出 0；`cargo build --release --offline --target-dir target/hover-tip-release` 退出 0，产物 782,336 字节，SHA-256 `6215750C42C291CB7260B6807EB40E65CDC0A001710E65E6D976D50EED9B4F44`。GUI z 序难以用单元测试有效覆盖，本轮未新增回归测试，置顶与像素效果由下方实机验证覆盖。
- 正式部署：旧正式与 `dist` EXE、文档及根文档备份到 `target\backup-hover-tip-20261229`（10 项校验 0 不匹配）；旧 PID 14340 经宿主窗口 `WM_CLOSE` 正常退出（59ms、无残留）；按用户要求将同一 Release 产物 `6215750C…9B4F44` 直接同步至 `target\release` 与 `dist`（两者哈希一致；区别于 2026-12-27 部署中 `dist` 另行路径映射构建的旧 `BF683EC0…4B3E59` 与 `target\release` 旧 `19568402…AAA4A1`），`dist\SHA256SUMS.txt` 与文档副本同步（保留 `dist\LICENSE`）；新正式实例 PID 5940 启动成功（启动后 2.12s 内浮层可见），当前浮层 `IsWindowVisible=True`。
- 实机验证（正式实例，合成前景窗为独立 WinForms 进程，纯色不透明背景；未移动/关闭任何用户窗口，事后退出合成窗并恢复原前台与光标）：① 最大化窗（`zoomed=True`，矩形 `-8,-8-1928,1056`，非全屏）成为前台后浮层仍可见；鼠标停在浮层中心，提示在 **768ms** 后可见，矩形 `1099,990-1312,1049`（213×59），与最大化窗重叠 **100%**；可见 z 序 `tipZ=1`、`ovVisZ=2`、`Shell_TrayWnd=3`、合成最大化窗 `z=5`、Zotero `z=6`、WINWORD `z=7`（z0 为 Explorer 的 1×1 辅助窗，不与提示区相交），提示上方相交遮挡窗口 **0**；提示内部区域屏幕采样 209×53（11,077 像素）**16 种颜色**、命中合成纯色 0 像素、亮像素 845，确认实际绘制在屏幕上方；1.2s 后仍可见且 `tipZ=1`，前台保持合成窗（未抢焦点）；鼠标移出后 **25ms** 隐藏。② 全屏抑制路径（无边框窗 `0,0-1920,1080` 覆盖显示器）：经两次宿主 `LIFT` 同步后 **1891ms** 浮层隐藏（`taskbar_hidden reason=suppressed`）；鼠标停在原浮层锚点区域后提示在 **860ms** 后可见（同一 213×59 矩形、与全屏窗重叠 100%），`tipZ=1`、全屏窗 `z=4`、提示上方相交遮挡窗口 **0**，同为 16 色/合成色命中 0/亮像素 845；1.2s 稳定、前台未变；移出 **104ms** 隐藏；关闭合成窗并恢复前台后浮层恢复可见（`overlayVisible=True`）。合成进程均退出，原前台 Zotero 与原光标位置已恢复。新实例日志包含 `activity_noted source=hover`、`taskbar_hidden reason=suppressed`，无新增 `taskbar_relifted`/`taskbar_blank_recovered`、无暖会话日志；`settings.json`、`accounts.json` 与暖会话开关未改。
- 探针清理：已删除计划任务 `CodexTaskbarHoverProbe`、`CodexTaskbarZProbe` 与 `%TEMP%\hover-probe.ps1`、`%TEMP%\zprobe.ps1`；保留 `%LOCALAPPDATA%\CodexTaskbar\hover-probe.log`、`zprobe.log`，并清理本轮临时验证脚本。未提交 Git。
- 未验证：Windows 10、多显示器/五档 DPI、任务栏自动隐藏、真实独占全屏游戏/视频长时间运行；独立 Reviewer 代码复核（当前会话无子 Agent 委派工具）。

## 2026-12-27 全屏悬停 v2 修复与重新部署

- 根因：上一版 `hover_tick()` 额外要求 `WindowFromPoint` 命中 `Shell_TrayWnd` 或其子窗口；真实全屏应用会盖住任务栏，该命中返回全屏窗，导致抑制期间永不触发悬停。用户全屏抑制时段日志无任何悬停活动与该根因一致。
- 修复：删除 `taskbar_at_point` 门控，抑制期间只按隐藏浮层锚点判定光标；停在原额度区域 600ms 后复用自绘提示，移出即隐藏。未改布局与提示渲染逻辑。
- 验证：`cargo test --offline` 161 通过、0 失败、1 忽略；`cargo clippy --offline --all-targets -- -D warnings` 退出 0；Release 构建 782,336 字节，SHA-256 `19568402DFF71BEB3A65A5D0242BD84324C9447C642121EEE9DAD2DE24AAA4A1`。隔离验收副本（合成账户/夹具 CLI）以不透明全屏前景窗盖住任务栏验证：抑制后浮层 `IsWindowVisible=False`、命中为全屏窗；鼠标停在原额度区域时提示 `IsWindowVisible=True`，屏幕采样提示区域 16 种颜色（确认实际绘制在屏幕上方），移出隐藏；旧门控构建在同一场景提示不可见。
- 正式部署与实机确认：备份上一正式/`dist` EXE（`EB15263B…95ADE`）与 `dist` 文档到 `target\backup-fullscreen-hover-v2-premerge`（7 项校验 0 不匹配）；旧 PID 2968 正常退出（523ms、无残留）；新 EXE `19568402…AAA4A1` 同步至 `target\release`（`dist` 由并发发布准备以同源路径映射构建为 `BF683EC0…4B3E59`，`dist\SHA256SUMS.txt` 与文档副本已同步，保留 `dist\LICENSE`）；正式新实例 PID 8876 启动成功（5.30s 内主窗口/浮层可见）。在正式实例上以不透明全屏前景窗触发抑制（通过宿主既有 `LIFT` 消息完成 1.5s 持续门槛后的两次同步）：浮层 `IsWindowVisible=False`；鼠标停在原额度区域锚点后提示出现耗时 **717ms**（600ms 延时 + 100ms 看门狗/消息处理），提示窗矩形内屏幕采样 16 色确认实际绘制在屏幕上方；移出后 **47ms** 隐藏；退出全屏后浮层恢复可见，前台与光标恢复；日志含 `taskbar_hidden reason=suppressed` 与 `activity_noted source=hover`，无错误/暖会话日志，`settings.json`/`accounts.json` 未改，暖会话仍关闭。未提交 Git。
- 未验证：真实独占全屏游戏/视频长时间运行、任务栏自动隐藏滑动过程中的锚点更新、Windows 10、多显示器/五档 DPI。

## 2026-12-27 GitHub 发布准备

- Windows x64，独立构建目录，离线运行 `cargo test -- --include-ignored`。162 项中 161 项通过，独立 HKCU 测试 quoted_startup_path_round_trips_without_real_startup 报“无法打开开机启动配置”。沙箱外复测未执行。严格 Clippy 和 Release 构建通过。
- 映射用户目录和项目路径后再次构建（保留静态 CRT），按最新全屏悬停源码复测，仍仅上述注册表测试失败，其余 161 项全部通过，含暖会话超时用例。dist EXE 的 SHA-256 为 BF683EC094C148806BD5C8CEA668E834A4E89DA4C260848E2C39D4A6314B3E59。未重新部署或进行 GUI、真实账户验证。下文哈希及实测对应各自历史版本。（注：全屏悬停 v2 修复已部署到正式运行实例 `target\release`（`19568402…AAA4A1`，PID 8876）；`dist` 保持同源路径映射构建 `BF683EC0…4B3E59`，详见顶部记录。）
- 历史记录中的本地路径与委派标识已脱敏，原始采样与运行证据未随仓库提供。

## 2026-12-27 全屏隐藏浮层保留悬停详情（历史版本，要求命中任务栏）

- 行为变更：全屏等抑制生效时不再销毁 `Taskbar`，改为隐藏浮层窗口并保留布局锚点；宿主 100ms 看门狗调用 `Taskbar::hover_tick()`，仅当指针位于原额度区域且 `WindowFromPoint` 真实命中 `Shell_TrayWnd` 或其子窗口时，停留 600ms 后复用自绘提示 `CodexTaskbar.QuotaTip`；移出或任务栏不可见时隐藏提示。
- 标准验证：`cargo test --offline` 161 通过、0 失败、1 忽略（新增 6 项悬停命中/600ms 延时/移动重计时/移出重入/抑制锚点保留/普通态锚点变化不重置提示测试）；`cargo clippy --offline --all-targets -- -D warnings` 退出 0；部署前正式源码独立 Release 构建（`--target-dir target\hover-release`）退出 0，产物 782,848 字节，SHA-256 `EB15263BADF2B51F700D823CB4B6E665C0F41E670B1F6BCEF2462904570BEA72`。
- 隔离真实窗口验证（会话草稿区验收副本，仅改窗口类名与单实例名，使用合成账户与本地夹具 CLI，无网络、无凭据）：普通态悬停提示显示/移出隐藏正常；合成全屏前景窗使抑制生效后浮层 `IsWindowVisible=False`、HWND 不变，鼠标停在任务栏上原额度区域约 0.6 秒后提示可见（229×59，位于原锚点上方 4 px），日志 `activity_noted source=hover`，移出后隐藏；全屏窗盖住任务栏时正确不显示；退出全屏后浮层恢复可见。隔离 `test-tray.ps1` 5 项通过（`ExplorerRestart` 未测）；隔离 `test-interaction.ps1` 的 `NativeMenu`/`LeftClickRefresh`/`AutoRefresh60s` 均通过，`PendingRpcShutdownMs=29`；隔离 `test-overlay-visibility.ps1` 5 个用例全部 `LongestBlankMs=0`、`RESULT: Pass`（开始菜单开合、应用图标点击 UIA/坐标、任务栏空白处点击、任务栏时钟日历）。
- 独立 Reviewer（glm-5.3，delegation `已脱敏`）只读复核：有条件通过，无阻塞代码缺陷；已修正 `ARCHITECTURE.md` 旧“销毁/不保留窗口”矛盾和 `src/tray.rs` 两处注释为隐藏并保留悬停路径，修复普通态 `set_anchor` 在浮层矩形变化时错误收起提示的问题并补充测试，补跑上述 `test-overlay-visibility.ps1`。
- 正式部署与实机确认（2026-12-27 授权的部署批次）：备份旧正式/`dist` EXE（`A6DA198E…541296`）与 `dist` 文档至 `target\backup-fullscreen-hover-premerge`（7 项校验 0 不匹配）；旧 PID 14280 正常退出 26ms（退出时 1 个活动子进程已回收，残留 0）；新 EXE `EB15263B…95ADE` 同步至 `target\release` 与 `dist`，`dist\SHA256SUMS.txt` 已更新。新正式实例 PID 18532 于 UTC 04:34:02.921 启动，5.34s 内主窗口与浮层可见，首次缓存刷新于 04:34:20.381 完成（结构有效，2 个额度窗口），单实例通过（第二实例退出码 0）。在正式实例上以透明分层全屏前景窗触发抑制：约 2.99s 后浮层 `IsWindowVisible=False`、HWND 不变、命中回到 `Shell_TrayWnd`；鼠标停在原额度区域约 0.6s 后自绘提示可见（213×59，位于原区域上方），移出隐藏；退出全屏后浮层恢复可见；日志含 `taskbar_hidden reason=suppressed` 与 `activity_noted source=hover`，无错误/暖会话日志，`settings.json` 与 `accounts.json` 未改，暖会话仍关闭。部署与验收未修改其他文件、未提交 Git。
- 未验证：真实独占全屏游戏/视频长时间运行、任务栏自动隐藏滑动过程中的锚点更新、Windows 10、多显示器/五档 DPI；本轮已部署正式 EXE/dist，未提交 Git。

## 2026-12-27 收尾复核

- `cargo test --offline` 退出 101，154 通过、1 失败、1 忽略。`startup::tests::quoted_startup_path_round_trips_without_real_startup` 在 `src/startup.rs:130` 报“无法打开开机启动配置”。用例只使用 `HKCU\Software\CodexTaskbarTests`，沙箱拒绝以 `CreateSubKey` 权限打开 `HKCU\Software`，沙箱外复测申请返回 `approval request failed`。真实启动项未变更，保留原断言，待在允许创建独立测试键的环境复测。
- `cargo test --offline -- --ignored` 单独运行暖会话超时与进程回收用例，1 项通过（30.47 秒，本地模拟 CLI）。合计 155 项通过，1 项未通过。
- `cargo clippy --offline --all-targets -- -D warnings` 通过。删除根目录两份安装包后，`cargo build --release --offline --target-dir target\check-20261227` 通过（32.69 秒），构建产物仅用于验证。
- 本轮操作前，`target\release`、`dist`、`target\phase2-release\release` 下的 EXE 与 `dist\SHA256SUMS.txt` 记录均为 `A6DA198ECB646BB11B12E05F4BC37F71508BA15BD69541AB8FB68989FA541296`。运行实例 PID 14280 的路径为 `target\release\codex-taskbar.exe`。旧版备份文件哈希与 12 月 24 日记录相符。此项仅核实磁盘文件和进程路径，本轮未部署、重启或执行 GUI 验收，未同步 `dist` 文档。

## 2026-12-24 Phase 2 正式源码合并与部署准备：单账户暖会话

### 结论

正式源码已合并并更新管理文档；正式工作区 Release 候选已构建，**未替换运行中的正式 EXE、未停止 PID 3508、未修改 `dist`、未部署、未提交 Git**。暖会话默认关闭；冷启动 60 秒模式与全部安全回退保留。最终补丁、闭环/历史报告与脱敏证据归档在 `docs\phase2-warm-session\`。

### 基线核对

| 项 | 结果 |
|---|---|
| 正式工作区 | `master`，HEAD `2f2156269729b1ccdfd99ad66512d505c9b76c34`；原有 13 个未提交文件与基线快照 SHA-256 差异 0 |
| 最终补丁 | `PHASE2-diff-final.patch`，104,492 字节，SHA-256 `F4B912B38DBF5EE80259C239958F2764B1FE4CC5544D67837748EF71DBD55A6E`，`git apply --check --directory=baseline` 退出 0 |
| 已验收候选 EXE | `worktree/target/release/codex-taskbar.exe`，780,800 字节，SHA-256 `E9379CFE3D297D8342C88DDEC0EE3DFAF7D68BF1310C57F449F016E8322E9439` |
| 合并前正式 EXE | `target\release\codex-taskbar.exe`，SHA-256 `AC0C7D7ED07CB24C52CE8EF4E934DD8E3C20D8E9D2C91A0F5E71AEC9AB9EFF8D`，PID 3508 运行中 |
| 合并前 `dist\codex-taskbar.exe` | SHA-256 `7E90350E1CF6EBD1F9EBF82D52F992F12BBE7A2B5E2B51E47C6A5CD6BAAD7914`，本批未修改 |

### 合并与源码一致性

- 将最终补丁的 12 个文件（`src/accounts.rs`、`src/codex.rs`、`src/codex_managed.rs`、`src/codex_managed_tests.rs`、`src/managed.rs`、`src/managed_tests.rs`、`src/storage.rs`、`src/tray.rs`、`src/worker.rs`、`tools/managed-codex-fixture.rs`、`tools/rpc-fixture.rs`、`tools/test-interaction.ps1`）按已验收候选原样合并到正式工作区。
- 上述 12 个文件与候选逐字节 SHA-256 一致（差异 0）。其余 `src/`、`tools/`、`Cargo.toml`、`Cargo.lock`、`.cargo/config.toml` 共 20 个文件仅有 CRLF/LF 行尾差异，去行尾归一化后与候选差异 0。
- 原有未提交改动保护：合并前 13 个文件逐一哈希等于基线快照；合并仅覆盖补丁 12 文件，其中 `src/tray.rs` 为基线既有改动 + Phase2 菜单改动，其余既有文档/`dist`/`src/http.rs` 未被合并步骤覆盖。合并前完整备份在 `target\backup-phase2-premerge\`。
- 未引入额外功能或未经审查源码；暖会话配置默认 `enabled=false`；冷启动 60 秒、单账户限制、失败退避、暂停/断开/登录/退出销毁、认证失效清缓存、认证缓存元数据回退均保留。

### 正式工作区 Release 构建

- 命令：`cargo build --release --offline --target-dir target\phase2-release`（独立输出目录，避免覆盖运行中的 `target\release\codex-taskbar.exe`）。
- 结果：退出 0，29.25 秒；候选 `target\phase2-release\release\codex-taskbar.exe`，**780,800 字节**，SHA-256 `A6DA198ECB646BB11B12E05F4BC37F71508BA15BD69541AB8FB68989FA541296`。
- 与工作树已验收候选大小一致，哈希不同源于构建目录路径（工作树 vs 正式区）及非补丁文件行尾差异；源码一致性证据见上节。正式 `target\release\codex-taskbar.exe` 仍为 `AC0C7D7E…B9EFF8D`，PID 3508 仍存活。
- 按“源码与已验收候选一致则复用证据”的要求，本批未重复完整性能、GUI 与真实重登测试；复用 `phase2-warm-session/closure-evidence.json` 的 155 passed / 1 ignored、Clippy 退出 0、隔离 `test-tray`/`test-interaction`、暖会话 GUI 增量、真实同账户重登与标记稳定性证据。

### Phase 2 最终实现内容

- 单账户 Codex 暖会话：worker 独占 `WarmSlot`，指定单个托管账户复用已初始化 CLI 会话；默认关闭，仅托盘“暖会话”菜单显式启用并指定账户。
- 调度：默认/冷启动 60 秒；开启暖会话且有 60 秒活动窗口时，指定健康账户调度 30 秒；失败退避、Auth/Denied、暂停账户保持原退避；暖会话空闲 120 秒或最长 30 分钟回收；其他账户冷查询不复用暖会话。
- 安全：每次暖查询前后校验隔离目录、`account/read` owner 一致与认证缓存元数据（仅 `secrets\codex_auth.age` 的长度/mtime，不读内容）；暖 Auth 失败销毁并冷重试一次，冷重试 owner 变化进入 `auth_lost`、清缓存；取消/其他错误销毁会话不跨账户复用；登录、重新授权、换绑、断开、暂停、退出均销毁对应会话。
- 测试/工具修复：S1 在途活动按完成时刻计算周期；S2 登录尝试期间禁止重现旧暖会话；S4 指定账户失效日志使用账户簿存在性判断；S3 确认菜单构建与处理共用同一 `Menu` 快照并锁定不变量；`rpc-fixture.rs` 优先使用 `CODEX_HOME` 内配置/日志并保留旧环境变量回退；`test-interaction.ps1` 预置合规合成托管账户并保留全部原断言。

### 性能实测收益与内存取舍

- 复用已验收 9–10 分钟真实对照（Phase 1 A/B/C；非模型推理，读取额度 RPC）：暖会话 60 秒组相对冷启动 60 秒组，CLI spawn 10→1，CLI CPU 降约 95.5%，平均查询延迟降约 54%，稳态延迟降约 59%（真实 30 分钟暖会话运行：30/30 成功、1 次 spawn、0 残留）。
- 取舍：暖会话平均总 Working Set 比冷启动高约 41.9 MiB（约 65.9 MiB vs 约 24.0 MiB）；Job 峰值提交内存基本持平（约 546 MB vs 约 522 MB）。这是常驻 CLI 的取舍，不宣称降低平均内存。
- 交互窗口：60 秒活动窗口内指定账户周期为 30 秒，额度 RPC 次数约翻倍；不进行交互时保持 60 秒。未开启暖会话时行为与原 60 秒冷模式等价。
- 未重跑 30 分钟性能采样；`PERFORMANCE.md` 中 Phase 2 数据来自已验收的 scratch 真实对照，不适用于旧 dist 构建。

### Reviewer 意见与闭环状态

- 独立 Reviewer 增量复核（委派 `已脱敏`）：结论“有条件通过”，无 blocking / important 代码缺陷；唯一 important 意见 I-1 为报告把真实重登表述为已端到端验证标记路径，已在 `CLOSURE-REPORT.md` / `closure-evidence.json` 修正。
- 闭环：S1 已修复；S2 已修复；S3 锁定不变量（仅命名/注释，无行为变化）；S4 已修复。Minor 记录：同长度仅 mtime 变化用例、暖会话存在后标记不可观测的 Monitor 级用例、worker 监视器不可用时日志次数、旧脚本全局 `CODEX_HOME` 假设，均不阻塞本批。
- 未新增代码变更；正式合并沿用已验收补丁与测试证据。

### 真实重登 401 路径与合成标记验证的区别

- 真实同账户重登（用户授权，同一隔离 `CODEX_HOME`，pre-marker scratch 驱动）：暖会话下一轮 RPC 收到 401，日志 `warm_session_retired reason=auth_retry`、`warm_auth_cold_retry`，冷重试成功并恢复监控；共 3 步、退出残留子进程 0。该路径识别来自 RPC 401，不是标记预检。
- 认证标记回退（最终代码）：`WarmSession::query` RPC 前后校验 `secrets/codex_auth.age` 元数据；标记变化/缺失时销毁或禁用暖复用并冷查询。该路径由 4 项离线测试与 GUI 合成场景（标记变化 / 缺标记冷回退）验证；真实正常暖查询 2 次前后标记长度 4,523、mtime 未变、1 次暖打开、残留 0。真实重登后观察到该文件创建/修改时间与登录完成时刻一致。
- **未验证**：不同账户真实浏览器换绑；最终二进制用真实浏览器重登端到端触发标记路径；真实登出对标记的影响。若 CLI 不再更新该文件，仍由 RPC 401/owner 校验 + 30 分钟最大寿命兜底（不静默切换到新 owner）。

### 尚未验证与限制

- 不同账户真实换绑、真实登出、最终版本真实浏览器重登标记路径；`ExplorerRestart`；30 分钟性能重跑；Windows 10、多显示器、DPI/主题、睡眠唤醒等既有环境验收缺口。
- 正式部署与启动验证尚未执行；`dist` 与正式运行 EXE 仍为旧构建；正式文档 `dist` 副本待部署时同步。
- Keyring 测试条目保留未清理。

### CLI 升级兼容性复核要求

- 升级 CLI 后复核 `CODEX_HOME\secrets\codex_auth.age` 是否仍存在、是否在登录/登出/换绑时被改写或删除；复核 `account/read` owner 与认证失效分类。
- 若标记不可观测，现有代码会自动回退冷查询；不得为提升暖复用而移除此回退或放宽 owner/失败退避检查。若发现 CLI 认证存储变化导致标记不更新，应优先调整检测或禁用暖复用，并补充对应测试后再启用。

### 正式部署步骤与回滚方案（待授权）

1. 部署前再次核对候选 `target\phase2-release\release\codex-taskbar.exe` SHA-256 `A6DA198E…296`、运行实例路径/PID、`target\backup-phase2-premerge\` 备份存在。
2. 明确授权后退出正式实例（不强制终止；按正常退出），把当前 `target\release\codex-taskbar.exe`（`AC0C7D7E…B9EFF8D`）与 `dist\codex-taskbar.exe`（`7E90350E…7914`）备份到 `target\backup-phase2-premerge\`（已有副本）并复核哈希。
3. 将候选复制到 `target\release\codex-taskbar.exe` 和 `dist\codex-taskbar.exe`；同步 `dist` 文档副本（`README.md`、`VALIDATION.md`、`PERFORMANCE.md`、`THIRD_PARTY_NOTICES.md`）并更新 `dist\SHA256SUMS.txt`；核对所有哈希一致。
4. 从正式路径启动新 EXE，验证单实例、冷启动 60 秒、任务栏浮层/托盘/菜单、暖会话默认关闭、手动刷新、退出回收；不自动开启暖会话。
5. 回滚：退出新实例；恢复 `target\backup-phase2-premerge\bin\codex-taskbar.formal-target-release.exe` 到 `target\release\codex-taskbar.exe`，恢复 `codex-taskbar.dist.exe` 到 `dist`（如已替换）；如需回退源码/文档，使用 `target\backup-phase2-premerge\files\` 对应文件覆盖并核对哈希；重启旧版并验证哈希与单实例。回滚不清理用户配置/Keyring/缓存。

## 2026-12-21 HTTP 响应上限与通知图标清理修复

### 改动

- WinHTTP 响应读取抽为可注入传输边界。每次读取前比较可用字节数与 64 KiB 剩余预算，超限时在分配缓冲区前返回格式错误；读取后也校验实际长度。
- 低额度通知发送后启动 30 秒图标清理定时器。若 `SetTimer` 创建失败，立即撤销临时托盘图标；通知发送成功仍计入去重，避免重复提醒。
- 新增回归测试，覆盖超限首块与后续块、恰好达到上限、实际读取长度、传输错误、定时器创建失败和通知发送失败。

### 已验证（Windows 本机，离线）

| 项 | 命令或证据 | 结果 |
|---|---|---|
| 单元测试 | `cargo test --offline` | 129 passed / 0 failed |
| 静态检查 | `cargo clippy --offline --all-targets -- -D warnings` | 通过，无警告 |
| Release 构建 | `cargo build --offline --release`；输出目录在会话 scratch | 通过，766,464 字节；SHA-256 `7E90350E1CF6EBD1F9EBF82D52F992F12BBE7A2B5E2B51E47C6A5CD6BAAD7914` |
| `dist/codex-taskbar.exe` | 复制后 SHA-256 校验 | 766,464 字节；`7E90350E1CF6EBD1F9EBF82D52F992F12BBE7A2B5E2B51E47C6A5CD6BAAD7914`，与候选一致 |
| 当前运行实例保护 | 只读检查进程路径与文件哈希 | PID 12620 仍运行 `target\\release\\codex-taskbar.exe`；未停止或覆盖 |

### 未执行与限制

- `tools/test-tray.ps1` 与 `tools/test-interaction.ps1` 未执行：当前桌面已有同名全局单实例进程。本轮未停止该进程。
- 未实机触发真实低额度气泡，也未制造 Win32 `SetTimer` 失败；相关状态分支由新增单元测试覆盖。
- 新 Release 候选未做性能采样。OpenCode Go 真实额度与官方控制台比对仍未完成。

## 2026-12-14 通知图标改为按需临时注册（批次 F 修订）

问题：批次 F 部署后，真实配置 `notifications=true` 导致托盘图标常驻隐藏区。气泡必须经由已注册图标发送（`Shell_NotifyIconW(NIM_MODIFY + NIF_INFO)`），原实现因此在开启提醒时保留常驻图标。用户反馈不希望隐藏区出现图标，同时要求保留低额度提醒。

### 改动

- `tray_needed` 第三参数由 `notifications` 改为 `notice_icon`：开启提醒不再导致常驻图标。
- 新增 `State.notice_icon`：仅在真正要发一条提醒时置真，`update()` 据此按需注册图标。
- `notify()` 去掉「未注册图标直接返回」的前置判断；改为发送前临时注册，发送成功后启动 `NOTICE_ICON_TIMER`（30 秒），到时清除 `notice_icon` 并由 `update()` 撤销图标；发送失败则立即撤销。
- `save_settings` 在关闭提醒时立即清除 `notice_icon`，不等定时器。
- 浮层创建失败或没有可显示内容时仍保留常驻入口图标，不受本改动影响。

### 已验证

| 项 | 方式 | 结果 |
|---|---|---|
| 单元测试 | `cargo test --offline` | 121 passed / 0 failed |
| 静态检查 | `cargo clippy --all-targets --offline -- -D warnings` | 通过，无警告 |
| 候选 Release | `cargo build --release --offline --target-dir target/candidate` | 766,464 字节，SHA-256 `AC0C7D7ED07CB24C52CE8EF4E934DD8E3C20D8E9D2C91A0F5E71AEC9AB9EFF8D` |
| 托盘回归 | `tools/test-tray.ps1 -Exe <候选>` | `NoContentTrayEntry`、`OverlayFailureTrayFallback`、`Registration`、`SingleInstance`、`ExitCleanup` 全部 Pass |
| 正式部署 | 备份 `BDF672FF…` → 替换 → 启动 | 旧版备份位于 `%USERPROFILE%\CodexTaskbar-Backup\20261214-203640\codex-taskbar-BDF672FF.exe`；PID 13128，部署哈希 `AC0C7D7E…B9EFF8D` 与候选一致 |
| **提醒开启且无图标** | 真实配置 `notifications=true`，连续 4 次 `Shell_NotifyIconGetRect` | `tray_icon_present=False`，稳定 |
| 浮层 | `FindWindow` + `GetWindowRect` | 可见，182×22（两个托管账户渲染） |
| 真实账户配置 | `accounts.json` LastWriteTime | 19:21:52，未被改写 |
| 资源 | 运行 60 秒 | 工作集 11.44 MiB、私有内存 1.80 MiB、句柄 157 |

### 行为说明

提醒**真正触发时**（5h 剩余 ≤20% 或 ≤10%），托盘图标会临时出现约 30 秒后自动撤销——这是 Win32 气泡通知的物理前提，无法在不注册图标的情况下发出气泡。额度健康时隐藏区不会有任何图标。

### 配置变更说明

验证时发现 `settings.json` 在 20:31:33 被改为 `notifications=false`（早于本次部署），与用户「不取消低额度提醒」的要求不符。已按要求恢复为 `true`（20:37:44），仅改该字段，其余配置未动。

### 未验证

提醒真正触发时的临时图标出现与 30 秒后撤销未实机验证（当前额度约 92–94%，不会触发低额度阈值）；气泡显示时长与撤销时机是否匹配未验证。

## 2026-12-14 入口兜底与通知安全（批次 F）：无内容入口、通知越界与去重、管理界面提示、调度冗余

范围：代码、离线验证与隔离实机验证。基线 commit `a3e1109`；未连接真实账户、未替换正式 EXE、未修改真实账户目录与凭据、未提交。正式 EXE `target\release\codex-taskbar.exe` 哈希全程未变；实机验证期间按授权优雅停止并恢复了正式实例（原 PID 12860，恢复后 PID 1564）。

### 改动

- 无内容时的操作入口：`taskbar_sync` 在函数开头用同一份 `data`/`accounts` 计算 `no_content`，边沿变化时显式调用 `update()`；`update()` 的图标注册条件由单一 `tray_fallback` 扩展为 `tray_needed(fallback, no_content, notifications)`。全屏、自动隐藏等暂时性抑制不参与 `no_content`，图标不会随抑制闪现。
- 通知标题越界：新增 `bounded_utf16(text, capacity)`，按 UTF-16 容量截断并保留结尾空字符，末尾若为孤立高代理则退一位；标题与正文统一走该入口，消除 `panic = "abort"` 下的切片越界。
- 通知去重与发送：去重状态由全局单份 `notice_period`/`notice_mask` 改为按账户的 `BTreeMap<AccountId, (Option<i64>, u8)>`；新增纯函数 `notice_step` 判定 `Reset`/`Duplicate`/`Send`；未注册托盘图标时不评估也不置位；仅在 `Shell_NotifyIconW` 返回成功后才记录已提醒，失败下一轮重试。
- 托盘注册状态真实性：`update()` 在 `Shell_NotifyIconW` 失败时执行 `NIM_DELETE` 并回滚 `registered`/`icon`/`signature`，避免通知门控依据失真标志。
- 提醒开关联动：`NOTIFICATIONS` 菜单项保存成功后显式调用 `update()`，使图标注册状态即时跟随开关。
- 菜单说明：`monitor` 不可用时追加灰化条目「账户存储不可用，无法管理账户」，避免兜底菜单看起来是死路。
- 管理界面提示：`Ui` 新增 `error` 字段，`notice_text(error, background)` 让用户动作失败原因优先于后台提示；`report` 记录结果并在后续整窗刷新中保留；切换账户与取消连接时清除。新增 `idle_text(has_accounts)` 区分「尚未连接任何托管账户」与「请先选择一个账户」。
- 零选显示名称：`account_block` 名称条件由 `!settings.compact` 改为 `!settings.compact || account.windows.is_empty()`；有选中窗口时简洁模式仍只显示数值。
- 调度冗余：移除每轮第二次 `apply_activation`；到点判断改用刷新后重新捕获的 `due`；第二次 `publish` 由 `fetched` 门控，轮首即时发布保留。
- 死代码清理：`Server::start_with_wake` 删除，`Server::start` 直调 `start_configured(None, None, None)`；`--probe`、旧配置与旧磁盘记录、凭据目录、账户归属核验、历史缓存路径均未改动。

### 已验证（本机，离线）

| 项 | 命令/方式 | 结果 |
|---|---|---|
| 单元/集成测试 | `cargo test --offline` | 121 passed / 0 failed（基线 113，新增 8 项） |
| 静态检查 | `cargo clippy --all-targets --offline -- -D warnings` | 通过，exit 0，无警告 |
| 候选 Release 构建 | `cargo build --release --offline --target-dir target/candidate` | 通过，765,952 字节，SHA-256 `BDF672FF3E8568DDE2874436B11C3B07C0B7C980FE016A26F0EA52842E714F90` |
| 正式 EXE 未被触碰 | 构建前后 `Get-FileHash target\release\codex-taskbar.exe` | 一致，`5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E` |
| 新增断言 | `tray.rs`、`account_ui.rs`、`worker.rs`、`taskbar.rs` | 通知文本容量与代理对、通知去重按周期与阈值、按账户隔离、托盘图标注册谓词、动作错误优先、未选中与无账户文案、零选简洁模式显示名称、有选简洁模式不含名称、手动刷新需用刷新后时钟 |
| 架构复核 | architect 子 Agent 只读复核（委派 `已脱敏`） | 确认 6 条根因全部成立；补充 3 项遗漏（`update()` 失败不回滚注册状态、`monitor` 不可用时菜单仍为死路、回归脚本断言需同步），已全部纳入本批 |
| 独立审查 | reviewer 子 Agent 审查实际差异（委派 `已脱敏`） | 结论「有条件通过」：代码层面无必须修复项；唯一条件（`tools/test-tray.ps1` 场景一实机补跑）已于同日完成并通过，见下方实机验证 |

### 已验证：实机（2026-12-14，批次 F）

环境：Windows 11，隔离数据目录 `target\tray-fixture`（无托管账户、OpenCode 关闭）与离线 RPC 夹具；使用候选 EXE `target\candidate\release\codex-taskbar.exe`，未覆盖正式 EXE。

| 项 | 方式 | 结果 |
|---|---|---|
| 无内容时有操作入口 | `tools/test-tray.ps1 -Exe <候选>` 场景一 | `NoContentTrayEntry: Pass`：托盘图标注册成功（`Shell_NotifyIconGetRect` 可取），浮层窗口不可见 |
| 浮层创建失败兜底 | 同脚本场景二（`CODEX_TASKBAR_FORCE_OVERLAY_FAILURE=1`） | `OverlayFailureTrayFallback: Pass`：托盘图标注册、无浮层窗口、日志含 `taskbar_attach_failed fallback=tray` |
| 托盘注册与退出清理 | 同脚本 | `Registration: Pass`、`ExitCleanup: Pass`：退出后无残留图标 |
| 单实例保护 | 同脚本 `Assert-SingleInstance` | `SingleInstance: Pass`：第二实例自行退出 |
| 正式实例停止与恢复 | `PostMessage(WM_CLOSE)` → 等待退出 → 重新启动原 EXE | 原 PID 12860 干净退出、宿主窗口消失；恢复后 PID 1564 运行，EXE 哈希仍为 `5C849FFE…B53149E` |

脚本整体退出码 0。**未启用 `-RestartExplorer`**（该选项会重启 Explorer，按项目规则需先确认桌面工作已保存），故 Explorer 重启恢复未覆盖。

### 已验证：正式部署（2026-12-14，批次 F）

经用户授权后执行：备份 → 优雅停止 → 替换 → 启动，全程未触碰真实账户配置与凭据。

| 项 | 方式 | 结果 |
|---|---|---|
| 旧版备份 | 停止后复制 `target\release\codex-taskbar.exe` | `%USERPROFILE%\CodexTaskbar-Backup\20261214-202036\codex-taskbar-5C849FFE.exe`，SHA-256 与原文件一致 |
| 停止正式实例 | `PostMessage(WM_CLOSE)` → 等待退出 | PID 1564 干净退出 |
| 替换 | 复制已实测候选到 `target\release` | 部署后哈希 `BDF672FF3E8568DDE2874436B11C3B07C0B7C980FE016A26F0EA52842E714F90`，与 `test-tray.ps1` 实测的候选字节一致 |
| 启动 | `Start-Process` | PID 18932，宿主窗口创建 |
| 浮层 | `FindWindow` + `GetWindowRect` | 可见；启动 16 秒 150×22，137 秒 182×22（两个托管账户核验后渲染） |
| 单实例 | 再启动一次同 EXE | 第二实例自行退出，进程数保持 1 |
| 托盘图标 | `Shell_NotifyIconGetRect` | 存在。真实配置 `notifications=true`，按新逻辑开启提醒必须保留图标作为通知发送通道——预期行为 |
| 真实账户配置 | `accounts.json` LastWriteTime | 19:21:52，早于部署 20:20:36，**未被改写** |
| 采集 | `account-cache\` | 两个托管账户缓存分别于 20:22:08、20:23:03 写入；日志自启动后无失败条目 |
| 资源 | 运行 137 秒 | 工作集 17.09 MiB、私有内存 2.44 MiB、句柄 221、线程 3；无残留子进程 |

未目视核对浮层内容与通知气泡；托盘菜单实际点击未验证。


### 内存测量与结论（批次 F 第三批）

范围：**只测量，未做任何性能改造**。测量对象为正在运行的正式实例（PID 1564，旧版 `5C849FFE…`）；看门狗与账户快照构建逻辑在新旧版本中一致，结论对候选版本同样适用。

#### 峰值来源：外部 CLI

被动采样 150 秒（240 次，未手动刷新），按进程名拆分后代进程：

| 进程 | 私有内存峰值 | 工作集峰值 | 句柄峰值 |
|---|---:|---:|---:|
| `codex` | 约 519 MiB | 约 533 MiB | 395 |
| `conhost` | 约 1.2 MiB | 约 7 MiB | 99 |

结论：峰值完全在外部 Codex CLI 进程内部。削减托盘程序自身分配**无法**降低它；把 CLI 改为常驻也不在授权范围内。

#### 空闲开销：看门狗读屏自检

隔离微基准（临时工具，与 `src/taskbar.rs` 的 `displayed_blank` 同构：建 DC、建 DIB、BitBlt、全量扫描、释放）：

| 尺寸 | 单次耗时 |
|---|---:|
| 116×22 | 6.4301 ms |
| 400×22 | 6.4547 ms |
| 800×22 | 6.4575 ms |
| 1600×40 | 6.4483 ms |

开销几乎不随尺寸变化，说明成本在固定部分（`GetDC`／`CreateCompatibleDC`／`CreateDIBSection`／`BitBlt` 建立与释放），不在像素扫描。若按 100 ms 周期满速运行，约占单核 6.4%。

实际运行测量（91 秒，819 个 100 ms 窗口，浮层在 **819/819 全部可见**）：

| 指标 | 结果 |
|---|---:|
| 进程总 CPU | 265.6 ms，占单核 0.295% |
| 单窗口平均 CPU | 0.324 ms |
| CPU ≥ 3 ms 的窗口 | 17 / 819 |
| 单窗口最大 CPU | 15.6 ms |

按满速读屏推算应约为 6.4% 单核，实测仅 0.295%，相差约 20 倍；CPU ≥ 3 ms 的窗口每秒不足 0.2 个。结论：**读屏自检在实测环境中并未按 10 Hz 运行**——`is_blank()` 在 `covered_above()` 判定有窗口遮挡时直接返回，不进入读屏。

#### 资源稳定性

120 秒、1427 次采样（70 ms 间隔）：私有内存 1.84–2.86 MiB、工作集 11.9–16.3 MiB、句柄 155–202、线程 2–8；GDI 对象 10 秒内 319 次采样中 316 次为 11、3 次为 14，USER 对象 10–21。**未见持续增长，DIB 创建与释放未造成 GDI 泄漏。**

#### 账户快照重复构建

每轮 UPDATE 仍构建 3 次（`taskbar_sync`、`update`、`notify` 各一次）。按调度频率推算：2 个托管账户、60 秒周期 → 约每 30 秒一轮，91 秒窗口内约 9 次构建。**未单独隔离单次构建耗时**；即便按单次 1 ms 计，也只占该窗口 265 ms 总量的约 3%。

#### 结论与决定

按批次方案「只有 CPU、私有内存或 GDI 开销有实测改善，且浮层空白恢复没有变慢，才保留改动」：

- **不调整看门狗周期**。实测环境中读屏几乎不触发（0.295% 单核），而空白恢复正是浮层不长期空白的关键；缩短或延长周期只会用当前可忽略的成本换取更慢的空白恢复。
- **不做任何内存改造**。主程序私有内存 1.84–2.86 MiB 已接近下限；峰值在外部 CLI，不在本程序可控范围。
- **记录潜在最坏情况**：若浮层可见且上方无任何遮挡窗口，读屏自检按 10 Hz 满速运行约需单核 6.4%。当前环境未观察到该状态；若后续在多屏、高 DPI 或不同任务栏布局下出现，可优先考虑降低读屏频率而非缩小检测矩形（成本与尺寸无关）。
- **未改动任何代码**，无需回滚。
### 未验证

- 气泡通知真实弹出、`NIIF_RESPECT_QUIET_TIME` 生效、128 字符名称截断后的视觉表现：仅单测覆盖缓冲区与代理对，未实机目视。
- Explorer 重启后图标恢复（`TaskbarCreated` → 定时器 4 重试链）：本轮未执行。
- 无内容常驻图标的真实点击与右键菜单（含「账户存储不可用」灰化项）、GDI 实测宽度下简洁模式零选与 `+N` 折叠表现、真实多账户同重置时刻的去重互不干扰：均未实机验证。
- 内存：测量已完成，结论见下方「内存测量与结论（批次 F 第三批）」；本批未做任何性能改造。

### 已知限制

- 提醒仍只跟随首个可见托管账户的 5h（与主图标同一账户口径），多可见账户时其余账户无低额度提醒。
- 操作失败提示在用户下一次动作或切换账户前持续显示，不会自动衰减。
- 本节记录的是当时的通知实现；后续 2026-12-14 批次 F 修订已改为仅在发送低额度通知时临时注册托盘图标，见本文件开头的最新记录。
- `resets_at` 由 `None` 变为具体时刻时会重置该账户去重记录，极小概率多提醒一次。

## 2026-12-14 托管默认显示（批次 E）：旧槽停用与 5h/周窗口选择

范围：仅代码与离线验证。基线 commit `0df81a1`；未连接真实账户、未替换正式 EXE、未修改真实账户目录与凭据、未提交。

### 改动

- 旧默认 Codex 平台槽停用：worker 不再构造 `CodexProvider` 槽，每轮先执行托管 `Monitor::step()`，再处理可选平台槽（OpenCode）与事件等待；托管账户仍须在本进程重新核验归属后才展示，未引入跨进程账户指纹。
- 旧槽入口清理：`Monitor::accounts()` 只返回托管账户（账户管理窗口与托盘账户组不再出现默认槽）；空 `Views` 不再伪造 `GPT` 平台块；单平台 tooltip 标题由固定 `Codex Usage` 改为“<平台> 额度”。
- 文档保留：`accounts.json` 中 `legacy_codex` 记录、默认认证与 `codex-accounts` 凭据目录未读写改动；仅运行时不再调度。
- 死代码清理：`CodexProvider`、`Server::drain_notifications`/`Server::notified`、`storage::Cache`（旧 `cache.json` 格式）及相关测试随之删除，无生产读写路径。
- 额度窗口选择：`Presentation.windows` 接入 `Monitor::set_windows`（只接受 `five_hour`/`weekly`、去重、最多 2 项）与账户管理窗口“显示 5 小时”“显示本周”复选框；新建托管账户默认 `five_hour`；旧空列表运行态兼容 `five_hour`；显式全不选持久化为 `none` 标记，运行时解析为空集合。
- 任务栏渲染：账户块按选择渲染 `5h xx%` 与 `周 xx%`，简洁模式只绘制数值；零选择只绘制图标与名称；缩名与 `+N` 折叠规则不变。
- 托盘兜底与提醒：兜底图标、tooltip 与额度提醒改读首个托管账户的 5h，未知额度仍为 `--` 且不误报。

### 已验证（本机，离线）

| 项 | 命令/方式 | 结果 |
|---|---|---|
| 静态检查 | `cargo clippy --all-targets --offline -- -D warnings` | 通过，exit 0，无警告 |
| 单元/集成测试 | `cargo test --offline` | 113 passed / 0 failed |
| Release 构建 | `cargo build --release --offline`（`CARGO_TARGET_DIR` 指向会话临时目录） | 通过，762,368 字节，SHA-256 `A2D4ED511BC12380E919596264FF4ADCD7F4C0FD2D535169058BB90C098D3272`（此前候选 `23060BBF…`、`1B0AC5CF…` 分别因复选框遮挡修复与手动刷新修复而废弃） |
| 新增/改写断言 | `taskbar.rs`、`tray.rs`、`managed_tests.rs` | 覆盖双选渲染、零选择仅图标与名称、旧槽不出现在管理列表、空视图无 GPT 占位、托盘兜底与 tooltip 托管优先、`none` 标记与空列表语义区分、手动刷新只提前健康账户 |
| 独立只读复核 | architect 子 Agent 审视工作区源码（非 diff 快照） | 结论「有条件通过」：报出 1 项行为回归（手动刷新不刷新托管账户）、2 处文档不一致，已全部修复；另报 5 项可选优化与 7 项已知限制，按批次规划未全部处理 |

说明：本轮计划原定只执行 Clippy 与 Release 构建；因测试契约（旧槽可见性、占位块、tooltip 标题）随功能变化，额外执行了 `cargo test`，以免留下已知失败断言。复核后新增 `Monitor::refresh` 与 `Control::refresh` 联动、收紧 `presentation_windows` 对混合标记的处理，并再次复跑 Clippy/测试/Release。

### 已验证：实机（2026-12-14，批次 E）

环境：Windows 11 家庭版 26200，1920×1080，96 DPI，单显示器。隔离验证使用 `%PI_SCRATCH_DIR%\e-live`（批次 D 数据副本：1 个旧默认槽 + 11 个托管账户，`accounts.json` 的 `windows` 全部为空）与本地夹具 CLI；真实验证使用真实 `%LOCALAPPDATA%\CodexTaskbar`（1 个旧默认槽 + 2 个托管账户），全程未点击保存真实数据。

| 项 | 方式 | 结果 |
|---|---|---|
| 旧默认槽不再出现在管理界面 | 右键浮层 → 账户管理 → 读列表行 | 隔离目录 11 行（此前批次 D 为 12 行，含默认槽 `Codex`）；真实目录 2 行，均为托管账户 |
| 旧空 `windows` 运行态兼容 5h | 选中账户读复选框 | `显示 5 小时=1`、`显示本周=0`，磁盘 `windows` 仍为空（未改写） |
| 勾选写入与磁盘语义 | 依次点击两个复选框 | 磁盘依次变为 `[none]` → `[weekly]` → `[five_hour\|weekly]`；复选框 `1,0` → `0,1` → `1,1` |
| 渲染随选择变化 | 截浮层区域统计像素（1261/1192/1245 px 宽） | 绿色数值像素 2100 → 2328 → 2533 单调增加；零选择时不再绘制百分比数值（仅图标与名称） |
| 重启持久化 | 关闭再启动 | 磁盘保持 `[five_hour\|weekly]`，重启后两框仍为 `1,1` |
| 托管首显 | 启动到浮层出现并收敛 | 隔离目录 234 ms 出现、470 ms 内收敛为完整双选内容；真实目录 5161 ms 出现首帧（本机 CLI 冷启动），额度就绪约 47 秒后两账户转“监控中” |
| 真实额度 | 正式部署后采样两轮 | 账户 `主` 5h 94% / 周 84%，账户 `1` 5h 92% / 周 78%，浮层 100→116 px；第二账户由下一轮采集补齐 |
| 真实数据未被改写 | 前后 `accounts.json` SHA-256 | 一致（隔离目录与真实目录各自校验）；未改动认证与凭据目录 |
| 单实例 | 再次启动同 EXE | 第二实例在 8 秒内退出，进程数保持 1 |
| 正式部署 | 备份 → 重建 `target\release` → 启动 | 旧版 `802AB85B…B8F40`（766,464 字节）已备份至 `%USERPROFILE%\CodexTaskbar-Backup\20261214-191041\codex-taskbar-802AB85B.exe`；新版 762,368 字节、SHA-256 `5C849FFEE869DD63907B109D396D8B3ACD4F25BD44BEF6632D0212310B53149E` |

注意：`target\release` 重建的字节与临时目录构建（`A2D4ED51…`）不同、大小相同，属构建路径导致的不可复现差异；正式部署以 `5C849FFE…` 为准。

### 仍未验证（不能视为通过）

- 托盘兜底图标与通知（需强制浮层失败才能触发；本轮未触发）。
- 双选账户块与既有 `+N` 折叠同时出现时的实机布局（隔离目录 11 账户已触发折叠，但未逐像素核对双选块的 `+N` 位置）。
- 重启后托管首显的**改善幅度**没有与旧版做同环境对照计时，只能说本轮实测值如上。
- 账户管理窗口在 125% / 150% / 200% DPI 下的控件排版（窗口高度由 410 增至 450）。
- 真实旧 `accounts.json` 的完整迁移流程只覆盖“读取 + 运行态兼容”，未覆盖“用户首次保存后磁盘值变化”的真实路径（隔离目录已覆盖保存与重启）。


## 2026-11-29 ~ 12-01 修复：点击任务栏/开面板后额度浮层整块消失数秒

环境：Windows 11 家庭版 26200，1920×1080，96 DPI，单显示器；`taskbar.mode=taskbar`、`font_size=12`、`background_alpha=0`、`compact=true`、`colors=true`；`dist\codex-taskbar.exe` 未替换（只在 `target\release` 验证）。

### 现象与根因（两轮实测取证）

- 现象：点击任务栏空白处、打开「隐藏的图标」面板、点开始按钮或启动普通软件后，任务栏中间的额度浮层整块不见，几秒后自行恢复；`log.txt` 期间没有任何 `taskbar_hidden` 记录，说明窗口既没隐藏也没销毁。
- 取证手段：`GetWindowRect` + 屏幕像素颜色计数（BitBlt + GetDIBits，80~300 ms 采样）+ 顶层窗口 z 序 dump + `SendMessageTimeout(WM_NULL)` 响应性探测。
- 第一轮：消失时浮层 `IsWindowVisible=1`、尺寸不变，窗口矩形内只剩 1 种颜色，z 序 dump 为 `above: Shell_TrayWnd/explorer`，浮层自身仍 `WS_EX_TOPMOST` —— Shell 把任务栏提到 topmost 组顶，把 owner 为任务栏的浮层盖住。
- 第二轮（只置顶、不重绘的中间版本）：消失时 `above=[]`（没有窗口压在上面），`GW_HWNDPREV` 链只有隐藏的 ForegroundStaging/IME 辅助窗口，宿主 `hostPing` 全程 0 ms（UI 线程没卡）。即点击引起 z 序变化后 DWM 丢弃了分层窗口表面，**只有重新 `UpdateLayeredWindow` 才恢复，单靠改 z 序不行**。
- 恢复来源：`REPAINT_AFTER`（5 秒）心跳里的重绘，所以表现为「几秒后恢复」。实测空白 4.1 / 4.2 / 3.7 / 3.3 / 3.3 秒；另一次因 CLI 查询超时叠加达 26 秒。

### 修复

- `tray`：`SetWinEventHook(EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT)` 回调只 `PostMessage` 给宿主窗口；宿主收到后先 `Taskbar::invalidate()`（清 `painted_at`）再走一次 `taskbar_sync()`，即"重新置顶 + 立刻补一帧"，不再等 5 秒心跳。退出时 `UnhookWinEvent`。事件驱动，不新增轮询定时器。
- `taskbar`：新增 `Taskbar::invalidate()`。中间版本尝试过的 `lift_if_covered()`（只 `SetWindowPos` 不重绘）已删除——它修不掉表面丢失，只会让空白持续到下一次心跳。
- `Cargo.toml`：windows-sys 增加 `Win32_UI_Accessibility` feature（同一 crate，无新增依赖，`Cargo.lock` 未变）。

### 已验证

| 项 | 方式 | 结果 |
|---|---|---|
| 修复前基线 | 合成点击任务栏空白处 (1400,1064) | 点击后首次采样即 `colors=1`、`above=[Shell_TrayWnd/explorer]`；约 1 秒后回到 57 色 |
| 中间版本（只置顶） | 点击后 200~250 ms 采样 | 仍 `colors=1` 持续 3.3 秒，`hostPing=0 ms`、`above=[]`，证明是表面丢失而非遮挡或被卡 |
| 最终版本点击 | 连点空白带 (1200/1250/1300/1350/1450/1500, y=1064) 各 5 次 | 全程无 `colors<=2` 采样，内容保持展示 |
| 隐藏图标面板 | 合成点击溢出箭头 (1655,1064) | 无空白帧 |
| 开始菜单 | 合成 Win 键打开与关闭 | 无空白帧 |
| 启动软件 | `Start-Process notepad` 后 14 秒采样 | 无空白帧 |
| 标准验证 | 见下 | 通过 |

标准验证（最终版 606,208 字节）：`cargo test` 76 项通过（新增 `invalidate_forces_next_repaint`）、`cargo clippy --all-targets -- -D warnings` 通过、`cargo build --release` 通过；`tools\test-interaction.ps1` 三项全 Pass（`PendingRpcShutdownMs` 7 ms）、`tools\test-recovery.ps1` 两项 Pass。

### 未验证 / 已知问题

- 未做真实鼠标复验：本轮用合成点击 + 像素/z 序采样，需用户按平时习惯点几次目视确认。
- 未验证 Explorer 重启（任务栏重建）、多显示器、五档 DPI。
- `tools\test-tray.ps1` 仍按「托盘图标常驻」断言，与 2026-11-27「浮层正常时不注册托盘图标」的设计冲突，运行时报 `Tray registration failed`；与本次改动无关，本轮未改脚本。

### 追加：自检自愈 + 可见性回归（2026-12-01）

- 自检：`taskbar::displayed_blank()` 在本轮重绘前读回浮层矩形像素，`covered_above()` 先排除任务栏弹出层等合法遮挡；命中"只剩一种颜色且上方无窗口"则记 `taskbar_blank_recovered`（每轮最多一次）。
- 覆盖"前台不变"的 z 序变化：浮层窗口过程新增 `WM_WINDOWPOSCHANGED` → 投递 `taskbar::RELIFT`，宿主用 `Taskbar::needs_repaint()`（200 ms 节流）判断后补帧；该路径原先只能等 5 秒心跳。
- 新增回归脚本 `tools\test-overlay-visibility.ps1`：点任务栏空白处、开关开始菜单、点任务栏时钟，各采样 3 秒（100 ms 间隔），最长连续空白 > 500 ms 判 Fail；只做界面操作，不改设置、不联网、不重启 Explorer、不结束运行中的程序。已写入 `AGENTS.md` 标准验证流程。
- 实测（2026-12-01，Release 607,232 字节）：三例均 `LongestBlankMs=0`、`MinColors=43~44`、`RESULT: Pass`；`cargo test` 77 项（新增 `repaint_request_is_throttled_after_paint`）、Clippy 通过；`test-interaction`（三项 Pass、退出 10 ms）、`test-recovery`（两项 Pass）通过；运行 6 分钟日志中 `taskbar_blank_recovered` 计数为 0，未出现遮挡误报。
- 判定阈值 500 ms 依据既有实测校准（修复前空白采样 `colors=1` 持续 3.3~4.2 秒），未在旧版本上复跑该脚本验证其会 Fail。

### 追加：点击任务栏应用图标时浮层闪没（2026-12-08）

- 现象：点任务栏上的应用图标，浮层跟着一起消失又出现。
- 取证（100 ms 采样，只读）：点击任务栏按钮时 `SHQueryUserNotificationState` 在 `QUNS_RUNNING_D3D_FULL_SCREEN`(2) 与 `QUNS_ACCEPTS_NOTIFICATIONS`(5) 之间反复闪现，每段 0.3~1.4 秒，期间前台窗口为 `Shell_TrayWnd`、`autohide=False`、`tbVis=True`；`suppressed()` 单独采信 quns=2，于是每段闪现都销毁再重建浮层。日志侧 `taskbar_hidden reason=suppressed` 累计 516 条，远超真实全屏使用次数。
- 修复：`suppressed()` 中 `QUNS_RUNNING_D3D_FULL_SCREEN` 必须再用 `fullscreen_foreground()`（前台窗口铺满显示器）佐证——任务栏缩略图与切换动画同样走 D3D 合成；`QUNS_PRESENTATION_MODE` 保留直接采信。抑制另加 `SUPPRESS_DWELL = 1500 ms` 连续成立门槛（`dwell_elapsed()`），自动隐藏滑出等抖动不再触发销毁。
- 回归脚本：新增"任务栏应用图标点击"用例（点 `MSTaskSwWClass` 区域 4 个位置）；同时把任务栏窗口识别从 `GetWindow` 逐层遍历改为 `EnumChildWindows` 平铺枚举（Win11 任务栏是嵌套 XAML，原写法会落空，导致空白带退化成 0-1920、点到按钮区外）。
- 实测（2026-12-08，Release 607,744 字节）：连点 6 个按钮位置 `taskbar_hidden` 增量 0、浮层 hwnd 不变；8 次点击 + 3 轮 × 8 次点击逐样本采样（60 ms）无 `ABSENT`；`test-overlay-visibility` 连续 5 轮 × 4 用例全部 `LongestBlankMs=0`、`RESULT: Pass`（空白带 318-1705）；`cargo test` 78 项、Clippy、Release 通过；`test-interaction` 三项 Pass（退出 10 ms）；`test-recovery` 两项 Pass。
- `test-recovery` 的注意点：若鼠标停在浮层上再启动测试，浮层左键会被当作"立即刷新"多测一次查询，脚本报 `Unexpected early retry` / `Unexpected retry count`；把鼠标移离任务栏后稳定通过，非代码回归。
- 未验证：Windows 10、真实全屏游戏/网页全屏视频下抑制是否仍及时（quns 判定收紧后改由前台窗口几何决定）、多显示器与五档 DPI。

### 追加：点应用图标仍闪（看门狗自愈，2026-12-08 第二轮）

- 现象：抑制门槛上线后点任务栏应用图标（PI-Desktop）仍会闪。
- 取证（30 ms 采样，逐样本记录颜色数与上方窗口）：`VIS|1|19920`（只剩 1 色 = 空白）与 `fg=Shell_TrayWnd` 成对出现，7 次空白累计 332 ms，最长约 1.5 s；浮层 hwnd 全程不变、`taskbar_hidden` 不增长——不是被销毁，而是 Shell 在前台切换瞬间把任务栏提到 topmost 组顶再一次压住浮层。原有前台事件钩子会补帧，但补帧发生在 Shell 重新置顶之前，随后又被压住，只能等 5 秒心跳。
- 修复：新增 100 ms 看门狗定时器（`OVERLAY_WATCH_MS`），每轮判断两种情况并就地修复：`covered_by_taskbar()`（正上方第一个相交可见窗口就是 `Shell_TrayWnd`）→ `raise()` 重新置顶并补帧；`is_blank()`（未遮挡但整行只剩一种颜色）→ 补帧。分别记 `taskbar_relifted` / `taskbar_blank_recovered`。任务栏弹出层、开始菜单等其它窗口在上时不动作，避免把浮层压到它们的弹层之上。
- 实测（2026-12-08，Release 608,256 字节）：同一 UIA 确定性用例每轮 6 次点击，修复前 `blankTotalMs=3050 worstBlankMs=2055`，修复后 3 轮为 `173/96`、`91/91`、`176/91`（ms，空白时长上界即看门狗周期）；日志 `taskbar_relifted` 累计 3 次，`taskbar_hidden` 保持 516 不增长。
- 资源：60 秒采样，平均 CPU 0.23%（单核百分比），Working Set 平均 10.19 MiB（最小 10.17 / 最大 10.21），相对 P5 基线 9.68 MiB 增加约 0.5 MiB。
- 回归脚本：新增"任务栏应用图标点击（UIA）"用例（用 UIA 定位"正在运行窗口"的按钮并点击 4 次），原坐标法用例改名"（坐标）"保留；5 个用例连续运行 `LongestBlankMs=0`、`RESULT: Pass`。
- 未验证：Windows 10、真实全屏游戏/网页全屏视频、多显示器与五档 DPI；看门狗长期运行（数小时）的 GDI 句柄增长未采样。

## 2026-11-27 P5-V：任务栏浮层实机验收

环境：Windows 11 家庭版 26200.9550，1920×1080，96 DPI，单显示器；Git 基线 `a898388`；EXE 603,136 字节（自绘提示最终构建 606,208）；`taskbar.mode=both`（除模式用例）。

### 已验证（本轮实机）

| 项 | 方式 | 结果 |
|---|---|---|
| 定位 | 真实重启 + `GetWindowRect` | 居中 `(859,1051)-(1209,1076)` 350×25、中心 1034；居左 left=348；居右 right=1721，均贴合空白带 348–1721 边界 |
| 字号 | 同上 | 10 号 304×19、12 号 347×22、14 号 350×25、16 号 390×25 |
| 简洁模式 | 同上 | 235×25，明显变窄 |
| 彩色开关 | 屏幕像素统计 | 取消前文字为两平台各自颜色（`9E948B`、`9AA0A6`）；取消后统一为 `E8EAED` |
| 模式切换 | 同上 | `taskbar` / `both` 出现浮层；`tray` 无浮层（`overlay=absent`） |
| 命中测试 | `WindowFromPoint` | 30/30 命中浮层自身，未穿透到 `Shell_TrayWnd` |
| 左键详情 | 真实鼠标点击 | 弹出「额度详情」对话框 279×275，可正常关闭 |
| 右键菜单 | 真实右键 + `MN_GETHMENU` | 菜单 269×429 在光标处弹出；21 个顶层项齐全，「任务栏显示」子菜单含模式/位置/字号（含增大、减小字号）/简洁/彩色/透明度/倒计时/显示平台/平台顺序；勾选态与设置一致 |
| 菜单选择生效 | 真实键盘/鼠标选择 | 选择「10 号」后 `settings.font_size=10`，浮层立即重绘为 304×19 |
| 悬停提示 | 真实鼠标悬停 + 枚举本进程窗口 | 悬停约 0.6 秒后出现自绘提示 295×148，贴在浮层上方 4 px；移开鼠标立即隐藏，无残留窗口 |
| Explorer 重启 | `taskkill /f /im explorer` 后自动重启 | 浮层 HWND 不变（独立窗口未随 Explorer 销毁），期间记 `taskbar_hidden reason=suppressed`，恢复后按新布局重新居中（左边界 839→824） |

标准验证（自绘提示最终构建 606,208 字节）：`cargo test` 73 项通过、`cargo clippy --all-targets -- -D warnings` 通过、`cargo build --release` 通过。

### 追加变更：左键改为刷新（2026-11-27）

- 浮层左键由「打开额度详情」改为「立即刷新」；详情入口移到右键菜单，位于「立即刷新」下方（菜单项 21 → 22，菜单高度 429 → 451 px）。
- 实测：真实左键点击后日志出现 `refresh_requested source=taskbar`，不再弹对话框（`dialog=absent`）；菜单 dump 同时含「立即刷新」「额度详情」。
- 已知限制：设置「完全透明」（`background_alpha = 0`）时窗口背景 alpha 为 0，鼠标落在文字空隙会穿透到 `Shell_TrayWnd`（`WindowFromPoint` 实测返回 `Shell_TrayWnd`），此时左键/右键需点在文字笔画上；把透明度调到 40% 以上即可整块可点。
- 未验证：菜单项「额度详情」的真实鼠标点击（仅验证菜单项存在与 `DETAILS` 处理分支）。

### 追加变更：托盘图标常驻（2026-11-27）

- 背景：`mode=taskbar` 时浮层可见即删除托盘图标、被抑制时又加回，图标随浮层闪动，用户误判为程序退出后重启。
- 改动：`update()` 删除按浮层可见性增删图标的逻辑，图标始终注册；`mode` 收敛为 `tray` / `both`，旧值 `taskbar` 归一到 `both`；菜单模式项由三项减为两项（「仅系统托盘」「任务栏 + 托盘」）。
- 实测：菜单 dump 只剩两项且「任务栏 + 托盘」为勾选态；浮层 240×22 正常显示；`cargo test` 74 项通过、`cargo clippy --all-targets -- -D warnings` 通过、`cargo build --release` 通过（606,208 字节）。
- 未通过脚本自动验证：托盘图标在「任务栏 + 托盘」模式下持续存在（Win11 XAML 托盘图标无法枚举），仅由代码路径保证，需目视确认。

### 本轮修复的缺陷

1. tooltip 命中区只有 1×1 像素（`tool.rect` 创建后从未更新），除左上角单像素外永不触发悬停提示；同时 `TTM_ADDTOOLW` 在本机恒返回 0（注册失败）却仍保留 tooltip 窗口，鼠标移到浮层时进程在 `comctl32.dll` 内崩溃（异常 `0xc0000005`，偏移 `0x4912f`，Application Error 15:07:37）。
2. 修复过程：先补 `TTM_NEWTOOLRECTW` 与返回值检查（崩溃不再复现，40 轮移入移出压测通过）；确认本机系统 tooltip 无法注册后，改为自绘分层提示窗口（`CodexTaskbar.QuotaTip`），并移除系统 tooltip 路径，避免两套提示并存。

### 未验证 / 未通过（不能视为通过）

- 自绘悬停提示的视觉可读性与深浅主题表现：仅验证窗口出现/隐藏与尺寸，未逐项核对其文字内容与配色。
- 背景透明度四档（0 / 102 / 179 / 200）：浮层背景与任务栏背景同为深色 `1C1C1C`，截图无法区分，需目视确认。
- 平台顺序、显示平台的实际排列：仅验证菜单项与勾选态，未逐项验证像素布局。
- 任务栏自动隐藏、全屏应用、睡眠唤醒：需改动系统设置或中断桌面，本轮未执行。
- 菜单全部选项的点击：仅抽样验证字号一项。

## 2026-11-27 P5-V 后续：三档显示模式与显隐去抖

### 已验证（本机 Win11 build 26200，1920×1080，96 DPI，构建 606,208 字节）

- `cargo test` 74 项通过；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过。
- `mode` 恢复三档 `tray`/`taskbar`/`both`；「仅任务栏」模式由 `update()` 的 `shows_tray()` 判断，不调用 `Shell_NotifyIconW(NIM_ADD)`。主托盘 UIA 树中无本程序按钮；点开「显示隐藏的图标」后溢出区（`TopLevelWindowForOverflowXamlIsland`）共 8 个图标，无本程序。
- 展开系统托盘溢出面板期间（18 秒采样，面板 `IsWindowVisible=1`）：浮层 `CodexTaskbar.QuotaOverlay` 的 `IsWindowVisible` 恒为 1，`SHQueryUserNotificationState` 恒为 5（`QUNS_ACCEPTS_NOTIFICATIONS`），日志无新增 `taskbar_hidden`。
- 溢出按钮点击坐标实测为 (1717,1064)（UIA 名称「显示隐藏的图标」，矩形 1705,1048,24,32）；此前用 1725 以上坐标点击不生效。

### 本轮改动

- `suppressed()` 不再把 `QUNS_BUSY` 计入抑制条件，只保留 `QUNS_RUNNING_D3D_FULL_SCREEN` 与 `QUNS_PRESENTATION_MODE`；`QUNS_BUSY` 覆盖开始菜单、任务视图、任务栏弹出层等普通交互，会造成浮层误隐藏。
- 抑制与几何识别失败各自需要连续两轮（约 10 秒）才隐藏（`SUPPRESS_STREAK = 2`），短暂状态不再让浮层闪烁。
- 放置失败（`place()` 返回 `None`）从静默 `hide()` 改为记 `taskbar_hidden reason=place`，便于后续定位。
- 撤销 `b1ea593` 的「图标常驻 + `mode` 两档」，恢复到三档；「仅任务栏」模式完全不注册托盘图标（用户要求只要任务栏浮层）。

### 追加修复：点击任务栏后浮层消失（2026-11-27）

现象：点击任务栏或桌面任何位置后，任务栏中间额度消失，且不回来自行恢复。

定位过程（可复现证据）：浮层窗口仍然 `IsWindowVisible=1`、矩形正常，但对其矩形做屏幕取样只得到 1 种颜色（任务栏背景 `1C1C1C`）；同时 `GetWindow(hwnd, GW_HWNDPREV)` 返回 `Shell_TrayWnd`，即浮层被任务栏压到下层。点击任务栏会让 Explorer 把 `Shell_TrayWnd` 提到 topmost 组顶，独立置顶窗口竞争失败。

修复：

- `CreateWindowExW` 的 owner 改为 `FindWindowW("Shell_TrayWnd")`：owned window 始终压在 owner 之上，点击任务栏不会再被压到下层。
- 增加 `REPAINT_AFTER`（5 秒）心跳：签名未变也强制重绘并重新 `SetWindowPos(HWND_TOPMOST)`，作为表面丢失或被动 Z 序变化的兜底。
- `Taskbar::alive()` + `taskbar_sync()` 每轮检查：owner 为任务栏后，Explorer 重启会连带销毁 owned window，检测到即重建。

验证（构建 606,208 字节，`cargo test` 74 项、Clippy、Release 均通过）：

- 依次真实点击 (700,1064)、(1400,1064)、(600,700)、(1050,1064)、(900,1000) 五个位置，浮层每次采样均为 `vis=1`、`267×25`、45 种颜色（内容完整），`GW_HWNDPREV` 不再出现 `Shell_TrayWnd`。
- 修复前同一操作序列：点击后颜色数由 30 掉到 1，约 7 秒后由心跳重绘恢复；修复后无掉色。

未验证：Explorer 重启后 `alive()` 重建路径未实机执行（需重启桌面）；5 秒心跳对长期 CPU/内存占用的影响未重新采样。

### 追加变更：去掉托盘图标模式与恢复倒计时、修复文字裁切（2026-11-27）

- 菜单删除「仅系统托盘 / 仅任务栏 / 两者同时」三项与「恢复倒计时」一项；托盘图标默认完全不注册，只有 `Taskbar::attach` 失败时注册兜底图标，浮层恢复后立即移除（`state.tray_fallback`）。
- 移除倒计时分支：悬停与详情固定显示具体恢复时刻（`恢复 2026-11-27 21:30`），`countdown()` 及其格式测试一并删除；`countdown` 字段保留只为读取旧配置，默认 `false`。
- 文字裁切修复：`paint()` 返回实测文本宽度与行高，`sync()` 用 `content + 2×PAD_X`（夹取空白带宽）和 `line + 2×PAD_Y` 校正后重绘一次，不再依赖字符估算。

验证：`cargo test` 73 项通过（删 1 项倒计时格式测试、改写详情测试为 `details_show_reset_time_and_no_countdown`）；`cargo clippy --all-targets -- -D warnings` 通过；`cargo build --release` 通过（605,696 字节）。实测字号 10 / 12 / 16 对应浮层 226×19 / 258×22 / 309×28，文字像素 257 / 349 / 596，三档均未出现单色空帧；`mode=tray` 不再影响显示；点开「显示隐藏的图标」后溢出区 8 个图标中无本程序。

未验证：菜单项文本无法用 UIA 或 `GetMenu` 枚举（`#32768` 是系统菜单窗口），需目视确认；托盘兜底图标路径未实机触发（需要 `Taskbar::attach` 失败）。

### 追加变更：全屏游戏与全屏视频时销毁浮层（2026-11-27）

- 新增前台窗口全屏判定：`GetForegroundWindow` → `GetWindowRect` → `MonitorFromWindow` + `GetMonitorInfoW`，窗口矩形完全覆盖其所在显示器即视为全屏（`covers()`）；排除桌面 `Progman` 与 `Shell_TrayWnd`，最大化窗口只覆盖工作区因此不会误判。
- 抑制命中时不再只是隐藏：`taskbar_sync()` 先调用 `taskbar::suppressed()`，命中即把 `state.taskbar` 置 `None`，`Drop` 销毁窗口并释放分层位图、字体与显存；退出全屏后按需重建。
- 抑制不再需要连续两轮去抖（`SUPPRESS_STREAK` 删除，几何识别保留 `GEOMETRY_STREAK = 2`），浮层在 5 秒内消失。

验证（构建 606,208 → 当前 606,208 字节，`cargo test` 74 项、Clippy、Release 通过）：

- 用 WinForms 无边框窗体铺满 1920×1080 并强制前台（`AttachThreadInput` + `SetForegroundWindow`，普通 `SetForegroundWindow` 被前台锁定拒绝）：2 秒内 `CodexTaskbar.QuotaOverlay` 变为不存在（`overlay=0`），日志写 `taskbar_hidden reason=suppressed`。
- 关闭该窗体后 2 秒内浮层重建（`overlay=526008`，266×22，43 种颜色）；前台恢复为普通 Chrome 窗口。
- 内存：全屏抑制期间工作集 14.80 MiB / Private 2.80 MiB，正常显示 14.83 MiB / 2.86 MiB，浮层销毁后回落。
- 最大化窗口不触发：前台 `Chrome_WidgetWin_1` 矩形 (481,222)-(1765,1019) 时浮层保持显示。

未验证：真实独占全屏游戏与网页全屏视频未实机运行；Win+Tab 任务视图、开始菜单短暂全屏化时会被判定为全屏而短暂隐藏（可接受但未专门验证）。

### 追加变更：显示位置稳定，不再随图标增减跳动（2026-11-28）

原因：原实现每次 `sync()` 都按空白带中心重新居中，而空白带左界是 `ReBarWindow32` 右缘——打开未固定到任务栏的程序会新增按钮使其变宽，中心随之右移，所以看起来"点开软件后图标位置变了"。

改法：`placement()` 首次按锚点算出基准 `x` 存入 `State.taskbar_x`（内存中保留，跨窗口重建不丢），之后每轮只把基准 `clamp` 到当前空白带，不再重新居中；被任务按钮挤压时临时让位，空白带恢复后回到基准。用户改「显示位置」时清空基准重算。

验证（构建 606,208 字节，`cargo test` 75 项、Clippy、Release 通过）：

- 实测打开计算器：空白带左界 348→378（任务按钮区变宽 30 px），浮层左边缘保持 903 不变；关闭后仍为 903。修复前同样操作会右移约 15 px。
- 新增单测 `placement_keeps_position_until_it_would_overflow`：首次居中 → 空白带左界右移位置不变 → 左界越过时最小位移 → 宽度变大保持左边缘。

未验证：切换分辨率/显示器后基准已不在新空白带内时只做夹取、不会自动回到居中；需手动切一次「显示位置」重置。

### 追加修复：浮层左右文字被裁切（2026-11-28）

现象：文字两端被切掉（`Go` 显示成 `io`、末尾 `%` 缺失），打开部分软件后更明显。

三处根因，逐条实测确认：

1. `placement()` 锁定基准 `x` 后只改 `left`，仍沿用按新宽度算出的 `right`，窗口被压窄（日志 `taskbar_set want=266 now=256`）。改为 `right = x + width`。
2. `paint()` 用 `DrawTextW(DT_CALCRECT)` 测宽，比 `TextOutW` 的实际 advance 偏小；换成同源的 `GetTextExtentPoint32W`，行高也取它返回的 `cy`。
3. 每轮 `sync()` 都从字符估算宽度起步，先缩后扩会提交一帧裁切画面，5 秒心跳反复重放。新增 `Taskbar.measured` 记住实测内容宽度，下一轮从足够宽开始；估算系数 `0.6×font` → `0.7×font`，冷启动首帧也不再裁切。

验证：`cargo test` 75 项（`placement_keeps_position_until_it_would_overflow` 增加宽度断言 `right - left`）、Clippy、Release 606,208 字节。实测冷启动与 12 秒稳态均无 `paint_overflow` 记录；浮层 266×22、57 种颜色（修复前 256 宽、42 种）；打开计算器后左边缘 893 与宽度 266 均不变。

仍保留 `paint_overflow total=… width=…` 日志作为异常诊断（正常应为 0 条）。

### 未验证 / 未通过

- 开始菜单、任务视图长时间停留时浮层是否保持可见（未逐项采样）。
- 真实全屏游戏、演示模式的抑制路径未实机触发。
- 托盘区无图标的结论来自 UIA 枚举，未做截图比对。

## 2026-11-27 P5：任务栏额度浮层

### 已验证（本机 Win11 build 26200，1920×1080，96 DPI）

| 项 | 结果 |
|---|---|
| 任务栏结构 | `Shell_TrayWnd` 1920×32；`ReBarWindow32` 40–348、`TrayNotifyWnd` 1721–1920，空白带 348–1721（1373 px） |
| 定位 | 居左 274×19（10 号）、居中 312×22（12 号）、居中 350×25（14 号）、居中 388×28（16 号）、简洁居右 212×22；边缘与空白带边界一致 |
| 置顶层级 | 浮层可见，`WindowFromPoint` 命中自身 30/30 采样；屏幕取色显示彩色数值（绿 `0x369043`、红 `0xF85149`） |
| 回退 | 浮层创建失败写 `taskbar_attach_failed fallback=tray`；几何/全屏/自动隐藏失败写 `taskbar_hidden reason=<分类>` 并隐藏 |
| 设置兼容 | 旧 `settings.json`（无 `taskbar` 键）反序列化为 `mode=tray`，有单测覆盖 |
| 字号调整 | 10/12/14/16 逐档步进与边界保持不变由单测覆盖；10/12/16 号实机尺寸与位置见「定位」行 |
| 单元测试 | `cargo test` 73 项通过（任务栏布局 12 项、设置合法化 1 项、平台顺序与占位 2 项为新增） |
| 静态检查 | `cargo clippy --all-targets -- -D warnings` 通过 |
| 回归脚本 | `test-rpc` 13/13、`test-tray`、`test-recovery`、`test-interaction`（退出 7 ms）、`test-opencode`（阻塞 24 秒 + 独立退避）全部通过 |
| 资源 | 10 分钟采样（浮层开启）：主程序平均 WS 16.52 MiB、Private 3.36 MiB、CPU 0.036%（单核）；托盘模式对照见 `PERFORMANCE.md` |

### 本轮实测定位并修复的缺陷

1. GDI `DrawTextW`/`TextOutW` 会把 DIB 的 alpha 字节清零，DWM 按「alpha=0 且 RGB 非零」处理，出现异色与命中测试穿透。修复：先取文字覆盖率，再按预乘公式与背景合成。
2. `DIB` 与字体在 `UpdateLayeredWindow` 之前被解选并删除，提交失败（`GetLastError()=31`）。修复：提交后再释放。
3. 浮层高度与宽度估算不足，`paint()` 丢弃整帧导致浮层永不显示。修复：按字符类型估算宽度、按字号计算高度，并允许边缘轻微裁切。

### 未验证（不能视为通过）

- Windows 10 实机兼容性。
- 副屏任务栏（`Shell_SecondaryTrayWnd`）。
- 125% / 150% / 175% / 200% DPI。
- 深浅主题实时切换（仅验证读取注册表并按深色渲染）。
- 任务栏自动隐藏与全屏应用（已实现检测，未实机触发确认）。
- 睡眠唤醒后重定位。
- Explorer 重启后浮层重建（托盘图标路径此前已验证）。
- 悬停 Tooltip 与左键详情框的真实视觉。
- 真实鼠标点击（仅验证 `PostMessage(ACTION)` 投递路径）。
- 任务栏菜单项（含「增大字号」「减小字号」）的真实鼠标点击：仅验证菜单构建与步进单测，未做自动化点击。

## 2026-11-27 P3-V：OpenCode Go 真实账户专项验收

**验收阻塞**：`OPENCODE_API_KEY` 在 Process / User / Machine 三个作用域均未配置，且未获得明确授权发送真实认证请求。因此真实额度数值、响应字段结构、官方控制台比对、双平台真实数值显示**均未验证**，P3 不得标记为全面通过。

已完成的不依赖真实凭据的替代验证：

- 凭据状态检查：三作用域均 NOT SET（未读取、未输出任何值）。
- 分支回归：`test-rpc` 13/13、`test-tray`（注册 + 单实例）、`test-recovery`（60 秒退避后自动恢复）、`test-interaction`（菜单 / 左键刷新 / 60 秒调度 / 正常退出 7 ms）全部通过。
- 新增 `tools\test-opencode.ps1`：本地黑洞代理 + 自造无效 key，不产生外部认证流量。

| 用例 | Codex 采样 | OpenCode 失败 | OpenCode 失败耗时 | 退出耗时 |
|---|---:|---:|---:|---:|
| 仅 Codex（OpenCode 禁用） | 1 | 0 | — | 9 ms |
| 双平台 + OpenCode 阻塞 | 2 | 1（网络超时） | 24 秒 | 6 ms |
| 阻塞中关闭程序 | 1 | 0 | — | 220 ms |

- 24 秒阻塞期间 Codex 仍在启动后第 60 秒精确完成第二次采样（1795750378 → 1795750438），说明单 worker 串行的阻塞未推迟后续调度周期；`网络超时` + `retry_scheduled failures=1 delay_seconds=60` 表明 OpenCode 独立退避。
- WinHTTP 单请求实测耗时上界 24 秒（黑洞代理：连接 + 发送阶段）；配置的理论上界为 5+10+15+20 = 50 秒。

**本轮发现并修复的缺陷（退出阻塞）**：修复前「HTTPS 请求未结束时关闭程序」退出耗时超过 5 秒（首轮脚本直接判失败）。根因：`Worker::Drop` 无条件 `join` 后台线程，而该线程可能正处于同步 WinHTTP 调用中。最小修复：`Drop` 改为「置 stop + SetEvent + 最多等待 200 ms」，超时则 detach 线程并保留事件句柄不关闭（避免线程使用已释放句柄）。修复后同场景退出 220 ms，正常退出 6–9 ms。

**安全与代理核查**（基于当前代码与 P3 复审结论）：

| 项目 | 结论 |
|---|---|
| FNV-1a 指纹 | 只用于「缓存是否属于当前账户」的本机判定，不参与网络认证、不落盘密钥；缓存内容仅额度数值。非密码学哈希在此场景无增益，未改用系统哈希 |
| 指纹被误用为认证依据 | 未发生：HTTP 认证始终使用环境变量中的 key 本体，指纹不出现在请求头、日志或菜单 |
| WinHTTP 资源释放 | `Handle` RAII 覆盖 session / connect / request 的全部提前返回；IE 代理三指针 `GlobalFree`，读取有 2048 上限 |
| 证书验证 | 未调用任何禁用校验选项，保持系统默认 |
| 自动重定向 | 已禁用（`WINHTTP_OPTION_REDIRECT_POLICY_NEVER`），白名单只校验初始主机 |
| 代理优先级 | `HTTPS_PROXY`→`https_proxy`→`ALL_PROXY`→`all_proxy`→IE 系统代理→直连；日志只记 `proxy_source` |
| 直连与 NO_PROXY 语义 | 直连显式用 `WINHTTP_ACCESS_TYPE_NO_PROXY`，与日志 `direct` 一致；**`NO_PROXY` 未实现**，属已知限制 |
| 凭据泄露路径 | 未发现：日志只有固定分类 / 耗时 / 退避；错误文案固定；缓存只存指纹；本轮脚本使用自造无效值 |


**退出修复的安全性核查（第二轮，2026-11-27）**：

| 核查点 | 结论 |
|---|---|
| detach 后访问已释放资源 | 不会：worker 线程持有 `Arc<Control>`，Control 随最后一个 Arc 释放；WinHTTP `Handle` 与 `Slot`（含 CodexProvider）都在线程栈上，线程结束才释放 |
| 事件句柄生命周期 | 本轮改为由 `Drop for Control` 关闭，绑定到最后一个 `Arc<Control>`。原先在 `Worker::Drop` 关闭，会在 detach 路径泄漏句柄；若在 detach 后立即关闭则可能让线程使用已释放句柄 |
| 重复创建 Worker 的泄漏 | 每次 `Worker::start` 创建一个事件句柄，现由 Control 释放，detach 路径同样不泄漏；程序只在启动时创建一次 |
| Codex 子进程回收 | `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 已设置（`src/codex.rs:140`）；进程退出时 Job 句柄关闭 → 子进程被杀。detach 不改变该行为 |
| WinHTTP 耗时是否真正有界 | 有界：resolve 5s + connect 10s + send 15s + receive 20s ≤ 50s，WinHTTP 不自动重试；黑洞代理实测 24 秒 |

**真实账户验收（第二轮）**：`OPENCODE_API_KEY` 在 Process / User / Machine 与 `HKCU\Environment` 中仍未检测到，未发送任何真实额度请求；真实字段、百分比方向、官方控制台比对与双平台真实数值仍**未验证**。

**真实账户验收（第三轮，2026-11-27）**：

- 凭据状态：`OPENCODE_API_KEY` 在 User 作用域存在（`HKCU\Environment`，53 字符，无空白与引号）；Process 作用域仍是旧快照，因此由 User 作用域读取使用。
- 官方规范核对（`https://opencode.ai/docs/console/go.md` 的「### Usage」）：
  - 端点 `GET https://opencode.ai/inference/go/v1/usage`，`Authorization: Bearer <Go API key>`。
  - 响应 `{"usage":{"rolling|weekly|monthly":{"status","percent","resetsAt"}}}`。
  - `status` 为 `ok` 或 `rate-limited`；`percent` 是**已用**百分比（0..100 整数）；`resetsAt` 是 ISO 8601 字符串。
  - 无有效 key → 401；key 无 Go 订阅 → 403 `EntitlementError`。
- 本轮修复的缺陷：
  1. **端点错误**：第三方资料记的 `/zen/go/v1/usage` 不存在，改为官方 `/inference/go/v1/usage`。
  2. **恢复时间解析**：`resetsAt` 是 ISO 8601 字符串，原实现只认数字，会让恢复时间永远缺失；新增 `parse_iso8601()`（无新依赖）。
  3. 补 `status=rate-limited` 且无 `percent` 时视为该周期耗尽。
  4. `percent` = 「已用」的假设被官方文档证实正确，`used_percent()` 语义未改。
- 真实请求结果：带本机 key 请求新端点返回 **401**（响应结构 `{type:"error", error:{type,message}}`），程序记录「认证失效（HTTP 401），请检查 OpenCode API Key」并 300 秒退避。按官方定义 401 表示 **key 不被接受**（订阅缺失应为 403）。
- 因此真实额度数值、五小时/周/月读数、恢复时间与官方控制台比对仍然**未验证**；需要从 Console → API → personal API keys 重新复制有效 key。
- 本轮验证：`cargo test` **55 项**（新增官方形状、`rate-limited` 无 percent、ISO 8601 边界）、Clippy 无警告、release **556,544 字节**；`test-rpc`、`test-tray`、`test-recovery`、`test-interaction`（7 ms）、`test-opencode`（阻塞 24 秒 + 独立退避 + 阻塞中退出）全部通过。

**真实账户验收（第四轮，2026-11-27）**：带 User 作用域 key 的四种请求组合全部返回 401。

| 请求 | 结果 |
|---|---|
| `GET /inference/go/v1/usage` + `Authorization: Bearer`（经系统代理） | 401 `AuthError` |
| `GET /inference/go/v1/usage` + `Authorization: Bearer`（直连，不走代理） | 401 |
| `GET /inference/go/v1/usage` + `x-api-key` | 401 |
| `GET /inference/go/v1/models` + `Authorization: Bearer` | 401 |

四种组合结果一致，说明不是端点、请求头或代理问题，而是该 key 值不被服务端接受；程序侧读取与传递正常（日志 `认证失效（HTTP 401），请检查 OpenCode API Key`，300 秒退避）。响应体结构为 `{"type":"error","error":{"type":"AuthError","message":"<12 字符>"}}`。

因此真实额度数值、五小时/周/月读数、恢复时间与官方控制台比对仍未取得；需要重新生成或重新写入有效的 Go personal API key（建议用系统「环境变量」界面或 `[Environment]::SetEnvironmentVariable(...,'User')`，避免 `setx` 对特殊字符的转义问题）。

**真实账户验收（第五轮，2026-11-27）**：定位到配置污染，但 key 本体仍未通过校验。

- 本地 User 值首字符为 `<`（0x3C）、末字符为 `>`（0x3E）；去掉尖括号后内容是 `oc_sk_` + 12 位字母数字 + `_` + 32 位（其中 1 个 `-`），长度 51。即把文档里的 `Bearer <token>` 占位符尖括号一起写进了环境变量。
- 用去掉尖括号的值请求 `GET /inference/go/v1/usage`（`Authorization: Bearer`）仍返回 **401 `AuthError`**；用原始值经系统代理、直连、`x-api-key`、以及 Windows `curl.exe`（含 `--http1.1`）请求同样是 401。
- 结论：尖括号是可修正的配置污染，但 key 本体也未通过服务端校验。需要重新生成 personal API key，并用系统「环境变量」界面或 `[Environment]::SetEnvironmentVariable(...,'User')` 写入**不带尖括号**的值。
- 本轮未修改用户环境变量，未落盘或输出 key。
- 用户侧独立复核（`User` 作用域与当前进程）得到相同 SHA-256 前 8 位指纹与相同长度 53，确认程序读到的就是该 User 值，读取链路无差异。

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
- 运行实例已从旧目录切换到 `dist\codex-taskbar.exe`；单实例、托盘图标注册与 60 秒缓存刷新确认；`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 由程序 `repair()` 自动改写为新路径。
- `cargo build --release` 无需重新编译，说明 `dist` 与当前源码一致；实测 SHA-256 与 `dist\SHA256SUMS.txt` 一致；`cargo test` 17 项通过，Clippy 全目标无警告。
- `tools\test-rpc.ps1` 13 种场景通过，脚本退出码为 0（新增 `exit 0`，修正预期失败调用导致的 `$LASTEXITCODE` 外泄）。
- `tools\test-tray.ps1` 托盘注册与单实例通过（未执行 Explorer 重启项）；`tools\test-recovery.ps1` 首次失败 60 秒退避后自动恢复通过；`tools\test-interaction.ps1` 原生菜单、左键刷新、60 秒自动刷新通过，RPC 查询中退出 7 ms。
- 本次实例由无代理变量的 shell 启动，日志 `proxy_variables=none`，真实查询成功；代理变量存在时的继承行为沿用此前记录，本次未新增验证。
- 历史日志显示 `account/read` 曾连续 18 次 15 秒（CLI 侧超时）`rpc_code=-32603` 失败并退避至 300 秒后恢复；根因未定位，不视为已修复。
- 旧目录已重命名为 `%USERPROFILE%\Documents\ChatGPT\codex-token状态栏-已归档-20261126`（可逆归档，未删除）。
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

## 2026-12-13 批次 A：多账户认证隔离可行性验证（离线，未进入开发）

环境：Windows 11 家庭版 26200；隔离试验实际运行 `%LOCALAPPDATA%\OpenAI\Codex\bin\5449c1f0f26f1f98\codex.exe`，补验确认其 `--version` 为 `0.167.0-alpha.3.2`，与其 `appServerVersion` 一致；PATH 上的 npm 入口 `0.177.0` 是另一套安装。该轮未修改 `src/`，未登录、未调用真实额度 API、未读取真实凭据内容、未打包、未替换 `dist\`。

### 协议核查（`generate-json-schema --experimental`，空 `CODEX_HOME`，470 个文件）

- `v2/GetAccountParams.json` 仅含 `refreshToken`；`v2/NullableGetAccountRateLimitsParams.json` 仅含 `excludeResetCreditDetails` 与 `supportsLunaReserve`，**均无 accountId/sessionId** —— 协议不支持按账户读取额度，额度读取绑定该实例的活跃认证。
- `v2/GetAccountResponse.json`：`account` 为 `{type,email,planType,workspaceName}` 或 null，另有 `requiresOpenaiAuth` 与 `workspaceRouting{accountRoutingOverride,backendOrigin,chatgptAccountId}`。生产 `src/codex.rs:341-345` 只哈希 `account` 对象，不含 `workspaceRouting`。
- `v2/AccountSessionsSwitchParams.json`：`accountId` 官方描述为 "Workspace to select within that login; this is not a user identifier" —— 实验性账户会话是同一登录内的工作区切换，不是多账户额度读取途径。
- v1 目录无 Account 相关文件；`cli_auth_credentials_store` 不属于 app-server 协议（schema 命中 0 次）。

### 配置键（`--print-startup-config`，不启动服务器）

- `cli_auth_credentials_store` 合法值域 `file|keyring|auto|ephemeral`；非法值 exit 1 并报 "unknown variant `bogus`, expected one of ..."。
- 本机 `configRequirements.requirements = null`（无托管策略覆盖）。

### 隔离实测（`tools\test-multi-account-isolation.ps1`，5 轮 + 存储模式矩阵 + 并发双实例）

| 场景 | 结果 |
|---|---|
| 空 `CODEX_HOME` | `account/read` 返回 `account=null`，10/10 |
| 含自造假 API key 的 `CODEX_HOME` | 返回 `account.type=apiKey`，证明读取的是该目录凭据而非默认目录 |
| `account/rateLimits/read` | 全部本地拒绝（RPC `-32600`），未发起网络请求 |
| 进程残留 | 0（含孙进程枚举） |
| 敏感命中（stdout + stderr） | 0 |
| `cli_auth_credentials_store=file` | 读到 `apiKey`（明文 `auth.json`） |
| `=keyring` | `account=null`（严格不读文件凭据） |
| `=auto` | **回退到 file**，读到 `apiKey` |
| `=ephemeral` | `account=null`（不读文件凭据） |
| 并发双实例（两 home 同时存活） | A=null、B=apiKey，残留 0，无串号 |

耗时（不含真实额度网络查询）：`initialize` 往返 P50 97 ms / P95 256 ms；整轮「启动→查询→退出」P50 111 ms / P95 274 ms；退出 P95 11 ms。

### 回归

`cargo test` 78 passed / 0 failed；`cargo clippy --all-targets -- -D warnings` exit 0；`cargo build --release` exit 0；`tools\test-rpc.ps1` 13/13 Pass。

### 结论与边界

- 结论：按账户注入独立 `CODEX_HOME` 在本机 CLI 上**可行且隔离有效**；按需启动并回收子进程的本地开销（整轮约 0.1–0.3 秒）相对 60 秒调度周期可忽略，无需多账户常驻进程。
- 边界：上述耗时**不含真实 ChatGPT 额度网络查询**（历史真实探针约 7.16 秒，见 PROGRESS），不能外推为单轮查询耗时。
- 未定案：凭据存储策略（keyring / file / ephemeral）——本轮只验证读取行为，**写入路径未验证**；`auto` 会静默回退明文，生产实现必须显式指定并处理不可用情形。
- 架构级约束（待批次 B/C 落实）：子进程必须清理继承的 `OPENAI_API_KEY` 等凭据环境变量，否则默认账户凭据会经环境变量串入隔离 home。
- 未验证：真实双账户登录与额度正确性、keyring 写入路径与凭据管理器可见性、真实并发额度查询、`CODEX_HOME` 指向不存在目录的行为。

### 批次 A 补验：统一连接入口（离线）

本轮未改 `src/` 或 `dist/`，未读取或复制真实凭据、未启动登录、未调用真实额度 API、未打包。npm 原生 CLI 生成 schema 时清空子进程继承环境，并将 `CODEX_HOME`、用户数据和临时路径指向会话 scratch；未启动采集服务。

- 原生 `0.167.0-alpha.3.2` 与 npm 原生 `0.177.0` 的 schema 均包含浏览器登录和取消：`account/login/start` 的 `chatgpt` 响应有 `authUrl`、`loginId`，取消请求要求 `loginId`。`account/login/completed` 的 `loginId` 是可选字段；只接受匹配当前尝试的非空值，缺失或不匹配不推进，可取消或超时，真实浏览器路径须验证其实际行为。`account/updated` 不代替登录完成或额度验证。OpenCode Go 复用官方只读 usage 路径；现有 WinHTTP 有主机白名单与禁止重定向措施，当前凭据来源仍是环境变量。
- `tools/test-account-connect-contract.ps1 -SchemaDir <本地生成的 schema 目录>` 对两套 schema 均通过。内存 Mock 覆盖登录关联、先校验后确认和保存、拒绝过期／跨绑定结果、取消重连、双窗口和真实零值、相同数值不合并、断开／失效／重启待核验状态不显示旧额度。Mock 不测试生产连接实现、Win32 输入框、真实 OAuth、密钥库或网络。标准离线回归：78 项、Clippy、Release 均通过；上一轮 RPC 与按需启停测试保留原有版本口径，不重复运行。

### 后续连接验收与真实验证门槛

- 统一「连接账户」入口：Codex 使用官方浏览器；OpenCode Go 用遮蔽输入，仅向官方只读额度地址发送，凭据只写经批准的 Windows 安全存储。新连接先用同一隔离绑定验证额度，再确认归属并保存，随后默认加入任务栏。失败、取消或保存失败不上屏；连接等待不占用常驻采集线程，新增 Codex 采集优先按需启动、回收。
- 名称允许中文、英文、数字和重名；改名、图标、颜色、排序、显示隐藏不改变认证或快照。保留 5h、Weekly，可按账户配置显示一项或两项；隐藏仅影响显示。重连只替换确认成功的绑定，断开立即停止该账户并拒绝迟到结果；失效提示重连，重启恢复配置后重新核验凭据与归属，不先展示归属未确认的数值。认证、缓存、刷新、异常均按实例隔离；不得自动轮换或规避限制。
- 获另行授权后，用两个有权访问的 Codex 账户在两个应用托管目录分别完成官方登录，优先验证显式 `keyring` 写入与重启读取，失败不切到明文。保持默认登录与配置不变。分别及并行读取只读额度，对照用户各自官方页面的 5h / Weekly 和重置时刻；重新连接或断开 A 后复查 B；记录含网络的查询耗时和子进程回收。另以两枚授权 OpenCode Go Key 进行同等绑定、读数与重启测试；不同 Key 或相同读数均不能证明额度池独立，缺少服务端归属证据时由用户对照确认，无法确认则不自动加入显示。只记录标签、成功分类、额度及时长，不记录登录 URL、Key、邮箱或账户 ID。
- 需授权真实浏览器登录、应用隔离目录与指定 Windows 凭据写入、两平台只读额度调用及限定范围的清理。真实验收通过后再进入 B/C/D，批次开发结束后集中回归、一次统一审查，再依授权打包。

### 批次 A：真实 Codex 双账户验证（部分通过）

- `0.167.0-alpha.3.2`：用户在两个独立 `CODEX_HOME` 分别完成官方浏览器登录，两个 CLI 登录进程均退出 `0`。显式使用 `keyring`；登录和查询结束时，未发现预期路径下的 `auth.json`，未读取或复制凭据。两个新 App Server 进程同时存活并分别恢复 ChatGPT 认证，通过只读 RPC 返回不同的 5h/Weekly 数值及重置时刻；随后两个进程均在关闭输入后退出 `0`。未检查全部后代进程，也未做整机重启。
- 单轮并行探针：从各自启动观察到退出约 9.69/9.62 秒，关闭输入到观察退出约 31/33 毫秒；单进程峰值工作集约 877 MiB，查询结束时私有内存点采样约 18–19 MiB。两种内存指标不互换，不是进程树峰值或长期预算；待复测峰值与并发成本，优先验证串行按需策略。
- 用户已对照官方页面，确认 A、B 的 5h、Weekly 与重置时间分别匹配。OpenCode Go 实测暂缓；本次复验未注销外部账号或删除 Windows Keyring 条目。
- 本轮只新增菜单「连接账户 → OpenCode Go（暂未开放）」，灰显项不接入凭据或网络，原启用开关不变。原生菜单定向测试、79 项 Rust 单测、Clippy 和独立目录 Release 构建通过；未打包或替换 `dist/`。

#### 批次 A 剩余隔离复验（同一 CLI，测试工具与正式产品分开）

- 使用会话 scratch 临时探针，以内存绑定表移除 A，只启动 B：新进程恢复 ChatGPT 认证并取得两个额度窗口。恢复 A 原绑定、拒绝重复绑定后，B 的探针缓存对象保持至下一次独立查询；A/B 同时启动仍均通过认证和双窗口查询，两账户结果不同。上述为真实采集配合测试绑定／缓存，不是正式应用已实现绑定、缓存持久化或重新授权。
- 默认账户：不向默认 `CODEX_HOME` 发命令、不读取配置内容，前后默认 `config.toml` 路径修改时间标记不变，同一既有监控进程仍在；随后被动观察 48 秒见 `cache.json` 更新时间推进，源码只在查询成功路径保存额度缓存。该证据不覆盖全新启动或默认账户本人身份对照。
- 官方 App Server：隔离空目录下，未知 `loginId` 返回 `notFound`，匹配取消返回 `canceled` 并观察到 1 条匹配的失败通知，重复取消返回 `notFound`。只对测试 CLI 持有的回环监听器发送无授权码、错误 `state` 的合成回调，HTTP 400，未登录；二次 `login/start` 产生新尝试，取消旧尝试返回 `notFound`，取消新尝试后仍未登录且测试进程监听数为 0。离线连接契约复跑通过，覆盖缺失／不匹配通知和取消后的迟到事件；未重放真实授权回调，未覆盖取消与真实授权成功同时发生时的产品状态，也未测正式 UI 超时流程。
- Win11，本机原生 CLI `0.167.0-alpha.3.2`，清空继承凭据环境、显式 `keyring`，只查询额度、不查询重置明细。单 B：启动至读到握手响应 1433 ms，额度响应 4836 ms，关闭 stdin 至观察退出 36 ms。双 A/B：握手观察值 1531/12172 ms（按顺序读取响应，B 数值包含客户端等待，**不是其独立启动耗时**）；并行发送额度请求后观察约 1437 ms，退出 30/31 ms。CIM 按 PID/创建时间确认观察到的残留均为 0；单、双组最多观察到 2、4 个树内进程，轮询可能漏掉比采样周期更短的后代。
- 单 B 进程树点采样峰值工作集／私有内存约 885/520 MiB，双组约 1770/1040 MiB（工作集相加可能重复计算共享页）。分阶段复测：`initialize` 已达单 CLI 系统峰值约 877 MiB、树采样约 885/520 MiB；`account/read` 与额度查询阶段约 385/21 MiB。峰值复现并定位于已登录隔离实例初始化窗口，具体 CLI 内部成因未知；不能用查询完成时的低私有内存作峰值预算。见 `PERFORMANCE.md`。
- 本轮结论：批次 A 的双账户真实查询、测试绑定切换、默认单账户持续查询、取消／异常回调和已观察进程回收具备证据。生产级绑定／缓存、真实迟到授权回调竞态、正式程序退出及长时资源预算未完整验证，不标记全量通过；未启动 B/C/D，未修改正式程序。

### 批次 B：通用账户数据层（仅离线）

- `cargo test --offline --target-dir target\batch-b accounts_tests`：批次 B 定向验证 6 项，覆盖重复迁移、损坏/未知版本、Windows 原子替换失败与中断暂存回收、中文与重名、显示配置及未知字段、缓存错放、坏缓存和归属校验、换绑/删除后阻止过期回包和落盘。
- 审查修复后，同一目标目录 `cargo test --offline` 全量 85 项通过；`cargo clippy --offline --all-targets -- -D warnings` 及 `cargo build --offline --release` 通过。对该 Release 运行 `tools/test-rpc.ps1 -Exe <构建路径>`：13 项本地假 CLI 回归通过，包括旧 `--probe` 和超时。未启动真实登录、未发真实额度请求、未安装或替换 `dist/`。
- 上述覆盖是存储与 Mock 回包层；未将新账户运行态接入生产采集或界面，未做 Windows 真实多账户启动/显示验收。C/D 未开始。
- Reviewer `已脱敏` 独立审查实际差异，结论有条件通过。处理：坏缓存降级为未命中；每账户限一份缓存，换绑和删除后尝试清理，旧代次不能落盘；同目录固定暂存名下次写入回收；启动告警区分配置无效及 I/O，不引入阻塞重试。已由主 Agent 定向复测，未重复委派。

### 批次 C：托管 Codex 连接与采集（仅离线）

- `cargo test --offline --target-dir target\batch-c managed_` 覆盖 6 项托管定向验证：回调与官方地址准入、独占持久引用、取消与迟到结果、认证失效、暂停／恢复、断开、轮转与独立退避、失败或落盘失败时保留旧绑定。假 CLI 通过真实 stdio 和 Job Object 验证两个隔离目录的不同额度、进程重启恢复、继承认证变量清除、显式 Keyring 参数、明文哨兵拒绝、超时、意外退出和取消后父子进程回收；空标记模拟 Keyring，不使用实际凭据或网络。原生菜单单测验证 Codex 启禁状态及 OpenCode Go 灰显。
- 全量首次发现 stdout 关闭通知的竞态：唤醒先于发送端释放，退出可能误报为 RPC 超时。修正顺序后，全量 92 项、`cargo clippy --offline --target-dir target\batch-c --all-targets -- -D warnings`、`cargo build --offline --target-dir target\batch-c --release` 均通过。独立 Release 的 `tools/test-rpc.ps1 -Exe <构建路径>` 13 项通过；对两套既有本地 schema 执行 `tools/test-account-connect-contract.ps1` 均通过。
- Architect `已脱敏` 只读分析完成；Reviewer `已脱敏` 独立审查有条件通过，无必须修复的代码项；要求补齐架构、验证和进度记录，已处理，未重复委派。
- 本节为离线轮记录；正式应用实机验收见下一节。

### 批次 C：正式应用真实实机验收（账户 A 全流程，B 作为隔离证据）

环境：Windows 11，候选构建 `target\batch-c\release\codex-taskbar.exe`（SHA-256 `62DD8EF0A0501B367C1D021B73098E7C9DD6FDFF171ED714084F09E64903EAFE`），独立测试数据目录，真实 CLI `%USERPROFILE%\AppData\Local\OpenAI\Codex\bin\5449c1f0f26f1f98\codex.exe`，两个 Codex 账户 A、B。本轮未修改生产源码，未打包，未替换正式 EXE；未读取、复制或记录密钥、Token、邮箱与账户 ID。

连接与认证：

- 原生菜单「连接账户 → Codex（浏览器登录）」发起官方浏览器登录，子菜单同时保留灰显的「OpenCode Go（暂未开放）」。A 首次连接 23:38:32 发起、23:42:27 绑定；B 23:43:25 发起、23:45:58 绑定；A 重新连接 09:26:50 发起、09:27:16 绑定。
- 每次尝试使用新的随机隔离目录；绑定后目录内无 `auth.json`，子进程带显式 keyring 参数。应用未读取凭据文件，未查询或删除 Windows 凭据管理器条目。
- 应用重启后两个账户均由新进程重新核验并读回额度，未直接展示磁盘旧值。

额度读取（应用读数，未与官方页面对照确认）：

| 账户 | 时间 | 5h 剩余 / 重置 | Weekly 剩余 / 重置 |
| --- | --- | --- | --- |
| A | 12-13 23:53 | 94% / 12-14 02:14 | 92% / 12-20 00:53 |
| A | 12-14 09:27（重连） | 97% / 12-14 10:58 | 91% / 12-20 00:53 |
| B | 12-13 23:45 | 9% / 12-14 02:59 | 80% / 12-20 09:28 |
| B | 12-14 09:27 | 100% / 12-14 10:55 | 80% / 12-20 09:28 |

- 两个账户读数不同，隔离成立。A 的读数与默认账户高度一致，是否为同一账户未确认。

暂停、恢复、断开、重新连接：

- 暂停 A：监控关闭，内存与磁盘快照清除，菜单显示「已暂停」且两项额度为「未提供」；B 继续按周期更新（09:25:28）。
- 恢复 A：立即重新查询并读回相同数值。
- 断开 A：从配置与缓存移除，隔离目录保留；B 的账户、认证目录与缓存不受影响。
- 重新连接 A：新绑定读回 97% / 91%；B 的缓存继续更新，认证未受影响。

取消与重复登录：

- 进行中：根菜单出现「等待浏览器认证」与「取消账户连接」，连接入口灰显；实际点击灰显入口无任何效果（无新目录、无新登录进程、无对话框）。
- 取消：无绑定产生，登录进程与临时 CLI 退出，菜单显示「已取消连接」。取消后约 3 秒内「取消账户连接」仍可见，随后消失，属登录线程收尾延迟。

退出与残留：

- 最终实例关闭后 77 ms 退出，日志记录 `monitor_stopped`，无残留托盘进程、无残留 App Server CLI；此前一次重启退出同样无残留。用户自己的 Codex 进程未被触碰。

默认单账户：

- 候选构建在真实数据目录运行期间（12-13 23:59 至 12-14 09:19），默认账户缓存持续更新（09:18:21，5h 97% / Weekly 91%）并出现 `quota_recovered`。该路径历史日志长期存在间歇失败（HTTP 403、22 秒 `account/read` 超时、一次 `initialize` 10 秒超时），与既有记录一致。

未验证：

- 异常回调与迟到结果无法在不改源码的前提下制造，未验证。
- 2 小时以上稳定性未做（用户决定不做）。
- 原生菜单通过可访问性读取条目与状态，未做目视确认。
- 仅托管账户、不含默认槽的单账户场景未单独测量；默认槽始终运行。
- Windows 10 未测。

事件与副作用：

- 12-13 23:55:18 系统意外关机（系统事件 6008），隔离实例被整机断电带走，非应用崩溃。
- 临时改写的开机启动项在随后登录时自动拉起候选构建并使用真实数据目录。真实目录新增 `accounts.json`（迁移，仅默认账户）与一个废弃托管目录 `codex-accounts\868b8b53c75d07defd6f17f80e7a2f15`（含 CLI 状态与 `secrets\codex_auth.age`，无 `auth.json`，未被配置引用）。该目录未删除，待用户决定。
- 开机启动项已恢复为正式路径，正式构建已重启。批次 D 未开始。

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

## 批次 D：多账户管理界面与任务栏展示（最终收口，候选构建未替换正式 EXE）

环境与边界：

- Windows 11；最终新鲜回归候选构建 `target\batch-d-final\release\codex-taskbar.exe`，SHA-256 `7A83D6C075E1CB592933D5AB4627FA4253ECAA8922F18CCFF0B56925C8540A88`，766,464 字节。该候选及本轮截图、托盘/浮层夹具产物在验收后删除。
- 正式 EXE 仍为 `target\release\codex-taskbar.exe`，SHA-256 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`，608,256 字节；未替换 `target\release`、`dist\` 或开机启动项。
- 实机使用会话 scratch 下的独立 `LOCALAPPDATA`、`CODEX_TASKBAR_CLI` 离线夹具、`CODEX_TASKBAR_SKIP_BROWSER=1`、`CODEX_TASKBAR_SKIP_STARTUP_REPAIR=1`；未访问正式账户数据目录，未真实登录，未读取真实额度，未清理任何真实账户目录。

### 已实现

- 多账户运行态编辑：名称、图标、颜色、显隐、排序；编辑不改变认证绑定、代次或已核验快照。
- 原生 Win32 账户管理窗口：列表、名称、图标、颜色、任务栏显隐、排序、暂停/恢复、重新认证、添加、移除；默认登录账户只读，移除只解除应用绑定。
- 任务栏账户块：正常模式显示图标、名称、5h；简洁模式可省略名称；空间不足先缩短名称，再从尾部折叠为 `+N`；未知额度显示 `--`。
- 托盘契约：浮层正常时不注册常驻托盘图标；`Taskbar::attach` 失败时注册兜底图标。`CODEX_TASKBAR_FORCE_OVERLAY_FAILURE=1` 仅作为隔离测试 opt-in，默认行为不变。

### 本轮发现并修复

- 颜色红蓝互换：`premultiply` 错把 `COLORREF` 蓝通道写入像素红字节；修正后账户颜色、调色板颜色与自定义文字颜色按设计显示。
- Windows 11 XAML 任务栏按钮不被窗口类识别，账户块变宽后会压到系统按钮；新增 `free_columns` / `refined_band`，以 `PrintWindow` 像素细化空白带，失败时回退旧几何并按 1 秒节流缓存。
- 独立审查发现度量宽度求和可能溢出回绕、账户块全部跳过时缺少空内容兜底；两处均已修复并补测试。Reviewer 结论为有条件通过，条件项已处理。

### 自动化测试通过

- `cargo test --offline --target-dir target\batch-d-final`：109 passed、0 failed。
- `cargo clippy --offline --all-targets --target-dir target\batch-d-final -- -D warnings`：通过。
- `cargo build --offline --release --target-dir target\batch-d-final`：通过。
- `tools\test-tray.ps1 -Exe .\target\batch-d-final\release\codex-taskbar.exe`：`OverlayNormalNoTrayIcon`、`OverlayFailureTrayFallback`、`Registration`、`SingleInstance`、`ExitCleanup` 均为 Pass；`ExplorerRestart` 为 Not tested，脚本未以跳过或删除断言换取通过。
- `tools\test-rpc.ps1`：13/13 Pass；`tools\test-recovery.ps1`：两项 Pass；`tools\test-interaction.ps1`：`NativeMenu`、`LeftClickRefresh`、`AutoRefresh60s` Pass，`PendingRpcShutdownMs=8`。
- `tools\test-overlay-visibility.ps1`：五场景 Pass，`LongestBlankMs=0`、`MinColors=30`。
- `tools\test-multi-account-isolation.ps1`：在清除测试夹具环境变量的独立进程中 RESULT Pass，敏感命中 0、残留进程 0；`tools\test-account-connect-contract.ps1`：PASS。一次同进程编排因残留 `CODEX_TASKBAR_CLI=target\rpc-fixture.exe` 误用假 CLI 而失败，该次未计入通过证据。

### 实机验证通过

- 隔离环境含默认槽、5 个长名称托管账户及 6 个新增托管账户，共 12 个账户；全部通过真实账户管理界面操作，未直接改写账户文件。
- 悬停详情：账户状态、5h 与 Weekly 剩余、重置时刻、最后更新时间；默认平台块详情保持原样。
- 账户管理窗口：真实鼠标打开；名称编辑与重命名、内置图标与颜色、任务栏显隐、排序、暂停/恢复、重新认证、添加、移除均已操作；默认登录账户只读。
- 重名账户可按行分别操作，暂停其中一个不影响另一个。
- 暂停立即清除快照并停止采集，恢复后立即重新查询并恢复读数；移除只解除应用绑定，隔离目录与夹具状态文件保留。
- 重启后账户、名称、图标、颜色、顺序与显隐持久化，新进程重新核验认证并读回额度。
- 5 个长名称账户先统一缩短名称；账户块变宽后浮层左边缘仍位于任务栏按钮区右侧，实测按钮右缘约 466、浮层左边缘 478。
- 12 账户、正常模式、受限任务栏宽度下实际触发尾部 `+2`；浮层为 `490,1053 -> 1638,1075`。通过界面隐藏 `Codex 1` 至 `Codex 6` 后恢复为 `490,1053 -> 1686,1075`，尾部重新显示第 5 个长名称账户及额度，`+N` 消失。
- 简洁模式 6 账户：宽度由 1196 缩至 397；默认槽未知额度显示 `--`，其余账户显示图标与百分比，文字无重叠。
- 简洁模式 12 账户：浮层为 `490,1053 -> 1271,1075`；默认槽显示 `--`，其余 11 个账户显示图标与各自 5h 百分比，无重叠或截断。
- 简洁模式往返：切回正常模式后浮层恢复为 `490,1053 -> 1638,1075`，尾部 `+2` 重新出现。
- 多账户管理交互最终回归：真实打开管理窗口，真实选择、隐藏、重新显示 6 个账户，真实切换简洁模式并恢复。
- 正式环境恢复：最终回归后正式进程 PID `29404`，路径为 `target\release\codex-taskbar.exe`；`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 仍指向该正式路径；无候选或夹具进程残留。
- 收尾时发现任务栏 XAML 合成子窗口再次缺失，正式浮层窗口存在但屏幕区域为单色。经用户一次性授权重启 Explorer 后，任务栏恢复为 9 个子窗口，正式浮层屏幕取样为 30 种颜色。该次重启用于恢复环境；托盘兜底图标在 Explorer 重启后的脚本契约仍为 Not tested。
- 最终正式环境浮层可见性复跑：五场景 RESULT Pass；最长空白 129 ms（开始菜单开合，阈值 500 ms），其余场景 `LongestBlankMs=0`、`MinColors=29`。该次复跑未重启 Explorer、未改设置。

### 尚未验证

- 托盘兜底图标在 Explorer 重启后的自动恢复路径（`test-tray.ps1 -RestartExplorer` 未执行）。
- 不同 DPI、不同屏幕宽度、深浅主题未逐一实机验证。
- 睡眠唤醒和一般浮层重建未在批次 D 单独重做；本次只验证了环境故障后的 Explorer 重启恢复。
- 2 小时以上稳定性未做；Windows 10 未测。
- 真实浏览器登录和真实额度读取未在批次 D 执行。
- 第 7 次隔离账户添加曾超时，未继续重试；现有 12 个账户已满足本轮验收，该超时原因未验证。
- 批次 C 既有缺口继续保留：A 的读数和重置时刻未最终与官方页面对照；A 是否与默认账户相同未确认；异常回调、迟到结果、仅托管账户单账户场景、原生菜单完整目视和 2 小时以上稳定性未验证。
- OpenCode Go 真实额度与正式支持状态仍未验证。

### 收口状态

- 批次 D 已冻结，不继续扩展功能，进入日常维护阶段。
- 该收口阶段未替换正式 EXE、`dist\`、开机启动项和真实账户目录；未发布。正式替换在随后单独授权的一轮完成，见下一节。

## 批次 D 部署：正式 EXE 替换与实机验收（2026-12-14，已授权）

### 部署前核查

- 分支 `master`，HEAD `5cdc8b4`；工作区含批次 B/C/D 未提交改动（12 项修改、10 项新增）。生产源码最新修改时间为 `2026-12-14 12:45:11`，早于已验收候选构建时间 `12:48:45`，未发现验收后新增的未验证源码修改。
- 旧正式 EXE `target\release\codex-taskbar.exe`：608,256 字节，`2026-12-08 15:58:17`，SHA-256 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`；运行 PID `29404`；开机启动项 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\CodexTaskbar` 指向该路径。
- 正式账户目录 `%USERPROFILE%\AppData\Local\CodexTaskbar` 仅含 1 个默认槽账户（`accounts.json` 250 字节，无绑定），未读取、未修改 `auth.json`、Keyring 或任何认证内容。

### 构建与回归（独立目录 `target\deploy-d`）

- 工具链：`rustc 1.99.0`、`cargo 1.99.0`；未新增依赖，`Cargo.lock` 未变。
- `cargo test --offline --target-dir target\deploy-d`：109 passed、0 failed。
- `cargo clippy --offline --all-targets --target-dir target\deploy-d -- -D warnings`：通过。
- `cargo build --offline --release --target-dir target\deploy-d`：通过；候选 766,464 字节，SHA-256 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`。
- `tools\test-tray.ps1`：`OverlayNormalNoTrayIcon`、`OverlayFailureTrayFallback`、`Registration`、`SingleInstance`、`ExitCleanup` 均为 Pass；`ExplorerRestart` 为 Not tested。
- `tools\test-rpc.ps1`：13/13 Pass；`tools\test-recovery.ps1`：两项 Pass；`tools\test-interaction.ps1`：三项 Pass，`PendingRpcShutdownMs=9`。
- `tools\test-overlay-visibility.ps1`：五场景 Pass，`LongestBlankMs=0`、`MinColors=30`。
- `tools\test-multi-account-isolation.ps1`：RESULT Pass，敏感命中 0、残留进程 0；`tools\test-account-connect-contract.ps1`：PASS。

### 正式替换

- 旧版备份：`%USERPROFILE%\CodexTaskbar-Backup\20261214-142524\codex-taskbar-20261208-A53A91D2.exe`，608,256 字节，SHA-256 与旧正式版一致。
- 替换前仅停止正式 `codex-taskbar.exe`（PID `29404`）；未停止或修改用户自己的 `codex.exe`。
- 候选复制到 `target\release\codex-taskbar.exe` 后重新计算 SHA-256 为 `802AB85B4DB3DFD8690D3E751A02A36DEB5BADA9F08D6A70C423CC7AE70B8F40`，与候选一致。
- 替换时间 `2026-12-14 14:25`；启动后 PID `25584`，重复启动同一 EXE 在 5 秒内退出且实例数保持 1。
- 实机验收后做过一次正常退出测试并重新启动，当前正式进程 PID `4804`；开机启动项仍指向原正式路径，`dist\` 六个文件未改动。

### 实机验证通过（真实正式环境）

- 单实例、无重复进程；浮层窗口存在且可见，屏幕取样 29 种颜色，矩形 `999,1053 -> 1116,1075`（仅默认槽账户）。
- 真实额度缓存更新：5h 剩余 71%、Weekly 剩余 87%、可用重置 1；日志无凭据或响应原文。
- 正常退出：发送 `WM_CLOSE` 后进程在超时内退出，无残留 `codex-taskbar.exe`，且未新增遗留 `codex.exe` 子进程（前后 PID 集合一致：`19920,23092,30356,10352`）。

### 实机验证通过（同一正式二进制 + 隔离数据目录）

- 说明：用户本轮要求“不修改 `accounts.json`、Keyring 和真实认证目录”，而正式数据目录只有默认槽一个账户，因此多账户显示与管理的实机操作在会话 scratch 的隔离 `LOCALAPPDATA`（12 个隔离账户，离线夹具 CLI）上用同一已部署二进制完成。
- 任务栏账户块：12 个账户时正常模式显示 11 块 + 尾部 `+1`，浮层宽 1256。
- 账户管理窗口：真实右键浮层菜单 → 点击「账户管理…」打开，列表 12 行；默认账户显示「默认登录，由原有配置管理」且控件只读；其余账户显示图标、名称、5h 与 Weekly 读数及「监控中」。
- 任务栏显隐：真实点击 `Codex 6` 行并点击「任务栏显示」后，隔离 `accounts.json` 中该账户 `visible=false`，浮层宽度 1256 → 1216；再次点击恢复为 1256。
- 排序：真实点击「上移」/「下移」后隔离配置中的账户顺序随之改变，并可还原。
- 重命名：通过控件字符输入后点击「重命名」，隔离 `accounts.json` 中名称由 `Codex 1` 变为 `Codex 1 deploy`，随后还原为 `Codex 1`。使用跨进程 `WM_SETTEXT` 写入时应用读到旧文本，属自动化注入方式限制，不是产品缺陷；改用控件字符输入路径即生效。
- 关闭管理窗口后浮层恢复正常；隔离实例 `WM_CLOSE` 退出后无残留 `codex-taskbar.exe` 与夹具 CLI 进程。

### 本次未验证

- 正式数据目录下的多账户显示与管理：未在真实 `accounts.json` 新增或修改账户（按授权禁止），因此正式环境只验证了默认槽单账户显示。
- 简洁模式布局：本轮未复跑（批次 D 收口阶段已在同一源码上验证）。
- `tools\test-tray.ps1 -RestartExplorer` 托盘恢复分支仍未执行。
- 不同 DPI、屏幕宽度、深浅主题、睡眠唤醒、2 小时以上稳定性、Windows 10 未验证。
- 真实浏览器登录与真实额度数值的官方页面比对未在本轮执行。

### 回滚方式

1. 停止当前正式 `codex-taskbar.exe`。
2. 将 `%USERPROFILE%\CodexTaskbar-Backup\20261214-142524\codex-taskbar-20261208-A53A91D2.exe` 复制回 `target\release\codex-taskbar.exe`。
3. 校验 SHA-256 为 `A53A91D27FFFEB0D8827047219516C3657408D08220AF5042054433682242661`。
4. 重新启动该路径；`dist\`、开机启动项与账户目录无需改动。
