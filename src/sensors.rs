// Native Windows Hardware Sensors + System Add-on (Ports, OAuth-Safe Web UI Discovery, RAM, Network).
// Zero PowerShell subprocesses, zero nvidia-smi loops, zero unsolicited background port probes.

use crate::app_icons::resolve_process_exe_path;
use crate::disk::DiskSampler;
use crate::gpu_vendors::{select_gpu_reading, VendorGpuProbe, VendorGpuReading};
use crate::hover_layout::{split_top_and_rest, GroupedAppItem, HoverKind};
use crate::net_etw::NetEtwMonitor;
use crate::power::{BatteryInfo, CpuSource, GpuSource, RawSensorSample, TopProcSample};
use crate::procs::{ProcTable, ProcessEntry};
use nvml_wrapper::Nvml;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, System};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, INVALID_HANDLE_VALUE,
    NO_ERROR,
};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetExtendedTcpTable, GetExtendedUdpTable, GetIfTable2,
    IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, MIB_IF_ROW2, MIB_IF_TABLE2, MIB_TCP6ROW_OWNER_PID,
    MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_ESTAB,
    MIB_TCP_STATE_LISTEN, MIB_UDP6TABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
    TCP_TABLE_OWNER_PID_CONNECTIONS, TCP_TABLE_OWNER_PID_LISTENER, UDP_TABLE_OWNER_PID,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PdhRemoveCounter, PDH_CSTATUS_NEW_DATA,
    PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    PDH_MORE_DATA,
};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, BATTERY_CHARGING, BATTERY_DISCHARGING, BATTERY_STATUS,
    BATTERY_TAG_INVALID, BATTERY_UNKNOWN_RATE, BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY,
    IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GetSystemInfo, GlobalMemoryStatusEx,
    RelationProcessorPackage, MEMORYSTATUSEX, SYSTEM_INFO,
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Minimum continuous LISTEN duration before automatic opt-in probing may touch a socket.
const AUTO_PROBE_DWELL: Duration = Duration::from_secs(15);
/// Maximum concurrent worker threads for Stage 2 HTTP probing.
const MAX_PROBE_WORKERS: usize = 4;
/// Per-operation TCP connect/read/write timeout for safe HTTP probes.
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
/// Hard cap on bytes read from `HEAD /` response headers.
const MAX_HEAD_BYTES: usize = 4096;
/// Hard cap on bytes read from `GET /` response body for `<title>` extraction.
const MAX_GET_BYTES: usize = 8192;
/// Ephemeral/dynamic port floor (IANA / RFC 6335 + Windows default dynamic range).
const EPHEMERAL_PORT_MIN: u16 = 49152;

/// Layer 1 — Hard Process Denylist (never probed, neither automatically nor manually).
/// Protects OAuth loopback CLI tools, browsers, IDEs, databases, tunnels, and Windows core services.
const PROBE_PROCESS_DENYLIST: &[&str] = &[
    "rclone",
    "gh",
    "gcloud",
    "gsutil",
    "wrangler",
    "aws",
    "az",
    "firebase",
    "stripe",
    "supabase",
    "vercel",
    "netlify",
    "flyctl",
    "tailscale",
    "cloudflared",
    "ngrok",
    "ssh",
    "sshd",
    "claude",
    "codex",
    "cursor",
    "code",
    "vscodium",
    "antigravity",
    "msedge",
    "chrome",
    "brave",
    "firefox",
    "discord",
    "steam",
    "steamwebhelper",
    "postgres",
    "mysqld",
    "mariadbd",
    "mongod",
    "redis-server",
    "memcached",
    "sqlservr",
    "svchost",
    "lsass",
    "wininit",
    "services",
    "spoolsv",
    "system",
];

/// Layer 2 — Strict Web/Dev Process Allowlist for automatic probing (opt-in only).
const PROBE_PROCESS_ALLOWLIST: &[&str] = &[
    "node",
    "bun",
    "deno",
    "python",
    "python3",
    "py",
    "uvicorn",
    "gunicorn",
    "ruby",
    "php",
    "caddy",
    "nginx",
    "httpd",
    "traefik",
    "hugo",
    "dotnet",
    "java",
    "go",
    "ollama",
    "grafana",
    "prometheus",
    "syncthing",
    "jellyfin",
    "plexmediaserver",
    "comfyui",
];

/// Layer 3 — Blocked non-ephemeral OAuth, CLI, DB, and Windows RPC/SMB ports (never probed).
const BLOCKED_PROBE_PORTS: &[u16] = &[
    22, 135, 139, 445, 1433, 1455, 3306, 3389, 5040, 5432, 5672, 6379, 7680, 8085, 8400, 8888,
    8976, 9005, 9092, 11211, 27017, 53682,
];

/// Core Windows system ports hidden from the user-facing "Used ports" list.
pub(crate) const HIDDEN_SYSTEM_PORTS: &[u16] = &[
    135, 139, 445, 3389, 5040, 7680, 49664, 49665, 49666, 49667, 49668, 49669,
];

/// Core Windows system processes hidden from the user-facing "Used ports" list.
pub(crate) const HIDDEN_SYSTEM_PROCS: &[&str] = &[
    "svchost", "lsass", "wininit", "services", "spoolsv", "system",
];

/// Background OS processes excluded from user-facing CPU/RAM attribution lists (static, zero alloc).
const SKIP_PROC_NAMES: &[&str] = &[
    "Idle",
    "System",
    "_Total",
    "Memory Compression",
    "Registry",
    "svchost",
    "csrss",
    "smss",
    "wininit",
    "services",
    "lsass",
];

/// Interval between `Nvml::init()` retry attempts if NVIDIA NVML was unavailable at startup or lost.
const NVML_RETRY_INTERVAL: Duration = Duration::from_secs(60);
/// Collapsed full process-table sampling interval (instant override on >40 W load jump).
const COLLAPSED_PROC_INTERVAL: Duration = Duration::from_secs(15);
/// Time-based port refresh interval while the System tab is open.
const PORT_SCAN_OPEN_INTERVAL: Duration = Duration::from_secs(6);
/// Power jump threshold (W) that triggers immediate process sampling while collapsed for spike attribution.
const POWER_JUMP_PROC_W: f64 = 40.0;
/// Maximum PDH wildcard array buffer size (16 MiB safety cap).
const MAX_PDH_ARRAY_BYTES: usize = 16 * 1024 * 1024;
/// Exponential backoff ladder for EMI RAPL discovery/recovery (never permanently pruned!).
const RAPL_BACKOFF_SECS: [u64; 4] = [5, 15, 30, 60];

/// Tracks EMI RAPL / ACPI Power Meter retry backoff so transient post-sleep misses recover cleanly
/// without permanently losing hardware wattage measurement.
#[derive(Debug, Clone)]
pub(crate) struct RaplRecoveryState {
    step: usize,
    next_retry_at: Option<Instant>,
}

impl Default for RaplRecoveryState {
    fn default() -> Self {
        Self::new()
    }
}

impl RaplRecoveryState {
    pub fn new() -> Self {
        Self {
            step: 0,
            next_retry_at: None,
        }
    }

    pub fn should_probe(&self, now: Instant) -> bool {
        self.next_retry_at.is_none_or(|at| now >= at)
    }

    pub fn record_success(&mut self) {
        self.step = 0;
        self.next_retry_at = None;
    }

    pub fn record_miss(&mut self, now: Instant) {
        let secs = RAPL_BACKOFF_SECS[self.step.min(RAPL_BACKOFF_SECS.len() - 1)];
        self.step = (self.step + 1).min(RAPL_BACKOFF_SECS.len() - 1);
        self.next_retry_at = Some(now + Duration::from_secs(secs));
    }

    pub fn reset_for_wake(&mut self) {
        self.step = 0;
        self.next_retry_at = None;
    }

    #[cfg(test)]
    pub fn is_backing_off(&self) -> bool {
        self.next_retry_at.is_some()
    }
}

/// Documented Win64 `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` ABI (48 bytes per logical CPU).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CpuPerfRow {
    pub idle_time: i64,
    pub kernel_time: i64, // Includes idle_time on Windows NT
    pub user_time: i64,
    pub dpc_time: i64,
    pub interrupt_time: i64,
    pub interrupt_count: u32,
    pub _pad: u32,
}

/// Pure delta calculation for Windows Task-Manager-accurate zero-admin CPU utilization (%).
pub(crate) fn compute_cpu_pct_from_perf_deltas(
    prev: &[CpuPerfRow],
    cur: &[CpuPerfRow],
) -> Option<f64> {
    let n = prev.len().min(cur.len());
    if n == 0 {
        return None;
    }
    let mut sum_busy: u128 = 0;
    let mut sum_total: u128 = 0;
    for i in 0..n {
        let p = prev[i];
        let c = cur[i];
        let d_idle = c.idle_time.saturating_sub(p.idle_time).max(0) as u128;
        let d_kern = c.kernel_time.saturating_sub(p.kernel_time).max(0) as u128;
        let d_user = c.user_time.saturating_sub(p.user_time).max(0) as u128;
        let d_total = d_kern.saturating_add(d_user);
        if d_total == 0 {
            continue;
        }
        let d_busy = d_total.saturating_sub(d_idle);
        sum_busy = sum_busy.saturating_add(d_busy);
        sum_total = sum_total.saturating_add(d_total);
    }
    if sum_total == 0 {
        return None;
    }
    let pct = (sum_busy as f64 / sum_total as f64) * 100.0;
    Some((pct.clamp(0.0, 100.0) * 10.0).round() / 10.0)
}

/// Zero-admin, single-syscall CPU utilization sampler matching Windows Task Manager counters.
pub(crate) struct CpuPerfSampler {
    count: usize,
    buf: Vec<CpuPerfRow>,
    prev: Vec<CpuPerfRow>,
    has_prev: bool,
}

impl CpuPerfSampler {
    pub(crate) fn new() -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let count = (si.dwNumberOfProcessors as usize).clamp(1, 256);
        let mut s = Self {
            count,
            buf: vec![CpuPerfRow::default(); count],
            prev: Vec::with_capacity(count),
            has_prev: false,
        };
        let _ = s.sample(); // prime baseline
        s
    }

    pub(crate) fn sample(&mut self) -> Option<f64> {
        let byte_len = self.count.saturating_mul(std::mem::size_of::<CpuPerfRow>());
        let mut ret_len: u32 = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                self.buf.as_mut_ptr().cast(),
                byte_len as u32,
                &mut ret_len,
            )
        };
        if !status.is_ok() {
            return None;
        }
        let valid_rows = if ret_len > 0 {
            (ret_len as usize / std::mem::size_of::<CpuPerfRow>()).min(self.count)
        } else {
            self.count
        };
        if valid_rows == 0 {
            return None;
        }
        let cur = &self.buf[..valid_rows];
        let out = if self.has_prev && self.prev.len() == valid_rows {
            compute_cpu_pct_from_perf_deltas(&self.prev, cur)
        } else {
            None
        };
        self.prev.clear();
        self.prev.extend_from_slice(cur);
        self.has_prev = true;
        out
    }
}

/// Direct Win32 `GlobalMemoryStatusEx` RAM utilization percentage (< 2 µs, zero allocation).
pub(crate) fn query_ram_usage_pct() -> Option<f64> {
    let mut ms = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut ms).ok()? };
    if ms.ullTotalPhys == 0 {
        return None;
    }
    let used = ms.ullTotalPhys.saturating_sub(ms.ullAvailPhys) as f64;
    let pct = (used / ms.ullTotalPhys as f64) * 100.0;
    Some((pct.clamp(0.0, 100.0) * 10.0).round() / 10.0)
}

/// Normalized snapshot of one `MIB_IF_ROW2` entry for pure, unit-testable rate aggregation.
#[derive(Debug, Clone)]
pub(crate) struct NetRowSnapshot {
    pub luid: u64,
    pub alias: String,
    pub description: String,
    pub if_type: u32,
    pub oper_up: bool,
    pub is_hardware: bool,
    pub is_filter: bool,
    pub connector_present: bool,
    pub has_mac: bool,
    pub transmit_link_speed: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

fn is_filter_or_miniport_desc(alias: &str, desc: &str) -> bool {
    let a = alias.as_bytes();
    let d = desc.as_bytes();
    find_ascii_ci(d, b"lightweight filter").is_some()
        || find_ascii_ci(d, b"qos packet scheduler").is_some()
        || find_ascii_ci(d, b"wfp ").is_some()
        || find_ascii_ci(d, b"wan miniport").is_some()
        || find_ascii_ci(d, b"filter-").is_some()
        || find_ascii_ci(a, b"filter").is_some()
}

fn is_virtual_tunnel_name(alias: &str, desc: &str) -> bool {
    let a = alias.as_bytes();
    let d = desc.as_bytes();
    find_ascii_ci(a, b"protonvpn").is_some()
        || find_ascii_ci(a, b"wireguard").is_some()
        || find_ascii_ci(a, b"tailscale").is_some()
        || find_ascii_ci(a, b"zerotier").is_some()
        || find_ascii_ci(a, b"openvpn").is_some()
        || find_ascii_ci(a, b"wintun").is_some()
        || find_ascii_ci(a, b"nordlynx").is_some()
        || find_ascii_ci(a, b"mullvad").is_some()
        || find_ascii_ci(d, b"wireguard").is_some()
        || find_ascii_ci(d, b"wintun").is_some()
        || find_ascii_ci(d, b"tailscale").is_some()
        || find_ascii_ci(d, b"tap-windows").is_some()
        || find_ascii_ci(d, b"openvpn").is_some()
        || find_ascii_ci(d, b"vpn").is_some()
        || find_ascii_ci(d, b"tunnel").is_some()
        || find_ascii_ci(d, b"hyper-v virtual ethernet").is_some()
        || find_ascii_ci(d, b"loopback").is_some()
}

/// Aggregates network throughput via `GetIfTable2` deltas while preventing VPN double-counting:
/// - Skips loopback, down interfaces, NDIS filter interfaces, and miniports.
/// - Classifies physical hardware NICs vs. virtual/tunnel adapters (WireGuard/ProtonVPN/Tailscale).
/// - When ANY physical hardware NIC is up, sums **only physical NICs** so encrypted VPN tunnel
///   traffic riding over Wi-Fi/Ethernet is never counted twice!
/// - Falls back to summing active virtual NICs only when zero physical NICs are up (e.g. VM/TAP).
/// - Safely handles 64-bit counter resets (`cur < prev` -> 0 delta) and hotplugged adapters.
#[cfg(test)]
pub(crate) fn aggregate_net_deltas(
    rows: &[NetRowSnapshot],
    prev: &mut HashMap<u64, (u64, u64)>,
    dt_s: f64,
) -> (f64, f64, Option<String>) {
    let mut scratch = HashMap::with_capacity(rows.len());
    let (d, u, name, _, _) = aggregate_net_deltas_ext_into(rows, prev, &mut scratch, dt_s);
    (d, u, name)
}

pub(crate) fn aggregate_net_deltas_ext_into(
    rows: &[NetRowSnapshot],
    prev: &mut HashMap<u64, (u64, u64)>,
    next_prev: &mut HashMap<u64, (u64, u64)>,
    dt_s: f64,
) -> (f64, f64, Option<String>, u64, u32) {
    let dt = if dt_s.is_finite() && dt_s > 0.05 {
        dt_s
    } else {
        0.2
    };
    next_prev.clear();
    let mut phys_down = 0.0_f64;
    let mut phys_up = 0.0_f64;
    let mut phys_count = 0usize;
    let mut phys_best = (-1.0_f64, None::<String>, 0u64, 0u32);

    let mut virt_down = 0.0_f64;
    let mut virt_up = 0.0_f64;
    let mut virt_best = (-1.0_f64, None::<String>, 0u64, 0u32);

    for r in rows {
        if !r.oper_up
            || r.if_type == IF_TYPE_SOFTWARE_LOOPBACK
            || r.is_filter
            || is_filter_or_miniport_desc(&r.alias, &r.description)
        {
            continue;
        }
        next_prev.insert(r.luid, (r.in_octets, r.out_octets));
        let (d_bps, u_bps) = match prev.get(&r.luid) {
            Some(&(p_in, p_out)) => {
                let di = if r.in_octets >= p_in {
                    (r.in_octets - p_in) as f64 / dt
                } else {
                    0.0
                };
                let du = if r.out_octets >= p_out {
                    (r.out_octets - p_out) as f64 / dt
                } else {
                    0.0
                };
                (di, du)
            }
            None => (0.0, 0.0), // newly hotplugged adapter: baseline first tick
        };

        // Physical NICs include standard hardware NICs and tethered Ethernet adapters (RNDIS/USB)
        // that expose a MAC + connected cable/link and are not VPN/Hyper-V tunnels.
        let is_ethernet_like = r.if_type == 6; // IF_TYPE_ETHERNET_CSMACD
        let is_physical = (r.is_hardware || is_ethernet_like)
            && r.connector_present
            && r.has_mac
            && r.if_type != IF_TYPE_TUNNEL
            && !is_virtual_tunnel_name(&r.alias, &r.description);

        let total = d_bps + u_bps;
        if is_physical {
            phys_count += 1;
            phys_down += d_bps;
            phys_up += u_bps;
            if total > phys_best.0 {
                phys_best = (total, Some(r.alias.clone()), r.transmit_link_speed, r.if_type);
            }
        } else {
            virt_down += d_bps;
            virt_up += u_bps;
            if total > virt_best.0 {
                virt_best = (total, Some(r.alias.clone()), r.transmit_link_speed, r.if_type);
            }
        }
    }

    std::mem::swap(prev, next_prev);
    if phys_count > 0 {
        (phys_down, phys_up, phys_best.1, phys_best.2, phys_best.3)
    } else {
        (virt_down, virt_up, virt_best.1, virt_best.2, virt_best.3)
    }
}

struct MibTableGuard(*mut MIB_IF_TABLE2);
impl Drop for MibTableGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                FreeMibTable(self.0.cast());
            }
            self.0 = std::ptr::null_mut();
        }
    }
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..nul]).trim().to_string()
}

pub(crate) struct NetSampler {
    prev: HashMap<u64, (u64, u64)>,
    next_prev: HashMap<u64, (u64, u64)>,
    last_at: Instant,
    rows_scratch: Vec<NetRowSnapshot>,
}

impl NetSampler {
    pub(crate) fn new() -> Self {
        let mut s = Self {
            prev: HashMap::with_capacity(16),
            next_prev: HashMap::with_capacity(16),
            last_at: Instant::now(),
            rows_scratch: Vec::with_capacity(16),
        };
        let _ = s.sample(); // prime baseline
        s
    }

    pub(crate) fn sample(&mut self) -> (f64, f64, Option<String>, u64, u32) {
        let now = Instant::now();
        let dt_s = now.duration_since(self.last_at).as_secs_f64();
        self.last_at = now;

        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let status = unsafe { GetIfTable2(&mut table_ptr) };
        if status != NO_ERROR || table_ptr.is_null() {
            return (0.0, 0.0, None, 0, 0);
        }
        let _guard = MibTableGuard(table_ptr);

        self.rows_scratch.clear();
        unsafe {
            let count = (*table_ptr).NumEntries as usize;
            let rows: &[MIB_IF_ROW2] =
                std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), count);
            for row in rows {
                let bits = row.InterfaceAndOperStatusFlags._bitfield;
                let oper_up = row.OperStatus == IfOperStatusUp;
                let is_filter = (bits & 0x02) != 0;
                // F-18: skip down, loopback, and NDIS filter rows BEFORE UTF-16 -> String allocation.
                if !oper_up || row.Type == IF_TYPE_SOFTWARE_LOOPBACK || is_filter {
                    continue;
                }
                self.rows_scratch.push(NetRowSnapshot {
                    luid: row.InterfaceLuid.Value,
                    alias: wide_buf_to_string(&row.Alias),
                    description: wide_buf_to_string(&row.Description),
                    if_type: row.Type,
                    oper_up,
                    is_hardware: (bits & 0x01) != 0,
                    is_filter,
                    connector_present: (bits & 0x04) != 0,
                    has_mac: row.PhysicalAddressLength > 0,
                    transmit_link_speed: row.TransmitLinkSpeed,
                    in_octets: row.InOctets,
                    out_octets: row.OutOctets,
                });
            }
        }
        aggregate_net_deltas_ext_into(
            &self.rows_scratch,
            &mut self.prev,
            &mut self.next_prev,
            dt_s,
        )
    }
}

/// Unique socket identity: `(pid, process_create_time, local_port)` so recycled PIDs never inherit cache entries.
type PortKey = (u32, u64, u16);

mod arc_vec {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub fn serialize<T, S>(v: &Arc<Vec<T>>, s: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        v.as_slice().serialize(s)
    }

    pub fn deserialize<'de, T, D>(d: D) -> Result<Arc<Vec<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Vec::<T>::deserialize(d).map(Arc::new)
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PortScanOpts {
    /// True while expanded and viewing Live or System (passive `GetExtendedTcpTable` + `sys_view.top`).
    /// Never true while collapsed.
    pub ports_wanted: bool,
    /// True ONLY while expanded and viewing the System tab. Gates all active HTTP Web-UI probing.
    pub probing_wanted: bool,
    /// Opt-in automatic safe HTTP probing while System tab is open (default false).
    pub auto_probe_web_uis: bool,
    /// One-shot manual trigger from the System tab "Scan Web UIs" button.
    pub scan_web_requested: bool,
    /// Whether the flyout is currently expanded.
    pub expanded: bool,
    /// Whether the collapsed strip displays CPU/RAM/network columns.
    pub strip_shows_sys: bool,
    /// Whether the collapsed strip displays GPU utilization (keeps NVML/vendor GPU util fresh!).
    pub strip_shows_gpu: bool,
    /// Whether the collapsed strip displays Disk throughput (poll-gates `DiskSampler`).
    pub strip_shows_disk: bool,
    /// Whether the user selected Estimated mode (`settings.mode == "estimated"`).
    pub mode_estimated: bool,
    /// Active hover card kind (`0` = none, `1` = Power, `2` = CPU, `3` = RAM, `4` = GPU, `5` = Net, `6` = Disk).
    pub hover_kind: u8,
}

#[derive(Debug, Clone)]
pub struct HoverProcessRow {
    pub name: String,
    pub exe_path: Option<String>,
    pub count: usize,
    pub primary_val: f64,
    pub secondary_val: f64,
    pub tag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HoverDetailData {
    pub kind: HoverKind,
    pub rows: Vec<HoverProcessRow>,
    pub rest_count: usize,
    pub rest_primary: f64,
    pub rest_secondary: f64,
    pub net_etw_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamGroup {
    pub n: String,
    pub title: String,
    pub count: usize,
    pub mem: u64,
    pub cpu: f64,
    #[serde(default)]
    pub disk_bps: f64,
    #[serde(default)]
    pub net_bps: Option<f64>,
    #[serde(default)]
    pub rep_pid: u32,
    #[serde(default)]
    pub pids: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebServiceInfo {
    pub port: u16,
    pub pid: u32,
    pub name: String,
    pub title: String,
    pub url: String,
    pub lan: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListeningPortEntry {
    pub port: u16,
    pub pid: u32,
    pub name: String,
    pub addr: String,
    pub is_web: bool,
    pub web_title: Option<String>,
    pub web_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SysMonView {
    pub cpu: f64,
    pub ram: f64,
    #[serde(default)]
    pub gpu: Option<f64>,
    #[serde(default)]
    pub gpu_w: Option<f64>,
    #[serde(default)]
    pub gpu_temp: Option<f64>,
    #[serde(default)]
    pub gpu_name: String,
    #[serde(default)]
    pub gpu_vram_used_b: u64,
    #[serde(default)]
    pub gpu_vram_total_b: u64,
    #[serde(default)]
    pub cpu_name: String,
    #[serde(default)]
    pub cpu_ghz: Option<f64>,
    #[serde(default)]
    pub cpu_threads: u32,
    #[serde(default)]
    pub mem_total_b: u64,
    #[serde(default)]
    pub mem_used_b: u64,
    #[serde(default)]
    pub mem_avail_b: u64,
    #[serde(default)]
    pub mem_commit_b: u64,
    #[serde(default)]
    pub disk_read_bps: f64,
    #[serde(default)]
    pub disk_write_bps: f64,
    #[serde(default)]
    pub disk_active_pct: f64,
    pub down: f64,
    pub up: f64,
    /// Name of the network interface with the most traffic right now.
    #[serde(default)]
    pub net_if: String,
    #[serde(default)]
    pub net_link_bps: u64,
    #[serde(default)]
    pub net_if_type: u32,
    #[serde(default, with = "arc_vec")]
    pub top: Arc<Vec<RamGroup>>,
    #[serde(default, with = "arc_vec")]
    pub processes: Arc<Vec<ProcessEntry>>,
    #[serde(default, with = "arc_vec")]
    pub web: Arc<Vec<WebServiceInfo>>,
    #[serde(default, with = "arc_vec")]
    pub all_ports: Arc<Vec<ListeningPortEntry>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProbeResult {
    pub status: u16,
    pub title: String,
    pub protected: bool,
}

struct CachedHttpProbe {
    res: Option<ProbeResult>,
    pending: bool,
}

struct ProbeJob {
    key: PortKey,
    ip: IpAddr,
    port: u16,
}

type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// Lazily started bounded worker pool (at most `MAX_PROBE_WORKERS` threads).
/// Spawns zero threads while probing is never triggered.
struct ProbePool {
    tx: Option<mpsc::Sender<ProbeJob>>,
    cache: Arc<Mutex<HashMap<PortKey, CachedHttpProbe>>>,
    results_gen: Arc<AtomicU64>,
    probing_allowed: Arc<AtomicBool>,
    wake_cb: Option<WakeCallback>,
}

impl ProbePool {
    fn new(
        cache: Arc<Mutex<HashMap<PortKey, CachedHttpProbe>>>,
        results_gen: Arc<AtomicU64>,
        probing_allowed: Arc<AtomicBool>,
        wake_cb: Option<WakeCallback>,
    ) -> Self {
        Self {
            tx: None,
            cache,
            results_gen,
            probing_allowed,
            wake_cb,
        }
    }

    fn ensure_started(&mut self) -> Option<&mpsc::Sender<ProbeJob>> {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<ProbeJob>();
            let rx = Arc::new(Mutex::new(rx));
            let mut spawned = 0usize;
            for i in 0..MAX_PROBE_WORKERS {
                let rx_clone = Arc::clone(&rx);
                let cache_clone = Arc::clone(&self.cache);
                let gen_clone = Arc::clone(&self.results_gen);
                let allowed_clone = Arc::clone(&self.probing_allowed);
                let wake_clone = self.wake_cb.clone();
                let res = std::thread::Builder::new()
                    .name(format!("port-probe-{}", i))
                    .spawn(move || loop {
                        let job = {
                            let guard = rx_clone.lock().unwrap_or_else(|e| e.into_inner());
                            match guard.recv() {
                                Ok(j) => j,
                                Err(_) => break,
                            }
                        };
                        // Cancel queued probes immediately if the widget collapsed or left System tab.
                        if !allowed_clone.load(Ordering::Acquire) {
                            let mut c = cache_clone.lock().unwrap_or_else(|e| e.into_inner());
                            c.remove(&job.key);
                            continue;
                        }
                        let probe_res = probe_http_port(job.ip, job.port);
                        {
                            let mut c = cache_clone.lock().unwrap_or_else(|e| e.into_inner());
                            c.insert(
                                job.key,
                                CachedHttpProbe {
                                    res: probe_res,
                                    pending: false,
                                },
                            );
                        }
                        gen_clone.fetch_add(1, Ordering::Release);
                        if let Some(ref notify) = wake_clone {
                            notify();
                        }
                    });
                if res.is_ok() {
                    spawned += 1;
                }
            }
            if spawned > 0 {
                self.tx = Some(tx);
            }
        }
        self.tx.as_ref()
    }

    fn submit(&mut self, job: ProbeJob) -> bool {
        if !self.probing_allowed.load(Ordering::Acquire) {
            return false;
        }
        if let Some(tx) = self.ensure_started() {
            tx.send(job).is_ok()
        } else {
            false
        }
    }
}

pub struct HardwareSampler {
    /// Lazy fallback only if both `CpuPerfSampler` and PDH fail (saves ~1 MB startup RAM).
    sys: Option<System>,
    num_cores: f64,
    /// Number of physical CPU sockets (`GetLogicalProcessorInformationEx(RelationProcessorPackage)`).
    physical_packages: usize,
    /// Processes come from one system call instead of sysinfo (see procs.rs).
    procs: ProcTable,
    cpu_perf: CpuPerfSampler,
    /// Lazy-initialized only when `need_disk == true` (zero PDH query if Disk pill is off & collapsed).
    disk_sampler: Option<DiskSampler>,
    disk_sampler_tried: bool,
    disk_was_needed: bool,
    net_sampler: NetSampler,
    nvml: Option<Nvml>,
    nvml_device_count: Option<u32>,
    nvml_device_name: Option<String>,
    vendor_gpu: VendorGpuProbe,
    cached_gpu_util: Option<f64>,
    last_nvml_retry: Instant,
    pdh_query: isize,
    /// Wildcard `\Energy Meter(*)\Power` used during initial discovery (replaced by exact scalar
    /// counters once active RAPL PKG/Core instances are found, avoiding per-tick wildcard overhead).
    energy_meter_counter: Option<isize>,
    /// Direct scalar `\Energy Meter(<instance>)\Power` counters locked in after RAPL discovery.
    rapl_exact_counters: Vec<isize>,
    rapl_exact_source: CpuSource,
    /// `false` right after locking exact handles so the next regular tick acts as the prime sample
    /// without calling a second mid-tick `PdhCollectQueryData` (`P1-4`).
    rapl_exact_primed: bool,
    /// Consecutive misses on locked scalar RAPL counters before tearing them down (F-13).
    rapl_exact_misses: u8,
    rapl_recovery: RaplRecoveryState,
    /// Fallback `\Power Meter(_Total)\Power` for ACPI 4.0 power meters.
    power_meter_counter: Option<isize>,
    /// `\Processor Information(_Total)\% Processor Utility` (fallback if NT perf call fails).
    util_counter: Option<isize>,
    /// `\Processor Information(_Total)\% Processor Performance` (for live CPU GHz when hovering/expanded).
    perf_counter: Option<isize>,
    cpu_name: String,
    cpu_base_mhz: u32,
    /// Optional real-time per-app ETW network monitor (started ONLY when elevated).
    net_etw: Option<NetEtwMonitor>,
    last_etw_rates: HashMap<u32, (f64, f64)>,
    /// Temporary per-PID PDH `\GPU Engine(*)` query kept warm across the hover session (closed
    /// automatically once GPU hover has been idle for > 10 s).
    hover_gpu_pdh: Option<(isize, isize, Vec<u64>)>,
    hover_gpu_primed_at: Option<Instant>,
    hover_gpu_last_used: Option<Instant>,
    gpu_needs_reprime_wake: bool,
    /// Non-NVIDIA universal GPU utilization `\GPU Engine(*)\Utilization Percentage` (opened only when NVML absent).
    gpu_engine_counter: Option<isize>,
    /// Reusable 8-byte aligned buffer for `PdhGetFormattedCounterArrayW`.
    pdh_array_buf: Vec<u64>,
    /// Reusable maps to eliminate per-tick heap churn.
    cpu_by_name: HashMap<String, (usize, f64)>,
    mem_by_name: HashMap<String, (usize, u64)>,
    disk_by_name: HashMap<String, (usize, f64, f64)>,
    rep_pid_by_name: HashMap<String, (u32, u64)>,
    pid_to_meta: HashMap<u32, (String, u64)>,
    /// Small bounded cache `(pid, create_time) -> exe_path` so warming top-5 hover rows avoids
    /// repeating `OpenProcess`/`QueryFullProcessImageNameW` on unchanged PIDs.
    exe_path_cache: HashMap<(u32, u64), Option<String>>,
    /// Warm per-kind hover detail caches so Frame 0 on hover open / pill switch is always instant.
    cached_cpu_detail: Option<HoverDetailData>,
    cached_ram_detail: Option<HoverDetailData>,
    cached_gpu_detail: Option<HoverDetailData>,
    cached_disk_detail: Option<HoverDetailData>,
    cached_net_detail: Option<HoverDetailData>,
    cached_top_procs: Vec<TopProcSample>,
    cached_top_moment: Vec<crate::session::MomentApp>,
    last_proc_sample_at: Option<Instant>,
    last_port_scan_at: Option<Instant>,
    last_ram_groups_at: Option<Instant>,
    cached_fg_hwnd: isize,
    cached_fg_name: Option<String>,
    last_hw_w: f64,
    /// Cached battery device interface paths (unused/empty on desktops).
    battery_paths: Vec<Vec<u16>>,
    tick_count: u64,
    /// Whether the previous tick had the System tab open (scan at once when it opens).
    ports_were_wanted: bool,
    /// Continuous LISTEN tracking for Layer 4 Dwell Gate.
    port_first_seen: HashMap<PortKey, Instant>,
    /// Lifetime cache for Stage 2 probes keyed by `(pid, create_time, port)`.
    http_cache: Arc<Mutex<HashMap<PortKey, CachedHttpProbe>>>,
    probe_results_gen: Arc<AtomicU64>,
    last_seen_probe_gen: u64,
    probing_allowed: Arc<AtomicBool>,
    probe_pool: ProbePool,
    pub last_sys_view: SysMonView,
    pub last_hover_detail: Option<HoverDetailData>,
}

impl HardwareSampler {
    pub fn new(wake_cb: Option<WakeCallback>, probing_allowed: Arc<AtomicBool>) -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let num_cores = (si.dwNumberOfProcessors as usize).max(1) as f64;
        let physical_packages = query_physical_package_count();
        let (cpu_name, cpu_base_mhz) = read_cpu_registry_info();
        let cpu_perf = CpuPerfSampler::new();
        let net_sampler = NetSampler::new();
        let net_etw = NetEtwMonitor::start_if_elevated();
        let nvml = Nvml::init().ok();
        let nvml_device_count = nvml
            .as_ref()
            .and_then(|n| n.device_count().ok())
            .filter(|&c| c > 0);
        let nvml_device_name = nvml
            .as_ref()
            .and_then(|n| n.device_by_index(0).ok())
            .and_then(|d| d.name().ok());

        let mut pdh_query: isize = 0;
        let mut energy_meter_counter: Option<isize> = None;
        let mut power_meter_counter: Option<isize> = None;
        let mut util_counter: Option<isize> = None;
        let mut perf_counter: Option<isize> = None;
        let mut gpu_engine_counter: Option<isize> = None;

        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut pdh_query) == 0 {
                let mut c_energy: isize = 0;
                if PdhAddEnglishCounterW(
                    pdh_query,
                    w!("\\Energy Meter(*)\\Power"),
                    0,
                    &mut c_energy,
                ) == 0
                {
                    energy_meter_counter = Some(c_energy);
                }
                let mut c_pmeter: isize = 0;
                if PdhAddEnglishCounterW(
                    pdh_query,
                    w!("\\Power Meter(_Total)\\Power"),
                    0,
                    &mut c_pmeter,
                ) == 0
                {
                    power_meter_counter = Some(c_pmeter);
                }
                let mut c_util: isize = 0;
                if PdhAddEnglishCounterW(
                    pdh_query,
                    w!("\\Processor Information(_Total)\\% Processor Utility"),
                    0,
                    &mut c_util,
                ) == 0
                {
                    util_counter = Some(c_util);
                }
                let mut c_perf: isize = 0;
                if PdhAddEnglishCounterW(
                    pdh_query,
                    w!("\\Processor Information(_Total)\\% Processor Performance"),
                    0,
                    &mut c_perf,
                ) == 0
                {
                    perf_counter = Some(c_perf);
                }
                // Only add GPU Engine wildcard when NVML is absent (prevents iGPU overhead/double-counting
                // on desktops with a discrete NVIDIA GPU).
                if nvml.is_none() {
                    let mut c_gpu: isize = 0;
                    if PdhAddEnglishCounterW(
                        pdh_query,
                        w!("\\GPU Engine(*)\\Utilization Percentage"),
                        0,
                        &mut c_gpu,
                    ) == 0
                    {
                        gpu_engine_counter = Some(c_gpu);
                    }
                }
                if energy_meter_counter.is_some()
                    || power_meter_counter.is_some()
                    || util_counter.is_some()
                    || gpu_engine_counter.is_some()
                {
                    let _ = PdhCollectQueryData(pdh_query);
                } else {
                    let _ = PdhCloseQuery(pdh_query);
                    pdh_query = 0;
                }
            }
        }

        let http_cache = Arc::new(Mutex::new(HashMap::new()));
        let probe_results_gen = Arc::new(AtomicU64::new(0));
        let probe_pool = ProbePool::new(
            Arc::clone(&http_cache),
            Arc::clone(&probe_results_gen),
            Arc::clone(&probing_allowed),
            wake_cb,
        );

        Self {
            sys: None,
            num_cores,
            physical_packages,
            procs: ProcTable::new(),
            cpu_perf,
            disk_sampler: None,
            disk_sampler_tried: false,
            disk_was_needed: false,
            net_sampler,
            nvml,
            nvml_device_count,
            nvml_device_name,
            vendor_gpu: VendorGpuProbe::new(),
            cached_gpu_util: None,
            last_nvml_retry: Instant::now(),
            pdh_query,
            energy_meter_counter,
            rapl_exact_counters: Vec::new(),
            rapl_exact_source: CpuSource::Estimated,
            rapl_exact_primed: false,
            rapl_exact_misses: 0,
            rapl_recovery: RaplRecoveryState::new(),
            power_meter_counter,
            util_counter,
            perf_counter,
            cpu_name: cpu_name.clone(),
            cpu_base_mhz,
            net_etw,
            last_etw_rates: HashMap::new(),
            hover_gpu_pdh: None,
            hover_gpu_primed_at: None,
            hover_gpu_last_used: None,
            gpu_needs_reprime_wake: false,
            gpu_engine_counter,
            pdh_array_buf: Vec::new(),
            cpu_by_name: HashMap::with_capacity(64),
            mem_by_name: HashMap::with_capacity(128),
            disk_by_name: HashMap::with_capacity(64),
            rep_pid_by_name: HashMap::with_capacity(64),
            pid_to_meta: HashMap::with_capacity(512),
            exe_path_cache: HashMap::with_capacity(64),
            cached_cpu_detail: None,
            cached_ram_detail: None,
            cached_gpu_detail: None,
            cached_disk_detail: None,
            cached_net_detail: None,
            cached_top_procs: Vec::new(),
            cached_top_moment: Vec::new(),
            last_proc_sample_at: None,
            last_port_scan_at: None,
            last_ram_groups_at: None,
            cached_fg_hwnd: 0,
            cached_fg_name: None,
            last_hw_w: 0.0,
            battery_paths: Vec::new(),
            tick_count: 0,
            ports_were_wanted: false,
            port_first_seen: HashMap::new(),
            http_cache,
            probe_results_gen,
            last_seen_probe_gen: 0,
            probing_allowed,
            probe_pool,
            last_sys_view: SysMonView {
                cpu_name,
                cpu_threads: num_cores.round() as u32,
                ..Default::default()
            },
            last_hover_detail: None,
        }
    }

    /// Resets RAPL discovery backoff after waking from standby/hibernation so EMI counters
    /// re-attach immediately instead of staying stuck in fallback mode.
    pub fn notify_wake_from_sleep(&mut self) {
        self.rapl_recovery.reset_for_wake();
        self.rapl_exact_misses = 0;
        self.last_proc_sample_at = None;
    }

    /// Returns the warm cached `HoverDetailData` for `kind` (zero syscalls).
    pub fn cached_hover_detail(&self, kind: HoverKind) -> Option<&HoverDetailData> {
        match kind {
            HoverKind::Power => None,
            HoverKind::Cpu => self.cached_cpu_detail.as_ref(),
            HoverKind::Ram => self.cached_ram_detail.as_ref(),
            HoverKind::Gpu => self.cached_gpu_detail.as_ref(),
            HoverKind::Disk => self.cached_disk_detail.as_ref(),
            HoverKind::Net => self.cached_net_detail.as_ref(),
        }
    }

    /// Returns `true` once after opening/priming `\GPU Engine(*)` PDH so the sampler schedules a
    /// single 200 ms re-wake to collect sample 2 without blocking on back-to-back PDH calls.
    pub fn take_gpu_reprime_wake(&mut self) -> bool {
        std::mem::take(&mut self.gpu_needs_reprime_wake)
    }

    /// Hover-detail-only fast path invoked when `hover_wake_cb` wakes the sampler `< 250 ms`
    /// after the last regular tick. NEVER calls `NetSampler::sample()`, `NetEtwMonitor::drain_rates()`,
    /// `CpuPerfSampler::sample()`, or `ProcTable::sample()`, preventing rate corruption.
    pub fn sample_hover_detail_only(&mut self, kind: HoverKind) -> Option<HoverDetailData> {
        let detail = match kind {
            HoverKind::Power => None,
            HoverKind::Cpu => {
                if self.cached_cpu_detail.is_none() && !self.cpu_by_name.is_empty() {
                    self.cached_cpu_detail = Some(self.build_cpu_hover_detail());
                }
                self.cached_cpu_detail.clone()
            }
            HoverKind::Ram => {
                if self.cached_ram_detail.is_none() && !self.mem_by_name.is_empty() {
                    self.cached_ram_detail = Some(self.build_ram_hover_detail());
                }
                self.cached_ram_detail.clone()
            }
            HoverKind::Gpu => {
                let d = self.sample_gpu_hover_detail();
                Some(d)
            }
            HoverKind::Disk => {
                if self.cached_disk_detail.is_none() && !self.disk_by_name.is_empty() {
                    self.cached_disk_detail = Some(self.build_disk_hover_detail());
                }
                self.cached_disk_detail.clone()
            }
            HoverKind::Net => {
                let d = self.sample_net_hover_detail();
                self.cached_net_detail = Some(d.clone());
                Some(d)
            }
        };
        self.last_hover_detail = detail.clone();
        detail
    }

    fn resolve_exe_path_cached(&mut self, pid: u32) -> Option<String> {
        const MAX_EXE_PATH_CACHE: usize = 256;
        if pid <= 4 {
            return None;
        }
        let ct = self.pid_to_meta.get(&pid).map_or(0, |(_, c)| *c);
        let key = (pid, ct);
        if let Some(cached) = self.exe_path_cache.get(&key) {
            return cached.clone();
        }
        if self.exe_path_cache.len() >= MAX_EXE_PATH_CACHE {
            self.exe_path_cache.retain(|&(p, c), _| {
                self.pid_to_meta
                    .get(&p)
                    .is_some_and(|&(_, cur_ct)| cur_ct == c)
            });
            if self.exe_path_cache.len() >= MAX_EXE_PATH_CACHE {
                self.exe_path_cache.clear();
            }
        }
        let resolved = resolve_process_exe_path(pid);
        self.exe_path_cache.insert(key, resolved.clone());
        resolved
    }

    fn build_cpu_hover_detail(&mut self) -> HoverDetailData {
        let mut grouped = Vec::with_capacity(self.cpu_by_name.len());
        for (n, &(cnt, pct)) in &self.cpu_by_name {
            if pct < 0.05 {
                continue;
            }
            let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
            grouped.push(GroupedAppItem {
                name: friendly_process_title(n),
                count: cnt.max(1),
                rep_pid,
                primary_val: (pct * 10.0).round() / 10.0,
                secondary_val: 0.0,
                tag: None,
            });
        }
        let (top, rc, rp, rs) = split_top_and_rest(grouped, 5);
        let rows = top
            .into_iter()
            .map(|g| HoverProcessRow {
                exe_path: self.resolve_exe_path_cached(g.rep_pid),
                name: g.name,
                count: g.count,
                primary_val: g.primary_val,
                secondary_val: 0.0,
                tag: g.tag,
            })
            .collect();
        HoverDetailData {
            kind: HoverKind::Cpu,
            rows,
            rest_count: rc,
            rest_primary: (rp * 10.0).round() / 10.0,
            rest_secondary: rs,
            net_etw_active: self.net_etw.is_some(),
        }
    }

    fn build_ram_hover_detail(&mut self) -> HoverDetailData {
        let mut grouped = Vec::with_capacity(self.mem_by_name.len());
        for (n, &(cnt, mem)) in &self.mem_by_name {
            if mem == 0 {
                continue;
            }
            let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
            grouped.push(GroupedAppItem {
                name: friendly_process_title(n),
                count: cnt.max(1),
                rep_pid,
                primary_val: mem as f64,
                secondary_val: 0.0,
                tag: None,
            });
        }
        let (top, rc, rp, rs) = split_top_and_rest(grouped, 5);
        let rows = top
            .into_iter()
            .map(|g| HoverProcessRow {
                exe_path: self.resolve_exe_path_cached(g.rep_pid),
                name: g.name,
                count: g.count,
                primary_val: g.primary_val,
                secondary_val: 0.0,
                tag: g.tag,
            })
            .collect();
        HoverDetailData {
            kind: HoverKind::Ram,
            rows,
            rest_count: rc,
            rest_primary: rp,
            rest_secondary: rs,
            net_etw_active: self.net_etw.is_some(),
        }
    }

    fn build_disk_hover_detail(&mut self) -> HoverDetailData {
        let mut grouped = Vec::with_capacity(self.disk_by_name.len());
        for (n, &(cnt, read_bps, write_bps)) in &self.disk_by_name {
            if read_bps < 1.0 && write_bps < 1.0 {
                continue;
            }
            let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
            grouped.push(GroupedAppItem {
                name: friendly_process_title(n),
                count: cnt.max(1),
                rep_pid,
                primary_val: read_bps,
                secondary_val: write_bps,
                tag: None,
            });
        }
        // Sort by combined read + write B/s descending (so write-heavy apps rank accurately!).
        grouped.sort_by(|a, b| {
            (b.primary_val + b.secondary_val)
                .partial_cmp(&(a.primary_val + a.secondary_val))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.name.cmp(&b.name))
        });
        let (top, rc, rp, rs) = if grouped.len() <= 5 {
            (grouped, 0usize, 0.0, 0.0)
        } else {
            let rest = grouped.split_off(5);
            let rest_cnt: usize = rest.iter().map(|r| r.count.max(1)).sum();
            let rest_r: f64 = rest.iter().map(|r| r.primary_val).sum();
            let rest_w: f64 = rest.iter().map(|r| r.secondary_val).sum();
            (grouped, rest_cnt, rest_r, rest_w)
        };
        let rows = top
            .into_iter()
            .map(|g| HoverProcessRow {
                exe_path: self.resolve_exe_path_cached(g.rep_pid),
                name: g.name,
                count: g.count,
                primary_val: g.primary_val,
                secondary_val: g.secondary_val,
                tag: None,
            })
            .collect();
        HoverDetailData {
            kind: HoverKind::Disk,
            rows,
            rest_count: rc,
            rest_primary: rp,
            rest_secondary: rs,
            net_etw_active: self.net_etw.is_some(),
        }
    }

    fn ensure_energy_wildcard(&mut self) {
        if self.energy_meter_counter.is_some() || !self.rapl_exact_counters.is_empty() {
            return;
        }
        unsafe {
            if self.pdh_query == 0 && PdhOpenQueryW(PCWSTR::null(), 0, &mut self.pdh_query) != 0 {
                self.pdh_query = 0;
                return;
            }
            let mut c_energy: isize = 0;
            if PdhAddEnglishCounterW(
                self.pdh_query,
                w!("\\Energy Meter(*)\\Power"),
                0,
                &mut c_energy,
            ) == 0
            {
                self.energy_meter_counter = Some(c_energy);
                let _ = PdhCollectQueryData(self.pdh_query);
            }
        }
    }

    fn ensure_gpu_engine_counter(&mut self) {
        if self.gpu_engine_counter.is_some() {
            return;
        }
        unsafe {
            if self.pdh_query == 0 && PdhOpenQueryW(PCWSTR::null(), 0, &mut self.pdh_query) != 0 {
                self.pdh_query = 0;
                return;
            }
            let mut c_gpu: isize = 0;
            if PdhAddEnglishCounterW(
                self.pdh_query,
                w!("\\GPU Engine(*)\\Utilization Percentage"),
                0,
                &mut c_gpu,
            ) == 0
            {
                self.gpu_engine_counter = Some(c_gpu);
                let _ = PdhCollectQueryData(self.pdh_query);
            }
        }
    }

    /// One measurement. Passive port enumeration runs while expanded on Live or System
    /// (zero port scans while collapsed); active HTTP probing runs ONLY on explicit manual
    /// trigger or opt-in `auto_probe_web_uis` while the System tab is open (`probing_wanted`).
    pub fn sample(&mut self, sys_addon: bool, port_opts: PortScanOpts) -> RawSensorSample {
        // Keep ProbePool worker gate synchronized with current visibility and tab.
        // Passive Live-tab port reads (`ports_wanted && !probing_wanted`) MUST NEVER enable probing.
        let allow_probe =
            port_opts.expanded && (port_opts.probing_wanted || port_opts.scan_web_requested);
        self.probing_allowed.store(allow_probe, Ordering::Release);

        // 1. Query PDH (multi-socket EMI RAPL, Power Meter fallback, Processor Utility %)
        let mut cpu_w: Option<f64> = None;
        let mut cpu_source = CpuSource::Estimated;
        let mut pdh_util: Option<f64> = None;
        let mut pdh_perf_pct: Option<f64> = None;
        let mut pdh_collected = false;
        let hover_kind_opt = HoverKind::from_u8(port_opts.hover_kind);
        let want_hover_cpu = hover_kind_opt == Some(HoverKind::Cpu);
        let want_hover_ram = hover_kind_opt == Some(HoverKind::Ram);
        let want_hover_gpu = hover_kind_opt == Some(HoverKind::Gpu);
        let want_hover_disk = hover_kind_opt == Some(HoverKind::Disk);
        let want_hover_net = hover_kind_opt == Some(HoverKind::Net);

        let now_sample = Instant::now();
        // If RAPL previously dropped out (e.g. standby transition), re-open discovery on backoff.
        if cpu_w.is_none()
            && self.rapl_exact_counters.is_empty()
            && self.energy_meter_counter.is_none()
            && self.rapl_recovery.should_probe(now_sample)
        {
            self.ensure_energy_wildcard();
        }

        if self.pdh_query != 0 {
            unsafe {
                if PdhCollectQueryData(self.pdh_query) == 0 {
                    pdh_collected = true;
                    // Fast path: direct scalar RAPL counters locked in after initial wildcard probe.
                    if !self.rapl_exact_counters.is_empty() {
                        let mut sum_mw = 0.0;
                        let mut valid_n = 0usize;
                        for &c_rapl in &self.rapl_exact_counters {
                            let mut val = PDH_FMT_COUNTERVALUE::default();
                            if PdhGetFormattedCounterValue(c_rapl, PDH_FMT_DOUBLE, None, &mut val)
                                == 0
                                && (val.CStatus == PDH_CSTATUS_VALID_DATA
                                    || val.CStatus == PDH_CSTATUS_NEW_DATA)
                            {
                                let mw = val.Anonymous.doubleValue;
                                if mw.is_finite() && mw > 0.1 && mw < 1_000_000.0 {
                                    sum_mw += mw;
                                    valid_n += 1;
                                }
                            }
                        }
                        if valid_n > 0 && sum_mw > 0.1 {
                            cpu_w = Some((sum_mw / 1000.0 * 100.0).round() / 100.0);
                            cpu_source = self.rapl_exact_source;
                            self.rapl_exact_primed = true;
                            self.rapl_exact_misses = 0;
                            self.rapl_recovery.record_success();
                        } else if !self.rapl_exact_primed {
                            // P1-4: first regular tick after adding exact handles serves as the
                            // PDH prime sample without issuing a second mid-tick collect that would
                            // reset shared `util_counter`/`perf_counter` delta windows!
                            self.rapl_exact_primed = true;
                        } else {
                            // F-13: require 3 consecutive misses before tearing down exact handles
                            // so a single transient 0.0 mW tick never forces re-discovery backoff.
                            self.rapl_exact_misses = self.rapl_exact_misses.saturating_add(1);
                            if self.rapl_exact_misses >= 3 {
                                for c_old in self.rapl_exact_counters.drain(..) {
                                    let _ = PdhRemoveCounter(c_old);
                                }
                                self.rapl_exact_misses = 0;
                                self.rapl_exact_primed = false;
                                self.rapl_recovery.record_miss(now_sample);
                            }
                        }
                    } else if let Some(c_energy) = self.energy_meter_counter {
                        if self.rapl_recovery.should_probe(now_sample) {
                            // Discovery path: wildcard `\Energy Meter(*)\Power` with physical-socket
                            // deduplication (`F-14`), ignoring `_Total` and sub-dies when `PKG` exists.
                            let items = read_pdh_double_array(c_energy, &mut self.pdh_array_buf);
                            if let Some((w, src, matched_names)) =
                                select_rapl_cpu_power_dedup(&items, self.physical_packages)
                            {
                                cpu_w = Some(w);
                                cpu_source = src;
                                self.rapl_exact_misses = 0;
                                self.rapl_recovery.record_success();
                                // Replace wildcard with direct scalar counters for discovered RAPL
                                // instance(s) to avoid per-tick wildcard enumeration & threadpool churn.
                                let mut exact = Vec::with_capacity(matched_names.len());
                                for name in &matched_names {
                                    let path_w: Vec<u16> = format!("\\Energy Meter({})\\Power", name)
                                        .encode_utf16()
                                        .chain(std::iter::once(0))
                                        .collect();
                                    let mut h: isize = 0;
                                    if PdhAddEnglishCounterW(
                                        self.pdh_query,
                                        PCWSTR(path_w.as_ptr()),
                                        0,
                                        &mut h,
                                    ) == 0
                                    {
                                        exact.push(h);
                                    }
                                }
                                if exact.len() == matched_names.len() && !exact.is_empty() {
                                    let _ = PdhRemoveCounter(c_energy);
                                    self.energy_meter_counter = None;
                                    self.rapl_exact_counters = exact;
                                    self.rapl_exact_source = src;
                                    self.rapl_exact_primed = false;
                                    if self.gpu_engine_counter.is_none() {
                                        self.pdh_array_buf = Vec::new();
                                    }
                                } else {
                                    for h in exact {
                                        let _ = PdhRemoveCounter(h);
                                    }
                                }
                            } else {
                                self.rapl_recovery.record_miss(now_sample);
                            }
                        }
                    }

                    // Tier 3: `\Power Meter(_Total)\Power` fallback (OEM laptops / ACPI 4.0 meters).
                    if cpu_w.is_none() {
                        if let Some(c_pm) = self.power_meter_counter {
                            let mut val = PDH_FMT_COUNTERVALUE::default();
                            if PdhGetFormattedCounterValue(c_pm, PDH_FMT_DOUBLE, None, &mut val)
                                == 0
                                && (val.CStatus == PDH_CSTATUS_VALID_DATA
                                    || val.CStatus == PDH_CSTATUS_NEW_DATA)
                            {
                                let mw = val.Anonymous.doubleValue;
                                if mw.is_finite() && mw > 0.1 && mw < 1_000_000.0 {
                                    cpu_w = Some((mw / 1000.0 * 100.0).round() / 100.0);
                                    cpu_source = CpuSource::PowerMeter;
                                }
                            }
                        }
                    }

                    if let Some(c_util) = self.util_counter {
                        let mut val = PDH_FMT_COUNTERVALUE::default();
                        if PdhGetFormattedCounterValue(c_util, PDH_FMT_DOUBLE, None, &mut val) == 0
                            && (val.CStatus == PDH_CSTATUS_VALID_DATA
                                || val.CStatus == PDH_CSTATUS_NEW_DATA)
                        {
                            let u = val.Anonymous.doubleValue;
                            if u >= 0.0 && u.is_finite() {
                                pdh_util = Some((u * 10.0).round() / 10.0);
                            }
                        }
                    }
                    if want_hover_cpu || port_opts.expanded {
                        if let Some(c_perf) = self.perf_counter {
                            let mut val = PDH_FMT_COUNTERVALUE::default();
                            if PdhGetFormattedCounterValue(c_perf, PDH_FMT_DOUBLE, None, &mut val)
                                == 0
                                && (val.CStatus == PDH_CSTATUS_VALID_DATA
                                    || val.CStatus == PDH_CSTATUS_NEW_DATA)
                            {
                                let p = val.Anonymous.doubleValue;
                                if p.is_finite() && p > 0.0 && p < 400.0 {
                                    pdh_perf_pct = Some(p);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Primary CPU %: Windows Task-Manager-accurate single-syscall `NtQuerySystemInformation`
        // (zero-admin). Falls back to PDH `% Processor Utility`, then lazy `sysinfo`.
        let util = match self.cpu_perf.sample().or(pdh_util) {
            Some(u) => u.clamp(0.0, 100.0),
            None => {
                let sys = self.sys.get_or_insert_with(System::new);
                sys.refresh_cpu_usage();
                (sys.global_cpu_usage() as f64).clamp(0.0, 100.0)
            }
        };

        if self.cpu_base_mhz > 0 {
            if let Some(p) = pdh_perf_pct {
                let ghz = (self.cpu_base_mhz as f64 / 1000.0) * (p / 100.0);
                self.last_sys_view.cpu_ghz = Some((ghz * 100.0).round() / 100.0);
            }
        }
        self.last_sys_view.cpu_name = self.cpu_name.clone();
        self.last_sys_view.cpu_threads = self.num_cores.round() as u32;

        // Direct `GlobalMemoryStatusEx` / `GetPerformanceInfo` (< 2 µs, zero lag).
        let need_mem = sys_addon && (port_opts.expanded || port_opts.strip_shows_sys || want_hover_ram);
        if need_mem {
            if port_opts.expanded || want_hover_ram {
                if let Some((total, used, avail, commit)) = query_memory_perf_info() {
                    self.last_sys_view.mem_total_b = total;
                    self.last_sys_view.mem_used_b = used;
                    self.last_sys_view.mem_avail_b = avail;
                    self.last_sys_view.mem_commit_b = commit;
                    if total > 0 {
                        self.last_sys_view.ram =
                            (((used as f64 / total as f64) * 100.0).clamp(0.0, 100.0) * 10.0)
                                .round()
                                / 10.0;
                    }
                } else if let Some(ram_pct) = query_ram_usage_pct() {
                    self.last_sys_view.ram = ram_pct;
                }
            } else if let Some(ram_pct) = query_ram_usage_pct() {
                self.last_sys_view.ram = ram_pct;
            } else {
                let sys = self.sys.get_or_insert_with(System::new);
                sys.refresh_memory_specifics(MemoryRefreshKind::new().with_ram());
                let total_mem = sys.total_memory().max(1) as f64;
                let used_mem = sys.used_memory() as f64;
                self.last_sys_view.ram = ((used_mem / total_mem) * 100.0).clamp(0.0, 100.0);
            }
        }

        // Poll-gated lazy system-wide PhysicalDisk PDH telemetry (`P2-1`):
        // - Zero PDH query opened until `need_disk` becomes `true`.
        // - Re-primes on `false -> true` transitions (never reports stale multi-minute rates).
        // - Clears disk metrics back to `0.0` when `need_disk` becomes `false`.
        let need_disk = sys_addon
            && (port_opts.strip_shows_disk || port_opts.expanded || want_hover_disk);
        if need_disk {
            let mut just_created = false;
            if self.disk_sampler.is_none() && !self.disk_sampler_tried {
                self.disk_sampler_tried = true;
                self.disk_sampler = DiskSampler::new();
                just_created = self.disk_sampler.is_some();
            }
            if let Some(ref mut ds) = self.disk_sampler {
                if just_created {
                    // `DiskSampler::new()` already primed once; wait for the next tick's delta.
                    self.last_sys_view.disk_read_bps = 0.0;
                    self.last_sys_view.disk_write_bps = 0.0;
                    self.last_sys_view.disk_active_pct = 0.0;
                } else {
                    if !self.disk_was_needed {
                        ds.mark_unprimed();
                    }
                    let d = ds.sample();
                    self.last_sys_view.disk_read_bps = d.read_bps;
                    self.last_sys_view.disk_write_bps = d.write_bps;
                    self.last_sys_view.disk_active_pct = d.active_pct;
                }
            }
        } else if self.disk_was_needed {
            self.last_sys_view.disk_read_bps = 0.0;
            self.last_sys_view.disk_write_bps = 0.0;
            self.last_sys_view.disk_active_pct = 0.0;
        }
        self.disk_was_needed = need_disk;

        // 2. Query GPU: Multi-GPU NVIDIA NVML (60 s recovery) -> AMD ADL2 / Intel IGCL -> PDH GPU Engine
        if self.nvml.is_none() && self.last_nvml_retry.elapsed() >= NVML_RETRY_INTERVAL {
            self.last_nvml_retry = Instant::now();
            self.nvml = Nvml::init().ok();
            self.nvml_device_count = self
                .nvml
                .as_ref()
                .and_then(|n| n.device_count().ok())
                .filter(|&c| c > 0);
            self.nvml_device_name = self
                .nvml
                .as_ref()
                .and_then(|n| n.device_by_index(0).ok())
                .and_then(|d| d.name().ok());
        }

        let mut gpu_w: Option<f64> = None;
        let mut gpu_util: Option<f64> = None;
        let mut gpu_temp: Option<f64> = None;
        let mut gpu_name: Option<String> = None;
        let mut gpu_source = GpuSource::IdleOnly;
        let mut nvml_alive = false;
        let mut nvml_lost = false;

        if let Some(ref nvml) = self.nvml {
            let count = if port_opts.expanded || self.nvml_device_count.is_none() {
                match nvml.device_count() {
                    Ok(c) if c > 0 => {
                        self.nvml_device_count = Some(c);
                        Some(c)
                    }
                    _ => {
                        self.nvml_device_count = None;
                        None
                    }
                }
            } else {
                self.nvml_device_count
            };

            if let Some(count) = count {
                // Keep GPU utilization fresh every tick whenever expanded, GPU pill is visible,
                // or estimated mode needs utilization.
                let want_power = !port_opts.mode_estimated;
                let want_util = port_opts.expanded
                    || port_opts.strip_shows_gpu
                    || port_opts.mode_estimated
                    || want_hover_gpu
                    || self.tick_count == 0;
                let want_temp = port_opts.expanded || want_hover_gpu;
                let want_vram = port_opts.expanded || want_hover_gpu;

                let mut sum_w = 0.0;
                let mut any_w = false;
                let mut max_util: Option<f64> = None;
                let mut max_temp: Option<f64> = None;
                let mut vram_used: u64 = 0;
                let mut vram_total: u64 = 0;
                let mut any_ok = false;

                for idx in 0..count {
                    if let Ok(dev) = nvml.device_by_index(idx) {
                        let mut dev_power_ok = false;
                        if want_power {
                            if let Ok(mw) = dev.power_usage() {
                                sum_w += (mw as f64) / 1000.0;
                                any_w = true;
                                any_ok = true;
                                dev_power_ok = true;
                            }
                        }
                        if want_util || (want_power && !dev_power_ok) {
                            if let Ok(rates) = dev.utilization_rates() {
                                let u = rates.gpu as f64;
                                max_util = Some(max_util.map_or(u, |m| m.max(u)));
                                any_ok = true;
                            }
                        }
                        if want_temp {
                            if let Ok(temp) = dev.temperature(
                                nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu,
                            ) {
                                let t = temp as f64;
                                max_temp = Some(max_temp.map_or(t, |m| m.max(t)));
                                any_ok = true;
                            }
                        }
                        if want_vram {
                            if let Ok(mem) = dev.memory_info() {
                                vram_used = vram_used.saturating_add(mem.used);
                                vram_total = vram_total.saturating_add(mem.total);
                            }
                        }
                    }
                }
                if want_vram && vram_total > 0 {
                    self.last_sys_view.gpu_vram_used_b = vram_used;
                    self.last_sys_view.gpu_vram_total_b = vram_total;
                }

                if any_ok {
                    nvml_alive = true;
                    if max_util.is_some() {
                        self.cached_gpu_util = max_util;
                    }
                    gpu_util = max_util.or(self.cached_gpu_util);
                    gpu_temp = max_temp;
                    gpu_name = self.nvml_device_name.clone();
                    if any_w {
                        gpu_w = Some((sum_w * 100.0).round() / 100.0);
                        gpu_source = GpuSource::Nvml;
                    } else if gpu_util.is_some() {
                        gpu_source = GpuSource::PdhEstimated;
                    }
                    // Release PDH GPU Engine wildcard if it had been opened while NVML was absent.
                    if let Some(c_gpu) = self.gpu_engine_counter.take() {
                        unsafe {
                            let _ = PdhRemoveCounter(c_gpu);
                        }
                    }
                } else {
                    nvml_lost = true;
                }
            } else {
                nvml_lost = true;
            }
        }
        if nvml_lost {
            self.nvml = None;
            self.nvml_device_count = None;
            self.nvml_device_name = None;
            self.cached_gpu_util = None;
            self.last_nvml_retry = Instant::now();
        }

        // Non-NVIDIA zero-admin fallback: try AMD ADL2 / Intel IGCL first, then PDH GPU Engine.
        if !nvml_alive {
            let cpu_rapl_active = cpu_source != CpuSource::Estimated && cpu_w.is_some();
            let vendor_list = self.vendor_gpu.sample_all();
            if let Some(picked) = select_gpu_reading(None::<VendorGpuReading>, vendor_list, cpu_rapl_active) {
                gpu_w = picked.power_w;
                gpu_util = picked.util_pct;
                gpu_temp = picked.temp_c;
                gpu_name = picked.name;
                gpu_source = if picked.power_w.is_some() {
                    picked.source
                } else if picked.util_pct.is_some() {
                    GpuSource::PdhEstimated
                } else {
                    GpuSource::IdleOnly
                };
            }
            if gpu_util.is_none() {
                self.ensure_gpu_engine_counter();
                if pdh_collected {
                    if let Some(c_gpu) = self.gpu_engine_counter {
                        let items = unsafe { read_pdh_double_array(c_gpu, &mut self.pdh_array_buf) };
                        if let Some(u) = aggregate_pdh_gpu_engine(&items) {
                            gpu_util = Some((u * 10.0).round() / 10.0);
                            if gpu_w.is_none() {
                                gpu_source = GpuSource::PdhEstimated;
                            }
                        }
                    }
                }
            }
        }

        // 3. Laptop / UPS Battery Sensor (zero overhead on desktops via BatteryFlag & 128)
        let battery = self.poll_battery();

        // 4. Process attribution & collapsed-mode time-based gating
        let approx_hw_w = cpu_w.unwrap_or(util * 1.2)
            + gpu_w.unwrap_or(gpu_util.unwrap_or(0.0) * 2.0);
        let power_jump =
            self.tick_count > 0 && (approx_hw_w - self.last_hw_w).abs() > POWER_JUMP_PROC_W;
        self.last_hw_w = approx_hw_w;

        let passive_ports_open = port_opts.expanded && port_opts.ports_wanted;
        let opened_system_now = passive_ports_open && !self.ports_were_wanted;
        let ram_groups_due = self
            .last_ram_groups_at
            .is_none_or(|t| now_sample.duration_since(t) >= Duration::from_secs(3));
        let rebuild_system_procs = sys_addon && passive_ports_open && (opened_system_now || ram_groups_due);

        let proc_due = self
            .last_proc_sample_at
            .is_none_or(|t| now_sample.duration_since(t) >= COLLAPSED_PROC_INTERVAL);
        let run_full_procs = port_opts.expanded
            || want_hover_cpu
            || want_hover_ram
            || want_hover_gpu
            || want_hover_disk
            || want_hover_net
            || proc_due
            || power_jump
            || (port_opts.expanded && port_opts.scan_web_requested);

        let mut system_raw_procs: Vec<ProcessEntry> = Vec::new();
        let mut system_pids_by_name: HashMap<String, Vec<u32>> = HashMap::new();

        let (top_vec, top_moment_vec) = if run_full_procs {
            self.last_proc_sample_at = Some(now_sample);
            self.cpu_by_name.clear();
            self.pid_to_meta.clear();
            self.mem_by_name.clear();
            self.disk_by_name.clear();
            self.rep_pid_by_name.clear();

            for proc_info in self.procs.sample() {
                if proc_info.name.is_empty() {
                    continue; // idle process
                }
                let clean = strip_exe_suffix(&proc_info.name);
                self.pid_to_meta
                    .insert(proc_info.pid, (clean.to_string(), proc_info.create_time));

                if let Some(rep) = self.rep_pid_by_name.get_mut(clean) {
                    if proc_info.mem >= rep.1 {
                        *rep = (proc_info.pid, proc_info.mem);
                    }
                } else {
                    self.rep_pid_by_name
                        .insert(clean.to_string(), (proc_info.pid, proc_info.mem));
                }

                let c = (proc_info.cpu / self.num_cores).clamp(0.0, 100.0);
                let proc_disk_bps = proc_info.disk_read_bps + proc_info.disk_write_bps;

                if rebuild_system_procs
                    && (proc_info.mem > 0 || c > 0.05 || proc_disk_bps > 0.0)
                {
                    system_raw_procs.push(ProcessEntry {
                        pid: proc_info.pid,
                        parent_pid: proc_info.parent_pid,
                        create_time: proc_info.create_time,
                        name: clean.to_string(),
                        title: friendly_process_title(clean),
                        exe_path: None,
                        cpu: (c * 10.0).round() / 10.0,
                        mem: proc_info.mem,
                        disk_bps: proc_disk_bps,
                        net_bps: None,
                    });
                }

                if is_skip_proc(clean) {
                    continue;
                }
                if rebuild_system_procs {
                    system_pids_by_name
                        .entry(clean.to_string())
                        .or_default()
                        .push(proc_info.pid);
                }
                if c > 0.05 || want_hover_cpu {
                    if let Some(e) = self.cpu_by_name.get_mut(clean) {
                        e.0 += 1;
                        e.1 += c;
                    } else {
                        self.cpu_by_name.insert(clean.to_string(), (1, c));
                    }
                }
                if proc_info.mem > 0 {
                    if let Some(entry) = self.mem_by_name.get_mut(clean) {
                        entry.0 += 1;
                        entry.1 += proc_info.mem;
                    } else {
                        self.mem_by_name
                            .insert(clean.to_string(), (1, proc_info.mem));
                    }
                }
                if proc_info.disk_read_bps > 0.0 || proc_info.disk_write_bps > 0.0 {
                    if let Some(d) = self.disk_by_name.get_mut(clean) {
                        d.0 += 1;
                        d.1 += proc_info.disk_read_bps;
                        d.2 += proc_info.disk_write_bps;
                    } else {
                        self.disk_by_name.insert(
                            clean.to_string(),
                            (1, proc_info.disk_read_bps, proc_info.disk_write_bps),
                        );
                    }
                }
            }

            // Prune `exe_path_cache` to alive `(pid, create_time)` keys on each full process sample.
            if !self.exe_path_cache.is_empty() {
                self.exe_path_cache.retain(|&(pid, ct), _| {
                    self.pid_to_meta
                        .get(&pid)
                        .is_some_and(|&(_, cur_ct)| cur_ct == ct)
                });
            }

            // Keep warm CPU, RAM & Disk top-5 hover details updated from this process sample (zero extra
            // syscalls thanks to `exe_path_cache`), so Frame 0 on hover open / pill switch is always populated.
            let cpu_detail = self.build_cpu_hover_detail();
            let ram_detail = self.build_ram_hover_detail();
            let disk_detail = self.build_disk_hover_detail();
            self.cached_cpu_detail = Some(cpu_detail);
            self.cached_ram_detail = Some(ram_detail);
            self.cached_disk_detail = Some(disk_detail);

            self.last_hover_detail = match hover_kind_opt {
                Some(HoverKind::Cpu) => self.cached_cpu_detail.clone(),
                Some(HoverKind::Ram) => self.cached_ram_detail.clone(),
                Some(HoverKind::Disk) => self.cached_disk_detail.clone(),
                _ => self.last_hover_detail.take().filter(|d| Some(d.kind) == hover_kind_opt),
            };

            let mut top: Vec<TopProcSample> = self
                .cpu_by_name
                .iter()
                .filter(|(_, &(_, v))| v > 0.2)
                .map(|(k, &(_, v))| TopProcSample {
                    n: k.clone(),
                    c: (v * 10.0).round() / 10.0,
                })
                .collect();
            top.sort_by(|a, b| b.c.partial_cmp(&a.c).unwrap_or(std::cmp::Ordering::Equal));
            top.truncate(4);
            self.cached_top_procs = top.clone();

            // Compact top-3 app snapshot (CPU% desc with RAM fallback) for clickable timeline moments.
            let mut moment_candidates: Vec<(&str, f64, u64)> =
                Vec::with_capacity(self.cpu_by_name.len().max(self.mem_by_name.len()));
            for (name, &(_, cpu_pct)) in &self.cpu_by_name {
                let mem_b = self.mem_by_name.get(name).map_or(0, |&(_, m)| m);
                let cpu_r = if cpu_pct.is_finite() {
                    (cpu_pct.clamp(0.0, 100.0) * 10.0).round() / 10.0
                } else {
                    0.0
                };
                if cpu_r > 0.0 || mem_b >= 1_048_576 {
                    moment_candidates.push((name.as_str(), cpu_r, mem_b));
                }
            }
            for (name, &(_, mem_b)) in &self.mem_by_name {
                if !self.cpu_by_name.contains_key(name) && mem_b >= 1_048_576 {
                    moment_candidates.push((name.as_str(), 0.0, mem_b));
                }
            }
            moment_candidates.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| a.0.cmp(b.0))
            });
            let top_moment: Vec<crate::session::MomentApp> = moment_candidates
                .into_iter()
                .take(3)
                .map(|(n, c, m)| crate::session::MomentApp::new(n, c, m))
                .collect();
            self.cached_top_moment = top_moment.clone();

            (top, top_moment)
        } else {
            (self.cached_top_procs.clone(), self.cached_top_moment.clone())
        };

        // 5. Foreground window process (only needed while expanded or during a sudden power jump)
        let fg = if port_opts.expanded || power_jump {
            self.lookup_foreground_process()
        } else {
            None
        };

        // 6. System Add-on (CPU, RAM, GPU, Hotplug-Safe Network without VPN Double-Count, Ports)
        if let Some(ref mut etw) = self.net_etw {
            let drained = etw.drain_rates();
            if !drained.is_empty() {
                self.last_etw_rates = drained;
            } else {
                self.last_etw_rates.clear();
            }
            // Keep warm Net hover detail populated when ETW is active.
            self.cached_net_detail = Some(self.sample_net_hover_detail());
        }

        // Keep per-PID PDH `\GPU Engine(*)` warm across the hover session; close after > 10 s idle!
        if want_hover_gpu {
            self.last_hover_detail = Some(self.sample_gpu_hover_detail());
        } else if self
            .hover_gpu_last_used
            .is_some_and(|t| now_sample.duration_since(t) >= Duration::from_secs(10))
        {
            if let Some((q, _, _)) = self.hover_gpu_pdh.take() {
                unsafe {
                    let _ = PdhCloseQuery(q);
                }
            }
            self.hover_gpu_primed_at = None;
            self.hover_gpu_last_used = None;
            self.gpu_needs_reprime_wake = false;
        }

        if want_hover_net {
            let d = self.sample_net_hover_detail();
            self.cached_net_detail = Some(d.clone());
            self.last_hover_detail = Some(d);
        } else if !want_hover_cpu && !want_hover_ram && !want_hover_gpu && !want_hover_disk {
            self.last_hover_detail = None;
        }

        if sys_addon {
            let (best_down, best_up, best_if, best_speed, best_type) = self.net_sampler.sample();
            // Keep the last name while idle, so the label does not flicker.
            if let Some(name) = best_if {
                if self.last_sys_view.net_if != name {
                    self.last_sys_view.net_if = name;
                }
                self.last_sys_view.net_link_bps = best_speed;
                self.last_sys_view.net_if_type = best_type;
            }

            self.last_sys_view.cpu = util;
            self.last_sys_view.gpu = gpu_util;
            self.last_sys_view.gpu_w = gpu_w;
            self.last_sys_view.gpu_temp = gpu_temp;
            if let Some(ref gname) = gpu_name {
                if self.last_sys_view.gpu_name != *gname {
                    self.last_sys_view.gpu_name = gname.clone();
                }
            }
            self.last_sys_view.down = best_down;
            self.last_sys_view.up = best_up;

            // Rebuild `sys_view.top` (up to 30 grouped apps) and `sys_view.processes` (up to 150
            // non-idle PIDs) ONLY while expanded & viewing the System tab (zero idle cost!).
            if rebuild_system_procs {
                self.last_ram_groups_at = Some(now_sample);
                let etw_active = self.net_etw.is_some();
                let mut all_groups: Vec<RamGroup> = self
                    .mem_by_name
                    .iter()
                    .map(|(n, &(count, mem))| {
                        let c = self.cpu_by_name.get(n).map_or(0.0, |&(_, pct)| pct);
                        let disk_bps = self
                            .disk_by_name
                            .get(n)
                            .map_or(0.0, |&(_, r, w)| r + w);
                        let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
                        let pids = system_pids_by_name.remove(n).unwrap_or_default();
                        let net_bps = etw_active.then(|| {
                            pids.iter()
                                .map(|pid| {
                                    self.last_etw_rates
                                        .get(pid)
                                        .map_or(0.0, |&(d, u)| d + u)
                                })
                                .sum()
                        });
                        RamGroup {
                            title: friendly_process_title(n),
                            n: n.clone(),
                            count,
                            mem,
                            cpu: (c * 10.0).round() / 10.0,
                            disk_bps,
                            net_bps,
                            rep_pid,
                            pids,
                        }
                    })
                    .collect();
                // Include any CPU- or Disk-active group absent from `mem_by_name`.
                for (n, &(count, r, w)) in &self.disk_by_name {
                    if !self.mem_by_name.contains_key(n) && (r + w) > 0.0 {
                        let c = self.cpu_by_name.get(n).map_or(0.0, |&(_, pct)| pct);
                        let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
                        let pids = system_pids_by_name.remove(n).unwrap_or_default();
                        let net_bps = etw_active.then(|| {
                            pids.iter()
                                .map(|pid| {
                                    self.last_etw_rates
                                        .get(pid)
                                        .map_or(0.0, |&(d, u)| d + u)
                                })
                                .sum()
                        });
                        all_groups.push(RamGroup {
                            title: friendly_process_title(n),
                            n: n.clone(),
                            count,
                            mem: 0,
                            cpu: (c * 10.0).round() / 10.0,
                            disk_bps: r + w,
                            net_bps,
                            rep_pid,
                            pids,
                        });
                    }
                }
                for (n, &(count, pct)) in &self.cpu_by_name {
                    if !self.mem_by_name.contains_key(n)
                        && !self.disk_by_name.contains_key(n)
                        && pct > 0.0
                    {
                        let rep_pid = self.rep_pid_by_name.get(n).map_or(0, |x| x.0);
                        let pids = system_pids_by_name.remove(n).unwrap_or_default();
                        let net_bps = etw_active.then(|| {
                            pids.iter()
                                .map(|pid| {
                                    self.last_etw_rates
                                        .get(pid)
                                        .map_or(0.0, |&(d, u)| d + u)
                                })
                                .sum()
                        });
                        all_groups.push(RamGroup {
                            title: friendly_process_title(n),
                            n: n.clone(),
                            count,
                            mem: 0,
                            cpu: (pct * 10.0).round() / 10.0,
                            disk_bps: 0.0,
                            net_bps,
                            rep_pid,
                            pids,
                        });
                    }
                }
                self.last_sys_view.top = Arc::new(select_top_process_groups(all_groups, 30));

                if etw_active {
                    for entry in &mut system_raw_procs {
                        let bps = self
                            .last_etw_rates
                            .get(&entry.pid)
                            .map_or(0.0, |&(d, u)| d + u);
                        entry.net_bps = Some(bps);
                    }
                }
                let mut selected_procs = select_top_process_entries(system_raw_procs, 150);
                for entry in &mut selected_procs {
                    entry.exe_path = self.resolve_exe_path_cached(entry.pid);
                }
                self.last_sys_view.processes = Arc::new(selected_procs);
            }

            // Stage 1 & Stage 2 port discovery: NEVER runs while collapsed!
            let cur_gen = self.probe_results_gen.load(Ordering::Acquire);
            let new_probe_results = cur_gen != self.last_seen_probe_gen;
            let port_scan_due = self
                .last_port_scan_at
                .is_none_or(|t| now_sample.duration_since(t) >= PORT_SCAN_OPEN_INTERVAL);
            if port_opts.expanded
                && (port_opts.ports_wanted || port_opts.scan_web_requested)
                && (opened_system_now
                    || port_opts.scan_web_requested
                    || new_probe_results
                    || port_scan_due)
            {
                self.last_seen_probe_gen = cur_gen;
                self.last_port_scan_at = Some(now_sample);
                self.refresh_ports_and_web(
                    port_opts.auto_probe_web_uis && port_opts.probing_wanted,
                    port_opts.scan_web_requested,
                );
            }
        }

        self.tick_count += 1;
        self.ports_were_wanted = passive_ports_open;

        RawSensorSample {
            cpu_w,
            util,
            gpu_w,
            gpu_util,
            gpu_temp,
            rapl_available: cpu_source != CpuSource::Estimated && cpu_w.is_some(),
            nv_available: matches!(
                gpu_source,
                GpuSource::Nvml | GpuSource::Adl | GpuSource::Igcl
            ) && gpu_w.is_some(),
            cpu_source,
            gpu_source,
            battery,
            active_monitor_count: None,
            wall_w: None,
            top: top_vec,
            top_moment: top_moment_vec,
            fg,
        }
    }

    fn lookup_foreground_process(&mut self) -> Option<String> {
        let hwnd: HWND = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            self.cached_fg_hwnd = 0;
            self.cached_fg_name = None;
            return None;
        }
        let hwnd_key = hwnd.0 as isize;
        if hwnd_key == self.cached_fg_hwnd && self.cached_fg_name.is_some() {
            return self.cached_fg_name.clone();
        }
        let mut fpid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut fpid));
        }
        if fpid == 0 {
            self.cached_fg_hwnd = 0;
            self.cached_fg_name = None;
            return None;
        }
        let name = query_process_image_basename(fpid)
            .or_else(|| self.pid_to_meta.get(&fpid).map(|(n, _)| n.clone()));
        self.cached_fg_hwnd = hwnd_key;
        self.cached_fg_name = name.clone();
        name
    }

    fn poll_battery(&mut self) -> BatteryInfo {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut sps) }.is_err() {
            return BatteryInfo::default();
        }
        // BatteryFlag bit 7 (128) = No system battery; 255 = unknown status. Zero overhead on desktops!
        if (sps.BatteryFlag & 128) != 0 || sps.BatteryFlag == 255 {
            self.battery_paths.clear();
            return BatteryInfo::default();
        }
        let on_battery = sps.ACLineStatus == 0;
        let percent = if sps.BatteryLifePercent <= 100 {
            Some(sps.BatteryLifePercent)
        } else {
            None
        };

        if self.battery_paths.is_empty() || self.tick_count.is_multiple_of(30) {
            self.battery_paths = enumerate_battery_device_paths();
        }

        let mut total_rate = 0.0;
        let mut any_rate = false;
        let mut need_refresh = false;
        for path_wide in &self.battery_paths {
            match query_battery_device_rate_w(path_wide, on_battery) {
                BatteryQuery::Rate(w) => {
                    total_rate += w;
                    any_rate = true;
                }
                BatteryQuery::Unknown => {}
                BatteryQuery::DeviceGone => {
                    need_refresh = true;
                }
            }
        }
        if need_refresh {
            self.battery_paths.clear();
        }

        BatteryInfo {
            present: true,
            on_battery,
            percent,
            rate_w: any_rate.then_some((total_rate * 100.0).round() / 100.0),
        }
    }

    fn refresh_ports_and_web(&mut self, auto_probe: bool, manual_scan: bool) {
        // Stage 1: 100% passive IPv4 + IPv6 listener enumeration (zero network packets).
        let raw_listeners = get_listening_tcp_ports();
        let my_pid = std::process::id();
        let mut dedup: HashMap<PortKey, (IpAddr, String)> = HashMap::new();

        for (addr, port, pid) in raw_listeners {
            if pid <= 4 || pid == my_pid || HIDDEN_SYSTEM_PORTS.contains(&port) {
                continue;
            }
            let (pname, create_time) = match self.pid_to_meta.get(&pid) {
                Some(meta) => meta.clone(),
                None => match query_process_image_basename(pid) {
                    Some(resolved) => (resolved, 0),
                    None => (format!("PID {}", pid), 0),
                },
            };
            if HIDDEN_SYSTEM_PROCS.iter().any(|s| pname.eq_ignore_ascii_case(s)) {
                continue;
            }
            let key: PortKey = (pid, create_time, port);
            let replace = match dedup.get(&key) {
                None => true,
                Some((prev_addr, _)) => prefer_listener_addr(addr, *prev_addr),
            };
            if replace {
                dedup.insert(key, (addr, pname));
            }
        }

        // Update dwell timestamps for Layer 4.
        let now = Instant::now();
        for &key in dedup.keys() {
            self.port_first_seen.entry(key).or_insert(now);
        }
        self.port_first_seen.retain(|k, _| dedup.contains_key(k));

        // Stage 2: Safe HTTP probing ONLY on explicit manual scan OR opt-in auto-probe while System tab is open.
        let mut jobs_to_submit: Vec<ProbeJob> = Vec::new();
        {
            let mut cache = self.http_cache.lock().unwrap_or_else(|e| e.into_inner());
            cache.retain(|k, _| dedup.contains_key(k));
            if manual_scan {
                // Clear completed entries so explicit user scans re-check currently open ports.
                cache.retain(|_, v| v.pending);
            }

            if manual_scan || auto_probe {
                for (&key, (addr, pname)) in &dedup {
                    let (_pid, create_time, port) = key;
                    let dwell = self
                        .port_first_seen
                        .get(&key)
                        .map(|t| now.duration_since(*t))
                        .unwrap_or(Duration::ZERO);
                    if !should_probe_socket(pname, create_time, port, dwell, manual_scan) {
                        continue;
                    }
                    // Negative misses and hits are cached for the socket lifetime `(pid, create_time, port)`.
                    if cache.contains_key(&key) {
                        continue;
                    }
                    cache.insert(
                        key,
                        CachedHttpProbe {
                            res: None,
                            pending: true,
                        },
                    );
                    jobs_to_submit.push(ProbeJob {
                        key,
                        ip: probe_target_ip(*addr),
                        port,
                    });
                }
            }
        }

        for job in jobs_to_submit {
            let key = job.key;
            if !self.probe_pool.submit(job) {
                let mut cache = self.http_cache.lock().unwrap_or_else(|e| e.into_inner());
                cache.remove(&key);
            }
        }

        // Rebuild web list & all_ports list from Stage 2 cache + passive well-known dev hints.
        let cache = self.http_cache.lock().unwrap_or_else(|e| e.into_inner());
        let mut web_list = Vec::new();
        let mut all_ports = Vec::new();

        for (&key, (addr, pname)) in &dedup {
            let (pid, _ct, port) = key;
            let lan = !addr.is_loopback();
            let url = format_listener_url(*addr, port);
            let addr_display = format_listener_addr(*addr);

            let mut is_web = false;
            let mut web_title = None;
            let mut web_url = None;

            match cache.get(&key) {
                Some(entry) if !entry.pending => {
                    if let Some(ref res) = entry.res {
                        let title = if !res.title.is_empty() {
                            res.title.clone()
                        } else if res.protected {
                            format!("{} (Auth)", friendly_process_title(pname))
                        } else {
                            friendly_process_title(pname)
                        };
                        is_web = true;
                        web_title = Some(title.clone());
                        web_url = Some(url.clone());
                        web_list.push(WebServiceInfo {
                            port,
                            pid,
                            name: pname.clone(),
                            title,
                            url,
                            lan,
                        });
                    }
                }
                _ => {
                    // Not yet probed (or probe still in flight): provide safe passive hints for
                    // well-known local dev servers so they are immediately clickable with zero packets sent.
                    if let Some(hint) = passive_dev_hint(pname, port) {
                        let title = hint.to_string();
                        is_web = true;
                        web_title = Some(title.clone());
                        web_url = Some(url.clone());
                        web_list.push(WebServiceInfo {
                            port,
                            pid,
                            name: pname.clone(),
                            title,
                            url,
                            lan,
                        });
                    }
                }
            }

            all_ports.push(ListeningPortEntry {
                port,
                pid,
                name: pname.clone(),
                addr: addr_display,
                is_web,
                web_title,
                web_url,
            });
        }

        web_list.sort_by(|a, b| {
            let has_t_b = !b.title.is_empty();
            let has_t_a = !a.title.is_empty();
            has_t_b.cmp(&has_t_a).then_with(|| a.port.cmp(&b.port))
        });
        all_ports.sort_by(|a, b| b.is_web.cmp(&a.is_web).then_with(|| a.port.cmp(&b.port)));

        self.last_sys_view.web = Arc::new(web_list);
        self.last_sys_view.all_ports = Arc::new(all_ports);
    }

    fn sample_gpu_hover_detail(&mut self) -> HoverDetailData {
        let now = Instant::now();
        self.hover_gpu_last_used = Some(now);
        let mut just_primed = false;
        if self.hover_gpu_pdh.is_none() {
            let mut q: isize = 0;
            let mut c: isize = 0;
            unsafe {
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) == 0 {
                    if PdhAddEnglishCounterW(
                        q,
                        w!("\\GPU Engine(*)\\Utilization Percentage"),
                        0,
                        &mut c,
                    ) == 0
                        && PdhCollectQueryData(q) == 0
                    {
                        self.hover_gpu_pdh = Some((q, c, Vec::new()));
                        self.hover_gpu_primed_at = Some(now);
                        self.gpu_needs_reprime_wake = true;
                        just_primed = true;
                    } else {
                        let _ = PdhCloseQuery(q);
                    }
                }
            }
        }
        // Avoid back-to-back 0.1 ms `PdhCollectQueryData` (which always returns 0% for rate counters).
        // Keep warm cached GPU rows visible during the initial 150 ms prime window!
        let still_priming = just_primed
            || self
                .hover_gpu_primed_at
                .is_some_and(|t| now.duration_since(t) < Duration::from_millis(150));
        if still_priming {
            return self.cached_gpu_detail.clone().unwrap_or(HoverDetailData {
                kind: HoverKind::Gpu,
                rows: Vec::new(),
                rest_count: 0,
                rest_primary: 0.0,
                rest_secondary: 0.0,
                net_etw_active: self.net_etw.is_some(),
            });
        }
        self.hover_gpu_primed_at = Some(now);
        self.gpu_needs_reprime_wake = false;
        let items = if let Some((q, c, ref mut buf)) = self.hover_gpu_pdh {
            unsafe {
                if PdhCollectQueryData(q) == 0 {
                    read_pdh_double_array(c, buf)
                } else {
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        let by_pid = parse_pdh_gpu_engine_per_pid(&items);
        let mut by_app: HashMap<String, (usize, u32, f64, &'static str, f64)> = HashMap::new();
        for (pid, (pct, eng)) in by_pid {
            if pid == 0 || pct < 0.05 {
                continue;
            }
            let app_raw = self
                .pid_to_meta
                .get(&pid)
                .map(|(n, _)| n.clone())
                .or_else(|| query_process_image_basename(pid))
                .unwrap_or_else(|| format!("PID {pid}"));
            let e = by_app
                .entry(app_raw)
                .or_insert((0, pid, 0.0, eng, 0.0));
            e.0 += 1;
            e.2 += pct;
            if pct > e.4 {
                e.1 = pid;
                e.3 = eng;
                e.4 = pct;
            }
        }
        let grouped: Vec<GroupedAppItem> = by_app
            .into_iter()
            .map(|(n, (cnt, rep_pid, pct, eng, _))| GroupedAppItem {
                name: friendly_process_title(&n),
                count: cnt,
                rep_pid,
                primary_val: (pct.clamp(0.0, 100.0) * 10.0).round() / 10.0,
                secondary_val: 0.0,
                tag: Some(eng.to_string()),
            })
            .collect();
        let (top, rc, rp, rs) = split_top_and_rest(grouped, 5);
        let detail = HoverDetailData {
            kind: HoverKind::Gpu,
            rows: top
                .into_iter()
                .map(|g| HoverProcessRow {
                    exe_path: self.resolve_exe_path_cached(g.rep_pid),
                    name: g.name,
                    count: g.count,
                    primary_val: g.primary_val,
                    secondary_val: 0.0,
                    tag: g.tag,
                })
                .collect(),
            rest_count: rc,
            rest_primary: (rp * 10.0).round() / 10.0,
            rest_secondary: rs,
            net_etw_active: self.net_etw.is_some(),
        };
        if !detail.rows.is_empty() || self.cached_gpu_detail.is_none() {
            self.cached_gpu_detail = Some(detail.clone());
        }
        detail
    }

    fn sample_net_hover_detail(&mut self) -> HoverDetailData {
        if self.net_etw.is_some() {
            let mut by_app: HashMap<String, (usize, u32, f64, f64)> = HashMap::new();
            for (&pid, &(down, up)) in &self.last_etw_rates {
                if down < 1.0 && up < 1.0 {
                    continue;
                }
                let app_raw = self
                    .pid_to_meta
                    .get(&pid)
                    .map(|(n, _)| n.clone())
                    .or_else(|| query_process_image_basename(pid))
                    .unwrap_or_else(|| format!("PID {pid}"));
                let e = by_app.entry(app_raw).or_insert((0, pid, 0.0, 0.0));
                e.0 += 1;
                if down + up > e.2 + e.3 {
                    e.1 = pid;
                }
                e.2 += down;
                e.3 += up;
            }
            let grouped: Vec<GroupedAppItem> = by_app
                .into_iter()
                .map(|(n, (cnt, rep_pid, down, up))| GroupedAppItem {
                    name: friendly_process_title(&n),
                    count: cnt,
                    rep_pid,
                    primary_val: down,
                    secondary_val: up,
                    tag: None,
                })
                .collect();
            let (top, rc, rp, rs) = split_top_and_rest(grouped, 5);
            return HoverDetailData {
                kind: HoverKind::Net,
                rows: top
                    .into_iter()
                    .map(|g| HoverProcessRow {
                        exe_path: self.resolve_exe_path_cached(g.rep_pid),
                        name: g.name,
                        count: g.count,
                        primary_val: g.primary_val,
                        secondary_val: g.secondary_val,
                        tag: None,
                    })
                    .collect(),
                rest_count: rc,
                rest_primary: rp,
                rest_secondary: rs,
                net_etw_active: true,
            };
        }

        // Zero-Admin honest fallback: active TCP/UDP connections grouped per app.
        let conns_by_pid = enumerate_active_connections_per_pid();
        let mut by_app: HashMap<String, (usize, u32, usize)> = HashMap::new();
        for (pid, cnt) in conns_by_pid {
            if pid <= 4 || cnt == 0 {
                continue;
            }
            let app_raw = self
                .pid_to_meta
                .get(&pid)
                .map(|(n, _)| n.clone())
                .or_else(|| query_process_image_basename(pid))
                .unwrap_or_else(|| format!("PID {pid}"));
            let e = by_app.entry(app_raw).or_insert((0, pid, 0));
            e.0 += 1;
            e.2 += cnt;
            if cnt > 0 && e.1 == 0 {
                e.1 = pid;
            }
        }
        let grouped: Vec<GroupedAppItem> = by_app
            .into_iter()
            .map(|(n, (proc_cnt, rep_pid, sock_cnt))| GroupedAppItem {
                name: friendly_process_title(&n),
                count: proc_cnt,
                rep_pid,
                primary_val: sock_cnt as f64,
                secondary_val: 0.0,
                tag: None,
            })
            .collect();
        let (top, rc, rp, _) = split_top_and_rest(grouped, 5);
        HoverDetailData {
            kind: HoverKind::Net,
            rows: top
                .into_iter()
                .map(|g| HoverProcessRow {
                    exe_path: self.resolve_exe_path_cached(g.rep_pid),
                    name: g.name,
                    count: g.count,
                    primary_val: g.primary_val,
                    secondary_val: 0.0,
                    tag: None,
                })
                .collect(),
            rest_count: rc,
            rest_primary: rp,
            rest_secondary: 0.0,
            net_etw_active: false,
        }
    }
}

impl Drop for HardwareSampler {
    fn drop(&mut self) {
        if let Some((q, _, _)) = self.hover_gpu_pdh.take() {
            unsafe {
                let _ = PdhCloseQuery(q);
            }
        }
        if self.pdh_query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.pdh_query);
            }
        }
    }
}

pub(crate) fn strip_exe_suffix(name: &str) -> &str {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .unwrap_or(name)
}

fn is_skip_proc(name: &str) -> bool {
    SKIP_PROC_NAMES
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedDevInfo(HDEVINFO);
impl Drop for OwnedDevInfo {
    fn drop(&mut self) {
        if !self.0.is_invalid() && self.0 .0 != 0 {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }
}

/// Resolves a single PID's executable basename in 1 Win32 syscall (`PROCESS_QUERY_LIMITED_INFORMATION`).
pub(crate) fn query_process_image_basename(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()? };
    let _guard = OwnedHandle(handle);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()?;
    }
    let slice = &buf[..(len as usize).min(buf.len())];
    let full = String::from_utf16_lossy(slice);
    let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
    let clean = strip_exe_suffix(base);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

/// Reads all formatted double items from a wildcard PDH counter using an 8-byte aligned reusable buffer.
unsafe fn read_pdh_double_array(counter: isize, buf: &mut Vec<u64>) -> Vec<(String, f64)> {
    let mut buf_size: u32 = 0;
    let mut item_count: u32 = 0;
    let initial =
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut buf_size, &mut item_count, None);
    if initial != PDH_MORE_DATA || buf_size == 0 {
        return Vec::new();
    }

    for _ in 0..3 {
        let want_bytes = (buf_size as usize).min(MAX_PDH_ARRAY_BYTES);
        let want_words = want_bytes.div_ceil(std::mem::size_of::<u64>()).max(1);
        if buf.len() < want_words {
            buf.resize(want_words, 0);
        }
        let mut cap_bytes =
            u32::try_from(buf.len().saturating_mul(std::mem::size_of::<u64>())).unwrap_or(u32::MAX);
        item_count = 0;
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut cap_bytes,
            &mut item_count,
            Some(buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
        );
        if status == PDH_MORE_DATA {
            buf_size = cap_bytes;
            if (buf_size as usize) > MAX_PDH_ARRAY_BYTES {
                return Vec::new();
            }
            continue;
        }
        if status != 0 {
            return Vec::new();
        }

        let buf_bytes = buf.len().saturating_mul(std::mem::size_of::<u64>());
        let valid_bytes = if cap_bytes > 0 {
            (cap_bytes as usize).min(buf_bytes)
        } else {
            buf_bytes
        };
        let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if item_size == 0 {
            return Vec::new();
        }
        let max_items = valid_bytes / item_size;
        let count = (item_count as usize).min(max_items);
        let buf_start = buf.as_ptr() as usize;
        let Some(buf_end) = buf_start.checked_add(valid_bytes) else {
            return Vec::new();
        };

        let items_ptr = buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let item = items_ptr.add(i).read();
            let cstatus = item.FmtValue.CStatus;
            if cstatus != PDH_CSTATUS_VALID_DATA && cstatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let val = item.FmtValue.Anonymous.doubleValue;
            if !val.is_finite() {
                continue;
            }
            let name_ptr = item.szName.0 as usize;
            if name_ptr < buf_start || name_ptr >= buf_end || !name_ptr.is_multiple_of(2) {
                continue;
            }
            let max_u16 = (buf_end - name_ptr) / 2;
            let raw_u16 = std::slice::from_raw_parts(item.szName.0 as *const u16, max_u16);
            let nul_pos = raw_u16.iter().position(|&c| c == 0).unwrap_or(raw_u16.len());
            if nul_pos == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&raw_u16[..nul_pos]);
            out.push((name, val));
        }
        return out;
    }
    Vec::new()
}

/// Builds the deduplicated union of top RAM, CPU, and Disk process groups capped at `max_groups`
/// so sorting by Disk or CPU in the System tab always shows high-I/O or high-CPU low-RAM
/// utilities (e.g. `robocopy`, `7z`, `cargo`, `git`, `ffmpeg`).
pub(crate) fn select_top_process_groups(
    groups: Vec<RamGroup>,
    max_groups: usize,
) -> Vec<RamGroup> {
    if groups.is_empty() || max_groups == 0 {
        return Vec::new();
    }
    let mut by_ram: Vec<usize> = (0..groups.len()).collect();
    by_ram.sort_by(|&a, &b| groups[b].mem.cmp(&groups[a].mem).then_with(|| groups[a].n.cmp(&groups[b].n)));

    let mut by_cpu: Vec<usize> = (0..groups.len()).filter(|&i| groups[i].cpu > 0.0).collect();
    by_cpu.sort_by(|&a, &b| {
        groups[b]
            .cpu
            .partial_cmp(&groups[a].cpu)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| groups[a].n.cmp(&groups[b].n))
    });

    let mut by_disk: Vec<usize> = (0..groups.len()).filter(|&i| groups[i].disk_bps > 0.0).collect();
    by_disk.sort_by(|&a, &b| {
        groups[b]
            .disk_bps
            .partial_cmp(&groups[a].disk_bps)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| groups[a].n.cmp(&groups[b].n))
    });

    let mut picked_names: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(max_groups);
    let mut keep = vec![false; groups.len()];
    let metric_quota = (max_groups / 3).max(2);

    for list in [
        &by_disk[..by_disk.len().min(metric_quota)],
        &by_cpu[..by_cpu.len().min(metric_quota)],
        &by_ram[..],
    ] {
        for &idx in list {
            if picked_names.len() >= max_groups {
                break;
            }
            if picked_names.insert(groups[idx].n.clone()) {
                keep[idx] = true;
            }
        }
    }

    let mut out: Vec<RamGroup> = groups
        .into_iter()
        .enumerate()
        .filter_map(|(i, g)| keep[i].then_some(g))
        .collect();
    out.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.n.cmp(&b.n)));
    out
}

/// Selects up to `max_entries` non-idle individual PIDs preserving top Disk and CPU movers
/// alongside top RAM consumers.
pub(crate) fn select_top_process_entries(
    entries: Vec<ProcessEntry>,
    max_entries: usize,
) -> Vec<ProcessEntry> {
    if entries.len() <= max_entries {
        let mut out = entries;
        out.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.pid.cmp(&b.pid)));
        return out;
    }
    let mut by_ram: Vec<usize> = (0..entries.len()).collect();
    by_ram.sort_by(|&a, &b| entries[b].mem.cmp(&entries[a].mem).then_with(|| entries[a].pid.cmp(&entries[b].pid)));

    let mut by_cpu: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].cpu > 0.0).collect();
    by_cpu.sort_by(|&a, &b| {
        entries[b]
            .cpu
            .partial_cmp(&entries[a].cpu)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| entries[a].pid.cmp(&entries[b].pid))
    });

    let mut by_disk: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].disk_bps > 0.0).collect();
    by_disk.sort_by(|&a, &b| {
        entries[b]
            .disk_bps
            .partial_cmp(&entries[a].disk_bps)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| entries[a].pid.cmp(&entries[b].pid))
    });

    let mut keep = vec![false; entries.len()];
    let mut picked = 0usize;
    let quota = (max_entries / 4).max(10);
    for list in [&by_disk, &by_cpu] {
        for &idx in list.iter().take(quota) {
            if picked < max_entries && !keep[idx] {
                keep[idx] = true;
                picked += 1;
            }
        }
    }
    for &idx in &by_ram {
        if picked >= max_entries {
            break;
        }
        if !keep[idx] {
            keep[idx] = true;
            picked += 1;
        }
    }

    let mut out: Vec<ProcessEntry> = entries
        .into_iter()
        .enumerate()
        .filter_map(|(i, e)| keep[i].then_some(e))
        .collect();
    out.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| a.pid.cmp(&b.pid)));
    out
}

/// Queries the number of physical CPU sockets via `GetLogicalProcessorInformationEx`.
/// Uses safe byte-slice `u32::from_ne_bytes` header reads (zero alignment assumptions / zero UB)
/// and retries up to 3 times on `ERROR_INSUFFICIENT_BUFFER`. Falls back cleanly to `1`.
fn query_physical_package_count() -> usize {
    let mut len: u32 = 0;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(RelationProcessorPackage, None, &mut len);
    }
    let mut buf: Vec<u64> = Vec::new();
    let mut valid_len = 0usize;
    let mut succeeded = false;

    for _ in 0..3 {
        if len == 0 || len > 1024 * 1024 {
            return 1;
        }
        let words = (len as usize).div_ceil(std::mem::size_of::<u64>()).max(1);
        if buf.len() < words {
            buf.resize(words, 0);
        }
        let mut cap = u32::try_from(buf.len().saturating_mul(std::mem::size_of::<u64>()))
            .unwrap_or(u32::MAX);
        let res = unsafe {
            GetLogicalProcessorInformationEx(
                RelationProcessorPackage,
                Some(buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()),
                &mut cap,
            )
        };
        if res.is_ok() {
            let max_bytes = buf.len().saturating_mul(std::mem::size_of::<u64>());
            valid_len = (cap as usize).min(max_bytes);
            succeeded = true;
            break;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_INSUFFICIENT_BUFFER && cap > len {
            len = cap;
            continue;
        }
        return 1;
    }
    if !succeeded {
        return 1;
    }

    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), valid_len) };
    let mut off = 0usize;
    let mut count = 0usize;
    while off.checked_add(8).is_some_and(|e| e <= valid_len) {
        let rel = i32::from_ne_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]);
        let sz = u32::from_ne_bytes([
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ]) as usize;
        if sz < 8 || off.checked_add(sz).is_none_or(|e| e > valid_len) {
            break;
        }
        if rel == RelationProcessorPackage.0 {
            count += 1;
        }
        off += sz;
    }
    count.max(1)
}

/// Strips an optional PDH duplicate suffix `#<digits>` (e.g. `RAPL_Package0_PKG#1` -> `RAPL_Package0_PKG`).
fn strip_pdh_dup_suffix(name: &str) -> &str {
    if let Some(hash_pos) = name.rfind('#') {
        let tail = &name[hash_pos + 1..];
        if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            return &name[..hash_pos];
        }
    }
    name
}

/// Parses socket index `<N>` from `RAPL_Package<N>...` (defaults to `0`).
fn parse_rapl_socket_index(base_name: &str) -> usize {
    let b = base_name.as_bytes();
    if b.len() < 12 || !b[..12].eq_ignore_ascii_case(b"rapl_package") {
        return 0;
    }
    let digits_end = b[12..]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .count();
    if digits_end == 0 {
        return 0;
    }
    base_name[12..12 + digits_end].parse::<usize>().unwrap_or(0)
}

fn is_rapl_sub_die(base_name: &str) -> bool {
    let b = base_name.as_bytes();
    find_ascii_ci(b, b"_die").is_some()
        || find_ascii_ci(b, b"_ccd").is_some()
        || find_ascii_ci(b, b"_node").is_some()
}

fn is_rapl_pkg_instance(name: &str) -> bool {
    let base = strip_pdh_dup_suffix(name);
    if base.eq_ignore_ascii_case("_total") {
        return false;
    }
    let bytes = base.as_bytes();
    if bytes.len() < "rapl_package_pkg".len() || !bytes[..12].eq_ignore_ascii_case(b"rapl_package") {
        return false;
    }
    if bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"_pkg") {
        return true;
    }
    if let Some(pos) = find_ascii_ci(bytes, b"_pkg_") {
        let tail = &bytes[pos + 5..];
        return !tail.is_empty() && tail.iter().all(|b| b.is_ascii_digit());
    }
    false
}

fn is_rapl_core_instance(name: &str) -> bool {
    let base = strip_pdh_dup_suffix(name);
    if base.eq_ignore_ascii_case("_total") || is_rapl_pkg_instance(base) {
        return false;
    }
    let bytes = base.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"_pp0") {
        return true;
    }
    if bytes.len() >= 5 && bytes[bytes.len() - 5..].eq_ignore_ascii_case(b"_core") {
        return true;
    }
    if let Some(pos) = find_ascii_ci(bytes, b"_core") {
        let tail = &bytes[pos + 5..];
        return !tail.is_empty() && tail.iter().all(|b| b.is_ascii_digit());
    }
    false
}

/// Socket-aware EMI RAPL selector over `\Energy Meter(*)\Power` instances (mW) (`F-14`).
/// - Strips PDH `#<digits>` duplicate suffixes and deduplicates canonical instance names.
/// - Ignores sub-die `Die`/`CCD`/`Node` entries whenever a whole `PKG` entry exists for that socket.
/// - On single-socket systems (`physical_packages == 1`), deduplicates mirrored multi-die entries
///   (`<= 2%` delta -> `max`, capped at `physical_packages`) so AMD multi-die packages are never
///   double-counted.
/// - On genuine multi-socket servers (`physical_packages >= 2`), sums up to `physical_packages`
///   distinct packages sorted by socket index ascending.
pub(crate) fn select_rapl_cpu_power_dedup(
    items: &[(String, f64)],
    physical_packages: usize,
) -> Option<(f64, CpuSource, Vec<String>)> {
    let cap_pkgs = physical_packages.max(1);
    let mut seen_pkg_canon: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_core_canon: std::collections::HashSet<String> = std::collections::HashSet::new();

    // (socket_idx, is_sub_die, original_name, mw)
    let mut pkg_candidates: Vec<(usize, bool, String, f64)> = Vec::new();
    let mut core_sum_mw = 0.0;
    let mut core_names = Vec::new();

    for (name, mw) in items {
        let base = strip_pdh_dup_suffix(name);
        if base.eq_ignore_ascii_case("_total")
            || !mw.is_finite()
            || *mw <= 0.1
            || *mw >= 1_000_000.0
        {
            continue;
        }
        if is_rapl_pkg_instance(base) {
            let canon = base.to_ascii_lowercase();
            if seen_pkg_canon.insert(canon) {
                let sock = parse_rapl_socket_index(base);
                let sub_die = is_rapl_sub_die(base);
                pkg_candidates.push((sock, sub_die, name.clone(), *mw));
            }
        } else if is_rapl_core_instance(base) {
            let canon = base.to_ascii_lowercase();
            if seen_core_canon.insert(canon) {
                core_sum_mw += *mw;
                core_names.push(name.clone());
            }
        }
    }

    if !pkg_candidates.is_empty() {
        // Ignore sub-die (Die/CCD/Node) entries for any socket that has a whole-package PKG entry.
        let sockets_with_whole: std::collections::HashSet<usize> = pkg_candidates
            .iter()
            .filter(|&&(_, sub_die, _, _)| !sub_die)
            .map(|&(sock, _, _, _)| sock)
            .collect();

        // Always deduplicate whole-package aliases per distinct `socket_idx` BEFORE applying `cap_pkgs`
        // (`P2-2`: prevents summing `RAPL_Package0_PKG` + `RAPL_Package0_PKG_0` on 2-socket hosts).
        let mut seen_whole_sockets: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        let mut pkgs: Vec<(usize, bool, String, f64)> = Vec::with_capacity(pkg_candidates.len());
        for (sock, sub_die, name, mw) in pkg_candidates {
            if sub_die {
                if !sockets_with_whole.contains(&sock) {
                    pkgs.push((sock, true, name, mw));
                }
            } else if seen_whole_sockets.insert(sock) {
                pkgs.push((sock, false, name, mw));
            }
        }

        // Sort by socket index ascending (stable for identical socket indices).
        pkgs.sort_by_key(|(sock, _, _, _)| *sock);

        // Single-socket multi-die guard (`cap_pkgs == 1` and >1 PKG entries remain):
        // - If any pair reports mirrored power (<= 2% delta), take the single `max` entry.
        // - If ALL surviving entries are sub-dies (e.g. `CCD0` + `CCD1` with no whole `PKG`)
        //   differing by > 2%, sum them instead of truncating `CCD1` (`P2-2`)!
        // - Otherwise cap whole-package entries to `cap_pkgs` (`1`).
        if cap_pkgs == 1 && pkgs.len() > 1 {
            let mut mirrored = false;
            'outer: for i in 0..pkgs.len() {
                for j in (i + 1)..pkgs.len() {
                    let a = pkgs[i].3;
                    let b = pkgs[j].3;
                    if (a - b).abs() / a.max(b) <= 0.02 {
                        mirrored = true;
                        break 'outer;
                    }
                }
            }
            if mirrored {
                let best = pkgs
                    .into_iter()
                    .max_by(|a, b| a.3.partial_cmp(&b.3).unwrap_or(std::cmp::Ordering::Equal))
                    .unwrap();
                let w = (best.3 / 1000.0 * 100.0).round() / 100.0;
                return Some((w, CpuSource::RaplPackage, vec![best.2]));
            }
            let all_sub_dies = pkgs.iter().all(|(_, sub_die, _, _)| *sub_die);
            if !all_sub_dies {
                pkgs.truncate(1);
            }
        } else if cap_pkgs >= 2 {
            // Keep at most `cap_pkgs` distinct socket indices sorted ascending (sub-dies for a
            // socket without whole PKG share that socket slot).
            let mut kept_sockets = std::collections::HashSet::with_capacity(cap_pkgs);
            let mut filtered = Vec::with_capacity(pkgs.len());
            for item in pkgs {
                if kept_sockets.contains(&item.0) {
                    if item.1 {
                        filtered.push(item);
                    }
                } else if kept_sockets.len() < cap_pkgs {
                    kept_sockets.insert(item.0);
                    filtered.push(item);
                }
            }
            pkgs = filtered;
        }

        let sum_mw: f64 = pkgs.iter().map(|(_, _, _, mw)| *mw).sum();
        if sum_mw > 0.1 {
            let w = (sum_mw / 1000.0 * 100.0).round() / 100.0;
            let names: Vec<String> = pkgs.into_iter().map(|(_, _, n, _)| n).collect();
            return Some((w, CpuSource::RaplPackage, names));
        }
    }

    if !core_names.is_empty() && core_sum_mw > 0.1 {
        let w = (core_sum_mw / 1000.0 * 100.0).round() / 100.0;
        return Some((w, CpuSource::RaplCore, core_names));
    }
    None
}

/// Multi-socket EMI RAPL selector over `\Energy Meter(*)\Power` instances (mW).
/// - Tier 1: Sums all `RAPL_Package*_PKG` instances (`0.1 < mw < 1_000_000.0`).
/// - Tier 2: Only if no PKG instance succeeded, sums `*_PP0` / `*_CORE` instances.
/// - Explicitly ignores `_Total` (0 W on AMD Ryzen 7000) and NEVER adds `Core*` alongside `PKG`.
#[cfg(test)]
pub(crate) fn select_rapl_cpu_power(items: &[(String, f64)]) -> Option<(f64, CpuSource)> {
    select_rapl_cpu_power_dedup(items, 2).map(|(w, src, _)| (w, src))
}

fn is_active_gpu_engine_type(engtype: &str) -> bool {
    let b = engtype.as_bytes();
    (b.len() >= 2 && b[..2].eq_ignore_ascii_case(b"3d"))
        || (b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"compute"))
        || (b.len() >= 5 && b[..5].eq_ignore_ascii_case(b"video"))
}

/// Aggregates PDH `\GPU Engine(*)\Utilization Percentage` across active 3D/Compute/Video engines.
/// Sums matching instances per adapter LUID (clamped `0.0..=100.0`), then takes the maximum
/// across adapter LUIDs so an accompanying iGPU is never summed on top of a discrete GPU.
pub(crate) fn aggregate_pdh_gpu_engine(items: &[(String, f64)]) -> Option<f64> {
    let mut by_luid: HashMap<&str, f64> = HashMap::new();
    let mut saw_engine = false;

    for (name, val) in items {
        let bytes = name.as_bytes();
        let Some(eng_pos) = find_ascii_ci(bytes, b"engtype_") else {
            continue;
        };
        let engtype = &name[eng_pos + 8..];
        if !is_active_gpu_engine_type(engtype) {
            continue;
        }
        saw_engine = true;
        let luid = if let Some(l_pos) = find_ascii_ci(bytes, b"luid_") {
            let after_luid = &name[l_pos + 5..];
            if let Some(p_pos) = find_ascii_ci(after_luid.as_bytes(), b"_phys_") {
                &after_luid[..p_pos]
            } else {
                after_luid
            }
        } else {
            "default"
        };

        let entry = by_luid.entry(luid).or_insert(0.0);
        if val.is_finite() && *val > 0.0 {
            *entry = (*entry + *val).clamp(0.0, 100.0);
        }
    }

    if !saw_engine {
        return None;
    }
    let max_util = by_luid.values().copied().fold(0.0_f64, f64::max);
    Some(max_util.clamp(0.0, 100.0))
}

enum BatteryQuery {
    Rate(f64),
    Unknown,
    DeviceGone,
}

/// Interprets Win32 `BATTERY_STATUS.Rate` (mW) into watts:
/// - Positive watts when discharging on battery (`on_battery` or `BATTERY_DISCHARGING`).
/// - Negative watts when charging on AC (`BATTERY_CHARGING`).
/// - `None` if `BATTERY_UNKNOWN_RATE`, zero, or out of plausible laptop/UPS bounds.
pub(crate) fn parse_battery_rate_w(rate_mw: i32, power_state: u32, on_battery: bool) -> Option<f64> {
    if (rate_mw as u32) == BATTERY_UNKNOWN_RATE || rate_mw == 0 {
        return None;
    }
    let abs_w = (rate_mw.unsigned_abs() as f64) / 1000.0;
    if !abs_w.is_finite() || abs_w <= 0.1 || abs_w >= 500.0 {
        return None;
    }
    if on_battery || (power_state & BATTERY_DISCHARGING) != 0 {
        Some(abs_w)
    } else if (power_state & BATTERY_CHARGING) != 0 {
        Some(-abs_w)
    } else {
        None
    }
}

fn enumerate_battery_device_paths() -> Vec<Vec<u16>> {
    let mut paths = Vec::new();
    let hdev = unsafe {
        match SetupDiGetClassDevsW(
            Some(&GUID_DEVICE_BATTERY),
            PCWSTR::null(),
            HWND::default(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        ) {
            Ok(h) if !h.is_invalid() => h,
            _ => return paths,
        }
    };
    let _dev_guard = OwnedDevInfo(hdev);

    for idx in 0..8u32 {
        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        if unsafe {
            SetupDiEnumDeviceInterfaces(hdev, None, &GUID_DEVICE_BATTERY, idx, &mut iface)
        }
        .is_err()
        {
            break;
        }
        let mut req_bytes: u32 = 0;
        let _ = unsafe {
            SetupDiGetDeviceInterfaceDetailW(hdev, &iface, None, 0, Some(&mut req_bytes), None)
        };
        if req_bytes < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32
            || req_bytes > 16 * 1024
        {
            continue;
        }
        let words = (req_bytes as usize).div_ceil(4);
        let mut detail_buf: Vec<u32> = vec![0u32; words];
        let detail_ptr = detail_buf
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        unsafe {
            (*detail_ptr).cbSize =
                std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                hdev,
                &iface,
                Some(detail_ptr),
                req_bytes,
                None,
                None,
            )
            .is_err()
            {
                continue;
            }
            let path_offset = std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
            let avail_u16 = (req_bytes as usize).saturating_sub(path_offset) / 2;
            let raw_u16 = std::slice::from_raw_parts(
                (detail_buf.as_ptr() as *const u8)
                    .add(path_offset)
                    .cast::<u16>(),
                avail_u16,
            );
            let nul_pos = raw_u16.iter().position(|&c| c == 0).unwrap_or(raw_u16.len());
            if nul_pos > 0 {
                let mut wide = Vec::with_capacity(nul_pos + 1);
                wide.extend_from_slice(&raw_u16[..nul_pos]);
                wide.push(0);
                paths.push(wide);
            }
        }
    }
    paths
}

fn query_battery_device_rate_w(path_wide: &[u16], on_battery: bool) -> BatteryQuery {
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path_wide.as_ptr()),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        )
        .or_else(|_| {
            CreateFileW(
                PCWSTR(path_wide.as_ptr()),
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        })
    };
    let Ok(handle) = handle else {
        return BatteryQuery::DeviceGone;
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
        return BatteryQuery::DeviceGone;
    }
    let _guard = OwnedHandle(handle);

    let wait_timeout: u32 = 0;
    let mut tag: u32 = BATTERY_TAG_INVALID;
    let mut bytes_returned: u32 = 0;
    let tag_ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_TAG,
            Some(&wait_timeout as *const u32 as *const _),
            std::mem::size_of::<u32>() as u32,
            Some(&mut tag as *mut u32 as *mut _),
            std::mem::size_of::<u32>() as u32,
            Some(&mut bytes_returned),
            None,
        )
        .is_ok()
    };
    if !tag_ok || tag == BATTERY_TAG_INVALID {
        return BatteryQuery::Unknown;
    }

    let bws = BATTERY_WAIT_STATUS {
        BatteryTag: tag,
        Timeout: 0,
        PowerState: 0,
        LowCapacity: 0,
        HighCapacity: 0,
    };
    let mut status = BATTERY_STATUS::default();
    let status_ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_STATUS,
            Some(&bws as *const BATTERY_WAIT_STATUS as *const _),
            std::mem::size_of::<BATTERY_WAIT_STATUS>() as u32,
            Some(&mut status as *mut BATTERY_STATUS as *mut _),
            std::mem::size_of::<BATTERY_STATUS>() as u32,
            Some(&mut bytes_returned),
            None,
        )
        .is_ok()
    };
    if !status_ok {
        return BatteryQuery::Unknown;
    }

    match parse_battery_rate_w(status.Rate, status.PowerState, on_battery) {
        Some(w) => BatteryQuery::Rate(w),
        None => BatteryQuery::Unknown,
    }
}

pub(crate) fn is_denylisted_process(proc_name: &str) -> bool {
    let clean = proc_name
        .strip_suffix(".exe")
        .or_else(|| proc_name.strip_suffix(".EXE"))
        .unwrap_or(proc_name);
    PROBE_PROCESS_DENYLIST
        .iter()
        .any(|d| clean.eq_ignore_ascii_case(d))
}

pub(crate) fn is_allowlisted_web_process(proc_name: &str) -> bool {
    let clean = proc_name
        .strip_suffix(".exe")
        .or_else(|| proc_name.strip_suffix(".EXE"))
        .unwrap_or(proc_name);
    PROBE_PROCESS_ALLOWLIST
        .iter()
        .any(|a| clean.eq_ignore_ascii_case(a))
}

pub(crate) fn is_blocked_probe_port(port: u16) -> bool {
    port == 0 || port >= EPHEMERAL_PORT_MIN || BLOCKED_PROBE_PORTS.contains(&port)
}

fn is_unresolved_process_name(proc_name: &str) -> bool {
    let t = proc_name.trim();
    t.is_empty()
        || t.strip_prefix("PID ")
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Evaluates the Five-Layer Safety Shield (Layers 1–4; Layer 5 is enforced inside `probe_http_port`).
/// - Fails CLOSED whenever `proc_name` is empty or synthetic `"PID <n>"` (unresolved process).
/// - Layers 1 (Process Denylist) and 3 (Port Guard) ALWAYS apply (even on manual scan).
/// - Layers 2 (Strict Web/Dev Allowlist) and 4 (15 s Dwell Gate) apply to automatic probes.
pub(crate) fn should_probe_port(
    proc_name: &str,
    port: u16,
    dwell: Duration,
    manual: bool,
) -> bool {
    if is_unresolved_process_name(proc_name)
        || is_denylisted_process(proc_name)
        || is_blocked_probe_port(port)
    {
        return false;
    }
    if manual {
        return true;
    }
    is_allowlisted_web_process(proc_name) && dwell >= AUTO_PROBE_DWELL
}

/// Full socket-level probe guard: also fails CLOSED when `create_time == 0` (process metadata
/// wasn't verified in `ProcTable`, preventing PID-reuse cache poisoning and denylist bypass).
pub(crate) fn should_probe_socket(
    proc_name: &str,
    create_time: u64,
    port: u16,
    dwell: Duration,
    manual: bool,
) -> bool {
    create_time != 0 && should_probe_port(proc_name, port, dwell, manual)
}

/// Passive hint for well-known local dev servers (zero packets sent).
pub(crate) fn passive_dev_hint(proc_name: &str, port: u16) -> Option<&'static str> {
    if is_denylisted_process(proc_name)
        || is_blocked_probe_port(port)
        || !is_allowlisted_web_process(proc_name)
    {
        return None;
    }
    let clean = proc_name
        .strip_suffix(".exe")
        .or_else(|| proc_name.strip_suffix(".EXE"))
        .unwrap_or(proc_name);

    if clean.eq_ignore_ascii_case("ollama") && port == 11434 {
        return Some("Ollama AI Server");
    }
    if clean.eq_ignore_ascii_case("grafana") && port == 3000 {
        return Some("Grafana");
    }
    if clean.eq_ignore_ascii_case("prometheus") && port == 9090 {
        return Some("Prometheus");
    }
    if clean.eq_ignore_ascii_case("syncthing") && port == 8384 {
        return Some("Syncthing");
    }
    if clean.eq_ignore_ascii_case("jellyfin") && port == 8096 {
        return Some("Jellyfin");
    }
    if clean.eq_ignore_ascii_case("plexmediaserver") && port == 32400 {
        return Some("Plex Media Server");
    }
    if (clean.eq_ignore_ascii_case("comfyui")
        || clean.eq_ignore_ascii_case("python")
        || clean.eq_ignore_ascii_case("python3")
        || clean.eq_ignore_ascii_case("py"))
        && port == 8188
    {
        return Some("ComfyUI");
    }

    match port {
        5173..=5179 | 4173 => Some("Vite Dev Server"),
        4200 => Some("Angular Dev Server"),
        4321 => Some("Astro Dev Server"),
        3000..=3010 => Some("Local Web App"),
        80 | 443 | 4000 | 5000 | 8000 | 8080 | 8081 | 9000 => Some("Local Web Server"),
        _ => None,
    }
}

pub(crate) fn prefer_listener_addr(candidate: IpAddr, current: IpAddr) -> bool {
    let rank = |a: IpAddr| -> u8 {
        match a {
            IpAddr::V4(v4) if v4.is_loopback() => 4,
            IpAddr::V6(v6) if v6.is_loopback() => 3,
            IpAddr::V4(v4) if v4.is_unspecified() => 2,
            IpAddr::V6(v6) if v6.is_unspecified() => 1,
            _ => 0,
        }
    };
    rank(candidate) > rank(current)
}

fn probe_target_ip(addr: IpAddr) -> IpAddr {
    match addr {
        IpAddr::V4(v4) if v4.is_unspecified() || v4.is_loopback() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() || v6.is_loopback() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        other => other,
    }
}

pub(crate) fn format_listener_addr(addr: IpAddr) -> String {
    match addr {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{}]", v6),
    }
}

pub(crate) fn format_listener_url(addr: IpAddr, port: u16) -> String {
    match addr {
        IpAddr::V4(v4) if v4.is_unspecified() || v4.is_loopback() => {
            format!("http://localhost:{}/", port)
        }
        IpAddr::V6(v6) if v6.is_unspecified() || v6.is_loopback() => {
            format!("http://localhost:{}/", port)
        }
        IpAddr::V4(v4) => format!("http://{}:{}/", v4, port),
        IpAddr::V6(v6) => format!("http://[{}]:{}/", v6, port),
    }
}

fn format_host_header(ip: IpAddr, port: u16) -> String {
    if ip.is_loopback() || ip.is_unspecified() {
        format!("localhost:{}", port)
    } else {
        match ip {
            IpAddr::V4(v4) => format!("{}:{}", v4, port),
            IpAddr::V6(v6) => format!("[{}]:{}", v6, port),
        }
    }
}

pub(crate) fn friendly_process_title(name: &str) -> String {
    match name.to_lowercase().as_str() {
        "brave" => "Brave Browser".to_string(),
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "msedgewebview2" => "Edge WebView2".to_string(),
        "firefox" => "Mozilla Firefox".to_string(),
        "code" | "vscodium" => "VS Code".to_string(),
        "explorer" => "Windows Explorer".to_string(),
        "discord" => "Discord".to_string(),
        "telegram" => "Telegram Desktop".to_string(),
        "steam" | "steamwebhelper" => "Steam".to_string(),
        "claude" => "Claude CLI".to_string(),
        "ollama" => "Ollama AI Server".to_string(),
        _ => name.to_string(),
    }
}

const _: () = assert!(std::mem::align_of::<MIB_TCPTABLE_OWNER_PID>() <= 4);
const _: () = assert!(std::mem::align_of::<MIB_TCP6TABLE_OWNER_PID>() <= 4);

pub(crate) fn get_listening_tcp_ports() -> Vec<(IpAddr, u16, u32)> {
    let mut results = Vec::new();
    collect_listening_tcp4(&mut results);
    collect_listening_tcp6(&mut results);
    results
}

fn collect_listening_tcp4(out: &mut Vec<(IpAddr, u16, u32)>) {
    let mut size: u32 = 0;
    let initial = unsafe {
        GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if size == 0 || (initial != 0 && initial != ERROR_INSUFFICIENT_BUFFER.0) {
        return;
    }

    // 4-byte aligned buffer via Vec<u32>, with retry loop on ERROR_INSUFFICIENT_BUFFER.
    let mut buf: Vec<u32> = vec![0u32; (size as usize).div_ceil(4).saturating_add(16)];
    for _ in 0..4 {
        let mut cap_bytes = u32::try_from(buf.len().saturating_mul(4)).unwrap_or(u32::MAX);
        let ret = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut cap_bytes,
                false,
                AF_INET.0 as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if ret == ERROR_INSUFFICIENT_BUFFER.0 {
            let need = (cap_bytes as usize).div_ceil(4).saturating_add(32);
            if need <= buf.len() || need > 4 * 1024 * 1024 {
                return;
            }
            buf.resize(need, 0);
            continue;
        }
        if ret != 0 {
            return;
        }

        let byte_len = buf.len().saturating_mul(4);
        let header_size = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
        let row_size = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
        if byte_len < header_size || row_size == 0 {
            return;
        }
        let num_entries = buf[0] as usize;
        let max_entries = (byte_len - header_size) / row_size;
        let count = num_entries.min(max_entries);
        let base_ptr = buf.as_ptr() as *const u8;
        for i in 0..count {
            let row = unsafe {
                let row_ptr = base_ptr
                    .add(header_size + i * row_size)
                    .cast::<MIB_TCPROW_OWNER_PID>();
                row_ptr.read_unaligned()
            };
            if row.dwState == MIB_TCP_STATE_LISTEN.0 as u32 {
                let ip = Ipv4Addr::from(u32::from_be(row.dwLocalAddr));
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                out.push((IpAddr::V4(ip), port, row.dwOwningPid));
            }
        }
        return;
    }
}

fn collect_listening_tcp6(out: &mut Vec<(IpAddr, u16, u32)>) {
    let mut size: u32 = 0;
    let initial = unsafe {
        GetExtendedTcpTable(
            None,
            &mut size,
            false,
            AF_INET6.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if size == 0 || (initial != 0 && initial != ERROR_INSUFFICIENT_BUFFER.0) {
        return;
    }

    let mut buf: Vec<u32> = vec![0u32; (size as usize).div_ceil(4).saturating_add(16)];
    for _ in 0..4 {
        let mut cap_bytes = u32::try_from(buf.len().saturating_mul(4)).unwrap_or(u32::MAX);
        let ret = unsafe {
            GetExtendedTcpTable(
                Some(buf.as_mut_ptr().cast()),
                &mut cap_bytes,
                false,
                AF_INET6.0 as u32,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if ret == ERROR_INSUFFICIENT_BUFFER.0 {
            let need = (cap_bytes as usize).div_ceil(4).saturating_add(32);
            if need <= buf.len() || need > 4 * 1024 * 1024 {
                return;
            }
            buf.resize(need, 0);
            continue;
        }
        if ret != 0 {
            return;
        }

        let byte_len = buf.len().saturating_mul(4);
        let header_size = std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
        let row_size = std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
        if byte_len < header_size || row_size == 0 {
            return;
        }
        let num_entries = buf[0] as usize;
        let max_entries = (byte_len - header_size) / row_size;
        let count = num_entries.min(max_entries);
        let base_ptr = buf.as_ptr() as *const u8;
        for i in 0..count {
            let row = unsafe {
                let row_ptr = base_ptr
                    .add(header_size + i * row_size)
                    .cast::<MIB_TCP6ROW_OWNER_PID>();
                row_ptr.read_unaligned()
            };
            if row.dwState == MIB_TCP_STATE_LISTEN.0 as u32 {
                let ip = Ipv6Addr::from(row.ucLocalAddr);
                let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
                out.push((IpAddr::V6(ip), port, row.dwOwningPid));
            }
        }
        return;
    }
}

/// Reads CPU model name and base clock MHz from Windows Registry (1 zero-admin call at startup).
fn read_cpu_registry_info() -> (String, u32) {
    let mut name_buf = [0u16; 128];
    let mut name_bytes = (name_buf.len() * 2) as u32;
    let name_ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(name_buf.as_mut_ptr().cast()),
            Some(&mut name_bytes),
        )
    };
    let name = if name_ok.is_ok() {
        wide_buf_to_string(&name_buf)
    } else {
        String::new()
    };

    let mut mhz: u32 = 0;
    let mut mhz_bytes = std::mem::size_of::<u32>() as u32;
    let mhz_ok = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("~MHz"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut mhz as *mut u32).cast()),
            Some(&mut mhz_bytes),
        )
    };
    (name, if mhz_ok.is_ok() { mhz } else { 0 })
}

/// Single-syscall `GetPerformanceInfo` returning `(total_phys, used_phys, avail_phys, commit_bytes)`.
pub(crate) fn query_memory_perf_info() -> Option<(u64, u64, u64, u64)> {
    let mut pi = PERFORMANCE_INFORMATION {
        cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    unsafe { GetPerformanceInfo(&mut pi, pi.cb).ok()? };
    let ps = pi.PageSize as u64;
    if ps == 0 || pi.PhysicalTotal == 0 {
        return None;
    }
    let total = (pi.PhysicalTotal as u64).saturating_mul(ps);
    let avail = (pi.PhysicalAvailable as u64).saturating_mul(ps);
    let used = total.saturating_sub(avail);
    let commit = (pi.CommitTotal as u64).saturating_mul(ps);
    Some((total, used, avail, commit))
}

/// Parses PDH `\GPU Engine(*)\Utilization Percentage` instances into per-PID `(total_pct, dominant_engine)`.
pub(crate) fn parse_pdh_gpu_engine_per_pid(
    items: &[(String, f64)],
) -> HashMap<u32, (f64, &'static str)> {
    let mut out: HashMap<u32, (f64, &'static str, f64)> = HashMap::new();
    for (name, val) in items {
        if !val.is_finite() || *val <= 0.01 {
            continue;
        }
        let bytes = name.as_bytes();
        let Some(p_pos) = find_ascii_ci(bytes, b"pid_") else {
            continue;
        };
        let tail = &name[p_pos + 4..];
        let pid_end = tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
        let Ok(pid) = tail[..pid_end].parse::<u32>() else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let eng_label: &'static str = if let Some(e_pos) = find_ascii_ci(bytes, b"engtype_") {
            let et = &name[e_pos + 8..];
            let el = et.to_ascii_lowercase();
            if el.starts_with("videodecode") || el.starts_with("video decode") {
                "Video Decode"
            } else if el.starts_with("videoencode") || el.starts_with("video encode") {
                "Video Encode"
            } else if el.starts_with("videoprocessing") || el.starts_with("video processing") {
                "Video Proc"
            } else if el.starts_with("compute") {
                "Compute"
            } else if el.starts_with("copy") {
                "Copy"
            } else {
                "3D"
            }
        } else {
            "3D"
        };
        let entry = out.entry(pid).or_insert((0.0, eng_label, 0.0));
        entry.0 = (entry.0 + *val).clamp(0.0, 100.0);
        if *val > entry.2 {
            entry.1 = eng_label;
            entry.2 = *val;
        }
    }
    out.into_iter().map(|(pid, (pct, eng, _))| (pid, (pct, eng))).collect()
}

/// Counts active established TCP + UDP sockets per PID (Zero-Admin fallback for Net hover card).
/// Enforces a 16 MiB allocation ceiling and 3-attempt retry loop on `ERROR_INSUFFICIENT_BUFFER`.
fn enumerate_active_connections_per_pid() -> HashMap<u32, usize> {
    const MAX_TABLE_WORDS: usize = 4 * 1024 * 1024; // 16 MiB cap
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for af in [AF_INET.0 as u32, AF_INET6.0 as u32] {
        let mut size: u32 = 0;
        let init = unsafe {
            GetExtendedTcpTable(None, &mut size, false, af, TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
        };
        if size > 0 && (init == 0 || init == ERROR_INSUFFICIENT_BUFFER.0) {
            let init_words = (size as usize).div_ceil(4).saturating_add(32);
            if init_words <= MAX_TABLE_WORDS {
                let mut buf = vec![0u32; init_words];
                for _ in 0..3 {
                    let mut cap = u32::try_from(buf.len().saturating_mul(4)).unwrap_or(u32::MAX);
                    let ret = unsafe {
                        GetExtendedTcpTable(
                            Some(buf.as_mut_ptr().cast()),
                            &mut cap,
                            false,
                            af,
                            TCP_TABLE_OWNER_PID_CONNECTIONS,
                            0,
                        )
                    };
                    if ret == ERROR_INSUFFICIENT_BUFFER.0 {
                        let need = (cap as usize).div_ceil(4).saturating_add(64);
                        if need <= buf.len() || need > MAX_TABLE_WORDS {
                            break;
                        }
                        buf.resize(need, 0);
                        continue;
                    }
                    if ret == 0 {
                        let base = buf.as_ptr() as *const u8;
                        let byte_len = buf.len() * 4;
                        if af == AF_INET.0 as u32 {
                            let hdr = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
                            let rsz = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
                            let cnt = (buf[0] as usize).min(byte_len.saturating_sub(hdr) / rsz.max(1));
                            for i in 0..cnt {
                                let row = unsafe { base.add(hdr + i * rsz).cast::<MIB_TCPROW_OWNER_PID>().read_unaligned() };
                                if row.dwState == MIB_TCP_STATE_ESTAB.0 as u32 && row.dwOwningPid > 4 {
                                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                                }
                            }
                        } else {
                            let hdr = std::mem::offset_of!(MIB_TCP6TABLE_OWNER_PID, table);
                            let rsz = std::mem::size_of::<MIB_TCP6ROW_OWNER_PID>();
                            let cnt = (buf[0] as usize).min(byte_len.saturating_sub(hdr) / rsz.max(1));
                            for i in 0..cnt {
                                let row = unsafe { base.add(hdr + i * rsz).cast::<MIB_TCP6ROW_OWNER_PID>().read_unaligned() };
                                if row.dwState == MIB_TCP_STATE_ESTAB.0 as u32 && row.dwOwningPid > 4 {
                                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }

        let mut usize_b: u32 = 0;
        let uinit = unsafe {
            GetExtendedUdpTable(None, &mut usize_b, false, af, UDP_TABLE_OWNER_PID, 0)
        };
        if usize_b > 0 && (uinit == 0 || uinit == ERROR_INSUFFICIENT_BUFFER.0) {
            let init_words = (usize_b as usize).div_ceil(4).saturating_add(32);
            if init_words <= MAX_TABLE_WORDS {
                let mut ubuf = vec![0u32; init_words];
                for _ in 0..3 {
                    let mut ucap = u32::try_from(ubuf.len().saturating_mul(4)).unwrap_or(u32::MAX);
                    let ret = unsafe {
                        GetExtendedUdpTable(
                            Some(ubuf.as_mut_ptr().cast()),
                            &mut ucap,
                            false,
                            af,
                            UDP_TABLE_OWNER_PID,
                            0,
                        )
                    };
                    if ret == ERROR_INSUFFICIENT_BUFFER.0 {
                        let need = (ucap as usize).div_ceil(4).saturating_add(64);
                        if need <= ubuf.len() || need > MAX_TABLE_WORDS {
                            break;
                        }
                        ubuf.resize(need, 0);
                        continue;
                    }
                    if ret == 0 {
                        let base = ubuf.as_ptr() as *const u8;
                        let byte_len = ubuf.len() * 4;
                        if af == AF_INET.0 as u32 {
                            let hdr = std::mem::offset_of!(MIB_UDPTABLE_OWNER_PID, table);
                            let rsz = std::mem::size_of::<windows::Win32::NetworkManagement::IpHelper::MIB_UDPROW_OWNER_PID>();
                            let cnt = (ubuf[0] as usize).min(byte_len.saturating_sub(hdr) / rsz.max(1));
                            for i in 0..cnt {
                                let row = unsafe {
                                    base.add(hdr + i * rsz)
                                        .cast::<windows::Win32::NetworkManagement::IpHelper::MIB_UDPROW_OWNER_PID>()
                                        .read_unaligned()
                                };
                                if row.dwOwningPid > 4 {
                                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                                }
                            }
                        } else {
                            let hdr = std::mem::offset_of!(MIB_UDP6TABLE_OWNER_PID, table);
                            let rsz = std::mem::size_of::<windows::Win32::NetworkManagement::IpHelper::MIB_UDP6ROW_OWNER_PID>();
                            let cnt = (ubuf[0] as usize).min(byte_len.saturating_sub(hdr) / rsz.max(1));
                            for i in 0..cnt {
                                let row = unsafe {
                                    base.add(hdr + i * rsz)
                                        .cast::<windows::Win32::NetworkManagement::IpHelper::MIB_UDP6ROW_OWNER_PID>()
                                        .read_unaligned()
                                };
                                if row.dwOwningPid > 4 {
                                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    counts
}

/// ASCII case-insensitive byte substring search (never allocates, never panics on UTF-8).
pub(crate) fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// Extracts `<title>...</title>` directly from raw HTTP/HTML bytes without `.to_lowercase()`
/// offset arithmetic (completely immune to multi-byte UTF-8 case-folding panics such as `İ`/`ẞ`/`K`).
pub(crate) fn extract_html_title(bytes: &[u8]) -> String {
    let Some(start_tag) = find_ascii_ci(bytes, b"<title") else {
        return String::new();
    };
    let after_tag = &bytes[start_tag + 6..];
    match after_tag.first() {
        Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') => {}
        _ => return String::new(),
    }
    let Some(gt_rel) = after_tag.iter().position(|&b| b == b'>') else {
        return String::new();
    };
    let content = &after_tag[gt_rel + 1..];
    let Some(end_rel) = find_ascii_ci(content, b"</title>") else {
        return String::new();
    };
    let raw = String::from_utf8_lossy(&content[..end_rel]);
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(100)
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HeadResponse {
    status: u16,
    is_html: bool,
    has_www_auth: bool,
}

fn parse_head_response(bytes: &[u8]) -> Option<HeadResponse> {
    let header_end = find_ascii_ci(bytes, b"\r\n\r\n")
        .or_else(|| find_ascii_ci(bytes, b"\n\n"))
        .unwrap_or(bytes.len());
    let head_str = String::from_utf8_lossy(&bytes[..header_end]);
    let mut lines = head_str.lines();
    let first_line = lines.next()?;
    if !first_line.starts_with("HTTP/") {
        return None;
    }
    let status: u16 = first_line.split_whitespace().nth(1)?.parse().ok()?;
    let mut is_html = false;
    let mut has_www_auth = false;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let name = name.trim();
            let val = val.trim();
            if name.eq_ignore_ascii_case("content-type")
                && find_ascii_ci(val.as_bytes(), b"text/html").is_some()
            {
                is_html = true;
            } else if name.eq_ignore_ascii_case("www-authenticate") {
                has_www_auth = true;
            }
        }
    }
    Some(HeadResponse {
        status,
        is_html,
        has_www_auth,
    })
}

/// Layer 5 — Safe two-step HTTP probe:
/// 1. Sends `HEAD / HTTP/1.1` first (500 ms timeout).
/// 2. Classifies `401`/`403` with `text/html` or `WWW-Authenticate` as protected Web UI without `GET`.
/// 3. Only sends a capped 8 KB `GET /` for `<title>` if `HEAD` returned `200..=399` and `text/html`.
pub(crate) fn probe_http_port(ip: IpAddr, port: u16) -> Option<ProbeResult> {
    let addr = SocketAddr::new(ip, port);
    let host_header = format_host_header(ip, port);

    // Step 1: HEAD / (enforcing strict wall-clock deadline so slow/trickling sockets cannot hang workers)
    let mut head_stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT).ok()?;
    let head_deadline = Instant::now() + PROBE_TIMEOUT;
    let _ = head_stream.set_read_timeout(Some(PROBE_TIMEOUT));
    let _ = head_stream.set_write_timeout(Some(PROBE_TIMEOUT));
    let head_req = format!(
        "HEAD / HTTP/1.1\r\nHost: {}\r\nUser-Agent: Strom-Widget\r\nConnection: close\r\n\r\n",
        host_header
    );
    head_stream.write_all(head_req.as_bytes()).ok()?;

    let mut head_buf = vec![0u8; MAX_HEAD_BYTES];
    let mut head_total = 0usize;
    while head_total < head_buf.len() {
        let remaining = head_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let _ = head_stream.set_read_timeout(Some(remaining));
        match head_stream.read(&mut head_buf[head_total..]) {
            Ok(0) => break,
            Ok(n) => {
                head_total += n;
                if find_ascii_ci(&head_buf[..head_total], b"\r\n\r\n").is_some()
                    || find_ascii_ci(&head_buf[..head_total], b"\n\n").is_some()
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    drop(head_stream);

    if head_total == 0 {
        return None;
    }
    let head = parse_head_response(&head_buf[..head_total])?;

    // Protected Web UI (401/403 with text/html or WWW-Authenticate): report without sending GET.
    if (head.status == 401 || head.status == 403) && (head.is_html || head.has_www_auth) {
        return Some(ProbeResult {
            status: head.status,
            title: String::new(),
            protected: true,
        });
    }

    // Only follow up with capped 8 KB GET / when HEAD returned 200..=399 AND Content-Type text/html.
    if !(200..=399).contains(&head.status) || !head.is_html {
        return None;
    }

    let mut title = String::new();
    if let Ok(mut get_stream) = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT) {
        let get_deadline = Instant::now() + PROBE_TIMEOUT;
        let _ = get_stream.set_read_timeout(Some(PROBE_TIMEOUT));
        let _ = get_stream.set_write_timeout(Some(PROBE_TIMEOUT));
        let get_req = format!(
            "GET / HTTP/1.1\r\nHost: {}\r\nUser-Agent: Strom-Widget\r\nAccept: text/html\r\nConnection: close\r\n\r\n",
            host_header
        );
        if get_stream.write_all(get_req.as_bytes()).is_ok() {
            let mut get_buf = vec![0u8; MAX_GET_BYTES];
            let mut get_total = 0usize;
            while get_total < get_buf.len() {
                let remaining = get_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let _ = get_stream.set_read_timeout(Some(remaining));
                match get_stream.read(&mut get_buf[get_total..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        get_total += n;
                        if find_ascii_ci(&get_buf[..get_total], b"</title>").is_some() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            if get_total > 0 {
                title = extract_html_title(&get_buf[..get_total]);
            }
        }
    }

    Some(ProbeResult {
        status: head.status,
        title,
        protected: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn safety_shield_blocks_oauth_cli_ephemeral_and_db_ports() {
        let long_dwell = Duration::from_secs(60);
        let short_dwell = Duration::from_secs(5);

        // Layer 1: Denylisted processes NEVER probed (not even manually!)
        for proc in ["rclone", "rclone.exe", "gh", "gcloud", "wrangler", "claude", "code", "postgres", "redis-server", "chrome", "svchost"] {
            assert!(!should_probe_port(proc, 3000, long_dwell, false), "{proc} auto");
            assert!(!should_probe_port(proc, 3000, long_dwell, true), "{proc} manual");
        }

        // Layer 3: Ephemeral ports (>= 49152) and OAuth/DB ports NEVER probed
        for port in [22, 1433, 1455, 3306, 5432, 6379, 8085, 8400, 8888, 8976, 9005, 27017, 49152, 53682, 65000] {
            assert!(!should_probe_port("node", port, long_dwell, false), "port {port} auto");
            assert!(!should_probe_port("node", port, long_dwell, true), "port {port} manual");
        }

        // Fail-closed on unresolved process names or missing create_time == 0
        assert!(!should_probe_port("", 3000, long_dwell, true));
        assert!(!should_probe_port("PID 1234", 3000, long_dwell, false));
        assert!(!should_probe_port("PID 1234", 3000, long_dwell, true));
        assert!(!should_probe_socket("node", 0, 3000, long_dwell, true));
        assert!(should_probe_socket("node", 99999, 3000, long_dwell, true));

        // Layer 2: Unknown process blocked on auto-probe, allowed on manual scan for safe port
        assert!(!should_probe_port("my-custom-tool", 8080, long_dwell, false));
        assert!(should_probe_port("my-custom-tool", 8080, short_dwell, true));

        // Layer 4: Allowlisted web server requires >= 15 s dwell for auto-probe
        assert!(!should_probe_port("node", 5173, short_dwell, false));
        assert!(should_probe_port("node", 5173, Duration::from_secs(15), false));
        assert!(should_probe_port("python3", 8000, short_dwell, true));
    }

    #[test]
    fn extract_html_title_is_utf8_panic_free_on_case_expanding_chars() {
        // İ (U+0130: 2B -> 3B on lowercase), ẞ (U+1E9E: 3B -> 2B), K (U+212A: 3B -> 1B)
        let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n\
            <html><head><meta name=\"İẞK\"><TITLE lang=\"de\">  Über  İẞK   App </TITLE></head></html>";
        assert_eq!(extract_html_title(html.as_bytes()), "Über İẞK App");

        // Must ignore `<titlebar>` and handle missing closing tag cleanly
        assert_eq!(extract_html_title(b"<titlebar>no</titlebar>"), "");
        assert_eq!(extract_html_title(b"<title>unclosed"), "");
    }

    #[test]
    fn passive_hints_cover_known_dev_servers_only() {
        assert_eq!(passive_dev_hint("node", 5173), Some("Vite Dev Server"));
        assert_eq!(passive_dev_hint("ollama", 11434), Some("Ollama AI Server"));
        assert_eq!(passive_dev_hint("rclone", 53682), None);
        assert_eq!(passive_dev_hint("postgres", 5432), None);
        assert_eq!(passive_dev_hint("node", 53682), None);
    }

    #[test]
    fn probe_http_uses_head_first_and_only_gets_html() {
        // Test 1: 401 with WWW-Authenticate must NOT receive a GET request
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen_get = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen_get_bg = Arc::clone(&seen_get);
        let handle = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 512];
                let n = stream.read(&mut req).unwrap_or(0);
                if req[..n].starts_with(b"GET ") {
                    seen_get_bg.store(true, Ordering::Relaxed);
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"Admin\"\r\nContent-Length: 0\r\n\r\n",
                );
            }
        });
        let res = probe_http_port(IpAddr::V4(Ipv4Addr::LOCALHOST), port).expect("401 classified");
        handle.join().unwrap();
        assert_eq!(res.status, 401);
        assert!(res.protected);
        assert!(!seen_get.load(Ordering::Relaxed));

        // Test 2: 200 JSON API must NOT receive a GET request and returns None
        let listener2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port2 = listener2.local_addr().unwrap().port();
        let handle2 = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener2.accept() {
                let mut req = [0u8; 512];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n",
                );
            }
        });
        assert!(probe_http_port(IpAddr::V4(Ipv4Addr::LOCALHOST), port2).is_none());
        handle2.join().unwrap();

        // Test 3: 200 text/html gets HEAD then GET and parses title
        let listener3 = TcpListener::bind("127.0.0.1:0").unwrap();
        let port3 = listener3.local_addr().unwrap().port();
        let handle3 = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener3.accept() {
                    let mut req = [0u8; 512];
                    let n = stream.read(&mut req).unwrap_or(0);
                    if req[..n].starts_with(b"HEAD ") {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n",
                        );
                    } else if req[..n].starts_with(b"GET ") {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><head><title>Demo UI</title></head></html>",
                        );
                    }
                }
            }
        });
        let res3 = probe_http_port(IpAddr::V4(Ipv4Addr::LOCALHOST), port3).expect("html ok");
        handle3.join().unwrap();
        assert_eq!(res3.status, 200);
        assert_eq!(res3.title, "Demo UI");
        assert!(!res3.protected);
    }

    #[test]
    fn enumerates_both_ipv4_and_ipv6_loopback_listeners() {
        let l4 = TcpListener::bind("127.0.0.1:0").unwrap();
        let p4 = l4.local_addr().unwrap().port();
        let l6 = TcpListener::bind("[::1]:0").ok();
        let p6 = l6.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.port());
        let me = std::process::id();

        let ports = get_listening_tcp_ports();
        assert!(
            ports.iter().any(|&(ip, port, pid)| ip == IpAddr::V4(Ipv4Addr::LOCALHOST) && port == p4 && pid == me),
            "IPv4 listener on :{p4} must be enumerated"
        );
        if let Some(port6) = p6 {
            assert!(
                ports.iter().any(|&(ip, port, pid)| ip == IpAddr::V6(Ipv6Addr::LOCALHOST) && port == port6 && pid == me),
                "IPv6 listener on :{port6} must be enumerated"
            );
        }
        drop(l4);
        drop(l6);
    }

    #[test]
    fn select_rapl_sums_multi_socket_pkg_ignores_total_and_never_adds_cores() {
        // Dual-socket PKG + Core* + bogus _Total => sums ONLY PKG instances
        let dual = vec![
            ("_Total".to_string(), 999_000.0),
            ("RAPL_Package0_PKG".to_string(), 55_000.0),
            ("RAPL_Package1_PKG".to_string(), 62_500.0),
            ("RAPL_Package0_Core0".to_string(), 18_000.0),
            ("RAPL_Package0_PP0".to_string(), 40_000.0),
        ];
        assert_eq!(select_rapl_cpu_power(&dual), Some((117.5, CpuSource::RaplPackage)));

        // Single-socket AMD Ryzen 7000 profile where _Total == 0.0
        let ryzen = vec![
            ("_Total".to_string(), 0.0),
            ("RAPL_Package0_PKG".to_string(), 61_240.0),
            ("RAPL_Package0_Core0".to_string(), 6_000.0),
            ("RAPL_Package0_Core1".to_string(), 5_500.0),
        ];
        assert_eq!(select_rapl_cpu_power(&ryzen), Some((61.24, CpuSource::RaplPackage)));

        // Fallback to PP0 / CORE when PKG is absent
        let core_only = vec![
            ("_Total".to_string(), 0.0),
            ("RAPL_Package0_PP0".to_string(), 34_500.0),
        ];
        assert_eq!(select_rapl_cpu_power(&core_only), Some((34.5, CpuSource::RaplCore)));

        // _Total alone is NEVER trusted
        let total_only = vec![("_Total".to_string(), 45_000.0)];
        assert_eq!(select_rapl_cpu_power(&total_only), None);
    }

    #[test]
    fn select_rapl_dedup_guards_mirrored_amd_dies_hash_suffixes_and_multi_socket() {
        // 1. Mirrored single-socket AMD multi-die duplicate (<= 2% delta -> takes max, NOT 2x sum!)
        let mirrored_amd = vec![
            ("_Total".to_string(), 0.0),
            ("RAPL_Package0_PKG".to_string(), 62_000.0),
            ("RAPL_Package1_PKG".to_string(), 62_800.0),
        ];
        let (w_mir, src_mir, names_mir) =
            select_rapl_cpu_power_dedup(&mirrored_amd, 1).expect("mirrored dedup");
        assert_eq!(src_mir, CpuSource::RaplPackage);
        assert_eq!(w_mir, 62.8);
        assert_eq!(names_mir.len(), 1);

        // 2. PDH `#1` suffix duplicate -> deduplicates to first valid canonical entry
        let hash_dup = vec![
            ("RAPL_Package0_PKG".to_string(), 54_200.0),
            ("RAPL_Package0_PKG#1".to_string(), 54_200.0),
            ("rapl_package0_pkg#2".to_string(), 54_000.0),
        ];
        let (w_dup, _, names_dup) =
            select_rapl_cpu_power_dedup(&hash_dup, 2).expect("hash suffix dedup");
        assert_eq!(w_dup, 54.2);
        assert_eq!(names_dup, vec!["RAPL_Package0_PKG".to_string()]);

        // 3. Sub-die CCD0 / Die0 alongside whole PKG -> ignores sub-die completely
        let with_ccd = vec![
            ("RAPL_Package0_PKG".to_string(), 71_500.0),
            ("RAPL_Package0_CCD0_PKG".to_string(), 32_000.0),
            ("RAPL_Package0_Die1_PKG".to_string(), 29_000.0),
            ("RAPL_Package0_Node0_PKG".to_string(), 28_000.0),
        ];
        let (w_ccd, _, names_ccd) =
            select_rapl_cpu_power_dedup(&with_ccd, 1).expect("sub-die ignored");
        assert_eq!(w_ccd, 71.5);
        assert_eq!(names_ccd, vec!["RAPL_Package0_PKG".to_string()]);

        // 4. Genuine 2-socket server (`physical_packages == 2`) sums both packages!
        let dual_srv = vec![
            ("RAPL_Package0_PKG".to_string(), 85_000.0),
            ("RAPL_Package1_PKG".to_string(), 85_400.0),
        ];
        let (w_srv, src_srv, names_srv) =
            select_rapl_cpu_power_dedup(&dual_srv, 2).expect("2-socket sum");
        assert_eq!(src_srv, CpuSource::RaplPackage);
        assert_eq!(w_srv, 170.4);
        assert_eq!(names_srv.len(), 2);

        // 5. P2-2a: 2-socket system with duplicate socket-0 aliases (`PKG` + `PKG_0`) MUST deduplicate
        //    per socket_idx BEFORE applying `cap_pkgs` (never double-count socket 0!).
        let dup_sock0_only = vec![
            ("RAPL_Package0_PKG".to_string(), 55_000.0),
            ("RAPL_Package0_PKG_0".to_string(), 55_000.0),
        ];
        let (w_s0, _, names_s0) =
            select_rapl_cpu_power_dedup(&dup_sock0_only, 2).expect("socket0 alias dedup");
        assert_eq!(w_s0, 55.0);
        assert_eq!(names_s0, vec!["RAPL_Package0_PKG".to_string()]);

        let dup_sock0_plus_sock1 = vec![
            ("RAPL_Package0_PKG".to_string(), 55_000.0),
            ("RAPL_Package0_PKG_0".to_string(), 55_000.0),
            ("RAPL_Package1_PKG".to_string(), 60_000.0),
        ];
        let (w_s01, _, names_s01) =
            select_rapl_cpu_power_dedup(&dup_sock0_plus_sock1, 2).expect("2-socket dedup + sum");
        assert_eq!(w_s01, 115.0);
        assert_eq!(names_s01.len(), 2);

        // 6. P2-2b: single-socket exposing ONLY sub-die entries (`CCD0` + `CCD1`, no whole `PKG`)
        //    differing by > 2% sums both dies instead of truncating `CCD1`.
        let sub_dies_only = vec![
            ("RAPL_Package0_CCD0_PKG".to_string(), 35_000.0),
            ("RAPL_Package0_CCD1_PKG".to_string(), 22_000.0),
        ];
        let (w_sd, src_sd, names_sd) =
            select_rapl_cpu_power_dedup(&sub_dies_only, 1).expect("sub-dies summed");
        assert_eq!(src_sd, CpuSource::RaplPackage);
        assert_eq!(w_sd, 57.0);
        assert_eq!(names_sd.len(), 2);

        // Mirrored sub-dies (<= 2% delta) still deduplicate to `max`.
        let mirrored_sub_dies = vec![
            ("RAPL_Package0_CCD0_PKG".to_string(), 62_000.0),
            ("RAPL_Package0_CCD1_PKG".to_string(), 62_500.0),
        ];
        let (w_msd, _, names_msd) =
            select_rapl_cpu_power_dedup(&mirrored_sub_dies, 1).expect("mirrored sub-dies max");
        assert_eq!(w_msd, 62.5);
        assert_eq!(names_msd.len(), 1);

        // 7. Live physical_packages query always returns >= 1
        assert!(query_physical_package_count() >= 1);
    }

    #[test]
    fn select_top_process_groups_keeps_low_ram_high_disk_and_high_cpu_apps() {
        let mut groups: Vec<RamGroup> = (1..=10)
            .map(|i| RamGroup {
                n: format!("heavy_ram_{i}"),
                title: format!("Heavy RAM {i}"),
                count: 1,
                mem: i * 500_000_000,
                cpu: 0.5,
                disk_bps: 0.0,
                net_bps: None,
                rep_pid: 1000 + i as u32,
                pids: vec![1000 + i as u32],
            })
            .collect();
        // Low-RAM, high-Disk utility outside top-8 RAM
        groups.push(RamGroup {
            n: "robocopy".into(),
            title: "robocopy".into(),
            count: 1,
            mem: 12_000_000,
            cpu: 2.0,
            disk_bps: 240_000_000.0,
            net_bps: None,
            rep_pid: 2001,
            pids: vec![2001],
        });
        // Low-RAM, high-CPU utility outside top-8 RAM
        groups.push(RamGroup {
            n: "ffmpeg".into(),
            title: "ffmpeg".into(),
            count: 1,
            mem: 25_000_000,
            cpu: 48.5,
            disk_bps: 4_000_000.0,
            net_bps: None,
            rep_pid: 2002,
            pids: vec![2002],
        });

        let selected = select_top_process_groups(groups, 8);
        assert!(selected.len() <= 8);
        assert!(
            selected.iter().any(|g| g.n == "robocopy" && g.disk_bps == 240_000_000.0),
            "high-Disk low-RAM robocopy must be included in union"
        );
        assert!(
            selected.iter().any(|g| g.n == "ffmpeg" && g.cpu == 48.5),
            "high-CPU low-RAM ffmpeg must be included in union"
        );
        // Deduplicated: no duplicate `n` entries
        let unique: std::collections::HashSet<&str> =
            selected.iter().map(|g| g.n.as_str()).collect();
        assert_eq!(unique.len(), selected.len());
    }

    #[test]
    fn aggregate_pdh_gpu_engine_sums_active_engines_and_isolates_luids() {
        let items = vec![
            // Adapter A (iGPU): 12% 3D + 50% Copy (ignored)
            ("pid_100_luid_0x00000000_0x00001111_phys_0_eng_0_engtype_3D".to_string(), 12.0),
            ("pid_100_luid_0x00000000_0x00001111_phys_0_eng_1_engtype_Copy".to_string(), 50.0),
            // Adapter B (dGPU): 30% + 25% 3D + 15% VideoDecode = 70%
            ("pid_200_luid_0x00000000_0x00002222_phys_0_eng_0_engtype_3D".to_string(), 30.0),
            ("pid_201_luid_0x00000000_0x00002222_phys_0_eng_0_engtype_3D".to_string(), 25.0),
            ("pid_202_luid_0x00000000_0x00002222_phys_0_eng_2_engtype_VideoDecode".to_string(), 15.0),
            ("pid_203_luid_0x00000000_0x00002222_phys_0_eng_3_engtype_Security".to_string(), 90.0),
        ];
        // Picks max LUID (70%) rather than summing iGPU + dGPU (82%)
        assert_eq!(aggregate_pdh_gpu_engine(&items), Some(70.0));

        // Clamps above 100%
        let saturated = vec![
            ("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_Compute".to_string(), 80.0),
            ("pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D".to_string(), 65.0),
        ];
        assert_eq!(aggregate_pdh_gpu_engine(&saturated), Some(100.0));

        // Copy-only yields None (falls back to IdleOnly)
        let copy_only = vec![
            ("pid_1_luid_0x0_0x1_phys_0_eng_1_engtype_Copy".to_string(), 40.0),
        ];
        assert_eq!(aggregate_pdh_gpu_engine(&copy_only), None);
    }

    #[test]
    fn parse_battery_rate_handles_discharging_charging_and_unknown() {
        // Negative mW while on battery => positive discharge watts
        assert_eq!(parse_battery_rate_w(-18_500, BATTERY_DISCHARGING, true), Some(18.5));
        // Positive mW with BATTERY_DISCHARGING flag (EC quirk) => positive discharge watts
        assert_eq!(parse_battery_rate_w(14_200, BATTERY_DISCHARGING, true), Some(14.2));
        // Charging on AC => negative watts (not used as discharge)
        assert_eq!(parse_battery_rate_w(32_000, BATTERY_CHARGING, false), Some(-32.0));
        // Unknown rate sentinel => None
        assert_eq!(parse_battery_rate_w(BATTERY_UNKNOWN_RATE as i32, BATTERY_DISCHARGING, true), None);
        // Zero => None
        assert_eq!(parse_battery_rate_w(0, BATTERY_DISCHARGING, true), None);
    }

    #[test]
    fn collapsed_sampler_never_scans_ports_or_builds_ram_groups() {
        let probing = Arc::new(AtomicBool::new(true));
        let mut sampler = HardwareSampler::new(None, Arc::clone(&probing));
        // Even if caller mistakenly passes ports_wanted=true / probing_wanted=true while expanded=false,
        // collapsed mode MUST keep probing_allowed false and all_ports, web, and top empty.
        let raw = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                probing_wanted: true,
                auto_probe_web_uis: true,
                scan_web_requested: true,
                expanded: false,
                strip_shows_sys: false,
                strip_shows_gpu: false,
                strip_shows_disk: false,
                mode_estimated: false,
                hover_kind: 0,
            },
        );
        assert!(!probing.load(Ordering::Acquire), "collapsed must disable probing_allowed");
        assert!(raw.util.is_finite() && (0.0..=100.0).contains(&raw.util));
        assert!(sampler.last_sys_view.all_ports.is_empty());
        assert!(sampler.last_sys_view.web.is_empty());
        assert!(sampler.last_sys_view.top.is_empty());
        assert!(sampler.last_sys_view.processes.is_empty());
    }

    #[test]
    fn live_tab_allows_passive_ports_without_enabling_http_probing() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("set nonblocking");
        let port = listener.local_addr().unwrap().port();

        let probing = Arc::new(AtomicBool::new(true));
        let mut sampler = HardwareSampler::new(None, Arc::clone(&probing));
        let _ = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                probing_wanted: false,
                auto_probe_web_uis: true,
                scan_web_requested: false,
                expanded: true,
                strip_shows_sys: false,
                strip_shows_gpu: false,
                strip_shows_disk: false,
                mode_estimated: false,
                hover_kind: 0,
            },
        );
        assert!(
            !probing.load(Ordering::Acquire),
            "ActiveTab::Live passive port scan MUST keep probing_allowed == false"
        );
        assert!(
            sampler.ports_were_wanted,
            "Tick-0 passive port refresh must engage when expanded with ports_wanted == true"
        );
        std::thread::sleep(Duration::from_millis(50));
        match listener.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Ok((_, peer)) => panic!("unexpected probe connection from {peer} on Live tab :{port}"),
            Err(e) => panic!("unexpected accept error on :{port}: {e}"),
        }
    }

    #[test]
    fn live_loopback_ephemeral_listener_receives_zero_probes() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral loopback");
        listener.set_nonblocking(true).expect("set nonblocking");
        let port = listener.local_addr().unwrap().port();

        // Layer 3 & Layer 4 shield: OS-assigned ephemeral ports (>= 49152) and fresh sockets
        // must NEVER be probed automatically (and ephemeral ports are blocked even manually).
        if port >= EPHEMERAL_PORT_MIN {
            assert!(!should_probe_port("node", port, Duration::from_secs(60), false));
            assert!(!should_probe_port("node", port, Duration::from_secs(60), true));
        }
        assert!(!should_probe_port("node", port, Duration::from_secs(5), false));
        assert!(!should_probe_port("rclone", port, Duration::from_secs(60), false));
        assert!(!should_probe_port("rclone", port, Duration::from_secs(60), true));

        // Run live HardwareSampler with auto_probe_web_uis = false AND true on the System tab.
        let mut sampler = HardwareSampler::new(None, Arc::new(AtomicBool::new(true)));
        let _ = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                probing_wanted: true,
                auto_probe_web_uis: false,
                scan_web_requested: false,
                expanded: true,
                strip_shows_sys: false,
                strip_shows_gpu: false,
                strip_shows_disk: false,
                mode_estimated: false,
                hover_kind: 0,
            },
        );
        let _ = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                probing_wanted: true,
                auto_probe_web_uis: true,
                scan_web_requested: false,
                expanded: true,
                strip_shows_sys: false,
                strip_shows_gpu: false,
                strip_shows_disk: false,
                mode_estimated: false,
                hover_kind: 0,
            },
        );
        std::thread::sleep(Duration::from_millis(80));

        // Zero TCP connections must ever have been attempted on our ephemeral loopback listener.
        match listener.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Ok((_, peer)) => panic!("unexpected probe connection from {peer} to ephemeral :{port}"),
            Err(e) => panic!("unexpected accept error on :{port}: {e}"),
        }
    }

    #[test]
    fn extract_html_title_handles_empty_long_invalid_utf8_and_8kb_cap() {
        assert_eq!(extract_html_title(b"<title></title>"), "");
        assert_eq!(extract_html_title(b"<TITLE>   \r\n\t  </TITLE>"), "");

        // Long titles are safely truncated to 100 chars without splitting UTF-8 code points.
        let long_inner = "\u{00fc}".repeat(150);
        let long_html = format!("<title>{long_inner}</title>");
        let parsed_long = extract_html_title(long_html.as_bytes());
        assert_eq!(parsed_long.chars().count(), 100);

        // Invalid UTF-8 bytes outside/inside HTML never panic.
        let mut raw = Vec::new();
        raw.extend_from_slice(&[0xFF, 0xFE, 0x80]);
        raw.extend_from_slice(b"<title>Safe \xFF Title</title>");
        let parsed = extract_html_title(&raw);
        assert!(parsed.starts_with("Safe "));
        assert!(parsed.ends_with(" Title"));

        // Live 8 KB GET read cap: server sends > 16 KB padding before </title>; probe must
        // stop cleanly at MAX_GET_BYTES without hanging or panicking.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req = [0u8; 512];
                    let n = stream.read(&mut req).unwrap_or(0);
                    if req[..n].starts_with(b"HEAD ") {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n",
                        );
                    } else if req[..n].starts_with(b"GET ") {
                        let mut payload =
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><head>"
                                .to_vec();
                        payload.extend(std::iter::repeat_n(b'A', MAX_GET_BYTES * 2));
                        payload.extend_from_slice(b"<title>TooLate</title></head></html>");
                        let _ = stream.write_all(&payload);
                    }
                }
            }
        });
        let res = probe_http_port(IpAddr::V4(Ipv4Addr::LOCALHOST), port).expect("200 html ok");
        server.join().unwrap();
        assert_eq!(res.status, 200);
        assert_eq!(res.title, "");
    }

    #[test]
    fn ipv4_and_ipv6_listener_formatting_and_probe_targets() {
        let v4_lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let v4_any = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        let v4_lan = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
        let v6_lo = IpAddr::V6(Ipv6Addr::LOCALHOST);
        let v6_any = IpAddr::V6(Ipv6Addr::UNSPECIFIED);
        let v6_lan = IpAddr::V6("fd00::1".parse().unwrap());

        assert_eq!(format_listener_addr(v4_lo), "127.0.0.1");
        assert_eq!(format_listener_addr(v6_lo), "[::1]");
        assert_eq!(format_listener_addr(v6_any), "[::]");

        assert_eq!(format_listener_url(v4_lo, 5173), "http://localhost:5173/");
        assert_eq!(format_listener_url(v6_lo, 5173), "http://localhost:5173/");
        assert_eq!(format_listener_url(v6_any, 8080), "http://localhost:8080/");
        assert_eq!(format_listener_url(v4_lan, 3000), "http://192.168.1.20:3000/");
        assert_eq!(format_listener_url(v6_lan, 3000), "http://[fd00::1]:3000/");

        assert_eq!(format_host_header(v6_lo, 5173), "localhost:5173");
        assert_eq!(format_host_header(v6_lan, 8080), "[fd00::1]:8080");
        assert_eq!(probe_target_ip(v4_any), v4_lo);
        assert_eq!(probe_target_ip(v6_any), v6_lo);
    }

    #[test]
    fn select_rapl_handles_case_insensitivity_and_rejects_bogus_values() {
        let items = vec![
            ("rapl_package0_pkg".to_string(), 42_345.0),
            ("RAPL_PACKAGE1_PKG".to_string(), f64::NAN),
            ("RAPL_Package2_PKG".to_string(), 1_500_000.0), // >= 1_000_000 mW ignored
            ("RAPL_Package3_PKG".to_string(), 0.05),        // <= 0.1 mW ignored
        ];
        assert_eq!(select_rapl_cpu_power(&items), Some((42.35, CpuSource::RaplPackage)));

        let core_suffix = vec![("RAPL_Package0_Core".to_string(), 28_000.0)];
        assert_eq!(select_rapl_cpu_power(&core_suffix), Some((28.0, CpuSource::RaplCore)));

        let empty: Vec<(String, f64)> = Vec::new();
        assert_eq!(select_rapl_cpu_power(&empty), None);
    }

    #[test]
    fn probe_http_enforces_wall_clock_deadline_against_trickling_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 256];
                let _ = stream.read(&mut req);
                let header = b"HTTP/1.1 200 OK\r\nX-Slow: ";
                let _ = stream.write_all(header);
                // Trickle 1 byte every 80 ms without ever sending `\r\n\r\n`.
                for _ in 0..40 {
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    if stream.write_all(b"a").is_err() {
                        break;
                    }
                }
            }
        });

        let t0 = Instant::now();
        let _ = probe_http_port(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
        let elapsed = t0.elapsed();
        stop.store(true, Ordering::Relaxed);
        let _ = server.join();
        assert!(
            elapsed < Duration::from_millis(1500),
            "trickling socket should abort at wall-clock deadline, took {:?}",
            elapsed
        );
    }

    #[test]
    fn probe_pool_cancels_queued_jobs_when_probing_disallowed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let cache = Arc::new(Mutex::new(HashMap::new()));
        let gen = Arc::new(AtomicU64::new(0));
        let allowed = Arc::new(AtomicBool::new(false));
        let mut pool = ProbePool::new(Arc::clone(&cache), gen, Arc::clone(&allowed), None);
        let submitted = pool.submit(ProbeJob {
            key: (1234, 5678, port),
            ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
        });
        assert!(!submitted, "submit must refuse when probing_allowed is false");
        std::thread::sleep(Duration::from_millis(50));
        assert!(matches!(
            listener.accept(),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
        ));
    }

    #[test]
    fn cpu_perf_deltas_match_task_manager_busy_formula() {
        let prev = vec![
            CpuPerfRow {
                idle_time: 700,
                kernel_time: 800, // includes 700 idle + 100 busy kernel
                user_time: 200,
                ..Default::default()
            },
            CpuPerfRow {
                idle_time: 500,
                kernel_time: 600, // includes 500 idle + 100 busy kernel
                user_time: 400,
                ..Default::default()
            },
        ];
        let cur = vec![
            CpuPerfRow {
                idle_time: 1400,   // d_idle = 700
                kernel_time: 1650, // d_kern = 850
                user_time: 350,    // d_user = 150 -> d_total = 1000, d_busy = 300
                ..Default::default()
            },
            CpuPerfRow {
                idle_time: 1000,   // d_idle = 500
                kernel_time: 1100, // d_kern = 500
                user_time: 900,    // d_user = 500 -> d_total = 1000, d_busy = 500
                ..Default::default()
            },
        ];
        // Combined: 800 busy / 2000 total = 40.0%
        assert_eq!(compute_cpu_pct_from_perf_deltas(&prev, &cur), Some(40.0));
        // Empty or zero-delta inputs return None safely
        assert_eq!(compute_cpu_pct_from_perf_deltas(&[], &[]), None);
        assert_eq!(compute_cpu_pct_from_perf_deltas(&cur, &cur), None);
    }

    #[test]
    fn aggregate_net_deltas_prevents_vpn_double_counting_and_handles_hotplug_resets() {
        let mut prev = HashMap::new();
        let wifi = NetRowSnapshot {
            luid: 1,
            alias: "Wi-Fi".into(),
            description: "RZ616 Wi-Fi 6E 160MHz".into(),
            if_type: 71, // IEEE 802.11
            oper_up: true,
            is_hardware: true,
            is_filter: false,
            connector_present: true,
            has_mac: true,
            transmit_link_speed: 1_200_000_000,
            in_octets: 10_000_000,
            out_octets: 2_000_000,
        };
        let vpn = NetRowSnapshot {
            luid: 2,
            alias: "ProtonVPN".into(),
            description: "WireGuard Tunnel".into(),
            if_type: IF_TYPE_TUNNEL,
            oper_up: true,
            is_hardware: false,
            is_filter: false,
            connector_present: false,
            has_mac: false,
            transmit_link_speed: 0,
            in_octets: 9_800_000,
            out_octets: 1_900_000,
        };
        let loopback = NetRowSnapshot {
            luid: 3,
            alias: "Loopback".into(),
            description: "Software Loopback".into(),
            if_type: IF_TYPE_SOFTWARE_LOOPBACK,
            oper_up: true,
            is_hardware: false,
            is_filter: false,
            connector_present: false,
            has_mac: false,
            transmit_link_speed: 0,
            in_octets: 500_000,
            out_octets: 500_000,
        };

        // Tick 0 primes baseline (0 rate, no phantom spike).
        let (d0, u0, _) = aggregate_net_deltas(&[wifi.clone(), vpn.clone(), loopback.clone()], &mut prev, 1.0);
        assert_eq!((d0, u0), (0.0, 0.0));

        // Tick 1: both Wi-Fi (+10 MB) and ProtonVPN (+9.8 MB) advance -> MUST NOT double-count!
        let mut wifi2 = wifi.clone();
        wifi2.in_octets += 10_000_000;
        wifi2.out_octets += 1_000_000;
        let mut vpn2 = vpn.clone();
        vpn2.in_octets += 9_800_000;
        vpn2.out_octets += 950_000;
        let (d1, u1, name1) = aggregate_net_deltas(&[wifi2.clone(), vpn2.clone(), loopback], &mut prev, 1.0);
        assert!((d1 - 10_000_000.0).abs() < 1.0, "expected 10 MB/s (no VPN double-count), got {d1}");
        assert!((u1 - 1_000_000.0).abs() < 1.0, "expected 1 MB/s (no VPN double-count), got {u1}");
        assert_eq!(name1.as_deref(), Some("Wi-Fi"));

        // Counter reset (cur < prev) produces 0 instead of u64 underflow wrap.
        let mut wifi_reset = wifi2.clone();
        wifi_reset.in_octets = 100;
        let (d2, _, _) = aggregate_net_deltas(&[wifi_reset], &mut prev, 1.0);
        assert_eq!(d2, 0.0);

        // Virtual-only fallback: when zero physical NICs are up, reports VPN tunnel traffic.
        let mut vpn_only_prev = HashMap::new();
        let _ = aggregate_net_deltas(std::slice::from_ref(&vpn), &mut vpn_only_prev, 1.0);
        let (dv, uv, nv) = aggregate_net_deltas(&[vpn2.clone()], &mut vpn_only_prev, 1.0);
        assert!((dv - 9_800_000.0).abs() < 1.0);
        assert!((uv - 950_000.0).abs() < 1.0);
        assert_eq!(nv.as_deref(), Some("ProtonVPN"));

        // USB-Tethering (IF_TYPE_ETHERNET_CSMACD, is_hardware=false) counts as physical and is
        // NOT double-counted alongside ProtonVPN!
        let usb_tether = NetRowSnapshot {
            luid: 4,
            alias: "Ethernet 3".into(),
            description: "Remote NDIS based Internet Sharing Device".into(),
            if_type: 6,
            oper_up: true,
            is_hardware: false,
            is_filter: false,
            connector_present: true,
            has_mac: true,
            transmit_link_speed: 425_000_000,
            in_octets: 1_000_000,
            out_octets: 200_000,
        };
        let mut usb_prev = HashMap::new();
        let _ = aggregate_net_deltas(&[usb_tether.clone(), vpn.clone()], &mut usb_prev, 1.0);
        let mut usb2 = usb_tether;
        usb2.in_octets += 4_000_000;
        usb2.out_octets += 500_000;
        let (du, uu, nu) = aggregate_net_deltas(&[usb2, vpn2], &mut usb_prev, 1.0);
        assert!((du - 4_000_000.0).abs() < 1.0);
        assert!((uu - 500_000.0).abs() < 1.0);
        assert_eq!(nu.as_deref(), Some("Ethernet 3"));
    }

    #[test]
    fn rapl_recovery_state_backs_off_exponentially_and_resets_on_wake() {
        let t0 = Instant::now();
        let mut st = RaplRecoveryState::new();
        assert!(st.should_probe(t0));
        st.record_miss(t0);
        assert!(st.is_backing_off());
        assert!(!st.should_probe(t0 + Duration::from_secs(4)));
        assert!(st.should_probe(t0 + Duration::from_secs(5)));

        st.record_miss(t0 + Duration::from_secs(5));
        assert!(!st.should_probe(t0 + Duration::from_secs(19)));
        assert!(st.should_probe(t0 + Duration::from_secs(20)));

        // Wake from sleep clears backoff immediately.
        st.reset_for_wake();
        assert!(!st.is_backing_off());
        assert!(st.should_probe(t0 + Duration::from_secs(6)));
    }

    #[test]
    fn parse_pdh_gpu_engine_per_pid_picks_dominant_engine() {
        let items = vec![
            ("pid_1234_luid_0x0_phys_0_eng_0_engtype_3D".into(), 2.4),
            ("pid_1234_luid_0x0_phys_0_eng_1_engtype_VideoDecode".into(), 6.8),
            ("pid_5678_luid_0x0_phys_0_eng_0_engtype_Copy".into(), 1.2),
            ("pid_0_luid_0x0_phys_0_eng_0_engtype_3D".into(), 9.0),
        ];
        let map = parse_pdh_gpu_engine_per_pid(&items);
        assert!(!map.contains_key(&0));
        let (p1, e1) = map.get(&1234).copied().unwrap();
        assert!((p1 - 9.2).abs() < 0.01);
        assert_eq!(e1, "Video Decode");
        let (p2, e2) = map.get(&5678).copied().unwrap();
        assert!((p2 - 1.2).abs() < 0.01);
        assert_eq!(e2, "Copy");
    }
}
