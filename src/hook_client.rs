//! Built-in taskbar large-icon support.
//!
//! Taskbar Studio ships `TaskbarStudioHook.dll`, a small self-contained
//! Explorer plugin written for this project. It patches the `MulDiv` import
//! that Explorer's taskbar uses to compute its 24 px button metric, and asks
//! the taskbar to rebuild itself through its private refresh message. The
//! approach follows the behaviour documented by the open-source
//! 7+ Taskbar Tweaker project (`w10_large_icons`); the implementation here is
//! ours and does not need 7+ Taskbar Tweaker installed or running.
//!
//! The plugin is copied out of the executable into the per-user data folder
//! under a versioned name (so an upgrade never fights a loaded DLL), injected
//! into the running Explorer process, and told to enable or disable itself via
//! window messages. It also watches this process and reverts the taskbar if
//! Taskbar Studio exits unexpectedly.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type HWND = *mut c_void;
type HANDLE = *mut c_void;
type BOOL = i32;
type DWORD = u32;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;

/// Must match the window class created in `hook/src/lib.rs`; the suffix is
/// the ABI version of the injected plugin.
const HOOK_CLASS: &str = "TaskbarStudioHookWnd_v4";
const WM_HOOK_SET: u32 = 0x8000 + 1;
const WM_HOOK_STATE: u32 = 0x8000 + 2;
const WM_HOOK_WATCH: u32 = 0x8000 + 4;
const WM_HOOK_OWNER: u32 = 0x8000 + 5;
const SMTO_ABORTIFHUNG: u32 = 0x0002;
const PROCESS_RIGHTS: u32 = 0x0002 | 0x0400 | 0x0008 | 0x0020 | 0x0010;
const MEM_COMMIT_RESERVE: u32 = 0x1000 | 0x2000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_READWRITE: u32 = 0x04;
const WAIT_TIMEOUT: u32 = 0x102;
const HOOK_DLL: &[u8] = include_bytes!("../hook/TaskbarStudioHook.dll");

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    fn VirtualAllocEx(h: HANDLE, addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    fn VirtualFreeEx(h: HANDLE, addr: *mut c_void, size: usize, kind: u32) -> BOOL;
    fn WriteProcessMemory(h: HANDLE, addr: *mut c_void, buf: *const c_void, size: usize, written: *mut usize) -> BOOL;
    fn CreateRemoteThread(
        h: HANDLE,
        attrs: *mut c_void,
        stack: usize,
        start: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        param: *mut c_void,
        flags: u32,
        tid: *mut u32,
    ) -> HANDLE;
    fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    fn CloseHandle(h: HANDLE) -> BOOL;
    fn GetModuleHandleW(name: *const u16) -> HANDLE;
    fn GetProcAddress(h: HANDLE, name: *const u8) -> *mut c_void;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn SendMessageTimeoutW(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> LRESULT;
}

#[derive(Debug, Clone, Default)]
pub struct HookSync {
    pub present: bool,
    pub enabled: bool,
    pub owner: u32,
    pub error: Option<String>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn find_hook_window() -> HWND {
    let class = wide(HOOK_CLASS);
    unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) }
}

fn send(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<usize> {
    let mut out: usize = 0;
    let ok = unsafe {
        SendMessageTimeoutW(
            hwnd,
            msg,
            wp,
            lp,
            SMTO_ABORTIFHUNG,
            1500,
            &mut out,
        )
    };
    (ok != 0).then_some(out)
}

fn query_at(hwnd: HWND) -> (bool, u32, Option<String>) {
    let state = send(hwnd, WM_HOOK_STATE, 0, 0);
    let owner = send(hwnd, WM_HOOK_OWNER, 0, 0);
    let mut err = None;
    if state.is_none() {
        err = Some("Hook 窗口无响应".to_string());
    }
    (
        state.map(|v| v != 0).unwrap_or(false),
        owner.unwrap_or(0) as u32,
        err,
    )
}

/// Read-only snapshot of the injected plugin. Never injects anything.
pub fn query() -> HookSync {
    let hwnd = find_hook_window();
    if hwnd.is_null() {
        return HookSync::default();
    }
    let (enabled, owner, error) = query_at(hwnd);
    HookSync {
        present: true,
        enabled,
        owner,
        error,
    }
}

fn hook_dll_path() -> PathBuf {
    crate::config::data_dir()
        .join("hook")
        .join(format!("TaskbarStudioHook-{}.dll", env!("CARGO_PKG_VERSION")))
}

fn ensure_dll_file() -> Result<PathBuf, String> {
    let path = hook_dll_path();
    let up_to_date = std::fs::metadata(&path)
        .map(|m| m.is_file() && m.len() == HOOK_DLL.len() as u64)
        .unwrap_or(false);
    if !up_to_date {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("无法创建 Hook 目录：{e}"))?;
        }
        std::fs::write(&path, HOOK_DLL).map_err(|e| format!("无法写入 Hook 模块：{e}"))?;
    }
    Ok(path)
}

unsafe fn remote_load_library(hwnd: HWND, path: &Path) -> Result<(), String> {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 {
        return Err("找不到资源管理器进程".to_string());
    }
    let process = OpenProcess(PROCESS_RIGHTS, 0, pid);
    if process.is_null() {
        return Err(format!(
            "无法打开资源管理器进程（错误 {}）",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ));
    }
    let result = (|| -> Result<(), String> {
        let wide_path = wide(&path.to_string_lossy());
        let bytes = wide_path.len() * std::mem::size_of::<u16>();
        let remote = VirtualAllocEx(process, std::ptr::null_mut(), bytes, MEM_COMMIT_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            return Err("无法在资源管理器内分配内存".to_string());
        }
        let mut written = 0usize;
        let ok = WriteProcessMemory(process, remote, wide_path.as_ptr() as *const c_void, bytes, &mut written);
        if ok == 0 || written != bytes {
            VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            return Err("无法向资源管理器写入 Hook 路径".to_string());
        }
        let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        let load_library = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
        if load_library.is_null() {
            VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            return Err("找不到 LoadLibraryW".to_string());
        }
        let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load_library);
        let thread = CreateRemoteThread(process, std::ptr::null_mut(), 0, Some(start), remote, 0, std::ptr::null_mut());
        if thread.is_null() {
            VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            return Err("无法在资源管理器内启动加载线程".to_string());
        }
        let wait = WaitForSingleObject(thread, 5000);
        CloseHandle(thread);
        VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        if wait == WAIT_TIMEOUT {
            return Err("注入等待超时".to_string());
        }
        Ok(())
    })();
    CloseHandle(process);
    result
}

fn try_inject() -> Result<HWND, String> {
    // Do not hammer Explorer when injection is not possible (e.g. a protected
    // process); a failed attempt is retried after a short cool-down.
    static LAST_FAIL: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    if let Ok(guard) = LAST_FAIL.lock() {
        if let Some((at, err)) = guard.as_ref() {
            if at.elapsed() < Duration::from_secs(3) {
                return Err(err.clone());
            }
        }
    }
    let result = (|| -> Result<HWND, String> {
        let path = ensure_dll_file()?;
        let tray_class = wide("Shell_TrayWnd");
        let tray = unsafe { FindWindowW(tray_class.as_ptr(), std::ptr::null()) };
        if tray.is_null() {
            return Err("未找到任务栏窗口".to_string());
        }
        unsafe { remote_load_library(tray, &path)? };
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            let hwnd = find_hook_window();
            if !hwnd.is_null() {
                return Ok(hwnd);
            }
        }
        Err("Hook 模块已注入，但未创建控制窗口".to_string())
    })();
    match &result {
        Ok(_) => {
            if let Ok(mut guard) = LAST_FAIL.lock() {
                *guard = None;
            }
        }
        Err(e) => {
            if let Ok(mut guard) = LAST_FAIL.lock() {
                *guard = Some((Instant::now(), e.clone()));
            }
        }
    }
    result
}

/// Make the plugin state match `enabled`.
///
/// * `watch_pid` is supplied by the resident core so the plugin can revert the
///   taskbar if the core disappears. Leave it `None` for one-off CLI calls.
/// * Messages are only sent when something actually differs. In the steady
///   state this is just a `FindWindowW` plus two cheap queries, and crucially
///   no taskbar rebuild is requested (repeated rebuilds look like flicker).
pub fn sync(enabled: bool, watch_pid: Option<u32>) -> HookSync {
    let mut hwnd = find_hook_window();
    if hwnd.is_null() && !enabled {
        return HookSync::default();
    }
    if hwnd.is_null() {
        match try_inject() {
            Ok(h) => hwnd = h,
            Err(e) => {
                return HookSync {
                    present: false,
                    enabled: false,
                    owner: 0,
                    error: Some(e),
                }
            }
        }
    }
    let (mut state, mut owner, mut err) = query_at(hwnd);
    if enabled && watch_pid.is_some() && owner != watch_pid.unwrap() {
        send(hwnd, WM_HOOK_WATCH, watch_pid.unwrap() as usize, 0);
        owner = send(hwnd, WM_HOOK_OWNER, 0, 0).unwrap_or(0) as u32;
    }
    if enabled && !state {
        if send(hwnd, WM_HOOK_SET, 1, 0).is_none() {
            err = Some("启用 Hook 超时".to_string());
        }
        crate::win::trigger_taskbar_relayout();
        state = send(hwnd, WM_HOOK_STATE, 0, 0).map(|v| v != 0).unwrap_or(state);
    } else if !enabled && state {
        if send(hwnd, WM_HOOK_SET, 0, 0).is_none() {
            err = Some("停用 Hook 超时".to_string());
        }
        crate::win::trigger_taskbar_relayout();
        state = send(hwnd, WM_HOOK_STATE, 0, 0).map(|v| v != 0).unwrap_or(state);
    }
    HookSync {
        present: true,
        enabled: state,
        owner,
        error: err,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dll_is_embedded() {
        assert!(HOOK_DLL.len() > 10_000);
        assert_eq!(&HOOK_DLL[..2], b"MZ");
    }
}
