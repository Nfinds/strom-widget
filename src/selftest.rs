//! Hardened screenshot self-test (`--self-test-screenshots <dir>`) and deterministic demo data
//! (`--demo-data`).
//!
//! Guarantees:
//! - Auto-isolates `%APPDATA%` to a temporary directory (never reads or mutates real user data).
//! - Freezes demo readings/history/system data completely (zero live hardware leakage).
//! - Enforces a 60-second watchdog timeout so headless/CI runs can never hang indefinitely.
//! - Validates every saved PNG on disk (exists, > 2 KB, non-zero expected dimensions, non-solid).

use crate::claude::ClaudeStatus;
use crate::power::{
    BatteryInfo, ComputedReading, CpuSource, GpuSource, MonitorConfig, PartReading, PartsBreakdown,
    Settings, TopProcSample,
};
use crate::{sensors, theme, ActiveTab, ChartPoint, FrozenChart, StromWidgetApp};
use chrono::{Duration as Days, Local, TimeZone};
use eframe::egui::{self, ViewportCommand};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Hard wall-clock deadline for an entire `--self-test-screenshots` run.
const WATCHDOG_TIMEOUT: Duration = Duration::from_secs(60);
/// Per-shot wait timeout before retrying/failing if the screenshot event never arrives.
const SHOT_WAIT_TIMEOUT: Duration = Duration::from_secs(12);
/// Minimum file size (bytes) for a valid rendered UI screenshot.
const MIN_PNG_BYTES: u64 = 2048;

/// Shot matrix: `(filename_stem, min_width_px, min_height_px)`.
const SHOTS: [(&str, u32, u32); 9] = [
    ("compact-strip", 120, 32),
    ("expanded-live", 300, 400),
    ("history", 300, 400),
    ("network", 300, 400),
    ("system-ports", 300, 400),
    ("settings", 300, 400),
    ("brand-light-live", 300, 400),
    ("summary", 300, 400),
    ("claude-open", 300, 400),
];

/// Creates a clean, unique temporary directory to isolate `%APPDATA%` during `--self-test-screenshots`.
pub(crate) fn create_isolated_appdata_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "strom-widget-selftest-appdata-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Best-effort cleanup of the isolated temporary `%APPDATA%` directory on self-test exit.
pub(crate) fn cleanup_isolated_appdata(dir: &Option<PathBuf>) {
    if let Some(ref p) = dir {
        let _ = fs::remove_dir_all(p);
    }
}

/// Spawns a dedicated watchdog thread that aborts the self-test with exit code 2 if it exceeds
/// `WATCHDOG_TIMEOUT` (prevents headless/CI hangs even if the GUI event loop stalls).
pub(crate) fn spawn_watchdog(isolated_appdata: Option<PathBuf>) {
    let _ = std::thread::Builder::new()
        .name("selftest-watchdog".into())
        .spawn(move || {
            std::thread::sleep(WATCHDOG_TIMEOUT);
            cleanup_isolated_appdata(&isolated_appdata);
            eprintln!(
                "strom-widget self-test watchdog timeout after {} s",
                WATCHDOG_TIMEOUT.as_secs()
            );
            std::process::exit(2);
        });
}

/// Deterministic settings used under `--demo-data` so visual captures are identical across hosts.
pub(crate) fn demo_settings() -> Settings {
    Settings {
        price_ct: 35.0,
        mode: "measured".to_string(),
        rest_w: 35.0,
        psu_w: 750.0,
        psu_rating: "gold".to_string(),
        monitors: vec![
            MonitorConfig {
                name: "Main Display".to_string(),
                w: 38.0,
            },
            MonitorConfig {
                name: "Side Display".to_string(),
                w: 28.0,
            },
        ],
        monitors_off_after_idle: true,
        cpu_idle_w: 30.0,
        cpu_max_w: 120.0,
        gpu_idle_w: 30.0,
        gpu_max_w: 250.0,
        pinned: true,
        placement: "taskbar".to_string(),
        autostart: false,
        opacity: 100,
        theme: "instrument".to_string(),
        sys_addon: true,
        strip_sys: true,
        monthly_budget: 45.0,
        size: "xs".to_string(),
        lang: "en".to_string(),
        currency: "EUR".to_string(),
        taskbar_offset_x: 0,
        taskbar_display: "primary".to_string(),
        auto_probe_web_uis: false,
        high_watt_alert_w: 0.0,
        ..Default::default()
    }
}

/// Frozen, realistic reading for `--demo-data` (never overwritten by live host sensors).
pub(crate) fn demo_reading() -> ComputedReading {
    ComputedReading {
        watts: 175.0,
        measured_w: 175.0,
        estimated_w: 168.0,
        parts: PartsBreakdown {
            cpu: PartReading {
                w: 34.0,
                src: "gem.".to_string(),
            },
            gpu: PartReading {
                w: 26.0,
                src: "gem.".to_string(),
            },
            rest: PartReading {
                w: 35.0,
                src: "gesch.".to_string(),
            },
            psu: PartReading {
                w: 14.0,
                src: "gesch.".to_string(),
            },
            mon: PartReading {
                w: 66.0,
                src: "gesch.".to_string(),
            },
        },
        eff: 0.87,
        util: 18.0,
        gpu_util: Some(12.0),
        gpu_temp: Some(41.0),
        rapl: true,
        nv: true,
        cpu_source: CpuSource::RaplPackage,
        gpu_source: GpuSource::Nvml,
        battery: BatteryInfo::default(),
        monitor_factor: 1.0,
        active_monitor_count: Some(2),
        top: vec![
            TopProcSample {
                n: "code".to_string(),
                c: 6.2,
            },
            TopProcSample {
                n: "chrome".to_string(),
                c: 4.5,
            },
        ],
        fg: Some("VS Code".to_string()),
    }
}

/// Validates a saved screenshot PNG on disk:
/// - File exists and is strictly larger than 2 KB (`MIN_PNG_BYTES`).
/// - Decodes cleanly as a valid PNG with `width >= min_w` and `height >= min_h`.
/// - Not blank or single solid color (>= 8 distinct non-transparent RGB colors).
pub(crate) fn validate_saved_png(
    path: &Path,
    min_w: u32,
    min_h: u32,
) -> Result<(u32, u32, u64), String> {
    let meta = fs::metadata(path).map_err(|e| format!("missing file: {e}"))?;
    let size = meta.len();
    if size <= MIN_PNG_BYTES {
        return Err(format!(
            "file too small ({size} bytes <= {MIN_PNG_BYTES} bytes)"
        ));
    }
    let dyn_img = image::open(path).map_err(|e| format!("invalid PNG: {e}"))?;
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w < min_w || h < min_h {
        return Err(format!(
            "dimensions {w}x{h} below minimum {min_w}x{min_h}"
        ));
    }

    let mut distinct_rgb: HashSet<(u8, u8, u8)> = HashSet::with_capacity(16);
    let mut visible_pixels = 0usize;
    for px in rgba.pixels() {
        if px[3] > 0 {
            visible_pixels += 1;
            distinct_rgb.insert((px[0], px[1], px[2]));
            if distinct_rgb.len() >= 8 {
                break;
            }
        }
    }
    if visible_pixels == 0 {
        return Err("image is completely transparent".to_string());
    }
    if distinct_rgb.len() < 8 {
        return Err(format!(
            "image appears solid/blank (only {} distinct RGB color(s))",
            distinct_rgb.len()
        ));
    }
    Ok((w, h, size))
}

impl StromWidgetApp {
    pub(crate) fn handle_self_test(&mut self, ctx: &egui::Context) {
        let Some(out_dir) = self.self_test_dir.clone() else {
            return;
        };

        let mut captured_img: Option<Arc<egui::ColorImage>> = None;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Screenshot { image, .. } = ev {
                    captured_img = Some(Arc::clone(image));
                }
            }
        });

        if let Some(img) = captured_img {
            let step = self.self_test_step as usize;
            let (name, min_w, min_h) = SHOTS.get(step).copied().unwrap_or(("extra", 64, 32));
            let _ = fs::create_dir_all(&out_dir);
            let full_path = Path::new(&out_dir).join(format!("{}.png", name));
            let raw_rgba: Vec<u8> = img
                .pixels
                .iter()
                .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                .collect();
            if let Err(e) = image::save_buffer(
                &full_path,
                &raw_rgba,
                img.width() as u32,
                img.height() as u32,
                image::ColorType::Rgba8,
            ) {
                eprintln!("Self-test failed saving {}: {}", full_path.display(), e);
                cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                std::process::exit(1);
            }

            if let Err(reason) = validate_saved_png(&full_path, min_w, min_h) {
                eprintln!(
                    "Self-test PNG validation failed for {}.png: {}",
                    name, reason
                );
                cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                std::process::exit(1);
            }

            self.self_test_step += 1;
            self.self_test_timer = Instant::now();
            self.self_test_waiting = false;
            self.self_test_scroll = None;

            match self.self_test_step {
                1 => {
                    self.switch_tab(ActiveTab::Live);
                    self.toggle_expand(ctx, Some(true));
                }
                2 => self.switch_tab(ActiveTab::Sessions),
                3 => self.switch_tab(ActiveTab::Net),
                4 => self.switch_tab(ActiveTab::System),
                5 => self.switch_tab(ActiveTab::Settings),
                6 => {
                    self.settings.theme = "instrument_light".to_string();
                    let light_pal = theme::ThemePalette::for_id("instrument_light");
                    theme::set_brand(true);
                    theme::apply_visuals(ctx, &light_pal);
                    self.applied_theme_id = "instrument_light".to_string();
                    self.switch_tab(ActiveTab::Live);
                }
                7 => {
                    self.settings.theme = "instrument".to_string();
                    let dark_pal = theme::ThemePalette::for_id("instrument");
                    theme::set_brand(true);
                    theme::apply_visuals(ctx, &dark_pal);
                    self.applied_theme_id = "instrument".to_string();
                    self.open_selftest_summary_receipt();
                }
                8 => {
                    self.switch_tab(ActiveTab::Live);
                    self.claude_bar_open = true;
                    let mut st = self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
                    *st = ClaudeStatus::Done {
                        label: crate::i18n::t("Zusammenfassung", "Summary").to_string(),
                        answer: crate::i18n::t(
                            "Diese Session liegt bei 155 W im Schnitt (0,07 \u{20ac} in 1:12 h). Einziger Spike war Blender mit 214 W (+0,7 ct).",
                            "This session averages 155 W (0.07 \u{20ac} over 1:12 h). The only spike was Blender at 214 W (+0.7 ct).",
                        )
                        .to_string(),
                    };
                }
                _ => {}
            }
            ctx.request_repaint();
        }

        if self.self_test_step as usize >= SHOTS.len() {
            cleanup_isolated_appdata(&self.self_test_isolated_appdata);
            std::process::exit(0);
        }

        // Wait briefly for layout/resize to settle before triggering capture.
        let wait_ms = if self.demo_data {
            match self.self_test_step {
                0 | 1 => 650,
                _ => 350,
            }
        } else if self.self_test_step == 0 {
            2600
        } else {
            800
        };

        if !self.self_test_waiting
            && self.self_test_timer.elapsed() >= Duration::from_millis(wait_ms)
        {
            self.self_test_waiting = true;
            self.self_test_timer = Instant::now();
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
            ctx.request_repaint();
            return;
        }

        if self.self_test_waiting && self.self_test_timer.elapsed() >= SHOT_WAIT_TIMEOUT {
            let name = SHOTS
                .get(self.self_test_step as usize)
                .map(|s| s.0)
                .unwrap_or("unknown");
            eprintln!(
                "Self-test timed out waiting for screenshot event on {}.png",
                name
            );
            cleanup_isolated_appdata(&self.self_test_isolated_appdata);
            std::process::exit(2);
        }

        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn open_selftest_summary_receipt(&mut self) {
        let (sum, pts, spikes) = {
            let mgr = self.session_mgr.lock().unwrap_or_else(|e| e.into_inner());
            let sum = mgr.summary_of(&mgr.s, crate::i18n::t("Gute Nacht", "Good night"));
            let pts: Vec<ChartPoint> = mgr
                .s
                .minutes
                .iter()
                .map(|m| ChartPoint {
                    t: m.t + 30_000,
                    w: m.avg_w(),
                    cpu: Some(m.cpu),
                    gpu: Some(m.gpu),
                })
                .collect();
            (sum, pts, mgr.s.spikes.clone())
        };
        self.frozen_chart = Some(FrozenChart {
            points: pts,
            from: sum.start,
            to: sum.end,
            spikes,
            label: format!(
                "Session {}\u{2013}{}",
                crate::format::fmt_clock(sum.start),
                crate::format::fmt_clock(sum.end)
            ),
        });
        self.summary_title = crate::i18n::t("Session beendet", "Session ended").to_string();
        self.summary_fresh = true;
        self.summary_return_tab = ActiveTab::Live;
        self.active_summary = Some(sum);
        self.active_tab = ActiveTab::Summary;
        self.sync_sensor_flags(false);
    }
}

/// Example system data for screenshots that must not show the real machine's ports and programs.
pub(crate) fn apply_demo_system_data(v: &mut sensors::SysMonView) {
    use sensors::{ListeningPortEntry, RamGroup, WebServiceInfo};
    v.cpu = 18.0;
    v.ram = 48.0;
    v.down = 1_450_000.0;
    v.up = 122_880.0;
    v.net_if = "Ethernet".to_string();

    let web = [
        (3000u16, 4120u32, "node", "Next.js App", "http://localhost:3000/", "127.0.0.1"),
        (5173, 4388, "node", "Vite + React", "http://localhost:5173/", "[::1]"),
        (8000, 5210, "python", "Docs Preview", "http://localhost:8000/", "127.0.0.1"),
    ];
    v.web = Arc::new(
        web.iter()
            .map(|&(port, pid, name, title, url, _addr)| WebServiceInfo {
                port,
                pid,
                name: name.to_string(),
                title: title.to_string(),
                url: url.to_string(),
                lan: false,
            })
            .collect(),
    );
    let mut ports: Vec<ListeningPortEntry> = web
        .iter()
        .map(|&(port, pid, name, title, url, addr)| ListeningPortEntry {
            port,
            pid,
            name: name.to_string(),
            addr: addr.to_string(),
            is_web: true,
            web_title: Some(title.to_string()),
            web_url: Some(url.to_string()),
        })
        .collect();
    for (port, pid, name, addr) in [
        (5432u16, 3016u32, "postgres", "127.0.0.1"),
        (6379, 2984, "redis-server", "127.0.0.1"),
        (27017, 3340, "mongod", "[::1]"),
    ] {
        ports.push(ListeningPortEntry {
            port,
            pid,
            name: name.to_string(),
            addr: addr.to_string(),
            is_web: false,
            web_title: None,
            web_url: None,
        });
    }
    ports.sort_by_key(|p| p.port);
    v.all_ports = Arc::new(ports);
    v.top = Arc::new(
        [
            ("chrome", "Google Chrome", 24usize, 2_254_000_000u64, 6.5f64),
            ("code", "VS Code", 9, 1_380_000_000, 3.1),
            ("discord", "Discord", 6, 640_000_000, 0.8),
            ("steam", "Steam", 5, 455_000_000, 0.4),
        ]
        .iter()
        .map(|&(n, title, count, mem, cpu)| RamGroup {
            n: n.to_string(),
            title: title.to_string(),
            count,
            mem,
            cpu,
        })
        .collect(),
    );
}

/// Seeds deterministic 28-day history, network volume, and archived sessions into the isolated
/// self-test directory so History, Heatmap, Budget, and Network charts look realistic.
pub(crate) fn seed_demo_history(mgr: &mut crate::session::SessionManager, price_ct: f64) {
    let today = crate::daybook::today();
    for offset in (0..28i64).rev() {
        let day = today - Days::days(offset);
        let pattern = ((28 - offset) % 7) as f64;
        let base_w = 148.0 + pattern * 14.0;
        let hours_active: &[u32] = if offset % 7 == 0 {
            &[10, 11, 13, 14, 15, 19, 20, 21]
        } else {
            &[9, 10, 11, 12, 14, 15, 16, 19, 20]
        };
        for &h in hours_active {
            if let Some(dt) = Local
                .with_ymd_and_hms(day.year(), day.month(), day.day(), h, 15, 0)
                .single()
            {
                let ts = dt.timestamp_millis().max(0) as u64;
                let hour_w = base_w + if h >= 19 { 35.0 } else { 0.0 };
                let rx_rate = if offset == 2 && h == 20 {
                    // Realistic peak download burst above live demo rate (1.4 MB/s).
                    2_520_000.0
                } else {
                    320_000.0 + ((offset as f64) * 55_000.0 % 480_000.0)
                };
                let tx_rate = 42_000.0 + ((h as f64) * 3_500.0);
                mgr.days.add(ts, 3600.0, hour_w, price_ct, rx_rate, tx_rate);
            }
        }
    }
    mgr.days.flush();

    // Seed two archived completed sessions into the isolated session index.
    let now = crate::session::now_ms();
    for (idx, (ago_h, dur_min, avg_w, reason)) in [
        (26u64, 195u64, 168.0f64, "Good night"),
        (50u64, 142u64, 192.0f64, "Sleep"),
    ]
    .iter()
    .enumerate()
    {
        let end = now.saturating_sub(ago_h * 3_600_000);
        let start = end.saturating_sub(dur_min * 60_000);
        mgr.s.id = format!("2026-12-10T1{}-00-00-000Z", idx);
        mgr.s.start = start;
        mgr.s.last = end;
        let wh = avg_w * (*dur_min as f64 / 60.0);
        mgr.s.wh = wh;
        mgr.s.cost = wh / 1000.0 * price_ct;
        mgr.s.wh_measured = wh * 0.72;
        mgr.s.wh_estimated = wh * 0.28;
        mgr.s.peak = crate::session::PeakRecord {
            w: avg_w + 82.0,
            t: start + 1_200_000,
        };
        mgr.s.minutes.clear();
        mgr.s.spikes.clear();
        let _ = mgr.finalize(reason);
    }
    mgr.reset();
}

/// A running example session for the screenshots: 72 minutes of a calm base load with one
/// render spike, so the Now tab shows a filled chart, session totals and a spike instead of
/// a session that has just started. Only used with `--self-test-screenshots --demo-data`.
pub(crate) fn seed_demo_session(mgr: &mut crate::session::SessionManager, price_ct: f64) {
    use crate::session::{now_ms, LiveSample, MinuteBucket, PeakRecord, Spike};

    let now = now_ms();
    let minutes: u64 = 72;
    let start = now - minutes * 60_000;
    let spike_at = now - 29 * 60_000;
    // Watts at time `t`: a gently moving base load plus the spike, 2 minutes long.
    let watts = |t: u64| -> f64 {
        let m = (now - t) as f64 / 60_000.0;
        let base = 152.0 + 9.0 * (m / 7.0).sin() + 4.0 * (m * 1.7).sin();
        if (27.5..29.5).contains(&m) {
            base + 60.0
        } else {
            base
        }
    };
    let in_spike = |t: u64| (spike_at - 30_000..spike_at + 90_000).contains(&t);

    let buckets: Vec<MinuteBucket> = (0..minutes)
        .map(|i| {
            let t = start + i * 60_000;
            let w = watts(t + 30_000);
            MinuteBucket {
                t,
                sum: 0.0,
                avg: Some(w.round()),
                max: (w + 6.0).round(),
                cpu: if in_spike(t + 30_000) { 82.0 } else { 28.0 },
                gpu: 12.0,
                n: 1,
            }
        })
        .collect();
    let wh: f64 = buckets.iter().map(|b| b.avg_w() / 60.0).sum();

    let spike = Spike {
        start: spike_at - 60_000,
        end: spike_at + 60_000,
        base: 153.0,
        peak: 214.0,
        peak_t: spike_at,
        sum: 0.0,
        n: 0,
        extra_wh: 2.0,
        extra_ct: 0.7,
        seen: true,
        cpu_rise: 54.0,
        gpu_rise: 4.0,
        procs: vec![TopProcSample {
            n: "blender".to_string(),
            c: 78.0,
        }],
        fg: Some("Blender".to_string()),
        base_cpu: 28.0,
        base_gpu: 12.0,
    };

    mgr.live = (0..1800u64)
        .map(|i| {
            let t = now - (1800 - i) * 2_000;
            let wobble = ((i as f64) * 0.9).sin() * 3.0;
            LiveSample {
                t,
                w: watts(t) + wobble,
                cpu: if in_spike(t) { 82.0 } else { 28.0 + wobble },
                gpu: 12.0,
                rx: 1_100_000.0 + 350_000.0 * ((i as f64) / 45.0).sin(),
                tx: 84_000.0 + 20_000.0 * ((i as f64) / 30.0).cos(),
            }
        })
        .collect();

    mgr.total_stats = crate::session::MetricStats::default();
    mgr.cpu_stats = crate::session::MetricStats::default();
    mgr.gpu_stats = crate::session::MetricStats::default();
    for sample in &mgr.live {
        mgr.total_stats.record(sample.w);
        mgr.cpu_stats.record(sample.cpu);
        mgr.gpu_stats.record(sample.gpu);
    }

    let s = &mut mgr.s;
    s.start = start;
    s.last = now;
    s.wh = wh;
    s.cost = wh / 1000.0 * price_ct;
    s.wh_measured = wh * 0.68;
    s.wh_estimated = wh * 0.32;
    s.min_w = mgr.total_stats.min;
    s.peak = PeakRecord {
        w: 214.0,
        t: spike_at,
    };
    s.minutes = buckets;
    s.spikes = vec![spike];
    s.top_procs.clear();
    s.top_procs.insert("code".to_string(), 145_000.0);
    s.top_procs.insert("chrome".to_string(), 96_000.0);
    s.top_procs.insert("blender".to_string(), 54_000.0);
}

use chrono::Datelike;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_saved_png_accepts_rich_image_and_rejects_solid_or_tiny() {
        let dir = std::env::temp_dir().join(format!("sw-selftest-png-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);

        // 1. Solid-color PNG (even large dimensions) must be rejected.
        let solid_path = dir.join("solid.png");
        let solid_rgba = vec![0x14u8; 400 * 400 * 4];
        image::save_buffer(&solid_path, &solid_rgba, 400, 400, image::ColorType::Rgba8).unwrap();
        let err = validate_saved_png(&solid_path, 300, 300).unwrap_err();
        assert!(
            err.contains("solid") || err.contains("too small"),
            "unexpected solid error: {err}"
        );

        // 2. Tiny / under-dimensioned PNG must be rejected.
        let small_path = dir.join("small.png");
        let mut small_rgba = Vec::with_capacity(40 * 40 * 4);
        for y in 0..40u8 {
            for x in 0..40u8 {
                small_rgba.extend_from_slice(&[x.wrapping_mul(6), y.wrapping_mul(6), 120, 255]);
            }
        }
        image::save_buffer(&small_path, &small_rgba, 40, 40, image::ColorType::Rgba8).unwrap();
        assert!(validate_saved_png(&small_path, 120, 32).is_err());

        // 3. Rich multi-color PNG meeting size & dimension floors passes cleanly.
        let good_path = dir.join("good.png");
        let (w, h) = (320u32, 420u32);
        let mut good_rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 7 + y * 3) & 0xFF) as u8;
                let g = (((x * 5) ^ (y * 11)) & 0xFF) as u8;
                let b = ((x + y * 13) & 0xFF) as u8;
                good_rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        image::save_buffer(&good_path, &good_rgba, w, h, image::ColorType::Rgba8).unwrap();
        let (got_w, got_h, bytes) = validate_saved_png(&good_path, 300, 400).expect("valid PNG");
        assert_eq!((got_w, got_h), (w, h));
        assert!(bytes > MIN_PNG_BYTES);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn isolated_appdata_dir_lives_under_temp_and_cleans_up() {
        let dir = create_isolated_appdata_dir();
        assert!(dir.exists());
        assert!(dir.starts_with(std::env::temp_dir()));
        if let Ok(real_appdata) = std::env::var("APPDATA") {
            let real_dir = PathBuf::from(real_appdata).join("Strom-Widget");
            assert_ne!(dir, real_dir);
        }
        cleanup_isolated_appdata(&Some(dir.clone()));
        assert!(!dir.exists());
    }
}
