# V1 验证记录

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
