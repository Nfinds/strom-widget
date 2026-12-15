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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct SavedBounds {
    pub x: i32,
    pub y: i32,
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
    /// CPU, RAM and network also in the collapsed strip (makes it about 110 px wider).
    #[serde(default)]
    pub strip_sys: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_summary_id: Option<String>,
    #[serde(default = "default_taskbar_offset")]
    pub taskbar_offset_x: i32,
    /// Which taskbar the strip docks into: "secondary" (second screen) or "primary".
    #[serde(default = "default_taskbar_display")]
    pub taskbar_display: String,
    /// Design generation the settings were last saved with; older files on the old default
    /// theme ("label") move to the brand theme once.
    #[serde(default)]
    pub design_v: u32,
    /// Opt-in automatic HTTP probing for local web UIs while the System tab is open.
    /// Defaults to `false` (OAuth-safe: zero unsolicited packets to local ports).
    #[serde(default)]
    pub auto_probe_web_uis: bool,
}

/// Version 3 is the black, emerald and white brand design (2.2).
pub const DESIGN_V: u32 = 3;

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
            theme: "brand".to_string(),
            design_v: DESIGN_V,
            sys_addon: true,
            strip_sys: false,
            monthly_budget: 0.0,
            size: "xs".to_string(),
            lang: default_lang(),
            currency: default_currency(),
            bounds: None,
            display_id: None,
            pending_summary_id: None,
            taskbar_offset_x: 0,
            taskbar_display: default_taskbar_display(),
            auto_probe_web_uis: false,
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

    /// Whether the collapsed strip shows the CPU/RAM/network columns.
    pub fn strip_shows_sys(&self) -> bool {
        self.sys_addon && self.strip_sys
    }

    /// Width of the strip docked in the taskbar (points): watts, session cost and time,
    /// chevron, plus the CPU/RAM and network columns when they are switched on.
    pub fn taskbar_strip_width(&self) -> i32 {
        match (self.strip_shows_sys(), self.size == "m") {
            (true, true) => 262,
            (true, false) => 248,
            (false, true) => 152,
            (false, false) => 138,
        }
    }

    pub fn load() -> Self {
        Self::load_from(&Self::app_data_dir())
    }

    pub fn load_from(dir: &Path) -> Self {
        let file = dir.join("settings.json");
        let mut s = Self::default();
        if let Ok(Some(mut parsed)) = storage::read_json_with_fallback::<serde_json::Value>(&file) {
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
                    s.theme = v.to_string();
                }
                let saved_v = obj.get("designV").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
                if saved_v < DESIGN_V && s.theme == "label" {
                    s.theme = "brand".to_string();
                }
                if let Some(v) = obj.get("sysAddon").and_then(|x| x.as_bool()) {
                    s.sys_addon = v;
                }
                if let Some(v) = obj.get("stripSys").and_then(|x| x.as_bool()) {
                    s.strip_sys = v;
                }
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
                if let Some(v) = obj.get("taskbarDisplay").and_then(|x| x.as_str()) {
                    s.taskbar_display = if v == "secondary" { "secondary" } else { "primary" }.to_string();
                }
                if let Some(v) = obj.get("pendingSummaryId").and_then(|x| x.as_str()) {
                    s.pending_summary_id = Some(v.to_string());
                }
                if let Some(v) = obj.get("autoProbeWebUis").and_then(|x| x.as_bool()) {
                    s.auto_probe_web_uis = v;
                }
            }
        }
        // Always ensure taskbar mode by default if coming from old Electron config "custom"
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

const EFF: [(f64, f64); 6] = [
    (0.0, 0.70),
    (0.05, 0.80),
    (0.10, 0.85),
    (0.20, 0.89),
    (0.50, 0.91),
    (1.0, 0.88),
];

pub fn psu_efficiency(dc_w: f64, psu_w: f64) -> f64 {
    let f = (dc_w / psu_w.max(1.0)).max(0.0);
    for i in 1..EFF.len() {
        let (x1, y1) = EFF[i];
        let (x0, y0) = EFF[i - 1];
        if f <= x1 {
            return y0 + ((f - x0) / (x1 - x0)) * (y1 - y0);
        }
    }
    EFF[EFF.len() - 1].1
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawSensorSample {
    pub cpu_w: Option<f64>,
    pub util: f64,
    pub gpu_w: Option<f64>,
    pub gpu_util: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub rapl_available: bool,
    pub nv_available: bool,
    pub top: Vec<TopProcSample>,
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
    pub top: Vec<TopProcSample>,
    pub fg: Option<String>,
}

fn safe_bounds(a: f64, b: f64, def_lo: f64, def_hi: f64) -> (f64, f64) {
    let a = if a.is_finite() { a.max(0.0) } else { def_lo };
    let b = if b.is_finite() { b.max(0.0) } else { def_hi };
    (a.min(b), a.max(b))
}

pub fn compute(raw: &RawSensorSample, s: &Settings, monitors_on: bool) -> ComputedReading {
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
    let cpu_est = (cpu_lo + util * ((cpu_hi - cpu_lo) / 110.0)).clamp(cpu_lo, cpu_hi);
    let gpu_est = (gpu_lo + (gpu_util / 100.0) * (gpu_hi - gpu_lo)).clamp(gpu_lo, gpu_hi);

    let monitors: f64 = if monitors_on {
        s.monitors
            .iter()
            .map(|m| if m.w.is_finite() { m.w.max(0.0) } else { 0.0 })
            .sum()
    } else {
        0.0
    };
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

    let wall = |cpu: f64, gpu: f64| -> (f64, f64, f64, f64) {
        let dc = cpu + gpu + rest_w;
        let eff = psu_efficiency(dc, psu_w);
        let loss = dc / eff - dc;
        let total = dc / eff + monitors;
        (dc, eff, loss, total)
    };

    let cpu_meas = raw.cpu_w.filter(|v| v.is_finite() && *v >= 0.0);
    let gpu_meas = raw.gpu_w.filter(|v| v.is_finite() && *v >= 0.0);
    let (_est_dc, est_eff, est_loss, est_total) = wall(cpu_est, gpu_est);
    let (_meas_dc, meas_eff, meas_loss, meas_total) =
        wall(cpu_meas.unwrap_or(cpu_est), gpu_meas.unwrap_or(gpu_est));

    let use_meas = s.mode == "measured";
    let (chosen_eff, chosen_loss, chosen_total) = if use_meas {
        (meas_eff, meas_loss, meas_total)
    } else {
        (est_eff, est_loss, est_total)
    };

    let cpu_part = match cpu_meas {
        Some(w) if use_meas => PartReading {
            w,
            src: "gem.".to_string(),
        },
        _ => PartReading {
            w: cpu_est,
            src: "gesch.".to_string(),
        },
    };

    let gpu_part = match gpu_meas {
        Some(w) if use_meas => PartReading {
            w,
            src: "gem.".to_string(),
        },
        _ => PartReading {
            w: gpu_est,
            src: "gesch.".to_string(),
        },
    };

    ComputedReading {
        watts: chosen_total,
        measured_w: meas_total,
        estimated_w: est_total,
        parts: PartsBreakdown {
            cpu: cpu_part,
            gpu: gpu_part,
            rest: PartReading {
                w: rest_w,
                src: "gesch.".to_string(),
            },
            psu: PartReading {
                w: chosen_loss,
                src: "gesch.".to_string(),
            },
            mon: PartReading {
                w: monitors,
                src: if monitors_on {
                    "gesch.".to_string()
                } else {
                    "aus".to_string()
                },
            },
        },
        eff: chosen_eff,
        util,
        gpu_util: raw.gpu_util,
        gpu_temp: raw.gpu_temp,
        rapl: raw.rapl_available && cpu_meas.is_some(),
        nv: raw.nv_available && gpu_meas.is_some(),
        top: raw.top.clone(),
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
            top: Vec::new(),
            fg: None,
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
        assert!(!loaded.auto_probe_web_uis);
        // Swapped cpuIdleW/cpuMaxW sanitized cleanly
        assert_eq!(loaded.cpu_idle_w, 30.0);
        assert_eq!(loaded.cpu_max_w, 120.0);

        let mut updated = loaded.clone();
        updated.auto_probe_web_uis = true;
        updated.save_to(&dir);
        let reloaded = Settings::load_from(&dir);
        assert!(reloaded.auto_probe_web_uis);
        assert_eq!(reloaded.taskbar_offset_x, -30);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
