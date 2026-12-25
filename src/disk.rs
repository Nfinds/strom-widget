//! Zero-admin system-wide physical disk telemetry via locale-independent English PDH counters.
//!
//! Uses `\PhysicalDisk(_Total)\Disk Read Bytes/sec`, `\PhysicalDisk(_Total)\Disk Write Bytes/sec`,
//! and `\PhysicalDisk(_Total)\% Disk Time` via `PdhAddEnglishCounterW`, with RAII `PdhCloseQuery`
//! teardown on `Drop`.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
    PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
    PDH_FMT_DOUBLE,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskSample {
    pub read_bps: f64,   // bytes/sec (>= 0.0, finite)
    pub write_bps: f64,  // bytes/sec (>= 0.0, finite)
    pub active_pct: f64, // 0.0..=100.0
}

/// Sanitizes raw PDH double counter readings into finite, non-negative disk metrics.
/// Multi-NVMe `_Total` `% Disk Time` can exceed 100% in raw PDH and is clamped to `0.0..=100.0`.
pub(crate) fn sanitize_disk_sample(read: f64, write: f64, active: f64) -> DiskSample {
    DiskSample {
        read_bps: if read.is_finite() && read > 0.0 {
            read
        } else {
            0.0
        },
        write_bps: if write.is_finite() && write > 0.0 {
            write
        } else {
            0.0
        },
        active_pct: if active.is_finite() && active > 0.0 {
            active.clamp(0.0, 100.0)
        } else {
            0.0
        },
    }
}

pub struct DiskSampler {
    query: isize,
    c_read: isize,
    c_write: isize,
    c_active: isize,
    primed: bool,
}

impl DiskSampler {
    /// Opens a PDH query with English `\PhysicalDisk(_Total)` counters and primes once.
    /// Returns `None` (closing the query handle cleanly) if PDH setup or initial collect fails.
    pub fn new() -> Option<Self> {
        let mut query: isize = 0;
        let mut c_read: isize = 0;
        let mut c_write: isize = 0;
        let mut c_active: isize = 0;

        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 || query == 0 {
                return None;
            }
            let ok = PdhAddEnglishCounterW(
                query,
                w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"),
                0,
                &mut c_read,
            ) == 0
                && PdhAddEnglishCounterW(
                    query,
                    w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"),
                    0,
                    &mut c_write,
                ) == 0
                && PdhAddEnglishCounterW(
                    query,
                    w!("\\PhysicalDisk(_Total)\\% Disk Time"),
                    0,
                    &mut c_active,
                ) == 0
                && PdhCollectQueryData(query) == 0;

            if !ok {
                let _ = PdhCloseQuery(query);
                return None;
            }
        }

        Some(Self {
            query,
            c_read,
            c_write,
            c_active,
            primed: true,
        })
    }

    /// Marks the sampler unprimed so the next `sample()` call re-primes the PDH query instead of
    /// returning a stale multi-minute average rate after polling was paused.
    pub fn mark_unprimed(&mut self) {
        self.primed = false;
    }

    pub fn sample(&mut self) -> DiskSample {
        if self.query == 0 {
            return DiskSample::default();
        }
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return DiskSample::default();
            }
            if !self.primed {
                self.primed = true;
                return DiskSample::default();
            }
            let read = read_pdh_double(self.c_read);
            let write = read_pdh_double(self.c_write);
            let active = read_pdh_double(self.c_active);
            sanitize_disk_sample(read, write, active)
        }
    }
}

unsafe fn read_pdh_double(counter: isize) -> f64 {
    let mut val = PDH_FMT_COUNTERVALUE::default();
    if PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut val) == 0
        && (val.CStatus == PDH_CSTATUS_VALID_DATA || val.CStatus == PDH_CSTATUS_NEW_DATA)
    {
        val.Anonymous.doubleValue
    } else {
        0.0
    }
}

impl Drop for DiskSampler {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
            self.query = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_disk_sample_clamps_nan_inf_negative_and_multi_nvme_active_pct() {
        assert_eq!(
            sanitize_disk_sample(f64::NAN, f64::INFINITY, f64::NEG_INFINITY),
            DiskSample {
                read_bps: 0.0,
                write_bps: 0.0,
                active_pct: 0.0,
            }
        );
        assert_eq!(
            sanitize_disk_sample(-1234.0, -0.5, -10.0),
            DiskSample {
                read_bps: 0.0,
                write_bps: 0.0,
                active_pct: 0.0,
            }
        );
        // Multi-NVMe `_Total` can exceed 100% in raw PDH -> clamped to 100.0.
        assert_eq!(
            sanitize_disk_sample(125_000_000.0, 42_000_000.0, 187.4),
            DiskSample {
                read_bps: 125_000_000.0,
                write_bps: 42_000_000.0,
                active_pct: 100.0,
            }
        );
        assert_eq!(
            sanitize_disk_sample(0.0, 8192.0, 34.5),
            DiskSample {
                read_bps: 0.0,
                write_bps: 8192.0,
                active_pct: 34.5,
            }
        );
    }

    #[test]
    fn live_disk_sampler_initializes_and_samples_sanitized_values() {
        if let Some(mut sampler) = DiskSampler::new() {
            std::thread::sleep(std::time::Duration::from_millis(60));
            let s = sampler.sample();
            assert!(s.read_bps.is_finite() && s.read_bps >= 0.0);
            assert!(s.write_bps.is_finite() && s.write_bps >= 0.0);
            assert!(s.active_pct.is_finite() && (0.0..=100.0).contains(&s.active_pct));

            // After mark_unprimed(), the first sample re-primes and returns zeroed baseline.
            sampler.mark_unprimed();
            assert_eq!(sampler.sample(), DiskSample::default());
        }
    }
}
