//! The collapsed strip: docked into the taskbar or in a screen corner.
//! Uses clipped tabular-mono columns so figures never jitter or collide with the expand chevron.

use crate::format::{fmt_dur, fmt_euro, fmt_money_ct, fmt_rate, fmt_rate_short};
use crate::i18n::t;
use crate::theme::{
    draw_battery_icon, draw_chevron_icon, draw_net_arrow, number_color, pct_color, ThemePalette,
    TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS,
};
use crate::{taskbar, StromWidgetApp};
use eframe::egui::{self, CursorIcon, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};

impl StromWidgetApp {
    // =========================================================================
    // COMPACT STRIP (Taskbar-Docked Overlay OR Desktop Corner Strip)
    // =========================================================================
    pub(crate) fn render_compact_strip(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let avail = ui.available_rect_before_wrap();
        let in_taskbar = self.settings.placement == "taskbar";

        let show_sys = self.settings.strip_shows_sys();
        let sys_h = if show_sys && !in_taskbar { 16.0 } else { 0.0 };

        let content_top = avail.top() + 1.0;
        let content_bot = avail.bottom() - sys_h - 1.0;
        let cy = (content_top + content_bot) * 0.5;
        let row1_y = cy - 6.0;
        let row2_y = cy + 6.0;

        let watts = self.reading.watts;
        let alert = self.high_watt_alert_active;
        let num_col = if alert {
            pal.danger
        } else {
            number_color(watts, pal)
        };

        // Subtle high-wattage alert accent strip along the left edge when active.
        if alert {
            let accent_bar = Rect::from_min_max(
                Pos2::new(avail.left() + 2.0, avail.top() + 5.0),
                Pos2::new(avail.left() + 4.5, avail.bottom() - 5.0),
            );
            ui.painter()
                .rect_filled(accent_bar, Rounding::same(1.2), pal.danger);
        }

        // Strict overflow protection: clip all strip metrics before the expand chevron column.
        let chevron_col_w = 18.0;
        let content_right = (avail.right() - chevron_col_w - 2.0).max(avail.left() + 20.0);
        let content_clip = Rect::from_min_max(
            Pos2::new(avail.left() + 2.0, content_top),
            Pos2::new(content_right, content_bot),
        );
        let painter = ui.painter().with_clip_rect(content_clip);
        let mut x = avail.left() + if in_taskbar { 7.5 } else { 11.0 };

        // Optional battery badge when running on battery power.
        if self.reading.battery.on_battery {
            let bat_col = if self.reading.battery.percent.is_some_and(|p| p <= 20) {
                pal.danger
            } else {
                pal.action
            };
            let bat_rect = Rect::from_min_size(Pos2::new(x, cy - 4.5), Vec2::new(13.0, 9.0));
            draw_battery_icon(&painter, bat_rect, self.reading.battery.percent, bat_col);
            x += 16.0;
        }

        // 1. Live Watt Figure + "W" unit in tabular monospace (zero horizontal jitter).
        let w_font_sz = TYPE_XL;
        let w_str = if self.has_real_reading || watts > 0.0 {
            format!("{:.0}", watts)
        } else {
            "\u{2013}".to_string()
        };
        let w_galley = painter.layout_no_wrap(w_str, FontId::monospace(w_font_sz), num_col);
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
        x += u_w + 5.0;

        // Crisp 1px vertical hairline divider
        painter.line_segment(
            [Pos2::new(x, cy - 10.5), Pos2::new(x, cy + 10.5)],
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        x += 5.0;

        // 2. Session so far: cost on top, running time below (tabular monospace).
        let (sess_cost, sess_dur) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            (mgr.s.cost, mgr.dur_s())
        };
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
        let col3_w = cost_galley.size().x.max(dur_galley.size().x);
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
        x += col3_w + 5.5;

        // 3. In Taskbar Mode with System-Addon: Clean aligned CPU/RAM & Down/Up columns
        if in_taskbar && show_sys && x + 36.0 < content_right {
            painter.line_segment(
                [Pos2::new(x, cy - 10.5), Pos2::new(x, cy + 10.5)],
                Stroke::new(1.0_f32, pal.rule_strong),
            );
            x += 5.0;

            let cpu_lbl = painter.layout_no_wrap(
                "CPU".to_string(),
                FontId::proportional(TYPE_XS),
                pal.ink_muted,
            );
            let ram_lbl = painter.layout_no_wrap(
                "RAM".to_string(),
                FontId::proportional(TYPE_XS),
                pal.ink_muted,
            );
            let lbl_w = cpu_lbl.size().x.max(ram_lbl.size().x);

            painter.galley(
                Pos2::new(x, row1_y - cpu_lbl.size().y * 0.5),
                cpu_lbl,
                pal.ink_muted,
            );
            painter.galley(
                Pos2::new(x, row2_y - ram_lbl.size().y * 0.5),
                ram_lbl,
                pal.ink_muted,
            );

            let val_x = x + lbl_w + 3.0;
            let cpu_col = pct_color(self.sys_view.cpu, pal);
            let ram_col = pct_color(self.sys_view.ram, pal);
            let cpu_val = painter.layout_no_wrap(
                format!("{:.0}%", self.sys_view.cpu),
                FontId::monospace(TYPE_XS),
                cpu_col,
            );
            let ram_val = painter.layout_no_wrap(
                format!("{:.0}%", self.sys_view.ram),
                FontId::monospace(TYPE_XS),
                ram_col,
            );
            let val_w = cpu_val.size().x.max(ram_val.size().x).max(20.0);

            painter.galley(
                Pos2::new(val_x, row1_y - cpu_val.size().y * 0.5),
                cpu_val,
                cpu_col,
            );
            painter.galley(
                Pos2::new(val_x, row2_y - ram_val.size().y * 0.5),
                ram_val,
                ram_col,
            );
            x = val_x + val_w + 4.5;

            if x + 16.0 < content_right {
                draw_net_arrow(&painter, Pos2::new(x + 2.5, row1_y), true, pal.net_down);
                draw_net_arrow(&painter, Pos2::new(x + 2.5, row2_y), false, pal.ink_muted);

                let net_x = x + 7.0;
                let down_galley = painter.layout_no_wrap(
                    fmt_rate(self.sys_view.down),
                    FontId::monospace(TYPE_XS),
                    pal.ink,
                );
                let up_galley = painter.layout_no_wrap(
                    fmt_rate(self.sys_view.up),
                    FontId::monospace(TYPE_XS),
                    pal.ink_muted,
                );
                painter.galley(
                    Pos2::new(net_x, row1_y - down_galley.size().y * 0.5),
                    down_galley,
                    pal.ink,
                );
                painter.galley(
                    Pos2::new(net_x, row2_y - up_galley.size().y * 0.5),
                    up_galley,
                    pal.ink_muted,
                );
            }
        }

        // 4. Rightmost Vector Chevron (unclipped in its own dedicated column)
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

        // Desktop compact sysline (when not in taskbar) using non-deprecated `allocate_new_ui`
        if !in_taskbar && show_sys {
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

    /// Two-line compact breakdown tooltip for the collapsed strip (fits cleanly even at 138x42).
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
        } else if self.high_watt_alert_active {
            tr!(
                "Mon {:.0}W \u{00b7} {}/h \u{00b7} >{:.0}W!",
                "Mon {:.0}W \u{00b7} {}/h \u{00b7} >{:.0}W!",
                r.parts.mon.w,
                cost_h,
                self.settings.high_watt_alert_w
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
