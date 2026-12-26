//! Spike list: the load peaks of the running session and their cause. Reached from the
//! "Spikes" section of the "Now" tab or shortcut `6`. Zero per-frame `Vec<Spike>` cloning.

use crate::format::{fmt_clock, fmt_dec, fmt_dur, fmt_money_ct};
use crate::i18n::t;
use crate::power::class_of;
use crate::theme::{
    card, class_bg_color, draw_class_arrow, font_semi, font_ui, is_brand, number_color,
    skin_layout, SkinLayout, ThemePalette, RADIUS_CARD, RADIUS_CONTROL, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::flat_action_button;
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{self, Align, CursorIcon, Layout, Margin, RichText, Rounding, Sense, Stroke, Vec2};

impl StromWidgetApp {
    pub(crate) fn render_tab_spikes(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        if flat_action_button(ui, t("\u{2190} Jetzt", "\u{2190} Now"), pal, false).clicked() {
            self.switch_tab(ActiveTab::Live);
        }
        ui.add_space(6.0);

        let rail = skin_layout(&self.settings.theme) == SkinLayout::Rail;
        let mgr_arc = std::sync::Arc::clone(&self.session_mgr);
        let mut toggle_idx: Option<usize> = None;
        let mut ask_spike_req: Option<(usize, String)> = None;
        let open_idx = self.open_spike_idx;

        {
            let mgr = mgr_arc.lock().unwrap_or_else(|e| e.into_inner());
            let spike_count = mgr.s.spikes.len();
            if spike_count == 0 {
                let empty = |ui: &mut egui::Ui| {
                    ui.label(
                        RichText::new(t(
                            "Noch keine Spikes in dieser Session.\nAls Spike z\u{00e4}hlt, wenn die Leistung mindestens 60 W und 35 % \u{00fc}ber der Grundlast der letzten zwei Minuten liegt.",
                            "No spikes in this session yet.\nA spike is counted when the power is at least 60 W and 35 % above the base load of the last two minutes.",
                        ))
                        .font(font_ui(TYPE_MD))
                        .color(pal.ink_muted),
                    );
                };
                if rail {
                    empty(ui);
                } else {
                    card(ui, pal, RADIUS_CARD, Vec2::new(12.0, 12.0), empty);
                }
                return;
            }

            let mut list_body = |ui: &mut egui::Ui| {
                for (row_i, idx) in (0..spike_count).rev().enumerate() {
                    if row_i > 0 {
                        ui.add_space(4.0);
                        let (hr, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 1.0),
                            Sense::hover(),
                        );
                        ui.painter().line_segment(
                            [hr.left_center(), hr.right_center()],
                            Stroke::new(1.0_f32, pal.rule),
                        );
                        ui.add_space(4.0);
                    }

                    let sp = &mgr.s.spikes[idx];
                    let is_open = open_idx == Some(idx);
                    let secs = ((sp.end.saturating_sub(sp.start)) as f64 / 1000.0).max(2.0);
                    let dur_txt = if secs < 60.0 {
                        format!("{:.0} s", secs)
                    } else {
                        fmt_dur(secs)
                    };

                    // Flat header row with soft hover highlight (`RADIUS_CONTROL`).
                    let hover_id = ui.id().with(("spike_row_hover", idx));
                    let was_hovered: bool =
                        ui.data(|d| d.get_temp(hover_id).unwrap_or(false));
                    let header_frame = egui::Frame::none()
                        .fill(if was_hovered {
                            pal.hover
                        } else {
                            egui::Color32::TRANSPARENT
                        })
                        .rounding(Rounding::same(RADIUS_CONTROL))
                        .inner_margin(Margin::symmetric(6.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.horizontal(|ui| {
                                    let cls = class_of(sp.peak);
                                    let (badge_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(22.0, 15.0),
                                        Sense::hover(),
                                    );
                                    draw_class_arrow(
                                        ui.painter(),
                                        badge_rect,
                                        5.5,
                                        class_bg_color(cls),
                                        cls,
                                        pal,
                                        TYPE_XS,
                                    );

                                    ui.label(
                                        RichText::new(fmt_clock(sp.start))
                                            .font(font_semi(TYPE_MD))
                                            .color(pal.ink),
                                    );
                                    ui.label(
                                        RichText::new(tr!(
                                            "bis {:.0} W \u{00b7} {}",
                                            "up to {:.0} W \u{00b7} {}",
                                            sp.peak,
                                            dur_txt
                                        ))
                                        .font(font_ui(TYPE_SM))
                                        .color(pal.ink_muted),
                                    );
                                    ui.with_layout(
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(if is_open {
                                                    "\u{25be}"
                                                } else {
                                                    "\u{25b8}"
                                                })
                                                .font(font_ui(TYPE_SM))
                                                .color(pal.ink_faint),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "+{}",
                                                    fmt_money_ct(sp.extra_ct)
                                                ))
                                                .font(font_semi(TYPE_MD))
                                                .color(if is_brand() {
                                                    pal.warn
                                                } else {
                                                    number_color(sp.peak, pal)
                                                }),
                                            );
                                        },
                                    );
                                });
                                ui.label(
                                    RichText::new(sp.cause_line())
                                        .font(font_ui(TYPE_SM))
                                        .color(pal.ink_muted),
                                );
                            });
                        });

                    let header_resp = ui
                        .interact(
                            header_frame.response.rect,
                            hover_id,
                            Sense::click(),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let is_hovered =
                        header_resp.hovered() || header_resp.is_pointer_button_down_on();
                    if is_hovered != was_hovered {
                        ui.data_mut(|d| d.insert_temp(hover_id, is_hovered));
                        ui.ctx().request_repaint();
                    }
                    if header_resp.clicked() {
                        toggle_idx = Some(idx);
                    }

                    if is_open {
                        ui.add_space(4.0);
                        let procs_txt = if sp.procs.is_empty() {
                            String::new()
                        } else {
                            tr!(
                                "\nProzesse: {}",
                                "\nProcesses: {}",
                                sp.procs
                                    .iter()
                                    .map(|p| format!("{} {:.0} %", p.n, p.c))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        };
                        let fg_txt = sp
                            .fg
                            .as_ref()
                            .map(|f| tr!("\nIm Vordergrund: {}", "\nIn foreground: {}", f))
                            .unwrap_or_default();

                        let inset_stroke = if pal.is_light {
                            Stroke::new(1.0_f32, pal.rule)
                        } else {
                            Stroke::NONE
                        };
                        egui::Frame::none()
                            .fill(pal.input_ground)
                            .stroke(inset_stroke)
                            .rounding(Rounding::same(RADIUS_CONTROL))
                            .inner_margin(Margin::symmetric(10.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 6.0;
                                ui.label(
                                    RichText::new(tr!(
                                        "Grundlast vorher {:.0} W, Spitze {:.0} W um {}. Mehrverbrauch {} Wh.\nProzessor +{:.0} W, Grafikkarte +{:.0} W.{}{}",
                                        "Base load before {:.0} W, peak {:.0} W at {}. Extra use {} Wh.\nProcessor +{:.0} W, graphics card +{:.0} W.{}{}",
                                        sp.base,
                                        sp.peak,
                                        fmt_clock(sp.peak_t),
                                        fmt_dec(sp.extra_wh, 1),
                                        sp.cpu_rise,
                                        sp.gpu_rise,
                                        procs_txt,
                                        fg_txt
                                    ))
                                    .font(font_ui(TYPE_SM))
                                    .color(pal.ink),
                                );

                                if flat_action_button(
                                    ui,
                                    t(
                                        "Claude zu diesem Spike fragen",
                                        "Ask Claude about this spike",
                                    ),
                                    pal,
                                    false,
                                )
                                .clicked()
                                {
                                    ask_spike_req = Some((
                                        idx,
                                        tr!("Spike um {}", "Spike at {}", fmt_clock(sp.start)),
                                    ));
                                }
                            });
                    }
                }
            };

            if rail {
                list_body(ui);
            } else {
                card(ui, pal, RADIUS_CARD, Vec2::new(8.0, 8.0), list_body);
            }
        }

        if let Some(idx) = toggle_idx {
            self.open_spike_idx = if self.open_spike_idx == Some(idx) {
                None
            } else {
                Some(idx)
            };
        }

        if let Some((idx, lbl)) = ask_spike_req {
            self.ask_claude(
                t(
                    "Was hat diesen Spike verursacht, war er normal, und was hat er gekostet?",
                    "What caused this spike, was it normal, and what did it cost?",
                ),
                Some(idx),
                &lbl,
            );
        }
    }
}
