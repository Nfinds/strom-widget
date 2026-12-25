//! Pure, unit-testable layout, typography metrics, color tokens, 60-second width reserve,
//! and hit-testing for the native Windows 11 30-px pill strip.
//!
//! Zero Win32 or Direct2D dependencies live here so every proportion, contrast check,
//! width reservation rule, and click target can be exercised in headless `cargo test`.

use crate::theme::StripModules;
#[cfg(test)]
use crate::theme::contrast_ratio;
use crate::ActiveTab;
#[cfg(test)]
use egui::Color32;
use std::time::{Duration, Instant};

// =============================================================================
// Pill Geometry Constants (DIPs at 100% DPI)
// =============================================================================

pub const PILL_H: f32 = 30.0;
pub const PILL_R: f32 = 15.0;
pub const PILL_PAD_X: f32 = 9.0;
pub const PILL_GAP: f32 = 5.0;
pub const DOT_R: f32 = 3.5;
pub const DOT_GAP: f32 = 5.5;
pub const SPARK_W: f32 = 44.0;
pub const STRIP_MARGIN_X: f32 = 2.0;

/// How long a pill keeps its historical peak width before shrinking on quieter readings.
pub const WIDTH_RESERVE_HOLD: Duration = Duration::from_secs(60);

// =============================================================================
// Color Tokens (WCAG 2.1 AA for dark & light Win11 taskbars)
// =============================================================================

#[derive(Debug, Clone, Copy)]
pub struct PillRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl PillRgba {
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 1.0)
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    #[cfg(test)]
    pub fn to_color32(self) -> Color32 {
        Color32::from_rgb(
            (self.r * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.g * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.b * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PillColors {
    pub pill_bg: PillRgba,
    pub pill_hover_bg: PillRgba,
    pub value: PillRgba,
    pub unit: PillRgba,
    pub mid_dot: PillRgba,
    pub ok: PillRgba,
    pub warn: PillRgba,
    pub danger: PillRgba,
    pub cpu: PillRgba,
    pub ram: PillRgba,
    pub gpu: PillRgba,
    pub disk: PillRgba,
    pub net_down: PillRgba,
    pub net_up: PillRgba,
}

impl PillColors {
    pub fn for_taskbar(is_light: bool) -> Self {
        if is_light {
            Self {
                pill_bg: PillRgba::rgba(0x00, 0x00, 0x00, 0.06),
                pill_hover_bg: PillRgba::rgba(0x00, 0x00, 0x00, 0.115),
                value: PillRgba::rgb(0x14, 0x17, 0x1D),
                unit: PillRgba::rgba(0x14, 0x17, 0x1D, 0.65),
                mid_dot: PillRgba::rgba(0x14, 0x17, 0x1D, 0.35),
                ok: PillRgba::rgb(0x09, 0x72, 0x52),
                warn: PillRgba::rgb(0x9A, 0x58, 0x00),
                danger: PillRgba::rgb(0xC4, 0x2B, 0x1C),
                cpu: PillRgba::rgb(0x03, 0x69, 0xA1),
                ram: PillRgba::rgb(0x6D, 0x28, 0xD9),
                gpu: PillRgba::rgb(0xBE, 0x18, 0x5D),
                disk: PillRgba::rgb(0xB0, 0x3A, 0x0A),
                net_down: PillRgba::rgb(0x09, 0x72, 0x52),
                net_up: PillRgba::rgb(0x43, 0x38, 0xCA),
            }
        } else {
            Self {
                pill_bg: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.085),
                pill_hover_bg: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.155),
                value: PillRgba::rgb(0xF5, 0xF7, 0xFA),
                unit: PillRgba::rgba(0xF5, 0xF7, 0xFA, 0.64),
                mid_dot: PillRgba::rgba(0xF5, 0xF7, 0xFA, 0.35),
                ok: PillRgba::rgb(0x2B, 0xD2, 0x9A),
                warn: PillRgba::rgb(0xF5, 0xB9, 0x42),
                danger: PillRgba::rgb(0xF8, 0x71, 0x71),
                cpu: PillRgba::rgb(0x38, 0xBD, 0xF8),
                ram: PillRgba::rgb(0xA7, 0x8B, 0xFA),
                gpu: PillRgba::rgb(0xF4, 0x72, 0xB6),
                disk: PillRgba::rgb(0xFB, 0x92, 0x3C),
                net_down: PillRgba::rgb(0x2B, 0xD2, 0x9A),
                net_up: PillRgba::rgb(0xA5, 0xB4, 0xFC),
            }
        }
    }

    pub fn load_value_color(self, pct: f64) -> PillRgba {
        if pct >= 90.0 {
            self.danger
        } else if pct >= 75.0 {
            self.warn
        } else {
            self.value
        }
    }

    pub fn power_dot_color(self, eu_class: &str, alert: bool, on_battery: bool, low_battery: bool) -> PillRgba {
        if alert || low_battery {
            self.danger
        } else if on_battery || matches!(eu_class, "D" | "E") {
            self.warn
        } else if matches!(eu_class, "F" | "G") {
            self.danger
        } else {
            self.ok
        }
    }
}

// =============================================================================
// Snapshot & Pill Kinds
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PillKind {
    Power,
    Sparkline,
    Cpu,
    Ram,
    Gpu,
    Net,
    Disk,
}

impl PillKind {
    pub fn target_tab(self) -> ActiveTab {
        match self {
            Self::Power | Self::Sparkline => ActiveTab::Live,
            Self::Cpu | Self::Ram | Self::Gpu | Self::Disk => ActiveTab::System,
            Self::Net => ActiveTab::Net,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Power => 0,
            Self::Sparkline => 1,
            Self::Cpu => 2,
            Self::Ram => 3,
            Self::Gpu => 4,
            Self::Net => 5,
            Self::Disk => 6,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StripSnapshot {
    pub watts: f64,
    pub has_real_reading: bool,
    pub ct_per_h: f64,
    pub eu_class: &'static str,
    pub alert: bool,
    pub on_battery: bool,
    pub battery_pct: Option<u8>,
    pub cpu_pct: f64,
    pub ram_pct: f64,
    pub gpu_pct: Option<f64>,
    pub disk_bps: f64,
    pub disk_active_pct: f64,
    pub down_bps: f64,
    pub up_bps: f64,
    pub spark_samples: Vec<f64>,
    pub modules: StripModules,
    pub light_taskbar: bool,
    pub lang_en: bool,
    pub usd: bool,
}

impl Default for StripSnapshot {
    fn default() -> Self {
        Self {
            watts: 0.0,
            has_real_reading: false,
            ct_per_h: 0.0,
            eu_class: "A",
            alert: false,
            on_battery: false,
            battery_pct: None,
            cpu_pct: 0.0,
            ram_pct: 0.0,
            gpu_pct: None,
            disk_bps: 0.0,
            disk_active_pct: 0.0,
            down_bps: 0.0,
            up_bps: 0.0,
            spark_samples: Vec::new(),
            modules: StripModules::default(),
            light_taskbar: false,
            lang_en: false,
            usd: false,
        }
    }
}

impl StripSnapshot {
    pub fn ordered_kinds(&self) -> Vec<PillKind> {
        let mut out = Vec::with_capacity(7);
        out.push(PillKind::Power);
        if self.modules.sparkline {
            out.push(PillKind::Sparkline);
        }
        if self.modules.cpu_ram {
            out.push(PillKind::Cpu);
            out.push(PillKind::Ram);
        }
        if self.modules.gpu && self.gpu_pct.is_some() {
            out.push(PillKind::Gpu);
        }
        if self.modules.disk {
            out.push(PillKind::Disk);
        }
        if self.modules.net {
            out.push(PillKind::Net);
        }
        out
    }

    pub fn low_battery(&self) -> bool {
        self.on_battery && self.battery_pct.is_some_and(|p| p <= 20)
    }
}

// =============================================================================
// 60-Second High-Water-Mark Width Reserve (eliminates horizontal strip jitter)
// =============================================================================

#[derive(Debug, Clone, Copy)]
struct ReserveSlot {
    width: f32,
    peak_at: Instant,
}

#[derive(Debug, Clone)]
pub struct WidthReserve {
    slots: [Option<ReserveSlot>; 7],
    hold: Duration,
}

impl Default for WidthReserve {
    fn default() -> Self {
        Self::new(WIDTH_RESERVE_HOLD)
    }
}

impl WidthReserve {
    pub fn new(hold: Duration) -> Self {
        Self {
            slots: [None; 7],
            hold,
        }
    }

    /// Expands immediately whenever `needed_w` grows; shrinks back down only after
    /// staying continuously below the previous peak for `hold` (60 s default).
    pub fn stabilize(&mut self, kind: PillKind, needed_w: f32, now: Instant) -> f32 {
        let idx = kind.index();
        let w = needed_w.max(0.0);
        match self.slots[idx] {
            None => {
                self.slots[idx] = Some(ReserveSlot {
                    width: w,
                    peak_at: now,
                });
                w
            }
            Some(mut slot) => {
                if w >= slot.width - 0.1 || now.saturating_duration_since(slot.peak_at) >= self.hold {
                    slot.width = w;
                    slot.peak_at = now;
                    self.slots[idx] = Some(slot);
                    w
                } else {
                    slot.width
                }
            }
        }
    }

    /// Clears reservations when strip modules, language, or DPI scale change explicitly.
    pub fn reset(&mut self) {
        self.slots = [None; 7];
    }
}

// =============================================================================
// Placed Pill Geometry & Hit-Testing
// =============================================================================

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutPill {
    pub kind: PillKind,
    pub target: ActiveTab,
    pub x: f32,
    pub w: f32,
}

pub fn place_pills(kinds_and_widths: &[(PillKind, f32)]) -> (Vec<LayoutPill>, f32) {
    let mut x = STRIP_MARGIN_X;
    let mut out = Vec::with_capacity(kinds_and_widths.len());
    for (i, &(kind, w)) in kinds_and_widths.iter().enumerate() {
        if i > 0 {
            x += PILL_GAP;
        }
        let rounded_w = w.ceil().max(PILL_H);
        out.push(LayoutPill {
            kind,
            target: kind.target_tab(),
            x,
            w: rounded_w,
        });
        x += rounded_w;
    }
    (out, (x + STRIP_MARGIN_X).ceil())
}

pub fn pill_top_dip(taskbar_h_dip: f32) -> f32 {
    ((taskbar_h_dip - PILL_H) * 0.5).max(0.0)
}

pub fn hit_test_pill(
    x_dip: f32,
    y_dip: f32,
    pills: &[LayoutPill],
    taskbar_h_dip: f32,
) -> Option<(usize, ActiveTab)> {
    let top = pill_top_dip(taskbar_h_dip);
    if y_dip < (top - 4.0) || y_dip > (top + PILL_H + 4.0) {
        return None;
    }
    for (i, p) in pills.iter().enumerate() {
        if x_dip >= p.x && x_dip <= p.x + p.w {
            return Some((i, p.target));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_reserve_expands_immediately_and_shrinks_after_60s() {
        let t0 = Instant::now();
        let mut r = WidthReserve::default();
        assert_eq!(r.stabilize(PillKind::Power, 130.0, t0), 130.0);
        // Growth expands instantly.
        assert_eq!(
            r.stabilize(PillKind::Power, 152.0, t0 + Duration::from_secs(2)),
            152.0
        );
        // Drop stays reserved for 60 seconds.
        assert_eq!(
            r.stabilize(PillKind::Power, 128.0, t0 + Duration::from_secs(30)),
            152.0
        );
        assert_eq!(
            r.stabilize(PillKind::Power, 128.0, t0 + Duration::from_secs(61)),
            152.0
        );
        // Past 60 s after the peak (t0 + 2s + 60s = t0 + 62s), it shrinks cleanly.
        assert_eq!(
            r.stabilize(PillKind::Power, 128.0, t0 + Duration::from_secs(63)),
            128.0
        );
        // 7th slot (`PillKind::Disk`, index 6) reserves independently without colliding.
        assert_eq!(r.stabilize(PillKind::Disk, 91.0, t0), 91.0);
        assert_eq!(r.stabilize(PillKind::Disk, 82.0, t0 + Duration::from_secs(10)), 91.0);
        r.reset();
        assert_eq!(
            r.stabilize(PillKind::Power, 100.0, t0 + Duration::from_secs(64)),
            100.0
        );
        assert_eq!(
            r.stabilize(PillKind::Disk, 82.0, t0 + Duration::from_secs(64)),
            82.0
        );
    }

    #[test]
    fn pill_ordering_placement_and_hit_testing_work_across_presets() {
        let mut snap = StripSnapshot {
            gpu_pct: Some(28.0),
            modules: StripModules::default(),
            ..Default::default()
        };
        assert_eq!(
            snap.ordered_kinds(),
            vec![
                PillKind::Power,
                PillKind::Cpu,
                PillKind::Ram,
                PillKind::Gpu,
                PillKind::Disk,
                PillKind::Net
            ]
        );
        // Minimal preset collapses cleanly to Power pill only.
        snap.modules = StripModules {
            sparkline: false,
            cost: true,
            cpu_ram: false,
            gpu: false,
            disk: false,
            net: false,
        };
        assert_eq!(snap.ordered_kinds(), vec![PillKind::Power]);

        // GPU pill automatically hides when no GPU util exists; Disk stays visible.
        snap.modules = StripModules::default();
        snap.gpu_pct = None;
        assert_eq!(
            snap.ordered_kinds(),
            vec![
                PillKind::Power,
                PillKind::Cpu,
                PillKind::Ram,
                PillKind::Disk,
                PillKind::Net
            ]
        );

        let (pills, total_w) = place_pills(&[
            (PillKind::Power, 130.0),
            (PillKind::Cpu, 77.0),
            (PillKind::Ram, 80.0),
            (PillKind::Gpu, 78.0),
            (PillKind::Disk, 91.0),
            (PillKind::Net, 132.0),
        ]);
        // 6 typical pills fit comfortably <= 630 DIP (617 DIP exact).
        assert_eq!(
            total_w,
            2.0 + 130.0 + 5.0 + 77.0 + 5.0 + 80.0 + 5.0 + 78.0 + 5.0 + 91.0 + 5.0 + 132.0 + 2.0
        );
        assert!(total_w <= 630.0, "6-pill typical width={total_w} > 630 DIP");
        assert_eq!(hit_test_pill(10.0, 24.0, &pills, 48.0), Some((0, ActiveTab::Live)));
        assert_eq!(hit_test_pill(134.0, 24.0, &pills, 48.0), None); // inside 5 DIP gap
        assert_eq!(hit_test_pill(160.0, 24.0, &pills, 48.0), Some((1, ActiveTab::System)));
        assert_eq!(hit_test_pill(400.0, 24.0, &pills, 48.0), Some((4, ActiveTab::System))); // Disk pill
        assert_eq!(hit_test_pill(520.0, 24.0, &pills, 48.0), Some((5, ActiveTab::Net)));
        assert_eq!(hit_test_pill(10.0, 1.0, &pills, 48.0), None); // above pill hit zone
    }

    #[test]
    fn dark_and_light_pill_palettes_pass_wcag_aa_contrast() {
        let dark_bar = Color32::from_rgb(0x1E, 0x24, 0x30);
        let light_bar = Color32::from_rgb(0xEC, 0xEF, 0xF4);

        let dark = PillColors::for_taskbar(false);
        assert!(contrast_ratio(dark.value.to_color32(), dark_bar) >= 11.0);
        assert!(contrast_ratio(dark.cpu.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.ram.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.gpu.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.disk.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.ok.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.warn.to_color32(), dark_bar) >= 4.5);
        assert!(contrast_ratio(dark.danger.to_color32(), dark_bar) >= 4.5);

        let light = PillColors::for_taskbar(true);
        assert!(contrast_ratio(light.value.to_color32(), light_bar) >= 11.0);
        assert!(contrast_ratio(light.cpu.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.ram.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.gpu.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.disk.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.ok.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.warn.to_color32(), light_bar) >= 4.5);
        assert!(contrast_ratio(light.danger.to_color32(), light_bar) >= 4.5);
    }
}
