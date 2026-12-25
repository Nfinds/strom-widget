//! Asking Claude from the panel: the question with its measurement context, the answer
//! box, the quick questions and the input line.

use crate::claude::{ask_async, ClaudeStatus};
use crate::i18n::t;
use crate::session::{compact_minute, CompactMinute, Spike};
use crate::theme::{card, draw_close_icon, draw_send_icon, ThemePalette, TYPE_MD, TYPE_SM};
use crate::StromWidgetApp;
use eframe::egui::{
    self, Align, CursorIcon, FontId, Key, Layout, Margin, RichText, Rounding, Sense, Stroke, Vec2,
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

        card(ui, pal, 8.0, Vec2::new(10.0, 7.0), |ui| {
            ui.horizontal(|ui| {
                let lbl = match &st_snapshot {
                    ClaudeStatus::Asking { label, .. }
                    | ClaudeStatus::Done { label, .. }
                    | ClaudeStatus::Error { label, .. } => format!("Claude \u{00b7} {}", label),
                    ClaudeStatus::Idle => String::new(),
                };
                ui.label(
                    RichText::new(lbl)
                        .font(FontId::proportional(TYPE_SM))
                        .strong()
                        .color(pal.action),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (x_rect, x_resp) =
                        ui.allocate_exact_size(Vec2::new(24.0, 24.0), Sense::click());
                    let x_resp = x_resp.on_hover_cursor(CursorIcon::PointingHand);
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
                        let mut st = self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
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
                        .font(FontId::proportional(TYPE_MD))
                        .color(pal.ink_muted),
                    );
                }
                ClaudeStatus::Done { answer, .. } => {
                    egui::ScrollArea::vertical().max_height(55.0).show(ui, |ui| {
                        ui.label(
                            RichText::new(answer)
                                .font(FontId::proportional(TYPE_MD))
                                .color(pal.ink),
                        );
                    });
                }
                ClaudeStatus::Error { error, .. } => {
                    ui.label(
                        RichText::new(tr!("Keine Antwort: {}", "No answer: {}", error))
                            .font(FontId::proportional(TYPE_SM))
                            .color(pal.danger),
                    );
                }
                ClaudeStatus::Idle => {}
            }
        });
        ui.add_space(5.0);
    }

    pub(crate) fn render_claude_prompt_bar(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.spacing_mut().button_padding = Vec2::new(9.0, 3.0);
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
                let chip = egui::Button::new(
                    RichText::new(lbl)
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink_muted),
                )
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.rule))
                .rounding(Rounding::same(10.0));
                if ui
                    .add(chip)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.ask_claude(q, None, lbl);
                }
            }
        });

        ui.add_space(4.0);
        egui::Frame::none()
            .fill(pal.input_ground)
            .stroke(Stroke::new(1.0_f32, pal.rule))
            .rounding(Rounding::same(8.0))
            .inner_margin(Margin::symmetric(8.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let edit = egui::TextEdit::singleline(&mut self.claude_input)
                        .frame(false)
                        .hint_text(t(
                            "Claude zu dieser Session fragen ...",
                            "Ask Claude about this session ...",
                        ))
                        .desired_width(ui.available_width() - 34.0);
                    let resp = ui.add(edit);
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                    let (send_rect, send_resp) =
                        ui.allocate_exact_size(Vec2::new(26.0, 24.0), Sense::click());
                    let send_resp = send_resp.on_hover_cursor(CursorIcon::PointingHand);
                    let draw_send = if send_resp.is_pointer_button_down_on() {
                        send_rect.shrink(0.7)
                    } else {
                        send_rect
                    };
                    ui.painter().rect_filled(
                        draw_send,
                        Rounding::same(5.0),
                        if send_resp.hovered() {
                            pal.action.gamma_multiply(0.86)
                        } else {
                            pal.action
                        },
                    );
                    draw_send_icon(ui.painter(), draw_send.center(), pal.action_ink);

                    if (send_resp.on_hover_text(t("Fragen", "Ask")).clicked() || enter)
                        && !self.claude_input.trim().is_empty()
                    {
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
