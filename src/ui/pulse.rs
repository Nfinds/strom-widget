//! Pulse (Bento Control Center, `596 x 536`, Zero-Scroll) overview implementation (`STROM-102`).
//! Uses strictly `ThemePalette` tokens (`pal.*`) and shared building blocks from `overview.rs`.

use crate::daybook::{self, month_start};
use crate::format::{fmt_dur, fmt_euro, fmt_money_ct, fmt_rate_brief};
use crate::i18n::t;
use crate::power::class_of;
use crate::theme::{
    draw_top_sheen, font_mono, font_semi, font_ui, number_color, ThemePalette, RADIUS_CARD,
    RADIUS_PILL, TYPE_HERO, TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS,
};
use crate::ui::overview::{
    collect_top_consumers, render_compact_alert_strip, render_compact_sparkline_15m,
    render_energy_flow_bar, EnergyPart,
};
use crate::ui::system::{open_safe_url, UnifiedPortItem};
use crate::ui::{draw_hover_row_bar, draw_meter_bar, two_columns};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};

/// Maximum hero wattage display bound to avoid visual clipping while keeping extreme values honest.
fn sanitize_watts(w: f64) -> f64 {
    if w.is_finite() && w >= 0.0 {
        w
    } else {
        0.0
    }
}

/// Concise single-row legend & badge label for an `EnergyPart` (never wraps at `536 px` width).
fn part_short_label(app: &StromWidgetApp, part: EnergyPart) -> String {
    match part {
        EnergyPart::Cpu => "CPU".to_string(),
        EnergyPart::Gpu => "GPU".to_string(),
        EnergyPart::Monitors => {
            let r = &app.reading;
            if r.monitor_factor <= 0.05 {
                t("Monitore aus", "Monitors off").to_string()
            } else if let Some(active) = r
                .active_monitor_count
                .filter(|&n| n > 0 && n < app.settings.monitors.len())
            {
                tr!(
                    "Monitore {}/{}",
                    "Monitors {}/{}",
                    active,
                    app.settings.monitors.len()
                )
            } else if app.settings.monitors.len() > 1 {
                format!(
                    "{} \u{00d7}{}",
                    t("Monitore", "Monitors"),
                    app.settings.monitors.len()
                )
            } else {
                t("Monitore", "Monitors").to_string()
            }
        }
        EnergyPart::SystemPsu => t("System & PSU", "System & PSU").to_string(),
    }
}

/// Draws a rounded Bento tile card with optional hover background & border transition.
/// Returns the tile background `Response` and inner clipped content `Rect`.
fn allocate_bento_tile(
    ui: &mut egui::Ui,
    id: egui::Id,
    height: f32,
    pal: &ThemePalette,
    clickable: bool,
) -> (Rect, egui::Response, Rect) {
    let w = ui.available_width().max(80.0);
    let sense = if clickable {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (_, rect) = ui.allocate_space(Vec2::new(w, height));
    let mut resp = ui.interact(rect, id, sense);
    if clickable {
        resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hovered = clickable && resp.hovered();
    let bg = if hovered { pal.hover } else { pal.card };
    let stroke = if hovered {
        Stroke::new(1.0_f32, pal.rule_strong)
    } else if pal.is_light {
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(20, 23, 29, 16))
    } else {
        Stroke::NONE
    };
    ui.painter().rect(rect, Rounding::same(RADIUS_CARD), bg, stroke);
    if !hovered {
        draw_top_sheen(ui.painter(), rect, RADIUS_CARD, pal.top_sheen);
    }
    let inner = rect.shrink2(Vec2::new(13.0, 11.0));
    (rect, resp, inner)
}

/// Draws a soft-tinted rounded status pill (matches `.p-badge` in `studio.html`).
fn draw_soft_pill(
    painter: &egui::Painter,
    pos_left_center: Pos2,
    text: &str,
    fg: Color32,
    pal: &ThemePalette,
) -> Rect {
    let soft_a = if pal.is_light { 0.11 } else { 0.15 };
    let g = painter.layout_no_wrap(text.to_string(), font_semi(TYPE_XS), fg);
    let size = Vec2::new(g.size().x + 14.0, (g.size().y + 6.0).max(20.0));
    let rect = Rect::from_min_size(
        Pos2::new(pos_left_center.x, pos_left_center.y - size.y * 0.5),
        size,
    );
    painter.rect_filled(rect, Rounding::same(RADIUS_PILL), fg.gamma_multiply(soft_a));
    painter.galley(
        Pos2::new(rect.left() + 7.0, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );
    rect
}

/// Right-aligned variant of `draw_soft_pill`.
fn draw_soft_pill_right(
    painter: &egui::Painter,
    pos_right_center: Pos2,
    text: &str,
    fg: Color32,
    pal: &ThemePalette,
) -> Rect {
    let soft_a = if pal.is_light { 0.11 } else { 0.15 };
    let g = painter.layout_no_wrap(text.to_string(), font_semi(TYPE_XS), fg);
    let size = Vec2::new(g.size().x + 14.0, (g.size().y + 6.0).max(20.0));
    let rect = Rect::from_min_size(
        Pos2::new(pos_right_center.x - size.x, pos_right_center.y - size.y * 0.5),
        size,
    );
    painter.rect_filled(rect, Rounding::same(RADIUS_PILL), fg.gamma_multiply(soft_a));
    painter.galley(
        Pos2::new(rect.left() + 7.0, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );
    rect
}

/// Draws a standard Bento tile header line with left title and right meta label.
fn draw_tile_header(
    painter: &egui::Painter,
    inner: Rect,
    title: &str,
    meta: &str,
    meta_col: Color32,
    pal: &ThemePalette,
) -> f32 {
    let hdr_h = 16.0_f32;
    let cy = inner.top() + hdr_h * 0.5;
    let mg = painter.layout_no_wrap(meta.to_string(), font_ui(TYPE_XS), meta_col);
    let mw = mg.size().x;
    let base_clip = painter.clip_rect();
    let title_clip = Rect::from_min_max(
        inner.min,
        Pos2::new((inner.right() - mw - 8.0).max(inner.left() + 40.0), inner.top() + hdr_h + 2.0),
    )
    .intersect(base_clip);
    painter.with_clip_rect(title_clip).text(
        Pos2::new(inner.left(), cy),
        Align2::LEFT_CENTER,
        title,
        font_semi(TYPE_MD),
        pal.ink_muted,
    );
    let meta_clip = Rect::from_min_max(
        Pos2::new((inner.right() - mw).max(inner.left() + 60.0), inner.top()),
        Pos2::new(inner.right(), inner.top() + hdr_h + 2.0),
    )
    .intersect(base_clip);
    painter.with_clip_rect(meta_clip).galley(
        Pos2::new(inner.right() - mw, cy - mg.size().y * 0.5),
        mg,
        meta_col,
    );
    inner.top() + hdr_h
}

/// Sorts unified local ports with Web UIs first, then non-DB dev ports, then databases, ascending by port.
fn sorted_pulse_ports(mut ports: Vec<UnifiedPortItem>) -> Vec<UnifiedPortItem> {
    ports.sort_by(|a, b| {
        let rank = |p: &UnifiedPortItem| -> u8 {
            if p.web_url.is_some() || p.is_web {
                0
            } else if !p.is_db {
                1
            } else {
                2
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.port.cmp(&b.port))
    });
    ports
}

impl StromWidgetApp {
    /// Renders the Pulse Bento Control Center overview (`596 x 536`, Zero-Scroll).
    /// Layout budget: Hero (~126) + 10 + Row 1 (182) + 10 + Row 2 (116) = 444 px <= 470 px body area.
    /// Active alert / battery strip compresses Row 1 & sparkline dynamically so height stays <= 536 px.
    pub(crate) fn render_pulse_overview(
        &mut self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let prev_spacing_y = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;

        // 1. Single compact alert/battery/startup strip (<= 26 px) with dynamic curve compression.
        let alert_h = render_compact_alert_strip(self, ui, pal);
        if alert_h > 0.0 {
            ui.add_space(6.0);
        }
        let chart_h = (104.0 - alert_h).max(70.0);
        let row1_h = if alert_h > 0.0 {
            (182.0 - alert_h).max(150.0)
        } else {
            182.0
        };
        let row2_h = 116.0_f32;

        // Collect daybook & session snapshots once per frame (zero double locking).
        let (today_cost_ct, month_spent_ct, month_proj_ct) = {
            let today = daybook::today();
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let today_c = mgr.days.total(today, today).cost;
            let month_c = mgr.days.total(month_start(today), today).cost;
            let proj_c = daybook::month_projection(&mgr.days, today);
            (
                if today_c.is_finite() { today_c.max(0.0) } else { 0.0 },
                if month_c.is_finite() { month_c.max(0.0) } else { 0.0 },
                if proj_c.is_finite() { proj_c.max(0.0) } else { 0.0 },
            )
        };
        let snap = self.live_session_snapshot();
        let budget = self.monthly_budget_snapshot();

        // 2. Hero Card (interactive 4-part energy-flow bar + single-row legend with 0-frame hover preview).
        self.render_pulse_hero_card(ui, pal, today_cost_ct, month_proj_ct);

        ui.add_space(10.0);

        // Deferred navigation / action state so we never mutate tabs mid-column layout.
        let mut go_tab: Option<ActiveTab> = None;
        let mut open_spike: Option<usize> = None;
        let mut scroll_sys_top = false;
        let mut open_url: Option<String> = None;

        // 3. Bento Grid Row 1 (56% / 44%, exact equal height): Power 15m | Top consumers
        two_columns(ui, 0.56, 10.0, |left, right| {
            left.spacing_mut().item_spacing.y = 0.0;
            right.spacing_mut().item_spacing.y = 0.0;

            // --- Tile 1: Power · 15 min ---
            let (t1_rect, t1_resp, t1_inner) =
                allocate_bento_tile(left, egui::Id::new("pulse_tile_power"), row1_h, pal, true);
            let mut spike_clicked = false;
            {
                let mut cui = left.new_child(egui::UiBuilder::new().max_rect(t1_inner));
                cui.set_clip_rect(t1_inner.intersect(left.clip_rect()));
                cui.spacing_mut().item_spacing.y = 0.0;

                let avg_txt = snap
                    .canonical_avg_w
                    .filter(|v| v.is_finite())
                    .map(|v| format!("{:.0} W", v))
                    .unwrap_or_else(|| "\u{2013}".to_string());
                let meta_txt = if let Some(ref sp) = snap.latest_spike {
                    let rise = sanitize_watts(sp.rise_w);
                    tr!(
                        "\u{00d8} {} \u{00b7} Spike +{:.0} W",
                        "Avg {} \u{00b7} Spike +{:.0} W",
                        avg_txt,
                        rise
                    )
                } else {
                    tr!("\u{00d8} {} \u{00b7} Stabil", "Avg {} \u{00b7} Steady", avg_txt)
                };
                let hdr_bottom = draw_tile_header(
                    cui.painter(),
                    t1_inner,
                    t("Leistung \u{00b7} 15 Min", "Power \u{00b7} 15 min"),
                    &meta_txt,
                    pal.ink_faint,
                    pal,
                );

                // Sparkline centered vertically between header and footer
                let footer_h = 16.0_f32;
                let avail_mid = (t1_inner.bottom() - footer_h - hdr_bottom).max(chart_h);
                let top_pad = ((avail_mid - chart_h) * 0.5).max(4.0);
                cui.allocate_space(Vec2::new(t1_inner.width(), (hdr_bottom - t1_inner.top()) + top_pad));
                render_compact_sparkline_15m(self, &mut cui, pal, chart_h);

                // Footer row: left = Session cost & duration | right = clickable Spike link or "0 Spikes"
                let foot_rect = Rect::from_min_max(
                    Pos2::new(t1_inner.left(), t1_inner.bottom() - footer_h),
                    t1_inner.max,
                );
                let fcy = foot_rect.center().y;
                let sess_txt = tr!(
                    "Sitzung {} ({})",
                    "Session {} ({})",
                    fmt_euro(if snap.cost.is_finite() { snap.cost } else { 0.0 }),
                    fmt_dur(snap.dur_s)
                );

                if let Some(ref sp) = snap.latest_spike {
                    let peak = sanitize_watts(sp.peak);
                    let sp_txt = format!("{} \u{00b7} {:.0} W", sp.label, peak);
                    let max_sp_w = (foot_rect.width() * 0.48).max(60.0);
                    let sp_g = cui
                        .painter()
                        .layout_no_wrap(sp_txt.clone(), font_semi(TYPE_XS), pal.warn);
                    let draw_w = sp_g.size().x.min(max_sp_w);
                    let sp_rect = Rect::from_min_size(
                        Pos2::new(foot_rect.right() - draw_w - 2.0, foot_rect.top()),
                        Vec2::new(draw_w + 2.0, footer_h),
                    );
                    let sp_resp = cui
                        .interact(sp_rect, egui::Id::new("pulse_spike_link"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(format!("{} \u{00b7} {:.0} W", sp.label, peak));
                    let sp_col = if sp_resp.hovered() {
                        pal.ink
                    } else {
                        pal.warn
                    };
                    let sp_g = cui
                        .painter()
                        .layout_no_wrap(sp_txt, font_semi(TYPE_XS), sp_col);
                    cui.painter()
                        .with_clip_rect(sp_rect.intersect(cui.clip_rect()))
                        .galley(
                            Pos2::new(sp_rect.right() - sp_g.size().x.min(draw_w), fcy - sp_g.size().y * 0.5),
                            sp_g,
                            sp_col,
                        );
                    if sp_resp.hovered() {
                        cui.painter().line_segment(
                            [
                                Pos2::new(sp_rect.left(), foot_rect.bottom() - 1.0),
                                Pos2::new(sp_rect.right(), foot_rect.bottom() - 1.0),
                            ],
                            Stroke::new(1.0_f32, pal.warn),
                        );
                    }
                    if sp_resp.clicked() {
                        spike_clicked = true;
                        open_spike = Some(sp.idx);
                    }

                    let sess_clip = Rect::from_min_max(
                        foot_rect.min,
                        Pos2::new((sp_rect.left() - 6.0).max(foot_rect.left() + 40.0), foot_rect.bottom()),
                    )
                    .intersect(cui.clip_rect());
                    cui.painter().with_clip_rect(sess_clip).text(
                        Pos2::new(foot_rect.left(), fcy),
                        Align2::LEFT_CENTER,
                        sess_txt,
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                } else {
                    let zero_txt = t("0 Spikes", "0 spikes");
                    let zg = cui
                        .painter()
                        .layout_no_wrap(zero_txt.to_string(), font_ui(TYPE_XS), pal.ink_faint);
                    let zw = zg.size().x;
                    let sess_clip = Rect::from_min_max(
                        foot_rect.min,
                        Pos2::new((foot_rect.right() - zw - 6.0).max(foot_rect.left() + 40.0), foot_rect.bottom()),
                    )
                    .intersect(cui.clip_rect());
                    cui.painter().with_clip_rect(sess_clip).text(
                        Pos2::new(foot_rect.left(), fcy),
                        Align2::LEFT_CENTER,
                        sess_txt,
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                    cui.painter().galley(
                        Pos2::new(foot_rect.right() - zw, fcy - zg.size().y * 0.5),
                        zg,
                        pal.ink_faint,
                    );
                }
            }
            if t1_resp.clicked() && !spike_clicked {
                go_tab = Some(ActiveTab::Sessions);
            }
            let _ = t1_rect;

            // --- Tile 2: Top consumers ---
            let (_t2_rect, t2_resp, t2_inner) =
                allocate_bento_tile(right, egui::Id::new("pulse_tile_consumers"), row1_h, pal, true);
            {
                let mut cui = right.new_child(egui::UiBuilder::new().max_rect(t2_inner));
                cui.set_clip_rect(t2_inner.intersect(right.clip_rect()));
                cui.spacing_mut().item_spacing.y = 0.0;

                let hdr_bottom = draw_tile_header(
                    cui.painter(),
                    t2_inner,
                    t("Top-Verbraucher", "Top consumers"),
                    "CPU \u{00b7} RAM",
                    pal.ink_faint,
                    pal,
                );

                let consumers = collect_top_consumers(self, 3);
                let body_top = hdr_bottom + 10.0;
                let body_h = (t2_inner.bottom() - body_top).max(60.0);

                if consumers.is_empty() {
                    let msg = if !self.settings.sys_addon {
                        t(
                            "System-Add-on ist deaktiviert.",
                            "System add-on is turned off.",
                        )
                    } else {
                        t("Lese Prozesse ...", "Reading processes ...")
                    };
                    let cy = body_top + body_h * 0.42;
                    cui.painter().text(
                        Pos2::new(t2_inner.left(), cy),
                        Align2::LEFT_CENTER,
                        msg,
                        font_ui(TYPE_SM),
                        pal.ink_faint,
                    );
                    if !self.settings.sys_addon {
                        cui.painter().text(
                            Pos2::new(t2_inner.left(), cy + 18.0),
                            Align2::LEFT_CENTER,
                            t("Aktivieren \u{2192}", "Enable \u{2192}"),
                            font_semi(TYPE_XS),
                            pal.action,
                        );
                    }
                } else {
                    let row_colors = [pal.cat_cpu, pal.cat_ram, pal.cat_gpu];
                    let row_step = (body_h / 3.0).clamp(32.0, 46.0);
                    for (idx, item) in consumers.iter().enumerate() {
                        let ry = body_top + idx as f32 * row_step;
                        let row_rect = Rect::from_min_size(
                            Pos2::new(t2_inner.left(), ry),
                            Vec2::new(t2_inner.width(), row_step.min(t2_inner.bottom() - ry).max(1.0)),
                        );
                        let row_col = row_colors[idx % row_colors.len()];

                        let val_g = cui.painter().layout_no_wrap(
                            item.value_label.clone(),
                            font_semi(TYPE_SM),
                            pal.ink_muted,
                        );
                        let vw = val_g.size().x;
                        let text_y = row_rect.top() + 9.0;

                        let count_str = if item.count > 1 {
                            format!(" \u{00d7}{}", item.count)
                        } else {
                            String::new()
                        };
                        let cg = if count_str.is_empty() {
                            None
                        } else {
                            Some(cui.painter().layout_no_wrap(
                                count_str,
                                font_ui(TYPE_XS),
                                pal.ink_faint,
                            ))
                        };
                        let cw = cg.as_ref().map(|g| g.size().x).unwrap_or(0.0);
                        let name_max_w = (row_rect.width() - vw - cw - 10.0).max(24.0);
                        let ng = cui.painter().layout_no_wrap(
                            item.name.clone(),
                            font_semi(TYPE_SM),
                            pal.ink,
                        );
                        let drawn_nw = ng.size().x.min(name_max_w);
                        let name_clip = Rect::from_min_max(
                            Pos2::new(row_rect.left(), row_rect.top()),
                            Pos2::new(row_rect.left() + name_max_w, row_rect.top() + 18.0),
                        )
                        .intersect(cui.clip_rect());
                        cui.painter().with_clip_rect(name_clip).galley(
                            Pos2::new(row_rect.left(), text_y - ng.size().y * 0.5),
                            ng,
                            pal.ink,
                        );
                        if let Some(count_galley) = cg {
                            cui.painter().galley(
                                Pos2::new(
                                    row_rect.left() + drawn_nw,
                                    text_y - count_galley.size().y * 0.5,
                                ),
                                count_galley,
                                pal.ink_faint,
                            );
                        }
                        cui.painter().galley(
                            Pos2::new(row_rect.right() - vw, text_y - val_g.size().y * 0.5),
                            val_g,
                            pal.ink_muted,
                        );

                        let bar_rect = Rect::from_min_size(
                            Pos2::new(row_rect.left(), text_y + 11.0),
                            Vec2::new(row_rect.width(), 3.5),
                        );
                        draw_hover_row_bar(cui.painter(), bar_rect, item.share, row_col, pal);

                        cui.interact(
                            row_rect,
                            egui::Id::new(("pulse_consumer_row", idx)),
                            Sense::hover(),
                        )
                        .on_hover_text(&item.tooltip);
                    }
                }
            }
            if t2_resp.clicked() {
                if self.settings.sys_addon {
                    scroll_sys_top = true;
                    go_tab = Some(ActiveTab::System);
                } else {
                    go_tab = Some(ActiveTab::Settings);
                }
            }
        });

        ui.add_space(10.0);

        // 4. Bento Grid Row 2 (56% / 44%, exact equal height = 116 px): Monthly budget | Local ports & net
        two_columns(ui, 0.56, 10.0, |left, right| {
            left.spacing_mut().item_spacing.y = 0.0;
            right.spacing_mut().item_spacing.y = 0.0;

            // --- Tile 3: Monthly budget ---
            let (_t3_rect, t3_resp, t3_inner) =
                allocate_bento_tile(left, egui::Id::new("pulse_tile_budget"), row2_h, pal, true);
            let mut set_budget_clicked = false;
            {
                let mut cui = left.new_child(egui::UiBuilder::new().max_rect(t3_inner));
                cui.set_clip_rect(t3_inner.intersect(left.clip_rect()));
                cui.spacing_mut().item_spacing.y = 0.0;

                let hdr_cy = t3_inner.top() + 9.0;
                cui.painter().text(
                    Pos2::new(t3_inner.left(), hdr_cy),
                    Align2::LEFT_CENTER,
                    t("Monatsbudget", "Monthly budget"),
                    font_semi(TYPE_MD),
                    pal.ink_muted,
                );

                if let Some(ref b) = budget {
                    let share = if b.share.is_finite() { b.share.max(0.0) } else { 0.0 };
                    let peak_share = if b.peak_share.is_finite() {
                        b.peak_share.max(0.0)
                    } else {
                        share
                    };
                    let pct = (share * 100.0).round();
                    let (st_col, st_lbl) = if peak_share >= 1.0 {
                        (
                            pal.danger,
                            if share >= 1.0 {
                                tr!("{:.0} % \u{00fc}ber Plan", "{:.0}% over limit", pct)
                            } else {
                                tr!("{:.0} % Risiko", "{:.0}% at risk", pct)
                            },
                        )
                    } else if peak_share >= 0.80 {
                        (pal.warn, tr!("{:.0} % knapp", "{:.0}% near limit", pct))
                    } else {
                        (pal.ok, tr!("{:.0} % im Plan", "{:.0}% on track", pct))
                    };
                    draw_soft_pill_right(
                        cui.painter(),
                        Pos2::new(t3_inner.right(), hdr_cy),
                        &st_lbl,
                        st_col,
                        pal,
                    );

                    // Value row: Spent (TYPE_XL SemiBold) | of Budget
                    let val_y = t3_inner.top() + 44.0;
                    cui.painter().text(
                        Pos2::new(t3_inner.left(), val_y),
                        Align2::LEFT_BOTTOM,
                        fmt_euro(if b.spent_ct.is_finite() { b.spent_ct } else { 0.0 }),
                        font_semi(TYPE_XL),
                        pal.ink,
                    );
                    cui.painter().text(
                        Pos2::new(t3_inner.right(), val_y - 3.0),
                        Align2::RIGHT_BOTTOM,
                        tr!(
                            "von {}",
                            "of {}",
                            fmt_euro(if b.budget_ct.is_finite() { b.budget_ct } else { 0.0 })
                        ),
                        font_ui(TYPE_SM),
                        pal.ink_muted,
                    );

                    // Progress meter (5 px tall)
                    let bar_rect = Rect::from_min_size(
                        Pos2::new(t3_inner.left(), t3_inner.top() + 56.0),
                        Vec2::new(t3_inner.width(), 5.0),
                    );
                    draw_meter_bar(cui.painter(), bar_rect, share, st_col, pal.input_ground);

                    // Footer: Forecast | Today
                    let fy = t3_inner.bottom() - 7.0;
                    cui.painter().text(
                        Pos2::new(t3_inner.left(), fy),
                        Align2::LEFT_CENTER,
                        tr!(
                            "Prognose {}",
                            "Forecast {}",
                            fmt_euro(if b.projection_ct.is_finite() {
                                b.projection_ct
                            } else {
                                0.0
                            })
                        ),
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                    cui.painter().text(
                        Pos2::new(t3_inner.right(), fy),
                        Align2::RIGHT_CENTER,
                        tr!("Heute {}", "Today {}", fmt_euro(today_cost_ct)),
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                } else {
                    // No budget configured: show live month cost + forecast + link to Settings
                    let link_txt = t("Budget festlegen \u{2192}", "Set budget \u{2192}");
                    let lg = cui
                        .painter()
                        .layout_no_wrap(link_txt.to_string(), font_semi(TYPE_XS), pal.action);
                    let link_rect = Rect::from_min_size(
                        Pos2::new(t3_inner.right() - lg.size().x - 4.0, hdr_cy - 10.0),
                        Vec2::new(lg.size().x + 4.0, 20.0),
                    );
                    let link_resp = cui
                        .interact(link_rect, egui::Id::new("pulse_set_budget_link"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let link_col = if link_resp.hovered() {
                        pal.ink
                    } else {
                        pal.action
                    };
                    cui.painter().text(
                        Pos2::new(link_rect.right(), hdr_cy),
                        Align2::RIGHT_CENTER,
                        link_txt,
                        font_semi(TYPE_XS),
                        link_col,
                    );
                    if link_resp.clicked() {
                        set_budget_clicked = true;
                        go_tab = Some(ActiveTab::Settings);
                    }

                    let val_y = t3_inner.top() + 50.0;
                    cui.painter().text(
                        Pos2::new(t3_inner.left(), val_y),
                        Align2::LEFT_BOTTOM,
                        fmt_euro(month_spent_ct),
                        font_semi(TYPE_XL),
                        pal.ink,
                    );
                    cui.painter().text(
                        Pos2::new(t3_inner.right(), val_y - 3.0),
                        Align2::RIGHT_BOTTOM,
                        t("diesen Monat", "this month"),
                        font_ui(TYPE_SM),
                        pal.ink_muted,
                    );

                    let fy = t3_inner.bottom() - 7.0;
                    cui.painter().text(
                        Pos2::new(t3_inner.left(), fy),
                        Align2::LEFT_CENTER,
                        tr!("Prognose {}", "Forecast {}", fmt_euro(month_proj_ct)),
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                    cui.painter().text(
                        Pos2::new(t3_inner.right(), fy),
                        Align2::RIGHT_CENTER,
                        tr!("Heute {}", "Today {}", fmt_euro(today_cost_ct)),
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                }
            }
            if t3_resp.clicked() && !set_budget_clicked {
                go_tab = Some(ActiveTab::Sessions);
            }

            // --- Tile 4: Local ports & net ---
            let (_t4_rect, t4_resp, t4_inner) =
                allocate_bento_tile(right, egui::Id::new("pulse_tile_ports"), row2_h, pal, true);
            let mut nested_port_action = false;
            {
                let mut cui = right.new_child(egui::UiBuilder::new().max_rect(t4_inner));
                cui.set_clip_rect(t4_inner.intersect(right.clip_rect()));
                cui.spacing_mut().item_spacing.y = 0.0;

                if self.settings.sys_addon {
                    let hdr_bottom = draw_tile_header(
                        cui.painter(),
                        t4_inner,
                        t("Lokale Ports", "Local ports"),
                        t("OAuth-sicher", "OAuth-safe"),
                        pal.ok,
                        pal,
                    );

                    let ports = sorted_pulse_ports(self.collect_unified_ports());
                    let foot_h = 16.0_f32;
                    let mid_top = hdr_bottom + 9.0;
                    let mid_bot = t4_inner.bottom() - foot_h - 4.0;

                    if ports.is_empty() {
                        let cy = (mid_top + mid_bot) * 0.5;
                        cui.painter().text(
                            Pos2::new(t4_inner.left(), cy - 6.0),
                            Align2::LEFT_CENTER,
                            t("Keine offenen Ports", "No open ports"),
                            font_ui(TYPE_SM),
                            pal.ink_faint,
                        );
                        cui.painter().text(
                            Pos2::new(t4_inner.left(), cy + 10.0),
                            Align2::LEFT_CENTER,
                            t("Pr\u{00fc}fen \u{2192}", "Check \u{2192}"),
                            font_semi(TYPE_XS),
                            pal.action,
                        );
                    } else {
                        // Render at most 4 compact pills across max 2 rows + optional `+N` overflow pill.
                        let total_ports = ports.len();
                        let pill_h = 22.0_f32;
                        let gap_x = 5.0_f32;
                        let gap_y = 5.0_f32;
                        let max_rows = 2usize;
                        let max_show = if total_ports > 4 { 3 } else { total_ports.min(4) };

                        let mut px = t4_inner.left();
                        let mut py = mid_top;
                        let mut row_idx = 0usize;
                        let mut shown_count = 0usize;

                        let pill_items: Vec<&UnifiedPortItem> =
                            ports.iter().take(max_show).collect();
                        for (idx, item) in pill_items.iter().enumerate() {
                            let port_lbl = format!(":{}", item.port);
                            let port_col = if item.web_url.is_some() {
                                pal.action
                            } else {
                                pal.ink_muted
                            };
                            let pg = cui.painter().layout_no_wrap(
                                port_lbl,
                                font_mono(TYPE_XS),
                                port_col,
                            );
                            let name_raw = if item.title.is_empty() {
                                &item.proc_name
                            } else {
                                &item.title
                            };
                            let max_name_w = 88.0_f32;
                            let ng = cui.painter().layout_no_wrap(
                                name_raw.to_string(),
                                font_semi(TYPE_XS),
                                pal.ink,
                            );
                            let drawn_nw = ng.size().x.min(max_name_w);
                            let pw = (8.0 + drawn_nw + 4.0 + pg.size().x + 8.0)
                                .min(t4_inner.width());

                            if px + pw > t4_inner.right() && px > t4_inner.left() {
                                row_idx += 1;
                                if row_idx >= max_rows || py + gap_y + pill_h > mid_bot + 4.0 {
                                    break;
                                }
                                px = t4_inner.left();
                                py += pill_h + gap_y;
                            }

                            let p_rect = Rect::from_min_size(Pos2::new(px, py), Vec2::new(pw, pill_h));
                            let p_resp = cui
                                .interact(p_rect, egui::Id::new(("pulse_port_pill", idx)), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{} \u{00b7} {} (PID {})",
                                    name_raw, item.host_port, item.pid
                                ));
                            let p_bg = if p_resp.hovered() {
                                pal.hover
                            } else {
                                pal.input_ground
                            };
                            cui.painter()
                                .rect_filled(p_rect, Rounding::same(RADIUS_PILL), p_bg);
                            let clip_w = (p_rect.right() - 8.0 - pg.size().x - 4.0 - (p_rect.left() + 8.0))
                                .max(12.0);
                            let name_clip = Rect::from_min_max(
                                Pos2::new(p_rect.left() + 8.0, p_rect.top()),
                                Pos2::new(p_rect.left() + 8.0 + clip_w, p_rect.bottom()),
                            )
                            .intersect(cui.clip_rect());
                            cui.painter().with_clip_rect(name_clip).galley(
                                Pos2::new(p_rect.left() + 8.0, p_rect.center().y - ng.size().y * 0.5),
                                ng,
                                pal.ink,
                            );
                            cui.painter().galley(
                                Pos2::new(
                                    p_rect.right() - 8.0 - pg.size().x,
                                    p_rect.center().y - pg.size().y * 0.5,
                                ),
                                pg,
                                port_col,
                            );
                            if p_resp.clicked() {
                                nested_port_action = true;
                                if let Some(ref url) = item.web_url {
                                    open_url = Some(url.clone());
                                } else {
                                    scroll_sys_top = true;
                                    go_tab = Some(ActiveTab::System);
                                }
                            }
                            px += pw + gap_x;
                            shown_count += 1;
                        }

                        if total_ports > shown_count {
                            let rem = total_ports - shown_count;
                            let more_txt = format!("+{rem}");
                            let mg = cui.painter().layout_no_wrap(
                                more_txt,
                                font_semi(TYPE_XS),
                                pal.ink_muted,
                            );
                            let mw = mg.size().x + 14.0;
                            if px + mw > t4_inner.right() && row_idx + 1 < max_rows {
                                px = t4_inner.left();
                                py += pill_h + gap_y;
                            }
                            if px + mw <= t4_inner.right() + 0.5 {
                                let mr = Rect::from_min_size(Pos2::new(px, py), Vec2::new(mw, pill_h));
                                let m_resp = cui
                                    .interact(mr, egui::Id::new("pulse_port_more"), Sense::click())
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(t("Alle Ports anzeigen", "Show all ports"));
                                cui.painter().rect_filled(
                                    mr,
                                    Rounding::same(RADIUS_PILL),
                                    if m_resp.hovered() {
                                        pal.hover
                                    } else {
                                        pal.input_ground
                                    },
                                );
                                cui.painter().galley(
                                    mr.center() - mg.size() * 0.5,
                                    mg,
                                    pal.ink_muted,
                                );
                                if m_resp.clicked() {
                                    nested_port_action = true;
                                    scroll_sys_top = true;
                                    go_tab = Some(ActiveTab::System);
                                }
                            }
                        }
                    }

                    // Footer: ↓ down · ↑ up | Net →
                    let foot_rect = Rect::from_min_max(
                        Pos2::new(t4_inner.left(), t4_inner.bottom() - foot_h),
                        t4_inner.max,
                    );
                    let fcy = foot_rect.center().y;
                    let (dn, du) = fmt_rate_brief(self.sys_view.down);
                    let (un, uu) = fmt_rate_brief(self.sys_view.up);
                    let rate_txt = format!("\u{2193} {dn} {du} \u{00b7} \u{2191} {un} {uu}");
                    let net_lbl = t("Netz \u{2192}", "Net \u{2192}");
                    let ng = cui
                        .painter()
                        .layout_no_wrap(net_lbl.to_string(), font_semi(TYPE_XS), pal.ink_muted);
                    let net_rect = Rect::from_min_size(
                        Pos2::new(foot_rect.right() - ng.size().x - 6.0, foot_rect.top()),
                        Vec2::new(ng.size().x + 6.0, foot_h),
                    );
                    let net_resp = cui
                        .interact(net_rect, egui::Id::new("pulse_net_link"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let net_col = if net_resp.hovered() {
                        pal.action
                    } else {
                        pal.ink_muted
                    };
                    cui.painter().text(
                        Pos2::new(net_rect.right(), fcy),
                        Align2::RIGHT_CENTER,
                        net_lbl,
                        font_semi(TYPE_XS),
                        net_col,
                    );
                    if net_resp.clicked() {
                        nested_port_action = true;
                        go_tab = Some(ActiveTab::Net);
                    }

                    let rate_clip = Rect::from_min_max(
                        foot_rect.min,
                        Pos2::new((net_rect.left() - 6.0).max(foot_rect.left() + 40.0), foot_rect.bottom()),
                    )
                    .intersect(cui.clip_rect());
                    cui.painter().with_clip_rect(rate_clip).text(
                        Pos2::new(foot_rect.left(), fcy),
                        Align2::LEFT_CENTER,
                        rate_txt,
                        font_ui(TYPE_XS),
                        pal.ink_faint,
                    );
                } else {
                    let hdr_bottom = draw_tile_header(
                        cui.painter(),
                        t4_inner,
                        t("Lokale Ports & Netz", "Local ports & net"),
                        "",
                        pal.ink_faint,
                        pal,
                    );
                    let cy = hdr_bottom + (t4_inner.bottom() - hdr_bottom) * 0.36;
                    cui.painter().text(
                        Pos2::new(t4_inner.left(), cy),
                        Align2::LEFT_CENTER,
                        t("System-Add-on aus", "System add-on off"),
                        font_ui(TYPE_SM),
                        pal.ink_muted,
                    );
                    cui.painter().text(
                        Pos2::new(t4_inner.left(), t4_inner.bottom() - 8.0),
                        Align2::LEFT_CENTER,
                        t("Aktivieren \u{2192}", "Enable \u{2192}"),
                        font_semi(TYPE_XS),
                        pal.action,
                    );
                }
            }
            if t4_resp.clicked() && !nested_port_action {
                if self.settings.sys_addon {
                    scroll_sys_top = true;
                    go_tab = Some(ActiveTab::System);
                } else {
                    go_tab = Some(ActiveTab::Settings);
                }
            }
        });

        ui.spacing_mut().item_spacing.y = prev_spacing_y;

        if let Some(url) = open_url {
            open_safe_url(&url);
        }
        if let Some(idx) = open_spike {
            self.open_spike_idx = Some(idx);
            self.switch_tab(ActiveTab::Spikes);
        } else if let Some(tab) = go_tab {
            if scroll_sys_top {
                self.scroll_system_top = true;
            }
            self.switch_tab(tab);
        }
    }

    /// Hero card with 36 pt live wattage, EU/part-filter soft pill, cost/h + today/month subline,
    /// interactive 4-segment Energy-Flow bar, and single-row clickable 4-item legend.
    fn render_pulse_hero_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        today_cost_ct: f64,
        month_proj_ct: f64,
    ) {
        let w = ui.available_width().max(120.0);
        let hero_stroke = if pal.is_light {
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(20, 23, 29, 16))
        } else {
            Stroke::NONE
        };
        let hero_resp = egui::Frame::none()
            .fill(pal.card)
            .stroke(hero_stroke)
            .rounding(Rounding::same(RADIUS_CARD))
            .inner_margin(egui::Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.set_min_width((w - 32.0).max(88.0));
                ui.spacing_mut().item_spacing.y = 0.0;

                // Reserve top row first; paint it after bar + legend so hover preview has 0-frame lag.
                let (hero_row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());

                ui.add_space(10.0);
                let bar_focus = render_energy_flow_bar(self, ui, pal, 8.0);
                // If bar returned a part different from selection, the user is actively hovering a segment.
                let hovered_bar_override = bar_focus.filter(|&p| Some(p) != self.selected_energy_part);

                ui.add_space(9.0);
                let hovered_legend = self.render_pulse_legend(ui, pal, hovered_bar_override);

                let active_part = hovered_bar_override
                    .or(hovered_legend)
                    .or(self.selected_energy_part);

                self.paint_pulse_hero_row(
                    ui,
                    hero_row_rect,
                    pal,
                    active_part,
                    today_cost_ct,
                    month_proj_ct,
                );
            });
        draw_top_sheen(ui.painter(), hero_resp.response.rect, RADIUS_CARD, pal.top_sheen);
    }

    /// Single-row interactive 4-part legend (`CPU`, `GPU`, `Monitore`, `System & PSU`).
    /// Never wraps or clips on `536 px` inner Hero width in DE or EN.
    fn render_pulse_legend(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        hovered_bar_override: Option<EnergyPart>,
    ) -> Option<EnergyPart> {
        let parts = EnergyPart::all();
        let row_w = ui.available_width().max(100.0);
        let row_h = 20.0_f32;
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
        let total_w = parts
            .iter()
            .map(|p| p.watts(&self.reading))
            .sum::<f64>()
            .max(1.0);

        struct LegEntry {
            part: EnergyPart,
            label: String,
            watt_txt: String,
            item_w: f32,
        }

        let mut entries = Vec::with_capacity(4);
        let mut sum_item_w = 0.0_f32;
        for part in parts {
            let label = part_short_label(self, part);
            let pw = part.watts(&self.reading);
            let watt_txt = format!("{:.0} W", pw);
            let lg = ui
                .painter()
                .layout_no_wrap(label.clone(), font_ui(TYPE_SM), pal.ink_muted);
            let wg = ui
                .painter()
                .layout_no_wrap(watt_txt.clone(), font_semi(TYPE_SM), pal.ink);
            // pad_l(5) + dot(7) + gap(5) + label + gap(4) + watts + pad_r(5)
            let item_w = 5.0 + 7.0 + 5.0 + lg.size().x + 4.0 + wg.size().x + 5.0;
            sum_item_w += item_w;
            entries.push(LegEntry {
                part,
                label,
                watt_txt,
                item_w,
            });
        }

        // Distribute evenly across row_w; clamp compactly if ever narrower than natural width.
        let scale = if sum_item_w > row_w && sum_item_w > 0.0 {
            (row_w / sum_item_w).clamp(0.65, 1.0)
        } else {
            1.0
        };
        let total_drawn = sum_item_w * scale;
        let gap = if row_w > total_drawn {
            (row_w - total_drawn) / 3.0
        } else {
            0.0
        };

        let mut hovered_legend: Option<EnergyPart> = None;
        let mut clicked_legend: Option<EnergyPart> = None;
        let mut rects: Vec<(EnergyPart, Rect, egui::Response, String, String)> =
            Vec::with_capacity(4);

        let mut x = row_rect.left();
        for (i, e) in entries.into_iter().enumerate() {
            let iw = (e.item_w * scale).min((row_rect.right() - x).max(16.0));
            let ir = Rect::from_min_size(Pos2::new(x, row_rect.top()), Vec2::new(iw, row_h));
            let resp = ui
                .interact(ir, egui::Id::new(("pulse_leg", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() {
                hovered_legend = Some(e.part);
            }
            if resp.clicked() {
                clicked_legend = Some(e.part);
            }
            let pw = e.part.watts(&self.reading);
            let share_pct = (pw / total_w * 100.0).clamp(0.0, 100.0);
            let tip = format!(
                "{} \u{00b7} {:.0} W ({:.0}%) \u{00b7} {}",
                e.part.label(self),
                pw,
                share_pct,
                e.part.source_badge(&self.reading)
            );
            resp.clone().on_hover_text(tip);
            rects.push((e.part, ir, resp, e.label, e.watt_txt));
            x += iw + gap;
        }

        if let Some(cp) = clicked_legend {
            if self.selected_energy_part == Some(cp) {
                self.selected_energy_part = None;
            } else {
                self.selected_energy_part = Some(cp);
            }
        }

        let focus = hovered_bar_override
            .or(hovered_legend)
            .or(self.selected_energy_part);

        for (part, ir, resp, label, watt_txt) in rects {
            let is_focus = focus == Some(part);
            let dimmed = focus.is_some() && !is_focus;
            if is_focus || resp.hovered() {
                ui.painter()
                    .rect_filled(ir, Rounding::same(6.0), pal.hover);
            }
            let dot_col = if dimmed {
                part.color(pal).gamma_multiply(0.32)
            } else {
                part.color(pal)
            };
            let lbl_col = if is_focus {
                pal.ink
            } else if dimmed {
                pal.ink_faint
            } else {
                pal.ink_muted
            };
            let val_col = if dimmed { pal.ink_faint } else { pal.ink };

            let cy = ir.center().y;
            let dot_x = ir.left() + 5.0 + 3.5;
            ui.painter().circle_filled(Pos2::new(dot_x, cy), 3.5, dot_col);

            let text_left = ir.left() + 17.0;
            let base_clip = ui.clip_rect();
            let inner_clip = Rect::from_min_max(
                Pos2::new(text_left, ir.top()),
                Pos2::new((ir.right() - 4.0).max(text_left + 8.0), ir.bottom()),
            )
            .intersect(base_clip);
            let wg = ui
                .painter()
                .layout_no_wrap(watt_txt, font_semi(TYPE_SM), val_col);
            let lg = ui
                .painter()
                .layout_no_wrap(label, font_ui(TYPE_SM), lbl_col);
            let ww = wg.size().x;
            let lbl_clip = Rect::from_min_max(
                inner_clip.min,
                Pos2::new((inner_clip.right() - ww - 4.0).max(inner_clip.left()), inner_clip.bottom()),
            )
            .intersect(base_clip);
            ui.painter().with_clip_rect(lbl_clip).galley(
                Pos2::new(text_left, cy - lg.size().y * 0.5),
                lg,
                lbl_col,
            );
            ui.painter().with_clip_rect(inner_clip).galley(
                Pos2::new((inner_clip.right() - ww).max(text_left), cy - wg.size().y * 0.5),
                wg,
                val_col,
            );
        }

        hovered_legend
    }

    fn paint_pulse_hero_row(
        &self,
        ui: &mut egui::Ui,
        row: Rect,
        pal: &ThemePalette,
        active_part: Option<EnergyPart>,
        today_cost_ct: f64,
        month_proj_ct: f64,
    ) {
        let total_w = sanitize_watts(self.reading.watts);
        let starting = !self.has_real_reading && total_w <= 0.0;
        let alert =
            active_part.is_none() && self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;

        let disp_w = match active_part {
            Some(part) => part.watts(&self.reading),
            None => total_w,
        };
        let watt_str = if starting && active_part.is_none() {
            "\u{2013}".to_string()
        } else {
            format!("{:.0}", disp_w)
        };
        let watt_col = if let Some(part) = active_part {
            part.color(pal)
        } else if alert {
            pal.danger
        } else {
            number_color(disp_w, pal)
        };

        let baseline_y = row.bottom() - 4.0;
        let wg = ui
            .painter()
            .layout_no_wrap(watt_str, font_semi(TYPE_HERO), watt_col);
        let ws = wg.size();
        ui.painter()
            .galley(Pos2::new(row.left(), baseline_y - ws.y + 4.0), wg, watt_col);

        let ug = ui
            .painter()
            .layout_no_wrap("W".to_string(), font_ui(14.0), pal.ink_muted);
        let unit_x = row.left() + ws.x + 5.0;
        ui.painter()
            .galley(Pos2::new(unit_x, baseline_y - ug.size().y - 2.0), ug, pal.ink_muted);

        let pill_x = unit_x + 19.0;
        let pill_cy = baseline_y - ws.y * 0.42;
        if let Some(part) = active_part {
            let txt = format!(
                "{} \u{00b7} {}",
                part_short_label(self, part),
                part.source_badge(&self.reading)
            );
            draw_soft_pill(ui.painter(), Pos2::new(pill_x, pill_cy), &txt, part.color(pal), pal);
        } else {
            let cls = class_of(total_w);
            let txt = if starting {
                "EU \u{2013}".to_string()
            } else {
                format!("EU {cls}")
            };
            let p_rect =
                draw_soft_pill(ui.painter(), Pos2::new(pill_x, pill_cy), &txt, pal.action, pal);
            ui.interact(p_rect, egui::Id::new("pulse_hero_eu_pill"), Sense::hover())
                .on_hover_text(t(
                    "EU-Energieklasse nach Leistung\nA unter 150 W, je Klasse +100 W, G ab 650 W",
                    "EU energy class by power\nA below 150 W, +100 W per class, G from 650 W",
                ));
        }

        // Right: Running hourly cost (TYPE_XL SemiBold) + unit | Today · Month ~ (or Share XX% of YYY W)
        let price_ct = if self.settings.price_ct.is_finite() && self.settings.price_ct >= 0.0 {
            self.settings.price_ct
        } else {
            0.0
        };
        let ct_per_h = (disp_w / 1000.0) * price_ct;
        let money = fmt_money_ct(ct_per_h);
        let (cost_num, cost_unit) = match money.rsplit_once(' ') {
            Some((n, u)) => (n.to_string(), format!("{u}/h")),
            None => (money, "/h".to_string()),
        };
        let unit_g = ui
            .painter()
            .layout_no_wrap(cost_unit, font_ui(TYPE_MD), pal.ink_muted);
        let num_g = ui
            .painter()
            .layout_no_wrap(cost_num, font_semi(TYPE_XL), pal.ink);
        let cost_y = row.top() + 26.0;
        ui.painter().galley(
            Pos2::new(row.right() - unit_g.size().x, cost_y - unit_g.size().y - 2.0),
            unit_g.clone(),
            pal.ink_muted,
        );
        ui.painter().galley(
            Pos2::new(
                row.right() - unit_g.size().x - 3.0 - num_g.size().x,
                cost_y - num_g.size().y,
            ),
            num_g,
            pal.ink,
        );

        let sub_txt = if active_part.is_some() {
            let share_pct = if total_w > 0.0 {
                (disp_w / total_w * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            tr!(
                "Anteil {:.0} % von {:.0} W",
                "Share {:.0}% of {:.0} W",
                share_pct,
                total_w
            )
        } else {
            tr!(
                "Heute {} \u{00b7} Monat ~{}",
                "Today {} \u{00b7} Month ~{}",
                fmt_euro(today_cost_ct),
                fmt_euro(month_proj_ct)
            )
        };
        ui.painter().text(
            Pos2::new(row.right(), baseline_y),
            Align2::RIGHT_BOTTOM,
            sub_txt,
            font_ui(TYPE_SM),
            pal.ink_muted,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n;
    use crate::sensors::{ListeningPortEntry, RamGroup, WebServiceInfo};
    use std::sync::Arc;

    fn render_pulse_at_596x536(app: &mut StromWidgetApp, skin: &str) -> (f32, usize) {
        app.settings.theme = skin.to_string();
        let pal = ThemePalette::for_id(skin);
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        crate::theme::set_brand(crate::theme::is_brand_theme(skin));

        let mut content_bottom = 0.0_f32;
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(596.0, 536.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(pal.ground))
                    .show(ctx, |ui| {
                        // Exact Pulse shell geometry: 42 px topbar + margin(14, 14, 12, 10)
                        let mut body_ui = ui.new_child(
                            egui::UiBuilder::new().max_rect(Rect::from_min_size(
                                Pos2::new(14.0, 42.0 + 12.0),
                                Vec2::new(596.0 - 28.0, 536.0 - 42.0 - 12.0 - 10.0),
                            )),
                        );
                        app.render_pulse_overview(&mut body_ui, ctx, &pal);
                        content_bottom = body_ui.min_rect().bottom() + 10.0;
                    });
            },
        );
        (content_bottom, out.shapes.len())
    }

    #[test]
    fn pulse_zero_scroll_dark_and_light_de_and_en_normal_and_alerts() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();

        for (lang, en) in [("de", false), ("en", true)] {
            i18n::set_en(en);
            for skin in ["pulse", "pulse_light"] {
                let (mut app, dir) = crate::ui::flyout::make_test_app(&format!("pulse-{lang}-{skin}"));
                app.settings.lang = lang.into();
                app.settings.monthly_budget = 45.0;
                app.has_real_reading = true;

                // Normal state
                let (bot, shapes) = render_pulse_at_596x536(&mut app, skin);
                assert!(shapes > 10, "expected painted shapes for {skin}/{lang}");
                assert!(
                    bot <= 536.0,
                    "Pulse overflowed vertically (normal, {skin}/{lang}): {bot:.1} > 536.0"
                );

                // Active high-watt alert + battery simultaneously
                app.high_watt_alert_active = true;
                app.settings.high_watt_alert_w = 150.0;
                app.reading.battery.present = true;
                app.reading.battery.on_battery = true;
                app.reading.battery.percent = Some(18);
                app.reading.battery.rate_w = Some(42.5);
                let (bot_alert, shapes_alert) = render_pulse_at_596x536(&mut app, skin);
                assert!(shapes_alert > 10);
                assert!(
                    bot_alert <= 536.0,
                    "Pulse overflowed vertically (alert+battery, {skin}/{lang}): {bot_alert:.1} > 536.0"
                );

                let _ = std::fs::remove_dir_all(&dir);
            }
        }

        i18n::set_en(prev_en);
    }

    #[test]
    fn pulse_handles_edge_cases_and_128_ports_without_overflow() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        i18n::set_en(false);

        let (mut app, dir) = crate::ui::flyout::make_test_app("pulse-edge");
        app.settings.lang = "de".into();

        // 1. sys_addon = false + monthly_budget = 0.0 + 0 ports/spikes/procs
        app.settings.sys_addon = false;
        app.settings.monthly_budget = 0.0;
        app.sys_view.all_ports = Arc::new(Vec::new());
        app.sys_view.web = Arc::new(Vec::new());
        app.sys_view.top = Arc::new(Vec::new());
        app.reading.top_moment.clear();
        {
            let mut mgr = app.session_mgr.lock().unwrap();
            mgr.s.spikes.clear();
        }
        let (bot1, _) = render_pulse_at_596x536(&mut app, "pulse");
        assert!(bot1 <= 536.0, "empty/disabled state overflow: {bot1:.1}");

        // 2. 128 ports with Web UIs mixed in -> capped pills + "+N" overflow pill, zero overflow
        app.settings.sys_addon = true;
        let many_ports: Vec<ListeningPortEntry> = (0..128)
            .map(|i| ListeningPortEntry {
                port: 3000 + i as u16,
                addr: "127.0.0.1".into(),
                pid: 1000 + i as u32,
                name: format!("service-{i}"),
                is_web: i % 10 == 0,
                web_url: (i % 10 == 0).then(|| format!("http://127.0.0.1:{}", 3000 + i)),
                web_title: (i % 10 == 0).then(|| format!("App {i}")),
            })
            .collect();
        app.sys_view.all_ports = Arc::new(many_ports);
        app.sys_view.web = Arc::new(vec![WebServiceInfo {
            port: 3000,
            pid: 1000,
            name: "node".into(),
            title: "Next.js App".into(),
            url: "http://127.0.0.1:3000".into(),
            lan: false,
        }]);
        app.sys_view.top = Arc::new(vec![RamGroup {
            n: "Brave Browser".into(),
            title: "Brave".into(),
            count: 16,
            mem: 2_362_232_012,
            cpu: 4.2,
            disk_bps: 0.0,
            net_bps: None,
            rep_pid: 42,
            pids: vec![42],
        }]);
        let (bot2, _) = render_pulse_at_596x536(&mut app, "pulse_light");
        assert!(bot2 <= 536.0, "128 ports overflow: {bot2:.1}");

        // 3. NaN & 9999 W extreme values + selected_energy_part = Some(Gpu)
        app.reading.watts = f64::NAN;
        app.reading.parts.cpu.w = f64::NAN;
        app.reading.parts.gpu.w = 9999.0;
        app.settings.price_ct = f64::NAN;
        app.selected_energy_part = Some(EnergyPart::Gpu);
        let (bot3, _) = render_pulse_at_596x536(&mut app, "pulse");
        assert!(bot3 <= 536.0, "NaN/9999W hero filter overflow: {bot3:.1}");

        app.reading.watts = 9999.0;
        app.selected_energy_part = None;
        let (bot4, _) = render_pulse_at_596x536(&mut app, "pulse");
        assert!(bot4 <= 536.0, "9999W normal overflow: {bot4:.1}");

        // 4. Web UI sorting places web services ahead of databases and plain dev ports
        let sorted = sorted_pulse_ports(app.collect_unified_ports());
        assert!(sorted[0].is_web && sorted[0].web_url.is_some());

        i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
