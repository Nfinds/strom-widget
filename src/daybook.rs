//! Day book: energy, cost, running time and network volume per calendar day, plus 24 hourly
//! energy values. Written to `days.json` next to the sessions, so month and year figures need
//! no reading of session files. Filled live from every sample; on the first start it is
//! rebuilt once from the session archives (energy only; network was not recorded before).

use crate::session::SessionFileArchive;
use crate::storage;
use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Save at most this often (ms) during normal running; `flush` saves at once.
const SAVE_EVERY_MS: u64 = 60_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DayStats {
    /// Energy in Wh.
    pub wh: f64,
    /// Cost in cents (same unit as the sessions).
    pub cost: f64,
    /// Seconds the widget measured on this day.
    pub on_s: f64,
    /// Bytes received / sent.
    pub rx: f64,
    pub tx: f64,
    /// Highest power (W) and fastest download (bytes/s) with their time (ms).
    pub peak_w: f64,
    pub peak_rx: f64,
    pub peak_rx_t: u64,
    /// Energy in Wh per local hour 0..23.
    pub hours: [f64; 24],
}

impl DayStats {
    /// Average power while measured, in W.
    pub fn avg_w(&self) -> f64 {
        if self.on_s > 0.0 {
            self.wh / (self.on_s / 3600.0)
        } else {
            0.0
        }
    }
}

pub struct DayBook {
    path: PathBuf,
    /// Key: local date. BTreeMap keeps the days in order for ranges.
    days: BTreeMap<NaiveDate, DayStats>,
    last_save: u64,
    /// True when an existing `days.json` failed to load (and had no usable `.bak`):
    /// never overwrite the file on disk so user network history is never silently wiped.
    load_failed: bool,
    /// Monotonic counter incremented whenever day statistics change (for UI view caching).
    generation: u64,
    /// Highest `generation` confirmed written to disk (`Ok(())` from `atomic_write_bytes`).
    persisted_gen: u64,
}

/// Local date and hour of a timestamp in ms.
fn local_day_hour(ms: u64) -> Option<(NaiveDate, usize)> {
    let dt = Local.timestamp_millis_opt(ms as i64).single()?;
    Some((dt.date_naive(), dt.hour() as usize))
}

impl DayBook {
    /// A book with no days that is never saved over an existing file before `load` replaced it.
    pub fn empty(dir: &Path) -> Self {
        Self {
            path: dir.join("days.json"),
            days: BTreeMap::new(),
            last_save: u64::MAX,
            load_failed: false,
            generation: 0,
            persisted_gen: 0,
        }
    }

    /// Constructs an immutable read-only `DayBook` from an already-loaded map (used by `--mcp`).
    /// Sets `load_failed: true` so `flush()` / `prepare_flush_bytes()` can never write to disk.
    pub fn from_days_readonly(days: BTreeMap<NaiveDate, DayStats>) -> Self {
        Self {
            path: PathBuf::new(),
            days,
            last_save: u64::MAX,
            load_failed: true,
            generation: 1,
            persisted_gen: 1,
        }
    }

    /// Loads `days.json` from `dir`; if it is genuinely missing, rebuilds it once from the
    /// session archives. Never wipes `days.json` on transient I/O or JSON corruption errors.
    pub fn load(dir: &Path, sessions_dir: &Path) -> Self {
        let path = dir.join("days.json");
        match storage::read_json_with_fallback::<BTreeMap<NaiveDate, DayStats>>(&path) {
            Ok(Some(days)) => Self {
                path,
                days,
                last_save: 0,
                load_failed: false,
                generation: 1,
                persisted_gen: 1,
            },
            Ok(None) => {
                let mut book = Self {
                    path,
                    days: BTreeMap::new(),
                    last_save: 0,
                    load_failed: false,
                    generation: 1,
                    persisted_gen: 0,
                };
                book.backfill(sessions_dir);
                book.flush();
                book
            }
            Err(_) => {
                let mut book = Self {
                    path,
                    days: BTreeMap::new(),
                    last_save: 0,
                    load_failed: true,
                    generation: 1,
                    persisted_gen: 1,
                };
                book.backfill(sessions_dir);
                book
            }
        }
    }

    /// One-time rebuild from the per-minute averages in the session archives.
    fn backfill(&mut self, sessions_dir: &Path) {
        let Ok(entries) = fs::read_dir(sessions_dir) else { return };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(arch) = fs::read_to_string(&path)
                .ok()
                .and_then(|raw| serde_json::from_str::<SessionFileArchive>(&raw).ok())
            else {
                continue;
            };
            // The price that session was billed at, so old days keep their real cost.
            let ct_per_wh = if arch.summary.wh > 0.0 { arch.summary.cost / arch.summary.wh } else { 0.0 };
            for m in &arch.minutes {
                let Some((day, hour)) = local_day_hour(m.t) else { continue };
                let wh = m.avg / 60.0;
                let d = self.days.entry(day).or_default();
                d.wh += wh;
                d.cost += wh * ct_per_wh;
                d.on_s += 60.0;
                d.hours[hour] += wh;
                d.peak_w = d.peak_w.max(m.max);
            }
        }
    }

    /// Adds one sample without performing disk I/O; returns serialized `(path, gen, bytes)` when a
    /// periodic checkpoint is due so the caller can write outside any mutex lock (`F-11`) and call
    /// `mark_persisted(gen)` strictly AFTER the disk write succeeds (`P1-2`).
    pub fn add_deferred(
        &mut self,
        now_ms: u64,
        dt_s: f64,
        watts: f64,
        price_ct: f64,
        rx_rate: f64,
        tx_rate: f64,
    ) -> Option<(PathBuf, u64, Vec<u8>)> {
        let (day, hour) = local_day_hour(now_ms)?;
        let wh = watts * dt_s / 3600.0;
        let d = self.days.entry(day).or_default();
        d.wh += wh;
        d.cost += wh / 1000.0 * price_ct;
        d.on_s += dt_s;
        d.hours[hour] += wh;
        d.rx += rx_rate * dt_s;
        d.tx += tx_rate * dt_s;
        d.peak_w = d.peak_w.max(watts);
        if rx_rate > d.peak_rx {
            d.peak_rx = rx_rate;
            d.peak_rx_t = now_ms;
        }
        self.generation = self.generation.wrapping_add(1);
        if now_ms.saturating_sub(self.last_save) > SAVE_EVERY_MS {
            self.last_save = now_ms;
            return self.prepare_flush_bytes();
        }
        None
    }

    /// Adds one sample: `dt_s` seconds at `watts`, priced at `price_ct` per kWh, with the
    /// network rates in bytes/s.
    pub fn add(
        &mut self,
        now_ms: u64,
        dt_s: f64,
        watts: f64,
        price_ct: f64,
        rx_rate: f64,
        tx_rate: f64,
    ) {
        if let Some((path, gen, bytes)) =
            self.add_deferred(now_ms, dt_s, watts, price_ct, rx_rate, tx_rate)
        {
            if storage::atomic_write_bytes(&path, &bytes).is_ok() {
                self.mark_persisted(gen);
            }
        }
    }

    /// Serializes `days.json` to bytes in memory WITHOUT clearing dirty state (`P1-2`).
    /// Callers MUST invoke `mark_persisted(gen)` strictly after `atomic_write_bytes` returns `Ok(())`.
    pub fn prepare_flush_bytes(&self) -> Option<(PathBuf, u64, Vec<u8>)> {
        if self.load_failed {
            return None;
        }
        let bytes = serde_json::to_vec(&self.days).ok()?;
        Some((self.path.clone(), self.generation, bytes))
    }

    /// Advances `persisted_gen` monotonically after a confirmed successful write of `gen`.
    pub fn mark_persisted(&mut self, gen: u64) {
        if gen > self.persisted_gen {
            self.persisted_gen = gen;
        }
    }

    /// Writes the file atomically and durably if anything changed.
    pub fn flush(&mut self) {
        if let Some((path, gen, bytes)) = self.prepare_flush_bytes() {
            if storage::atomic_write_bytes(&path, &bytes).is_ok() {
                self.mark_persisted(gen);
            }
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.load_failed && self.generation != self.persisted_gen
    }

    /// Monotonic generation counter for UI caching of PeriodView and heatmap cells.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn day(&self, d: NaiveDate) -> Option<&DayStats> {
        self.days.get(&d)
    }

    /// Days from `from` to `to` (both included) that have data.
    pub fn range(&self, from: NaiveDate, to: NaiveDate) -> impl Iterator<Item = (&NaiveDate, &DayStats)> {
        self.days.range(from..=to)
    }

    /// Sum over a range of days.
    pub fn total(&self, from: NaiveDate, to: NaiveDate) -> DayStats {
        let mut t = DayStats::default();
        for (_, d) in self.range(from, to) {
            t.wh += d.wh;
            t.cost += d.cost;
            t.on_s += d.on_s;
            t.rx += d.rx;
            t.tx += d.tx;
            t.peak_w = t.peak_w.max(d.peak_w);
            if d.peak_rx > t.peak_rx {
                t.peak_rx = d.peak_rx;
                t.peak_rx_t = d.peak_rx_t;
            }
            for h in 0..24 {
                t.hours[h] += d.hours[h];
            }
        }
        t
    }

    /// All days, oldest first (for the CSV export).
    pub fn all(&self) -> impl Iterator<Item = (&NaiveDate, &DayStats)> {
        self.days.iter()
    }

    /// The day with the most network volume in a range.
    /// First day in the range with network data. Archived sessions carry none, so the network
    /// history only starts with this version; averages must not count the days before.
    pub fn first_net_day(&self, from: NaiveDate, to: NaiveDate) -> Option<NaiveDate> {
        self.range(from, to).find(|(_, d)| d.rx + d.tx > 0.0).map(|(k, _)| *k)
    }

    /// First recorded day in the range (any running time or cost).
    pub fn first_day(&self, from: NaiveDate, to: NaiveDate) -> Option<NaiveDate> {
        self.range(from, to).find(|(_, d)| d.on_s > 0.0 || d.cost > 0.0).map(|(k, _)| *k)
    }

    pub fn busiest_net_day(&self, from: NaiveDate, to: NaiveDate) -> Option<(NaiveDate, f64)> {
        self.range(from, to)
            .map(|(k, d)| (*k, d.rx + d.tx))
            .filter(|(_, v)| *v > 0.0)
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    }
}

/// Expected cost (cents) of the whole month that `today` lies in, from the days recorded so
/// far. Used for "Projection" in History and for the budget warning.
pub fn month_projection(book: &DayBook, today: NaiveDate) -> f64 {
    let now = Local::now();
    let day_frac = if now.date_naive() == today { now.num_seconds_from_midnight() as f64 / 86_400.0 } else { 1.0 };
    month_projection_at(book, today, day_frac)
}

/// Completed days the daily rate is taken from: two weeks even out weekday and weekend.
const RATE_DAYS: i64 = 14;

/// `month_projection` at a given point of `today` (0.0 = midnight, 1.0 = day over).
///
/// Spent so far + the rest of today + a typical day for each day still to come. The typical
/// day is the average of the last `RATE_DAYS` completed days (counted from the first recorded
/// day, so a fresh install is not diluted; days the PC stayed off count as zero). How much of
/// today is still ahead comes from the hourly profile of those days, so an evening with
/// the PC usually off does not add a full day's share. Without any completed day yet, today
/// is extrapolated from the time elapsed.
pub(crate) fn month_projection_at(book: &DayBook, today: NaiveDate, day_frac: f64) -> f64 {
    let so_far = book.total(month_start(today), today).cost;
    let today_cost = book.day(today).map_or(0.0, |d| d.cost);
    let days_after = (days_in_month(today) - today.day()) as f64;
    let day_frac = day_frac.clamp(0.0, 1.0);

    let to = today - chrono::Duration::days(1);
    let from = to - chrono::Duration::days(RATE_DAYS - 1);
    let Some(first) = book.first_day(from, to) else {
        // Nothing before today: today so far, scaled to a whole day (at least one hour seen).
        let rate = today_cost / day_frac.max(1.0 / 24.0);
        return so_far + rate * (1.0 - day_frac) + rate * days_after;
    };
    let n = (to - first).num_days() as f64 + 1.0;
    let rate = book.total(first, to).cost / n;

    // Share of a typical day's energy that falls after `day_frac`.
    let mut profile = [0.0f64; 24];
    for (_, d) in book.range(first, to) {
        for (p, h) in profile.iter_mut().zip(d.hours.iter()) {
            *p += h;
        }
    }
    let total: f64 = profile.iter().sum();
    let rest_share = if total > 0.0 {
        let pos = day_frac * 24.0;
        let hour = (pos as usize).min(23);
        let in_hour = profile[hour] * (1.0 - (pos - hour as f64));
        (in_hour + profile[hour + 1..].iter().sum::<f64>()) / total
    } else {
        1.0 - day_frac
    };
    so_far + rate * rest_share + rate * days_after
}

/// Today's local date.
pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

/// First day of the month of `d`.
pub fn month_start(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

/// Number of days in the month of `d`.
pub fn days_in_month(d: NaiveDate) -> u32 {
    let first = month_start(d);
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    };
    next.map(|n| (n - first).num_days() as u32).unwrap_or(30)
}

/// Same day one month earlier (clamped to the end of that month).
pub fn month_before(d: NaiveDate) -> NaiveDate {
    let (y, m) = if d.month() == 1 { (d.year() - 1, 12) } else { (d.year(), d.month() - 1) };
    let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(d);
    let day = d.day().min(days_in_month(first));
    NaiveDate::from_ymd_opt(y, m, day).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_helpers() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 31).unwrap();
        assert_eq!(days_in_month(d), 31);
        assert_eq!(month_before(d), NaiveDate::from_ymd_opt(2026, 2, 28).unwrap());
        assert_eq!(month_before(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap()), NaiveDate::from_ymd_opt(2025, 12, 15).unwrap());
        assert_eq!(days_in_month(NaiveDate::from_ymd_opt(2028, 2, 1).unwrap()), 29);
    }

    fn book_with(days: &[(NaiveDate, f64, [f64; 24])]) -> DayBook {
        let mut b = DayBook { path: PathBuf::new(), days: BTreeMap::new(), last_save: u64::MAX, load_failed: false, generation: 0, persisted_gen: 0 };
        for (d, cost, hours) in days {
            b.days.insert(*d, DayStats { cost: *cost, on_s: 3600.0, wh: hours.iter().sum(), hours: *hours, ..Default::default() });
        }
        b
    }

    #[test]
    fn projection_uses_typical_day_and_rest_of_today() {
        let flat = [10.0; 24];
        let june = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
        // 14 completed days at 100 ct, today half done with 50 ct: 1450 + 50 + 15 x 100.
        let mut days: Vec<_> = (1..=14).map(|d| (june(d), 100.0, flat)).collect();
        days.push((june(15), 50.0, flat));
        let p = month_projection_at(&book_with(&days), june(15), 0.5);
        assert!((p - 3000.0).abs() < 1e-6, "{p}");

        // PC usually only on in the morning: at noon nothing of the day is left.
        let mut morning = [0.0; 24];
        morning[8] = 50.0;
        morning[9] = 50.0;
        let mut days: Vec<_> = (1..=14).map(|d| (june(d), 100.0, morning)).collect();
        days.push((june(15), 100.0, morning));
        let p = month_projection_at(&book_with(&days), june(15), 0.5);
        assert!((p - 3000.0).abs() < 1e-6, "{p}");
    }

    #[test]
    fn projection_edge_cases() {
        let june = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
        // First day of the month, nothing before: 30 ct by 6:00 -> 120 ct a day x 30 days.
        let p = month_projection_at(&book_with(&[(june(1), 30.0, [0.0; 24])]), june(1), 0.25);
        assert!((p - 3600.0).abs() < 1e-6, "{p}");
        // Recording started three days ago: the rate comes from those three days only.
        let b = book_with(&[(june(12), 90.0, [0.0; 24]), (june(13), 90.0, [0.0; 24]), (june(14), 90.0, [0.0; 24])]);
        let p = month_projection_at(&b, june(15), 1.0);
        assert!((p - (270.0 + 15.0 * 90.0)).abs() < 1e-6, "{p}");
        // Empty book: no forecast beyond zero.
        assert_eq!(month_projection_at(&book_with(&[]), june(15), 0.5), 0.0);
    }

    #[test]
    fn add_splits_into_days_and_hours() {
        let dir = std::env::temp_dir().join(format!("sw-daybook-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let mut b = DayBook { path: dir.join("days.json"), days: BTreeMap::new(), last_save: u64::MAX, load_failed: false, generation: 0, persisted_gen: 0 };
        let t = Local.with_ymd_and_hms(2026, 11, 24, 21, 30, 0).single().unwrap().timestamp_millis() as u64;
        b.add(t, 3600.0, 200.0, 35.0, 1000.0, 10.0);
        let d = b.day(NaiveDate::from_ymd_opt(2026, 11, 24).unwrap()).unwrap();
        assert!((d.wh - 200.0).abs() < 1e-9);
        assert!((d.cost - 7.0).abs() < 1e-9);
        assert!((d.hours[21] - 200.0).abs() < 1e-9);
        assert!((d.rx - 3_600_000.0).abs() < 1e-6);
        assert!((d.avg_w() - 200.0).abs() < 1e-9);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_days_json_without_bak_is_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("sw-daybook-corrupt-{}", std::process::id()));
        let sessions = dir.join("sessions");
        let _ = fs::create_dir_all(&sessions);
        let path = dir.join("days.json");
        fs::write(&path, b"{broken-json").unwrap();

        let mut book = DayBook::load(&dir, &sessions);
        assert!(book.load_failed);
        let t = Local.with_ymd_and_hms(2026, 11, 24, 21, 30, 0).single().unwrap().timestamp_millis() as u64;
        book.add(t, 60.0, 150.0, 35.0, 500.0, 100.0);
        book.flush();

        // Corrupt primary must remain untouched rather than being wiped by a backfill/flush.
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken-json");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_days_json_recovers_network_history_from_bak() {
        let dir = std::env::temp_dir().join(format!("sw-daybook-bak-{}", std::process::id()));
        let sessions = dir.join("sessions");
        let _ = fs::create_dir_all(&sessions);
        let path = dir.join("days.json");
        let day = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap();
        let mut map = BTreeMap::new();
        map.insert(day, DayStats { wh: 100.0, cost: 3.5, on_s: 3600.0, rx: 123_456.0, tx: 65_432.0, ..Default::default() });
        storage::atomic_write_json(&path, &map).unwrap();
        storage::atomic_write_json(&path, &map).unwrap(); // populates days.json.bak
        fs::write(&path, b"{corrupt").unwrap();

        let book = DayBook::load(&dir, &sessions);
        assert!(!book.load_failed);
        let d = book.day(day).expect("recovered from .bak");
        assert!((d.rx - 123_456.0).abs() < 1e-6);
        assert!((d.tx - 65_432.0).abs() < 1e-6);
        assert!(storage::corrupt_path(&path).exists());
        assert!(path.exists(), "days.json must be restored after .bak recovery");

        // Second launch without flushing in between must still preserve full network history.
        let book2 = DayBook::load(&dir, &sessions);
        assert!(!book2.load_failed);
        let d2 = book2.day(day).expect("second launch still recovers days.json");
        assert!((d2.rx - 123_456.0).abs() < 1e-6);
        assert!((d2.tx - 65_432.0).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn total_first_net_day_and_busiest_net_day_aggregate_correctly() {
        let mut b = DayBook {
            path: PathBuf::new(),
            days: BTreeMap::new(),
            last_save: u64::MAX,
            load_failed: false,
            generation: 0,
            persisted_gen: 0,
        };
        let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        // Day 1 has energy only (no network)
        b.days.insert(d1, DayStats { wh: 100.0, cost: 3.5, on_s: 3600.0, peak_w: 180.0, ..Default::default() });
        // Day 2 has 500 MB total
        b.days.insert(d2, DayStats { wh: 200.0, cost: 7.0, on_s: 3600.0, rx: 400.0, tx: 100.0, peak_w: 250.0, peak_rx: 50.0, peak_rx_t: 1000, ..Default::default() });
        // Day 3 has 900 MB total
        b.days.insert(d3, DayStats { wh: 150.0, cost: 5.25, on_s: 1800.0, rx: 700.0, tx: 200.0, peak_w: 210.0, peak_rx: 90.0, peak_rx_t: 2000, ..Default::default() });

        assert_eq!(b.first_day(d1, d3), Some(d1));
        assert_eq!(b.first_net_day(d1, d3), Some(d2));
        assert_eq!(b.busiest_net_day(d1, d3), Some((d3, 900.0)));

        let tot = b.total(d1, d3);
        assert!((tot.wh - 450.0).abs() < 1e-6);
        assert!((tot.cost - 15.75).abs() < 1e-6);
        assert!((tot.rx - 1100.0).abs() < 1e-6);
        assert!((tot.tx - 300.0).abs() < 1e-6);
        assert_eq!(tot.peak_w, 250.0);
        assert_eq!(tot.peak_rx, 90.0);
        assert_eq!(tot.peak_rx_t, 2000);
    }

    #[test]
    fn backfill_reconstructs_energy_and_cost_from_archived_sessions() {
        use crate::session::{CompactMinute, PeakRecord, SessionSummary};

        let dir = std::env::temp_dir().join(format!("sw-daybook-backfill-{}", std::process::id()));
        let sessions = dir.join("sessions");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&sessions);

        let ts = Local
            .with_ymd_and_hms(2026, 12, 10, 14, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        let arch = SessionFileArchive {
            summary: SessionSummary {
                id: "2026-12-10T14-00-00-000Z".to_string(),
                start: ts,
                end: ts + 120_000,
                reason: "Good night".to_string(),
                dur_s: 120.0,
                wh: 6.0,
                cost: 0.24, // 0.04 ct/Wh
                avg_w: 180.0,
                wh_measured: 6.0,
                wh_estimated: 6.0,
                peak: PeakRecord { w: 240.0, t: ts + 60_000 },
                spikes: 0,
                top: Vec::new(),
            },
            minutes: vec![
                CompactMinute { t: ts, avg: 180.0, max: 200.0, cpu: 40.0, gpu: 30.0, top: Vec::new() },
                CompactMinute { t: ts + 60_000, avg: 180.0, max: 240.0, cpu: 45.0, gpu: 35.0, top: Vec::new() },
            ],
            spikes: Vec::new(),
        };
        storage::atomic_write_json(&sessions.join("2026-12-10T14-00-00-000Z.json"), &arch).unwrap();

        let book = DayBook::load(&dir, &sessions);
        let d = book
            .day(NaiveDate::from_ymd_opt(2026, 12, 10).unwrap())
            .expect("backfilled day exists");
        assert!((d.wh - 6.0).abs() < 1e-6);
        assert!((d.cost - 0.24).abs() < 1e-6);
        assert!((d.hours[14] - 6.0).abs() < 1e-6);
        assert_eq!(d.peak_w, 240.0);
        assert!(dir.join("days.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn daybook_stays_dirty_until_mark_persisted_confirms_write() {
        let dir = std::env::temp_dir().join(format!("sw-daybook-dirty-gen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);

        let mut b = DayBook::empty(&dir);
        assert!(!b.is_dirty());
        let t = Local
            .with_ymd_and_hms(2026, 12, 25, 10, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        let _ = b.add_deferred(t, 60.0, 200.0, 35.0, 0.0, 0.0);
        assert!(b.is_dirty(), "new sample must mark DayBook dirty");

        // Serializing bytes (before disk write) MUST NOT clear dirty state!
        let (path, gen1, bytes) = b.prepare_flush_bytes().expect("flush payload");
        assert!(b.is_dirty(), "prepare_flush_bytes must keep dirty until disk write succeeds");

        // Simulated transient write failure (no mark_persisted call): stays dirty.
        assert!(b.is_dirty());

        // Confirmed write -> mark_persisted clears dirty.
        storage::atomic_write_bytes(&path, &bytes).expect("write succeeds");
        b.mark_persisted(gen1);
        assert!(!b.is_dirty(), "confirmed write clears dirty state");

        // Subsequent sample bumps generation again; stale older gen cannot clear it.
        let _ = b.add_deferred(t + 1000, 60.0, 210.0, 35.0, 0.0, 0.0);
        assert!(b.is_dirty());
        b.mark_persisted(gen1);
        assert!(b.is_dirty(), "older gen must not clear newer dirty generation");

        let _ = fs::remove_dir_all(&dir);
    }
}
