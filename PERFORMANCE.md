# Release 性能实测

本报告保留 2026-10-02 的旧版实测。2026-10-12 额度故障诊断修复版为 509,440 字节，SHA-256：`FF7FE0A8772DF75EE1CA77AA2F927614395A35AD59302A4F41A0E2115C52FD6B`；未重新进行资源采样。下文的旧交付哈希和资源数值不适用于新版。

P3 构建（2026-11-27）：`target\release\codex-taskbar.exe` 为 556,544 字节（P2 构建 512,000 字节，+44,544；P3 首版 546,816 → P3-V 修复退出阻塞后 555,520 → 官方端点与 ISO 8601 解析后 556,544）。25 秒隔离目录短采样：Working Set 10.52 MiB、Private Bytes 1.74 MiB、线程 5、句柄 161；对照 P2 运行实例 9.67 MiB，增幅约 0.85 MiB，在「<2 MiB」优化目标内。该采样处于「未找到 Codex CLI」状态，未包含 CLI 子进程，不是长期采样；完整数据留 P4。

测试日期：2026-10-02。Windows 11 家庭版中文版，Build 26200，x64，96 DPI（100%）。Rust 1.99.0 / MSVC，Release `opt-level=s`、LTO、静态 CRT。Codex CLI `0.159.0-alpha.12.1`。

最终候选版本连续运行 600.34 秒，5 秒采样一次。稳定统计排除最初 30 秒，包含后台自动查询；本报告不是两小时耐久测试。测量候选 SHA-256：`1F4B51276DDBAE287935580A8CD2092C30597FA3358CDFA87821C4521DC350ED`。

## 内存

单位为 MiB（1 MiB = 1,048,576 字节）。Working Set 包含共享映射页，Private Bytes 单独报告，不以私有内存代替工作集。

| 对象 | 稳定段平均 Working Set | Peak Working Set |
|---|---:|---:|
| codex-taskbar.exe | 9.68 MiB | 9.81 MiB |
| codex app-server | 65.99 MiB | 94.87 MiB |
| 全部子进程，含 conhost | 72.95 MiB | 101.90 MiB* |
| 主程序＋完整子进程树 | 82.63 MiB | 未报告同时发生的瞬时峰值 |

主程序平均 Private Bytes：1.60 MiB。全部子进程平均 Private Bytes：21.80 MiB。

`*` 子进程峰值是采样时各进程 lifetime Peak Working Set 的合计上界，不代表各峰值同时发生。主程序和 app-server 的峰值使用对应进程的系统计数器。

最大子进程数：2，实际树为 `codex-taskbar.exe → codex.exe → conhost.exe`。全部计入链路指标。正常退出后残留子进程：0。

主程序达到本机 <15 MB Working Set 优化目标；整条链路显著高于 15 MB，主要成本来自 app-server。

## CPU 与启动

CPU 按单个逻辑核心的 100% 口径计算，不按整台电脑的逻辑核心数稀释。

- 主程序稳定段平均 CPU：系统进程计时器分辨率内为 0.00%。不代表严格没有执行任何指令。
- 子进程稳定段平均 CPU：0.058%。
- 全链路 5 秒采样窗口最高 CPU：1.22%。不是瞬时刷新峰值。
- 瞬时刷新 CPU 峰值：未验证。
- 启动至托盘注册被 API 检测：111 ms，检测间隔 20 ms；不等同于用户可见区域的显示时间。
- 首次新额度被采样器检测：5.49 秒，检测粒度约 5 秒；不等同于精确 RPC 延迟。
- RPC 等待中正常退出：隔离模拟测试约 8 ms。

EXE：497,664 字节，约 486 KiB。导入依赖只有 Windows 系统 DLL，不需要 VC Runtime、WebView2、.NET 或 Node.js。

## 优化证据

另有 600 秒基线：使用系统 GDI 字体，未关闭额度查询不需要的 CLI 服务。

| 指标 | 基线 | 最终候选 |
|---|---:|---:|
| 主程序平均 Working Set | 15.24 MiB | 9.68 MiB |
| 全链路平均 Working Set | 103.89 MiB | 82.63 MiB |
| 最大子进程数 | 7 | 2 |

改为运行时直接绘制数字笔画，避免加载系统字体引擎；仅对本工具的 CLI 子进程禁用 MCP/插件/Apps/工具宿主/daemon，以及 analytics/OTEL 输出。保留真实账户额度查询，未修改用户配置文件。

早期动态 CRT 构建的 `s`/`z` 体积比较为 397,312 / 373,760 字节。V1 保留 `s`；这不是完整的 `s`/`z` CPU 性能对比。静态 CRT 增加体积，但消除了额外 Runtime 依赖。

没有强制清空 Working Set，也没有把子进程移出统计以降低报告数字。

## 实机验收边界

- Explorer restart：当前 Windows 11 会话实际测试 Pass。
- 单实例：实际重复启动 Pass。
- 原生菜单：消息触发后确认原生菜单窗口可见；真实鼠标与完整视觉验收未完成。
- 手动/60秒刷新：隔离模拟服务测试 Pass，真实服务也验证多次刷新。
- Sleep / Wake：未验证。
- 实际断网/恢复：未验证。
- 实际登录后的开机启动：未验证；隔离注册表读写已通过。
- Windows 10、全部 DPI/主题、多显示器：未验证；五档图标位图已生成检查。
- 2 小时或更长运行：未验证。

10 分钟原始数据：`performance-candidate-600s.json` / `performance-candidate-600s.csv`。基线：`performance-font-baseline.json` / `performance-font-baseline.csv`。

在增加测试隔离后重新构建，交付 EXE 的业务逻辑、优化配置与尺寸保持一致；交付 SHA-256：`3FE23FCCCCB524EB1DD866D4A3E014BFEE4DFEBAAEAF3565DA602C0E726D4B51`。交付目录 EXE 的额外 75 秒复核数据为 `performance.json` / `performance-samples.csv`。

实际复核持续 77.36 秒：主程序平均 Working Set 10.29 MiB、峰值 10.34 MiB；app-server 平均 95.36 MiB；全链路平均 112.56 MiB。最大子进程数 2，退出残留子进程 0。托盘注册检测 116 ms，首次额度检测约 5.50 秒（采样分辨率 5 秒）。短测额度查询发生在预热期，CPU 计时未分辨出稳态增量；不代表没有 CPU 消耗。两轮 app-server 内存存在明显波动，不能承诺固定资源上限。

## 2026-11-27 P5 任务栏浮层对照（600 秒 ×2）

环境：Windows 11 家庭版 26200.9550，x64，1920×1080，96 DPI，Release 静态 CRT，EXE 602,624 字节。两轮各运行 600 秒，仅 `taskbar.mode` 不同，其余配置与查询节奏一致。

| 指标 | 仅托盘（mode=tray） | 托盘+浮层（mode=both） | 差值 |
|---|---|---|---|
| 主程序平均 Working Set | 15.26 MiB | 16.52 MiB | +1.25 MiB |
| 主程序峰值 Working Set | 15.67 MiB | 16.80 MiB | +1.13 MiB |
| 主程序平均 Private | 2.99 MiB | 3.36 MiB | +0.37 MiB |
| 主程序 CPU（单核折算） | 0.0249% | 0.0360% | +0.0111% |
| 全链路平均 Working Set | 76.82 MiB | 77.22 MiB | +0.40 MiB |
| 子进程数峰值 | 2 | 2 | 0 |
| 托盘注册检测 | 103 ms | 108 ms | +5 ms |
| 首次额度检测 | 10.50 s | 5.41 s | 见下 |
| 退出残留子进程 | 0 | 0 | 0 |

浮层带来的内存增幅约为平均 Working Set +1.25 MiB、Private +0.37 MiB，低于 3 MiB 的初步目标；CPU 增量 0.011%（单核折算）落在测量噪声与 5 秒采样粒度内，不宜当作精确值。两轮峰值与平均值差均小于 1.6 MiB，10 分钟窗口内未见持续增长趋势，但不足以判定长期稳定性。

首次额度检测 10.50 s 与 5.41 s 的差异来自 CLI 子进程冷启动与网络往返，与浮层无关（浮层只读已发布的额度数据，不发起请求）。子进程平均内存两轮相差约 0.85 MiB，属既有 worker 波动范围。

P3 版本记录的主程序平均 10.52 MiB 与本轮 15.26–16.52 MiB 不能直接比较：前者为 25 秒短测，本轮为 600 秒并包含完整额度查询周期。本轮用同长度的 tray / both 对照排除时长因素。

原始数据：`performance-p5-tray-600s.json`、`performance-p5-600s.json`。
