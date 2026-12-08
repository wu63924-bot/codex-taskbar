//! 任务栏额度浮层（P5）。
//!
//! 设计约束（AGENTS.md、PRD P5）：
//! - 只读取宿主传入的额度快照与设置，不做网络查询、不重复缓存与认证。
//! - 模块内没有平台专属判断：平台标识、显示名、窗口集合与顺序全部由宿主提供。
//! - 失败即回退：几何识别失败、空间不足、全屏、任务栏自动隐藏或绘制失败时隐藏浮层，托盘照常工作。
//! - 事件驱动为主，宿主每 5 秒做一次几何与遮挡校验，不做高频轮询。
use crate::storage::TaskbarSettings;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    mem::zeroed,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    },
    UI::{
        // windows-sys 把 `WM_MOUSELEAVE`（675）放在 `Controls` 而不是 `WindowsAndMessaging`，该 glob 必须保留。
        Controls::*,
        HiDpi::*,
        Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

/// 浮层向宿主窗口投递的消息；`wparam` 为 [`action`] 解析出的动作。
pub const ACTION: u32 = WM_APP + 3;
/// 宿主消息：`wparam` 为 1 请求显示悬停提示，为 0 请求关闭。
pub const HOVER: u32 = WM_APP + 4;
/// 浮层自身位置/z 序被系统改动后向宿主投递的消息：请求立刻补一帧。
pub const RELIFT: u32 = WM_APP + 6;
/// 补帧节流：刚提交过的帧不重复补，避免自己 `SetWindowPos` 触发的通知形成循环。
const RELIFT_THROTTLE: Duration = Duration::from_millis(200);
/// 悬停提示窗口类名、定时器标识与触发延时（毫秒）。
const TIP_CLASS: &str = "CodexTaskbar.QuotaTip";
const TIP_TIMER: usize = 1;
const TIP_DELAY_MS: u32 = 600;
/// 连续多少轮几何识别失败才隐藏浮层（每轮 5 秒）。
const GEOMETRY_STREAK: u32 = 2;
/// 即使内容未变也强制重绘的间隔：分层窗口表面可能被 DWM 丢弃，丢失后不重绘会永久空白。
const REPAINT_AFTER: Duration = Duration::from_secs(5);

/// 浮层窗口类名，同时供探测脚本识别。
pub const CLASS: &str = "CodexTaskbar.QuotaOverlay";
/// 内容区左右留白与上下留白（逻辑像素）。
const PAD_X: i32 = 5;
const PAD_Y: i32 = 1;
/// 低于该物理宽度视为空间不足，直接回退托盘。
const MIN_WIDTH: i32 = 48;

/// 宿主可执行的动作。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// 左键：立即刷新额度。
    Refresh,
    /// 右键：打开设置菜单。
    Menu,
}

pub fn action(wparam: usize) -> Option<Action> {
    match wparam {
        1 => Some(Action::Refresh),
        2 => Some(Action::Menu),
        _ => None,
    }
}

/// 一个额度周期的展示数据；`remaining` 为 `None` 表示未知（不得用 0 或 100 代替）。
#[derive(Clone)]
pub struct WindowData {
    pub label: String,
    pub remaining: Option<f64>,
    pub resets_at: Option<i64>,
}

/// 一个平台的展示数据，由宿主按设置过滤与排序。
#[derive(Clone)]
pub struct PlatformData {
    /// 短标签，如 `GPT`、`Go`。
    pub short: String,
    /// 完整名称，用于详情文本。
    pub name: String,
    pub windows: Vec<WindowData>,
    /// 最后成功更新时间；`None` 表示从未成功。
    pub updated_at: Option<i64>,
    /// 数据过期、缓存未核实或请求失败。
    pub stale: bool,
}

/// 额度分级。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Band {
    Good,
    Warn,
    Low,
    Unknown,
}

pub fn band(remaining: Option<f64>) -> Band {
    match remaining {
        Some(value) if value >= 50.0 => Band::Good,
        Some(value) if value >= 20.0 => Band::Warn,
        Some(_) => Band::Low,
        None => Band::Unknown,
    }
}

/// 一个绘制单元：`band` 为 `None` 表示标签或分隔符（使用次要前景色）。
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
struct Cell {
    text: String,
    band: Option<Band>,
    /// 与前一单元的间距（逻辑像素）。
    gap: i32,
}

fn value_text(remaining: Option<f64>) -> String {
    match remaining {
        Some(value) => format!("{:.0}%", value.floor()),
        None => "--".into(),
    }
}

/// 组装平台、窗口与分隔符序列；`stale` 平台的数值一律降级为未知。
fn cells(data: &[PlatformData], settings: &TaskbarSettings) -> Vec<Cell> {
    let mut cells = Vec::new();
    for (index, platform) in data.iter().enumerate() {
        if index > 0 {
            cells.push(Cell {
                text: "│".into(),
                band: None,
                gap: i32::from(settings.gap_px.max(6)),
            });
        }
        if !platform.short.is_empty() {
            cells.push(Cell {
                text: platform.short.clone(),
                band: None,
                gap: 0,
            });
        }
        for (position, window) in platform.windows.iter().enumerate() {
            if position > 0 {
                cells.push(Cell {
                    text: "·".into(),
                    band: None,
                    gap: if settings.compact { 4 } else { 6 },
                });
            }
            let remaining = if platform.stale { None } else { window.remaining };
            let text = if settings.compact {
                value_text(remaining)
            } else {
                format!("{} {}", window.label, value_text(remaining))
            };
            cells.push(Cell {
                text,
                band: Some(band(remaining)),
                gap: if settings.compact { 5 } else { 4 },
            });
        }
    }
    cells
}
/// 详情文本：各周期剩余与恢复时间，以及最后更新时间。
pub fn details(data: &[PlatformData]) -> String {
    let mut lines = Vec::new();
    for (index, platform) in data.iter().enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        let updated = match platform.updated_at {
            Some(at) => format!("最后更新 {}", crate::tray::local_time(Some(at), false)),
            None => "尚未成功获取".into(),
        };
        lines.push(format!(
            "{} · {}{}",
            platform.name,
            updated,
            if platform.stale { " · 数据已过期" } else { "" }
        ));
        for window in &platform.windows {
            let remaining = if platform.stale { None } else { window.remaining };
            let mut line = format!("{} 剩余 {}", window.label, value_text(remaining));
            if let Some(value) = remaining {
                if let Some(at) = window.resets_at {
                    line.push_str(&format!(" · 恢复 {}", crate::tray::local_time(Some(at), true)));
                }
                if value < 20.0 {
                    line.push_str(" · 额度偏低");
                }
            } else {
                line.push_str(" · 原因未知");
            }
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// 任务栏几何：外框、可用空白带（物理像素）与 DPI。
struct Geometry {
    taskbar: RECT,
    band: (i32, i32),
    dpi: u32,
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

unsafe fn rect_of(hwnd: HWND) -> RECT {
    unsafe {
        let mut rect: RECT = zeroed();
        GetWindowRect(hwnd, &mut rect);
        rect
    }
}

unsafe fn class_of(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = [0u16; 128];
        let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }
}

/// 采集任务栏几何。识别不出左右禁区时返回 `None`，调用方隐藏浮层。
unsafe fn geometry() -> Option<Geometry> {
    unsafe {
        let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if taskbar.is_null() {
            return None;
        }
        let rect = rect_of(taskbar);
        if rect.right - rect.left <= rect.bottom - rect.top {
            // 竖排任务栏（或异常矩形）：不尝试适配，回退托盘。
            return None;
        }
        let mut dpi = GetDpiForWindow(taskbar).max(96);
        let mut x = 0;
        let mut y = 0;
        if GetDpiForMonitor(
            MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST),
            MDT_EFFECTIVE_DPI,
            &mut x,
            &mut y,
        ) >= 0
        {
            dpi = x.max(96);
        }
        let mut left = rect.left;
        let mut right = rect.right;
        let mut child = GetWindow(taskbar, GW_CHILD);
        while !child.is_null() {
            let child_rect = rect_of(child);
            let visible = IsWindowVisible(child) != 0;
            if visible && child_rect.right > child_rect.left {
                match class_of(child).as_str() {
                    "ReBarWindow32" | "Start" | "TrayDummySearchControl" => {
                        left = left.max(child_rect.right);
                    }
                    "TrayNotifyWnd" => right = right.min(child_rect.left),
                    _ => {}
                }
                let mut inner = GetWindow(child, GW_CHILD);
                while !inner.is_null() {
                    let inner_rect = rect_of(inner);
                    if IsWindowVisible(inner) != 0 && inner_rect.right > inner_rect.left {
                        match class_of(inner).as_str() {
                            "ReBarWindow32" | "MSTaskSwWClass" => {
                                left = left.max(inner_rect.right);
                            }
                            "TrayNotifyWnd" => right = right.min(inner_rect.left),
                            _ => {}
                        }
                    }
                    inner = GetWindow(inner, GW_HWNDNEXT);
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        if right - left < MIN_WIDTH {
            return None;
        }
        Some(Geometry {
            taskbar: rect,
            band: (left, right),
            dpi,
        })
    }
}

/// 任务栏自动隐藏且已滑出、全屏应用/演示模式、或前台窗口铺满整屏时不应绘制。
pub fn suppressed() -> bool {
    unsafe {
        let mut data: APPBARDATA = zeroed();
        data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        if SHAppBarMessage(ABM_GETSTATE, &mut data) as u32 & ABS_AUTOHIDE != 0 {
            let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            if !taskbar.is_null() && IsWindowVisible(taskbar) == 0 {
                return true;
            }
        }
        // 只认真全屏/演示态。`QUNS_BUSY` 覆盖面过宽（开始菜单、任务视图、任务栏弹出层等
        // 普通交互都可能命中），会让浮层误判为应隐藏，因此不参与判断。
        //
        // `QUNS_RUNNING_D3D_FULL_SCREEN` 单独也不可信：任务栏缩略图预览与窗口切换动画同样走
        // D3D 合成，点击任务栏应用图标时系统会在该状态与 `QUNS_ACCEPTS_NOTIFICATIONS` 之间
        // 反复闪现（实测 0.3~1.4 秒一段、fg 为 `Shell_TrayWnd`）。只按它判断会销毁浮层，
        // 表现为"跟着任务栏图标一起显示和消失"。因此该状态必须再用前台窗口铺满显示器确认。
        let mut state: QUERY_USER_NOTIFICATION_STATE = 0;
        let notified = SHQueryUserNotificationState(&mut state) >= 0;
        if notified && state == QUNS_PRESENTATION_MODE {
            // 演示模式是用户显式设置的持续状态，不需要几何佐证。
            return true;
        }
        fullscreen_foreground()
    }
}

/// 前台窗口是否铺满其所在显示器。覆盖无边框全屏游戏、浏览器全屏与全屏视频这类
/// `SHQueryUserNotificationState` 报不出来的场景。
fn fullscreen_foreground() -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return false;
        }
        // 桌面与任务栏本身不算全屏应用。
        let shell = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        let desktop = FindWindowW(wide("Progman").as_ptr(), null());
        if foreground == shell || foreground == desktop {
            return false;
        }
        let mut window: RECT = zeroed();
        if GetWindowRect(foreground, &mut window) == 0 {
            return false;
        }
        let monitor = MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return false;
        }
        let mut info: MONITORINFO = zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        covers(&window, &info.rcMonitor)
    }
}

/// 窗口矩形是否完全覆盖显示器矩形；最大化窗口只覆盖工作区，因此不算全屏。
fn covers(window: &RECT, monitor: &RECT) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// 任务栏位置与可用空白带内的目标矩形。
fn place(geometry: &Geometry, width: i32, height: i32, settings: &TaskbarSettings) -> Option<RECT> {
    let (left, right) = geometry.band;
    let available = right - left;
    if available < MIN_WIDTH {
        return None;
    }
    let width = width.min(available);
    let offset = scale(settings.offset_px, geometry.dpi);
    let anchor = match settings.anchor() {
        "left" => left,
        "right" => right - width,
        _ => left + (available - width) / 2,
    };
    let x = (anchor + offset).clamp(left, right - width);
    let height = height
        .min(geometry.taskbar.bottom - geometry.taskbar.top - 2 * scale(PAD_Y, geometry.dpi))
        .max(1);
    let y = geometry.taskbar.top + (geometry.taskbar.bottom - geometry.taskbar.top - height) / 2;
    Some(RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    })
}

/// 在空白带内确定窗口位置：首次按设置锚点，之后保持上次位置，仅在越界时做最小位移。
fn placement(
    geometry: &Geometry,
    width: i32,
    height: i32,
    settings: &TaskbarSettings,
    locked_x: &mut Option<i32>,
) -> Option<RECT> {
    let initial = place(geometry, width, height, settings)?;
    let (left, right) = geometry.band;
    let width = initial.right - initial.left;
    // 基准位置只在首次（或用户改过显示位置）时写入；被挤压时的位移不回写，
    // 这样空白带恢复后浮层回到原位，而不是一路挪走不回来。
    let base = *locked_x.get_or_insert(initial.left);
    let x = base.clamp(left, right - width);
    // right 必须跟着 x 一起平移：只改 left 会把宽度压窄，文字随之被裁。
    Some(RECT {
        left: x,
        right: x + width,
        ..initial
    })
}

fn font_px(settings: &TaskbarSettings) -> i32 {
    i32::from(settings.font_size())
}

fn system_light_theme() -> bool {
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            &mut value as *mut u32 as *mut std::ffi::c_void,
            &mut size,
        )
    };
    status == 0 && value != 0
}

/// 解析设置里的 `#RRGGBB`；非法值返回 `None`。
fn custom_color(text: &str) -> Option<COLORREF> {
    let digits = text.trim().strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let (r, g, b) = ((value >> 16) & 0xff, (value >> 8) & 0xff, value & 0xff);
    Some((b << 16) | (g << 8) | r)
}

/// 一组颜色，全部按主题与设置解析。
#[derive(Clone, Copy)]
struct Palette {
    label: COLORREF,
    good: COLORREF,
    warn: COLORREF,
    low: COLORREF,
    unknown: COLORREF,
    background: COLORREF,
}

fn palette(light: bool, settings: &TaskbarSettings) -> Palette {
    let foreground = if light { 0x001b_1b1b } else { 0x00e8_eaed };
    let muted = if light { 0x0063_6363 } else { 0x009a_a0a6 };
    let custom = custom_color(&settings.text_color);
    let grade = |color: COLORREF| if settings.colors { custom.unwrap_or(color) } else { custom.unwrap_or(foreground) };
    Palette {
        label: muted,
        good: grade(if light { 0x0037_7f1a } else { 0x0050_b93f }),
        warn: grade(if light { 0x0000_628a } else { 0x0034_a5d8 }),
        low: grade(if light { 0x002e_22cf } else { 0x0049_51f8 }),
        unknown: grade(if light { 0x0081_776e } else { 0x009e_948b }),
        background: if light { 0x00f3_f3f3 } else { 0x001c_1c1c },
    }
}

unsafe fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// 内存 DC 的 RAII 包装。
struct MemDc(HDC);
impl Drop for MemDc {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.0);
        }
    }
}
/// DIB 区域句柄的 RAII 包装；位选入 DC 前必须先还原。
struct Dib {
    handle: HBITMAP,
    previous: HGDIOBJ,
    hdc: HDC,
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.previous);
            DeleteObject(self.handle);
        }
    }
}
/// GDI 字体的 RAII 包装。
struct Font {
    handle: HFONT,
    previous: HGDIOBJ,
    hdc: HDC,
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.previous);
            DeleteObject(self.handle);
        }
    }
}

/// 屏幕上浮层矩形内是否只剩一种颜色。分层表面被 DWM 丢弃后窗口整块变透明，
/// 读回就只剩任务栏底色；`None` 表示读回失败，调用方不做判断。
fn displayed_blank(rect: &RECT) -> Option<bool> {
    unsafe {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return None;
        }
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let hdc = CreateCompatibleDC(screen);
        let blank = if hdc.is_null() {
            None
        } else {
            let dc = MemDc(hdc);
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bitmap = CreateDIBSection(dc.0, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                None
            } else {
                let dib = Dib {
                    handle: bitmap,
                    previous: SelectObject(dc.0, bitmap),
                    hdc: dc.0,
                };
                let copied = BitBlt(dc.0, 0, 0, width, height, screen, rect.left, rect.top, SRCCOPY) != 0;
                let blank = copied.then(|| {
                    let pixels =
                        std::slice::from_raw_parts(bits as *const u32, (width * height) as usize);
                    let first = pixels[0];
                    pixels.iter().all(|pixel| *pixel == first)
                });
                drop(dib);
                blank
            }
        };
        ReleaseDC(null_mut(), screen);
        blank
    }
}

/// 浮层正上方第一个可见且与它相交的窗口。
fn first_above(hwnd: HWND) -> Option<HWND> {
    unsafe {
        let mut own: RECT = zeroed();
        if GetWindowRect(hwnd, &mut own) == 0 {
            return None;
        }
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        for _ in 0..8 {
            if above.is_null() {
                return None;
            }
            let mut rect: RECT = zeroed();
            if IsWindowVisible(above) != 0
                && GetWindowRect(above, &mut rect) != 0
                && rect.left < own.right
                && rect.right > own.left
                && rect.top < own.bottom
                && rect.bottom > own.top
            {
                return Some(above);
            }
            above = GetWindow(above, GW_HWNDPREV);
        }
        None
    }
}

/// 浮层上方是否有可见窗口与它相交：任务栏弹出层等合法遮挡时不做空白自检，避免误报。
fn covered_above(hwnd: HWND) -> bool {
    first_above(hwnd).is_some()
}

/// 绘制一帧并提交到分层窗口。返回提交是否成功。
unsafe fn paint(
    hwnd: HWND,
    cells: &[Cell],
    settings: &TaskbarSettings,
    rect: &RECT,
    palette: Palette,
    alpha: u8,
) -> Result<(i32, i32), &'static str> {
    unsafe {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return Err("rect");
        }
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return Err("dc");
        }
        let hdc = MemDc(hdc);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bitmap = CreateDIBSection(hdc.0, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            return Err("dib");
        }
        let dib = Dib {
            handle: bitmap,
            previous: SelectObject(hdc.0, bitmap),
            hdc: hdc.0,
        };
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
        for pixel in pixels.iter_mut() {
            *pixel = 0;
        }
        let font = CreateFontW(
            -font_px(settings),
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        if font.is_null() {
            return Err("font");
        }
        let font = Font {
            handle: font,
            previous: SelectObject(hdc.0, font),
            hdc: hdc.0,
        };
        SetBkMode(hdc.0, TRANSPARENT as i32);
        SetTextColor(hdc.0, 0x00ff_ffff);
        // 先按实际字体测量每个单元的宽度与行高，再整行居中。
        let mut widths = Vec::with_capacity(cells.len());
        let mut line_height = 0;
        for cell in cells {
            let text = wide(&cell.text);
            // 用与 TextOutW 同一套 advance 度量取宽度，DrawTextW(DT_CALCRECT) 会偏小，
            // 导致按它算出的窗口装不下文字而两侧被裁。
            let mut extent: SIZE = zeroed();
            if GetTextExtentPoint32W(hdc.0, text.as_ptr(), text.len() as i32 - 1, &mut extent) == 0 {
                return Err("measure");
            }
            widths.push(extent.cx);
            line_height = line_height.max(extent.cy);
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let gaps: Vec<i32> = cells
            .iter()
            .map(|cell| scale(cell.gap, dpi))
            .collect();
        let total: i32 = widths.iter().sum::<i32>() + gaps.iter().sum::<i32>();
        // 极窄时允许边缘轻微裁切，避免因估算误差整帧失败。
        let mut x = (width - total) / 2;
        let y = (height - line_height).max(0) / 2;
        let mut spans: Vec<(i32, i32, COLORREF)> = Vec::with_capacity(cells.len());
        for (index, cell) in cells.iter().enumerate() {
            x += gaps[index];
            let text = wide(&cell.text);
            if TextOutW(hdc.0, x, y, text.as_ptr(), text.len() as i32 - 1) == 0 {
                return Err("text");
            }
            let color = match cell.band {
                None => palette.label,
                Some(Band::Good) => palette.good,
                Some(Band::Warn) => palette.warn,
                Some(Band::Low) => palette.low,
                Some(Band::Unknown) => palette.unknown,
            };
            spans.push((x, x + widths[index], color));
            x += widths[index];
        }
        // GDI 文本绘制只写 RGB 并清零 alpha：这里按覆盖率与各单元颜色预乘合成。
        let background = premultiply(palette.background, alpha);
        let mut column_colors: Vec<u32> = vec![0; width as usize];
        for (x0, x1, color) in &spans {
            let premultiplied = premultiply(*color, 255);
            for slot in column_colors
                .iter_mut()
                .take((*x1).clamp(0, width) as usize)
                .skip((*x0).clamp(0, width) as usize)
            {
                *slot = premultiplied;
            }
        }
        for row in 0..height as usize {
            for (column, color) in column_colors.iter().enumerate() {
                let index = row * width as usize + column;
                let coverage = (pixels[index] >> 16) & 0xff;
                pixels[index] = if coverage == 0 {
                    background
                } else {
                    blend(*color, background, coverage)
                };
            }
        }
        let destination = POINT {
            x: rect.left,
            y: rect.top,
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT { x: 0, y: 0 };
        let function = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let drawn = UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &destination,
            &size,
            hdc.0,
            &source,
            0,
            &function,
            ULW_ALPHA,
        ) != 0;
        // 诊断：文字实测宽度超过窗口宽度时必然裁切，只记录数值。
        if total > width {
            crate::storage::log(&format!("paint_overflow total={total} width={width}"));
        }
        // DIB 与字体必须在提交后才释放：提前解选会让 UpdateLayeredWindow 读到空位图。
        drop(font);
        drop(dib);
        if drawn {
            Ok((total, line_height))
        } else {
            crate::storage::log(&format!("paint_ulw_failed error={}", GetLastError()));
            Err("ulw")
        }
    }
}

/// 绘制自绘悬停提示：多行同色文本，优先贴在浮层上方，空间不足时移到下方。
unsafe fn paint_tip(
    hwnd: HWND,
    text: &str,
    settings: &TaskbarSettings,
    anchor: RECT,
) -> Result<(), &'static str> {
    unsafe {
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        if lines.is_empty() {
            return Err("rect");
        }
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return Err("dc");
        }
        let hdc = MemDc(hdc);
        let font = CreateFontW(
            -font_px(settings),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        if font.is_null() {
            return Err("font");
        }
        let font = Font {
            handle: font,
            previous: SelectObject(hdc.0, font),
            hdc: hdc.0,
        };
        SetBkMode(hdc.0, TRANSPARENT as i32);
        SetTextColor(hdc.0, 0x00ff_ffff);
        let dpi = GetDpiForWindow(hwnd).max(96);
        let mut content = 0;
        let mut line_height = 0;
        for line in &lines {
            let probe_text = wide(line);
            let mut probe = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            DrawTextW(
                hdc.0,
                probe_text.as_ptr(),
                probe_text.len() as i32 - 1,
                &mut probe,
                DT_SINGLELINE | DT_CALCRECT,
            );
            content = content.max(probe.right - probe.left);
            line_height = line_height.max(probe.bottom - probe.top);
        }
        let line_height = line_height.max(1);
        let pad_x = scale(8, dpi);
        let pad_y = scale(4, dpi);
        let width = content + 2 * pad_x;
        let height = line_height * lines.len() as i32 + 2 * pad_y;
        if width <= 0 || height <= 0 {
            return Err("rect");
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bitmap = CreateDIBSection(hdc.0, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            return Err("dib");
        }
        let dib = Dib {
            handle: bitmap,
            previous: SelectObject(hdc.0, bitmap),
            hdc: hdc.0,
        };
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
        for pixel in pixels.iter_mut() {
            *pixel = 0;
        }
        for (index, line) in lines.iter().enumerate() {
            let line_text = wide(line);
            if TextOutW(
                hdc.0,
                pad_x,
                pad_y + index as i32 * line_height,
                line_text.as_ptr(),
                line_text.len() as i32 - 1,
            ) == 0
            {
                return Err("text");
            }
        }
        let light = system_light_theme();
        let palette = palette(light, settings);
        let alpha = settings.alpha().max(190);
        let background = premultiply(palette.background, alpha);
        let color = premultiply(palette.label, 255);
        for pixel in pixels.iter_mut() {
            let coverage = (*pixel >> 16) & 0xff;
            *pixel = if coverage == 0 {
                background
            } else {
                blend(color, background, coverage)
            };
        }
        let gap = scale(4, dpi);
        let y = if anchor.top - height - gap >= 0 {
            anchor.top - height - gap
        } else {
            anchor.bottom + gap
        };
        let destination = POINT {
            x: anchor.left,
            y,
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT { x: 0, y: 0 };
        let function = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let drawn = UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &destination,
            &size,
            hdc.0,
            &source,
            0,
            &function,
            ULW_ALPHA,
        ) != 0;
        // 与浮层一致：DIB 与字体必须在提交之后释放。
        drop(font);
        drop(dib);
        if drawn {
            Ok(())
        } else {
            Err("ulw")
        }
    }
}
/// `COLORREF` 按给定不透明度预乘，返回 `0xAARRGGBB` 的 BGRA 像素值。
fn premultiply(color: COLORREF, alpha: u8) -> u32 {
    let alpha = u32::from(alpha);
    let channel = |shift: u32| (((color >> shift) & 0xff) * alpha + 127) / 255;
    (alpha << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// 以 `coverage/255` 的比例把不透明文本色叠加在预乘背景上。
fn blend(text: u32, background: u32, coverage: u32) -> u32 {
    let mix = |shift: u32| {
        (((text >> shift) & 0xff) * coverage + ((background >> shift) & 0xff) * (255 - coverage))
            / 255
    };
    (mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_LBUTTONUP => {
                let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !owner.is_null() {
                    PostMessageW(owner, ACTION, 1, 0);
                }
                0
            }
            WM_RBUTTONUP => {
                let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !owner.is_null() {
                    PostMessageW(owner, ACTION, 2, 0);
                }
                0
            }
            WM_MOUSEMOVE => {
                // 每次移动重新计时；停止移动满 TIP_DELAY_MS 后才请求宿主渲染提示。
                let mut track: TRACKMOUSEEVENT = zeroed();
                track.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
                track.dwFlags = TME_LEAVE;
                track.hwndTrack = hwnd;
                TrackMouseEvent(&mut track);
                SetTimer(hwnd, TIP_TIMER, TIP_DELAY_MS, None);
                0
            }
            WM_MOUSELEAVE => {
                KillTimer(hwnd, TIP_TIMER);
                let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !owner.is_null() {
                    PostMessageW(owner, HOVER, 0, 0);
                }
                0
            }
            WM_TIMER if wparam == TIP_TIMER => {
                KillTimer(hwnd, TIP_TIMER);
                let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !owner.is_null() {
                    PostMessageW(owner, HOVER, 1, 0);
                }
                0
            }
            WM_WINDOWPOSCHANGED => {
                // 位置、尺寸或 z 序变化后 DWM 可能丢弃分层表面（窗口仍可见但整块变透明）。
                // 通知交回宿主统一处理：只有真正需要时才补帧。
                let owner = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HWND;
                if !owner.is_null() {
                    PostMessageW(owner, RELIFT, 0, 0);
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// 任务栏浮层句柄；由宿主在 UI 线程持有，随宿主窗口销毁。
pub struct Taskbar {
    hwnd: HWND,
    /// 自绘悬停提示窗口。
    tip: HWND,
    signature: u64,
    visible: bool,
    /// 连续隐藏次数：只在状态首次变化时记录日志，避免刷屏。
    hidden_streak: u32,
    /// 连续几何识别失败轮数：布局短暂变化时先保持原样。
    geometry_streak: u32,
    /// 上次成功提交帧的时刻：内容未变时也按间隔重绘，避免表面丢失后永久空白。
    painted_at: Option<Instant>,
    /// 上次实测的内容宽度（不含左右留白）：下一轮据此从足够宽开始，避免闪一帧裁切。
    measured: Option<i32>,
}

impl Taskbar {
    /// 创建浮层窗口。失败返回 `None`，调用方保持托盘模式即可。
    pub fn attach(owner: HWND) -> Option<Self> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let class = wide(CLASS);
            let mut window_class: WNDCLASSW = zeroed();
            window_class.lpfnWndProc = Some(procedure);
            window_class.hInstance = instance;
            window_class.lpszClassName = class.as_ptr();
            // 重复注册返回 0 但类已存在，忽略即可。
            RegisterClassW(&window_class);
            // 用任务栏本身作 owner：点击任务栏会让 Shell_TrayWnd 置顶，owned window 始终压在
            // owner 之上，因此浮层不会被任务栏挤到下面去。找不到任务栏时退回无 owner。
            let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class.as_ptr(),
                wide("Codex Taskbar 额度").as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                tray,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner as isize);
            // 悬停提示使用独立分层窗口：系统 tooltip 在本机 comctl32 v5 下不可用。
            let tip_class = wide(TIP_CLASS);
            let mut tip_window_class: WNDCLASSW = zeroed();
            tip_window_class.lpfnWndProc = Some(DefWindowProcW);
            tip_window_class.hInstance = instance;
            tip_window_class.lpszClassName = tip_class.as_ptr();
            RegisterClassW(&tip_window_class);
            let tip = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TRANSPARENT,
                tip_class.as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            Some(Self {
                hwnd,
                tip,
                signature: 0,
                visible: false,
                hidden_streak: 0,
                geometry_streak: 0,
                painted_at: None,
                measured: None,
            })
        }
    }

    /// 窗口是否仍然存在：owner 是任务栏，Explorer 重启会连带销毁 owned window。
    pub fn alive(&self) -> bool {
        unsafe { IsWindow(self.hwnd) != 0 }
    }
    /// 是否被任务栏本身压在下面：Shell 在前台切换或任务栏重排后会把任务栏提到 topmost 组顶，
    /// 浮层虽然仍是 topmost，却排在它下面，看起来就是"整块不见"。
    pub fn covered_by_taskbar(&self) -> bool {
        unsafe {
            if self.hwnd.is_null() || !self.visible {
                return false;
            }
            let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
            !taskbar.is_null() && first_above(self.hwnd) == Some(taskbar)
        }
    }

    /// 重新置顶到 topmost 组顶。
    pub fn raise(&self) {
        unsafe {
            if self.hwnd.is_null() {
                return;
            }
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// 让下一次 `sync` 必定重绘：分层表面在窗口被遮挡、置顶或任务栏重排后可能被 DWM 丢弃，
    /// 丢弃后只有重新 `UpdateLayeredWindow` 才会恢复，仅改 z 序不会。
    pub fn invalidate(&mut self) {
        self.painted_at = None;
    }
    /// 屏幕上这一行是否已经空白：分层表面被 DWM 丢弃后窗口整块变透明，但句柄、尺寸、可见性
    /// 全部正常，只有读回像素才能发现。上方有可见窗口（任务栏弹出层等）时不做判断，避免误报。
    pub fn is_blank(&self) -> bool {
        unsafe {
            if self.hwnd.is_null() || !self.visible || covered_above(self.hwnd) {
                return false;
            }
            let mut rect: RECT = zeroed();
            if GetWindowRect(self.hwnd, &mut rect) == 0 {
                return false;
            }
            displayed_blank(&rect) == Some(true)
        }
    }

    /// 是否需要在 z 序变化后立刻补帧：刚提交过的帧不重复补，避免自己 `SetWindowPos`
    /// 触发的 `WM_WINDOWPOSCHANGED` 形成重绘循环。
    pub fn needs_repaint(&self) -> bool {
        self.visible && self.painted_at.is_none_or(|at| at.elapsed() >= RELIFT_THROTTLE)
    }


    /// 依据当前额度与设置刷新浮层。任何失败都退化为隐藏。
    pub fn sync(
        &mut self,
        data: &[PlatformData],
        settings: &TaskbarSettings,
        locked_x: &mut Option<i32>,
    ) {
        if data.is_empty() {
            self.hide_with("nodata");
            return;
        }
        unsafe {
            let Some(geometry) = geometry() else {
                self.geometry_streak = self.geometry_streak.saturating_add(1);
                // 任务栏布局短暂变化（展开托盘面板、Explorer 重排）时先保持原样，连续两轮失败才隐藏。
                if self.geometry_streak >= GEOMETRY_STREAK {
                    self.hide_with("geometry");
                }
                return;
            };
            self.geometry_streak = 0;
            let cells = cells(data, settings);
            let light = system_light_theme();
            let palette = palette(light, settings);
            let alpha = settings.alpha();
            let dpi = geometry.dpi;
            let font = font_px(settings);
            let mut height = scale(font * 3 / 2 + 4, dpi)
                .min(geometry.taskbar.bottom - geometry.taskbar.top)
                .max(scale(font, dpi));
            // 按字符类型估算内容宽度；下一轮改用 paint 实测宽度校正，避免裁切。
            let estimate: i32 = cells
                .iter()
                .map(|cell| {
                    let text: i32 = cell
                        .text
                        .chars()
                        .map(|c| if c.is_ascii() { font * 7 / 10 } else { font })
                        .sum();
                    text + scale(cell.gap, dpi)
                })
                .sum::<i32>()
                + 2 * scale(PAD_X, dpi);
            let previous = self.measured.unwrap_or(0) + 2 * scale(PAD_X, dpi);
            let mut width = estimate.max(previous).max(scale(MIN_WIDTH, dpi));
            // 每轮只做一次自检：确认上一帧在屏幕上真的有内容。
            let mut audited = false;
            for _ in 0..3 {
                let Some(rect) = placement(&geometry, width, height, settings, locked_x) else {
                    self.hide_with("place");
                    return;
                };
                let mut hasher = DefaultHasher::new();
                cells.hash(&mut hasher);
                (rect.left, rect.top, rect.right, rect.bottom).hash(&mut hasher);
                alpha.hash(&mut hasher);
                (palette.label, palette.good, palette.warn).hash(&mut hasher);
                let signature = hasher.finish();
                // 内容未变也按固定间隔重绘：DWM 可能丢弃分层窗口表面，丢后不重绘就永久空白；
                // 顺带用 HWND_TOPMOST 把窗口重新提到 topmost 组顶，避免被任务栏弹出层压住。
                let stale = self.painted_at.is_none_or(|at| at.elapsed() >= REPAINT_AFTER);
                // 自检：分层表面可能已被 DWM 丢弃（窗口仍可见但整块透明）。这里在本轮重绘前
                // 读回屏幕，确认上一帧确实有内容；发现空白就记一条固定分类，便于事后定位。
                if stale && !audited {
                    audited = true;
                    if self.painted_at.is_some()
                        && !covered_above(self.hwnd)
                        && displayed_blank(&rect) == Some(true)
                    {
                        crate::storage::log("taskbar_blank_recovered");
                    }
                }
                if signature == self.signature && self.visible && !stale {
                    return;
                }
                // 先调整窗口位置与尺寸，再提交整帧，避免分层窗口尺寸不一致。
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE,
                );
                let (content, line) =
                    match paint(self.hwnd, &cells, settings, &rect, palette, alpha) {
                        Ok(measured) => measured,
                        Err(reason) => {
                            self.hide_with(&format!("paint:{reason}"));
                            return;
                        }
                    };
                self.hidden_streak = 0;
                self.signature = signature;
                self.painted_at = Some(Instant::now());
                // 记住实测内容宽度：下一轮从足够宽开始，避免先缩后扩时闪一帧裁切。
                self.measured = Some(content);
                if !self.visible {
                    ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    self.visible = true;
                }
                // 用实测文本宽度与行高校正估算值，避免字数多的帧被裁掉。
                let band = geometry.band.1 - geometry.band.0;
                let target = (content + 2 * scale(PAD_X, dpi)).clamp(scale(MIN_WIDTH, dpi), band);
                let needed = (line + 2 * scale(PAD_Y, dpi))
                    .max(font * 3 / 2 + 4)
                    .min(geometry.taskbar.bottom - geometry.taskbar.top)
                    .max(scale(font, dpi));
                // 收敛到实测值：宁可多跑一轮，也不让窗口在一帧里装不下文字。
                if target == width && needed == height && rect.right - rect.left == width {
                    break;
                }
                width = target;
                height = needed;
                self.signature = 0;
            }
        }
    }


    /// 显示自绘悬停提示；浮层不可见时不显示。
    pub fn show_tip(&mut self, text: &str, settings: &TaskbarSettings) {
        unsafe {
            if self.tip.is_null() || !self.visible || text.is_empty() {
                return;
            }
            let mut anchor: RECT = zeroed();
            if GetWindowRect(self.hwnd, &mut anchor) == 0 {
                return;
            }
            if paint_tip(self.tip, text, settings, anchor).is_ok() {
                ShowWindow(self.tip, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// 关闭自绘悬停提示。
    pub fn hide_tip(&mut self) {
        unsafe {
            if !self.tip.is_null() && IsWindowVisible(self.tip) != 0 {
                ShowWindow(self.tip, SW_HIDE);
            }
        }
    }

    /// 隐藏并按需记录一次原因；日志只含固定分类，不含坐标与内容。
    fn hide_with(&mut self, reason: &str) {
        if self.hidden_streak == 0 {
            crate::storage::log(&format!("taskbar_hidden reason={reason}"));
        }
        self.hidden_streak = self.hidden_streak.saturating_add(1);
        self.hide();
    }

    fn hide(&mut self) {
        if self.visible {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
        // 浮层隐藏时一并收起悬停提示，避免提示残留在桌面上。
        self.hide_tip();
        self.signature = 0;
        self.painted_at = None;
    }

    /// 由宿主在退出时调用。
    pub fn destroy(&mut self) {
        unsafe {
            if !self.tip.is_null() {
                DestroyWindow(self.tip);
                self.tip = null_mut();
            }
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
        }
        self.visible = false;
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn platform(stale: bool, windows: &[(&str, Option<f64>)]) -> PlatformData {
        PlatformData {
            short: "GPT".into(),
            name: "GPT/Codex".into(),
            windows: windows
                .iter()
                .map(|(label, remaining)| WindowData {
                    label: (*label).into(),
                    remaining: *remaining,
                    resets_at: Some(1_700_000_000),
                })
                .collect(),
            updated_at: Some(1_699_999_000),
            stale,
        }
    }

    #[test]
    fn bands_follow_thresholds() {
        assert_eq!(band(Some(100.0)), Band::Good);
        assert_eq!(band(Some(50.0)), Band::Good);
        assert_eq!(band(Some(49.9)), Band::Warn);
        assert_eq!(band(Some(20.0)), Band::Warn);
        assert_eq!(band(Some(19.9)), Band::Low);
        assert_eq!(band(Some(0.0)), Band::Low);
        assert_eq!(band(None), Band::Unknown);
    }

    #[test]
    fn unknown_is_never_zero_or_hundred() {
        let cells = cells(&[platform(false, &[("5h", None)])], &TaskbarSettings::default());
        let texts: Vec<&str> = cells.iter().map(|cell| cell.text.as_str()).collect();
        assert!(texts.contains(&"5h --"));
        assert!(!texts.iter().any(|text| text.contains('%')));
    }

    #[test]
    fn stale_platform_degrades_to_unknown() {
        let cells = cells(
            &[platform(true, &[("5h", Some(92.0))])],
            &TaskbarSettings::default(),
        );
        assert!(cells.iter().any(|cell| cell.text == "5h --"));
        assert!(cells.iter().all(|cell| cell.band != Some(Band::Good)));
    }

    #[test]
    fn detail_and_compact_layouts() {
        let data = [
            platform(false, &[("5h", Some(98.0)), ("周", Some(78.0))]),
            PlatformData {
                short: "Go".into(),
                name: "OpenCode Go".into(),
                windows: vec![
                    WindowData {
                        label: "5h".into(),
                        remaining: Some(67.0),
                        resets_at: None,
                    },
                    WindowData {
                        label: "月".into(),
                        remaining: Some(15.0),
                        resets_at: None,
                    },
                ],
                updated_at: Some(1_699_999_000),
                stale: false,
            },
        ];
        let detail = cells(&data, &TaskbarSettings::default());
        let text: String = detail.iter().map(|cell| cell.text.as_str()).collect::<Vec<_>>().join(" ");
        assert!(text.contains("GPT"));
        assert!(text.contains("5h 98%"));
        assert!(text.contains("│"));
        assert!(text.contains("月 15%"));

        let compact = TaskbarSettings {
            compact: true,
            ..Default::default()
        };
        let brief = cells(&data, &compact);
        assert!(brief.iter().all(|cell| !cell.text.contains("5h ")));
        assert!(brief.iter().any(|cell| cell.text == "98%"));
    }

    fn geometry() -> Geometry {
        Geometry {
            taskbar: RECT {
                left: 0,
                top: 1048,
                right: 1920,
                bottom: 1080,
            },
            band: (348, 1721),
            dpi: 96,
        }
    }

    #[test]
    fn anchors_keep_window_inside_band() {
        let geometry = geometry();
        let center = place(&geometry, 240, 28, &TaskbarSettings::default()).unwrap();
        assert_eq!(center.left, 348 + (1721 - 348 - 240) / 2);

        let mut settings = TaskbarSettings {
            anchor: "left".into(),
            ..Default::default()
        };
        let left = place(&geometry, 240, 28, &settings).unwrap();
        assert_eq!(left.left, 348);

        settings.anchor = "right".into();
        let right = place(&geometry, 240, 28, &settings).unwrap();
        assert_eq!(right.right, 1721);

        settings.anchor = "center".into();
        settings.offset_px = 100_000;
        let clamped = place(&geometry, 240, 28, &settings).unwrap();
        assert_eq!(clamped.right, 1721);
        settings.offset_px = -100_000;
        let clamped = place(&geometry, 240, 28, &settings).unwrap();
        assert_eq!(clamped.left, 348);
    }

    #[test]
    fn narrow_band_hides_instead_of_overlapping() {
        let narrow = Geometry {
            taskbar: RECT {
                left: 0,
                top: 1048,
                right: 400,
                bottom: 1080,
            },
            band: (300, 360),
            dpi: 96,
        };
        assert!(place(&narrow, 240, 28, &TaskbarSettings::default()).is_some());
        let too_narrow = Geometry {
            band: (300, 320),
            ..narrow
        };
        assert!(place(&too_narrow, 240, 28, &TaskbarSettings::default()).is_none());
    }

    #[test]
    fn dpi_scales_font_and_offsets() {
        let high = Geometry {
            taskbar: RECT {
                left: 0,
                top: 1000,
                right: 2560,
                bottom: 1080,
            },
            band: (400, 2100),
            dpi: 144,
        };
        assert_eq!(scale(font_px(&TaskbarSettings::default()), high.dpi), 18);
        let settings = TaskbarSettings {
            anchor: "left".into(),
            offset_px: 10,
            ..Default::default()
        };
        let rect = place(&high, 300, 40, &settings).unwrap();
        assert_eq!(rect.left, 400 + 15);
    }

    #[test]
    fn color_override_and_theme_palette() {
        assert_eq!(custom_color("#ff8800"), Some(0x0000_88ff));
        assert_eq!(custom_color("ff8800"), None);
        assert_eq!(custom_color("#ff88"), None);
        let muted = TaskbarSettings {
            colors: false,
            ..Default::default()
        };
        let plain = palette(false, &muted);
        assert_eq!(plain.good, plain.low);
        let custom_settings = TaskbarSettings {
            text_color: "#102030".into(),
            ..Default::default()
        };
        let custom = palette(false, &custom_settings);
        assert_eq!(custom.good, 0x0030_2010);
        assert_eq!(custom.good, custom.warn);
    }

    #[test]
    fn click_actions_map_to_refresh_and_menu() {
        // 左键=刷新、右键=菜单；其它 wparam 一律忽略。
        assert_eq!(action(1), Some(Action::Refresh));
        assert_eq!(action(2), Some(Action::Menu));
        assert_eq!(action(0), None);
        assert_eq!(action(3), None);
    }

    #[test]
    fn premultiplied_pixels_are_consistent() {
        let opaque = premultiply(0x0030_2010, 255);
        assert_eq!(opaque, 0xff30_2010);
        let half = premultiply(0x00ff_ffff, 128);
        assert_eq!((half >> 24) & 0xff, 128);
        assert_eq!(blend(0xffff_ffff, 0, 0), 0);
        assert_eq!(blend(0xffff_ffff, 0, 255), 0xffff_ffff);
    }

    #[test]
    fn details_show_reset_time_and_no_countdown() {
        let data = [platform(false, &[("5h", Some(40.0))])];
        let text = details(&data);
        assert!(text.contains("最后更新"));
        assert!(text.contains("40%"));
        assert!(!text.contains("后恢复"));
        assert!(!text.contains("原因未知"));
    }

    #[test]
    fn cover_detection_tells_fullscreen_from_maximized() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let fullscreen = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // 最大化窗口只覆盖工作区，不含任务栏，不算全屏。
        let maximized = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let windowed = RECT {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        // 无边框全屏常把窗口略微画出屏幕外。
        let overscan = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1088,
        };
        assert!(covers(&fullscreen, &monitor));
        assert!(!covers(&maximized, &monitor));
        assert!(!covers(&windowed, &monitor));
        assert!(covers(&overscan, &monitor));
    }

    #[test]
    fn placement_keeps_position_until_it_would_overflow() {
        let settings = TaskbarSettings {
            anchor: "center".into(),
            ..Default::default()
        };
        let geometry = |band: (i32, i32)| Geometry {
            taskbar: RECT {
                left: 0,
                top: 1040,
                right: 1920,
                bottom: 1080,
            },
            band,
            dpi: 96,
        };
        let mut locked = None;
        let first = placement(&geometry((348, 1705)), 200, 22, &settings, &mut locked).unwrap();
        assert_eq!(first.left, 348 + (1705 - 348 - 200) / 2);
        // 任务按钮区变宽、空白带左界右移：浮层位置保持不变。
        let again = placement(&geometry((500, 1705)), 200, 22, &settings, &mut locked).unwrap();
        assert_eq!(again.left, first.left);
        assert_eq!(again.right - again.left, 200);
        // 左界越过浮层左边缘：只做最小位移。
        let moved = placement(&geometry((1000, 1705)), 200, 22, &settings, &mut locked).unwrap();
        assert_eq!(moved.left, 1000);
        // 宽度必须与传入的目标宽度一致：只平移 left 会把窗口压窄导致裁字。
        assert_eq!(moved.right - moved.left, 200);
        // 宽度变大时保持左边缘，直到右边缘越界才左移。
        locked = Some(1000);
        let wider = placement(&geometry((1000, 1705)), 400, 22, &settings, &mut locked).unwrap();
        assert_eq!(wider.left, 1000);
        locked = Some(1000);
        let overflow = placement(&geometry((1000, 1705)), 800, 22, &settings, &mut locked).unwrap();
        // 宽度超过空白带时先被夹取到可用宽度，左边缘仍保持 1000。
        assert_eq!(overflow.left, 1000);
    }

    /// `invalidate` 必须把上一帧时间清空，下一次 `sync` 才会无条件重绘。
    #[test]
    fn invalidate_forces_next_repaint() {
        let mut taskbar = Taskbar {
            hwnd: std::ptr::null_mut(),
            tip: std::ptr::null_mut(),
            signature: 0,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: Some(Instant::now()),
            measured: None,
        };
        taskbar.invalidate();
        assert!(taskbar.painted_at.is_none());
    }

    /// z 序变化通知只在"帧已经画了一会儿"时才补帧，避免自己置顶触发的通知形成重绘循环。
    #[test]
    fn repaint_request_is_throttled_after_paint() {
        let mut taskbar = Taskbar {
            hwnd: std::ptr::null_mut(),
            tip: std::ptr::null_mut(),
            signature: 0,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: Some(Instant::now()),
            measured: None,
        };
        assert!(!taskbar.needs_repaint());
        taskbar.painted_at = Some(Instant::now() - Duration::from_millis(500));
        assert!(taskbar.needs_repaint());
        taskbar.visible = false;
        assert!(!taskbar.needs_repaint());
    }
}
