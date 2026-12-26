// Windows 10/11 Taskbar-Docked Overlay, Multi-Monitor Placement & Active Display Detection.
// Uses documented Win32 Display Config, HiDpi, GDI Monitor, and WinEvent APIs only.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{
    BOOL, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND, LPARAM, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId, INFINITE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowLongW,
    GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
    MsgWaitForMultipleObjects, PeekMessageW, PostThreadMessageW, SetWindowLongPtrW,
    SetWindowLongW, SetWindowPos, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, GA_ROOT, GWLP_HWNDPARENT, GWL_EXSTYLE, GW_HWNDPREV, HWND_BOTTOM,
    HWND_NOTOPMOST, HWND_TOPMOST, MSG, PM_REMOVE, QS_ALLINPUT, SM_CXSCREEN, SM_CYSCREEN,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING, SWP_NOSIZE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut std::ffi::c_void,
        dw_attribute: u32,
        pv_attribute: *const std::ffi::c_void,
        cb_attribute: u32,
    ) -> i32;
}

const DWMWA_CLOAK: u32 = 13;

/// Cloaks or uncloaks a top-level HWND via DWM (`DWMWA_CLOAK`) so `winit` can receive `WM_PAINT`
/// and swap a fresh expanded OpenGL frame while completely invisible on screen (zero flash).
/// Returns `true` iff `DwmSetWindowAttribute` succeeded (`S_OK == 0`).
pub fn set_window_cloaked(hwnd: HWND, cloak: bool) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let val: i32 = if cloak { 1 } else { 0 };
    let hr = unsafe {
        DwmSetWindowAttribute(
            hwnd.0,
            DWMWA_CLOAK,
            (&val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr == 0
}

#[derive(Debug, Clone, Copy)]
pub struct TaskbarGeometry {
    pub tray_hwnd: HWND,
    pub is_secondary: bool,
    pub centered: bool,
    pub taskbar_left: i32,
    pub taskbar_top: i32,
    pub taskbar_right: i32,
    pub taskbar_bottom: i32,
    pub tray_left: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    /// Per-monitor effective DPI scale factor (`dpi / 96.0`, clamped `1.0..=4.0`).
    pub scale_factor: f32,
}

/// Reads Windows 11 taskbar alignment (`HKCU\...\Explorer\Advanced\TaskbarAl`).
/// `0` = left-aligned, `1` or absent = centered (Win11 default).
pub fn read_windows_taskbar_is_centered() -> bool {
    let mut val: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("TaskbarAl"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut val as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        val != 0
    } else {
        true
    }
}

/// Rejects degenerate/boot-transient taskbar rects (e.g. 0x0 during Explorer startup).
pub(crate) fn is_valid_taskbar_rect(left: i32, top: i32, right: i32, bottom: i32) -> bool {
    (right - left) >= 200 && (bottom - top) >= 24
}

/// Rejects degenerate/0x0 `TrayNotifyWnd` or `ClockButton` rects during Explorer boot.
pub(crate) fn is_valid_tray_notify_rect(notify: RECT, tb: RECT) -> bool {
    notify.left > tb.left
        && notify.right > notify.left
        && (notify.right - notify.left) >= 32
        && notify.right <= tb.right + 4
}

#[derive(Debug, Clone, Copy)]
pub struct StripPlacementInput {
    pub tb_width_px: i32,
    pub tray_rel_left_px: i32,
    pub strip_w_px: i32,
    pub scale_factor: f32,
    pub is_secondary: bool,
    pub taskbar_centered: bool,
    pub auto_pos: bool,
    pub manual_offset_dip: i32,
}

/// Pure horizontal child-X placement inside the parent taskbar (`0..tb_width_px`).
/// Handles left-aligned, Win11 centered right-zone, centered left-zone fallback, narrow laptop
/// clamping, and manual offset clamping without ever overlapping `TrayNotifyWnd`/clock.
pub fn compute_strip_child_x_pure(input: &StripPlacementInput) -> i32 {
    let sf = input.scale_factor.clamp(1.0, 4.0);
    let gap = (8.0 * sf).round() as i32;
    let edge_pad = (8.0 * sf).round() as i32;
    let min_x_auto = if !input.taskbar_centered && !input.is_secondary {
        (48.0 * sf).round() as i32
    } else {
        edge_pad
    };
    let min_x_manual = edge_pad;
    let tray_safe_max_x = (input.tray_rel_left_px - gap - input.strip_w_px).max(edge_pad);
    let abs_max_x = (input.tb_width_px - input.strip_w_px - edge_pad)
        .min(tray_safe_max_x)
        .max(edge_pad);

    if input.auto_pos {
        let right_anchor_x = (input.tray_rel_left_px - gap - input.strip_w_px)
            .clamp(min_x_auto.min(abs_max_x), abs_max_x);
        if !input.taskbar_centered {
            return right_anchor_x;
        }
        let center_half = ((input.tb_width_px as f32) * 0.16)
            .clamp(180.0 * sf, 300.0 * sf)
            .round() as i32;
        let center_right = input.tb_width_px / 2 + center_half + gap;
        let center_left = input.tb_width_px / 2 - center_half - gap;
        let right_zone_w = input.tray_rel_left_px - gap - center_right;
        let left_reserve = if input.is_secondary {
            edge_pad
        } else {
            (160.0 * sf).round() as i32
        };
        let left_zone_w = center_left - left_reserve;

        if input.strip_w_px <= right_zone_w {
            right_anchor_x
        } else if input.strip_w_px <= left_zone_w {
            (center_left - input.strip_w_px)
                .max(left_reserve)
                .clamp(edge_pad, abs_max_x)
        } else {
            right_anchor_x
        }
    } else {
        let raw_x = input.tray_rel_left_px - gap
            + (input.manual_offset_dip as f32 * sf).round() as i32
            - input.strip_w_px;
        raw_x.clamp(min_x_manual, abs_max_x)
    }
}

/// Converts a rendered strip child X (`0..tb_width_px`) back into its equivalent manual offset
/// in logical DIP relative to `tray_rel_left_px - gap` (shared by drag start & Settings nudge).
pub fn offset_dip_from_child_x_pure(
    child_x_px: i32,
    strip_w_px: i32,
    tray_rel_left_px: i32,
    scale_factor: f32,
) -> i32 {
    let sf = scale_factor.clamp(1.0, 4.0);
    let gap_px = (8.0 * sf).round() as i32;
    (((child_x_px + strip_w_px + gap_px) - tray_rel_left_px) as f32 / sf).round() as i32
}

/// Seeds the starting offset (DIP) for Settings nudge buttons (`<- 10` / `10 ->`) from the
/// currently displayed strip position when `strip_auto_pos == true`, preventing a sudden jump
/// from a left-of-center auto-positioned strip back to `0` (`P2-8`).
pub fn seed_nudge_base_offset_pure(
    tb: TaskbarGeometry,
    compact_w: i32,
    strip_auto_pos: bool,
    saved_offset_dip: i32,
) -> i32 {
    if !strip_auto_pos {
        return saved_offset_dip;
    }
    let sf = tb.scale_factor.clamp(1.0, 4.0);
    let strip_w_px = (compact_w as f32 * sf).round() as i32;
    let tray_rel = (tb.tray_left - tb.taskbar_left).max(0);
    let child_x_px = compute_strip_child_x_pure(&StripPlacementInput {
        tb_width_px: (tb.taskbar_right - tb.taskbar_left).max(200),
        tray_rel_left_px: tray_rel,
        strip_w_px,
        scale_factor: sf,
        is_secondary: tb.is_secondary,
        taskbar_centered: tb.centered,
        auto_pos: true,
        manual_offset_dip: saved_offset_dip,
    });
    offset_dip_from_child_x_pure(child_x_px, strip_w_px, tray_rel, sf)
}

impl TaskbarGeometry {
    pub fn height(&self) -> i32 {
        (self.taskbar_bottom - self.taskbar_top).max(36)
    }
}

/// Queries effective DPI scale factor for a given `HMONITOR` via `GetDpiForMonitor`.
unsafe fn monitor_scale_factor(hmon: HMONITOR) -> f32 {
    if hmon.0.is_null() {
        return 1.0;
    }
    let mut dpi_x: u32 = 96;
    let mut dpi_y: u32 = 96;
    if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() && dpi_x >= 96 {
        (dpi_x as f32 / 96.0).clamp(1.0, 4.0)
    } else {
        1.0
    }
}

unsafe fn monitor_info_for_window(hwnd: HWND) -> Option<(HMONITOR, MONITORINFO)> {
    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if hmon.0.is_null() {
        return None;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
        Some((hmon, mi))
    } else {
        None
    }
}

/// Queries active connected physical displays via `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)`
/// and `DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME` (falling back to `EnumDisplayMonitors`).
pub fn detect_active_monitors() -> Vec<String> {
    if let Some(names) = detect_active_monitors_ccd() {
        if !names.is_empty() {
            return names;
        }
    }
    detect_active_monitors_enum_fallback()
}

fn detect_active_monitors_ccd() -> Option<Vec<String>> {
    let mut path_count: u32 = 0;
    let mut mode_count: u32 = 0;
    for _ in 0..3 {
        if unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        }
        .0 != 0
        {
            return None;
        }
        if path_count == 0 {
            return Some(Vec::new());
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let err = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if err == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if err.0 != 0 {
            return None;
        }

        let mut seen_targets: HashSet<(i32, u32, u32)> = HashSet::new();
        let mut names = Vec::new();
        for path in paths.iter().take(path_count as usize) {
            let adapter = path.targetInfo.adapterId;
            let tid = path.targetInfo.id;
            if !seen_targets.insert((adapter.HighPart, adapter.LowPart, tid)) {
                continue;
            }
            let mut target_name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: adapter,
                    id: tid,
                },
                ..Default::default()
            };
            let friendly = unsafe {
                if DisplayConfigGetDeviceInfo(&mut target_name.header) == 0 {
                    let raw = &target_name.monitorFriendlyDeviceName;
                    let nul = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
                    String::from_utf16_lossy(&raw[..nul]).trim().to_string()
                } else {
                    String::new()
                }
            };
            if friendly.is_empty() {
                names.push(format!("Monitor {}", names.len() + 1));
            } else {
                names.push(friendly);
            }
        }
        return Some(names);
    }
    None
}

unsafe extern "system" fn count_monitors_proc(
    _hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let counter = data.0 as *mut usize;
    if !counter.is_null() {
        *counter += 1;
    }
    BOOL(1)
}

/// Fast active physical display count via pure GDI `EnumDisplayMonitors` (zero CCD/RPC threads).
/// Used while collapsed so periodic monitor checks never spin up Windows RPC threadpool workers.
pub fn detect_active_monitor_count_fast() -> usize {
    let mut count: usize = 0;
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(count_monitors_proc),
            LPARAM(&mut count as *mut usize as isize),
        );
    }
    count
}

fn detect_active_monitors_enum_fallback() -> Vec<String> {
    let count = detect_active_monitor_count_fast();
    (1..=count).map(|i| format!("Monitor {}", i)).collect()
}

pub fn query_taskbar_geometry(secondary: bool) -> Option<TaskbarGeometry> {
    unsafe {
        // Shell_SecondaryTrayWnd is the taskbar on the other screen (Windows 11 "show taskbar on all displays").
        // Fall back to the primary taskbar if the secondary one does not exist.
        let secondary_hwnd: HWND = if secondary {
            FindWindowW(w!("Shell_SecondaryTrayWnd"), PCWSTR::null()).unwrap_or_default()
        } else {
            HWND::default()
        };
        let is_secondary = !secondary_hwnd.0.is_null();
        let tray_hwnd: HWND = if is_secondary {
            secondary_hwnd
        } else {
            FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?
        };
        if tray_hwnd.0.is_null() {
            return None;
        }
        let mut tb_rect = RECT::default();
        GetWindowRect(tray_hwnd, &mut tb_rect).ok()?;
        if !is_valid_taskbar_rect(tb_rect.left, tb_rect.top, tb_rect.right, tb_rect.bottom) {
            return None;
        }

        let (scale_factor, work_rect) = match monitor_info_for_window(tray_hwnd) {
            Some((hmon, mi)) => (monitor_scale_factor(hmon), mi.rcWork),
            None => (
                1.0,
                RECT {
                    left: tb_rect.left,
                    top: 0,
                    right: tb_rect.right,
                    bottom: tb_rect.top,
                },
            ),
        };

        // Locate TrayNotifyWnd (system tray clock + notification icons on the right).
        // Windows 11 `Shell_SecondaryTrayWnd` omits `TrayNotifyWnd` and hosts a clock + bell
        // (~124-136 logical px wide with DE date/time) rather than the full 220 DIP primary tray.
        let fallback_tray_w = if is_secondary {
            (136.0 * scale_factor).round() as i32
        } else {
            (220.0 * scale_factor).round() as i32
        };
        let mut tray_left = tb_rect.right - fallback_tray_w;

        if let Ok(notify_hwnd) =
            FindWindowExW(tray_hwnd, HWND::default(), w!("TrayNotifyWnd"), PCWSTR::null())
        {
            if !notify_hwnd.0.is_null() {
                let mut notify_rect = RECT::default();
                if GetWindowRect(notify_hwnd, &mut notify_rect).is_ok()
                    && is_valid_tray_notify_rect(notify_rect, tb_rect)
                {
                    tray_left = notify_rect.left;
                }
            }
        } else if is_secondary {
            // Secondary Win10/11 builds may expose a ClockButton child directly.
            if let Ok(clock_hwnd) =
                FindWindowExW(tray_hwnd, HWND::default(), w!("ClockButton"), PCWSTR::null())
            {
                if !clock_hwnd.0.is_null() {
                    let mut clock_rect = RECT::default();
                    if GetWindowRect(clock_hwnd, &mut clock_rect).is_ok()
                        && is_valid_tray_notify_rect(clock_rect, tb_rect)
                    {
                        tray_left = clock_rect.left;
                    }
                }
            }
        }

        Some(TaskbarGeometry {
            tray_hwnd,
            is_secondary,
            centered: read_windows_taskbar_is_centered(),
            taskbar_left: tb_rect.left,
            taskbar_top: tb_rect.top,
            taskbar_right: tb_rect.right,
            taskbar_bottom: tb_rect.bottom,
            tray_left,
            work_left: work_rect.left,
            work_top: work_rect.top,
            work_right: work_rect.right,
            work_bottom: work_rect.bottom,
            scale_factor,
        })
    }
}

/// Pure taskbar/flyout coordinate layout using the target monitor's per-monitor DPI and work area.
/// Anchors the expanded flyout cleanly centered above the strip's actual taskbar position (clamped
/// inside `rcWork`) and clamps expanded height/width to `rcWork - 16` so laptops never clip.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_taskbar_rect_pure(
    tb: TaskbarGeometry,
    expanded: bool,
    compact_w: i32,
    expanded_w: i32,
    expanded_h: i32,
    taskbar_offset_x: i32,
    strip_auto_pos: bool,
) -> (f32, f32, f32, f32, bool) {
    let sf = tb.scale_factor.clamp(1.0, 4.0);
    let tb_h_pts = (tb.height() as f32 / sf).clamp(38.0, 56.0);
    let strip_w_pts = compact_w as f32;
    let strip_h_pts = (tb_h_pts - 4.0).max(36.0);

    let tb_top_pts = (tb.taskbar_top as f32) / sf;
    let tb_left_pts = (tb.taskbar_left as f32) / sf;
    let tb_right_pts = (tb.taskbar_right as f32) / sf;
    let work_left_pts = (tb.work_left as f32) / sf;
    let work_top_pts = (tb.work_top as f32) / sf;
    let work_right_pts = (tb.work_right as f32) / sf;
    let work_bottom_pts = (tb.work_bottom as f32) / sf;
    let work_h_pts = (work_bottom_pts - work_top_pts).max(260.0);

    let strip_child_x_px = compute_strip_child_x_pure(&StripPlacementInput {
        tb_width_px: (tb.taskbar_right - tb.taskbar_left).max(200),
        tray_rel_left_px: (tb.tray_left - tb.taskbar_left).max(0),
        strip_w_px: (strip_w_pts * sf).round() as i32,
        scale_factor: sf,
        is_secondary: tb.is_secondary,
        taskbar_centered: tb.centered,
        auto_pos: strip_auto_pos,
        manual_offset_dip: taskbar_offset_x,
    });
    let strip_x_pts = tb_left_pts + (strip_child_x_px as f32 / sf);
    let strip_center_pts = strip_x_pts + strip_w_pts * 0.5;

    if !expanded {
        let y = tb_top_pts + (tb_h_pts - strip_h_pts) / 2.0;
        (strip_x_pts, y, strip_w_pts, strip_h_pts, true)
    } else {
        let span_left = if work_right_pts > work_left_pts {
            work_left_pts
        } else {
            tb_left_pts
        };
        let span_right = if work_right_pts > work_left_pts {
            work_right_pts
        } else {
            tb_right_pts
        };
        let work_w_pts = (span_right - span_left).max(176.0);
        let max_w = (work_w_pts - 16.0).max(160.0);
        let max_h = (work_h_pts - 16.0).max(200.0);
        let w = (expanded_w as f32).min(max_w);
        let h = (expanded_h as f32).min(max_h);
        let x_min = span_left + 8.0;
        let x_max = (span_right - w - 8.0).max(x_min);
        let x = (strip_center_pts - w * 0.5).clamp(x_min, x_max);
        let y_min = work_top_pts + 8.0;
        let y_max = (work_bottom_pts - h - 8.0).max(y_min);
        let y = (tb_top_pts - h - 8.0).clamp(y_min, y_max);
        (x, y, w, h, true)
    }
}

/// Computes exact target-monitor physical pixel geometry `(phys_x, phys_y, phys_w, phys_h, grows_up)`
/// for atomic single-call Win32 `SetWindowPos` resizing (eliminates 2-step taskbar jumps).
#[allow(clippy::too_many_arguments)]
pub fn compute_window_rect_physical(
    placement: &str,
    expanded: bool,
    compact_w: i32,
    compact_h: i32,
    expanded_w: i32,
    expanded_h: i32,
    taskbar_offset_x: i32,
    strip_auto_pos: bool,
    fallback_sf: f32,
    taskbar_secondary: bool,
) -> (i32, i32, i32, i32, bool) {
    if placement == "taskbar" {
        if let Some(tb) = query_taskbar_geometry(taskbar_secondary) {
            let sf = tb.scale_factor.clamp(1.0, 4.0);
            let (tx, ty, w, h, grows_up) = compute_taskbar_rect_pure(
                tb,
                expanded,
                compact_w,
                expanded_w,
                expanded_h,
                taskbar_offset_x,
                strip_auto_pos,
            );
            return (
                (tx * sf).round() as i32,
                (ty * sf).round() as i32,
                (w * sf).round().max(1.0) as i32,
                (h * sf).round().max(1.0) as i32,
                grows_up,
            );
        }
    }

    let (work, mon_sf) = unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.0.is_null() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (mi.rcWork, monitor_scale_factor(hmon))
        } else {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: sw,
                    bottom: (sh - 48).max(240),
                },
                fallback_sf.max(1.0),
            )
        }
    };
    let sf = mon_sf.clamp(1.0, 4.0);
    let (x, y, w, h, grows_up) = compute_desktop_rect_pure(
        work,
        sf,
        placement,
        expanded,
        compact_w,
        compact_h,
        expanded_w,
        expanded_h,
    );
    (
        (x * sf).round() as i32,
        (y * sf).round() as i32,
        (w * sf).round().max(1.0) as i32,
        (h * sf).round().max(1.0) as i32,
        grows_up,
    )
}

/// Pure desktop-corner coordinate layout (`"tr"`, `"tc"`, `"br"`, `"tl"`, `"bl"`) using the monitor
/// work area and effective DPI. Clamps BOTH expanded width and height to `work - 16` so wide skins
/// such as `Horizon` (`804x316` / `804x520`) never clip on small or 150%-DPI screens.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_desktop_rect_pure(
    work: RECT,
    mon_sf: f32,
    placement: &str,
    expanded: bool,
    compact_w: i32,
    compact_h: i32,
    expanded_w: i32,
    expanded_h: i32,
) -> (f32, f32, f32, f32, bool) {
    let sf = mon_sf.clamp(1.0, 4.0);
    let work_left_pts = work.left as f32 / sf;
    let work_top_pts = work.top as f32 / sf;
    let work_w_pts = ((work.right - work.left) as f32 / sf).max(176.0);
    let work_h_pts = ((work.bottom - work.top) as f32 / sf).max(216.0);
    let margin = 16.0;
    let max_w = (work_w_pts - 16.0).max(160.0);
    let max_h = (work_h_pts - 16.0).max(200.0);
    let w = if expanded {
        (expanded_w as f32).min(max_w)
    } else {
        (compact_w as f32).min(max_w)
    };
    let h = if expanded {
        (expanded_h as f32).min(max_h)
    } else {
        (compact_h as f32).min(max_h)
    };

    let grows_up = placement.starts_with('b');
    let x_min = work_left_pts + 8.0;
    let x_max = (work_left_pts + work_w_pts - w - 8.0).max(x_min);
    let raw_x = match placement {
        "tc" => work_left_pts + ((work_w_pts - w) / 2.0).round(),
        "bl" | "tl" => work_left_pts + margin,
        _ => work_left_pts + work_w_pts - w - margin,
    };
    let x = raw_x.clamp(x_min, x_max);

    let y_min = work_top_pts + 8.0;
    let y_max = (work_top_pts + work_h_pts - h - 8.0).max(y_min);
    let raw_y = if grows_up {
        work_top_pts + work_h_pts - h - margin
    } else {
        work_top_pts + margin
    };
    let y = raw_y.clamp(y_min, y_max);
    (x, y, w, h, grows_up)
}

/// Converts a target monitor's logical position `(x_target_pts, y_target_pts)` at `target_sf`
/// into the logical coordinate space expected by `egui-winit`'s `ViewportCommand::OuterPosition`,
/// which multiplies by the window's CURRENT `cur_pixels_per_point` before calling Win32.
pub(crate) fn target_pos_for_winit_outer_position(
    x_target_pts: f32,
    y_target_pts: f32,
    target_sf: f32,
    cur_pixels_per_point: f32,
) -> (f32, f32) {
    let tsf = target_sf.clamp(1.0, 4.0);
    let cpp = cur_pixels_per_point.clamp(1.0, 4.0);
    let ratio = tsf / cpp;
    (x_target_pts * ratio, y_target_pts * ratio)
}

/// Calculates logical coordinates `(x_winit, y_winit, w_pts, h_pts, grows_up)` for either:
/// - `"taskbar"`: Docked inside the Windows taskbar next to the system tray / clock
/// - `"tr"` / `"tc"` / `"br"`: Desktop corner placements
///
/// `(x_winit, y_winit)` is converted from exact target-monitor physical pixels using the window's
/// current `scale_factor` (`ctx.pixels_per_point()`), preventing off-screen jumps on mixed-DPI
/// multi-monitor transitions (e.g., moving from a 150% primary screen to a 100% secondary screen).
#[allow(clippy::too_many_arguments)]
pub fn compute_window_rect(
    placement: &str,
    expanded: bool,
    compact_w: i32,
    compact_h: i32,
    expanded_w: i32,
    expanded_h: i32,
    taskbar_offset_x: i32,
    strip_auto_pos: bool,
    scale_factor: f32,
    taskbar_secondary: bool,
) -> (f32, f32, f32, f32, bool) {
    if placement == "taskbar" {
        if let Some(tb) = query_taskbar_geometry(taskbar_secondary) {
            let (tx, ty, w, h, grows_up) = compute_taskbar_rect_pure(
                tb,
                expanded,
                compact_w,
                expanded_w,
                expanded_h,
                taskbar_offset_x,
                strip_auto_pos,
            );
            let (wx, wy) = target_pos_for_winit_outer_position(tx, ty, tb.scale_factor, scale_factor);
            return (wx, wy, w, h, grows_up);
        }
    }

    // Fallback or desktop corner placements ("tr", "tc", "br") using primary monitor work area & DPI.
    let (work, mon_sf) = unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !hmon.0.is_null() && GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (mi.rcWork, monitor_scale_factor(hmon))
        } else {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: sw,
                    bottom: (sh - 48).max(240),
                },
                scale_factor.max(1.0),
            )
        }
    };
    let sf = mon_sf.max(1.0);
    let (x, y, w, h, grows_up) = compute_desktop_rect_pure(
        work,
        sf,
        placement,
        expanded,
        compact_w,
        compact_h,
        expanded_w,
        expanded_h,
    );
    let (wx, wy) = target_pos_for_winit_outer_position(x, y, sf, scale_factor);
    (wx, wy, w, h, grows_up)
}

/// Checks whether a window rect covers the entire target monitor (supports horizontal,
/// vertical, and negative-coordinate multi-monitor topologies).
pub(crate) fn rect_covers_monitor(win: RECT, mon: RECT) -> bool {
    win.left <= mon.left + 4
        && win.top <= mon.top + 4
        && win.right >= mon.right - 4
        && win.bottom >= mon.bottom - 4
}

#[inline]
pub(crate) fn eq_utf16_ascii(wide: &[u16], ascii: &str) -> bool {
    wide.len() == ascii.len()
        && wide
            .iter()
            .zip(ascii.bytes())
            .all(|(&w, b)| w == b as u16)
}

unsafe fn is_shell_or_desktop_window(w: HWND) -> bool {
    let mut buf = [0u16; 64];
    let raw_len = GetClassNameW(w, &mut buf);
    let len = (raw_len.max(0) as usize).min(buf.len());
    if len == 0 {
        return true;
    }
    let slice = &buf[..len];
    eq_utf16_ascii(slice, "Progman")
        || eq_utf16_ascii(slice, "WorkerW")
        || eq_utf16_ascii(slice, "Shell_TrayWnd")
        || eq_utf16_ascii(slice, "Shell_SecondaryTrayWnd")
        || eq_utf16_ascii(slice, "Windows.UI.Core.CoreWindow")
        || eq_utf16_ascii(slice, "XamlExplorerHostIslandWindow")
        || eq_utf16_ascii(slice, "ForegroundStaging")
}

unsafe fn window_covers_full_screen_and_taskbar(
    w: HWND,
    hwnd: HWND,
    tray_hwnd: HWND,
    mon_rect: &RECT,
    tb_rect: &RECT,
) -> bool {
    if w.0.is_null() || w == hwnd || w == tray_hwnd || !IsWindowVisible(w).as_bool() {
        return false;
    }
    let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
    // Ignore click-through overlays or toolwindows
    if (ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0 {
        return false;
    }
    if is_shell_or_desktop_window(w) {
        return false;
    }
    let mut r = RECT::default();
    if GetWindowRect(w, &mut r).is_err() {
        return false;
    }
    // A maximized window stops at the taskbar edge; a fullscreen window covers the entire
    // target monitor rect (`rcMonitor`) including the taskbar strip.
    rect_covers_monitor(r, *mon_rect) && r.bottom >= tb_rect.bottom - 4
}

/// Returns true if the active foreground application (or a window currently above `tray_hwnd`)
/// is in fullscreen mode covering the target monitor and its taskbar.
unsafe fn is_fullscreen_covering_taskbar(hwnd: HWND, tray_hwnd: HWND) -> bool {
    let mut tb_rect = RECT::default();
    if tray_hwnd.0.is_null() || GetWindowRect(tray_hwnd, &mut tb_rect).is_err() {
        return false;
    }
    let mon_rect = monitor_info_for_window(tray_hwnd)
        .map(|(_, mi)| mi.rcMonitor)
        .unwrap_or(RECT {
            left: tb_rect.left,
            top: 0,
            right: tb_rect.right,
            bottom: tb_rect.bottom,
        });

    // 1. Check the active foreground window (and its root window)
    let fg = GetForegroundWindow();
    if !fg.0.is_null() {
        let root = GetAncestor(fg, GA_ROOT);
        let target = if !root.0.is_null() { root } else { fg };
        if target == tray_hwnd || is_shell_or_desktop_window(target) {
            // The user explicitly focused the taskbar or Start Menu (e.g. pressed Win key),
            // so the taskbar is intentionally shown!
            return false;
        }
        if window_covers_full_screen_and_taskbar(target, hwnd, tray_hwnd, &mon_rect, &tb_rect) {
            return true;
        }
    }

    // 2. Also check if any visible application window in front of the taskbar covers the monitor
    let mut cur = GetWindow(tray_hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut steps = 0;
    while !cur.0.is_null() && steps < 40 {
        if window_covers_full_screen_and_taskbar(cur, hwnd, tray_hwnd, &mon_rect, &tb_rect) {
            return true;
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        steps += 1;
    }

    false
}

unsafe fn is_tray_above_widget(hwnd: HWND, tray_hwnd: HWND) -> bool {
    let mut cur = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut steps = 0;
    while !cur.0.is_null() && steps < 64 {
        if cur == tray_hwnd {
            return true;
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        steps += 1;
    }
    false
}

/// Returns true iff `hwnd` is a valid window owned by the current process.
unsafe fn hwnd_belongs_to_current_process(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
        return false;
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    pid != 0 && pid == GetCurrentProcessId()
}

struct EnumOwnWindowCtx {
    my_pid: u32,
    expected_title: Vec<u16>,
    found: HWND,
}

unsafe extern "system" fn enum_own_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumOwnWindowCtx);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != ctx.my_pid {
        return BOOL(1);
    }
    let mut title_buf = [0u16; 128];
    let raw_len = GetWindowTextW(hwnd, &mut title_buf);
    let len = (raw_len.max(0) as usize).min(title_buf.len());
    if len == ctx.expected_title.len() && title_buf[..len] == ctx.expected_title[..] {
        ctx.found = hwnd;
        return BOOL(0);
    }
    BOOL(1)
}

/// Finds our own top-level HWND verified against `GetCurrentProcessId()`.
/// Never returns another process's window even if a foreign window shares the same title.
pub fn find_own_hwnd(title: &str) -> HWND {
    unsafe {
        let wide_nul: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wide_nul.as_ptr())) {
            if hwnd_belongs_to_current_process(hwnd) {
                return hwnd;
            }
        }
        let mut ctx = EnumOwnWindowCtx {
            my_pid: GetCurrentProcessId(),
            expected_title: title.encode_utf16().collect(),
            found: HWND::default(),
        };
        let _ = EnumWindows(
            Some(enum_own_window_proc),
            LPARAM(&mut ctx as *mut EnumOwnWindowCtx as isize),
        );
        ctx.found
    }
}

/// The taskbar the widget is docked to: the secondary one if requested and present, else the primary one.
pub fn resolve_tray_hwnd(secondary: bool) -> HWND {
    unsafe {
        if secondary {
            if let Ok(h) = FindWindowW(w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
                if !h.0.is_null() {
                    return h;
                }
            }
        }
        FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default()
    }
}

/// Applies `WS_EX_TOOLWINDOW` and taskbar owner/z-order styling directly to a known PID-verified
/// `hwnd` (avoiding `FindWindowW` and optionally skipping the 40-window fullscreen scan on explicit
/// user pill clicks).
pub fn enforce_taskbar_overlay_style_hwnd(
    hwnd: HWND,
    pinned: bool,
    in_taskbar: bool,
    secondary: bool,
    skip_fullscreen_scan: bool,
) -> bool {
    unsafe {
        if !hwnd_belongs_to_current_process(hwnd) {
            return false;
        }
        let tray_hwnd = resolve_tray_hwnd(secondary);
        let fullscreen = if skip_fullscreen_scan {
            false
        } else {
            is_fullscreen_covering_taskbar(hwnd, tray_hwnd)
        };
        let want_topmost = (pinned || in_taskbar) && !fullscreen;

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let desired = (ex_style | WS_EX_TOOLWINDOW.0) & !WS_EX_NOACTIVATE.0;
        if ex_style != desired {
            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, desired as i32);
        }

        if fullscreen {
            if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
                let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
        } else if want_topmost {
            if !tray_hwnd.0.is_null() {
                let target_owner = if in_taskbar { tray_hwnd.0 as isize } else { 0 };
                if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != target_owner {
                    let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, target_owner);
                }
            }
            let is_topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            if !is_topmost || (!tray_hwnd.0.is_null() && is_tray_above_widget(hwnd, tray_hwnd)) {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        } else {
            // Unpinned desktop placement: release taskbar owner and drop WS_EX_TOPMOST.
            if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
                let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
            }
            let is_topmost = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            if is_topmost {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
        }
        true
    }
}

/// Applies `WS_EX_TOOLWINDOW` and taskbar owner/z-order styling to our own PID-verified HWND.
/// Returns `true` if our window was found and styled, `false` if not yet created.
#[allow(dead_code)]
pub fn enforce_taskbar_overlay_style(
    title: &str,
    pinned: bool,
    in_taskbar: bool,
    secondary: bool,
) -> bool {
    let hwnd = find_own_hwnd(title);
    if hwnd.0.is_null() {
        return false;
    }
    enforce_taskbar_overlay_style_hwnd(hwnd, pinned, in_taskbar, secondary, false)
}

/// Idle fallback interval of the event-driven z-order guardian (catches silent F11 fullscreen).
/// Foreground switches wake immediately via `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`.
const GUARD_FALLBACK_MS: u32 = 10_000;

/// Set by the WinEvent hook or UI geometry changes when z-order should be re-verified immediately.
static GUARD_DIRTY: AtomicBool = AtomicBool::new(true);
/// Thread ID of `z-guard` so `notify_zguard_dirty` can wake it immediately when idle-sleeping.
static GUARD_THREAD_ID: AtomicU32 = AtomicU32::new(0);

pub fn notify_zguard_dirty() {
    GUARD_DIRTY.store(true, Ordering::Release);
    let tid = GUARD_THREAD_ID.load(Ordering::Acquire);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_APP + 1, WPARAM(0), LPARAM(0));
        }
    }
}

unsafe extern "system" fn on_win_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    GUARD_DIRTY.store(true, Ordering::Release);
}

struct CachedHwnd(HWND);

impl CachedHwnd {
    unsafe fn get_own(&mut self, title: &str) -> HWND {
        if !hwnd_belongs_to_current_process(self.0) {
            self.0 = find_own_hwnd(title);
        }
        self.0
    }

    unsafe fn get_tray(&mut self, secondary: bool) -> HWND {
        if self.0 .0.is_null() || !IsWindow(self.0).as_bool() {
            self.0 = resolve_tray_hwnd(secondary);
        }
        self.0
    }
}

struct WinEventGuard(HWINEVENTHOOK);
impl Drop for WinEventGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

/// Spawns an event-driven background Win32 thread that keeps the widget at the right z-order:
/// 1. When `z_state == 0` (native taskbar strip active while flyout collapsed, or unpinned),
///    unhooks WinEvent hooks and sleeps with 0 wakeups until `notify_zguard_dirty()` posts a wakeup.
/// 2. While active (`z_state != 0`), wakes on `EVENT_SYSTEM_FOREGROUND` / `EVENT_SYSTEM_MINIMIZEEND`
///    and falls back to checking every `10 s` at idle.
/// 3. Pauses all z-order / HWND scans while `display_power_state() == 0` (monitor off).
/// 4. Verifies cached HWND belongs to `GetCurrentProcessId()` and uses `SWP_ASYNCWINDOWPOS`.
pub fn spawn_taskbar_zorder_guardian(
    title: &'static str,
    z_state: std::sync::Arc<std::sync::atomic::AtomicU8>,
) {
    // z_state bits: bit 0 = pinned, bit 1 = in_taskbar, bit 2 = secondary taskbar
    let _ = std::thread::Builder::new().name("z-guard".into()).spawn(move || {
        // Ensure a Win32 message queue exists before exposing our thread ID to PostThreadMessageW.
        unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE);
            GUARD_THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
        }

        let mut was_fullscreen = false;
        let mut own = CachedHwnd(HWND::default());
        let mut tray = CachedHwnd(HWND::default());
        let mut tray_secondary = false;
        let mut prev_z_bits = 0u8;
        let mut last_check = Instant::now()
            .checked_sub(Duration::from_millis(GUARD_FALLBACK_MS as u64))
            .unwrap_or_else(Instant::now);

        let mut hook_fg: Option<WinEventGuard> = None;
        let mut hook_min: Option<WinEventGuard> = None;

        let async_flags =
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS;

        loop {
            let bits_now = z_state.load(Ordering::Relaxed);
            let want_active = (bits_now & 3) != 0;

            if want_active {
                if hook_fg.is_none() {
                    hook_fg = Some(WinEventGuard(unsafe {
                        SetWinEventHook(
                            EVENT_SYSTEM_FOREGROUND,
                            EVENT_SYSTEM_FOREGROUND,
                            None,
                            Some(on_win_event),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        )
                    }));
                }
                if hook_min.is_none() {
                    hook_min = Some(WinEventGuard(unsafe {
                        SetWinEventHook(
                            EVENT_SYSTEM_MINIMIZEEND,
                            EVENT_SYSTEM_MINIMIZEEND,
                            None,
                            Some(on_win_event),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        )
                    }));
                }
            } else {
                // Zero-wakeup standby while collapsed in native-strip mode or unpinned:
                // unhook OS foreground events so Alt-Tab never wakes this thread.
                hook_fg = None;
                hook_min = None;
            }

            let wait_ms = if want_active {
                GUARD_FALLBACK_MS
            } else {
                INFINITE
            };
            unsafe {
                let _ = MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }

            // Pause z-order checks completely while the display is off (DPMS Off).
            if crate::endsession::display_power_state() == crate::endsession::DISPLAY_OFF {
                GUARD_DIRTY.store(false, Ordering::Relaxed);
                continue;
            }

            let bits = z_state.load(Ordering::Relaxed);
            let dirty = GUARD_DIRTY.swap(false, Ordering::AcqRel);
            if (bits & 3) == 0 && (prev_z_bits & 3) == 0 {
                // Nothing to do: avoid GetWindowLong* / FindWindowW completely.
                continue;
            }

            let fallback_due =
                last_check.elapsed() >= Duration::from_millis(GUARD_FALLBACK_MS as u64);

            if !dirty && bits == prev_z_bits && !fallback_due {
                continue;
            }
            let was_active = (prev_z_bits & 3) != 0;
            prev_z_bits = bits;
            last_check = Instant::now();

            let pinned = (bits & 1) != 0;
            let in_taskbar = (bits & 2) != 0;
            let secondary = (bits & 4) != 0;
            if secondary != tray_secondary {
                tray = CachedHwnd(HWND::default());
                tray_secondary = secondary;
            }
            if pinned || in_taskbar {
                unsafe {
                    let hwnd = own.get_own(title);
                    if !hwnd.0.is_null() {
                        // Ensure WS_EX_TOOLWINDOW remains set so the overlay stays hidden from Alt-Tab.
                        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
                        let desired = (ex_style | WS_EX_TOOLWINDOW.0) & !WS_EX_NOACTIVATE.0;
                        if ex_style != desired {
                            let _ = SetWindowLongW(hwnd, GWL_EXSTYLE, desired as i32);
                        }
                        let tray_hwnd = tray.get_tray(secondary);
                        let fullscreen = is_fullscreen_covering_taskbar(hwnd, tray_hwnd);

                        if fullscreen {
                            if !was_fullscreen
                                || (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0
                            {
                                if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
                                    let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
                                }
                                let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, async_flags);
                                let _ = SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, async_flags);
                                was_fullscreen = true;
                            }
                        } else {
                            if !tray_hwnd.0.is_null() {
                                let target_owner =
                                    if in_taskbar { tray_hwnd.0 as isize } else { 0 };
                                if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != target_owner {
                                    let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, target_owner);
                                }
                            }

                            let is_topmost =
                                (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                            let tray_above = !tray_hwnd.0.is_null()
                                && is_tray_above_widget(hwnd, tray_hwnd);

                            if was_fullscreen || !is_topmost || tray_above {
                                let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, async_flags);
                                was_fullscreen = false;
                            }
                        }
                    }
                }
            } else if was_active {
                // Transitioned to unpinned / hidden: clear stale taskbar owner and TOPMOST once.
                unsafe {
                    let hwnd = own.get_own(title);
                    if !hwnd.0.is_null() {
                        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != 0 {
                            let _ = SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, 0);
                        }
                        let is_topmost =
                            (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
                        if is_topmost {
                            let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, async_flags);
                        }
                        was_fullscreen = false;
                    }
                }
            }
        }
    });
}

/// Returns system idle seconds (fallback when DPMS notification registration fails).
pub fn system_idle_seconds() -> u64 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            let now = GetTickCount();
            let diff_ms = now.wrapping_sub(lii.dwTime);
            return (diff_ms / 1000) as u64;
        }
        0
    }
}

/// Clamps a taskbar offset to the range the strip can actually reach without overlapping the tray,
/// using the target taskbar monitor's own DPI scale factor.
pub fn clamp_taskbar_offset(offset: i32, compact_w: i32, _scale_factor: f32, secondary: bool) -> i32 {
    let Some(tb) = query_taskbar_geometry(secondary) else {
        return offset;
    };
    let sf = tb.scale_factor.clamp(1.0, 4.0);
    let tray_rel_pts = (tb.tray_left - tb.taskbar_left) as f32 / sf;
    let min_x_pts = 8.0_f32;
    let gap_pts = 8.0_f32;
    // raw_x_pts = tray_rel_pts - gap_pts + offset - compact_w
    // Clamp so raw_x_pts stays inside [min_x_pts, tray_rel_pts - gap_pts - compact_w] (offset <= 0).
    let lo = (min_x_pts + compact_w as f32 - (tray_rel_pts - gap_pts)).round() as i32;
    offset.clamp(lo.min(0), 0)
}

/// Mouse position in physical screen pixels (independent of our own window moving).
pub fn cursor_x() -> Option<i32> {
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? };
    Some(p.x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_covers_monitor_handles_vertical_and_negative_topologies() {
        // Primary 1920x1080 at origin
        let primary = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(rect_covers_monitor(
            RECT { left: 0, top: 0, right: 1920, bottom: 1080 },
            primary
        ));
        // Maximized window leaves taskbar uncovered
        assert!(!rect_covers_monitor(
            RECT { left: 0, top: 0, right: 1920, bottom: 1032 },
            primary
        ));

        // Vertical monitor stacked BELOW primary (y = 1440..2520)
        let below = RECT { left: 0, top: 1440, right: 1920, bottom: 2520 };
        assert!(rect_covers_monitor(
            RECT { left: 0, top: 1440, right: 1920, bottom: 2520 },
            below
        ));
        assert!(!rect_covers_monitor(
            RECT { left: 0, top: 0, right: 1920, bottom: 1440 },
            below
        ));

        // Monitor placed ABOVE and LEFT of primary (negative coordinates)
        let above_left = RECT { left: -2560, top: -1440, right: 0, bottom: 0 };
        assert!(rect_covers_monitor(
            RECT { left: -2560, top: -1440, right: 0, bottom: 0 },
            above_left
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn mk_tb(
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        tray_left: i32,
        work_bottom: i32,
        scale_factor: f32,
        is_secondary: bool,
        centered: bool,
    ) -> TaskbarGeometry {
        TaskbarGeometry {
            tray_hwnd: HWND::default(),
            is_secondary,
            centered,
            taskbar_left: left,
            taskbar_top: top,
            taskbar_right: right,
            taskbar_bottom: bottom,
            tray_left,
            work_left: left,
            work_top: 0,
            work_right: right,
            work_bottom,
            scale_factor,
        }
    }

    #[test]
    fn flyout_height_clamps_to_work_area_on_1080p_150_dpi_laptop() {
        // 1920x1080 at 150% DPI => 1280x720 logical, taskbar 60px (40pt), work area 680pt tall
        let tb = mk_tb(0, 1020, 1920, 1080, 1620, 1020, 1.5, false, true);
        let (x, y, w, h, grows_up) = compute_taskbar_rect_pure(tb, true, 138, 456, 800, 0, true);
        assert!(grows_up);
        assert_eq!(w, 456.0);
        // 680 - 16 = 664 pt max height so flyout never clips off the top or behind taskbar!
        assert!((h - 664.0).abs() < 0.5, "expected clamped height 664, got {h}");
        assert!(y >= 8.0, "flyout y must stay on screen, got {y}");
        assert!(x >= 8.0 && x + w <= 1280.0 - 8.0, "flyout x out of bounds: {x}");
    }

    #[test]
    fn detect_active_monitors_runs_safely_without_panicking() {
        let mons = detect_active_monitors();
        // Should return a clean list (possibly 0 only in truly headless CI, >=1 on desktop)
        for m in &mons {
            assert!(!m.is_empty());
        }
    }

    #[test]
    fn collapsed_strip_rect_clamps_offsets_and_centers_vertically() {
        let tb = mk_tb(0, 1020, 1920, 1080, 1620, 1020, 1.5, false, false);
        let (x0, y0, w0, h0, grows_up) = compute_taskbar_rect_pure(tb, false, 248, 456, 800, 0, false);
        assert!(grows_up);
        assert_eq!(w0, 248.0);
        assert_eq!(h0, 36.0);
        assert!((y0 - 682.0).abs() < 0.5, "expected centered y=682, got {y0}");
        assert!((x0 - (1080.0 - 8.0 - 248.0)).abs() < 1.0);

        // Extreme negative offset must stay >= taskbar_left + 8 pt (never off-screen).
        let (x_min, _, _, _, _) = compute_taskbar_rect_pure(tb, false, 248, 456, 800, -5000, false);
        assert!(x_min >= 8.0 - 0.5, "x_min={x_min}");

        // Extreme positive offset must NEVER overlap TrayNotifyWnd (right edge <= tray_left - 8 pt).
        let (x_max, _, w_max, _, _) = compute_taskbar_rect_pure(tb, false, 248, 456, 800, 5000, false);
        assert!(x_max + w_max <= 1080.0 - 8.0 + 1.0, "right={}", x_max + w_max);
    }

    #[test]
    fn flyout_stays_within_negative_coordinate_secondary_monitor_work_area() {
        // Secondary monitor to the left of primary (x = -1920..0, y = 0..1080, 100% DPI).
        let tb = mk_tb(-1920, 1032, 0, 1080, -136, 1032, 1.0, true, true);
        let (x, y, w, h, grows_up) = compute_taskbar_rect_pure(tb, true, 138, 456, 800, 0, true);
        assert!(grows_up);
        assert_eq!(w, 456.0);
        assert_eq!(h, 800.0);
        assert!(x >= -1912.0 && x + w <= -8.0, "x={x}, right={}", x + w);
        assert!(y >= 8.0 && y + h <= 1032.0, "y={y}, bottom={}", y + h);
    }

    #[test]
    fn mixed_dpi_outer_position_maps_to_exact_target_physical_pixels() {
        // Window currently on 150% primary monitor moving to 100% secondary monitor at x=3500, y=1038.
        let (wx, wy) = target_pos_for_winit_outer_position(3500.0, 1038.0, 1.0, 1.5);
        // egui-winit multiplies by current pixels_per_point (1.5) to get physical position:
        assert!((wx * 1.5 - 3500.0).abs() < 0.01);
        assert!((wy * 1.5 - 1038.0).abs() < 0.01);

        // Moving back from 100% secondary to 150% primary (logical x=800 at 150% => physical 1200):
        let (wx2, wy2) = target_pos_for_winit_outer_position(800.0, 680.0, 1.5, 1.0);
        assert!((wx2 * 1.0 - 1200.0).abs() < 0.01);
        assert!((wy2 * 1.0 - 1020.0).abs() < 0.01);
    }

    #[test]
    fn horizon_and_pulse_dynamic_sizing_clamps_both_width_and_height_within_work_area() {
        let (hw, hh) = crate::theme::expanded_window_size("horizon");
        assert_eq!((hw, hh), (804, 316));
        let (hdw, hdh) = crate::theme::expanded_window_size_for_state("horizon", false, 0);
        assert_eq!((hdw, hdh), (804, 520));
        let (pw, ph) = crate::theme::expanded_window_size("pulse");
        assert_eq!((pw, ph), (596, 536));

        // 1. Ultrawide 3440x1440 @ 100% DPI -> full 804x316 & 804x520 Horizon fit unclipped.
        let uw = mk_tb(0, 1392, 3440, 1440, 3220, 1392, 1.0, false, true);
        let (x, y, w, h, _) = compute_taskbar_rect_pure(uw, true, 298, hw, hh, 0, true);
        assert_eq!((w, h), (804.0, 316.0));
        assert!(x >= 8.0 && x + w <= 3440.0 - 8.0);
        assert!(y >= 8.0 && y + h <= 1392.0 - 8.0);
        let (_, _, dw, dh, _) = compute_taskbar_rect_pure(uw, true, 298, hdw, hdh, 0, true);
        assert_eq!((dw, dh), (804.0, 520.0));

        // 2. Small / high-DPI laptop: 1024x768 @ 150% DPI => 682.67 x 512 logical, work height 472 pt.
        // Both Horizon width (804) AND drill-down height (520) MUST clamp cleanly to work - 16!
        let small = mk_tb(0, 708, 1024, 768, 840, 708, 1.5, false, true);
        let work_w_pts = 1024.0 / 1.5;
        let work_h_pts = 708.0 / 1.5;
        let (sx, sy, sw, sh, _) = compute_taskbar_rect_pure(small, true, 298, hdw, hdh, 0, true);
        assert!(
            (sw - (work_w_pts - 16.0)).abs() < 0.5,
            "expected clamped width {}, got {sw}",
            work_w_pts - 16.0
        );
        assert!(
            (sh - (work_h_pts - 16.0)).abs() < 0.5,
            "expected clamped height {}, got {sh}",
            work_h_pts - 16.0
        );
        assert!(sx >= 7.9 && sx + sw <= work_w_pts - 7.9, "sx={sx}, right={}", sx + sw);
        assert!(sy >= 7.9 && sy + sh <= work_h_pts - 7.9, "sy={sy}, bottom={}", sy + sh);

        // 3. Desktop corner placements ("tr", "tc", "br") also clamp both axes cleanly.
        let small_work = RECT {
            left: 0,
            top: 0,
            right: 1024,
            bottom: 708,
        };
        for placement in ["tr", "tc", "br"] {
            let (dx, dy, dw, dh, _) =
                compute_desktop_rect_pure(small_work, 1.5, placement, true, 298, 48, hdw, hdh);
            assert!(dw <= work_w_pts - 16.0 + 0.01, "placement={placement} dw={dw}");
            assert!(dh <= work_h_pts - 16.0 + 0.01, "placement={placement} dh={dh}");
            assert!(dx >= 7.9 && dx + dw <= work_w_pts - 7.9, "placement={placement} dx={dx}");
            assert!(dy >= 7.9 && dy + dh <= work_h_pts - 7.9, "placement={placement} dy={dy}");
        }
    }

    #[test]
    fn horizon_pulse_and_all_skins_fit_within_1080p_150_dpi_logical_1280x720_work_area() {
        // 1920x1080 @ 150% DPI => 1280x720 logical screen, 60px (40pt) taskbar, 1280x680 logical work area.
        let laptop_tb = mk_tb(0, 1020, 1920, 1080, 1620, 1020, 1.5, false, true);
        let laptop_work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1020,
        };

        // Horizon (804x316 overview & 804x520 drill-down) & Pulse (596x536) MUST fit unclipped!
        let (hw, hh) = crate::theme::expanded_window_size("horizon");
        let (hdw, hdh) = crate::theme::expanded_window_size_for_state("horizon", false, 0);
        let all_mods = crate::theme::StripModules {
            sparkline: true,
            cost: true,
            cpu_ram: true,
            gpu: true,
            disk: true,
            net: true,
        };
        let strip_hw = crate::theme::strip_window_width("horizon", false, all_mods);
        for (ew, eh) in [(hw, hh), (hdw, hdh), (596, 536)] {
            let (cx, cy, w, h, grows_up) =
                compute_taskbar_rect_pure(laptop_tb, true, strip_hw, ew, eh, 0, true);
            assert!(grows_up);
            assert_eq!((w, h), (ew as f32, eh as f32));
            assert!(cx >= 8.0 && cx + w <= 1280.0 - 8.0, "{ew}x{eh} x={cx}, right={}", cx + w);
            assert!(cy >= 8.0 && cy + h <= 680.0 - 8.0, "{ew}x{eh} y={cy}, bottom={}", cy + h);

            for placement in ["tr", "tc", "br"] {
                let (dx, dy, dw, dh, _) =
                    compute_desktop_rect_pure(laptop_work, 1.5, placement, true, strip_hw, 48, ew, eh);
                assert_eq!((dw, dh), (ew as f32, eh as f32), "placement={placement}");
                assert!(dx >= 8.0 && dx + dw <= 1280.0 - 8.0, "placement={placement} dx={dx}");
                assert!(dy >= 8.0 && dy + dh <= 680.0 - 8.0, "placement={placement} dy={dy}");
            }
        }

        // All 5 skins (both expanded flyout and collapsed strip) stay strictly inside 1280x720 bounds.
        for &skin_id in crate::theme::THEMES {
            let (ew, eh) = crate::theme::expanded_window_size(skin_id);
            let sw = crate::theme::strip_window_width(skin_id, true, all_mods);
            let (sx, sy, s_w, s_h, _) =
                compute_taskbar_rect_pure(laptop_tb, false, sw, ew, eh, 0, true);
            assert_eq!(s_w, sw as f32);
            assert!((36.0..=48.0).contains(&s_h));
            assert!(sx >= 0.0 && sx + s_w <= 1280.0, "strip '{skin_id}' x={sx} w={s_w}");
            assert!(sy >= 680.0 && sy + s_h <= 720.0, "strip '{skin_id}' y={sy} h={s_h}");

            let (ex, ey, e_w, e_h, _) =
                compute_taskbar_rect_pure(laptop_tb, true, sw, ew, eh, 0, true);
            assert!(e_w <= 1280.0 - 16.0, "expanded '{skin_id}' width overflow: {e_w}");
            assert!(e_h <= 680.0 - 16.0, "expanded '{skin_id}' height overflow: {e_h}");
            assert!(ex >= 8.0 && ex + e_w <= 1280.0 - 8.0, "expanded '{skin_id}' x={ex}");
            assert!(ey >= 8.0 && ey + e_h <= 680.0 - 8.0, "expanded '{skin_id}' y={ey}");
        }
    }

    #[test]
    fn compute_strip_child_x_handles_centered_left_aligned_secondary_and_stale_offsets() {
        // 1. Centered 3440x1440 @ 100% -> plenty of room in right zone beside tray.
        let x_uw = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 3440,
            tray_rel_left_px: 3220,
            strip_w_px: 540,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        assert_eq!(x_uw, 3220 - 8 - 540);
        assert!(x_uw >= 3440 / 2 + 300, "must stay clear of centered icon band");

        // 2. Centered 1920x1080 @ 100% with 450px strip: right zone (424px) too tight,
        //    left zone (492px) fits -> docks cleanly left-of-center!
        let x_1080_left_fallback = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 450,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        assert!(x_1080_left_fallback >= 160, "must clear Win11 Widgets button");
        assert!(x_1080_left_fallback + 450 <= 1920 / 2 - 300, "must clear centered icons");

        // 3. Centered 1920x1080 @ 150% (narrow logical laptop) -> clamps beside tray without overlap.
        let x_1080_150 = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1590,
            strip_w_px: 720,
            scale_factor: 1.5,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        assert!(x_1080_150 >= 12);
        assert!(x_1080_150 + 720 <= 1590 - 12, "must never overlap TrayNotifyWnd");

        // 4. Left-aligned 1080p @ 100% -> docks right beside tray, >= 48px from Start.
        let x_left_aligned = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 540,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: false,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        assert_eq!(x_left_aligned, 1700 - 8 - 540);

        // 5. Secondary monitor with negative screen coordinates (relative width 1920, 136px clock).
        let x_sec = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1920 - 136,
            strip_w_px: 540,
            scale_factor: 1.0,
            is_secondary: true,
            taskbar_centered: true,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        assert!(x_sec >= 8 && x_sec + 540 <= 1920 - 136 - 8);

        // 6. Stale `-1728` ultrawide offset on 1920px display clamps cleanly on-screen without
        //    mutating the caller's persisted offset value!
        let persisted_offset = -1728;
        let x_stale = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 540,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: false,
            manual_offset_dip: persisted_offset,
        });
        assert_eq!(x_stale, 8);
        assert_eq!(persisted_offset, -1728);

        // 7. Positive manual offset MUST NOT overlap TrayNotifyWnd / system clock.
        let x_pos = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 540,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: false,
            manual_offset_dip: 500,
        });
        assert_eq!(x_pos, 1700 - 8 - 540);

        // 8. Flyout anchors centered above a manually dragged ultrawide strip (`-1728`), not far right!
        let uw = mk_tb(0, 1392, 3440, 1440, 3220, 1392, 1.0, false, true);
        let (fx, _, fw, _, _) = compute_taskbar_rect_pure(uw, true, 540, 456, 700, -1728, false);
        let expected_strip_center = (3220 - 8 - 1728 - 540) as f32 + 270.0; // 1214.0
        assert!(
            ((fx + fw * 0.5) - expected_strip_center).abs() < 2.0,
            "flyout center {} should track dragged strip center {}",
            fx + fw * 0.5,
            expected_strip_center
        );
    }

    #[test]
    fn taskbar_geometry_guards_reject_degenerate_boot_rects() {
        // Degenerate taskbar rects during Explorer boot
        assert!(!is_valid_taskbar_rect(0, 0, 0, 0));
        assert!(!is_valid_taskbar_rect(0, 1032, 199, 1080)); // width < 200
        assert!(!is_valid_taskbar_rect(0, 1057, 1920, 1080)); // height < 24
        assert!(is_valid_taskbar_rect(0, 1032, 1920, 1080));
        assert!(is_valid_taskbar_rect(-1920, 1032, 0, 1080));

        // Degenerate TrayNotifyWnd rects during Explorer boot
        let tb = RECT {
            left: 0,
            top: 1032,
            right: 1920,
            bottom: 1080,
        };
        assert!(!is_valid_tray_notify_rect(RECT { left: 0, top: 0, right: 0, bottom: 0 }, tb));
        assert!(!is_valid_tray_notify_rect(RECT { left: 1895, top: 1032, right: 1920, bottom: 1080 }, tb)); // < 32px
        assert!(!is_valid_tray_notify_rect(RECT { left: 1900, top: 1032, right: 2000, bottom: 1080 }, tb)); // outside tb
        assert!(is_valid_tray_notify_rect(RECT { left: 1700, top: 1032, right: 1920, bottom: 1080 }, tb));
    }

    #[test]
    fn nudge_base_offset_seeds_from_displayed_auto_pos_without_jumping_to_zero() {
        // Centered 1920x1080 @ 100% with 450px strip: right zone (424px) too tight, so auto-pos
        // docks left-of-center (`child_x = 194`, far left of tray `1700`).
        let tb = mk_tb(0, 1032, 1920, 1080, 1700, 1032, 1.0, false, true);
        let seeded = seed_nudge_base_offset_pure(tb, 450, true, 0);
        assert!(
            seeded < -500,
            "left-of-center auto-pos must seed from displayed position, got {seeded}"
        );
        // Round-trip: using `seeded` as manual offset places the strip at the exact same pixel!
        let auto_x = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 450,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: true,
            manual_offset_dip: 0,
        });
        let manual_x = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: 1920,
            tray_rel_left_px: 1700,
            strip_w_px: 450,
            scale_factor: 1.0,
            is_secondary: false,
            taskbar_centered: true,
            auto_pos: false,
            manual_offset_dip: seeded,
        });
        assert_eq!(manual_x, auto_x);

        // When auto_pos is already false, saved manual offset is preserved verbatim.
        assert_eq!(seed_nudge_base_offset_pure(tb, 450, false, -320), -320);

        // P1-5 / P2-5: set_window_cloaked returns false cleanly on null HWND.
        assert!(!set_window_cloaked(HWND::default(), true));
    }
}
