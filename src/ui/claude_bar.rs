//! Asking Claude from the panel: box-free hairline answer area with vertical `pal.action`
//! accent bar, borderless `RADIUS_PILL` quick-chips, soft recessed input, and flat send button.

use crate::claude::{ask_async, ClaudeStatus};
use crate::i18n::t;
use crate::session::{compact_minute, CompactMinute, Spike};
use crate::theme::{
    draw_close_icon, draw_send_icon, font_semi, font_ui, ThemePalette, RADIUS_CONTROL, TYPE_MD,
    TYPE_SM,
};
use crate::StromWidgetApp;
use eframe::egui::{
    self, Align, CursorIcon, Key, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};
use std::sync::Arc;
use std::time::Duration;

impl StromWidgetApp {
    // =========================================================================
    // CLAUDE ANSWER DRAWER & PROMPT BAR
    // =========================================================================
    pub(crate) fn render_claude_answer_box(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let st_snapshot = self
            .claude_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if matches!(st_snapshot, ClaudeStatus::Idle) {
            return;
        }

        // Box-free answer surface directly on `pal.ground`:
        // 2 px vertical `pal.action` accent bar on the left + quiet 1 px bottom hairline.
        let inner = egui::Frame::none()
            .inner_margin(Margin {
                left: 10.0,
                right: 2.0,
                top: 2.0,
                bottom: 6.0,
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    let lbl = match &st_snapshot {
                        ClaudeStatus::Asking { label, .. }
                        | ClaudeStatus::Done { label, .. }
                        | ClaudeStatus::Error { label, .. } => format!("Claude \u{00b7} {}", label),
                        ClaudeStatus::Idle => String::new(),
                    };
                    ui.label(
                        RichText::new(lbl)
                            .font(font_semi(TYPE_SM))
                            .color(pal.action),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (x_rect, x_resp) =
                            ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
                        let x_resp = x_resp.on_hover_cursor(CursorIcon::PointingHand);
                        if x_resp.hovered() {
                            ui.painter().rect_filled(
                                x_rect,
                                Rounding::same(RADIUS_CONTROL),
                                pal.hover,
                            );
                        }
                        draw_close_icon(
                            ui.painter(),
                            x_rect.center(),
                            8.0,
                            if x_resp.hovered() {
                                pal.ink
                            } else {
                                pal.ink_muted
                            },
                        );
                        if x_resp.on_hover_text(t("Schlie\u{00df}en", "Close")).clicked() {
                            crate::claude::cancel_active();
                            let mut st =
                                self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
                            *st = ClaudeStatus::Idle;
                        }
                    });
                });

                match st_snapshot {
                    ClaudeStatus::Asking { started_at, .. } => {
                        ctx.request_repaint_after(Duration::from_millis(500));
                        ui.label(
                            RichText::new(tr!(
                                "Claude liest die Messdaten \u{00b7} {} s ...",
                                "Claude is reading the measurements \u{00b7} {} s ...",
                                started_at.elapsed().as_secs()
                            ))
                            .font(font_ui(TYPE_MD))
                            .color(pal.ink_muted),
                        );
                    }
                    ClaudeStatus::Done { answer, .. } => {
                        egui::ScrollArea::vertical()
                            .id_salt("claude_done_scroll")
                            .max_height(55.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(answer)
                                        .font(font_ui(TYPE_MD))
                                        .color(pal.ink),
                                );
                            });
                    }
                    ClaudeStatus::Error { error, .. } => {
                        egui::ScrollArea::vertical()
                            .id_salt("claude_error_scroll")
                            .max_height(55.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(tr!("Keine Antwort: {}", "No answer: {}", error))
                                        .font(font_ui(TYPE_SM))
                                        .color(pal.danger),
                                );
                            });
                    }
                    ClaudeStatus::Idle => {}
                }
            });

        // Paint crisp 2 px vertical accent bar on left + quiet bottom hairline below answer.
        let r = inner.response.rect;
        let accent_bar = Rect::from_min_max(
            Pos2::new(r.left() + 1.0, r.top() + 3.0),
            Pos2::new(r.left() + 3.0, (r.bottom() - 7.0).max(r.top() + 6.0)),
        );
        ui.painter()
            .rect_filled(accent_bar, Rounding::same(1.0), pal.action);
        ui.painter().line_segment(
            [Pos2::new(r.left(), r.bottom() - 0.5), Pos2::new(r.right(), r.bottom() - 0.5)],
            Stroke::new(1.0_f32, pal.rule),
        );
        ui.add_space(5.0);
    }

    pub(crate) fn render_claude_prompt_bar(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
            let chips = [
                (
                    t("Zusammenfassung", "Summary"),
                    t("Fass diese Session kurz zusammen: Kosten, was hat am meisten Strom gezogen, und was war auff\u{00e4}llig?", "Summarize this session briefly: cost, what drew the most power, and what stood out?"),
                ),
                (
                    t("Gr\u{00f6}\u{00df}ter Spike", "Biggest spike"),
                    t("Was war der gr\u{00f6}\u{00df}te Spike, was hat ihn verursacht und was hat er gekostet?", "What was the biggest spike, what caused it, and what did it cost?"),
                ),
                (
                    t("Sparpotenzial", "Savings potential"),
                    t("Wo k\u{00f6}nnte ich bei diesem Nutzungsmuster konkret Strom sparen, und wie viel w\u{00e4}re das ungef\u{00e4}hr pro Monat?", "Where could I concretely save power with this usage pattern, and roughly how much would that be per month?"),
                ),
            ];
            for (lbl, q) in chips {
                if super::pill_chip(ui, lbl, false, pal.action, pal).clicked() {
                    self.ask_claude(q, None, lbl);
                }
            }
        });

        ui.add_space(4.0);
        let input_stroke = if pal.is_light {
            Stroke::new(1.0_f32, pal.rule)
        } else {
            Stroke::NONE
        };
        egui::Frame::none()
            .fill(pal.input_ground)
            .stroke(input_stroke)
            .rounding(Rounding::same(RADIUS_CONTROL))
            .inner_margin(Margin::symmetric(9.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut self.claude_input)
                        .frame(false)
                        .font(font_ui(TYPE_MD))
                        .hint_text(t(
                            "Claude zu dieser Session fragen ...",
                            "Ask Claude about this session ...",
                        ))
                        .desired_width(ui.available_width() - 34.0);
                    let resp = ui.add(edit);
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                    let has_text = !self.claude_input.trim().is_empty();
                    let (send_rect, send_resp) =
                        ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::click());
                    let send_resp = send_resp.on_hover_cursor(CursorIcon::PointingHand);
                    let draw_send = if send_resp.is_pointer_button_down_on() {
                        send_rect.shrink(0.6)
                    } else {
                        send_rect
                    };
                    let (btn_bg, ic_col) = if has_text {
                        (
                            if send_resp.hovered() {
                                pal.action_solid.gamma_multiply(0.86)
                            } else {
                                pal.action_solid
                            },
                            pal.action_ink,
                        )
                    } else if send_resp.hovered() {
                        (pal.hover, pal.ink)
                    } else {
                        (egui::Color32::TRANSPARENT, pal.ink_faint)
                    };
                    if btn_bg != egui::Color32::TRANSPARENT {
                        ui.painter()
                            .rect_filled(draw_send, Rounding::same(RADIUS_CONTROL), btn_bg);
                    }
                    draw_send_icon(ui.painter(), draw_send.center(), ic_col);

                    if (send_resp.on_hover_text(t("Fragen", "Ask")).clicked() || enter) && has_text {
                        let q = self.claude_input.trim().to_string();
                        self.claude_input.clear();
                        self.ask_claude(&q, None, &q);
                    }
                });
            });
    }

    pub(crate) fn build_claude_context(&self, spike_idx: Option<usize>) -> serde_json::Value {
        // When invoked from an archived session receipt (Summary tab with frozen chart),
        // attach ONLY that archived session's summary, timeline, and spikes so Claude never
        // confuses an unrelated live session with the clicked historical moment.
        if self.active_tab == crate::ActiveTab::Summary {
            if let Some(ref fz) = self.frozen_chart {
                let mins: Vec<serde_json::Value> = fz
                    .points
                    .iter()
                    .rev()
                    .take(180)
                    .rev()
                    .map(|p| {
                        serde_json::json!({
                            "t": p.t,
                            "w": p.w.round(),
                            "cpu": p.cpu.map(f64::round),
                            "gpu": p.gpu.map(f64::round),
                            "top": p.top,
                        })
                    })
                    .collect();
                let spikes: Vec<Spike> = fz.spikes.iter().rev().take(25).cloned().collect();
                let asked_spike = spike_idx.and_then(|i| fz.spikes.get(i).cloned());
                return serde_json::json!({
                    "contextKind": "archivedSession",
                    "chartLabel": fz.label,
                    "priceCtPerKwh": self.settings.price_ct,
                    "currency": self.settings.currency,
                    "mode": self.settings.mode,
                    "psuRating": self.settings.psu_rating,
                    "session": self.active_summary,
                    "minutes": mins,
                    "spikes": spikes,
                    "askedSpike": asked_spike,
                });
            }
        }

        let (cur_sum, mins, spikes, asked_spike) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let cur_sum = mgr.current_summary();
            let mins: Vec<CompactMinute> = mgr
                .s
                .minutes
                .iter()
                .rev()
                .take(180)
                .rev()
                .map(compact_minute)
                .collect();
            let spikes: Vec<Spike> = mgr.s.spikes.iter().rev().take(25).cloned().collect();
            let asked_spike = spike_idx.and_then(|i| mgr.s.spikes.get(i).cloned());
            (cur_sum, mins, spikes, asked_spike)
        };

        serde_json::json!({
            "contextKind": "liveSession",
            "now": {
                "totalWatts": self.reading.watts.round(),
                "measuredWatts": self.reading.measured_w.round(),
                "estimatedWatts": self.reading.estimated_w.round(),
                "cpuW": self.reading.parts.cpu.w.round(),
                "gpuW": self.reading.parts.gpu.w.round(),
                "cpuUtilPct": self.reading.util,
                "gpuUtilPct": self.reading.gpu_util,
                "gpuTempC": self.reading.gpu_temp,
                "cpuSource": self.reading.cpu_source,
                "gpuSource": self.reading.gpu_source,
                "wallMeasured": self.reading.wall_measured,
                "battery": self.reading.battery,
                "foreground": self.reading.fg,
                "topProcesses": self.reading.top,
            },
            "priceCtPerKwh": self.settings.price_ct,
            "currency": self.settings.currency,
            "mode": self.settings.mode,
            "psuRating": self.settings.psu_rating,
            "session": cur_sum,
            "minutes": mins,
            "spikes": spikes,
            "askedSpike": asked_spike,
            "system": if self.settings.sys_addon { Some(&self.sys_view) } else { None },
        })
    }

    pub(crate) fn ask_claude(&mut self, question: &str, spike_idx: Option<usize>, label: &str) {
        let ctx_val = self.build_claude_context(spike_idx);

        let hist = {
            let h = self.claude_history.lock().unwrap_or_else(|e| e.into_inner());
            h.iter().rev().take(3).rev().cloned().collect()
        };

        ask_async(
            question.to_string(),
            label.to_string(),
            ctx_val.to_string(),
            hist,
            Arc::clone(&self.claude_status),
            Arc::clone(&self.claude_history),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn de_claude_quick_chips_fit_single_row_in_460pt_flyout() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("semibold".into()), prop);
        }
        ctx.set_fonts(fonts);
        let pal = ThemePalette::for_id("instrument");

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut total_w = 0.0_f32;
                for lbl in ["Zusammenfassung", "Gr\u{00f6}\u{00df}ter Spike", "Sparpotenzial"] {
                    let r = crate::ui::pill_chip(ui, lbl, false, pal.action, &pal);
                    total_w += r.rect.width();
                }
                total_w += 12.0; // two 6 pt gaps
                let avail_460 = 460.0 - 28.0; // 14 pt dock margin left + right
                assert!(
                    total_w <= avail_460,
                    "DE Claude quick chips overflowed 460pt flyout: {total_w:.1} > {avail_460:.1}"
                );
            });
        });
    }
}
