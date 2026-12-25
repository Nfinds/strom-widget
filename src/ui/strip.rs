//! Modular Nativ+ collapsed taskbar strip (plus desktop corner fallback).
//!
//! Layout (left to right, zero logo clutter in the collapsed strip):
//! - Optional 3 px semantic status edge (only in `SkinLayout::Rail`)
//! - Live wattage all the way on the far left (`212 W`, EU-colored in `Label`, coral-red on alert)
//! - Optional 45-second mini watt curve (`strip_sparkline`, ~24 live samples) right next to wattage
//! - Optional stacked running cost (`7.4 ct/h`) + session total (`0.04 €`) (`strip_cost`)
//! - Optional stacked `CPU %` + `RAM %` (`strip_cpu_ram`, requires `sys_addon`)
//! - Optional stacked Download (`↓`) + Upload (`↑`) (`strip_net`, requires `sys_addon`)
//! - Dedicated unclipped vector chevron column on the far right

use crate::format::{fmt_euro, fmt_money_ct, fmt_rate};
use crate::theme::{
    draw_battery_icon, draw_chevron_icon, draw_net_arrow, draw_top_sheen, number_color,
    skin_layout, SkinLayout, ThemePalette, TYPE_LG, TYPE_MD, TYPE_SM, TYPE_XL, TYPE_XS,
};
use crate::{taskbar, StromWidgetApp};
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Pos2, Rect, Rounding, Sense, Shape, Stroke, Vec2,
};

/// Draws a sleek filled SVG-style mini-sparkline inside `rect` from up to the last 24 watt samples.
pub(crate) fn draw_mini_sparkline(
    painter: &egui::Painter,
    rect: Rect,
    samples: &[f64],
    stroke_col: Color32,
    is_light: bool,
) {
    if !rect.width().is_finite() || !rect.height().is_finite() || rect.width() < 8.0 || rect.height() < 6.0 {
        return;
    }
    let clean: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|w| w.is_finite() && *w >= 0.0)
        .collect();
    if clean.len() < 2 {
        let mid_y = rect.center().y;
        painter.line_segment(
            [Pos2::new(rect.left() + 1.0, mid_y), Pos2::new(rect.right() - 1.0, mid_y)],
            Stroke::new(1.4_f32, stroke_col.gamma_multiply(0.55)),
        );
        return;
    }

    let min_w = clean.iter().copied().fold(f64::INFINITY, f64::min);
    let max_w = clean.iter().copied().fold(0.0_f64, f64::max);
    let lo = (min_w * 0.85).max(0.0);
    let hi = max_w.max(lo + 10.0);
    let span = (hi - lo).max(1.0);

    let pad_x = 1.0;
    let pad_top = 3.0;
    let pad_bot = 2.0;
    let inner_w = (rect.width() - pad_x * 2.0).max(2.0);
    let inner_h = (rect.height() - pad_top - pad_bot).max(2.0);
    let base_y = rect.bottom() - pad_bot;
    let denom = (clean.len() - 1).max(1) as f32;

    let pts: Vec<Pos2> = clean
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + pad_x + (i as f32 / denom) * inner_w;
            let frac = ((v - lo) / span).clamp(0.0, 1.0) as f32;
            let y = base_y - frac * inner_h;
            Pos2::new(x, y)
        })
        .collect();

    // Smooth vertical alpha gradient under the curve.
    let top_fill = stroke_col.gamma_multiply(if is_light { 0.24 } else { 0.34 });
    let bot_fill = Color32::TRANSPARENT;
    let mut mesh = egui::epaint::Mesh::default();
    for pair in pts.windows(2) {
        let i0 = mesh.vertices.len() as u32;
        mesh.colored_vertex(pair[0], top_fill);
        mesh.colored_vertex(pair[1], top_fill);
        mesh.colored_vertex(Pos2::new(pair[1].x, rect.bottom() - 1.0), bot_fill);
        mesh.colored_vertex(Pos2::new(pair[0].x, rect.bottom() - 1.0), bot_fill);
        mesh.add_triangle(i0, i0 + 1, i0 + 2);
        mesh.add_triangle(i0, i0 + 2, i0 + 3);
    }
    painter.add(Shape::Mesh(mesh));
    painter.add(Shape::line(pts, Stroke::new(1.55_f32, stroke_col)));
}

/// Calm semantic load tint for CPU/RAM percentages in the taskbar strip:
/// stays crisp primary ink under normal desktop load and shifts to amber/coral only on high load.
fn strip_load_color(pct: f64, pal: &ThemePalette) -> Color32 {
    if pct >= 90.0 {
        pal.danger
    } else if pct >= 70.0 {
        pal.warn
    } else {
        pal.ink
    }
}

impl StromWidgetApp {
    // =========================================================================
    // COMPACT STRIP (Unified Modular Nativ+ Taskbar Strip & Corner Mode)
    // =========================================================================
    pub(crate) fn render_compact_strip(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pal: &ThemePalette,
    ) {
        let avail = ui.available_rect_before_wrap();
        let in_taskbar = self.settings.placement == "taskbar";
        let layout = skin_layout(&self.settings.theme);
        let mods = self.settings.strip_modules();
        let size_m = self.settings.size == "m";

        let alert = self.high_watt_alert_active && self.settings.high_watt_alert_w > 0.0;
        let on_battery = self.reading.battery.on_battery;
        let low_battery = on_battery && self.reading.battery.percent.is_some_and(|p| p <= 20);

        // Subtle 1px top highlight sheen along the upper inner edge of the capsule.
        let radius = if in_taskbar { 8.0 } else { 10.0 };
        draw_top_sheen(ui.painter(), avail, radius, pal.top_sheen);
        if alert {
            ui.painter().rect_stroke(
                avail.shrink(0.5),
                Rounding::same(radius),
                Stroke::new(1.0_f32, pal.danger.gamma_multiply(0.58)),
            );
        }

        let content_top = avail.top() + 1.0;
        let content_bot = avail.bottom() - 1.0;
        let cy = (content_top + content_bot) * 0.5;
        let row_offset = if size_m { 6.5 } else { 6.0 };
        let row1_y = cy - row_offset;
        let row2_y = cy + row_offset;

        let chevron_col_w = 18.0;
        let content_right = (avail.right() - chevron_col_w - 2.0).max(avail.left() + 20.0);
        let content_clip = Rect::from_min_max(
            Pos2::new(avail.left() + 2.0, content_top),
            Pos2::new(content_right, content_bot),
        );
        let painter = ui.painter().with_clip_rect(content_clip);

        let watts = self.reading.watts;
        let num_col = if alert {
            pal.danger
        } else {
            number_color(watts, pal)
        };
        let watt_str = if self.has_real_reading || watts > 0.0 {
            format!("{:.0}", watts)
        } else {
            "\u{2013}".to_string()
        };
        let ct_per_h = (watts / 1000.0) * self.settings.price_ct;

        let (sess_cost, unseen_spikes, spark_samples) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let samples = if mods.sparkline {
                let skip = mgr.live.len().saturating_sub(24);
                mgr.live.iter().skip(skip).map(|s| s.w).collect::<Vec<f64>>()
            } else {
                Vec::new()
            };
            (mgr.s.cost, mgr.unseen(), samples)
        };

        let gap = if size_m { 8.0 } else { 6.5 };
        let stack_font = if size_m { TYPE_SM } else { TYPE_XS };
        let mut x = avail.left() + if size_m || !in_taskbar { 11.0 } else { 9.5 };

        // Optional 3px semantic status edge strictly for the Silent Rail skin.
        if layout == SkinLayout::Rail {
            let edge_col = if alert || low_battery {
                pal.danger
            } else if on_battery || unseen_spikes > 0 {
                pal.warn
            } else {
                pal.ok
            };
            let edge_rect = Rect::from_min_size(Pos2::new(x, cy - 10.0), Vec2::new(3.0, 20.0));
            painter.rect_filled(edge_rect, Rounding::same(1.5), edge_col);
            x += 3.0 + 7.5;
        }

        // 1. LIVE WATTS — ALWAYS ALL THE WAY ON THE LEFT (no logo in collapsed strip).
        let w_font = if size_m || !in_taskbar {
            TYPE_XL
        } else {
            TYPE_LG
        };
        let w_galley = painter.layout_no_wrap(watt_str, FontId::monospace(w_font), num_col);
        let w_w = w_galley.size().x;
        painter.galley(Pos2::new(x, cy - w_galley.size().y * 0.5), w_galley, num_col);
        x += w_w + 2.0;

        let u_galley = painter.layout_no_wrap(
            "W".to_string(),
            FontId::proportional(if size_m || !in_taskbar {
                TYPE_SM
            } else {
                TYPE_XS
            }),
            pal.ink_muted,
        );
        let u_w = u_galley.size().x;
        painter.galley(
            Pos2::new(x, cy - u_galley.size().y * 0.5 + 1.5),
            u_galley,
            pal.ink_muted,
        );
        x += u_w;

        // Compact battery icon only when running on battery power (placed after W so watts stay far left).
        if on_battery {
            x += 5.0;
            let bat_col = if low_battery { pal.danger } else { pal.warn };
            let bat_rect = Rect::from_min_size(Pos2::new(x, cy - 4.5), Vec2::new(13.0, 9.0));
            draw_battery_icon(&painter, bat_rect, self.reading.battery.percent, bat_col);
            x += 13.0;
        }

        // 2. OPTIONAL 45-SECOND LIVE WATT CURVE (linked directly beside watts).
        if mods.sparkline && x + 46.0 < content_right {
            x += gap;
            let spark_w = if size_m { 52.0 } else { 44.0 };
            let spark_rect = Rect::from_min_size(Pos2::new(x, cy - 11.0), Vec2::new(spark_w, 22.0));
            let spark_col = if alert {
                pal.danger
            } else if on_battery {
                pal.warn
            } else {
                pal.action
            };
            draw_mini_sparkline(&painter, spark_rect, &spark_samples, spark_col, pal.is_light);
            x += spark_w;
        }

        let draw_divider = |painter: &egui::Painter, cur_x: &mut f32| {
            *cur_x += gap;
            painter.line_segment(
                [Pos2::new(*cur_x, cy - 10.0), Pos2::new(*cur_x, cy + 10.0)],
                Stroke::new(1.0_f32, pal.rule_strong),
            );
            *cur_x += 1.0 + gap;
        };

        // 3. OPTIONAL COST BLOCK: running ct/h (top) + session total (bottom).
        if mods.cost && x + 44.0 < content_right {
            draw_divider(&painter, &mut x);
            let ct_txt = format!("{}/h", fmt_money_ct(ct_per_h));
            let ct_galley =
                painter.layout_no_wrap(ct_txt, FontId::monospace(stack_font), pal.ink);
            let cost_galley = painter.layout_no_wrap(
                fmt_euro(sess_cost),
                FontId::monospace(TYPE_XS),
                pal.ink_muted,
            );
            let min_col_w = if size_m { 58.0 } else { 52.0 };
            let col_w = ct_galley.size().x.max(cost_galley.size().x).max(min_col_w);
            painter.galley(
                Pos2::new(x, row1_y - ct_galley.size().y * 0.5),
                ct_galley,
                pal.ink,
            );
            painter.galley(
                Pos2::new(x, row2_y - cost_galley.size().y * 0.5),
                cost_galley,
                pal.ink_muted,
            );
            x += col_w;
        }

        // 4. OPTIONAL CPU / RAM / GPU BLOCK: stacked tabular CPU % (top) & RAM % (bottom), plus GPU when enabled.
        if (mods.cpu_ram || mods.gpu) && x + 44.0 < content_right {
            draw_divider(&painter, &mut x);
            let col_w = if size_m { 52.0 } else { 46.0 };
            if mods.cpu_ram {
                let cpu_col = strip_load_color(self.sys_view.cpu, pal);
                let ram_col = strip_load_color(self.sys_view.ram, pal);

                let cpu_lbl =
                    painter.layout_no_wrap("CPU".to_string(), FontId::monospace(TYPE_XS), pal.ink_muted);
                let cpu_val = painter.layout_no_wrap(
                    format!("{:.0}%", self.sys_view.cpu),
                    FontId::monospace(stack_font),
                    cpu_col,
                );
                let ram_lbl =
                    painter.layout_no_wrap("RAM".to_string(), FontId::monospace(TYPE_XS), pal.ink_muted);
                let ram_val = painter.layout_no_wrap(
                    format!("{:.0}%", self.sys_view.ram),
                    FontId::monospace(stack_font),
                    ram_col,
                );

                let needed_w = (cpu_lbl.size().x + 4.0 + cpu_val.size().x)
                    .max(ram_lbl.size().x + 4.0 + ram_val.size().x)
                    .max(col_w);

                painter.galley(
                    Pos2::new(x, row1_y - cpu_lbl.size().y * 0.5),
                    cpu_lbl,
                    pal.ink_muted,
                );
                painter.galley(
                    Pos2::new(x + needed_w - cpu_val.size().x, row1_y - cpu_val.size().y * 0.5),
                    cpu_val,
                    cpu_col,
                );
                painter.galley(
                    Pos2::new(x, row2_y - ram_lbl.size().y * 0.5),
                    ram_lbl,
                    pal.ink_muted,
                );
                painter.galley(
                    Pos2::new(x + needed_w - ram_val.size().x, row2_y - ram_val.size().y * 0.5),
                    ram_val,
                    ram_col,
                );
                x += needed_w;
            }
            if mods.gpu && self.sys_view.gpu.is_some() && x + 40.0 < content_right {
                if mods.cpu_ram {
                    draw_divider(&painter, &mut x);
                }
                let gpu_pct = self.sys_view.gpu.unwrap_or(0.0);
                let gpu_col = strip_load_color(gpu_pct, pal);
                let gl = painter.layout_no_wrap("GPU".to_string(), FontId::monospace(TYPE_XS), pal.ink_muted);
                let gv = painter.layout_no_wrap(
                    format!("{:.0}", gpu_pct.clamp(0.0, 100.0)),
                    FontId::monospace(if size_m { TYPE_SM } else { TYPE_MD }),
                    gpu_col,
                );
                painter.galley(Pos2::new(x, row1_y - gl.size().y * 0.5), gl, pal.ink_muted);
                painter.galley(Pos2::new(x, row2_y - gv.size().y * 0.5), gv, gpu_col);
                x += 36.0;
            }
        }

        // 4b. OPTIONAL DISK BLOCK: label + total throughput rate
        if mods.disk && x + 46.0 < content_right {
            draw_divider(&painter, &mut x);
            let disk_bps = self.sys_view.disk_read_bps + self.sys_view.disk_write_bps;
            let disk_col = strip_load_color(self.sys_view.disk_active_pct, pal);
            let dl = painter.layout_no_wrap(
                "Disk".to_string(),
                FontId::monospace(TYPE_XS),
                pal.cat_disk,
            );
            let dv = painter.layout_no_wrap(
                fmt_rate(disk_bps),
                FontId::monospace(stack_font),
                disk_col,
            );
            let col_w = dl.size().x.max(dv.size().x).max(44.0);
            painter.galley(Pos2::new(x, row1_y - dl.size().y * 0.5), dl, pal.cat_disk);
            painter.galley(Pos2::new(x, row2_y - dv.size().y * 0.5), dv, disk_col);
            x += col_w;
        }

        // 5. OPTIONAL NETWORK BLOCK: semantic arrows (↓ emerald, ↑ soft indigo) + calm neutral values
        // matching the stacked cost/CPU typography without chromatic clash.
        if mods.net && x + 46.0 < content_right {
            draw_divider(&painter, &mut x);
            draw_net_arrow(&painter, Pos2::new(x + 2.5, row1_y), true, pal.net_down);
            let down_g = painter.layout_no_wrap(
                fmt_rate(self.sys_view.down),
                FontId::monospace(stack_font),
                pal.ink,
            );
            painter.galley(
                Pos2::new(x + 9.5, row1_y - down_g.size().y * 0.5),
                down_g,
                pal.ink,
            );

            draw_net_arrow(&painter, Pos2::new(x + 2.5, row2_y), false, pal.net_up);
            let up_g = painter.layout_no_wrap(
                fmt_rate(self.sys_view.up),
                FontId::monospace(TYPE_XS),
                pal.ink_muted,
            );
            painter.galley(
                Pos2::new(x + 9.5, row2_y - up_g.size().y * 0.5),
                up_g,
                pal.ink_muted,
            );
        }

        // Rightmost Vector Chevron (unclipped in its own dedicated column)
        let chevron_rect = Rect::from_min_max(
            Pos2::new(avail.right() - chevron_col_w, content_top),
            Pos2::new(avail.right() - 2.0, content_bot),
        );
        let chev_resp = ui
            .interact(chevron_rect, egui::Id::new("strip_chevron"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let chev_col = if chev_resp.hovered() {
            pal.ink
        } else {
            pal.ink_muted
        };
        draw_chevron_icon(
            ui.painter(),
            Pos2::new(chevron_rect.center().x, cy),
            self.grows_up,
            chev_col,
        );

        let sense = if in_taskbar {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let bg_interact = ui
            .interact(avail, egui::Id::new("strip_bg_click"), sense)
            .on_hover_cursor(CursorIcon::PointingHand);
        if in_taskbar {
            self.handle_strip_drag(ctx, &bg_interact);
        }
        if chev_resp.clicked() || bg_interact.clicked() {
            self.toggle_expand(ctx, Some(true));
        }
    }

    /// Moves the taskbar strip with the mouse. Uses the absolute cursor position, because the
    /// window itself moves while dragging (window-relative deltas would feed back and jitter).
    fn handle_strip_drag(&mut self, ctx: &egui::Context, resp: &egui::Response) {
        let scale = ctx.pixels_per_point().max(1.0);
        if resp.drag_started() {
            if let Some(cx) = taskbar::cursor_x() {
                self.strip_drag = Some((cx, self.settings.taskbar_offset_x));
            }
        }
        if let Some((start_x, start_ofs)) = self.strip_drag {
            if resp.dragged() {
                if let Some(cx) = taskbar::cursor_x() {
                    let delta_pts = ((cx - start_x) as f32 / scale).round() as i32;
                    let (cw, _) = self.compact_dimensions();
                    let next = taskbar::clamp_taskbar_offset(
                        start_ofs + delta_pts,
                        cw,
                        scale,
                        self.settings.taskbar_display == "secondary",
                    );
                    if next != self.settings.taskbar_offset_x {
                        self.settings.taskbar_offset_x = next;
                        self.settings.strip_auto_pos = false;
                        self.sync_window_geometry(ctx, true);
                    }
                }
            }
            if resp.drag_stopped() {
                self.strip_drag = None;
                self.save_settings_now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_sparkline_renders_safely_on_empty_single_and_rich_samples() {
        let ctx = egui::Context::default();
        let pal = ThemePalette::for_id("cockpit");
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(54.0, 22.0));
                draw_mini_sparkline(ui.painter(), rect, &[], pal.action, pal.is_light);
                draw_mini_sparkline(ui.painter(), rect, &[175.0], pal.action, pal.is_light);
                draw_mini_sparkline(
                    ui.painter(),
                    rect,
                    &[150.0, 162.0, 178.0, 214.0, 175.0, f64::NAN],
                    pal.danger,
                    false,
                );
                draw_mini_sparkline(ui.painter(), Rect::NOTHING, &[100.0, 200.0], pal.warn, true);
            });
        });
    }
}
