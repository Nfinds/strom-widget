//! Clean-room real-time ETW per-process TCP/UDP network byte monitor (optional Admin mode only).
//!
//! - Uses Windows 8+ `EVENT_TRACE_SYSTEM_LOGGER_MODE` with our own session name
//!   (`"StromWidgetNetEtw"`), so it never hijacks `"NT Kernel Logger"` or collides with Argus/WPR.
//! - Allocates only `2..4` x `16 KiB` kernel buffers (`32..64 KiB` total).
//! - Returns `None` immediately when `!elevation::is_elevated()` (zero threads, zero RAM in
//!   default Zero-Admin mode).
//! - Clean teardown in `Drop` guarantees no orphaned ETW session survives exit.

use crate::elevation;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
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
const ETW_FLUSH_EVENT_CAP: u32 = 512;
const ETW_FLUSH_INTERVAL: Duration = Duration::from_millis(100);

#[inline]
fn is_ipv6_loopback_bytes(addr: &[u8]) -> bool {
    if addr.len() != 16 {
        return false;
    }
    // `::1`
    if addr[..15].iter().all(|&b| b == 0) && addr[15] == 1 {
        return true;
    }
    // IPv4-mapped IPv6 loopback `::ffff:127.0.0.0/8`
    addr[..10].iter().all(|&b| b == 0) && addr[10] == 0xFF && addr[11] == 0xFF && addr[12] == 127
}

/// Pure, unit-testable parser for documented Microsoft `TcpIp`/`UdpIp` MOF send/recv events.
/// Filters IPv4 (`127.0.0.0/8`) and IPv6 (`::1`, `::ffff:127.x.x.x`) loopback traffic so
/// per-process ETW rates match `GetIfTable2` (which excludes `IF_TYPE_SOFTWARE_LOOPBACK`).
/// Returns `(pid, bytes, is_recv)`.
pub(crate) fn parse_etw_net_event(
    provider_guid: &GUID,
    opcode: u8,
    user_data: &[u8],
) -> Option<(u32, u64, bool)> {
    if *provider_guid != TCPIP_PROVIDER_GUID && *provider_guid != UDPIP_PROVIDER_GUID {
        return None;
    }
    let (is_recv, is_ipv6) = match opcode {
        10 => (false, false), // Send IPv4
        11 => (true, false),  // Recv IPv4
        26 => (false, true),  // Send IPv6
        27 => (true, true),   // Recv IPv6
        _ => return None,
    };
    if user_data.len() < 8 {
        return None;
    }
    // MOF TcpIp_TypeGroup1 / UdpIp_TypeGroup1 (IPv4):
    //   0..4 PID, 4..8 size, 8..12 daddr, 12..16 saddr (network byte order)
    // MOF TcpIp_TypeGroup3 (IPv6 Send/Recv) / UdpIp_TypeGroup2 (IPv6 Send/Recv):
    //   0..4 PID, 4..8 size, 8..24 daddr, 24..40 saddr (network byte order)
    if !is_ipv6 {
        if user_data.len() < 16 {
            return None;
        }
        if user_data[8] == 127 || user_data[12] == 127 {
            return None;
        }
    } else {
        if user_data.len() < 40 {
            return None;
        }
        if is_ipv6_loopback_bytes(&user_data[8..24])
            || is_ipv6_loopback_bytes(&user_data[24..40])
        {
            return None;
        }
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

/// Thread-local batch accumulator for the single-threaded `ProcessTrace` callback thread.
/// Reduces Mutex acquisitions from ~80,000/s at 1 Gbps down to ~10/s!
struct LocalEtwBatch {
    by_pid: HashMap<u32, (u64, u64)>,
    events: u32,
    last_flush: Instant,
}

impl LocalEtwBatch {
    fn new() -> Self {
        Self {
            by_pid: HashMap::with_capacity(64),
            events: 0,
            last_flush: Instant::now(),
        }
    }

    fn flush_into(&mut self, accum: &EtwAccum) {
        if self.by_pid.is_empty() {
            self.events = 0;
            self.last_flush = Instant::now();
            return;
        }
        if let Ok(mut map) = accum.by_pid.lock() {
            for (pid, (recv, send)) in self.by_pid.drain() {
                let entry = map.entry(pid).or_insert((0, 0));
                entry.0 = entry.0.saturating_add(recv);
                entry.1 = entry.1.saturating_add(send);
            }
        }
        self.events = 0;
        self.last_flush = Instant::now();
    }
}

thread_local! {
    static LOCAL_ETW_BATCH: RefCell<LocalEtwBatch> = RefCell::new(LocalEtwBatch::new());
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
    LOCAL_ETW_BATCH.with(|cell| {
        let mut batch = cell.borrow_mut();
        let entry = batch.by_pid.entry(pid).or_insert((0, 0));
        if is_recv {
            entry.0 = entry.0.saturating_add(bytes);
        } else {
            entry.1 = entry.1.saturating_add(bytes);
        }
        batch.events = batch.events.saturating_add(1);
        if batch.events >= ETW_FLUSH_EVENT_CAP || batch.last_flush.elapsed() >= ETW_FLUSH_INTERVAL {
            batch.flush_into(accum);
        }
    });
}

unsafe extern "system" fn net_buffer_callback(logfile: *mut EVENT_TRACE_LOGFILEW) -> u32 {
    if !logfile.is_null() {
        let ctx = (*logfile).Context;
        if !ctx.is_null() {
            let accum = &*(ctx as *const EtwAccum);
            LOCAL_ETW_BATCH.with(|cell| {
                cell.borrow_mut().flush_into(accum);
            });
        }
    }
    1 // TRUE: continue ProcessTrace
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
            BufferCallback: Some(net_buffer_callback),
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
                let accum_ref = unsafe { &*(raw_ctx_addr as *const EtwAccum) };
                LOCAL_ETW_BATCH.with(|cell| {
                    let mut batch = cell.borrow_mut();
                    batch.flush_into(accum_ref);
                    batch.by_pid.clear();
                    batch.events = 0;
                });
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
        let lan4 = [192, 168, 1, 10];
        let wan4 = [93, 184, 216, 34];
        let v6_lan = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10];
        let v6_wan = [0x26, 0x06, 0x47, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x22, 0x22];
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_ipv4_payload(1234, 1500, wan4, lan4)),
            Some((1234, 1500, false))
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 11, &mk_ipv4_payload(1234, 4096, lan4, wan4)),
            Some((1234, 4096, true))
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &mk_ipv6_payload(5678, 900, v6_wan, v6_lan)),
            Some((5678, 900, false))
        );
        assert_eq!(
            parse_etw_net_event(&UDPIP_PROVIDER_GUID, 27, &mk_ipv6_payload(999, 512, v6_lan, v6_wan)),
            Some((999, 512, true))
        );
    }

    #[test]
    fn rejects_short_payloads_preventing_loopback_bypass() {
        // IPv4 requires >= 16 bytes so daddr/saddr are always inspected.
        for len in [0usize, 4, 8, 12, 15] {
            let mut buf = vec![0u8; len];
            if len >= 8 {
                buf[0..4].copy_from_slice(&1234u32.to_ne_bytes());
                buf[4..8].copy_from_slice(&1500u32.to_ne_bytes());
            }
            assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &buf), None, "ipv4 len={len}");
            assert_eq!(parse_etw_net_event(&UDPIP_PROVIDER_GUID, 11, &buf), None, "ipv4 recv len={len}");
        }
        // IPv6 requires >= 40 bytes so daddr/saddr are always inspected.
        for len in [8usize, 16, 24, 39] {
            let mut buf = vec![0u8; len];
            buf[0..4].copy_from_slice(&5678u32.to_ne_bytes());
            buf[4..8].copy_from_slice(&900u32.to_ne_bytes());
            assert_eq!(parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &buf), None, "ipv6 len={len}");
            assert_eq!(parse_etw_net_event(&UDPIP_PROVIDER_GUID, 27, &buf), None, "ipv6 recv len={len}");
        }
    }

    fn mk_ipv4_payload(pid: u32, size: u32, daddr: [u8; 4], saddr: [u8; 4]) -> [u8; 16] {
        let mut b = [0u8; 16];
        b[0..4].copy_from_slice(&pid.to_ne_bytes());
        b[4..8].copy_from_slice(&size.to_ne_bytes());
        b[8..12].copy_from_slice(&daddr);
        b[12..16].copy_from_slice(&saddr);
        b
    }

    fn mk_ipv6_payload(pid: u32, size: u32, daddr: [u8; 16], saddr: [u8; 16]) -> [u8; 40] {
        let mut b = [0u8; 40];
        b[0..4].copy_from_slice(&pid.to_ne_bytes());
        b[4..8].copy_from_slice(&size.to_ne_bytes());
        b[8..24].copy_from_slice(&daddr);
        b[24..40].copy_from_slice(&saddr);
        b
    }

    #[test]
    fn filters_ipv4_and_ipv6_loopback_while_counting_non_loopback() {
        let lan = [192, 168, 1, 50];
        let wan = [1, 1, 1, 1];
        let lo4 = [127, 0, 0, 1];
        let lo4_alt = [127, 1, 2, 3];

        // Non-loopback IPv4 counted
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_ipv4_payload(1234, 1400, wan, lan)),
            Some((1234, 1400, false))
        );
        assert_eq!(
            parse_etw_net_event(&UDPIP_PROVIDER_GUID, 11, &mk_ipv4_payload(1234, 512, lan, wan)),
            Some((1234, 512, true))
        );
        // Loopback IPv4 (either daddr or saddr in 127.0.0.0/8) filtered
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_ipv4_payload(1234, 1400, lo4, lan)),
            None
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 11, &mk_ipv4_payload(1234, 1400, lan, lo4)),
            None
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 10, &mk_ipv4_payload(1234, 1400, lo4_alt, lo4)),
            None
        );

        let v6_lo = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        let v6_mapped_lo = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 127, 0, 0, 1];
        let v6_wan = [0x26, 0x06, 0x47, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x11, 0x11];
        let v6_lan = [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x42];

        // Non-loopback IPv6 counted
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &mk_ipv6_payload(5678, 900, v6_wan, v6_lan)),
            Some((5678, 900, false))
        );
        assert_eq!(
            parse_etw_net_event(&UDPIP_PROVIDER_GUID, 27, &mk_ipv6_payload(5678, 300, v6_lan, v6_wan)),
            Some((5678, 300, true))
        );
        // Loopback IPv6 (`::1` and `::ffff:127.0.0.1`) filtered
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &mk_ipv6_payload(5678, 900, v6_lo, v6_lan)),
            None
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 27, &mk_ipv6_payload(5678, 900, v6_lan, v6_lo)),
            None
        );
        assert_eq!(
            parse_etw_net_event(&TCPIP_PROVIDER_GUID, 26, &mk_ipv6_payload(5678, 900, v6_mapped_lo, v6_lan)),
            None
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
