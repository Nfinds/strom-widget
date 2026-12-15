//! System & Ports tab: real-time search/filter, explicit safe Web-UI scanner, passive dev-server
//! hints, click-to-copy URL & PID, IPv6 `[::1]:port` formatting, and sortable process list.

use crate::format::{fmt_bytes, fmt_dec, fmt_rate};
use crate::i18n::t;
use crate::theme::{
    card, draw_close_icon, draw_diag_arrow_icon, draw_status_led, pct_color, section_title,
    ThemePalette, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::bars::segmented;
use crate::ui::draw_meter_bar;
use crate::{ProcSort, StromWidgetApp};
use eframe::egui::{
    self, Align, CursorIcon, FontId, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense, Stroke,
    Vec2,
};
use std::time::{Duration, Instant};

/// Only `http://` and `https://` URLs without whitespace or control characters may be passed to
/// `open::that_detached` (prevents `file://`, UNC, or custom protocol handler injection).
pub(crate) fn is_safe_http_url(url: &str) -> bool {
    let rest = if let Some(r) = url.strip_prefix("http://") {
        r
    } else if let Some(r) = url.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    !rest.is_empty() && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn open_safe_url(url: &str) {
    if is_safe_http_url(url) {
        let _ = open::that_detached(url);
    }
}

/// Formats an IPv4 or IPv6 host + port cleanly (`127.0.0.1:5173`, `[::1]:5173`, `[::]:3000`).
pub(crate) fn format_host_port(addr: &str, port: u16) -> String {
    let trimmed = addr.trim();
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        format!("[{}]:{}", trimmed, port)
    } else if trimmed.is_empty() {
        format!(":{}", port)
    } else {
        format!("{}:{}", trimmed, port)
    }
}

fn matches_query(q: &str, fields: &[&str]) -> bool {
    if q.is_empty() {
        return true;
    }
    fields
        .iter()
        .any(|f| f.to_ascii_lowercase().contains(q))
}

impl StromWidgetApp {
    // =========================================================================
    // TAB 4: SYSTEM & PORTS (Filter, Web UIs, Listening Ports + IPv6, Top Processes)
    // =========================================================================
    pub(crate) fn render_tab_system(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        // 1. CPU, RAM, download and upload KPIs.
        let figures = [
            (
                "CPU",
                format!("{:.0} %", self.sys_view.cpu),
                (self.sys_view.cpu / 100.0) as f32,
                pct_color(self.sys_view.cpu, pal),
            ),
            (
                "RAM",
                format!("{:.0} %", self.sys_view.ram),
                (self.sys_view.ram / 100.0) as f32,
                pct_color(self.sys_view.ram, pal),
            ),
            (
                "\u{2193} Download",
                fmt_rate(self.sys_view.down),
                ((self.sys_view.down / 10_485_760.0) as f32).clamp(0.0, 1.0),
                pal.net_down,
            ),
            (
                "\u{2191} Upload",
                fmt_rate(self.sys_view.up),
                ((self.sys_view.up / 5_242_880.0) as f32).clamp(0.0, 1.0),
                pal.net_up,
            ),
        ];
        ui.columns(4, |cols| {
            for (i, (lbl, val, share, col)) in figures.iter().enumerate() {
                let ui = &mut cols[i];
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new(*lbl)
                        .font(FontId::proportional(TYPE_XS))
                        .color(pal.ink_muted),
                );
                ui.label(
                    RichText::new(val)
                        .font(FontId::monospace(TYPE_LG))
                        .strong()
                        .color(pal.ink),
                );
                let (bar, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
                draw_meter_bar(ui.painter(), bar, *share, *col, pal.rule);
            }
        });
        ui.add_space(12.0);

        // 2. Real-time search/filter box across Web UIs, Ports, and Processes.
        egui::Frame::none()
            .fill(pal.input_ground)
            .stroke(Stroke::new(1.0_f32, pal.rule))
            .rounding(Rounding::same(7.0))
            .inner_margin(Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let has_filter = !self.sys_filter.is_empty();
                    let w = ui.available_width() - if has_filter { 26.0 } else { 0.0 };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sys_filter)
                            .frame(false)
                            .desired_width(w.max(80.0))
                            .hint_text(t(
                                "Ports, Web-UIs oder Prozesse filtern ...",
                                "Filter ports, web UIs, or processes ...",
                            )),
                    );
                    if has_filter {
                        let (x_rect, x_resp) =
                            ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
                        let x_resp = x_resp.on_hover_cursor(CursorIcon::PointingHand);
                        draw_close_icon(
                            ui.painter(),
                            x_rect.center(),
                            7.0,
                            if x_resp.hovered() {
                                pal.ink
                            } else {
                                pal.ink_muted
                            },
                        );
                        if x_resp.on_hover_text(t("Filter leeren", "Clear filter")).clicked() {
                            self.sys_filter.clear();
                        }
                    }
                });
            });

        // Brief clipboard copy confirmation banner (auto-clears after 2 s).
        let show_copy = self
            .copy_feedback
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(2))
            .map(|(msg, _)| msg.clone());
        if let Some(msg) = show_copy {
            ui.add_space(4.0);
            ui.label(
                RichText::new(msg)
                    .font(FontId::monospace(TYPE_XS))
                    .color(pal.ok),
            );
            ctx.request_repaint_after(Duration::from_millis(400));
        } else {
            self.copy_feedback = None;
        }
        ui.add_space(12.0);

        let query = self.sys_filter.trim().to_ascii_lowercase();

        // 3. Web Interfaces section with explicit "Scan Web UIs" button + subtle scanning state.
        let scanning = self
            .web_scan_started_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(2200));
        if scanning {
            ctx.request_repaint_after(Duration::from_millis(400));
        } else {
            self.web_scan_started_at = None;
        }

        let web_indices: Vec<usize> = self
            .sys_view
            .web
            .iter()
            .enumerate()
            .filter(|(_, w)| {
                let port_s = w.port.to_string();
                let pid_s = w.pid.to_string();
                matches_query(&query, &[&w.title, &w.name, &w.url, &port_s, &pid_s])
            })
            .map(|(i, _)| i)
            .collect();

        ui.horizontal(|ui| {
            let hdr = if self.sys_view.web.is_empty() {
                t("Web-Oberfl\u{00e4}chen", "Web interfaces").to_string()
            } else {
                tr!(
                    "Web-Oberfl\u{00e4}chen ({})",
                    "Web interfaces ({})",
                    web_indices.len()
                )
            };
            ui.label(
                RichText::new(hdr)
                    .font(FontId::proportional(TYPE_MD))
                    .color(pal.ink_muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn_lbl = if scanning {
                    t("Pr\u{00fc}ft ...", "Scanning ...")
                } else {
                    t("Web-UIs pr\u{00fc}fen", "Scan Web UIs")
                };
                let scan_btn = egui::Button::new(
                    RichText::new(btn_lbl)
                        .font(FontId::proportional(TYPE_SM))
                        .color(if scanning { pal.action } else { pal.ink }),
                )
                .fill(pal.card)
                .stroke(Stroke::new(
                    1.0_f32,
                    if scanning { pal.action } else { pal.rule_strong },
                ))
                .rounding(Rounding::same(6.0))
                .min_size(Vec2::new(0.0, 24.0));
                if ui
                    .add(scan_btn)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(t(
                        "Pr\u{00fc}ft sichere lokale Ports per HTTP HEAD nach Web-Oberfl\u{00e4}chen (ohne OAuth-/DB-Ports)",
                        "Safely scans local non-OAuth/non-DB ports via HTTP HEAD for web interfaces",
                    ))
                    .clicked()
                {
                    self.web_scan_started_at = Some(Instant::now());
                    self.sync_sensor_flags(true);
                }
            });
        });
        ui.add_space(6.0);

        let mut copied_msg: Option<String> = None;

        if web_indices.is_empty() {
            card(ui, pal, 8.0, Vec2::new(10.0, 8.0), |ui| {
                let empty_msg = if !query.is_empty() {
                    t(
                        "Keine passenden Web-Oberfl\u{00e4}chen f\u{00fc}r diesen Filter.",
                        "No matching web interfaces for this filter.",
                    )
                } else {
                    t(
                        "Bekannte lokale Dev-Server erscheinen hier passiv (0 Pakete). F\u{00fc}r weitere Ports oben auf \u{201e}Web-UIs pr\u{00fc}fen\u{201c} klicken.",
                        "Well-known local dev servers appear here passively (0 packets). Click \"Scan Web UIs\" above to probe other safe ports.",
                    )
                };
                ui.label(
                    RichText::new(empty_msg)
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink_muted),
                );
            });
        } else {
            let row_w = ui.available_width();
            let row_h = 44.0;
            for idx in web_indices {
                let w = &self.sys_view.web[idx];
                let (card_rect, _) =
                    ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
                let cy = card_rect.center().y;

                let port_str = format!(":{}", w.port);
                let port_galley =
                    ui.painter()
                        .layout_no_wrap(port_str, FontId::monospace(TYPE_SM), pal.ink);
                let port_text_w = port_galley.size().x;
                let pill_w = (10.0 + port_text_w + 8.0 + 20.0 + 3.0).max(66.0);
                let pill_h = 26.0;
                let pill_rect = Rect::from_min_size(
                    Pos2::new(card_rect.right() - 8.0 - pill_w, cy - pill_h * 0.5),
                    Vec2::new(pill_w, pill_h),
                );
                let pill_resp = ui
                    .interact(
                        pill_rect,
                        egui::Id::new(("web_port_pill", idx, w.port)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);

                // Compact Copy URL button right next to the Open pill.
                let copy_w = 40.0;
                let copy_rect = Rect::from_min_size(
                    Pos2::new(pill_rect.left() - 6.0 - copy_w, cy - 12.0),
                    Vec2::new(copy_w, 24.0),
                );
                let copy_resp = ui
                    .interact(
                        copy_rect,
                        egui::Id::new(("web_copy_url", idx, w.port)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);

                let card_border = if pill_resp.hovered() || copy_resp.hovered() {
                    pal.rule_strong
                } else {
                    pal.rule
                };
                ui.painter().rect(
                    card_rect,
                    Rounding::same(8.0),
                    pal.card,
                    Stroke::new(1.0_f32, card_border),
                );

                // 1. Status LED
                let led_center = Pos2::new(card_rect.left() + 15.0, cy);
                draw_status_led(ui.painter(), led_center, w.lan, pal);

                // 2. Title + Process/PID subtitle clipped cleanly before copy button
                let title = if w.title.is_empty() { &w.name } else { &w.title };
                let text_left = card_rect.left() + 28.0;
                let text_clip = Rect::from_min_max(
                    Pos2::new(text_left, card_rect.top()),
                    Pos2::new((copy_rect.left() - 6.0).max(text_left + 20.0), card_rect.bottom()),
                );
                let text_painter = ui.painter().with_clip_rect(text_clip);
                text_painter.text(
                    Pos2::new(text_left, cy - 6.8),
                    egui::Align2::LEFT_CENTER,
                    title,
                    FontId::proportional(TYPE_MD),
                    pal.ink,
                );
                let sub_str = format!(
                    "{} \u{00b7} PID {}{}",
                    w.name,
                    w.pid,
                    if w.lan {
                        " \u{00b7} LAN"
                    } else {
                        t(" \u{00b7} lokal", " \u{00b7} local")
                    }
                );
                text_painter.text(
                    Pos2::new(text_left, cy + 7.2),
                    egui::Align2::LEFT_CENTER,
                    sub_str,
                    FontId::monospace(TYPE_XS),
                    pal.ink_muted,
                );

                // Copy URL button
                ui.painter().rect(
                    copy_rect,
                    Rounding::same(6.0),
                    if copy_resp.hovered() {
                        pal.hover
                    } else {
                        pal.input_ground
                    },
                    Stroke::new(1.0_f32, pal.rule),
                );
                ui.painter().text(
                    copy_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    t("URL", "Copy"),
                    FontId::proportional(TYPE_XS),
                    if copy_resp.hovered() {
                        pal.ink
                    } else {
                        pal.ink_muted
                    },
                );
                if copy_resp
                    .on_hover_text(tr!("URL kopieren: {}", "Copy URL: {}", w.url))
                    .clicked()
                {
                    ctx.copy_text(w.url.clone());
                    copied_msg = Some(tr!("Kopiert: {}", "Copied: {}", w.url));
                }

                // 3. Port Open pill (":3000 [↗]")
                let bg_col = if pill_resp.hovered() {
                    pal.hover
                } else {
                    pal.input_ground
                };
                let border_col = if pill_resp.hovered() {
                    pal.action.gamma_multiply(0.7)
                } else {
                    pal.rule_strong
                };
                ui.painter().rect(
                    pill_rect,
                    Rounding::same(13.0),
                    bg_col,
                    Stroke::new(1.0_f32, border_col),
                );
                ui.painter().galley(
                    Pos2::new(pill_rect.left() + 10.0, cy - port_galley.size().y * 0.5),
                    port_galley,
                    pal.ink,
                );
                let circle_center = Pos2::new(pill_rect.right() - 13.0, cy);
                ui.painter().circle_filled(
                    circle_center,
                    10.0,
                    if pill_resp.hovered() {
                        pal.action
                    } else {
                        pal.action.gamma_multiply(0.20)
                    },
                );
                draw_diag_arrow_icon(
                    ui.painter(),
                    circle_center,
                    if pill_resp.hovered() {
                        pal.action_ink
                    } else {
                        pal.action
                    },
                );

                if pill_resp
                    .on_hover_text(tr!("\u{00d6}ffnen: {}", "Open: {}", w.url))
                    .clicked()
                {
                    open_safe_url(&w.url);
                }

                ui.add_space(5.0);
            }
        }

        ui.add_space(12.0);

        // 4. All Listening Ports (fixed aligned columns + IPv6 `[::1]:port` + click-to-copy PID).
        let port_indices: Vec<usize> = self
            .sys_view
            .all_ports
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                let port_s = p.port.to_string();
                let pid_s = p.pid.to_string();
                let hp = format_host_port(&p.addr, p.port);
                matches_query(&query, &[&p.name, &p.addr, &port_s, &pid_s, &hp])
            })
            .map(|(i, _)| i)
            .collect();

        let toggle_txt = if self.show_all_ports {
            t("ausblenden", "hide")
        } else {
            t("anzeigen", "show")
        };
        let toggle = section_title(
            ui,
            pal,
            &tr!("Belegte Ports ({})", "Used ports ({})", port_indices.len()),
            toggle_txt,
        );
        if toggle.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.show_all_ports = !self.show_all_ports;
        }

        if self.show_all_ports {
            if port_indices.is_empty() {
                card(ui, pal, 8.0, Vec2::new(10.0, 7.0), |ui| {
                    ui.label(
                        RichText::new(if query.is_empty() {
                            t("Keine offenen Ports gefunden.", "No listening ports detected.")
                        } else {
                            t("Keine passenden Ports.", "No matching ports.")
                        })
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink_muted),
                    );
                });
            } else {
                let any_open_btn = port_indices
                    .iter()
                    .any(|&idx| self.sys_view.all_ports[idx].web_url.is_some());
                let open_w = if any_open_btn { 46.0 } else { 0.0 };
                card(ui, pal, 8.0, Vec2::new(10.0, 7.0), |ui| {
                    for idx in port_indices {
                        let p = &self.sys_view.all_ports[idx];
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 24.0),
                            Sense::hover(),
                        );
                        let cy = row.center().y;
                        let pid_w = 72.0;
                        let addr_w = 112.0;
                        let name_right =
                            (row.right() - open_w - pid_w - addr_w - 8.0).max(row.left() + 60.0);

                        // Process name (left)
                        let name_clip = Rect::from_min_max(
                            row.min,
                            Pos2::new(name_right, row.bottom()),
                        );
                        ui.painter().with_clip_rect(name_clip).text(
                            Pos2::new(row.left(), cy),
                            egui::Align2::LEFT_CENTER,
                            &p.name,
                            FontId::proportional(TYPE_SM),
                            if p.is_web { pal.action } else { pal.ink },
                        );

                        // Address + port (`[::1]:5173` / `127.0.0.1:5432`)
                        let addr_left = name_right + 4.0;
                        let addr_clip = Rect::from_min_max(
                            Pos2::new(addr_left, row.top()),
                            Pos2::new(addr_left + addr_w, row.bottom()),
                        );
                        ui.painter().with_clip_rect(addr_clip).text(
                            Pos2::new(addr_left, cy),
                            egui::Align2::LEFT_CENTER,
                            format_host_port(&p.addr, p.port),
                            FontId::monospace(TYPE_XS),
                            pal.ink_muted,
                        );

                        // Clickable PID to copy (`PID 4120`)
                        let pid_left = row.right() - open_w - pid_w;
                        let pid_rect = Rect::from_min_max(
                            Pos2::new(pid_left, row.top()),
                            Pos2::new(pid_left + pid_w - 4.0, row.bottom()),
                        );
                        let pid_resp = ui
                            .interact(
                                pid_rect,
                                egui::Id::new(("port_pid_copy", idx, p.pid, p.port)),
                                Sense::click(),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        ui.painter().text(
                            Pos2::new(pid_rect.right(), cy),
                            egui::Align2::RIGHT_CENTER,
                            format!("PID {}", p.pid),
                            FontId::monospace(TYPE_XS),
                            if pid_resp.hovered() {
                                pal.ink
                            } else {
                                pal.ink_faint
                            },
                        );
                        if pid_resp
                            .on_hover_text(tr!("PID {} kopieren", "Copy PID {}", p.pid))
                            .clicked()
                        {
                            let s = p.pid.to_string();
                            ctx.copy_text(s.clone());
                            copied_msg = Some(tr!("Kopiert: PID {}", "Copied: PID {}", s));
                        }

                        // Optional Open pill for web/dev ports
                        if let Some(ref url) = p.web_url {
                            let btn_rect = Rect::from_min_size(
                                Pos2::new(row.right() - 42.0, cy - 10.0),
                                Vec2::new(42.0, 20.0),
                            );
                            let btn_resp = ui
                                .interact(
                                    btn_rect,
                                    egui::Id::new(("port_open", idx, p.port)),
                                    Sense::click(),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand);
                            ui.painter().rect(
                                btn_rect,
                                Rounding::same(5.0),
                                if btn_resp.hovered() {
                                    pal.action
                                } else {
                                    pal.input_ground
                                },
                                Stroke::new(1.0_f32, pal.rule_strong),
                            );
                            ui.painter().text(
                                btn_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                t("\u{00d6}ffnen", "Open"),
                                FontId::proportional(TYPE_XS),
                                if btn_resp.hovered() {
                                    pal.action_ink
                                } else {
                                    pal.action
                                },
                            );
                            if btn_resp.on_hover_text(url).clicked() {
                                open_safe_url(url);
                            }
                        }
                    }
                });
            }
            ui.add_space(10.0);
        }

        // 5. Top Processes with sort toggle (RAM / CPU / Name) & real-time search filter.
        let (proc_hdr, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(proc_hdr.left(), proc_hdr.center().y),
            egui::Align2::LEFT_CENTER,
            t("Gr\u{00f6}\u{00df}te Programme", "Biggest programs"),
            FontId::proportional(TYPE_MD),
            pal.ink_muted,
        );
        let sort_modes = [ProcSort::Ram, ProcSort::Cpu, ProcSort::Name];
        let sel_sort = sort_modes
            .iter()
            .position(|s| *s == self.proc_sort)
            .unwrap_or(0);
        if let Some(i) = segmented(
            ui,
            pal,
            proc_hdr,
            "proc_sort",
            &["RAM", "CPU", t("Name", "Name")],
            sel_sort,
        ) {
            self.proc_sort = sort_modes[i];
        }
        ui.add_space(6.0);

        let mut proc_indices: Vec<usize> = self
            .sys_view
            .top
            .iter()
            .enumerate()
            .filter(|(_, g)| matches_query(&query, &[&g.title, &g.n]))
            .map(|(i, _)| i)
            .collect();
        match self.proc_sort {
            ProcSort::Ram => {
                proc_indices.sort_by(|&a, &b| self.sys_view.top[b].mem.cmp(&self.sys_view.top[a].mem));
            }
            ProcSort::Cpu => {
                proc_indices.sort_by(|&a, &b| {
                    self.sys_view.top[b]
                        .cpu
                        .partial_cmp(&self.sys_view.top[a].cpu)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            ProcSort::Name => {
                proc_indices.sort_by(|&a, &b| {
                    self.sys_view.top[a]
                        .title
                        .to_ascii_lowercase()
                        .cmp(&self.sys_view.top[b].title.to_ascii_lowercase())
                });
            }
        }

        card(ui, pal, 8.0, Vec2::new(10.0, 8.0), |ui| {
            if proc_indices.is_empty() {
                ui.label(
                    RichText::new(t("Keine passenden Programme.", "No matching programs."))
                        .font(FontId::proportional(TYPE_SM))
                        .color(pal.ink_muted),
                );
            } else {
                let max_mem = proc_indices
                    .iter()
                    .map(|&i| self.sys_view.top[i].mem)
                    .max()
                    .unwrap_or(1)
                    .max(1) as f32;
                let max_cpu = proc_indices
                    .iter()
                    .map(|&i| self.sys_view.top[i].cpu)
                    .fold(1.0_f64, f64::max) as f32;

                let name_w = 148.0;
                let cpu_w = 50.0;
                let mem_w = 64.0;
                for idx in proc_indices {
                    let g = &self.sys_view.top[idx];
                    let (row, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), 22.0),
                        Sense::hover(),
                    );
                    let cy = row.center().y;
                    let label = if g.count > 1 {
                        format!("{} ({})", g.title, g.count)
                    } else {
                        g.title.clone()
                    };
                    ui.painter()
                        .with_clip_rect(Rect::from_min_size(
                            row.min,
                            Vec2::new(name_w - 8.0, row.height()),
                        ))
                        .text(
                            Pos2::new(row.left(), cy),
                            egui::Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(TYPE_SM),
                            pal.ink,
                        );

                    let bar_left = row.left() + name_w;
                    let bar_right = row.right() - cpu_w - mem_w - 10.0;
                    let bar_rect = Rect::from_min_max(
                        Pos2::new(bar_left, cy - 3.0),
                        Pos2::new(bar_right.max(bar_left + 16.0), cy + 3.0),
                    );
                    let share = match self.proc_sort {
                        ProcSort::Cpu => ((g.cpu as f32) / max_cpu).clamp(0.0, 1.0),
                        _ => ((g.mem as f32) / max_mem).clamp(0.0, 1.0),
                    };
                    draw_meter_bar(ui.painter(), bar_rect, share, pal.action, pal.rule);

                    ui.painter().text(
                        Pos2::new(row.right() - cpu_w, cy),
                        egui::Align2::RIGHT_CENTER,
                        fmt_bytes(g.mem),
                        FontId::monospace(TYPE_SM),
                        pal.ink,
                    );
                    ui.painter().text(
                        Pos2::new(row.right(), cy),
                        egui::Align2::RIGHT_CENTER,
                        format!("{} %", fmt_dec(g.cpu, 1)),
                        FontId::monospace(TYPE_XS),
                        pal.ink_muted,
                    );
                }
            }
        });

        if let Some(msg) = copied_msg {
            self.copy_feedback = Some((msg, Instant::now()));
        }

        ui.add_space(6.0);
        let ask_ram = egui::Button::new(
            RichText::new(t(
                "Was kann ich schlie\u{00df}en? Claude fragen",
                "What can I close? Ask Claude",
            ))
            .font(FontId::proportional(TYPE_SM))
            .color(pal.ink),
        )
        .fill(pal.card)
        .stroke(Stroke::new(1.0_f32, pal.rule_strong))
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(0.0, 26.0));
        if ui
            .add(ask_ram)
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
        {
            self.ask_claude(
                t(
                    "Welche Programme belegen gerade am meisten Arbeitsspeicher, brauche ich die gerade, und was kann ich gefahrlos schlie\u{00df}en?",
                    "Which programs are using the most memory right now, do I need them, and what can I safely close?",
                ),
                None,
                t("Was frisst RAM?", "What eats RAM?"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_validator_allows_http_https_and_rejects_other_schemes() {
        assert!(is_safe_http_url("http://localhost:5173/"));
        assert!(is_safe_http_url("https://localhost:8443/app"));
        assert!(is_safe_http_url("http://[::1]:3000/"));
        assert!(!is_safe_http_url("file:///C:/Windows/win.ini"));
        assert!(!is_safe_http_url(r"\\server\share\evil.exe"));
        assert!(!is_safe_http_url("ms-msdt:/id"));
        assert!(!is_safe_http_url("cmd:calc.exe"));
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(!is_safe_http_url("http://"));
        assert!(!is_safe_http_url("http://localhost:3000/bad path"));
        assert!(!is_safe_http_url("http://localhost:3000/\r\n"));
    }

    #[test]
    fn host_port_formatter_brackets_ipv6_cleanly() {
        assert_eq!(format_host_port("127.0.0.1", 5173), "127.0.0.1:5173");
        assert_eq!(format_host_port("::1", 3000), "[::1]:3000");
        assert_eq!(format_host_port("::", 8080), "[::]:8080");
        assert_eq!(format_host_port("[::1]", 4173), "[::1]:4173");
        assert_eq!(format_host_port("", 9000), ":9000");
    }

    #[test]
    fn matches_query_filters_fields_case_insensitively() {
        assert!(matches_query("", &["node", "5173"]));
        assert!(matches_query("vite", &["Vite + React", "node", "5173"]));
        assert!(matches_query("5173", &["Vite + React", "node", "5173"]));
        assert!(!matches_query("postgres", &["Vite + React", "node", "5173"]));
    }
}
