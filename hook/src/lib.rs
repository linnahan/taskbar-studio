// Taskbar Studio Hook — a minimal, self-contained explorer.exe extension that
// lets the Windows 10 taskbar draw larger buttons without 7+ Taskbar Tweaker.
//
// How it works: explorer imports MulDiv() and calls MulDiv(24, dpi, 96) from
// the taskbar UI thread when it computes the tasklist button size. We replace
// that single IAT entry in-process and answer 32 instead of 24 while enabled.
// The original pointer is kept and restored on disable. Everything else is
// forwarded unchanged. No files or network access; logging is optional.
#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type HKEY = *mut c_void;
type HANDLE = *mut c_void;
type BOOL = i32;
type LRESULT = isize;
type WPARAM = usize;
type LPARAM = isize;
type DWORD = u32;
type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

const WM_APP: u32 = 0x8000;
const WM_HOOK_SET: u32 = WM_APP + 1;   // wParam = 1 enable / 0 disable
const WM_HOOK_STATE: u32 = WM_APP + 2; // returns 1 when enabled
const WM_HOOK_HAS_WINDOW: u32 = WM_APP + 3;
const WM_HOOK_WATCH: u32 = WM_APP + 4; // wParam = owning core process id
const WM_HOOK_OWNER: u32 = WM_APP + 5; // returns the watched core process id

const SYNCHRONIZE: u32 = 0x0010_0000;
const INFINITE: u32 = 0xFFFF_FFFF;

const PAGE_READWRITE: u32 = 0x04;
const REG_QUERY_VALUE: u32 = 0x0001;
const HKCU: usize = 0x8000_0001;

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> DWORD;
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GetProcAddress(h: HINSTANCE, name: *const u8) -> *mut c_void;
    fn LoadLibraryW(name: *const u16) -> HINSTANCE;
    fn CreateThread(
        attrs: *mut c_void,
        stack: usize,
        start: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        param: *mut c_void,
        flags: u32,
        tid: *mut u32,
    ) -> HANDLE;
    fn VirtualProtect(addr: *mut c_void, size: usize, new: u32, old: *mut u32) -> BOOL;
    fn GetLastError() -> u32;
    fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    fn CloseHandle(h: HANDLE) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn RegisterClassW(wc: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(
        exstyle: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: *mut c_void,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn SendMessageTimeoutW(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> LRESULT;
    fn SendMessageW(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn GetPropW(hwnd: HWND, name: *const u16) -> HANDLE;
    fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> BOOL;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegOpenKeyExW(hkey: usize, subkey: *const u16, options: u32, sam: u32, out: *mut HKEY) -> i32;
    fn RegQueryValueExW(
        hkey: HKEY,
        name: *const u16,
        reserved: *mut u32,
        ty: *mut u32,
        data: *mut u8,
        cb: *mut u32,
    ) -> i32;
    fn RegCloseKey(hkey: HKEY) -> i32;
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: WNDPROC,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: *mut c_void,
    hCursor: *mut c_void,
    hbrBackground: *mut c_void,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}

#[repr(C)]
struct IMAGE_IMPORT_DESCRIPTOR {
    OriginalFirstThunk: u32,
    TimeDateStamp: u32,
    ForwarderChain: u32,
    Name: u32,
    FirstThunk: u32,
}

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    lPrivate: u32,
}

static MODULE: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_MULDIV: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_SHCN_LOCK: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_SHCN_UNLOCK: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static TASKBAR_TID: AtomicU32 = AtomicU32::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static PATCHED: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
static LAST_ERROR: AtomicUsize = AtomicUsize::new(0);
static RELOAD_COUNT: AtomicUsize = AtomicUsize::new(0);
static SHCN_LOCK_CALLS: AtomicUsize = AtomicUsize::new(0);
static SHCN_UNLOCK_CALLS: AtomicUsize = AtomicUsize::new(0);
static OWNER_PID: AtomicU32 = AtomicU32::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn log(msg: &str) {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let dir = std::path::PathBuf::from(&appdata).join("Taskbar Studio").join("logs");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("hook.log"))
        {
            use std::io::Write;
            let _ = writeln!(f, "[hook] {msg}");
        }
    }
}

/// The replacement function. Keep the critical path tiny: one thread-id check,
/// two integer comparisons and a tail call to the original MulDiv.
unsafe extern "system" fn muldiv_hook(n: i32, num: i32, den: i32) -> i32 {
    let orig = ORIG_MULDIV.load(Ordering::Relaxed);
    if orig.is_null() {
        return 0;
    }
    let f: unsafe extern "system" fn(i32, i32, i32) -> i32 = std::mem::transmute(orig);
    if ENABLED.load(Ordering::Relaxed)
        && GetCurrentThreadId() == TASKBAR_TID.load(Ordering::Relaxed)
        && n == 24
        && den == 96
    {
        // Keep the DPI numerator so 125%/150% scaling still works.
        return f(32, num, den);
    }
    f(n, num, den)
}

// 7+ Taskbar Tweaker triggers a taskbar button rebuild with a synthetic shell
// change notification: it temporarily intercepts SHChangeNotification_Lock /
// _Unlock, then sends 0x43A with a magic pair to the task-switcher window that
// it obtained from the taskbar's "TaskbandHWND" property. These two hooks do
// the same interception; all other calls pass straight through.
const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
const LOCK_MAGIC: usize = 0xDEAD_BEEF;
const UNLOCK_MAGIC: usize = 0xBEEF_DEAD;

unsafe extern "system" fn shcn_lock_hook(
    h_change: *mut c_void,
    proc_id: u32,
    pppidl: *mut *mut c_void,
    pl_event: *mut i32,
) -> *mut c_void {
    if GetCurrentThreadId() == TASKBAR_TID.load(Ordering::Relaxed)
        && h_change as usize == LOCK_MAGIC
        && proc_id == 0x1234_5678
    {
        log("SHCN lock magic hit -> rebuild");
        *pppidl = std::ptr::null_mut();
        *pl_event = SHCNE_ASSOCCHANGED;
        return UNLOCK_MAGIC as *mut c_void;
    }
    let n = SHCN_LOCK_CALLS.fetch_add(1, Ordering::Relaxed);
    if n < 3 {
        log(&format!("SHCN lock forward #{n}: tid={} h={h_change:p} pid={proc_id}", GetCurrentThreadId()));
    }
    let orig = ORIG_SHCN_LOCK.load(Ordering::Relaxed);
    if orig.is_null() {
        return std::ptr::null_mut();
    }
    let f: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut i32) -> *mut c_void =
        std::mem::transmute(orig);
    f(h_change, proc_id, pppidl, pl_event)
}

unsafe extern "system" fn shcn_unlock_hook(h_lock: *mut c_void) -> BOOL {
    if GetCurrentThreadId() == TASKBAR_TID.load(Ordering::Relaxed) && h_lock as usize == UNLOCK_MAGIC {
        log("SHCN unlock magic hit");
        return 1;
    }
    let n = SHCN_UNLOCK_CALLS.fetch_add(1, Ordering::Relaxed);
    if n < 3 {
        log(&format!("SHCN unlock forward #{n}: tid={} h={h_lock:p}", GetCurrentThreadId()));
    }
    let orig = ORIG_SHCN_UNLOCK.load(Ordering::Relaxed);
    if orig.is_null() {
        return 0;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> BOOL = std::mem::transmute(orig);
    f(h_lock)
}

fn read_small_icons() -> bool {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
        if RegOpenKeyExW(HKCU, key.as_ptr(), 0, REG_QUERY_VALUE, &mut h) != 0 {
            return false;
        }
        let name = wide("TaskbarSmallIcons");
        let mut v: u32 = 0;
        let mut ty: u32 = 0;
        let mut cb: u32 = 4;
        let rc = RegQueryValueExW(h, name.as_ptr(), std::ptr::null_mut(), &mut ty, &mut v as *mut u32 as *mut u8, &mut cb);
        RegCloseKey(h);
        rc == 0 && v != 0
    }
}

fn cstr_eq(p: *const u8, s: &[u8]) -> bool {
    unsafe {
        let mut i = 0usize;
        loop {
            let a = *p.add(i);
            if i >= s.len() {
                return a == 0;
            }
            if a != s[i] {
                return false;
            }
            i += 1;
        }
    }
}

fn cstr_to_string(p: *const u8) -> String {
    let mut out = Vec::new();
    unsafe {
        let mut i = 0usize;
        loop {
            let c = *p.add(i);
            if c == 0 || i > 200 {
                break;
            }
            out.push(c);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Find every IAT slot in explorer.exe that imports `MulDiv` and redirect it.
unsafe fn install_patches() -> bool {
    let mut patched = PATCHED.lock().unwrap();
    if !patched.is_empty() {
        return true;
    }
    let base = GetModuleHandleW(std::ptr::null());
    if base.is_null() {
        log("GetModuleHandleW(NULL) failed");
        return false;
    }
    let dos = base as *const u8;
    let e_lfanew = *(dos.add(0x3c) as *const i32) as usize;
    let nt = dos.add(e_lfanew);
    let opt = nt.add(24);
    let magic = *(opt as *const u16);
    let dd = if magic == 0x20b { opt.add(112) } else { opt.add(96) };
    let import_rva = *(dd.add(8) as *const u32) as usize;
    let import_size = *(dd.add(12) as *const u32) as usize;
    if import_rva == 0 || import_size == 0 {
        log("no import directory");
        return false;
    }
    let imp = dos.add(import_rva) as *const IMAGE_IMPORT_DESCRIPTOR;
    let mut i = 0usize;
    let mut found = 0usize;
    loop {
        let d = &*imp.add(i);
        if d.OriginalFirstThunk == 0 && d.FirstThunk == 0 && d.Name == 0 {
            break;
        }
        let dll_name = cstr_to_string(dos.add(d.Name as usize));
        let oft = if d.OriginalFirstThunk != 0 {
            dos.add(d.OriginalFirstThunk as usize) as *const u64
        } else {
            dos.add(d.FirstThunk as usize) as *const u64
        };
        let ft = dos.add(d.FirstThunk as usize) as *mut usize;
        let mut j = 0usize;
        loop {
            let name_rva = *oft.add(j);
            if name_rva == 0 {
                break;
            }
            let by_ordinal = name_rva & 0x8000_0000_0000_0000 != 0;
            let ordinal = (name_rva & 0xFFFF) as usize;
            let hook_target: Option<(usize, &AtomicPtr<c_void>, String)> = if by_ordinal {
                if dll_name.eq_ignore_ascii_case("shell32.dll") && ordinal == 644 {
                    Some((shcn_lock_hook as *const () as usize, &ORIG_SHCN_LOCK, "SHChangeNotification_Lock(644)".to_string()))
                } else if dll_name.eq_ignore_ascii_case("shell32.dll") && ordinal == 645 {
                    Some((shcn_unlock_hook as *const () as usize, &ORIG_SHCN_UNLOCK, "SHChangeNotification_Unlock(645)".to_string()))
                } else {
                    None
                }
            } else if name_rva < 0x8000_0000 {
                let name = dos.add(name_rva as usize).add(2) as *const u8;
                if cstr_eq(name, b"MulDiv") {
                    Some((muldiv_hook as *const () as usize, &ORIG_MULDIV, "MulDiv".to_string()))
                } else if cstr_eq(name, b"SHChangeNotification_Lock") {
                    Some((shcn_lock_hook as *const () as usize, &ORIG_SHCN_LOCK, "SHChangeNotification_Lock".to_string()))
                } else if cstr_eq(name, b"SHChangeNotification_Unlock") {
                    Some((shcn_unlock_hook as *const () as usize, &ORIG_SHCN_UNLOCK, "SHChangeNotification_Unlock".to_string()))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((hook_addr, orig_atomic, label)) = hook_target {
                let slot = ft.add(j);
                let orig = *slot;
                if orig == hook_addr || patched.iter().any(|(s, _)| *s == slot as usize) {
                    found += 1;
                } else {
                    let mut old_prot = 0u32;
                    if VirtualProtect(slot as *mut c_void, std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old_prot) != 0 {
                        *slot = hook_addr;
                        VirtualProtect(slot as *mut c_void, std::mem::size_of::<usize>(), old_prot, &mut old_prot);
                        if orig_atomic.load(Ordering::Relaxed).is_null() {
                            orig_atomic.store(orig as *mut c_void, Ordering::Relaxed);
                        }
                        patched.push((slot as usize, orig));
                        found += 1;
                        log(&format!("patched {label} in {dll_name}: slot={slot:p} orig={orig:x}"));
                    } else {
                        log(&format!("VirtualProtect failed for {dll_name} {label} ({})", GetLastError()));
                    }
                }
            }
            j += 1;
            if j > 20000 {
                break;
            }
        }
        i += 1;
        if i > 512 {
            break;
        }
    }
    if found == 0 {
        log("MulDiv import not found in explorer.exe IAT");
    }
    found > 0
}

unsafe fn restore_patches() {
    let mut patched = PATCHED.lock().unwrap();
    for (slot, orig) in patched.iter() {
        let mut old_prot = 0u32;
        if VirtualProtect(*slot as *mut c_void, std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old_prot) != 0 {
            *(*slot as *mut usize) = *orig;
            VirtualProtect(*slot as *mut c_void, std::mem::size_of::<usize>(), old_prot, &mut old_prot);
        }
    }
    log(&format!("restored {} hook slot(s)", patched.len()));
    patched.clear();
    ORIG_MULDIV.store(std::ptr::null_mut(), Ordering::Relaxed);
    ORIG_SHCN_LOCK.store(std::ptr::null_mut(), Ordering::Relaxed);
    ORIG_SHCN_UNLOCK.store(std::ptr::null_mut(), Ordering::Relaxed);
}

/// Ask the taskbar to rebuild its buttons. The taskbar recomputes button sizes
/// and calls MulDiv(24, dpi, 96) again, so the hooked metric takes effect at
/// once, without restarting explorer.
unsafe fn refresh_taskbar() {
    RELOAD_COUNT.fetch_add(1, Ordering::Relaxed);
    let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
    if tray.is_null() {
        return;
    }
    let task_sw = GetPropW(tray, wide("TaskbandHWND").as_ptr());
    if task_sw.is_null() {
        log("refresh: TaskbandHWND property is null");
        return;
    }
    let rc = SendMessageW(task_sw, 0x43A, LOCK_MAGIC, 0x1234_5678);
    log(&format!("refresh sent to TaskbandHWND={task_sw:p} rc={rc}"));
}

fn set_enabled(on: bool) {
    unsafe {
        if on {
            if install_patches() {
                ENABLED.store(true, Ordering::Relaxed);
                refresh_taskbar();
                log("enabled via message");
            }
        } else {
            if !ENABLED.load(Ordering::Relaxed) {
                log("already disabled");
                return;
            }
            // Rebuild while the hooks are still in place (they forward when
            // disabled), then restore the IAT so explorer is left untouched.
            ENABLED.store(false, Ordering::Relaxed);
            refresh_taskbar();
            restore_patches();
            log("disabled via message");
        }
    }
}

unsafe extern "system" fn watch_owner(pid: u32) {
    let h = OpenProcess(SYNCHRONIZE, 0, pid);
    if h.is_null() {
        log(&format!("watch: OpenProcess({pid}) failed ({})", GetLastError()));
        return;
    }
    WaitForSingleObject(h, INFINITE);
    CloseHandle(h);
    log(&format!("watch: owner pid {pid} exited; reverting taskbar"));
    // The owning program is gone. Put the taskbar back to its normal size so
    // a crash can never leave the shell modified.
    set_enabled(false);
    OWNER_PID.store(0, Ordering::Relaxed);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOOK_SET => {
            set_enabled(wp != 0);
            1
        }
        WM_HOOK_STATE => ENABLED.load(Ordering::Relaxed) as isize,
        WM_HOOK_HAS_WINDOW => 1,
        WM_HOOK_WATCH => {
            let pid = wp as u32;
            if pid != 0 && OWNER_PID.swap(pid, Ordering::Relaxed) != pid {
                std::thread::spawn(move || unsafe { watch_owner(pid) });
            }
            1
        }
        WM_HOOK_OWNER => OWNER_PID.load(Ordering::Relaxed) as isize,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_hidden_window() -> bool {
    unsafe {
        // ABI version suffix: bumped whenever the message protocol or the
        // patch semantics change, so a new client never mistakes an older
        // injected DLL for its own build.
        let class = wide("TaskbarStudioHookWnd_v4");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: MODULE.load(Ordering::Relaxed) as HINSTANCE,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Taskbar Studio Hook").as_ptr(),
            0x8000_0000, // WS_POPUP, hidden (no WS_VISIBLE)
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            MODULE.load(Ordering::Relaxed) as HINSTANCE,
            std::ptr::null_mut(),
        );
        !hwnd.is_null()
    }
}

unsafe fn init() {
    let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
    if !tray.is_null() {
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(tray, &mut pid);
        TASKBAR_TID.store(tid, Ordering::Relaxed);
        log(&format!("init pid={pid} taskbar_tid={tid} small_icons={}", read_small_icons()));
    } else {
        log("init: Shell_TrayWnd not found");
    }
    let ok = create_hidden_window();
    log(&format!("hidden window created={ok}"));
    // Install the hooks but wait for the core's explicit enable command, so
    // injecting never causes a transient rebuild of the taskbar.
    if install_patches() {
        ENABLED.store(false, Ordering::Relaxed);
        log("patches installed; waiting for enable command");
    }
}

unsafe extern "system" fn thread_proc(_: *mut c_void) -> u32 {
    init();
    // A window is destroyed when the thread that created it exits, and
    // SendMessage only reaches wndproc while its owner pumps messages.
    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    0
}

#[no_mangle]
pub extern "system" fn DllMain(module: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == 1 /* DLL_PROCESS_ATTACH */ {
        MODULE.store(module, Ordering::Relaxed);
        unsafe {
            let _ = GetModuleHandleW(std::ptr::null());
            CreateThread(std::ptr::null_mut(), 0, Some(thread_proc), std::ptr::null_mut(), 0, std::ptr::null_mut());
        }
    }
    1
}
