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

/// Declarative specification for one automated self-test screenshot step.
#[derive(Debug, Clone, Copy)]
struct ShotSpec {
    name: &'static str,
    skin: &'static str,
    expanded: bool,
    tab: ActiveTab,
    open_claude: bool,
    min_w: u32,
    min_h: u32,
    /// Expected natural orientation (`true` for strips & Ultrawide Cockpit, `false` for vertical flyouts).
    landscape: bool,
}

/// Complete Pulse x Horizon shot matrix covering all 3 strip variants, 5 main layout captures,
/// and 7 drill-down / Claude states (15 verified PNGs).
const SHOTS: [ShotSpec; 15] = [
    ShotSpec {
        name: "compact-strip",
        skin: "pulse",
        expanded: false,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 180,
        min_h: 32,
        landscape: true,
    },
    ShotSpec {
        name: "strip-minimal",
        skin: "pulse",
        expanded: false,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 140,
        min_h: 32,
        landscape: true,
    },
    ShotSpec {
        name: "strip-sparkline",
        skin: "horizon",
        expanded: false,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 240,
        min_h: 32,
        landscape: true,
    },
    ShotSpec {
        name: "expanded-live",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "brand-light-live",
        skin: "pulse_light",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "skin-horizon",
        skin: "horizon",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 660,
        min_h: 260,
        landscape: true,
    },
    ShotSpec {
        name: "skin-horizon-light",
        skin: "horizon_light",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 660,
        min_h: 260,
        landscape: true,
    },
    ShotSpec {
        name: "skin-label",
        skin: "label",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: false,
        min_w: 360,
        min_h: 480,
        landscape: false,
    },
    ShotSpec {
        name: "history",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Sessions,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "network",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Net,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "system-ports",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::System,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "settings",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Settings,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "summary",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Summary,
        open_claude: false,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "horizon-history",
        skin: "horizon",
        expanded: true,
        tab: ActiveTab::Sessions,
        open_claude: false,
        min_w: 660,
        min_h: 420,
        landscape: true,
    },
    ShotSpec {
        name: "claude-open",
        skin: "pulse",
        expanded: true,
        tab: ActiveTab::Live,
        open_claude: true,
        min_w: 480,
        min_h: 420,
        landscape: true,
    },
];

fn spec_claude_extra_h(spec: ShotSpec) -> i32 {
    if spec.open_claude {
        crate::ui::flyout::claude_dock_reserve(true, true).ceil() as i32
    } else {
        0
    }
}

fn shot_is_resize_step(prev: ShotSpec, cur: ShotSpec) -> bool {
    if prev.expanded != cur.expanded {
        return true;
    }
    if !cur.expanded {
        return prev.name != cur.name
            || theme::skin_layout(prev.skin) != theme::skin_layout(cur.skin);
    }
    let prev_sz = theme::expanded_window_size_for_state(
        prev.skin,
        prev.tab == ActiveTab::Live,
        spec_claude_extra_h(prev),
    );
    let cur_sz = theme::expanded_window_size_for_state(
        cur.skin,
        cur.tab == ActiveTab::Live,
        spec_claude_extra_h(cur),
    );
    prev_sz != cur_sz || theme::skin_layout(prev.skin) != theme::skin_layout(cur.skin)
}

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
        theme: "pulse".to_string(),
        sys_addon: true,
        strip_sys: true,
        strip_cost: true,
        strip_cpu_ram: true,
        strip_gpu: true,
        strip_disk: true,
        strip_net: true,
        strip_sparkline: false,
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
        wall_measured: false,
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
        top_moment: vec![
            crate::session::MomentApp {
                n: "code".to_string(),
                c: 6.2,
                m: 1316,
            },
            crate::session::MomentApp {
                n: "chrome".to_string(),
                c: 4.5,
                m: 2150,
            },
        ],
        fg: Some("VS Code".to_string()),
    }
}

/// Validates a saved screenshot PNG on disk:
/// - File exists and is strictly larger than 2 KB (`MIN_PNG_BYTES`).
/// - Decodes cleanly as a valid PNG with `width >= min_w` and `height >= min_h`.
/// - Optionally verifies orientation (`Some(true)` = landscape `w > h` for strips and Ultrawide
///   Cockpit, `Some(false)` = portrait `h > w` for Instrument/Rail/Label).
/// - Not blank or single solid color (>= 8 distinct non-transparent RGB colors).
pub(crate) fn validate_saved_png(
    path: &Path,
    min_w: u32,
    min_h: u32,
    expected_landscape: Option<bool>,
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
    if w == 0 || h == 0 || w < min_w || h < min_h {
        return Err(format!(
            "dimensions {w}x{h} below minimum {min_w}x{min_h}"
        ));
    }
    if let Some(want_landscape) = expected_landscape {
        if want_landscape && w <= h {
            return Err(format!(
                "expected landscape dimensions (w > h), got {w}x{h}"
            ));
        }
        if !want_landscape && h <= w {
            return Err(format!(
                "expected portrait dimensions (h > w), got {w}x{h}"
            ));
        }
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
    fn apply_selftest_step(&mut self, ctx: &egui::Context, spec: ShotSpec) {
        let prev_tab = self.active_tab;
        let prev_claude = self.claude_bar_open;

        self.claude_bar_open = false;
        {
            let mut st = self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
            *st = ClaudeStatus::Idle;
        }
        if spec.tab != ActiveTab::Summary {
            self.active_summary = None;
            self.frozen_chart = None;
            self.summary_fresh = false;
        }

        let skin_changed = self.settings.theme != spec.skin;
        if skin_changed {
            self.settings.theme = spec.skin.to_string();
            let pal = theme::ThemePalette::for_id(spec.skin);
            theme::set_brand(theme::is_brand_theme(spec.skin));
            theme::apply_visuals(ctx, &pal);
            self.applied_theme_id = spec.skin.to_string();
        }

        // Showcase modular strip presets cleanly across the 3 strip captures:
        // - compact-strip: default modular strip (Watts + Cost + CPU/RAM + GPU + Disk + Net, no sparkline)
        // - strip-minimal: Watts + Cost only proving live modular shrinking
        // - strip-sparkline: full Horizon strip with optional 45 s Watt-Kurve enabled
        let prev_mods = self.settings.strip_modules();
        match spec.name {
            "strip-minimal" => {
                self.settings.strip_cost = true;
                self.settings.strip_cpu_ram = false;
                self.settings.strip_gpu = false;
                self.settings.strip_disk = false;
                self.settings.strip_net = false;
                self.settings.strip_sparkline = false;
            }
            "strip-sparkline" => {
                self.settings.strip_cost = true;
                self.settings.strip_cpu_ram = true;
                self.settings.strip_gpu = true;
                self.settings.strip_disk = true;
                self.settings.strip_net = true;
                self.settings.strip_sparkline = true;
            }
            _ => {
                self.settings.strip_cost = true;
                self.settings.strip_cpu_ram = true;
                self.settings.strip_gpu = true;
                self.settings.strip_disk = true;
                self.settings.strip_net = true;
                self.settings.strip_sparkline = false;
            }
        }
        let mods_changed = self.settings.strip_modules() != prev_mods;

        if spec.tab == ActiveTab::Summary {
            self.open_selftest_summary_receipt();
        } else {
            self.switch_tab(spec.tab);
        }

        if spec.open_claude {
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

        let geometry_relevant_change =
            skin_changed || mods_changed || prev_tab != spec.tab || prev_claude != spec.open_claude;
        if self.expanded != spec.expanded {
            self.toggle_expand(ctx, Some(spec.expanded));
        } else if geometry_relevant_change {
            self.sync_window_geometry(ctx, true);
        }
    }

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

        let exp_w = self.last_applied_rect.2 as f32 / 10.0;
        let exp_h = self.last_applied_rect.3 as f32 / 10.0;

        if let Some(img) = captured_img {
            let step = self.self_test_step as usize;
            let spec = SHOTS.get(step).copied().unwrap_or(ShotSpec {
                name: "extra",
                skin: "pulse",
                expanded: true,
                tab: ActiveTab::Live,
                open_claude: false,
                min_w: 64,
                min_h: 32,
                landscape: false,
            });
            let _ = fs::create_dir_all(&out_dir);
            let full_path = Path::new(&out_dir).join(format!("{}.png", spec.name));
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

            let expected_landscape = if exp_w > 0.0 && exp_h > 0.0 {
                exp_w > exp_h
            } else {
                spec.landscape
            };
            if let Err(reason) = validate_saved_png(
                &full_path,
                spec.min_w,
                spec.min_h,
                Some(expected_landscape),
            ) {
                eprintln!(
                    "Self-test PNG validation failed for {}.png: {}",
                    spec.name, reason
                );
                cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                std::process::exit(1);
            }

            self.self_test_step += 1;
            self.self_test_timer = Instant::now();
            self.self_test_waiting = false;
            self.self_test_settled_frames = 0;
            self.self_test_scroll = None;

            if let Some(&next_spec) = SHOTS.get(self.self_test_step as usize) {
                self.apply_selftest_step(ctx, next_spec);
            }
            ctx.request_repaint();
            return;
        }

        if self.self_test_step as usize >= SHOTS.len() {
            // Also render authentic Direct2D/DirectWrite native Win32 pill-strip PNGs.
            let pill_specs: [(&str, bool, crate::theme::StripModules, [u8; 3]); 4] = [
                (
                    "strip-pills-dark",
                    false,
                    crate::theme::StripModules {
                        sparkline: false,
                        cost: true,
                        cpu_ram: true,
                        gpu: true,
                        disk: true,
                        net: true,
                    },
                    [28, 34, 46],
                ),
                (
                    "strip-pills-light",
                    true,
                    crate::theme::StripModules {
                        sparkline: false,
                        cost: true,
                        cpu_ram: true,
                        gpu: true,
                        disk: true,
                        net: true,
                    },
                    [236, 239, 244],
                ),
                (
                    "strip-pills-minimal",
                    false,
                    crate::theme::StripModules {
                        sparkline: false,
                        cost: true,
                        cpu_ram: false,
                        gpu: false,
                        disk: false,
                        net: false,
                    },
                    [28, 34, 46],
                ),
                (
                    "strip-pills-sparkline",
                    false,
                    crate::theme::StripModules {
                        sparkline: true,
                        cost: true,
                        cpu_ram: true,
                        gpu: true,
                        disk: true,
                        net: true,
                    },
                    [28, 34, 46],
                ),
            ];
            for (name, is_light, modules, backdrop) in pill_specs {
                let snap = crate::strip_layout::StripSnapshot {
                    watts: 201.0,
                    has_real_reading: true,
                    ct_per_h: 7.0,
                    eu_class: crate::power::class_of(201.0),
                    alert: false,
                    on_battery: false,
                    battery_pct: None,
                    cpu_pct: 18.0,
                    ram_pct: 46.0,
                    gpu_pct: Some(19.0),
                    disk_bps: 12.0 * 1_048_576.0,
                    disk_active_pct: 12.0,
                    down_bps: 31.2 * 1_048_576.0,
                    up_bps: 283.0 * 1024.0,
                    spark_samples: vec![
                        148.0, 155.0, 162.0, 178.0, 210.0, 232.0, 205.0, 192.0, 188.0, 201.0,
                        215.0, 201.0,
                    ],
                    modules,
                    light_taskbar: is_light,
                    lang_en: crate::i18n::is_en(),
                    usd: crate::i18n::is_usd(),
                };
                let p = Path::new(&out_dir).join(format!("{name}.png"));
                if let Err(e) =
                    crate::strip_render::render_strip_to_png(&snap, 2.0, 48.0, backdrop, &p)
                {
                    eprintln!("Self-test D2D render failed for {name}.png: {e}");
                    cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                    std::process::exit(1);
                }
                if let Err(reason) = validate_saved_png(&p, 160, 64, Some(true)) {
                    eprintln!("Self-test D2D validation failed for {name}.png: {reason}");
                    cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                    std::process::exit(1);
                }
            }
            // Generate and validate native Direct2D hover popover card previews (dark & light).
            let hover_specs = [
                ("hover-power-dark", crate::hover_layout::HoverKind::Power, false),
                ("hover-cpu-dark", crate::hover_layout::HoverKind::Cpu, false),
                ("hover-ram-dark", crate::hover_layout::HoverKind::Ram, false),
                ("hover-gpu-dark", crate::hover_layout::HoverKind::Gpu, false),
                ("hover-disk-dark", crate::hover_layout::HoverKind::Disk, false),
                ("hover-net-dark", crate::hover_layout::HoverKind::Net, false),
                ("hover-power-light", crate::hover_layout::HoverKind::Power, true),
                ("hover-cpu-light", crate::hover_layout::HoverKind::Cpu, true),
                ("hover-gpu-light", crate::hover_layout::HoverKind::Gpu, true),
            ];
            for (name, kind, is_light) in hover_specs {
                let hsnap = demo_hover_snapshot(kind, is_light, crate::i18n::is_en());
                let p = Path::new(&out_dir).join(format!("{name}.png"));
                if let Err(e) = crate::hover_render::render_hover_to_png(&hsnap, 2.0, &p) {
                    eprintln!("Self-test hover D2D render failed for {name}.png: {e}");
                    cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                    std::process::exit(1);
                }
                if let Err(reason) = validate_saved_png(&p, 480, 400, None) {
                    eprintln!("Self-test hover D2D validation failed for {name}.png: {reason}");
                    cleanup_isolated_appdata(&self.self_test_isolated_appdata);
                    std::process::exit(1);
                }
            }
            cleanup_isolated_appdata(&self.self_test_isolated_appdata);
            std::process::exit(0);
        }

        // Wait until the viewport has actually resized to the active skin's target logical
        // dimensions (with a bounded 2.5 s fallback for tiny clamped screens) plus >= 3 settled
        // frames so multi-skin transitions (Pulse 596x536, Horizon 804x316 / 804x520,
        // Label 460x740, and all 3 strips) never capture a stale pre-resize frame.
        let step_idx = self.self_test_step as usize;
        let cur_sz = ctx.screen_rect().size();
        let size_matches = exp_w > 0.0
            && exp_h > 0.0
            && (cur_sz.x - exp_w).abs() <= 4.0
            && (cur_sz.y - exp_h).abs() <= 4.0;
        let elapsed = self.self_test_timer.elapsed();
        if size_matches || elapsed >= Duration::from_millis(2500) {
            self.self_test_settled_frames = self.self_test_settled_frames.saturating_add(1);
        } else {
            self.self_test_settled_frames = 0;
        }

        let is_resize_step = if step_idx == 0 {
            true
        } else if let (Some(&prev), Some(&cur)) = (SHOTS.get(step_idx - 1), SHOTS.get(step_idx)) {
            shot_is_resize_step(prev, cur)
        } else {
            false
        };
        let wait_ms = if self.demo_data {
            if step_idx == 0 {
                600
            } else if is_resize_step {
                450
            } else {
                260
            }
        } else if step_idx == 0 {
            2400
        } else if is_resize_step {
            700
        } else {
            500
        };

        if !self.self_test_waiting
            && self.self_test_settled_frames >= 3
            && elapsed >= Duration::from_millis(wait_ms)
        {
            self.self_test_waiting = true;
            self.self_test_timer = Instant::now();
            ctx.send_viewport_cmd(ViewportCommand::Screenshot);
            ctx.request_repaint();
            return;
        }

        if self.self_test_waiting && self.self_test_timer.elapsed() >= SHOT_WAIT_TIMEOUT {
            let name = SHOTS
                .get(step_idx)
                .map(|s| s.name)
                .unwrap_or("unknown");
            eprintln!(
                "Self-test timed out waiting for screenshot event on {}.png",
                name
            );
            cleanup_isolated_appdata(&self.self_test_isolated_appdata);
            std::process::exit(2);
        }

        if !self.self_test_waiting && size_matches && self.self_test_settled_frames < 3 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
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
                    top: m.top.clone(),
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
    v.gpu = Some(28.0);
    v.gpu_w = Some(35.0);
    v.gpu_temp = Some(41.0);
    v.gpu_name = "RTX 4070 Ti SUPER".to_string();
    v.disk_read_bps = 8_400_000.0;
    v.disk_write_bps = 3_600_000.0;
    v.disk_active_pct = 12.0;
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
            (
                "chrome",
                "Google Chrome",
                24usize,
                2_254_000_000u64,
                6.5f64,
                2_800_000.0f64,
                640_000.0f64,
                4120u32,
                vec![4120u32, 4124, 4128],
            ),
            (
                "code",
                "VS Code",
                9,
                1_380_000_000,
                3.1,
                6_400_000.0,
                180_000.0,
                4388,
                vec![4388, 4392],
            ),
            (
                "discord",
                "Discord",
                6,
                640_000_000,
                0.8,
                420_000.0,
                42_000.0,
                5120,
                vec![5120, 5124],
            ),
            (
                "steam",
                "Steam",
                5,
                455_000_000,
                0.4,
                1_100_000.0,
                12_000.0,
                5400,
                vec![5400],
            ),
        ]
        .into_iter()
        .map(|(n, title, count, mem, cpu, disk_bps, net_bps, rep_pid, pids)| RamGroup {
            n: n.to_string(),
            title: title.to_string(),
            count,
            mem,
            cpu,
            disk_bps,
            net_bps: Some(net_bps),
            rep_pid,
            pids,
        })
        .collect(),
    );
    v.processes = Arc::new(vec![
        crate::procs::ProcessEntry {
            pid: 4120,
            parent_pid: 1000,
            create_time: 10_000,
            name: "node".to_string(),
            title: "Node.js".to_string(),
            exe_path: Some(r"C:\Program Files\nodejs\node.exe".to_string()),
            cpu: 4.2,
            mem: 512_000_000,
            disk_bps: 1_200_000.0,
            net_bps: Some(320_000.0),
        },
        crate::procs::ProcessEntry {
            pid: 4388,
            parent_pid: 1000,
            create_time: 10_050,
            name: "code".to_string(),
            title: "VS Code".to_string(),
            exe_path: Some(r"C:\Users\demo\AppData\Local\Programs\Microsoft VS Code\Code.exe".to_string()),
            cpu: 3.1,
            mem: 1_380_000_000,
            disk_bps: 6_400_000.0,
            net_bps: Some(180_000.0),
        },
        crate::procs::ProcessEntry {
            pid: 5120,
            parent_pid: 1000,
            create_time: 10_100,
            name: "discord".to_string(),
            title: "Discord".to_string(),
            exe_path: Some(r"C:\Users\demo\AppData\Local\Discord\Discord.exe".to_string()),
            cpu: 0.8,
            mem: 640_000_000,
            disk_bps: 420_000.0,
            net_bps: Some(42_000.0),
        },
        crate::procs::ProcessEntry {
            pid: 5400,
            parent_pid: 1000,
            create_time: 10_200,
            name: "steam".to_string(),
            title: "Steam".to_string(),
            exe_path: Some(r"C:\Program Files (x86)\Steam\steam.exe".to_string()),
            cpu: 0.4,
            mem: 455_000_000,
            disk_bps: 1_100_000.0,
            net_bps: Some(12_000.0),
        },
        crate::procs::ProcessEntry {
            pid: 620,
            parent_pid: 4,
            create_time: 500,
            name: "dwm".to_string(),
            title: "dwm".to_string(),
            exe_path: Some(r"C:\Windows\System32\dwm.exe".to_string()),
            cpu: 1.1,
            mem: 140_000_000,
            disk_bps: 0.0,
            net_bps: Some(0.0),
        },
    ]);
}

/// Deterministic demo snapshots for all 5 native Direct2D hover popover cards.
pub(crate) fn demo_hover_snapshot(
    kind: crate::hover_layout::HoverKind,
    light_taskbar: bool,
    en: bool,
) -> crate::hover_layout::HoverSnapshot {
    use crate::hover_layout::{HoverKind, HoverRow, HoverSnapshot};
    use crate::strip_layout::PillColors;

    let pal = PillColors::for_taskbar(light_taskbar);
    let top_lbl = if en { "Top usage" } else { "H\u{00f6}chste Auslastung" };
    let hist_lbl = if en { "View history" } else { "Verlauf anzeigen" };

    match kind {
        HoverKind::Power => HoverSnapshot {
            kind,
            title: if en { "Power" } else { "Strom" }.into(),
            subtitle: "EU B".into(),
            hero_value: "201".into(),
            hero_unit: "W".into(),
            hero_label: "7.0 ct/h".into(),
            hero_subline: None,
            spark_samples: vec![
                148.0, 155.0, 162.0, 178.0, 210.0, 232.0, 205.0, 192.0, 188.0, 201.0, 215.0, 201.0,
            ],
            spark_fixed_100: false,
            meta: [
                (if en { "Today" } else { "Heute" }.into(), if en { "0.84 \u{20ac}" } else { "0,84 \u{20ac}" }.into(), "".into()),
                ("Session".into(), if en { "0.15 \u{20ac}" } else { "0,15 \u{20ac}" }.into(), "".into()),
                (if en { "Month est." } else { "Monatsprogn." }.into(), if en { "26.40 \u{20ac}" } else { "26,40 \u{20ac}" }.into(), "".into()),
            ],
            section_title: if en { "Breakdown" } else { "Verbraucher" }.into(),
            col1_header: "Watt".into(),
            col2_header: None,
            rows: vec![
                HoverRow {
                    name: "CPU".into(), exe_path: None, count: 1,
                    tag: Some(if en { "Measured" } else { "Gemessen" }.into()),
                    value_text: "50 W".into(), secondary_text: None, fraction: 0.25,
                    category_icon: 1, accent_override: Some(pal.cpu),
                },
                HoverRow {
                    name: "GPU".into(), exe_path: None, count: 1,
                    tag: Some(if en { "Measured" } else { "Gemessen" }.into()),
                    value_text: "37 W".into(), secondary_text: None, fraction: 0.18,
                    category_icon: 2, accent_override: Some(pal.gpu),
                },
                HoverRow {
                    name: if en { "Monitors" } else { "Monitore" }.into(), exe_path: None, count: 2,
                    tag: Some(if en { "Estimated" } else { "Gesch\u{00e4}tzt" }.into()),
                    value_text: "81 W".into(), secondary_text: None, fraction: 0.40,
                    category_icon: 3, accent_override: Some(pal.warn),
                },
                HoverRow {
                    name: if en { "System & PSU" } else { "System & Netzteil" }.into(), exe_path: None, count: 1,
                    tag: Some(if en { "Estimated" } else { "Gesch\u{00e4}tzt" }.into()),
                    value_text: "33 W".into(), secondary_text: None, fraction: 0.16,
                    category_icon: 4, accent_override: Some(pal.ok),
                },
            ],
            rest_summary: None,
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: if en { "Open Live" } else { "Live \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::Live,
            footer_primary_sort: None,
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
        HoverKind::Cpu => HoverSnapshot {
            kind,
            title: "CPU".into(),
            subtitle: "AMD Ryzen 7 7700X 8-Core".into(),
            hero_value: "18".into(),
            hero_unit: "%".into(),
            hero_label: if en { "Utilization" } else { "Auslastung" }.into(),
            hero_subline: None,
            spark_samples: vec![
                6.0, 9.0, 7.0, 14.0, 22.0, 12.0, 8.0, 11.0, 26.0, 18.0, 15.0, 18.0,
            ],
            spark_fixed_100: true,
            meta: [
                (if en { "Clock" } else { "Takt" }.into(), "4.92".into(), "GHz".into()),
                (if en { "Power" } else { "Leistung" }.into(), "50".into(), "W".into()),
                ("Threads".into(), "16".into(), "".into()),
            ],
            section_title: top_lbl.into(),
            col1_header: "CPU".into(),
            col2_header: None,
            rows: vec![
                HoverRow { name: "Brave Browser".into(), exe_path: None, count: 16, tag: None, value_text: "4.2%".into(), secondary_text: None, fraction: 1.0, category_icon: 0, accent_override: None },
                HoverRow { name: "VS Code".into(), exe_path: None, count: 11, tag: None, value_text: "2.8%".into(), secondary_text: None, fraction: 0.67, category_icon: 0, accent_override: None },
                HoverRow { name: "Discord".into(), exe_path: None, count: 6, tag: None, value_text: "1.4%".into(), secondary_text: None, fraction: 0.33, category_icon: 0, accent_override: None },
                HoverRow { name: "Explorer".into(), exe_path: None, count: 1, tag: None, value_text: "0.7%".into(), secondary_text: None, fraction: 0.17, category_icon: 0, accent_override: None },
                HoverRow { name: "Steam".into(), exe_path: None, count: 5, tag: None, value_text: "0.5%".into(), secondary_text: None, fraction: 0.12, category_icon: 0, accent_override: None },
            ],
            rest_summary: Some((if en { "76 other processes" } else { "76 weitere Prozesse" }.into(), "2.4%".into())),
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: Some(crate::ProcSort::Cpu),
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
        HoverKind::Ram => HoverSnapshot {
            kind,
            title: if en { "Memory" } else { "Arbeitsspeicher" }.into(),
            subtitle: "31.1 GB".into(),
            hero_value: "46".into(),
            hero_unit: "%".into(),
            hero_label: if en { "Used" } else { "Prozent" }.into(),
            hero_subline: None,
            spark_samples: vec![44.0, 44.5, 45.0, 45.2, 46.0, 45.8, 46.1, 46.0],
            spark_fixed_100: true,
            meta: [
                (if en { "In use" } else { "In Verwendung" }.into(), "14.2".into(), "GB".into()),
                (if en { "Available" } else { "Verf\u{00fc}gbar" }.into(), "16.9".into(), "GB".into()),
                (if en { "Committed" } else { "Zugesichert" }.into(), "20.6".into(), "GB".into()),
            ],
            section_title: top_lbl.into(),
            col1_header: if en { "Memory" } else { "Speicher" }.into(),
            col2_header: None,
            rows: vec![
                HoverRow { name: "Brave Browser".into(), exe_path: None, count: 16, tag: None, value_text: "2.2 GB".into(), secondary_text: None, fraction: 1.0, category_icon: 0, accent_override: None },
                HoverRow { name: "VS Code".into(), exe_path: None, count: 12, tag: None, value_text: "1.4 GB".into(), secondary_text: None, fraction: 0.64, category_icon: 0, accent_override: None },
                HoverRow { name: "Discord".into(), exe_path: None, count: 6, tag: None, value_text: "640 MB".into(), secondary_text: None, fraction: 0.29, category_icon: 0, accent_override: None },
                HoverRow { name: "Steam".into(), exe_path: None, count: 5, tag: None, value_text: "455 MB".into(), secondary_text: None, fraction: 0.21, category_icon: 0, accent_override: None },
                HoverRow { name: "Proton VPN".into(), exe_path: None, count: 1, tag: None, value_text: "398 MB".into(), secondary_text: None, fraction: 0.18, category_icon: 0, accent_override: None },
            ],
            rest_summary: Some((if en { "248 other processes" } else { "248 weitere Prozesse" }.into(), "2.9 GB".into())),
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: Some(crate::ProcSort::Ram),
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
        HoverKind::Gpu => HoverSnapshot {
            kind,
            title: "GPU".into(),
            subtitle: "NVIDIA GeForce RTX 4070 Ti SUPER".into(),
            hero_value: "19".into(),
            hero_unit: "%".into(),
            hero_label: if en { "Utilization" } else { "Auslastung" }.into(),
            hero_subline: None,
            spark_samples: vec![12.0, 28.0, 34.0, 16.0, 22.0, 14.0, 19.0, 15.0, 21.0, 19.0],
            spark_fixed_100: true,
            meta: [
                (if en { "Temp" } else { "Temperatur" }.into(), "32".into(), "\u{00b0}C".into()),
                (if en { "VRAM" } else { "Speicher" }.into(), "2.1 / 15.7".into(), "GB".into()),
                (if en { "Power" } else { "Leistung" }.into(), "37".into(), "W".into()),
            ],
            section_title: top_lbl.into(),
            col1_header: "GPU".into(),
            col2_header: None,
            rows: vec![
                HoverRow { name: "Brave Browser".into(), exe_path: None, count: 16, tag: Some("Video Decode".into()), value_text: "5.6%".into(), secondary_text: None, fraction: 1.0, category_icon: 2, accent_override: None },
                HoverRow { name: "Desktop Window Mgr".into(), exe_path: None, count: 1, tag: Some("3D".into()), value_text: "2.4%".into(), secondary_text: None, fraction: 0.43, category_icon: 2, accent_override: None },
                HoverRow { name: "System".into(), exe_path: None, count: 1, tag: Some("Copy".into()), value_text: "1.1%".into(), secondary_text: None, fraction: 0.20, category_icon: 2, accent_override: None },
                HoverRow { name: "VS Code".into(), exe_path: None, count: 4, tag: Some("3D".into()), value_text: "0.4%".into(), secondary_text: None, fraction: 0.08, category_icon: 2, accent_override: None },
            ],
            rest_summary: Some((if en { "2 other processes" } else { "2 weitere Prozesse" }.into(), "0.1%".into())),
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: None,
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
        HoverKind::Net => HoverSnapshot {
            kind,
            title: if en { "Network" } else { "Netzwerk" }.into(),
            subtitle: if en { "All adapters" } else { "Alle Netzwerkadapter" }.into(),
            hero_value: "31.2".into(),
            hero_unit: "MB/s".into(),
            hero_label: String::new(),
            hero_subline: Some("283 KB/s".into()),
            spark_samples: vec![0.4, 18.0, 2.0, 24.0, 0.8, 0.5, 0.6, 12.0, 31.2, 26.0],
            spark_fixed_100: false,
            meta: [
                (if en { "Connection" } else { "Verbindung" }.into(), "Wi-Fi".into(), String::new()),
                (if en { "Type" } else { "Typ" }.into(), "Wi-Fi".into(), String::new()),
                (if en { "Speed" } else { "Geschw." }.into(), "1.2".into(), "Gbps".into()),
            ],
            section_title: top_lbl.into(),
            col1_header: if en { "Down" } else { "Empfangen" }.into(),
            col2_header: Some(if en { "Up" } else { "Gesendet" }.into()),
            rows: vec![
                HoverRow { name: "Proton VPN".into(), exe_path: None, count: 1, tag: None, value_text: "2.5 MB/s".into(), secondary_text: Some("19 KB/s".into()), fraction: 1.0, category_icon: 0, accent_override: None },
                HoverRow { name: "Brave Browser".into(), exe_path: None, count: 16, tag: None, value_text: "2.4 MB/s".into(), secondary_text: Some("7 KB/s".into()), fraction: 0.96, category_icon: 0, accent_override: None },
                HoverRow { name: "VS Code".into(), exe_path: None, count: 8, tag: None, value_text: "14 KB/s".into(), secondary_text: Some("6 KB/s".into()), fraction: 0.03, category_icon: 0, accent_override: None },
                HoverRow { name: "Discord".into(), exe_path: None, count: 6, tag: None, value_text: "2 KB/s".into(), secondary_text: Some("1 KB/s".into()), fraction: 0.01, category_icon: 0, accent_override: None },
            ],
            rest_summary: Some((if en { "3 other processes" } else { "3 weitere Prozesse" }.into(), "2 KB/s".into())),
            rest_secondary: Some("1 KB/s".into()),
            cta_text: None,
            footer_primary_label: if en { "Open Network" } else { "Netzwerk \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::Net,
            footer_primary_sort: None,
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
        HoverKind::Disk => HoverSnapshot {
            kind,
            title: if en { "Disk" } else { "Festplatte" }.into(),
            subtitle: if en { "All drives" } else { "Alle Laufwerke" }.into(),
            hero_value: "12.0".into(),
            hero_unit: "MB/s".into(),
            hero_label: if en { "Total" } else { "Gesamt" }.into(),
            hero_subline: None,
            spark_samples: vec![1.2, 4.5, 18.0, 9.4, 12.0, 6.8, 15.2, 12.0],
            spark_fixed_100: false,
            meta: [
                (if en { "Read" } else { "Lesen" }.into(), "8.4".into(), "MB/s".into()),
                (if en { "Write" } else { "Schreiben" }.into(), "3.6".into(), "MB/s".into()),
                (if en { "Active" } else { "Aktivit\u{00e4}t" }.into(), "12".into(), "%".into()),
            ],
            section_title: top_lbl.into(),
            col1_header: if en { "Read" } else { "Lesen" }.into(),
            col2_header: Some(if en { "Write" } else { "Schreiben" }.into()),
            rows: vec![
                HoverRow { name: "VS Code".into(), exe_path: None, count: 9, tag: None, value_text: "4.8 MB/s".into(), secondary_text: Some("1.6 MB/s".into()), fraction: 1.0, category_icon: 0, accent_override: None },
                HoverRow { name: "Brave Browser".into(), exe_path: None, count: 16, tag: None, value_text: "1.9 MB/s".into(), secondary_text: Some("900 KB/s".into()), fraction: 0.44, category_icon: 0, accent_override: None },
                HoverRow { name: "Steam".into(), exe_path: None, count: 5, tag: None, value_text: "800 KB/s".into(), secondary_text: Some("300 KB/s".into()), fraction: 0.17, category_icon: 0, accent_override: None },
            ],
            rest_summary: Some((if en { "14 other processes" } else { "14 weitere Prozesse" }.into(), "120 KB/s".into())),
            rest_secondary: Some("64 KB/s".into()),
            cta_text: None,
            footer_primary_label: if en { "Open in System" } else { "In System \u{00f6}ffnen" }.into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: Some(crate::ProcSort::Disk),
            footer_secondary_label: hist_lbl.into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar,
        },
    }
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

    let demo_calm_top = vec![
        crate::session::MomentApp {
            n: "code".to_string(),
            c: 6.2,
            m: 1316,
        },
        crate::session::MomentApp {
            n: "chrome".to_string(),
            c: 4.5,
            m: 2150,
        },
    ];
    let demo_spike_top = vec![
        crate::session::MomentApp {
            n: "blender".to_string(),
            c: 78.0,
            m: 3420,
        },
        crate::session::MomentApp {
            n: "code".to_string(),
            c: 3.1,
            m: 1316,
        },
    ];
    let demo_calm_arc = Arc::new(demo_calm_top.clone());
    let demo_spike_arc = Arc::new(demo_spike_top.clone());

    let buckets: Vec<MinuteBucket> = (0..minutes)
        .map(|i| {
            let t = start + i * 60_000;
            let w = watts(t + 30_000);
            let spike_now = in_spike(t + 30_000);
            MinuteBucket {
                t,
                sum: 0.0,
                avg: Some(w.round()),
                max: (w + 6.0).round(),
                cpu: if spike_now { 82.0 } else { 28.0 },
                gpu: 12.0,
                n: 1,
                top: if spike_now {
                    demo_spike_top.clone()
                } else {
                    demo_calm_top.clone()
                },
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
        top_apps: demo_spike_top.clone(),
        fg: Some("Blender".to_string()),
        base_cpu: 28.0,
        base_gpu: 12.0,
    };

    mgr.live = (0..1800u64)
        .map(|i| {
            let t = now - (1800 - i) * 2_000;
            let wobble = ((i as f64) * 0.9).sin() * 3.0;
            let spike_now = in_spike(t);
            LiveSample {
                t,
                w: watts(t) + wobble,
                cpu: if spike_now { 82.0 } else { 28.0 + wobble },
                gpu: 12.0,
                rx: 1_100_000.0 + 350_000.0 * ((i as f64) / 45.0).sin(),
                tx: 84_000.0 + 20_000.0 * ((i as f64) / 30.0).cos(),
                top: if spike_now {
                    Arc::clone(&demo_spike_arc)
                } else {
                    Arc::clone(&demo_calm_arc)
                },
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
        let err = validate_saved_png(&solid_path, 300, 300, None).unwrap_err();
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
        assert!(validate_saved_png(&small_path, 120, 32, None).is_err());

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
        let (got_w, got_h, bytes) = validate_saved_png(&good_path, 300, 400, None).expect("valid PNG");
        assert_eq!((got_w, got_h), (w, h));
        assert!(bytes > MIN_PNG_BYTES);

        // 4. Orientation check rejects a portrait capture when landscape is required (and vice versa).
        assert!(validate_saved_png(&good_path, 300, 400, Some(false)).is_ok());
        assert!(validate_saved_png(&good_path, 300, 400, Some(true)).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn selftest_shot_matrix_covers_all_15_required_skins_strips_and_tabs() {
        assert_eq!(SHOTS.len(), 15);
        let expected_names = [
            "compact-strip",
            "strip-minimal",
            "strip-sparkline",
            "expanded-live",
            "brand-light-live",
            "skin-horizon",
            "skin-horizon-light",
            "skin-label",
            "history",
            "network",
            "system-ports",
            "settings",
            "summary",
            "horizon-history",
            "claude-open",
        ];
        let got_names: Vec<&str> = SHOTS.iter().map(|s| s.name).collect();
        assert_eq!(got_names, expected_names);

        // Every shot references a canonical skin in THEMES and matches expected orientation
        // using dynamic state-aware window dimensions (`expanded_window_size_for_state`).
        let mut covered_layouts = HashSet::new();
        for spec in SHOTS {
            assert!(
                theme::THEMES.contains(&spec.skin),
                "shot '{}' uses non-canonical skin '{}'",
                spec.name,
                spec.skin
            );
            let layout = theme::skin_layout(spec.skin);
            covered_layouts.insert(layout as u8);
            if spec.expanded {
                let (ew, eh) = theme::expanded_window_size_for_state(
                    spec.skin,
                    spec.tab == ActiveTab::Live,
                    spec_claude_extra_h(spec),
                );
                assert_eq!(
                    spec.landscape,
                    ew > eh,
                    "shot '{}' orientation mismatch for {}x{}",
                    spec.name,
                    ew,
                    eh
                );
                assert!(
                    ew >= spec.min_w as i32 && eh >= spec.min_h as i32,
                    "shot '{}' target {}x{} below min {}x{}",
                    spec.name,
                    ew,
                    eh,
                    spec.min_w,
                    spec.min_h
                );
            } else {
                assert!(spec.landscape, "collapsed strip '{}' must be landscape", spec.name);
            }
        }
        // All 3 skin layout families (Pulse, Horizon, Label) are captured.
        assert_eq!(covered_layouts.len(), 3);

        // Verify Horizon overview (804x316) -> drill-down (804x520) dimensions and resize detection.
        let horizon_overview = SHOTS.iter().copied().find(|s| s.name == "skin-horizon").unwrap();
        let horizon_history = SHOTS
            .iter()
            .copied()
            .find(|s| s.name == "horizon-history")
            .unwrap();
        assert_eq!(
            theme::expanded_window_size_for_state(
                horizon_overview.skin,
                horizon_overview.tab == ActiveTab::Live,
                spec_claude_extra_h(horizon_overview),
            ),
            (804, 316)
        );
        assert_eq!(
            theme::expanded_window_size_for_state(
                horizon_history.skin,
                horizon_history.tab == ActiveTab::Live,
                spec_claude_extra_h(horizon_history),
            ),
            (804, 520)
        );
        assert!(shot_is_resize_step(horizon_overview, horizon_history));

        let horizon_claude = ShotSpec {
            open_claude: true,
            ..horizon_overview
        };
        assert!(shot_is_resize_step(horizon_overview, horizon_claude));
        assert!(!shot_is_resize_step(
            SHOTS.iter().copied().find(|s| s.name == "history").unwrap(),
            SHOTS.iter().copied().find(|s| s.name == "network").unwrap(),
        ));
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
