//! Notices when Windows shuts down, restarts, signs out or goes to sleep, so the session is not
//! later listed as "ended unexpectedly" and does not run on through the night.
//!
//! Windows sends `WM_ENDSESSION` to every top-level window just before it ends the process.
//! A hidden window on its own thread answers it by writing a small marker file (reason and
//! time). Finishing the session itself waits for the next start, where `SessionManager`
//! reads the marker: after `WM_ENDSESSION` the process may be ended at any moment, and the
//! session lives on the UI thread.
//!
//! Sleep (`WM_POWERBROADCAST` / `PBT_APMSUSPEND`) writes the same marker, in case the PC never
//! wakes up again, and notes the time for the UI thread: after waking, it sees the gap since its
//! last sample and closes the session as it was before sleep (`after_suspend`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;
use windows::core::GUID;

/// Official Win32 `GUID_CONSOLE_DISPLAY_STATE` (`{6FE69556-704A-47A0-8F24-C28D936FDA47}`).
const GUID_CONSOLE_DISPLAY_STATE: GUID =
    GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

pub const DISPLAY_OFF: u8 = 0;
pub const DISPLAY_ON: u8 = 1;
pub const DISPLAY_DIMMED: u8 = 2;

/// Name of the marker file next to `current.json`.
pub const MARKER_FILE: &str = "session-end.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndKind {
    /// Shut down or restarted (Windows does not say which).
    Shutdown,
    SignOut,
    /// Went to sleep or hibernation.
    Sleep,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EndMarker {
    pub kind: EndKind,
    /// When Windows announced the end (ms since the epoch).
    pub t: u64,
}

static MARKER_PATH: OnceLock<PathBuf> = OnceLock::new();
/// When Windows announced sleep (ms), 0 = not announced.
static SUSPENDED_AT: AtomicU64 = AtomicU64::new(0);
/// Console display DPMS state: 0 = Off, 1 = On, 2 = Dimmed.
static DISPLAY_STATE: AtomicU8 = AtomicU8::new(DISPLAY_ON);
/// Whether `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)` succeeded.
static DPMS_REGISTERED: AtomicBool = AtomicBool::new(false);

/// Current Windows console display DPMS state (`0` = Off, `1` = On, `2` = Dimmed).
pub fn display_power_state() -> u8 {
    DISPLAY_STATE.load(Ordering::Acquire)
}

/// True when Windows DPMS power-setting notifications are actively registered.
pub fn dpms_active() -> bool {
    DPMS_REGISTERED.load(Ordering::Acquire)
}

/// Pure helper mapping DPMS state (or `GetLastInputInfo` idle fallback) to a monitor power multiplier.
pub fn monitor_power_factor_for(
    monitors_off_after_idle: bool,
    dpms_registered: bool,
    display_state: u8,
    idle_secs: u64,
) -> f64 {
    if !monitors_off_after_idle {
        return 1.0;
    }
    if dpms_registered {
        match display_state {
            DISPLAY_OFF => 0.0,
            DISPLAY_DIMMED => 0.5,
            _ => 1.0,
        }
    } else if idle_secs < 600 {
        1.0
    } else {
        0.0
    }
}

/// Effective monitor power multiplier (`0.0` = Off, `0.5` = Dimmed, `1.0` = On).
/// Uses true DPMS (`GUID_CONSOLE_DISPLAY_STATE`) when registered, falling back to `idle_secs < 600`.
pub fn monitor_power_factor(monitors_off_after_idle: bool, idle_secs: u64) -> f64 {
    monitor_power_factor_for(
        monitors_off_after_idle,
        dpms_active(),
        display_power_state(),
        idle_secs,
    )
}

pub(crate) fn parse_display_power_state(guid: GUID, data: &[u8]) -> Option<u8> {
    if guid != GUID_CONSOLE_DISPLAY_STATE || data.len() < 4 {
        return None;
    }
    let val = u32::from_ne_bytes([data[0], data[1], data[2], data[3]]);
    match val {
        0 => Some(DISPLAY_OFF),
        1 => Some(DISPLAY_ON),
        2 => Some(DISPLAY_DIMMED),
        _ => None,
    }
}

/// Starts the watcher thread; `marker` is where the marker file goes.
pub fn spawn_watcher(marker: PathBuf) {
    if MARKER_PATH.set(marker).is_err() {
        return; // already running
    }
    let _ = std::thread::Builder::new().name("end-session".into()).spawn(|| unsafe { run() });
}

unsafe fn run() {
    use windows::core::w;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Power::{
        RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, RegisterClassW,
        DEVICE_NOTIFY_WINDOW_HANDLE, MSG, WINDOW_EX_STYLE, WNDCLASSW, WS_POPUP,
    };

    let Ok(module) = GetModuleHandleW(None) else { return };
    let class = w!("StromWidgetEndSession");
    let wc = WNDCLASSW { lpfnWndProc: Some(wnd_proc), hInstance: module.into(), lpszClassName: class, ..Default::default() };
    RegisterClassW(&wc);
    // A real top-level window that is never shown: message-only windows (HWND_MESSAGE) do not
    // get the end-of-session broadcast or power-setting notifications.
    let Ok(hwnd) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class,
        w!("Strom-Widget end session"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        module,
        None,
    ) else {
        return;
    };

    let power_notify = RegisterPowerSettingNotification(
        HANDLE(hwnd.0),
        &GUID_CONSOLE_DISPLAY_STATE,
        DEVICE_NOTIFY_WINDOW_HANDLE,
    )
    .ok();
    if power_notify.is_some() {
        DPMS_REGISTERED.store(true, Ordering::Release);
    }

    // Blocks until a message arrives: no wakeups while nothing happens.
    // GetMessageW returns > 0 on a message, 0 on WM_QUIT, and -1 on error.
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
        DispatchMessageW(&msg);
    }

    if let Some(handle) = power_notify {
        DPMS_REGISTERED.store(false, Ordering::Release);
        let _ = UnregisterPowerSettingNotification(handle);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::System::Power::POWERBROADCAST_SETTING;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, ENDSESSION_LOGOFF, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE, WM_ENDSESSION,
        WM_POWERBROADCAST, WM_QUERYENDSESSION,
    };
    match msg {
        // Never hold up the shutdown.
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            // wParam = 0: the end was cancelled after all.
            if wparam.0 != 0 {
                let kind = if (lparam.0 as u32) & ENDSESSION_LOGOFF != 0 { EndKind::SignOut } else { EndKind::Shutdown };
                write_marker(kind);
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND => {
                    SUSPENDED_AT.store(crate::session::now_ms(), Ordering::Relaxed);
                    write_marker(EndKind::Sleep);
                }
                PBT_POWERSETTINGCHANGE => {
                    let ptr = lparam.0 as *const POWERBROADCAST_SETTING;
                    if !ptr.is_null() {
                        // Read fields via raw-pointer unaligned loads (no `&*ptr` reference over
                        // the `[u8; 1]` flexible array member, avoiding Stacked/Tree Borrows UB).
                        let power_setting =
                            std::ptr::addr_of!((*ptr).PowerSetting).read_unaligned();
                        let data_len = std::ptr::addr_of!((*ptr).DataLength).read_unaligned();
                        if data_len >= 4 {
                            let data_offset = std::mem::offset_of!(POWERBROADCAST_SETTING, Data);
                            let bytes = (ptr as *const u8)
                                .add(data_offset)
                                .cast::<[u8; 4]>()
                                .read_unaligned();
                            if let Some(state) = parse_display_power_state(power_setting, &bytes) {
                                DISPLAY_STATE.store(state, Ordering::Release);
                            }
                        }
                    }
                }
                _ => {}
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn write_marker(kind: EndKind) {
    use std::io::Write;
    let Some(path) = MARKER_PATH.get() else { return };
    let marker = EndMarker { kind, t: crate::session::now_ms() };
    if let Ok(json) = serde_json::to_vec(&marker) {
        if let Ok(mut f) = std::fs::File::create(path) {
            let _ = f.write_all(&json);
            let _ = f.sync_data();
        }
    }
}

/// Reads and removes the marker. Called once at start, before the session is recovered.
pub fn take_marker(path: &std::path::Path) -> Option<EndMarker> {
    let raw = std::fs::read_to_string(path).ok();
    let _ = std::fs::remove_file(path);
    serde_json::from_str(&raw?).ok()
}

/// Whether the marker belongs to a session that was last saved at `last` (ms). The session
/// is saved every 30 s, so the end comes at most that long after the last save; a marker from
/// another session (e.g. one that was too short to keep) lies outside this window.
pub fn marker_matches(m: &EndMarker, start: u64, last: u64) -> bool {
    m.t >= start && m.t <= last.saturating_add(120_000)
}

/// Samples within this long after the sleep announcement still belong before sleep; a pause
/// in the samples longer than this after it means the PC really slept.
const SLEEP_GRACE_MS: u64 = 30_000;

#[derive(Debug, PartialEq, Eq)]
pub enum AfterSuspend {
    /// Announced, but the samples have not paused yet (the PC is about to sleep).
    Pending,
    /// The samples paused after the announcement: the PC slept and is awake again.
    Slept,
    /// Samples went on well past the announcement: sleep was cancelled or failed.
    DidNotSleep,
}

/// `last` = time of the session's last sample, `now` = the next one.
pub fn after_suspend(suspended_at: u64, last: u64, now: u64) -> AfterSuspend {
    if last > suspended_at.saturating_add(SLEEP_GRACE_MS) {
        AfterSuspend::DidNotSleep
    } else if now.saturating_sub(last) > SLEEP_GRACE_MS {
        AfterSuspend::Slept
    } else {
        AfterSuspend::Pending
    }
}

/// For the UI thread before each sample: true once, right after the PC woke from sleep.
pub fn woke_from_sleep(last: u64, now: u64) -> bool {
    let at = SUSPENDED_AT.load(Ordering::Relaxed);
    if at == 0 {
        return false;
    }
    match after_suspend(at, last, now) {
        AfterSuspend::Pending => false,
        AfterSuspend::Slept => {
            SUSPENDED_AT.store(0, Ordering::Relaxed);
            if let Some(p) = MARKER_PATH.get() {
                let _ = std::fs::remove_file(p);
            }
            true
        }
        AfterSuspend::DidNotSleep => {
            SUSPENDED_AT.store(0, Ordering::Relaxed);
            if let Some(p) = MARKER_PATH.get() {
                let _ = std::fs::remove_file(p);
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_window() {
        let m = EndMarker { kind: EndKind::Shutdown, t: 1_000_000 };
        assert!(marker_matches(&m, 0, 990_000)); // 10 s after the last save
        assert!(!marker_matches(&m, 0, 800_000)); // over 2 min after: from another run
        assert!(!marker_matches(&m, 1_100_000, 1_200_000)); // before this session began
    }

    #[test]
    fn sleep_decision() {
        let at = 1_000_000;
        // Last sample just before or shortly after the announcement, next one hours later.
        assert_eq!(after_suspend(at, at - 1_000, at + 8 * 3_600_000), AfterSuspend::Slept);
        assert_eq!(after_suspend(at, at + 2_000, at + 3_600_000), AfterSuspend::Slept);
        // Still sampling normally around the announcement: not yet.
        assert_eq!(after_suspend(at, at + 2_000, at + 3_800), AfterSuspend::Pending);
        // Samples went on for over half a minute: the PC did not sleep.
        assert_eq!(after_suspend(at, at + 45_000, at + 46_800), AfterSuspend::DidNotSleep);
    }

    #[test]
    fn parse_display_power_state_decodes_dpms_and_rejects_invalid() {
        assert_eq!(
            parse_display_power_state(GUID_CONSOLE_DISPLAY_STATE, &0u32.to_ne_bytes()),
            Some(DISPLAY_OFF)
        );
        assert_eq!(
            parse_display_power_state(GUID_CONSOLE_DISPLAY_STATE, &1u32.to_ne_bytes()),
            Some(DISPLAY_ON)
        );
        assert_eq!(
            parse_display_power_state(GUID_CONSOLE_DISPLAY_STATE, &2u32.to_ne_bytes()),
            Some(DISPLAY_DIMMED)
        );
        assert_eq!(
            parse_display_power_state(GUID_CONSOLE_DISPLAY_STATE, &9u32.to_ne_bytes()),
            None
        );
        assert_eq!(
            parse_display_power_state(GUID_CONSOLE_DISPLAY_STATE, &[1, 0]),
            None
        );
        assert_eq!(
            parse_display_power_state(GUID::from_u128(0x1234), &1u32.to_ne_bytes()),
            None
        );
    }

    #[test]
    fn monitor_power_factor_uses_dpms_and_idle_fallback() {
        // Feature disabled => always 1.0 even if DPMS Off or long idle
        assert_eq!(monitor_power_factor_for(false, true, DISPLAY_OFF, 3600), 1.0);
        // DPMS registered => exact Off / Dimmed / On regardless of keyboard/mouse idle
        assert_eq!(monitor_power_factor_for(true, true, DISPLAY_OFF, 0), 0.0);
        assert_eq!(monitor_power_factor_for(true, true, DISPLAY_DIMMED, 10), 0.5);
        assert_eq!(monitor_power_factor_for(true, true, DISPLAY_ON, 1800), 1.0);
        // Fallback when DPMS registration failed => < 600 s idle
        assert_eq!(monitor_power_factor_for(true, false, DISPLAY_OFF, 599), 1.0);
        assert_eq!(monitor_power_factor_for(true, false, DISPLAY_ON, 600), 0.0);
    }
}
