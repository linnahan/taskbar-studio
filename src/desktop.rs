//! Live desktop icon sizing through the shell's `IFolderView2` interface.
//!
//! Explorer owns the desktop icon view. Writing `Bags\1\Desktop\IconSize` alone
//! only takes effect after Explorer restarts; asking the active desktop view to
//! apply the size is immediate and keeps the registry value as the persisted
//! copy. All COM work happens on a short-lived STA thread so the UI thread never
//! has to care about apartment state.
#![allow(dead_code)]

use windows::core::Interface;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider, CLSCTX_LOCAL_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    FOLDERVIEWMODE, IFolderView2, IShellBrowser, IShellWindows, ShellWindows, SID_STopLevelBrowser,
    SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, SendMessageTimeoutW, SMTO_ABORTIFHUNG,
};

fn with_desktop_view<T: Send + 'static>(
    f: impl FnOnce(&IFolderView2) -> windows::core::Result<T> + Send + 'static,
) -> Option<T> {
    std::thread::spawn(move || {
        let init_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        if !init_ok {
            return None;
        }
        let result = (|| -> windows::core::Result<T> {
            unsafe {
                let shell_windows: IShellWindows =
                    CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
                let mut hwnd: i32 = 0;
                let loc = VARIANT::default();
                let root = VARIANT::default();
                let disp = shell_windows.FindWindowSW(
                    &loc,
                    &root,
                    SWC_DESKTOP,
                    &mut hwnd,
                    SWFO_NEEDDISPATCH,
                )?;
                let provider: IServiceProvider = disp.cast()?;
                let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
                let view = browser.QueryActiveShellView()?;
                let folder: IFolderView2 = view.cast()?;
                f(&folder)
            }
        })();
        if let Err(e) = &result {
            #[cfg(debug_assertions)]
            eprintln!("desktop view COM step failed: {e:?}");
        }
        let result = result.ok();
        unsafe { CoUninitialize() };
        result
    })
    .join()
    .ok()
    .flatten()
}

/// Ask the live desktop view for its current icon pixel size.
pub fn current_icon_size() -> Option<u32> {
    with_desktop_view(|view| unsafe {
        let mut mode = FOLDERVIEWMODE(0);
        let mut size: i32 = 0;
        view.GetViewModeAndIconSize(&mut mode, &mut size)?;
        Ok(size as u32)
    })
}

/// Apply an icon size to the live desktop view, keeping its current view mode.
/// Returns true when Explorer accepted the change immediately.
pub fn apply_icon_size(size: u32) -> bool {
    let size = size.clamp(16, 256) as i32;
    let ok = with_desktop_view(move |view| unsafe {
        let mut mode = FOLDERVIEWMODE(0);
        let mut current: i32 = 0;
        view.GetViewModeAndIconSize(&mut mode, &mut current)?;
        view.SetViewModeAndIconSize(mode, size)?;
        Ok(())
    })
    .is_some();
    if ok {
        // Changing the view size makes Explorer re-evaluate its label layout and
        // it may set LVS_EX_HIDELABELS again. Keep names visible.
        let list = desktop_listview();
        if !list.is_null() {
            clear_hidden_labels(list);
        }
    }
    ok
}

// ---------------------------------------------------------------------------
// Desktop icon spacing (LVM_GETITEMSPACING / LVM_SETICONSPACING)
// ---------------------------------------------------------------------------

const LVM_GETITEMSPACING: u32 = 0x1000 + 51;
const LVM_SETICONSPACING: u32 = 0x1000 + 53;
const LVM_ARRANGE: u32 = 0x1000 + 22;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1000 + 54;
const LVM_GETEXTENDEDLISTVIEWSTYLE: u32 = 0x1000 + 55;
/// `LVS_EX_HIDELABELS`: Explorer sets this when the icon spacing is too tight
/// for the labels. With compact spacing it can stick even after the spacing is
/// raised again, leaving nameless icons until the flag is cleared explicitly.
const LVS_EX_HIDELABELS: usize = 0x0002_0000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn listview_in(defview: HWND) -> HWND {
    if defview.is_null() {
        return std::ptr::null_mut();
    }
    let class = wide("SysListView32");
    let title = wide("FolderView");
    unsafe { FindWindowExW(defview, std::ptr::null_mut(), class.as_ptr(), title.as_ptr()) }
}

unsafe extern "system" fn enum_defview(hwnd: HWND, lparam: LPARAM) -> windows_sys::Win32::Foundation::BOOL {
    let class = wide("SHELLDLL_DefView");
    let defview = FindWindowExW(hwnd, std::ptr::null_mut(), class.as_ptr(), std::ptr::null());
    if !defview.is_null() {
        let list = listview_in(defview);
        if !list.is_null() {
            *(lparam as *mut HWND) = list;
            return 0;
        }
    }
    1
}

/// Locate the desktop's `SysListView32`. `Progman` is preferred on Windows 10;
/// on some builds the view lives under a `WorkerW` window instead, so fall back
/// to enumerating top-level windows for a `SHELLDLL_DefView` child.
fn desktop_listview() -> HWND {
    unsafe {
        let progman = wide("Progman");
        let pm = FindWindowW(progman.as_ptr(), std::ptr::null());
        if !pm.is_null() {
            let class = wide("SHELLDLL_DefView");
            let defview = FindWindowExW(pm, std::ptr::null_mut(), class.as_ptr(), std::ptr::null());
            let list = listview_in(defview);
            if !list.is_null() {
                return list;
            }
        }
        let mut found: HWND = std::ptr::null_mut();
        EnumWindows(Some(enum_defview), &mut found as *mut HWND as LPARAM);
        found
    }
}

fn send_listview(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    let mut result: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(hwnd, msg, wparam, lparam, SMTO_ABORTIFHUNG, 1200, &mut result)
    };
    (ok != 0).then_some(result as LRESULT)
}

/// Current desktop item spacing in physical pixels: (horizontal, vertical).
pub fn current_spacing() -> Option<(u32, u32)> {
    let list = desktop_listview();
    if list.is_null() {
        return None;
    }
    let raw = send_listview(list, LVM_GETITEMSPACING, 0, 0)? as u32;
    let cx = raw & 0xFFFF;
    let cy = (raw >> 16) & 0xFFFF;
    (cx > 0 && cy > 0).then_some((cx, cy))
}

/// Ask the live desktop list view to use the given spacing in physical pixels.
/// `LVM_SETICONSPACING` expects horizontal in the low word and vertical in the
/// high word; `LVM_ARRANGE` re-lays the icons out immediately.
pub fn apply_spacing(horizontal_px: u32, vertical_px: u32) -> bool {
    let list = desktop_listview();
    if list.is_null() {
        return false;
    }
    let h = horizontal_px.clamp(32, 400);
    let v = vertical_px.clamp(32, 400);
    let lparam = ((v << 16) | (h & 0xFFFF)) as LPARAM;
    if send_listview(list, LVM_SETICONSPACING, 0, lparam).is_none() {
        return false;
    }
    let _ = send_listview(list, LVM_ARRANGE, 0, 0);
    clear_hidden_labels(list);
    true
}

/// Ask the desktop list view to stop suppressing icon captions.
fn clear_hidden_labels(list: HWND) {
    let _ = send_listview(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_HIDELABELS, 0);
}

/// True when the desktop list view currently has `LVS_EX_HIDELABELS` set.
/// Used by CLI diagnostics only.
pub fn labels_hidden() -> Option<bool> {
    let list = desktop_listview();
    if list.is_null() {
        return None;
    }
    let ex = send_listview(list, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0)? as usize;
    Some(ex & LVS_EX_HIDELABELS != 0)
}

/// System DPI used by desktop icon metrics (logical spacing unit is 15 per DIP).
pub fn desktop_dpi() -> u32 {
    crate::tweaks::read_dword(r"Control Panel\Desktop\WindowMetrics", "AppliedDPI")
        .filter(|d| (72..=480).contains(d))
        .unwrap_or(96)
}
