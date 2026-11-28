# 项目约束：Codex Taskbar

Windows 10/11 x64 原生托盘程序，显示 Codex 5h / Weekly 剩余额度。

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

以上全部规范继续有效。本节只追加协作流程，不改变技术栈、验证要求、隐私红线与交付约定。

- 每个新会话先按全局规范完成初始化，随后用 `Skill` 工具实际加载 `agent-team`；加载失败则读取 `C:\Users\wy\.agents\skills\agent-team\SKILL.md`；两者都不可用时说明原因，再按单 Agent 规则继续。加载 Skill 不等于启动子 Agent，默认由主 Agent 独立完成。
- 主模型由客户端配置决定，不擅自切换。仅当模型选择影响实际委派或任务要求时说明。
- 不修改全局指令 `~/.pi/agent/AGENTS.md`，协作规则只写在本项目内。

### 分级调度

- **S 级：** 简单答疑、文档修改、局部小修和常规检查，由主 Agent 独立完成，不委派。
- **M 级：** 方案明确的功能开发或修复，由主 Agent 实现和测试。仅在有明确收益时，按风险选用一个子 Agent：需要比较方案时选 `architect`，需要独立检查回归风险时选 `reviewer`。
- **L 级：** 涉及核心架构取舍、改变跨模块契约或存在重大回归风险时，按 `architect` 只读分析 → 主 Agent 实现与测试 → `reviewer` 独立审查 → 主 Agent 验收执行。普通跨模块修改不自动升为 L 级。
- **敏感变更单独触发审查：** 凭据或认证处理、数据外发范围、敏感数据处理或日志脱敏规则发生实质性变化时，安排一次 `reviewer` 独立审查。仅命中此条件时不必额外调用 `architect`；若已安排独立审查，合并为同一轮。

### 委派与验收边界

- 默认串行，同一时刻最多运行一个子 Agent，不递归委派。主 Agent 是唯一代码写入者；`architect` 和 `reviewer` 只读，不修改文件。
- 委派说明包含项目路径、具体问题、允许范围、必要证据和预期输出。只提供完成任务所需的脱敏上下文，不传密钥、`auth.json` 内容、原始敏感日志或完整 RPC 原文。
- 单项任务默认最多一次架构分析、一次独立审查。主 Agent 核对结论，修复范围内的具体问题并复测，不自动发起复审。确需额外独立审查时，说明理由并取得用户同意。
- 审查不能替代实测：`cargo test`、Clippy 与 `tools\` 脚本仍须实跑。阻塞性问题未解决，或必需的独立审查未完成，不标记为验收通过。
- 上下文压缩后若协作规则丢失，重新加载 `agent-team`。Skill 或子 Agent 不可用时如实报告；主 Agent 继续可独立完成的工作，明确标注未完成的审查，不模拟委派结果。
- 所有 Agent 均须遵循本项目现有的开发、测试、数据保护与 Git 管理规范。
