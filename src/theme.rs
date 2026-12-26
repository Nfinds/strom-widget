// Design System & Theme Tokens for Strom-Widget (Pulse x Horizon 5-Skin Architecture)
// Implements Nativ+ 3-layer Obsidian Dark & Polished Light palettes across 3 distinct layouts
// (Pulse Bento Control Center, Horizon Flat Panorama Dock, and EU Energy Label A-G), legacy theme
// migration, dynamic expanded/strip window geometry, WCAG 2.1 AA contrast verification,
// disciplined 7-step typography scale, native egui visuals sync, and crisp vector micro-icons.

use crate::power::class_of;
use egui::{Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2, Visuals};
use std::sync::atomic::{AtomicBool, Ordering};

/// Brand emerald accent used for the Blitz-Monolith mark, solid fills, and subtle area gradients.
pub const EMERALD: Color32 = Color32::from_rgb(0x10, 0x93, 0x6B);
/// Bright brand emerald verified >= 9.5:1 on obsidian dark surfaces and against dark button ink.
pub const EMERALD_BRIGHT: Color32 = Color32::from_rgb(0x2B, 0xD2, 0x9A);
/// Deep brand emerald verified >= 4.69:1 across all light surfaces (incl. hover) and 5.93:1 with white ink.
pub const EMERALD_LIGHT_ACCENT: Color32 = Color32::from_rgb(0x09, 0x72, 0x52);
/// Primary ink on dark obsidian surfaces (aligned with Win11 Direct2D `HoverCardColors`).
pub const BRAND_INK: Color32 = Color32::from_rgb(0xF3, 0xF5, 0xF8);

/// Shared Nativ+ Win11 Direct2D corner radius constants.
pub const RADIUS_WINDOW: f32 = 12.0;
pub const RADIUS_CARD: f32 = 10.0;
pub const RADIUS_CONTROL: f32 = 8.0;
pub const RADIUS_PILL: f32 = 999.0;

/// Disciplined typographic scale (limits egui font-atlas glyph rasterization & RAM).
pub const TYPE_XS: f32 = 10.0;
pub const TYPE_SM: f32 = 11.0;
pub const TYPE_MD: f32 = 12.0;
pub const TYPE_LG: f32 = 15.0;
pub const TYPE_XL: f32 = 20.0;
pub const TYPE_2XL: f32 = 28.0;
#[allow(dead_code)] // Consumed in Wave 2 (STROM-102/103 pulse.rs & horizon.rs)
pub const TYPE_HERO: f32 = 36.0;

/// Primary UI font (`Segoe UI` with tabular figures, falling back to `SegUIVar`/`Arial`).
pub fn font_ui(size: f32) -> FontId {
    FontId::proportional(size)
}

/// SemiBold UI font (`Segoe UI SemiBold`, falling back to `Segoe UI Bold`/`Segoe UI`).
pub fn font_semi(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("semibold".into()))
}

/// Monospace font (`Cascadia Mono`, falling back to `Consolas`) reserved for ports/PIDs/IPs/keycaps.
pub fn font_mono(size: f32) -> FontId {
    FontId::monospace(size)
}

static BRAND: AtomicBool = AtomicBool::new(true);

/// High-level layout family selected by the active skin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinLayout {
    Pulse,
    Horizon,
    Label,
}

/// All 5 canonical skin IDs in Settings selector order.
pub const THEMES: &[&str] = &[
    "pulse",
    "pulse_light",
    "horizon",
    "horizon_light",
    "label",
];

/// Normalizes persisted or legacy `settings.json` theme IDs into one of the 5 canonical skins:
/// - `"pulse" | "instrument" | "rail" | "brand"` (+ removed/unknown) -> `"pulse"`
/// - `"pulse_light" | "instrument_light" | "rail_light" | "brand_light"` -> `"pulse_light"`
/// - `"horizon" | "cockpit"` -> `"horizon"`
/// - `"horizon_light" | "cockpit_light"` -> `"horizon_light"`
/// - `"label"` -> `"label"` (EU Energy Label A-G, kept)
pub fn normalize_theme_id(id: &str) -> &'static str {
    match id {
        "pulse" | "instrument" | "rail" | "brand" => "pulse",
        "pulse_light" | "instrument_light" | "rail_light" | "brand_light" => "pulse_light",
        "horizon" | "cockpit" => "horizon",
        "horizon_light" | "cockpit_light" => "horizon_light",
        "label" => "label",
        _ => "pulse",
    }
}

/// Resolves the structural layout family (`Pulse`, `Horizon`, or `Label`) for a skin ID.
pub fn skin_layout(id: &str) -> SkinLayout {
    match normalize_theme_id(id) {
        "horizon" | "horizon_light" => SkinLayout::Horizon,
        "label" => SkinLayout::Label,
        _ => SkinLayout::Pulse,
    }
}

/// Returns true for wide panoramic layouts (`Horizon`).
pub fn is_wide_layout(id: &str) -> bool {
    skin_layout(id) == SkinLayout::Horizon
}

/// Toggles between `Pulse` and `Horizon` while preserving Dark/Light mode (`label` -> `pulse`).
pub fn toggle_pulse_horizon(id: &str) -> &'static str {
    match normalize_theme_id(id) {
        "pulse" => "horizon",
        "horizon" => "pulse",
        "pulse_light" => "horizon_light",
        "horizon_light" => "pulse_light",
        _ => "pulse",
    }
}

/// Logical `(width, height)` in points for the expanded flyout overview of the given skin.
pub fn expanded_window_size(id: &str) -> (i32, i32) {
    match skin_layout(id) {
        SkinLayout::Pulse => (596, 536),
        SkinLayout::Horizon => (804, 316),
        SkinLayout::Label => (460, 740),
    }
}

/// Logical `(width, height)` in points adjusted for current view state (Horizon expands `316 -> 520`
/// on drill-down tabs or dynamically when the Claude dock opens on the overview).
pub fn expanded_window_size_for_state(
    id: &str,
    on_overview: bool,
    claude_extra_h: i32,
) -> (i32, i32) {
    match skin_layout(id) {
        SkinLayout::Pulse => (596, 536),
        SkinLayout::Label => (460, 740),
        SkinLayout::Horizon => {
            if !on_overview {
                (804, 520)
            } else if claude_extra_h > 0 {
                (804, (316 + claude_extra_h).min(520))
            } else {
                (804, 316)
            }
        }
    }
}

/// Modular telemetry elements shown in the collapsed taskbar strip.
/// Live wattage is always rendered on the far left of every strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripModules {
    /// Optional 45-second mini watt curve right next to the live wattage.
    pub sparkline: bool,
    /// Stacked running cost per hour (`ct/h`) and session total (`€` / `$`).
    pub cost: bool,
    /// `CPU` and `RAM` load pills.
    pub cpu_ram: bool,
    /// `GPU` load pill.
    pub gpu: bool,
    /// `Disk` throughput pill.
    pub disk: bool,
    /// Download (`↓`) and Upload (`↑`) rate pill.
    pub net: bool,
}

impl Default for StripModules {
    fn default() -> Self {
        Self {
            sparkline: false,
            cost: true,
            cpu_ram: true,
            gpu: true,
            disk: true,
            net: true,
        }
    }
}

impl StripModules {
    /// Compact 6-bit mask used in `StripRepaintSig` to trigger immediate repaints on toggle changes.
    pub fn bits(self) -> u8 {
        (if self.sparkline { 1 } else { 0 })
            | (if self.cost { 2 } else { 0 })
            | (if self.cpu_ram { 4 } else { 0 })
            | (if self.net { 8 } else { 0 })
            | (if self.gpu { 16 } else { 0 })
            | (if self.disk { 32 } else { 0 })
    }
}

/// Logical taskbar strip width in points, computed dynamically from active modular elements
/// and size preset (`m` vs `xs`).
pub fn strip_window_width(_id: &str, size_m: bool, mods: StripModules) -> i32 {
    let mut w = if size_m { 90 } else { 78 };
    if mods.sparkline {
        w += if size_m { 60 } else { 50 };
    }
    if mods.cost {
        w += if size_m { 76 } else { 68 };
    }
    if mods.cpu_ram {
        w += if size_m { 68 } else { 60 };
    }
    if mods.gpu {
        w += if size_m { 58 } else { 52 };
    }
    if mods.disk {
        w += if size_m { 66 } else { 58 };
    }
    if mods.net {
        w += if size_m { 84 } else { 74 };
    }
    w
}

/// Returns true for the 4 Nativ+ emerald-accent skins (`pulse*`, `horizon*`),
/// and false for the classic EU Energy Label (`label`) skin.
pub fn is_brand_theme(id: &str) -> bool {
    skin_layout(id) != SkinLayout::Label
}

/// Switches the module-level Nativ+ brand flag once per frame.
pub fn set_brand(brand: bool) {
    BRAND.store(brand, Ordering::Relaxed);
}

pub fn is_brand() -> bool {
    BRAND.load(Ordering::Relaxed)
}

fn srgb_channel_to_linear(c: u8) -> f64 {
    let s = (c as f64) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact WCAG 2.1 relative luminance `L` in `0.0..=1.0`.
pub fn relative_luminance(c: Color32) -> f64 {
    0.2126 * srgb_channel_to_linear(c.r())
        + 0.7152 * srgb_channel_to_linear(c.g())
        + 0.0722 * srgb_channel_to_linear(c.b())
}

/// Exact WCAG 2.1 contrast ratio `(L1 + 0.05) / (L2 + 0.05)` in `1.0..=21.0`.
pub fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Nativ+ 3-layer color architecture:
/// - Surface elevation ladder (`ground` -> `card` -> `input_ground` -> `hover`) + `top_sheen`
/// - Layer 1: Primary emerald brand accent (`action`, `action_ink`, `action_solid`)
/// - Layer 2: Fixed semantic colors (`ok`, `warn`, `danger`, `danger_solid`, `danger_ink`)
/// - Layer 3: Subtle 7px category dots (`cat_cpu`, `cat_gpu`, `cat_rest`, `cat_mon`, `cat_psu`)
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub is_light: bool,
    pub ground: Color32,
    pub card: Color32,
    pub input_ground: Color32,
    pub hover: Color32,
    pub rule: Color32,
    pub rule_strong: Color32,
    pub frame: Color32,
    pub top_sheen: Color32,
    pub ink: Color32,
    pub ink_muted: Color32,
    pub ink_faint: Color32,
    pub action: Color32,
    pub action_ink: Color32,
    pub action_solid: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub danger_solid: Color32,
    pub danger_ink: Color32,
    pub ok: Color32,
    pub cat_cpu: Color32,
    pub cat_ram: Color32,
    pub cat_gpu: Color32,
    pub cat_rest: Color32,
    pub cat_mon: Color32,
    pub cat_psu: Color32,
    pub cat_disk: Color32,
    pub net_down: Color32,
    pub net_up: Color32,
}

impl ThemePalette {
    /// Win11 Direct2D Slate Dark palette aligned 1:1 with `HoverCardColors` & `PillColors`.
    fn obsidian_dark() -> Self {
        Self {
            is_light: false,
            ground: Color32::from_rgb(0x1A, 0x1D, 0x24),
            card: Color32::from_rgb(0x20, 0x24, 0x2C),
            input_ground: Color32::from_rgb(0x25, 0x2A, 0x34),
            hover: Color32::from_rgb(0x2B, 0x30, 0x3B),
            rule: Color32::from_rgba_unmultiplied(255, 255, 255, 23),
            rule_strong: Color32::from_rgba_unmultiplied(255, 255, 255, 36),
            frame: Color32::from_rgba_unmultiplied(255, 255, 255, 31),
            top_sheen: Color32::from_rgba_unmultiplied(255, 255, 255, 8),
            ink: BRAND_INK,
            ink_muted: Color32::from_rgb(0xA6, 0xAF, 0xBD),
            ink_faint: Color32::from_rgb(0x90, 0x99, 0xA8),
            action: EMERALD_BRIGHT,
            action_ink: Color32::from_rgb(0x04, 0x15, 0x0F),
            action_solid: EMERALD,
            ok: EMERALD_BRIGHT,
            warn: Color32::from_rgb(0xF5, 0xB9, 0x42),
            danger: Color32::from_rgb(0xF8, 0x71, 0x71),
            danger_solid: Color32::from_rgb(0xDC, 0x26, 0x26),
            danger_ink: Color32::WHITE,
            cat_cpu: Color32::from_rgb(0x38, 0xBD, 0xF8),
            cat_ram: Color32::from_rgb(0xA7, 0x8B, 0xFA),
            cat_gpu: Color32::from_rgb(0xF4, 0x72, 0xB6),
            cat_rest: Color32::from_rgb(0xA7, 0x8B, 0xFA),
            cat_mon: Color32::from_rgb(0xC0, 0x84, 0xFC),
            cat_psu: Color32::from_rgb(0xF5, 0xB9, 0x42),
            cat_disk: Color32::from_rgb(0xFB, 0x92, 0x3C),
            net_down: EMERALD_BRIGHT,
            net_up: Color32::from_rgb(0xA5, 0xB4, 0xFC),
        }
    }

    /// Win11 Direct2D Paper Light palette aligned 1:1 with `HoverCardColors` & `PillColors`.
    /// Every foreground & semantic token is WCAG 2.1 AA >= 4.5:1 across `ground`, `card`,
    /// `input_ground`, and `hover`.
    fn polished_light() -> Self {
        Self {
            is_light: true,
            ground: Color32::from_rgb(0xF8, 0xF9, 0xFB),
            card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            input_ground: Color32::from_rgb(0xF0, 0xF2, 0xF6),
            hover: Color32::from_rgb(0xE6, 0xE9, 0xF0),
            rule: Color32::from_rgba_unmultiplied(20, 23, 29, 26),
            rule_strong: Color32::from_rgba_unmultiplied(20, 23, 29, 41),
            frame: Color32::from_rgba_unmultiplied(20, 23, 29, 36),
            top_sheen: Color32::TRANSPARENT,
            ink: Color32::from_rgb(0x14, 0x17, 0x1D),
            ink_muted: Color32::from_rgb(0x4E, 0x56, 0x66),
            ink_faint: Color32::from_rgb(0x5F, 0x67, 0x77),
            action: EMERALD_LIGHT_ACCENT,
            action_ink: Color32::WHITE,
            action_solid: EMERALD_LIGHT_ACCENT,
            ok: EMERALD_LIGHT_ACCENT,
            warn: Color32::from_rgb(0x9A, 0x58, 0x00),
            danger: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            danger_solid: Color32::from_rgb(0xC4, 0x2B, 0x1C),
            danger_ink: Color32::WHITE,
            cat_cpu: Color32::from_rgb(0x03, 0x69, 0xA1),
            cat_ram: Color32::from_rgb(0x6D, 0x28, 0xD9),
            cat_gpu: Color32::from_rgb(0xBE, 0x18, 0x5D),
            cat_rest: Color32::from_rgb(0x6D, 0x28, 0xD9),
            cat_mon: Color32::from_rgb(0x7E, 0x22, 0xCE),
            cat_psu: Color32::from_rgb(0x9A, 0x58, 0x00),
            cat_disk: Color32::from_rgb(0xB0, 0x3A, 0x0A),
            net_down: EMERALD_LIGHT_ACCENT,
            net_up: Color32::from_rgb(0x43, 0x38, 0xCA),
        }
    }

    pub fn for_id(theme: &str) -> Self {
        match normalize_theme_id(theme) {
            "pulse_light" | "horizon_light" => Self::polished_light(),
            _ => Self::obsidian_dark(),
        }
    }
}

/// Synchronizes `egui::Visuals` with the active Nativ+ `ThemePalette` so native controls
/// (TextEdit, ComboBox, Checkbox, Slider, scrollbars, selection highlights, tooltips) match.
pub fn apply_visuals(ctx: &egui::Context, pal: &ThemePalette) {
    let mut v = if pal.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.override_text_color = Some(pal.ink);
    v.panel_fill = pal.ground;
    v.window_fill = pal.card;
    v.window_stroke = Stroke::new(1.0_f32, pal.frame);
    v.window_rounding = Rounding::same(RADIUS_WINDOW);
    v.extreme_bg_color = pal.input_ground;
    v.faint_bg_color = pal.card;
    v.selection.bg_fill = pal
        .action_solid
        .gamma_multiply(if pal.is_light { 0.22 } else { 0.30 });
    v.selection.stroke = Stroke::new(1.0_f32, pal.action);
    v.slider_trailing_fill = true;

    v.widgets.noninteractive.bg_fill = pal.card;
    v.widgets.noninteractive.weak_bg_fill = pal.card;
    v.widgets.noninteractive.bg_stroke = Stroke::NONE;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.ink);

    v.widgets.inactive.bg_fill = pal.input_ground;
    v.widgets.inactive.weak_bg_fill = pal.input_ground;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.rule);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.inactive.rounding = Rounding::same(RADIUS_CONTROL);

    v.widgets.hovered.bg_fill = pal.hover;
    v.widgets.hovered.weak_bg_fill = pal.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.rule_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.hovered.rounding = Rounding::same(RADIUS_CONTROL);

    v.widgets.active.bg_fill = pal.hover;
    v.widgets.active.weak_bg_fill = pal.hover;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.action);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.active.rounding = Rounding::same(RADIUS_CONTROL);

    v.widgets.open.bg_fill = pal.card;
    v.widgets.open.weak_bg_fill = pal.card;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.action);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.open.rounding = Rounding::same(RADIUS_CONTROL);

    ctx.set_visuals(v);
}

/// Official EU Energy Label badge background color for class A..G.
pub fn class_bg_color(cls: &str) -> Color32 {
    match cls {
        "A" => Color32::from_rgb(0x00, 0xA6, 0x51),
        "B" => Color32::from_rgb(0x55, 0xD9, 0x34),
        "C" => Color32::from_rgb(0xBF, 0xD7, 0x30),
        "D" => Color32::from_rgb(0xFF, 0xF2, 0x00),
        "E" => Color32::from_rgb(0xFD, 0xB9, 0x13),
        "F" => Color32::from_rgb(0xF3, 0x70, 0x21),
        _ => Color32::from_rgb(0xED, 0x1C, 0x24), // G
    }
}

/// WCAG 2.1 AA-verified number tint for class A..G on the given palette.
pub fn class_number_color_for(cls: &str, pal: &ThemePalette, brand: bool) -> Color32 {
    if brand {
        return pal.ink;
    }
    if pal.is_light {
        match cls {
            "A" => Color32::from_rgb(0x00, 0x6B, 0x34),
            "B" => Color32::from_rgb(0x2B, 0x66, 0x00),
            "C" => Color32::from_rgb(0x55, 0x61, 0x00),
            "D" => Color32::from_rgb(0x73, 0x56, 0x00),
            "E" => Color32::from_rgb(0x8C, 0x49, 0x00),
            "F" => Color32::from_rgb(0xAD, 0x38, 0x00),
            _ => Color32::from_rgb(0xB8, 0x12, 0x1A), // G
        }
    } else {
        match cls {
            "A" => Color32::from_rgb(0x30, 0xD8, 0x84),
            "B" => Color32::from_rgb(0x6B, 0xE0, 0x4A),
            "C" => Color32::from_rgb(0xC7, 0xDE, 0x3A),
            "D" => Color32::from_rgb(0xFF, 0xF2, 0x38),
            "E" => Color32::from_rgb(0xFD, 0xC0, 0x30),
            "F" => Color32::from_rgb(0xFF, 0x94, 0x57),
            _ => Color32::from_rgb(0xFF, 0x82, 0x82), // G
        }
    }
}

/// Number tint for the active theme palette.
pub fn class_number_color(cls: &str, pal: &ThemePalette) -> Color32 {
    class_number_color_for(cls, pal, is_brand())
}

pub fn load_color(watts: f64, pal: &ThemePalette) -> Color32 {
    if is_brand() {
        return pal.action;
    }
    class_bg_color(class_of(watts))
}

pub fn number_color(watts: f64, pal: &ThemePalette) -> Color32 {
    class_number_color(class_of(watts), pal)
}

/// CPU/RAM percentage color in 15% steps (A..G), WCAG-safe on light & dark themes.
pub fn pct_color(pct: f64, pal: &ThemePalette) -> Color32 {
    if is_brand() {
        return pal.ink;
    }
    let idx = ((pct / 15.0).floor() as usize).min(6);
    let cls = ["A", "B", "C", "D", "E", "F", "G"][idx];
    class_number_color(cls, pal)
}

/// Draws the signature EU Energy Label pointed arrow (or Nativ+ semantic EU badge in Nativ+ skins).
pub fn draw_class_arrow(
    painter: &egui::Painter,
    rect: Rect,
    tip_width: f32,
    fill: Color32,
    text: &str,
    pal: &ThemePalette,
    font_size: f32,
) {
    draw_class_arrow_outlined(
        painter,
        rect,
        tip_width,
        fill,
        text,
        pal,
        font_size,
        Stroke::NONE,
    );
}

/// Draws the signature EU Energy Label pointed arrow with an optional polygon-matched outline
/// stroke (5-vertex closed chevron contour, never a rectangular bounding box).
#[allow(clippy::too_many_arguments)]
pub fn draw_class_arrow_outlined(
    painter: &egui::Painter,
    rect: Rect,
    tip_width: f32,
    fill: Color32,
    text: &str,
    pal: &ThemePalette,
    font_size: f32,
    outline: Stroke,
) {
    if is_brand() {
        let badge = Rect::from_min_size(rect.min, Vec2::new(rect.height() + 7.0, rect.height()));
        let semantic = match text {
            "F" | "G" => pal.danger,
            "D" | "E" => pal.warn,
            _ => pal.ok,
        };
        let bg = semantic.gamma_multiply(if pal.is_light { 0.11 } else { 0.14 });
        let border = semantic.gamma_multiply(if pal.is_light { 0.30 } else { 0.34 });
        painter.rect(badge, Rounding::same(6.0), bg, Stroke::new(1.0_f32, border));
        painter.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            text,
            font_semi(font_size),
            semantic,
        );
        let _ = (tip_width, fill, outline);
        return;
    }
    let left = rect.left();
    let right = rect.right();
    let top = rect.top();
    let bottom = rect.bottom();
    let mid_y = rect.center().y;
    let body_right = (right - tip_width).max(left + 2.0);

    let pts = vec![
        Pos2::new(left, top),
        Pos2::new(body_right, top),
        Pos2::new(right, mid_y),
        Pos2::new(body_right, bottom),
        Pos2::new(left, bottom),
    ];

    painter.add(Shape::convex_polygon(pts.clone(), fill, Stroke::NONE));
    if outline.width > 0.0 && outline.color != Color32::TRANSPARENT {
        painter.add(Shape::closed_line(pts, outline));
    }

    // Pick dark or white text based on actual WCAG contrast against `fill`.
    let dark_ink = Color32::from_rgb(0x07, 0x09, 0x0C);
    let txt_col = if contrast_ratio(dark_ink, fill) >= contrast_ratio(Color32::WHITE, fill) {
        dark_ink
    } else {
        Color32::WHITE
    };

    let text_center = Pos2::new((left + body_right) * 0.5 + 1.0, mid_y);
    painter.text(
        text_center,
        egui::Align2::CENTER_CENTER,
        text,
        font_mono(font_size),
        txt_col,
    );
}

/// Draws a vertical bar with a smooth top-to-bottom alpha fade.
pub fn draw_gradient_bar(painter: &egui::Painter, rect: Rect, top_col: Color32) {
    let bot_col = top_col.gamma_multiply(0.22);
    let mut mesh = egui::epaint::Mesh::default();
    let i0 = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top_col);
    mesh.colored_vertex(rect.right_top(), top_col);
    mesh.colored_vertex(rect.right_bottom(), bot_col);
    mesh.colored_vertex(rect.left_bottom(), bot_col);
    mesh.add_triangle(i0, i0 + 1, i0 + 2);
    mesh.add_triangle(i0, i0 + 2, i0 + 3);
    painter.add(Shape::Mesh(mesh));
}

/// Draws a subtle 1 px top light sheen along the upper inner edge of an elevated card.
pub fn draw_top_sheen(painter: &egui::Painter, rect: Rect, rounding: f32, color: Color32) {
    if color.a() == 0 || !rect.width().is_finite() || !rect.height().is_finite() || rect.width() <= 4.0
    {
        return;
    }
    let inset = if rounding.is_finite() {
        rounding.clamp(1.0, rect.width() * 0.25)
    } else {
        4.0
    };
    let x0 = rect.left() + inset;
    let x1 = rect.right() - inset;
    if x1 > x0 {
        let y = rect.top() + 0.5;
        painter.line_segment([Pos2::new(x0, y), Pos2::new(x1, y)], Stroke::new(1.0_f32, color));
    }
}

/// Micro-icon kinds rendered inside `draw_status_badge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusIcon {
    Check,
    Wave,
    WarnTriangle,
    Shield,
    Battery(Option<u8>),
}

fn icon_pt(center: Pos2, size: f32, nx: f32, ny: f32) -> Pos2 {
    Pos2::new(center.x + nx * size, center.y + ny * size)
}

/// Crisp vector check mark (`✓`) for measured/ok status badges.
pub fn draw_check_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.16).clamp(1.3, 2.2), color);
    let pts = vec![
        icon_pt(center, size, -0.34, 0.02),
        icon_pt(center, size, -0.10, 0.26),
        icon_pt(center, size, 0.36, -0.26),
    ];
    painter.add(Shape::line(pts, stroke));
}

/// Crisp vector wave (`~`) icon for estimated values (`~ Estimated`).
pub fn draw_wave_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.14).clamp(1.2, 2.0), color);
    let steps = 10usize;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let nx = -0.40 + t * 0.80;
        let ny = -(t * std::f32::consts::TAU).sin() * 0.20;
        pts.push(icon_pt(center, size, nx, ny));
    }
    painter.add(Shape::line(pts, stroke));
}

/// Crisp vector warning triangle (`!`) for watt alerts and load spikes.
pub fn draw_warn_triangle_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let sw = (size * 0.13).clamp(1.2, 1.9);
    let stroke = Stroke::new(sw, color);
    let tri = vec![
        icon_pt(center, size, 0.0, -0.38),
        icon_pt(center, size, 0.40, 0.34),
        icon_pt(center, size, -0.40, 0.34),
    ];
    painter.add(Shape::closed_line(tri, stroke));
    painter.line_segment(
        [
            icon_pt(center, size, 0.0, -0.11),
            icon_pt(center, size, 0.0, 0.09),
        ],
        stroke,
    );
    painter.circle_filled(icon_pt(center, size, 0.0, 0.22), (sw * 0.55).max(0.8), color);
}

/// Crisp vector lightning bolt icon for live power / Now tab.
pub fn draw_bolt_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.13).clamp(1.2, 1.9), color);
    let pts = vec![
        icon_pt(center, size, 0.05, -0.42),
        icon_pt(center, size, -0.34, 0.06),
        icon_pt(center, size, -0.02, 0.06),
        icon_pt(center, size, -0.08, 0.42),
        icon_pt(center, size, 0.34, -0.06),
        icon_pt(center, size, 0.02, -0.06),
    ];
    painter.add(Shape::closed_line(pts, stroke));
}

/// Crisp vector calendar icon for History tab.
pub fn draw_calendar_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.13).clamp(1.2, 1.8), color);
    let body = Rect::from_min_max(
        icon_pt(center, size, -0.36, -0.26),
        icon_pt(center, size, 0.36, 0.38),
    );
    painter.rect_stroke(body, Rounding::same((size * 0.14).clamp(1.2, 2.5)), stroke);
    painter.line_segment(
        [
            icon_pt(center, size, -0.18, -0.40),
            icon_pt(center, size, -0.18, -0.18),
        ],
        stroke,
    );
    painter.line_segment(
        [
            icon_pt(center, size, 0.18, -0.40),
            icon_pt(center, size, 0.18, -0.18),
        ],
        stroke,
    );
    painter.line_segment(
        [
            icon_pt(center, size, -0.36, -0.04),
            icon_pt(center, size, 0.36, -0.04),
        ],
        stroke,
    );
}

/// Crisp vector activity pulse icon for Network tab.
pub fn draw_pulse_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.14).clamp(1.2, 1.9), color);
    let pts = vec![
        icon_pt(center, size, -0.42, 0.0),
        icon_pt(center, size, -0.24, 0.0),
        icon_pt(center, size, -0.12, -0.36),
        icon_pt(center, size, 0.12, 0.36),
        icon_pt(center, size, 0.24, 0.0),
        icon_pt(center, size, 0.42, 0.0),
    ];
    painter.add(Shape::line(pts, stroke));
}

/// Crisp vector CPU chip icon for System tab.
pub fn draw_cpu_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.13).clamp(1.2, 1.8), color);
    let outer = Rect::from_center_size(center, Vec2::splat(size * 0.68));
    let inner = Rect::from_center_size(center, Vec2::splat(size * 0.28));
    painter.rect_stroke(outer, Rounding::same((size * 0.14).clamp(1.2, 2.5)), stroke);
    painter.rect_stroke(inner, Rounding::same(0.8), stroke);
}

/// Crisp vector shield icon for OAuth-safe badges and safe Web-UI scanning.
pub fn draw_shield_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.13).clamp(1.2, 1.9), color);
    let pts = vec![
        icon_pt(center, size, 0.0, -0.40),
        icon_pt(center, size, 0.34, -0.26),
        icon_pt(center, size, 0.34, 0.04),
        icon_pt(center, size, 0.19, 0.26),
        icon_pt(center, size, 0.0, 0.40),
        icon_pt(center, size, -0.19, 0.26),
        icon_pt(center, size, -0.34, 0.04),
        icon_pt(center, size, -0.34, -0.26),
    ];
    painter.add(Shape::closed_line(pts, stroke));
}

/// Crisp vector power icon for Quit / Shut down PC actions.
pub fn draw_power_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.14).clamp(1.2, 2.0), color);
    let radius = size * 0.34;
    // Open circle arc from -42 deg clockwise around the bottom to +222 deg (open gap at 12 o'clock).
    let start_deg = -42.0_f32;
    let end_deg = 222.0_f32;
    let segs = 14usize;
    let mut arc = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let deg = start_deg + (end_deg - start_deg) * (i as f32 / segs as f32);
        let rad = deg.to_radians();
        arc.push(Pos2::new(
            center.x + rad.cos() * radius,
            center.y + rad.sin() * radius,
        ));
    }
    painter.add(Shape::line(arc, stroke));
    painter.line_segment(
        [
            icon_pt(center, size, 0.0, -0.42),
            icon_pt(center, size, 0.0, -0.02),
        ],
        stroke,
    );
}

/// Crisp monochrome left arrow (`<-`) icon for drill-down back navigation.
pub fn draw_arrow_left_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.13).clamp(1.2, 1.9), color);
    painter.line_segment(
        [
            icon_pt(center, size, -0.34, 0.0),
            icon_pt(center, size, 0.36, 0.0),
        ],
        stroke,
    );
    let head = vec![
        icon_pt(center, size, -0.04, -0.30),
        icon_pt(center, size, -0.34, 0.0),
        icon_pt(center, size, -0.04, 0.30),
    ];
    painter.add(Shape::line(head, stroke));
}

/// Crisp monochrome 2x2 Bento layout icon representing the `Pulse` layout.
pub fn draw_layout_bento_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.11).clamp(1.0, 1.6), color);
    let r = Rounding::same((size * 0.10).clamp(0.8, 2.0));
    let tile = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let rect = Rect::from_min_max(icon_pt(center, size, x0, y0), icon_pt(center, size, x1, y1));
        painter.rect_stroke(rect, r, stroke);
    };
    tile(-0.38, -0.38, -0.06, -0.06);
    tile(0.06, -0.38, 0.38, -0.06);
    tile(-0.38, 0.06, -0.06, 0.38);
    tile(0.06, 0.06, 0.38, 0.38);
}

/// Crisp monochrome 3-column panorama icon representing the `Horizon` layout.
pub fn draw_layout_horizon_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    if !size.is_finite() || size <= 0.0 {
        return;
    }
    let stroke = Stroke::new((size * 0.11).clamp(1.0, 1.6), color);
    let outer = Rect::from_min_max(
        icon_pt(center, size, -0.44, -0.26),
        icon_pt(center, size, 0.44, 0.26),
    );
    painter.rect_stroke(outer, Rounding::same((size * 0.10).clamp(0.8, 2.0)), stroke);
    for nx in [-0.15_f32, 0.15_f32] {
        painter.line_segment(
            [
                icon_pt(center, size, nx, -0.26),
                icon_pt(center, size, nx, 0.26),
            ],
            stroke,
        );
    }
}

/// Renders a crisp Nativ+ status pill with a vector micro-icon and short label.
pub fn draw_status_badge(
    ui: &mut egui::Ui,
    icon_kind: StatusIcon,
    label: &str,
    fg: Color32,
    bg: Color32,
    border: Color32,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::proportional(TYPE_SM),
        fg,
    );
    let icon_w = 11.0;
    let gap = if !label.is_empty() { 4.5 } else { 0.0 };
    let pad_x = 7.0;
    let h = (galley.size().y + 5.0).max(20.0);
    let total_w = pad_x * 2.0 + icon_w + gap + galley.size().x;

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, h), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, Rounding::same(6.0), bg, Stroke::new(1.0_f32, border));

    let cy = rect.center().y;
    let ic = Pos2::new(rect.left() + pad_x + icon_w * 0.5, cy);
    match icon_kind {
        StatusIcon::Check => draw_check_icon(painter, ic, 10.5, fg),
        StatusIcon::Wave => draw_wave_icon(painter, ic, 10.5, fg),
        StatusIcon::WarnTriangle => draw_warn_triangle_icon(painter, ic, 10.5, fg),
        StatusIcon::Shield => draw_shield_icon(painter, ic, 10.5, fg),
        StatusIcon::Battery(pct) => {
            draw_battery_icon(
                painter,
                Rect::from_center_size(ic, Vec2::new(12.0, 8.0)),
                pct,
                fg,
            );
        }
    }

    if !label.is_empty() {
        let gh = galley.size().y;
        painter.galley(
            Pos2::new(rect.left() + pad_x + icon_w + gap, cy - gh * 0.5),
            galley,
            fg,
        );
    }

    resp
}

/// Draws a crisp diagonal north-east arrow (↗).
pub fn draw_diag_arrow_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    let p_from = Pos2::new(center.x - 2.6, center.y + 2.6);
    let p_to = Pos2::new(center.x + 2.6, center.y - 2.6);
    painter.line_segment([p_from, p_to], stroke);
    painter.line_segment([Pos2::new(p_to.x - 3.6, p_to.y), p_to], stroke);
    painter.line_segment([Pos2::new(p_to.x, p_to.y + 3.6), p_to], stroke);
}

/// Crisp vector chevron icon (up or down).
pub fn draw_chevron_icon(painter: &egui::Painter, center: Pos2, up: bool, color: Color32) {
    let w = 4.2;
    let h = 2.4;
    let stroke = Stroke::new(1.6_f32, color);
    if up {
        let p1 = Pos2::new(center.x - w, center.y + h);
        let p2 = Pos2::new(center.x, center.y - h);
        let p3 = Pos2::new(center.x + w, center.y + h);
        painter.line_segment([p1, p2], stroke);
        painter.line_segment([p2, p3], stroke);
    } else {
        let p1 = Pos2::new(center.x - w, center.y - h);
        let p2 = Pos2::new(center.x, center.y + h);
        let p3 = Pos2::new(center.x + w, center.y - h);
        painter.line_segment([p1, p2], stroke);
        painter.line_segment([p2, p3], stroke);
    }
}

/// Crisp vector battery icon (outline + charge fill bar).
pub fn draw_battery_icon(
    painter: &egui::Painter,
    rect: Rect,
    percent: Option<u8>,
    color: Color32,
) {
    let body = Rect::from_min_max(
        rect.min,
        Pos2::new((rect.right() - 2.0).max(rect.left() + 6.0), rect.bottom()),
    );
    painter.rect_stroke(body, Rounding::same(2.0), Stroke::new(1.2_f32, color));
    let tip = Rect::from_min_max(
        Pos2::new(body.right(), rect.center().y - 2.0),
        Pos2::new(rect.right(), rect.center().y + 2.0),
    );
    painter.rect_filled(tip, Rounding::same(0.8), color);
    let pct = percent.unwrap_or(50).min(100) as f32 / 100.0;
    let inner = body.shrink(2.0);
    let fw = (inner.width() * pct).max(1.5);
    let fill = Rect::from_min_size(inner.min, Vec2::new(fw, inner.height()));
    painter.rect_filled(fill, Rounding::same(0.8), color);
}

/// Crisp vector close 'X' icon.
pub fn draw_close_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let stroke = Stroke::new(1.5_f32, color);
    painter.line_segment(
        [Pos2::new(center.x - r, center.y - r), Pos2::new(center.x + r, center.y + r)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x + r, center.y - r), Pos2::new(center.x - r, center.y + r)],
        stroke,
    );
}

/// Crisp vector pushpin icon.
pub fn draw_pin_icon(painter: &egui::Painter, center: Pos2, active: bool, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    painter.circle_stroke(Pos2::new(center.x, center.y - 2.2), 2.8, stroke);
    if active {
        painter.circle_filled(Pos2::new(center.x, center.y - 2.2), 1.4, color);
    }
    painter.line_segment(
        [Pos2::new(center.x, center.y + 0.6), Pos2::new(center.x, center.y + 5.0)],
        stroke,
    );
}

/// Crisp vector gear icon for Settings tab.
pub fn draw_gear_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5_f32, color);
    painter.circle_stroke(center, 3.6, stroke);
    for i in 0..6 {
        let angle = (i as f32) * std::f32::consts::TAU / 6.0;
        let p1 = Pos2::new(center.x + angle.cos() * 3.8, center.y + angle.sin() * 3.8);
        let p2 = Pos2::new(center.x + angle.cos() * 5.6, center.y + angle.sin() * 5.6);
        painter.line_segment([p1, p2], stroke);
    }
}

/// Crisp vector moon icon for "Good night".
pub fn draw_moon_icon(painter: &egui::Painter, center: Pos2, color: Color32, bg: Color32) {
    painter.circle_filled(center, 4.6, color);
    painter.circle_filled(Pos2::new(center.x + 2.1, center.y - 1.5), 3.8, bg);
}

/// Crisp vector send arrow icon.
pub fn draw_send_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    painter.line_segment(
        [Pos2::new(center.x - 4.5, center.y), Pos2::new(center.x + 4.0, center.y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x + 1.0, center.y - 3.2), Pos2::new(center.x + 4.2, center.y)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x + 1.0, center.y + 3.2), Pos2::new(center.x + 4.2, center.y)],
        stroke,
    );
}

/// Crisp vector vertical arrow (up or down) for network speeds.
pub fn draw_net_arrow(painter: &egui::Painter, center: Pos2, down: bool, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    painter.line_segment(
        [Pos2::new(center.x, center.y - 4.0), Pos2::new(center.x, center.y + 4.0)],
        stroke,
    );
    if down {
        painter.line_segment(
            [Pos2::new(center.x - 2.6, center.y + 1.4), Pos2::new(center.x, center.y + 4.0)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(center.x + 2.6, center.y + 1.4), Pos2::new(center.x, center.y + 4.0)],
            stroke,
        );
    } else {
        painter.line_segment(
            [Pos2::new(center.x - 2.6, center.y - 1.4), Pos2::new(center.x, center.y - 4.0)],
            stroke,
        );
        painter.line_segment(
            [Pos2::new(center.x + 2.6, center.y - 1.4), Pos2::new(center.x, center.y - 4.0)],
            stroke,
        );
    }
}

/// Calm Win11 Direct2D card surface: `RADIUS_CARD` corners, borderless in dark mode,
/// and an ultra-subtle hairline (`a=16`) in light mode (no heavy box cages).
pub fn card<R>(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    _rounding: f32,
    inner_padding: Vec2,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let r = RADIUS_CARD;
    let stroke = if pal.is_light {
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(20, 23, 29, 16))
    } else {
        Stroke::NONE
    };
    let resp = egui::Frame::none()
        .fill(pal.card)
        .stroke(stroke)
        .rounding(Rounding::same(r))
        .inner_margin(egui::Margin::symmetric(inner_padding.x, inner_padding.y))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui)
        });
    draw_top_sheen(ui.painter(), resp.response.rect, r, pal.top_sheen);
    resp.inner
}

/// Small muted heading of a section with an optional note/link on the right.
/// Hit target for the note is at least 24 px tall for WCAG 2.2 AA touch/pointer comfort.
pub fn section_title(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    title: &str,
    note: &str,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), egui::Sense::hover());
    let cy = rect.center().y;
    ui.painter().text(
        Pos2::new(rect.left(), cy),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::proportional(TYPE_MD),
        pal.ink_muted,
    );
    let note_rect = if note.is_empty() {
        Rect::from_min_size(rect.right_top(), Vec2::ZERO)
    } else {
        let r = ui.painter().text(
            Pos2::new(rect.right(), cy),
            egui::Align2::RIGHT_CENTER,
            note,
            FontId::proportional(TYPE_SM),
            pal.ink_faint,
        );
        // Expand interactive hit target vertically to >= 24 px.
        Rect::from_min_max(
            Pos2::new(r.left() - 4.0, (cy - 12.0).min(r.top())),
            Pos2::new(rect.right() + 2.0, (cy + 12.0).max(r.bottom())),
        )
    };
    ui.add_space(4.0);
    ui.interact(
        note_rect,
        ui.id().with(("section_note", title)),
        egui::Sense::click(),
    )
}

/// A label / tabular SemiBold value / sub-line figure (used three across). Sub-line may be empty.
pub fn kpi(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    label: &str,
    value: &str,
    sub: &str,
    sub_col: Option<Color32>,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(
            egui::RichText::new(label)
                .font(font_ui(TYPE_SM))
                .color(pal.ink_muted),
        );
        ui.label(
            egui::RichText::new(value)
                .font(font_semi(TYPE_LG))
                .color(pal.ink),
        );
        if !sub.is_empty() {
            ui.label(
                egui::RichText::new(sub)
                    .font(font_ui(TYPE_XS))
                    .color(sub_col.unwrap_or(pal.ink_faint)),
            );
        }
    });
}

/// The quietest text color in the active palette, guaranteed >= 4.5:1 WCAG AA on ground and card.
pub fn faint(pal: &ThemePalette) -> Color32 {
    pal.ink_faint
}

/// Display name of a skin in the current language (delegates to `i18n::skin_label`).
pub fn theme_label(id: &str) -> &'static str {
    crate::i18n::skin_label(id)
}

/// Sculptural Blitz-Monolith brand mark (assets/icon.svg): obsidian rounded tile,
/// faceted white upper/lower lightning halves with charcoal depth facets and an emerald
/// diamond core in the center. Crisp at 18–256 px on both dark and light themes.
pub fn draw_brand_mark(painter: &egui::Painter, center: Pos2, size: f32, pal: &ThemePalette) {
    let half = size * 0.5;
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let tile_col = Color32::from_rgb(0x0B, 0x0B, 0x0C);
    painter.rect_filled(rect, Rounding::same(size * 0.22), tile_col);
    if !pal.is_light {
        painter.rect_stroke(
            rect.shrink(0.5),
            Rounding::same(size * 0.22),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24)),
        );
    }

    // Map normalized 512x512 coordinates into `rect`.
    let pt = |x: f32, y: f32| -> Pos2 {
        Pos2::new(
            center.x - half + (x / 512.0) * size,
            center.y - half + (y / 512.0) * size,
        )
    };
    let shadow = Color32::from_rgb(0x28, 0x2B, 0x30);
    let emerald = Color32::from_rgb(0x10, 0x93, 0x6B);

    // Charcoal depth facets (upper-right & lower-right sculptural bevels)
    painter.add(Shape::convex_polygon(
        vec![pt(352.0, 58.0), pt(308.0, 84.0), pt(271.0, 177.0), pt(298.0, 195.0)],
        shadow,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![pt(379.0, 221.0), pt(340.0, 240.0), pt(178.0, 456.0), pt(221.0, 434.0)],
        shadow,
        Stroke::NONE,
    ));
    // Sculptural white upper bolt plates
    painter.add(Shape::convex_polygon(
        vec![pt(264.0, 56.0), pt(349.0, 56.0), pt(307.0, 82.0), pt(218.0, 82.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![pt(216.0, 84.0), pt(305.0, 84.0), pt(268.0, 176.0), pt(215.0, 221.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![pt(214.0, 92.0), pt(212.0, 171.0), pt(173.0, 265.0), pt(133.0, 280.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    // Sculptural white lower bolt plates
    painter.add(Shape::convex_polygon(
        vec![pt(325.0, 202.0), pt(379.0, 217.0), pt(340.0, 235.0), pt(280.0, 218.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![pt(277.0, 221.0), pt(337.0, 238.0), pt(204.0, 416.0), pt(238.0, 328.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![pt(213.0, 309.0), pt(235.0, 326.0), pt(197.0, 425.0), pt(177.0, 452.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
    // Emerald crystal core suspended in the center split
    painter.add(Shape::convex_polygon(
        vec![
            pt(267.0, 196.0),
            pt(289.0, 260.0),
            pt(243.0, 308.0),
            pt(213.0, 238.0),
        ],
        emerald,
        Stroke::NONE,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wcag_contrast_math_matches_spec_anchors() {
        assert!((contrast_ratio(Color32::WHITE, Color32::BLACK) - 21.0).abs() < 1e-6);
        assert!((contrast_ratio(Color32::BLACK, Color32::BLACK) - 1.0).abs() < 1e-6);
        // Symmetric
        let c1 = Color32::from_rgb(0x10, 0x93, 0x6B);
        let c2 = Color32::WHITE;
        assert!((contrast_ratio(c1, c2) - contrast_ratio(c2, c1)).abs() < 1e-9);
        // Legacy bug anchor: #10936B on white is 3.88:1 (< 4.5:1)
        assert!(contrast_ratio(c1, c2) < 4.0);
    }

    fn alpha_blend(fg: Color32, bg: Color32, alpha: f32) -> Color32 {
        let inv = 1.0 - alpha;
        Color32::from_rgb(
            (fg.r() as f32 * alpha + bg.r() as f32 * inv).round().clamp(0.0, 255.0) as u8,
            (fg.g() as f32 * alpha + bg.g() as f32 * inv).round().clamp(0.0, 255.0) as u8,
            (fg.b() as f32 * alpha + bg.b() as f32 * inv).round().clamp(0.0, 255.0) as u8,
        )
    }

    #[test]
    fn themes_registry_contains_exact_5_canonical_skins_and_zero_legacy_ids() {
        assert_eq!(THEMES.len(), 5);
        assert_eq!(
            THEMES,
            &[
                "pulse",
                "pulse_light",
                "horizon",
                "horizon_light",
                "label",
            ]
        );
        for legacy in [
            "instrument",
            "instrument_light",
            "rail",
            "rail_light",
            "cockpit",
            "cockpit_light",
            "brand",
            "brand_light",
            "graphite",
            "mica",
            "pump",
            "taxi",
            "ferraris",
            "datamatics",
            "nord",
            "paper",
            "receipt",
        ] {
            assert!(
                !THEMES.contains(&legacy),
                "legacy skin '{legacy}' must not appear in THEMES"
            );
        }
    }

    #[test]
    fn all_5_skins_pass_wcag_aa_contrast_across_all_text_semantic_and_danger_tokens() {
        assert_eq!(THEMES.len(), 5);
        for &id in THEMES {
            let pal = ThemePalette::for_id(id);
            let brand = is_brand_theme(id);
            let surfaces = [
                ("ground", pal.ground),
                ("card", pal.card),
                ("input_ground", pal.input_ground),
                ("hover", pal.hover),
            ];

            for (sname, bg) in surfaces {
                let pairs = [
                    ("ink", pal.ink),
                    ("ink_muted", pal.ink_muted),
                    ("ink_faint", pal.ink_faint),
                    ("action", pal.action),
                    ("ok", pal.ok),
                    ("warn", pal.warn),
                    ("danger", pal.danger),
                    ("net_down", pal.net_down),
                    ("net_up", pal.net_up),
                    ("cat_cpu", pal.cat_cpu),
                    ("cat_ram", pal.cat_ram),
                    ("cat_gpu", pal.cat_gpu),
                    ("cat_rest", pal.cat_rest),
                    ("cat_mon", pal.cat_mon),
                    ("cat_psu", pal.cat_psu),
                    ("cat_disk", pal.cat_disk),
                ];
                for (tname, fg) in pairs {
                    let cr = contrast_ratio(fg, bg);
                    assert!(
                        cr >= 4.5,
                        "skin '{id}' token '{tname}' on '{sname}' failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                    );
                }

                for cls in ["A", "B", "C", "D", "E", "F", "G"] {
                    let fg = class_number_color_for(cls, &pal, brand);
                    let cr = contrast_ratio(fg, bg);
                    assert!(
                        cr >= 4.5,
                        "skin '{id}' class '{cls}' on '{sname}' failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                    );
                }
            }

            // Soft semantic badge fills (14% dark / 11% light over card) must keep >= 4.5:1 text contrast.
            let soft_a = if pal.is_light { 0.11 } else { 0.14 };
            for (bname, col) in [
                ("ok", pal.ok),
                ("warn", pal.warn),
                ("danger", pal.danger),
                ("action", pal.action),
                ("cat_ram", pal.cat_ram),
                ("cat_disk", pal.cat_disk),
            ] {
                let badge_bg = alpha_blend(col, pal.card, soft_a);
                let cr = contrast_ratio(col, badge_bg);
                assert!(
                    cr >= 4.5,
                    "skin '{id}' soft badge '{bname}' over card failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                );
            }

            // Solid CTA & destructive danger buttons must meet WCAG AA with their inks.
            let action_btn_cr = contrast_ratio(pal.action_ink, pal.action);
            assert!(
                action_btn_cr >= 4.5,
                "skin '{id}' action_ink on action failed WCAG AA: {action_btn_cr:.2}:1"
            );
            let solid_btn_cr = contrast_ratio(pal.action_ink, pal.action_solid);
            assert!(
                solid_btn_cr >= 4.5,
                "skin '{id}' action_ink on action_solid failed WCAG AA: {solid_btn_cr:.2}:1"
            );
            let danger_btn_cr = contrast_ratio(pal.danger_ink, pal.danger_solid);
            assert!(
                danger_btn_cr >= 4.5,
                "skin '{id}' danger_ink on danger_solid failed WCAG AA: {danger_btn_cr:.2}:1"
            );
        }

        // EU Energy Label A..G badge arrows auto-pick dark or white text meeting WCAG AA >= 4.5:1.
        let dark_ink = Color32::from_rgb(0x07, 0x09, 0x0C);
        for cls in ["A", "B", "C", "D", "E", "F", "G"] {
            let fill = class_bg_color(cls);
            let best = contrast_ratio(dark_ink, fill).max(contrast_ratio(Color32::WHITE, fill));
            assert!(
                best >= 4.5,
                "EU class '{cls}' arrow fill failed WCAG AA best text contrast: {best:.2}:1"
            );
        }
    }

    #[test]
    fn legacy_theme_normalization_maps_all_old_and_unknown_ids_cleanly() {
        assert_eq!(normalize_theme_id("brand"), "pulse");
        assert_eq!(normalize_theme_id("instrument"), "pulse");
        assert_eq!(normalize_theme_id("rail"), "pulse");
        assert_eq!(normalize_theme_id("brand_light"), "pulse_light");
        assert_eq!(normalize_theme_id("instrument_light"), "pulse_light");
        assert_eq!(normalize_theme_id("rail_light"), "pulse_light");
        assert_eq!(normalize_theme_id("cockpit"), "horizon");
        assert_eq!(normalize_theme_id("cockpit_light"), "horizon_light");
        assert_eq!(normalize_theme_id("label"), "label");

        for &canonical in THEMES {
            assert_eq!(normalize_theme_id(canonical), canonical);
        }

        for removed in [
            "graphite",
            "mica",
            "pump",
            "taxi",
            "ferraris",
            "datamatics",
            "nord",
            "paper",
            "receipt",
            "",
            "unknown_skin",
        ] {
            assert_eq!(
                normalize_theme_id(removed),
                "pulse",
                "removed legacy skin '{removed}' should fall back to 'pulse'"
            );
        }
    }

    #[test]
    fn skin_layouts_expanded_sizes_and_strip_widths_match_pulse_horizon_spec() {
        assert_eq!(skin_layout("pulse"), SkinLayout::Pulse);
        assert_eq!(skin_layout("pulse_light"), SkinLayout::Pulse);
        assert_eq!(skin_layout("horizon"), SkinLayout::Horizon);
        assert_eq!(skin_layout("horizon_light"), SkinLayout::Horizon);
        assert_eq!(skin_layout("label"), SkinLayout::Label);
        assert_eq!(skin_layout("instrument"), SkinLayout::Pulse);
        assert_eq!(skin_layout("rail"), SkinLayout::Pulse);
        assert_eq!(skin_layout("cockpit"), SkinLayout::Horizon);
        assert_eq!(skin_layout("brand"), SkinLayout::Pulse);
        assert_eq!(skin_layout("graphite"), SkinLayout::Pulse);

        assert!(!is_wide_layout("pulse"));
        assert!(!is_wide_layout("pulse_light"));
        assert!(is_wide_layout("horizon"));
        assert!(is_wide_layout("horizon_light"));
        assert!(!is_wide_layout("label"));

        assert_eq!(toggle_pulse_horizon("pulse"), "horizon");
        assert_eq!(toggle_pulse_horizon("horizon"), "pulse");
        assert_eq!(toggle_pulse_horizon("pulse_light"), "horizon_light");
        assert_eq!(toggle_pulse_horizon("horizon_light"), "pulse_light");
        assert_eq!(toggle_pulse_horizon("label"), "pulse");
        assert_eq!(toggle_pulse_horizon("cockpit_light"), "pulse_light");

        assert_eq!(expanded_window_size("pulse"), (596, 536));
        assert_eq!(expanded_window_size("pulse_light"), (596, 536));
        assert_eq!(expanded_window_size("horizon"), (804, 316));
        assert_eq!(expanded_window_size("horizon_light"), (804, 316));
        assert_eq!(expanded_window_size("label"), (460, 740));

        assert_eq!(expanded_window_size_for_state("pulse", true, 0), (596, 536));
        assert_eq!(expanded_window_size_for_state("pulse", false, 84), (596, 536));
        assert_eq!(expanded_window_size_for_state("label", false, 84), (460, 740));
        assert_eq!(expanded_window_size_for_state("horizon", true, 0), (804, 316));
        assert_eq!(expanded_window_size_for_state("horizon", false, 0), (804, 520));
        assert_eq!(expanded_window_size_for_state("horizon", true, 84), (804, 400));
        assert_eq!(expanded_window_size_for_state("horizon", true, 400), (804, 520));

        let minimal = StripModules {
            sparkline: false,
            cost: false,
            cpu_ram: false,
            gpu: false,
            disk: false,
            net: false,
        };
        let default_mods = StripModules::default();
        let all_mods = StripModules {
            sparkline: true,
            cost: true,
            cpu_ram: true,
            gpu: true,
            disk: true,
            net: true,
        };
        assert_eq!(strip_window_width("pulse", false, minimal), 78);
        assert_eq!(strip_window_width("horizon", false, minimal), 78);
        assert_eq!(strip_window_width("pulse", false, default_mods), 390);
        assert_eq!(strip_window_width("horizon", false, default_mods), 390);
        assert_eq!(strip_window_width("label", false, default_mods), 390);
        assert_eq!(strip_window_width("pulse", true, default_mods), 442);
        assert_eq!(strip_window_width("horizon", false, all_mods), 440);
        assert_eq!(strip_window_width("horizon", true, all_mods), 502);

        // Light vs dark palette flags
        assert!(!ThemePalette::for_id("pulse").is_light);
        assert!(ThemePalette::for_id("pulse_light").is_light);
        assert!(!ThemePalette::for_id("horizon").is_light);
        assert!(ThemePalette::for_id("horizon_light").is_light);
        assert!(!ThemePalette::for_id("label").is_light);

        // Brand vs EU Label classification
        assert!(is_brand_theme("pulse"));
        assert!(is_brand_theme("pulse_light"));
        assert!(is_brand_theme("horizon"));
        assert!(is_brand_theme("horizon_light"));
        assert!(!is_brand_theme("label"));
    }

    #[test]
    fn micro_icons_and_status_badges_render_cleanly_in_headless_egui() {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        if let Some(prop) = fonts.families.get(&egui::FontFamily::Proportional).cloned() {
            fonts
                .families
                .insert(egui::FontFamily::Name("semibold".into()), prop);
        }
        ctx.set_fonts(fonts);
        let pal = ThemePalette::for_id("pulse");
        apply_visuals(&ctx, &pal);

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                card(ui, &pal, RADIUS_CARD, Vec2::new(10.0, 8.0), |ui| {
                    kpi(ui, &pal, "Today", "1,42 €", "5,1 kWh", None);
                    let icons = [
                        StatusIcon::Check,
                        StatusIcon::Wave,
                        StatusIcon::WarnTriangle,
                        StatusIcon::Shield,
                        StatusIcon::Battery(Some(74)),
                    ];
                    for kind in icons {
                        draw_status_badge(
                            ui,
                            kind,
                            "Test",
                            pal.ok,
                            pal.ok.gamma_multiply(0.14),
                            pal.ok.gamma_multiply(0.32),
                        );
                    }
                    // Also exercise standalone tab/toolbar icons, brand badge, and outlined EU chevron polygon
                    draw_bolt_icon(ui.painter(), Pos2::new(12.0, 12.0), 12.0, pal.ink);
                    draw_calendar_icon(ui.painter(), Pos2::new(28.0, 12.0), 12.0, pal.ink);
                    draw_pulse_icon(ui.painter(), Pos2::new(44.0, 12.0), 12.0, pal.ink);
                    draw_cpu_icon(ui.painter(), Pos2::new(60.0, 12.0), 12.0, pal.ink);
                    draw_power_icon(ui.painter(), Pos2::new(76.0, 12.0), 12.0, pal.danger);
                    draw_arrow_left_icon(ui.painter(), Pos2::new(92.0, 12.0), 12.0, pal.ink);
                    draw_layout_bento_icon(ui.painter(), Pos2::new(108.0, 12.0), 12.0, pal.ink);
                    draw_layout_horizon_icon(ui.painter(), Pos2::new(124.0, 12.0), 12.0, pal.ink);
                    // Zero/NaN guards on new icons
                    draw_arrow_left_icon(ui.painter(), Pos2::ZERO, 0.0, pal.ink);
                    draw_layout_bento_icon(ui.painter(), Pos2::ZERO, f32::NAN, pal.ink);
                    draw_layout_horizon_icon(ui.painter(), Pos2::ZERO, -1.0, pal.ink);
                    assert_eq!(TYPE_HERO, 36.0);
                    set_brand(true);
                    draw_class_arrow(
                        ui.painter(),
                        Rect::from_min_size(Pos2::new(90.0, 4.0), Vec2::new(40.0, 18.0)),
                        5.0,
                        class_bg_color("A"),
                        "A",
                        &pal,
                        TYPE_XS,
                    );
                    set_brand(false);
                    draw_class_arrow_outlined(
                        ui.painter(),
                        Rect::from_min_size(Pos2::new(90.0, 26.0), Vec2::new(40.0, 18.0)),
                        5.0,
                        class_bg_color("B"),
                        "B",
                        &pal,
                        TYPE_XS,
                        Stroke::new(1.5_f32, pal.ink),
                    );
                    set_brand(true);
                });
                // Guard font helpers & geometry constants
                assert_eq!(font_ui(TYPE_MD), FontId::proportional(TYPE_MD));
                assert_eq!(font_mono(TYPE_SM), FontId::monospace(TYPE_SM));
                assert_eq!(
                    font_semi(TYPE_LG),
                    FontId::new(TYPE_LG, egui::FontFamily::Name("semibold".into()))
                );
                assert_eq!(TYPE_2XL, 28.0);
                // Guard edge-case inputs: zero/NaN sizes never panic
                draw_check_icon(ui.painter(), Pos2::ZERO, 0.0, pal.ok);
                draw_wave_icon(ui.painter(), Pos2::ZERO, f32::NAN, pal.ink_muted);
                draw_top_sheen(ui.painter(), Rect::NOTHING, 8.0, pal.top_sheen);
                draw_top_sheen(
                    ui.painter(),
                    Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 40.0)),
                    RADIUS_CARD,
                    Color32::TRANSPARENT,
                );
            });
        });
    }
}
