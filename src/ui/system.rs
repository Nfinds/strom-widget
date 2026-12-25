//! System & Ports tab: real-time search + interactive Filter Chips (`All | Web UIs | Dev | DBs` +
//! `Reset` link), crisp `✓ OAuth-safe` badge, explicit safe Web-UI scanner, `Copy` + `Open ↗` tool-pair
//! buttons, IPv6 `[::1]:port` formatting, category-colored process bars, and 2-column Cockpit layout.

use crate::format::{fmt_bytes, fmt_dec, fmt_rate};
use crate::i18n::t;
use crate::sensors::ListeningPortEntry;
use crate::theme::{
    card, draw_close_icon, draw_diag_arrow_icon, draw_shield_icon, draw_status_badge, pct_color,
    skin_layout, SkinLayout, StatusIcon, ThemePalette, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::bars::segmented;
use crate::ui::{draw_meter_bar, two_columns};
use crate::{PortFilter, ProcSort, StromWidgetApp};
use eframe::egui::{
    self, Align, Color32, CursorIcon, FontId, Layout, Margin, Pos2, Rect, RichText, Rounding,
    Sense, Stroke, Vec2,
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
        crate::elevation::open_url_unelevated(url);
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
    fields.iter().any(|f| f.to_ascii_lowercase().contains(q))
}

/// Returns true if a listening port represents a database / cache / message-broker service.
pub(crate) fn is_db_port(name: &str, port: u16) -> bool {
    const DB_PORTS: &[u16] = &[
        1433, 3306, 5432, 5672, 6333, 6379, 9092, 9200, 11211, 27017,
    ];
    if DB_PORTS.contains(&port) {
        return true;
    }
    let low = name.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "postgres"
            | "postgresql"
            | "mysqld"
            | "mariadbd"
            | "mongod"
            | "redis"
            | "redis-server"
            | "memcached"
            | "sqlservr"
            | "clickhouse"
            | "qdrant"
    )
}

/// Returns true if a listening port is a typical local developer server / runtime.
pub(crate) fn is_dev_port(name: &str, port: u16) -> bool {
    const DEV_PORTS: &[u16] = &[
        3000, 3001, 3030, 4000, 4173, 4200, 4321, 5000, 5173, 5174, 5500, 8000, 8080, 8081, 8443,
        8888, 9000,
    ];
    if DEV_PORTS.contains(&port) {
        return true;
    }
    let low = name.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "node"
            | "bun"
            | "deno"
            | "python"
            | "python3"
            | "py"
            | "uvicorn"
            | "gunicorn"
            | "ruby"
            | "php"
            | "go"
            | "cargo"
            | "dotnet"
            | "java"
            | "hugo"
            | "caddy"
            | "nginx"
    )
}

/// Evaluates whether a `ListeningPortEntry` passes the selected `PortFilter` chip.
pub(crate) fn port_matches_filter(p: &ListeningPortEntry, filter: PortFilter) -> bool {
    match filter {
        PortFilter::All => true,
        PortFilter::Web => p.is_web || p.web_url.is_some(),
        PortFilter::Dev => !is_db_port(&p.name, p.port) && is_dev_port(&p.name, p.port),
        PortFilter::Db => is_db_port(&p.name, p.port),
    }
}

/// Returns true whenever either a non-`All` filter chip or a non-empty search query is active.
pub(crate) fn has_active_port_filter(filter: PortFilter, query: &str) -> bool {
    filter != PortFilter::All || !query.trim().is_empty()
}

/// Resets both the active `PortFilter` chip and search query back to their calm default state.
pub(crate) fn reset_port_filters(filter: &mut PortFilter, query: &mut String) {
    *filter = PortFilter::All;
    query.clear();
}

struct UnifiedPortItem {
    title: String,
    proc_name: String,
    host_port: String,
    port: u16,
    pid: u32,
    web_url: Option<String>,
    is_web: bool,
    is_db: bool,
    is_lan: bool,
}

impl StromWidgetApp {
    // =========================================================================
    // TAB 4: SYSTEM & PORTS (Filter Chips, OAuth-Safe Scanner, Tool Pairs, Processes)
    // =========================================================================
    pub(crate) fn render_tab_system(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let wide = skin_layout(&self.settings.theme) == SkinLayout::Cockpit;

        // 6-KPI system strip on vertical layouts: 2 calm 3-column rows (CPU/RAM/GPU + Disk/Down/Up)
        if !wide {
            let gpu_pct = self.sys_view.gpu.or(self.reading.gpu_util).unwrap_or(0.0);
            let gpu_w = self.sys_view.gpu_w.unwrap_or(self.reading.parts.gpu.w);
            let gpu_lbl = if let Some(temp) = self.sys_view.gpu_temp.or(self.reading.gpu_temp) {
                format!("GPU {:.0} W \u{00b7} {:.0}\u{00b0}", gpu_w, temp)
            } else {
                "GPU".to_string()
            };
            let disk_total_bps = self.sys_view.disk_read_bps + self.sys_view.disk_write_bps;
            let disk_active = self.sys_view.disk_active_pct.clamp(0.0, 100.0);
            let disk_lbl = if disk_active >= 1.0 {
                format!("Disk \u{00b7} {:.0}%", disk_active)
            } else {
                "Disk".to_string()
            };

            let row1 = [
                (
                    "CPU".to_string(),
                    format!("{:.0}%", self.sys_view.cpu),
                    (self.sys_view.cpu / 100.0) as f32,
                    pal.cat_cpu,
                    pct_color(self.sys_view.cpu, pal),
                ),
                (
                    "RAM".to_string(),
                    format!("{:.0}%", self.sys_view.ram),
                    (self.sys_view.ram / 100.0) as f32,
                    pal.cat_mon,
                    pct_color(self.sys_view.ram, pal),
                ),
                (
                    gpu_lbl,
                    format!("{:.0}%", gpu_pct),
                    (gpu_pct / 100.0) as f32,
                    pal.cat_gpu,
                    pct_color(gpu_pct, pal),
                ),
            ];
            let row2 = [
                (
                    disk_lbl,
                    fmt_rate(disk_total_bps),
                    (disk_active / 100.0) as f32,
                    pal.cat_disk,
                    pal.ink,
                ),
                (
                    "\u{2193} Down".to_string(),
                    fmt_rate(self.sys_view.down),
                    ((self.sys_view.down / 10_485_760.0) as f32).clamp(0.0, 1.0),
                    pal.net_down,
                    pal.ink,
                ),
                (
                    "\u{2191} Up".to_string(),
                    fmt_rate(self.sys_view.up),
                    ((self.sys_view.up / 5_242_880.0) as f32).clamp(0.0, 1.0),
                    pal.net_up,
                    pal.ink,
                ),
            ];

            for (row_idx, figures) in [row1, row2].iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(6.0);
                }
                ui.columns(3, |cols| {
                    for (i, (lbl, val, share, col, num_col)) in figures.iter().enumerate() {
                        let ui = &mut cols[i];
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(lbl)
                                .font(FontId::proportional(TYPE_XS))
                                .color(pal.ink_muted),
                        );
                        ui.label(
                            RichText::new(val)
                                .font(FontId::monospace(if row_idx == 1 { TYPE_SM } else { TYPE_MD }))
                                .strong()
                                .color(*num_col),
                        );
                        let (bar, _) = ui.allocate_exact_size(
                            Vec2::new((ui.available_width() - 4.0).max(12.0), 3.0),
                            Sense::hover(),
                        );
                        draw_meter_bar(ui.painter(), bar, *share, *col, pal.input_ground);
                    }
                });
            }
            ui.add_space(10.0);
        }

        // Scanning feedback timer
        let scanning = self
            .web_scan_started_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(2200));
        if scanning {
            ctx.request_repaint_after(Duration::from_millis(400));
        } else {
            self.web_scan_started_at = None;
        }

        // 1. Toolbar Row: Search input + explicit safe "Scan Web UIs" button with shield micro-icon
        let scan_w = 128.0;
        let row_w = ui.available_width();
        let search_w = (row_w - scan_w - 8.0).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;

            egui::Frame::none()
                .fill(pal.card)
                .stroke(Stroke::new(1.0_f32, pal.rule_strong))
                .rounding(Rounding::same(8.0))
                .inner_margin(Margin::symmetric(9.0, 5.0))
                .show(ui, |ui| {
                    ui.set_width(search_w - 18.0);
                    ui.horizontal(|ui| {
                        let has_q = !self.sys_filter.is_empty();
                        let edit_w = (ui.available_width() - if has_q { 22.0 } else { 0.0 }).max(60.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.sys_filter)
                                .frame(false)
                                .desired_width(edit_w)
                                .hint_text(t(
                                    "Ports, Web-UIs oder Prozesse filtern ...",
                                    "Filter ports, web UIs, or processes ...",
                                )),
                        );
                        if has_q {
                            let (xr, xresp) =
                                ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::click());
                            let xresp = xresp.on_hover_cursor(CursorIcon::PointingHand);
                            draw_close_icon(
                                ui.painter(),
                                xr.center(),
                                7.0,
                                if xresp.hovered() {
                                    pal.ink
                                } else {
                                    pal.ink_muted
                                },
                            );
                            if xresp.on_hover_text(t("Filter leeren", "Clear filter")).clicked() {
                                self.sys_filter.clear();
                            }
                        }
                    });
                });

            // Explicit Scan Web UIs button with crisp vector shield icon
            let (btn_r, btn_resp) =
                ui.allocate_exact_size(Vec2::new(scan_w, 30.0), Sense::click());
            let btn_resp = btn_resp.on_hover_cursor(CursorIcon::PointingHand);
            let draw_r = if btn_resp.is_pointer_button_down_on() {
                btn_r.shrink(0.6)
            } else {
                btn_r
            };
            let bg = if btn_resp.hovered() {
                pal.hover
            } else {
                pal.input_ground
            };
            let border = if scanning {
                pal.action
            } else {
                pal.rule_strong
            };
            let fg = if scanning { pal.action } else { pal.ink };
            ui.painter()
                .rect(draw_r, Rounding::same(8.0), bg, Stroke::new(1.0_f32, border));
            let lbl = if scanning {
                t("Pr\u{00fc}ft ...", "Scanning ...")
            } else {
                t("Web-UIs pr\u{00fc}fen", "Scan Web UIs")
            };
            let g = ui
                .painter()
                .layout_no_wrap(lbl.to_string(), FontId::proportional(TYPE_SM), fg);
            let total_content = 12.0 + 5.0 + g.size().x;
            let sx = draw_r.center().x - total_content * 0.5;
            draw_shield_icon(ui.painter(), Pos2::new(sx + 6.0, draw_r.center().y), 12.0, fg);
            ui.painter().galley(
                Pos2::new(sx + 17.0, draw_r.center().y - g.size().y * 0.5),
                g,
                fg,
            );
            if btn_resp
                .on_hover_text(t(
                    "Pr\u{00fc}ft sichere lokale Ports per HTTP HEAD (ohne OAuth-/DB-Ports)",
                    "Safely probes non-OAuth/non-DB local ports via HTTP HEAD",
                ))
                .clicked()
            {
                self.web_scan_started_at = Some(Instant::now());
                self.sync_sensor_flags(true);
            }
        });

        // Build unified deduplicated port list combining `all_ports` and any extra `web` entries.
        let mut unified: Vec<UnifiedPortItem> = self
            .sys_view
            .all_ports
            .iter()
            .map(|p| {
                let web_match = self
                    .sys_view
                    .web
                    .iter()
                    .find(|w| w.port == p.port && w.pid == p.pid);
                let title = p
                    .web_title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| web_match.map(|w| w.title.as_str()).filter(|s| !s.is_empty()))
                    .unwrap_or(&p.name)
                    .to_string();
                let web_url = p
                    .web_url
                    .clone()
                    .or_else(|| web_match.map(|w| w.url.clone()));
                let is_lan = web_match.is_some_and(|w| w.lan)
                    || matches!(p.addr.trim(), "0.0.0.0" | "::" | "[::]");
                UnifiedPortItem {
                    title,
                    proc_name: p.name.clone(),
                    host_port: format_host_port(&p.addr, p.port),
                    port: p.port,
                    pid: p.pid,
                    is_web: p.is_web || web_url.is_some(),
                    is_db: is_db_port(&p.name, p.port),
                    web_url,
                    is_lan,
                }
            })
            .collect();
        for w in self.sys_view.web.iter() {
            if !unified.iter().any(|u| u.port == w.port && u.pid == w.pid) {
                let title = if w.title.is_empty() {
                    w.name.clone()
                } else {
                    w.title.clone()
                };
                unified.push(UnifiedPortItem {
                    title,
                    proc_name: w.name.clone(),
                    host_port: format!("127.0.0.1:{}", w.port),
                    port: w.port,
                    pid: w.pid,
                    web_url: Some(w.url.clone()),
                    is_web: true,
                    is_db: false,
                    is_lan: w.lan,
                });
            }
        }

        let total_ports = unified.len();
        let query = self.sys_filter.trim().to_ascii_lowercase();
        let has_active_filter = has_active_port_filter(self.sys_port_filter, &query);

        ui.add_space(7.0);

        // 2. Interactive Filter Chips Row (`All (N) | Web UIs | Dev | DBs` + `Reset` or `✓ OAuth-safe`)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let all_lbl = tr!("Alle ({})", "All ({})", total_ports);
            let chips: [(PortFilter, &str); 4] = [
                (PortFilter::All, &all_lbl),
                (PortFilter::Web, "Web-UIs"),
                (PortFilter::Dev, "Dev"),
                (PortFilter::Db, "DBs"),
            ];
            let soft_a = if pal.is_light { 0.11 } else { 0.16 };
            let line_a = if pal.is_light { 0.34 } else { 0.38 };

            for (kind, lbl) in chips {
                let on = self.sys_port_filter == kind;
                let g = ui.painter().layout_no_wrap(
                    lbl.to_string(),
                    FontId::proportional(TYPE_XS),
                    Color32::PLACEHOLDER,
                );
                let w = g.size().x + 16.0;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click());
                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                let (bg, border, fg) = if on {
                    (
                        pal.action.gamma_multiply(soft_a),
                        pal.action.gamma_multiply(line_a),
                        pal.action,
                    )
                } else if resp.hovered() {
                    (pal.hover, pal.rule_strong, pal.ink)
                } else {
                    (pal.card, pal.rule_strong, pal.ink_muted)
                };
                ui.painter()
                    .rect(r, Rounding::same(11.0), bg, Stroke::new(1.0_f32, border));
                ui.painter().galley(r.center() - g.size() * 0.5, g, fg);
                if resp.clicked() {
                    self.sys_port_filter = kind;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if has_active_filter {
                    let reset = ui
                        .add(
                            egui::Label::new(
                                RichText::new(t("Zur\u{00fc}cksetzen", "Reset"))
                                    .font(FontId::proportional(TYPE_XS))
                                    .underline()
                                    .color(pal.ink_muted),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if reset.clicked() {
                        reset_port_filters(&mut self.sys_port_filter, &mut self.sys_filter);
                    }
                } else if !self.settings.auto_probe_web_uis {
                    draw_status_badge(
                        ui,
                        StatusIcon::Check,
                        t("OAuth-sicher", "OAuth-safe"),
                        pal.ok,
                        pal.ok.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 }),
                        pal.ok.gamma_multiply(if pal.is_light { 0.28 } else { 0.34 }),
                    );
                }
            });
        });

        // Brief clipboard copy confirmation banner (auto-clears after 2 s)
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

        // Apply active filter chip + search query to unified ports
        let shown_ports: Vec<&UnifiedPortItem> = unified
            .iter()
            .filter(|item| {
                let entry_like = ListeningPortEntry {
                    port: item.port,
                    pid: item.pid,
                    name: item.proc_name.clone(),
                    addr: String::new(),
                    is_web: item.is_web,
                    web_title: None,
                    web_url: item.web_url.clone(),
                };
                if !port_matches_filter(&entry_like, self.sys_port_filter) {
                    return false;
                }
                let port_s = item.port.to_string();
                let pid_s = item.pid.to_string();
                let url_s = item.web_url.as_deref().unwrap_or("");
                matches_query(
                    &query,
                    &[
                        &item.title,
                        &item.proc_name,
                        &item.host_port,
                        &port_s,
                        &pid_s,
                        url_s,
                    ],
                )
            })
            .collect();

        ui.add_space(9.0);

        let mut copied_msg: Option<String> = None;
        let mut ask_ram_clicked = false;
        let mut next_proc_sort = self.proc_sort;

        if wide {
            // Cockpit 2-column System workspace: Left = Web UIs & Ports (57%), Right = Biggest Processes (43%)
            two_columns(ui, 0.57, 12.0, |left, right| {
                render_port_list(
                    left,
                    ctx,
                    pal,
                    &shown_ports,
                    has_active_filter,
                    &mut copied_msg,
                );
                render_processes_card(
                    right,
                    pal,
                    &self.sys_view.top,
                    &query,
                    &mut next_proc_sort,
                    true,
                );
                right.add_space(8.0);
                if render_ask_ram_button(right, pal) {
                    ask_ram_clicked = true;
                }
            });
        } else {
            // Vertical layout (Instrument, Rail, Label)
            render_port_list(
                ui,
                ctx,
                pal,
                &shown_ports,
                has_active_filter,
                &mut copied_msg,
            );
            ui.add_space(10.0);
            render_processes_card(
                ui,
                pal,
                &self.sys_view.top,
                &query,
                &mut next_proc_sort,
                false,
            );
            ui.add_space(8.0);
            if render_ask_ram_button(ui, pal) {
                ask_ram_clicked = true;
            }
        }

        self.proc_sort = next_proc_sort;
        if let Some(msg) = copied_msg {
            self.copy_feedback = Some((msg, Instant::now()));
        }
        if ask_ram_clicked {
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

/// Renders the unified Web UI & Listening Ports rows with `Copy` + `Open ↗` tool pairs.
fn render_port_list(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    ports: &[&UnifiedPortItem],
    has_active_filter: bool,
    copied_msg: &mut Option<String>,
) {
    if ports.is_empty() {
        card(ui, pal, 9.0, Vec2::new(11.0, 9.0), |ui| {
            let msg = if has_active_filter {
                t(
                    "Keine passenden Ports oder Web-UIs f\u{00fc}r diesen Filter.",
                    "No matching ports or web UIs for this filter.",
                )
            } else {
                t(
                    "Keine offenen lokalen Ports erkannt. F\u{00fc}r weitere Web-UIs oben auf \u{201e}Web-UIs pr\u{00fc}fen\u{201c} klicken.",
                    "No listening local ports detected. Click \"Scan Web UIs\" above to probe safe ports.",
                )
            };
            ui.label(
                RichText::new(msg)
                    .font(FontId::proportional(TYPE_SM))
                    .color(pal.ink_muted),
            );
        });
        return;
    }

    let copy_lbl = t("Kopieren", "Copy");
    let open_lbl = t("\u{00d6}ffnen", "Open");
    let copy_w = ui
        .painter()
        .layout_no_wrap(copy_lbl.to_string(), FontId::proportional(TYPE_XS), pal.ink)
        .size()
        .x
        + 16.0;
    let open_w = ui
        .painter()
        .layout_no_wrap(open_lbl.to_string(), FontId::proportional(TYPE_XS), pal.ink)
        .size()
        .x
        + 26.0;

    for (idx, item) in ports.iter().enumerate() {
        if idx > 0 {
            ui.add_space(6.0);
        }
        let row_w = ui.available_width();
        let row_h = 46.0;
        let (card_rect, _) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
        let cy = card_rect.center().y;

        let right_action_w = if item.web_url.is_some() {
            open_w
        } else if item.is_db {
            34.0
        } else {
            0.0
        };
        let action_gap = if right_action_w > 0.0 { 5.0 } else { 0.0 };
        let open_rect = Rect::from_min_size(
            Pos2::new(card_rect.right() - 8.0 - right_action_w, cy - 12.0),
            Vec2::new(right_action_w, 24.0),
        );
        let copy_rect = Rect::from_min_size(
            Pos2::new(open_rect.left() - action_gap - copy_w, cy - 12.0),
            Vec2::new(copy_w, 24.0),
        );

        let copy_resp = ui
            .interact(
                copy_rect,
                ui.id().with(("sys_port_copy", idx, item.port, item.pid)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        let open_resp = item.web_url.as_ref().map(|_| {
            ui.interact(
                open_rect,
                ui.id().with(("sys_port_open", idx, item.port, item.pid)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
        });

        let any_hover = copy_resp.hovered() || open_resp.as_ref().is_some_and(|r| r.hovered());
        ui.painter().rect(
            card_rect,
            Rounding::same(8.0),
            pal.card,
            Stroke::new(1.0_f32, if any_hover { pal.rule_strong } else { pal.rule }),
        );

        // 7px Category Dot
        let dot_col = if item.is_db {
            pal.cat_rest
        } else if item.is_lan {
            pal.net_up
        } else if item.is_web {
            pal.action
        } else {
            pal.ink_faint
        };
        ui.painter()
            .circle_filled(Pos2::new(card_rect.left() + 13.0, cy - 6.5), 3.5, dot_col);

        // Title + Mono metadata (`node · 127.0.0.1:3000 · PID 4120`), clipped cleanly before tool pair
        let text_left = card_rect.left() + 23.0;
        let text_right = (copy_rect.left() - 8.0).max(text_left + 32.0);
        let text_clip = Rect::from_min_max(
            Pos2::new(card_rect.left() + 8.0, card_rect.top()),
            Pos2::new(text_right, card_rect.bottom()),
        );
        let tp = ui.painter().with_clip_rect(text_clip);
        tp.text(
            Pos2::new(text_left, cy - 7.0),
            egui::Align2::LEFT_CENTER,
            &item.title,
            FontId::proportional(TYPE_SM),
            pal.ink,
        );
        let meta = format!(
            "{} \u{00b7} {} \u{00b7} PID {}",
            item.proc_name, item.host_port, item.pid
        );
        tp.text(
            Pos2::new(card_rect.left() + 10.0, cy + 8.0),
            egui::Align2::LEFT_CENTER,
            meta,
            FontId::monospace(TYPE_XS),
            pal.ink_muted,
        );

        // Tool Pair Button 1: Copy (URL for web UIs, host:port otherwise)
        let copy_draw = if copy_resp.is_pointer_button_down_on() {
            copy_rect.shrink(0.5)
        } else {
            copy_rect
        };
        ui.painter().rect(
            copy_draw,
            Rounding::same(6.0),
            if copy_resp.hovered() {
                pal.hover
            } else {
                pal.input_ground
            },
            Stroke::new(1.0_f32, pal.rule_strong),
        );
        ui.painter().text(
            copy_draw.center(),
            egui::Align2::CENTER_CENTER,
            copy_lbl,
            FontId::proportional(TYPE_XS),
            pal.ink,
        );
        let copy_target = item
            .web_url
            .clone()
            .unwrap_or_else(|| item.host_port.clone());
        if copy_resp
            .on_hover_text(tr!("Kopieren: {}", "Copy: {}", copy_target))
            .clicked()
        {
            ctx.copy_text(copy_target.clone());
            *copied_msg = Some(tr!("Kopiert: {}", "Copied: {}", copy_target));
        }

        // Tool Pair Button 2: Solid Emerald "Open ↗" (for Web UIs) OR calm "DB" tag (for DBs)
        if let (Some(url), Some(oresp)) = (&item.web_url, open_resp) {
            let odraw = if oresp.is_pointer_button_down_on() {
                open_rect.shrink(0.5)
            } else {
                open_rect
            };
            let fill = if oresp.hovered() {
                if pal.is_light {
                    pal.action.gamma_multiply(0.86)
                } else {
                    Color32::from_rgb(0x45, 0xDF, 0xAA)
                }
            } else {
                pal.action
            };
            ui.painter().rect(
                odraw,
                Rounding::same(6.0),
                fill,
                Stroke::new(1.0_f32, fill),
            );
            let og = ui.painter().layout_no_wrap(
                open_lbl.to_string(),
                FontId::proportional(TYPE_XS),
                pal.action_ink,
            );
            let inner_w = og.size().x + 4.0 + 7.0;
            let ox = odraw.center().x - inner_w * 0.5;
            ui.painter().galley(
                Pos2::new(ox, odraw.center().y - og.size().y * 0.5),
                og,
                pal.action_ink,
            );
            draw_diag_arrow_icon(
                ui.painter(),
                Pos2::new(ox + inner_w - 3.5, odraw.center().y),
                pal.action_ink,
            );
            if oresp
                .on_hover_text(tr!("\u{00d6}ffnen: {}", "Open: {}", url))
                .clicked()
            {
                open_safe_url(url);
            }
        } else if item.is_db {
            ui.painter().rect(
                open_rect,
                Rounding::same(6.0),
                pal.input_ground,
                Stroke::new(1.0_f32, pal.rule),
            );
            ui.painter().text(
                open_rect.center(),
                egui::Align2::CENTER_CENTER,
                "DB",
                FontId::monospace(TYPE_XS),
                pal.ink_muted,
            );
        }
    }
}

/// Renders the "Biggest Processes" card with `RAM | CPU | Name` switch and harmonized category-colored bars.
fn render_processes_card(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    top: &[crate::sensors::RamGroup],
    query: &str,
    proc_sort: &mut ProcSort,
    compact: bool,
) {
    card(ui, pal, 10.0, Vec2::new(11.0, 9.0), |ui| {
        let (proc_hdr, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(proc_hdr.left(), proc_hdr.center().y),
            egui::Align2::LEFT_CENTER,
            t("Gr\u{00f6}\u{00df}te Prozesse", "Biggest processes"),
            FontId::proportional(TYPE_MD),
            pal.ink,
        );
        let sort_modes = [ProcSort::Ram, ProcSort::Cpu, ProcSort::Disk, ProcSort::Name];
        let sel_sort = sort_modes
            .iter()
            .position(|s| *s == *proc_sort)
            .unwrap_or(0);
        if let Some(i) = segmented(
            ui,
            pal,
            proc_hdr,
            "proc_sort",
            &["RAM", "CPU", "Disk", t("Name", "Name")],
            sel_sort,
        ) {
            *proc_sort = sort_modes[i];
        }
        ui.add_space(7.0);

        let mut proc_indices: Vec<usize> = top
            .iter()
            .enumerate()
            .filter(|(_, g)| matches_query(query, &[&g.title, &g.n]))
            .map(|(i, _)| i)
            .collect();
        match *proc_sort {
            ProcSort::Ram => {
                proc_indices.sort_by(|&a, &b| top[b].mem.cmp(&top[a].mem));
            }
            ProcSort::Cpu => {
                proc_indices.sort_by(|&a, &b| {
                    top[b]
                        .cpu
                        .partial_cmp(&top[a].cpu)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            ProcSort::Disk => {
                proc_indices.sort_by(|&a, &b| {
                    top[b]
                        .disk_bps
                        .partial_cmp(&top[a].disk_bps)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| top[b].mem.cmp(&top[a].mem))
                });
            }
            ProcSort::Name => {
                proc_indices.sort_by(|&a, &b| {
                    top[a]
                        .title
                        .to_ascii_lowercase()
                        .cmp(&top[b].title.to_ascii_lowercase())
                });
            }
        }

        if proc_indices.is_empty() {
            ui.label(
                RichText::new(t("Keine passenden Prozesse.", "No matching processes."))
                    .font(FontId::proportional(TYPE_SM))
                    .color(pal.ink_muted),
            );
            return;
        }

        let max_mem = proc_indices
            .iter()
            .map(|&i| top[i].mem)
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let max_cpu = proc_indices
            .iter()
            .map(|&i| top[i].cpu)
            .fold(1.0_f64, f64::max) as f32;
        let max_disk = proc_indices
            .iter()
            .map(|&i| top[i].disk_bps)
            .fold(1024.0_f64, f64::max) as f32;

        // Harmonized Nativ+ category bar palette (`cat_cpu`, `cat_gpu`, `cat_rest`, `cat_mon`, `cat_psu`)
        let cat_palette = [
            pal.cat_cpu,
            pal.cat_gpu,
            pal.cat_rest,
            pal.cat_mon,
            pal.cat_psu,
        ];

        let name_w: f32 = if compact { 96.0 } else { 134.0 };
        let cpu_w: f32 = 42.0;
        let mem_w: f32 = if *proc_sort == ProcSort::Disk { 64.0 } else { 56.0 };
        for (rank, idx) in proc_indices.into_iter().enumerate() {
            if rank > 0 {
                ui.add_space(4.0);
            }
            let g = &top[idx];
            let (row, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
            let cy = row.center().y;
            let label = if g.count > 1 {
                format!("{} ({})", g.title, g.count)
            } else {
                g.title.clone()
            };
            ui.painter()
                .with_clip_rect(Rect::from_min_size(
                    row.min,
                    Vec2::new((name_w - 6.0).max(40.0), row.height()),
                ))
                .text(
                    Pos2::new(row.left(), cy),
                    egui::Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(TYPE_SM),
                    pal.ink,
                );

            let bar_left = row.left() + name_w;
            let bar_right = (row.right() - cpu_w - mem_w - 10.0).max(bar_left + 16.0);
            let bar_rect = Rect::from_min_max(
                Pos2::new(bar_left, cy - 3.0),
                Pos2::new(bar_right, cy + 3.0),
            );
            let share = match *proc_sort {
                ProcSort::Cpu => ((g.cpu as f32) / max_cpu).clamp(0.0, 1.0),
                ProcSort::Disk => ((g.disk_bps as f32) / max_disk).clamp(0.0, 1.0),
                _ => ((g.mem as f32) / max_mem).clamp(0.0, 1.0),
            };
            let bar_col = if *proc_sort == ProcSort::Disk {
                pal.cat_disk
            } else {
                cat_palette[rank % cat_palette.len()]
            };
            draw_meter_bar(ui.painter(), bar_rect, share, bar_col, pal.input_ground);

            let primary_txt = if *proc_sort == ProcSort::Disk {
                fmt_rate(g.disk_bps)
            } else {
                fmt_bytes(g.mem)
            };
            ui.painter().text(
                Pos2::new(row.right() - cpu_w - 4.0, cy),
                egui::Align2::RIGHT_CENTER,
                primary_txt,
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
    });
}

fn render_ask_ram_button(ui: &mut egui::Ui, pal: &ThemePalette) -> bool {
    let ask_ram = egui::Button::new(
        RichText::new(t(
            "Was kann ich schlie\u{00df}en? Claude fragen",
            "What can I close? Ask Claude",
        ))
        .font(FontId::proportional(TYPE_SM))
        .color(pal.ink),
    )
    .fill(pal.input_ground)
    .stroke(Stroke::new(1.0_f32, pal.rule_strong))
    .rounding(Rounding::same(7.0))
    .min_size(Vec2::new(0.0, 28.0));
    ui.add(ask_ram)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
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
    fn ipv6_and_ipv4_host_port_formatting_is_unambiguous() {
        assert_eq!(format_host_port("127.0.0.1", 5173), "127.0.0.1:5173");
        assert_eq!(format_host_port("::1", 5173), "[::1]:5173");
        assert_eq!(format_host_port("[::1]", 5173), "[::1]:5173");
        assert_eq!(format_host_port("::", 3000), "[::]:3000");
        assert_eq!(format_host_port("", 8080), ":8080");
    }

    #[test]
    fn port_filter_chips_classify_web_dev_and_db_cleanly() {
        let vite = ListeningPortEntry {
            port: 5173,
            pid: 4388,
            name: "node".into(),
            addr: "::1".into(),
            is_web: true,
            web_title: Some("Vite".into()),
            web_url: Some("http://localhost:5173/".into()),
        };
        let py_dev = ListeningPortEntry {
            port: 8000,
            pid: 5210,
            name: "python".into(),
            addr: "127.0.0.1".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };
        let custom_web = ListeningPortEntry {
            port: 11434,
            pid: 6100,
            name: "ollama".into(),
            addr: "127.0.0.1".into(),
            is_web: true,
            web_title: Some("Ollama".into()),
            web_url: Some("http://localhost:11434/".into()),
        };
        let pg = ListeningPortEntry {
            port: 5432,
            pid: 3016,
            name: "postgres".into(),
            addr: "127.0.0.1".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };
        let redis = ListeningPortEntry {
            port: 6379,
            pid: 2984,
            name: "redis-server".into(),
            addr: "127.0.0.1".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };
        let mongo = ListeningPortEntry {
            port: 27017,
            pid: 3340,
            name: "mongod".into(),
            addr: "::1".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };
        // A dev runtime bound to a DB port must classify as DB, never Dev.
        let node_on_pg = ListeningPortEntry {
            port: 5432,
            pid: 7001,
            name: "node".into(),
            addr: "127.0.0.1".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };
        let sys_rpc = ListeningPortEntry {
            port: 135,
            pid: 880,
            name: "svchost".into(),
            addr: "0.0.0.0".into(),
            is_web: false,
            web_title: None,
            web_url: None,
        };

        assert!(port_matches_filter(&vite, PortFilter::All));
        assert!(port_matches_filter(&vite, PortFilter::Web));
        assert!(port_matches_filter(&vite, PortFilter::Dev));
        assert!(!port_matches_filter(&vite, PortFilter::Db));

        assert!(port_matches_filter(&py_dev, PortFilter::All));
        assert!(!port_matches_filter(&py_dev, PortFilter::Web));
        assert!(port_matches_filter(&py_dev, PortFilter::Dev));
        assert!(!port_matches_filter(&py_dev, PortFilter::Db));

        assert!(port_matches_filter(&custom_web, PortFilter::All));
        assert!(port_matches_filter(&custom_web, PortFilter::Web));
        assert!(!port_matches_filter(&custom_web, PortFilter::Dev));
        assert!(!port_matches_filter(&custom_web, PortFilter::Db));

        for db in [&pg, &redis, &mongo, &node_on_pg] {
            assert!(port_matches_filter(db, PortFilter::All));
            assert!(!port_matches_filter(db, PortFilter::Web));
            assert!(!port_matches_filter(db, PortFilter::Dev));
            assert!(port_matches_filter(db, PortFilter::Db));
        }

        assert!(port_matches_filter(&sys_rpc, PortFilter::All));
        assert!(!port_matches_filter(&sys_rpc, PortFilter::Web));
        assert!(!port_matches_filter(&sys_rpc, PortFilter::Dev));
        assert!(!port_matches_filter(&sys_rpc, PortFilter::Db));
    }

    #[test]
    fn port_filter_reset_clears_active_chip_and_search_query() {
        let mut filter = PortFilter::All;
        let mut query = String::from("   ");
        assert!(!has_active_port_filter(filter, &query));

        filter = PortFilter::Db;
        assert!(has_active_port_filter(filter, &query));

        filter = PortFilter::All;
        query = "postgres".to_string();
        assert!(has_active_port_filter(filter, &query));

        filter = PortFilter::Dev;
        assert!(has_active_port_filter(filter, &query));

        reset_port_filters(&mut filter, &mut query);
        assert_eq!(filter, PortFilter::All);
        assert!(query.is_empty());
        assert!(!has_active_port_filter(filter, &query));
    }
}
