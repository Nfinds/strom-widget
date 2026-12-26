//! Small chart building blocks for History and Network: decimal & binary bar charts with
//! average line and hover tooltips, segmented switch, and the weekday x hour heatmap.

use crate::theme::{
    faint, font_semi, font_ui, ThemePalette, RADIUS_CONTROL, RADIUS_PILL, TYPE_SM, TYPE_XS,
};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2};

/// One bar. `label` is drawn under the bar (may be empty), `tip` shows on hover.
pub(crate) struct Bar {
    pub value: f64,
    pub label: String,
    pub tip: String,
    /// The bar of "now" (today, this hour): drawn in full color.
    pub current: bool,
    /// Lies in the future: drawn as an empty slot, no tooltip.
    pub future: bool,
}

/// Rounds a maximum up to a readable decimal axis ceiling (1, 2, 2.5, 5 x 10^n).
pub(crate) fn nice_ceiling(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        return 1.0;
    }
    let mag = 10f64.powf(v.log10().floor());
    for f in [1.0, 2.0, 2.5, 5.0, 10.0] {
        if f * mag >= v {
            return f * mag;
        }
    }
    10.0 * mag
}

/// Rounds a byte rate or data volume up to a clean binary base-2 ceiling (`step * 2^(10k)`),
/// so axes formatted with base-1024 `KB`/`MB`/`GB` display clean `8.0 MB/s`, `10.0 GB` ticks
/// instead of `9.5 MB/s` or `9.3 GB`.
pub(crate) fn nice_binary_ceiling(v: f64) -> f64 {
    if !v.is_finite() || v <= 1024.0 {
        return 1024.0;
    }
    let k = (v.log2() / 10.0).floor().max(1.0) as i32;
    let unit = 1024.0_f64.powi(k);
    let scaled = v / unit;
    for step in [
        1.0, 2.0, 4.0, 5.0, 8.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1024.0,
    ] {
        if step >= scaled {
            return step * unit;
        }
    }
    1024.0 * unit
}

/// Pure bounds-safe hover index mapper (guards empty bar slices and invalid slot widths).
pub(crate) fn hovered_bar_index(bar_count: usize, rel_x: f32, slot: f32) -> Option<usize> {
    if bar_count == 0 || !rel_x.is_finite() || !slot.is_finite() || slot <= 0.0 {
        return None;
    }
    let idx = (rel_x / slot).floor().max(0.0) as usize;
    Some(idx.min(bar_count - 1))
}

/// Draws a decimal-scaled bar chart (e.g. currency/cost in History).
pub(crate) fn bar_chart(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    bars: &[Bar],
    avg: Option<f64>,
    height: f32,
    color: Color32,
    axis: &dyn Fn(f64) -> String,
) {
    bar_chart_with_ceiling(ui, pal, bars, avg, height, color, axis, nice_ceiling);
}

/// Draws a binary-scaled bar chart (e.g. data volume in Network).
pub(crate) fn bar_chart_binary(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    bars: &[Bar],
    avg: Option<f64>,
    height: f32,
    color: Color32,
    axis: &dyn Fn(f64) -> String,
) {
    bar_chart_with_ceiling(ui, pal, bars, avg, height, color, axis, nice_binary_ceiling);
}

#[allow(clippy::too_many_arguments)]
fn bar_chart_with_ceiling(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    bars: &[Bar],
    avg: Option<f64>,
    height: f32,
    color: Color32,
    axis: &dyn Fn(f64) -> String,
    ceil_fn: fn(f64) -> f64,
) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    let painter = ui.painter_at(rect.expand2(Vec2::new(0.0, 16.0)));
    let has_labels = bars.iter().any(|b| !b.label.is_empty());
    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + 56.0, rect.top() + 8.0),
        Pos2::new(
            rect.right(),
            rect.bottom() - if has_labels { 16.0 } else { 2.0 },
        ),
    );
    let raw_max = bars
        .iter()
        .map(|b| b.value)
        .chain(avg)
        .filter(|v| v.is_finite())
        .fold(0.0_f64, f64::max);
    let max = ceil_fn(raw_max * 1.08);
    let y_of = |v: f64| plot.bottom() - (v / max).clamp(0.0, 1.0) as f32 * plot.height();

    let axis_col = faint(pal);
    for f in [0.0, 0.5, 1.0] {
        let y = y_of(max * f);
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, pal.rule),
        );
        painter.text(
            Pos2::new(plot.left() - 6.0, y),
            egui::Align2::RIGHT_CENTER,
            if f == 0.0 {
                "0".to_string()
            } else {
                axis(max * f)
            },
            font_ui(TYPE_XS),
            axis_col,
        );
    }

    let n = bars.len().max(1);
    let slot = plot.width() / n as f32;
    let gap = (slot * 0.25).min(3.0);
    let hovered = resp
        .hover_pos()
        .filter(|p| plot.expand2(Vec2::new(0.0, 4.0)).contains(*p))
        .and_then(|p| hovered_bar_index(bars.len(), p.x - plot.left(), slot));

    for (i, b) in bars.iter().enumerate() {
        let x0 = plot.left() + i as f32 * slot + gap * 0.5;
        let bar_w = (slot - gap).max(1.0);
        if b.future {
            let r = Rect::from_min_max(
                Pos2::new(x0, plot.bottom() - 2.0),
                Pos2::new(x0 + bar_w, plot.bottom()),
            );
            painter.rect_filled(r, Rounding::same(1.5), pal.input_ground);
        } else if b.value > 0.0 {
            let r = Rect::from_min_max(
                Pos2::new(x0, y_of(b.value).min(plot.bottom() - 1.5)),
                Pos2::new(x0 + bar_w, plot.bottom()),
            );
            let col = if b.current || hovered == Some(i) {
                color
            } else {
                color.gamma_multiply(0.55)
            };
            painter.rect_filled(
                r,
                Rounding {
                    nw: 3.0,
                    ne: 3.0,
                    sw: 0.0,
                    se: 0.0,
                },
                col,
            );
        }
        if !b.label.is_empty() {
            painter.text(
                Pos2::new(x0 + bar_w * 0.5, rect.bottom() - 6.0),
                egui::Align2::CENTER_CENTER,
                &b.label,
                font_ui(TYPE_XS),
                if b.current { pal.ink } else { axis_col },
            );
        }
    }

    if let Some(a) = avg.filter(|a| a.is_finite() && *a > 0.0) {
        let y = y_of(a);
        painter.extend(Shape::dashed_line(
            &[Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, pal.ink.gamma_multiply(0.45)),
            3.0,
            3.0,
        ));
        // Keep >= 4 px vertical clearance from the avg line, top 100% gridline, and 50% gridline.
        let mid_y = y_of(max * 0.5);
        let hits_top = y - plot.top() < 18.0;
        let hits_mid = y > mid_y && (y - mid_y) < 18.0;
        let room_below = plot.bottom() - y >= 18.0;
        let place_below = (hits_top || hits_mid) && room_below;
        let galley = painter.layout_no_wrap(
            tr!("\u{00d8} {}", "avg {}", axis(a)),
            font_semi(TYPE_XS),
            pal.ink_muted,
        );
        let gsize = galley.size();
        let top_left = if place_below {
            Pos2::new(plot.right() - 2.0 - gsize.x, y + 4.0)
        } else {
            Pos2::new(plot.right() - 2.0 - gsize.x, y - 4.0 - gsize.y)
        };
        let pill = Rect::from_min_size(top_left, gsize).expand2(Vec2::new(4.0, 1.5));
        painter.rect_filled(pill, Rounding::same(RADIUS_PILL), pal.card);
        painter.galley(top_left, galley, pal.ink_muted);
    }

    if let Some((i, b)) = hovered.and_then(|i| bars.get(i).map(|b| (i, b))) {
        if !b.future && !b.tip.is_empty() {
            let galley = painter.layout_no_wrap(b.tip.clone(), font_ui(TYPE_SM), pal.ink);
            let size = galley.size() + Vec2::new(14.0, 8.0);
            let cx = plot.left() + (i as f32 + 0.5) * slot;
            let bar_top = y_of(b.value).min(plot.bottom());
            let by = if bar_top - size.y - 6.0 >= rect.top() {
                bar_top - size.y - 6.0
            } else {
                rect.top()
            };
            let bx = (cx - size.x * 0.5).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
            let box_rect = Rect::from_min_size(Pos2::new(bx, by), size);
            let stroke = if pal.is_light {
                Stroke::new(1.0_f32, pal.rule)
            } else {
                Stroke::NONE
            };
            painter.rect(
                box_rect,
                Rounding::same(RADIUS_CONTROL),
                pal.hover,
                stroke,
            );
            painter.galley(box_rect.min + Vec2::new(7.0, 4.0), galley, pal.ink);
        }
    }
}

/// A borderless rounded capsule segmented switch drawn right-aligned in `row`;
/// returns the clicked index, if any.
pub(crate) fn segmented(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    row: Rect,
    id: &str,
    items: &[&str],
    selected: usize,
) -> Option<usize> {
    // Measure widths with semibold so toggling active state never shifts segment widths.
    let widths: Vec<f32> = items
        .iter()
        .map(|l| {
            let g = ui
                .painter()
                .layout_no_wrap(l.to_string(), font_semi(TYPE_SM), Color32::PLACEHOLDER);
            g.size().x + 16.0
        })
        .collect();
    let h = 24.0;
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let outer = Rect::from_min_size(
        Pos2::new(row.right() - total, row.center().y - h * 0.5),
        Vec2::new(total, h),
    );
    ui.painter()
        .rect_filled(outer, Rounding::same(RADIUS_PILL), pal.input_ground);
    let mut x = outer.left() + 2.0;
    let mut clicked = None;
    for (i, (label, bw)) in items.iter().zip(widths).enumerate() {
        let active = i == selected;
        let r = Rect::from_min_size(Pos2::new(x, outer.top() + 2.0), Vec2::new(bw, h - 4.0));
        let resp = ui
            .interact(r, egui::Id::new((id, i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if active {
            ui.painter()
                .rect_filled(r, Rounding::same(RADIUS_PILL), pal.hover);
        } else if resp.hovered() {
            ui.painter().rect_filled(
                r,
                Rounding::same(RADIUS_PILL),
                pal.hover.gamma_multiply(0.5),
            );
        }
        let font = if active {
            font_semi(TYPE_SM)
        } else {
            font_ui(TYPE_SM)
        };
        let fg = if active || resp.hovered() {
            pal.ink
        } else {
            pal.ink_muted
        };
        let g = ui.painter().layout_no_wrap((*label).to_string(), font, fg);
        let gs = g.size();
        ui.painter().galley(r.center() - gs * 0.5, g, fg);
        if resp.clicked() {
            clicked = Some(i);
        }
        x += bw;
    }
    clicked
}

/// Weekday x hour grid. `cells[weekday][hour]` is an average in W (weekday 0 = Monday).
pub(crate) fn heatmap(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    cells: &[[f64; 24]; 7],
    day_names: &[&str; 7],
    color: Color32,
) {
    let w = ui.available_width();
    let label_w = 24.0;
    let gap = 2.0;
    let cell = ((w - label_w) / 24.0 - gap).max(4.0);
    let height = 7.0 * (cell + gap) + 14.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, height), Sense::hover());
    let painter = ui.painter_at(rect.expand2(Vec2::new(0.0, 8.0)));
    let max = cells
        .iter()
        .flatten()
        .fold(0.0_f64, |a, b| a.max(*b))
        .max(1.0);
    let axis_col = faint(pal);
    let mut hover: Option<(usize, usize)> = None;

    for (d, row) in cells.iter().enumerate() {
        let y = rect.top() + d as f32 * (cell + gap);
        painter.text(
            Pos2::new(rect.left(), y + cell * 0.5),
            egui::Align2::LEFT_CENTER,
            day_names[d],
            font_ui(TYPE_XS),
            axis_col,
        );
        for (h, v) in row.iter().enumerate() {
            let x = rect.left() + label_w + h as f32 * (cell + gap);
            let r = Rect::from_min_size(Pos2::new(x, y), Vec2::splat(cell));
            let a = (*v / max) as f32;
            let fill = if *v <= 0.5 {
                pal.input_ground
            } else {
                color.gamma_multiply(0.18 + 0.82 * a)
            };
            painter.rect_filled(r, Rounding::same(3.0), fill);
            if resp.hover_pos().is_some_and(|p| r.contains(p)) {
                hover = Some((d, h));
                painter.rect_stroke(r, Rounding::same(3.0), Stroke::new(1.0_f32, pal.ink));
            }
        }
    }
    for h in [0usize, 6, 12, 18] {
        let x = rect.left() + label_w + h as f32 * (cell + gap);
        painter.text(
            Pos2::new(x, rect.bottom() - 6.0),
            egui::Align2::LEFT_CENTER,
            format!("{:02}", h),
            font_ui(TYPE_XS),
            axis_col,
        );
    }
    if let Some((d, h)) = hover {
        let txt = tr!(
            "{} {:02}:00 \u{00b7} \u{00d8} {:.0} W",
            "{} {:02}:00 \u{00b7} avg {:.0} W",
            day_names[d],
            h,
            cells[d][h]
        );
        let galley = painter.layout_no_wrap(txt, font_ui(TYPE_SM), pal.ink);
        let size = galley.size() + Vec2::new(14.0, 8.0);
        let x = rect.left() + label_w + h as f32 * (cell + gap);
        let cell_top = rect.top() + d as f32 * (cell + gap);
        let bx = (x - size.x * 0.5).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
        // Flip tooltip below top row(s) so it never covers the section heading above.
        let by = if cell_top - size.y - 4.0 >= rect.top() {
            cell_top - size.y - 4.0
        } else {
            cell_top + cell + 4.0
        };
        let box_rect = Rect::from_min_size(Pos2::new(bx, by), size);
        let stroke = if pal.is_light {
            Stroke::new(1.0_f32, pal.rule)
        } else {
            Stroke::NONE
        };
        painter.rect(
            box_rect,
            Rounding::same(RADIUS_CONTROL),
            pal.hover,
            stroke,
        );
        painter.galley(box_rect.min + Vec2::new(7.0, 4.0), galley, pal.ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_ceiling_produces_clean_base2_ticks() {
        let mib = 1_048_576.0;
        let gib = 1_073_741_824.0;
        assert_eq!(nice_binary_ceiling(0.0), 1024.0);
        assert_eq!(nice_binary_ceiling(102_400.0), 100.0 * 1024.0);
        assert_eq!(nice_binary_ceiling(6.0 * mib), 8.0 * mib);
        assert_eq!(nice_binary_ceiling(9.2 * mib), 10.0 * mib);
        assert_eq!(nice_binary_ceiling(8.5 * gib), 10.0 * gib);
        assert_eq!(nice_binary_ceiling(f64::NAN), 1024.0);
    }

    #[test]
    fn decimal_ceiling_handles_steps_and_invalid_inputs() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(-10.0), 1.0);
        assert_eq!(nice_ceiling(f64::NAN), 1.0);
        assert!((nice_ceiling(0.3) - 0.5).abs() < 1e-9);
        assert!((nice_ceiling(1.2) - 2.0).abs() < 1e-9);
        assert!((nice_ceiling(2.4) - 2.5).abs() < 1e-9);
        assert!((nice_ceiling(4.8) - 5.0).abs() < 1e-9);
        assert!((nice_ceiling(8.5) - 10.0).abs() < 1e-9);
        assert!((nice_ceiling(125.0) - 200.0).abs() < 1e-9);
    }

    #[test]
    fn empty_slice_hover_index_never_panics_and_clamps_bounds() {
        assert_eq!(hovered_bar_index(0, 12.0, 10.0), None);
        assert_eq!(hovered_bar_index(5, 12.0, 0.0), None);
        assert_eq!(hovered_bar_index(5, f32::NAN, 10.0), None);
        assert_eq!(hovered_bar_index(5, -4.0, 10.0), Some(0));
        assert_eq!(hovered_bar_index(5, 25.0, 10.0), Some(2));
        assert_eq!(hovered_bar_index(5, 999.0, 10.0), Some(4));
    }
}
