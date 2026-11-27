use crate::{tray::wide, usage::Snapshot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, io::Write, path::PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub notifications: bool,
    /// OpenCode Go 平台开关；默认关闭，保持既有行为。
    pub opencode_enabled: bool,
    /// 主图标平台 id；空字符串等价于 "codex"。
    pub main_platform: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Cache {
    pub snapshot: Snapshot,
    pub account_key: String,
}
impl Cache {
    pub fn valid(&self, now: u64) -> bool {
        self.snapshot.fetched_at <= now
            && self.account_key.len() == 16
            && self.account_key.bytes().all(|b| b.is_ascii_hexdigit())
            && self.snapshot.reset_details.len() <= 128
            && [&self.snapshot.five_hour, &self.snapshot.weekly]
                .into_iter()
                .flatten()
                .all(|w| w.remaining.is_finite() && (0.0..=100.0).contains(&w.remaining))
    }
}
pub fn directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("CodexTaskbar"))
}
pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    let path = directory()?.join(name);
    if fs::metadata(&path).ok()?.len() > 32768 {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
pub fn save<T: Serialize>(name: &str, value: &T) -> Result<(), String> {
    let dir = directory().ok_or("本地数据目录不可用")?;
    fs::create_dir_all(&dir).map_err(|_| "无法创建本地数据目录")?;
    let path = dir.join(name);
    let temp = path.with_extension("tmp");
    let bytes = serde_json::to_vec(value).map_err(|_| "无法编码本地数据")?;
    fs::write(&temp, bytes).map_err(|_| "无法写入本地数据")?;
    let source = wide(&temp.to_string_lossy());
    let target = wide(&path.to_string_lossy());
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            target.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err("无法替换本地数据".into());
    }
    Ok(())
}
pub fn log(event: &str) {
    let Some(dir) = directory() else {
        return;
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("log.txt");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024 - 512) {
        let _ = fs::write(&path, []);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {}", crate::codex::now(), event);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_values_and_clock_must_be_valid() {
        let snapshot=crate::usage::parse(&serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":10}}}),100).unwrap();
        let mut cache = Cache {
            snapshot,
            account_key: "0123456789abcdef".into(),
        };
        assert!(cache.valid(100));
        assert!(!cache.valid(99));
        cache.snapshot.five_hour.as_mut().unwrap().remaining = 101.0;
        assert!(!cache.valid(100));
    }
}
