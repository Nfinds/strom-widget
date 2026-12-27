//! Unified Nativ+ expanded flyout shell architectures:
//! 1. `SkinLayout::Pulse` (`596 x 536`): `42 px` Pulse overview topbar + Bento overview (or shared
//!    `42 px` drill-down topbar for secondary tabs) + optional Claude dock.
//! 2. `SkinLayout::Horizon` (`804 x 316` overview / `804 x 520` drill-down): `38 px` Horizon
//!    panorama topbar with inline alert/battery pill + edge-to-edge 3-column overview (or shared
//!    `42 px` drill-down topbar for secondary tabs) + optional Claude dock.
//! 3. `SkinLayout::Label` (`460 x 740`): Preserved EU Energy Label A-G with icon tab bar and flat
//!    hover-ghost footer (`Good night` + `Ask Claude` | hover-red `Quit`).

use crate::claude::ClaudeStatus;
use crate::format::{fmt_dec, fmt_money_ct};
use crate::i18n::t;
use crate::theme::{
    draw_battery_icon, draw_bolt_icon, draw_brand_mark, draw_calendar_icon, draw_close_icon,
    draw_cpu_icon, draw_gear_icon, draw_moon_icon, draw_pin_icon, draw_power_icon, draw_pulse_icon,
    draw_top_sheen, draw_warn_triangle_icon, draw_wave_icon, font_semi, font_ui, skin_layout,
    SkinLayout, ThemePalette, RADIUS_CONTROL, RADIUS_PILL, RADIUS_WINDOW, TYPE_MD, TYPE_SM,
    TYPE_XS,
};
use crate::ui::live::psu_rating_label;
use crate::ui::overview::{render_drilldown_topbar, render_layout_switch_pill};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, Margin, Pos2, Rect, Rounding, Sense, Stroke, Vec2, ViewportCommand,
};

/// Height of the footer row in vertical Pulse / Label skins.
const FOOTER_H: f32 = 42.0;
/// Chrome overhead of `render_claude_dock` (`1 px` top hairline + `6+6 px` vertical margins + `3 px` slack).
const CLAUDE_DOCK_OVERHEAD_H: f32 = 16.0;
/// Gap inserted between answer area and prompt bar when both are visible.
const CLAUDE_DOCK_GAP_H: f32 = 4.0;
/// Quick questions and input line of the Claude bar.
const CLAUDE_BAR_H: f32 = 68.0;
/// Scroll-capped answer/error area of the Claude bar (`8` pad + `28` hdr + `55` scroll + `9` footer + `6` slack).
const CLAUDE_ANSWER_H: f32 = 106.0;

pub(crate) fn claude_dock_reserve(claude_active: bool, claude_bar_open: bool) -> f32 {
    if !claude_active && !claude_bar_open {
        return 0.0;
    }
    let mut h = CLAUDE_DOCK_OVERHEAD_H;
    if claude_active {
        h += CLAUDE_ANSWER_H;
    }
    if claude_bar_open {
        h += CLAUDE_BAR_H;
    }
    if claude_active && claude_bar_open {
        h += CLAUDE_DOCK_GAP_H;
    }
    h
}

/// Square borderless icon button (>= 26 px hit target): transparent at rest, `pal.hover` with
/// `RADIUS_CONTROL` on hover, soft emerald tint when toggled `on`.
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
        let draw_rect = if pressed { rect.shrink(0.6) } else { rect };
        let fill = if pressed {
            pal.hover.gamma_multiply(0.85)
        } else if on {
            pal.action
                .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 })
        } else {
            pal.hover
        };
        ui.painter()
            .rect_filled(draw_rect, Rounding::same(RADIUS_CONTROL), fill);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_CONTROL),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    resp
}

/// Flat borderless hover-ghost footer button matching `ui::flat_action_button` & hover-card
/// footer actions (`Open Live` / `View history`), with an optional leading monochrome vector icon.
#[allow(clippy::too_many_arguments)]
fn flat_icon_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: &str,
    label: &str,
    pal: &ThemePalette,
    active: bool,
    danger_hover: bool,
    draw_icon: impl FnOnce(&egui::Painter, Pos2, Color32, Color32),
) -> egui::Response {
    let resp = ui
        .interact(rect, egui::Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    let draw_rect = if resp.is_pointer_button_down_on() {
        rect.shrink(0.5)
    } else {
        rect
    };

    let bg = if active {
        pal.action
            .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 })
    } else if hovered {
        if danger_hover {
            pal.danger
                .gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
        } else {
            pal.hover
        }
    } else {
        Color32::TRANSPARENT
    };
    let fg = if active {
        pal.action
    } else if hovered {
        if danger_hover {
            pal.danger
        } else {
            pal.ink
        }
    } else {
        pal.ink_muted
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(draw_rect, Rounding::same(RADIUS_CONTROL), bg);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_CONTROL),
            Stroke::new(1.0_f32, pal.action),
        );
    }

    let cy = draw_rect.center().y;
    let icon_bg = if bg == Color32::TRANSPARENT {
        pal.ground
    } else {
        bg
    };
    draw_icon(ui.painter(), Pos2::new(draw_rect.left() + 13.0, cy), fg, icon_bg);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_ui(TYPE_SM), fg);
    ui.painter()
        .galley(Pos2::new(draw_rect.left() + 24.0, cy - galley.size().y * 0.5), galley, fg);
    resp
}

/// Flat borderless text-only hover-ghost button with exact caller-supplied `rect` and `font_ui(TYPE_SM)`
/// so sibling footer buttons never jump vertically or change font weight on toggle.
fn flat_text_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: &str,
    label: &str,
    pal: &ThemePalette,
    active: bool,
) -> egui::Response {
    let resp = ui
        .interact(rect, egui::Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered() || resp.is_pointer_button_down_on();
    let draw_rect = if resp.is_pointer_button_down_on() {
        rect.shrink(0.5)
    } else {
        rect
    };
    let (bg, fg) = if active {
        (
            pal.action
                .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 }),
            pal.action,
        )
    } else if hovered {
        (pal.hover, pal.ink)
    } else {
        (Color32::TRANSPARENT, pal.ink_muted)
    };
    if bg != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(draw_rect, Rounding::same(RADIUS_CONTROL), bg);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(RADIUS_CONTROL),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_ui(TYPE_SM), fg);
    ui.painter()
        .galley(draw_rect.center() - galley.size() * 0.5, galley, fg);
    resp
}

/// Computes horizontal widths & padding for a single-row tab bar so all German tabs
/// (including `Beleg` and 3-digit counter badges) stay strictly within `max_w`.
fn fit_tab_widths(
    base_icon_w: f32,
    text_widths: &[f32],
    badge_widths: &[f32],
    max_w: f32,
) -> (f32, f32, f32, Vec<f32>) {
    // Natural comfortable spacing first: pad_l=8, icon_gap=4, pad_r=7
    let (mut pad_l, mut icon_gap, mut pad_r) = (8.0_f32, 4.0_f32, 7.0_f32);
    let calc = |pl: f32, ig: f32, pr: f32| -> Vec<f32> {
        text_widths
            .iter()
            .zip(badge_widths.iter())
            .map(|(&tw, &bw)| pl + base_icon_w + ig + tw + bw + pr)
            .collect()
    };
    let mut widths = calc(pad_l, icon_gap, pad_r);
    let mut total: f32 = widths.iter().sum();
    if total > max_w && !widths.is_empty() {
        let excess = total - max_w;
        let per_tab = (excess / widths.len() as f32).max(0.0);
        // Shrink horizontal chrome cleanly down to crisp readable bounds before touching text.
        let shrink_pl = (pad_l - 4.0).min(per_tab * 0.35);
        let shrink_ig = (icon_gap - 2.5).min(per_tab * 0.25);
        let shrink_pr = (pad_r - 3.5).min(per_tab * 0.40);
        pad_l -= shrink_pl;
        icon_gap -= shrink_ig;
        pad_r -= shrink_pr;
        widths = calc(pad_l, icon_gap, pad_r);
        total = widths.iter().sum();
        // Final overflow guard (e.g. 3-digit port badges > 99): proportionally scale down
        // so tabs never collide with the right-hand Settings gear button.
        if total > max_w && max_w > 0.0 {
            let scale = (max_w / total).clamp(0.4, 1.0);
            for w in &mut widths {
                *w *= scale;
            }
        }
    }
    (pad_l, icon_gap, pad_r, widths)
}

impl StromWidgetApp {
    pub(crate) fn render_expanded_flyout(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let avail = ui.available_rect_before_wrap();
        draw_top_sheen(ui.painter(), avail, RADIUS_WINDOW, pal.top_sheen);

        let claude_active = !matches!(
            *self.claude_status.lock().unwrap_or_else(|e| e.into_inner()),
            ClaudeStatus::Idle
        );

        match skin_layout(&self.settings.theme) {
            SkinLayout::Pulse => self.render_flyout_pulse(ui, ctx, pal, claude_active),
            SkinLayout::Horizon => self.render_flyout_horizon(ui, ctx, pal, claude_active),
            SkinLayout::Label => self.render_flyout_instrument(ui, ctx, pal, claude_active),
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

        // Top Bar (42 px seamlessly on pal.ground): brand mark + title + adaptive live pill + status + Pin + Close
        self.render_instrument_topbar(ui, ctx, pal);

        // Single-Row Tab Bar (36 px seamlessly on pal.ground) with vector micro-icons + 2 px emerald underline
        self.render_instrument_tabbar(ui, pal);

        // Compute remaining scroll height above optional Claude bar + 42 px Footer
        let bottom_reserve = FOOTER_H + claude_dock_reserve(claude_active, self.claude_bar_open);
        let body_h = (ui.available_height() - bottom_reserve).max(80.0);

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

        // Flat Hover-Card Footer (`Good night` + `Ask Claude` | hover-red `Quit`)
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
        // Seamless on `pal.ground`, separated by a calm 1 px hairline.
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let pad_x = 14.0;

        // Left: 20px Blitz-Monolith mark + "Strom-Widget" in SemiBold
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 10.0, cy), 20.0, pal);
        let title_g = ui.painter().layout_no_wrap(
            "Strom-Widget".to_string(),
            font_semi(TYPE_MD),
            pal.ink,
        );
        let title_x = bar.left() + pad_x + 28.0;
        let title_w = title_g.size().x;
        ui.painter()
            .galley(Pos2::new(title_x, cy - title_g.size().y * 0.5), title_g, pal.ink);

        // Right controls: Close, Pin, quiet status dot + label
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
            .layout_no_wrap(lbl.clone(), font_ui(TYPE_XS), pal.ink_muted);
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
        // Soft borderless `RADIUS_PILL` with SemiBold watts + UI unit/cost.
        if self.active_tab != ActiveTab::Live {
            let pill_left = title_x + title_w + 8.0;
            let max_pill_w = badge_rect.left() - pill_left - 8.0;
            if max_pill_w >= 64.0 {
                let watts = self.reading.watts;
                let ct_h = (watts / 1000.0) * self.settings.price_ct;
                let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
                let (watt_txt, tail_txt) = if self.has_real_reading || watts > 0.0 {
                    (format!("{:.0}", watts), format!(" W \u{00b7} {}/h", fmt_money_ct(ct_h)))
                } else {
                    ("\u{2013}".to_string(), " W".to_string())
                };
                let watt_col = if alert { pal.danger } else { pal.ink };
                let wg = ui
                    .painter()
                    .layout_no_wrap(watt_txt, font_semi(TYPE_XS), watt_col);
                let tg = ui
                    .painter()
                    .layout_no_wrap(tail_txt, font_ui(TYPE_XS), pal.ink_muted);
                let inner_w = wg.size().x + tg.size().x;
                let pw = (inner_w + 16.0).min(max_pill_w);
                let pill_rect =
                    Rect::from_min_size(Pos2::new(pill_left, cy - 10.5), Vec2::new(pw, 21.0));
                let pill_resp = ui
                    .interact(pill_rect, egui::Id::new("hdr_compact_live_pill"), Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                let p_bg = if alert {
                    pal.danger
                        .gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
                } else if pill_resp.hovered() {
                    pal.hover
                } else {
                    pal.input_ground
                };
                ui.painter()
                    .rect_filled(pill_rect, Rounding::same(RADIUS_PILL), p_bg);
                let clip = pill_rect.shrink2(Vec2::new(6.0, 0.0));
                let sx = pill_rect.left() + 8.0;
                let ww = wg.size().x;
                let wh = wg.size().y;
                let th = tg.size().y;
                ui.painter().with_clip_rect(clip).galley(
                    Pos2::new(sx, cy - wh * 0.5),
                    wg,
                    watt_col,
                );
                ui.painter().with_clip_rect(clip).galley(
                    Pos2::new(sx + ww, cy - th * 0.5),
                    tg,
                    pal.ink_muted,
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
        // Seamless on `pal.ground`, separated by a calm 1 px hairline.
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
            Pos2::new(bar.right() - 12.0 - 28.0, cy - 14.0),
            Vec2::splat(28.0),
        );
        let tabs_left = bar.left() + 8.0;
        let max_tabs_w = (gear_rect.left() - 4.0 - tabs_left).max(120.0);

        // Pre-measure every tab (including active SemiBold & 2-digit badges) so all 5 DE tabs
        // including `Beleg` fit inside 460 pt with zero clipping.
        let prepared: Vec<_> = tabs
            .into_iter()
            .map(|(tab_id, icon, title, badge, key_hint)| {
                let is_on = shown == tab_id;
                let title_font = if is_on {
                    font_semi(TYPE_SM)
                } else {
                    font_ui(TYPE_SM)
                };
                let title_g = ui
                    .painter()
                    .layout_no_wrap(title.to_string(), title_font, Color32::PLACEHOLDER);
                let title_w = title_g.size().x;
                let badge_g = badge.map(|n| {
                    ui.painter()
                        .layout_no_wrap(n.to_string(), font_semi(TYPE_XS), pal.action)
                });
                let badge_w = badge_g.as_ref().map(|g| g.size().x + 11.0).unwrap_or(0.0);
                (tab_id, icon, title, key_hint, is_on, title_g, title_w, badge_g, badge_w)
            })
            .collect();

        let text_ws: Vec<f32> = prepared.iter().map(|p| p.6).collect();
        let badge_ws: Vec<f32> = prepared.iter().map(|p| p.8).collect();
        let (pad_l, icon_gap, _pad_r, tab_ws) = fit_tab_widths(11.5, &text_ws, &badge_ws, max_tabs_w);

        let mut tx = tabs_left;
        let tabs_clip = Rect::from_min_max(
            Pos2::new(tabs_left, bar.top()),
            Pos2::new(gear_rect.left() - 2.0, bar.bottom()),
        );
        for (p, tab_w) in prepared.into_iter().zip(tab_ws) {
            let (tab_id, icon, title, key_hint, is_on, title_g, title_w, badge_g, _badge_w) = p;
            let tab_rect = Rect::from_min_size(Pos2::new(tx, bar.top()), Vec2::new(tab_w, h));
            let resp = ui
                .interact(tab_rect, egui::Id::new(("inst_tab", title)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let col = if is_on || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };

            let clipped = ui.painter().with_clip_rect(tab_rect.intersect(tabs_clip));
            let ic_center = Pos2::new(tab_rect.left() + pad_l + 5.75, cy);
            match icon {
                TabIcon::Bolt => draw_bolt_icon(&clipped, ic_center, 11.5, col),
                TabIcon::Calendar => draw_calendar_icon(&clipped, ic_center, 11.5, col),
                TabIcon::Pulse => draw_pulse_icon(&clipped, ic_center, 11.5, col),
                TabIcon::Cpu => draw_cpu_icon(&clipped, ic_center, 11.5, col),
                TabIcon::Moon => draw_moon_icon(&clipped, ic_center, col, pal.ground),
            }

            let text_x = tab_rect.left() + pad_l + 11.5 + icon_gap;
            clipped.galley(Pos2::new(text_x, cy - title_g.size().y * 0.5), title_g, col);

            if let Some(bg_g) = badge_g {
                let bw = bg_g.size().x + 8.0;
                let bh = 16.0;
                let br = Rect::from_min_size(
                    Pos2::new(text_x + title_w + 3.0, cy - bh * 0.5),
                    Vec2::new(bw, bh),
                );
                // Borderless soft pill badge matching hover-card aesthetic.
                clipped.rect_filled(br, Rounding::same(RADIUS_PILL), pal.input_ground);
                clipped.galley(br.center() - bg_g.size() * 0.5, bg_g, pal.action);
            }

            if is_on {
                let ul = Rect::from_min_max(
                    Pos2::new(tab_rect.left() + 6.0, bar.bottom() - 2.0),
                    Pos2::new((tab_rect.right() - 6.0).min(tabs_clip.right()), bar.bottom()),
                );
                clipped.rect_filled(ul, Rounding::same(1.0), pal.action);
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

    /// Flat hover-card-style footer on `pal.ground` over a `1 px` `pal.rule` hairline:
    /// borderless ghost `Good night` (moon) and `Ask Claude` on the left, hover-red `Quit` on the right.
    fn render_instrument_footer(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let (foot, _) = ui.allocate_exact_size(Vec2::new(w, FOOTER_H), Sense::hover());
        // Seamless on `pal.ground`, separated by a calm 1 px hairline.
        ui.painter().line_segment(
            [foot.left_top(), foot.right_top()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = foot.center().y;
        let pad_x = 10.0;
        let btn_h = 28.0;

        // 1. Flat ghost `Gute Nacht` / `Good night` button (moon icon, transparent at rest)
        let night_lbl = t("Gute Nacht", "Good night");
        let ng_w = ui
            .painter()
            .layout_no_wrap(night_lbl.to_string(), font_ui(TYPE_SM), Color32::PLACEHOLDER)
            .size()
            .x;
        let n_rect = Rect::from_min_size(
            Pos2::new(foot.left() + pad_x, cy - btn_h * 0.5),
            Vec2::new(ng_w + 34.0, btn_h),
        );
        let n_resp = flat_icon_button(
            ui,
            n_rect,
            "footer_goodnight",
            night_lbl,
            pal,
            false,
            false,
            draw_moon_icon,
        );
        if n_resp
            .on_hover_text(t(
                "Schlie\u{00df}t die Session ab und zeigt den Beleg",
                "Ends the session and shows the receipt",
            ))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }

        // 2. Flat ghost `Claude fragen` / `Ask Claude` button (uniform 28 px height & `font_ui(TYPE_SM)`)
        let cl_lbl = t("Claude fragen", "Ask Claude");
        let cl_w = ui
            .painter()
            .layout_no_wrap(cl_lbl.to_string(), font_ui(TYPE_SM), Color32::PLACEHOLDER)
            .size()
            .x
            + 20.0;
        let cl_rect = Rect::from_min_size(
            Pos2::new(n_rect.right() + 4.0, cy - btn_h * 0.5),
            Vec2::new(cl_w, btn_h),
        );
        let cl_resp = flat_text_button(
            ui,
            cl_rect,
            "footer_claude",
            cl_lbl,
            pal,
            self.claude_bar_open,
        );
        if cl_resp
            .on_hover_text(t("Claude-Leiste (Strg+K)", "Claude prompt bar (Ctrl+K)"))
            .clicked()
        {
            self.claude_bar_open = !self.claude_bar_open;
        }

        // 3. Flat ghost `Beenden` / `Quit` button on the right (hover-red danger tint!)
        let q_lbl = t("Beenden", "Quit");
        let qg_w = ui
            .painter()
            .layout_no_wrap(q_lbl.to_string(), font_ui(TYPE_SM), Color32::PLACEHOLDER)
            .size()
            .x;
        let q_w = qg_w + 32.0;
        let q_rect = Rect::from_min_size(
            Pos2::new(foot.right() - pad_x - q_w, cy - btn_h * 0.5),
            Vec2::new(q_w, btn_h),
        );
        let q_resp = flat_icon_button(
            ui,
            q_rect,
            "footer_quit",
            q_lbl,
            pal,
            false,
            true,
            |p, c, fg, _bg| draw_power_icon(p, c, 12.0, fg),
        );
        if q_resp.clicked() {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    // =========================================================================
    // 1. PULSE (596 x 536 — Bento Overview + Shared Drill-Down Shell)
    // =========================================================================
    fn render_flyout_pulse(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;

        if self.active_tab == ActiveTab::Live {
            self.render_pulse_topbar(ui, ctx, pal);
        } else {
            render_drilldown_topbar(self, ui, ctx, pal);
        }

        let bottom_reserve = claude_dock_reserve(claude_active, self.claude_bar_open);
        let body_h = (ui.available_height() - bottom_reserve).max(80.0);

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
                        if self.active_tab == ActiveTab::Live {
                            self.render_pulse_overview(ui, ctx, pal);
                        } else {
                            self.render_active_tab_content(ui, ctx, pal);
                        }
                    });
            });

        if claude_active || self.claude_bar_open {
            self.render_claude_dock(ui, ctx, pal, claude_active);
        }
    }

    fn render_pulse_topbar(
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
        let pad_x = 14.0_f32;
        let btn = 26.0_f32;

        // Right controls: Close, Pin, Quit (hover-red), Gear, Moon (Good night), Claude, Horizon toggle
        let close_rect = Rect::from_min_size(
            Pos2::new(bar.right() - pad_x - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );
        let pin_rect = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));
        let quit_rect = pin_rect.translate(Vec2::new(-btn - 4.0, 0.0));
        let gear_rect = quit_rect.translate(Vec2::new(-btn - 4.0, 0.0));
        let moon_rect = gear_rect.translate(Vec2::new(-btn - 4.0, 0.0));

        let cl_lbl = "Claude";
        let cg = ui.painter().layout_no_wrap(
            cl_lbl.to_string(),
            font_semi(TYPE_XS),
            Color32::PLACEHOLDER,
        );
        let cl_w = cg.size().x + 14.0;
        let cl_rect = Rect::from_min_size(
            Pos2::new(moon_rect.left() - 6.0 - cl_w, cy - 12.0),
            Vec2::new(cl_w, 24.0),
        );
        let sw_rect = Rect::from_min_size(
            Pos2::new(cl_rect.left() - 6.0 - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );

        // Left: 20 px Blitz-Monolith + "Strom-Widget" + " · " + 6 px status dot + short sensor label
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 10.0, cy), 20.0, pal);
        let title_x = bar.left() + pad_x + 28.0;
        let title_g = ui.painter().layout_no_wrap(
            "Strom-Widget".to_string(),
            font_semi(TYPE_MD),
            pal.ink,
        );
        let title_w = title_g.size().x;
        let left_clip = Rect::from_min_max(
            bar.min,
            Pos2::new((sw_rect.left() - 8.0).max(title_x + 20.0), bar.bottom()),
        );
        let lp = ui.painter().with_clip_rect(left_clip);
        lp.galley(Pos2::new(title_x, cy - title_g.size().y * 0.5), title_g, pal.ink);

        let (_ic, lbl, fg, _bg, _border) = self.status_badge_spec(pal);
        let sep_x = title_x + title_w + 6.0;
        let sep_g = lp.layout_no_wrap("\u{00b7}".to_string(), font_ui(TYPE_XS), pal.ink_faint);
        lp.galley(Pos2::new(sep_x, cy - sep_g.size().y * 0.5), sep_g, pal.ink_faint);
        let dot_x = sep_x + 10.0;
        lp.circle_filled(Pos2::new(dot_x, cy), 3.0, fg);
        let lbl_x = dot_x + 7.0;
        let badge_g = lp.layout_no_wrap(lbl, font_ui(TYPE_XS), pal.ink_muted);
        let badge_w = badge_g.size().x;
        lp.galley(Pos2::new(lbl_x, cy - badge_g.size().y * 0.5), badge_g, pal.ink_muted);
        if let Some(tip) = self.status_badge_tooltip() {
            let status_rect = Rect::from_min_max(
                Pos2::new(dot_x - 4.0, cy - 11.0),
                Pos2::new((lbl_x + badge_w).min(left_clip.right()), cy + 11.0),
            );
            ui.interact(status_rect, egui::Id::new("pulse_status_badge"), Sense::hover())
                .on_hover_text(tip);
        }

        render_layout_switch_pill(self, ui, ctx, pal, sw_rect, "pulse_layout_switch");
        self.render_claude_toggle_btn(ui, pal, cl_rect, "pulse_hdr_claude");
        self.render_moon_icon_btn(ui, ctx, pal, moon_rect, "pulse_hdr_night");
        self.render_gear_icon_btn(ui, pal, gear_rect, "pulse_hdr_gear");
        self.render_quit_icon_btn(ui, ctx, pal, quit_rect, "pulse_hdr_quit");
        self.render_pin_and_close(ui, ctx, pal, pin_rect, close_rect);
    }

    // =========================================================================
    // 2. HORIZON (804 x 316 Overview / 804 x 520 Drill-Down)
    // =========================================================================
    fn render_flyout_horizon(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        claude_active: bool,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;

        let on_overview = self.active_tab == ActiveTab::Live;
        if on_overview {
            self.render_horizon_topbar(ui, ctx, pal);
        } else {
            render_drilldown_topbar(self, ui, ctx, pal);
        }

        let bottom_reserve = claude_dock_reserve(claude_active, self.claude_bar_open);
        let body_h = (ui.available_height() - bottom_reserve).max(80.0);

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
                if on_overview {
                    // Edge-to-edge 0 px margin so Horizon's 3 panorama columns span full width.
                    self.render_horizon_overview(ui, ctx, pal);
                } else {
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
                }
            });

        if claude_active || self.claude_bar_open {
            self.render_claude_dock(ui, ctx, pal, claude_active);
        }
    }

    fn render_horizon_topbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let w = ui.available_width();
        let (bar, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::hover());
        ui.painter().line_segment(
            [bar.left_bottom(), bar.right_bottom()],
            Stroke::new(1.0_f32, pal.rule),
        );

        let cy = bar.center().y;
        let pad_x = 14.0_f32;
        let btn = 26.0_f32;

        // Right controls: Close, Pin, Quit (hover-red), Gear, Claude, Good night (flat+moon), Pulse toggle
        let close_rect = Rect::from_min_size(
            Pos2::new(bar.right() - pad_x - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );
        let pin_rect = close_rect.translate(Vec2::new(-btn - 4.0, 0.0));
        let quit_rect = pin_rect.translate(Vec2::new(-btn - 4.0, 0.0));
        let gear_rect = quit_rect.translate(Vec2::new(-btn - 4.0, 0.0));

        let cl_g = ui.painter().layout_no_wrap(
            "Claude".to_string(),
            font_semi(TYPE_XS),
            Color32::PLACEHOLDER,
        );
        let cl_w = cl_g.size().x + 14.0;
        let cl_rect = Rect::from_min_size(
            Pos2::new(gear_rect.left() - 6.0 - cl_w, cy - 12.0),
            Vec2::new(cl_w, 24.0),
        );

        let night_lbl = t("Gute Nacht", "Good night");
        let ng_w = ui
            .painter()
            .layout_no_wrap(night_lbl.to_string(), font_ui(TYPE_XS), Color32::PLACEHOLDER)
            .size()
            .x;
        let night_w = ng_w + 30.0;
        let night_rect = Rect::from_min_size(
            Pos2::new(cl_rect.left() - 4.0 - night_w, cy - 12.0),
            Vec2::new(night_w, 24.0),
        );
        let sw_rect = Rect::from_min_size(
            Pos2::new(night_rect.left() - 6.0 - btn, cy - btn * 0.5),
            Vec2::splat(btn),
        );

        // Left: 18 px Blitz-Monolith + "Strom-Widget" + " · " + compact alert pill OR sensor/PSU/DPMS summary
        draw_brand_mark(ui.painter(), Pos2::new(bar.left() + pad_x + 9.0, cy), 18.0, pal);
        let title_x = bar.left() + pad_x + 25.0;
        let title_g = ui.painter().layout_no_wrap(
            "Strom-Widget".to_string(),
            font_semi(TYPE_MD),
            pal.ink,
        );
        let title_w = title_g.size().x;
        let left_clip = Rect::from_min_max(
            bar.min,
            Pos2::new((sw_rect.left() - 10.0).max(title_x + 20.0), bar.bottom()),
        );
        let lp = ui.painter().with_clip_rect(left_clip);
        lp.galley(Pos2::new(title_x, cy - title_g.size().y * 0.5), title_g, pal.ink);

        let sep_x = title_x + title_w + 6.0;
        let sep_g = lp.layout_no_wrap("\u{00b7}".to_string(), font_ui(TYPE_XS), pal.ink_faint);
        lp.galley(Pos2::new(sep_x, cy - sep_g.size().y * 0.5), sep_g, pal.ink_faint);
        let status_x = sep_x + 10.0;
        let max_status_w = (left_clip.right() - status_x).max(0.0);

        let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
        let on_battery = self.reading.battery.on_battery;
        let startup = !self.has_real_reading
            && !(self.reading.watts.is_finite() && self.reading.watts > 0.0);

        if (alert || on_battery || startup) && max_status_w >= 48.0 {
            let (fg, text, kind) = if alert {
                (
                    pal.danger,
                    tr!(
                        "Hohe Last {:.0} W / {:.0} W",
                        "High load {:.0} W / {:.0} W",
                        if self.reading.watts.is_finite() {
                            self.reading.watts
                        } else {
                            0.0
                        },
                        self.settings.high_watt_alert_w
                    ),
                    0u8,
                )
            } else if on_battery {
                let pct = self.reading.battery.percent;
                let col = if pct.is_some_and(|p| p <= 20) {
                    pal.danger
                } else {
                    pal.warn
                };
                let pct_str = pct
                    .map(|p| format!("{p} %"))
                    .unwrap_or_else(|| "\u{2013}".to_string());
                let msg = if let Some(rate) = self
                    .reading
                    .battery
                    .rate_w
                    .filter(|v| v.is_finite() && *v > 0.1)
                {
                    tr!("Akku {} \u{00b7} {} W", "Battery {} \u{00b7} {} W", pct_str, fmt_dec(rate, 1))
                } else {
                    tr!("Akkubetrieb {}", "On battery {}", pct_str)
                };
                (col, msg, 1u8)
            } else {
                (
                    pal.ink_muted,
                    t("Startphase: lade Messwerte ...", "Starting: loading samples ...")
                        .to_string(),
                    2u8,
                )
            };
            let pg = lp.layout_no_wrap(text, font_semi(TYPE_XS), fg);
            let pw = (24.0 + pg.size().x + 9.0).min(max_status_w);
            let pill_rect =
                Rect::from_min_size(Pos2::new(status_x, cy - 10.5), Vec2::new(pw, 21.0));
            let pill_bg = fg.gamma_multiply(if pal.is_light { 0.11 } else { 0.15 });
            lp.rect_filled(pill_rect, Rounding::same(RADIUS_PILL), pill_bg);
            let ic = Pos2::new(pill_rect.left() + 12.0, cy);
            match kind {
                0 => draw_warn_triangle_icon(&lp, ic, 10.5, fg),
                1 => draw_battery_icon(
                    &lp,
                    Rect::from_center_size(ic, Vec2::new(12.0, 8.0)),
                    self.reading.battery.percent,
                    fg,
                ),
                _ => draw_wave_icon(&lp, ic, 10.0, fg),
            }
            let txt_clip = Rect::from_min_max(
                Pos2::new(pill_rect.left() + 22.0, pill_rect.top()),
                Pos2::new((pill_rect.right() - 7.0).max(pill_rect.left() + 24.0), pill_rect.bottom()),
            );
            ui.painter()
                .with_clip_rect(txt_clip.intersect(left_clip))
                .galley(
                    Pos2::new(pill_rect.left() + 22.0, cy - pg.size().y * 0.5),
                    pg,
                    fg,
                );
        } else if max_status_w >= 28.0 {
            let (_ic, sensor_lbl, fg, _bg, _border) = self.status_badge_spec(pal);
            let dpms = if self.reading.monitor_factor <= 0.05 {
                t("DPMS aus", "DPMS off")
            } else if self.reading.monitor_factor < 0.95 {
                t("DPMS ged.", "DPMS dim")
            } else {
                t("DPMS aktiv", "DPMS active")
            };
            let meta = format!(
                "{} \u{00b7} {} \u{00b7} {}",
                sensor_lbl,
                psu_rating_label(&self.settings.psu_rating),
                dpms
            );
            lp.circle_filled(Pos2::new(status_x + 3.0, cy), 3.0, fg);
            let mg = lp.layout_no_wrap(meta, font_ui(TYPE_XS), pal.ink_muted);
            lp.galley(
                Pos2::new(status_x + 11.0, cy - mg.size().y * 0.5),
                mg,
                pal.ink_muted,
            );
            if let Some(tip) = self.status_badge_tooltip() {
                ui.interact(
                    Rect::from_min_max(
                        Pos2::new(status_x - 2.0, cy - 11.0),
                        Pos2::new(left_clip.right(), cy + 11.0),
                    ),
                    egui::Id::new("horizon_status_badge"),
                    Sense::hover(),
                )
                .on_hover_text(tip);
            }
        }

        // Right controls
        render_layout_switch_pill(self, ui, ctx, pal, sw_rect, "horizon_layout_switch");
        let n_resp = ui
            .interact(night_rect, egui::Id::new("horizon_hdr_night"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let n_hov = n_resp.hovered() || n_resp.is_pointer_button_down_on();
        if n_hov {
            ui.painter()
                .rect_filled(night_rect, Rounding::same(RADIUS_CONTROL), pal.hover);
        }
        if n_resp.has_focus() {
            ui.painter().rect_stroke(
                night_rect,
                Rounding::same(RADIUS_CONTROL),
                Stroke::new(1.0_f32, pal.action),
            );
        }
        let n_bg = if n_hov { pal.hover } else { pal.ground };
        let n_fg = if n_hov { pal.ink } else { pal.ink_muted };
        draw_moon_icon(
            ui.painter(),
            Pos2::new(night_rect.left() + 12.0, cy),
            n_fg,
            n_bg,
        );
        let n_g = ui
            .painter()
            .layout_no_wrap(night_lbl.to_string(), font_ui(TYPE_XS), n_fg);
        ui.painter()
            .galley(Pos2::new(night_rect.left() + 22.0, cy - n_g.size().y * 0.5), n_g, n_fg);
        if n_resp
            .on_hover_text(t(
                "Gute Nacht: Session abschlie\u{00df}en & Beleg zeigen",
                "Good night: end session & show receipt",
            ))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }

        self.render_claude_toggle_btn(ui, pal, cl_rect, "horizon_hdr_claude");
        self.render_gear_icon_btn(ui, pal, gear_rect, "horizon_hdr_gear");
        self.render_quit_icon_btn(ui, ctx, pal, quit_rect, "horizon_hdr_quit");
        self.render_pin_and_close(ui, ctx, pal, pin_rect, close_rect);
    }

    // =========================================================================
    // SHARED HELPERS (Topbar Buttons, Pin/Close, Tab Dispatcher, Claude Dock)
    // =========================================================================
    fn render_claude_toggle_btn(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        id: &str,
    ) {
        let on = self.claude_bar_open;
        let resp = ui
            .interact(rect, egui::Id::new(id), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let hov = resp.hovered() || resp.is_pointer_button_down_on();
        if on {
            ui.painter().rect_filled(
                rect,
                Rounding::same(RADIUS_CONTROL),
                pal.action
                    .gamma_multiply(if pal.is_light { 0.11 } else { 0.15 }),
            );
        } else if hov {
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
        let fg = if on {
            pal.action
        } else if hov {
            pal.ink
        } else {
            pal.ink_muted
        };
        let cg = ui.painter().layout_no_wrap(
            "Claude".to_string(),
            if on {
                font_semi(TYPE_XS)
            } else {
                font_ui(TYPE_XS)
            },
            fg,
        );
        ui.painter().galley(rect.center() - cg.size() * 0.5, cg, fg);
        if resp
            .on_hover_text(t("Claude-Leiste (Strg+K)", "Claude prompt bar (Ctrl+K)"))
            .clicked()
        {
            self.claude_bar_open = !self.claude_bar_open;
        }
    }

    fn render_moon_icon_btn(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        rect: Rect,
        id: &str,
    ) {
        let resp = icon_button(ui, rect, id, pal, false);
        let hov = resp.hovered() || resp.is_pointer_button_down_on();
        let bg = if hov { pal.hover } else { pal.ground };
        draw_moon_icon(
            ui.painter(),
            rect.center(),
            if hov { pal.ink } else { pal.ink_muted },
            bg,
        );
        if resp
            .on_hover_text(t(
                "Gute Nacht: Session abschlie\u{00df}en & Beleg zeigen",
                "Good night: end session & show receipt",
            ))
            .clicked()
        {
            self.trigger_goodnight(ctx);
        }
    }

    fn render_gear_icon_btn(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        rect: Rect,
        id: &str,
    ) {
        let on = self.active_tab == ActiveTab::Settings;
        let resp = icon_button(ui, rect, id, pal, on);
        draw_gear_icon(
            ui.painter(),
            rect.center(),
            if on {
                pal.action
            } else if resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            },
        );
        if resp
            .on_hover_text(t("Einstellungen", "Settings"))
            .clicked()
        {
            self.switch_tab(ActiveTab::Settings);
        }
    }

    fn render_quit_icon_btn(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        rect: Rect,
        id: &str,
    ) {
        let resp = ui
            .interact(rect, egui::Id::new(id), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.hovered() || resp.is_pointer_button_down_on() {
            ui.painter().rect_filled(
                rect,
                Rounding::same(RADIUS_CONTROL),
                pal.danger
                    .gamma_multiply(if pal.is_light { 0.11 } else { 0.14 }),
            );
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(
                rect,
                Rounding::same(RADIUS_CONTROL),
                Stroke::new(1.0_f32, pal.action),
            );
        }
        draw_power_icon(
            ui.painter(),
            rect.center(),
            12.0,
            if resp.hovered() {
                pal.danger
            } else {
                pal.ink_muted
            },
        );
        if resp
            .on_hover_text(t("Strom-Widget beenden", "Quit Strom-Widget"))
            .clicked()
        {
            self.shutdown_cleanly();
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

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

#[cfg(test)]
pub(crate) fn make_test_app(tag: &str) -> (StromWidgetApp, std::path::PathBuf) {
    use std::sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8},
        Arc, Condvar, Mutex,
    };
    use std::time::Instant;

    let dir = std::env::temp_dir().join(format!("strom-widget-ui-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);

    let settings = crate::selftest::demo_settings();
    let mut session_mgr = crate::session::SessionManager::new(dir.clone());
    crate::selftest::seed_demo_history(&mut session_mgr, settings.price_ct);
    crate::selftest::seed_demo_session(&mut session_mgr, settings.price_ct);
    let sessions_cache = session_mgr.list_sessions(20);
    let active_summary = Some(session_mgr.summary_of(&session_mgr.s, "Good night"));
    let mut sys_view = crate::sensors::SysMonView::default();
    crate::selftest::apply_demo_system_data(&mut sys_view);
    let reading = crate::selftest::demo_reading();
    let session_mgr = Arc::new(Mutex::new(session_mgr));
    let shared = Arc::new(Mutex::new(crate::SharedSensorData {
        seq: 1,
        sessions_gen: 0,
        reading: reading.clone(),
        has_real_reading: true,
        high_watt_alert_active: false,
        sys: sys_view.clone(),
        settings_snap: settings.clone(),
        expanded: true,
        ports_wanted: false,
        probing_wanted: false,
        auto_probe_web_uis: false,
        scan_web_requested: false,
        wake_now: false,
        active_monitors: vec!["Main Display".into(), "Side Display".into()],
        last_strip_sig: None,
        ws_trim_at: None,
    }));

    let app = StromWidgetApp {
        price_input_buf: "35".into(),
        price_input_valid: true,
        budget_buf: "45".into(),
        high_watt_alert_buf: "300".into(),
        rest_w_buf: "35".into(),
        psu_w_buf: "750".into(),
        monitor_w_bufs: vec!["38".into(), "28".into()],
        smartplug_host_buf: String::new(),
        smartplug_poller: Arc::new(crate::smartplug::SmartPlugPoller::new()),
        smartplug_test_state: Arc::new(Mutex::new(crate::SmartPlugTestState::Idle)),
        smartplug_test_gen: Arc::new(AtomicU64::new(0)),
        applied_theme_id: settings.theme.clone(),
        settings,
        session_mgr,
        io_mu: Arc::new(Mutex::new(())),
        reading,
        has_real_reading: true,
        sys_view,
        detected_monitors: vec!["Main Display".into(), "Side Display".into()],
        sensor_shared: shared,
        sensor_wake: Arc::new(Condvar::new()),
        probing_allowed: Arc::new(AtomicBool::new(false)),
        shutting_down: Arc::new(AtomicBool::new(false)),
        last_sensor_seq: 1,
        last_sessions_gen: 0,
        high_watt_alert_active: false,
        expanded: true,
        grows_up: true,
        active_tab: ActiveTab::Live,
        chart_range_s: 900,
        pinned_chart_moment: None,
        selected_energy_part: None,
        horizon_right_tab: crate::ui::overview::HorizonRightTab::default(),
        settings_section: crate::ui::settings::SettingsSection::default(),
        open_spike_idx: None,
        sys_filter: String::new(),
        sys_port_filter: crate::PortFilter::All,
        proc_sort: crate::ProcSort::Ram,
        proc_grouped: true,
        selected_proc_key: None,
        confirm_kill_tree: None,
        proc_action_feedback: None,
        selected_proc_priority: None,
        scroll_system_top: false,
        web_scan_started_at: None,
        copy_feedback: None,
        hist_period: crate::HistPeriod::Month,
        hist_cache_key: None,
        hist_period_cache: None,
        heatmap_cache_key: None,
        heatmap_cache: None,
        sessions_shown: 20,
        net_month: true,
        export_note: None,
        last_export_dir: None,
        active_summary,
        summary_title: "Good night".into(),
        summary_fresh: true,
        summary_return_tab: ActiveTab::Live,
        frozen_chart: None,
        shutdown_armed_until: None,
        shutdown_scheduled: false,
        settings_dirty_since: None,
        claude_bar_open: false,
        claude_input: String::new(),
        claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
        claude_history: Arc::new(Mutex::new(Vec::new())),
        strip_host: None,
        flyout_hwnd: 0,
        pending_show_flyout: 0,
        fonts_loaded: true,
        monitor_detect_in_flight: Arc::new(AtomicBool::new(false)),
        last_monitor_detect: None,
        autostart_check_result: Arc::new(AtomicU8::new(0)),
        admin_status_note: None,
        last_rect_sync: None,
        initial_style_applied: true,
        strip_drag: None,
        last_applied_rect: (0, 0, 0, 0, 0),
        last_expanded_size: (596, 536),
        z_state: Arc::new(AtomicU8::new(0)),
        sessions_cache,
        self_test_dir: None,
        self_test_isolated_appdata: None,
        self_test_step: 0,
        self_test_timer: Instant::now(),
        self_test_waiting: false,
        self_test_settled_frames: 0,
        self_test_scroll: None,
        demo_data: true,
    };
    (app, dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instrument_tabbar_fits_all_five_de_tabs_with_two_digit_badges_in_460pt() {
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);

        // 460 pt flyout - left(8) - gear(28) - right(12) - gap(4) = 408 pt budget
        let max_tabs_w = 460.0 - 8.0 - 28.0 - 12.0 - 4.0;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let labels = ["Jetzt", "Verlauf", "Netz", "System", "Beleg"];
                let badges = [Some("12"), None, None, Some("18"), None];
                let text_ws: Vec<f32> = labels
                    .iter()
                    .map(|l| {
                        ui.painter()
                            .layout_no_wrap((*l).to_string(), font_semi(TYPE_SM), Color32::WHITE)
                            .size()
                            .x
                    })
                    .collect();
                let badge_ws: Vec<f32> = badges
                    .iter()
                    .map(|b| {
                        b.map(|n| {
                            ui.painter()
                                .layout_no_wrap(n.to_string(), font_semi(TYPE_XS), Color32::WHITE)
                                .size()
                                .x
                                + 11.0
                        })
                        .unwrap_or(0.0)
                    })
                    .collect();
                let (_, _, _, widths) = fit_tab_widths(11.5, &text_ws, &badge_ws, max_tabs_w);
                let total: f32 = widths.iter().sum();
                assert!(
                    total <= max_tabs_w + 0.5,
                    "5 DE tabs + 2-digit badges exceeded 460pt budget: {total:.1} > {max_tabs_w:.1}"
                );

                // Also verify 3-digit port badges (> 99) never overflow before `gear_rect`
                let big_badges = [Some("99"), None, None, Some("128"), None];
                let big_badge_ws: Vec<f32> = big_badges
                    .iter()
                    .map(|b| {
                        b.map(|n| {
                            ui.painter()
                                .layout_no_wrap(n.to_string(), font_semi(TYPE_XS), Color32::WHITE)
                                .size()
                                .x
                                + 11.0
                        })
                        .unwrap_or(0.0)
                    })
                    .collect();
                let (_, _, _, big_widths) =
                    fit_tab_widths(11.5, &text_ws, &big_badge_ws, max_tabs_w);
                let big_total: f32 = big_widths.iter().sum();
                assert!(
                    big_total <= max_tabs_w + 0.5,
                    "5 DE tabs + 3-digit badges exceeded 460pt budget: {big_total:.1} > {max_tabs_w:.1}"
                );
            });
        });
    }

    #[test]
    fn claude_dock_reserve_covers_multiline_done_and_error_answers() {
        let (mut app, dir) = make_test_app("claude-dock");
        app.claude_bar_open = true;
        let pal = ThemePalette::for_id("pulse");
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);

        let long_text = "Line 1: power summary.\nLine 2: GPU peaked at 310 W.\nLine 3: CPU averaged 55 W.\nLine 4: Idle baseline looks clean.\nLine 5: Monitor dimmed at 22:15.\nLine 6: Consider Eco mode.";
        for status in [
            ClaudeStatus::Done {
                label: "Summary".into(),
                answer: long_text.into(),
            },
            ClaudeStatus::Error {
                label: "Summary".into(),
                error: long_text.into(),
            },
        ] {
            *app.claude_status.lock().unwrap() = status;
            let reserve = claude_dock_reserve(true, true);
            let mut measured_h = 0.0_f32;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(460.0, 720.0))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::none())
                        .show(ctx, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let start_y = ui.cursor().top();
                            app.render_claude_dock(ui, ctx, &pal, true);
                            measured_h = ui.cursor().top() - start_y;
                        });
                },
            );
            assert!(
                measured_h <= reserve,
                "Claude dock ({measured_h:.1}px) exceeded reserve ({reserve:.1}px)!"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pulse_horizon_and_drilldown_topbars_fit_and_reserve_claude_dock() {
        let _lock = crate::i18n::test_locale_lock();
        let prev_en = crate::i18n::is_en();
        let (mut app, dir) = make_test_app("shell-topbars");
        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);

        for en in [false, true] {
            crate::i18n::set_en(en);
            for (skin, w, h, tab) in [
                ("pulse", 596.0_f32, 536.0_f32, ActiveTab::Live),
                ("pulse_light", 596.0, 536.0, ActiveTab::Sessions),
                ("horizon", 804.0, 316.0, ActiveTab::Live),
                ("horizon_light", 804.0, 520.0, ActiveTab::System),
                ("horizon", 666.0, 316.0, ActiveTab::Live),
            ] {
                app.settings.theme = skin.to_string();
                app.active_tab = tab;
                app.claude_bar_open = false;
                let pal = ThemePalette::for_id(skin);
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
                            });
                    },
                );
                assert!(
                    !out.shapes.is_empty(),
                    "empty shell shapes for skin={skin} tab={tab:?} en={en}"
                );
            }

            // Claude dock reserve on Pulse (`596 x 536`) and Horizon drill-down (`804 x 520`)
            app.claude_bar_open = true;
            *app.claude_status.lock().unwrap() = ClaudeStatus::Done {
                label: "Q".into(),
                answer: "Power usage steady at 175 W.".into(),
            };
            let reserve = claude_dock_reserve(true, true);
            for (skin, w, h, tab) in [
                ("pulse", 596.0_f32, 536.0_f32, ActiveTab::Live),
                ("horizon", 804.0, 520.0, ActiveTab::System),
            ] {
                app.settings.theme = skin.to_string();
                app.active_tab = tab;
                let pal = ThemePalette::for_id(skin);
                let mut bottom = 0.0_f32;
                let _ = ctx.run(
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
                                bottom = ui.min_rect().bottom();
                            });
                    },
                );
                assert!(
                    bottom <= h + 1.0,
                    "shell+claude overflowed on {skin} ({w}x{h}, reserve={reserve}): {bottom:.1} > {h:.1}"
                );
            }
        }

        crate::i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
