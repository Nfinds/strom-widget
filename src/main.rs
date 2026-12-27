#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app_icons;
mod autostart;
mod claude;
mod daybook;
mod disk;
mod elevation;
mod endsession;
mod format;
mod gpu_vendors;
mod hover_layout;
mod hover_render;
mod mcp;
mod net_etw;
mod power;
mod procs;
mod selftest;
mod sensors;
mod session;
mod smartplug;
mod storage;
mod strip_layout;
mod strip_render;
mod taskbar;
mod taskbar_host;
mod theme;
mod ui;

use claude::{ClaudeStatus, ConvoTurn};
use eframe::egui::{
    self, FontData, FontDefinitions, FontFamily, Key, Margin, Pos2, Rounding, Stroke, Vec2,
    ViewportCommand,
};
use format::format_de_price;
use i18n::t;
use power::{compute_with_monitor_factor, ComputedReading, Settings};
use selftest::apply_demo_system_data;
use sensors::{HardwareSampler, PortScanOpts, SysMonView};
use session::{SessionManager, SessionSummary, Spike};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use taskbar::{
    compute_window_rect, enforce_taskbar_overlay_style_hwnd, set_window_cloaked,
    spawn_taskbar_zorder_guardian, system_idle_seconds,
};
use taskbar_host::{StripCommand, StripHostConfig, TaskbarStripHandle};
use theme::ThemePalette;

const WINDOW_TITLE: &str = "Strom-Widget";
const CREATE_NO_WINDOW: u32 = 0x08000000;
const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(350);
const DPMS_OFF_SAMPLE_INTERVAL: Duration = Duration::from_millis(5000);
const COLLAPSED_CALM_REPAINT_INTERVAL: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Live,
    Spikes,
    Sessions,
    Net,
    System,
    Settings,
    Summary,
}

/// Period shown in the History tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistPeriod {
    Day,
    Week,
    Month,
    Year,
}

/// Sort mode for the process list in the System tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcSort {
    Ram,
    Cpu,
    Disk,
    Name,
}

/// Interactive category filter chips for listening ports and web UIs in the System tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortFilter {
    All,
    Web,
    Dev,
    Db,
}

/// Single sample point used by `chart.rs` (both live and archived sessions).
#[derive(Debug, Clone)]
pub(crate) struct ChartPoint {
    pub t: u64,
    pub w: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub top: Vec<session::MomentApp>,
}

/// Pinned chart timestamp shown as a compact card beneath the chart (Live or archived Summary).
#[derive(Debug, Clone)]
pub(crate) struct PinnedChartMoment {
    pub t: u64,
    pub w: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub ct_h: f64,
    pub top: Vec<session::MomentApp>,
}

/// Non-blocking result state for the Settings Smart Plug "Test" button.
#[derive(Debug, Clone, Default)]
pub(crate) enum SmartPlugTestState {
    #[default]
    Idle,
    Testing,
    Ok(f64),
    Err(String),
}

/// Updates the debounced high-wattage alert state machine:
/// - Trips after 3 consecutive samples strictly above `threshold_w` (when `> 0.0`).
/// - Clears with 5% hysteresis once power drops below `0.95 * threshold_w` (or threshold disabled).
pub(crate) fn step_high_watt_alert(
    watts: f64,
    threshold_w: f64,
    streak: &mut u8,
    active: &mut bool,
) {
    if !threshold_w.is_finite() || threshold_w <= 0.0 || !watts.is_finite() {
        *streak = 0;
        *active = false;
        return;
    }
    if watts > threshold_w {
        *streak = streak.saturating_add(1);
        if *streak >= 3 {
            *active = true;
        }
    } else {
        *streak = 0;
        if *active && watts < threshold_w * 0.95 {
            *active = false;
        }
    }
}

/// Lightweight visual signature for the collapsed strip repaint gate.
/// Repaints are skipped while collapsed whenever this signature is unchanged or the display is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StripRepaintSig {
    pub layout_id: u8,
    pub modules_bits: u8,
    pub watts_round: i64,
    pub ct_per_h_tenths: i64,
    pub cost_cents: i64,
    pub sys_sig: (u8, u8, u32, u32),
    pub alert_bits: u8,
    pub battery_pct: u8,
    pub sparkline_sig: u64,
}

/// Quantized FNV-1a signature over the last 24 watt samples (5 W buckets) so the collapsed
/// Cockpit mini-sparkline repaints when its visible shape shifts without waking on 1 W flutter.
pub(crate) fn sparkline_sig_from_deque(live: &std::collections::VecDeque<session::LiveSample>) -> u64 {
    let skip = live.len().saturating_sub(24);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut count: u64 = 0;
    for s in live.iter().skip(skip) {
        let bucket = if s.w.is_finite() && s.w >= 0.0 {
            (s.w / 5.0).round().clamp(0.0, 4000.0) as u64
        } else {
            0
        };
        h ^= bucket;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        count += 1;
    }
    h ^ count
}

/// Quantizes network throughput uniformly in `KB/s` so jumps across the `1 MB/s` boundary
/// (e.g. `3.0 MB/s -> 5.2 MB/s` = `2252 KB/s`) never get compressed below repaint thresholds.
fn rate_display_bucket(bytes_per_s: f64) -> u32 {
    if !bytes_per_s.is_finite() || bytes_per_s < 0.0 {
        return 0;
    }
    (bytes_per_s / 1024.0).round().clamp(0.0, u32::MAX as f64) as u32
}

fn build_strip_snapshot(
    reading: &ComputedReading,
    has_real_reading: bool,
    sys: &SysMonView,
    settings: &Settings,
    high_watt_alert_active: bool,
    spark_samples: Vec<f64>,
) -> strip_layout::StripSnapshot {
    let ct_per_h = if reading.watts.is_finite() && settings.price_ct.is_finite() {
        (reading.watts / 1000.0) * settings.price_ct
    } else {
        0.0
    };
    strip_layout::StripSnapshot {
        watts: reading.watts,
        has_real_reading,
        ct_per_h,
        eu_class: power::class_of(reading.watts),
        alert: high_watt_alert_active && settings.high_watt_alert_w > 0.0,
        on_battery: reading.battery.on_battery,
        battery_pct: reading.battery.percent,
        cpu_pct: sys.cpu,
        ram_pct: sys.ram,
        gpu_pct: sys.gpu.or(reading.gpu_util),
        disk_bps: sys.disk_read_bps + sys.disk_write_bps,
        disk_active_pct: sys.disk_active_pct,
        down_bps: sys.down,
        up_bps: sys.up,
        spark_samples,
        modules: settings.strip_modules(),
        light_taskbar: false, // resolved live by taskbar_host from Registry / strip_theme_mode
        lang_en: settings.lang == "en",
        usd: settings.currency == "USD",
    }
}

struct HoverSparkRings {
    power: hover_layout::SparkRing,
    cpu: hover_layout::SparkRing,
    ram: hover_layout::SparkRing,
    gpu: hover_layout::SparkRing,
    disk: hover_layout::SparkRing,
    net: hover_layout::SparkRing,
}

impl HoverSparkRings {
    const fn new() -> Self {
        Self {
            power: hover_layout::SparkRing::new(),
            cpu: hover_layout::SparkRing::new(),
            ram: hover_layout::SparkRing::new(),
            gpu: hover_layout::SparkRing::new(),
            disk: hover_layout::SparkRing::new(),
            net: hover_layout::SparkRing::new(),
        }
    }

    fn push(&mut self, watts: f64, sys: &SysMonView, gpu_fallback: Option<f64>) {
        self.power.push(watts);
        self.cpu.push(sys.cpu);
        self.ram.push(sys.ram);
        self.gpu.push(sys.gpu.or(gpu_fallback).unwrap_or(0.0));
        self.disk.push(sys.disk_read_bps + sys.disk_write_bps);
        self.net.push(sys.down);
    }
}

fn fmt_rate_hover_split(bytes_per_s: f64) -> (String, &'static str) {
    let (v, u) = format::fmt_rate_brief(bytes_per_s);
    let unit = match u {
        "G" => "GB/s",
        "M" => "MB/s",
        _ => "KB/s",
    };
    (v, unit)
}

fn fmt_gb_num(bytes: u64) -> String {
    let gb = bytes as f64 / 1_073_741_824.0;
    format::fmt_dec(gb, if gb >= 100.0 { 0 } else { 1 })
}

#[allow(clippy::too_many_arguments)]
fn build_hover_snapshot(
    kind: hover_layout::HoverKind,
    reading: &ComputedReading,
    sys: &SysMonView,
    detail: Option<&sensors::HoverDetailData>,
    rings: &HoverSparkRings,
    today_cost_ct: f64,
    session_cost_ct: f64,
    month_proj_ct: f64,
    settings: &Settings,
) -> hover_layout::HoverSnapshot {
    use hover_layout::{HoverKind, HoverRow, HoverSnapshot};

    let en = settings.lang == "en";
    let top_lbl = if en { "Top usage" } else { "H\u{00f6}chste Auslastung" };
    let hist_lbl = if en { "View history" } else { "Verlauf anzeigen" };
    let other_str = |n: usize| -> String {
        if en {
            if n == 1 { "1 other process".into() } else { format!("{n} other processes") }
        } else if n == 1 {
            "1 weiterer Prozess".into()
        } else {
            format!("{n} weitere Prozesse")
        }
    };

    match kind {
        HoverKind::Power => {
            let ct_h = if reading.watts.is_finite() && settings.price_ct.is_finite() {
                (reading.watts / 1000.0) * settings.price_ct
            } else {
                0.0
            };
            let (cv, cu) = format::fmt_ct_h_brief(ct_h);
            let total_w = reading.watts.max(1.0);
            let cpu_w = reading.parts.cpu.w.max(0.0);
            let gpu_w = reading.parts.gpu.w.max(0.0);
            let mon_w = reading.parts.mon.w.max(0.0);
            let sys_psu_w = (reading.parts.rest.w + reading.parts.psu.w).max(0.0);
            let tag_m = if en { "Measured" } else { "Gemessen" };
            let tag_e = if en { "Estimated" } else { "Gesch\u{00e4}tzt" };
            let rows = vec![
                HoverRow {
                    name: "CPU".into(),
                    exe_path: None,
                    count: 1,
                    tag: Some(if reading.rapl { tag_m } else { tag_e }.into()),
                    value_text: format!("{:.0} W", cpu_w),
                    secondary_text: None,
                    fraction: (cpu_w / total_w) as f32,
                    category_icon: 1,
                    accent_override: None,
                },
                HoverRow {
                    name: "GPU".into(),
                    exe_path: None,
                    count: 1,
                    tag: Some(if reading.nv { tag_m } else { tag_e }.into()),
                    value_text: format!("{:.0} W", gpu_w),
                    secondary_text: None,
                    fraction: (gpu_w / total_w) as f32,
                    category_icon: 2,
                    accent_override: None,
                },
                HoverRow {
                    name: if en { "Monitors" } else { "Monitore" }.into(),
                    exe_path: None,
                    count: reading
                        .active_monitor_count
                        .unwrap_or(settings.monitors.len())
                        .max(1),
                    tag: Some(tag_e.into()),
                    value_text: format!("{:.0} W", mon_w),
                    secondary_text: None,
                    fraction: (mon_w / total_w) as f32,
                    category_icon: 3,
                    accent_override: None,
                },
                HoverRow {
                    name: if en { "System & PSU" } else { "System & Netzteil" }.into(),
                    exe_path: None,
                    count: 1,
                    tag: Some(if reading.wall_measured { tag_m } else { tag_e }.into()),
                    value_text: format!("{:.0} W", sys_psu_w),
                    secondary_text: None,
                    fraction: (sys_psu_w / total_w) as f32,
                    category_icon: 4,
                    accent_override: None,
                },
            ];
            HoverSnapshot {
                kind,
                title: if en { "Power" } else { "Strom" }.into(),
                subtitle: format!("EU {}", power::class_of(reading.watts)),
                hero_value: format!("{:.0}", reading.watts.max(0.0)),
                hero_unit: "W".into(),
                hero_label: format!("{cv} {cu}"),
                hero_subline: None,
                spark_samples: rings.power.as_vec(),
                spark_fixed_100: false,
                meta: [
                    (if en { "Today" } else { "Heute" }.into(), format::fmt_euro(today_cost_ct), "".into()),
                    ("Session".into(), format::fmt_euro(session_cost_ct), "".into()),
                    (if en { "Month est." } else { "Monatsprogn." }.into(), format::fmt_euro(month_proj_ct), "".into()),
                ],
                section_title: if en { "Breakdown" } else { "Verbraucher" }.into(),
                col1_header: "Watt".into(),
                col2_header: None,
                rows,
                rest_summary: None,
                rest_secondary: None,
                cta_text: None,
                footer_primary_label: if en { "Open Live" } else { "Live \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::Live,
                footer_primary_sort: None,
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
        HoverKind::Cpu => {
            let mut rows = Vec::new();
            let mut rest = None;
            if let Some(d) = detail.filter(|x| x.kind == HoverKind::Cpu) {
                let top_max = d.rows.first().map_or(1.0, |r| r.primary_val.max(0.5));
                for r in &d.rows {
                    rows.push(HoverRow {
                        name: r.name.clone(),
                        exe_path: r.exe_path.clone(),
                        count: r.count,
                        tag: None,
                        value_text: format!("{}%", format::fmt_dec(r.primary_val, 1)),
                        secondary_text: None,
                        fraction: (r.primary_val / top_max).clamp(0.0, 1.0) as f32,
                        category_icon: 0,
                        accent_override: None,
                    });
                }
                if d.rest_count > 0 {
                    rest = Some((
                        other_str(d.rest_count),
                        format!("{}%", format::fmt_dec(d.rest_primary, 1)),
                    ));
                }
            }
            let ghz_str = sys
                .cpu_ghz
                .map(|g| format::fmt_dec(g, 2))
                .unwrap_or_else(|| "\u{2013}".into());
            let threads_str = if sys.cpu_threads > 0 {
                sys.cpu_threads.to_string()
            } else {
                "\u{2013}".into()
            };
            HoverSnapshot {
                kind,
                title: "CPU".into(),
                subtitle: sys.cpu_name.clone(),
                hero_value: format!("{:.0}", sys.cpu.clamp(0.0, 100.0)),
                hero_unit: "%".into(),
                hero_label: if en { "Utilization" } else { "Auslastung" }.into(),
                hero_subline: None,
                spark_samples: rings.cpu.as_vec(),
                spark_fixed_100: true,
                meta: [
                    (if en { "Clock" } else { "Takt" }.into(), ghz_str, "GHz".into()),
                    (if en { "Power" } else { "Leistung" }.into(), format!("{:.0}", reading.parts.cpu.w.max(0.0)), "W".into()),
                    ("Threads".into(), threads_str, "".into()),
                ],
                section_title: top_lbl.into(),
                col1_header: "CPU".into(),
                col2_header: None,
                rows,
                rest_summary: rest,
                rest_secondary: None,
                cta_text: None,
                footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::System,
                footer_primary_sort: Some(ProcSort::Cpu),
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
        HoverKind::Ram => {
            let mut rows = Vec::new();
            let mut rest = None;
            if let Some(d) = detail.filter(|x| x.kind == HoverKind::Ram) {
                let top_max = d.rows.first().map_or(1.0, |r| r.primary_val.max(1.0));
                for r in &d.rows {
                    rows.push(HoverRow {
                        name: r.name.clone(),
                        exe_path: r.exe_path.clone(),
                        count: r.count,
                        tag: None,
                        value_text: format::fmt_bytes(r.primary_val as u64),
                        secondary_text: None,
                        fraction: (r.primary_val / top_max).clamp(0.0, 1.0) as f32,
                        category_icon: 0,
                        accent_override: None,
                    });
                }
                if d.rest_count > 0 {
                    rest = Some((
                        other_str(d.rest_count),
                        format::fmt_bytes(d.rest_primary as u64),
                    ));
                }
            }
            let total_lbl = if sys.mem_total_b > 0 {
                format!("{} GB", fmt_gb_num(sys.mem_total_b))
            } else {
                String::new()
            };
            HoverSnapshot {
                kind,
                title: if en { "Memory" } else { "Arbeitsspeicher" }.into(),
                subtitle: total_lbl,
                hero_value: format!("{:.0}", sys.ram.clamp(0.0, 100.0)),
                hero_unit: "%".into(),
                hero_label: if en { "Used" } else { "Prozent" }.into(),
                hero_subline: None,
                spark_samples: rings.ram.as_vec(),
                spark_fixed_100: true,
                meta: [
                    (
                        if en { "In use" } else { "In Verwendung" }.into(),
                        if sys.mem_used_b > 0 { fmt_gb_num(sys.mem_used_b) } else { "\u{2013}".into() },
                        "GB".into(),
                    ),
                    (
                        if en { "Available" } else { "Verf\u{00fc}gbar" }.into(),
                        if sys.mem_avail_b > 0 { fmt_gb_num(sys.mem_avail_b) } else { "\u{2013}".into() },
                        "GB".into(),
                    ),
                    (
                        if en { "Committed" } else { "Zugesichert" }.into(),
                        if sys.mem_commit_b > 0 { fmt_gb_num(sys.mem_commit_b) } else { "\u{2013}".into() },
                        "GB".into(),
                    ),
                ],
                section_title: top_lbl.into(),
                col1_header: if en { "Memory" } else { "Speicher" }.into(),
                col2_header: None,
                rows,
                rest_summary: rest,
                rest_secondary: None,
                cta_text: None,
                footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::System,
                footer_primary_sort: Some(ProcSort::Ram),
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
        HoverKind::Gpu => {
            let mut rows = Vec::new();
            let mut rest = None;
            if let Some(d) = detail.filter(|x| x.kind == HoverKind::Gpu) {
                let top_max = d.rows.first().map_or(1.0, |r| r.primary_val.max(0.5));
                for r in &d.rows {
                    rows.push(HoverRow {
                        name: r.name.clone(),
                        exe_path: r.exe_path.clone(),
                        count: r.count,
                        tag: r.tag.clone(),
                        value_text: format!("{}%", format::fmt_dec(r.primary_val, 1)),
                        secondary_text: None,
                        fraction: (r.primary_val / top_max).clamp(0.0, 1.0) as f32,
                        category_icon: 2,
                        accent_override: None,
                    });
                }
                if d.rest_count > 0 {
                    rest = Some((
                        other_str(d.rest_count),
                        format!("{}%", format::fmt_dec(d.rest_primary, 1)),
                    ));
                }
            }
            let gpu_pct = sys.gpu.or(reading.gpu_util).unwrap_or(0.0);
            let temp_str = sys
                .gpu_temp
                .or(reading.gpu_temp)
                .map(|t| format!("{:.0}", t))
                .unwrap_or_else(|| "\u{2013}".into());
            let vram_str = if sys.gpu_vram_total_b > 0 {
                format!(
                    "{} / {}",
                    fmt_gb_num(sys.gpu_vram_used_b),
                    fmt_gb_num(sys.gpu_vram_total_b)
                )
            } else {
                "\u{2013}".into()
            };
            let gpu_w_str = sys
                .gpu_w
                .map(|w| format!("{:.0}", w))
                .unwrap_or_else(|| format!("{:.0}", reading.parts.gpu.w.max(0.0)));
            HoverSnapshot {
                kind,
                title: "GPU".into(),
                subtitle: sys.gpu_name.clone(),
                hero_value: format!("{:.0}", gpu_pct.clamp(0.0, 100.0)),
                hero_unit: "%".into(),
                hero_label: if en { "Utilization" } else { "Auslastung" }.into(),
                hero_subline: None,
                spark_samples: rings.gpu.as_vec(),
                spark_fixed_100: true,
                meta: [
                    (if en { "Temp" } else { "Temperatur" }.into(), temp_str, "\u{00b0}C".into()),
                    (if en { "VRAM" } else { "Speicher" }.into(), vram_str, "GB".into()),
                    (if en { "Power" } else { "Leistung" }.into(), gpu_w_str, "W".into()),
                ],
                section_title: top_lbl.into(),
                col1_header: "GPU".into(),
                col2_header: None,
                rows,
                rest_summary: rest,
                rest_secondary: None,
                cta_text: None,
                footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::System,
                footer_primary_sort: None,
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
        HoverKind::Net => {
            let etw_on = detail.is_some_and(|d| d.net_etw_active);
            let mut rows = Vec::new();
            let mut rest = None;
            let mut rest_sec = None;
            if let Some(d) = detail.filter(|x| x.kind == HoverKind::Net) {
                let top_max = d
                    .rows
                    .first()
                    .map_or(1.0, |r| (r.primary_val + r.secondary_val).max(1.0));
                for r in &d.rows {
                    let (v1, v2) = if etw_on {
                        (
                            format::fmt_rate(r.primary_val),
                            Some(format::fmt_rate(r.secondary_val)),
                        )
                    } else {
                        (format!("{:.0}", r.primary_val.max(0.0)), None)
                    };
                    rows.push(HoverRow {
                        name: r.name.clone(),
                        exe_path: r.exe_path.clone(),
                        count: r.count,
                        tag: None,
                        value_text: v1,
                        secondary_text: v2,
                        fraction: ((r.primary_val + r.secondary_val) / top_max).clamp(0.0, 1.0)
                            as f32,
                        category_icon: 0,
                        accent_override: None,
                    });
                }
                if d.rest_count > 0 {
                    if etw_on {
                        rest = Some((other_str(d.rest_count), format::fmt_rate(d.rest_primary)));
                        rest_sec = Some(format::fmt_rate(d.rest_secondary));
                    } else {
                        rest = Some((other_str(d.rest_count), format!("{:.0}", d.rest_primary)));
                    }
                }
            }
            let (dv, du) = format::fmt_rate_brief(sys.down);
            let (uv, uu) = format::fmt_rate_brief(sys.up);
            let if_type = match sys.net_if_type {
                71 => "Wi-Fi",
                6 => "Ethernet",
                _ => {
                    if sys.net_if.is_empty() { "\u{2013}" } else { &sys.net_if }
                }
            };
            let speed_val = if sys.net_link_bps >= 1_000_000_000 {
                (format::fmt_dec(sys.net_link_bps as f64 / 1e9, 1), "Gbps")
            } else if sys.net_link_bps >= 1_000_000 {
                (format!("{:.0}", sys.net_link_bps as f64 / 1e6), "Mbps")
            } else {
                ("\u{2013}".into(), "")
            };
            let cta = (!etw_on).then(|| {
                if en {
                    "Enable Admin Mode for per-app MB/s (no driver)".into()
                } else {
                    "Admin-Modus f\u{00fc}r Pro-App-MB/s aktivieren".into()
                }
            });
            HoverSnapshot {
                kind,
                title: if en { "Network" } else { "Netzwerk" }.into(),
                subtitle: if en { "All adapters" } else { "Alle Netzwerkadapter" }.into(),
                hero_value: dv,
                hero_unit: du.into(),
                hero_label: String::new(),
                hero_subline: Some(format!("{uv} {uu}")),
                spark_samples: rings.net.as_vec(),
                spark_fixed_100: false,
                meta: [
                    (
                        if en { "Connection" } else { "Verbindung" }.into(),
                        if sys.net_if.is_empty() { "\u{2013}".into() } else { sys.net_if.clone() },
                        String::new(),
                    ),
                    (if en { "Type" } else { "Typ" }.into(), if_type.into(), String::new()),
                    (
                        if en { "Speed" } else { "Geschw." }.into(),
                        speed_val.0,
                        speed_val.1.into(),
                    ),
                ],
                section_title: if etw_on {
                    top_lbl.into()
                } else if en {
                    "Active sockets".into()
                } else {
                    "Aktive Verbindungen".into()
                },
                col1_header: if etw_on {
                    if en { "Down" } else { "Empfangen" }.into()
                } else if en {
                    "Sockets".into()
                } else {
                    "Verbind.".into()
                },
                col2_header: etw_on.then(|| if en { "Up" } else { "Gesendet" }.into()),
                rows,
                rest_summary: rest,
                rest_secondary: rest_sec,
                cta_text: cta,
                footer_primary_label: if en { "Open Network" } else { "Netzwerk \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::Net,
                footer_primary_sort: None,
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
        HoverKind::Disk => {
            let mut rows = Vec::new();
            let mut rest = None;
            let mut rest_sec = None;
            if let Some(d) = detail.filter(|x| x.kind == HoverKind::Disk) {
                let top_max = d
                    .rows
                    .first()
                    .map_or(1.0, |r| (r.primary_val + r.secondary_val).max(1.0));
                for r in &d.rows {
                    rows.push(HoverRow {
                        name: r.name.clone(),
                        exe_path: r.exe_path.clone(),
                        count: r.count,
                        tag: None,
                        value_text: format::fmt_rate(r.primary_val),
                        secondary_text: Some(format::fmt_rate(r.secondary_val)),
                        fraction: ((r.primary_val + r.secondary_val) / top_max).clamp(0.0, 1.0)
                            as f32,
                        category_icon: 0,
                        accent_override: None,
                    });
                }
                if d.rest_count > 0 {
                    rest = Some((other_str(d.rest_count), format::fmt_rate(d.rest_primary)));
                    rest_sec = Some(format::fmt_rate(d.rest_secondary));
                }
            }
            let total_bps = sys.disk_read_bps + sys.disk_write_bps;
            let (hv, hu) = fmt_rate_hover_split(total_bps);
            let (rv, ru) = fmt_rate_hover_split(sys.disk_read_bps);
            let (wv, wu) = fmt_rate_hover_split(sys.disk_write_bps);
            HoverSnapshot {
                kind,
                title: if en { "Disk" } else { "Festplatte" }.into(),
                subtitle: if en { "All drives" } else { "Alle Laufwerke" }.into(),
                hero_value: hv,
                hero_unit: hu.into(),
                hero_label: if en { "Total" } else { "Gesamt" }.into(),
                hero_subline: None,
                spark_samples: rings.disk.as_vec(),
                spark_fixed_100: false,
                meta: [
                    (if en { "Read" } else { "Lesen" }.into(), rv, ru.into()),
                    (if en { "Write" } else { "Schreiben" }.into(), wv, wu.into()),
                    (
                        if en { "Active" } else { "Aktivit\u{00e4}t" }.into(),
                        format!("{:.0}", sys.disk_active_pct.clamp(0.0, 100.0)),
                        "%".into(),
                    ),
                ],
                section_title: top_lbl.into(),
                col1_header: if en { "Read" } else { "Lesen" }.into(),
                col2_header: Some(if en { "Write" } else { "Schreiben" }.into()),
                rows,
                rest_summary: rest,
                rest_secondary: rest_sec,
                cta_text: None,
                footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
                footer_primary_tab: ActiveTab::System,
                footer_primary_sort: Some(ProcSort::Disk),
                footer_secondary_label: hist_lbl.into(),
                footer_secondary_tab: ActiveTab::Sessions,
                light_taskbar: false,
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_strip_sig(
    reading: &ComputedReading,
    sys: &SysMonView,
    settings: &Settings,
    session_cost_ct: f64,
    _dur_s: f64,
    unseen_spikes: usize,
    high_watt_alert_active: bool,
    sparkline_sig: u64,
) -> StripRepaintSig {
    let layout = theme::skin_layout(&settings.theme);
    let layout_id = match layout {
        theme::SkinLayout::Pulse => 0,
        theme::SkinLayout::Horizon => 1,
        theme::SkinLayout::Label => 2,
    };
    let mods = settings.strip_modules();
    let watts_round = if reading.watts.is_finite() {
        reading.watts.round() as i64
    } else {
        0
    };
    let ct_per_h_tenths = if mods.cost && reading.watts.is_finite() && settings.price_ct.is_finite()
    {
        (((reading.watts / 1000.0) * settings.price_ct) * 10.0).round() as i64
    } else {
        0
    };
    let cost_cents = if mods.cost && session_cost_ct.is_finite() {
        session_cost_ct.round() as i64
    } else {
        0
    };
    let sys_sig = (
        if mods.cpu_ram {
            sys.cpu.round().clamp(0.0, 100.0) as u8
        } else {
            0
        },
        if mods.cpu_ram {
            sys.ram.round().clamp(0.0, 100.0) as u8
        } else {
            0
        },
        if mods.net {
            rate_display_bucket(sys.down)
        } else {
            0
        },
        if mods.net {
            rate_display_bucket(sys.up)
        } else {
            0
        },
    );
    let mut alert_bits = 0u8;
    if high_watt_alert_active && settings.high_watt_alert_w > 0.0 {
        alert_bits |= 1;
    }
    if reading.battery.on_battery {
        alert_bits |= 2;
        if reading.battery.percent.is_some_and(|p| p <= 20) {
            alert_bits |= 8;
        }
    }
    if unseen_spikes > 0 {
        alert_bits |= 4;
    }
    let battery_pct = if reading.battery.on_battery {
        reading.battery.percent.unwrap_or(255)
    } else {
        255
    };
    let spark_sig = if mods.sparkline { sparkline_sig } else { 0 };
    StripRepaintSig {
        layout_id,
        modules_bits: mods.bits(),
        watts_round,
        ct_per_h_tenths,
        cost_cents,
        sys_sig,
        alert_bits,
        battery_pct,
        sparkline_sig: spark_sig,
    }
}

/// Decides whether the collapsed strip should wake OpenGL (`request_repaint()`) now:
/// - Always repaints immediately on first frame, skin/module switch, alert/battery/spike change,
///   session cost increment, >= 30 W load step, >= 25% CPU step, or >= 1 MB/s network jump.
/// - On calm desktop noise (small watt/cost/CPU/RAM/network/sparkline flutter), batches repaints
///   to `COLLAPSED_CALM_REPAINT_INTERVAL`, keeping OpenGL and NVIDIA driver wakeups minimal.
pub(crate) fn should_repaint_collapsed(
    last: Option<(StripRepaintSig, Instant)>,
    cur: StripRepaintSig,
    now: Instant,
) -> bool {
    let Some((prev, last_at)) = last else {
        return true;
    };
    if cur == prev {
        return false;
    }
    if cur.layout_id != prev.layout_id
        || cur.modules_bits != prev.modules_bits
        || cur.alert_bits != prev.alert_bits
        || cur.battery_pct != prev.battery_pct
        || cur.cost_cents != prev.cost_cents
    {
        return true;
    }
    let w_diff = (cur.watts_round - prev.watts_round).abs();
    let ct_diff = (cur.ct_per_h_tenths - prev.ct_per_h_tenths).abs();
    let cpu_diff = cur.sys_sig.0.abs_diff(prev.sys_sig.0);
    let ram_diff = cur.sys_sig.1.abs_diff(prev.sys_sig.1);
    let down_diff = cur.sys_sig.2.abs_diff(prev.sys_sig.2);
    let up_diff = cur.sys_sig.3.abs_diff(prev.sys_sig.3);

    if w_diff >= 30 || ct_diff >= 5 || cpu_diff >= 25 || down_diff >= 1024 || up_diff >= 1024 {
        return true;
    }
    let elapsed = now.saturating_duration_since(last_at);
    elapsed >= COLLAPSED_CALM_REPAINT_INTERVAL
        && (w_diff >= 4
            || ct_diff >= 1
            || cpu_diff >= 5
            || ram_diff >= 2
            || down_diff >= 32
            || up_diff >= 32
            || cur.sparkline_sig != prev.sparkline_sig)
}

struct SharedSensorData {
    /// Monotonic sample generation counter.
    seq: u64,
    /// Bumped whenever background sleep-split archives a session so UI refreshes `sessions_cache`.
    sessions_gen: u64,
    reading: ComputedReading,
    has_real_reading: bool,
    high_watt_alert_active: bool,
    sys: SysMonView,
    settings_snap: Settings,
    expanded: bool,
    /// True while expanded AND on Live or System (passive `GetExtendedTcpTable` + `sys_view.top`).
    /// Never true while collapsed.
    ports_wanted: bool,
    /// True ONLY when expanded AND on the System tab (active HTTP probing gate).
    probing_wanted: bool,
    /// Opt-in automatic safe HTTP probing while System tab is open (default false).
    auto_probe_web_uis: bool,
    /// One-shot manual trigger from the System tab "Scan Web UIs" button.
    scan_web_requested: bool,
    /// Lossless Condvar wakeup flag so expanding or switching tabs refreshes with 0 ms wait.
    wake_now: bool,
    /// Detected active physical monitor names (`QueryDisplayConfig` on expand; fast count while collapsed).
    active_monitors: Vec<String>,
    /// Last painted collapsed strip signature & timestamp for calm repaint gating.
    last_strip_sig: Option<(StripRepaintSig, Instant)>,
    /// Scheduled one-shot working-set trim deadline (5 s after launch, 10 s after collapse).
    ws_trim_at: Option<Instant>,
}

struct FrozenChart {
    points: Vec<ChartPoint>,
    from: u64,
    to: u64,
    spikes: Vec<Spike>,
    label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HistCacheKey {
    period: HistPeriod,
    daybook_gen: u64,
    lang: String,
    currency: String,
    price_ct_x100: i64,
    theme: String,
    today: chrono::NaiveDate,
    hour: u32,
}

struct StromWidgetApp {
    settings: Settings,
    session_mgr: Arc<Mutex<SessionManager>>,
    /// Dedicated disk I/O serializer for `days.json`/`current.json`/`sessions/*.json` (`P1-1`).
    /// Strict lock order: ALWAYS acquire `io_mu` BEFORE `session_mgr` (never hold `session_mgr`
    /// while waiting on `io_mu`).
    io_mu: Arc<Mutex<()>>,
    reading: ComputedReading,
    has_real_reading: bool,
    sys_view: SysMonView,
    detected_monitors: Vec<String>,
    sensor_shared: Arc<Mutex<SharedSensorData>>,
    sensor_wake: Arc<Condvar>,
    probing_allowed: Arc<AtomicBool>,
    shutting_down: Arc<AtomicBool>,
    last_sensor_seq: u64,
    last_sessions_gen: u64,

    // Debounced high-wattage alert state mirrored from sampler thread
    high_watt_alert_active: bool,

    // Theme visuals synchronization tracker
    applied_theme_id: String,

    // UI state
    expanded: bool,
    grows_up: bool,
    active_tab: ActiveTab,
    chart_range_s: u64, // 900 (15m), 3600 (1h), 0 (Session)
    pinned_chart_moment: Option<PinnedChartMoment>,
    pub(crate) selected_energy_part: Option<ui::overview::EnergyPart>,
    pub(crate) horizon_right_tab: ui::overview::HorizonRightTab,
    pub(crate) settings_section: ui::settings::SettingsSection,
    open_spike_idx: Option<usize>,

    // System tab filter, sort, actionable process manager state, scan & copy feedback
    sys_filter: String,
    sys_port_filter: PortFilter,
    proc_sort: ProcSort,
    proc_grouped: bool,
    selected_proc_key: Option<(bool, String, u32)>,
    confirm_kill_tree: Option<((bool, String, u32), Instant)>,
    proc_action_feedback: Option<(String, bool, Instant)>,
    selected_proc_priority: Option<(u32, procs::ProcPriority)>,
    scroll_system_top: bool,
    web_scan_started_at: Option<Instant>,
    copy_feedback: Option<(String, Instant)>,

    // History & network tabs + cached views (zero per-frame recomputation)
    hist_period: HistPeriod,
    hist_cache_key: Option<HistCacheKey>,
    hist_period_cache: Option<ui::history::PeriodView>,
    heatmap_cache_key: Option<(u64, chrono::NaiveDate)>,
    heatmap_cache: Option<[[f64; 24]; 7]>,
    sessions_shown: usize,
    /// Network tab: true = month view of the daily volume, false = last 7 days.
    net_month: bool,
    /// Result of the last CSV/JSON export `(message, is_error)` for the note under the list.
    export_note: Option<(String, bool)>,
    last_export_dir: Option<PathBuf>,

    // Summary state
    active_summary: Option<SessionSummary>,
    summary_title: String,
    summary_fresh: bool,
    summary_return_tab: ActiveTab,
    frozen_chart: Option<FrozenChart>,
    shutdown_armed_until: Option<Instant>,
    shutdown_scheduled: bool,

    // Settings inputs + debounced disk persistence
    price_input_buf: String,
    price_input_valid: bool,
    budget_buf: String,
    high_watt_alert_buf: String,
    rest_w_buf: String,
    psu_w_buf: String,
    monitor_w_bufs: Vec<String>,
    smartplug_host_buf: String,
    smartplug_poller: Arc<smartplug::SmartPlugPoller>,
    smartplug_test_state: Arc<Mutex<SmartPlugTestState>>,
    smartplug_test_gen: Arc<AtomicU64>,
    settings_dirty_since: Option<Instant>,

    // Claude state
    claude_bar_open: bool,
    claude_input: String,
    claude_status: Arc<Mutex<ClaudeStatus>>,
    claude_history: Arc<Mutex<Vec<ConvoTurn>>>,

    // Native Win32 WS_CHILD | WS_EX_LAYERED pill strip host (active in normal taskbar mode).
    strip_host: Option<TaskbarStripHandle>,
    flyout_hwnd: isize,
    /// Multi-frame cloaked reveal counter (`2` = render & swap while cloaked, `1` = uncloak & focus).
    pending_show_flyout: u8,
    /// Deferred egui font loading flag (`false` when starting collapsed in native-strip mode).
    fonts_loaded: bool,
    /// Guarded one-shot background monitor detection (`QueryDisplayConfig`, F-09).
    monitor_detect_in_flight: Arc<AtomicBool>,
    last_monitor_detect: Option<Instant>,
    /// Async startup check result for `\Strom-Widget\Elevated` logon trigger (`0=none, 1=false, 2=true`, F-18).
    autostart_check_result: Arc<AtomicU8>,
    /// Brief inline feedback shown next to the optional Admin Mode toggle in Settings.
    admin_status_note: Option<(String, bool)>,

    // Window positioning & timing
    last_rect_sync: Option<Instant>,
    initial_style_applied: bool,
    // Strip drag inside the taskbar: (cursor x at start in physical px, offset at start)
    strip_drag: Option<(i32, i32)>,
    last_applied_rect: (i32, i32, i32, i32, i32),
    last_expanded_size: (i32, i32),
    z_state: Arc<AtomicU8>,
    sessions_cache: Vec<SessionSummary>,

    // Optional automated visual verification mode (--self-test-screenshots <dir>)
    self_test_dir: Option<String>,
    self_test_isolated_appdata: Option<PathBuf>,
    self_test_step: u32,
    self_test_timer: Instant,
    self_test_waiting: bool,
    self_test_settled_frames: u8,
    self_test_scroll: Option<f32>,
    // --demo-data: frozen example readings/ports/history instead of this machine's
    demo_data: bool,
}

/// Applies or clears Windows EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) on the current process.
pub(crate) fn set_eco_qos(enable: bool) {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE,
    };
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if enable {
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        } else {
            0
        },
    };
    unsafe {
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// Asks Windows to trim idle pages from the process working set (`usize::MAX, usize::MAX`).
fn trim_working_set() {
    use windows::Win32::System::Memory::{
        SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

impl StromWidgetApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        settings: Settings,
        self_test_dir: Option<String>,
        self_test_isolated_appdata: Option<PathBuf>,
        demo_data: bool,
    ) -> Self {
        let in_self_test = self_test_dir.is_some();
        let start_collapsed_native = !in_self_test && settings.placement == "taskbar";
        // F-20: defer loading ~6 MB of Windows system fonts (Segoe UI / CascadiaMono / seguisym)
        // until first flyout expand when starting collapsed with the native Win32 D2D strip.
        // Register a zero-disk-I/O alias for `FontFamily::Name("semibold")` so Frame 1 can never
        // panic before lazy `configure_fonts` takes effect on the next egui pass.
        let fonts_loaded = if start_collapsed_native {
            Self::register_semibold_alias(&cc.egui_ctx);
            false
        } else {
            Self::configure_fonts(&cc.egui_ctx);
            true
        };
        let init_pal = ThemePalette::for_id(&settings.theme);
        theme::set_brand(theme::is_brand_theme(&settings.theme));
        theme::apply_visuals(&cc.egui_ctx, &init_pal);
        let applied_theme_id = settings.theme.clone();

        if !in_self_test {
            // Start collapsed in EcoQoS mode to keep idle CPU & power minimal.
            set_eco_qos(true);
        }

        let app_dir = Settings::app_data_dir();
        let mut session_mgr = SessionManager::new(app_dir);
        if !in_self_test {
            endsession::spawn_watcher(session_mgr.end_marker_path());
        }

        let (detected_monitors, reading, has_real_reading, sys_view) = if demo_data {
            selftest::seed_demo_history(&mut session_mgr, settings.price_ct);
            selftest::seed_demo_session(&mut session_mgr, settings.price_ct);
            let mut sv = SysMonView::default();
            apply_demo_system_data(&mut sv);
            (
                vec!["Main Display".to_string(), "Side Display".to_string()],
                selftest::demo_reading(),
                true,
                sv,
            )
        } else {
            (
                Vec::new(),
                ComputedReading::placeholder(&settings),
                false,
                SysMonView::default(),
            )
        };

        let sessions_cache = session_mgr.list_sessions(20);
        let mut active_summary = None;
        let mut summary_title = String::new();
        if let Some(rec) = session_mgr.recovered.clone() {
            active_summary = Some(rec);
            summary_title =
                t("Letzte Session (wiederhergestellt)", "Last session (restored)").to_string();
        }
        let io_epoch = session_mgr.io_epoch();
        let io_mu = Arc::new(Mutex::new(()));
        let session_mgr = Arc::new(Mutex::new(session_mgr));

        // Discover our own egui/winit HWND immediately (already created by eframe before `new`)
        // so native strip commands can wake & cloak-reveal the flyout even from `.with_visible(false)`.
        let init_flyout_hwnd = if !in_self_test {
            let h = taskbar::find_own_hwnd(WINDOW_TITLE);
            if !h.0.is_null() {
                let _ = enforce_taskbar_overlay_style_hwnd(
                    h,
                    settings.pinned,
                    settings.placement == "taskbar",
                    settings.taskbar_display == "secondary",
                    true,
                );
            }
            h.0 as isize
        } else {
            0
        };

        // Spawn dedicated Win32 WS_CHILD pill strip host outside self-test captures.
        let strip_host = (!in_self_test).then(|| {
            let handle = TaskbarStripHandle::spawn(
                StripHostConfig {
                    visible: settings.placement == "taskbar",
                    secondary: settings.taskbar_display == "secondary",
                    offset_x: settings.taskbar_offset_x,
                    auto_pos: settings.strip_auto_pos,
                    theme_mode: settings.strip_theme_mode.clone(),
                    preset_active: settings.strip_preset_name(),
                },
                cc.egui_ctx.clone(),
            );
            if init_flyout_hwnd != 0 {
                handle.set_flyout_hwnd(init_flyout_hwnd);
            }
            handle
        });

        // F-18: check elevated scheduled task logon trigger asynchronously off `main()` startup.
        let autostart_check_result = Arc::new(AtomicU8::new(0));
        if !in_self_test && settings.admin_mode {
            let res_bg = Arc::clone(&autostart_check_result);
            let _ = std::thread::Builder::new()
                .name("autostart-check".into())
                .spawn(move || {
                    let has_autostart =
                        autostart::is_enabled() || elevation::elevated_task_has_logon_trigger();
                    res_bg.store(if has_autostart { 2 } else { 1 }, Ordering::Release);
                });
        }

        let shared = Arc::new(Mutex::new(SharedSensorData {
            seq: 0,
            sessions_gen: 0,
            reading: reading.clone(),
            has_real_reading,
            high_watt_alert_active: false,
            sys: sys_view.clone(),
            settings_snap: settings.clone(),
            expanded: false,
            ports_wanted: false,
            probing_wanted: false,
            auto_probe_web_uis: settings.auto_probe_web_uis,
            scan_web_requested: false,
            wake_now: false,
            active_monitors: detected_monitors.clone(),
            last_strip_sig: None,
            // Trim working set once 5 s after launch.
            ws_trim_at: (!in_self_test).then(|| Instant::now() + Duration::from_secs(5)),
        }));
        let sensor_wake = Arc::new(Condvar::new());
        let probing_allowed = Arc::new(AtomicBool::new(false));
        let shutting_down = Arc::new(AtomicBool::new(false));
        let smartplug_poller = Arc::new(smartplug::SmartPlugPoller::new());
        if !demo_data {
            smartplug_poller.sync_config(&settings.smart_plug);
        }

        // Freeze hardware sampling completely in `--demo-data` mode so live sensors never leak.
        if !demo_data {
            let shared_bg = Arc::clone(&shared);
            let wake_bg = Arc::clone(&sensor_wake);
            let session_bg = Arc::clone(&session_mgr);
            let io_mu_bg = Arc::clone(&io_mu);
            let io_epoch_bg = Arc::clone(&io_epoch);
            let probing_bg = Arc::clone(&probing_allowed);
            let shutdown_bg = Arc::clone(&shutting_down);
            let smartplug_bg = Arc::clone(&smartplug_poller);
            let strip_bg = strip_host.clone();
            let ctx_bg = cc.egui_ctx.clone();
            let _ = std::thread::Builder::new()
                .name("sampler".into())
                .spawn(move || {
                    let shared_for_probe = Arc::clone(&shared_bg);
                    let wake_for_probe = Arc::clone(&wake_bg);
                    let probe_wake_cb = Arc::new(move || {
                        {
                            let mut g = shared_for_probe
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            g.wake_now = true;
                        }
                        wake_for_probe.notify_one();
                    });
                    let mut sampler =
                        HardwareSampler::new(Some(probe_wake_cb), Arc::clone(&probing_bg));
                    let mut last_sample_inst: Option<Instant> = None;
                    let mut last_sample_wall_ms: u64 = 0;
                    let mut monitor_refresh_ticks: u64 = 0;
                    let mut bg_has_real_reading = false;
                    let mut bg_high_watt_streak: u8 = 0;
                    let mut bg_high_watt_alert_active = false;
                    let mut cached_monitor_count: usize =
                        taskbar::detect_active_monitor_count_fast();
                    let mut hover_rings = HoverSparkRings::new();
                    let mut last_regular_reading: Option<ComputedReading> = None;
                    let mut last_today_cost_ct: f64 = 0.0;
                    let mut last_session_cost_ct: f64 = 0.0;
                    let mut last_month_proj_ct: f64 = 0.0;
                    if let Some(ref sh) = strip_bg {
                        let sh_shared = Arc::clone(&shared_bg);
                        let sh_wake = Arc::clone(&wake_bg);
                        sh.set_hover_wake_cb(Arc::new(move || {
                            {
                                let mut g = sh_shared.lock().unwrap_or_else(|e| e.into_inner());
                                g.wake_now = true;
                            }
                            sh_wake.notify_one();
                        }));
                    }

                    loop {
                        if shutdown_bg.load(Ordering::Acquire) {
                            break;
                        }
                        let active_hover_u8 = strip_bg
                            .as_ref()
                            .map_or(0u8, |sh| sh.active_hover_kind());
                        let (settings_snap, port_opts, active_monitors) = {
                            let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                            let scan_web_requested = std::mem::take(&mut guard.scan_web_requested);
                            let expanded = guard.expanded;
                            let ports_wanted = guard.ports_wanted && expanded;
                            let probing_wanted = guard.probing_wanted && expanded;
                            let auto_probe_web_uis = guard.auto_probe_web_uis && probing_wanted;
                            (
                                guard.settings_snap.clone(),
                                PortScanOpts {
                                    ports_wanted,
                                    probing_wanted,
                                    auto_probe_web_uis,
                                    scan_web_requested,
                                    expanded,
                                    strip_shows_sys: guard.settings_snap.strip_shows_sys(),
                                    strip_shows_gpu: guard.settings_snap.sys_addon
                                        && guard.settings_snap.strip_gpu,
                                    strip_shows_disk: guard.settings_snap.sys_addon
                                        && guard.settings_snap.strip_disk,
                                    mode_estimated: guard.settings_snap.mode == "estimated",
                                    hover_kind: if expanded { 0 } else { active_hover_u8 },
                                },
                                guard.active_monitors.clone(),
                            )
                        };

                        // F-07 CRITICAL: when `hover_wake_cb` wakes the sampler < 250 ms after the
                        // last regular tick, run a hover-detail-only fast path without touching
                        // `NetSampler::sample()`, `NetEtwMonitor::drain_rates()`, or `CpuPerfSampler`
                        // so network/ETW/CPU delta rates are NEVER corrupted!
                        if !port_opts.expanded
                            && !port_opts.scan_web_requested
                            && active_hover_u8 != 0
                            && last_sample_inst
                                .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
                        {
                            if let (Some(hk), Some(ref last_rd), Some(ref handle)) = (
                                hover_layout::HoverKind::from_u8(active_hover_u8),
                                &last_regular_reading,
                                &strip_bg,
                            ) {
                                let detail = sampler.sample_hover_detail_only(hk);
                                let hsnap = build_hover_snapshot(
                                    hk,
                                    last_rd,
                                    &sampler.last_sys_view,
                                    detail.as_ref(),
                                    &hover_rings,
                                    last_today_cost_ct,
                                    last_session_cost_ct,
                                    last_month_proj_ct,
                                    &settings_snap,
                                );
                                handle.push_hover_snapshot(hsnap);
                                let reprime = sampler.take_gpu_reprime_wake();
                                let base_ms =
                                    settings_snap.strip_interval_ms.clamp(500, 1000);
                                let elapsed = last_sample_inst
                                    .map(|t| t.elapsed())
                                    .unwrap_or(Duration::ZERO);
                                let sleep_dur = if reprime {
                                    Duration::from_millis(200)
                                } else {
                                    Duration::from_millis(base_ms).saturating_sub(elapsed).max(
                                        Duration::from_millis(100),
                                    )
                                };
                                if shutdown_bg.load(Ordering::Acquire) {
                                    break;
                                }
                                let mut guard =
                                    shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                                if !std::mem::take(&mut guard.wake_now)
                                    && !guard.scan_web_requested
                                    && !shutdown_bg.load(Ordering::Acquire)
                                {
                                    let _ = wake_bg.wait_timeout(guard, sleep_dur);
                                }
                                continue;
                            }
                        }

                        // F-09: never block the sampler thread on `QueryDisplayConfig`; use fast
                        // zero-RPC `EnumDisplayMonitors` count here (friendly names are loaded
                        // asynchronously on-demand when opening the Settings tab).
                        if monitor_refresh_ticks > 0 && monitor_refresh_ticks.is_multiple_of(20) {
                            cached_monitor_count = taskbar::detect_active_monitor_count_fast();
                        }
                        monitor_refresh_ticks += 1;

                        smartplug_bg.sync_config(&settings_snap.smart_plug);
                        let mut raw = sampler.sample(settings_snap.sys_addon, port_opts);
                        raw.wall_w = smartplug_bg.latest_fresh_watts();
                        if !active_monitors.is_empty() {
                            raw.active_monitor_count = Some(active_monitors.len());
                        } else if cached_monitor_count > 0 {
                            raw.active_monitor_count = Some(cached_monitor_count);
                        }

                        let idle_secs = if settings_snap.monitors_off_after_idle
                            && !endsession::dpms_active()
                        {
                            system_idle_seconds()
                        } else {
                            0
                        };
                        let monitor_factor = endsession::monitor_power_factor(
                            settings_snap.monitors_off_after_idle,
                            idle_secs,
                        );

                        let now_inst = Instant::now();
                        let dt_s = last_sample_inst
                            .map(|t| now_inst.duration_since(t).as_secs_f64())
                            .unwrap_or(2.0);
                        last_sample_inst = Some(now_inst);
                        let at_ms = session::now_ms();

                        let reading =
                            compute_with_monitor_factor(&raw, &settings_snap, monitor_factor);
                        step_high_watt_alert(
                            reading.watts,
                            settings_snap.high_watt_alert_w,
                            &mut bg_high_watt_streak,
                            &mut bg_high_watt_alert_active,
                        );

                        let net = if settings_snap.sys_addon {
                            (sampler.last_sys_view.down, sampler.last_sys_view.up)
                        } else {
                            (0.0, 0.0)
                        };

                        // P1-1: Check sleep split BEFORE acquiring `session_mgr` so lock order
                        // strictly stays `io_mu -> session_mgr` (zero race, zero deadlock).
                        let mut split_happened = false;
                        if bg_has_real_reading
                            && endsession::woke_from_sleep(last_sample_wall_ms, at_ms)
                        {
                            let _io_guard = io_mu_bg.lock().unwrap_or_else(|e| e.into_inner());
                            if shutdown_bg.load(Ordering::Acquire) {
                                break;
                            }
                            let mut mgr = session_bg.lock().unwrap_or_else(|e| e.into_inner());
                            if endsession::woke_from_sleep(mgr.last_sample(), at_ms) {
                                mgr.split_after_sleep();
                                sampler.notify_wake_from_sleep();
                                split_happened = true;
                            }
                        }

                        // F-11 + P1-1 + P1-2: serialize checkpoint bytes under `session_mgr` lock,
                        // release `session_mgr`, then flush under `io_mu` guarded by `io_epoch`!
                        let (
                            session_cost_ct,
                            today_cost_ct,
                            month_proj_ct,
                            dur_s,
                            unseen_spikes,
                            spark_sig,
                            spark_samples,
                            pending_io,
                        ) = if shutdown_bg.load(Ordering::Acquire) {
                            break;
                        } else {
                            let mut mgr = session_bg.lock().unwrap_or_else(|e| e.into_inner());
                            bg_has_real_reading = true;
                            let (_, pending_io) = mgr.add_with_timing_deferred(
                                &reading,
                                settings_snap.price_ct,
                                net,
                                at_ms,
                                dt_s,
                            );
                            last_sample_wall_ms = mgr.last_sample();
                            let spark = if settings_snap.strip_sparkline
                                || theme::skin_layout(&settings_snap.theme)
                                    == theme::SkinLayout::Horizon
                            {
                                sparkline_sig_from_deque(&mgr.live)
                            } else {
                                0
                            };
                            let samples = if settings_snap.strip_sparkline {
                                let skip = mgr.live.len().saturating_sub(24);
                                mgr.live.iter().skip(skip).map(|s| s.w).collect::<Vec<f64>>()
                            } else {
                                Vec::new()
                            };
                            let today = daybook::today();
                            let t_cost = mgr.days.day(today).map_or(0.0, |d| d.cost);
                            let m_proj = daybook::month_projection(&mgr.days, today);
                            (
                                mgr.s.cost,
                                t_cost,
                                m_proj,
                                mgr.dur_s(),
                                mgr.unseen(),
                                spark,
                                samples,
                                pending_io,
                            )
                        };

                        if let Some(days_gen) = session::flush_pending_io_guarded(
                            pending_io,
                            &io_mu_bg,
                            &io_epoch_bg,
                            &shutdown_bg,
                        ) {
                            let mut mgr = session_bg.lock().unwrap_or_else(|e| e.into_inner());
                            mgr.days.mark_persisted(days_gen);
                        }

                        last_regular_reading = Some(reading.clone());
                        last_today_cost_ct = today_cost_ct;
                        last_session_cost_ct = session_cost_ct;
                        last_month_proj_ct = month_proj_ct;

                        hover_rings.push(reading.watts, &sampler.last_sys_view, reading.gpu_util);

                        let strip_sig = compute_strip_sig(
                            &reading,
                            &sampler.last_sys_view,
                            &settings_snap,
                            session_cost_ct,
                            dur_s,
                            unseen_spikes,
                            bg_high_watt_alert_active,
                            spark_sig,
                        );
                        let sys_snapshot = sampler.last_sys_view.clone();

                        let display_on =
                            endsession::display_power_state() != endsession::DISPLAY_OFF;
                        // Push straight to the zero-GPU Win32 Direct2D pill strip when taskbar-docked.
                        if display_on && settings_snap.placement == "taskbar" {
                            if let Some(ref handle) = strip_bg {
                                let snap = build_strip_snapshot(
                                    &reading,
                                    true,
                                    &sys_snapshot,
                                    &settings_snap,
                                    bg_high_watt_alert_active,
                                    spark_samples,
                                );
                                handle.push_snapshot(snap);

                                // F-06: keep all enabled pills warm in `hover_cache` on every tick
                                // (zero extra syscalls — reuses cached top-5 rows!) so Frame 0 on
                                // initial hover open AND 0 ms pill-to-pill switch is instant.
                                let mods = settings_snap.strip_modules();
                                let mut cache_updates: [Option<hover_layout::HoverSnapshot>;
                                    hover_layout::HOVER_CACHE_SLOTS] = std::array::from_fn(|_| None);
                                let mut fill_kind = |hk: hover_layout::HoverKind| {
                                    let detail = if active_hover_u8 == hk.to_u8() {
                                        sampler
                                            .last_hover_detail
                                            .as_ref()
                                            .filter(|d| d.kind == hk)
                                            .or_else(|| sampler.cached_hover_detail(hk))
                                    } else {
                                        sampler.cached_hover_detail(hk)
                                    };
                                    cache_updates[hk.cache_idx()] = Some(build_hover_snapshot(
                                        hk,
                                        &reading,
                                        &sys_snapshot,
                                        detail,
                                        &hover_rings,
                                        today_cost_ct,
                                        session_cost_ct,
                                        month_proj_ct,
                                        &settings_snap,
                                    ));
                                };
                                fill_kind(hover_layout::HoverKind::Power);
                                if mods.cpu_ram {
                                    fill_kind(hover_layout::HoverKind::Cpu);
                                    fill_kind(hover_layout::HoverKind::Ram);
                                }
                                if mods.gpu {
                                    fill_kind(hover_layout::HoverKind::Gpu);
                                }
                                if mods.disk {
                                    fill_kind(hover_layout::HoverKind::Disk);
                                }
                                if mods.net {
                                    fill_kind(hover_layout::HoverKind::Net);
                                }
                                handle.update_hover_cache(cache_updates, active_hover_u8 != 0);
                            }
                        }

                        let gpu_reprime = sampler.take_gpu_reprime_wake();
                        let (should_repaint, do_ws_trim, sleep_dur) = {
                            let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                            guard.seq = guard.seq.wrapping_add(1);
                            if split_happened {
                                guard.sessions_gen = guard.sessions_gen.wrapping_add(1);
                            }
                            guard.reading = reading;
                            guard.has_real_reading = true;
                            guard.high_watt_alert_active = bg_high_watt_alert_active;
                            guard.sys = sys_snapshot;

                            let using_native_strip =
                                strip_bg.is_some() && guard.settings_snap.placement == "taskbar";
                            let repaint = if !display_on {
                                false
                            } else if guard.expanded {
                                true
                            } else if using_native_strip {
                                // Native Win32 WS_CHILD strip updates on its own software D2D thread:
                                // keep egui/OpenGL completely asleep (0 GPU wakeups!).
                                false
                            } else if should_repaint_collapsed(
                                guard.last_strip_sig,
                                strip_sig,
                                now_inst,
                            ) {
                                guard.last_strip_sig = Some((strip_sig, now_inst));
                                true
                            } else {
                                false
                            };

                            let trim = if let Some(deadline) = guard.ws_trim_at {
                                if now_inst >= deadline {
                                    guard.ws_trim_at = None;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            };

                            let base_ms = guard.settings_snap.strip_interval_ms.clamp(500, 5000);
                            let interval = if !display_on {
                                DPMS_OFF_SAMPLE_INTERVAL
                            } else if gpu_reprime {
                                Duration::from_millis(200)
                            } else if guard.expanded || active_hover_u8 != 0 {
                                Duration::from_millis(base_ms.clamp(500, 1000))
                            } else {
                                Duration::from_millis(base_ms)
                            };
                            (repaint, trim, interval)
                        };

                        if do_ws_trim {
                            trim_working_set();
                        }
                        if should_repaint {
                            ctx_bg.request_repaint();
                        }

                        if shutdown_bg.load(Ordering::Acquire) {
                            break;
                        }
                        let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                        if !std::mem::take(&mut guard.wake_now)
                            && !guard.scan_web_requested
                            && !shutdown_bg.load(Ordering::Acquire)
                        {
                            let _ = wake_bg.wait_timeout(guard, sleep_dur);
                        }
                    }
                });
        }

        let need_init_z_guard = !start_collapsed_native;
        let init_z_bits = if need_init_z_guard {
            (if settings.pinned { 1 } else { 0 })
                | (if settings.placement == "taskbar" { 2 } else { 0 })
                | (if settings.taskbar_display == "secondary" {
                    4
                } else {
                    0
                })
        } else {
            0
        };
        let z_state = Arc::new(AtomicU8::new(init_z_bits));
        if !in_self_test {
            spawn_taskbar_zorder_guardian(WINDOW_TITLE, Arc::clone(&z_state));
        }

        let price_input_buf = format_de_price(settings.price_ct);
        let budget_buf = if settings.monthly_budget > 0.0 {
            format_de_price(settings.monthly_budget)
        } else {
            String::new()
        };
        let high_watt_alert_buf = if settings.high_watt_alert_w > 0.0 {
            format!("{:.0}", settings.high_watt_alert_w)
        } else {
            String::new()
        };
        let rest_w_buf = format!("{:.0}", settings.rest_w);
        let psu_w_buf = format!("{:.0}", settings.psu_w);
        let monitor_w_bufs = settings
            .monitors
            .iter()
            .map(|m| format!("{:.0}", m.w))
            .collect();
        let smartplug_host_buf = settings.smart_plug.host.clone();

        let init_expanded_size = theme::expanded_window_size(&settings.theme);

        Self {
            settings,
            session_mgr,
            io_mu,
            reading,
            has_real_reading,
            sys_view,
            detected_monitors,
            sensor_shared: shared,
            sensor_wake,
            probing_allowed,
            shutting_down,
            last_sensor_seq: 0,
            last_sessions_gen: 0,
            high_watt_alert_active: false,
            applied_theme_id,
            expanded: false,
            grows_up: true,
            active_tab: ActiveTab::Live,
            chart_range_s: 900,
            pinned_chart_moment: None,
            selected_energy_part: None,
            horizon_right_tab: ui::overview::HorizonRightTab::default(),
            settings_section: ui::settings::SettingsSection::default(),
            open_spike_idx: None,
            sys_filter: String::new(),
            sys_port_filter: PortFilter::All,
            proc_sort: ProcSort::Ram,
            proc_grouped: true,
            selected_proc_key: None,
            confirm_kill_tree: None,
            proc_action_feedback: None,
            selected_proc_priority: None,
            scroll_system_top: false,
            web_scan_started_at: None,
            copy_feedback: None,
            hist_period: HistPeriod::Month,
            hist_cache_key: None,
            hist_period_cache: None,
            heatmap_cache_key: None,
            heatmap_cache: None,
            sessions_shown: 20,
            net_month: true,
            export_note: None,
            last_export_dir: None,
            active_summary,
            summary_title,
            summary_fresh: false,
            summary_return_tab: ActiveTab::Live,
            frozen_chart: None,
            shutdown_armed_until: None,
            shutdown_scheduled: false,
            price_input_buf,
            price_input_valid: true,
            budget_buf,
            high_watt_alert_buf,
            rest_w_buf,
            psu_w_buf,
            monitor_w_bufs,
            smartplug_host_buf,
            smartplug_poller,
            smartplug_test_state: Arc::new(Mutex::new(SmartPlugTestState::Idle)),
            smartplug_test_gen: Arc::new(AtomicU64::new(0)),
            settings_dirty_since: None,
            claude_bar_open: false,
            claude_input: String::new(),
            claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
            claude_history: Arc::new(Mutex::new(Vec::new())),
            strip_host,
            flyout_hwnd: init_flyout_hwnd,
            pending_show_flyout: 0,
            fonts_loaded,
            monitor_detect_in_flight: Arc::new(AtomicBool::new(false)),
            last_monitor_detect: None,
            autostart_check_result,
            admin_status_note: None,
            last_rect_sync: None,
            initial_style_applied: init_flyout_hwnd != 0,
            strip_drag: None,
            last_applied_rect: (0, 0, 0, 0, 0),
            last_expanded_size: init_expanded_size,
            z_state,
            sessions_cache,
            self_test_dir,
            self_test_isolated_appdata,
            self_test_step: 0,
            self_test_timer: Instant::now(),
            self_test_waiting: false,
            self_test_settled_frames: 0,
            self_test_scroll: None,
            demo_data,
        }
    }

    /// Registers a zero-disk-I/O alias for `FontFamily::Name("semibold")` pointing at egui's
    /// default proportional font so Frame 1 never panics before lazy `configure_fonts` applies.
    pub(crate) fn register_semibold_alias(ctx: &egui::Context) {
        let mut fonts = FontDefinitions::default();
        let prop = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(FontFamily::Name("semibold".into()), prop);
        ctx.set_fonts(fonts);
    }

    pub(crate) fn configure_fonts(ctx: &egui::Context) {
        let mut fonts = FontDefinitions::empty();
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let fonts_dir = PathBuf::from(windir).join("Fonts");

        let mut load_first = |slot: &str, files: &[&str]| -> bool {
            for file in files {
                if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
                    fonts
                        .font_data
                        .insert(slot.to_string(), FontData::from_owned(bytes));
                    return true;
                }
            }
            false
        };

        let has_prop = load_first("ui_prop", &["segoeui.ttf", "SegUIVar.ttf", "arial.ttf"]);
        let has_semi = load_first("ui_semi", &["seguisb.ttf", "segoeuib.ttf"]);
        let has_mono = load_first(
            "ui_mono",
            &["CascadiaMono.ttf", "consola.ttf", "lucon.ttf"],
        );
        let has_sym = load_first("ui_sym", &["seguisym.ttf", "segmdl2.ttf"]);

        let prop = fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default();
        if has_prop {
            prop.push("ui_prop".to_string());
        } else if has_mono {
            prop.push("ui_mono".to_string());
        }
        if has_sym {
            prop.push("ui_sym".to_string());
        }

        let semi = fonts
            .families
            .entry(FontFamily::Name("semibold".into()))
            .or_default();
        if has_semi {
            semi.push("ui_semi".to_string());
            if has_prop {
                semi.push("ui_prop".to_string());
            }
        } else if has_prop {
            semi.push("ui_prop".to_string());
        } else if has_mono {
            semi.push("ui_mono".to_string());
        }
        if has_sym {
            semi.push("ui_sym".to_string());
        }

        let mono = fonts.families.entry(FontFamily::Monospace).or_default();
        if has_mono {
            mono.push("ui_mono".to_string());
        } else if has_prop {
            mono.push("ui_prop".to_string());
        }
        if has_prop && has_mono {
            mono.push("ui_prop".to_string());
        }
        if has_sym {
            mono.push("ui_sym".to_string());
        }

        ctx.set_fonts(fonts);
    }

    /// Marks settings dirty for debounced disk persistence (350 ms) and immediately mirrors
    /// the updated settings snapshot to the background sampler thread.
    pub(crate) fn mark_settings_dirty(&mut self) {
        self.settings_dirty_since = Some(Instant::now());
        self.mirror_settings_to_sampler();
    }

    /// Immediately persists settings to disk (for discrete toggles/buttons) and syncs sampler snapshot.
    pub(crate) fn save_settings_now(&mut self) {
        self.settings_dirty_since = None;
        self.settings.save();
        self.mirror_settings_to_sampler();
    }

    /// Flushes any pending debounced settings save if `force` or the debounce window elapsed.
    pub(crate) fn flush_settings_if_dirty(&mut self, force: bool) {
        if let Some(since) = self.settings_dirty_since {
            if force || since.elapsed() >= SETTINGS_DEBOUNCE {
                self.settings.save();
                self.settings_dirty_since = None;
            }
        }
    }

    /// Invalidates any in-flight Smart Plug test request and clears visible test feedback.
    pub(crate) fn reset_smartplug_test_state(&self) -> u64 {
        let next = self.smartplug_test_gen.fetch_add(1, Ordering::AcqRel) + 1;
        *self
            .smartplug_test_state
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = SmartPlugTestState::Idle;
        next
    }

    /// Commits `smartplug_host_buf` into `settings.smart_plug.host` (never called on keystrokes).
    pub(crate) fn commit_smartplug_host_buf(&mut self, save_now: bool) {
        let next: String = self.smartplug_host_buf.trim().chars().take(253).collect();
        if self.settings.smart_plug.host != next {
            self.settings.smart_plug.host = next;
            if save_now {
                self.save_settings_now();
            } else {
                self.mark_settings_dirty();
            }
        }
    }

    fn mirror_settings_to_sampler(&self) {
        if !self.demo_data {
            self.smartplug_poller.sync_config(&self.settings.smart_plug);
        }
        let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
        guard.settings_snap = self.settings.clone();
        guard.auto_probe_web_uis =
            self.settings.auto_probe_web_uis && self.expanded && self.active_tab == ActiveTab::System;
        // Invalidate cached strip signature so the next tick reflects changed price/PSU/monitors.
        guard.last_strip_sig = None;
        if let Some(ref handle) = self.strip_host {
            handle.update_config(StripHostConfig {
                visible: self.settings.placement == "taskbar",
                secondary: self.settings.taskbar_display == "secondary",
                offset_x: self.settings.taskbar_offset_x,
                auto_pos: self.settings.strip_auto_pos,
                theme_mode: self.settings.strip_theme_mode.clone(),
                preset_active: self.settings.strip_preset_name(),
            });
            let spark_samples = {
                let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
                if self.settings.strip_sparkline {
                    let skip = mgr.live.len().saturating_sub(24);
                    mgr.live.iter().skip(skip).map(|s| s.w).collect::<Vec<f64>>()
                } else {
                    Vec::new()
                }
            };
            handle.push_snapshot(build_strip_snapshot(
                &self.reading,
                self.has_real_reading,
                &self.sys_view,
                &self.settings,
                self.high_watt_alert_active,
                spark_samples,
            ));
        }
    }

    fn set_flyout_window_visible(&mut self, visible: bool) {
        if let Some(ref handle) = self.strip_host {
            handle.set_flyout_open(visible);
        }
        if self.self_test_dir.is_some() || self.flyout_hwnd == 0 {
            return;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW,
        };
        unsafe {
            let hwnd = HWND(self.flyout_hwnd as *mut _);
            let cur_visible = IsWindowVisible(hwnd).as_bool();
            if visible {
                let _ = set_window_cloaked(hwnd, false);
                if !cur_visible {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
            } else {
                if cur_visible {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                let _ = set_window_cloaked(hwnd, false);
            }
        }
    }

    fn focus_flyout_window(&self) {
        if self.self_test_dir.is_some() || self.flyout_hwnd == 0 {
            return;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_SHOW};
        unsafe {
            let hwnd = HWND(self.flyout_hwnd as *mut _);
            let _ = set_window_cloaked(hwnd, false);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn is_flyout_foreground(&self) -> bool {
        if self.flyout_hwnd == 0 {
            return true;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let fg = unsafe { GetForegroundWindow() };
        fg == HWND(self.flyout_hwnd as *mut _)
    }

    /// F-09: Queries connected display friendly names (`QueryDisplayConfig`) on a guarded one-shot
    /// background thread when opening `Settings` or when cache is stale (> 180 s).
    fn maybe_refresh_monitors_async(&mut self, ctx: &egui::Context) {
        if self.demo_data {
            return;
        }
        let stale = self.detected_monitors.is_empty()
            || self
                .last_monitor_detect
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(180));
        if !stale {
            return;
        }
        if self
            .monitor_detect_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.last_monitor_detect = Some(Instant::now());
        let shared = Arc::clone(&self.sensor_shared);
        let in_flight = Arc::clone(&self.monitor_detect_in_flight);
        let ctx_bg = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("detect-monitors".into())
            .spawn(move || {
                let names = taskbar::detect_active_monitors();
                {
                    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.active_monitors = names;
                    g.seq = g.seq.wrapping_add(1);
                }
                in_flight.store(false, Ordering::Release);
                ctx_bg.request_repaint();
            });
    }

    pub(crate) fn toggle_admin_mode(&mut self, ctx: &egui::Context) {
        if !elevation::is_elevated() {
            let helper_args = if self.settings.autostart {
                "--install-elevated-task --autostart"
            } else {
                "--install-elevated-task"
            };
            match elevation::run_elevated_helper(helper_args) {
                Ok(true) => {
                    // Manage HKCU Run in the invoking user's process (safe for over-the-shoulder UAC).
                    if self.settings.autostart {
                        let _ = autostart::set(false);
                    }
                    self.settings.admin_mode = true;
                    self.save_settings_now();
                    release_single_instance();
                    if elevation::launch_via_scheduled_task() {
                        self.shutdown_cleanly();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        std::process::exit(0);
                    }
                    // Launch failed: re-claim mutex and keep the current Zero-Admin instance alive.
                    let _ = claim_single_instance();
                    self.admin_status_note = Some((
                        t(
                            "Aufgabe angelegt – bitte einmal neu starten.",
                            "Task registered – please restart once.",
                        )
                        .to_string(),
                        false,
                    ));
                }
                Ok(false) => {
                    self.admin_status_note = Some((
                        t(
                            "UAC abgebrochen – weiter im Zero-Admin-Modus.",
                            "UAC cancelled – staying in Zero-Admin mode.",
                        )
                        .to_string(),
                        false,
                    ));
                }
                Err(e) => {
                    self.admin_status_note = Some((e, true));
                }
            }
        } else {
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let had_logon_trigger = elevation::elevated_task_has_logon_trigger();
            if let Err(e) = elevation::remove_elevated_task_direct() {
                self.admin_status_note = Some((e, true));
                return;
            }
            if had_logon_trigger {
                let _ = autostart::set(true);
            }
            self.settings.admin_mode = false;
            self.settings.autostart = autostart::is_enabled();
            self.save_settings_now();
            release_single_instance();
            if !exe.is_empty() && elevation::spawn_unelevated_exe(&exe, "--no-relaunch") {
                self.shutdown_cleanly();
                ctx.send_viewport_cmd(ViewportCommand::Close);
                std::process::exit(0);
            }
            // Launch failed: keep the current elevated instance alive cleanly.
            let _ = claim_single_instance();
            self.admin_status_note = Some((
                t(
                    "Admin-Aufgabe entfernt – beim nächsten Start Zero-Admin.",
                    "Admin task removed – Zero-Admin on next launch.",
                )
                .to_string(),
                false,
            ));
        }
    }

    fn process_strip_commands(&mut self, ctx: &egui::Context) {
        let Some(handle) = self.strip_host.clone() else {
            return;
        };
        let cmds = handle.drain_commands();
        for cmd in cmds {
            match cmd {
                StripCommand::OpenOrToggleTab(tab) => {
                    if self.expanded && self.active_tab == tab {
                        // F-08: if the flyout is already open but hidden behind another app,
                        // bring it to foreground instead of closing it!
                        if self.pending_show_flyout == 0 && !self.is_flyout_foreground() {
                            self.focus_flyout_window();
                        } else {
                            self.toggle_expand(ctx, Some(false));
                        }
                    } else {
                        self.switch_tab(tab);
                        if !self.expanded {
                            self.toggle_expand(ctx, Some(true));
                        } else {
                            self.focus_flyout_window();
                        }
                    }
                }
                StripCommand::OpenTabWithSort(tab, sort_opt) => {
                    if let Some(s) = sort_opt {
                        self.proc_sort = s;
                    }
                    self.switch_tab(tab);
                    if !self.expanded {
                        self.toggle_expand(ctx, Some(true));
                    } else {
                        self.focus_flyout_window();
                    }
                }
                StripCommand::RequestEnableAdminMode => {
                    self.toggle_admin_mode(ctx);
                }
                StripCommand::OffsetChanged(ofs) => {
                    self.settings.taskbar_offset_x = ofs;
                    self.settings.strip_auto_pos = false;
                    self.save_settings_now();
                    self.sync_window_geometry(ctx, true);
                }
                StripCommand::ResetAutoPos => {
                    self.reset_taskbar_auto_pos(ctx);
                }
                StripCommand::ApplyPreset(preset) => {
                    self.settings.apply_strip_preset(preset);
                    self.save_settings_now();
                    self.sync_sensor_flags(false);
                }
                StripCommand::TriggerGoodNight => {
                    self.trigger_goodnight(ctx);
                }
                StripCommand::Quit => {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

    pub(crate) fn sync_sensor_flags(&mut self, request_web_scan: bool) {
        let want_ports = self.expanded
            && self.settings.sys_addon
            && matches!(self.active_tab, ActiveTab::Live | ActiveTab::System);
        let want_probing = self.expanded && self.active_tab == ActiveTab::System;
        // Immediately gate ProbePool workers before even waking the sampler thread so collapsing
        // or leaving the System tab aborts all queued probes with zero packets sent.
        self.probing_allowed
            .store(want_probing || (self.expanded && request_web_scan), Ordering::Release);
        let wake_needed = {
            let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
            let opened_panel = self.expanded && !guard.expanded;
            let opened_ports = want_ports && !guard.ports_wanted;
            let opened_probing = want_probing && !guard.probing_wanted;
            guard.expanded = self.expanded;
            guard.settings_snap = self.settings.clone();
            guard.ports_wanted = want_ports;
            guard.probing_wanted = want_probing;
            guard.auto_probe_web_uis = self.settings.auto_probe_web_uis && want_probing;
            if request_web_scan {
                guard.scan_web_requested = true;
            } else if !want_probing {
                guard.scan_web_requested = false;
            }
            let wake = opened_panel || opened_ports || opened_probing || request_web_scan;
            if wake {
                guard.wake_now = true;
                guard.last_strip_sig = None;
            }
            wake
        };
        if wake_needed {
            self.sensor_wake.notify_one();
        }
    }

    /// Cleanly stops background sampling, cancels any running Claude CLI subprocess, flushes
    /// settings, and archives the session on quit.
    pub(crate) fn shutdown_cleanly(&mut self) {
        self.shutting_down.store(true, Ordering::Release);
        self.probing_allowed.store(false, Ordering::Release);
        self.smartplug_poller.shutdown();
        self.sensor_wake.notify_one();
        if let Some(ref handle) = self.strip_host {
            handle.shutdown();
        }
        net_etw::stop_session_if_running();
        claude::cancel_active();
        if self.self_test_dir.is_none() {
            if self.active_tab == ActiveTab::Settings {
                self.commit_smartplug_host_buf(true);
            }
            self.flush_settings_if_dirty(true);
            // P1-1: lock order `io_mu -> session_mgr` prevents preempted sampler writes from
            // overwriting final `days.json` or resurrecting deleted `current.json`.
            let _io_guard = self.io_mu.lock().unwrap_or_else(|e| e.into_inner());
            let mut mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.end_on_quit();
        }
    }

    /// Nudges the taskbar offset by `delta` DIP from the settings page, seeding from the
    /// currently displayed strip position when `strip_auto_pos == true` (`P2-8`).
    pub(crate) fn nudge_taskbar_offset_by(&mut self, ctx: &egui::Context, delta: i32) {
        let scale = ctx.pixels_per_point().max(1.0);
        let (cw, _) = self.compact_dimensions();
        let secondary = self.settings.taskbar_display == "secondary";
        let base = if self.settings.strip_auto_pos {
            self.strip_host
                .as_ref()
                .and_then(|h| h.current_displayed_offset_dip())
                .or_else(|| {
                    taskbar::query_taskbar_geometry(secondary).map(|tb| {
                        taskbar::seed_nudge_base_offset_pure(
                            tb,
                            cw,
                            true,
                            self.settings.taskbar_offset_x,
                        )
                    })
                })
                .unwrap_or(self.settings.taskbar_offset_x)
        } else {
            self.settings.taskbar_offset_x
        };
        self.settings.strip_auto_pos = false;
        self.settings.taskbar_offset_x =
            taskbar::clamp_taskbar_offset(base + delta, cw, scale, secondary);
        self.save_settings_now();
        self.sync_window_geometry(ctx, true);
    }

    /// Re-enables Win11 centered-aware automatic taskbar strip positioning (`strip_auto_pos = true`).
    pub(crate) fn reset_taskbar_auto_pos(&mut self, ctx: &egui::Context) {
        self.settings.strip_auto_pos = true;
        self.settings.taskbar_offset_x = 0;
        self.save_settings_now();
        self.sync_window_geometry(ctx, true);
    }

    fn compact_dimensions(&self) -> (i32, i32) {
        if self.settings.placement == "taskbar" {
            (self.settings.taskbar_strip_width(), 42)
        } else {
            let (base_w, base_h) = if self.settings.size == "m" {
                (320, 56)
            } else {
                (232, 46)
            };
            let w = base_w.max(self.settings.taskbar_strip_width());
            (w, base_h)
        }
    }

    fn expanded_dimensions(&self) -> (i32, i32) {
        let claude_active = !matches!(
            *self.claude_status.lock().unwrap_or_else(|e| e.into_inner()),
            ClaudeStatus::Idle
        );
        let claude_extra_h =
            ui::flyout::claude_dock_reserve(claude_active, self.claude_bar_open).ceil() as i32;
        theme::expanded_window_size_for_state(
            &self.settings.theme,
            self.active_tab == ActiveTab::Live,
            claude_extra_h,
        )
    }

    fn sync_window_geometry(&mut self, ctx: &egui::Context, force: bool) {
        let (ew, eh) = self.expanded_dimensions();
        let size_changed = self.expanded && (ew, eh) != self.last_expanded_size;
        let throttle = if self.expanded {
            Duration::from_millis(450)
        } else {
            Duration::from_secs(5)
        };
        if !force
            && !size_changed
            && self
                .last_rect_sync
                .is_some_and(|t| t.elapsed() < throttle)
        {
            return;
        }
        self.last_rect_sync = Some(Instant::now());

        let scale = ctx.pixels_per_point().max(1.0);
        let (cw, ch) = self.compact_dimensions();

        let in_taskbar = self.settings.placement == "taskbar";
        let on_secondary = self.settings.taskbar_display == "secondary";
        // Pre-position the hidden egui flyout on its expanded geometry while collapsed in taskbar
        // mode so ShowWindow(SW_SHOW) on pill click never flashes at compact strip size.
        let use_expanded_geom = self.expanded || (in_taskbar && self.strip_host.is_some());
        let (x, y, w, h, grows_up) = compute_window_rect(
            &self.settings.placement,
            use_expanded_geom,
            cw,
            ch,
            ew,
            eh,
            self.settings.taskbar_offset_x,
            self.settings.strip_auto_pos,
            scale,
            on_secondary,
        );
        self.grows_up = grows_up;
        // When collapsed in taskbar mode with the native WS_CHILD strip active, Explorer owns
        // Z-order and fullscreen occlusion; z-guard stands down until the flyout opens or corner mode runs.
        let need_z_guard = self.expanded || !in_taskbar || self.strip_host.is_none();
        let z_bits = if need_z_guard {
            (if self.settings.pinned { 1 } else { 0 })
                | (if in_taskbar { 2 } else { 0 })
                | (if on_secondary { 4 } else { 0 })
        } else {
            0
        };
        let prev_z_bits = self.z_state.swap(z_bits, Ordering::AcqRel);
        if z_bits != prev_z_bits {
            taskbar::notify_zguard_dirty();
        }

        let target_i = (
            (x * 10.0) as i32,
            (y * 10.0) as i32,
            (w * 10.0) as i32,
            (h * 10.0) as i32,
            (scale * 100.0) as i32,
        );
        if force || size_changed || target_i != self.last_applied_rect {
            self.last_applied_rect = target_i;
            if self.expanded {
                self.last_expanded_size = (ew, eh);
            }
            if self.flyout_hwnd != 0
                && self.self_test_dir.is_none()
                && self.expanded
                && self.pending_show_flyout == 0
            {
                // Single atomic Win32 move+resize in target-monitor physical pixels (no 2-step taskbar jump).
                let (phys_x, phys_y, phys_w, phys_h, _) = taskbar::compute_window_rect_physical(
                    &self.settings.placement,
                    true,
                    cw,
                    ch,
                    ew,
                    eh,
                    self.settings.taskbar_offset_x,
                    self.settings.strip_auto_pos,
                    scale,
                    on_secondary,
                );
                use windows::Win32::Foundation::HWND;
                use windows::Win32::UI::WindowsAndMessaging::{
                    SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
                };
                unsafe {
                    let _ = SetWindowPos(
                        HWND(self.flyout_hwnd as *mut _),
                        HWND::default(),
                        phys_x,
                        phys_y,
                        phys_w,
                        phys_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            } else {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(w, h)));
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(x, y)));
            }
        }

        // F-10: pass cached `flyout_hwnd` directly (no `FindWindowW`) and skip the 40-window
        // fullscreen scan when explicitly opening the flyout on user click!
        if force || !self.initial_style_applied {
            use windows::Win32::Foundation::HWND;
            let hwnd = if self.flyout_hwnd != 0 {
                HWND(self.flyout_hwnd as *mut _)
            } else {
                taskbar::find_own_hwnd(WINDOW_TITLE)
            };
            if !hwnd.0.is_null() {
                let skip_fs = self.expanded && force;
                if enforce_taskbar_overlay_style_hwnd(
                    hwnd,
                    self.settings.pinned,
                    in_taskbar,
                    on_secondary,
                    skip_fs,
                ) {
                    self.initial_style_applied = true;
                }
            }
            if need_z_guard {
                taskbar::notify_zguard_dirty();
            }
        }
    }

    fn poll_sensors(&mut self) {
        if self.demo_data {
            return;
        }
        let refresh_sessions = {
            let guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
            if guard.seq == self.last_sensor_seq && guard.sessions_gen == self.last_sessions_gen {
                return;
            }
            self.last_sensor_seq = guard.seq;
            self.reading = guard.reading.clone();
            self.has_real_reading = guard.has_real_reading;
            self.high_watt_alert_active = guard.high_watt_alert_active;
            self.sys_view = guard.sys.clone();
            if self.detected_monitors != guard.active_monitors {
                self.detected_monitors = guard.active_monitors.clone();
            }
            if guard.sessions_gen != self.last_sessions_gen {
                self.last_sessions_gen = guard.sessions_gen;
                true
            } else {
                false
            }
        };

        if refresh_sessions {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            self.sessions_cache = mgr.list_sessions(self.sessions_shown);
        }
    }

    fn toggle_expand(&mut self, ctx: &egui::Context, want: Option<bool>) {
        let was_expanded = self.expanded;
        let next = want.unwrap_or(!self.expanded);
        if !next {
            self.pinned_chart_moment = None;
            self.selected_energy_part = None;
            if self.active_tab == ActiveTab::Settings {
                self.commit_smartplug_host_buf(true);
            }
            {
                let mut mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
                mgr.mark_seen();
            }
            self.flush_settings_if_dirty(true);
        }
        self.expanded = next;

        // EcoQoS ON when collapsed, OFF when expanded for responsive UI interaction.
        set_eco_qos(!self.expanded);

        // Schedule a one-shot working-set trim 10 s after collapsing from expanded mode.
        {
            let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
            if was_expanded && !self.expanded {
                guard.ws_trim_at = Some(Instant::now() + Duration::from_secs(10));
            } else if self.expanded {
                guard.ws_trim_at = None;
            }
        }

        if self.expanded {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            self.sessions_cache = mgr.list_sessions(self.sessions_shown);
        }
        let in_native_taskbar = self.settings.placement == "taskbar" && self.strip_host.is_some();
        if self.expanded && in_native_taskbar && !was_expanded {
            // F-08: reveal ONLY after the expanded frame finishes painting & swapping into DWM
            // while cloaked (`pending_show_flyout`: 2 -> 1 -> 0) for zero stale/compact flash!
            self.pending_show_flyout = 2;
            ctx.request_repaint();
        } else {
            self.pending_show_flyout = 0;
            let show_egui = self.expanded || !in_native_taskbar;
            self.set_flyout_window_visible(show_egui);
        }
        self.sync_sensor_flags(false);
        self.sync_window_geometry(ctx, true);
    }

    /// Switches active tab cleanly, flushing settings and clearing transient summary state.
    pub(crate) fn switch_tab(&mut self, tab_id: ActiveTab) {
        self.pinned_chart_moment = None;
        if self.active_tab == ActiveTab::Settings && tab_id != ActiveTab::Settings {
            self.commit_smartplug_host_buf(true);
            self.flush_settings_if_dirty(true);
        }
        if self.active_tab == ActiveTab::Summary && tab_id != ActiveTab::Summary {
            self.frozen_chart = None;
            self.summary_fresh = false;
        }
        self.active_tab = tab_id;
        if tab_id == ActiveTab::Sessions {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            self.sessions_cache = mgr.list_sessions(self.sessions_shown);
        }
        if tab_id == ActiveTab::Spikes {
            let mut mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            mgr.mark_seen();
        }
        self.sync_sensor_flags(false);
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        let text_focused = ctx.wants_keyboard_input();

        if self.expanded
            && ctx.input(|i| i.modifiers.command && !i.modifiers.alt && i.key_pressed(Key::K))
        {
            self.claude_bar_open = !self.claude_bar_open;
            return;
        }

        if self.expanded
            && !text_focused
            && self.active_tab != ActiveTab::Live
            && ctx.input(|i| i.key_pressed(Key::Backspace))
        {
            self.switch_tab(ActiveTab::Live);
            return;
        }

        if !text_focused && ctx.input(|i| i.key_pressed(Key::Escape)) {
            let mut handled = false;
            {
                let mut st = self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(*st, ClaudeStatus::Idle) {
                    claude::cancel_active();
                    *st = ClaudeStatus::Idle;
                    handled = true;
                }
            }
            if !handled && self.claude_bar_open {
                self.claude_bar_open = false;
                handled = true;
            }
            if !handled && (self.pinned_chart_moment.is_some() || self.selected_energy_part.is_some())
            {
                self.pinned_chart_moment = None;
                self.selected_energy_part = None;
                handled = true;
            }
            if !handled && self.confirm_kill_tree.is_some() {
                self.confirm_kill_tree = None;
                handled = true;
            }
            if !handled
                && self.expanded
                && matches!(
                    theme::skin_layout(&self.settings.theme),
                    theme::SkinLayout::Pulse | theme::SkinLayout::Horizon
                )
                && self.active_tab != ActiveTab::Live
            {
                let target = if self.active_tab == ActiveTab::Summary
                    && self.summary_return_tab != ActiveTab::Summary
                {
                    self.summary_return_tab
                } else {
                    ActiveTab::Live
                };
                self.switch_tab(target);
                handled = true;
            }
            if !handled && self.expanded {
                self.toggle_expand(ctx, Some(false));
            }
            return;
        }

        if self.expanded && !text_focused {
            let no_mods = ctx.input(|i| !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command);
            if no_mods {
                let target = ctx.input(|i| {
                    if i.key_pressed(Key::Num1) {
                        Some(ActiveTab::Live)
                    } else if i.key_pressed(Key::Num2) {
                        Some(ActiveTab::Sessions)
                    } else if i.key_pressed(Key::Num3) {
                        Some(if self.settings.sys_addon {
                            ActiveTab::Net
                        } else {
                            ActiveTab::Settings
                        })
                    } else if i.key_pressed(Key::Num4) {
                        if self.settings.sys_addon {
                            Some(ActiveTab::System)
                        } else {
                            Some(ActiveTab::Spikes)
                        }
                    } else if i.key_pressed(Key::Num5) {
                        Some(ActiveTab::Settings)
                    } else if i.key_pressed(Key::Num6) {
                        Some(ActiveTab::Spikes)
                    } else {
                        None
                    }
                });
                if let Some(tab) = target {
                    self.switch_tab(tab);
                }
            }
        }
    }

    fn trigger_goodnight(&mut self, ctx: &egui::Context) {
        let (summary, sessions_cache) = {
            // P1-1: lock order `io_mu -> session_mgr` prevents preempted sampler writes from
            // clobbering finalized `days.json` or resurrecting `current.json`.
            let _io_guard = self.io_mu.lock().unwrap_or_else(|e| e.into_inner());
            let mut mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let dur_s = (mgr.s.last.saturating_sub(mgr.s.start)) as f64 / 1000.0;
            let summary = if dur_s >= 5.0 && mgr.s.wh > 0.0001 {
                Some(mgr.finalize(t("Gute Nacht", "Good night")))
            } else {
                None
            };
            mgr.reset();
            let cache = mgr.list_sessions(self.sessions_shown);
            (summary, cache)
        };
        self.sessions_cache = sessions_cache;
        self.open_summary_view(summary, t("Session beendet", "Session ended"), true);
        if !self.expanded {
            self.toggle_expand(ctx, Some(true));
        }
    }
}

impl eframe::App for StromWidgetApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown_cleanly();
        if self.self_test_dir.is_some() {
            selftest::cleanup_isolated_appdata(&self.self_test_isolated_appdata);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.self_test_dir.is_some() {
            // Suppress stray desktop mouse-cursor hover tooltips/crosshairs during automated captures.
            ctx.input_mut(|i| {
                i.pointer = egui::PointerState::default();
            });
        }
        self.poll_sensors();
        // Apply async startup autostart check result once available (F-18).
        match self.autostart_check_result.swap(0, Ordering::AcqRel) {
            1 => self.settings.autostart = false,
            2 => self.settings.autostart = true,
            _ => {}
        }
        // Discover our own egui/winit HWND once outside self-test mode so the native taskbar strip
        // can wake/hide the flyout cleanly (0 OpenGL swaps while collapsed in taskbar mode).
        if self.self_test_dir.is_none() && self.flyout_hwnd == 0 {
            let hwnd = taskbar::find_own_hwnd(WINDOW_TITLE);
            if !hwnd.0.is_null() {
                self.flyout_hwnd = hwnd.0 as isize;
                if let Some(ref handle) = self.strip_host {
                    handle.set_flyout_hwnd(self.flyout_hwnd);
                }
            }
        }
        self.process_strip_commands(ctx);
        self.flush_settings_if_dirty(false);
        if self.settings_dirty_since.is_some() {
            ctx.request_repaint_after(SETTINGS_DEBOUNCE);
        }

        // Alt+F4 or a close from outside: stop sampler, cancel Claude, flush settings & archive.
        if ctx.input(|i| i.viewport().close_requested()) {
            self.shutdown_cleanly();
            return;
        }

        // P1-4: If the native strip thread exited fatally (D2D/watcher failure), drop `strip_host`
        // and fall back cleanly to the compact egui strip window so the app never stays invisible!
        if self.strip_host.as_ref().is_some_and(|h| h.has_failed()) {
            self.strip_host = None;
            self.pending_show_flyout = 0;
            if !self.fonts_loaded {
                Self::configure_fonts(ctx);
                self.fonts_loaded = true;
            }
            self.set_flyout_window_visible(true);
            self.sync_window_geometry(ctx, true);
        }

        // F-08 / F-20: While collapsed with the native Win32 taskbar strip active, keep the egui
        // window hidden & uncloaked and return BEFORE `CentralPanel` (0 compact paint, 0 flash!).
        if !self.expanded && self.strip_host.is_some() && self.settings.placement == "taskbar" {
            self.pending_show_flyout = 0;
            self.set_flyout_window_visible(false);
            self.sync_window_geometry(ctx, false);
            return;
        }

        // F-20 + P2-1: Lazily load system fonts on first expand (or when switching to desktop corner
        // mode). Keep window cloaked for 3 frames (`pending_show_flyout.max(3)`) so `set_fonts`
        // takes effect on Frame 2, swaps with real fonts, and uncloaks on Frame 3 with 0 font flash!
        if !self.fonts_loaded {
            Self::configure_fonts(ctx);
            self.fonts_loaded = true;
            if self.pending_show_flyout > 0 {
                self.pending_show_flyout = self.pending_show_flyout.max(3);
            }
            ctx.request_repaint();
            return;
        }

        if self.strip_host.is_some() && self.pending_show_flyout == 0 {
            let should_show = self.expanded || self.settings.placement != "taskbar";
            self.set_flyout_window_visible(should_show);
        }
        self.sync_window_geometry(ctx, false);

        if self.expanded && self.active_tab == ActiveTab::Settings {
            self.maybe_refresh_monitors_async(ctx);
        }

        self.handle_keyboard_shortcuts(ctx);

        // Keep high-wattage alert synchronized immediately if user clears the threshold.
        if self.settings.high_watt_alert_w <= 0.0 {
            self.high_watt_alert_active = false;
        }

        let pal = ThemePalette::for_id(&self.settings.theme);
        theme::set_brand(theme::is_brand_theme(&self.settings.theme));
        if self.applied_theme_id != self.settings.theme {
            theme::apply_visuals(ctx, &pal);
            self.applied_theme_id = self.settings.theme.clone();
            self.sync_window_geometry(ctx, true);
        }
        let alpha = if self.expanded {
            1.0
        } else {
            (self.settings.opacity as f32 / 100.0).clamp(0.35, 1.0)
        };

        let outer_frame = egui::Frame::none()
            .fill(pal.ground.gamma_multiply(alpha))
            .stroke(Stroke::new(1.0_f32, pal.frame))
            .rounding(Rounding::same(if self.settings.placement == "taskbar" && !self.expanded {
                8.0
            } else {
                theme::RADIUS_WINDOW
            }))
            .inner_margin(Margin::same(0.0));

        egui::CentralPanel::default()
            .frame(outer_frame)
            .show(ctx, |ui| {
                if !self.expanded {
                    self.render_compact_strip(ui, ctx, &pal);
                } else {
                    self.render_expanded_flyout(ui, ctx, &pal);
                }
            });

        // Atomic immediate geometry sync when a tab switch, layout toggle, or Claude dock changed
        // the expanded window dimensions inside this frame (e.g. Horizon 316 <-> 520).
        if self.expanded && self.expanded_dimensions() != self.last_expanded_size {
            self.sync_window_geometry(ctx, true);
        }

        // F-08: Uncloak & reveal flyout right after the expanded frame has swapped into DWM!
        if self.pending_show_flyout > 1 {
            self.pending_show_flyout -= 1;
            ctx.request_repaint();
        } else if self.pending_show_flyout == 1 {
            self.pending_show_flyout = 0;
            self.set_flyout_window_visible(true);
        }

        self.handle_self_test(ctx);
    }
}

/// Holds the single-instance mutex handle so elevated/unelevated relaunches can release it cleanly.
static SINGLE_INSTANCE_MUTEX: AtomicIsize = AtomicIsize::new(0);

pub(crate) fn release_single_instance() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    let raw = SINGLE_INSTANCE_MUTEX.swap(0, Ordering::AcqRel);
    if raw != 0 {
        unsafe {
            let _ = CloseHandle(HANDLE(raw as *mut _));
        }
    }
}

/// Only one widget per user session: two instances share the window title and would move
/// each other's windows. Returns false if another instance already runs.
fn claim_single_instance() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    match unsafe { CreateMutexW(None, true, w!(r"Local\StromWidgetSingleInstance")) } {
        Ok(handle) => {
            if (unsafe { GetLastError() }) == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                false
            } else {
                SINGLE_INSTANCE_MUTEX.store(handle.0 as isize, Ordering::Release);
                true
            }
        }
        Err(_) => true,
    }
}

/// Scans raw OS CLI arguments before `std::env::args()` so non-UTF-16 arguments cannot panic
/// prior to `--mcp` dispatch, while skipping value tokens of value-taking flags.
fn has_mcp_flag<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == "--self-test-screenshots" || s == "--zoom" {
            let _ = iter.next();
            continue;
        }
        if s == "--mcp" {
            return true;
        }
    }
    false
}

fn main() -> eframe::Result<()> {
    // Early-exit read-only local MCP stdio server BEFORE `std::env::args()`, single-instance
    // mutex, GUI/OpenGL, taskbar attach, or any background thread spawns.
    if has_mcp_flag(std::env::args_os()) {
        std::process::exit(mcp::run_stdio_server());
    }
    let args: Vec<String> = std::env::args().collect();
    let mut self_test_dir: Option<String> = None;
    let mut demo_data = false;
    let mut install_elevated = false;
    let mut remove_elevated = false;
    let mut flag_autostart = false;
    let mut elevated_launch = false;
    let mut no_relaunch = false;
    // --zoom 2: render everything at 2x (sharper screenshots)
    let mut zoom: Option<f32> = None;
    for i in 0..args.len() {
        match args[i].as_str() {
            "--self-test-screenshots" if i + 1 < args.len() => {
                self_test_dir = Some(args[i + 1].clone());
            }
            "--demo-data" => demo_data = true,
            "--install-elevated-task" => install_elevated = true,
            "--remove-elevated-task" => remove_elevated = true,
            "--autostart" => flag_autostart = true,
            "--elevated-launch" => elevated_launch = true,
            "--no-relaunch" => no_relaunch = true,
            "--zoom" if i + 1 < args.len() => {
                zoom = args[i + 1]
                    .parse::<f32>()
                    .ok()
                    .filter(|z| z.is_finite())
                    .map(|z| z.clamp(1.0, 4.0));
            }
            _ => {}
        }
    }

    // One-shot elevated helper invocations (triggered via UAC RunAs from Settings / Net hover card).
    if install_elevated {
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        if exe.is_empty() || elevation::install_elevated_task_direct(&exe, flag_autostart).is_err() {
            std::process::exit(1);
        }
        std::process::exit(0);
    }
    if remove_elevated {
        if elevation::remove_elevated_task_direct().is_err() {
            std::process::exit(1);
        }
        std::process::exit(0);
    }

    // Auto-isolate %APPDATA% before loading settings or spawning any threads so
    // `--self-test-screenshots` NEVER reads or modifies the user's real %APPDATA%\Strom-Widget.
    let isolated_appdata = if self_test_dir.is_some() {
        let dir = selftest::create_isolated_appdata_dir();
        std::env::set_var("APPDATA", &dir);
        selftest::spawn_watchdog(Some(dir.clone()));
        Some(dir)
    } else {
        None
    };

    // The screenshot self-test may run beside the real widget (it uses its own isolated APPDATA).
    if self_test_dir.is_none() && !claim_single_instance() {
        return Ok(());
    }

    let mut settings = if self_test_dir.is_some() && demo_data {
        selftest::demo_settings()
    } else {
        Settings::load()
    };

    // If user opted into Admin Mode and the scheduled task exists, transparently relaunch elevated.
    if self_test_dir.is_none()
        && !elevated_launch
        && !no_relaunch
        && settings.admin_mode
        && !elevation::is_elevated()
        && elevation::is_elevated_task_installed()
    {
        release_single_instance();
        if elevation::launch_via_scheduled_task() {
            return Ok(());
        }
        let _ = claim_single_instance();
    }

    if self_test_dir.is_none() && !settings.admin_mode {
        // Fast Registry read; when `admin_mode` is true, `schtasks.exe` check runs asynchronously
        // off the startup critical path (`F-18`).
        settings.autostart = autostart::is_enabled();
    }
    i18n::set_en(settings.lang == "en");
    i18n::set_usd(settings.currency == "USD");
    let (cw, ch) = if settings.placement == "taskbar" {
        (settings.taskbar_strip_width() as f32, 42.0)
    } else {
        (232.0, 64.0)
    };
    let (ew, eh) = theme::expanded_window_size(&settings.theme);
    let pre_expand_hidden = self_test_dir.is_none() && settings.placement == "taskbar";
    let (ix, iy, iw, ih, _) = compute_window_rect(
        &settings.placement,
        pre_expand_hidden,
        cw as i32,
        ch as i32,
        ew,
        eh,
        settings.taskbar_offset_x,
        settings.strip_auto_pos,
        1.0,
        settings.taskbar_display == "secondary",
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_visible(!pre_expand_hidden)
        .with_inner_size([iw, ih])
        .with_position([ix, iy]);
    if let Ok(img) = image::load_from_memory(include_bytes!("../assets/icon.png")) {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        viewport = viewport.with_icon(egui::IconData {
            rgba: rgba.into_raw(),
            width: w,
            height: h,
        });
    }

    let options = eframe::NativeOptions {
        viewport,
        // DWM already composites Windows desktop windows on VSync; disabling OpenGL SwapInterval
        // avoids unnecessary NVIDIA OpenGL VSync/driver wakeups on infrequent strip redraws.
        vsync: false,
        persist_window: false,
        ..Default::default()
    };

    eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            if let Some(z) = zoom {
                cc.egui_ctx.set_zoom_factor(z);
            }
            let app = StromWidgetApp::new(
                cc,
                settings,
                self_test_dir,
                isolated_appdata,
                demo_data,
            );
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_repaint_signature_skips_sub_unit_jitter_and_catches_visible_changes() {
        let mut settings = Settings {
            strip_cost: true,
            strip_cpu_ram: false,
            strip_net: false,
            strip_sparkline: false,
            sys_addon: true,
            high_watt_alert_w: 300.0,
            ..Default::default()
        };
        let sys_idle = SysMonView {
            cpu: 12.1,
            ram: 44.2,
            down: 120.0, // rounds to 0 KB/s
            up: 80.0,
            ..Default::default()
        };
        let mut r1 = ComputedReading::placeholder(&settings);
        r1.watts = 142.2;
        let mut r2 = r1.clone();
        r2.watts = 142.4;

        // Identical rounded watts, ct/h tenths, cents -> equal signature (skip repaint!)
        let s1 = compute_strip_sig(&r1, &sys_idle, &settings, 15.2, 125.0, 0, false, 0);
        let s2 = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0, false, 0);
        assert_eq!(s1, s2);

        // Changing watts by >= 1 W updates signature
        r2.watts = 143.1;
        let s3 = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0, false, 0);
        assert_ne!(s1, s3);

        // High-watt alert bit mirrors debounced `high_watt_alert_active` (NOT raw instantaneous watts!)
        r2.watts = 305.0;
        let s_not_yet = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0, false, 0);
        assert_eq!(s_not_yet.alert_bits & 1, 0);
        let s_alert = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0, true, 0);
        assert_eq!(s_alert.alert_bits & 1, 1);

        // Battery low-charge transition updates both battery_pct and low-battery bit (8)
        let mut r_bat = r1.clone();
        r_bat.battery.on_battery = true;
        r_bat.battery.percent = Some(45);
        let s_bat_ok = compute_strip_sig(&r_bat, &sys_idle, &settings, 15.2, 125.0, 0, false, 0);
        assert_eq!(s_bat_ok.battery_pct, 45);
        assert_eq!(s_bat_ok.alert_bits & 8, 0);
        r_bat.battery.percent = Some(18);
        let s_bat_low = compute_strip_sig(&r_bat, &sys_idle, &settings, 15.2, 125.0, 0, false, 0);
        assert_eq!(s_bat_low.battery_pct, 18);
        assert_eq!(s_bat_low.alert_bits & 8, 8);
        assert_ne!(s_bat_ok, s_bat_low);

        // Calm collapsed pacing skips 1 W / small noise within cooldown, but fires immediately on alert
        let t0 = Instant::now();
        assert!(!should_repaint_collapsed(Some((s1, t0)), s3, t0 + Duration::from_secs(3)));
        assert!(should_repaint_collapsed(Some((s_not_yet, t0)), s_alert, t0 + Duration::from_secs(3)));
        assert!(should_repaint_collapsed(Some((s1, t0)), s_bat_low, t0 + Duration::from_secs(1)));

        // With CPU/RAM & Net enabled, tiny <512 B/s noise stays 0 KB/s, while RAM or Upload change updates signature
        settings.strip_cpu_ram = true;
        settings.strip_net = true;
        let sys_noise = SysMonView {
            cpu: 12.4,
            ram: 44.1,
            down: 300.0, // still rounds to 0 KB/s
            up: 200.0,
            ..Default::default()
        };
        let a = compute_strip_sig(&r1, &sys_idle, &settings, 15.2, 125.0, 0, false, 0);
        let b = compute_strip_sig(&r1, &sys_noise, &settings, 15.2, 125.0, 0, false, 0);
        assert_eq!(a, b);
        // Module toggle change triggers immediate repaint!
        assert!(should_repaint_collapsed(Some((s1, t0)), a, t0 + Duration::from_secs(1)));

        let sys_active = SysMonView {
            cpu: 12.4,
            ram: 52.0,
            down: 16_384.0, // 16 KB/s
            up: 48_128.0,   // 47 KB/s
            ..Default::default()
        };
        let c = compute_strip_sig(&r1, &sys_active, &settings, 15.2, 125.0, 0, false, 0);
        assert_ne!(a, c);
        assert_eq!(c.sys_sig.1, 52);
        assert!(c.sys_sig.3 > 0);

        let t0 = Instant::now();
        assert!(should_repaint_collapsed(None, a, t0));
        assert!(!should_repaint_collapsed(Some((a, t0)), a, t0 + Duration::from_secs(30)));
        // Small jitter skips before cooldown, updates after cooldown
        let mut minor = a;
        minor.watts_round += 5;
        assert!(!should_repaint_collapsed(Some((a, t0)), minor, t0 + Duration::from_secs(4)));
        assert!(should_repaint_collapsed(Some((a, t0)), minor, t0 + Duration::from_secs(21)));
        // Alert transition or >= 30 W step repaints immediately
        let mut alert = a;
        alert.alert_bits |= 1;
        assert!(should_repaint_collapsed(Some((a, t0)), alert, t0 + Duration::from_secs(1)));
        let mut spike = a;
        spike.watts_round += 35;
        assert!(should_repaint_collapsed(Some((a, t0)), spike, t0 + Duration::from_secs(1)));

        // Sparkline module tracks sparkline bucket hash regardless of skin when enabled
        settings.theme = "horizon".to_string();
        settings.strip_sparkline = true;
        let cp1 = compute_strip_sig(&r1, &sys_active, &settings, 15.2, 125.0, 0, false, 111);
        let cp2 = compute_strip_sig(&r1, &sys_active, &settings, 15.2, 125.0, 0, false, 222);
        assert_ne!(cp1, cp2);
        assert_eq!(cp1.layout_id, 1);
        assert!(should_repaint_collapsed(Some((a, t0)), cp1, t0 + Duration::from_secs(1)));
        assert!(!should_repaint_collapsed(Some((cp1, t0)), cp2, t0 + Duration::from_secs(4)));
        assert!(should_repaint_collapsed(Some((cp1, t0)), cp2, t0 + Duration::from_secs(21)));

        // 3. Verify uniform KB/s rate bucket catches 3.0 -> 5.2 MB/s jump immediately!
        let mut r_net_a = sys_idle.clone();
        r_net_a.up = 3.0 * 1_048_576.0;
        let mut r_net_b = sys_idle.clone();
        r_net_b.up = 5.2 * 1_048_576.0;
        settings.strip_net = true;
        let sig_net_a = compute_strip_sig(&r1, &r_net_a, &settings, 15.2, 125.0, 0, false, 0);
        let sig_net_b = compute_strip_sig(&r1, &r_net_b, &settings, 15.2, 125.0, 0, false, 0);
        assert!(
            sig_net_b.sys_sig.3.abs_diff(sig_net_a.sys_sig.3) >= 1024,
            "3.0 -> 5.2 MB/s jump must exceed immediate repaint threshold (>= 1024 KB/s)"
        );
        assert!(should_repaint_collapsed(
            Some((sig_net_a, t0)),
            sig_net_b,
            t0 + Duration::from_secs(1)
        ));

        // Minimal mode (all optional strip modules off) ignores cost/sys/sparkline churn and stays ultra-calm
        settings.theme = "pulse".to_string();
        settings.strip_cost = false;
        settings.strip_cpu_ram = false;
        settings.strip_net = false;
        settings.strip_sparkline = false;
        let rl1 = compute_strip_sig(&r1, &sys_idle, &settings, 15.2, 125.0, 0, false, 111);
        let rl2 = compute_strip_sig(&r1, &sys_active, &settings, 42.0, 999.0, 0, false, 222);
        assert_eq!(rl1, rl2);
        assert_eq!(rl1.layout_id, 0);
    }

    #[test]
    fn high_watt_alert_debounces_three_samples_and_uses_hysteresis() {
        let mut streak = 0u8;
        let mut active = false;
        // 1st and 2nd sample above 300 W do not trip yet
        step_high_watt_alert(320.0, 300.0, &mut streak, &mut active);
        assert!(!active);
        assert_eq!(streak, 1);
        step_high_watt_alert(310.0, 300.0, &mut streak, &mut active);
        assert!(!active);
        assert_eq!(streak, 2);
        // 3rd consecutive sample trips alert
        step_high_watt_alert(305.0, 300.0, &mut streak, &mut active);
        assert!(active);
        // Dropping to 290 W (still >= 95% = 285 W) keeps alert active (hysteresis)
        step_high_watt_alert(290.0, 300.0, &mut streak, &mut active);
        assert!(active);
        // Dropping below 285 W clears alert
        step_high_watt_alert(280.0, 300.0, &mut streak, &mut active);
        assert!(!active);
        // Threshold 0 disables alert immediately
        step_high_watt_alert(400.0, 300.0, &mut streak, &mut active);
        step_high_watt_alert(400.0, 300.0, &mut streak, &mut active);
        step_high_watt_alert(400.0, 300.0, &mut streak, &mut active);
        assert!(active);
        step_high_watt_alert(400.0, 0.0, &mut streak, &mut active);
        assert!(!active);
    }

    #[test]
    fn high_watt_alert_boundary_streak_reset_and_nan_safety() {
        let mut streak = 0u8;
        let mut active = false;
        // Exact threshold equality is NOT strictly above -> streak stays 0
        step_high_watt_alert(300.0, 300.0, &mut streak, &mut active);
        assert_eq!(streak, 0);
        assert!(!active);

        // 2 high samples followed by a dip resets streak so 3rd sample alone won't trip
        step_high_watt_alert(350.0, 300.0, &mut streak, &mut active);
        step_high_watt_alert(350.0, 300.0, &mut streak, &mut active);
        assert_eq!(streak, 2);
        step_high_watt_alert(250.0, 300.0, &mut streak, &mut active);
        assert_eq!(streak, 0);
        step_high_watt_alert(350.0, 300.0, &mut streak, &mut active);
        assert!(!active);
        assert_eq!(streak, 1);

        // Trip alert, then verify exact 95% boundary (285.0 W) keeps alert active (clears only < 95%)
        step_high_watt_alert(350.0, 300.0, &mut streak, &mut active);
        step_high_watt_alert(350.0, 300.0, &mut streak, &mut active);
        assert!(active);
        step_high_watt_alert(285.0, 300.0, &mut streak, &mut active);
        assert!(active);

        // NaN clears safely
        step_high_watt_alert(f64::NAN, 300.0, &mut streak, &mut active);
        assert!(!active);
        assert_eq!(streak, 0);
    }

    #[test]
    fn all_7_skins_render_strips_flyouts_tabs_and_alert_states_in_headless_egui() {
        let dir = std::env::temp_dir().join(format!(
            "strom-widget-headless-wave2-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let settings = selftest::demo_settings();
        let mut session_mgr = SessionManager::new(dir.clone());
        selftest::seed_demo_history(&mut session_mgr, settings.price_ct);
        selftest::seed_demo_session(&mut session_mgr, settings.price_ct);
        let sessions_cache = session_mgr.list_sessions(20);
        let active_summary = Some(session_mgr.summary_of(&session_mgr.s, "Good night"));
        let mut sys_view = SysMonView::default();
        apply_demo_system_data(&mut sys_view);
        // Inject a high-throughput 999.9 MB/s process to verify zero column overflow across all 4 layouts.
        {
            let mut top = (*sys_view.top).clone();
            top.push(sensors::RamGroup {
                n: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                count: 3,
                mem: 96_000_000,
                cpu: 18.4,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
                rep_pid: 8800,
                pids: vec![8800, 8801, 8802],
            });
            sys_view.top = Arc::new(top);
            let mut procs_list = (*sys_view.processes).clone();
            procs_list.push(procs::ProcessEntry {
                pid: 8800,
                parent_pid: 1000,
                create_time: 10_300,
                name: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                exe_path: Some(r"C:\Windows\System32\robocopy.exe".into()),
                cpu: 18.4,
                mem: 96_000_000,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
            });
            sys_view.processes = Arc::new(procs_list);
        }
        let reading = selftest::demo_reading();
        let session_mgr = Arc::new(Mutex::new(session_mgr));
        let shared = Arc::new(Mutex::new(SharedSensorData {
            seq: 1,
            sessions_gen: 0,
            reading: reading.clone(),
            has_real_reading: true,
            high_watt_alert_active: false,
            sys: sys_view.clone(),
            settings_snap: settings.clone(),
            expanded: false,
            ports_wanted: false,
            probing_wanted: false,
            auto_probe_web_uis: false,
            scan_web_requested: false,
            wake_now: false,
            active_monitors: vec!["Main Display".to_string(), "Side Display".to_string()],
            last_strip_sig: None,
            ws_trim_at: None,
        }));

        let mut app = StromWidgetApp {
            price_input_buf: "35".into(),
            price_input_valid: true,
            budget_buf: "45".into(),
            high_watt_alert_buf: "300".into(),
            rest_w_buf: "35".into(),
            psu_w_buf: "750".into(),
            monitor_w_bufs: vec!["38".into(), "28".into()],
            smartplug_host_buf: String::new(),
            smartplug_poller: Arc::new(smartplug::SmartPlugPoller::new()),
            smartplug_test_state: Arc::new(Mutex::new(SmartPlugTestState::Idle)),
            smartplug_test_gen: Arc::new(AtomicU64::new(0)),
            applied_theme_id: settings.theme.clone(),
            settings,
            session_mgr,
            io_mu: Arc::new(Mutex::new(())),
            reading,
            has_real_reading: true,
            sys_view,
            detected_monitors: vec!["Main Display".into(), "Side Display".into()],
            sensor_shared: shared,
            sensor_wake: Arc::new(Condvar::new()),
            probing_allowed: Arc::new(AtomicBool::new(false)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            last_sensor_seq: 1,
            last_sessions_gen: 0,
            high_watt_alert_active: false,
            expanded: false,
            grows_up: true,
            active_tab: ActiveTab::Live,
            chart_range_s: 900,
            pinned_chart_moment: None,
            selected_energy_part: None,
            horizon_right_tab: ui::overview::HorizonRightTab::default(),
            settings_section: ui::settings::SettingsSection::default(),
            open_spike_idx: None,
            sys_filter: String::new(),
            sys_port_filter: PortFilter::All,
            proc_sort: ProcSort::Ram,
            proc_grouped: true,
            selected_proc_key: None,
            confirm_kill_tree: None,
            proc_action_feedback: None,
            selected_proc_priority: None,
            scroll_system_top: false,
            web_scan_started_at: None,
            copy_feedback: None,
            hist_period: HistPeriod::Month,
            hist_cache_key: None,
            hist_period_cache: None,
            heatmap_cache_key: None,
            heatmap_cache: None,
            sessions_shown: 20,
            net_month: true,
            export_note: None,
            last_export_dir: None,
            active_summary,
            summary_title: "Good night".into(),
            summary_fresh: true,
            summary_return_tab: ActiveTab::Live,
            frozen_chart: None,
            shutdown_armed_until: None,
            shutdown_scheduled: false,
            settings_dirty_since: None,
            claude_bar_open: false,
            claude_input: String::new(),
            claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
            claude_history: Arc::new(Mutex::new(Vec::new())),
            strip_host: None,
            flyout_hwnd: 0,
            pending_show_flyout: 0,
            fonts_loaded: true,
            monitor_detect_in_flight: Arc::new(AtomicBool::new(false)),
            last_monitor_detect: None,
            autostart_check_result: Arc::new(AtomicU8::new(0)),
            admin_status_note: None,
            last_rect_sync: None,
            initial_style_applied: true,
            strip_drag: None,
            last_applied_rect: (0, 0, 0, 0, 0),
            last_expanded_size: (596, 536),
            z_state: Arc::new(AtomicU8::new(0)),
            sessions_cache,
            self_test_dir: None,
            self_test_isolated_appdata: None,
            self_test_step: 0,
            self_test_timer: Instant::now(),
            self_test_waiting: false,
            self_test_settled_frames: 0,
            self_test_scroll: None,
            demo_data: true,
        };

        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        let all_tabs = [
            ActiveTab::Live,
            ActiveTab::Sessions,
            ActiveTab::Net,
            ActiveTab::System,
            ActiveTab::Settings,
            ActiveTab::Summary,
            ActiveTab::Spikes,
        ];

        for &skin_id in theme::THEMES {
            app.settings.theme = skin_id.to_string();
            let pal = ThemePalette::for_id(skin_id);
            theme::set_brand(theme::is_brand_theme(skin_id));
            theme::apply_visuals(&ctx, &pal);

            // 1. Collapsed strip in normal + alarm + battery states
            let (cw, ch) = app.compact_dimensions();
            for (alert, on_bat) in [(false, false), (true, false), (false, true)] {
                app.settings.high_watt_alert_w = if alert { 300.0 } else { 0.0 };
                app.high_watt_alert_active = alert;
                app.reading.watts = if alert { 342.0 } else if on_bat { 18.0 } else { 175.0 };
                app.reading.battery.present = on_bat;
                app.reading.battery.on_battery = on_bat;
                app.reading.battery.percent = on_bat.then_some(74);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(cw as f32, ch as f32),
                    )),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.render_compact_strip(ui, ctx, &pal);
                    });
                });
                assert!(!out.shapes.is_empty(), "empty strip shapes for skin '{skin_id}'");
            }

            // 2. Expanded flyout across all 7 tabs (with alarm on Live too)
            app.reading.battery.present = false;
            app.reading.battery.on_battery = false;
            app.high_watt_alert_active = false;
            app.reading.watts = 175.0;
            let (ew, eh) = app.expanded_dimensions();
            for tab in all_tabs {
                app.active_tab = tab;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(ew as f32, eh as f32),
                    )),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.render_expanded_flyout(ui, ctx, &pal);
                    });
                });
                assert!(
                    !out.shapes.is_empty(),
                    "empty flyout shapes for skin '{skin_id}' tab '{tab:?}'"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_and_cockpit_secondary_tabs_never_overflow_in_german_or_english() {
        let _locale_guard = i18n::test_locale_lock();
        let prev_en = i18n::is_en();

        let dir = std::env::temp_dir().join(format!(
            "strom-widget-headless-overflow-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let settings = selftest::demo_settings();
        let mut session_mgr = SessionManager::new(dir.clone());
        selftest::seed_demo_history(&mut session_mgr, settings.price_ct);
        selftest::seed_demo_session(&mut session_mgr, settings.price_ct);
        let sessions_cache = session_mgr.list_sessions(20);
        let mut sys_view = SysMonView::default();
        apply_demo_system_data(&mut sys_view);
        // Inject a high-throughput 999.9 MB/s process to verify zero column overflow across all 4 layouts.
        {
            let mut top = (*sys_view.top).clone();
            top.push(sensors::RamGroup {
                n: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                count: 3,
                mem: 96_000_000,
                cpu: 18.4,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
                rep_pid: 8800,
                pids: vec![8800, 8801, 8802],
            });
            sys_view.top = Arc::new(top);
            let mut procs_list = (*sys_view.processes).clone();
            procs_list.push(procs::ProcessEntry {
                pid: 8800,
                parent_pid: 1000,
                create_time: 10_300,
                name: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                exe_path: Some(r"C:\Windows\System32\robocopy.exe".into()),
                cpu: 18.4,
                mem: 96_000_000,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
            });
            sys_view.processes = Arc::new(procs_list);
        }
        let reading = selftest::demo_reading();
        let session_mgr = Arc::new(Mutex::new(session_mgr));
        let shared = Arc::new(Mutex::new(SharedSensorData {
            seq: 1,
            sessions_gen: 0,
            reading: reading.clone(),
            has_real_reading: true,
            high_watt_alert_active: false,
            sys: sys_view.clone(),
            settings_snap: settings.clone(),
            expanded: true,
            ports_wanted: false,
            probing_wanted: false,
            auto_probe_web_uis: false,
            scan_web_requested: false,
            wake_now: false,
            active_monitors: vec!["Main Display".to_string(), "Side Display".to_string()],
            last_strip_sig: None,
            ws_trim_at: None,
        }));

        let mut app = StromWidgetApp {
            price_input_buf: "35".into(),
            price_input_valid: true,
            budget_buf: "45".into(),
            high_watt_alert_buf: "0".into(),
            rest_w_buf: "35".into(),
            psu_w_buf: "750".into(),
            monitor_w_bufs: vec!["38".into(), "28".into()],
            smartplug_host_buf: String::new(),
            smartplug_poller: Arc::new(smartplug::SmartPlugPoller::new()),
            smartplug_test_state: Arc::new(Mutex::new(SmartPlugTestState::Idle)),
            smartplug_test_gen: Arc::new(AtomicU64::new(0)),
            applied_theme_id: settings.theme.clone(),
            settings,
            session_mgr,
            io_mu: Arc::new(Mutex::new(())),
            reading,
            has_real_reading: true,
            sys_view,
            detected_monitors: vec!["Main Display".into(), "Side Display".into()],
            sensor_shared: shared,
            sensor_wake: Arc::new(Condvar::new()),
            probing_allowed: Arc::new(AtomicBool::new(false)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            last_sensor_seq: 1,
            last_sessions_gen: 0,
            high_watt_alert_active: false,
            expanded: true,
            grows_up: true,
            active_tab: ActiveTab::Settings,
            chart_range_s: 900,
            pinned_chart_moment: None,
            selected_energy_part: None,
            horizon_right_tab: ui::overview::HorizonRightTab::default(),
            settings_section: ui::settings::SettingsSection::default(),
            open_spike_idx: None,
            sys_filter: String::new(),
            sys_port_filter: PortFilter::All,
            proc_sort: ProcSort::Ram,
            proc_grouped: true,
            selected_proc_key: None,
            confirm_kill_tree: None,
            proc_action_feedback: None,
            selected_proc_priority: None,
            scroll_system_top: false,
            web_scan_started_at: None,
            copy_feedback: None,
            hist_period: HistPeriod::Month,
            hist_cache_key: None,
            hist_period_cache: None,
            heatmap_cache_key: None,
            heatmap_cache: None,
            sessions_shown: 20,
            net_month: true,
            export_note: None,
            last_export_dir: None,
            active_summary: None,
            summary_title: String::new(),
            summary_fresh: false,
            summary_return_tab: ActiveTab::Live,
            frozen_chart: None,
            shutdown_armed_until: None,
            shutdown_scheduled: false,
            settings_dirty_since: None,
            claude_bar_open: false,
            claude_input: String::new(),
            claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
            claude_history: Arc::new(Mutex::new(Vec::new())),
            strip_host: None,
            flyout_hwnd: 0,
            pending_show_flyout: 0,
            fonts_loaded: true,
            monitor_detect_in_flight: Arc::new(AtomicBool::new(false)),
            last_monitor_detect: None,
            autostart_check_result: Arc::new(AtomicU8::new(0)),
            admin_status_note: None,
            last_rect_sync: None,
            initial_style_applied: true,
            strip_drag: None,
            last_applied_rect: (0, 0, 0, 0, 0),
            last_expanded_size: (596, 536),
            z_state: Arc::new(AtomicU8::new(0)),
            sessions_cache,
            self_test_dir: None,
            self_test_isolated_appdata: None,
            self_test_step: 0,
            self_test_timer: Instant::now(),
            self_test_waiting: false,
            self_test_settled_frames: 0,
            self_test_scroll: None,
            demo_data: true,
        };

        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        for en in [false, true] {
            i18n::set_en(en);
            for sys_addon in [true, false] {
                app.settings.sys_addon = sys_addon;
                for skin in ["pulse", "horizon"] {
                    app.settings.theme = skin.to_string();
                    let pal = ThemePalette::for_id(skin);
                    theme::set_brand(theme::is_brand_theme(skin));
                    theme::apply_visuals(&ctx, &pal);
                    let (ew, eh) = app.expanded_dimensions();
                    let inner_w = ew as f32 - 28.0;

                    // Verify Settings content fits strictly within expanded width without horizontal overflow
                    // (both with Smart Plug disabled and enabled with OK/error feedback).
                    for sp_enabled in [false, true] {
                        app.settings.smart_plug.enabled = sp_enabled;
                        app.settings.smart_plug.host = "192.168.1.50".into();
                        app.smartplug_host_buf = "192.168.1.50".into();
                        *app.smartplug_test_state.lock().unwrap() = if sp_enabled {
                            SmartPlugTestState::Ok(184.2)
                        } else {
                            SmartPlugTestState::Idle
                        };
                        let mut settings_max_w = 0.0_f32;
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(ew as f32, eh as f32),
                            )),
                            ..Default::default()
                        };
                        let _ = ctx.run(input, |ctx| {
                            egui::CentralPanel::default()
                                .frame(
                                    egui::Frame::none().inner_margin(Margin::symmetric(14.0, 10.0)),
                                )
                                .show(ctx, |ui| {
                                    app.render_tab_settings(ui, ctx, &pal);
                                    settings_max_w = ui.min_rect().width();
                                });
                        });
                        assert!(
                            settings_max_w <= inner_w + 4.0,
                            "Settings horizontal overflow in skin={skin} en={en} sys_addon={sys_addon} sp={sp_enabled}: used {settings_max_w:.1} pt > {inner_w:.1} pt"
                        );
                    }
                    app.settings.smart_plug.enabled = false;

                    // Verify Live tab with pinned chart moment card (with apps + legacy empty) & Smart Plug badge.
                    app.reading.wall_measured = true;
                    app.pinned_chart_moment = Some(PinnedChartMoment {
                        t: session::now_ms(),
                        w: 248.0,
                        cpu: Some(62.0),
                        gpu: Some(110.0),
                        ct_h: 8.7,
                        top: vec![
                            session::MomentApp { n: "blender".into(), c: 64.5, m: 3420 },
                            session::MomentApp { n: "chrome".into(), c: 12.1, m: 1840 },
                        ],
                    });
                    app.active_tab = ActiveTab::Live;
                    let input_pin = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(ew as f32, eh as f32),
                        )),
                        ..Default::default()
                    };
                    let out_pin = ctx.run(input_pin, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            app.render_expanded_flyout(ui, ctx, &pal);
                        });
                    });
                    assert!(!out_pin.shapes.is_empty());
                    app.pinned_chart_moment = Some(PinnedChartMoment {
                        t: session::now_ms(),
                        w: 180.0,
                        cpu: None,
                        gpu: None,
                        ct_h: 6.3,
                        top: Vec::new(),
                    });
                    let input_legacy_pin = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(ew as f32, eh as f32),
                        )),
                        ..Default::default()
                    };
                    let out_legacy_pin = ctx.run(input_legacy_pin, |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            app.render_expanded_flyout(ui, ctx, &pal);
                        });
                    });
                    assert!(!out_legacy_pin.shapes.is_empty());
                    app.pinned_chart_moment = None;
                    app.reading.wall_measured = false;

                    // Verify archived Claude context isolates archived session from live session data.
                    app.active_tab = ActiveTab::Summary;
                    app.frozen_chart = Some(FrozenChart {
                        points: vec![ChartPoint {
                            t: 1_700_000_000_000,
                            w: 210.0,
                            cpu: Some(60.0),
                            gpu: Some(80.0),
                            top: vec![session::MomentApp { n: "blender".into(), c: 70.0, m: 3200 }],
                        }],
                        from: 1_700_000_000_000,
                        to: 1_700_000_060_000,
                        spikes: Vec::new(),
                        label: "Session 10:00\u{2013}12:00".into(),
                    });
                    let arch_ctx = app.build_claude_context(None);
                    assert_eq!(arch_ctx["contextKind"], "archivedSession");
                    assert!(arch_ctx.get("now").is_none());
                    assert_eq!(arch_ctx["chartLabel"], "Session 10:00\u{2013}12:00");
                    app.frozen_chart = None;
                    app.active_tab = ActiveTab::Live;
                    let live_ctx = app.build_claude_context(None);
                    assert_eq!(live_ctx["contextKind"], "liveSession");
                    assert!(live_ctx.get("now").is_some());

                    // Verify smartplug test generation counter advances monotonically on reset.
                    let g0 = app.smartplug_test_gen.load(Ordering::Acquire);
                    let g1 = app.reset_smartplug_test_state();
                    assert_eq!(g1, g0 + 1);

                    // Verify secondary tabs (Settings + History) and strip with strip_sys toggled both ways render cleanly.
                    for tab in [ActiveTab::Live, ActiveTab::Sessions, ActiveTab::Settings] {
                        app.active_tab = tab;
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(ew as f32, eh as f32),
                            )),
                            ..Default::default()
                        };
                        let out = ctx.run(input, |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                app.render_expanded_flyout(ui, ctx, &pal);
                            });
                        });
                        assert!(!out.shapes.is_empty());
                    }

                    // Verify modular strip configurations (minimal, default, and all-on with sparkline).
                    for (cost, cpu_ram, net, sparkline) in [
                        (false, false, false, false),
                        (true, true, true, false),
                        (true, true, true, true),
                    ] {
                        app.settings.strip_cost = cost;
                        app.settings.strip_cpu_ram = cpu_ram;
                        app.settings.strip_net = net;
                        app.settings.strip_sparkline = sparkline;
                        let (cw, ch) = app.compact_dimensions();
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                Pos2::ZERO,
                                Vec2::new(cw as f32, ch as f32),
                            )),
                            ..Default::default()
                        };
                        let out = ctx.run(input, |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                app.render_compact_strip(ui, ctx, &pal);
                            });
                        });
                        assert!(!out.shapes.is_empty());
                    }
                }
            }
        }

        i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_process_manager_fits_all_four_layouts_in_de_and_en_with_expanded_drawer() {
        let _locale_guard = i18n::test_locale_lock();
        let prev_en = i18n::is_en();

        let dir = std::env::temp_dir().join(format!(
            "strom-widget-headless-proc-mgr-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let settings = selftest::demo_settings();
        let mut session_mgr = SessionManager::new(dir.clone());
        selftest::seed_demo_history(&mut session_mgr, settings.price_ct);
        selftest::seed_demo_session(&mut session_mgr, settings.price_ct);
        let sessions_cache = session_mgr.list_sessions(20);
        let mut sys_view = SysMonView::default();
        apply_demo_system_data(&mut sys_view);
        // Inject a high-throughput 999.9 MB/s process to verify zero column overflow across all 4 layouts.
        {
            let mut top = (*sys_view.top).clone();
            top.push(sensors::RamGroup {
                n: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                count: 3,
                mem: 96_000_000,
                cpu: 18.4,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
                rep_pid: 8800,
                pids: vec![8800, 8801, 8802],
            });
            sys_view.top = Arc::new(top);
            let mut procs_list = (*sys_view.processes).clone();
            procs_list.push(procs::ProcessEntry {
                pid: 8800,
                parent_pid: 1000,
                create_time: 10_300,
                name: "robocopy".into(),
                title: "Robocopy Transfer".into(),
                exe_path: Some(r"C:\Windows\System32\robocopy.exe".into()),
                cpu: 18.4,
                mem: 96_000_000,
                disk_bps: 999.9 * 1_048_576.0,
                net_bps: Some(999.9 * 1_048_576.0),
            });
            sys_view.processes = Arc::new(procs_list);
        }
        let reading = selftest::demo_reading();
        let session_mgr = Arc::new(Mutex::new(session_mgr));
        let shared = Arc::new(Mutex::new(SharedSensorData {
            seq: 1,
            sessions_gen: 0,
            reading: reading.clone(),
            has_real_reading: true,
            high_watt_alert_active: false,
            sys: sys_view.clone(),
            settings_snap: settings.clone(),
            expanded: true,
            ports_wanted: true,
            probing_wanted: true,
            auto_probe_web_uis: false,
            scan_web_requested: false,
            wake_now: false,
            active_monitors: vec!["Main Display".to_string(), "Side Display".to_string()],
            last_strip_sig: None,
            ws_trim_at: None,
        }));

        let mut app = StromWidgetApp {
            price_input_buf: "35".into(),
            price_input_valid: true,
            budget_buf: "45".into(),
            high_watt_alert_buf: "0".into(),
            rest_w_buf: "35".into(),
            psu_w_buf: "750".into(),
            monitor_w_bufs: vec!["38".into(), "28".into()],
            smartplug_host_buf: String::new(),
            smartplug_poller: Arc::new(smartplug::SmartPlugPoller::new()),
            smartplug_test_state: Arc::new(Mutex::new(SmartPlugTestState::Idle)),
            smartplug_test_gen: Arc::new(AtomicU64::new(0)),
            applied_theme_id: settings.theme.clone(),
            settings,
            session_mgr,
            io_mu: Arc::new(Mutex::new(())),
            reading,
            has_real_reading: true,
            sys_view,
            detected_monitors: vec!["Main Display".into(), "Side Display".into()],
            sensor_shared: shared,
            sensor_wake: Arc::new(Condvar::new()),
            probing_allowed: Arc::new(AtomicBool::new(false)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            last_sensor_seq: 1,
            last_sessions_gen: 0,
            high_watt_alert_active: false,
            expanded: true,
            grows_up: true,
            active_tab: ActiveTab::System,
            chart_range_s: 900,
            pinned_chart_moment: None,
            selected_energy_part: None,
            horizon_right_tab: ui::overview::HorizonRightTab::default(),
            settings_section: ui::settings::SettingsSection::default(),
            open_spike_idx: None,
            sys_filter: String::new(),
            sys_port_filter: PortFilter::All,
            proc_sort: ProcSort::Disk,
            proc_grouped: true,
            selected_proc_key: None,
            confirm_kill_tree: None,
            proc_action_feedback: Some(("Priority set: Normal".into(), false, Instant::now())),
            selected_proc_priority: Some((4388, procs::ProcPriority::Normal)),
            scroll_system_top: false,
            web_scan_started_at: None,
            copy_feedback: None,
            hist_period: HistPeriod::Month,
            hist_cache_key: None,
            hist_period_cache: None,
            heatmap_cache_key: None,
            heatmap_cache: None,
            sessions_shown: 20,
            net_month: true,
            export_note: None,
            last_export_dir: None,
            active_summary: None,
            summary_title: String::new(),
            summary_fresh: false,
            summary_return_tab: ActiveTab::Live,
            frozen_chart: None,
            shutdown_armed_until: None,
            shutdown_scheduled: false,
            settings_dirty_since: None,
            claude_bar_open: false,
            claude_input: String::new(),
            claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
            claude_history: Arc::new(Mutex::new(Vec::new())),
            strip_host: None,
            flyout_hwnd: 0,
            pending_show_flyout: 0,
            fonts_loaded: true,
            monitor_detect_in_flight: Arc::new(AtomicBool::new(false)),
            last_monitor_detect: None,
            autostart_check_result: Arc::new(AtomicU8::new(0)),
            admin_status_note: None,
            last_rect_sync: None,
            initial_style_applied: true,
            strip_drag: None,
            last_applied_rect: (0, 0, 0, 0, 0),
            last_expanded_size: (596, 536),
            z_state: Arc::new(AtomicU8::new(0)),
            sessions_cache,
            self_test_dir: None,
            self_test_isolated_appdata: None,
            self_test_step: 0,
            self_test_timer: Instant::now(),
            self_test_waiting: false,
            self_test_settled_frames: 0,
            self_test_scroll: None,
            demo_data: true,
        };

        let ctx = egui::Context::default();
        StromWidgetApp::configure_fonts(&ctx);
        for en in [false, true] {
            i18n::set_en(en);
            for skin in ["pulse", "horizon", "label"] {
                app.settings.theme = skin.to_string();
                let pal = ThemePalette::for_id(skin);
                theme::set_brand(theme::is_brand_theme(skin));
                theme::apply_visuals(&ctx, &pal);
                let (ew, eh) = app.expanded_dimensions();
                let inner_w = ew as f32 - 28.0;

                for (grouped, sort, sel_key, armed) in [
                    (
                        true,
                        ProcSort::Disk,
                        Some((true, "code".to_string(), 0u32)),
                        true,
                    ),
                    (
                        true,
                        ProcSort::Disk,
                        Some((true, "robocopy".to_string(), 0u32)),
                        true,
                    ),
                    (
                        false,
                        ProcSort::Disk,
                        Some((false, "node".to_string(), 4120u32)),
                        false,
                    ),
                    (
                        false,
                        ProcSort::Cpu,
                        Some((false, "dwm".to_string(), 620u32)),
                        false,
                    ),
                    (
                        true,
                        ProcSort::Name,
                        Some((true, "chrome".to_string(), 0u32)),
                        false,
                    ),
                ] {
                    app.proc_grouped = grouped;
                    app.proc_sort = sort;
                    app.confirm_kill_tree = if armed {
                        sel_key
                            .clone()
                            .map(|k| (k, Instant::now() + Duration::from_secs(4)))
                    } else {
                        None
                    };
                    app.selected_proc_key = sel_key;

                    let mut max_w = 0.0_f32;
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            Vec2::new(ew as f32, eh as f32),
                        )),
                        ..Default::default()
                    };
                    let out = ctx.run(input, |ctx| {
                        egui::CentralPanel::default()
                            .frame(
                                egui::Frame::none().inner_margin(Margin::symmetric(14.0, 10.0)),
                            )
                            .show(ctx, |ui| {
                                app.render_tab_system(ui, ctx, &pal);
                                max_w = ui.min_rect().width();
                            });
                    });
                    assert!(
                        !out.shapes.is_empty(),
                        "empty System shapes for skin={skin} en={en} grouped={grouped} sort={sort:?}"
                    );
                    assert!(
                        max_w <= inner_w + 4.0,
                        "System process manager horizontal overflow in skin={skin} en={en} grouped={grouped} sort={sort:?}: used {max_w:.1} pt > {inner_w:.1} pt"
                    );
                }

                // Verify `scroll_system_top` flag is cleanly consumed when rendering System flyout.
                app.scroll_system_top = true;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        Vec2::new(ew as f32, eh as f32),
                    )),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.render_expanded_flyout(ui, ctx, &pal);
                    });
                });
                assert!(
                    !app.scroll_system_top,
                    "scroll_system_top should be consumed on skin={skin}"
                );
            }
        }

        i18n::set_en(prev_en);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn has_mcp_flag_handles_value_taking_flags_and_invalid_utf16_os_args() {
        use std::os::windows::ffi::OsStringExt;

        assert!(has_mcp_flag(["strom-widget.exe", "--mcp"]));
        assert!(!has_mcp_flag(["--mcp"]));
        assert!(!has_mcp_flag([
            "strom-widget.exe",
            "--self-test-screenshots",
            "--mcp"
        ]));
        assert!(!has_mcp_flag(["strom-widget.exe", "--zoom", "--mcp"]));
        assert!(has_mcp_flag([
            "strom-widget.exe",
            "--zoom",
            "2",
            "--mcp"
        ]));

        // Unpaired UTF-16 surrogate before `--mcp` must not panic and must still match `--mcp`.
        let bad_utf16 = OsString::from_wide(&[0xD800u16]);
        let os_args = vec![
            OsString::from("strom-widget.exe"),
            bad_utf16,
            OsString::from("--mcp"),
        ];
        assert!(has_mcp_flag(os_args));
    }

    #[test]
    fn lazy_font_load_after_semibold_alias_does_not_panic_on_frame_1() {
        let ctx = egui::Context::default();
        StromWidgetApp::register_semibold_alias(&ctx);
        let pal = ThemePalette::for_id("pulse");
        theme::set_brand(true);
        theme::apply_visuals(&ctx, &pal);

        // Frame 1: `configure_fonts` is called inside `ctx.run`, which egui 0.29.1 only applies
        // on the next pass; rendering `draw_class_arrow` & `kpi` immediately must not panic.
        let mut fonts_called = false;
        for frame in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                if !fonts_called {
                    StromWidgetApp::configure_fonts(ctx);
                    fonts_called = true;
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    theme::draw_class_arrow(
                        ui.painter(),
                        egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(40.0, 18.0)),
                        5.0,
                        theme::class_bg_color("A"),
                        "A",
                        &pal,
                        theme::TYPE_XS,
                    );
                    theme::kpi(ui, &pal, "Heute", "1,42 \u{20ac}", "5,1 kWh", None);
                });
            });
            assert!(!out.shapes.is_empty(), "frame {frame} should emit shapes");
        }
    }

    #[test]
    fn sync_sensor_flags_keeps_live_oauth_safe_and_collapsed_idle() {
        let (mut app, dir) = ui::flyout::make_test_app("oauth-flags");
        app.settings.sys_addon = true;
        app.settings.auto_probe_web_uis = true;

        // 1. Collapsed: neither passive port scans nor active HTTP probing allowed.
        app.expanded = false;
        app.active_tab = ActiveTab::System;
        app.sync_sensor_flags(false);
        assert!(!app.probing_allowed.load(Ordering::Acquire));
        {
            let g = app.sensor_shared.lock().unwrap();
            assert!(!g.ports_wanted);
            assert!(!g.probing_wanted);
            assert!(!g.auto_probe_web_uis);
        }

        // 2. Expanded on Live: passive ports_wanted == true, probing_allowed == false!
        app.expanded = true;
        app.active_tab = ActiveTab::Live;
        app.sync_sensor_flags(false);
        assert!(!app.probing_allowed.load(Ordering::Acquire));
        {
            let g = app.sensor_shared.lock().unwrap();
            assert!(g.ports_wanted);
            assert!(!g.probing_wanted);
            assert!(!g.auto_probe_web_uis);
            assert!(g.wake_now, "expand onto Live must trigger immediate Tick-0 wake");
        }

        // 3. Expanded on System: both passive ports and active probing allowed (opt-in auto_probe active).
        app.active_tab = ActiveTab::System;
        app.sync_sensor_flags(false);
        assert!(app.probing_allowed.load(Ordering::Acquire));
        {
            let g = app.sensor_shared.lock().unwrap();
            assert!(g.ports_wanted);
            assert!(g.probing_wanted);
            assert!(g.auto_probe_web_uis);
        }

        // 4. Disabling sys_addon stops passive ports even on Live.
        app.settings.sys_addon = false;
        app.active_tab = ActiveTab::Live;
        app.sync_sensor_flags(false);
        assert!(!app.probing_allowed.load(Ordering::Acquire));
        assert!(!app.sensor_shared.lock().unwrap().ports_wanted);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn esc_and_backspace_drilldown_cascade_unwinds_in_exact_order() {
        let (mut app, dir) = ui::flyout::make_test_app("esc-cascade");
        app.settings.theme = "horizon".to_string();
        app.expanded = true;
        app.active_tab = ActiveTab::System;
        app.summary_return_tab = ActiveTab::Sessions;
        app.selected_energy_part = Some(ui::overview::EnergyPart::Gpu);
        app.pinned_chart_moment = Some(PinnedChartMoment {
            t: 1_700_000_000_000,
            w: 220.0,
            cpu: Some(50.0),
            gpu: Some(120.0),
            ct_h: 7.7,
            top: Vec::new(),
        });
        app.confirm_kill_tree = Some(((false, "node".into(), 1234), Instant::now()));
        app.claude_bar_open = true;
        *app.claude_status.lock().unwrap() = ClaudeStatus::Done {
            label: "Test".into(),
            answer: "Answer".into(),
        };

        let ctx = egui::Context::default();
        let press = |app: &mut StromWidgetApp, ctx: &egui::Context, key: Key| {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.handle_keyboard_shortcuts(ctx);
            });
        };

        // 1. Esc clears Claude answer first.
        press(&mut app, &ctx, Key::Escape);
        assert!(matches!(*app.claude_status.lock().unwrap(), ClaudeStatus::Idle));
        assert!(app.claude_bar_open);

        // 2. Esc closes Claude bar.
        press(&mut app, &ctx, Key::Escape);
        assert!(!app.claude_bar_open);
        assert!(app.pinned_chart_moment.is_some());
        assert!(app.selected_energy_part.is_some());

        // 3. Esc clears pinned_chart_moment and selected_energy_part.
        press(&mut app, &ctx, Key::Escape);
        assert!(app.pinned_chart_moment.is_none());
        assert!(app.selected_energy_part.is_none());
        assert!(app.confirm_kill_tree.is_some());

        // 4. Esc clears confirm_kill_tree.
        press(&mut app, &ctx, Key::Escape);
        assert!(app.confirm_kill_tree.is_none());
        assert_eq!(app.active_tab, ActiveTab::System);

        // 5. Esc returns from drill-down tab to Live on Pulse/Horizon.
        press(&mut app, &ctx, Key::Escape);
        assert_eq!(app.active_tab, ActiveTab::Live);
        assert!(app.expanded);

        // 6. Esc on Summary returns to summary_return_tab, then Live, then collapses.
        app.active_tab = ActiveTab::Summary;
        press(&mut app, &ctx, Key::Escape);
        assert_eq!(app.active_tab, ActiveTab::Sessions);
        assert!(app.expanded);

        // 7. Backspace returns directly from non-Live tab to Live.
        press(&mut app, &ctx, Key::Backspace);
        assert_eq!(app.active_tab, ActiveTab::Live);
        assert!(app.expanded);

        // 8. Final Esc on Live collapses the flyout.
        press(&mut app, &ctx, Key::Escape);
        assert!(!app.expanded);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
