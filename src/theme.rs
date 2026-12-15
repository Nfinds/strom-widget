// Design System & Theme Tokens for Strom-Widget Rust
// Implements Design-DNA dark ("brand") and light ("brand_light") palettes, the EU Energy Label
// ("Energielabel") A-G color system, legacy themes, WCAG 2.1 AA contrast verification,
// disciplined 6-step typography scale, native egui visuals sync, and custom vector icons.

use crate::power::class_of;
use egui::{Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2, Visuals};
use std::sync::atomic::{AtomicBool, Ordering};

/// Brand emerald accent used for the three-phase mark and subtle area gradients.
pub const EMERALD: Color32 = Color32::from_rgb(0x10, 0x93, 0x6B);
/// Bright brand emerald verified >= 9.5:1 on obsidian dark surfaces and against dark button ink.
pub const EMERALD_BRIGHT: Color32 = Color32::from_rgb(0x2B, 0xD2, 0x9A);
/// Deep brand emerald verified >= 6.0:1 on light surfaces and against pure white button ink.
pub const EMERALD_LIGHT_ACCENT: Color32 = Color32::from_rgb(0x0A, 0x6B, 0x4D);
/// Primary ink on dark brand theme.
pub const BRAND_INK: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF6);

/// Disciplined 6-step typographic scale (limits egui font-atlas glyph rasterization & RAM).
pub const TYPE_XS: f32 = 10.0;
pub const TYPE_SM: f32 = 11.0;
pub const TYPE_MD: f32 = 12.0;
pub const TYPE_LG: f32 = 15.0;
pub const TYPE_XL: f32 = 20.0;
pub const TYPE_2XL: f32 = 30.0;

static BRAND: AtomicBool = AtomicBool::new(false);

/// Returns true for the brand theme pair (`brand` dark and `brand_light`).
pub fn is_brand_theme(id: &str) -> bool {
    id == "brand" || id == "brand_light"
}

/// Switches the module-level brand flag once per frame.
pub fn set_brand(brand: bool) {
    BRAND.store(brand, Ordering::Relaxed);
}

pub fn is_brand() -> bool {
    BRAND.load(Ordering::Relaxed)
}

/// All available theme IDs in Settings dropdown order.
pub const THEMES: &[&str] = &[
    "brand",
    "brand_light",
    "label",
    "graphite",
    "mica",
    "pump",
    "taxi",
    "ferraris",
    "datamatics",
    "nord",
    "paper",
    "receipt",
];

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
    pub ink: Color32,
    pub ink_muted: Color32,
    pub ink_faint: Color32,
    pub action: Color32,
    pub action_ink: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub ok: Color32,
    pub net_down: Color32,
    pub net_up: Color32,
}

impl ThemePalette {
    pub fn for_id(theme: &str) -> Self {
        match theme {
            "brand" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x00, 0x00, 0x00),
                card: Color32::from_rgb(0x0B, 0x0B, 0x0C),
                input_ground: Color32::from_rgb(0x14, 0x14, 0x16),
                hover: Color32::from_rgb(0x1C, 0x1C, 0x1F),
                // Design-DNA: 1px translucent light edges on pure black / obsidian surfaces.
                rule: Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                rule_strong: Color32::from_rgba_unmultiplied(255, 255, 255, 42),
                frame: Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                ink: BRAND_INK,
                ink_muted: Color32::from_rgb(0xA9, 0xAB, 0xB0),
                ink_faint: Color32::from_rgb(0x88, 0x8B, 0x92),
                action: EMERALD_BRIGHT,
                action_ink: Color32::from_rgb(0x05, 0x13, 0x0E),
                warn: Color32::from_rgb(0xF5, 0xB8, 0x2E),
                danger: Color32::from_rgb(0xFF, 0x6B, 0x6B),
                ok: EMERALD_BRIGHT,
                net_down: EMERALD_BRIGHT,
                net_up: Color32::from_rgb(0xB8, 0xBC, 0xC4),
            },
            "brand_light" => Self {
                is_light: true,
                ground: Color32::from_rgb(0xF6, 0xF7, 0xF8),
                card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                input_ground: Color32::from_rgb(0xEC, 0xEE, 0xF0),
                hover: Color32::from_rgb(0xE3, 0xE6, 0xEA),
                rule: Color32::from_rgba_unmultiplied(17, 18, 20, 24),
                rule_strong: Color32::from_rgba_unmultiplied(17, 18, 20, 56),
                frame: Color32::from_rgba_unmultiplied(17, 18, 20, 38),
                ink: Color32::from_rgb(0x11, 0x12, 0x14),
                ink_muted: Color32::from_rgb(0x46, 0x4B, 0x53),
                ink_faint: Color32::from_rgb(0x59, 0x5F, 0x69),
                action: EMERALD_LIGHT_ACCENT,
                action_ink: Color32::WHITE,
                warn: Color32::from_rgb(0x8F, 0x52, 0x00),
                danger: Color32::from_rgb(0xC2, 0x1F, 0x28),
                ok: EMERALD_LIGHT_ACCENT,
                net_down: EMERALD_LIGHT_ACCENT,
                net_up: Color32::from_rgb(0x4F, 0x56, 0x61),
            },
            "graphite" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x0E, 0x10, 0x13),
                card: Color32::from_rgb(0x18, 0x1B, 0x20),
                input_ground: Color32::from_rgb(0x09, 0x0A, 0x0C),
                hover: Color32::from_rgb(0x20, 0x24, 0x2B),
                rule: Color32::from_rgb(0x25, 0x29, 0x30),
                rule_strong: Color32::from_rgb(0x38, 0x3E, 0x47),
                frame: Color32::from_rgb(0x2C, 0x31, 0x3A),
                ink: Color32::from_rgb(0xF3, 0xF4, 0xF6),
                ink_muted: Color32::from_rgb(0xA4, 0xAB, 0xB6),
                ink_faint: Color32::from_rgb(0x8E, 0x95, 0xA2),
                action: Color32::from_rgb(0x38, 0xBD, 0xF8),
                action_ink: Color32::from_rgb(0x04, 0x13, 0x1D),
                warn: Color32::from_rgb(0xF5, 0xB8, 0x2E),
                danger: Color32::from_rgb(0xFF, 0x6B, 0x6B),
                ok: Color32::from_rgb(0x2B, 0xD2, 0x7F),
                net_down: Color32::from_rgb(0x5A, 0xB4, 0xFF),
                net_up: Color32::from_rgb(0xB8, 0x96, 0xFF),
            },
            "mica" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x1C, 0x1F, 0x26),
                card: Color32::from_rgb(0x27, 0x2B, 0x35),
                input_ground: Color32::from_rgb(0x15, 0x17, 0x1D),
                hover: Color32::from_rgb(0x2F, 0x34, 0x40),
                rule: Color32::from_rgb(0x34, 0x39, 0x46),
                rule_strong: Color32::from_rgb(0x49, 0x50, 0x61),
                frame: Color32::from_rgb(0x3B, 0x41, 0x4F),
                ink: Color32::from_rgb(0xF5, 0xF7, 0xFA),
                ink_muted: Color32::from_rgb(0xB0, 0xB8, 0xC6),
                ink_faint: Color32::from_rgb(0x9C, 0xA4, 0xB4),
                action: Color32::from_rgb(0x60, 0xCD, 0xFF),
                action_ink: Color32::from_rgb(0x05, 0x16, 0x22),
                warn: Color32::from_rgb(0xF7, 0xC0, 0x3A),
                danger: Color32::from_rgb(0xFF, 0x78, 0x78),
                ok: Color32::from_rgb(0x40, 0xDA, 0x8D),
                net_down: Color32::from_rgb(0x6E, 0xC1, 0xFF),
                net_up: Color32::from_rgb(0xC5, 0xA6, 0xFF),
            },
            "nord" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x24, 0x29, 0x33),
                card: Color32::from_rgb(0x2E, 0x34, 0x40),
                input_ground: Color32::from_rgb(0x1D, 0x21, 0x2A),
                hover: Color32::from_rgb(0x3B, 0x42, 0x52),
                rule: Color32::from_rgb(0x43, 0x4C, 0x5E),
                rule_strong: Color32::from_rgb(0x55, 0x60, 0x76),
                frame: Color32::from_rgb(0x43, 0x4C, 0x5E),
                ink: Color32::from_rgb(0xEC, 0xEF, 0xF4),
                ink_muted: Color32::from_rgb(0xD8, 0xDE, 0xE9),
                ink_faint: Color32::from_rgb(0xA6, 0xB1, 0xC2),
                action: Color32::from_rgb(0x88, 0xC0, 0xD0),
                action_ink: Color32::from_rgb(0x1D, 0x21, 0x2A),
                warn: Color32::from_rgb(0xEB, 0xCB, 0x8B),
                danger: Color32::from_rgb(0xFF, 0x87, 0x87),
                ok: Color32::from_rgb(0xA3, 0xDE, 0x8C),
                net_down: Color32::from_rgb(0x88, 0xC0, 0xD0),
                net_up: Color32::from_rgb(0xCC, 0xB0, 0xFF),
            },
            "pump" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x1B, 0x1E, 0x22),
                card: Color32::from_rgb(0x0B, 0x0C, 0x0D),
                input_ground: Color32::from_rgb(0x0F, 0x11, 0x13),
                hover: Color32::from_rgb(0x25, 0x29, 0x30),
                rule: Color32::from_rgb(0x2F, 0x34, 0x3A),
                rule_strong: Color32::from_rgb(0x44, 0x4A, 0x52),
                frame: Color32::from_rgb(0x3A, 0x40, 0x48),
                ink: Color32::from_rgb(0xF1, 0xF1, 0xF1),
                ink_muted: Color32::from_rgb(0xAE, 0xB4, 0xBB),
                ink_faint: Color32::from_rgb(0x94, 0x9B, 0xA4),
                action: Color32::from_rgb(0xFF, 0xC6, 0x29),
                action_ink: Color32::from_rgb(0x16, 0x13, 0x0A),
                warn: Color32::from_rgb(0xFF, 0xC6, 0x29),
                danger: Color32::from_rgb(0xFF, 0x6E, 0x6E),
                ok: Color32::from_rgb(0x3A, 0xD8, 0x88),
                net_down: Color32::from_rgb(0x63, 0xB8, 0xFF),
                net_up: Color32::from_rgb(0xC0, 0x9E, 0xFF),
            },
            "taxi" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x0B, 0x0B, 0x0B),
                card: Color32::from_rgb(0x13, 0x13, 0x13),
                input_ground: Color32::from_rgb(0x05, 0x05, 0x05),
                hover: Color32::from_rgb(0x1C, 0x1C, 0x1C),
                rule: Color32::from_rgb(0x26, 0x26, 0x26),
                rule_strong: Color32::from_rgb(0x3A, 0x3A, 0x3A),
                frame: Color32::from_rgb(0x33, 0x33, 0x33),
                ink: Color32::from_rgb(0xED, 0xED, 0xED),
                ink_muted: Color32::from_rgb(0xA6, 0xA6, 0xA6),
                ink_faint: Color32::from_rgb(0x8D, 0x8D, 0x8D),
                action: Color32::from_rgb(0xFF, 0x52, 0x47),
                action_ink: Color32::from_rgb(0x0B, 0x0B, 0x0B),
                warn: Color32::from_rgb(0xF5, 0xB8, 0x2E),
                danger: Color32::from_rgb(0xFF, 0x6B, 0x6B),
                ok: Color32::from_rgb(0x2B, 0xD2, 0x7F),
                net_down: Color32::from_rgb(0x5A, 0xB4, 0xFF),
                net_up: Color32::from_rgb(0xB8, 0x96, 0xFF),
            },
            "ferraris" => Self {
                is_light: true,
                ground: Color32::from_rgb(0xE8, 0xE5, 0xDE),
                card: Color32::from_rgb(0xF3, 0xF1, 0xEC),
                input_ground: Color32::from_rgb(0xF6, 0xF4, 0xEF),
                hover: Color32::from_rgb(0xDC, 0xD8, 0xCF),
                rule: Color32::from_rgb(0xC6, 0xC0, 0xB5),
                rule_strong: Color32::from_rgb(0x9E, 0x98, 0x8C),
                frame: Color32::from_rgb(0xB4, 0xAE, 0xA2),
                ink: Color32::from_rgb(0x1A, 0x1A, 0x1A),
                ink_muted: Color32::from_rgb(0x4B, 0x48, 0x43),
                ink_faint: Color32::from_rgb(0x55, 0x52, 0x4C),
                action: Color32::from_rgb(0xB8, 0x0E, 0x2A),
                action_ink: Color32::WHITE,
                warn: Color32::from_rgb(0x82, 0x49, 0x00),
                danger: Color32::from_rgb(0xB8, 0x0E, 0x2A),
                ok: Color32::from_rgb(0x09, 0x64, 0x3D),
                net_down: Color32::from_rgb(0x0A, 0x50, 0xAD),
                net_up: Color32::from_rgb(0x59, 0x31, 0xA8),
            },
            "datamatics" => Self {
                is_light: false,
                ground: Color32::from_rgb(0x00, 0x00, 0x00),
                card: Color32::from_rgb(0x08, 0x08, 0x08),
                input_ground: Color32::from_rgb(0x00, 0x00, 0x00),
                hover: Color32::from_rgb(0x1A, 0x1A, 0x1A),
                rule: Color32::from_rgb(0x4A, 0x4A, 0x4A),
                rule_strong: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                frame: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                ink: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                ink_muted: Color32::from_rgb(0xC8, 0xC8, 0xC8),
                ink_faint: Color32::from_rgb(0x96, 0x96, 0x96),
                action: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                action_ink: Color32::from_rgb(0x00, 0x00, 0x00),
                warn: Color32::from_rgb(0xFF, 0xCC, 0x33),
                danger: Color32::from_rgb(0xFF, 0x6B, 0x6B),
                ok: Color32::from_rgb(0x36, 0xE0, 0x8A),
                net_down: Color32::from_rgb(0x63, 0xBC, 0xFF),
                net_up: Color32::from_rgb(0xC4, 0xA6, 0xFF),
            },
            "paper" => Self {
                is_light: true,
                ground: Color32::from_rgb(0xF6, 0xF3, 0xEC),
                card: Color32::from_rgb(0xFF, 0xFD, 0xF9),
                input_ground: Color32::from_rgb(0xED, 0xE9, 0xE0),
                hover: Color32::from_rgb(0xE6, 0xE1, 0xD6),
                rule: Color32::from_rgb(0xD5, 0xCF, 0xC2),
                rule_strong: Color32::from_rgb(0xA4, 0x9B, 0x8B),
                frame: Color32::from_rgb(0xC4, 0xBD, 0xAE),
                ink: Color32::from_rgb(0x18, 0x17, 0x15),
                ink_muted: Color32::from_rgb(0x4F, 0x4C, 0x45),
                ink_faint: Color32::from_rgb(0x5C, 0x58, 0x50),
                action: Color32::from_rgb(0x00, 0x72, 0x37),
                action_ink: Color32::WHITE,
                warn: Color32::from_rgb(0x8A, 0x4E, 0x00),
                danger: Color32::from_rgb(0xBD, 0x1A, 0x24),
                ok: Color32::from_rgb(0x00, 0x72, 0x37),
                net_down: Color32::from_rgb(0x0B, 0x58, 0xBD),
                net_up: Color32::from_rgb(0x5C, 0x33, 0xAD),
            },
            "receipt" => Self {
                is_light: true,
                ground: Color32::from_rgb(0xFA, 0xFA, 0xF7),
                card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                input_ground: Color32::from_rgb(0xEF, 0xEF, 0xEA),
                hover: Color32::from_rgb(0xE6, 0xE6, 0xE0),
                rule: Color32::from_rgb(0xDA, 0xDA, 0xD4),
                rule_strong: Color32::from_rgb(0xAC, 0xAC, 0xA6),
                frame: Color32::from_rgb(0xCF, 0xCF, 0xC9),
                ink: Color32::from_rgb(0x11, 0x11, 0x11),
                ink_muted: Color32::from_rgb(0x4E, 0x4E, 0x4E),
                ink_faint: Color32::from_rgb(0x5E, 0x5E, 0x5E),
                action: Color32::from_rgb(0x11, 0x11, 0x11),
                action_ink: Color32::WHITE,
                warn: Color32::from_rgb(0x8C, 0x50, 0x00),
                danger: Color32::from_rgb(0xBE, 0x1A, 0x24),
                ok: Color32::from_rgb(0x0A, 0x6B, 0x42),
                net_down: Color32::from_rgb(0x0B, 0x58, 0xBD),
                net_up: Color32::from_rgb(0x5C, 0x33, 0xAD),
            },
            _ => Self {
                // "label" (Obsidian Linear + EU Energy Label A-G)
                is_light: false,
                ground: Color32::from_rgb(0x09, 0x0B, 0x0F),
                card: Color32::from_rgb(0x10, 0x13, 0x1A),
                input_ground: Color32::from_rgb(0x07, 0x09, 0x0D),
                hover: Color32::from_rgb(0x16, 0x1B, 0x25),
                rule: Color32::from_rgb(0x1D, 0x22, 0x2E),
                rule_strong: Color32::from_rgb(0x2A, 0x32, 0x42),
                frame: Color32::from_rgb(0x24, 0x2B, 0x38),
                ink: Color32::from_rgb(0xF2, 0xF5, 0xF9),
                ink_muted: Color32::from_rgb(0x98, 0xA2, 0xB3),
                ink_faint: Color32::from_rgb(0x85, 0x90, 0xA3),
                action: Color32::from_rgb(0x22, 0xC5, 0x5E),
                action_ink: Color32::from_rgb(0x04, 0x13, 0x09),
                warn: Color32::from_rgb(0xF5, 0xB8, 0x2E),
                danger: Color32::from_rgb(0xFF, 0x6B, 0x6B),
                ok: Color32::from_rgb(0x22, 0xC5, 0x5E),
                net_down: Color32::from_rgb(0x5A, 0xA9, 0xFF),
                net_up: Color32::from_rgb(0xB4, 0x8C, 0xFF),
            },
        }
    }
}

/// Synchronizes `egui::Visuals` with the active light/dark `ThemePalette` so native controls
/// (TextEdit, ComboBox, Checkbox, Slider, scrollbars, selection highlights, tooltips) match.
pub fn apply_egui_visuals(ctx: &egui::Context, pal: &ThemePalette) {
    let mut v = if pal.is_light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.override_text_color = Some(pal.ink);
    v.panel_fill = pal.ground;
    v.window_fill = pal.card;
    v.window_stroke = Stroke::new(1.0_f32, pal.frame);
    v.window_rounding = Rounding::same(8.0);
    v.extreme_bg_color = pal.input_ground;
    v.faint_bg_color = pal.card;
    v.selection.bg_fill = pal.action.gamma_multiply(if pal.is_light { 0.22 } else { 0.28 });
    v.selection.stroke = Stroke::new(1.0_f32, pal.action);
    v.slider_trailing_fill = true;

    v.widgets.noninteractive.bg_fill = pal.card;
    v.widgets.noninteractive.weak_bg_fill = pal.card;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.rule);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.ink);

    v.widgets.inactive.bg_fill = pal.input_ground;
    v.widgets.inactive.weak_bg_fill = pal.input_ground;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.rule);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.inactive.rounding = Rounding::same(6.0);

    v.widgets.hovered.bg_fill = pal.hover;
    v.widgets.hovered.weak_bg_fill = pal.hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.rule_strong);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.hovered.rounding = Rounding::same(6.0);

    v.widgets.active.bg_fill = pal.hover;
    v.widgets.active.weak_bg_fill = pal.hover;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.action);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.active.rounding = Rounding::same(6.0);

    v.widgets.open.bg_fill = pal.card;
    v.widgets.open.weak_bg_fill = pal.card;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.action);
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, pal.ink);
    v.widgets.open.rounding = Rounding::same(6.0);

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
            _ => Color32::from_rgb(0xFF, 0x82, 0x82), // G (>= 4.5:1 even on nord card #2E3440)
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

/// Draws the signature EU Energy Label pointed arrow (or crisp outline pill in brand themes).
pub fn draw_class_arrow(
    painter: &egui::Painter,
    rect: Rect,
    tip_width: f32,
    fill: Color32,
    text: &str,
    pal: &ThemePalette,
    font_size: f32,
) {
    if is_brand() {
        let pill = Rect::from_min_size(rect.min, Vec2::new(rect.height() + 6.0, rect.height()));
        let stroke_col = if pal.is_light {
            class_number_color_for(text, pal, false)
        } else {
            fill
        };
        painter.rect(
            pill,
            Rounding::same(rect.height() * 0.5),
            Color32::TRANSPARENT,
            Stroke::new(1.5_f32, stroke_col),
        );
        painter.text(
            pill.center(),
            egui::Align2::CENTER_CENTER,
            text,
            FontId::monospace(font_size),
            pal.ink,
        );
        let _ = tip_width;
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

    painter.add(Shape::convex_polygon(pts, fill, Stroke::NONE));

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
        FontId::monospace(font_size),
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

/// Draws a crisp status LED dot (brand accent for local, ink/sky for LAN).
pub fn draw_status_led(painter: &egui::Painter, center: Pos2, is_lan: bool, pal: &ThemePalette) {
    let col = if is_lan { pal.net_down } else { pal.action };
    painter.circle_filled(center, 6.0, col.gamma_multiply(0.20));
    painter.circle_filled(center, 3.2, col);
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

/// A flat card: one elevated fill, one fine 1px light edge (`pal.rule`).
pub fn card<R>(
    ui: &mut egui::Ui,
    pal: &ThemePalette,
    rounding: f32,
    inner_padding: Vec2,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::none()
        .fill(pal.card)
        .stroke(Stroke::new(1.0_f32, pal.rule))
        .rounding(Rounding::same(rounding.min(8.0)))
        .inner_margin(egui::Margin::symmetric(inner_padding.x, inner_padding.y))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add_contents(ui)
        })
        .inner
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

/// A label / tabular-mono value / sub-line figure (used three across). Sub-line may be empty.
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
                .font(FontId::proportional(TYPE_SM))
                .color(pal.ink_muted),
        );
        ui.label(
            egui::RichText::new(value)
                .font(FontId::monospace(TYPE_LG))
                .strong()
                .color(pal.ink),
        );
        if !sub.is_empty() {
            ui.label(
                egui::RichText::new(sub)
                    .font(FontId::proportional(TYPE_XS))
                    .color(sub_col.unwrap_or(pal.ink_faint)),
            );
        }
    });
}

/// The quietest text color in the active palette, guaranteed >= 4.5:1 WCAG AA on ground and card.
pub fn faint(pal: &ThemePalette) -> Color32 {
    pal.ink_faint
}

/// Legend dot: filled for a measured value, a ring for an estimate.
pub fn draw_legend_dot(painter: &egui::Painter, center: Pos2, col: Color32, filled: bool) {
    if filled {
        painter.circle_filled(center, 3.6, col);
    } else {
        painter.circle_stroke(center, 3.0, Stroke::new(1.6_f32, col));
    }
}

/// Display name of a theme in the current language.
pub fn theme_label(id: &str) -> &'static str {
    use crate::i18n::t;
    match id {
        "brand" => t("Strom-Widget (Dunkel)", "Strom-Widget (Dark)"),
        "brand_light" => t("Strom-Widget (Hell)", "Strom-Widget (Light)"),
        "label" => t("Energielabel (EU A-G)", "Energy label (EU A-G)"),
        "graphite" => t("Graphit", "Graphite"),
        "mica" => "Windows 11 Mica",
        "pump" => t("Zapfs\u{00e4}ule", "Gas pump"),
        "taxi" => t("Taxameter", "Taximeter"),
        "ferraris" => t("Ferraris-Z\u{00e4}hler", "Ferraris meter"),
        "datamatics" => "Datamatics",
        "nord" => "Nord",
        "paper" => t("Papier", "Paper"),
        "receipt" => t("Kassenbon", "Receipt"),
        _ => t("Strom-Widget (Dunkel)", "Strom-Widget (Dark)"),
    }
}

/// Arc as a polyline: `start` and `sweep` in radians, clockwise on screen, 0 = to the right.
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

/// A rounded bar segment with diagonal hatching: shows an estimated component cleanly.
pub fn draw_hatched(painter: &egui::Painter, rect: Rect, base: Color32, line: Color32) {
    painter.rect_filled(rect, Rounding::same(2.5), base);
    let clip = painter.with_clip_rect(rect.shrink(0.5));
    let stroke = Stroke::new(1.6_f32, line);
    let h = rect.height();
    let mut x = rect.left() - h;
    while x < rect.right() + h {
        clip.line_segment(
            [Pos2::new(x, rect.bottom()), Pos2::new(x + h, rect.top())],
            stroke,
        );
        x += 4.5;
    }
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

    #[test]
    fn all_themes_pass_wcag_aa_contrast_across_all_text_and_semantic_tokens() {
        for &id in THEMES {
            let pal = ThemePalette::for_id(id);
            let brand = is_brand_theme(id);
            let surfaces = [("ground", pal.ground), ("card", pal.card)];

            for (sname, bg) in surfaces {
                let pairs = [
                    ("ink", pal.ink),
                    ("ink_muted", pal.ink_muted),
                    ("ink_faint", pal.ink_faint),
                    ("action", pal.action),
                    ("warn", pal.warn),
                    ("danger", pal.danger),
                    ("ok", pal.ok),
                    ("net_down", pal.net_down),
                    ("net_up", pal.net_up),
                ];
                for (tname, fg) in pairs {
                    let cr = contrast_ratio(fg, bg);
                    assert!(
                        cr >= 4.5,
                        "theme '{id}' token '{tname}' on '{sname}' failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                    );
                }

                for cls in ["A", "B", "C", "D", "E", "F", "G"] {
                    let fg = class_number_color_for(cls, &pal, brand);
                    let cr = contrast_ratio(fg, bg);
                    assert!(
                        cr >= 4.5,
                        "theme '{id}' class '{cls}' on '{sname}' failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                    );
                }
            }

            let btn_cr = contrast_ratio(pal.action_ink, pal.action);
            assert!(
                btn_cr >= 4.5,
                "theme '{id}' action_ink on action failed WCAG AA: {btn_cr:.2}:1 (< 4.5:1)"
            );

            // Interactive surfaces (inputs, segmented switches, hover rows) must also stay WCAG AA.
            for (sname, bg) in [("input_ground", pal.input_ground), ("hover", pal.hover)] {
                for (tname, fg) in [("ink", pal.ink), ("ink_muted", pal.ink_muted), ("action", pal.action)] {
                    let cr = contrast_ratio(fg, bg);
                    assert!(
                        cr >= 4.5,
                        "theme '{id}' token '{tname}' on '{sname}' failed WCAG AA: {cr:.2}:1 (< 4.5:1)"
                    );
                }
            }
        }
    }

    #[test]
    fn brand_light_is_registered_and_labeled() {
        assert!(THEMES.contains(&"brand_light"));
        let pal = ThemePalette::for_id("brand_light");
        assert!(pal.is_light);
        assert!(!ThemePalette::for_id("brand").is_light);
        assert!(is_brand_theme("brand_light"));
        assert!(!theme_label("brand_light").is_empty());
    }
}
