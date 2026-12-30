//! Persistent settings, data paths and a tiny file logger.
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CenterMode {
    /// Center the icon group on the whole taskbar (TaskbarX default).
    Screen,
    /// Center inside the free space between the Start/Search area and the tray.
    Smart,
}

impl CenterMode {
    pub fn label(self) -> &'static str {
        match self {
            CenterMode::Screen => "屏幕居中",
            CenterMode::Smart => "智能居中",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            CenterMode::Screen => "以整条任务栏的中线为基准，经典 TaskbarX 观感",
            CenterMode::Smart => "只在开始/搜索与系统托盘之间的空白区居中，更不容易压到两侧",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnimationKind {
    None,
    Cubic,
    Quint,
    Back,
}

impl AnimationKind {
    pub fn label(self) -> &'static str {
        match self {
            AnimationKind::None => "无动画",
            AnimationKind::Cubic => "缓出",
            AnimationKind::Quint => "丝滑",
            AnimationKind::Back => "弹性",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StyleKind {
    Default,
    Clear,
    Blur,
    Acrylic,
    Solid,
}

impl StyleKind {
    pub fn label(self) -> &'static str {
        match self {
            StyleKind::Default => "默认",
            StyleKind::Clear => "透明",
            StyleKind::Blur => "模糊",
            StyleKind::Acrylic => "亚克力",
            StyleKind::Solid => "纯色",
        }
    }
    pub fn desc(self) -> &'static str {
        match self {
            StyleKind::Default => "还原 Windows 自带任务栏外观",
            StyleKind::Clear => "让壁纸透出来，轻量通透",
            StyleKind::Blur => "保留清晰图标的同时柔化背景",
            StyleKind::Acrylic => "Win10 1803+ 的亚克力材质，带细腻噪点",
            StyleKind::Solid => "不透明的主题色，适合高对比或纯色壁纸",
        }
    }
    /// ACCENT_STATE for SetWindowCompositionAttribute.
    pub fn accent_state(self) -> i32 {
        match self {
            StyleKind::Default => 0,
            StyleKind::Solid => 1,
            StyleKind::Clear => 2,
            StyleKind::Blur => 3,
            StyleKind::Acrylic => 4,
        }
    }
    /// Whether the opacity slider affects this style.
    pub fn uses_alpha(self) -> bool {
        matches!(self, StyleKind::Clear | StyleKind::Blur | StyleKind::Acrylic)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemAction {
    None,
    Close,
}

impl ItemAction {
    pub fn label(self) -> &'static str {
        match self {
            ItemAction::None => "不处理（保持系统默认）",
            ItemAction::Close => "关闭这个任务栏按钮对应的窗口",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptyAction {
    None,
    ShowDesktop,
    TaskManager,
    StartMenu,
    Mute,
}

impl EmptyAction {
    pub fn label(self) -> &'static str {
        match self {
            EmptyAction::None => "不处理（保持系统默认）",
            EmptyAction::ShowDesktop => "显示桌面（Win + D）",
            EmptyAction::TaskManager => "打开任务管理器",
            EmptyAction::StartMenu => "打开开始菜单",
            EmptyAction::Mute => "切换系统静音",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelAction {
    None,
    SwitchDesktops,
    Volume,
}

impl WheelAction {
    pub fn label(self) -> &'static str {
        match self {
            WheelAction::None => "不处理（保持系统默认）",
            WheelAction::SwitchDesktops => "上下滚动切换虚拟桌面",
            WheelAction::Volume => "上下滚动调节系统音量",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // centering
    pub center_enabled: bool,
    pub center_mode: CenterMode,
    pub animation: AnimationKind,
    pub duration_ms: u32,
    pub offset_px: i32,
    pub margin_px: i32,
    pub multi_monitor: bool,
    pub vertical_support: bool,
    pub pause_fullscreen: bool,
    pub pause_autohide: bool,
    // appearance
    pub style_enabled: bool,
    pub style: StyleKind,
    pub tint: [u8; 3],
    pub opacity: u8,
    // mouse enhancement
    pub mouse_enabled: bool,
    pub mid_item: ItemAction,
    pub double_empty: EmptyAction,
    pub middle_empty: EmptyAction,
    pub wheel_action: WheelAction,
    // general
    pub auto_start: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            center_enabled: true,
            center_mode: CenterMode::Screen,
            animation: AnimationKind::Cubic,
            duration_ms: 280,
            offset_px: 0,
            margin_px: 8,
            multi_monitor: true,
            vertical_support: true,
            // Off by default: many users run a full-screen remote desktop / cloud
            // PC client as their daily desktop, where pausing would mean the
            // centering never applies. The option remains available in the UI.
            pause_fullscreen: false,
            pause_autohide: true,
            style_enabled: false,
            style: StyleKind::Acrylic,
            tint: [22, 34, 56],
            opacity: 190,
            mouse_enabled: true,
            mid_item: ItemAction::Close,
            double_empty: EmptyAction::ShowDesktop,
            middle_empty: EmptyAction::None,
            wheel_action: WheelAction::None,
            auto_start: false,
        }
    }
}

/// One of the built-in one-click presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Minimal,
    Frosted,
    Neon,
    Productivity,
}

impl Preset {
    pub fn name(self) -> &'static str {
        match self {
            Preset::Minimal => "极简居中",
            Preset::Frosted => "磨砂玻璃",
            Preset::Neon => "霓虹电竞",
            Preset::Productivity => "效率增强",
        }
    }
    pub fn tagline(self) -> &'static str {
        match self {
            Preset::Minimal => "只做精准居中，零打扰",
            Preset::Frosted => "亚克力 + 雾蓝，安静耐看",
            Preset::Neon => "靛紫玻璃 + 弹性动画",
            Preset::Productivity => "居中 + 鼠标增强 + 精简任务栏",
        }
    }
    pub fn apply(self, s: &mut Settings) {
        match self {
            Preset::Minimal => {
                s.center_enabled = true;
                s.center_mode = CenterMode::Screen;
                s.animation = AnimationKind::Cubic;
                s.duration_ms = 240;
                s.offset_px = 0;
                s.margin_px = 8;
                s.style_enabled = false;
                s.style = StyleKind::Default;
                s.mouse_enabled = false;
                s.wheel_action = WheelAction::None;
            }
            Preset::Frosted => {
                s.center_enabled = true;
                s.center_mode = CenterMode::Smart;
                s.animation = AnimationKind::Cubic;
                s.duration_ms = 300;
                s.style_enabled = true;
                s.style = StyleKind::Acrylic;
                s.tint = [24, 44, 78];
                s.opacity = 190;
                s.mouse_enabled = true;
                s.mid_item = ItemAction::Close;
            }
            Preset::Neon => {
                s.center_enabled = true;
                s.center_mode = CenterMode::Screen;
                s.animation = AnimationKind::Back;
                s.duration_ms = 360;
                s.offset_px = 0;
                s.style_enabled = true;
                s.style = StyleKind::Acrylic;
                s.tint = [58, 36, 112];
                s.opacity = 205;
                s.mouse_enabled = true;
                s.mid_item = ItemAction::Close;
                s.wheel_action = WheelAction::SwitchDesktops;
                s.double_empty = EmptyAction::ShowDesktop;
            }
            Preset::Productivity => {
                s.center_enabled = true;
                s.center_mode = CenterMode::Smart;
                s.animation = AnimationKind::Cubic;
                s.duration_ms = 240;
                s.style_enabled = false;
                s.mouse_enabled = true;
                s.mid_item = ItemAction::Close;
                s.double_empty = EmptyAction::ShowDesktop;
                s.middle_empty = EmptyAction::TaskManager;
                s.wheel_action = WheelAction::SwitchDesktops;
            }
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("TB_STUDIO_DATA") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    appdata.join("Taskbar Studio")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn ensure_dir() -> std::io::Result<()> {
    fs::create_dir_all(data_dir())
}

pub fn load() -> Settings {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(txt) => match serde_json::from_str::<Settings>(&txt) {
            Ok(s) => s,
            Err(e) => {
                let _ = fs::copy(&path, path.with_extension("json.bak"));
                log_line(&format!("config parse failed ({e}); backup saved, using defaults"));
                Settings::default()
            }
        },
        Err(_) => Settings::default(),
    }
}

pub fn save(s: &Settings) -> std::io::Result<()> {
    fs::create_dir_all(data_dir())?;
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(s).unwrap_or_else(|_| "{}".into());
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// logging
// ---------------------------------------------------------------------------

static LOG: OnceLock<Mutex<Option<fs::File>>> = OnceLock::new();

fn log_slot() -> &'static Mutex<Option<fs::File>> {
    LOG.get_or_init(|| Mutex::new(None))
}

/// Start a fresh log file for this process.
pub fn init_log(truncate: bool) {
    let dir = data_dir().join("logs");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("engine.log");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(truncate)
        .append(!truncate)
        .open(&path)
        .ok();
    if let Some(f) = file.as_mut() {
        let _ = writeln!(f, "===== Taskbar Studio {}  session start =====", env!("CARGO_PKG_VERSION"));
        let _ = f.flush();
    }
    if let Ok(mut slot) = log_slot().lock() {
        *slot = file;
    }
}

pub fn now_string() -> String {
    if cfg!(windows) {
        return crate::win::local_time_string();
    }
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_millis()).unwrap_or(0);
    // Local time via Win32 is overkill here; store epoch + wall-clock offset computed elsewhere is unnecessary.
    let _ = ms;
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days as i64 + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", y, mo, d, h, m, s)
}

/// Append one line to the engine log. Never panics.
pub fn log_line(msg: &str) {
    let line = format!("[{}] {}\n", now_string(), msg);
    if std::env::var_os("TB_STUDIO_DEBUG").is_some() {
        eprint!("{line}");
    }
    if let Some(slot) = LOG.get() {
        if let Ok(mut guard) = slot.lock() {
            if let Some(f) = guard.as_mut() {
                let _ = f.write_all(line.as_bytes());
                let _ = f.flush();
            }
        }
    }
}

pub fn path_str(p: &Path) -> String {
    p.display().to_string()
}
