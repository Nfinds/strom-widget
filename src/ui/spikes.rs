//! Spike list: the load peaks of the running session and their cause. Reached from the
//! "Spikes" section of the "Now" tab or shortcut `6`. Zero per-frame `Vec<Spike>` cloning.

use crate::format::{fmt_clock, fmt_dec, fmt_dur, fmt_money_ct};
use crate::i18n::t;
use crate::power::class_of;
use crate::theme::{
    card, class_bg_color, draw_class_arrow, is_brand, number_color, ThemePalette, TYPE_MD,
    TYPE_SM, TYPE_XS,
};
use crate::{ActiveTab, StromWidgetApp};
use eframe::egui::{self, Align, CursorIcon, FontId, Layout, RichText, Rounding, Sense, Stroke, Vec2};

/// How many spikes the "Now" tab shows before "see all".
pub(crate) const OVERVIEW_SPIKES: usize = 3;

impl StromWidgetApp {
    /// Which spikes the "Now" tab shows, as indices into `session_mgr.s.spikes`, in display
    /// order (top row first). At most `OVERVIEW_SPIKES`.
    pub(crate) fn overview_spikes(&self) -> Vec<usize> {
        let spikes = &self.session_mgr.s.spikes;
        (0..spikes.len()).rev().take(OVERVIEW_SPIKES).collect()
    }

    pub(crate) fn render_tab_spikes(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        let back = ui.add(
            egui::Label::new(
                RichText::new(t("\u{2190} Jetzt", "\u{2190} Now"))
                    .font(FontId::proportional(TYPE_MD))
                    .color(pal.ink_muted),
            )
            .sense(Sense::click()),
        );
        if back.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.switch_tab(ActiveTab::Live);
        }
        ui.add_space(8.0);

        let spike_count = self.session_mgr.s.spikes.len();
        if spike_count == 0 {
            card(ui, pal, 10.0, Vec2::new(12.0, 12.0), |ui| {
                ui.label(
                    RichText::new(t(
                        "Noch keine Spikes in dieser Session.\nAls Spike z\u{00e4}hlt, wenn die Leistung mindestens 60 W und 35 % \u{00fc}ber der Grundlast der letzten zwei Minuten liegt.",
                        "No spikes in this session yet.\nA spike is counted when the power is at least 60 W and 35 % above the base load of the last two minutes.",
                    ))
                    .font(FontId::proportional(TYPE_MD))
                    .color(pal.ink_muted),
                );
            });
            return;
        }

        let mut toggle_idx: Option<usize> = None;
        let mut ask_spike_req: Option<(usize, String)> = None;
        let open_idx = self.open_spike_idx;

        for idx in (0..spike_count).rev() {
            let sp = &self.session_mgr.s.spikes[idx];
            let is_open = open_idx == Some(idx);
            let secs = ((sp.end.saturating_sub(sp.start)) as f64 / 1000.0).max(2.0);
            let dur_txt = if secs < 60.0 {
                format!("{:.0} s", secs)
            } else {
                fmt_dur(secs)
            };

            card(ui, pal, 8.0, Vec2::new(10.0, 8.0), |ui| {
                let header_resp = ui
                    .vertical(|ui| {
                        ui.horizontal(|ui| {
                            let cls = class_of(sp.peak);
                            let (badge_rect, _) =
                                ui.allocate_exact_size(Vec2::new(22.0, 15.0), Sense::hover());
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
                                    .font(FontId::monospace(TYPE_MD))
                                    .strong()
                                    .color(pal.ink),
                            );
                            ui.label(
                                RichText::new(tr!(
                                    "bis {:.0} W \u{00b7} {}",
                                    "up to {:.0} W \u{00b7} {}",
                                    sp.peak,
                                    dur_txt
                                ))
                                .font(FontId::monospace(TYPE_SM))
                                .color(pal.ink_muted),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(if is_open { "\u{25be}" } else { "\u{25b8}" })
                                        .font(FontId::proportional(TYPE_SM))
                                        .color(pal.ink_faint),
                                );
                                ui.label(
                                    RichText::new(format!("+{}", fmt_money_ct(sp.extra_ct)))
                                        .font(FontId::monospace(TYPE_MD))
                                        .strong()
                                        .color(if is_brand() {
                                            pal.warn
                                        } else {
                                            number_color(sp.peak, pal)
                                        }),
                                );
                            });
                        });
                        ui.label(
                            RichText::new(sp.cause_line())
                                .font(FontId::proportional(TYPE_SM))
                                .color(pal.ink_muted),
                        );
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);

                if header_resp.clicked() {
                    toggle_idx = Some(idx);
                }

                if is_open {
                    ui.add_space(4.0);
                    ui.separator();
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
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink),
                    );

                    ui.add_space(4.0);
                    let ask_btn = egui::Button::new(
                        RichText::new(t(
                            "Claude zu diesem Spike fragen",
                            "Ask Claude about this spike",
                        ))
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink),
                    )
                    .fill(pal.hover)
                    .stroke(Stroke::new(1.0_f32, pal.rule_strong))
                    .rounding(Rounding::same(5.0));
                    if ui
                        .add(ask_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        ask_spike_req =
                            Some((idx, tr!("Spike um {}", "Spike at {}", fmt_clock(sp.start))));
                    }
                }
            });
            ui.add_space(5.0);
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
