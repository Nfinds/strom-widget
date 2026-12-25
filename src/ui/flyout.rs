//! Four distinct Nativ+ expanded flyout architectures:
//! 1. `SkinLayout::Instrument` (460 x 720): Adaptive topbar (compact live pill on secondary tabs),
//!    icon tab bar with emerald underline, calm neutral footer + hover-red Quit.
//! 2. `SkinLayout::Rail` (490 x 650): Seamless ground topbar, edge-to-edge hairline zones on Now,
//!    and bottom 4-tab Keyboard Dock (`1 Now · 2 History · 3 Network · 4 System`).
//! 3. `SkinLayout::Cockpit` (730 x 500): Compact 44 px Command Topbar with inline center tabs,
//!    dynamic shortcut hint (`1-5 · Esc` / `1-3 · Esc`), and zero-scroll 2-column workspaces.
//! 4. `SkinLayout::Label` (460 x 740): Preserved EU Energy Label A-G polished with Nativ+ surfaces,
//!    adaptive compact live pill, graphic breakdown bars, and red danger semantics.

use crate::claude::ClaudeStatus;
use crate::format::fmt_money_ct;
use crate::i18n::t;
use crate::theme::{
    draw_bolt_icon, draw_brand_mark, draw_calendar_icon, draw_close_icon, draw_cpu_icon,
    draw_gear_icon, draw_moon_icon, draw_pin_icon, draw_power_icon, draw_pulse_icon,
    draw_status_badge, draw_top_sheen, skin_layout, SkinLayout, ThemePalette, TYPE_MD, TYPE_SM,
    TYPE_XS,
};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Margin, Pos2, Rect, Rounding, Sense, Stroke, Vec2,
    ViewportCommand,
};

/// Height of the footer row in vertical Instrument / Label skins.
const FOOTER_H: f32 = 42.0;
/// Height of the bottom 4-tab keyboard dock in Silent Telemetry Rail.
const RAIL_DOCK_H: f32 = 44.0;
/// Quick questions and input line of the Claude bar.
const CLAUDE_BAR_H: f32 = 64.0;
/// Answer box of the Claude bar.
const CLAUDE_ANSWER_H: f32 = 84.0;

/// Square icon button (>= 26 px hit target) with crisp hover, active, and pressed states.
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
        let draw_rect = if pressed { rect.shrink(0.7) } else { rect };
        let fill = if pressed {
            pal.hover.gamma_multiply(0.85)
        } else if on {
            pal.action.gamma_multiply(if pal.is_light { 0.11 } else { 0.16 })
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
                    pal.action.gamma_multiply(0.55)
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
        let avail = ui.available_rect_before_wrap();
        draw_top_sheen(ui.painter(), avail, 10.0, pal.top_sheen);

        let claude_active = !matches!(
            *self.claude_status.lock().unwrap_or_else(|e| e.into_inner()),
            ClaudeStatus::Idle
        );

        match skin_layout(&self.settings.theme) {
            SkinLayout::Rail => self.render_flyout_rail(ui, ctx, pal, claude_active),
            SkinLayout::Cockpit => self.render_flyout_cockpit(ui, ctx, pal, claude_active),
            SkinLayout::Instrument | SkinLayout::Label => {
                self.render_flyout_instrument(ui, ctx, pal, claude_active);
            }
        }
    }

    // =========================================================================
    // 1. INSTRUMENT (460 x 720) & 4. EU ENERGY LABEL (460 x 740)
    // =========================================================================
    fn render_flyout_instrument(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;

        // Top Bar (42 px on pal.card): brand mark + title + adaptive live pill + status badge + Pin + Close
        self.render_instrument_topbar(ui, ctx, pal);

        // Single-Row Tab Bar (36 px on pal.card) with vector micro-icons + 2px emerald underline
        self.render_instrument_tabbar(ui, pal);

        // Compute remaining scroll height above optional Claude bar + 42 px Footer
        let mut bottom_reserve = FOOTER_H;
        if claude_active || self.claude_bar_open {
            bottom_reserve += 10.0;
        }
        if self.claude_bar_open {
            bottom_reserve += CLAUDE_BAR_H;
        }
        if claude_active {
            bottom_reserve += CLAUDE_ANSWER_H;
        }
        let body_h = (ui.available_height() - bottom_reserve).max(160.0);

        // Scrollable Tab Body
        let mut scroll = egui::ScrollArea::vertical();
        if let Some(y) = self.self_test_scroll {
            scroll = scroll.vertical_scroll_offset(y);
        } else if self.scroll_system_top && self.active_tab == ActiveTab::System {
            self.scroll_system_top = false;
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll
            .max_height(body_h)
            .min_scrolled_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::none()
                    .inner_margin(Margin {
                        left: 14.0,
                        right: 14.0,
                        top: 12.0,
                        bottom: 10.0,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        self.render_active_tab_content(ui, ctx, pal);
                    });
            });

        // Optional Claude drawer / prompt bar cleanly above footer
        if claude_active || self.claude_bar_open {
            self.render_claude_dock(ui, ctx, pal, claude_active);
        }

        // Calm Neutral Footer (`Good night` + `Ask Claude` | hover-red `Quit`)
        self.render_instrument_footer(ui, ctx, pal);
    }

    fn render_instrument_topbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::hover());
        ui.painter().rect_filled(
            bar,
            Rounding {
                nw: 10.0,
                ne: 10.0,
                sw: 0.0,
                se: 0.0,
            },
            pal.card,
        );
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let pad_x = 14.0;

        // Left: 20px Blitz-Monolith mark + "Strom-Widget"
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 10.0, cy), 20.0, pal);
        let title_g = ui.painter().layout_no_wrap(
            "Strom-Widget".to_string(),
            FontId::proportional(TYPE_MD),
            pal.ink,
        );
        let title_x = bar.left() + pad_x + 28.0;
        let title_w = title_g.size().x;
        ui.painter()
            .galley(Pos2::new(title_x, cy - title_g.size().y * 0.5), title_g, pal.ink);

        // Right controls: Close, Pin, Status Badge
        let btn = 26.0;
        let close_rect = Rect::from_min_size(
            Pos2::new(bar.right() - pad_x - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );
        let pin_rect = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));

        // Calm topbar status indicator: quiet 6 px semantic dot + muted label (zero box clutter).
        let (_ic, lbl, fg, _bg, _border) = self.status_badge_spec(pal);
        let badge_g = ui
            .painter()
            .layout_no_wrap(lbl.clone(), FontId::proportional(TYPE_XS), pal.ink_muted);
        let badge_w = 12.0 + badge_g.size().x;
        let badge_rect = Rect::from_min_size(
            Pos2::new(pin_rect.left() - 8.0 - badge_w, cy - 10.0),
            Vec2::new(badge_w, 20.0),
        );
        ui.painter()
            .circle_filled(Pos2::new(badge_rect.left() + 3.0, cy), 3.0, fg);
        ui.painter().galley(
            Pos2::new(badge_rect.left() + 10.0, cy - badge_g.size().y * 0.5),
            badge_g,
            pal.ink_muted,
        );
        if let Some(tip) = self.status_badge_tooltip() {
            ui.interact(badge_rect, egui::Id::new("inst_status_badge"), Sense::hover())
                .on_hover_text(tip);
        }

        // Adaptive compact live pill (`175 W · 6.1 ct/h`) shown ONLY on non-Live tabs
        // (reclaims ~85 px on History, Network, System, Settings & Summary!)
        if self.active_tab != ActiveTab::Live {
            let pill_left = title_x + title_w + 8.0;
            let max_pill_w = badge_rect.left() - pill_left - 8.0;
            if max_pill_w >= 64.0 {
                let watts = self.reading.watts;
                let ct_h = (watts / 1000.0) * self.settings.price_ct;
                let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
                let pill_txt = if self.has_real_reading || watts > 0.0 {
                    format!("{:.0} W \u{00b7} {}/h", watts, fmt_money_ct(ct_h))
                } else {
                    "\u{2013} W".to_string()
                };
                let pg = ui.painter().layout_no_wrap(
                    pill_txt,
                    FontId::monospace(TYPE_XS),
                    if alert { pal.danger } else { pal.ink },
                );
                let pw = (pg.size().x + 14.0).min(max_pill_w);
                let pill_rect = Rect::from_min_size(Pos2::new(pill_left, cy - 10.5), Vec2::new(pw, 21.0));
                let pill_resp = ui
                    .interact(pill_rect, egui::Id::new("hdr_compact_live_pill"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let p_border = if alert {
                    pal.danger.gamma_multiply(0.55)
                } else if pill_resp.hovered() {
                    pal.action.gamma_multiply(0.55)
                } else {
                    pal.rule
                };
                ui.painter().rect(
                    pill_rect,
                    Rounding::same(6.0),
                    if pill_resp.hovered() {
                        pal.hover
                    } else {
                        pal.input_ground
                    },
                    Stroke::new(1.0_f32, p_border),
                );
                let clip = pill_rect.shrink2(Vec2::new(5.0, 0.0));
                ui.painter().with_clip_rect(clip).galley(
                    Pos2::new(pill_rect.left() + 7.0, cy - pg.size().y * 0.5),
                    pg,
                    if alert { pal.danger } else { pal.ink },
                );
                if pill_resp
                    .on_hover_text(t("Zur Live-Ansicht wechseln (1)", "Switch to Live view (1)"))
                    .clicked()
                {
                    self.switch_tab(ActiveTab::Live);
                }
            }
        }

        // Pin & Close icon buttons
        self.render_pin_and_close(ui, ctx, pal, pin_rect, close_rect);
    }

    fn render_instrument_tabbar(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let w = ui.available_width();
        let h = 36.0;
        let (bar, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        ui.painter().rect_filled(bar, Rounding::ZERO, pal.card);
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let unseen = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.unseen()
        };
        let port_count = self.sys_view.all_ports.len();

        #[derive(Clone, Copy)]
        enum TabIcon {
            Bolt,
            Calendar,
            Pulse,
            Cpu,
            Moon,
        }

        let mut tabs: Vec<(ActiveTab, TabIcon, &str, Option<usize>, &str)> = vec![
            (
                ActiveTab::Live,
                TabIcon::Bolt,
                t("Jetzt", "Now"),
                (unseen > 0).then_some(unseen),
                "1",
            ),
            (
                ActiveTab::Sessions,
                TabIcon::Calendar,
                t("Verlauf", "History"),
                None,
                "2",
            ),
        ];
        if self.settings.sys_addon {
            tabs.push((ActiveTab::Net, TabIcon::Pulse, t("Netz", "Network"), None, "3"));
            tabs.push((
                ActiveTab::System,
                TabIcon::Cpu,
                "System",
                (port_count > 0).then_some(port_count),
                "4",
            ));
        }
        if self.active_tab == ActiveTab::Summary || self.active_summary.is_some() {
            tabs.push((
                ActiveTab::Summary,
                TabIcon::Moon,
                t("Beleg", "Receipt"),
                None,
                "",
            ));
        }

        let shown = match self.active_tab {
            ActiveTab::Spikes => ActiveTab::Live,
            other => other,
        };

        let gear_rect = Rect::from_min_size(
            Pos2::new(bar.right() - 14.0 - 28.0, cy - 14.0),
            Vec2::splat(28.0),
        );
        let max_tabs_right = gear_rect.left() - 6.0;

        let mut tx = bar.left() + 10.0;
        for (tab_id, icon, title, badge, key_hint) in tabs {
            let is_on = shown == tab_id;
            let title_g = ui.painter().layout_no_wrap(
                title.to_string(),
                FontId::proportional(TYPE_SM),
                Color32::PLACEHOLDER,
            );
            let title_w = title_g.size().x;
            let badge_g = badge.map(|n| {
                ui.painter()
                    .layout_no_wrap(n.to_string(), FontId::monospace(TYPE_XS), pal.action)
            });
            let badge_w = badge_g.as_ref().map(|g| g.size().x + 12.0).unwrap_or(0.0);
            let tab_w = 10.0 + 13.0 + 5.0 + title_w + badge_w + 8.0;
            if tx + tab_w > max_tabs_right + 4.0 {
                break;
            }
            let tab_rect = Rect::from_min_size(Pos2::new(tx, bar.top()), Vec2::new(tab_w, h));
            let resp = ui
                .interact(tab_rect, egui::Id::new(("inst_tab", title)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let col = if is_on || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };

            let ic_center = Pos2::new(tab_rect.left() + 14.5, cy);
            match icon {
                TabIcon::Bolt => draw_bolt_icon(ui.painter(), ic_center, 12.0, col),
                TabIcon::Calendar => draw_calendar_icon(ui.painter(), ic_center, 12.0, col),
                TabIcon::Pulse => draw_pulse_icon(ui.painter(), ic_center, 12.0, col),
                TabIcon::Cpu => draw_cpu_icon(ui.painter(), ic_center, 12.0, col),
                TabIcon::Moon => draw_moon_icon(ui.painter(), ic_center, col, pal.card),
            }

            let text_x = tab_rect.left() + 26.0;
            ui.painter()
                .galley(Pos2::new(text_x, cy - title_g.size().y * 0.5), title_g, col);

            if let Some(bg_g) = badge_g {
                let bw = bg_g.size().x + 8.0;
                let bh = 16.0;
                let br = Rect::from_min_size(
                    Pos2::new(text_x + title_w + 4.0, cy - bh * 0.5),
                    Vec2::new(bw, bh),
                );
                ui.painter().rect(
                    br,
                    Rounding::same(8.0),
                    pal.input_ground,
                    Stroke::new(1.0_f32, pal.rule),
                );
                ui.painter()
                    .galley(br.center() - bg_g.size() * 0.5, bg_g, pal.action);
            }

            if is_on {
                let ul = Rect::from_min_max(
                    Pos2::new(tab_rect.left() + 6.0, bar.bottom() - 2.0),
                    Pos2::new(tab_rect.right() - 6.0, bar.bottom()),
                );
                ui.painter().rect_filled(ul, Rounding::same(1.0), pal.action);
            }

            let tip = if key_hint.is_empty() {
                title.to_string()
            } else {
                format!("{} ({})", title, key_hint)
            };
            if resp.on_hover_text(tip).clicked() {
                self.switch_tab(tab_id);
            }
            tx += tab_w;
        }

        // Settings gear icon button on the right (single underline indicator matching sibling tabs)
        let gear_on = self.active_tab == ActiveTab::Settings;
        let gear_resp = icon_button(ui, gear_rect, "inst_gear_btn", pal, false);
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
        if gear_on {
            let ul = Rect::from_min_max(
                Pos2::new(gear_rect.left() + 2.0, bar.bottom() - 2.0),
                Pos2::new(gear_rect.right() - 2.0, bar.bottom()),
            );
            ui.painter().rect_filled(ul, Rounding::same(1.0), pal.action);
        }
        let settings_key = if self.settings.sys_addon { "5" } else { "3" };
        if gear_resp
            .on_hover_text(format!("{} ({})", t("Einstellungen", "Settings"), settings_key))
            .clicked()
        {
            self.switch_tab(ActiveTab::Settings);
        }
    }

    /// Calm neutral footer: neutral `Good night` (moon, NOT green!), neutral `Ask Claude`,
    /// right side subtle `Quit` with power icon that turns coral-red on hover!
    fn render_instrument_footer(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let (foot, _) = ui.allocate_exact_size(Vec2::new(w, FOOTER_H), Sense::hover());
        ui.painter().rect_filled(
            foot,
            Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 10.0,
                se: 10.0,
            },
            pal.card,
        );
        ui.painter().line_segment(
            [foot.left_top(), foot.right_top()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = foot.center().y;
        let pad_x = 14.0;

        // 1. Calm neutral Good night button (moon icon, neutral surface — NOT bright green!)
        let night_lbl = t("Gute Nacht", "Good night");
        let ng = ui.painter().layout_no_wrap(
            night_lbl.to_string(),
            FontId::proportional(TYPE_SM),
            pal.ink,
        );
        let n_rect = Rect::from_min_size(
            Pos2::new(foot.left() + pad_x, cy - 14.0),
            Vec2::new(ng.size().x + 34.0, 28.0),
        );
        let n_resp = ui
            .interact(n_rect, egui::Id::new("footer_goodnight"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let n_draw = if n_resp.is_pointer_button_down_on() {
            n_rect.shrink(0.6)
        } else {
            n_rect
        };
        let n_bg = if n_resp.hovered() {
            pal.hover
        } else {
            pal.input_ground
        };
        ui.painter().rect(
            n_draw,
            Rounding::same(8.0),
            n_bg,
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        draw_moon_icon(
            ui.painter(),
            Pos2::new(n_draw.left() + 13.0, cy),
            pal.ink_muted,
            n_bg,
        );
        ui.painter()
            .galley(Pos2::new(n_draw.left() + 24.0, cy - ng.size().y * 0.5), ng, pal.ink);
        if n_resp
            .on_hover_text(t(
                "Schlie\u{00df}t die Session ab und zeigt den Beleg",
                "Ends the session and shows the receipt",
            ))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }

        // 2. Neutral Ask Claude toggle button
        let cl_lbl = t("Claude", "Ask Claude");
        let cg = ui.painter().layout_no_wrap(
            cl_lbl.to_string(),
            FontId::proportional(TYPE_SM),
            Color32::PLACEHOLDER,
        );
        let cl_rect = Rect::from_min_size(
            Pos2::new(n_rect.right() + 7.0, cy - 14.0),
            Vec2::new(cg.size().x + 22.0, 28.0),
        );
        let cl_resp = ui
            .interact(cl_rect, egui::Id::new("footer_claude"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let cl_on = self.claude_bar_open;
        let cl_draw = if cl_resp.is_pointer_button_down_on() {
            cl_rect.shrink(0.6)
        } else {
            cl_rect
        };
        ui.painter().rect(
            cl_draw,
            Rounding::same(8.0),
            if cl_on {
                pal.action.gamma_multiply(if pal.is_light { 0.11 } else { 0.16 })
            } else if cl_resp.hovered() {
                pal.hover
            } else {
                pal.input_ground
            },
            Stroke::new(
                1.0_f32,
                if cl_on {
                    pal.action.gamma_multiply(0.55)
                } else {
                    pal.rule_strong
                },
            ),
        );
        ui.painter().galley(
            Pos2::new(cl_draw.left() + 11.0, cy - cg.size().y * 0.5),
            cg,
            if cl_on { pal.action } else { pal.ink },
        );
        if cl_resp
            .on_hover_text(t("Claude-Leiste (Strg+K)", "Claude prompt bar (Ctrl+K)"))
            .clicked()
        {
            self.claude_bar_open = !self.claude_bar_open;
        }

        // 3. Subtle Quit button with power icon — turns coral/red (`pal.danger`) on hover!
        let q_lbl = t("Beenden", "Quit");
        let qg = ui.painter().layout_no_wrap(
            q_lbl.to_string(),
            FontId::proportional(TYPE_SM),
            Color32::PLACEHOLDER,
        );
        let q_w = qg.size().x + 32.0;
        let q_rect = Rect::from_min_size(
            Pos2::new(foot.right() - pad_x - q_w, cy - 14.0),
            Vec2::new(q_w, 28.0),
        );
        let q_resp = ui
            .interact(q_rect, egui::Id::new("footer_quit"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let q_draw = if q_resp.is_pointer_button_down_on() {
            q_rect.shrink(0.6)
        } else {
            q_rect
        };
        let (q_bg, q_border, q_fg) = if q_resp.hovered() {
            (
                pal.danger.gamma_multiply(if pal.is_light { 0.10 } else { 0.15 }),
                pal.danger.gamma_multiply(if pal.is_light { 0.34 } else { 0.42 }),
                pal.danger,
            )
        } else {
            (Color32::TRANSPARENT, Color32::TRANSPARENT, pal.ink_muted)
        };
        if q_resp.hovered() {
            ui.painter()
                .rect(q_draw, Rounding::same(8.0), q_bg, Stroke::new(1.0_f32, q_border));
        }
        draw_power_icon(
            ui.painter(),
            Pos2::new(q_draw.left() + 13.0, cy),
            12.0,
            q_fg,
        );
        ui.painter()
            .galley(Pos2::new(q_draw.left() + 24.0, cy - qg.size().y * 0.5), qg, q_fg);
        if q_resp.clicked() {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    // =========================================================================
    // 2. SILENT TELEMETRY RAIL (490 x 650 — Linear/Raycast Calm, Hairline Zones)
    // =========================================================================
    fn render_flyout_rail(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;

        // Calm Top Bar directly on `pal.ground` (continuous Obsidian/Light surface)
        self.render_rail_topbar(ui, ctx, pal);

        let mut bottom_reserve = RAIL_DOCK_H;
        if claude_active || self.claude_bar_open {
            bottom_reserve += 10.0;
        }
        if self.claude_bar_open {
            bottom_reserve += CLAUDE_BAR_H;
        }
        if claude_active {
            bottom_reserve += CLAUDE_ANSWER_H;
        }
        let body_h = (ui.available_height() - bottom_reserve).max(160.0);

        let mut scroll = egui::ScrollArea::vertical();
        if let Some(y) = self.self_test_scroll {
            scroll = scroll.vertical_scroll_offset(y);
        } else if self.scroll_system_top && self.active_tab == ActiveTab::System {
            self.scroll_system_top = false;
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll
            .max_height(body_h)
            .min_scrolled_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.active_tab == ActiveTab::Live {
                    // Edge-to-edge hairline zones on Now (zero outer card cages!)
                    self.render_tab_live(ui, ctx, pal);
                } else {
                    egui::Frame::none()
                        .inner_margin(Margin {
                            left: 16.0,
                            right: 16.0,
                            top: 12.0,
                            bottom: 10.0,
                        })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            self.render_active_tab_content(ui, ctx, pal);
                        });
                }
            });

        if claude_active || self.claude_bar_open {
            self.render_claude_dock(ui, ctx, pal, claude_active);
        }

        // Bottom 4-Tab Keyboard Dock (`1 Now · 2 History · 3 Network · 4 System`)
        self.render_rail_keyboard_dock(ui, pal);
    }

    fn render_rail_topbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(Vec2::new(w, 42.0), Sense::hover());
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let pad_x = 16.0;

        // Left: Brand mark + "Strom-Widget" + semantic status badge
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 10.0, cy), 20.0, pal);
        let title_g = ui.painter().layout_no_wrap(
            "Strom-Widget".to_string(),
            FontId::proportional(TYPE_MD),
            pal.ink,
        );
        let title_x = bar.left() + pad_x + 28.0;
        let title_w = title_g.size().x;
        ui.painter()
            .galley(Pos2::new(title_x, cy - title_g.size().y * 0.5), title_g, pal.ink);

        let (ic, lbl, fg, bg, border) = self.status_badge_spec(pal);
        let badge_g = ui
            .painter()
            .layout_no_wrap(lbl.clone(), FontId::proportional(TYPE_SM), fg);
        let badge_w = 14.0 + 11.0 + 4.5 + badge_g.size().x;
        let badge_rect = Rect::from_min_size(
            Pos2::new(title_x + title_w + 8.0, cy - 11.0),
            Vec2::new(badge_w, 22.0),
        );
        let mut badge_ui = ui.new_child(egui::UiBuilder::new().max_rect(badge_rect));
        let badge_resp = draw_status_badge(&mut badge_ui, ic, &lbl, fg, bg, border);
        if let Some(tip) = self.status_badge_tooltip() {
            badge_resp.on_hover_text(tip);
        }

        // Right controls: compact `Receipt`/`Beleg` moon button, `⚙` Settings, Pin, Quit, Close
        let btn = 26.0;
        let close_rect = Rect::from_min_size(
            Pos2::new(bar.right() - pad_x - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );
        let quit_rect = close_rect.translate(Vec2::new(-btn - 3.0, 0.0));
        let pin_rect = quit_rect.translate(Vec2::new(-btn - 3.0, 0.0));
        let gear_rect = pin_rect.translate(Vec2::new(-btn - 3.0, 0.0));

        // Compact moon Receipt / Beleg button left of gear
        let rec_lbl = t("Beleg", "Receipt");
        let rg = ui.painter().layout_no_wrap(
            rec_lbl.to_string(),
            FontId::proportional(TYPE_XS),
            pal.ink,
        );
        let rec_w = rg.size().x + 28.0;
        let rec_rect = Rect::from_min_size(
            Pos2::new(gear_rect.left() - 6.0 - rec_w, cy - 12.5),
            Vec2::new(rec_w, 25.0),
        );
        let rec_resp = ui
            .interact(rec_rect, egui::Id::new("rail_receipt_btn"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let rec_draw = if rec_resp.is_pointer_button_down_on() {
            rec_rect.shrink(0.5)
        } else {
            rec_rect
        };
        let rec_bg = if rec_resp.hovered() {
            pal.hover
        } else {
            pal.input_ground
        };
        ui.painter().rect(
            rec_draw,
            Rounding::same(6.0),
            rec_bg,
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        draw_moon_icon(
            ui.painter(),
            Pos2::new(rec_draw.left() + 11.0, cy),
            pal.ink_muted,
            rec_bg,
        );
        ui.painter().galley(
            Pos2::new(rec_draw.left() + 21.0, cy - rg.size().y * 0.5),
            rg,
            pal.ink,
        );
        if rec_resp
            .on_hover_text(t("Gute-Nacht-Beleg anzeigen", "Show Good-night receipt"))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }

        // Settings gear
        let gear_on = self.active_tab == ActiveTab::Settings;
        let gear_resp = icon_button(ui, gear_rect, "rail_gear_btn", pal, gear_on);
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
            .on_hover_text(format!(
                "{} ({})",
                t("Einstellungen", "Settings"),
                settings_key
            ))
            .clicked()
        {
            self.switch_tab(ActiveTab::Settings);
        }

        // Subtle Quit icon button (turns coral-red on hover!)
        let quit_resp = ui
            .interact(quit_rect, egui::Id::new("rail_quit_btn"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if quit_resp.hovered() {
            ui.painter().rect(
                quit_rect,
                Rounding::same(7.0),
                pal.danger.gamma_multiply(if pal.is_light { 0.11 } else { 0.16 }),
                Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.42)),
            );
        }
        draw_power_icon(
            ui.painter(),
            quit_rect.center(),
            12.0,
            if quit_resp.hovered() {
                pal.danger
            } else {
                pal.ink_muted
            },
        );
        if quit_resp
            .on_hover_text(t("Strom-Widget beenden", "Quit Strom-Widget"))
            .clicked()
        {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }

        // Pin + Close
        self.render_pin_and_close(ui, ctx, pal, pin_rect, close_rect);
    }

    fn render_rail_keyboard_dock(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let w = ui.available_width();
        let (dock, _) = ui.allocate_exact_size(Vec2::new(w, RAIL_DOCK_H), Sense::hover());
        ui.painter().rect_filled(
            dock,
            Rounding {
                nw: 0.0,
                ne: 0.0,
                sw: 10.0,
                se: 10.0,
            },
            pal.card,
        );
        ui.painter().line_segment(
            [dock.left_top(), dock.right_top()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let mut tabs: Vec<(ActiveTab, &str, &str)> = vec![
            (ActiveTab::Live, "1", t("Jetzt", "Now")),
            (ActiveTab::Sessions, "2", t("Verlauf", "History")),
        ];
        if self.settings.sys_addon {
            tabs.push((ActiveTab::Net, "3", t("Netz", "Network")));
            tabs.push((ActiveTab::System, "4", "System"));
        } else {
            tabs.push((ActiveTab::Settings, "3", t("Einstellungen", "Settings")));
        }

        let shown = match self.active_tab {
            ActiveTab::Spikes => ActiveTab::Live,
            ActiveTab::Summary => ActiveTab::Sessions,
            other => other,
        };

        let pad_x = 12.0;
        let gap = 5.0;
        let n = tabs.len().max(1) as f32;
        let cell_w = ((dock.width() - pad_x * 2.0 - gap * (n - 1.0)) / n).max(40.0);
        let cell_h = 28.0;
        let cell_y = dock.center().y - cell_h * 0.5;

        for (i, (tab_id, num, label)) in tabs.into_iter().enumerate() {
            let is_on = shown == tab_id;
            let rect = Rect::from_min_size(
                Pos2::new(dock.left() + pad_x + i as f32 * (cell_w + gap), cell_y),
                Vec2::new(cell_w, cell_h),
            );
            let resp = ui
                .interact(rect, egui::Id::new(("rail_dock", num)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let draw_r = if resp.is_pointer_button_down_on() {
                rect.shrink(0.5)
            } else {
                rect
            };
            if is_on {
                ui.painter().rect(
                    draw_r,
                    Rounding::same(8.0),
                    pal.input_ground,
                    Stroke::new(1.0_f32, pal.action.gamma_multiply(0.55)),
                );
            } else if resp.hovered() {
                ui.painter().rect_filled(draw_r, Rounding::same(8.0), pal.hover);
            }

            let num_g = ui.painter().layout_no_wrap(
                num.to_string(),
                FontId::monospace(TYPE_XS),
                if is_on { pal.action } else { pal.ink_faint },
            );
            let lbl_g = ui.painter().layout_no_wrap(
                label.to_string(),
                FontId::proportional(TYPE_SM),
                if is_on || resp.hovered() {
                    pal.ink
                } else {
                    pal.ink_muted
                },
            );
            let inner_w = num_g.size().x + 5.0 + lbl_g.size().x;
            let sx = draw_r.center().x - inner_w * 0.5;
            let cy = draw_r.center().y;
            let num_w = num_g.size().x;
            ui.painter().galley(
                Pos2::new(sx, cy - num_g.size().y * 0.5),
                num_g,
                if is_on { pal.action } else { pal.ink_faint },
            );
            ui.painter().galley(
                Pos2::new(sx + num_w + 5.0, cy - lbl_g.size().y * 0.5),
                lbl_g,
                if is_on || resp.hovered() {
                    pal.ink
                } else {
                    pal.ink_muted
                },
            );
            if resp.clicked() {
                self.switch_tab(tab_id);
            }
        }
    }

    // =========================================================================
    // 3. ULTRAWIDE COCKPIT (730 x 500 — 2-Column Zero-Scroll!)
    // =========================================================================
    fn render_flyout_cockpit(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;

        // Compact 44 px Command Topbar with inline center tabs & quiet `1-5 · Esc` hint pill
        self.render_cockpit_topbar(ui, ctx, pal);

        let mut bottom_reserve = 0.0;
        if claude_active || self.claude_bar_open {
            bottom_reserve += 10.0;
        }
        if self.claude_bar_open {
            bottom_reserve += CLAUDE_BAR_H;
        }
        if claude_active {
            bottom_reserve += CLAUDE_ANSWER_H;
        }
        let body_h = (ui.available_height() - bottom_reserve).max(160.0);

        let mut scroll = egui::ScrollArea::vertical();
        if let Some(y) = self.self_test_scroll {
            scroll = scroll.vertical_scroll_offset(y);
        } else if self.scroll_system_top && self.active_tab == ActiveTab::System {
            self.scroll_system_top = false;
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        scroll
            .max_height(body_h)
            .min_scrolled_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::none()
                    .inner_margin(Margin {
                        left: 14.0,
                        right: 14.0,
                        top: 12.0,
                        bottom: 10.0,
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        self.render_active_tab_content(ui, ctx, pal);
                    });
            });

        if claude_active || self.claude_bar_open {
            self.render_claude_dock(ui, ctx, pal, claude_active);
        }
    }

    fn render_cockpit_topbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let h = 44.0;
        let (bar, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        ui.painter().rect_filled(
            bar,
            Rounding {
                nw: 10.0,
                ne: 10.0,
                sw: 0.0,
                se: 0.0,
            },
            pal.card,
        );
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let pad_x = 14.0;

        // Left: 20px Blitz-Monolith mark + "Strom-Widget"
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 10.0, cy), 20.0, pal);
        ui.painter().text(
            Pos2::new(bar.left() + pad_x + 28.0, cy),
            egui::Align2::LEFT_CENTER,
            "Strom-Widget",
            FontId::proportional(TYPE_MD),
            pal.ink,
        );

        // Right controls:
        // - On Overview (Live), keep the topbar ultra-calm: static shortcut hint (`1-5 · Esc` or
        //   `1-3 · Esc`) + Pin + Close (Good night / Claude / Quit live in the right column).
        // - On secondary tabs, expose compact Good night, Claude, and Quit controls directly in the
        //   topbar so every action stays reachable without returning to Overview.
        let btn = 26.0;
        let close_rect = Rect::from_min_size(
            Pos2::new(bar.right() - pad_x - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );
        let (pin_rect, right_controls_left) = if self.active_tab == ActiveTab::Live {
            let pin_r = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));
            let tab_range = if self.settings.sys_addon {
                "1\u{2013}5"
            } else {
                "1\u{2013}3"
            };
            let hint_txt = format!("{} \u{00b7} Esc", tab_range);
            let hg = ui.painter().layout_no_wrap(
                hint_txt,
                FontId::monospace(TYPE_XS),
                pal.ink_faint,
            );
            let hw = hg.size().x + 12.0;
            let hint_rect = Rect::from_min_size(
                Pos2::new(pin_r.left() - 8.0 - hw, cy - 10.5),
                Vec2::new(hw, 21.0),
            );
            ui.painter().rect(
                hint_rect,
                Rounding::same(5.0),
                pal.input_ground,
                Stroke::new(1.0_f32, pal.rule),
            );
            ui.painter()
                .galley(hint_rect.center() - hg.size() * 0.5, hg, pal.ink_faint);
            ui.interact(hint_rect, egui::Id::new("cockpit_kbd_hint"), Sense::hover())
                .on_hover_text(tr!(
                    "Tasten: {} Tabs \u{00b7} Strg+K Claude \u{00b7} Esc Einklappen",
                    "Shortcuts: {} tabs \u{00b7} Ctrl+K Claude \u{00b7} Esc collapse",
                    tab_range
                ));
            (pin_r, hint_rect.left())
        } else {
            let quit_rect = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));
            let pin_r = quit_rect.translate(Vec2::new(-btn - 4.0, 0.0));
            let moon_rect = pin_r.translate(Vec2::new(-btn - 4.0, 0.0));

            // Compact Quit button (turns coral-red on hover)
            let quit_resp = ui
                .interact(quit_rect, egui::Id::new("cockpit_hdr_quit"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            if quit_resp.hovered() {
                ui.painter().rect(
                    quit_rect,
                    Rounding::same(7.0),
                    pal.danger.gamma_multiply(if pal.is_light { 0.11 } else { 0.16 }),
                    Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.42)),
                );
            }
            draw_power_icon(
                ui.painter(),
                quit_rect.center(),
                12.0,
                if quit_resp.hovered() {
                    pal.danger
                } else {
                    pal.ink_muted
                },
            );
            if quit_resp
                .on_hover_text(t("Strom-Widget beenden", "Quit Strom-Widget"))
                .clicked()
            {
                self.shutdown_cleanly();
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }

            // Compact Good night / Receipt icon button
            let moon_resp = icon_button(ui, moon_rect, "cockpit_hdr_night", pal, false);
            let moon_bg = if moon_resp.hovered() {
                pal.hover
            } else {
                pal.card
            };
            draw_moon_icon(
                ui.painter(),
                moon_rect.center(),
                if moon_resp.hovered() {
                    pal.ink
                } else {
                    pal.ink_muted
                },
                moon_bg,
            );
            if moon_resp
                .on_hover_text(t(
                    "Gute Nacht: Session abschlie\u{00df}en & Beleg zeigen",
                    "Good night: end session & show receipt",
                ))
                .clicked()
            {
                self.trigger_goodnight(ctx);
            }

            // Explicit Claude toggle pill button
            let cl_on = self.claude_bar_open;
            let cg = ui.painter().layout_no_wrap(
                "Claude".to_string(),
                FontId::proportional(TYPE_XS),
                if cl_on { pal.action } else { pal.ink },
            );
            let cw = cg.size().x + 14.0;
            let cl_rect = Rect::from_min_size(
                Pos2::new(moon_rect.left() - 6.0 - cw, cy - 11.0),
                Vec2::new(cw, 22.0),
            );
            let cl_resp = ui
                .interact(cl_rect, egui::Id::new("cockpit_hdr_claude"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            ui.painter().rect(
                cl_rect,
                Rounding::same(6.0),
                if cl_on {
                    pal.action.gamma_multiply(if pal.is_light { 0.11 } else { 0.16 })
                } else if cl_resp.hovered() {
                    pal.hover
                } else {
                    pal.input_ground
                },
                Stroke::new(
                    1.0_f32,
                    if cl_on {
                        pal.action.gamma_multiply(0.55)
                    } else {
                        pal.rule_strong
                    },
                ),
            );
            ui.painter().galley(
                cl_rect.center() - cg.size() * 0.5,
                cg,
                if cl_on { pal.action } else { pal.ink },
            );
            if cl_resp
                .on_hover_text(t("Claude-Leiste (Strg+K)", "Claude prompt bar (Ctrl+K)"))
                .clicked()
            {
                self.claude_bar_open = !self.claude_bar_open;
            }

            (pin_r, cl_rect.left())
        };

        // Center inline tabs (`Overview · History · Network · System [N] · [Receipt] · ⚙`)
        let port_count = self.sys_view.all_ports.len();
        let unseen = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.unseen()
        };
        let mut tabs: Vec<(ActiveTab, &str, Option<usize>, &str)> = vec![
            (
                ActiveTab::Live,
                t("\u{00dc}bersicht", "Overview"),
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
        if self.active_tab == ActiveTab::Summary || self.active_summary.is_some() {
            tabs.push((ActiveTab::Summary, t("Beleg", "Receipt"), None, ""));
        }

        let shown = match self.active_tab {
            ActiveTab::Spikes => ActiveTab::Live,
            other => other,
        };

        // Pre-measure center tabs + gear so the strip is perfectly centered in the topbar
        let tab_specs: Vec<_> = tabs
            .into_iter()
            .map(|(id, title, badge, key)| {
                let tg = ui.painter().layout_no_wrap(
                    title.to_string(),
                    FontId::proportional(TYPE_SM),
                    Color32::PLACEHOLDER,
                );
                let bg = badge.map(|n| {
                    ui.painter()
                        .layout_no_wrap(n.to_string(), FontId::monospace(TYPE_XS), pal.action)
                });
                let bw = bg.as_ref().map(|g| g.size().x + 12.0).unwrap_or(0.0);
                let tw = tg.size().x + bw + 18.0;
                (id, title, key, tg, bg, tw)
            })
            .collect();
        let gear_w = 28.0;
        let total_tabs_w: f32 = tab_specs.iter().map(|s| s.5).sum::<f32>() + 4.0 + gear_w;
        let min_x = bar.left() + 142.0;
        let max_x = (right_controls_left - 10.0 - total_tabs_w).max(min_x);
        let mut tx = (bar.center().x - total_tabs_w * 0.5).clamp(min_x, max_x);

        for (tab_id, title, key_hint, tg, bg, tw) in tab_specs {
            let is_on = shown == tab_id;
            let tab_rect = Rect::from_min_size(Pos2::new(tx, bar.top()), Vec2::new(tw, h));
            let resp = ui
                .interact(tab_rect, egui::Id::new(("cockpit_tab", title)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let col = if is_on || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let text_x = tab_rect.left() + 9.0;
            let title_w = tg.size().x;
            ui.painter()
                .galley(Pos2::new(text_x, cy - tg.size().y * 0.5), tg, col);

            if let Some(bg_g) = bg {
                let bw = bg_g.size().x + 8.0;
                let bh = 16.0;
                let br = Rect::from_min_size(
                    Pos2::new(text_x + title_w + 4.0, cy - bh * 0.5),
                    Vec2::new(bw, bh),
                );
                ui.painter().rect(
                    br,
                    Rounding::same(8.0),
                    pal.input_ground,
                    Stroke::new(1.0_f32, pal.rule),
                );
                ui.painter()
                    .galley(br.center() - bg_g.size() * 0.5, bg_g, pal.action);
            }

            if is_on {
                let ul = Rect::from_min_max(
                    Pos2::new(tab_rect.left() + 6.0, bar.bottom() - 2.0),
                    Pos2::new(tab_rect.right() - 6.0, bar.bottom()),
                );
                ui.painter().rect_filled(ul, Rounding::same(1.0), pal.action);
            }

            let tip = if key_hint.is_empty() {
                title.to_string()
            } else {
                format!("{} ({})", title, key_hint)
            };
            if resp.on_hover_text(tip).clicked() {
                self.switch_tab(tab_id);
            }
            tx += tw;
        }

        // Settings gear right beside center tabs (single underline indicator matching sibling tabs)
        let gear_on = self.active_tab == ActiveTab::Settings;
        let gear_rect = Rect::from_min_size(Pos2::new(tx + 4.0, cy - 14.0), Vec2::splat(28.0));
        let gear_resp = icon_button(ui, gear_rect, "cockpit_gear_btn", pal, false);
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
        if gear_on {
            let ul = Rect::from_min_max(
                Pos2::new(gear_rect.left() + 2.0, bar.bottom() - 2.0),
                Pos2::new(gear_rect.right() - 2.0, bar.bottom()),
            );
            ui.painter().rect_filled(ul, Rounding::same(1.0), pal.action);
        }
        let settings_key = if self.settings.sys_addon { "5" } else { "3" };
        if gear_resp
            .on_hover_text(format!("{} ({})", t("Einstellungen", "Settings"), settings_key))
            .clicked()
        {
            self.switch_tab(ActiveTab::Settings);
        }

        // Pin + Close
        self.render_pin_and_close(ui, ctx, pal, pin_rect, close_rect);
    }

    // =========================================================================
    // SHARED HELPERS (Pin/Close, Tab Dispatcher, Claude Dock)
    // =========================================================================
    fn render_pin_and_close(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        pin_rect: Rect,
        close_rect: Rect,
    ) {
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
    }

    fn render_active_tab_content(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        match self.active_tab {
            ActiveTab::Live => self.render_tab_live(ui, ctx, pal),
            ActiveTab::Spikes => self.render_tab_spikes(ui, pal),
            ActiveTab::Sessions => self.render_tab_sessions(ui, pal),
            ActiveTab::Net => self.render_tab_net(ui, pal),
            ActiveTab::System => self.render_tab_system(ui, ctx, pal),
            ActiveTab::Settings => self.render_tab_settings(ui, ctx, pal),
            ActiveTab::Summary => self.render_tab_summary(ui, pal),
        }
    }

    fn render_claude_dock(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        let w = ui.available_width();
        let (sep, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
        ui.painter().line_segment(
            [sep.left_center(), sep.right_center()],
            Stroke::new(1.0_f32, pal.rule),
        );
        egui::Frame::none()
            .fill(pal.ground)
            .inner_margin(Margin::symmetric(14.0, 6.0))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if claude_active {
                    self.render_claude_answer_box(ui, ctx, pal);
                }
                if self.claude_bar_open {
                    self.render_claude_prompt_bar(ui, pal);
                }
            });
    }
}
