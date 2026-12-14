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


## 多 Agent 协作（MUST）

- 协作模式：`auto`，使用全局 `agent-team` Skill 管理多 Agent 工作流程。
- 每次开发任务开始时，主 Agent 自动判断 S/M/L 等级，并简要说明判定理由及协作方式，不要求用户重复授权。
- S 级：主 Agent 独立完成，不委派。
- M 级：主 Agent 负责开发，根据实际风险决定是否委派 Reviewer。
- L 级：必须按照 Architect → Main Agent → Reviewer 串行执行，不得跳过角色或并行执行。

### 协作约束

1. 主 Agent 是唯一代码写入者。
2. Architect、Reviewer 默认只读。
3. 同一工作树同一时刻只能有一名写入者。
4. 优先复用项目现有文档、Skill 和测试体系。
5. 不为简单任务强行启动多个 Agent。
6. 不得为了节省额度或加快交付擅自降低任务等级。
7. 相关功能和缺陷尽量合并为一个开发批次。
8. 批次内执行必要的定向测试，批次结束后统一执行回归测试、独立审查和验收。
9. Reviewer 必须审查真实代码差异，不得以测试通过代替独立审查。
10. 只有重大架构风险、严重数据安全问题或超出授权范围时才暂停。
11. 未完成规定的独立审查，不得标记全面验收通过。
12. 达到交付目标后停止开发，进入维护阶段。

具体分级标准、角色配置、委派流程、失败处理和最终汇报格式遵循全局 `agent-team` Skill。

项目原有的 Git、安全、数据保护、测试和发布规则继续有效，不得因引入多 Agent 而削弱。
