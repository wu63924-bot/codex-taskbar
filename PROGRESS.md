# 进度：Codex Taskbar

更新日期：2026-11-26

## 当前阶段

V1 功能完成，进入收尾与真机验收阶段。尚未对外发布，未打版本标签。

## 已完成并已验证

以下均为实际执行并取得结果，非计划项。

- 2026-11-26 本机复核：`cargo test` 17 项全部通过（1.51 s）
- 2026-11-26 本机复核：`cargo clippy --all-targets -- -D warnings` 通过，无警告
- 2026-11-26 本机复核：`dist\codex-taskbar.exe` 实际 SHA-256 为 `ff7fe0a8772df75ee1ca77aa2f927614395a35ad59302a4f41a0e2115c52fd6b`，与 `dist\SHA256SUMS.txt` 一致
- 2026-11-26 本机复核：交付 EXE 正在运行（单实例）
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

## 待办

1. 按优先级补真机验证：Win10、DPI/主题、睡眠唤醒、断网恢复、登录自启动
2. 决定后续方向：
   - A. 收尾 V1，补完真机验收后发 V1.0
   - B. 将额度查询能力接入 PI-Desktop（插件或状态栏）
3. 若走 B 方向，先做能力抽取设计，避免直接复用托盘 UI 代码

## 已知问题与风险

- 项目目录名「多agent状态栏额度」与代码名 `codex-taskbar` 不一致，新会话需先读本文件确认用途
- cargo 不在系统 PATH，脱离本文档的命令示例会执行失败
- 仓库根目录残留 `rustup-init.exe`、`vs_BuildTools.exe`、`icon-preview.bmp`，均已在 `.gitignore` 或可安全保留；如不需要可手动清理
- `PERFORMANCE.md` 混有多个历史候选版本的哈希与数值，引用时须核对版本

## 最近一次验证命令

```powershell
$env:PATH="C:\Users\wy\.cargo\bin;$env:PATH"
cd "D:\Pi-agent-Projects\多agent状态栏额度"
cargo test
cargo clippy --all-targets -- -D warnings
```

结果：通过。未执行 `cargo build --release`、`tools\` 下脚本与新增实机测试。
