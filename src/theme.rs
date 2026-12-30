//! Visual language and small hand-rolled widgets for the Taskbar Studio UI.
//! Everything is drawn with egui primitives so the app stays dependency-light
//! and looks the same on every Windows 10 machine.
#![allow(dead_code)]

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Margin, Response, RichText, Sense, Stroke, TextStyle, Ui, Vec2,
};
use std::ops::RangeInclusive;
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(10, 12, 22);
pub const SIDEBAR: Color32 = Color32::from_rgb(13, 16, 30);
pub const CARD: Color32 = Color32::from_rgb(21, 25, 42);
pub const CARD_ALT: Color32 = Color32::from_rgb(27, 32, 54);
pub const CARD_HOVER: Color32 = Color32::from_rgb(36, 42, 72);
pub const INPUT: Color32 = Color32::from_rgb(12, 15, 28);
pub const BORDER: Color32 = Color32::from_rgb(38, 45, 72);
pub const BORDER_SOFT: Color32 = Color32::from_rgb(30, 36, 58);
pub const TEXT: Color32 = Color32::from_rgb(236, 239, 248);
pub const MUTED: Color32 = Color32::from_rgb(150, 158, 186);
pub const DIM: Color32 = Color32::from_rgb(102, 110, 140);
pub const ACCENT: Color32 = Color32::from_rgb(112, 140, 255);
pub const ACCENT_BRIGHT: Color32 = Color32::from_rgb(146, 170, 255);
pub const VIOLET: Color32 = Color32::from_rgb(167, 130, 255);
pub const OK: Color32 = Color32::from_rgb(74, 214, 160);
pub const WARN: Color32 = Color32::from_rgb(255, 191, 92);
pub const DANGER: Color32 = Color32::from_rgb(255, 112, 122);
pub const CYAN: Color32 = Color32::from_rgb(86, 204, 242);

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn norm_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn load_font(names: &[&str]) -> Option<Vec<u8>> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    for n in names {
        let p = std::path::Path::new(&windir).join("Fonts").join(n);
        if let Ok(bytes) = std::fs::read(&p) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

/// Install Chinese fonts and a cohesive dark theme.
pub fn setup(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let prop_default: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    let mut has_cjk = false;
    let mut has_bold = false;
    let mut has_sym = false;

    if let Some(bytes) = load_font(&["msyh.ttc", "msyhl.ttc", "simhei.ttf", "simsun.ttc"]) {
        fonts
            .font_data
            .insert("cjk".into(), Arc::new(FontData::from_owned(bytes)));
        has_cjk = true;
    }
    if let Some(bytes) = load_font(&["msyhbd.ttc", "simhei.ttf", "msyh.ttc"]) {
        fonts
            .font_data
            .insert("cjk_bold".into(), Arc::new(FontData::from_owned(bytes)));
        has_bold = true;
    }
    if let Some(bytes) = load_font(&["seguisym.ttf", "seguiemj.ttf"]) {
        fonts
            .font_data
            .insert("symbols".into(), Arc::new(FontData::from_owned(bytes)));
        has_sym = true;
    }

    if has_cjk {
        if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
            f.insert(0, "cjk".into());
        }
        if let Some(f) = fonts.families.get_mut(&FontFamily::Monospace) {
            f.push("cjk".into());
        }
    }
    if has_sym {
        if let Some(f) = fonts.families.get_mut(&FontFamily::Proportional) {
            f.insert(if has_cjk { 1 } else { 0 }, "symbols".into());
        }
        if let Some(f) = fonts.families.get_mut(&FontFamily::Monospace) {
            f.push("symbols".into());
        }
    }
    let mut bold_family = Vec::new();
    if has_bold {
        bold_family.push("cjk_bold".to_string());
    }
    if has_cjk {
        bold_family.push("cjk".to_string());
    }
    if has_sym {
        bold_family.push("symbols".to_string());
    }
    bold_family.extend(prop_default.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(14);
    visuals.menu_corner_radius = egui::CornerRadius::same(10);
    visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(140),
    };
    visuals.popup_shadow = visuals.window_shadow;
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.hyperlink_color = ACCENT_BRIGHT;
    visuals.faint_bg_color = CARD_ALT;
    visuals.extreme_bg_color = INPUT;
    visuals.code_bg_color = INPUT;
    visuals.window_highlight_topmost = false;
    visuals.slider_trailing_fill = true;
    visuals.interact_cursor = Some(CursorIcon::PointingHand);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SOFT);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = egui::CornerRadius::same(8);
    w.inactive.bg_fill = CARD_ALT;
    w.inactive.weak_bg_fill = CARD_ALT;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = egui::CornerRadius::same(8);
    w.hovered.bg_fill = CARD_HOVER;
    w.hovered.weak_bg_fill = CARD_HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.hovered.corner_radius = egui::CornerRadius::same(8);
    w.active.bg_fill = ACCENT;
    w.active.weak_bg_fill = ACCENT;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT_BRIGHT);
    w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.corner_radius = egui::CornerRadius::same(8);
    w.open.bg_fill = CARD_HOVER;
    w.open.weak_bg_fill = CARD_HOVER;
    w.open.bg_stroke = Stroke::new(1.0, ACCENT);
    w.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.open.corner_radius = egui::CornerRadius::same(8);
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.animation_time = 0.14;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.interact_size = Vec2::new(36.0, 28.0);
        style.spacing.slider_width = 200.0;
        style.spacing.slider_rail_height = 4.0;
        style.spacing.indent = 0.0;
        style.spacing.scroll.bar_width = 5.0;
        style.spacing.scroll.floating = false;
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Button, bold_font(13.0));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::new(11.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Heading, bold_font(22.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));
    });
}

// ---------------------------------------------------------------------------
// text + containers
// ---------------------------------------------------------------------------

pub fn txt(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    ui.label(RichText::new(s).font(norm_font(size)).color(color))
}

pub fn title(ui: &mut Ui, s: &str, size: f32, color: Color32) -> Response {
    ui.label(RichText::new(s).font(bold_font(size)).color(color))
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(16.0)
        .inner_margin(Margin::symmetric(20, 16))
        .show(ui, add)
        .inner
}

pub fn card_alt<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::NONE
        .fill(CARD_ALT)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(14.0)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, add)
        .inner
}

pub fn section_head(ui: &mut Ui, title_text: &str, subtitle: &str) {
    title(ui, title_text, 15.0, TEXT);
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        txt(ui, subtitle, 11.5, MUTED);
    }
    ui.add_space(10.0);
}

pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    Frame::NONE
        .fill(bg)
        .corner_radius(99.0)
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(norm_font(11.0)).color(fg));
        })
        .response
}

pub fn dot(ui: &mut Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().circle_filled(rect.center(), size * 0.5, color);
}

pub fn status_chip(ui: &mut Ui, label: &str, fg: Color32, bg: Color32) {
    Frame::NONE
        .fill(bg)
        .corner_radius(99.0)
        .inner_margin(Margin::symmetric(11, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                dot(ui, fg, 6.0);
                ui.label(RichText::new(label).font(norm_font(11.5)).color(fg));
            });
        });
}

// ---------------------------------------------------------------------------
// controls
// ---------------------------------------------------------------------------

pub fn toggle(ui: &mut Ui, on: &mut bool, id: impl std::hash::Hash) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
    let anim_id = ui.make_persistent_id(id);
    let t = ui.ctx().animate_bool_with_time(anim_id, *on, 0.12);
    let h = rect.height();
    let track = if *on {
        ACCENT
    } else {
        Color32::from_rgb(49, 57, 88)
    };
    ui.painter().rect_filled(rect, h * 0.5, track);
    let left = rect.left() + h * 0.5;
    let right = rect.right() - h * 0.5;
    let cx = left + (right - left) * t;
    ui.painter()
        .circle_filled(egui::pos2(cx, rect.center().y), h * 0.5 - 3.0, Color32::WHITE);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    resp
}

/// A row of mutually exclusive options inside a subtle dark track.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(T, &str)],
    item_w: f32,
) -> bool {
    let mut changed = false;
    Frame::NONE
        .fill(INPUT)
        .stroke(Stroke::new(1.0, BORDER_SOFT))
        .corner_radius(10.0)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (val, label) in options {
                    let selected = *value == *val;
                    let text = RichText::new(*label)
                        .font(if selected { bold_font(12.0) } else { norm_font(12.0) })
                        .color(if selected { Color32::WHITE } else { MUTED });
                    let btn = egui::Button::new(text)
                        .fill(if selected {
                            Color32::from_rgb(52, 62, 104)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(8.0)
                        .min_size(Vec2::new(item_w, 27.0));
                    if ui.add(btn).clicked() && !selected {
                        *value = *val;
                        changed = true;
                    }
                }
            });
        });
    changed
}

pub fn row_toggle(ui: &mut Ui, title_text: &str, desc: &str, on: &mut bool, id: &str) {
    ui.columns(2, |c| {
        left_text(&mut c[0], title_text, desc);
        c[1].with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
            toggle(ui, on, id);
        });
    });
}

pub fn row_segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    title_text: &str,
    desc: &str,
    value: &mut T,
    options: &[(T, &str)],
    item_w: f32,
) {
    ui.columns(2, |c| {
        left_text(&mut c[0], title_text, desc);
        c[1].with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
            segmented(ui, value, options, item_w);
        });
    });
}

pub fn row_slider<T>(
    ui: &mut Ui,
    title_text: &str,
    desc: &str,
    value: &mut T,
    range: RangeInclusive<T>,
    fmt: impl Fn(T) -> String,
    slider_w: f32,
    enabled: bool,
) where
    T: egui::emath::Numeric,
{
    ui.columns(2, |c| {
        left_text(&mut c[0], title_text, desc);
        c[1].with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let display = fmt(*value);
                    ui.label(
                        RichText::new(display)
                            .font(bold_font(12.0))
                            .color(if enabled { ACCENT_BRIGHT } else { DIM }),
                    );
                    let slider = egui::Slider::new(value, range)
                        .show_value(false)
                        .trailing_fill(true);
                    ui.add_sized([slider_w, 20.0], slider);
                });
            });
        });
    });
}

pub fn left_text(ui: &mut Ui, title_text: &str, desc: &str) {
    ui.label(RichText::new(title_text).font(bold_font(13.5)).color(TEXT));
    if !desc.is_empty() {
        ui.add_space(2.0);
        ui.label(
            RichText::new(desc)
                .font(norm_font(11.5))
                .color(MUTED),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

fn text_px(label: &str, size: f32) -> f32 {
    label
        .chars()
        .map(|c| if (c as u32) < 0x2E80 { size * 0.58 } else { size })
        .sum()
}

pub fn button(ui: &mut Ui, label: &str, kind: BtnKind) -> Response {
    let w = (text_px(label, 13.0) + 34.0).max(84.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();
    let fill = match kind {
        BtnKind::Primary => {
            if down {
                Color32::from_rgb(86, 112, 224)
            } else if hovered {
                ACCENT_BRIGHT
            } else {
                ACCENT
            }
        }
        BtnKind::Secondary => {
            if down {
                Color32::from_rgb(44, 52, 88)
            } else if hovered {
                CARD_HOVER
            } else {
                CARD_ALT
            }
        }
        BtnKind::Ghost => {
            if hovered {
                alpha(ACCENT, 26)
            } else {
                Color32::TRANSPARENT
            }
        }
        BtnKind::Danger => {
            if hovered {
                Color32::from_rgb(188, 74, 86)
            } else {
                Color32::from_rgb(126, 50, 60)
            }
        }
    };
    let fg = match kind {
        BtnKind::Secondary => TEXT,
        BtnKind::Ghost => ACCENT_BRIGHT,
        _ => Color32::WHITE,
    };
    let p = ui.painter();
    if kind != BtnKind::Ghost {
        p.rect_filled(rect, 10.0, fill);
    } else if hovered {
        p.rect_filled(rect, 10.0, fill);
    }
    if kind == BtnKind::Secondary {
        p.rect_stroke(
            rect,
            10.0,
            Stroke::new(1.0, if hovered { ACCENT } else { BORDER }),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        bold_font(13.0),
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

/// A small text link rendered as a button.
pub fn link(ui: &mut Ui, label: &str) -> Response {
    let w = text_px(label, 12.0) + 12.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    let hovered = resp.hovered();
    let color = if hovered { Color32::WHITE } else { ACCENT_BRIGHT };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, norm_font(12.0), color);
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

pub fn icon_button(ui: &mut Ui, glyph: &str, id: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.painter().rect_filled(rect, 8.0, CARD_HOVER);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        norm_font(14.0),
        if hovered { TEXT } else { MUTED },
    );
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let _ = id;
    resp
}

pub fn divider(ui: &mut Ui) {
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, Color32::from_rgb(30, 36, 58));
    ui.add_space(6.0);
}

// ---------------------------------------------------------------------------
// brand art
// ---------------------------------------------------------------------------

pub fn brand_logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    // soft glow behind badge
    p.circle_filled(rect.center(), size * 0.72, alpha(ACCENT, 20));
    p.rect_filled(rect, size * 0.28, ACCENT);
    // miniature taskbar: three centered dots on a rail
    let y = rect.center().y;
    let rail = egui::Rect::from_center_size(
        rect.center(),
        Vec2::new(size * 0.62, size * 0.34),
    );
    p.rect_filled(rail, size * 0.1, Color32::from_rgba_unmultiplied(255, 255, 255, 38));
    let dot_r = size * 0.075;
    for i in -1..=1 {
        let cx = rect.center().x + i as f32 * size * 0.19;
        let c = if i == 0 { Color32::WHITE } else { alpha(Color32::WHITE, 170) };
        p.circle_filled(egui::pos2(cx, y), dot_r, c);
    }
    // top-left sparkle
    let sx = rect.left() + size * 0.16;
    let sy = rect.top() + size * 0.16;
    p.circle_filled(egui::pos2(sx, sy), size * 0.045, alpha(Color32::WHITE, 200));
}

pub fn soft_glow(ui: &Ui, center: egui::Pos2, radius: f32, color: Color32) {
    let p = ui.painter();
    p.circle_filled(center, radius, alpha(color, 10));
    p.circle_filled(center, radius * 0.68, alpha(color, 10));
    p.circle_filled(center, radius * 0.42, alpha(color, 12));
}
