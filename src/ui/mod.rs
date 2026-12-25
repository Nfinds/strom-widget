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

use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, Rounding, Vec2};

pub(crate) fn draw_meter_bar(
    painter: &egui::Painter,
    rect: Rect,
    share: f32,
    fill_col: Color32,
    bg_col: Color32,
) {
    let r = (rect.height() * 0.5).min(3.0);
    painter.rect_filled(rect, Rounding::same(r), bg_col);
    let s = share.clamp(0.0, 1.0);
    if s > 0.015 {
        let w = (rect.width() * s).max(3.0).min(rect.width());
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(w, rect.height()));
        painter.rect_filled(fill_rect, Rounding::same(r), fill_col);
    }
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
}
