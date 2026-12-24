//! All running processes with CPU time and working set from one system call
//! (`NtQuerySystemInformation(SystemProcessInformation)`, what Task Manager uses).
//!
//! sysinfo opens every process on its own for the same numbers. With ~450 processes that cost
//! about 900 thread wakeups a second at one sample per 1.8 s; this costs about 3.

use std::collections::HashMap;
use std::time::Instant;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::STATUS_INFO_LENGTH_MISMATCH;

// The offsets below are those of the 64-bit SYSTEM_PROCESS_INFORMATION.
const _: () = assert!(std::mem::size_of::<usize>() == 8, "procs.rs reads the 64-bit layout");
const OFF_CREATE_TIME: usize = 32;
const OFF_USER_TIME: usize = 40;
const OFF_KERNEL_TIME: usize = 48;
const OFF_NAME_LEN: usize = 56; // UNICODE_STRING.Length in bytes
const OFF_NAME_BUF: usize = 64; // UNICODE_STRING.Buffer
const OFF_PID: usize = 80;
const OFF_WORKING_SET: usize = 144;
const MIN_ENTRY_SIZE: usize = OFF_WORKING_SET + std::mem::size_of::<u64>();
const MAX_BUFFER_BYTES: usize = 64 * 1024 * 1024;

pub struct ProcInfo {
    pub pid: u32,
    /// Process creation timestamp (100 ns FILETIME ticks); disambiguates reused PIDs.
    pub create_time: u64,
    /// Image name as Windows reports it, e.g. "chrome.exe"; empty for the idle process.
    pub name: String,
    /// CPU since the last sample in percent of ONE core (like sysinfo's `cpu_usage`).
    pub cpu: f64,
    /// Working set in bytes (like sysinfo's `memory`).
    pub mem: u64,
}

pub struct ProcTable {
    /// 8-byte aligned buffer (also satisfies 2- and 4-byte alignment requirements).
    buf: Vec<u64>,
    /// (pid, creation time) -> CPU time in 100 ns units. The creation time keeps a reused pid
    /// from inheriting the CPU time of the process that had it before.
    last: HashMap<(u32, u64), u64>,
    last_at: Instant,
}

impl ProcTable {
    pub fn new() -> Self {
        let mut t = ProcTable {
            buf: vec![0u64; 64 * 1024], // 512 KiB, 8-byte aligned
            last: HashMap::new(),
            last_at: Instant::now(),
        };
        let _ = t.sample(); // baseline, so the first real sample has CPU deltas
        t
    }

    pub fn sample(&mut self) -> Vec<ProcInfo> {
        let Some(valid_len) = self.query() else {
            return Vec::new();
        };
        let now = Instant::now();
        let wall_100ns = now.duration_since(self.last_at).as_secs_f64() * 1e7;
        self.last_at = now;

        let buf_bytes = self.buf.len().saturating_mul(std::mem::size_of::<u64>());
        let valid_len = valid_len.min(buf_bytes);
        let raw_bytes = unsafe {
            std::slice::from_raw_parts(self.buf.as_ptr() as *const u8, valid_len)
        };
        let (out, seen) = parse_process_buffer(raw_bytes, &self.last, wall_100ns);
        // Only processes still alive stay in the table.
        self.last = seen;
        out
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

fn parse_process_buffer(
    buf: &[u8],
    prev: &HashMap<(u32, u64), u64>,
    wall_100ns: f64,
) -> (Vec<ProcInfo>, HashMap<(u32, u64), u64>) {
    let mut out = Vec::with_capacity(prev.len().max(256));
    let mut seen = HashMap::with_capacity(prev.len().max(256));
    let valid_len = buf.len();
    if valid_len < MIN_ENTRY_SIZE {
        return (out, seen);
    }

    let buf_start_addr = buf.as_ptr() as usize;
    let Some(buf_end_addr) = buf_start_addr.checked_add(valid_len) else {
        return (out, seen);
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
                    let (chunks, _) = name_slice.as_chunks::<2>();
                    let units: Vec<u16> = chunks
                        .iter()
                        .map(|&c| u16::from_ne_bytes(c))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        };

        let pid = read_u64_le(buf, off + OFF_PID).unwrap_or(0) as u32;
        let create_time = read_u64_le(buf, off + OFF_CREATE_TIME).unwrap_or(0);
        let key = (pid, create_time);
        let user_t = read_u64_le(buf, off + OFF_USER_TIME).unwrap_or(0);
        let kernel_t = read_u64_le(buf, off + OFF_KERNEL_TIME).unwrap_or(0);
        let cpu_time = user_t.saturating_add(kernel_t);
        let cpu = match prev.get(&key) {
            Some(&before) if wall_100ns > 0.0 => {
                cpu_time.saturating_sub(before) as f64 / wall_100ns * 100.0
            }
            _ => 0.0,
        };
        let mem = read_u64_le(buf, off + OFF_WORKING_SET).unwrap_or(0);
        seen.insert(key, cpu_time);
        out.push(ProcInfo {
            pid,
            create_time,
            name,
            cpu,
            mem,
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

    (out, seen)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn rejects_truncated_and_out_of_bounds_entries_safely() {
        let prev = HashMap::new();
        // Truncated buffer smaller than MIN_ENTRY_SIZE
        let (out, _) = parse_process_buffer(&[0u8; 32], &prev, 1.0);
        assert!(out.is_empty());

        // Valid-size entry with bogus ImageName pointer outside buffer and bogus NextEntryOffset
        let mut fake = vec![0u8; MIN_ENTRY_SIZE];
        fake[0..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        fake[OFF_NAME_LEN..OFF_NAME_LEN + 2].copy_from_slice(&100u16.to_ne_bytes());
        fake[OFF_NAME_BUF..OFF_NAME_BUF + 8].copy_from_slice(&0x1234u64.to_ne_bytes());
        fake[OFF_PID..OFF_PID + 8].copy_from_slice(&42u64.to_ne_bytes());
        let (out, _) = parse_process_buffer(&fake, &prev, 1.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].pid, 42);
        assert_eq!(out[0].name, "");
    }
}
