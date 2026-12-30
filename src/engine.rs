//! Background engine: centers taskbar icons, paints the taskbar glass, and
//! provides optional mouse enhancements. Runs on its own STA thread with a
//! hidden message-only-style window (needed for the mouse hook and tray icon).
use crate::config::{
    self, AnimationKind, CenterMode, EmptyAction, ItemAction, Settings, WheelAction,
};
use crate::hook_client;
use crate::msaa;
use crate::state::{self, Shared, TaskbarSnapshot};
use crate::tweaks;
use crate::win;
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetForegroundWindow, GetMessageW, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage,
    RegisterClassW, RegisterWindowMessageW, SetTimer, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, HHOOK, IDC_ARROW, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE, WM_DWMCOMPOSITIONCHANGED, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_TIMER, WNDCLASSW,
};

pub const CMD_SHOW: usize = 1;
pub const CMD_TOGGLE_CENTER: usize = 2;
pub const CMD_RESET_STYLE: usize = 3;
pub const CMD_REFRESH: usize = 4;
pub const CMD_QUIT: usize = 10;

const NIN_SELECT: u32 = 0x0400;
const NIN_KEYSELECT: u32 = 0x0401;

/// Registered id of the `TaskbarCreated` broadcast message. Kept outside the
/// engine RefCell so the window procedure can read it even when a nested
/// message arrives while the engine is already borrowed.
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);

const TIMER_ID: usize = 1;
const POLL_INTERVAL: Duration = Duration::from_millis(180);
const PROCESS_INTERVAL: Duration = Duration::from_millis(1000);
// The Hook is driven by Explorer and only changes on user action or when
// Explorer restarts, so a steady 0.7 s check is plenty; polling with every
// 16 ms tick would send far more window messages than necessary.
const HOOK_SYNC_INTERVAL: Duration = Duration::from_millis(700);
// 500 ms keeps the UI (which polls the published snapshot while its window is
// open) responsive without rebuilding every taskbar snapshot too often.
const SNAPSHOT_INTERVAL: Duration = Duration::from_millis(500);
// Top-level window enumeration is comparatively expensive; taskbars rarely
// appear or disappear, so re-discover their roots every 3 s and whenever the
// user asks for a forced refresh.
const ROOTS_REFRESH: Duration = Duration::from_millis(3000);

thread_local! {
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
}
static HOST: AtomicIsize = AtomicIsize::new(0);
static HOOK_CTX: OnceLock<HookCtx> = OnceLock::new();

// ---------------------------------------------------------------------------
// mouse hook shared context
// ---------------------------------------------------------------------------

struct HookCtx {
    enabled: AtomicBool,
    mid_item: AtomicU8,
    double_empty: AtomicU8,
    middle_empty: AtomicU8,
    wheel: AtomicU8,
    last_click_ms: AtomicU64,
    last_x: AtomicI32,
    last_y: AtomicI32,
}

impl HookCtx {
    fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            mid_item: AtomicU8::new(0),
            double_empty: AtomicU8::new(0),
            middle_empty: AtomicU8::new(0),
            wheel: AtomicU8::new(0),
            last_click_ms: AtomicU64::new(0),
            last_x: AtomicI32::new(0),
            last_y: AtomicI32::new(0),
        }
    }
}

fn hook_ctx() -> &'static HookCtx {
    HOOK_CTX.get_or_init(HookCtx::new)
}

fn empty_code(a: EmptyAction) -> u8 {
    match a {
        EmptyAction::None => 0,
        EmptyAction::ShowDesktop => 1,
        EmptyAction::TaskManager => 2,
        EmptyAction::StartMenu => 3,
        EmptyAction::Mute => 4,
    }
}

fn item_code(a: ItemAction) -> u8 {
    match a {
        ItemAction::None => 0,
        ItemAction::Close => 1,
    }
}

fn wheel_code(a: WheelAction) -> u8 {
    match a {
        WheelAction::None => 0,
        WheelAction::SwitchDesktops => 1,
        WheelAction::Volume => 2,
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[inline]
fn pack_xy(x: i32, y: i32) -> isize {
    (((x as u16 as u32) | ((y as u16 as u32) << 16)) as usize) as isize
}

#[inline]
fn unpack_xy(l: isize) -> (i32, i32) {
    let u = l as usize as u32;
    ((u as u16 as i16) as i32, ((u >> 16) as u16 as i16) as i32)
}

// ---------------------------------------------------------------------------
// layouts
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct TbItem {
    name: String,
    rect: RECT,
}

impl Default for TbItem {
    fn default() -> Self {
        TbItem {
            name: String::new(),
            rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
        }
    }
}

#[derive(Clone)]
struct TbLayout {
    bar_hwnd: usize,
    list_hwnd: usize,
    parent_hwnd: usize,
    name: String,
    is_primary: bool,
    horizontal: bool,
    list_rect: RECT,
    parent_origin: POINT,
    inset: i32,
    span: i32,
    free_start: i32,
    free_end: i32,
    bar_len: i32,
    bar_origin: i32,
    parent_origin_axis: i32,
    ok: bool,
    fallback: bool,
    target_rel: i32,
    status: String,
    items: Vec<TbItem>,
    item_names: Vec<String>,
}

impl Default for TbLayout {
    fn default() -> Self {
        TbLayout {
            bar_hwnd: 0,
            list_hwnd: 0,
            parent_hwnd: 0,
            name: String::new(),
            is_primary: false,
            horizontal: true,
            list_rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            parent_origin: POINT { x: 0, y: 0 },
            inset: 0,
            span: 0,
            free_start: 0,
            free_end: 0,
            bar_len: 0,
            bar_origin: 0,
            parent_origin_axis: 0,
            ok: false,
            fallback: false,
            target_rel: 0,
            status: String::new(),
            items: Vec::new(),
            item_names: Vec::new(),
        }
    }
}

#[derive(Clone)]
struct Anim {
    active: bool,
    from: f64,
    to: f64,
    start: Instant,
    dur_ms: u32,
    kind: AnimationKind,
    last_written: Option<i32>,
}

impl Anim {
    fn idle(now: Instant) -> Self {
        Self {
            active: false,
            from: 0.0,
            to: 0.0,
            start: now,
            dur_ms: 0,
            kind: AnimationKind::None,
            last_written: None,
        }
    }
}

struct TbState {
    layout: TbLayout,
    owned: bool,
    planned: f64,
    planned_valid: bool,
    anim: Anim,
    current_rel: f64,
}

impl TbState {
    fn new(layout: TbLayout, now: Instant) -> Self {
        Self {
            layout,
            owned: false,
            planned: 0.0,
            planned_valid: false,
            anim: Anim::idle(now),
            current_rel: 0.0,
        }
    }
}

fn find_all_descendants(root: HWND, class: &str, max_depth: usize) -> Vec<HWND> {
    let mut out = Vec::new();
    let mut stack: Vec<(HWND, usize)> = vec![(root, 0)];
    while let Some((h, d)) = stack.pop() {
        if d >= max_depth {
            continue;
        }
        for c in win::children(h) {
            if win::class_of(c) == class && win::is_visible(c) {
                out.push(c);
            }
            stack.push((c, d + 1));
        }
    }
    out
}

fn find_descendant(root: HWND, class: &str, max_depth: usize) -> Option<HWND> {
    find_all_descendants(root, class, max_depth).into_iter().next()
}

fn discover_roots() -> Vec<(HWND, bool)> {
    let mut roots: Vec<(HWND, bool)> = Vec::new();
    for h in win::top_windows() {
        let cls = win::class_of(h);
        if cls == "Shell_TrayWnd" {
            roots.push((h, true));
        } else if cls == "Shell_SecondaryTrayWnd" {
            roots.push((h, false));
        }
    }
    // Primary first, then by screen position.
    roots.sort_by_key(|(h, p)| {
        let r = win::window_rect(*h).unwrap_or(RECT { left: 0, top: 0, right: 0, bottom: 0 });
        (if *p { 0 } else { 1 }, r.left, r.top)
    });
    roots
}

fn fetch_items(list: HWND, horizontal: bool) -> Vec<TbItem> {
    let mut items: Vec<TbItem> = msaa::taskbar_items(list)
        .into_iter()
        .map(|it| TbItem { name: it.name, rect: it.rect })
        .collect();
    if horizontal {
        items.sort_by_key(|i| i.rect.left);
    } else {
        items.sort_by_key(|i| i.rect.top);
    }
    items
}

fn rect_area(r: &RECT) -> i32 {
    win::rect_w(r).max(0).saturating_mul(win::rect_h(r).max(0))
}

fn probe_layouts() -> Vec<TbLayout> {
    probe_roots(&discover_roots())
}

fn probe_roots(roots: &[(HWND, bool)]) -> Vec<TbLayout> {
    let mut layouts = Vec::new();
    for (root, is_primary) in roots.iter().copied() {
        let Some(bar_rect) = win::window_rect(root) else { continue };
        if win::rect_w(&bar_rect) <= 0 || win::rect_h(&bar_rect) <= 0 {
            continue;
        }
        // Pick the largest visible task-list window below this taskbar.
        let candidates = find_all_descendants(root, "MSTaskListWClass", 6);
        let mut list: Option<(HWND, RECT)> = None;
        for c in candidates {
            if let Some(r) = win::window_rect(c) {
                if let Some((_, br)) = &list {
                    if rect_area(&r) <= rect_area(br) {
                        continue;
                    }
                }
                list = Some((c, r));
            }
        }
        let Some((list_hwnd, list_rect)) = list else { continue };
        let horizontal = win::rect_w(&bar_rect) >= win::rect_h(&bar_rect);
        let bar_len = if horizontal { win::rect_w(&bar_rect) } else { win::rect_h(&bar_rect) };
        let bar_origin = if horizontal { bar_rect.left } else { bar_rect.top };

        let parent_hwnd = {
            let p = win::parent(list_hwnd);
            if p.is_null() { root } else { p }
        };
        let parent_origin = win::client_origin(parent_hwnd);
        let parent_origin_axis = if horizontal { parent_origin.x } else { parent_origin.y };

        // Free region between Start/Search (primary only) and the tray.
        let mut free_start = 0i32;
        let mut free_end = bar_len;
        if is_primary {
            if let Some(rb) = find_descendant(root, "ReBarWindow32", 3) {
                if let Some(r) = win::window_rect(rb) {
                    let s = if horizontal { r.left } else { r.top } - bar_origin;
                    if s > 0 && s < bar_len {
                        free_start = s;
                    }
                }
            }
        }
        let tray = win::children(root)
            .into_iter()
            .find(|c| win::class_of(*c) == "TrayNotifyWnd" && win::is_visible(*c))
            .or_else(|| find_descendant(root, "TrayNotifyWnd", 2));
        if let Some(tray) = tray {
            if let Some(r) = win::window_rect(tray) {
                let t = if horizontal { r.left } else { r.top } - bar_origin;
                if t > free_start && t < bar_len {
                    free_end = t;
                }
            }
        }
        if free_end <= free_start + 24 {
            free_end = bar_len;
        }

        let items = fetch_items(list_hwnd, horizontal);
        let mut span = 0i32;
        let mut inset = 0i32;
        if !items.is_empty() {
            if horizontal {
                let first = items.iter().map(|i| i.rect.left).min().unwrap_or(0);
                let last = items.iter().map(|i| i.rect.right).max().unwrap_or(0);
                span = last - first;
                inset = first - list_rect.left;
            } else {
                let first = items.iter().map(|i| i.rect.top).min().unwrap_or(0);
                let last = items.iter().map(|i| i.rect.bottom).max().unwrap_or(0);
                span = last - first;
                inset = first - list_rect.top;
            }
        }
        let ok = !items.is_empty() && span > 0;
        let item_names: Vec<String> = items
            .iter()
            .map(|i| i.name.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        layouts.push(TbLayout {
            bar_hwnd: root as usize,
            list_hwnd: list_hwnd as usize,
            parent_hwnd: parent_hwnd as usize,
            name: if is_primary { "主任务栏".into() } else { "副屏任务栏".into() },
            is_primary,
            horizontal,
            list_rect,
            parent_origin,
            inset,
            span,
            free_start,
            free_end,
            bar_len,
            bar_origin,
            parent_origin_axis,
            ok,
            fallback: false,
            target_rel: 0,
            status: if ok { String::new() } else { "未发现任务栏按钮".into() },
            items,
            item_names,
        });
    }
    layouts
}

/// Compute the desired parent-relative coordinate for a taskbar list.
/// Returns (relative coordinate, fallback?, status text).
fn compute_target(layout: &TbLayout, cfg: &Settings) -> (i32, bool, String) {
    if !layout.ok || layout.span <= 0 {
        return (0, false, "未发现任务栏按钮".into());
    }
    let free_start = layout.free_start;
    let free_end = layout.free_end;
    let free_width = free_end - free_start;
    let span = layout.span;
    if free_width <= span {
        return (0, true, "图标过多，回退左对齐".into());
    }
    let margin = cfg.margin_px.clamp(0, 400);
    let eff_margin = margin.min(((free_width - span) / 2).max(0));
    let screen_center_start = (layout.bar_len - span) / 2;
    let smart_center_start = free_start + (free_width - span) / 2;
    let base = match cfg.center_mode {
        CenterMode::Screen => screen_center_start,
        CenterMode::Smart => smart_center_start,
    };
    let desired = base + cfg.offset_px;
    let min_start = free_start + eff_margin;
    let max_start = free_end - eff_margin - span;
    let clamped = desired.clamp(min_start, max_start.max(min_start));
    let status = if (clamped - desired).abs() <= 1 {
        "已居中".to_string()
    } else {
        "已居中（边界内自适应）".to_string()
    };
    let list_screen_axis = layout.bar_origin + clamped - layout.inset;
    let rel = list_screen_axis - layout.parent_origin_axis;
    (rel, false, status)
}

fn ease(kind: AnimationKind, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        AnimationKind::None => t,
        AnimationKind::Cubic => {
            let u = 1.0 - t;
            1.0 - u * u * u
        }
        AnimationKind::Quint => {
            let u = 1.0 - t;
            1.0 - u * u * u * u * u
        }
        AnimationKind::Back => {
            let c1 = 1.70158;
            let c3 = c1 + 1.0;
            let u = t - 1.0;
            1.0 + c3 * u * u * u + c1 * u * u
        }
    }
}

fn is_fullscreen() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() || fg == HOST.load(Ordering::Relaxed) as HWND {
        return false;
    }
    if win::window_pid(fg) == std::process::id() {
        return false;
    }
    let cls = win::class_of(fg);
    if matches!(
        cls.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "TaskbarStudioHost"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
    ) {
        return false;
    }
    if !win::is_visible(fg) || win::is_minimized(fg) || win::is_cloaked(fg) || win::is_tool_window(fg) {
        return false;
    }
    let Some(wr) = win::window_rect(fg) else { return false };
    if win::rect_w(&wr) < 200 || win::rect_h(&wr) < 120 {
        return false;
    }
    let Some(mr) = win::monitor_rect_for_window(fg) else { return false };
    let tol = 2;
    wr.left <= mr.left + tol
        && wr.top <= mr.top + tol
        && wr.right >= mr.right - tol
        && wr.bottom >= mr.bottom - tol
}

fn now_millis() -> u64 {
    now_unix_ms()
}

fn is_over_taskbar_list(x: i32, y: i32) -> bool {
    let mut h = win::window_at_point(x, y);
    for _ in 0..6 {
        if h.is_null() {
            return false;
        }
        if win::class_of(h) == "MSTaskListWClass" {
            return true;
        }
        h = win::parent(h);
    }
    false
}

fn cached_item_at(x: i32, y: i32) -> Option<()> {
    ENGINE.with(|c| {
        let b = c.try_borrow().ok()?;
        let e = b.as_ref()?;
        e.cached_item(x, y).map(|_| ())
    })
}

// ---------------------------------------------------------------------------
// low-level mouse hook
// ---------------------------------------------------------------------------

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let ctx = hook_ctx();
        if ctx.enabled.load(Ordering::Relaxed) {
            let ev = wparam as u32;
            let info = &*(lparam as *const MSLLHOOKSTRUCT);
            let x = info.pt.x;
            let y = info.pt.y;
            let host = HOST.load(Ordering::Relaxed) as HWND;
            let mut consume = false;
            match ev {
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let wheel = ctx.wheel.load(Ordering::Relaxed);
                    if ev == WM_MOUSEWHEEL && wheel != 0 && is_over_taskbar_list(x, y) {
                        let delta = ((info.mouseData >> 16) as i16) as i32;
                        if delta != 0 && !host.is_null() {
                            let kind = if delta > 0 { win::MOUSE_WHEEL_UP } else { win::MOUSE_WHEEL_DOWN };
                            PostMessageW(host, win::WM_APP_MOUSE, kind, pack_xy(x, y));
                            consume = true;
                        }
                    }
                }
                WM_MBUTTONDOWN => {
                    if is_over_taskbar_list(x, y) {
                        let hit = cached_item_at(x, y).is_some();
                        let allow = if hit {
                            ctx.mid_item.load(Ordering::Relaxed) != 0
                        } else {
                            ctx.middle_empty.load(Ordering::Relaxed) != 0
                        };
                        if allow && !host.is_null() {
                            PostMessageW(host, win::WM_APP_MOUSE, win::MOUSE_MID, pack_xy(x, y));
                            consume = true;
                        }
                    }
                }
                WM_LBUTTONDOWN => {
                    let dbl_enabled = ctx.double_empty.load(Ordering::Relaxed) != 0;
                    if dbl_enabled && is_over_taskbar_list(x, y) {
                        if cached_item_at(x, y).is_some() {
                            ctx.last_click_ms.store(0, Ordering::Relaxed);
                        } else {
                            let now = now_millis();
                            let prev = ctx.last_click_ms.load(Ordering::Relaxed);
                            let px = ctx.last_x.load(Ordering::Relaxed);
                            let py = ctx.last_y.load(Ordering::Relaxed);
                            let dt = win::double_click_time_ms() as u64;
                            let dbl = prev != 0
                                && now.saturating_sub(prev) <= dt
                                && (x - px).abs() <= 4
                                && (y - py).abs() <= 4;
                            if dbl {
                                ctx.last_click_ms.store(0, Ordering::Relaxed);
                                if !host.is_null() {
                                    PostMessageW(host, win::WM_APP_MOUSE, win::MOUSE_DBL, pack_xy(x, y));
                                    consume = true;
                                }
                            } else {
                                ctx.last_click_ms.store(now, Ordering::Relaxed);
                                ctx.last_x.store(x, Ordering::Relaxed);
                                ctx.last_y.store(y, Ordering::Relaxed);
                            }
                        }
                    }
                }
                _ => {}
            }
            if consume {
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

struct Engine {
    shared: Arc<Shared>,
    host_hwnd: HWND,
    headless: bool,
    taskbars: Vec<TbState>,
    last_gen: u64,
    last_poll: Instant,
    last_process: Instant,
    last_style: Instant,
    last_snapshot: Instant,
    last_roots: Option<Instant>,
    roots: Vec<(HWND, bool)>,
    last_style_key: (i32, [u8; 3], u8),
    style_applied: bool,
    force_poll: bool,
    force_style: bool,
    conflicts: tweaks::LegacyStatus,
    spacing_checked: bool,
    hook_state: Option<(bool, bool, u32)>,
    last_hook_sync: Instant,
    hook_verify_at: Option<Instant>,
    hook_reapply_at: Option<Instant>,
    hook_retries: u8,
    hook_verified: bool,
    hook: Option<HHOOK>,
    tray: Option<win::TrayIcon>,
    taskbar_created_msg: u32,
    events_seen: u64,
    error: Option<String>,
    autohide: bool,
}

impl Engine {
    fn new(shared: Arc<Shared>, host_hwnd: HWND, headless: bool) -> Self {
        let now = Instant::now();
        let taskbar_created_msg = unsafe {
            RegisterWindowMessageW(win::wide("TaskbarCreated").as_ptr())
        };
        TASKBAR_CREATED_MSG.store(taskbar_created_msg, Ordering::SeqCst);
        Self {
            shared,
            host_hwnd,
            headless,
            taskbars: Vec::new(),
            last_gen: 0,
            last_poll: now.checked_sub(POLL_INTERVAL * 2).unwrap_or(now),
            last_process: now.checked_sub(PROCESS_INTERVAL * 2).unwrap_or(now),
            last_style: now,
            last_snapshot: now.checked_sub(SNAPSHOT_INTERVAL * 2).unwrap_or(now),
            last_roots: None,
            roots: Vec::new(),
            last_style_key: (0, [0, 0, 0], 0),
            style_applied: false,
            force_poll: true,
            force_style: true,
            conflicts: tweaks::LegacyStatus::default(),
            spacing_checked: false,
            hook_state: None,
            last_hook_sync: now.checked_sub(HOOK_SYNC_INTERVAL * 2).unwrap_or(now),
            hook_verify_at: None,
            hook_reapply_at: None,
            hook_retries: 0,
            hook_verified: false,
            hook: None,
            tray: None,
            taskbar_created_msg,
            events_seen: 0,
            error: None,
            autohide: false,
        }
    }

    fn log(&self, msg: &str) {
        config::log_line(&format!("[engine] {msg}"));
    }

    fn on_cfg_change(&mut self, cfg: &Settings, now: Instant) {
        self.sync_mouse(cfg);
        if !cfg.style_enabled && self.style_applied {
            self.reset_style(now);
        }
        if cfg.style_enabled {
            self.force_style = true;
        }
    }

    /// Keep the built-in Explorer Hook in step with the large-icon setting.
    ///
    /// `hook_client::sync` is idempotent and only sends work to Explorer when
    /// the requested state differs from the Hook's actual state; the steady
    /// state is just a window lookup and two tiny queries, so calling it on
    /// every tick does not trigger repeated taskbar rebuilds.
    fn sync_large_icons(&mut self) {
        let desired = tweaks::large_icon_mode_registry();
        let st = hook_client::sync(desired, Some(std::process::id()));
        let key = (st.present, st.enabled, st.owner);
        if self.hook_state != Some(key) {
            self.hook_state = Some(key);
            // A new Hook state needs to prove itself on screen: the taskbar
            // rebuild that follows an owner change can race with the previous
            // owner's restoration, leaving standard metrics in place.
            self.hook_verified = false;
            if !st.enabled {
                self.hook_verify_at = None;
                self.hook_reapply_at = None;
                self.hook_retries = 0;
            }
            if st.enabled {
                self.log("内置大图标 Hook 已启用（32 px，无需 7+ Taskbar Tweaker）");
            } else if let Some(err) = &st.error {
                self.log(&format!("内置大图标 Hook 未就绪：{err}"));
            } else if st.present {
                self.log("内置大图标 Hook 已停用");
            } else {
                self.log("内置大图标 Hook 未注入（按需加载）");
            }
        }
        if !desired {
            self.hook_verify_at = None;
            self.hook_reapply_at = None;
            self.hook_verified = false;
            self.hook_retries = 0;
        } else if st.enabled
            && !self.hook_verified
            && self.hook_verify_at.is_none()
            && self.hook_reapply_at.is_none()
            && self.hook_retries < 2
        {
            // Explorer rebuilds the taskbar asynchronously after the refresh
            // message; give it enough time before judging the result.
            self.hook_verify_at = Some(Instant::now() + Duration::from_millis(1500));
        }
        let hook_err = self.error.as_deref().is_some_and(|e| e.starts_with("大图标 Hook"));
        if desired && !st.enabled {
            if self.error.is_none() || hook_err {
                self.error = st
                    .error
                    .or_else(|| Some("大图标 Hook 尚未就绪，稍后自动重试".to_string()));
            }
        } else if hook_err {
            self.error = None;
        }
    }

    /// Whether the primary taskbar's buttons currently have the wider "large
    /// icons" metrics. At 96 DPI a standard button is ~49 px wide while the
    /// hooked one is ~57 px; grouped windows share a rect and are counted once.
    fn large_icons_effective(&self) -> bool {
        for st in &self.taskbars {
            let l = &st.layout;
            if !l.ok || !l.is_primary || !l.horizontal {
                continue;
            }
            let mut rects: Vec<(i32, i32)> =
                l.items.iter().map(|i| (i.rect.left, i.rect.right)).collect();
            rects.sort_unstable();
            rects.dedup();
            if rects.is_empty() {
                continue;
            }
            let avg = l.span / rects.len() as i32;
            return avg >= 53;
        }
        false
    }

    /// Verify that the relying Hook really produced larger buttons. If the
    /// first rebuild was swallowed (for example right after a crash takeover),
    /// retry once or twice with a clean disable -> enable cycle.
    fn maintain_large_icons(&mut self, now: Instant) {
        let desired = tweaks::large_icon_mode_registry();
        if !desired {
            self.hook_verify_at = None;
            self.hook_reapply_at = None;
            self.hook_verified = false;
            self.hook_retries = 0;
            return;
        }
        if let Some(at) = self.hook_reapply_at {
            if now < at {
                return;
            }
            self.hook_reapply_at = None;
            self.hook_verify_at = None;
            self.sync_large_icons();
            self.hook_verify_at = Some(now + Duration::from_millis(2000));
            self.log("内置大图标 Hook 已重新应用");
            return;
        }
        let Some(at) = self.hook_verify_at else { return };
        if now < at {
            return;
        }
        self.hook_verify_at = None;
        if self.large_icons_effective() {
            if !self.hook_verified {
                self.log("大图标已生效，任务栏按钮宽度已刷新");
            }
            self.hook_verified = true;
            self.hook_retries = 0;
            return;
        }
        let enabled = self.hook_state.map(|(_, e, _)| e).unwrap_or(false);
        if !enabled {
            return;
        }
        if self.hook_retries >= 2 {
            self.log("大图标重试 2 次后按钮仍为标准大小，停止重试");
            return;
        }
        self.hook_retries += 1;
        self.log(&format!(
            "大图标请求已发送但按钮仍为标准宽度，自动重新应用（第 {} 次）",
            self.hook_retries
        ));
        let _ = hook_client::sync(false, Some(std::process::id()));
        self.hook_verified = false;
        // Keep the disabled state for a moment so Explorer really completes
        // its standard-size rebuild before the hooked metrics are put back.
        self.hook_reapply_at = Some(now + Duration::from_millis(1500));
    }

    fn invalidate(&mut self) {
        self.force_poll = true;
        self.force_style = true;
    }

    fn refresh_processes(&mut self, cfg: &Settings, now: Instant) {
        self.last_process = now;
        let legacy = tweaks::legacy_status();
        let changed = legacy.taskbarx_running != self.conflicts.taskbarx_running
            || legacy.tt_running != self.conflicts.tt_running
            || legacy.taskbarx_autostart != self.conflicts.taskbarx_autostart
            || legacy.tt_autostart != self.conflicts.tt_autostart;
        if changed {
            self.log(&format!("旧工具状态变化：{}", legacy.summary()));
        }
        if legacy.taskbarx_running != self.conflicts.taskbarx_running && cfg.style_enabled {
            // TaskbarX may have reset the taskbar accent while it was running;
            // apply ours once more as soon as it is gone (and not in a loop).
            self.force_style = true;
        }
        self.conflicts = legacy;
        self.sync_mouse(cfg);
    }

    fn sync_mouse(&mut self, cfg: &Settings) {
        let ctx = hook_ctx();
        let any = cfg.mouse_enabled
            && (cfg.mid_item != ItemAction::None
                || cfg.double_empty != EmptyAction::None
                || cfg.middle_empty != EmptyAction::None
                || cfg.wheel_action != WheelAction::None);
        // A hidden helper that only provides large taskbar icons does not
        // conflict with our mouse hook; a user-run 7+ Taskbar Tweaker does.
        let tt_blocking = self.conflicts.tt_running && !self.conflicts.tt_managed;
        let should_install = any && !tt_blocking;
        ctx.mid_item.store(item_code(cfg.mid_item), Ordering::Relaxed);
        ctx.double_empty.store(empty_code(cfg.double_empty), Ordering::Relaxed);
        ctx.middle_empty.store(empty_code(cfg.middle_empty), Ordering::Relaxed);
        ctx.wheel.store(wheel_code(cfg.wheel_action), Ordering::Relaxed);
        ctx.enabled.store(should_install, Ordering::Relaxed);

        if should_install && self.hook.is_none() {
            let h = unsafe {
                SetWindowsHookExW(
                    WH_MOUSE_LL,
                    Some(mouse_hook_proc),
                    GetModuleHandleW(std::ptr::null()),
                    0,
                )
            };
            if h.is_null() {
                let err = unsafe { GetLastError() };
                self.error = Some(format!("鼠标钩子安装失败（错误 {err}）"));
                self.log(&format!("SetWindowsHookExW failed: {err}"));
            } else {
                self.hook = Some(h);
                self.log("鼠标增强钩子已安装");
            }
        } else if !should_install && self.hook.is_some() {
            if let Some(h) = self.hook.take() {
                unsafe {
                    UnhookWindowsHookEx(h);
                }
            }
            ctx.enabled.store(false, Ordering::Relaxed);
            ctx.last_click_ms.store(0, Ordering::Relaxed);
            self.log("鼠标增强钩子已卸载");
        }
    }

    fn apply_style(&mut self, cfg: &Settings, now: Instant) {
        let state = cfg.style.accent_state();
        if state == 0 {
            self.reset_style(now);
            return;
        }
        let alpha = if cfg.style.uses_alpha() { cfg.opacity } else { 255 };
        let color = win::argb(alpha, cfg.tint[0], cfg.tint[1], cfg.tint[2]);
        let mut any_ok = false;
        for (root, _) in discover_roots() {
            if win::set_accent(root, state, color) {
                any_ok = true;
            }
        }
        self.style_applied = any_ok;
        self.last_style = now;
        self.last_style_key = (state, cfg.tint, if cfg.style.uses_alpha() { cfg.opacity } else { 255 });
        self.force_style = false;
    }

    fn reset_style(&mut self, now: Instant) {
        for (root, _) in discover_roots() {
            let _ = win::set_accent(root, 0, 0);
        }
        self.style_applied = false;
        self.last_style = now;
        self.force_style = false;
    }

    fn poll(&mut self, cfg: &Settings, now: Instant, force_roots: bool) {
        let refresh_roots = force_roots
            || self.roots.is_empty()
            || self
                .last_roots
                .map(|t| now.duration_since(t) >= ROOTS_REFRESH)
                .unwrap_or(true);
        if refresh_roots {
            let old_roots = std::mem::take(&mut self.roots);
            self.roots = discover_roots();
            // A restarted Explorer creates new taskbar windows that need the
            // appearance applied once again. Do not re-apply periodically to
            // unchanged windows: repeated SetWindowCompositionAttribute calls
            // make the taskbar visibly flicker.
            if old_roots != self.roots {
                self.force_style = true;
            }
            self.last_roots = Some(now);
        }
        let layouts = probe_roots(&self.roots);
        let mut new_states: Vec<TbState> = Vec::with_capacity(layouts.len());
        for mut layout in layouts {
            let existing = self
                .taskbars
                .iter()
                .position(|s| s.layout.list_hwnd == layout.list_hwnd);
            if let Some(idx) = existing {
                let mut st = self.taskbars.remove(idx);
                // While icons are moving, MSAA measurements can jitter by a pixel
                // or two. Keep the previous span/inset unless the button list
                // actually changed; free region and rects always refresh.
                let same_buttons = st.layout.ok
                    && layout.ok
                    && st.layout.item_names == layout.item_names
                    && st.layout.horizontal == layout.horizontal;
                if same_buttons
                    && (layout.span - st.layout.span).abs() <= 2
                    && (layout.inset - st.layout.inset).abs() <= 2
                {
                    layout.span = st.layout.span;
                    layout.inset = st.layout.inset;
                }
                st.layout = layout;
                let (t, fb, status) = compute_target(&st.layout, cfg);
                st.layout.target_rel = t;
                st.layout.fallback = fb;
                st.layout.status = status;
                st.last_snapshot_clear();
                new_states.push(st);
            } else {
                let mut st = TbState::new(layout, now);
                let (t, fb, status) = compute_target(&st.layout, cfg);
                st.layout.target_rel = t;
                st.layout.fallback = fb;
                st.layout.status = status;
                new_states.push(st);
            }
        }
        self.taskbars = new_states;
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let cfg = self.shared.cfg();
        let gen = self.shared.cfg_gen.load(Ordering::SeqCst);
        if gen != self.last_gen {
            self.last_gen = gen;
            self.on_cfg_change(&cfg, now);
        }
        if now.duration_since(self.last_process) >= PROCESS_INTERVAL {
            self.refresh_processes(&cfg, now);
        }
        if !self.spacing_checked {
            self.spacing_checked = true;
            tweaks::ensure_desktop_spacing_live();
        }
        if self.hook_reapply_at.is_none()
            && (self.hook_state.is_none() || now.duration_since(self.last_hook_sync) >= HOOK_SYNC_INTERVAL)
        {
            self.last_hook_sync = now;
            self.sync_large_icons();
        }
        let force_poll = self.force_poll;
        let need_poll = force_poll || now.duration_since(self.last_poll) >= POLL_INTERVAL;
        if need_poll {
            self.force_poll = false;
            self.last_poll = now;
            self.poll(&cfg, now, force_poll);
        }
        self.maintain_large_icons(now);

        // --- taskbar appearance -------------------------------------------
        let style_blocked = self.conflicts.taskbarx_running;
        if cfg.style_enabled && !style_blocked {
            let key = (
                cfg.style.accent_state(),
                cfg.tint,
                if cfg.style.uses_alpha() { cfg.opacity } else { 255 },
            );
            if !self.style_applied
                || self.force_style
                || key != self.last_style_key
            {
                self.apply_style(&cfg, now);
            }
        } else if self.style_applied {
            self.reset_style(now);
        }

        // --- centering ----------------------------------------------------
        let fullscreen = cfg.pause_fullscreen && is_fullscreen();
        self.autohide = win::taskbar_autohide();
        let autohide_pause = cfg.pause_autohide && self.autohide;
        let center_blocked = self.conflicts.taskbarx_running;

        let mut any_eligible = false;
        let mut any_fallback = false;
        let mut owned_count = 0usize;

        for st in &mut self.taskbars {
            let (t, fb, status) = compute_target(&st.layout, &cfg);
            st.layout.target_rel = t;
            st.layout.fallback = fb;
            st.layout.status = status;
            let eligible = cfg.center_enabled
                && st.layout.ok
                && !center_blocked
                && !fullscreen
                && !autohide_pause
                && (cfg.multi_monitor || st.layout.is_primary)
                && (cfg.vertical_support || st.layout.horizontal);
            if eligible {
                any_eligible = true;
                if fb {
                    any_fallback = true;
                }
            }
            if !eligible && !st.owned {
                st.planned_valid = false;
                st.anim.active = false;
                st.planned = 0.0;
                continue;
            }
            let Some(actual) = read_rel_of(st) else { continue };
            st.current_rel = actual;
            let final_target = if eligible { t as f64 } else { 0.0 };
            let target_changed = !st.planned_valid || (final_target - st.planned).abs() > 0.75;
            if target_changed {
                st.planned = final_target;
                st.planned_valid = true;
                let dur = if eligible {
                    match cfg.animation {
                        AnimationKind::None => 0,
                        _ => cfg.duration_ms.clamp(60, 800),
                    }
                } else {
                    0
                };
                let dist = (actual - final_target).abs();
                if dur > 0 && dist > 0.5 {
                    st.anim = Anim {
                        active: true,
                        from: actual,
                        to: final_target,
                        start: now,
                        dur_ms: dur,
                        kind: cfg.animation,
                        last_written: None,
                    };
                } else {
                    st.anim.active = false;
                    st.anim.from = actual;
                    st.anim.to = final_target;
                    st.anim.last_written = None;
                }
            }
            let mut pos = st.anim.to;
            if st.anim.active {
                let elapsed = now.duration_since(st.anim.start).as_secs_f64() * 1000.0;
                let p = (elapsed / st.anim.dur_ms.max(1) as f64).clamp(0.0, 1.0);
                if p >= 1.0 {
                    st.anim.active = false;
                    pos = st.anim.to;
                } else {
                    pos = st.anim.from + (st.anim.to - st.anim.from) * ease(st.anim.kind, p);
                }
            }
            let rounded = pos.round() as i32;
            let need_write = if st.anim.active {
                st.anim.last_written != Some(rounded)
            } else {
                (actual - final_target).abs() > 0.9
            };
            if need_write {
                write_rel_of(st, rounded, true);
                if st.anim.active {
                    st.anim.last_written = Some(rounded);
                }
                st.owned = eligible;
            } else if !eligible {
                st.owned = false;
            }
            if eligible && st.owned {
                owned_count += 1;
            }
        }

        // --- snapshot -----------------------------------------------------
        if now.duration_since(self.last_snapshot) >= SNAPSHOT_INTERVAL {
            self.last_snapshot = now;
            let events = self.shared.events.load(Ordering::Relaxed);
            let mut snap = match self.shared.snap.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            snap.engine_ready = true;
            snap.fullscreen = fullscreen;
            snap.autohide = self.autohide;
            snap.legacy = self.conflicts.clone();
            snap.events = events;
            snap.updated_at = config::now_string();
            snap.error = self.error.clone();
            let mut bars = Vec::with_capacity(self.taskbars.len());
            let mut all_fallback = !self.taskbars.is_empty();
            let mut any_blocked_by_multi = false;
            let mut any_blocked_by_vertical = false;
            for st in &self.taskbars {
                let list = st.layout.list_hwnd as HWND;
                let r = win::window_rect(list).unwrap_or(st.layout.list_rect);
                if !st.layout.fallback {
                    all_fallback = false;
                }
                let eligible = cfg.center_enabled
                    && st.layout.ok
                    && !center_blocked
                    && !fullscreen
                    && !autohide_pause
                    && (cfg.multi_monitor || st.layout.is_primary)
                    && (cfg.vertical_support || st.layout.horizontal);
                if cfg.center_enabled && st.layout.ok {
                    if !cfg.multi_monitor && !st.layout.is_primary {
                        any_blocked_by_multi = true;
                    }
                    if !cfg.vertical_support && !st.layout.horizontal {
                        any_blocked_by_vertical = true;
                    }
                }
                let status = if !cfg.center_enabled {
                    "已关闭".to_string()
                } else if center_blocked {
                    "已暂停：TaskbarX 运行中".into()
                } else if fullscreen {
                    "全屏应用中，自动让位".into()
                } else if autohide_pause {
                    "任务栏自动隐藏，自动让位".into()
                } else if !cfg.multi_monitor && !st.layout.is_primary {
                    "副屏未启用".into()
                } else if !cfg.vertical_support && !st.layout.horizontal {
                    "垂直任务栏未启用".into()
                } else {
                    st.layout.status.clone()
                };
                bars.push(TaskbarSnapshot {
                    name: st.layout.name.clone(),
                    is_primary: st.layout.is_primary,
                    horizontal: st.layout.horizontal,
                    list_left: r.left,
                    list_top: r.top,
                    list_width: win::rect_w(&r),
                    list_height: win::rect_h(&r),
                    content_span: st.layout.span,
                    item_count: st.layout.items.len(),
                    offset_px: st.current_rel.round() as i32,
                    target_offset_px: if eligible { st.layout.target_rel } else { 0 },
                    fallback: st.layout.fallback,
                    active: eligible && st.owned,
                    status,
                    item_names: st.layout.item_names.clone(),
                });
            }
            snap.taskbars = bars;
            snap.center_active = owned_count > 0 && cfg.center_enabled && !center_blocked && !fullscreen && !autohide_pause;
            snap.center_state = if !cfg.center_enabled {
                "已关闭".to_string()
            } else if center_blocked {
                "已暂停：检测到 TaskbarX，避免双方抢占".into()
            } else if fullscreen {
                "全屏应用中，已自动让位".into()
            } else if autohide_pause {
                "任务栏自动隐藏中，已自动让位".into()
            } else if self.taskbars.is_empty() {
                "未发现任务栏".into()
            } else if !self.taskbars.iter().any(|s| s.layout.ok) {
                "等待任务栏图标…".into()
            } else if any_blocked_by_multi {
                any_fallback = true;
                "仅主任务栏生效（副屏已关闭）".into()
            } else if any_blocked_by_vertical {
                any_fallback = true;
                "部分任务栏为垂直方向，已跳过".into()
            } else if all_fallback {
                "图标过多，已回退左对齐".into()
            } else if owned_count > 0 {
                format!("已居中 · {} 条任务栏", owned_count)
            } else {
                "正在定位图标…".into()
            };

            let style_blocked_now = self.conflicts.taskbarx_running;
            snap.style_active = cfg.style_enabled && self.style_applied && !style_blocked_now;
            snap.style_state = if !cfg.style_enabled {
                "已关闭".into()
            } else if style_blocked_now {
                "已暂停：TaskbarX 正在运行".into()
            } else if self.style_applied {
                format!("{} · 已应用", cfg.style.label())
            } else {
                "等待任务栏窗口…".into()
            };

            let mouse_blocked = self.conflicts.tt_running && !self.conflicts.tt_managed;
            let any_mouse_action = cfg.mid_item != ItemAction::None
                || cfg.double_empty != EmptyAction::None
                || cfg.middle_empty != EmptyAction::None
                || cfg.wheel_action != WheelAction::None;
            snap.mouse_active = self.hook.is_some() && cfg.mouse_enabled && !mouse_blocked;
            snap.mouse_state = if !cfg.mouse_enabled {
                "已关闭".into()
            } else if mouse_blocked {
                "已暂停：7+ Taskbar Tweaker 正在运行".into()
            } else if !any_mouse_action {
                "已开启，但还没有配置动作".into()
            } else if self.hook.is_some() {
                "鼠标增强已就绪".into()
            } else {
                "鼠标钩子未安装".into()
            };
            self.events_seen = events;
            // Publish for the on-demand UI process, then release the lock so
            // disk I/O never blocks tray commands or the mouse hook.
            let published = snap.clone();
            drop(snap);
            let _ = state::write_runtime(&published);
        }
    }

    fn cached_item(&self, x: i32, y: i32) -> Option<&TbItem> {
        for st in &self.taskbars {
            for it in &st.layout.items {
                if win::contains(&it.rect, x, y) {
                    return Some(it);
                }
            }
        }
        None
    }

    fn point_over_taskbar(&self, x: i32, y: i32) -> bool {
        for st in &self.taskbars {
            let list = st.layout.list_hwnd as HWND;
            if let Some(r) = win::window_rect(list) {
                if win::contains(&r, x, y) {
                    return true;
                }
            }
        }
        false
    }

    /// Fresh MSAA lookup used when a click actually arrives.
    fn item_at(&self, x: i32, y: i32) -> Option<TbItem> {
        for st in &self.taskbars {
            let list = st.layout.list_hwnd as HWND;
            if !win::is_window(list) {
                continue;
            }
            let Some(r) = win::window_rect(list) else { continue };
            if !win::contains(&r, x, y) {
                continue;
            }
            for it in fetch_items(list, st.layout.horizontal) {
                if win::contains(&it.rect, x, y) {
                    return Some(it);
                }
            }
            return None; // over the task list, but blank space
        }
        None
    }

    fn on_mouse(&mut self, kind: usize, x: i32, y: i32) {
        let cfg = self.shared.cfg();
        if !cfg.mouse_enabled {
            return;
        }
        self.shared.bump_event();
        match kind {
            win::MOUSE_MID => {
                if let Some(item) = self.item_at(x, y) {
                    if cfg.mid_item == ItemAction::Close {
                        self.log(&format!("中键点击任务栏按钮：{}", item.name));
                        self.close_item(&item.name);
                    }
                } else if self.point_over_taskbar(x, y) {
                    self.log("中键点击任务栏空白处");
                    self.do_empty(cfg.middle_empty);
                }
            }
            win::MOUSE_DBL => {
                if self.item_at(x, y).is_none() && self.point_over_taskbar(x, y) {
                    self.log("双击任务栏空白处");
                    self.do_empty(cfg.double_empty);
                }
            }
            win::MOUSE_WHEEL_UP | win::MOUSE_WHEEL_DOWN => {
                if self.point_over_taskbar(x, y) {
                    let up = kind == win::MOUSE_WHEEL_UP;
                    match cfg.wheel_action {
                        WheelAction::SwitchDesktops => {
                            self.log(if up { "滚轮上滚：切换上一个虚拟桌面" } else { "滚轮下滚：切换下一个虚拟桌面" });
                            win::switch_desktop(up);
                        }
                        WheelAction::Volume => {
                            self.log(if up { "滚轮上滚：音量 +" } else { "滚轮下滚：音量 -" });
                            win::volume_step(up);
                        }
                        WheelAction::None => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn do_empty(&self, action: EmptyAction) {
        match action {
            EmptyAction::None => {}
            EmptyAction::ShowDesktop => win::show_desktop(),
            EmptyAction::TaskManager => win::open_task_manager(),
            EmptyAction::StartMenu => win::open_start_menu(),
            EmptyAction::Mute => win::toggle_mute(),
        }
    }

    fn close_item(&mut self, raw_name: &str) {
        let name = raw_name.trim();
        if name.is_empty() {
            return;
        }
        let exe_by_pid: std::collections::HashMap<u32, String> = win::process_snapshot().into_iter().collect();
        let low = name.to_lowercase();
        let mut scored: Vec<(u32, HWND, String)> = Vec::new();
        for hwnd in win::top_windows() {
            if !win::is_visible(hwnd) || win::is_minimized(hwnd) || win::is_cloaked(hwnd) {
                continue;
            }
            if hwnd == self.host_hwnd {
                continue;
            }
            let cls = win::class_of(hwnd);
            if matches!(
                cls.as_str(),
                "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Progman"
                    | "WorkerW"
                    | "Shell_InputSwitchTopLevelWindow"
                    | "MultitaskingViewFrame"
                    | "ForegroundStaging"
                    | "TaskListThumbnailWnd"
                    | "Xaml_WindowedPopupClass"
                    | "ApplicationManager_DesktopShellWindow"
                    | "Windows.UI.Core.CoreWindow"
                    | "TaskbarStudioHost"
            ) {
                continue;
            }
            if win::is_tool_window(hwnd) {
                continue;
            }
            let title = win::title_of(hwnd);
            if title.is_empty() {
                continue;
            }
            let pid = win::window_pid(hwnd);
            let exe = exe_by_pid.get(&pid).cloned().unwrap_or_default();
            let stem = std::path::Path::new(&exe)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let tl = title.to_lowercase();
            let mut score = 0u32;
            if tl == low {
                score = 100;
            } else if tl.starts_with(&low) {
                let next = title.chars().nth(name.chars().count()).unwrap_or(' ');
                if next.is_whitespace() || matches!(next, '-' | '–' | '—' | '(' | '[' | '·' | ':' | '：') {
                    score = 90;
                }
            }
            if score == 0 && !stem.is_empty() && stem == low {
                score = 80;
            }
            if score > 0 {
                scored.push((score, hwnd, title));
            }
        }
        if scored.is_empty() {
            self.log(&format!("关闭失败：找不到与“{name}”匹配的窗口"));
            return;
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        let best = scored[0].0;
        let top: Vec<_> = scored.iter().filter(|s| s.0 == best).collect();
        if top.len() > 1 {
            self.log(&format!(
                "关闭取消：“{name}”匹配到 {} 个窗口，无法唯一确定",
                top.len()
            ));
            return;
        }
        let (_, hwnd, title) = scored[0].clone();
        let ok = unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        if ok == 0 {
            let err = unsafe { GetLastError() };
            self.log(&format!("关闭“{title}”失败（错误 {err}，可能权限更高）"));
        } else {
            self.log(&format!("已请求关闭“{title}”"));
        }
    }

    fn on_command(&mut self, cmd: usize) {
        match cmd {
            // CMD_SHOW / CMD_QUIT touch other windows (EnumWindows sends
            // messages synchronously), so the window procedure dispatches
            // them outside the engine borrow. Reaching here is a no-op.
            CMD_SHOW => {}
            CMD_REFRESH => {
                self.force_poll = true;
                self.force_style = true;
                self.error = None;
                self.shared.bump_event();
                self.log("收到界面刷新请求，重新检测任务栏");
            }
            CMD_TOGGLE_CENTER => {
                let mut g = match self.shared.cfg.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                g.center_enabled = !g.center_enabled;
                if let Err(e) = config::save(&g) {
                    self.log(&format!("保存配置失败：{e}"));
                }
            }
            CMD_RESET_STYLE => {
                let mut g = match self.shared.cfg.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                g.style_enabled = false;
                if let Err(e) = config::save(&g) {
                    self.log(&format!("保存配置失败：{e}"));
                }
            }
            CMD_QUIT => {
                self.shared.exit_requested.store(true, Ordering::SeqCst);
                self.shared.quit.store(true, Ordering::SeqCst);
                self.shared.bump_event();
                self.log("收到退出请求，正在恢复任务栏");
                unsafe {
                    PostQuitMessage(0);
                }
            }
            _ => {}
        }
        self.shared.bump_event();
    }

    fn on_taskbar_created(&mut self) {
        self.log("收到 TaskbarCreated：资源管理器已重启，重新挂载");
        if !self.headless {
            if let Some(t) = self.tray.take() {
                t.delete();
            }
            self.tray = win::TrayIcon::add(self.host_hwnd, 1, "Taskbar Studio");
        }
        self.taskbars.clear();
        self.style_applied = false;
        self.force_style = true;
        self.force_poll = true;
        self.last_poll = Instant::now().checked_sub(POLL_INTERVAL * 2).unwrap_or_else(Instant::now);
        self.last_gen = 0;
        self.spacing_checked = false;
        // Explorer restarted: the injected Hook is gone with it, so forget the
        // remembered state and let the next tick inject it again if enabled.
        self.hook_state = None;
    }

    fn shutdown(&mut self) {
        if let Some(h) = self.hook.take() {
            unsafe {
                UnhookWindowsHookEx(h);
            }
        }
        hook_ctx().enabled.store(false, Ordering::Relaxed);
        for st in &mut self.taskbars {
            if st.owned {
                write_rel_of(st, 0, false);
                st.owned = false;
            }
        }
        if self.style_applied {
            for (root, _) in discover_roots() {
                let _ = win::set_accent(root, 0, 0);
            }
            self.style_applied = false;
        }
        if let Some(t) = self.tray.take() {
            t.delete();
        }
        // Ask the built-in Hook to put the taskbar back to standard size.
        let _ = hook_client::sync(false, None);
        tweaks::shutdown_large_icon_helper();
        unsafe {
            KillTimer(self.host_hwnd, TIMER_ID);
        }
        self.log("引擎已停止，任务栏已恢复");
    }
}

impl TbState {
    fn last_snapshot_clear(&mut self) {
        // reserved for future smoothing state
    }
}

// ---------------------------------------------------------------------------
// window, thread and worker
// ---------------------------------------------------------------------------

fn with_engine<R>(f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.with(|cell| {
        let mut b = cell.try_borrow_mut().ok()?;
        b.as_mut().map(f)
    })
}

unsafe extern "system" fn host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wparam == TIMER_ID {
                with_engine(|e| e.tick());
            }
            0
        }
        win::WM_APP_MOUSE => {
            let (x, y) = unpack_xy(lparam);
            with_engine(|e| e.on_mouse(wparam, x, y));
            0
        }
        win::WM_APP_CMD => {
            dispatch_command(wparam);
            0
        }
        win::WM_TRAY => {
            let ev = (lparam as u32) & 0xFFFF;
            match ev {
                NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    let show = with_engine(|e| !e.headless).unwrap_or(false);
                    if show {
                        show_or_launch_gui();
                    }
                    0
                }
                WM_CONTEXTMENU | WM_RBUTTONUP => {
                    let center_on = with_engine(|e| e.shared.cfg().center_enabled).unwrap_or(true);
                    let toggle_label = if center_on { "暂停居中" } else { "恢复居中" };
                    let items: [(u32, &str, bool); 4] = [
                        (CMD_SHOW as u32, "显示主界面", false),
                        (CMD_TOGGLE_CENTER as u32, toggle_label, false),
                        (CMD_RESET_STYLE as u32, "恢复任务栏默认外观", true),
                        (CMD_QUIT as u32, "退出 Taskbar Studio", false),
                    ];
                    // popup_menu runs a modal message loop; never hold the
                    // engine borrow across it.
                    let cmd = win::popup_menu(hwnd, &items);
                    if cmd != 0 {
                        dispatch_command(cmd as usize);
                    }
                    0
                }
                _ => 0,
            }
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => {
            let tc = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
            if tc != 0 && msg == tc {
                with_engine(|e| e.on_taskbar_created());
                return 0;
            }
            match msg {
                WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                    with_engine(|e| e.invalidate());
                    0
                }
                _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
        }
    }
}

/// Commands that create, focus or enumerate windows must run outside the
/// ENGINE RefCell borrow: EnumWindows / GetWindowTextLength can deliver
/// nested messages straight back into host_wndproc.
fn dispatch_command(cmd: usize) {
    match cmd {
        CMD_SHOW => {
            let show = with_engine(|e| !e.headless).unwrap_or(false);
            if show {
                show_or_launch_gui();
            }
        }
        CMD_QUIT => {
            let close_gui = with_engine(|e| {
                let close = !e.headless;
                e.on_command(CMD_QUIT);
                close
            })
            .unwrap_or(false);
            if close_gui {
                let gui = win::find_gui_window_any();
                if !gui.is_null() {
                    unsafe {
                        PostMessageW(gui, WM_CLOSE, 0, 0);
                    }
                }
            }
        }
        _ => {
            with_engine(|e| e.on_command(cmd));
        }
    }
}

fn read_rel_of(st: &TbState) -> Option<f64> {
    let list = st.layout.list_hwnd as HWND;
    let r = win::window_rect(list)?;
    Some(if st.layout.horizontal {
        (r.left - st.layout.parent_origin.x) as f64
    } else {
        (r.top - st.layout.parent_origin.y) as f64
    })
}

fn write_rel_of(st: &TbState, rel: i32, async_pos: bool) {
    let list = st.layout.list_hwnd as HWND;
    let Some(r) = win::window_rect(list) else { return };
    if st.layout.horizontal {
        let y = r.top - st.layout.parent_origin.y;
        win::set_child_position(list, rel, y, async_pos);
    } else {
        let x = r.left - st.layout.parent_origin.x;
        win::set_child_position(list, x, rel, async_pos);
    }
}

/// Start the background engine thread.
pub fn start(shared: Arc<Shared>, headless: bool) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("taskbar-engine".into())
        .spawn(move || worker_main(shared, headless))
        .expect("spawn engine thread")
}

fn worker_main(shared: Arc<Shared>, headless: bool) {
    config::init_log(false);
    let mut com_ok = false;
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        if hr >= 0 {
            com_ok = true;
        } else {
            config::log_line(&format!("[engine] CoInitializeEx failed: 0x{hr:08X}"));
        }
    }
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_w = win::wide("TaskbarStudioHost");
    let title_w = win::wide("Taskbar Studio Host");
    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(host_wndproc);
        wc.hInstance = hinst;
        wc.lpszClassName = class_w.as_ptr();
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        RegisterClassW(&wc); // harmless if the class already exists
    }
    let host = unsafe {
        CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null_mut(),
        )
    };
    if host.is_null() {
        let err = unsafe { GetLastError() };
        config::log_line(&format!("[engine] CreateWindowExW failed: {err}"));
        shared.snap.lock().unwrap().error = Some(format!("无法创建后台窗口（错误 {err}）"));
        if com_ok {
            unsafe { CoUninitialize() };
        }
        return;
    }
    HOST.store(host as isize, Ordering::SeqCst);
    shared.worker_tid.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);

    // v0.1.3 kept large icons in an external 7+ Taskbar Tweaker helper. Fold
    // that state into our own registry value once; afterwards the built-in
    // Hook handles everything.
    if tweaks::migrate_helper_to_hook() {
        config::log_line("[engine] 已将旧版大图标助手迁移为内置 Hook");
    }
    let mut engine = Engine::new(shared.clone(), host, headless);
    if !headless {
        engine.tray = win::TrayIcon::add(host, 1, "Taskbar Studio");
        if engine.tray.is_none() {
            engine.log("托盘图标创建失败（可能资源管理器尚未就绪）");
        }
    }
    unsafe {
        SetTimer(host, TIMER_ID, 16, None);
    }
    ENGINE.with(|c| *c.borrow_mut() = Some(engine));
    // Run one tick immediately so the taskbar settles without waiting.
    with_engine(|e| e.tick());

    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    ENGINE.with(|c| {
        if let Some(mut e) = c.borrow_mut().take() {
            e.shutdown();
        }
    });
    unsafe {
        DestroyWindow(host);
    }
    HOST.store(0, Ordering::SeqCst);
    if com_ok {
        unsafe {
            CoUninitialize();
        }
    }
}

/// Best-effort focus/show of the main GUI window (called from tray or second launch).
pub fn show_request() -> bool {
    let host = HOST.load(Ordering::Relaxed) as HWND;
    if !host.is_null() {
        return unsafe { PostMessageW(host, win::WM_APP_CMD, CMD_SHOW, 0) != 0 };
    }
    if win::find_gui_window_any().is_null() {
        launch_gui()
    } else {
        win::show_gui_window();
        true
    }
}

/// Spawn the UI process.  The core keeps running whether or not the UI exists.
pub fn launch_gui() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    std::process::Command::new(exe)
        .arg("--gui")
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .is_ok()
}

/// Tray "show" and the tray double-click both land here.
pub fn show_or_launch_gui() {
    let existing = win::find_gui_window_any();
    if existing.is_null() {
        if !launch_gui() {
            config::log_line("[core] 启动界面进程失败");
        }
    } else {
        win::focus_window(existing);
    }
}

fn post_core(cmd: usize) -> bool {
    let host = HOST.load(Ordering::Relaxed) as HWND;
    if !host.is_null() {
        return unsafe { PostMessageW(host, win::WM_APP_CMD, cmd, 0) != 0 };
    }
    let core = win::find_core_window();
    if core.is_null() {
        return false;
    }
    unsafe { PostMessageW(core, win::WM_APP_CMD, cmd, 0) != 0 }
}

/// Ask the core to exit; works both in-process and from the UI process.
pub fn request_quit() {
    let _ = post_core(CMD_QUIT);
}

/// Ask the core to re-probe taskbars and re-apply appearance immediately.
pub fn request_refresh() {
    let _ = post_core(CMD_REFRESH);
}

/// Fetch config edits made by the UI process and feed them into the engine.
pub fn start_config_watcher(shared: Arc<Shared>) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("config-watch".into())
        .spawn(move || {
            let path = config::config_path();
            let mut last_text = std::fs::read_to_string(&path).ok();
            loop {
                std::thread::sleep(Duration::from_millis(400));
                if shared.quit.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if last_text.as_deref() == Some(text.as_str()) {
                    continue;
                }
                last_text = Some(text.clone());
                if let Ok(disk) = serde_json::from_str::<Settings>(&text) {
                    let cur = shared.cfg();
                    if disk != cur {
                        if let Ok(mut g) = shared.cfg.lock() {
                            *g = disk;
                        }
                        shared.bump();
                        config::log_line("[core] 已从界面载入新配置");
                    }
                }
            }
        })
        .expect("spawn config watcher")
}

pub fn host_window() -> HWND {
    HOST.load(Ordering::Relaxed) as HWND
}

/// Diagnostic output used by `--diagnose`; call from the main thread only.
pub fn diagnose_json() -> String {
    let mut com_ok = false;
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        if hr >= 0 {
            com_ok = true;
        }
    }
    let layouts = probe_layouts();
    let roots: Vec<serde_json::Value> = discover_roots()
        .into_iter()
        .map(|(h, primary)| {
            let r = win::window_rect(h).unwrap_or(RECT { left: 0, top: 0, right: 0, bottom: 0 });
            serde_json::json!({
                "hwnd": format!("{:?}", h),
                "primary": primary,
                "rect": [r.left, r.top, r.right, r.bottom],
                "class": win::class_of(h),
            })
        })
        .collect();
    let bars: Vec<serde_json::Value> = layouts
        .iter()
        .map(|l| {
            serde_json::json!({
                "bar_hwnd": format!("0x{:X}", l.bar_hwnd),
                "list_hwnd": format!("0x{:X}", l.list_hwnd),
                "parent_hwnd": format!("0x{:X}", l.parent_hwnd),
                "name": l.name,
                "is_primary": l.is_primary,
                "horizontal": l.horizontal,
                "list_rect": [l.list_rect.left, l.list_rect.top, l.list_rect.right, l.list_rect.bottom],
                "parent_origin": [l.parent_origin.x, l.parent_origin.y],
                "inset": l.inset,
                "span": l.span,
                "free_start": l.free_start,
                "free_end": l.free_end,
                "bar_len": l.bar_len,
                "bar_origin": l.bar_origin,
                "ok": l.ok,
                "items": l.items.iter().map(|it| serde_json::json!({
                    "name": it.name,
                    "rect": [it.rect.left, it.rect.top, it.rect.right, it.rect.bottom],
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let v = serde_json::json!({
        "ok": true,
        "fullscreen": is_fullscreen(),
        "foreground": {
            "class": win::class_of(unsafe { GetForegroundWindow() }),
            "title": win::title_of(unsafe { GetForegroundWindow() }),
            "rect": win::window_rect(unsafe { GetForegroundWindow() }).map(|r| vec![r.left, r.top, r.right, r.bottom]),
            "monitor": win::monitor_rect_for_window(unsafe { GetForegroundWindow() }).map(|r| vec![r.left, r.top, r.right, r.bottom]),
            "exstyle": format!("0x{:X}", win::window_exstyle(unsafe { GetForegroundWindow() })),
            "visible": win::is_visible(unsafe { GetForegroundWindow() }),
            "minimized": win::is_minimized(unsafe { GetForegroundWindow() }),
            "cloaked": win::is_cloaked(unsafe { GetForegroundWindow() }),
            "tool": win::is_tool_window(unsafe { GetForegroundWindow() }),
            "pid": win::window_pid(unsafe { GetForegroundWindow() }),
        },
        "autohide": { "enabled": win::taskbar_autohide() },
        "legacy": tweaks::legacy_status(),
        "roots": roots,
        "taskbars": bars,
    });
    if com_ok {
        unsafe { CoUninitialize() };
    }
    serde_json::to_string_pretty(&v).unwrap_or_else(|_| "{}".into())
}
