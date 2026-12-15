//! Network tab: download/upload now with interactive 15-minute gap-aware sparkline,
//! binary-scaled data volume bars per day, records, and active connection.

use crate::daybook::{self, days_in_month, month_before, month_start, DayStats};
use crate::format::{fmt_clock, fmt_rate, fmt_short_date, fmt_volume};
use crate::i18n::t;
use crate::session::now_ms;
use crate::theme::{faint, kpi, section_title, ThemePalette, TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS};
use crate::ui::bars::{bar_chart_binary, nice_binary_ceiling, segmented, Bar};
use crate::StromWidgetApp;
use chrono::{Datelike, Duration as Days};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Shape, Stroke, Vec2};

/// Maximum timestamp gap (ms) before breaking the live network polyline.
const NET_GAP_MS: u64 = 10_000;

/// Splits chronological `(t_ms, rx, tx)` points into contiguous segments separated by gaps `> 10 s`.
pub(crate) fn split_net_segments(pts: &[(u64, f64, f64)]) -> Vec<&[(u64, f64, f64)]> {
    let mut segs = Vec::new();
    let mut start = 0;
    for i in 1..pts.len() {
        if pts[i].0.saturating_sub(pts[i - 1].0) > NET_GAP_MS {
            if i > start {
                segs.push(&pts[start..i]);
            }
            start = i;
        }
    }
    if start < pts.len() {
        segs.push(&pts[start..]);
    }
    segs
}

impl StromWidgetApp {
    pub(crate) fn render_tab_net(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        // 1. Now: two big tabular figures and the interactive 15-minute speed chart.
        ui.columns(2, |cols| {
            for (i, (lbl, v, col)) in [
                (
                    t("\u{2193} Download jetzt", "\u{2193} Download now"),
                    self.sys_view.down,
                    pal.net_down,
                ),
                (
                    t("\u{2191} Upload jetzt", "\u{2191} Upload now"),
                    self.sys_view.up,
                    pal.net_up,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let ui = &mut cols[i];
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(lbl)
                        .font(FontId::proportional(TYPE_SM))
                        .color(col),
                );
                ui.label(
                    RichText::new(fmt_rate(v))
                        .font(FontId::monospace(TYPE_XL))
                        .strong()
                        .color(pal.ink),
                );
            }
        });
        ui.add_space(6.0);
        self.draw_net_lines(ui, pal);
        ui.add_space(18.0);

        // 2. Volume per day (binary base-2 axis).
        let today = daybook::today();
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(row.left(), row.center().y),
            egui::Align2::LEFT_CENTER,
            t("Datenmenge", "Data volume"),
            FontId::proportional(TYPE_MD),
            pal.ink_muted,
        );
        if let Some(i) = segmented(
            ui,
            pal,
            row,
            "net_period",
            &[t("Woche", "Week"), t("Monat", "Month")],
            self.net_month as usize,
        ) {
            self.net_month = i == 1;
        }
        ui.add_space(8.0);

        let (from, prev_from, prev_to) = if self.net_month {
            let first = month_start(today);
            let pf = month_start(month_before(today));
            (first, pf, month_before(today))
        } else {
            let f = today - Days::days(6);
            (f, f - Days::days(7), f - Days::days(1))
        };
        let to = if self.net_month {
            month_start(today) + Days::days(days_in_month(today) as i64 - 1)
        } else {
            today
        };
        let (span, cur, prev, t_day, bars, busiest) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let book = &mgr.days;
            let empty = DayStats::default();
            let counted_from = book.first_net_day(from, today).unwrap_or(from);
            let span = (today - counted_from).num_days() as f64 + 1.0;
            let cur = book.total(from, today);
            let prev = book.total(prev_from, prev_to);
            let t_day = book.day(today).cloned().unwrap_or(empty.clone());
            let n = (to - from).num_days() + 1;
            let bars: Vec<Bar> = (0..n)
                .map(|i| {
                    let day = from + Days::days(i);
                    let s = book.day(day).unwrap_or(&empty);
                    let label = if self.net_month {
                        if day.day() == 1 || day.day().is_multiple_of(5) {
                            day.day().to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        fmt_short_date(day)
                    };
                    Bar {
                        value: s.rx + s.tx,
                        label,
                        tip: format!(
                            "{} \u{00b7} \u{2193} {} \u{00b7} \u{2191} {}",
                            fmt_short_date(day),
                            fmt_volume(s.rx),
                            fmt_volume(s.tx)
                        ),
                        current: day == today,
                        future: day > today,
                    }
                })
                .collect();
            let busiest = book.busiest_net_day(from, today);
            (span, cur, prev, t_day, bars, busiest)
        };
        let cur_vol = cur.rx + cur.tx;
        let prev_vol = prev.rx + prev.tx;
        let (vs_txt, vs_col) = if prev_vol > 0.0 {
            let pct = (cur_vol - prev_vol) / prev_vol * 100.0;
            let sign = if pct >= 0.0 { "+" } else { "\u{2212}" };
            (
                tr!(
                    "{}{:.0} % zum {}",
                    "{}{:.0} % vs. {}",
                    sign,
                    pct.abs(),
                    if self.net_month {
                        t("Vormonat", "last month")
                    } else {
                        t("Vorwoche", "week before")
                    }
                ),
                Some(faint(pal)),
            )
        } else {
            (String::new(), None)
        };
        ui.columns(3, |cols| {
            kpi(
                &mut cols[0],
                pal,
                t("Heute", "Today"),
                &fmt_volume(t_day.rx + t_day.tx),
                &format!(
                    "\u{2193} {} \u{00b7} \u{2191} {}",
                    fmt_volume(t_day.rx),
                    fmt_volume(t_day.tx)
                ),
                None,
            );
            kpi(
                &mut cols[1],
                pal,
                t("\u{00d8} pro Tag", "Avg per day"),
                &fmt_volume(cur_vol / span),
                "",
                None,
            );
            kpi(
                &mut cols[2],
                pal,
                if self.net_month {
                    t("Monat bisher", "Month so far")
                } else {
                    t("7 Tage", "7 days")
                },
                &fmt_volume(cur_vol),
                &vs_txt,
                vs_col,
            );
        });
        ui.add_space(12.0);
        bar_chart_binary(
            ui,
            pal,
            &bars,
            Some(cur_vol / span),
            110.0,
            pal.net_down,
            &fmt_volume,
        );
        ui.add_space(18.0);

        // 3. Records within the shown period.
        section_title(
            ui,
            pal,
            t("Rekorde", "Records"),
            if self.net_month {
                t("diesen Monat", "this month")
            } else {
                t("7 Tage", "7 days")
            },
        );
        let mut any = false;
        if cur.peak_rx > 0.0 {
            any = true;
            let peak_date = chrono::DateTime::from_timestamp_millis(cur.peak_rx_t as i64)
                .map(|d| d.with_timezone(&chrono::Local).date_naive())
                .unwrap_or(today);
            self.record_row(
                ui,
                pal,
                pal.net_down,
                t("Schnellster Download", "Fastest download"),
                &format!("{} \u{00b7} {}", fmt_short_date(peak_date), fmt_clock(cur.peak_rx_t)),
                &fmt_rate(cur.peak_rx),
            );
        }
        if let Some((day, vol)) = busiest {
            any = true;
            self.record_row(
                ui,
                pal,
                pal.net_up,
                t("Meiste Daten an einem Tag", "Most data in one day"),
                &fmt_short_date(day),
                &fmt_volume(vol),
            );
        }
        if !any {
            ui.label(
                RichText::new(t(
                    "Noch keine Netzdaten. Sie werden ab jetzt jede Minute mitgeschrieben.",
                    "No network data yet. It is recorded every minute from now on.",
                ))
                .font(FontId::proportional(TYPE_SM))
                .color(pal.ink_muted),
            );
        }
        ui.add_space(16.0);

        // 4. Connection and a note on what is not measured.
        if !self.sys_view.net_if.is_empty() {
            section_title(ui, pal, t("Verbindung", "Connection"), "");
            ui.label(
                RichText::new(&self.sys_view.net_if)
                    .font(FontId::proportional(TYPE_MD))
                    .color(pal.ink),
            );
            ui.add_space(12.0);
        }
        ui.label(
            RichText::new(t(
                "Verbrauch pro Programm br\u{00e4}uchte Admin-Rechte (Ereignisprotokoll des Kernels); das Widget l\u{00e4}uft bewusst ohne.",
                "Usage per program would need admin rights (kernel event tracing); the widget deliberately runs without.",
            ))
            .font(FontId::proportional(TYPE_SM))
            .color(faint(pal)),
        );
    }

    fn record_row(
        &self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        dot: Color32,
        title: &str,
        sub: &str,
        value: &str,
    ) {
        let (row, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
        ui.painter()
            .circle_filled(Pos2::new(row.left() + 4.0, row.center().y), 3.5, dot);
        ui.painter().text(
            Pos2::new(row.left() + 16.0, row.center().y - 7.5),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::proportional(TYPE_MD),
            pal.ink,
        );
        ui.painter().text(
            Pos2::new(row.left() + 16.0, row.center().y + 8.0),
            egui::Align2::LEFT_CENTER,
            sub,
            FontId::monospace(TYPE_XS),
            pal.ink_muted,
        );
        ui.painter().text(
            Pos2::new(row.right(), row.center().y),
            egui::Align2::RIGHT_CENTER,
            value,
            FontId::monospace(TYPE_MD),
            pal.ink,
        );
    }

    /// Download and upload of the last 15 minutes with binary axis ticks, gap breaking (`dt > 10 s`),
    /// and interactive hover crosshair showing timestamp + Down/Up speed.
    fn draw_net_lines(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
        let painter = ui.painter();
        let plot = Rect::from_min_max(
            Pos2::new(rect.left() + 58.0, rect.top() + 8.0),
            Pos2::new(rect.right(), rect.bottom() - 15.0),
        );
        let now = now_ms();
        let from = now.saturating_sub(15 * 60 * 1000);
        let pts: Vec<(u64, f64, f64)> = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.live
                .iter()
                .filter(|s| s.t >= from)
                .map(|s| (s.t, s.rx, s.tx))
                .collect()
        };
        let peak = pts.iter().map(|p| p.1.max(p.2)).fold(0.0_f64, f64::max);
        // Binary base-2 ceiling, minimum 100 KiB/s so idle traffic stays calm at the bottom.
        let max = nice_binary_ceiling((peak * 1.1).max(102_400.0));
        let axis_col = faint(pal);
        for f in [0.0, 0.5, 1.0] {
            let y = plot.bottom() - f * plot.height();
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
                    fmt_rate(max * f as f64)
                },
                FontId::monospace(TYPE_XS),
                axis_col,
            );
        }
        let mid_t = from + (15 * 60 * 1000) / 2;
        painter.text(
            Pos2::new(plot.left(), rect.bottom() - 5.0),
            egui::Align2::LEFT_CENTER,
            fmt_clock(from),
            FontId::monospace(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot.center().x, rect.bottom() - 5.0),
            egui::Align2::CENTER_CENTER,
            fmt_clock(mid_t),
            FontId::monospace(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot.right(), rect.bottom() - 5.0),
            egui::Align2::RIGHT_CENTER,
            t("jetzt", "now"),
            FontId::monospace(TYPE_XS),
            axis_col,
        );
        if pts.is_empty() {
            return;
        }
        let span = 15.0 * 60.0 * 1000.0;
        let to_pos = |t: u64, v: f64| {
            Pos2::new(
                plot.left() + ((t.saturating_sub(from)) as f64 / span).clamp(0.0, 1.0) as f32 * plot.width(),
                plot.bottom() - (v / max).clamp(0.0, 1.0) as f32 * plot.height(),
            )
        };

        // Draw contiguous segments so sleep/restart gaps > 10 s break cleanly.
        for seg in split_net_segments(&pts) {
            if seg.len() < 2 {
                let p = seg[0];
                painter.circle_filled(to_pos(p.0, p.2), 1.8, pal.net_up);
                painter.circle_filled(to_pos(p.0, p.1), 2.0, pal.net_down);
                continue;
            }
            let up: Vec<Pos2> = seg.iter().map(|p| to_pos(p.0, p.2)).collect();
            let down: Vec<Pos2> = seg.iter().map(|p| to_pos(p.0, p.1)).collect();
            painter.add(Shape::line(up, Stroke::new(1.4_f32, pal.net_up)));
            painter.add(Shape::line(down, Stroke::new(1.7_f32, pal.net_down)));
        }

        // Interactive hover crosshair + timestamp & Down/Up speed tooltip.
        let Some(pos) = resp.hover_pos().filter(|p| plot.contains(*p)) else {
            return;
        };
        let frac = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
        let target_t = from + (frac * span) as u64;
        let Some(&(t_ms, rx, tx)) = pts.iter().min_by_key(|p| p.0.abs_diff(target_t)) else {
            return;
        };
        let x = to_pos(t_ms, 0.0).x;
        if (x - pos.x).abs() > 28.0 {
            return;
        }
        let y_down = to_pos(t_ms, rx).y;
        let y_up = to_pos(t_ms, tx).y;
        painter.line_segment(
            [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
            Stroke::new(1.0_f32, pal.ink_muted.gamma_multiply(0.6)),
        );
        painter.circle(
            Pos2::new(x, y_up),
            2.8,
            pal.ground,
            Stroke::new(1.5_f32, pal.net_up),
        );
        painter.circle(
            Pos2::new(x, y_down),
            3.2,
            pal.ground,
            Stroke::new(1.6_f32, pal.net_down),
        );

        let tip = format!(
            "{} \u{00b7} \u{2193} {} \u{00b7} \u{2191} {}",
            fmt_clock(t_ms),
            fmt_rate(rx),
            fmt_rate(tx)
        );
        let galley = painter.layout_no_wrap(tip, FontId::monospace(TYPE_SM), pal.ink);
        let size = galley.size() + Vec2::new(10.0, 6.0);
        let bx = (x - size.x * 0.5).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
        let top_y = y_down.min(y_up);
        let by = if top_y - size.y - 8.0 >= rect.top() {
            top_y - size.y - 8.0
        } else {
            (top_y + 8.0).min(plot.bottom() - size.y)
        };
        let box_rect = Rect::from_min_size(Pos2::new(bx, by), size);
        painter.rect(
            box_rect,
            Rounding::same(5.0),
            pal.hover,
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        painter.galley(box_rect.min + Vec2::new(5.0, 3.0), galley, pal.ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_segments_break_on_gaps_over_10_seconds() {
        let pts = vec![
            (1_000, 100.0, 10.0),
            (3_000, 120.0, 12.0),
            (5_000, 140.0, 14.0),
            // 25 s gap -> must start new segment
            (30_000, 200.0, 20.0),
            (32_000, 210.0, 22.0),
        ];
        let segs = split_net_segments(&pts);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].len(), 3);
        assert_eq!(segs[1].len(), 2);
    }
}
