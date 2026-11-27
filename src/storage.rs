use crate::{tray::wide, usage::Snapshot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, fs, io::Write, path::PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub notifications: bool,
    /// OpenCode Go 平台开关；默认关闭，保持既有行为。
    pub opencode_enabled: bool,
    /// 图标每行显示的窗口：键为平台 id，值为窗口 kind；缺省时按平台默认窗口显示。
    pub icon_windows: BTreeMap<String, String>,
    /// 任务栏浮层设置。
    pub taskbar: TaskbarSettings,
}
/// 任务栏浮层设置。字段都有默认值，旧 `settings.json` 缺该键时保持原有托盘行为。
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskbarSettings {
    /// 显示模式：`tray`（默认）、`taskbar`、`both`。
    pub mode: String,
    /// 水平锚点：`left`、`center`（默认）、`right`。
    pub anchor: String,
    /// 逻辑像素水平偏移，可为负。
    pub offset_px: i32,
    /// 字号档位（逻辑像素）：10、12、14、16。
    pub font_size: u8,
    /// 是否按额度分级着色；关闭后使用统一文字颜色。
    pub colors: bool,
    /// 统一文字颜色：`auto`（跟随主题）或 `#RRGGBB`。
    pub text_color: String,
    /// 背景不透明度 0..=200；0 表示只保留文字。
    pub background_alpha: u8,
    /// 平台之间的间距（逻辑像素）。
    pub gap_px: u8,
    /// 简洁模式：只显示数值，不显示周期标签。
    pub compact: bool,
    /// 悬停详情用倒计时代替恢复时刻。
    pub countdown: bool,
    /// 平台显示顺序；空数组表示按启用顺序。
    pub order: Vec<String>,
    /// 不在任务栏显示的平台。
    pub hidden: Vec<String>,
}
impl Default for TaskbarSettings {
    fn default() -> Self {
        Self {
            mode: "tray".into(),
            anchor: "center".into(),
            offset_px: 0,
            font_size: 12,
            colors: true,
            text_color: "auto".into(),
            background_alpha: 96,
            gap_px: 12,
            compact: false,
            countdown: true,
            order: Vec::new(),
            hidden: Vec::new(),
        }
    }
}
impl TaskbarSettings {
    /// 合法化的显示模式；非法值回退到 `tray`。
    pub fn mode(&self) -> &str {
        match self.mode.as_str() {
            "taskbar" => "taskbar",
            "both" => "both",
            _ => "tray",
        }
    }
    pub fn shows_taskbar(&self) -> bool {
        matches!(self.mode(), "taskbar" | "both")
    }
    pub fn shows_tray(&self) -> bool {
        !matches!(self.mode(), "taskbar")
    }
    /// 合法化的锚点。
    pub fn anchor(&self) -> &str {
        match self.anchor.as_str() {
            "left" => "left",
            "right" => "right",
            _ => "center",
        }
    }
    /// 合法化的字号；未知档位回退 12。
    pub fn font_size(&self) -> u8 {
        match self.font_size {
            10 | 12 | 14 | 16 => self.font_size,
            _ => 12,
        }
    }
    /// 在 10/12/14/16 四档之间移动一档；到边界保持当前档位。
    pub fn stepped(&self, up: bool) -> u8 {
        const STEPS: [u8; 4] = [10, 12, 14, 16];
        let current = STEPS
            .iter()
            .position(|size| *size == self.font_size())
            .unwrap_or(1);
        let index = if up {
            (current + 1).min(STEPS.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        STEPS[index]
    }
    /// 实际使用的背景不透明度上限，避免完全遮住任务栏。
    pub fn alpha(&self) -> u8 {
        self.background_alpha.min(200)
    }
    pub fn shows(&self, platform: &str) -> bool {
        !self.hidden.iter().any(|id| id == platform)
    }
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
    #[test]
    fn taskbar_settings_normalize_and_stay_compatible() {
        let defaults = TaskbarSettings::default();
        assert_eq!(defaults.mode(), "tray");
        assert!(!defaults.shows_taskbar());
        assert!(defaults.shows_tray());

        let mut settings = TaskbarSettings {
            mode: "unknown".into(),
            ..Default::default()
        };
        assert_eq!(settings.mode(), "tray");
        settings.mode = "both".into();
        assert!(settings.shows_taskbar());
        settings.mode = "taskbar".into();
        assert_eq!(settings.mode(), "taskbar");
        assert!(settings.shows_taskbar());
        assert!(!settings.shows_tray());
        settings.anchor = "top".into();
        assert_eq!(settings.anchor(), "center");
        settings.font_size = 0;
        assert_eq!(settings.font_size(), 12);
        settings.font_size = 16;
        assert_eq!(settings.font_size(), 16);
        // 字号加减在 10/12/14/16 四档之间移动，到边界保持不变。
        settings.font_size = 12;
        assert_eq!(settings.stepped(true), 14);
        assert_eq!(settings.stepped(false), 10);
        settings.font_size = 16;
        assert_eq!(settings.stepped(true), 16);
        settings.font_size = 10;
        assert_eq!(settings.stepped(false), 10);
        settings.background_alpha = 255;
        assert_eq!(settings.alpha(), 200);
        settings.hidden = vec!["codex".into()];
        assert!(!settings.shows("codex"));
        assert!(settings.shows("opencode"));

        // 旧 settings.json 缺少 taskbar 键时必须回退到托盘模式。
        let legacy: Settings = serde_json::from_str(r#"{"notifications":true}"#).unwrap();
        assert_eq!(legacy.taskbar.mode(), "tray");
        assert!(legacy.notifications);
    }
}
