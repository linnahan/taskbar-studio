//! Registry-backed Windows 10 taskbar tweaks, autostart and a reversible
//! takeover of the two classic tools (TaskbarX + 7+ Taskbar Tweaker).
#![allow(dead_code)]

use crate::config;
use crate::win;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, RegisterWindowMessageW,
};

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const POLICIES_EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const DESKTOP_BAGS: &str = r"Software\Microsoft\Windows\Shell\Bags\1\Desktop";
const WINDOW_METRICS: &str = r"Control Panel\Desktop\WindowMetrics";
const STUDIO_KEY: &str = r"Software\Taskbar Studio";
const TT_KEY: &str = r"Software\7 Taskbar Tweaker";
const TT_OPTIONS: &str = r"Software\7 Taskbar Tweaker\OptionsEx";
const TT_EXE: &str = "7+ Taskbar Tweaker.exe";
const TT_CLASS: &str = "7+ Taskbar Tweaker";
const TT_WINDOW_MSG: &str = "7 Taskbar Tweaker";

pub const APP_RUN_NAME: &str = "Taskbar Studio";
pub const LEGACY_RUN_NAME: &str = "7 Taskbar Tweaker";
const LEGACY_LNK_NAME: &str = "TaskbarX.lnk";

// ---------------------------------------------------------------------------
// low-level registry helpers (HKCU only; everything is reversible)
// ---------------------------------------------------------------------------

fn w(s: &str) -> Vec<u16> {
    win::wide(s)
}

fn open_key(subkey: &str, write: bool) -> Option<HKEY> {
    let sk = w(subkey);
    let mut h: HKEY = std::ptr::null_mut();
    let access = KEY_QUERY_VALUE | if write { KEY_SET_VALUE } else { 0 };
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sk.as_ptr(), 0, access, &mut h) };
    if rc == ERROR_SUCCESS && !h.is_null() {
        Some(h)
    } else {
        None
    }
}

fn open_or_create(subkey: &str) -> Option<HKEY> {
    let sk = w(subkey);
    let mut h: HKEY = std::ptr::null_mut();
    let rc = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            std::ptr::null(),
            &mut h,
            std::ptr::null_mut(),
        )
    };
    if rc == ERROR_SUCCESS && !h.is_null() {
        Some(h)
    } else {
        None
    }
}

pub fn read_dword(subkey: &str, name: &str) -> Option<u32> {
    let h = open_key(subkey, false)?;
    let n = w(name);
    let mut ty: u32 = 0;
    let mut data: u32 = 0;
    let mut cb = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegQueryValueExW(
            h,
            n.as_ptr(),
            std::ptr::null(),
            &mut ty,
            &mut data as *mut u32 as *mut u8,
            &mut cb,
        )
    };
    unsafe { RegCloseKey(h) };
    if rc == ERROR_SUCCESS && ty == REG_DWORD && cb >= 4 {
        Some(data)
    } else {
        None
    }
}

pub fn read_sz(subkey: &str, name: &str) -> Option<String> {
    let h = open_key(subkey, false)?;
    let n = w(name);
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(h, n.as_ptr(), std::ptr::null(), &mut ty, std::ptr::null_mut(), &mut cb)
    };
    if rc != ERROR_SUCCESS || (ty != REG_SZ && ty != 2 /* REG_EXPAND_SZ */) || cb == 0 || cb > 65536 {
        unsafe { RegCloseKey(h) };
        return None;
    }
    let mut buf = vec![0u8; cb as usize + 2];
    let mut ty2: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(h, n.as_ptr(), std::ptr::null(), &mut ty2, buf.as_mut_ptr(), &mut cb)
    };
    unsafe { RegCloseKey(h) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let u16s: Vec<u16> = buf[..cb as usize]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(win::from_wide(&u16s))
}

pub fn write_dword(subkey: &str, name: &str, value: u32) -> Result<(), String> {
    let h = open_or_create(subkey).ok_or_else(|| format!("无法打开注册表键 HKCU\\{subkey}"))?;
    let n = w(name);
    let rc = unsafe {
        RegSetValueExW(
            h,
            n.as_ptr(),
            0,
            REG_DWORD,
            &value as *const u32 as *const u8,
            std::mem::size_of::<u32>() as u32,
        )
    };
    unsafe { RegCloseKey(h) };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("写入 {name} 失败（错误 {rc}）"))
    }
}

pub fn write_sz(subkey: &str, name: &str, value: &str) -> Result<(), String> {
    let h = open_or_create(subkey).ok_or_else(|| format!("无法打开注册表键 HKCU\\{subkey}"))?;
    let n = w(name);
    let v = w(value);
    let rc = unsafe {
        RegSetValueExW(
            h,
            n.as_ptr(),
            0,
            REG_SZ,
            v.as_ptr() as *const u8,
            (v.len() * 2) as u32,
        )
    };
    unsafe { RegCloseKey(h) };
    if rc == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("写入 {name} 失败（错误 {rc}）"))
    }
}

pub fn delete_value(subkey: &str, name: &str) -> Result<(), String> {
    let Some(h) = open_key(subkey, true) else {
        return Ok(());
    };
    let n = w(name);
    let rc = unsafe { RegDeleteValueW(h, n.as_ptr()) };
    unsafe { RegCloseKey(h) };
    if rc == ERROR_SUCCESS || rc == 2 /* ERROR_FILE_NOT_FOUND */ {
        Ok(())
    } else {
        Err(format!("删除 {name} 失败（错误 {rc}）"))
    }
}

// ---------------------------------------------------------------------------
// registry backup
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct RegistryBackup {
    /// key: "subkey|value"; value: original DWORD (None if the value did not exist)
    #[serde(default)]
    values: BTreeMap<String, Option<u32>>,
    /// key: "subkey|value"; value: original string (None if the value did not exist)
    #[serde(default)]
    strings: BTreeMap<String, Option<String>>,
}

fn backup_path() -> PathBuf {
    config::data_dir().join("registry-backup.json")
}

fn load_backup() -> RegistryBackup {
    fs::read_to_string(backup_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_backup(b: &RegistryBackup) -> Result<(), String> {
    config::ensure_dir().map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    fs::write(backup_path(), json).map_err(|e| e.to_string())
}

/// Remember the original value once, then write the new one.
fn backup_then_write(subkey: &str, name: &str, value: u32) -> Result<(), String> {
    let mut b = load_backup();
    let key = format!("{subkey}|{name}");
    if !b.values.contains_key(&key) {
        b.values.insert(key, read_dword(subkey, name));
        save_backup(&b)?;
    }
    write_dword(subkey, name, value)
}

/// Remember the original string value once, then write the new one.
fn backup_then_write_sz(subkey: &str, name: &str, value: &str) -> Result<(), String> {
    let mut b = load_backup();
    let key = format!("{subkey}|{name}");
    if !b.strings.contains_key(&key) {
        b.strings.insert(key, read_sz(subkey, name));
        save_backup(&b)?;
    }
    write_sz(subkey, name, value)
}

/// Restore every value recorded in the backup file. Returns how many values
/// were restored. The backup file is removed afterwards.
pub fn restore_registry_backup() -> Result<usize, String> {
    let b = load_backup();
    if b.values.is_empty() && b.strings.is_empty() {
        return Ok(0);
    }
    let mut n = 0;
    let mut spacing_touched = false;
    let mut tt_touched = false;
    for (key, orig) in &b.values {
        let Some((subkey, name)) = key.rsplit_once('|') else { continue };
        let res = match orig {
            Some(v) => write_dword(subkey, name, *v),
            None => delete_value(subkey, name),
        };
        if res.is_ok() {
            n += 1;
        }
        if subkey.eq_ignore_ascii_case(TT_OPTIONS) {
            tt_touched = true;
        }
    }
    for (key, orig) in &b.strings {
        let Some((subkey, name)) = key.rsplit_once('|') else { continue };
        let res = match orig {
            Some(v) => write_sz(subkey, name, v),
            None => delete_value(subkey, name),
        };
        if res.is_ok() {
            n += 1;
        }
        if subkey.eq_ignore_ascii_case(WINDOW_METRICS) {
            spacing_touched = true;
        }
    }
    let _ = fs::remove_file(backup_path());
    win::broadcast_setting_change("TraySettings");
    if tt_touched {
        // Put the helper's private settings back and stop a helper that was
        // only running to serve our large-icon mode.
        stop_tt();
        restore_helper_settings();
    }
    if spacing_touched {
        apply_saved_spacing();
        win::broadcast_setting_change("Shell");
    }
    Ok(n)
}

pub fn registry_backup_exists() -> bool {
    let b = load_backup();
    !b.values.is_empty() || !b.strings.is_empty()
}

// ---------------------------------------------------------------------------
// helper for taskbar large icons (7+ Taskbar Tweaker w10_large_icons)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct HelperSettingsBackup {
    values: BTreeMap<String, Option<u32>>,
}

fn helper_backup_path() -> PathBuf {
    config::data_dir().join("helper-settings-backup.json")
}

/// True when Taskbar Studio itself enabled the large-icon mode and placed the
/// helper settings file. Used to tell our hidden helper process apart from a
/// user-launched 7+ Taskbar Tweaker.
pub fn large_icons_managed() -> bool {
    helper_backup_path().exists()
}

/// Registry says large icons are enabled and small icons are not.
pub fn large_icon_mode_registry() -> bool {
    read_dword(STUDIO_KEY, "TaskbarLargeIcons").unwrap_or(0) != 0
        && read_dword(ADVANCED, "TaskbarSmallIcons").unwrap_or(0) == 0
}

/// Move a v0.1.3 install away from the external 7+ Taskbar Tweaker helper:
/// restore the Tweaker's original settings, switch its large-icon option off
/// and remember the choice for our built-in Hook. Returns true if the external
/// helper was providing large icons.
pub fn migrate_helper_to_hook() -> bool {
    if !helper_backup_path().exists() {
        return false;
    }
    let was_on = read_dword(TT_OPTIONS, "w10_large_icons").unwrap_or(0) != 0;
    stop_tt();
    restore_helper_settings();
    let _ = write_dword(TT_OPTIONS, "w10_large_icons", 0);
    if was_on {
        let _ = write_dword(STUDIO_KEY, "TaskbarLargeIcons", 1);
    }
    win::broadcast_setting_change("TraySettings");
    was_on
}

fn helper_exe_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("helper").join(TT_EXE));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push(
            PathBuf::from(local)
                .join("Programs")
                .join("TaskbarStudio")
                .join("helper")
                .join(TT_EXE),
        );
    }
    if let Some(dir) = read_sz(TT_KEY, "install_dir") {
        out.push(PathBuf::from(dir).join(TT_EXE));
    }
    out.push(PathBuf::from(r"D:\Tools\7TaskbarTweaker").join(TT_EXE));
    out.push(PathBuf::from(r"C:\Program Files\7 Taskbar Tweaker").join(TT_EXE));
    out.push(PathBuf::from(r"C:\Program Files (x86)\7 Taskbar Tweaker").join(TT_EXE));
    out
}

pub fn helper_exe() -> Option<PathBuf> {
    helper_exe_candidates().into_iter().find(|p| p.exists())
}

/// Stop 7+ Taskbar Tweaker: ask its main window to close gracefully first (so
/// its injected hook is unloaded), then fall back to terminating it.
pub fn stop_tt() {
    unsafe {
        let class = w(TT_CLASS);
        let hwnd = FindWindowW(class.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            let msg_name = w(TT_WINDOW_MSG);
            let msg = RegisterWindowMessageW(msg_name.as_ptr());
            if msg != 0 {
                let _ = PostMessageW(hwnd, msg, 0, 1 /* MSG_EXE_CLOSE */);
                for _ in 0..12 {
                    thread::sleep(Duration::from_millis(80));
                    if !win::process_running(TT_EXE) {
                        break;
                    }
                }
            }
        }
    }
    if win::process_running(TT_EXE) {
        let _ = win::kill_processes(TT_EXE);
        thread::sleep(Duration::from_millis(250));
    }
}

/// Launch the hidden helper with `-hidewnd` if it is not already running.
pub fn ensure_large_icon_helper() -> bool {
    if win::process_running(TT_EXE) {
        return true;
    }
    let Some(exe) = helper_exe() else {
        return false;
    };
    let exe_s = exe.display().to_string();
    if !win::spawn_detached(&exe_s, &["-hidewnd"]) {
        return false;
    }
    for _ in 0..25 {
        thread::sleep(Duration::from_millis(100));
        if win::process_running(TT_EXE) {
            return true;
        }
    }
    false
}

fn backup_helper_settings() {
    if helper_backup_path().exists() {
        return;
    }
    let mut values = BTreeMap::new();
    for name in ["hidetray", "updcheck", "updcheckauto"] {
        values.insert(name.to_string(), read_dword(TT_KEY, name));
    }
    let backup = HelperSettingsBackup { values };
    if let Ok(json) = serde_json::to_string_pretty(&backup) {
        let _ = config::ensure_dir();
        let _ = fs::write(helper_backup_path(), json);
    }
}

/// Restore hidetray/updcheck/updcheckauto to the values they had before our
/// helper first touched them, then remove the helper settings file.
fn restore_helper_settings() {
    let Ok(raw) = fs::read_to_string(helper_backup_path()) else {
        return;
    };
    if let Ok(backup) = serde_json::from_str::<HelperSettingsBackup>(&raw) {
        for (name, orig) in &backup.values {
            let res = match orig {
                Some(v) => write_dword(TT_KEY, name, *v),
                None => delete_value(TT_KEY, name),
            };
            let _ = res;
        }
    }
    let _ = fs::remove_file(helper_backup_path());
}

/// Graceful exit path: stop the helper we launched, restore its original
/// settings and turn large-icon mode off again. A reboot does not run this
/// (the helper is killed with the session), so on the next login the engine
/// still sees the saved mode and starts the helper again; an explicit quit
/// returns the taskbar to standard icons.
pub fn shutdown_large_icon_helper() {
    if !large_icons_managed() {
        return;
    }
    stop_tt();
    restore_helper_settings();
    let _ = write_dword(TT_OPTIONS, "w10_large_icons", 0);
    win::broadcast_setting_change("TraySettings");
}

fn spacing_px_to_sz(px: u32) -> String {
    format!("-{}", px.saturating_mul(15))
}

fn registered_spacing_axis(name: &str) -> Option<u32> {
    let raw = read_sz(WINDOW_METRICS, name)?;
    let v: i32 = raw.trim().parse().ok()?;
    let px = v.unsigned_abs() / 15;
    (px > 0 && (32..=400).contains(&px)).then_some(px)
}

/// Logical desktop grid spacing read from the registry: (horizontal, vertical).
fn registered_spacing_px() -> Option<(u32, u32)> {
    let h = registered_spacing_axis("IconSpacing")?;
    let v = registered_spacing_axis("IconVerticalSpacing")?;
    Some((h, v))
}

fn physical_spacing(logical_px: u32) -> u32 {
    let dpi = crate::desktop::desktop_dpi();
    ((logical_px * dpi + 48) / 96).clamp(32, 400)
}

/// Apply the icon spacing currently stored in the registry to the live
/// desktop. Used after restoring the registry snapshot.
pub fn apply_saved_spacing() {
    if let Some((hx, vy)) = registered_spacing_px() {
        let _ = crate::desktop::apply_spacing(physical_spacing(hx), physical_spacing(vy));
    }
}

/// On core startup, re-apply the desktop spacing once if it was customized
/// through Taskbar Studio and Explorer is still holding an older grid size
/// (for example after a helper/Explorer refresh while the core was stopped).
/// Never touches a desktop whose spacing was not customized by us.
pub fn ensure_desktop_spacing_live() {
    let Some((hx, vy)) = registered_spacing_px() else {
        return;
    };
    let backup = load_backup();
    let h_key = format!("{WINDOW_METRICS}|IconSpacing");
    let v_key = format!("{WINDOW_METRICS}|IconVerticalSpacing");
    let h_custom = backup
        .strings
        .get(&h_key)
        .map(|orig| &read_sz(WINDOW_METRICS, "IconSpacing") != orig)
        .unwrap_or(false);
    let v_custom = backup
        .strings
        .get(&v_key)
        .map(|orig| &read_sz(WINDOW_METRICS, "IconVerticalSpacing") != orig)
        .unwrap_or(false);
    if !h_custom && !v_custom {
        return;
    }
    let target_h = physical_spacing(hx);
    let target_v = physical_spacing(vy);
    if let Some((cur_h, cur_v)) = crate::desktop::current_spacing() {
        if cur_h == target_h && cur_v == target_v {
            return;
        }
    }
    let _ = crate::desktop::apply_spacing(target_h, target_v);
}

// ---------------------------------------------------------------------------
// tweak state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tweaks {
    /// 0 = always combine & hide labels, 1 = combine when full, 2 = never combine
    pub glom: u8,
    pub small_icons: bool,
    /// Desktop icon size in pixels (16–256; Windows default 48).
    pub desktop_icon_size: u32,
    /// Desktop icon horizontal spacing in logical pixels.
    pub desktop_spacing_x: u32,
    /// Desktop icon vertical spacing in logical pixels (keep >= 96 so captions fit).
    pub desktop_spacing_y: u32,
    /// Taskbar large icons (32 px via 7+ Taskbar Tweaker w10_large_icons).
    pub taskbar_large_icons: bool,
    pub task_view: bool,
    /// 0 hidden, 1 icon, 2 search box
    pub search_mode: u8,
    pub news: bool,
    pub animations: bool,
    pub transparency: bool,
    pub clock_seconds: bool,
    /// Disable thumbnail previews (TaskbarNoThumbnail policy)
    pub no_thumbnails: bool,
}

impl Default for Tweaks {
    fn default() -> Self {
        Self {
            glom: 0,
            small_icons: false,
            desktop_icon_size: 48,
            desktop_spacing_x: 88,
            desktop_spacing_y: 100,
            taskbar_large_icons: false,
            task_view: true,
            search_mode: 2,
            news: false,
            animations: true,
            transparency: true,
            clock_seconds: false,
            no_thumbnails: false,
        }
    }
}

impl Tweaks {
    pub fn read() -> Tweaks {
        Tweaks {
            glom: read_dword(ADVANCED, "TaskbarGlomLevel").unwrap_or(0).min(2) as u8,
            small_icons: read_dword(ADVANCED, "TaskbarSmallIcons").unwrap_or(0) != 0,
            desktop_icon_size: crate::desktop::current_icon_size()
                .or_else(|| read_dword(DESKTOP_BAGS, "IconSize"))
                .unwrap_or(48)
                .clamp(16, 256),
            desktop_spacing_x: registered_spacing_axis("IconSpacing").unwrap_or(88),
            desktop_spacing_y: registered_spacing_axis("IconVerticalSpacing").unwrap_or(100),
            taskbar_large_icons: large_icon_mode_registry(),
            task_view: read_dword(ADVANCED, "ShowTaskViewButton").unwrap_or(1) != 0,
            search_mode: read_dword(SEARCH, "SearchboxTaskbarMode").unwrap_or(2).min(2) as u8,
            news: read_dword(ADVANCED, "TaskbarDa").unwrap_or(0) != 0,
            animations: read_dword(ADVANCED, "TaskbarAnimations").unwrap_or(1) != 0,
            transparency: read_dword(PERSONALIZE, "EnableTransparency").unwrap_or(1) != 0,
            clock_seconds: read_dword(ADVANCED, "ShowSecondsInSystemClock").unwrap_or(0) != 0,
            no_thumbnails: read_dword(POLICIES_EXPLORER, "TaskbarNoThumbnail").unwrap_or(0) != 0,
        }
    }

    pub fn set_glom(&mut self, v: u8) -> Result<(), String> {
        let v = v.min(2);
        backup_then_write(ADVANCED, "TaskbarGlomLevel", v as u32)?;
        self.glom = v;
        Ok(())
    }
    pub fn set_small_icons(&mut self, v: bool) -> Result<(), String> {
        if v && self.taskbar_large_icons {
            let _ = write_dword(STUDIO_KEY, "TaskbarLargeIcons", 0);
            self.taskbar_large_icons = false;
        }
        backup_then_write(ADVANCED, "TaskbarSmallIcons", v as u32)?;
        self.small_icons = v;
        // Explorer reacts to this setting change immediately on Windows 10;
        // if it happens to miss it, restarting Explorer picks the value up.
        win::broadcast_setting_change("TraySettings");
        Ok(())
    }
    /// Persist desktop icon spacing (horizontal and vertical independently) and
    /// ask the live desktop list view to use it. Vertical spacing is kept at
    /// least 96 px so the icon captions fit below the icons.
    pub fn set_desktop_spacing(&mut self, horizontal: u32, vertical: u32) -> Result<bool, String> {
        let hx = horizontal.clamp(48, 160);
        let vy = vertical.clamp(96, 180);
        let h_value = spacing_px_to_sz(hx);
        let v_value = spacing_px_to_sz(vy);
        backup_then_write_sz(WINDOW_METRICS, "IconSpacing", &h_value)?;
        backup_then_write_sz(WINDOW_METRICS, "IconVerticalSpacing", &v_value)?;
        self.desktop_spacing_x = hx;
        self.desktop_spacing_y = vy;
        let live = crate::desktop::apply_spacing(physical_spacing(hx), physical_spacing(vy));
        if !live {
            win::broadcast_setting_change("Shell");
        }
        Ok(live)
    }
    /// Switch between standard 24 px and large 32 px taskbar icons. The choice
    /// lives in our own registry key; the resident core's built-in Hook applies
    /// it, without any external helper process.
    pub fn set_taskbar_large_icons(&mut self, v: bool) -> Result<(), String> {
        if v {
            if read_dword(ADVANCED, "TaskbarSmallIcons").unwrap_or(0) != 0 {
                backup_then_write(ADVANCED, "TaskbarSmallIcons", 0)?;
            }
            write_dword(STUDIO_KEY, "TaskbarLargeIcons", 1)?;
            self.small_icons = false;
            self.taskbar_large_icons = true;
        } else {
            write_dword(STUDIO_KEY, "TaskbarLargeIcons", 0)?;
            self.taskbar_large_icons = false;
        }
        Ok(())
    }
    /// Persist the desktop icon size and ask the live desktop view to use it.
    /// Returns true when the change was applied immediately; false means the
    /// registry value is saved but Explorer has to be restarted first.
    pub fn set_desktop_icon_size(&mut self, v: u32) -> Result<bool, String> {
        let v = v.clamp(16, 256);
        backup_then_write(DESKTOP_BAGS, "IconSize", v)?;
        self.desktop_icon_size = v;
        let live = crate::desktop::apply_icon_size(v);
        if !live {
            win::broadcast_setting_change("Shell");
        } else {
            // Changing the view size resets Explorer's grid to its built-in
            // spacing; re-apply our customized spacing so the two controls do
            // not fight each other.
            if let Some((hx, vy)) = registered_spacing_px() {
                let _ = crate::desktop::apply_spacing(physical_spacing(hx), physical_spacing(vy));
            }
        }
        Ok(live)
    }
    pub fn set_task_view(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(ADVANCED, "ShowTaskViewButton", v as u32)?;
        self.task_view = v;
        Ok(())
    }
    pub fn set_search_mode(&mut self, v: u8) -> Result<(), String> {
        let v = v.min(2);
        backup_then_write(SEARCH, "SearchboxTaskbarMode", v as u32)?;
        self.search_mode = v;
        Ok(())
    }
    pub fn set_news(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(ADVANCED, "TaskbarDa", v as u32)?;
        self.news = v;
        Ok(())
    }
    pub fn set_animations(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(ADVANCED, "TaskbarAnimations", v as u32)?;
        self.animations = v;
        Ok(())
    }
    pub fn set_transparency(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(PERSONALIZE, "EnableTransparency", v as u32)?;
        self.transparency = v;
        win::broadcast_setting_change("ImmersiveColorSet");
        Ok(())
    }
    pub fn set_clock_seconds(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(ADVANCED, "ShowSecondsInSystemClock", v as u32)?;
        self.clock_seconds = v;
        Ok(())
    }
    pub fn set_no_thumbnails(&mut self, v: bool) -> Result<(), String> {
        backup_then_write(POLICIES_EXPLORER, "TaskbarNoThumbnail", v as u32)?;
        self.no_thumbnails = v;
        Ok(())
    }
}

/// Restart Explorer. Tries to let Winlogon auto-restart first, then launches it
/// explicitly. Returns true if explorer.exe is running again.
pub fn restart_explorer() -> bool {
    let _ = win::kill_processes("explorer.exe");
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(100));
        if win::process_running("explorer.exe") {
            thread::sleep(Duration::from_millis(400));
            return true;
        }
    }
    let _ = win::spawn_detached("explorer.exe", &[]);
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(150));
        if win::process_running("explorer.exe") {
            thread::sleep(Duration::from_millis(500));
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// autostart for Taskbar Studio
// ---------------------------------------------------------------------------

pub fn autostart_enabled() -> bool {
    read_sz(RUN_KEY, APP_RUN_NAME).is_some()
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let cmd = format!("\"{}\" --minimized", exe.display());
        write_sz(RUN_KEY, APP_RUN_NAME, &cmd)
    } else {
        delete_value(RUN_KEY, APP_RUN_NAME)
    }
}

// ---------------------------------------------------------------------------
// legacy tools: detection + reversible takeover
// ---------------------------------------------------------------------------

pub fn startup_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| {
        PathBuf::from(p)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
    })
}

pub fn legacy_startup_lnk() -> Option<PathBuf> {
    startup_dir().map(|d| d.join(LEGACY_LNK_NAME))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LegacyStatus {
    pub taskbarx_running: bool,
    pub taskbarx_autostart: bool,
    pub tt_running: bool,
    pub tt_autostart: bool,
    /// The running 7+ Taskbar Tweaker process is our hidden large-icon helper.
    #[serde(default)]
    pub tt_managed: bool,
}

impl LegacyStatus {
    pub fn any(&self) -> bool {
        self.taskbarx_running
            || (self.tt_running && !self.tt_managed)
            || self.taskbarx_autostart
            || self.tt_autostart
    }
    pub fn any_running(&self) -> bool {
        self.taskbarx_running || (self.tt_running && !self.tt_managed)
    }
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.taskbarx_running {
            parts.push("TaskbarX 正在运行");
        }
        if self.tt_running && self.tt_managed {
            parts.push("7+ Taskbar Tweaker（大图标助手）运行中");
        } else if self.tt_running {
            parts.push("7+ Taskbar Tweaker 正在运行");
        }
        if self.taskbarx_autostart {
            parts.push("TaskbarX 开机自启");
        }
        if self.tt_autostart {
            parts.push("7+ Taskbar Tweaker 开机自启");
        }
        if parts.is_empty() {
            "未发现旧工具".into()
        } else {
            parts.join(" · ")
        }
    }
}

pub fn legacy_status() -> LegacyStatus {
    let tt_running = win::process_running(TT_EXE);
    LegacyStatus {
        taskbarx_running: win::process_running("TaskbarX.exe"),
        taskbarx_autostart: legacy_startup_lnk().map(|p| p.exists()).unwrap_or(false),
        tt_running,
        tt_autostart: read_sz(RUN_KEY, LEGACY_RUN_NAME).is_some(),
        tt_managed: tt_running && large_icons_managed(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LegacyBackup {
    pub taken_over: bool,
    pub taken_over_at: String,
    pub restored: bool,
    pub startup_lnk_existed: bool,
    pub run_value_existed: bool,
    pub run_value: Option<String>,
    /// Full image paths captured from the running processes, used to bring
    /// the old tools back immediately when the user chooses to restore.
    #[serde(default)]
    pub taskbarx_exe: Option<String>,
    #[serde(default)]
    pub tt_exe: Option<String>,
}

fn legacy_backup_dir() -> PathBuf {
    config::data_dir().join("legacy-backup")
}

pub fn legacy_backup_path() -> PathBuf {
    legacy_backup_dir().join("state.json")
}

pub fn legacy_backup() -> Option<LegacyBackup> {
    fs::read_to_string(legacy_backup_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TakeoverReport {
    pub killed: Vec<String>,
    pub removed_startup_lnk: bool,
    pub removed_run_value: bool,
    pub backup_dir: String,
    pub errors: Vec<String>,
    pub already_taken_over: bool,
}

/// Stop TaskbarX and 7+ Taskbar Tweaker and remove their autostart entries,
/// after saving a restorable backup. Idempotent.
pub fn takeover_legacy() -> TakeoverReport {
    let mut rep = TakeoverReport {
        backup_dir: legacy_backup_dir().display().to_string(),
        ..Default::default()
    };
    let dir = legacy_backup_dir();
    if let Err(e) = fs::create_dir_all(&dir) {
        rep.errors.push(format!("无法创建备份目录：{e}"));
        return rep;
    }
    let existing = legacy_backup();
    let found_x = win::process_exe_path("TaskbarX.exe").or_else(|| {
        let known = PathBuf::from(r"D:\Tools\TaskbarX\TaskbarX.exe");
        known.exists().then(|| known.display().to_string())
    });
    let found_tt = win::process_exe_path("7+ Taskbar Tweaker.exe").or_else(|| {
        let known = PathBuf::from(r"D:\Tools\7TaskbarTweaker\7+ Taskbar Tweaker.exe");
        known.exists().then(|| known.display().to_string())
    });
    let already = existing.as_ref().map(|b| b.taken_over && !b.restored).unwrap_or(false);
    if already {
        rep.already_taken_over = true;
        if let Some(mut b) = existing.clone() {
            let mut touched = false;
            if b.taskbarx_exe.is_none() && found_x.is_some() {
                b.taskbarx_exe = found_x;
                touched = true;
            }
            if b.tt_exe.is_none() && found_tt.is_some() {
                b.tt_exe = found_tt;
                touched = true;
            }
            if touched {
                let _ = fs::write(
                    legacy_backup_path(),
                    serde_json::to_string_pretty(&b).unwrap_or_default(),
                );
            }
        }
    } else {
        let lnk_existed = legacy_startup_lnk().map(|p| p.exists()).unwrap_or(false);
        if lnk_existed {
            if let Some(src) = legacy_startup_lnk() {
                let dst = dir.join(LEGACY_LNK_NAME);
                if let Err(e) = fs::copy(&src, &dst) {
                    rep.errors.push(format!("备份 TaskbarX.lnk 失败：{e}"));
                }
            }
        }
        let run_val = read_sz(RUN_KEY, LEGACY_RUN_NAME);
        let backup = LegacyBackup {
            taken_over: true,
            taken_over_at: config::now_string(),
            restored: false,
            startup_lnk_existed: lnk_existed,
            run_value_existed: run_val.is_some(),
            run_value: run_val,
            taskbarx_exe: found_x,
            tt_exe: found_tt,
        };
        if let Err(e) = fs::write(
            legacy_backup_path(),
            serde_json::to_string_pretty(&backup).unwrap_or_default(),
        ) {
            rep.errors.push(format!("写入旧工具备份记录失败：{e}"));
        }
    }

    if let Some(lnk) = legacy_startup_lnk() {
        if lnk.exists() {
            match fs::remove_file(&lnk) {
                Ok(_) => rep.removed_startup_lnk = true,
                Err(e) => rep.errors.push(format!("移除 TaskbarX 启动项失败：{e}")),
            }
        }
    }
    if read_sz(RUN_KEY, LEGACY_RUN_NAME).is_some() {
        match delete_value(RUN_KEY, LEGACY_RUN_NAME) {
            Ok(_) => rep.removed_run_value = true,
            Err(e) => rep.errors.push(e),
        }
    }
    for name in ["TaskbarX.exe", "TaskbarX Configurator.exe", "7+ Taskbar Tweaker.exe"] {
        let n = win::kill_processes(name);
        if n > 0 {
            rep.killed.push(format!("{name} × {n}"));
        }
    }
    thread::sleep(Duration::from_millis(350));
    config::log_line(&format!(
        "takeover: killed={:?} lnk_removed={} run_removed={} errors={:?}",
        rep.killed, rep.removed_startup_lnk, rep.removed_run_value, rep.errors
    ));
    rep
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RestoreReport {
    pub restored_startup_lnk: bool,
    pub restored_run_value: bool,
    pub removed_our_autostart: bool,
    pub restarted: Vec<String>,
    pub errors: Vec<String>,
}

/// Put the old tools' autostart entries back and remove our own autostart so
/// the next sign-in returns to the previous setup.
pub fn restore_legacy() -> RestoreReport {
    let mut rep = RestoreReport::default();
    let Some(backup) = legacy_backup() else {
        rep.errors.push("没有找到旧工具备份，无法恢复".into());
        return rep;
    };
    if backup.startup_lnk_existed {
        let src = legacy_backup_dir().join(LEGACY_LNK_NAME);
        let Some(dst) = legacy_startup_lnk() else {
            rep.errors.push("找不到当前用户的启动文件夹".into());
            return rep;
        };
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        match fs::copy(&src, &dst) {
            Ok(_) => rep.restored_startup_lnk = true,
            Err(e) => rep.errors.push(format!("恢复 TaskbarX 启动项失败：{e}")),
        }
    }
    if backup.run_value_existed {
        if let Some(v) = &backup.run_value {
            match write_sz(RUN_KEY, LEGACY_RUN_NAME, v) {
                Ok(_) => rep.restored_run_value = true,
                Err(e) => rep.errors.push(e),
            }
        }
    }
    match delete_value(RUN_KEY, APP_RUN_NAME) {
        Ok(_) => rep.removed_our_autostart = true,
        Err(e) => rep.errors.push(e),
    }
    // Leave large-icon mode so the restored full 7+ Taskbar Tweaker can run
    // normally instead of being replaced by our Hook.
    if large_icons_managed() || large_icon_mode_registry() {
        stop_tt();
        restore_helper_settings();
        let _ = write_dword(TT_OPTIONS, "w10_large_icons", 0);
        let _ = crate::hook_client::sync(false, None);
        let _ = write_dword(STUDIO_KEY, "TaskbarLargeIcons", 0);
    }
    // Bring the old tools back right away instead of waiting for next sign-in.
    // If the autostart entry is a shortcut with custom arguments, launching the
    // exe directly is still enough for the default configuration of both apps.
    if let Some(p) = backup.taskbarx_exe.as_deref() {
        if Path::new(p).exists() && !win::process_running("TaskbarX.exe") {
            if win::spawn_detached(p, &[]) {
                rep.restarted.push("TaskbarX".into());
                thread::sleep(Duration::from_millis(250));
            }
        }
    }
    if let Some(p) = backup.tt_exe.as_deref() {
        if Path::new(p).exists() && !win::process_running("7+ Taskbar Tweaker.exe") {
            if win::spawn_detached(p, &[]) {
                rep.restarted.push("7+ Taskbar Tweaker".into());
            }
        }
    }
    let mut b = backup;
    b.restored = true;
    let _ = fs::write(
        legacy_backup_path(),
        serde_json::to_string_pretty(&b).unwrap_or_default(),
    );
    rep
}
