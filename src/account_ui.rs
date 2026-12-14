//! 原生 Win32 账户管理窗口。
//!
//! 约束：只调用 [`Monitor`] 已有接口——查看、改名、图标、颜色、顺序、任务栏显隐、
//! 暂停/恢复、重新认证、添加与移除；不接触认证目录、Keyring 与真实额度。
//! 移除只解除应用绑定，不删除外部账户与凭据。默认登录账户只读展示。
use crate::{
    accounts::{AccountId, Icon},
    managed::{AccountView, Change, Monitor},
    provider::window_kind,
    taskbar::Glyph,
    tray::{local_time, percent, wide},
};
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicIsize, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::{COLOR_BTNFACE, DEFAULT_GUI_FONT, GetStockObject, GetSysColorBrush, HGDIOBJ},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::*,
    },
};

const CLASS: &str = "CodexTaskbar.Accounts";
/// 列表刷新定时器：窗口打开期间按固定间隔同步状态，不做秒级轮询额度。
const REFRESH_TIMER: usize = 1;
const REFRESH_MS: u32 = 1500;

const LIST: i32 = 1001;
const NAME: i32 = 1002;
const RENAME: i32 = 1003;
const ICON: i32 = 1004;
const COLOR: i32 = 1005;
const VISIBLE: i32 = 1006;
const UP: i32 = 1007;
const DOWN: i32 = 1008;
const TOGGLE: i32 = 1009;
const REMOVE: i32 = 1010;
const REAUTH: i32 = 1011;
const ADD: i32 = 1012;
const REFRESH: i32 = 1013;
const CLOSE: i32 = 1014;
const STATUS: i32 = 1015;
const SHOW_FIVE: i32 = 1017;
const SHOW_WEEKLY: i32 = 1018;
const NOTICE: i32 = 1016;

/// 当前打开的管理窗口；重复打开时只把已有窗口提到前台。
static OPEN: AtomicIsize = AtomicIsize::new(0);

/// 内置颜色（`0xRRGGBB`）；第一项为"默认"，即跟随任务栏调色板。
const COLORS: [(&str, Option<u32>); 7] = [
    ("默认", None),
    ("蓝色", Some(0x3b82f6)),
    ("绿色", Some(0x22c55e)),
    ("橙色", Some(0xf59e0b)),
    ("红色", Some(0xef4444)),
    ("紫色", Some(0xa855f7)),
    ("青色", Some(0x06b6d4)),
];

/// 账户图标到任务栏字形的映射；显示细节只在这里定义一次。
pub fn glyph_of(icon: Icon) -> Glyph {
    match icon {
        Icon::Platform => Glyph::Platform,
        Icon::Circle => Glyph::Circle,
        Icon::Square => Glyph::Square,
        Icon::Diamond => Glyph::Diamond,
    }
}

fn icon_of(glyph: Glyph) -> Icon {
    match glyph {
        Glyph::Platform => Icon::Platform,
        Glyph::Circle => Icon::Circle,
        Glyph::Square => Icon::Square,
        Glyph::Diamond => Icon::Diamond,
    }
}

struct Ui {
    monitor: Arc<Monitor>,
    accounts: Vec<AccountView>,
    selected: Option<usize>,
    /// 列表内容签名：内容未变时不重建列表框，避免打断鼠标操作与滚动位置。
    signature: String,
    /// 最近一次用户动作的失败原因：优先于后台状态提示，避免刚写入就被整窗刷新覆盖。
    error: Option<&'static str>,
}

/// 提示栏文案：用户动作失败的原因优先于后台状态提示。
fn notice_text<'a>(error: Option<&'a str>, background: Option<&'a str>) -> &'a str {
    error.or(background).unwrap_or("")
}

/// 没有选中账户时的状态行：有账户但未选中与完全没有账户是两回事。
fn idle_text(has_accounts: bool) -> &'static str {
    if has_accounts {
        "请先选择一个账户"
    } else {
        "尚未连接任何托管账户"
    }
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn window_of(account: &AccountView, kind: &str) -> Option<(f64, Option<i64>)> {
    account
        .snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.window(kind))
        .map(|window| (window.remaining, window.resets_at))
}

/// 列表行：字形、名称、5h、Weekly 与状态；未知额度写"未提供"，不臆造数值。
fn row(account: &AccountView) -> String {
    let five = window_of(account, window_kind::FIVE_HOUR);
    let weekly = window_of(account, window_kind::WEEKLY);
    format!(
        "{} {} · 5h {} · 周 {} · {}",
        glyph_of(account.icon).text(),
        account.name,
        percent(five.map(|w| w.0)),
        percent(weekly.map(|w| w.0)),
        account.status
    )
}

/// 选中账户的详情：状态、额度、重置时刻与最后更新时间。
fn status_text(account: &AccountView) -> String {
    let five = window_of(account, window_kind::FIVE_HOUR);
    let weekly = window_of(account, window_kind::WEEKLY);
    let updated = match account.updated_at {
        Some(at) => format!("最后更新 {}", local_time(Some(at), true)),
        None => "尚未成功获取".into(),
    };
    format!(
        "{} · {}\n5小时剩余 {}（重置 {}）　本周剩余 {}（重置 {}）\n{}",
        account.name,
        account.status,
        percent(five.map(|w| w.0)),
        local_time(five.and_then(|w| w.1), true),
        percent(weekly.map(|w| w.0)),
        local_time(weekly.and_then(|w| w.1), true),
        updated
    )
}

unsafe fn set_text(hwnd: HWND, id: i32, text: &str) {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if !control.is_null() {
            SetWindowTextW(control, wide(text).as_ptr());
        }
    }
}

unsafe fn text_of(hwnd: HWND, id: i32) -> String {
    unsafe {
        let control = GetDlgItem(hwnd, id);
        if control.is_null() {
            return String::new();
        }
        let mut buffer = [0u16; 512];
        let len = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }
}

unsafe fn selected_index(hwnd: HWND, id: i32) -> Option<usize> {
    unsafe {
        let index = SendMessageW(GetDlgItem(hwnd, id), LB_GETCURSEL, 0, 0);
        (index >= 0).then_some(index as usize)
    }
}

/// 用当前选中账户填充编辑控件；没有选中项时清空。
unsafe fn show(ui: &Ui, hwnd: HWND) {
    unsafe {
        let Some(account) = ui.selected.and_then(|index| ui.accounts.get(index)) else {
            set_text(hwnd, NAME, "");
            set_text(hwnd, STATUS, idle_text(!ui.accounts.is_empty()));
            SendMessageW(GetDlgItem(hwnd, SHOW_FIVE), BM_SETCHECK, 0, 0);
            SendMessageW(GetDlgItem(hwnd, SHOW_WEEKLY), BM_SETCHECK, 0, 0);
            return;
        };
        set_text(hwnd, NAME, &account.name);
        let icon = Glyph::ALL
            .iter()
            .position(|glyph| *glyph == glyph_of(account.icon))
            .unwrap_or(0);
        SendMessageW(GetDlgItem(hwnd, ICON), CB_SETCURSEL, icon, 0);
        let color = COLORS
            .iter()
            .position(|(_, value)| *value == account.color)
            .unwrap_or(0);
        SendMessageW(GetDlgItem(hwnd, COLOR), CB_SETCURSEL, color, 0);
        SendMessageW(
            GetDlgItem(hwnd, VISIBLE),
            BM_SETCHECK,
            usize::from(account.visible),
            0,
        );
        SendMessageW(
            GetDlgItem(hwnd, SHOW_FIVE),
            BM_SETCHECK,
            usize::from(account.windows.iter().any(|kind| kind == window_kind::FIVE_HOUR)),
            0,
        );
        SendMessageW(
            GetDlgItem(hwnd, SHOW_WEEKLY),
            BM_SETCHECK,
            usize::from(account.windows.iter().any(|kind| kind == window_kind::WEEKLY)),
            0,
        );
        set_text(hwnd, STATUS, &status_text(account));
    }
}

/// 只更新状态行：定时刷新用，避免覆盖用户正在输入的名称。
unsafe fn status(ui: &Ui, hwnd: HWND) {
    unsafe {
        match ui.selected.and_then(|index| ui.accounts.get(index)) {
            Some(account) => set_text(hwnd, STATUS, &status_text(account)),
            None => set_text(hwnd, STATUS, idle_text(!ui.accounts.is_empty())),
        }
    }
}

/// 按选中账户与连接状态启用控件；默认登录账户只读。
unsafe fn enable(ui: &Ui, hwnd: HWND, pending: bool) {
    unsafe {
        let account = ui.selected.and_then(|index| ui.accounts.get(index));
        let editable = account.is_some_and(|account| account.managed);
        for id in [NAME, RENAME, ICON, COLOR, VISIBLE, SHOW_FIVE, SHOW_WEEKLY, UP, DOWN, TOGGLE, REMOVE] {
            let control = GetDlgItem(hwnd, id);
            if !control.is_null() {
                EnableWindow(control, i32::from(editable));
            }
        }
        let reauth = GetDlgItem(hwnd, REAUTH);
        if !reauth.is_null() {
            EnableWindow(reauth, i32::from(editable && !pending));
        }
        set_text(
            hwnd,
            TOGGLE,
            match account {
                Some(account) if !account.monitoring => "恢复监控",
                _ => "暂停监控",
            },
        );
        set_text(hwnd, ADD, if pending { "取消连接" } else { "添加账户" });
    }
}

/// 重新读取账户并刷新界面；`fill` 为假时不覆盖编辑控件。
unsafe fn refresh(ui: &mut Ui, hwnd: HWND, keep: Option<AccountId>, fill: bool) {
    unsafe {
        let menu = ui.monitor.menu();
        ui.accounts = ui.monitor.accounts();
        let rows: Vec<String> = ui.accounts.iter().map(row).collect();
        let signature = rows.join("\n");
        let list = GetDlgItem(hwnd, LIST);
        if signature != ui.signature && !list.is_null() {
            ui.signature = signature;
            SendMessageW(list, LB_RESETCONTENT, 0, 0);
            for text in &rows {
                let text = wide(text);
                SendMessageW(list, LB_ADDSTRING, 0, text.as_ptr() as isize);
            }
        }
        ui.selected = keep
            .and_then(|id| ui.accounts.iter().position(|account| account.id == id))
            .or_else(|| ui.selected.filter(|index| *index < ui.accounts.len()));
        if !list.is_null() {
            SendMessageW(
                list,
                LB_SETCURSEL,
                // `usize::MAX` 传给 LB_SETCURSEL 即 -1：清空选中项。
                ui.selected.unwrap_or(usize::MAX),
                0,
            );
        }
        set_text(hwnd, NOTICE, notice_text(ui.error, menu.notice));
        enable(ui, hwnd, menu.pending);
        if fill {
            show(ui, hwnd);
        } else {
            status(ui, hwnd);
        }
    }
}

unsafe fn report(ui: &mut Ui, hwnd: HWND, result: Result<(), &'static str>) {
    unsafe {
        // 记录到界面状态：后续整窗刷新必须继续显示，不能被后台提示覆盖。
        ui.error = result.err();
        if let Some(error) = ui.error {
            set_text(hwnd, NOTICE, error);
        }
    }
}

/// 动作执行后按账户标识重新定位选中项，再整窗刷新。
unsafe fn after(ui: &mut Ui, hwnd: HWND, id: Option<AccountId>) {
    unsafe {
        refresh(ui, hwnd, id, true);
    }
}

unsafe fn command(ui: &mut Ui, hwnd: HWND, id: i32, code: u32) {
    unsafe {
        let selected = ui.selected.and_then(|index| ui.accounts.get(index));
        let account_id = selected.map(|account| account.id);
        let monitoring = selected.is_some_and(|account| account.monitoring);
        match id {
            LIST if code == LBN_SELCHANGE => {
                ui.selected = selected_index(hwnd, LIST);
                // 切换账户后上一条操作错误不再适用：清掉并恢复后台提示。
                ui.error = None;
                let menu = ui.monitor.menu();
                set_text(hwnd, NOTICE, menu.notice.unwrap_or(""));
                enable(ui, hwnd, menu.pending);
                show(ui, hwnd);
            }
            ICON if code == CBN_SELCHANGE => {
                let Some(account_id) = account_id else { return };
                let index = SendMessageW(GetDlgItem(hwnd, ICON), CB_GETCURSEL, 0, 0);
                let glyph = Glyph::ALL.get(index.max(0) as usize).copied();
                let result = match glyph {
                    Some(glyph) => ui.monitor.set_icon(account_id, icon_of(glyph)),
                    None => Err("图标选项无效"),
                };
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            COLOR if code == CBN_SELCHANGE => {
                let Some(account_id) = account_id else { return };
                let index = SendMessageW(GetDlgItem(hwnd, COLOR), CB_GETCURSEL, 0, 0);
                let color = COLORS.get(index.max(0) as usize).map(|(_, value)| *value);
                let result = match color {
                    Some(color) => ui.monitor.set_color(account_id, color),
                    None => Err("颜色选项无效"),
                };
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            VISIBLE => {
                let Some(account_id) = account_id else { return };
                let checked = SendMessageW(GetDlgItem(hwnd, VISIBLE), BM_GETCHECK, 0, 0) != 0;
                let result = ui.monitor.set_visible(account_id, checked);
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            SHOW_FIVE | SHOW_WEEKLY => {
                let Some(account_id) = account_id else { return };
                let mut windows = Vec::new();
                if SendMessageW(GetDlgItem(hwnd, SHOW_FIVE), BM_GETCHECK, 0, 0) != 0 {
                    windows.push(window_kind::FIVE_HOUR.to_string());
                }
                if SendMessageW(GetDlgItem(hwnd, SHOW_WEEKLY), BM_GETCHECK, 0, 0) != 0 {
                    windows.push(window_kind::WEEKLY.to_string());
                }
                let result = ui.monitor.set_windows(account_id, windows);
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            RENAME => {
                let Some(account_id) = account_id else { return };
                let name = text_of(hwnd, NAME);
                let result = ui.monitor.rename(account_id, name.trim());
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            UP | DOWN => {
                let Some(account_id) = account_id else { return };
                let delta = if id == UP { -1 } else { 1 };
                let result = ui.monitor.move_account(account_id, delta);
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            TOGGLE => {
                let Some(account_id) = account_id else { return };
                let action = if monitoring {
                    Change::Pause
                } else {
                    Change::Resume
                };
                let result = ui.monitor.change(account_id, action);
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            REMOVE => {
                let Some(account_id) = account_id else { return };
                let confirmed = MessageBoxW(
                    hwnd,
                    wide("仅解除本应用的账户绑定，不会删除外部账户与已保存的凭据。确认移除？")
                        .as_ptr(),
                    wide("移除账户").as_ptr(),
                    MB_YESNO | MB_ICONWARNING,
                );
                if confirmed == IDYES {
                    let result = ui.monitor.change(account_id, Change::Disconnect);
                    report(ui, hwnd, result);
                    after(ui, hwnd, None);
                }
            }
            REAUTH => {
                let Some(account_id) = account_id else { return };
                let result = ui.monitor.connect(Some(account_id));
                report(ui, hwnd, result);
                after(ui, hwnd, Some(account_id));
            }
            ADD => {
                if ui.monitor.menu().pending {
                    ui.monitor.cancel();
                    ui.error = None;
                } else {
                    let result = ui.monitor.connect(None);
                    report(ui, hwnd, result);
                }
                after(ui, hwnd, account_id);
            }
            REFRESH => after(ui, hwnd, account_id),
            CLOSE => {
                DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Win32 控件创建参数固定，拆成结构体只会增加调用方噪音"
)]
unsafe fn control(
    hwnd: HWND,
    font: HGDIOBJ,
    class: &str,
    text: &str,
    style: u32,
    id: i32,
    rect: (i32, i32, i32, i32),
    dpi: u32,
) -> HWND {
    unsafe {
        let created = CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(text).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            scale(rect.0, dpi),
            scale(rect.1, dpi),
            scale(rect.2, dpi),
            scale(rect.3, dpi),
            hwnd,
            id as isize as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if !created.is_null() {
            SendMessageW(created, WM_SETFONT, font as usize, 1);
        }
        created
    }
}

unsafe fn build(hwnd: HWND, dpi: u32) {
    unsafe {
        let font = GetStockObject(DEFAULT_GUI_FONT);
        control(
            hwnd,
            font,
            "LISTBOX",
            "",
            WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32,
            LIST,
            (12, 12, 496, 150),
            dpi,
        );
        control(hwnd, font, "STATIC", "", 0, STATUS, (12, 168, 496, 56), dpi);
        control(hwnd, font, "STATIC", "名称", 0, 0, (12, 232, 40, 24), dpi);
        control(
            hwnd,
            font,
            "EDIT",
            "",
            WS_BORDER | ES_AUTOHSCROLL as u32,
            NAME,
            (56, 228, 260, 26),
            dpi,
        );
        control(
            hwnd,
            font,
            "BUTTON",
            "重命名",
            BS_PUSHBUTTON as u32,
            RENAME,
            (324, 228, 84, 26),
            dpi,
        );
        control(hwnd, font, "STATIC", "图标", 0, 0, (12, 268, 40, 24), dpi);
        let icon = control(
            hwnd,
            font,
            "COMBOBOX",
            "",
            WS_BORDER | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            ICON,
            (56, 264, 120, 200),
            dpi,
        );
        for glyph in Glyph::ALL {
            let text = wide(glyph.label());
            SendMessageW(icon, CB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        control(hwnd, font, "STATIC", "颜色", 0, 0, (190, 268, 40, 24), dpi);
        let color = control(
            hwnd,
            font,
            "COMBOBOX",
            "",
            WS_BORDER | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
            COLOR,
            (234, 264, 120, 200),
            dpi,
        );
        for (label, _) in COLORS {
            let text = wide(label);
            SendMessageW(color, CB_ADDSTRING, 0, text.as_ptr() as isize);
        }
        control(
            hwnd,
            font,
            "BUTTON",
            "任务栏显示",
            BS_AUTOCHECKBOX as u32,
            VISIBLE,
            (366, 264, 142, 26),
            dpi,
        );
        // 额度窗口选择单独占一行：与图标、颜色下拉框同排会互相遮挡。
        for (id, text, rect) in [
            (SHOW_FIVE, "显示 5 小时", (12, 300, 150, 26)),
            (SHOW_WEEKLY, "显示本周", (172, 300, 140, 26)),
        ] {
            control(hwnd, font, "BUTTON", text, BS_AUTOCHECKBOX as u32, id, rect, dpi);
        }
        for (id, text, rect) in [
            (UP, "上移", (12, 340, 80, 28)),
            (DOWN, "下移", (100, 340, 80, 28)),
            (TOGGLE, "暂停监控", (188, 340, 110, 28)),
            (REMOVE, "移除", (306, 340, 80, 28)),
            (REAUTH, "重新认证", (12, 376, 110, 28)),
            (ADD, "添加账户", (130, 376, 110, 28)),
            (REFRESH, "刷新", (248, 376, 80, 28)),
            (CLOSE, "关闭", (336, 376, 80, 28)),
        ] {
            control(
                hwnd,
                font,
                "BUTTON",
                text,
                BS_PUSHBUTTON as u32,
                id,
                rect,
                dpi,
            );
        }
        control(hwnd, font, "STATIC", "", 0, NOTICE, (12, 412, 496, 24), dpi);
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
        match message {
            WM_COMMAND if !pointer.is_null() => {
                let id = (wparam & 0xffff) as i32;
                let code = ((wparam >> 16) & 0xffff) as u32;
                command(&mut *pointer, hwnd, id, code);
                0
            }
            WM_TIMER if wparam == REFRESH_TIMER && !pointer.is_null() => {
                let ui = &mut *pointer;
                let keep = ui
                    .selected
                    .and_then(|index| ui.accounts.get(index))
                    .map(|account| account.id);
                refresh(ui, hwnd, keep, false);
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_NCDESTROY => {
                KillTimer(hwnd, REFRESH_TIMER);
                OPEN.store(0, Ordering::Relaxed);
                if !pointer.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(pointer));
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// 打开账户管理窗口；已打开时只把已有窗口提到前台。
pub fn open(owner: HWND, monitor: Arc<Monitor>) {
    unsafe {
        let existing = OPEN.load(Ordering::Relaxed) as HWND;
        if !existing.is_null() && IsWindow(existing) != 0 {
            SetForegroundWindow(existing);
            return;
        }
        let instance = GetModuleHandleW(null());
        let class = wide(CLASS);
        let mut window_class: WNDCLASSW = zeroed();
        window_class.lpfnWndProc = Some(procedure);
        window_class.hInstance = instance;
        window_class.lpszClassName = class.as_ptr();
        window_class.hbrBackground = GetSysColorBrush(COLOR_BTNFACE);
        // 重复注册返回 0 但类已存在，忽略即可。
        RegisterClassW(&window_class);
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class.as_ptr(),
            wide("账户管理").as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let ui = Box::into_raw(Box::new(Ui {
            monitor,
            accounts: Vec::new(),
            selected: None,
            signature: String::new(),
            error: None,
        }));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ui as isize);
        build(hwnd, dpi);
        // 按实际客户区尺寸调整外框，避免不同 DPI 下控件被裁掉。
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: scale(520, dpi),
            bottom: scale(450, dpi),
        };
        AdjustWindowRectEx(&mut rect, style, 0, WS_EX_DLGMODALFRAME);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOMOVE | SWP_NOZORDER,
        );
        refresh(&mut *ui, hwnd, None, true);
        SetTimer(hwnd, REFRESH_TIMER, REFRESH_MS, None);
        OPEN.store(hwnd as isize, Ordering::Relaxed);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_and_icon_round_trip() {
        for glyph in Glyph::ALL {
            assert_eq!(glyph_of(icon_of(glyph)), glyph);
        }
        // 四个内置字形互不相同，避免账户块无法区分。
        let mut texts: Vec<&str> = Glyph::ALL.iter().map(|glyph| glyph.text()).collect();
        texts.sort_unstable();
        texts.dedup();
        assert_eq!(texts.len(), Glyph::ALL.len());
    }

    #[test]
    fn builtin_colors_are_unique_and_include_default() {
        assert_eq!(COLORS[0].1, None);
        let mut values: Vec<u32> = COLORS.iter().filter_map(|(_, value)| *value).collect();
        values.sort_unstable();
        values.dedup();
        assert_eq!(values.len(), COLORS.len() - 1);
    }

    #[test]
    fn action_error_takes_precedence_over_background_notice() {
        assert_eq!(notice_text(Some("保存失败"), Some("账户已连接")), "保存失败");
        assert_eq!(notice_text(None, Some("账户已连接")), "账户已连接");
        assert_eq!(notice_text(None, None), "");
    }

    #[test]
    fn idle_status_distinguishes_empty_from_unselected() {
        assert_eq!(idle_text(false), "尚未连接任何托管账户");
        assert_eq!(idle_text(true), "请先选择一个账户");
    }
}
