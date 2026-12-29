use crate::{
    account_ui::glyph_of,
    accounts::AccountId,
    codex,
    icon::{self, Icon},
    provider::{QuotaSnapshot, window_kind},
    taskbar::{AccountData, PlatformData, Taskbar, WindowData},
    worker::{Views, Worker},
};
use std::{
    collections::BTreeMap,
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::FileTimeToLocalFileTime,
    System::{LibraryLoader::GetModuleHandleW, Time::FileTimeToSystemTime},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_sys::Win32::{
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect},
    UI::HiDpi::*,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

/// 浮层可能被提到 topmost 组顶的任务栏盖住；前台窗口变化时向宿主投递该消息做补偿。
///
/// 用事件而不是定时轮询：点击任务栏、打开任务栏弹出层都会更换前台窗口，正好覆盖全部触发场景。
const LIFT: u32 = WM_APP + 5;
/// 宿主窗口句柄：事件回调运行在本进程消息泵所在线程，用它把补偿请求投回消息队列。
static HOST: AtomicIsize = AtomicIsize::new(0);

const CALLBACK: u32 = WM_APP + 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
pub const UPDATE: u32 = WM_APP + 2;
const REFRESH: usize = 100;
const STARTUP: usize = 101;
const NOTIFICATIONS: usize = 102;
const ABOUT: usize = 103;
const EXIT: usize = 104;
const DETAILS: usize = 106;
const ENABLE_OPENCODE: usize = 105;
const CONNECT_CODEX: usize = 107;
const CANCEL_CONNECTION: usize = 108;
/// 打开原生账户管理窗口。
const ACCOUNTS: usize = 109;
const ACCOUNT_ACTION_BASE: usize = 1000;
const WARM_ENABLE: usize = 190;
const WARM_ACCOUNT_BASE: usize = 200;
const WARM_ACCOUNT_END: usize = WARM_ACCOUNT_BASE + 127;
/// 图标窗口选项的菜单标识：每平台预留 10 个位置，顺序同 `supported_windows`。
const WINDOW_CODEX: usize = 120;
const WINDOW_OPENCODE: usize = 130;
const WINDOW_CODEX_END: usize = WINDOW_CODEX + 9;
const WINDOW_OPENCODE_END: usize = WINDOW_OPENCODE + 9;
/// 通知区域提示文本上限（UTF-16 码元）。
const TIP_LIMIT: usize = 127;
/// 任务栏浮层的菜单标识。
const TASKBAR_LEFT: usize = 145;
const TASKBAR_CENTER: usize = 146;
const TASKBAR_RIGHT: usize = 147;
const TASKBAR_FONT_10: usize = 150;
const TASKBAR_FONT_12: usize = 151;
const TASKBAR_FONT_14: usize = 152;
const TASKBAR_FONT_16: usize = 153;
const TASKBAR_FONT_UP: usize = 148;
const TASKBAR_FONT_DOWN: usize = 149;
const TASKBAR_COMPACT: usize = 155;
const TASKBAR_COLORS: usize = 156;
const TASKBAR_ALPHA_0: usize = 160;
const TASKBAR_ALPHA_40: usize = 161;
const TASKBAR_ALPHA_70: usize = 162;
const TASKBAR_ALPHA_100: usize = 163;
const TASKBAR_PLATFORM_BASE: usize = 170;
const TASKBAR_ORDER_BASE: usize = 180;
const TASKBAR_PLATFORM_END: usize = TASKBAR_PLATFORM_BASE + 3;
const TASKBAR_ORDER_END: usize = TASKBAR_ORDER_BASE + 3;
/// 抑制条件必须连续成立这么久才隐藏浮层并保留悬停路径，用来吸收全屏判定与自动隐藏的瞬时抖动。
const SUPPRESS_DWELL: Duration = Duration::from_millis(1500);
/// 空白自愈看门狗的检查周期（毫秒）：DWM 丢弃分层表面后只要几百毫秒就能被发现并补帧。
const OVERLAY_WATCH_MS: u32 = 100;
/// 任务栏浮层的兜底校验周期（毫秒）：几何、自动隐藏与全屏状态。
const TASKBAR_CHECK_MS: u32 = 5000;
/// 临时通知图标的存活时长（毫秒）：气泡必须经由已注册图标发送，发送后保留这么久再撤销，
/// 保证气泡显示完整，同时平时不占用托盘隐藏区。
const NOTICE_ICON_MS: u32 = 30_000;
/// 临时通知图标的撤销定时器标识。
const NOTICE_ICON_TIMER: usize = 7;
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[derive(Clone, Default)]
pub struct View {
    pub snapshot: Option<QuotaSnapshot>,
    pub error: Option<String>,
    pub unverified_cache: bool,
}
impl View {
    pub fn usable(&self, now: u64) -> Option<&QuotaSnapshot> {
        self.snapshot
            .as_ref()
            .filter(|s| now >= s.fetched_at && now - s.fetched_at <= 1800)
    }
    /// 指定窗口的图标文本；窗口缺失时按可用性回退到占位符。
    pub fn text_for(&self, kind: &str, now: u64) -> String {
        if let Some(s) = self.usable(now) {
            return s
                .window(kind)
                .map(|w| format!("{:.0}", w.remaining.floor()))
                .unwrap_or("--".into());
        }
        if self.snapshot.is_some() {
            "--".into()
        } else if let Some(e) = &self.error {
            if e.contains("登录")
                || e.contains("未找到")
                || e.contains("未配置")
                || e.contains("认证失效")
            {
                "--".into()
            } else {
                "!".into()
            }
        } else {
            "··".into()
        }
    }
    /// Tooltip 正文，不含首行标题；单平台与多平台复用同一套行文案。
    pub fn tooltip_lines(&self, now: u64) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(e) = &self.error {
            lines.push(e.clone());
        }
        if let Some(s) = &self.snapshot
            && (self.error.is_some() || self.unverified_cache || self.usable(now).is_none())
        {
            lines.push(format!(
                "缓存更新：{}",
                local_time(Some(s.fetched_at as i64), true)
            ));
        }
        if self.unverified_cache {
            lines.push("缓存账户待核实".into());
        }
        if let Some(s) = &self.snapshot {
            if self.usable(now).is_none() {
                lines.push("缓存已过期，以下为历史值".into());
            } else if self.error.is_some() {
                lines.push("正在使用缓存数据".into());
            }
            let five = s.window(window_kind::FIVE_HOUR);
            let weekly = s.window(window_kind::WEEKLY);
            lines.push(format!("5小时剩余：{}", percent(five.map(|w| w.remaining))));
            lines.push(format!(
                "本周剩余：{}",
                percent(weekly.map(|w| w.remaining))
            ));
            lines.push(format!(
                "5小时重置：{}",
                local_time(five.and_then(|w| w.resets_at), false)
            ));
            lines.push(format!(
                "本周重置：{}",
                local_time(weekly.and_then(|w| w.resets_at), true)
            ));
            if let Some(monthly) = s.window(window_kind::MONTHLY) {
                lines.push(format!("本月剩余：{}", percent(Some(monthly.remaining))));
                lines.push(format!("本月重置：{}", local_time(monthly.resets_at, true)));
            }
            if weekly.is_some_and(|w| w.remaining <= 0.0) {
                lines.push("本周额度已耗尽".into());
            }
        } else if self.error.is_none() {
            lines.push("正在获取额度".into());
        }
        lines
    }
    /// 单行摘要：多平台时非主平台压缩成一行，避免整体超出提示上限。
    pub fn summary(&self, now: u64) -> String {
        if let Some(s) = self.usable(now) {
            let parts: Vec<String> = [
                (window_kind::FIVE_HOUR, "5小时"),
                (window_kind::WEEKLY, "本周"),
                (window_kind::MONTHLY, "本月"),
            ]
            .into_iter()
            .filter_map(|(kind, label)| {
                s.window(kind)
                    .map(|w| format!("{label} {}", percent(Some(w.remaining))))
            })
            .collect();
            if !parts.is_empty() {
                return parts.join(" · ");
            }
            return "额度未提供".into();
        }
        if self.snapshot.is_some() {
            return "缓存已过期".into();
        }
        match &self.error {
            Some(e) => e.clone(),
            None => "正在获取额度".into(),
        }
    }
}

/// 平台显示名。平台专属文案集中在此处，其余位置不写平台分支。
fn platform_label(id: &str) -> &str {
    match id {
        "codex" => "Codex",
        "opencode" => "OpenCode Go",
        other => other,
    }
}
/// 该平台是否提供额度重置机会条目。
fn supports_reset(id: &str) -> bool {
    matches!(id, "codex")
}
/// 该平台图标可选窗口。
fn supported_windows(platform: &str) -> &'static [&'static str] {
    if platform == "opencode" {
        &[
            window_kind::FIVE_HOUR,
            window_kind::WEEKLY,
            window_kind::MONTHLY,
        ]
    } else {
        &[window_kind::FIVE_HOUR, window_kind::WEEKLY]
    }
}
/// 平台默认显示的窗口：Codex 五小时，OpenCode Go 本月。
fn default_window(platform: &str) -> &'static str {
    if platform == "opencode" {
        window_kind::MONTHLY
    } else {
        window_kind::FIVE_HOUR
    }
}
/// 平台在图标里实际显示的窗口；设置值缺失或非法时回退到默认窗口。
fn icon_kind<'a>(settings: &'a crate::storage::Settings, platform: &str) -> &'a str {
    settings
        .icon_windows
        .get(platform)
        .map(String::as_str)
        .filter(|kind| supported_windows(platform).contains(kind))
        .unwrap_or_else(|| default_window(platform))
}
/// 图标文本：有平台槽时按平台顺序每平台一行；没有平台槽时只反映首个托管账户的 5h。
fn icon_text(
    views: &Views,
    accounts: &[AccountData],
    settings: &crate::storage::Settings,
    now: u64,
) -> String {
    // 托管账户是默认额度来源：兜底图标只反映首个托管账户的 5h，没有托管账户时才回退平台槽。
    if let Some(account) = accounts.first() {
        return match account.remaining {
            Some(value) => format!("{:.0}", value.floor()),
            None => "--".into(),
        };
    }
    if views.platforms.is_empty() {
        return "--".into();
    }
    views
        .platforms
        .iter()
        .map(|platform| platform.view.text_for(icon_kind(settings, platform.id), now))
        .collect::<Vec<_>>()
        .join("\n")
}
/// 首个托管账户缺少 5h 数值即按未知处理；没有托管账户时回退平台槽的失败/过期判定。
fn icon_stale(views: &Views, accounts: &[AccountData], now: u64) -> bool {
    if let Some(account) = accounts.first() {
        return account.remaining.is_none();
    }
    if views.platforms.is_empty() {
        return true;
    }
    views.platforms.iter().any(|platform| {
        let view = &platform.view;
        view.error.is_some()
            || view.unverified_cache
            || (view.snapshot.is_some() && view.usable(now).is_none())
    })
}
/// 窗口 kind 在菜单里的文案。
fn window_label(kind: &str) -> &'static str {
    match kind {
        window_kind::WEEKLY => "本周剩余",
        window_kind::MONTHLY => "本月剩余",
        _ => "5小时剩余",
    }
}
/// 图标窗口选项的平台分组菜单标识。
fn window_menu_id(platform: &str, index: usize) -> usize {
    if platform == "opencode" {
        WINDOW_OPENCODE + index
    } else {
        WINDOW_CODEX + index
    }
}
/// 菜单标识 → (平台, 窗口)。
fn window_choice(item: usize) -> Option<(&'static str, &'static str)> {
    let (platform, index) = match item {
        WINDOW_CODEX..=WINDOW_CODEX_END => ("codex", item - WINDOW_CODEX),
        WINDOW_OPENCODE..=WINDOW_OPENCODE_END => ("opencode", item - WINDOW_OPENCODE),
        _ => return None,
    };
    supported_windows(platform)
        .get(index)
        .copied()
        .map(|kind| (platform, kind))
}
/// 分组标题；默认单平台沿用原有标题，保持界面等价。
fn menu_title(id: &str, single: bool) -> String {
    if single && matches!(id, "codex") {
        return "Codex Usage".into();
    }
    platform_label(id).into()
}
/// 按 UTF-16 码元把多行文本压进提示上限；整行保留或整行丢弃，不做半行截断。
fn fit(lines: &[String]) -> String {
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut used = 0;
    for line in lines {
        let extra = line.encode_utf16().count() + usize::from(!kept.is_empty());
        if used + extra > TIP_LIMIT {
            break;
        }
        used += extra;
        kept.push(line);
    }
    if kept.is_empty()
        && let Some(first) = lines.first()
    {
        return String::from_utf16_lossy(&first.encode_utf16().take(TIP_LIMIT).collect::<Vec<u16>>());
    }
    kept.join("\n")
}
/// 组合 Tooltip：有托管账户时先列账户（5h/周，与兜底图标口径一致），再补平台摘要；
/// 没有托管账户时沿用单平台逐字一致、多平台摘要优先的原有逻辑。
fn views_tooltip(views: &Views, accounts: &[AccountData], now: u64) -> String {
    if !accounts.is_empty() {
        let mut lines: Vec<String> = accounts
            .iter()
            .map(|account| {
                format!(
                    "{}：5h {} · 周 {}",
                    account.name,
                    percent(account.remaining),
                    percent(account.weekly)
                )
            })
            .collect();
        for platform in &views.platforms {
            lines.push(format!(
                "{}：{}",
                platform_label(platform.id),
                platform.view.summary(now)
            ));
        }
        return fit(&lines);
    }
    let Some(primary) = views.platforms.first() else {
        return "尚未连接托管账户".into();
    };
    let mut lines = Vec::with_capacity(views.platforms.len() * 4 + 8);
    if views.platforms.len() == 1 {
        lines.push(format!("{} 额度", platform_label(primary.id)));
        lines.extend(primary.view.tooltip_lines(now));
        return fit(&lines);
    }
    for platform in &views.platforms {
        lines.push(format!(
            "{}：{}",
            platform_label(platform.id),
            platform.view.summary(now)
        ));
    }
    lines.push(platform_label(primary.id).to_string());
    lines.extend(primary.view.tooltip_lines(now));
    fit(&lines)
}
pub fn percent(value: Option<f64>) -> String {
    value
        .map(|v| format!("{:.0}%", v.floor()))
        .unwrap_or("未提供".into())
}
pub fn local_time(timestamp: Option<i64>, date: bool) -> String {
    let Some(t) = timestamp.filter(|t| *t >= 0 && *t < 253402300800) else {
        return "未提供".into();
    };
    unsafe {
        let ticks = (t as u64 + 11644473600) * 10000000;
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local: FILETIME = zeroed();
        let mut system: SYSTEMTIME = zeroed();
        if FileTimeToLocalFileTime(&utc, &mut local) == 0
            || FileTimeToSystemTime(&local, &mut system) == 0
        {
            return "未提供".into();
        }
        if date {
            format!(
                "{}月{}日 {:02}:{:02}",
                system.wMonth, system.wDay, system.wHour, system.wMinute
            )
        } else {
            format!("{:02}:{:02}", system.wHour, system.wMinute)
        }
    }
}
/// 平台在任务栏上的短标签；平台专属文案只在本模块维护。
fn short_label(id: &str) -> &str {
    match id {
        "codex" => "GPT",
        "opencode" => "Go",
        other => other,
    }
}
/// 周期在任务栏上的短标签。
fn window_short(kind: &str) -> &'static str {
    match kind {
        window_kind::WEEKLY => "周",
        window_kind::MONTHLY => "月",
        _ => "5h",
    }
}
/// 任务栏展示数据：顺序与可见性来自设置，窗口集合来自平台能力声明。
fn taskbar_data(views: &Views, settings: &crate::storage::Settings, now: u64) -> Vec<PlatformData> {
    let taskbar = &settings.taskbar;
    let mut order: Vec<&str> = Vec::new();
    for id in &taskbar.order {
        if views.view(id).is_some() && !order.contains(&id.as_str()) {
            order.push(id);
        }
    }
    for platform in &views.platforms {
        if !order.contains(&platform.id) {
            order.push(platform.id);
        }
    }
    // 没有平台槽时不再伪造默认平台占位：旧默认槽已停用，额度只由托管账户提供。
    let mut data = Vec::new();
    for id in order {
        if !taskbar.shows(id) {
            continue;
        }
        let view = views.view(id);
        let usable = view.and_then(|view| view.usable(now));
        let windows = supported_windows(id)
            .iter()
            .map(|kind| {
                let window = usable.and_then(|snapshot| snapshot.window(kind));
                WindowData {
                    label: window_short(kind).into(),
                    remaining: window.map(|w| w.remaining),
                    resets_at: window.and_then(|w| w.resets_at),
                }
            })
            .collect();
        data.push(PlatformData {
            short: short_label(id).into(),
            name: platform_label(id).into(),
            windows,
            updated_at: view
                .and_then(|view| view.snapshot.as_ref())
                .map(|snapshot| snapshot.fetched_at as i64),
            stale: usable.is_none(),
        });
    }
    data
}

/// 托管账户监控句柄；worker 尚未启动或存储不可用时为 `None`。
fn monitor_of(state: &State) -> Option<Arc<crate::managed::Monitor>> {
    state.worker.as_ref().and_then(|w| w.control.managed.clone())
}

/// 任务栏账户块数据：只取托管账户，顺序即配置顺序，隐藏账户不参与。
fn taskbar_accounts(monitor: Option<&Arc<crate::managed::Monitor>>) -> Vec<AccountData> {
    let Some(monitor) = monitor else {
        return Vec::new();
    };
    monitor
        .accounts()
        .into_iter()
        .filter(|account| account.managed && account.visible)
        .map(|account| {
            let five = account
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.window(window_kind::FIVE_HOUR));
            let weekly = account
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.window(window_kind::WEEKLY));
            AccountData {
                name: account.name,
                glyph: glyph_of(account.icon),
                color: account.color,
                windows: account.windows,
                remaining: five.map(|w| w.remaining),
                weekly: weekly.map(|w| w.remaining),
                resets_at: five.and_then(|w| w.resets_at),
                weekly_resets_at: weekly.and_then(|w| w.resets_at),
                updated_at: account.updated_at,
                status: account.status.to_string(),
            }
        })
        .collect()
}
/// 抑制是否已持续足够久：首次命中记录起点，条件失效时调用方负责清空。
fn dwell_elapsed(since: &mut Option<Instant>, now: Instant) -> bool {
    let start = *since.get_or_insert(now);
    now.duration_since(start) >= SUPPRESS_DWELL
}

/// 创建（必要时）并刷新任务栏浮层；创建失败时用托盘图标兜底，避免没有任何入口。
fn taskbar_sync(hwnd: HWND, state: &mut State) {
        let now = codex::now();
        let data = taskbar_data(&state.views, &state.settings, now);
        let accounts = taskbar_accounts(monitor_of(state).as_ref());
        // 没有任何可显示内容时浮层必然隐藏：必须由托盘图标提供操作入口，否则用户无法添加账户。
        // 全屏、自动隐藏等暂时性抑制不算无内容，图标不会随抑制反复闪现。
        let no_content = data.is_empty() && accounts.is_empty();
        if state.no_content != no_content {
            state.no_content = no_content;
            let _ = update(hwnd, state);
        }
        // 全屏应用、全屏视频、演示模式或任务栏自动隐藏滑出时隐藏浮层，但保留隐藏窗口与
        // 悬停提示路径：任务栏真实可见时仍可在原额度区域停留查看详情。
        //
        // 抑制条件必须持续一段时间才生效：自动隐藏滑出、窗口切换动画等会让状态瞬时抖动，
        // 一抖就切换可见状态，肉眼看到的就是浮层无故消失又出现。
        if crate::taskbar::suppressed() {
            if dwell_elapsed(&mut state.suppressed_since, Instant::now()) {
                if let Some(taskbar) = &state.taskbar
                    && !taskbar.is_suppressed()
                {
                    crate::storage::log("taskbar_hidden reason=suppressed");
                }
                if let Some(taskbar) = &state.taskbar
                    && !taskbar.alive()
                {
                    state.taskbar = None;
                }
                if state.taskbar.is_none() && !(data.is_empty() && accounts.is_empty()) {
                    state.taskbar = Taskbar::attach(hwnd);
                }
                if let Some(taskbar) = &mut state.taskbar {
                    if !taskbar.is_suppressed() {
                        taskbar.suppress();
                    }
                    taskbar.layout_hidden(
                        &data,
                        &accounts,
                        &state.settings.taskbar,
                        &mut state.taskbar_x,
                    );
                }
                return;
            }
        } else {
            state.suppressed_since = None;
        }
        // 浮层始终启用：托盘图标只在浮层创建失败时作为兜底入口出现。
        // owner 是任务栏，Explorer 重启会连带销毁 owned window，这里检测并重建。
        if let Some(taskbar) = &state.taskbar
            && !taskbar.alive()
        {
            state.taskbar = None;
        }
        if state.taskbar.is_none() {
            state.taskbar = Taskbar::attach(hwnd);
            if state.taskbar.is_none() {
                if !state.tray_fallback {
                    crate::storage::log("taskbar_attach_failed fallback=tray");
                    state.tray_fallback = true;
                    let _ = update(hwnd, state);
                }
                return;
            }
        }
        if state.tray_fallback {
            // 浮层恢复正常：移除兜底图标。
            state.tray_fallback = false;
            let _ = update(hwnd, state);
        }
        if let Some(taskbar) = &mut state.taskbar {
            taskbar.sync(&data, &accounts, &state.settings.taskbar, &mut state.taskbar_x);
        }
}
/// 任务栏设置变更：保存后重建或刷新浮层。
unsafe fn apply_taskbar(hwnd: HWND, state: &mut State, next: crate::storage::Settings) {
    unsafe {
        if save_settings(hwnd, state, next) {
            taskbar_sync(hwnd, state);
            let _ = update(hwnd, state);
        }
    }
}
/// 触发一次额度刷新；菜单「立即刷新」、托盘左键与浮层左键共用同一入口。
fn refresh_now(state: &State, source: &str) {
    crate::storage::log(&format!("refresh_requested source={source}"));
    if let Some(w) = &state.worker {
        w.control.note_activity(source);
        w.control.refresh();
    }
}

unsafe fn taskbar_details(hwnd: HWND, state: &State) {
    unsafe {
        let now = codex::now();
        let data = taskbar_data(&state.views, &state.settings, now);
        let accounts = taskbar_accounts(monitor_of(state).as_ref());
        let text = if data.is_empty() && accounts.is_empty() {
            "暂无可显示的额度数据".to_string()
        } else {
            crate::taskbar::details(&data, &accounts)
        };
        MessageBoxW(
            hwnd,
            wide(&text).as_ptr(),
            wide("额度详情").as_ptr(),
            MB_OK,
        );
    }
}
struct State {
    views: Views,
    icon: Option<Icon>,
    signature: (String, bool, i32),
    taskbar_created: u32,
    registered: bool,
    worker: Option<Worker>,
    settings: crate::storage::Settings,
    shared: Arc<Mutex<crate::storage::Settings>>,
    /// 低额度提醒去重：账户 →（重置时刻，已提醒阈值位）。按账户分开记录，
    /// 避免两个账户共用同一重置时刻时先到者把后到者的提醒吞掉。
    notices: BTreeMap<AccountId, (Option<i64>, u8)>,
    taskbar: Option<Taskbar>,
    /// 浮层上次的横向位置：内存中保留，跨窗口重建不跳回居中。
    taskbar_x: Option<i32>,
    /// 浮层创建失败时是否已降级为托盘图标（仅作为兜底入口，不作为常规模式）。
    tray_fallback: bool,
    /// 是否没有任何可显示内容：此时浮层必然隐藏，必须由托盘图标提供操作入口。
    /// 全屏、自动隐藏等暂时性抑制不算无内容，否则图标会随抑制反复闪现。
    no_content: bool,
    /// 是否正为一条低额度提醒临时保留托盘图标：气泡必须经由已注册图标发送，
    /// 发送后由 `NOTICE_ICON_TIMER` 撤销；平时为假，不占用托盘隐藏区。
    notice_icon: bool,
    /// 抑制条件开始成立的时刻：连续成立 `SUPPRESS_DWELL` 后才隐藏浮层并保留悬停路径。
    suppressed_since: Option<Instant>,
}
fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}
/// 是否需要注册托盘图标：浮层创建失败、没有任何可显示内容，或正在发送一条低额度提醒。
/// 提醒需要已注册图标才能发出，因此只在真正发送那一刻临时注册，发送后由定时器撤销；
/// 其余时间只有浮层，不占用托盘隐藏区。浮层被全屏或自动隐藏暂时抑制不改变该判断。
fn tray_needed(fallback: bool, no_content: bool, notice_icon: bool) -> bool {
    fallback || no_content || notice_icon
}
fn update(hwnd: HWND, state: &mut State) -> Result<(), String> {
    let tray_needed = tray_needed(state.tray_fallback, state.no_content, state.notice_icon);
    if !tray_needed {
        if state.registered {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            }
            state.registered = false;
            state.icon = None;
            state.signature = (String::new(), false, 0);
        }
        return Ok(());
    }
    let now = codex::now();
    let size = tray_size(hwnd);
    let accounts = taskbar_accounts(monitor_of(state).as_ref());
    let stale = icon_stale(&state.views, &accounts, now);
    let signature = (
        icon_text(&state.views, &accounts, &state.settings, now),
        stale,
        size,
    );
    let replacement = if state.icon.is_none() || signature != state.signature {
        Some(icon::render(&signature.0, size, stale)?)
    } else {
        None
    };
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK;
    d.hIcon = replacement.as_ref().or(state.icon.as_ref()).unwrap().0;
    let tip: Vec<u16> = views_tooltip(&state.views, &accounts, now)
        .encode_utf16()
        .take(TIP_LIMIT)
        .collect();
    d.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        if Shell_NotifyIconW(
            if state.registered {
                NIM_MODIFY
            } else {
                NIM_ADD
            },
            &d,
        ) == 0
        {
            // 图标可能已丢失或仍残留：清掉注册状态，下一轮重新添加。
            // 通知门控依赖该标志真实，标志不实会让提醒一直被判定为"没有发送入口"。
            Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            state.registered = false;
            state.icon = None;
            state.signature = (String::new(), false, 0);
            return Err("托盘更新失败".into());
        }
        if !state.registered {
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &d);
            state.registered = true;
        }
    }
    if let Some(icon) = replacement {
        state.icon = Some(icon);
    }
    state.signature = signature;
    Ok(())
}
fn tray_size(hwnd: HWND) -> i32 {
    unsafe {
        let mut identity: NOTIFYICONIDENTIFIER = zeroed();
        identity.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
        identity.hWnd = hwnd;
        identity.uID = 1;
        let mut rect: RECT = zeroed();
        let mut x = 96;
        let mut y = 96;
        if Shell_NotifyIconGetRect(&identity, &mut rect) >= 0 {
            let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) < 0 {
                x = 96;
            }
        } else {
            x = GetDpiForSystem().max(96);
        }
        GetSystemMetricsForDpi(SM_CXSMICON, x).max(16)
    }
}
fn notification_band(remaining: f64) -> u8 {
    if remaining <= 10.0 {
        3
    } else if remaining <= 20.0 {
        1
    } else {
        0
    }
}
/// 按目标缓冲区容量截断 UTF-16 文本：保留结尾空字符，且不留下孤立高代理。
/// 账户名由用户自由编辑，长度不受通知缓冲区限制；写入前必须收敛，否则切片越界会直接终止进程。
fn bounded_utf16(text: &str, capacity: usize) -> Vec<u16> {
    let mut units: Vec<u16> = text.encode_utf16().take(capacity.saturating_sub(1)).collect();
    if units
        .last()
        .is_some_and(|unit| (0xD800..=0xDBFF).contains(unit))
    {
        units.pop();
    }
    units
}
/// 低额度提醒的去重状态机：按（重置时刻，阈值位）判断是否还需要提醒。
enum Notice {
    /// 额度回到安全区：清空该账户已提醒记录。
    Reset,
    /// 该阈值已经提醒过。
    Duplicate,
    /// 需要发送；`mask` 是发送成功后应记录的阈值位。
    Send(u8),
}
fn notice_step(period: Option<i64>, band: u8, seen: (Option<i64>, u8)) -> Notice {
    // 重置时刻变化说明进入了新的额度周期：已提醒记录作废。
    let mask = if seen.0 == period { seen.1 } else { 0 };
    if band == 0 {
        return Notice::Reset;
    }
    if band & !mask == 0 {
        return Notice::Duplicate;
    }
    Notice::Send(mask | band)
}
/// 返回是否已发送，供调用者去重；定时器与图标清理由原生 API 执行。
fn finish_notice(
    sent: bool,
    start_timer: impl FnOnce() -> bool,
    clear_icon: impl FnOnce(),
) -> bool {
    if !sent || !start_timer() {
        clear_icon();
    }
    sent
}
fn notify(hwnd: HWND, state: &mut State) {
    if !state.settings.notifications {
        return;
    }
    // 提醒只跟随首个可见托管账户的 5h：与兜底图标同一账户口径，避免图标未知却按别的账户报警。
    let Some(monitor) = monitor_of(state) else {
        return;
    };
    let Some(account) = monitor
        .accounts()
        .into_iter()
        .find(|account| account.managed && account.visible)
    else {
        return;
    };
    let (id, name) = (account.id, account.name);
    let Some(window) = account
        .snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.window(window_kind::FIVE_HOUR))
    else {
        return;
    };
    let (period, remaining) = (window.resets_at, window.remaining);
    let band = notification_band(remaining);
    let seen = state.notices.get(&id).copied().unwrap_or((None, 0));
    let mask = match notice_step(period, band, seen) {
        Notice::Reset => {
            state.notices.insert(id, (period, 0));
            return;
        }
        Notice::Duplicate => return,
        Notice::Send(mask) => mask,
    };
    // 气泡必须经由已注册的托盘图标发送：按需临时注册，发送成功后由定时器撤销，平时不占用隐藏区。
    state.notice_icon = true;
    if update(hwnd, state).is_err() || !state.registered {
        state.notice_icon = false;
        let _ = update(hwnd, state);
        return;
    }
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
    let title = bounded_utf16(&format!("{name} 额度提醒"), d.szInfoTitle.len());
    d.szInfoTitle[..title.len()].copy_from_slice(&title);
    let message = bounded_utf16(
        &format!("5小时剩余：{}", percent(Some(remaining))),
        d.szInfo.len(),
    );
    d.szInfo[..message.len()].copy_from_slice(&message);
    // 只有 Windows 接受发送请求后才标记已提醒；失败不置位，下一轮自然重试。
    if finish_notice(
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) } != 0,
        || unsafe { SetTimer(hwnd, NOTICE_ICON_TIMER, NOTICE_ICON_MS, None) != 0 },
        || {
            unsafe {
                KillTimer(hwnd, NOTICE_ICON_TIMER);
            }
            state.notice_icon = false;
            let _ = update(hwnd, state);
        },
    ) {
        state.notices.insert(id, (period, mask));
    }
}
unsafe fn append(menu: HMENU, id: usize, text: &str, flags: u32) {
    unsafe {
        AppendMenuW(menu, flags, id, wide(text).as_ptr());
    }
}
fn append_connection_menu(menu: HMENU, available: bool) {
    unsafe {
        let sub = CreatePopupMenu();
        if sub.is_null() {
            return;
        }
        if AppendMenuW(
            sub,
            MF_STRING | MF_GRAYED,
            0,
            wide("OpenCode Go（暂未开放）").as_ptr(),
        ) == 0
            || AppendMenuW(
                sub,
                MF_STRING | if available { 0 } else { MF_GRAYED },
                CONNECT_CODEX,
                wide("Codex（浏览器登录）").as_ptr(),
            ) == 0
            || AppendMenuW(menu, MF_POPUP, sub as usize, wide("连接账户").as_ptr()) == 0
        {
            DestroyMenu(sub);
        }
    }
}

fn append_managed_menu(
    menu: HMENU,
    view: &crate::managed::Menu,
    available: bool,
    warm: &crate::storage::WarmSettings,
) {
    unsafe {
        append_connection_menu(menu, available && !view.pending);
        if let Some(notice) = view.notice {
            append(menu, 0, notice, MF_STRING | MF_GRAYED);
        }
        if view.pending {
            append(menu, CANCEL_CONNECTION, "取消账户连接", MF_STRING);
        }
        if !available || view.accounts.is_empty() {
            return;
        }
        let root = CreatePopupMenu();
        if root.is_null() {
            return;
        }
        for (i, account) in view.accounts.iter().enumerate() {
            let sub = CreatePopupMenu();
            if sub.is_null() {
                continue;
            }
            append(sub, 0, account.status, MF_STRING | MF_GRAYED);
            for (label, kind) in [
                ("5小时", window_kind::FIVE_HOUR),
                ("本周", window_kind::WEEKLY),
            ] {
                let window = account.snapshot.as_ref().and_then(|s| s.window(kind));
                append(
                    sub,
                    0,
                    &format!(
                        "{label}剩余：{}　重置：{}",
                        percent(window.map(|w| w.remaining)),
                        local_time(window.and_then(|w| w.resets_at), true)
                    ),
                    MF_STRING | MF_GRAYED,
                );
            }
            let base = ACCOUNT_ACTION_BASE + i * 3;
            append(
                sub,
                base,
                "重新认证",
                MF_STRING | if view.pending { MF_GRAYED } else { 0 },
            );
            append(
                sub,
                base + 1,
                if account.monitoring {
                    "暂停监控"
                } else {
                    "恢复监控"
                },
                MF_STRING,
            );
            append(sub, base + 2, "断开账户", MF_STRING);
            if AppendMenuW(
                root,
                MF_POPUP,
                sub as usize,
                wide(&account.name.replace('&', "&&")).as_ptr(),
            ) == 0
            {
                DestroyMenu(sub);
            }
        }
        let selected = warm
            .account
            .as_deref()
            .and_then(|raw| crate::accounts::AccountId::try_from(raw.to_owned()).ok());
        let has_selected = selected.is_some_and(|id| view.accounts.iter().any(|a| a.id == id));
        let warm_menu = CreatePopupMenu();
        if !warm_menu.is_null() {
            append(
                warm_menu,
                WARM_ENABLE,
                "启用暖会话（仅指定账户）",
                MF_STRING
                    | if warm.enabled { MF_CHECKED } else { 0 }
                    | if !warm.enabled && !has_selected {
                        MF_GRAYED
                    } else {
                        0
                    },
            );
            append(warm_menu, 0, "", MF_SEPARATOR);
            for (i, account) in view.accounts.iter().enumerate().take(128) {
                append(
                    warm_menu,
                    WARM_ACCOUNT_BASE + i,
                    &format!("指定：{}", account.name.replace('&', "&&")),
                    MF_STRING | if selected == Some(account.id) { MF_CHECKED } else { 0 },
                );
            }
            if AppendMenuW(root, MF_POPUP, warm_menu as usize, wide("暖会话").as_ptr()) == 0 {
                DestroyMenu(warm_menu);
            }
        }
        if AppendMenuW(
            menu,
            MF_POPUP,
            root as usize,
            wide("Codex 托管账户").as_ptr(),
        ) == 0
        {
            DestroyMenu(root);
        }
    }
}

/// 一个平台的额度条目；是否展示重置机会由 `supports_reset` 决定。
unsafe fn append_platform(menu: HMENU, id: &str, view: &View, now: u64) {
    unsafe {
        if let Some(e) = &view.error {
            append(menu, 0, e, MF_STRING | MF_GRAYED);
        }
        if view.unverified_cache {
            append(menu, 0, "上次运行缓存，账户待核实", MF_STRING | MF_GRAYED);
        }
        if view.snapshot.is_some() && view.usable(now).is_none() {
            append(menu, 0, "数据已过期，以下为最后已知值", MF_STRING | MF_GRAYED);
        }
        let Some(s) = &view.snapshot else {
            return;
        };
        append(
            menu,
            0,
            &format!(
                "5小时剩余：{}",
                percent(s.window(window_kind::FIVE_HOUR).map(|w| w.remaining))
            ),
            MF_STRING | MF_GRAYED,
        );
        append(
            menu,
            0,
            &format!(
                "本周剩余：{}",
                percent(s.window(window_kind::WEEKLY).map(|w| w.remaining))
            ),
            MF_STRING | MF_GRAYED,
        );
        if let Some(monthly) = s.window(window_kind::MONTHLY) {
            append(
                menu,
                0,
                &format!("本月剩余：{}", percent(Some(monthly.remaining))),
                MF_STRING | MF_GRAYED,
            );
        }
        if !supports_reset(id) {
            return;
        }
        append(
            menu,
            0,
            &format!(
                "可用重置机会：{}",
                s.reset_count
                    .map(|n| n.to_string())
                    .unwrap_or("未知".into())
            ),
            MF_STRING | MF_GRAYED,
        );
        for c in &s.reset_details {
            append(
                menu,
                0,
                &format!("重置机会到期：{}", local_time(c.expires_at, true)),
                MF_STRING | MF_GRAYED,
            );
        }
    }
}
/// 保存设置并同步后台调度状态；平台组合变化后清空通知状态，避免误报额度恢复。
unsafe fn save_settings(hwnd: HWND, state: &mut State, next: crate::storage::Settings) -> bool {
    unsafe {
        match crate::storage::save("settings.json", &next) {
            Ok(()) => {
                // 关闭提醒后不再需要临时通知图标：立刻撤销，不等定时器。
                let notifications = next.notifications;
                *state.shared.lock().unwrap() = next.clone();
                state.settings = next;
                state.notices.clear();
                if !notifications {
                    state.notice_icon = false;
                }
                true
            }
            Err(e) => {
                MessageBoxW(
                    hwnd,
                    wide(&e).as_ptr(),
                    wide("Codex Taskbar").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
                false
            }
        }
    }
}
unsafe fn menu(hwnd: HWND, pointer: *mut State) {
    unsafe {
        let m = CreatePopupMenu();
        if let Some(w) = (&*pointer).worker.as_ref() {
            w.control.note_activity("menu");
        }
        let monitor = (&*pointer)
            .worker
            .as_ref()
            .and_then(|w| w.control.managed.clone());
        // 菜单展示与命令分发共用同一 Menu 快照，避免弹出后账户集合变化导致下标错配。
        let managed_menu = monitor
            .as_ref()
            .map_or_else(crate::managed::Menu::default, |m| m.menu());
        {
            let state = &*pointer;
            let now = codex::now();
            let single = state.views.platforms.len() <= 1;
            // 旧默认槽已停用：没有平台槽时不显示占位标题，账户条目单独成组。
            for (index, platform) in state.views.platforms.iter().enumerate() {
                if index > 0 {
                    append(m, 0, "", MF_SEPARATOR);
                }
                append(m, 0, &menu_title(platform.id, single), MF_STRING | MF_GRAYED);
                append_platform(m, platform.id, &platform.view, now);
            }
            append(m, 0, "", MF_SEPARATOR);
            append(m, REFRESH, "立即刷新", MF_STRING);
            append(m, DETAILS, "额度详情", MF_STRING);
            append_managed_menu(m, &managed_menu, monitor.is_some(), &state.settings.warm_session);
            if monitor.is_none() {
                // 存储不可用时账户管理必然灰化：说明原因，避免兜底菜单看起来是死路。
                append(m, 0, "账户存储不可用，无法管理账户", MF_STRING | MF_GRAYED);
            }
            append(
                m,
                ACCOUNTS,
                "账户管理…",
                MF_STRING | if monitor.is_some() { 0 } else { MF_GRAYED },
            );
            append(
                m,
                STARTUP,
                "开机启动",
                MF_STRING
                    | if crate::startup::enabled() {
                        MF_CHECKED
                    } else {
                        0
                    },
            );
            append(
                m,
                ENABLE_OPENCODE,
                "启用 OpenCode Go",
                MF_STRING
                    | if state.settings.opencode_enabled {
                        MF_CHECKED
                    } else {
                        0
                    },
            );
            let w = CreatePopupMenu();
            for platform in &state.views.platforms {
                let sub = CreatePopupMenu();
                let current = icon_kind(&state.settings, platform.id);
                for (index, kind) in supported_windows(platform.id).iter().enumerate() {
                    append(
                        sub,
                        window_menu_id(platform.id, index),
                        window_label(kind),
                        MF_STRING
                            | if current == *kind {
                                MF_CHECKED
                            } else {
                                0
                            },
                    );
                }
                append(w, sub as usize, platform_label(platform.id), MF_POPUP);
            }
            append(m, w as usize, "图标显示窗口", MF_POPUP);
            let t = CreatePopupMenu();
            let a = CreatePopupMenu();
            let anchor = state.settings.taskbar.anchor();
            for (id, text, value) in [
                (TASKBAR_LEFT, "居左", "left"),
                (TASKBAR_CENTER, "居中", "center"),
                (TASKBAR_RIGHT, "居右", "right"),
            ] {
                append(
                    a,
                    id,
                    text,
                    MF_STRING | if anchor == value { MF_CHECKED } else { 0 },
                );
            }
            append(t, a as usize, "显示位置", MF_POPUP);
            let f = CreatePopupMenu();
            let font = state.settings.taskbar.font_size();
            for (id, value) in [
                (TASKBAR_FONT_10, 10u8),
                (TASKBAR_FONT_12, 12),
                (TASKBAR_FONT_14, 14),
                (TASKBAR_FONT_16, 16),
            ] {
                append(
                    f,
                    id,
                    &format!("{value} 号"),
                    MF_STRING | if font == value { MF_CHECKED } else { 0 },
                );
            }
            append(f, 0, "+", MF_SEPARATOR);
            append(
                f,
                TASKBAR_FONT_DOWN,
                "减小字号",
                MF_STRING | if font == 10 { MF_GRAYED } else { 0 },
            );
            append(
                f,
                TASKBAR_FONT_UP,
                "增大字号",
                MF_STRING | if font == 16 { MF_GRAYED } else { 0 },
            );
            append(t, f as usize, "字体大小", MF_POPUP);
            append(
                t,
                TASKBAR_COMPACT,
                "简洁模式",
                MF_STRING
                    | if state.settings.taskbar.compact {
                        MF_CHECKED
                    } else {
                        0
                    },
            );
            append(
                t,
                TASKBAR_COLORS,
                "彩色额度",
                MF_STRING
                    | if state.settings.taskbar.colors {
                        MF_CHECKED
                    } else {
                        0
                    },
            );
            let shade = CreatePopupMenu();
            let current = state.settings.taskbar.alpha();
            for (id, text, value) in [
                (TASKBAR_ALPHA_0, "完全透明", 0u8),
                (TASKBAR_ALPHA_40, "40%", 102),
                (TASKBAR_ALPHA_70, "70%", 179),
                (TASKBAR_ALPHA_100, "不透明", 200),
            ] {
                append(
                    shade,
                    id,
                    text,
                    MF_STRING | if current == value { MF_CHECKED } else { 0 },
                );
            }
            append(t, shade as usize, "背景透明度", MF_POPUP);
            let v = CreatePopupMenu();
            for (index, platform) in state.views.platforms.iter().enumerate() {
                let shown = state.settings.taskbar.shows(platform.id);
                append(
                    v,
                    TASKBAR_PLATFORM_BASE + index,
                    platform_label(platform.id),
                    MF_STRING | if shown { MF_CHECKED } else { 0 },
                );
            }
            append(t, v as usize, "显示平台", MF_POPUP);
            let o = CreatePopupMenu();
            let first = state
                .settings
                .taskbar
                .order
                .first()
                .map(String::as_str);
            for (index, platform) in state.views.platforms.iter().enumerate() {
                let leading = first == Some(platform.id) || (first.is_none() && index == 0);
                append(
                    o,
                    TASKBAR_ORDER_BASE + index,
                    &format!("{} 在前", platform_label(platform.id)),
                    MF_STRING | if leading { MF_CHECKED } else { 0 },
                );
            }
            append(t, o as usize, "平台顺序", MF_POPUP);
            append(m, t as usize, "任务栏显示", MF_POPUP);
            let n = CreatePopupMenu();
            append(
                n,
                NOTIFICATIONS,
                "低额度提醒",
                MF_STRING
                    | if state.settings.notifications {
                        MF_CHECKED
                    } else {
                        0
                    },
            );
            append(m, n as usize, "通知设置", MF_POPUP);
            append(m, 0, "", MF_SEPARATOR);
            append(m, ABOUT, "关于", MF_STRING);
            append(m, EXIT, "退出", MF_STRING);
        }
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let selected = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            null(),
        ) as usize;
        DestroyMenu(m);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        let state = &mut *pointer;
        match selected {
            REFRESH => refresh_now(state, "menu"),
            DETAILS => taskbar_details(hwnd, state),
            ACCOUNTS => {
                if let Some(monitor) = monitor {
                    crate::account_ui::open(hwnd, monitor);
                }
            }
            WARM_ENABLE => {
                let mut next = state.settings.clone();
                let selected = next
                    .warm_session
                    .account
                    .as_deref()
                    .and_then(|raw| crate::accounts::AccountId::try_from(raw.to_owned()).ok());
                let has_selected =
                    selected.is_some_and(|id| managed_menu.accounts.iter().any(|a| a.id == id));
                if next.warm_session.enabled || has_selected {
                    next.warm_session.enabled = !next.warm_session.enabled;
                    if save_settings(hwnd, state, next) {
                        if let Some(w) = &state.worker {
                            w.control.settings_changed();
                        }
                        let _ = update(hwnd, state);
                    }
                }
            }
            WARM_ACCOUNT_BASE..=WARM_ACCOUNT_END => {
                let index = selected - WARM_ACCOUNT_BASE;
                if let Some(account) = managed_menu.accounts.get(index) {
                    let id = account.id.hex();
                    if state.settings.warm_session.account.as_deref() != Some(id.as_str()) {
                        let mut next = state.settings.clone();
                        next.warm_session.account = Some(id);
                        if save_settings(hwnd, state, next) {
                            if let Some(w) = &state.worker {
                                w.control.settings_changed();
                            }
                            let _ = update(hwnd, state);
                        }
                    }
                }
            }
            CONNECT_CODEX | CANCEL_CONNECTION | ACCOUNT_ACTION_BASE.. => {
                use crate::managed::Change;
                if let Some(monitor) = monitor {
                    let result = match selected {
                        CONNECT_CODEX => monitor.connect(None),
                        CANCEL_CONNECTION => {
                            monitor.cancel();
                            Ok(())
                        }
                        _ => {
                            let offset = selected - ACCOUNT_ACTION_BASE;
                            let Some(account) = managed_menu.accounts.get(offset / 3) else {
                                return;
                            };
                            match offset % 3 {
                                0 => monitor.connect(Some(account.id)),
                                1 => monitor.change(
                                    account.id,
                                    if account.monitoring {
                                        Change::Pause
                                    } else {
                                        Change::Resume
                                    },
                                ),
                                _ => monitor.change(account.id, Change::Disconnect),
                            }
                        }
                    };
                    if let Err(error) = result {
                        MessageBoxW(
                            hwnd,
                            wide(error).as_ptr(),
                            wide("Codex Taskbar").as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
                    }
                }
            }
            STARTUP => {
                if let Err(e) = crate::startup::set(!crate::startup::enabled()) {
                    MessageBoxW(
                        hwnd,
                        wide(&e).as_ptr(),
                        wide("Codex Taskbar").as_ptr(),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            NOTIFICATIONS => {
                let mut next = state.settings.clone();
                next.notifications = !next.notifications;
                if save_settings(hwnd, state, next) {
                    // 提醒开关决定是否需要托盘图标作为通知发送入口。
                    let _ = update(hwnd, state);
                }
            }
            ENABLE_OPENCODE => {
                let mut next = state.settings.clone();
                if !next.opencode_enabled
                    && let Some(reason) = crate::opencode::activation_blocker()
                {
                    MessageBoxW(
                        hwnd,
                        wide(reason).as_ptr(),
                        wide("Codex Taskbar").as_ptr(),
                        MB_OK | MB_ICONWARNING,
                    );
                } else {
                    next.opencode_enabled = !next.opencode_enabled;
                    if save_settings(hwnd, state, next) {
                        if let Some(w) = &state.worker {
                            w.control.refresh();
                        }
                        let _ = update(hwnd, state);
                    }
                }
            }
            WINDOW_CODEX..=WINDOW_CODEX_END | WINDOW_OPENCODE..=WINDOW_OPENCODE_END => {
                if let Some((platform, kind)) = window_choice(selected) {
                    let mut next = state.settings.clone();
                    if next.icon_windows.get(platform).map(String::as_str) != Some(kind) {
                        next.icon_windows.insert(platform.to_string(), kind.to_string());
                        if save_settings(hwnd, state, next) {
                            state.icon = None;
                            let _ = update(hwnd, state);
                        }
                    }
                }
            }
            TASKBAR_LEFT | TASKBAR_CENTER | TASKBAR_RIGHT => {
                // 用户显式改了显示位置：重新按锚点计算。
                state.taskbar_x = None;
                let mut next = state.settings.clone();
                next.taskbar.anchor = match selected {
                    TASKBAR_LEFT => "left",
                    TASKBAR_RIGHT => "right",
                    _ => "center",
                }
                .into();
                apply_taskbar(hwnd, state, next);
            }
            TASKBAR_FONT_UP | TASKBAR_FONT_DOWN => {
                let mut next = state.settings.clone();
                next.taskbar.font_size = next.taskbar.stepped(selected == TASKBAR_FONT_UP);
                apply_taskbar(hwnd, state, next);
            }
            TASKBAR_FONT_10..=TASKBAR_FONT_16 => {
                let mut next = state.settings.clone();
                next.taskbar.font_size = match selected {
                    TASKBAR_FONT_10 => 10,
                    TASKBAR_FONT_14 => 14,
                    TASKBAR_FONT_16 => 16,
                    _ => 12,
                };
                apply_taskbar(hwnd, state, next);
            }
            TASKBAR_ALPHA_0..=TASKBAR_ALPHA_100 => {
                let mut next = state.settings.clone();
                next.taskbar.background_alpha = match selected {
                    TASKBAR_ALPHA_0 => 0,
                    TASKBAR_ALPHA_40 => 102,
                    TASKBAR_ALPHA_70 => 179,
                    _ => 200,
                };
                apply_taskbar(hwnd, state, next);
            }
            TASKBAR_COMPACT | TASKBAR_COLORS => {
                let mut next = state.settings.clone();
                match selected {
                    TASKBAR_COMPACT => next.taskbar.compact = !next.taskbar.compact,
                    _ => next.taskbar.colors = !next.taskbar.colors,
                };
                apply_taskbar(hwnd, state, next);
            }
            TASKBAR_PLATFORM_BASE..=TASKBAR_PLATFORM_END => {
                let index = selected - TASKBAR_PLATFORM_BASE;
                if let Some(platform) = state.views.platforms.get(index) {
                    let id = platform.id.to_string();
                    let mut next = state.settings.clone();
                    if next.taskbar.hidden.iter().any(|hidden| hidden == &id) {
                        next.taskbar.hidden.retain(|hidden| hidden != &id);
                    } else {
                        next.taskbar.hidden.push(id);
                    }
                    // 至少保留一个平台，避免出现空浮层。
                    let visible = state
                        .views
                        .platforms
                        .iter()
                        .filter(|platform| next.taskbar.shows(platform.id))
                        .count();
                    if visible > 0 {
                        apply_taskbar(hwnd, state, next);
                    }
                }
            }
            TASKBAR_ORDER_BASE..=TASKBAR_ORDER_END => {
                let index = selected - TASKBAR_ORDER_BASE;
                if let Some(platform) = state.views.platforms.get(index) {
                    let mut next = state.settings.clone();
                    next.taskbar.order = state
                        .views
                        .platforms
                        .iter()
                        .map(|platform| platform.id.to_string())
                        .collect();
                    if let Some(position) = next
                        .taskbar
                        .order
                        .iter()
                        .position(|id| id == platform.id)
                    {
                        let id = next.taskbar.order.remove(position);
                        next.taskbar.order.insert(0, id);
                    }
                    apply_taskbar(hwnd, state, next);
                }
            }
            ABOUT => {
                MessageBoxW(
                    hwnd,
                    wide("Codex Taskbar 0.1.0\n本机只读额度监控\n删除程序前请关闭开机启动")
                        .as_ptr(),
                    wide("关于").as_ptr(),
                    MB_OK,
                );
            }
            EXIT => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            _ => {}
        }
    }
}
/// 前台窗口变化：请求宿主把被任务栏盖住的浮层重新置顶。
///
/// 回调在本进程消息泵所在线程执行（`WINEVENT_OUTOFCONTEXT`），这里只投递消息，不做任何窗口操作。
unsafe extern "system" fn foreground_changed(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    unsafe {
        let host = HOST.load(Ordering::Relaxed) as HWND;
        if !host.is_null() {
            PostMessageW(host, LIFT, 0, 0);
        }
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        if p.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let state = &mut *p;
        if message == state.taskbar_created {
            state.registered = false;
            state.icon = None;
            taskbar_sync(hwnd, state);
            if update(hwnd, state).is_err() {
                SetTimer(hwnd, 4, 2000, None);
            }
            return 0;
        }
        match message {
            UPDATE => {
                if let Some(w) = &state.worker {
                    state.views = w.control.views.lock().unwrap().clone();
                }
                taskbar_sync(hwnd, state);
                let _ = update(hwnd, state);
                notify(hwnd, state);
                0
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                state.icon = None;
                taskbar_sync(hwnd, state);
                let _ = update(hwnd, state);
                0
            }
            LIFT => {
                // 前台变化（点任务栏、开任务栏弹出层、切换软件）会让 Shell 把任务栏提到 topmost
                // 组顶盖住浮层，同时 DWM 可能丢掉分层表面；这里立刻补一帧：既重新置顶又恢复画面，
                // 不必等 5 秒心跳（实测空白 1~4 秒）。
                if let Some(taskbar) = &mut state.taskbar {
                    taskbar.invalidate();
                }
                taskbar_sync(hwnd, state);
                0
            }
            crate::taskbar::RELIFT => {
                // 浮层自身 z 序被系统改动（前台没变的任务栏重排等）：DWM 可能已丢掉表面，
                // 这里立刻补一帧。`needs_repaint` 自带节流，避免自己置顶触发的通知反复重绘。
                if state.taskbar.as_ref().is_some_and(|t| t.needs_repaint()) {
                    if let Some(taskbar) = &mut state.taskbar {
                        taskbar.invalidate();
                    }
                    taskbar_sync(hwnd, state);
                }
                0
            }
            crate::taskbar::HOVER => {
                let now = codex::now();
                if wparam == 1 {
                    if let Some(w) = &state.worker {
                        w.control.note_activity("hover");
                    }
                    let data = taskbar_data(&state.views, &state.settings, now);
                    let accounts = taskbar_accounts(monitor_of(state).as_ref());
                    let text = if data.is_empty() && accounts.is_empty() {
                        String::new()
                    } else {
                        crate::taskbar::details(&data, &accounts)
                    };
                    if let Some(taskbar) = state.taskbar.as_mut() {
                        taskbar.show_tip(&text, &state.settings.taskbar);
                    }
                } else if let Some(taskbar) = state.taskbar.as_mut() {
                    taskbar.hide_tip();
                }
                0
            }
            crate::taskbar::ACTION => {
                match crate::taskbar::action(wparam) {
                    Some(crate::taskbar::Action::Refresh) => refresh_now(state, "taskbar"),
                    Some(crate::taskbar::Action::Menu) => menu(hwnd, p),
                    None => {}
                }
                0
            }
            CALLBACK => {
                match (lparam as u32) & 0xffff {
                    WM_CONTEXTMENU | WM_RBUTTONUP => menu(hwnd, p),
                    NIN_SELECT | NIN_KEYSELECT => refresh_now(state, "tray"),
                    _ => {}
                }
                0
            }
            WM_TIMER => {
                if wparam == 1 || wparam == 3 {
                    DestroyWindow(hwnd);
                } else if wparam == 4 {
                    KillTimer(hwnd, 4);
                    let _ = update(hwnd, state);
                } else if wparam == 5 {
                    taskbar_sync(hwnd, state);
                    let _ = update(hwnd, state);
                } else if wparam == 6 {
                    if let Some(taskbar) = &mut state.taskbar {
                        taskbar.hover_tick();
                    }
                    // 看门狗：两种失效在这里都看不出来——被任务栏压到下层（画面被任务栏盖住）
                    // 与分层表面被 DWM 丢弃（窗口正常但整块透明），且都不一定伴随可订阅事件。
                    let reason = match state.taskbar.as_mut() {
                        Some(taskbar) if taskbar.covered_by_taskbar() => Some("taskbar_relifted"),
                        Some(taskbar) if taskbar.is_blank() => Some("taskbar_blank_recovered"),
                        _ => None,
                    };
                    if let Some(reason) = reason {
                        if let Some(taskbar) = &mut state.taskbar {
                            taskbar.raise();
                            taskbar.invalidate();
                        }
                        crate::storage::log(reason);
                        taskbar_sync(hwnd, state);
                    }
                    // 悬停提示可见时才检查遮挡；被普通应用窗口盖住时重新置顶并记录边沿日志。
                    if let Some(taskbar) = &mut state.taskbar
                        && taskbar.relift_tip_if_covered()
                    {
                        crate::storage::log("taskbar_tip_relifted");
                    }
                } else if wparam == NOTICE_ICON_TIMER {
                    // 临时通知图标到时撤销：气泡已显示完，隐藏区不留图标。
                    // 若此时浮层创建失败或没有可显示内容，`update` 会按常驻入口保留它。
                    KillTimer(hwnd, NOTICE_ICON_TIMER);
                    state.notice_icon = false;
                    let _ = update(hwnd, state);
                } else {
                    let _ = update(hwnd, state);
                }
                0
            }
            WM_POWERBROADCAST => {
                if (wparam == 18 || wparam == 7)
                    && let Some(w) = &state.worker
                {
                    w.control.interrupt();
                    w.control.refresh();
                }
                1
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}
pub fn run(smoke: bool) -> Result<(), String> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = wide("CodexTaskbar.Window");
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            return Err("窗口注册失败".into());
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Codex Taskbar").as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err("托盘窗口创建失败".into());
        }
        let settings: crate::storage::Settings =
            crate::storage::load("settings.json").unwrap_or_default();
        let shared = Arc::new(Mutex::new(settings.clone()));
        let mut state = Box::new(State {
            views: Views::default(),
            icon: None,
            signature: (String::new(), false, 0),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            registered: false,
            worker: None,
            settings,
            shared: shared.clone(),
            notices: BTreeMap::new(),
            taskbar: None,
            // 浮层横向位置在内存里跨重建保留：退出全屏或 Explorer 重启后不跳回居中。
            taskbar_x: None,
            tray_fallback: false,
            no_content: false,
            notice_icon: false,
            suppressed_since: None,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *state) as *mut State as isize);
        // 点击任务栏、打开任务栏弹出层或切换前台窗口时，Shell 会把任务栏提到 topmost 组顶，
        // 把浮层整块盖住；这里用前台窗口变化事件立即补偿，不再等 5 秒心跳重绘。
        HOST.store(hwnd as isize, Ordering::Relaxed);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if let Err(e) = update(hwnd, &mut state) {
            DestroyWindow(hwnd);
            return Err(e);
        }
        if smoke {
            SetTimer(hwnd, 1, 300, None);
        } else {
            state.worker = Some(Worker::start(hwnd as usize, shared)?);
            SetTimer(hwnd, 2, 60000, None);
            SetTimer(hwnd, 5, TASKBAR_CHECK_MS, None);
            SetTimer(hwnd, 6, OVERLAY_WATCH_MS, None);
        }
        if std::env::args().any(|a| a == "--monitor-smoke") {
            SetTimer(hwnd, 3, 130000, None);
        }
        let mut message: MSG = zeroed();
        loop {
            let r = GetMessageW(&mut message, null_mut(), 0, 0);
            if r == 0 {
                break;
            }
            if r == -1 {
                DestroyWindow(hwnd);
                return Err("消息循环失败".into());
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if !hook.is_null() {
            UnhookWinEvent(hook);
        }
        HOST.store(0, Ordering::Relaxed);
        UnregisterClassW(class.as_ptr(), instance);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::QuotaWindow;

    fn snapshot(windows: &[(&str, f64, Option<i64>)]) -> QuotaSnapshot {
        QuotaSnapshot {
            windows: windows
                .iter()
                .map(|(kind, remaining, resets_at)| QuotaWindow {
                    kind: (*kind).into(),
                    remaining: *remaining,
                    resets_at: *resets_at,
                })
                .collect(),
            reset_count: None,
            reset_details: vec![],
            fetched_at: 100,
        }
    }

    fn ok(snapshot: QuotaSnapshot) -> View {
        View {
            snapshot: Some(snapshot),
            error: None,
            unverified_cache: false,
        }
    }

    fn views(platforms: Vec<(&'static str, View)>) -> Views {
        Views {
            platforms: platforms
                .into_iter()
                .map(|(id, view)| crate::worker::PlatformView { id, view })
                .collect(),
        }
    }

    fn codex_view(used: i64, fetched_at: u64) -> View {
        View {
            snapshot: Some(crate::provider::QuotaSnapshot::from(
                crate::usage::parse(
                    &serde_json::json!({
                        "rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":used}}
                    }),
                    fetched_at,
                )
                .unwrap(),
            )),
            error: None,
            unverified_cache: false,
        }
    }

    #[test]
    fn stale_cache_does_not_appear_fresh() {
        let mut v = codex_view(27, 100);
        v.error = Some("更新失败".into());
        assert_eq!(v.text_for(window_kind::FIVE_HOUR, 101), "73");
        assert!(views_tooltip(&views(vec![("codex", v.clone())]), &[], 101).contains("缓存"));
        assert_eq!(v.text_for(window_kind::FIVE_HOUR, 1901), "--");
        assert!(views_tooltip(&views(vec![("codex", v)]), &[], 1901).contains("过期"));
    }

    #[test]
    fn connection_menu_shows_open_code_as_unavailable() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetMenuItemCount, GetMenuState, GetMenuStringW, GetSubMenu, MF_BYPOSITION,
        };
        unsafe {
            let menu = CreatePopupMenu();
            assert!(!menu.is_null());
            append_connection_menu(menu, true);
            let submenu = GetSubMenu(menu, 0);
            let mut label = [0u16; 64];
            let len = GetMenuStringW(submenu, 0, label.as_mut_ptr(), 64, MF_BYPOSITION);
            let flags = GetMenuState(submenu, 0, MF_BYPOSITION);
            let count = GetMenuItemCount(submenu);
            DestroyMenu(menu);
            assert_eq!(count, 2);
            assert!(len > 0);
            assert_eq!(
                String::from_utf16_lossy(&label[..len as usize]),
                "OpenCode Go（暂未开放）"
            );
            assert_ne!(flags, u32::MAX);
            assert_ne!(flags & MF_GRAYED, 0);
        }
    }

    #[test]
    fn connection_menu_offers_codex_alongside_disabled_provider() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetMenuItemID, GetMenuState, GetSubMenu, MF_BYPOSITION,
        };
        for available in [true, false] {
            unsafe {
                let menu = CreatePopupMenu();
                assert!(!menu.is_null());
                append_connection_menu(menu, available);
                let submenu = GetSubMenu(menu, 0);
                let id = GetMenuItemID(submenu, 1);
                let flags = GetMenuState(submenu, 1, MF_BYPOSITION);
                DestroyMenu(menu);
                assert_eq!(id as usize, CONNECT_CODEX);
                assert_ne!(flags, u32::MAX);
                assert_eq!(flags & MF_GRAYED == 0, available);
            }
        }
    }

    #[test]
    fn notification_thresholds() {
        assert_eq!(notification_band(21.0), 0);
        assert_eq!(notification_band(20.0), 1);
        assert_eq!(notification_band(10.0), 3);
    }

    #[test]
    fn cached_tooltip_fits_native_limit() {
        let v = View {
            snapshot: Some(crate::provider::QuotaSnapshot::from(
                crate::usage::parse(
                    &serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":27,"resetsAt":1790931230},"secondary":{"windowDurationMins":10080,"usedPercent":39,"resetsAt":1791064657}}}),
                    1790922863,
                )
                .unwrap(),
            )),
            error: Some("认证失效（HTTP 401），请在 Codex 重新登录".into()),
            unverified_cache: true,
        };
        let tip = views_tooltip(&views(vec![("codex", v)]), &[], 1790924764);
        assert!(tip.lines().nth(2).unwrap().starts_with("缓存更新："));
        // Cache time must survive native truncation even when an error is present.
        let visible = String::from_utf16_lossy(&tip.encode_utf16().take(127).collect::<Vec<_>>());
        assert!(visible.contains(tip.lines().nth(2).unwrap()));
        assert!(
            tip.encode_utf16().count() <= 127,
            "Tooltip exceeds native limit: {}",
            tip.encode_utf16().count()
        );
    }

    #[test]
    fn single_platform_tooltip_titles_the_platform() {
        let view = ok(snapshot(&[
            (window_kind::FIVE_HOUR, 98.0, Some(1795748415)),
            (window_kind::WEEKLY, 78.0, Some(1796214972)),
        ]));
        let tip = views_tooltip(&views(vec![("codex", view)]), &[], 101);
        // 旧默认槽停用后标题跟随实际平台，不再固定写 "Codex Usage"。
        assert!(tip.starts_with("Codex 额度\n"));
        assert!(tip.contains("5小时剩余：98%"));
        assert!(tip.contains("本周剩余：78%"));
        assert!(!tip.contains("本月剩余"));
    }

    #[test]
    fn two_platform_tooltip_shows_both_summaries_first() {
        let codex = ok(snapshot(&[
            (window_kind::FIVE_HOUR, 98.0, None),
            (window_kind::WEEKLY, 78.0, None),
        ]));
        let opencode = ok(snapshot(&[
            (window_kind::FIVE_HOUR, 85.0, None),
            (window_kind::WEEKLY, 62.0, None),
            (window_kind::MONTHLY, 91.0, None),
        ]));
        let all = views(vec![("codex", codex), ("opencode", opencode)]);
        let tip = views_tooltip(&all, &[], 101);
        let lines: Vec<&str> = tip.lines().collect();
        assert_eq!(lines[0], "Codex：5小时 98% · 本周 78%");
        assert_eq!(lines[1], "OpenCode Go：5小时 85% · 本周 62% · 本月 91%");
        assert_eq!(lines[2], "Codex");
        // 明细层固定展开首个平台，图标窗口选择不影响摘要顺序。
        assert!(!tip.contains("本月剩余"));
        assert!(tip.encode_utf16().count() <= TIP_LIMIT);
    }

    #[test]
    fn tooltip_detail_follows_first_platform() {
        let only = views(vec![(
            "opencode",
            ok(snapshot(&[(window_kind::FIVE_HOUR, 85.0, None)])),
        )]);
        assert!(
            views_tooltip(&only, &[], 101)
                .lines()
                .next()
                .is_some_and(|line| line.starts_with("OpenCode Go"))
        );
        assert_eq!(
            views_tooltip(&Views::default(), &[], 101),
            "尚未连接托管账户"
        );
        assert!(views_tooltip(&only, &[], 1901).contains("过期"));
        assert_eq!(
            only.platforms[0].view.text_for(window_kind::FIVE_HOUR, 101),
            "85"
        );
        assert_eq!(
            only.platforms[0].view.text_for(window_kind::WEEKLY, 101),
            "--"
        );
    }

    #[test]
    fn icon_text_shows_one_line_per_enabled_platform() {
        let settings = crate::storage::Settings::default();
        let single = views(vec![(
            "codex",
            ok(snapshot(&[(window_kind::FIVE_HOUR, 98.0, None)])),
        )]);
        assert_eq!(icon_text(&single, &[], &settings, 101), "98");
        let both = views(vec![
            (
                "codex",
                ok(snapshot(&[
                    (window_kind::FIVE_HOUR, 98.0, None),
                    (window_kind::WEEKLY, 78.0, None),
                ])),
            ),
            (
                "opencode",
                ok(snapshot(&[
                    (window_kind::FIVE_HOUR, 67.0, None),
                    (window_kind::WEEKLY, 60.0, None),
                    (window_kind::MONTHLY, 15.0, None),
                ])),
            ),
        ]);
        // Codex 默认五小时、OpenCode Go 默认本月；两行顺序与平台顺序一致。
        assert_eq!(icon_text(&both, &[], &settings, 101), "98\n15");
        assert!(!icon_stale(&both, &[], 101));
        // 没有平台槽也没有托管账户：图标只显示未知，不再回退到旧默认槽占位。
        assert_eq!(icon_text(&Views::default(), &[], &settings, 101), "--");
        assert!(icon_stale(&Views::default(), &[], 101));
        let errored = views(vec![
            (
                "codex",
                ok(snapshot(&[(window_kind::FIVE_HOUR, 98.0, None)])),
            ),
            (
                "opencode",
                View {
                    snapshot: None,
                    error: Some("网络超时".into()),
                    unverified_cache: false,
                },
            ),
        ]);
        assert!(icon_stale(&errored, &[], 101));
        assert_eq!(icon_text(&errored, &[], &settings, 101), "98\n!");
        let pending = views(vec![
            (
                "codex",
                ok(snapshot(&[(window_kind::FIVE_HOUR, 98.0, None)])),
            ),
            ("opencode", View::default()),
        ]);
        assert_eq!(icon_text(&pending, &[], &settings, 101), "98\n··");
    }

    #[test]
    fn icon_window_setting_selects_per_platform_window() {
        let both = views(vec![
            (
                "codex",
                ok(snapshot(&[
                    (window_kind::FIVE_HOUR, 98.0, None),
                    (window_kind::WEEKLY, 78.0, None),
                ])),
            ),
            (
                "opencode",
                ok(snapshot(&[
                    (window_kind::FIVE_HOUR, 67.0, None),
                    (window_kind::WEEKLY, 60.0, None),
                    (window_kind::MONTHLY, 15.0, None),
                ])),
            ),
        ]);
        let mut settings = crate::storage::Settings::default();
        for (platform, kind) in [
            ("codex", window_kind::WEEKLY),
            ("opencode", window_kind::FIVE_HOUR),
        ] {
            settings.icon_windows.insert(platform.into(), kind.into());
        }
        assert_eq!(icon_text(&both, &[], &settings, 101), "78\n67");
        // 不支持的窗口名回退到平台默认窗口，非法值不参与渲染。
        let mut broken = crate::storage::Settings::default();
        broken
            .icon_windows
            .insert("codex".into(), window_kind::MONTHLY.into());
        broken
            .icon_windows
            .insert("opencode".into(), "week".into());
        assert_eq!(icon_kind(&broken, "codex"), window_kind::FIVE_HOUR);
        assert_eq!(icon_kind(&broken, "opencode"), window_kind::MONTHLY);
        assert_eq!(icon_text(&both, &[], &broken, 101), "98\n15");
    }

    #[test]
    fn window_menu_ids_round_trip_to_kind() {
        for platform in ["codex", "opencode"] {
            for (index, kind) in supported_windows(platform).iter().enumerate() {
                assert_eq!(
                    window_choice(window_menu_id(platform, index)),
                    Some((platform, *kind))
                );
                assert!(!window_label(kind).is_empty());
            }
        }
        assert_eq!(window_choice(119), None);
        // 每平台只暴露自己的窗口：Codex 无本月，越界索引不落到任何窗口。
        assert_eq!(window_choice(121), Some(("codex", window_kind::WEEKLY)));
        assert_eq!(window_choice(122), None);
        assert_eq!(window_choice(132), Some(("opencode", window_kind::MONTHLY)));
        assert_eq!(window_choice(139), None);
        assert_eq!(window_choice(REFRESH), None);
        assert_eq!(
            window_choice(window_menu_id("codex", 0)),
            Some(("codex", window_kind::FIVE_HOUR))
        );
    }

    #[test]
    fn platform_labels_and_titles_are_stable() {
        assert_eq!(platform_label("codex"), "Codex");
        assert_eq!(platform_label("opencode"), "OpenCode Go");
        assert_eq!(menu_title("codex", true), "Codex Usage");
        assert_eq!(menu_title("codex", false), "Codex");
        assert_eq!(menu_title("opencode", true), "OpenCode Go");
        assert!(supports_reset("codex"));
        assert!(!supports_reset("opencode"));
    }

    #[test]
    fn unknown_platform_errors_do_not_show_numbers() {
        let view = View {
            snapshot: None,
            error: Some("未配置 OPENCODE_API_KEY".into()),
            unverified_cache: false,
        };
        assert_eq!(view.text_for(window_kind::FIVE_HOUR, 101), "--");
        assert_eq!(view.summary(101), "未配置 OPENCODE_API_KEY");
    }

    #[test]
    fn fit_keeps_whole_lines_only() {
        assert_eq!(fit(&["a".repeat(60), "b".repeat(80)]), "a".repeat(60));
        // 首行自身超限时按码元裁剪，保证不会返回空提示。
        let long = "字".repeat(200);
        let tip = fit(&[long]);
        assert_eq!(tip.encode_utf16().count(), TIP_LIMIT);
    }

    #[test]
    fn taskbar_data_follows_order_and_visibility() {
        let mut settings = crate::storage::Settings {
            opencode_enabled: true,
            ..Default::default()
        };
        settings.taskbar.order = vec!["opencode".into()];
        let data = views(vec![
            (
                "codex",
                ok(snapshot(&[(window_kind::FIVE_HOUR, 92.0, Some(50))])),
            ),
            (
                "opencode",
                ok(snapshot(&[(window_kind::MONTHLY, 18.0, None)])),
            ),
        ]);
        let ordered = taskbar_data(&data, &settings, 200);
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[0].short, "Go");
        assert_eq!(ordered[1].short, "GPT");
        assert_eq!(ordered[0].windows[2].remaining, Some(18.0));
        assert_eq!(ordered[0].windows[0].remaining, None);

        settings.taskbar.hidden = vec!["codex".into()];
        let filtered = taskbar_data(&data, &settings, 200);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].short, "Go");
    }

    #[test]
    fn taskbar_data_degrades_without_snapshot() {
        let settings = crate::storage::Settings::default();
        // 旧默认槽已停用：没有平台视图时不再伪造 GPT 占位块。
        assert!(taskbar_data(&Views::default(), &settings, 200).is_empty());
        let stale = taskbar_data(&views(vec![("opencode", View::default())]), &settings, 200);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].short, "Go");
        assert!(stale[0].stale);
        assert!(
            stale[0]
                .windows
                .iter()
                .all(|window| window.remaining.is_none())
        );
    }

    /// 抑制要连续成立满 `SUPPRESS_DWELL` 才生效，中途失效即重新计时。
    #[test]
    fn dwell_needs_continuous_suppression() {
        let start = Instant::now();
        let mut since = None;
        // 第一次命中：只记录起点，不立即销毁。
        assert!(!dwell_elapsed(&mut since, start));
        // 抖动消失后调用方清空，计时重来。
        since = None;
        let later = start + Duration::from_millis(1000);
        assert!(!dwell_elapsed(&mut since, later));
        // 同一段持续状态下满 `SUPPRESS_DWELL` 才返回 true。
        assert!(dwell_elapsed(&mut since, later + SUPPRESS_DWELL));
    }

    fn managed_account(name: &str, remaining: Option<f64>) -> AccountData {
        AccountData {
            name: name.into(),
            glyph: crate::taskbar::Glyph::Circle,
            color: None,
            windows: vec![],
            remaining,
            weekly: Some(60.0),
            resets_at: Some(1_700_000_000),
            weekly_resets_at: Some(1_700_600_000),
            updated_at: Some(1_699_999_000),
            status: "监控中".into(),
        }
    }

    #[test]
    fn tray_fallback_follows_first_managed_account_five_hour() {
        let settings = crate::storage::Settings::default();
        let account = managed_account("工作", Some(87.0));
        assert_eq!(
            icon_text(
                &Views::default(),
                std::slice::from_ref(&account),
                &settings,
                101
            ),
            "87"
        );
        assert!(!icon_stale(
            &Views::default(),
            std::slice::from_ref(&account),
            101
        ));
        let tip = views_tooltip(&Views::default(), std::slice::from_ref(&account), 101);
        assert!(tip.contains("工作"));
        assert!(tip.contains("87%"));
        // 未知额度仍然是未知：不显示 0%，图标带告警。
        let unknown = managed_account("工作", None);
        assert_eq!(
            icon_text(
                &Views::default(),
                std::slice::from_ref(&unknown),
                &settings,
                101
            ),
            "--"
        );
        assert!(icon_stale(
            &Views::default(),
            std::slice::from_ref(&unknown),
            101
        ));
    }

    #[test]
    fn tray_fallback_prefers_managed_account_over_platform_views() {
        // OpenCode 平台槽存在时，兜底图标仍只反映托管账户 5h，tooltip 以账户行开头。
        let settings = crate::storage::Settings::default();
        let platform = views(vec![("opencode", View::default())]);
        let account = managed_account("工作", Some(64.0));
        let accounts = std::slice::from_ref(&account);
        assert_eq!(icon_text(&platform, accounts, &settings, 101), "64");
        assert!(!icon_stale(&platform, accounts, 101));
        let tip = views_tooltip(&platform, accounts, 101);
        assert!(
            tip.lines()
                .next()
                .is_some_and(|line| line.starts_with("工作：5h 64%"))
        );
        assert!(tip.contains("OpenCode Go"));
        // 没有托管账户时仍回退平台槽数值，保持仅 OpenCode 场景不变。
        assert_eq!(icon_text(&platform, &[], &settings, 101), "··");
    }

    #[test]
    fn notification_text_fits_buffer_and_keeps_surrogate_pairs() {
        // 128 个汉字远超通知缓冲区：截断后必须给结尾空字符留位，否则写入越界会终止进程。
        let long = "额".repeat(128);
        let units = bounded_utf16(&format!("{long} 额度提醒"), 64);
        assert!(units.len() <= 63);
        // 截断点落在代理对中间时必须退一位，不能留下孤立高代理。
        let emoji = "😀".repeat(40);
        let units = bounded_utf16(&emoji, 64);
        assert!(units.len() <= 63);
        assert_eq!(units.len() % 2, 0);
        assert!(!units.last().is_some_and(|unit| (0xD800..=0xDBFF).contains(unit)));
        // 空文本与短文本原样保留，不额外补位。
        assert!(bounded_utf16("", 64).is_empty());
        assert_eq!(bounded_utf16("abc", 64), vec![b'a' as u16, b'b' as u16, b'c' as u16]);
    }

    #[test]
    fn notice_timer_failure_clears_icon_but_preserves_sent_result() {
        let icon = std::cell::Cell::new(true);
        let sent = finish_notice(true, || false, || icon.set(false));
        assert!(sent, "已发送的通知仍须去重，不能因清理失败重复发送");
        assert!(!icon.get(), "撤销定时器创建失败时必须立即清除临时图标");
    }

    #[test]
    fn notice_send_failure_clears_icon_without_starting_timer() {
        let icon = std::cell::Cell::new(true);
        let sent = finish_notice(
            false,
            || panic!("发送失败不应启动定时器"),
            || icon.set(false),
        );
        assert!(!sent, "发送失败不能置位去重，下一轮应可重试");
        assert!(!icon.get());
    }

    #[test]
    fn notice_success_keeps_icon_until_scheduled_cleanup() {
        let icon = std::cell::Cell::new(true);
        let timer_started = std::cell::Cell::new(false);
        let sent = finish_notice(
            true,
            || {
                timer_started.set(true);
                true
            },
            || icon.set(false),
        );
        assert!(sent);
        assert!(timer_started.get());
        assert!(icon.get(), "定时器成功时暂时保留图标，不能立即撤销气泡");
    }

    #[test]
    fn notice_step_dedupes_by_period_and_band() {
        // 首次跌破 20%：需要提醒。
        assert!(matches!(notice_step(Some(10), 1, (None, 0)), Notice::Send(1)));
        // 同一周期同一阈值已提醒：不再重复。
        assert!(matches!(notice_step(Some(10), 1, (Some(10), 1)), Notice::Duplicate));
        // 继续跌破 10%：仍要提醒，并记录更低的阈值位。
        assert!(matches!(notice_step(Some(10), 3, (Some(10), 1)), Notice::Send(3)));
        // 额度回到安全区：清空已提醒记录。
        assert!(matches!(notice_step(Some(10), 0, (Some(10), 3)), Notice::Reset));
        // 新的重置周期：旧记录作废。
        assert!(matches!(notice_step(Some(20), 1, (Some(10), 1)), Notice::Send(1)));
    }

    #[test]
    fn notice_state_is_isolated_per_account() {
        let a = AccountId::try_from("a".repeat(32)).unwrap();
        let b = AccountId::try_from("b".repeat(32)).unwrap();
        let mut notices: BTreeMap<AccountId, (Option<i64>, u8)> = BTreeMap::new();
        // 账户 A 提醒后只写自己的键。
        notices.insert(a, (Some(10), 1));
        // 账户 B 重置时刻相同但没有记录：仍需提醒，不会被 A 吞掉。
        let seen = notices.get(&b).copied().unwrap_or((None, 0));
        assert!(matches!(notice_step(Some(10), 1, seen), Notice::Send(1)));
        // 账户 A 同一周期同一阈值已提醒。
        let seen = notices.get(&a).copied().unwrap_or((None, 0));
        assert!(matches!(notice_step(Some(10), 1, seen), Notice::Duplicate));
    }

    #[test]
    fn tray_icon_is_needed_without_content_or_while_sending_a_notice() {
        assert!(tray_needed(true, false, false), "浮层创建失败必须兜底");
        assert!(tray_needed(false, true, false), "没有可显示内容必须留入口");
        assert!(tray_needed(false, false, true), "正在发送提醒时临时注册图标");
        // 平时不占用托盘隐藏区：只开着提醒、没有提醒要发时不应有图标。
        assert!(!tray_needed(false, false, false), "常规状态只有浮层");
    }
}
