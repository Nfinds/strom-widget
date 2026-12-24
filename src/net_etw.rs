//! Clean-room real-time ETW per-process TCP/UDP network byte monitor (optional Admin mode only).
//!
//! - Uses Windows 8+ `EVENT_TRACE_SYSTEM_LOGGER_MODE` with our own session name
//!   (`"StromWidgetNetEtw"`), so it never hijacks `"NT Kernel Logger"` or collides with Argus/WPR.
//! - Allocates only `2..4` x `16 KiB` kernel buffers (`32..64 KiB` total).
//! - Returns `None` immediately when `!elevation::is_elevated()` (zero threads, zero RAM in
//!   default Zero-Admin mode).
//! - Clean teardown in `Drop` guarantees no orphaned ETW session survives exit.

use crate::elevation;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, OpenTraceW, ProcessTrace, CONTROLTRACE_HANDLE, EVENT_RECORD,
    EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_NETWORK_TCPIP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EVENT_TRACE_SYSTEM_LOGGER_MODE,
    PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    StartTraceW, WNODE_FLAG_TRACED_GUID,
};

const SESSION_NAME: &str = "StromWidgetNetEtw";

/// Documented Microsoft Kernel Network MOF event provider GUIDs (`ntkernel.mof`).
pub const TCPIP_PROVIDER_GUID: GUID = GUID::from_u128(0x9a280ac0_c8e0_11d1_84e2_00c04fb998a2);
pub const UDPIP_PROVIDER_GUID: GUID = GUID::from_u128(0xbf3a50c5_a9c9_4988_a005_2df0b7c80f80);

const INVALID_PROCESSTRACE_HANDLE: u64 = u64::MAX;

/// Pure, unit-testable parser for documented Microsoft `TcpIp`/`UdpIp` MOF send/recv events.
/// Returns `(pid, bytes, is_recv)`.
pub(crate) fn parse_etw_net_event(
    provider_guid: &GUID,
    opcode: u8,
    user_data: &[u8],
) -> Option<(u32, u64, bool)> {
    if *provider_guid != TCPIP_PROVIDER_GUID && *provider_guid != UDPIP_PROVIDER_GUID {
        return None;
    }
    let is_recv = match opcode {
        10 | 26 => false, // Send IPv4 / Send IPv6
        11 | 27 => true,  // Recv IPv4 / Recv IPv6
        _ => return None,
    };
    if user_data.len() < 8 {
        return None;
    }
    let pid = u32::from_ne_bytes([user_data[0], user_data[1], user_data[2], user_data[3]]);
    let size = u32::from_ne_bytes([user_data[4], user_data[5], user_data[6], user_data[7]]) as u64;
    if pid == 0 || size == 0 {
        return None;
    }
    Some((pid, size, is_recv))
}

struct EtwAccum {
    by_pid: Mutex<HashMap<u32, (u64, u64)>>, // pid -> (recv_bytes, send_bytes)
}

unsafe extern "system" fn net_event_callback(record: *mut EVENT_RECORD) {
    if record.is_null() {
        return;
    }
    let rec = &*record;
    if rec.UserContext.is_null() || rec.UserData.is_null() || rec.UserDataLength < 8 {
        return;
    }
    let data = std::slice::from_raw_parts(rec.UserData.cast::<u8>(), rec.UserDataLength as usize);
    let Some((pid, bytes, is_recv)) = parse_etw_net_event(
        &rec.EventHeader.ProviderId,
        rec.EventHeader.EventDescriptor.Opcode,
        data,
    ) else {
        return;
    };
    let accum = &*(rec.UserContext as *const EtwAccum);
    if let Ok(mut map) = accum.by_pid.lock() {
        let entry = map.entry(pid).or_insert((0, 0));
        if is_recv {
            entry.0 = entry.0.saturating_add(bytes);
        } else {
            entry.1 = entry.1.saturating_add(bytes);
        }
    }
}

/// Allocates an 8-byte aligned `EVENT_TRACE_PROPERTIES` buffer with trailing UTF-16 logger name.
fn build_trace_props(name_wide: &[u16]) -> (Vec<u64>, usize) {
    let hdr_bytes = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let name_bytes = name_wide.len().saturating_mul(2);
    let total_bytes = hdr_bytes + name_bytes;
    let total_words = total_bytes.div_ceil(std::mem::size_of::<u64>());
    let mut buf = vec![0u64; total_words];
    let byte_ptr = buf.as_mut_ptr().cast::<u8>();
    unsafe {
        let props = &mut *byte_ptr.cast::<EVENT_TRACE_PROPERTIES>();
        props.Wnode.BufferSize = (total_words * std::mem::size_of::<u64>()) as u32;
        // Windows 10/11 requires an auto-generated or unique GUID when using
        // EVENT_TRACE_SYSTEM_LOGGER_MODE with a custom session name (never SystemTraceControlGuid).
        props.Wnode.Guid = GUID::zeroed();
        props.Wnode.ClientContext = 1; // QPC clock resolution
        props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        props.BufferSize = 16; // 16 KiB per buffer (RAM-light)
        props.MinimumBuffers = 2;
        props.MaximumBuffers = 4;
        props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
        props.FlushTimer = 1;
        props.EnableFlags = EVENT_TRACE_FLAG_NETWORK_TCPIP;
        props.LoggerNameOffset = hdr_bytes as u32;
        props.LogFileNameOffset = 0;

        let dst = byte_ptr.add(hdr_bytes).cast::<u16>();
        std::ptr::copy_nonoverlapping(name_wide.as_ptr(), dst, name_wide.len());
    }
    (buf, hdr_bytes)
}

/// Stops any active `"StromWidgetNetEtw"` ETW session directly (used before `process::exit(0)`
/// during elevated/unelevated relaunch so no orphaned session survives).
pub fn stop_session_if_running() {
    if !elevation::is_elevated() {
        return;
    }
    let name_wide: Vec<u16> = SESSION_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let (mut stop_buf, _) = build_trace_props(&name_wide);
        let _ = ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            PCWSTR(name_wide.as_ptr()),
            stop_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

pub struct NetEtwMonitor {
    session_name_wide: Vec<u16>,
    session_handle: CONTROLTRACE_HANDLE,
    trace_handle: PROCESSTRACE_HANDLE,
    accum: Arc<EtwAccum>,
    last_drain: Instant,
    thread: Option<JoinHandle<()>>,
}

impl NetEtwMonitor {
    /// Starts the real-time per-app network ETW session if the current process is elevated.
    /// Returns `None` immediately in Zero-Admin mode (zero threads, zero allocations).
    pub fn start_if_elevated() -> Option<Self> {
        if !elevation::is_elevated() {
            return None;
        }
        let name_wide: Vec<u16> = SESSION_NAME.encode_utf16().chain(std::iter::once(0)).collect();

        // Stop any stale session left behind by a prior crash.
        unsafe {
            let (mut stop_buf, _) = build_trace_props(&name_wide);
            let _ = ControlTraceW(
                CONTROLTRACE_HANDLE::default(),
                PCWSTR(name_wide.as_ptr()),
                stop_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
                EVENT_TRACE_CONTROL_STOP,
            );
        }

        let (mut props_buf, _) = build_trace_props(&name_wide);
        let mut session_handle = CONTROLTRACE_HANDLE::default();
        let rc = unsafe {
            StartTraceW(
                &mut session_handle,
                PCWSTR(name_wide.as_ptr()),
                props_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
            )
        };
        if rc != ERROR_SUCCESS {
            #[cfg(debug_assertions)]
            eprintln!("Strom-Widget StartTraceW({SESSION_NAME}) failed: {:?}", rc);
            return None;
        }

        let accum = Arc::new(EtwAccum {
            by_pid: Mutex::new(HashMap::with_capacity(64)),
        });
        let raw_ctx = Arc::into_raw(Arc::clone(&accum)) as *mut std::ffi::c_void;

        let mut logger_name = name_wide.clone();
        let mut logfile = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(logger_name.as_mut_ptr()),
            Anonymous1: windows::Win32::System::Diagnostics::Etw::EVENT_TRACE_LOGFILEW_0 {
                ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD,
            },
            Anonymous2: windows::Win32::System::Diagnostics::Etw::EVENT_TRACE_LOGFILEW_1 {
                EventRecordCallback: Some(net_event_callback),
            },
            Context: raw_ctx,
            ..Default::default()
        };

        let trace_handle = unsafe { OpenTraceW(&mut logfile) };
        if trace_handle.Value == INVALID_PROCESSTRACE_HANDLE
            || trace_handle.Value == INVALID_HANDLE_VALUE.0 as u64
        {
            unsafe {
                let _ = Arc::from_raw(raw_ctx as *const EtwAccum);
                let (mut stop_buf, _) = build_trace_props(&name_wide);
                let _ = ControlTraceW(
                    session_handle,
                    PCWSTR(name_wide.as_ptr()),
                    stop_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
            return None;
        }

        let raw_trace_val = trace_handle.Value;
        let raw_ctx_addr = raw_ctx as usize;
        let thread = std::thread::Builder::new()
            .name("net-etw".into())
            .spawn(move || {
                let handles = [PROCESSTRACE_HANDLE { Value: raw_trace_val }];
                let _res: WIN32_ERROR = unsafe { ProcessTrace(&handles, None, None) };
                // Reclaim raw Arc ONLY after ProcessTrace has returned so no callback can race it.
                let _ = unsafe { Arc::from_raw(raw_ctx_addr as *const EtwAccum) };
            })
            .ok();

        if thread.is_none() {
            unsafe {
                let _ = Arc::from_raw(raw_ctx as *const EtwAccum);
                let _ = CloseTrace(trace_handle);
                let (mut stop_buf, _) = build_trace_props(&name_wide);
                let _ = ControlTraceW(
                    session_handle,
                    PCWSTR(name_wide.as_ptr()),
                    stop_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
            return None;
        }

        Some(Self {
            session_name_wide: name_wide,
            session_handle,
            trace_handle,
            accum,
            last_drain: Instant::now(),
            thread,
        })
    }

    /// Drains accumulated bytes since the previous call and returns per-PID `(recv_bps, send_bps)`.
    pub fn drain_rates(&mut self) -> HashMap<u32, (f64, f64)> {
        let now = Instant::now();
        let dt_s = now.duration_since(self.last_drain).as_secs_f64().max(0.25);
        self.last_drain = now;

        let drained: HashMap<u32, (u64, u64)> = {
            let mut g = self.accum.by_pid.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *g)
        };
        let mut out = HashMap::with_capacity(drained.len());
        for (pid, (recv, send)) in drained {
            if recv > 0 || send > 0 {
                out.insert(pid, (recv as f64 / dt_s, send as f64 / dt_s));
            }
        }
        out
    }

    /// Clears stale counters without computing rates (used when hover card opens after idle).
    #[allow(dead_code)]
    pub fn reset_window(&mut self) {
        self.last_drain = Instant::now();
        if let Ok(mut g) = self.accum.by_pid.lock() {
            g.clear();
        }
    }
}

impl Drop for NetEtwMonitor {
    fn drop(&mut self) {
        unsafe {
            let (mut stop_buf, _) = build_trace_props(&self.session_name_wide);
            let _ = ControlTraceW(
                self.session_handle,
                PCWSTR(self.session_name_wide.as_ptr()),
                stop_buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>(),
                EVENT_TRACE_CONTROL_STOP,
            );
            if self.trace_handle.Value != INVALID_PROCESSTRACE_HANDLE {
                let _ = CloseTrace(self.trace_handle);
            }
        }
        if let Some(th) = self.thread.take() {
            let _ = th.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_payload(pid: u32, size: u32) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&pid.to_ne_bytes());
        b[4..8].copy_from_slice(&size.to_ne_bytes());
        b
    }

    #[test]
    fn parses_tcp_and_udp_ipv4_ipv6_send_and_recv() {
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_payload(1234, 1500)),
            Some((1234, 1500, false))
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 11, &mk_payload(1234, 4096)),
            Some((1234, 4096, true))
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &mk_payload(5678, 900)),
            Some((5678, 900, false))
        );
        assert_eq!(
            parse_etw_net_event(&UDPIP_PROVIDER_GUID, 27, &mk_payload(999, 512)),
            Some((999, 512, true))
        );
    }

    #[test]
    fn rejects_unknown_guid_opcode_truncated_or_zero_fields() {
        let other = GUID::from_u128(0x11111111_2222_3333_4444_555555555555);
        assert_eq!(parse_etw_net_event(&other, 10, &mk_payload(100, 100)), None);
        assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 12, &mk_payload(100, 100)), None);
        assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 14, &mk_payload(100, 100)), None);
        assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &[1, 2, 3, 4]), None);
        assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_payload(0, 100)), None);
        assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_payload(100, 0)), None);
    }
}
