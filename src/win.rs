//! Small Win32 helpers used by the engine and the UI. Everything here is
//! deliberately narrow and explicit; no third-party shell libraries.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::thread;
use std::time::Duration;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM,
    LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, GetDoubleClickTime};
use windows_sys::Win32::UI::Shell::{
    SHAppBarMessage, Shell_NotifyIconW, APPBARDATA, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
    NIM_ADD, NIM_DELETE, NIM_SETVERSION, NIF_ICON, NIF_MESSAGE, NIF_TIP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    EnumChildWindows, EnumWindows, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetParent, GetWindow,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, LoadImageW, PostMessageW,
    RegisterClassW, SendMessageTimeoutW, SetForegroundWindow, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, TrackPopupMenu, UnregisterClassW, WindowFromPoint, WNDCLASSW,
    GWL_EXSTYLE, GW_CHILD, GW_HWNDNEXT, HWND_BROADCAST, IMAGE_ICON, LWA_ALPHA, MB_ICONERROR,
    MB_OK, MF_STRING, MessageBoxW, SMTO_ABORTIFHUNG, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNOACTIVATE, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_SETTINGCHANGE, WS_EX_APPWINDOW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

pub const WM_APP: u32 = 0x8000;
pub const WM_TRAY: u32 = WM_APP + 20;
pub const WM_APP_MOUSE: u32 = WM_APP + 21;
pub const WM_APP_CMD: u32 = WM_APP + 22;

pub const MOUSE_MID: usize = 1;
pub const MOUSE_DBL: usize = 2;
pub const MOUSE_WHEEL_UP: usize = 3;
pub const MOUSE_WHEEL_DOWN: usize = 4;

/// Opt into per-monitor DPI awareness at runtime. A manifest-based approach
/// produced an invalid side-by-side configuration in our resource build, so
/// this is done once at process start instead.
pub fn init_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Create a named mutex. Returns its handle when this process is the first
/// instance, or None when another instance already owns the name.
pub fn try_single_instance(name: &str) -> Option<HANDLE> {
    unsafe {
        SetLastError(0);
        let h = CreateMutexW(std::ptr::null(), 1, wide(name).as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            None
        } else {
            Some(h)
        }
    }
}

/// Minimal blocking error box (used when the GUI cannot start at all).
pub fn message_box(title: &str, text: &str) {
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn rect_w(r: &RECT) -> i32 {
    r.right - r.left
}

pub fn local_time_string() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }
}
pub fn rect_h(r: &RECT) -> i32 {
    r.bottom - r.top
}
pub fn contains(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
pub fn intersects(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

pub fn window_rect(hwnd: HWND) -> Option<RECT> {
    if hwnd.is_null() {
        return None;
    }
    let mut r: RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(hwnd, &mut r) } != 0 {
        Some(r)
    } else {
        None
    }
}

pub fn class_of(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn title_of(hwnd: HWND) -> String {
    if hwnd.is_null() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 2];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn find_window(class: &str, title: Option<&str>) -> HWND {
    let c = wide(class);
    let t = title.map(wide);
    unsafe {
        FindWindowW(
            c.as_ptr(),
            t.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
        )
    }
}

pub fn is_window(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindow(hwnd) } != 0
}

pub fn is_visible(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } != 0
}

pub fn is_minimized(hwnd: HWND) -> bool {
    !hwnd.is_null() && unsafe { IsIconic(hwnd) } != 0
}

/// Enumerate all direct child windows.
pub fn children(parent: HWND) -> Vec<HWND> {
    let mut out: Vec<HWND> = Vec::new();
    unsafe {
        let mut c = GetWindow(parent, GW_CHILD);
        while !c.is_null() {
            out.push(c);
            c = GetWindow(c, GW_HWNDNEXT);
        }
    }
    out
}

pub fn top_windows() -> Vec<HWND> {
    let mut out: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l as *mut Vec<HWND>);
        v.push(h);
        1
    }
    unsafe {
        EnumWindows(Some(cb), &mut out as *mut _ as LPARAM);
    }
    out
}

pub fn parent(hwnd: HWND) -> HWND {
    unsafe { GetParent(hwnd) }
}

pub fn foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}

pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            &mut cloaked as *mut _ as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

pub fn window_exstyle(hwnd: HWND) -> u32 {
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

pub fn is_tool_window(hwnd: HWND) -> bool {
    window_exstyle(hwnd) & (WS_EX_TOOLWINDOW as u32) != 0
}

/// Monitor rectangle for a window (nearest monitor).
pub fn monitor_rect_for_window(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        monitor_info(mon)
    }
}

pub fn primary_monitor_rect() -> Option<RECT> {
    unsafe {
        let pt = POINT { x: 0, y: 0 };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        monitor_info(mon)
    }
}

unsafe fn monitor_info(mon: *mut std::ffi::c_void) -> Option<RECT> {
    if mon.is_null() {
        return None;
    }
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) != 0 {
        Some(mi.rcMonitor)
    } else {
        None
    }
}

/// Move a child window using parent-relative coordinates. `SWP_ASYNCWINDOWPOS`
/// is used so a busy Explorer never blocks our animation tick.
pub fn set_child_position(hwnd: HWND, x: i32, y: i32, async_pos: bool) {
    let mut flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING;
    if async_pos {
        flags |= SWP_ASYNCWINDOWPOS;
    }
    unsafe {
        SetWindowPos(hwnd, std::ptr::null_mut(), x, y, 0, 0, flags);
    }
}

/// Client-area origin of a parent in screen coordinates.
pub fn client_origin(hwnd: HWND) -> POINT {
    #[link(name = "user32")]
    extern "system" {
        fn ClientToScreen(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
    }
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        ClientToScreen(hwnd, &mut pt);
    }
    pt
}

// ---------------------------------------------------------------------------
// SetWindowCompositionAttribute accent (taskbar tint / blur / acrylic)
// ---------------------------------------------------------------------------

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WinCompAttrData {
    attribute: i32,
    data: *mut std::ffi::c_void,
    size_of_data: usize,
}

type SetWcaFn = unsafe extern "system" fn(HWND, *mut WinCompAttrData) -> i32;

fn set_wca() -> Option<SetWcaFn> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let mutex = wide("user32.dll");
    unsafe {
        let mut h = GetModuleHandleW(mutex.as_ptr());
        if h.is_null() {
            h = LoadLibraryW(mutex.as_ptr());
        }
        if h.is_null() {
            return None;
        }
        let name = b"SetWindowCompositionAttribute\0";
        let p = GetProcAddress(h, name.as_ptr());
        if p.is_none() {
            None
        } else {
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWcaFn>(p.unwrap()))
        }
    }
}

/// `state` is the undocumented ACCENT_STATE (0 = disabled, 1 gradient,
/// 2 transparent gradient, 3 blur behind, 4 acrylic). `color` is 0xAABBGGRR.
pub fn set_accent(hwnd: HWND, state: i32, color: u32) -> bool {
    let Some(f) = set_wca() else { return false };
    if hwnd.is_null() {
        return false;
    }
    let mut policy = AccentPolicy {
        accent_state: state,
        accent_flags: if state == 0 { 0 } else { 2 },
        gradient_color: color,
        animation_id: 0,
    };
    let mut data = WinCompAttrData {
        attribute: 19, // WCA_ACCENT_POLICY
        data: &mut policy as *mut _ as *mut std::ffi::c_void,
        size_of_data: std::mem::size_of::<AccentPolicy>(),
    };
    unsafe { f(hwnd, &mut data) != 0 }
}

pub fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

// ---------------------------------------------------------------------------
// shell / autohide / broadcast
// ---------------------------------------------------------------------------

/// True when the shell reports that the taskbar is set to auto-hide.
pub fn taskbar_autohide() -> bool {
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        let state = SHAppBarMessage(4 /* ABM_GETSTATE */, &mut abd) as u32;
        state & 1 /* ABS_AUTOHIDE */ != 0
    }
}

pub fn broadcast_setting_change(kind: &str) {
    let w = wide(kind);
    let mut result: usize = 0;
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            w.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            150,
            &mut result,
        );
    }
}

// ---------------------------------------------------------------------------
// processes
// ---------------------------------------------------------------------------

pub fn process_snapshot() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == -1isize as HANDLE {
            return out;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let name = from_wide(&pe.szExeFile);
                out.push((pe.th32ProcessID, name));
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// Case-insensitive check whether a process with this image name is running.
pub fn process_running(exe_name: &str) -> bool {
    let needle = exe_name.to_ascii_lowercase();
    process_snapshot()
        .iter()
        .any(|(_, n)| n.to_ascii_lowercase() == needle)
}

/// Full image path of the first running process with the given exe name.
pub fn process_exe_path(exe_name: &str) -> Option<String> {
    let needle = exe_name.to_ascii_lowercase();
    for (pid, name) in process_snapshot() {
        if name.to_ascii_lowercase() != needle {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                continue;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok != 0 && len > 0 {
                return Some(String::from_utf16_lossy(&buf[..len as usize]));
            }
        }
    }
    None
}

/// Terminate all processes with the given image name (case-insensitive).
/// Returns the number of processes successfully terminated.
pub fn kill_processes(exe_name: &str) -> usize {
    let needle = exe_name.to_ascii_lowercase();
    let mut killed = 0;
    for (pid, name) in process_snapshot() {
        if name.to_ascii_lowercase() != needle {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if !h.is_null() {
                if TerminateProcess(h, 1) != 0 {
                    killed += 1;
                }
                CloseHandle(h);
            }
        }
    }
    killed
}

pub fn spawn_detached(exe: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    // GUI processes (explorer, taskmgr) should not inherit a console window.
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn().is_ok()
}

/// Find the eframe UI window, regardless of which process owns it.
///
/// The core and the UI are separate processes now, so the tray in the core
/// must be able to locate (or launch) a UI owned by another process.
pub fn find_gui_window_any() -> HWND {
    let mut found: HWND = std::ptr::null_mut();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let ctx = &mut *(l as *mut FindCtx);
        let cls = class_of(h);
        let title = title_of(h);
        if cls != "TaskbarStudioHost"
            && cls != "#32770"
            && title.trim() == "Taskbar Studio"
        {
            ctx.found = h;
            return 0;
        }
        1
    }
    struct FindCtx {
        found: HWND,
    }
    let mut ctx = FindCtx { found: std::ptr::null_mut() };
    unsafe {
        EnumWindows(Some(cb), &mut ctx as *mut _ as LPARAM);
    }
    found = ctx.found;
    found
}

/// Find the hidden core window (class `TaskbarStudioHost`).
pub fn find_core_window() -> HWND {
    unsafe { FindWindowW(wide("TaskbarStudioHost").as_ptr(), std::ptr::null()) }
}

/// Bring a UI window owned by any process to the foreground.
pub fn focus_window(hwnd: HWND) {
    if !hwnd.is_null() {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

/// Find the UI window (kept as the generic helper used by the UI process).
pub fn find_gui_window() -> HWND {
    find_gui_window_any()
}

pub fn show_gui_window() {
    let hwnd = find_gui_window();
    if !hwnd.is_null() {
        focus_window(hwnd);
    }
}

/// Ask Explorer to recompute the taskbar button layout.
///
/// Explorer normally recomputes the button list only when a taskbar button is
/// added or removed. Changing the metric hook alone (or sending the private
/// refresh message) updates icons but can leave every button at its old size
/// until some unrelated window opens or closes. A tiny, nearly transparent
/// popup window that lives for a few hundred milliseconds gives the taskbar a
/// real add/remove event, so a large-icon toggle takes effect immediately and
/// deterministically. The window never activates and never enters Alt+Tab's
/// foreground history.
pub fn trigger_taskbar_relayout() {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("TaskbarStudioRelayout");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(DefWindowProcW);
        wc.hInstance = hinst;
        wc.lpszClassName = class.as_ptr();
        let atom = RegisterClassW(&wc);
        let sw = GetSystemMetrics(0);
        let sh = GetSystemMetrics(1);
        let title = wide("Taskbar Studio");
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            class.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            sw - 220,
            sh - 180,
            120,
            40,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        );
        if !hwnd.is_null() {
            SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            thread::sleep(Duration::from_millis(260));
            DestroyWindow(hwnd);
            thread::sleep(Duration::from_millis(160));
        }
        if atom != 0 {
            UnregisterClassW(class.as_ptr(), hinst);
        }
    }
}

pub fn hide_gui_window() {
    let hwnd = find_gui_window();
    if !hwnd.is_null() {
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

pub fn set_dark_title(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let on: i32 = 1;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            20, // DWMWA_USE_IMMERSIVE_DARK_MODE (Win10 2004+)
            &on as *const _ as *const std::ffi::c_void,
            4,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            19, // pre-2004 fallback
            &on as *const _ as *const std::ffi::c_void,
            4,
        );
    }
}

// ---------------------------------------------------------------------------
// keyboard / mouse synthesis
// ---------------------------------------------------------------------------

pub const VK_LWIN: u8 = 0x5B;
pub const VK_CONTROL: u8 = 0x11;
pub const VK_ESCAPE: u8 = 0x1B;
pub const VK_LEFT: u8 = 0x25;
pub const VK_RIGHT: u8 = 0x27;
pub const VK_VOLUME_MUTE: u8 = 0xAD;
pub const VK_VOLUME_DOWN: u8 = 0xAE;
pub const VK_VOLUME_UP: u8 = 0xAF;
const KEYEVENTF_KEYUP: u32 = 0x0002;

pub fn key_tap(vk: u8) {
    unsafe {
        keybd_event(vk, 0, 0, 0);
        thread::sleep(Duration::from_millis(12));
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
    }
}

pub fn combo(mods: &[u8], key: u8) {
    for m in mods {
        unsafe {
            keybd_event(*m, 0, 0, 0);
        }
        thread::sleep(Duration::from_millis(14));
    }
    unsafe {
        keybd_event(key, 0, 0, 0);
    }
    thread::sleep(Duration::from_millis(18));
    unsafe {
        keybd_event(key, 0, KEYEVENTF_KEYUP, 0);
    }
    for m in mods.iter().rev() {
        thread::sleep(Duration::from_millis(12));
        unsafe {
            keybd_event(*m, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

pub fn show_desktop() {
    combo(&[VK_LWIN], b'D');
}

pub fn open_start_menu() {
    // Ctrl+Esc always opens the Start menu without toggling it closed when
    // another Win-key chord is in flight.
    combo(&[VK_CONTROL], VK_ESCAPE);
}

pub fn open_task_manager() {
    spawn_detached("taskmgr.exe", &[]);
}

pub fn toggle_mute() {
    key_tap(VK_VOLUME_MUTE);
}

pub fn volume_step(up: bool) {
    key_tap(if up { VK_VOLUME_UP } else { VK_VOLUME_DOWN });
}

pub fn switch_desktop(left: bool) {
    combo(&[VK_LWIN, VK_CONTROL], if left { VK_LEFT } else { VK_RIGHT });
}

pub fn double_click_time_ms() -> u32 {
    unsafe { GetDoubleClickTime() }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

/// Topmost window at screen point, plus its root ancestor if any.
pub fn window_at_point(x: i32, y: i32) -> HWND {
    let pt = POINT { x, y };
    unsafe { WindowFromPoint(pt) }
}

// ---------------------------------------------------------------------------
// tray icon
// ---------------------------------------------------------------------------

pub struct TrayIcon {
    hwnd: HWND,
    id: u32,
}

impl TrayIcon {
    pub fn add(hwnd: HWND, id: u32, tip: &str) -> Option<TrayIcon> {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = id;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = app_icon(unsafe { GetSystemMetrics(49) }, unsafe { GetSystemMetrics(50) });
        let t = wide(tip);
        let n = t.len().saturating_sub(1).min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&t[..n]);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 };
        if !ok {
            return None;
        }
        // Use the modern callback layout (lParam low word = message).
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe {
            Shell_NotifyIconW(NIM_SETVERSION, &nid);
        }
        Some(TrayIcon { hwnd, id })
    }

    pub fn delete(&self) {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = self.hwnd;
        nid.uID = self.id;
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

pub fn app_icon(cx: i32, cy: i32) -> *mut std::ffi::c_void {
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    if !hinst.is_null() {
        let icon = unsafe {
            LoadImageW(
                hinst,
                1usize as *const u16,
                IMAGE_ICON,
                cx.max(16),
                cy.max(16),
                0,
            )
        };
        if !icon.is_null() {
            return icon;
        }
    }
    // Fallback: stock application icon.
    #[link(name = "user32")]
    extern "system" {
        fn LoadIconW(hInstance: *mut std::ffi::c_void, lpIconName: *const u16) -> *mut std::ffi::c_void;
    }
    unsafe { LoadIconW(std::ptr::null_mut(), 32512usize as *const u16) }
}

/// Show a Win32 popup menu at the cursor. Returns the chosen command id (0 if
/// dismissed). `items` are (id, label, separator_after).
pub fn popup_menu(hwnd: HWND, items: &[(u32, &str, bool)]) -> u32 {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return 0;
        }
        for (id, label, sep) in items {
            let w = wide(label);
            AppendMenuW(menu, MF_STRING, *id as usize, w.as_ptr());
            if *sep {
                AppendMenuW(menu, 0x800 /* MF_SEPARATOR */, 0, std::ptr::null());
            }
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as u32;
        PostMessageW(hwnd, 0, 0, 0); // WM_NULL: dismisses menu correctly
        DestroyMenu(menu);
        cmd
    }
}

/// Convert a file path into a short exe name for process matching.
pub fn exe_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

// re-export a couple of types for other modules
pub use windows_sys::Win32::UI::WindowsAndMessaging::{HHOOK, MSLLHOOKSTRUCT};
pub type _Unused = (GUID, WPARAM, LRESULT, HANDLE);
