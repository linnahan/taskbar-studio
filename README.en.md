# Taskbar Studio

![Taskbar Studio](docs/images/banner.png)

**An all-in-one taskbar utility for the classic Windows 10 taskbar, written in Rust**

[中文](README.md) · v0.1.4 · Rust + egui/eframe · Windows 10 x64 · MIT

> Taskbar Studio combines taskbar centering and appearance, mouse enhancements, system tweaks, a built-in large-icon hook, and desktop icon/spacing controls in one lightweight resident application. It runs as a resident core plus an on-demand GUI, records original values before changing appearance or registry settings, and can restore them.

## Screenshots

![Taskbar Studio — UI mockup](docs/images/overview.png)

> This is a **UI mockup with demo data** showing layout and feature groups. Values shown in the app depend on your system and configuration.

## Features

### Centering and animation

- Screen centering and **smart centering**: smart mode keeps the taskbar buttons centered inside the free area between Start, Search, the notification area and taskbar toolbars.
- Layout options for horizontal/vertical position, multi-monitor setups, offsets and edge margins.
- Animation curves: ease-out, smooth, spring and none.
- Optional pausing while a fullscreen app is active or the taskbar is auto-hidden. The core follows taskbar position and button changes on a 180 ms timer.

### Appearance

- Styles: default, solid, acrylic, blur (mica-like frosted look) and transparent.
- Eight-color palette, custom tint, opacity and corner rounding.
- **Applied on demand**: DWM Accent is written only when enabling/switching style, manually refreshing, when Explorer rebuilds the taskbar, or when legacy-tool conflict state changes — not periodically. The original accent is restored on exit.

### Mouse enhancements

- Middle-click a taskbar button to close its window.
- Mouse wheel behavior: none / switch virtual desktop / adjust volume.
- Double-click or middle-click empty taskbar space: none / show desktop / Task Manager / Start menu / toggle mute.
- Implemented with a low-level mouse hook and a master switch; no hook is installed while disabled.

### System tweaks

- Common taskbar settings: icon combining, search box, Task View, News and Interests, taskbar animations, transparency, clock seconds, thumbnails and more.
- Taskbar icon size: standard (24 px) / small (16 px) / **large (32 px, built-in hook)**.
- Before each option is changed for the first time, its original value is saved to `registry-backup.json`; a snapshot restore returns tweaks to their first-run state.

### Desktop icons and spacing

- Icon size: 32 / 48 / 64 / 96 px via `IFolderView2`.
- Independent horizontal and vertical spacing: horizontal 48–160 px, vertical 96–180 px, with presets and sliders.
- Writes `IconSpacing` / `IconVerticalSpacing` in the registry, sends `LVM_SETICONSPACING` and `LVM_ARRANGE`, clears the `LVS_EX_HIDELABELS` extended style that hides icon labels, then reads the live state back.
- Spacing lives in the registry; the original values before the first edit are stored in `registry-backup.json` and restored with the system-tweak snapshot.

### Presets and legacy tool takeover

- Built-in presets: Minimal Centered / Frosted Glass / Neon Gaming / Productivity Boost.
- Detects TaskbarX and 7+ Taskbar Tweaker auto-start entries, records executable paths, and backs up their startup configuration under `legacy-backup\` in the data directory.
- One-click restore returns auto-start to the legacy tools and relaunches them. Exiting Taskbar Studio restores taskbar position, appearance and hook changes.

### Tray, auto-start and diagnostics

- Tray menu: show main window / pause centering / restore default appearance / quit; left-click opens the UI.
- Logon auto-start is registered under `HKCU\...\Run` with `--minimized`.
- The UI shows live core status; CLI diagnostics include `--icon-status`, `--diagnose`, `--headless` and `--version`.
- Runtime state is published to `runtime.json`; logs (`engine.log`, `hook.log`, and `panic.log` on failure) live in the data directory's `logs\` folder.

## How it works

### Two-process design

Taskbar Studio separates the resident core from the on-demand UI:

- The core is single-instance via mutex `Local\TaskbarStudio.Core`. It creates the hidden host window `TaskbarStudioHost` and runs a 180 ms timer on an STA COM thread for centering, appearance, mouse hook, tray, config hot reload and restore-on-exit. It publishes a runtime snapshot every 500 ms.
- The GUI is single-instance via `Local\TaskbarStudio.Gui`. It reads the core's `runtime.json` when opened. Closing the window releases GUI memory while the core keeps running.
- Core and GUI talk through a hidden window message (`WM_APP_CMD`) and the runtime snapshot. The core checks config changes every 400 ms and applies them live.

### Taskbar centering

- Moves Explorer's `MSTaskListWClass` task-list window with `SetWindowPos`; Explorer is not subclassed.
- Enumerates actual taskbar buttons through `AccessibleObjectFromWindow` + `AccessibleChildren` to compute button span and target position.
- Smart centering computes the center of the available region in `ReBarWindow32`, excluding Start, Search, the notification area and other toolbars.

### Appearance

- Uses `SetWindowCompositionAttribute` to set DWM `AccentPolicy` for solid, acrylic, blur and transparent styles.
- Original accent parameters are captured before the first change and restored on exit, on "restore default appearance", or when handing control back to legacy tools.

### Built-in large-icon hook

- `hook\src\lib.rs` is a self-contained Rust DLL compiled separately with `rustc` to `hook\TaskbarStudioHook.dll`, then embedded into the main executable via `include_bytes!` in `src\hook_client.rs`. The DLL binary is therefore not committed.
- Injection into `explorer.exe` happens only when the Large (32 px) taskbar icon size is selected; standard and small modes never inject.
- On the taskbar UI thread the hook replaces the IAT slot for `MulDiv`, changing `MulDiv(24, dpi, 96)` to return 32 px. Original pointers are kept and restored on disable, exit, or legacy-tool restore. All other calls are forwarded unchanged; no system files are written and no 7+TT settings are modified.
- After enabling/disabling, the core calls `win::trigger_taskbar_relayout()`: it briefly creates and destroys a transparent top-level window (~120×40, `WS_EX_APPWINDOW`, about 0.4 s, without stealing focus) so Explorer recomputes taskbar layout.
- The core re-injects after an Explorer restart. If the core is killed, an owner-watchdog thread inside the DLL restores the IAT slots. Normal `--quit-core` disables the hook and restores first.
- The DLL is self-developed and unsigned; some security software may warn. It is only used by the large-icon mode.

### Desktop icons and labels

- Icon size is set via `IFolderView2`; spacing is written as registry twips (`-round(px * 1440 / 96)`) and applied immediately with `LVM_SETICONSPACING` / `LVM_ARRANGE`.
- If the desktop list carries `LVS_EX_HIDELABELS (0x20000)`, that bit is cleared after applying size/spacing and `labels_hidden` is read back, preventing missing icon labels.
- Targets only the classic Windows 10 `SysListView32` desktop.

### Data and configuration

- Data directory: `%APPDATA%\Taskbar Studio\`
  - `config.json`: centering, appearance, mouse and preset settings; a `.bak` copy is kept before rewriting.
  - `runtime.json`: live snapshot published by the core.
  - `registry-backup.json`: original tweak registry values and original desktop spacing values.
  - `logs\`: `engine.log`, `hook.log`, `panic.log`.
  - `legacy-backup\`: captured auto-start entries and paths for TaskbarX / 7+ Taskbar Tweaker takeover.
- Desktop icon spacing is not stored in `config.json`; it lives in the registry and its original values in `registry-backup.json`.

## Command line

```text
TaskbarStudio.exe                             Start core + GUI
TaskbarStudio.exe --gui                       Start/show GUI only
TaskbarStudio.exe --background                Start resident core only (same as --minimized / --hidden)
TaskbarStudio.exe --quit-core                 Restore taskbar, disable hook and quit core (same as --quit)
TaskbarStudio.exe --version                   Show version
TaskbarStudio.exe --headless --seconds 8      Run without UI for the given seconds (same as --run-seconds)
TaskbarStudio.exe --diagnose                  Print diagnostics
TaskbarStudio.exe --icon-status               Desktop icon size/spacing/labels, taskbar size, hook and legacy status
TaskbarStudio.exe --set-taskbar-icon-size standard|small|large
TaskbarStudio.exe --set-large-icons on|off
TaskbarStudio.exe --set-desktop-icon-size 32|48|64|96
TaskbarStudio.exe --set-spacing 88 [100]      Horizontal 48–160 px; vertical optional (keeps current)
TaskbarStudio.exe --legacy-status             Show legacy-tool takeover state
TaskbarStudio.exe --takeover-legacy           Take over legacy auto-start and back it up
TaskbarStudio.exe --restore-legacy            Return auto-start to legacy tools and quit core
```

## Requirements

- Windows 10 x64 with the classic taskbar (validated on 22H2 / 19045, 96 DPI, single monitor).
- On Windows 11 the GUI opens, but core features do not apply to the Windows 11 taskbar.
- Running a compiled build requires no Rust installation; building requires Rust stable with the Windows x64 MSVC toolchain.

## Building

### 1. Build and embed the hook DLL

After changing `hook\src\lib.rs`, compile the hook into the `hook\TaskbarStudioHook.dll` expected by the main program:

```powershell
rustc --edition 2021 --crate-type cdylib -O hook\src\lib.rs -o hook\TaskbarStudioHook.dll
```

The hook is a single-file Rust library with no Cargo dependencies, linking only system libraries. `hook\TaskbarStudioHook.dll` is ignored by Git; `src\hook_client.rs` embeds it at compile time with `include_bytes!("../hook/TaskbarStudioHook.dll")`.

### 2. Build the main application

```powershell
cargo build --release --offline
```

- Output: `target\release\taskbar-studio.exe`.
- Dependencies (`Cargo.toml`): `eframe 0.31.1` (glow + default_fonts), `serde` / `serde_json`, `windows 0.61` (shell COM interfaces), `windows-sys 0.59.0` (DWM, GDI, registry, accessibility, input and window messages), and build-time `winresource 0.1.34`.
- Release profile: `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`, `panic = "abort"`.
- `cargo build --release --offline` expects the required crates to be present in the local Cargo cache. On a fresh machine, drop `--offline` so Cargo can fetch them.
- The development injector `hook\src\inject.rs` can be compiled separately to `hook\inject.exe` for testing; it is not part of the runtime payload and its binary is not committed.

`build.rs` embeds only the icon and version metadata (ProductName, FileDescription, CompanyName, OriginalFilename). It deliberately skips `winresource` manifest embedding because that produced an invalid side-by-side configuration on some toolchains.

## Repository layout

```text
src/
  main.rs        entry point, single-instance core/GUI, CLI, spawning the child process
  app.rs         egui UI (overview, centering & appearance, mouse, tweaks, presets, diagnostics)
  engine.rs      resident core: STA COM, hidden host window, 180 ms timer, centering, appearance,
                 mouse hook, tray, hot reload, unified exit restore
  msaa.rs        hand-written IAccessible calls for taskbar button names/positions
  desktop.rs     desktop icon size, horizontal/vertical spacing, IFolderView2, LVM_* messages,
                 clearing LVS_EX_HIDELABELS
  hook_client.rs embedded hook DLL extraction, injection, commands, status polling, relayout
  win.rs         Win32 wrappers and trigger_taskbar_relayout()
  tweaks.rs      system tweaks, registry snapshots/restore, Explorer restart, legacy takeover,
                 auto-start, large-icon switch
  config.rs      settings structs, presets, JSON backup, logging, panic log
  state.rs       atomic state snapshot, RuntimeSnapshot, runtime.json
  theme.rs       colors and widgets
hook/
  src/lib.rs     injected DLL (Rust: MulDiv IAT hook, SHCN notifications, owner watchdog, logging)
  src/inject.rs  developer test injector
assets/          application icons and icon resources
build.rs         embeds icon and metadata
docs/images/     README artwork
Cargo.toml / Cargo.lock
THIRD-PARTY-NOTICES.txt / GPL-3.0.txt / LICENSE
```

> Note: hook extraction and injection live in `src\hook_client.rs`; there is no `src\hook.rs` (an older README mentioned one). `hook\TaskbarStudioHook.dll` and `hook\inject.exe` are build artifacts and are not stored in the repository.

## Known limitations

- Supports the classic Windows 10 taskbar only. Validated on Windows 10 22H2 (19045) at 96 DPI on a single monitor; multi-monitor, portrait, high-DPI and auto-arranged desktop layouts are not fully validated.
- Large icons are fixed at 32 px; 36–64 px is not exposed. Taskbar height stays at 40 px. The injected DLL is unsigned and may trigger security software warnings.
- Middle-click close matches taskbar buttons to windows by title; with grouped buttons or UWP apps it may close only the current foreground window. Deeper 7+TT features such as notification-area handling, jump lists and drag reordering are not implemented.
- Desktop spacing targets only the classic Windows 10 `SysListView32` desktop and has no effect on other shells.
- Legacy takeover only manages auto-start and backups; TaskbarX / 7+ Taskbar Tweaker directories and settings are not deleted or edited.
- The repository ships no installer, code signing or auto-updater. Release packages and guides, when available, are published under GitHub Releases.

## License and third-party notices

- **This project's code** is licensed under the [MIT License](LICENSE), Copyright (c) 2026 linnahan.
- Third-party components, references and license details are documented in [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt):
  - **TaskbarX** (Chris Andriessen, MIT) — design reference for centering and appearance: <https://github.com/ChrisAnd1998/TaskbarX>.
  - **7+ Taskbar Tweaker** (Michael Maltsev / Ramen Software, GPLv3) — v0.1.3 used the original 7+TT 5.15.4 as a separate large-icon helper; **v0.1.4 no longer bundles or runs that binary** and uses this project's own Rust hook (`hook\src\lib.rs`). The hook's behavior and constants were informed by the public 7+TT source. `GPL-3.0.txt` and `THIRD-PARTY-NOTICES.txt` are kept for reference and compliance notes; review applicable third-party obligations before redistributing: <https://rammichael.com/7-taskbar-tweaker>, <https://github.com/7-Taskbar-Tweaker/7-Taskbar>.
  - **Windhawk** mods Force Desktop Icon Spacing / Taskbar Size Studio were studied for ideas only; none of their code is used.
  - Rust dependencies (eframe/egui, serde, windows/windows-sys, winresource, etc.) are used under their respective licenses (mostly MIT / Apache-2.0).
- This is an independent project and is not affiliated with or endorsed by TaskbarX, Ramen Software or Windhawk.
