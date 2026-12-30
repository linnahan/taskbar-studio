#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod desktop;
mod engine;
mod hook_client;
mod msaa;
mod state;
mod theme;
mod tweaks;
mod win;

use config::Settings;
use std::time::{Duration, Instant};

fn main() {
    // Leave a breadcrumb if anything panics; release builds abort on panic,
    // so without this the process would vanish without a diagnostic.
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let text = format!(
            "[panic] thread={:?} {}\n{}\n",
            std::thread::current().name(),
            info,
            std::backtrace::Backtrace::force_capture()
        );
        let dir = config::data_dir().join("logs");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("panic.log"))
        {
            let _ = f.write_all(text.as_bytes());
            let _ = f.flush();
        }
    }));
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--diagnose") {
        println!("{}", engine::diagnose_json());
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("Taskbar Studio {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--legacy-status") {
        println!(
            "{}",
            serde_json::to_string_pretty(&tweaks::legacy_status()).unwrap_or_default()
        );
        return;
    }
    if args.iter().any(|a| a == "--takeover-legacy") {
        let rep = tweaks::takeover_legacy();
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
        let st = tweaks::legacy_status();
        println!("after: {}", serde_json::to_string(&st).unwrap_or_default());
        return;
    }
    if args.iter().any(|a| a == "--restore-legacy") {
        let rep = tweaks::restore_legacy();
        // If the resident core is running, stop it so it releases the taskbar
        // and does not keep our autostart entry alive.
        engine::request_quit();
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default());
        return;
    }
    if args.iter().any(|a| a == "--quit-core" || a == "--quit") {
        // Stop the resident core (and let it close the console, if open).
        // Works from a terminal, a shortcut, or our own UI.
        engine::request_quit();
        return;
    }
    if args.iter().any(|a| a == "--icon-status") {
        let tw = tweaks::Tweaks::read();
        let live = desktop::current_spacing();
        let hs = hook_client::query();
        println!(
            "desktop_icon_size={} desktop_spacing={}x{} live_spacing={} labels_hidden={} dpi={} taskbar_small_icons={} taskbar_large_icons={} hook_present={} hook_enabled={} hook_owner={} helper_running={} helper_managed={}",
            tw.desktop_icon_size,
            tw.desktop_spacing_x,
            tw.desktop_spacing_y,
            live
                .map(|(h, v)| format!("{h}x{v}"))
                .unwrap_or_else(|| "unknown".to_string()),
            desktop::labels_hidden()
                .map(|b| b.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
            desktop::desktop_dpi(),
            tw.small_icons,
            tw.taskbar_large_icons,
            hs.present,
            hs.enabled,
            hs.owner,
            win::process_running("7+ Taskbar Tweaker.exe"),
            tweaks::large_icons_managed()
        );
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--set-desktop-icon-size") {
        let Some(px) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) else {
            println!("usage: --set-desktop-icon-size <16-256>");
            return;
        };
        let mut tw = tweaks::Tweaks::read();
        match tw.set_desktop_icon_size(px) {
            Ok(live) => println!(
                "desktop_icon_size={} live={}",
                tw.desktop_icon_size, live
            ),
            Err(e) => println!("error: {e}"),
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--set-taskbar-icon-size") {
        let v = match args.get(i + 1).map(|s| s.as_str()) {
            Some("small") => "small",
            Some("standard") => "standard",
            Some("large") => "large",
            _ => {
                println!("usage: --set-taskbar-icon-size <standard|small|large>");
                return;
            }
        };
        let mut tw = tweaks::Tweaks::read();
        let res = match v {
            "small" => tw.set_small_icons(true),
            "large" => tw.set_taskbar_large_icons(true),
            _ => {
                if tw.taskbar_large_icons {
                    tw.set_taskbar_large_icons(false)
                } else {
                    tw.set_small_icons(false)
                }
            }
        };
        match res {
            Ok(()) => {
                let hs = hook_client::sync(tw.taskbar_large_icons, None);
                println!(
                    "taskbar_small_icons={} taskbar_large_icons={} hook_present={} hook_enabled={} hook_error={}",
                    tw.small_icons,
                    tw.taskbar_large_icons,
                    hs.present,
                    hs.enabled,
                    hs.error.unwrap_or_default()
                )
            }
            Err(e) => println!("error: {e}"),
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--set-large-icons") {
        let on = match args.get(i + 1).map(|s| s.as_str()) {
            Some("on") | Some("1") | Some("true") => true,
            Some("off") | Some("0") | Some("false") => false,
            _ => {
                println!("usage: --set-large-icons <on|off>");
                return;
            }
        };
        let mut tw = tweaks::Tweaks::read();
        match tw.set_taskbar_large_icons(on) {
            Ok(()) => {
                let hs = hook_client::sync(tw.taskbar_large_icons, None);
                println!(
                    "taskbar_large_icons={} hook_present={} hook_enabled={} hook_error={}",
                    tw.taskbar_large_icons,
                    hs.present,
                    hs.enabled,
                    hs.error.unwrap_or_default()
                )
            }
            Err(e) => println!("error: {e}"),
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--set-spacing") {
        let Some(hx) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) else {
            println!("usage: --set-spacing <48-160> [vertical 96-180]");
            return;
        };
        let mut tw = tweaks::Tweaks::read();
        let vy = args
            .get(i + 2)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(tw.desktop_spacing_y);
        match tw.set_desktop_spacing(hx, vy) {
            Ok(live) => println!(
                "desktop_spacing={}x{} live={}",
                tw.desktop_spacing_x, tw.desktop_spacing_y, live
            ),
            Err(e) => println!("error: {e}"),
        }
        return;
    }

    let _ = config::ensure_dir();
    let cfg = config::load();

    if args.iter().any(|a| a == "--headless" || a == "--run-seconds") {
        let mut seconds = 8u64;
        if let Some(i) = args.iter().position(|a| a == "--run-seconds" || a == "--seconds") {
            if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                seconds = v.min(120);
            }
        }
        config::init_log(false);
        run_headless(cfg, seconds);
        return;
    }

    // Autostart and explicit background requests only run the tiny resident
    // core (tray, centering, appearance, mouse hook); the egui UI is started
    // on demand, so closing the window really releases its memory.
    if args
        .iter()
        .any(|a| a == "--minimized" || a == "--hidden" || a == "--background")
    {
        run_background(cfg);
        return;
    }

    run_gui(cfg, args);
}

fn run_headless(cfg: Settings, seconds: u64) {
    let shared = state::Shared::new(cfg, true);
    let handle = engine::start(shared.clone(), true);
    let started = Instant::now();
    let mut last_print = Instant::now() - Duration::from_secs(2);
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let snap = shared.snap();
        if last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            println!(
                "[{:>5.1}s] center_active={} status=\"{}\" style={} style_state=\"{}\" taskbars={} legacy=({},{}) fullscreen={} autohide={} err={:?}",
                started.elapsed().as_secs_f32(),
                snap.center_active,
                snap.center_state,
                snap.style_active,
                snap.style_state,
                snap.taskbars.len(),
                snap.legacy.taskbarx_running,
                snap.legacy.tt_running,
                snap.fullscreen,
                snap.autohide,
                snap.error
            );
            for tb in &snap.taskbars {
                println!(
                    "         {} primary={} horiz={} left={} list_left={} width={} span={} items={} off={} target={} active={} status=\"{}\" names={:?}",
                    tb.name, tb.is_primary, tb.horizontal, tb.list_left, tb.list_left, tb.list_width, tb.content_span, tb.item_count, tb.offset_px, tb.target_offset_px, tb.active, tb.status, tb.item_names
                );
            }
        }
        if shared.exit_requested.load(std::sync::atomic::Ordering::SeqCst) || started.elapsed() >= Duration::from_secs(seconds) {
            break;
        }
    }
    engine::request_quit();
    let _ = handle.join();
    let snap = shared.snap();
    println!(
        "FINAL center_active={} state=\"{}\" style={} style_state=\"{}\" bars={} error={:?}",
        snap.center_active,
        snap.center_state,
        snap.style_active,
        snap.style_state,
        snap.taskbars.len(),
        snap.error
    );
    for tb in &snap.taskbars {
        println!("FINAL {} left={} width={} span={} offset={} status=\"{}\"", tb.name, tb.list_left, tb.list_width, tb.content_span, tb.offset_px, tb.status);
    }
    if let Some(p) = std::env::var_os("TB_STUDIO_DUMP_LOG") {
        if let Ok(txt) = std::fs::read_to_string(config::data_dir().join("logs").join("engine.log")) {
            let _ = std::fs::write(p, txt);
        }
    }
}

/// Resident core process: no window, no egui, only the taskbar engine + tray.
fn run_background(cfg: Settings) {
    let _ = config::ensure_dir();
    let Some(_core_mutex) = win::try_single_instance("Local\\TaskbarStudio.Core") else {
        // Another core already owns the taskbar.
        return;
    };
    let shared = state::Shared::new(cfg, false);
    let worker = engine::start(shared.clone(), false);
    let _watcher = engine::start_config_watcher(shared.clone());
    let _ = worker.join();
}

/// On-demand console process.  It holds only the UI; taskbar work stays in the
/// core process.  Closing this window exits this process and releases egui.
fn run_gui(cfg: Settings, args: Vec<String>) {
    win::init_dpi_awareness();
    let _ = config::ensure_dir();

    // One console window at a time; a second launch surfaces the first one.
    let Some(_gui_mutex) = win::try_single_instance("Local\\TaskbarStudio.Gui") else {
        win::show_gui_window();
        return;
    };

    // Make sure the resident core is alive.  If nobody owns the Core mutex,
    // detach a background copy of this executable and give it a head start.
    if let Some(core_probe) = win::try_single_instance("Local\\TaskbarStudio.Core") {
        // The probe is a real mutex handle; release it before the child tries
        // to acquire the same name, otherwise the child sees ERROR_ALREADY_EXISTS
        // and exits immediately.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(core_probe);
        }
        if let Ok(exe) = std::env::current_exe() {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            let _ = std::process::Command::new(exe)
                .arg("--background")
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn();
        }
        for _ in 0..30 {
            if !win::find_core_window().is_null() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    config::init_log(false);
    config::log_line(&format!(
        "[ui] start pid={} args={:?}",
        std::process::id(),
        args
    ));
    let shared = state::Shared::new(cfg.clone(), false);
    let result = app::run(shared, cfg);
    if let Err(e) = &result {
        config::log_line(&format!("[ui] {e}"));
        win::message_box("Taskbar Studio", &format!("界面启动失败：\n{e}"));
    }
    // Only the UI process ends here; the core keeps running in the tray.
    if result.is_err() {
        std::process::exit(1);
    }
}
