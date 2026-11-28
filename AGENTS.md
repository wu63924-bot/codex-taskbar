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

## Agent 协作（agent-team Skill）

以上全部规范继续有效。本节只追加协作流程，不改变技术栈、验证要求、隐私红线与交付约定。

### 自动加载

- 每个新会话先按全局规范完成初始化（caveman 等），随后用 `Skill` 工具加载 `agent-team`；加载失败则读取 `C:\Users\wy\.agents\skills\agent-team\SKILL.md`；两者都不可用时说明原因，再按单 Agent 规则继续。
- 加载规则不等于启动子 Agent。默认单个主 Agent 工作，仅在判定为 M/L 级任务时才委派。
- 不修改全局指令 `~/.pi/agent/AGENTS.md`，协作规则只写在本项目内。

### 分级调度

| 等级 | 判定 | 协作方式 |
|---|---|---|
| S | 改文档、调文案、单文件小修、明确的一行修复 | 主 Agent 独立完成，不委派 |
| M | 多文件普通功能、局部逻辑调整、方案已明确的修复 | 主 Agent 实现与测试，按风险最多选 1 个子 Agent |
| L | 根因不明、涉及 `codex.rs`/`worker.rs`/`tray.rs` 交互、认证或隐私行为发生实质性变化、反复修复失败、重要回归风险 | architect → 主 Agent 实现与测试 → reviewer → 验收 |

动手前用一句话说明分级理由。证据不足、拿不准等级时按 S 处理，先自行查证再决定是否升级。

### 串行与配额

- 默认串行协作：同一时刻最多 1 个子 Agent；`Task` 后需要结果时用 `TaskWait` 收集，不并发起第二个子 Agent。
- 主 Agent 是唯一修改业务代码的角色；architect 与 reviewer 只使用只读工具。
- 单个复杂任务默认至多 1 次 architect 委派、1 次 reviewer 委派、1 次针对修复点的复审；超出须先取得用户授权。
- 简单任务、单文件查询、几行改动不得开子 Agent；禁止递归委派与机械轮询。

### 子 Agent 输入边界

- 只提供任务目标、相关文件路径、必要的脱敏证据、已知约束与期望产出。
- 不得传递 token、邮箱、账户 ID、完整 RPC 原文、`auth.json` 内容或日志原始行；日志只能给固定分类字段。
- 不把整个仓库或完整会话历史复制给子 Agent。

### 与既有流程的衔接

- 验证仍按「标准验证流程」执行；子 Agent 的结论不能替代 `cargo test`、Clippy 与 `tools\` 脚本实跑。
- reviewer 结论区分「必须修复」与「可选优化」；只处理范围内的必须项，不借审查扩大改动范围。
- 文档按「文档维护」节更新，不得把仅编码未验证的功能标记为已验证。
- 委派失败（401、429、超时、子 Agent 不可用）时报告阶段与错误，先核查已有委派状态，不重复创建；必要时回到单 Agent 完成，并在汇报中说明。
- 汇报中写明是否实际委派、角色与结论；未委派须说明原因，不得虚构子 Agent 结果。
