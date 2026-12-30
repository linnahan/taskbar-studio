// Tiny self-test injector for Taskbar Studio Hook (dev tool only).
// Usage: inject <dll> | on | off | state | pid
use std::ffi::c_void;

type HANDLE = *mut c_void;
type HWND = *mut c_void;
type HINSTANCE = *mut c_void;
type BOOL = i32;
type DWORD = u32;

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    fn CloseHandle(h: HANDLE) -> BOOL;
    fn VirtualAllocEx(h: HANDLE, addr: *mut c_void, size: usize, alloc: u32, protect: u32) -> *mut c_void;
    fn WriteProcessMemory(h: HANDLE, base: *mut c_void, buf: *const c_void, size: usize, written: *mut usize) -> BOOL;
    fn CreateRemoteThread(h: HANDLE, attrs: *mut c_void, stack: usize, start: Option<unsafe extern "system" fn(*mut c_void) -> u32>, param: *mut c_void, flags: u32, tid: *mut u32) -> HANDLE;
    fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    fn GetExitCodeThread(h: HANDLE, code: *mut u32) -> BOOL;
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GetProcAddress(h: HINSTANCE, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> HWND;
    fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    fn SendMessageTimeoutW(hwnd: HWND, msg: u32, wp: usize, lp: isize, flags: u32, timeout: u32, result: *mut usize) -> isize;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn tray_pid() -> Option<u32> {
    unsafe {
        let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if tray.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(tray, &mut pid);
        if pid == 0 { None } else { Some(pid) }
    }
}

fn inject(pid: u32, dll: &str) -> bool {
    unsafe {
        let h = OpenProcess(0x001F0FFF, 0, pid);
        if h.is_null() {
            println!("OpenProcess failed: {}", GetLastError());
            return false;
        }
        let path = wide(dll);
        let bytes = (path.len() - 1) * 2;
        let mem = VirtualAllocEx(h, std::ptr::null_mut(), bytes, 0x3000, 0x04);
        if mem.is_null() {
            println!("VirtualAllocEx failed: {}", GetLastError());
            CloseHandle(h);
            return false;
        }
        let mut written = 0usize;
        if WriteProcessMemory(h, mem, path.as_ptr() as *const c_void, bytes, &mut written) == 0 {
            println!("WriteProcessMemory failed: {}", GetLastError());
            CloseHandle(h);
            return false;
        }
        let k32 = GetModuleHandleW(wide("kernel32.dll").as_ptr());
        let load = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
        let mut tid = 0u32;
        let thr = CreateRemoteThread(h, std::ptr::null_mut(), 0, std::mem::transmute(load), mem, 0, &mut tid);
        if thr.is_null() {
            println!("CreateRemoteThread failed: {}", GetLastError());
            CloseHandle(h);
            return false;
        }
        let w = WaitForSingleObject(thr, 5000);
        let mut code = 0u32;
        GetExitCodeThread(thr, &mut code);
        println!("injected pid={pid} wait={w} load_result=0x{code:x}");
        CloseHandle(thr);
        CloseHandle(h);
        code != 0
    }
}

fn send(cmd: &str) -> Option<usize> {
    unsafe {
        let hwnd = FindWindowW(wide("TaskbarStudioHookWnd").as_ptr(), std::ptr::null());
        println!("hook window={hwnd:p}");
        if hwnd.is_null() {
            return None;
        }
        let (msg, wp) = match cmd {
            "on" => (0x8000u32 + 1, 1usize),
            "off" => (0x8000u32 + 1, 0usize),
            "state" => (0x8000u32 + 2, 0usize),
            _ => return None,
        };
        let mut result = 0usize;
        SendMessageTimeoutW(hwnd, msg, wp, 0, 0x0002, 3000, &mut result);
        Some(result)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("pid") => println!("tray_pid={:?}", tray_pid()),
        Some("inject") => {
            let dll = args.get(2).cloned().unwrap_or_default();
            let pid = tray_pid().unwrap_or(0);
            println!("tray_pid={pid} dll={dll}");
            if pid != 0 {
                inject(pid, &dll);
            }
        }
        Some(c @ ("on" | "off" | "state")) => println!("result={:?}", send(c)),
        _ => eprintln!("usage: inject <dll> | on | off | state | pid"),
    }
}
