#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod autostart;
mod claude;
mod daybook;
mod endsession;
mod format;
mod power;
mod procs;
mod selftest;
mod sensors;
mod session;
mod storage;
mod taskbar;
mod theme;
mod ui;

use claude::{ClaudeStatus, ConvoTurn};
use eframe::egui::{
    self, FontData, FontDefinitions, FontFamily, Key, Margin, Pos2, Rounding, Stroke, Vec2,
    ViewportCommand,
};
use format::format_de_price;
use i18n::t;
use power::{compute_with_monitor_factor, ComputedReading, RawSensorSample, Settings};
use selftest::apply_demo_system_data;
use sensors::{HardwareSampler, PortScanOpts, SysMonView};
use session::{SessionManager, SessionSummary, Spike};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use taskbar::{
    compute_window_rect, enforce_taskbar_overlay_style, spawn_taskbar_zorder_guardian,
    system_idle_seconds,
};
use theme::ThemePalette;

const WINDOW_TITLE: &str = "Strom-Widget";
const CREATE_NO_WINDOW: u32 = 0x08000000;
const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(350);
const MAX_PENDING_SAMPLES: usize = 6000;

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
    Name,
}

/// Single sample point used by `chart.rs` (both live and archived sessions).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartPoint {
    pub t: u64,
    pub w: f64,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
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

#[derive(Debug, Clone)]
struct BufferedSample {
    seq: u64,
    at_ms: u64,
    dt_s: f64,
    raw: RawSensorSample,
    net: (f64, f64),
    monitor_factor: f64,
}

/// Lightweight visual signature for the collapsed strip repaint gate.
/// Repaints are skipped while collapsed whenever this signature is unchanged or the display is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StripRepaintSig {
    pub watts_round: i64,
    pub cost_cents: i64,
    pub dur_min: u64,
    pub sys_sig: (u8, u8, u32, u32),
    pub alert_bits: u8,
}

fn rate_display_bucket(bytes_per_s: f64) -> u32 {
    if !bytes_per_s.is_finite() || bytes_per_s < 0.0 {
        return 0;
    }
    if bytes_per_s >= 1_048_576.0 {
        1_000_000u32.saturating_add(((bytes_per_s / 1_048_576.0) * 10.0).round() as u32)
    } else {
        (bytes_per_s / 1024.0).round().clamp(0.0, 999_999.0) as u32
    }
}

pub(crate) fn compute_strip_sig(
    reading: &ComputedReading,
    sys: &SysMonView,
    settings: &Settings,
    session_cost_ct: f64,
    dur_s: f64,
    unseen_spikes: usize,
) -> StripRepaintSig {
    let watts_round = if reading.watts.is_finite() {
        reading.watts.round() as i64
    } else {
        0
    };
    let cost_cents = if session_cost_ct.is_finite() {
        session_cost_ct.round() as i64
    } else {
        0
    };
    let dur_min = if dur_s.is_finite() && dur_s > 0.0 {
        (dur_s / 60.0).floor() as u64
    } else {
        0
    };
    let sys_sig = if settings.strip_shows_sys() {
        (
            sys.cpu.round().clamp(0.0, 100.0) as u8,
            sys.ram.round().clamp(0.0, 100.0) as u8,
            rate_display_bucket(sys.down),
            rate_display_bucket(sys.up),
        )
    } else {
        (0, 0, 0, 0)
    };
    let mut alert_bits = 0u8;
    if settings.high_watt_alert_w > 0.0 && reading.watts >= settings.high_watt_alert_w {
        alert_bits |= 1;
    }
    if reading.battery.on_battery {
        alert_bits |= 2;
    }
    if unseen_spikes > 0 {
        alert_bits |= 4;
    }
    StripRepaintSig {
        watts_round,
        cost_cents,
        dur_min,
        sys_sig,
        alert_bits,
    }
}

struct SharedSensorData {
    /// Monotonic sample generation counter (eliminates cadence drift & double integration).
    seq: u64,
    /// Chronological samples waiting for the UI thread (preserves energy accuracy when collapsed repaints are skipped).
    pending: VecDeque<BufferedSample>,
    sys: SysMonView,
    settings_snap: Settings,
    expanded: bool,
    /// True ONLY when expanded AND on the System tab (never while collapsed).
    ports_wanted: bool,
    /// Opt-in automatic safe HTTP probing while System tab is open (default false).
    auto_probe_web_uis: bool,
    /// One-shot manual trigger from the System tab "Scan Web UIs" button.
    scan_web_requested: bool,
    /// Lossless Condvar wakeup flag so expanding or switching tabs refreshes with 0 ms wait.
    wake_now: bool,
    /// Session metadata mirrored for collapsed repaint-signature evaluation.
    session_start_ms: u64,
    session_cost_ct: f64,
    pending_cost_ct: f64,
    unseen_spikes: usize,
    /// Detected active physical monitor names (`QueryDisplayConfig` / `EnumDisplayMonitors`).
    active_monitors: Vec<String>,
    /// Last rendered collapsed strip signature for repaint gating.
    last_strip_sig: Option<StripRepaintSig>,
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
    is_light: bool,
    is_brand: bool,
    today: chrono::NaiveDate,
    hour: u32,
}

struct StromWidgetApp {
    settings: Settings,
    session_mgr: SessionManager,
    reading: ComputedReading,
    has_real_reading: bool,
    sys_view: SysMonView,
    detected_monitors: Vec<String>,
    sensor_shared: Arc<Mutex<SharedSensorData>>,
    sensor_wake: Arc<Condvar>,
    last_sensor_seq: u64,

    // Debounced high-wattage alert (3 samples above threshold, 5% hysteresis)
    high_watt_streak: u8,
    high_watt_alert_active: bool,

    // Theme visuals synchronization tracker
    applied_theme_id: String,

    // UI state
    expanded: bool,
    grows_up: bool,
    active_tab: ActiveTab,
    chart_range_s: u64, // 900 (15m), 3600 (1h), 0 (Session)
    open_spike_idx: Option<usize>,
    show_all_ports: bool,

    // System tab filter, sort, scan feedback, and clipboard copy feedback
    sys_filter: String,
    proc_sort: ProcSort,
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
    settings_dirty_since: Option<Instant>,

    // Claude state
    claude_bar_open: bool,
    claude_input: String,
    claude_status: Arc<Mutex<ClaudeStatus>>,
    claude_history: Arc<Mutex<Vec<ConvoTurn>>>,

    // Window positioning & timing
    last_rect_sync: Option<Instant>,
    initial_style_applied: bool,
    // Strip drag inside the taskbar: (cursor x at start in physical px, offset at start)
    strip_drag: Option<(i32, i32)>,
    last_applied_rect: (i32, i32, i32, i32),
    z_state: Arc<AtomicU8>,
    sessions_cache: Vec<SessionSummary>,

    // Optional automated visual verification mode (--self-test-screenshots <dir>)
    self_test_dir: Option<String>,
    self_test_isolated_appdata: Option<PathBuf>,
    self_test_step: u32,
    self_test_timer: Instant,
    self_test_waiting: bool,
    self_test_scroll: Option<f32>,
    // --demo-data: frozen example readings/ports/history instead of this machine's
    demo_data: bool,
}

/// Applies or clears Windows EcoQoS (`PROCESS_POWER_THROTTLING_EXECUTION_SPEED`) on the current process.
fn set_eco_qos(enable: bool) {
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
        Self::configure_fonts(&cc.egui_ctx);
        let init_pal = ThemePalette::for_id(&settings.theme);
        theme::set_brand(theme::is_brand_theme(&settings.theme));
        theme::apply_egui_visuals(&cc.egui_ctx, &init_pal);
        let applied_theme_id = settings.theme.clone();

        let in_self_test = self_test_dir.is_some();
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
                taskbar::detect_active_monitors(),
                ComputedReading::placeholder(&settings),
                false,
                SysMonView::default(),
            )
        };

        let shared = Arc::new(Mutex::new(SharedSensorData {
            seq: 0,
            pending: VecDeque::with_capacity(8),
            sys: sys_view.clone(),
            settings_snap: settings.clone(),
            expanded: false,
            ports_wanted: false,
            auto_probe_web_uis: settings.auto_probe_web_uis,
            scan_web_requested: false,
            wake_now: false,
            session_start_ms: session_mgr.s.start,
            session_cost_ct: session_mgr.s.cost,
            pending_cost_ct: 0.0,
            unseen_spikes: 0,
            active_monitors: detected_monitors.clone(),
            last_strip_sig: None,
            // Trim working set once 5 s after launch.
            ws_trim_at: (!in_self_test).then(|| Instant::now() + Duration::from_secs(5)),
        }));
        let sensor_wake = Arc::new(Condvar::new());

        // Freeze hardware sampling completely in `--demo-data` mode so live sensors never leak.
        if !demo_data {
            let shared_bg = Arc::clone(&shared);
            let wake_bg = Arc::clone(&sensor_wake);
            let ctx_bg = cc.egui_ctx.clone();
            let _ = std::thread::Builder::new()
                .name("sampler".into())
                .spawn(move || {
                    let mut sampler = HardwareSampler::new(Some(Arc::clone(&wake_bg)));
                    let mut last_sample_inst: Option<Instant> = None;
                    let mut monitor_refresh_ticks: u64 = 0;

                    loop {
                        let (
                            settings_snap,
                            port_opts,
                            session_start_ms,
                            session_cost_ct,
                            pending_cost_ct,
                            unseen_spikes,
                            mut active_monitors,
                        ) = {
                            let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                            let scan_web_requested = std::mem::take(&mut guard.scan_web_requested);
                            let expanded = guard.expanded;
                            let ports_wanted = guard.ports_wanted && expanded;
                            (
                                guard.settings_snap.clone(),
                                PortScanOpts {
                                    ports_wanted,
                                    auto_probe_web_uis: guard.auto_probe_web_uis,
                                    scan_web_requested,
                                    expanded,
                                    strip_shows_sys: guard.settings_snap.strip_shows_sys(),
                                },
                                guard.session_start_ms,
                                guard.session_cost_ct,
                                guard.pending_cost_ct,
                                guard.unseen_spikes,
                                guard.active_monitors.clone(),
                            )
                        };

                        // Periodically refresh active physical display count (~54 s) or when expanding.
                        if monitor_refresh_ticks > 0
                            && (monitor_refresh_ticks.is_multiple_of(30) || port_opts.expanded)
                        {
                            active_monitors = taskbar::detect_active_monitors();
                        }
                        monitor_refresh_ticks += 1;

                        let mut raw = sampler.sample(settings_snap.sys_addon, port_opts);
                        if !active_monitors.is_empty() {
                            raw.active_monitor_count = Some(active_monitors.len());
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

                        let preview =
                            compute_with_monitor_factor(&raw, &settings_snap, monitor_factor);
                        let delta_cost_ct = if dt_s.is_finite() && dt_s > 0.0 && dt_s <= 10.0 {
                            (preview.watts * (dt_s / 3600.0) / 1000.0) * settings_snap.price_ct
                        } else {
                            0.0
                        };
                        let est_cost_ct = session_cost_ct + pending_cost_ct + delta_cost_ct;
                        let dur_s = (at_ms.saturating_sub(session_start_ms)) as f64 / 1000.0;
                        let net = if settings_snap.sys_addon {
                            (sampler.last_sys_view.down, sampler.last_sys_view.up)
                        } else {
                            (0.0, 0.0)
                        };
                        let strip_sig = compute_strip_sig(
                            &preview,
                            &sampler.last_sys_view,
                            &settings_snap,
                            est_cost_ct,
                            dur_s,
                            unseen_spikes,
                        );
                        let sys_snapshot = sampler.last_sys_view.clone();

                        let (should_repaint, do_ws_trim) = {
                            let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                            guard.seq = guard.seq.wrapping_add(1);
                            let seq = guard.seq;
                            if guard.pending.len() >= MAX_PENDING_SAMPLES {
                                guard.pending.pop_front();
                            }
                            guard.pending.push_back(BufferedSample {
                                seq,
                                at_ms,
                                dt_s,
                                raw,
                                net,
                                monitor_factor,
                            });
                            guard.pending_cost_ct += delta_cost_ct;
                            guard.sys = sys_snapshot;
                            guard.active_monitors = active_monitors;

                            let display_on =
                                endsession::display_power_state() != endsession::DISPLAY_OFF;
                            let repaint = if !display_on {
                                false
                            } else if guard.expanded {
                                true
                            } else if guard.last_strip_sig != Some(strip_sig) {
                                guard.last_strip_sig = Some(strip_sig);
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
                            (repaint, trim)
                        };

                        if do_ws_trim {
                            trim_working_set();
                        }
                        if should_repaint {
                            ctx_bg.request_repaint();
                        }

                        let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                        if !std::mem::take(&mut guard.wake_now) && !guard.scan_web_requested {
                            let _ = wake_bg.wait_timeout(guard, Duration::from_millis(1800));
                        }
                    }
                });
        }

        let init_z_bits = (if settings.pinned { 1 } else { 0 })
            | (if settings.placement == "taskbar" { 2 } else { 0 })
            | (if settings.taskbar_display == "secondary" {
                4
            } else {
                0
            });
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

        let sessions_cache = session_mgr.list_sessions(20);

        let mut active_summary = None;
        let mut summary_title = String::new();
        if let Some(rec) = session_mgr.recovered.clone() {
            active_summary = Some(rec);
            summary_title =
                t("Letzte Session (wiederhergestellt)", "Last session (restored)").to_string();
        }

        Self {
            settings,
            session_mgr,
            reading,
            has_real_reading,
            sys_view,
            detected_monitors,
            sensor_shared: shared,
            sensor_wake,
            last_sensor_seq: 0,
            high_watt_streak: 0,
            high_watt_alert_active: false,
            applied_theme_id,
            expanded: false,
            grows_up: true,
            active_tab: ActiveTab::Live,
            chart_range_s: 900,
            open_spike_idx: None,
            show_all_ports: true,
            sys_filter: String::new(),
            proc_sort: ProcSort::Ram,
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
            settings_dirty_since: None,
            claude_bar_open: false,
            claude_input: String::new(),
            claude_status: Arc::new(Mutex::new(ClaudeStatus::Idle)),
            claude_history: Arc::new(Mutex::new(Vec::new())),
            last_rect_sync: None,
            initial_style_applied: false,
            strip_drag: None,
            last_applied_rect: (0, 0, 0, 0),
            z_state,
            sessions_cache,
            self_test_dir,
            self_test_isolated_appdata,
            self_test_step: 0,
            self_test_timer: Instant::now(),
            self_test_waiting: false,
            self_test_scroll: None,
            demo_data,
        }
    }

    fn configure_fonts(ctx: &egui::Context) {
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

        let has_prop = load_first(
            "ui_prop",
            &["SegUIVar.ttf", "segoeui.ttf", "seguisb.ttf", "arial.ttf"],
        );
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

    fn mirror_settings_to_sampler(&self) {
        let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
        guard.settings_snap = self.settings.clone();
        guard.auto_probe_web_uis = self.settings.auto_probe_web_uis;
        // Invalidate cached strip signature so the next tick reflects changed price/PSU/monitors.
        guard.last_strip_sig = None;
    }

    pub(crate) fn sync_sensor_flags(&mut self, request_web_scan: bool) {
        let want_ports = self.expanded && self.active_tab == ActiveTab::System;
        let wake_needed = {
            let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
            let opened_panel = self.expanded && !guard.expanded;
            let opened_sys = want_ports && !guard.ports_wanted;
            guard.expanded = self.expanded;
            guard.settings_snap = self.settings.clone();
            guard.ports_wanted = want_ports;
            guard.auto_probe_web_uis = self.settings.auto_probe_web_uis;
            if request_web_scan {
                guard.scan_web_requested = true;
            }
            let wake = opened_panel || opened_sys || request_web_scan;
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

    /// Changes the taskbar offset from the settings page (buttons), clamped to the taskbar.
    fn nudge_taskbar_offset(&mut self, ctx: &egui::Context, value: i32) {
        let scale = ctx.pixels_per_point().max(1.0);
        let (cw, _) = self.compact_dimensions();
        self.settings.taskbar_offset_x = taskbar::clamp_taskbar_offset(
            value,
            cw,
            scale,
            self.settings.taskbar_display == "secondary",
        );
        self.save_settings_now();
        self.sync_window_geometry(ctx, true);
    }

    fn compact_dimensions(&self) -> (i32, i32) {
        if self.settings.placement == "taskbar" {
            (self.settings.taskbar_strip_width(), 42)
        } else {
            let (base_w, base_h, sys_h) = if self.settings.size == "m" {
                (320, 68, 22)
            } else {
                (232, 48, 18)
            };
            let h = base_h + if self.settings.strip_shows_sys() { sys_h } else { 0 };
            (base_w, h)
        }
    }

    fn expanded_dimensions(&self) -> (i32, i32) {
        (456, 800)
    }

    fn sync_window_geometry(&mut self, ctx: &egui::Context, force: bool) {
        if !force
            && self
                .last_rect_sync
                .is_some_and(|t| t.elapsed() < Duration::from_millis(450))
        {
            return;
        }
        self.last_rect_sync = Some(Instant::now());

        let scale = ctx.pixels_per_point().max(1.0);
        let (cw, ch) = self.compact_dimensions();
        let (ew, eh) = self.expanded_dimensions();

        let (x, y, w, h, grows_up) = compute_window_rect(
            &self.settings.placement,
            self.expanded,
            cw,
            ch,
            ew,
            eh,
            self.settings.taskbar_offset_x,
            scale,
            self.settings.taskbar_display == "secondary",
        );
        self.grows_up = grows_up;

        let in_taskbar = self.settings.placement == "taskbar";
        let on_secondary = self.settings.taskbar_display == "secondary";
        let z_bits = (if self.settings.pinned { 1 } else { 0 })
            | (if in_taskbar { 2 } else { 0 })
            | (if on_secondary { 4 } else { 0 });
        self.z_state.store(z_bits, Ordering::Relaxed);

        let target_i = (
            (x * 10.0) as i32,
            (y * 10.0) as i32,
            (w * 10.0) as i32,
            (h * 10.0) as i32,
        );
        if force || target_i != self.last_applied_rect {
            self.last_applied_rect = target_i;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(w, h)));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(x, y)));
        }

        // Apply Win32 overlay styles / FindWindowW ONLY once at launch (until HWND exists)
        // and on explicit geometry transitions (`force == true`), never on periodic polling.
        if force || !self.initial_style_applied {
            if enforce_taskbar_overlay_style(
                WINDOW_TITLE,
                self.settings.pinned,
                in_taskbar,
                on_secondary,
            ) {
                self.initial_style_applied = true;
            }
            taskbar::notify_zguard_dirty();
        }
    }

    fn poll_sensors(&mut self) {
        if self.demo_data {
            return;
        }
        let (drained, new_seq) = {
            let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
            if guard.seq == self.last_sensor_seq && guard.pending.is_empty() {
                return;
            }
            let seq = guard.seq;
            let samples: Vec<BufferedSample> = guard.pending.drain(..).collect();
            guard.pending_cost_ct = 0.0;
            self.sys_view = guard.sys.clone();
            if self.detected_monitors != guard.active_monitors {
                self.detected_monitors = guard.active_monitors.clone();
            }
            if self.demo_data {
                apply_demo_system_data(&mut self.sys_view);
            }
            (samples, seq)
        };

        for sample in drained {
            if sample.seq <= self.last_sensor_seq {
                continue;
            }
            self.last_sensor_seq = sample.seq;

            // Woken from sleep: close the session before sleep at its last sample.
            if self.has_real_reading
                && endsession::woke_from_sleep(self.session_mgr.last_sample(), sample.at_ms)
            {
                self.session_mgr.split_after_sleep();
                self.sessions_cache = self.session_mgr.list_sessions(self.sessions_shown);
            }

            self.reading =
                compute_with_monitor_factor(&sample.raw, &self.settings, sample.monitor_factor);
            self.has_real_reading = true;
            step_high_watt_alert(
                self.reading.watts,
                self.settings.high_watt_alert_w,
                &mut self.high_watt_streak,
                &mut self.high_watt_alert_active,
            );
            if self.demo_data {
                self.reading.fg = Some("VS Code".to_string());
            }
            self.session_mgr.add_with_timing(
                &self.reading,
                self.settings.price_ct,
                sample.net,
                sample.at_ms,
                sample.dt_s,
            );
        }

        if new_seq > self.last_sensor_seq {
            self.last_sensor_seq = new_seq;
        }

        // Mirror updated session state back to sampler for collapsed repaint-signature checks.
        let mut guard = self.sensor_shared.lock().unwrap_or_else(|e| e.into_inner());
        guard.session_start_ms = self.session_mgr.s.start;
        guard.session_cost_ct = self.session_mgr.s.cost;
        guard.unseen_spikes = self.session_mgr.unseen();
    }

    fn toggle_expand(&mut self, ctx: &egui::Context, want: Option<bool>) {
        let was_expanded = self.expanded;
        let next = want.unwrap_or(!self.expanded);
        if !next {
            self.session_mgr.mark_seen();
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
            guard.unseen_spikes = self.session_mgr.unseen();
        }

        if self.expanded {
            self.sessions_cache = self.session_mgr.list_sessions(self.sessions_shown);
        }
        self.sync_sensor_flags(false);
        self.sync_window_geometry(ctx, true);
    }

    /// Switches active tab cleanly, flushing settings and clearing transient summary state.
    pub(crate) fn switch_tab(&mut self, tab_id: ActiveTab) {
        if self.active_tab == ActiveTab::Settings && tab_id != ActiveTab::Settings {
            self.flush_settings_if_dirty(true);
        }
        if self.active_tab == ActiveTab::Summary && tab_id != ActiveTab::Summary {
            self.frozen_chart = None;
            self.summary_fresh = false;
        }
        self.active_tab = tab_id;
        if tab_id == ActiveTab::Sessions {
            self.sessions_cache = self.session_mgr.list_sessions(self.sessions_shown);
        }
        if tab_id == ActiveTab::Spikes {
            self.session_mgr.mark_seen();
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

        if !text_focused && ctx.input(|i| i.key_pressed(Key::Escape)) {
            let mut closed_claude = false;
            {
                let mut st = self.claude_status.lock().unwrap_or_else(|e| e.into_inner());
                if !matches!(*st, ClaudeStatus::Idle) {
                    claude::cancel_active();
                    *st = ClaudeStatus::Idle;
                    closed_claude = true;
                }
            }
            if !closed_claude && self.claude_bar_open {
                self.claude_bar_open = false;
                closed_claude = true;
            }
            if !closed_claude && self.expanded {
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
        let dur_s =
            (self.session_mgr.s.last.saturating_sub(self.session_mgr.s.start)) as f64 / 1000.0;
        let summary = if dur_s >= 5.0 && self.session_mgr.s.wh > 0.0001 {
            let sum = self.session_mgr.finalize(t("Gute Nacht", "Good night"));
            self.settings.pending_summary_id = Some(sum.id.clone());
            self.save_settings_now();
            Some(sum)
        } else {
            None
        };
        self.session_mgr.reset();
        self.sessions_cache = self.session_mgr.list_sessions(self.sessions_shown);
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
        if self.self_test_dir.is_none() {
            self.flush_settings_if_dirty(true);
            self.session_mgr.end_on_quit();
        } else {
            selftest::cleanup_isolated_appdata(&self.self_test_isolated_appdata);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_sensors();
        self.flush_settings_if_dirty(false);
        if self.settings_dirty_since.is_some() {
            ctx.request_repaint_after(SETTINGS_DEBOUNCE);
        }
        self.sync_window_geometry(ctx, false);

        // Alt+F4 or a close from outside: flush settings and archive session cleanly.
        if ctx.input(|i| i.viewport().close_requested()) && self.self_test_dir.is_none() {
            self.flush_settings_if_dirty(true);
            self.session_mgr.end_on_quit();
        }

        self.handle_keyboard_shortcuts(ctx);

        // Keep high-wattage alert synchronized immediately if user clears or raises the threshold.
        if self.settings.high_watt_alert_w <= 0.0 {
            self.high_watt_streak = 0;
            self.high_watt_alert_active = false;
        }

        let pal = ThemePalette::for_id(&self.settings.theme);
        theme::set_brand(theme::is_brand_theme(&self.settings.theme));
        if self.applied_theme_id != self.settings.theme {
            theme::apply_egui_visuals(ctx, &pal);
            self.applied_theme_id = self.settings.theme.clone();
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
                10.0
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

        self.handle_self_test(ctx);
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
                // Intentionally kept open until process exit so the named mutex remains held.
                true
            }
        }
        Err(_) => true,
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut self_test_dir: Option<String> = None;
    let mut demo_data = false;
    // --zoom 2: render everything at 2x (sharper screenshots)
    let mut zoom: Option<f32> = None;
    for i in 0..args.len() {
        if args[i] == "--self-test-screenshots" && i + 1 < args.len() {
            self_test_dir = Some(args[i + 1].clone());
        }
        if args[i] == "--demo-data" {
            demo_data = true;
        }
        if args[i] == "--zoom" && i + 1 < args.len() {
            zoom = args[i + 1].parse::<f32>().ok().map(|z| z.clamp(1.0, 4.0));
        }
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
    if self_test_dir.is_none() {
        settings.autostart = autostart::is_enabled();
    }
    i18n::set_en(settings.lang == "en");
    i18n::set_usd(settings.currency == "USD");
    let (cw, ch) = if settings.placement == "taskbar" {
        (settings.taskbar_strip_width() as f32, 42.0)
    } else {
        (232.0, 64.0)
    };
    let (ix, iy, iw, ih, _) = compute_window_rect(
        &settings.placement,
        false,
        cw as i32,
        ch as i32,
        456,
        800,
        settings.taskbar_offset_x,
        1.0,
        settings.taskbar_display == "secondary",
    );

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(WINDOW_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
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
            strip_sys: false,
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

        // Identical rounded watts, cents, minute -> equal signature (skip repaint!)
        let s1 = compute_strip_sig(&r1, &sys_idle, &settings, 15.2, 125.0, 0);
        let s2 = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0);
        assert_eq!(s1, s2);

        // Changing watts by >= 1 W triggers repaint
        r2.watts = 143.1;
        let s3 = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0);
        assert_ne!(s1, s3);

        // High-watt alert bit flips when crossing threshold
        r2.watts = 305.0;
        let s_alert = compute_strip_sig(&r2, &sys_idle, &settings, 15.4, 150.0, 0);
        assert_eq!(s_alert.alert_bits & 1, 1);

        // With strip_sys enabled, tiny <512 B/s noise stays 0 KB/s, while KB/s change triggers repaint
        settings.strip_sys = true;
        let sys_noise = SysMonView {
            cpu: 12.4,
            ram: 44.1,
            down: 300.0, // still rounds to 0 KB/s
            up: 200.0,
            ..Default::default()
        };
        let a = compute_strip_sig(&r1, &sys_idle, &settings, 15.2, 125.0, 0);
        let b = compute_strip_sig(&r1, &sys_noise, &settings, 15.2, 125.0, 0);
        assert_eq!(a, b);

        let sys_active = SysMonView {
            cpu: 12.4,
            ram: 44.1,
            down: 16_384.0, // 16 KB/s
            up: 200.0,
            ..Default::default()
        };
        let c = compute_strip_sig(&r1, &sys_active, &settings, 15.2, 125.0, 0);
        assert_ne!(a, c);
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
}
