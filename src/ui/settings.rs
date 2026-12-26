//! Settings page: placement & appearance (5 Nativ+ skins with 2-row pill selector, live resize &
//! visuals sync), tariff & budget, PSU 80 PLUS profile, high-wattage alert, active monitor
//! auto-detection (`QueryDisplayConfig`), and OAuth-safe Web-UI probing toggle.

use crate::format::fmt_dec;
use crate::i18n::t;
use crate::power::{parse_budget, parse_price, MonitorConfig, PSU_RATINGS};
use crate::theme::{
    card, draw_status_badge, font_mono, font_semi, font_ui, skin_layout, SkinLayout, StatusIcon,
    ThemePalette, RADIUS_CONTROL, RADIUS_PILL, THEMES, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::live::psu_rating_label;
use crate::ui::two_columns;
use crate::{autostart, i18n, smartplug, theme, SmartPlugTestState, StromWidgetApp};
use eframe::egui::{self, Align, Color32, CursorIcon, Layout, Pos2, RichText, Rounding, Sense, Stroke, Vec2};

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
fn soft_ctrl_btn(lbl: &str, fg: Color32, font: egui::FontId, pal: &ThemePalette) -> egui::Button<'static> {
    egui::Button::new(RichText::new(lbl.to_string()).font(font).color(fg))
        .fill(pal.input_ground)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(RADIUS_CONTROL))
}

fn draw_hairline(ui: &mut egui::Ui, pal: &ThemePalette) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(r.left(), r.center().y), Pos2::new(r.right(), r.center().y)],
        Stroke::new(1.0_f32, pal.rule),
    );
}

fn settings_heading(ui: &mut egui::Ui, pal: &ThemePalette, title: &str) {
    ui.label(RichText::new(title).font(font_semi(TYPE_MD)).color(pal.ink));
    ui.add_space(4.0);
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

impl StromWidgetApp {
    fn apply_theme_selection(&mut self, ctx: &egui::Context, id: &'static str) {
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
    // TAB 5: SETTINGS (Einstellungen)
    // =========================================================================
    pub(crate) fn render_tab_settings(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        if skin_layout(&self.settings.theme) == SkinLayout::Horizon {
            // Cockpit 2-column form layout: Left = Appearance + System, Right = Tariff, Alerts & Hardware.
            two_columns(ui, 0.50, 12.0, |left, right| {
                self.render_settings_appearance(left, ctx, pal, true);
                left.add_space(10.0);
                self.render_settings_system(left, ctx, pal);
                self.render_settings_tariff_hw(right, ctx, pal, true);
            });
        } else {
            self.render_settings_appearance(ui, ctx, pal, false);
            ui.add_space(12.0);
            self.render_settings_tariff_hw(ui, ctx, pal, false);
            ui.add_space(12.0);
            self.render_settings_system(ui, ctx, pal);
        }
    }

    fn render_settings_appearance(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        compact: bool,
    ) {
        // ---------------------------------------------------------------------
        // SECTION 1: PLACEMENT & APPEARANCE
        // ---------------------------------------------------------------------
        settings_heading(ui, pal, t("Position & Darstellung", "Placement & appearance"));
        card(ui, pal, 10.0, Vec2::new(12.0, 10.0), |ui| {
            // 2-row 1-click Layout / Appearance pill selector right at top
            let active_id = theme::normalize_theme_id(&self.settings.theme);
            let active_layout = theme::skin_layout(active_id);
            let active_light = is_light_skin(active_id);
            let layout_choices = [
                (SkinLayout::Pulse, "Pulse (Bento)"),
                (SkinLayout::Horizon, "Horizon (Panorama)"),
                (SkinLayout::Label, "EU-Label"),
            ];
            let mut next_theme: Option<&'static str> = None;

            if compact {
                ui.label(
                    RichText::new(t("Layout", "Layout"))
                        .font(font_semi(TYPE_SM))
                        .color(pal.ink),
                );
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for (target, lbl) in layout_choices {
                        let on = active_layout == target;
                        let target_id = select_skin_layout(active_id, target);
                        if ui
                            .add(toggle_btn(lbl, on, pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(theme::theme_label(target_id))
                            .clicked()
                        {
                            next_theme = Some(target_id);
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Layout", "Layout"))
                            .font(font_semi(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (target, lbl) in layout_choices.into_iter().rev() {
                            let on = active_layout == target;
                            let target_id = select_skin_layout(active_id, target);
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(theme::theme_label(target_id))
                                .clicked()
                            {
                                next_theme = Some(target_id);
                            }
                        }
                    });
                });
            }

            if active_layout != SkinLayout::Label {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Darstellung", "Appearance"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (want_light, lbl) in [
                            (true, t("Hell", "Light")),
                            (false, t("Dunkel", "Dark")),
                        ] {
                            let on = active_light == want_light;
                            let target_id = select_skin_light(active_id, want_light);
                            if ui
                                .add(toggle_btn(lbl, on, pal))
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(theme::theme_label(target_id))
                                .clicked()
                            {
                                next_theme = Some(target_id);
                            }
                        }
                    });
                });
            }

            if let Some(id) = next_theme {
                self.apply_theme_selection(ctx, id);
            }

            ui.add_space(3.0);
            let cur_id = theme::normalize_theme_id(&self.settings.theme);
            let skin_idx = THEMES
                .iter()
                .position(|&id| id == cur_id)
                .map(|i| i + 1)
                .unwrap_or(1);
            ui.label(
                RichText::new(i18n::skin_subtitle(&self.settings.theme))
                    .font(font_ui(TYPE_XS))
                    .color(pal.ink_muted),
            )
            .on_hover_text(format!(
                "{} ({}/{})",
                theme::theme_label(cur_id),
                skin_idx,
                THEMES.len()
            ));
            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            if compact {
                ui.label(
                    RichText::new(t("Position", "Placement"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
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
                        RichText::new(t("Position", "Placement"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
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
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Taskleiste auf", "Taskbar on"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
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
                ui.add_space(4.0);
                let ofs = self.settings.taskbar_offset_x;
                let auto_pos = self.settings.strip_auto_pos;
                let ofs_label = if auto_pos {
                    t("Auto", "Auto").to_string()
                } else {
                    format!("{} px", ofs)
                };
                if compact {
                    ui.label(
                        RichText::new(t("Versatz (oder Streifen ziehen)", "Offset (or drag strip)"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                    );
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if ui
                            .add(soft_ctrl_btn("\u{25c0} 10", pal.ink, font_ui(TYPE_SM), pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(t("10 px nach links", "10 px to the left"))
                            .clicked()
                        {
                            self.nudge_taskbar_offset_by(ctx, -10);
                        }
                        ui.label(
                            RichText::new(&ofs_label)
                                .font(font_mono(TYPE_XS))
                                .color(pal.ink),
                        );
                        if ui
                            .add(soft_ctrl_btn("10 \u{25b6}", pal.ink, font_ui(TYPE_SM), pal))
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(t("10 px nach rechts", "10 px to the right"))
                            .clicked()
                        {
                            self.nudge_taskbar_offset_by(ctx, 10);
                        }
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
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t(
                                "Versatz (oder Streifen ziehen)",
                                "Offset (or drag strip)",
                            ))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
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
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Gr\u{00f6}\u{00df}e zugeklappt", "Collapsed size"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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
                            self.save_settings_now();
                            self.sync_window_geometry(ctx, true);
                        }
                    }
                });
            });

            // 1-click Taskbar Pill Presets
            let mut strip_changed = false;
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Leisten-Presets", "Strip presets"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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
                            strip_changed = true;
                        }
                    }
                });
            });

            // Modular taskbar strip element toggles (watts are always pinned on the far left)
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Leisten-Elemente", "Strip modules"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(t("Watt immer links", "Watts always left"))
                            .font(font_ui(TYPE_XS))
                            .color(pal.ink_muted),
                    );
                });
            });
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                if ui
                    .add(toggle_btn(
                        t("Kosten", "Cost"),
                        self.settings.strip_cost,
                        pal,
                    ))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(t(
                        "Laufende ct/h in der Power-Pill",
                        "Running ct/h inside the Power pill",
                    ))
                    .clicked()
                {
                    self.settings.strip_cost = !self.settings.strip_cost;
                    strip_changed = true;
                }

                let sys_on = self.settings.sys_addon;
                let cpu_ram_resp = ui
                    .add_enabled(
                        sys_on,
                        toggle_btn(
                            "CPU & RAM",
                            sys_on && self.settings.strip_cpu_ram,
                            pal,
                        ),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t(
                            "CPU- und RAM-Pills in der Leiste",
                            "CPU and RAM pills in the strip",
                        )
                    } else {
                        t(
                            "Erfordert das System-Addon (unten)",
                            "Requires the System add-on (below)",
                        )
                    });
                if cpu_ram_resp.clicked() {
                    self.settings.strip_cpu_ram = !self.settings.strip_cpu_ram;
                    strip_changed = true;
                }

                let gpu_resp = ui
                    .add_enabled(
                        sys_on,
                        toggle_btn("GPU", sys_on && self.settings.strip_gpu, pal),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t(
                            "GPU-Auslastung in der Leiste (NVML / AMD ADL / Intel IGCL / PDH)",
                            "GPU load pill in the strip (NVML / AMD ADL / Intel IGCL / PDH)",
                        )
                    } else {
                        t(
                            "Erfordert das System-Addon (unten)",
                            "Requires the System add-on (below)",
                        )
                    });
                if gpu_resp.clicked() {
                    self.settings.strip_gpu = !self.settings.strip_gpu;
                    strip_changed = true;
                }

                let disk_resp = ui
                    .add_enabled(
                        sys_on,
                        toggle_btn("Disk", sys_on && self.settings.strip_disk, pal),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(if sys_on {
                        t(
                            "Festplatten-Durchsatz (Lesen + Schreiben) in der Leiste",
                            "Disk throughput pill (read + write) in the strip",
                        )
                    } else {
                        t(
                            "Erfordert das System-Addon (unten)",
                            "Requires the System add-on (below)",
                        )
                    });
                if disk_resp.clicked() {
                    self.settings.strip_disk = !self.settings.strip_disk;
                    strip_changed = true;
                }

                let net_resp = ui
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
                        t(
                            "Erfordert das System-Addon (unten)",
                            "Requires the System add-on (below)",
                        )
                    });
                if net_resp.clicked() {
                    self.settings.strip_net = !self.settings.strip_net;
                    strip_changed = true;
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
                    strip_changed = true;
                }
            });

            // Taskbar update interval selector (0 GPU wakeups in native Win32 strip!)
            ui.add_space(6.0);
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
                            strip_changed = true;
                        }
                    }
                });
            });
            ui.label(
                RichText::new(t(
                    "Standard 1 s \u{00b7} Software-Direct2D im Taskleisten-Strip (0 GPU-Wakeups)",
                    "Default 1 s \u{00b7} Software Direct2D taskbar strip (0 GPU wakeups)",
                ))
                .font(font_ui(TYPE_XS))
                .color(pal.ink_muted),
            );

            // Taskbar pill theme mode (Auto sync with Windows 11 SystemUsesLightTheme)
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Leisten-Farbe", "Strip theme"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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
                            strip_changed = true;
                        }
                    }
                });
            });

            if strip_changed {
                self.settings.strip_sys = self.settings.strip_cpu_ram
                    || self.settings.strip_gpu
                    || self.settings.strip_disk
                    || self.settings.strip_net;
                self.save_settings_now();
                self.sync_sensor_flags(false);
                self.sync_window_geometry(ctx, true);
            }

            ui.add_space(6.0);
            draw_hairline(ui, pal);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Sprache", "Language"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("W\u{00e4}hrung", "Currency"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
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

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(t("Deckkraft zugeklappt", "Collapsed opacity"))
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

    fn render_settings_tariff_hw(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
        compact: bool,
    ) {
        // ---------------------------------------------------------------------
        // SECTION 2: TARIFF, ALERTS & HARDWARE MODEL
        // ---------------------------------------------------------------------
        settings_heading(
            ui,
            pal,
            t("Stromtarif, Limits & Hardware", "Tariff, alerts & hardware"),
        );
        card(ui, pal, 10.0, Vec2::new(12.0, 10.0), |ui| {
            // Fixed trailing suffix column width so every numeric TextEdit snaps to one X column.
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

            ui.add_space(5.0);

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
                                .color(pal.ink_muted),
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

            ui.add_space(5.0);

            // High-wattage alert threshold (W, 0 = off)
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
                                .color(pal.ink_muted),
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

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // Measurement mode
            if compact {
                ui.label(
                    RichText::new(t("Messmodus", "Measurement mode"))
                        .font(font_ui(TYPE_SM))
                        .color(pal.ink),
                );
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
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
                        ui.spacing_mut().item_spacing.x = 4.0;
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

            ui.add_space(5.0);

            // PSU 80 PLUS Rating Dropdown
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

            ui.add_space(4.0);

            // PSU rated wattage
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

            ui.add_space(4.0);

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

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // Opt-in Local LAN Smart Plug (Shelly Gen2/3 or Tasmota)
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
                ui.add_space(4.0);
                // Kind toggle: Shelly Gen2/3 | Tasmota
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("Typ", "Type"))
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (code, lbl) in [("tasmota", "Tasmota"), ("shelly_gen2", "Shelly Gen2/3")] {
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

                ui.add_space(4.0);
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
                        // Never trigger LAN polling on keystrokes; only clear stale test feedback
                        // and invalidate any in-flight test until Enter, blur, or Test click.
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

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

            // Active connected monitors detected via QueryDisplayConfig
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
                        .color(pal.ink_muted),
                );
                ui.add_space(4.0);
            }

            // Configured monitor watt inputs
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
            }
        });
    }

    fn render_settings_system(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        // ---------------------------------------------------------------------
        // SECTION 3: SYSTEM ADD-ON & BEHAVIOR
        // ---------------------------------------------------------------------
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t("System & Verhalten", "System & behavior"))
                    .font(font_semi(TYPE_MD))
                    .color(pal.ink),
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
        ui.add_space(4.0);
        card(ui, pal, 10.0, Vec2::new(12.0, 10.0), |ui| {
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
                ui.label(
                    RichText::new(t(
                        "Aus (Standard) sch\u{00fc}tzt lokale OAuth-Logins (rclone, gh, gcloud usw.) vor ungewollten Port-Anfragen.",
                        "OFF (default) protects local OAuth logins (rclone, gh, gcloud, etc.) from unsolicited local port probes.",
                    ))
                    .font(font_ui(TYPE_XS))
                    .color(pal.ink_muted),
                );
                ui.add_space(4.0);
            }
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
                        self.settings.autostart = crate::elevation::elevated_task_has_logon_trigger();
                    }
                } else if self.settings.admin_mode {
                    // Unelevated instance while admin task is registered: avoid double HKCU Run launch.
                    self.settings.autostart = crate::elevation::elevated_task_has_logon_trigger();
                    self.admin_status_note = Some((
                        t(
                            "Bitte im Admin-Modus ändern.",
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

            ui.add_space(7.0);
            draw_hairline(ui, pal);
            ui.add_space(7.0);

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
            ui.label(
                RichText::new(t(
                    "Schaltet Pro-App-Netzwerk (ETW) & alle App-Icons via Aufgabenplanung frei (ohne Dienst/Treiber).",
                    "Unlocks per-app network rates (ETW) & all app icons via Task Scheduler (no service or driver).",
                ))
                .font(font_ui(TYPE_XS))
                .color(pal.ink_muted),
            );
            if let Some((ref note, is_err)) = self.admin_status_note {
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
        // Required sequence:
        // Pulse Dark -> Horizon Dark -> Horizon Light -> Pulse Light -> Label -> Pulse Dark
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

        // Toggling light mode while on EU-Label stays safely on EU-Label.
        assert_eq!(select_skin_light(cur, true), "label");
        assert_eq!(select_skin_light(cur, false), "label");

        cur = select_skin_layout(cur, SkinLayout::Pulse);
        assert_eq!(cur, "pulse");
        assert!(!is_light_skin(cur));

        // Legacy theme IDs normalize before switching.
        assert_eq!(select_skin_layout("cockpit_light", SkinLayout::Pulse), "pulse_light");
        assert_eq!(select_skin_layout("instrument", SkinLayout::Horizon), "horizon");
        assert_eq!(select_skin_light("brand", true), "pulse_light");
    }
}
