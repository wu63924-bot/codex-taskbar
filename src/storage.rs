use crate::tray::wide;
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
    /// 单账户 Codex 暖会话受控开关；默认关闭。
    pub warm_session: WarmSettings,
}
/// 暖会话配置：独立开关与本地账户标识（非凭据）。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WarmSettings {
    pub enabled: bool,
    pub account: Option<String>,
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
            // 恢复倒计时功能已移除：字段仅保留以读取旧配置，行为固定为显示具体恢复时刻。
            countdown: false,
            order: Vec::new(),
            hidden: Vec::new(),
        }
    }
}
impl TaskbarSettings {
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
    fn taskbar_settings_normalize_and_stay_compatible() {
        let defaults = TaskbarSettings::default();
        assert_eq!(defaults.mode, "tray");
        // 托盘图标模式已移除：mode 只保留字段兼容，不再影响是否显示浮层。
        let legacy_mode = TaskbarSettings {
            mode: "both".into(),
            ..Default::default()
        };
        assert_eq!(legacy_mode.mode, "both");

        let mut settings = TaskbarSettings {
            anchor: "top".into(),
            ..Default::default()
        };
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
        assert_eq!(legacy.taskbar.mode, "tray");
        assert!(legacy.notifications);
    }
    #[test]
    fn warm_session_settings_default_off_and_legacy_compatible() {
        let defaults = Settings::default();
        assert!(!defaults.warm_session.enabled);
        assert!(defaults.warm_session.account.is_none());

        let legacy: Settings = serde_json::from_str(r#"{"notifications":true}"#).unwrap();
        assert!(legacy.notifications);
        assert!(!legacy.warm_session.enabled);
        assert!(legacy.warm_session.account.is_none());

        let explicit: Settings = serde_json::from_str(
            r#"{"warm_session":{"enabled":true,"account":"0123456789abcdef0123456789abcdef"}}"#,
        )
        .unwrap();
        assert!(explicit.warm_session.enabled);
        assert_eq!(
            explicit.warm_session.account.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        let roundtrip: Settings =
            serde_json::from_str(&serde_json::to_string(&explicit).unwrap()).unwrap();
        assert_eq!(roundtrip.warm_session.account, explicit.warm_session.account);
        assert!(roundtrip.warm_session.enabled);
    }
}
