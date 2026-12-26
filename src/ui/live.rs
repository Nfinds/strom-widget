//! "Now" tab across all 4 Nativ+ architectures:
//! - `Instrument`: Vertical Obsidian/Light with Hero, filled Area Chart card, Graphic Breakdown
//!   bar rows + micro-icon badges, 3-cell Session/Min-Avg-Max/Spikes strip, and provenance footer.
//! - `Label`: Preserved EU Energy Label A-G (pointed A-G arrow, A-G spectrum bar, color-coded
//!   watts & gradient chart bars) upgraded with all Nativ+ graphic breakdown bars & semantics.
//! - `Rail`: Linear/Raycast calm — zero box-in-box card cages, hairline-separated horizontal zones,
//!   edge-to-edge Area Chart, 3-column hairline metric strip, and graphic components list.
//! - `Cockpit`: True 2-column zero-scroll Ultrawide layout (`58% / 42%`) showing Live Chart,
//!   Breakdown, Active Session, Monthly Budget, Latest Spike, and Good night / Claude / Quit row.

use crate::daybook::{self, month_start};
use crate::format::{fmt_clock, fmt_dec, fmt_dur, fmt_euro, fmt_money_ct};
use crate::i18n::{self, t};
use crate::power::{class_of, normalize_psu_rating, CpuSource, GpuSource};
use crate::theme::{
    card, class_bg_color, draw_battery_icon, draw_check_icon, draw_class_arrow,
    draw_class_arrow_outlined, draw_moon_icon, draw_power_icon, draw_status_badge,
    draw_warn_triangle_icon, draw_wave_icon, faint, font_semi, font_ui, is_brand, number_color,
    skin_layout, SkinLayout, StatusIcon, ThemePalette, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL,
    TYPE_2XL, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS,
};
use crate::ui::{draw_hover_row_bar, two_columns};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense,
    Stroke, Vec2, ViewportCommand,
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
        GpuSource::Adl => t("GPU: AMD ADL (gemessen)", "GPU: AMD ADL (Measured)"),
        GpuSource::Igcl => t("GPU: Intel IGCL (gemessen)", "GPU: Intel IGCL (Measured)"),
        GpuSource::PdhEstimated => t("GPU: PDH-Last (gesch\u{00e4}tzt)", "GPU: PDH Est."),
        GpuSource::IdleOnly => t("GPU: gesch\u{00e4}tzt", "GPU: Estimated"),
    }
}

struct LiveSessionSnapshot {
    dur_s: f64,
    wh: f64,
    cost: f64,
    start: u64,
    canonical_avg_w: Option<f64>,
    min_w: Option<f64>,
    max_w: f64,
    peak_w: f64,
    spike_count: usize,
    latest_spike: Option<LatestSpikeSnapshot>,
}

struct LatestSpikeSnapshot {
    idx: usize,
    start: u64,
    peak: f64,
    rise_w: f64,
    label: String,
    extra_ct: f64,
}

struct BudgetSnapshot {
    budget_ct: f64,
    spent_ct: f64,
    projection_ct: f64,
    share: f32,
    peak_share: f32,
}

impl StromWidgetApp {
    /// Honest dynamic semantic status badge specification shared across topbars and cards.
    pub(crate) fn status_badge_spec(
        &self,
        pal: &ThemePalette,
    ) -> (StatusIcon, String, Color32, Color32, Color32) {
        let soft_a = if pal.is_light { 0.11 } else { 0.14 };
        let line_a = if pal.is_light { 0.30 } else { 0.34 };

        if self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0 {
            let fg = pal.danger;
            return (
                StatusIcon::WarnTriangle,
                t("Watt-Alarm", "Watt alert").to_string(),
                fg,
                fg.gamma_multiply(soft_a),
                fg.gamma_multiply(line_a),
            );
        }
        if self.reading.battery.on_battery {
            let pct = self.reading.battery.percent;
            let fg = if pct.is_some_and(|p| p <= 20) {
                pal.danger
            } else {
                pal.warn
            };
            let lbl = pct
                .map(|p| tr!("Akku {} %", "Battery {} %", p))
                .unwrap_or_else(|| t("Akku", "Battery").to_string());
            return (
                StatusIcon::Battery(pct),
                lbl,
                fg,
                fg.gamma_multiply(soft_a),
                fg.gamma_multiply(line_a),
            );
        }
        if !self.has_real_reading && self.reading.watts <= 0.0 {
            return (
                StatusIcon::Wave,
                t("Startphase", "Starting").to_string(),
                pal.ink_muted,
                pal.input_ground,
                pal.rule,
            );
        }
        if self.reading.wall_measured {
            return (
                StatusIcon::Check,
                "Smart Plug".to_string(),
                pal.ok,
                pal.ok.gamma_multiply(soft_a),
                pal.ok.gamma_multiply(line_a),
            );
        }

        let cpu_meas = self.reading.cpu_source != CpuSource::Estimated;
        let gpu_meas = matches!(
            self.reading.gpu_source,
            GpuSource::Nvml | GpuSource::Adl | GpuSource::Igcl
        );
        let gpu_tag = match self.reading.gpu_source {
            GpuSource::Adl => "ADL",
            GpuSource::Igcl => "IGCL",
            _ => "NVML",
        };
        match (cpu_meas, gpu_meas) {
            (true, true) => {
                let cpu_tag = if self.reading.cpu_source == CpuSource::PowerMeter {
                    "Meter"
                } else {
                    "RAPL"
                };
                let lbl = format!("{cpu_tag} + {gpu_tag}");
                (
                    StatusIcon::Check,
                    lbl,
                    pal.ok,
                    pal.ok.gamma_multiply(soft_a),
                    pal.ok.gamma_multiply(line_a),
                )
            }
            (true, false) => {
                let lbl = if self.reading.cpu_source == CpuSource::PowerMeter {
                    "Power Meter"
                } else {
                    "RAPL"
                };
                (
                    StatusIcon::Check,
                    lbl.to_string(),
                    pal.ok,
                    pal.ok.gamma_multiply(soft_a),
                    pal.ok.gamma_multiply(line_a),
                )
            }
            (false, true) => (
                StatusIcon::Check,
                gpu_tag.to_string(),
                pal.ok,
                pal.ok.gamma_multiply(soft_a),
                pal.ok.gamma_multiply(line_a),
            ),
            (false, false) => (
                StatusIcon::Wave,
                t("Gesch\u{00e4}tzt", "Estimated").to_string(),
                pal.ink_muted,
                pal.input_ground,
                pal.rule,
            ),
        }
    }

    /// Optional hover tooltip detailing active Smart Plug host and underlying component sensors.
    pub(crate) fn status_badge_tooltip(&self) -> Option<String> {
        if !self.reading.wall_measured {
            return None;
        }
        let host = self.settings.smart_plug.host.trim();
        let host_lbl = if host.is_empty() { "LAN" } else { host };
        Some(format!(
            "Smart Plug ({}) \u{00b7} {} \u{00b7} {}",
            host_lbl,
            cpu_source_label(self.reading.cpu_source),
            gpu_source_label(self.reading.gpu_source)
        ))
    }

    /// Renders active alert / battery / startup banners cleanly. Returns `true` if anything was rendered.
    pub(crate) fn render_state_banners(&self, ui: &mut egui::Ui, pal: &ThemePalette) -> bool {
        let mut drew = false;

        // 1. Debounced high-wattage alert banner (coral-red + warning triangle)
        if self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0 {
            let bg = pal
                .danger
                .gamma_multiply(if pal.is_light { 0.10 } else { 0.14 });
            let border = pal
                .danger
                .gamma_multiply(if pal.is_light { 0.34 } else { 0.42 });
            egui::Frame::none()
                .fill(bg)
                .stroke(Stroke::new(1.0_f32, border))
                .rounding(Rounding::same(RADIUS_CONTROL))
                .inner_margin(Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (ic_r, _) =
                            ui.allocate_exact_size(Vec2::new(13.0, 14.0), Sense::hover());
                        draw_warn_triangle_icon(ui.painter(), ic_r.center(), 12.0, pal.danger);
                        ui.label(
                            RichText::new(tr!(
                                "Hohe Last ({:.0} W)",
                                "High load ({:.0} W)",
                                self.reading.watts
                            ))
                            .font(font_semi(TYPE_SM))
                            .color(pal.danger),
                        );
                        ui.label(
                            RichText::new(tr!(
                                "\u{00b7} Limit {:.0} W \u{00fc}berschritten (3/3)",
                                "\u{00b7} Limit {:.0} W exceeded (3/3)",
                                self.settings.high_watt_alert_w
                            ))
                            .font(font_ui(TYPE_SM))
                            .color(pal.danger),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let mut right_parts = Vec::new();
                            if let Some(ref fg) = self.reading.fg {
                                right_parts.push(fg.clone());
                            }
                            if let Some(gu) = self.reading.gpu_util.filter(|v| v.is_finite()) {
                                right_parts.push(format!("GPU {:.0} %", gu));
                            }
                            if !right_parts.is_empty() {
                                ui.label(
                                    RichText::new(right_parts.join(" \u{00b7} "))
                                        .font(font_ui(TYPE_XS))
                                        .color(pal.danger),
                                );
                            }
                        });
                    });
                });
            drew = true;
        }

        // 2. Battery status banner (amber on battery, red <= 20%, emerald on AC)
        if self.reading.battery.present {
            if drew {
                ui.add_space(6.0);
            }
            self.render_battery_banner(ui, pal);
            drew = true;
        }

        // 3. Startup waiting state (no fake initial value)
        if !self.has_real_reading && self.reading.watts <= 0.0 {
            if drew {
                ui.add_space(6.0);
            }
            egui::Frame::none()
                .fill(pal.input_ground)
                .stroke(Stroke::new(1.0_f32, pal.rule_strong))
                .rounding(Rounding::same(RADIUS_CONTROL))
                .inner_margin(Margin::symmetric(10.0, 7.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(t(
                            "Startphase: Erster Hardware-Messwert wird eingelesen ...",
                            "Starting up: reading first hardware power sample ...",
                        ))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink_muted),
                    );
                });
            drew = true;
        }

        drew
    }

    fn render_battery_banner(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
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
                    "Akkubetrieb ({}) \u{00b7} Entladung {} W (direkt gemessen)",
                    "On battery ({}) \u{00b7} Discharging {} W (measured directly)",
                    pct_str,
                    fmt_dec(w, 1)
                )
            } else {
                tr!("Akkubetrieb ({})", "On battery ({})", pct_str)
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

        let bg = bat_col.gamma_multiply(if pal.is_light { 0.10 } else { 0.13 });
        let border = bat_col.gamma_multiply(if pal.is_light { 0.30 } else { 0.36 });
        egui::Frame::none()
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .rounding(Rounding::same(RADIUS_CONTROL))
            .inner_margin(Margin::symmetric(10.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (icon_rect, _) =
                        ui.allocate_exact_size(Vec2::new(16.0, 10.0), Sense::hover());
                    draw_battery_icon(ui.painter(), icon_rect, bat.percent, bat_col);
                    ui.label(RichText::new(text).font(font_ui(TYPE_SM)).color(bat_col));
                });
            });
    }

    fn live_session_snapshot(&self) -> LiveSessionSnapshot {
        let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
        let s = &mgr.s;
        let dur_s = mgr.dur_s();
        let total_count = mgr.total_stats.count;
        let canonical_avg_w = if dur_s >= 60.0 {
            Some(s.wh / (dur_s / 3600.0))
        } else if total_count > 0 {
            Some(mgr.total_stats.avg())
        } else if dur_s >= 5.0 {
            Some(s.wh / (dur_s / 3600.0))
        } else {
            None
        };
        let latest_spike = s.spikes.last().map(|sp| {
            let idx = s.spikes.len().saturating_sub(1);
            let label = sp
                .fg
                .clone()
                .or_else(|| sp.procs.first().map(|p| p.n.clone()))
                .unwrap_or_else(|| sp.cause_line());
            let rise_w = (sp.peak - sp.base).max(sp.cpu_rise.max(sp.gpu_rise)).max(0.0);
            LatestSpikeSnapshot {
                idx,
                start: sp.start,
                peak: sp.peak,
                rise_w,
                label,
                extra_ct: sp.extra_ct,
            }
        });
        LiveSessionSnapshot {
            dur_s,
            wh: s.wh,
            cost: s.cost,
            start: s.start,
            canonical_avg_w,
            min_w: mgr.total_stats.min.or(s.min_w),
            max_w: mgr.total_stats.max.max(s.peak.w),
            peak_w: s.peak.w,
            spike_count: s.spikes.len(),
            latest_spike,
        }
    }

    fn monthly_budget_snapshot(&self) -> Option<BudgetSnapshot> {
        if self.settings.monthly_budget <= 0.0 {
            return None;
        }
        let today = daybook::today();
        let budget_ct = self.settings.monthly_budget * 100.0;
        let (spent_ct, projection_ct) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            (
                mgr.days.total(month_start(today), today).cost,
                daybook::month_projection(&mgr.days, today),
            )
        };
        let share = (spent_ct / budget_ct) as f32;
        let proj_share = (projection_ct / budget_ct) as f32;
        Some(BudgetSnapshot {
            budget_ct,
            spent_ct,
            projection_ct,
            share,
            peak_share: share.max(proj_share),
        })
    }

    // =========================================================================
    // MAIN DISPATCH FOR "NOW" TAB
    // =========================================================================
    pub(crate) fn render_tab_live(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        match skin_layout(&self.settings.theme) {
            SkinLayout::Rail => self.render_tab_live_rail(ui, pal),
            SkinLayout::Cockpit => self.render_tab_live_cockpit(ui, ctx, pal),
            SkinLayout::Instrument | SkinLayout::Label => {
                self.render_tab_live_vertical(ui, pal);
            }
        }
    }

    // =========================================================================
    // 1. INSTRUMENT & 4. EU ENERGY LABEL (Vertical Nativ+ Layout)
    // =========================================================================
    fn render_tab_live_vertical(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        if self.render_state_banners(ui, pal) {
            ui.add_space(8.0);
        }

        // Hero Row (175 W + EU Badge | 6.1 ct/h)
        self.render_hero_row(
            ui,
            pal,
            t("Aktuelle Leistung", "Current power"),
            t("Laufende Kosten", "Running cost"),
            TYPE_2XL,
        );

        // Classic EU Energy Label A-G spectrum bar exclusively for the EU Label skin
        if !is_brand() {
            ui.add_space(6.0);
            self.render_eu_scale_strip(ui, pal);
        }

        ui.add_space(10.0);

        // Power Curve (soft borderless card in dark, ultra-subtle hairline in light — no box cage!)
        card(ui, pal, RADIUS_CARD, Vec2::new(11.0, 9.0), |ui| {
            self.render_chart_with_options(ui, pal, 102.0, None, false);
        });
        ui.add_space(10.0);

        // Consumer Breakdown in the native Win11 Hover-Card row pattern
        let dpms_note = if self.reading.monitor_factor <= 0.05 {
            t("DPMS Aus", "DPMS Off")
        } else if self.reading.monitor_factor < 0.95 {
            t("DPMS Gedimmt", "DPMS Dimmed")
        } else {
            t("DPMS Aktiv", "DPMS Active")
        };
        let bd_sub = if self.reading.battery.on_battery {
            t("Akkubetrieb (direkt)", "Battery (direct)").to_string()
        } else {
            format!(
                "{} ({:.0} %) \u{00b7} {}",
                psu_rating_label(&self.settings.psu_rating),
                self.reading.eff * 100.0,
                dpms_note
            )
        };
        card(ui, pal, RADIUS_CARD, Vec2::new(11.0, 9.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Verbraucher-Aufschl\u{00fc}sselung", "Power breakdown"))
                        .font(font_semi(TYPE_MD))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(&bd_sub)
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_muted),
                    );
                });
            });
            ui.add_space(8.0);
            self.render_breakdown_rows(ui, pal, false);
        });
        ui.add_space(10.0);

        // Box-free 3-Column Metadata Trio between two 1 px hairlines (matches Power Hover Card)
        let snap = self.live_session_snapshot();
        self.render_vertical_metric_trio(ui, pal, &snap);

        ui.add_space(8.0);
        self.render_provenance_footer(ui, pal);
    }

    // =========================================================================
    // 2. SILENT TELEMETRY RAIL (Hairline-Separated Horizontal Zones, ZERO Card Cages!)
    // =========================================================================
    fn render_tab_live_rail(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let mut any_banner = false;
        let has_banner = (self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0)
            || self.reading.battery.present
            || (!self.has_real_reading && self.reading.watts <= 0.0);
        if has_banner {
            egui::Frame::none()
                .inner_margin(Margin {
                    left: 16.0,
                    right: 16.0,
                    top: 10.0,
                    bottom: 0.0,
                })
                .show(ui, |ui| {
                    any_banner = self.render_state_banners(ui, pal);
                });
        }

        let snap = self.live_session_snapshot();
        let budget = self.monthly_budget_snapshot();

        // ZONE 1: Hero + Edge-to-Edge Area Chart
        egui::Frame::none()
            .inner_margin(Margin {
                left: 16.0,
                right: 16.0,
                top: if any_banner { 10.0 } else { 13.0 },
                bottom: 12.0,
            })
            .show(ui, |ui| {
                let tariff_sub = format!(
                    "{} {}/kWh \u{00b7} {}",
                    fmt_dec(self.settings.price_ct, 1),
                    i18n::cent_unit(),
                    psu_rating_label(&self.settings.psu_rating)
                );
                self.render_hero_row(
                    ui,
                    pal,
                    t("Systemleistung", "System power"),
                    &tariff_sub,
                    TYPE_2XL,
                );
                ui.add_space(10.0);

                let chart_sub = match snap.canonical_avg_w {
                    Some(avg) => tr!(
                        "\u{00d8} {:.0} W \u{00b7} Peak {:.0} W",
                        "Avg {:.0} W \u{00b7} Peak {:.0} W",
                        avg,
                        snap.peak_w
                    ),
                    None => t("Warte auf Messdaten", "Waiting for readings").to_string(),
                };
                self.render_chart_with_options(ui, pal, 106.0, Some(&chart_sub), true);
            });

        // Full-bleed hairline divider 1
        self.draw_full_hairline(ui, pal);

        // ZONE 2: 3-Column Hairline Metric Strip (Session | Monthly Budget | Spikes)
        let strip_w = ui.available_width();
        let strip_h = 72.0;
        let (strip_rect, _) = ui.allocate_exact_size(Vec2::new(strip_w, strip_h), Sense::hover());
        let col_w = strip_w / 3.0;

        // Vertical hairline separators between the 3 columns
        for c in 1..3 {
            let x = strip_rect.left() + col_w * c as f32;
            ui.painter().line_segment(
                [Pos2::new(x, strip_rect.top()), Pos2::new(x, strip_rect.bottom())],
                Stroke::new(1.0_f32, pal.rule),
            );
        }

        let cell_rect = |idx: usize| -> Rect {
            Rect::from_min_size(
                Pos2::new(strip_rect.left() + col_w * idx as f32, strip_rect.top()),
                Vec2::new(col_w, strip_h),
            )
        };

        // Cell 1: Session (use `new_child` so parent cursor stays cleanly at `strip_rect.bottom()`)
        let c0 = cell_rect(0);
        {
            let mut cui =
                ui.new_child(egui::UiBuilder::new().max_rect(c0.shrink2(Vec2::new(14.0, 9.0))));
            cui.spacing_mut().item_spacing.y = 2.0;
            cui.label(
                RichText::new(t("Sitzung", "Session"))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink_muted),
            );
            cui.label(
                RichText::new(fmt_euro(snap.cost))
                    .font(font_semi(TYPE_LG))
                    .color(pal.ink),
            );
            cui.label(
                RichText::new(format!(
                    "{} kWh \u{00b7} {}",
                    fmt_dec(snap.wh / 1000.0, 2),
                    fmt_dur(snap.dur_s)
                ))
                .font(font_ui(TYPE_XS))
                .color(pal.ink_faint),
            );
        }

        // Cell 2: Monthly Budget
        let c1 = cell_rect(1);
        let budget_resp = ui
            .interact(c1, egui::Id::new("rail_budget_cell"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if budget_resp.hovered() {
            ui.painter().rect_filled(c1, Rounding::ZERO, pal.hover.gamma_multiply(0.50));
        }
        {
            let mut cui =
                ui.new_child(egui::UiBuilder::new().max_rect(c1.shrink2(Vec2::new(14.0, 9.0))));
            cui.spacing_mut().item_spacing.y = 2.0;
            cui.label(
                RichText::new(t("Monatsbudget", "Monthly budget"))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink_muted),
            );
            if let Some(ref b) = budget {
                let pct_col = if b.peak_share >= 1.0 {
                    pal.danger
                } else if b.peak_share >= 0.80 {
                    pal.warn
                } else {
                    pal.ok
                };
                cui.label(
                    RichText::new(format!("{:.0} %", b.share * 100.0))
                        .font(font_semi(TYPE_LG))
                        .color(pct_col),
                );
                cui.label(
                    RichText::new(format!("{} / {}", fmt_euro(b.spent_ct), fmt_euro(b.budget_ct)))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                );
            } else {
                cui.label(
                    RichText::new("\u{2013}")
                        .font(font_semi(TYPE_LG))
                        .color(pal.ink_muted),
                );
                cui.label(
                    RichText::new(t("festlegen", "set limit"))
                        .font(font_ui(TYPE_XS))
                        .color(pal.action),
                );
            }
        }
        if budget_resp.clicked() {
            if budget.is_some() {
                self.switch_tab(ActiveTab::Sessions);
            } else {
                self.switch_tab(ActiveTab::Settings);
            }
        }

        // Cell 3: Spikes
        let c2 = cell_rect(2);
        let spike_resp = ui
            .interact(c2, egui::Id::new("rail_spike_cell"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if spike_resp.hovered() {
            ui.painter().rect_filled(c2, Rounding::ZERO, pal.hover.gamma_multiply(0.50));
        }
        {
            let mut cui =
                ui.new_child(egui::UiBuilder::new().max_rect(c2.shrink2(Vec2::new(14.0, 9.0))));
            cui.spacing_mut().item_spacing.y = 2.0;
            cui.label(
                RichText::new(t("Spitzen", "Spikes"))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink_muted),
            );
            if let Some(ref sp) = snap.latest_spike {
                cui.label(
                    RichText::new(format!("{:.0} W", sp.peak))
                        .font(font_semi(TYPE_LG))
                        .color(pal.warn),
                );
                cui.label(
                    RichText::new(format!("{} \u{00b7} {}", fmt_clock(sp.start), sp.label))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                );
            } else {
                cui.label(
                    RichText::new(t("Stabil", "Calm"))
                        .font(font_semi(TYPE_LG))
                        .color(pal.ok),
                );
                cui.label(
                    RichText::new(t("0 Spikes", "0 spikes"))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                );
            }
        }
        if spike_resp.clicked() {
            self.open_spike_idx = snap.latest_spike.as_ref().map(|s| s.idx);
            self.switch_tab(ActiveTab::Spikes);
        }

        // Full-bleed hairline divider 2
        self.draw_full_hairline(ui, pal);

        // ZONE 3: Hairline Components Breakdown (Hover-Card 3px row pattern)
        egui::Frame::none()
            .inner_margin(Margin {
                left: 16.0,
                right: 16.0,
                top: 12.0,
                bottom: 10.0,
            })
            .show(ui, |ui| {
                let gpu_str = self
                    .reading
                    .gpu_util
                    .map(|u| format!("{:.0} %", u))
                    .unwrap_or_else(|| "\u{2013}".to_string());
                let temp_str = self
                    .reading
                    .gpu_temp
                    .filter(|v| v.is_finite())
                    .map(|t| format!(" \u{00b7} {:.0} \u{00b0}C", t))
                    .unwrap_or_default();
                let telem = format!("CPU {:.0} % \u{00b7} GPU {}{}", self.reading.util, gpu_str, temp_str);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Komponenten", "Components"))
                            .font(font_semi(TYPE_MD))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(telem)
                                .font(font_ui(TYPE_XS))
                                .color(pal.ink_muted),
                        );
                    });
                });
                ui.add_space(8.0);
                self.render_breakdown_rows(ui, pal, false);
            });
    }

    // =========================================================================
    // 3. ULTRAWIDE COCKPIT (730 x 500 True 2-Column Zero-Scroll!)
    // =========================================================================
    fn render_tab_live_cockpit(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        if self.render_state_banners(ui, pal) {
            ui.add_space(10.0);
        }

        let snap = self.live_session_snapshot();
        let budget = self.monthly_budget_snapshot();

        let mut open_spikes: Option<Option<usize>> = None;
        let mut go_tab: Option<ActiveTab> = None;
        let mut do_goodnight = false;
        let mut do_quit = false;

        // 58.5% Left Column (Live Hero + Chart + Breakdown) / 41.5% Right Column (Session + Budget + Spike + Actions)
        two_columns(ui, 0.585, 12.0, |left, right| {
            left.spacing_mut().item_spacing.y = 0.0;
            right.spacing_mut().item_spacing.y = 0.0;

            // Left Card 1: Live Hero + Filled Area Chart (tight spacing guarantees <= 426 px inside 434 px)
            card(left, pal, RADIUS_CARD, Vec2::new(13.0, 9.0), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let tariff = tr!(
                    "Strompreis {} {}/kWh",
                    "Tariff {} {}/kWh",
                    fmt_dec(self.settings.price_ct, 1),
                    i18n::cent_unit()
                );
                self.render_hero_row(
                    ui,
                    pal,
                    t("Live-Leistung", "Live power"),
                    &tariff,
                    TYPE_2XL,
                );
                ui.add_space(5.0);
                let chart_sub = match snap.canonical_avg_w {
                    Some(avg) => tr!(
                        "\u{00d8} {:.0} W \u{00b7} Peak {:.0} W",
                        "Avg {:.0} W \u{00b7} Peak {:.0} W",
                        avg,
                        snap.peak_w
                    ),
                    None => t("Warte auf Messdaten", "Waiting for readings").to_string(),
                };
                self.render_chart_with_options(ui, pal, 108.0, Some(&chart_sub), true);
            });

            left.add_space(8.0);

            // Left Card 2: Compact Hover-Card Breakdown Rows + Semantic Sensor Badge
            card(left, pal, RADIUS_CARD, Vec2::new(13.0, 8.0), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (ic, lbl, fg, bg, border) = self.status_badge_spec(pal);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Woher die Leistung kommt", "Where the power goes"))
                            .font(font_semi(TYPE_MD))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let resp = draw_status_badge(ui, ic, &lbl, fg, bg, border);
                        if let Some(tip) = self.status_badge_tooltip() {
                            resp.on_hover_text(tip);
                        }
                    });
                });
                ui.add_space(6.0);
                self.render_breakdown_rows(ui, pal, true);
            });

            let left_bottom_y = left.min_rect().bottom();

            // Right Card 1: Active Session
            card(right, pal, RADIUS_CARD, Vec2::new(14.0, 14.0), |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Aktive Sitzung", "Active session"))
                            .font(font_semi(TYPE_MD))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(tr!(
                                "seit {} \u{00b7} {}",
                                "since {} \u{00b7} {}",
                                fmt_clock(snap.start),
                                fmt_dur(snap.dur_s)
                            ))
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_muted),
                        );
                    });
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(fmt_euro(snap.cost))
                            .font(font_semi(TYPE_XL))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let avg_str = snap
                            .canonical_avg_w
                            .map(|a| tr!("\u{00d8} {:.0} W", "avg {:.0} W", a))
                            .unwrap_or_else(|| "\u{00d8} \u{2013}".to_string());
                        ui.label(
                            RichText::new(format!(
                                "{} kWh \u{00b7} {}",
                                fmt_dec(snap.wh / 1000.0, 2),
                                avg_str
                            ))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                        );
                    });
                });
                ui.add_space(10.0);
                let sep_w = ui.available_width();
                let (sep_r, _) = ui.allocate_exact_size(Vec2::new(sep_w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [sep_r.left_center(), sep_r.right_center()],
                    Stroke::new(1.0_f32, pal.rule),
                );
                ui.add_space(10.0);

                let min_str = snap
                    .min_w
                    .map(|v| format!("Min {:.0} W", v))
                    .unwrap_or_else(|| "Min \u{2013}".to_string());
                let max_str = format!("Max {:.0} W", snap.max_w);
                let third_str = if let Some(temp) = self.reading.gpu_temp.filter(|v| v.is_finite())
                {
                    format!("GPU {:.0} \u{00b0}C", temp)
                } else {
                    format!("CPU {:.0} %", self.reading.util)
                };
                let (row_r, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::hover());
                let rcy = row_r.center().y;
                ui.painter().text(
                    Pos2::new(row_r.left(), rcy),
                    egui::Align2::LEFT_CENTER,
                    min_str,
                    font_ui(TYPE_XS),
                    pal.ink_muted,
                );
                ui.painter().text(
                    Pos2::new(row_r.center().x, rcy),
                    egui::Align2::CENTER_CENTER,
                    max_str,
                    font_ui(TYPE_XS),
                    pal.ink_muted,
                );
                let temp_col = if self.reading.gpu_temp.is_some_and(|t| t >= 90.0) {
                    pal.danger
                } else if self.reading.gpu_temp.is_some_and(|t| t >= 80.0) {
                    pal.warn
                } else {
                    pal.ink_muted
                };
                ui.painter().text(
                    Pos2::new(row_r.right(), rcy),
                    egui::Align2::RIGHT_CENTER,
                    third_str,
                    font_ui(TYPE_XS),
                    temp_col,
                );
            });

            right.add_space(12.0);

            // Right Card 2: Monthly Budget
            card(right, pal, RADIUS_CARD, Vec2::new(14.0, 14.0), |ui| {
                if let Some(ref b) = budget {
                    let (b_col, b_ic) = if b.peak_share >= 1.0 {
                        (pal.danger, StatusIcon::WarnTriangle)
                    } else if b.peak_share >= 0.80 {
                        (pal.warn, StatusIcon::WarnTriangle)
                    } else {
                        (pal.ok, StatusIcon::Check)
                    };
                    let soft = if pal.is_light { 0.11 } else { 0.14 };
                    let line = if pal.is_light { 0.30 } else { 0.34 };
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t("Monatsbudget", "Monthly budget"))
                                .font(font_semi(TYPE_MD))
                                .color(pal.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            draw_status_badge(
                                ui,
                                b_ic,
                                &format!("{:.0} %", b.share * 100.0),
                                b_col,
                                b_col.gamma_multiply(soft),
                                b_col.gamma_multiply(line),
                            );
                        });
                    });
                    ui.add_space(12.0);
                    let (bar_r, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
                    draw_hover_row_bar(
                        ui.painter(),
                        bar_r,
                        b.share.min(1.0),
                        if b.peak_share >= 1.0 {
                            pal.danger
                        } else if b.peak_share >= 0.80 {
                            pal.warn
                        } else {
                            pal.action_solid
                        },
                        pal,
                    );
                    ui.add_space(12.0);
                    let (sub_r, _) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 17.0), Sense::hover());
                    ui.painter().text(
                        Pos2::new(sub_r.left(), sub_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("{} / {}", fmt_euro(b.spent_ct), fmt_euro(b.budget_ct)),
                        font_ui(TYPE_XS),
                        pal.ink_muted,
                    );
                    ui.painter().text(
                        Pos2::new(sub_r.right(), sub_r.center().y),
                        egui::Align2::RIGHT_CENTER,
                        tr!("Prognose {}", "Forecast {}", fmt_euro(b.projection_ct)),
                        font_ui(TYPE_XS),
                        pal.ink_muted,
                    );
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t("Monatsbudget", "Monthly budget"))
                                .font(font_semi(TYPE_MD))
                                .color(pal.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let set_btn = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(t("Festlegen", "Set limit"))
                                            .font(font_semi(TYPE_SM))
                                            .color(pal.action),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            if set_btn.clicked() {
                                go_tab = Some(ActiveTab::Settings);
                            }
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(t(
                            "Optionales Monatslimit in den Einstellungen aktivieren.",
                            "Enable an optional monthly limit in Settings.",
                        ))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                    );
                }
            });

            right.add_space(12.0);

            // Right Card 3: Latest Spike
            card(right, pal, RADIUS_CARD, Vec2::new(14.0, 14.0), |ui| {
                let soft = if pal.is_light { 0.11 } else { 0.14 };
                let line = if pal.is_light { 0.30 } else { 0.34 };
                if let Some(ref sp) = snap.latest_spike {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t("Letzte Lastspitze", "Latest spike"))
                                .font(font_semi(TYPE_MD))
                                .color(pal.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            draw_status_badge(
                                ui,
                                StatusIcon::WarnTriangle,
                                &format!("+{:.0} W", sp.rise_w),
                                pal.warn,
                                pal.warn.gamma_multiply(soft),
                                pal.warn.gamma_multiply(line),
                            );
                        });
                    });
                    ui.add_space(10.0);
                    let (row_r, resp) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let top_y = row_r.top() + 9.0;
                    let bot_y = row_r.bottom() - 7.0;
                    let clip = Rect::from_min_max(
                        row_r.min,
                        Pos2::new((row_r.right() - 62.0).max(row_r.left() + 40.0), row_r.bottom()),
                    );
                    ui.painter().with_clip_rect(clip).text(
                        Pos2::new(row_r.left(), top_y),
                        egui::Align2::LEFT_CENTER,
                        tr!(
                            "{} \u{00b7} {} \u{00b7} bis {:.0} W",
                            "{} \u{00b7} {} \u{00b7} up to {:.0} W",
                            sp.label,
                            fmt_clock(sp.start),
                            sp.peak
                        ),
                        font_ui(TYPE_SM),
                        if resp.hovered() { pal.action } else { pal.ink },
                    );
                    ui.painter().text(
                        Pos2::new(row_r.right(), top_y),
                        egui::Align2::RIGHT_CENTER,
                        format!("+{}", fmt_money_ct(sp.extra_ct)),
                        font_semi(TYPE_SM),
                        pal.warn,
                    );
                    let count_sub = if snap.spike_count == 1 {
                        t("1 Spitze in dieser Sitzung", "1 spike in this session").to_string()
                    } else {
                        tr!(
                            "{} Spitzen in dieser Sitzung",
                            "{} spikes in this session",
                            snap.spike_count
                        )
                    };
                    ui.painter().text(
                        Pos2::new(row_r.left(), bot_y),
                        egui::Align2::LEFT_CENTER,
                        count_sub,
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                    ui.painter().text(
                        Pos2::new(row_r.right(), bot_y),
                        egui::Align2::RIGHT_CENTER,
                        t("Details \u{2192}", "Details \u{2192}"),
                        font_ui(TYPE_XS),
                        if resp.hovered() {
                            pal.action
                        } else {
                            pal.ink_faint
                        },
                    );
                    if resp.clicked() {
                        open_spikes = Some(Some(sp.idx));
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t("Letzte Lastspitze", "Latest spike"))
                                .font(font_semi(TYPE_MD))
                                .color(pal.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            draw_status_badge(
                                ui,
                                StatusIcon::Check,
                                t("Stabil", "Calm"),
                                pal.ok,
                                pal.ok.gamma_multiply(soft),
                                pal.ok.gamma_multiply(line),
                            );
                        });
                    });
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(t(
                            "Noch keine Lastspitze in dieser Sitzung.",
                            "No power spikes recorded in this session yet.",
                        ))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                    );
                }
            });

            // Align bottom action bar flush with the bottom edge of the left column (zero dead void).
            let action_h = 36.0;
            let align_gap = (left_bottom_y - action_h - right.cursor().top()).max(10.0);
            right.add_space(align_gap);

            // Bottom Action Row inside Right Column: flat hover controls [Good night] [Claude] [Quit (danger)]
            let row_w = right.available_width();
            let (act_rect, _) = right.allocate_exact_size(Vec2::new(row_w, action_h), Sense::hover());
            let gap = 6.0;
            let quit_w = 34.0;
            let claude_w = 66.0;
            let night_w = (row_w - quit_w - claude_w - gap * 2.0).max(80.0);

            // 1. Flat Good night button (moon icon, subtle `pal.hover` on hover)
            let night_rect =
                Rect::from_min_size(act_rect.min, Vec2::new(night_w, act_rect.height()));
            let night_resp = right
                .interact(night_rect, egui::Id::new("cockpit_goodnight"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let night_draw = if night_resp.is_pointer_button_down_on() {
                night_rect.shrink(0.6)
            } else {
                night_rect
            };
            let night_bg = if night_resp.hovered() {
                pal.hover
            } else {
                pal.input_ground
            };
            right
                .painter()
                .rect_filled(night_draw, Rounding::same(RADIUS_CONTROL), night_bg);
            let night_lbl = t("Gute Nacht", "Good night");
            let night_fg = if night_resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let ng = right
                .painter()
                .layout_no_wrap(night_lbl.to_string(), font_semi(TYPE_SM), night_fg);
            let content_w = 14.0 + 5.0 + ng.size().x;
            let start_x = night_draw.center().x - content_w * 0.5;
            draw_moon_icon(
                right.painter(),
                Pos2::new(start_x + 6.0, night_draw.center().y),
                night_fg,
                night_bg,
            );
            right.painter().galley(
                Pos2::new(start_x + 16.0, night_draw.center().y - ng.size().y * 0.5),
                ng,
                night_fg,
            );
            if night_resp
                .on_hover_text(t(
                    "Schlie\u{00df}t die Session ab und zeigt den Beleg",
                    "Ends the session and shows the receipt",
                ))
                .clicked()
            {
                do_goodnight = true;
            }

            // 2. Flat Claude toggle button
            let cl_rect = Rect::from_min_size(
                Pos2::new(night_rect.right() + gap, act_rect.top()),
                Vec2::new(claude_w, act_rect.height()),
            );
            let cl_resp = right
                .interact(cl_rect, egui::Id::new("cockpit_claude"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let cl_on = self.claude_bar_open;
            let cl_draw = if cl_resp.is_pointer_button_down_on() {
                cl_rect.shrink(0.6)
            } else {
                cl_rect
            };
            right.painter().rect_filled(
                cl_draw,
                Rounding::same(RADIUS_CONTROL),
                if cl_on {
                    pal.action
                        .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 })
                } else if cl_resp.hovered() {
                    pal.hover
                } else {
                    pal.input_ground
                },
            );
            right.painter().text(
                cl_draw.center(),
                egui::Align2::CENTER_CENTER,
                "Claude",
                if cl_on {
                    font_semi(TYPE_SM)
                } else {
                    font_ui(TYPE_SM)
                },
                if cl_on {
                    pal.action
                } else if cl_resp.hovered() {
                    pal.ink
                } else {
                    pal.ink_muted
                },
            );
            if cl_resp
                .on_hover_text(t("Claude-Leiste (Strg+K)", "Claude prompt bar (Ctrl+K)"))
                .clicked()
            {
                self.claude_bar_open = !self.claude_bar_open;
            }

            // 3. Coral-Red Danger Quit icon button (strictly red semantics, NEVER green!)
            let q_rect = Rect::from_min_size(
                Pos2::new(cl_rect.right() + gap, act_rect.top()),
                Vec2::new(quit_w, act_rect.height()),
            );
            let q_resp = right
                .interact(q_rect, egui::Id::new("cockpit_quit"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let q_draw = if q_resp.is_pointer_button_down_on() {
                q_rect.shrink(0.6)
            } else {
                q_rect
            };
            let (q_bg, q_fg) = if q_resp.hovered() {
                (pal.danger_solid, pal.danger_ink)
            } else {
                (
                    pal.danger
                        .gamma_multiply(if pal.is_light { 0.10 } else { 0.14 }),
                    pal.danger,
                )
            };
            right
                .painter()
                .rect_filled(q_draw, Rounding::same(RADIUS_CONTROL), q_bg);
            draw_power_icon(right.painter(), q_draw.center(), 14.0, q_fg);
            if q_resp
                .on_hover_text(t("Strom-Widget beenden", "Quit Strom-Widget"))
                .clicked()
            {
                do_quit = true;
            }
        });

        if let Some(tab) = go_tab {
            self.switch_tab(tab);
        }
        if let Some(idx) = open_spikes {
            self.open_spike_idx = idx;
            self.switch_tab(ActiveTab::Spikes);
        }
        if do_goodnight {
            self.trigger_goodnight(ctx);
        }
        if do_quit {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    // =========================================================================
    // SHARED NATIV+ BUILDING BLOCKS
    // =========================================================================

    /// Full-width 1px hairline divider (for Silent Telemetry Rail).
    fn draw_full_hairline(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
        ui.painter().line_segment(
            [Pos2::new(r.left(), r.center().y), Pos2::new(r.right(), r.center().y)],
            Stroke::new(1.0_f32, pal.rule),
        );
    }

    /// Hero live figures row: Left = Label + EU Badge + Large Watts, Right = Label + ct/h.
    fn render_hero_row(
        &self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        left_label: &str,
        right_label: &str,
        watt_font: f32,
    ) {
        let watts = self.reading.watts;
        let cls = class_of(watts);
        let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
        let num_col = if alert {
            pal.danger
        } else {
            number_color(watts, pal)
        };
        let watt_str = if self.has_real_reading || watts > 0.0 {
            format!("{:.0}", watts)
        } else {
            "\u{2013}".to_string()
        };
        let ct_per_h = (watts / 1000.0) * self.settings.price_ct;
        let money = fmt_money_ct(ct_per_h);
        let (cost_num, cost_unit) = match money.rsplit_once(' ') {
            Some((n, u)) => (n.to_string(), format!("{}/h", u)),
            None => (money, "/h".to_string()),
        };

        let avail_w = ui.available_width();
        let (row, _) = ui.allocate_exact_size(Vec2::new(avail_w, 50.0), Sense::hover());
        let label_y = row.top() + 8.0;
        let val_bot = row.bottom() - 1.0;

        // Left: Label + EU class badge
        let lbl_rect = ui.painter().text(
            Pos2::new(row.left(), label_y),
            egui::Align2::LEFT_CENTER,
            left_label,
            font_ui(TYPE_SM),
            pal.ink_muted,
        );
        let arrow_w = if is_brand() { 23.0 } else { 28.0 };
        let arrow_rect = Rect::from_min_size(
            Pos2::new(row.left() + lbl_rect.width() + 7.0, label_y - 8.0),
            Vec2::new(arrow_w, 16.0),
        );
        draw_class_arrow(
            ui.painter(),
            arrow_rect,
            6.0,
            class_bg_color(cls),
            cls,
            pal,
            TYPE_XS,
        );
        ui.interact(arrow_rect, ui.id().with("live_hero_eu"), Sense::hover())
            .on_hover_text(t(
                "EU-Energieklasse nach Leistung\nA unter 150 W, je Klasse +100 W, G ab 650 W",
                "EU energy class by power\nA below 150 W, +100 W per class, G from 650 W",
            ));

        // Left: Big SemiBold watts (`28 pt`) + UI unit (`12 pt`)
        let wg = ui
            .painter()
            .layout_no_wrap(watt_str, font_semi(watt_font), num_col);
        let ws = wg.size();
        ui.painter().galley(Pos2::new(row.left(), val_bot - ws.y), wg, num_col);
        ui.painter().text(
            Pos2::new(row.left() + ws.x + 3.0, val_bot - 5.0),
            egui::Align2::LEFT_BOTTOM,
            "W",
            font_ui(TYPE_MD),
            pal.ink_muted,
        );

        // Right: Label + Running ct/h right-aligned (`font_semi(TYPE_XL)` + `font_ui(TYPE_SM)`)
        ui.painter().text(
            Pos2::new(row.right(), label_y),
            egui::Align2::RIGHT_CENTER,
            right_label,
            font_ui(TYPE_SM),
            pal.ink_muted,
        );
        let ug = ui
            .painter()
            .layout_no_wrap(cost_unit, font_ui(TYPE_SM), pal.ink_muted);
        let ng = ui
            .painter()
            .layout_no_wrap(cost_num, font_semi(TYPE_XL), pal.ink);
        let u_x = row.right() - ug.size().x;
        let n_x = u_x - 3.0 - ng.size().x;
        let ng_h = ng.size().y;
        let ug_h = ug.size().y;
        ui.painter().galley(Pos2::new(n_x, val_bot - ng_h - 1.0), ng, pal.ink);
        ui.painter()
            .galley(Pos2::new(u_x, val_bot - ug_h - 3.0), ug, pal.ink_muted);
    }

    /// Signature compact A-G EU Energy Label spectrum bar (shown only in `SkinLayout::Label`).
    fn render_eu_scale_strip(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let cur_cls = class_of(self.reading.watts);
        let classes = ["A", "B", "C", "D", "E", "F", "G"];
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 20.0), Sense::hover());
        let gap = 3.0;
        let seg_w = ((w - gap * 6.0) / 7.0).max(16.0);
        for (i, &cls) in classes.iter().enumerate() {
            let active = cls == cur_cls;
            let mut r = Rect::from_min_size(
                Pos2::new(rect.left() + i as f32 * (seg_w + gap), rect.top() + 1.0),
                Vec2::new(seg_w, rect.height() - 2.0),
            );
            if active && i == 0 {
                r.min.x += 0.5;
            }
            let bg = class_bg_color(cls);
            let fill = if active { bg } else { bg.gamma_multiply(0.28) };
            let outline = if active {
                Stroke::new(1.5_f32, pal.ink)
            } else {
                Stroke::NONE
            };
            draw_class_arrow_outlined(ui.painter(), r, 5.0, fill, cls, pal, TYPE_XS, outline);
        }
    }

    /// Stacked multi-color split bar + 5 crisp graphic bar rows:
    /// `[7px dot] Name | [rounded horizontal bar in category color] | 34 W | [✓ Measured / ~ Estimated]`
    fn render_breakdown_rows(&self, ui: &mut egui::Ui, pal: &ThemePalette, compact: bool) {
        let r = &self.reading;
        let mon_label = if r.monitor_factor <= 0.05 {
            t("Monitore (aus)", "Monitors (off)").to_string()
        } else if r.monitor_factor < 0.95 {
            t("Monitore (ged.)", "Monitors (dim)").to_string()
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
        } else if self.settings.monitors.len() > 1 {
            tr!(
                "Monitore ({})",
                "Monitors ({})",
                self.settings.monitors.len()
            )
        } else {
            t("Monitore", "Monitors").to_string()
        };

        let parts: [(&str, f64, bool, Color32); 5] = [
            (
                t("CPU", "CPU"),
                r.parts.cpu.w,
                r.parts.cpu.src == "gem.",
                pal.cat_cpu,
            ),
            (
                t("GPU", "GPU"),
                r.parts.gpu.w,
                r.parts.gpu.src == "gem.",
                pal.cat_gpu,
            ),
            (
                t("Restsystem", "Rest of PC"),
                r.parts.rest.w,
                r.parts.rest.src == "gem.",
                pal.cat_rest,
            ),
            (&mon_label, r.parts.mon.w, false, pal.cat_mon),
            (
                t("Netzteil (80+)", "PSU loss"),
                r.parts.psu.w,
                false,
                pal.cat_psu,
            ),
        ];

        let total_w = parts
            .iter()
            .map(|p| if p.1.is_finite() { p.1.max(0.0) } else { 0.0 })
            .sum::<f64>()
            .max(1.0);

        // EU Label skin keeps an ultra-thin 3 px pill summary bar at top; Nativ+ skins omit it
        // so the per-row 3 px hover-card bars below stand cleanly with zero visual duplication.
        if !is_brand() {
            let weights: [f64; 5] = [parts[0].1, parts[1].1, parts[2].1, parts[3].1, parts[4].1];
            let bar_w = ui.available_width();
            let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 3.0), Sense::hover());
            ui.painter()
                .rect_filled(bar_rect, Rounding::same(RADIUS_PILL), pal.input_ground);
            let seg_widths = compute_breakdown_segment_widths(&weights, bar_w, SEG_GAP);
            let mut x = bar_rect.left();
            for (orig_idx, seg_w) in seg_widths {
                let (name, w, _, col) = parts[orig_idx];
                let seg = Rect::from_min_size(
                    Pos2::new(x, bar_rect.top()),
                    Vec2::new(seg_w, bar_rect.height()),
                );
                ui.painter().rect_filled(seg, Rounding::same(RADIUS_PILL), col);
                ui.interact(seg, ui.id().with(("bd_seg", orig_idx)), Sense::hover())
                    .on_hover_text(format!("{} \u{00b7} {:.0} W", name, w));
                x += seg_w + SEG_GAP;
            }
            ui.add_space(if compact { 5.0 } else { 8.0 });
        }

        // Hover-Card row pattern (`hover_render.rs`):
        // Line 1: [7px dot] Name (SemiBold) + [✓ Measured / ~ Estimated] | Share % | 34 W (SemiBold)
        // Line 2: Sleek 3 px rounded progress bar in category color (`draw_hover_row_bar`)
        // Zero implicit item spacing so compact Cockpit height stays exact & zero-scroll.
        let prev_spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        let row_h = if compact { 22.0 } else { 30.0 };
        let row_gap = if compact { 2.0 } else { 4.0 };
        let text_cy_off = if compact { 7.5 } else { 10.5 };
        let bar_y_off = if compact { 17.5 } else { 23.0 };

        for (idx, (name, w, measured, col)) in parts.iter().enumerate() {
            if idx > 0 {
                ui.add_space(row_gap);
            }
            let avail_w = ui.available_width();
            let (row, resp) = ui.allocate_exact_size(Vec2::new(avail_w, row_h), Sense::hover());
            let cy = row.top() + text_cy_off;
            let share_frac = if w.is_finite() {
                (*w / total_w).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let share_pct = share_frac * 100.0;

            // Col 1: 7px category dot
            ui.painter()
                .circle_filled(Pos2::new(row.left() + 3.5, cy), 3.5, *col);

            // Right block: Share % (muted UI) + Watt (SemiBold)
            let watt_g = ui.painter().layout_no_wrap(
                format!("{:.0} W", w),
                font_semi(TYPE_MD),
                pal.ink,
            );
            let pct_g = ui.painter().layout_no_wrap(
                format!("{:.0}%", share_pct),
                font_ui(TYPE_SM),
                pal.ink_muted,
            );
            let watt_x = row.right() - watt_g.size().x;
            let pct_x = watt_x - 8.0 - pct_g.size().x;
            let right_limit = pct_x - 8.0;
            ui.painter()
                .galley(Pos2::new(pct_x, cy - pct_g.size().y * 0.5), pct_g, pal.ink_muted);
            ui.painter()
                .galley(Pos2::new(watt_x, cy - watt_g.size().y * 0.5), watt_g, pal.ink);

            // Left block: Name (SemiBold) + subtle provenance tag (`Measured` / `Estimated`)
            let name_left = row.left() + 14.0;
            let name_g =
                ui.painter()
                    .layout_no_wrap((*name).to_string(), font_semi(TYPE_MD), pal.ink);
            let name_w = name_g.size().x;
            let name_h = name_g.size().y;
            let name_clip = Rect::from_min_max(
                Pos2::new(name_left, row.top()),
                Pos2::new(right_limit.max(name_left + 32.0), row.bottom()),
            );
            ui.painter().with_clip_rect(name_clip).galley(
                Pos2::new(name_left, cy - name_h * 0.5),
                name_g,
                pal.ink,
            );

            let (src_lbl, src_col) = if *measured {
                (t("Gemessen", "Measured"), pal.ok)
            } else {
                (t("Gesch\u{00e4}tzt", "Estimated"), pal.ink_muted)
            };
            let tag_x = name_left + name_w + 7.0;
            let tag_rem = right_limit - tag_x;
            let src_g = ui
                .painter()
                .layout_no_wrap(src_lbl.to_string(), font_ui(TYPE_XS), src_col);
            if tag_rem >= src_g.size().x + 12.0 {
                let ic_center = Pos2::new(tag_x + 4.5, cy + 0.5);
                if *measured {
                    draw_check_icon(ui.painter(), ic_center, 8.5, src_col);
                } else {
                    draw_wave_icon(ui.painter(), ic_center, 8.5, src_col);
                }
                ui.painter().galley(
                    Pos2::new(tag_x + 11.5, cy + 0.5 - src_g.size().y * 0.5),
                    src_g,
                    src_col,
                );
            }

            // Directly beneath: sleek 3 px rounded progress bar aligned with name text
            let bar_rect = Rect::from_min_max(
                Pos2::new(name_left, row.top() + bar_y_off),
                Pos2::new(row.right(), row.top() + bar_y_off + 3.0),
            );
            draw_hover_row_bar(ui.painter(), bar_rect, share_frac as f32, *col, pal);

            resp.on_hover_text(format!(
                "{} \u{00b7} {:.0} W ({:.0}%) \u{00b7} {}",
                name, w, share_pct, src_lbl
            ));
        }
        ui.spacing_mut().item_spacing.y = prev_spacing_y;
    }

    /// Box-free 3-column metadata trio (`Session | Min / Ø / Max | Spikes`) between two
    /// continuous `1 px` `pal.rule` hairlines (matches the Power Hover Card). Soft `pal.hover`
    /// appears only on the clickable Spikes column.
    fn render_vertical_metric_trio(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        snap: &LiveSessionSnapshot,
    ) {
        let mut open_spikes = false;
        let mut open_idx: Option<usize> = None;

        let w = ui.available_width();
        let strip_h = 70.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, strip_h), Sense::hover());

        // Top & bottom continuous 1 px hairlines
        ui.painter().line_segment(
            [rect.left_top(), rect.right_top()],
            Stroke::new(1.0_f32, pal.rule),
        );
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let col_w = w / 3.0;
        let col_rect = |idx: usize| -> Rect {
            Rect::from_min_size(
                Pos2::new(rect.left() + col_w * idx as f32, rect.top() + 1.0),
                Vec2::new(col_w, (strip_h - 2.0).max(1.0)),
            )
        };

        // Interact with Spikes column FIRST so soft hover background paints cleanly behind text.
        let c2 = col_rect(2);
        let spike_resp = ui
            .interact(c2, egui::Id::new("live_trio_spikes"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if spike_resp.hovered() {
            ui.painter().rect_filled(
                c2.shrink2(Vec2::new(2.0, 4.0)),
                Rounding::same(RADIUS_CONTROL),
                pal.hover,
            );
        }

        // Subtle vertical hairlines between the 3 columns
        for c in 1..3 {
            let dx = rect.left() + col_w * c as f32;
            ui.painter().line_segment(
                [Pos2::new(dx, rect.top() + 10.0), Pos2::new(dx, rect.bottom() - 10.0)],
                Stroke::new(1.0_f32, pal.rule),
            );
        }

        let draw_cell = |ui: &mut egui::Ui, r: Rect, label: &str, value: &str, val_col: Color32, sub: &str| {
            let inner = r.shrink2(Vec2::new(8.0, 6.0));
            let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            cui.set_clip_rect(inner);
            cui.spacing_mut().item_spacing.y = 2.0;
            cui.add(
                egui::Label::new(RichText::new(label).font(font_ui(TYPE_XS)).color(pal.ink_muted))
                    .truncate(),
            );
            cui.add(
                egui::Label::new(RichText::new(value).font(font_semi(TYPE_LG)).color(val_col))
                    .truncate(),
            );
            cui.add(
                egui::Label::new(RichText::new(sub).font(font_ui(TYPE_XS)).color(pal.ink_faint))
                    .truncate(),
            );
        };

        // Col 1: Session (dur) -> Cost / kWh
        draw_cell(
            ui,
            col_rect(0),
            &tr!("Sitzung ({})", "Session ({})", fmt_dur(snap.dur_s)),
            &fmt_euro(snap.cost),
            pal.ink,
            &format!("{} kWh", fmt_dec(snap.wh / 1000.0, 2)),
        );

        // Col 2: Min / Avg / Max
        let avg_txt = snap
            .canonical_avg_w
            .map(|a| format!("{:.0} W", a))
            .unwrap_or_else(|| "\u{2013}".to_string());
        let min_s = snap
            .min_w
            .map(|m| format!("{:.0}", m))
            .unwrap_or_else(|| "\u{2013}".to_string());
        draw_cell(
            ui,
            col_rect(1),
            t("Min / \u{00d8} / Max", "Min / Avg / Max"),
            &avg_txt,
            pal.ink,
            &format!("{} \u{00b7} {:.0} W", min_s, snap.max_w),
        );

        // Col 3: Spikes (clickable)
        if let Some(ref sp) = snap.latest_spike {
            let cnt_lbl = if snap.spike_count == 1 {
                t("1 Spike", "1 spike").to_string()
            } else {
                tr!("{} Spikes", "{} spikes", snap.spike_count)
            };
            draw_cell(
                ui,
                c2,
                t("Spitzen", "Spikes"),
                &cnt_lbl,
                pal.warn,
                &format!("{} +{:.0} W", sp.label, sp.rise_w),
            );
        } else {
            draw_cell(
                ui,
                c2,
                t("Spitzen", "Spikes"),
                t("0 Spikes", "0 spikes"),
                pal.ok,
                t("Ruhige Last", "Steady load"),
            );
        }

        if spike_resp.clicked() {
            open_spikes = true;
            open_idx = snap.latest_spike.as_ref().map(|s| s.idx);
        }

        if open_spikes {
            self.open_spike_idx = open_idx;
            self.switch_tab(ActiveTab::Spikes);
        }
    }

    /// Honest dynamic sensor provenance footer (never hardcodes RAPL/NVML when absent).
    fn render_provenance_footer(&self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let r = &self.reading;
        let gpu_temp_txt = r
            .gpu_temp
            .filter(|v| v.is_finite())
            .map(|t| format!(" \u{00b7} GPU {:.0} \u{00b0}C", t))
            .unwrap_or_default();
        let wall_prefix = if r.wall_measured {
            let h = self.settings.smart_plug.host.trim();
            if h.is_empty() {
                "Smart Plug \u{00b7} ".to_string()
            } else {
                format!("Smart Plug ({h}) \u{00b7} ")
            }
        } else {
            String::new()
        };
        let footer = format!(
            "{}{} \u{00b7} {}{} \u{00b7} {} {}/kWh",
            wall_prefix,
            cpu_source_label(r.cpu_source),
            gpu_source_label(r.gpu_source),
            gpu_temp_txt,
            fmt_dec(self.settings.price_ct, 1),
            i18n::cent_unit()
        );
        ui.label(RichText::new(footer).font(font_ui(TYPE_XS)).color(faint(pal)));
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

    #[test]
    fn cockpit_730x500_stays_zero_scroll_and_trio_truncates_long_spike_label() {
        let (mut app, dir) = crate::ui::flyout::make_test_app("cockpit-zero-scroll");
        app.settings.theme = "cockpit".into();
        app.settings.lang = "de".into();
        app.settings.monthly_budget = 25.0;
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        let pal = ThemePalette::for_id("cockpit");

        // 1. Cockpit 730x500 must fit completely without vertical scrolling (content bottom <= 500.0)
        let mut content_bottom = 0.0_f32;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(730.0, 500.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(pal.ground))
                    .show(ctx, |ui| {
                        let mut body_ui = ui.new_child(
                            egui::UiBuilder::new().max_rect(Rect::from_min_size(
                                Pos2::new(14.0, 56.0),
                                Vec2::new(730.0 - 28.0, 500.0 - 56.0),
                            )),
                        );
                        body_ui.spacing_mut().item_spacing.y = 4.0;
                        app.render_tab_live_cockpit(&mut body_ui, ctx, &pal);
                        content_bottom = body_ui.min_rect().bottom() + 10.0;
                    });
            },
        );
        assert!(
            content_bottom <= 500.0,
            "Cockpit 730x500 overflowed vertically: bottom={content_bottom:.1} > 500.0"
        );

        // 2. Vertical metric trio truncates long spike app names strictly inside strip_h = 70.0
        let snap = LiveSessionSnapshot {
            dur_s: 3600.0,
            wh: 210.0,
            cost: 7.35,
            start: 1_700_000_000_000,
            canonical_avg_w: Some(175.0),
            min_w: Some(68.0),
            max_w: 382.0,
            peak_w: 382.0,
            spike_count: 3,
            latest_spike: Some(LatestSpikeSnapshot {
                idx: 2,
                start: 1_700_001_000_000,
                peak: 382.0,
                rise_w: 142.0,
                label: "Google Chrome Canary Extended Renderer".into(),
                extra_ct: 1.8,
            }),
        };
        let mut trio_h = 0.0_f32;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(432.0, 200.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let y0 = ui.cursor().top();
                    app.render_vertical_metric_trio(ui, &pal, &snap);
                    trio_h = ui.cursor().top() - y0;
                });
            },
        );
        assert!(trio_h <= 75.0, "Metric trio exceeded expected height: {trio_h:.1}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
