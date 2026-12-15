// Native Windows Hardware Sensors + System Add-on (Ports, OAuth-Safe Web UI Discovery, RAM, Network).
// Zero PowerShell subprocesses, zero nvidia-smi loops, zero unsolicited background port probes.

use crate::power::{RawSensorSample, TopProcSample};
use crate::procs::ProcTable;
use nvml_wrapper::Nvml;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, Networks, System};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HWND};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, MIB_TCP_STATE_LISTEN, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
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
    22, 135, 139, 445, 1433, 1455, 3306, 3389, 5040, 5432, 5672, 6379, 7680, 8085, 8400, 8976,
    9005, 9092, 11211, 27017, 53682,
];

/// Core Windows system ports hidden from the user-facing "Used ports" list.
const HIDDEN_SYSTEM_PORTS: &[u16] = &[
    135, 139, 445, 3389, 5040, 7680, 49664, 49665, 49666, 49667, 49668, 49669,
];

/// Core Windows system processes hidden from the user-facing "Used ports" list.
const HIDDEN_SYSTEM_PROCS: &[&str] = &[
    "svchost", "lsass", "wininit", "services", "spoolsv", "system",
];

/// Unique socket identity: `(pid, process_create_time, local_port)` so recycled PIDs never inherit cache entries.
type PortKey = (u32, u64, u16);

#[derive(Debug, Clone, Copy, Default)]
pub struct PortScanOpts {
    /// True ONLY while expanded and viewing the System tab. Never true while collapsed.
    pub ports_wanted: bool,
    /// Opt-in automatic safe HTTP probing while System tab is open (default false).
    pub auto_probe_web_uis: bool,
    /// One-shot manual trigger from the System tab "Scan Web UIs" button.
    pub scan_web_requested: bool,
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
    pub top: Vec<RamGroup>,
    pub web: Vec<WebServiceInfo>,
    pub all_ports: Vec<ListeningPortEntry>,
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

/// Lazily started bounded worker pool (at most `MAX_PROBE_WORKERS` threads).
/// Spawns zero threads while probing is never triggered.
struct ProbePool {
    tx: Option<mpsc::Sender<ProbeJob>>,
    cache: Arc<Mutex<HashMap<PortKey, CachedHttpProbe>>>,
    results_gen: Arc<AtomicU64>,
    wake: Option<Arc<Condvar>>,
}

impl ProbePool {
    fn new(
        cache: Arc<Mutex<HashMap<PortKey, CachedHttpProbe>>>,
        results_gen: Arc<AtomicU64>,
        wake: Option<Arc<Condvar>>,
    ) -> Self {
        Self {
            tx: None,
            cache,
            results_gen,
            wake,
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
                let wake_clone = self.wake.clone();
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
                        gen_clone.fetch_add(1, Ordering::Relaxed);
                        if let Some(ref w) = wake_clone {
                            w.notify_one();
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
        if let Some(tx) = self.ensure_started() {
            tx.send(job).is_ok()
        } else {
            false
        }
    }
}

pub struct HardwareSampler {
    sys: System,
    /// Processes come from one system call instead of sysinfo (see procs.rs).
    procs: ProcTable,
    networks: Networks,
    nvml: Option<Nvml>,
    pdh_query: isize,
    rapl_counter: Option<isize>,
    util_counter: Option<isize>,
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
    probe_pool: ProbePool,
    pub last_sys_view: SysMonView,
}

impl HardwareSampler {
    pub fn new(wake: Option<Arc<Condvar>>) -> Self {
        // sysinfo only for CPU load, core count and total memory; processes come from ProcTable.
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory_specifics(MemoryRefreshKind::new().with_ram());
        let networks = Networks::new_with_refreshed_list();
        let nvml = Nvml::init().ok();

        let mut pdh_query: isize = 0;
        let mut rapl_counter: Option<isize> = None;
        let mut util_counter: Option<isize> = None;

        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut pdh_query) == 0 {
                let mut c_rapl: isize = 0;
                if PdhAddEnglishCounterW(
                    pdh_query,
                    w!("\\Energy Meter(rapl_package0_pkg)\\Power"),
                    0,
                    &mut c_rapl,
                ) == 0
                {
                    rapl_counter = Some(c_rapl);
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
                if rapl_counter.is_some() || util_counter.is_some() {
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
            wake,
        );

        Self {
            sys,
            procs: ProcTable::new(),
            networks,
            nvml,
            pdh_query,
            rapl_counter,
            util_counter,
            last_net_time: Instant::now(),
            tick_count: 0,
            ports_were_wanted: false,
            port_first_seen: HashMap::new(),
            http_cache,
            probe_results_gen,
            last_seen_probe_gen: 0,
            probe_pool,
            last_sys_view: SysMonView::default(),
        }
    }

    /// One measurement. Port enumeration runs ONLY while the System tab is open (never collapsed);
    /// active HTTP probing runs ONLY on explicit manual trigger or opt-in `auto_probe_web_uis`.
    pub fn sample(&mut self, sys_addon: bool, port_opts: PortScanOpts) -> RawSensorSample {
        // 1. CPU load and memory; the processes follow in step 4
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory_specifics(MemoryRefreshKind::new().with_ram());

        // 2. Query PDH (RAPL Power in mW -> W, and Processor Utility %)
        let mut cpu_w: Option<f64> = None;
        let mut pdh_util: Option<f64> = None;

        if self.pdh_query != 0 {
            unsafe {
                if PdhCollectQueryData(self.pdh_query) == 0 {
                    if let Some(c_rapl) = self.rapl_counter {
                        let mut val = PDH_FMT_COUNTERVALUE::default();
                        if PdhGetFormattedCounterValue(c_rapl, PDH_FMT_DOUBLE, None, &mut val) == 0
                        {
                            let mw = val.Anonymous.doubleValue;
                            if mw > 0.1 && mw < 500_000.0 {
                                cpu_w = Some((mw / 1000.0 * 100.0).round() / 100.0);
                            }
                        }
                    }
                    if let Some(c_util) = self.util_counter {
                        let mut val = PDH_FMT_COUNTERVALUE::default();
                        if PdhGetFormattedCounterValue(c_util, PDH_FMT_DOUBLE, None, &mut val) == 0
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

        let sys_cpu_util = self.sys.global_cpu_usage() as f64;
        let util = pdh_util.unwrap_or(sys_cpu_util).clamp(0.0, 100.0);

        // 3. Query GPU via NVML
        let mut gpu_w: Option<f64> = None;
        let mut gpu_util: Option<f64> = None;
        let mut gpu_temp: Option<f64> = None;
        let nv_available = self.nvml.is_some();

        if let Some(ref nvml) = self.nvml {
            if let Ok(dev) = nvml.device_by_index(0) {
                if let Ok(mw) = dev.power_usage() {
                    gpu_w = Some((mw as f64) / 1000.0);
                }
                if let Ok(rates) = dev.utilization_rates() {
                    gpu_util = Some(rates.gpu as f64);
                }
                if let Ok(temp) =
                    dev.temperature(nvml_wrapper::enum_wrappers::device::TemperatureSensor::Gpu)
                {
                    gpu_temp = Some(temp as f64);
                }
            }
        }

        // 4. Aggregate processes by name for CPU & RAM
        let num_cores = self.sys.cpus().len().max(1) as f64;
        let skip_names: HashSet<&str> = [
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
        ]
        .into_iter()
        .collect();

        let mut cpu_by_name: HashMap<String, f64> = HashMap::new();
        let mut mem_by_name: HashMap<String, (usize, u64)> = HashMap::new();
        let mut pid_to_meta: HashMap<u32, (String, u64)> = HashMap::new();

        for proc_info in self.procs.sample() {
            if proc_info.name.is_empty() {
                continue; // the idle process
            }
            let raw_name = proc_info.name;
            let clean_name = raw_name
                .strip_suffix(".exe")
                .or_else(|| raw_name.strip_suffix(".EXE"))
                .unwrap_or(&raw_name)
                .to_string();
            pid_to_meta.insert(proc_info.pid, (clean_name.clone(), proc_info.create_time));

            if skip_names.contains(clean_name.as_str()) {
                continue;
            }
            let c = proc_info.cpu / num_cores;
            if c > 0.05 {
                *cpu_by_name.entry(clean_name.clone()).or_insert(0.0) += c;
            }
            let m = proc_info.mem;
            if m > 0 {
                let entry = mem_by_name.entry(clean_name).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += m;
            }
        }

        let mut top_vec: Vec<TopProcSample> = cpu_by_name
            .iter()
            .filter(|(_, &v)| v > 0.2)
            .map(|(k, &v)| TopProcSample {
                n: k.clone(),
                c: (v * 10.0).round() / 10.0,
            })
            .collect();
        top_vec.sort_by(|a, b| b.c.partial_cmp(&a.c).unwrap_or(std::cmp::Ordering::Equal));
        top_vec.truncate(4);

        // 5. Foreground window process
        let fg = unsafe {
            let hwnd: HWND = GetForegroundWindow();
            if hwnd.0.is_null() {
                None
            } else {
                let mut fpid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut fpid));
                if fpid != 0 {
                    pid_to_meta.get(&fpid).map(|(name, _)| name.clone())
                } else {
                    None
                }
            }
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

            let total_mem = self.sys.total_memory().max(1) as f64;
            let used_mem = self.sys.used_memory() as f64;
            let ram_pct = ((used_mem / total_mem) * 100.0).clamp(0.0, 100.0);

            self.last_sys_view.cpu = util;
            self.last_sys_view.ram = ram_pct;
            self.last_sys_view.down = best_down;
            self.last_sys_view.up = best_up;

            // Every 2 ticks (~4s), update top RAM consumers
            if self.tick_count.is_multiple_of(2) {
                let mut ram_groups: Vec<RamGroup> = mem_by_name
                    .into_iter()
                    .map(|(n, (count, mem))| {
                        let c = cpu_by_name.get(&n).copied().unwrap_or(0.0);
                        RamGroup {
                            title: friendly_process_title(&n),
                            n,
                            count,
                            mem,
                            cpu: (c * 10.0).round() / 10.0,
                        }
                    })
                    .collect();
                ram_groups.sort_by_key(|g| std::cmp::Reverse(g.mem));
                ram_groups.truncate(8);
                self.last_sys_view.top = ram_groups;
            }

            // Stage 1 & Stage 2 port discovery: NEVER runs while collapsed!
            // Runs immediately when System tab opens, on explicit "Scan Web UIs", when worker
            // probe results arrive, or every ~7 s while the System tab stays open.
            let cur_gen = self.probe_results_gen.load(Ordering::Relaxed);
            let new_probe_results = cur_gen != self.last_seen_probe_gen;
            if port_opts.ports_wanted || port_opts.scan_web_requested {
                let opened_now = port_opts.ports_wanted && !self.ports_were_wanted;
                if opened_now
                    || port_opts.scan_web_requested
                    || new_probe_results
                    || self.tick_count.is_multiple_of(PORT_SCAN_OPEN_TICKS)
                {
                    self.last_seen_probe_gen = cur_gen;
                    self.refresh_ports_and_web(
                        &pid_to_meta,
                        port_opts.auto_probe_web_uis && port_opts.ports_wanted,
                        port_opts.scan_web_requested,
                    );
                }
            }
        }

        self.tick_count += 1;
        self.ports_were_wanted = port_opts.ports_wanted;

        RawSensorSample {
            cpu_w,
            util,
            gpu_w,
            gpu_util,
            gpu_temp,
            rapl_available: self.rapl_counter.is_some(),
            nv_available,
            top: top_vec,
            fg,
        }
    }

    fn refresh_ports_and_web(
        &mut self,
        pid_to_meta: &HashMap<u32, (String, u64)>,
        auto_probe: bool,
        manual_scan: bool,
    ) {
        // Stage 1: 100% passive IPv4 + IPv6 listener enumeration (zero network packets).
        let raw_listeners = get_listening_tcp_ports();
        let my_pid = std::process::id();
        let mut dedup: HashMap<PortKey, (IpAddr, String)> = HashMap::new();

        for (addr, port, pid) in raw_listeners {
            if pid <= 4 || pid == my_pid || HIDDEN_SYSTEM_PORTS.contains(&port) {
                continue;
            }
            let (pname, create_time) = pid_to_meta
                .get(&pid)
                .cloned()
                .unwrap_or_else(|| (format!("PID {}", pid), 0));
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
                    let (_pid, _ct, port) = key;
                    let dwell = self
                        .port_first_seen
                        .get(&key)
                        .map(|t| now.duration_since(*t))
                        .unwrap_or(Duration::ZERO);
                    if !should_probe_port(pname, port, dwell, manual_scan) {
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

        self.last_sys_view.web = web_list;
        self.last_sys_view.all_ports = all_ports;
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

/// Evaluates the Five-Layer Safety Shield (Layers 1–4; Layer 5 is enforced inside `probe_http_port`).
/// - Layers 1 (Process Denylist) and 3 (Port Guard) ALWAYS apply (even on manual scan).
/// - Layers 2 (Strict Web/Dev Allowlist) and 4 (15 s Dwell Gate) apply to automatic probes.
pub(crate) fn should_probe_port(
    proc_name: &str,
    port: u16,
    dwell: Duration,
    manual: bool,
) -> bool {
    if is_denylisted_process(proc_name) || is_blocked_probe_port(port) {
        return false;
    }
    if manual {
        return true;
    }
    is_allowlisted_web_process(proc_name) && dwell >= AUTO_PROBE_DWELL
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
        80 | 443 | 4000 | 5000 | 8000 | 8080 | 8081 | 8888 | 9000 => Some("Local Web Server"),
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

    // Step 1: HEAD /
    let mut head_stream = TcpStream::connect_timeout(&addr, PROBE_TIMEOUT).ok()?;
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
        for port in [22, 1433, 1455, 3306, 5432, 6379, 8085, 8400, 8976, 9005, 27017, 49152, 53682, 65000] {
            assert!(!should_probe_port("node", port, long_dwell, false), "port {port} auto");
            assert!(!should_probe_port("node", port, long_dwell, true), "port {port} manual");
        }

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
}
