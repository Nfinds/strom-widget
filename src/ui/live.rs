//! "Now" tab: debounced high-wattage alert, interactive power chart, component breakdown with
//! GPU temp/util & battery/DPMS status, session Min/Avg/Max facts, spike overview, and honest
//! dynamic sensor provenance footer.

use crate::format::{fmt_clock, fmt_dec, fmt_euro, fmt_money_ct};
use crate::i18n::{self, t};
use crate::power::{class_of, normalize_psu_rating, CpuSource, GpuSource};
use crate::theme::{
    card, draw_battery_icon, draw_hatched, draw_legend_dot, faint, is_brand, kpi, number_color,
    section_title, ThemePalette, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2,
};

/// Gap between the segments of the stacked bar.
const SEG_GAP: f32 = 2.0;

/// Computes panic-free, overflow-clamped segment widths for the stacked breakdown bar.
/// Never violates `f32::clamp(min <= max)` even under extreme skewed ratios or ultra-narrow bars.
pub(crate) fn compute_breakdown_segment_widths(
    weights: &[f64],
    bar_w: f32,
    gap: f32,
) -> Vec<(usize, f32)> {
    let visible: Vec<(usize, f64)> = weights
        .iter()
        .enumerate()
        .filter(|(_, w)| w.is_finite() && **w > 0.5)
        .map(|(i, w)| (i, *w))
        .collect();
    if visible.is_empty() || !bar_w.is_finite() || bar_w <= 0.5 {
        return Vec::new();
    }
    let total: f64 = visible.iter().map(|(_, w)| w.max(0.0)).sum::<f64>().max(1.0);
    let gaps = gap * visible.len().saturating_sub(1) as f32;
    let usable = (bar_w - gaps).max(1.0);
    let mut out = Vec::with_capacity(visible.len());
    let mut x = 0.0_f32;
    for (pos, &(orig_idx, w)) in visible.iter().enumerate() {
        let remaining = (bar_w - x).max(0.0);
        if remaining <= 0.5 {
            break;
        }
        let seg_w = if pos + 1 == visible.len() {
            remaining
        } else {
            let min_w = 2.0_f32.min(remaining);
            let raw = usable * (w / total) as f32;
            if raw.is_finite() {
                raw.clamp(min_w, remaining)
            } else {
                min_w
            }
        };
        out.push((orig_idx, seg_w));
        x += seg_w + gap;
    }
    out
}

pub(crate) fn psu_rating_label(rating: &str) -> &'static str {
    match normalize_psu_rating(rating) {
        "standard" => "80+ Standard",
        "bronze" => "80+ Bronze",
        "silver" => "80+ Silver",
        "platinum" => "80+ Platinum",
        "titanium" => "80+ Titanium",
        "adapter" => t("Netzteil / Adapter", "Laptop / DC Adapter"),
        _ => "80+ Gold",
    }
}

fn cpu_source_label(src: CpuSource) -> &'static str {
    match src {
        CpuSource::RaplPackage => t("CPU: RAPL (gemessen)", "CPU: RAPL (Measured)"),
        CpuSource::RaplCore => t("CPU: RAPL-Kern (gemessen)", "CPU: RAPL Core (Measured)"),
        CpuSource::PowerMeter => t("CPU: Power Meter (gemessen)", "CPU: Power Meter (Measured)"),
        CpuSource::Estimated => t("CPU: gesch\u{00e4}tzt", "CPU: Estimated"),
    }
}

fn gpu_source_label(src: GpuSource) -> &'static str {
    match src {
        GpuSource::Nvml => t("GPU: NVML (gemessen)", "GPU: NVML (Measured)"),
        GpuSource::PdhEstimated => t("GPU: PDH-Last (gesch\u{00e4}tzt)", "GPU: PDH Est."),
        GpuSource::IdleOnly => t("GPU: gesch\u{00e4}tzt", "GPU: Estimated"),
    }
}

impl StromWidgetApp {
    pub(crate) fn render_tab_live(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        // Debounced high-wattage alert banner (3 consecutive samples above threshold, 5% hysteresis).
        if self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0 {
            egui::Frame::none()
                .fill(pal.danger.gamma_multiply(if pal.is_light { 0.12 } else { 0.16 }))
                .stroke(Stroke::new(1.0_f32, pal.danger))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(tr!(
                                "Hohe Leistungsaufnahme: {:.0} W (Limit {:.0} W)",
                                "High power draw: {:.0} W (limit {:.0} W)",
                                self.reading.watts,
                                self.settings.high_watt_alert_w
                            ))
                            .font(FontId::monospace(TYPE_SM))
                            .strong()
                            .color(pal.danger),
                        );
                    });
                });
            ui.add_space(10.0);
        }

        // Battery status badge when running on a laptop/UPS with a battery present.
        if self.reading.battery.present {
            self.render_battery_badge(ui, pal);
            ui.add_space(10.0);
        }

        self.render_chart_section(ui, pal);
        ui.add_space(16.0);
        self.render_breakdown(ui, pal);
        ui.add_space(16.0);
        self.render_session_facts(ui, pal);
        ui.add_space(16.0);
        self.render_spike_overview(ui, pal);
        ui.add_space(14.0);

        // Honest dynamic sensor provenance footer (never hardcodes RAPL/NVML when absent).
        let eff_note = if self.reading.battery.on_battery {
            t("Akkubetrieb (direkt)", "Battery mode (direct)").to_string()
        } else {
            tr!(
                "{} ({:.0} %)",
                "{} ({:.0} %)",
                psu_rating_label(&self.settings.psu_rating),
                self.reading.eff * 100.0
            )
        };
        let footer = format!(
            "{} \u{00b7} {} \u{00b7} {} \u{00b7} {} {}/kWh",
            cpu_source_label(self.reading.cpu_source),
            gpu_source_label(self.reading.gpu_source),
            eff_note,
            fmt_dec(self.settings.price_ct, 1),
            i18n::cent_unit()
        );
        ui.label(
            RichText::new(footer)
                .font(FontId::proportional(TYPE_XS))
                .color(faint(pal)),
        );
    }

    fn render_battery_badge(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let bat = self.reading.battery;
        let bat_col = if bat.on_battery && bat.percent.is_some_and(|p| p <= 20) {
            pal.danger
        } else if bat.on_battery {
            pal.warn
        } else {
            pal.ok
        };
        let pct_str = bat
            .percent
            .map(|p| format!("{} %", p))
            .unwrap_or_else(|| "\u{2013}".to_string());
        let text = if bat.on_battery {
            if let Some(w) = bat.rate_w.filter(|v| v.is_finite() && *v > 0.1) {
                tr!(
                    "Akkubetrieb \u{00b7} {} \u{00b7} Entladung {} W (gemessen)",
                    "On battery \u{00b7} {} \u{00b7} Discharging {} W (Measured)",
                    pct_str,
                    fmt_dec(w, 1)
                )
            } else {
                tr!(
                    "Akkubetrieb \u{00b7} {}",
                    "On battery \u{00b7} {}",
                    pct_str
                )
            }
        } else if let Some(w) = bat.rate_w.filter(|v| v.is_finite() && *v < -0.5) {
            tr!(
                "Netzbetrieb \u{00b7} Akku {} (l\u{00e4}dt {} W)",
                "On AC \u{00b7} Battery {} (charging {} W)",
                pct_str,
                fmt_dec(w.abs(), 1)
            )
        } else {
            tr!(
                "Netzbetrieb \u{00b7} Akku {}",
                "On AC \u{00b7} Battery {}",
                pct_str
            )
        };

        card(ui, pal, 8.0, Vec2::new(10.0, 6.0), |ui| {
            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(16.0, 10.0), Sense::hover());
                draw_battery_icon(ui.painter(), icon_rect, bat.percent, bat_col);
                ui.label(
                    RichText::new(text)
                        .font(FontId::monospace(TYPE_SM))
                        .color(bat_col),
                );
            });
        });
    }

    /// Stacked component bar (overflow-clamped), 2-column legend with monitor DPMS state,
    /// and GPU temp/utilization telemetry line.
    fn render_breakdown(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let r = &self.reading;
        let brand = is_brand();
        // Distinct, theme-aware shades so every component in the stacked bar is distinguishable.
        let (gpu_col, rest_col, mon_col, psu_col) = if brand {
            if pal.is_light {
                (
                    Color32::from_rgb(0x1E, 0x29, 0x3B),
                    Color32::from_rgb(0x47, 0x55, 0x69),
                    Color32::from_rgb(0x63, 0x5B, 0x9E),
                    Color32::from_rgb(0x94, 0xA3, 0xB8),
                )
            } else {
                (
                    Color32::from_rgb(0xE2, 0xE5, 0xEA),
                    Color32::from_rgb(0x7C, 0x93, 0xB0),
                    Color32::from_rgb(0x9A, 0x8F, 0xBF),
                    Color32::from_rgb(0x63, 0x66, 0x6F),
                )
            }
        } else {
            (pal.net_down, pal.ink_muted, pal.net_up, pal.ink_faint)
        };

        let mon_label = if r.monitor_factor <= 0.05 {
            t("Monitore (aus)", "Monitors (off)").to_string()
        } else if r.monitor_factor < 0.95 {
            t("Monitore (gedimmt)", "Monitors (dimmed)").to_string()
        } else if let Some(active) = r
            .active_monitor_count
            .filter(|&n| n > 0 && n < self.settings.monitors.len())
        {
            tr!(
                "Monitore ({}/{})",
                "Monitors ({}/{})",
                active,
                self.settings.monitors.len()
            )
        } else {
            t("Monitore", "Monitors").to_string()
        };

        let parts: [(&str, f64, bool, Color32); 5] = [
            (
                t("Prozessor", "Processor"),
                r.parts.cpu.w,
                r.parts.cpu.src == "gem.",
                pal.action,
            ),
            (
                t("Grafikkarte", "Graphics card"),
                r.parts.gpu.w,
                r.parts.gpu.src == "gem.",
                gpu_col,
            ),
            (
                t("Restsystem", "Rest of system"),
                r.parts.rest.w,
                r.parts.rest.src == "gem.",
                rest_col,
            ),
            (&mon_label, r.parts.mon.w, false, mon_col),
            (
                t("Netzteilverlust", "PSU loss"),
                r.parts.psu.w,
                false,
                psu_col,
            ),
        ];

        section_title(
            ui,
            pal,
            &tr!("Wohin die {:.0} W gehen", "Where the {:.0} W go", r.watts),
            t(
                "\u{25cf} gemessen  \u{25cb} gesch\u{00e4}tzt",
                "\u{25cf} measured  \u{25cb} estimated",
            ),
        );

        let weights: [f64; 5] = [parts[0].1, parts[1].1, parts[2].1, parts[3].1, parts[4].1];
        let bar_w = ui.available_width();
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 10.0), Sense::hover());
        let seg_widths = compute_breakdown_segment_widths(&weights, bar_w, SEG_GAP);

        // Render overflow-clamped segments safely without ever violating `f32::clamp` bounds.
        let mut x = bar_rect.left();
        for (orig_idx, seg_w) in seg_widths {
            let (name, w, measured, col) = parts[orig_idx];
            let seg = Rect::from_min_size(Pos2::new(x, bar_rect.top()), Vec2::new(seg_w, bar_rect.height()));
            if brand && !measured {
                draw_hatched(ui.painter(), seg, pal.card, col);
            } else {
                ui.painter().rect_filled(seg, Rounding::same(2.5), col);
            }
            ui.interact(seg, egui::Id::new(("seg", name)), Sense::hover())
                .on_hover_text(format!("{} {:.0} W", name, w));
            x += seg_w + SEG_GAP;
        }

        ui.add_space(8.0);
        ui.columns(2, |cols| {
            for (i, (name, w, measured, col)) in parts.iter().enumerate() {
                let ui = &mut cols[i % 2];
                let (row, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
                draw_legend_dot(
                    ui.painter(),
                    Pos2::new(row.left() + 4.0, row.center().y),
                    *col,
                    *measured,
                );
                let name_clip = Rect::from_min_max(
                    Pos2::new(row.left() + 14.0, row.top()),
                    Pos2::new((row.right() - 44.0).max(row.left() + 24.0), row.bottom()),
                );
                ui.painter().with_clip_rect(name_clip).text(
                    Pos2::new(row.left() + 14.0, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    *name,
                    FontId::proportional(TYPE_SM),
                    pal.ink_muted,
                );
                ui.painter().text(
                    Pos2::new(row.right() - 2.0, row.center().y),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:.0} W", w),
                    FontId::monospace(TYPE_SM),
                    pal.ink,
                );
            }
        });

        ui.add_space(5.0);
        let diff_pct = if r.measured_w > 0.0 {
            ((r.estimated_w - r.measured_w) / r.measured_w) * 100.0
        } else {
            0.0
        };
        let sign = if diff_pct >= 0.0 { "+" } else { "\u{2212}" };
        let gpu_util_str = r
            .gpu_util
            .map(|u| format!("{:.0} %", u))
            .unwrap_or_else(|| "\u{2013}".to_string());

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.label(
                RichText::new(tr!(
                    "Sch\u{00e4}tzung {:.0} W ({}{:.0} %) \u{00b7} CPU {:.0} % \u{00b7} GPU {}",
                    "Estimate {:.0} W ({}{:.0} %) \u{00b7} CPU {:.0} % \u{00b7} GPU {}",
                    r.estimated_w,
                    sign,
                    diff_pct.abs(),
                    r.util,
                    gpu_util_str
                ))
                .font(FontId::monospace(TYPE_XS))
                .color(pal.ink_muted),
            );
            if let Some(temp) = r.gpu_temp.filter(|v| v.is_finite()) {
                let temp_col = if temp >= 90.0 {
                    pal.danger
                } else if temp >= 80.0 {
                    pal.warn
                } else {
                    pal.ink_muted
                };
                ui.label(
                    RichText::new(format!("\u{00b7} {:.0} \u{00b0}C", temp))
                        .font(FontId::monospace(TYPE_XS))
                        .color(temp_col),
                );
            }
            if let Some(ref fg) = r.fg {
                ui.label(
                    RichText::new(tr!(" \u{00b7} Fokus: {}", " \u{00b7} Focus: {}", fg))
                        .font(FontId::proportional(TYPE_XS))
                        .color(pal.ink_muted),
                );
            }
        });
    }

    /// Cost, average, peak, and session Min / Avg / Max + CPU/GPU breakdown.
    fn render_session_facts(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let (
            dur_s,
            wh,
            cost,
            peak_w,
            peak_t,
            start,
            min_w,
            total_count,
            total_stats_avg,
            max_w,
            cpu_count,
            cpu_avg,
            gpu_avg,
        ) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let s = &mgr.s;
            (
                mgr.dur_s(),
                s.wh,
                s.cost,
                s.peak.w,
                s.peak.t,
                s.start,
                mgr.total_stats.min.or(s.min_w),
                mgr.total_stats.count,
                mgr.total_stats.avg(),
                mgr.total_stats.max.max(s.peak.w),
                mgr.cpu_stats.count,
                mgr.cpu_stats.avg(),
                mgr.gpu_stats.avg(),
            )
        };

        // Single canonical session average used by BOTH the "Average" KPI and the "Min · Avg · Max"
        // summary line so the two figures in the same card always agree.
        let canonical_avg_w = if dur_s >= 60.0 {
            Some(wh / (dur_s / 3600.0))
        } else if total_count > 0 {
            Some(total_stats_avg)
        } else if dur_s >= 5.0 {
            Some(wh / (dur_s / 3600.0))
        } else {
            None
        };
        let (avg_txt, avg_sub) = match canonical_avg_w {
            Some(avg_w) if dur_s >= 60.0 => (
                format!("{:.0} W", avg_w),
                tr!("Klasse {}", "Class {}", class_of(avg_w)),
            ),
            Some(avg_w) => (
                format!("{:.0} W", avg_w),
                t("laufend", "running").to_string(),
            ),
            None => ("\u{2013}".to_string(), t("ab 1 min", "after 1 min").to_string()),
        };
        let kwh = format!("{} kWh", fmt_dec(wh / 1000.0, 2));
        let total_avg_w = canonical_avg_w.unwrap_or(0.0);
        let has_stats = total_count > 0 || min_w.is_some();

        card(ui, pal, 8.0, Vec2::new(12.0, 10.0), |ui| {
            section_title(
                ui,
                pal,
                t("Diese Session", "This session"),
                &tr!("seit {}", "since {}", fmt_clock(start)),
            );
            ui.columns(3, |cols| {
                kpi(&mut cols[0], pal, t("Kosten", "Cost"), &fmt_euro(cost), &kwh, None);
                kpi(
                    &mut cols[1],
                    pal,
                    t("Durchschnitt", "Average"),
                    &avg_txt,
                    &avg_sub,
                    None,
                );
                kpi(
                    &mut cols[2],
                    pal,
                    t("Spitze", "Peak"),
                    &format!("{:.0} W", peak_w),
                    &tr!("um {}", "at {}", fmt_clock(peak_t)),
                    None,
                );
            });

            if has_stats {
                ui.add_space(6.0);
                let min_str = min_w
                    .map(|v| format!("{:.0}", v))
                    .unwrap_or_else(|| "\u{2013}".to_string());
                let summary_line = if cpu_count > 0 {
                    tr!(
                        "Min {} W \u{00b7} \u{00d8} {:.0} W \u{00b7} Max {:.0} W   |   CPU \u{00d8} {:.0} W \u{00b7} GPU \u{00d8} {:.0} W",
                        "Min {} W \u{00b7} Avg {:.0} W \u{00b7} Max {:.0} W   |   CPU avg {:.0} W \u{00b7} GPU avg {:.0} W",
                        min_str,
                        total_avg_w,
                        max_w,
                        cpu_avg,
                        gpu_avg
                    )
                } else {
                    tr!(
                        "Min {} W \u{00b7} \u{00d8} {:.0} W \u{00b7} Max {:.0} W",
                        "Min {} W \u{00b7} Avg {:.0} W \u{00b7} Max {:.0} W",
                        min_str,
                        total_avg_w,
                        max_w
                    )
                };
                ui.label(
                    RichText::new(summary_line)
                        .font(FontId::monospace(TYPE_XS))
                        .color(pal.ink_faint),
                );
            }
        });
    }

    /// The latest spikes as short rows; a click opens the full spike list at that spike.
    fn render_spike_overview(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        struct OverviewSpikeRow {
            idx: usize,
            seen: bool,
            start: u64,
            peak: f64,
            cause: String,
            extra_ct: f64,
        }
        let (total, overview_rows) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let total = mgr.s.spikes.len();
            let rows: Vec<OverviewSpikeRow> = (0..total)
                .rev()
                .take(crate::ui::spikes::OVERVIEW_SPIKES)
                .filter_map(|idx| {
                    mgr.s.spikes.get(idx).map(|sp| OverviewSpikeRow {
                        idx,
                        seen: sp.seen,
                        start: sp.start,
                        peak: sp.peak,
                        cause: sp.cause_line(),
                        extra_ct: sp.extra_ct,
                    })
                })
                .collect();
            (total, rows)
        };
        let note = if total == 0 {
            String::new()
        } else {
            tr!("{} \u{00b7} alle ansehen", "{} \u{00b7} see all", total)
        };
        let all = section_title(ui, pal, "Spikes", &note);
        if total > 0 && all.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.open_spike_idx = None;
            self.switch_tab(ActiveTab::Spikes);
        }

        if total == 0 {
            ui.label(
                RichText::new(t(
                    "Noch keine in dieser Session. Ein Spike ist ein Anstieg um mindestens 60 W und 35 % \u{00fc}ber die Grundlast.",
                    "None in this session yet. A spike is a rise of at least 60 W and 35 % above the base load.",
                ))
                .font(FontId::proportional(TYPE_SM))
                .color(pal.ink_muted),
            );
            return;
        }

        let mut open: Option<usize> = None;
        for row_item in overview_rows {
            let OverviewSpikeRow {
                idx,
                seen,
                start: sp_start,
                peak: sp_peak,
                cause,
                extra_ct,
            } = row_item;
            let row_w = ui.available_width();
            let (row, resp) = ui.allocate_exact_size(Vec2::new(row_w, 36.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(
                    row.expand2(Vec2::new(4.0, 0.0)),
                    Rounding::same(6.0),
                    pal.hover,
                );
            }
            let dot_col = if seen {
                faint(pal)
            } else if is_brand() {
                pal.warn
            } else {
                number_color(sp_peak, pal)
            };
            ui.painter()
                .circle_filled(Pos2::new(row.left() + 4.0, row.center().y), 3.5, dot_col);
            ui.painter().text(
                Pos2::new(row.left() + 16.0, row.center().y - 7.5),
                egui::Align2::LEFT_CENTER,
                tr!(
                    "{} \u{00b7} bis {:.0} W",
                    "{} \u{00b7} up to {:.0} W",
                    fmt_clock(sp_start),
                    sp_peak
                ),
                FontId::monospace(TYPE_MD),
                pal.ink,
            );
            let cause_clip =
                Rect::from_min_max(row.min, Pos2::new(row.right() - 72.0, row.bottom()));
            ui.painter().with_clip_rect(cause_clip).text(
                Pos2::new(row.left() + 16.0, row.center().y + 8.0),
                egui::Align2::LEFT_CENTER,
                cause,
                FontId::proportional(TYPE_XS),
                pal.ink_muted,
            );
            ui.painter().text(
                Pos2::new(row.right(), row.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("+{}", fmt_money_ct(extra_ct)),
                FontId::monospace(TYPE_MD),
                pal.ink,
            );
            if resp.clicked() {
                open = Some(idx);
            }
        }
        if let Some(idx) = open {
            self.open_spike_idx = Some(idx);
            self.switch_tab(ActiveTab::Spikes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakdown_segment_widths_never_panic_on_skewed_or_narrow_bars() {
        // Exact reproducer from audit: 5 segments (460, 1, 1, 1, 1) at bar_w = 400.0
        let skewed = [460.0, 1.0, 1.0, 1.0, 1.0];
        for bar_w in [400.0_f32, 120.0, 15.0, 5.0, 1.0, 0.0] {
            let segs = compute_breakdown_segment_widths(&skewed, bar_w, SEG_GAP);
            let mut cursor = 0.0_f32;
            for &(_, w) in &segs {
                assert!(w.is_finite() && w > 0.0);
                assert!(cursor + w <= bar_w + 0.01, "overflow at bar_w={bar_w}");
                cursor += w + SEG_GAP;
            }
        }
        // Extreme NaN / zero / empty inputs never panic
        assert!(compute_breakdown_segment_widths(&[0.0, f64::NAN, 0.2], 400.0, SEG_GAP).is_empty());
        assert!(compute_breakdown_segment_widths(&skewed, f32::NAN, SEG_GAP).is_empty());
    }
}
