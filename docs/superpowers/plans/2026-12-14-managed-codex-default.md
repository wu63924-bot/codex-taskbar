# 托管 Codex 默认显示实现计划

> **For agentic workers:** 按本计划由主 Agent 逐项实施，结束后进行一次独立只读 Reviewer 审查。

**Goal:** 停止旧默认 Codex 槽自动采集与入口，让托管账户成为唯一默认额度来源，并支持每个托管账户同时显示 5h 和 Weekly。

**Architecture:** 保留磁盘上的 `legacy_codex` 记录及其凭据文件，不再创建或调度旧 `CodexProvider` 平台槽，也不在管理界面显示该旧槽。托管账户仍须本进程重新核验归属后才显示新快照；通过移除同步 legacy 查询阻塞改善首显，不绕过认证核验。将现有 `Presentation.windows` 接通账户 UI 与账户块渲染。

**Tech Stack:** Rust stable、Win32 API、现有 serde/windows-sys；不加依赖。

**Spec:** 用户已批准的方案（2026-12-14）：“彻底移除旧槽入口、托管账户未勾选 5h 和周额度时，显示图标与名称，不显示额度。”兼容默认：已有空窗口配置与新账户默认仅显示 5h；Weekly 可另选。

## 全局约束

- 不读取、删除或改写默认 Codex 认证、Keyring 或托管认证目录。
- `legacy_codex` 磁盘条目保留原样，但不再作为活动平台槽、菜单入口或账户管理行。
- 托管额度缓存仍须在当前进程完成 owner 核验后展示；不得使用跨进程稳定账户指纹。
- 主图标若进入托盘兜底，只显示托管账户的 5h 数值。
- 保持未知额度语义、单实例、Win32-only、静态 CRT；不增加依赖。

## 文件与职责

- `src/worker.rs`：移除 legacy CodexProvider slot；托管账户在 worker 启动循环中优先运行。
- `src/managed.rs`：暴露账户窗口选择，提供经校验的 `set_windows`；已有空配置按 5h 兼容默认读取。
- `src/account_ui.rs`：增加 5h、Weekly 两个托管账户复选框；旧默认槽不再列出。
- `src/taskbar.rs`：账户块按选择渲染 5h、Weekly；都未选时只显示图标和名称；简洁模式同样显示所选数值。
- `src/tray.rs`：清理依赖 legacy 平台槽的占位/菜单/提醒/详情路径；托盘兜底图标和通知改读首个可用托管账户 5h。
- `src/accounts.rs`：新托管账户默认窗口为 5h；读取既有空列表时由运行态兼容为 5h，不重写认证绑定。
- `src/PROGRESS.md` / `VALIDATION.md`：记录实现边界与验证状态。

## Review Focus

- 旧账户磁盘记录仍保留但不再触发 RPC；托管首查不再被 legacy CLI 阻塞。
- 无托管账户时所有 UI/API 空态安全，不伪造默认 Codex 平台额度。
- 单选、双选、零选窗口在普通/简洁布局均一致；零选只显示图标和名称。
- 多账户宽块仍走缩名与 `+N` 折叠，不覆盖系统任务栏按钮。
- 托盘兜底与通知不引用旧 `Views.codex`，并严格限于 5h。

## 实施步骤

### 1. 停用旧默认槽与优先托管查询

- 修改 `worker.rs`，不创建 legacy Codex/OpenCode 平台槽；worker 启动后先轮询托管账户并发布 UI 更新，再进入托管周期等待。
- 修改 `tray.rs`，删除旧平台槽的托盘连接入口和占位数据；空账户时显示空态而不是默认 GPT 块。
- 保留 `accounts.json` 中 legacy 记录与凭据目录，不做数据迁移或删除。
- 审核 `notify`、托盘兜底、详情与刷新调用点，确保不再依赖旧平台槽。

### 2. 接通托管窗口选择

- `AccountView` 提供窗口选择；`Monitor::set_windows(id, windows)` 只接受唯一且支持的 `five_hour`、`weekly`，沿用 `edit_display` 原子持久化。
- 新账户默认 `[five_hour]`；旧托管账户若存储为空，运行态兼容显示 `[five_hour]`，用户保存后才持久化新选择。
- 管理窗口增加“显示 5 小时”“显示本周”复选框；两者均未选合法且表示不显示额度数值。

### 3. 渲染账户选择窗口

- `AccountData` 携带窗口集合；`account_block` 按选择生成 5h 与 Weekly 数值。普通模式带标签，简洁模式只画所选数值。
- 空集合只画图标与名称；未知窗口值不显示、不推定。
- 既有缩名、`+N` 折叠规则保持生效。

### 4. 检查与交付

- 执行 Clippy 和 Release 构建；不执行测试套件（当前工具指令限制本轮不新增/运行测试）。
- 独立 Reviewer 检查实际差异、旧槽数据保留、托管首查顺序、窗口选择及空态。
- 更新进度与验证文档，明确代码/构建/实机分别状态；不构建/替换正式 EXE，不改正式账户数据。
