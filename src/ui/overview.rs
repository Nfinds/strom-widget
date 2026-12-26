//! Shared overview primitives for Wave 2 (`pulse.rs` Bento Control Center & `horizon.rs`
//! Flat Panorama Dock): interactive 4-part energy breakdown bar, 15-minute sparkline, top
//! consumer preview collector, compact single-line alert strip, layout toggle pill, and the
//! unified `42 px` drill-down topbar.

use crate::format::{fmt_bytes, fmt_clock, fmt_dec};
use crate::i18n::t;
use crate::power::ComputedReading;
use crate::theme::{
    draw_arrow_left_icon, draw_battery_icon, draw_calendar_icon, draw_close_icon, draw_cpu_icon,
    draw_gear_icon, draw_layout_bento_icon, draw_layout_horizon_icon, draw_moon_icon,
    draw_pin_icon, draw_pulse_icon, draw_warn_triangle_icon, draw_wave_icon, font_semi, font_ui,
    is_brand_theme, is_wide_layout, set_brand, skin_layout, toggle_pulse_horizon, SkinLayout,
    ThemePalette, RADIUS_CONTROL, RADIUS_PILL, TYPE_SM, TYPE_XS,
};
use crate::ui::live::compute_breakdown_segment_widths;
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2,
};

/// Height of the shared drill-down topbar when `active_tab != ActiveTab::Live`.
pub(crate) const DRILLDOWN_TOPBAR_H: f32 = 42.0;

/// Four interactive categories displayed in the Energy-Flow bar and breakdown rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnergyPart {
    Cpu,
    Gpu,
    Monitors,
    SystemPsu,
}

impl EnergyPart {
    pub(crate) const fn all() -> [EnergyPart; 4] {
        [
            EnergyPart::Cpu,
            EnergyPart::Gpu,
            EnergyPart::Monitors,
            EnergyPart::SystemPsu,
        ]
    }

    pub(crate) fn watts(self, reading: &ComputedReading) -> f64 {
        let raw = match self {
            EnergyPart::Cpu => reading.parts.cpu.w,
            EnergyPart::Gpu => reading.parts.gpu.w,
            EnergyPart::Monitors => reading.parts.mon.w,
            EnergyPart::SystemPsu => reading.parts.rest.w + reading.parts.psu.w,
        };
        if raw.is_finite() && raw >= 0.0 {
            raw
        } else {
            0.0
        }
    }

    pub(crate) fn label(self, app: &StromWidgetApp) -> String {
        match self {
            EnergyPart::Cpu => "CPU".to_string(),
            EnergyPart::Gpu => "GPU".to_string(),
            EnergyPart::Monitors => {
                let r = &app.reading;
                if r.monitor_factor <= 0.05 {
                    t("Monitore (aus)", "Monitors (off)").to_string()
                } else if r.monitor_factor < 0.95 {
                    t("Monitore (ged.)", "Monitors (dim)").to_string()
                } else if let Some(active) = r
                    .active_monitor_count
                    .filter(|&n| n > 0 && n < app.settings.monitors.len())
                {
                    tr!(
                        "Monitore ({}/{})",
                        "Monitors ({}/{})",
                        active,
                        app.settings.monitors.len()
                    )
                } else if app.settings.monitors.len() > 1 {
                    tr!(
                        "Monitore ({})",
                        "Monitors ({})",
                        app.settings.monitors.len()
                    )
                } else {
                    t("Monitore", "Monitors").to_string()
                }
            }
            EnergyPart::SystemPsu => t("System & Netzteil", "System & PSU").to_string(),
        }
    }

    pub(crate) fn is_measured(self, reading: &ComputedReading) -> bool {
        match self {
            EnergyPart::Cpu => reading.rapl,
            EnergyPart::Gpu => reading.nv,
            EnergyPart::Monitors => false,
            EnergyPart::SystemPsu => reading.wall_measured,
        }
    }

    pub(crate) fn source_badge(self, reading: &ComputedReading) -> &'static str {
        if self.is_measured(reading) {
            t("Gemessen", "Measured")
        } else {
            t("Gesch\u{00e4}tzt", "Estimated")
        }
    }

    pub(crate) fn color(self, pal: &ThemePalette) -> Color32 {
        match self {
            EnergyPart::Cpu => pal.cat_cpu,
            EnergyPart::Gpu => pal.cat_gpu,
            EnergyPart::Monitors => pal.cat_mon,
            EnergyPart::SystemPsu => pal.cat_psu,
        }
    }
}

/// Active segment inside Horizon's right-hand overview column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HorizonRightTab {
    #[default]
    Apps,
    Ports,
    History,
}

/// Lightweight preview row shared between Pulse's Bento tile and Horizon's Apps list.
#[derive(Debug, Clone)]
pub(crate) struct TopConsumerPreview {
    pub name: String,
    pub count: usize,
    pub value_label: String,
    pub share: f32,
    pub tooltip: String,
}

/// Collects up to `max_items` top active consumers from `sys_view.top`, falling back cleanly to
/// `reading.top_moment` whenever passive process grouping has not yet run.
pub(crate) fn collect_top_consumers(
    app: &StromWidgetApp,
    max_items: usize,
) -> Vec<TopConsumerPreview> {
    if max_items == 0 {
        return Vec::new();
    }

    if !app.sys_view.top.is_empty() {
        let norm_f64 = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        let mut ranked: Vec<_> = app.sys_view.top.iter().collect();
        ranked.sort_by(|a, b| {
            norm_f64(b.cpu)
                .total_cmp(&norm_f64(a.cpu))
                .then_with(|| b.mem.cmp(&a.mem))
        });
        let peak_cpu = ranked.first().map(|g| norm_f64(g.cpu)).unwrap_or(0.0);
        let peak_mem = ranked.iter().map(|g| g.mem).max().unwrap_or(0);
        let use_cpu = peak_cpu >= 0.5;

        return ranked
            .into_iter()
            .take(max_items)
            .map(|g| {
                let cpu = norm_f64(g.cpu);
                let share = if use_cpu && peak_cpu > 0.0 {
                    (cpu / peak_cpu).clamp(0.0, 1.0) as f32
                } else if peak_mem > 0 {
                    (g.mem as f32 / peak_mem as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let value_label = if use_cpu {
                    format!("{}%", fmt_dec(cpu, 1))
                } else {
                    fmt_bytes(g.mem)
                };
                let tooltip = format!(
                    "{} ({}) \u{00b7} CPU {}% \u{00b7} RAM {}",
                    if g.title.is_empty() { &g.n } else { &g.title },
                    g.count.max(1),
                    fmt_dec(cpu, 1),
                    fmt_bytes(g.mem)
                );
                TopConsumerPreview {
                    name: g.n.clone(),
                    count: g.count.max(1),
                    value_label,
                    share,
                    tooltip,
                }
            })
            .collect();
    }

    if app.reading.top_moment.is_empty() {
        return Vec::new();
    }
    let norm_f32 = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let mut ranked: Vec<_> = app.reading.top_moment.iter().collect();
    ranked.sort_by(|a, b| {
        norm_f32(b.c)
            .total_cmp(&norm_f32(a.c))
            .then_with(|| b.m.cmp(&a.m))
    });
    let peak_cpu = ranked.first().map(|m| norm_f32(m.c)).unwrap_or(0.0);
    let peak_mem = ranked.iter().map(|m| m.m).max().unwrap_or(0);
    let use_cpu = peak_cpu >= 0.5;

    ranked
        .into_iter()
        .take(max_items)
        .map(|m| {
            let cpu = norm_f32(m.c);
            let share = if use_cpu && peak_cpu > 0.0 {
                (cpu / peak_cpu).clamp(0.0, 1.0)
            } else if peak_mem > 0 {
                (m.m as f32 / peak_mem as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mem_bytes = (m.m as u64).saturating_mul(1_048_576);
            let value_label = if use_cpu {
                format!("{}%", fmt_dec(cpu as f64, 1))
            } else {
                fmt_bytes(mem_bytes)
            };
            TopConsumerPreview {
                name: m.n.clone(),
                count: 1,
                value_label,
                share,
                tooltip: format!(
                    "{} \u{00b7} CPU {}% \u{00b7} RAM {}",
                    m.n,
                    fmt_dec(cpu as f64, 1),
                    fmt_bytes(mem_bytes)
                ),
            }
        })
        .collect()
}

/// Compact 15-minute live watt area sparkline with dashed average hairline, amber peak dot,
/// emerald live endpoint, and hover crosshair tooltip. Always reserves `height` even with 0 points.
pub(crate) fn render_compact_sparkline_15m(
    app: &StromWidgetApp,
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    height: f32,
) {
    let h = if height.is_finite() {
        height.max(40.0)
    } else {
        72.0
    };
    let avail_w = ui.available_width().max(60.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, h), Sense::hover());

    let raw_pts: Vec<(u64, f64)> = {
        let mgr = app.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = mgr
            .live
            .back()
            .map(|s| s.t.saturating_sub(900_000))
            .unwrap_or(0);
        mgr.live
            .iter()
            .filter(|s| s.t >= cutoff && s.w.is_finite() && s.w >= 0.0)
            .map(|s| (s.t, s.w))
            .collect()
    };

    let painter = ui.painter();
    let plot = rect.shrink2(Vec2::new(2.0, 8.0));

    if raw_pts.len() < 2 {
        let y_mid = plot.center().y;
        painter.line_segment(
            [Pos2::new(plot.left(), y_mid), Pos2::new(plot.right(), y_mid)],
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        let msg = if raw_pts.is_empty() {
            t("Warte auf Messwerte ...", "Waiting for samples ...")
        } else {
            t("Erfasse Verlauf ...", "Collecting samples ...")
        };
        painter.text(
            Pos2::new(plot.center().x, y_mid - 6.0),
            Align2::CENTER_BOTTOM,
            msg,
            font_ui(TYPE_XS),
            pal.ink_faint,
        );
        return;
    }

    // Smooth high-frequency 1 s samples into <= 36 calm buckets while keeping true peak & live end.
    const MAX_BUCKETS: usize = 36;
    let avg_w = raw_pts.iter().map(|&(_, w)| w).sum::<f64>() / raw_pts.len() as f64;
    let raw_peak_idx = raw_pts
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let pts: Vec<(u64, f64)> = if raw_pts.len() <= MAX_BUCKETS {
        raw_pts
    } else {
        let n = raw_pts.len();
        let mut out = Vec::with_capacity(MAX_BUCKETS);
        for b in 0..MAX_BUCKETS {
            let start = (b * n) / MAX_BUCKETS;
            let end = (((b + 1) * n) / MAX_BUCKETS).max(start + 1).min(n);
            if b + 1 == MAX_BUCKETS {
                out.push(raw_pts[n - 1]);
            } else if raw_peak_idx >= start && raw_peak_idx < end {
                out.push(raw_pts[raw_peak_idx]);
            } else {
                let slice = &raw_pts[start..end];
                let mid_t = slice[slice.len() / 2].0;
                let mean_w = slice.iter().map(|&(_, w)| w).sum::<f64>() / slice.len() as f64;
                out.push((mid_t, mean_w));
            }
        }
        out
    };

    let t0 = pts.first().unwrap().0;
    let t1 = pts.last().unwrap().0;
    let t_span = t1.saturating_sub(t0).max(1) as f64;

    let mut min_w = f64::MAX;
    let mut max_w = f64::MIN;
    let mut peak_idx = 0usize;
    for (i, &(_, w)) in pts.iter().enumerate() {
        if w < min_w {
            min_w = w;
        }
        if w > max_w {
            max_w = w;
            peak_idx = i;
        }
    }
    let lo = (min_w * 0.88).max(0.0);
    let hi = (max_w * 1.12).max(lo + 20.0);
    let span_w = (hi - lo).max(1.0);

    let to_pos = |t: u64, w: f64| -> Pos2 {
        let nx = (t.saturating_sub(t0) as f64 / t_span).clamp(0.0, 1.0) as f32;
        let ny = ((w - lo) / span_w).clamp(0.0, 1.0) as f32;
        Pos2::new(
            plot.left() + nx * plot.width(),
            plot.bottom() - ny * plot.height(),
        )
    };

    // Dashed average (Ø) reference hairline
    let avg_y = to_pos(t0, avg_w).y;
    let dash = 4.0_f32;
    let gap = 4.0_f32;
    let mut dx = plot.left();
    while dx < plot.right() {
        let x_end = (dx + dash).min(plot.right());
        painter.line_segment(
            [Pos2::new(dx, avg_y), Pos2::new(x_end, avg_y)],
            Stroke::new(1.0_f32, pal.ink_faint.gamma_multiply(0.55)),
        );
        dx += dash + gap;
    }

    // Build line & gradient area mesh
    let line_pts: Vec<Pos2> = pts.iter().map(|&(t, w)| to_pos(t, w)).collect();
    let top_col = pal.action.gamma_multiply(if pal.is_light { 0.20 } else { 0.24 });
    let bot_col = pal.action.gamma_multiply(0.01);
    let mut mesh = egui::epaint::Mesh::default();
    for pair in line_pts.windows(2) {
        let p0 = pair[0];
        let p1 = pair[1];
        let b0 = Pos2::new(p0.x, plot.bottom());
        let b1 = Pos2::new(p1.x, plot.bottom());
        let i0 = mesh.vertices.len() as u32;
        mesh.colored_vertex(p0, top_col);
        mesh.colored_vertex(p1, top_col);
        mesh.colored_vertex(b1, bot_col);
        mesh.colored_vertex(b0, bot_col);
        mesh.add_triangle(i0, i0 + 1, i0 + 2);
        mesh.add_triangle(i0, i0 + 2, i0 + 3);
    }
    painter.add(Shape::Mesh(mesh));
    painter.add(Shape::line(line_pts.clone(), Stroke::new(1.7_f32, pal.action)));

    // Peak amber dot (when meaningfully above average) and live emerald dot
    let peak_pt = line_pts[peak_idx];
    if max_w > avg_w + 8.0 {
        painter.circle_filled(peak_pt, 3.2, pal.warn);
        painter.circle_stroke(peak_pt, 3.2, Stroke::new(1.0_f32, pal.card));
    }
    if let Some(&live_pt) = line_pts.last() {
        painter.circle_filled(live_pt, 3.5, pal.action);
        painter.circle_stroke(live_pt, 3.5, Stroke::new(1.2_f32, pal.card));
    }

    // Interactive hover crosshair + compact tooltip
    if let Some(pointer) = resp.hover_pos() {
        let mut best_idx = 0usize;
        let mut best_dx = f32::MAX;
        for (i, p) in line_pts.iter().enumerate() {
            let d = (p.x - pointer.x).abs();
            if d < best_dx {
                best_dx = d;
                best_idx = i;
            }
        }
        let hp = line_pts[best_idx];
        let (ht, hw) = pts[best_idx];
        painter.line_segment(
            [Pos2::new(hp.x, plot.top()), Pos2::new(hp.x, plot.bottom())],
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        painter.circle_filled(hp, 4.0, pal.ink);
        painter.circle_filled(hp, 2.2, pal.action);
        resp.on_hover_text(format!("{} \u{00b7} {:.0} W", fmt_clock(ht), hw));
    }
}

/// Interactive 4-segment Energy-Flow bar (`CPU`, `GPU`, `Monitors`, `System & PSU`).
/// Clicking toggles `app.selected_energy_part`; inactive segments dim to `0.32` alpha.
/// Returns the active hovered or selected segment, if any.
pub(crate) fn render_energy_flow_bar(
    app: &mut StromWidgetApp,
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    bar_h: f32,
) -> Option<EnergyPart> {
    let h = if bar_h.is_finite() {
        bar_h.max(4.0)
    } else {
        8.0
    };
    let parts = EnergyPart::all();
    let weights: [f64; 4] = parts.map(|p| p.watts(&app.reading));
    let total_w = weights.iter().sum::<f64>().max(1.0);
    let bar_w = ui.available_width().max(40.0);
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, h), Sense::hover());

    ui.painter()
        .rect_filled(bar_rect, Rounding::same(RADIUS_PILL), pal.input_ground);

    let segs = compute_breakdown_segment_widths(&weights, bar_w, 2.0);
    let mut hovered_part: Option<EnergyPart> = None;
    let mut clicked_part: Option<EnergyPart> = None;

    // First pass: hit-test all segments so dimming reflects hover instantaneously.
    let mut rects: Vec<(EnergyPart, Rect, f64)> = Vec::with_capacity(segs.len());
    let mut x = bar_rect.left();
    for (orig_idx, seg_w) in segs {
        let part = parts[orig_idx];
        let seg_rect = Rect::from_min_size(Pos2::new(x, bar_rect.top()), Vec2::new(seg_w, h));
        let resp = ui
            .interact(seg_rect, ui.id().with(("energy_flow_seg", orig_idx)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.hovered() {
            hovered_part = Some(part);
        }
        if resp.clicked() {
            clicked_part = Some(part);
        }
        let share_pct = (weights[orig_idx] / total_w) * 100.0;
        let tip = format!(
            "{} \u{00b7} {:.0} W ({:.0}%) \u{00b7} {}",
            part.label(app),
            weights[orig_idx],
            share_pct,
            part.source_badge(&app.reading)
        );
        resp.on_hover_text(tip);
        rects.push((part, seg_rect, weights[orig_idx]));
        x += seg_w + 2.0;
    }

    if let Some(cp) = clicked_part {
        if app.selected_energy_part == Some(cp) {
            app.selected_energy_part = None;
        } else {
            app.selected_energy_part = Some(cp);
        }
    }

    let focus = hovered_part.or(app.selected_energy_part);
    for (part, seg_rect, _w) in rects {
        let base_col = part.color(pal);
        let fill = match focus {
            Some(sel) if sel != part => base_col.gamma_multiply(0.32),
            _ => base_col,
        };
        ui.painter()
            .rect_filled(seg_rect, Rounding::same((h * 0.5).min(4.0)), fill);
    }

    focus
}

/// Renders at most ONE compact `<= 28 px` alert/battery/startup strip on the overview.
/// Returns `0.0` when nothing requires user attention, or the exact vertical height consumed.
pub(crate) fn render_compact_alert_strip(
    app: &StromWidgetApp,
    ui: &mut egui::Ui,
    pal: &ThemePalette,
) -> f32 {
    let strip_h = 26.0_f32;
    let (fg, text, kind) = if app.high_watt_alert_active && app.settings.high_watt_alert_w > 0.0 {
        (
            pal.danger,
            tr!(
                "Hohe Last {:.0} W \u{00b7} Limit {:.0} W \u{00fc}berschritten",
                "High load {:.0} W \u{00b7} Limit {:.0} W exceeded",
                app.reading.watts,
                app.settings.high_watt_alert_w
            ),
            0u8,
        )
    } else if app.reading.battery.on_battery {
        let pct = app.reading.battery.percent;
        let col = if pct.is_some_and(|p| p <= 20) {
            pal.danger
        } else {
            pal.warn
        };
        let pct_str = pct
            .map(|p| format!("{p} %"))
            .unwrap_or_else(|| "\u{2013}".to_string());
        let msg = if let Some(w) = app
            .reading
            .battery
            .rate_w
            .filter(|v| v.is_finite() && *v > 0.1)
        {
            tr!(
                "Akkubetrieb ({}) \u{00b7} Entladung {} W",
                "On battery ({}) \u{00b7} Discharging {} W",
                pct_str,
                fmt_dec(w, 1)
            )
        } else {
            tr!("Akkubetrieb ({})", "On battery ({})", pct_str)
        };
        (col, msg, 1u8)
    } else if !app.has_real_reading && app.reading.watts <= 0.0 {
        (
            pal.ink_muted,
            t(
                "Startphase: erster Messwert wird geladen ...",
                "Starting up: reading first hardware sample ...",
            )
            .to_string(),
            2u8,
        )
    } else {
        return 0.0;
    };

    let avail_w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, strip_h), Sense::hover());
    let bg = fg.gamma_multiply(if pal.is_light { 0.10 } else { 0.14 });
    let border = fg.gamma_multiply(if pal.is_light { 0.28 } else { 0.36 });
    ui.painter().rect(
        rect,
        Rounding::same(RADIUS_CONTROL),
        bg,
        Stroke::new(1.0_f32, border),
    );

    let ic = Pos2::new(rect.left() + 14.0, rect.center().y);
    match kind {
        0 => draw_warn_triangle_icon(ui.painter(), ic, 11.5, fg),
        1 => draw_battery_icon(
            ui.painter(),
            Rect::from_center_size(ic, Vec2::new(13.0, 8.5)),
            app.reading.battery.percent,
            fg,
        ),
        _ => draw_wave_icon(ui.painter(), ic, 11.0, fg),
    }

    let text_left = rect.left() + 26.0;
    let text_clip = Rect::from_min_max(
        Pos2::new(text_left, rect.top()),
        Pos2::new((rect.right() - 8.0).max(text_left + 12.0), rect.bottom()),
    );
    let g = ui.painter().layout_no_wrap(text, font_semi(TYPE_SM), fg);
    ui.painter().with_clip_rect(text_clip).galley(
        Pos2::new(text_left, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );

    strip_h
}

/// 1-click monochrome layout toggle pill switching `Pulse <-> Horizon` while keeping Dark/Light.
pub(crate) fn render_layout_switch_pill(
    app: &mut StromWidgetApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    rect: Rect,
    id: &str,
) {
    let to_horizon = skin_layout(&app.settings.theme) != SkinLayout::Horizon;
    let tip = if to_horizon {
        t(
            "Zu Horizon (3-Spalten-Panorama) wechseln",
            "Switch to Horizon (3-column panorama)",
        )
    } else {
        t(
            "Zu Pulse (2\u{00d7}2-Bento) wechseln",
            "Switch to Pulse (2\u{00d7}2 bento)",
        )
    };
    let resp = ui
        .interact(rect, egui::Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip);
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    if hovered {
        ui.painter()
            .rect_filled(rect, Rounding::same(RADIUS_CONTROL), pal.hover);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_CONTROL),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    let fg = if hovered { pal.ink } else { pal.ink_muted };
    if to_horizon {
        draw_layout_horizon_icon(ui.painter(), rect.center(), 13.0, fg);
    } else {
        draw_layout_bento_icon(ui.painter(), rect.center(), 13.0, fg);
    }
    if resp.clicked() {
        let next = toggle_pulse_horizon(&app.settings.theme);
        app.settings.theme = next.to_string();
        app.applied_theme_id = next.to_string();
        let next_pal = ThemePalette::for_id(next);
        set_brand(is_brand_theme(next));
        crate::theme::apply_visuals(ctx, &next_pal);
        app.save_settings_now();
        app.sync_window_geometry(ctx, true);
    }
}

/// Shared `42 px` drill-down topbar rendered whenever `active_tab != ActiveTab::Live`:
/// Left = `<- Übersicht` (+ compact Live Watt pill on Horizon);
/// Center = direct 1-click tab pills (`History`, `Network`, `System [N]`, `Receipt`, Gear);
/// Right = `Pulse <-> Horizon` toggle, `Pin`, `Close`.
pub(crate) fn render_drilldown_topbar(
    app: &mut StromWidgetApp,
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
) {
    let wide = is_wide_layout(&app.settings.theme);
    let w = ui.available_width();
    let (bar, _) = ui.allocate_exact_size(Vec2::new(w, DRILLDOWN_TOPBAR_H), Sense::hover());
    let cy = bar.center().y;

    // 1 px bottom hairline
    ui.painter().line_segment(
        [bar.left_bottom(), bar.right_bottom()],
        Stroke::new(1.0_f32, pal.rule),
    );

    // Right controls: Close (26), Pin (26), Layout switch (26)
    let btn_sz = 26.0_f32;
    let close_rect = Rect::from_center_size(Pos2::new(bar.right() - 22.0, cy), Vec2::splat(btn_sz));
    let pin_rect = Rect::from_center_size(Pos2::new(close_rect.left() - 16.0, cy), Vec2::splat(btn_sz));
    let sw_rect = Rect::from_center_size(Pos2::new(pin_rect.left() - 16.0, cy), Vec2::splat(btn_sz));

    render_layout_switch_pill(app, ui, ctx, pal, sw_rect, "dd_layout_switch");

    let pinned = app.settings.pinned;
    let pin_resp = ui
        .interact(pin_rect, egui::Id::new("dd_pin_btn"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if pinned || pin_resp.hovered() {
        let bg = if pinned {
            pal.action
                .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 })
        } else {
            pal.hover
        };
        ui.painter()
            .rect_filled(pin_rect, Rounding::same(RADIUS_CONTROL), bg);
    }
    draw_pin_icon(
        ui.painter(),
        pin_rect.center(),
        pinned,
        if pinned { pal.action } else { pal.ink_muted },
    );
    if pin_resp
        .on_hover_text(t(
            "Immer im Vordergrund umschalten",
            "Toggle always on top",
        ))
        .clicked()
    {
        app.settings.pinned = !app.settings.pinned;
        app.save_settings_now();
        app.sync_window_geometry(ctx, true);
    }

    let close_resp = ui
        .interact(close_rect, egui::Id::new("dd_close_btn"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if close_resp.hovered() {
        ui.painter()
            .rect_filled(close_rect, Rounding::same(RADIUS_CONTROL), pal.hover);
    }
    draw_close_icon(
        ui.painter(),
        close_rect.center(),
        9.0,
        if close_resp.hovered() {
            pal.ink
        } else {
            pal.ink_muted
        },
    );
    if close_resp
        .on_hover_text(t("Zuklappen (Esc)", "Collapse (Esc)"))
        .clicked()
    {
        app.toggle_expand(ctx, Some(false));
    }

    // Left: `<- Übersicht` pill (+ compact Live Watt pill on Horizon)
    let back_lbl = t("\u{00dc}bersicht", "Overview");
    let back_g = ui
        .painter()
        .layout_no_wrap(back_lbl.to_string(), font_semi(TYPE_SM), pal.ink);
    let back_w = (12.0 + 11.0 + 4.0 + back_g.size().x + 10.0).max(76.0);
    let back_rect = Rect::from_min_size(
        Pos2::new(bar.left() + 10.0, cy - 13.0),
        Vec2::new(back_w, 26.0),
    );
    let back_resp = ui
        .interact(back_rect, egui::Id::new("dd_back_overview"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(t(
            "Zur\u{00fc}ck zur \u{00dc}bersicht (Esc / Backspace)",
            "Back to Overview (Esc / Backspace)",
        ));
    let back_bg = if back_resp.hovered() {
        pal.hover
    } else {
        pal.input_ground
    };
    ui.painter()
        .rect_filled(back_rect, Rounding::same(RADIUS_PILL), back_bg);
    draw_arrow_left_icon(
        ui.painter(),
        Pos2::new(back_rect.left() + 15.0, cy),
        11.0,
        pal.ink,
    );
    ui.painter().galley(
        Pos2::new(back_rect.left() + 26.0, cy - back_g.size().y * 0.5),
        back_g,
        pal.ink,
    );
    if back_resp.clicked() {
        app.switch_tab(ActiveTab::Live);
    }

    let mut left_end = back_rect.right() + 6.0;
    if wide {
        let watt_txt = if app.has_real_reading || app.reading.watts > 0.0 {
            format!("{:.0} W", app.reading.watts)
        } else {
            "\u{2013} W".to_string()
        };
        let wg = ui
            .painter()
            .layout_no_wrap(watt_txt, font_semi(TYPE_XS), pal.ok);
        let pill_w = wg.size().x + 14.0;
        let wp_rect = Rect::from_min_size(Pos2::new(left_end, cy - 10.5), Vec2::new(pill_w, 21.0));
        ui.painter().rect_filled(
            wp_rect,
            Rounding::same(RADIUS_PILL),
            pal.ok.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 }),
        );
        ui.painter().galley(
            Pos2::new(wp_rect.center().x - wg.size().x * 0.5, cy - wg.size().y * 0.5),
            wg,
            pal.ok,
        );
        left_end = wp_rect.right() + 8.0;
    }

    // Center: direct tab pills (`History`, `Network`, `System [N]`, `Receipt`, Gear)
    let port_count = app.sys_view.all_ports.len();
    let mut tabs: Vec<(ActiveTab, &'static str, Option<String>, u8)> = vec![(
        ActiveTab::Sessions,
        t("Verlauf", "History"),
        None,
        0,
    )];
    if app.settings.sys_addon {
        tabs.push((ActiveTab::Net, t("Netz", "Net"), None, 1));
        tabs.push((
            ActiveTab::System,
            "System",
            (port_count > 0).then(|| port_count.to_string()),
            2,
        ));
    }
    tabs.push((ActiveTab::Summary, t("Beleg", "Receipt"), None, 3));

    let max_center_w = (sw_rect.left() - 8.0 - left_end).max(0.0);
    let gear_w = 24.0_f32;
    let gap = 4.0_f32;
    let show_gear = max_center_w >= gear_w;
    let gear_reserve = if show_gear { gear_w + gap } else { 0.0 };
    let avail_tabs_w = (max_center_w - gear_reserve).max(0.0);

    let mut tabs_w = 0.0_f32;
    let tab_count = tabs.len();
    let mut measured: Vec<(ActiveTab, &'static str, Option<String>, u8, f32)> =
        Vec::with_capacity(tab_count);
    for (i, (tab, label, badge, icon_id)) in tabs.into_iter().enumerate() {
        let g = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_semi(TYPE_XS), pal.ink);
        let bw = badge
            .as_ref()
            .map(|b| {
                ui.painter()
                    .layout_no_wrap(b.clone(), font_semi(TYPE_XS), pal.ink)
                    .size()
                    .x
                    + 9.0
            })
            .unwrap_or(0.0);
        let tw = (if wide { 14.0 } else { 0.0 }) + g.size().x + bw + 14.0;
        tabs_w += tw + if i + 1 < tab_count { gap } else { 0.0 };
        measured.push((tab, label, badge, icon_id, tw));
    }
    let scale = if avail_tabs_w <= 0.0 || tabs_w <= 0.0 {
        0.0
    } else if tabs_w > avail_tabs_w {
        (avail_tabs_w / tabs_w).min(1.0)
    } else {
        1.0
    };
    let draw_tabs_w = tabs_w * scale;
    let draw_total = draw_tabs_w + if show_gear { gear_reserve } else { 0.0 };
    let mut tx = left_end + ((max_center_w - draw_total) * 0.5).max(0.0);
    let right_limit = (sw_rect.left() - 8.0 - gear_reserve).max(left_end);

    if scale > 0.0 {
        for (i, (tab, label, badge, icon_id, raw_w)) in measured.into_iter().enumerate() {
            let tw = (raw_w * scale).min((right_limit - tx).max(0.0));
            if tw <= 2.0 {
                break;
            }
            let t_rect = Rect::from_min_size(Pos2::new(tx, cy - 12.0), Vec2::new(tw, 24.0));
            let active = app.active_tab == tab;
            let resp = ui
                .interact(t_rect, egui::Id::new(("dd_tab", icon_id)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let fg = if active {
                pal.action
            } else if resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let bg_col = if active {
                let a = if pal.is_light { 0.11 } else { 0.14 };
                let c = pal.action.gamma_multiply(a);
                ui.painter()
                    .rect_filled(t_rect, Rounding::same(RADIUS_PILL), c);
                pal.ground.lerp_to_gamma(pal.action, a)
            } else if resp.hovered() {
                ui.painter()
                    .rect_filled(t_rect, Rounding::same(RADIUS_PILL), pal.hover);
                pal.hover
            } else {
                pal.ground
            };

            let mut cx_off = t_rect.left() + 7.0 * scale;
            if wide && tw >= 22.0 {
                let ic = Pos2::new(cx_off + 5.0, cy);
                match icon_id {
                    0 => draw_calendar_icon(ui.painter(), ic, 10.5, fg),
                    1 => draw_pulse_icon(ui.painter(), ic, 10.5, fg),
                    2 => draw_cpu_icon(ui.painter(), ic, 10.5, fg),
                    _ => draw_moon_icon(ui.painter(), ic, fg, bg_col),
                }
                cx_off += 14.0;
            }
            let g = ui
                .painter()
                .layout_no_wrap(label.to_string(), font_semi(TYPE_XS), fg);
            let text_clip = Rect::from_min_max(
                Pos2::new(cx_off, t_rect.top()),
                Pos2::new((t_rect.right() - 4.0).max(cx_off), t_rect.bottom()),
            );
            let gw = g.size().x;
            ui.painter().with_clip_rect(text_clip).galley(
                Pos2::new(cx_off, cy - g.size().y * 0.5),
                g,
                fg,
            );
            if let Some(b_txt) = badge {
                let bx = cx_off + gw + 4.0;
                if bx + 12.0 <= t_rect.right() - 2.0 {
                    let bg = ui
                        .painter()
                        .layout_no_wrap(b_txt, font_semi(TYPE_XS), fg);
                    let br = Rect::from_center_size(
                        Pos2::new(bx + bg.size().x * 0.5 + 3.0, cy),
                        Vec2::new(bg.size().x + 6.0, 14.0),
                    );
                    ui.painter().rect_filled(
                        br,
                        Rounding::same(RADIUS_PILL),
                        pal.input_ground,
                    );
                    ui.painter()
                        .galley(br.center() - bg.size() * 0.5, bg, fg);
                }
            }
            if resp.clicked() {
                app.switch_tab(tab);
            }
            tx += tw + if i + 1 < tab_count { gap * scale } else { 0.0 };
        }
    }

    if show_gear {
        let gear_x = (tx + if scale > 0.0 { gap } else { 0.0 })
            .min(sw_rect.left() - 8.0 - gear_w)
            .max(left_end);
        let gear_rect = Rect::from_min_size(Pos2::new(gear_x, cy - 12.0), Vec2::new(gear_w, 24.0));
        let gear_on = app.active_tab == ActiveTab::Settings;
        let gear_resp = ui
            .interact(gear_rect, egui::Id::new("dd_tab_settings"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(t("Einstellungen", "Settings"));
        if gear_on || gear_resp.hovered() {
            let bg = if gear_on {
                pal.action
                    .gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
            } else {
                pal.hover
            };
            ui.painter()
                .rect_filled(gear_rect, Rounding::same(RADIUS_CONTROL), bg);
        }
        draw_gear_icon(
            ui.painter(),
            gear_rect.center(),
            if gear_on {
                pal.action
            } else if gear_resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            },
        );
        if gear_resp.clicked() {
            app.switch_tab(ActiveTab::Settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_part_methods_and_horizon_right_tab_default() {
        assert_eq!(HorizonRightTab::default(), HorizonRightTab::Apps);
        let (app, dir) = crate::ui::flyout::make_test_app("overview-parts");
        let pal = ThemePalette::for_id("pulse");
        let mut total = 0.0_f64;
        for part in EnergyPart::all() {
            let w = part.watts(&app.reading);
            assert!(w.is_finite() && w >= 0.0);
            total += w;
            assert!(!part.label(&app).is_empty());
            assert!(!part.source_badge(&app.reading).is_empty());
            let _ = part.color(&pal);
            let _ = part.is_measured(&app.reading);
        }
        assert!(total > 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_top_consumers_uses_sys_view_and_falls_back_to_top_moment() {
        let (mut app, dir) = crate::ui::flyout::make_test_app("overview-consumers");
        let list = collect_top_consumers(&app, 4);
        assert!(!list.is_empty() && list.len() <= 4);
        assert!(list.iter().all(|c| !c.name.is_empty() && c.share.is_finite()));

        // Clear sys_view.top -> falls back to reading.top_moment cleanly
        app.sys_view.top = std::sync::Arc::new(Vec::new());
        app.reading.top_moment = vec![crate::session::MomentApp {
            n: "blender".into(),
            c: 42.5,
            m: 2048,
        }];
        let fb = collect_top_consumers(&app, 4);
        assert_eq!(fb.len(), 1);
        assert_eq!(fb[0].name, "blender");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_top_consumers_sorts_total_order_with_nans_in_24_groups_without_panicking() {
        let (mut app, dir) = crate::ui::flyout::make_test_app("overview-nan-sort");

        // 1. >= 20 RamGroups mixing NaN, 30.0, 10.0, negative, and varying mem values (triggers driftsort!).
        let cpus = [
            f64::NAN, 30.0, 10.0, f64::NAN, 0.0, 30.0, f64::INFINITY, 10.0,
            f64::NAN, 22.0, -5.0, 30.0, f64::NEG_INFINITY, 10.0, f64::NAN, 15.0,
            10.0, f64::NAN, 30.0, 5.0, f64::NAN, 10.0, 28.0, 30.0,
        ];
        let groups: Vec<crate::sensors::RamGroup> = cpus
            .iter()
            .enumerate()
            .map(|(i, &cpu)| crate::sensors::RamGroup {
                n: format!("app-{i}"),
                title: format!("App {i}"),
                count: 1,
                mem: ((i as u64 + 1) * 100) * 1_048_576,
                cpu,
                disk_bps: 0.0,
                net_bps: None,
                rep_pid: 1000 + i as u32,
                pids: vec![1000 + i as u32],
            })
            .collect();
        app.sys_view.top = std::sync::Arc::new(groups);
        let top = collect_top_consumers(&app, 5);
        assert_eq!(top.len(), 5);
        // All 5 top entries must be the 30.0% CPU groups ordered by descending mem.
        assert_eq!(top[0].name, "app-23");
        assert!(top.iter().all(|c| c.share.is_finite() && (c.share - 1.0).abs() < 1e-4));

        // 2. Fallback top_moment path with >= 20 MomentApp entries mixing NaN / finite / varying m.
        app.sys_view.top = std::sync::Arc::new(Vec::new());
        app.reading.top_moment = cpus
            .iter()
            .enumerate()
            .map(|(i, &cpu)| crate::session::MomentApp {
                n: format!("m-{i}"),
                c: cpu as f32,
                m: ((i as u32 + 1) * 50),
            })
            .collect();
        let top_m = collect_top_consumers(&app, 5);
        assert_eq!(top_m.len(), 5);
        assert_eq!(top_m[0].name, "m-23");
        assert!(top_m.iter().all(|c| c.share.is_finite() && (c.share - 1.0).abs() < 1e-4));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn overview_widgets_render_cleanly_in_pulse_and_horizon_dark_and_light() {
        let (mut app, dir) = crate::ui::flyout::make_test_app("overview-render");
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);

        for skin in ["pulse", "pulse_light", "horizon", "horizon_light"] {
            app.settings.theme = skin.to_string();
            let pal = ThemePalette::for_id(skin);
            let (ew, eh) = crate::theme::expanded_window_size(skin);
            app.high_watt_alert_active = true;
            app.settings.high_watt_alert_w = 150.0;
            app.active_tab = ActiveTab::System;
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(ew as f32, eh as f32))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        render_drilldown_topbar(&mut app, ui, ctx, &pal);
                        let h = render_compact_alert_strip(&app, ui, &pal);
                        assert!((24.0..=28.0).contains(&h), "alert strip height = {h}");
                        let _ = render_energy_flow_bar(&mut app, ui, &pal, 10.0);
                        render_compact_sparkline_15m(&app, ui, &pal, 72.0);
                    });
                },
            );
            assert!(!out.shapes.is_empty(), "expected shapes for {skin}");
        }

        // Calm state returns 0.0 height for alert strip
        app.high_watt_alert_active = false;
        app.reading.battery.on_battery = false;
        app.has_real_reading = true;
        let pal = ThemePalette::for_id("pulse");
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert_eq!(render_compact_alert_strip(&app, ui, &pal), 0.0);
            });
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
