#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod account_ui;
mod codex;
mod diagnostics;
mod http;
mod icon;
mod managed;
mod opencode;
mod provider;
mod startup;
mod storage;
mod taskbar;
mod tray;
mod usage;
mod worker;

#[cfg(test)]
mod accounts_tests;

fn main() {
    if std::env::args().any(|a| a == "--probe") {
        match codex::Server::start().and_then(|mut s| s.read()) {
            Ok(output) => println!(
                "{}",
                serde_json::to_string_pretty(&usage::Snapshot::from(&output.snapshot)).unwrap()
            ),
            Err(error) => {
                eprintln!("{}", error.message);
                std::process::exit(1);
            }
        }
    } else {
        let instance = match startup::Instance::acquire() {
            Ok(Some(i)) => i,
            Ok(None) => return,
            Err(e) => {
                fatal(&e);
            }
        };
        // 隔离测试构建可显式跳过启动项修复，避免候选构建改写真实开机启动项；默认行为不变。
        if std::env::var_os("CODEX_TASKBAR_SKIP_STARTUP_REPAIR").is_none()
            && let Err(e) = startup::repair()
        {
            storage::log(&e);
        }
        if let Some(dir) = storage::directory()
            && let Some(warning) = accounts::AccountStore::new(&dir).startup_warning()
        {
            storage::log(warning);
        }
        if let Err(error) = tray::run(std::env::args().any(|a| a == "--tray-smoke")) {
            fatal(&error);
        }
        drop(instance);
    }
}
fn fatal(error: &str) -> ! {
    storage::log(error);
    if std::env::args().len() == 1 {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                tray::wide(error).as_ptr(),
                tray::wide("Codex Taskbar").as_ptr(),
                0x10,
            );
        }
    } else {
        eprintln!("{error}");
    }
    std::process::exit(1)
}
