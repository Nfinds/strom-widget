// Power model & Settings: turns raw readings into wall-socket watts, two ways.
//   measured:  CPU package from RAPL + GPU board power from NVML
//   estimated: CPU and GPU derived from utilisation only
// Both add the same rest-of-system and monitor estimate and divide by PSU efficiency.

use crate::storage;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorConfig {
    pub name: String,
    pub w: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SavedBounds {
    pub x: i32,
    pub y: i32,
}

/// Opt-in local LAN smart-plug configuration for true wall-socket power readings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SmartPlugConfig {
    pub enabled: bool,
    /// `"shelly_gen2"` (Shelly Plus / Pro / Gen2 / Gen3) or `"tasmota"`.
    pub kind: String,
    /// Private LAN IPv4 (e.g. `"192.168.1.50"`) or `.local` mDNS hostname, optional `:port`.
    pub host: String,
    /// True when monitors share the same smart plug as the PC (default true).
    #[serde(default = "default_true")]
    pub includes_monitors: bool,
}

impl Default for SmartPlugConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            kind: "shelly_gen2".to_string(),
            host: String::new(),
            includes_monitors: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub price_ct: f64,
    pub mode: String, // "measured" | "estimated"
    pub rest_w: f64,
    pub psu_w: f64,
    pub monitors: Vec<MonitorConfig>,
    pub monitors_off_after_idle: bool,
    pub cpu_idle_w: f64,
    pub cpu_max_w: f64,
    pub gpu_idle_w: f64,
    pub gpu_max_w: f64,
    pub pinned: bool,
    pub placement: String, // "taskbar" | "tr" | "tc" | "br" | "custom"
    pub autostart: bool,
    pub opacity: u8,
    pub theme: String,
    pub sys_addon: bool,
    /// Legacy combined system-in-strip flag (retained for JSON backwards compatibility;
    /// kept in sync with `strip_cpu_ram || strip_net`).
    #[serde(default = "default_true")]
    pub strip_sys: bool,
    /// Show running cost (`ct/h`) + session total in the collapsed taskbar strip.
    #[serde(default = "default_true")]
    pub strip_cost: bool,
    /// Show stacked `CPU %` and `RAM %` in the collapsed taskbar strip (requires `sys_addon`).
    #[serde(default = "default_true")]
    pub strip_cpu_ram: bool,
    /// Show `GPU %` pill in the collapsed taskbar strip (requires `sys_addon`).
    #[serde(default = "default_true")]
    pub strip_gpu: bool,
    /// Show `Disk` throughput pill in the collapsed taskbar strip (requires `sys_addon`).
    #[serde(default = "default_true")]
    pub strip_disk: bool,
    /// Show stacked Download (`↓`) and Upload (`↑`) in the collapsed taskbar strip (requires `sys_addon`).
    #[serde(default = "default_true")]
    pub strip_net: bool,
    /// Show optional 45-second mini watt curve next to the wattage in the collapsed taskbar strip.
    #[serde(default)]
    pub strip_sparkline: bool,
    /// Taskbar strip & telemetry sampling interval in milliseconds (500..=5000, default 1000 ms).
    #[serde(default = "default_strip_interval_ms")]
    pub strip_interval_ms: u64,
    /// Taskbar pill contrast palette mode: `"auto"` (Win11 Registry sync) | `"dark"` | `"light"`.
    #[serde(default = "default_strip_theme_mode")]
    pub strip_theme_mode: String,
    /// Monthly budget in euros/dollars; 0 = no budget.
    #[serde(default)]
    pub monthly_budget: f64,
    pub size: String, // "xs" | "m"
    #[serde(default = "default_lang")]
    pub lang: String, // "de" | "en"
    #[serde(default = "default_currency")]
    pub currency: String, // "EUR" | "USD"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<SavedBounds>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_id: Option<u64>,
    #[serde(default = "default_taskbar_offset")]
    pub taskbar_offset_x: i32,
    /// Automatically dock the taskbar strip into the widest free taskbar zone (Win11 centered-aware).
    /// Set to `false` automatically when the user manually drags or nudges the strip.
    #[serde(default = "default_true")]
    pub strip_auto_pos: bool,
    /// Which taskbar the strip docks into: "secondary" (second screen) or "primary".
    #[serde(default = "default_taskbar_display")]
    pub taskbar_display: String,
    /// Design generation the settings were last saved with (retained for JSON backwards compatibility).
    #[serde(default)]
    pub design_v: u32,
    /// Opt-in automatic HTTP probing for local web UIs while the System tab is open.
    /// Defaults to `false` (OAuth-safe: zero unsolicited packets to local ports).
    #[serde(default)]
    pub auto_probe_web_uis: bool,
    /// 80 PLUS PSU efficiency profile ("standard" | "bronze" | "silver" | "gold" | "platinum" | "titanium" | "adapter").
    #[serde(default = "default_psu_rating")]
    pub psu_rating: String,
    /// Optional high-wattage alert threshold in watts (0.0 = disabled).
    #[serde(default)]
    pub high_watt_alert_w: f64,
    /// Optional 1-click elevated mode via Windows Task Scheduler (`\Strom-Widget\Elevated`).
    /// Default `false` (100% Zero-Admin). When enabled, unlocks ETW per-app network rates & all icons.
    #[serde(default)]
    pub admin_mode: bool,
    /// Opt-in local LAN Smart Plug hook for true wall-socket wattage (default OFF).
    #[serde(default)]
    pub smart_plug: SmartPlugConfig,
}

/// Supported PSU efficiency rating identifiers.
pub const PSU_RATINGS: &[&str] = &[
    "standard",
    "bronze",
    "silver",
    "gold",
    "platinum",
    "titanium",
    "adapter",
];

pub fn normalize_psu_rating(rating: &str) -> &'static str {
    for &r in PSU_RATINGS {
        if rating.eq_ignore_ascii_case(r) {
            return r;
        }
    }
    "gold"
}

fn default_true() -> bool {
    true
}

fn default_psu_rating() -> String {
    "gold".to_string()
}

fn default_strip_interval_ms() -> u64 {
    1000
}

fn default_strip_theme_mode() -> String {
    "auto".to_string()
}

/// Version 5 is the native Win32 pill strip + Zero-Admin multi-vendor telemetry architecture (v2.5).
pub const DESIGN_V: u32 = 5;

fn default_currency() -> String {
    crate::i18n::system_default_currency().to_string()
}

fn default_lang() -> String {
    crate::i18n::system_default_lang().to_string()
}

fn default_taskbar_offset() -> i32 {
    0
}

fn default_taskbar_display() -> String {
    "primary".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            price_ct: 35.0,
            mode: "measured".to_string(),
            rest_w: 35.0,
            psu_w: 750.0,
            monitors: vec![MonitorConfig {
                name: "Monitor 1".to_string(),
                w: 30.0,
            }],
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
            design_v: DESIGN_V,
            sys_addon: true,
            strip_sys: true,
            strip_cost: true,
            strip_cpu_ram: true,
            strip_gpu: true,
            strip_disk: true,
            strip_net: true,
            strip_sparkline: false,
            strip_interval_ms: default_strip_interval_ms(),
            strip_theme_mode: default_strip_theme_mode(),
            monthly_budget: 0.0,
            size: "xs".to_string(),
            lang: default_lang(),
            currency: default_currency(),
            bounds: None,
            display_id: None,
            taskbar_offset_x: 0,
            strip_auto_pos: true,
            taskbar_display: default_taskbar_display(),
            auto_probe_web_uis: false,
            psu_rating: default_psu_rating(),
            high_watt_alert_w: 0.0,
            admin_mode: false,
            smart_plug: SmartPlugConfig::default(),
        }
    }
}

impl Settings {
    pub fn app_data_dir() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("Strom-Widget")
        } else {
            PathBuf::from(".").join("Strom-Widget-Data")
        }
    }

    /// Resolved modular elements for the collapsed taskbar strip (respecting `sys_addon`).
    pub fn strip_modules(&self) -> crate::theme::StripModules {
        crate::theme::StripModules {
            sparkline: self.strip_sparkline,
            cost: self.strip_cost,
            cpu_ram: self.sys_addon && self.strip_cpu_ram,
            gpu: self.sys_addon && self.strip_gpu,
            disk: self.sys_addon && self.strip_disk,
            net: self.sys_addon && self.strip_net,
        }
    }

    /// Whether the collapsed strip needs background CPU/RAM/GPU/Disk/network telemetry polling.
    pub fn strip_shows_sys(&self) -> bool {
        self.sys_addon && (self.strip_cpu_ram || self.strip_gpu || self.strip_disk || self.strip_net)
    }

    /// Applies one of the 3 named taskbar strip presets (`"all"`, `"compact"`, `"minimal"`).
    pub fn apply_strip_preset(&mut self, preset: &str) {
        match preset {
            "minimal" => {
                self.strip_cost = true;
                self.strip_cpu_ram = false;
                self.strip_gpu = false;
                self.strip_disk = false;
                self.strip_net = false;
                self.strip_sparkline = false;
            }
            "compact" => {
                self.strip_cost = true;
                self.strip_cpu_ram = true;
                self.strip_gpu = false;
                self.strip_disk = false;
                self.strip_net = true;
                self.strip_sparkline = false;
            }
            _ => {
                self.strip_cost = true;
                self.strip_cpu_ram = true;
                self.strip_gpu = true;
                self.strip_disk = true;
                self.strip_net = true;
                self.strip_sparkline = false;
            }
        }
        self.strip_sys = self.strip_cpu_ram || self.strip_gpu || self.strip_disk || self.strip_net;
    }

    /// Returns the matching named preset ID if toggles exactly match one of the presets.
    pub fn strip_preset_name(&self) -> Option<&'static str> {
        if self.strip_sparkline || !self.strip_cost {
            return None;
        }
        match (self.strip_cpu_ram, self.strip_gpu, self.strip_disk, self.strip_net) {
            (true, true, true, true) => Some("all"),
            (true, false, false, true) => Some("compact"),
            (false, false, false, false) => Some("minimal"),
            _ => None,
        }
    }

    /// Width of the strip docked in the taskbar (points), computed dynamically from active modules.
    pub fn taskbar_strip_width(&self) -> i32 {
        crate::theme::strip_window_width(&self.theme, self.size == "m", self.strip_modules())
    }

    pub fn load() -> Self {
        Self::load_from(&Self::app_data_dir())
    }

    pub fn load_from(dir: &Path) -> Self {
        let file = dir.join("settings.json");
        match storage::read_json_with_fallback::<serde_json::Value>(&file) {
            Ok(Some(mut parsed)) => Self::from_json_value(&mut parsed),
            _ => Self::default(),
        }
    }

    /// Strictly read-only variant of `load_from` (never creates `.corrupt` / `.tmp` files).
    #[allow(dead_code)]
    pub fn load_from_readonly(dir: &Path) -> Self {
        let file = dir.join("settings.json");
        match storage::read_json_readonly::<serde_json::Value>(&file) {
            Ok(Some(mut parsed)) => Self::from_json_value(&mut parsed),
            _ => Self::default(),
        }
    }

    pub(crate) fn from_json_value(parsed: &mut serde_json::Value) -> Self {
        let mut s = Self::default();
        {
            if let Some(obj) = parsed.as_object_mut() {
                if let Some(v) = obj.get("priceCt").and_then(|x| x.as_f64()).filter(|v| v.is_finite() && *v > 0.0) {
                    s.price_ct = v.clamp(0.01, 500.0);
                }
                if let Some(v) = obj.get("mode").and_then(|x| x.as_str()) {
                    if v == "measured" || v == "estimated" {
                        s.mode = v.to_string();
                    }
                }
                if let Some(v) = obj.get("restW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.rest_w = v.clamp(0.0, 500.0);
                }
                if let Some(v) = obj.get("psuW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.psu_w = v.clamp(50.0, 3000.0);
                }
                if let Some(arr) = obj.get("monitors").and_then(|x| x.as_array()) {
                    let mut mons = Vec::new();
                    for m in arr {
                        if let (Some(n), Some(w)) = (
                            m.get("name").and_then(|x| x.as_str()),
                            m.get("w").and_then(|x| x.as_f64()).filter(|v| v.is_finite()),
                        ) {
                            mons.push(MonitorConfig {
                                name: n.to_string(),
                                w: w.clamp(0.0, 500.0),
                            });
                        }
                    }
                    if !mons.is_empty() {
                        s.monitors = mons;
                    }
                }
                if let Some(v) = obj.get("monitorsOffAfterIdle").and_then(|x| x.as_bool()) {
                    s.monitors_off_after_idle = v;
                }
                if let Some(v) = obj.get("cpuIdleW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.cpu_idle_w = v.clamp(0.0, 1000.0);
                }
                if let Some(v) = obj.get("cpuMaxW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.cpu_max_w = v.clamp(0.0, 1000.0);
                }
                if s.cpu_idle_w > s.cpu_max_w {
                    std::mem::swap(&mut s.cpu_idle_w, &mut s.cpu_max_w);
                }
                if let Some(v) = obj.get("gpuIdleW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.gpu_idle_w = v.clamp(0.0, 1500.0);
                }
                if let Some(v) = obj.get("gpuMaxW").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.gpu_max_w = v.clamp(0.0, 1500.0);
                }
                if s.gpu_idle_w > s.gpu_max_w {
                    std::mem::swap(&mut s.gpu_idle_w, &mut s.gpu_max_w);
                }
                if let Some(v) = obj.get("pinned").and_then(|x| x.as_bool()) {
                    s.pinned = v;
                }
                if let Some(v) = obj.get("placement").and_then(|x| x.as_str()) {
                    // Upgrade legacy "custom" or old placements to "taskbar" if not explicitly changed in Rust,
                    // or preserve if valid. Default is "taskbar".
                    if v == "taskbar" || v == "tr" || v == "tc" || v == "br" {
                        s.placement = v.to_string();
                    } else {
                        s.placement = "taskbar".to_string();
                    }
                }
                if let Some(v) = obj.get("autostart").and_then(|x| x.as_bool()) {
                    s.autostart = v;
                }
                if let Some(v) = obj.get("opacity").and_then(|x| x.as_u64()) {
                    s.opacity = v.clamp(35, 100) as u8;
                }
                if let Some(v) = obj.get("theme").and_then(|x| x.as_str()) {
                    s.theme = crate::theme::normalize_theme_id(v).to_string();
                }
                if let Some(v) = obj.get("sysAddon").and_then(|x| x.as_bool()) {
                    s.sys_addon = v;
                }
                if let Some(v) = obj.get("stripSys").and_then(|x| x.as_bool()) {
                    s.strip_sys = v;
                }
                if let Some(v) = obj.get("stripCost").and_then(|x| x.as_bool()) {
                    s.strip_cost = v;
                }
                if let Some(v) = obj.get("stripCpuRam").and_then(|x| x.as_bool()) {
                    s.strip_cpu_ram = v;
                }
                if let Some(v) = obj.get("stripNet").and_then(|x| x.as_bool()) {
                    s.strip_net = v;
                }
                if let Some(v) = obj.get("stripGpu").and_then(|x| x.as_bool()) {
                    s.strip_gpu = v;
                } else if obj.get("stripCpuRam").is_some() || obj.get("stripNet").is_some() {
                    // Preserve minimal v4 configs where the user turned off both CPU/RAM and Net.
                    s.strip_gpu = s.strip_cpu_ram || s.strip_net;
                }
                if let Some(v) = obj.get("stripDisk").and_then(|x| x.as_bool()) {
                    s.strip_disk = v;
                } else if obj.get("stripCpuRam").is_some()
                    || obj.get("stripGpu").is_some()
                    || obj.get("stripNet").is_some()
                {
                    // Auto-enable Disk for All-in-One users while preserving Compact/Minimal widths.
                    s.strip_disk = s.strip_cpu_ram && s.strip_gpu && s.strip_net;
                }
                if let Some(v) = obj.get("stripSparkline").and_then(|x| x.as_bool()) {
                    s.strip_sparkline = v;
                }
                if let Some(v) = obj.get("stripIntervalMs").and_then(|x| x.as_u64()) {
                    s.strip_interval_ms = v.clamp(500, 5000);
                }
                if let Some(v) = obj.get("stripThemeMode").and_then(|x| x.as_str()) {
                    s.strip_theme_mode = match v {
                        "dark" | "light" | "auto" => v.to_string(),
                        _ => "auto".to_string(),
                    };
                }
                s.strip_sys = s.strip_cpu_ram || s.strip_gpu || s.strip_disk || s.strip_net;
                if let Some(v) = obj.get("monthlyBudget").and_then(|x| x.as_f64()).filter(|v| v.is_finite()) {
                    s.monthly_budget = v.clamp(0.0, 100_000.0);
                }
                if let Some(v) = obj.get("size").and_then(|x| x.as_str()) {
                    s.size = v.to_string();
                }
                if let Some(v) = obj.get("currency").and_then(|x| x.as_str()) {
                    s.currency = if v == "USD" { "USD" } else { "EUR" }.to_string();
                }
                if let Some(v) = obj.get("lang").and_then(|x| x.as_str()) {
                    s.lang = if v == "de" { "de" } else { "en" }.to_string();
                }
                if let Some(v) = obj.get("taskbarOffsetX").and_then(|x| x.as_i64()) {
                    s.taskbar_offset_x = v.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                }
                if let Some(v) = obj.get("stripAutoPos").and_then(|x| x.as_bool()) {
                    s.strip_auto_pos = v;
                } else {
                    // v2.6.0 migration: enable smart centered auto-pos for default users (offset == 0),
                    // while preserving manually dragged offsets (offset != 0) without surprise jumps.
                    s.strip_auto_pos = s.taskbar_offset_x == 0;
                }
                if let Some(v) = obj.get("taskbarDisplay").and_then(|x| x.as_str()) {
                    s.taskbar_display = if v == "secondary" { "secondary" } else { "primary" }.to_string();
                }
                if let Some(b) = obj.get("bounds").and_then(|x| x.as_object()) {
                    if let (Some(x), Some(y)) = (
                        b.get("x").and_then(|v| v.as_i64()),
                        b.get("y").and_then(|v| v.as_i64()),
                    ) {
                        s.bounds = Some(SavedBounds {
                            x: x.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                            y: y.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                        });
                    }
                }
                if let Some(v) = obj.get("displayId").and_then(|x| x.as_u64()) {
                    s.display_id = Some(v);
                }
                if let Some(v) = obj.get("autoProbeWebUis").and_then(|x| x.as_bool()) {
                    s.auto_probe_web_uis = v;
                }
                if let Some(v) = obj.get("psuRating").and_then(|x| x.as_str()) {
                    s.psu_rating = normalize_psu_rating(v).to_string();
                }
                if let Some(v) = obj
                    .get("highWattAlertW")
                    .and_then(|x| x.as_f64())
                    .filter(|v| v.is_finite())
                {
                    s.high_watt_alert_w = v.clamp(0.0, 5000.0);
                }
                if let Some(v) = obj.get("adminMode").and_then(|x| x.as_bool()) {
                    s.admin_mode = v;
                }
                if let Some(sp) = obj.get("smartPlug").and_then(|x| x.as_object()) {
                    if let Some(v) = sp.get("enabled").and_then(|x| x.as_bool()) {
                        s.smart_plug.enabled = v;
                    }
                    if let Some(v) = sp.get("kind").and_then(|x| x.as_str()) {
                        s.smart_plug.kind = if v.eq_ignore_ascii_case("tasmota") {
                            "tasmota".to_string()
                        } else {
                            "shelly_gen2".to_string()
                        };
                    }
                    if let Some(v) = sp.get("host").and_then(|x| x.as_str()) {
                        s.smart_plug.host = v.trim().chars().take(253).collect();
                    }
                    if let Some(v) = sp.get("includesMonitors").and_then(|x| x.as_bool()) {
                        s.smart_plug.includes_monitors = v;
                    }
                }
            }
        }
        // Always normalize skin ID so legacy or unknown themes map cleanly to a valid Nativ+ skin.
        s.theme = crate::theme::normalize_theme_id(&s.theme).to_string();
        s
    }

    pub fn save(&self) {
        self.save_to(&Self::app_data_dir());
    }

    pub fn save_to(&self, dir: &Path) {
        let file = dir.join("settings.json");
        let _ = storage::atomic_write_json_pretty(&file, self);
    }
}

/// Standard 80 PLUS / adapter load fractions with realistic `<15%` low-load droop knees:
/// 2%, 5%, 10%, 15%, 20%, 50%, 100%.
const PSU_LOAD_POINTS: [f64; 7] = [0.02, 0.05, 0.10, 0.15, 0.20, 0.50, 1.00];

/// Returns the 7 efficiency anchor points `(2%, 5%, 10%, 15%, 20%, 50%, 100%)` for a PSU rating.
fn psu_curve_points(rating: &str) -> [f64; 7] {
    match normalize_psu_rating(rating) {
        "standard" => [0.52, 0.64, 0.72, 0.77, 0.80, 0.82, 0.80],
        "bronze" => [0.56, 0.69, 0.77, 0.82, 0.85, 0.88, 0.85],
        "silver" => [0.60, 0.72, 0.80, 0.84, 0.87, 0.90, 0.87],
        "platinum" => [0.68, 0.80, 0.86, 0.90, 0.92, 0.94, 0.90],
        "titanium" => [0.72, 0.84, 0.90, 0.92, 0.94, 0.96, 0.92],
        "adapter" => [0.72, 0.80, 0.85, 0.88, 0.89, 0.90, 0.88],
        _ => [0.64, 0.76, 0.83, 0.87, 0.89, 0.91, 0.88], // "gold" default
    }
}

/// Piecewise-linear PSU efficiency for a given DC load, PSU wattage rating, and 80 PLUS tier.
/// Includes realistic low-load drop below 2% (controller/standby overhead) and overload droop above 100%.
pub fn psu_efficiency_for(dc_w: f64, psu_w: f64, rating: &str) -> f64 {
    let dc = if dc_w.is_finite() { dc_w.max(0.0) } else { 0.0 };
    let cap = if psu_w.is_finite() && psu_w > 1.0 { psu_w } else { 750.0 };
    let f = dc / cap;
    let pts = psu_curve_points(rating);

    // Below 2% load: linear drop toward realistic standby controller efficiency floor.
    if f < PSU_LOAD_POINTS[0] {
        let e0 = (pts[0] - 0.14).max(0.38);
        let t = (f / PSU_LOAD_POINTS[0]).clamp(0.0, 1.0);
        return (e0 + t * (pts[0] - e0)).clamp(0.38, 0.99);
    }

    for i in 1..PSU_LOAD_POINTS.len() {
        let x0 = PSU_LOAD_POINTS[i - 1];
        let x1 = PSU_LOAD_POINTS[i];
        if f <= x1 {
            let t = (f - x0) / (x1 - x0);
            return (pts[i - 1] + t * (pts[i] - pts[i - 1])).clamp(0.38, 0.99);
        }
    }

    // Above 100% rated load: gentle thermal/saturation efficiency droop.
    (pts[6] - (f - 1.0) * 0.10).clamp(0.65, 0.99)
}

/// Accepts "35", "0,35", "35 ct", "0.35 €", "$0.17", "17¢": values below 2 are whole euros/dollars, otherwise cents.
pub fn parse_price(input: &str) -> Option<f64> {
    let cleaned = input.replace(',', ".");
    let mut num_str = String::new();
    let mut dot_seen = false;
    for ch in cleaned.chars() {
        if ch.is_ascii_digit() {
            num_str.push(ch);
        } else if ch == '.' && !dot_seen && !num_str.is_empty() {
            dot_seen = true;
            num_str.push(ch);
        } else if !num_str.is_empty() {
            break;
        }
    }
    let v: f64 = num_str.parse().ok()?;
    if v <= 0.0 || v > 300.0 {
        return None;
    }
    Some(if v < 2.0 { v * 100.0 } else { v })
}

/// Parses a monthly budget in whole currency units (euros/dollars).
/// Empty or "0" disables the budget (`Some(0.0)`). Never multiplies values < 2 by 100 and never
/// caps at 300 (unlike `parse_price`, which interprets cents/kWh).
pub fn parse_budget(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    if trimmed.starts_with('-') {
        return None;
    }
    let cleaned = trimmed.replace(',', ".");
    let mut num_str = String::new();
    let mut dot_seen = false;
    for ch in cleaned.chars() {
        if ch.is_ascii_digit() {
            num_str.push(ch);
        } else if ch == '.' && !dot_seen && !num_str.is_empty() {
            dot_seen = true;
            num_str.push(ch);
        } else if ch == '-' {
            return None;
        } else if !num_str.is_empty() {
            break;
        }
    }
    let v: f64 = num_str.parse().ok()?;
    if !v.is_finite() || v < 0.0 || v > 100_000.0 {
        return None;
    }
    Some(v)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartReading {
    pub w: f64,
    pub src: String, // "gem." | "gesch." | "aus"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartsBreakdown {
    pub cpu: PartReading,
    pub gpu: PartReading,
    pub rest: PartReading,
    pub psu: PartReading,
    pub mon: PartReading,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopProcSample {
    pub n: String,
    pub c: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CpuSource {
    RaplPackage,
    RaplCore,
    PowerMeter,
    #[default]
    Estimated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GpuSource {
    Nvml,
    Adl,
    Igcl,
    PdhEstimated,
    #[default]
    IdleOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryInfo {
    pub present: bool,
    pub on_battery: bool,
    /// Remaining charge percentage (0..=100), or None if unknown.
    pub percent: Option<u8>,
    /// Positive watts when discharging on battery; negative watts when charging on AC.
    pub rate_w: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawSensorSample {
    pub cpu_w: Option<f64>,
    pub util: f64,
    pub gpu_w: Option<f64>,
    pub gpu_util: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub rapl_available: bool,
    pub nv_available: bool,
    #[serde(default)]
    pub cpu_source: CpuSource,
    #[serde(default)]
    pub gpu_source: GpuSource,
    #[serde(default)]
    pub battery: BatteryInfo,
    #[serde(default)]
    pub active_monitor_count: Option<usize>,
    #[serde(default)]
    pub wall_w: Option<f64>,
    pub top: Vec<TopProcSample>,
    #[serde(default)]
    pub top_moment: Vec<crate::session::MomentApp>,
    pub fg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputedReading {
    pub watts: f64,
    pub measured_w: f64,
    pub estimated_w: f64,
    pub parts: PartsBreakdown,
    pub eff: f64,
    pub util: f64,
    pub gpu_util: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub rapl: bool,
    pub nv: bool,
    #[serde(default)]
    pub wall_measured: bool,
    #[serde(default)]
    pub cpu_source: CpuSource,
    #[serde(default)]
    pub gpu_source: GpuSource,
    #[serde(default)]
    pub battery: BatteryInfo,
    #[serde(default)]
    pub monitor_factor: f64,
    #[serde(default)]
    pub active_monitor_count: Option<usize>,
    pub top: Vec<TopProcSample>,
    #[serde(default)]
    pub top_moment: Vec<crate::session::MomentApp>,
    pub fg: Option<String>,
}

impl ComputedReading {
    /// Clean zero placeholder shown only for the few milliseconds before tick 0 finishes.
    pub fn placeholder(s: &Settings) -> Self {
        let zero_part = |src: &str| PartReading {
            w: 0.0,
            src: src.to_string(),
        };
        Self {
            watts: 0.0,
            measured_w: 0.0,
            estimated_w: 0.0,
            parts: PartsBreakdown {
                cpu: zero_part("gesch."),
                gpu: zero_part("gesch."),
                rest: zero_part("gesch."),
                psu: zero_part("gesch."),
                mon: zero_part("aus"),
            },
            eff: psu_efficiency_for(0.0, s.psu_w, &s.psu_rating),
            util: 0.0,
            gpu_util: None,
            gpu_temp: None,
            rapl: false,
            nv: false,
            wall_measured: false,
            cpu_source: CpuSource::Estimated,
            gpu_source: GpuSource::IdleOnly,
            battery: BatteryInfo::default(),
            monitor_factor: 1.0,
            active_monitor_count: None,
            top: Vec::new(),
            top_moment: Vec::new(),
            fg: None,
        }
    }
}

fn safe_bounds(a: f64, b: f64, def_lo: f64, def_hi: f64) -> (f64, f64) {
    let a = if a.is_finite() { a.max(0.0) } else { def_lo };
    let b = if b.is_finite() { b.max(0.0) } else { def_hi };
    (a.min(b), a.max(b))
}

/// Computes active monitor wattage respecting DPMS factor (`0.0` = Off, `0.5` = Dimmed, `1.0` = On)
/// and detected physical active display count (when > 0 and smaller than configured list).
pub fn effective_monitor_watts(
    monitors: &[MonitorConfig],
    active_count: Option<usize>,
    monitor_factor: f64,
) -> f64 {
    let factor = if monitor_factor.is_finite() {
        monitor_factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if factor <= 0.0 {
        return 0.0;
    }
    let limit = match active_count {
        Some(n) if n > 0 && n < monitors.len() => n,
        _ => monitors.len(),
    };
    let sum: f64 = monitors
        .iter()
        .take(limit)
        .map(|m| if m.w.is_finite() { m.w.max(0.0) } else { 0.0 })
        .sum();
    sum * factor
}

#[cfg(test)]
pub fn compute(raw: &RawSensorSample, s: &Settings, monitors_on: bool) -> ComputedReading {
    compute_with_monitor_factor(raw, s, if monitors_on { 1.0 } else { 0.0 })
}

pub fn compute_with_monitor_factor(
    raw: &RawSensorSample,
    s: &Settings,
    monitor_factor: f64,
) -> ComputedReading {
    let util = if raw.util.is_finite() {
        raw.util.clamp(0.0, 100.0)
    } else {
        0.0
    };
    let gpu_util = raw
        .gpu_util
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);

    let (cpu_lo, cpu_hi) = safe_bounds(s.cpu_idle_w, s.cpu_max_w, 30.0, 120.0);
    let (gpu_lo, gpu_hi) = safe_bounds(s.gpu_idle_w, s.gpu_max_w, 30.0, 250.0);
    // Concave boost-aware CPU power curve (fixes legacy /110.0 clamp bug).
    let cpu_est = (cpu_lo + (cpu_hi - cpu_lo) * (util / 100.0).clamp(0.0, 1.0).powf(0.75))
        .clamp(cpu_lo, cpu_hi);
    let gpu_est = (gpu_lo + (gpu_util / 100.0) * (gpu_hi - gpu_lo)).clamp(gpu_lo, gpu_hi);

    let factor = if monitor_factor.is_finite() {
        monitor_factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let monitors = effective_monitor_watts(&s.monitors, raw.active_monitor_count, factor);
    let rest_w = if s.rest_w.is_finite() {
        s.rest_w.max(0.0)
    } else {
        35.0
    };
    let psu_w = if s.psu_w.is_finite() && s.psu_w > 0.0 {
        s.psu_w
    } else {
        750.0
    };

    let cpu_meas = raw.cpu_w.filter(|v| v.is_finite() && *v >= 0.0);
    let gpu_meas = raw.gpu_w.filter(|v| v.is_finite() && *v >= 0.0);
    let bat_discharge_w = if raw.battery.on_battery {
        raw.battery
            .rate_w
            .filter(|v| v.is_finite() && *v > 0.1 && *v < 500.0)
    } else {
        None
    };

    let wall = |cpu: f64, gpu: f64| -> (f64, f64, f64, f64) {
        let dc = cpu + gpu + rest_w;
        if raw.battery.on_battery {
            // Running on battery bypasses ATX PSU conversion loss.
            (dc, 1.0, 0.0, dc + monitors)
        } else {
            let eff = psu_efficiency_for(dc, psu_w, &s.psu_rating);
            let loss = dc / eff - dc;
            let total = dc / eff + monitors;
            (dc, eff, loss, total)
        }
    };

    let (_est_dc, est_eff, est_loss, est_total) = wall(cpu_est, gpu_est);
    let (_meas_dc, mut meas_eff, mut meas_loss, mut meas_total) =
        wall(cpu_meas.unwrap_or(cpu_est), gpu_meas.unwrap_or(gpu_est));

    let use_meas = s.mode == "measured";
    let mut cpu_part = match cpu_meas {
        Some(w) if use_meas => PartReading {
            w,
            src: "gem.".to_string(),
        },
        _ => PartReading {
            w: cpu_est,
            src: "gesch.".to_string(),
        },
    };
    let mut gpu_part = match gpu_meas {
        Some(w) if use_meas => PartReading {
            w,
            src: "gem.".to_string(),
        },
        _ => PartReading {
            w: gpu_est,
            src: "gesch.".to_string(),
        },
    };
    let mut rest_part = PartReading {
        w: rest_w,
        src: "gesch.".to_string(),
    };
    let mut mon_part = PartReading {
        w: monitors,
        src: if factor > 0.0 && monitors > 0.0 {
            "gesch.".to_string()
        } else {
            "aus".to_string()
        },
    };

    // Measured battery discharge rate directly captures whole-system laptop draw
    // (including built-in screen and DC-DC regulation, bypassing ATX PSU losses).
    let mut wall_measured = false;
    if let Some(bat_w) = bat_discharge_w {
        meas_total = bat_w;
        meas_eff = 1.0;
        meas_loss = 0.0;
        if use_meas {
            // Cap component parts so the stacked bar never exceeds measured battery total.
            if cpu_part.w > bat_w {
                cpu_part.w = bat_w;
            }
            if gpu_part.w > (bat_w - cpu_part.w).max(0.0) {
                gpu_part.w = (bat_w - cpu_part.w).max(0.0);
            }
            rest_part = PartReading {
                w: (bat_w - cpu_part.w - gpu_part.w).max(0.0),
                src: "gem.".to_string(),
            };
            mon_part = PartReading {
                w: 0.0,
                src: "aus".to_string(),
            };
        }
    } else if use_meas && !raw.battery.on_battery {
        if let Some(wall_w) = raw
            .wall_w
            .filter(|v| v.is_finite() && (0.0..=4000.0).contains(v))
        {
            wall_measured = true;
            cpu_part.w = cpu_part.w.min(wall_w);
            gpu_part.w = gpu_part.w.min((wall_w - cpu_part.w).max(0.0));
            let rest_plus_psu = if s.smart_plug.includes_monitors {
                mon_part.w = mon_part.w.min((wall_w - cpu_part.w - gpu_part.w).max(0.0));
                meas_total = wall_w;
                (wall_w - cpu_part.w - gpu_part.w - mon_part.w).max(0.0)
            } else {
                meas_total = wall_w + mon_part.w;
                (wall_w - cpu_part.w - gpu_part.w).max(0.0)
            };
            let dc_ref = cpu_part.w + gpu_part.w + rest_w;
            let eff = psu_efficiency_for(dc_ref, psu_w, &s.psu_rating);
            meas_eff = eff;
            meas_loss = ((dc_ref / eff) - dc_ref).clamp(0.0, rest_plus_psu);
            rest_part = PartReading {
                w: (rest_plus_psu - meas_loss).max(0.0),
                src: "gem.".to_string(),
            };
        }
    }

    let (chosen_eff, chosen_loss, chosen_total) = if use_meas {
        (meas_eff, meas_loss, meas_total)
    } else {
        (est_eff, est_loss, est_total)
    };

    let effective_cpu_source = if cpu_meas.is_some() && use_meas {
        if raw.cpu_source != CpuSource::Estimated {
            raw.cpu_source
        } else if raw.rapl_available {
            CpuSource::RaplPackage
        } else {
            CpuSource::Estimated
        }
    } else {
        CpuSource::Estimated
    };
    let effective_gpu_source = if gpu_meas.is_some() && use_meas {
        match raw.gpu_source {
            GpuSource::Nvml | GpuSource::Adl | GpuSource::Igcl => raw.gpu_source,
            _ => GpuSource::Nvml,
        }
    } else if raw.gpu_util.is_some() {
        GpuSource::PdhEstimated
    } else {
        GpuSource::IdleOnly
    };

    ComputedReading {
        watts: chosen_total,
        measured_w: meas_total,
        estimated_w: est_total,
        parts: PartsBreakdown {
            cpu: cpu_part,
            gpu: gpu_part,
            rest: rest_part,
            psu: PartReading {
                w: chosen_loss,
                src: if raw.battery.on_battery {
                    "aus".to_string()
                } else {
                    "gesch.".to_string()
                },
            },
            mon: mon_part,
        },
        eff: chosen_eff,
        util,
        gpu_util: raw.gpu_util,
        gpu_temp: raw.gpu_temp,
        rapl: effective_cpu_source != CpuSource::Estimated,
        nv: matches!(
            effective_gpu_source,
            GpuSource::Nvml | GpuSource::Adl | GpuSource::Igcl
        ),
        wall_measured,
        cpu_source: effective_cpu_source,
        gpu_source: effective_gpu_source,
        battery: raw.battery,
        monitor_factor: factor,
        active_monitor_count: raw.active_monitor_count,
        top: raw.top.clone(),
        top_moment: raw.top_moment.clone(),
        fg: raw.fg.clone(),
    }
}

/// EU Energy Label efficiency class A..G
pub fn class_of(watts: f64) -> &'static str {
    if watts < 150.0 {
        "A"
    } else if watts < 250.0 {
        "B"
    } else if watts < 350.0 {
        "C"
    } else if watts < 450.0 {
        "D"
    } else if watts < 550.0 {
        "E"
    } else if watts < 650.0 {
        "F"
    } else {
        "G"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_budget_handles_small_large_and_comma_values() {
        assert_eq!(parse_budget(""), Some(0.0));
        assert_eq!(parse_budget("0"), Some(0.0));
        assert_eq!(parse_budget("1.50"), Some(1.50));
        assert_eq!(parse_budget("1,50 €"), Some(1.50));
        assert_eq!(parse_budget("500"), Some(500.0));
        assert_eq!(parse_budget("$1250.75"), Some(1250.75));
        assert_eq!(parse_budget("-10"), None);
        assert_eq!(parse_budget("abc"), None);
    }

    #[test]
    fn compute_does_not_panic_when_idle_exceeds_max_or_nan() {
        let s = Settings {
            cpu_idle_w: 200.0,
            cpu_max_w: 50.0,
            gpu_idle_w: 300.0,
            gpu_max_w: 20.0,
            ..Default::default()
        };
        let raw = RawSensorSample {
            cpu_w: Some(f64::NAN),
            util: f64::NAN,
            gpu_w: None,
            gpu_util: Some(f64::INFINITY),
            gpu_temp: None,
            rapl_available: true,
            nv_available: false,
            ..Default::default()
        };
        let r = compute(&raw, &s, true);
        assert!(r.watts.is_finite() && r.watts > 0.0);
        assert!(!r.rapl);
    }

    #[test]
    fn settings_backwards_compat_and_atomic_roundtrip() {
        let dir = std::env::temp_dir().join(format!("sw-settings-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // Legacy v2.2 settings.json without autoProbeWebUis
        let legacy = r#"{
            "priceCt": 32.5,
            "mode": "measured",
            "restW": 40.0,
            "psuW": 850.0,
            "monitors": [{"name": "Main", "w": 45.0}],
            "monitorsOffAfterIdle": true,
            "cpuIdleW": 120.0,
            "cpuMaxW": 30.0,
            "gpuIdleW": 25.0,
            "gpuMaxW": 280.0,
            "pinned": true,
            "placement": "taskbar",
            "autostart": false,
            "opacity": 90,
            "theme": "brand",
            "sysAddon": true,
            "stripSys": true,
            "monthlyBudget": 45.0,
            "size": "xs",
            "lang": "en",
            "currency": "EUR",
            "taskbarOffsetX": -30,
            "taskbarDisplay": "secondary",
            "designV": 3
        }"#;
        std::fs::write(dir.join("settings.json"), legacy).unwrap();
        let loaded = Settings::load_from(&dir);
        assert!((loaded.price_ct - 32.5).abs() < 1e-6);
        assert_eq!(loaded.taskbar_display, "secondary");
        assert_eq!(loaded.theme, "pulse");
        assert!(!loaded.auto_probe_web_uis);
        // Swapped cpuIdleW/cpuMaxW sanitized cleanly
        assert_eq!(loaded.cpu_idle_w, 30.0);
        assert_eq!(loaded.cpu_max_w, 120.0);
        // New v2.3 defaults applied cleanly to legacy settings.json
        assert_eq!(loaded.psu_rating, "gold");
        assert_eq!(loaded.high_watt_alert_w, 0.0);

        let mut updated = loaded.clone();
        updated.auto_probe_web_uis = true;
        updated.psu_rating = "titanium".to_string();
        updated.high_watt_alert_w = 450.0;
        updated.save_to(&dir);
        let reloaded = Settings::load_from(&dir);
        assert!(reloaded.auto_probe_web_uis);
        assert_eq!(reloaded.psu_rating, "titanium");
        assert_eq!(reloaded.high_watt_alert_w, 450.0);
        assert_eq!(reloaded.taskbar_offset_x, -30);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn psu_efficiency_curves_match_80_plus_tiers_and_bounds() {
        // Exact 50% load anchors
        assert!((psu_efficiency_for(500.0, 1000.0, "standard") - 0.82).abs() < 1e-6);
        assert!((psu_efficiency_for(500.0, 1000.0, "bronze") - 0.88).abs() < 1e-6);
        assert!((psu_efficiency_for(500.0, 1000.0, "silver") - 0.90).abs() < 1e-6);
        assert!((psu_efficiency_for(500.0, 1000.0, "gold") - 0.91).abs() < 1e-6);
        assert!((psu_efficiency_for(500.0, 1000.0, "platinum") - 0.94).abs() < 1e-6);
        assert!((psu_efficiency_for(500.0, 1000.0, "titanium") - 0.96).abs() < 1e-6);
        assert!((psu_efficiency_for(50.0, 100.0, "adapter") - 0.90).abs() < 1e-6);
        // Unknown rating falls back to gold
        assert!((psu_efficiency_for(500.0, 1000.0, "unknown") - 0.91).abs() < 1e-6);
        // Low load (< 2%) drops realistically below 2% anchor, never dividing by zero
        let low = psu_efficiency_for(5.0, 1000.0, "gold");
        assert!((0.38..0.64).contains(&low), "low-load eff={low}");
        let zero = psu_efficiency_for(0.0, 1000.0, "standard");
        assert!((zero - 0.38).abs() < 1e-6, "0% standard floor={zero}");
        // Overload (> 100%) droops below 100% anchor and stays sane
        let over = psu_efficiency_for(1200.0, 1000.0, "gold");
        assert!((0.65..0.88).contains(&over), "overload eff={over}");
    }

    #[test]
    fn concave_cpu_curve_reaches_max_without_legacy_110_bug() {
        let s = Settings {
            mode: "estimated".to_string(),
            cpu_idle_w: 20.0,
            cpu_max_w: 120.0,
            ..Default::default()
        };
        let raw_0 = RawSensorSample { util: 0.0, ..Default::default() };
        let raw_50 = RawSensorSample { util: 50.0, ..Default::default() };
        let raw_100 = RawSensorSample { util: 100.0, ..Default::default() };
        let r0 = compute(&raw_0, &s, false);
        let r50 = compute(&raw_50, &s, false);
        let r100 = compute(&raw_100, &s, false);
        assert!((r0.parts.cpu.w - 20.0).abs() < 1e-6);
        assert!((r100.parts.cpu.w - 120.0).abs() < 1e-6);
        // Concave powf(0.75): 50% load draws more than linear midpoint (70 W)
        assert!(r50.parts.cpu.w > 75.0 && r50.parts.cpu.w < 85.0, "cpu_50={}", r50.parts.cpu.w);
    }

    #[test]
    fn battery_discharge_uses_measured_system_power_and_bypasses_psu() {
        let s = Settings {
            mode: "measured".to_string(),
            monitors: vec![MonitorConfig { name: "Built-in".into(), w: 15.0 }],
            ..Default::default()
        };
        let raw = RawSensorSample {
            cpu_w: Some(8.0),
            util: 15.0,
            gpu_w: None,
            gpu_util: Some(0.0),
            gpu_source: GpuSource::PdhEstimated,
            cpu_source: CpuSource::RaplPackage,
            rapl_available: true,
            battery: BatteryInfo {
                present: true,
                on_battery: true,
                percent: Some(74),
                rate_w: Some(18.5),
            },
            ..Default::default()
        };
        let r = compute(&raw, &s, true);
        assert!((r.watts - 18.5).abs() < 1e-6);
        assert_eq!(r.eff, 1.0);
        assert_eq!(r.parts.psu.w, 0.0);
        assert_eq!(r.parts.mon.w, 0.0);
        let sum = r.parts.cpu.w + r.parts.gpu.w + r.parts.rest.w;
        assert!((sum - 18.5).abs() < 1e-6, "parts sum {sum} != 18.5");
    }

    #[test]
    fn dpms_dimmed_and_active_monitor_count_scale_monitors_cleanly() {
        let s = Settings {
            monitors: vec![
                MonitorConfig { name: "Mon A".into(), w: 40.0 },
                MonitorConfig { name: "Mon B".into(), w: 60.0 },
            ],
            ..Default::default()
        };
        // Both active, full brightness -> 100 W
        let raw_both = RawSensorSample { active_monitor_count: Some(2), ..Default::default() };
        assert!((compute_with_monitor_factor(&raw_both, &s, 1.0).parts.mon.w - 100.0).abs() < 1e-6);
        // Dimmed -> 50% (50 W)
        assert!((compute_with_monitor_factor(&raw_both, &s, 0.5).parts.mon.w - 50.0).abs() < 1e-6);
        // Off -> 0 W
        assert_eq!(compute_with_monitor_factor(&raw_both, &s, 0.0).parts.mon.w, 0.0);
        // Only 1 physical display active -> counts only first configured monitor (40 W)
        let raw_one = RawSensorSample { active_monitor_count: Some(1), ..Default::default() };
        assert!((compute_with_monitor_factor(&raw_one, &s, 1.0).parts.mon.w - 40.0).abs() < 1e-6);
    }

    #[test]
    fn psu_efficiency_all_7_curves_across_load_points_and_monotonic_tiers() {
        let expected: [(&str, [f64; 7]); 7] = [
            ("standard", [0.52, 0.64, 0.72, 0.77, 0.80, 0.82, 0.80]),
            ("bronze", [0.56, 0.69, 0.77, 0.82, 0.85, 0.88, 0.85]),
            ("silver", [0.60, 0.72, 0.80, 0.84, 0.87, 0.90, 0.87]),
            ("gold", [0.64, 0.76, 0.83, 0.87, 0.89, 0.91, 0.88]),
            ("platinum", [0.68, 0.80, 0.86, 0.90, 0.92, 0.94, 0.90]),
            ("titanium", [0.72, 0.84, 0.90, 0.92, 0.94, 0.96, 0.92]),
            ("adapter", [0.72, 0.80, 0.85, 0.88, 0.89, 0.90, 0.88]),
        ];
        let loads = [20.0, 50.0, 100.0, 150.0, 200.0, 500.0, 1000.0];
        for (rating, anchors) in expected {
            for (load, want) in loads.iter().zip(anchors.iter()) {
                let got = psu_efficiency_for(*load, 1000.0, rating);
                assert!(
                    (got - want).abs() < 1e-6,
                    "rating={rating} load={load}: got {got}, want {want}"
                );
            }
            // Monotonically rising from 0% up to 50% peak efficiency
            let mut prev = psu_efficiency_for(0.0, 1000.0, rating);
            for load in [5.0, 20.0, 50.0, 100.0, 150.0, 200.0, 500.0] {
                let cur = psu_efficiency_for(load, 1000.0, rating);
                assert!(
                    cur >= prev,
                    "rating={rating} non-monotonic at load={load}: {cur} < {prev}"
                );
                prev = cur;
            }
        }
        // ATX 80 PLUS tiers are strictly ordered at every load fraction.
        let tiers = ["standard", "bronze", "silver", "gold", "platinum", "titanium"];
        for load in [10.0, 35.0, 75.0, 125.0, 200.0, 500.0, 1100.0] {
            for pair in tiers.windows(2) {
                let lo = psu_efficiency_for(load, 1000.0, pair[0]);
                let hi = psu_efficiency_for(load, 1000.0, pair[1]);
                assert!(
                    hi > lo,
                    "expected {} ({hi}) > {} ({lo}) at load {load}",
                    pair[1],
                    pair[0]
                );
            }
        }
    }

    #[test]
    fn gpu_source_paths_nvml_pdh_estimated_and_idle_only() {
        let s = Settings {
            mode: "measured".to_string(),
            gpu_idle_w: 25.0,
            gpu_max_w: 225.0,
            monitors: Vec::new(),
            ..Default::default()
        };

        // 1. NVML measured GPU board power
        let nvml_raw = RawSensorSample {
            cpu_w: Some(45.0),
            rapl_available: true,
            cpu_source: CpuSource::RaplPackage,
            gpu_w: Some(140.0),
            gpu_util: Some(62.0),
            gpu_temp: Some(66.0),
            nv_available: true,
            gpu_source: GpuSource::Nvml,
            ..Default::default()
        };
        let r_nvml = compute(&nvml_raw, &s, false);
        assert_eq!(r_nvml.gpu_source, GpuSource::Nvml);
        assert!(r_nvml.nv);
        assert_eq!(r_nvml.parts.gpu.src, "gem.");
        assert!((r_nvml.parts.gpu.w - 140.0).abs() < 1e-6);

        // 2. Non-NVIDIA PDH GPU Engine utilization estimate (60% -> 25 + 0.6 * 200 = 145 W)
        let pdh_raw = RawSensorSample {
            cpu_w: Some(45.0),
            rapl_available: true,
            cpu_source: CpuSource::RaplPackage,
            gpu_w: None,
            gpu_util: Some(60.0),
            nv_available: false,
            gpu_source: GpuSource::PdhEstimated,
            ..Default::default()
        };
        let r_pdh = compute(&pdh_raw, &s, false);
        assert_eq!(r_pdh.gpu_source, GpuSource::PdhEstimated);
        assert!(!r_pdh.nv);
        assert_eq!(r_pdh.parts.gpu.src, "gesch.");
        assert!((r_pdh.parts.gpu.w - 145.0).abs() < 1e-6);

        // 3. No NVML and no PDH GPU Engine -> IdleOnly at gpu_idle_w (25 W)
        let idle_raw = RawSensorSample {
            cpu_w: Some(45.0),
            rapl_available: true,
            cpu_source: CpuSource::RaplPackage,
            gpu_w: None,
            gpu_util: None,
            nv_available: false,
            gpu_source: GpuSource::IdleOnly,
            ..Default::default()
        };
        let r_idle = compute(&idle_raw, &s, false);
        assert_eq!(r_idle.gpu_source, GpuSource::IdleOnly);
        assert!(!r_idle.nv);
        assert!((r_idle.parts.gpu.w - 25.0).abs() < 1e-6);

        // 4. Estimated mode on an NVIDIA rig MUST NOT claim GpuSource::Nvml (Measured)
        let mut s_est = s.clone();
        s_est.mode = "estimated".to_string();
        let r_est = compute(&nvml_raw, &s_est, false);
        assert_eq!(r_est.gpu_source, GpuSource::PdhEstimated);
        assert!(!r_est.nv);
        assert_eq!(r_est.parts.gpu.src, "gesch.");

        // 5. NVML reporting util/temp without power_usage() MUST NOT claim GpuSource::Nvml
        let powerless_nvml = RawSensorSample {
            cpu_w: Some(45.0),
            rapl_available: true,
            cpu_source: CpuSource::RaplPackage,
            gpu_w: None,
            gpu_util: Some(50.0),
            gpu_temp: Some(55.0),
            nv_available: true,
            gpu_source: GpuSource::Nvml,
            ..Default::default()
        };
        let r_powerless = compute(&powerless_nvml, &s, false);
        assert_eq!(r_powerless.gpu_source, GpuSource::PdhEstimated);
        assert!(!r_powerless.nv);
        assert_eq!(r_powerless.parts.gpu.src, "gesch.");
    }

    #[test]
    fn parse_price_and_energy_class_boundaries() {
        assert_eq!(parse_price("35"), Some(35.0));
        assert_eq!(parse_price("0,35"), Some(35.0));
        assert_eq!(parse_price("35 ct"), Some(35.0));
        assert_eq!(parse_price("0.35 \u{20ac}"), Some(35.0));
        assert_eq!(parse_price("$0.17"), Some(17.0));
        assert_eq!(parse_price("17\u{00a2}"), Some(17.0));
        assert_eq!(parse_price("0"), None);
        assert_eq!(parse_price("301"), None);
        assert_eq!(parse_price("abc"), None);

        assert_eq!(class_of(0.0), "A");
        assert_eq!(class_of(149.9), "A");
        assert_eq!(class_of(150.0), "B");
        assert_eq!(class_of(249.9), "B");
        assert_eq!(class_of(250.0), "C");
        assert_eq!(class_of(350.0), "D");
        assert_eq!(class_of(450.0), "E");
        assert_eq!(class_of(550.0), "F");
        assert_eq!(class_of(650.0), "G");
        assert_eq!(class_of(1200.0), "G");
    }

    #[test]
    fn settings_direct_serde_deserialization_of_v22_23_key_payload() {
        // Exact 23 original v2.2.0 keys with zero v2.3 keys present.
        let v22_json = r#"{
            "priceCt": 35.0,
            "mode": "measured",
            "restW": 35.0,
            "psuW": 750.0,
            "monitors": [{"name": "Display 1", "w": 38.0}],
            "monitorsOffAfterIdle": true,
            "cpuIdleW": 30.0,
            "cpuMaxW": 120.0,
            "gpuIdleW": 30.0,
            "gpuMaxW": 250.0,
            "pinned": true,
            "placement": "taskbar",
            "autostart": false,
            "opacity": 100,
            "theme": "brand",
            "sysAddon": true,
            "stripSys": true,
            "monthlyBudget": 50.0,
            "size": "xs",
            "lang": "en",
            "currency": "EUR",
            "taskbarOffsetX": -30,
            "taskbarDisplay": "secondary"
        }"#;
        let parsed: Settings = serde_json::from_str(v22_json).expect("v2.2.0 serde compat");
        assert_eq!(parsed.price_ct, 35.0);
        assert_eq!(parsed.monitors.len(), 1);
        assert_eq!(parsed.taskbar_offset_x, -30);
        assert_eq!(parsed.taskbar_display, "secondary");
        // Every new v2.3 field MUST default cleanly via #[serde(default = ...)].
        assert_eq!(parsed.psu_rating, "gold");
        assert_eq!(parsed.high_watt_alert_w, 0.0);
        assert!(!parsed.auto_probe_web_uis);
        assert_eq!(parsed.design_v, 0);
        assert!(parsed.bounds.is_none());
        assert!(parsed.display_id.is_none());
    }

    #[test]
    fn settings_preserves_bounds_display_id_and_survives_two_launches_after_corrupt_primary() {
        let dir = std::env::temp_dir().join(format!("sw-settings-rt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let initial = Settings {
            price_ct: 41.5,
            bounds: Some(SavedBounds { x: 120, y: 240 }),
            display_id: Some(987654321),
            ..Default::default()
        };
        initial.save_to(&dir);
        initial.save_to(&dir); // populate settings.json.bak

        // Corrupt primary in place.
        std::fs::write(dir.join("settings.json"), b"{corrupt").unwrap();

        // Launch 1 recovers from .bak and restores primary.
        let s1 = Settings::load_from(&dir);
        assert!((s1.price_ct - 41.5).abs() < 1e-6);
        assert_eq!(s1.bounds, Some(SavedBounds { x: 120, y: 240 }));
        assert_eq!(s1.display_id, Some(987654321));

        // Launch 2 without any user edit must still recover settings (no silent reset!).
        let s2 = Settings::load_from(&dir);
        assert!((s2.price_ct - 41.5).abs() < 1e-6);
        assert_eq!(s2.bounds, Some(SavedBounds { x: 120, y: 240 }));
        assert_eq!(s2.display_id, Some(987654321));

        // Explicit round-trip save preserves bounds & displayId.
        s2.save_to(&dir);
        let s3 = Settings::load_from(&dir);
        assert_eq!(s3.bounds, Some(SavedBounds { x: 120, y: 240 }));
        assert_eq!(s3.display_id, Some(987654321));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_load_migrates_legacy_themes_and_delegates_strip_width() {
        let dir = std::env::temp_dir().join(format!("sw-settings-theme-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        assert_eq!(Settings::default().theme, "pulse");

        let cases = [
            ("pulse", "pulse"),
            ("pulse_light", "pulse_light"),
            ("horizon", "horizon"),
            ("horizon_light", "horizon_light"),
            ("brand", "pulse"),
            ("brand_light", "pulse_light"),
            ("label", "label"),
            ("instrument", "pulse"),
            ("instrument_light", "pulse_light"),
            ("rail", "pulse"),
            ("rail_light", "pulse_light"),
            ("cockpit", "horizon"),
            ("cockpit_light", "horizon_light"),
            ("graphite", "pulse"),
            ("mica", "pulse"),
            ("pump", "pulse"),
            ("taxi", "pulse"),
            ("ferraris", "pulse"),
            ("datamatics", "pulse"),
            ("nord", "pulse"),
            ("paper", "pulse"),
            ("receipt", "pulse"),
            ("unknown_legacy", "pulse"),
        ];

        for (raw_theme, expected) in cases {
            let payload = format!(r#"{{"priceCt": 35.0, "theme": "{raw_theme}"}}"#);
            std::fs::write(dir.join("settings.json"), payload).unwrap();
            let loaded = Settings::load_from(&dir);
            assert_eq!(
                loaded.theme, expected,
                "raw theme '{raw_theme}' should load as '{expected}'"
            );
        }

        // Verify taskbar_strip_width dynamically adapts to active modular strip toggles & skins.
        let mut s = Settings {
            sys_addon: true,
            strip_cost: false,
            strip_cpu_ram: false,
            strip_gpu: false,
            strip_disk: false,
            strip_net: false,
            strip_sparkline: false,
            size: "xs".to_string(),
            ..Default::default()
        };
        assert_eq!(s.taskbar_strip_width(), 78);
        assert!(!s.strip_shows_sys());
        s.strip_cost = true;
        assert_eq!(s.taskbar_strip_width(), 146);
        s.strip_cpu_ram = true;
        s.strip_gpu = true;
        s.strip_disk = true;
        s.strip_net = true;
        assert!(s.strip_shows_sys());
        assert_eq!(s.taskbar_strip_width(), 390);
        s.size = "m".to_string();
        assert_eq!(s.taskbar_strip_width(), 442);
        s.theme = "pulse".to_string();
        assert_eq!(s.taskbar_strip_width(), 442);
        s.size = "xs".to_string();
        assert_eq!(s.taskbar_strip_width(), 390);
        s.theme = "horizon".to_string();
        s.strip_sparkline = true;
        assert_eq!(s.taskbar_strip_width(), 440);
        s.size = "m".to_string();
        assert_eq!(s.taskbar_strip_width(), 502);
        // Disabling sys_addon hides CPU/RAM/GPU/Disk & Net modules from strip width automatically.
        s.sys_addon = false;
        assert!(!s.strip_shows_sys());
        assert_eq!(s.taskbar_strip_width(), 226);

        // Presets round-trip cleanly.
        s.apply_strip_preset("minimal");
        assert_eq!(s.strip_preset_name(), Some("minimal"));
        assert!(!s.strip_disk);
        s.apply_strip_preset("compact");
        assert_eq!(s.strip_preset_name(), Some("compact"));
        assert!(!s.strip_disk);
        s.apply_strip_preset("all");
        assert_eq!(s.strip_preset_name(), Some("all"));
        assert!(s.strip_disk);
        s.strip_sparkline = true;
        assert_eq!(s.strip_preset_name(), None);

        // Verify round-trip of modular strip & v2.5/v2.7 settings through settings.json.
        s.strip_interval_ms = 500;
        s.strip_theme_mode = "light".to_string();
        s.save_to(&dir);
        let reloaded = Settings::load_from(&dir);
        assert!(reloaded.strip_cost);
        assert!(reloaded.strip_cpu_ram);
        assert!(reloaded.strip_gpu);
        assert!(reloaded.strip_disk);
        assert!(reloaded.strip_net);
        assert!(reloaded.strip_sparkline);
        assert_eq!(reloaded.strip_interval_ms, 500);
        assert_eq!(reloaded.strip_theme_mode, "light");
        assert!(!reloaded.sys_addon);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_settings_json_with_brand_and_graphite_deserializes_and_migrates_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "sw-settings-legacy-skins-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        for (legacy_theme, want_theme) in [
            ("brand", "pulse"),
            ("brand_light", "pulse_light"),
            ("label", "label"),
            ("graphite", "pulse"),
            ("cockpit", "horizon"),
            ("cockpit_light", "horizon_light"),
        ] {
            let full_json = format!(
                r#"{{
                    "priceCt": 34.9,
                    "mode": "measured",
                    "restW": 35.0,
                    "psuW": 750.0,
                    "monitors": [{{"name": "Main", "w": 38.0}}],
                    "monitorsOffAfterIdle": true,
                    "cpuIdleW": 25.0,
                    "cpuMaxW": 115.0,
                    "gpuIdleW": 20.0,
                    "gpuMaxW": 240.0,
                    "pinned": true,
                    "placement": "taskbar",
                    "autostart": false,
                    "opacity": 95,
                    "theme": "{legacy_theme}",
                    "sysAddon": true,
                    "stripSys": true,
                    "monthlyBudget": 45.0,
                    "size": "xs",
                    "lang": "de",
                    "currency": "EUR",
                    "taskbarOffsetX": 0,
                    "taskbarDisplay": "primary",
                    "designV": 3
                }}"#
            );
            // 1. Direct serde deserialization succeeds cleanly without error on every legacy payload.
            let direct: Settings =
                serde_json::from_str(&full_json).expect("legacy settings.json must deserialize");
            assert_eq!(crate::theme::normalize_theme_id(&direct.theme), want_theme);

            // 2. Settings::load_from normalizes theme IDs immediately and preserves all user fields.
            std::fs::write(dir.join("settings.json"), &full_json).unwrap();
            let loaded = Settings::load_from(&dir);
            assert_eq!(loaded.theme, want_theme);
            assert!((loaded.price_ct - 34.9).abs() < 1e-6);
            assert_eq!(loaded.opacity, 95);
            assert_eq!(loaded.lang, "de");
            assert_eq!(loaded.monthly_budget, 45.0);

            // 3. Re-saving writes the canonical Nativ+ theme ID back to disk.
            loaded.save_to(&dir);
            let reloaded = Settings::load_from(&dir);
            assert_eq!(reloaded.theme, want_theme);
        }

        // Minimal v4 JSON with CPU/RAM and Net both OFF must NOT unexpectedly enable GPU pill.
        let minimal_v4 = r#"{"priceCt": 35.0, "stripCpuRam": false, "stripNet": false, "designV": 4}"#;
        std::fs::write(dir.join("settings.json"), minimal_v4).unwrap();
        let min_loaded = Settings::load_from(&dir);
        assert!(!min_loaded.strip_gpu);
        assert!(!min_loaded.strip_sys);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_auto_pos_migrates_from_v26_json_by_offset() {
        let dir = std::env::temp_dir().join(format!(
            "sw-settings-autopos-mig-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        // v2.6.0 user with default offset 0 -> auto-pos enabled.
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "taskbarOffsetX": 0}"#,
        )
        .unwrap();
        let s_zero = Settings::load_from(&dir);
        assert!(s_zero.strip_auto_pos);
        assert_eq!(s_zero.taskbar_offset_x, 0);

        // v2.6.0 user with manually dragged offset `-1728` -> auto-pos disabled, offset preserved.
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "taskbarOffsetX": -1728}"#,
        )
        .unwrap();
        let s_dragged = Settings::load_from(&dir);
        assert!(!s_dragged.strip_auto_pos);
        assert_eq!(s_dragged.taskbar_offset_x, -1728);

        // Explicit `stripAutoPos: true` is honored even if offset is non-zero.
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "taskbarOffsetX": -200, "stripAutoPos": true}"#,
        )
        .unwrap();
        let s_explicit = Settings::load_from(&dir);
        assert!(s_explicit.strip_auto_pos);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_disk_migrates_from_v26_presets_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "sw-settings-stripdisk-mig-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        // All-in-One v2.6 user (cpuRam=true, gpu=true, net=true, no stripDisk) -> strip_disk = true
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "stripCpuRam": true, "stripGpu": true, "stripNet": true}"#,
        )
        .unwrap();
        let s_all = Settings::load_from(&dir);
        assert!(s_all.strip_disk);
        assert_eq!(s_all.strip_preset_name(), Some("all"));

        // Compact v2.6 user (cpuRam=true, gpu=false, net=true, no stripDisk) -> strip_disk = false
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "stripCpuRam": true, "stripGpu": false, "stripNet": true}"#,
        )
        .unwrap();
        let s_compact = Settings::load_from(&dir);
        assert!(!s_compact.strip_disk);
        assert_eq!(s_compact.strip_preset_name(), Some("compact"));

        // Minimal v2.6 user -> strip_disk = false
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "stripCpuRam": false, "stripGpu": false, "stripNet": false}"#,
        )
        .unwrap();
        let s_min = Settings::load_from(&dir);
        assert!(!s_min.strip_disk);
        assert_eq!(s_min.strip_preset_name(), Some("minimal"));

        // Explicit stripDisk: false on All-in-One config is honored
        std::fs::write(
            dir.join("settings.json"),
            r#"{"priceCt": 35.0, "stripCpuRam": true, "stripGpu": true, "stripNet": true, "stripDisk": false}"#,
        )
        .unwrap();
        let s_explicit = Settings::load_from(&dir);
        assert!(!s_explicit.strip_disk);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn smart_plug_wall_power_math_sum_identity_and_fallbacks() {
        let mut s = Settings {
            mode: "measured".to_string(),
            rest_w: 35.0,
            psu_w: 750.0,
            psu_rating: "gold".to_string(),
            monitors: vec![MonitorConfig {
                name: "Main".into(),
                w: 45.0,
            }],
            smart_plug: SmartPlugConfig {
                enabled: true,
                kind: "shelly_gen2".into(),
                host: "192.168.1.50".into(),
                includes_monitors: true,
            },
            ..Default::default()
        };

        // 1. Normal wall-power measurement (includes_monitors = true)
        let raw = RawSensorSample {
            cpu_w: Some(55.0),
            gpu_w: Some(80.0),
            util: 30.0,
            gpu_util: Some(40.0),
            rapl_available: true,
            nv_available: true,
            cpu_source: CpuSource::RaplPackage,
            gpu_source: GpuSource::Nvml,
            wall_w: Some(240.0),
            ..Default::default()
        };
        let r = compute(&raw, &s, true);
        assert!(r.wall_measured);
        assert!((r.watts - 240.0).abs() < 1e-6);
        assert!((r.measured_w - 240.0).abs() < 1e-6);
        let sum = r.parts.cpu.w + r.parts.gpu.w + r.parts.mon.w + r.parts.rest.w + r.parts.psu.w;
        assert!((sum - 240.0).abs() < 1e-6, "sum {sum} != 240.0");
        assert!(((r.parts.rest.w + r.parts.psu.w) - 60.0).abs() < 1e-6);
        assert_eq!(r.parts.rest.src, "gem.");

        // 2. Clamping when wall_w < cpu + gpu + mon (still exact sum == wall, zero negatives)
        let mut raw_low = raw.clone();
        raw_low.wall_w = Some(90.0);
        let r_low = compute(&raw_low, &s, true);
        assert!(r_low.wall_measured);
        assert!((r_low.watts - 90.0).abs() < 1e-6);
        assert!((r_low.parts.cpu.w - 55.0).abs() < 1e-6);
        assert!((r_low.parts.gpu.w - 35.0).abs() < 1e-6);
        assert_eq!(r_low.parts.mon.w, 0.0);
        assert_eq!(r_low.parts.rest.w, 0.0);
        assert_eq!(r_low.parts.psu.w, 0.0);

        // 3. includes_monitors = false: total = wall + monitors, rest+psu = wall - cpu - gpu
        s.smart_plug.includes_monitors = false;
        let r_excl = compute(&raw, &s, true);
        assert!(r_excl.wall_measured);
        assert!((r_excl.watts - 285.0).abs() < 1e-6);
        assert!((r_excl.measured_w - 285.0).abs() < 1e-6);
        let sum_excl = r_excl.parts.cpu.w
            + r_excl.parts.gpu.w
            + r_excl.parts.mon.w
            + r_excl.parts.rest.w
            + r_excl.parts.psu.w;
        assert!((sum_excl - 285.0).abs() < 1e-6, "sum_excl {sum_excl} != 285.0");
        assert!(((r_excl.parts.rest.w + r_excl.parts.psu.w) - 105.0).abs() < 1e-6);

        // 4. Stale / None / invalid wall_w falls back cleanly to RAPL/NVML/PSU
        for bad in [None, Some(-5.0), Some(4500.0), Some(f64::NAN)] {
            let mut raw_bad = raw.clone();
            raw_bad.wall_w = bad;
            let r_fb = compute(&raw_bad, &s, true);
            assert!(!r_fb.wall_measured);
            assert!(r_fb.watts > 0.0 && r_fb.watts.is_finite());
        }

        // 5. Battery discharge takes precedence over Smart Plug
        let mut raw_bat = raw.clone();
        raw_bat.battery = BatteryInfo {
            present: true,
            on_battery: true,
            percent: Some(68),
            rate_w: Some(22.5),
        };
        let r_bat = compute(&raw_bat, &s, true);
        assert!(!r_bat.wall_measured);
        assert!((r_bat.watts - 22.5).abs() < 1e-6);

        // 6. Estimated mode does not apply wall_w override
        let mut s_est = s.clone();
        s_est.mode = "estimated".to_string();
        let r_est = compute(&raw, &s_est, true);
        assert!(!r_est.wall_measured);

        // 7. Settings smartPlug round-trip and v2.6.0 default OFF compat
        let dir = std::env::temp_dir().join(format!("sw-settings-smartplug-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("settings.json"), r#"{"priceCt": 35.0}"#).unwrap();
        let def = Settings::load_from(&dir);
        assert!(!def.smart_plug.enabled);
        assert_eq!(def.smart_plug.kind, "shelly_gen2");
        assert!(def.smart_plug.includes_monitors);

        s.smart_plug.kind = "tasmota".into();
        s.save_to(&dir);
        let reloaded = Settings::load_from(&dir);
        assert!(reloaded.smart_plug.enabled);
        assert_eq!(reloaded.smart_plug.kind, "tasmota");
        assert_eq!(reloaded.smart_plug.host, "192.168.1.50");
        assert!(!reloaded.smart_plug.includes_monitors);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
