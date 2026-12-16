//! Session summary: the receipt shown after "Good night" or for a completed session from
//! the history list. Zero per-frame `SessionSummary` cloning.

use crate::format::{fmt_clock, fmt_day, fmt_dec, fmt_dur, fmt_euro};
use crate::i18n::t;
use crate::power::class_of;
use crate::session::{localize_reason, SessionSummary};
use crate::theme::{
    card, class_number_color, ThemePalette, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XL,
};
use crate::ui::draw_meter_bar;
use crate::{ActiveTab, ChartPoint, FrozenChart, StromWidgetApp, CREATE_NO_WINDOW};
use eframe::egui::{self, CursorIcon, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

/// Resolves `%SystemRoot%\System32\shutdown.exe` explicitly so a stray `shutdown.exe` in a
/// portable download directory can never be executed via Windows' default search order.
fn system_shutdown_exe() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .unwrap_or_else(|| OsString::from(r"C:\Windows"));
    let path = PathBuf::from(root).join("System32").join("shutdown.exe");
    path.is_file().then_some(path)
}

enum SummaryAction {
    None,
    ArmShutdown,
    ExecuteShutdown,
    CancelShutdown,
    AskClaude(String),
    Close,
}

impl StromWidgetApp {
    // =========================================================================
    // TAB 6: SESSION SUMMARY ("Good night" / Archived Session Receipt)
    // =========================================================================
    pub(crate) fn render_tab_summary(&mut self, ui: &mut egui::Ui, pal: &ThemePalette) {
        if self.active_summary.is_none() {
            card(ui, pal, 10.0, Vec2::new(12.0, 12.0), |ui| {
                ui.label(
                    RichText::new(t("Session zu kurz", "Session too short"))
                        .font(FontId::proportional(TYPE_LG))
                        .strong()
                        .color(pal.ink),
                );
                ui.label(
                    RichText::new(t(
                        "Unter 5 Sekunden, daher keine Zusammenfassung gespeichert. Eine neue Session l\u{00e4}uft bereits.",
                        "Under 5 seconds, so no summary was saved. A new session is already running.",
                    ))
                    .font(FontId::proportional(TYPE_MD))
                    .color(pal.ink_muted),
                );
                ui.add_space(8.0);
                if ui
                    .button(t("Weiter zu Live", "Continue to Live"))
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    self.switch_tab(ActiveTab::Live);
                }
            });
            return;
        }

        if self.frozen_chart.is_some() {
            self.render_chart_section(ui, pal);
            ui.add_space(14.0);
        }

        let mut action = SummaryAction::None;
        if let Some(ref sum) = self.active_summary {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} \u{00b7} {} {}\u{2013}{}",
                        self.summary_title,
                        fmt_day(sum.start),
                        fmt_clock(sum.start),
                        fmt_clock(sum.end)
                    ))
                    .font(FontId::proportional(TYPE_MD))
                    .strong()
                    .color(pal.ink),
                );
                let reason = localize_reason(&sum.reason);
                if !reason.is_empty() {
                    ui.label(
                        RichText::new(reason.as_ref())
                            .font(FontId::proportional(TYPE_SM))
                            .color(pal.ink_muted),
                    );
                }
                ui.add_space(8.0);

                let monthly_ct = (sum.cost / sum.dur_s.max(1.0)) * 3600.0 * 4.0 * 30.0;
                ui.columns(2, |cols| {
                    card(&mut cols[0], pal, 8.0, Vec2::new(10.0, 8.0), |ui| {
                        ui.label(
                            RichText::new(fmt_euro(sum.cost))
                                .font(FontId::monospace(TYPE_XL))
                                .strong()
                                .color(pal.ink),
                        );
                        ui.label(
                            RichText::new(tr!(
                                "{} kWh in {}",
                                "{} kWh in {}",
                                fmt_dec(sum.wh / 1000.0, 2),
                                fmt_dur(sum.dur_s)
                            ))
                            .font(FontId::monospace(TYPE_SM))
                            .color(pal.ink_muted),
                        );
                    });

                    card(&mut cols[1], pal, 8.0, Vec2::new(10.0, 8.0), |ui| {
                        ui.label(
                            RichText::new(fmt_euro(monthly_ct))
                                .font(FontId::monospace(TYPE_XL))
                                .strong()
                                .color(pal.ink),
                        );
                        ui.label(
                            RichText::new(t(
                                "pro Monat bei 4 h t\u{00e4}glich",
                                "per month at 4 h a day",
                            ))
                            .font(FontId::proportional(TYPE_SM))
                            .color(pal.ink_muted),
                        );
                    });
                });

                ui.add_space(8.0);
                let cls = class_of(sum.avg_w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.label(
                        RichText::new(tr!(
                            "\u{00d8} {:.0} W (Klasse {})",
                            "avg {:.0} W (class {})",
                            sum.avg_w,
                            cls
                        ))
                        .font(FontId::monospace(TYPE_MD))
                        .strong()
                        .color(class_number_color(cls, pal)),
                    );
                    ui.label(
                        RichText::new(tr!("Spitze {:.0} W", "Peak {:.0} W", sum.peak.w))
                            .font(FontId::monospace(TYPE_MD))
                            .color(pal.ink),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} {}",
                            sum.spikes,
                            if sum.spikes == 1 {
                                t("Spike", "spike")
                            } else {
                                t("Spikes", "spikes")
                            }
                        ))
                        .font(FontId::monospace(TYPE_MD))
                        .color(pal.ink_muted),
                    );
                });

                if !sum.top.is_empty() {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t("CPU-Last nach Programm", "CPU load by program"))
                            .font(FontId::proportional(TYPE_SM))
                            .strong()
                            .color(pal.ink_muted),
                    );
                    let tot_share: f64 = sum.top.iter().map(|p| p.share).sum::<f64>().max(1.0);
                    let name_w = 148.0;
                    let pct_w = 44.0;
                    for p in &sum.top {
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 20.0),
                            Sense::hover(),
                        );
                        let cy = row.center().y;
                        ui.painter()
                            .with_clip_rect(Rect::from_min_size(
                                row.min,
                                Vec2::new(name_w - 8.0, row.height()),
                            ))
                            .text(
                                Pos2::new(row.left(), cy),
                                egui::Align2::LEFT_CENTER,
                                &p.n,
                                FontId::proportional(TYPE_SM),
                                pal.ink,
                            );
                        let bar_left = row.left() + name_w;
                        let bar_right = (row.right() - pct_w - 8.0).max(bar_left + 16.0);
                        let bar_rect = Rect::from_min_max(
                            Pos2::new(bar_left, cy - 3.5),
                            Pos2::new(bar_right, cy + 3.5),
                        );
                        draw_meter_bar(
                            ui.painter(),
                            bar_rect,
                            (p.share / tot_share) as f32,
                            pal.action,
                            pal.rule,
                        );
                        ui.painter().text(
                            Pos2::new(row.right(), cy),
                            egui::Align2::RIGHT_CENTER,
                            format!("{:.0} %", p.share),
                            FontId::monospace(TYPE_SM),
                            pal.ink_muted,
                        );
                    }
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = Vec2::new(10.0, 5.0);
                    if self.summary_fresh {
                        if !self.shutdown_scheduled {
                            let armed_rem = self
                                .shutdown_armed_until
                                .and_then(|t| t.checked_duration_since(Instant::now()));
                            let is_armed = armed_rem.is_some();
                            if let Some(rem) = armed_rem {
                                ui.ctx()
                                    .request_repaint_after(rem.min(Duration::from_secs(4)));
                            }
                            let btn_txt = if is_armed {
                                t("Zum Best\u{00e4}tigen nochmal klicken", "Click again to confirm")
                            } else {
                                t("PC herunterfahren", "Shut down PC")
                            };
                            let sh_btn = egui::Button::new(
                                RichText::new(btn_txt)
                                    .font(FontId::proportional(TYPE_SM))
                                    .strong()
                                    .color(if is_armed {
                                        pal.danger_ink
                                    } else {
                                        pal.danger
                                    }),
                            )
                            .fill(if is_armed {
                                pal.danger_solid
                            } else {
                                pal.danger.gamma_multiply(if pal.is_light { 0.10 } else { 0.14 })
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if is_armed {
                                    pal.danger_solid
                                } else {
                                    pal.danger.gamma_multiply(0.36)
                                },
                            ))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(0.0, 26.0));
                            if ui
                                .add(sh_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = if is_armed {
                                    SummaryAction::ExecuteShutdown
                                } else {
                                    SummaryAction::ArmShutdown
                                };
                            }
                        } else {
                            let abort_btn = egui::Button::new(
                                RichText::new(t(
                                    "F\u{00e4}hrt in 10 s herunter \u{00b7} Abbrechen",
                                    "Shutting down in 10 s \u{00b7} Cancel",
                                ))
                                .font(FontId::proportional(TYPE_SM))
                                .color(pal.ink),
                            )
                            .fill(pal.hover)
                            .stroke(Stroke::new(1.0_f32, pal.rule_strong))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(0.0, 26.0));
                            if ui
                                .add(abort_btn)
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                action = SummaryAction::CancelShutdown;
                            }
                        }
                    }

                    let claude_btn = egui::Button::new(
                        RichText::new(t("Fazit von Claude", "Summary from Claude"))
                            .font(FontId::proportional(TYPE_SM))
                            .color(pal.ink),
                    )
                    .fill(pal.card)
                    .stroke(Stroke::new(1.0_f32, pal.rule_strong))
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(0.0, 26.0));
                    if ui
                        .add(claude_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        let q = tr!(
                            "Schreib ein kurzes Fazit zu dieser abgeschlossenen Session ({}\u{2013}{}): Kosten {}, {} kWh, \u{00d8} {:.0} W, Spitze {:.0} W, {} Spikes.",
                            "Write a short summary of this completed session ({}\u{2013}{}): cost {}, {} kWh, avg {:.0} W, peak {:.0} W, {} spikes.",
                            fmt_clock(sum.start),
                            fmt_clock(sum.end),
                            fmt_euro(sum.cost),
                            fmt_dec(sum.wh / 1000.0, 2),
                            sum.avg_w,
                            sum.peak.w,
                            sum.spikes
                        );
                        action = SummaryAction::AskClaude(q);
                    }

                    let close_btn = egui::Button::new(
                        RichText::new(t("Schlie\u{00df}en", "Close"))
                            .font(FontId::proportional(TYPE_SM))
                            .color(pal.ink),
                    )
                    .fill(pal.card)
                    .stroke(Stroke::new(1.0_f32, pal.rule))
                    .rounding(Rounding::same(6.0))
                    .min_size(Vec2::new(0.0, 26.0));
                    if ui
                        .add(close_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = SummaryAction::Close;
                    }
                });
            });
        }

        match action {
            SummaryAction::None => {}
            SummaryAction::ArmShutdown => {
                self.shutdown_armed_until = Some(Instant::now() + Duration::from_secs(4));
                ui.ctx().request_repaint_after(Duration::from_secs(4));
            }
            SummaryAction::ExecuteShutdown => {
                self.shutdown_armed_until = None;
                if let Some(exe) = system_shutdown_exe() {
                    if Command::new(exe)
                        .creation_flags(CREATE_NO_WINDOW)
                        .args([
                            "/s",
                            "/t",
                            "10",
                            "/c",
                            t(
                                "Gute Nacht. Strom-Widget f\u{00e4}hrt den PC herunter.",
                                "Good night. Strom-Widget is shutting the PC down.",
                            ),
                        ])
                        .spawn()
                        .is_ok()
                    {
                        self.shutdown_scheduled = true;
                    }
                }
            }
            SummaryAction::CancelShutdown => {
                self.shutdown_scheduled = false;
                if let Some(exe) = system_shutdown_exe() {
                    let _ = Command::new(exe)
                        .creation_flags(CREATE_NO_WINDOW)
                        .arg("/a")
                        .spawn();
                }
            }
            SummaryAction::AskClaude(q) => {
                self.ask_claude(&q, None, t("Fazit", "Summary"));
            }
            SummaryAction::Close => {
                let target = self.summary_return_tab;
                self.switch_tab(target);
            }
        }
    }

    pub(crate) fn open_summary_view(
        &mut self,
        sum: Option<SessionSummary>,
        title: &str,
        fresh: bool,
    ) {
        self.frozen_chart = None;
        self.shutdown_armed_until = None;
        if !fresh {
            self.shutdown_scheduled = false;
        }
        self.summary_title = title.to_string();
        self.summary_fresh = fresh;
        self.summary_return_tab = if fresh {
            ActiveTab::Live
        } else {
            ActiveTab::Sessions
        };
        if let Some(ref s) = sum {
            let detail = {
                let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
                mgr.load_session_detail(&s.id)
            };
            if let Some(detail) = detail {
                let pts: Vec<ChartPoint> = detail
                    .minutes
                    .iter()
                    .map(|m| ChartPoint {
                        t: m.t + 30_000,
                        w: m.avg,
                        cpu: Some(m.cpu),
                        gpu: Some(m.gpu),
                    })
                    .collect();
                self.frozen_chart = Some(FrozenChart {
                    points: pts,
                    from: s.start,
                    to: s.end,
                    spikes: detail.spikes,
                    label: format!("Session {}\u{2013}{}", fmt_clock(s.start), fmt_clock(s.end)),
                });
            }
        }
        self.active_summary = sum;
        self.active_tab = ActiveTab::Summary;
        self.sync_sensor_flags(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_system32_shutdown_exe() {
        let exe = system_shutdown_exe().expect("System32\\shutdown.exe exists on Windows");
        let s = exe.to_string_lossy().to_ascii_lowercase();
        assert!(s.ends_with(r"\system32\shutdown.exe"), "unexpected path: {s}");
        assert!(exe.is_absolute());
    }
}
