# 项目约束：Codex Taskbar

Windows 10/11 x64 原生托盘程序，显示 Codex 5h / Weekly 剩余额度，并提供任务栏额度浮层。OpenCode Go Provider 代码已完成但真实额度未验证，不得表述为正式支持；实际实现与验证状态以 `PROGRESS.md` 为准。

## 技术栈

- Rust stable + MSVC 工具链，目标 `x86_64-pc-windows-msvc`
- 静态 CRT（`.cargo/config.toml` 中 `+crt-static`），交付物不依赖 VC Runtime、WebView2、.NET、Node.js
- 仅使用 Win32 API，无 GUI 框架、无 Tauri、无 WebView
- 第三方来源与许可证见 `THIRD_PARTY_NOTICES.md`，新增依赖必须先核对许可证并更新该文件

## 构建环境

本机 cargo **不在 PATH 中**，命令前必须先加：

```powershell
$env:PATH="C:\Users\wy\.cargo\bin;$env:PATH"
cd "D:\Pi-agent-Projects\多agent状态栏额度"
```

## 标准验证流程

改动后至少执行前三项：

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

涉及托盘、调度、缓存、退避逻辑时，追加对应脚本：

```powershell
.\tools\test-rpc.ps1          # 13 种 RPC 场景模拟
.\tools\test-recovery.ps1     # 失败退避与自动恢复
.\tools\test-interaction.ps1  # 菜单、手动刷新、60 秒调度、查询中退出
.\tools\test-tray.ps1         # 原生托盘与单实例
.\tools\test-opencode.ps1     # OpenCode 阻塞、独立退避、阻塞中退出（本地黑洞代理，不联网）
.\tools\test-overlay-visibility.ps1   # 浮层可见性：点任务栏/点应用图标/开面板后不得出现空白帧
.\tools\measure.ps1 -Seconds 600   # 资源采样
```

`test-tray.ps1 -RestartExplorer` 会重启 Explorer，必须先保存用户桌面工作再执行。

注册表相关测试只允许操作独立测试键，不得开启真实开机启动项。

## 隐私与安全红线

- 不直接读取 `auth.json`，不保存、不记录、不输出 token、邮箱、账户 ID、完整 RPC 原文
- 日志只记录固定分类、耗时、错误码，不输出原始内容与 URL
- 不修改用户的 Codex 配置、系统代理、SakuraCat 或其他应用网络设置
- 不强制刷新登录凭据，不兑换额度重置机会，不发送模型请求
- 不扩大 CLI 子进程禁用范围到用户自己的 Codex 进程

改动任何涉及上述行为的功能，先向用户说明并取得确认。

## 代码约定

- 额度缺失一律表示"未知"，不得用 0 或 100 代替，不得按重置时刻推算本地恢复
- HTTP 状态码、RPC 错误码只在 CLI 提供时分类，缺失时保持"原因未知"
- 主图标只反映 5h 额度，Weekly 不替代主图标
- 缓存有效期 30 分钟，过期后主图标显示 `--`
- 保持单实例、无持续动画、无秒级轮询
- 最小改动：只改完成当前任务必需的位置，不顺手重构、不格式化无关代码
- 根因修复：先定位根因再改，不用特判或补丁掩盖症状，禁止在同一处反复叠加临时分支
- 模块隔离：平台协议细节只留在各自 Provider 模块，`worker`/`tray` 不得出现平台专属判断
- 回归优先：改动后必须执行「标准验证流程」；新增行为补测试，不删除测试、不放宽断言

## 文档维护

- 新增验证结果写入 `VALIDATION.md`，明确区分已验证与未验证
- 性能数据变化更新 `PERFORMANCE.md`，注明测试环境、时长与采样口径
- 实际状态变化更新 `PROGRESS.md`
- 不得把仅编码未验证的功能标记为已验证
- 交付物更新后同步 `dist\SHA256SUMS.txt`

## 交付约定

- 便携式单 EXE，放入 `dist\`
- 更新 `dist\` 时同步 `README.md`、`VALIDATION.md`、`PERFORMANCE.md`、`THIRD_PARTY_NOTICES.md` 副本
- 提交前 `cargo test` 与 `cargo clippy -D warnings` 必须通过

## 多 Agent 协作规范

协作模式：`auto`。分级调度、角色与模型绑定、委派流程、次数限制、上下文恢复等通用规则统一由全局 `~/.pi/agent/AGENTS.md` 第 16 节与 `agent-team` Skill 管理，本文件不再重复。

本项目附加约束：

- 涉及「隐私与安全红线」的行为，以及凭据处理、数据外发范围、敏感数据处理、日志脱敏规则的实质性变化，视为敏感变更，按 Skill 在实现后合并安排一次 `reviewer` 独立审查。
- 委派材料只提供完成任务所需的最小脱敏信息，不得包含 token、账户标识、`auth.json` 内容、完整 RPC 原文或原始敏感日志。
- 主 Agent 是唯一代码写入者，只读角色不修改文件；子 Agent 与本项目共用工具链，均须遵循本文件的验证、隐私与交付约定。
- 独立审查不能替代实测：`cargo test`、Clippy 与 `tools\` 脚本仍须实跑。阻塞性问题未解决或必需的独立审查未完成时，不标记验收通过。
- 不修改全局指令 `~/.pi/agent/AGENTS.md` 与已安装 Skill；协作约束只写在本项目内。
