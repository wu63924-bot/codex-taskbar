# Codex Taskbar V1

Windows 10/11 x64 原生额度托盘工具。Rust + Win32，主图标显示主平台（默认 Codex）的 5 小时剩余额度；每周/每月额度与重置时间放在系统 Tooltip 和原生菜单中。P3 起支持 Codex 与 OpenCode Go 双平台，默认只启用 Codex。

## 运行

双击 `dist\codex-taskbar.exe`。不需要 Rust、Node.js、.NET、WebView2 或 VC Runtime。需要本机已经安装且登录的 Codex CLI。

图标可能被 Windows 放入托盘折叠菜单。请在任务栏设置中允许 Codex Taskbar 显示，或者将它拖至可见区域。

- 左键：立即刷新；并发点击合并。
- Hover：5h/Weekly 剩余、重置时间及缓存状态。
- 右键：立即刷新、开机启动、启用 OpenCode Go、主图标平台、通知设置、关于、退出。
- 开机启动与通知默认关闭。启动项存于当前用户 HKCU Run，无需管理员权限。
- 删除便携程序前，关闭“开机启动”。直接删除 EXE 后，程序无法自行清理启动项。
- 移动程序后运行新位置的 EXE，会修正已启用的启动项；先退出旧实例。

## 状态

| 图标 | 含义 |
|---|---|
| 数字 | 5h 剩余百分比，向下取整 |
| `··` | 首次获取中 |
| `--` | 未登录、CLI 不存在、缺少 5h 窗口或缓存过期；原因见 Tooltip |
| `!` | 无缓存的获取失败 |
| 数字加底线 | 缓存或异常状态；以 Tooltip 为准 |

Weekly 不替代主图标，也不会将 5h 数值强行改成 Weekly 数值。Weekly 耗尽时 Tooltip 单独提示。

缓存有效边界为 30 分钟。超过后主图标显示 `--`，Tooltip 显示最后已知值与成功时间。重置时刻不是本地恢复到 100% 的依据。

## 额度读取与隐私

Codex 部分通过 `codex app-server --stdio` 的 `account/read` 和 `account/rateLimits/read` 只读查询。工具不直接读取 `auth.json`，不保存 token、完整账户响应或完整 RPC，不发送模型请求、不兑换重置机会。Codex 额度不直接访问网络；只有启用 OpenCode Go 后，程序才用 WinHTTP 直连开放接口。CLI 自身管理登录并可能访问额度服务。

仅对本工具启动的 CLI 子进程关闭 analytics、OTEL 输出，以及额度读取不需要的 MCP、插件、Apps、工具宿主和自动 daemon 功能。不会修改用户的 Codex 配置文件或其他正在运行的 Codex 进程。

默认每次成功查询后等待 60 秒。额度通知会合并触发提前刷新，自动通知刷新最短间隔为 15 秒；RPC 耗时可能增加实际间隔。失败重试为 60/120/300 秒，认证失效和 HTTP 403 至少等待 300 秒；RPC 提供数字 Retry-After 时，等待时间不会短于该值。成功后自动恢复正常刷新。主线程等待 Win32 消息，后台等待事件和截止时间，没有持续动画、窗口扫描或秒级轮询。

错误提示区分 HTTP 401、403、429、网络超时、代理连接失败及响应格式异常。CLI 未提供足够信息时明确显示原因未知，不猜测 HTTP 状态。缓存更新时间放在 Tooltip 前部；认证失效时停止展示账户未核实的旧额度。工具沿用自身进程继承的代理变量，不修改 SakuraCat、Windows 系统代理或其他应用的网络配置，也不强制刷新登录凭据。

CLI 查找顺序：`CODEX_TASKBAR_CLI` 完整路径、PATH 中的 `codex.exe`、桌面客户端 bin 目录、有限 npm 原生二进制候选路径。环境变量无效时继续查找其他位置。

本地数据位于 `%LOCALAPPDATA%\CodexTaskbar\`：

- `settings.json`：通知设置，仅更改设置时写入。
- `cache.json`：额度、重置时间、非凭据账户指纹，最长每分钟写入一次。
- `log.txt`：状态变化、失败请求阶段/耗时/RPC 错误码/分类、重试次数与下次时间，上限 1 MB。仅记录代理变量是否存在，不输出其值；RPC 和 stderr 仅记录固定分类，不输出原始内容、Token、邮箱、账户 ID 或 URL。
- `cache-opencode.json`：OpenCode Go 额度（含月度窗口）与 API key 的 FNV-1a 指纹，不保存密钥。

## 多平台（P3）

默认只显示 Codex，行为与 P2 完全一致（主图标 `Codex Usage`、Tooltip 首行不变）。启用 OpenCode Go 需要两步：

1. 设置用户环境变量 `OPENCODE_API_KEY`（程序不读取、不落盘真实密钥，只保存其指纹）。
2. 右键菜单勾选「启用 OpenCode Go」；未检测到变量时会提示并拒绝启用。

启用后：主图标显示「主图标平台」所选平台的 5 小时剩余；Tooltip 先给每个平台一行摘要（5小时/本周/本月），再展开主平台明细，总长不超过 127 个 UTF-16 码元；菜单按平台分组，主平台的重要信息在前。两个平台各自独立失败计数、独立退避与独立缓存，禁用平台不发起任何网络请求。

OpenCode Go 的接口字段与百分比方向只按第三方资料实现，**尚未用真实账户验收**，因此不视为正式支持；`NO_PROXY` 未实现。HTTPS 请求进行中关闭程序时，程序最多等待 200 ms 后退出（实测 220 ms），不会因网络超时卡住。

## 构建与验证

开发环境使用 Rust stable、MSVC C++ Build Tools、Windows SDK：

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

注册表测试需要允许访问 HKCU 的普通用户环境，沙箱可能拒绝访问。测试只创建独立测试键，不开启真实启动项。

```powershell
# 模拟正常、噪声、未登录、HTTP 错误、代理/网络错误、格式异常、崩溃、超时及 CLI 缺失
.\tools\test-rpc.ps1

# 关闭已有监控后，验证失败退避 60 秒再自动恢复；缓存与日志隔离
.\tools\test-recovery.ps1

# 隔离缓存下的原生菜单、手动刷新、60秒调度和查询中退出
.\tools\test-interaction.ps1

# 原生托盘和单实例
.\tools\test-tray.ps1

# 此选项会重启当前会话的 Explorer，应先保存资源管理器中的工作
.\tools\test-tray.ps1 -RestartExplorer

# Release 主程序及完整子进程树资源采样
.\tools\measure.ps1 -Seconds 600

# 实际图标绘制代码的五档尺寸预览，输出放大两倍的 BMP
cargo run --example icon-preview
```

结果与验收边界见 `VALIDATION.md`、`PERFORMANCE.md`。Windows 10、全部 DPI/主题、多显示器、真实睡眠/唤醒、真实断网及登录后自启动，必须经过对应环境测试才可标记通过。

## 任务栏额度显示（P5）

程序只在任务栏中间空白区显示额度，不注册系统托盘图标；所有设置从浮层的右键菜单打开。唯一例外是浮层窗口创建失败时注册一个托盘图标作为兜底入口，避免程序无法操作。

同一子菜单可调整：

| 项目 | 可选值 |
|---|---|
| 显示位置 | 居左 / 居中（默认）/ 居右；只决定首次定位，之后位置固定，仅在会被任务按钮或托盘图标遮住时让最小距离 |
| 字体大小 | 10 号 / 12 号（默认）/ 14 号 / 16 号，另有「增大字号」「减小字号」逐档调整 |
| 简洁模式 | 只显示数值，隐藏 `5h`/`周`/`月` 标签 |
| 彩色额度 | 关掉后所有数值使用统一文字颜色 |
| 背景透明度 | 完全透明 / 40% / 70% / 不透明 |
| 显示平台 | 单独隐藏 Codex 或 OpenCode Go |
| 平台顺序 | 指定哪个平台在前 |

浮层交互：左键立即刷新额度，右键打开设置菜单（内含「额度详情」），悬停显示各周期恢复时间与最后更新时间。任务栏自动隐藏且滑出、独占全屏游戏、演示模式，以及前台窗口铺满整屏（无边框全屏游戏、浏览器 F11 全屏、全屏视频）时，浮层会在 5 秒内销毁窗口并释放其位图与字体，退出全屏后 5 秒内重建；识别不到任务栏布局或绘制失败时隐藏。

注意：背景透明度选「完全透明」时，浮层只有文字像素接收鼠标，点在文字之间的空隙会落到任务栏本身。需要稳定点击时把透明度调回 40% 以上。

悬停提示是自绘分层窗口（`CodexTaskbar.QuotaTip`）：鼠标停在浮层上约 0.6 秒后在浮层上方显示各周期剩余与恢复时间，移开即隐藏。系统 tooltip 路径已移除——本机 comctl32 v5.82 下 `TTM_ADDTOOLW` 恒失败，且残留窗口会在鼠标消息下崩溃。

颜色规则：剩余 ≥50% 绿、20–49% 黄、<20% 红、未知或缓存过期灰。所有数值来自同一份额度快照，切换显示模式不会增加网络请求。

当前只绑定主显示器任务栏；副屏任务栏尚未适配。

## 来源

额度服务行为参考 MIT 开源项目 [returnk/codex-usage-badge](https://github.com/returnk/codex-usage-badge)，检查基线为 `fecb108c817c7d0a529c683e9ebc608d001f6ebf`。此项目未携带其 Tauri、WPF、WebView、UI Automation 或胶囊窗口模块。

协议参考 [OpenAI App Server 文档](https://learn.chatgpt.com/docs/app-server)。
