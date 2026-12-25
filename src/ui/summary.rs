//! Session summary ("Good night" receipt or archived session from History):
//! Critical Nativ+ danger semantics — coral/red solid danger button (`pal.danger_solid` +
//! `pal.danger_ink` + power icon) paired with a clear red consequence warning strip
//! (`System32\shutdown.exe` in 60 s), never green! Adaptive 2-column Cockpit layout.

use crate::format::{fmt_clock, fmt_day, fmt_dec, fmt_dur, fmt_euro};
use crate::i18n::t;
use crate::power::class_of;
use crate::session::{localize_reason, SessionSummary};
use crate::theme::{
    card, class_bg_color, draw_class_arrow, draw_power_icon, draw_warn_triangle_icon, is_brand,
    skin_layout, SkinLayout, ThemePalette, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::{draw_meter_bar, two_columns};
use crate::{ActiveTab, ChartPoint, FrozenChart, StromWidgetApp, CREATE_NO_WINDOW};
use eframe::egui::{
    self, Align, CursorIcon, FontId, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};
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

/// Builds chart points from archived `CompactMinute`s.
/// For v2.8+ archives where `compact_minutes_with_dedup` elided steady unchanged minutes,
/// carries forward the nearest preceding non-empty anchor's `top` so clicking any minute shows
/// the active apps. True legacy v2.6.0 archives (zero `top` anywhere) remain empty.
pub(crate) fn archived_minutes_to_chart_points(
    minutes: &[crate::session::CompactMinute],
) -> Vec<ChartPoint> {
    let has_any_top = minutes.iter().any(|m| !m.top.is_empty());
    let mut last_top: Vec<crate::session::MomentApp> = Vec::new();
    minutes
        .iter()
        .map(|m| {
            let top = if has_any_top {
                if !m.top.is_empty() {
                    last_top = m.top.clone();
                }
                if !m.top.is_empty() {
                    m.top.clone()
                } else {
                    last_top.clone()
                }
            } else {
                Vec::new()
            };
            ChartPoint {
                t: m.t + 30_000,
                w: m.avg,
                cpu: Some(m.cpu),
                gpu: Some(m.gpu),
                top,
            }
        })
        .collect()
}

impl StromWidgetApp {
    // =========================================================================
    // TAB 6: SESSION SUMMARY ("Good night" Receipt / Archived Session)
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
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t(
                        "Unter 5 Sekunden, daher keine Zusammenfassung gespeichert. Eine neue Session l\u{00e4}uft bereits.",
                        "Under 5 seconds, so no summary was saved. A new session is already running.",
                    ))
                    .font(FontId::proportional(TYPE_SM))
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

        let wide = skin_layout(&self.settings.theme) == SkinLayout::Cockpit;
        let has_chart = self.frozen_chart.is_some();
        let mut action = SummaryAction::None;

        if wide && has_chart {
            // Cockpit 2-column Summary: Left = Frozen Chart, Right = Totals + CPU bars + Red Shutdown section
            two_columns(ui, 0.46, 12.0, |left, right| {
                card(left, pal, 10.0, Vec2::new(12.0, 10.0), |ui| {
                    self.render_chart_with_options(ui, pal, 152.0, None, false);
                });
                if let Some(ref sum) = self.active_summary {
                    if !sum.top.is_empty() {
                        left.add_space(10.0);
                        render_summary_cpu_card(left, pal, sum);
                    }
                    action = render_summary_receipt_card(
                        right,
                        pal,
                        sum,
                        &self.summary_title,
                        self.summary_fresh,
                        self.shutdown_armed_until,
                        self.shutdown_scheduled,
                        false,
                    );
                }
            });
        } else {
            // Vertical layout (Instrument, Rail, Label) or Cockpit without frozen chart
            if has_chart {
                card(ui, pal, 10.0, Vec2::new(11.0, 9.0), |ui| {
                    self.render_chart_with_options(ui, pal, 106.0, None, false);
                });
                ui.add_space(10.0);
            }
            if let Some(ref sum) = self.active_summary {
                action = render_summary_receipt_card(
                    ui,
                    pal,
                    sum,
                    &self.summary_title,
                    self.summary_fresh,
                    self.shutdown_armed_until,
                    self.shutdown_scheduled,
                    true,
                );
            }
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
                            "60",
                            "/c",
                            t(
                                "Gute Nacht. Strom-Widget f\u{00e4}hrt den PC in 60 s herunter.",
                                "Good night. Strom-Widget is shutting the PC down in 60 s.",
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
        self.pinned_chart_moment = None;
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
                let pts = archived_minutes_to_chart_points(&detail.minutes);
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

#[allow(clippy::too_many_arguments)]
fn render_summary_receipt_card(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    sum: &SessionSummary,
    summary_title: &str,
    summary_fresh: bool,
    shutdown_armed_until: Option<Instant>,
    shutdown_scheduled: bool,
    include_cpu_bars: bool,
) -> SummaryAction {
    let mut action = SummaryAction::None;

    card(ui, pal, 10.0, Vec2::new(12.0, 11.0), |ui| {
        let cls = class_of(sum.avg_w);
        ui.horizontal(|ui| {
            let hdr = if summary_fresh {
                tr!(
                    "Gute-Nacht-Beleg \u{00b7} {}\u{2013}{}",
                    "Good-night receipt \u{00b7} {}\u{2013}{}",
                    fmt_clock(sum.start),
                    fmt_clock(sum.end)
                )
            } else {
                format!(
                    "{} \u{00b7} {} {}\u{2013}{}",
                    summary_title,
                    fmt_day(sum.start),
                    fmt_clock(sum.start),
                    fmt_clock(sum.end)
                )
            };
            ui.label(
                RichText::new(hdr)
                    .font(FontId::proportional(TYPE_MD))
                    .strong()
                    .color(pal.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if is_brand() {
                    let cls_lbl = tr!("Klasse {}", "Class {}", cls);
                    let cls_col = match cls {
                        "F" | "G" => pal.danger,
                        "D" | "E" => pal.warn,
                        _ => pal.ok,
                    };
                    let soft = if pal.is_light { 0.11 } else { 0.14 };
                    let line = if pal.is_light { 0.30 } else { 0.34 };
                    egui::Frame::none()
                        .fill(cls_col.gamma_multiply(soft))
                        .stroke(Stroke::new(1.0_f32, cls_col.gamma_multiply(line)))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(7.0, 2.0))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(cls_lbl)
                                    .font(FontId::monospace(TYPE_XS))
                                    .strong()
                                    .color(cls_col),
                            );
                        });
                } else {
                    let (ar, _) = ui.allocate_exact_size(Vec2::new(28.0, 16.0), Sense::hover());
                    draw_class_arrow(
                        ui.painter(),
                        ar,
                        6.0,
                        class_bg_color(cls),
                        cls,
                        pal,
                        TYPE_XS,
                    );
                }
            });
        });

        let reason = localize_reason(&sum.reason);
        if !reason.is_empty() && !summary_fresh {
            ui.label(
                RichText::new(reason.as_ref())
                    .font(FontId::proportional(TYPE_XS))
                    .color(pal.ink_muted),
            );
        }

        ui.add_space(9.0);

        // 3 Metric Tiles: Session | Avg / Peak | Projection
        let monthly_ct = (sum.cost / sum.dur_s.max(1.0)) * 3600.0 * 4.0 * 30.0;
        ui.columns(3, |cols| {
            let cells = [
                (
                    t("Sitzung", "Session"),
                    fmt_euro(sum.cost),
                    format!("{} kWh \u{00b7} {}", fmt_dec(sum.wh / 1000.0, 2), fmt_dur(sum.dur_s)),
                ),
                (
                    t("\u{00d8} / Peak", "Avg / Peak"),
                    format!("{:.0} W", sum.avg_w),
                    tr!("Peak {:.0} W", "Peak {:.0} W", sum.peak.w),
                ),
                (
                    t("Hochrechnung", "Projection"),
                    fmt_euro(monthly_ct),
                    t("bei 4 h/Tag", "at 4 h/day").to_string(),
                ),
            ];
            for (i, (k, v, s)) in cells.into_iter().enumerate() {
                egui::Frame::none()
                    .fill(pal.input_ground)
                    .stroke(Stroke::new(1.0_f32, pal.rule))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(9.0, 7.0))
                    .show(&mut cols[i], |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new(k)
                                .font(FontId::proportional(TYPE_XS))
                                .color(pal.ink_muted),
                        );
                        ui.label(
                            RichText::new(v)
                                .font(FontId::monospace(TYPE_LG))
                                .strong()
                                .color(pal.ink),
                        );
                        ui.label(
                            RichText::new(s)
                                .font(FontId::monospace(TYPE_XS))
                                .color(pal.ink_faint),
                        );
                    });
            }
        });

        // Optional inline CPU load bars (vertical layout)
        if include_cpu_bars && !sum.top.is_empty() {
            ui.add_space(10.0);
            render_summary_cpu_bars(ui, pal, sum);
        }

        // CRITICAL NATIV+ DANGER SEMANTICS: Red consequence warning strip for one-way shutdown
        if summary_fresh {
            ui.add_space(10.0);
            let warn_bg = pal
                .danger
                .gamma_multiply(if pal.is_light { 0.10 } else { 0.14 });
            let warn_border = pal
                .danger
                .gamma_multiply(if pal.is_light { 0.32 } else { 0.40 });
            egui::Frame::none()
                .fill(warn_bg)
                .stroke(Stroke::new(1.0_f32, warn_border))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(10.0, 8.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (ic_r, _) =
                            ui.allocate_exact_size(Vec2::new(13.0, 14.0), Sense::hover());
                        draw_warn_triangle_icon(ui.painter(), ic_r.center(), 12.0, pal.danger);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new(t(
                                    "Achtung (Einweg-Aktion): F\u{00e4}hrt diesen Windows-PC in 60 s herunter.",
                                    "One-way action: shuts down Windows in 60 s.",
                                ))
                                .font(FontId::proportional(TYPE_SM))
                                .strong()
                                .color(pal.danger),
                            );
                            ui.label(
                                RichText::new(t(
                                    "Direkter Aufruf von System32\\shutdown.exe (jederzeit abbrechbar).",
                                    "Calls System32\\shutdown.exe directly (can be cancelled anytime).",
                                ))
                                .font(FontId::monospace(TYPE_XS))
                                .color(pal.danger),
                            );
                        });
                    });
                });
        }

        ui.add_space(10.0);

        // Action Row: Coral/Red Solid Danger Shutdown button + Neutral Claude + Neutral Close
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            ui.spacing_mut().button_padding = Vec2::new(10.0, 5.0);

            if summary_fresh {
                if !shutdown_scheduled {
                    let armed_rem =
                        shutdown_armed_until.and_then(|t| t.checked_duration_since(Instant::now()));
                    let is_armed = armed_rem.is_some();
                    if let Some(rem) = armed_rem {
                        ui.ctx()
                            .request_repaint_after(rem.min(Duration::from_secs(4)));
                    }
                    let btn_txt = if is_armed {
                        t("Best\u{00e4}tigen: Jetzt herunterfahren", "Confirm: Shut down now")
                    } else {
                        t("PC herunterfahren (60 s)", "Shut down PC (60 s)")
                    };
                    let tg = ui.painter().layout_no_wrap(
                        btn_txt.to_string(),
                        FontId::proportional(TYPE_SM),
                        pal.danger_ink,
                    );
                    let btn_w = tg.size().x + 36.0;
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(btn_w, 30.0), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    let draw_r = if resp.is_pointer_button_down_on() {
                        r.shrink(0.6)
                    } else {
                        r
                    };
                    let fill = if resp.hovered() {
                        pal.danger_solid.gamma_multiply(1.08)
                    } else {
                        pal.danger_solid
                    };
                    let stroke = if is_armed {
                        Stroke::new(1.5_f32, pal.danger_ink)
                    } else {
                        Stroke::new(1.0_f32, pal.danger_solid)
                    };
                    ui.painter().rect(draw_r, Rounding::same(8.0), fill, stroke);
                    draw_power_icon(
                        ui.painter(),
                        Pos2::new(draw_r.left() + 14.0, draw_r.center().y),
                        13.0,
                        pal.danger_ink,
                    );
                    ui.painter().galley(
                        Pos2::new(draw_r.left() + 26.0, draw_r.center().y - tg.size().y * 0.5),
                        tg,
                        pal.danger_ink,
                    );
                    if resp.clicked() {
                        action = if is_armed {
                            SummaryAction::ExecuteShutdown
                        } else {
                            SummaryAction::ArmShutdown
                        };
                    }
                } else {
                    let abort_btn = egui::Button::new(
                        RichText::new(t(
                            "F\u{00e4}hrt in 60 s herunter \u{00b7} Abbrechen",
                            "Shutting down in 60 s \u{00b7} Cancel",
                        ))
                        .font(FontId::proportional(TYPE_SM))
                        .strong()
                        .color(pal.ink),
                    )
                    .fill(pal.hover)
                    .stroke(Stroke::new(1.0_f32, pal.danger))
                    .rounding(Rounding::same(8.0))
                    .min_size(Vec2::new(0.0, 30.0));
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
                RichText::new(t("Claude-Fazit", "Claude summary"))
                    .font(FontId::proportional(TYPE_SM))
                    .color(pal.ink),
            )
            .fill(pal.input_ground)
            .stroke(Stroke::new(1.0_f32, pal.rule_strong))
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(0.0, 30.0));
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
                RichText::new(if summary_fresh {
                    t("Nur Beleg schlie\u{00df}en", "Close receipt")
                } else {
                    t("Schlie\u{00df}en", "Close")
                })
                .font(FontId::proportional(TYPE_SM))
                .color(pal.ink_muted),
            )
            .fill(pal.input_ground)
            .stroke(Stroke::new(1.0_f32, pal.rule))
            .rounding(Rounding::same(8.0))
            .min_size(Vec2::new(0.0, 30.0));
            if ui
                .add(close_btn)
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                action = SummaryAction::Close;
            }
        });
    });

    action
}

fn render_summary_cpu_card(ui: &mut egui::Ui, pal: &ThemePalette, sum: &SessionSummary) {
    card(ui, pal, 10.0, Vec2::new(12.0, 9.0), |ui| {
        render_summary_cpu_bars(ui, pal, sum);
    });
}

fn render_summary_cpu_bars(ui: &mut egui::Ui, pal: &ThemePalette, sum: &SessionSummary) {
    ui.label(
        RichText::new(t("CPU-Last nach Programm", "CPU load by program"))
            .font(FontId::proportional(TYPE_SM))
            .strong()
            .color(pal.ink_muted),
    );
    ui.add_space(4.0);
    let tot_share: f64 = sum.top.iter().map(|p| p.share).sum::<f64>().max(1.0);
    let cat_cols = [pal.cat_cpu, pal.cat_gpu, pal.cat_rest, pal.cat_mon, pal.cat_psu];
    let name_w = 128.0;
    let pct_w = 42.0;
    for (idx, p) in sum.top.iter().enumerate() {
        let (row, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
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
            Pos2::new(bar_left, cy - 3.0),
            Pos2::new(bar_right, cy + 3.0),
        );
        draw_meter_bar(
            ui.painter(),
            bar_rect,
            (p.share / tot_share) as f32,
            cat_cols[idx % cat_cols.len()],
            pal.input_ground,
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

    #[test]
    fn archived_minutes_carry_forward_v28_dedup_and_preserve_legacy_v26_empty() {
        use crate::session::{CompactMinute, MomentApp};

        // v2.8+ archived session: steady minutes elided by dedup inherit nearest preceding anchor.
        let v28 = vec![
            CompactMinute {
                t: 60_000,
                avg: 150.0,
                max: 155.0,
                cpu: 30.0,
                gpu: 20.0,
                top: vec![MomentApp { n: "code".into(), c: 8.5, m: 1200 }],
            },
            CompactMinute {
                t: 120_000,
                avg: 151.0,
                max: 156.0,
                cpu: 31.0,
                gpu: 20.0,
                top: Vec::new(), // deduped steady minute
            },
            CompactMinute {
                t: 180_000,
                avg: 240.0,
                max: 270.0,
                cpu: 90.0,
                gpu: 60.0,
                top: vec![MomentApp { n: "blender".into(), c: 72.0, m: 3400 }],
            },
            CompactMinute {
                t: 240_000,
                avg: 242.0,
                max: 250.0,
                cpu: 88.0,
                gpu: 60.0,
                top: Vec::new(), // deduped steady minute after new anchor
            },
        ];
        let pts_v28 = archived_minutes_to_chart_points(&v28);
        assert_eq!(pts_v28[0].top[0].n, "code");
        assert_eq!(pts_v28[1].top[0].n, "code");
        assert_eq!(pts_v28[2].top[0].n, "blender");
        assert_eq!(pts_v28[3].top[0].n, "blender");

        // True legacy v2.6.0 archive (zero `top` anywhere): all points remain empty.
        let v26 = vec![
            CompactMinute { t: 60_000, avg: 150.0, max: 160.0, cpu: 30.0, gpu: 20.0, top: Vec::new() },
            CompactMinute { t: 120_000, avg: 180.0, max: 190.0, cpu: 40.0, gpu: 30.0, top: Vec::new() },
        ];
        let pts_v26 = archived_minutes_to_chart_points(&v26);
        assert!(pts_v26.iter().all(|p| p.top.is_empty()));
    }
}
