//! Everything that is drawn: the collapsed strip, the expanded panel and its tabs.
//!
//! Each file adds its drawing methods to `StromWidgetApp` in an `impl` block of its own.

pub(crate) mod bars;
mod chart;
mod claude_bar;
mod flyout;
pub(crate) mod history;
mod live;
mod net;
mod settings;
mod spikes;
mod strip;
mod summary;
pub(crate) mod system;

use crate::theme::{font_semi, font_ui, ThemePalette, RADIUS_CONTROL, RADIUS_PILL, TYPE_SM};
use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, Rounding, Stroke, Vec2};

pub(crate) fn draw_meter_bar(
    painter: &egui::Painter,
    rect: Rect,
    share: f32,
    fill_col: Color32,
    bg_col: Color32,
) {
    if !rect.width().is_finite() || !rect.height().is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0
    {
        return;
    }
    let r = rect.height() * 0.5;
    painter.rect_filled(rect, Rounding::same(r), bg_col);
    let s = if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if s > 0.015 {
        let w = (rect.width() * s).max(3.0).min(rect.width());
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        painter.rect_filled(fill_rect, Rounding::same(r), fill_col);
    }
}

/// Sleek 3 px rounded progress bar over a soft 10% alpha pill track,
/// matching the native Direct2D hover-card row pattern (`hover_render.rs`).
#[allow(dead_code)] // Wave 2 UI primitive (covered by unit tests below).
pub(crate) fn draw_hover_row_bar(
    painter: &egui::Painter,
    rect: Rect,
    fraction: f32,
    fill_col: Color32,
    pal: &ThemePalette,
) {
    if !rect.width().is_finite() || !rect.height().is_finite() || rect.width() <= 0.0 || rect.height() <= 0.0
    {
        return;
    }
    let bar_h = rect.height().min(3.0);
    let bar_y = rect.center().y - bar_h * 0.5;
    let track = Rect::from_min_size(Pos2::new(rect.left(), bar_y), Vec2::new(rect.width(), bar_h));
    let track_col = if pal.is_light {
        Color32::from_rgba_unmultiplied(0x14, 0x17, 0x1D, 26)
    } else {
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 26)
    };
    let r = Rounding::same(bar_h * 0.5);
    painter.rect_filled(track, r, track_col);
    let frac = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if frac > 0.005 {
        let fill_w = (track.width() * frac).max(3.0).min(track.width());
        let fill = Rect::from_min_size(track.min, Vec2::new(fill_w, bar_h));
        painter.rect_filled(fill, r, fill_col);
    }
}

/// Flat borderless ghost button in the hover-card footer style:
/// transparent at rest, `pal.hover` with `RADIUS_CONTROL` on hover (red-tinted when `danger_hover`).
#[allow(dead_code)] // Wave 2 UI primitive (covered by unit tests below).
pub(crate) fn flat_action_button(
    ui: &mut egui::Ui,
    label: &str,
    pal: &ThemePalette,
    danger_hover: bool,
) -> egui::Response {
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_semi(TYPE_SM), Color32::PLACEHOLDER);
    let pad_x = 10.0;
    let h = (galley.size().y + 10.0).max(26.0);
    let total_w = galley.size().x + pad_x * 2.0;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, h), egui::Sense::click());
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    let fg = if hovered {
        if danger_hover {
            pal.danger
        } else {
            pal.ink
        }
    } else {
        pal.ink_muted
    };
    if hovered {
        let bg = if danger_hover {
            pal.danger.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
        } else {
            pal.hover
        };
        ui.painter()
            .rect_filled(rect, Rounding::same(RADIUS_CONTROL), bg);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_CONTROL),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Borderless round pill chip (`RADIUS_PILL`) for filter and segment controls:
/// `pal.input_ground` when inactive, soft accent tint when active.
#[allow(dead_code)] // Wave 2 UI primitive (covered by unit tests below).
pub(crate) fn pill_chip(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    accent: Color32,
    pal: &ThemePalette,
) -> egui::Response {
    let font = if active {
        font_semi(TYPE_SM)
    } else {
        font_ui(TYPE_SM)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let pad_x = 10.0;
    let h = (galley.size().y + 7.0).max(22.0);
    let total_w = galley.size().x + pad_x * 2.0;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, h), egui::Sense::click());
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    let (bg, fg) = if active {
        let soft_a = if pal.is_light { 0.11 } else { 0.14 };
        (accent.gamma_multiply(soft_a), accent)
    } else if hovered {
        (pal.hover, pal.ink)
    } else {
        (pal.input_ground, pal.ink_muted)
    };
    ui.painter().rect_filled(rect, Rounding::same(RADIUS_PILL), bg);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_PILL),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    let text_pos = Pos2::new(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Renders a true two-column grid with explicit `left_ratio` (e.g. `0.58`) and `gap`,
/// advancing the parent layout cursor by the height of the taller column.
pub(crate) fn two_columns(
    ui: &mut egui::Ui,
    left_ratio: f32,
    gap: f32,
    add_contents: impl FnOnce(&mut egui::Ui, &mut egui::Ui),
) {
    let avail = ui.available_rect_before_wrap();
    let total_w = avail.width().max(120.0);
    let left_w = ((total_w - gap) * left_ratio.clamp(0.25, 0.75)).floor();
    let right_w = (total_w - gap - left_w).max(60.0);
    let max_h = avail.height().max(4000.0);

    let left_rect = Rect::from_min_size(avail.min, Vec2::new(left_w, max_h));
    let right_rect = Rect::from_min_size(
        Pos2::new(avail.left() + left_w + gap, avail.top()),
        Vec2::new(right_w, max_h),
    );

    let mut left_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    left_ui.set_width(left_w);

    let mut right_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    right_ui.set_width(right_w);

    add_contents(&mut left_ui, &mut right_ui);

    let lh = left_ui.min_rect().height();
    let rh = right_ui.min_rect().height();
    ui.allocate_space(Vec2::new(total_w, lh.max(rh)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_columns_allocates_taller_column_height_cleanly() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let before = ui.cursor().top();
                two_columns(ui, 0.58, 12.0, |l, r| {
                    l.allocate_space(Vec2::new(100.0, 120.0));
                    r.allocate_space(Vec2::new(100.0, 180.0));
                });
                let used = ui.cursor().top() - before;
                assert!(used >= 180.0, "expected >= 180.0, got {used}");
            });
        });
    }

    #[test]
    fn primitives_hover_row_bar_flat_button_and_pill_chip_render_dark_and_light() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("semibold".into()), prop);
        }
        ctx.set_fonts(fonts);

        for skin in ["instrument", "instrument_light"] {
            let pal = ThemePalette::for_id(skin);
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let bar_rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(160.0, 3.0));
                    draw_meter_bar(ui.painter(), bar_rect, 0.65, pal.action, pal.rule);
                    draw_meter_bar(ui.painter(), Rect::NOTHING, f32::NAN, pal.action, pal.rule);

                    let row_rect = Rect::from_min_size(Pos2::new(0.0, 8.0), Vec2::new(180.0, 6.0));
                    draw_hover_row_bar(ui.painter(), row_rect, 0.42, pal.cat_ram, &pal);
                    draw_hover_row_bar(ui.painter(), row_rect, 0.0, pal.cat_disk, &pal);
                    draw_hover_row_bar(ui.painter(), row_rect, -1.0, pal.cat_disk, &pal);
                    draw_hover_row_bar(ui.painter(), row_rect, f32::INFINITY, pal.cat_cpu, &pal);
                    draw_hover_row_bar(ui.painter(), Rect::NOTHING, f32::NAN, pal.cat_cpu, &pal);

                    let narrow_rect = Rect::from_min_size(Pos2::new(0.0, 16.0), Vec2::new(1.5, 2.0));
                    draw_hover_row_bar(ui.painter(), narrow_rect, 1.0, pal.action, &pal);
                    draw_meter_bar(ui.painter(), narrow_rect, f32::INFINITY, pal.action, pal.rule);
                    draw_meter_bar(ui.painter(), narrow_rect, -1.0, pal.action, pal.rule);

                    let r1 = flat_action_button(ui, "Open Live", &pal, false);
                    let r2 = flat_action_button(ui, "Quit", &pal, true);
                    let r_empty = flat_action_button(ui, "", &pal, false);
                    assert!(r1.rect.height() >= 26.0);
                    assert!(r2.rect.height() >= 26.0);
                    assert!(r_empty.rect.height() >= 26.0);

                    let c1 = pill_chip(ui, "All", true, pal.action, &pal);
                    let c2 = pill_chip(ui, "Web", false, pal.cat_cpu, &pal);
                    let c_empty = pill_chip(ui, "", false, pal.action, &pal);
                    assert!(c1.rect.height() >= 22.0);
                    assert!(c2.rect.height() >= 22.0);
                    assert!(c_empty.rect.height() >= 22.0);
                });
            });
            assert!(!out.shapes.is_empty(), "expected painted shapes for {skin}");
        }
    }
}
