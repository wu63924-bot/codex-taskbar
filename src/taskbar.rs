//! 任务栏额度浮层（P5）。
//!
//! 设计约束（AGENTS.md、PRD P5）：
//! - 只读取宿主传入的额度快照与设置，不做网络查询、不重复缓存与认证。
//! - 模块内没有平台专属判断：平台标识、显示名、窗口集合与顺序全部由宿主提供。
//! - 失败即回退：几何识别失败、空间不足、全屏、任务栏自动隐藏或绘制失败时隐藏浮层，托盘照常工作。
//! - 事件驱动为主，宿主每 5 秒做一次几何与遮挡校验，不做高频轮询。
use crate::storage::TaskbarSettings;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    mem::zeroed,
    ptr::{null, null_mut},
    sync::Mutex,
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

// `PrintWindow` 不在已启用的 windows-sys 特性里；按项目既有做法直接声明，避免为此新增特性。
#[link(name = "user32")]
unsafe extern "system" {
    fn PrintWindow(hwnd: HWND, hdc: HDC, flags: u32) -> i32;
}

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
/// 提示窗遮挡检查向上最多扫描的 z 序层数：实测提示曾沉到可见 z 序第 17 位，留出余量。
const TIP_SCAN_LIMIT: usize = 64;
/// 提示窗重新置顶的最小间隔，避免被系统反复压住时每 100ms 调用 SetWindowPos。
const TIP_RELIFT_INTERVAL: Duration = Duration::from_secs(1);
/// `taskbar_tip_relifted` 日志的最小间隔：外部 topmost 窗口周期性抢回 z 序时避免日志刷屏。
const TIP_RELIFT_LOG_INTERVAL: Duration = Duration::from_secs(60);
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
/// 空白带细化时允许的最大色差：抗锯齿边缘仍算背景，明显内容才算占用。
const TOLERANCE: u32 = 12;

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
    /// 显式前景色（`COLORREF`）；`None` 表示按 `band` 取调色板颜色。
    color: Option<COLORREF>,
}

fn value_text(remaining: Option<f64>) -> String {
    match remaining {
        Some(value) => format!("{:.0}%", value.floor()),
        None => "--".into(),
    }
}

/// 账户块图标字形；全部取自 Microsoft YaHei UI 覆盖的 GB2312 符号，避免缺字方框。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Glyph {
    Platform,
    Circle,
    Square,
    Diamond,
}

impl Glyph {
    pub const ALL: [Glyph; 4] = [
        Glyph::Platform,
        Glyph::Circle,
        Glyph::Square,
        Glyph::Diamond,
    ];
    /// 实际绘制的字形。
    pub fn text(self) -> &'static str {
        match self {
            Self::Platform => "●",
            Self::Circle => "○",
            Self::Square => "■",
            Self::Diamond => "◆",
        }
    }
    /// 管理界面里的选项名。
    pub fn label(self) -> &'static str {
        match self {
            Self::Platform => "平台",
            Self::Circle => "圆形",
            Self::Square => "方形",
            Self::Diamond => "菱形",
        }
    }
}

/// 一个托管账户的展示数据；顺序、显隐与文案全部由宿主给出，本模块不做平台判断。
#[derive(Clone)]
pub struct AccountData {
    pub name: String,
    pub glyph: Glyph,
    /// `0xRRGGBB`；`None` 表示跟随调色板标签色。
    pub color: Option<u32>,
    /// 5 小时剩余；`None` 表示未知（不得用 0 或 100 代替）。
    pub remaining: Option<f64>,
    pub weekly: Option<f64>,
    /// 本账户选择展示的额度窗口；空列表只展示图标与名称。
    pub windows: Vec<String>,
    pub resets_at: Option<i64>,
    pub weekly_resets_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub status: String,
}

/// 文本宽度来源：真实绘制走 GDI，测试用固定宽度，便于精确控制可用预算。
pub trait Measure {
    fn width(&self, text: &str) -> i32;
}

fn layout_width(measure: &impl Measure, cells: &[Cell], dpi: u32) -> i32 {
    // 度量失败时宽度是哨兵值，求和必须饱和：回绕成负数会被误判成"放得下"。
    cells.iter().fold(0, |total, cell| {
        total
            .saturating_add(measure.width(&cell.text))
            .saturating_add(scale(cell.gap, dpi))
    })
}

/// `0xRRGGBB` 转 `COLORREF`（`0x00BBGGRR`）。
fn colorref(rgb: u32) -> COLORREF {
    let (r, g, b) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
    (b << 16) | (g << 8) | r
}

/// 名称超长时截断并补省略号；`cap` 为保留的字符数。
fn shorten(name: &str, cap: usize) -> String {
    let mut out: String = name.chars().take(cap).collect();
    if name.chars().count() > cap {
        out.push('…');
    }
    out
}

/// 单个账户块：图标、名称（简洁模式省略）与所选额度窗口。
fn account_block(account: &AccountData, cap: Option<usize>, settings: &TaskbarSettings) -> Vec<Cell> {
    let color = account.color.map(colorref);
    let mut cells = vec![Cell {
        text: account.glyph.text().into(),
        band: None,
        gap: 0,
        color,
    }];
    // 零选时没有任何数值可显示：简洁模式也保留名称，否则账户块只剩图标，无法区分是哪个账户。
    if !settings.compact || account.windows.is_empty() {
        let name = match cap {
            Some(cap) => shorten(&account.name, cap),
            None => account.name.clone(),
        };
        if !name.is_empty() {
            cells.push(Cell {
                text: name,
                band: None,
                gap: 4,
                color,
            });
        }
    }
    for (kind, label, remaining) in [
        (crate::provider::window_kind::FIVE_HOUR, "5h", account.remaining),
        (crate::provider::window_kind::WEEKLY, "周", account.weekly),
    ] {
        if !account.windows.iter().any(|selected| selected == kind) {
            continue;
        }
        cells.push(Cell {
            text: if settings.compact {
                value_text(remaining)
            } else {
                format!("{label} {}", value_text(remaining))
            },
            band: Some(band(remaining)),
            gap: if settings.compact { 5 } else { 4 },
            color: None,
        });
    }
    cells
}

/// 在预算内排布账户块：先缩短名称，仍放不下再从尾部把完整账户块折叠成 `+N`。
///
/// 连一个账户块都装不下时返回空序列，调用方只保留原有平台块，不遮挡系统按钮。
fn fit_accounts(
    accounts: &[AccountData],
    settings: &TaskbarSettings,
    dpi: u32,
    measure: &impl Measure,
    budget: i32,
) -> Vec<Cell> {
    if accounts.is_empty() || budget <= 0 {
        return Vec::new();
    }
    let separator = Cell {
        text: "│".into(),
        band: None,
        gap: i32::from(settings.gap_px.max(6)),
        color: None,
    };
    let join = |blocks: &[Vec<Cell>]| -> Vec<Cell> {
        let mut out = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                out.push(separator.clone());
            }
            out.extend(block.iter().cloned());
        }
        out
    };
    let total = |blocks: &[Vec<Cell>]| layout_width(measure, &join(blocks), dpi);

    let full: Vec<Vec<Cell>> = accounts
        .iter()
        .map(|account| account_block(account, None, settings))
        .collect();
    if total(&full) <= budget {
        return join(&full);
    }
    // 第一步：统一缩短名称，优先保留每一个账户。
    let longest = accounts
        .iter()
        .map(|account| account.name.chars().count())
        .max()
        .unwrap_or(0);
    for cap in (1..longest).rev() {
        let blocks: Vec<Vec<Cell>> = accounts
            .iter()
            .map(|account| account_block(account, Some(cap), settings))
            .collect();
        if total(&blocks) <= budget {
            return join(&blocks);
        }
    }
    // 第二步：名称已缩到最短仍放不下，从尾部折叠完整账户块。
    for keep in (1..accounts.len()).rev() {
        let mut blocks: Vec<Vec<Cell>> = accounts[..keep]
            .iter()
            .map(|account| account_block(account, Some(1), settings))
            .collect();
        blocks.push(vec![Cell {
            text: format!("+{}", accounts.len() - keep),
            band: None,
            gap: 0,
            color: None,
        }]);
        if total(&blocks) <= budget {
            return join(&blocks);
        }
    }
    let folded = vec![Cell {
        text: format!("+{}", accounts.len()),
        band: None,
        gap: 0,
        color: None,
    }];
    if layout_width(measure, &folded, dpi) <= budget {
        return folded;
    }
    Vec::new()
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
                color: None,
            });
        }
        if !platform.short.is_empty() {
            cells.push(Cell {
                text: platform.short.clone(),
                band: None,
                gap: 0,
                color: None,
            });
        }
        for (position, window) in platform.windows.iter().enumerate() {
            if position > 0 {
                cells.push(Cell {
                    text: "·".into(),
                    band: None,
                    gap: if settings.compact { 4 } else { 6 },
                    color: None,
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
                color: None,
            });
        }
    }
    cells
}

/// 一个周期的详情行：剩余、恢复时刻与低额度提示；未知时明确写"原因未知"。
fn window_line(label: &str, remaining: Option<f64>, resets_at: Option<i64>) -> String {
    let mut line = format!("{label} 剩余 {}", value_text(remaining));
    match remaining {
        Some(value) => {
            if let Some(at) = resets_at {
                line.push_str(&format!(" · 恢复 {}", crate::tray::local_time(Some(at), true)));
            }
            if value < 20.0 {
                line.push_str(" · 额度偏低");
            }
        }
        None => line.push_str(" · 原因未知"),
    }
    line
}

/// 详情文本：各周期剩余与恢复时间，以及最后更新时间；账户段补充状态与 Weekly。
pub fn details(data: &[PlatformData], accounts: &[AccountData]) -> String {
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
            lines.push(window_line(&window.label, remaining, window.resets_at));
        }
    }
    for account in accounts {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        let updated = match account.updated_at {
            Some(at) => format!("最后更新 {}", crate::tray::local_time(Some(at), false)),
            None => "尚未成功获取".into(),
        };
        lines.push(format!("{} · {} · {}", account.name, account.status, updated));
        lines.push(window_line("5h", account.remaining, account.resets_at));
        lines.push(window_line("周", account.weekly, account.weekly_resets_at));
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

/// 上一次空白带细化的结果与时间：前台切换事件可能密集触发，按秒节流避免反复渲染任务栏。
/// 空白带细化缓存：采样时刻、细化后的空白带、按窗口类得到的原始空白带。
type BandCache = Option<(Instant, (i32, i32), (i32, i32))>;
static FREE_BAND: Mutex<BandCache> = Mutex::new(None);

/// 采样行内出现最多的颜色及其出现次数；背景色据此判定。
fn dominant_color(
    pixels: &[u32],
    width: usize,
    first_row: usize,
    last_row: usize,
) -> Option<(u32, u32)> {
    let mut counts: HashMap<u32, u32> = HashMap::new();
    for row in first_row..last_row {
        for column in 0..width {
            *counts.entry(pixels[row * width + column]).or_insert(0) += 1;
        }
    }
    counts.into_iter().max_by_key(|(_, count)| *count)
}

/// 像素与背景色的最大通道差。
fn deviation(pixel: u32, background: u32) -> u32 {
    let channel = |shift: u32| ((pixel >> shift) & 0xff).abs_diff((background >> shift) & 0xff);
    channel(0).max(channel(8)).max(channel(16))
}

/// 在 `[start, end)` 内找出最长的连续空白列；`end` 处的哨兵列强制结束最后一段。
#[allow(
    clippy::too_many_arguments,
    reason = "像素扫描的形状参数缺一不可，拆成结构体只会让调用处更难读"
)]
fn longest_free_run(
    pixels: &[u32],
    width: usize,
    first_row: usize,
    last_row: usize,
    start: usize,
    end: usize,
    background: u32,
    tolerance: u32,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut run: Option<usize> = None;
    for column in start..=end {
        let free = column < end
            && (first_row..last_row)
                .all(|row| deviation(pixels[row * width + column], background) <= tolerance);
        match (free, run) {
            (true, None) => run = Some(column),
            (false, Some(begin)) => {
                if best.is_none_or(|(b0, b1)| column - begin > b1 - b0) {
                    best = Some((begin, column));
                }
                run = None;
            }
            _ => {}
        }
    }
    best
}

/// 任务栏按钮可能由 XAML 绘制、不落在任何子窗口矩形里（Windows 11），只按窗口类判断会漏掉它们，
/// 账户块变宽后就会压到系统按钮。这里用 `PrintWindow` 渲染任务栏本身（不含浮层），按列判断
/// 是否偏离背景色：有按钮或文字的列必然出现明显色差，纯背景列与背景色一致。
/// 返回空白带内最长的一段连续空白列；背景不占多数（半透明任务栏等）时不做判断。
unsafe fn free_columns(taskbar: HWND, rect: &RECT, left: i32, right: i32) -> Option<(i32, i32)> {
    unsafe {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0
            || height <= 0
            || left < rect.left
            || right > rect.right
            || right - left < MIN_WIDTH
        {
            return None;
        }
        // 只看任务栏中段：上下边缘常有描边或高光，会让每一列都"有内容"。
        let first_row = (height / 4) as usize;
        let last_row = ((height * 3) / 4).max(first_row as i32 + 1) as usize;
        if last_row > height as usize {
            return None;
        }
        let hdc = CreateCompatibleDC(null_mut());
        if hdc.is_null() {
            return None;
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
            return None;
        }
        let dib = Dib {
            handle: bitmap,
            previous: SelectObject(hdc.0, bitmap),
            hdc: hdc.0,
        };
        // PW_RENDERFULLCONTENT：包含 XAML/合成内容，且不会把浮层一起画进来。
        if PrintWindow(taskbar, hdc.0, 2) == 0 {
            return None;
        }
        let pixels = std::slice::from_raw_parts(bits as *const u32, (width * height) as usize);
        let width = width as usize;
        let (background, hits) = dominant_color(pixels, width, first_row, last_row)?;
        // 背景不占多数说明任务栏是半透明或带渐变，像素判断不可靠，保持原有空白带。
        if hits * 2 < ((last_row - first_row) * width) as u32 {
            return None;
        }
        let start = (left - rect.left).max(0) as usize;
        let end = (right - rect.left).min(width as i32) as usize;
        let best = longest_free_run(
            pixels, width, first_row, last_row, start, end, background, TOLERANCE,
        );
        drop(dib);
        best.map(|(b0, b1)| (rect.left + b0 as i32, rect.left + b1 as i32))
            .filter(|(a, b)| b - a >= MIN_WIDTH)
    }
}

/// 按窗口类得到的空白带再按像素细化；识别不出空白段时保持原有行为。
unsafe fn refined_band(taskbar: HWND, rect: &RECT, left: i32, right: i32) -> (i32, i32) {
    unsafe {
        let cached = FREE_BAND.lock().ok().and_then(|guard| *guard);
        if let Some((at, band, legacy)) = cached
            && legacy == (left, right)
            && at.elapsed() < Duration::from_secs(1)
        {
            return band;
        }
        let band = free_columns(taskbar, rect, left, right).unwrap_or((left, right));
        if let Ok(mut guard) = FREE_BAND.lock() {
            *guard = Some((Instant::now(), band, (left, right)));
        }
        band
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
        let band = refined_band(taskbar, &rect, left, right);
        if band.1 - band.0 < MIN_WIDTH {
            return None;
        }
        Some(Geometry {
            taskbar: rect,
            band,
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

/// 鼠标坐标是否位于浮层在任务栏上的命中矩形内（右/下边界按 Win32 习惯排除）。
fn hover_contains(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

/// 隐藏浮层后由宿主 100ms 看门狗驱动的悬停状态机。
#[derive(Default)]
struct HoverState {
    point: Option<(i32, i32)>,
    since: Option<Instant>,
    notified: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoverSignal {
    None,
    Show,
    Hide,
}

impl HoverState {
    fn reset(&mut self) {
        self.point = None;
        self.since = None;
        self.notified = false;
    }

    fn update(&mut self, point: Option<(i32, i32)>, now: Instant) -> HoverSignal {
        let Some(point) = point else {
            let was = self.notified;
            self.reset();
            return if was {
                HoverSignal::Hide
            } else {
                HoverSignal::None
            };
        };
        if self.point != Some(point) {
            let was = self.notified;
            self.point = Some(point);
            if !was {
                self.since = Some(now);
            }
            return HoverSignal::None;
        }
        let start = *self.since.get_or_insert(now);
        if !self.notified
            && now.duration_since(start) >= Duration::from_millis(TIP_DELAY_MS as u64)
        {
            self.notified = true;
            HoverSignal::Show
        } else {
            HoverSignal::None
        }
    }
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

/// 与绘制完全一致的字体：测量与绘制共用同一套参数，避免估算宽度与实际宽度不一致。
unsafe fn make_font(settings: &TaskbarSettings, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -font_px(settings),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        )
    }
}

/// 用与绘制相同的字体测量文本宽度。字段顺序保证字体先于 DC 释放。
struct GdiMeasure {
    _font: Font,
    hdc: MemDc,
}
impl GdiMeasure {
    fn new(settings: &TaskbarSettings) -> Option<Self> {
        unsafe {
            let hdc = CreateCompatibleDC(null_mut());
            if hdc.is_null() {
                return None;
            }
            let hdc = MemDc(hdc);
            let font = make_font(settings, 600);
            if font.is_null() {
                return None;
            }
            let font = Font {
                handle: font,
                previous: SelectObject(hdc.0, font),
                hdc: hdc.0,
            };
            Some(Self {
                _font: font,
                hdc,
            })
        }
    }
}
impl Measure for GdiMeasure {
    fn width(&self, text: &str) -> i32 {
        unsafe {
            let text = wide(text);
            let mut extent: SIZE = zeroed();
            if GetTextExtentPoint32W(self.hdc.0, text.as_ptr(), text.len() as i32 - 1, &mut extent)
                == 0
            {
                // 度量失败时宁可放弃账户块，也不让文字溢出到系统按钮上。
                i32::MAX / 4
            } else {
                extent.cx
            }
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

/// 向上最多检查 `limit` 个 z 序兄弟窗口，返回第一个可见且与 `hwnd` 相交的窗口。
fn first_above_within(hwnd: HWND, limit: usize) -> Option<HWND> {
    unsafe {
        let mut own: RECT = zeroed();
        if GetWindowRect(hwnd, &mut own) == 0 {
            return None;
        }
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        for _ in 0..limit {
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

/// 浮层正上方第一个可见且与它相交的窗口。
fn first_above(hwnd: HWND) -> Option<HWND> {
    first_above_within(hwnd, 8)
}

/// 任务栏弹出层、开始菜单等系统 UI 本应盖住提示，不与其争抢 z 序。
/// 基座任务栏本身不在此列：提示设计上位于任务栏之上，被它压住时需要重新置顶。
fn system_ui_occluder(class: &str) -> bool {
    matches!(
        class,
        "#32768"
            | "tooltips_class32"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "NotifyIconOverflowWindow"
            | "TaskListThumbnailWnd"
            | "TaskListOverlayWnd"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
            | "Shell_InputSwitchTopLevelWindow"
            | "Shell_LightDismissOverlay"
            | "DV2ControlHost"
    )
}

unsafe fn window_class(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = [0u16; 128];
        let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buffer[..(len as usize).min(buffer.len())])
        }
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
        let font = make_font(settings, 600);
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
            let color = cell.color.unwrap_or(match cell.band {
                None => palette.label,
                Some(Band::Good) => palette.good,
                Some(Band::Warn) => palette.warn,
                Some(Band::Low) => palette.low,
                Some(Band::Unknown) => palette.unknown,
            });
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
        let font = make_font(settings, 400);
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
/// `COLORREF`（`0x00BBGGRR`）按给定不透明度预乘，返回 `0xAARRGGBB` 的 BGRA 像素值。
///
/// 分层窗口的 32 位 DIB 按 B、G、R、A 字节序存放：读成 `u32` 就是 `0xAARRGGBB`，
/// 因此红（`COLORREF` 低字节）必须放到 bits 16..23，蓝（高字节）放到 bits 0..7。
fn premultiply(color: COLORREF, alpha: u8) -> u32 {
    let alpha = u32::from(alpha);
    let channel = |shift: u32| (((color >> shift) & 0xff) * alpha + 127) / 255;
    (alpha << 24) | (channel(0) << 16) | (channel(8) << 8) | channel(16)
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

/// 提示窗遮挡防护状态：节流重新置顶，遮挡边沿才记日志，并对日志单独限频。
#[derive(Default)]
struct TipGuard {
    occluded: bool,
    relifted_at: Option<Instant>,
    logged_at: Option<Instant>,
}

impl TipGuard {
    fn reset(&mut self) {
        self.occluded = false;
        self.relifted_at = None;
        self.logged_at = None;
    }

    /// 返回 `Some(is_edge)` 表示本次允许执行重新置顶；`is_edge` 表示刚从无遮挡进入遮挡。
    fn observe(&mut self, covered: bool, now: Instant) -> Option<bool> {
        if !covered {
            self.occluded = false;
            return None;
        }
        if self
            .relifted_at
            .is_some_and(|at| now.saturating_duration_since(at) < TIP_RELIFT_INTERVAL)
        {
            return None;
        }
        self.relifted_at = Some(now);
        let first = !self.occluded;
        self.occluded = true;
        Some(first)
    }

    /// 仅在实际重新置顶成功且处于遮挡边沿时调用；跨显示周期按固定时间窗限频。
    fn claim_log(&mut self, now: Instant) -> bool {
        if self
            .logged_at
            .is_some_and(|at| now.saturating_duration_since(at) < TIP_RELIFT_LOG_INTERVAL)
        {
            return false;
        }
        self.logged_at = Some(now);
        true
    }
}

/// 任务栏浮层句柄；由宿主在 UI 线程持有，随宿主窗口销毁。
pub struct Taskbar {
    hwnd: HWND,
    /// 自绘悬停提示窗口。
    tip: HWND,
    /// 宿主窗口：隐藏浮层时由它渲染悬停提示。
    owner: HWND,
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
    /// 隐藏浮层时的命中与提示锚点矩形。
    anchor: Option<RECT>,
    /// 全屏等抑制期间：浮层窗口隐藏，只保留悬停提示路径。
    suppressed: bool,
    hover: HoverState,
    tip_guard: TipGuard,
}

impl Taskbar {
    /// 创建浮层窗口。失败返回 `None`，调用方保持托盘模式即可。
    pub fn attach(owner: HWND) -> Option<Self> {
        // 隔离测试用：显式模拟浮层创建失败，验证托盘图标兜底路径；默认行为不变。
        if std::env::var_os("CODEX_TASKBAR_FORCE_OVERLAY_FAILURE").is_some() {
            return None;
        }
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
                owner,
                signature: 0,
                visible: false,
                hidden_streak: 0,
                geometry_streak: 0,
                painted_at: None,
                measured: None,
                anchor: None,
                suppressed: false,
                hover: HoverState::default(),
                tip_guard: TipGuard::default(),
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


    /// 是否处于“只隐藏浮层、保留悬停详情”的抑制态。
    pub fn is_suppressed(&self) -> bool {
        self.suppressed
    }

    /// 全屏等抑制生效：隐藏浮层和提示，但保留窗口、布局锚点与提示路径。
    pub fn suppress(&mut self) {
        if self.suppressed {
            return;
        }
        unsafe {
            if !self.hwnd.is_null() {
                KillTimer(self.hwnd, TIP_TIMER);
                ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        self.visible = false;
        self.suppressed = true;
        self.signature = 0;
        self.painted_at = None;
        self.hover.reset();
        self.hide_tip();
    }

    /// 隐藏浮层期间由宿主看门狗驱动：指针停在隐藏浮层的原额度区域即可提示。
    pub fn hover_tick(&mut self) {
        if !self.suppressed {
            return;
        }
        let Some(anchor) = self.anchor else {
            if self.hover.update(None, Instant::now()) == HoverSignal::Hide {
                self.hide_tip();
            }
            return;
        };
        unsafe {
            let mut cursor = POINT { x: 0, y: 0 };
            // 全屏应用会盖住任务栏，WindowFromPoint 往往命中全屏窗而非任务栏；
            // 悬停只按隐藏浮层的原额度区域判定，不要求任务栏此时可命中。
            let inside = GetCursorPos(&mut cursor) != 0
                && hover_contains(&anchor, cursor.x, cursor.y);
            let point = inside.then_some((cursor.x, cursor.y));
            match self.hover.update(point, Instant::now()) {
                HoverSignal::Show => {
                    if !self.owner.is_null() {
                        PostMessageW(self.owner, HOVER, 1, 0);
                    }
                }
                HoverSignal::Hide => self.hide_tip(),
                HoverSignal::None => {}
            }
        }
    }

    /// 更新命中矩形；抑制态位置变化时立即收起旧提示并重新计时。
    fn set_anchor(&mut self, next: Option<RECT>) {
        let same = match (self.anchor, next) {
            (Some(a), Some(b)) => {
                a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
            }
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.anchor = next;
            if self.suppressed {
                self.hover.reset();
                self.hide_tip();
            }
        }
    }

    /// 依据当前额度与设置刷新浮层。任何失败都退化为隐藏。
    pub fn sync(
        &mut self,
        data: &[PlatformData],
        accounts: &[AccountData],
        settings: &TaskbarSettings,
        locked_x: &mut Option<i32>,
    ) {
        if self.suppressed {
            self.suppressed = false;
            self.visible = false;
            self.signature = 0;
            self.painted_at = None;
            self.hover.reset();
            self.hide_tip();
        }
        self.layout(data, accounts, settings, locked_x, true);
    }

    /// 隐藏浮层时只计算命中与提示锚点，不绘制、不显示窗口。
    pub fn layout_hidden(
        &mut self,
        data: &[PlatformData],
        accounts: &[AccountData],
        settings: &TaskbarSettings,
        locked_x: &mut Option<i32>,
    ) {
        if !self.suppressed {
            return;
        }
        self.layout(data, accounts, settings, locked_x, false);
    }

    fn layout(
        &mut self,
        data: &[PlatformData],
        accounts: &[AccountData],
        settings: &TaskbarSettings,
        locked_x: &mut Option<i32>,
        render: bool,
    ) {
        if data.is_empty() && accounts.is_empty() {
            if render {
                self.hide_with("nodata");
            } else {
                self.set_anchor(None);
            }
            return;
        }
        unsafe {
            let Some(geometry) = geometry() else {
                self.geometry_streak = self.geometry_streak.saturating_add(1);
                // 任务栏布局短暂变化（展开托盘面板、Explorer 重排）时先保持原样，连续两轮失败才隐藏。
                if render && self.geometry_streak >= GEOMETRY_STREAK {
                    self.hide_with("geometry");
                } else if !render {
                    self.set_anchor(None);
                }
                return;
            };
            self.geometry_streak = 0;
            let mut cells = cells(data, settings);
            let dpi = geometry.dpi;
            // 账户块只在空白带剩余空间内排布：先缩短名称，再折叠成 +N，绝不压到系统按钮。
            if !accounts.is_empty()
                && let Some(measure) = GdiMeasure::new(settings)
            {
                let separator = Cell {
                    text: "│".into(),
                    band: None,
                    gap: i32::from(settings.gap_px.max(6)),
                    color: None,
                };
                let lead = if cells.is_empty() {
                    0
                } else {
                    measure.width(&separator.text) + scale(separator.gap, dpi)
                };
                let budget = (geometry.band.1 - geometry.band.0)
                    - 2 * scale(PAD_X, dpi)
                    - layout_width(&measure, &cells, dpi)
                    - lead;
                let blocks = fit_accounts(accounts, settings, dpi, &measure, budget);
                if !blocks.is_empty() {
                    if !cells.is_empty() {
                        cells.push(separator);
                    }
                    cells.extend(blocks);
                }
            }
            // 平台块被全部隐藏且账户块放不下时没有可画内容：隐藏浮层，避免留下纯背景空矩形。
            if cells.is_empty() {
                if render {
                    self.hide_with("nodata");
                } else {
                    self.set_anchor(None);
                }
                return;
            }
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
            if !render {
                // 隐藏态只借用当前基准位置估算锚点，不回写首次锁定位置，避免退出全屏后偏移。
                let mut local = *locked_x;
                match placement(&geometry, width, height, settings, &mut local) {
                    Some(rect) => self.set_anchor(Some(rect)),
                    None => self.set_anchor(None),
                }
                return;
            }
            let light = system_light_theme();
            let palette = palette(light, settings);
            let alpha = settings.alpha();
            // 每轮只做一次自检：确认上一帧在屏幕上真的有内容。
            let mut audited = false;
            for _ in 0..3 {
                let Some(rect) = placement(&geometry, width, height, settings, locked_x) else {
                    self.hide_with("place");
                    return;
                };
                self.set_anchor(Some(rect));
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


    /// 显示自绘悬停提示；普通态要求浮层可见，抑制态要求悬停状态机已通知。
    pub fn show_tip(&mut self, text: &str, settings: &TaskbarSettings) {
        unsafe {
            if self.tip.is_null() || text.is_empty() {
                return;
            }
            let anchor = if self.visible {
                let mut rect: RECT = zeroed();
                if GetWindowRect(self.hwnd, &mut rect) == 0 {
                    return;
                }
                rect
            } else if self.suppressed && self.hover.notified {
                match self.anchor {
                    Some(anchor) => anchor,
                    None => return,
                }
            } else {
                return;
            };
            if paint_tip(self.tip, text, settings, anchor).is_ok() {
                // 仅创建时带 WS_EX_TOPMOST 仍会随时间沉到普通窗口下面；每次显示都把提示
                // 重新提到 topmost 组顶。UpdateLayeredWindow 已设定位置与尺寸，这里不改位置；
                // SWP_NOACTIVATE 保证不抢焦点，提示窗类是 DefWindowProcW，不会触发 RELIFT。
                SetWindowPos(
                    self.tip,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    /// 提示窗可见且被普通应用窗口盖住时重新置顶；提示隐藏时只做一次 IsWindowVisible 廉价判断。
    /// 返回是否需要记录一条边沿日志（重新置顶确实执行且处于遮挡边沿）。
    pub fn relift_tip_if_covered(&mut self) -> bool {
        unsafe {
            if self.tip.is_null() || IsWindowVisible(self.tip) == 0 {
                self.tip_guard.reset();
                return false;
            }
            let covered = match first_above_within(self.tip, TIP_SCAN_LIMIT) {
                Some(above) => !system_ui_occluder(&window_class(above)),
                None => false,
            };
            let now = Instant::now();
            let Some(edge) = self.tip_guard.observe(covered, now) else {
                return false;
            };
            let raised = SetWindowPos(
                self.tip,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) != 0;
            raised && edge && self.tip_guard.claim_log(now)
        }
    }

    /// 关闭自绘悬停提示。
    pub fn hide_tip(&mut self) {
        unsafe {
            if !self.tip.is_null() && IsWindowVisible(self.tip) != 0 {
                ShowWindow(self.tip, SW_HIDE);
            }
        }
        self.tip_guard.reset();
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
        // 浮层隐藏时一并收起悬停提示并清空命中锚点，避免提示残留在桌面上。
        self.hide_tip();
        self.set_anchor(None);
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
        self.suppressed = false;
        self.anchor = None;
        self.hover.reset();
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
        // COLORREF 是 0x00BBGGRR；BGRA 像素按 0xAARRGGBB 存放，红蓝必须对调。
        let opaque = premultiply(0x0030_2010, 255);
        assert_eq!(opaque, 0xff10_2030);
        let half = premultiply(0x00ff_ffff, 128);
        assert_eq!((half >> 24) & 0xff, 128);
        assert_eq!(blend(0xffff_ffff, 0, 0), 0);
        assert_eq!(blend(0xffff_ffff, 0, 255), 0xffff_ffff);
    }

    #[test]
    fn details_show_reset_time_and_no_countdown() {
        let data = [platform(false, &[("5h", Some(40.0))])];
        let text = details(&data, &[]);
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

    fn hover_rect() -> RECT {
        RECT {
            left: 100,
            top: 1000,
            right: 300,
            bottom: 1032,
        }
    }

    fn hover_delay() -> Duration {
        Duration::from_millis(TIP_DELAY_MS as u64)
    }

    #[test]
    fn hover_hit_test_uses_half_open_rect() {
        let rect = hover_rect();
        assert!(hover_contains(&rect, 100, 1000));
        assert!(hover_contains(&rect, 299, 1031));
        assert!(!hover_contains(&rect, 99, 1000));
        assert!(!hover_contains(&rect, 100, 999));
        assert!(!hover_contains(&rect, 300, 1000));
        assert!(!hover_contains(&rect, 100, 1032));
    }

    #[test]
    fn suppressed_hover_waits_delay_and_notifies_once() {
        let mut hover = HoverState::default();
        let t0 = Instant::now();
        let delay = hover_delay();
        assert_eq!(hover.update(Some((10, 10)), t0), HoverSignal::None);
        assert_eq!(
            hover.update(Some((10, 10)), t0 + delay - Duration::from_millis(1)),
            HoverSignal::None
        );
        assert_eq!(
            hover.update(Some((10, 10)), t0 + delay),
            HoverSignal::Show
        );
        assert_eq!(
            hover.update(Some((10, 10)), t0 + delay + Duration::from_millis(500)),
            HoverSignal::None
        );
    }

    #[test]
    fn suppressed_hover_movement_restarts_delay() {
        let mut hover = HoverState::default();
        let t0 = Instant::now();
        let delay = hover_delay();
        let half = Duration::from_millis(300);
        assert_eq!(hover.update(Some((10, 10)), t0), HoverSignal::None);
        assert_eq!(hover.update(Some((11, 10)), t0 + half), HoverSignal::None);
        assert_eq!(
            hover.update(Some((11, 10)), t0 + delay - Duration::from_millis(1)),
            HoverSignal::None
        );
        assert_eq!(
            hover.update(Some((11, 10)), t0 + half + delay),
            HoverSignal::Show
        );
    }

    #[test]
    fn suppressed_hover_leave_hides_and_reentry_restarts() {
        let mut hover = HoverState::default();
        let t0 = Instant::now();
        let delay = hover_delay();
        assert_eq!(hover.update(Some((10, 10)), t0), HoverSignal::None);
        assert_eq!(
            hover.update(None, t0 + Duration::from_millis(100)),
            HoverSignal::None
        );
        assert_eq!(
            hover.update(Some((10, 10)), t0 + Duration::from_millis(200)),
            HoverSignal::None
        );
        let shown = t0 + Duration::from_millis(200) + delay;
        assert_eq!(hover.update(Some((10, 10)), shown), HoverSignal::Show);
        assert_eq!(
            hover.update(None, shown + Duration::from_millis(50)),
            HoverSignal::Hide
        );
        assert_eq!(
            hover.update(None, shown + Duration::from_millis(100)),
            HoverSignal::None
        );
        let reenter = shown + Duration::from_millis(200);
        assert_eq!(hover.update(Some((10, 10)), reenter), HoverSignal::None);
        assert_eq!(
            hover.update(Some((10, 10)), reenter + delay - Duration::from_millis(1)),
            HoverSignal::None
        );
        assert_eq!(
            hover.update(Some((10, 10)), reenter + delay),
            HoverSignal::Show
        );
    }

    #[test]
    fn suppress_hides_overlay_but_keeps_hover_anchor() {
        let anchor = hover_rect();
        let mut taskbar = Taskbar {
            hwnd: std::ptr::null_mut(),
            tip: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
            signature: 9,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: Some(Instant::now()),
            measured: Some(80),
            anchor: Some(anchor),
            suppressed: false,
            hover: HoverState::default(),
            tip_guard: TipGuard::default(),
        };
        taskbar.suppress();
        assert!(taskbar.is_suppressed());
        assert!(!taskbar.visible);
        assert_eq!(taskbar.signature, 0);
        assert!(taskbar.painted_at.is_none());
        let kept = taskbar.anchor.expect("隐藏浮层时必须保留提示锚点");
        assert_eq!(
            (kept.left, kept.top, kept.right, kept.bottom),
            (anchor.left, anchor.top, anchor.right, anchor.bottom)
        );
    }

    #[test]
    fn anchor_change_only_resets_hover_while_suppressed() {
        let anchor = hover_rect();
        let mut taskbar = Taskbar {
            hwnd: std::ptr::null_mut(),
            tip: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
            signature: 0,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: None,
            measured: None,
            anchor: Some(anchor),
            suppressed: false,
            hover: HoverState {
                point: Some((10, 10)),
                since: Some(Instant::now()),
                notified: true,
            },
            tip_guard: TipGuard::default(),
        };
        let moved = RECT {
            left: 110,
            ..anchor
        };
        taskbar.set_anchor(Some(moved));
        assert_eq!(taskbar.anchor.unwrap().left, 110);
        assert!(
            taskbar.hover.notified,
            "普通态矩形变化不应收起正在显示的提示"
        );
        taskbar.suppressed = true;
        let moved_again = RECT {
            left: 120,
            ..anchor
        };
        taskbar.set_anchor(Some(moved_again));
        assert_eq!(taskbar.anchor.unwrap().left, 120);
        assert!(
            !taskbar.hover.notified,
            "抑制态锚点变化必须重置悬停并收起提示"
        );
    }

    /// `invalidate` 必须把上一帧时间清空，下一次 `sync` 才会无条件重绘。
    #[test]
    fn invalidate_forces_next_repaint() {
        let mut taskbar = Taskbar {
            hwnd: std::ptr::null_mut(),
            tip: std::ptr::null_mut(),
            owner: std::ptr::null_mut(),
            signature: 0,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: Some(Instant::now()),
            measured: None,
            anchor: None,
            suppressed: false,
            hover: HoverState::default(),
            tip_guard: TipGuard::default(),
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
            owner: std::ptr::null_mut(),
            signature: 0,
            visible: true,
            hidden_streak: 0,
            geometry_streak: 0,
            painted_at: Some(Instant::now()),
            measured: None,
            anchor: None,
            suppressed: false,
            hover: HoverState::default(),
            tip_guard: TipGuard::default(),
        };
        assert!(!taskbar.needs_repaint());
        taskbar.painted_at = Some(Instant::now() - Duration::from_millis(500));
        assert!(taskbar.needs_repaint());
        taskbar.visible = false;
        assert!(!taskbar.needs_repaint());
    }
    fn account(name: &str, remaining: Option<f64>) -> AccountData {
        AccountData {
            name: name.into(),
            glyph: Glyph::Circle,
            color: None,
            remaining,
            weekly: Some(80.0),
            windows: vec![crate::provider::window_kind::FIVE_HOUR.into()],
            resets_at: Some(1_700_000_000),
            weekly_resets_at: Some(1_700_600_000),
            updated_at: Some(1_699_999_000),
            status: "监控中".into(),
        }
    }

    /// 每个字符固定宽度：测试用它精确控制可用预算，不依赖真实字体。
    struct Fixed(i32);
    impl Measure for Fixed {
        fn width(&self, text: &str) -> i32 {
            text.chars().count() as i32 * self.0
        }
    }

    fn texts(cells: &[Cell]) -> Vec<&str> {
        cells.iter().map(|cell| cell.text.as_str()).collect()
    }

    #[test]
    fn account_block_shows_glyph_name_and_five_hour() {
        let cells = fit_accounts(
            &[account("工作", Some(97.0))],
            &TaskbarSettings::default(),
            96,
            &Fixed(10),
            1000,
        );
        assert_eq!(texts(&cells), ["○", "工作", "5h 97%"]);
    }

    #[test]
    fn compact_account_block_drops_the_name() {
        let settings = TaskbarSettings {
            compact: true,
            ..Default::default()
        };
        let cells = fit_accounts(&[account("工作", Some(97.0))], &settings, 96, &Fixed(10), 1000);
        assert_eq!(texts(&cells), ["○", "97%"]);
    }

    #[test]
    fn unknown_account_quota_is_never_zero_or_hundred() {
        let cells = fit_accounts(
            &[account("工作", None)],
            &TaskbarSettings::default(),
            96,
            &Fixed(10),
            1000,
        );
        assert_eq!(texts(&cells)[2], "5h --");
        assert_eq!(cells[2].band, Some(Band::Unknown));
    }

    #[test]
    fn account_block_renders_each_selected_window() {
        let mut data = account("工作", Some(97.0));
        data.windows = vec![
            crate::provider::window_kind::FIVE_HOUR.into(),
            crate::provider::window_kind::WEEKLY.into(),
        ];
        let cells = fit_accounts(&[data], &TaskbarSettings::default(), 96, &Fixed(10), 1000);
        assert_eq!(texts(&cells), ["○", "工作", "5h 97%", "周 80%"]);
        assert_eq!(cells[3].band, Some(Band::Good));
    }

    #[test]
    fn account_block_without_selection_shows_icon_and_name_only() {
        let mut data = account("工作", Some(97.0));
        data.windows = vec![];
        let cells = fit_accounts(&[data], &TaskbarSettings::default(), 96, &Fixed(10), 1000);
        assert_eq!(texts(&cells), ["○", "工作"]);
        // 零选时简洁模式同样保留名称：没有数值可显示，只剩图标无法区分账户。
        let mut compact = account("工作", Some(97.0));
        compact.windows = vec![];
        let cells = fit_accounts(
            &[compact],
            &TaskbarSettings {
                compact: true,
                ..Default::default()
            },
            96,
            &Fixed(10),
            1000,
        );
        assert_eq!(texts(&cells), ["○", "工作"]);
    }

    #[test]
    fn compact_account_block_with_selection_omits_name() {
        // 有选中窗口时简洁模式仍只显示数值，避免把名称带回来破坏简洁语义。
        let cells = fit_accounts(
            &[account("工作", Some(97.0))],
            &TaskbarSettings {
                compact: true,
                ..Default::default()
            },
            96,
            &Fixed(10),
            1000,
        );
        assert_eq!(texts(&cells), ["○", "97%"]);
    }

    #[test]
    fn account_color_applies_to_glyph_and_name_only() {
        let mut data = account("工作", Some(12.0));
        data.color = Some(0x112233);
        let cells = fit_accounts(&[data], &TaskbarSettings::default(), 96, &Fixed(10), 1000);
        assert_eq!(cells[0].color, Some(0x0033_2211));
        assert_eq!(cells[1].color, Some(0x0033_2211));
        // 数值仍按额度分级着色，账户颜色不覆盖它。
        assert_eq!(cells[2].color, None);
        assert_eq!(cells[2].band, Some(Band::Low));
    }

    #[test]
    fn names_are_shortened_before_any_account_is_folded() {
        let accounts = [
            account("很长很长的账户名称", Some(97.0)),
            account("另一个账户名称", Some(50.0)),
        ];
        // 全名总宽 338，预算 300：必须先缩短名称，且不允许出现 +N。
        let cells = fit_accounts(&accounts, &TaskbarSettings::default(), 96, &Fixed(10), 300);
        assert!(!texts(&cells).iter().any(|text| text.starts_with('+')));
        assert_eq!(texts(&cells)[1], "很长很长的…");
        assert_eq!(texts(&cells)[5], "另一个账户…");
    }

    #[test]
    fn overflowing_accounts_fold_into_plus_n() {
        let accounts = [
            account("很长很长的账户名称", Some(97.0)),
            account("另一个账户名称", Some(50.0)),
            account("第三个账户", Some(30.0)),
        ];
        // 预算 200：名称缩到最短仍放不下，必须从尾部折叠完整账户块。
        let cells = fit_accounts(&accounts, &TaskbarSettings::default(), 96, &Fixed(10), 200);
        let texts = texts(&cells);
        assert_eq!(texts[0], "○");
        assert_eq!(texts.last().copied(), Some("+2"));
        assert!(!texts.contains(&"5h 30%"));
    }

    #[test]
    fn accounts_that_cannot_fit_at_all_are_dropped() {
        let accounts = [account("工作", Some(97.0)), account("备用", Some(50.0))];
        let cells = fit_accounts(&accounts, &TaskbarSettings::default(), 96, &Fixed(10), 10);
        assert!(cells.is_empty());
    }

    #[test]
    fn empty_account_list_produces_no_cells() {
        let cells = fit_accounts(&[], &TaskbarSettings::default(), 96, &Fixed(10), 1000);
        assert!(cells.is_empty());
    }

    #[test]
    fn account_details_show_weekly_reset_updated_and_status() {
        let text = details(&[], &[account("工作", Some(97.0))]);
        assert!(text.contains("工作 · 监控中"));
        assert!(text.contains("5h 剩余 97%"));
        assert!(text.contains("周 剩余 80%"));
        assert!(text.contains("恢复"));
        assert!(text.contains("最后更新"));
    }

    #[test]
    fn account_details_mark_unknown_quota_without_inventing_numbers() {
        let mut data = account("工作", None);
        data.weekly = None;
        let text = details(&[], &[data]);
        assert!(text.contains("5h 剩余 --"));
        assert!(text.contains("原因未知"));
        assert!(!text.contains('%'));
    }

    #[test]
    fn system_ui_occluders_are_not_fought() {
        // 开始菜单/任务栏弹出层/菜单/提示等系统 UI 本应盖住提示，不应触发重新置顶。
        for class in [
            "Windows.UI.Core.CoreWindow",
            "XamlExplorerHostIslandWindow",
            "TopLevelWindowForOverflowXamlIsland",
            "NotifyIconOverflowWindow",
            "TaskListThumbnailWnd",
            "#32768",
            "tooltips_class32",
            "MultitaskingViewFrame",
        ] {
            assert!(system_ui_occluder(class), "{class} 应按系统 UI 忽略");
        }
        // 普通应用窗口以及基座任务栏（提示设计上位于其上方）应触发重新置顶。
        for class in [
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
            "Chrome_WidgetWin_1",
            "WindowsForms10.Window.8.app.0.141b42a_r6_ad1",
            "ApplicationFrameWindow",
            "",
        ] {
            assert!(!system_ui_occluder(class), "{class} 不应按系统 UI 忽略");
        }
    }

    #[test]
    fn tip_guard_throttles_relift_and_limits_logs() {
        let t0 = Instant::now();
        let mut guard = TipGuard::default();
        // 未被遮挡不动作；首次遮挡立即置顶并记日志，后续 100ms 一轮不重复调用。
        assert_eq!(guard.observe(false, t0), None);
        assert_eq!(guard.observe(true, t0), Some(true));
        assert!(guard.claim_log(t0));
        assert_eq!(guard.observe(true, t0 + Duration::from_millis(100)), None);
        assert_eq!(
            guard.observe(true, t0 + TIP_RELIFT_INTERVAL - Duration::from_millis(1)),
            None
        );
        // 持续遮挡超过节流间隔允许再次置顶，但不是边沿，不记日志。
        assert_eq!(guard.observe(true, t0 + TIP_RELIFT_INTERVAL), Some(false));
        // 遮挡消失后再次遮挡形成边沿，但日志限频时间窗内不再记录。
        assert_eq!(guard.observe(false, t0 + Duration::from_millis(1500)), None);
        assert_eq!(guard.observe(true, t0 + Duration::from_millis(2100)), Some(true));
        assert!(!guard.claim_log(t0 + Duration::from_millis(2100)));
        // 隐藏提示会复位整个状态，重新显示视为新周期，边沿日志可再次记录。
        guard.reset();
        assert_eq!(guard.observe(true, t0 + Duration::from_secs(5)), Some(true));
        assert!(guard.claim_log(t0 + Duration::from_secs(5)));
        // 同一显示周期内再次形成遮挡边沿，仍受固定时间窗限频。
        assert_eq!(guard.observe(false, t0 + Duration::from_millis(5500)), None);
        assert_eq!(guard.observe(true, t0 + Duration::from_millis(6500)), Some(true));
        assert!(!guard.claim_log(t0 + Duration::from_millis(6500)));
        // 超过日志限频时间窗后，同一周期内可以再记录一条。
        let later = t0 + Duration::from_secs(5) + TIP_RELIFT_LOG_INTERVAL + Duration::from_millis(100);
        assert_eq!(guard.observe(false, later - Duration::from_millis(100)), None);
        assert_eq!(guard.observe(true, later), Some(true));
        assert!(guard.claim_log(later));
    }

    /// 纯背景位图；调用方再把"有内容"的列涂掉。
    fn canvas(width: usize, height: usize, background: u32) -> Vec<u32> {
        vec![background; width * height]
    }

    #[test]
    fn pixel_scan_finds_the_longest_free_run() {
        let (width, height) = (40usize, 8usize);
        let background = 0x00ff_ffff;
        let mut pixels = canvas(width, height, background);
        for row in 0..height {
            for column in 10..14 {
                pixels[row * width + column] = 0x0000_0000;
            }
        }
        let (color, hits) = dominant_color(&pixels, width, 2, 6).unwrap();
        assert_eq!(color, background);
        assert!(hits * 2 >= ((6 - 2) * width) as u32);
        // 在 [8, 30) 内：按钮右侧的 14..30 是最长空白段。
        assert_eq!(
            longest_free_run(&pixels, width, 2, 6, 8, 30, background, 12),
            Some((14, 30))
        );
    }

    #[test]
    fn pixel_scan_tolerates_antialiasing_but_not_content() {
        let (width, height) = (10usize, 4usize);
        let background = 0x00ff_ffff;
        let mut pixels = canvas(width, height, background);
        // 轻微色差（抗锯齿边缘）仍算空白。
        pixels[2 * width + 3] = 0x00ff_f8f8;
        // 明显内容算占用。
        pixels[2 * width + 7] = 0x0000_00ff;
        assert_eq!(
            longest_free_run(&pixels, width, 1, 3, 0, 10, background, 12),
            Some((0, 7))
        );
    }

    #[test]
    fn measurement_failure_never_looks_like_free_space() {
        struct Broken;
        impl Measure for Broken {
            fn width(&self, _text: &str) -> i32 {
                i32::MAX / 4
            }
        }
        let cells: Vec<Cell> = (0..5)
            .map(|index| Cell {
                text: format!("c{index}"),
                band: None,
                gap: 4,
                color: None,
            })
            .collect();
        // 五个哨兵宽度相加超过 i32 范围，必须饱和而不是回绕成负数。
        assert_eq!(layout_width(&Broken, &cells, 96), i32::MAX);
    }
}
