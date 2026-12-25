//! Software Direct2D + DirectWrite premultiplied-BGRA renderer for the native Win32 taskbar
//! pill strip.
//!
//! Design choices:
//! - `D2D1_RENDER_TARGET_TYPE_SOFTWARE` -> ZERO GPU context, ZERO NVIDIA/AMD driver wakeups
//!   while the widget sits collapsed in the taskbar.
//! - `D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE` -> crisp anti-aliased text on `UpdateLayeredWindow`
//!   (`ULW_ALPHA`) without ClearType RGB color fringing.
//! - `DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES` -> rock-steady numeric alignment on every tick.
//! - Gap pixels cleared to `alpha = 1/255` -> visually invisible over Win11 Acrylic while keeping
//!   mouse hit-testing solid across the entire strip.
//! - Reused compatible DC + top-down 32-bit `CreateDIBSection` + full byte-diff skip so unchanged
//!   frames never call `UpdateLayeredWindow`.

use crate::format::{fmt_ct_h_brief, fmt_pct_bare, fmt_rate_brief};
use crate::strip_layout::{
    pill_top_dip, place_pills, LayoutPill, PillColors, PillKind, PillRgba, StripSnapshot,
    WidthReserve, DOT_GAP, DOT_R, PILL_H, PILL_PAD_X, PILL_R, SPARK_W,
};
use std::path::Path;
use std::ptr;
use std::time::Instant;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

/// `D2DERR_RECREATE_TARGET` HRESULT returned when a D2D render target must be rebuilt.
const D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;

const FONT_SIZE_VAL: f32 = 14.0;
const FONT_SIZE_VAL_SMALL: f32 = 13.5;
const FONT_SIZE_LABEL: f32 = 13.0;
const FONT_SIZE_UNIT: f32 = 11.5;

const MID_DOT_GAP: f32 = 5.5;
const LABEL_VAL_GAP: f32 = 5.0;
const UNIT_GAP: f32 = 2.0;
const NET_PAIR_GAP: f32 = 8.0;
const ARROW_W: f32 = 9.0;
const ARROW_GAP: f32 = 3.0;

#[inline]
fn d2d_color(c: PillRgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

struct MeasuredSpan {
    layout: IDWriteTextLayout,
    w: f32,
    h: f32,
    top: f32,
    color: PillRgba,
}

enum PreparedPillContent {
    Power {
        dot: PillRgba,
        watt_val: MeasuredSpan,
        watt_unit: MeasuredSpan,
        battery: Option<(Option<u8>, PillRgba)>,
        cost: Option<(MeasuredSpan, MeasuredSpan, MeasuredSpan)>, // dot, value, unit
        alert: bool,
    },
    Sparkline {
        samples: Vec<f64>,
        color: PillRgba,
    },
    Metric {
        dot: PillRgba,
        label: MeasuredSpan,
        value: MeasuredSpan,
    },
    Disk {
        dot: PillRgba,
        label: MeasuredSpan,
        value: MeasuredSpan,
        unit: MeasuredSpan,
    },
    Net {
        down_arrow: PillRgba,
        down_val: MeasuredSpan,
        down_unit: MeasuredSpan,
        up_arrow: PillRgba,
        up_val: MeasuredSpan,
        up_unit: MeasuredSpan,
    },
}

struct DibSurface {
    hdc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    w_px: i32,
    h_px: i32,
}

impl DibSurface {
    fn new(w_px: i32, h_px: i32) -> Result<Self, String> {
        let w = w_px.max(1);
        let h = h_px.max(1);
        unsafe {
            let hdc = CreateCompatibleDC(HDC::default());
            if hdc.is_invalid() {
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                bmiColors: [Default::default()],
            };
            let mut bits_ptr: *mut std::ffi::c_void = ptr::null_mut();
            let bitmap = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
                Ok(bmp) => bmp,
                Err(e) => {
                    let _ = DeleteDC(hdc);
                    return Err(format!("CreateDIBSection failed: {e}"));
                }
            };
            if bits_ptr.is_null() {
                let _ = DeleteObject(bitmap);
                let _ = DeleteDC(hdc);
                return Err("CreateDIBSection returned null pixel buffer".into());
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

impl Drop for DibSurface {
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

pub enum RenderOutcome {
    Unchanged {
        pills: Vec<LayoutPill>,
        w_px: i32,
        h_px: i32,
    },
    Changed {
        hdc: HDC,
        pills: Vec<LayoutPill>,
        w_px: i32,
        h_px: i32,
    },
}

pub struct StripRenderer {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1DCRenderTarget>,
    round_stroke: Option<ID2D1StrokeStyle>,
    fmt_val: IDWriteTextFormat,
    fmt_val_sm: IDWriteTextFormat,
    fmt_label: IDWriteTextFormat,
    fmt_unit: IDWriteTextFormat,
    typography: Option<IDWriteTypography>,
    dib: Option<DibSurface>,
    prev_frame: Vec<u8>,
    reserve: WidthReserve,
    last_modules_bits: u8,
    last_lang_key: u8,
    last_dpi_scale: u32,
}

impl StripRenderer {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            let make_fmt = |size: f32, weight| -> Result<IDWriteTextFormat, String> {
                let try_font = |name: PCWSTR| -> windows::core::Result<IDWriteTextFormat> {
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
                let fmt = try_font(w!("Segoe UI Variable Text"))
                    .or_else(|_| try_font(w!("Segoe UI")))
                    .map_err(|e| format!("CreateTextFormat failed: {e}"))?;
                let _ = fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                Ok(fmt)
            };

            let fmt_val = make_fmt(FONT_SIZE_VAL, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let fmt_val_sm = make_fmt(FONT_SIZE_VAL_SMALL, DWRITE_FONT_WEIGHT_MEDIUM)?;
            let fmt_label = make_fmt(FONT_SIZE_LABEL, DWRITE_FONT_WEIGHT_REGULAR)?;
            let fmt_unit = make_fmt(FONT_SIZE_UNIT, DWRITE_FONT_WEIGHT_REGULAR)?;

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

            let mut renderer = Self {
                d2d,
                dwrite,
                rt: None,
                round_stroke,
                fmt_val,
                fmt_val_sm,
                fmt_label,
                fmt_unit,
                typography,
                dib: None,
                prev_frame: Vec::new(),
                reserve: WidthReserve::default(),
                last_modules_bits: 0,
                last_lang_key: 0,
                last_dpi_scale: 0,
            };
            renderer.recreate_target()?;
            Ok(renderer)
        }
    }

    /// Clears cached frame bytes so the next render is forced to commit via `UpdateLayeredWindow`.
    /// Must be called whenever `UpdateLayeredWindow` fails to prevent a permanent invisible freeze.
    pub fn invalidate_frame(&mut self) {
        self.prev_frame.clear();
    }

    /// Clones the shared Direct2D and DirectWrite COM factories for reuse by `HoverRenderer`.
    pub fn factories(&self) -> (ID2D1Factory, IDWriteFactory) {
        (self.d2d.clone(), self.dwrite.clone())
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
            .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?;
        unsafe {
            // MANDATORY for UpdateLayeredWindow (ULW_ALPHA): never use ClearType on alpha targets.
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        self.rt = Some(rt);
        Ok(())
    }

    fn measure(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        color: PillRgba,
        tabular: bool,
    ) -> Result<MeasuredSpan, String> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let char_len = wide.len() as u32;
        let layout = unsafe { self.dwrite.CreateTextLayout(&wide, fmt, 400.0, PILL_H) }
            .map_err(|e| format!("CreateTextLayout failed: {e}"))?;
        if tabular {
            if let Some(ref typo) = self.typography {
                let _ = unsafe {
                    layout.SetTypography(
                        typo,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: char_len,
                        },
                    )
                };
            }
        }
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics) }
            .map_err(|e| format!("GetMetrics failed: {e}"))?;
        Ok(MeasuredSpan {
            layout,
            w: metrics.widthIncludingTrailingWhitespace.ceil().max(0.0),
            h: metrics.height.max(1.0),
            top: metrics.top,
            color,
        })
    }

    /// Renders `snap` into the internal premultiplied-BGRA DIB buffer.
    /// Returns `RenderOutcome::Unchanged` when the final pixel buffer is identical to the previous frame.
    pub fn render(
        &mut self,
        snap: &StripSnapshot,
        scale_factor: f32,
        taskbar_h_dip: f32,
        hover_idx: Option<usize>,
        force_redraw: bool,
    ) -> Result<RenderOutcome, String> {
        let sf = scale_factor.clamp(1.0, 4.0);
        let tb_h_dip = taskbar_h_dip.clamp(36.0, 72.0);
        let scale_key = (sf * 100.0).round() as u32;
        let mods_bits = snap.modules.bits();
        let lang_key = (snap.lang_en as u8) | ((snap.usd as u8) << 1);
        if mods_bits != self.last_modules_bits
            || lang_key != self.last_lang_key
            || scale_key != self.last_dpi_scale
        {
            self.reserve.reset();
            self.last_modules_bits = mods_bits;
            self.last_lang_key = lang_key;
            self.last_dpi_scale = scale_key;
        }

        // Formatting helpers read the active global `i18n` locale/currency flags set by settings.
        let colors = PillColors::for_taskbar(snap.light_taskbar);
        let kinds = snap.ordered_kinds();
        let now = Instant::now();

        let mut prepared = Vec::with_capacity(kinds.len());
        let mut kinds_and_w = Vec::with_capacity(kinds.len());

        for kind in kinds {
            let (needed_w, content) = match kind {
                PillKind::Power => {
                    let dot = colors.power_dot_color(
                        snap.eu_class,
                        snap.alert,
                        snap.on_battery,
                        snap.low_battery(),
                    );
                    let w_str = if snap.has_real_reading || snap.watts > 0.0 {
                        format!("{:.0}", snap.watts.max(0.0))
                    } else {
                        "\u{2013}".to_string()
                    };
                    let watt_val = self.measure(&w_str, &self.fmt_val, colors.value, true)?;
                    let watt_unit = self.measure("W", &self.fmt_unit, colors.unit, false)?;
                    let mut inner_w = DOT_R * 2.0 + DOT_GAP + watt_val.w + UNIT_GAP + watt_unit.w;

                    let battery = if snap.on_battery {
                        let bc = if snap.low_battery() {
                            colors.danger
                        } else {
                            colors.warn
                        };
                        inner_w += 6.0 + 14.0;
                        Some((snap.battery_pct, bc))
                    } else {
                        None
                    };

                    let cost = if snap.modules.cost {
                        let (cv, cu) = fmt_ct_h_brief(snap.ct_per_h);
                        let sep = self.measure("\u{00b7}", &self.fmt_label, colors.mid_dot, false)?;
                        let cval = self.measure(&cv, &self.fmt_val_sm, colors.value, true)?;
                        let cunit = self.measure(cu, &self.fmt_unit, colors.unit, false)?;
                        inner_w += MID_DOT_GAP + sep.w + MID_DOT_GAP + cval.w + UNIT_GAP + cunit.w;
                        Some((sep, cval, cunit))
                    } else {
                        None
                    };

                    (
                        PILL_PAD_X * 2.0 + inner_w,
                        PreparedPillContent::Power {
                            dot,
                            watt_val,
                            watt_unit,
                            battery,
                            cost,
                            alert: snap.alert,
                        },
                    )
                }
                PillKind::Sparkline => {
                    let col = if snap.alert {
                        colors.danger
                    } else if snap.on_battery {
                        colors.warn
                    } else {
                        colors.ok
                    };
                    (
                        PILL_PAD_X * 1.4 + SPARK_W,
                        PreparedPillContent::Sparkline {
                            samples: snap.spark_samples.clone(),
                            color: col,
                        },
                    )
                }
                PillKind::Cpu => {
                    let lbl = self.measure("CPU", &self.fmt_label, colors.cpu, false)?;
                    let val_col = colors.load_value_color(snap.cpu_pct);
                    let val =
                        self.measure(&fmt_pct_bare(snap.cpu_pct), &self.fmt_val, val_col, true)?;
                    let w = PILL_PAD_X * 2.0 + DOT_R * 2.0 + DOT_GAP + lbl.w + LABEL_VAL_GAP + val.w;
                    (
                        w,
                        PreparedPillContent::Metric {
                            dot: colors.cpu,
                            label: lbl,
                            value: val,
                        },
                    )
                }
                PillKind::Ram => {
                    let lbl = self.measure("RAM", &self.fmt_label, colors.ram, false)?;
                    let val_col = colors.load_value_color(snap.ram_pct);
                    let val =
                        self.measure(&fmt_pct_bare(snap.ram_pct), &self.fmt_val, val_col, true)?;
                    let w = PILL_PAD_X * 2.0 + DOT_R * 2.0 + DOT_GAP + lbl.w + LABEL_VAL_GAP + val.w;
                    (
                        w,
                        PreparedPillContent::Metric {
                            dot: colors.ram,
                            label: lbl,
                            value: val,
                        },
                    )
                }
                PillKind::Gpu => {
                    let pct = snap.gpu_pct.unwrap_or(0.0);
                    let lbl = self.measure("GPU", &self.fmt_label, colors.gpu, false)?;
                    let val_col = colors.load_value_color(pct);
                    let val = self.measure(&fmt_pct_bare(pct), &self.fmt_val, val_col, true)?;
                    let w = PILL_PAD_X * 2.0 + DOT_R * 2.0 + DOT_GAP + lbl.w + LABEL_VAL_GAP + val.w;
                    (
                        w,
                        PreparedPillContent::Metric {
                            dot: colors.gpu,
                            label: lbl,
                            value: val,
                        },
                    )
                }
                PillKind::Disk => {
                    let (dv, du) = fmt_rate_brief(snap.disk_bps);
                    let lbl = self.measure("Disk", &self.fmt_label, colors.disk, false)?;
                    let val_col = colors.load_value_color(snap.disk_active_pct);
                    let val = self.measure(&dv, &self.fmt_val_sm, val_col, true)?;
                    let unit = self.measure(du, &self.fmt_unit, colors.unit, false)?;
                    let w = PILL_PAD_X * 2.0
                        + DOT_R * 2.0
                        + DOT_GAP
                        + lbl.w
                        + LABEL_VAL_GAP
                        + val.w
                        + UNIT_GAP
                        + unit.w;
                    (
                        w,
                        PreparedPillContent::Disk {
                            dot: colors.disk,
                            label: lbl,
                            value: val,
                            unit,
                        },
                    )
                }
                PillKind::Net => {
                    let (dv, du) = fmt_rate_brief(snap.down_bps);
                    let (uv, uu) = fmt_rate_brief(snap.up_bps);
                    let down_val = self.measure(&dv, &self.fmt_val_sm, colors.value, true)?;
                    let down_unit = self.measure(du, &self.fmt_unit, colors.unit, false)?;
                    let up_val = self.measure(&uv, &self.fmt_val_sm, colors.value, true)?;
                    let up_unit = self.measure(uu, &self.fmt_unit, colors.unit, false)?;
                    let w = PILL_PAD_X * 2.0
                        + ARROW_W
                        + ARROW_GAP
                        + down_val.w
                        + 1.5
                        + down_unit.w
                        + NET_PAIR_GAP
                        + ARROW_W
                        + ARROW_GAP
                        + up_val.w
                        + 1.5
                        + up_unit.w;
                    (
                        w,
                        PreparedPillContent::Net {
                            down_arrow: colors.net_down,
                            down_val,
                            down_unit,
                            up_arrow: colors.net_up,
                            up_val,
                            up_unit,
                        },
                    )
                }
            };

            let stable_w = self.reserve.stabilize(kind, needed_w, now);
            kinds_and_w.push((kind, stable_w));
            prepared.push(content);
        }

        let (pills, total_w_dip) = place_pills(&kinds_and_w);
        let w_px = (total_w_dip * sf).ceil().max(1.0) as i32;
        let h_px = (tb_h_dip * sf).ceil().max(1.0) as i32;

        let need_resize = self
            .dib
            .as_ref()
            .is_none_or(|d| d.w_px != w_px || d.h_px != h_px);
        if need_resize {
            self.dib = Some(DibSurface::new(w_px, h_px)?);
            self.prev_frame.clear();
        }

        let (hdc, pixel_len) = {
            let dib = self.dib.as_ref().unwrap();
            (dib.hdc, dib.pixels().len())
        };

        // Try drawing; if D2D returns D2DERR_RECREATE_TARGET, recreate once and retry.
        for attempt in 0..2 {
            if self.rt.is_none() {
                self.recreate_target()?;
            }
            let rt = self.rt.as_ref().unwrap();
            let res = self.draw_frame(rt, hdc, w_px, h_px, sf, tb_h_dip, &pills, &prepared, colors, hover_idx);
            match res {
                Ok(()) => break,
                Err(hr) if hr == D2DERR_RECREATE_TARGET && attempt == 0 => {
                    self.rt = None;
                    continue;
                }
                Err(hr) => return Err(format!("Direct2D draw failed (HRESULT 0x{hr:08X})")),
            }
        }

        let cur_bytes = self.dib.as_ref().unwrap().pixels();
        if !force_redraw && self.prev_frame.len() == pixel_len && self.prev_frame == cur_bytes {
            return Ok(RenderOutcome::Unchanged { pills, w_px, h_px });
        }
        self.prev_frame.resize(pixel_len, 0);
        self.prev_frame.copy_from_slice(cur_bytes);
        Ok(RenderOutcome::Changed {
            hdc,
            pills,
            w_px,
            h_px,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_frame(
        &self,
        rt: &ID2D1DCRenderTarget,
        hdc: HDC,
        w_px: i32,
        h_px: i32,
        sf: f32,
        tb_h_dip: f32,
        pills: &[LayoutPill],
        prepared: &[PreparedPillContent],
        colors: PillColors,
        hover_idx: Option<usize>,
    ) -> Result<(), i32> {
        let base_rt: ID2D1RenderTarget = rt.cast().map_err(|e| e.code().0)?;
        let base_rt = &base_rt;
        let rect = RECT {
            left: 0,
            top: 0,
            right: w_px,
            bottom: h_px,
        };
        unsafe {
            rt.BindDC(hdc, &rect).map_err(|e| e.code().0)?;
            base_rt.SetDpi(sf * 96.0, sf * 96.0);
            base_rt.BeginDraw();
            // 1/255 alpha in gaps keeps Win32 mouse hit-testing closed without any visible tint.
            base_rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0 / 255.0,
            }));

            let brush: ID2D1SolidColorBrush = base_rt
                .CreateSolidColorBrush(&d2d_color(colors.value), None)
                .map_err(|e| {
                    let _ = base_rt.EndDraw(None, None);
                    e.code().0
                })?;

            let top = pill_top_dip(tb_h_dip);
            let cy = top + PILL_H * 0.5;
            let draw_span = |x: f32, y_center: f32, span: &MeasuredSpan| {
                brush.SetColor(&d2d_color(span.color));
                base_rt.DrawTextLayout(
                    D2D_POINT_2F {
                        x,
                        y: y_center - span.top - span.h * 0.5,
                    },
                    &span.layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            };

            for (idx, (pill, content)) in pills.iter().zip(prepared.iter()).enumerate() {
                let hovered = hover_idx == Some(idx);
                let bg = if hovered {
                    colors.pill_hover_bg
                } else {
                    colors.pill_bg
                };
                let rrect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: pill.x,
                        top,
                        right: pill.x + pill.w,
                        bottom: top + PILL_H,
                    },
                    radiusX: PILL_R,
                    radiusY: PILL_R,
                };
                brush.SetColor(&d2d_color(bg));
                base_rt.FillRoundedRectangle(&rrect, &brush);

                let mut x = pill.x + PILL_PAD_X;
                match content {
                    PreparedPillContent::Power {
                        dot,
                        watt_val,
                        watt_unit,
                        battery,
                        cost,
                        alert,
                    } => {
                        if *alert {
                            brush.SetColor(&d2d_color(colors.danger.with_alpha(0.55)));
                            base_rt.DrawRoundedRectangle(&rrect, &brush, 1.0, None);
                        }
                        brush.SetColor(&d2d_color(*dot));
                        base_rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: x + DOT_R, y: cy },
                                radiusX: DOT_R,
                                radiusY: DOT_R,
                            },
                            &brush,
                        );
                        x += DOT_R * 2.0 + DOT_GAP;

                        draw_span(x, cy, watt_val);
                        x += watt_val.w + UNIT_GAP;
                        draw_span(x, cy + 0.6, watt_unit);
                        x += watt_unit.w;

                        if let Some((pct, bc)) = *battery {
                            x += 6.0;
                            self.draw_battery(base_rt, &brush, x, cy, pct, bc);
                            x += 14.0;
                        }

                        if let Some((sep, cval, cunit)) = cost {
                            x += MID_DOT_GAP;
                            draw_span(x, cy, sep);
                            x += sep.w + MID_DOT_GAP;
                            draw_span(x, cy, cval);
                            x += cval.w + UNIT_GAP;
                            draw_span(x, cy + 0.5, cunit);
                        }
                    }
                    PreparedPillContent::Sparkline { samples, color } => {
                        self.draw_sparkline(
                            base_rt,
                            &brush,
                            pill.x + PILL_PAD_X * 0.7,
                            top + 7.0,
                            (pill.w - PILL_PAD_X * 1.4).max(16.0),
                            PILL_H - 14.0,
                            samples,
                            *color,
                        );
                    }
                    PreparedPillContent::Metric { dot, label, value } => {
                        brush.SetColor(&d2d_color(*dot));
                        base_rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: x + DOT_R, y: cy },
                                radiusX: DOT_R,
                                radiusY: DOT_R,
                            },
                            &brush,
                        );
                        x += DOT_R * 2.0 + DOT_GAP;
                        draw_span(x, cy, label);
                        x += label.w + LABEL_VAL_GAP;
                        draw_span(x, cy, value);
                    }
                    PreparedPillContent::Disk {
                        dot,
                        label,
                        value,
                        unit,
                    } => {
                        brush.SetColor(&d2d_color(*dot));
                        base_rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: x + DOT_R, y: cy },
                                radiusX: DOT_R,
                                radiusY: DOT_R,
                            },
                            &brush,
                        );
                        x += DOT_R * 2.0 + DOT_GAP;
                        draw_span(x, cy, label);
                        x += label.w + LABEL_VAL_GAP;
                        draw_span(x, cy, value);
                        x += value.w + UNIT_GAP;
                        draw_span(x, cy + 0.6, unit);
                    }
                    PreparedPillContent::Net {
                        down_arrow,
                        down_val,
                        down_unit,
                        up_arrow,
                        up_val,
                        up_unit,
                    } => {
                        self.draw_arrow(base_rt, &brush, x + ARROW_W * 0.5, cy, true, *down_arrow);
                        x += ARROW_W + ARROW_GAP;
                        draw_span(x, cy, down_val);
                        x += down_val.w + 1.5;
                        draw_span(x, cy + 0.6, down_unit);
                        x += down_unit.w + NET_PAIR_GAP;

                        self.draw_arrow(base_rt, &brush, x + ARROW_W * 0.5, cy, false, *up_arrow);
                        x += ARROW_W + ARROW_GAP;
                        draw_span(x, cy, up_val);
                        x += up_val.w + 1.5;
                        draw_span(x, cy + 0.6, up_unit);
                    }
                }
            }

            base_rt.EndDraw(None, None).map_err(|e| e.code().0)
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
        let half = 4.2_f32;
        let wing = 2.6_f32;
        let sw = 1.45_f32;
        if down {
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: cy - half },
                D2D_POINT_2F { x: cx, y: cy + half },
                brush,
                sw,
                stroke,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - wing,
                    y: cy + half - wing,
                },
                D2D_POINT_2F { x: cx, y: cy + half },
                brush,
                sw,
                stroke,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + wing,
                    y: cy + half - wing,
                },
                D2D_POINT_2F { x: cx, y: cy + half },
                brush,
                sw,
                stroke,
            );
        } else {
            rt.DrawLine(
                D2D_POINT_2F { x: cx, y: cy + half },
                D2D_POINT_2F { x: cx, y: cy - half },
                brush,
                sw,
                stroke,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx - wing,
                    y: cy - half + wing,
                },
                D2D_POINT_2F { x: cx, y: cy - half },
                brush,
                sw,
                stroke,
            );
            rt.DrawLine(
                D2D_POINT_2F {
                    x: cx + wing,
                    y: cy - half + wing,
                },
                D2D_POINT_2F { x: cx, y: cy - half },
                brush,
                sw,
                stroke,
            );
        }
    }

    unsafe fn draw_battery(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x: f32,
        cy: f32,
        pct: Option<u8>,
        col: PillRgba,
    ) {
        brush.SetColor(&d2d_color(col));
        let body = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: cy - 4.0,
                right: x + 12.0,
                bottom: cy + 4.0,
            },
            radiusX: 1.5,
            radiusY: 1.5,
        };
        rt.DrawRoundedRectangle(&body, brush, 1.1, None);
        rt.FillRectangle(
            &D2D_RECT_F {
                left: x + 12.5,
                top: cy - 1.8,
                right: x + 14.0,
                bottom: cy + 1.8,
            },
            brush,
        );
        let fill_frac = pct.unwrap_or(50).min(100) as f32 / 100.0;
        let fill_w = (8.4 * fill_frac).max(1.2);
        rt.FillRectangle(
            &D2D_RECT_F {
                left: x + 1.8,
                top: cy - 2.2,
                right: x + 1.8 + fill_w,
                bottom: cy + 2.2,
            },
            brush,
        );
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_sparkline(
        &self,
        rt: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        x0: f32,
        y0: f32,
        w: f32,
        h: f32,
        samples: &[f64],
        col: PillRgba,
    ) {
        let mut count: usize = 0;
        let mut min_v = f64::INFINITY;
        let mut max_v = 0.0_f64;
        for &v in samples {
            if v.is_finite() && v >= 0.0 {
                count += 1;
                if v < min_v {
                    min_v = v;
                }
                if v > max_v {
                    max_v = v;
                }
            }
        }
        let stroke = self.round_stroke.as_ref();
        if count < 2 {
            brush.SetColor(&d2d_color(col.with_alpha(0.55)));
            rt.DrawLine(
                D2D_POINT_2F { x: x0, y: y0 + h * 0.5 },
                D2D_POINT_2F {
                    x: x0 + w,
                    y: y0 + h * 0.5,
                },
                brush,
                1.4,
                stroke,
            );
            return;
        }
        let lo = (min_v * 0.85).max(0.0);
        let hi = max_v.max(lo + 10.0);
        let span = (hi - lo).max(1.0);
        let denom = (count - 1).max(1) as f32;

        brush.SetColor(&d2d_color(col));
        let mut prev: Option<D2D_POINT_2F> = None;
        let mut idx: usize = 0;
        for &val in samples {
            if !val.is_finite() || val < 0.0 {
                continue;
            }
            let cur = D2D_POINT_2F {
                x: x0 + (idx as f32 / denom) * w,
                y: y0 + h - ((val - lo) / span).clamp(0.0, 1.0) as f32 * h,
            };
            if let Some(p) = prev {
                rt.DrawLine(p, cur, brush, 1.55, stroke);
            }
            prev = Some(cur);
            idx += 1;
        }
    }
}

/// Renders a snapshot via the exact Direct2D/DirectWrite pipeline and composites premultiplied
/// BGRA onto a realistic Windows 11 taskbar backdrop, saving a crisp PNG for visual verification.
pub(crate) fn render_strip_to_png(
    snap: &StripSnapshot,
    scale: f32,
    taskbar_h_dip: f32,
    backdrop_rgb: [u8; 3],
    out_path: &Path,
) -> Result<(u32, u32), String> {
    let mut renderer = StripRenderer::new()?;
    let outcome = renderer.render(snap, scale, taskbar_h_dip, None, true)?;
    let (w_px, h_px) = match outcome {
        RenderOutcome::Changed { w_px, h_px, .. }
        | RenderOutcome::Unchanged { w_px, h_px, .. } => (w_px as u32, h_px as u32),
    };
    let dib = renderer
        .dib
        .as_ref()
        .ok_or_else(|| "missing DIB surface".to_string())?;
    let bgra = dib.pixels();
    let pad_x = (14.0 * scale.clamp(1.0, 4.0)).round() as u32;
    let out_w = w_px + pad_x * 2;
    let out_h = h_px;
    let mut rgba = Vec::with_capacity((out_w * out_h * 4) as usize);

    for y in 0..out_h {
        // Gentle vertical gradient matching Win11 Acrylic taskbar sheen.
        let grad = (y as f32 / out_h.max(1) as f32) * 8.0 - 4.0;
        let br = (backdrop_rgb[0] as f32 - grad).clamp(0.0, 255.0);
        let bg = (backdrop_rgb[1] as f32 - grad).clamp(0.0, 255.0);
        let bb = (backdrop_rgb[2] as f32 - grad).clamp(0.0, 255.0);
        for x in 0..out_w {
            if x < pad_x || x >= pad_x + w_px {
                rgba.extend_from_slice(&[br as u8, bg as u8, bb as u8, 255]);
            } else {
                let sx = x - pad_x;
                let off = ((y * w_px + sx) * 4) as usize;
                let b = bgra[off] as f32;
                let g = bgra[off + 1] as f32;
                let r = bgra[off + 2] as f32;
                let a = bgra[off + 3] as f32 / 255.0;
                // Premultiplied BGRA over opaque backdrop: dst = src + bg * (1 - alpha)
                let inv = 1.0 - a;
                let or = (r + br * inv).round().clamp(0.0, 255.0) as u8;
                let og = (g + bg * inv).round().clamp(0.0, 255.0) as u8;
                let ob = (b + bb * inv).round().clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[or, og, ob, 255]);
            }
        }
    }

    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    image::save_buffer(out_path, &rgba, out_w, out_h, image::ColorType::Rgba8)
        .map_err(|e| format!("save_buffer failed: {e}"))?;
    Ok((out_w, out_h))
}

/// Unused helper kept private to silence warnings if COLORREF is ever needed for diagnostics.
#[allow(dead_code)]
fn _unused_colorref(_: COLORREF) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::StripModules;

    #[test]
    fn direct2d_software_strip_renders_non_empty_dark_and_light_pngs() {
        let dir = std::env::temp_dir().join(format!("sw-d2d-strip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        let dark_snap = StripSnapshot {
            watts: 257.0,
            has_real_reading: true,
            ct_per_h: 9.0,
            eu_class: "B",
            cpu_pct: 29.0,
            ram_pct: 62.0,
            gpu_pct: Some(28.0),
            disk_bps: 12.0 * 1_048_576.0,
            disk_active_pct: 18.0,
            down_bps: 185.0 * 1024.0,
            up_bps: 5.2 * 1_048_576.0,
            spark_samples: vec![160.0, 175.0, 198.0, 257.0, 240.0, 252.0],
            modules: StripModules {
                sparkline: true,
                cost: true,
                cpu_ram: true,
                gpu: true,
                disk: true,
                net: true,
            },
            light_taskbar: false,
            ..Default::default()
        };
        let dark_path = dir.join("dark.png");
        let (dw, dh) = render_strip_to_png(&dark_snap, 2.0, 48.0, [28, 34, 46], &dark_path)
            .expect("dark D2D render");
        assert!(dw > 400 && dh == 96);
        assert!(crate::selftest::validate_saved_png(&dark_path, 300, 64, Some(true)).is_ok());

        let mut light_snap = dark_snap;
        light_snap.light_taskbar = true;
        light_snap.modules.sparkline = false;
        let light_path = dir.join("light.png");
        let (lw, lh) = render_strip_to_png(&light_snap, 2.0, 48.0, [238, 241, 246], &light_path)
            .expect("light D2D render");
        assert!(lw > 300 && lh == 96);
        assert!(crate::selftest::validate_saved_png(&light_path, 250, 64, Some(true)).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn strip_renderer_byte_diff_skips_identical_frame() {
        let mut renderer = StripRenderer::new().expect("StripRenderer::new");
        let snap = StripSnapshot {
            watts: 180.0,
            has_real_reading: true,
            ct_per_h: 6.3,
            cpu_pct: 18.0,
            ram_pct: 48.0,
            gpu_pct: Some(12.0),
            down_bps: 1024.0,
            up_bps: 512.0,
            ..Default::default()
        };
        assert!(matches!(
            renderer.render(&snap, 1.0, 48.0, None, false).unwrap(),
            RenderOutcome::Changed { .. }
        ));
        assert!(matches!(
            renderer.render(&snap, 1.0, 48.0, None, false).unwrap(),
            RenderOutcome::Unchanged { .. }
        ));
        // Hover state change MUST redraw immediately.
        assert!(matches!(
            renderer.render(&snap, 1.0, 48.0, Some(0), false).unwrap(),
            RenderOutcome::Changed { .. }
        ));
        assert!(matches!(
            renderer.render(&snap, 1.0, 48.0, Some(0), false).unwrap(),
            RenderOutcome::Unchanged { .. }
        ));
        // F-03: After an UpdateLayeredWindow error calls `invalidate_frame()`, the very next
        // identical render MUST return `Changed` so ULW is retried instead of freezing invisible.
        renderer.invalidate_frame();
        assert!(matches!(
            renderer.render(&snap, 1.0, 48.0, Some(0), false).unwrap(),
            RenderOutcome::Changed { .. }
        ));
    }

    #[test]
    fn six_pill_typical_direct2d_strip_fits_within_630_dip_budget() {
        let mut renderer = StripRenderer::new().expect("StripRenderer::new");
        let snap = StripSnapshot {
            watts: 175.0,
            has_real_reading: true,
            ct_per_h: 6.1,
            eu_class: "B",
            cpu_pct: 14.0,
            ram_pct: 42.0,
            gpu_pct: Some(28.0),
            disk_bps: 12.0 * 1_048_576.0,
            disk_active_pct: 14.0,
            down_bps: 5.2 * 1_048_576.0,
            up_bps: 185.0 * 1024.0,
            modules: StripModules::default(),
            ..Default::default()
        };
        let (pills, w_px) = match renderer.render(&snap, 1.0, 48.0, None, true).unwrap() {
            RenderOutcome::Changed { pills, w_px, .. }
            | RenderOutcome::Unchanged { pills, w_px, .. } => (pills, w_px),
        };
        assert_eq!(pills.len(), 6);
        assert_eq!(pills[4].kind, PillKind::Disk);
        assert!(
            w_px <= 630,
            "6-pill typical D2D strip width {w_px} DIP exceeds 630 DIP budget"
        );
    }
}
