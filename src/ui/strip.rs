//! Three distinct Nativ+ collapsed taskbar strips (plus desktop corner fallback):
//! 1. `Instrument` & `Label`: Blitz-Monolith mark, bold tabular watts (EU A-G tinted in `Label`,
//!    coral-red on alert), crisp divider, stacked session cost/time, optional stacked CPU & RAM
//!    mini-bars when `strip_sys` is on, and vector chevron.
//! 2. `Rail` (Silent Minimal Capsule): 3 px semantic status edge (green/amber/red), live watts,
//!    crisp divider, running `ct/h`, compact chevron. Zero noise.
//! 3. `Cockpit` (Ultrawide Instrument Pill): Blitz-Monolith mark + live 54x22 filled mini-sparkline
//!    from the last ~24 samples, live watts, divider, stacked `ct/h` & session cost, divider,
//!    stacked `down` rate & `CPU %`, chevron.

use crate::format::{fmt_dur, fmt_euro, fmt_money_ct, fmt_rate, fmt_rate_short};
use crate::i18n::t;
use crate::theme::{
    draw_battery_icon, draw_brand_mark, draw_chevron_icon, draw_net_arrow, draw_top_sheen,
    number_color, pct_color, skin_layout, SkinLayout, ThemePalette, TYPE_LG, TYPE_MD, TYPE_SM,
    TYPE_XL, TYPE_XS,
};
use crate::{taskbar, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Pos2, Rect, RichText, Rounding, Sense, Shape, Stroke, Vec2,
};

/// Draws a sleek filled SVG-style mini-sparkline inside `rect` from up to the last 24 watt samples.
pub(crate) fn draw_mini_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    samples: &[f64],
    stroke_col: Color32,
    is_light: bool,
) {
    if !rect.width().is_finite() || !rect.height().is_finite() || rect.width() < 8.0 || rect.height() < 6.0 {
        return;
    }
    let clean: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|w| w.is_finite() && *w >= 0.0)
        .collect();
    if clean.len() < 2 {
        let mid_y = rect.center().y;
        painter.line_segment(
            [Pos2::new(rect.left() + 1.0, mid_y), Pos2::new(rect.right() - 1.0, mid_y)],
            Stroke::new(1.4_f32, stroke_col.gamma_multiply(0.55)),
        );
        return;
    }

    let min_w = clean.iter().copied().fold(f64::INFINITY, f64::min);
    let max_w = clean.iter().copied().fold(0.0_f64, f64::max);
    let lo = (min_w * 0.85).max(0.0);
    let hi = max_w.max(lo + 10.0);
    let span = (hi - lo).max(1.0);

    let pad_x = 1.0;
    let pad_top = 3.0;
    let pad_bot = 2.0;
    let inner_w = (rect.width() - pad_x * 2.0).max(2.0);
    let inner_h = (rect.height() - pad_top - pad_bot).max(2.0);
    let base_y = rect.bottom() - pad_bot;
    let denom = (clean.len() - 1).max(1) as f32;

    let pts: Vec<Pos2> = clean
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + pad_x + (i as f32 / denom) * inner_w;
            let frac = ((v - lo) / span).clamp(0.0, 1.0) as f32;
            let y = base_y - frac * inner_h;
            Pos2::new(x, y)
        })
        .collect();

    // Smooth vertical alpha gradient under the curve.
    let top_fill = stroke_col.gamma_multiply(if is_light { 0.24 } else { 0.34 });
    let bot_fill = Color32::TRANSPARENT;
    let mut mesh = egui::epaint::Mesh::default();
    for pair in pts.windows(2) {
        let i0 = mesh.vertices.len() as u32;
        mesh.colored_vertex(pair[0], top_fill);
        mesh.colored_vertex(pair[1], top_fill);
        mesh.colored_vertex(Pos2::new(pair[1].x, rect.bottom() - 1.0), bot_fill);
        mesh.colored_vertex(Pos2::new(pair[0].x, rect.bottom() - 1.0), bot_fill);
        mesh.add_triangle(i0, i0 + 1, i0 + 2);
        mesh.add_triangle(i0, i0 + 2, i0 + 3);
    }
    painter.add(Shape::Mesh(mesh));
    painter.add(Shape::line(pts, Stroke::new(1.55_f32, stroke_col)));
}

/// Draws a rounded horizontal mini-bar (`4.5 px` tall) used for CPU/RAM inside the Instrument/Label strip.
fn draw_strip_mini_bar(
    painter: &egui::Painter,
    rect: Rect,
    frac: f32,
    fill_col: Color32,
    track_col: Color32,
) {
    let r = (rect.height() * 0.5).min(2.2);
    painter.rect_filled(rect, Rounding::same(r), track_col);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.01 {
        let w = (rect.width() * f).max(3.0).min(rect.width());
        painter.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(w, rect.height())),
            Rounding::same(r),
            fill_col,
        );
    }
}

impl StromWidgetApp {
    // =========================================================================
    // COMPACT STRIP (3 Distinct Nativ+ Taskbar Variants + Corner Mode)
    // =========================================================================
    pub(crate) fn render_compact_strip(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let avail = ui.available_rect_before_wrap();
        let in_taskbar = self.settings.placement == "taskbar";
        let layout = skin_layout(&self.settings.theme);
        let show_sys = self.settings.strip_shows_sys();
        let sys_h = if show_sys && !in_taskbar && layout != SkinLayout::Rail {
            16.0
        } else {
            0.0
        };

        let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
        let on_battery = self.reading.battery.on_battery;
        let low_battery = on_battery && self.reading.battery.percent.is_some_and(|p| p <= 20);

        // Subtle 1px top highlight sheen along the upper inner edge of the capsule.
        let radius = if in_taskbar { 8.0 } else { 10.0 };
        draw_top_sheen(ui.painter(), avail, radius, pal.top_sheen);
        if alert {
            ui.painter().rect_stroke(
                avail.shrink(0.5),
                Rounding::same(radius),
                Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.58)),
            );
        }

        let content_top = avail.top() + 1.0;
        let content_bot = avail.bottom() - sys_h - 1.0;
        let cy = (content_top + content_bot) * 0.5;
        let row1_y = cy - 6.0;
        let row2_y = cy + 6.0;

        let chevron_col_w = 18.0;
        let content_right = (avail.right() - chevron_col_w - 2.0).max(avail.left() + 20.0);
        let content_clip = Rect::from_min_max(
            Pos2::new(avail.left() + 2.0, content_top),
            Pos2::new(content_right, content_bot),
        );
        let painter = ui.painter().with_clip_rect(content_clip);

        let watts = self.reading.watts;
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

        let (sess_cost, sess_dur, unseen_spikes, spark_samples) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let samples = if layout == SkinLayout::Cockpit {
                let skip = mgr.live.len().saturating_sub(24);
                mgr.live.iter().skip(skip).map(|s| s.w).collect::<Vec<f64>>()
            } else {
                Vec::new()
            };
            (mgr.s.cost, mgr.dur_s(), mgr.unseen(), samples)
        };

        match layout {
            SkinLayout::Rail => {
                // -------------------------------------------------------------
                // VARIANT 2: SILENT MINIMAL CAPSULE
                // [3px semantic bar] 175 W | 6.1 ct/h [chevron]
                // -------------------------------------------------------------
                let mut x = avail.left() + 11.0;
                let edge_col = if alert || low_battery {
                    pal.danger
                } else if on_battery || unseen_spikes > 0 {
                    pal.warn
                } else {
                    pal.ok
                };
                let edge_rect = Rect::from_min_size(
                    Pos2::new(x, cy - 10.0),
                    Vec2::new(3.0, 20.0),
                );
                painter.rect_filled(edge_rect, Rounding::same(1.5), edge_col);
                x += 3.0 + 9.0;

                // Tabular live watts
                let w_galley = painter.layout_no_wrap(watt_str, FontId::monospace(TYPE_XL), num_col);
                let w_w = w_galley.size().x;
                painter.galley(Pos2::new(x, cy - w_galley.size().y * 0.5), w_galley, num_col);
                x += w_w + 2.0;

                let u_galley =
                    painter.layout_no_wrap("W".to_string(), FontId::proportional(TYPE_SM), pal.ink_muted);
                let u_w = u_galley.size().x;
                painter.galley(
                    Pos2::new(x, cy - u_galley.size().y * 0.5 + 1.5),
                    u_galley,
                    pal.ink_muted,
                );
                x += u_w + 8.0;

                // Crisp 1px divider
                painter.line_segment(
                    [Pos2::new(x, cy - 10.0), Pos2::new(x, cy + 10.0)],
                    Stroke::new(1.0_f32, pal.rule_strong),
                );
                x += 8.0;

                // Running cost per hour: bold value + muted unit ("6.1 ct/h")
                let money = fmt_money_ct(ct_per_h);
                let (num_part, unit_part) = match money.rsplit_once(' ') {
                    Some((n, u)) => (n.to_string(), format!(" {}/h", u)),
                    None => (money, "/h".to_string()),
                };
                let n_galley =
                    painter.layout_no_wrap(num_part, FontId::monospace(TYPE_MD), pal.ink);
                let n_w = n_galley.size().x;
                painter.galley(Pos2::new(x, cy - n_galley.size().y * 0.5), n_galley, pal.ink);
                x += n_w;

                let ct_u = painter.layout_no_wrap(
                    unit_part,
                    FontId::monospace(TYPE_SM),
                    pal.ink_muted,
                );
                painter.galley(Pos2::new(x, cy - ct_u.size().y * 0.5), ct_u, pal.ink_muted);
            }

            SkinLayout::Cockpit => {
                // -------------------------------------------------------------
                // VARIANT 3: ULTRAWIDE INSTRUMENT PILL WITH LIVE MINI-SPARKLINE
                // [18px mark] [54x22 sparkline] 175 W | 6.1 ct/h / 0.07 € | ↓ 1.4 MB/s / CPU 18% [chevron]
                // -------------------------------------------------------------
                let size_m = self.settings.size == "m";
                let mut x = avail.left() + if size_m { 10.0 } else { 8.0 };

                // 18px Blitz-Monolith brand mark
                draw_brand_mark(&painter, Pos2::new(x + 9.0, cy), 18.0, pal);
                x += 18.0 + if size_m { 8.0 } else { 6.0 };

                // Live 54x22 (or 46x22 in xs) filled area mini-sparkline
                let spark_w = if size_m { 54.0 } else { 44.0 };
                let spark_rect = Rect::from_min_size(
                    Pos2::new(x, cy - 11.0),
                    Vec2::new(spark_w, 22.0),
                );
                let spark_col = if alert {
                    pal.danger
                } else if on_battery {
                    pal.warn
                } else {
                    pal.action
                };
                draw_mini_sparkline(&painter, spark_rect, &spark_samples, spark_col, pal.is_light);
                x += spark_w + if size_m { 8.0 } else { 6.0 };

                // Live watts + W unit
                let w_font = if size_m { TYPE_XL } else { TYPE_LG };
                let w_galley = painter.layout_no_wrap(watt_str, FontId::monospace(w_font), num_col);
                let w_w = w_galley.size().x;
                painter.galley(Pos2::new(x, cy - w_galley.size().y * 0.5), w_galley, num_col);
                x += w_w + 1.5;

                let u_galley =
                    painter.layout_no_wrap("W".to_string(), FontId::proportional(TYPE_XS), pal.ink_muted);
                let u_w = u_galley.size().x;
                painter.galley(
                    Pos2::new(x, cy - u_galley.size().y * 0.5 + 1.5),
                    u_galley,
                    pal.ink_muted,
                );
                x += u_w + if size_m { 7.0 } else { 5.5 };

                // Divider 1
                painter.line_segment(
                    [Pos2::new(x, cy - 10.0), Pos2::new(x, cy + 10.0)],
                    Stroke::new(1.0_f32, pal.rule_strong),
                );
                x += if size_m { 7.0 } else { 5.5 };

                // Stacked running cost/h (top) and session total (bottom)
                let ct_txt = format!("{}/h", fmt_money_ct(ct_per_h));
                let ct_galley =
                    painter.layout_no_wrap(ct_txt, FontId::monospace(TYPE_XS), pal.ink);
                let cost_galley = painter.layout_no_wrap(
                    fmt_euro(sess_cost),
                    FontId::monospace(TYPE_XS),
                    pal.ink_muted,
                );
                let col_w = ct_galley.size().x.max(cost_galley.size().x);
                painter.galley(
                    Pos2::new(x, row1_y - ct_galley.size().y * 0.5),
                    ct_galley,
                    pal.ink,
                );
                painter.galley(
                    Pos2::new(x, row2_y - cost_galley.size().y * 0.5),
                    cost_galley,
                    pal.ink_muted,
                );
                x += col_w + if size_m { 7.0 } else { 5.5 };

                // Divider 2 + Right telemetry stack (Net down + CPU % if sys_addon, else duration + battery/status)
                if x + 36.0 < content_right {
                    painter.line_segment(
                        [Pos2::new(x, cy - 10.0), Pos2::new(x, cy + 10.0)],
                        Stroke::new(1.0_f32, pal.rule_strong),
                    );
                    x += if size_m { 7.0 } else { 5.5 };

                    if self.settings.sys_addon {
                        draw_net_arrow(&painter, Pos2::new(x + 2.5, row1_y), true, pal.net_down);
                        let down_g = painter.layout_no_wrap(
                            fmt_rate(self.sys_view.down),
                            FontId::monospace(TYPE_XS),
                            pal.net_down,
                        );
                        painter.galley(
                            Pos2::new(x + 7.5, row1_y - down_g.size().y * 0.5),
                            down_g,
                            pal.net_down,
                        );

                        let cpu_g = painter.layout_no_wrap(
                            format!("CPU {:.0} %", self.sys_view.cpu),
                            FontId::monospace(TYPE_XS),
                            pal.ink_muted,
                        );
                        painter.galley(
                            Pos2::new(x, row2_y - cpu_g.size().y * 0.5),
                            cpu_g,
                            pal.ink_muted,
                        );
                    } else {
                        let dur_g = painter.layout_no_wrap(
                            fmt_dur(sess_dur),
                            FontId::monospace(TYPE_XS),
                            pal.ink,
                        );
                        let cpu_g = painter.layout_no_wrap(
                            format!("CPU {:.0} %", self.reading.util),
                            FontId::monospace(TYPE_XS),
                            pal.ink_muted,
                        );
                        painter.galley(
                            Pos2::new(x, row1_y - dur_g.size().y * 0.5),
                            dur_g,
                            pal.ink,
                        );
                        painter.galley(
                            Pos2::new(x, row2_y - cpu_g.size().y * 0.5),
                            cpu_g,
                            pal.ink_muted,
                        );
                    }
                }
            }

            SkinLayout::Instrument | SkinLayout::Label => {
                // -------------------------------------------------------------
                // VARIANT 1: OBSIDIAN INSTRUMENT & EU ENERGY LABEL
                // [18px mark] [optional battery] 175 W | 0.07 € / 1:12 h | [CPU/RAM mini-bars] [chevron]
                // -------------------------------------------------------------
                let size_m = self.settings.size == "m";
                let mut x = avail.left() + if in_taskbar { 9.0 } else { 11.0 };

                // 18px Blitz-Monolith brand mark
                draw_brand_mark(&painter, Pos2::new(x + 9.0, cy), 18.0, pal);
                x += 18.0 + if size_m { 8.0 } else { 6.5 };

                // Optional compact battery badge on battery power
                if on_battery {
                    let bat_col = if low_battery { pal.danger } else { pal.warn };
                    let bat_rect =
                        Rect::from_min_size(Pos2::new(x, cy - 4.5), Vec2::new(13.0, 9.0));
                    draw_battery_icon(&painter, bat_rect, self.reading.battery.percent, bat_col);
                    x += 16.0;
                }

                // Live watts + W unit
                let w_font = if size_m || !in_taskbar { TYPE_XL } else { TYPE_LG };
                let w_galley = painter.layout_no_wrap(watt_str, FontId::monospace(w_font), num_col);
                let w_w = w_galley.size().x;
                painter.galley(Pos2::new(x, cy - w_galley.size().y * 0.5), w_galley, num_col);
                x += w_w + 2.0;

                let u_galley = painter.layout_no_wrap(
                    "W".to_string(),
                    FontId::proportional(if in_taskbar { TYPE_XS } else { TYPE_MD }),
                    pal.ink_muted,
                );
                let u_w = u_galley.size().x;
                painter.galley(
                    Pos2::new(x, cy - u_galley.size().y * 0.5 + 1.5),
                    u_galley,
                    pal.ink_muted,
                );
                x += u_w + if size_m { 8.0 } else { 6.5 };

                // Crisp 1px vertical hairline divider
                painter.line_segment(
                    [Pos2::new(x, cy - 10.0), Pos2::new(x, cy + 10.0)],
                    Stroke::new(1.0_f32, pal.rule_strong),
                );
                x += if size_m { 8.0 } else { 6.5 };

                // Stacked session cost (top) & running duration (bottom)
                let cost_galley = painter.layout_no_wrap(
                    fmt_euro(sess_cost),
                    FontId::monospace(if in_taskbar { TYPE_SM } else { TYPE_MD }),
                    pal.ink,
                );
                let dur_galley = painter.layout_no_wrap(
                    fmt_dur(sess_dur),
                    FontId::monospace(TYPE_XS),
                    pal.ink_muted,
                );
                let col_w = cost_galley.size().x.max(dur_galley.size().x);
                painter.galley(
                    Pos2::new(x, row1_y - cost_galley.size().y * 0.5),
                    cost_galley,
                    pal.ink,
                );
                painter.galley(
                    Pos2::new(x, row2_y - dur_galley.size().y * 0.5),
                    dur_galley,
                    pal.ink_muted,
                );
                x += col_w + if size_m { 8.0 } else { 6.5 };

                // Optional 2 stacked horizontal mini-bars for CPU (cat_cpu) & RAM (cat_gpu)
                // cleanly replacing noisy multi-line text clutter in taskbar mode!
                if in_taskbar && show_sys && x + 36.0 < content_right {
                    painter.line_segment(
                        [Pos2::new(x, cy - 10.0), Pos2::new(x, cy + 10.0)],
                        Stroke::new(1.0_f32, pal.rule_strong),
                    );
                    x += if size_m { 8.0 } else { 6.5 };

                    let avail_bar_w = (content_right - x - 4.0).clamp(32.0, if size_m { 62.0 } else { 48.0 });
                    let bar_h = 4.5;
                    let bar_gap = 4.5;
                    let top_bar_y = cy - bar_h - bar_gap * 0.5;
                    let bot_bar_y = cy + bar_gap * 0.5;
                    let track_col = if pal.is_light { pal.hover } else { pal.input_ground };

                    draw_strip_mini_bar(
                        &painter,
                        Rect::from_min_size(Pos2::new(x, top_bar_y), Vec2::new(avail_bar_w, bar_h)),
                        (self.sys_view.cpu / 100.0) as f32,
                        pal.cat_cpu,
                        track_col,
                    );
                    draw_strip_mini_bar(
                        &painter,
                        Rect::from_min_size(Pos2::new(x, bot_bar_y), Vec2::new(avail_bar_w, bar_h)),
                        (self.sys_view.ram / 100.0) as f32,
                        pal.cat_gpu,
                        track_col,
                    );
                }
            }
        }

        // Rightmost Vector Chevron (unclipped in its own dedicated column)
        let chevron_rect = Rect::from_min_max(
            Pos2::new(avail.right() - chevron_col_w, content_top),
            Pos2::new(avail.right() - 2.0, content_bot),
        );
        let chev_resp = ui
            .interact(chevron_rect, egui::Id::new("strip_chevron"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let chev_col = if chev_resp.hovered() {
            pal.ink
        } else {
            pal.ink_muted
        };
        draw_chevron_icon(
            ui.painter(),
            Pos2::new(chevron_rect.center().x, cy),
            self.grows_up,
            chev_col,
        );

        // Desktop corner compact sysline (when not in taskbar & not Rail)
        if !in_taskbar && show_sys && layout != SkinLayout::Rail {
            let sys_rect = Rect::from_min_max(
                Pos2::new(avail.left() + 10.0, avail.bottom() - sys_h),
                Pos2::new(avail.right() - 10.0, avail.bottom() - 2.0),
            );
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(sys_rect), |ui| {
                ui.set_clip_rect(sys_rect);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        RichText::new(format!("CPU {:.0}%", self.sys_view.cpu))
                            .font(FontId::monospace(TYPE_XS))
                            .color(pct_color(self.sys_view.cpu, pal)),
                    );
                    ui.label(
                        RichText::new(format!("RAM {:.0}%", self.sys_view.ram))
                            .font(FontId::monospace(TYPE_XS))
                            .color(pct_color(self.sys_view.ram, pal)),
                    );
                    let (d_rect, _) =
                        ui.allocate_exact_size(Vec2::new(7.0, 10.0), Sense::hover());
                    draw_net_arrow(ui.painter(), d_rect.center(), true, pal.net_down);
                    ui.label(
                        RichText::new(fmt_rate_short(self.sys_view.down))
                            .font(FontId::monospace(TYPE_XS))
                            .color(pal.ink_muted),
                    );
                    let (u_rect, _) =
                        ui.allocate_exact_size(Vec2::new(7.0, 10.0), Sense::hover());
                    draw_net_arrow(ui.painter(), u_rect.center(), false, pal.ink_muted);
                    ui.label(
                        RichText::new(fmt_rate_short(self.sys_view.up))
                            .font(FontId::monospace(TYPE_XS))
                            .color(pal.ink_muted),
                    );
                });
            });
        }

        let sense = if in_taskbar {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let bg_interact = ui
            .interact(avail, egui::Id::new("strip_bg_click"), sense)
            .on_hover_cursor(CursorIcon::PointingHand);
        let (tip_line1, tip_line2) = self.strip_tooltip_lines();
        let bg_interact = bg_interact.on_hover_ui(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                RichText::new(&tip_line1)
                    .font(FontId::monospace(TYPE_XS))
                    .color(pal.ink),
            );
            ui.label(
                RichText::new(&tip_line2)
                    .font(FontId::monospace(TYPE_XS))
                    .color(pal.ink_muted),
            );
        });
        if in_taskbar {
            self.handle_strip_drag(ctx, &bg_interact);
        }
        if chev_resp.clicked() || bg_interact.clicked() {
            self.toggle_expand(ctx, Some(true));
        }
    }

    /// Two-line compact breakdown tooltip for the collapsed strip.
    fn strip_tooltip_lines(&self) -> (String, String) {
        let r = &self.reading;
        let ct_per_h = (r.watts / 1000.0) * self.settings.price_ct;
        let cost_h = fmt_money_ct(ct_per_h);
        let line1 = format!(
            "CPU {:.0}W \u{00b7} GPU {:.0}W \u{00b7} Rest {:.0}W",
            r.parts.cpu.w, r.parts.gpu.w, r.parts.rest.w
        );
        let line2 = if r.battery.on_battery {
            let pct = r
                .battery
                .percent
                .map(|p| format!("{}%", p))
                .unwrap_or_else(|| t("Akku", "Bat").to_string());
            format!(
                "Mon {:.0}W \u{00b7} {}/h \u{00b7} {} {}",
                r.parts.mon.w,
                cost_h,
                t("Akku", "Bat"),
                pct
            )
        } else if self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0 {
            tr!(
                "Mon {:.0}W \u{00b7} {}/h \u{00b7} >{:.0}W!",
                "Mon {:.0}W \u{00b7} {}/h \u{00b7} >{:.0}W!",
                r.parts.mon.w,
                cost_h,
                self.settings.high_watt_alert_w
            )
        } else if self.settings.strip_shows_sys() {
            format!(
                "CPU {:.0}% \u{00b7} RAM {:.0}% \u{00b7} {}/h",
                self.sys_view.cpu, self.sys_view.ram, cost_h
            )
        } else {
            format!("Mon {:.0}W \u{00b7} {}/h", r.parts.mon.w, cost_h)
        };
        (line1, line2)
    }

    /// Moves the taskbar strip with the mouse. Uses the absolute cursor position, because the
    /// window itself moves while dragging (window-relative deltas would feed back and jitter).
    fn handle_strip_drag(&mut self, ctx: &egui::Context, resp: &egui::Response) {
        let scale = ctx.pixels_per_point().max(1.0);
        if resp.drag_started() {
            if let Some(cx) = taskbar::cursor_x() {
                self.strip_drag = Some((cx, self.settings.taskbar_offset_x));
            }
        }
        if let Some((start_x, start_ofs)) = self.strip_drag {
            if resp.dragged() {
                if let Some(cx) = taskbar::cursor_x() {
                    let delta_pts = ((cx - start_x) as f32 / scale).round() as i32;
                    let (cw, _) = self.compact_dimensions();
                    let next = taskbar::clamp_taskbar_offset(
                        start_ofs + delta_pts,
                        cw,
                        scale,
                        self.settings.taskbar_display == "secondary",
                    );
                    if next != self.settings.taskbar_offset_x {
                        self.settings.taskbar_offset_x = next;
                        self.sync_window_geometry(ctx, true);
                    }
                }
            }
            if resp.drag_stopped() {
                self.strip_drag = None;
                self.save_settings_now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_sparkline_renders_safely_on_empty_single_and_rich_samples() {
        let ctx = egui::Context::default();
        let pal = ThemePalette::for_id("cockpit");
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(54.0, 22.0));
                draw_mini_sparkline(ui.painter(), rect, &[], pal.action, pal.is_light);
                draw_mini_sparkline(ui.painter(), rect, &[175.0], pal.action, pal.is_light);
                draw_mini_sparkline(
                    ui.painter(),
                    rect,
                    &[150.0, 162.0, 178.0, 214.0, 175.0, f64::NAN],
                    pal.danger,
                    false,
                );
                draw_mini_sparkline(ui.painter(), Rect::NOTHING, &[100.0, 200.0], pal.warn, true);
            });
        });
    }
}
