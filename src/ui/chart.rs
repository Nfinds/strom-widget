//! The interactive power chart: range switcher, X-axis timestamps, dashed average line,
//! smooth vertical alpha area gradient, peak marker dot & pill, high-contrast spike overlay,
//! and hover crosshair with CPU/GPU/cost breakdown.

use crate::format::{fmt_clock, fmt_money_ct};
use crate::i18n::t;
use crate::session::{now_ms, Spike};
use crate::theme::{
    draw_gradient_bar, faint, is_brand, load_color, ThemePalette, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::{ChartPoint, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2,
};

/// Width of one bar/sample column in points.
const COL_W: f32 = 4.5;

#[derive(Clone, Copy)]
struct ChartBucket {
    t: u64,
    w: f64,
    cpu: Option<f64>,
    gpu: Option<f64>,
}

/// Computes a clean Y-axis ceiling strictly from the displayed points (fixes frozen-chart scaling).
pub(crate) fn chart_max_scale(points: &[ChartPoint]) -> f64 {
    let peak = points
        .iter()
        .map(|p| p.w)
        .filter(|w| w.is_finite() && *w >= 0.0)
        .fold(0.0_f64, f64::max);
    (((peak * 1.12) / 100.0).ceil() * 100.0).max(200.0)
}

impl StromWidgetApp {
    /// Renders the interactive power chart with configurable height and optional left header label.
    pub(crate) fn render_chart_with_options(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        chart_h: f32,
        left_label: Option<&str>,
        mono_label: bool,
    ) {
        let hdr_w = ui.available_width();
        let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(hdr_w, 24.0), Sense::hover());
        let cy = hdr_rect.center().y;

        let title = if let Some(ref fz) = self.frozen_chart {
            fz.label.clone()
        } else if let Some(lbl) = left_label {
            lbl.to_string()
        } else {
            t("Leistungsverlauf", "Power curve").to_string()
        };
        let title_font = if mono_label {
            FontId::monospace(TYPE_SM)
        } else {
            FontId::proportional(TYPE_MD)
        };
        let title_col = if mono_label { pal.ink_muted } else { pal.ink };
        ui.painter().text(
            Pos2::new(hdr_rect.left(), cy),
            egui::Align2::LEFT_CENTER,
            title,
            title_font,
            title_col,
        );

        // A frozen session chart has no range to pick.
        if self.frozen_chart.is_none() {
            let seg_items: [(u64, &str); 3] = [(900, "15m"), (3600, "1h"), (0, "Session")];
            let galleys: Vec<_> = seg_items
                .iter()
                .map(|(_, l)| {
                    ui.painter().layout_no_wrap(
                        l.to_string(),
                        FontId::monospace(TYPE_XS),
                        Color32::PLACEHOLDER,
                    )
                })
                .collect();
            let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 14.0).collect();
            let seg_h = 22.0;
            let total_w: f32 = widths.iter().sum::<f32>() + 4.0;
            let seg_outer = Rect::from_min_size(
                Pos2::new(hdr_rect.right() - total_w, cy - seg_h * 0.5),
                Vec2::new(total_w, seg_h),
            );
            ui.painter().rect(
                seg_outer,
                Rounding::same(6.0),
                pal.ground,
                Stroke::new(1.0_f32, pal.rule),
            );

            let mut sx = seg_outer.left() + 2.0;
            for (((secs, _), galley), bw) in seg_items.iter().zip(galleys).zip(widths) {
                let active = self.chart_range_s == *secs;
                let btn_rect = Rect::from_min_size(
                    Pos2::new(sx, cy - (seg_h - 4.0) * 0.5),
                    Vec2::new(bw, seg_h - 4.0),
                );
                let resp = ui
                    .interact(btn_rect, egui::Id::new(("chart_seg", *secs)), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if active {
                    ui.painter()
                        .rect_filled(btn_rect, Rounding::same(4.5), pal.hover);
                }
                let gs = galley.size();
                ui.painter().galley(
                    btn_rect.center() - gs * 0.5,
                    galley,
                    if active || resp.hovered() {
                        pal.ink
                    } else {
                        pal.ink_muted
                    },
                );
                if resp.clicked() {
                    self.chart_range_s = *secs;
                }
                sx += bw;
            }
        }

        ui.add_space(5.0);
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), chart_h), Sense::hover());
        self.draw_history_chart(ui.painter(), rect, resp.hover_pos(), pal);
    }

    fn draw_history_chart(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        hover: Option<Pos2>,
        pal: &ThemePalette,
    ) {
        let now = now_ms();
        let (pts, from, to, spikes): (Vec<ChartPoint>, u64, u64, Vec<Spike>) =
            if let Some(ref fz) = self.frozen_chart {
                (fz.points.clone(), fz.from, fz.to, fz.spikes.clone())
            } else {
                let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
                if self.chart_range_s == 0 {
                    let p: Vec<ChartPoint> = if mgr.s.minutes.len() * 30 > mgr.live.len() {
                        mgr.s
                            .minutes
                            .iter()
                            .map(|m| {
                                let n = m.n.max(1) as f64;
                                ChartPoint {
                                    t: m.t + 30_000,
                                    w: m.avg_w(),
                                    cpu: Some(if m.avg.is_some() { m.cpu } else { m.cpu / n }),
                                    gpu: Some(if m.avg.is_some() { m.gpu } else { m.gpu / n }),
                                }
                            })
                            .collect()
                    } else {
                        mgr.live
                            .iter()
                            .map(|s| ChartPoint {
                                t: s.t,
                                w: s.w,
                                cpu: Some(s.cpu),
                                gpu: Some(s.gpu),
                            })
                            .collect()
                    };
                    (p, mgr.s.start, now, mgr.s.spikes.clone())
                } else {
                    let from_t = now.saturating_sub(self.chart_range_s * 1000);
                    let p: Vec<ChartPoint> = mgr
                        .live
                        .iter()
                        .filter(|s| s.t >= from_t)
                        .map(|s| ChartPoint {
                            t: s.t,
                            w: s.w,
                            cpu: Some(s.cpu),
                            gpu: Some(s.gpu),
                        })
                        .collect();
                    (p, from_t, now, mgr.s.spikes.clone())
                }
            };

        if pts.is_empty() {
            painter.rect(
                rect.shrink(1.0),
                Rounding::same(7.0),
                pal.input_ground.gamma_multiply(0.45),
                Stroke::new(1.0_f32, pal.rule),
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t(
                    "Warte auf erste Messpunkte ...",
                    "Waiting for first power samples ...",
                ),
                FontId::proportional(TYPE_SM),
                pal.ink_faint,
            );
            return;
        }

        let gutter = 32.0;
        let x_axis_h = 15.0;
        let plot_rect = Rect::from_min_max(
            Pos2::new(rect.left() + gutter, rect.top() + 8.0),
            Pos2::new(rect.right(), rect.bottom() - x_axis_h),
        );

        // Strictly compute Y-axis scale from the displayed points (fixes frozen-chart peak bug).
        let max_scale = chart_max_scale(&pts);
        let step = if max_scale > 800.0 {
            400.0
        } else if max_scale > 400.0 {
            200.0
        } else {
            100.0
        };
        let axis_col = faint(pal);
        let y_of = |w: f64| {
            plot_rect.bottom() - (w / max_scale).clamp(0.0, 1.0) as f32 * plot_rect.height()
        };

        let mut v = 0.0;
        while v <= max_scale + 0.5 {
            let y = y_of(v);
            painter.line_segment(
                [Pos2::new(plot_rect.left(), y), Pos2::new(plot_rect.right(), y)],
                Stroke::new(1.0_f32, pal.rule),
            );
            painter.text(
                Pos2::new(rect.left(), y),
                egui::Align2::LEFT_CENTER,
                format!("{:.0}", v),
                FontId::monospace(TYPE_XS),
                axis_col,
            );
            v += step;
        }

        let span = (to.saturating_sub(from)).max(1) as f64;
        let mid_t = from + (span * 0.5) as u64;

        // X-axis start / mid / end timestamps in tabular monospace.
        let x_label_y = rect.bottom() - 5.0;
        painter.text(
            Pos2::new(plot_rect.left(), x_label_y),
            egui::Align2::LEFT_CENTER,
            fmt_clock(from),
            FontId::monospace(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot_rect.center().x, x_label_y),
            egui::Align2::CENTER_CENTER,
            fmt_clock(mid_t),
            FontId::monospace(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot_rect.right(), x_label_y),
            egui::Align2::RIGHT_CENTER,
            if self.frozen_chart.is_none() {
                t("jetzt", "now").to_string()
            } else {
                fmt_clock(to)
            },
            FontId::monospace(TYPE_XS),
            axis_col,
        );

        // Distinct high-contrast spike overlay (never blends into emerald brand fill).
        for sp in &spikes {
            if sp.end < from || sp.start > to {
                continue;
            }
            let f0 = ((sp.start.saturating_sub(from)) as f64 / span).clamp(0.0, 1.0) as f32;
            let f1 = ((sp.end.saturating_sub(from)) as f64 / span).clamp(0.0, 1.0) as f32;
            let x0 = plot_rect.left() + f0 * plot_rect.width();
            let x1 = (plot_rect.left() + f1 * plot_rect.width()).max(x0 + 3.0);
            let spike_base = if is_brand() {
                pal.warn
            } else {
                load_color(sp.peak, pal)
            };
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x0, plot_rect.top()),
                    Pos2::new(x1, plot_rect.bottom()),
                ),
                0.0,
                spike_base.gamma_multiply(if pal.is_light { 0.16 } else { 0.18 }),
            );
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x0, plot_rect.top()),
                    Pos2::new(x1, plot_rect.top() + 2.0),
                ),
                0.0,
                spike_base,
            );
        }

        let nb = (plot_rect.width() / COL_W).floor().max(1.0) as usize;
        let mut buckets: Vec<Option<ChartBucket>> = vec![None; nb];
        for pt in &pts {
            if pt.t < from || pt.t > to || !pt.w.is_finite() {
                continue;
            }
            let idx = (((pt.t - from) as f64 / span) * (nb as f64)).floor() as usize;
            let idx = idx.min(nb - 1);
            let replace = buckets[idx].is_none_or(|prev| pt.w >= prev.w);
            if replace {
                buckets[idx] = Some(ChartBucket {
                    t: pt.t,
                    w: pt.w,
                    cpu: pt.cpu,
                    gpu: pt.gpu,
                });
            }
        }

        let mut sum_w = 0.0_f64;
        let mut count_b = 0usize;
        let mut peak_bucket: Option<(usize, ChartBucket)> = None;
        for (i, b) in buckets.iter().enumerate() {
            if let Some(bk) = *b {
                sum_w += bk.w;
                count_b += 1;
                if peak_bucket.is_none_or(|(_, prev)| bk.w > prev.w) {
                    peak_bucket = Some((i, bk));
                }
            }
        }

        // Semantic curve tint in Nativ+ skins: coral-red on live high-watt alert, amber on battery, emerald normal.
        let live_alert = self.frozen_chart.is_none()
            && self.high_watt_alert_active
            && self.settings.high_watt_alert_w > 0.0;
        let live_battery = self.frozen_chart.is_none() && self.reading.battery.on_battery;
        let curve_col = if live_alert {
            pal.danger
        } else if live_battery {
            pal.warn
        } else {
            pal.action
        };

        if is_brand() {
            let mut runs: Vec<Vec<Pos2>> = Vec::new();
            let mut last_i: Option<usize> = None;
            for (i, val) in buckets.iter().enumerate() {
                let Some(bk) = *val else { continue };
                let p = Pos2::new(
                    plot_rect.left() + (i as f32 + 0.5) * COL_W,
                    y_of(bk.w).min(plot_rect.bottom() - 1.5),
                );
                match last_i {
                    Some(li) if i - li <= 3 => {
                        if let Some(run) = runs.last_mut() {
                            run.push(p);
                        } else {
                            runs.push(vec![p]);
                        }
                    }
                    _ => runs.push(vec![p]),
                }
                last_i = Some(i);
            }
            // Razor-sharp vertical alpha gradient (curve -> transparent baseline).
            let top_fill = curve_col.gamma_multiply(if pal.is_light { 0.22 } else { 0.28 });
            let bot_fill = Color32::TRANSPARENT;
            for run in &runs {
                if run.len() >= 2 {
                    let mut mesh = egui::epaint::Mesh::default();
                    for pair in run.windows(2) {
                        let i0 = mesh.vertices.len() as u32;
                        mesh.colored_vertex(pair[0], top_fill);
                        mesh.colored_vertex(pair[1], top_fill);
                        mesh.colored_vertex(Pos2::new(pair[1].x, plot_rect.bottom()), bot_fill);
                        mesh.colored_vertex(Pos2::new(pair[0].x, plot_rect.bottom()), bot_fill);
                        mesh.add_triangle(i0, i0 + 1, i0 + 2);
                        mesh.add_triangle(i0, i0 + 2, i0 + 3);
                    }
                    painter.add(Shape::Mesh(mesh));
                    painter.add(Shape::line(run.clone(), Stroke::new(2.0_f32, curve_col)));
                } else if let Some(&only) = run.first() {
                    painter.circle_filled(only, 2.5, curve_col);
                }
            }
            if let Some(p) = runs.last().and_then(|r| r.last()) {
                painter.circle(*p, 3.0, pal.ground, Stroke::new(1.8_f32, curve_col));
            }
        } else {
            for (i, val) in buckets.iter().enumerate() {
                if let Some(bk) = *val {
                    let bh = (bk.w / max_scale).clamp(0.03, 1.0) as f32 * plot_rect.height();
                    let x = plot_rect.left() + (i as f32) * COL_W;
                    draw_gradient_bar(
                        painter,
                        Rect::from_min_max(
                            Pos2::new(x, plot_rect.bottom() - bh),
                            Pos2::new(x + COL_W - 1.2, plot_rect.bottom()),
                        ),
                        load_color(bk.w, pal),
                    );
                }
            }
        }

        // Horizontal dashed average line across filled buckets.
        if count_b >= 2 {
            let avg_w = sum_w / count_b as f64;
            let avg_y = y_of(avg_w);
            painter.extend(Shape::dashed_line(
                &[
                    Pos2::new(plot_rect.left(), avg_y),
                    Pos2::new(plot_rect.right(), avg_y),
                ],
                Stroke::new(1.0_f32, pal.ink_muted.gamma_multiply(0.65)),
                3.0,
                3.0,
            ));
            painter.text(
                Pos2::new(plot_rect.right() - 2.0, avg_y - 2.0),
                egui::Align2::RIGHT_BOTTOM,
                tr!("\u{00d8} {:.0} W", "avg {:.0} W", avg_w),
                FontId::monospace(TYPE_XS),
                pal.ink_muted,
            );
        }

        // Check interactive hover first so the static peak pill yields cleanly during scrubbing.
        let hovered_bucket = hover.filter(|p| plot_rect.contains(*p)).and_then(|p| {
            let at = ((p.x - plot_rect.left()) / COL_W).floor() as isize;
            (0..=4)
                .flat_map(|d| [at - d, at + d])
                .filter(|i| *i >= 0 && (*i as usize) < nb)
                .find_map(|i| buckets[i as usize].map(|bk| (i as usize, bk)))
        });

        // Peak marker dot + numeric pill (shown when not hovering over the chart).
        if let Some((pi, pbk)) = peak_bucket {
            if pbk.w > 1.0 {
                let px = plot_rect.left() + (pi as f32 + 0.5) * COL_W;
                let py_min = plot_rect.top() + 2.0;
                let py_max = (plot_rect.bottom() - 2.0).max(py_min);
                let py = y_of(pbk.w).clamp(py_min, py_max);
                let peak_col = if is_brand() {
                    pal.warn
                } else {
                    load_color(pbk.w, pal)
                };
                painter.circle(Pos2::new(px, py), 3.2, pal.ground, Stroke::new(1.8_f32, peak_col));

                if hovered_bucket.is_none() {
                    let pill_g = painter.layout_no_wrap(
                        format!("{:.0} W", pbk.w),
                        FontId::monospace(TYPE_XS),
                        pal.ink,
                    );
                    let ps = pill_g.size() + Vec2::new(8.0, 3.0);
                    let bx = (px - ps.x * 0.5)
                        .clamp(plot_rect.left(), (plot_rect.right() - ps.x).max(plot_rect.left()));
                    let by = if py - ps.y - 5.0 >= rect.top() {
                        py - ps.y - 5.0
                    } else {
                        py + 6.0
                    };
                    let pill_rect = Rect::from_min_size(Pos2::new(bx, by), ps);
                    painter.rect(
                        pill_rect,
                        Rounding::same(4.0),
                        pal.input_ground,
                        Stroke::new(1.0_f32, pal.rule_strong),
                    );
                    painter.galley(pill_rect.min + Vec2::new(4.0, 1.5), pill_g, pal.ink);
                }
            }
        }

        // Interactive hover crosshair + tabular nearest-bucket breakdown tooltip.
        let Some((i, bk)) = hovered_bucket else {
            return;
        };
        let x = plot_rect.left() + (i as f32 + 0.5) * COL_W;
        let y_min = plot_rect.top() + 2.0;
        let y_max = (plot_rect.bottom() - 2.0).max(y_min);
        let y = y_of(bk.w).clamp(y_min, y_max);
        painter.line_segment(
            [Pos2::new(x, plot_rect.top()), Pos2::new(x, plot_rect.bottom())],
            Stroke::new(1.0_f32, pal.ink_muted.gamma_multiply(0.65)),
        );
        painter.circle(
            Pos2::new(x, y),
            3.5,
            pal.ground,
            Stroke::new(1.8_f32, if is_brand() { curve_col } else { load_color(bk.w, pal) }),
        );

        let ct_h = (bk.w / 1000.0) * self.settings.price_ct;
        let cost_h = format!("{}/h", fmt_money_ct(ct_h));
        let tip = match (bk.cpu, bk.gpu) {
            (Some(c), Some(g)) if c > 0.0 || g > 0.0 => format!(
                "{} \u{00b7} {:.0} W \u{00b7} CPU {:.0} W \u{00b7} GPU {:.0} W \u{00b7} {}",
                fmt_clock(bk.t),
                bk.w,
                c,
                g,
                cost_h
            ),
            _ => format!("{} \u{00b7} {:.0} W \u{00b7} {}", fmt_clock(bk.t), bk.w, cost_h),
        };
        let label = painter.layout_no_wrap(tip, FontId::monospace(TYPE_SM), pal.ink);
        let ls = label.size() + Vec2::new(10.0, 6.0);
        let bx = (x - ls.x * 0.5).clamp(rect.left(), (rect.right() - ls.x).max(rect.left()));
        let by = if y - ls.y - 8.0 >= rect.top() {
            y - ls.y - 8.0
        } else {
            (y + 8.0).min(plot_rect.bottom() - ls.y)
        };
        let box_rect = Rect::from_min_size(Pos2::new(bx, by), ls);
        painter.rect(
            box_rect,
            Rounding::same(5.0),
            pal.hover,
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        painter.galley(box_rect.min + Vec2::new(5.0, 3.0), label, pal.ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_max_scale_uses_displayed_points_not_global_state() {
        let pts = vec![
            ChartPoint { t: 1000, w: 120.0, cpu: Some(40.0), gpu: Some(25.0) },
            ChartPoint { t: 2000, w: 580.0, cpu: Some(110.0), gpu: Some(360.0) },
        ];
        // 580 * 1.12 = 649.6 -> ceil to 700
        assert!((chart_max_scale(&pts) - 700.0).abs() < 1e-6);

        let low = vec![ChartPoint { t: 1000, w: 80.0, cpu: None, gpu: None }];
        assert!((chart_max_scale(&low) - 200.0).abs() < 1e-6);
    }
}
