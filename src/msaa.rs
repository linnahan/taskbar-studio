//! Minimal Microsoft Active Accessibility (MSAA) COM bindings.
//! windows-sys does not generate the IAccessible interface, so we declare the
//! four vtable calls we need by hand. This is the same API TaskbarX uses to
//! measure taskbar buttons.
#![allow(dead_code)]

use core::ffi::c_void;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::System::Variant::VARIANT;
use windows_sys::Win32::UI::Accessibility::{AccessibleChildren, AccessibleObjectFromWindow};

type HResult = i32;
type Bstr = *mut u16;

const IID_IACCESSIBLE: GUID = GUID {
    data1: 0x6187_36E0,
    data2: 0x3C3D,
    data3: 0x11CF,
    data4: [0x81, 0x0C, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

const VT_EMPTY: u16 = 0;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_DISPATCH: u16 = 9;
const OBJID_WINDOW: u32 = 0;
const OBJID_CLIENT: u32 = 0xFFFF_FFFC;

#[link(name = "oleaut32")]
extern "system" {
    fn VariantClear(pvarg: *mut VARIANT) -> HResult;
    fn SysFreeString(bstr: Bstr);
    fn SysStringLen(bstr: Bstr) -> u32;
}

unsafe fn vtbl(obj: *mut c_void) -> *const usize {
    *(obj as *const *const usize)
}

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl(obj).add(2));
    f(obj);
}

unsafe fn com_addref(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl(obj).add(1));
    f(obj);
}

unsafe fn com_qi(obj: *mut c_void, iid: &GUID, out: *mut *mut c_void) -> HResult {
    let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HResult =
        std::mem::transmute(*vtbl(obj).add(0));
    f(obj, iid, out)
}

unsafe fn get_child_count(obj: *mut c_void) -> i32 {
    let f: unsafe extern "system" fn(*mut c_void, *mut i32) -> HResult =
        std::mem::transmute(*vtbl(obj).add(8));
    let mut n = 0i32;
    if f(obj, &mut n) < 0 {
        0
    } else {
        n
    }
}

unsafe fn get_acc_name(obj: *mut c_void, var: VARIANT) -> String {
    let f: unsafe extern "system" fn(*mut c_void, VARIANT, *mut Bstr) -> HResult =
        std::mem::transmute(*vtbl(obj).add(10));
    let mut b: Bstr = std::ptr::null_mut();
    if f(obj, var, &mut b) >= 0 && !b.is_null() {
        let len = SysStringLen(b) as usize;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(b, len));
        SysFreeString(b);
        s
    } else {
        String::new()
    }
}

unsafe fn get_acc_role(obj: *mut c_void, var: VARIANT) -> i32 {
    let f: unsafe extern "system" fn(*mut c_void, VARIANT, *mut VARIANT) -> HResult =
        std::mem::transmute(*vtbl(obj).add(13));
    let mut out: VARIANT = std::mem::zeroed();
    let hr = f(obj, var, &mut out);
    if std::env::var_os("TB_MSAA_DEBUG").is_some() {
        let bytes = std::slice::from_raw_parts(&out as *const VARIANT as *const u8, 24);
        eprintln!("role dbg obj={:?} var_vt={} hr={} out_vt={} bytes={:02x?}", obj, var_vt(&var), hr, var_vt(&out), bytes);
    }
    let role = if hr >= 0 && var_vt(&out) == VT_I4 {
        var_i32(&out)
    } else {
        -1
    };
    VariantClear(&mut out);
    role
}

unsafe fn get_acc_default_action(obj: *mut c_void, var: VARIANT) -> String {
    let f: unsafe extern "system" fn(*mut c_void, VARIANT, *mut Bstr) -> HResult =
        std::mem::transmute(*vtbl(obj).add(20));
    let mut b: Bstr = std::ptr::null_mut();
    if f(obj, var, &mut b) >= 0 && !b.is_null() {
        let len = SysStringLen(b) as usize;
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(b, len));
        SysFreeString(b);
        s
    } else {
        String::new()
    }
}

unsafe fn acc_location(obj: *mut c_void, var: VARIANT) -> Option<RECT> {
    let f: unsafe extern "system" fn(
        *mut c_void,
        *mut i32,
        *mut i32,
        *mut i32,
        *mut i32,
        VARIANT,
    ) -> HResult = std::mem::transmute(*vtbl(obj).add(22));
    let (mut x, mut y, mut w, mut h) = (0i32, 0i32, 0i32, 0i32);
    let hr = f(obj, &mut x, &mut y, &mut w, &mut h, var);
    if hr >= 0 && w > 0 && h > 0 {
        Some(RECT { left: x, top: y, right: x + w, bottom: y + h })
    } else {
        None
    }
}

unsafe fn acc_hit_test(obj: *mut c_void, x: i32, y: i32) -> Option<(i32, VARIANT)> {
    let f: unsafe extern "system" fn(*mut c_void, i32, i32, *mut VARIANT) -> HResult =
        std::mem::transmute(*vtbl(obj).add(24));
    let mut out: VARIANT = std::mem::zeroed();
    let hr = f(obj, x, y, &mut out);
    if hr >= 0 {
        let vt = var_vt(&out);
        if vt == VT_I4 {
            let id = var_i32(&out);
            VariantClear(&mut out);
            Some((id, std::mem::zeroed()))
        } else if vt == VT_DISPATCH {
            let p = var_dispatch(&out);
            let (id, _) = (0, 0);
            VariantClear(&mut out);
            Some((id, var_from_ptr(p)))
        } else {
            VariantClear(&mut out);
            None
        }
    } else {
        None
    }
}

unsafe fn acc_do_default_action(obj: *mut c_void, var: VARIANT) -> HResult {
    let f: unsafe extern "system" fn(*mut c_void, VARIANT) -> HResult =
        std::mem::transmute(*vtbl(obj).add(25));
    f(obj, var)
}

fn var_vt(v: &VARIANT) -> u16 {
    unsafe { v.Anonymous.Anonymous.vt }
}
fn var_i32(v: &VARIANT) -> i32 {
    unsafe { v.Anonymous.Anonymous.Anonymous.lVal }
}
fn var_dispatch(v: &VARIANT) -> *mut c_void {
    unsafe { v.Anonymous.Anonymous.Anonymous.pdispVal }
}
fn var_from_ptr(p: *mut c_void) -> VARIANT {
    let mut v: VARIANT = unsafe { std::mem::zeroed() };
    unsafe {
        v.Anonymous.Anonymous.vt = VT_DISPATCH;
        v.Anonymous.Anonymous.Anonymous.pdispVal = p;
    }
    v
}
fn var_int(id: i32) -> VARIANT {
    let mut v: VARIANT = unsafe { std::mem::zeroed() };
    unsafe {
        v.Anonymous.Anonymous.vt = VT_I4;
        v.Anonymous.Anonymous.Anonymous.lVal = id;
    }
    v
}
fn var_empty() -> VARIANT {
    unsafe { std::mem::zeroed() }
}

/// A borrowed-but-refcounted IAccessible plus the child VARIANT to pass to it.
pub struct Acc {
    ptr: *mut c_void,
    var: VARIANT,
    owns_var: bool,
}

impl Drop for Acc {
    fn drop(&mut self) {
        unsafe {
            if self.owns_var {
                VariantClear(&mut self.var);
            }
            com_release(self.ptr);
        }
    }
}

impl Acc {
    pub fn from_hwnd(hwnd: HWND) -> Option<Acc> {
        unsafe {
            // OBJID_CLIENT returns the custom client accessible object (the
            // toolbar itself); OBJID_WINDOW only returns the generic window
            // proxy whose children are title bar / client / scroll bars.
            for objid in [OBJID_WINDOW, OBJID_CLIENT] {
                let mut ptr: *mut c_void = std::ptr::null_mut();
                let hr = AccessibleObjectFromWindow(
                    hwnd,
                    objid,
                    &IID_IACCESSIBLE as *const GUID,
                    &mut ptr,
                );
                if hr >= 0 && !ptr.is_null() {
                    return Some(Acc { ptr, var: var_int(0), owns_var: false });
                }
            }
            None
        }
    }

    unsafe fn from_dispatch(pdisp: *mut c_void) -> Option<Acc> {
        if pdisp.is_null() {
            return None;
        }
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let hr = com_qi(pdisp, &IID_IACCESSIBLE, &mut ptr);
        if hr >= 0 && !ptr.is_null() {
            Some(Acc { ptr, var: var_int(0), owns_var: false })
        } else {
            None
        }
    }

    pub fn child_count(&self) -> i32 {
        unsafe { get_child_count(self.ptr) }
    }

    pub fn name(&self) -> String {
        unsafe { get_acc_name(self.ptr, self.var) }
    }

    pub fn role(&self) -> i32 {
        unsafe { get_acc_role(self.ptr, self.var) }
    }

    pub fn default_action(&self) -> String {
        unsafe { get_acc_default_action(self.ptr, self.var) }
    }

    pub fn location(&self) -> Option<RECT> {
        unsafe { acc_location(self.ptr, self.var) }
    }

    pub fn do_default_action(&self) -> bool {
        unsafe { acc_do_default_action(self.ptr, self.var) >= 0 }
    }

    /// Enumerate children. Object children become owned Accs; simple children
    /// share the parent's IAccessible pointer with a VT_I4 child id.
    pub fn children(&self) -> Vec<Acc> {
        let count = self.child_count();
        if count <= 0 {
            return Vec::new();
        }
        let count = count.min(512) as usize;
        unsafe {
            let mut vars: Vec<VARIANT> = (0..count).map(|_| var_empty()).collect();
            let mut obtained = 0i32;
            let hr = AccessibleChildren(
                self.ptr,
                0,
                count as i32,
                vars.as_mut_ptr(),
                &mut obtained,
            );
            if hr < 0 {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(obtained.max(0) as usize);
            for i in 0..(obtained.max(0) as usize).min(count) {
                let vt = var_vt(&vars[i]);
                if vt == VT_DISPATCH {
                    let p = var_dispatch(&vars[i]);
                    if let Some(acc) = Acc::from_dispatch(p) {
                        out.push(acc);
                    }
                } else if vt == VT_I4 {
                    let id = var_i32(&vars[i]);
                    com_addref(self.ptr);
                    out.push(Acc {
                        ptr: self.ptr,
                        var: var_int(id),
                        owns_var: false,
                    });
                }
                VariantClear(&mut vars[i]);
            }
            out
        }
    }

    /// Hit-test a screen point. Returns (child id, object Acc if any).
    pub fn hit_test(&self, x: i32, y: i32) -> Option<(i32, Option<Acc>)> {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void, i32, i32, *mut VARIANT) -> HResult =
                std::mem::transmute(*vtbl(self.ptr).add(24));
            let mut out: VARIANT = std::mem::zeroed();
            let hr = f(self.ptr, x, y, &mut out);
            if hr < 0 {
                return None;
            }
            let vt = var_vt(&out);
            let res = if vt == VT_I4 {
                Some((var_i32(&out), None))
            } else if vt == VT_DISPATCH {
                let p = var_dispatch(&out);
                Some((0, Acc::from_dispatch(p)))
            } else {
                None
            };
            VariantClear(&mut out);
            res
        }
    }
}

/// One taskbar button as reported by MSAA.
#[derive(Clone)]
pub struct ToolbarItem {
    pub name: String,
    pub rect: RECT,
}

/// Enumerate the taskbar buttons inside a `MSTaskListWClass` window.
///
/// On Windows 10 the list exposes a toolbar child (role 22) whose children are
/// the actual app buttons. The current selection is exposed as a toolbar child
/// of role 43 as well, so every child with a non-empty screen rectangle counts.
/// Caller must have COM initialized on this thread (STA).
pub fn taskbar_items(list: HWND) -> Vec<ToolbarItem> {
    let Some(root) = Acc::from_hwnd(list) else {
        return Vec::new();
    };
    let mut out: Vec<ToolbarItem> = Vec::new();
    let mut saw_toolbar = false;
    for ch in root.children() {
        if ch.role() == ROLE_SYSTEM_TOOLBAR {
            saw_toolbar = true;
            for btn in ch.children() {
                let role = btn.role();
                if role != ROLE_SYSTEM_PUSHBUTTON && role != ROLE_SYSTEM_BUTTONMENU {
                    continue;
                }
                if let Some(r) = btn.location() {
                    if r.right > r.left + 2 && r.bottom > r.top + 2 {
                        out.push(ToolbarItem { name: btn.name(), rect: r });
                    }
                }
            }
        }
    }
    if out.is_empty() && !saw_toolbar {
        // Some builds expose the buttons directly under the list object.
        for ch in root.children() {
            let role = ch.role();
            if role != ROLE_SYSTEM_PUSHBUTTON && role != ROLE_SYSTEM_BUTTONMENU {
                continue;
            }
            if let Some(r) = ch.location() {
                if r.right > r.left + 2 && r.bottom > r.top + 2 {
                    out.push(ToolbarItem { name: ch.name(), rect: r });
                }
            }
        }
    }
    out
}

/// Pictorial role constants from oleacc.h.
pub const ROLE_SYSTEM_PUSHBUTTON: i32 = 43;
pub const ROLE_SYSTEM_BUTTONMENU: i32 = 57;
pub const ROLE_SYSTEM_TOOLBAR: i32 = 22;
pub const ROLE_SYSTEM_PUSHBUTTON_ALT: i32 = 43;
