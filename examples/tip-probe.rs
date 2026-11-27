//! 只读诊断探针：验证 tooltip（TTF_SUBCLASS）在分层窗口上的注册与显示行为。
//! 不进入交付物，仅用于定位 P5-V 发现的悬停提示缺陷与崩溃路径。
use std::mem::zeroed;
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::*,
        WindowsAndMessaging::*,
    },
};

unsafe fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

unsafe fn window(class: &str, layered: bool) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let name = wide(class);
        let title = wide(class);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(procedure);
        wc.hInstance = instance;
        wc.lpszClassName = name.as_ptr();
        RegisterClassW(&wc);
        let ex = if layered { WS_EX_LAYERED } else { 0 } | WS_EX_TOOLWINDOW;
        CreateWindowExW(
            ex,
            name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            100,
            100,
            200,
            40,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    }
}

unsafe fn tooltip(owner: HWND) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            std::ptr::null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            owner,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    }
}

unsafe fn add(tip: HWND, target: HWND, flags: u32) -> (isize, i32) {
    unsafe {
        let text = wide("probe");
        let mut tool: TTTOOLINFOW = zeroed();
        tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        tool.uFlags = flags;
        tool.hwnd = target;
        tool.uId = 1;
        tool.lpszText = text.as_ptr() as *mut u16;
        let added = SendMessageW(tip, TTM_ADDTOOLW, 0, &mut tool as *mut _ as isize);
        let count = SendMessageW(tip, TTM_GETTOOLCOUNT, 0, 0) as i32;
        (added, count)
    }
}

fn main() {
    unsafe {
        let mut icc: INITCOMMONCONTROLSEX = zeroed();
        icc.dwSize = std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32;
        icc.dwICC = ICC_WIN95_CLASSES;
        let init = InitCommonControlsEx(&icc);
        println!("InitCommonControlsEx={init} size_of_TTTOOLINFOW={} TTM_ADDTOOLW=0x{TTM_ADDTOOLW:X} TTM_GETTOOLCOUNT=0x{TTM_GETTOOLCOUNT:X} TTF_SUBCLASS=0x{TTF_SUBCLASS:X} TTF_TRANSPARENT=0x{TTF_TRANSPARENT:X}", std::mem::size_of::<TTTOOLINFOW>());
        let mut n = 0usize;
        while *TOOLTIPS_CLASSW.add(n) != 0 {
            n += 1;
        }
        println!(
            "class={:?}",
            String::from_utf16_lossy(std::slice::from_raw_parts(TOOLTIPS_CLASSW, n))
        );

        let plain = window("Probe.Plain", false);
        let layered = window("Probe.Layered", true);
        println!("plain={plain:p} layered={layered:p}");

        for (name, owner, target, flags) in [
            ("plain  owner=NULL subclass", std::ptr::null_mut(), plain, TTF_SUBCLASS | TTF_TRANSPARENT),
            ("layered owner=NULL subclass", std::ptr::null_mut(), layered, TTF_SUBCLASS | TTF_TRANSPARENT),
            ("layered owner=layered subclass", layered, layered, TTF_SUBCLASS | TTF_TRANSPARENT),
            ("layered owner=layered plain", layered, layered, TTF_TRANSPARENT),
        ] {
            let tip = tooltip(owner);
            if tip.is_null() {
                println!("{name}: tip=NULL err={}", GetLastError());
                continue;
            }
            let (added, count) = add(tip, target, flags);
            println!("{name}: add={added} count={count} err={}", GetLastError());
            DestroyWindow(tip);
        }

        // 单独测试「注册成功后投递 WM_MOUSEMOVE」是否崩溃。
        let tip = tooltip(layered);
        let (added, count) = add(tip, layered, TTF_SUBCLASS | TTF_TRANSPARENT);
        println!("crash-case: add={added} count={count}");
        ShowWindow(layered, SW_SHOWNOACTIVATE);
        PostMessageW(layered, WM_MOUSEMOVE, 0, (10 | (10 << 16)) as isize);
        let mut msg: MSG = zeroed();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        println!("crash-case survived");

        DestroyWindow(tip);
        DestroyWindow(layered);
        DestroyWindow(plain);
    }
}
