//! Software Direct2D + DirectWrite renderer for the 5 native hover popover cards
//! (`Power`, `CPU`, `RAM`, `GPU`, `Network`).
//!
//! RAM-light lifecycle:
//! - `dib` (`~348x400` px) is allocated ONLY while hovering and released cleanly via
//!   `release_surface()` 10 seconds after the popover hides.
//! - Reuses `AppIconCache` (hard-capped at 32 entries x 16x16 BGRA = 32 KiB).
//! - Pure grayscale DirectWrite anti-aliasing with tabular figures (`tnum`) for crisp
//!   rendering on `UpdateLayeredWindow(..., ULW_ALPHA)`.

use crate::app_icons::{AppIconCache, ICON_PX};
use crate::hover_layout::{
    compute_hover_layout, HoverCardColors, HoverHitTarget, HoverKind, HoverLayoutRects, HoverRow,
    HoverSnapshot, CARD_PAD_X, CARD_R, ROW_H, SPARK_CARD_H, SPARK_CARD_W,
};
use crate::strip_layout::PillRgba;
use std::path::Path;
use std::ptr;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1PathGeometry,
    ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;

#[inline]
fn d2d_color(c: PillRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

struct HoverDib {
    hdc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    w_px: i32,
    h_px: i32,
}

impl HoverDib {
    fn new(w_px: i32, h_px: i32) -> Result<Self, String> {
        let w = w_px.max(1);
        let h = h_px.max(1);
        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return Err("Hover CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                bmiColors: [Default::default()],
            };
            let mut bits_ptr: *mut std::ffi::c_void = ptr::null_mut();
            let bitmap = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(hdc);
                    return Err(format!("Hover CreateDIBSection failed: {e}"));
                }
            };
            if bits_ptr.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(hdc);
                return Err("Hover CreateDIBSection returned null buffer".into());
            }
            let old_obj = SelectObject(hdc, bitmap);
            Ok(Self {
                hdc,
                bitmap,
                old_obj,
                bits: bits_ptr.cast::<u8>(),
                w_px: w,
                h_px: h,
            })
        }
    }

    fn pixels(&self) -> &[u8] {
        let len = (self.w_px as usize)
            .saturating_mul(self.h_px as usize)
            .saturating_mul(4);
        unsafe { std::slice::from_raw_parts(self.bits, len) }
    }
}

impl Drop for HoverDib {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.hdc, self.old_obj);
                }
                if !self.bitmap.is_invalid() {
                    let _ = DeleteObject(self.bitmap);
                }
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

pub struct HoverRenderResult {
    pub hdc: HDC,
    pub layout: HoverLayoutRects,
    pub w_px: i32,
    pub h_px: i32,
}

pub struct HoverRenderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1DCRenderTarget>,
    round_stroke: Option<ID2D1StrokeStyle>,
    fmt_title: IDWriteTextFormat,
    fmt_sub: IDWriteTextFormat,
    fmt_hero: IDWriteTextFormat,
    fmt_hero_unit: IDWriteTextFormat,
    fmt_meta_lbl: IDWriteTextFormat,
    fmt_meta_lbl_r: IDWriteTextFormat,
    fmt_meta_val: IDWriteTextFormat,
    fmt_sec: IDWriteTextFormat,
    fmt_row: IDWriteTextFormat,
    fmt_row_val: IDWriteTextFormat,
    fmt_badge: IDWriteTextFormat,
    fmt_footer: IDWriteTextFormat,
    typography: Option<IDWriteTypography>,
    dib: Option<HoverDib>,
    icons: AppIconCache,
}

impl HoverRenderer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| format!("Hover D2D1CreateFactory failed: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("Hover DWriteCreateFactory failed: {e}"))?;
            Self::with_factories(d2d, dwrite)
        }
    }

    /// Creates a `HoverRenderer` reusing the existing `StripRenderer` Direct2D & DirectWrite
    /// factories (avoids duplicate COM factory initialization on first hover).
    pub fn with_factories(d2d: ID2D1Factory, dwrite: IDWriteFactory) -> Result<Self, String> {
        unsafe {
            let make_fmt = |size: f32, weight, right: bool, trim: bool| -> Result<IDWriteTextFormat, String> {
                let try_f = |name: PCWSTR| {
                    dwrite.CreateTextFormat(
                        name,
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!(""),
                    )
                };
                let fmt = try_f(w!("Segoe UI Variable Text"))
                    .or_else(|_| try_f(w!("Segoe UI")))
                    .map_err(|e| format!("Hover CreateTextFormat failed: {e}"))?;
                let _ = fmt.SetTextAlignment(if right {
                    DWRITE_TEXT_ALIGNMENT_TRAILING
                } else {
                    DWRITE_TEXT_ALIGNMENT_LEADING
                });
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if trim {
                    if let Ok(ellipsis) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
                        let trimming = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = fmt.SetTrimming(&trimming, &ellipsis);
                    }
                }
                Ok(fmt)
            };

            let typography = dwrite.CreateTypography().ok();
            if let Some(ref typo) = typography {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
            }

            let round_stroke = d2d
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        ..Default::default()
                    },
                    None,
                )
                .ok();

            let fmt_title = make_fmt(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_sub = make_fmt(11.0, DWRITE_FONT_WEIGHT_REGULAR, true, true)?;
            let fmt_hero = make_fmt(28.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_hero_unit = make_fmt(12.5, DWRITE_FONT_WEIGHT_REGULAR, false, false)?;
            let fmt_meta_lbl = make_fmt(10.5, DWRITE_FONT_WEIGHT_REGULAR, false, true)?;
            let fmt_meta_lbl_r = make_fmt(10.5, DWRITE_FONT_WEIGHT_REGULAR, true, true)?;
            let fmt_meta_val = make_fmt(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_sec = make_fmt(11.0, DWRITE_FONT_WEIGHT_MEDIUM, false, false)?;
            let fmt_row = make_fmt(12.0, DWRITE_FONT_WEIGHT_MEDIUM, false, true)?;
            let fmt_row_val = make_fmt(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, true, false)?;
            let fmt_badge = make_fmt(10.0, DWRITE_FONT_WEIGHT_REGULAR, false, false)?;
            let fmt_footer = make_fmt(11.5, DWRITE_FONT_WEIGHT_MEDIUM, false, true)?;

            let mut r = Self {
                d2d,
                dwrite,
                rt: None,
                round_stroke,
                fmt_title,
                fmt_sub,
                fmt_hero,
                fmt_hero_unit,
                fmt_meta_lbl,
                fmt_meta_lbl_r,
                fmt_meta_val,
                fmt_sec,
                fmt_row,
                fmt_row_val,
                fmt_badge,
                fmt_footer,
                typography,
                dib: None,
                icons: AppIconCache::new(),
            };
            r.recreate_target()?;
            Ok(r)
        }
    }

    fn recreate_target(&mut self) -> Result<(), String> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = unsafe { self.d2d.CreateDCRenderTarget(&props) }
            .map_err(|e| format!("Hover CreateDCRenderTarget failed: {e}"))?;
        unsafe {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        self.rt = Some(rt);
        Ok(())
    }

    /// Drops the DIB surface after hover closes so idle memory returns straight back to baseline.
    pub fn release_surface(&mut self) {
        self.dib = None;
    }

    fn layout_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
        tabular: bool,
    ) -> Option<(IDWriteTextLayout, f32, f32, f32)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let len = wide.len() as u32;
        let layout = unsafe {
            self.dwrite
                .CreateTextLayout(&wide, fmt, max_w.max(8.0), max_h.max(8.0))
                .ok()?
        };
        if tabular {
            if let Some(ref typo) = self.typography {
                let _ = unsafe {
                    layout.SetTypography(
                        typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: len,
                        },
                    )
                };
            }
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.GetMetrics(&mut m);
        }
        Some((layout, m.widthIncludingTrailingWhitespace.ceil(), m.height.max(1.0), m.top))
    }

    pub fn render(
        &mut self,
        snap: &HoverSnapshot,
        scale_factor: f32,
        hover_target: HoverHitTarget,
    ) -> Result<HoverRenderResult, String> {
        let sf = scale_factor.clamp(1.0, 4.0);
        let layout = compute_hover_layout(snap);
        let w_px = (layout.win_w * sf).ceil().max(1.0) as i32;
        let h_px = (layout.win_h * sf).ceil().max(1.0) as i32;

        // Grow-only DIB capacity: never destroy/recreate DC+DIB when switching to a shorter card!
        if self
            .dib
            .as_ref()
            .is_none_or(|d| d.w_px != w_px || h_px > d.h_px)
        {
            self.dib = Some(HoverDib::new(w_px, h_px)?);
        }

        // Pre-warm icon cache for visible rows (at most 5 entries, cached up to 32 total) so
        // `draw_card` borrows `&[u8]` directly from `self.icons` with zero per-frame Vec clones.
        for row in snap.rows.iter().take(layout.row_count) {
            if let Some(ref exe) = row.exe_path {
                self.icons.warm(exe);
            }
        }

        let hdc = self.dib.as_ref().unwrap().hdc;
        for attempt in 0..2 {
            if self.rt.is_none() {
                self.recreate_target()?;
            }
            let rt = self.rt.as_ref().unwrap();
            match self.draw_card(rt, hdc, w_px, h_px, sf, snap, &layout, hover_target) {
                Ok(()) => break,
                Err(hr) if hr == D2DERR_RECREATE_TARGET && attempt == 0 => {
                    self.rt = None;
                    continue;
                }
                Err(hr) => return Err(format!("Hover Direct2D draw failed (0x{hr:08X})")),
            }
        }

        Ok(HoverRenderResult {
            hdc,
            layout,
            w_px,
            h_px,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_card(
        &self,
        rt: &ID2D1DCRenderTarget,
        hdc: HDC,
        w_px: i32,
        h_px: i32,
        sf: f32,
        snap: &HoverSnapshot,
        layout: &HoverLayoutRects,
        hover_target: HoverHitTarget,
    ) -> Result<(), i32> {
        let base: ID2D1RenderTarget = rt.cast().map_err(|e| e.code().0)?;
        let base = &base;
        let colors = HoverCardColors::for_taskbar(snap.light_taskbar);
        let accent = colors.accent_for(snap.kind);
        let rect = RECT {
            left: 0,
            top: 0,
            right: w_px,
            bottom: h_px,
        };

        unsafe {
            rt.BindDC(hdc, &rect).map_err(|e| e.code().0)?;
            base.SetDpi(sf * 96.0, sf * 96.0);
            base.BeginDraw();
            base.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let brush: ID2D1SolidColorBrush = base
                .CreateSolidColorBrush(&d2d_color(colors.text), None)
                .map_err(|e| {
                    let _ = base.EndDraw(None, None);
                    e.code().0
                })?;

            // 1. Soft 3-layer drop shadow
            let c = layout.card;
            for (expand, dy, alpha) in [
                (5.0_f32, 3.0_f32, if colors.is_light { 0.05 } else { 0.11 }),
                (2.8_f32, 1.8_f32, if colors.is_light { 0.07 } else { 0.15 }),
                (1.2_f32, 0.8_f32, if colors.is_light { 0.08 } else { 0.17 }),
            ] {
                brush.SetColor(&d2d_color(PillRgba::rgba(0, 0, 0, alpha)));
                let sr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: c.left - expand,
                        top: c.top + dy - expand * 0.4,
                        right: c.right + expand,
                        bottom: c.bottom + dy + expand * 0.6,
                    },
                    radiusX: CARD_R + expand * 0.5,
                    radiusY: CARD_R + expand * 0.5,
                };
                base.FillRoundedRectangle(&sr, &brush);
            }

            // 2. Card surface + 1px crisp border
            let card_rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: c.left,
                    top: c.top,
                    right: c.right,
                    bottom: c.bottom,
                },
                radiusX: CARD_R,
                radiusY: CARD_R,
            };
            brush.SetColor(&d2d_color(colors.bg));
            base.FillRoundedRectangle(&card_rr, &brush);
            brush.SetColor(&d2d_color(colors.border));
            base.DrawRoundedRectangle(&card_rr, &brush, 1.0, None);

            let inner_l = c.left + CARD_PAD_X;
            let inner_r = c.right - CARD_PAD_X;
            let inner_w = inner_r - inner_l;

            let draw_text = |text: &str,
                             fmt: &IDWriteTextFormat,
                             x: f32,
                             y_center: f32,
                             max_w: f32,
                             col: PillRgba,
                             tabular: bool| {
                if let Some((tl, _, h, top)) = self.layout_text(text, fmt, max_w, 42.0, tabular) {
                    brush.SetColor(&d2d_color(col));
                    base.DrawTextLayout(
                        D2D_POINT_2F {
                            x,
                            y: y_center - top - h * 0.5,
                        },
                        &tl,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            };

            // 3. Header (monochrome icon + title + right-aligned subtitle)
            let h_cy = layout.header_y + 10.0;
            self.draw_header_icon(base, &brush, snap.kind, inner_l + 7.0, h_cy, accent);
            let title_x = inner_l + 21.0;
            let mut title_w = 90.0_f32;
            if let Some((tl, tw, th, ttop)) = self.layout_text(&snap.title, &self.fmt_title, 150.0, 24.0, false) {
                title_w = tw;
                brush.SetColor(&d2d_color(colors.text));
                base.DrawTextLayout(
                    D2D_POINT_2F {
                        x: title_x,
                        y: h_cy - ttop - th * 0.5,
                    },
                    &tl,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            if !snap.subtitle.is_empty() {
                let sub_x = title_x + title_w + 10.0;
                let sub_w = (inner_r - sub_x).max(20.0);
                draw_text(&snap.subtitle, &self.fmt_sub, sub_x, h_cy, sub_w, colors.muted, false);
            }

            // 4. Hero row (value + unit + label/subline | right sparkline)
            let hero_cy = layout.hero_y + 16.0;
            let mut hx = inner_l;
            if snap.kind == HoverKind::Net {
                // Down arrow inline next to hero value
                self.draw_arrow(base, &brush, hx + 4.5, hero_cy, true, colors.pill.net_down);
                hx += 13.0;
            }
            let mut hero_val_w = 0.0_f32;
            if let Some((tl, tw, th, ttop)) =
                self.layout_text(&snap.hero_value, &self.fmt_hero, 150.0, 38.0, true)
            {
                hero_val_w = tw;
                brush.SetColor(&d2d_color(colors.text));
                base.DrawTextLayout(
                    D2D_POINT_2F {
                        x: hx,
                        y: hero_cy - ttop - th * 0.5,
                    },
                    &tl,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let ux = hx + hero_val_w + 3.0;
            let mut unit_w = 0.0_f32;
            if let Some((tl, tw, th, ttop)) =
                self.layout_text(&snap.hero_unit, &self.fmt_hero_unit, 64.0, 22.0, false)
            {
                unit_w = tw;
                brush.SetColor(&d2d_color(colors.muted));
                base.DrawTextLayout(
                    D2D_POINT_2F {
                        x: ux,
                        y: hero_cy + 4.0 - ttop - th * 0.5,
                    },
                    &tl,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            if !snap.hero_label.is_empty() {
                draw_text(
                    &snap.hero_label,
                    &self.fmt_meta_lbl,
                    ux + unit_w + 6.0,
                    hero_cy + 4.0,
                    76.0,
                    colors.faint,
                    false,
                );
            }
            if let Some(ref subline) = snap.hero_subline {
                let sy = layout.hero_y + 34.0;
                if snap.kind == HoverKind::Net {
                    self.draw_arrow(base, &brush, inner_l + 4.0, sy, false, colors.pill.net_up);
                    draw_text(subline, &self.fmt_meta_lbl, inner_l + 12.0, sy, 140.0, colors.muted, true);
                } else {
                    draw_text(subline, &self.fmt_meta_lbl, inner_l, sy, 160.0, colors.muted, true);
                }
            }

            // Area sparkline on right
            self.draw_sparkline(
                base,
                &brush,
                inner_r - SPARK_CARD_W,
                layout.hero_y + 6.0,
                SPARK_CARD_W,
                SPARK_CARD_H,
                &snap.spark_samples,
                snap.spark_fixed_100,
                accent,
                colors.divider,
            );

            // 5. 3-column metadata trio
            let col_w = inner_w / 3.0;
            for (i, (mlbl, mval, munit)) in snap.meta.iter().enumerate() {
                let mx = inner_l + i as f32 * col_w;
                draw_text(mlbl, &self.fmt_meta_lbl, mx, layout.meta_y + 7.0, col_w - 4.0, colors.muted, false);
                let mut vw = 0.0_f32;
                if let Some((tl, tw, th, ttop)) =
                    self.layout_text(mval, &self.fmt_meta_val, col_w - 4.0, 20.0, true)
                {
                    vw = tw;
                    brush.SetColor(&d2d_color(colors.text));
                    base.DrawTextLayout(
                        D2D_POINT_2F {
                            x: mx,
                            y: layout.meta_y + 24.0 - ttop - th * 0.5,
                        },
                        &tl,
                        &brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
                if !munit.is_empty() {
                    let rem_w = (col_w - vw - 6.0).max(0.0);
                    if rem_w > 8.0 {
                        draw_text(
                            munit,
                            &self.fmt_meta_lbl,
                            mx + vw + 2.5,
                            layout.meta_y + 24.5,
                            rem_w,
                            colors.muted,
                            false,
                        );
                    }
                }
            }

            // 6. Divider + section heading
            brush.SetColor(&d2d_color(colors.divider));
            base.DrawLine(
                D2D_POINT_2F { x: c.left + 1.0, y: layout.div1_y },
                D2D_POINT_2F { x: c.right - 1.0, y: layout.div1_y },
                &brush,
                1.0,
                None,
            );
            let sy = layout.section_y + 8.0;
            draw_text(&snap.section_title, &self.fmt_sec, inner_l, sy, 150.0, colors.muted, false);
            if let Some(ref c2) = snap.col2_header {
                draw_text(c2, &self.fmt_meta_lbl_r, inner_r - 62.0, sy, 62.0, colors.faint, false);
                draw_text(
                    &snap.col1_header,
                    &self.fmt_meta_lbl_r,
                    inner_r - 132.0,
                    sy,
                    66.0,
                    colors.faint,
                    false,
                );
            } else {
                draw_text(
                    &snap.col1_header,
                    &self.fmt_meta_lbl_r,
                    inner_r - 78.0,
                    sy,
                    78.0,
                    colors.faint,
                    false,
                );
            }

            // 7. Top-5 rows (app icon + name + xN badge + tag + tabular values + progress bar)
            let has_col2 = snap.col2_header.is_some();
            for (idx, row) in snap.rows.iter().take(layout.row_count).enumerate() {
                let ry = layout.rows_y + idx as f32 * ROW_H;
                let bar_color = row.accent_override.unwrap_or_else(|| {
                    if snap.kind == HoverKind::Power {
                        match row.category_icon {
                            1 => colors.pill.cpu,
                            2 => colors.pill.gpu,
                            3 => colors.pill.warn,
                            4 => colors.pill.ok,
                            _ => accent,
                        }
                    } else {
                        accent
                    }
                });
                let icon_px = row
                    .exe_path
                    .as_deref()
                    .and_then(|exe| self.icons.get_cached(exe));
                self.draw_row(
                    base,
                    &brush,
                    row,
                    icon_px,
                    inner_l,
                    inner_r,
                    ry,
                    has_col2,
                    bar_color,
                    &colors,
                );
            }

            // 8. Rest summary line
            if let (Some(rest_y), Some((ref rl, ref rr))) = (layout.rest_y, &snap.rest_summary) {
                let cy = rest_y + 9.0;
                draw_text(rl, &self.fmt_meta_lbl, inner_l + 22.0, cy, 155.0, colors.faint, false);
                if has_col2 {
                    if let Some(ref r2) = snap.rest_secondary {
                        draw_text(r2, &self.fmt_meta_lbl_r, inner_r - 62.0, cy, 62.0, colors.faint, true);
                    }
                    draw_text(rr, &self.fmt_meta_lbl_r, inner_r - 132.0, cy, 66.0, colors.faint, true);
                } else {
                    draw_text(rr, &self.fmt_meta_lbl_r, inner_r - 78.0, cy, 78.0, colors.faint, true);
                }
            }

            // 9. Optional inline Admin-ETW CTA banner
            if let (Some(cta), Some(ref text)) = (layout.cta_rect, &snap.cta_text) {
                let hovered = hover_target == HoverHitTarget::EnableAdminMode;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cta.left,
                        top: cta.top,
                        right: cta.right,
                        bottom: cta.bottom,
                    },
                    radiusX: 7.0,
                    radiusY: 7.0,
                };
                brush.SetColor(&d2d_color(if hovered {
                    colors.cta_bg.with_alpha(colors.cta_bg.a + 0.08)
                } else {
                    colors.cta_bg
                }));
                base.FillRoundedRectangle(&rr, &brush);
                brush.SetColor(&d2d_color(colors.cta_border));
                base.DrawRoundedRectangle(&rr, &brush, 1.0, None);
                self.draw_shield_mini(
                    base,
                    &brush,
                    cta.left + 12.0,
                    (cta.top + cta.bottom) * 0.5,
                    colors.pill.ok,
                );
                draw_text(
                    text,
                    &self.fmt_badge,
                    cta.left + 22.0,
                    (cta.top + cta.bottom) * 0.5,
                    (cta.right - cta.left) - 28.0,
                    colors.text,
                    false,
                );
            }

            // 10. Footer divider + 2 clickable icon buttons
            brush.SetColor(&d2d_color(colors.divider));
            base.DrawLine(
                D2D_POINT_2F { x: c.left + 1.0, y: layout.div2_y },
                D2D_POINT_2F { x: c.right - 1.0, y: layout.div2_y },
                &brush,
                1.0,
                None,
            );

            let btn1_hov = matches!(hover_target, HoverHitTarget::OpenPrimaryTab(_, _));
            let btn2_hov = matches!(hover_target, HoverHitTarget::OpenSecondaryTab(_));
            for (rect_d, hov, label, is_hist) in [
                (layout.btn1_rect, btn1_hov, &snap.footer_primary_label, false),
                (layout.btn2_rect, btn2_hov, &snap.footer_secondary_label, true),
            ] {
                if hov {
                    brush.SetColor(&d2d_color(colors.hover_fill));
                    base.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: rect_d.left,
                                top: rect_d.top,
                                right: rect_d.right,
                                bottom: rect_d.bottom,
                            },
                            radiusX: 7.0,
                            radiusY: 7.0,
                        },
                        &brush,
                    );
                }
                let cy = (rect_d.top + rect_d.bottom) * 0.5;
                let ic_col = if hov { colors.text } else { colors.muted };
                if is_hist {
                    self.draw_clock_icon(base, &brush, rect_d.left + 16.0, cy, ic_col);
                } else {
                    self.draw_pulse_icon(base, &brush, rect_d.left + 16.0, cy, ic_col);
                }
                draw_text(
                    label,
                    &self.fmt_footer,
                    rect_d.left + 28.0,
                    cy,
                    (rect_d.right - rect_d.left) - 34.0,
                    ic_col,
                    false,
                );
            }

            base.EndDraw(None, None).map_err(|e| e.code().0)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_row(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        row: &HoverRow,
        icon_pixels: Option<&[u8]>,
        inner_l: f32,
        inner_r: f32,
        ry: f32,
        has_col2: bool,
        bar_color: PillRgba,
        colors: &HoverCardColors,
    ) {
        let cy = ry + 11.5;
        // 16x16 real app icon (or monochrome fallback glyph)
        if let Some(px) = icon_pixels {
            if px.len() == ICON_PX * ICON_PX * 4 {
                let bmp_props = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };
                if let Ok(bmp) = rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: ICON_PX as u32,
                        height: ICON_PX as u32,
                    },
                    Some(px.as_ptr().cast()),
                    (ICON_PX * 4) as u32,
                    &bmp_props,
                ) {
                    let bmp: ID2D1Bitmap = bmp;
                    let dst = D2D_RECT_F {
                        left: inner_l,
                        top: cy - 8.0,
                        right: inner_l + 16.0,
                        bottom: cy + 8.0,
                    };
                    rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
            }
        } else {
            self.draw_fallback_row_icon(rt, brush, row.category_icon, inner_l + 8.0, cy, bar_color, colors.muted);
        }

        // Right-aligned tabular values
        let val_block_w = if has_col2 { 132.0 } else { 78.0 };
        if has_col2 {
            if let Some(ref s2) = row.secondary_text {
                if let Some((tl, _, h, top)) = self.layout_text(s2, &self.fmt_row_val, 62.0, 20.0, true) {
                    brush.SetColor(&d2d_color(colors.muted));
                    rt.DrawTextLayout(
                        D2D_POINT_2F {
                            x: inner_r - 62.0,
                            y: cy - top - h * 0.5,
                        },
                        &tl,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
            if let Some((tl, _, h, top)) =
                self.layout_text(&row.value_text, &self.fmt_row_val, 66.0, 20.0, true)
            {
                brush.SetColor(&d2d_color(colors.text));
                rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x: inner_r - 132.0,
                        y: cy - top - h * 0.5,
                    },
                    &tl,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
        } else if let Some((tl, _, h, top)) =
            self.layout_text(&row.value_text, &self.fmt_row_val, 78.0, 20.0, true)
        {
            brush.SetColor(&d2d_color(colors.text));
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: inner_r - 78.0,
                    y: cy - top - h * 0.5,
                },
                &tl,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        // Left app name + optional xN + optional engine/provenance tag
        let name_x = inner_l + 22.0;
        let right_limit = inner_r - val_block_w - 6.0;
        let avail_left = (right_limit - name_x).max(20.0);

        let extra_badge = if row.count > 1 {
            format!("\u{00d7}{}", row.count)
        } else {
            String::new()
        };
        let extra_w: f32 = if !extra_badge.is_empty() { 24.0 } else { 0.0 };
        let tag_w: f32 = if row.tag.is_some() { 58.0 } else { 0.0 };
        let max_name_w = (avail_left - extra_w.min(avail_left * 0.25) - tag_w.min(avail_left * 0.35)).max(36.0);

        let mut drawn_name_w = 0.0_f32;
        if let Some((tl, tw, h, top)) = self.layout_text(&row.name, &self.fmt_row, max_name_w, 20.0, false) {
            drawn_name_w = tw.min(max_name_w);
            brush.SetColor(&d2d_color(colors.text));
            rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: name_x,
                    y: cy - top - h * 0.5,
                },
                &tl,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        let mut cx = name_x + drawn_name_w + 5.0;
        if !extra_badge.is_empty() && cx + 18.0 <= right_limit {
            if let Some((tl, tw, h, top)) =
                self.layout_text(&extra_badge, &self.fmt_badge, 30.0, 18.0, true)
            {
                brush.SetColor(&d2d_color(colors.faint));
                rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x: cx,
                        y: cy + 0.5 - top - h * 0.5,
                    },
                    &tl,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                cx += tw + 5.0;
            }
        }
        if let Some(ref tag) = row.tag {
            let rem = right_limit - cx;
            if rem >= 22.0 {
                if let Some((tl, _, h, top)) = self.layout_text(tag, &self.fmt_badge, rem, 18.0, false) {
                    brush.SetColor(&d2d_color(colors.muted));
                    rt.DrawTextLayout(
                        D2D_POINT_2F {
                            x: cx,
                            y: cy + 0.5 - top - h * 0.5,
                        },
                        &tl,
                        brush,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }
        }

        // 3 px rounded progress track + filled accent bar
        let bar_l = name_x;
        let bar_r = inner_r;
        let bar_t = ry + 23.0;
        let bar_b = bar_t + 3.0;
        brush.SetColor(&d2d_color(colors.track));
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_l,
                    top: bar_t,
                    right: bar_r,
                    bottom: bar_b,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            },
            brush,
        );
        let frac = row.fraction.clamp(0.0, 1.0);
        if frac > 0.005 {
            let fill_w = ((bar_r - bar_l) * frac).max(3.0);
            brush.SetColor(&d2d_color(bar_color));
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bar_l,
                        top: bar_t,
                        right: (bar_l + fill_w).min(bar_r),
                        bottom: bar_b,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                },
                brush,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_sparkline(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        samples: &[f32],
        fixed_100: bool,
        accent: PillRgba,
        baseline_col: PillRgba,
    ) {
        // Subtle baseline rule
        brush.SetColor(&d2d_color(baseline_col));
        rt.DrawLine(
            D2D_POINT_2F { x, y: y + h },
            D2D_POINT_2F { x: x + w, y: y + h },
            brush,
            1.0,
            None,
        );
        if samples.len() < 2 {
            return;
        }
        let max_v = if fixed_100 {
            100.0_f32
        } else {
            samples
                .iter()
                .copied()
                .filter(|v| v.is_finite() && *v > 0.0)
                .fold(1.0_f32, f32::max)
                * 1.12
        };
        let n = samples.len();
        let step_x = w / (n - 1) as f32;
        let pt_at = |i: usize| -> D2D_POINT_2F {
            let v = samples[i].max(0.0).min(max_v);
            let t = v / max_v;
            D2D_POINT_2F {
                x: x + i as f32 * step_x,
                y: y + h - t * (h - 2.0) - 1.0,
            }
        };

        // Area fill geometry
        if let Ok(geom) = self.d2d.CreatePathGeometry() {
            let geom: ID2D1PathGeometry = geom;
            if let Ok(sink) = geom.Open() {
                let first = pt_at(0);
                sink.BeginFigure(D2D_POINT_2F { x: first.x, y: y + h }, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(first);
                for i in 1..n {
                    sink.AddLine(pt_at(i));
                }
                sink.AddLine(D2D_POINT_2F { x: x + w, y: y + h });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    brush.SetColor(&d2d_color(accent.with_alpha(0.18)));
                    rt.FillGeometry(&geom, brush, None);
                }
            }
        }
        // Stroke line geometry
        if let Ok(geom) = self.d2d.CreatePathGeometry() {
            let geom: ID2D1PathGeometry = geom;
            if let Ok(sink) = geom.Open() {
                sink.BeginFigure(pt_at(0), D2D1_FIGURE_BEGIN_HOLLOW);
                for i in 1..n {
                    sink.AddLine(pt_at(i));
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                if sink.Close().is_ok() {
                    brush.SetColor(&d2d_color(accent));
                    rt.DrawGeometry(&geom, brush, 1.5, self.round_stroke.as_ref());
                }
            }
        }
    }

    unsafe fn draw_header_icon(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        kind: HoverKind,
        cx: f32,
        cy: f32,
        col: PillRgba,
    ) {
        brush.SetColor(&d2d_color(col));
        let stroke = self.round_stroke.as_ref();
        match kind {
            HoverKind::Power => {
                // Crisp bolt outline/fill
                if let Ok(g) = self.d2d.CreatePathGeometry() {
                    if let Ok(s) = g.Open() {
                        s.BeginFigure(D2D_POINT_2F { x: cx + 1.0, y: cy - 6.0 }, D2D1_FIGURE_BEGIN_FILLED);
                        s.AddLine(D2D_POINT_2F { x: cx - 4.5, y: cy + 0.5 });
                        s.AddLine(D2D_POINT_2F { x: cx - 0.3, y: cy + 0.5 });
                        s.AddLine(D2D_POINT_2F { x: cx - 1.5, y: cy + 6.0 });
                        s.AddLine(D2D_POINT_2F { x: cx + 4.5, y: cy - 0.8 });
                        s.AddLine(D2D_POINT_2F { x: cx + 0.2, y: cy - 0.8 });
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                        if s.Close().is_ok() {
                            rt.FillGeometry(&g, brush, None);
                        }
                    }
                }
            }
            HoverKind::Cpu => {
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 4.2,
                        top: cy - 4.2,
                        right: cx + 4.2,
                        bottom: cy + 4.2,
                    },
                    radiusX: 1.4,
                    radiusY: 1.4,
                };
                rt.DrawRoundedRectangle(&r, brush, 1.3, stroke);
                rt.FillRectangle(
                    &D2D_RECT_F {
                        left: cx - 1.8,
                        top: cy - 1.8,
                        right: cx + 1.8,
                        bottom: cy + 1.8,
                    },
                    brush,
                );
                for off in [-2.2_f32, 0.0, 2.2] {
                    rt.DrawLine(D2D_POINT_2F { x: cx + off, y: cy - 6.2 }, D2D_POINT_2F { x: cx + off, y: cy - 4.4 }, brush, 1.1, stroke);
                    rt.DrawLine(D2D_POINT_2F { x: cx + off, y: cy + 4.4 }, D2D_POINT_2F { x: cx + off, y: cy + 6.2 }, brush, 1.1, stroke);
                    rt.DrawLine(D2D_POINT_2F { x: cx - 6.2, y: cy + off }, D2D_POINT_2F { x: cx - 4.4, y: cy + off }, brush, 1.1, stroke);
                    rt.DrawLine(D2D_POINT_2F { x: cx + 4.4, y: cy + off }, D2D_POINT_2F { x: cx + 6.2, y: cy + off }, brush, 1.1, stroke);
                }
            }
            HoverKind::Ram => {
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 6.0,
                        top: cy - 3.5,
                        right: cx + 6.0,
                        bottom: cy + 2.8,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                rt.DrawRoundedRectangle(&r, brush, 1.3, stroke);
                for ox in [-3.5_f32, 0.0, 3.5] {
                    rt.DrawLine(
                        D2D_POINT_2F { x: cx + ox, y: cy + 3.0 },
                        D2D_POINT_2F { x: cx + ox, y: cy + 5.2 },
                        brush,
                        1.2,
                        stroke,
                    );
                }
            }
            HoverKind::Gpu => {
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 6.0,
                        top: cy - 4.0,
                        right: cx + 6.0,
                        bottom: cy + 3.5,
                    },
                    radiusX: 1.2,
                    radiusY: 1.2,
                };
                rt.DrawRoundedRectangle(&r, brush, 1.3, stroke);
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx - 1.8, y: cy - 0.2 },
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    brush,
                    1.2,
                    stroke,
                );
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx + 3.2, y: cy - 0.2 },
                        radiusX: 1.0,
                        radiusY: 1.0,
                    },
                    brush,
                );
            }
            HoverKind::Net => {
                // Network hierarchy nodes
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: cx - 2.2,
                        top: cy - 5.5,
                        right: cx + 2.2,
                        bottom: cy - 2.0,
                    },
                    brush,
                    1.2,
                    stroke,
                );
                rt.DrawLine(D2D_POINT_2F { x: cx, y: cy - 2.0 }, D2D_POINT_2F { x: cx, y: cy + 1.5 }, brush, 1.2, stroke);
                rt.DrawLine(D2D_POINT_2F { x: cx - 4.8, y: cy + 1.5 }, D2D_POINT_2F { x: cx + 4.8, y: cy + 1.5 }, brush, 1.2, stroke);
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: cx - 5.6,
                        top: cy + 2.6,
                        right: cx - 1.8,
                        bottom: cy + 5.6,
                    },
                    brush,
                    1.2,
                    stroke,
                );
                rt.DrawRectangle(
                    &D2D_RECT_F {
                        left: cx + 1.8,
                        top: cy + 2.6,
                        right: cx + 5.6,
                        bottom: cy + 5.6,
                    },
                    brush,
                    1.2,
                    stroke,
                );
            }
            HoverKind::Disk => {
                // Monochrome drive / storage cylinder icon
                rt.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy - 3.6 },
                        radiusX: 5.0,
                        radiusY: 1.9,
                    },
                    brush,
                    1.25,
                    stroke,
                );
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - 5.0, y: cy - 3.6 },
                    D2D_POINT_2F { x: cx - 5.0, y: cy + 3.4 },
                    brush,
                    1.25,
                    stroke,
                );
                rt.DrawLine(
                    D2D_POINT_2F { x: cx + 5.0, y: cy - 3.6 },
                    D2D_POINT_2F { x: cx + 5.0, y: cy + 3.4 },
                    brush,
                    1.25,
                    stroke,
                );
                if let Ok(g) = self.d2d.CreatePathGeometry() {
                    if let Ok(s) = g.Open() {
                        s.BeginFigure(
                            D2D_POINT_2F { x: cx - 5.0, y: cy + 0.1 },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        s.AddLine(D2D_POINT_2F { x: cx - 2.6, y: cy + 1.5 });
                        s.AddLine(D2D_POINT_2F { x: cx + 2.6, y: cy + 1.5 });
                        s.AddLine(D2D_POINT_2F { x: cx + 5.0, y: cy + 0.1 });
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                        s.BeginFigure(
                            D2D_POINT_2F { x: cx - 5.0, y: cy + 3.4 },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        s.AddLine(D2D_POINT_2F { x: cx - 2.6, y: cy + 5.1 });
                        s.AddLine(D2D_POINT_2F { x: cx + 2.6, y: cy + 5.1 });
                        s.AddLine(D2D_POINT_2F { x: cx + 5.0, y: cy + 3.4 });
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                        if s.Close().is_ok() {
                            rt.DrawGeometry(&g, brush, 1.25, stroke);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_fallback_row_icon(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        icon_kind: u8,
        cx: f32,
        cy: f32,
        accent: PillRgba,
        muted: PillRgba,
    ) {
        match icon_kind {
            1 => self.draw_header_icon(rt, brush, HoverKind::Cpu, cx, cy, accent),
            2 => self.draw_header_icon(rt, brush, HoverKind::Gpu, cx, cy, accent),
            3 => {
                brush.SetColor(&d2d_color(accent));
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 5.5,
                        top: cy - 4.2,
                        right: cx + 5.5,
                        bottom: cy + 2.4,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                rt.DrawRoundedRectangle(&r, brush, 1.2, self.round_stroke.as_ref());
                rt.DrawLine(D2D_POINT_2F { x: cx - 2.5, y: cy + 4.8 }, D2D_POINT_2F { x: cx + 2.5, y: cy + 4.8 }, brush, 1.2, self.round_stroke.as_ref());
            }
            4 => self.draw_header_icon(rt, brush, HoverKind::Power, cx, cy, accent),
            _ => {
                brush.SetColor(&d2d_color(muted));
                let r = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 5.5,
                        top: cy - 4.5,
                        right: cx + 5.5,
                        bottom: cy + 4.5,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                rt.DrawRoundedRectangle(&r, brush, 1.2, self.round_stroke.as_ref());
                rt.DrawLine(
                    D2D_POINT_2F { x: cx - 5.2, y: cy - 1.8 },
                    D2D_POINT_2F { x: cx + 5.2, y: cy - 1.8 },
                    brush,
                    1.0,
                    None,
                );
            }
        }
    }

    unsafe fn draw_arrow(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        cx: f32,
        cy: f32,
        down: bool,
        col: PillRgba,
    ) {
        brush.SetColor(&d2d_color(col));
        let stroke = self.round_stroke.as_ref();
        rt.DrawLine(
            D2D_POINT_2F { x: cx, y: cy - 4.0 },
            D2D_POINT_2F { x: cx, y: cy + 4.0 },
            brush,
            1.4,
            stroke,
        );
        let (tip_y, wing_y) = if down { (cy + 4.0, cy + 0.8) } else { (cy - 4.0, cy - 0.8) };
        rt.DrawLine(D2D_POINT_2F { x: cx - 3.0, y: wing_y }, D2D_POINT_2F { x: cx, y: tip_y }, brush, 1.4, stroke);
        rt.DrawLine(D2D_POINT_2F { x: cx + 3.0, y: wing_y }, D2D_POINT_2F { x: cx, y: tip_y }, brush, 1.4, stroke);
    }

    unsafe fn draw_pulse_icon(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, col: PillRgba) {
        brush.SetColor(&d2d_color(col));
        if let Ok(g) = self.d2d.CreatePathGeometry() {
            if let Ok(s) = g.Open() {
                s.BeginFigure(D2D_POINT_2F { x: cx - 5.5, y: cy }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddLine(D2D_POINT_2F { x: cx - 2.6, y: cy });
                s.AddLine(D2D_POINT_2F { x: cx - 1.1, y: cy - 4.5 });
                s.AddLine(D2D_POINT_2F { x: cx + 1.2, y: cy + 4.5 });
                s.AddLine(D2D_POINT_2F { x: cx + 2.8, y: cy });
                s.AddLine(D2D_POINT_2F { x: cx + 5.5, y: cy });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                if s.Close().is_ok() {
                    rt.DrawGeometry(&g, brush, 1.2, self.round_stroke.as_ref());
                }
            }
        }
    }

    unsafe fn draw_clock_icon(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, col: PillRgba) {
        brush.SetColor(&d2d_color(col));
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: 5.0,
                radiusY: 5.0,
            },
            brush,
            1.2,
            self.round_stroke.as_ref(),
        );
        rt.DrawLine(D2D_POINT_2F { x: cx, y: cy - 2.8 }, D2D_POINT_2F { x: cx, y: cy }, brush, 1.2, self.round_stroke.as_ref());
        rt.DrawLine(D2D_POINT_2F { x: cx, y: cy }, D2D_POINT_2F { x: cx + 2.2, y: cy + 1.5 }, brush, 1.2, self.round_stroke.as_ref());
    }

    unsafe fn draw_shield_mini(&self, rt: &ID2D1RenderTarget, brush: &ID2D1SolidColorBrush, cx: f32, cy: f32, col: PillRgba) {
        brush.SetColor(&d2d_color(col));
        if let Ok(g) = self.d2d.CreatePathGeometry() {
            if let Ok(s) = g.Open() {
                s.BeginFigure(D2D_POINT_2F { x: cx, y: cy - 5.2 }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddLine(D2D_POINT_2F { x: cx + 4.4, y: cy - 3.6 });
                s.AddLine(D2D_POINT_2F { x: cx + 3.6, y: cy + 1.6 });
                s.AddLine(D2D_POINT_2F { x: cx, y: cy + 5.0 });
                s.AddLine(D2D_POINT_2F { x: cx - 3.6, y: cy + 1.6 });
                s.AddLine(D2D_POINT_2F { x: cx - 4.4, y: cy - 3.6 });
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                if s.Close().is_ok() {
                    rt.DrawGeometry(&g, brush, 1.2, self.round_stroke.as_ref());
                }
            }
        }
    }
}

/// Renders one hover card directly to PNG for headless visual self-tests.
pub fn render_hover_to_png(snap: &HoverSnapshot, scale_factor: f32, path: &Path) -> Result<(), String> {
    let mut renderer = HoverRenderer::new()?;
    let res = renderer.render(snap, scale_factor, HoverHitTarget::None)?;
    let dib = renderer
        .dib
        .as_ref()
        .ok_or_else(|| "Hover DIB missing after render".to_string())?;
    let w = res.w_px as u32;
    let h = res.h_px as u32;
    let byte_len = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    let bgra = &dib.pixels()[..byte_len.min(dib.pixels().len())];
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 0 {
            dst.copy_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        } else {
            let af = a as f32 / 255.0;
            dst[0] = (src[2] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[1] = (src[1] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[2] = (src[0] as f32 / af).round().clamp(0.0, 255.0) as u8;
            dst[3] = a;
        }
    }
    let img = image::RgbaImage::from_raw(w, h, rgba)
        .ok_or_else(|| "RgbaImage::from_raw failed".to_string())?;
    img.save(path).map_err(|e| format!("save PNG failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ActiveTab;

    #[test]
    fn hover_renderer_renders_non_empty_png_and_releases_surface() {
        let snap = HoverSnapshot {
            kind: HoverKind::Cpu,
            title: "CPU".into(),
            subtitle: "AMD Ryzen 7 7700X 8-Core".into(),
            hero_value: "14".into(),
            hero_unit: "%".into(),
            hero_label: "Utilization".into(),
            hero_subline: None,
            spark_samples: vec![6.0, 8.0, 12.0, 19.0, 14.0, 10.0, 14.0],
            spark_fixed_100: true,
            meta: [
                ("Clock".into(), "4.92".into(), "GHz".into()),
                ("Power".into(), "50".into(), "W".into()),
                ("Cores".into(), "8 / 16".into(), "".into()),
            ],
            section_title: "Top usage".into(),
            col1_header: "CPU".into(),
            col2_header: None,
            rows: vec![HoverRow {
                name: "Brave".into(),
                exe_path: None,
                count: 14,
                tag: None,
                value_text: "4.2%".into(),
                secondary_text: None,
                fraction: 0.72,
                category_icon: 0,
                accent_override: None,
            }],
            rest_summary: Some(("82 other processes".into(), "3.1%".into())),
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: "Open in System".into(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: Some(crate::ProcSort::Cpu),
            footer_secondary_label: "View history".into(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar: false,
        };
        let mut r = HoverRenderer::new().expect("HoverRenderer init");
        let res = r.render(&snap, 1.0, HoverHitTarget::None).expect("render");
        assert!(res.w_px > 300 && res.h_px > 200);
        let initial_cap_h = r.dib.as_ref().unwrap().h_px;
        let initial_hdc = r.dib.as_ref().unwrap().hdc;

        // Grow-only DIB check: switching to a taller card (5 rows) grows capacity; switching back
        // to a shorter card (1 row) reuses the exact same DC/DIB handle without reallocation!
        let mut tall = snap.clone();
        tall.rows = vec![snap.rows[0].clone(); 5];
        let res_tall = r.render(&tall, 1.0, HoverHitTarget::None).expect("render tall");
        assert!(res_tall.h_px > res.h_px);
        let tall_hdc = r.dib.as_ref().unwrap().hdc;
        let tall_cap_h = r.dib.as_ref().unwrap().h_px;
        assert!(tall_cap_h > initial_cap_h);
        assert_ne!(tall_hdc, initial_hdc);

        let res_short = r.render(&snap, 1.0, HoverHitTarget::None).expect("render short");
        assert_eq!(res_short.h_px, res.h_px);
        assert_eq!(r.dib.as_ref().unwrap().hdc, tall_hdc, "shorter card must reuse DIB without realloc");
        assert_eq!(r.dib.as_ref().unwrap().h_px, tall_cap_h);

        r.release_surface();
        assert!(r.dib.is_none());
    }

    #[test]
    fn hover_renderer_renders_disk_card_dark_and_light() {
        let mut r = HoverRenderer::new().expect("HoverRenderer init");
        for light in [false, true] {
            let snap = crate::selftest::demo_hover_snapshot(HoverKind::Disk, light, true);
            let res = r.render(&snap, 1.0, HoverHitTarget::None).expect("render disk card");
            assert!(res.w_px > 300 && res.h_px > 200);
        }
        r.release_surface();
        assert!(r.dib.is_none());
    }
}
