//! Modern 4-category Settings page matching the airy Pulse x Horizon visual language:
//! 1. `Appearance` (default, zero-scroll): 3 visual miniature-wireframe Layout Cards (`Pulse`,
//!    `Horizon`, `EU-Label`), Dark/Light + Language + Currency card, and Placement card.
//! 2. `Taskbar`: Strip presets, modular pill toggles, size, strip theme, update cadence & opacity.
//! 3. `Power & hardware`: Tariff, budget, watt alert, PSU 80 PLUS profile, LAN Smart Plug & displays.
//! 4. `System`: System add-on, OAuth-safe Web-UI probing, always-on-top, autostart & optional Admin mode.

use crate::format::fmt_dec;
use crate::i18n::t;
use crate::power::{parse_budget, parse_price, MonitorConfig, PSU_RATINGS};
use crate::theme::{
    card, draw_status_badge, draw_top_sheen, font_mono, font_semi, font_ui, skin_layout,
    SkinLayout, StatusIcon, ThemePalette, RADIUS_CARD, RADIUS_CONTROL, RADIUS_PILL, THEMES,
    TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::live::psu_rating_label;
use crate::ui::two_columns;
use crate::{autostart, i18n, smartplug, theme, SmartPlugTestState, StromWidgetApp};
use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, Layout, Pos2, Rect, RichText, Rounding, Sense,
    Stroke, Vec2,
};

/// Top-level Settings category tabs so each page stays calm, airy, and scannable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsSection {
    #[default]
    Appearance,
    Taskbar,
    PowerHardware,
    System,
}

impl SettingsSection {
    pub(crate) const fn all() -> [SettingsSection; 4] {
        [
            SettingsSection::Appearance,
            SettingsSection::Taskbar,
            SettingsSection::PowerHardware,
            SettingsSection::System,
        ]
    }

    fn label(self) -> &'static str {
        match self {
            SettingsSection::Appearance => t("Darstellung", "Appearance"),
            SettingsSection::Taskbar => t("Taskleiste", "Taskbar"),
            SettingsSection::PowerHardware => t("Strom & Hardware", "Power & hardware"),
            SettingsSection::System => "System",
        }
    }
}

/// Calm borderless pill segment button consistent across all Settings groups.
fn toggle_btn(lbl: &str, on: bool, pal: &ThemePalette) -> egui::Button<'static> {
    let soft_a = if pal.is_light { 0.12 } else { 0.16 };
    let (bg, fg, font) = if on {
        (
            pal.action.gamma_multiply(soft_a),
            pal.action,
            font_semi(TYPE_SM),
        )
    } else {
        (pal.input_ground, pal.ink_muted, font_ui(TYPE_SM))
    };
    egui::Button::new(RichText::new(lbl.to_string()).font(font).color(fg))
        .fill(bg)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(RADIUS_PILL))
}

/// Calm borderless soft control button (`RADIUS_CONTROL`, `pal.input_ground`).
fn soft_ctrl_btn(
    lbl: &str,
    fg: Color32,
    font: egui::FontId,
    pal: &ThemePalette,
) -> egui::Button<'static> {
    egui::Button::new(RichText::new(lbl.to_string()).font(font).color(fg))
        .fill(pal.input_ground)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(RADIUS_CONTROL))
}

fn draw_hairline(ui: &mut egui::Ui, pal: &ThemePalette) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(r.left(), r.center().y),
            Pos2::new(r.right(), r.center().y),
        ],
        Stroke::new(1.0_f32, pal.rule),
    );
}

fn group_label(ui: &mut egui::Ui, pal: &ThemePalette, title: &str) {
    ui.label(
        RichText::new(title)
            .font(font_semi(TYPE_XS))
            .color(pal.ink_faint),
    );
    ui.add_space(6.0);
}

/// Returns `true` when the normalized skin uses the light palette (`pulse_light` / `horizon_light`).
pub(crate) fn is_light_skin(id: &str) -> bool {
    matches!(
        theme::normalize_theme_id(id),
        "pulse_light" | "horizon_light"
    )
}

/// Resolves the canonical skin ID when switching layout families (`Pulse` / `Horizon` / `Label`),
/// preserving Dark/Light mode between `Pulse` and `Horizon`.
pub(crate) fn select_skin_layout(current_theme: &str, target: SkinLayout) -> &'static str {
    let light = is_light_skin(current_theme);
    match target {
        SkinLayout::Pulse => {
            if light {
                "pulse_light"
            } else {
                "pulse"
            }
        }
        SkinLayout::Horizon => {
            if light {
                "horizon_light"
            } else {
                "horizon"
            }
        }
        SkinLayout::Label => "label",
    }
}

/// Resolves the canonical skin ID when toggling Dark/Light mode for `Pulse` or `Horizon`
/// (`Label` keeps its fixed EU Energy Label appearance).
pub(crate) fn select_skin_light(current_theme: &str, light: bool) -> &'static str {
    match theme::skin_layout(current_theme) {
        SkinLayout::Pulse => {
            if light {
                "pulse_light"
            } else {
                "pulse"
            }
        }
        SkinLayout::Horizon => {
            if light {
                "horizon_light"
            } else {
                "horizon"
            }
        }
        SkinLayout::Label => "label",
    }
}

/// Draws a sleek miniature schematic card representing `Pulse`, `Horizon`, or `EU-Label`.
fn draw_layout_preview_card(
    ui: &mut egui::Ui,
    rect: Rect,
    target: SkinLayout,
    active: bool,
    pal: &ThemePalette,
    id: &str,
    tooltip: &str,
) -> egui::Response {
    let resp = ui
        .interact(rect, egui::Id::new(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip);
    let hovered = resp.hovered();

    let bg = if active {
        pal.action
            .gamma_multiply(if pal.is_light { 0.08 } else { 0.11 })
    } else if hovered {
        pal.hover
    } else {
        pal.card
    };
    let stroke = if active {
        Stroke::new(1.5_f32, pal.action)
    } else if hovered {
        Stroke::new(1.0_f32, pal.rule_strong)
    } else if pal.is_light {
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(20, 23, 29, 18))
    } else {
        Stroke::NONE
    };
    let painter = ui.painter();
    painter.rect(rect, Rounding::same(RADIUS_CARD), bg, stroke);
    if !active && !hovered {
        draw_top_sheen(painter, rect, RADIUS_CARD, pal.top_sheen);
    }

    // Miniature schematic viewport at top of card
    let pad = 10.0_f32;
    let frame = Rect::from_min_max(
        Pos2::new(rect.left() + pad, rect.top() + pad),
        Pos2::new(rect.right() - pad, rect.top() + 58.0),
    );
    let well = if pal.is_light {
        pal.input_ground
    } else {
        pal.ground
    };
    painter.rect_filled(frame, Rounding::same(6.0), well);
    let accent = if active { pal.action } else { pal.ink_faint };
    let tile_fill = if pal.is_light {
        Color32::WHITE
    } else {
        pal.input_ground
    };

    match target {
        SkinLayout::Pulse => {
            // Centered Pulse Bento silhouette: 1 top hero card + 2x2 bento grid
            let box_w = (frame.width() * 0.62).clamp(48.0, 92.0);
            let box_h = frame.height() - 10.0;
            let bx = frame.center().x - box_w * 0.5;
            let by = frame.top() + 5.0;
            // Hero bar with colored flow strip
            let hero = Rect::from_min_size(Pos2::new(bx, by), Vec2::new(box_w, 13.0));
            painter.rect_filled(hero, Rounding::same(3.0), tile_fill);
            let flow = Rect::from_min_size(
                Pos2::new(hero.left() + 4.0, hero.bottom() - 4.0),
                Vec2::new((hero.width() - 8.0).max(8.0), 2.0),
            );
            painter.rect_filled(flow, Rounding::same(1.0), accent.gamma_multiply(0.85));
            // 2x2 bento tiles below
            let g = 3.0_f32;
            let tw_l = (box_w - g) * 0.56;
            let tw_r = box_w - g - tw_l;
            let r1_y = hero.bottom() + g;
            let r1_h = (box_h - 13.0 - g * 2.0) * 0.58;
            let r2_y = r1_y + r1_h + g;
            let r2_h = (by + box_h - r2_y).max(6.0);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bx, r1_y), Vec2::new(tw_l, r1_h)),
                Rounding::same(3.0),
                tile_fill,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bx + tw_l + g, r1_y), Vec2::new(tw_r, r1_h)),
                Rounding::same(3.0),
                tile_fill,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bx, r2_y), Vec2::new(tw_l, r2_h)),
                Rounding::same(3.0),
                tile_fill,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bx + tw_l + g, r2_y), Vec2::new(tw_r, r2_h)),
                Rounding::same(3.0),
                tile_fill,
            );
        }
        SkinLayout::Horizon => {
            // Ultra-flat 3-column wide dock anchored near bottom of preview well
            let dock_w = (frame.width() - 14.0).max(56.0);
            let dock_h = 22.0_f32;
            let dx = frame.center().x - dock_w * 0.5;
            let dy = frame.bottom() - dock_h - 9.0;
            let dock = Rect::from_min_size(Pos2::new(dx, dy), Vec2::new(dock_w, dock_h));
            painter.rect_filled(dock, Rounding::same(4.0), tile_fill);
            let x1 = dock.left() + dock_w * 0.30;
            let x2 = dock.left() + dock_w * 0.68;
            painter.line_segment(
                [Pos2::new(x1, dock.top() + 3.0), Pos2::new(x1, dock.bottom() - 3.0)],
                Stroke::new(1.0_f32, pal.rule_strong),
            );
            painter.line_segment(
                [Pos2::new(x2, dock.top() + 3.0), Pos2::new(x2, dock.bottom() - 3.0)],
                Stroke::new(1.0_f32, pal.rule_strong),
            );
            // Tiny accent watt line in col 1 & wave bar in col 2
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(dock.left() + 4.0, dock.top() + 5.0), Vec2::new(12.0, 3.0)),
                Rounding::same(1.5),
                accent,
            );
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(x1 + 5.0, dock.bottom() - 6.0), Vec2::new((x2 - x1 - 10.0).max(8.0), 2.5)),
                Rounding::same(1.0),
                accent.gamma_multiply(0.75),
            );
            // Subtle taskbar line beneath dock
            painter.line_segment(
                [
                    Pos2::new(frame.left() + 8.0, frame.bottom() - 4.0),
                    Pos2::new(frame.right() - 8.0, frame.bottom() - 4.0),
                ],
                Stroke::new(1.5_f32, pal.rule_strong),
            );
        }
        SkinLayout::Label => {
            // Classic EU Energy Label A-G stepped bars inside tall silhouette
            let box_w = (frame.width() * 0.44).clamp(36.0, 62.0);
            let box_h = frame.height() - 10.0;
            let bx = frame.center().x - box_w * 0.5;
            let by = frame.top() + 5.0;
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(bx, by), Vec2::new(box_w, box_h)),
                Rounding::same(3.0),
                tile_fill,
            );
            let cols = [pal.ok, pal.action, pal.warn, pal.danger];
            for (i, &c) in cols.iter().enumerate() {
                let frac = 0.42 + i as f32 * 0.16;
                let bw = ((box_w - 8.0) * frac).max(8.0);
                let ry = by + 6.0 + i as f32 * 6.5;
                painter.rect_filled(
                    Rect::from_min_size(Pos2::new(bx + 4.0, ry), Vec2::new(bw, 3.5)),
                    Rounding::same(1.5),
                    c.gamma_multiply(if active { 0.95 } else { 0.65 }),
                );
            }
        }
    }

    // Card title + concise subtitle
    let (title, sub) = match target {
        SkinLayout::Pulse => ("Pulse", t("Bento · 596×536", "Bento · 596×536")),
        SkinLayout::Horizon => ("Horizon", t("Panorama · 804×316", "Panorama · 804×316")),
        SkinLayout::Label => ("EU-Label", t("Klassik · A–G", "Classic · A–G")),
    };
    let text_y = frame.bottom() + 13.0;
    painter.text(
        Pos2::new(rect.left() + pad, text_y),
        Align2::LEFT_CENTER,
        title,
        font_semi(TYPE_MD),
        if active { pal.action } else { pal.ink },
    );
    if active {
        painter.circle_filled(Pos2::new(rect.right() - pad - 4.0, text_y), 3.5, pal.action);
    }
    painter.text(
        Pos2::new(rect.left() + pad, text_y + 15.0),
        Align2::LEFT_CENTER,
        sub,
        font_ui(TYPE_XS),
        pal.ink_faint,
    );

    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            Rounding::same(RADIUS_CARD),
            Stroke::new(1.0_f32, pal.action),
        );
    }
    resp
}

impl StromWidgetApp {
    fn apply_theme_selection(&mut self, ctx: &egui::Context, id: &'static str) {
        if theme::normalize_theme_id(&self.settings.theme) == id {
            return;
        }
        self.settings.theme = id.to_string();
        let next_pal = ThemePalette::for_id(id);
        theme::set_brand(theme::is_brand_theme(id));
        theme::apply_visuals(ctx, &next_pal);
        self.applied_theme_id = id.to_string();
        self.save_settings_now();
        self.sync_sensor_flags(false);
        self.sync_window_geometry(ctx, true);
    }

    // =========================================================================
    // TAB 5: SETTINGS (Einstellungen — 4 Clean Categories)
    // =========================================================================
    pub(crate) fn render_tab_settings(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        self.render_settings_category_bar(ui, pal);
        ui.add_space(12.0);

        let wide = skin_layout(&self.settings.theme) == SkinLayout::Horizon;
        match self.settings_section {
            SettingsSection::Appearance => self.render_settings_page_appearance(ui, ctx, pal, wide),
            SettingsSection::Taskbar => self.render_settings_page_taskbar(ui, ctx, pal, wide),
            SettingsSection::PowerHardware => self.render_settings_page_power(ui, ctx, pal, wide),
            SettingsSection::System => self.render_settings_page_system(ui, ctx, pal, wide),
        }
    }

    /// Sleek 4-pill category switcher tray matching Horizon's `Apps | Ports | History` style.
    fn render_settings_category_bar(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let w = ui.available_width().max(160.0);
        let h = 32.0_f32;
        let (tray, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        ui.painter()
            .rect_filled(tray, Rounding::same(RADIUS_PILL), pal.input_ground);

        let pad = 3.0_f32;
        let inner = tray.shrink(pad);
        let tabs = SettingsSection::all();
        let widths: Vec<f32> = tabs
            .iter()
            .map(|&sec| {
                ui.painter()
                    .layout_no_wrap(sec.label().to_string(), font_semi(TYPE_SM), Color32::PLACEHOLDER)
                    .size()
                    .x
                    + 20.0
            })
            .collect();
        let sum_w: f32 = widths.iter().sum::<f32>().max(1.0);
        let mut x = inner.left();

        for (&sec, &raw_w) in tabs.iter().zip(widths.iter()) {
            let sw = (inner.width() * (raw_w / sum_w)).max(24.0);
            let seg = Rect::from_min_size(
                Pos2::new(x, inner.top()),
                Vec2::new(sw.min(inner.right() - x).max(1.0), inner.height()),
            );
            let active = self.settings_section == sec;
            let resp = ui
                .interact(seg, egui::Id::new(("settings_sec", sec as u8)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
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
                ui.painter()
                    .rect_filled(seg, Rounding::same(RADIUS_PILL), pal.hover);
            }
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    seg,
                    Rounding::same(RADIUS_PILL),
                    Stroke::new(1.0_f32, pal.action),
                );
            }
            let fg = if active || resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            let g = ui.painter().layout_no_wrap(
                sec.label().to_string(),
                if active {
                    font_semi(TYPE_SM)
                } else {
                    font_ui(TYPE_SM)
                },
                fg,
            );
            let clip = seg.shrink2(Vec2::new(4.0, 0.0)).intersect(ui.clip_rect());
            ui.painter()
                .with_clip_rect(clip)
                .galley(seg.center() - g.size() * 0.5, g, fg);
            if resp.clicked() {
                self.settings_section = sec;
            }
            x += sw;
        }
    }

    // -------------------------------------------------------------------------
    // PAGE 1: APPEARANCE (Visual Layout Cards + Theme & Region + Placement)
    // -------------------------------------------------------------------------
    fn render_settings_page_appearance(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        wide: bool,
    ) {
        let active_id = theme::normalize_theme_id(&self.settings.theme);
        let active_layout = theme::skin_layout(active_id);
        let active_light = is_light_skin(active_id);
        let mut next_theme: Option<&'static str> = None;

        // 1. Visual 3-card Layout Picker (Pulse | Horizon | EU-Label)
        let skin_idx = THEMES
            .iter()
            .position(|&id| id == active_id)
            .map(|i| i + 1)
            .unwrap_or(1);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t("DESIGN & LAYOUT", "DESIGN & LAYOUT"))
                    .font(font_semi(TYPE_XS))
                    .color(pal.ink_faint),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(i18n::skin_subtitle(&self.settings.theme))
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_muted),
                )
                .on_hover_text(format!(
                    "{} ({}/{})",
                    theme::theme_label(active_id),
                    skin_idx,
                    THEMES.len()
                ));
            });
        });
        ui.add_space(6.0);

        let avail_w = ui.available_width().max(240.0);
        let gap = 10.0_f32;
        let card_w = ((avail_w - gap * 2.0) / 3.0).floor().max(70.0);
        let card_h = 98.0_f32;
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, card_h), Sense::hover());

        for (i, target) in [SkinLayout::Pulse, SkinLayout::Horizon, SkinLayout::Label]
            .into_iter()
            .enumerate()
        {
            let target_id = select_skin_layout(active_id, target);
            let cx = row_rect.left() + i as f32 * (card_w + gap);
            let cw = if i == 2 {
                (row_rect.right() - cx).max(60.0)
            } else {
                card_w
            };
            let cr = Rect::from_min_size(Pos2::new(cx, row_rect.top()), Vec2::new(cw, card_h));
            let resp = draw_layout_preview_card(
                ui,
                cr,
                target,
                active_layout == target,
                pal,
                match target {
                    SkinLayout::Pulse => "settings_card_pulse",
                    SkinLayout::Horizon => "settings_card_horizon",
                    SkinLayout::Label => "settings_card_label",
                },
                theme::theme_label(target_id),
            );
            if resp.clicked() {
                next_theme = Some(target_id);
            }
        }

        ui.add_space(10.0);

        // 2. Theme/Region + Placement (2 columns on Horizon, spacious stacked cards on Pulse)
        if wide {
            two_columns(ui, 0.48, 12.0, |left, right| {
                self.render_theme_region_card(
                    left,
                    pal,
                    active_id,
                    active_layout,
                    active_light,
                    &mut next_theme,
                );
                self.render_placement_card(right, ctx, pal, true);
            });
        } else {
            self.render_theme_region_card(
                ui,
                pal,
                active_id,
                active_layout,
                active_light,
                &mut next_theme,
            );
            ui.add_space(9.0);
            self.render_placement_card(ui, ctx, pal, false);
        }

        if let Some(id) = next_theme {
            self.apply_theme_selection(ctx, id);
        }
    }

    fn render_theme_region_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        active_id: &str,
        active_layout: SkinLayout,
        active_light: bool,
        next_theme: &mut Option<&'static str>,
    ) {
        group_label(ui, pal, t("FARBE & SPRACHE", "THEME & REGION"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 9.0), |ui| {
            // Theme: Dark | Light
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Farbmodus", "Color mode"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if active_layout == SkinLayout::Label {
                        ui.label(
                            RichText::new(t("Festes EU-Spektrum", "Fixed EU scale"))
                                .font(font_ui(TYPE_XS))
                                .color(pal.ink_faint),
                        );
                    } else {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (want_light, lbl) in
                            [(true, t("Hell", "Light")), (false, t("Dunkel", "Dark"))]
                        {
                            let on = active_light == want_light;
                            let target_id = select_skin_light(active_id, want_light);
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(theme::theme_label(target_id))
                                .clicked()
                            {
                                *next_theme = Some(target_id);
                            }
                        }
                    }
                });
            });

            ui.add_space(5.0);
            draw_hairline(ui, pal);
            ui.add_space(5.0);

            // Language
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Sprache", "Language"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (code, lbl) in [("en", "English"), ("de", "Deutsch")] {
                        let on = self.settings.lang == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.lang = code.to_string();
                            i18n::set_en(code == "en");
                            self.save_settings_now();
                        }
                    }
                });
            });

            ui.add_space(5.0);
            draw_hairline(ui, pal);
            ui.add_space(5.0);

            // Currency
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("W\u{00e4}hrung", "Currency"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (code, lbl) in [("USD", "$ Dollar"), ("EUR", "\u{20ac} Euro")] {
                        let on = self.settings.currency == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.currency = code.to_string();
                            i18n::set_usd(code == "USD");
                            self.save_settings_now();
                        }
                    }
                });
            });
        });
    }

    fn render_placement_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        compact: bool,
    ) {
        group_label(ui, pal, t("POSITION", "PLACEMENT"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 9.0), |ui| {
            if compact {
                ui.label(
                    RichText::new(t("Andocken", "Dock position"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.add_space(5.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                    for (code, lbl) in [
                        ("taskbar", t("Taskleiste", "Taskbar")),
                        ("tr", t("Oben re.", "Top right")),
                        ("tc", t("Oben Mitte", "Top center")),
                        ("br", t("Unten re.", "Bottom right")),
                    ] {
                        let on = self.settings.placement == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.placement = code.to_string();
                            self.save_settings_now();
                            self.sync_window_geometry(ctx, true);
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Andocken", "Dock position"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (code, lbl) in [
                            ("br", t("Unten re.", "Bottom right")),
                            ("tc", t("Oben Mitte", "Top center")),
                            ("tr", t("Oben re.", "Top right")),
                            ("taskbar", t("Taskleiste", "Taskbar")),
                        ] {
                            let on = self.settings.placement == code;
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.settings.placement = code.to_string();
                                self.save_settings_now();
                                self.sync_window_geometry(ctx, true);
                            }
                        }
                    });
                });
            }

            if self.settings.placement == "taskbar" {
                ui.add_space(5.0);
                draw_hairline(ui, pal);
                ui.add_space(5.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Monitor", "Display"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (code, lbl) in [
                            ("secondary", t("Zweitbildschirm", "Second screen")),
                            ("primary", t("Hauptbildschirm", "Main screen")),
                        ] {
                            let on = self.settings.taskbar_display == code;
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.settings.taskbar_display = code.to_string();
                                self.save_settings_now();
                                self.sync_window_geometry(ctx, true);
                            }
                        }
                    });
                });

                ui.add_space(5.0);
                let ofs = self.settings.taskbar_offset_x;
                let auto_pos = self.settings.strip_auto_pos;
                let ofs_label = if auto_pos {
                    t("Auto", "Auto").to_string()
                } else {
                    format!("{} px", ofs)
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Versatz", "Offset"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui
                            .add(toggle_btn(t("Auto", "Auto"), auto_pos, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(t(
                                "Automatisch in freie Taskleisten-Zone setzen",
                                "Automatically dock in widest free taskbar zone",
                            ))
                            .clicked()
                        {
                            self.reset_taskbar_auto_pos(ctx);
                        }
                        if ui
                            .add(soft_ctrl_btn("10 \u{25b6}", pal.ink, font_ui(TYPE_SM), pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(t("10 px nach rechts", "10 px to the right"))
                            .clicked()
                        {
                            self.nudge_taskbar_offset_by(ctx, 10);
                        }
                        ui.label(
                            RichText::new(&ofs_label)
                                .font(font_mono(TYPE_XS))
                                .color(pal.ink),
                        );
                        if ui
                            .add(soft_ctrl_btn("\u{25c0} 10", pal.ink, font_ui(TYPE_SM), pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(t("10 px nach links", "10 px to the left"))
                            .clicked()
                        {
                            self.nudge_taskbar_offset_by(ctx, -10);
                        }
                    });
                });
            }
        });
    }

    // -------------------------------------------------------------------------
    // PAGE 2: TASKBAR STRIP (Presets, Modules, Cadence, Theme & Opacity)
    // -------------------------------------------------------------------------
    fn render_settings_page_taskbar(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        wide: bool,
    ) {
        let mut strip_changed = false;
        if wide {
            two_columns(ui, 0.50, 12.0, |left, right| {
                self.render_taskbar_modules_card(left, pal, &mut strip_changed);
                self.render_taskbar_style_card(right, pal, &mut strip_changed);
            });
        } else {
            self.render_taskbar_modules_card(ui, pal, &mut strip_changed);
            ui.add_space(12.0);
            self.render_taskbar_style_card(ui, pal, &mut strip_changed);
        }

        if strip_changed {
            self.settings.strip_sys = self.settings.strip_cpu_ram
                || self.settings.strip_gpu
                || self.settings.strip_disk
                || self.settings.strip_net;
            self.save_settings_now();
            self.sync_sensor_flags(false);
            self.sync_window_geometry(ctx, true);
        }
    }

    fn render_taskbar_modules_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        strip_changed: &mut bool,
    ) {
        group_label(ui, pal, t("PILLS & ELEMENTE", "PILLS & MODULES"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Vorlage", "Preset"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let active_preset = self.settings.strip_preset_name();
                    for (code, lbl) in [
                        ("minimal", t("Minimal", "Minimal")),
                        ("compact", t("Kompakt", "Compact")),
                        ("all", "All-in-One"),
                    ] {
                        let on = active_preset == Some(code);
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.apply_strip_preset(code);
                            *strip_changed = true;
                        }
                    }
                });
            });

            ui.add_space(9.0);
            draw_hairline(ui, pal);
            ui.add_space(9.0);

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Sichtbare Pills", "Visible pills"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(t("Watt immer links", "Watts always left"))
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_faint),
                    );
                });
            });
            ui.add_space(7.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                if ui
                    .add(toggle_btn(t("Kosten", "Cost"), self.settings.strip_cost, pal))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(t(
                        "Laufende ct/h in der Power-Pill",
                        "Running ct/h inside the Power pill",
                    ))
                    .clicked()
                {
                    self.settings.strip_cost = !self.settings.strip_cost;
                    *strip_changed = true;
                }

                let sys_on = self.settings.sys_addon;
                let sys_tip = t(
                    "Erfordert das System-Addon (Tab System)",
                    "Requires the System add-on (System tab)",
                );
                if ui
                    .add_enabled(
                        sys_on,
                        toggle_btn("CPU & RAM", sys_on && self.settings.strip_cpu_ram, pal),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t("CPU- und RAM-Pills in der Leiste", "CPU and RAM pills in the strip")
                    } else {
                        sys_tip
                    })
                    .clicked()
                {
                    self.settings.strip_cpu_ram = !self.settings.strip_cpu_ram;
                    *strip_changed = true;
                }

                if ui
                    .add_enabled(
                        sys_on,
                        toggle_btn("GPU", sys_on && self.settings.strip_gpu, pal),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t(
                            "GPU-Auslastung (NVML / AMD ADL / Intel IGCL / PDH)",
                            "GPU load pill (NVML / AMD ADL / Intel IGCL / PDH)",
                        )
                    } else {
                        sys_tip
                    })
                    .clicked()
                {
                    self.settings.strip_gpu = !self.settings.strip_gpu;
                    *strip_changed = true;
                }

                if ui
                    .add_enabled(
                        sys_on,
                        toggle_btn("Disk", sys_on && self.settings.strip_disk, pal),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t("Festplatten-Durchsatz in der Leiste", "Disk throughput pill in the strip")
                    } else {
                        sys_tip
                    })
                    .clicked()
                {
                    self.settings.strip_disk = !self.settings.strip_disk;
                    *strip_changed = true;
                }

                if ui
                    .add_enabled(
                        sys_on,
                        toggle_btn(
                            t("Netz \u{2193}\u{2191}", "Net \u{2193}\u{2191}"),
                            sys_on && self.settings.strip_net,
                            pal,
                        ),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t(
                            "Download- und Upload-Rate (ohne VPN-Doppelz\u{00e4}hlung)",
                            "Download and upload rates (no VPN double-counting)",
                        )
                    } else {
                        sys_tip
                    })
                    .clicked()
                {
                    self.settings.strip_net = !self.settings.strip_net;
                    *strip_changed = true;
                }

                if ui
                    .add(toggle_btn(
                        t("Watt-Kurve", "Watt curve"),
                        self.settings.strip_sparkline,
                        pal,
                    ))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(t(
                        "Mini-Verlauf der letzten ~24 Watt-Messwerte",
                        "Mini trend curve of the last ~24 watt samples",
                    ))
                    .clicked()
                {
                    self.settings.strip_sparkline = !self.settings.strip_sparkline;
                    *strip_changed = true;
                }
            });
        });
    }

    fn render_taskbar_style_card(
        &mut self,
        ui: &mut egui::Ui,
        pal: &ThemePalette,
        strip_changed: &mut bool,
    ) {
        group_label(ui, pal, t("OPTIK & TAKT", "STYLE & CADENCE"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            // Strip size
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Gr\u{00f6}\u{00df}e", "Size"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (code, lbl) in [
                        ("m", t("M (Breiter)", "M (wider)")),
                        ("xs", t("XS (Kompakt)", "XS (compact)")),
                    ] {
                        let on = self.settings.size == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.size = code.to_string();
                            *strip_changed = true;
                        }
                    }
                });
            });

            ui.add_space(8.0);
            draw_hairline(ui, pal);
            ui.add_space(8.0);

            // Strip theme mode
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Leisten-Farbe", "Strip theme"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (code, lbl) in [
                        ("light", t("Hell", "Light")),
                        ("dark", t("Dunkel", "Dark")),
                        ("auto", "Auto"),
                    ] {
                        let on = self.settings.strip_theme_mode == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.strip_theme_mode = code.to_string();
                            *strip_changed = true;
                        }
                    }
                });
            });

            ui.add_space(8.0);
            draw_hairline(ui, pal);
            ui.add_space(8.0);

            // Update interval
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Update-Takt", "Update interval"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let half_lbl = if i18n::is_en() { "0.5 s" } else { "0,5 s" };
                    for (ms, lbl) in [(5000u64, "5 s"), (2000, "2 s"), (1000, "1 s"), (500, half_lbl)] {
                        let on = self.settings.strip_interval_ms == ms;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.strip_interval_ms = ms;
                            *strip_changed = true;
                        }
                    }
                });
            });
            ui.add_space(3.0);
            ui.label(
                RichText::new(t(
                    "Standard 1 s \u{00b7} Software-Direct2D (0 GPU-Wakeups)",
                    "Default 1 s \u{00b7} Software Direct2D (0 GPU wakeups)",
                ))
                .font(font_ui(TYPE_XS))
                .color(pal.ink_faint),
            );

            ui.add_space(8.0);
            draw_hairline(ui, pal);
            ui.add_space(8.0);

            // Collapsed opacity
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Deckkraft", "Opacity"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut op = self.settings.opacity as u32;
                    ui.scope(|ui| {
                        let v = ui.visuals_mut();
                        v.slider_trailing_fill = true;
                        v.widgets.inactive.bg_fill = pal.input_ground;
                        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.rule);
                        v.selection.bg_fill = pal
                            .action
                            .gamma_multiply(if pal.is_light { 0.40 } else { 0.60 });
                        if ui
                            .add(egui::Slider::new(&mut op, 35..=100).suffix(" %"))
                            .changed()
                        {
                            self.settings.opacity = op as u8;
                            self.mark_settings_dirty();
                        }
                    });
                });
            });
        });
    }

    // -------------------------------------------------------------------------
    // PAGE 3: POWER & HARDWARE (Tariff/Budget/Alert, PSU/SmartPlug, Displays)
    // -------------------------------------------------------------------------
    fn render_settings_page_power(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        wide: bool,
    ) {
        if wide {
            two_columns(ui, 0.50, 12.0, |left, right| {
                self.render_power_tariff_card(left, pal, true);
                left.add_space(10.0);
                self.render_power_displays_card(left, pal, true);
                self.render_power_hardware_card(right, ctx, pal, true);
            });
        } else {
            self.render_power_tariff_card(ui, pal, false);
            ui.add_space(12.0);
            self.render_power_hardware_card(ui, ctx, pal, false);
            ui.add_space(12.0);
            self.render_power_displays_card(ui, pal, false);
        }
    }

    fn render_power_tariff_card(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, compact: bool) {
        group_label(ui, pal, t("TARIF & LIMITS", "TARIFF & LIMITS"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            let note_w = if compact { 78.0 } else { 88.0 };
            let input_w = if compact { 58.0 } else { 72.0 };

            // Electricity price
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!(
                        "Strompreis ({}/kWh)",
                        "Electricity price ({}/kWh)",
                        i18n::cent_unit()
                    ))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(note_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "= {} {}/kWh",
                                    fmt_dec(self.settings.price_ct, 1),
                                    i18n::cent_unit()
                                ))
                                .font(font_mono(TYPE_XS))
                                .color(if self.price_input_valid {
                                    pal.action
                                } else {
                                    pal.danger
                                }),
                            );
                        },
                    );
                    let resp = ui.add_sized(
                        [input_w, 22.0],
                        egui::TextEdit::singleline(&mut self.price_input_buf)
                            .font(font_mono(TYPE_XS)),
                    );
                    if resp.changed() {
                        if let Some(p) = parse_price(&self.price_input_buf) {
                            self.price_input_valid = true;
                            self.settings.price_ct = (p * 100.0).round() / 100.0;
                            self.mark_settings_dirty();
                        } else {
                            self.price_input_valid = false;
                        }
                    }
                });
            });

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // Monthly budget
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!(
                        "Monatsbudget ({})",
                        "Monthly budget ({})",
                        if i18n::is_usd() { "$" } else { "\u{20ac}" }
                    ))
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(note_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(if self.settings.monthly_budget > 0.0 {
                                    t("im Verlauf", "in History")
                                } else {
                                    t("aus", "off")
                                })
                                .font(font_ui(TYPE_XS))
                                .color(pal.ink_faint),
                            );
                        },
                    );
                    let resp = ui.add_sized(
                        [input_w, 22.0],
                        egui::TextEdit::singleline(&mut self.budget_buf)
                            .font(font_mono(TYPE_XS))
                            .hint_text("0"),
                    );
                    if resp.changed() {
                        if let Some(v) = parse_budget(&self.budget_buf) {
                            self.settings.monthly_budget = (v * 100.0).round() / 100.0;
                            self.mark_settings_dirty();
                        }
                    }
                });
            });

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // High-watt alert
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Leistungswarnung (W)", "High-watt alert (W)"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(note_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new(if self.settings.high_watt_alert_w > 0.0 {
                                    t("ab 3 Samples", "3 samples")
                                } else {
                                    t("0 = aus", "0 = off")
                                })
                                .font(font_ui(TYPE_XS))
                                .color(pal.ink_faint),
                            );
                        },
                    );
                    let resp = ui.add_sized(
                        [input_w, 22.0],
                        egui::TextEdit::singleline(&mut self.high_watt_alert_buf)
                            .font(font_mono(TYPE_XS))
                            .hint_text("0"),
                    );
                    if resp.changed() {
                        let trimmed = self.high_watt_alert_buf.trim();
                        if trimmed.is_empty() {
                            self.settings.high_watt_alert_w = 0.0;
                            self.mark_settings_dirty();
                        } else if let Ok(v) = trimmed.replace(',', ".").parse::<f64>() {
                            if v.is_finite() && v >= 0.0 {
                                self.settings.high_watt_alert_w = v.clamp(0.0, 5000.0);
                                self.mark_settings_dirty();
                            }
                        }
                    }
                });
            });
        });
    }

    fn render_power_hardware_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        compact: bool,
    ) {
        group_label(ui, pal, t("HARDWARE & SMART PLUG", "HARDWARE & SMART PLUG"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            let note_w = if compact { 78.0 } else { 88.0 };
            let input_w = if compact { 58.0 } else { 72.0 };

            // Measurement mode
            if compact {
                ui.label(
                    RichText::new(t("Messmodus", "Measurement mode"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
                    for (code, lbl) in [
                        ("measured", t("Gemessen (Sensoren)", "Measured (sensors)")),
                        ("estimated", t("Gesch\u{00e4}tzt", "Estimated")),
                    ] {
                        let on = self.settings.mode == code;
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.settings.mode = code.to_string();
                            self.save_settings_now();
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Messmodus", "Measurement mode"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (code, lbl) in [
                            ("estimated", t("Gesch\u{00e4}tzt", "Estimated")),
                            ("measured", t("Gemessen (Sensoren)", "Measured (sensors)")),
                        ] {
                            let on = self.settings.mode == code;
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.settings.mode = code.to_string();
                                self.save_settings_now();
                            }
                        }
                    });
                });
            }

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // PSU rating
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Netzteil-Effizienz", "PSU efficiency tier"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cur_lbl = psu_rating_label(&self.settings.psu_rating);
                    egui::ComboBox::from_id_salt("psu_rating_combo")
                        .selected_text(cur_lbl)
                        .show_ui(ui, |ui| {
                            for &rating in PSU_RATINGS {
                                let lbl = psu_rating_label(rating);
                                if ui
                                    .selectable_label(
                                        self.settings.psu_rating.eq_ignore_ascii_case(rating),
                                        lbl,
                                    )
                                    .clicked()
                                {
                                    self.settings.psu_rating = rating.to_string();
                                    self.save_settings_now();
                                }
                            }
                        });
                });
            });

            ui.add_space(6.0);

            // PSU wattage
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Netzteil-Nennleistung", "PSU rated wattage"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(note_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new("W")
                                    .font(font_mono(TYPE_XS))
                                    .color(pal.ink_muted),
                            );
                        },
                    );
                    if ui
                        .add_sized(
                            [input_w, 22.0],
                            egui::TextEdit::singleline(&mut self.psu_w_buf)
                                .font(font_mono(TYPE_XS)),
                        )
                        .changed()
                    {
                        if let Ok(v) = self.psu_w_buf.trim().replace(',', ".").parse::<f64>() {
                            if v.is_finite() {
                                self.settings.psu_w = v.clamp(50.0, 3000.0);
                                self.mark_settings_dirty();
                            }
                        }
                    }
                });
            });

            ui.add_space(6.0);

            // Rest of system wattage
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if compact {
                        t("Rest-System (Board, RAM)", "Rest of system")
                    } else {
                        t(
                            "Rest-System (Mainboard, RAM, NVMe)",
                            "Rest of system (board, RAM, NVMe)",
                        )
                    })
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(note_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new("W")
                                    .font(font_mono(TYPE_XS))
                                    .color(pal.ink_muted),
                            );
                        },
                    );
                    if ui
                        .add_sized(
                            [input_w, 22.0],
                            egui::TextEdit::singleline(&mut self.rest_w_buf)
                                .font(font_mono(TYPE_XS)),
                        )
                        .changed()
                    {
                        if let Ok(v) = self.rest_w_buf.trim().replace(',', ".").parse::<f64>() {
                            if v.is_finite() {
                                self.settings.rest_w = v.clamp(0.0, 500.0);
                                self.mark_settings_dirty();
                            }
                        }
                    }
                });
            });

            ui.add_space(8.0);
            draw_hairline(ui, pal);
            ui.add_space(8.0);

            // Opt-in LAN Smart Plug
            if ui
                .checkbox(
                    &mut self.settings.smart_plug.enabled,
                    t(
                        "Smart Plug (LAN) f\u{00fc}r echte Steckdosen-Watt",
                        "Smart Plug (LAN) for true wall watts",
                    ),
                )
                .changed()
            {
                self.reset_smartplug_test_state();
                if self.settings.smart_plug.enabled {
                    self.commit_smartplug_host_buf(true);
                }
                self.save_settings_now();
            }
            if self.settings.smart_plug.enabled {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Typ", "Type"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        for (code, lbl) in [("tasmota", "Tasmota"), ("shelly_gen2", "Shelly Gen2/3")]
                        {
                            let on = self.settings.smart_plug.kind.eq_ignore_ascii_case(code);
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.settings.smart_plug.kind = code.to_string();
                                self.reset_smartplug_test_state();
                                self.save_settings_now();
                            }
                        }
                    });
                });

                ui.add_space(5.0);
                let test_state = self
                    .smartplug_test_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let is_testing = matches!(test_state, SmartPlugTestState::Testing);
                let test_btn_w = if compact { 58.0 } else { 66.0 };
                let host_edit_w = (ui.available_width() - test_btn_w - 8.0).max(100.0);
                ui.horizontal(|ui| {
                    let resp = ui.add_sized(
                        [host_edit_w, 22.0],
                        egui::TextEdit::singleline(&mut self.smartplug_host_buf)
                            .font(font_mono(TYPE_XS))
                            .char_limit(253)
                            .hint_text("192.168.1.50 / shelly.local"),
                    );
                    if resp.changed() {
                        self.reset_smartplug_test_state();
                    }
                    let pressed_enter =
                        resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if resp.lost_focus() || pressed_enter {
                        self.commit_smartplug_host_buf(false);
                    }

                    let test_btn = soft_ctrl_btn(
                        if is_testing {
                            "..."
                        } else {
                            t("Testen", "Test")
                        },
                        pal.ink,
                        font_semi(TYPE_SM),
                        pal,
                    )
                    .min_size(Vec2::new(test_btn_w, 22.0));
                    if ui
                        .add_enabled(!is_testing, test_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.commit_smartplug_host_buf(true);
                        let kind =
                            smartplug::SmartPlugKind::from_str_id(&self.settings.smart_plug.kind);
                        let host = self.settings.smart_plug.host.clone();
                        let state_bg = std::sync::Arc::clone(&self.smartplug_test_state);
                        let gen_bg = std::sync::Arc::clone(&self.smartplug_test_gen);
                        let my_gen =
                            gen_bg.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
                        let ctx_bg = ctx.clone();
                        {
                            *state_bg.lock().unwrap_or_else(|e| e.into_inner()) =
                                SmartPlugTestState::Testing;
                        }
                        let _ = std::thread::Builder::new()
                            .name("smartplug-test".into())
                            .spawn(move || {
                                let res = smartplug::fetch_smartplug_watts(kind, &host);
                                if gen_bg.load(std::sync::atomic::Ordering::Acquire) == my_gen {
                                    let mut g =
                                        state_bg.lock().unwrap_or_else(|e| e.into_inner());
                                    if gen_bg.load(std::sync::atomic::Ordering::Acquire) == my_gen {
                                        *g = match res {
                                            Ok(w) => SmartPlugTestState::Ok(w),
                                            Err(e) => SmartPlugTestState::Err(e),
                                        };
                                    }
                                }
                                ctx_bg.request_repaint();
                            });
                    }
                });

                ui.add_space(4.0);
                if ui
                    .checkbox(
                        &mut self.settings.smart_plug.includes_monitors,
                        t(
                            "Monitore h\u{00e4}ngen mit an der Steckdose",
                            "Monitors share this smart plug",
                        ),
                    )
                    .changed()
                {
                    self.save_settings_now();
                }

                match test_state {
                    SmartPlugTestState::Idle => {}
                    SmartPlugTestState::Testing => {
                        ui.label(
                            RichText::new(t("Teste Verbindung ...", "Testing connection ..."))
                                .font(font_ui(TYPE_XS))
                                .color(pal.ink_muted),
                        );
                    }
                    SmartPlugTestState::Ok(w) => {
                        ui.label(
                            RichText::new(format!("OK: {} W", fmt_dec(w, 1)))
                                .font(font_mono(TYPE_XS))
                                .color(pal.ok),
                        );
                    }
                    SmartPlugTestState::Err(ref msg) => {
                        ui.label(
                            RichText::new(msg)
                                .font(font_ui(TYPE_XS))
                                .color(pal.danger),
                        );
                    }
                }
            }
        });
    }

    fn render_power_displays_card(&mut self, ui: &mut egui::Ui, pal: &ThemePalette, compact: bool) {
        group_label(ui, pal, t("MONITORE & STANDBY", "DISPLAYS & STANDBY"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            let note_w = if compact { 78.0 } else { 88.0 };
            let input_w = if compact { 58.0 } else { 72.0 };

            let detected_count = self.detected_monitors.len();
            if detected_count > 0 {
                let names_joined = self.detected_monitors.join(", ");
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr!(
                            "Erkannte Monitore ({} aktiv)",
                            "Detected displays ({} active)",
                            detected_count
                        ))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let sync_btn = soft_ctrl_btn(
                            t("\u{00dc}bernehmen", "Use detected"),
                            pal.action,
                            font_semi(TYPE_XS),
                            pal,
                        );
                        if ui
                            .add(sync_btn)
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            let old = self.settings.monitors.clone();
                            let next: Vec<MonitorConfig> = self
                                .detected_monitors
                                .iter()
                                .enumerate()
                                .map(|(idx, name)| {
                                    let prev_w = old
                                        .iter()
                                        .find(|m| m.name == *name)
                                        .or_else(|| old.get(idx))
                                        .map(|m| m.w)
                                        .unwrap_or(30.0);
                                    MonitorConfig {
                                        name: name.clone(),
                                        w: prev_w,
                                    }
                                })
                                .collect();
                            self.monitor_w_bufs =
                                next.iter().map(|m| format!("{:.0}", m.w)).collect();
                            self.settings.monitors = next;
                            self.save_settings_now();
                        }
                    });
                });
                ui.label(
                    RichText::new(names_joined)
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_faint),
                );
                ui.add_space(6.0);
            }

            for i in 0..self.settings.monitors.len() {
                if self.monitor_w_bufs.len() <= i {
                    self.monitor_w_bufs
                        .push(format!("{:.0}", self.settings.monitors[i].w));
                }
                let m_name = self.settings.monitors[i].name.clone();
                let m_label = tr!("Monitor: {}", "Monitor: {}", m_name);
                ui.horizontal(|ui| {
                    let max_lbl_w = (ui.available_width() - note_w - input_w - 20.0).max(80.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(max_lbl_w, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&m_label)
                                        .font(font_ui(TYPE_SM))
                                        .color(pal.ink),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&m_label);
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(note_w, 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.label(
                                    RichText::new("W")
                                        .font(font_mono(TYPE_XS))
                                        .color(pal.ink_muted),
                                );
                            },
                        );
                        if ui
                            .add_sized(
                                [input_w, 22.0],
                                egui::TextEdit::singleline(&mut self.monitor_w_bufs[i])
                                    .font(font_mono(TYPE_XS)),
                            )
                            .changed()
                        {
                            if let Ok(v) =
                                self.monitor_w_bufs[i].trim().replace(',', ".").parse::<f64>()
                            {
                                if v.is_finite() {
                                    self.settings.monitors[i].w = v.clamp(0.0, 400.0);
                                    self.mark_settings_dirty();
                                }
                            }
                        }
                    });
                });
                ui.add_space(3.0);
            }

            ui.add_space(6.0);
            draw_hairline(ui, pal);
            ui.add_space(6.0);
            if ui
                .checkbox(
                    &mut self.settings.monitors_off_after_idle,
                    t(
                        "Monitore bei Standby / Leerlauf herausrechnen (DPMS)",
                        "Exclude monitors when display is off / dimmed (DPMS)",
                    ),
                )
                .changed()
            {
                self.save_settings_now();
            }
        });
    }

    // -------------------------------------------------------------------------
    // PAGE 4: SYSTEM & BEHAVIOR (Monitoring/OAuth + Windows/Admin)
    // -------------------------------------------------------------------------
    fn render_settings_page_system(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        wide: bool,
    ) {
        if wide {
            two_columns(ui, 0.50, 12.0, |left, right| {
                self.render_system_monitoring_card(left, ctx, pal);
                self.render_system_windows_card(right, ctx, pal);
            });
        } else {
            self.render_system_monitoring_card(ui, ctx, pal);
            ui.add_space(12.0);
            self.render_system_windows_card(ui, ctx, pal);
        }
    }

    fn render_system_monitoring_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t("TELEMETRIE & DATENSCHUTZ", "MONITORING & PRIVACY"))
                    .font(font_semi(TYPE_XS))
                    .color(pal.ink_faint),
            );
            if self.settings.sys_addon && !self.settings.auto_probe_web_uis {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    draw_status_badge(
                        ui,
                        StatusIcon::Shield,
                        t("OAuth-sicher", "OAuth-safe"),
                        pal.ok,
                        pal.ok.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 }),
                        Color32::TRANSPARENT,
                    );
                });
            }
        });
        ui.add_space(6.0);
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            if ui
                .checkbox(
                    &mut self.settings.sys_addon,
                    t(
                        "System-Addon (CPU, RAM, Netzwerk, Ports & Web-UIs)",
                        "System add-on (CPU, RAM, network, ports & web UIs)",
                    ),
                )
                .changed()
            {
                self.save_settings_now();
                self.sync_sensor_flags(false);
                self.sync_window_geometry(ctx, true);
            }
            if self.settings.sys_addon {
                ui.add_space(6.0);
                draw_hairline(ui, pal);
                ui.add_space(6.0);
                if ui
                    .checkbox(
                        &mut self.settings.auto_probe_web_uis,
                        t(
                            "Web-Oberfl\u{00e4}chen automatisch pr\u{00fc}fen (nur im System-Tab)",
                            "Auto-scan local web interfaces (System tab only)",
                        ),
                    )
                    .changed()
                {
                    self.save_settings_now();
                    self.sync_sensor_flags(false);
                }
                ui.add_space(3.0);
                ui.label(
                    RichText::new(t(
                        "Aus (Standard) sch\u{00fc}tzt lokale OAuth-Logins (rclone, gh, gcloud usw.) vor ungewollten Port-Anfragen.",
                        "OFF (default) protects local OAuth logins (rclone, gh, gcloud, etc.) from unsolicited local port probes.",
                    ))
                    .font(font_ui(TYPE_XS))
                    .color(pal.ink_faint),
                );
            }
        });
    }

    fn render_system_windows_card(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        group_label(ui, pal, t("WINDOWS & RECHTE", "WINDOWS & PERMISSIONS"));
        card(ui, pal, RADIUS_CARD, Vec2::new(15.0, 12.0), |ui| {
            if ui
                .checkbox(
                    &mut self.settings.pinned,
                    t("Immer im Vordergrund halten", "Keep always on top"),
                )
                .changed()
            {
                self.save_settings_now();
                self.sync_window_geometry(ctx, true);
            }
            ui.add_space(4.0);
            if ui
                .checkbox(
                    &mut self.settings.autostart,
                    t("Mit Windows starten", "Start with Windows"),
                )
                .changed()
            {
                let want = self.settings.autostart;
                if crate::elevation::is_elevated() && self.settings.admin_mode {
                    let exe = std::env::current_exe()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if !exe.is_empty()
                        && crate::elevation::install_elevated_task_direct(&exe, want).is_ok()
                    {
                        let _ = autostart::set(false);
                    } else {
                        self.settings.autostart =
                            crate::elevation::elevated_task_has_logon_trigger();
                    }
                } else if self.settings.admin_mode {
                    self.settings.autostart = crate::elevation::elevated_task_has_logon_trigger();
                    self.admin_status_note = Some((
                        t(
                            "Bitte im Admin-Modus \u{00e4}ndern.",
                            "Please change autostart while running in Admin mode.",
                        )
                        .to_string(),
                        false,
                    ));
                } else if !autostart::set(want) {
                    self.settings.autostart = autostart::is_enabled();
                }
                self.save_settings_now();
            }

            ui.add_space(8.0);
            draw_hairline(ui, pal);
            ui.add_space(8.0);

            let is_admin = crate::elevation::is_elevated();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Admin-Modus (optional)", "Admin mode (optional)"))
                        .font(font_semi(TYPE_SM))
                        .color(pal.ink),
                );
                draw_status_badge(
                    ui,
                    if is_admin {
                        StatusIcon::Shield
                    } else {
                        StatusIcon::Check
                    },
                    if is_admin {
                        t("Admin aktiv", "Admin active")
                    } else {
                        "Zero-Admin"
                    },
                    if is_admin { pal.ok } else { pal.ink_muted },
                    if is_admin {
                        pal.ok.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
                    } else {
                        pal.input_ground
                    },
                    Color32::TRANSPARENT,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let lbl = if is_admin {
                        t("Zero-Admin", "Drop Admin")
                    } else {
                        t("Aktivieren", "Enable")
                    };
                    if ui
                        .add(toggle_btn(lbl, is_admin, pal))
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.toggle_admin_mode(ctx);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(t(
                    "Schaltet Pro-App-Netzwerk (ETW) & alle App-Icons via Aufgabenplanung frei (ohne Dienst/Treiber).",
                    "Unlocks per-app network rates (ETW) & all app icons via Task Scheduler (no service or driver).",
                ))
                .font(font_ui(TYPE_XS))
                .color(pal.ink_faint),
            );
            if let Some((ref note, is_err)) = self.admin_status_note {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(note)
                        .font(font_ui(TYPE_XS))
                        .color(if is_err { pal.danger } else { pal.ink_muted }),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_selector_switches_layout_and_light_mode_preserving_state() {
        let mut cur = "pulse";
        assert!(!is_light_skin(cur));

        cur = select_skin_layout(cur, SkinLayout::Horizon);
        assert_eq!(cur, "horizon");
        assert!(!is_light_skin(cur));

        cur = select_skin_light(cur, true);
        assert_eq!(cur, "horizon_light");
        assert!(is_light_skin(cur));

        cur = select_skin_layout(cur, SkinLayout::Pulse);
        assert_eq!(cur, "pulse_light");
        assert!(is_light_skin(cur));

        cur = select_skin_layout(cur, SkinLayout::Label);
        assert_eq!(cur, "label");
        assert!(!is_light_skin(cur));

        assert_eq!(select_skin_light(cur, true), "label");
        assert_eq!(select_skin_light(cur, false), "label");

        cur = select_skin_layout(cur, SkinLayout::Pulse);
        assert_eq!(cur, "pulse");
        assert!(!is_light_skin(cur));

        assert_eq!(
            select_skin_layout("cockpit_light", SkinLayout::Pulse),
            "pulse_light"
        );
        assert_eq!(
            select_skin_layout("instrument", SkinLayout::Horizon),
            "horizon"
        );
        assert_eq!(select_skin_light("brand", true), "pulse_light");
    }

    #[test]
    fn settings_four_categories_render_cleanly_in_de_and_en_and_appearance_fits_pulse_zero_scroll() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("semibold".into()), prop);
        }
        ctx.set_fonts(fonts);

        for lang_en in [false, true] {
            i18n::set_en(lang_en);
            for skin in ["pulse", "pulse_light", "horizon", "horizon_light"] {
                let (mut app, dir) = crate::ui::flyout::make_test_app("settings-4cat");
                app.settings.theme = skin.to_string();
                app.active_tab = crate::ActiveTab::Settings;
                let pal = ThemePalette::for_id(skin);
                let (ew, eh) = theme::expanded_window_size_for_state(skin, false, 0);
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(ew as f32, eh as f32),
                    )),
                    ..Default::default()
                };

                for sec in SettingsSection::all() {
                    app.settings_section = sec;
                    let mut body_h = 0.0_f32;
                    let out = ctx.run(raw.clone(), |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::none().fill(pal.ground).inner_margin(
                                egui::Margin::symmetric(14.0, 12.0),
                            ))
                            .show(ctx, |ui| {
                                let top = ui.cursor().top();
                                app.render_tab_settings(ui, ctx, &pal);
                                body_h = ui.cursor().top() - top;
                            });
                    });
                    assert!(
                        !out.shapes.is_empty(),
                        "expected shapes for {skin}/{sec:?}/en={lang_en}"
                    );
                    if sec == SettingsSection::Appearance {
                        let max_body = (eh as f32) - 42.0 - 22.0;
                        assert!(
                            body_h <= max_body + 2.0,
                            "Appearance overflowed zero-scroll on {skin} (en={lang_en}): {body_h} > {max_body}"
                        );
                    }
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
        i18n::set_en(false);
    }
}
