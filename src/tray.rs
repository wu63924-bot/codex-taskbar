use crate::{
    codex,
    icon::{self, Icon},
    provider::{QuotaSnapshot, window_kind},
};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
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
            if e.contains("登录") || e.contains("未找到") {
                "--".into()
            } else {
                "!".into()
            }
        } else {
            "··".into()
        }
    }
    pub fn tooltip(&self, now: u64) -> String {
        let mut lines = vec!["Codex Usage".to_string()];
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
            lines.push(format!(
                "5小时剩余：{}",
                percent(five.map(|w| w.remaining))
            ));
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
            if weekly.is_some_and(|w| w.remaining <= 0.0) {
                lines.push("本周额度已耗尽".into());
            }
        } else if self.error.is_none() {
            lines.push("正在获取额度".into());
        }
        lines.join("\n")
    }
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
    view: View,
    icon: Option<Icon>,
    signature: (String, bool, i32),
    taskbar_created: u32,
    registered: bool,
    worker: Option<crate::worker::Worker>,
    settings: crate::storage::Settings,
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
    let stale = state.view.error.is_some()
        || state.view.unverified_cache
        || (state.view.snapshot.is_some() && state.view.usable(now).is_none());
    let signature = (state.view.text(now), stale, size);
    let replacement = if state.icon.is_none() || signature != state.signature {
        Some(icon::render(&signature.0, size, stale)?)
    } else {
        None
    };
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK;
    d.hIcon = replacement.as_ref().or(state.icon.as_ref()).unwrap().0;
    let tip: Vec<u16> = state.view.tooltip(now).encode_utf16().take(127).collect();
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
    if !state.settings.notifications || state.view.error.is_some() || state.view.unverified_cache {
        return;
    }
    let Some(window) = state
        .view
        .usable(codex::now())
        .and_then(|s| s.window(window_kind::FIVE_HOUR))
    else {
        return;
    };
    if state.notice_period != window.resets_at {
        state.notice_period = window.resets_at;
        state.notice_mask = 0;
    }
    let band = notification_band(window.remaining);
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
    let title = wide("Codex 额度提醒");
    d.szInfoTitle[..title.len()].copy_from_slice(&title);
    let message = wide(&format!("5小时剩余：{}", percent(Some(window.remaining))));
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
unsafe fn menu(hwnd: HWND, pointer: *mut State) {
    unsafe {
        let m = CreatePopupMenu();
        {
            let state = &*pointer;
            append(m, 0, "Codex Usage", MF_STRING | MF_GRAYED);
            if let Some(e) = &state.view.error {
                append(m, 0, e, MF_STRING | MF_GRAYED);
            }
            if state.view.unverified_cache {
                append(m, 0, "上次运行缓存，账户待核实", MF_STRING | MF_GRAYED);
            }
            if state.view.snapshot.is_some() && state.view.usable(codex::now()).is_none() {
                append(m, 0, "数据已过期，以下为最后已知值", MF_STRING | MF_GRAYED);
            }
            if let Some(s) = &state.view.snapshot {
                append(
                    m,
                    0,
                    &format!(
                        "5小时剩余：{}",
                        percent(s.window(window_kind::FIVE_HOUR).map(|w| w.remaining))
                    ),
                    MF_STRING | MF_GRAYED,
                );
                append(
                    m,
                    0,
                    &format!(
                        "本周剩余：{}",
                        percent(s.window(window_kind::WEEKLY).map(|w| w.remaining))
                    ),
                    MF_STRING | MF_GRAYED,
                );
                append(
                    m,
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
                        m,
                        0,
                        &format!("重置机会到期：{}", local_time(c.expires_at, true)),
                        MF_STRING | MF_GRAYED,
                    );
                }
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
                match crate::storage::save("settings.json", &next) {
                    Ok(()) => state.settings = next,
                    Err(e) => {
                        MessageBoxW(
                            hwnd,
                            wide(&e).as_ptr(),
                            wide("Codex Taskbar").as_ptr(),
                            MB_OK | MB_ICONERROR,
                        );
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
                    state.view = w.control.view.lock().unwrap().clone();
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
        let mut state = Box::new(State {
            view: View::default(),
            icon: None,
            signature: (String::new(), false, 0),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            registered: false,
            worker: None,
            settings: crate::storage::load("settings.json").unwrap_or_default(),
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
            state.worker = Some(crate::worker::Worker::start(hwnd as usize)?);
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
    #[test]
    fn stale_cache_does_not_appear_fresh() {
        let s=crate::provider::QuotaSnapshot::from(crate::usage::parse(&serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":27}}}),100).unwrap());
        let v = View {
            snapshot: Some(s),
            error: Some("更新失败".into()),
            unverified_cache: false,
        };
        assert_eq!(v.text(101), "73");
        assert!(v.tooltip(101).contains("缓存"));
        assert_eq!(v.text(1901), "--");
        assert!(v.tooltip(1901).contains("过期"));
    }
    #[test]
    fn notification_thresholds() {
        assert_eq!(notification_band(21.0), 0);
        assert_eq!(notification_band(20.0), 1);
        assert_eq!(notification_band(10.0), 3);
    }
    #[test]
    fn cached_tooltip_fits_native_limit() {
        let s=crate::provider::QuotaSnapshot::from(crate::usage::parse(&serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":27,"resetsAt":1790931230},"secondary":{"windowDurationMins":10080,"usedPercent":39,"resetsAt":1791064657}}}),1790922863).unwrap());
        let v = View {
            snapshot: Some(s),
            error: Some("认证失效（HTTP 401），请在 Codex 重新登录".into()),
            unverified_cache: true,
        };
        let tip = v.tooltip(1790924764);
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
}
