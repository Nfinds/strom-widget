//! Dedicated Win32 `WS_CHILD | WS_EX_LAYERED` taskbar strip host running on its own thread
//! (`"taskbar-strip"`).
//!
//! Architecture (strictly documented Microsoft Win32 APIs, clean-room MIT):
//! - Permanent hidden top-level (`WS_POPUP`, NOT `HWND_MESSAGE`) `watcher_hwnd` receives
//!   `HWND_BROADCAST` messages (`TaskbarCreated`, `WM_SETTINGCHANGE`, `WM_DISPLAYCHANGE`),
//!   allows them through UIPI (`ChangeWindowMessageFilterEx`), and owns `TIMER_WATCH_ID` so
//!   Explorer crashes/restarts can never kill the watchdog or deadlock `GetMessageW`.
//! - Child window inside `Shell_TrayWnd` or `Shell_SecondaryTrayWnd` so Windows Explorer manages
//!   taskbar Z-order, fullscreen covering, and auto-hide natively with zero OpenGL wakeups.
//! - Calls `AttachThreadInput(our_tid, shell_tid, FALSE)` immediately after creation so Explorer
//!   and our thread never share an input queue (prevents UIPI freezes).
//! - Renders through `StripRenderer` (Software Direct2D + DirectWrite Grayscale + premultiplied
//!   BGRA) and commits via `UpdateLayeredWindow(..., ULW_ALPHA)`, rolling back `prev_frame` on any
//!   ULW failure so the strip can never freeze invisible.
//! - Instant hover cards (`<= 90 ms` initial open via 75 ms timer + 6-slot warm `hover_cache`,
//!   `0 ms` pill-to-pill switch, shared D2D/DWrite factories, STA COM for `SHGetFileInfoW`).

use crate::app_icons::ComStaGuard;
use crate::hover_layout::{
    hit_test_hover, HoverHitTarget, HoverKind, HoverLayoutRects, HoverSnapshot, HOVER_CACHE_SLOTS,
};
use crate::hover_render::HoverRenderer;
use crate::i18n::t;
use crate::strip_layout::{hit_test_pill, LayoutPill, StripSnapshot};
use crate::strip_render::{RenderOutcome, StripRenderer};
use crate::taskbar::{
    compute_strip_child_x_pure, eq_utf16_ascii, offset_dip_from_child_x_pure,
    query_taskbar_geometry, resolve_tray_hwnd, set_window_cloaked, StripPlacementInput,
};
use crate::{ActiveTab, ProcSort};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClassNameW, GetCursorPos, GetParent,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow,
    IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenuEx, TranslateMessage, UpdateLayeredWindow,
    CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GW_HWNDPREV, HCURSOR, HWND_TOP,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, MSGFLT_ALLOW, SET_WINDOW_POS_FLAGS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCREATE,
    WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW,
    WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub const STRIP_CLASS_NAME: PCWSTR = w!("StromWidgetTaskbarStrip");
pub const HOVER_CLASS_NAME: PCWSTR = w!("StromWidgetHoverCard");
pub const WATCHER_CLASS_NAME: PCWSTR = w!("StromWidgetTaskbarWatcher");

const WM_APP_SYNC: u32 = WM_APP + 101;
const WM_APP_CONFIG: u32 = WM_APP + 102;
const WM_APP_SHUTDOWN: u32 = WM_APP + 103;
const WM_APP_HOVER_SYNC: u32 = WM_APP + 104;
const WM_APP_REATTACH: u32 = WM_APP + 105;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_CANCELMODE: u32 = 0x001F;
const WM_CAPTURECHANGED: u32 = 0x0215;

const TIMER_WATCH_ID: usize = 1;
const TIMER_WATCH_BOOT_MS: u32 = 500;
const TIMER_WATCH_STEADY_MS: u32 = 2000;
const BOOT_SETTLE_DURATION: Duration = Duration::from_secs(15);

const TIMER_HOVER_OPEN: usize = 2;
pub(crate) const TIMER_HOVER_OPEN_MS: u32 = 75;
const TIMER_HOVER_CLOSE: usize = 3;
pub(crate) const TIMER_HOVER_CLOSE_MS: u32 = 200;
const TIMER_HOVER_TRIM: usize = 4;
const TIMER_HOVER_TRIM_MS: u32 = 10_000;
const DRAG_THRESHOLD_PX: i32 = 5;

const REATTACH_BACKOFF_MS: [u64; 4] = [250, 500, 1000, 2000];
const RAPID_REATTACH_WINDOW_MS: u64 = 2_000;
const TASKBAR_CREATED_SETTLE_MS: u64 = 350;

// Context menu command IDs
const CMD_OPEN: u32 = 1001;
const CMD_PRESET_ALL: u32 = 1002;
const CMD_PRESET_COMPACT: u32 = 1003;
const CMD_PRESET_MINIMAL: u32 = 1004;
const CMD_AUTO_POS: u32 = 1008;
const CMD_SETTINGS: u32 = 1005;
const CMD_GOODNIGHT: u32 = 1006;
const CMD_QUIT: u32 = 1007;

#[derive(Debug, Clone)]
pub enum StripCommand {
    OpenOrToggleTab(ActiveTab),
    OpenTabWithSort(ActiveTab, Option<ProcSort>),
    RequestEnableAdminMode,
    OffsetChanged(i32),
    ResetAutoPos,
    ApplyPreset(&'static str),
    TriggerGoodNight,
    Quit,
}

#[derive(Debug, Clone)]
pub struct StripHostConfig {
    pub visible: bool,
    pub secondary: bool,
    pub offset_x: i32,
    pub auto_pos: bool,
    pub theme_mode: String, // "auto" | "dark" | "light"
    pub preset_active: Option<&'static str>,
}

impl Default for StripHostConfig {
    fn default() -> Self {
        Self {
            visible: true,
            secondary: false,
            offset_x: 0,
            auto_pos: true,
            theme_mode: "auto".to_string(),
            preset_active: Some("all"),
        }
    }
}

struct StripShared {
    snapshot: StripSnapshot,
    hover_cache: [Option<HoverSnapshot>; HOVER_CACHE_SLOTS],
    hover_wake_cb: Option<Arc<dyn Fn() + Send + Sync>>,
    config: StripHostConfig,
    commands: VecDeque<StripCommand>,
}

/// Thread-safe handle held by `StromWidgetApp` and the background sampler thread.
#[derive(Clone)]
pub struct TaskbarStripHandle {
    shared: Arc<Mutex<StripShared>>,
    watcher_hwnd: Arc<AtomicIsize>,
    strip_hwnd: Arc<AtomicIsize>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    hover_kind: Arc<AtomicU8>,
    displayed_offset_dip: Arc<AtomicI32>,
    failed: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: egui::Context,
}

impl TaskbarStripHandle {
    pub fn spawn(initial_cfg: StripHostConfig, egui_ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(StripShared {
            snapshot: StripSnapshot::default(),
            hover_cache: std::array::from_fn(|_| None),
            hover_wake_cb: None,
            config: initial_cfg,
            commands: VecDeque::new(),
        }));
        let watcher_hwnd = Arc::new(AtomicIsize::new(0));
        let strip_hwnd = Arc::new(AtomicIsize::new(0));
        let flyout_hwnd = Arc::new(AtomicIsize::new(0));
        let flyout_open = Arc::new(AtomicBool::new(false));
        let hover_kind = Arc::new(AtomicU8::new(0));
        let displayed_offset_dip = Arc::new(AtomicI32::new(i32::MIN));
        let failed = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));

        let shared_bg = Arc::clone(&shared);
        let watcher_bg = Arc::clone(&watcher_hwnd);
        let strip_bg = Arc::clone(&strip_hwnd);
        let flyout_bg = Arc::clone(&flyout_hwnd);
        let flyout_open_bg = Arc::clone(&flyout_open);
        let hover_kind_bg = Arc::clone(&hover_kind);
        let displayed_ofs_bg = Arc::clone(&displayed_offset_dip);
        let failed_bg = Arc::clone(&failed);
        let shutdown_bg = Arc::clone(&shutdown);
        let ctx_bg = egui_ctx.clone();

        let _ = std::thread::Builder::new()
            .name("taskbar-strip".into())
            .spawn(move || {
                run_strip_thread(
                    shared_bg,
                    watcher_bg,
                    strip_bg,
                    flyout_bg,
                    flyout_open_bg,
                    hover_kind_bg,
                    displayed_ofs_bg,
                    failed_bg,
                    shutdown_bg,
                    ctx_bg,
                );
            });

        Self {
            shared,
            watcher_hwnd,
            strip_hwnd,
            flyout_hwnd,
            flyout_open,
            hover_kind,
            displayed_offset_dip,
            failed,
            shutdown,
            egui_ctx,
        }
    }

    /// Returns `true` if the native strip thread exited fatally (e.g., D2D/watcher init failure),
    /// signaling `StromWidgetApp` to fall back cleanly to the compact egui window (`P1-4`).
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// Returns the currently rendered horizontal offset (DIP relative to tray), if known (`P2-8`).
    pub fn current_displayed_offset_dip(&self) -> Option<i32> {
        let v = self.displayed_offset_dip.load(Ordering::Acquire);
        (v != i32::MIN).then_some(v)
    }

    #[cfg(test)]
    pub(crate) fn new_for_test_with_failed(failed_init: bool, egui_ctx: egui::Context) -> Self {
        Self {
            shared: Arc::new(Mutex::new(StripShared {
                snapshot: StripSnapshot::default(),
                hover_cache: std::array::from_fn(|_| None),
                hover_wake_cb: None,
                config: StripHostConfig::default(),
                commands: VecDeque::new(),
            })),
            watcher_hwnd: Arc::new(AtomicIsize::new(0)),
            strip_hwnd: Arc::new(AtomicIsize::new(0)),
            flyout_hwnd: Arc::new(AtomicIsize::new(0)),
            flyout_open: Arc::new(AtomicBool::new(false)),
            hover_kind: Arc::new(AtomicU8::new(0)),
            displayed_offset_dip: Arc::new(AtomicI32::new(i32::MIN)),
            failed: Arc::new(AtomicBool::new(failed_init)),
            shutdown: Arc::new(AtomicBool::new(false)),
            egui_ctx,
        }
    }

    fn post_to_thread(&self, msg: u32) {
        // Prefer the permanent top-level watcher_hwnd so messages never drop during Explorer restart.
        let raw = self.watcher_hwnd.load(Ordering::Acquire);
        let target = if raw != 0 {
            raw
        } else {
            self.strip_hwnd.load(Ordering::Acquire)
        };
        if target != 0 {
            unsafe {
                let _ = PostMessageW(HWND(target as *mut _), msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn set_hover_wake_cb(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        g.hover_wake_cb = Some(cb);
    }

    pub fn active_hover_kind(&self) -> u8 {
        self.hover_kind.load(Ordering::Acquire)
    }

    /// Updates all warm per-kind hover snapshots in one lock (zero Win32 message unless a card is open).
    pub fn update_hover_cache(
        &self,
        cache_updates: [Option<HoverSnapshot>; HOVER_CACHE_SLOTS],
        notify_active: bool,
    ) {
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            for (slot, maybe_snap) in g.hover_cache.iter_mut().zip(cache_updates) {
                if let Some(snap) = maybe_snap {
                    *slot = Some(snap);
                }
            }
        }
        if notify_active && self.hover_kind.load(Ordering::Acquire) != 0 {
            self.post_to_thread(WM_APP_HOVER_SYNC);
        }
    }

    pub fn push_hover_snapshot(&self, snap: HoverSnapshot) {
        let idx = snap.kind.cache_idx();
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if idx < g.hover_cache.len() {
                g.hover_cache[idx] = Some(snap);
            }
        }
        self.post_to_thread(WM_APP_HOVER_SYNC);
    }

    pub fn set_flyout_hwnd(&self, hwnd_raw: isize) {
        self.flyout_hwnd.store(hwnd_raw, Ordering::Release);
    }

    pub fn set_flyout_open(&self, open: bool) {
        self.flyout_open.store(open, Ordering::Release);
    }

    pub fn push_snapshot(&self, snap: StripSnapshot) {
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.snapshot = snap;
        }
        self.post_to_thread(WM_APP_SYNC);
    }

    pub fn update_config(&self, cfg: StripHostConfig) {
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.config = cfg;
        }
        self.post_to_thread(WM_APP_CONFIG);
    }

    pub fn drain_commands(&self) -> Vec<StripCommand> {
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        g.commands.drain(..).collect()
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        self.post_to_thread(WM_APP_SHUTDOWN);
        let _ = &self.egui_ctx;
    }
}

/// Reads Windows 11 taskbar theme preference (`SystemUsesLightTheme`).
/// Returns `true` for light taskbar, `false` for dark taskbar (default on error).
pub fn read_windows_taskbar_is_light() -> bool {
    let mut val: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut val as *mut u32).cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_SUCCESS {
        val != 0
    } else {
        false
    }
}

fn resolve_is_light(mode: &str, win_light: bool) -> bool {
    match mode {
        "light" => true,
        "dark" => false,
        _ => win_light,
    }
}

/// Pure decision for whether `WM_NCDESTROY` on a strip child HWND must trigger self-healing.
/// Only an *unexpected* external destruction of the *currently active* strip (e.g. Explorer crash)
/// may re-arm `need_reattach`; our own controlled reattach teardown MUST NOT re-trigger it.
pub(crate) fn should_reattach_on_ncdestroy(
    was_active_strip: bool,
    reattaching: bool,
    pending_shutdown: bool,
    shutdown: bool,
) -> bool {
    was_active_strip && !reattaching && !pending_shutdown && !shutdown
}

/// Computes a safety cooldown `(sleep_ms, next_rapid_count)` when reattaches happen back-to-back
/// within `RAPID_REATTACH_WINDOW_MS`, preventing any high-frequency recreate/flicker spin loop.
pub(crate) fn compute_reattach_cooldown_ms(
    since_last_attach_ms: Option<u64>,
    rapid_count: usize,
    is_config_change: bool,
) -> (u64, usize) {
    if is_config_change {
        return (0, 0);
    }
    match since_last_attach_ms {
        Some(elapsed_ms) if elapsed_ms < RAPID_REATTACH_WINDOW_MS => {
            let idx = rapid_count.min(REATTACH_BACKOFF_MS.len() - 1);
            (REATTACH_BACKOFF_MS[idx], rapid_count.saturating_add(1))
        }
        _ => (0, 0),
    }
}

/// Pure, unit-testable hover transition decision used by both `strip_wnd_proc` and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HoverTransition {
    NoChange,
    ArmOpenTimer(usize, u32),
    SwitchImmediately(usize),
    ScheduleClose(u32),
    CancelPendingOpen,
}

pub(crate) fn evaluate_pill_hover_transition(
    prev_hover_idx: Option<usize>,
    next_hover_idx: Option<usize>,
    hover_card_visible: bool,
    flyout_open: bool,
) -> HoverTransition {
    if next_hover_idx == prev_hover_idx {
        return HoverTransition::NoChange;
    }
    match next_hover_idx {
        Some(idx) => {
            if hover_card_visible && !flyout_open {
                HoverTransition::SwitchImmediately(idx)
            } else if !flyout_open {
                HoverTransition::ArmOpenTimer(idx, TIMER_HOVER_OPEN_MS)
            } else {
                HoverTransition::CancelPendingOpen
            }
        }
        None => {
            if hover_card_visible {
                HoverTransition::ScheduleClose(TIMER_HOVER_CLOSE_MS)
            } else {
                HoverTransition::CancelPendingOpen
            }
        }
    }
}

struct StripWinState {
    shared: Arc<Mutex<StripShared>>,
    strip_hwnd_out: Arc<AtomicIsize>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    hover_kind_out: Arc<AtomicU8>,
    displayed_offset_out: Arc<AtomicI32>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: egui::Context,
    hinst: HINSTANCE,
    renderer: StripRenderer,
    hover_renderer: Option<HoverRenderer>,
    self_cell_ptr: *const RefCell<StripWinState>,
    watcher_hwnd: HWND,
    hwnd: HWND,
    hover_hwnd: HWND,
    parent_hwnd: HWND,
    hcur_arrow: HCURSOR,
    hcur_hand: HCURSOR,
    secondary: bool,
    visible: bool,
    win_light: bool,
    msg_taskbar_created: u32,
    pills: Vec<LayoutPill>,
    w_px: i32,
    h_px: i32,
    tb_h_dip: f32,
    scale_factor: f32,
    last_tb_sig: (i32, i32, i32, i32, i32, i32, bool),
    last_child_pos: (i32, i32),
    last_hover_rect: (i32, i32, i32, i32),
    hover_idx: Option<usize>,
    pending_hover_idx: Option<usize>,
    active_hover_kind: Option<HoverKind>,
    active_hover_pill_idx: Option<usize>,
    hover_card_visible: bool,
    hover_tracking_leave: bool,
    hover_hit_target: HoverHitTarget,
    last_hover_layout: Option<HoverLayoutRects>,
    last_hover_snap: Option<HoverSnapshot>,
    tracking_leave: bool,
    pressing: bool,
    dragging: bool,
    drag_start_x: i32,
    drag_start_offset: i32,
    need_reattach: bool,
    reattaching: bool,
    reattach_is_config_change: bool,
    reattach_delay_ms: u64,
    last_attach_ok: Option<Instant>,
    rapid_reattach_count: usize,
    backoff_idx: usize,
    boot_settle_until: Instant,
    watch_interval_ms: u32,
    invisible_strikes: u8,
    last_present_failed: bool,
    menu_open: bool,
    pending_shutdown: bool,
}

/// Pushes a command to the UI thread and wakes `eframe`/`winit` cleanly without ever flashing a
/// stale or compact framebuffer (`F-08`).
fn push_cmd_and_wake_ctx(
    shared: &Arc<Mutex<StripShared>>,
    flyout_hwnd: &Arc<AtomicIsize>,
    flyout_open: &Arc<AtomicBool>,
    egui_ctx: &egui::Context,
    cmd: StripCommand,
    want_show_flyout: bool,
) {
    if want_show_flyout {
        // Lift Windows Efficiency Mode FIRST so the UI thread wakes at full clock speed.
        crate::set_eco_qos(false);
    }
    let is_quit = matches!(cmd, StripCommand::Quit);
    {
        let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
        g.commands.push_back(cmd);
    }

    let fraw = flyout_hwnd.load(Ordering::Acquire);
    if fraw != 0 {
        let fhwnd = HWND(fraw as *mut _);
        unsafe {
            if is_quit {
                let _ = PostMessageW(fhwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            } else if want_show_flyout
                && !flyout_open.load(Ordering::Acquire)
                && !IsWindowVisible(fhwnd).as_bool()
            {
                // P1-5: Only call `SW_SHOWNOACTIVATE` for `want_show_flyout` commands AND only
                // when DWM cloaking succeeded (`DWMWA_CLOAK = 1`), so non-show commands never
                // touch window visibility and non-DWM environments never flash uncloaked!
                if set_window_cloaked(fhwnd, true) {
                    let _ = ShowWindow(fhwnd, SW_SHOWNOACTIVATE);
                }
            }
            let _ = PostMessageW(fhwnd, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
    egui_ctx.request_repaint();
}

/// Runs the modal Win32 context menu strictly without holding any `&mut StripWinState` reference
/// across `TrackPopupMenuEx`, eliminating Rust aliasing UB on re-entrant timer/sync messages.
unsafe fn run_context_menu_unborrowed(
    hwnd: HWND,
    shared: Arc<Mutex<StripShared>>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    egui_ctx: egui::Context,
) {
    let (preset_active, auto_pos) = {
        let g = shared.lock().unwrap_or_else(|e| e.into_inner());
        (g.config.preset_active, g.config.auto_pos)
    };
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let add_item = |id: u32, label: &str, checked: bool| {
        let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
        let flags = MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(wide.as_ptr()));
    };

    add_item(CMD_OPEN, t("Strom-Widget \u{00f6}ffnen", "Open Strom-Widget"), false);
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add_item(
        CMD_PRESET_ALL,
        t(
            "All-in-One (Power + CPU/RAM/GPU/Disk/Netz)",
            "All-in-One (Power + CPU/RAM/GPU/Disk/Net)",
        ),
        preset_active == Some("all"),
    );
    add_item(
        CMD_PRESET_COMPACT,
        t("Kompakt (ohne GPU/Disk)", "Compact (no GPU/Disk)"),
        preset_active == Some("compact"),
    );
    add_item(
        CMD_PRESET_MINIMAL,
        t("Minimal Power (nur Watt & ct/h)", "Minimal Power (W & cost)"),
        preset_active == Some("minimal"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add_item(
        CMD_AUTO_POS,
        t("Auto-Position", "Auto-Position"),
        auto_pos,
    );
    add_item(CMD_SETTINGS, t("Einstellungen", "Settings"), false);
    add_item(CMD_GOODNIGHT, t("Gute Nacht (Beleg)", "Good night (receipt)"), false);
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    add_item(CMD_QUIT, t("Beenden", "Quit"), false);

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let chosen = TrackPopupMenuEx(
        menu,
        (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN).0,
        pt.x,
        pt.y,
        hwnd,
        None,
    );
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);

    match chosen.0 as u32 {
        CMD_OPEN => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::OpenOrToggleTab(ActiveTab::Live),
            true,
        ),
        CMD_PRESET_ALL => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::ApplyPreset("all"),
            false,
        ),
        CMD_PRESET_COMPACT => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::ApplyPreset("compact"),
            false,
        ),
        CMD_PRESET_MINIMAL => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::ApplyPreset("minimal"),
            false,
        ),
        CMD_AUTO_POS => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::ResetAutoPos,
            false,
        ),
        CMD_SETTINGS => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::OpenOrToggleTab(ActiveTab::Settings),
            true,
        ),
        CMD_GOODNIGHT => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::TriggerGoodNight,
            true,
        ),
        CMD_QUIT => push_cmd_and_wake_ctx(
            &shared,
            &flyout_hwnd,
            &flyout_open,
            &egui_ctx,
            StripCommand::Quit,
            false,
        ),
        _ => {}
    }
}

/// Raises `hwnd` to `HWND_TOP` if Explorer's Win11 XAML taskbar surface (`DesktopWindowContentBridge`
/// or `InputSiteWindowClass`) sits above it in sibling Z-order. Zero heap allocations.
unsafe fn ensure_above_xaml_bridge(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let mut cur = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut buf = [0u16; 96];
    let mut steps = 0;
    while !cur.0.is_null() && steps < 32 {
        let len = (GetClassNameW(cur, &mut buf).max(0) as usize).min(buf.len());
        if len > 0 {
            let slice = &buf[..len];
            if eq_utf16_ascii(slice, "Windows.UI.Composition.DesktopWindowContentBridge")
                || eq_utf16_ascii(slice, "InputSiteWindowClass")
            {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                return;
            }
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        steps += 1;
    }
}

impl StripWinState {
    fn push_cmd_and_wake(&self, cmd: StripCommand, show_flyout: bool) {
        push_cmd_and_wake_ctx(
            &self.shared,
            &self.flyout_hwnd,
            &self.flyout_open,
            &self.egui_ctx,
            cmd,
            show_flyout,
        );
    }

    fn fire_hover_wake(&self) {
        let cb = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.hover_wake_cb.clone()
        };
        if let Some(cb) = cb {
            cb();
        }
    }

    fn set_watch_timer_interval(&mut self, interval_ms: u32) {
        if self.watch_interval_ms == interval_ms || self.watcher_hwnd.0.is_null() {
            return;
        }
        self.watch_interval_ms = interval_ms;
        unsafe {
            let _ = SetTimer(self.watcher_hwnd, TIMER_WATCH_ID, interval_ms, None);
        }
    }

    /// 6-point self-healing health invariant run on `TIMER_WATCH_ID` and `WM_DISPLAYCHANGE`.
    fn verify_strip_health(&mut self) {
        if self.menu_open || self.pending_shutdown {
            return;
        }

        // Transition watch timer from 500 ms boot-settle to 2000 ms steady-state after 15 s.
        if self.watch_interval_ms == TIMER_WATCH_BOOT_MS && Instant::now() >= self.boot_settle_until {
            self.set_watch_timer_interval(TIMER_WATCH_STEADY_MS);
        }

        let cfg_visible = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.config.visible
        };

        unsafe {
            // 1. Strip child HWND must exist.
            if self.hwnd.0.is_null() || !IsWindow(self.hwnd).as_bool() {
                self.hide_hover_card(true);
                self.need_reattach = true;
                return;
            }
            // 2. Parent taskbar HWND must exist.
            if self.parent_hwnd.0.is_null() || !IsWindow(self.parent_hwnd).as_bool() {
                self.hide_hover_card(true);
                self.need_reattach = true;
                return;
            }
            // 3. Expected taskbar HWND must match (auto-upgrades from Shell_TrayWnd fallback
            //    to Shell_SecondaryTrayWnd as soon as the secondary taskbar appears after boot!).
            let expected = resolve_tray_hwnd(self.secondary);
            if expected.0.is_null() || expected != self.parent_hwnd {
                self.hide_hover_card(true);
                self.need_reattach = true;
                return;
            }
            // 4. Child must still be parented to our expected taskbar HWND.
            let cur_parent = GetParent(self.hwnd).unwrap_or_default();
            if cur_parent != self.parent_hwnd {
                self.hide_hover_card(true);
                self.need_reattach = true;
                return;
            }
            // 5. Visibility invariant with 1 inline recovery attempt and 2-strike reattach.
            if cfg_visible && !IsWindowVisible(self.hwnd).as_bool() {
                self.invisible_strikes = self.invisible_strikes.saturating_add(1);
                if self.invisible_strikes >= 2 {
                    self.invisible_strikes = 0;
                    self.hide_hover_card(true);
                    self.need_reattach = true;
                    return;
                }
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                ensure_above_xaml_bridge(self.hwnd);
                self.visible = false;
                self.render_and_present(true);
                return;
            } else if cfg_visible {
                self.invisible_strikes = 0;
            }
        }

        // Theme change check + retry any previously failed UpdateLayeredWindow commit.
        let next_light = read_windows_taskbar_is_light();
        if next_light != self.win_light {
            self.win_light = next_light;
            self.render_and_present(true);
            if self.hover_card_visible {
                self.render_and_present_hover();
            }
        } else if self.last_present_failed {
            self.render_and_present(true);
        } else {
            self.render_and_present(false);
        }

        // 6. Keep strip above Win11 XAML bridge.
        if self.visible {
            unsafe {
                ensure_above_xaml_bridge(self.hwnd);
            }
        }
        if self.hover_card_visible && self.flyout_open.load(Ordering::Acquire) {
            self.hide_hover_card(true);
        }
    }

    fn hide_hover_card(&mut self, clear_pending: bool) {
        if clear_pending {
            self.pending_hover_idx = None;
            if !self.hwnd.0.is_null() {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_HOVER_OPEN);
                }
            }
        }
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_HOVER_CLOSE);
            }
        }
        let was_active = self.hover_card_visible || self.active_hover_kind.is_some();
        self.hover_card_visible = false;
        self.hover_tracking_leave = false;
        self.active_hover_kind = None;
        self.active_hover_pill_idx = None;
        self.hover_hit_target = HoverHitTarget::None;
        self.last_hover_rect = (0, 0, 0, 0);
        self.hover_kind_out.store(0, Ordering::Release);
        if !self.hover_hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hover_hwnd, SW_HIDE);
            }
        }
        if was_active && !self.hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_HOVER_TRIM, TIMER_HOVER_TRIM_MS, None);
            }
        }
    }

    /// Pre-creates hidden `hover_hwnd` + `HoverRenderer` sharing `StripRenderer`'s D2D/DWrite
    /// factories (zero DIB allocation until first render!).
    fn ensure_hover_window(&mut self) -> bool {
        if self.hover_renderer.is_none() {
            let (d2d, dwrite) = self.renderer.factories();
            match HoverRenderer::with_factories(d2d, dwrite) {
                Ok(r) => self.hover_renderer = Some(r),
                Err(_e) => {
                    #[cfg(debug_assertions)]
                    eprintln!("Strom-Widget HoverRenderer init failed: {_e}");
                    return false;
                }
            }
        }
        if !self.hover_hwnd.0.is_null() && unsafe { IsWindow(self.hover_hwnd).as_bool() } {
            return true;
        }
        let raw_ptr = self.self_cell_ptr;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                HOVER_CLASS_NAME,
                w!("Strom-Widget Hover"),
                WS_POPUP,
                0,
                0,
                348,
                320,
                HWND::default(),
                None,
                self.hinst,
                Some(raw_ptr.cast()),
            )
            .unwrap_or_default()
        };
        if hwnd.0.is_null() {
            return false;
        }
        self.hover_hwnd = hwnd;
        true
    }

    fn open_or_switch_hover(&mut self, pill_idx: usize) {
        if self.flyout_open.load(Ordering::Acquire) || self.menu_open || self.dragging || !self.visible {
            self.hide_hover_card(true);
            return;
        }
        let Some(pill) = self.pills.get(pill_idx) else {
            return;
        };
        let next_kind = HoverKind::from_pill(pill.kind);
        self.active_hover_pill_idx = Some(pill_idx);
        self.active_hover_kind = Some(next_kind);
        self.hover_card_visible = true;
        self.hover_hit_target = HoverHitTarget::None;
        self.hover_kind_out.store(next_kind.to_u8(), Ordering::Release);
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_HOVER_TRIM);
                let _ = KillTimer(self.hwnd, TIMER_HOVER_CLOSE);
            }
        }
        // Frame 0 (< 5 ms): render & present immediately from warm `hover_cache[next_kind]`.
        self.render_and_present_hover();
        // Trigger async live row refresh on sampler thread (hover-detail-only fast path).
        self.fire_hover_wake();
    }

    fn render_and_present_hover(&mut self) {
        if !self.hover_card_visible || self.flyout_open.load(Ordering::Acquire) || self.menu_open {
            return;
        }
        let Some(want_kind) = self.active_hover_kind else {
            return;
        };
        let (snap_opt, theme_mode) = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            let slot = g
                .hover_cache
                .get(want_kind.cache_idx())
                .and_then(|o| o.as_ref())
                .filter(|s| s.kind == want_kind)
                .cloned();
            (slot, g.config.theme_mode.clone())
        };
        let Some(mut snap) = snap_opt else {
            // P2-3: hide stale previous card when switching to an uncached pill while keeping
            // `active_hover_kind` active so the incoming live `WM_APP_HOVER_SYNC` opens it cleanly.
            if !self.hover_hwnd.0.is_null() {
                unsafe {
                    let _ = ShowWindow(self.hover_hwnd, SW_HIDE);
                }
            }
            self.last_hover_rect = (0, 0, 0, 0);
            return;
        };
        snap.light_taskbar = resolve_is_light(&theme_mode, self.win_light);
        if !self.ensure_hover_window() {
            return;
        }
        let Some(ref mut hr) = self.hover_renderer else {
            return;
        };
        let res = match hr.render(&snap, self.scale_factor, self.hover_hit_target) {
            Ok(r) => r,
            Err(_e) => {
                #[cfg(debug_assertions)]
                eprintln!("Strom-Widget hover render failed: {_e}");
                return;
            }
        };
        let (x_px, y_px) = self.compute_hover_screen_pos(res.w_px, res.h_px);
        let next_rect = (x_px, y_px, res.w_px, res.h_px);
        let geom_changed = next_rect != self.last_hover_rect;
        self.last_hover_rect = next_rect;
        self.last_hover_layout = Some(res.layout);
        self.last_hover_snap = Some(snap);

        unsafe {
            let dst = POINT { x: x_px, y: y_px };
            let sz = SIZE {
                cx: res.w_px,
                cy: res.h_px,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hover_hwnd,
                HDC::default(),
                Some(&dst),
                Some(&sz),
                res.hdc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if geom_changed || !IsWindowVisible(self.hover_hwnd).as_bool() {
                let _ = SetWindowPos(
                    self.hover_hwnd,
                    HWND_TOPMOST,
                    x_px,
                    y_px,
                    res.w_px,
                    res.h_px,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                let _ = ShowWindow(self.hover_hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// Fast in-place re-render on hover card button highlight changes (`WM_MOUSEMOVE`/`WM_MOUSELEAVE`):
    /// uses `self.last_hover_snap` directly without locking `shared` or calling `SetWindowPos`/`ShowWindow`.
    fn rerender_hover_in_place(&mut self) {
        if !self.hover_card_visible || self.hover_hwnd.0.is_null() {
            return;
        }
        let Some(ref snap) = self.last_hover_snap else {
            return;
        };
        let Some(ref mut hr) = self.hover_renderer else {
            return;
        };
        let Ok(res) = hr.render(snap, self.scale_factor, self.hover_hit_target) else {
            return;
        };
        self.last_hover_layout = Some(res.layout);
        let (x_px, y_px, prev_w, prev_h) = self.last_hover_rect;
        unsafe {
            let dst = POINT { x: x_px, y: y_px };
            let sz = SIZE {
                cx: res.w_px,
                cy: res.h_px,
            };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hover_hwnd,
                HDC::default(),
                Some(&dst),
                Some(&sz),
                res.hdc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            if res.w_px != prev_w || res.h_px != prev_h {
                self.last_hover_rect = (x_px, y_px, res.w_px, res.h_px);
                let _ = SetWindowPos(
                    self.hover_hwnd,
                    HWND_TOPMOST,
                    x_px,
                    y_px,
                    res.w_px,
                    res.h_px,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }

    fn compute_hover_screen_pos(&self, w_px: i32, h_px: i32) -> (i32, i32) {
        let sf = self.scale_factor.clamp(1.0, 4.0);
        let mut strip_rect = RECT::default();
        unsafe {
            let _ = GetWindowRect(self.hwnd, &mut strip_rect);
        }
        let pill_center_x = if let Some(pill) = self
            .active_hover_pill_idx
            .and_then(|i| self.pills.get(i))
        {
            strip_rect.left + ((pill.x + pill.w * 0.5) * sf).round() as i32
        } else {
            (strip_rect.left + strip_rect.right) / 2
        };

        let mut mon_rect = RECT {
            left: strip_rect.left,
            top: 0,
            right: strip_rect.right.max(strip_rect.left + 1280),
            bottom: strip_rect.bottom,
        };
        unsafe {
            let hmon = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            if !hmon.0.is_null() {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    mon_rect = mi.rcMonitor;
                }
            }
        }
        let margin = (4.0 * sf).round() as i32;
        let x = (pill_center_x - w_px / 2)
            .clamp(mon_rect.left + margin, (mon_rect.right - w_px - margin).max(mon_rect.left));
        // Dock above taskbar normally; place below if taskbar sits at the top edge of the monitor.
        let y = if strip_rect.top - mon_rect.top < (mon_rect.bottom - strip_rect.bottom) {
            strip_rect.bottom + (2.0 * sf).round() as i32
        } else {
            (strip_rect.top - h_px - (2.0 * sf).round() as i32).max(mon_rect.top + margin)
        };
        (x, y)
    }

    fn render_and_present(&mut self, force: bool) {
        if self.hwnd.0.is_null() {
            return;
        }
        let (mut snap, cfg) = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            (g.snapshot.clone(), g.config.clone())
        };
        if cfg.secondary != self.secondary {
            self.secondary = cfg.secondary;
            self.reattach_is_config_change = true;
            self.need_reattach = true;
            return;
        }
        if !cfg.visible {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
            return;
        }

        let Some(tb) = query_taskbar_geometry(self.secondary) else {
            return;
        };
        if tb.tray_hwnd != self.parent_hwnd {
            // Parent taskbar diverged (e.g. secondary taskbar just appeared) -> reattach cleanly.
            self.need_reattach = true;
            return;
        }

        let sf = tb.scale_factor.clamp(1.0, 4.0);
        let tb_h_dip = (tb.height() as f32 / sf).clamp(36.0, 72.0);
        let tb_sig = (
            tb.taskbar_left,
            tb.taskbar_top,
            tb.taskbar_right,
            tb.taskbar_bottom,
            tb.tray_left,
            (sf * 100.0) as i32,
            tb.centered,
        );
        self.scale_factor = sf;
        self.tb_h_dip = tb_h_dip;

        snap.light_taskbar = resolve_is_light(&cfg.theme_mode, self.win_light);
        let geometry_changed = tb_sig != self.last_tb_sig || force || self.last_present_failed;
        self.last_tb_sig = tb_sig;

        let prev_w = self.w_px;
        let prev_h = self.h_px;
        let outcome = match self
            .renderer
            .render(&snap, sf, tb_h_dip, self.hover_idx, geometry_changed)
        {
            Ok(o) => o,
            Err(_e) => {
                #[cfg(debug_assertions)]
                eprintln!("Strom-Widget strip render failed: {_e}");
                return;
            }
        };

        let (changed_hdc, pills, w_px, h_px) = match outcome {
            RenderOutcome::Changed {
                hdc,
                pills,
                w_px,
                h_px,
            } => (Some(hdc), pills, w_px, h_px),
            RenderOutcome::Unchanged { pills, w_px, h_px } => (None, pills, w_px, h_px),
        };
        self.pills = pills;
        self.w_px = w_px;
        self.h_px = h_px;

        let tray_rel = (tb.tray_left - tb.taskbar_left).max(0);
        let child_x = compute_strip_child_x_pure(&StripPlacementInput {
            tb_width_px: (tb.taskbar_right - tb.taskbar_left).max(200),
            tray_rel_left_px: tray_rel,
            strip_w_px: w_px,
            scale_factor: sf,
            is_secondary: tb.is_secondary,
            taskbar_centered: tb.centered,
            auto_pos: cfg.auto_pos,
            manual_offset_dip: cfg.offset_x,
        });
        let disp_ofs = offset_dip_from_child_x_pure(child_x, w_px, tray_rel, sf);
        self.displayed_offset_out.store(disp_ofs, Ordering::Release);
        let tb_h_px = tb.height().max(h_px);
        let child_y = ((tb_h_px - h_px) / 2).max(0);
        let pos_changed = self.last_child_pos != (child_x, child_y);

        unsafe {
            let need_geom =
                !self.visible || geometry_changed || prev_w != w_px || prev_h != h_px || pos_changed;
            if need_geom {
                let size_flag = if prev_w == w_px && prev_h == h_px {
                    SWP_NOSIZE
                } else {
                    SET_WINDOW_POS_FLAGS(0)
                };
                // Position and size while still hidden on initial show so the strip never
                // flashes empty or at (0,0) before UpdateLayeredWindow commits the first frame.
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    child_x,
                    child_y,
                    w_px,
                    h_px,
                    SWP_NOACTIVATE | size_flag,
                );
                self.last_child_pos = (child_x, child_y);
            }
            if let Some(mem_dc) = changed_hdc {
                let sz = SIZE {
                    cx: w_px,
                    cy: h_px,
                };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                match UpdateLayeredWindow(
                    self.hwnd,
                    HDC::default(),
                    None,
                    Some(&sz),
                    mem_dc,
                    Some(&src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                ) {
                    Ok(()) => {
                        self.last_present_failed = false;
                        self.backoff_idx = 0;
                    }
                    Err(_e) => {
                        // F-03: roll back `prev_frame` so next tick retries ULW instead of
                        // permanently freezing invisible on a single transient logon/DWM error!
                        self.renderer.invalidate_frame();
                        self.last_present_failed = true;
                        #[cfg(debug_assertions)]
                        eprintln!("Strom-Widget UpdateLayeredWindow failed: {_e}");
                    }
                }
            }
            if !self.visible && !self.last_present_failed {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                ensure_above_xaml_bridge(self.hwnd);
                self.visible = true;
            } else if self.visible && need_geom {
                ensure_above_xaml_bridge(self.hwnd);
            }
        }
    }
}

unsafe fn detach_shell_input_queue(parent_hwnd: HWND) {
    if parent_hwnd.0.is_null() {
        return;
    }
    let mut shell_pid: u32 = 0;
    let shell_tid = GetWindowThreadProcessId(parent_hwnd, Some(&mut shell_pid));
    let our_tid = GetCurrentThreadId();
    if shell_tid != 0 && shell_tid != our_tid {
        let _ = AttachThreadInput(our_tid, shell_tid, false);
    }
}

unsafe fn register_strip_classes(hinst: HINSTANCE) {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(strip_wnd_proc),
        hInstance: hinst,
        hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
        lpszClassName: STRIP_CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassExW(&wc);

    let hover_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(hover_wnd_proc),
        hInstance: hinst,
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: HOVER_CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassExW(&hover_wc);

    let watcher_wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(watcher_wnd_proc),
        hInstance: hinst,
        lpszClassName: WATCHER_CLASS_NAME,
        ..Default::default()
    };
    let _ = RegisterClassExW(&watcher_wc);
}

/// Top-level hidden watcher WndProc: survives Explorer crashes/restarts, receives `HWND_BROADCAST`
/// (`TaskbarCreated`, `WM_SETTINGCHANGE`, `WM_DISPLAYCHANGE`), owns `TIMER_WATCH_ID`, and handles
/// cross-thread `WM_APP_*` control messages cleanly.
unsafe extern "system" fn watcher_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<StripWinState>;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*state_ptr;

    if msg == WM_APP_SHUTDOWN || msg == WM_CLOSE {
        let (menu_open, child_hwnd) = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            let was_shutdown = st.shutdown.swap(true, Ordering::AcqRel);
            st.pending_shutdown = true;
            if msg == WM_CLOSE && !was_shutdown {
                st.push_cmd_and_wake(StripCommand::Quit, false);
            }
            if st.menu_open {
                (true, HWND::default())
            } else {
                st.hide_hover_card(true);
                (false, st.hwnd)
            }
        };
        if menu_open {
            return LRESULT(0);
        }
        let _ = KillTimer(hwnd, TIMER_WATCH_ID);
        if !child_hwnd.0.is_null() && IsWindow(child_hwnd).as_bool() {
            let _ = DestroyWindow(child_hwnd);
        }
        let _ = DestroyWindow(hwnd);
        PostQuitMessage(0);
        return LRESULT(0);
    }

    let is_taskbar_created = cell
        .try_borrow()
        .is_ok_and(|st| st.msg_taskbar_created != 0 && msg == st.msg_taskbar_created);
    if is_taskbar_created {
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.hide_hover_card(true);
            st.need_reattach = true;
            st.reattach_delay_ms = TASKBAR_CREATED_SETTLE_MS;
            st.backoff_idx = 0;
        }
        return LRESULT(0);
    }

    if !matches!(
        msg,
        WM_APP_SYNC
            | WM_APP_CONFIG
            | WM_APP_HOVER_SYNC
            | WM_APP_REATTACH
            | WM_SETTINGCHANGE
            | WM_DISPLAYCHANGE
            | WM_TIMER
            | WM_DESTROY
            | WM_NCDESTROY
    ) {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let Ok(mut st) = cell.try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };

    match msg {
        WM_APP_SYNC | WM_APP_CONFIG => {
            if msg == WM_APP_CONFIG {
                st.backoff_idx = 0;
            }
            if !st.menu_open {
                st.render_and_present(msg == WM_APP_CONFIG);
                if st.flyout_open.load(Ordering::Acquire) {
                    st.hide_hover_card(true);
                }
            }
            LRESULT(0)
        }
        WM_APP_HOVER_SYNC => {
            if !st.menu_open && st.hover_card_visible {
                st.render_and_present_hover();
            }
            LRESULT(0)
        }
        WM_APP_REATTACH => {
            // Wakeup signal posted when child strip is destroyed by Explorer crash/restart.
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let next_light = read_windows_taskbar_is_light();
            st.win_light = next_light;
            // Also invalidate tb_sig so TaskbarAl (centered <-> left-aligned) changes apply immediately.
            st.last_tb_sig = (0, 0, 0, 0, 0, 0, false);
            if !st.menu_open {
                st.render_and_present(true);
                if st.hover_card_visible {
                    st.render_and_present_hover();
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            st.last_tb_sig = (0, 0, 0, 0, 0, 0, false);
            st.backoff_idx = 0;
            st.verify_strip_health();
            if !st.need_reattach && !st.menu_open {
                st.render_and_present(true);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WATCH_ID {
                st.verify_strip_health();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TIMER_WATCH_ID);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if st.watcher_hwnd == hwnd {
                st.watcher_hwnd = HWND::default();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn hover_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if !matches!(
        msg,
        WM_MOUSEACTIVATE | WM_SETCURSOR | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONUP | WM_NCDESTROY
    ) {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<StripWinState>;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*state_ptr;
    let Ok(mut st) = cell.try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let cur = if st.hover_hit_target == HoverHitTarget::None {
                st.hcur_arrow
            } else {
                st.hcur_hand
            };
            drop(st);
            if !cur.0.is_null() {
                let _ = SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            let need_track = !st.hover_tracking_leave;
            st.hover_tracking_leave = true;
            let strip_hwnd = st.hwnd;
            let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let sf = st.scale_factor.clamp(1.0, 4.0);
            let next_target = match (st.last_hover_layout.as_ref(), st.last_hover_snap.as_ref()) {
                (Some(lay), Some(sn)) => hit_test_hover(x_px / sf, y_px / sf, lay, sn),
                _ => HoverHitTarget::None,
            };
            if next_target != st.hover_hit_target {
                st.hover_hit_target = next_target;
                st.rerender_hover_in_place();
            }
            drop(st);
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            if !strip_hwnd.0.is_null() {
                let _ = KillTimer(strip_hwnd, TIMER_HOVER_CLOSE);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.hover_tracking_leave = false;
            let strip_hwnd = st.hwnd;
            if st.hover_hit_target != HoverHitTarget::None {
                st.hover_hit_target = HoverHitTarget::None;
                st.rerender_hover_in_place();
            }
            drop(st);
            if !strip_hwnd.0.is_null() {
                let _ = SetTimer(strip_hwnd, TIMER_HOVER_CLOSE, TIMER_HOVER_CLOSE_MS, None);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let sf = st.scale_factor.clamp(1.0, 4.0);
            let target = match (st.last_hover_layout.as_ref(), st.last_hover_snap.as_ref()) {
                (Some(lay), Some(sn)) => hit_test_hover(x_px / sf, y_px / sf, lay, sn),
                _ => HoverHitTarget::None,
            };
            match target {
                HoverHitTarget::OpenPrimaryTab(tab, sort) => {
                    st.hide_hover_card(true);
                    st.push_cmd_and_wake(StripCommand::OpenTabWithSort(tab, sort), true);
                }
                HoverHitTarget::OpenSecondaryTab(tab) => {
                    st.hide_hover_card(true);
                    st.push_cmd_and_wake(StripCommand::OpenOrToggleTab(tab), true);
                }
                HoverHitTarget::EnableAdminMode => {
                    st.hide_hover_card(true);
                    st.push_cmd_and_wake(StripCommand::RequestEnableAdminMode, false);
                }
                HoverHitTarget::None => {}
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if st.hover_hwnd == hwnd {
                st.hover_hwnd = HWND::default();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn create_watcher_window(
    hinst: HINSTANCE,
    state_ptr: *const RefCell<StripWinState>,
) -> HWND {
    // MUST be a real top-level WS_POPUP window (NOT HWND_MESSAGE!), because Windows only
    // delivers HWND_BROADCAST (TaskbarCreated / WM_SETTINGCHANGE / WM_DISPLAYCHANGE) to top-level windows.
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        WATCHER_CLASS_NAME,
        w!("Strom-Widget Watcher"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        HWND::default(),
        None,
        hinst,
        Some(state_ptr.cast()),
    )
    .unwrap_or_default()
}

unsafe fn create_strip_child(
    parent_hwnd: HWND,
    hinst: HINSTANCE,
    state_ptr: *const RefCell<StripWinState>,
) -> HWND {
    // Keep hidden at creation; `render_and_present` positions, commits ULW_ALPHA, then shows
    // the window so there is zero (0,0) 160x48 flash on startup or reattach.
    let style = WS_CHILD | WS_CLIPSIBLINGS;
    let ex_style = WS_EX_LAYERED | WS_EX_NOPARENTNOTIFY;
    let hwnd = match CreateWindowExW(
        ex_style,
        STRIP_CLASS_NAME,
        w!("Strom-Widget Strip"),
        style,
        0,
        0,
        160,
        48,
        parent_hwnd,
        None,
        hinst,
        Some(state_ptr.cast()),
    ) {
        Ok(h) => h,
        Err(_e) => {
            #[cfg(debug_assertions)]
            eprintln!("Strom-Widget create_strip_child failed: {_e}");
            HWND::default()
        }
    };

    // CRITICAL UIPI safeguard: detach Explorer's thread input queue immediately after creation.
    detach_shell_input_queue(parent_hwnd);
    hwnd
}

unsafe extern "system" fn strip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lparam.0 as *const CREATESTRUCTW;
        if !cs.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<StripWinState>;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*state_ptr;

    // Handle WM_RBUTTONUP without keeping any RefCell borrow live across TrackPopupMenuEx.
    if msg == WM_RBUTTONUP {
        let (shared, flyout_hwnd, flyout_open, egui_ctx) = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            if st.menu_open {
                return LRESULT(0);
            }
            st.menu_open = true;
            st.pressing = false;
            st.dragging = false;
            st.hide_hover_card(true);
            (
                Arc::clone(&st.shared),
                Arc::clone(&st.flyout_hwnd),
                Arc::clone(&st.flyout_open),
                st.egui_ctx.clone(),
            )
        };
        run_context_menu_unborrowed(hwnd, shared, flyout_hwnd, flyout_open, egui_ctx);
        let (should_destroy, watcher) = {
            let cur_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<StripWinState>;
            if !cur_ptr.is_null() {
                if let Ok(mut st) = (*cur_ptr).try_borrow_mut() {
                    st.menu_open = false;
                    let p = st.pending_shutdown;
                    (p, st.watcher_hwnd)
                } else {
                    (false, HWND::default())
                }
            } else {
                (false, HWND::default())
            }
        };
        if should_destroy {
            if let Ok(st) = cell.try_borrow() {
                st.shutdown.store(true, Ordering::Release);
            }
            if !watcher.0.is_null() && IsWindow(watcher).as_bool() {
                let _ = KillTimer(watcher, TIMER_WATCH_ID);
                let _ = DestroyWindow(watcher);
            }
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }

    // Drop any borrow BEFORE calling DestroyWindow on shutdown/close.
    if msg == WM_APP_SHUTDOWN || msg == WM_CLOSE {
        let (menu_open, watcher) = {
            let Ok(mut st) = cell.try_borrow_mut() else {
                return LRESULT(0);
            };
            let was_shutdown = st.shutdown.swap(true, Ordering::AcqRel);
            st.pending_shutdown = true;
            if msg == WM_CLOSE && !was_shutdown {
                st.push_cmd_and_wake(StripCommand::Quit, false);
            }
            if st.menu_open {
                (true, HWND::default())
            } else {
                st.hide_hover_card(true);
                (false, st.watcher_hwnd)
            }
        };
        if menu_open {
            return LRESULT(0);
        }
        if !watcher.0.is_null() && IsWindow(watcher).as_bool() {
            let _ = KillTimer(watcher, TIMER_WATCH_ID);
            let _ = DestroyWindow(watcher);
        }
        let _ = DestroyWindow(hwnd);
        PostQuitMessage(0);
        return LRESULT(0);
    }

    if !matches!(
        msg,
        WM_MOUSEACTIVATE
            | WM_SETCURSOR
            | WM_APP_SYNC
            | WM_APP_CONFIG
            | WM_APP_HOVER_SYNC
            | WM_TIMER
            | WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
            | WM_DESTROY
            | WM_NCDESTROY
    ) {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let Ok(mut st) = cell.try_borrow_mut() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            let cur = st.hcur_hand;
            drop(st);
            if !cur.0.is_null() {
                let _ = SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_APP_SYNC | WM_APP_CONFIG => {
            if !st.menu_open {
                st.render_and_present(msg == WM_APP_CONFIG);
                if st.flyout_open.load(Ordering::Acquire) {
                    st.hide_hover_card(true);
                }
            }
            LRESULT(0)
        }
        WM_APP_HOVER_SYNC => {
            if !st.menu_open && st.hover_card_visible {
                st.render_and_present_hover();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_HOVER_OPEN => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
                    if let Some(pidx) = st.pending_hover_idx {
                        st.open_or_switch_hover(pidx);
                    }
                }
                TIMER_HOVER_CLOSE => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_CLOSE);
                    st.hide_hover_card(true);
                }
                TIMER_HOVER_TRIM => {
                    let _ = KillTimer(hwnd, TIMER_HOVER_TRIM);
                    if !st.hover_card_visible {
                        if let Some(ref mut hr) = st.hover_renderer {
                            hr.release_surface();
                        }
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !st.tracking_leave {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                st.tracking_leave = true;
            }
            let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
            let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            if st.pressing {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let dx_px = pt.x - st.drag_start_x;
                if dx_px.abs() >= DRAG_THRESHOLD_PX {
                    st.dragging = true;
                    st.hide_hover_card(true);
                }
                if st.dragging {
                    let sf = st.scale_factor.clamp(1.0, 4.0);
                    let delta_dip = (dx_px as f32 / sf).round() as i32;
                    let next_ofs = st.drag_start_offset + delta_dip;
                    let mut clamped_ofs = next_ofs;
                    if let Some(tb) = query_taskbar_geometry(st.secondary) {
                        let gap_px = (8.0 * sf).round() as i32;
                        let edge_pad = (8.0 * sf).round() as i32;
                        let tray_rel = (tb.tray_left - tb.taskbar_left).max(0);
                        let tray_safe_max_x = (tray_rel - gap_px - st.w_px).max(edge_pad);
                        let abs_max_x = ((tb.taskbar_right - tb.taskbar_left) - st.w_px - edge_pad)
                            .min(tray_safe_max_x)
                            .max(edge_pad);
                        let raw_x = tray_rel - gap_px + (next_ofs as f32 * sf).round() as i32 - st.w_px;
                        let cx = raw_x.clamp(edge_pad, abs_max_x);
                        clamped_ofs =
                            (((cx + st.w_px + gap_px) - tray_rel) as f32 / sf).round() as i32;
                        let tb_h_px = tb.height().max(st.h_px);
                        let cy = ((tb_h_px - st.h_px) / 2).max(0);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOP,
                            cx,
                            cy,
                            st.w_px,
                            st.h_px,
                            SWP_NOACTIVATE | SWP_NOSIZE,
                        );
                        st.last_child_pos = (cx, cy);
                        st.displayed_offset_out.store(clamped_ofs, Ordering::Release);
                    }
                    {
                        let mut g = st.shared.lock().unwrap_or_else(|e| e.into_inner());
                        g.config.offset_x = clamped_ofs;
                        g.config.auto_pos = false;
                    }
                }
                return LRESULT(0);
            }
            let sf = st.scale_factor.clamp(1.0, 4.0);
            let next_hover =
                hit_test_pill(x_px / sf, y_px / sf, &st.pills, st.tb_h_dip).map(|(i, _)| i);
            if next_hover.is_some() {
                let _ = KillTimer(hwnd, TIMER_HOVER_CLOSE);
            }
            let flyout_open = st.flyout_open.load(Ordering::Acquire);
            let transition = evaluate_pill_hover_transition(
                st.hover_idx,
                next_hover,
                st.hover_card_visible,
                flyout_open,
            );
            if next_hover != st.hover_idx {
                st.hover_idx = next_hover;
                st.render_and_present(false);
                match transition {
                    HoverTransition::SwitchImmediately(idx) => {
                        // Instant 0 ms switch across sibling pills while card is visible.
                        st.open_or_switch_hover(idx);
                    }
                    HoverTransition::ArmOpenTimer(idx, ms) => {
                        st.pending_hover_idx = Some(idx);
                        // Pre-create hidden hover_hwnd + shared D2D/DWrite HoverRenderer now
                        // (zero DIB allocation yet) so t = 75 ms has 0 ms factory init latency.
                        st.ensure_hover_window();
                        let _ = SetTimer(hwnd, TIMER_HOVER_OPEN, ms, None);
                    }
                    HoverTransition::ScheduleClose(ms) => {
                        st.pending_hover_idx = None;
                        let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
                        let _ = SetTimer(hwnd, TIMER_HOVER_CLOSE, ms, None);
                    }
                    HoverTransition::CancelPendingOpen => {
                        st.pending_hover_idx = None;
                        let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
                    }
                    HoverTransition::NoChange => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.tracking_leave = false;
            st.pending_hover_idx = None;
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            if st.hover_idx.is_some() {
                st.hover_idx = None;
                st.render_and_present(false);
            }
            if st.hover_card_visible {
                let _ = SetTimer(hwnd, TIMER_HOVER_CLOSE, TIMER_HOVER_CLOSE_MS, None);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            st.hide_hover_card(true);
            st.pressing = true;
            st.dragging = false;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            st.drag_start_x = pt.x;
            // F-05: derive drag_start_offset from currently clamped rendered `last_child_pos.0`
            // so stale offsets (e.g. -1728 on a narrower display) have ZERO drag deadzone!
            st.drag_start_offset = if st.last_child_pos.0 != i32::MIN {
                if let Some(tb) = query_taskbar_geometry(st.secondary) {
                    let tray_rel = (tb.tray_left - tb.taskbar_left).max(0);
                    offset_dip_from_child_x_pure(
                        st.last_child_pos.0,
                        st.w_px,
                        tray_rel,
                        tb.scale_factor,
                    )
                } else {
                    let g = st.shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.config.offset_x
                }
            } else {
                let g = st.shared.lock().unwrap_or_else(|e| e.into_inner());
                g.config.offset_x
            };
            let _ = SetCapture(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let was_pressing = st.pressing;
            let was_dragging = st.dragging;
            st.pressing = false;
            st.dragging = false;
            if was_pressing {
                let _ = ReleaseCapture();
            }
            if was_dragging {
                let ofs = {
                    let g = st.shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.config.offset_x
                };
                st.push_cmd_and_wake(StripCommand::OffsetChanged(ofs), false);
            } else if was_pressing {
                let x_px = (lparam.0 & 0xFFFF) as i16 as f32;
                let y_px = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let sf = st.scale_factor.clamp(1.0, 4.0);
                let hit = hit_test_pill(x_px / sf, y_px / sf, &st.pills, st.tb_h_dip);
                let pill_kind = hit.and_then(|(idx, _)| st.pills.get(idx).map(|p| p.kind));
                if pill_kind == Some(crate::strip_layout::PillKind::Disk) {
                    st.push_cmd_and_wake(
                        StripCommand::OpenTabWithSort(ActiveTab::System, Some(ProcSort::Disk)),
                        true,
                    );
                } else {
                    let target = hit.map(|(_, t)| t).unwrap_or(ActiveTab::Live);
                    st.push_cmd_and_wake(StripCommand::OpenOrToggleTab(target), true);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            st.pressing = false;
            st.dragging = false;
            if st.hover_idx.is_some() {
                st.hover_idx = None;
                if !st.menu_open {
                    st.render_and_present(false);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // F-20: kill all 4 timers cleanly on destroy.
            let _ = KillTimer(hwnd, TIMER_WATCH_ID);
            let _ = KillTimer(hwnd, TIMER_HOVER_OPEN);
            let _ = KillTimer(hwnd, TIMER_HOVER_CLOSE);
            let _ = KillTimer(hwnd, TIMER_HOVER_TRIM);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            // Invariant: `DestroyWindow(old_strip)` during our own `do_reattach` teardown delivers
            // `WM_NCDESTROY` synchronously. Only trigger self-healing when the *currently active*
            // strip is destroyed externally (`was_active_strip && !st.reattaching`), otherwise
            // every single reattach self-triggers an infinite ~500 Hz recreate/blink death loop.
            let was_active_strip = st.hwnd == hwnd;
            if was_active_strip {
                st.hwnd = HWND::default();
                st.strip_hwnd_out.store(0, Ordering::Release);
            }
            if should_reattach_on_ncdestroy(
                was_active_strip,
                st.reattaching,
                st.pending_shutdown,
                st.shutdown.load(Ordering::Acquire),
            ) {
                st.hide_hover_card(true);
                st.need_reattach = true;
                if !st.watcher_hwnd.0.is_null() {
                    let _ = PostMessageW(st.watcher_hwnd, WM_APP_REATTACH, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Sleeps up to `total_ms` in 50 ms chunks so shutdown exits promptly (`P2-7`).
fn sleep_interruptible(total_ms: u64, shutdown: &AtomicBool) {
    let mut rem = total_ms;
    while rem > 0 && !shutdown.load(Ordering::Acquire) {
        let step = rem.min(50);
        std::thread::sleep(Duration::from_millis(step));
        rem -= step;
    }
}

fn signal_strip_init_failed(
    failed: &AtomicBool,
    flyout_hwnd: &AtomicIsize,
    egui_ctx: &egui::Context,
) {
    failed.store(true, Ordering::Release);
    let fraw = flyout_hwnd.load(Ordering::Acquire);
    if fraw != 0 {
        unsafe {
            let fhwnd = HWND(fraw as *mut _);
            let _ = set_window_cloaked(fhwnd, false);
            let _ = ShowWindow(fhwnd, SW_SHOWNOACTIVATE);
            let _ = PostMessageW(fhwnd, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
    egui_ctx.request_repaint();
}

#[allow(clippy::too_many_arguments)]
fn run_strip_thread(
    shared: Arc<Mutex<StripShared>>,
    watcher_hwnd_out: Arc<AtomicIsize>,
    strip_hwnd_out: Arc<AtomicIsize>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    hover_kind_out: Arc<AtomicU8>,
    displayed_offset_out: Arc<AtomicI32>,
    failed_out: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: egui::Context,
) {
    // F-19: STA COM initialization required by Microsoft for `SHGetFileInfoW` on this thread.
    let _com_guard = ComStaGuard::init();

    let renderer = match StripRenderer::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Strom-Widget native strip renderer init failed: {e}");
            signal_strip_init_failed(&failed_out, &flyout_hwnd, &egui_ctx);
            return;
        }
    };

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
    unsafe {
        register_strip_classes(hinst);
    }
    let hcur_arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
    let hcur_hand = unsafe { LoadCursorW(None, IDC_HAND).unwrap_or_default() };
    let msg_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let init_secondary = {
        let g = shared.lock().unwrap_or_else(|e| e.into_inner());
        g.config.secondary
    };

    let state = Box::new(RefCell::new(StripWinState {
        shared,
        strip_hwnd_out: Arc::clone(&strip_hwnd_out),
        flyout_hwnd: Arc::clone(&flyout_hwnd),
        flyout_open,
        hover_kind_out,
        displayed_offset_out,
        shutdown: Arc::clone(&shutdown),
        egui_ctx: egui_ctx.clone(),
        hinst,
        renderer,
        hover_renderer: None,
        self_cell_ptr: std::ptr::null(),
        watcher_hwnd: HWND::default(),
        hwnd: HWND::default(),
        hover_hwnd: HWND::default(),
        parent_hwnd: HWND::default(),
        hcur_arrow,
        hcur_hand,
        secondary: init_secondary,
        visible: false,
        win_light: read_windows_taskbar_is_light(),
        msg_taskbar_created,
        pills: Vec::new(),
        w_px: 0,
        h_px: 0,
        tb_h_dip: 48.0,
        scale_factor: 1.0,
        last_tb_sig: (0, 0, 0, 0, 0, 0, false),
        last_child_pos: (i32::MIN, i32::MIN),
        last_hover_rect: (0, 0, 0, 0),
        hover_idx: None,
        pending_hover_idx: None,
        active_hover_kind: None,
        active_hover_pill_idx: None,
        hover_card_visible: false,
        hover_tracking_leave: false,
        hover_hit_target: HoverHitTarget::None,
        last_hover_layout: None,
        last_hover_snap: None,
        tracking_leave: false,
        pressing: false,
        dragging: false,
        drag_start_x: 0,
        drag_start_offset: 0,
        need_reattach: true,
        reattaching: false,
        reattach_is_config_change: false,
        reattach_delay_ms: 0,
        last_attach_ok: None,
        rapid_reattach_count: 0,
        backoff_idx: 0,
        boot_settle_until: Instant::now() + BOOT_SETTLE_DURATION,
        watch_interval_ms: 0,
        invisible_strikes: 0,
        last_present_failed: false,
        menu_open: false,
        pending_shutdown: false,
    }));
    let cell_ptr: *const RefCell<StripWinState> = &*state;
    state.borrow_mut().self_cell_ptr = cell_ptr;

    // Create the permanent hidden top-level watcher window ONCE for the entire thread lifetime.
    let watcher_hwnd = unsafe { create_watcher_window(hinst, cell_ptr) };
    if watcher_hwnd.0.is_null() {
        eprintln!("Strom-Widget watcher window init failed");
        signal_strip_init_failed(&failed_out, &flyout_hwnd, &egui_ctx);
        return;
    }
    state.borrow_mut().watcher_hwnd = watcher_hwnd;
    watcher_hwnd_out.store(watcher_hwnd.0 as isize, Ordering::Release);
    unsafe {
        // UIPI allowlist on top-level watcher_hwnd (critical in Admin Mode!).
        if msg_taskbar_created != 0 {
            let _ = ChangeWindowMessageFilterEx(
                watcher_hwnd,
                msg_taskbar_created,
                MSGFLT_ALLOW,
                None,
            );
        }
        let _ = ChangeWindowMessageFilterEx(watcher_hwnd, WM_SETTINGCHANGE, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(watcher_hwnd, WM_DISPLAYCHANGE, MSGFLT_ALLOW, None);
    }
    state.borrow_mut().set_watch_timer_interval(TIMER_WATCH_BOOT_MS);

    while !shutdown.load(Ordering::Acquire) {
        let do_reattach = state.borrow().need_reattach;
        if do_reattach {
            let (old_hover, old_strip, secondary, total_delay_ms) = {
                let mut st = state.borrow_mut();
                st.need_reattach = false;
                st.reattaching = true;
                st.hide_hover_card(true);
                let is_cfg = std::mem::take(&mut st.reattach_is_config_change);
                let since_last_ms = st
                    .last_attach_ok
                    .map(|t| t.elapsed().as_millis().min(u64::MAX as u128) as u64);
                let (cooldown_ms, next_rapid) =
                    compute_reattach_cooldown_ms(since_last_ms, st.rapid_reattach_count, is_cfg);
                st.rapid_reattach_count = next_rapid;
                let settle_delay = std::mem::take(&mut st.reattach_delay_ms);
                let oh = std::mem::take(&mut st.hover_hwnd);
                let os = std::mem::take(&mut st.hwnd);
                (oh, os, st.secondary, settle_delay.max(cooldown_ms))
            };
            unsafe {
                if !old_hover.0.is_null() && IsWindow(old_hover).as_bool() {
                    let _ = DestroyWindow(old_hover);
                }
                if !old_strip.0.is_null() {
                    strip_hwnd_out.store(0, Ordering::Release);
                    let _ = KillTimer(old_strip, TIMER_HOVER_OPEN);
                    let _ = KillTimer(old_strip, TIMER_HOVER_CLOSE);
                    let _ = KillTimer(old_strip, TIMER_HOVER_TRIM);
                    if IsWindow(old_strip).as_bool() {
                        let _ = DestroyWindow(old_strip);
                    }
                }
            }
            state.borrow_mut().reattaching = false;
            if total_delay_ms > 0 {
                sleep_interruptible(total_delay_ms, &shutdown);
                if shutdown.load(Ordering::Acquire) {
                    break;
                }
            }

            // Require non-degenerate taskbar geometry so boot-transient 0x0 taskbars wait cleanly.
            let Some(tb) = query_taskbar_geometry(secondary) else {
                let wait_ms = {
                    let mut st = state.borrow_mut();
                    let ms = REATTACH_BACKOFF_MS[st.backoff_idx.min(REATTACH_BACKOFF_MS.len() - 1)];
                    st.backoff_idx = (st.backoff_idx + 1).min(REATTACH_BACKOFF_MS.len() - 1);
                    st.need_reattach = true;
                    ms
                };
                sleep_interruptible(wait_ms, &shutdown);
                continue;
            };
            let parent = tb.tray_hwnd;
            {
                let mut st = state.borrow_mut();
                st.parent_hwnd = parent;
                st.visible = false;
                st.invisible_strikes = 0;
                st.last_present_failed = false;
                st.last_tb_sig = (0, 0, 0, 0, 0, 0, false);
                st.last_child_pos = (i32::MIN, i32::MIN);
                st.boot_settle_until = Instant::now() + BOOT_SETTLE_DURATION;
                st.set_watch_timer_interval(TIMER_WATCH_BOOT_MS);
            }
            let hwnd = unsafe { create_strip_child(parent, hinst, cell_ptr) };
            if hwnd.0.is_null() {
                let wait_ms = {
                    let mut st = state.borrow_mut();
                    let ms = REATTACH_BACKOFF_MS[st.backoff_idx.min(REATTACH_BACKOFF_MS.len() - 1)];
                    st.backoff_idx = (st.backoff_idx + 1).min(REATTACH_BACKOFF_MS.len() - 1);
                    st.need_reattach = true;
                    ms
                };
                sleep_interruptible(wait_ms, &shutdown);
                continue;
            }
            {
                let mut st = state.borrow_mut();
                st.hwnd = hwnd;
                st.last_attach_ok = Some(Instant::now());
            }
            strip_hwnd_out.store(hwnd.0 as isize, Ordering::Release);
            state.borrow_mut().render_and_present(true);
        }

        // Standard Win32 message loop covering watcher_hwnd, strip hwnd, and hover_hwnd.
        let mut msg = MSG::default();
        unsafe {
            while windows::Win32::UI::WindowsAndMessaging::GetMessageW(
                &mut msg,
                HWND::default(),
                0,
                0,
            )
            .as_bool()
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if state.borrow().need_reattach || shutdown.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }

    watcher_hwnd_out.store(0, Ordering::Release);
    strip_hwnd_out.store(0, Ordering::Release);
    let (final_hover, final_strip, final_watcher) = {
        let mut st = state.borrow_mut();
        st.pending_shutdown = true;
        st.hover_kind_out.store(0, Ordering::Release);
        (
            std::mem::take(&mut st.hover_hwnd),
            std::mem::take(&mut st.hwnd),
            std::mem::take(&mut st.watcher_hwnd),
        )
    };
    unsafe {
        if !final_hover.0.is_null() && IsWindow(final_hover).as_bool() {
            let _ = DestroyWindow(final_hover);
        }
        if !final_strip.0.is_null() && IsWindow(final_strip).as_bool() {
            let _ = KillTimer(final_strip, TIMER_HOVER_OPEN);
            let _ = KillTimer(final_strip, TIMER_HOVER_CLOSE);
            let _ = KillTimer(final_strip, TIMER_HOVER_TRIM);
            let _ = DestroyWindow(final_strip);
        }
        if !final_watcher.0.is_null() && IsWindow(final_watcher).as_bool() {
            let _ = KillTimer(final_watcher, TIMER_WATCH_ID);
            let _ = DestroyWindow(final_watcher);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_open_timer_meets_instant_latency_budget() {
        const { assert!(TIMER_HOVER_OPEN_MS <= 90) };
        const { assert!(TIMER_HOVER_CLOSE_MS >= 180) };
    }

    #[test]
    fn hover_state_machine_arms_open_timer_and_switches_pills_at_zero_ms() {
        // Initial enter on pill 0 while closed -> arms <= 90 ms open timer.
        assert_eq!(
            evaluate_pill_hover_transition(None, Some(0), false, false),
            HoverTransition::ArmOpenTimer(0, TIMER_HOVER_OPEN_MS)
        );
        // Same pill -> no-op.
        assert_eq!(
            evaluate_pill_hover_transition(Some(0), Some(0), true, false),
            HoverTransition::NoChange
        );
        // Pill-to-pill move while hover card is visible -> 0 ms immediate switch!
        assert_eq!(
            evaluate_pill_hover_transition(Some(0), Some(2), true, false),
            HoverTransition::SwitchImmediately(2)
        );
        // Moving into inter-pill gap while card visible -> grace close timer (not instant hide).
        assert_eq!(
            evaluate_pill_hover_transition(Some(2), None, true, false),
            HoverTransition::ScheduleClose(TIMER_HOVER_CLOSE_MS)
        );
        // Leaving before open timer fires -> cancels pending open.
        assert_eq!(
            evaluate_pill_hover_transition(Some(0), None, false, false),
            HoverTransition::CancelPendingOpen
        );
        // Flyout open suppresses hover card opening.
        assert_eq!(
            evaluate_pill_hover_transition(None, Some(1), false, true),
            HoverTransition::CancelPendingOpen
        );
    }

    #[test]
    fn warm_hover_cache_hits_immediately_by_hover_kind_slot() {
        let mut cache: [Option<HoverSnapshot>; HOVER_CACHE_SLOTS] = std::array::from_fn(|_| None);
        let mk = |kind: HoverKind, title: &str| HoverSnapshot {
            kind,
            title: title.into(),
            subtitle: String::new(),
            hero_value: "10".into(),
            hero_unit: "%".into(),
            hero_label: String::new(),
            hero_subline: None,
            spark_samples: vec![10.0],
            spark_fixed_100: true,
            meta: [
                (String::new(), String::new(), String::new()),
                (String::new(), String::new(), String::new()),
                (String::new(), String::new(), String::new()),
            ],
            section_title: String::new(),
            col1_header: String::new(),
            col2_header: None,
            rows: vec![],
            rest_summary: None,
            rest_secondary: None,
            cta_text: None,
            footer_primary_label: String::new(),
            footer_primary_tab: ActiveTab::System,
            footer_primary_sort: None,
            footer_secondary_label: String::new(),
            footer_secondary_tab: ActiveTab::Sessions,
            light_taskbar: false,
        };
        cache[HoverKind::Power.cache_idx()] = Some(mk(HoverKind::Power, "Power"));
        cache[HoverKind::Cpu.cache_idx()] = Some(mk(HoverKind::Cpu, "CPU"));
        cache[HoverKind::Net.cache_idx()] = Some(mk(HoverKind::Net, "Net"));

        // Direct O(1) Frame-0 lookup succeeds for every populated kind without overwriting siblings.
        assert_eq!(cache[HoverKind::Power.cache_idx()].as_ref().unwrap().title, "Power");
        assert_eq!(cache[HoverKind::Cpu.cache_idx()].as_ref().unwrap().title, "CPU");
        assert_eq!(cache[HoverKind::Net.cache_idx()].as_ref().unwrap().title, "Net");
        assert!(cache[HoverKind::Gpu.cache_idx()].is_none());
        assert_eq!(cache.len(), 6);
    }

    #[test]
    fn strip_handle_reports_fatal_init_failure_for_egui_fallback() {
        let ctx = egui::Context::default();
        let healthy = TaskbarStripHandle::new_for_test_with_failed(false, ctx.clone());
        assert!(!healthy.has_failed());
        let failed = TaskbarStripHandle::new_for_test_with_failed(true, ctx.clone());
        assert!(failed.has_failed());

        // Signal helper flips failed flag cleanly even with null flyout HWND.
        let flag = AtomicBool::new(false);
        let null_hwnd = AtomicIsize::new(0);
        signal_strip_init_failed(&flag, &null_hwnd, &ctx);
        assert!(flag.load(Ordering::Acquire));
    }

    #[test]
    fn controlled_reattach_destroy_does_not_retrigger_ncdestroy_loop_while_external_destroy_heals() {
        let _com = ComStaGuard::init();
        let renderer = StripRenderer::new().expect("StripRenderer::new");
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
        unsafe {
            register_strip_classes(hinst);
        }
        let shared = Arc::new(Mutex::new(StripShared {
            snapshot: StripSnapshot::default(),
            hover_cache: std::array::from_fn(|_| None),
            hover_wake_cb: None,
            config: StripHostConfig::default(),
            commands: VecDeque::new(),
        }));
        let strip_hwnd_out = Arc::new(AtomicIsize::new(0));
        let state = Box::new(RefCell::new(StripWinState {
            shared,
            strip_hwnd_out: Arc::clone(&strip_hwnd_out),
            flyout_hwnd: Arc::new(AtomicIsize::new(0)),
            flyout_open: Arc::new(AtomicBool::new(false)),
            hover_kind_out: Arc::new(AtomicU8::new(0)),
            displayed_offset_out: Arc::new(AtomicI32::new(i32::MIN)),
            shutdown: Arc::new(AtomicBool::new(false)),
            egui_ctx: egui::Context::default(),
            hinst,
            renderer,
            hover_renderer: None,
            self_cell_ptr: std::ptr::null(),
            watcher_hwnd: HWND::default(),
            hwnd: HWND::default(),
            hover_hwnd: HWND::default(),
            parent_hwnd: HWND::default(),
            hcur_arrow: HCURSOR::default(),
            hcur_hand: HCURSOR::default(),
            secondary: false,
            visible: false,
            win_light: false,
            msg_taskbar_created: 0,
            pills: Vec::new(),
            w_px: 0,
            h_px: 0,
            tb_h_dip: 48.0,
            scale_factor: 1.0,
            last_tb_sig: (0, 0, 0, 0, 0, 0, false),
            last_child_pos: (i32::MIN, i32::MIN),
            last_hover_rect: (0, 0, 0, 0),
            hover_idx: None,
            pending_hover_idx: None,
            active_hover_kind: None,
            active_hover_pill_idx: None,
            hover_card_visible: false,
            hover_tracking_leave: false,
            hover_hit_target: HoverHitTarget::None,
            last_hover_layout: None,
            last_hover_snap: None,
            tracking_leave: false,
            pressing: false,
            dragging: false,
            drag_start_x: 0,
            drag_start_offset: 0,
            need_reattach: false,
            reattaching: false,
            reattach_is_config_change: false,
            reattach_delay_ms: 0,
            last_attach_ok: None,
            rapid_reattach_count: 0,
            backoff_idx: 0,
            boot_settle_until: Instant::now() + BOOT_SETTLE_DURATION,
            watch_interval_ms: 0,
            invisible_strikes: 0,
            last_present_failed: false,
            menu_open: false,
            pending_shutdown: false,
        }));
        let cell_ptr: *const RefCell<StripWinState> = &*state;
        state.borrow_mut().self_cell_ptr = cell_ptr;

        let dummy_parent = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Strom-Widget Test Parent"),
                WS_POPUP,
                0,
                0,
                400,
                48,
                HWND::default(),
                None,
                hinst,
                None,
            )
            .expect("dummy parent hwnd")
        };
        let watcher = unsafe { create_watcher_window(hinst, cell_ptr) };
        assert!(!watcher.0.is_null());
        state.borrow_mut().watcher_hwnd = watcher;
        state.borrow_mut().parent_hwnd = dummy_parent;

        // Scenario A: controlled reattach tears down old strip via `std::mem::take(&mut st.hwnd)`
        // + `DestroyWindow(old_strip)` — WM_NCDESTROY MUST NOT re-arm `need_reattach`!
        let strip_a = unsafe { create_strip_child(dummy_parent, hinst, cell_ptr) };
        assert!(!strip_a.0.is_null());
        let strip_a_style = unsafe {
            GetWindowLongPtrW(strip_a, windows::Win32::UI::WindowsAndMessaging::GWL_STYLE) as u32
        };
        assert_eq!(
            strip_a_style & windows::Win32::UI::WindowsAndMessaging::WS_VISIBLE.0,
            0,
            "strip child must start hidden (no WS_VISIBLE) until positioned and rendered to avoid (0,0) 160x48 flash"
        );
        state.borrow_mut().hwnd = strip_a;
        strip_hwnd_out.store(strip_a.0 as isize, Ordering::Release);

        let old_strip = {
            let mut st = state.borrow_mut();
            st.need_reattach = false;
            st.reattaching = true;
            std::mem::take(&mut st.hwnd)
        };
        unsafe {
            let _ = DestroyWindow(old_strip);
        }
        state.borrow_mut().reattaching = false;
        assert!(
            !state.borrow().need_reattach,
            "controlled reattach DestroyWindow must NOT set need_reattach=true (reattach death loop!)"
        );

        // Scenario B: unexpected external destroy (Explorer crash) while `st.hwnd == strip_b`
        // MUST trigger self-healing (`need_reattach == true`) and clear `st.hwnd` + `strip_hwnd_out`.
        let strip_b = unsafe { create_strip_child(dummy_parent, hinst, cell_ptr) };
        assert!(!strip_b.0.is_null());
        state.borrow_mut().hwnd = strip_b;
        state.borrow_mut().need_reattach = false;
        strip_hwnd_out.store(strip_b.0 as isize, Ordering::Release);
        unsafe {
            let _ = DestroyWindow(strip_b);
        }
        assert!(
            state.borrow().need_reattach,
            "unexpected external DestroyWindow must still trigger self-healing reattach"
        );
        assert!(state.borrow().hwnd.0.is_null());
        assert_eq!(strip_hwnd_out.load(Ordering::Acquire), 0);

        // Cleanup
        state.borrow_mut().pending_shutdown = true;
        unsafe {
            let _ = DestroyWindow(watcher);
            let _ = DestroyWindow(dummy_parent);
        }
    }

    #[test]
    fn reattach_ncdestroy_and_cooldown_guards_prevent_spin_loops() {
        // Only external destroy of the active strip while running may re-arm reattach.
        assert!(should_reattach_on_ncdestroy(true, false, false, false));
        assert!(!should_reattach_on_ncdestroy(false, false, false, false));
        assert!(!should_reattach_on_ncdestroy(true, true, false, false));
        assert!(!should_reattach_on_ncdestroy(true, false, true, false));
        assert!(!should_reattach_on_ncdestroy(true, false, false, true));

        // Rapid consecutive reattaches back off exponentially up to 2000 ms.
        assert_eq!(compute_reattach_cooldown_ms(None, 0, false), (0, 0));
        assert_eq!(compute_reattach_cooldown_ms(Some(5_000), 3, false), (0, 0));
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 0, false), (250, 1));
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 1, false), (500, 2));
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 2, false), (1000, 3));
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 3, false), (2000, 4));
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 99, false), (2000, 100));
        // Explicit user display-switch config change stays immediate.
        assert_eq!(compute_reattach_cooldown_ms(Some(10), 3, true), (0, 0));
    }
}
