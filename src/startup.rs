use crate::tray::wide;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
    System::{Registry::*, Threading::CreateMutexW},
};
const PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "CodexTaskbar";
pub fn enabled() -> bool {
    read(PATH, NAME).is_some()
}
fn read(path: &str, name: &str) -> Option<String> {
    unsafe {
        let mut buffer = [0u16; 16384];
        let mut size = (buffer.len() * 2) as u32;
        if RegGetValueW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr() as _,
            &mut size,
        ) != 0
        {
            return None;
        }
        let end = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
}
fn write(path: &str, name: &str, value: Option<&str>) -> Result<(), String> {
    unsafe {
        let mut key = null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        ) != 0
        {
            return Err("无法打开开机启动配置".into());
        }
        let result = if let Some(value) = value {
            let bytes = wide(value);
            RegSetValueExW(
                key,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                bytes.as_ptr() as _,
                (bytes.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, wide(name).as_ptr())
        };
        RegCloseKey(key);
        if result == 0 || (value.is_none() && result == 2) {
            Ok(())
        } else {
            Err("无法修改开机启动配置".into())
        }
    }
}
pub fn set(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|_| "程序路径不可用")?;
    write(
        PATH,
        NAME,
        if enabled {
            Some(format!("\"{}\"", exe.display()))
        } else {
            None
        }
        .as_deref(),
    )
}
pub fn repair() -> Result<(), String> {
    if let Some(value) = read(PATH, NAME) {
        let exe = std::env::current_exe().map_err(|_| "程序路径不可用")?;
        if value != format!("\"{}\"", exe.display()) {
            set(true)?;
        }
    }
    Ok(())
}
pub struct Instance(windows_sys::Win32::Foundation::HANDLE);
impl Instance {
    pub fn acquire() -> Result<Option<Self>, String> {
        unsafe {
            #[cfg(not(test))]
            let name = "Local\\CodexTaskbar.SingleInstance";
            #[cfg(test)]
            let test_name = format!("Local\\CodexTaskbar.Test.{}", std::process::id());
            #[cfg(test)]
            let name = test_name.as_str();
            let handle = CreateMutexW(null(), 0, wide(name).as_ptr());
            if handle.is_null() {
                return Err("单实例锁创建失败".into());
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                Ok(None)
            } else {
                Ok(Some(Self(handle)))
            }
        }
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoted_startup_path_round_trips_without_real_startup() {
        let name = format!("Test{}", std::process::id());
        let path = "Software\\CodexTaskbarTests";
        let value = "\"C:\\目录 空格\\codex-taskbar.exe\"";
        write(path, &name, Some(value)).unwrap();
        assert_eq!(read(path, &name).as_deref(), Some(value));
        write(path, &name, None).unwrap();
        assert!(read(path, &name).is_none());
        unsafe {
            RegDeleteKeyW(HKEY_CURRENT_USER, wide(path).as_ptr());
        }
    }
    #[test]
    fn only_one_instance() {
        let first = Instance::acquire().unwrap();
        assert!(first.is_some());
        assert!(Instance::acquire().unwrap().is_none());
    }
}
