//! The interactive power chart: range switcher, X-axis timestamps, dashed average line,
//! smooth vertical alpha area gradient, peak marker dot & pill, high-contrast spike overlay,
//! hover crosshair with CPU/GPU/cost + top-app breakdown, and click-to-pin moment card.

use crate::format::{fmt_clock, fmt_dec, fmt_money_ct};
use crate::i18n::t;
use crate::session::{now_ms, MomentApp, Spike};
use crate::theme::{
    draw_gradient_bar, faint, font_mono, font_semi, font_ui, is_brand, load_color, ThemePalette,
    RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::flat_action_button;
use crate::{ChartPoint, PinnedChartMoment, StromWidgetApp};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Shape,
    Stroke, Vec2,
};

/// Width of one bar/sample column in points.
const COL_W: f32 = 4.5;

#[derive(Clone)]
struct ChartBucket {
    t: u64,
    w: f64,
    cpu: Option<f64>,
    gpu: Option<f64>,
    top: Vec<MomentApp>,
}

/// Formats integer MiB compactly as `1,8 GB` (>= 1024 MiB) or `512 MB`.
pub(crate) fn fmt_mib(mib: u32) -> String {
    if mib >= 1024 {
        format!("{} GB", fmt_dec(mib as f64 / 1024.0, 1))
    } else {
        format!("{} MB", mib)
    }
}

fn fmt_moment_metrics(app: &MomentApp) -> String {
    let cpu_s = format!("{} %", fmt_dec(app.c as f64, 1));
    if app.m > 0 {
        format!("{cpu_s} \u{00b7} {}", fmt_mib(app.m))
    } else {
        cpu_s
    }
}

fn moment_hw_parts(pm: &PinnedChartMoment) -> Option<String> {
    let cpu = pm.cpu.filter(|v| v.is_finite() && *v > 0.0);
    let gpu = pm.gpu.filter(|v| v.is_finite() && *v > 0.0);
    match (cpu, gpu) {
        (Some(c), Some(g)) => Some(format!("CPU {:.0} W \u{00b7} GPU {:.0} W", c, g)),
        (Some(c), None) => Some(format!("CPU {:.0} W", c)),
        (None, Some(g)) => Some(format!("GPU {:.0} W", g)),
        _ => None,
    }
}

pub(crate) fn format_pinned_moment_prompt(
    pm: &PinnedChartMoment,
    frozen_label: Option<&str>,
) -> String {
    let cost_h = format!("{}/h", fmt_money_ct(pm.ct_h));
    let power_desc = match moment_hw_parts(pm) {
        Some(hw) => format!("{:.0} W ({hw})", pm.w),
        None => format!("{:.0} W", pm.w),
    };
    let apps_desc = if pm.top.is_empty() {
        t("keine App-Daten", "no app data").to_string()
    } else {
        pm.top
            .iter()
            .take(3)
            .map(|a| format!("{} ({})", a.n, fmt_moment_metrics(a)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(lbl) = frozen_label {
        tr!(
            "Analysiere diesen Zeitpunkt aus der archivierten Session ({}, {}): {}, {}, Top-Apps: {}. Was k\u{00f6}nnte diese Last verursacht haben?",
            "Analyze this moment from the archived session ({}, {}): {}, {}, top apps: {}. What likely caused this load?",
            lbl,
            fmt_clock(pm.t),
            power_desc,
            cost_h,
            apps_desc
        )
    } else {
        tr!(
            "Analysiere diesen Zeitpunkt aus dem Leistungsverlauf ({}): {}, {}, Top-Apps: {}. Was k\u{00f6}nnte diese Last verursacht haben?",
            "Analyze this moment from the power timeline ({}): {}, {}, top apps: {}. What likely caused this load?",
            fmt_clock(pm.t),
            power_desc,
            cost_h,
            apps_desc
        )
    }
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
            font_mono(TYPE_SM)
        } else {
            font_semi(TYPE_MD)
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
            let widths: Vec<f32> = seg_items
                .iter()
                .map(|(_, l)| {
                    ui.painter()
                        .layout_no_wrap(l.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER)
                        .size()
                        .x
                        + 14.0
                })
                .collect();
            let seg_h = 22.0;
            let total_w: f32 = widths.iter().sum::<f32>() + 4.0;
            let seg_outer = Rect::from_min_size(
                Pos2::new(hdr_rect.right() - total_w, cy - seg_h * 0.5),
                Vec2::new(total_w, seg_h),
            );
            ui.painter()
                .rect_filled(seg_outer, Rounding::same(RADIUS_PILL), pal.input_ground);

            let mut sx = seg_outer.left() + 2.0;
            for ((secs, lbl), bw) in seg_items.iter().zip(widths) {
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
                        .rect_filled(btn_rect, Rounding::same(RADIUS_PILL), pal.hover);
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        btn_rect,
                        Rounding::same(RADIUS_PILL),
                        pal.hover.gamma_multiply(0.5),
                    );
                }
                let font = if active {
                    font_semi(TYPE_XS)
                } else {
                    font_ui(TYPE_XS)
                };
                let fg = if active || resp.hovered() {
                    pal.ink
                } else {
                    pal.ink_muted
                };
                let galley = ui.painter().layout_no_wrap((*lbl).to_string(), font, fg);
                let gs = galley.size();
                ui.painter().galley(btn_rect.center() - gs * 0.5, galley, fg);
                if resp.clicked() && self.chart_range_s != *secs {
                    self.chart_range_s = *secs;
                    self.pinned_chart_moment = None;
                }
                sx += bw;
            }
        }

        ui.add_space(5.0);
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), chart_h), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
        let clicked_pos = if resp.clicked() {
            resp.interact_pointer_pos()
        } else {
            None
        };
        if let Some(moment) =
            self.draw_history_chart(ui.painter(), rect, resp.hover_pos(), clicked_pos, pal)
        {
            let same = self
                .pinned_chart_moment
                .as_ref()
                .is_some_and(|p| p.t == moment.t);
            if same {
                self.pinned_chart_moment = None;
            } else {
                self.pinned_chart_moment = Some(moment);
            }
        }

        if let Some(pinned) = self.pinned_chart_moment.clone() {
            ui.add_space(6.0);
            self.render_pinned_moment_card(ui, pal, &pinned);
        }
    }

    fn render_pinned_moment_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        pm: &PinnedChartMoment,
    ) {
        let mut close_pin = false;
        let mut ask_claude_q: Option<(String, String)> = None;

        let safe_w = if pm.w.is_finite() && pm.w >= 0.0 {
            pm.w
        } else {
            0.0
        };
        let safe_ct_h = if pm.ct_h.is_finite() && pm.ct_h >= 0.0 {
            pm.ct_h
        } else {
            0.0
        };
        let cost_h = format!("{}/h", fmt_money_ct(safe_ct_h));
        let header_txt = format!("{} \u{00b7} {:.0} W \u{00b7} {}", fmt_clock(pm.t), safe_w, cost_h);
        let sub_parts = moment_hw_parts(pm);

        let inset_stroke = if pal.is_light {
            Stroke::new(1.0_f32, pal.rule)
        } else {
            Stroke::NONE
        };
        egui::Frame::none()
            .fill(pal.input_ground)
            .stroke(inset_stroke)
            .rounding(Rounding::same(RADIUS_CARD))
            .inner_margin(Margin::symmetric(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;

                // Header: HH:MM · 248 W · 8,7 ct/h  [Ask Claude] [×]
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&header_txt)
                            .font(font_semi(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if flat_action_button(ui, "\u{00d7}", pal, false)
                            .on_hover_text(t("Schlie\u{00df}en", "Close"))
                            .clicked()
                        {
                            close_pin = true;
                        }

                        let ask_lbl = t("Claude fragen", "Ask Claude");
                        if flat_action_button(ui, ask_lbl, pal, false).clicked() {
                            let q = format_pinned_moment_prompt(
                                pm,
                                self.frozen_chart.as_ref().map(|fz| fz.label.as_str()),
                            );
                            let lbl = format!("{} \u{00b7} {:.0} W", fmt_clock(pm.t), pm.w);
                            ask_claude_q = Some((q, lbl));
                        }
                    });
                });

                if let Some(ref sub) = sub_parts {
                    ui.label(
                        RichText::new(sub)
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_muted),
                    );
                }

                if pm.top.is_empty() {
                    ui.label(
                        RichText::new(t(
                            "Keine App-Daten f\u{00fc}r diesen Zeitpunkt",
                            "No app data recorded for this moment",
                        ))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                    );
                } else {
                    for app in pm.top.iter().take(3) {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 17.0),
                            Sense::hover(),
                        );
                        let rcy = row.center().y;
                        let metrics = fmt_moment_metrics(app);
                        let mg = ui.painter().layout_no_wrap(
                            metrics,
                            font_ui(TYPE_XS),
                            pal.ink_muted,
                        );
                        let mw = mg.size().x;
                        let name_clip = Rect::from_min_max(
                            row.min,
                            Pos2::new((row.right() - mw - 8.0).max(row.left() + 40.0), row.bottom()),
                        );
                        ui.painter().with_clip_rect(name_clip).text(
                            Pos2::new(row.left(), rcy),
                            egui::Align2::LEFT_CENTER,
                            &app.n,
                            font_semi(TYPE_XS),
                            pal.ink,
                        );
                        ui.painter().galley(
                            Pos2::new(row.right() - mw, rcy - mg.size().y * 0.5),
                            mg,
                            pal.ink_muted,
                        );
                    }
                }
            });

        if close_pin {
            self.pinned_chart_moment = None;
        }
        if let Some((q, lbl)) = ask_claude_q {
            self.claude_bar_open = true;
            self.ask_claude(&q, None, &lbl);
        }
    }

    fn draw_history_chart(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        hover: Option<Pos2>,
        clicked: Option<Pos2>,
        pal: &ThemePalette,
    ) -> Option<PinnedChartMoment> {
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
                                    top: m.top.clone(),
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
                                top: (*s.top).clone(),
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
                            top: (*s.top).clone(),
                        })
                        .collect();
                    (p, from_t, now, mgr.s.spikes.clone())
                }
            };

        if pts.is_empty() {
            let empty_stroke = if pal.is_light {
                Stroke::new(1.0_f32, pal.rule)
            } else {
                Stroke::NONE
            };
            painter.rect(
                rect.shrink(1.0),
                Rounding::same(RADIUS_CARD),
                pal.input_ground.gamma_multiply(0.55),
                empty_stroke,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t(
                    "Warte auf erste Messpunkte ...",
                    "Waiting for first power samples ...",
                ),
                font_ui(TYPE_SM),
                pal.ink_faint,
            );
            return None;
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
            let safe = if w.is_finite() && w >= 0.0 { w } else { 0.0 };
            plot_rect.bottom() - (safe / max_scale).clamp(0.0, 1.0) as f32 * plot_rect.height()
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
                font_ui(TYPE_XS),
                axis_col,
            );
            v += step;
        }

        let span = (to.saturating_sub(from)).max(1) as f64;
        let mid_t = from + (span * 0.5) as u64;

        // X-axis start / mid / end timestamps in tabular UI font.
        let x_label_y = rect.bottom() - 5.0;
        painter.text(
            Pos2::new(plot_rect.left(), x_label_y),
            egui::Align2::LEFT_CENTER,
            fmt_clock(from),
            font_ui(TYPE_XS),
            axis_col,
        );
        painter.text(
            Pos2::new(plot_rect.center().x, x_label_y),
            egui::Align2::CENTER_CENTER,
            fmt_clock(mid_t),
            font_ui(TYPE_XS),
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
            font_ui(TYPE_XS),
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
            let replace = buckets[idx].as_ref().is_none_or(|prev| pt.w >= prev.w);
            if replace {
                let top = if !pt.top.is_empty() {
                    pt.top.clone()
                } else {
                    buckets[idx]
                        .as_ref()
                        .map(|prev| prev.top.clone())
                        .unwrap_or_default()
                };
                buckets[idx] = Some(ChartBucket {
                    t: pt.t,
                    w: pt.w,
                    cpu: pt.cpu,
                    gpu: pt.gpu,
                    top,
                });
            }
        }

        let mut sum_w = 0.0_f64;
        let mut count_b = 0usize;
        let mut peak_bucket: Option<(usize, f64)> = None;
        for (i, b) in buckets.iter().enumerate() {
            if let Some(ref bk) = *b {
                if !bk.w.is_finite() || bk.w < 0.0 {
                    continue;
                }
                sum_w += bk.w;
                count_b += 1;
                if peak_bucket.is_none_or(|(_, prev_w)| bk.w > prev_w) {
                    peak_bucket = Some((i, bk.w));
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
                let Some(ref bk) = *val else { continue };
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
                if let Some(ref bk) = *val {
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
            if avg_w.is_finite() {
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
                    font_ui(TYPE_XS),
                    pal.ink_muted,
                );
            }
        }

        // Draw subtle accent guide line for an actively pinned chart moment.
        if let Some(ref pm) = self.pinned_chart_moment {
            if pm.t >= from && pm.t <= to {
                let frac = ((pm.t - from) as f64 / span).clamp(0.0, 1.0) as f32;
                let px = plot_rect.left() + frac * plot_rect.width();
                let py_min = plot_rect.top() + 2.0;
                let py_max = (plot_rect.bottom() - 2.0).max(py_min);
                let py = y_of(pm.w).clamp(py_min, py_max);
                painter.line_segment(
                    [Pos2::new(px, plot_rect.top()), Pos2::new(px, plot_rect.bottom())],
                    Stroke::new(1.2_f32, pal.action.gamma_multiply(0.75)),
                );
                painter.circle(
                    Pos2::new(px, py),
                    4.0,
                    pal.ground,
                    Stroke::new(2.0_f32, pal.action),
                );
            }
        }

        let find_nearest_bucket = |pos: Pos2| -> Option<(usize, &ChartBucket)> {
            if !plot_rect.contains(pos) {
                return None;
            }
            let at = ((pos.x - plot_rect.left()) / COL_W).floor() as isize;
            (0..=4)
                .flat_map(|d| [at - d, at + d])
                .filter(|i| *i >= 0 && (*i as usize) < nb)
                .find_map(|i| buckets[i as usize].as_ref().map(|bk| (i as usize, bk)))
        };

        let clicked_moment = clicked.and_then(find_nearest_bucket).map(|(_, bk)| {
            let safe_w = if bk.w.is_finite() && bk.w >= 0.0 {
                bk.w
            } else {
                0.0
            };
            let price = if self.settings.price_ct.is_finite() && self.settings.price_ct >= 0.0 {
                self.settings.price_ct
            } else {
                0.0
            };
            let ct_h = (safe_w / 1000.0) * price;
            PinnedChartMoment {
                t: bk.t,
                w: safe_w,
                cpu: bk.cpu.filter(|v| v.is_finite() && *v >= 0.0),
                gpu: bk.gpu.filter(|v| v.is_finite() && *v >= 0.0),
                ct_h,
                top: bk.top.clone(),
            }
        });

        // Check interactive hover first so the static peak pill yields cleanly during scrubbing.
        let hovered_bucket = hover.and_then(find_nearest_bucket);

        // Peak marker dot + numeric pill (shown when not hovering over the chart).
        if let Some((pi, peak_w)) = peak_bucket {
            if peak_w > 1.0 {
                let px = plot_rect.left() + (pi as f32 + 0.5) * COL_W;
                let py_min = plot_rect.top() + 2.0;
                let py_max = (plot_rect.bottom() - 2.0).max(py_min);
                let py = y_of(peak_w).clamp(py_min, py_max);
                let peak_col = if is_brand() {
                    pal.warn
                } else {
                    load_color(peak_w, pal)
                };
                painter.circle(Pos2::new(px, py), 3.2, pal.ground, Stroke::new(1.8_f32, peak_col));

                if hovered_bucket.is_none() {
                    let pill_g = painter.layout_no_wrap(
                        format!("{:.0} W", peak_w),
                        font_semi(TYPE_XS),
                        pal.ink,
                    );
                    let ps = pill_g.size() + Vec2::new(12.0, 4.0);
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
                        Rounding::same(RADIUS_PILL),
                        pal.card,
                        Stroke::new(1.0_f32, pal.rule),
                    );
                    painter.galley(pill_rect.min + Vec2::new(6.0, 2.0), pill_g, pal.ink);
                }
            }
        }

        // Interactive hover crosshair + tabular nearest-bucket breakdown + top-3 app tooltip.
        let Some((i, bk)) = hovered_bucket else {
            return clicked_moment;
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

        let safe_bw = if bk.w.is_finite() && bk.w >= 0.0 {
            bk.w
        } else {
            0.0
        };
        let price = if self.settings.price_ct.is_finite() && self.settings.price_ct >= 0.0 {
            self.settings.price_ct
        } else {
            0.0
        };
        let ct_h = (safe_bw / 1000.0) * price;
        let cost_h = format!("{}/h", fmt_money_ct(ct_h));
        let cpu_f = bk.cpu.filter(|v| v.is_finite() && *v > 0.0);
        let gpu_f = bk.gpu.filter(|v| v.is_finite() && *v > 0.0);
        let tip = match (cpu_f, gpu_f) {
            (Some(c), Some(g)) => format!(
                "{} \u{00b7} {:.0} W \u{00b7} CPU {:.0} W \u{00b7} GPU {:.0} W \u{00b7} {}",
                fmt_clock(bk.t),
                safe_bw,
                c,
                g,
                cost_h
            ),
            _ => format!(
                "{} \u{00b7} {:.0} W \u{00b7} {}",
                fmt_clock(bk.t),
                safe_bw,
                cost_h
            ),
        };
        let label = painter.layout_no_wrap(tip, font_semi(TYPE_SM), pal.ink);

        let mut app_galleys: Vec<(std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>)> =
            Vec::new();
        let mut max_w = label.size().x;
        let mut extra_h = 0.0_f32;
        if !bk.top.is_empty() {
            extra_h += 4.0;
            for app in bk.top.iter().take(3) {
                let ng = painter.layout_no_wrap(
                    app.n.clone(),
                    font_semi(TYPE_XS),
                    pal.ink,
                );
                let mg = painter.layout_no_wrap(
                    fmt_moment_metrics(app),
                    font_ui(TYPE_XS),
                    pal.ink_muted,
                );
                let row_w = ng.size().x + 10.0 + mg.size().x;
                max_w = max_w.max(row_w);
                extra_h += ng.size().y.max(mg.size().y) + 2.0;
                app_galleys.push((ng, mg));
            }
        }

        let ls = Vec2::new(
            (max_w + 14.0).min(rect.width()),
            (label.size().y + extra_h + 9.0).min(rect.height()),
        );
        let bx = (x - ls.x * 0.5).clamp(rect.left(), (rect.right() - ls.x).max(rect.left()));
        let by = if y - ls.y - 8.0 >= rect.top() {
            y - ls.y - 8.0
        } else {
            (y + 8.0).clamp(rect.top(), (rect.bottom() - ls.y).max(rect.top()))
        };
        let box_rect = Rect::from_min_size(Pos2::new(bx, by), ls);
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
        let clip_painter = painter.with_clip_rect(box_rect.shrink(2.0));
        let mut cur_y = box_rect.top() + 4.5;
        let hdr_h = label.size().y;
        clip_painter.galley(Pos2::new(box_rect.left() + 7.0, cur_y), label, pal.ink);
        cur_y += hdr_h;

        if !app_galleys.is_empty() {
            cur_y += 2.0;
            clip_painter.line_segment(
                [
                    Pos2::new(box_rect.left() + 5.0, cur_y),
                    Pos2::new(box_rect.right() - 5.0, cur_y),
                ],
                Stroke::new(1.0_f32, pal.rule),
            );
            cur_y += 2.0;
            for (ng, mg) in app_galleys {
                let rh = ng.size().y.max(mg.size().y);
                let mw = mg.size().x;
                let left_x = box_rect.left() + 6.0;
                let right_x = box_rect.right() - 6.0 - mw;
                if right_x - 4.0 > left_x + 12.0 {
                    let left_clip = Rect::from_min_max(
                        Pos2::new(left_x, cur_y),
                        Pos2::new(right_x - 4.0, cur_y + rh),
                    );
                    clip_painter.with_clip_rect(left_clip).galley(
                        Pos2::new(left_x, cur_y),
                        ng,
                        pal.ink,
                    );
                }
                clip_painter.galley(
                    Pos2::new(right_x.max(left_x), cur_y),
                    mg,
                    pal.ink_muted,
                );
                cur_y += rh + 2.0;
            }
        }

        clicked_moment
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_max_scale_uses_displayed_points_not_global_state() {
        let pts = vec![
            ChartPoint { t: 1000, w: 120.0, cpu: Some(40.0), gpu: Some(25.0), top: Vec::new() },
            ChartPoint { t: 2000, w: 580.0, cpu: Some(110.0), gpu: Some(360.0), top: Vec::new() },
        ];
        // 580 * 1.12 = 649.6 -> ceil to 700
        assert!((chart_max_scale(&pts) - 700.0).abs() < 1e-6);

        let low = vec![ChartPoint { t: 1000, w: 80.0, cpu: None, gpu: None, top: Vec::new() }];
        assert!((chart_max_scale(&low) - 200.0).abs() < 1e-6);
    }

    #[test]
    fn pinned_moment_prompt_omits_dash_placeholder_and_labels_archived_sessions() {
        let pm_no_hw = PinnedChartMoment {
            t: 1_700_000_000_000,
            w: 185.0,
            cpu: None,
            gpu: None,
            ct_h: 6.5,
            top: Vec::new(),
        };
        let live_q = format_pinned_moment_prompt(&pm_no_hw, None);
        assert!(!live_q.contains("(-)"), "unexpected dash placeholder: {live_q}");
        assert!(live_q.contains("185 W"));

        let arch_q = format_pinned_moment_prompt(&pm_no_hw, Some("Session 10:00\u{2013}12:00"));
        assert!(!arch_q.contains("(-)"), "unexpected dash placeholder: {arch_q}");
        assert!(arch_q.contains("Session 10:00\u{2013}12:00"));
    }

    #[test]
    fn chart_max_scale_and_hw_parts_guard_non_finite_values() {
        let pts = vec![
            ChartPoint { t: 1000, w: f64::NAN, cpu: Some(f64::NAN), gpu: Some(f64::INFINITY), top: Vec::new() },
            ChartPoint { t: 2000, w: f64::INFINITY, cpu: None, gpu: None, top: Vec::new() },
            ChartPoint { t: 3000, w: -50.0, cpu: None, gpu: None, top: Vec::new() },
        ];
        let scale = chart_max_scale(&pts);
        assert!(scale.is_finite() && scale >= 200.0);

        let pm = PinnedChartMoment {
            t: 1_700_000_000_000,
            w: f64::NAN,
            cpu: Some(f64::INFINITY),
            gpu: Some(f64::NAN),
            ct_h: f64::NAN,
            top: Vec::new(),
        };
        assert!(moment_hw_parts(&pm).is_none());
    }
}
