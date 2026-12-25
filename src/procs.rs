//! All running processes with CPU time and working set from one system call
//! (`NtQuerySystemInformation(SystemProcessInformation)`, what Task Manager uses).
//!
//! sysinfo opens every process on its own for the same numbers. With ~450 processes that cost
//! about 900 thread wakeups a second at one sample per 1.8 s; this costs about 3.

use crate::i18n::t;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, STATUS_INFO_LENGTH_MISMATCH};
use windows::Win32::System::Threading::{
    GetPriorityClass, GetProcessTimes, OpenProcess, SetPriorityClass, TerminateProcess,
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};

// The offsets below are those of the 64-bit SYSTEM_PROCESS_INFORMATION.
const _: () = assert!(std::mem::size_of::<usize>() == 8, "procs.rs reads the 64-bit layout");
const OFF_CREATE_TIME: usize = 32;
const OFF_USER_TIME: usize = 40;
const OFF_KERNEL_TIME: usize = 48;
const OFF_NAME_LEN: usize = 56; // UNICODE_STRING.Length in bytes
const OFF_NAME_BUF: usize = 64; // UNICODE_STRING.Buffer
const OFF_PID: usize = 80;
const OFF_PARENT_PID: usize = 88; // InheritedFromUniqueProcessId
const OFF_WORKING_SET: usize = 144;
// Windows ReadTransferCount / WriteTransferCount report total process I/O transfer bytes
// (same counter family as Task Manager / Process Explorer, zero extra syscalls, Zero-Admin).
const OFF_READ_TRANSFER: usize = 232;
const OFF_WRITE_TRANSFER: usize = 240;
const MIN_ENTRY_SIZE: usize = 256;
const MAX_BUFFER_BYTES: usize = 64 * 1024 * 1024;
const STACK_NAME_UNITS: usize = 260;

pub struct ProcInfo {
    pub pid: u32,
    /// Parent process ID (`InheritedFromUniqueProcessId`); used by process-tree actions and tests.
    pub parent_pid: u32,
    /// Process creation timestamp (100 ns FILETIME ticks); disambiguates reused PIDs.
    pub create_time: u64,
    /// Image name as Windows reports it, e.g. "chrome.exe"; empty for the idle process.
    pub name: String,
    /// CPU since the last sample in percent of ONE core (like sysinfo's `cpu_usage`).
    pub cpu: f64,
    /// Working set in bytes (like sysinfo's `memory`).
    pub mem: u64,
    /// Process I/O read rate in bytes/sec since the previous sample.
    pub disk_read_bps: f64,
    /// Process I/O write rate in bytes/sec since the previous sample.
    pub disk_write_bps: f64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ProcPrev {
    cpu_time: u64,
    read_bytes: u64,
    write_bytes: u64,
}

pub struct ProcTable {
    /// 8-byte aligned buffer (also satisfies 2- and 4-byte alignment requirements).
    buf: Vec<u64>,
    /// `(pid, creation time) -> ProcPrev`. The creation time keeps a reused pid from
    /// inheriting the CPU or I/O counters of the process that had it before.
    last: HashMap<(u32, u64), ProcPrev>,
    /// Double-buffered scratch map swapped with `last` each tick (zero HashMap reallocation).
    next: HashMap<(u32, u64), ProcPrev>,
    /// Reused output buffer (eliminates per-tick Vec allocation).
    out: Vec<ProcInfo>,
    last_at: Instant,
}

impl ProcTable {
    pub fn new() -> Self {
        let mut t = ProcTable {
            buf: vec![0u64; 64 * 1024], // 512 KiB, 8-byte aligned
            last: HashMap::with_capacity(512),
            next: HashMap::with_capacity(512),
            out: Vec::with_capacity(512),
            last_at: Instant::now(),
        };
        let _ = t.sample(); // baseline, so the first real sample has CPU & I/O deltas
        t
    }

    pub fn sample(&mut self) -> &[ProcInfo] {
        self.out.clear();
        let Some(valid_len) = self.query() else {
            return &self.out;
        };
        let now = Instant::now();
        let dt_s = now.duration_since(self.last_at).as_secs_f64();
        let wall_100ns = dt_s * 1e7;
        self.last_at = now;

        let buf_bytes = self.buf.len().saturating_mul(std::mem::size_of::<u64>());
        let valid_len = valid_len.min(buf_bytes);
        let raw_bytes = unsafe {
            std::slice::from_raw_parts(self.buf.as_ptr() as *const u8, valid_len)
        };
        self.next.clear();
        parse_process_buffer_into(
            raw_bytes,
            &self.last,
            &mut self.next,
            &mut self.out,
            wall_100ns,
            dt_s,
        );
        // Only processes still alive stay in the table (double-buffered swap, zero alloc).
        std::mem::swap(&mut self.last, &mut self.next);
        &self.out
    }

    /// Fills `buf`, growing it only when Windows reports `STATUS_INFO_LENGTH_MISMATCH`.
    fn query(&mut self) -> Option<usize> {
        for _ in 0..6 {
            let mut need = 0u32;
            let buf_bytes = self.buf.len().saturating_mul(std::mem::size_of::<u64>());
            let buf_u32 = u32::try_from(buf_bytes).unwrap_or(u32::MAX);
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buf.as_mut_ptr().cast(),
                    buf_u32,
                    &mut need,
                )
            };
            if status.is_ok() {
                let valid = if need == 0 {
                    buf_bytes
                } else {
                    (need as usize).min(buf_bytes)
                };
                return Some(valid);
            }
            if status != STATUS_INFO_LENGTH_MISMATCH {
                return None;
            }
            // STATUS_INFO_LENGTH_MISMATCH: allocate what Windows asked for plus growth margin.
            let target_bytes = (need as usize)
                .max(buf_bytes)
                .saturating_add(128 * 1024)
                .min(MAX_BUFFER_BYTES);
            let target_words = target_bytes.div_ceil(std::mem::size_of::<u64>());
            if target_words <= self.buf.len() {
                return None;
            }
            self.buf.resize(target_words, 0);
        }
        None
    }
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let b = buf.get(off..off.checked_add(2)?)?;
    Some(u16::from_ne_bytes([b[0], b[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let b = buf.get(off..off.checked_add(4)?)?;
    Some(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let b = buf.get(off..off.checked_add(8)?)?;
    Some(u64::from_ne_bytes([
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
    ]))
}

fn decode_utf16_name(name_slice: &[u8]) -> String {
    let (chunks, _) = name_slice.as_chunks::<2>();
    if chunks.len() <= STACK_NAME_UNITS {
        let mut stack_buf = [0u16; STACK_NAME_UNITS];
        for (dst, &c) in stack_buf.iter_mut().zip(chunks.iter()) {
            *dst = u16::from_ne_bytes(c);
        }
        String::from_utf16_lossy(&stack_buf[..chunks.len()])
    } else {
        let units: Vec<u16> = chunks.iter().map(|&c| u16::from_ne_bytes(c)).collect();
        String::from_utf16_lossy(&units)
    }
}

fn parse_process_buffer_into(
    buf: &[u8],
    prev: &HashMap<(u32, u64), ProcPrev>,
    seen: &mut HashMap<(u32, u64), ProcPrev>,
    out: &mut Vec<ProcInfo>,
    wall_100ns: f64,
    dt_s: f64,
) {
    let valid_len = buf.len();
    if valid_len < MIN_ENTRY_SIZE {
        return;
    }

    let buf_start_addr = buf.as_ptr() as usize;
    let Some(buf_end_addr) = buf_start_addr.checked_add(valid_len) else {
        return;
    };

    let mut off = 0usize;
    while off.checked_add(MIN_ENTRY_SIZE).is_some_and(|end| end <= valid_len) {
        let Some(next) = read_u32_le(buf, off).map(|v| v as usize) else {
            break;
        };
        let name_byte_len = read_u16_le(buf, off + OFF_NAME_LEN).unwrap_or(0) as usize;
        let name_ptr_val = read_u64_le(buf, off + OFF_NAME_BUF).unwrap_or(0) as usize;
        let name = if name_ptr_val == 0 || name_byte_len < 2 {
            String::new()
        } else {
            let checked_bytes = (name_byte_len / 2) * 2;
            // Validate both buffer containment and alignment (2-byte UTF-16 code units).
            if name_ptr_val >= buf_start_addr
                && name_ptr_val <= buf_end_addr
                && checked_bytes <= buf_end_addr - name_ptr_val
                && (name_ptr_val - buf_start_addr).is_multiple_of(2)
            {
                let rel = name_ptr_val - buf_start_addr;
                if let Some(name_slice) = buf.get(rel..rel + checked_bytes) {
                    decode_utf16_name(name_slice)
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        };

        let pid = read_u64_le(buf, off + OFF_PID).unwrap_or(0) as u32;
        let parent_pid = read_u64_le(buf, off + OFF_PARENT_PID).unwrap_or(0) as u32;
        let create_time = read_u64_le(buf, off + OFF_CREATE_TIME).unwrap_or(0);
        let key = (pid, create_time);
        let user_t = read_u64_le(buf, off + OFF_USER_TIME).unwrap_or(0);
        let kernel_t = read_u64_le(buf, off + OFF_KERNEL_TIME).unwrap_or(0);
        let cpu_time = user_t.saturating_add(kernel_t);
        let read_bytes = read_u64_le(buf, off + OFF_READ_TRANSFER).unwrap_or(0);
        let write_bytes = read_u64_le(buf, off + OFF_WRITE_TRANSFER).unwrap_or(0);
        let (cpu, disk_read_bps, disk_write_bps) = match prev.get(&key) {
            Some(&before) => {
                let cpu_pct = if wall_100ns > 0.0 {
                    cpu_time.saturating_sub(before.cpu_time) as f64 / wall_100ns * 100.0
                } else {
                    0.0
                };
                let r_bps = if read_bytes >= before.read_bytes && dt_s > 0.05 {
                    (read_bytes - before.read_bytes) as f64 / dt_s
                } else {
                    0.0
                };
                let w_bps = if write_bytes >= before.write_bytes && dt_s > 0.05 {
                    (write_bytes - before.write_bytes) as f64 / dt_s
                } else {
                    0.0
                };
                (cpu_pct, r_bps, w_bps)
            }
            None => (0.0, 0.0, 0.0),
        };
        let mem = read_u64_le(buf, off + OFF_WORKING_SET).unwrap_or(0);
        seen.insert(
            key,
            ProcPrev {
                cpu_time,
                read_bytes,
                write_bytes,
            },
        );
        out.push(ProcInfo {
            pid,
            parent_pid,
            create_time,
            name,
            cpu,
            mem,
            disk_read_bps,
            disk_write_bps,
        });

        if next == 0 {
            break;
        }
        match off.checked_add(next) {
            Some(next_off)
                if next_off > off
                    && next_off
                        .checked_add(MIN_ENTRY_SIZE)
                        .is_some_and(|end| end <= valid_len) =>
            {
                off = next_off;
            }
            _ => break,
        }
    }
}

/// Snapshot of one running process exposed to the System tab process manager
/// (populated ONLY while the System tab is open; zero idle allocation while collapsed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent_pid: u32,
    pub create_time: u64,
    /// Stripped basename (e.g. `"chrome"`).
    pub name: String,
    /// Friendly display title (e.g. `"Google Chrome"`).
    pub title: String,
    /// Full executable path (lazily cached in `HardwareSampler` by `(pid, create_time)`).
    pub exe_path: Option<String>,
    /// CPU usage in % of total system CPU (`0.0..=100.0`).
    pub cpu: f64,
    /// Working set memory in bytes.
    pub mem: u64,
    /// Combined process I/O read + write rate in bytes/sec.
    pub disk_bps: f64,
    /// Combined down + up bytes/sec when Admin ETW is active, else `None`.
    pub net_bps: Option<f64>,
}

/// Safe Windows process priority classes (intentionally omits `REALTIME_PRIORITY_CLASS`,
/// which can starve system input and freeze Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcPriority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl ProcPriority {
    pub const ALL: [ProcPriority; 5] = [
        ProcPriority::Idle,
        ProcPriority::BelowNormal,
        ProcPriority::Normal,
        ProcPriority::AboveNormal,
        ProcPriority::High,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProcPriority::Idle => t("Niedrig", "Idle"),
            ProcPriority::BelowNormal => t("Unter normal", "Below normal"),
            ProcPriority::Normal => t("Normal", "Normal"),
            ProcPriority::AboveNormal => t("\u{00dc}ber normal", "Above normal"),
            ProcPriority::High => t("Hoch", "High"),
        }
    }

    fn to_win32_class(self) -> PROCESS_CREATION_FLAGS {
        match self {
            ProcPriority::Idle => IDLE_PRIORITY_CLASS,
            ProcPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            ProcPriority::Normal => NORMAL_PRIORITY_CLASS,
            ProcPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            ProcPriority::High => HIGH_PRIORITY_CLASS,
        }
    }

    fn from_win32_class(raw: u32) -> Option<Self> {
        if raw == IDLE_PRIORITY_CLASS.0 {
            Some(ProcPriority::Idle)
        } else if raw == BELOW_NORMAL_PRIORITY_CLASS.0 {
            Some(ProcPriority::BelowNormal)
        } else if raw == NORMAL_PRIORITY_CLASS.0 {
            Some(ProcPriority::Normal)
        } else if raw == ABOVE_NORMAL_PRIORITY_CLASS.0 {
            Some(ProcPriority::AboveNormal)
        } else if raw == HIGH_PRIORITY_CLASS.0 {
            Some(ProcPriority::High)
        } else {
            None
        }
    }
}

/// Critical Windows session/security basenames that must never be terminated or reprioritized.
const PROTECTED_PROCESS_NAMES: &[&str] = &[
    "csrss",
    "smss",
    "wininit",
    "lsass",
    "services",
    "winlogon",
    "dwm",
    "registry",
    "memory compression",
    "ntoskrnl",
];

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

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn format_win32_proc_error(err: &windows::core::Error) -> String {
    match err.code().0 as u32 {
        0x8007_0005 => t(
            "Zugriff verweigert (Admin-Modus erforderlich)",
            "Access denied (Admin Mode required)",
        )
        .to_string(),
        0x8007_0057 => t("Prozess bereits beendet", "Process already exited").to_string(),
        _ => format!(
            "{}: {}",
            t("Prozessaktion fehlgeschlagen", "Process action failed"),
            err.message()
        ),
    }
}

/// Hard safety guard blocking termination or priority changes on critical OS processes,
/// PID 0 (Idle), PID 4 (System), and Strom-Widget's own PID.
pub fn is_protected_process(pid: u32, name: &str) -> bool {
    if pid == 0 || pid == 4 || pid == std::process::id() {
        return true;
    }
    let trimmed = name.trim();
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
    let low = base.to_ascii_lowercase();
    let stripped = low.strip_suffix(".exe").unwrap_or(&low);
    PROTECTED_PROCESS_NAMES.contains(&stripped)
}

/// Safely terminates a single process with protected-PID checks and creation-time verification
/// (`GetProcessTimes`) to guarantee recycled PIDs are never killed by mistake.
pub fn terminate_process_safe(
    pid: u32,
    name: &str,
    expected_create_time: Option<u64>,
) -> Result<(), String> {
    if is_protected_process(pid, name) {
        return Err(t("Systemprozess gesch\u{00fc}tzt", "System process is protected").to_string());
    }
    let handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    }
    .map_err(|e| format_win32_proc_error(&e))?;
    let _guard = OwnedHandle(handle);

    if let Some(expected_ct) = expected_create_time.filter(|&v| v != 0) {
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
                .map_err(|e| format_win32_proc_error(&e))?;
        }
        if filetime_to_u64(creation) != expected_ct {
            return Err(t("Prozess bereits beendet", "Process already exited").to_string());
        }
    }

    unsafe { TerminateProcess(handle, 1) }.map_err(|e| format_win32_proc_error(&e))
}

/// Collects `root_pid` and all valid descendant PIDs from `(pid, parent_pid, create_time)` nodes
/// in post-order (deepest children first, `root_pid` last).
///
/// Safety guarantees:
/// - Iterative DFS with a `visited` guard handles arbitrary cycles (`A -> B -> A`, `A -> A`).
/// - Creation-time verification skips recycled-PID false children (`child_ct < parent_ct`
///   whenever both timestamps are non-zero).
pub fn collect_descendant_pids(root_pid: u32, nodes: &[(u32, u32, u64)]) -> Vec<u32> {
    collect_multi_root_descendant_pids(&[root_pid], nodes)
}

/// Collects deduplicated descendants across one or more `root_pids` in bottom-up post-order
/// (deepest children strictly before parents/roots, regardless of `root_pids` order).
pub(crate) fn collect_multi_root_descendant_pids(
    root_pids: &[u32],
    nodes: &[(u32, u32, u64)],
) -> Vec<u32> {
    if root_pids.is_empty() {
        return Vec::new();
    }
    let mut create_time_by_pid: HashMap<u32, u64> = HashMap::with_capacity(nodes.len());
    let mut children_by_parent: HashMap<u32, Vec<(u32, u64)>> = HashMap::new();
    for &(pid, parent_pid, create_time) in nodes {
        create_time_by_pid.entry(pid).or_insert(create_time);
        children_by_parent
            .entry(parent_pid)
            .or_default()
            .push((pid, create_time));
    }

    let mut visited: HashSet<u32> = HashSet::with_capacity(root_pids.len().saturating_mul(4).max(16));
    let mut out = Vec::new();
    let mut stack: Vec<(u32, u64, bool)> = Vec::new();

    for &root_pid in root_pids {
        if !visited.insert(root_pid) {
            continue;
        }
        let root_ct = create_time_by_pid.get(&root_pid).copied().unwrap_or(0);
        stack.push((root_pid, root_ct, false));
        while let Some((pid, parent_ct, expanded)) = stack.pop() {
            if expanded {
                out.push(pid);
                continue;
            }
            stack.push((pid, parent_ct, true));
            if let Some(children) = children_by_parent.get(&pid) {
                for &(child_pid, child_ct) in children.iter().rev() {
                    let time_ok = child_ct == 0 || parent_ct == 0 || child_ct >= parent_ct;
                    if time_ok && visited.insert(child_pid) {
                        stack.push((child_pid, child_ct, false));
                    }
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
struct LiveProcNode {
    pid: u32,
    parent_pid: u32,
    create_time: u64,
    name: String,
}

/// One-shot live `NtQuerySystemInformation(SystemProcessInformation)` snapshot executed strictly
/// on explicit process-tree termination (zero idle cost). Captures EVERY running PID with its
/// live image name, `parent_pid`, and `create_time` (no top-150 truncation and no stale CT).
fn query_live_process_nodes() -> Option<Vec<LiveProcNode>> {
    let mut buf = vec![0u64; 64 * 1024]; // 512 KiB, 8-byte aligned
    let mut valid_len = 0usize;
    let mut ok = false;
    for _ in 0..6 {
        let mut need = 0u32;
        let buf_bytes = buf.len().saturating_mul(std::mem::size_of::<u64>());
        let buf_u32 = u32::try_from(buf_bytes).unwrap_or(u32::MAX);
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buf.as_mut_ptr().cast(),
                buf_u32,
                &mut need,
            )
        };
        if status.is_ok() {
            valid_len = if need == 0 {
                buf_bytes
            } else {
                (need as usize).min(buf_bytes)
            };
            ok = true;
            break;
        }
        if status != STATUS_INFO_LENGTH_MISMATCH {
            return None;
        }
        let target_bytes = (need as usize)
            .max(buf_bytes)
            .saturating_add(128 * 1024)
            .min(MAX_BUFFER_BYTES);
        let target_words = target_bytes.div_ceil(std::mem::size_of::<u64>());
        if target_words <= buf.len() {
            return None;
        }
        buf.resize(target_words, 0);
    }
    if !ok {
        return None;
    }

    let buf_bytes = buf.len().saturating_mul(std::mem::size_of::<u64>());
    let raw = unsafe {
        std::slice::from_raw_parts(buf.as_ptr() as *const u8, valid_len.min(buf_bytes))
    };
    let prev = HashMap::new();
    let mut seen = HashMap::new();
    let mut parsed = Vec::with_capacity(512);
    parse_process_buffer_into(raw, &prev, &mut seen, &mut parsed, 0.0, 0.0);
    Some(
        parsed
            .into_iter()
            .map(|p| LiveProcNode {
                pid: p.pid,
                parent_pid: p.parent_pid,
                create_time: p.create_time,
                name: p.name,
            })
            .collect(),
    )
}

/// Terminates one or more process trees bottom-up using ONE fresh full live
/// `NtQuerySystemInformation(SystemProcessInformation)` snapshot (zero idle cost).
///
/// Guarantees:
/// - Descendants outside the top-150 UI slice are included (no orphan children).
/// - Every targeted PID uses its live image name and creation FILETIME (no stale TOCTOU `ct = None`
///   and protected OS process names can never fall back to `""`).
/// - Targets are deduplicated across all roots in bottom-up post-order and every protected PID is filtered out.
pub fn terminate_process_trees_live_safe(root_pids: &[u32]) -> Result<usize, String> {
    if root_pids.is_empty() {
        return Err(t(
            "Kein beendbarer Prozess gefunden",
            "No terminable process found",
        )
        .to_string());
    }
    if root_pids.iter().all(|&pid| is_protected_process(pid, "")) {
        return Err(t("Systemprozess gesch\u{00fc}tzt", "System process is protected").to_string());
    }

    let live_nodes = query_live_process_nodes().ok_or_else(|| {
        t(
            "Live-Prozessliste konnte nicht gelesen werden",
            "Could not query live process list",
        )
        .to_string()
    })?;
    let live_by_pid: HashMap<u32, &LiveProcNode> = live_nodes.iter().map(|p| (p.pid, p)).collect();

    let mut valid_roots = Vec::with_capacity(root_pids.len());
    let mut saw_protected_root = false;
    let mut saw_exited_root = false;
    for &root in root_pids {
        if is_protected_process(root, "") {
            saw_protected_root = true;
            continue;
        }
        let Some(node) = live_by_pid.get(&root) else {
            saw_exited_root = true;
            continue;
        };
        if is_protected_process(node.pid, &node.name) {
            saw_protected_root = true;
            continue;
        }
        valid_roots.push(node.pid);
    }

    if valid_roots.is_empty() {
        return if saw_protected_root {
            Err(t("Systemprozess gesch\u{00fc}tzt", "System process is protected").to_string())
        } else if saw_exited_root {
            Err(t("Prozess bereits beendet", "Process already exited").to_string())
        } else {
            Err(t(
                "Kein beendbarer Prozess gefunden",
                "No terminable process found",
            )
            .to_string())
        };
    }

    let tuples: Vec<(u32, u32, u64)> = live_nodes
        .iter()
        .map(|p| (p.pid, p.parent_pid, p.create_time))
        .collect();
    let targets = if valid_roots.len() == 1 {
        collect_descendant_pids(valid_roots[0], &tuples)
    } else {
        collect_multi_root_descendant_pids(&valid_roots, &tuples)
    };

    let mut killed = 0usize;
    let mut last_err: Option<String> = None;
    for pid in targets {
        let Some(node) = live_by_pid.get(&pid) else {
            continue;
        };
        if is_protected_process(node.pid, &node.name) {
            continue;
        }
        let ct = (node.create_time != 0).then_some(node.create_time);
        match terminate_process_safe(node.pid, &node.name, ct) {
            Ok(()) => killed += 1,
            Err(e) => last_err = Some(e),
        }
    }

    if killed > 0 {
        Ok(killed)
    } else {
        Err(last_err.unwrap_or_else(|| {
            t(
                "Kein beendbarer Prozess gefunden",
                "No terminable process found",
            )
            .to_string()
        }))
    }
}

/// Terminates a single process tree bottom-up using a fresh full live OS snapshot, after first
/// checking `snapshot` for any known protected process name on `root_pid`.
pub fn terminate_process_tree_safe(
    root_pid: u32,
    snapshot: &[ProcessEntry],
) -> Result<usize, String> {
    let root_name = snapshot
        .iter()
        .find(|p| p.pid == root_pid)
        .map_or("", |p| p.name.as_str());
    if is_protected_process(root_pid, root_name) {
        return Err(t("Systemprozess gesch\u{00fc}tzt", "System process is protected").to_string());
    }
    terminate_process_trees_live_safe(&[root_pid])
}

/// Queries the current safe priority class of `pid` (read-only).
pub fn get_process_priority(pid: u32) -> Option<ProcPriority> {
    if pid == 0 || pid == 4 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _guard = OwnedHandle(handle);
    let raw = unsafe { GetPriorityClass(handle) };
    if raw == 0 {
        return None;
    }
    ProcPriority::from_win32_class(raw)
}

/// Updates the priority class of `pid`, guarded by `is_protected_process`.
pub fn set_process_priority_safe(
    pid: u32,
    name: &str,
    prio: ProcPriority,
) -> Result<(), String> {
    if is_protected_process(pid, name) {
        return Err(t("Systemprozess gesch\u{00fc}tzt", "System process is protected").to_string());
    }
    let handle = unsafe { OpenProcess(PROCESS_SET_INFORMATION, false, pid) }
        .map_err(|e| format_win32_proc_error(&e))?;
    let _guard = OwnedHandle(handle);
    unsafe { SetPriorityClass(handle, prio.to_win32_class()) }
        .map_err(|e| format_win32_proc_error(&e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn finds_itself_with_memory_and_cpu() {
        let mut t = ProcTable::new();
        let start = Instant::now();
        let mut x = 0u64;
        while start.elapsed().as_millis() < 300 {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        let me = std::process::id();
        let list = t.sample();
        let own = list.iter().find(|p| p.pid == me).expect("own process in the list");
        assert!(own.name.to_lowercase().ends_with(".exe"), "name: {}", own.name);
        assert!(own.create_time > 0, "create_time: {}", own.create_time);
        assert!(own.parent_pid > 0, "parent_pid: {}", own.parent_pid);
        assert!(own.mem > 1024 * 1024, "working set: {}", own.mem);
        // 300 ms busy on one core is >= 30 % of a core; sibling parallel tests in the same
        // test binary can push total process CPU up to all logical cores.
        let max_cpu = (std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(16) as f64)
            * 100.0
            + 100.0;
        assert!(own.cpu > 30.0 && own.cpu <= max_cpu, "cpu: {}", own.cpu);
        assert!(list.len() > 20);
    }

    #[test]
    fn live_temp_file_io_yields_nonzero_disk_transfer_deltas_and_valid_parent_pid() {
        let mut t = ProcTable::new();
        let tmp = std::env::temp_dir().join(format!("sw-procs-io-test-{}.bin", std::process::id()));
        let payload = vec![0xA5u8; 512 * 1024];
        {
            let mut f = std::fs::File::create(&tmp).expect("create temp io file");
            f.write_all(&payload).expect("write payload");
            f.sync_all().expect("sync payload");
        }
        {
            let mut f = std::fs::File::open(&tmp).expect("open temp io file");
            let mut read_back = Vec::with_capacity(payload.len());
            f.read_to_end(&mut read_back).expect("read payload");
            assert_eq!(read_back.len(), payload.len());
        }
        let _ = std::fs::remove_file(&tmp);
        // Ensure dt_s > 0.05 s so rate computation triggers cleanly.
        std::thread::sleep(std::time::Duration::from_millis(80));

        let me = std::process::id();
        let list = t.sample();
        let own = list.iter().find(|p| p.pid == me).expect("own process in list");
        assert!(own.parent_pid > 0, "expected valid parent_pid, got {}", own.parent_pid);
        assert!(
            own.disk_write_bps > 0.0,
            "expected non-zero disk_write_bps after 512 KiB write, got {}",
            own.disk_write_bps
        );
        assert!(
            own.disk_read_bps > 0.0,
            "expected non-zero disk_read_bps after 512 KiB read, got {}",
            own.disk_read_bps
        );
    }

    #[test]
    fn rejects_truncated_and_out_of_bounds_entries_safely() {
        let prev = HashMap::new();
        let mut seen = HashMap::new();
        let mut out = Vec::new();
        // Truncated buffer smaller than MIN_ENTRY_SIZE (256 bytes)
        parse_process_buffer_into(&[0u8; 200], &prev, &mut seen, &mut out, 1e7, 1.0);
        assert!(out.is_empty());

        // Valid-size entry with bogus ImageName pointer outside buffer and bogus NextEntryOffset
        let mut fake = vec![0u8; MIN_ENTRY_SIZE];
        fake[0..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        fake[OFF_NAME_LEN..OFF_NAME_LEN + 2].copy_from_slice(&100u16.to_ne_bytes());
        fake[OFF_NAME_BUF..OFF_NAME_BUF + 8].copy_from_slice(&0x1234u64.to_ne_bytes());
        fake[OFF_PID..OFF_PID + 8].copy_from_slice(&42u64.to_ne_bytes());
        fake[OFF_PARENT_PID..OFF_PARENT_PID + 8].copy_from_slice(&1000u64.to_ne_bytes());
        fake[OFF_CREATE_TIME..OFF_CREATE_TIME + 8].copy_from_slice(&9999u64.to_ne_bytes());
        fake[OFF_READ_TRANSFER..OFF_READ_TRANSFER + 8].copy_from_slice(&5000u64.to_ne_bytes());
        fake[OFF_WRITE_TRANSFER..OFF_WRITE_TRANSFER + 8].copy_from_slice(&2000u64.to_ne_bytes());
        parse_process_buffer_into(&fake, &prev, &mut seen, &mut out, 1e7, 1.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pid, 42);
        assert_eq!(out[0].parent_pid, 1000);
        assert_eq!(out[0].name, "");
        // First time seeing (42, 9999) starts at 0.0 B/s
        assert_eq!(out[0].disk_read_bps, 0.0);
        assert_eq!(out[0].disk_write_bps, 0.0);

        // Recycled PID (same pid 42, different create_time 10000) MUST start at 0.0 B/s!
        fake[OFF_CREATE_TIME..OFF_CREATE_TIME + 8].copy_from_slice(&10000u64.to_ne_bytes());
        fake[OFF_READ_TRANSFER..OFF_READ_TRANSFER + 8].copy_from_slice(&9000u64.to_ne_bytes());
        let mut seen2 = HashMap::new();
        out.clear();
        parse_process_buffer_into(&fake, &seen, &mut seen2, &mut out, 1e7, 1.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].disk_read_bps, 0.0);

        // Same (42, 10000) on next tick computes exact transfer delta.
        fake[OFF_READ_TRANSFER..OFF_READ_TRANSFER + 8].copy_from_slice(&19000u64.to_ne_bytes());
        fake[OFF_WRITE_TRANSFER..OFF_WRITE_TRANSFER + 8].copy_from_slice(&7000u64.to_ne_bytes());
        let mut seen3 = HashMap::new();
        out.clear();
        parse_process_buffer_into(&fake, &seen2, &mut seen3, &mut out, 1e7, 1.0);
        assert_eq!(out[0].disk_read_bps, 10000.0);
        assert_eq!(out[0].disk_write_bps, 5000.0);
    }

    #[test]
    fn protected_process_guard_blocks_critical_os_and_self_pids() {
        let me = std::process::id();
        assert!(is_protected_process(0, ""));
        assert!(is_protected_process(4, "System"));
        assert!(is_protected_process(me, "strom-widget.exe"));
        for critical in [
            "csrss",
            "CSRSS.EXE",
            r"C:\Windows\System32\lsass.exe",
            "wininit.exe",
            "dwm",
            "smss.exe",
            "services",
            "winlogon.exe",
            "Registry",
            "Memory Compression",
            "ntoskrnl.exe",
        ] {
            assert!(
                is_protected_process(9999, critical),
                "expected '{critical}' to be protected"
            );
        }

        // Normal user applications are not protected.
        assert!(!is_protected_process(4120, "chrome.exe"));
        assert!(!is_protected_process(4388, "node"));
        assert!(!is_protected_process(5120, "code"));

        // Terminate & priority APIs MUST refuse protected PIDs without touching Win32 handles.
        for (pid, name) in [
            (0u32, ""),
            (4, "System"),
            (me, "strom-widget"),
            (500, "csrss.exe"),
            (600, "lsass"),
            (650, "wininit"),
            (700, "dwm.exe"),
        ] {
            assert!(
                terminate_process_safe(pid, name, None).is_err(),
                "terminate_process_safe must refuse ({pid}, {name})"
            );
            assert!(
                set_process_priority_safe(pid, name, ProcPriority::Normal).is_err(),
                "set_process_priority_safe must refuse ({pid}, {name})"
            );
        }

        // Process tree termination also refuses a protected root.
        let snap = vec![ProcessEntry {
            pid: me,
            parent_pid: 1,
            create_time: 100,
            name: "strom-widget".into(),
            title: "Strom-Widget".into(),
            exe_path: None,
            cpu: 0.1,
            mem: 1024,
            disk_bps: 0.0,
            net_bps: None,
        }];
        assert!(terminate_process_tree_safe(me, &snap).is_err());

        // Safe priority list never exposes REALTIME_PRIORITY_CLASS (0x100).
        assert_eq!(ProcPriority::ALL.len(), 5);
        for p in ProcPriority::ALL {
            assert_ne!(p.to_win32_class().0, 0x0000_0100);
            assert_eq!(ProcPriority::from_win32_class(p.to_win32_class().0), Some(p));
        }
        assert_eq!(ProcPriority::from_win32_class(0x0000_0100), None);
    }

    #[test]
    fn collect_descendant_pids_is_cycle_safe_filters_reused_pids_and_orders_bottom_up() {
        // 1. Multi-level tree: 100 -> (200 -> 300, 201) => deepest children first, root last.
        let tree = vec![
            (100, 1, 1000),
            (200, 100, 1100),
            (201, 100, 1200),
            (300, 200, 1300),
        ];
        let order = collect_descendant_pids(100, &tree);
        assert_eq!(order.last(), Some(&100));
        let pos = |pid: u32| order.iter().position(|&x| x == pid).unwrap();
        assert!(pos(300) < pos(200), "grandchild 300 must precede parent 200: {order:?}");
        assert!(pos(200) < pos(100), "child 200 must precede root 100: {order:?}");
        assert!(pos(201) < pos(100), "child 201 must precede root 100: {order:?}");
        assert_eq!(order.len(), 4);

        // 2. Mutual cycle A -> B -> A terminates cleanly without infinite loop.
        let cycle = vec![(10, 20, 100), (20, 10, 100)];
        let cyc_order = collect_descendant_pids(10, &cycle);
        assert_eq!(cyc_order, vec![20, 10]);

        // 3. Self-loop A -> A terminates cleanly.
        let self_loop = vec![(42, 42, 100)];
        assert_eq!(collect_descendant_pids(42, &self_loop), vec![42]);

        // 4. PID-reuse timestamp filter: child created BEFORE parent (ct 500 < 900) is skipped!
        let reused = vec![
            (100, 1, 900),
            (200, 100, 500),  // older than parent -> recycled PID, MUST be skipped
            (201, 100, 950),  // newer than parent -> real child, included
            (202, 100, 0),    // unknown timestamp (0) -> allowed
        ];
        let filtered = collect_descendant_pids(100, &reused);
        assert!(!filtered.contains(&200), "reused PID 200 must be skipped: {filtered:?}");
        assert!(filtered.contains(&201));
        assert!(filtered.contains(&202));
        assert_eq!(filtered.last(), Some(&100));

        // 5. Multi-root deduplication preserves bottom-up order regardless of root order.
        let forest = vec![
            (100, 1, 1000),
            (200, 100, 1100),
            (300, 200, 1200),
            (400, 1, 1000),
            (401, 400, 1100),
        ];
        for roots in [&[100u32, 200, 400][..], &[200u32, 100, 400][..]] {
            let m = collect_multi_root_descendant_pids(roots, &forest);
            let mpos = |pid: u32| m.iter().position(|&x| x == pid).unwrap();
            assert_eq!(m.len(), 5, "deduplicated target count mismatch: {m:?}");
            assert!(mpos(300) < mpos(200) && mpos(200) < mpos(100));
            assert!(mpos(401) < mpos(400));
        }

        // 6. Live multi-root helper refuses empty & protected roots and live snapshot finds self.
        assert!(terminate_process_trees_live_safe(&[]).is_err());
        assert!(terminate_process_trees_live_safe(&[0, 4, std::process::id()]).is_err());
        let live = query_live_process_nodes().expect("live snapshot succeeds");
        let me_live = live
            .iter()
            .find(|n| n.pid == std::process::id())
            .expect("own process present in live snapshot");
        assert!(me_live.create_time > 0);
        assert!(!me_live.name.is_empty());
    }
}
