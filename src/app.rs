//! The desktop console for Taskbar Studio, built with eframe/egui.
//!
//! The UI is an on-demand viewer process: it edits a `Settings` copy, persists
//! it to disk (the resident core watches the file), and reads the runtime
//! snapshot that the core publishes to `runtime.json`.

use crate::config::{
    self, AnimationKind, CenterMode, EmptyAction, ItemAction, Preset, Settings, StyleKind,
    WheelAction,
};
use crate::engine;
use crate::state::{self, RuntimeSnapshot, Shared};
use crate::theme::{self, alpha, bold_font, norm_font, BtnKind};
use crate::tweaks::{self, Tweaks};
use crate::win;
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Layout, Margin, RichText,
    Sense, Stroke, Ui, Vec2,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Center,
    Appearance,
    Mouse,
    System,
    About,
}

const NAV: [(Page, &str, &str, &str); 6] = [
    (Page::Overview, "◈", "概览", "状态总览与一键预设"),
    (Page::Center, "↔", "居中", "TaskbarX 能力再升级"),
    (Page::Appearance, "◐", "外观", "Win10 任务栏材质工坊"),
    (Page::Mouse, "◎", "鼠标", "Tweaker 式交互增强"),
    (Page::System, "⚙", "系统微调", "经典任务栏与资源管理器"),
    (Page::About, "ⓘ", "关于与迁移", "旧工具接管、恢复与数据"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modal {
    Takeover,
    Restore,
    RestartExplorer,
    ResetRegistry,
}

#[derive(Clone, Copy)]
enum ToastKind {
    Ok,
    Info,
    Warn,
    Err,
}

impl ToastKind {
    fn color(self) -> Color32 {
        match self {
            ToastKind::Ok => theme::OK,
            ToastKind::Info => theme::ACCENT_BRIGHT,
            ToastKind::Warn => theme::WARN,
            ToastKind::Err => theme::DANGER,
        }
    }
}

struct Toast {
    text: String,
    kind: ToastKind,
    born: Instant,
}

#[derive(Default)]
struct Intents {
    takeover: bool,
    restore: bool,
    restart_explorer: bool,
    reset_registry: bool,
    refresh: bool,
    reload_tweaks: bool,
    hide: bool,
    quit: bool,
    open_data_dir: bool,
    toast: Option<(String, ToastKind)>,
}

pub struct App {
    shared: Arc<Shared>,
    cfg: Settings,
    tweaks: Tweaks,
    snap: RuntimeSnapshot,
    page: Page,
    modal: Option<Modal>,
    toast: Option<Toast>,
    close_after: bool,
    last_auto_start: bool,
    last_snap: Instant,
}

/// Launch the desktop console window. The resident core is a separate process;
/// closing this window ends the UI without stopping the tray core.
pub fn run(shared: Arc<Shared>, cfg: Settings) -> Result<(), String> {
    let mut cfg0 = cfg;
    // The registry is the source of truth for the autostart checkbox.
    let actual_auto = tweaks::autostart_enabled();
    if cfg0.auto_start != actual_auto {
        cfg0.auto_start = actual_auto;
        if let Ok(mut g) = shared.cfg.lock() {
            *g = cfg0.clone();
        }
        let _ = config::save(&cfg0);
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Taskbar Studio")
            .with_app_id("TaskbarStudio")
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([980.0, 660.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        centered: true,
        ..Default::default()
    };
    let app_shared = shared.clone();
    eframe::run_native(
        "Taskbar Studio",
        options,
        Box::new(move |cc| {
            theme::setup(&cc.egui_ctx);
            Ok(Box::new(App::new(app_shared, cfg0)))
        }),
    )
    .map_err(|e| format!("窗口初始化失败：{e}"))
}

impl App {
    fn new(shared: Arc<Shared>, cfg: Settings) -> Self {
        let snap = state::read_runtime()
            .map(|r| r.snap)
            .unwrap_or_else(|| shared.snap());
        let mut cfg = cfg;
        let auto = tweaks::autostart_enabled();
        cfg.auto_start = auto;
        if let Ok(mut g) = shared.cfg.lock() {
            *g = cfg.clone();
        }
        Self {
            shared,
            cfg,
            tweaks: Tweaks::read(),
            snap,
            page: Page::Overview,
            modal: None,
            toast: None,
            close_after: false,
            last_auto_start: auto,
            last_snap: Instant::now() - Duration::from_secs(2),
        }
    }

    fn show_toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            born: Instant::now(),
        });
    }

    /// Persist UI changes and notify the engine worker.
    fn commit(&mut self) {
        if self.cfg.auto_start != self.last_auto_start {
            match tweaks::set_autostart(self.cfg.auto_start) {
                Ok(()) => self.last_auto_start = self.cfg.auto_start,
                Err(e) => {
                    self.cfg.auto_start = self.last_auto_start;
                    self.show_toast(format!("设置开机自启失败：{e}"), ToastKind::Err);
                }
            }
        }
        if let Ok(mut g) = self.shared.cfg.lock() {
            *g = self.cfg.clone();
        }
        if let Err(e) = config::save(&self.cfg) {
            self.show_toast(format!("保存配置失败：{e}"), ToastKind::Err);
        }
        self.shared.bump();
    }

    fn apply_tweak_diff(&mut self, before: &Tweaks) {
        let changed = self.tweaks.clone();
        let mut res: Result<(), String> = Ok(());
        let mut desktop_live: Option<bool> = None;
        let mut spacing_live: Option<bool> = None;
        if changed.glom != before.glom {
            res = self.tweaks.set_glom(changed.glom);
        }
        if res.is_ok() && changed.small_icons != before.small_icons {
            res = self.tweaks.set_small_icons(changed.small_icons);
        }
        if res.is_ok() && changed.task_view != before.task_view {
            res = self.tweaks.set_task_view(changed.task_view);
        }
        if res.is_ok() && changed.search_mode != before.search_mode {
            res = self.tweaks.set_search_mode(changed.search_mode);
        }
        if res.is_ok() && changed.news != before.news {
            res = self.tweaks.set_news(changed.news);
        }
        if res.is_ok() && changed.animations != before.animations {
            res = self.tweaks.set_animations(changed.animations);
        }
        if res.is_ok() && changed.transparency != before.transparency {
            res = self.tweaks.set_transparency(changed.transparency);
        }
        if res.is_ok() && changed.clock_seconds != before.clock_seconds {
            res = self.tweaks.set_clock_seconds(changed.clock_seconds);
        }
        if res.is_ok() && changed.no_thumbnails != before.no_thumbnails {
            res = self.tweaks.set_no_thumbnails(changed.no_thumbnails);
        }
        if res.is_ok() && changed.desktop_icon_size != before.desktop_icon_size {
            match self.tweaks.set_desktop_icon_size(changed.desktop_icon_size) {
                Ok(live) => desktop_live = Some(live),
                Err(e) => res = Err(e),
            }
        }
        if res.is_ok()
            && (changed.desktop_spacing_x != before.desktop_spacing_x
                || changed.desktop_spacing_y != before.desktop_spacing_y)
        {
            match self
                .tweaks
                .set_desktop_spacing(changed.desktop_spacing_x, changed.desktop_spacing_y)
            {
                Ok(live) => spacing_live = Some(live),
                Err(e) => res = Err(e),
            }
        }
        if res.is_ok() && changed.taskbar_large_icons != before.taskbar_large_icons {
            res = self.tweaks.set_taskbar_large_icons(changed.taskbar_large_icons);
        }
        match res {
            Ok(()) => {
                if let Some(true) = desktop_live {
                    self.show_toast(
                        format!("桌面图标已调整为 {} px，立即生效", changed.desktop_icon_size),
                        ToastKind::Ok,
                    );
                } else if let Some(false) = desktop_live {
                    self.show_toast(
                        format!(
                            "已保存桌面图标大小 {} px；请点「重启资源管理器」使其生效",
                            changed.desktop_icon_size
                        ),
                        ToastKind::Warn,
                    );
                } else if let Some(true) = spacing_live {
                    self.show_toast(
                        format!(
                            "桌面图标间距已调整为横向 {} / 纵向 {} px，立即生效",
                            changed.desktop_spacing_x, changed.desktop_spacing_y
                        ),
                        ToastKind::Ok,
                    );
                } else if let Some(false) = spacing_live {
                    self.show_toast(
                        format!(
                            "已保存桌面图标间距 {}×{} px；请点「重启资源管理器」使其生效",
                            changed.desktop_spacing_x, changed.desktop_spacing_y
                        ),
                        ToastKind::Warn,
                    );
                } else if changed.taskbar_large_icons && !before.taskbar_large_icons {
                    self.show_toast(
                        "已开启任务栏大图标（32 px）；内置 Hook 正在接入，约 1 秒内生效",
                        ToastKind::Ok,
                    );
                } else if changed.small_icons != before.small_icons {
                    self.show_toast(
                        "已切换任务栏图标大小；若任务栏没有立即变化，请点「重启资源管理器」",
                        ToastKind::Ok,
                    );
                } else if !changed.taskbar_large_icons && before.taskbar_large_icons {
                    self.show_toast(
                        "已恢复标准任务栏图标（24 px）",
                        ToastKind::Ok,
                    );
                } else {
                    self.show_toast(
                        "已写入系统设置；若未立即生效，请点「重启资源管理器」",
                        ToastKind::Ok,
                    );
                }
            }
            Err(e) => {
                self.tweaks = Tweaks::read();
                self.show_toast(format!("应用失败：{e}"), ToastKind::Err);
            }
        }
    }

    fn execute_modal(&mut self, modal: Modal) {
        match modal {
            Modal::Takeover => {
                let rep = tweaks::takeover_legacy();
                if rep.errors.is_empty() {
                    let mut parts: Vec<String> = Vec::new();
                    if !rep.killed.is_empty() {
                        parts.push(format!("已停止 {}", rep.killed.join("、")));
                    }
                    if rep.removed_startup_lnk || rep.removed_run_value {
                        parts.push("已移除旧开机自启".into());
                    }
                    if parts.is_empty() {
                        parts.push("旧工具已接管".into());
                    }
                    let msg = format!("{}；原配置已备份，可随时恢复。", parts.join("，"));
                    config::log_line(&format!("[ui] takeover: {msg}"));
                    self.show_toast(msg, ToastKind::Ok);
                } else {
                    self.show_toast(
                        format!("接管完成，但有部分操作未成功：{}", rep.errors.join("；")),
                        ToastKind::Warn,
                    );
                }
                self.last_snap = Instant::now() - Duration::from_secs(2);
                if let Some(rt) = state::read_runtime() {
                    self.snap = rt.snap;
                }
            }
            Modal::Restore => {
                let rep = tweaks::restore_legacy();
                if rep.errors.is_empty() {
                    let mut parts: Vec<String> = Vec::new();
                    if rep.restored_startup_lnk {
                        parts.push("已还原 TaskbarX 开机自启".into());
                    }
                    if rep.restored_run_value {
                        parts.push("已还原 7+ Taskbar Tweaker 开机自启".into());
                    }
                    if !rep.restarted.is_empty() {
                        parts.push(format!("已尝试启动 {}", rep.restarted.join("、")));
                    }
                    config::log_line(&format!("[ui] restore legacy: {}", parts.join("，")));
                    // Our own autostart entry was removed by restore_legacy.
                    self.cfg.auto_start = tweaks::autostart_enabled();
                    self.last_auto_start = self.cfg.auto_start;
                    self.commit();
                    // Hand the taskbar back and exit; worker restores our visual changes.
                    engine::request_quit();
                    self.close_after = true;
                } else {
                    self.show_toast(
                        format!("恢复未完全成功：{}", rep.errors.join("；")),
                        ToastKind::Err,
                    );
                }
            }
            Modal::RestartExplorer => {
                let ok = tweaks::restart_explorer();
                if ok {
                    self.show_toast("资源管理器已重启，任务栏已重新接管", ToastKind::Ok);
                } else {
                    self.show_toast("资源管理器重启超时，请手动确认桌面状态", ToastKind::Err);
                }
                self.last_snap = Instant::now() - Duration::from_secs(2);
            }
            Modal::ResetRegistry => {
                match tweaks::restore_registry_backup() {
                    Ok(0) => self.show_toast("没有需要恢复的注册表快照", ToastKind::Info),
                    Ok(n) => {
                        let ok = tweaks::restart_explorer();
                        self.tweaks = Tweaks::read();
                        self.last_snap = Instant::now() - Duration::from_secs(2);
                        if ok {
                            self.show_toast(
                                format!("已还原 {n} 个注册表项，并重启了资源管理器"),
                                ToastKind::Ok,
                            );
                        } else {
                            self.show_toast(
                                format!("已还原 {n} 个注册表项；请手动重启资源管理器"),
                                ToastKind::Warn,
                            );
                        }
                    }
                    Err(e) => self.show_toast(format!("恢复失败：{e}"), ToastKind::Err),
                }
            }
        }
    }

    fn draw_modal(&mut self, ctx: &egui::Context) -> Option<Modal> {
        let current = self.modal?;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.modal = None;
            return None;
        }
        let (title_text, body, confirm_label, danger) = match current {
            Modal::Takeover => (
                "接管旧任务栏工具？",
                "将停止 TaskbarX 与 7+ Taskbar Tweaker，并移除它们的开机自启，由 Taskbar Studio 统一接管居中、外观和鼠标增强。\n\n原启动项与配置会自动备份到数据目录的 legacy-backup 文件夹；之后可随时在「关于与迁移」中一键恢复。",
                "确认接管",
                false,
            ),
            Modal::Restore => (
                "恢复旧工具并退出？",
                "将把开机自启还原给 TaskbarX / 7+ Taskbar Tweaker，尝试立即启动它们，同时移除 Taskbar Studio 的开机自启并退出。\n\n本程序当前的居中与外观设置会失效，任务栏交还给旧工具。",
                "确认恢复并退出",
                true,
            ),
            Modal::RestartExplorer => (
                "重启资源管理器？",
                "将短暂关闭所有资源管理器窗口和任务栏（约 1–3 秒），随后自动恢复，并重新接管任务栏。\n\n未保存的文件不受影响，但正在进行的文件复制窗口可能会暂停或关闭。",
                "立即重启",
                false,
            ),
            Modal::ResetRegistry => (
                "恢复注册表初始快照？",
                "会把任务栏相关的注册表项还原到首次修改前的状态，随后自动重启资源管理器使改动生效。\n\n此操作只影响系统微调，不会改动 Taskbar Studio 的居中、外观与鼠标设置。",
                "确认恢复",
                true,
            ),
        };
        let mut clicked: Option<bool> = None;

        // Dim everything underneath; this layer is created before the modal
        // window, so the dialog paints on top of it.
        egui::Area::new(egui::Id::new("modal_dim"))
            .order(egui::Order::Middle)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(ctx.screen_rect().size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(4, 6, 14, 165));
            });

        egui::Window::new("taskbar_studio_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, -8.0])
            .default_width(480.0)
            .min_width(480.0)
            .max_width(480.0)
            .frame(
                Frame::NONE
                    .fill(theme::CARD)
                    .stroke(Stroke::new(1.0, theme::BORDER))
                    .corner_radius(18.0)
                    .inner_margin(Margin::symmetric(26, 22))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 18],
                        blur: 44,
                        spread: 0,
                        color: Color32::from_black_alpha(190),
                    }),
            )
            .show(ctx, |ui| {
                ui.set_width(428.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                    let c = if danger { theme::DANGER } else { theme::ACCENT_BRIGHT };
                    ui.painter().circle_filled(r.center(), 16.0, alpha(c, 30));
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        if danger { "!" } else { "?" },
                        bold_font(16.0),
                        c,
                    );
                    ui.add_space(2.0);
                    theme::title(ui, title_text, 18.0, theme::TEXT);
                });
                ui.add_space(12.0);
                ui.label(
                    RichText::new(body)
                        .font(norm_font(12.5))
                        .color(theme::MUTED),
                );
                ui.add_space(20.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let kind = if danger { BtnKind::Danger } else { BtnKind::Primary };
                    if theme::button(ui, confirm_label, kind).clicked() {
                        clicked = Some(true);
                    }
                    ui.add_space(4.0);
                    if theme::button(ui, "取消", BtnKind::Secondary).clicked() {
                        clicked = Some(false);
                    }
                });
            });

        match clicked {
            Some(true) => {
                self.modal = None;
                Some(current)
            }
            Some(false) => {
                self.modal = None;
                None
            }
            None => None,
        }
    }

    fn draw_toast(&self, ctx: &egui::Context) {
        let Some(t) = &self.toast else { return };
        if t.born.elapsed() > Duration::from_millis(4200) {
            return;
        }
        let c = t.kind.color();
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-22.0, -20.0])
            .show(ctx, |ui| {
                Frame::NONE
                    .fill(Color32::from_rgb(24, 29, 52))
                    .stroke(Stroke::new(1.0, alpha(c, 140)))
                    .corner_radius(12.0)
                    .inner_margin(Margin::symmetric(14, 10))
                    .shadow(egui::epaint::Shadow {
                        offset: [0, 8],
                        blur: 22,
                        spread: 0,
                        color: Color32::from_black_alpha(150),
                    })
                    .show(ui, |ui| {
                        ui.set_max_width(470.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            theme::dot(ui, c, 8.0);
                            ui.label(
                                RichText::new(&t.text)
                                    .font(norm_font(12.5))
                                    .color(theme::TEXT),
                            );
                        });
                    });
            });
    }

    fn handle_intents(&mut self, ctx: &egui::Context, intents: Intents) {
        if let Some((msg, kind)) = intents.toast {
            self.show_toast(msg, kind);
        }
        if intents.reload_tweaks {
            self.tweaks = Tweaks::read();
            self.show_toast("已从系统重新读取任务栏选项", ToastKind::Info);
        }
        if intents.refresh {
            engine::request_refresh();
            self.last_snap = Instant::now() - Duration::from_secs(2);
            self.show_toast("已请求后台核心重新检测任务栏", ToastKind::Info);
        }
        if intents.open_data_dir {
            let p = config::data_dir();
            let _ = win::spawn_detached("explorer.exe", &[&p.to_string_lossy()]);
        }
        if intents.hide {
            // Closing the console ends this UI process; the tray core stays.
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if intents.quit {
            engine::request_quit();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if intents.takeover {
            self.modal = Some(Modal::Takeover);
        }
        if intents.restore {
            self.modal = Some(Modal::Restore);
        }
        if intents.restart_explorer {
            self.modal = Some(Modal::RestartExplorer);
        }
        if intents.reset_registry {
            self.modal = Some(Modal::ResetRegistry);
        }
    }

    // ------------------------------------------------------------------
    // frame
    // ------------------------------------------------------------------

    fn draw_sidebar(&mut self, ctx: &egui::Context, intents: &mut Intents) {
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(220.0)
            .frame(
                Frame::NONE
                    .fill(theme::SIDEBAR)
                    .inner_margin(Margin {
                        left: 16,
                        right: 16,
                        top: 20,
                        bottom: 16,
                    }),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                // brand
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    theme::brand_logo(ui, 40.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        theme::title(ui, "Taskbar Studio", 16.0, theme::TEXT);
                        theme::txt(ui, "任务栏工坊 · 桌面控制台", 10.0, theme::MUTED);
                    });
                });
                ui.add_space(18.0);
                theme::txt(ui, "工作台  /  WORKSPACE", 10.0, theme::DIM);
                ui.add_space(2.0);
                for (page, glyph, label, desc) in NAV {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 45.0),
                        Sense::click(),
                    );
                    let active = self.page == page;
                    let p = ui.painter();
                    if active {
                        p.rect_filled(rect, 12.0, alpha(theme::ACCENT, 34));
                        p.rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(rect.left() + 2.0, rect.center().y - 9.0),
                                Vec2::new(3.0, 18.0),
                            ),
                            1.5,
                            theme::ACCENT_BRIGHT,
                        );
                    } else if resp.hovered() {
                        p.rect_filled(rect, 12.0, Color32::from_rgba_unmultiplied(255, 255, 255, 9));
                    }
                    p.text(
                        egui::pos2(rect.left() + 21.0, rect.center().y - 1.0),
                        Align2::CENTER_CENTER,
                        glyph,
                        norm_font(15.0),
                        if active { Color32::WHITE } else { theme::MUTED },
                    );
                    p.text(
                        egui::pos2(rect.left() + 42.0, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        label,
                        if active {
                            bold_font(13.5)
                        } else {
                            norm_font(13.5)
                        },
                        if active { Color32::WHITE } else { theme::TEXT },
                    );
                    p.text(
                        egui::pos2(rect.left() + 42.0, rect.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        desc,
                        norm_font(9.5),
                        if active {
                            theme::ACCENT_BRIGHT
                        } else {
                            theme::DIM
                        },
                    );
                    if resp.hovered() {
                        ctx.set_cursor_icon(CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.page = page;
                    }
                    ui.add_space(1.0);
                }

                // bottom status block, pinned to the bottom when there is room
                let remaining = ui.available_height();
                let reserve = 215.0;
                if remaining > reserve {
                    ui.add_space(remaining - reserve);
                }
                let snap = &self.snap;
                let legacy_conflict = snap.legacy.any_running();
                let (dot_c, head, sub) = if legacy_conflict {
                    (theme::WARN, "旧工具占用中", "请先到「关于与迁移」一键接管")
                } else if !snap.engine_ready {
                    (theme::WARN, "引擎启动中", "正在连接任务栏…")
                } else if snap.error.is_some() {
                    (theme::DANGER, "引擎需要关注", "请查看「居中」页诊断信息")
                } else if snap.center_active {
                    (theme::OK, "引擎运行中", "任务栏居中已生效")
                } else if !self.cfg.center_enabled {
                    (theme::MUTED, "居中已暂停", "可随时重新开启")
                } else {
                    (theme::ACCENT_BRIGHT, "引擎待命", "等待任务栏就绪")
                };
                Frame::NONE
                    .fill(Color32::from_rgb(17, 21, 38))
                    .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                    .corner_radius(13.0)
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 7.0;
                            theme::dot(ui, dot_c, 7.0);
                            theme::title(ui, head, 12.5, theme::TEXT);
                        });
                        ui.add_space(1.0);
                        ui.label(
                            RichText::new(sub)
                                .font(norm_font(10.0))
                                .color(theme::MUTED),
                        );
                    });
                ui.add_space(9.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("快速居中")
                            .font(norm_font(11.5))
                            .color(theme::MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        theme::toggle(ui, &mut self.cfg.center_enabled, "nav_center_toggle");
                    });
                });
                ui.add_space(2.0);
                let w = ui.available_width();
                if wide_button(ui, "关闭界面（托盘常驻）", w).clicked() {
                    intents.hide = true;
                }
                ui.add_space(2.0);
                if wide_button(ui, "退出程序", w).clicked() {
                    intents.quit = true;
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    theme::dot(ui, theme::OK, 5.0);
                theme::txt(
                    ui,
                    &format!("v{} · 核心常驻 · 界面按需", env!("CARGO_PKG_VERSION")),
                    9.5,
                    theme::DIM,
                );
                });
            });
    }

    fn draw_central(&mut self, ctx: &egui::Context, intents: &mut Intents) {
        egui::CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(theme::BG)
                    .inner_margin(Margin {
                        left: 26,
                        right: 24,
                        top: 18,
                        bottom: 14,
                    }),
            )
            .show(ctx, |ui| {
                let area = ui.max_rect();
                theme::soft_glow(
                    ui,
                    egui::pos2(area.right() - 60.0, area.top() + 30.0),
                    220.0,
                    theme::ACCENT,
                );
                theme::soft_glow(
                    ui,
                    egui::pos2(area.left() + 120.0, area.bottom() - 20.0),
                    220.0,
                    theme::VIOLET,
                );
                match self.page {
                    Page::Overview => self.page_overview(ui, intents),
                    Page::Center => self.page_center(ui, intents),
                    Page::Appearance => self.page_appearance(ui, intents),
                    Page::Mouse => self.page_mouse(ui, intents),
                    Page::System => self.page_system(ui, intents),
                    Page::About => self.page_about(ui, intents),
                }
            });
    }

    fn page_header(&self, ui: &mut Ui) {
        let (title_text, sub) = match self.page {
            Page::Overview => (
                "概览",
                "把 TaskbarX 的灵动居中与 7+ Taskbar Tweaker 的顺手交互，收进一个更懂你的现代面板。",
            ),
            Page::Center => (
                "居中",
                "把任务栏按钮整体放到顺眼的位置：平滑过渡、多屏支持、全屏与自动隐藏时智能让位。",
            ),
            Page::Appearance => (
                "外观",
                "为 Windows 10 任务栏换上透明、模糊、亚克力或纯色材质，实时预览，一键还原。",
            ),
            Page::Mouse => (
                "鼠标增强",
                "把 7+ Taskbar Tweaker 最常用的鼠标手势，带进一个更直观的界面里。",
            ),
            Page::System => (
                "系统微调",
                "覆盖 7+ Taskbar Tweaker 常见的任务栏行为选项；每项修改前自动留快照，可一键恢复。",
            ),
            Page::About => (
                "关于与迁移",
                "版本信息、旧工具一键接管与恢复、数据目录和注册表快照。",
            ),
        };
        // Draw the title and chips in two independent layouts over the same
        // row rect. Nesting a right-to-left layout inside `ui.horizontal`
        // caused the chips to drift past the right edge at some DPI scales.
        let row_w = ui.available_width();
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, 34.0), Sense::hover());
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(row_rect)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                theme::title(ui, title_text, 23.0, theme::TEXT);
            },
        );
        // Paint the chips directly so their right edge is exactly the content
        // edge. Frame-based widgets in a right-to-left child can drift past
        // the row rect on high-DPI displays.
        let (c, label) = if self.snap.legacy.any_running() {
            (theme::WARN, "旧工具占用中")
        } else if self.snap.engine_ready {
            (theme::OK, "引擎运行中")
        } else {
            (theme::WARN, "引擎连接中")
        };
        let chips = [
            (label, c, alpha(c, 26)),
            ("改动即时生效", theme::ACCENT_BRIGHT, alpha(theme::ACCENT, 30)),
        ];
        let mut cursor_x = row_rect.right();
        for (chip_label, fg, bg) in chips {
            let text_w = ui.fonts(|f| {
                f.layout_no_wrap(chip_label.to_owned(), norm_font(11.5), fg)
                    .size()
                    .x
            });
            let w = 11.0 * 2.0 + 6.0 + 6.0 + text_w;
            let h = 27.0;
            let rect = egui::Rect::from_min_size(
                egui::pos2(cursor_x - w, row_rect.center().y - h * 0.5),
                egui::vec2(w, h),
            );
            let p = ui.painter();
            p.rect_filled(rect, CornerRadius::same(14), bg);
            p.circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 3.0, fg);
            p.text(
                egui::pos2(rect.left() + 23.0, rect.center().y),
                Align2::LEFT_CENTER,
                chip_label,
                norm_font(11.5),
                fg,
            );
            cursor_x = rect.left() - 8.0;
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(sub)
                .font(norm_font(12.0))
                .color(theme::MUTED),
        );
        ui.add_space(14.0);
    }

    fn page_overview(&mut self, ui: &mut Ui, intents: &mut Intents) {
        let snap = self.snap.clone();
        egui::ScrollArea::vertical()
            .id_salt("scroll_overview")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                if snap.legacy.any() || snap.legacy.any_running() {
                    legacy_banner(ui, &snap, intents);
                    ui.add_space(10.0);
                }
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(294.0);
                            ui.spacing_mut().item_spacing.y = 7.0;
                            ui.horizontal(|ui| {
                                theme::pill(
                                    ui,
                                    "●  全新桌面控制台",
                                    theme::ACCENT_BRIGHT,
                                    alpha(theme::ACCENT, 30),
                                );
                            });
                            ui.add_space(2.0);
                            theme::title(ui, "让任务栏，只属于你", 25.0, theme::TEXT);
                            ui.add_space(1.0);
                            ui.label(
                                RichText::new(
                                    "居中、外观、鼠标手势与系统调校合而为一。\n所有改动即时生效、自动保存，退出即可还原。",
                                )
                                .font(norm_font(12.0))
                                .color(theme::MUTED),
                            );
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                theme::pill(
                                    ui,
                                    "智能居中",
                                    theme::ACCENT_BRIGHT,
                                    alpha(theme::ACCENT, 24),
                                );
                                theme::pill(
                                    ui,
                                    "亚克力材质",
                                    theme::CYAN,
                                    alpha(theme::CYAN, 24),
                                );
                                theme::pill(
                                    ui,
                                    "鼠标增强",
                                    theme::OK,
                                    alpha(theme::OK, 24),
                                );
                            });
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                if theme::button(ui, "定制居中", BtnKind::Primary).clicked() {
                                    self.page = Page::Center;
                                }
                                ui.add_space(2.0);
                                if theme::button(ui, "打开外观工坊", BtnKind::Secondary).clicked() {
                                    self.page = Page::Appearance;
                                }
                            });
                        });
                        ui.add_space(16.0);
                        ui.vertical(|ui| {
                            desktop_preview(ui, &self.cfg, 404.0, 198.0);
                        });
                    });
                });
                ui.add_space(12.0);

                // three status tiles
                let item_count: usize = snap.taskbars.iter().map(|t| t.item_count).sum();
                let center_value = if snap.center_active {
                    "已居中"
                } else if !self.cfg.center_enabled {
                    "已暂停"
                } else if snap.taskbars.is_empty() {
                    "等待中"
                } else {
                    "待命"
                };
                let center_detail = if snap.taskbars.is_empty() {
                    "等待任务栏就绪".to_string()
                } else {
                    format!("{} 条任务栏 · {} 个按钮", snap.taskbars.len(), item_count)
                };
                let style_value = if self.cfg.style_enabled {
                    self.cfg.style.label().to_string()
                } else {
                    "系统默认".to_string()
                };
                let style_detail = if self.cfg.style_enabled {
                    format!(
                        "{} · 不透明度 {}%",
                        if self.cfg.style.uses_alpha() {
                            "支持透明度"
                        } else {
                            "不透明"
                        },
                        (self.cfg.opacity as f32 / 255.0 * 100.0).round() as u32
                    )
                } else {
                    "未启用外观定制".to_string()
                };
                let mouse_value = if self.cfg.mouse_enabled {
                    "已开启"
                } else {
                    "已关闭"
                };
                let mouse_detail = mouse_detail(&self.cfg);
                let center_c = if snap.center_active { theme::OK } else { theme::ACCENT_BRIGHT };
                let style_c = if self.cfg.style_enabled { theme::VIOLET } else { theme::MUTED };
                let mouse_c = if self.cfg.mouse_enabled { theme::CYAN } else { theme::MUTED };
                ui.columns(3, |cols| {
                    status_card(
                        &mut cols[0],
                        "↔",
                        center_c,
                        "居中状态",
                        center_value,
                        &center_detail,
                    );
                    ui_placeholder_gap(&mut cols[0], 0.0);
                    status_card(
                        &mut cols[1],
                        "◐",
                        style_c,
                        "当前材质",
                        &style_value,
                        &style_detail,
                    );
                    status_card(
                        &mut cols[2],
                        "◎",
                        mouse_c,
                        "鼠标增强",
                        mouse_value,
                        &mouse_detail,
                    );
                });
                ui.add_space(14.0);

                // presets
                ui.horizontal(|ui| {
                    theme::title(ui, "一键预设", 15.0, theme::TEXT);
                    ui.add_space(2.0);
                    theme::txt(ui, "先选一种感觉，细节随时可改", 11.5, theme::MUTED);
                });
                ui.add_space(6.0);
                let mut applied: Option<Preset> = None;
                ui.columns(4, |cols| {
                    for (i, preset) in [
                        Preset::Minimal,
                        Preset::Frosted,
                        Preset::Neon,
                        Preset::Productivity,
                    ]
                    .iter()
                    .enumerate()
                    {
                        if preset_tile(&mut cols[i], *preset) {
                            applied = Some(*preset);
                        }
                    }
                });
                if let Some(p) = applied {
                    p.apply(&mut self.cfg);
                    intents.toast = Some((format!("已应用「{}」预设", p.name()), ToastKind::Ok));
                }
                ui.add_space(14.0);

                theme::card(ui, |ui| {
                    theme::section_head(ui, "快捷开关", "不切换页面，随手掌握三个核心能力。");
                    theme::row_toggle(
                        ui,
                        "任务栏居中",
                        "把任务栏按钮整体居中；退出程序时自动恢复默认位置。",
                        &mut self.cfg.center_enabled,
                        "ov_center",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "外观定制",
                        "为 Win10 任务栏启用透明、模糊、亚克力或纯色材质。",
                        &mut self.cfg.style_enabled,
                        "ov_style",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "鼠标增强",
                        "中键关闭窗口、空白处双击、滚轮切桌面等顺手操作。",
                        &mut self.cfg.mouse_enabled,
                        "ov_mouse",
                    );
                });
                ui.add_space(16.0);
            });
    }

    fn page_center(&mut self, ui: &mut Ui, intents: &mut Intents) {
        let snap = self.snap.clone();
        egui::ScrollArea::vertical()
            .id_salt("scroll_center")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "居中引擎",
                        "把任务栏按钮整体移动到顺眼的位置；退出程序时自动归位。",
                    );
                    theme::row_toggle(
                        ui,
                        "启用任务栏居中",
                        "主开关。关闭后所有任务栏恢复系统默认位置。",
                        &mut self.cfg.center_enabled,
                        "c_enabled",
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "居中基准",
                        "屏幕居中更干脆；智能居中会避开开始、搜索与托盘区域。",
                        &mut self.cfg.center_mode,
                        &[(CenterMode::Screen, "屏幕居中"), (CenterMode::Smart, "智能居中")],
                        84.0,
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "动画曲线",
                        "图标增删或分辨率变化时，过渡到新位置的方式。",
                        &mut self.cfg.animation,
                        &[
                            (AnimationKind::None, "无"),
                            (AnimationKind::Cubic, "缓出"),
                            (AnimationKind::Quint, "丝滑"),
                            (AnimationKind::Back, "弹性"),
                        ],
                        56.0,
                    );
                    theme::divider(ui);
                    theme::row_slider(
                        ui,
                        "动画时长",
                        "60–800 ms；越短越跟手，越长越优雅（仅影响切换过程）。",
                        &mut self.cfg.duration_ms,
                        60..=800,
                        |v| format!("{v} ms"),
                        188.0,
                        true,
                    );
                    theme::divider(ui);
                    theme::row_slider(
                        ui,
                        "水平偏移",
                        "正数向右、负数向左，适合特殊的视觉习惯或副屏布局。",
                        &mut self.cfg.offset_px,
                        -200..=200,
                        |v| format!("{v:+} px"),
                        188.0,
                        true,
                    );
                    theme::divider(ui);
                    theme::row_slider(
                        ui,
                        "边缘留白",
                        "图标组与开始/搜索区、托盘区之间至少保留的空隙。",
                        &mut self.cfg.margin_px,
                        0..=80,
                        |v| format!("{v} px"),
                        188.0,
                        true,
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "何时让位",
                        "遇到沉浸式场景时，把任务栏行为交还给系统与全屏应用。",
                    );
                    theme::row_toggle(
                        ui,
                        "全屏应用时暂停居中",
                        "看电影、全屏游戏时把任务栏留给应用。云电脑客户端常会被判定为全屏，日常云桌面建议保持关闭。",
                        &mut self.cfg.pause_fullscreen,
                        "c_fs",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "任务栏自动隐藏时暂停",
                        "任务栏收起时不写入位置，避免与自动隐藏逻辑打架。",
                        &mut self.cfg.pause_autohide,
                        "c_ah",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "多显示器同时居中",
                        "关闭后只处理主屏任务栏，副屏保持系统默认。",
                        &mut self.cfg.multi_monitor,
                        "c_multi",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "支持垂直任务栏",
                        "适合把任务栏停靠在屏幕左右两侧的布局。",
                        &mut self.cfg.vertical_support,
                        "c_vert",
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::title(ui, "实时诊断", 15.0, theme::TEXT);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if theme::button(ui, "重新检测", BtnKind::Secondary).clicked() {
                                intents.refresh = true;
                            }
                        });
                    });
                    ui.add_space(2.0);
                    theme::txt(
                        ui,
                        "来自引擎的实时遥测，约每 0.3 秒刷新一次，可用来确认居中是否真正生效。",
                        11.5,
                        theme::MUTED,
                    );
                    ui.add_space(9.0);
                    if let Some(err) = &snap.error {
                        Frame::NONE
                            .fill(alpha(theme::WARN, 18))
                            .stroke(Stroke::new(1.0, alpha(theme::WARN, 90)))
                            .corner_radius(10.0)
                            .inner_margin(Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(err)
                                        .font(norm_font(12.0))
                                        .color(theme::WARN),
                                );
                            });
                        ui.add_space(8.0);
                    }
                    if snap.taskbars.is_empty() {
                        theme::txt(
                            ui,
                            "暂未发现可操作的任务栏。请确认资源管理器正在运行；若正在重启资源管理器，稍候会自动恢复。",
                            12.0,
                            theme::MUTED,
                        );
                    } else {
                        for (i, tb) in snap.taskbars.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(6.0);
                            }
                            let ok = tb.active;
                            let c = if ok { theme::OK } else { theme::WARN };
                            Frame::NONE
                                .fill(theme::CARD_ALT)
                                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                                .corner_radius(12.0)
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        theme::dot(ui, c, 7.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 1.0;
                                            let mut nm = tb.name.clone();
                                            if tb.is_primary {
                                                nm.push_str(" · 主屏");
                                            }
                                            theme::title(ui, &nm, 12.5, theme::TEXT);
                                            theme::txt(
                                                ui,
                                                &format!(
                                                    "{} 个按钮 · 图标组 {} px · 偏移 {} / 目标 {} px",
                                                    tb.item_count,
                                                    tb.content_span,
                                                    tb.offset_px,
                                                    tb.target_offset_px
                                                ),
                                                11.0,
                                                theme::MUTED,
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                theme::pill(ui, &tb.status, c, alpha(c, 24));
                                            },
                                        );
                                    });
                                });
                        }
                    }
                });
                ui.add_space(16.0);
            });
    }

    fn page_appearance(&mut self, ui: &mut Ui, intents: &mut Intents) {
        egui::ScrollArea::vertical()
            .id_salt("scroll_appearance")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                if self.snap.legacy.taskbarx_running {
                    Frame::NONE
                        .fill(alpha(theme::WARN, 18))
                        .stroke(Stroke::new(1.0, alpha(theme::WARN, 90)))
                        .corner_radius(12.0)
                        .inner_margin(Margin::symmetric(14, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                theme::dot(ui, theme::WARN, 7.0);
                                ui.label(
                                    RichText::new("TaskbarX 正在运行，外观与居中会把任务栏让给它。建议先一键接管旧工具。")
                                        .font(norm_font(12.0))
                                        .color(theme::TEXT),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if theme::button(ui, "接管", BtnKind::Secondary).clicked() {
                                        intents.takeover = true;
                                    }
                                });
                            });
                        });
                    ui.add_space(10.0);
                }
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "任务栏材质",
                        "通过 Win32 窗口合成属性，让 Win10 任务栏呈现不同质感；只影响本程序运行期间。",
                    );
                    theme::row_toggle(
                        ui,
                        "启用外观定制",
                        "关闭后立即还原系统默认外观。首次启用建议先确认没有运行 TaskbarX。",
                        &mut self.cfg.style_enabled,
                        "a_enabled",
                    );
                    theme::divider(ui);
                    theme::txt(
                        ui,
                        "材质风格",
                        12.5,
                        theme::TEXT,
                    );
                    ui.add_space(2.0);
                    theme::txt(
                        ui,
                        "从轻盈通透到沉稳纯色，共五种材质；透明与纯色不参与不透明度调节。",
                        11.2,
                        theme::MUTED,
                    );
                    ui.add_space(8.0);
                    style_tiles(ui, &mut self.cfg);
                    theme::divider(ui);
                    theme::txt(
                        ui,
                        "色调与透明度",
                        12.5,
                        theme::TEXT,
                    );
                    ui.add_space(2.0);
                    theme::txt(
                        ui,
                        "选择一个与壁纸协调的底色，再微调不透明度。",
                        11.2,
                        theme::MUTED,
                    );
                    ui.add_space(8.0);
                    tint_swatches(ui, &mut self.cfg.tint);
                    ui.add_space(10.0);
                    let alpha_enabled = self.cfg.style_enabled && self.cfg.style.uses_alpha();
                    theme::row_slider(
                        ui,
                        "不透明度",
                        "仅「透明 / 模糊 / 亚克力」材质生效；数值越低越通透。",
                        &mut self.cfg.opacity,
                        40..=255,
                        |v| format!("{}%", (v as f32 / 255.0 * 100.0).round() as u32),
                        200.0,
                        alpha_enabled,
                    );
                    if !alpha_enabled {
                        ui.add_space(2.0);
                        theme::txt(
                            ui,
                            if self.cfg.style_enabled {
                                "当前材质为不透明样式，不透明度滑杆暂不可用。"
                            } else {
                                "先开启外观定制并选择支持透明度的材质。"
                            },
                            10.8,
                            theme::DIM,
                        );
                    }
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::title(ui, "实时预览", 15.0, theme::TEXT);
                        ui.add_space(2.0);
                        theme::txt(ui, "左侧为参考壁纸，底部为你的任务栏效果", 11.5, theme::MUTED);
                    });
                    ui.add_space(8.0);
                    desktop_preview(ui, &self.cfg, ui.available_width(), 212.0);
                });
                ui.add_space(16.0);
            });
    }

    fn page_mouse(&mut self, ui: &mut Ui, intents: &mut Intents) {
        let snap = self.snap.clone();
        egui::ScrollArea::vertical()
            .id_salt("scroll_mouse")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "鼠标增强",
                        "通过低级鼠标钩子识别任务栏上的中键、双击与滚轮；只有命中目标时才处理，不拦截其余输入。",
                    );
                    theme::row_toggle(
                        ui,
                        "启用鼠标增强",
                        "关闭后恢复系统默认交互，钩子会立即卸载。",
                        &mut self.cfg.mouse_enabled,
                        "m_enabled",
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "中键点击任务栏按钮",
                        "对应 7+ Taskbar Tweaker 的经典能力：一键关闭悬停位置上的窗口。",
                        &mut self.cfg.mid_item,
                        &[(ItemAction::None, "保持默认"), (ItemAction::Close, "关闭窗口")],
                        78.0,
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "双击任务栏空白处",
                        "任务栏上没有按钮、开始/搜索、任务视图或托盘覆盖的区域。",
                        &mut self.cfg.double_empty,
                        &[
                            (EmptyAction::None, "默认"),
                            (EmptyAction::ShowDesktop, "显示桌面"),
                            (EmptyAction::TaskManager, "任务管理器"),
                            (EmptyAction::StartMenu, "开始菜单"),
                            (EmptyAction::Mute, "静音"),
                        ],
                        56.0,
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "中键点击任务栏空白处",
                        "另一个空白区快捷动作，按自己的习惯搭配。",
                        &mut self.cfg.middle_empty,
                        &[
                            (EmptyAction::None, "默认"),
                            (EmptyAction::ShowDesktop, "显示桌面"),
                            (EmptyAction::TaskManager, "任务管理器"),
                            (EmptyAction::StartMenu, "开始菜单"),
                            (EmptyAction::Mute, "静音"),
                        ],
                        56.0,
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "任务栏滚轮",
                        "在任务栏上滚动鼠标滚轮时触发，可快速切换虚拟桌面或调节音量。",
                        &mut self.cfg.wheel_action,
                        &[
                            (WheelAction::None, "保持默认"),
                            (WheelAction::SwitchDesktops, "切换桌面"),
                            (WheelAction::Volume, "调节音量"),
                        ],
                        70.0,
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let running = self.cfg.mouse_enabled && snap.mouse_active;
                        let c = if running { theme::OK } else if self.cfg.mouse_enabled { theme::WARN } else { theme::MUTED };
                        theme::dot(ui, c, 7.0);
                        theme::title(
                            ui,
                            if running { "鼠标增强运行中" } else if self.cfg.mouse_enabled { "鼠标增强等待就绪" } else { "鼠标增强已关闭" },
                            13.0,
                            theme::TEXT,
                        );
                        ui.add_space(4.0);
                        if !snap.mouse_state.is_empty() {
                            theme::txt(ui, &snap.mouse_state, 11.5, theme::MUTED);
                        }
                    });
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(ui, "使用小贴士", "");
                    tip_row(ui, "中键点击按钮", "鼠标停在任务栏按钮上按中键关闭窗口；对“始终合并”的按钮，关闭的是整个已分组窗口集合，操作前请留意。");
                    tip_row(ui, "云桌面环境", "部分云桌面客户端会拦截中键或滚轮事件；若手势无效，请先在本机桌面测试，或改用其他动作。");
                    tip_row(ui, "滚轮切换桌面", "依赖 Windows 10 虚拟桌面；没有可用桌面时不会触发，也不会误操作。");
                    tip_row(ui, "空白处双击", "“空白处”不包含任务栏按钮、开始、搜索、任务视图和系统托盘；托盘右键菜单仍保持系统行为。");
                });
                ui.add_space(16.0);
            });
    }

    fn page_system(&mut self, ui: &mut Ui, intents: &mut Intents) {
        egui::ScrollArea::vertical()
            .id_salt("scroll_system")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "任务栏行为",
                        "对应 7+ Taskbar Tweaker 最常用的系统级选项；修改会立即写入当前用户注册表。",
                    );
                    theme::row_segmented(
                        ui,
                        "任务栏图标合并",
                        "控制同一应用的多个窗口在任务栏上的合并方式。",
                        &mut self.tweaks.glom,
                        &[
                            (0u8, "始终合并"),
                            (1u8, "占满时合并"),
                            (2u8, "从不合并"),
                        ],
                        80.0,
                    );
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "搜索框样式",
                        "在开始按钮旁显示完整搜索框、仅图标，或完全隐藏。",
                        &mut self.tweaks.search_mode,
                        &[(0u8, "隐藏"), (1u8, "仅图标"), (2u8, "搜索框")],
                        64.0,
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "显示任务视图按钮",
                        "在开始按钮右侧显示“任务视图”入口。",
                        &mut self.tweaks.task_view,
                        "s_taskview",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "显示资讯和兴趣",
                        "Win10 任务栏右侧的新闻与天气入口；需系统支持，部分版本会重启后生效。",
                        &mut self.tweaks.news,
                        "s_news",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "任务栏窗口动画",
                        "打开、最小化窗口时播放任务栏按钮动画；关闭可减少视觉干扰。",
                        &mut self.tweaks.animations,
                        "s_anim",
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "图标大小",
                        "桌面图标四档即时生效；任务栏图标支持小图标、标准 24 px 与大图标 32 px（Windows 10 上限）。",
                    );
                    let saved_mode: u8 = if self.tweaks.taskbar_large_icons {
                        2
                    } else if self.tweaks.small_icons {
                        1
                    } else {
                        0
                    };
                    let mut icon_mode = saved_mode;
                    theme::row_segmented(
                        ui,
                        "任务栏图标大小",
                        "大图标 32 px 是 Windows 10 任务栏的常用上限，由随程序内置的 Rust Hook 接入资源管理器实现；无需安装 7+ Taskbar Tweaker。小图标更紧凑。",
                        &mut icon_mode,
                        &[(0u8, "标准 24"), (1u8, "小图标 24"), (2u8, "大图标 32")],
                        72.0,
                    );
                    if icon_mode != saved_mode {
                        self.tweaks.small_icons = icon_mode == 1;
                        self.tweaks.taskbar_large_icons = icon_mode == 2;
                    }
                    theme::divider(ui);
                    theme::row_segmented(
                        ui,
                        "桌面图标大小",
                        "32 px 小 / 48 px 标准 / 64 px 大 / 96 px 特大。调整立即生效；原值会先备份，可一键恢复。",
                        &mut self.tweaks.desktop_icon_size,
                        &[
                            (32u32, "小 32"),
                            (48u32, "中 48"),
                            (64u32, "大 64"),
                            (96u32, "特大 96"),
                        ],
                        72.0,
                    );
                    theme::divider(ui);
                    theme::row_slider(
                        ui,
                        "桌面图标横向间距",
                        "控制图标列与列之间的距离（px），越小越紧凑；推荐 88。拖动后立即生效。",
                        &mut self.tweaks.desktop_spacing_x,
                        64..=144,
                        |v| format!("{v} px"),
                        200.0,
                        true,
                    );
                    theme::row_slider(
                        ui,
                        "桌面图标纵向间距",
                        "控制图标行与行之间的距离（px），至少 96 才能完整显示名称；推荐 100。",
                        &mut self.tweaks.desktop_spacing_y,
                        96..=168,
                        |v| format!("{v} px"),
                        200.0,
                        true,
                    );
                    ui.add_space(4.0);
                    theme::txt(
                        ui,
                        "默认推荐 88×100（横向×纵向）；若只想恢复系统原始间距，请到「系统与恢复」还原注册表快照。",
                        11.0,
                        theme::DIM,
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "外观与托盘细节",
                        "更多 7+ Taskbar Tweaker 同类的个性化选项。",
                    );
                    theme::row_toggle(
                        ui,
                        "启用窗口透明效果",
                        "写入系统“透明效果”开关；部分任务栏半透明外观依赖此项。",
                        &mut self.tweaks.transparency,
                        "s_trans",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "时钟显示秒",
                        "在托盘时钟中额外显示秒数，适合需要精确看时间的场景。",
                        &mut self.tweaks.clock_seconds,
                        "s_sec",
                    );
                    theme::divider(ui);
                    theme::row_toggle(
                        ui,
                        "隐藏窗口缩略图预览",
                        "鼠标悬停任务栏按钮时不显示缩略图，改回经典纯文字提示（写入系统策略项）。",
                        &mut self.tweaks.no_thumbnails,
                        "s_thumb",
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "生效与还原",
                        "部分选项由资源管理器缓存，若修改后未立刻看到变化，重启资源管理器即可。",
                    );
                    let mut want_reset = false;
                    ui.horizontal(|ui| {
                        if theme::button(ui, "重启资源管理器", BtnKind::Secondary).clicked() {
                            intents.restart_explorer = true;
                        }
                        ui.add_space(2.0);
                        if theme::button(ui, "重新读取系统值", BtnKind::Ghost).clicked() {
                            intents.reload_tweaks = true;
                        }
                        ui.add_space(2.0);
                        if theme::button(ui, "恢复注册表初始快照", BtnKind::Danger).clicked() {
                            want_reset = true;
                        }
                    });
                    if want_reset {
                        if tweaks::registry_backup_exists() {
                            intents.reset_registry = true;
                        } else {
                            intents.toast = Some((
                                "还没有可恢复的注册表快照：只有修改过系统微调后才会生成。"
                                    .to_string(),
                                ToastKind::Info,
                            ));
                        }
                    }
                    ui.add_space(8.0);
                    theme::txt(
                        ui,
                        "首次修改某个选项前，原始值会被记入 registry-backup.json；恢复后快照自动移除。",
                        11.2,
                        theme::DIM,
                    );
                });
                ui.add_space(16.0);
            });
    }

    fn page_about(&mut self, ui: &mut Ui, intents: &mut Intents) {
        let snap = self.snap.clone();
        egui::ScrollArea::vertical()
            .id_salt("scroll_about")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.page_header(ui);
                theme::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::brand_logo(ui, 64.0);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                theme::title(ui, "Taskbar Studio", 21.0, theme::TEXT);
                                ui.add_space(2.0);
                                theme::pill(
                                    ui,
                                    env!("CARGO_PKG_VERSION"),
                                    theme::ACCENT_BRIGHT,
                                    alpha(theme::ACCENT, 30),
                                );
                            });
                            ui.add_space(2.0);
                            theme::txt(
                                ui,
                                "任务栏工坊 —— 一次面向 Windows 10 的现代重构",
                                12.0,
                                theme::MUTED,
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                theme::pill(ui, "Rust 2021", theme::ACCENT_BRIGHT, alpha(theme::ACCENT, 24));
                                theme::pill(ui, "双进程按需界面", theme::CYAN, alpha(theme::CYAN, 24));
                                theme::pill(ui, "Win32 原生", theme::OK, alpha(theme::OK, 24));
                                theme::pill(ui, "零第三方运行库", theme::VIOLET, alpha(theme::VIOLET, 24));
                            });
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "一个原生桌面小工具：把 TaskbarX 的居中与动效、7+ Taskbar Tweaker 的任务栏调校与鼠标增强，统一到一个界面里，并补上了实时诊断、一键接管旧工具、可视化外观工坊和注册表快照还原。v0.1.1 起改为「极简核心常驻 + 控制台按需启动」，关闭窗口不再把渲染器留在托盘里；v0.1.2 加入桌面图标四档缩放；v0.1.3 补齐桌面图标间距与任务栏 32 px 大图标；v0.1.4 修复桌面图标名称消失与任务栏周期闪烁，桌面横纵间距独立调节，并用内置 Rust Hook 取代外部 7+ Taskbar Tweaker 大图标助手。",
                        )
                        .font(norm_font(12.0))
                        .color(theme::MUTED),
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "双进程架构",
                        "常驻的只有极简核心；控制台界面按需启动，关窗即退。",
                    );
                    architecture_row(
                        ui,
                        "常驻核心（后台）",
                        "负责任务栏居中、外观材质、鼠标增强和托盘图标；不创建窗口，不加载 egui / OpenGL 与中文字体。开机自启与托盘左键都只涉及这个进程。",
                        theme::OK,
                    );
                    ui.add_space(8.0);
                    architecture_row(
                        ui,
                        "控制台界面（按需）",
                        "打开设置窗口时才启动；点窗口右上角 × 或侧栏「关闭界面（托盘常驻）」会退出整个界面进程，释放渲染器、字体与窗口内存。再次打开时从核心的心跳快照恢复状态。",
                        theme::CYAN,
                    );
                    ui.add_space(8.0);
                    architecture_row(
                        ui,
                        "什么时候才算退出",
                        "在界面点「退出程序」，或在托盘图标右键选「退出 Taskbar Studio」，才会停止核心并把任务栏位置与外观还原给系统。只想释放内存，关掉窗口就够了。",
                        theme::WARN,
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(ui, "学习与致敬", "主程序与内置 Hook 均以 Rust 编写；整体独立实现，仅参考开源项目的功能思路与公开行为，来源与许可见 THIRD-PARTY-NOTICES。");
                    origin_row(
                        ui,
                        "TaskbarX",
                        "MIT 开源 · 居中/动画思路来源",
                        "学习它的任务栏按钮居中算法、平滑过渡曲线、多显示器与全屏/自动隐藏让位，以及背景透明度控制。",
                        theme::ACCENT_BRIGHT,
                    );
                    ui.add_space(8.0);
                    origin_row(
                        ui,
                        "7+ Taskbar Tweaker",
                        "GPLv3 开源 · 功能思路来源",
                        "中键操作、双击与中键空白区动作、滚轮增强、任务栏合并、小图标、搜索框与时钟等以独立 Rust 实现；桌面图标间距为自研 LVM 消息实现。任务栏 32 px 大图标参考其公开的 w10_large_icons 行为，由本项目自研的 Explorer Hook DLL 完成，不包含也不调用其代码。",
                        theme::VIOLET,
                    );
                    ui.add_space(8.0);
                    origin_row(
                        ui,
                        "自研改进",
                        "更好地用，更放心地还原",
                        "现代可视化控制台；改动即时生效并自动保存；实时诊断遥测；旧工具一键接管与恢复；系统选项改前快照、一键还原；退出时自动还原任务栏。",
                        theme::OK,
                    );
                });
                ui.add_space(12.0);
                let backup = tweaks::legacy_backup();
                let any_legacy = snap.legacy.any();
                theme::card(ui, |ui| {
                    theme::section_head(
                        ui,
                        "旧工具管理",
                        "支持接管 TaskbarX 与 7+ Taskbar Tweaker：停用、移除其开机自启，并保存可恢复备份。",
                    );
                    legacy_row(
                        ui,
                        "TaskbarX",
                        "任务栏居中与透明度工具（MIT 开源）",
                        snap.legacy.taskbarx_running,
                        snap.legacy.taskbarx_autostart,
                        false,
                    );
                    ui.add_space(6.0);
                    legacy_row(
                        ui,
                        "7+ Taskbar Tweaker",
                        if snap.legacy.tt_managed {
                            "旧版大图标助手：由 v0.1.3 按需启动的隐藏进程（GPLv3 开源）"
                        } else {
                            "任务栏交互增强工具（GPLv3 开源）"
                        },
                        snap.legacy.tt_running,
                        snap.legacy.tt_autostart,
                        snap.legacy.tt_managed,
                    );
                    ui.add_space(10.0);
                    let backup_note = if backup.is_some() {
                        "已有接管备份：可随时恢复旧工具的自启并重新启动它们。"
                    } else {
                        "当前没有接管备份；首次接管时会自动创建。"
                    };
                    theme::txt(ui, backup_note, 11.5, theme::MUTED);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if theme::button(ui, "一键接管旧工具", BtnKind::Primary).clicked() {
                            if any_legacy {
                                intents.takeover = true;
                            } else {
                                intents.toast = Some((
                                    "当前未检测到需要接管的旧工具（未运行且无开机自启）。"
                                        .to_string(),
                                    ToastKind::Info,
                                ));
                            }
                        }
                        ui.add_space(2.0);
                        if theme::button(ui, "恢复旧工具并退出", BtnKind::Secondary).clicked() {
                            if backup.is_some() {
                                intents.restore = true;
                            } else {
                                intents.toast = Some((
                                    "尚未接管过旧工具，没有可恢复的备份。".to_string(),
                                    ToastKind::Info,
                                ));
                            }
                        }
                    });
                    ui.add_space(8.0);
                    theme::txt(
                        ui,
                        "接管：停止旧工具并接过控制权，原启动项与可执行文件路径备份在数据目录的 legacy-backup 文件夹。恢复：还原旧工具的自启并尝试启动它们，同时移除本程序的开机自启并退出。",
                        11.0,
                        theme::DIM,
                    );
                });
                ui.add_space(12.0);
                theme::card(ui, |ui| {
                    theme::section_head(ui, "数据与维护", "配置、日志与备份都在当前用户目录，卸载时删除即可，不留系统残留。");
                let data = config::data_dir();
                    kv_path_row(ui, "配置与日志目录", &data.display().to_string());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        theme::txt(ui, "开机自动启动", 12.0, theme::TEXT);
                        ui.add_space(6.0);
                        theme::toggle(ui, &mut self.cfg.auto_start, "about_autostart");
                        ui.add_space(4.0);
                        theme::txt(
                            ui,
                            "登录 Windows 后自动在托盘启动，并继续居中与外观设置",
                            11.2,
                            theme::MUTED,
                        );
                    });
                    ui.add_space(6.0);
                    if let Ok(exe) = std::env::current_exe() {
                        kv_path_row(ui, "当前程序", &exe.display().to_string());
                        ui.add_space(4.0);
                    }
                    let mut want_reset = false;
                    ui.horizontal(|ui| {
                        if theme::button(ui, "打开数据目录", BtnKind::Secondary).clicked() {
                            intents.open_data_dir = true;
                        }
                        ui.add_space(2.0);
                        if theme::button(ui, "重启资源管理器", BtnKind::Secondary).clicked() {
                            intents.restart_explorer = true;
                        }
                        ui.add_space(2.0);
                        if theme::button(ui, "恢复注册表初始快照", BtnKind::Danger).clicked() {
                            want_reset = true;
                        }
                    });
                    if want_reset {
                        if tweaks::registry_backup_exists() {
                            intents.reset_registry = true;
                        } else {
                            intents.toast = Some((
                                "还没有可恢复的注册表快照：只有修改过系统微调后才会生成。"
                                    .to_string(),
                                ToastKind::Info,
                            ));
                        }
                    }
                    ui.add_space(8.0);
                    theme::txt(
                        ui,
                        "移除方式：关闭开机自启、退出程序后，直接删除程序目录与 %APPDATA%\\Taskbar Studio 即可。Taskbar Studio 退出时会把任务栏位置与外观还原到系统状态。",
                        11.0,
                        theme::DIM,
                    );
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Taskbar Studio v{} · 用 Rust 写给 Windows 10 的桌面小工具 · 2026",
                            env!("CARGO_PKG_VERSION")
                        ))
                            .font(norm_font(10.5))
                            .color(theme::DIM),
                    );
                });
                ui.add_space(16.0);
            });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The core publishes a heartbeat snapshot while it runs. Reading it is
        // the only runtime link between the two processes.
        if self.last_snap.elapsed() >= Duration::from_millis(300) {
            if let Some(rt) = state::read_runtime() {
                self.snap = rt.snap;
            }
            self.last_snap = Instant::now();
        }
        if let Some(t) = &self.toast {
            if t.born.elapsed() > Duration::from_millis(4500) {
                self.toast = None;
            }
        }

        let before_cfg = self.cfg.clone();
        let before_tweaks = self.tweaks.clone();
        let mut intents = Intents::default();
        self.draw_sidebar(ctx, &mut intents);
        self.draw_central(ctx, &mut intents);
        if self.cfg != before_cfg {
            self.commit();
        }
        if self.tweaks != before_tweaks {
            self.apply_tweak_diff(&before_tweaks);
        }
        self.handle_intents(ctx, intents);
        if let Some(modal) = self.draw_modal(ctx) {
            self.execute_modal(modal);
        }
        self.draw_toast(ctx);
        if self.close_after {
            self.close_after = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Low-rate repaint is enough for status updates and toast timing.
        ctx.request_repaint_after(Duration::from_millis(350));
    }
}

// ---------------------------------------------------------------------------
// free-standing widgets
// ---------------------------------------------------------------------------

fn ui_placeholder_gap(_ui: &mut Ui, _h: f32) {}

fn wide_button(ui: &mut Ui, label: &str, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();
    let fill = if down {
        Color32::from_rgb(42, 50, 84)
    } else if hovered {
        theme::CARD_HOVER
    } else {
        theme::CARD_ALT
    };
    let p = ui.painter();
    p.rect_filled(rect, 10.0, fill);
    p.rect_stroke(
        rect,
        10.0,
        Stroke::new(1.0, if hovered { theme::ACCENT } else { theme::BORDER }),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        bold_font(12.5),
        if hovered { Color32::WHITE } else { theme::TEXT },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn legacy_banner(ui: &mut Ui, snap: &RuntimeSnapshot, intents: &mut Intents) {
    let running = snap.legacy.any_running();
    Frame::NONE
        .fill(alpha(theme::WARN, 16))
        .stroke(Stroke::new(1.0, alpha(theme::WARN, 80)))
        .corner_radius(14.0)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 14.0, alpha(theme::WARN, 34));
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    bold_font(15.0),
                    theme::WARN,
                );
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.set_width(468.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    theme::title(
                        ui,
                        if running {
                            "检测到旧任务栏工具正在运行"
                        } else {
                            "检测到旧任务栏工具的开机自启"
                        },
                        13.0,
                        theme::TEXT,
                    );
                    theme::txt(
                        ui,
                        "TaskbarX / 7+ Taskbar Tweaker 会与本程序争夺任务栏。可一键安全接管：自动备份原配置，随时能恢复。",
                        11.2,
                        theme::MUTED,
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if theme::button(ui, "立即接管", BtnKind::Primary).clicked() {
                        intents.takeover = true;
                    }
                });
            });
        });
}

fn status_card(
    ui: &mut Ui,
    glyph: &str,
    color: Color32,
    caption: &str,
    value: &str,
    detail: &str,
) {
    Frame::NONE
        .fill(theme::CARD_ALT)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(14.0)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 16.0, alpha(color, 34));
                ui.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    glyph,
                    norm_font(14.0),
                    color,
                );
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    theme::txt(ui, caption, 10.5, theme::DIM);
                    theme::title(ui, value, 13.5, theme::TEXT);
                });
            });
            ui.add_space(7.0);
            ui.label(
                RichText::new(detail)
                    .font(norm_font(11.0))
                    .color(theme::MUTED),
            );
        });
}

fn mouse_detail(cfg: &Settings) -> String {
    if !cfg.mouse_enabled {
        return "保持系统默认交互".to_string();
    }
    let mid = match cfg.mid_item {
        ItemAction::Close => "关闭窗口",
        ItemAction::None => "默认",
    };
    let wheel = match cfg.wheel_action {
        WheelAction::SwitchDesktops => "切换桌面",
        WheelAction::Volume => "调节音量",
        WheelAction::None => "默认",
    };
    format!("中键{mid} · 滚轮{wheel}")
}

fn tip_row(ui: &mut Ui, head: &str, body: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 18.0), Sense::hover());
        ui.painter()
            .circle_filled(egui::pos2(r.center().x, r.top() + 7.0), 2.5, theme::ACCENT_BRIGHT);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, head, 12.0, theme::TEXT);
            ui.add_space(1.0);
            ui.label(
                RichText::new(body)
                    .font(norm_font(11.2))
                    .color(theme::MUTED),
            );
        });
    });
    ui.add_space(6.0);
}

fn origin_row(ui: &mut Ui, name: &str, badge: &str, body: &str, color: Color32) {
    Frame::NONE
        .fill(theme::CARD_ALT)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(12.0)
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::dot(ui, color, 7.0);
                theme::title(ui, name, 13.0, theme::TEXT);
                ui.add_space(2.0);
                theme::pill(ui, badge, color, alpha(color, 24));
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(body)
                    .font(norm_font(11.2))
                    .color(theme::MUTED),
            );
        });
}

fn architecture_row(ui: &mut Ui, name: &str, body: &str, color: Color32) {
    Frame::NONE
        .fill(theme::CARD_ALT)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(12.0)
        .inner_margin(Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::dot(ui, color, 7.0);
                theme::title(ui, name, 13.0, theme::TEXT);
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(body)
                    .font(norm_font(11.2))
                    .color(theme::MUTED),
            );
        });
}

fn legacy_row(
    ui: &mut Ui,
    name: &str,
    desc: &str,
    running: bool,
    autostart: bool,
    helper: bool,
) {
    Frame::NONE
        .fill(theme::CARD_ALT)
        .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
        .corner_radius(12.0)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let c = if running {
                    if helper { theme::OK } else { theme::WARN }
                } else if autostart {
                    theme::ACCENT_BRIGHT
                } else {
                    theme::MUTED
                };
                theme::dot(ui, c, 7.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    theme::title(ui, name, 12.5, theme::TEXT);
                    theme::txt(ui, desc, 10.8, theme::MUTED);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if running {
                        if helper {
                            theme::pill(ui, "大图标助手运行中", theme::OK, alpha(theme::OK, 24));
                        } else {
                            theme::pill(ui, "运行中", theme::WARN, alpha(theme::WARN, 24));
                        }
                    }
                    if autostart {
                        ui.add_space(4.0);
                        theme::pill(
                            ui,
                            "开机自启",
                            theme::ACCENT_BRIGHT,
                            alpha(theme::ACCENT, 28),
                        );
                    }
                    if !running && !autostart {
                        theme::pill(ui, "未占用", theme::MUTED, alpha(theme::MUTED, 22));
                    }
                });
            });
        });
}

fn kv_path_row(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(132.0, 20.0), Sense::hover());
        ui.painter().text(
            egui::pos2(r.left(), r.center().y),
            Align2::LEFT_CENTER,
            key,
            norm_font(11.5),
            theme::DIM,
        );
        ui.label(
            RichText::new(value)
                .font(norm_font(11.5))
                .color(theme::MUTED),
        );
    });
}

// ---------------------------------------------------------------------------
// preset + style + colour tiles
// ---------------------------------------------------------------------------

fn preset_tile(ui: &mut Ui, preset: Preset) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 116.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(
        rect,
        14.0,
        if hovered {
            theme::CARD_HOVER
        } else {
            theme::CARD_ALT
        },
    );
    p.rect_stroke(
        rect,
        14.0,
        Stroke::new(
            1.0,
            if hovered {
                theme::ACCENT
            } else {
                theme::BORDER_SOFT
            },
        ),
        egui::StrokeKind::Inside,
    );
    let (c1, c2, line) = match preset {
        Preset::Minimal => (
            (86u8, 162u8, 255u8),
            (74u8, 214u8, 160u8),
            "只做精准居中，零打扰",
        ),
        Preset::Frosted => ((96, 176, 224), (130, 200, 255), "亚克力 + 雾蓝，安静耐看"),
        Preset::Neon => ((167, 130, 255), (255, 110, 190), "靛紫玻璃 + 弹性动画"),
        Preset::Productivity => ((74, 214, 160), (255, 191, 92), "居中 + 鼠标增强 + 精简任务栏"),
    };
    let art = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 12.0, rect.top() + 12.0),
        Vec2::new(rect.width() - 24.0, 32.0),
    );
    p.rect_filled(art, 8.0, Color32::from_rgb(12, 16, 32));
    let pc = p.with_clip_rect(art.shrink(1.0));
    pc.circle_filled(
        egui::pos2(art.right() - 26.0, art.top() + 2.0),
        25.0,
        Color32::from_rgba_unmultiplied(c1.0, c1.1, c1.2, 72),
    );
    pc.circle_filled(
        egui::pos2(art.left() + 28.0, art.bottom()),
        19.0,
        Color32::from_rgba_unmultiplied(c2.0, c2.1, c2.2, 54),
    );
    for k in -1..=1 {
        pc.circle_filled(
            egui::pos2(art.center().x + k as f32 * 7.5, art.center().y),
            2.8,
            Color32::from_rgba_unmultiplied(255, 255, 255, if k == 0 { 235 } else { 150 }),
        );
    }
    p.text(
        egui::pos2(rect.left() + 14.0, rect.top() + 64.0),
        Align2::LEFT_CENTER,
        preset.name(),
        bold_font(13.0),
        theme::TEXT,
    );
    p.text(
        egui::pos2(rect.right() - 12.0, rect.top() + 64.0),
        Align2::RIGHT_CENTER,
        "应用 →",
        norm_font(10.0),
        if hovered {
            Color32::WHITE
        } else {
            theme::ACCENT_BRIGHT
        },
    );
    p.text(
        egui::pos2(rect.left() + 14.0, rect.top() + 87.0),
        Align2::LEFT_CENTER,
        line,
        norm_font(10.2),
        theme::MUTED,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp.clicked()
}

fn style_kinds() -> [StyleKind; 5] {
    [
        StyleKind::Default,
        StyleKind::Clear,
        StyleKind::Blur,
        StyleKind::Acrylic,
        StyleKind::Solid,
    ]
}

fn style_tiles(ui: &mut Ui, cfg: &mut Settings) {
    ui.columns(5, |cols| {
        for (i, kind) in style_kinds().iter().enumerate() {
            let c = &mut cols[i];
            let (rect, resp) = c.allocate_exact_size(Vec2::new(c.available_width(), 96.0), Sense::click());
            let selected = cfg.style_enabled && cfg.style == *kind;
            let hovered = resp.hovered();
            let p = c.painter();
            p.rect_filled(rect, 12.0, theme::CARD_ALT);
            p.rect_stroke(
                rect,
                12.0,
                Stroke::new(
                    if selected { 1.6 } else { 1.0 },
                    if selected {
                        theme::ACCENT_BRIGHT
                    } else if hovered {
                        alpha(theme::ACCENT, 130)
                    } else {
                        theme::BORDER_SOFT
                    },
                ),
                egui::StrokeKind::Inside,
            );
            let art = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, rect.top() + 8.0),
                Vec2::new(rect.width() - 16.0, 46.0),
            );
            p.rect_filled(art, 7.0, Color32::from_rgb(10, 13, 28));
            let pc = p.with_clip_rect(art.shrink(1.0));
            pc.circle_filled(
                egui::pos2(art.left() + art.width() * 0.72, art.top() + 12.0),
                22.0,
                Color32::from_rgba_unmultiplied(112, 92, 240, 85),
            );
            pc.circle_filled(
                egui::pos2(art.left() + art.width() * 0.26, art.top() + 35.0),
                18.0,
                Color32::from_rgba_unmultiplied(46, 162, 176, 78),
            );
            // the little taskbar strip
            let bar = egui::Rect::from_min_size(
                egui::pos2(art.left(), art.bottom() - 15.0),
                Vec2::new(art.width(), 15.0),
            );
            let a = match kind {
                StyleKind::Default => 235,
                StyleKind::Clear => 135,
                StyleKind::Blur => 175,
                StyleKind::Acrylic => 205,
                StyleKind::Solid => 255,
            };
            let fill = if matches!(kind, StyleKind::Default) {
                Color32::from_rgb(15, 18, 30)
            } else {
                Color32::from_rgba_unmultiplied(cfg.tint[0], cfg.tint[1], cfg.tint[2], a)
            };
            pc.rect_filled(
                bar,
                CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 7,
                    se: 7,
                },
                fill,
            );
            if matches!(kind, StyleKind::Blur | StyleKind::Acrylic) {
                pc.rect_filled(bar, 0.0, Color32::from_rgba_unmultiplied(255, 255, 255, 16));
            }
            if matches!(kind, StyleKind::Acrylic) {
                for j in 0..12 {
                    let x = art.left() + 5.0 + ((j * 37) % ((art.width() - 12.0).max(8.0) as i32)) as f32;
                    let y = bar.top() + 2.0 + ((j * 7) % 11) as f32;
                    pc.circle_filled(
                        egui::pos2(x, y),
                        1.1,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 42),
                    );
                }
            }
            for k in -1..=1 {
                pc.circle_filled(
                    egui::pos2(bar.center().x + k as f32 * 7.0, bar.center().y),
                    2.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, if k == 0 { 232 } else { 138 }),
                );
            }
            p.text(
                egui::pos2(rect.center().x, rect.bottom() - 16.0),
                Align2::CENTER_CENTER,
                kind.label(),
                if selected {
                    bold_font(11.6)
                } else {
                    norm_font(11.6)
                },
                if selected {
                    Color32::WHITE
                } else {
                    theme::TEXT
                },
            );
            if selected {
                p.circle_filled(
                    egui::pos2(rect.right() - 12.0, rect.top() + 12.0),
                    4.0,
                    theme::ACCENT_BRIGHT,
                );
            }
            if hovered {
                c.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if resp.clicked() {
                cfg.style = *kind;
                cfg.style_enabled = true;
            }
        }
    });
}

fn tint_swatches(ui: &mut Ui, tint: &mut [u8; 3]) -> bool {
    const SWATCHES: [([u8; 3], &str); 6] = [
        ([24, 44, 78], "雾蓝"),
        ([58, 36, 112], "靛紫"),
        ([20, 64, 60], "松石"),
        ([86, 46, 40], "琥珀"),
        ([34, 40, 56], "石墨"),
        ([110, 32, 72], "莓果"),
    ];
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (rgb, name) in SWATCHES {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::click());
            let selected = *tint == rgb;
            let p = ui.painter();
            let c = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            if selected {
                p.circle_filled(rect.center(), 15.0, alpha(theme::ACCENT_BRIGHT, 55));
                p.circle_stroke(
                    rect.center(),
                    13.5,
                    Stroke::new(1.5, theme::ACCENT_BRIGHT),
                );
            } else if resp.hovered() {
                p.circle_stroke(
                    rect.center(),
                    13.5,
                    Stroke::new(1.0, alpha(Color32::WHITE, 70)),
                );
            }
            p.circle_filled(rect.center(), 10.5, c);
            p.circle_stroke(
                rect.center(),
                10.5,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
            );
            let resp = resp.on_hover_text(name);
            if resp.clicked() {
                *tint = rgb;
                changed = true;
            }
        }
        ui.add_space(4.0);
        let r = ui.color_edit_button_srgb(tint);
        let _ = r.on_hover_text("自定义颜色");
        theme::txt(ui, "自定义", 11.5, theme::MUTED);
    });
    changed
}

// ---------------------------------------------------------------------------
// desktop preview illustration
// ---------------------------------------------------------------------------

fn desktop_preview(ui: &mut Ui, cfg: &Settings, width: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();

    // wallpaper card
    p.rect_filled(rect, 16.0, Color32::from_rgb(11, 15, 36));
    let pc = p.with_clip_rect(rect.shrink(1.0));
    let h = rect.height();
    let w = rect.width();
    let c1 = egui::pos2(rect.left() + w * 0.72, rect.top() + h * 0.30);
    for (r, a) in [(h * 0.46, 30.0f32), (h * 0.32, 24.0), (h * 0.19, 22.0)] {
        pc.circle_filled(c1, r, Color32::from_rgba_unmultiplied(101, 88, 255, a as u8));
    }
    let c2 = egui::pos2(rect.left() + w * 0.24, rect.top() + h * 0.66);
    for (r, a) in [(h * 0.32, 22.0f32), (h * 0.20, 18.0)] {
        pc.circle_filled(c2, r, Color32::from_rgba_unmultiplied(38, 170, 190, a as u8));
    }
    pc.circle_filled(
        egui::pos2(rect.left() + w * 0.58, rect.top() + h * 0.12),
        h * 0.24,
        Color32::from_rgba_unmultiplied(255, 120, 190, 15),
    );
    // faint dotted stars
    for i in 0..18 {
        let x = rect.left() + 12.0 + ((i * 53) % (w.max(40.0) as i32)) as f32;
        let y = rect.top() + 14.0 + ((i * 29) % ((h * 0.62).max(20.0) as i32)) as f32;
        if x < rect.right() - 18.0 && y < rect.bottom() - 46.0 {
            pc.circle_filled(
                egui::pos2(x, y),
                1.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, 40),
            );
        }
    }

    // a floating translucent "window" at upper-left to sell the desktop feel
    let fw = (w * 0.26).clamp(66.0, 110.0);
    let fh = (h * 0.30).clamp(42.0, 62.0);
    let frame = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 16.0, rect.top() + 16.0),
        Vec2::new(fw, fh),
    );
    pc.rect_filled(frame, 8.0, Color32::from_rgba_unmultiplied(255, 255, 255, 13));
    pc.rect_stroke(
        frame,
        8.0,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22)),
        egui::StrokeKind::Inside,
    );
    pc.circle_filled(
        egui::pos2(frame.left() + 11.0, frame.top() + 11.0),
        3.0,
        Color32::from_rgba_unmultiplied(255, 191, 92, 170),
    );
    pc.circle_filled(
        egui::pos2(frame.left() + 21.0, frame.top() + 11.0),
        3.0,
        Color32::from_rgba_unmultiplied(255, 112, 122, 150),
    );
    pc.circle_filled(
        egui::pos2(frame.left() + 31.0, frame.top() + 11.0),
        3.0,
        Color32::from_rgba_unmultiplied(74, 214, 160, 160),
    );
    pc.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(frame.left() + 10.0, frame.top() + 23.0),
            Vec2::new(fw * 0.55, 3.0),
        ),
        1.5,
        Color32::from_rgba_unmultiplied(255, 255, 255, 54),
    );
    pc.rect_filled(
        egui::Rect::from_min_size(
            egui::pos2(frame.left() + 10.0, frame.top() + 31.0),
            Vec2::new(fw * 0.38, 3.0),
        ),
        1.5,
        Color32::from_rgba_unmultiplied(255, 255, 255, 34),
    );

    // "live preview" badge
    p.text(
        egui::pos2(rect.right() - 14.0, rect.top() + 14.0),
        Align2::RIGHT_CENTER,
        "● 实时预览",
        norm_font(10.0),
        theme::OK,
    );

    let style = if cfg.style_enabled {
        cfg.style
    } else {
        StyleKind::Default
    };
    draw_taskbar_preview(&pc, rect, cfg, style);

    // outline
    p.rect_stroke(
        rect,
        16.0,
        Stroke::new(1.0, alpha(theme::ACCENT, 50)),
        egui::StrokeKind::Inside,
    );
}

fn draw_taskbar_preview(
    p: &egui::Painter,
    rect: egui::Rect,
    cfg: &Settings,
    style: StyleKind,
) {
    let w = rect.width();
    let h = rect.height();
    let bar_h = 35.0f32.min(h * 0.20);
    let bar = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.bottom() - bar_h),
        Vec2::new(w, bar_h),
    );
    let bottom_round = CornerRadius {
        nw: 0,
        ne: 0,
        sw: 16,
        se: 16,
    };
    match style {
        StyleKind::Default => {
            p.rect_filled(bar, bottom_round, Color32::from_rgb(14, 17, 29));
        }
        StyleKind::Clear => {
            let a = (cfg.opacity as f32 * 0.56).clamp(28.0, 220.0) as u8;
            p.rect_filled(
                bar,
                bottom_round,
                Color32::from_rgba_unmultiplied(cfg.tint[0], cfg.tint[1], cfg.tint[2], a),
            );
        }
        StyleKind::Blur => {
            let a = (cfg.opacity as f32 * 0.80).clamp(60.0, 240.0) as u8;
            p.rect_filled(
                bar,
                bottom_round,
                Color32::from_rgba_unmultiplied(cfg.tint[0], cfg.tint[1], cfg.tint[2], a),
            );
            p.rect_filled(
                bar,
                bottom_round,
                Color32::from_rgba_unmultiplied(255, 255, 255, 18),
            );
        }
        StyleKind::Acrylic => {
            let a = cfg.opacity;
            p.rect_filled(
                bar,
                bottom_round,
                Color32::from_rgba_unmultiplied(cfg.tint[0], cfg.tint[1], cfg.tint[2], a),
            );
            // frosted noise
            for i in 0..28 {
                let x = bar.left() + 6.0 + ((i * 41) % ((w - 12.0).max(8.0) as i32)) as f32;
                let y = bar.top() + 4.0 + ((i * 13) % ((bar_h - 8.0).max(4.0) as i32)) as f32;
                p.circle_filled(
                    egui::pos2(x, y),
                    1.1,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 24),
                );
            }
        }
        StyleKind::Solid => {
            p.rect_filled(
                bar,
                bottom_round,
                Color32::from_rgb(cfg.tint[0], cfg.tint[1], cfg.tint[2]),
            );
        }
    }
    if !matches!(style, StyleKind::Default) {
        p.line_segment(
            [
                egui::pos2(bar.left() + 16.0, bar.top() + 0.5),
                egui::pos2(bar.right() - 16.0, bar.top() + 0.5),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
        );
    }
    // subtle bottom shadow line so the bar reads as a surface
    p.line_segment(
        [
            egui::pos2(bar.left() + 20.0, bar.bottom() - 1.0),
            egui::pos2(bar.right() - 20.0, bar.bottom() - 1.0),
        ],
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 90)),
    );

    let cy = bar.center().y;
    // Start button (four panes)
    let start_x = bar.left() + 11.0;
    let sq = (bar_h * 0.185).clamp(4.5, 6.5);
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let r = egui::Rect::from_min_size(
            egui::pos2(
                start_x + i as f32 * (sq + 1.8),
                cy - sq - 0.9 + j as f32 * (sq + 1.8),
            ),
            Vec2::splat(sq),
        );
        p.rect_filled(r, 1.3, Color32::from_rgb(104, 166, 255));
    }
    // search pill
    let search_x = start_x + sq * 2.0 + 1.8 + 9.0;
    let search_w = (w * 0.185).clamp(50.0, 112.0);
    let search = egui::Rect::from_min_size(
        egui::pos2(search_x, cy - 9.5),
        Vec2::new(search_w, 19.0),
    );
    p.rect_filled(search, 9.5, Color32::from_rgba_unmultiplied(255, 255, 255, 20));
    p.rect_stroke(
        search,
        9.5,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
        egui::StrokeKind::Inside,
    );
    let mag = egui::pos2(search.left() + 12.0, cy - 1.0);
    p.circle_stroke(mag, 3.2, Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 150)));
    p.line_segment(
        [
            egui::pos2(mag.x + 2.4, mag.y + 2.4),
            egui::pos2(mag.x + 4.8, mag.y + 4.8),
        ],
        Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, 150)),
    );
    p.text(
        egui::pos2(search.left() + 21.0, cy),
        Align2::LEFT_CENTER,
        "搜索",
        norm_font(9.2),
        Color32::from_rgba_unmultiplied(255, 255, 255, 138),
    );

    // tray geometry
    let tray_w = (w * 0.235).clamp(74.0, 104.0);
    let tray_left = bar.right() - tray_w;
    let free_start = search.right() + 8.0;
    let free_end = tray_left - 8.0;
    let free_w = (free_end - free_start).max(40.0);

    // icon count adapted to the preview width
    let n_icons: usize = if w < 380.0 {
        4
    } else if w < 470.0 {
        5
    } else {
        6
    };
    let icon_sz = (bar_h * 0.56).clamp(16.0, 22.0);
    let gap = 5.5;
    let group_w = n_icons as f32 * icon_sz + (n_icons.saturating_sub(1)) as f32 * gap;
    let dx = (cfg.offset_px as f32 * 0.35).clamp(-free_w * 0.22, free_w * 0.22);
    let gx = if cfg.center_enabled {
        (free_start + (free_w - group_w) * 0.5 + dx).clamp(free_start, (free_end - group_w).max(free_start))
    } else {
        free_start + 2.0
    };
    let palette: [Color32; 8] = [
        Color32::from_rgb(74, 144, 255),
        Color32::from_rgb(255, 154, 76),
        Color32::from_rgb(76, 194, 164),
        Color32::from_rgb(236, 93, 137),
        Color32::from_rgb(167, 130, 255),
        Color32::from_rgb(255, 202, 87),
        Color32::from_rgb(86, 204, 242),
        Color32::from_rgb(122, 226, 128),
    ];
    for i in 0..n_icons {
        let x = gx + i as f32 * (icon_sz + gap);
        let r = egui::Rect::from_min_size(
            egui::pos2(x, cy - icon_sz * 0.5),
            Vec2::splat(icon_sz),
        );
        let color = palette[i % palette.len()];
        if i == 1 && cfg.center_enabled {
            // active-app halo + underline
            p.rect_filled(r.expand(2.5), 7.0, alpha(color, 38));
        }
        p.rect_filled(r, 5.5, color);
        // tiny glyph inside each icon
        match i % 4 {
            0 => {
                p.circle_filled(r.center(), icon_sz * 0.22, Color32::from_rgba_unmultiplied(255, 255, 255, 205));
            }
            1 => {
                p.rect_filled(
                    egui::Rect::from_center_size(r.center(), Vec2::new(icon_sz * 0.46, icon_sz * 0.34)),
                    2.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 215),
                );
            }
            2 => {
                p.rect_filled(
                    egui::Rect::from_center_size(r.center(), Vec2::new(icon_sz * 0.5, icon_sz * 0.16)),
                    1.5,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                );
                p.rect_filled(
                    egui::Rect::from_center_size(egui::pos2(r.center().x, r.center().y - icon_sz * 0.19), Vec2::new(icon_sz * 0.28, icon_sz * 0.16)),
                    1.5,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                );
            }
            _ => {
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    "◇",
                    norm_font(icon_sz * 0.55),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 210),
                );
            }
        }
        if i == 1 && cfg.center_enabled {
            let under = egui::Rect::from_center_size(
                egui::pos2(r.center().x, bar.bottom() - 3.5),
                Vec2::new(icon_sz * 0.55, 2.4),
            );
            p.rect_filled(under, 1.2, theme::ACCENT_BRIGHT);
        }
    }
    if !cfg.center_enabled {
        p.text(
            egui::pos2(free_start + free_w - 2.0, cy),
            Align2::RIGHT_CENTER,
            "默认靠左",
            norm_font(9.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, 95),
        );
    }

    // tray separator + signal bars + speaker + clock + notification
    p.line_segment(
        [
            egui::pos2(tray_left, cy - bar_h * 0.25),
            egui::pos2(tray_left, cy + bar_h * 0.25),
        ],
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
    );
    let tx = tray_left + 7.0;
    for i in 0..3 {
        let bh = 3.2 + i as f32 * 1.9;
        let r = egui::Rect::from_min_size(
            egui::pos2(tx + i as f32 * 4.2, cy + 4.2 - bh),
            Vec2::new(2.8, bh),
        );
        p.rect_filled(r, 1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 175));
    }
    // tiny speaker
    let sp = egui::pos2(tx + 21.0, cy);
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(sp.x - 1.0, sp.y - 2.2), Vec2::new(3.2, 4.4)),
        0.8,
        Color32::from_rgba_unmultiplied(255, 255, 255, 175),
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(sp.x + 2.0, sp.y - 2.2),
            egui::pos2(sp.x + 5.4, sp.y - 4.8),
            egui::pos2(sp.x + 5.4, sp.y + 4.8),
            egui::pos2(sp.x + 2.0, sp.y + 2.2),
        ],
        Color32::from_rgba_unmultiplied(255, 255, 255, 175),
        Stroke::NONE,
    ));
    // clock
    p.text(
        egui::pos2(bar.right() - 30.0, cy),
        Align2::RIGHT_CENTER,
        "19:30",
        norm_font(9.6),
        Color32::from_rgba_unmultiplied(255, 255, 255, 205),
    );
    // notification glyph
    let nc = egui::pos2(bar.right() - 15.0, cy);
    p.rect_filled(
        egui::Rect::from_center_size(egui::pos2(nc.x, nc.y - 1.0), Vec2::new(9.0, 8.0)),
        2.0,
        Color32::from_rgba_unmultiplied(255, 255, 255, 150),
    );
    p.circle_filled(
        egui::pos2(nc.x, nc.y + 4.8),
        1.4,
        Color32::from_rgba_unmultiplied(255, 255, 255, 160),
    );
}
