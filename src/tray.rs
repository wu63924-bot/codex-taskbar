use crate::{
    codex,
    icon::{self, Icon},
    provider::{QuotaSnapshot, window_kind},
    worker::{Views, Worker},
};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
};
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

const CALLBACK: u32 = WM_APP + 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
pub const UPDATE: u32 = WM_APP + 2;
const REFRESH: usize = 100;
const STARTUP: usize = 101;
const NOTIFICATIONS: usize = 102;
const ABOUT: usize = 103;
const EXIT: usize = 104;
const ENABLE_OPENCODE: usize = 105;
const MAIN_CODEX: usize = 110;
const MAIN_OPENCODE: usize = 111;
/// 通知区域提示文本上限（UTF-16 码元）。
const TIP_LIMIT: usize = 127;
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
    pub fn text(&self, now: u64) -> String {
        if let Some(s) = self.usable(now) {
            return s
                .window(window_kind::FIVE_HOUR)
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
/// 平台 id → 菜单标识。
fn main_menu_id(id: &str) -> usize {
    match id {
        "opencode" => MAIN_OPENCODE,
        _ => MAIN_CODEX,
    }
}
/// 菜单标识 → 平台 id。
fn menu_platform(item: usize) -> &'static str {
    match item {
        MAIN_OPENCODE => "opencode",
        _ => "codex",
    }
}
/// 分组标题；默认单平台沿用原有标题，保持界面等价。
fn menu_title(id: &str, single: bool) -> String {
    if single && matches!(id, "codex") {
        return "Codex Usage".into();
    }
    platform_label(id).into()
}
/// 主平台 id：设置值不可用（平台被禁用）时回退到第一个可用平台。
fn main_id(views: &Views, configured: &str) -> Option<&'static str> {
    views
        .platforms
        .iter()
        .find(|platform| platform.id == configured)
        .or_else(|| views.platforms.first())
        .map(|platform| platform.id)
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
/// 组合 Tooltip：单平台与改造前逐字一致；多平台先给每个平台一行摘要，再展开主平台明细，
/// 这样即使突破提示上限被截断，两个平台的核心数值也总在前面。
fn views_tooltip(views: &Views, now: u64, configured: &str) -> String {
    let Some(main) = main_id(views, configured) else {
        return "Codex Usage".into();
    };
    let Some(primary) = views.view(main) else {
        return "Codex Usage".into();
    };
    let mut lines = Vec::with_capacity(views.platforms.len() * 4 + 8);
    if views.platforms.len() == 1 {
        lines.push("Codex Usage".to_string());
        lines.extend(primary.tooltip_lines(now));
        return fit(&lines);
    }
    for platform in &views.platforms {
        lines.push(format!(
            "{}：{}",
            platform_label(platform.id),
            platform.view.summary(now)
        ));
    }
    lines.push(platform_label(main).to_string());
    lines.extend(primary.tooltip_lines(now));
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
struct State {
    views: Views,
    icon: Option<Icon>,
    signature: (String, bool, i32),
    taskbar_created: u32,
    registered: bool,
    worker: Option<Worker>,
    settings: crate::storage::Settings,
    shared: Arc<Mutex<crate::storage::Settings>>,
    notice_period: Option<i64>,
    notice_mask: u8,
}
fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}
fn update(hwnd: HWND, state: &mut State) -> Result<(), String> {
    let now = codex::now();
    let size = tray_size(hwnd);
    let main = state.settings.main_platform.clone();
    let view = state.views.primary(&main).cloned().unwrap_or_default();
    let stale = view.error.is_some()
        || view.unverified_cache
        || (view.snapshot.is_some() && view.usable(now).is_none());
    let signature = (view.text(now), stale, size);
    let replacement = if state.icon.is_none() || signature != state.signature {
        Some(icon::render(&signature.0, size, stale)?)
    } else {
        None
    };
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK;
    d.hIcon = replacement.as_ref().or(state.icon.as_ref()).unwrap().0;
    let tip: Vec<u16> = views_tooltip(&state.views, now, &main)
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
fn notify(hwnd: HWND, state: &mut State) {
    if !state.settings.notifications {
        return;
    }
    let Some(main) = main_id(&state.views, &state.settings.main_platform) else {
        return;
    };
    let Some((period, remaining)) = state
        .views
        .view(main)
        .filter(|view| view.error.is_none() && !view.unverified_cache)
        .and_then(|view| view.usable(codex::now()))
        .and_then(|s| s.window(window_kind::FIVE_HOUR))
        .map(|w| (w.resets_at, w.remaining))
    else {
        return;
    };
    if state.notice_period != period {
        state.notice_period = period;
        state.notice_mask = 0;
    }
    let band = notification_band(remaining);
    if band == 0 {
        state.notice_mask = 0;
        return;
    }
    if band & !state.notice_mask == 0 {
        return;
    }
    state.notice_mask |= band;
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
    let title = wide(&format!("{} 额度提醒", platform_label(main)));
    d.szInfoTitle[..title.len()].copy_from_slice(&title);
    let message = wide(&format!("5小时剩余：{}", percent(Some(remaining))));
    d.szInfo[..message.len()].copy_from_slice(&message);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}
unsafe fn append(menu: HMENU, id: usize, text: &str, flags: u32) {
    unsafe {
        AppendMenuW(menu, flags, id, wide(text).as_ptr());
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
                *state.shared.lock().unwrap() = next.clone();
                state.settings = next;
                state.notice_period = None;
                state.notice_mask = 0;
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
        {
            let state = &*pointer;
            let now = codex::now();
            let single = state.views.platforms.len() <= 1;
            let main = main_id(&state.views, &state.settings.main_platform);
            if state.views.platforms.is_empty() {
                append(m, 0, "Codex Usage", MF_STRING | MF_GRAYED);
            }
            for (index, platform) in state.views.platforms.iter().enumerate() {
                if index > 0 {
                    append(m, 0, "", MF_SEPARATOR);
                }
                append(m, 0, &menu_title(platform.id, single), MF_STRING | MF_GRAYED);
                append_platform(m, platform.id, &platform.view, now);
            }
            append(m, 0, "", MF_SEPARATOR);
            append(m, REFRESH, "立即刷新", MF_STRING);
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
            let p = CreatePopupMenu();
            for platform in &state.views.platforms {
                append(
                    p,
                    main_menu_id(platform.id),
                    platform_label(platform.id),
                    MF_STRING
                        | if main == Some(platform.id) {
                            MF_CHECKED
                        } else {
                            0
                        },
                );
            }
            append(m, p as usize, "主图标平台", MF_POPUP);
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
            REFRESH => {
                if let Some(w) = &state.worker {
                    w.control.refresh();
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
                save_settings(hwnd, state, next);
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
            MAIN_CODEX | MAIN_OPENCODE => {
                let target = menu_platform(selected);
                if state.settings.main_platform != target {
                    let mut next = state.settings.clone();
                    next.main_platform = target.to_string();
                    if save_settings(hwnd, state, next) {
                        state.icon = None;
                        let _ = update(hwnd, state);
                    }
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
                let _ = update(hwnd, state);
                notify(hwnd, state);
                0
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                state.icon = None;
                let _ = update(hwnd, state);
                0
            }
            CALLBACK => {
                match (lparam as u32) & 0xffff {
                    WM_CONTEXTMENU | WM_RBUTTONUP => menu(hwnd, p),
                    NIN_SELECT | NIN_KEYSELECT => {
                        if let Some(w) = &state.worker {
                            w.control.refresh();
                        }
                    }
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
                } else {
                    let _ = update(hwnd, state);
                }
                0
            }
            WM_POWERBROADCAST => {
                if (wparam == 18 || wparam == 7)
                    && let Some(w) = &state.worker
                {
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
            notice_period: None,
            notice_mask: 0,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *state) as *mut State as isize);
        if let Err(e) = update(hwnd, &mut state) {
            DestroyWindow(hwnd);
            return Err(e);
        }
        if smoke {
            SetTimer(hwnd, 1, 300, None);
        } else {
            state.worker = Some(Worker::start(hwnd as usize, shared)?);
            SetTimer(hwnd, 2, 60000, None);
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
        assert_eq!(v.text(101), "73");
        assert!(views_tooltip(&views(vec![("codex", v.clone())]), 101, "codex").contains("缓存"));
        assert_eq!(v.text(1901), "--");
        assert!(views_tooltip(&views(vec![("codex", v)]), 1901, "codex").contains("过期"));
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
        let tip = views_tooltip(&views(vec![("codex", v)]), 1790924764, "codex");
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
    fn single_platform_tooltip_keeps_original_title() {
        let view = ok(snapshot(&[
            (window_kind::FIVE_HOUR, 98.0, Some(1795748415)),
            (window_kind::WEEKLY, 78.0, Some(1796214972)),
        ]));
        let tip = views_tooltip(&views(vec![("codex", view)]), 101, "codex");
        assert!(tip.starts_with("Codex Usage\n"));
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
        let tip = views_tooltip(&all, 101, "codex");
        let lines: Vec<&str> = tip.lines().collect();
        assert_eq!(lines[0], "Codex：5小时 98% · 本周 78%");
        assert_eq!(lines[1], "OpenCode Go：5小时 85% · 本周 62% · 本月 91%");
        assert_eq!(lines[2], "Codex");
        // 主平台切到 OpenCode Go 后摘要顺序不变，明细层跟随主平台。
        let switched = views_tooltip(&all, 101, "opencode");
        let lines: Vec<&str> = switched.lines().collect();
        assert_eq!(lines[0], "Codex：5小时 98% · 本周 78%");
        assert!(lines.contains(&"OpenCode Go"));
        assert!(switched.contains("本月剩余：91%"));
        assert!(switched.encode_utf16().count() <= TIP_LIMIT);
    }

    #[test]
    fn main_platform_falls_back_when_disabled() {
        let all = views(vec![("codex", codex_view(10, 100))]);
        assert_eq!(main_id(&all, "opencode"), Some("codex"));
        assert_eq!(main_id(&all, "codex"), Some("codex"));
        assert_eq!(main_id(&Views::default(), "codex"), None);
        let only = views(vec![(
            "opencode",
            ok(snapshot(&[(window_kind::FIVE_HOUR, 85.0, None)])),
        )]);
        assert!(views_tooltip(&only, 101, "opencode").starts_with("Codex Usage\n"));
        assert_eq!(
            only.primary("opencode").map(|v| v.text(101)),
            Some("85".into())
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
        assert_eq!(view.text(101), "--");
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
}
