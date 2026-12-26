//! System & Ports tab: real-time search + interactive Filter Chips (`All | Web UIs | Dev | DBs` +
//! `Reset` link), crisp `✓ OAuth-safe` badge, explicit safe Web-UI scanner, `Copy` + `Open ↗` tool-pair
//! buttons, IPv6 `[::1]:port` formatting, category-colored process bars, and 2-column Cockpit layout.

use crate::format::{fmt_bytes, fmt_dec, fmt_rate};
use crate::i18n::t;
use crate::procs::{self, ProcPriority, ProcessEntry};
use crate::sensors::{ListeningPortEntry, RamGroup};
use crate::theme::{
    card, draw_check_icon, draw_chevron_icon, draw_close_icon, draw_diag_arrow_icon,
    draw_shield_icon, font_mono, font_semi, font_ui, pct_color, skin_layout, SkinLayout,
    ThemePalette, RADIUS_CONTROL, RADIUS_PILL, TYPE_MD, TYPE_SM, TYPE_XS,
};
use crate::ui::{draw_hover_row_bar, flat_action_button, pill_chip, two_columns};
use crate::{PortFilter, ProcSort, StromWidgetApp};
use eframe::egui::{
    self, Align, Color32, CursorIcon, Layout, Margin, Pos2, Rect, RichText, Rounding, Sense,
    Stroke, Vec2,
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

pub(crate) fn open_safe_url(url: &str) {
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

pub(crate) struct UnifiedPortItem {
    pub(crate) title: String,
    pub(crate) proc_name: String,
    pub(crate) host_port: String,
    pub(crate) port: u16,
    pub(crate) pid: u32,
    pub(crate) web_url: Option<String>,
    pub(crate) is_web: bool,
    pub(crate) is_db: bool,
    pub(crate) is_lan: bool,
}

fn draw_soft_pill_badge(ui: &mut egui::Ui, label: &str, fg: Color32, pal: &ThemePalette) {
    let g = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_semi(TYPE_XS), fg);
    let icon_w = 10.5;
    let gap = 4.0;
    let pad_x = 8.0;
    let h = (g.size().y + 6.0).max(20.0);
    let total_w = pad_x * 2.0 + icon_w + gap + g.size().x;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, h), Sense::hover());
    let bg = fg.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 });
    ui.painter().rect_filled(rect, Rounding::same(RADIUS_PILL), bg);
    let ic = Pos2::new(rect.left() + pad_x + icon_w * 0.5, rect.center().y);
    draw_check_icon(ui.painter(), ic, 10.0, fg);
    ui.painter().galley(
        Pos2::new(rect.left() + pad_x + icon_w + gap, rect.center().y - g.size().y * 0.5),
        g,
        fg,
    );
}

fn draw_hairline(ui: &mut egui::Ui, pal: &ThemePalette) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(r.left(), r.center().y), Pos2::new(r.right(), r.center().y)],
        Stroke::new(1.0_f32, pal.rule),
    );
}

/// Renders a disabled-aware flat action button (`flat_action_button` when enabled, muted at rest when disabled).
fn flat_action_btn_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    pal: &ThemePalette,
) -> egui::Response {
    if enabled {
        return flat_action_button(ui, label, pal, false);
    }
    let g = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_semi(TYPE_SM), pal.ink_faint);
    let pad_x = 10.0;
    let h = (g.size().y + 10.0).max(26.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + pad_x * 2.0, h), Sense::hover());
    ui.painter().galley(
        Pos2::new(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5),
        g,
        pal.ink_faint,
    );
    resp
}

impl StromWidgetApp {
    /// Collects the deduplicated unified list of passive listening ports merged with discovered web UIs.
    pub(crate) fn collect_unified_ports(&self) -> Vec<UnifiedPortItem> {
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
        unified
    }

    // =========================================================================
    // TAB 4: SYSTEM & PORTS (Filter Chips, OAuth-Safe Scanner, Tool Pairs, Processes)
    // =========================================================================
    pub(crate) fn render_tab_system(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let wide = skin_layout(&self.settings.theme) == SkinLayout::Horizon;

        // 6-KPI system strip: 1 panoramic 6-column row on Horizon (804 px),
        // or 2 calm 3-column rows on vertical layouts (Pulse 596 px / Label 460 px).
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

        let all_kpis = [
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
                pal.cat_ram,
                pct_color(self.sys_view.ram, pal),
            ),
            (
                gpu_lbl,
                format!("{:.0}%", gpu_pct),
                (gpu_pct / 100.0) as f32,
                pal.cat_gpu,
                pct_color(gpu_pct, pal),
            ),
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

        let draw_kpi_cell = |ui: &mut egui::Ui,
                             (lbl, val, share, col, num_col): &(String, String, f32, Color32, Color32)| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(
                    RichText::new(lbl)
                        .font(font_ui(TYPE_XS))
                        .color(pal.ink_muted),
                )
                .truncate(),
            );
            ui.label(
                RichText::new(val)
                    .font(font_semi(TYPE_MD))
                    .color(*num_col),
            );
            let (bar, _) = ui.allocate_exact_size(
                Vec2::new((ui.available_width() - 6.0).max(12.0), 3.0),
                Sense::hover(),
            );
            draw_hover_row_bar(ui.painter(), bar, *share, *col, pal);
        };

        if wide {
            ui.columns(6, |cols| {
                for (i, fig) in all_kpis.iter().enumerate() {
                    draw_kpi_cell(&mut cols[i], fig);
                }
            });
            ui.add_space(8.0);
        } else {
            for (row_idx, figures) in [&all_kpis[0..3], &all_kpis[3..6]].iter().enumerate() {
                if row_idx > 0 {
                    ui.add_space(7.0);
                }
                ui.columns(3, |cols| {
                    for (i, fig) in figures.iter().enumerate() {
                        draw_kpi_cell(&mut cols[i], fig);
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

            let search_frame = egui::Frame::none()
                .fill(pal.input_ground)
                .rounding(Rounding::same(RADIUS_CONTROL))
                .inner_margin(Margin::symmetric(10.0, 5.0))
                .show(ui, |ui| {
                    ui.set_width(search_w - 20.0);
                    let mut focused = false;
                    ui.horizontal(|ui| {
                        let has_q = !self.sys_filter.is_empty();
                        let edit_w = (ui.available_width() - if has_q { 22.0 } else { 0.0 }).max(60.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.sys_filter)
                                .frame(false)
                                .font(font_ui(TYPE_SM))
                                .desired_width(edit_w)
                                .hint_text(t(
                                    "Ports, Web-UIs oder Prozesse filtern ...",
                                    "Filter ports, web UIs, or processes ...",
                                )),
                        );
                        focused = resp.has_focus();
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
                    focused
                });
            if search_frame.inner {
                ui.painter().rect_stroke(
                    search_frame.response.rect,
                    Rounding::same(RADIUS_CONTROL),
                    Stroke::new(1.0_f32, pal.action),
                );
            }

            // Explicit Scan Web UIs button — calm soft/ghost control with crisp vector shield icon
            let (btn_r, btn_resp) =
                ui.allocate_exact_size(Vec2::new(scan_w, 30.0), Sense::click());
            let btn_resp = btn_resp.on_hover_cursor(CursorIcon::PointingHand);
            let draw_r = if btn_resp.is_pointer_button_down_on() {
                btn_r.shrink(0.5)
            } else {
                btn_r
            };
            let bg = if scanning {
                pal.action.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 })
            } else if btn_resp.hovered() {
                pal.hover
            } else {
                pal.input_ground
            };
            let fg = if scanning {
                pal.action
            } else if btn_resp.hovered() {
                pal.ink
            } else {
                pal.ink_muted
            };
            ui.painter()
                .rect_filled(draw_r, Rounding::same(RADIUS_CONTROL), bg);
            if btn_resp.has_focus() {
                ui.painter().rect_stroke(
                    draw_r,
                    Rounding::same(RADIUS_CONTROL),
                    Stroke::new(1.0_f32, pal.action),
                );
            }
            let lbl = if scanning {
                t("Pr\u{00fc}ft ...", "Scanning ...")
            } else {
                t("Web-UIs pr\u{00fc}fen", "Scan Web UIs")
            };
            let g = ui
                .painter()
                .layout_no_wrap(lbl.to_string(), font_semi(TYPE_SM), fg);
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
        let unified = self.collect_unified_ports();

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

            for (kind, lbl) in chips {
                let on = self.sys_port_filter == kind;
                if pill_chip(ui, lbl, on, pal.action, pal).clicked() {
                    self.sys_port_filter = kind;
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if has_active_filter {
                    let reset = ui
                        .add(
                            egui::Label::new(
                                RichText::new(t("Zur\u{00fc}cksetzen", "Reset"))
                                    .font(font_ui(TYPE_XS))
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
                    draw_soft_pill_badge(ui, t("OAuth-sicher", "OAuth-safe"), pal.ok, pal);
                }
            });
        });

        // Brief feedback banner for clipboard copy & port filter jump (auto-clears after 3 s)
        let show_copy = self
            .copy_feedback
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(3))
            .map(|(msg, _)| msg.clone());
        if let Some(msg) = show_copy {
            ui.add_space(4.0);
            ui.label(
                RichText::new(msg)
                    .font(font_mono(TYPE_XS))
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
        let mut proc_action = ProcUiAction::None;

        // Clear expired 4 s End-Tree confirmation and 3 s action feedback toast.
        if let Some((_, until)) = self.confirm_kill_tree.as_ref() {
            if Instant::now() >= *until {
                self.confirm_kill_tree = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(400));
            }
        }
        if let Some((_, _, at)) = self.proc_action_feedback {
            if at.elapsed() >= Duration::from_secs(3) {
                self.proc_action_feedback = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(400));
            }
        }

        let mut proc_state = ProcPanelState {
            proc_sort: &mut self.proc_sort,
            proc_grouped: &mut self.proc_grouped,
            selected_proc_key: &mut self.selected_proc_key,
            confirm_kill_tree: &mut self.confirm_kill_tree,
            proc_action_feedback: &mut self.proc_action_feedback,
            selected_proc_priority: &mut self.selected_proc_priority,
            demo_data: self.demo_data,
        };

        if wide {
            // Cockpit 2-column System workspace: Left = Web UIs & Ports (57%), Right = Processes (43%)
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
                    ctx,
                    pal,
                    &self.sys_view.top,
                    &self.sys_view.processes,
                    &self.sys_view.all_ports,
                    &query,
                    &mut proc_state,
                    true,
                    &mut proc_action,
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
                ctx,
                pal,
                &self.sys_view.top,
                &self.sys_view.processes,
                &self.sys_view.all_ports,
                &query,
                &mut proc_state,
                false,
                &mut proc_action,
            );
            ui.add_space(8.0);
            if render_ask_ram_button(ui, pal) {
                ask_ram_clicked = true;
            }
        }

        match proc_action {
            ProcUiAction::None => {}
            ProcUiAction::FilterPorts(filter_text) => {
                self.sys_port_filter = PortFilter::All;
                self.sys_filter = filter_text.clone();
                self.copy_feedback = Some((
                    tr!("Ports gefiltert: {}", "Filtered ports: {}", filter_text),
                    Instant::now(),
                ));
                self.scroll_system_top = true;
                ctx.request_repaint();
            }
            ProcUiAction::RefreshProcesses => {
                {
                    let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
                    guard.wake_now = true;
                }
                self.sensor_wake.notify_one();
            }
        }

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

/// Renders the unified Web UI & Listening Ports rows inside one calm card with 1 px hairlines,
/// hover highlights, flat `Copy` action buttons, and accent `Open ↗` pills.
fn render_port_list(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    ports: &[&UnifiedPortItem],
    has_active_filter: bool,
    copied_msg: &mut Option<String>,
) {
    card(ui, pal, 10.0, Vec2::new(6.0, 6.0), |ui| {
        if ports.is_empty() {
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
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(msg)
                            .font(font_ui(TYPE_SM))
                            .color(pal.ink_muted),
                    )
                    .wrap(),
                );
            });
            ui.add_space(4.0);
            return;
        }

        let copy_lbl = t("Kopieren", "Copy");
        let open_lbl = t("\u{00d6}ffnen", "Open");
        let copy_w = ui
            .painter()
            .layout_no_wrap(copy_lbl.to_string(), font_semi(TYPE_SM), pal.ink)
            .size()
            .x
            + 20.0;
        let open_w = ui
            .painter()
            .layout_no_wrap(open_lbl.to_string(), font_semi(TYPE_XS), pal.action_ink)
            .size()
            .x
            + 28.0;

        for (idx, item) in ports.iter().enumerate() {
            if idx > 0 {
                ui.add_space(2.0);
                let w = ui.available_width();
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
                ui.painter().line_segment(
                    [
                        Pos2::new(hr.left() + 8.0, hr.center().y),
                        Pos2::new(hr.right() - 8.0, hr.center().y),
                    ],
                    Stroke::new(1.0_f32, pal.rule),
                );
                ui.add_space(2.0);
            }

            let row_w = ui.available_width();
            let row_h = 46.0;
            let (row_rect, row_resp) =
                ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::hover());
            let cy = row_rect.center().y;

            let right_action_w = if item.web_url.is_some() {
                open_w
            } else if item.is_db {
                34.0
            } else {
                0.0
            };
            let action_gap = if right_action_w > 0.0 { 4.0 } else { 0.0 };
            let open_rect = Rect::from_min_size(
                Pos2::new(row_rect.right() - 6.0 - right_action_w, cy - 12.0),
                Vec2::new(right_action_w, 24.0),
            );
            let copy_rect = Rect::from_min_size(
                Pos2::new(open_rect.left() - action_gap - copy_w, cy - 13.0),
                Vec2::new(copy_w, 26.0),
            );

            let open_resp = item.web_url.as_ref().map(|_| {
                ui.interact(
                    open_rect,
                    ui.id().with(("sys_port_open", idx, item.port, item.pid)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
            });

            // Soft row hover highlight without individual box borders
            let ptr_in_row = row_resp.hovered()
                || open_resp.as_ref().is_some_and(|r| r.hovered())
                || ui.rect_contains_pointer(row_rect);
            if ptr_in_row {
                ui.painter().rect_filled(
                    row_rect,
                    Rounding::same(RADIUS_CONTROL),
                    pal.hover.gamma_multiply(0.65),
                );
            }

            // 7px Category Dot
            let dot_col = if item.is_db {
                pal.cat_ram
            } else if item.is_lan {
                pal.net_up
            } else if item.is_web {
                pal.action
            } else {
                pal.ink_faint
            };
            ui.painter()
                .circle_filled(Pos2::new(row_rect.left() + 12.0, cy - 7.0), 3.5, dot_col);

            // Title (SemiBold MD) + Mono metadata (`node · 127.0.0.1:3000 · PID 4120`), clipped cleanly
            let text_left = row_rect.left() + 22.0;
            let text_right = (copy_rect.left() - 6.0).max(text_left + 32.0);
            let text_clip = Rect::from_min_max(
                Pos2::new(row_rect.left() + 6.0, row_rect.top()),
                Pos2::new(text_right, row_rect.bottom()),
            );
            let tp = ui.painter().with_clip_rect(text_clip);
            tp.text(
                Pos2::new(text_left, cy - 7.5),
                egui::Align2::LEFT_CENTER,
                &item.title,
                font_semi(TYPE_MD),
                pal.ink,
            );
            let meta = format!(
                "{} \u{00b7} {} \u{00b7} PID {}",
                item.proc_name, item.host_port, item.pid
            );
            tp.text(
                Pos2::new(row_rect.left() + 8.0, cy + 8.5),
                egui::Align2::LEFT_CENTER,
                meta,
                font_mono(TYPE_XS),
                pal.ink_muted,
            );

            // Tool Pair Button 1: Flat borderless `Copy` ghost button (`super::flat_action_button`)
            let copy_target = item
                .web_url
                .clone()
                .unwrap_or_else(|| item.host_port.clone());
            let mut copy_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(copy_rect)
                    .id_salt(("sys_port_copy_ui", idx, item.port, item.pid))
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let copy_resp = flat_action_button(&mut copy_ui, copy_lbl, pal, false);
            if copy_resp
                .on_hover_text(tr!("Kopieren: {}", "Copy: {}", copy_target))
                .clicked()
            {
                ctx.copy_text(copy_target.clone());
                *copied_msg = Some(tr!("Kopiert: {}", "Copied: {}", copy_target));
            }

            // Tool Pair Button 2: Calm accent `Open ↗` pill OR subtle borderless `DB` pill tag
            if let (Some(url), Some(oresp)) = (&item.web_url, open_resp) {
                let odraw = if oresp.is_pointer_button_down_on() {
                    open_rect.shrink(0.5)
                } else {
                    open_rect
                };
                let fill = if oresp.hovered() && !pal.is_light {
                    pal.action
                } else {
                    pal.action_solid
                };
                ui.painter()
                    .rect_filled(odraw, Rounding::same(RADIUS_PILL), fill);
                if oresp.hovered() && pal.is_light {
                    ui.painter().rect_filled(
                        odraw,
                        Rounding::same(RADIUS_PILL),
                        Color32::from_rgba_unmultiplied(0, 0, 0, 28),
                    );
                }
                let og = ui.painter().layout_no_wrap(
                    open_lbl.to_string(),
                    font_semi(TYPE_XS),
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
                let db_rect = Rect::from_center_size(open_rect.center(), Vec2::new(32.0, 20.0));
                ui.painter().rect_filled(
                    db_rect,
                    Rounding::same(RADIUS_PILL),
                    pal.input_ground,
                );
                ui.painter().text(
                    db_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "DB",
                    font_mono(TYPE_XS),
                    pal.ink_muted,
                );
            }
        }
    });
}

enum ProcUiAction {
    None,
    FilterPorts(String),
    RefreshProcesses,
}

struct ProcPanelState<'a> {
    proc_sort: &'a mut ProcSort,
    proc_grouped: &'a mut bool,
    selected_proc_key: &'a mut Option<(bool, String, u32)>,
    confirm_kill_tree: &'a mut Option<((bool, String, u32), Instant)>,
    proc_action_feedback: &'a mut Option<(String, bool, Instant)>,
    selected_proc_priority: &'a mut Option<(u32, ProcPriority)>,
    demo_data: bool,
}

struct ProcRowModel {
    is_grouped: bool,
    name: String,
    title: String,
    count: usize,
    pid: u32,
    pids: Vec<u32>,
    create_time: Option<u64>,
    exe_path: Option<String>,
    cpu: f64,
    mem: u64,
    disk_bps: f64,
    net_bps: Option<f64>,
    has_ports: bool,
}

/// Borderless soft-pill segmented capsule drawn on `pal.input_ground` (`RADIUS_PILL`).
/// Returns clicked index and total width.
fn pill_segmented(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    row: Rect,
    id: &str,
    items: &[&str],
    selected: usize,
    right_align: bool,
) -> (Option<usize>, f32) {
    let galleys: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let font = if i == selected {
                font_semi(TYPE_XS)
            } else {
                font_ui(TYPE_XS)
            };
            ui.painter()
                .layout_no_wrap(l.to_string(), font, Color32::PLACEHOLDER)
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 14.0).collect();
    let h = 22.0;
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let left_x = if right_align {
        (row.right() - total).max(row.left())
    } else {
        row.left()
    };
    let outer = Rect::from_min_size(
        Pos2::new(left_x, row.center().y - h * 0.5),
        Vec2::new(total, h),
    );
    ui.painter()
        .rect_filled(outer, Rounding::same(RADIUS_PILL), pal.input_ground);
    let mut x = outer.left() + 2.0;
    let mut clicked = None;
    for (i, (g, bw)) in galleys.into_iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(Pos2::new(x, outer.top() + 2.0), Vec2::new(bw, h - 4.0));
        let resp = ui
            .interact(r, egui::Id::new((id, i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let active = i == selected;
        if active {
            if pal.is_light {
                ui.painter().rect(
                    r,
                    Rounding::same(RADIUS_PILL),
                    pal.card,
                    Stroke::new(1.0_f32, pal.rule),
                );
            } else {
                ui.painter().rect_filled(
                    r,
                    Rounding::same(RADIUS_PILL),
                    pal.action.gamma_multiply(0.16),
                );
            }
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(r, Rounding::same(RADIUS_PILL), pal.hover);
        }
        let fg = if active {
            pal.action
        } else if resp.hovered() {
            pal.ink
        } else {
            pal.ink_muted
        };
        let gs = g.size();
        ui.painter().galley(r.center() - gs * 0.5, g, fg);
        if resp.clicked() {
            clicked = Some(i);
        }
        x += bw;
    }
    (clicked, total)
}

pub(crate) fn fmt_disk_col(bps: f64) -> String {
    if !bps.is_finite() || bps < 1024.0 {
        "\u{2013}".to_string()
    } else if (100.0 * 1_048_576.0..1_073_741_824.0).contains(&bps) {
        format!("{:.0} MB/s", bps / 1_048_576.0)
    } else {
        fmt_rate(bps)
    }
}

/// Renders the actionable Processes card with `[Grouped | PID]` toggle, `[RAM | CPU | Disk | Name]`
/// sort control, adaptive columns across all 4 layouts, and an expandable inline action drawer.
#[allow(clippy::too_many_arguments)]
fn render_processes_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    top: &[RamGroup],
    processes: &[ProcessEntry],
    all_ports: &[ListeningPortEntry],
    query: &str,
    state: &mut ProcPanelState<'_>,
    compact: bool,
    action_out: &mut ProcUiAction,
) {
    card(ui, pal, 10.0, Vec2::new(11.0, 9.0), |ui| {
        let avail_w = ui.available_width();

        // Line 1: Title + right-aligned borderless pill toggle [Grouped | PID]
        let (hdr1, _) = ui.allocate_exact_size(Vec2::new(avail_w, 24.0), Sense::hover());
        ui.painter().text(
            Pos2::new(hdr1.left(), hdr1.center().y),
            egui::Align2::LEFT_CENTER,
            t("Prozesse", "Processes"),
            font_semi(TYPE_MD),
            pal.ink,
        );
        let view_idx = if *state.proc_grouped { 0 } else { 1 };
        let (view_clicked, _) = pill_segmented(
            ui,
            pal,
            hdr1,
            "proc_view_mode",
            &[t("Gruppiert", "Grouped"), "PID"],
            view_idx,
            true,
        );
        if let Some(i) = view_clicked {
            let next_grouped = i == 0;
            if *state.proc_grouped != next_grouped {
                *state.proc_grouped = next_grouped;
                *state.selected_proc_key = None;
                *state.confirm_kill_tree = None;
            }
        }

        ui.add_space(6.0);

        let has_etw = processes.iter().any(|p| p.net_bps.is_some())
            || top.iter().any(|g| g.net_bps.is_some());
        let show_net_col = !compact && has_etw && avail_w >= 436.0;

        // Shared column geometry aligned identically between headers and rows.
        // `disk_w` / `net_w` / `compact_pri_w` = 68 pt accommodates `1000 MB/s` cleanly in `font_semi(TYPE_SM)`.
        let chev_w: f32 = 16.0;
        let net_w: f32 = if show_net_col { 68.0 } else { 0.0 };
        let disk_w: f32 = 68.0;
        let ram_w: f32 = 56.0;
        let cpu_w: f32 = 42.0;
        let compact_sec_w: f32 = 46.0;
        let compact_pri_w: f32 = 68.0;

        // Line 2: Borderless sort pill chips [RAM | CPU | Disk | Name] + aligned column headers
        let sort_modes = [ProcSort::Ram, ProcSort::Cpu, ProcSort::Disk, ProcSort::Name];
        let sort_accent = |s: ProcSort| match s {
            ProcSort::Ram => pal.cat_ram,
            ProcSort::Cpu => pal.cat_cpu,
            ProcSort::Disk => pal.cat_disk,
            ProcSort::Name => pal.action,
        };
        let sort_labels = ["RAM", "CPU", "Disk", t("Name", "Name")];
        let sort_row_resp = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let start_x = ui.cursor().left();
            for (i, mode) in sort_modes.iter().enumerate() {
                let on = *state.proc_sort == *mode;
                if pill_chip(ui, sort_labels[i], on, sort_accent(*mode), pal).clicked() {
                    *state.proc_sort = *mode;
                }
            }
            ui.cursor().left() - start_x
        });
        let sort_w = sort_row_resp.inner;
        let hdr2 = sort_row_resp.response.rect;

        let draw_col_headers = |painter: &egui::Painter, rect: Rect| {
            let cy = rect.center().y;
            let font = font_ui(TYPE_XS);
            if compact {
                let (pri_lbl, sec_lbl) = match *state.proc_sort {
                    ProcSort::Disk => ("Disk", "CPU"),
                    ProcSort::Cpu => ("CPU", "RAM"),
                    _ => ("RAM", "CPU"),
                };
                let sec_right = rect.right() - chev_w - 2.0;
                let pri_right = sec_right - compact_sec_w - 4.0;
                painter.text(
                    Pos2::new(pri_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    pri_lbl,
                    font.clone(),
                    pal.ink_muted,
                );
                painter.text(
                    Pos2::new(sec_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    sec_lbl,
                    font,
                    pal.ink_muted,
                );
            } else {
                let net_right = rect.right() - chev_w - 2.0;
                let disk_right = net_right - net_w;
                let ram_right = disk_right - disk_w - 4.0;
                let cpu_right = ram_right - ram_w - 4.0;
                if show_net_col {
                    painter.text(
                        Pos2::new(net_right, cy),
                        egui::Align2::RIGHT_CENTER,
                        t("Netz", "Net"),
                        font.clone(),
                        pal.ink_muted,
                    );
                }
                painter.text(
                    Pos2::new(disk_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    "Disk",
                    font.clone(),
                    pal.ink_muted,
                );
                painter.text(
                    Pos2::new(ram_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    "RAM",
                    font.clone(),
                    pal.ink_muted,
                );
                painter.text(
                    Pos2::new(cpu_right, cy),
                    egui::Align2::RIGHT_CENTER,
                    "CPU",
                    font,
                    pal.ink_muted,
                );
            }
        };

        let vertical_cols_w = chev_w + 2.0 + net_w + disk_w + 4.0 + ram_w + 4.0 + cpu_w + 8.0;
        if !compact && sort_w + vertical_cols_w <= avail_w {
            draw_col_headers(ui.painter(), Rect::from_min_max(hdr2.min, Pos2::new(hdr2.left() + avail_w, hdr2.bottom())));
        } else {
            ui.add_space(4.0);
            let (sub_hdr, _) = ui.allocate_exact_size(Vec2::new(avail_w, 14.0), Sense::hover());
            draw_col_headers(ui.painter(), sub_hdr);
        }

        // Inline 3 s feedback toast for process actions (terminate, priority, copy, location)
        if let Some((ref msg, is_err, _)) = *state.proc_action_feedback {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    RichText::new(msg)
                        .font(font_mono(TYPE_XS))
                        .color(if is_err { pal.danger } else { pal.ok }),
                )
                .wrap(),
            );
        }

        ui.add_space(4.0);
        draw_hairline(ui, pal);
        ui.add_space(4.0);

        // Build filtered + sorted unified row models for Grouped vs Flat PID mode.
        let mut rows: Vec<ProcRowModel> = if *state.proc_grouped {
            top.iter()
                .filter_map(|g| {
                    // Only attach `create_time` and `exe_path` when `rep_pid` matches an exact
                    // entry in `processes` (never mix PID A with PID B's creation time or path).
                    let rep_pid = g.rep_pid;
                    let rep_entry = (rep_pid != 0)
                        .then(|| processes.iter().find(|p| p.pid == rep_pid))
                        .flatten();
                    let exe_path = rep_entry.and_then(|p| p.exe_path.clone());
                    let create_time = rep_entry.map(|p| p.create_time).filter(|&v| v != 0);
                    let rep_pid_s = rep_pid.to_string();
                    let exe_s = exe_path.as_deref().unwrap_or("");
                    let pid_match = !query.is_empty()
                        && g.pids.iter().any(|p| p.to_string().contains(query));
                    if !pid_match && !matches_query(query, &[&g.title, &g.n, &rep_pid_s, exe_s]) {
                        return None;
                    }
                    let has_ports = all_ports.iter().any(|port| {
                        (rep_pid != 0 && port.pid == rep_pid)
                            || g.pids.contains(&port.pid)
                            || port.name.eq_ignore_ascii_case(&g.n)
                    });
                    Some(ProcRowModel {
                        is_grouped: true,
                        name: g.n.clone(),
                        title: g.title.clone(),
                        count: g.count.max(1),
                        pid: rep_pid,
                        pids: if g.pids.is_empty() && rep_pid != 0 {
                            vec![rep_pid]
                        } else {
                            g.pids.clone()
                        },
                        create_time,
                        exe_path,
                        cpu: g.cpu,
                        mem: g.mem,
                        disk_bps: g.disk_bps,
                        net_bps: g.net_bps,
                        has_ports,
                    })
                })
                .collect()
        } else {
            processes
                .iter()
                .filter_map(|p| {
                    let pid_s = p.pid.to_string();
                    let exe_s = p.exe_path.as_deref().unwrap_or("");
                    if !matches_query(query, &[&p.title, &p.name, &pid_s, exe_s]) {
                        return None;
                    }
                    let has_ports = all_ports.iter().any(|port| port.pid == p.pid);
                    Some(ProcRowModel {
                        is_grouped: false,
                        name: p.name.clone(),
                        title: p.title.clone(),
                        count: 1,
                        pid: p.pid,
                        pids: vec![p.pid],
                        create_time: (p.create_time != 0).then_some(p.create_time),
                        exe_path: p.exe_path.clone(),
                        cpu: p.cpu,
                        mem: p.mem,
                        disk_bps: p.disk_bps,
                        net_bps: p.net_bps,
                        has_ports,
                    })
                })
                .collect()
        };

        match *state.proc_sort {
            ProcSort::Ram => {
                rows.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.pid.cmp(&b.pid)));
            }
            ProcSort::Cpu => {
                rows.sort_by(|a, b| {
                    b.cpu
                        .partial_cmp(&a.cpu)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.mem.cmp(&a.mem))
                });
            }
            ProcSort::Disk => {
                rows.sort_by(|a, b| {
                    b.disk_bps
                        .partial_cmp(&a.disk_bps)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.mem.cmp(&a.mem))
                });
            }
            ProcSort::Name => {
                rows.sort_by(|a, b| {
                    a.title
                        .to_ascii_lowercase()
                        .cmp(&b.title.to_ascii_lowercase())
                        .then_with(|| a.pid.cmp(&b.pid))
                });
            }
        }

        if rows.is_empty() {
            let msg = if query.is_empty() {
                t("Keine Prozesse verf\u{00fc}gbar.", "No processes available.")
            } else {
                t("Keine passenden Prozesse.", "No matching processes.")
            };
            ui.label(
                RichText::new(msg)
                    .font(font_ui(TYPE_SM))
                    .color(pal.ink_muted),
            );
            return;
        }

        let max_mem = rows.iter().map(|r| r.mem).max().unwrap_or(1).max(1) as f32;
        let max_cpu = rows
            .iter()
            .map(|r| r.cpu)
            .fold(1.0_f64, f64::max) as f32;
        let max_disk = rows
            .iter()
            .map(|r| r.disk_bps)
            .fold(1024.0_f64, f64::max) as f32;
        let sort_bar_col = sort_accent(*state.proc_sort);

        let max_list_h = if compact { 210.0 } else { 320.0 };
        egui::ScrollArea::vertical()
            .id_salt("sys_proc_list")
            .max_height(max_list_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (rank, r) in rows.iter().enumerate() {
                    if rank > 0 {
                        ui.add_space(2.0);
                    }
                    // Stable drawer key: grouped rows key by app name `(true, name, 0)` so RAM
                    // rank swaps between instances never collapse the drawer or disarm confirmation.
                    let row_key = if r.is_grouped {
                        (true, r.name.clone(), 0u32)
                    } else {
                        (false, r.name.clone(), r.pid)
                    };
                    let is_open = state.selected_proc_key.as_ref() == Some(&row_key);
                    let row_w = ui.available_width();
                    let (row_rect, row_resp) =
                        ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                    let row_resp = row_resp.on_hover_cursor(CursorIcon::PointingHand);

                    if is_open || row_resp.hovered() {
                        ui.painter().rect_filled(
                            row_rect,
                            Rounding::same(RADIUS_CONTROL),
                            if is_open {
                                pal.input_ground
                            } else {
                                pal.hover.gamma_multiply(0.65)
                            },
                        );
                    }

                    // Hover-card row anatomy: SemiBold name + muted ×N / #PID + right-aligned tabular figures,
                    // with a sleek 3 px colored progress bar directly below.
                    let cy = row_rect.top() + 12.5;
                    let chev_center = Pos2::new(row_rect.right() - 8.0, cy);
                    draw_chevron_icon(
                        ui.painter(),
                        chev_center,
                        is_open,
                        if is_open || row_resp.hovered() {
                            pal.ink
                        } else {
                            pal.ink_muted
                        },
                    );

                    let name_right = if compact {
                        let sec_right = row_rect.right() - chev_w - 2.0;
                        let pri_right = sec_right - compact_sec_w - 4.0;
                        let (pri_txt, sec_txt) = match *state.proc_sort {
                            ProcSort::Disk => (
                                fmt_disk_col(r.disk_bps),
                                format!("{}%", fmt_dec(r.cpu, 1)),
                            ),
                            ProcSort::Cpu => (
                                format!("{}%", fmt_dec(r.cpu, 1)),
                                fmt_bytes(r.mem),
                            ),
                            _ => (fmt_bytes(r.mem), format!("{}%", fmt_dec(r.cpu, 1))),
                        };
                        ui.painter().text(
                            Pos2::new(pri_right, cy),
                            egui::Align2::RIGHT_CENTER,
                            pri_txt,
                            font_semi(TYPE_SM),
                            pal.ink,
                        );
                        ui.painter().text(
                            Pos2::new(sec_right, cy),
                            egui::Align2::RIGHT_CENTER,
                            sec_txt,
                            font_ui(TYPE_SM),
                            pal.ink_muted,
                        );
                        (pri_right - compact_pri_w - 6.0).max(row_rect.left() + 56.0)
                    } else {
                        let net_right = row_rect.right() - chev_w - 2.0;
                        let disk_right = net_right - net_w;
                        let ram_right = disk_right - disk_w - 4.0;
                        let cpu_right = ram_right - ram_w - 4.0;
                        if show_net_col {
                            let net_txt = r
                                .net_bps
                                .map(fmt_disk_col)
                                .unwrap_or_else(|| "\u{2013}".to_string());
                            ui.painter().text(
                                Pos2::new(net_right, cy),
                                egui::Align2::RIGHT_CENTER,
                                net_txt,
                                font_ui(TYPE_SM),
                                pal.ink_muted,
                            );
                        }
                        let disk_active = *state.proc_sort == ProcSort::Disk;
                        ui.painter().text(
                            Pos2::new(disk_right, cy),
                            egui::Align2::RIGHT_CENTER,
                            fmt_disk_col(r.disk_bps),
                            if disk_active {
                                font_semi(TYPE_SM)
                            } else {
                                font_ui(TYPE_SM)
                            },
                            if disk_active { pal.ink } else { pal.ink_muted },
                        );
                        let ram_active =
                            *state.proc_sort == ProcSort::Ram || *state.proc_sort == ProcSort::Name;
                        ui.painter().text(
                            Pos2::new(ram_right, cy),
                            egui::Align2::RIGHT_CENTER,
                            fmt_bytes(r.mem),
                            if ram_active {
                                font_semi(TYPE_SM)
                            } else {
                                font_ui(TYPE_SM)
                            },
                            if ram_active { pal.ink } else { pal.ink_muted },
                        );
                        let cpu_active = *state.proc_sort == ProcSort::Cpu;
                        ui.painter().text(
                            Pos2::new(cpu_right, cy),
                            egui::Align2::RIGHT_CENTER,
                            format!("{}%", fmt_dec(r.cpu, 1)),
                            if cpu_active {
                                font_semi(TYPE_SM)
                            } else {
                                font_ui(TYPE_SM)
                            },
                            if cpu_active { pal.ink } else { pal.ink_muted },
                        );
                        (cpu_right - cpu_w - 6.0).max(row_rect.left() + 56.0)
                    };

                    let name_clip = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 6.0, row_rect.top()),
                        Pos2::new(name_right, row_rect.bottom()),
                    );
                    let np = ui.painter().with_clip_rect(name_clip);
                    let title_g = np.layout_no_wrap(
                        r.title.clone(),
                        font_semi(TYPE_MD),
                        pal.ink,
                    );
                    let title_w = title_g.size().x;
                    np.galley(
                        Pos2::new(row_rect.left() + 6.0, cy - title_g.size().y * 0.5),
                        title_g,
                        pal.ink,
                    );
                    if r.is_grouped && r.count > 1 {
                        np.text(
                            Pos2::new(row_rect.left() + 6.0 + title_w + 5.0, cy + 0.5),
                            egui::Align2::LEFT_CENTER,
                            format!("\u{00d7}{}", r.count),
                            font_ui(TYPE_XS),
                            pal.ink_muted,
                        );
                    } else if !r.is_grouped {
                        np.text(
                            Pos2::new(row_rect.left() + 6.0 + title_w + 6.0, cy + 0.5),
                            egui::Align2::LEFT_CENTER,
                            format!("#{}", r.pid),
                            font_mono(TYPE_XS),
                            pal.ink_muted,
                        );
                    }

                    // Sleek 3 px hover-card progress bar directly beneath the row
                    let share = match *state.proc_sort {
                        ProcSort::Cpu => ((r.cpu as f32) / max_cpu).clamp(0.0, 1.0),
                        ProcSort::Disk => ((r.disk_bps as f32) / max_disk).clamp(0.0, 1.0),
                        _ => ((r.mem as f32) / max_mem).clamp(0.0, 1.0),
                    };
                    let bar_rect = Rect::from_min_max(
                        Pos2::new(row_rect.left() + 6.0, row_rect.bottom() - 6.0),
                        Pos2::new(
                            (row_rect.right() - 6.0).max(row_rect.left() + 14.0),
                            row_rect.bottom() - 3.0,
                        ),
                    );
                    draw_hover_row_bar(ui.painter(), bar_rect, share, sort_bar_col, pal);

                    if row_resp.clicked() {
                        if is_open {
                            *state.selected_proc_key = None;
                            *state.confirm_kill_tree = None;
                        } else {
                            *state.selected_proc_key = Some(row_key.clone());
                            *state.confirm_kill_tree = None;
                            if state.demo_data {
                                *state.selected_proc_priority =
                                    Some((r.pid, ProcPriority::Normal));
                            } else if r.pid > 4 {
                                if let Some(prio) = procs::get_process_priority(r.pid) {
                                    *state.selected_proc_priority = Some((r.pid, prio));
                                } else {
                                    *state.selected_proc_priority = None;
                                }
                            } else {
                                *state.selected_proc_priority = None;
                            }
                        }
                    }

                    // Expandable inline action drawer directly below the selected row
                    if is_open {
                        ui.add_space(3.0);
                        render_proc_action_drawer(
                            ui,
                            ctx,
                            pal,
                            r,
                            &row_key,
                            processes,
                            state,
                            action_out,
                        );
                        ui.add_space(3.0);
                    }
                }
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn render_proc_action_drawer(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    pal: &ThemePalette,
    row: &ProcRowModel,
    row_key: &(bool, String, u32),
    snapshot: &[ProcessEntry],
    state: &mut ProcPanelState<'_>,
    action_out: &mut ProcUiAction,
) {
    let protected = procs::is_protected_process(row.pid, &row.name);
    let prot_tip = t("Systemprozess gesch\u{00fc}tzt", "System process is protected");
    let group_multi = row.is_grouped && row.count > 1;
    let tree_count = if row.is_grouped {
        row.pids.len().max(1)
    } else {
        1
    };

    egui::Frame::none()
        .fill(pal.input_ground)
        .rounding(Rounding::same(RADIUS_CONTROL))
        .inner_margin(Margin::symmetric(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(120.0));

            // Meta line: explicit single-PID vs grouped instance scope
            let pid_head = if group_multi {
                tr!(
                    "PID {} (1 von {})",
                    "PID {} (1 of {})",
                    row.pid,
                    row.count
                )
            } else {
                format!("PID {}", row.pid)
            };
            let mut meta = format!(
                "{} \u{00b7} CPU {}% \u{00b7} RAM {} \u{00b7} Disk {}",
                pid_head,
                fmt_dec(row.cpu, 1),
                fmt_bytes(row.mem),
                fmt_rate(row.disk_bps),
            );
            if let Some(net) = row.net_bps {
                meta.push_str(&format!(
                    " \u{00b7} {} {}",
                    t("Netz", "Net"),
                    fmt_rate(net)
                ));
            }
            ui.add(
                egui::Label::new(
                    RichText::new(meta)
                        .font(font_mono(TYPE_XS))
                        .color(pal.ink),
                )
                .wrap(),
            );

            // Truncated exe_path with full path tooltip on hover
            if let Some(ref path) = row.exe_path {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(path)
                            .font(font_mono(TYPE_XS))
                            .color(pal.ink_muted),
                    )
                    .truncate(),
                )
                .on_hover_text(path);
            }

            ui.add_space(6.0);
            draw_hairline(ui, pal);
            ui.add_space(6.0);

            // Wrapped action bar (zero horizontal overflow across all 4 layouts)
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);

                // 1. End Task (explicit single-PID scope on grouped rows; disabled if protected)
                let end_lbl = if group_multi {
                    tr!("PID {} beenden", "End PID {}", row.pid)
                } else {
                    t("Beenden", "End Task").to_string()
                };
                let end_resp = ui
                    .add_enabled_ui(!protected, |ui| {
                        let btn = egui::Button::new(
                            RichText::new(&end_lbl)
                                .font(font_semi(TYPE_XS))
                                .color(if protected { pal.ink_faint } else { pal.danger }),
                        )
                        .fill(pal.card)
                        .stroke(if protected {
                            Stroke::NONE
                        } else {
                            Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.45))
                        })
                        .rounding(Rounding::same(RADIUS_CONTROL))
                        .min_size(Vec2::new(0.0, 24.0));
                        let resp = ui.add(btn);
                        if resp.hovered() && !protected {
                            ui.painter().rect_filled(
                                resp.rect,
                                Rounding::same(RADIUS_CONTROL),
                                pal.danger_solid,
                            );
                            ui.painter().text(
                                resp.rect.center(),
                                egui::Align2::CENTER_CENTER,
                                &end_lbl,
                                font_semi(TYPE_XS),
                                pal.danger_ink,
                            );
                        }
                        resp
                    })
                    .inner;
                let end_resp = if protected {
                    end_resp.on_disabled_hover_text(prot_tip)
                } else {
                    end_resp.on_hover_cursor(CursorIcon::PointingHand)
                };
                if end_resp.clicked() && !protected {
                    *state.confirm_kill_tree = None;
                    match procs::terminate_process_safe(row.pid, &row.name, row.create_time) {
                        Ok(()) => {
                            *state.selected_proc_key = None;
                            *state.proc_action_feedback = Some((
                                tr!(
                                    "Prozess {} (PID {}) beendet",
                                    "Ended {} (PID {})",
                                    row.title,
                                    row.pid
                                ),
                                false,
                                Instant::now(),
                            ));
                            *action_out = ProcUiAction::RefreshProcesses;
                        }
                        Err(e) => {
                            *state.proc_action_feedback = Some((e, true, Instant::now()));
                        }
                    }
                }

                // 2. End Tree (2-click 4 s armed confirmation; explicit count on multi-PID groups)
                let armed = state
                    .confirm_kill_tree
                    .as_ref()
                    .is_some_and(|(k, until)| k == row_key && Instant::now() < *until);
                let tree_lbl = if armed {
                    if tree_count > 1 {
                        tr!(
                            "Best\u{00e4}tigen: {} B\u{00e4}ume beenden",
                            "Confirm: End {} trees",
                            tree_count
                        )
                    } else {
                        t("Best\u{00e4}tigen: Baum beenden", "Confirm: End Tree").to_string()
                    }
                } else if tree_count > 1 {
                    tr!(
                        "Alle {} B\u{00e4}ume beenden",
                        "End all {} trees",
                        tree_count
                    )
                } else {
                    t("Baum beenden", "End Tree").to_string()
                };
                let tree_resp = ui
                    .add_enabled_ui(!protected, |ui| {
                        let btn = egui::Button::new(
                            RichText::new(&tree_lbl)
                                .font(font_semi(TYPE_XS))
                                .color(if armed {
                                    pal.danger_ink
                                } else if protected {
                                    pal.ink_faint
                                } else {
                                    pal.ink
                                }),
                        )
                        .fill(if armed { pal.danger_solid } else { pal.card })
                        .stroke(Stroke::NONE)
                        .rounding(Rounding::same(RADIUS_CONTROL))
                        .min_size(Vec2::new(0.0, 24.0));
                        ui.add(btn)
                    })
                    .inner;
                let tree_resp = if protected {
                    tree_resp.on_disabled_hover_text(prot_tip)
                } else {
                    tree_resp.on_hover_cursor(CursorIcon::PointingHand)
                };
                if tree_resp.clicked() && !protected {
                    if !armed {
                        *state.confirm_kill_tree =
                            Some((row_key.clone(), Instant::now() + Duration::from_secs(4)));
                    } else {
                        *state.confirm_kill_tree = None;
                        let res = execute_end_tree(row, snapshot);
                        match res {
                            Ok(killed) => {
                                *state.selected_proc_key = None;
                                *state.proc_action_feedback = Some((
                                    tr!(
                                        "{} Prozess(e) beendet",
                                        "Ended {} process(es)",
                                        killed
                                    ),
                                    false,
                                    Instant::now(),
                                ));
                                *action_out = ProcUiAction::RefreshProcesses;
                            }
                            Err(e) => {
                                *state.proc_action_feedback = Some((e, true, Instant::now()));
                            }
                        }
                    }
                }

                // 3. Priority ComboBox (Idle / BelowNormal / Normal / AboveNormal / High — NO Realtime)
                let cur_prio = state
                    .selected_proc_priority
                    .filter(|(p, _)| *p == row.pid)
                    .map(|(_, prio)| prio);
                let prio_text = cur_prio
                    .map(ProcPriority::label)
                    .unwrap_or_else(|| t("Priorit\u{00e4}t", "Priority"));
                let mut picked_prio: Option<ProcPriority> = None;
                let prio_resp = ui
                    .add_enabled_ui(!protected, |ui| {
                        egui::ComboBox::from_id_salt(("proc_prio", row.pid))
                            .width(96.0)
                            .selected_text(RichText::new(prio_text).font(font_ui(TYPE_XS)))
                            .show_ui(ui, |ui| {
                                for p in ProcPriority::ALL {
                                    let is_cur = cur_prio == Some(p);
                                    if ui.selectable_label(is_cur, p.label()).clicked() {
                                        picked_prio = Some(p);
                                    }
                                }
                            })
                            .response
                    })
                    .inner;
                if protected {
                    let _ = prio_resp.on_disabled_hover_text(prot_tip);
                }
                if let Some(new_prio) = picked_prio {
                    match procs::set_process_priority_safe(row.pid, &row.name, new_prio) {
                        Ok(()) => {
                            *state.selected_proc_priority = Some((row.pid, new_prio));
                            *state.proc_action_feedback = Some((
                                tr!(
                                    "Priorit\u{00e4}t gesetzt: {}",
                                    "Priority set: {}",
                                    new_prio.label()
                                ),
                                false,
                                Instant::now(),
                            ));
                        }
                        Err(e) => {
                            *state.proc_action_feedback = Some((e, true, Instant::now()));
                        }
                    }
                }

                // 4. Open File Location (unelevated Explorer /select) — flat ghost button
                let has_path = row.exe_path.is_some();
                let loc_btn =
                    flat_action_btn_enabled(ui, has_path, t("Ordner", "Location"), pal);
                if has_path && loc_btn.clicked() {
                    if let Some(ref path) = row.exe_path {
                        if crate::elevation::open_file_location_unelevated(path) {
                            *state.proc_action_feedback = Some((
                                t("Ordner ge\u{00f6}ffnet", "Opened location").to_string(),
                                false,
                                Instant::now(),
                            ));
                        } else {
                            *state.proc_action_feedback = Some((
                                t(
                                    "Ordner konnte nicht ge\u{00f6}ffnet werden",
                                    "Could not open file location",
                                )
                                .to_string(),
                                true,
                                Instant::now(),
                            ));
                        }
                    }
                }

                // 5. Copy PID & Copy path — flat ghost buttons
                if flat_action_button(ui, t("PID", "Copy PID"), pal, false).clicked() {
                    let pid_s = row.pid.to_string();
                    ctx.copy_text(pid_s.clone());
                    *state.proc_action_feedback = Some((
                        tr!("PID kopiert: {}", "Copied PID: {}", pid_s),
                        false,
                        Instant::now(),
                    ));
                }

                let path_btn =
                    flat_action_btn_enabled(ui, has_path, t("Pfad", "Copy path"), pal);
                if has_path && path_btn.clicked() {
                    if let Some(ref path) = row.exe_path {
                        ctx.copy_text(path.clone());
                        *state.proc_action_feedback = Some((
                            t("Pfad kopiert", "Copied path").to_string(),
                            false,
                            Instant::now(),
                        ));
                    }
                }

                // 6. Ports jump button (visible only when PID/group owns >= 1 listening port)
                if row.has_ports
                    && pill_chip(ui, t("Ports", "Ports"), true, pal.action, pal).clicked()
                {
                    let filter_text = if row.is_grouped {
                        row.name.clone()
                    } else {
                        row.pid.to_string()
                    };
                    *action_out = ProcUiAction::FilterPorts(filter_text);
                }
            });
        });
}

fn execute_end_tree(row: &ProcRowModel, snapshot: &[ProcessEntry]) -> Result<usize, String> {
    if row.is_grouped && row.pids.len() > 1 {
        procs::terminate_process_trees_live_safe(&row.pids)
    } else {
        procs::terminate_process_tree_safe(row.pid, snapshot)
    }
}

fn render_ask_ram_button(ui: &mut egui::Ui, pal: &ThemePalette) -> bool {
    let ask_ram = egui::Button::new(
        RichText::new(t(
            "Was kann ich schlie\u{00df}en? Claude fragen",
            "What can I close? Ask Claude",
        ))
        .font(font_semi(TYPE_SM))
        .color(pal.ink),
    )
    .fill(pal.input_ground)
    .stroke(Stroke::NONE)
    .rounding(Rounding::same(RADIUS_CONTROL))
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

    #[test]
    fn disk_column_formatter_keeps_high_throughput_rates_compact() {
        assert_eq!(fmt_disk_col(0.0), "\u{2013}");
        assert_eq!(fmt_disk_col(512.0), "\u{2013}");
        assert_eq!(fmt_disk_col(f64::NAN), "\u{2013}");
        let hi = fmt_disk_col(999.9 * 1_048_576.0);
        assert_eq!(hi, "1000 MB/s");
        assert!(hi.len() <= 9, "expected compact high-rate string, got '{hi}'");
        assert_eq!(fmt_disk_col(150.4 * 1_048_576.0), "150 MB/s");
    }
}
