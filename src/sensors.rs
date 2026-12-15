// Native Windows Hardware Sensors + System Add-on (Ports, OAuth-Safe Web UI Discovery, RAM, Network).
// Zero PowerShell subprocesses, zero nvidia-smi loops, zero unsolicited background port probes.

use crate::power::{BatteryInfo, CpuSource, GpuSource, RawSensorSample, TopProcSample};
use crate::procs::ProcTable;
use nvml_wrapper::Nvml;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, Networks, System};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, INVALID_HANDLE_VALUE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_PID_LISTENER,
};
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
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Ticks (~1.8 s each) between passive port refreshes while the System tab is open.
const PORT_SCAN_OPEN_TICKS: u64 = 4;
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
const HIDDEN_SYSTEM_PORTS: &[u16] = &[
    135, 139, 445, 3389, 5040, 7680, 49664, 49665, 49666, 49667, 49668, 49669,
];

/// Core Windows system processes hidden from the user-facing "Used ports" list.
const HIDDEN_SYSTEM_PROCS: &[&str] = &[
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
/// Collapsed full process-table sampling cadence (~10 ticks * 4.0 s = ~40 s; instant on >40 W jump).
const COLLAPSED_PROC_TICKS: u64 = 10;
/// Power jump threshold (W) that triggers immediate process sampling while collapsed for spike attribution.
const POWER_JUMP_PROC_W: f64 = 40.0;
/// Maximum PDH wildcard array buffer size (16 MiB safety cap).
const MAX_PDH_ARRAY_BYTES: usize = 16 * 1024 * 1024;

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
    /// True ONLY while expanded and viewing the System tab. Never true while collapsed.
    pub ports_wanted: bool,
    /// Opt-in automatic safe HTTP probing while System tab is open (default false).
    pub auto_probe_web_uis: bool,
    /// One-shot manual trigger from the System tab "Scan Web UIs" button.
    pub scan_web_requested: bool,
    /// Whether the flyout is currently expanded.
    pub expanded: bool,
    /// Whether the collapsed strip displays CPU/RAM/network columns.
    pub strip_shows_sys: bool,
    /// Whether the user selected Estimated mode (`settings.mode == "estimated"`).
    pub mode_estimated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RamGroup {
    pub n: String,
    pub title: String,
    pub count: usize,
    pub mem: u64,
    pub cpu: f64,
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
    pub down: f64,
    pub up: f64,
    /// Name of the network interface with the most traffic right now.
    #[serde(default)]
    pub net_if: String,
    #[serde(default, with = "arc_vec")]
    pub top: Arc<Vec<RamGroup>>,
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
    sys: System,
    num_cores: f64,
    /// Processes come from one system call instead of sysinfo (see procs.rs).
    procs: ProcTable,
    networks: Networks,
    nvml: Option<Nvml>,
    nvml_device_count: Option<u32>,
    cached_gpu_util: Option<f64>,
    last_nvml_retry: Instant,
    pdh_query: isize,
    /// Wildcard `\Energy Meter(*)\Power` used during initial discovery (replaced by exact scalar
    /// counters once active RAPL PKG/Core instances are found, avoiding per-tick wildcard overhead).
    energy_meter_counter: Option<isize>,
    /// Direct scalar `\Energy Meter(<instance>)\Power` counters locked in after RAPL discovery.
    rapl_exact_counters: Vec<isize>,
    rapl_exact_source: CpuSource,
    /// Fallback `\Power Meter(_Total)\Power` for ACPI 4.0 power meters (pruned once RAPL succeeds
    /// or after initial probe ticks yield no meter).
    power_meter_counter: Option<isize>,
    /// `\Processor Information(_Total)\% Processor Utility`.
    util_counter: Option<isize>,
    /// Non-NVIDIA universal GPU utilization `\GPU Engine(*)\Utilization Percentage` (opened only when NVML absent).
    gpu_engine_counter: Option<isize>,
    pdh_probe_ticks: u8,
    /// Reusable 8-byte aligned buffer for `PdhGetFormattedCounterArrayW`.
    pdh_array_buf: Vec<u64>,
    /// Reusable maps to eliminate per-tick heap churn.
    cpu_by_name: HashMap<String, f64>,
    mem_by_name: HashMap<String, (usize, u64)>,
    pid_to_meta: HashMap<u32, (String, u64)>,
    cached_top_procs: Vec<TopProcSample>,
    cached_fg_hwnd: isize,
    cached_fg_name: Option<String>,
    last_hw_w: f64,
    /// Cached battery device interface paths (unused/empty on desktops).
    battery_paths: Vec<Vec<u16>>,
    last_net_time: Instant,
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
}

impl HardwareSampler {
    pub fn new(wake_cb: Option<WakeCallback>, probing_allowed: Arc<AtomicBool>) -> Self {
        // sysinfo only for core count, total memory, and fallback CPU utilization if PDH is absent.
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory_specifics(MemoryRefreshKind::new().with_ram());
        let num_cores = sys.cpus().len().max(1) as f64;
        let networks = Networks::new_with_refreshed_list();
        let nvml = Nvml::init().ok();
        let nvml_device_count = nvml
            .as_ref()
            .and_then(|n| n.device_count().ok())
            .filter(|&c| c > 0);

        let mut pdh_query: isize = 0;
        let mut energy_meter_counter: Option<isize> = None;
        let mut power_meter_counter: Option<isize> = None;
        let mut util_counter: Option<isize> = None;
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
            sys,
            num_cores,
            procs: ProcTable::new(),
            networks,
            nvml,
            nvml_device_count,
            cached_gpu_util: None,
            last_nvml_retry: Instant::now(),
            pdh_query,
            energy_meter_counter,
            rapl_exact_counters: Vec::new(),
            rapl_exact_source: CpuSource::Estimated,
            power_meter_counter,
            util_counter,
            gpu_engine_counter,
            pdh_probe_ticks: 0,
            pdh_array_buf: Vec::new(),
            cpu_by_name: HashMap::with_capacity(64),
            mem_by_name: HashMap::with_capacity(128),
            pid_to_meta: HashMap::with_capacity(512),
            cached_top_procs: Vec::new(),
            cached_fg_hwnd: 0,
            cached_fg_name: None,
            last_hw_w: 0.0,
            battery_paths: Vec::new(),
            last_net_time: Instant::now(),
            tick_count: 0,
            ports_were_wanted: false,
            port_first_seen: HashMap::new(),
            http_cache,
            probe_results_gen,
            last_seen_probe_gen: 0,
            probing_allowed,
            probe_pool,
            last_sys_view: SysMonView::default(),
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

    /// One measurement. Port enumeration runs ONLY while expanded and viewing the System tab
    /// (zero port scans while collapsed); active HTTP probing runs ONLY on explicit manual
    /// trigger or opt-in `auto_probe_web_uis` while the System tab is open.
    pub fn sample(&mut self, sys_addon: bool, port_opts: PortScanOpts) -> RawSensorSample {
        // Keep ProbePool worker gate synchronized with current visibility.
        let allow_probe =
            port_opts.expanded && (port_opts.ports_wanted || port_opts.scan_web_requested);
        self.probing_allowed.store(allow_probe, Ordering::Release);

        // 1. Query PDH (multi-socket EMI RAPL, Power Meter fallback, Processor Utility %)
        let mut cpu_w: Option<f64> = None;
        let mut cpu_source = CpuSource::Estimated;
        let mut pdh_util: Option<f64> = None;
        let mut pdh_collected = false;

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
                        }
                    } else if let Some(c_energy) = self.energy_meter_counter {
                        // Discovery path: wildcard `\Energy Meter(*)\Power` (sums RAPL_Package*_PKG,
                        // falls back to *_PP0 / *_CORE, explicitly ignores _Total).
                        let items = read_pdh_double_array(c_energy, &mut self.pdh_array_buf);
                        if let Some((w, src, matched_names)) =
                            select_rapl_cpu_power_with_names(&items)
                        {
                            cpu_w = Some(w);
                            cpu_source = src;
                            // Prune unused ACPI Power Meter immediately once EMI RAPL succeeds.
                            if let Some(c_pm) = self.power_meter_counter.take() {
                                let _ = PdhRemoveCounter(c_pm);
                            }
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
                                if self.gpu_engine_counter.is_none() {
                                    self.pdh_array_buf = Vec::new();
                                }
                            } else {
                                for h in exact {
                                    let _ = PdhRemoveCounter(h);
                                }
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

                    // After 2 probe ticks, remove any unresponsive energy/power-meter counters so
                    // PDH never keeps polling absent ACPI/EMI providers every tick.
                    if self.pdh_probe_ticks < 3 {
                        self.pdh_probe_ticks += 1;
                        if self.pdh_probe_ticks >= 2 {
                            if cpu_source == CpuSource::PowerMeter {
                                if let Some(c_e) = self.energy_meter_counter.take() {
                                    let _ = PdhRemoveCounter(c_e);
                                }
                            } else if cpu_w.is_none() && self.rapl_exact_counters.is_empty() {
                                if let Some(c_e) = self.energy_meter_counter.take() {
                                    let _ = PdhRemoveCounter(c_e);
                                }
                                if let Some(c_pm) = self.power_meter_counter.take() {
                                    let _ = PdhRemoveCounter(c_pm);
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
                }
            }
        }

        // Only refresh sysinfo CPU usage when PDH `% Processor Utility` failed.
        let util = match pdh_util {
            Some(u) => u.clamp(0.0, 100.0),
            None => {
                self.sys.refresh_cpu_usage();
                (self.sys.global_cpu_usage() as f64).clamp(0.0, 100.0)
            }
        };

        // Only refresh memory when System add-on needs it (every tick expanded, every 2nd collapsed).
        let need_mem = sys_addon && (port_opts.expanded || port_opts.strip_shows_sys);
        if need_mem && (port_opts.expanded || self.tick_count.is_multiple_of(2)) {
            self.sys
                .refresh_memory_specifics(MemoryRefreshKind::new().with_ram());
        }

        // 2. Query GPU: Multi-GPU NVIDIA NVML (with 60 s recovery) -> fallback PDH GPU Engine
        if self.nvml.is_none() && self.last_nvml_retry.elapsed() >= NVML_RETRY_INTERVAL {
            self.last_nvml_retry = Instant::now();
            self.nvml = Nvml::init().ok();
            self.nvml_device_count = self
                .nvml
                .as_ref()
                .and_then(|n| n.device_count().ok())
                .filter(|&c| c > 0);
        }

        let mut gpu_w: Option<f64> = None;
        let mut gpu_util: Option<f64> = None;
        let mut gpu_temp: Option<f64> = None;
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
                // Collapsed measured mode only needs board power on calm ticks (skip unused
                // temperature & per-tick utilization IOCTLs until expanded or periodic refresh).
                let want_power = !port_opts.mode_estimated;
                let want_util = port_opts.expanded
                    || port_opts.mode_estimated
                    || self.tick_count == 0
                    || self.tick_count.is_multiple_of(COLLAPSED_PROC_TICKS);
                let want_temp = port_opts.expanded;

                let mut sum_w = 0.0;
                let mut any_w = false;
                let mut max_util: Option<f64> = None;
                let mut max_temp: Option<f64> = None;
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
                    }
                }

                if any_ok {
                    nvml_alive = true;
                    if max_util.is_some() {
                        self.cached_gpu_util = max_util;
                    }
                    gpu_util = max_util.or(self.cached_gpu_util);
                    gpu_temp = max_temp;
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
            self.cached_gpu_util = None;
            self.last_nvml_retry = Instant::now();
        }

        // Non-NVIDIA fallback: ONLY query PDH `\GPU Engine(*)\Utilization Percentage` when NVML
        // is NOT alive. This guarantees an integrated APU on a desktop with CPU RAPL PKG +
        // discrete NVIDIA GPU is never double-counted (and saves PDH overhead on NVIDIA rigs).
        if !nvml_alive {
            self.ensure_gpu_engine_counter();
            if pdh_collected {
                if let Some(c_gpu) = self.gpu_engine_counter {
                    let items = unsafe { read_pdh_double_array(c_gpu, &mut self.pdh_array_buf) };
                    if let Some(u) = aggregate_pdh_gpu_engine(&items) {
                        gpu_util = Some((u * 10.0).round() / 10.0);
                        gpu_source = GpuSource::PdhEstimated;
                    }
                }
            }
        }

        // 3. Laptop / UPS Battery Sensor (zero overhead on desktops via BatteryFlag & 128)
        let battery = self.poll_battery();

        // 4. Process attribution & collapsed-mode gating
        // Estimate instantaneous hardware wattage (with util fallback on non-RAPL/non-NVML PCs)
        // so sudden >40 W jumps while collapsed immediately trigger full process attribution.
        let approx_hw_w = cpu_w.unwrap_or(util * 1.2)
            + gpu_w.unwrap_or(gpu_util.unwrap_or(0.0) * 2.0);
        let power_jump =
            self.tick_count > 0 && (approx_hw_w - self.last_hw_w).abs() > POWER_JUMP_PROC_W;
        self.last_hw_w = approx_hw_w;

        let system_tab_open = port_opts.expanded && port_opts.ports_wanted;
        let run_full_procs = port_opts.expanded
            || self.tick_count == 0
            || self.tick_count.is_multiple_of(COLLAPSED_PROC_TICKS)
            || power_jump
            || (port_opts.expanded && port_opts.scan_web_requested);

        let top_vec = if run_full_procs {
            self.cpu_by_name.clear();
            self.pid_to_meta.clear();
            if system_tab_open {
                self.mem_by_name.clear();
            }

            for proc_info in self.procs.sample() {
                if proc_info.name.is_empty() {
                    continue; // idle process
                }
                let raw_name = proc_info.name;
                let clean_name = strip_exe_suffix(&raw_name).to_string();
                self.pid_to_meta
                    .insert(proc_info.pid, (clean_name.clone(), proc_info.create_time));

                if is_skip_proc(&clean_name) {
                    continue;
                }
                let c = proc_info.cpu / self.num_cores;
                if c > 0.05 {
                    *self.cpu_by_name.entry(clean_name.clone()).or_insert(0.0) += c;
                }
                if system_tab_open && proc_info.mem > 0 {
                    let entry = self.mem_by_name.entry(clean_name).or_insert((0, 0));
                    entry.0 += 1;
                    entry.1 += proc_info.mem;
                }
            }

            let mut top: Vec<TopProcSample> = self
                .cpu_by_name
                .iter()
                .filter(|(_, &v)| v > 0.2)
                .map(|(k, &v)| TopProcSample {
                    n: k.clone(),
                    c: (v * 10.0).round() / 10.0,
                })
                .collect();
            top.sort_by(|a, b| b.c.partial_cmp(&a.c).unwrap_or(std::cmp::Ordering::Equal));
            top.truncate(4);
            self.cached_top_procs = top.clone();
            top
        } else {
            self.cached_top_procs.clone()
        };

        // 5. Foreground window process (only needed while expanded or during a sudden power jump)
        let fg = if port_opts.expanded || power_jump {
            self.lookup_foreground_process()
        } else {
            None
        };

        // 6. System Add-on (RAM, Network, OAuth-Safe Listening TCP Ports & Web UIs)
        if sys_addon {
            let now = Instant::now();
            let dt = now
                .duration_since(self.last_net_time)
                .as_secs_f64()
                .max(0.2);
            self.last_net_time = now;
            self.networks.refresh();

            let mut best_down = 0.0;
            let mut best_up = 0.0;
            let mut best_if = None;
            for (if_name, net_data) in &self.networks {
                let d = (net_data.received() as f64) / dt;
                let u = (net_data.transmitted() as f64) / dt;
                if d + u > best_down + best_up {
                    best_down = d;
                    best_up = u;
                    best_if = Some(if_name);
                }
            }
            // Keep the last name while idle, so the label does not flicker.
            if let Some(name) = best_if {
                if self.last_sys_view.net_if != *name {
                    self.last_sys_view.net_if = name.clone();
                }
            }

            self.last_sys_view.cpu = util;
            if need_mem {
                let total_mem = self.sys.total_memory().max(1) as f64;
                let used_mem = self.sys.used_memory() as f64;
                self.last_sys_view.ram = ((used_mem / total_mem) * 100.0).clamp(0.0, 100.0);
            }
            self.last_sys_view.down = best_down;
            self.last_sys_view.up = best_up;

            // Rebuild `sys_view.top` RAM groups ONLY while expanded & viewing the System tab.
            let opened_system_now = system_tab_open && !self.ports_were_wanted;
            if system_tab_open && (opened_system_now || self.tick_count.is_multiple_of(2)) {
                let mut ram_groups: Vec<RamGroup> = self
                    .mem_by_name
                    .iter()
                    .map(|(n, &(count, mem))| {
                        let c = self.cpu_by_name.get(n).copied().unwrap_or(0.0);
                        RamGroup {
                            title: friendly_process_title(n),
                            n: n.clone(),
                            count,
                            mem,
                            cpu: (c * 10.0).round() / 10.0,
                        }
                    })
                    .collect();
                ram_groups.sort_by_key(|g| std::cmp::Reverse(g.mem));
                ram_groups.truncate(8);
                self.last_sys_view.top = Arc::new(ram_groups);
            }

            // Stage 1 & Stage 2 port discovery: NEVER runs while collapsed!
            // Runs immediately when System tab opens, on explicit "Scan Web UIs", when worker
            // probe results arrive, or every ~7 s while the System tab stays open.
            let cur_gen = self.probe_results_gen.load(Ordering::Acquire);
            let new_probe_results = cur_gen != self.last_seen_probe_gen;
            if port_opts.expanded
                && (port_opts.ports_wanted || port_opts.scan_web_requested)
                && (opened_system_now
                    || port_opts.scan_web_requested
                    || new_probe_results
                    || self.tick_count.is_multiple_of(PORT_SCAN_OPEN_TICKS))
            {
                self.last_seen_probe_gen = cur_gen;
                self.refresh_ports_and_web(
                    port_opts.auto_probe_web_uis && port_opts.ports_wanted,
                    port_opts.scan_web_requested,
                );
            }
        }

        self.tick_count += 1;
        self.ports_were_wanted = system_tab_open;

        RawSensorSample {
            cpu_w,
            util,
            gpu_w,
            gpu_util,
            gpu_temp,
            rapl_available: cpu_source != CpuSource::Estimated && cpu_w.is_some(),
            nv_available: gpu_source == GpuSource::Nvml && gpu_w.is_some(),
            cpu_source,
            gpu_source,
            battery,
            active_monitor_count: None,
            top: top_vec,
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
}

impl Drop for HardwareSampler {
    fn drop(&mut self) {
        if self.pdh_query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.pdh_query);
            }
        }
    }
}

fn strip_exe_suffix(name: &str) -> &str {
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
fn query_process_image_basename(pid: u32) -> Option<String> {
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

fn is_rapl_pkg_instance(name: &str) -> bool {
    if name.eq_ignore_ascii_case("_total") {
        return false;
    }
    let bytes = name.as_bytes();
    bytes.len() >= "rapl_package_pkg".len()
        && bytes[..12].eq_ignore_ascii_case(b"rapl_package")
        && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"_pkg")
}

fn is_rapl_core_instance(name: &str) -> bool {
    if name.eq_ignore_ascii_case("_total") || is_rapl_pkg_instance(name) {
        return false;
    }
    let bytes = name.as_bytes();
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

/// Multi-socket EMI RAPL selector over `\Energy Meter(*)\Power` instances (mW).
/// Returns `(watts, CpuSource, matched_instance_names)` so callers can lock onto exact scalar
/// counters after discovery.
fn select_rapl_cpu_power_with_names(
    items: &[(String, f64)],
) -> Option<(f64, CpuSource, Vec<String>)> {
    let mut pkg_sum_mw = 0.0;
    let mut pkg_names = Vec::new();
    let mut core_sum_mw = 0.0;
    let mut core_names = Vec::new();

    for (name, mw) in items {
        if name.eq_ignore_ascii_case("_total")
            || !mw.is_finite()
            || *mw <= 0.1
            || *mw >= 1_000_000.0
        {
            continue;
        }
        if is_rapl_pkg_instance(name) {
            pkg_sum_mw += *mw;
            pkg_names.push(name.clone());
        } else if is_rapl_core_instance(name) {
            core_sum_mw += *mw;
            core_names.push(name.clone());
        }
    }

    if !pkg_names.is_empty() && pkg_sum_mw > 0.1 {
        let w = (pkg_sum_mw / 1000.0 * 100.0).round() / 100.0;
        return Some((w, CpuSource::RaplPackage, pkg_names));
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
    select_rapl_cpu_power_with_names(items).map(|(w, src, _)| (w, src))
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

fn prefer_listener_addr(candidate: IpAddr, current: IpAddr) -> bool {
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

fn format_listener_addr(addr: IpAddr) -> String {
    match addr {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{}]", v6),
    }
}

fn format_listener_url(addr: IpAddr, port: u16) -> String {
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

fn friendly_process_title(name: &str) -> String {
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

fn get_listening_tcp_ports() -> Vec<(IpAddr, u16, u32)> {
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
        let mut sampler = HardwareSampler::new(None, Arc::new(AtomicBool::new(false)));
        // Even if caller mistakenly passes ports_wanted=true while expanded=false,
        // collapsed mode MUST keep all_ports, web, and top empty (zero port scans).
        let raw = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                auto_probe_web_uis: true,
                scan_web_requested: true,
                expanded: false,
                strip_shows_sys: false,
                mode_estimated: false,
            },
        );
        assert!(raw.util.is_finite() && (0.0..=100.0).contains(&raw.util));
        assert!(sampler.last_sys_view.all_ports.is_empty());
        assert!(sampler.last_sys_view.web.is_empty());
        assert!(sampler.last_sys_view.top.is_empty());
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
                auto_probe_web_uis: false,
                scan_web_requested: false,
                expanded: true,
                strip_shows_sys: false,
                mode_estimated: false,
            },
        );
        let _ = sampler.sample(
            true,
            PortScanOpts {
                ports_wanted: true,
                auto_probe_web_uis: true,
                scan_web_requested: false,
                expanded: true,
                strip_shows_sys: false,
                mode_estimated: false,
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
}
