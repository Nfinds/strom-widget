//! The expanded panel: one header line with the live figures, the tab line, the tab content
//! and the footer. Zero idle animation spin-loop (Design-DNA Section 6).

use crate::claude::ClaudeStatus;
use crate::format::{fmt_dur, fmt_euro, fmt_money_ct};
use crate::i18n::t;
use crate::power::class_of;
use crate::theme::{
    class_bg_color, draw_class_arrow, draw_close_icon, draw_gear_icon, draw_moon_icon,
    draw_pin_icon, draw_three_phase, number_color, ThemePalette, TYPE_2XL, TYPE_MD, TYPE_SM,
    TYPE_XS,
};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Margin, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
};

/// Height of the footer row plus its spacing.
const FOOTER_H: f32 = 40.0;
/// Quick questions and input line of the Claude bar.
const CLAUDE_BAR_H: f32 = 70.0;
/// Answer box of the Claude bar.
const CLAUDE_ANSWER_H: f32 = 96.0;

/// A square icon button (>= 24 px hit target): no fill at rest, tactile hover & active press states.
fn icon_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: &str,
    pal: &ThemePalette,
    on: bool,
) -> egui::Response {
    let resp = ui
        .interact(rect, egui::Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let pressed = resp.is_pointer_button_down_on();
    if on || resp.hovered() || pressed {
        let draw_rect = if pressed { rect.shrink(0.8) } else { rect };
        let fill = if pressed {
            pal.hover.gamma_multiply(0.85)
        } else if on {
            pal.action.gamma_multiply(0.14)
        } else {
            pal.hover
        };
        ui.painter().rect(
            draw_rect,
            Rounding::same(7.0),
            fill,
            Stroke::new(
                1.0_f32,
                if on {
                    pal.action.gamma_multiply(0.65)
                } else {
                    pal.rule_strong
                },
            ),
        );
    }
    resp
}

impl StromWidgetApp {
    pub(crate) fn render_expanded_flyout(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let claude_active = !matches!(
            *self.claude_status.lock().unwrap_or_else(|e| e.into_inner()),
            ClaudeStatus::Idle
        );

        egui::Frame::none()
            .inner_margin(Margin {
                left: 14.0,
                right: 14.0,
                top: 10.0,
                bottom: 8.0,
            })
            .show(ui, |ui| {
                self.render_expanded_header(ui, ctx, pal);
                ui.add_space(4.0);
                self.render_navigation_tabs(ui, pal);
                ui.add_space(12.0);

                let mut bottom_reserve = FOOTER_H;
                if claude_active || self.claude_bar_open {
                    bottom_reserve += 8.0;
                }
                if self.claude_bar_open {
                    bottom_reserve += CLAUDE_BAR_H;
                }
                if claude_active {
                    bottom_reserve += CLAUDE_ANSWER_H;
                }
                let content_h = (ui.available_height() - bottom_reserve).max(160.0);

                let mut scroll = egui::ScrollArea::vertical();
                if let Some(y) = self.self_test_scroll {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                scroll
                    .max_height(content_h)
                    .min_scrolled_height(content_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.active_tab {
                        ActiveTab::Live => self.render_tab_live(ui, pal),
                        ActiveTab::Spikes => self.render_tab_spikes(ui, pal),
                        ActiveTab::Sessions => self.render_tab_sessions(ui, pal),
                        ActiveTab::Net => self.render_tab_net(ui, pal),
                        ActiveTab::System => self.render_tab_system(ui, ctx, pal),
                        ActiveTab::Settings => self.render_tab_settings(ui, ctx, pal),
                        ActiveTab::Summary => self.render_tab_summary(ui, pal),
                    });

                if claude_active || self.claude_bar_open {
                    let sep_w = ui.available_width();
                    let (sep_rect, _) =
                        ui.allocate_exact_size(Vec2::new(sep_w, 8.0), Sense::hover());
                    ui.painter().line_segment(
                        [
                            Pos2::new(sep_rect.left() - 14.0, sep_rect.center().y),
                            Pos2::new(sep_rect.right() + 14.0, sep_rect.center().y),
                        ],
                        Stroke::new(1.0_f32, pal.rule),
                    );
                } else {
                    ui.add_space(6.0);
                }
                if claude_active {
                    self.render_claude_answer_box(ui, ctx, pal);
                }
                if self.claude_bar_open {
                    self.render_claude_prompt_bar(ui, pal);
                    ui.add_space(6.0);
                }
                self.render_footer(ui, ctx, pal);
            });
    }

    /// Two lines. A calm title line with the static three-phase mark, session summary, and
    /// pin/close controls; beneath it live watts and cost per hour side by side in tabular figures.
    fn render_expanded_header(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let watts = self.reading.watts;
        let cls = class_of(watts);
        let num_col = if self.high_watt_alert_active {
            pal.danger
        } else {
            number_color(watts, pal)
        };
        let avail_w = ui.available_width();

        // Title line (calm, static mark — zero continuous 20 FPS repaint loop).
        let (bar, _) = ui.allocate_exact_size(Vec2::new(avail_w, 30.0), Sense::hover());
        let cy = bar.center().y;
        draw_three_phase(ui.painter(), Pos2::new(bar.left() + 9.0, cy), 18.0, pal);

        let btn = 28.0;
        let close_rect =
            Rect::from_min_size(Pos2::new(bar.right() - btn, cy - btn * 0.5), Vec2::splat(btn));
        let pin_rect = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));

        let title_clip = Rect::from_min_max(
            Pos2::new(bar.left() + 26.0, bar.top()),
            Pos2::new((pin_rect.left() - 6.0).max(bar.left() + 40.0), bar.bottom()),
        );
        let (sess_cost, sess_dur) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            (mgr.s.cost, mgr.dur_s())
        };
        ui.painter().with_clip_rect(title_clip).text(
            Pos2::new(bar.left() + 26.0, cy),
            egui::Align2::LEFT_CENTER,
            tr!(
                "Live \u{00b7} Session {} \u{00b7} {}",
                "Live \u{00b7} Session {} \u{00b7} {}",
                fmt_euro(sess_cost),
                fmt_dur(sess_dur)
            ),
            FontId::monospace(TYPE_SM),
            pal.ink_muted,
        );

        let close_resp = icon_button(ui, close_rect, "hdr_close_btn", pal, false);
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
            self.toggle_expand(ctx, Some(false));
        }

        let pinned = self.settings.pinned;
        let pin_resp = icon_button(ui, pin_rect, "hdr_pin_btn", pal, pinned);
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
            self.settings.pinned = !self.settings.pinned;
            self.save_settings_now();
            self.sync_window_geometry(ctx, true);
        }

        ui.add_space(8.0);

        // The two primary figures side by side in tabular monospace numerals.
        let (row, _) = ui.allocate_exact_size(Vec2::new(avail_w, 50.0), Sense::hover());
        let half = row.width() * 0.5;
        let label_y = row.top() + 7.0;
        let value_bottom = row.bottom() - 2.0;
        let ct_per_h = (watts / 1000.0) * self.settings.price_ct;

        let figure =
            |ui: &egui::Ui, x: f32, label: &str, value: String, unit: &str, col: Color32| -> f32 {
                let label_rect = ui.painter().text(
                    Pos2::new(x, label_y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(TYPE_SM),
                    pal.ink_muted,
                );
                let v = ui
                    .painter()
                    .layout_no_wrap(value, FontId::monospace(TYPE_2XL), col);
                let vs = v.size();
                ui.painter().galley(Pos2::new(x, value_bottom - vs.y), v, col);
                ui.painter().text(
                    Pos2::new(x + vs.x + 4.0, value_bottom - 6.0),
                    egui::Align2::LEFT_BOTTOM,
                    unit,
                    FontId::proportional(TYPE_MD),
                    pal.ink_muted,
                );
                label_rect.width()
            };

        let watt_str = if self.has_real_reading || watts > 0.0 {
            format!("{:.0}", watts)
        } else {
            "\u{2013}".to_string()
        };
        let lw = figure(
            ui,
            row.left(),
            t("Leistung jetzt", "Power now"),
            watt_str,
            "W",
            num_col,
        );
        // Energy class next to the label; the A-G scale is in its tooltip.
        let arrow_rect = Rect::from_min_size(
            Pos2::new(row.left() + lw + 8.0, label_y - 8.0),
            Vec2::new(26.0, 16.0),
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
        ui.interact(arrow_rect, egui::Id::new("hdr_class"), Sense::hover())
            .on_hover_text(t(
                "EU-Energieklasse nach Leistung\nA unter 150 W, je Klasse +100 W, G ab 650 W",
                "EU energy class by power\nA below 150 W, +100 W per class, G from 650 W",
            ));

        // "8.2 ct" becomes the number and "ct/h", like the watts and "W".
        let money = fmt_money_ct(ct_per_h);
        let (num, unit) = match money.rsplit_once(' ') {
            Some((n, u)) => (n.to_string(), format!("{}/h", u)),
            None => (money.clone(), "/h".to_string()),
        };
        figure(
            ui,
            row.left() + half,
            t("Kosten jetzt", "Cost now"),
            num,
            &unit,
            pal.ink,
        );
    }

    /// Tab line with an underline under the open tab; settings as a gear on the right.
    fn render_navigation_tabs(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let line_w = ui.available_width();
        let line_h = 32.0;
        let (line_rect, _) = ui.allocate_exact_size(Vec2::new(line_w, line_h), Sense::hover());
        let cy = line_rect.center().y - 1.0;
        ui.painter().line_segment(
            [line_rect.left_bottom(), line_rect.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let unseen = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.unseen()
        };
        let port_count = self.sys_view.all_ports.len();
        let mut tabs: Vec<(ActiveTab, &str, Option<usize>, &str)> = vec![
            (
                ActiveTab::Live,
                t("Jetzt", "Now"),
                (unseen > 0).then_some(unseen),
                "1",
            ),
            (ActiveTab::Sessions, t("Verlauf", "History"), None, "2"),
        ];
        if self.settings.sys_addon {
            tabs.push((ActiveTab::Net, t("Netz", "Network"), None, "3"));
            tabs.push((
                ActiveTab::System,
                "System",
                (port_count > 0).then_some(port_count),
                "4",
            ));
        }

        // Spikes belong to "Now", a receipt to "History".
        let shown = match self.active_tab {
            ActiveTab::Spikes => ActiveTab::Live,
            ActiveTab::Summary => ActiveTab::Sessions,
            other => other,
        };

        let mut tx = line_rect.left();
        for (tab_id, title, badge, key_hint) in tabs {
            let is_on = shown == tab_id;
            let title_galley = ui.painter().layout_no_wrap(
                title.to_string(),
                FontId::proportional(TYPE_MD),
                Color32::PLACEHOLDER,
            );
            let title_w = title_galley.size().x;
            let badge_galley = badge.map(|n| {
                ui.painter()
                    .layout_no_wrap(n.to_string(), FontId::monospace(TYPE_XS), pal.action)
            });
            let badge_w = badge_galley.as_ref().map(|g| g.size().x + 4.0).unwrap_or(0.0);
            let tab_rect = Rect::from_min_size(
                Pos2::new(tx, line_rect.top()),
                Vec2::new(title_w + badge_w + 20.0, line_h),
            );
            let resp = ui
                .interact(tab_rect, egui::Id::new(("nav_tab", title)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let col = if is_on || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let text_x = tab_rect.left() + 10.0;
            ui.painter().galley(
                Pos2::new(text_x, cy - title_galley.size().y * 0.5),
                title_galley,
                col,
            );
            if let Some(g) = badge_galley {
                let gh = g.size().y;
                ui.painter().galley(
                    Pos2::new(text_x + title_w + 4.0, cy - gh * 0.5 - 0.5),
                    g,
                    pal.action,
                );
            }
            if is_on {
                let ul = Rect::from_min_max(
                    Pos2::new(text_x, line_rect.bottom() - 2.0),
                    Pos2::new(text_x + title_w + badge_w, line_rect.bottom()),
                );
                ui.painter().rect_filled(ul, Rounding::same(1.0), pal.action);
            }

            if resp
                .on_hover_text(format!("{} ({})", title, key_hint))
                .clicked()
            {
                self.switch_tab(tab_id);
            }
            tx += tab_rect.width();
        }

        let gear_on = self.active_tab == ActiveTab::Settings;
        let gear_rect = Rect::from_min_size(
            Pos2::new(line_rect.right() - 28.0, cy - 14.0),
            Vec2::splat(28.0),
        );
        let gear_resp = icon_button(ui, gear_rect, "nav_gear_btn", pal, gear_on);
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
        let settings_key = if self.settings.sys_addon { "5" } else { "3" };
        if gear_resp
            .on_hover_text(format!("{} ({})", t("Einstellungen", "Settings"), settings_key))
            .clicked()
        {
            self.switch_tab(ActiveTab::Settings);
        }
    }

    /// "Good night" on the left, the Claude switch next to it, "Quit" on the right.
    fn render_footer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, pal: &ThemePalette) {
        let foot_w = ui.available_width();
        let (foot_rect, _) = ui.allocate_exact_size(Vec2::new(foot_w, 30.0), Sense::hover());
        ui.painter().line_segment(
            [
                Pos2::new(foot_rect.left() - 14.0, foot_rect.top() - 2.0),
                Pos2::new(foot_rect.right() + 14.0, foot_rect.top() - 2.0),
            ],
            Stroke::new(1.0_f32, pal.rule),
        );
        let cy = foot_rect.center().y + 2.0;

        let night_label = t("Gute Nacht", "Good night");
        let night_galley = ui.painter().layout_no_wrap(
            night_label.to_string(),
            FontId::proportional(TYPE_MD),
            pal.action_ink,
        );
        let btn_rect = Rect::from_min_size(
            Pos2::new(foot_rect.left(), cy - 12.0),
            Vec2::new(night_galley.size().x + 36.0, 24.0),
        );
        let btn_resp = ui
            .interact(btn_rect, egui::Id::new("footer_goodnight"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let pressed = btn_resp.is_pointer_button_down_on();
        let draw_btn = if pressed { btn_rect.shrink(0.7) } else { btn_rect };
        let fill_c = if pressed {
            pal.action.gamma_multiply(0.78)
        } else if btn_resp.hovered() {
            pal.action.gamma_multiply(0.88)
        } else {
            pal.action
        };
        ui.painter()
            .rect_filled(draw_btn, Rounding::same(12.0), fill_c);
        let moon_center = Pos2::new(draw_btn.left() + 14.0, cy);
        draw_moon_icon(ui.painter(), moon_center, pal.action_ink, fill_c);
        let ng_h = night_galley.size().y;
        ui.painter().galley(
            Pos2::new(draw_btn.left() + 26.0, cy - ng_h * 0.5),
            night_galley,
            pal.action_ink,
        );
        if btn_resp
            .on_hover_text(t(
                "Schlie\u{00df}t die Session ab und zeigt den Beleg",
                "Closes the session and shows the receipt",
            ))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }

        let claude_label = t("Claude fragen", "Ask Claude");
        let cl_galley = ui.painter().layout_no_wrap(
            claude_label.to_string(),
            FontId::proportional(TYPE_SM),
            Color32::PLACEHOLDER,
        );
        let cl_rect = Rect::from_min_size(
            Pos2::new(btn_rect.right() + 8.0, cy - 12.0),
            Vec2::new(cl_galley.size().x + 22.0, 24.0),
        );
        let cl_resp = ui
            .interact(cl_rect, egui::Id::new("footer_claude"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let cl_on = self.claude_bar_open;
        let cl_draw = if cl_resp.is_pointer_button_down_on() {
            cl_rect.shrink(0.7)
        } else {
            cl_rect
        };
        ui.painter().rect(
            cl_draw,
            Rounding::same(12.0),
            if cl_on {
                pal.action.gamma_multiply(0.14)
            } else if cl_resp.hovered() {
                pal.hover
            } else {
                Color32::TRANSPARENT
            },
            Stroke::new(
                1.0_f32,
                if cl_on {
                    pal.action.gamma_multiply(0.65)
                } else {
                    pal.rule_strong
                },
            ),
        );
        let cl_h = cl_galley.size().y;
        ui.painter().galley(
            Pos2::new(cl_draw.left() + 11.0, cy - cl_h * 0.5),
            cl_galley,
            if cl_on || cl_resp.hovered() {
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

        let quit_rect = Rect::from_min_size(
            Pos2::new(foot_rect.right() - 58.0, cy - 12.0),
            Vec2::new(58.0, 24.0),
        );
        let quit_resp = ui
            .interact(quit_rect, egui::Id::new("footer_quit"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        ui.painter().text(
            Pos2::new(foot_rect.right() - 2.0, cy),
            egui::Align2::RIGHT_CENTER,
            t("Beenden", "Quit"),
            FontId::proportional(TYPE_SM),
            if quit_resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            },
        );
        if quit_resp.clicked() {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
        }
    }
}
