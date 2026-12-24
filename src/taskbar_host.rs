//! Dedicated Win32 `WS_CHILD | WS_EX_LAYERED` taskbar strip host running on its own thread
//! (`"taskbar-strip"`).
//!
//! Architecture (strictly documented Microsoft Win32 APIs, clean-room MIT):
//! - Child window inside `Shell_TrayWnd` or `Shell_SecondaryTrayWnd` so Windows Explorer manages
//!   taskbar Z-order, fullscreen covering, and auto-hide natively with zero OpenGL wakeups.
//! - Calls `AttachThreadInput(our_tid, shell_tid, FALSE)` immediately after creation so Explorer
//!   and our thread never share an input queue (prevents UIPI freezes).
//! - Renders through `StripRenderer` (Software Direct2D + DirectWrite Grayscale + premultiplied
//!   BGRA) and commits via `UpdateLayeredWindow(..., ULW_ALPHA)`.
//! - Handles `WM_MOUSEACTIVATE` -> `MA_NOACTIVATE`, hover tracking, smooth horizontal dragging,
//!   per-pill clicks to open the matching `egui` flyout tab, native Win32 right-click menu,
//!   `SystemUsesLightTheme` live sync, and `TaskbarCreated` Explorer-restart recovery.

use crate::i18n::t;
use crate::strip_layout::{hit_test_pill, LayoutPill, StripSnapshot};
use crate::strip_render::{RenderOutcome, StripRenderer};
use crate::taskbar::{query_taskbar_geometry, resolve_tray_hwnd};
use crate::ActiveTab;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{BLENDFUNCTION, AC_SRC_ALPHA, AC_SRC_OVER, HDC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClassNameW, GetCursorPos, GetWindow,
    GetWindowLongPtrW, GetWindowThreadProcessId, IsWindow, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowPos, ShowWindow, TrackPopupMenuEx, TranslateMessage, UpdateLayeredWindow,
    CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GW_HWNDPREV, HWND_TOP, IDC_HAND, MA_NOACTIVATE,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, MSGFLT_ALLOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WM_APP, WM_CLOSE, WM_DESTROY,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY, WM_NULL,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSEXW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOPARENTNOTIFY, WS_VISIBLE,
};

pub const STRIP_CLASS_NAME: PCWSTR = w!("StromWidgetTaskbarStrip");

const WM_APP_SYNC: u32 = WM_APP + 101;
const WM_APP_CONFIG: u32 = WM_APP + 102;
const WM_APP_SHUTDOWN: u32 = WM_APP + 103;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_CANCELMODE: u32 = 0x001F;
const WM_CAPTURECHANGED: u32 = 0x0215;
const TIMER_WATCH_ID: usize = 1;
const TIMER_WATCH_MS: u32 = 2000;
const DRAG_THRESHOLD_PX: i32 = 5;

// Context menu command IDs
const CMD_OPEN: u32 = 1001;
const CMD_PRESET_ALL: u32 = 1002;
const CMD_PRESET_COMPACT: u32 = 1003;
const CMD_PRESET_MINIMAL: u32 = 1004;
const CMD_SETTINGS: u32 = 1005;
const CMD_GOODNIGHT: u32 = 1006;
const CMD_QUIT: u32 = 1007;

#[derive(Debug, Clone)]
pub enum StripCommand {
    OpenOrToggleTab(ActiveTab),
    OffsetChanged(i32),
    ApplyPreset(&'static str),
    TriggerGoodNight,
    Quit,
}

#[derive(Debug, Clone)]
pub struct StripHostConfig {
    pub visible: bool,
    pub secondary: bool,
    pub offset_x: i32,
    pub theme_mode: String, // "auto" | "dark" | "light"
    pub preset_active: Option<&'static str>,
}

impl Default for StripHostConfig {
    fn default() -> Self {
        Self {
            visible: true,
            secondary: false,
            offset_x: 0,
            theme_mode: "auto".to_string(),
            preset_active: Some("all"),
        }
    }
}

struct StripShared {
    snapshot: StripSnapshot,
    config: StripHostConfig,
    commands: VecDeque<StripCommand>,
}

/// Thread-safe handle held by `StromWidgetApp` and the background sampler thread.
#[derive(Clone)]
pub struct TaskbarStripHandle {
    shared: Arc<Mutex<StripShared>>,
    strip_hwnd: Arc<AtomicIsize>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: egui::Context,
}

impl TaskbarStripHandle {
    pub fn spawn(initial_cfg: StripHostConfig, egui_ctx: egui::Context) -> Self {
        let shared = Arc::new(Mutex::new(StripShared {
            snapshot: StripSnapshot::default(),
            config: initial_cfg,
            commands: VecDeque::new(),
        }));
        let strip_hwnd = Arc::new(AtomicIsize::new(0));
        let flyout_hwnd = Arc::new(AtomicIsize::new(0));
        let flyout_open = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));

        let shared_bg = Arc::clone(&shared);
        let strip_bg = Arc::clone(&strip_hwnd);
        let flyout_bg = Arc::clone(&flyout_hwnd);
        let flyout_open_bg = Arc::clone(&flyout_open);
        let shutdown_bg = Arc::clone(&shutdown);
        let ctx_bg = egui_ctx.clone();

        let _ = std::thread::Builder::new()
            .name("taskbar-strip".into())
            .spawn(move || {
                run_strip_thread(
                    shared_bg,
                    strip_bg,
                    flyout_bg,
                    flyout_open_bg,
                    shutdown_bg,
                    ctx_bg,
                );
            });

        Self {
            shared,
            strip_hwnd,
            flyout_hwnd,
            flyout_open,
            shutdown,
            egui_ctx,
        }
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
        let raw = self.strip_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SYNC, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn update_config(&self, cfg: StripHostConfig) {
        {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            g.config = cfg;
        }
        let raw = self.strip_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_CONFIG, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn drain_commands(&self) -> Vec<StripCommand> {
        let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        g.commands.drain(..).collect()
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Release);
        let raw = self.strip_hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_APP_SHUTDOWN, WPARAM(0), LPARAM(0));
            }
        }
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

struct StripWinState {
    shared: Arc<Mutex<StripShared>>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    egui_ctx: egui::Context,
    renderer: StripRenderer,
    hwnd: HWND,
    parent_hwnd: HWND,
    secondary: bool,
    visible: bool,
    win_light: bool,
    msg_taskbar_created: u32,
    pills: Vec<LayoutPill>,
    w_px: i32,
    h_px: i32,
    tb_h_dip: f32,
    scale_factor: f32,
    last_tb_sig: (i32, i32, i32, i32, i32, i32),
    last_child_pos: (i32, i32),
    hover_idx: Option<usize>,
    tracking_leave: bool,
    pressing: bool,
    dragging: bool,
    drag_start_x: i32,
    drag_start_offset: i32,
    need_reattach: bool,
    menu_open: bool,
    pending_shutdown: bool,
}

fn push_cmd_and_wake_ctx(
    shared: &Arc<Mutex<StripShared>>,
    flyout_hwnd: &Arc<AtomicIsize>,
    flyout_open: &Arc<AtomicBool>,
    egui_ctx: &egui::Context,
    cmd: StripCommand,
    want_show_flyout: bool,
) {
    {
        let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
        g.commands.push_back(cmd);
    }
    // Only show/focus the flyout when opening — never re-show or steal focus while closing!
    if want_show_flyout && !flyout_open.load(Ordering::Acquire) {
        let fraw = flyout_hwnd.load(Ordering::Acquire);
        if fraw != 0 {
            let fhwnd = HWND(fraw as *mut _);
            unsafe {
                let _ = ShowWindow(fhwnd, SW_SHOW);
                let _ = SetForegroundWindow(fhwnd);
            }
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
    let preset_active = {
        let g = shared.lock().unwrap_or_else(|e| e.into_inner());
        g.config.preset_active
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
        t("All-in-One (Power + CPU/RAM/GPU/Netz)", "All-in-One (Power + CPU/RAM/GPU/Net)"),
        preset_active == Some("all"),
    );
    add_item(
        CMD_PRESET_COMPACT,
        t("Kompakt (ohne GPU)", "Compact (no GPU)"),
        preset_active == Some("compact"),
    );
    add_item(
        CMD_PRESET_MINIMAL,
        t("Minimal Power (nur Watt & ct/h)", "Minimal Power (W & cost)"),
        preset_active == Some("minimal"),
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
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

/// Raises `hwnd` to `HWND_TOP` if Explorer's Win11 XAML taskbar surface sits above it in sibling
/// Z-order, avoiding Z-order ping-pong with other third-party taskbar child widgets.
unsafe fn ensure_above_xaml_bridge(hwnd: HWND) {
    let mut cur = GetWindow(hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut buf = [0u16; 96];
    let mut steps = 0;
    while !cur.0.is_null() && steps < 16 {
        let len = (GetClassNameW(cur, &mut buf).max(0) as usize).min(buf.len());
        if len > 0 {
            let cls = String::from_utf16_lossy(&buf[..len]);
            if cls == "Windows.UI.Composition.DesktopWindowContentBridge" {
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

    fn compute_child_x(&self, tb_left: i32, tb_right: i32, tray_left: i32, offset_x: i32) -> i32 {
        let sf = self.scale_factor.clamp(1.0, 4.0);
        let offset_px = (offset_x as f32 * sf).round() as i32;
        let gap_px = (8.0 * sf).round() as i32;
        let min_x = (40.0 * sf).round() as i32;
        let max_x = ((tb_right - tb_left) - self.w_px - (12.0 * sf).round() as i32).max(min_x);
        ((tray_left - tb_left) - gap_px + offset_px - self.w_px).clamp(min_x, max_x)
    }

    fn render_and_present(&mut self, force: bool) {
        let (mut snap, cfg) = {
            let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            (g.snapshot.clone(), g.config.clone())
        };
        if cfg.secondary != self.secondary {
            self.secondary = cfg.secondary;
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
        let sf = tb.scale_factor.clamp(1.0, 4.0);
        let tb_h_dip = (tb.height() as f32 / sf).clamp(36.0, 72.0);
        let tb_sig = (
            tb.taskbar_left,
            tb.taskbar_top,
            tb.taskbar_right,
            tb.taskbar_bottom,
            tb.tray_left,
            (sf * 100.0) as i32,
        );
        self.scale_factor = sf;
        self.tb_h_dip = tb_h_dip;

        snap.light_taskbar = resolve_is_light(&cfg.theme_mode, self.win_light);
        let geometry_changed = tb_sig != self.last_tb_sig || force;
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

        let child_x = self.compute_child_x(tb.taskbar_left, tb.taskbar_right, tb.tray_left, cfg.offset_x);
        let tb_h_px = tb.height().max(h_px);
        let child_y = ((tb_h_px - h_px) / 2).max(0);
        let pos_changed = self.last_child_pos != (child_x, child_y);

        unsafe {
            if !self.visible || geometry_changed || prev_w != w_px || prev_h != h_px || pos_changed {
                let size_flag = if prev_w == w_px && prev_h == h_px {
                    SWP_NOSIZE
                } else {
                    windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
                };
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    child_x,
                    child_y,
                    w_px,
                    h_px,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | size_flag,
                );
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                self.last_child_pos = (child_x, child_y);
                self.visible = true;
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
                if let Err(_e) = UpdateLayeredWindow(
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
                    #[cfg(debug_assertions)]
                    eprintln!("Strom-Widget UpdateLayeredWindow failed: {_e}");
                }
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

unsafe fn register_strip_class(hinst: HINSTANCE) -> u16 {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(strip_wnd_proc),
        hInstance: hinst,
        hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
        lpszClassName: STRIP_CLASS_NAME,
        ..Default::default()
    };
    let atom = RegisterClassExW(&wc);
    #[cfg(debug_assertions)]
    if atom == 0 {
        eprintln!(
            "Strom-Widget RegisterClassExW failed: {:?}",
            windows::Win32::Foundation::GetLastError()
        );
    }
    atom
}

unsafe fn create_strip_child(parent_hwnd: HWND, hinst: HINSTANCE, state_ptr: *mut StripWinState) -> HWND {
    let style = WS_CHILD | WS_CLIPSIBLINGS | WS_VISIBLE;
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
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_NCCREATE {
        let cs = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
        if !cs.is_null() {
            windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (*cs).lpCreateParams as isize,
            );
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut StripWinState;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    // Handle WM_RBUTTONUP without keeping a `&mut StripWinState` live across TrackPopupMenuEx.
    if msg == WM_RBUTTONUP {
        let (menu_open, shared, flyout_hwnd, flyout_open, egui_ctx) = {
            let st = &mut *state_ptr;
            if st.menu_open {
                return LRESULT(0);
            }
            st.menu_open = true;
            st.pressing = false;
            st.dragging = false;
            (
                true,
                Arc::clone(&st.shared),
                Arc::clone(&st.flyout_hwnd),
                Arc::clone(&st.flyout_open),
                st.egui_ctx.clone(),
            )
        };
        let _ = menu_open;
        run_context_menu_unborrowed(hwnd, shared, flyout_hwnd, flyout_open, egui_ctx);
        let should_destroy = {
            let cur_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut StripWinState;
            if !cur_ptr.is_null() {
                let st = &mut *cur_ptr;
                st.menu_open = false;
                let p = st.pending_shutdown;
                st.pending_shutdown = false;
                p
            } else {
                false
            }
        };
        if should_destroy {
            let _ = KillTimer(hwnd, TIMER_WATCH_ID);
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
        }
        return LRESULT(0);
    }

    let st = &mut *state_ptr;

    if st.msg_taskbar_created != 0 && msg == st.msg_taskbar_created {
        st.need_reattach = true;
        return LRESULT(0);
    }

    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if let Ok(cur) = LoadCursorW(None, IDC_HAND) {
                let _ = SetCursor(cur);
            }
            LRESULT(1)
        }
        WM_APP_SYNC | WM_APP_CONFIG => {
            if !st.menu_open {
                st.render_and_present(msg == WM_APP_CONFIG);
            }
            LRESULT(0)
        }
        WM_APP_SHUTDOWN | WM_CLOSE => {
            if st.menu_open {
                st.pending_shutdown = true;
                return LRESULT(0);
            }
            let _ = KillTimer(hwnd, TIMER_WATCH_ID);
            let _ = DestroyWindow(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            let next_light = read_windows_taskbar_is_light();
            if next_light != st.win_light {
                st.win_light = next_light;
                if !st.menu_open {
                    st.render_and_present(true);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_WATCH_ID && !st.menu_open {
                if st.parent_hwnd.0.is_null() || !IsWindow(st.parent_hwnd).as_bool() {
                    st.need_reattach = true;
                } else {
                    let next_light = read_windows_taskbar_is_light();
                    if next_light != st.win_light {
                        st.win_light = next_light;
                        st.render_and_present(true);
                    } else {
                        st.render_and_present(false);
                    }
                    if st.visible {
                        ensure_above_xaml_bridge(hwnd);
                    }
                }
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
                }
                if st.dragging {
                    let sf = st.scale_factor.clamp(1.0, 4.0);
                    let delta_dip = (dx_px as f32 / sf).round() as i32;
                    let next_ofs = st.drag_start_offset + delta_dip;
                    let mut clamped_ofs = next_ofs;
                    if let Some(tb) = query_taskbar_geometry(st.secondary) {
                        let gap_px = (8.0 * sf).round() as i32;
                        let min_x = (40.0 * sf).round() as i32;
                        let max_x = ((tb.taskbar_right - tb.taskbar_left)
                            - st.w_px
                            - (12.0 * sf).round() as i32)
                            .max(min_x);
                        let raw_x = (tb.tray_left - tb.taskbar_left)
                            - gap_px
                            + (next_ofs as f32 * sf).round() as i32
                            - st.w_px;
                        let cx = raw_x.clamp(min_x, max_x);
                        clamped_ofs = (((cx + st.w_px + gap_px) - (tb.tray_left - tb.taskbar_left))
                            as f32
                            / sf)
                            .round() as i32;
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
                    }
                    {
                        let mut g = st.shared.lock().unwrap_or_else(|e| e.into_inner());
                        g.config.offset_x = clamped_ofs;
                    }
                }
                return LRESULT(0);
            }
            let sf = st.scale_factor.clamp(1.0, 4.0);
            let next_hover = hit_test_pill(x_px / sf, y_px / sf, &st.pills, st.tb_h_dip).map(|(i, _)| i);
            if next_hover != st.hover_idx {
                st.hover_idx = next_hover;
                st.render_and_present(false);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.tracking_leave = false;
            if st.hover_idx.is_some() {
                st.hover_idx = None;
                st.render_and_present(false);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            st.pressing = true;
            st.dragging = false;
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            st.drag_start_x = pt.x;
            st.drag_start_offset = {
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
                let target = hit_test_pill(x_px / sf, y_px / sf, &st.pills, st.tb_h_dip)
                    .map(|(_, t)| t)
                    .unwrap_or(ActiveTab::Live);
                st.push_cmd_and_wake(StripCommand::OpenOrToggleTab(target), true);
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
            let _ = KillTimer(hwnd, TIMER_WATCH_ID);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            if st.hwnd == hwnd {
                st.hwnd = HWND::default();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_strip_thread(
    shared: Arc<Mutex<StripShared>>,
    strip_hwnd_out: Arc<AtomicIsize>,
    flyout_hwnd: Arc<AtomicIsize>,
    flyout_open: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: egui::Context,
) {
    let renderer = match StripRenderer::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Strom-Widget native strip renderer init failed: {e}");
            return;
        }
    };

    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None).unwrap_or_default().into() };
    unsafe {
        register_strip_class(hinst);
    }
    let msg_taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let init_secondary = {
        let g = shared.lock().unwrap_or_else(|e| e.into_inner());
        g.config.secondary
    };

    let mut state = Box::new(StripWinState {
        shared,
        flyout_hwnd,
        flyout_open,
        egui_ctx,
        renderer,
        hwnd: HWND::default(),
        parent_hwnd: HWND::default(),
        secondary: init_secondary,
        visible: false,
        win_light: read_windows_taskbar_is_light(),
        msg_taskbar_created,
        pills: Vec::new(),
        w_px: 0,
        h_px: 0,
        tb_h_dip: 48.0,
        scale_factor: 1.0,
        last_tb_sig: (0, 0, 0, 0, 0, 0),
        last_child_pos: (i32::MIN, i32::MIN),
        hover_idx: None,
        tracking_leave: false,
        pressing: false,
        dragging: false,
        drag_start_x: 0,
        drag_start_offset: 0,
        need_reattach: true,
        menu_open: false,
        pending_shutdown: false,
    });

    while !shutdown.load(Ordering::Acquire) {
        if state.need_reattach {
            state.need_reattach = false;
            unsafe {
                if !state.hwnd.0.is_null() {
                    strip_hwnd_out.store(0, Ordering::Release);
                    let _ = KillTimer(state.hwnd, TIMER_WATCH_ID);
                    let _ = DestroyWindow(state.hwnd);
                    state.hwnd = HWND::default();
                }
            }
            let parent = resolve_tray_hwnd(state.secondary);
            if parent.0.is_null() {
                std::thread::sleep(std::time::Duration::from_millis(500));
                state.need_reattach = true;
                continue;
            }
            state.parent_hwnd = parent;
            state.visible = false;
            state.last_tb_sig = (0, 0, 0, 0, 0, 0);
            state.last_child_pos = (i32::MIN, i32::MIN);
            let raw_ptr: *mut StripWinState = &mut *state;
            let hwnd = unsafe { create_strip_child(parent, hinst, raw_ptr) };
            if hwnd.0.is_null() {
                std::thread::sleep(std::time::Duration::from_millis(500));
                state.need_reattach = true;
                continue;
            }
            state.hwnd = hwnd;
            strip_hwnd_out.store(hwnd.0 as isize, Ordering::Release);
            unsafe {
                if msg_taskbar_created != 0 {
                    let _ = ChangeWindowMessageFilterEx(hwnd, msg_taskbar_created, MSGFLT_ALLOW, None);
                }
                let _ = SetTimer(hwnd, TIMER_WATCH_ID, TIMER_WATCH_MS, None);
            }
            state.render_and_present(true);
        }

        // Standard Win32 message loop for the strip window.
        let mut msg = MSG::default();
        unsafe {
            while windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, HWND::default(), 0, 0)
                .as_bool()
            {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if state.need_reattach || shutdown.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }

    strip_hwnd_out.store(0, Ordering::Release);
    if !state.hwnd.0.is_null() && unsafe { IsWindow(state.hwnd).as_bool() } {
        unsafe {
            let _ = KillTimer(state.hwnd, TIMER_WATCH_ID);
            let _ = DestroyWindow(state.hwnd);
        }
    }
}
