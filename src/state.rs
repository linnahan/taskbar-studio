//! Runtime state shared between the background core and the on-demand UI.
//!
//! The resident core owns the taskbar (centering, appearance, mouse hook and
//! tray icon).  It publishes a small JSON snapshot to `runtime.json`; the UI is
//! a separate process that only lives while its window is open.  Keeping the
//! two apart means closing the window really releases the egui/OpenGL memory.
use crate::config::Settings;
use crate::tweaks::LegacyStatus;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskbarSnapshot {
    pub name: String,
    pub is_primary: bool,
    pub horizontal: bool,
    pub list_left: i32,
    pub list_top: i32,
    pub list_width: i32,
    pub list_height: i32,
    pub content_span: i32,
    pub item_count: usize,
    pub offset_px: i32,
    pub target_offset_px: i32,
    pub fallback: bool,
    pub active: bool,
    pub status: String,
    pub item_names: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeSnapshot {
    pub engine_ready: bool,
    pub center_active: bool,
    pub center_state: String,
    pub style_active: bool,
    pub style_state: String,
    pub mouse_active: bool,
    pub mouse_state: String,
    pub taskbars: Vec<TaskbarSnapshot>,
    pub legacy: LegacyStatus,
    pub fullscreen: bool,
    pub autohide: bool,
    pub error: Option<String>,
    pub updated_at: String,
    pub events: u64,
}

/// Payload of `runtime.json`: a heartbeat plus the last published snapshot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeFile {
    pub pid: u32,
    pub heartbeat_ms: u64,
    pub snap: RuntimeSnapshot,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn runtime_path() -> PathBuf {
    crate::config::data_dir().join("runtime.json")
}

/// Publish the engine snapshot atomically so the UI never reads a half file.
pub fn write_runtime(snap: &RuntimeSnapshot) -> std::io::Result<()> {
    let path = runtime_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let payload = RuntimeFile {
        pid: std::process::id(),
        heartbeat_ms: now_ms(),
        snap: snap.clone(),
    };
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    fs::write(&tmp, json)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn read_runtime() -> Option<RuntimeFile> {
    let txt = fs::read_to_string(runtime_path()).ok()?;
    serde_json::from_str::<RuntimeFile>(&txt).ok()
}

pub struct Shared {
    pub cfg: Mutex<Settings>,
    pub cfg_gen: AtomicU64,
    pub snap: Mutex<RuntimeSnapshot>,
    /// Worker should stop.
    pub quit: AtomicBool,
    /// Whole app should exit (tray Quit).
    pub exit_requested: AtomicBool,
    /// GUI window handle (set by the UI thread if known).
    pub gui_hwnd: AtomicIsize,
    pub worker_tid: AtomicU32,
    pub headless: AtomicBool,
    /// Set while the GUI is being hidden to tray; used to skip animations.
    pub events: AtomicU64,
}

impl Shared {
    pub fn new(settings: Settings, headless: bool) -> Arc<Shared> {
        Arc::new(Shared {
            cfg: Mutex::new(settings),
            cfg_gen: AtomicU64::new(1),
            snap: Mutex::new(RuntimeSnapshot::default()),
            quit: AtomicBool::new(false),
            exit_requested: AtomicBool::new(false),
            gui_hwnd: AtomicIsize::new(0),
            worker_tid: AtomicU32::new(0),
            headless: AtomicBool::new(headless),
            events: AtomicU64::new(0),
        })
    }

    pub fn cfg(&self) -> Settings {
        self.cfg.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn bump(&self) {
        self.cfg_gen.fetch_add(1, Ordering::SeqCst);
    }

    pub fn snap(&self) -> RuntimeSnapshot {
        self.snap.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn bump_event(&self) {
        self.events.fetch_add(1, Ordering::Relaxed);
    }
}
