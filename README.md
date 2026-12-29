# Codex Taskbar

在 Windows 任务栏看 **Codex 5 小时和每周剩余额度**，鼠标停一下就能看到各自的恢复时间。

`Windows 10 / 11 x64` [`单文件 EXE · 784 KB`](VALIDATION.md) [`主进程工作集 · 12.63 MiB¹`](PERFORMANCE.md) `无需额外运行库` [`MIT`](LICENSE)

**[下载 Windows x64 便携版](https://github.com/wu63924-bot/codex-taskbar/raw/refs/heads/main/dist/codex-taskbar.exe)** · [校验 SHA-256](dist/SHA256SUMS.txt) · [快速开始](#快速开始) · [操作说明](#操作说明) · [已知限制](#已知限制)

![模拟的 Windows 任务栏。示例账户的 5 小时额度剩余 72%，本周剩余 36%，悬停提示列出最后更新时间和两次恢复时间。](docs/assets/hero.png)

<video src="https://github.com/wu63924-bot/codex-taskbar/releases/download/promo-video-20261229/codex-taskbar-promo.mp4" controls width="100%"></video>

🎬 [观看 36 秒宣传视频](https://github.com/wu63924-bot/codex-taskbar/releases/tag/promo-video-20261229) · [Watch the 36s promo video](https://github.com/wu63924-bot/codex-taskbar/releases/tag/promo-video-20261229)


¹ [分发文件](VALIDATION.md)为 783,872 字节。12.63 MiB 来自 [Windows 11 同源版本的 10 次短时采样](PERFORMANCE.md)，仅计主进程，不含 Codex CLI 子进程。使用前需安装 **Codex CLI**。图中账户、额度和时间均为虚构示例。

## 开始长任务前，先看哪一档额度快用完了

5 小时额度还有七成，本周却只剩三成。把两个数放在一起，就知道该留意哪一个。写代码时不用来回切到控制台，也不用猜下一次什么时候恢复。

- **平时看数字，悬停看时间。** 浮层常驻主屏任务栏的空白处。窗口最大化时照常悬停，进入全屏后浮层会隐藏，鼠标停在原位置仍可唤出详情。
- **每个账户自己选。** 分别显示 5h、本周或两者，账户可改名、排序、暂停监控。空间不足时先缩短名称，再用 `+N` 收起其余账户。
- **需要时再提醒。** 可为首个可见托管账户的 5h 额度开启 20% 和 10% 两档提醒。低额度提醒、开机启动和单账户暖会话默认都关闭。

![模拟操作。普通悬停查看详情，进入全屏后浮层隐藏，移回原区域再次显示详情，移开指针后收起。](docs/assets/hover.gif)

## 快速开始

1. **确认能找到 Codex CLI。** 在 PowerShell 运行 `codex --version`。如果 CLI 装在其他目录，可按下方的[查找顺序](#找不到-codex-cli)指定路径。
2. **下载并运行。** 将 [codex-taskbar.exe](https://github.com/wu63924-bot/codex-taskbar/raw/refs/heads/main/dist/codex-taskbar.exe) 放到日常使用的文件夹。运行 `Get-FileHash .\codex-taskbar.exe -Algorithm SHA256`，与[校验文件](dist/SHA256SUMS.txt)核对后双击。程序本身无需安装 Rust、Node.js、.NET、WebView2 或 VC Runtime。
3. **添加账户。** 首次运行时，右键通知区域的托盘图标，选择「账户管理…」→「添加账户」，按浏览器提示登录。只监控在这里连接的账户，旧默认账户不会自动加入。
4. **选好要看的数字。** 在「账户管理」勾选「任务栏显示」，按需勾选「显示 5 小时」「显示本周」。首次查询成功后，鼠标停在数字上约 0.6 秒即可查看详情。

> **找不到托盘图标？** 浮层正常显示时，程序会收起常驻托盘图标。直接右键任务栏上的额度即可打开同一菜单。没有可显示内容或浮层创建失败时，托盘图标会提供操作入口。

## 操作说明

| 想做什么 | 操作 |
| --- | --- |
| 立即更新 | 左键单击浮层或托盘图标，连续点击会合并。也可右键选「立即刷新」，处于失败退避的托管账户仍按计划重试。 |
| 查看两档恢复时间 | 悬停查看剩余比例、恢复时间、监控状态和最后更新时间，移开收起。右键「额度详情」可打开独立窗口。 |
| 在全屏应用中查看 | 将鼠标移到原先显示额度的位置并停留。只弹出详情，不要求任务栏露出。退出全屏后浮层随窗口状态同步恢复。 |
| 更改账户 | 右键「账户管理…」设置名称、颜色、顺序和显示周期。「Codex 托管账户」子菜单可暂停、恢复、重新认证或断开。 |
| 开启提醒 | 右键「通知设置」→「低额度提醒」。只看首个可见托管账户的 5h，周额度和其他账户不触发这两档提醒。 |
| 随登录启动 | 右键「开机启动」。只使用当前用户的 HKCU Run 项，无需管理员权限。 |
| 关闭程序 | 右键「退出」。移动 EXE 前先退出旧实例，新位置启动后会修正已启用的启动项。删除 EXE 前请先关掉开机启动。 |

### 调整任务栏显示

右键「任务栏显示」可调整以下选项。切换显示方式复用同一份数据，不增加网络请求。

| 选项 | 效果 |
| --- | --- |
| 显示位置 | 居左、居中（默认）或居右。首次定位后尽量固定，遇到任务按钮或托盘图标时只移动必要的距离。 |
| 字号 | 10、12（默认）、14、16 四档，也可用「增大字号」「减小字号」逐档调整。 |
| 简洁模式 | 隐藏 `5h` 和 `周` 标签，有数值时也省略账户名，保留图标和所选百分比。 |
| 彩色额度 | 默认配色下，剩余 ≥ 50% 为绿，20% 至不足 50% 为黄，低于 20% 为红，未知为灰。关闭后已知数值统一用文字颜色。 |
| 背景透明度 | 完全透明、40%、70% 或不透明。完全透明时只有文字像素接收点击，空隙会点到任务栏。需要稳定点击时选 40% 或更高。 |
| 显示平台与平台顺序 | 供可选平台使用。托管账户的显隐和额度周期在「账户管理…」中单独设置。 |

### 看懂状态

| 图标 | 含义 |
| --- | --- |
| 数字 | 剩余百分比，向下取整。托盘优先显示首个可见托管账户的 5h，周额度不会顶替它。 |
| `--` | 未连接、缺少 CLI 或对应额度、缓存过期等。查看悬停提示或账户状态确认原因。 |
| `··` | 平台图标首次获取中。 |
| `!` | 平台获取失败且没有可用缓存。 |
| 数字加底线 | 平台使用缓存或处于异常状态，详见悬停提示。 |

托管账户没有可用的 5h 数据时，托盘显示 `--`。没有可见托管账户时才回退到可选平台图标。发送低额度通知需临时注册托盘图标，通常 30 秒后撤销，定时器创建失败时立即清除。

## 隐私与安全

**额度查询只读，不发送模型请求，不兑换重置机会。** Codex Taskbar 启动本机 `codex app-server --stdio`，通过 `account/read` 核对账户，通过 `account/rateLimits/read` 读取额度。登录和服务通信由 CLI 负责。

- 程序不读取 `auth.json` 的内容，不保存 token、完整账户响应或完整 RPC。托管账户使用隔离目录和 CLI 的 Keyring。CLI 返回的邮箱仅用于在内存中核对身份，不写入日志。
- 仅对本工具启动的 CLI 子进程关闭 analytics、OTEL 输出和额度读取不需要的 MCP、插件、Apps、工具宿主及自动 daemon 功能。不修改用户的 Codex 配置、其他 Codex 进程、SakuraCat 或系统代理，不强制刷新凭据。
- 额度查询沿用进程继承的代理环境。只有显式启用实验性的 OpenCode Go 后，程序才会通过 WinHTTP 请求该平台接口。

<details>
<summary>本机保存了什么？</summary>

数据位于 `%LOCALAPPDATA%\CodexTaskbar\`。

| 文件或目录 | 用途 |
| --- | --- |
| `settings.json` | 记录显示、通知、暖会话和可选平台设置，设置变更时写入。 |
| `accounts.json`、`account-cache/` | 托管账户的本地配置和逐账户额度缓存，不保存供应商账户 ID 或 token。 |
| `codex-accounts/` | 每个托管账户独立的 CLI 工作目录。移除账户只解除本应用的绑定，不删除外部账户与已保存的凭据。 |
| `cache-opencode.json` | 实验平台的独立缓存及 API key 的 FNV-1a 指纹，不保存密钥本身。 |
| `log.txt` | 上限 1 MB。记录状态、失败阶段、耗时、RPC 错误码、分类、重试次数及下次时间。只记录代理变量是否存在，不写入变量值、RPC 或 stderr 原文、token、邮箱、账户 ID 或 URL。 |
| 旧版 `cache.json` | 已停止读写，已有文件不会自动删除。 |

</details>

## 已知限制

- **目前只绑定主屏任务栏。** Windows 10、不同 DPI 与主题、多屏切换、睡眠唤醒、真实断网和登录后自启动仍需对应环境验收。
- 最大化与全屏悬停已有 Windows 11 单屏合成窗口验证。真实独占全屏游戏、视频、任务栏自动隐藏和系统弹出层交互仍待实测。浮层跟随系统通知和定时检查恢复，显示时机可能有差异。
- **OpenCode Go 尚未正式支持。** Provider 已实现，默认关闭。此前真实请求返回 HTTP 401，尚未与官方控制台比对百分比。实验时需设置 `OPENCODE_API_KEY` 并勾选「启用 OpenCode Go」。缓存、失败状态和退避独立，尚未实现 `NO_PROXY`，禁用时不请求该平台。

## 使用细节与排查

### 找不到 Codex CLI

依次检查 `CODEX_TASKBAR_CLI` 指定的完整文件路径、`PATH` 中的 `codex.exe`、桌面客户端的 `%LOCALAPPDATA%\OpenAI\Codex\bin` 子目录，最后检查 `%APPDATA%\npm\node_modules\@openai\codex` 和 `%USERPROFILE%\.codex` 下的原生二进制候选路径。第一项无效时会继续查找。环境变量改动后，退出并重新打开本工具。

### 额度为什么没更新

1. **先看最后更新时间。** 默认成功后等待 60 秒再查，实际间隔还包括 RPC 耗时。需要时可左键刷新，启用暖会话后指定账户在活动期可缩短至 30 秒。窗口状态检测与额度查询分开，不会每秒请求额度。通用调度器为平台推送预留了 15 秒的自动刷新间隔下限，当前托管账户和可选平台均未启用推送刷新。
2. **再看缓存。** 托管账户缓存有效期为 30 分钟，过期后显示 `--`。平台提示可保留上次成功时间和最后已知值，使用缓存时优先标明更新时间。周额度单独显示，平台提示会注明本周额度耗尽。到达恢复时刻后仍需收到新数据，程序不会自行填入 100%。
3. **检查账户状态。** 普通失败依次等待 60、120、300 秒再试，成功后恢复正常周期。HTTP 403 和可重试的认证错误至少等待 300 秒，有效的数字 `Retry-After` 作为等待下限。托管账户确认认证失效后会清除旧缓存、停止自动查询，需重新连接。
4. **查看错误分类。** 可区分 HTTP 401、403、429、网络超时、代理连接失败和响应格式异常。CLI 未提供足够信息时保留「原因未知」，不猜测状态码。

### 暖会话适合什么时候开

频繁查看同一账户时，可以让 CLI 保持就绪，减少重复启动的开销。右键「Codex 托管账户」→「暖会话」，先选「指定」账户，再勾选「启用暖会话（仅指定账户）」。

| 使用方式 | 刷新与开销 |
| --- | --- |
| 默认关闭 | 正常查询成功后等待 60 秒，不为账户常驻 CLI。 |
| 启用暖会话 | 仅指定的健康账户可复用 CLI。交互后的 60 秒内可按 30 秒刷新，其他账户仍走原流程，失败退避保持不变。 |
| 取舍 | [历史隔离对照实验](PERFORMANCE.md)中，60 秒周期下平均查询延迟由约 6.87 秒降至 2.29 秒，含 CLI 的平均总工作集由约 24.0 MiB 增至 64.2 MiB。活动期改为 30 秒时，额度 RPC 次数约翻倍。 |

暖会话空闲 120 秒或达到 30 分钟上限会回收。关闭、暂停、断开、登录、重新授权、换绑、退出或认证失效时也会销毁会话并回收对应子进程。

<details>
<summary>暖会话如何核验账户？哪些情况还没测过？</summary>

查询前后核验隔离目录、`account/read` 返回的账户归属和 `secrets\codex_auth.age` 的元数据。只检查文件长度与修改时间，不读凭据内容。标记变化或不可观测时停止复用，回退到冷查询。冷重试发现账户归属发生变化会清除缓存并要求重新连接。升级 CLI 后需重新核对认证缓存行为。

历史测试中，同一账户真实重登曾触发 RPC 401、暖会话销毁和冷重试恢复。认证标记变化路径有离线测试与合成窗口验证。不同账户真实换绑、真实登出、最终版本真实重登全流程及暖会话下的 `ExplorerRestart` 仍待验证。各版本的部署与回滚记录见 [VALIDATION.md](VALIDATION.md)。

</details>

<details>
<summary>全屏时如何检测悬停和遮挡？</summary>

悬停提示为自绘分层窗口 `CodexTaskbar.QuotaTip`。全屏抑制状态下，宿主沿用 100 ms 的窗口看门狗，按隐藏前的浮层区域判断停留，移出即收起。普通窗口遮挡提示时会限频重新置顶，不主动抢焦点。系统菜单等允许覆盖提示。旧系统 Tooltip 路径已移除，曾在本机 comctl32 v5.82 下遇到 `TTM_ADDTOOLW` 失败及残留窗口引发的崩溃。

</details>

## 构建与验证

安装 Rust stable（`x86_64-pc-windows-msvc`）、MSVC C++ Build Tools 和 Windows SDK。在项目根目录打开 PowerShell 运行以下命令。仓库的 `.cargo/config.toml` 已启用静态 CRT。

```powershell
$env:PATH="$HOME\.cargo\bin;$env:PATH"
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release --locked
```

构建产物位于 `.\target\release\codex-taskbar.exe`。注册表测试只使用独立测试键，不开启真实启动项。限制 HKCU 访问的沙箱可能拒绝该测试。自动化结果、实机范围和资源采样口径分别见 [验证记录](VALIDATION.md) 和 [性能报告](PERFORMANCE.md)。

<details>
<summary>专项回归与资源采样命令</summary>

请在独立的 Windows 测试环境中运行。先退出已有监控实例，另开 PowerShell 窗口，在启动测试版前执行以下命令，避免把已开启的登录启动项指向测试版路径。

```powershell
$env:CODEX_TASKBAR_SKIP_STARTUP_REPAIR = '1'
```

选择需要的项目单独执行。部分脚本退出时会清理环境变量，启动下一项前请重新设置。

| 命令 | 适用范围 |
| --- | --- |
| `.\tools\test-rpc.ps1` | 用夹具模拟正常、噪声、未登录、HTTP 错误、代理或网络错误、格式异常、崩溃、超时及 CLI 缺失。 |
| `.\tools\test-interaction.ps1` | 隔离账户与缓存，检查原生菜单、手动刷新、60 秒调度和查询中退出。 |
| `.\tools\test-tray.ps1` | 原生托盘、浮层和单实例。 |
| `.\tools\test-overlay-visibility.ps1` | 先启动隔离测试实例并确认浮层可见。脚本会移动鼠标、点击任务栏并发送按键。 |
| `.\tools\test-opencode.ps1` | 本地黑洞代理模拟可选平台阻塞和退出。其旧 Codex 采样指标不能证明托管账户行为。 |
| `cargo run --example icon-preview` | 使用实际图标绘制代码生成五档尺寸、两倍放大的 BMP。 |

**历史脚本。** `.\tools\test-recovery.ps1` 依赖旧默认账户和 `cache.json` 检查 60 秒退避恢复。`.\tools\measure.ps1 -Seconds 600` 可采样主进程与子进程树，但其首次额度和启动计时依赖旧缓存与常驻托盘。两者都不能直接验收当前托管账户的恢复及首帧。

**单独操作。** `.\tools\test-tray.ps1 -RestartExplorer` 会强制重启当前会话的 Explorer。仅在确需验证此场景且已保存工作时执行。

</details>

## 来源与许可

本项目采用 [MIT 许可证](LICENSE)。第三方组件与许可见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

额度服务行为参考 MIT 开源项目 [returnk/codex-usage-badge](https://github.com/returnk/codex-usage-badge/tree/fecb108c817c7d0a529c683e9ebc608d001f6ebf)，检查基线为 `fecb108c817c7d0a529c683e9ebc608d001f6ebf`。本项目未携带其 Tauri、WPF、WebView、UI Automation 或胶囊窗口模块。协议参考 [OpenAI App Server 文档](https://learn.chatgpt.com/docs/app-server)。
