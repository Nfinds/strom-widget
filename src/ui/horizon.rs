//! Horizon (Flat Panorama Dock, `804 x 316` overview / `804 x 520` drill-down).
//!
//! Edge-to-edge 3-column layout sitting directly on `pal.ground`, separated by two `1 px`
//! `pal.rule` hairlines with zero outer card borders and guaranteed zero-scroll height (`278 px`
//! beneath the `38 px` Horizon topbar).

use crate::daybook::{self, month_start};
use crate::format::{fmt_dur, fmt_euro, fmt_money_ct, fmt_rate_brief, format_de_price};
use crate::i18n::{self, t};
use crate::power::class_of;
use crate::theme::{
    font_mono, font_semi, font_ui, ThemePalette, RADIUS_CONTROL, RADIUS_PILL, TYPE_HERO, TYPE_MD,
    TYPE_SM, TYPE_XS,
};
use crate::ui::overview::{
    collect_top_consumers, render_compact_sparkline_15m, EnergyPart, HorizonRightTab,
};
use crate::ui::system::{open_safe_url, UnifiedPortItem};
use crate::ui::{draw_hover_row_bar, draw_meter_bar};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};

/// Fixed panorama body height beneath the `38 px` Horizon topbar (`38 + 278 = 316 px`).
pub(crate) const HORIZON_PANORAMA_H: f32 = 278.0;
const COL_PAD_X: f32 = 14.0;
const COL_PAD_Y: f32 = 12.0;
const HAIRLINE_W: f32 = 1.0;
const SPARKLINE_H: f32 = 146.0;
const RIGHT_SEG_H: f32 = 26.0;

/// Computes responsive widths `(left, mid, right)` for the 3-column panorama grid, leaving
/// `2.0 px` total for the two vertical `1 px` `pal.rule` hairlines.
pub(crate) fn panorama_column_widths(avail_w: f32) -> (f32, f32, f32) {
    let w = if avail_w.is_finite() {
        avail_w.max(120.0)
    } else {
        804.0
    };
    let usable = (w - HAIRLINE_W * 2.0).max(60.0);
    if w >= 760.0 {
        let left = 244.0_f32;
        let right = 256.0_f32;
        let mid = (usable - left - right).max(80.0);
        (left, mid, right)
    } else {
        let left = (w * 0.30).floor().max(20.0);
        let right = (w * 0.32).floor().max(20.0);
        let mid = (usable - left - right).max(20.0);
        (left, mid, right)
    }
}

fn finite_nonneg(v: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        0.0
    }
}

fn short_part_label(part: EnergyPart) -> &'static str {
    match part {
        EnergyPart::Cpu => "CPU",
        EnergyPart::Gpu => "GPU",
        EnergyPart::Monitors => t("Monitore", "Monitors"),
        EnergyPart::SystemPsu => "System",
    }
}

fn fmt_budget_limit(ct: f64) -> String {
    let abs = finite_nonneg(ct);
    let major = abs / 100.0;
    if (major - major.round()).abs() < 0.005 {
        if i18n::is_usd() {
            format!("${:.0}", major)
        } else {
            format!("{:.0} \u{20ac}", major)
        }
    } else {
        fmt_euro(abs)
    }
}

impl StromWidgetApp {
    /// Edge-to-edge 3-column Horizon panorama overview (`278 px` under `38 px` topbar = `316 px`).
    pub(crate) fn render_horizon_overview(
        &mut self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let avail_w = ui.available_width().max(120.0);
        let (left_w, mid_w, right_w) = panorama_column_widths(avail_w);
        let (grid, _) =
            ui.allocate_exact_size(Vec2::new(avail_w, HORIZON_PANORAMA_H), Sense::hover());

        // Column outer rects sitting directly on `pal.ground`, divided by 2 vertical 1 px hairlines.
        let c1_rect = Rect::from_min_size(grid.min, Vec2::new(left_w, HORIZON_PANORAMA_H));
        let div1_x = c1_rect.right();
        let c2_rect = Rect::from_min_size(
            Pos2::new(div1_x + HAIRLINE_W, grid.top()),
            Vec2::new(mid_w, HORIZON_PANORAMA_H),
        );
        let div2_x = c2_rect.right();
        let c3_rect = Rect::from_min_size(
            Pos2::new(div2_x + HAIRLINE_W, grid.top()),
            Vec2::new(right_w, HORIZON_PANORAMA_H),
        );

        let painter = ui.painter();
        painter.line_segment(
            [
                Pos2::new(div1_x + 0.5, grid.top()),
                Pos2::new(div1_x + 0.5, grid.bottom()),
            ],
            Stroke::new(HAIRLINE_W, pal.rule),
        );
        painter.line_segment(
            [
                Pos2::new(div2_x + 0.5, grid.top()),
                Pos2::new(div2_x + 0.5, grid.bottom()),
            ],
            Stroke::new(HAIRLINE_W, pal.rule),
        );

        let pad = Vec2::new(COL_PAD_X, COL_PAD_Y);
        self.render_horizon_col_power(ui, pal, c1_rect.shrink2(pad));
        self.render_horizon_col_chart(ui, pal, c2_rect.shrink2(pad));
        self.render_horizon_col_right(ui, pal, c3_rect.shrink2(pad));
    }

    // =========================================================================
    // COLUMN 1: Live Watts, EU/Filter Pill & 4 Interactive Breakdown Bars
    // =========================================================================
    fn render_horizon_col_power(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, inner: Rect) {
        let clip = inner.expand2(Vec2::new(2.0, 2.0));
        let parts = EnergyPart::all();
        let weights: [f64; 4] = parts.map(|p| p.watts(&self.reading));
        let total_w: f64 = weights.iter().sum::<f64>().max(1.0);
        let has_data = self.has_real_reading
            || (self.reading.watts.is_finite() && self.reading.watts > 0.0);
        let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
        let price_ct = finite_nonneg(self.settings.price_ct);

        // Precompute the 4 interactive row rects anchored to the bottom of `inner`.
        let row_h = 26.0_f32;
        let row_gap = 7.0_f32;
        let rows_total_h = row_h * 4.0 + row_gap * 3.0;
        let rows_top = (inner.bottom() - rows_total_h).max(inner.top() + 80.0);

        let mut hovered_part: Option<EnergyPart> = None;
        let mut clicked_part: Option<EnergyPart> = None;
        let mut row_rects: [Rect; 4] = [Rect::NOTHING; 4];

        for (i, &part) in parts.iter().enumerate() {
            let y = rows_top + (i as f32) * (row_h + row_gap);
            let r = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), row_h));
            row_rects[i] = r;
            let resp = ui
                .interact(
                    r.expand2(Vec2::new(4.0, 1.5)),
                    ui.id().with(("horizon_part_row", i)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if resp.hovered() {
                hovered_part = Some(part);
            }
            if resp.clicked() {
                clicked_part = Some(part);
            }
            let pct = (weights[i] / total_w) * 100.0;
            resp.on_hover_text(format!(
                "{} \u{00b7} {:.0} W ({:.0}%) \u{00b7} {}",
                part.label(self),
                weights[i],
                pct,
                part.source_badge(&self.reading)
            ));
        }

        if let Some(cp) = clicked_part {
            if self.selected_energy_part == Some(cp) {
                self.selected_energy_part = None;
            } else {
                self.selected_energy_part = Some(cp);
            }
        }

        let focus = hovered_part.or(self.selected_energy_part);
        let (disp_w, watt_col, pill_txt, pill_fg) = if let Some(part) = focus {
            let pw = part.watts(&self.reading);
            let col = part.color(pal);
            let txt = format!(
                "{} \u{00b7} {}",
                short_part_label(part),
                part.source_badge(&self.reading)
            );
            (pw, col, txt, col)
        } else {
            let w = finite_nonneg(self.reading.watts);
            let col = if alert { pal.danger } else { pal.ink };
            let txt = if has_data {
                format!("EU {}", class_of(w))
            } else {
                "\u{2013}".to_string()
            };
            let pfg = if alert {
                pal.danger
            } else if has_data {
                pal.action
            } else {
                pal.ink_muted
            };
            (w, col, txt, pfg)
        };

        let painter = ui.painter().with_clip_rect(clip);
        let watt_str = if has_data {
            format!("{:.0}", disp_w)
        } else {
            "\u{2013}".to_string()
        };
        let wg = painter.layout_no_wrap(watt_str, font_semi(TYPE_HERO), watt_col);
        let ug = painter.layout_no_wrap("W".to_string(), font_ui(14.0), pal.ink_muted);

        let hero_y = inner.top();
        let w_pos = Pos2::new(inner.left(), hero_y);
        let hero_baseline = w_pos.y + wg.size().y * 0.78;
        let u_pos = Pos2::new(w_pos.x + wg.size().x + 4.0, hero_baseline - ug.size().y * 0.78);
        let hero_h = wg.size().y;
        let pill_x = u_pos.x + ug.size().x + 8.0;
        painter.galley(w_pos, wg, watt_col);
        painter.galley(u_pos, ug, pal.ink_muted);

        // Soft EU or active EnergyPart filter pill clipped cleanly inside column 1.
        let max_pill_w = inner.right() - pill_x;
        if max_pill_w >= 26.0 {
            let pg = painter.layout_no_wrap(pill_txt, font_semi(TYPE_XS), pill_fg);
            let pill_h = 20.0_f32;
            let pw = (pg.size().x + 14.0).min(max_pill_w);
            let pill_cy = hero_y + hero_h * 0.52;
            let pill_rect =
                Rect::from_min_size(Pos2::new(pill_x, pill_cy - pill_h * 0.5), Vec2::new(pw, pill_h));
            let pill_bg = if pill_fg == pal.ink_muted {
                pal.input_ground
            } else {
                pill_fg.gamma_multiply(if pal.is_light { 0.11 } else { 0.15 })
            };
            painter.rect_filled(pill_rect, Rounding::same(RADIUS_PILL), pill_bg);
            let p_clip = pill_rect.shrink2(Vec2::new(5.0, 0.0));
            ui.painter().with_clip_rect(p_clip.intersect(clip)).galley(
                Pos2::new(pill_rect.left() + 7.0, pill_cy - pg.size().y * 0.5),
                pg,
                pill_fg,
            );
            if focus.is_some() && self.selected_energy_part.is_some() {
                let p_resp = ui
                    .interact(pill_rect, ui.id().with("horizon_clear_part_pill"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(t("Filter aufheben", "Clear filter"));
                if p_resp.clicked() {
                    self.selected_energy_part = None;
                }
            }
        }

        // Subline: `6,1 ct/h · Sitzung 0,07 € (1:12 h)`
        let ct_h = (disp_w / 1000.0) * price_ct;
        let snap = self.live_session_snapshot();
        let sub_y = hero_y + hero_h + 2.0;
        let ct_col = if let Some(part) = focus {
            part.color(pal)
        } else if alert {
            pal.danger
        } else {
            pal.action
        };
        let ct_g = painter.layout_no_wrap(format!("{}/h", fmt_money_ct(ct_h)), font_semi(TYPE_SM), ct_col);
        let ct_w = ct_g.size().x;
        let sub_cy = sub_y + ct_g.size().y * 0.5;
        painter.galley(Pos2::new(inner.left(), sub_y), ct_g, ct_col);

        let sess_str = tr!(
            " \u{00b7} Sitzung {} ({})",
            " \u{00b7} Session {} ({})",
            fmt_euro(finite_nonneg(snap.cost)),
            fmt_dur(snap.dur_s)
        );
        let sg = painter.layout_no_wrap(sess_str, font_ui(TYPE_SM), pal.ink_muted);
        painter.galley(
            Pos2::new(inner.left() + ct_w, sub_cy - sg.size().y * 0.5),
            sg,
            pal.ink_muted,
        );

        // Paint the 4 interactive breakdown bars.
        for (i, &part) in parts.iter().enumerate() {
            let r = row_rects[i];
            let pw = weights[i];
            let is_dim = matches!(focus, Some(sel) if sel != part);
            let is_hi = matches!(focus, Some(sel) if sel == part);
            let base_col = part.color(pal);
            let bar_col = if is_dim {
                base_col.gamma_multiply(0.32)
            } else {
                base_col
            };
            let lbl_col = if is_hi {
                pal.ink
            } else if is_dim {
                pal.ink_faint.gamma_multiply(0.55)
            } else {
                pal.ink_muted
            };
            let val_col = if is_dim {
                pal.ink_faint.gamma_multiply(0.55)
            } else {
                pal.ink
            };

            if is_hi {
                painter.rect_filled(
                    r.expand2(Vec2::new(5.0, 2.0)),
                    Rounding::same(RADIUS_CONTROL),
                    pal.hover.gamma_multiply(0.65),
                );
            }

            let val_str = if has_data {
                format!("{:.0} W", pw)
            } else {
                "\u{2013} W".to_string()
            };
            let vg = painter.layout_no_wrap(val_str, font_semi(TYPE_SM), val_col);
            let vw = vg.size().x;
            let text_top = r.top();
            let text_h = vg.size().y;
            painter.galley(Pos2::new(r.right() - vw, text_top), vg, val_col);

            let lbl_clip = Rect::from_min_max(
                Pos2::new(r.left(), text_top - 1.0),
                Pos2::new((r.right() - vw - 6.0).max(r.left() + 12.0), text_top + text_h + 2.0),
            );
            let lg = painter.layout_no_wrap(part.label(self), font_ui(TYPE_SM), lbl_col);
            ui.painter()
                .with_clip_rect(lbl_clip.intersect(clip))
                .galley(Pos2::new(r.left(), text_top), lg, lbl_col);

            let bar_rect = Rect::from_min_size(
                Pos2::new(r.left(), (r.bottom() - 5.0).max(text_top + text_h + 2.0)),
                Vec2::new(r.width(), 3.5),
            );
            let frac = (pw / total_w).clamp(0.0, 1.0) as f32;
            draw_hover_row_bar(&painter, bar_rect, frac, bar_col, pal);
        }
    }

    // =========================================================================
    // COLUMN 2: Wide 15-Min Sparkline, Spike Jump & Monthly Budget
    // =========================================================================
    fn render_horizon_col_chart(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, inner: Rect) {
        let clip = inner.expand2(Vec2::new(2.0, 2.0));
        let painter = ui.painter().with_clip_rect(clip);

        // Compute 15-minute average directly from the live ring buffer (consistent with sparkline).
        let avg_15m: Option<f64> = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let cutoff = mgr
                .live
                .back()
                .map(|s| s.t.saturating_sub(900_000))
                .unwrap_or(0);
            let (sum, count) = mgr
                .live
                .iter()
                .filter(|s| s.t >= cutoff && s.w.is_finite() && s.w >= 0.0)
                .fold((0.0_f64, 0usize), |(acc, n), s| (acc + s.w, n + 1));
            if count > 0 {
                Some(sum / count as f64)
            } else {
                None
            }
        };
        let snap = self.live_session_snapshot();
        let avg_w = avg_15m.or(snap.canonical_avg_w).filter(|v| v.is_finite());

        // Header row (20 px): `Leistung · 15 Min` | `Ø 155 W` + clickable spike jump
        let hdr_rect = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 20.0));
        let hdr_cy = hdr_rect.center().y;

        let title_txt = t("Leistung \u{00b7} 15 Min", "Power \u{00b7} 15 min");
        let title_g = painter.layout_no_wrap(title_txt.to_string(), font_semi(TYPE_MD), pal.ink);
        let title_w = title_g.size().x;
        let max_right_w = (hdr_rect.width() - title_w - 8.0).max(0.0);

        let mut right_cursor = hdr_rect.right();
        if let Some(sp) = snap.latest_spike.as_ref().filter(|_| max_right_w >= 48.0) {
            let rise = finite_nonneg(sp.rise_w);
            let sp_lbl = if rise >= 1.0 {
                format!("{} +{:.0} W", sp.label, rise)
            } else {
                format!("{} {:.0} W", sp.label, finite_nonneg(sp.peak))
            };
            let sp_g = painter.layout_no_wrap(sp_lbl.clone(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
            let sp_w = sp_g.size().x.min(max_right_w);
            let sp_rect = Rect::from_min_size(
                Pos2::new(right_cursor - sp_w, hdr_rect.top()),
                Vec2::new(sp_w, hdr_rect.height()),
            );
            let sp_resp = ui
                .interact(sp_rect, ui.id().with("horizon_spike_jump"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(t("Spitze anzeigen", "Inspect spike"));
            let sp_col = if sp_resp.hovered() {
                pal.ink
            } else {
                pal.warn
            };
            ui.painter()
                .with_clip_rect(sp_rect.intersect(clip))
                .galley(
                    Pos2::new(sp_rect.left(), hdr_cy - sp_g.size().y * 0.5),
                    sp_g,
                    sp_col,
                );
            if sp_resp.clicked() {
                self.open_spike_idx = Some(sp.idx);
                self.switch_tab(ActiveTab::Spikes);
            }
            right_cursor = sp_rect.left() - 5.0;
        }

        if let Some(avg) = avg_w {
            let avg_txt = if snap.latest_spike.is_some() && right_cursor < hdr_rect.right() {
                format!("\u{00d8} {:.0} W \u{00b7}", avg)
            } else {
                format!("\u{00d8} {:.0} W", avg)
            };
            let ag = painter.layout_no_wrap(avg_txt, font_ui(TYPE_XS), pal.ink_muted);
            let aw = ag.size().x;
            if right_cursor - aw >= hdr_rect.left() + title_w + 6.0 {
                painter.galley(
                    Pos2::new(right_cursor - aw, hdr_cy - ag.size().y * 0.5),
                    ag,
                    pal.ink_muted,
                );
                right_cursor -= aw + 6.0;
            }
        }

        let title_clip = Rect::from_min_max(
            hdr_rect.min,
            Pos2::new(right_cursor.max(hdr_rect.left() + 40.0), hdr_rect.bottom()),
        );
        ui.painter()
            .with_clip_rect(title_clip.intersect(clip))
            .galley(Pos2::new(hdr_rect.left(), hdr_cy - title_g.size().y * 0.5), title_g, pal.ink);

        // Middle: `146 px` sparkline. Register click BEFORE sparkline so hover crosshair stays active.
        let chart_top = hdr_rect.bottom() + 8.0;
        let budget_h = 48.0_f32;
        let chart_h = SPARKLINE_H.min((inner.bottom() - budget_h - 10.0 - chart_top).max(40.0));
        let chart_rect =
            Rect::from_min_size(Pos2::new(inner.left(), chart_top), Vec2::new(inner.width(), chart_h));
        let spark_click = ui
            .interact(chart_rect, ui.id().with("horizon_spark_click"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let mut chart_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(chart_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        chart_ui.set_width(chart_rect.width());
        render_compact_sparkline_15m(self, &mut chart_ui, pal, chart_h);
        if spark_click.clicked() {
            self.switch_tab(ActiveTab::Sessions);
        }

        // Bottom: compact Monthly Budget block anchored at `inner.bottom()`.
        let budget_rect = Rect::from_min_size(
            Pos2::new(inner.left(), inner.bottom() - budget_h),
            Vec2::new(inner.width(), budget_h),
        );
        let top_y = budget_rect.top();
        let bar_y = top_y + 21.0;
        let bot_y = budget_rect.bottom() - 14.0;
        let bar_rect = Rect::from_min_size(
            Pos2::new(budget_rect.left(), bar_y),
            Vec2::new(budget_rect.width(), 5.0),
        );

        let painter = ui.painter().with_clip_rect(clip);
        if let Some(b) = self.monthly_budget_snapshot() {
            let spent = finite_nonneg(b.spent_ct);
            let limit = finite_nonneg(b.budget_ct).max(1.0);
            let proj = finite_nonneg(b.projection_ct);
            let share = if b.share.is_finite() {
                b.share.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pct_num = if b.share.is_finite() {
                (b.share.max(0.0) * 100.0).round()
            } else {
                0.0
            };
            let over = spent > limit || proj > limit;
            let warn = !over && (proj >= limit * 0.85 || spent >= limit * 0.85);
            let bar_col = if over {
                pal.danger
            } else if warn {
                pal.warn
            } else {
                pal.action
            };

            let right_txt = tr!("Prognose {}", "Est. {}", fmt_euro(proj));
            let rg = painter.layout_no_wrap(right_txt, font_semi(TYPE_XS), bar_col);
            let rw = rg.size().x;
            painter.galley(Pos2::new(budget_rect.right() - rw, top_y), rg, bar_col);

            let left_txt = if budget_rect.width() >= 250.0 {
                tr!(
                    "Monatsbudget \u{00b7} {} / {}",
                    "Monthly budget \u{00b7} {} / {}",
                    fmt_euro(spent),
                    fmt_budget_limit(limit)
                )
            } else {
                tr!(
                    "Budget {} / {}",
                    "Budget {} / {}",
                    fmt_euro(spent),
                    fmt_budget_limit(limit)
                )
            };
            let lg = painter.layout_no_wrap(left_txt, font_ui(TYPE_XS), pal.ink_muted);
            let l_clip = Rect::from_min_max(
                Pos2::new(budget_rect.left(), top_y - 1.0),
                Pos2::new((budget_rect.right() - rw - 6.0).max(budget_rect.left() + 20.0), bar_y),
            );
            ui.painter()
                .with_clip_rect(l_clip.intersect(clip))
                .galley(Pos2::new(budget_rect.left(), top_y), lg, pal.ink_muted);

            draw_meter_bar(&painter, bar_rect, share, bar_col, pal.input_ground);

            let status_txt = if spent > limit {
                tr!("{:.0} % \u{00fc}ber Budget", "{:.0}% over budget", pct_num)
            } else if proj > limit {
                tr!("{:.0} % \u{00b7} Prognose dr\u{00fc}ber", "{:.0}% \u{00b7} est. over", pct_num)
            } else if warn {
                tr!("{:.0} % \u{00b7} knapp", "{:.0}% \u{00b7} tight", pct_num)
            } else {
                tr!("{:.0} % im Plan", "{:.0}% on track", pct_num)
            };
            let link_txt = t("Verlauf \u{2192}", "History \u{2192}");
            let link_g =
                painter.layout_no_wrap(link_txt.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
            let link_rect = Rect::from_min_size(
                Pos2::new(budget_rect.right() - link_g.size().x, bot_y - 2.0),
                Vec2::new(link_g.size().x, 16.0),
            );
            let st_col = if over { bar_col } else { pal.ink_faint };
            let sg = painter.layout_no_wrap(status_txt, font_ui(TYPE_XS), st_col);
            let s_clip = Rect::from_min_max(
                Pos2::new(budget_rect.left(), bot_y - 1.0),
                Pos2::new(
                    (link_rect.left() - 6.0).max(budget_rect.left() + 16.0),
                    budget_rect.bottom(),
                ),
            );
            ui.painter()
                .with_clip_rect(s_clip.intersect(clip))
                .galley(Pos2::new(budget_rect.left(), bot_y), sg, st_col);

            let link_resp = ui
                .interact(link_rect, ui.id().with("horizon_budget_history_link"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            painter.galley(
                Pos2::new(link_rect.left(), bot_y),
                link_g,
                if link_resp.hovered() {
                    pal.ink
                } else {
                    pal.action
                },
            );
            if link_resp.clicked() {
                self.switch_tab(ActiveTab::Sessions);
            }
        } else {
            let (_today_ct, month_ct, proj_ct) = self.horizon_month_costs();
            let right_txt = tr!("Prognose {}", "Est. {}", fmt_euro(proj_ct));
            let rg = painter.layout_no_wrap(right_txt, font_semi(TYPE_XS), pal.action);
            let rw = rg.size().x;
            painter.galley(Pos2::new(budget_rect.right() - rw, top_y), rg, pal.action);

            let left_txt = tr!("Monat {}", "Month {}", fmt_euro(month_ct));
            let lg = painter.layout_no_wrap(left_txt, font_ui(TYPE_XS), pal.ink_muted);
            let l_clip = Rect::from_min_max(
                Pos2::new(budget_rect.left(), top_y - 1.0),
                Pos2::new((budget_rect.right() - rw - 6.0).max(budget_rect.left() + 20.0), bar_y),
            );
            ui.painter()
                .with_clip_rect(l_clip.intersect(clip))
                .galley(Pos2::new(budget_rect.left(), top_y), lg, pal.ink_muted);

            draw_meter_bar(&painter, bar_rect, 0.0, pal.action, pal.input_ground);

            let link_txt = t("Limit setzen \u{2192}", "Set limit \u{2192}");
            let link_g =
                painter.layout_no_wrap(link_txt.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
            let link_rect = Rect::from_min_size(
                Pos2::new(budget_rect.right() - link_g.size().x, bot_y - 2.0),
                Vec2::new(link_g.size().x, 16.0),
            );
            let sg = painter.layout_no_wrap(
                t("Kein Monatslimit aktiv", "No monthly limit set").to_string(),
                font_ui(TYPE_XS),
                pal.ink_faint,
            );
            let s_clip = Rect::from_min_max(
                Pos2::new(budget_rect.left(), bot_y - 1.0),
                Pos2::new(
                    (link_rect.left() - 6.0).max(budget_rect.left() + 16.0),
                    budget_rect.bottom(),
                ),
            );
            ui.painter()
                .with_clip_rect(s_clip.intersect(clip))
                .galley(Pos2::new(budget_rect.left(), bot_y), sg, pal.ink_faint);

            let link_resp = ui
                .interact(link_rect, ui.id().with("horizon_set_limit_link"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            painter.galley(
                Pos2::new(link_rect.left(), bot_y),
                link_g,
                if link_resp.hovered() {
                    pal.ink
                } else {
                    pal.action
                },
            );
            if link_resp.clicked() {
                self.switch_tab(ActiveTab::Settings);
            }
        }
    }

    // =========================================================================
    // COLUMN 3: Live Switcher (`Apps | Ports | Verlauf`) + Footer
    // =========================================================================
    fn render_horizon_col_right(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, inner: Rect) {
        let clip = inner.expand2(Vec2::new(2.0, 2.0));
        let footer_h = 20.0_f32;
        let footer_rect = Rect::from_min_size(
            Pos2::new(inner.left(), inner.bottom() - footer_h),
            Vec2::new(inner.width(), footer_h),
        );

        let list_top = if self.settings.sys_addon {
            let seg_rect =
                Rect::from_min_size(inner.min, Vec2::new(inner.width(), RIGHT_SEG_H));
            self.render_horizon_right_segment(ui, pal, seg_rect);
            seg_rect.bottom() + 10.0
        } else {
            inner.top()
        };
        let list_rect = Rect::from_min_max(
            Pos2::new(inner.left(), list_top),
            Pos2::new(inner.right(), (footer_rect.top() - 8.0).max(list_top + 40.0)),
        );

        if self.settings.sys_addon {
            match self.horizon_right_tab {
                HorizonRightTab::Apps => self.render_horizon_right_apps(ui, pal, list_rect, clip),
                HorizonRightTab::Ports => self.render_horizon_right_ports(ui, pal, list_rect, clip),
                HorizonRightTab::History => {
                    self.render_horizon_right_history(ui, pal, list_rect, clip, false);
                }
            }
        } else {
            self.render_horizon_right_history(ui, pal, list_rect, clip, true);
        }

        self.render_horizon_right_footer(ui, pal, footer_rect, clip);
    }

    fn render_horizon_right_segment(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
    ) {
        let painter = ui.painter();
        painter.rect_filled(rect, Rounding::same(RADIUS_PILL), pal.input_ground);

        let opts = [
            (HorizonRightTab::Apps, "Apps"),
            (HorizonRightTab::Ports, "Ports"),
            (HorizonRightTab::History, t("Verlauf", "History")),
        ];
        let inset = 2.0_f32;
        let inner = rect.shrink(inset);
        let gap = 2.0_f32;
        let avail = (inner.width() - gap * 2.0).max(24.0);

        // Dynamically measure DE/EN widths so every label stays legible on narrow screens.
        let min_ws: Vec<f32> = opts
            .iter()
            .map(|&(_, lbl)| {
                painter
                    .layout_no_wrap(lbl.to_string(), font_semi(TYPE_XS), pal.ink)
                    .size()
                    .x
                    + 12.0
            })
            .collect();
        let sum_min: f32 = min_ws.iter().sum();
        let seg_ws: Vec<f32> = if sum_min >= avail {
            let scale = (avail / sum_min).clamp(0.4, 1.0);
            min_ws.iter().map(|&w| w * scale).collect()
        } else {
            let extra = (avail - sum_min) / opts.len() as f32;
            min_ws.iter().map(|&w| w + extra).collect()
        };

        let mut x = inner.left();
        for (i, ((tab, lbl), sw)) in opts.into_iter().zip(seg_ws).enumerate() {
            let seg = Rect::from_min_size(Pos2::new(x, inner.top()), Vec2::new(sw, inner.height()));
            let resp = ui
                .interact(seg, ui.id().with(("horizon_right_seg", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let active = self.horizon_right_tab == tab;
            if active {
                ui.painter()
                    .rect_filled(seg, Rounding::same(RADIUS_PILL), pal.card);
                if pal.is_light {
                    ui.painter().rect_stroke(
                        seg,
                        Rounding::same(RADIUS_PILL),
                        Stroke::new(1.0_f32, pal.rule),
                    );
                }
            } else if resp.hovered() {
                ui.painter().rect_filled(
                    seg,
                    Rounding::same(RADIUS_PILL),
                    pal.hover.gamma_multiply(0.7),
                );
            }
            let fg = if active || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let font = if active {
                font_semi(TYPE_XS)
            } else {
                font_ui(TYPE_XS)
            };
            let g = ui.painter().layout_no_wrap(lbl.to_string(), font, fg);
            ui.painter()
                .with_clip_rect(seg.shrink2(Vec2::new(3.0, 0.0)))
                .galley(seg.center() - g.size() * 0.5, g, fg);
            if resp.clicked() {
                self.horizon_right_tab = tab;
            }
            x += sw + gap;
        }
    }

    fn render_horizon_right_apps(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        clip: Rect,
    ) {
        let items = collect_top_consumers(self, 4);
        if items.is_empty() {
            let g = ui.painter().layout_no_wrap(
                t("Keine aktiven Prozesse", "No active processes").to_string(),
                font_ui(TYPE_SM),
                pal.ink_faint,
            );
            ui.painter()
                .with_clip_rect(clip)
                .galley(rect.center() - g.size() * 0.5, g, pal.ink_faint);
            return;
        }

        let colors = [pal.cat_cpu, pal.cat_ram, pal.cat_gpu, pal.cat_disk];
        let row_h = 34.0_f32;
        let row_gap = 6.0_f32;
        let total_h = items.len() as f32 * row_h + items.len().saturating_sub(1) as f32 * row_gap;
        let start_y = rect.top() + ((rect.height() - total_h) * 0.35).max(0.0);

        for (i, item) in items.iter().enumerate() {
            let y = start_y + (i as f32) * (row_h + row_gap);
            if y + 18.0 > rect.bottom() {
                break;
            }
            let r = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), row_h));
            let resp = ui
                .interact(r, ui.id().with(("horizon_app_row", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(&item.tooltip);
            if resp.hovered() {
                ui.painter().rect_filled(
                    r.expand2(Vec2::new(4.0, 1.0)),
                    Rounding::same(RADIUS_CONTROL),
                    pal.hover.gamma_multiply(0.65),
                );
            }

            let vg = ui
                .painter()
                .layout_no_wrap(item.value_label.clone(), font_semi(TYPE_SM), pal.ink);
            let vw = vg.size().x;
            let text_y = r.top() + 3.0;
            let vh = vg.size().y;
            ui.painter()
                .with_clip_rect(clip)
                .galley(Pos2::new(r.right() - vw, text_y), vg, pal.ink);

            let name_txt = if item.count > 1 {
                format!("{} ({})", item.name, item.count)
            } else {
                item.name.clone()
            };
            let ng = ui.painter().layout_no_wrap(name_txt, font_semi(TYPE_SM), pal.ink);
            let name_clip = Rect::from_min_max(
                Pos2::new(r.left(), text_y - 1.0),
                Pos2::new((r.right() - vw - 6.0).max(r.left() + 12.0), text_y + vh + 2.0),
            );
            ui.painter()
                .with_clip_rect(name_clip.intersect(clip))
                .galley(Pos2::new(r.left(), text_y), ng, pal.ink);

            let bar_rect = Rect::from_min_size(
                Pos2::new(r.left(), (r.bottom() - 8.0).max(text_y + vh + 3.0)),
                Vec2::new(r.width(), 3.0),
            );
            draw_hover_row_bar(
                &ui.painter().with_clip_rect(clip),
                bar_rect,
                item.share,
                colors[i % colors.len()],
                pal,
            );

            if resp.clicked() {
                self.scroll_system_top = true;
                self.switch_tab(ActiveTab::System);
            }
        }
    }

    fn render_horizon_right_ports(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        clip: Rect,
    ) {
        let mut ports: Vec<UnifiedPortItem> = self.collect_unified_ports();
        if ports.is_empty() {
            let txt = t("Keine offenen Ports \u{00b7} Pr\u{00fc}fen \u{2192}", "No open ports \u{00b7} Check \u{2192}");
            let g = ui
                .painter()
                .layout_no_wrap(txt.to_string(), font_ui(TYPE_SM), Color32::PLACEHOLDER);
            let hit = Rect::from_center_size(rect.center(), Vec2::new(g.size().x + 12.0, 26.0));
            let resp = ui
                .interact(hit, ui.id().with("horizon_ports_empty"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().with_clip_rect(clip).galley(
                rect.center() - g.size() * 0.5,
                g,
                if resp.hovered() { pal.action } else { pal.ink_muted },
            );
            if resp.clicked() {
                self.switch_tab(ActiveTab::System);
            }
            return;
        }

        // Web UIs first, then databases, then deterministic ascending port order.
        ports.sort_by(|a, b| {
            b.is_web
                .cmp(&a.is_web)
                .then_with(|| b.is_db.cmp(&a.is_db))
                .then_with(|| a.port.cmp(&b.port))
                .then_with(|| a.title.cmp(&b.title))
        });
        let total = ports.len();
        let shown = total.min(4);
        let row_h = 31.0_f32;
        let more_h = if total > 4 { 20.0 } else { 0.0 };
        let start_y = rect.top() + ((rect.height() - (shown as f32 * row_h + more_h)) * 0.25).max(0.0);

        for (i, item) in ports.iter().take(shown).enumerate() {
            let y = start_y + (i as f32) * row_h;
            let r = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), row_h));
            let resp = ui
                .interact(r, ui.id().with(("horizon_port_row", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let lan_tag = if item.is_lan { " \u{00b7} LAN" } else { "" };
            resp.clone().on_hover_text(format!(
                "{} ({}) \u{00b7} {} \u{00b7} PID {}{}",
                item.title, item.proc_name, item.host_port, item.pid, lan_tag
            ));

            if resp.hovered() {
                ui.painter().rect_filled(
                    r.shrink2(Vec2::new(0.0, 2.0)),
                    Rounding::same(RADIUS_CONTROL),
                    pal.hover.gamma_multiply(0.65),
                );
            }

            let is_openable = item.is_web && item.web_url.is_some();
            let port_txt = if is_openable {
                format!(":{} \u{2197}", item.port)
            } else {
                format!(":{}", item.port)
            };
            let port_col = if is_openable {
                pal.action
            } else {
                pal.ink_muted
            };
            let pg = ui
                .painter()
                .layout_no_wrap(port_txt, font_mono(TYPE_XS), port_col);
            let pw = pg.size().x;
            let cy = r.center().y;
            ui.painter()
                .with_clip_rect(clip)
                .galley(Pos2::new(r.right() - pw, cy - pg.size().y * 0.5), pg, port_col);

            let tg = ui
                .painter()
                .layout_no_wrap(item.title.clone(), font_semi(TYPE_SM), pal.ink);
            let t_clip = Rect::from_min_max(
                Pos2::new(r.left() + 2.0, r.top()),
                Pos2::new((r.right() - pw - 8.0).max(r.left() + 14.0), r.bottom()),
            );
            ui.painter()
                .with_clip_rect(t_clip.intersect(clip))
                .galley(Pos2::new(r.left() + 2.0, cy - tg.size().y * 0.5), tg, pal.ink);

            ui.painter().line_segment(
                [Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())],
                Stroke::new(1.0_f32, pal.rule),
            );

            if resp.clicked() {
                if let Some(url) = item.web_url.as_deref().filter(|_| item.is_web) {
                    open_safe_url(url);
                } else {
                    self.switch_tab(ActiveTab::System);
                }
            }
        }

        if total > 4 {
            let more_y = start_y + shown as f32 * row_h + 4.0;
            if more_y + 14.0 <= rect.bottom() + 2.0 {
                let txt = tr!(
                    "+{} weitere \u{2192} System",
                    "+{} more \u{2192} System",
                    total - 4
                );
                let g = ui
                    .painter()
                    .layout_no_wrap(txt, font_ui(TYPE_XS), Color32::PLACEHOLDER);
                let hit = Rect::from_min_size(
                    Pos2::new(rect.left(), more_y),
                    Vec2::new(g.size().x + 6.0, 16.0),
                );
                let resp = ui
                    .interact(hit, ui.id().with("horizon_ports_more"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                ui.painter().with_clip_rect(clip).galley(
                    Pos2::new(rect.left(), more_y),
                    g,
                    if resp.hovered() {
                        pal.action
                    } else {
                        pal.ink_muted
                    },
                );
                if resp.clicked() {
                    self.switch_tab(ActiveTab::System);
                }
            }
        }
    }

    fn render_horizon_right_history(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        clip: Rect,
        show_sys_opt_in: bool,
    ) {
        let (today_ct, month_ct, proj_ct) = self.horizon_month_costs();
        let rows = [
            (t("Heute", "Today"), fmt_euro(today_ct), pal.ink),
            (t("Monat bisher", "Month to date"), fmt_euro(month_ct), pal.ink),
            (t("Prognose", "Projection"), fmt_euro(proj_ct), pal.action),
        ];
        let row_h = 26.0_f32;
        let mut y = rect.top() + if show_sys_opt_in { 6.0 } else { 10.0 };

        let painter = ui.painter().with_clip_rect(clip);
        for (i, (label, val, val_col)) in rows.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(rect.left(), y), Vec2::new(rect.width(), row_h));
            let cy = r.center().y;
            let lg = painter.layout_no_wrap((*label).to_string(), font_ui(TYPE_SM), pal.ink_muted);
            let vg = painter.layout_no_wrap(val.clone(), font_semi(TYPE_SM), *val_col);
            painter.galley(Pos2::new(r.left(), cy - lg.size().y * 0.5), lg, pal.ink_muted);
            painter.galley(Pos2::new(r.right() - vg.size().x, cy - vg.size().y * 0.5), vg, *val_col);
            if i + 1 < rows.len() {
                painter.line_segment(
                    [Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())],
                    Stroke::new(1.0_f32, pal.rule),
                );
            }
            y += row_h;
        }

        // Budget status summary line
        y += 8.0;
        let (status_line, status_col) = if let Some(b) = self.monthly_budget_snapshot() {
            let spent = finite_nonneg(b.spent_ct);
            let limit = finite_nonneg(b.budget_ct).max(1.0);
            let proj = finite_nonneg(b.projection_ct);
            let pct = if b.share.is_finite() {
                (b.share.max(0.0) * 100.0).round()
            } else {
                0.0
            };
            if spent > limit {
                (
                    tr!(
                        "\u{00dc}ber Budget ({:.0} % von {})",
                        "Over budget ({:.0}% of {})",
                        pct,
                        fmt_budget_limit(limit)
                    ),
                    pal.danger,
                )
            } else if proj > limit {
                (
                    tr!(
                        "Prognose \u{00fc}ber {} ({:.0} %)",
                        "Est. over {} ({:.0}%)",
                        fmt_budget_limit(limit),
                        pct
                    ),
                    pal.danger,
                )
            } else if proj >= limit * 0.85 || spent >= limit * 0.85 {
                (
                    tr!(
                        "Knapp im Budget ({:.0} % von {})",
                        "Tight budget ({:.0}% of {})",
                        pct,
                        fmt_budget_limit(limit)
                    ),
                    pal.warn,
                )
            } else {
                (
                    tr!(
                        "Im Budget ({:.0} % von {})",
                        "In budget ({:.0}% of {})",
                        pct,
                        fmt_budget_limit(limit)
                    ),
                    pal.ink_faint,
                )
            }
        } else {
            (
                t("Kein Monatslimit aktiv", "No monthly limit set").to_string(),
                pal.ink_faint,
            )
        };
        let sg = painter.layout_no_wrap(status_line, font_ui(TYPE_XS), status_col);
        let sh = sg.size().y;
        painter.galley(Pos2::new(rect.left(), y), sg, status_col);
        y += sh + 10.0;

        // Primary link: `Alle Sitzungen & CSV →`
        let all_lbl = t("Alle Sitzungen & CSV \u{2192}", "All sessions & CSV \u{2192}");
        let ag = painter.layout_no_wrap(all_lbl.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
        let a_rect = Rect::from_min_size(
            Pos2::new(rect.left(), y),
            Vec2::new(ag.size().x.min(rect.width()), 18.0),
        );
        let a_resp = ui
            .interact(a_rect, ui.id().with("horizon_hist_all_sessions"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        painter.galley(
            Pos2::new(a_rect.left(), a_rect.center().y - ag.size().y * 0.5),
            ag,
            if a_resp.hovered() {
                pal.ink
            } else {
                pal.action
            },
        );
        if a_resp.clicked() {
            self.switch_tab(ActiveTab::Sessions);
        }

        if show_sys_opt_in {
            y += 24.0;
            if y + 18.0 <= rect.bottom() + 2.0 {
                let opt_lbl = t(
                    "System-Add-on aktivieren \u{2192}",
                    "Enable system add-on \u{2192}",
                );
                let og =
                    painter.layout_no_wrap(opt_lbl.to_string(), font_ui(TYPE_XS), Color32::PLACEHOLDER);
                let o_rect = Rect::from_min_size(
                    Pos2::new(rect.left(), y),
                    Vec2::new(og.size().x.min(rect.width()), 18.0),
                );
                let o_resp = ui
                    .interact(o_rect, ui.id().with("horizon_hist_enable_sys"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                painter.galley(
                    Pos2::new(o_rect.left(), o_rect.center().y - og.size().y * 0.5),
                    og,
                    if o_resp.hovered() {
                        pal.action
                    } else {
                        pal.ink_muted
                    },
                );
                if o_resp.clicked() {
                    self.switch_tab(ActiveTab::Settings);
                }
            }
        }
    }

    fn render_horizon_right_footer(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        clip: Rect,
    ) {
        let cy = rect.center().y;
        let painter = ui.painter().with_clip_rect(clip);

        if self.settings.sys_addon {
            let (dn, du) = fmt_rate_brief(self.sys_view.down);
            let (un, uu) = fmt_rate_brief(self.sys_view.up);
            let net_txt = format!("\u{2193} {dn} {du} \u{00b7} \u{2191} {un} {uu}");
            let ng = painter.layout_no_wrap(net_txt, font_ui(TYPE_XS), Color32::PLACEHOLDER);
            let n_rect = Rect::from_min_size(
                Pos2::new(rect.left(), rect.top()),
                Vec2::new(ng.size().x.min(rect.width() * 0.62), rect.height()),
            );
            let n_resp = ui
                .interact(n_rect, ui.id().with("horizon_footer_net"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(t("Netzwerk-Tab \u{00f6}ffnen", "Open Network tab"));
            ui.painter()
                .with_clip_rect(n_rect.intersect(clip))
                .galley(
                    Pos2::new(n_rect.left(), cy - ng.size().y * 0.5),
                    ng,
                    if n_resp.hovered() {
                        pal.ink
                    } else {
                        pal.ink_faint
                    },
                );
            if n_resp.clicked() {
                self.switch_tab(ActiveTab::Net);
            }

            let oauth_txt = t("OAuth-sicher", "OAuth-safe");
            let og = painter.layout_no_wrap(oauth_txt.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
            let o_rect = Rect::from_min_size(
                Pos2::new(rect.right() - og.size().x, rect.top()),
                Vec2::new(og.size().x, rect.height()),
            );
            let o_resp = ui
                .interact(o_rect, ui.id().with("horizon_footer_oauth"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(t(
                    "Passive Port-Abfrage ohne HTTP-Probes auf der \u{00dc}bersicht",
                    "Passive port listing without HTTP probing on overview",
                ));
            painter.galley(
                Pos2::new(o_rect.left(), cy - og.size().y * 0.5),
                og,
                if o_resp.hovered() {
                    pal.ink
                } else {
                    pal.ok
                },
            );
            if o_resp.clicked() {
                self.switch_tab(ActiveTab::System);
            }
        } else {
            let unit = if i18n::is_usd() { "\u{00a2}/kWh" } else { "ct/kWh" };
            let tariff_txt = tr!(
                "Tarif {} {}",
                "Rate {} {}",
                format_de_price(finite_nonneg(self.settings.price_ct)),
                unit
            );
            let cfg_txt = t("Einstellungen \u{2192}", "Settings \u{2192}");
            let cg = painter.layout_no_wrap(cfg_txt.to_string(), font_semi(TYPE_XS), Color32::PLACEHOLDER);
            let c_rect = Rect::from_min_size(
                Pos2::new(rect.right() - cg.size().x, rect.top()),
                Vec2::new(cg.size().x, rect.height()),
            );
            let tg = painter.layout_no_wrap(tariff_txt, font_ui(TYPE_XS), pal.ink_faint);
            let t_clip = Rect::from_min_max(
                Pos2::new(rect.left(), rect.top()),
                Pos2::new((c_rect.left() - 6.0).max(rect.left() + 16.0), rect.bottom()),
            );
            ui.painter()
                .with_clip_rect(t_clip.intersect(clip))
                .galley(Pos2::new(rect.left(), cy - tg.size().y * 0.5), tg, pal.ink_faint);

            let c_resp = ui
                .interact(c_rect, ui.id().with("horizon_footer_settings"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            painter.galley(
                Pos2::new(c_rect.left(), cy - cg.size().y * 0.5),
                cg,
                if c_resp.hovered() {
                    pal.action
                } else {
                    pal.ink_muted
                },
            );
            if c_resp.clicked() {
                self.switch_tab(ActiveTab::Settings);
            }
        }
    }

    fn horizon_month_costs(&self) -> (f64, f64, f64) {
        let today = daybook::today();
        let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
        let today_ct = finite_nonneg(mgr.days.total(today, today).cost);
        let month_ct = finite_nonneg(mgr.days.total(month_start(today), today).cost);
        let proj_ct = finite_nonneg(daybook::month_projection(&mgr.days, today));
        (today_ct, month_ct, proj_ct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::flyout::make_test_app;

    fn render_horizon_frame(
        app: &mut StromWidgetApp,
        w: f32,
        h: f32,
        skin: &str,
    ) -> (f32, f32, usize) {
        app.settings.theme = skin.to_string();
        app.applied_theme_id = skin.to_string();
        let pal = ThemePalette::for_id(skin);
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        let mut content_bottom = 0.0_f32;
        let mut content_right = 0.0_f32;
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none().fill(pal.ground))
                    .show(ctx, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        app.render_expanded_flyout(ui, ctx, &pal);
                        content_bottom = ui.min_rect().bottom();
                        content_right = ui.min_rect().right();
                    });
            },
        );
        (content_bottom, content_right, out.shapes.len())
    }

    #[test]
    fn horizon_zero_scroll_804x316_all_tabs_locales_and_alerts() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        let (mut app, dir) = make_test_app("horizon-zero-scroll");

        for en in [false, true] {
            i18n::set_en(en);
            for skin in ["horizon", "horizon_light"] {
                for tab in [
                    HorizonRightTab::Apps,
                    HorizonRightTab::Ports,
                    HorizonRightTab::History,
                ] {
                    app.horizon_right_tab = tab;
                    app.high_watt_alert_active = false;
                    app.reading.battery.on_battery = false;
                    app.active_tab = ActiveTab::Live;
                    let (bot, right, shapes) = render_horizon_frame(&mut app, 804.0, 316.0, skin);
                    assert!(shapes > 0, "expected shapes for {skin}/{tab:?}/en={en}");
                    assert!(
                        bot <= 316.0 + 0.5,
                        "Horizon overflowed vertically: {bot:.1} > 316.0 (skin={skin}, tab={tab:?}, en={en})"
                    );
                    assert!(
                        right <= 804.0 + 0.5,
                        "Horizon overflowed horizontally: {right:.1} > 804.0 (skin={skin}, tab={tab:?}, en={en})"
                    );

                    // Active high-watt alert + battery status simultaneously
                    app.high_watt_alert_active = true;
                    app.settings.high_watt_alert_w = 120.0;
                    app.reading.battery.present = true;
                    app.reading.battery.on_battery = true;
                    app.reading.battery.percent = Some(18);
                    let (bot_a, right_a, _) = render_horizon_frame(&mut app, 804.0, 316.0, skin);
                    assert!(
                        bot_a <= 316.0 + 0.5,
                        "Horizon alert+battery overflowed vertically: {bot_a:.1} > 316.0 (skin={skin}, tab={tab:?}, en={en})"
                    );
                    assert!(
                        right_a <= 804.0 + 0.5,
                        "Horizon alert+battery overflowed horizontally: {right_a:.1} > 804.0"
                    );
                }
            }
        }

        i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn horizon_narrow_clamped_666x316_no_overflow_or_panic() {
        let _lock = i18n::test_locale_lock();
        let prev_en = i18n::is_en();
        let (mut app, dir) = make_test_app("horizon-narrow");

        let (l, m, r) = panorama_column_widths(666.0);
        assert!(
            l + m + r + 2.0 <= 666.5,
            "proportional widths exceeded 666: l={l}, m={m}, r={r}"
        );

        for en in [false, true] {
            i18n::set_en(en);
            for tab in [
                HorizonRightTab::Apps,
                HorizonRightTab::Ports,
                HorizonRightTab::History,
            ] {
                app.horizon_right_tab = tab;
                app.active_tab = ActiveTab::Live;
                app.selected_energy_part = Some(EnergyPart::Cpu);
                app.reading.watts = 9999.0;
                let (bot, right, shapes) = render_horizon_frame(&mut app, 666.0, 316.0, "horizon");
                assert!(shapes > 0);
                assert!(bot <= 316.0 + 0.5, "narrow bot={bot:.1}");
                assert!(right <= 666.0 + 0.5, "narrow right={right:.1}");
            }
        }

        i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn horizon_edge_cases_no_sys_addon_no_budget_empty_128_ports_nan_9999w() {
        let (mut app, dir) = make_test_app("horizon-edges");

        // 1. sys_addon = false, monthly_budget = 0.0, NaN watts, selected CPU
        app.settings.sys_addon = false;
        app.settings.monthly_budget = 0.0;
        app.reading.watts = f64::NAN;
        app.selected_energy_part = Some(EnergyPart::Cpu);
        app.active_tab = ActiveTab::Live;
        let (bot, right, shapes) = render_horizon_frame(&mut app, 804.0, 316.0, "horizon");
        assert!(shapes > 0 && bot <= 316.5 && right <= 804.5);

        // 2. 0 ports, 0 spikes, 0 processes, 0 live samples
        app.settings.sys_addon = true;
        app.horizon_right_tab = HorizonRightTab::Ports;
        app.sys_view.all_ports = std::sync::Arc::new(Vec::new());
        app.sys_view.web = std::sync::Arc::new(Vec::new());
        app.sys_view.top = std::sync::Arc::new(Vec::new());
        app.reading.top_moment.clear();
        {
            let mut mgr = app.session_mgr.lock().unwrap();
            mgr.live.clear();
            mgr.s.spikes.clear();
        }
        let (bot_e, right_e, _) = render_horizon_frame(&mut app, 804.0, 316.0, "horizon_light");
        assert!(bot_e <= 316.5 && right_e <= 804.5);
        app.horizon_right_tab = HorizonRightTab::Apps;
        let (bot_a, right_a, _) = render_horizon_frame(&mut app, 804.0, 316.0, "horizon");
        assert!(bot_a <= 316.5 && right_a <= 804.5);

        // 3. 128 ports & 9999 W extreme reading
        app.reading.watts = 9999.0;
        app.horizon_right_tab = HorizonRightTab::Ports;
        app.sys_view.all_ports = std::sync::Arc::new(
            (0..128)
                .map(|i| crate::sensors::ListeningPortEntry {
                    port: 3000 + i as u16,
                    addr: "127.0.0.1".into(),
                    pid: 1000 + i as u32,
                    name: format!("service-{i}"),
                    is_web: i % 5 == 0,
                    web_url: (i % 5 == 0).then(|| format!("http://127.0.0.1:{}", 3000 + i)),
                    web_title: (i % 5 == 0).then(|| format!("Web Service {i}")),
                })
                .collect(),
        );
        let (bot_p, right_p, _) = render_horizon_frame(&mut app, 804.0, 316.0, "horizon");
        assert!(bot_p <= 316.5 && right_p <= 804.5);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
