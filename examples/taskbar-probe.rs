//! P5-A 最小窗口定位验证探针（只读，不进入交付物，可随时删除）。
//!
//! 验证三件事：
//! 1. 本机任务栏窗口结构与「中间空白带」；
//! 2. 独立置顶 layered 窗口能否稳定绘制在任务栏之上（`WindowFromPoint` + 屏幕取色）；
//! 3. 半透明背景 + 抗锯齿文字的正确 alpha 合成（GDI `DrawTextW` 会清零 alpha 通道）。
//!
//! 用法：`cargo run --release --example taskbar-probe -- [--hold-ms 4000] [--alpha 160] [--no-window]`

use std::{mem::zeroed, ptr::null, ptr::null_mut, time::Duration};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::*,
    UI::WindowsAndMessaging::*,
};

const CLASS: &str = "CodexTaskbar.Probe.Window";
const WIDTH_LOGICAL: i32 = 240;
/// 探针背景色（BGR 分量），与深色任务栏底色差异明显，便于取色判定。
const BACKGROUND: (u32, u32, u32) = (255, 0, 0);
/// 探针文字色（BGR 分量）。
const TEXT: (u32, u32, u32) = (240, 240, 240);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

unsafe fn class_of(hwnd: HWND) -> String {
    unsafe {
        let mut buffer = [0u16; 256];
        let len = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..len.max(0) as usize])
    }
}

unsafe fn rect_of(hwnd: HWND) -> RECT {
    unsafe {
        let mut rect: RECT = zeroed();
        GetWindowRect(hwnd, &mut rect);
        rect
    }
}

fn intersects(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

/// 任务栏几何：外框、可用空白带与 DPI。
struct Geometry {
    taskbar: RECT,
    band: (i32, i32),
    dpi: u32,
    horizontal: bool,
}

unsafe fn geometry(taskbar: HWND) -> Option<Geometry> {
    unsafe {
        let rect = rect_of(taskbar);
        if rect.right <= rect.left || rect.bottom <= rect.top {
            println!("[fail] 任务栏矩形无效");
            return None;
        }
        let horizontal = rect.right - rect.left >= rect.bottom - rect.top;
        let monitor = MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST);
        let mut dpi = GetDpiForWindow(taskbar).max(96);
        let mut x = 0;
        let mut y = 0;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) >= 0 {
            dpi = x.max(96);
        }
        // 左禁区取开始/搜索/应用区右缘，右禁区取通知区左缘。
        let mut left = rect.left;
        let mut right = rect.right;
        let mut child = GetWindow(taskbar, GW_CHILD);
        while !child.is_null() {
            let class = class_of(child);
            let child_rect = rect_of(child);
            let visible = IsWindowVisible(child) != 0;
            let occupied = child_rect.right > child_rect.left;
            println!(
                "  child {class:<48} rect=({},{})-({},{}) visible={visible}",
                child_rect.left, child_rect.top, child_rect.right, child_rect.bottom
            );
            if occupied && visible {
                if matches!(
                    class.as_str(),
                    "ReBarWindow32" | "Start" | "TrayDummySearchControl"
                ) {
                    left = left.max(child_rect.right);
                } else if class == "TrayNotifyWnd" {
                    right = right.min(child_rect.left);
                }
                // 嵌套一层（Win10 布局里 ReBar 位于子窗口内部）。
                let mut inner = GetWindow(child, GW_CHILD);
                while !inner.is_null() {
                    let inner_class = class_of(inner);
                    let inner_rect = rect_of(inner);
                    if IsWindowVisible(inner) != 0 && inner_rect.right > inner_rect.left {
                        println!(
                            "    inner {inner_class:<44} rect=({},{})-({},{})",
                            inner_rect.left, inner_rect.top, inner_rect.right, inner_rect.bottom
                        );
                        if matches!(inner_class.as_str(), "ReBarWindow32" | "MSTaskSwWClass") {
                            left = left.max(inner_rect.right);
                        } else if inner_class == "TrayNotifyWnd" {
                            right = right.min(inner_rect.left);
                        }
                    }
                    inner = GetWindow(inner, GW_HWNDNEXT);
                }
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        println!(
            "[band] 可用空白带 x={left}..{right} (宽 {}), dpi={dpi}",
            right - left
        );
        if right - left <= 0 {
            return None;
        }
        Some(Geometry {
            taskbar: rect,
            band: (left, right),
            dpi,
            horizontal,
        })
    }
}

/// 居中候选矩形（含内边距与水平偏移）。
fn target(geo: &Geometry, offset: i32) -> RECT {
    let height = geo.taskbar.bottom - geo.taskbar.top;
    let width = scale(WIDTH_LOGICAL, geo.dpi).min(geo.band.1 - geo.band.0);
    let pad = scale(2, geo.dpi).max(1);
    let center = (geo.band.0 + geo.band.1) / 2 + offset;
    let left = (center - width / 2).clamp(geo.band.0, geo.band.1 - width);
    RECT {
        left,
        top: geo.taskbar.top + pad,
        right: left + width,
        bottom: geo.taskbar.top + height - pad,
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// 先在不透明 DIB 上绘制文字得到覆盖率，再按预乘 alpha 公式合成为半透明背景。
unsafe fn paint(hwnd: HWND, rect: &RECT, background_alpha: u8) -> bool {
    unsafe {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return false;
        }
        let screen = CreateCompatibleDC(null_mut());
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(screen);
            return false;
        }
        let previous = SelectObject(screen, bitmap);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (width * height) as usize);
        // 黑底白字：绘制后 R 通道即文字覆盖率（0..255）。
        for pixel in pixels.iter_mut() {
            *pixel = 0;
        }
        let font = CreateFontW(
            -((height - 4).max(10)),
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
            5,
            0,
            wide("Microsoft YaHei UI").as_ptr(),
        );
        let old_font = SelectObject(screen, font);
        SetBkMode(screen, TRANSPARENT as i32);
        SetTextColor(screen, 0x00ff_ffff);
        let mut area = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let text = wide("98% 78% | 67% 60%");
        DrawTextW(
            screen,
            text.as_ptr(),
            text.len() as i32 - 1,
            &mut area,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
        SelectObject(screen, old_font);
        DeleteObject(font);

        // 预乘 alpha 合成：文字不透明、背景按设置半透明。
        let background_alpha = background_alpha as u32;
        let mut lit = 0;
        for pixel in pixels.iter_mut() {
            let coverage = (*pixel >> 16) & 0xff;
            let out_alpha = coverage + background_alpha * (255 - coverage) / 255;
            let blend = |text: u32, background: u32| {
                (text * coverage + background * background_alpha * (255 - coverage) / 255) / 255
            };
            let (b, g, r) = (
                blend(TEXT.0, BACKGROUND.0),
                blend(TEXT.1, BACKGROUND.1),
                blend(TEXT.2, BACKGROUND.2),
            );
            if coverage > 0 {
                lit += 1;
            }
            *pixel = (out_alpha << 24) | (r << 16) | (g << 8) | b;
        }
        println!(
            "[dib] alpha={background_alpha} corner=0x{:08X} center=0x{:08X} text_pixels={lit}",
            pixels[0],
            pixels[((height / 2) * width + width / 2) as usize]
        );

        let destination = POINT {
            x: rect.left,
            y: rect.top,
        };
        let size = SIZE {
            cx: width,
            cy: height,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let ok = UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &destination,
            &size,
            screen,
            &source,
            0,
            &blend,
            ULW_ALPHA,
        ) != 0;
        SelectObject(screen, previous);
        DeleteObject(bitmap);
        DeleteDC(screen);
        ok
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |name: &str| -> Option<u64> {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse::<u64>().ok())
    };
    let hold = value("--hold-ms").unwrap_or(4000);
    let alpha = value("--alpha").unwrap_or(160).min(255) as u8;
    let draw = !args.iter().any(|a| a == "--no-window");

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let taskbar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if taskbar.is_null() {
            println!("[fail] 找不到 Shell_TrayWnd");
            std::process::exit(2);
        }
        let rect = rect_of(taskbar);
        println!(
            "[taskbar] hwnd=0x{:X} rect=({},{})-({},{})",
            taskbar as usize, rect.left, rect.top, rect.right, rect.bottom
        );
        let Some(geo) = geometry(taskbar) else {
            println!("[fail] 无法识别任务栏结构");
            std::process::exit(3);
        };
        if !geo.horizontal {
            println!("[fail] 竖排任务栏，设计上回退托盘");
            std::process::exit(4);
        }
        let candidate = target(&geo, 0);
        println!(
            "[target] rect=({},{})-({},{}) 尺寸 {}x{} 落在任务栏内={}",
            candidate.left,
            candidate.top,
            candidate.right,
            candidate.bottom,
            candidate.right - candidate.left,
            candidate.bottom - candidate.top,
            intersects(&candidate, &geo.taskbar)
        );
        if !draw {
            println!("[skip] --no-window，不创建窗口");
            return;
        }

        let instance = GetModuleHandleW(null());
        let class = wide(CLASS);
        let mut window_class: WNDCLASSW = zeroed();
        window_class.lpfnWndProc = Some(procedure);
        window_class.hInstance = instance;
        window_class.lpszClassName = class.as_ptr();
        if RegisterClassW(&window_class) == 0 {
            println!("[fail] 类注册失败");
            std::process::exit(5);
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.as_ptr(),
            wide("Codex Taskbar Probe").as_ptr(),
            WS_POPUP,
            candidate.left,
            candidate.top,
            candidate.right - candidate.left,
            candidate.bottom - candidate.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            println!("[fail] 窗口创建失败");
            std::process::exit(6);
        }
        let bg = POINT {
            x: candidate.left + 4,
            y: (candidate.top + candidate.bottom) / 2,
        };
        let center = POINT {
            x: (candidate.left + candidate.right) / 2,
            y: (candidate.top + candidate.bottom) / 2,
        };
        let sample = |point: POINT| {
            let screen = GetDC(null_mut());
            let pixel = GetPixel(screen, point.x, point.y);
            ReleaseDC(null_mut(), screen);
            pixel
        };
        let baseline = (sample(bg), sample(center));
        println!(
            "[baseline] 显示前 bg=0x{:06X} center=0x{:06X}",
            baseline.0, baseline.1
        );
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            candidate.left,
            candidate.top,
            candidate.right - candidate.left,
            candidate.bottom - candidate.top,
            SWP_NOACTIVATE,
        );
        if !paint(hwnd, &candidate, alpha) {
            println!("[fail] UpdateLayeredWindow 失败");
            DestroyWindow(hwnd);
            std::process::exit(7);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        println!("[show] 窗口已显示，保持 {hold} ms");

        let deadline = std::time::Instant::now() + Duration::from_millis(hold);
        let mut covered = 0;
        let mut hits = 0;
        let mut samples = 0;
        while std::time::Instant::now() < deadline {
            let mut message: MSG = zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let under = WindowFromPoint(center);
            let pixel = sample(bg);
            samples += 1;
            // 半透明背景下不是纯色，改用「与显示前不同」判定覆盖。
            if pixel != baseline.0 {
                covered += 1;
            }
            if under == hwnd {
                hits += 1;
            }
            if samples == 1 {
                let text_pixel = sample(center);
                println!(
                    "[probe] bg=0x{pixel:06X} center=0x{text_pixel:06X} under=0x{:X} (self=0x{:X}, class={})",
                    under as usize,
                    hwnd as usize,
                    class_of(under)
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        println!(
            "[result] 采样 {samples} 次：背景被覆盖 {covered} 次，WindowFromPoint 命中自身 {hits} 次"
        );
        println!(
            "[verdict] {}",
            if covered == samples && hits == samples && samples > 0 {
                "ALPHA_OK：半透明浮层可见且可命中，位于任务栏之上"
            } else if covered == 0 {
                "OCCLUDED：浮层被任务栏或其他窗口遮挡"
            } else {
                "PARTIAL：部分采样不一致，需进一步分析"
            }
        );
        DestroyWindow(hwnd);
    }
}
