//! Pure, unit-testable layout, colors, sparkline ring buffers, grouping helpers, and
//! hit-testing for the 5 native Direct2D hover popover cards (`Power`, `CPU`, `RAM`, `GPU`, `Net`).

use crate::strip_layout::{PillColors, PillKind, PillRgba};
#[cfg(test)]
use crate::theme::contrast_ratio;
use crate::{ActiveTab, ProcSort};
#[cfg(test)]
use egui::Color32;

// =============================================================================
// Hover Card Dimensions (DIPs at 100% DPI)
// =============================================================================

pub const SPARK_RING_CAP: usize = 48;

pub const CARD_W: f32 = 332.0;
pub const SHADOW_PAD: f32 = 8.0;
pub const CARD_R: f32 = 12.0;
pub const CARD_PAD_X: f32 = 14.0;
pub const CARD_PAD_Y: f32 = 12.0;

pub const HEADER_H: f32 = 20.0;
pub const HERO_H: f32 = 40.0;
pub const SPARK_CARD_W: f32 = 136.0;
pub const SPARK_CARD_H: f32 = 32.0;
pub const META_H: f32 = 34.0;
pub const SECTION_HDR_H: f32 = 18.0;
pub const ROW_H: f32 = 32.0;
pub const REST_H: f32 = 20.0;
pub const CTA_H: f32 = 28.0;
pub const FOOTER_H: f32 = 34.0;

pub const WIN_W: f32 = CARD_W + SHADOW_PAD * 2.0;

// =============================================================================
// Fixed-Size Sparkline Ring Buffer (~192 B per buffer -> < 1 KiB for all 5 pills)
// =============================================================================

#[derive(Debug, Clone)]
pub struct SparkRing {
    buf: [f32; SPARK_RING_CAP],
    head: usize,
    len: usize,
}

impl Default for SparkRing {
    fn default() -> Self {
        Self::new()
    }
}

impl SparkRing {
    pub const fn new() -> Self {
        Self {
            buf: [0.0; SPARK_RING_CAP],
            head: 0,
            len: 0,
        }
    }

    pub fn push(&mut self, value: f64) {
        let v = if value.is_finite() && value >= 0.0 {
            value as f32
        } else {
            0.0
        };
        self.buf[self.head] = v;
        self.head = (self.head + 1) % SPARK_RING_CAP;
        if self.len < SPARK_RING_CAP {
            self.len += 1;
        }
    }

    pub fn as_vec(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.len);
        let start = if self.len < SPARK_RING_CAP {
            0
        } else {
            self.head
        };
        for i in 0..self.len {
            out.push(self.buf[(start + i) % SPARK_RING_CAP]);
        }
        out
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }
}

// =============================================================================
// Hover Card Types & Snapshot
// =============================================================================

pub const HOVER_CACHE_SLOTS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoverKind {
    Power = 1,
    Cpu = 2,
    Ram = 3,
    Gpu = 4,
    Net = 5,
    Disk = 6,
}

impl HoverKind {
    pub fn to_u8(self) -> u8 {
        self as u8
    }

    /// Zero-based cache slot index (`0..HOVER_CACHE_SLOTS`), cleanly sized for 6 pills (incl. Disk).
    pub fn cache_idx(self) -> usize {
        (self as usize).saturating_sub(1)
    }

    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Power),
            2 => Some(Self::Cpu),
            3 => Some(Self::Ram),
            4 => Some(Self::Gpu),
            5 => Some(Self::Net),
            6 => Some(Self::Disk),
            _ => None,
        }
    }

    pub fn from_pill(kind: PillKind) -> Self {
        match kind {
            PillKind::Power | PillKind::Sparkline => Self::Power,
            PillKind::Cpu => Self::Cpu,
            PillKind::Ram => Self::Ram,
            PillKind::Gpu => Self::Gpu,
            PillKind::Net => Self::Net,
            PillKind::Disk => Self::Disk,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HoverRow {
    pub name: String,
    pub exe_path: Option<String>,
    pub count: usize,
    /// Optional subtle engine/category tag (e.g. `"3D"`, `"Video Decode"`, `"Copy"`, `"Measured"`).
    pub tag: Option<String>,
    /// Primary right-aligned tabular readout (e.g. `"1,4%"`, `"1,34 GB"`, `"2,5 MB/s"`, `"82 W"`).
    pub value_text: String,
    /// Optional second right-aligned column (used for Net Upload column).
    pub secondary_text: Option<String>,
    /// Relative bar width `0.0..=1.0`.
    pub fraction: f32,
    /// Fallback icon glyph: `0` = generic window, `1` = cpu, `2` = gpu, `3` = monitor, `4` = plug.
    pub category_icon: u8,
    /// Optional explicit bar color override (used for Power breakdown segments).
    pub accent_override: Option<PillRgba>,
}

#[derive(Debug, Clone)]
pub struct HoverSnapshot {
    pub kind: HoverKind,
    pub title: String,
    pub subtitle: String,
    pub hero_value: String,
    pub hero_unit: String,
    pub hero_label: String,
    /// Optional second line directly beneath the hero value (e.g. Net upload speed).
    pub hero_subline: Option<String>,
    pub spark_samples: Vec<f32>,
    /// `true` for 0..=100 percentage axes (CPU, RAM, GPU); `false` for auto-scaled axes (W, Net).
    pub spark_fixed_100: bool,
    pub meta: [(String, String, String); 3], // (label, value, unit)
    pub section_title: String,
    pub col1_header: String,
    pub col2_header: Option<String>,
    pub rows: Vec<HoverRow>,
    pub rest_summary: Option<(String, String)>,
    pub rest_secondary: Option<String>,
    /// Optional clickable inline prompt (e.g. opt-in Admin Mode on Net card when Zero-Admin).
    pub cta_text: Option<String>,
    pub footer_primary_label: String,
    pub footer_primary_tab: ActiveTab,
    pub footer_primary_sort: Option<ProcSort>,
    pub footer_secondary_label: String,
    pub footer_secondary_tab: ActiveTab,
    pub light_taskbar: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoverHitTarget {
    None,
    OpenPrimaryTab(ActiveTab, Option<ProcSort>),
    OpenSecondaryTab(ActiveTab),
    EnableAdminMode,
}

// =============================================================================
// Theme Palette (WCAG 2.1 AA for dark & light hover cards)
// =============================================================================

#[derive(Debug, Clone, Copy)]
pub struct HoverCardColors {
    pub bg: PillRgba,
    pub border: PillRgba,
    pub divider: PillRgba,
    pub track: PillRgba,
    pub hover_fill: PillRgba,
    pub text: PillRgba,
    pub muted: PillRgba,
    pub faint: PillRgba,
    pub cta_bg: PillRgba,
    pub cta_border: PillRgba,
    pub pill: PillColors,
    pub is_light: bool,
}

impl HoverCardColors {
    pub fn for_taskbar(is_light: bool) -> Self {
        let pill = PillColors::for_taskbar(is_light);
        if is_light {
            Self {
                bg: PillRgba::rgba(0xF8, 0xF9, 0xFB, 0.98),
                border: PillRgba::rgba(0x14, 0x17, 0x1D, 0.14),
                divider: PillRgba::rgba(0x14, 0x17, 0x1D, 0.10),
                track: PillRgba::rgba(0x14, 0x17, 0x1D, 0.10),
                hover_fill: PillRgba::rgba(0x14, 0x17, 0x1D, 0.07),
                text: PillRgba::rgb(0x14, 0x17, 0x1D),
                muted: PillRgba::rgb(0x4E, 0x56, 0x66),
                faint: PillRgba::rgb(0x5F, 0x67, 0x77),
                cta_bg: PillRgba::rgba(0x09, 0x72, 0x52, 0.09),
                cta_border: PillRgba::rgba(0x09, 0x72, 0x52, 0.30),
                pill,
                is_light: true,
            }
        } else {
            Self {
                bg: PillRgba::rgba(0x1A, 0x1D, 0x24, 0.97),
                border: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.12),
                divider: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.09),
                track: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.10),
                hover_fill: PillRgba::rgba(0xFF, 0xFF, 0xFF, 0.08),
                text: PillRgba::rgb(0xF3, 0xF5, 0xF8),
                muted: PillRgba::rgb(0xA6, 0xAF, 0xBD),
                faint: PillRgba::rgb(0x90, 0x99, 0xA8),
                cta_bg: PillRgba::rgba(0x2B, 0xD2, 0x9A, 0.11),
                cta_border: PillRgba::rgba(0x2B, 0xD2, 0x9A, 0.32),
                pill,
                is_light: false,
            }
        }
    }

    pub fn accent_for(self, kind: HoverKind) -> PillRgba {
        match kind {
            HoverKind::Power => self.pill.ok,
            HoverKind::Cpu => self.pill.cpu,
            HoverKind::Ram => self.pill.ram,
            HoverKind::Gpu => self.pill.gpu,
            HoverKind::Net => self.pill.net_down,
            HoverKind::Disk => self.pill.disk,
        }
    }
}

// =============================================================================
// Geometry & Hit-Testing (Single Source of Truth for Renderer & WndProc)
// =============================================================================

#[derive(Debug, Clone, Copy)]
pub struct RectDip {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectDip {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HoverLayoutRects {
    pub win_w: f32,
    pub win_h: f32,
    pub card: RectDip,
    pub header_y: f32,
    pub hero_y: f32,
    pub meta_y: f32,
    pub div1_y: f32,
    pub section_y: f32,
    pub rows_y: f32,
    pub row_count: usize,
    pub rest_y: Option<f32>,
    pub cta_rect: Option<RectDip>,
    pub div2_y: f32,
    pub btn1_rect: RectDip,
    pub btn2_rect: RectDip,
}

pub fn compute_hover_layout(snap: &HoverSnapshot) -> HoverLayoutRects {
    let left = SHADOW_PAD;
    let right = SHADOW_PAD + CARD_W;
    let top = SHADOW_PAD;

    let mut y = top + CARD_PAD_Y;
    let header_y = y;
    y += HEADER_H + 6.0;

    let hero_y = y;
    y += HERO_H + 8.0;

    let meta_y = y;
    y += META_H + 8.0;

    let div1_y = y;
    y += 10.0;

    let section_y = y;
    y += SECTION_HDR_H + 4.0;

    let rows_y = y;
    let row_count = snap.rows.len().min(5);
    y += row_count as f32 * ROW_H;

    let rest_y = if snap.rest_summary.is_some() {
        let ry = y + 2.0;
        y += REST_H + 4.0;
        Some(ry)
    } else {
        None
    };

    let cta_rect = if snap.cta_text.is_some() {
        let cr = RectDip {
            left: left + CARD_PAD_X,
            top: y + 2.0,
            right: right - CARD_PAD_X,
            bottom: y + 2.0 + CTA_H,
        };
        y += CTA_H + 8.0;
        Some(cr)
    } else {
        None
    };

    let div2_y = y + 4.0;
    y += 5.0;

    let footer_y = y;
    let mid_x = left + CARD_W * 0.50;
    let btn1_rect = RectDip {
        left: left + 6.0,
        top: footer_y + 3.0,
        right: mid_x - 3.0,
        bottom: footer_y + FOOTER_H - 3.0,
    };
    let btn2_rect = RectDip {
        left: mid_x + 3.0,
        top: footer_y + 3.0,
        right: right - 6.0,
        bottom: footer_y + FOOTER_H - 3.0,
    };
    y += FOOTER_H;

    let card = RectDip {
        left,
        top,
        right,
        bottom: y,
    };
    let win_h = card.bottom + SHADOW_PAD;

    HoverLayoutRects {
        win_w: WIN_W,
        win_h,
        card,
        header_y,
        hero_y,
        meta_y,
        div1_y,
        section_y,
        rows_y,
        row_count,
        rest_y,
        cta_rect,
        div2_y,
        btn1_rect,
        btn2_rect,
    }
}

pub fn hit_test_hover(
    x_dip: f32,
    y_dip: f32,
    layout: &HoverLayoutRects,
    snap: &HoverSnapshot,
) -> HoverHitTarget {
    if let Some(cta) = layout.cta_rect {
        if cta.contains(x_dip, y_dip) {
            return HoverHitTarget::EnableAdminMode;
        }
    }
    if layout.btn1_rect.contains(x_dip, y_dip) {
        return HoverHitTarget::OpenPrimaryTab(snap.footer_primary_tab, snap.footer_primary_sort);
    }
    if layout.btn2_rect.contains(x_dip, y_dip) {
        return HoverHitTarget::OpenSecondaryTab(snap.footer_secondary_tab);
    }
    HoverHitTarget::None
}

// =============================================================================
// Pure Top-5 + Remainder Grouping Helper
// =============================================================================

#[derive(Debug, Clone)]
pub struct GroupedAppItem {
    pub name: String,
    pub count: usize,
    pub rep_pid: u32,
    pub primary_val: f64,
    pub secondary_val: f64,
    pub tag: Option<String>,
}

/// Sorts grouped apps descending by `primary_val`, keeps top `limit` (typically 5),
/// and aggregates the remainder count + primary/secondary totals.
pub fn split_top_and_rest(
    mut items: Vec<GroupedAppItem>,
    limit: usize,
) -> (Vec<GroupedAppItem>, usize, f64, f64) {
    items.sort_by(|a, b| {
        b.primary_val
            .partial_cmp(&a.primary_val)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.cmp(&b.name))
    });
    if items.len() <= limit {
        return (items, 0, 0.0, 0.0);
    }
    let rest = items.split_off(limit);
    let rest_count: usize = rest.iter().map(|r| r.count.max(1)).sum();
    let rest_primary: f64 = rest.iter().map(|r| r.primary_val).sum();
    let rest_secondary: f64 = rest.iter().map(|r| r.secondary_val).sum();
    (items, rest_count, rest_primary, rest_secondary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_c32(c: PillRgba) -> Color32 {
        Color32::from_rgb(
            (c.r * 255.0).round() as u8,
            (c.g * 255.0).round() as u8,
            (c.b * 255.0).round() as u8,
        )
    }

    #[test]
    fn spark_ring_wrap_and_nan_safety() {
        let mut r = SparkRing::new();
        r.push(f64::NAN);
        r.push(-5.0);
        assert_eq!(r.as_vec(), vec![0.0, 0.0]);
        for i in 1..=60 {
            r.push(i as f64);
        }
        assert_eq!(r.len(), SPARK_RING_CAP);
        let v = r.as_vec();
        assert_eq!(v.first(), Some(&13.0));
        assert_eq!(v.last(), Some(&60.0));
    }

    #[test]
    fn hover_card_dark_and_light_wcag_aa_contrast() {
        for is_light in [false, true] {
            let c = HoverCardColors::for_taskbar(is_light);
            let bg = to_c32(c.bg);
            assert!(contrast_ratio(to_c32(c.text), bg) >= 4.5);
            assert!(contrast_ratio(to_c32(c.muted), bg) >= 4.5);
            assert!(contrast_ratio(to_c32(c.faint), bg) >= 4.5);
            assert!(contrast_ratio(to_c32(c.accent_for(HoverKind::Disk)), bg) >= 4.5);
        }
    }

    #[test]
    fn hover_disk_card_hit_tests_to_system_tab_with_disk_sort() {
        assert_eq!(HoverKind::Disk.to_u8(), 6);
        assert_eq!(HoverKind::from_u8(6), Some(HoverKind::Disk));
        assert_eq!(HoverKind::Disk.cache_idx(), 5);
        assert_eq!(HoverKind::from_pill(PillKind::Disk), HoverKind::Disk);

        let snap = HoverSnapshot {
            kind: HoverKind::Disk,
            title: "Disk".into(),
            subtitle: "All drives".into(),
            hero_value: "42.5".into(),
            hero_unit: "MB/s".into(),
            hero_label: "Total".into(),
            hero_subline: None,
            spark_samples: vec![1.0, 12.0, 42.5],
            spark_fixed_100: false,
            meta: [
                ("Read".into(), "30.0".into(), "MB/s".into()),
                ("Write".into(), "12.5".into(), "MB/s".into()),
                ("Active".into(), "14".into(), "%".into()),
            ],
            section_title: "Top usage".into(),
            col1_header: "Read".into(),
            col2_header: Some("Write".into()),
            rows: vec![],
            rest_summary: None,
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: "Open in System".into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: Some(ProcSort::Disk),
            footer_secondary_label: "View history".into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar: false,
        };
        let layout = compute_hover_layout(&snap);
        assert_eq!(
            hit_test_hover(
                (layout.btn1_rect.left + layout.btn1_rect.right) * 0.5,
                (layout.btn1_rect.top + layout.btn1_rect.bottom) * 0.5,
                &layout,
                &snap
            ),
            HoverHitTarget::OpenPrimaryTab(ActiveTab::System, Some(ProcSort::Disk))
        );
        assert_eq!(
            hit_test_hover(
                (layout.btn2_rect.left + layout.btn2_rect.right) * 0.5,
                (layout.btn2_rect.top + layout.btn2_rect.bottom) * 0.5,
                &layout,
                &snap
            ),
            HoverHitTarget::OpenSecondaryTab(ActiveTab::Sessions)
        );
    }

    #[test]
    fn hover_card_hit_testing_footer_and_cta() {
        let snap = HoverSnapshot {
            kind: HoverKind::Net,
            title: "Network".into(),
            subtitle: "All adapters".into(),
            hero_value: "31.2".into(),
            hero_unit: "MB/s".into(),
            hero_label: "".into(),
            hero_subline: Some("283 KB/s".into()),
            spark_samples: vec![1.0, 2.0, 3.0],
            spark_fixed_100: false,
            meta: [
                ("Conn".into(), "Wi-Fi".into(), "".into()),
                ("Type".into(), "Wi-Fi".into(), "".into()),
                ("Speed".into(), "1.2".into(), "Gbps".into()),
            ],
            section_title: "Top usage".into(),
            col1_header: "Down".into(),
            col2_header: Some("Up".into()),
            rows: vec![],
            rest_summary: None,
            rest_secondary: None,
            cta_text: Some("Enable Admin Mode".into()),
            footer_primary_label: "Open Network".into(),
            footer_primary_tab: ActiveTab::Net,
            footer_primary_sort: None,
            footer_secondary_label: "View history".into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar: false,
        };
        let layout = compute_hover_layout(&snap);
        let cta = layout.cta_rect.unwrap();
        assert_eq!(
            hit_test_hover((cta.left + cta.right) * 0.5, (cta.top + cta.bottom) * 0.5, &layout, &snap),
            HoverHitTarget::EnableAdminMode
        );
        assert_eq!(
            hit_test_hover(
                (layout.btn1_rect.left + layout.btn1_rect.right) * 0.5,
                (layout.btn1_rect.top + layout.btn1_rect.bottom) * 0.5,
                &layout,
                &snap
            ),
            HoverHitTarget::OpenPrimaryTab(ActiveTab::Net, None)
        );
        assert_eq!(
            hit_test_hover(
                (layout.btn2_rect.left + layout.btn2_rect.right) * 0.5,
                (layout.btn2_rect.top + layout.btn2_rect.bottom) * 0.5,
                &layout,
                &snap
            ),
            HoverHitTarget::OpenSecondaryTab(ActiveTab::Sessions)
        );
        assert_eq!(hit_test_hover(1.0, 1.0, &layout, &snap), HoverHitTarget::None);
    }

    #[test]
    fn hover_grouping_top5_and_rest_totals() {
        let items: Vec<GroupedAppItem> = (1..=8)
            .map(|i| GroupedAppItem {
                name: format!("app{i}"),
                count: 2,
                rep_pid: i,
                primary_val: i as f64 * 10.0,
                secondary_val: i as f64,
                tag: None,
            })
            .collect();
        let (top, rest_cnt, rest_p, rest_s) = split_top_and_rest(items, 5);
        assert_eq!(top.len(), 5);
        assert_eq!(top[0].name, "app8");
        assert_eq!(rest_cnt, 6); // 3 apps x 2 procs
        assert_eq!(rest_p, 60.0); // 10+20+30
        assert_eq!(rest_s, 6.0); // 1+2+3
    }
}
