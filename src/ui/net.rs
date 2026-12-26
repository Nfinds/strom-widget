//! Network tab: download/upload now with filled emerald area gradient + sky-blue upload curve,
//! gap-aware segmentation (`dt > 10 s`), binary-scaled daily volume bars, records, and adaptive
//! 2-column Cockpit layout.

use crate::daybook::{self, days_in_month, month_before, month_start, DayStats};
use crate::format::{fmt_clock, fmt_rate, fmt_short_date, fmt_volume};
use crate::i18n::t;
use crate::session::now_ms;
use crate::theme::{
    card, faint, font_semi, font_ui, kpi, section_title, skin_layout, SkinLayout, ThemePalette,
    RADIUS_CARD, RADIUS_CONTROL, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS,
};
use crate::ui::bars::{bar_chart_binary, nice_binary_ceiling, segmented, Bar};
use crate::ui::two_columns;
use crate::StromWidgetApp;
use chrono::{Datelike, Duration as Days};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Sense, Shape, Stroke, Vec2};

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

/// Renders a calm Direct2D card in Instrument/Cockpit/Label, or a borderless
/// hairline-separated section in `Rail`.
fn net_section(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    rail: bool,
    top_rule: bool,
    pad: Vec2,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    if rail {
        if top_rule {
            let (hr, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().line_segment(
                [hr.left_center(), hr.right_center()],
                Stroke::new(1.0_f32, pal.rule),
            );
            ui.add_space(10.0);
        }
        add_contents(ui);
    } else {
        card(ui, pal, RADIUS_CARD, pad, add_contents);
    }
}

impl StromWidgetApp {
    pub(crate) fn render_tab_net(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let layout = skin_layout(&self.settings.theme);
        let wide = layout == SkinLayout::Horizon;
        let rail = false;

        // Gather daily volume stats once for both vertical and 2-column Cockpit layouts.
        let today = daybook::today();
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

        if wide {
            // Cockpit 2-column layout: Left = Live speeds + filled area chart + connection note,
            // Right = Today/Avg/Month + daily bars + records.
            let mut next_net_month = self.net_month;
            two_columns(ui, 0.50, 12.0, |left, right| {
                card(left, pal, RADIUS_CARD, Vec2::new(12.0, 10.0), |ui| {
                        self.render_live_speeds(ui, pal);
                        ui.add_space(6.0);
                        self.draw_net_lines(ui, pal, 118.0);
                    });
                    left.add_space(10.0);
                    card(left, pal, RADIUS_CARD, Vec2::new(12.0, 9.0), |ui| {
                        if !self.sys_view.net_if.is_empty() {
                            ui.label(
                                RichText::new(tr!(
                                    "Adapter: {}",
                                    "Adapter: {}",
                                    self.sys_view.net_if
                                ))
                                .font(font_semi(TYPE_SM))
                                .color(pal.ink),
                            );
                            ui.add_space(3.0);
                        }
                        ui.label(
                            RichText::new(t(
                                "Ohne Admin-Rechte: Adapter-Durchsatz \u{00fc}ber native Windows-Counter (kein ETW-Kernel-Treiber n\u{00f6}tig).",
                                "No admin rights needed: adapter throughput via native Windows counters (no ETW kernel driver).",
                            ))
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_muted),
                        );
                    });
                    left.add_space(10.0);
                    self.render_net_records_card(left, pal, false, today, &cur, busiest);

                    card(right, pal, RADIUS_CARD, Vec2::new(12.0, 10.0), |ui| {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 24.0),
                            Sense::hover(),
                        );
                        ui.painter().text(
                            Pos2::new(row.left(), row.center().y),
                            egui::Align2::LEFT_CENTER,
                            t("Datenmenge", "Data volume"),
                            font_semi(TYPE_MD),
                            pal.ink,
                        );
                        if let Some(i) = segmented(
                            ui,
                            pal,
                            row,
                            "net_period",
                            &[t("Woche", "Week"), t("Monat", "Month")],
                            next_net_month as usize,
                        ) {
                            next_net_month = i == 1;
                        }
                        ui.add_space(8.0);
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
                                t("\u{00d8} / Tag", "Avg / day"),
                                &fmt_volume(cur_vol / span),
                                "",
                                None,
                            );
                            kpi(
                                &mut cols[2],
                                pal,
                                if next_net_month {
                                    t("Monat", "Month")
                                } else {
                                    t("7 Tage", "7 days")
                                },
                                &fmt_volume(cur_vol),
                                &vs_txt,
                                vs_col,
                            );
                        });
                        ui.add_space(10.0);
                        bar_chart_binary(
                            ui,
                            pal,
                            &bars,
                            Some(cur_vol / span),
                            156.0,
                            pal.net_down,
                            &fmt_volume,
                        );
                    });
            });
            self.net_month = next_net_month;
            return;
        }

        // Vertical layout (Instrument, Rail, Label)
        net_section(ui, pal, rail, false, Vec2::new(12.0, 10.0), |ui| {
            self.render_live_speeds(ui, pal);
            ui.add_space(6.0);
            self.draw_net_lines(ui, pal, 90.0);
        });
        ui.add_space(10.0);

        // 2. Volume per day (binary base-2 axis)
        net_section(ui, pal, rail, true, Vec2::new(12.0, 10.0), |ui| {
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
            ui.painter().text(
                Pos2::new(row.left(), row.center().y),
                egui::Align2::LEFT_CENTER,
                t("Datenmenge", "Data volume"),
                font_semi(TYPE_MD),
                pal.ink,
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
            ui.add_space(8.0);
            bar_chart_binary(
                ui,
                pal,
                &bars,
                Some(cur_vol / span),
                94.0,
                pal.net_down,
                &fmt_volume,
            );
        });
        ui.add_space(10.0);

        // 3. Records card
        self.render_net_records_card(ui, pal, rail, today, &cur, busiest);
        ui.add_space(8.0);

        // 4. Connection and honest note
        if !self.sys_view.net_if.is_empty() {
            section_title(ui, pal, t("Verbindung", "Connection"), &self.sys_view.net_if);
        }
        ui.label(
            RichText::new(t(
                "Verbrauch pro Programm br\u{00e4}uchte Admin-Rechte (Ereignisprotokoll des Kernels); das Widget l\u{00e4}uft bewusst ohne.",
                "Usage per program would need admin rights (kernel event tracing); the widget deliberately runs without.",
            ))
            .font(font_ui(TYPE_XS))
            .color(faint(pal)),
        );
    }

    fn render_live_speeds(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.columns(2, |cols| {
            for (i, (lbl, v, col, size)) in [
                (
                    t("\u{2193} Download jetzt", "\u{2193} Download now"),
                    self.sys_view.down,
                    pal.net_down,
                    TYPE_XL,
                ),
                (
                    t("\u{2191} Upload jetzt", "\u{2191} Upload now"),
                    self.sys_view.up,
                    pal.net_up,
                    TYPE_LG,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let ui = &mut cols[i];
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new(lbl)
                        .font(font_ui(TYPE_SM))
                        .color(col),
                );
                ui.label(
                    RichText::new(fmt_rate(v))
                        .font(font_semi(size))
                        .color(col),
                );
            }
        });
    }

    fn render_net_records_card(
        &self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rail: bool,
        today: chrono::NaiveDate,
        cur: &DayStats,
        busiest: Option<(chrono::NaiveDate, f64)>,
    ) {
        net_section(ui, pal, rail, true, Vec2::new(12.0, 9.0), |ui| {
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
            let mut count = 0usize;
            if cur.peak_rx > 0.0 {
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
                count += 1;
            }
            if let Some((day, vol)) = busiest {
                if count > 0 {
                    let (hr, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().line_segment(
                        [hr.left_center(), hr.right_center()],
                        Stroke::new(1.0_f32, pal.rule),
                    );
                }
                self.record_row(
                    ui,
                    pal,
                    pal.net_up,
                    t("Meiste Daten an einem Tag", "Most data in one day"),
                    &fmt_short_date(day),
                    &fmt_volume(vol),
                );
                count += 1;
            }
            if count == 0 {
                ui.label(
                    RichText::new(t(
                        "Noch keine Netzdaten. Sie werden ab jetzt jede Minute mitgeschrieben.",
                        "No network data yet. It is recorded every minute from now on.",
                    ))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink_muted),
                );
            }
        });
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
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
        ui.painter()
            .circle_filled(Pos2::new(row.left() + 4.0, row.center().y), 3.5, dot);
        let val_g = ui
            .painter()
            .layout_no_wrap(value.to_string(), font_semi(TYPE_MD), pal.ink);
        let val_w = val_g.size().x;
        let text_clip = Rect::from_min_max(
            Pos2::new(row.left() + 14.0, row.top()),
            Pos2::new((row.right() - val_w - 8.0).max(row.left() + 60.0), row.bottom()),
        );
        ui.painter().with_clip_rect(text_clip).text(
            Pos2::new(row.left() + 15.0, row.center().y - 7.5),
            egui::Align2::LEFT_CENTER,
            title,
            font_semi(TYPE_SM),
            pal.ink,
        );
        ui.painter().with_clip_rect(text_clip).text(
            Pos2::new(row.left() + 15.0, row.center().y + 7.5),
            egui::Align2::LEFT_CENTER,
            sub,
            font_ui(TYPE_XS),
            pal.ink_muted,
        );
        ui.painter().galley(
            Pos2::new(row.right() - val_w, row.center().y - val_g.size().y * 0.5),
            val_g,
            pal.ink,
        );
    }

    /// Download and upload of the last 15 minutes with a filled emerald download area gradient
    /// (`Mesh` alpha gradient under the curve, matching `chart.rs`) + crisp sky-blue upload line,
    /// binary axis ticks, gap breaking (`dt > 10 s`), and interactive hover crosshair.
    fn draw_net_lines(&self, ui: &mut egui::Ui, pal: &ThemePalette, height: f32) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let painter = ui.painter();
        let plot = Rect::from_min_max(
            Pos2::new(rect.left() + 56.0, rect.top() + 8.0),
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
                font_ui(TYPE_XS),
                axis_col,
            );
        }
        let mid_t = from + (15 * 60 * 1000) / 2;
        painter.text(
            Pos2::new(plot.left(), rect.bottom() - 5.0),
            egui::Align2::LEFT_CENTER,
            fmt_clock(from),
            font_ui(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot.center().x, rect.bottom() - 5.0),
            egui::Align2::CENTER_CENTER,
            fmt_clock(mid_t),
            font_ui(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot.right(), rect.bottom() - 5.0),
            egui::Align2::RIGHT_CENTER,
            t("jetzt", "now"),
            font_ui(TYPE_XS),
            axis_col,
        );
        if pts.is_empty() {
            return;
        }
        let span = 15.0 * 60.0 * 1000.0;
        let to_pos = |t: u64, v: f64| {
            Pos2::new(
                plot.left()
                    + ((t.saturating_sub(from)) as f64 / span).clamp(0.0, 1.0) as f32 * plot.width(),
                plot.bottom() - (v / max).clamp(0.0, 1.0) as f32 * plot.height(),
            )
        };

        // Vertical alpha gradient under the emerald download curve (matching chart.rs!)
        let area_top = pal
            .net_down
            .gamma_multiply(if pal.is_light { 0.22 } else { 0.30 });
        let area_bot = Color32::TRANSPARENT;

        // Draw contiguous segments so sleep/restart gaps > 10 s break cleanly.
        let mut last_down_pt: Option<Pos2> = None;
        for seg in split_net_segments(&pts) {
            if seg.len() < 2 {
                let p = seg[0];
                let dp = to_pos(p.0, p.1);
                painter.circle_filled(to_pos(p.0, p.2), 1.8, pal.net_up);
                painter.circle_filled(dp, 2.2, pal.net_down);
                last_down_pt = Some(dp);
                continue;
            }
            let up: Vec<Pos2> = seg.iter().map(|p| to_pos(p.0, p.2)).collect();
            let down: Vec<Pos2> = seg.iter().map(|p| to_pos(p.0, p.1)).collect();
            if let Some(&lp) = down.last() {
                last_down_pt = Some(lp);
            }

            // Filled emerald gradient mesh under Download curve
            let mut mesh = egui::epaint::Mesh::default();
            for pair in down.windows(2) {
                let i0 = mesh.vertices.len() as u32;
                mesh.colored_vertex(pair[0], area_top);
                mesh.colored_vertex(pair[1], area_top);
                mesh.colored_vertex(Pos2::new(pair[1].x, plot.bottom()), area_bot);
                mesh.colored_vertex(Pos2::new(pair[0].x, plot.bottom()), area_bot);
                mesh.add_triangle(i0, i0 + 1, i0 + 2);
                mesh.add_triangle(i0, i0 + 2, i0 + 3);
            }
            painter.add(Shape::Mesh(mesh));
            // Upload sky-blue line + Download emerald line on top
            painter.add(Shape::line(up, Stroke::new(1.5_f32, pal.net_up)));
            painter.add(Shape::line(down, Stroke::new(2.0_f32, pal.net_down)));
        }

        if let Some(lp) = last_down_pt {
            painter.circle(lp, 2.8, pal.ground, Stroke::new(1.6_f32, pal.net_down));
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
        let galley = painter.layout_no_wrap(tip, font_ui(TYPE_SM), pal.ink);
        let size = galley.size() + Vec2::new(14.0, 8.0);
        let bx = (x - size.x * 0.5).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
        let top_y = y_down.min(y_up);
        let by = if top_y - size.y - 8.0 >= rect.top() {
            top_y - size.y - 8.0
        } else {
            (top_y + 8.0).min(plot.bottom() - size.y)
        };
        let box_rect = Rect::from_min_size(Pos2::new(bx, by), size);
        let tip_stroke = if pal.is_light {
            Stroke::new(1.0_f32, pal.rule)
        } else {
            Stroke::NONE
        };
        painter.rect(
            box_rect,
            Rounding::same(RADIUS_CONTROL),
            pal.hover,
            tip_stroke,
        );
        painter.galley(box_rect.min + Vec2::new(7.0, 4.0), galley, pal.ink);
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
